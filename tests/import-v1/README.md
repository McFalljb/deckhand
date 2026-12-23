# A v1 data folder for the importer

`make.py` writes a made-up v1 data folder and home folder with every store that the tables of §4.1 to §4.3 of [the plan](../../docs/plans/rust-core-rewrite.md) name and every one that v1's source has, and broken variants of it. v2's importer (W5-A) is built and tested on them. Nothing in them is anybody's, and nothing is a real credential.

```bash
python3 tests/import-v1/make.py OUT                   # OUT/data, OUT/home, OUT/expected.json
python3 tests/import-v1/make.py OUT --variant NAME    # one broken variant; --list says what they are
python3 tests/import-v1/make.py --check               # against the plan, v1's source and v1 itself: 2 to 5 minutes
python3 tests/import-v1/make.py --check --only NAME … # some variants
python3 tests/import-v1/make.py --self-test           # --check finds planted faults
```

`--check` and `--self-test` take `--no-v1` for the part that starts no v1 program. It runs on any system, with v1's source alone.

## From a Rust test

Run `make.py OUT --variant NAME` with a new temporary folder as `OUT`, import from `OUT/data` with `OUT/home` as the home, and compare with `OUT/expected.json`:

| Key | |
|---|---|
| `expected` | What v2 must have afterwards, with text, owner and place. `"unreadable"` stands for what can't be known: it is reported, and never the same as empty |
| `expected.import` | `"goes on"`, or `"stops and asks"`: then nothing else is expected |
| `expected.held` | What must not start or come in, and the file that is why: `{"job:lantern-sweep": "jobs/lantern-sweep/state.json"}` |
| `expected.after_the_whole_fixture` | In `note-changed`: what a second import leaves beside the notes, when the whole fixture was imported first |
| `expected.with_a_holder_in_the_old_folder` | In `both-folders`: what is imported when a session holder answers in the old folder |
| `report_names` | What the report must name: a file in the data folder, a full path elsewhere, a timeline, a line |
| `change`, `v2` | What is broken, and what §4.4 asks for, in words |
| `expected.secrets` | Files that may be in no backup, log or report. `FAKE-CREDENTIAL` is in each of them and in no other file |
| `fingerprint` | For the switch's record, against the whole fixture's: `"same"` or `"changed"` |

v1's files hold absolute paths: `--root ROOT` builds a tree that will be used at ROOT. The same ROOT and `--now` give the same bytes, but for SQLite's side files in `timelines-log`, `timelines-log-torn` and `timelines-hot-journal`, which SQLite fills with random numbers: build such a tree once and compare it with itself. In the `workspace-set-aside` variants the files' times count, so a copy must keep them. A file in mode 000 is among the variants, so the test can't run as root. A lock that is held (`jobs/*/run.lock`, `core.lock`) is the test's to hold.

## What `--check` proves

- **Nothing is missing.** Each name in the plan's tables, and each file or folder name in v1's source that is Deckhand's (read by `scripts/parity_inventory.py`, less what the parity list calls another program's and the lists in `stores.py`), has a file here. A file here that no table names needs its reason in `stores.py` (`UNNAMED`).
- **The files say what `expected.json` says.** `reads.py` reads the notes, timelines and transcripts of the whole fixture and of every variant with other code than wrote them, and works out by §3.16 F's rule whose each note is.
- **v1 reads the whole fixture without complaint** and shows what it was made from: its projects, sessions, jobs, notes, settings and the rest. The three lines it is right to log are in `LOG`.
- **v1 knows the form of our files.** It is asked for one change to each store it can be asked about, and keeps everything else in it; the few exceptions are in `LOST`.
- **A broken variant is broken for v1 too, in the way `broken.py` says** (`sees`), **and one that v1 reads is expected to be imported.** v1 follows a link in some places and refuses it in others, for example. Only `both-folders` isn't shown to v1.

v1 only runs inside the parity runner's sandbox ([tests/parity](../parity/README.md)), which is used unchanged. It needs macOS, Python 3.11 and v1's source with test-hook programs in `build/`: `--v1 DIR` or `$DECKHAND_V1_SOURCE`, else `../rust-v1-src` beside this checkout.

**Not proved by v1 itself,** so their form is from its source: what only the window reads (`editor.json`, `browser/`, `ui/`, `claude-hints.json`, `background-core-noticed`), `ARCHIVE.md` and a note's `trigger:`, push keys and `usage-salt`, the markers `metrics/*-seeded` and `-retired` (not looked at in test mode), `core/`, `run/`, and the transcripts of Copilot and Antigravity. `tokens.json` and `handover.json` are signed with a session holder's key, which no fixture can have: v1 refuses them, as it should.

## Files

`whole.py`: what is in the fixture (`describe`), what v2 must have (`expected`), and how v1 writes it down (`build`). `broken.py`: the variants. `stores.py`: the comparison of names. `reads.py`: v1's files read back. `box.py`, `v1side.py`: start v1 on the fixture and ask it what it sees.

**A new store:** add it to `describe` and `expected`, write it in `build`, and give `v1side.Look` a `see_…` if v1 can be asked about it.
