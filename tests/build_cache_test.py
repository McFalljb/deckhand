#!/usr/bin/env python3
"""Tests for what a build leaves out (scripts/odin_build.py, window_cargo.py, made.py): whatever a
program is made of builds it again when it changes. With a compiler and a target folder that are
stand-ins, but for one check against the real Odin's own list. Run with python3 -B."""
import fcntl
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
import unittest.mock
from pathlib import Path

OLD_BUILD = 1577836800
ONE, TWO, OLD, OURS = "1" * 16, "2" * 16, "0" * 16, "f" * 16
ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))
import odin_build
import window_cargo

# an odin that writes down that it ran, and what $LISTED says it read
ODIN = """#!/usr/bin/env python3
import json, os, sys
if sys.argv[1] == "version": print("odin version fake"); sys.exit()
said = dict(a.split(":", 1) for a in sys.argv if ":" in a)
open("compiled", "a").write("x")
if os.path.exists("broken"): sys.exit(1)
open(said["-out"], "w").write("binary")
if "-export-dependencies-file" in said:
    json.dump({"load_files": [], "source_files": [os.path.abspath(p) for p in json.loads(os.environ.get("LISTED", "[]"))]}, open(said["-export-dependencies-file"], "w"))
"""
MAIN = """package app
import "core:fmt"
import lib "../lib"
foreign import native {"../../build/n.a", "system:z"}
// #load("nowhere.txt")
PAGE :: #load("page.html", string)
when #exists("../../web/index.html") { FILES := #load_directory("../../web") }
"""


