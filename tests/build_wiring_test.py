#!/usr/bin/env python3
"""What the build scripts and CI must name for every package and vendored archive: a new one left out
is not tested, or not rebuilt, and nothing fails. Text only: builds nothing."""
import glob
import os
import re
import unittest

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def read(path):
    with open(os.path.join(ROOT, path), encoding="utf-8") as f:
        return f.read()


def packages_of(folder, seen=None):
    """folder and the src/ packages it imports, theirs included."""
    seen = set() if seen is None else seen
    seen.add(folder)
    for path in glob.glob(os.path.join(ROOT, folder, "*.odin")):
        if path.endswith("_test.odin"):
            continue
        for rel in re.findall(r'^import (?:\w+ )?"(\.[^"]+)"', read(os.path.relpath(path, ROOT)), re.M):
            dep = os.path.normpath(os.path.join(folder, rel))
            if dep.startswith("src/") and dep not in seen:
                packages_of(dep, seen)
    return seen


class BuildWiring(unittest.TestCase):
    def test_archives_built_from_python_share_a_shells_cache_key(self):
        # /usr/bin/python3 exports SDKROOT and CPATH to what it runs (scripts/cache-archive.sh)
        libs = re.search(r"for lib in \(([^)]*)\)", read("tests/unit.py")).group(1)
        normalized = re.search(r"^ +(build/ts\.a\|\S+)\)$", read("scripts/cache-archive.sh"), re.M).group(1).split("|")
        names = re.findall(r'"([^"]+)"', libs)
        self.assertIn("quickjs", names)
        for lib in names:
            script = read(f"scripts/build-{lib}.sh")
            out = re.search(r"^OUT=(\S+)|^cached_archive (build/\S+)", script, re.M)
            self.assertIn(out.group(1) or out.group(2), normalized, lib)

    def test_the_sandbox_is_tested_and_type_checked(self):
        build, ci, unit = read("build.sh"), read(".github/workflows/ci.yml"), read("tests/unit.py")
        linux = re.search(r"for p in ([^;]+); do odin check src/\$p [^;]*-target:linux_amd64", build).group(1).split()
        self.assertIn("js_sandbox", linux)
        self.assertRegex(unit, r'(?m)^ +\("src/js_sandbox", ', "tests/unit.py runs its tests")
        self.assertRegex(build, r"for _pkg in [^;]*\bsrc/js_sandbox\b", "build.sh test checks runs them in CI")
        binary = "build/js-sandbox-tests"
        self.assertTrue(f"odin build src/js_sandbox -build-mode:test -out:{binary}" in ci, "ci.yml builds its tests")
        self.assertTrue(re.search(rf"(?m)^ +{binary}$", ci), "ci.yml runs its tests")

    def test_every_src_package_is_tested(self):
        wired = read("build.sh") + read("tests/unit.py")
        tested = {os.path.dirname(os.path.relpath(p, ROOT)) for p in glob.glob(os.path.join(ROOT, "src/*/*_test.odin"))}
        missing = [p for p in sorted(tested) if f"odin test {p} " not in wired and f'("{p}", ' not in wired]
        self.assertEqual(missing, [])

    def test_the_linux_release_is_built_for_the_js_sandbox(self):
        paths = re.findall(r'^ +- "(\S+)/\*\*"$', read(".github/workflows/release-linux.yml"), re.M)
        self.assertEqual([p for p in sorted(packages_of("src/js_sandbox")) if p not in paths], [])


if __name__ == "__main__":
    unittest.main()
