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
The branch is green in CI at `8010a8d03` (W1-B, W1-C, W1-E, W1-F, `main` up to #724; run 51460155905). `main` up to #724 (faster window tests and local builds) is merged at `1b3c83a81`; there `scripts/window_cargo.py` and `tests/window.py --changed` learned that two of the window's crates are in `crates/`. Merged: W1-E, W1-B, W1-F, W1-C. In work: W1-A (fixes of part 2 on `rust/w1-a`, where part 1 is being merged in) and W1-D (fixes after its first review).
Next: W1-D's second review, then its merge. For W1-A, in this order:
1. Part 2's worker finished its fixes and merged part 1 into `rust/w1-a` (`d8c81a38b`); its last checks and report are to come. Part 1's second review is through.
2. **The design review of all commands** (asked for by the user on 2026-12-23), begun at `d8c81a38b` with 349 commands: one fresh reviewer, first without v1's names, then with them (the same run, continued). **Both halves are through and judged.** 26 proposals, all taken in whole or in part. The reviewer took parts of three back after seeing v1 (setup, Atlas's model picker, *propose* for a rule, one path for Pi). The rule behind most of them: leaving something out never makes a command do more. Three abilities were missing and are added: being told once when another session finishes, approving the panel of another machine's plugin, and putting a conversation's info into Atlas's prompt. Its result is judged by the
   orchestrator. Same ability with a simpler command: done, with one line for each family in the changes file and the parity rows on `merged`. An ability that may not be
   worth keeping: on the list under *For the user*, built as planned until they answer. It opens no decision again.
3. One round of changes: those and the fixes of part 1's second review together. Report with numbers: commands before and after, what was joined, what was turned down and why.
4. The last review of part 2, on the final commands. Then the merge, part 3 (catalogue, `Activity`) and W1-G; their briefs are written.