class Odin(unittest.TestCase):
    def setUp(self):
        made = tempfile.TemporaryDirectory()
        self.addCleanup(made.cleanup)
        self.root = Path(made.name).resolve()
        for path, text in {"src/app/main.odin": MAIN, "src/app/page.html": "page", "src/lib/lib.odin": "package lib", "src/other/o.odin": "package other", "build/n.a": "native", "bin/odin": ODIN}.items():
            self.write(path, text)
        (self.root / "bin/odin").chmod(0o755)
        (self.root / "scripts").mkdir()
        shutil.copy(ROOT / "scripts/odin_build.py", self.root / "scripts/odin_build.py")
        self.env = {k: v for k, v in os.environ.items() if k not in ("DECKHAND_RELEASE", "SIGNED_AS", "ODIN_ROOT")}
        self.env["PATH"] = f"{self.root}/bin:{self.env['PATH']}"

    def write(self, path, text):
        (self.root / path).parent.mkdir(parents=True, exist_ok=True)
        (self.root / path).write_text(text)

    def run_it(self, *args, **env):
        return subprocess.run([sys.executable, "-B", "scripts/odin_build.py", *args], cwd=self.root, env={**self.env, **env}, capture_output=True, text=True)

    def builds(self, *flags, **env):
        """Whether a build of the app compiles it."""
        before = len(self.read("compiled"))
        done = self.run_it("app", "src/app", "-o:none", *flags, **env)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.run_it("--installed", "app")
        self.assertEqual(self.read("build/app"), "binary")
        return len(self.read("compiled")) > before

    def read(self, path):
        return (self.root / path).read_text() if (self.root / path).exists() else ""

    def test_nothing_changed_builds_nothing(self):
        self.assertTrue(self.builds())
        self.assertFalse(self.builds())
        os.utime(self.root / "src/app/main.odin")  # (only its time)
        self.write("src/other/o.odin", "package other // not part of it")
        self.assertFalse(self.builds())

    def test_whatever_it_is_made_of_builds_it_and_back_again(self):
        for path in ["src/app/main.odin", "src/app/page.html", "src/lib/lib.odin", "build/n.a", "src/lib/new.odin", "src/app/new_test.odin", "web/index.html", "web/app.js"]:
            self.builds()
            file = self.root / path
            was, times = self.read(path), None
            if file.exists():
                times = file.stat()
            self.write(path, was + "\n//" if path.endswith(".odin") else was + "x")
            if times:
                os.utime(file, ns=(times.st_atime_ns, times.st_mtime_ns))  # (the time does not tell)
            self.assertTrue(self.builds(), path)
            self.assertFalse(self.builds(), path)
            if times:
                self.write(path, was)
                self.assertTrue(self.builds(), f"{path} back")
        (self.root / "web/app.js").unlink()
        self.assertTrue(self.builds(), "a file gone from a folder")

    def test_other_flags_another_signer_or_another_compiler_build_it(self):
        self.builds()
        self.assertTrue(self.builds("-define:A=1"))
        self.assertTrue(self.builds("-define:A=1", SIGNED_AS="me"))
        self.write("bin/odin", ODIN + "#")
        self.assertTrue(self.builds("-define:A=1", SIGNED_AS="me"))

    def test_a_binary_somebody_else_put_there_is_not_it(self):
        self.builds()
        self.write("build/app", "another branch's")
        self.assertTrue(self.builds())
        (self.root / "build/app").unlink()
        self.assertTrue(self.builds())

    def test_a_release_always_compiles(self):
        self.builds()
        self.assertTrue(self.builds(DECKHAND_RELEASE="1"))

    def test_one_that_cannot_be_read_always_builds(self):
        self.write("src/lib/lib.odin", "package lib\nX :: #load(NAME)")
        self.assertTrue(self.builds())
        self.assertTrue(self.builds())
        self.write("src/lib/lib.odin", "package lib")
        listed = json.dumps(["src/app/main.odin", "src/other/o.odin"])
        self.assertTrue(self.builds(LISTED=listed), "Odin read a file that was not found here")
        self.assertTrue(self.builds(LISTED=listed))

    def test_a_build_that_fails_leaves_the_last_one_and_is_tried_again(self):
        self.builds()
        self.write("src/app/main.odin", MAIN + "//")
        self.write("broken", "")
        self.assertEqual(self.run_it("app", "src/app", "-o:none").returncode, 1)
        self.assertEqual((self.read("build/app"), (self.root / "build/.app.new").exists()), ("binary", False))
        (self.root / "broken").unlink()
        self.assertTrue(self.builds())

    def test_the_repositorys_programs_can_be_read(self):
        found = odin_build.inputs("src/coremain", ROOT)
        for path in ["src/coremain/main.odin", "src/core/commands.odin", "src/trust/trust.odin", "docs/GUIDE.md", "web/dist/index.html", "build/ts.a", "build/dh_coremain.a", "vendor/libghostty-vt/aarch64-macos/lib/libghostty-vt.a"]:
            self.assertIn(path, found)
        self.assertLessEqual(set(odin_build.inputs("src/core", ROOT)), set(found))
        for package in ["src/holder", "src/core", "src/js_sandbox", "tools/deckhand-cli", "tools/deckhand-mod-host", "tests/fake-app"]:
            odin_build.inputs(package, ROOT)


