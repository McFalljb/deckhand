# Changes from the plan

One line for each change: what, why, where. The newest at the bottom of its list. At the top: anything about an invariant (plan §1) or a
resolved decision (§8) that proved impossible.

## Invariants and decisions that could not be kept as written
None.

## For the user's review
- **Image route of #633:** built as the plan describes, without waiting for a yes (the user's order of 2026-12-22). *(Wave 1 and 3)*

## Changes
| Date | What | Why | Where |
|---|---|---|---|
| 2026-12-23 | The early history of `feat/rust-core` is one commit on top of `v0.32.0` | It held local paths, and the repository is public | git |
| 2026-12-23 | Speed is compared with a kept v1 build, run beside v2 on the same machine at the same time, not only with numbers written down once | Numbers from a shared, busy Mac can't be compared weeks later | D7, W6-B |
| 2026-12-23 | Whether Deckhand may look for updates by itself (`checks` in `update.json`) is imported | The plan imported nothing from that file, so a user who had turned it off would find it on again | §4.3, W5-A |
| 2026-12-23 | The window's `editor.json` is used in place, like `ui/` | It is new in 0.32.0 and had no line. The user edits it and may keep it elsewhere through a link | §4.2, W5-B |
| 2026-12-23 | Every other file of the data folder that had no line has one: used in place, made again, left as a record, or gone with v1 | 47 rows of the parity list had no line in the plan to point at | §4.2, §4.3 |
| 2026-12-23 | A data folder still called `pi-desk` is found by v1's own rule | A user who comes straight from 0.25.0 or older still has it there | §4.1, W5-A |
| 2026-12-23 | Process groups that a mod's `exec` left behind (`mod-execs`) are stopped with v1 | No step of the switch knew of them | §4.3, W5-A |
| 2026-12-23 | v2 keeps the rules of v1's new save: swap, look at what came out, put another program's file back, and never write over it when Save is pressed again | 0.32.0 has them (#709); a plain atomic rename would lose the other program's version | W1-C, W3-A |
| 2026-12-23 | #634: v1 has fixed its cause. v2 must still show the time, no key twice in any reply, and that a broken line ends a call at once | 0.32.0 (#709) | §6, W2-C, W4-A |
| 2026-12-23 | The window's own copy of the credential rules has to pass the shared cases too | `deckhand-find` reads and replaces files without the core, and doesn't run `tests/credential-paths/cases.json` today | W5-B |
| 2026-12-23 | Checks that read Odin source and are still wanted are ported before Odin goes: guide coverage, actions against commands, environment reads, no test hook in a release | "Remove the guards" would have dropped them | W6-C, W6-D |
| 2026-12-23 | Memory is designed anew: one kind of note, four commands, one check for every route | The user approved it on 2026-12-22; v1's notes leak between projects and forgotten ones come back | §3.16, D20, W3-D, W5-A |
| 2026-12-23 | v2's notes are in files of their own beside v1's, one file for each owner | v1's format can't say who owns a note, and v1's files must stay as they are for *Go back* | §3.16 B and F, §4.2 |
| 2026-12-23 | A shell that is still starting has a state of its own | v1 takes it for a running program: a needless question on closing, and sent text refused | §3.2, W1-B, W2-E, W3-B |
| 2026-12-23 | One copy of the credential rules, used by core and window | Two copies must agree, and only one was tested | W1-C, W5-B |
| 2026-12-23 | An almost empty `workspace.json` beside one that v1 set aside stops the import and asks | v1 starts empty when it can't read the file, so the import could have lost every project | §4.4, W5-A |
| 2026-12-23 | `deckhand diagnostics` prints real logs | v1's reads a file that nothing writes | W2-C |
| 2026-12-23 | A Linux machine does the builds and tests that aren't Mac-only | The build Mac is shared and in use | §7 |
