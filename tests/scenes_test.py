#!/usr/bin/env python3
"""Tests for tests/scenes.py: --changed selection, build freshness, core sweep, and runner limits
(./build.sh test runs it; no git, no app). Run with python3 -B (no __pycache__ in tests/)."""
from __future__ import annotations

import contextlib
import io
import os
import shlex
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from types import SimpleNamespace
from unittest.mock import Mock, patch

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

    def test_repeated_special_areas_accumulate(self):
        data = "@unit | | | | a b\n@core | | | | c\n@unit | | | | d\n"
        with patch("builtins.open", return_value=io.StringIO(data)):
            _, special = scenes.load()
        self.assertEqual(special, {"@unit": ["a", "b", "d"], "@core": ["c"]})

    def test_enclosing_names_and_case_body_selection(self):
        names = scenes.enclosing_names(COMMANDS.split("\n"), 7)
        self.assertIn("worktree_remove", names)
        self.assertIn("run_command", names)

        text = 'if p == nil do return fail("no such project")\n' + "\n".join(names)
        picked = [s.name for s in self.all if s.tier == "full" and scenes.core_pick(s, text)]
        self.assertIn("worktrees", picked)
        self.assertNotIn("browser-a", picked)

        src = """package core

first_proc :: proc(x: Kind) {
	switch x {
	case .Claude, .Copilot:
		do_claude()
	}
	after_switch()
}

second_proc :: proc() {
	do_other()
}
"""
        lines = src.split("\n")
        after_sw = scenes.enclosing_names(lines, 8)
        self.assertIn("first_proc", after_sw)
        self.assertNotIn(".claude", after_sw)
        self.assertNotIn(".copilot", after_sw)
        self.assertEqual(scenes.enclosing_names(lines, 12), ["second_proc"])

    def test_pr_smoke_and_file_classification_maps(self):
        args = SimpleNamespace(names=[], changed=None, area=None, required=False, pr_smoke=True,
                               ci=True, shard=None)
        picked = scenes.select(args, self.all, self.special)
        self.assertEqual({s.name for s in picked}, {"menu", "restore", "panes", "no-window", "fail-fast-test"})
        self.assertTrue(all(s.tier == "required" and "cef" not in s.tags for s in picked))
        args.required, args.pr_smoke = True, False
        self.assertTrue({"jobs", "menus", "setup"} <= {s.name for s in scenes.select(args, self.all, self.special)})

        in_group = lambda path, grp: any(scenes.fnmatch.fnmatchcase(path, g) for g in self.special[grp])
        for f in ("src/core/term.odin", "src/core/pty_posix.odin", "src/core/socket.odin", "src/core/persist.odin",
                  "window/src/main.rs", "src/core/commands.odin", "src/core/state.odin", "window/src/app.rs",
                  "src/core/inbox.odin", "src/core/events.odin"):
            self.assertTrue(in_group(f, "@core"), f)
            self.assertFalse(in_group(f, "@all"), f)

        expected = {
            "src/core/login_env.odin": {"fish-shell", "login-path", "pi-login-lookup"},
            "src/core/harness.odin": {"codex", "copilot", "claude-wait", "claude-accounts", "fish-shell", "login-path", "pi-login-lookup", "menus"},
            "src/core/pi_integration.odin": {"pi-chat-start", "reload", "reload-separate", "agent"},
            "window/defaults/themes/standard.json": {"polish", "panels", "restore"},
            "window/crates/deckhand-editor/src/lib.rs": {"editor", "markdown", "changes"},
            "window/defaults/assets/icons/pi.svg": {"buttons", "sidebar", "polish"},
            "window/defaults/panels/jobs/main.js": {"jobs", "remote-atlas"},
        }
        for path, must_cover in expected.items():
            self.assertFalse(in_group(path, "@core"), path)
            covering = {s.name for s in self.all if s.covers(path)}
            self.assertTrue(must_cover <= covering, f"{path}: expected {must_cover} <= {covering}")

    def test_strip_comment_mentions_stems_and_narrow_pair(self):
        for raw, want in (
            ("foo() // mentions browser_open and machine_id", "foo() "),
            ("// pure comment about claude", ""),
            ('url := "https://example.com/browser" // trailing comment', 'url := "https://example.com/browser" '),
            ('s := "escaped \\" // still string" // comment', 's := "escaped \\" // still string" '),
            ("raw := `a // b` // comment", "raw := `a // b` "),
        ):
            self.assertEqual(scenes.strip_comment(raw), want, raw)

        for hay, stem, want in (
            ("worktree_remove", "worktrees", True), ("new_claude_session", "claude", True),
            ("subworktree", "worktrees", False), ("browser_open(x)", "browser", True),
            ("open_browser", "browser", True), ("case .claude:", "claude", True),
            ("panel_action_on_event", "panes", False), ("agents_md_path", "agent", False),
            ("subworktree_remove", "worktrees", False), ("rebrowser", "browser", False),
            ("changes_discard", "changes", True), ("ui_changes", "changes", True),
            ("files_open", "files", True), ("files_drops", "files", True),
            ("titles_refresh", "titles", True), ("panes_split", "panes", True),
            ("changed", "changes", False), ("state_change", "changes", False),
            ("file_path", "files", False), ("open_file", "files", False),
            ("window_title", "titles", False), ("active_pane", "panes", False),
            ("panel_action", "panes", False),
        ):
            self.assertEqual(scenes.mentions(hay, stem), want, (hay, stem))

        for scene_name, forbidden in (("app-tab", "frames"), ("buttons", "actions"), ("agent", "home"),
                                      ("bell", "toast"), ("keep-sessions", "term"), ("remote-link", "socket")):
            self.assertNotIn(forbidden, scenes.area_stems(self.by_name[scene_name]), (scene_name, forbidden))
        for scene_name, kept in (("changes", "changes"), ("files", "files"), ("browser-g", "panes"),
                                 ("sidebar", "titles"), ("worktrees", "worktrees"), ("browser-a", "browser"),
                                 ("remote-link", "machines")):
            self.assertIn(kept, scenes.area_stems(self.by_name[scene_name]), (scene_name, kept))

        changes_case = "package core\nrun_cmd :: proc(c: Cmd) {\n\tswitch x in c {\n\tcase Changes_Discard:\n\t\tdiscard_now()\n\t}\n}\n"
        text = "discard_now()\n" + "\n".join(scenes.enclosing_names(changes_case.split("\n"), 5))
        self.assertEqual(scenes.core_pick(self.by_name["changes"], text), "changes")
        self.assertEqual(scenes.core_pick(self.by_name["files"], "files_open(x)"), "files")
        for scene_name, sample in (("files", "file_path"), ("changes", "state_change"),
                                   ("sidebar", "window_title"), ("browser-g", "active_pane")):
            self.assertIsNone(scenes.core_pick(self.by_name[scene_name], sample), (scene_name, sample))

        old = "test_event = proc(ev: Event) {files_drops_on_event(ev); action_item_on_event(ev); autotest_on_event(ev)}"
        new = "test_event = proc(ev: Event) {files_drops_on_event(ev); action_item_on_event(ev); investigate_on_event(ev); autotest_on_event(ev)}"
        a, b = scenes._narrow_pair(old, new)
        joined = (a + "\n" + b).lower()
        self.assertIn("investigate_on_event", joined)
        self.assertNotIn("files_drops_on_event", joined)
        self.assertNotIn("action_item_on_event", joined)
        a2, b2 = scenes._narrow_pair("browser_open(a)", "browser_open(b)")
        self.assertTrue("browser_open" in a2 and "browser_open" in b2)
        for old_ln, new_ln, ident in (
            ("WORKTREE_MAX :: 8", "WORKTREE_MAX :: 16", "worktree_max"),
            ("\tbrowser_tabs: [dynamic]u64,", "\tbrowser_tabs: [dynamic]u32,", "browser_tabs"),
            ("if c.browser {x = 1}", "if c.browser {x = 2}", "browser"),
            ("x := c.browser ? 1 : 2", "x := c.browser ? 1 : 3", "browser"),
        ):
            na, nb = scenes._narrow_pair(old_ln, new_ln)
            self.assertIn(ident, (na + "\n" + nb).lower(), (old_ln, new_ln))


