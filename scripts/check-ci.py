#!/usr/bin/env python3
"""What keeps .github/ fast (docs/TESTING.md, CI): five minutes for a run, and nothing that can make it long again unseen.

  check-ci.py               fails if one of these doesn't hold in .github/
  check-ci.py --self-test   each of them refuses what is planted

  restore-keys  every actions/cache begins from an older one when its own key has none, or its key is in EXACT, with the reason
  timeout       a job that a pull request waits for ends after 12 minutes at the latest. `inputs.… && N || 12` and
                `github.event_name == 'pull_request' && 12 || N` are more for a run by hand or at night. The jobs APART may have more
  apart         ci-ok waits for no job of the long, nightly or kept ones, these start only when asked for, and no other job runs
                long tests
  ci-ok         ci-ok waits for every other job
  shards        machines that share the tests of one build don't build it themselves: one packs it (`cargo nextest archive`), and
                they run that (`--archive-file`). The exceptions are in PARTS, with the reason

It reads the files by their indentation, since Python has no YAML of its own; that they are right is for actionlint and GitHub.
"""
import re
import sys
from pathlib import Path

LIMIT = 12
# Caches that are right or useless: how their keys begin, and why nothing older helps
EXACT = {
    "odin-${{": "one download, checked by its checksum: another version's is refused",
    "cef-": "the same: one archive, by its version",
    "web-dist-": "one bundle, whose stamp has all its sources: scripts/build-web.sh makes it anew if one differs",
}
# (What kept.yml keeps is no actions/cache but an artifact: .github/scripts/kept.py takes the trunk's newest, whatever changed since)

# Jobs that no push and no pull request waits for, by their names
APART = re.compile(r"\b(long|nightly|keep|kept)\b")
ASKED = re.compile(r"\$?\{?\{?\s*(always\(\) && )?inputs\.(long|keep)\b[^|]*$|github\.event_name == 'schedule'[^|]*$")
# Matrices whose rows build something each, and why that isn't the same thing over and over
PARTS = {
    "window": "its parts are other crates, and each begins from a build of its own that is kept: to pack one would make it wait for a second Mac",
    "unit": "Odin's (v1): one row today, and it goes with v1",
}
SHARED = re.compile(r"--partition|strategy\.job-total|matrix\.(part|shard)\b")
COMPILES = re.compile(r"\bcargo (\+\S+ )?(build|test|check|clippy|run|rustc)\b|\bnextest archive\b|\bwindow_cargo\.py\b|\btests/window\.py\b|(?<![\w-])build\.sh\b|"
                      r"\bcheck-rust\.sh\b(?!(?: +(?:boundary|deny|fmt))+(?: *(?:\n|$|;|&&|\|)))|\bodin (build|test)\b")
RUNS = re.compile(r"\bnextest run\b(?![^\n]*--archive-file)")
LONG_TESTS = re.compile(r"check-rust\.sh[^\n]*\blong|--profile long\b|--run-ignored")


def blocks(text, indent):
    """{name: its lines} of the keys that stand at this indentation."""
    found, name = {}, None
    for line in text.splitlines():
        if key := re.match(rf" {{{indent}}}([\w-]+):", line):
            name = key[1]
            found[name] = line + "\n"
        elif name and (not line.strip() or line.startswith(" " * (indent + 1)) or line.lstrip().startswith("#")):
            found[name] += re.sub(r"^\s*#.*|\s#\s.*", "", line) + "\n"  # (a comment says nothing)
        else:
            name = None
    return found


def of(block, key):
    """What a job says for this key, on that line."""
    said = re.search(rf"(?m)^    {key}: *(.*?)(?: +#.*)?$", block)
    return said[1].strip() if said else ""


def on_a_pull_request(said):
    """How many minutes these are there, or None."""
    if whole := re.fullmatch(r"\d+", said):
        return int(whole[0])
    if more := re.fullmatch(r"\$\{\{ inputs\.\w+ && \d+ \|\| (\d+) \}\}|\$\{\{ github\.event_name == 'pull_request' && (\d+) \|\| \d+ \}\}", said):
        return int(more[1] or more[2])
    return None


def caches(file, text):
    for step in re.split(r"(?m)^ *- (?=name:|uses:|id:|if:|run:)", text):
        if "uses: actions/cache@" not in step:
            continue
        key = re.search(r"(?m)^ *key: *(.*)", step)[1]
        if not re.search(r"(?m)^ *restore-keys: *\S", step) and not key.startswith(tuple(EXACT)):
            yield f"restore-keys: {file}: the cache `{key[:40]}…` has none: every change begins from nothing. Add them, or a line with the reason to EXACT"


