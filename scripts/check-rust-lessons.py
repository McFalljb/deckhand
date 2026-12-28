#!/usr/bin/env python3
"""What once went wrong here isn't written again (each is in docs/plans/rust-core-state.md or rust-core-changes.md).
scripts/check-rust-boundary.sh runs it at the root of a tree. It reads the sources as text and compiles nothing.

  check-rust-lessons.py          each rule's files have what its list says, and no other has any
  check-rust-lessons.py --lock   writes tests/fixtures.lock anew: for whoever changes a fixture on purpose
  check-rust-lessons.py --long   for check-rust.sh: the packages with long tests, and a nextest filter for those left out that aren't

A list only gets shorter. Whoever adds a file to one has read what the rule says, and why it doesn't hold there.
"""
import hashlib
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.dont_write_bytecode = True
import rust_source

OURS, ALL = "crates/*/src", "crates/*/src window/src window/crates/*/src"
CORE = " ".join(f"crates/{it}/src" for it in ("deckhand-core", *rust_source.packages()))
# name, where, what, what to do instead, and which files have how many
RULES = [
    # Service setup reads the 8-byte birth and 4-byte writer acknowledgement from private pipes (start.rs)
    # and fixed-size regular-file records (receipt.rs). The writer reads only its service pipe: go, EOF check, output.
    ("raw-read", OURS, r"\brustix::io::readv?\b|\brustix::net::recv\w*|\blibc::(?:read|recv|recvfrom|recvmsg)\b|\bUnixStream\b",
     "On a Mac a plain read of a Unix socket takes in open files that the other side sent with it. Use `deckhand_os::sock::receive`. "
     "If this is a pipe, a terminal or a file, add it to the list.", """
1 crates/deckhand-holder/src/world/cores.rs
1 crates/deckhand-holder/src/world/kids.rs
3 crates/deckhand-holder/src/world/service_log.rs
3 crates/deckhand-holder/src/world/start.rs
1 crates/deckhand-os/src/receipt.rs
1 crates/deckhand-os/src/sock.rs
1 crates/deckhand-os/src/wake.rs
1 crates/deckhand-serve/src/handover/judge.rs
1 crates/deckhand-serve/src/link/stream.rs
2 crates/deckhand-trust/src/kernel.rs"""),
    ("file-acts", OURS, r"\bfs::(?:write|rename|remove_file|remove_dir|remove_dir_all)\b|\bFile::create\b",
     "Between a look at a name and this act another program can put its file there. For what is the user's use `deckhand_files::acts` or "
     "`save`, for what is ours `deckhand_files::write`. A second look before the call doesn't help.", """
1 crates/deckhand-files/src/git.rs
3 crates/deckhand-files/src/lock.rs
1 crates/deckhand-files/src/programs.rs
1 crates/deckhand-files/src/sqlite/mod.rs
4 crates/deckhand-files/src/write.rs
2 crates/deckhand-holder/src/relaunch.rs
1 crates/deckhand-holder/src/world/hold.rs
1 crates/deckhand-holder/src/world/links.rs
1 crates/deckhand-os/src/log.rs
2 crates/deckhand-protocol/src/gen/mod.rs
1 crates/deckhand-release/src/archive.rs
1 crates/deckhand-release/src/bin/update-sign.rs
1 crates/deckhand-serve/src/handover/way.rs
2 crates/deckhand-serve/src/import_v1/read/database.rs
2 crates/deckhand-serve/src/launch/launchd.rs
1 crates/deckhand-serve/src/launch/mod.rs
4 crates/deckhand-serve/src/link/token.rs"""),
    ("waitid", ALL, r"\bwaitid\b",
     "On a Mac it also tells of a child that was only stopped, whatever was asked. Use `deckhand_os::process::ended`.", """
2 crates/deckhand-files/src/program.rs
3 crates/deckhand-os/src/process.rs
1 window/src/git/run.rs"""),
    ("program-copy", ALL, r"\bfs::copy\b",
     "It copies a mark of quarantine too, and macOS then kills our program. Write the bytes into a new file, in a new folder, and change "
     "over by a rename.", ""),
    ("log-append", OURS, r"\.append\(true\)|\bOFlags::APPEND\b|\bO_APPEND\b",
     "Whoever is killed while writing leaves half a line, and the next one is written behind it. Use `deckhand_os::log::Log`.", """
1 crates/deckhand-holder/src/world/service_log.rs
1 crates/deckhand-os/src/places.rs"""),
    ("drive-flush", OURS, r"\bsync_all\b|\bsync_data\b|\bfsync\b|\bfcntl_fullfsync\b|\bF_FULLFSYNC\b",
     "On a Mac this flushes the whole drive, and every program waits for it. One operation has one of them at most: give "
     "`deckhand_files::write` a `Sync`.", """
5 crates/deckhand-files/src/write.rs
1 crates/deckhand-os/src/places.rs
1 crates/deckhand-release/src/bin/update-sign.rs"""),
    # (one that is followed by the other before the next function begins isn't counted. In process.rs one calls the other)
    ("signals-pair", OURS, r"(?<!fn )\breset_signals\w*\((?:(?!\bfn\s+\w|\bignore_broken_pipes\b).)*(?=\bfn\s+\w|\Z)",
     "A process that goes on after this ends without a word at the first closed pipe: call `ignore_broken_pipes()` next. Only what becomes "
     "another program is on the list.", """
1 crates/deckhand-holder/src/world/cores.rs
1 crates/deckhand-os/src/process.rs"""),
    # (Clippy knows the functions that say it by name: clippy.toml beside the core's manifest)
    ("zoned-parse", CORE, r"\bparse\s*::\s*<[^;()]*\bZonedDateTime\b|\bZonedDateTime\s*(?:>\s*)?::\s*from_str\b|\bZonedDateTime\s+as\b[^;>]*FromStr",
     "This reads the machine's own files of time zones. Use `parse_zoned_datetime_with` and `TimeZoneDatabase::bundled()`.", ""),
]
# Why a test is left out of the everyday run. The first kind `scripts/check-rust.sh long` runs. The others nobody does, so they are listed.
REASON = r"the same for long(?::|$)|measures: .|needs: ."
LONG = "the same for long"
NEVER_RUN = """
1 crates/deckhand-activity/src/activity/proofs/told.rs
3 crates/deckhand-client/tests/real/speed.rs
1 crates/deckhand-core/src/engine/proofs/turns.rs
1 crates/deckhand-core/src/toolset/proofs.rs
2 crates/deckhand-docs/src/docs/proofs.rs
1 crates/deckhand-docs/src/docs/proofs/disk.rs
2 crates/deckhand-holder/tests/logic/cost.rs
1 crates/deckhand-ledger/src/ledger/proofs/single.rs
1 crates/deckhand-ledger/src/ledger/proofs/whole.rs
2 crates/deckhand-release/tests/it/published.rs
1 crates/deckhand-serve/src/io/store.rs
1 crates/deckhand-serve/src/macos/trash.rs
1 crates/deckhand-terminal/src/terminal/vt/tests/harm.rs
1 crates/deckhand-terminal/src/terminal/vt/tests.rs
1 crates/deckhand-workspace/src/workspace/proofs/orders.rs
"""
FIXTURES, LOCK = ["tests/readonly-corpus", "tests/import-v1"], Path("tests/fixtures.lock")
NEVER_RELEASED = ("crates/deckhand-sim/", "crates/deckhand-fake-app/")

