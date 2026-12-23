# Parity scenarios

One scenario runs on two cores: v1 (Odin) and v2 (Rust). It says what a person or an agent gets done and what they
then notice. It passes on v1 first, which shows that it describes something real, and must then pass on v2
([plan §5.1](../../docs/plans/rust-core-rewrite.md#51-how-parity-is-enforced)).

```sh
tests/parity/build-v1.sh V1_SOURCE                 # once: v1's programs with test hooks, in V1_SOURCE/build
export DECKHAND_V1_BUILD=V1_SOURCE/build
python3 tests/parity/run.py --case NAME -v         # one, with every raw observation (--raw: uncut)
python3 tests/parity/run.py --all --runs 3 --record  # all, three times each; writes v1-passes.json
python3 tests/parity/run.py --list                 # what there is, and whether its v1 pass is still current
python3 tests/parity/run.py --self-test            # the runner says no when it must, and so does each case (8 minutes)
```

`--core v2` isn't built yet: it says so and exits 3. A failed scenario's logs are in `.out/NAME/`.

## Writing one

`cases/rename_a_file.toml`:

```toml
title = "Rename a file and see it under its new name"
domain = "Projects, files, git"            # a domain of the plan's §5.2

[[step]]
write = { "$project/a.txt" = "a\n" }       # $project, $home, $world: throwaway folders

[[step]]
do = "open a project"                      # an action, in words. How v1 does it: howto-v1.toml
with = { folder = "$project" }

[[step]]
do = "move"
as = "user"                                # the default; or atlas, script, or an agent's name
with = { from = "$project/a.txt", to = "$project/b.txt" }
files."$project/b.txt" = { text = "a\n", mode = "644" }
files."$project/a.txt" = { exists = false }

[v1.do.move]                               # only this case needs it, so it is here
command = { type = "rename_path", from = "$from", to = "$to" }
```

- **A step does one thing:** `do`, `core` (`start`, `stop`, `crash`; it runs at the beginning), `run` (a program), `write` or
  `remove`. Or nothing, and only looks.
- **It expects** any of `see` (facts), `files`, `events` (in this order), `exit`, `reply = "asks"`, or `refused = "why"`. A
  refusal or a question also needs `same = [facts or files]`: nothing changed, also a moment later. The others are waited for
  (`within`, 15 s), so never sleep. A part that its action wouldn't look at is refused.
- **Every action must matter.** The self-test runs each case again with one action after another doing nothing, and with what was
  saved lost at each restart, and with what `WRONG` in `selftest.py` lists for it (it deletes too much, say). If the case still
  passes, drop that action or expect what it does. It must miss an expectation: a scenario that breaks proves nothing.
- **A value is exact, or** `{ matches, has, lacks, not, at_least, at_most, count, present }`. `{ gone = true }` needs an
  earlier step that saw it.
- **`agent = "anna"`** names the agent a step started. Then `as = "anna"` acts through its own process and token, `viewer =
  "anna"` looks as it does, `$anna` is its conversation, and `$agents/anna/heard` is what reached it. Agents are stand-ins (`agent.py`).
- **The how-to** (`[v1]`, `[v2]`, `howto-*.toml`) says how a step is sent and where a fact is read, never what to expect: the
  loader refuses that. Looking changes nothing: `ask` takes only the driver's `READS`. Keys hold no `$`. An event's `match` names its kind, and for `command` and `finished` also which one. A refusal's text pattern is there only to tell which refusal it was. `keep` takes ids from a reply, `find` from the state; what an agent should learn itself comes by `keep`, from its own replies.
- **Expect outcomes,** not v1's wording, field names or number of events.
- **What the plan changes** has `status = "changed by plan"` and `plan = "§3.10"` (or `"D8"`), and no `[v1]`. It runs on v2
  only: naming it for v1, or recording it, is refused.

## Safety

v1 runs as a copy, in a throwaway folder, with an environment built from a list. On macOS it also runs in a sandbox that can't
open your home, reach another socket or network, signal other processes, or start launchd tools or real agents. Every run proves
that first (`isolation.py`), and checks at the end that nothing is left. A build without test hooks is refused unstarted. Only
processes that are provably the run's are ended; another one with a file open there is named, and the run refused. A scenario that
takes 3 minutes is ended. At most four v1 cores run at once on a machine.

Limits:

- A process that leaves its parent between two looks (half a second) and holds no file of the run open is not found.
- On Linux only the environment protects, and v1's `user` steps don't work there.

**From another script** (`tests/import-v1`): inside `runs.outer`'s sandbox, `v1.Driver(world, programs, relay, prepared=DIR)` starts v1 on
copies of `DIR/data` and `DIR/home`, and `core_log()` is what it printed.