@unittest.skipUnless(sys.platform == "darwin", "copies on write are a Mac's")
class Kept(unittest.TestCase):
    def setUp(self):
        made = tempfile.TemporaryDirectory(dir="/tmp")
        self.addCleanup(made.cleanup)
        self.top = Path(made.name).resolve()
        self.kept = self.top / "kept"

    def checkout(self, name, target=True):
        root = self.top / name
        for path in [*window_cargo.FILES, *(f"{folder}/a.rs" for folder in window_cargo.FOLDERS)]:
            (root / path).parent.mkdir(parents=True, exist_ok=True)
            (root / path).write_text(path)
        if target:
            for path, text in {
                "debug/.cargo-lock": "", ".rustc_info.json": "{}", "debug/incremental/kit-1/x": "", "debug/deckhand": "ours",
                f"debug/deps/libserde-{ONE}.rlib": "serde", f"debug/deps/libdeckhand_kit-{OURS}.rlib": "ours", f"debug/deps/deckhand-{OURS}": "ours", f"debug/deps/libghostty_sys-{OURS}.rlib": "ours",
                f"debug/deps/libserde-{OLD}.rlib": "an older one", f"debug/deps/libproptest-{TWO}.rlib": "tests",
                f"debug/build/gpui-{ONE}/output": f"cargo::metadata=root={root}/window/vendor/gpui", f"debug/build/deckhand-editor-{ONE}/output": "", f"debug/build/ghostty-sys-{OURS}/output": f"{root}",
                f"debug/.fingerprint/serde-{ONE}/lib-serde": "", f"debug/.fingerprint/deckhand-editor-{ONE}/run-build-script-build-script-build": "",
                f"debug/.fingerprint/deckhand-editor-{OURS}/lib-deckhand_editor": "", f"debug/.fingerprint/ghostty-sys-{OURS}/run-build-script-build-script-build": "",
            }.items():
                (root / "window/target" / path).parent.mkdir(parents=True, exist_ok=True)
                (root / "window/target" / path).write_text(text)
        return root

    def keep(self, root, kind="build"):
        return window_cargo.keep(kind, window_cargo.look(root), {ONE, TWO} if kind == "test" else {ONE}, root, self.kept)

    def files(self, root):
        target = root / "window/target"
        return {str(p.relative_to(target / "debug")) for p in (target / "debug").rglob("*") if p.is_file()}

    def test_another_checkout_gets_the_dependencies_and_none_of_our_crates(self):
        self.assertTrue(self.keep(self.checkout("one")))
        two = self.checkout("two", target=False)
        self.assertTrue(window_cargo.restore(two, self.kept))
        self.assertEqual(self.files(two), {f"deps/libserde-{ONE}.rlib", f"build/gpui-{ONE}/output", f"build/deckhand-editor-{ONE}/output", f".fingerprint/serde-{ONE}/lib-serde", f".fingerprint/deckhand-editor-{ONE}/run-build-script-build-script-build"})
        self.assertEqual((two / f"window/target/debug/build/gpui-{ONE}/output").read_text(), f"cargo::metadata=root={two}/window/vendor/gpui")
        # the sources it was made from look old, so that cargo takes it; an edit does not
        source = two / window_cargo.FOLDERS[0] / "a.rs"
        self.assertEqual(source.stat().st_mtime, window_cargo.OLD)
        source.write_text("edited")
        self.assertGreater(source.stat().st_mtime, time.time() - 60)
        # one that has its own is left alone
        self.assertFalse(window_cargo.restore(two, self.kept))

    def test_a_cache_folder_of_your_own_holds_other_things_too(self):
        # (scripts/cache-archive.sh's: `keep` clears out all but the last few in its folder)
        with unittest.mock.patch.dict(os.environ, {"DECKHAND_BUILD_CACHE": str(self.top)}):
            for name in ("CI", "DECKHAND_RELEASE"):
                os.environ.pop(name, None)
            with unittest.mock.patch.object(sys, "platform", "darwin"):
                self.assertEqual(window_cargo.cache(), self.top / "window-target")

    def test_other_sources_get_nothing(self):
        self.keep(self.checkout("one"))
        for path in [window_cargo.FILES[0], f"{window_cargo.FOLDERS[1]}/a.rs", f"{window_cargo.FOLDERS[-1]}/new.c"]:
            two = self.checkout("two", target=False)
            (two / path).write_text("changed")
            self.assertFalse(window_cargo.restore(two, self.kept), path)
            self.assertGreater((two / path).stat().st_mtime, time.time() - 60)
            shutil.rmtree(two)

    def test_what_was_changed_while_it_was_compiled_is_not_kept(self):
        one = self.checkout("one")
        before = window_cargo.look(one)
        (one / window_cargo.FOLDERS[0] / "a.rs").write_text("changed")
        self.assertFalse(window_cargo.keep("build", before, {ONE}, one, self.kept))
        self.assertFalse(self.kept.exists())

    def test_the_two_kinds_of_two_checkouts_make_one_copy(self):
        self.keep(self.checkout("one"))
        three = self.checkout("three")
        (three / f"window/target/debug/build/gpui-{TWO}").mkdir()
        (three / f"window/target/debug/build/gpui-{TWO}/output").write_text(f"cargo::metadata=root={three}/window/vendor/gpui")
        self.assertTrue(window_cargo.wanted("test", three, self.kept))
        self.assertTrue(self.keep(three, "test"))
        self.assertFalse(window_cargo.wanted("test", three, self.kept) or window_cargo.wanted("build", three, self.kept))
        two = self.checkout("two", target=False)
        self.assertTrue(window_cargo.restore(two, self.kept))
        deps = {file for file in self.files(two) if file.startswith("deps/")}
        self.assertEqual(deps, {f"deps/libserde-{ONE}.rlib", f"deps/libproptest-{TWO}.rlib"}, "and nothing older")
        for number in (ONE, TWO):
            self.assertEqual((two / f"window/target/debug/build/gpui-{number}/output").read_text(), f"cargo::metadata=root={two}/window/vendor/gpui")
        # (cargo builds what is older than a thing it needs)
        self.assertEqual(len({(two / "window/target/debug" / file).stat().st_mtime for file in self.files(two)}), 1)

    def test_what_a_file_that_is_not_in_the_key_went_into_is_not_kept(self):
        one = self.checkout("one")
        listed, said = one / f"window/target/debug/deps/serde-{ONE}.d", one / f"window/target/debug/build/gpui-{ONE}/output"
        for file, text in [(listed, "x: src/new.rs\n\nsrc/new.rs:\n"), (listed, f"x: {one}/schema/a.json\n\n{one}/schema/a.json:\n"), (said, f"cargo:rerun-if-changed={one}/src/a.m\n")]:
            file.write_text(text)
            self.assertFalse(self.keep(one), text)
            file.write_text("")
        listed.write_text(f"x: vendor/a.rs\n\nvendor/a.rs:\n{one}/window/target/debug/build/gpui-{ONE}/out/made.rs:\n/elsewhere/lib.rs:\n")
        said.write_text("cargo:rerun-if-changed=src/its-own.c\n")
        self.assertTrue(self.keep(one))

    def test_what_a_build_used_is_all_but_our_own_crates(self):
        def used(folder, kind, file, source="path+file://"):
            said = {"package_id": f"{source}{folder}#0.1.0", "target": {"kind": [kind]}, "filenames": [f"/t/debug/deps/{file}-{ONE}"]}
            ran = {"package_id": f"{source}{folder}#0.1.0", "out_dir": f"/t/debug/build/{file}-{TWO}/out"}
            return window_cargo.used(["   Compiling it", json.dumps({"reason": "build-finished"}), json.dumps(ran if kind == "ran" else said)], self.top)
        window = f"{self.top}/window"
        for folder, kind, file in [(window, "bin", "deckhand"), (f"{window}/crates/deckhand-kit", "lib", "libdeckhand_kit"), (f"{window}/crates/deckhand-app-tab", "test", "app_tab"),
                                   (f"{window}/crates/deckhand-editor", "lib", "libdeckhand_editor"), (f"{self.top}/crates/ghostty-sys", "ran", "ghostty-sys")]:
            self.assertEqual(used(folder, kind, file), set(), file)
        for folder, kind, file in [(f"{window}/vendor/gpui-fast", "lib", "libgpui"), (f"{window}/crates/deckhand-shell/vendor/gpui-shell", "lib", "libgpui_shell"), (f"{window}/crates/deckhand-editor", "custom-build", "build_script_build")]:
            self.assertEqual(used(folder, kind, file), {ONE}, file)
        self.assertEqual(used(f"{window}/crates/deckhand-editor", "ran", "deckhand-editor"), {TWO})
        self.assertEqual(used("https://github.com/rust-lang/crates.io-index", "lib", "libserde", "registry+"), {ONE})

    def test_each_kind_of_build_is_kept_once_and_the_old_go(self):
        one = self.checkout("one")
        self.assertEqual([self.keep(one), self.keep(one), self.keep(one, "test"), self.keep(one, "test"), self.keep(one)], [True, False, True, False, False])
        self.assertEqual([p.name for p in self.kept.glob("*/kinds")], ["kinds"])
        for n in range(5):
            (one / window_cargo.FILES[0]).write_text(f"lock {n}")
            self.assertTrue(self.keep(one))
        self.assertEqual(len(list(self.kept.glob("*/kinds"))), window_cargo.KEPT)
        self.assertEqual([p for p in self.kept.iterdir() if p.name.startswith(".new")], [])
        self.assertTrue((self.kept / window_cargo.key(one)).is_dir(), "the last one is there")


