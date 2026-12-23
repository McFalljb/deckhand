# Rust core: state of the work

What survives a compaction. The plan is [rust-core-rewrite.md](rust-core-rewrite.md); every change from it is one line in
[rust-core-changes.md](rust-core-changes.md). This repository is public: no local paths, machine names or private text here.
Facts about the build Mac are in a file outside the repository, named by the orchestrator's brief.

## Rules of this run
- The user ordered the whole build on 2026-12-22 and answers no questions on the way. Never merge to `main`, never publish a release.
- Workers and simplifiers: Opus 5.6 high. Reviewers: Astra 6.3 high. Out of quota: wait for the reset.
- **If OpenAI's filter stops a review, Gemini 4 Neon high does it instead, whole and with the same brief** (user, 2026-12-23, for exactly this case). The orchestrator
  checks its findings before acting on them. So no lane stays *review incomplete*.
- At most three lanes that build at once on the Mac; more on the Linux machine. Two review rounds per lane, then a simplifier.
- **The Linux machine is the default, in every round, for reviewers too.** The Mac is in use: there only the window's own crates, signing, Keychain,
  launchd, Mac speed and a short check of Mac processes. The root workspace is checked on a Mac once before the merge, by GitHub's macOS job. Each brief
  names its default machine, each report where its heavy runs ran. Each
  result names its system and commit. How to reach it is in the file outside the repository.
- **`main` is merged in:** faster tests and CI at the first quiet point after they land there, without waiting for a v1 release. In so far: `v0.32.0`, #711, #712
  (the faster CI, which W0-A builds on), #713 (Chromium), #714 (the window's tests in half the time), #717 (`v0.32.2`, the app opens on Macs without nix), #718, #715 (fewer Macs for a pull request), #720, #721 (a smaller window) and #722 (the git tests on Windows).
- **The baseline follows v1** (user, 2026-12-23). At each new v1 release, compare it with the baseline. If something that ships from `src/`, `window/`, `web/` or
  `integrations/` changed what a user or an agent can do, the baseline moves to that tag: inventory again, settle the new and changed rows only, rebuild the v1
  source worktree and the kept test-hook builds, record again only the v1 passes it touches. If only tests or CI changed, the name moves and one line says so.
  The last comparison comes before W6-D deletes the Odin code.
- Each lane: own worktree and branch `rust/<lane>`; the orchestrator merges, then removes the worktree and its `target`.

## Baseline
- **v1 is the tag `v0.32.0`** (`f01ccf0c2`), the first stable release with the GPUI window. The v1 source is a detached worktree of it.
- **The baseline is now called `v0.32.2`** (`6ba421f89`, in this branch), the last v1 that users have. Compared on 2026-12-23: since `v0.32.0` it ships a newer
  Chromium and a right link to macOS's libiconv, and no other change in what a user or an agent can do, so the inventory, the v1 worktree and the kept builds
  made at `v0.32.0` stand. The published files of all three are kept; W6-C's test from the last v1 release uses the last ones.
