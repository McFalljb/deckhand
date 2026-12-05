#!/usr/bin/env python3
"""Tests for tests/scenes.py: the --changed selection and the build freshness check (./build.sh test
runs it; no git, no app). Run with python3 -B (no __pycache__ in tests/)."""
import os
import sys
import unittest
from types import SimpleNamespace

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import scenes  # noqa: E402

COMMANDS = """package main

run_command :: proc(c: Command) -> Result {
	switch x in c {
	case Worktree_Remove:
		p := find_project(x.project_id)
		if p == nil do return fail("no such project")
		return ok()
	case Browser_Open:
		return ok()
	}
}
"""


class CoreSelection(unittest.TestCase):
    def setUp(self):
        self.all, self.special = scenes.load()
        self.by_name = {s.name: s for s in self.all}

    def test_a_hunk_inside_a_case_names_its_case(self):
        lines = COMMANDS.split("\n")
        # line 7 ("if p == nil ...") is in case Worktree_Remove, in proc run_command
        names = scenes.enclosing_names(lines, 7)
        self.assertIn("worktree_remove", names)
        self.assertIn("run_command", names)

    def test_singular_matches_a_plural_stem(self):
        self.assertTrue(scenes.mentions("worktree_remove", "worktrees"))
        self.assertTrue(scenes.mentions("new_claude_session", "claude"))
        self.assertFalse(scenes.mentions("subworktree", "worktrees"))

    def test_an_edit_in_a_case_body_selects_its_area(self):
        # the changed line itself says nothing of worktrees; its case does
        text = "if p == nil do return fail(\"no such project\")\n" + "\n".join(
            scenes.enclosing_names(COMMANDS.split("\n"), 7))
        picked = [s.name for s in self.all if s.tier == "full" and scenes.core_pick(s, text)]
        self.assertIn("worktrees", picked)
        self.assertNotIn("browser-a", picked)

    def test_pr_smoke_keeps_the_native_and_runner_checks_only(self):
        args = SimpleNamespace(names=[], changed=None, area=None, required=False, pr_smoke=True,
                               ci=True, separate_core=False, shard=None)
        picked = scenes.select(args, self.all, self.special)
        self.assertEqual({s.name for s in picked}, {"menu", "restore", "panes",
                                                   "no-window", "fail-fast-test"})
        self.assertTrue(all(s.tier == "required" and "cef" not in s.tags for s in picked))
        args.required, args.pr_smoke = True, False
        self.assertTrue({"jobs", "menus", "setup"} <= {s.name for s in scenes.select(args, self.all, self.special)})

    def test_terminal_socket_and_persistence_select_core(self):
        for f in ("src/core/term.odin", "src/core/pty_posix.odin", "src/core/socket.odin", "src/core/persist.odin"):
            self.assertTrue(any(scenes.fnmatch.fnmatchcase(f, g) for g in self.special["@core"]), f)
            self.assertFalse(any(scenes.fnmatch.fnmatchcase(f, g) for g in self.special["@all"]), f)


class Freshness(unittest.TestCase):
    """The build is skipped only when nothing it is built from changed, was added or was deleted."""

    def setUp(self):
        import tempfile
        self.tmp = tempfile.mkdtemp(prefix="scenes-test-")
        self.root, scenes.ROOT = scenes.ROOT, self.tmp
        os.makedirs(os.path.join(self.tmp, "src"))
        os.makedirs(os.path.join(self.tmp, "build"))
        for f in ("src/a.odin", "src/b.odin"):
            self.write(f, "x", -100)
        self.write("build/out", "built", -50)
        scenes.record_inputs("build/out", ["src"])

    def tearDown(self):
        import shutil
        scenes.ROOT = self.root
        shutil.rmtree(self.tmp)

    def write(self, rel, text, age):
        import time
        p = os.path.join(self.tmp, rel)
        with open(p, "w") as fh:
            fh.write(text)
        t = time.time() + age
        os.utime(p, (t, t))

    def test_fresh(self):
        self.assertEqual(scenes.stale_input("build/out", ["src"]), "")

    def test_a_newer_file(self):
        self.write("src/b.odin", "y", 0)
        self.assertEqual(scenes.stale_input("build/out", ["src"]), "src/b.odin")

    def test_a_deleted_file(self):
        os.remove(os.path.join(self.tmp, "src/b.odin"))
        self.assertNotEqual(scenes.stale_input("build/out", ["src"]), "")

    def test_an_old_file_added(self):  # e.g. a checkout that restores a file with its old date
        self.write("src/c.odin", "z", -100)
        self.assertNotEqual(scenes.stale_input("build/out", ["src"]), "")

    def test_a_new_test_file_does_not_count(self):
        self.write("src/c_test.odin", "t", 0)
        self.assertEqual(scenes.stale_input("build/out", ["src"]), "")

    def test_vendor_and_assets_are_inputs(self):
        for top in ("vendor", "assets", "scripts/entitlements", "docs/GUIDE.md"):
            self.assertIn(top, scenes.APP_INPUTS)