class Tidy(unittest.TestCase):
    """The object files each build of ours leaves beside the program (window_cargo.tidy)."""

    def test_only_the_newest_build_of_each_crate_stays(self):
        with tempfile.TemporaryDirectory() as made:
            deps = Path(made, "window/target/debug/deps")
            self.assertEqual(window_cargo.tidy(Path(made)), 0)
            deps.mkdir(parents=True)
            one, two = "deckhand-0123456789abcdef", "deckhand_kit-0123456789abcdef"
            stay = [f"{one}.aaa.new.rcgu.o", f"{one}.bbb.new.rcgu.o", f"{two}.aaa.old.rcgu.o", one, f"{one}.d", f"lib{two}.rlib",
                    "gpui-0123456789abcdef.gpui.0123456789abcdef-cgu.0.rcgu.o", "gpui-0123456789abcdef.gpui.0123456789abcdef-cgu.1.rcgu.o"]
            # (what a build did not change it writes anew all the same: a part of the older one alone goes too)
            go = [f"{one}.aaa.old.rcgu.o", f"{one}.ccc.old.rcgu.o", f"{one}.aaa.older.rcgu.o"]
            for name in stay + go:
                (deps / name).touch()
                os.utime(deps / name, (OLD_BUILD, OLD_BUILD) if ".old" in name else None)
            with open(deps.parent / ".cargo-lock", "a") as lock:
                fcntl.flock(lock, fcntl.LOCK_EX)
                self.assertEqual(window_cargo.tidy(Path(made)), 0, "somebody builds")
            self.assertEqual(window_cargo.tidy(Path(made)), len(go))
            self.assertEqual(sorted(os.listdir(deps)), sorted(stay))


