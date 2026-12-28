#!/usr/bin/env python3
"""The window's tests (window/'s crates): `cargo test`, but for the waiting.

    tests/window.py [CRATE ...] [--only TEXT]     all of them, or these crates' (those with TEXT in their name)
    tests/window.py --changed [BASE] [--list]     those that what changed since BASE can affect
    tests/window.py --part 1/2|2/2                CI's
    tests/window.py --panels                      the panels' own (`bun test` in window/defaults)
    … --junit FILE                                also: which tests passed, for scripts/check-parity.py --ran

Cargo runs one test program after another, once all are linked. Most of them draw, so they run one test
at a time, or wait for a clock or another program: here each starts as soon as it is linked, and N
(--programs) run side by side. All run whatever fails, then the doc tests. A program's threads are cargo's
(RUST_TEST_THREADS). App tabs' start an app: crates/deckhand-fake-app is built for them, and
DECKHAND_FAKE_APP says where it is. (Set it yourself to run one test by hand, without this. Another
app than this checkout's fails here.) cargo-nextest would start a program for each test, and none before the
last is linked: so the results are read from what each program prints, and get the names nextest gives.

--changed goes by the files changed since BASE (default: main's merge base), committed or not: a crate
that has one of them or names it in its sources, and every crate that uses such a crate. A file of
window/ that no crate can be told from means all of them.
"""

import argparse
import concurrent.futures
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
import threading
import time
import xml.etree.ElementTree
from pathlib import Path
from xml.sax.saxutils import quoteattr

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "scripts"))
sys.path.insert(0, str(Path(__file__).resolve().parent))
import window_cargo

WINDOW = Path(__file__).resolve().parent.parent / "window"
# CI's two jobs, about as long as each other: the first part is named and the second is every other crate,
# so that a new one is tested. App tabs are in the second, which alone needs the fake app.
FIRST = ["deckhand", "deckhand-shell"]
# what builds and runs the tests: with it changed, all of them
BUILD = ["tests/window.py", "scripts/window_cargo.py", "scripts/linker/cc", "devbox.json", "devbox.lock"]
# A program that takes this long hangs: it is ended, and what it printed says where.
LIMIT = 600

printing = threading.Lock()


def crates(part, window=WINDOW):
    every = ["deckhand"] + sorted(p.parent.name for p in window.glob("crates/*/Cargo.toml"))
    missing = [name for name in FIRST if name not in every]
    if missing:
        raise SystemExit(f"window.py: no such crate: {' '.join(missing)}")
    return {None: every, "1/2": FIRST, "2/2": [name for name in every if name not in FIRST]}[part]


def folder_of(name, window=WINDOW):
    return window if name == "deckhand" else window / "crates" / name


def sources(folder):
    """A crate's own Rust files (the window's folder has the other crates in it)."""
    tops = [folder / "src"] if folder.name == "window" else [folder]
    return [path for top in tops for path in top.rglob("*.rs") if folder / "vendor" not in path.parents]


def names(folder):
    """The files and folders outside itself that a crate's sources name, as it is built or as it is
    tested: every text in them that is a path from the source, the crate or the repository."""
    top, found = folder_of("deckhand").parent, set()
    for source in sources(folder):
        for said in set(re.findall(r'"([\w@.-]*/[\w@./ -]*)"', source.read_text(encoding="utf-8"))):
            for base in (source.parent, folder, top):
                path = Path(os.path.normpath(f"{base}/{said}"))
                if base == top and path.parent == top:
                    continue  # ("src/": any project's)
                if top in path.parents and folder not in path.parents and path not in (folder, WINDOW, WINDOW / "crates") and path.exists():
                    found.add(path.relative_to(top).as_posix())
    return found


def uses():
    """{crate: the crates of ours it needs, for its tests too}"""
    every = crates(None)
    said = {name: (folder_of(name) / "Cargo.toml").read_text() for name in every}
    # (the workspace's own list of them is in the window's)
    said["deckhand"] = re.sub(r"(?ms)^\[workspace\.dependencies\].*?(?=^\[)", "", said["deckhand"])
    return {name: {other for other in every if re.search(rf"(?m)^{other}\s*[.=]", said[name])} for name in every}