## Lanes
| Lane | Branch | State |
|---|---|---|
| Plan facts at the tag | merged | done: 27 numbered cites left, all read; every v1 store has a line in §4.2 or §4.3 |
| W0-B parity list | merged | done, **frozen at `v0.32.0`**: 35,341 items, 9,815 rows and 1,120 groups, 10,806 open; the 129 closed ones are `legacy`, by review alone. No unplanned loss. Fix round done; of 150 inherited answers drawn again 4 were wrong, and everything of their kind was corrected. Each lane's parity reviewer still reads its own rows |
| W0-E parity runner | merged | done: 24 scenarios, all passed twice on v1 at the tag |
| W0-D fixtures | merged (`b37de8448`) | two review rounds, all findings fixed. `tests/import-v1`: 184 variants, 183 judged by v1 itself, 0 wrong on macOS and Linux. `tests/readonly-corpus`: 260 commands, 0 wrong on macOS |
| W0-F Chromium | merged to `main` (#713), and from there into this branch | done: Chromium 156.0.8078.149, with a weekly check for newer builds. The other browser scenes fail on the old Chromium too, because v1's window lacks their steps (W5-B) |
| W0-A workspace | merged | done: 15 crates with every module declared, boundary rules, `scripts/check-rust.sh` (the root workspace's checks), CI jobs `rust` and `rust-rules`. Nine review findings fixed. All of CI passed on its branch at `8348d245f`, the window on macOS, Linux and Windows included. So did all of CI on this branch at `15c5cc606`, with the review's fixes |
| W1-A protocol | `rust/w1-a`, `rust/w1-a-fixes` | part 1's first review: blocked, 13 findings, all accepted (v1 arguments and results that got lost, documents, large views, numbers, negotiation); fixed on `rust/w1-a-fixes` (`c1cca6b35`), with a check over every argument, answer and refusal of v1 (`tests/v1/answers.toml`), and the crate's test build down from 289 to 67 s of CPU time; second review (its last): blocked, 16 findings, 14 accepted whole or in part and two halves turned down. The largest: the store's epoch isn't on the wire, accepted values can become unreadable when passed on, and the list of v1's answers misses what v1's code writes by hand (of 40 commands looked at, 20 had such fields; the orchestrator found that). They are fixed together with the design review's changes, and the orchestrator checks them itself. Part 2's worker merges it into `rust/w1-a` at the end of its round. Part 2 (authority, policy, Z3, sandbox profile): built at `b75cda689`; first review (Neon, since OpenAI's model declined it): blocked, 16 findings, each read against the code, v1 and the plan. 13 accepted whole or in part, two not (what a refusal tells about a muted tab; `memory.forget` by a tab's agent, which is a named difference), one of tests in part. The main cause: the comparison with v1 saw v1's command table and not the 489 lines in its handlers that look at the caller. Being fixed on `rust/w1-a`; a second review follows once both parts are together |
| W1-B trust, holder wire, OS | merged | done: both review rounds fixed, 14 more planted faults of the orchestrator's all caught, no parity row open. Its CI run was green but for 15 tests of the window's git code on Windows, which #714 broke and this branch corrects (*Found on the way*) |
| W1-C files and stores | merged (`6c31c5a5a`) | done, both reviews used. 14 findings of the first round, 12 and 13 of the second (one of them for the lane that owns Pi's integration, *Found on the way*), all fixed. The orchestrator checked the end itself: six attacks of its own from the reviewers' steps (four of them break the old code, none the new), 16 planted faults, all caught; no test was dropped, 21 are new. Green on GitHub's macOS 15 and Linux (run 51444927661). Six parity rows went to other lanes: `proposal_store_fit` (2) to W4-D, the frontmatter round trip and three `behaviour:` rows to W4-C |
| W1-D syntax | `rust/w1-d` (`ecb89ddea`) | built, green on GitHub's Mac and Linux. First review: five findings, all fixed; no test dropped, 15 new. Tree-sitter has one changed line of ours in `vendor/tree-sitter/rust/`, since 48 KB with very many syntax errors took it 5 to 21 GB. **The comparison is done:** 257,080 texts made from real files (146,994 with syntax errors) read the same with it and without it, and so did 58,842 more pairs of the second reviewer, with the window's grammars and after edits. **Second review (the last): blocked, four findings, all right.** The main one: the guard that counted brackets before the parse refused ordinary files (a terminal log as a JSON string). It was older than the patch; the orchestrator measured 7,656 cases without it: no crash, under 300 MB, only long chains of operators come back late (up to 11.4 s). So the bracket and backtick limits go, the stack is sized by the text, and an operator limit stays only for grammars that need it. Last round in work (`W1-D-last.md`); the orchestrator checks it itself. Accepted: about ten of 38,000 hostile texts come back up to 2.1 s late instead of 0.5 s; one background worker is busy that long, and no session waits. v1 has the flaw too; the user decided to fix it in this work only. For W3-A: a text that ran out of time isn't read again until it changes; turn a lone `\r` into `\n` first; one `Syntax` for all threads; v1's limits are 512 KiB, 2,000 symbols, 500 ms, 256 KiB for an embedded block |
| W1-D, the window's half | `rust/w1-d-window` (`c47aa1fa9`) | contains all of `rust/w1-d`, so **only this branch is merged**. The window built with the same copy (`window/Cargo.toml`), a memory test in `deckhand-find`, and CI that starts the window's tests and makes its cache anew when the copy changes. The second review covered both halves; its one finding here (the cache's fallback key) is fixed at `bfd5f235e`. The full CI run at `c47aa1fa9` (51455741448) was red only in `rust-rules`: the boundary check's test copied a tree without our Tree-sitter; fixed at the branch's tip. Another full run is needed after W1-D's last round. On Windows one test fails that came with #721 and isn't ours (`path.join` in `deckhand-shell`'s `isolation.rs`); Atlas has the fix for `main` (`pm_17`), and it comes with the next merge |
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
- Also for your review, who may do what (§3.13): v1's confirmation mode `trusted` becomes `Allow`; agents may report for themselves, read a job's own inbox,
  forget notes of their own project and cancel their own requests; the window of a paired machine may approve services and plugins; approving a service and
  installing an update are the user's alone. The whole list with reasons: `NAMED` in `crates/deckhand-protocol/tests/v1_authority.rs`.
- What of v1's arguments, answers and refusals isn't in v2, each with its reason: `crates/deckhand-protocol/tests/v1/answers.toml` (278 entries).
- Yours to decide: whether to report Tree-sitter's memory flaw (W1-D) to its authors. You haven't answered this part; nobody was told. We carry one changed line, in the core and the window, until they fix it.
- Flaws of v1 that only v2 closes: a repository can make Deckhand's `git` run a program of its own, by its settings or by a `commondir`; a huge regular expression
  gets past a plugin's time limit; `agy-lock.ts` can take away a lock that is in use.
- **Abilities that may not be worth keeping:** none. The design review of the commands had two candidates (plugins that hide rows in the sidebar, and copying a session's info) and took both back after reading how v1 guards and uses them. So there is nothing for you to decide here.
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
  `Git::run` takes only listed options and refuses others (`NotAllowed`); put `--` before names, and always before branches to delete. `Saved::KeptBeside` says
  whether the disk kept the text. For W3-D: `QueryLimits::memory` counts what SQLite takes in the whole program; read a chat on with `Lines::place` and
  `Lines::go_on`; the index holds random tags, not ids. A `Place` doesn't notice a change that lies only between the first and last 4 KiB before it.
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
- For W3-A: syntax runs on a bounded number of background workers; a text that ran out of time stays plain and isn't read again until it changes. A text made to be as bad as possible (512 KiB, limit 500 ms) comes back up to about 6 s late and takes up to about 600 MB for that time (572 measured), so choose the number of workers by that, and let neither closing a file nor quitting wait for one. Ordinary files are read in time; they came first when the guard before the parse was decided (W1-D's last round).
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