def jobs(file, text):
    all_jobs = blocks(text[text.index("\njobs:\n") + 7:], 2)
    apart = {name for name, block in all_jobs.items() if APART.search(name.replace("-", " ")) or APART.search(of(block, "name"))}
    needs = {name: re.findall(r"[\w-]+", of(block, "needs")) for name, block in all_jobs.items()}
    for name, block in all_jobs.items():
        minutes = of(block, "timeout-minutes")
        if name in apart:
            if not ASKED.match(of(block, "if")) and not set(needs[name]) & apart:
                yield f"apart: {file}: `{name}` starts on every push: `if: ${{{{ inputs.… }}}}`"
        elif of(block, "uses"):
            yield f"apart: {file}: `{name}` is a workflow of its own, and nobody sees here how long that takes"
        else:
            if (most := on_a_pull_request(minutes)) is None:
                yield f"timeout: {file}: `{name}` says `{minutes}`, and nobody knows what that is on a pull request"
            elif most > LIMIT:
                yield f"timeout: {file}: `{name}` may take {most} minutes, and {LIMIT} is the most"
            if LONG_TESTS.search(block):
                yield f"apart: {file}: `{name}` runs the long tests: they are a run of their own"
            for dep in sorted(set(needs[name]) & apart):
                if name != "ci-ok":
                    yield f"apart: {file}: `{name}` waits for `{dep}`"
        if SHARED.search(block) and "    strategy:\n" in block and name not in PARTS and (built := COMPILES.search(block) or RUNS.search(block)):
            yield f"shards: {file}: each machine of `{name}` builds (`{built[0]}`): let one pack it with `cargo nextest archive`, and these run that"
    if "ci-ok" in all_jobs:
        for name in sorted(set(needs["ci-ok"]) & apart):
            yield f"apart: {file}: ci-ok waits for `{name}`"
        for name in sorted(all_jobs.keys() - set(needs["ci-ok"]) - apart - {"ci-ok"}):
            yield f"ci-ok: {file}: it doesn't wait for `{name}`, which can fail unseen"


def wrong(files):
    for file, text in files.items():
        yield from caches(file, text)
        if file in ("ci.yml", "kept.yml"):
            yield from jobs(file, text) if file == "ci.yml" else ()


def self_test(files):
    ci = files["ci.yml"]

    def refused(was, now, *said, file="ci.yml"):
        assert files[file].count(was) >= 1, f"nothing to plant in: {was}"
        got = list(wrong({**files, file: files[file].replace(was, now, 1)}))
        assert len(got) == len(said) and all(one.startswith(start) for one, start in zip(got, said)), f"{now!r}: {got}, not {said}"

    assert not list(wrong(files)), "it holds before anything is planted"
    build, tests = blocks(ci, 2)["rust-build"], blocks(ci, 2)["rust"]
    refused("          restore-keys: odin-programs-", "          # restore-keys: odin-programs-", "restore-keys: ci.yml: the cache `odin-programs-")
    refused("        key: web-dist-", "        key: web-", "restore-keys: action.yml: the cache `web-v1", file="action.yml")
    refused("timeout-minutes: 12", "timeout-minutes: 13", "timeout: ci.yml: `")
    refused("inputs.mac_all && 45 || 12", "inputs.mac_all && 12 || 45", "timeout: ci.yml: `rust-mac` may take 45")
    refused("github.event_name == 'pull_request' && 12 || 25", "github.event_name == 'push' && 12 || 25", "timeout: ci.yml: `window` says")
    refused("\n    timeout-minutes: 5\n", "\n", "timeout: ci.yml: `paths` says ``")
    refused("needs: [paths, holder-rev,", "needs: [paths, rust-long, holder-rev,", "apart: ci.yml: ci-ok waits for `rust-long`")
    refused("needs: [paths, holder-rev,", "needs: [paths,", "ci-ok: ci.yml: it doesn't wait for `holder-rev`")
    refused("  rust-long-build:\n    if: ${{ inputs.long }}\n", "  rust-long-build:\n", "apart: ci.yml: `rust-long-build` starts on every push")
    refused("run: scripts/check-rust.sh pack links", "run: scripts/check-rust.sh pack long", "apart: ci.yml: `rust-build` runs the long tests")
    refused("cargo-nextest nextest run --profile ci --archive-file target/tests.tar.zst", "cargo-nextest nextest run --profile ci", "shards: ci.yml: each machine of `rust` builds")
    refused("      - name: The core as a systemd user unit\n", "      - run: scripts/check-rust.sh links\n      - name: The core as a systemd user unit\n", "shards: ci.yml: each machine of `rust` builds")
    refused("      - name: The core as a systemd user unit\n", "      - run: scripts/check-rust.sh fmt clippy\n      - name: The core as a systemd user unit\n", "shards: ci.yml: each machine of `rust` builds")
    refused("  rust-build:\n    needs: paths\n", "  rust-build:\n    needs: [paths, rust-long]\n", "apart: ci.yml: `rust-build` waits for `rust-long`")
    refused("          others=$(", "          cargo build --profile long\n          others=$(", "shards: ci.yml: each machine of `rust-long` builds")
    assert COMPILES.search(build) and SHARED.search(tests), "the job that packs and those that run are found as such"


folder = Path(__file__).resolve().parent.parent / ".github"
files = {path.name: path.read_text(encoding="utf-8") for path in sorted([*folder.glob("workflows/*.yml"), *folder.glob("actions/*/action.yml")])}
if sys.argv[1:] == ["--self-test"]:
    self_test(files)
    print("check-ci: self-test ok, 15 planted")
    sys.exit(0)
found = list(wrong(files))
print("\n".join(f"check-ci: {it}" for it in found) or "check-ci: ok")
sys.exit(bool(found))
