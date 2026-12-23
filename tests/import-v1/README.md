# A v1 data folder for the importer

`make.py` writes a made-up v1 data folder and home folder with every store that §4.2 and §4.3 of [the plan](../../docs/plans/rust-core-rewrite.md) name, and broken variants of it. v2's importer (W5-A) is built and tested on them. Nothing in them is anybody's, and nothing is a real credential.

```bash
python3 tests/import-v1/make.py OUT                      # OUT/data, OUT/home, OUT/expected.json
python3 tests/import-v1/make.py OUT --variant NAME       # one broken variant; --list says what they are
python3 tests/import-v1/make.py --check                  # the fixture against the plan, v1's source and v1 itself: about 5 minutes
python3 tests/import-v1/make.py --check --only NAME …    # some variants
python3 tests/import-v1/make.py --self-test              # --check finds planted faults
```

v1's files hold absolute paths: `--root ROOT` builds a tree that will be used at ROOT. The same ROOT and `--now` give the same bytes.

`--check` needs Python 3.11, macOS and v1's source with test-hook programs in `build/`: `--v1 DIR` or `$DECKHAND_V1_SOURCE`, else `../rust-v1-src` beside this checkout. v1 only ever runs inside the parity runner's sandbox ([tests/parity](../parity/README.md)), which is used unchanged.

## The files here

| File | |
|---|---|
| `whole.py` | What is in the fixture in neutral words (`describe`), what v2 must have after importing it (`expected`), and how v1 writes it down (`build`) |
| `broken.py` | The variants: the change, and what §4.4 says v2 must do |
| `stores.py` | Every store the plan names, where the fixture has it, and how v1 proved it. Also the names v1 uses and the plan lacks |
| `expected.json` | Counts and names from the description, never read back from the files. For a variant, `instead` is a merge patch on them. `"unreadable"` is a value that can't be known and must be reported |
| `observed.json` | What v1 did with the whole fixture, with one change to each store, and with each variant |
| `older/` | `workspace.json` as older versions wrote it, from v1's own `tests/persist/fixtures` |
| `box.py`, `v1side.py` | Start v1 on the fixture in the parity runner's sandbox, and ask it what it sees |

## How v1 proves a store

`stores.py` says which of these holds for each:

- **shown**: v1 says it back over its own commands and state, and the answer is what the description says.
- **kept**: v1 was asked for one harmless change, and everything else that was in the file is still in what it wrote.
- **left**: v1 can't be asked about it from outside. It ran on the file, complained about nothing and left it as it was.
- **source**: v1 doesn't look at it in test mode, so its form comes from the source.

Three lines in v1's log are expected, and `make.py` lists them (`LOG`). Any other complaint fails the check.

## Changing it

- A new store: add it to `describe` and `expected`, write it in `build`, say in `stores.py` how v1 proves it, and give `v1side.Look` a `see_…`.
- After a change to the description: `make.py --write`, and read the diff.
- After a change to a variant, or with another v1: `make.py --observe` (`--only NAME`), and read the diff. It is the record of what v1 really does.
- Three variants about the data folder's place (`folder-…`) can't be shown to v1: the parity runner insists on `DECKHAND_DATA_DIR`. What v1 does there is in `data_dir_pick` and `data_dir_move` (`src/core/platform.odin`) and their tests.