def affected(files):
    """{crate: None for all its test programs, or the names of some} for these changed files."""
    every, found, whole = crates(None), {}, set()
    # (the folders outside window/ that it is built with: crates it shares with the core)
    shared = tuple(f"{path}/" for path in re.findall(r'path = "\.\./([^"]+)"', (WINDOW / "Cargo.toml").read_text()))
    if any(file.startswith(shared) for file in files):
        return dict.fromkeys(every)
    inside = {name: f"window/{'' if name == 'deckhand' else f'crates/{name}/'}" for name in every}
    named = None
    for file in files:
        own = next((name for name in every if name != "deckhand" and file.startswith(inside[name])), None)
        own = own or ("deckhand" if file.startswith("window/src/") else None)
        tests = f"{inside[own]}tests/" if own else ""
        if own and file.startswith(tests):
            # (nobody else sees them; a file right in there is a program of its own)
            only = Path(file).stem if Path(file).suffix == ".rs" and "/" not in file[len(tests):] else None
            if only is None or found.get(own, set()) is None:
                found[own] = None
            else:
                found.setdefault(own, set()).add(only)
            continue
        if own:
            whole.add(own)
        named = named or {name: names(folder_of(name)) for name in every}
        by = {name for name in every if any(file == path or file.startswith(path + "/") for path in named[name])}
        if file.endswith((".md", ".odin")):  # (only a test reads those, of the crate it is in)
            found.update(dict.fromkeys(by))
        else:
            whole |= by
        if not own and not by and (file.startswith("window/") or file in BUILD) and not file.endswith(".md"):
            return dict.fromkeys(every)
    needs = uses()
    while more := {name for name in every if name not in whole and needs[name] & whole}:
        whole |= more
    found.update(dict.fromkeys(whole))
    return {name: found[name] for name in every if name in found}


def cargo(*args):
    argv, env = window_cargo.toolchain("test", ["--locked", *args])
    return {"args": argv, "env": env}


def packages(names, part=False):
    """Cargo's arguments for the tests of these crates. The features of what they depend on come from all
    the crates named, and with other features it is all compiled anew: so the window, which uses every
    crate, is always named, and what is built of it is left out."""
    args = [arg for name in names for arg in ("-p", name)]
    if part or "deckhand" in names:
        return args
    has = lambda what: any((WINDOW / "crates" / name / what).exists() for name in names)
    return ["-p", "deckhand", *args, *(["--lib"] if has("src/lib.rs") else []), *(["--test", "*"] if has("tests") else [])]


def program(message):
    """The test program a line of cargo's is about: (name, path, its crate's folder), or None."""
    if message.get("reason") != "compiler-artifact" or not message.get("executable") or not message["profile"]["test"]:
        return None
    folder = Path(message["manifest_path"]).parent
    name = "deckhand" if folder == WINDOW else folder.name
    target = message["target"]
    return (name if set(target["kind"]) & {"lib", "bin"} else f"{name} {target['name']}", message["executable"], folder)


def sha256(path):
    return hashlib.sha256((WINDOW.parent / path).read_bytes()).hexdigest()


def fake_app(said=None):
    """Builds the app that app tabs' tests start. Its path.
    said: the one that somebody wants instead. It has to be the same, or nobody would know what was tested."""
    argv, env = window_cargo.toolchain("build", ["--locked", "--message-format=json-render-diagnostics", "-p", "deckhand-fake-app"], manifest="Cargo.toml")
    build = subprocess.run(argv, env=env, cwd=WINDOW, stdout=subprocess.PIPE, text=True, encoding="utf-8")
    built = next(filter(None, (json.loads(line).get("executable") for line in build.stdout.splitlines() if line.startswith("{"))), None)
    if build.returncode != 0 or not built:
        raise SystemExit("window.py: the fake app did not build")
    if said and not ((WINDOW.parent / said).is_file() and sha256(said) == sha256(built)):
        raise SystemExit(f"window.py: DECKHAND_FAKE_APP is {said}, which isn't this checkout's {built}: unset it")
    return built