failed = False


def fail(rule, what, instead):
    global failed
    failed = True
    print(f"check-rust-boundary: {rule}: {what}\n    {instead}")


def compare(rule, listed, found, instead):
    listed = {file: int(n) for n, file in (line.split() for line in listed.split("\n") if line)}
    for file in sorted(listed.keys() | found.keys()):
        had, has = listed.get(file, 0), found.get(file, 0)
        if has > had:
            fail(rule, f"{file} has {has}, and the list in check-rust-lessons.py says {had}", instead)
        elif has < had:
            fail(rule, f"{file} has {has}, and the list in check-rust-lessons.py still says {had}", "Lower it there, so that it stays so.")


def released(places):
    """The code of all files in there but those that only tests have."""
    code, tests = {}, []
    for file in sorted(f for place in places.split() for f in Path().glob(f"{place}/**/*.rs")):
        if str(file).startswith(NEVER_RELEASED):
            continue
        code[str(file)], modules = rust_source.read(file)
        folder = file.parent if file.name in ("mod.rs", "lib.rs", "main.rs") else file.with_suffix("")
        tests += [str(folder / name) for name in modules]
    return {file: text for file, text in code.items() if not any(file == f"{it}.rs" or file.startswith(f"{it}/") for it in tests)}


def left_out():
    """(file, reason, name) of every test with an `ignore`, on whichever system."""
    pattern = r'#\[(?:cfg_attr\([^\]]*?,\s*)?ignore\b(?:\s*=\s*"([^"]*)")?[^\]]*\]\s*(?:#\[[^\]]*\]\s*)*(?:pub )?(?:fn (\$?\w+))?'
    return [(str(file), reason, name) for file in sorted(Path("crates").rglob("*.rs")) for reason, name in re.findall(pattern, file.read_text(encoding="utf-8"))]


