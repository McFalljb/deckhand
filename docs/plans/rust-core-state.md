# Rust core: state of the work

What survives a compaction. The plan is [rust-core-rewrite.md](rust-core-rewrite.md); every change from it is one line in
[rust-core-changes.md](rust-core-changes.md). This repository is public: no local paths, machine names or private text here.
Facts about the build Mac are in a file outside the repository, named by the orchestrator's brief.

## Rules of this run
- The user ordered the whole build on 2026-12-22 and answers no questions on the way. Never merge to `main`, never publish a release.
- Workers and simplifiers: Opus 5.6 high. Reviewers: Astra 6.3 high. Out of quota: wait for the reset.
- At most three lanes that build at once on the Mac; more on the Linux machine. Two review rounds per lane, then a simplifier.
- **The Linux machine is the default, in every round, for reviewers too.** The Mac is in use: there only the window's own crates, signing, Keychain,
  launchd, Mac speed and a short check of Mac processes. The root workspace is checked on a Mac once before the merge, by GitHub's macOS job. Each brief
  names its default machine, each report where its heavy runs ran. Each
  result names its system and commit. How to reach it is in the file outside the repository.
- `main` is merged in when it matters. In so far: `v0.32.0`, #711, #712 (the faster CI, which W0-A builds on).
- Each lane: own worktree and branch `rust/<lane>`; the orchestrator merges, then removes the worktree and its `target`.

## Baseline
- **v1 is the tag `v0.32.0`** (`f01ccf0c2`), the first stable release with the GPUI window. The v1 source is a detached worktree of it.
- Kept outside the repository, because nothing can make them after W6-D: the v1 programs with test hooks (`-o:none` for the parity
  runner and `-o:speed` for speed comparisons), the last-v1 updater for tests, and the published release files, all with SHA-256.
- `close_session_confirms_and_forgets` failed by chance in the release's CI. Cause: v1 takes a shell that is still starting for a busy one. The
  test is corrected in #711; v2 doesn't copy the behaviour (plan §3.2).

## Now
**Wave 1 has started; of Wave 0, W0-D's last fixes and U10 are open.** The plan is corrected against the tag and reviewed; its 25 findings are answered in the plan (§3.2, §3.16, §4, §7).
In work: W0-A, the fix rounds of W0-B and W0-D, U10's second review, W0-F. The user's Atlas has had the first message.
Next: when this branch's CI is green, Wave 1 starts with W1-A (part 1), W1-C, W1-D, W1-E and W1-F; W1-B follows when U10 is in the plan.

