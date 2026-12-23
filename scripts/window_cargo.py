#!/usr/bin/env python3
"""cargo for the window (window/), as build.sh and tests/window.py run it.

    scripts/window_cargo.py [--keep build|test] COMMAND ARGS...

- The Rust release window/rust-toolchain.toml pins: the cargo on PATH when it is that one (rustup reads
  the file by the folder), else devbox.json's.
- A development build links with Apple's linker (scripts/linker/cc) where devbox's Rust would take nixpkgs'
  own, a much older and slower one. A release links as it always has.
- --keep: a checkout without window/target starts with the compiled dependencies of another one
  (`restore`), and what this one compiled is kept for the next (`keep`).

What is kept, and why it cannot give a wrong build: only dependencies, never one of our crates, in
~/Library/Caches/deckhand/window-target/KEY as a copy on write. Cargo itself checks everything about a
crate from crates.io (its version and features, the profile, the compiler, the flags). For the sources in
this repository it goes by a file's time, so those of the vendored crates and grammars are named by KEY,
a digest of their contents, and are made to look old only while a copy of just that KEY is put in place;
an edit has its own, new time. The copies are the last few used (KEPT); DECKHAND_BUILD_CACHE=0: none.
"""
import contextlib
import fcntl
import glob
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MACOS_MIN = "14.0"  # build.sh's
KEPT = 3
LIMIT = 3 << 30  # bytes: a target folder that has grown past this has old builds in it, which are not kept
OLD = 1577836800  # 2020-01-01
# the sources in the repository that the kept dependencies are made of: folders, then files
FOLDERS = ["window/vendor", "window/crates/deckhand-shell/vendor"] + [f"vendor/tree-sitter/grammars/{name}/src" for name in ("dockerfile", "ini", "objc", "odin")]
FILES = ["window/Cargo.lock", "window/Cargo.toml", "window/rust-toolchain.toml", "window/crates/deckhand-editor/build.rs", "window/crates/deckhand-find/build.rs"]
# our crates, by the names cargo gives their files; of these two only the build script is kept, which
# compiles the grammars and names no folder of the checkout
OURS = re.compile(r"(lib)?(deckhand|ghostty[_-]sys)([_-]|\b)")
GRAMMARS = ("deckhand-editor-", "deckhand-find-")
# an object file of an incremental build: its crate, the part of it, and the build
OBJECT = re.compile(r"(.+-[0-9a-f]{16})\.[0-9a-z]+\.([0-9a-z]+)\.rcgu\.o")


def toolchain(command, args, root=ROOT):
    """(argv, environment) of cargo COMMAND in window/."""
    want = re.search(r'^channel = "(.*)"$', (root / "window/rust-toolchain.toml").read_text(), re.M).group(1)
    argv = [os.environ.get("CARGO", "cargo"), command, "--manifest-path", str(root / "window/Cargo.toml"), *args]
    env = {**os.environ, "MACOSX_DEPLOYMENT_TARGET": os.environ.get("MACOSX_DEPLOYMENT_TARGET", MACOS_MIN)}
    if "CARGO" in os.environ:
        return argv, env
    with contextlib.suppress(OSError):
        said = subprocess.run(["cargo", "--version"], cwd=root / "window", capture_output=True, text=True).stdout
        if said.startswith(f"cargo {want} "):
            return argv, env
    if not shutil.which("devbox"):
        sys.exit(f"window_cargo.py: the window needs Rust {want} (window/rust-toolchain.toml): install rustup or devbox")
    if sys.platform == "darwin" and "--release" not in args:
        argv = [str(root / "scripts/linker/cc"), "--first", *argv]
    return ["devbox", "run", "-q", "--", *argv], env


def sources(root=ROOT):
    """The files KEY is made of, sorted, and the folders they are in."""
    files, folders = [root / f for f in FILES], []
    for top in FOLDERS:
        for folder, _, names in os.walk(root / top):
            folders.append(Path(folder))
            files += [Path(folder, name) for name in names]
    return sorted(files), folders


