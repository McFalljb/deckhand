# Rust core: state of the work

What survives a compaction. The plan is [rust-core-rewrite.md](rust-core-rewrite.md); every change from it is one line in
[rust-core-changes.md](rust-core-changes.md). This repository is public: no local paths, machine names or private text here.
Facts about the build Mac are in a file outside the repository, named by the orchestrator's brief.

## Rules of this run
- The user ordered the whole build on 2026-12-22 and answers no questions on the way. Never merge to `main`, never publish a release.
- Workers and simplifiers: Opus 5.6 xhigh (user, 2026-12-23; a resumed run keeps its old setting, so start new ones). Reviewers: Astra 6.3 high. Out of quota: wait for the reset.
- **If OpenAI's filter stops a review, Gemini 4 Neon high does it instead, whole and with the same brief** (user, 2026-12-23, for exactly this case). The orchestrator
  checks its findings before acting on them. So no lane stays *review incomplete*.
- At most three lanes that build at once on the Mac; more on the Linux machine. Two review rounds per lane, then a simplifier.
- **The Linux machine is the default, in every round, for reviewers too.** The Mac is in use: there only the window's own crates, signing, Keychain,
  launchd, Mac speed and a short check of Mac processes. The root workspace is checked on a Mac once before the merge, by GitHub's macOS job. Each brief
  names its default machine, each report where its heavy runs ran. Each
  result names its system and commit. How to reach it is in the file outside the repository.
- **`main` is merged in:** faster tests and CI at the first quiet point after they land there, without waiting for a v1 release. In so far: `v0.32.0`, #711, #712
  (the faster CI, which W0-A builds on), #713 (Chromium), #714 (the window's tests in half the time), #717 (`v0.32.2`, the app opens on Macs without nix), #718, #715 (fewer Macs for a pull request), #720, #721 (a smaller window) #722 (the git tests on Windows), #723 and #724 (faster window tests and local builds) and `v0.32.3` (#725 to #731: browser tabs, sidebar, the browser scenes on the new window, less compiling in CI).
- **The baseline follows v1** (user, 2026-12-23). At each new v1 release, compare it with the baseline. If something that ships from `src/`, `window/`, `web/` or
  `integrations/` changed what a user or an agent can do, the baseline moves to that tag: inventory again, settle the new and changed rows only, rebuild the v1
  source worktree and the kept test-hook builds, record again only the v1 passes it touches. If only tests or CI changed, the name moves and one line says so.
  The last comparison comes before W6-D deletes the Odin code.
- Each lane: own worktree and branch `rust/<lane>`; the orchestrator merges, then removes the worktree and its `target`.

## Baseline
- **v1 is the tag `v0.32.0`** (`f01ccf0c2`), the first stable release with the GPUI window. The v1 source is a detached worktree of it.
- **It was then called `v0.32.2`** (`6ba421f89`, in this branch), the last v1 that users have. Compared on 2026-12-23: since `v0.32.0` it ships a newer
  Chromium and a right link to macOS's libiconv, and no other change in what a user or an agent can do, so the inventory, the v1 worktree and the kept builds
  made at `v0.32.0` stand. The published files of all three are kept; W6-C's test from the last v1 release uses the last ones.
- **The baseline is `v0.32.3`** (`ba332e3e3`, in this branch) since 2026-12-23. It changed what users notice: browser tabs, the sidebar, *Add project*, the explorer, notices. 104 items were new, 73 changed, 4 gone; all are settled, and all 24 parity
  scenarios are recorded again on it. The kept programs are in `v0.32.3/` beside the older ones; the updater is `v0.32.0`'s, whose code is the same. Line numbers in the parity file still cite `v0.32.0`.
  v1's source stands in the worktree `rust-v1-src-0.32.3`; the one of `v0.32.0` is gone.
- W2-F keeps #718's fix (the window hears what the core said last, though its own write failed first) when it moves the window to the new protocol.
- Kept outside the repository, because nothing can make them after W6-D: the v1 programs with test hooks (`-o:none` for the parity
  runner and `-o:speed` for speed comparisons), the last-v1 updater for tests, and the published release files, all with SHA-256.