def ends(name, said, ok):
    """[(suite, test, how it ended)] from what a test program printed. One whose line another output broke isn't
    in there, nor one whose line goes on; of a program that failed and doesn't say in which test, none passed."""
    found = re.findall(r"(?m)^test (\S+)(?: - should panic)? \.\.\. (ok|FAILED|ignored)(?:(?<=ignored), .*)?$", said.replace("\r\n", "\n"))
    blamed = ok or any(end == "FAILED" for _, end in found)
    return [(name.replace(" ", "::"), test, end if blamed or end != "ok" else "FAILED") for test, end in found]


def write_junit(path, cases):
    how = {"ok": "", "FAILED": "<failure/>", "ignored": "<skipped/>"}
    worst = {}  # two of one name count as one, which passed only if both did
    for suite, test, end in cases:
        worst[suite, test] = max(end, worst.get((suite, test), end), key=["ok", "ignored", "FAILED"].index)
    lines = [f"<testsuite name={quoteattr(suite)}><testcase name={quoteattr(test)}>{how[end]}</testcase></testsuite>" for (suite, test), end in worst.items()]
    Path(path).parent.mkdir(parents=True, exist_ok=True)
    Path(path).write_text("\n".join(["<testsuites>", *lines, "</testsuites>", ""]), encoding="utf-8")


def panels(junit):
    """`bun test` for the panels. Its own report names a test's groups and its file apart: here they are one name."""
    with tempfile.TemporaryDirectory() as made:
        report = Path(made, "bun.xml")
        code = subprocess.run(["bun", "test", "--reporter=junit", f"--reporter-outfile={report}"], cwd=WINDOW / "defaults").returncode
        found = []

        def walk(suite, file, outer):
            for one in suite:
                name = [*outer, one.get("name")]
                if one.tag == "testsuite":
                    walk(one, file or one.get("name"), name if file else [])
                elif one.tag == "testcase":
                    said = {child.tag for child in one}
                    found.append((f"window/defaults/{file}", " > ".join(name), "ignored" if "skipped" in said else "FAILED" if said & {"failure", "error"} else "ok"))
        if report.exists():
            walk(xml.etree.ElementTree.parse(report).getroot(), None, [])
    write_junit(junit, found)
    return code