def look(root=ROOT):
    """What the sources look like without reading them: the same twice means nobody changed them."""
    files, _ = sources(root)
    return hashlib.sha256(repr([(str(f), s.st_mtime_ns, s.st_ctime_ns, s.st_size) for f in files for s in [f.stat()]]).encode()).hexdigest()


def key(root=ROOT):
    digest = hashlib.sha256(b"1\n")  # (another number when what is kept is laid out differently)
    for file in sources(root)[0]:
        digest.update(f"{file.relative_to(root)} {hashlib.sha256(file.read_bytes()).hexdigest()}\n".encode())
    return digest.hexdigest()[:24]


def cache():
    """The folder of the kept copies, or None: not on a Mac, on CI (which has its own cache), or not wanted."""
    said = os.environ.get("DECKHAND_BUILD_CACHE")
    if sys.platform != "darwin" or os.environ.get("CI") or os.environ.get("DECKHAND_RELEASE") == "1" or said == "0":
        return None
    return Path(said, "window-target") if said else Path(os.environ["HOME"], "Library/Caches/deckhand/window-target")


@contextlib.contextmanager
def locked(path, how=fcntl.LOCK_EX):
    path.parent.mkdir(parents=True, exist_ok=True)
    (path.parent / ".metadata_never_index").touch()
    with open(path, "w") as f:
        fcntl.flock(f, how)
        yield


def clone(source, to):
    """A copy that shares the disk's blocks until either changes, with the files' times."""
    subprocess.run(["/bin/cp", "-cRp", str(source), str(to)], check=True)


def restore(root=ROOT, kept=None):
    """Gives a checkout without window/target the kept dependencies of its KEY. Whether it did."""
    kept, target = kept or cache(), root / "window/target"
    if not kept:
        return False
    target.mkdir(exist_ok=True)
    (target / ".metadata_never_index").touch()  # (nothing here for Spotlight)
    if (target / "debug").exists():
        return False
    with locked(target / ".kept.lock"), locked(kept / ".lock", fcntl.LOCK_SH):
        name = key(root)
        source = kept / name
        if (target / "debug").exists() or not source.is_dir():
            return False
        new = target / ".kept.new"
        shutil.rmtree(new, ignore_errors=True)
        clone(source, new)
        # what a build script said of the checkout it ran in is so of this one
        was = (new / "root").read_text()
        for said in glob.glob(str(new / "debug/build/*/output")):
            text = Path(said).read_bytes()
            if was.encode() in text:
                times = os.stat(said)
                Path(said).write_bytes(text.replace(was.encode(), str(root).encode()))
                os.utime(said, ns=(times.st_atime_ns, times.st_mtime_ns))
        # cargo goes by the files' times: these are the sources the copy was made from
        files, folders = sources(root)
        for path in [*files, *folders]:
            os.utime(path, (OLD, OLD))
        if key(root) != name:  # (changed meanwhile, and looks old now)
            for path in files:
                os.utime(path)
            shutil.rmtree(new)
            return False
        os.replace(new / ".rustc_info.json", target / ".rustc_info.json")
        os.replace(new / "debug", target / "debug")
        (target / ".kept.seen").write_text(f"{look(root)} {(new / 'kinds').read_text()}")
        shutil.rmtree(new)
        os.utime(source)  # (used: the last to go)
    print(f"window_cargo.py: compiled dependencies from {source}", flush=True)
    return True


def tidy(root=ROOT):
    """After cargo succeeded: removes the object files of builds that newer ones replaced. How many.
    On a Mac rustc leaves those of each build of a crate next to the program (its backtraces' line numbers
    are in them), several hundred at a time, and never removes them. macOS reads through a program's folder
    as it starts and rustc through this one: with tens of thousands in it, both take twice as long."""
    deps, sets = root / "window/target/debug/deps", {}
    if not deps.is_dir():
        return 0
    with open(root / "window/target/debug/.cargo-lock", "a") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)  # (cargo's own: nobody builds here meanwhile)
        except OSError:
            return 0
        for name in os.listdir(deps):
            if found := OBJECT.fullmatch(name):
                sets.setdefault(found[1], {}).setdefault(found[2], []).append(name)
        old = 0
        for builds in sets.values():
            newest = max(builds, key=lambda build: max((deps / name).stat().st_mtime_ns for name in builds[build])) if len(builds) > 1 else None
            for name in (name for build, names in builds.items() if newest and build != newest for name in names):
                (deps / name).unlink()
                old += 1
    return old


