#!/usr/bin/env python3
"""What `./build.sh test --changed [BASE]` runs: the test jobs (build.sh's names) that what changed can
affect, one a line with its arguments.

    tests/changed.py [BASE]

Changed: since BASE (default: main's merge base), committed or not. A job is left out only when nothing
it builds or reads changed; what is not told apart here (build.sh, vendor/) runs everything. The guards
always run. The whole `./build.sh test` stays the check before a change goes in.
"""
import os
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(ROOT, "tests"))
import scenes
import window

# build.sh's own jobs, in the order it starts them
JOBS = ["hooks", "unit", "window", "window-defaults", "javascript", "guards", "link-check", "wires", "runner-tests", "targets", "bindings"]
# a change here can change any of them
ALL = ("build.sh", "vendor/", "scripts/build-", "scripts/cache-archive.sh", "scripts/odin_build.py", "scripts/check-minos.sh", "scripts/sign.sh", "tests/changed.py", ".gitmodules")
# what no test of the core reads: the rest of the repository may be one of its fixtures
V2 = ("schema/v2/", "schema/smt/", "schema/holder-v2.json", "tests/fixtures.lock", "tests/import-v1/", "tests/readonly-corpus/", "tests/parity/")  # (ci-lanes.sh has them too)
NOT_CORE = (*V2, "crates/", "Cargo.toml", "Cargo.lock", "window/src/", "window/crates/", "window/vendor/", "window/Cargo", "window/defaults/panels/", "web/src/", "web/tests/", ".github/", "scripts/", "tests/scripts/", "tests/fake-app/")
BUT_CORE = ("web/src/app/atlas_wire.gen.ts",)  # (made from the core's types: atlas_wire_test)
# the packages `wires` tests (build.sh's test_wires), and what their tests read beside src/
WIRES = ("src/fsio/", "src/transcript/", "src/holderwire/", "src/corewire/", "src/trust/", "src/parsers/", "src/holder/", "src/jsonguard/", "src/zstd/", "schema/", "tests/")


def is_doc(path):
    return path.endswith(".md") and not path.startswith(("docs/", "window/defaults/", "integrations/", "tools/", "tests/"))


def jobs(files):
    """{job: its arguments} for these changed files."""
    files = [f for f in files if not is_doc(f)]
    under = lambda *tops: any(f.startswith(tops) for f in files)
    if under(*ALL):
        return dict.fromkeys(JOBS, "")
    found = {"guards": ""}
    core = [f for f in files if (f in BUT_CORE or not f.startswith(NOT_CORE)) and not (f.startswith("tests/") and f.endswith(".py"))]
    if core or under("tests/unit.py"):
        tests = [os.path.basename(f)[:-5] for f in core if f.startswith("src/core/") and f.endswith("_test.odin") and f != "src/core/testkit_test.odin"]
        # only files of tests: their tests are all that can come out different
        only = len(tests) == len(core) and all(os.path.exists(os.path.join(ROOT, f)) for f in core) and not under("tests/unit.py")
        found["hooks"] = ""
        found["unit"] = f"--file {','.join(tests)}" if only else ""
    if window.affected(files):
        found["window"] = "--changed"
    if under("window/defaults/"):
        found["window-defaults"] = ""
    if under("integrations/", "src/native/", "tests/browser_", "scripts/test-js.sh", "docs/", "src/core/"):
        found["javascript"] = ""
    if under("src/", "integrations/", "docs/", "tools/"):
        found["link-check"] = found["targets"] = ""
    if any(f.startswith(WIRES) and not f.startswith(V2) and not f.endswith((".py", ".sh", ".txt")) for f in files):
        found["hooks"] = found["wires"] = ""
    if under("tests/", "scripts/", ".github/", "window/", "tools/", "src/"):
        found["runner-tests"] = ""
    if under("src/ghostty/", "src/native/") or any(f.startswith("tests/") and f.count("/") == 1 and f.endswith((".odin", ".c")) for f in files):
        found["bindings"] = ""
    return {job: found[job] for job in JOBS if job in found}


def main():
    base, files = scenes.changed_files(sys.argv[1] if len(sys.argv) > 1 else "")
    for job, args in jobs(files).items():
        print(job, f"--changed {base}" if args == "--changed" else args)


if __name__ == "__main__":
    main()
