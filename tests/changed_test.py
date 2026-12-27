#!/usr/bin/env python3
"""Tests for `./build.sh test --changed` (tests/changed.py) and `tests/window.py --changed`: what a change
can affect is run, and a job is known to build.sh. Builds nothing. Run with python3 -B."""
import re
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import changed
import window

ROOT = Path(__file__).resolve().parent.parent


class Changed(unittest.TestCase):
    def test_the_jobs_are_build_shs(self):
        text = (ROOT / "build.sh").read_text()
        started = re.findall(r"^\s*(?:\w+\) |\[ .* \|\| )?test_job ([\w-]+) ", text, re.M)
        self.assertEqual(sorted(changed.JOBS), sorted(set(started) - {"unit-build", "unit-small"}))

    def test_what_a_change_can_affect_runs(self):
        for file, jobs in {
            "window/src/app.rs": {"window", "guards", "runner-tests"},
            "window/defaults/panels/ide/main.js": {"window", "window-defaults", "guards", "runner-tests"},
            "src/core/panes.odin": {"hooks", "unit", "javascript", "guards", "link-check", "runner-tests", "targets"},
            "src/trust/trust.odin": {"hooks", "unit", "guards", "link-check", "wires", "runner-tests", "targets"},
            "tests/cmd/any.cmd": {"hooks", "unit", "wires", "guards", "runner-tests"},
            "tests/unit.py": {"hooks", "unit", "guards", "runner-tests"},
            "tests/ghostty_test.odin": {"hooks", "unit", "wires", "guards", "runner-tests", "bindings"},
            "README.md": {"guards"},
            "web/src/state.ts": {"guards"},
            "web/src/app/atlas_wire.gen.ts": {"hooks", "unit", "guards"},
            "build.sh": set(changed.JOBS),
            "vendor/sqlite/sqlite3.c": set(changed.JOBS),
            "schema/smt/caps.json": {"guards"},
            "tests/import-v1/make.py": {"guards", "runner-tests"},
            "tests/readonly-corpus/words.txt": {"guards", "runner-tests"},
            "schema/released-v1.json": {"hooks", "unit", "window", "wires", "guards"},
            "a/new/place.txt": {"hooks", "unit", "guards"},
        }.items():
            self.assertEqual(set(changed.jobs([file])), jobs, file)

    def test_only_a_test_file_runs_only_its_tests(self):
        self.assertEqual(changed.jobs(["src/core/panes_test.odin"])["unit"], "--file panes_test")
        for more in ["src/core/panes.odin", "src/core/testkit_test.odin", "tests/cmd/any.cmd", "src/core/gone_test.odin", "tests/unit.py"]:
            self.assertEqual(changed.jobs(["src/core/panes_test.odin", more])["unit"], "", more)

    def test_a_crate_is_affected_by_all_it_uses(self):
        every = set(window.crates(None))
        of = lambda *files: window.affected(files)
        self.assertEqual(of("window/src/app.rs"), {"deckhand": None})
        self.assertEqual(set(of("window/crates/deckhand-shell/src/shell.rs")), {"deckhand", "deckhand-shell"})
        self.assertEqual(set(of("window/crates/deckhand-shell/vendor/gpui-shell/src/lib.rs")), {"deckhand", "deckhand-shell"})
        self.assertEqual(every - set(of("window/crates/deckhand-kit/src/primitives.rs")), {"deckhand-core-client", "deckhand-find", "deckhand-surfaces", "deckhand-wire"})
        # what cargo says of the crates, said by their Cargo.toml: every one ends in the window
        for name in every:
            self.assertIn("deckhand", of(f"window/crates/{name}/src/any.rs") if name != "deckhand" else of("window/src/any.rs"))
        for whole in ["window/Cargo.lock", "window/Cargo.toml", "window/vendor/gpui-fast/src/app.rs", "window/crates/tests/budget.rs", "tests/window.py", "scripts/window_cargo.py",
                      "crates/ghostty-sys/build.rs", "crates/deckhand-trust/src/lib.rs"]:  # (the last two: shared with the core)
            self.assertEqual(set(of(whole)), every, whole)
        self.assertEqual(of("crates/deckhand-core/src/lib.rs"), {})

    def test_a_file_outside_that_a_crate_names_affects_it(self):
        for file, crates in {"tests/vt-corpus/ls.bin": {"deckhand-terminal", "deckhand"}, "src/native/frames_macos.m": {"deckhand-surfaces", "deckhand"}, "docs/GUIDE.md": {"deckhand-kit"}, "src/core/mod_caller.odin": {"deckhand"}, "tests/scripts/menu.txt": {"deckhand"}, "schema/released-v1.json": {"deckhand"}, "vendor/cef/VERSION": {"deckhand-browser", "deckhand"}, "window/defaults/panels/any.js": {"deckhand-shell", "deckhand"}}.items():
            self.assertLessEqual(crates, set(window.affected([file])), file)
        self.assertEqual(window.affected(["src/core/panes.odin", "README.md", "web/src/state.ts"]), {})

    def test_a_program_of_tests_alone_is_run_alone(self):
        shells, common = "window/crates/deckhand-kit/tests/shells.rs", "window/crates/deckhand-editor/tests/common/mod.rs"
        self.assertEqual(window.affected([shells]), {"deckhand-kit": {"shells"}})
        self.assertEqual(window.affected([shells, "window/crates/deckhand-kit/tests/scripted.rs"]), {"deckhand-kit": {"shells", "scripted"}})
        self.assertEqual(window.affected([common, "window/crates/deckhand-editor/tests/views.rs"]), {"deckhand-editor": None})
        self.assertIsNone(window.affected([shells, "window/crates/deckhand-kit/src/primitives.rs"])["deckhand-kit"])


if __name__ == "__main__":
    unittest.main()
