#!/usr/bin/env python3
"""cargo for the window (window/), as build.sh and tests/window.py run it.

    scripts/window_cargo.py [--keep build|test] [--manifest Cargo.toml] COMMAND ARGS...

- The Rust release window/rust-toolchain.toml pins: the cargo on PATH when it is that one (rustup reads
  the file by the folder), else devbox.json's.
- A development build links with Apple's linker (scripts/linker/cc) where devbox's Rust would take nixpkgs'
  own, a much older and slower one. A release links as it always has.
- --manifest: of another workspace than the window's: the root's, for the crates the window shares with it.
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
OLD = 1577836800  # 2020-01-01
# the sources in the repository that the kept dependencies are made of: folders, then files
FOLDERS = ["window/vendor", "window/crates/deckhand-shell/vendor", "vendor/tree-sitter/rust"] + [f"vendor/tree-sitter/grammars/{name}/src" for name in ("dockerfile", "ini", "objc", "odin")]
FILES = ["window/Cargo.lock", "window/Cargo.toml", "window/rust-toolchain.toml", "window/crates/deckhand-editor/build.rs"]
# of this crate of ours the build script is kept, which compiles grammars and names no folder of the checkout
GRAMMARS = ("deckhand-editor",)
# an object file of an incremental build: its crate, the part of it, and the build
OBJECT = re.compile(r"(.+-[0-9a-f]{16})\.[0-9a-z]+\.([0-9a-z]+)\.rcgu\.o")


def release(args):
    return "--release" in args or ("--profile", "release-cli") in zip(args, args[1:])


def toolchain(command, args, root=ROOT, manifest="window/Cargo.toml"):
    """(argv, environment) of cargo COMMAND in window/, or for another MANIFEST."""
    want = re.search(r'^channel = "(.*)"$', (root / "window/rust-toolchain.toml").read_text(), re.M).group(1)
    argv = [os.environ.get("CARGO", "cargo"), command, "--manifest-path", str(root / manifest), *args]
    env = {**os.environ, "MACOSX_DEPLOYMENT_TARGET": os.environ.get("MACOSX_DEPLOYMENT_TARGET", MACOS_MIN)}
    # Cargo runs in window/, but callers pass and read the target folder relative to the root.
    if env.get("CARGO_TARGET_DIR"):
        env["CARGO_TARGET_DIR"] = str(root / env["CARGO_TARGET_DIR"])
    if "CARGO" in os.environ:
        return argv, env
    with contextlib.suppress(OSError):
        said = subprocess.run(["cargo", "--version"], cwd=root / "window", capture_output=True, text=True).stdout
        if said.startswith(f"cargo {want} "):
            return argv, env
    if not shutil.which("devbox"):
        sys.exit(f"window_cargo.py: the window needs Rust {want} (window/rust-toolchain.toml): install rustup or devbox")
    if sys.platform == "darwin" and not release(args):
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
def locked(path, shared=False):
    import fcntl
    path.parent.mkdir(parents=True, exist_ok=True)
    (path.parent / ".metadata_never_index").touch()
    with open(path, "w") as f:
        fcntl.flock(f, fcntl.LOCK_SH if shared else fcntl.LOCK_EX)
        yield


def clone(source, to):
    """A copy that shares the disk's blocks until either changes, with the files' times."""
    subprocess.run(["/bin/cp", "-cRp", *map(str, source if isinstance(source, list) else [source]), str(to)], check=True)


def moved(kept, was, now):
    """What a build script said of the checkout it ran in is so of this one."""
    for said in glob.glob(f"{glob.escape(str(kept))}/debug/build/*/output"):
        text = Path(said).read_bytes()
        if was != now and was.encode() in text:
            times = os.stat(said)
            Path(said).write_bytes(text.replace(was.encode(), now.encode()))
            os.utime(said, ns=(times.st_atime_ns, times.st_mtime_ns))


def restore(root=ROOT, kept=None):
    """Gives a checkout without window/target the kept dependencies of its KEY. Whether it did."""
    kept, target = kept or cache(), root / "window/target"
    if not kept:
        return False
    target.mkdir(exist_ok=True)
    (target / ".metadata_never_index").touch()  # (nothing here for Spotlight)
    if (target / "debug").exists():
        return False
    with locked(target / ".kept.lock"), locked(kept / ".lock", shared=True):
        name = key(root)
        source = kept / name
        if (target / "debug").exists() or not source.is_dir():
            return False
        new = target / ".kept.new"
        shutil.rmtree(new, ignore_errors=True)
        clone(source, new)
        moved(new, (new / "root").read_text(), str(root))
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
    if sys.platform == "win32" or not deps.is_dir():
        return 0
    import fcntl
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


def wanted(kind, root=ROOT, kept=None):
    """Whether what this kind of build compiled is not kept yet."""
    kept = kept or cache()
    kinds = kept and kept / key(root) / "kinds"
    return bool(kept) and not (kinds.exists() and kind in kinds.read_text().split())


def used(messages, root=ROOT):
    """The hashes of the dependencies a build is made of, from cargo's --message-format=json: all but our own
    crates (the packages in window/ and crates/ that are not in a vendor folder)."""
    found, top = set(), os.path.realpath(root)
    for line in messages:
        said = json.loads(line) if line.startswith("{") else {}
        if folder := re.search(r"file://([^#?]*)", said.get("package_id", "")):
            inside = os.path.relpath(os.path.realpath(folder[1]), top).split("/")
            script = "out_dir" in said or "custom-build" in said["target"]["kind"]
            if inside[0] in ("window", "crates") and "vendor" not in inside and not (inside[-1] in GRAMMARS and script):
                continue
        for path in [*said.get("filenames", []), said.get("out_dir", "")]:
            found.update(re.findall(r"-([0-9a-f]{16})(?=[/.]|$)", path))
    return found


def strangers(debug, root):
    """The files of the repository that these dependencies were made from and KEY does not know."""
    files, folders = sources(root)
    known, said = {str(path) for path in [*files, *folders]}, set()
    for listed in (debug / "deps").glob("*.d"):  # (from window/)
        said.update(line[:-1].replace("\\ ", " ") for line in listed.read_text().splitlines() if line.endswith(":"))
    for output in debug.glob("build/*/output"):  # (a path that is not absolute is in the crate's own folder)
        said.update(re.findall(r"^cargo::?rerun-if-changed=(/.*)$", output.read_text(errors="replace"), re.M))
    paths = {os.path.normpath(root / "window" / path) for path in said}
    return {path for path in paths if path.startswith(f"{root}/") and not path.startswith(f"{root}/window/target/")} - known


def keep(kind, before, hashes, root=ROOT, kept=None):
    """After cargo succeeded: keeps the dependencies it used (`used`), beside those of the other KIND of
    build, if they are not kept yet. `before`: look() from before cargo ran, so that what it compiled is
    what is there now."""
    kept, target = kept or cache(), root / "window/target"
    if not kept or not (target / "debug/deps").is_dir() or look(root) != before:
        return False
    import fcntl
    name = key(root)
    place = kept / name
    with locked(kept / ".lock"):
        there = set((place / "kinds").read_text().split()) if place.exists() else set()
        if kind in there:
            return False
        new = Path(tempfile.mkdtemp(prefix=".new-", dir=kept))
        try:
            with open(target / "debug/.cargo-lock", "a") as lock:
                try:
                    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)  # (cargo's own: nobody builds here meanwhile)
                except OSError:
                    return False
                if there:
                    clone(place / "debug", new / "debug")
                for folder in ("deps", "build", ".fingerprint"):
                    to = new / "debug" / folder
                    to.mkdir(parents=True, exist_ok=True)
                    wanted = [path for path in (target / "debug" / folder).iterdir()
                              if (found := re.search(r"-([0-9a-f]{16})(\.|$)", path.name)) and found[1] in hashes and not (to / path.name).exists()]
                    for some in range(0, len(wanted), 500):
                        clone(wanted[some : some + 500], to)
                clone([target / ".rustc_info.json"], new / ".rustc_info.json")
            if other := strangers(new / "debug", root):
                print(f"window_cargo.py: dependencies not kept: {min(other)} is not among FILES and FOLDERS", file=sys.stderr)
                return False
            was = (place / "root").read_text() if there else str(root)
            moved(new, str(root), was)
            # (one time for all: cargo builds again what is older than something it needs, and these may be
            # of two checkouts)
            now = time.time()
            for folder, _, names in os.walk(new / "debug"):
                for file in names:
                    os.utime(Path(folder, file), (now, now), follow_symlinks=False)
            (new / "root").write_text(was)
            (new / "kinds").write_text(" ".join(sorted({kind} | there)))
            if look(root) != before or key(root) != name:
                return False
            if there:
                os.replace(place, new.with_suffix(".old"))
            os.replace(new, place)
            entries = sorted((p for p in kept.iterdir() if not p.name.startswith(".")), key=lambda p: p.stat().st_mtime, reverse=True)
            for path in [*entries[KEPT:], *(p for p in kept.glob(".new-*") if p != new)]:
                shutil.rmtree(path, ignore_errors=True)
        finally:
            shutil.rmtree(new, ignore_errors=True)
    print(f"window_cargo.py: compiled dependencies kept in {place}", flush=True)
    return True


def main():
    args, kind, manifest = sys.argv[1:], None, {}
    if args[:1] == ["--keep"]:
        kind, args = args[1], args[2:]
    if args[:1] == ["--manifest"]:
        manifest, args = {"manifest": args[1]}, args[2:]
    if not args:
        sys.exit(__doc__)
    argv, env = toolchain(args[0], args[1:], **manifest)
    if release(args):
        os.chdir(ROOT / "window")
        os.execvpe(argv[0], argv, env)
    if kind:
        restore()
        before = look()
    code = subprocess.run(argv, cwd=ROOT / "window", env=env).returncode
    if code == 0:
        tidy()
        if kind and wanted(kind):
            said = subprocess.run([*argv, "--message-format=json"], cwd=ROOT / "window", env=env, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
            keep(kind, before, used(said.stdout.splitlines()))
    return code


if __name__ == "__main__":
    sys.exit(main())
