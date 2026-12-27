#!/usr/bin/env python3
"""Tests for tests/window.py, with a cargo that builds nothing: every program and the doc tests run, and
whatever fails is said (./build.sh test runs it). Run with python3 -B."""
import contextlib
import hashlib
import importlib
import io
import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
import unittest.mock
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import window

parity = importlib.import_module("check-parity")  # (who reads the results)

KIT = window.WINDOW / "crates/deckhand-kit"
# (prints what $FAKE/build has and exits as $FAKE/code says; for the doc tests it says how it was called)
CARGO = '#!/bin/sh\ncase "$*" in *--doc*) echo "doc tests of $*"; exit 0 ;; esac\ncat "$FAKE/build"\nexit "$(cat "$FAKE/code")"\n'

# (a pull request whose changed files are $CHANGED's; no merge commit: ci-lanes.sh takes $BASE)
GIT = '#!/bin/sh\ncase "$*" in *HEAD^2*) exit 1 ;; diff*) exec cat "$CHANGED" ;; *fetch*gone) exit 1 ;; rev-parse*|fetch*) exit 0 ;; esac\nexit 9\n'

BUN = """<testsuites name="bun test"><testsuite name="tests/ide.test.ts" file="tests/ide.test.ts">
<testcase name="alone" classname="" file="tests/ide.test.ts"/>
<testsuite name="Git" file="tests/ide.test.ts" line="3"><testsuite name="a"><testcase name="&quot;b&quot; &amp; c" classname="a"/></testsuite>
<testcase name="fails"><failure type="AssertionError"/></testcase><testcase name="later"><skipped/></testcase><testcase name="later"/></testsuite></testsuite></testsuites>
"""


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
            env = {**os.environ, "CARGO": str(cargo), "FAKE": fake, "DECKHAND_BUILD_CACHE": "0"}
            done = subprocess.run([sys.executable, "-B", window.__file__, "deckhand-kit", "--junit", f"{fake}/junit.xml"], env=env, capture_output=True, text=True, timeout=60)
            done.ran = parity.results([f"{fake}/junit.xml"]) if Path(fake, "junit.xml").exists() else None
            return done

    def artifact(self, name, path, test=True):
        return {"reason": "compiler-artifact", "executable": path, "profile": {"test": test}, "manifest_path": str(KIT / "Cargo.toml"), "target": {"name": name, "kind": ["test"]}}

    def test_every_crate_is_in_one_part(self):
        parts = window.crates("1/2") + window.crates("2/2")
        self.assertEqual(sorted(parts), sorted(window.crates(None)))
        self.assertEqual(len(parts), len(set(parts)))
        members = {path.parent.name for path in window.WINDOW.glob("crates/*/Cargo.toml")}
        self.assertEqual(set(parts), members | {"deckhand"})
        ci = (window.WINDOW.parent / ".github/workflows/ci.yml").read_text()
        for part, times in [("1/2", 3), ("2/2", 2)]:
            self.assertEqual(ci.count(f'{{"os":"macos-15","part":"{part}"}}'), times, "nightly, all, and without the second part")

    @classmethod
    def setUpClass(cls):
        # (one for all: macOS scans each new program before its first run, up to seconds on a busy Mac)
        cls.fake = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.fake.cleanup)
        for name, script in {"git": GIT, "gh": '#!/bin/sh\necho "$GREEN"\n'}.items():
            program = Path(cls.fake.name, name)
            program.write_text(script)
            program.chmod(0o755)

    def lanes(self, *changed, event=None):
        """What ci-lanes.sh says of a pull request that changes these files, or of another event."""
        with tempfile.TemporaryDirectory() as made:
            Path(made, "changed").write_text("".join(path + "\0" for path in changed))
            env = {**os.environ, "PATH": f"{self.fake.name}:{os.environ['PATH']}", "CHANGED": f"{made}/changed", "BASE": "base", "GITHUB_EVENT_NAME": "pull_request", "RUNNER_TEMP": made, "GITHUB_OUTPUT": f"{made}/out"}
            env |= event or {}
            subprocess.run([window.WINDOW.parent / ".github/scripts/ci-lanes.sh"], env=env, check=True, capture_output=True)
            return dict(line.split("=") for line in Path(made, "out").read_text().split())

    def test_the_second_part_is_left_out_only_when_nothing_it_uses_changed(self):
        for alone in ["window/src/app.rs", "window/defaults/panels/ide/main.js", "window/defaults/keys.json", "window/crates/deckhand-shell/src/shell.rs", "tests/scripts/menu.txt"]:
            said = self.lanes(alone)
            self.assertEqual((said["window"], said["crates"]), ("true", "false"), alone)
        self.assertEqual(self.lanes("docs/TESTING.md")["window"], "false")
        for both in ["window/Cargo.lock", "window/crates/tests/program.rs", "window/crates/deckhand-shell/vendor/a.rs", ".github/workflows/ci.yml", "window/crates/deckhand-new/src/lib.rs"]:
            self.assertEqual(self.lanes("window/src/app.rs", both)["crates"], "true", both)
        for alone in window.BUILD:
            self.assertEqual(self.lanes(alone)["crates"], "true", f"{alone} builds or runs the tests: ci-lanes.sh")
        # and no crate of it needs one of the first part, or reads a file that would leave it out
        top, read = window.WINDOW.parent, set()
        for name in window.crates("2/2"):
            folder = window.WINDOW / "crates" / name
            read.add(folder / "Cargo.toml")
            self.assertIsNone(re.search(rf"(?m)^({'|'.join(window.FIRST)})\s*[.=]", (folder / "Cargo.toml").read_text()), name)
            for source in folder.rglob("*.rs"):
                text = source.read_text()
                read |= {(base / path).resolve() for path in re.findall(r'"((?:\.\./)+[\w./-]+)"', text) for base in (source.parent, folder)}
                read |= {top / path for path in re.findall(r'repo_file\("([^"]+)"', text)}
        files = {str(path.relative_to(top)) for path in read if path.is_file() and top in path.parents and top / "build" not in path.parents}
        self.assertGreater(len(files), 20)
        files.remove("docs/GUIDE.md")  # (its headings: scripts/check-docs-coverage.py looks too, whatever changed)
        for path in sorted(files):
            self.assertEqual(self.lanes(path)["crates"], "true", f"a crate of the second part reads {path}: ci-lanes.sh")

    def test_what_the_window_is_built_with_from_outside_it_starts_all_its_tests(self):
        top = window.WINDOW.parent
        outside = re.findall(r'path = "\.\./([^"]+)"', (window.WINDOW / "Cargo.toml").read_text())
        self.assertIn("vendor/tree-sitter/rust", outside)
        for folder in outside:
            self.assertTrue((top / folder / "Cargo.toml").is_file(), folder)
            said = self.lanes(f"{folder}/src/a")
            self.assertEqual((said["window"], said["crates"]), ("true", "true"), f"the window is built with {folder}: ci-lanes.sh")
            # what is not ours is compiled once for all checkouts, by the contents of its folder
            self.assertEqual(folder.startswith("vendor/"), folder in window.window_cargo.FOLDERS, f"{folder}: window_cargo.FOLDERS")
        # and with the core's grammars
        self.assertIn("crates/deckhand-syntax", outside)
        said = self.lanes("vendor/tree-sitter/grammars/javascript/src/parser.c")
        self.assertEqual((said["window"], said["crates"]), ("true", "true"), "the window is built with the grammars: ci-lanes.sh")
        # CI makes some of it look old, so that its cache is used: then the cache's key must have it
        setup = (top / ".github/actions/setup/action.yml").read_text()
        key = re.search(r"key: window-.*", setup)[0]
        vendored = [re.search(rf"{name}: .*?hashFiles\((.*?)\)", setup[setup.index(key):])[1] for name in ("key", "restore-keys")]
        self.assertEqual(*vendored, "a branch may begin with a cache of the same vendored code, and finds none: setup/action.yml")
        old = re.search(r"run: find (.*) -exec touch", setup)[1].split()
        # (all that crates/deckhand-syntax/build.rs is run for, or every run compiles the grammars again)
        self.assertLessEqual({"vendor/tree-sitter/rust", "vendor/tree-sitter/grammars", "crates/deckhand-syntax/build.rs", "crates/deckhand-syntax/scanners"}, set(old))
        for path in old:
            self.assertTrue(f"'{path}'" in key or f"'{path}/**'" in key, f"{path} looks old, and the cache's key hasn't it: setup/action.yml")

    def test_the_cores_jobs_are_left_out_only_when_the_window_alone_changed(self):
        for alone in ["window/src/app.rs", "window/Cargo.lock", "window/defaults/themes/warm.json"]:
            said = self.lanes(alone)
            self.assertEqual((said["native"], said["core"]), ("true", "false"), alone)
        for both in ["src/core/jobs.odin", "tests/unit.py", "schema/a.json", ".github/workflows/ci.yml", "build.sh", "docs/PROTOCOL.md"]:
            self.assertEqual(self.lanes("window/src/app.rs", both)["core"], "true", both)
        # and nothing of the core, the holder, the CLI or their tests names a file of the window's
        top = window.WINDOW.parent
        sources = [path for folder in ("src", "tools") for path in (top / folder).rglob("*.odin")]
        self.assertGreater(len(sources), 300)
        for path in sources:
            for line in path.read_text().splitlines():
                named = re.search(r'"(?:[^"]*/)?window/(?:src|crates|defaults|vendor)\b', line.split("//")[0])
                self.assertIsNone(named, f"{path.relative_to(top)} reads the window's files: ci-lanes.sh must start the core's jobs for them")

    def test_what_only_v2_has_starts_nothing_of_v1s(self):
        shared = [path for path in ("crates/deckhand-protocol/src/lib.rs", "crates/ghostty-sys/build.rs") if f'name = "{path.split("/")[1]}"' in (window.WINDOW / "Cargo.lock").read_text()]
        self.assertEqual(len(shared), 2)
        v2 = {"rust": ["schema/v2/protocol.gen.ts", "schema/smt/caps.json", "schema/holder-v2.json", "tests/import-v1/make.py", "tests/readonly-corpus/words.txt", "tests/fixtures.lock", "crates/deckhand-core/src/lib.rs", *shared],
              "rules": ["tests/parity/run.py", "scripts/check-parity.py", "scripts/parity_inventory.py", "scripts/check-ci.py"]}
        for lane, paths in v2.items():
            for path in paths:
                said = self.lanes(path)
                self.assertEqual((said["native"], said["core"], said["pi"], said[lane]), ("false", "false", "false", "true"), path)
        for path in ["schema/v2/protocol.gen.ts", *shared]:
            self.assertEqual({self.lanes(path)[lane] for lane in ("window", "crates", "web")}, {"true"}, path)
        self.assertEqual(self.lanes("scripts/check-ui-parity.py")["native"], "true", "that one is the window's")
        # a push to v2's trunk is looked at like a pull request, from the last one that was green. If nobody knows that one, all runs
        trunk = {"GITHUB_EVENT_NAME": "push", "GITHUB_REF": "refs/heads/feat/rust-core", "GITHUB_REPOSITORY": "a/b", "GREEN": "0123abc"}
        self.assertEqual(self.lanes("crates/deckhand-core/src/lib.rs", event=trunk), self.lanes("crates/deckhand-core/src/lib.rs"))
        self.assertEqual(self.lanes("src/core/jobs.odin", event=trunk)["core"], "true")
        for all_run in [{"GREEN": ""}, {"GREEN": "gone"}, {"GITHUB_REF": "refs/heads/main"}]:
            said = self.lanes("crates/deckhand-core/src/lib.rs", event={**trunk, **all_run})
            self.assertEqual({said[lane] for lane in said if lane != "pi"}, {"true"}, all_run)
        # and no runner starts only to look: whoever has a lane waits for the job that knows them
        ci = (window.WINDOW.parent / ".github/workflows/ci.yml").read_text()
        self.assertEqual(ci.count("run: .github/scripts/ci-lanes.sh"), 1)

    def test_the_proofs_run_when_what_they_read_changed(self):
        for changed, formal in {"schema/smt/authority.json": "true", "tests/formal/smt/run.mjs": "true", "schema/v2/protocol.gen.ts": "true", "schema/v2/agent/pi.gen.ts": "true", "schema/released-v1.json": "false"}.items():
            self.assertEqual(self.lanes(changed)["formal"], formal, changed)

    def test_the_web_clients_tests_run_when_the_core_that_they_talk_to_changed(self):
        top = window.WINDOW.parent
        folders = dict(re.findall(r'(?m)^([\w-]+) = \{ path = "([^"]+)"', (top / "Cargo.toml").read_text()))
        built, new = set(), {"crates/deckhand-sim", "crates/deckhand-client"}
        while new:
            built |= new
            uses = [part for folder in new for part in re.split(r"(?m)^(?=\[)", (top / folder / "Cargo.toml").read_text()) if re.match(r"\[(.*\.)?(build-)?dependencies\]", part)]
            new = {folders[name] for part in uses for name in re.findall(r"(?m)^([\w-]+)", part) if name in folders} - built
        self.assertLess({"crates/deckhand-core", "crates/deckhand-protocol", "crates/deckhand-holder", "crates/ghostty-sys"}, built)
        for changed in [f"{folder}/src/a" for folder in built] + ["Cargo.toml", "Cargo.lock", ".cargo/config.toml", "rust-toolchain.toml", "schema/v2/protocol.gen.ts", "web/src/main.ts"]:
            self.assertEqual(self.lanes(changed)["web"], "true", f"{changed}: ci-lanes.sh")
        for changed in ["crates/deckhand-cli/src/main.rs", "clippy.toml", "docs/TESTING.md", "schema/smt/authority.json"]:
            self.assertEqual(self.lanes(changed)["web"], "false", changed)
        self.assertRegex((top / ".github/workflows/ci.yml").read_text(), r"\n  window-defaults:\n    needs: paths\n    if: .*outputs\.web == 'true'", "the panels' tests have the same core")

    def test_all_run_in_their_crate_and_it_passes(self):
        done = self.run_with({"one": "echo in $PWD", "two": "echo two"})
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        for said in [f"in {KIT}", "deckhand-kit two: ok", f"doc tests of test --manifest-path {window.WINDOW}/Cargo.toml --locked --no-fail-fast --doc -p deckhand -p deckhand-kit"]:
            self.assertIn(said, done.stdout)
        self.assertNotIn("a program", done.stdout)

    def test_one_that_fails_fails_it_and_the_others_still_run(self):
        done = self.run_with({"one": "echo why; exit 101", "two": "echo two", "three": "echo three"})
        self.assertEqual(done.returncode, 1)
        for said in ["deckhand-kit one: FAILED (exit 101)", "why", "deckhand-kit two: ok", "deckhand-kit three: ok", "doc tests of"]:
            self.assertIn(said, done.stdout)

    def test_the_results_say_what_passed_as_the_parity_list_names_it(self):
        done = self.run_with({
            "one": "echo 'test a::b ... ok'; echo 'test c - should panic ... ok'; echo 'test d ... FAILED'; echo 'test e ... ignored, needs: x'; echo 'test f ... noise'; echo ok; echo 'test g ... ok: a line of its own'; echo FAILED; exit 101",
            "two": "echo 'test a::b ... ok'",
            "twice": "echo 'test h ... ok'; echo 'test h ... ignored'; echo 'test i ... ignored'; echo 'test i ... ok'",
            "three": "echo 'test cut::off ... ok'; exit 134"})
        self.assertEqual(done.ran, {"v2:deckhand-kit::one::a::b": True, "v2:deckhand-kit::one::c": True, "v2:deckhand-kit::one::d": False, "v2:deckhand-kit::two::a::b": True, "v2:deckhand-kit::three::cut::off": False})

    def test_a_panels_test_is_named_by_its_file_and_its_groups(self):
        with tempfile.TemporaryDirectory() as fake:
            bun = Path(fake, "bun")
            bun.write_text(f"#!/bin/sh\ncat > \"${{3#--reporter-outfile=}}\" <<'END'\n{BUN}END\nexit 1\n")
            bun.chmod(0o755)
            with unittest.mock.patch.dict(os.environ, PATH=f"{fake}:{os.environ['PATH']}"):
                self.assertEqual(window.panels(f"{fake}/junit.xml"), 1)
            file = "v2:window/defaults/tests/ide.test.ts"
            self.assertEqual(parity.results([f"{fake}/junit.xml"]), {f"{file}::alone": True, f"{file}::Git > a > \"b\" & c": True, f"{file}::Git > fails": False})

    def test_a_build_that_fails_or_has_no_tests_fails_it(self):
        self.assertEqual(self.run_with({"one": "echo one"}, code=101).returncode, 1)
        none = self.run_with({})
        self.assertEqual((none.returncode, "no test program" in none.stderr), (1, True))

    def test_who_doesnt_say_which_app_it_started_fails(self):
        with tempfile.NamedTemporaryFile() as app, contextlib.redirect_stdout(io.StringIO()) as printed:
            app.write(b"an app")
            app.flush()
            for app_said, passed in [(hashlib.sha256(b"an app").hexdigest(), True), (hashlib.sha256(b"yesterday's").hexdigest(), False)]:
                self.assertIs(window.run("tests", ["echo", f"the fake app: sha256 {app_said}"], "/", app=app.name)[2], passed)
        self.assertIn("it doesn't say that it started", printed.getvalue())

    def test_another_app_than_this_checkouts_is_an_error(self):
        with tempfile.TemporaryDirectory() as folder:
            built, same, other = (Path(folder, name) for name in ["built", "same", "other"])
            for path, what in [(built, "an app"), (same, "an app"), (other, "yesterday's")]:
                path.write_text(what)
            cargo = ["echo", json.dumps({"executable": str(built)})]
            with unittest.mock.patch.object(window.window_cargo, "toolchain", return_value=(cargo, None)):
                for said in [None, str(same)]:
                    self.assertEqual(window.fake_app(said), str(built))
                for said in [str(other), f"{folder}/nowhere"]:
                    with self.assertRaisesRegex(SystemExit, "isn't this checkout's"):
                        window.fake_app(said)

    def test_what_a_program_leaves_running_is_not_waited_for(self):
        done = self.run_with({"one": "sleep 30 & echo $!"})
        self.assertEqual(done.returncode, 0)
        left = next(int(line) for line in done.stdout.splitlines() if line.isdigit())
        os.kill(left, 9)  # (it is there still: waited for, it would be gone)


if __name__ == "__main__":
    unittest.main()
