#!/usr/bin/env python3
"""The window's tests (window/'s crates) as CI runs them on a Mac: `cargo test`, but for the waiting.

    tests/window.py [--part 1/2|2/2] [--programs N] [CRATE ...]

Cargo runs one test program after another, once all are linked. Most of them draw, so they run one test
at a time, or wait for a clock or another program: here each starts as soon as it is linked, and N (2)
run side by side. All run whatever fails, then the doc tests. A program's threads are cargo's (RUST_TEST_THREADS).
Without crates: all of window/crates and the window, or one part of them. App tabs' need ./build.sh fake-app.
"""

import argparse
import concurrent.futures
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

WINDOW = Path(__file__).resolve().parent.parent / "window"
# CI's two jobs, about as long as each other: the first part is named and the second is every other crate,
# so that a new one is tested. App tabs are in the second, which alone needs the fake app and so Odin.
FIRST = ["deckhand", "deckhand-shell"]
# A program that takes this long hangs: it is ended, and what it printed says where.
LIMIT = 600

printing = threading.Lock()


def crates(part, window=WINDOW):
    every = ["deckhand"] + sorted(p.parent.name for p in window.glob("crates/*/Cargo.toml"))
    missing = [name for name in FIRST if name not in every]
    if missing:
        raise SystemExit(f"window.py: no such crate: {' '.join(missing)}")
    return {None: every, "1/2": FIRST, "2/2": [name for name in every if name not in FIRST]}[part]


def cargo(*args):
    return [os.environ.get("CARGO", "cargo"), "test", "--locked", *args]


def packages(names):
    return [arg for name in names for arg in ("-p", name)]


def program(message):
    """The test program a line of cargo's is about: (name, path, its crate's folder), or None."""
    if message.get("reason") != "compiler-artifact" or not message.get("executable") or not message["profile"]["test"]:
        return None
    folder = Path(message["manifest_path"]).parent
    name = "deckhand" if folder == WINDOW else folder.name
    target = message["target"]
    return (name if set(target["kind"]) & {"lib", "bin"} else f"{name} {target['name']}", message["executable"], folder)


def run(name, argv, folder):
    """Runs one to its end and prints all it said at once. (name, seconds, whether it passed)"""
    start = time.monotonic()
    late = ""
    # (a file: what a test left running would keep a pipe open)
    with tempfile.TemporaryFile() as out:
        child = subprocess.Popen(argv, cwd=folder, stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT)
        try:
            code = child.wait(timeout=LIMIT)
        except subprocess.TimeoutExpired:
            child.kill()
            code, late = child.wait(), f", ended after {LIMIT} s"
        took = time.monotonic() - start
        out.seek(0)
        said = out.read().decode(errors="replace")
    with printing:
        print(f"\n=== {name}: {'ok' if code == 0 else f'FAILED (exit {code}{late})'} in {took:.1f} s\n{said.strip()}", flush=True)
    return name, took, code == 0


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--part", choices=["1/2", "2/2"])
    parser.add_argument("--programs", type=int, default=2, help="how many run side by side")
    parser.add_argument("crates", nargs="*")
    args = parser.parse_args()
    names = args.crates or crates(args.part)
    print(" ".join(names), flush=True)

    start = time.monotonic()
    with concurrent.futures.ThreadPoolExecutor(args.programs) as pool:
        build = subprocess.Popen(cargo("--no-run", "--message-format=json-render-diagnostics", *packages(names)), cwd=WINDOW, stdout=subprocess.PIPE, text=True, encoding="utf-8")
        started, tests = set(), []
        for line in build.stdout:
            found = program(json.loads(line)) if line.startswith("{") else None
            if found and found[1] not in started:
                started.add(found[1])
                tests.append(pool.submit(run, found[0], [found[1]], found[2]))
        if build.wait() != 0:
            print("window.py: the build failed", file=sys.stderr)
            pool.shutdown(cancel_futures=True)
            return 1
        built = time.monotonic() - start
        # (of the same crates, a program alone too: with others the dependencies have other features, and are
        # built anew. Cargo refuses only when none of them can have doc tests)
        if any((WINDOW / "crates" / name / "src/lib.rs").is_file() for name in names):
            tests.append(pool.submit(run, "doc tests", cargo("--no-fail-fast", "--doc", *packages(names)), WINDOW))
        ended = [test.result() for test in tests]
    print(f"\nbuilt after {built:.1f} s, over after {time.monotonic() - start:.1f} s:")
    for name, took, ok in sorted(ended, key=lambda one: -one[1]):
        print(f"  {took:6.1f} s  {name}{'' if ok else '  FAILED'}")
    # (every crate has tests: none at all means that cargo's messages were not understood)
    if not started:
        print("window.py: cargo named no test program", file=sys.stderr)
    return 0 if started and all(ok for _, _, ok in ended) else 1


if __name__ == "__main__":
    sys.exit(main())
