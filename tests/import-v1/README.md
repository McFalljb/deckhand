# A v1 data folder for the importer

`make.py` writes a made-up v1 data folder and home folder with every store that the tables of §4.1 to §4.3 of [the plan](../../docs/plans/rust-core-rewrite.md) name and every one that v1's source has, and broken variants of it. v2's importer (W5-A) is built and tested on them. Nothing in them is anybody's, and nothing is a real credential.

```bash
python3 tests/import-v1/make.py OUT                   # OUT/data, OUT/home, OUT/expected.json
python3 tests/import-v1/make.py OUT --variant NAME    # one broken variant; --list says what they are
python3 tests/import-v1/make.py --check               # against the plan, v1's source and v1 itself: 2 to 5 minutes
python3 tests/import-v1/make.py --check --only NAME … # some variants
python3 tests/import-v1/make.py --self-test           # --check finds planted faults
```

## From a Rust test

Run `make.py OUT --variant NAME` with a new temporary folder as `OUT`, import from `OUT/data` with `OUT/home` as the home, and compare with `OUT/expected.json`:

| Key | |
|---|---|
| `expected` | What v2 must have afterwards: counts and names. `"unreadable"` stands for what can't be known: it is reported, and never the same as empty |
| `report_names` | The file in the data folder that the report must name; `""` for none |
| `change`, `v2` | What is broken, and what §4.4 asks for, in words |
| `expected.credentials` | Files whose bytes (`FAKE-CREDENTIAL`) may be in no backup, log or report |

v1's files hold absolute paths: `--root ROOT` builds a tree that will be used at ROOT. The same ROOT and `--now` give the same bytes. A file in mode 000 is among the variants, so the test can't run as root. A lock that is held (`jobs/*/run.lock`, `core.lock`) is the test's to hold.

## What `--check` proves

- **Nothing is missing.** Each name in the plan's tables, and each file or folder name in v1's source that is Deckhand's (read by `scripts/parity_inventory.py`, less what the parity list calls another program's and the lists in `stores.py`), has a file here. Files that v1 has and no table names are listed, as something for the plan to decide. They fail nothing.
- **v1 reads the whole fixture without complaint** and shows what it was made from: its projects, sessions, jobs, notes, settings and the rest. The three lines it is right to log are in `LOG`.
- **v1 knows the form of our files.** It is asked for one change to each store it can be asked about, and keeps everything else in it; the few exceptions are in `LOST`.
- **A broken variant is broken for v1 too, and one that v1 reads is expected to be imported.** v1 follows a link in some places and refuses it in others, for example.

v1 only runs inside the parity runner's sandbox ([tests/parity](../parity/README.md)), which is used unchanged. It needs macOS, Python 3.11 and v1's source with test-hook programs in `build/`: `--v1 DIR` or `$DECKHAND_V1_SOURCE`, else `../rust-v1-src` beside this checkout.

**Not proved by v1 itself,** so their form is from its source: what only the window reads (`editor.json`, `browser/`, `ui/`, `claude-hints.json`, `background-core-noticed`), `ARCHIVE.md`, push keys and `usage-salt`, the markers `metrics/*-seeded` and `-retired` (not looked at in test mode), `core/`, `run/`, and the transcripts of Copilot and Antigravity. `tokens.json` and `handover.json` are signed with a session holder's key, which no fixture can have: v1 refuses them, as it should.

## Files

`whole.py`: what is in the fixture (`describe`), what v2 must have (`expected`), and how v1 writes it down (`build`). `broken.py`: the variants. `stores.py`: the comparison of names. `box.py`, `v1side.py`: start v1 on the fixture and ask it what it sees.

**A new store:** add it to `describe` and `expected`, write it in `build`, and give `v1side.Look` a `see_…` if v1 can be asked about it.
