#!/usr/bin/env python3
"""Tests for tests/scenes.py: the --changed selection and the build freshness check (./build.sh test
runs it; no git, no app). Run with python3 -B (no __pycache__ in tests/)."""
import os
import sys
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

    def test_area_specific_files_are_not_in_core_and_map_to_their_scenes(self):
        expected = {
            "src/core/login_env.odin": {"fish-shell", "login-path", "pi-login-lookup"},
            "src/core/harness.odin": {"codex", "copilot", "claude-wait", "claude-accounts", "fish-shell", "login-path", "pi-login-lookup", "menus"},
            "src/core/pi_integration.odin": {"pi-chat-start", "reload", "reload-separate", "agent"},
            "src/theme.odin": {"polish", "panels", "restore"},
            "src/font.odin": {"polish", "editor", "markdown"},
            "src/icons.odin": {"buttons", "sidebar", "polish"},
        }
        for path, must_cover in expected.items():
            self.assertFalse(any(scenes.fnmatch.fnmatchcase(path, g) for g in self.special["@core"]), path)
            covering = {s.name for s in self.all if s.covers(path)}
            self.assertTrue(must_cover <= covering, f"{path}: expected {must_cover} <= {covering}")
        for core_file in ("src/main.odin", "src/core/commands.odin", "src/core/state.odin", "src/ui.odin",
                          "src/core/inbox.odin", "src/core/events.odin"):
            self.assertTrue(any(scenes.fnmatch.fnmatchcase(core_file, g) for g in self.special["@core"]), core_file)

    def test_strip_comment_ignores_line_comments_but_keeps_urls_in_strings(self):
        self.assertEqual(scenes.strip_comment("foo() // mentions browser_open and machine_id"), "foo() ")
        self.assertEqual(scenes.strip_comment("// pure comment about claude"), "")
        self.assertEqual(scenes.strip_comment('url := "https://example.com/browser" // trailing comment'),
                         'url := "https://example.com/browser" ')
        self.assertEqual(scenes.strip_comment('s := "escaped \\" // still string" // comment'),
                         's := "escaped \\" // still string" ')
        self.assertEqual(scenes.strip_comment("raw := `a // b` // comment"), "raw := `a // b` ")

    def test_mentions_requires_identifier_boundaries(self):
        self.assertTrue(scenes.mentions("browser_open(x)", "browser"))
        self.assertTrue(scenes.mentions("open_browser", "browser"))
        self.assertTrue(scenes.mentions("case .claude:", "claude"))
        self.assertFalse(scenes.mentions("panel_action_on_event", "panes"))
        self.assertFalse(scenes.mentions("agents_md_propose", "agent"))
        self.assertFalse(scenes.mentions("subworktree_remove", "worktrees"))
        self.assertFalse(scenes.mentions("rebrowser", "browser"))

    def test_generic_stems_are_filtered_from_area_stems(self):
        for scene_name, forbidden in (
            ("app-tab", "frames"),
            ("buttons", "actions"),
            ("agent", "home"),
            ("bell", "toast"),
            ("keep-sessions", "term"),
            ("remote-link", "socket"),
        ):
            stems = scenes.area_stems(self.by_name[scene_name])
            self.assertNotIn(forbidden, stems, f"{scene_name}: generic stem {forbidden!r} should be filtered")
        # Real plural feature stems stay in area_stems (matching plural, not generic singular)
        for scene_name, kept in (
            ("changes", "changes"),
            ("files", "files"),
            ("browser-g", "panes"),
            ("sidebar", "titles"),
            ("worktrees", "worktrees"),
            ("browser-a", "browser"),
            ("remote-link", "machines"),
        ):
            stems = scenes.area_stems(self.by_name[scene_name])
            self.assertIn(kept, stems, f"{scene_name}: stem {kept!r} should be kept")

    def test_plural_feature_stems_match_plural_but_not_generic_singular(self):
        # Plural feature stems match their real identifiers
        self.assertTrue(scenes.mentions("changes_discard", "changes"))
        self.assertTrue(scenes.mentions("ui_changes", "changes"))
        self.assertTrue(scenes.mentions("files_open", "files"))
        self.assertTrue(scenes.mentions("files_drops", "files"))
        self.assertTrue(scenes.mentions("titles_refresh", "titles"))
        self.assertTrue(scenes.mentions("panes_split", "panes"))
        # Generic singular forms do NOT match plural feature stems
        self.assertFalse(scenes.mentions("changed", "changes"))
        self.assertFalse(scenes.mentions("state_change", "changes"))
        self.assertFalse(scenes.mentions("file_path", "files"))
        self.assertFalse(scenes.mentions("open_file", "files"))
        self.assertFalse(scenes.mentions("window_title", "titles"))
        self.assertFalse(scenes.mentions("active_pane", "panes"))
        self.assertFalse(scenes.mentions("panel_action", "panes"))
        # End-to-end core_pick checks
        changes_case = """package core
run_cmd :: proc(c: Cmd) {
\tswitch x in c {
\tcase Changes_Discard:
\t\tdiscard_now()
\t}
}
"""
        text = "discard_now()\n" + "\n".join(scenes.enclosing_names(changes_case.split("\n"), 5))
        self.assertEqual(scenes.core_pick(self.by_name["changes"], text), "changes")
        self.assertEqual(scenes.core_pick(self.by_name["files"], "files_open(x)"), "files")
        self.assertIsNone(scenes.core_pick(self.by_name["files"], "file_path"))
        self.assertIsNone(scenes.core_pick(self.by_name["changes"], "state_change"))
        self.assertIsNone(scenes.core_pick(self.by_name["sidebar"], "window_title"))
        self.assertIsNone(scenes.core_pick(self.by_name["browser-g"], "active_pane"))

    def test_enclosing_names_stops_at_closed_blocks_and_top_level_braces(self):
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
        # Line 8 ("after_switch()") is after the closed switch: must see first_proc, NOT .claude/.copilot
        after_sw = scenes.enclosing_names(lines, 8)
        self.assertIn("first_proc", after_sw)
        self.assertNotIn(".claude", after_sw)
        self.assertNotIn(".copilot", after_sw)
        # Line 12 ("do_other()") is in second_proc after first_proc's top-level `}`
        in_second = scenes.enclosing_names(lines, 12)
        self.assertEqual(in_second, ["second_proc"])

    def test_narrow_pair_isolates_edited_clause_on_single_line(self):
        old = "test_event = proc(ev: Event) {files_drops_on_event(ev); action_item_on_event(ev); autotest_on_event(ev)}"
        new = "test_event = proc(ev: Event) {files_drops_on_event(ev); action_item_on_event(ev); investigate_on_event(ev); autotest_on_event(ev)}"
        a, b = scenes._narrow_pair(old, new)
        joined = (a + "\n" + b).lower()
        self.assertIn("investigate_on_event", joined)
        self.assertNotIn("files_drops_on_event", joined)
        self.assertNotIn("action_item_on_event", joined)
        # Editing an argument keeps its enclosing call name
        a2, b2 = scenes._narrow_pair("browser_open(a)", "browser_open(b)")
        self.assertIn("browser_open", a2)
        self.assertIn("browser_open", b2)
        # Constant, struct field, brace body, and numeric-only ternary edits preserve their identifiers
        for old_ln, new_ln, ident in (
            ("WORKTREE_MAX :: 8", "WORKTREE_MAX :: 16", "worktree_max"),
            ("\tbrowser_tabs: [dynamic]u64,", "\tbrowser_tabs: [dynamic]u32,", "browser_tabs"),
            ("if c.browser {x = 1}", "if c.browser {x = 2}", "browser"),
            ("x := c.browser ? 1 : 2", "x := c.browser ? 1 : 3", "browser"),
        ):
            na, nb = scenes._narrow_pair(old_ln, new_ln)
            self.assertIn(ident, (na + "\n" + nb).lower(), f"{old_ln!r} -> {new_ln!r}")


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
        # Synthetic commands have no cores. Never inspect or sweep the host's processes.
        sweep = patch.object(scenes, "core_sweep", return_value=0)
        self.sweep = sweep.start()
        self.addCleanup(sweep.stop)
        sample = patch.object(scenes.Runner, "sample_memory", return_value=None)
        sample.start()
        self.addCleanup(sample.stop)
        discovery = patch.object(scenes.subprocess, "run", return_value=SimpleNamespace(stdout=""))
        self.discovery = discovery.start()
        self.addCleanup(discovery.stop)

    def tearDown(self):
        import shutil
        scenes.LOGS = self.logs
        shutil.rmtree(self.tmp)

    def scene(self, name, command):
        return scenes.Scene(name, "full", set(), 1, [], command)

    def test_a_killed_scene_is_not_retried(self):
        import io, contextlib
        r = scenes.Runner([self.scene("hang", "sleep 30")], 1, 1, 1, 0.05)
        with contextlib.redirect_stdout(io.StringIO()):
            r.run()
        res = r.results["hang"]
        self.assertEqual(res["result"], "FAIL")
        self.assertTrue(res["killed"])
        self.assertEqual(len(res["times"]), 1, "no second try after a timeout kill")

    def test_the_budget_leaves_the_rest_unstarted(self):
        import io, contextlib, signal, subprocess, time
        r = scenes.Runner([self.scene("a", "sleep 3"), self.scene("b", "true")], 1, 1, 0, 0,
                          budget=1.0)
        # Dispatch uses almost the whole budget. Check the actual wait and child exit,
        # not wall time that includes scheduling and cleanup after the kill.
        children = []
        popen = subprocess.Popen

        def launch(args, **kwargs):
            p = popen(args, **kwargs)
            if args[0] == "/bin/sh":
                children.append(p)
                p.wait = Mock(wraps=p.wait)
                clock.monotonic.return_value = 31 / 32
            return p

        def sweep(scene, *after):
            clock.monotonic.return_value = 3 if after else 15 / 16
            return 0

        self.sweep.side_effect = sweep
        self.discovery.side_effect = OSError("discovery unavailable")
        with patch.object(scenes, "time", wraps=time) as clock, patch.object(subprocess, "Popen", launch), \
                contextlib.redirect_stdout(io.StringIO()):
            clock.monotonic.return_value = 0
            try:
                r.run()
                self.assertEqual(len(children), 1)
                self.assertEqual(children[0].returncode, -signal.SIGKILL)
            finally:
                for p in children:
                    if p.poll() is None:
                        p.kill()
                        p.wait(timeout=2)
        with open(os.path.join(self.tmp, "a.log")) as fh:
            self.assertIn("discovery unavailable", fh.read())
        self.assertEqual(children[0].wait.call_args_list[0].args, (1 / 32,))
        self.assertEqual(r.results["a"]["result"], "FAIL")
        self.assertTrue(r.results["a"]["killed"])
        self.assertEqual(r.results["b"]["result"], "NOT RUN")
        self.assertEqual(r.results["b"]["times"], [])

    def test_unconfirmed_child_stops_dispatch(self):
        import contextlib, io, signal, subprocess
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
        import contextlib, io
        cmd = "sh -c 'echo ${DECKHAND_SCRIPT_STEP##*/} > \"$DECKHAND_SCRIPT_STEP\"; exit 1'"
        chosen = [self.scene("missing", "true"), self.scene("retry", cmd)]

        def sweep(scene=None, *after):
            if scene and scene.name == "missing":
                raise OSError("setup failed before log creation")
            return 0

        replace = os.replace

        def fail_promotion(src, dst):
            if src.endswith(".retry.log"):
                raise OSError("promotion failed")
            replace(src, dst)

        self.sweep.side_effect = sweep
        argv = ["scenes.py", "--all", "--no-build", "-j", "1", "--soft-tier", "full"]
        with patch.object(scenes, "load", return_value=(chosen, {})), patch.object(sys, "argv", argv), \
                patch.object(scenes, "select", return_value=chosen), patch.object(os, "umask"), \
                patch.object(scenes, "TIMES", self.tmp), patch.object(scenes, "GHA", True), patch.object(os, "chdir"), \
                patch.object(os, "replace", fail_promotion), \
                contextlib.redirect_stdout(io.StringIO()) as out:
            scenes.main()
        self.assertIn("log unavailable", out.getvalue())
        self.assertIn("::warning::scene retry failed", out.getvalue())
        self.assertIn("retry.retry.step; runner: promotion failed", out.getvalue())
        for name in ("retry.log", "retry.retry.log"):
            with open(os.path.join(self.tmp, name)) as fh:
                self.assertIn("exit 1 after", fh.read())

    def test_budget_expires_during_setup(self):
        import io, contextlib, subprocess, time
        # Even a worker already dispatched must not launch past the deadline. If a
        # retry misses it, the original failure and log still count.
        for started, expected in ((0, "NOT RUN"), (1, "FAIL")):
            with self.subTest(started=started), patch.object(scenes, "time", wraps=time) as clock, \
                    patch.object(subprocess, "Popen", wraps=subprocess.Popen) as launch, \
                    contextlib.redirect_stdout(io.StringIO()):
                clock.monotonic.return_value = 0

                def sweep(scene, *after):
                    if not after and launch.call_count == started:
                        clock.monotonic.return_value = 1
                    return 0

                self.sweep.side_effect = sweep
                cmd = "sh -c 'echo original > \"$DECKHAND_SCRIPT_STEP\"; exit 1'"
                r = scenes.Runner([self.scene("late", cmd)], 1, 1, 1, 0, budget=1.0)
                r.run()
                self.assertEqual(launch.call_count, started)
                res = r.results["late"]
                self.assertEqual(res["result"], expected)
                self.assertEqual(len(res["times"]), started)
                log = os.path.join(self.tmp, "late.log")
                if started:
                    self.assertEqual(res["step"], "original")
                    self.assertEqual(scenes.last_step("late"), "original")
                    with open(log) as fh:
                        self.assertIn("exit 1", fh.read())
                else:
                    self.assertFalse(os.path.exists(log))

    def test_cancellation_file_errors_release_the_worker(self):
        import io, contextlib, time
        # Call the worker directly: a missed notify must fail, not hang the scheduler.
        for retry in (False, True):
            with self.subTest(retry=retry), patch.object(scenes, "time", wraps=time) as clock, \
                    contextlib.redirect_stdout(io.StringIO()):
                clock.monotonic.return_value = 0
                cmd = "sh -c 'echo original > \"$DECKHAND_SCRIPT_STEP\"; exit 1'"
                scene = self.scene("race", cmd)
                r = scenes.Runner([scene], 1, 1, 1, 1, budget=1.0)
                r.running[scene.name] = r.pending.pop()
                remove = os.remove
                self.sweep.reset_mock()

                def expire_during_header():
                    if not retry or self.sweep.call_count == 3:  # before, after, before retry
                        clock.monotonic.return_value = 1
                    return (0, 0, 0)

                def cleanup(path):
                    if path.endswith(".log"):
                        if retry:
                            raise PermissionError("cleanup refused")
                        remove(path)  # already gone when the worker removes it
                    remove(path)

                with patch.object(os, "getloadavg", expire_during_header), patch.object(os, "remove", cleanup), \
                        patch.object(r.cv, "notify_all", wraps=r.cv.notify_all) as notify:
                    r.run_one(scene)
                self.assertFalse(r.running)
                notify.assert_called_once()
                res = r.results[scene.name]
                self.assertEqual(res["result"], "FAIL" if retry else "NOT RUN")
                self.assertEqual(len(res["times"]), int(retry))
                if retry:
                    self.assertIn("cleanup refused", res["step"])
                    self.assertEqual(scenes.last_step("race"), "original")
                    with open(os.path.join(self.tmp, "race.log")) as fh:
                        self.assertIn("exit 1", fh.read())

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

    def test_fresh_checked_exports_env_only_when_enabled(self):
        import io, contextlib, shlex
        old = os.environ.pop("DECKHAND_FRESH_CHECKED", None)
        try:
            for inherited, enabled, expected in ((None, True, "1"), (None, False, ""), ("1", False, "")):
                if inherited is None:
                    os.environ.pop("DECKHAND_FRESH_CHECKED", None)
                else:
                    os.environ["DECKHAND_FRESH_CHECKED"] = inherited
                tag = f"{inherited or 'unset'}-{enabled}"
                out = os.path.join(self.tmp, f"fresh-{tag}.txt")
                cmd = f"printf '%s' \"${{DECKHAND_FRESH_CHECKED:-}}\" > {shlex.quote(out)}"
                r = scenes.Runner([self.scene(f"fc-{tag}", cmd)], 1, 1, 0, 10, core_env="0",
                                  fresh_checked=enabled)
                with contextlib.redirect_stdout(io.StringIO()):
                    r.run()
                self.assertEqual(r.results[f"fc-{tag}"]["result"], "pass")
                with open(out) as fh:
                    self.assertEqual(fh.read(), expected)
        finally:
            if old is None:
                os.environ.pop("DECKHAND_FRESH_CHECKED", None)
            else:
                os.environ["DECKHAND_FRESH_CHECKED"] = old


if __name__ == "__main__":
    unittest.main()
