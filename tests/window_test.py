#!/usr/bin/env python3
"""Tests for tests/window.py, with a cargo that builds nothing: every program and the doc tests run, and
whatever fails is said (./build.sh test runs it). Run with python3 -B."""
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import window

KIT = window.WINDOW / "crates/deckhand-kit"
# (prints what $FAKE/build has and exits as $FAKE/code says; for the doc tests it says how it was called)
CARGO = '#!/bin/sh\ncase "$*" in *--doc*) echo "doc tests of $*"; exit 0 ;; esac\ncat "$FAKE/build"\nexit "$(cat "$FAKE/code")"\n'


class Window(unittest.TestCase):
    def run_with(self, programs, code=0):
        """Runs it for one crate whose test programs are these shell scripts, by name."""
        with tempfile.TemporaryDirectory() as fake:
            lines = [{"reason": "build-script-executed"}, self.artifact("a program", "/nowhere", test=False)]
            for name, script in programs.items():
                path = Path(fake, name)
                path.write_text("#!/bin/sh\n" + script)
                path.chmod(0o755)
                lines.append(self.artifact(name, str(path)))
            Path(fake, "build").write_text("".join(json.dumps(line) + "\n" for line in lines))
            Path(fake, "code").write_text(str(code))
            cargo = Path(fake, "cargo")
            cargo.write_text(CARGO)
            cargo.chmod(0o755)
            env = {**os.environ, "CARGO": str(cargo), "FAKE": fake}
            return subprocess.run([sys.executable, "-B", window.__file__, "deckhand-kit"], env=env, capture_output=True, text=True, timeout=60)

    def artifact(self, name, path, test=True):
        return {"reason": "compiler-artifact", "executable": path, "profile": {"test": test}, "manifest_path": str(KIT / "Cargo.toml"), "target": {"name": name, "kind": ["test"]}}

    def test_every_crate_is_in_one_part(self):
        parts = window.crates("1/2") + window.crates("2/2")
        self.assertEqual(sorted(parts), sorted(window.crates(None)))
        self.assertEqual(len(parts), len(set(parts)))
        members = {path.parent.name for path in window.WINDOW.glob("crates/*/Cargo.toml")}
        self.assertEqual(set(parts), members | {"deckhand"})
        ci = (window.WINDOW.parent / ".github/workflows/ci.yml").read_text()
        for part in ["1/2", "2/2"]:
            self.assertEqual(ci.count(f'{{"os":"macos-15","part":"{part}"}}'), 2, "nightly and in pull requests")

    def test_all_run_in_their_crate_and_it_passes(self):
        done = self.run_with({"one": "echo in $PWD", "two": "echo two"})
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        for said in [f"in {KIT}", "deckhand-kit two: ok", "doc tests of test --locked --no-fail-fast --doc -p deckhand-kit"]:
            self.assertIn(said, done.stdout)
        self.assertNotIn("a program", done.stdout)

    def test_one_that_fails_fails_it_and_the_others_still_run(self):
        done = self.run_with({"one": "echo why; exit 101", "two": "echo two", "three": "echo three"})
        self.assertEqual(done.returncode, 1)
        for said in ["deckhand-kit one: FAILED (exit 101)", "why", "deckhand-kit two: ok", "deckhand-kit three: ok", "doc tests of"]:
            self.assertIn(said, done.stdout)

    def test_a_build_that_fails_or_has_no_tests_fails_it(self):
        self.assertEqual(self.run_with({"one": "echo one"}, code=101).returncode, 1)
        none = self.run_with({})
        self.assertEqual((none.returncode, "no test program" in none.stderr), (1, True))

    def test_what_a_program_leaves_running_is_not_waited_for(self):
        done = self.run_with({"one": "sleep 30 & echo $!"})
        self.assertEqual(done.returncode, 0)
        left = next(int(line) for line in done.stdout.splitlines() if line.isdigit())
        os.kill(left, 9)  # (it is there still: waited for, it would be gone)


if __name__ == "__main__":
    unittest.main()