def fixtures():
    files = sorted(f for folder in FIXTURES for f in Path(folder).rglob("*") if f.is_file() and "__pycache__" not in f.parts and f.name != ".DS_Store")
    return "".join(f"{hashlib.sha256(f.read_bytes()).hexdigest()}  {f}\n" for f in files)


if sys.argv[1:] == ["--lock"]:
    LOCK.write_text(fixtures())
    sys.exit(0)
if sys.argv[1:] == ["--long"]:
    package = lambda file: file.split("/")[1]
    print(*(f"-p {it}" for it in sorted({package(file) for file, reason, _ in left_out() if reason.startswith(LONG)})))
    print(" | ".join(f"(package(={package(file)}) & test(/(^|::){name}$/))" for file, reason, name in left_out() if not reason.startswith(LONG)))
    sys.exit(0)

everything = released(ALL)
for rule, places, pattern, instead, listed in RULES:
    here = tuple(f"{folder}/" for place in places.split() for folder in Path().glob(place))
    found = {file: n for file, text in everything.items() if file.startswith(here) and (n := len(re.findall(pattern, text, re.S)))}
    compare(rule, listed, found, instead)
never = {}
for file, reason, name in left_out():
    if not re.match(REASON, reason):
        fail("ignored", f"{file}: {name} is left out because \"{reason}\"", "A test that fails is mended, not left out. One that is longer than a day's says "
             "`the same for long: …`, and `check-rust.sh long` runs it. Nobody runs one that says `measures: …` or `needs: …`.")
    elif not reason.startswith(LONG):
        never[file] = never.get(file, 0) + 1
compare("never-run", NEVER_RUN, never, "Nobody runs such a test. Is it no longer one of a kind that runs by itself? Then it says `the same for long: …`.")
if fixtures() != LOCK.read_text():
    was = dict(line.split("  ")[::-1] for line in LOCK.read_text().splitlines())
    now = dict(line.split("  ")[::-1] for line in fixtures().splitlines())
    fail("fixtures", f"not as tests/fixtures.lock says: {' '.join(sorted(f for f in was.keys() | now.keys() if was.get(f) != now.get(f)))}",
         "They say what is right, so it is the code that is changed. If a fixture itself is wrong, change it in a commit of its own that says why, with "
         "`python3 scripts/check-rust-lessons.py --lock`.")
sys.exit(failed)