## Lanes
| Lane | Branch | State |
|---|---|---|
| Plan facts at the tag | merged | done: 27 numbered cites left, all read; every v1 store has a line in §4.2 or §4.3 |
| W0-B parity list | merged | done, **frozen at `v0.32.0`**: 35,341 items, 9,815 rows and 1,120 groups, 10,806 open; the 129 closed ones are `legacy`, by review alone. No unplanned loss. Fix round done; of 150 inherited answers drawn again 4 were wrong, and everything of their kind was corrected. Each lane's parity reviewer still reads its own rows |
| W0-E parity runner | merged | done: 24 scenarios, all passed twice on v1 at the tag |
| W0-D fixtures | `rust/w0-d` | first round merged. Second review: approve with eight fixes, the last ones, in work. 182 broken variants, 181 judged by v1 itself; corpus of 260 commands. Used first by W5-A and W5-D, so Wave 1 doesn't wait for it |
| W0-F Chromium | `chore/chromium-update`, from the tag | built at `308e20396`: Chromium 156.0.8078.149. Smoke scene and guards pass; the other browser scenes fail on the old Chromium too, because v1's window lacks their steps (W5-B). Reviewed (approve with fixes, all made). **Pull request #713 to `main`, which waits for the user.** CI is green at `6598e05f3`; merged into this branch |
| W0-A workspace | merged | done: 15 crates with every module declared, boundary rules, `scripts/check-rust.sh` (the root workspace's checks), CI jobs `rust` and `rust-rules`. Nine review findings fixed. All of CI passed on its branch at `8348d245f`, the window on macOS, Linux and Windows included. So did all of CI on this branch at `15c5cc606`, with the review's fixes |
| W1-A protocol, part 1 of 3 | `rust/w1-a` | in work: ids, frames, codec, commands, views. Then part 2 (authority, policy, Z3) and 3 (agent catalogue, `Activity`) |
| W1-B trust, holder wire, OS | none yet | brief ready; waits for U10 |
| W1-C files and stores | `rust/w1-c` | in work |
| W1-D syntax | `rust/w1-d` | in work, U1 first |
| W1-E release signing | `rust/w1-e` | in work |
| W1-F JS sandbox | `rust/w1-f` | in work |
| U2 core shape | `rust/spike-u2` (local) | answered; results are in the plan |
| U10 crashes mid-message | `rust/spike-u10` (local) | final run at `4c3e91153`, macOS: 13,432 runs with 28,799 kills, 0 wrong, and 71 of 330 wrong in the power-cut row, the known limit (holder gone **and** store older). Every finding of the second review reproduced and fixed. **That review is incomplete:** the reviewer's provider stopped it twice with a false *cybersecurity* flag. A simplifier found seven cuts, all accepted (only the attached core asks for an upgrade; no half-close, no `RESUME`, no `cap`). The first run on Linux had 2 of 474 wrong with the holder killed, and the checker died once. Both are in work with the cuts. Then its text goes into §3.4, §4 and W1-B |
| U1 size | `rust/spike-u1` (local) | raw numbers; W1-D's first step |

## Interfaces between lanes
- `tests/parity/v1-passes.json` (W0-E writes, W0-B's check reads): `{"scenarios": {"<name>": {"digest": "<sha256>",
  "v1_commit": "…", "core_sha256": "…", "at": "<UTC time>"}}}`. `python3 tests/parity/run.py --digest NAME` prints a
  scenario's current digest; a recorded pass with another digest is stale.
- A row's test is `parity:<name>#<step>`, or a v2 test with the v1 cases it re-uses and why the result can't be seen from outside. `tests/parity/v2-passes.json`
  (W2-C writes) has the form of `v1-passes.json`, with `v2_commit`.

## For the user
- Reviews by Astra of crash, process and security code can be stopped by OpenAI's filter, as happened to U10. W1-B, W2-B, W3-E and W4-G are of that kind. If it
  happens there, the lane is marked *review incomplete* here. OpenAI offers its *Daybreak* access for such work; only the user can apply.

## Found on the way
- For W1-B: on Linux `siginfo_t`'s `si_pid` is a method, on macOS a field too (U10's prototype used the field). For W4-F: the core gets its time zone from
  outside or uses `TimeZoneDatabase::bundled()`; parsing a zoned time from text reads the machine's files, and Clippy can't see that. For W5-B: use
  `deckhand-files` with `default-features = false`.
- GitHub lists 20 known flaws in `main`'s dependencies. 18 are the npm package `tar`, a development tool in `tests/formal` (fixed in 8.0.2): W1-A owns that
  folder and updates it. The other two are in the window: `rsa` (fixed in 0.10) and `glib` (Linux only, fixed in 0.20): W5-B sees whether they are reached.
- 70 of v1's Odin tests have an indented `@(test)` (`src/fsio`, inside `when` blocks): a line-start regex misses them.
- **v1 bug:** the holder's `next_timer_ms` (`src/holder/holder.odin`) leaves out the supervisor's planned relaunch, so a
  crashed core with no open terminal came back after about 60 s, not 1 s.
- v1 saves up to a second late, so a crash loses what was opened in the last second.
- v1's docs contradict v1's code in places (`jobs_resume` "user only", a lifetime cap on peers, seven more; notes on their rows). The code counts.
- For W5-A, from W0-D: its test starts the holder in the *old* folder for `both-folders`. The SQLite side files of `timelines-log`, `timelines-log-torn`
  and `timelines-hot-journal` differ from build to build, so build such a tree once and compare it with itself. `ARCHIVE.md`'s form and a note's
  `trigger:` are taken from v1's source, since v1 shows neither.
- For W5-D and W4-G: nine rows of the read-only corpus write nothing, but don't show *who* stopped the write; its check names them at each run.
- The parity runner must run from a folder under the home folder: from `/tmp` its isolation proof refuses, rightly.

## Plan corrections still to make
- `set_confirm_policy` has the modes `ask`, `trusted` and `auto`; the matrix of §3.13 has Deny, Ask, Allow. W1-A must say what `trusted` becomes.
- Results of U10 into §3.4 and §9.