class FreshnessAndSweep(unittest.TestCase):
    """Build freshness input tracking and core_sweep process matching."""

    def setUp(self):
        self._stack = contextlib.ExitStack()
        self.addCleanup(self._stack.close)
        self.tmp = self._stack.enter_context(tempfile.TemporaryDirectory(prefix="scenes-test-"))
        self._stack.enter_context(patch.object(scenes, "ROOT", self.tmp))
        os.makedirs(os.path.join(self.tmp, "src"))
        os.makedirs(os.path.join(self.tmp, "build"))
        for f in ("src/a.odin", "src/b.odin"):
            self._write(f, "x", -100)
        self._write("build/out", "built", -50)
        scenes.record_inputs("build/out", ["src"])

    def _write(self, rel, text, age):
        p = os.path.join(self.tmp, rel)
        with open(p, "w") as fh:
            fh.write(text)
        t = time.time() + age
        os.utime(p, (t, t))

    def test_freshness_detects_modified_deleted_added_and_ignores_tests(self):
        self.assertEqual(scenes.stale_input("build/out", ["src"]), "")
        self._write("src/c_test.odin", "t", 0)
        self.assertEqual(scenes.stale_input("build/out", ["src"]), "")
        self._write("src/b.odin", "y", 0)
        self.assertEqual(scenes.stale_input("build/out", ["src"]), "src/b.odin")
        self._write("src/b.odin", "x", -100)
        os.remove(os.path.join(self.tmp, "src/b.odin"))
        self.assertNotEqual(scenes.stale_input("build/out", ["src"]), "")
        self._write("src/b.odin", "x", -100)
        self._write("src/c.odin", "z", -100)
        self.assertNotEqual(scenes.stale_input("build/out", ["src"]), "")
        for top in ("vendor", "assets", "scripts/entitlements", "docs/GUIDE.md"):
            self.assertIn(top, scenes.APP_INPUTS)

    def test_core_sweep_targets_scene_cores_never_developers_or_other_checkouts(self):
        r = "/src/deckhand"
        core = r + "/build/Deckhand.app/Contents/Helpers/Deckhand Core.app/Contents/MacOS/deckhand-core-serve"
        home = "/Users/me/Library/Application Support/Deckhand"
        self.assertEqual(scenes.scene_core(f"{core} serve --run /tmp/dkrt.x --data {r}/build/remote-terms/data", r),
                         ("/tmp/dkrt.x", f"{r}/build/remote-terms/data"))
        self.assertIsNotNone(scenes.scene_core(f"{r}/build/deckhand-core hold --run /tmp/r --data {r}/build/test-data --x 1", r))
        for ignored in (
            f"{core} serve --run {home}/run --data {home}",
            f"{r}/build/deckhand-core hold --run {home}/run --data {home}",
            f"{core} serve --run /tmp/r --data {r}/build-old/data",
            f"{core} serve --run /tmp/r --data {r}/build/../data",
            "/elsewhere/build/deckhand-core hold --run /tmp/r --data /elsewhere/build/x",
        ):
            self.assertIsNone(scenes.scene_core(ignored, r), ignored)