def run(name, args, folder, env=None, app=None):
    """Runs one to its end and prints all it said at once. (name, seconds, whether it passed, how each test ended)
    app: the one its tests start. It has to say that one's SHA-256, or it may have started another."""
    start = time.monotonic()
    late = ""
    # (a file: what a test left running would keep a pipe open)
    with tempfile.TemporaryFile() as out:
        child = subprocess.Popen(args, cwd=folder, env=env, stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT)
        try:
            code = child.wait(timeout=LIMIT)
        except subprocess.TimeoutExpired:
            child.kill()
            code, late = child.wait(), f", ended after {LIMIT} s"
        took = time.monotonic() - start
        out.seek(0)
        said = out.read().decode(errors="replace")
    if app and code == 0 and f"sha256 {sha256(app)}" not in said:
        code, late = 1, f": it doesn't say that it started {app}"
    with printing:
        print(f"\n=== {name}: {'ok' if code == 0 else f'FAILED (exit {code}{late})'} in {took:.1f} s\n{said.strip()}", flush=True)
    return name, took, code == 0, ends(name, said, code == 0)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--part", choices=["1/2", "2/2"])
    parser.add_argument("--changed", nargs="?", const="", metavar="BASE")
    parser.add_argument("--only", metavar="TEXT", help="the tests with TEXT in their name")
    parser.add_argument("--list", action="store_true", help="say which crates, and run nothing")
    # (more of them gain nothing on 12 cores, and tests that wait for macOS to say what changed on disk fail)
    parser.add_argument("--programs", type=int, default=2, help="how many run side by side")
    parser.add_argument("--panels", action="store_true", help="bun's tests, and nothing of cargo's")
    parser.add_argument("--junit", metavar="FILE", default=str(WINDOW / "target/junit.xml"), help="default: window/target/junit.xml")
    parser.add_argument("crates", nargs="*")
    args = parser.parse_args()
    if args.panels:
        return panels(args.junit)
    if args.changed is not None:
        import scenes
        base, files = scenes.changed_files(args.changed)
        wanted = affected(files)
        print(f"changed since {base[:12]}: {len(files)} files")
    else:
        wanted = dict.fromkeys(args.crates or crates(args.part))
    if unknown := set(wanted) - set(crates(None)):
        parser.error(f"no such crate: {' '.join(sorted(unknown))}")
    print(" ".join(name if only is None else f"{name} ({' '.join(sorted(only))})" for name, only in wanted.items()) or "nothing here is affected", flush=True)
    if args.list or not wanted:
        return 0
    names, chosen = list(wanted), packages(wanted, part=args.part)

    start = time.monotonic()
    window_cargo.restore()
    before = window_cargo.look()
    env = dict(os.environ)
    if "deckhand-app-tab" in wanted and sys.platform == "darwin":
        env["DECKHAND_FAKE_APP"] = fake_app(env.get("DECKHAND_FAKE_APP"))
    with concurrent.futures.ThreadPoolExecutor(args.programs) as pool:
        build = subprocess.Popen(**cargo("--no-run", "--message-format=json-render-diagnostics", *chosen), cwd=WINDOW, stdout=subprocess.PIPE, text=True, encoding="utf-8")
        started, tests, later, said = set(), [], [], []
        for line in build.stdout:
            said.append(line)
            found = program(json.loads(line)) if line.startswith("{") else None
            if found and found[1] not in started:
                name, path, folder = found
                crate, _, target = name.partition(" ")
                if crate not in wanted or (wanted[crate] is not None and target not in wanted[crate]):
                    continue
                started.add(path)
                job = (name, [path, *([args.only] if args.only else [])], folder, env, env.get("DECKHAND_FAKE_APP") if name == "deckhand-app-tab app_tab" and not args.only else None)
                # integration tests of `deckhand` (e.g. `gate`) spawn `CARGO_BIN_EXE_deckhand`, which may still be linking
                if crate == "deckhand" and target:
                    later.append(job)
                else:
                    tests.append(pool.submit(run, *job))
        if build.wait() != 0:
            print("window.py: the build failed", file=sys.stderr)
            pool.shutdown(cancel_futures=True)
            return 1
        for job in later:
            tests.append(pool.submit(run, *job))
        built = time.monotonic() - start
        window_cargo.tidy()
        # (of the same crates, a program alone too: with others the dependencies have other features, and are
        # built anew. Cargo refuses only when none of them can have doc tests)
        documented = [name for name in names if wanted[name] is None and (WINDOW / "crates" / name / "src/lib.rs").is_file()]
        if documented and not args.only:
            tests.append(pool.submit(run, "doc tests", folder=WINDOW, **cargo("--no-fail-fast", "--doc", *(packages(names, part=True) if args.part else ["-p", "deckhand", *packages(documented, part=True)]))))
        ended = [test.result() for test in tests]
    print(f"\nbuilt after {built:.1f} s, over after {time.monotonic() - start:.1f} s:")
    write_junit(args.junit, [one for *_, cases in ended for one in cases])
    for name, took, ok, _ in sorted(ended, key=lambda one: -one[1]):
        print(f"  {took:6.1f} s  {name}{'' if ok else '  FAILED'}")
    # (every crate has tests: none at all means that cargo's messages were not understood)
    if not started:
        print("window.py: cargo named no test program", file=sys.stderr)
    if set(names) == set(crates(None)):
        window_cargo.keep("test", before, window_cargo.used(said))
    return 0 if started and all(ok for _, _, ok, _ in ended) else 1


if __name__ == "__main__":
    sys.exit(main())