class CoreSweep(unittest.TestCase):
    """The runner's sweep kills a scene's cores and holders, never the developer's own Deckhand
    run from the same checkout (its data dir is not under build/)."""
    R = "/src/deckhand"
    CORE = R + "/build/Deckhand.app/Contents/Helpers/Deckhand Core.app/Contents/MacOS/deckhand-core-serve"

    def test_a_scenes_core_and_holder(self):
        self.assertEqual(scenes.scene_core(f"{self.CORE} serve --run /tmp/dkrt.x --data {self.R}/build/remote-terms/data", self.R),
                         ("/tmp/dkrt.x", f"{self.R}/build/remote-terms/data"))
        self.assertIsNotNone(scenes.scene_core(f"{self.R}/build/deckhand-core hold --run /tmp/r --data {self.R}/build/test-data --x 1", self.R))

    def test_the_developers_own_deckhand_from_this_checkout(self):
        home = "/Users/me/Library/Application Support/Deckhand"
        self.assertIsNone(scenes.scene_core(f"{self.CORE} serve --run {home}/run --data {home}", self.R))
        self.assertIsNone(scenes.scene_core(f"{self.R}/build/deckhand-core hold --run {home}/run --data {home}", self.R))
        # a data dir that only starts like build/ ("build-old"), or climbs out of it
        self.assertIsNone(scenes.scene_core(f"{self.CORE} serve --run /tmp/r --data {self.R}/build-old/data", self.R))
        self.assertIsNone(scenes.scene_core(f"{self.CORE} serve --run /tmp/r --data {self.R}/build/../data", self.R))

    def test_another_checkouts(self):
        self.assertIsNone(scenes.scene_core(f"/elsewhere/build/deckhand-core hold --run /tmp/r --data /elsewhere/build/x", self.R))


class RunnerLimits(unittest.TestCase):
    """A scene killed for its timeout is not tried again, and a run's time budget leaves the rest
    unstarted (the summary always prints before CI's job timeout)."""

    def setUp(self):
        import tempfile
        self.tmp = tempfile.mkdtemp(prefix="scenes-test-")
        self.logs, scenes.LOGS = scenes.LOGS, self.tmp

    def tearDown(self):
        import shutil
        scenes.LOGS = self.logs
        shutil.rmtree(self.tmp)

    def scene(self, name, command):
        return scenes.Scene(name, "full", set(), 1, [], command)

    def test_a_killed_scene_is_not_retried(self):
        import io, contextlib
        r = scenes.Runner([self.scene("hang", "sleep 30")], 1, 1, 1, 1)
        with contextlib.redirect_stdout(io.StringIO()):
            r.run()
        res = r.results["hang"]
        self.assertEqual(res["result"], "FAIL")
        self.assertTrue(res["killed"])
        self.assertEqual(len(res["times"]), 1, "no second try after a timeout kill")

    def test_the_budget_leaves_the_rest_unstarted(self):
        import io, contextlib, time
        r = scenes.Runner([self.scene("a", "sleep 3"), self.scene("b", "true")], 1, 1, 0, 0,
                          budget=1.0)
        t0 = time.monotonic()
        with contextlib.redirect_stdout(io.StringIO()):
            r.run()
        self.assertLess(time.monotonic() - t0, 2.5, "the running scene is stopped at the budget")
        self.assertEqual(r.results["a"]["result"], "FAIL")
        self.assertEqual(r.results["b"]["result"], "NOT RUN")

    def test_default_short_tmp_runtime_dir_and_cleanup(self):
        import io, contextlib, shlex
        out = os.path.join(self.tmp, "rt.txt")
        old = os.environ.pop("DECKHAND_RUNTIME_DIR", None)
        try:
            cmd = (f"python3 -c 'import os,sys; d=os.environ[\"DECKHAND_RUNTIME_DIR\"]; "
                   f"open(sys.argv[1],\"w\").write(f\"{{d}}\\n{{os.stat(d).st_mode & 0o777:o}}\\n\")' {shlex.quote(out)}")
            r = scenes.Runner([self.scene("rt", cmd)], 1, 1, 0, 10, core_env="0")
            with contextlib.redirect_stdout(io.StringIO()):
                r.run()
        finally:
            if old is not None:
                os.environ["DECKHAND_RUNTIME_DIR"] = old
        self.assertEqual(r.results["rt"]["result"], "pass")
        with open(out) as fh:
            rt_dir, mode = fh.read().splitlines()
        self.assertTrue(rt_dir.startswith("/tmp/dks-"), rt_dir)
        self.assertLessEqual(len(rt_dir), 40, rt_dir)
        self.assertEqual(mode, "700")
        self.assertFalse(os.path.exists(rt_dir), "short runtime dir must be cleaned up after attempt")

    def test_explicit_runtime_dir_is_preserved(self):
        import io, contextlib, shlex
        explicit = os.path.join(self.tmp, "custom-rt")
        os.makedirs(explicit, mode=0o700)
        out = os.path.join(self.tmp, "rt-explicit.txt")
        old = os.environ.get("DECKHAND_RUNTIME_DIR")
        os.environ["DECKHAND_RUNTIME_DIR"] = explicit
        try:
            cmd = f"printf '%s' \"$DECKHAND_RUNTIME_DIR\" > {shlex.quote(out)}"
            r = scenes.Runner([self.scene("rt-exp", cmd)], 1, 1, 0, 10, core_env="0")
            with contextlib.redirect_stdout(io.StringIO()):
                r.run()
        finally:
            if old is None:
                os.environ.pop("DECKHAND_RUNTIME_DIR", None)
            else:
                os.environ["DECKHAND_RUNTIME_DIR"] = old
        self.assertEqual(r.results["rt-exp"]["result"], "pass")
        with open(out) as fh:
            self.assertEqual(fh.read(), explicit)
        self.assertTrue(os.path.isdir(explicit), "caller-provided DECKHAND_RUNTIME_DIR must not be deleted")


if __name__ == "__main__":
    unittest.main()