- `close_session_confirms_and_forgets` failed by chance in the release's CI. Cause: v1 takes a shell that is still starting for a busy one. The
  test is corrected in #711; v2 doesn't copy the behaviour (plan §3.2).

## Now
**Wave 1 is being built.** Wave 0 is complete. Merged: W1-E, W1-B, W1-F, W1-C, W1-D, **W1-A** (all three parts, and the comparison of v1's views), **W2-B**, **W2-A part 1** (the engine), and `main` up to `v0.32.3`. All of CI passed at `5007cdde2` (by hand, the window on macOS, Linux and Windows and
the browser scenes included) and what a push starts at `53033bc1b` (run 51586565747, with W1-A parts 1 and 2, the views comparison and W2-B in it).

1. **W1-A is merged** (parts 1 and 2, with the design review's changes, v1's answers and both halves of the last review). The orchestrator checked the last fixes itself: the reviewers' own steps, 11 planted faults, all caught, the search for refusals whose named settings
   don't lift them with ten times the settings and five seeds, and damaged messages again. Green on GitHub's macOS and Linux (run 51545536411), 507 tests. In it, one ability came back that a fix had taken from Atlas: to set one project's flags and account when the user agrees.
   **The comparison of v1's views and events with v2's is merged too** (`69c711a72`, green on GitHub's macOS and Linux, run 51582921599): 1,363 fields of 22 views, 178 of 16 events, 1,200 of the state stream and 512 fixed words, each with an answer that a test holds; 117 fields were missing and are built.
   Its reviews showed one mistake again and again: a client had to work out one fact from two others. So the core says it: `mark` is the dot as it is drawn, `tab.changed` comes for every tab whose mark moves, an offer of a harness is known by what changed, a proposal names what it changes and which command runs.
   **For other lanes:** *W2-A:* one function decides `mark`, a session's or project's is the strongest of its tabs'; `tab.changed` whenever one moves; an offer (`StatusView.offers`) is there also when no agent of that harness runs; names of changed files only by `OnlyHere::told_to`; `address`, `said` and `listen` are held only
   by comments, so they are left out by hand for a browser and another machine. *W2-A, W3-C:* `agent.reload` puts those that need a restart in `cant`, `wrong_kind` if a reload is enough for none, `unsupported` for a harness without one; whether an agent needs a restart is its own fact. *W4-F:* assert where the row is made that `JobRow.last`
   never holds a run that goes on; a note without a usable id goes into `broken`. *W5-A:* v1's closing rule `claude` becomes the one for all agents and `pi` the one with `harness: pi`; *Auto* asks in more cases than *working* (`commands.odin:1541–1577`): pi when unknown, working or waiting; other agents in any turn that isn't idle, or with a held text; a shell with something
   in front, and under every rule but *never* if its holder doesn't answer; an editor with unsaved changes, or if that isn't known. *W5-B:* draw `mark` as it is; the button of a bar shows when a need is `open`; the window words the offers; only it gets the flags themselves.
   **Part 3 is merged as well** (`259bded78`): the agent catalogue (one entry for each command an agent may use, and every text, flag and tool schema is made from it), `Activity` (what an agent is doing) and `news` (what waits for it). Both reviews were used up, so the orchestrator checked the end itself: the reviewers' steps, and 13 planted faults. One of them survived (a hook whose
   clock is ahead) and has a test now. Green on GitHub's macOS and Linux (run 51599429522). Settled in it: of each thing the newest word of a hook counts, and an end that was told stays; a second `wait` takes the first one's place; what an app is sent goes through byte for byte; a next step is one its reader can take; questions that don't wait are set, withdrawn and listed one by one;
   `agent.resume` also goes on with a finished agent; a tab without an agent can be watched; `deckhand shot --live` in place of `--attach`.
