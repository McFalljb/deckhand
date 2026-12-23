#!/usr/bin/env python3
"""`odin build` that is skipped when nothing it would read changed since the binary was built.

    scripts/odin_build.py NAME PACKAGE FLAGS...     builds PACKAGE for build/NAME
    scripts/odin_build.py --installed NAME...       moves what was built into place

Odin compiles a whole program every time (the core: 8 s, also when only the window changed). Beside
build/NAME lies build/NAME.stamp: a digest of the compiler, the flags and the content of every file
the program is made of, and the digest of the binary itself. Both still true: nothing to do.
Otherwise it builds build/.NAME.new (and .NAME.stamp.new); build.sh signs that (as SIGNED_AS) and
moves the whole set in once every job has passed.

It goes by contents, never by a file's time, so a branch switched back and forth builds nothing and a
file put in place with an old date is seen. What a program is made of is read from its sources: the
folders its packages import, and what #load, #load_directory, #exists and foreign import name (also a
file that is not there). Where that cannot be read, or Odin itself lists a file that is not among them,
nothing is skipped. DECKHAND_RELEASE=1 always compiles.
"""
import hashlib
import json
import os
import re
import shutil
import signal
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
IMPORT = re.compile(rb'^\s*import\s+(?:\w+\s+)?"([^"]+)"', re.M)
FOREIGN = re.compile(rb'\bforeign\s+import\s+(?:\w+\s+)?(\{[^}]*\}|"[^"]*")')
READS = re.compile(rb"#(load|load_directory|load_hash|exists)\b\s*(\(\s*\"([^\"]*)\")?")
COMMENT = re.compile(rb"^\s*//.*$", re.M)


class Unreadable(Exception):
    """A source names a file in a way that is not understood here."""


def digest(path):
    with open(path, "rb") as f:
        return hashlib.sha256(f.read()).hexdigest()


def entry(path):
    """What `path` is now: a file's content, a folder's names, or that it is not there."""
    if os.path.isdir(path):
        return "folder " + "\0".join(sorted(os.listdir(path)))
    return digest(path) if os.path.isfile(path) else "none"


def inputs(package, root=ROOT):
    """{path in the repository: what it is} of all that a build of `package` reads."""
    found, folders = {}, [os.path.normpath(package)]
    seen = set(folders)

    def add(path):
        if path not in found:
            found[path] = entry(os.path.join(root, path))

    for folder in folders:  # (grows)
        names = sorted(n for n in os.listdir(os.path.join(root, folder)) if n.endswith(".odin"))
        found[folder] = "package " + "\0".join(names)
        for name in names:
            with open(os.path.join(root, folder, name), "rb") as f:
                text = f.read()
            found[os.path.join(folder, name)] = hashlib.sha256(text).hexdigest()
            text = COMMENT.sub(b"", text)
            beside = lambda named: os.path.normpath(os.path.join(folder, named.decode()))
            for named in IMPORT.findall(text):
                if b":" not in named and beside(named) not in seen:
                    seen.add(beside(named))
                    folders.append(beside(named))
            for libraries in FOREIGN.findall(text):
                for named in re.findall(rb'"([^"]*)"', libraries):
                    if not named.startswith(b"system:"):
                        add(beside(named))
            for what, literal, named in READS.findall(text):
                if not literal:
                    raise Unreadable(f"{folder}/{name}: #{what.decode()} of something that is not a plain name")
                add(beside(named))
                if what == b"load_directory" and os.path.isdir(os.path.join(root, beside(named))):
                    for inside in os.listdir(os.path.join(root, beside(named))):
                        add(os.path.join(beside(named), inside))
    return found


def compiler():
    odin = shutil.which("odin")
    if not odin:
        sys.exit("odin_build.py: odin is not on PATH")
    at = os.stat(odin)
    version = subprocess.run([odin, "version"], capture_output=True, text=True).stdout.strip()
    return [os.path.realpath(odin), at.st_size, at.st_mtime_ns, version, os.environ.get("ODIN_ROOT", "")]