class RunnerLimits(unittest.TestCase):
    """Timeouts, budgets, cancellation, unconfirmed children, runtime dirs, and fresh-checked env."""

    def setUp(self):
        self._stack = contextlib.ExitStack()
        self.addCleanup(self._stack.close)
        self.tmp = self._stack.enter_context(tempfile.TemporaryDirectory(prefix="scenes-test-"))
        self._stack.enter_context(patch.object(scenes, "LOGS", self.tmp))
        self.sweep = self._stack.enter_context(patch.object(scenes, "core_sweep", return_value=0))
        self._stack.enter_context(patch.object(scenes.Runner, "sample_memory", return_value=None))
        self.discovery = self._stack.enter_context(patch.object(scenes.subprocess, "run", return_value=SimpleNamespace(stdout="")))

    def scene(self, name, command):
        return scenes.Scene(name, "full", set(), 1, [], command)

    def _with_env(self, key: str, value: str | None):
        had = key in os.environ
        old = os.environ.get(key)
        if value is None:
            os.environ.pop(key, None)
        else:
            os.environ[key] = value
        self.addCleanup(lambda: os.environ.__setitem__(key, old) if had else os.environ.pop(key, None))

    def test_a_killed_scene_is_not_retried(self):
        r = scenes.Runner([self.scene("hang", "sleep 30")], 1, 1, 1, 0.05)
        with contextlib.redirect_stdout(io.StringIO()):
            r.run()
        res = r.results["hang"]
        self.assertEqual((res["result"], res["killed"], len(res["times"])), ("FAIL", True, 1))

    def test_the_budget_leaves_the_rest_unstarted(self):
        r = scenes.Runner([self.scene("a", "sleep 3"), self.scene("b", "true")], 1, 1, 0, 0, budget=1.0)
        children = []
        popen = subprocess.Popen

        def launch(args, **kwargs):
            p = popen(args, **kwargs)
            if args[0] == "/bin/sh":
                children.append(p)
                p.wait = Mock(wraps=p.wait)
                clock.monotonic.return_value = 31 / 32
            return p

        self.sweep.side_effect = lambda scene, *after: (setattr(clock.monotonic, "return_value", 3 if after else 15 / 16), 0)[1]
        self.discovery.side_effect = OSError("discovery unavailable")
        with patch.object(scenes, "time", wraps=time) as clock, patch.object(subprocess, "Popen", launch), \
                contextlib.redirect_stdout(io.StringIO()):
            clock.monotonic.return_value = 0
            try:
                r.run()
                self.assertEqual((len(children), children[0].returncode), (1, -signal.SIGKILL))
            finally:
                for p in children:
                    if p.poll() is None:
                        p.kill()
                        p.wait(timeout=2)
        with open(os.path.join(self.tmp, "a.log")) as fh:
            self.assertIn("discovery unavailable", fh.read())
        self.assertEqual(children[0].wait.call_args_list[0].args, (1 / 32,))
        self.assertEqual((r.results["a"]["result"], r.results["a"]["killed"]), ("FAIL", True))
        self.assertEqual((r.results["b"]["result"], r.results["b"]["times"]), ("NOT RUN", []))

    def test_unconfirmed_child_stops_dispatch(self):
        child = Mock(pid=123, returncode=None)
        child.wait.side_effect = subprocess.TimeoutExpired("synthetic", 1)
        self.discovery.return_value.stdout = "123 10\n124 123\n125 124\n126 10\n"
        r = scenes.Runner([self.scene("a", "false"), self.scene("b", "true")], 1, 1, 1, 1)
        with patch.object(subprocess, "Popen", return_value=child) as launch, patch.object(os, "kill") as kill, \
                contextlib.redirect_stdout(io.StringIO()):
            r.run()
        self.assertEqual(launch.call_count, 1)
        self.assertCountEqual([c.args for c in kill.call_args_list], [(124, signal.SIGKILL), (125, signal.SIGKILL)])
        child.kill.assert_called_once()
        self.assertIsNotNone(child.wait.call_args.kwargs.get("timeout"))
        self.assertEqual(r.results["a"]["result"], "FAIL")
        self.assertIn("unconfirmed", r.results["a"]["step"])
        self.assertEqual(r.results["b"]["result"], "NOT RUN")
        self.assertNotIn("budget", r.results["b"]["step"])

    def test_missing_logs_and_soft_failures(self):
        cmd = "sh -c 'echo ${DECKHAND_SCRIPT_STEP##*/} > \"$DECKHAND_SCRIPT_STEP\"; exit 1'"
        chosen = [self.scene("missing", "true"), self.scene("retry", cmd)]
        replace = os.replace

        def sweep(scene=None, *after):
            if scene and scene.name == "missing":
                raise OSError("setup failed before log creation")
            return 0

        def fail_promotion(src, dst):
            if src.endswith(".retry.log"):
                raise OSError("promotion failed")
            replace(src, dst)

        self.sweep.side_effect = sweep
        argv = ["scenes.py", "--all", "--no-build", "-j", "1", "--soft-tier", "full"]
        with patch.object(scenes, "load", return_value=(chosen, {})), patch.object(sys, "argv", argv), \
                patch.object(scenes, "select", return_value=chosen), patch.object(os, "umask"), \
                patch.object(scenes, "TIMES", self.tmp), patch.object(scenes, "GHA", True), patch.object(os, "chdir"), \
                patch.object(os, "replace", fail_promotion), contextlib.redirect_stdout(io.StringIO()) as out:
            scenes.main()
        for tok in ("log unavailable", "::warning::scene retry failed", "retry.retry.step; runner: promotion failed"):
            self.assertIn(tok, out.getvalue())
        for name in ("retry.log", "retry.retry.log"):
            with open(os.path.join(self.tmp, name)) as fh:
                self.assertIn("exit 1 after", fh.read())

    def test_budget_expires_during_setup_and_cancellation_releases_worker(self):
        cmd = "sh -c 'echo original > \"$DECKHAND_SCRIPT_STEP\"; exit 1'"
        for started, expected in ((0, "NOT RUN"), (1, "FAIL")):
            with self.subTest(started=started), patch.object(scenes, "time", wraps=time) as clock, \
                    patch.object(subprocess, "Popen", wraps=subprocess.Popen) as launch, \
                    contextlib.redirect_stdout(io.StringIO()):
                clock.monotonic.return_value = 0
                self.sweep.side_effect = lambda scene, *after: (
                    setattr(clock.monotonic, "return_value", 1) if (not after and launch.call_count == started) else None, 0)[1]
                r = scenes.Runner([self.scene("late", cmd)], 1, 1, 1, 0, budget=1.0)
                r.run()
                res = r.results["late"]
                self.assertEqual((launch.call_count, res["result"], len(res["times"])), (started, expected, started))
                log = os.path.join(self.tmp, "late.log")
                if started:
                    self.assertEqual((res["step"], scenes.last_step("late")), ("original", "original"))
                    with open(log) as fh:
                        self.assertIn("exit 1", fh.read())
                else:
                    self.assertFalse(os.path.exists(log))

        self.sweep.side_effect = None
        for retry in (False, True):
            with self.subTest(retry=retry), patch.object(scenes, "time", wraps=time) as clock, \
                    contextlib.redirect_stdout(io.StringIO()):
                clock.monotonic.return_value = 0
                scene = self.scene("race", cmd)
                r = scenes.Runner([scene], 1, 1, 1, 1, budget=1.0)
                r.running[scene.name] = r.pending.pop()
                remove = os.remove
                self.sweep.reset_mock()

                def expire_during_header():
                    if not retry or self.sweep.call_count == 3:
                        clock.monotonic.return_value = 1
                    return (0, 0, 0)

                def cleanup(path):
                    if path.endswith(".log"):
                        if retry:
                            raise PermissionError("cleanup refused")
                        remove(path)
                    remove(path)

                with patch.object(os, "getloadavg", expire_during_header), patch.object(os, "remove", cleanup), \
                        patch.object(r.cv, "notify_all", wraps=r.cv.notify_all) as notify:
                    r.run_one(scene)
                self.assertFalse(r.running)
                notify.assert_called_once()
                res = r.results[scene.name]
                self.assertEqual((res["result"], len(res["times"])), ("FAIL" if retry else "NOT RUN", int(retry)))
                if retry:
                    self.assertIn("cleanup refused", res["step"])
                    self.assertEqual(scenes.last_step("race"), "original")
                    with open(os.path.join(self.tmp, "race.log")) as fh:
                        self.assertIn("exit 1", fh.read())

    def test_runtime_dir_and_fresh_checked_env_contracts(self):
        # Default short /tmp/dks- dir with mode 700 cleaned up after run.
        out = os.path.join(self.tmp, "rt.txt")
        self._with_env("DECKHAND_RUNTIME_DIR", None)
        cmd = (f"python3 -c 'import os,sys; d=os.environ[\"DECKHAND_RUNTIME_DIR\"]; "
               f"open(sys.argv[1],\"w\").write(f\"{{d}}\\n{{os.stat(d).st_mode & 0o777:o}}\\n\")' {shlex.quote(out)}")
        r = scenes.Runner([self.scene("rt", cmd)], 1, 1, 0, 10)
        with contextlib.redirect_stdout(io.StringIO()):
            r.run()
        self.assertEqual(r.results["rt"]["result"], "pass")
        with open(out) as fh:
            rt_dir, mode = fh.read().splitlines()
        self.assertTrue(rt_dir.startswith("/tmp/dks-") and len(rt_dir) <= 40, rt_dir)
        self.assertEqual(mode, "700")
        self.assertFalse(os.path.exists(rt_dir))

        # Explicit caller DECKHAND_RUNTIME_DIR preserved.
        explicit = os.path.join(self.tmp, "custom-rt")
        os.makedirs(explicit, mode=0o700)
        out_exp = os.path.join(self.tmp, "rt-explicit.txt")
        self._with_env("DECKHAND_RUNTIME_DIR", explicit)
        r = scenes.Runner([self.scene("rt-exp", f"printf '%s' \"$DECKHAND_RUNTIME_DIR\" > {shlex.quote(out_exp)}")], 1, 1, 0, 10)
        with contextlib.redirect_stdout(io.StringIO()):
            r.run()
        self.assertEqual(r.results["rt-exp"]["result"], "pass")
        with open(out_exp) as fh:
            self.assertEqual(fh.read(), explicit)
        self.assertTrue(os.path.isdir(explicit))

        # DECKHAND_FRESH_CHECKED exported iff enabled (even if inherited in parent env).
        self._with_env("DECKHAND_FRESH_CHECKED", None)
        for inherited, enabled, expected in ((None, True, "1"), (None, False, ""), ("1", False, "")):
            if inherited is None:
                os.environ.pop("DECKHAND_FRESH_CHECKED", None)
            else:
                os.environ["DECKHAND_FRESH_CHECKED"] = inherited
            tag = f"{inherited or 'unset'}-{enabled}"
            out_fc = os.path.join(self.tmp, f"fresh-{tag}.txt")
            r = scenes.Runner([self.scene(f"fc-{tag}", f"printf '%s' \"${{DECKHAND_FRESH_CHECKED:-}}\" > {shlex.quote(out_fc)}")],
                              1, 1, 0, 10, fresh_checked=enabled)
            with contextlib.redirect_stdout(io.StringIO()):
                r.run()
            self.assertEqual(r.results[f"fc-{tag}"]["result"], "pass")
            with open(out_fc) as fh:
                self.assertEqual(fh.read(), expected)


if __name__ == "__main__":
    unittest.main()