- `main` has one more fix, not released yet (#718: the window hears what the core said last, though its own write failed first). It is in the window's own
  code and came with the merge. W2-F keeps it when it moves the window to the new protocol.
- Kept outside the repository, because nothing can make them after W6-D: the v1 programs with test hooks (`-o:none` for the parity
  runner and `-o:speed` for speed comparisons), the last-v1 updater for tests, and the published release files, all with SHA-256.
- `close_session_confirms_and_forgets` failed by chance in the release's CI. Cause: v1 takes a shell that is still starting for a busy one. The
  test is corrected in #711; v2 doesn't copy the behaviour (plan §3.2).

## Now
**Wave 1 is being built.** Wave 0 is complete. The plan is corrected against the tag and reviewed; its 25 findings are answered in it (§3.2, §3.16, §4, §7).
The branch is green in CI at `70e24aca0` (W1-B, W1-E, W1-F, `main` up to #718); `ecb6514fd` with `main` up to #722 is running (51440151054). Merged: W1-E, W1-B, W1-F. In work: W1-A (fixes of part 1 on `rust/w1-a-fixes`, part 2 on `rust/w1-a`), W1-C and W1-D (fixes after their first review).
Next: second reviews of W1-C and W1-D, both W1-A branches merged and reviewed, then W1-A's part 3 (catalogue, `Activity`) and W1-G; their briefs are written.

## Lanes
| Lane | Branch | State |
|---|---|---|
| Plan facts at the tag | merged | done: 27 numbered cites left, all read; every v1 store has a line in §4.2 or §4.3 |
| W0-B parity list | merged | done, **frozen at `v0.32.0`**: 35,341 items, 9,815 rows and 1,120 groups, 10,806 open; the 129 closed ones are `legacy`, by review alone. No unplanned loss. Fix round done; of 150 inherited answers drawn again 4 were wrong, and everything of their kind was corrected. Each lane's parity reviewer still reads its own rows |
| W0-E parity runner | merged | done: 24 scenarios, all passed twice on v1 at the tag |
| W0-D fixtures | merged (`b37de8448`) | two review rounds, all findings fixed. `tests/import-v1`: 184 variants, 183 judged by v1 itself, 0 wrong on macOS and Linux. `tests/readonly-corpus`: 260 commands, 0 wrong on macOS |
| W0-F Chromium | merged to `main` (#713), and from there into this branch | done: Chromium 156.0.8078.149, with a weekly check for newer builds. The other browser scenes fail on the old Chromium too, because v1's window lacks their steps (W5-B) |
| W0-A workspace | merged | done: 15 crates with every module declared, boundary rules, `scripts/check-rust.sh` (the root workspace's checks), CI jobs `rust` and `rust-rules`. Nine review findings fixed. All of CI passed on its branch at `8348d245f`, the window on macOS, Linux and Windows included. So did all of CI on this branch at `15c5cc606`, with the review's fixes |
| W1-A protocol | `rust/w1-a`, `rust/w1-a-fixes` | part 1's first review: blocked, 13 findings, all accepted (v1 arguments and results that got lost, documents, large views, numbers, negotiation); being fixed on `rust/w1-a-fixes` with a check over every argument and result field of v1, and the crate's compile time with it. Part 2 (authority, policy, Z3, sandbox profile): built at `b75cda689`; first review (Neon, since OpenAI's model declined it): blocked, 16 findings, each read against the code, v1 and the plan. 13 accepted whole or in part, two not (what a refusal tells about a muted tab; `memory.forget` by a tab's agent, which is a named difference), one of tests in part. The main cause: the comparison with v1 saw v1's command table and not the 489 lines in its handlers that look at the caller. Being fixed on `rust/w1-a`; a second review follows once both parts are together |
| W1-B trust, holder wire, OS | merged | done: both review rounds fixed, 14 more planted faults of the orchestrator's all caught, no parity row open. Its CI run was green but for 15 tests of the window's git code on Windows, which #714 broke and this branch corrects (*Found on the way*) |
| W1-C files and stores | `rust/w1-c` | all 14 findings of the first round fixed, git's `safe.directory` and moved submodules as in v1, a copy is named before it is sealed (macOS 15), one full flush for an operation with a test that counts. On top of the branch at `cee03f049`: 289 of 289 on Linux. Second review, first half (databases, transcripts, parsers, JSON files): blocked, 12 findings, all accepted, last fix round in work. Second half (saves, locks, copies, credentials, git; by Neon, since OpenAI's filter stopped Astra): blocked, 13 findings, each read against the code: 12 accepted whole or in part, in the same fix round, and one is for the lane that owns Pi's integration (*Found on the way*). GitHub's macOS 15 job is green (run 51433201782). After this round the orchestrator checks it with the reviewers' own steps. At the merge: `logic:` and `clamp:src/core/json_store.odin:proposal_store_fit` go to W4-D, and the plan says that SQLite itself flushes twice at a checkpoint and at the first commit after one |
| W1-D syntax | `rust/w1-d` | built (`4ca815e20`), green on GitHub's Mac and Linux. First review: blocked, five findings, all accepted: time and memory of hostile texts aren't really bounded, and four of the Markdown code and its tests. Fix round in work |
| W1-E release signing | merged (`d637ddabe`) | both review rounds done; green on GitHub's Mac and Linux at `d73220467`; no parity row open. For W6-C: how to pack the archive is in plan §3.6 |
| W1-F JS sandbox | merged | done: approved in the second review; the time limit holds while a regular expression is compiled, 34 patterns of the orchestrator's own stop within 111 ms of 100. Full CI green, Windows included (which also proves the corrected git tests). Known: no test holds the two guards against using a dead engine |
| U2 core shape | `rust/spike-u2` (local) | answered; results are in the plan |
| U10 crashes mid-message | `rust/spike-u10` (local, `faacd1b2b`) | done: two full runs green with the stricter checker at `6b1a83585`; results are in the plan (§3.4, §9). Keep the branch and its worktree until W2-B has taken over its wire tests and faults |
| U1 size | in W1-D | answered, plan §9 |

## Interfaces between lanes
- `tests/parity/v1-passes.json` (W0-E writes, W0-B's check reads): `{"scenarios": {"<name>": {"digest": "<sha256>",
  "v1_commit": "…", "core_sha256": "…", "at": "<UTC time>"}}}`. `python3 tests/parity/run.py --digest NAME` prints a
  scenario's current digest; a recorded pass with another digest is stale.
- A row's test is `parity:<name>#<step>`, or a v2 test with the v1 cases it re-uses and why the result can't be seen from outside. `tests/parity/v2-passes.json`
  (W2-C writes) has the form of `v1-passes.json`, with `v2_commit`.

## For the user
- For your review at the end: v2's notes live in `<main folder>/agent-notes/` (v1 would index a folder below `memory/` for every project); an agent's `--pin` asks
  you, except on `Free`, since the core can't know where a text came from; the image route of #633.
- The weekly Chromium check turns red around 13 January if there is no newer stable build. Chrome's fixes of 15 and 17 December aren't in one yet.

## Found on the way
- Any plain log file (W2-B's `current.log` too): Linux ends a long append early when its writer is killed (226 of 300 tries with 30 KB, macOS none). A log needs a length or a checksum per record, or a reader that drops an unfinished last line.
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
- From W1-B. For W2-B, W2-F and `deckhand-serve`: on macOS any read of a Unix socket puts descriptors that were sent along into the process, silently, so
  read sockets with `deckhand_os::sock::receive` only. For W2-B: the re-exec that disclaims TCC responsibility isn't in `deckhand-os`. For W2-E: macOS
  also answers *connection refused* when too many wait, so try several times before a holder counts as dead. For W2-F: `peer_dr_check` in the window
  still works without the proof of not being forked; remove it there.
- From W1-C. For W3-A: stage with `UpdateIndex` (`--add --remove -z --stdin`); the user's own commit doesn't go through the launcher, since it must run their
  hooks; ask the user when `Found::is_redirected`. For W3-D: an agent's SQL has no `LIKE` or `GLOB`, but `instr()`. `accounts::update` never waits: try again.
- CI for a lane: `gh workflow run ci.yml --ref rust/LANE -f rust_only=true` (one Mac job instead of six). Pushing a lane's branch starts nothing by itself. A lane that touches something the window is built with (`deckhand-trust`, `vendor/quickjs-ng`, whatever `window/Cargo.lock` names) needs the full run, without `rust_only`: only that builds the window on Windows.
- macOS 15 (GitHub's) refuses what macOS 27 allows: a folder its owner can't write can't be renamed there. A pass on the user's Mac is no proof for older systems.
- Second reviews are done by a worker with the reviewers' model in a throwaway worktree (`WAVE-breaker.md` in the private working folder): the reviewer role can't change files, so it never planted a fault or ran an attack of its own.
- For W2-A and W2-B: `Framed::next` gives a message together with its own descriptor, and nothing is read past it. Call `next` after every read; `room` panics otherwise. A dense stream of tiny frames costs 1.5 µs each.
- **Windows runs only by hand and at night**, on `main` too. So #714's shared pair of test repositories failed there unseen: git doubles each `\` of a path in its configuration, and the copy
  looked for single ones. Corrected in `window/src/git/repo/tests.rs`; `main` was told.
- **What a program loads:** the `libc` crate makes every Rust program ask for libiconv, and nix's linker takes nix's. `deckhand-os/build.rs` points at macOS's own. Before a merge
  run `scripts/check-rust.sh links` on a Mac under devbox: GitHub's Macs have no nix and can't show it. On Linux only CI's build is fit for others; W6-C packs that one.
- **Merging lanes:** the parity list conflicts when two lanes close neighbouring rows. Merge it row by row, never by hand (a script beside the orchestrator's briefs does it).
- **Compile time:** the tests of `deckhand-protocol` took over 5 minutes of CPU and 5 GB on `rust/w1-a-fixes`; its worker looks for the cause. Every later lane builds that crate.
- **Syncs:** `File::sync_all` on a Mac flushes the whole drive for every program (about 15 ms, and all others wait). One for each operation at most, counted in the tests; loops with
  syncs only on Linux or on a RAM disk.
- For W2-A: when the policy changes, the rights of running agents are worked out again from the top of the chain, by calling `AgentRights::child` once more. So the core keeps `asked` and `place` of every agent it starts.
- For the lane that owns Pi's integration: `integrations/pi/lib/agy-lock.ts` looks at a lock's name twice (`statSync`, then `readFileSync`). If the lock is let go in between and its inode is used again, a live lock is taken for an old empty one and removed, and one change to `accounts.json` can get lost. It has to look at the open file. v1 has the flaw too.
- For W3-A: syntax runs on a bounded number of background workers; a text that ran out of time stays plain and isn't read again until it changes.
- A test ends what it starts, also when it fails: a guard right after the spawn, and children that end by themselves. For every lane with real processes (W2-B, W2-E, W4-G, the simulator's real runs).
- For W2-A and W2-B: call `Links::next` until it is empty before the next read; if the answer to an `INPUT_IF_IDLE` is lost, its outcome is unknown.
- For W2-A and W3-B, macOS: a shell whose file was replaced by an update counts as another program, so text that needs an idle shell is refused there.
- For the lanes that read agents' files (W4-A, W4-B, W5-D): v1 reads transcripts nested 128 deep, mends bad UTF-8 in them and takes comments in Pi's settings; `deckhand-protocol` does none of that.
- For W3-A: edits *inside* a submodule: open each submodule that `deckhand-files` lists as a repository of its own, by the same rules, so that they show as in v1.
- From W1-E. For W4-G: `newer_than: None` when pairing; choose `max_unpacked` and a limit for the packed size (v1: 128 MB); check the code requirement after
  unpacking on a Mac; sync before switching. For W4-H: `update_signatures` and `update_sig_file_format` are covered, their rows are yours. For W6-C: the
  names of release files are in `manifest.rs`.
- From W1-F. For W2-C: remove `expect(dead_code)` in `sandbox/mod.rs`; load the source again after `is_dead()`. For W1-A and W4-I: `mod_ui_prompt`,
  `mod.action` and `mod.exec.done` are spelled the same in Rust and in `prelude.js`; a command may nest 64 deep.
- For W5-A, from W0-D: its test starts the holder in the *old* folder for `both-folders`. The SQLite side files of `timelines-log`, `timelines-log-torn`
  and `timelines-hot-journal` differ from build to build, so build such a tree once and compare it with itself. `ARCHIVE.md`'s form and a note's
  `trigger:` are taken from v1's source, since v1 shows neither.
- For W5-D and W4-G: nine rows of the read-only corpus write nothing, but don't show *who* stopped the write; its check names them at each run.
- The parity runner must run from a folder under the home folder: from `/tmp` its isolation proof refuses, rightly.

## Plan corrections still to make
- `set_confirm_policy` has the modes `ask`, `trusted` and `auto`; the matrix of §3.13 has Deny, Ask, Allow. W1-A must say what `trusted` becomes.