def key(package, flags, root=ROOT):
    """A digest of all a build depends on, and the paths it covers; (None, …) where it cannot be told."""
    try:
        found = inputs(package, root)
    except (Unreadable, OSError) as why:
        print(f"odin_build.py: always built: {why}", file=sys.stderr)
        return None, set()
    said = [compiler(), package, flags, os.environ.get("SIGNED_AS", ""), sorted(found.items())]
    return hashlib.sha256(json.dumps(said).encode()).hexdigest(), set(found)


def listed(file, root=ROOT):
    """The repository's files among those Odin says it read."""
    with open(file, encoding="utf-8") as f:
        said = json.load(f)
        paths = said["source_files"] + said["load_files"]
    top = os.path.realpath(root) + os.sep
    real = [os.path.realpath(os.path.join(root, p)) for p in paths]
    return {p[len(top):] for p in real if p.startswith(top)}


def current(binary, wanted, root=ROOT):
    """Whether build/`binary` is what a build would make now."""
    try:
        with open(os.path.join(root, "build", binary + ".stamp")) as f:
            stamped = f.read().split()
        return len(stamped) == 2 and stamped[0] == wanted and stamped[1] == digest(os.path.join(root, "build", binary))
    except OSError:
        return False


def build(name, package, flags):
    """Builds build/.NAME.new unless build/NAME is current. (whether it built; its exit status)"""
    new, stamp, deps = (f"build/.{name}{end}" for end in (".new", ".stamp.new", ".deps.json"))
    for left in (new, stamp, deps):
        if os.path.exists(left):
            os.remove(left)
    release = os.environ.get("DECKHAND_RELEASE") == "1"
    wanted, covered = (None, set()) if release else key(package, flags)
    if wanted and current(name, wanted):
        print(f"{name}: unchanged", flush=True)
        return False, 0
    listing = ["-export-dependencies:json", f"-export-dependencies-file:{deps}"] if wanted else []
    odin = subprocess.Popen(["odin", "build", package, f"-out:{new}", *flags, *listing])
    try:
        code = odin.wait()
    finally:
        odin.kill()  # (where this one was told to stop: main; else it is over)
    if code == 0 and not os.path.exists(new):
        sys.exit(f"odin_build.py: odin made no {new} (a flag that only prints?)")
    if code != 0 or not wanted:
        return True, code
    unknown = listed(deps) - covered
    os.remove(deps)
    if unknown:
        print(f"odin_build.py: {name} is always built: Odin also read {', '.join(sorted(unknown)[:5])}", file=sys.stderr)
    elif key(package, flags)[0] == wanted:  # (else a file changed while it was compiled)
        with open(stamp, "w") as f:
            f.write(wanted + "\n")
    return True, 0


def install(name):
    """build/.NAME.new, where there is one, becomes build/NAME: by a rename, never written in place."""
    new, stamp = f"build/.{name}.new", f"build/.{name}.stamp.new"
    if not os.path.exists(new):
        return
    if os.path.exists(f"build/{name}.stamp"):
        os.remove(f"build/{name}.stamp")
    if os.path.exists(stamp):
        with open(stamp, "a") as f:
            f.write(digest(new) + "\n")
    os.replace(new, f"build/{name}")
    if os.path.exists(stamp):
        os.replace(stamp, f"build/{name}.stamp")


def main():
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(128 + signal.SIGTERM))
    os.chdir(ROOT)
    os.makedirs("build", exist_ok=True)
    if len(sys.argv) > 2 and sys.argv[1] == "--installed":
        for name in sys.argv[2:]:
            install(name)
        return 0
    if len(sys.argv) < 3 or sys.argv[1].startswith("-"):
        sys.exit(__doc__)
    return build(sys.argv[1], sys.argv[2], sys.argv[3:])[1]


if __name__ == "__main__":
    sys.exit(main())