2. **Now side by side:**
   - **W2-A part 1, the engine, is merged** (2026-12-24; green on GitHub's macOS and Linux, run 51619649058): `deckhand-core` with 29 domain folders (two real examples, the rest stubs) and the list of who uses whom. [rust-core-engine.md](rust-core-engine.md) says how a lane writes a domain. After its last reviews a request got one home for its whole life (`engine/life.rs`), and every finding has a test that does
     the reviewer's own step. The orchestrator checked the end itself: 12 planted faults, all caught, and a search with 26 scripts that judges only by what everybody was told, what started and what is stored. It found what two reviews and 135 tests had missed: a request that had done something in an earlier step was told `disk_full`, `not_found` or `timeout`, as if nothing had happened. **Nothing that was done is called undone,
     whichever step did it.** 1.8 million runs after that: nothing. Settled with the fixes: a request has one record from its beginning to its end, whoever does its parts, and what acts leaves only from a store that the drive has; what waits in a queue is looked at again before it starts; one question for one thing, and it goes when its thing does; a refusal is an end; a cancel ends everything within 5 s;
     **saving is a worker's job like any other**, says what it means to replace, and never writes over another program's change; a full disk doesn't keep the core from starting; a window call is a border in the outbox; nobody hears events of their own; closing a tab asks the domains above by a trait; a view of several domains is built in `views/`.
     **Being built side by side:** part 2 (the simulator; its design is approved), 3a (`policy`), 3b (`launch`), and part 4 (what a client and the core promise each other, and `deckhand-sim stand-in`, the real engine as a program for every client's tests). 3c (who may use whom) is merged; 3d (the matrix and the proofs) follows 3a. With the merge 31 parity rows went to the lane whose domain has the command's handler. One stays though its handler is in another's folder: `atlas.overview` stands in `toolset` (W2-H) and is built by W3-D, whom the orchestrator lends that function; later lanes fill in their part of it.
3. **W2-B is merged** (`985c12273`): `deckhand-core`, the holder, runs on macOS and Linux, and U4 is answered: it works (plan §9). The orchestrator checked the last fixes itself: 12 tests that a stopped review left behind, 21 planted faults (20 caught; the 21st had a test that could never
   fail, and has a right one now), SIGTERM at 180 moments of an upgrade, 7 MB of a terminal's output through a refused and a real upgrade, no wake while idle. GitHub's first run then found a real mistake: what was left open for the holder at its start stayed open for its whole life, so whoever waited
   for the end of such a pipe waited for ever. It is closed now (v1 only keeps it from the children). Green on GitHub's macOS and Linux (run 51556891760), 660 tests. Still unexplained: one upgrade on macOS took 589 ms, 202 later ones at most 164 ms; a terminal's last output is at risk from about 600 ms.
4. **W2-D part 1 is merged** (2026-12-24; green on GitHub's macOS and Linux, run 51626769102): installing the core, its version folders, and starting holder and core on both systems, with the real holder, launchd, a scope, and a real systemd both on GitHub's machine and in a container. The core that serves is a stand-in until part 2. Both reviews are used up;
   the orchestrator checked the end itself: 11 planted faults, all caught, and from outside 400 random `install`/`use-previous`, 107 of them killed, folders exchanged while an install waits or copies, four at once: 0 faults, nothing of v1's changed. Settled: **the lock is the folder itself** (holder `<run>/v2`, core `<data>/v2`, install `<data>/v2/core` while it works), so there is no
   file that somebody could remove or replace; **one rename changes the whole choice of versions**: the link `<data>/v2/core/chosen` leads to a folder with `current`, `previous` and `turned-away`; `current` is the core that is started, always; whoever runs for long sees to it that there is one of it (exit code 3: *there is one already*). `v2` and `v2/core` have to be real folders, since a link there led an install into v1's.
   For later: the real hello has to settle that a core answers on `core.sock` and nobody else (part 2). **A machine that accepts links must get a core and a holder from nothing after a reboot**: the unit has no `[Install]` today and starts only the core, so W4-G and part 2 build and prove that, with *Use previous core* kept, and not for every ordinary install.
   A machine must refuse to pair with itself, by the identity exchanged (W4-G). Only an installed core removes old versions, and only when it has attached (part 2). **Part 2** (writer loop, `core.sock`, hello, tokens, the real `Io`, handover, `serve`, `web`, macOS shims) has its brief, in four pieces; all it builds on is merged.
5. **W1-G closes Wave 1.** Part 1 (the generator: help, tool lists, Pi's registrations, from the catalogue) is built and in its last review; part 2 (the texts written by hand) has its brief and starts when part 1 is merged: how to use a thing is told by `deckhand help <group>` when it is asked for, so the skill files stay short and always fit the running version. The last review of part 1 (`f42b85f44`) said *block*: eight points, one cause (what a wire type
   refuses has to be refused by the tool's schema too, or be on the list of named reasons). They are being fixed; there is no third review, the orchestrator checks the end with the reviewer's steps.
6. **Briefs are written for** W2-C part 1 (1a `deckhand-client`, 1b the plugin host; 1a starts when W2-A part 4's stand-in core runs) and W2-D part 2 (2a the real `Io`, 2b the links, side by side; then 2c one life after another, 2d `web` from a server's shell). They start as places for agents become free.

**An agent's token holds no rights** (W2-A 3a, decided 2026-12-24): the gate asks `policy::rights_of` each time, so a changed policy needs no push, and rights that another core worked out can't be used after a restart. W2-A part 4's hello asks the same function for `Welcome.commands` (the orchestrator joins them).
**Three things v1 did for a browser had no lane** and have a `behaviour:` row now: a terminal scrolls down when Deckhand types into it for somebody (W2-E, shown by W2-G), copying goes to the device the browser is on, and a followed link opens there after a question (W5-C). *W3-A, W3-D:* `file.copy_path` answers `Done` today; whoever isn't at this machine's window needs the path in the reply.
**`check-rust.sh test` builds the programs before the tests** (2026-12-24): the trunk's run 51630381436 was red on macOS and Linux because only `cargo build` writes down what a program was built from, and the installer's tests refuse a holder of which they don't know it. A lane's run had hidden it with an older cache. So a green run of a lane says nothing of an empty cache.

Design review of the commands, for the report: 349 commands before, 357 after. 26 proposals, all taken in whole or in part; parts of three were taken back by the reviewer after seeing v1 (setup, Atlas's model picker, *propose* for a rule, one path for Pi).
The rule behind most: leaving something out never makes a command do more. Three abilities had no command and have one now: being told once when another session finishes, approving the panel of another machine's plugin, a conversation's info in Atlas's
prompt. Nothing was found that isn't worth keeping. Each family has its line in the changes file. Of 1387 fields of v1's answers without an answer, 214 were added, 899 were there under another name, 274 aren't carried over (what nobody shows or reads).

## Lanes
| Lane | Branch | State |
|---|---|---|
| Plan facts at the tag | merged | done: 27 numbered cites left, all read; every v1 store has a line in §4.2 or §4.3 |
| W0-B parity list | merged | done, **frozen at `v0.32.0`**: 35,341 items, 9,815 rows and 1,120 groups, 10,806 open; the 129 closed ones are `legacy`, by review alone. No unplanned loss. Fix round done; of 150 inherited answers drawn again 4 were wrong, and everything of their kind was corrected. Each lane's parity reviewer still reads its own rows |
| W0-E parity runner | merged | done: 24 scenarios, all passed twice on v1 at the tag |
| W0-D fixtures | merged (`b37de8448`) | two review rounds, all findings fixed. `tests/import-v1`: 184 variants, 183 judged by v1 itself, 0 wrong on macOS and Linux. `tests/readonly-corpus`: 260 commands, 0 wrong on macOS |
| W0-F Chromium | merged to `main` (#713), and from there into this branch | done: Chromium 156.0.8078.149, with a weekly check for newer builds. The other browser scenes were moved to the new window on `main` since then (#731) and are in this branch, so W5-B needn't port them |
| W0-A workspace | merged | done: 15 crates with every module declared, boundary rules, `scripts/check-rust.sh` (the root workspace's checks), CI jobs `rust` and `rust-rules`. Nine review findings fixed. All of CI passed on its branch at `8348d245f`, the window on macOS, Linux and Windows included. So did all of CI on this branch at `15c5cc606`, with the review's fixes |
| W1-A protocol | merged (`45829fd45`, `69c711a72`, `259bded78`) | done: the protocol, the commands with their design review, authority, the views compared with v1's, the agent catalogue, `Activity`. No parity row of its own is open |
| W1-B trust, holder wire, OS | merged | done: both review rounds fixed, 14 more planted faults of the orchestrator's all caught, no parity row open. Its CI run was green but for 15 tests of the window's git code on Windows, which #714 broke and this branch corrects (*Found on the way*) |
| W1-C files and stores | merged (`6c31c5a5a`) | done, both reviews used. 14 findings of the first round, 12 and 13 of the second (one of them for the lane that owns Pi's integration, *Found on the way*), all fixed. The orchestrator checked the end itself: six attacks of its own from the reviewers' steps (four of them break the old code, none the new), 16 planted faults, all caught; no test was dropped, 21 are new. Green on GitHub's macOS 15 and Linux (run 51444927661). Six parity rows went to other lanes: `proposal_store_fit` (2) to W4-D, the frontmatter round trip and three `behaviour:` rows to W4-C |
| W1-D syntax | merged (`6b1279eac`), with the window's half | done, both reviews used, all findings fixed. One changed line of ours in Tree-sitter (`vendor/tree-sitter/rust/`), used by core and window; 315,922 texts read the same with and without it. **No guard before the parse:** each version of it refused ordinary files, and v1 has none. The orchestrator checked the end: 38 kinds of ordinary files, all read in time but one chain of 4,700 calls; 11,912 texts written to hurt in two builds, none ended the process, up to 14 s late; 8 planted faults, all caught, one only after a new test. Full CI run 51488194445: green but for one Windows test that `main` has corrected since (#726) |
| W1-E release signing | merged (`d637ddabe`) | both review rounds done; green on GitHub's Mac and Linux at `d73220467`; no parity row open. For W6-C: how to pack the archive is in plan §3.6 |
| W1-F JS sandbox | merged | done: approved in the second review; the time limit holds while a regular expression is compiled, 34 patterns of the orchestrator's own stop within 111 ms of 100. Full CI green, Windows included (which also proves the corrected git tests). Known: no test holds the two guards against using a dead engine |
| W2-A engine | parts 1 and 3c merged; `rust/w2-a-2`, `-3`, `-3b`, `-4` | part 1 (the engine) is done, both reviews used, checked at the end by the orchestrator. 2, 3a, 3b and 4 are being built |
| W2-D serve and lifecycle | part 1 merged | part 1 (install, versions, launch) is done, both reviews used, checked at the end by the orchestrator. Part 2 (`serve`) comes next |
| W2-G web client and Pi's protocol | `rust/w2-g` | piece 1a (the web client's link, its copy of the views, requests) is built and in its fix round; what is left of it waits for W2-A part 4. Pieces b (documents), c (screens), d (terminals) build on it |
| W2-B holder | merged (`985c12273`) | done: both parts, all reviews, 21 planted faults, all its parity rows closed |
| U2 core shape | `rust/spike-u2` (local) | answered; results are in the plan |
| U10 crashes mid-message | `rust/spike-u10` (local, `faacd1b2b`) | done: two full runs green with the stricter checker at `6b1a83585`; results are in the plan (§3.4, §9). W2-B has taken over its wire tests and faults on the holder's side. **Those on the core's side are still to do, in W2-A's simulator and W2-E:** see the note below. Keep the branch until then; its worktree is gone |
| U1 size | in W1-D | answered, plan §9 |

## Interfaces between lanes
- `tests/parity/v1-passes.json` (W0-E writes, W0-B's check reads): `{"scenarios": {"<name>": {"digest": "<sha256>",
  "v1_commit": "…", "core_sha256": "…", "at": "<UTC time>"}}}`. `python3 tests/parity/run.py --digest NAME` prints a
  scenario's current digest; a recorded pass with another digest is stale.
- A row's test is `parity:<name>#<step>`, or a v2 test with the v1 cases it re-uses and why the result can't be seen from outside. `tests/parity/v2-passes.json`
  (W2-C writes) has the form of `v1-passes.json`, with `v2_commit`.

## For the user
- To see on a screen, some day: that macOS doesn't ask again for a privacy grant that v1's core has, once v2's holder runs (it can't be checked without raising a prompt); and v2's holder on macOS 14 and 15.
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
- **What the authority table can't know, a lane has to hold:** the lines that begin with `holds` in `crates/deckhand-protocol/tests/v1/refuses.txt`, about 40, each with the lane and v1's source line. Every lane reads its own before it starts.
- For W2-A: `decide` panics if `Target` isn't what the command's row says it is about, so the core looks it up truthfully. It keeps `place`, `asked` and the rest of `Starting` for each agent. The user is asked themselves before what can't be undone (that list is among the `holds` lines).
- **Syncs:** `File::sync_all` on a Mac flushes the whole drive for every program (about 15 ms, and all others wait). One for each operation at most, counted in the tests; loops with
  syncs only on Linux or on a RAM disk.
- For W2-A: when the policy changes, the rights of running agents are worked out again from the top of the chain, by calling `AgentRights::child` once more. So the core keeps `asked` and `place` of every agent it starts.
- For the lane that owns Pi's integration: `integrations/pi/lib/agy-lock.ts` looks at a lock's name twice (`statSync`, then `readFileSync`). If the lock is let go in between and its inode is used again, a live lock is taken for an old empty one and removed, and one change to `accounts.json` can get lost. It has to look at the open file. v1 has the flaw too.
- For W3-A: syntax runs on a bounded number of background workers; a text that ran out of time stays plain and isn't read again until it changes. A text made to be as bad as possible (512 KiB, limit 500 ms) comes back up to about 14 s late and takes up to about 600 MB for that time (572 measured), so choose the number of workers by that, and let neither closing a file nor quitting wait for one. Ordinary files are read in time; they came first when the guard before the parse was decided (W1-D's last round).
- A test ends what it starts, also when it fails: a guard right after the spawn, and children that end by themselves. For every lane with real processes (W2-B, W2-E, W4-G, the simulator's real runs).
- From W2-B part 1, for W2-A's simulator: step the holder by `interest`, `next_deadline` and `turn`; `Bounds` makes its buffers small. It takes over from a second core, where the model of the handover trace refuses it (§3.4 counts). For W2-D and W2-E: an upgrade is refused as *busy* while a child starts, and after a last word the holder waits up to 5 s for the other end to close first.
- From W2-B part 2. For W2-D and W4-H: never write over a program's file in place, since macOS then forgets the signature of the one that runs and refuses the next upgrade: a new folder, or a rename. For W2-D: the launchd job is the holder itself;
  there is no `ready` exchange and no `__detach`, a socket that answers says enough. For W2-E: on macOS a terminal's last output is thrown away if nobody reads it for about 0.6 s while its program ends.
- From W2-B part 2, **for W2-D's launcher, in this order:** (1) each version in a new folder `<data>/v2/core/<version>/` with `Deckhand Core.app` or `deckhand-core-serve`; (2) the choice of versions, one link
  (`chosen`, see *Now* 4); (3) `<run>` is a folder that others can't write to, and the holder makes `<run>/v2` itself; (4) look for a live holder at `<run>/v2/holder-*.sock`, several times before it counts as dead; (5) if there is none, `deckhand-core hold --run DIR --data DIR` is
  the launchd job (`AbandonProcessGroup` true, `KeepAlive` false; no environment needed); (6) wait until the socket answers; (7) offer `deckhand-core-serve launch --run DIR --data DIR`, which starts the core by the system's means and ends; its output goes to `<run>/v2/core.log`.
  For W2-E: `Launch::env` is everything a child gets; a holder that adopted refuses `UPGRADE` and starts no core; one start that never settles makes every upgrade *busy*. For W5-E: the `real` tests have their own `main` with one thread, since the holder refuses to fork beside a second; `stand_in.rs` plays
  new holders that misbehave.
- From U10, **for W2-A's simulator (part 2) and W2-E**, the wire tests and faults on the core's side (`git show rust/spike-u10:spikes/u10/src/wire.rs`, the table in `REPORT.md` beside it): an old store put back, also after and during an upgrade and with a new holder; a crash after `CLOSE_INPUT` and after a failed `SPAWN`; a prompt that waits while its agent dies or sends too much, and one handed out
  in the middle of a read; a grandchild that writes a result in the dead agent's name; a forged id; an upgrade slower than the core waits, or with news unread; commits after `UPGRADE`; no mark after attaching. Each fault has to be seen caught there again.
- **For W2-D part 2 and W2-E:** `Launch::label` of every child holds the version folder of the core that started it (`<version>-<hash>`): the holder keeps it through upgrades and gives it back at every attach, and an old version is only removed if nobody names it (W2-D part 1). A child without one: nothing is removed. And a core counts as started when `<run>/v2/core.sock` answers.
- **From W2-D part 1's fixes, for later lanes** (`deckhand-os` has `places`, which the holder's `world/cores.rs` uses too, and `lock`):
  - *W2-D part 2:* `Cores::make`, then `lock::be_the_one(&places::data_v2(data))` (the lock is that folder), before anything slow; exit 3 if there is a core already, 2 for wrong arguments; listen on `core.sock` only once the core serves. It owns `behaviour:the-next-core-gets-its-secret-safely`, the hello that settles who answers (H5), and row 6846 (removing old versions).
  - *W2-E:* `Owner::HolderLock` is the descriptor of the folder `<run>/v2`; what is `frozen` in the schema is the same.
  - *W2-F:* run `install`, then `launch`; *Use previous core* is `use-previous --data DIR`; read the choice with `Cores::choice()`, never link by link; show errors and notes as they are. v1 says after a new login how many sessions start again; the launcher names only the processes, so part 2 or W2-F builds that sentence (its row is open in W2-D).
  - *W4-G:* `install` and `use-previous` print the program's path, notes go to stderr; its four new rows each name the outcome to keep.
  - *W4-H, W6-C:* **an install writes its files anew and never copies them with their attributes:** on macOS 27.2 a program of ours with the quarantine mark is killed, and the same bytes written anew run. GitHub's machine runs marked programs too, so it can't show this. *W5-A:* v2 has no lock files; v1's `core.lock` and `instance.lock` are as they were.
  - Known limit: with the data folder on a network disk a lock on a folder probably counts only within one machine, so two machines that share it may not be kept apart (not tried).
  - Not tested by anybody yet: a real logout and login, a released and signed `Deckhand Core.app`, a real power cut, starting with a full-size core, another systemd than 255.
- **For W2-D (hello and tokens):** macOS doesn't say who wrote a message, only who used the other end last. A process that shares its link with another speaks for it, too. So rights belong to a link and to who was let in there, and a token that is bound to a process is checked when the link says hello. Linux names the writer of each message.
- From W2-B's last reviews. **For W2-D:** a core that the holder starts gets the holder's environment, which under launchd is nearly empty: test a restart of the core from there. That a lock's descriptor leads to the right folder is checked by whoever takes it over (W5-A: v1's two lock files too).
  **For W2-D and W2-E:** v1's holder kept a key in its memory that signed the tokens' file and the terminals' screens for the next core. v2 has the holder's instance and the store's mark instead: a token is in the store with its process and its birth, and a screen should be there with the holder's instance and its offset. Test it with another holder's screen and with a changed one.
  **For W2-E:** an upgrade that is refused as *busy* can also mean that the core hadn't read what it was sent: read on and ask again. Input that a terminal's program doesn't read is refused (`InputFull`) and no longer thrown away after 2 s, so the user has to be told that a paste didn't go through.
- From the answer to W2-A's design, for every lane with a domain: a save, a job and a question to somebody else are waits, each with its `Step`; the text of an answer or a refusal goes through the same type as a view where it holds a path; a stored row's type only grows, with one example of each in the repository.
- For W3-C: say of a harness's flags whether they `weaken` it, for `Is::harness_setting` (v1's rules: the `*_bypass_warning` functions; flags that only loosen the questions or change the permission settings count too; in doubt, yes). For W5-B: v1 asked the user at the window about such flags, too; in v2 the core doesn't ask the user about their own command, so the window warns first.
- From W1-A's last fixes, for whoever fills a view or an answer: a path that a client sends back is a `FileArg` (a handle for browsers and other machines); every other path is left out for them, also inside a text. The head of `view.rs` says it. An agent that runs for a job is started with `Starting::for_job`.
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
- **From W1-A part 3 (`Activity`, the catalogue), for later lanes:**
  - *W2-A, W2-H, whoever tells an `Activity` something:* a hook's `began` and `Now.clock` come from one clock that stands still during sleep (`CLOCK_UPTIME_RAW` on macOS, `CLOCK_MONOTONIC` on Linux). `ChildRuns` is said in the step that gives the child its id, before its program starts. An `Odd` for one of the core's own reports is a bug of the core's. The rows that
    a report returns are queued in the same commit; a task can be told twice, first without how it ended.
  - *W2-H:* `open_wait` and `for_hook` return `Closing { closed, gives }`, and each `closed` has to be answered. `WatchRow::told_by` is called at each `tab.changed` of a tab without an agent. Fill in `Is::NewAgent { started, other_account }`.
  - *W2-H, W3-C:* `agent.start` from an agent that gives `flags` is refused; only the user and their scripts may.
  - *W4-A, W4-B:* the table at the head of `activity/mod.rs` says what still depends on the order in which hooks come: read it before you write an adapter. No hook may take longer than 20 s (`HOOK_MAX_MS`; v1's longest, `prompt-submit`, has just that). An adapter gives `waits_for` with a dialog.
  - *W1-G, W2-C:* `next_step` and `says` need the list of tools as it is registered for this agent.
- **`deckhand shot`, for W5-B (draws) and W4-A (the CLI), from W1-A part 3's review.** v1 hands every argument to the window's program with `exec`, so its output and exit code are the CLI's. Without a core it draws what is shipped, with `--panel NAME` one panel. Sizes from 320 to 4096 on each side, 960×640 by default and 1440×960 for a
  panel, file `deckhand-shot.png`; it prints the path, the size and what it saw (revision, workspace, sessions). Wrong arguments end with 2, a failed picture with 1. v1's `--attach` took the window's place, so the user's window was closed. v2's `--live` connects as the caller, reads the views by the caller's rights, and leaves the window alone:
  its test has a window open that still works after the shot.
- **For W4-J and W5-D:** v1's shipped skills `delegate` and `adversarial-review` teach reading the end of a worker's conversation and going on with the same finished worker. In v2 that is `agent status --tail` and `agent resume` with an agent and a prompt.
- **For W4-E and W5-B:** the core keeps an agent's questions that don't wait (`action_item.*`), counts their revisions and knows what became of the last 50. In v1 Pi's extension did.
- **From the engine's fixes, for later lanes:**
  - *W2-D part 2:* it drives `Core::turn` and `Core::next_deadline` through `Io` and `Outside`; `Outside::save(&Save) -> Saved` is there in place of `Io::save`; a commit that has to reach the drive can come without a change in it; no later view may pass an `Io::call`; `Event::Closed { by_them }` is true only if the other end closed or its program ended; `Io::happened` gives the lines for `commands.log`.
  - *W2-E:* tell `Process::stored`, the holder's mark, after each commit.
  - *W2-H:* the bell is sent whole, so it stays short (v1 kept 200); the empty fields of `NoticeRow` need places in the stored row, which may only grow.
  - *W3-A:* `docs::save` replaces only what the text began from. *W3-B:* `folders` loses its handles with their project; whoever moves a `mark` sends `tab.changed` in the same unit.
  - *W3-E, W4-F:* comments and a job's run in a tab answer `sessions::InTabs` when a tab closes; unsent comments are refused first (`unsent_comments`), unsaved text second.
  - *W4-G:* complete `tables::stays_here`; `address` and `said` go through `See::here`. *All:* a new limit names its test in the folder `engine/proofs/`, or the tests don't build. **A step that refuses after an earlier one did something says itself what is done, or undoes it:** the engine turns only its own reasons into `interrupted`. What your job made is there even if your step never hears of it: find it again by its id or its place. Whatever goes through `cx.begin` has to say whether it is still wanted (`Unasked`).
- **From the engine's reviews, for later lanes:** W2-H gives each caller its own list of commands in `Welcome` (the engine says all). W2-D writes and turns `commands.log` (v1: 10 MiB, two old files) from the lines the engine gives `Log`. W3-B takes a project's folder out of the engine's `folders` when the project goes. W4-F: a job's due time stays in its row while there is no room, never only in a worker's queue.
  W4-G completes the list of commands about another machine's things that are done here (selecting a project, copying a selection, a click on a link in its terminal, showing a session). W4-D: whether a grant answered the question is in `Cx`, for the undo group.