def ours(path):
    """Whether this file or folder of target/debug/{deps,build,.fingerprint} is of a crate of ours and not kept."""
    if not OURS.match(path.name):
        return False
    if path.name.startswith(GRAMMARS) and path.parent.name in ("build", ".fingerprint"):
        # (the script, its run and what it wrote; not the crate itself)
        return path.parent.name == ".fingerprint" and not any("build-script" in name for name in os.listdir(path))
    return True


def keep(kind, before, root=ROOT, kept=None):
    """After cargo succeeded: keeps its dependencies, if they are not kept yet with this KIND of build.
    `before`: look() from before cargo ran, so that what it compiled is what is there now."""
    kept, target = kept or cache(), root / "window/target"
    if not kept or not (target / "debug/deps").is_dir():
        return False
    if look(root) != before:
        return False
    # (which kinds of build this target folder has, for sources that look like this)
    seen = target / ".kept.seen"
    had = set(seen.read_text().split()) if seen.exists() else set()
    had = had - {before} if before in had else set()
    if kind in had:
        return False
    name = key(root)
    place = kept / name
    kinds = {kind} | had
    there = set((place / "kinds").read_text().split()) if (place / "kinds").exists() else set()
    if kinds <= there:
        seen.write_text(" ".join([before, *sorted(kinds)]))
        return False
    kept.mkdir(parents=True, exist_ok=True)
    new = Path(tempfile.mkdtemp(prefix=".new-", dir=kept))
    try:
        with open(target / "debug/.cargo-lock", "a") as lock:
            try:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)  # (cargo's own: nobody builds here meanwhile)
            except OSError:
                return False
            (new / "debug").mkdir()
            for folder in ("deps", "build", ".fingerprint"):
                to = new / "debug" / folder
                clone(target / "debug" / folder, to)
                for path in list(to.iterdir()):
                    if ours(path):
                        shutil.rmtree(path) if path.is_dir() and not path.is_symlink() else path.unlink()
            clone(target / ".rustc_info.json", new / ".rustc_info.json")
        if sum(path.stat().st_size for path in (new / "debug/deps").iterdir()) > LIMIT:
            return False
        (new / "root").write_text(str(root))
        (new / "kinds").write_text(" ".join(sorted(kinds)))
        if look(root) != before or key(root) != name:
            return False
        with locked(kept / ".lock"):
            if place.exists():
                os.replace(place, new.with_suffix(".old"))
            os.replace(new, place)
            entries = sorted((p for p in kept.iterdir() if not p.name.startswith(".")), key=lambda p: p.stat().st_mtime, reverse=True)
            left = [p for p in kept.glob(".new-*") if p.suffix == ".old" or p.stat().st_mtime < time.time() - 86400]
            gone = entries[KEPT:] + left
            for path in gone:
                shutil.rmtree(path, ignore_errors=True)
        seen.write_text(" ".join([before, *sorted(kinds)]))
    finally:
        shutil.rmtree(new, ignore_errors=True)
    print(f"window_cargo.py: compiled dependencies kept in {place}", flush=True)
    return True


def main():
    args, kind = sys.argv[1:], None
    if args[:1] == ["--keep"]:
        kind, args = args[1], args[2:]
    if not args:
        sys.exit(__doc__)
    argv, env = toolchain(args[0], args[1:])
    if "--release" in args:
        os.chdir(ROOT / "window")
        os.execvpe(argv[0], argv, env)
    if kind:
        restore()
        before = look()
    code = subprocess.run(argv, cwd=ROOT / "window", env=env).returncode
    if code == 0:
        tidy()
        if kind:
            keep(kind, before)
    return code


if __name__ == "__main__":
    sys.exit(main())
