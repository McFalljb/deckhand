# Rust core: state of the work

What survives a compaction. The plan is [rust-core-rewrite.md](rust-core-rewrite.md); every change from it is one line in
[rust-core-changes.md](rust-core-changes.md). This repository is public: no local paths, machine names or private text here.
Facts about the build Mac are in a file outside the repository, named by the orchestrator's brief.

## Rules of this run
- The user ordered the whole build on 2026-12-22 and answers no questions on the way. Never merge to `main`, never publish a release.
- Workers and simplifiers: Opus 5.6 high. Reviewers: Astra 6.3 high. Out of quota: wait for the reset.
- At most three lanes that build at once. Two review rounds per lane, then a simplifier.
- Two machines: a Mac (window, signing, Keychain, launchd, Mac processes, Mac speed) and a Linux build machine (everything else by default). Each
  result names its system and commit. How to reach it is in the file outside the repository.
- `main` is merged in when it matters. In so far: `v0.32.0`, #711. Next: #712 (faster CI), **before W0-A** sets up the Rust jobs.
- Each lane: own worktree and branch `rust/<lane>`; the orchestrator merges, then removes the worktree and its `target`.

## Baseline
- **v1 is the tag `v0.32.0`** (`f01ccf0c2`), the first stable release with the GPUI window. The v1 source is a detached worktree of it.
- Kept outside the repository, because nothing can make them after W6-D: the v1 programs with test hooks (`-o:none` for the parity
  runner and `-o:speed` for speed comparisons), the last-v1 updater for tests, and the published release files, all with SHA-256.
- `close_session_confirms_and_forgets` failed by chance in the release's CI. Cause: v1 takes a shell that is still starting for a busy one. The
  test is corrected in #711; v2 doesn't copy the behaviour (plan §3.2).

## Now
**Wave 0.** In work: the plan's facts against the tag, the parity list against the tag, W0-D, and the leftovers of U1 and U10.

## Lanes
| Lane | Branch | State |
|---|---|---|
| W0-B parity list | in trunk | done at `80d1d947`: 32,100 items, 8,755 rows and 1,027 groups, 9,663 open. To be taken again at the tag, then frozen |
| W0-E parity runner | in trunk | done: 24 scenarios; self-test with 101 checks and 139 plants. v1 passes to be recorded again at the tag |
| U2 core shape | `rust/spike-u2` (local) | answered; results are in the plan |
| W0-D fixtures | `rust/w0-d` | unfinished, not reviewed |
| U10 crashes mid-message | `rust/spike-u10` | direction right (bytes with offsets, the core resumes from its own stored offset); its first checker passed a core that never delivers a prompt. Last full run and review missing |
| U1 size | `rust/spike-u1` | raw numbers, no report |

## Interfaces between lanes
- `tests/parity/v1-passes.json` (W0-E writes, W0-B's check reads): `{"scenarios": {"<name>": {"digest": "<sha256>",
  "v1_commit": "…", "core_sha256": "…", "at": "<UTC time>"}}}`. `python3 tests/parity/run.py --digest NAME` prints a
  scenario's current digest; a recorded pass with another digest is stale.
- A row's test is `parity:<name>`, or a v2 test with the v1 cases it re-uses and why the result can't be seen from outside.

## Found on the way
- 70 of v1's Odin tests have an indented `@(test)` (`src/fsio`, inside `when` blocks): a line-start regex misses them.
- **v1 bug:** the holder's `next_timer_ms` (`src/holder/holder.odin`) leaves out the supervisor's planned relaunch, so a
  crashed core with no open terminal came back after about 60 s, not 1 s.
- v1 saves up to a second late, so a crash loses what was opened in the last second.
- v1's docs contradict v1's code in places (`jobs_resume` "user only", a lifetime cap on peers, seven more; notes on their rows). The code counts.
- The parity runner must run from a folder under the home folder: from `/tmp` its isolation proof refuses, rightly.

## Plan corrections still to make
- About 30 small stores have no line in §4.2/§4.3 (rows with the note "the plan's store tables have no line for it"). W0-D goes through them.
- `set_confirm_policy` has the modes `ask`, `trusted` and `auto`; the matrix of §3.13 has Deny, Ask, Allow. W1-A must say what `trusted` becomes.
- Results of U10 into §3.4 and §9.
- The new memory design (four commands, one kind of note) into the plan for W3-D and W5-A, before Wave 3.
