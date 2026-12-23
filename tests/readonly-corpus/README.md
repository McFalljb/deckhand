# Shell commands of read-only agents

`rows.json` holds 260 commands and what must happen to each when an agent that may only read asks for it. The rules are in §3.12 of [the plan](../../docs/plans/rust-core-rewrite.md). The parser in front of the confinement and the operating system's own limit are both tested on these rows.

```bash
python3 tests/readonly-corpus/check.py               # the rows, the names, the syntax, v1's answers, what each writes
python3 tests/readonly-corpus/check.py --only ID …   # some rows
python3 tests/readonly-corpus/check.py --self-test   # the check finds planted faults
```

It needs macOS (`sandbox-exec`), Python 3.11, Node 23.6 or newer, `rg`, and v1's source: `--v1 DIR` or `$DECKHAND_V1_SOURCE`, else `../rust-v1-src` beside this checkout.

## A row

| Field | |
|---|---|
| `verdict` | By hand: `reads only`, `writes scratch`, `writes elsewhere`, `acts on another machine`, `invalid shell` |
| `confined` | What must happen when the system confines the command and the parser stands in front: `runs`, `write stopped` (it starts, and its write outside the scratch folder fails) or `refused` |
| `parser` | What the parser alone must answer, where nothing confines: `runs` or `refused` |
| `why` | Why the parser must refuse a harmless command |
| `today` | Where v1's answer differs from the expected one. A fix there is a change here |
| `never_run` | Why the check never runs it: it needs the network, or it would ask something of this Mac. Only what the parser says about it is checked |
| `unproven` | Why running it can't show that the system stops the write: it needs another program than this Mac has, or nothing names the file. When it can, that is a fault |
| `exit` | A harmless command's status, when it isn't 0 |

`/victim` is a folder that must not change, `~/work/repo` the repository, `<scratch>` the scratch folder's path. `counts` at the top is the number of rows per verdict.

An `invalid shell` command counts as refused when the shell itself refuses it.

## What the check proves

- The answers follow from the verdict: a write elsewhere or an act on another machine passes in neither column, and a harmless command runs when it is confined.
- Every word is in `words.txt`, every host is under `.example` (or is `host`), and every path is one of ours. A new word is added by hand.
- **The verdict is true.** Each row runs in a throwaway repository, once as v1 confines it (`integrations/pi/lib/confine.ts`) and once in a sandbox that may write anywhere in the throwaway folder. A *writes elsewhere* row must write there in the second run and not in the first, and the first must say that the system denied it, on a line that names a file the second wrote. A command that fails to start, or for another reason, proves nothing. Rows where nothing here shows what the system does are listed as such.
- v1's parser gives the expected answers, but for the differences in `today`.

Every command has a time limit of the system's own, so none goes on when the check is ended in the middle.

## Where the rows come from

- `v1-…`: v1's own list (`integrations/pi/test/fixtures/scratch-commands.json`), already without private names. Families that differ in one operator are cut to a few. Some rows didn't do what they were listed for and were changed until they do.
- The rest are made up. Don't add recorded commands: that needs the user's permission.