class Made(unittest.TestCase):
    """scripts/made.py: the parts of the app that are copied and signed."""

    def setUp(self):
        made = tempfile.TemporaryDirectory()
        self.addCleanup(made.cleanup)
        self.root = Path(made.name).resolve()
        for file in ("build/out/program", "build/out/sub/data", "in/source", "in/sub/more"):
            (self.root / file).parent.mkdir(parents=True, exist_ok=True)
            (self.root / file).write_text(file)
        (self.root / "in/link").symlink_to("source")

    def made(self, what, **env):
        return subprocess.run([sys.executable, str(ROOT / "scripts/made.py"), what, "part", "build/out", "--", "in", "one"], cwd=self.root,
            env={"PATH": os.environ["PATH"], "SIGN_AS": "me", **env}).returncode == 0

    def test_the_same_only_while_nothing_it_is_made_of_and_nothing_made_changed(self):
        self.assertFalse(self.made("same"))
        self.assertTrue(self.made("done"))
        self.assertTrue(self.made("same"))
        self.assertFalse(self.made("same", SIGN_AS="another"))
        self.assertFalse(self.made("same", DECKHAND_RELEASE="1"))

        def write(file, text):
            old = os.stat(self.root / file)
            (self.root / file).write_text(text)
            os.utime(self.root / file, ns=(old.st_atime_ns, old.st_mtime_ns))  # (its time says nothing)

        def link(to):
            (self.root / "in/link").unlink()
            (self.root / "in/link").symlink_to(to)

        mode = (self.root / "build/out/program").stat().st_mode
        for change, back in [
            (lambda: write("in/sub/more", "IN/sub/more"), lambda: write("in/sub/more", "in/sub/more")),
            (lambda: write("build/out/program", "BUILD/out/program"), lambda: write("build/out/program", "build/out/program")),
            (lambda: (self.root / "in/new").touch(), lambda: (self.root / "in/new").unlink()),
            (lambda: (self.root / "one").touch(), lambda: (self.root / "one").unlink()),
            (lambda: (self.root / "in/source").rename(self.root / "in/other"), lambda: (self.root / "in/other").rename(self.root / "in/source")),
            (lambda: (self.root / "build/out/program").chmod(0o700), lambda: (self.root / "build/out/program").chmod(mode)),
            (lambda: link("sub/more"), lambda: link("source")),
        ]:
            change()
            self.assertFalse(self.made("same"))
            back()
            self.assertTrue(self.made("same"))


if __name__ == "__main__":
    unittest.main()
