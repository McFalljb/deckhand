# Testing Deckhand

Every test layer and scene, what it protects and when it must run. The scene list itself (tiers,
tags, typical times, the files each covers) is one data file, [`tests/scenes.txt`](../tests/scenes.txt),
which the runner reads. How test mode works: [DEVELOPING.md](DEVELOPING.md#test-mode-and-scenes).

## Contents

1. [What to run](#what-to-run)
2. [Test layers](#test-layers)
3. [Testing practices](#testing-practices)
4. [Transcripts](#transcripts)
5. [Scenes](#scenes)
6. [Running scenes in parallel](#running-scenes-in-parallel)
7. [Waits](#waits)
8. [Timing tests](#timing-tests)
9. [Flakes](#flakes)
10. [Open clean-ups](#open-clean-ups)

## What to run

No test run should take more than 3 minutes. Run the smallest set that covers the change. Run the
focused scenes locally; CI runs the smoke scenes on every pull request, the required set on every
push to `main` and the rest nightly, so don't run the whole suite locally to stand in for CI.

| When | Command | Time (dev Mac) |
|---|---|---|
| Iterating on a panel, theme, layout or shortcut (`window/defaults/`) | Save, and look at the reloaded window or `deckhand shot`. No rebuild or suite per edit. | interactive |
| Changing a panel's behavior, its runtime or the window's Rust | The focused checks in [The programmable UI](#the-programmable-ui). | varies |
| Changing anything else | `./build.sh test --changed`: only the jobs, crates and test files that what changed since `main` can affect ([below](#only-what-changed)) | seconds to a minute |
| Before integration | `./build.sh test`, and `./build.sh scenes --changed` if the batch touches the app or a scene. `window/` is an app input, so the scene runner may rebuild. | test: minutes, most of it the window's first Rust build; scenes ~0.5–2 min |
| Before integrating a change in `web/` (the browser client) | `cd web && npm run check`; `tests/web-smoke.py` after `./build.sh` if it touches the core's web side | seconds |
| A change in `tests/formal/`, `schema/smt/` or modeled core/holder rules | `cd tests/formal && npm ci && npm test` (lockfile-pinned Z3 SMT proofs + Quint simulation + ITF trace replay + negative-control mutants) | ~4–10 s |
| A scene failed | that scene by name: `./build.sh scenes NAME` (the log says the script line it stopped at) | its own time |
| A change to an `@all` file (the build, `vendor/`, the runner) or a large refactor | `./build.sh scenes --all` | ~3 min + the build |
| Release | `./build.sh test`, `./build.sh scenes --all`, then [Releases](DEVELOPING.md#releases) | ~4–5 min |
| By hand, never in CI | the [paid scenes](#paid-real-pi-never-from-the-runner) and the [by-hand checks](#by-hand-no-scene) | |

<a id="only-what-changed"></a>
**`./build.sh test --changed [BASE]`** runs the test jobs that the files changed since BASE (default:
`main`'s merge base; committed or not) can affect; `tests/changed.py [BASE]` prints them. `HEAD` as BASE is
only what is not committed. Within them it runs less, too:

- the window's crates that have a changed file, or name one in their sources, and those that use such a
  crate (`python3 tests/window.py --changed [BASE]`; `--list` only says which);
- of the core, all tests, unless nothing but `*_test.odin` files changed: then theirs.

What it cannot tell apart (`build.sh`, `vendor/`, `window/Cargo.lock`) runs everything. The guards always run.

**The window's tests:** `python3 tests/window.py [CRATE ...] [--only TEXT]`. It runs what `cargo test` would,
several programs side by side, and names cargo the crates so that its dependencies are not compiled again
(`cargo test -p CRATE` alone gives them other features).

**What `./build.sh scenes --changed` selects** (`--list` prints it with a reason per scene): the scenes whose areas
hold a changed file, plus the smoke set. A change to an `@core` file (the main loop, commands,
state, the terminal and its stream, the socket, persistence — area-specific files like
`login_env.odin`, `harness.odin`, and `pi_integration.odin` map directly
to their own scenes) adds the required scenes and every scene whose non-generic area identifier its
changed lines (comments stripped, whole/underscore-bounded identifier tokens, and the enclosing
`case` and proc) mention: an edit in `commands.odin`'s `case Worktree_Remove:` runs `worktrees`. A
core change over 300 lines, or any `@all` file, runs everything. `tests/scenes_test.py` checks the
selection.

**`./build.sh scenes`** builds first when needed (`./build.sh`, `./build.sh fake-app`; each only
when an input is newer than its output or the input list changed: `build/<output>.inputs`;
`--build` forces it), exports `DECKHAND_FRESH_CHECKED=1` so scenes skip repeating the `vendor/`
freshness walk per script, and runs `tests/scenes.py` with the same arguments. Selections: scene
names, `--area src/native` (scenes covering a path), `--required`, `--changed`, `--all`, `--list`.
`--no-build` skips the build (and does not set `DECKHAND_FRESH_CHECKED=1`), so each scene still
refuses a stale `build/deckhand` (`tests/scripts/fresh-build.sh`), as do standalone
`tests/scripts/<scene>.sh` invocations.

Scenes run the app as it ships, the window and a separate core (`deckhand-core-serve`).

**CI.** `ci.yml` runs path-aware lanes on pull requests (pure `web/`, `integrations/pi/`, and non-embedded docs changes skip unrelated macOS/Linux builds) and the full set on pushes to `main` and manual runs. A push to v2's trunk (`feat/rust-core`) runs what changed since the last push there whose run was green:
- `paths`: classifies changed files (`native`, `core`, `window`, `crates`, `web`, `pi`, `cef`, `formal`) on pull requests (`.github/scripts/ci-lanes.sh`, diffing `HEAD^1` on the synthetic merge commit so moving `main` cannot break path filtering) for all other jobs. Every one of them waits for it (about 15 s), so that no runner starts only to find that it isn't needed. Without `native` the app isn't built and no scene runs; without `core` the jobs of v1's core are left out (`unit`, `unit checks`, `linux`, `linux (core unit tests)`): a pull request that changes only `window/` cannot break the core, the CLI or their tests. What only v2 has (`crates/`, `schema/v2/`, `schema/smt/`, `tests/import-v1/`, `tests/parity/` and so on) starts neither; a crate that the window is built with starts the window's tests. `paths` also records which scenes `tests/scenes.py --changed` would select for the pull request (job summary and the `scene-selection` artifact, kept 90 days; nothing gates on it), so a later change to what pull requests run can first be checked against the failures `main` and the nightly run actually saw;
- `holder-rev`: the holder's code changed only with a `HOLDER_REV` bump;
- `core-boundary`: the core and holder link no window code, plus the scoped-kills guard;
- `window-defaults`: the window's shipped panels (`bun test`, `tsc`), `scripts/check-ui-kit.mjs`, `scripts/check-native-kit.mjs` (the same for the native screens), and the text checks over the window's sources: every action, menu item, key and command documented (`check-docs-coverage.py`), none lost (`check-ui-parity.py`), the core's terminal colours the themes' (`theme-sync.py --check`), environment reads;
- `window`: the tests of `window/`'s crates on macOS, in two jobs, without CEF (`scenes build` compiles the browser). `tests/window.py --part 1/2` (the window itself and `deckhand-shell`) and `2/2` (every other crate) run what `cargo test` would, but each test program as soon as it is linked, two side by side: most of them draw one test at a time, or wait. It ends with each program's seconds, by which the parts are kept equally long. A pull request that touches nothing the second part uses (only the window, its panels or `deckhand-shell`) leaves that part out; `main` runs both. Ubuntu and Windows, where Deckhand ships no window, build and test them nightly and in manual runs only;
- `rust-rules` also holds the window to v1's (`scripts/check-window-rows.py`, 2 s, builds nothing): an action, menu item, key, notice, setting, control, panel or file of v1's window that is gone or reworded is red, with its row. If that is meant, the row says so: closed by a test of its own, or `changed by plan`. It shows that something is there, not that it works. The window's and the panels' results (`tests/window.py --junit`) are kept like the other JUnit files, and `check-window-rows.py close --ran FILE…` closes the rows they prove;
- `web`: the browser client's `npm run check` in `web/` (typecheck, unit tests, build; Node 22.18). It builds `deckhand-sim` first, the core that those tests talk to, so a change in a crate which that is built from starts this job too. Pi's new link to the core (`integrations/pi/lib/core`) has the page's own files, copied by `scripts/share-link.mjs`: its types and its tests with that core (`test/core/engine.test.ts`) run here, all others in `pi`;
- `pi`: `scripts/test-js.sh` on Ubuntu for every native PR and `main` push (browser fake-DOM + bundled `integrations/pi` tests), or `scripts/test-js.sh pi` for `integrations/pi/`-only pull requests;
- `formal`: lockfile-pinned Z3 SMT proofs and Quint protocol specs (`cd tests/formal && npm ci && npm test` on Ubuntu, Node 22.18) when `tests/formal/**`, `schema/smt/**` or modeled core/holder subsystems change;
- `unit (src/core 1/1)`, `unit checks`: what `./build.sh test` runs beside the window's jobs, split over macOS jobs. `unit` compiles the core's test binary itself (`./build.sh test build src/core`: with the mod host and the signed hooks holder; cached vendor archives and `web/dist`) and runs its tests (`tests/unit.py --no-build --package src/core --shard I/N`, `UNIT_JOBS=5`: the tests mostly wait; the timing tests alone and last on shard 1). There is no hand-off of binaries between jobs, so the unit tests never wait for a runner behind the scene jobs. Shards are balanced by `tests/unit-weights.json` (below); another shard is one more matrix row. The job uploads its chunks' seconds (`unit-times-*`). `unit checks` runs `./build.sh test checks` with `DECKHAND_CI_MAC_UNIT=1`: every other test job (bindings, wires and holder, targets, the link check, the CLI and `src/js_sandbox`, guards, the runner tests), without the checks already covered by `core-boundary`, `window-defaults`, `linux`, `pi` and `scenes`. A local `./build.sh test` runs everything, the window included;
- `linux (core unit tests)`: the core's unit test binary (`-internal-module-per-file`), with the mod host its tests run, built on Ubuntu, then the parallelized `src/core` unit tests;
- `linux`: the core, session holder, CLI and mod-host built on Ubuntu (`-o:none`, all at once with the test binaries), the no-test-hooks core check, the wire, trust, `src/js_sandbox` and holder tests, then `tests/linux-core-smoke.py` (also `--default-dirs`), `tests/linux-holder-smoke.py`
  (also `--systemd`) ([the Linux core](DEVELOPING.md#building-the-linux-core));
- `rust (…)`: `crates/` on Ubuntu: format, Clippy, every test (built once, run on several machines) and what the programs load (`scripts/check-rust.sh`); on macOS the tests of what is made for the system. A test is called SLOW after 5 s (`.config/nextest.toml`). On Ubuntu then `tests/linux-systemd-check.sh`: v2's core is installed, and with `--real`, which needs `CI=true` and sudo, the runner's own systemd starts it, restarts it after a crash, stops it, and starts it again while the last one still ends;
- `rust (long)`: the tests of `crates/` that take minutes each, in a run of their own that nothing waits for (`gh workflow run ci.yml -f long=true`). By hand: `scripts/check-rust.sh long`. A test that is too long for every day has a short part that isn't, and the whole says `#[ignore = "the same for long: …"]`. (Nobody runs one that says `measures: …` or `needs: …`: those are listed in `scripts/check-rust-lessons.py`, which refuses every other reason.);
- `ci-ok`: needs every other job but the long tests' and runs always; fails if any of them failed or was cancelled. A job skipped by the paths filter counts as passing. A job skipped because a job it needs failed also shows as skipped, but `ci-ok` still fails, because that failed job is in its `needs` too. The one check to require in branch protection. It also says where the time went, in the run's summary and in its log: five lines (the run, compiling, tests, the five slowest tests, what is over a limit), then each job (`.github/scripts/job-times.py`);
- `scenes` (PRs): builds the app (without CEF unless browser/packaging files changed) and runs the `--pr-smoke` scenes on it in the same job (`fail-fast-test`, `menu`, `no-window`, `panes`, `restore`), and `tests/scripts/browser.sh browser` when it has CEF;
- `scenes build`, `scenes (required, …)` (`main` and manual runs): `scenes build` builds the app once with `./build.sh debug` (with CEF; `check-minos.sh` checks the bundle) and the fake app. It passes them, signed and tagged with their commit, to two jobs, `--required --shard I/2`. Each job checks the commit and the signature (`.github/scripts/unpack-scenes-build.sh`) before running scenes, and uploads its scenes' seconds (`scene-times-*`).

`scripts/check-ci.py` (in `rust-rules`) keeps it so: every build cache has `restore-keys` or a reason why none help, a job of a pull request ends after 12 minutes at most, `ci-ok` waits for every job but the long, nightly and kept ones, and machines that share the tests of one build run what one of them packed (`cargo nextest archive`).

Jobs check out without submodules: `vendor/ghostty` is only for `scripts/build-ghostty.sh`. GitHub queues whatever is past the account's 5 macOS runners (shared by every workflow run at once). On a runner where the vendor archive cache cannot prove a hermetic compile (`scripts/cache-archive.sh`), the setup action creates the empty `/usr/local/include` that `xcrun`'s default `CPATH` names, so zstd, SQLite, QuickJS-NG and Tree-sitter are restored rather than compiled.

`release-linux.yml` builds the Linux release tarball (`-o:speed`, reusing the cached `web/dist` bundle on pull requests while tag and manual releases build `web/dist` fresh from source) and installs it once
(`tests/linux-release-check.sh`) on `v*` tags, manual runs, and pull requests touching Linux-shipped paths (excluding `*_test.odin`).

`scenes-full.yml` (nightly and on demand, **Actions › Scenes (full) › Run workflow**): required +
full in four shards with `./build.sh` (`-o:speed`), where a scene that fails again on its retry fails the run, full tier included
(one that passes on the retry is reported FLAKY); and the strict time budgets as a report.
Neither runs paid scenes, manual tools, or scenes tagged `noci`. A scene moves to the required
tier once it has passed in the nightly run a few times.

## Test layers

All of these run in `./build.sh test`.

| Layer | What it protects | Time |
|---|---|---|
| `tests/abi_sizes.c` + `tests/ghostty_test.odin` | the hand-written libghostty-vt bindings: sizes, offsets, enum values, one pass through the calls | <1 s + compile |
| `tests/cef_popup_slots_test.c`, `tests/cef_polish_pure_test.c` | the CEF shim's popup slot matcher and the tab polish helpers | <1 s |
| `tests/browser_act_js_test.mjs`, `tests/browser_read_js_test.mjs` (node) | the page scripts on a fake DOM: the sensitive-field rule, frames, shadow slots | <1 s |
| `integrations/pi` tests (`node --test`) | the bundled pi integration, without running pi | ~1 s |
| `src/holderwire`, `src/corewire`, `src/trust` | the holder wire and the window/core wire (golden vectors, fuzz, transports); who may talk to whom | seconds |
| `src/js_sandbox` | the QuickJS-NG sandbox of `deckhand do` and mods' workers: no files, network, `eval` or `import`; memory and time limits | seconds |
| `window/` (`tests/window.py`; [the programmable UI](#the-programmable-ui)) | the window: the framed wire against the core's golden vectors, trust, launching and reconnecting to a core, terminals, the editor, app and browser tabs, the menus, the protected layer, the panels' runtime and its trust rules | minutes, with a first build |
| `window/defaults` (`bun test`, `bun run typecheck`) | the shipped panels' models, the store, the types | seconds |
| `src/holder` | the holder in process with a fake core, and the upgrade with real processes (`build/deckhand-core-hooks`: re-execs under load, refusals, the keeper adopting) | seconds |
| `scripts/check-core-boundary.sh` and its test | the core and holder link no window code | <1 s |
| `odin check … -target:linux_amd64`, `odin check … -define:DECKHAND_TEST_HOOKS=false` | the Linux core and holder type-check; the release builds (Mac app and core, Linux core) compile without test hooks | ~1 s each |
| `tests/scripts/install-test.sh` | `scripts/install.sh`'s checks before any download (fake `uname`, `sysctl`, `pgrep`; no network) | ~1 s |
| `src/core/*_test.odin` (`tests/unit.py`) | the command layer: every command, callers, confirmations, persistence (`persist_golden_test`: saved workspaces from released versions read back, `tests/persist/`), the socket, the state and view streams, what a browser's device may do (`viewport_web_test`), idle exit, Claude and pi launches, jobs, documents; other machines (`machines*_test`, `machine_install_test`, `machine_page_test`, `machine_route_test`, `machine_mirror_test`); the command transcripts (`tests/cmd/`: [Transcripts](#transcripts)); what needs you (`needing_you_test`); `handoff_test`; Codex tabs (`codex_test`), Continue on another machine (`pi_handoff_test`), the Settings registry (`settings_registry_test`, `settings_user_here_test`), the Linux unit (`systemd_unit_test`) | ~40 s on 8 processes |
| `tests/scenes_test.py`, `tests/memory_bench_test.py`, `tests/unit_test.py`, `tests/window_test.py`, `tests/changed_test.py`, `tests/build_cache_test.py`, `scripts/check-env-reads.py` and its test | the `--changed` selections; that whatever a program is made of builds it again (`scripts/odin_build.py`, `scripts/window_cargo.py`); the memory retrieval benchmark & `--metrics-report` telemetry summary; `tests/unit.py`'s per-process timeout and process-group kill; that `tests/window.py` runs every crate's tests and fails when one does; every environment read of the core, the CLI and the window names a known variable (a literal or a same-file constant; an alias of `process.env` or NSProcessInfo's environment by anything but a literal key refused) | <10 s |
| `tests/scenes.py --check-map` | `tests/scenes.txt`'s map: every source file is in a scene's areas, `@all`, `@core` or `@unit` (unit tests only), every area glob matches a file, and every `tests/scripts/*.sh` is a scene's (or a listed helper); `./build.sh test`'s guards, so CI's `unit checks` too: a new file goes in the map in its own change | <1 s |
| `scripts/check-scoped-kills.py` and its test | a test or scene stops only the processes it started: every `pkill` names its own runtime or work dir, a test-only program or a parent pid it holds, and no `killall` (a bare pattern would also stop the Deckhand you are using, its core and machine connections) | <1 s |
| `tools/deckhand-cli` tests | the `deckhand` CLI: arguments, hooks, the MCP server | <1 s |
| the fake app (`crates/deckhand-fake-app`) | `tests/window.py` builds the stand-in for an engine that the app-tab tests start, and their output says which one it was. (The scenes still start `tests/fake-app`: `./build.sh fake-app`) | ~5 s |

Web access has two more layers outside `./build.sh test`. The core's side (`src/core/web*_test.odin`:
pairing, the HTTP parser, the browser's views) runs in `tests/unit.py`
with the rest.

| Layer | What it protects | Run |
|---|---|---|
| `web/tests/*.test.ts` (`npm run check` in `web/`) | the browser client: the wire, pairing and its key, the state store, the app's helpers; then a typecheck and the bundle | CI's `web` job; by hand after a change in `web/` |
| `tests/web-smoke.py [build/deckhand-core-serve]` | the listener end to end, in test mode on `127.0.0.1`: the page and its headers, whoami, `web pair`, `/api/pair` (wrong origin, wrong code, the right one), the WebSocket upgrade and hello, a command, a refused `User_Here` command, `web list`, `web revoke`, unpair | by hand after `./build.sh`, before a release that touches web access; not in CI |

Formal verification (`tests/formal/`, lockfile-pinned `z3-solver` + `@informalsystems/quint`, run with `cd tests/formal && npm ci && npm test`, CI's `formal` job, plus bidirectional Odin ITF trace replay in `unit` and `linux` via `src/holder/formal_itf_replay_test.odin` and `src/core/formal_itf_replay_test.odin`) covers unbounded arithmetic, bitvector packing, authority/gate algebra, and concurrency/recovery protocols with direct Odin source-binding and paired negative-control mutants:

| Proof / Spec | What it proves | What it does not prove |
|---|---|---|
| `tests/formal/smt/authority_and_merge_gate.mjs` + `smt/odin_bind.mjs` | Odin-bound Z3 proofs for local and paired web authority, mod pause and safety dials, and fail-closed scope matching, with witnesses and guard mutants | JSON parsing and disk I/O |
| `tests/formal/smt/authority.mjs` + `schema/smt/authority.json` | The Rust core's authority table, for every command, setting and target: the trust root is the plan's list and only the user's, no place of the user gets more than the window here, what confines an agent holds whatever is set, a job never waits for a yes, and who has fewer rights gets no more. Its model answers 3000 examples as `authority::decide` does. The same proofs fail with one row of the table wrong at a time | What the core looks up about a target |
| `tests/formal/smt/tool_calls.mjs` + `schema/smt/tool_calls.json` | No proof, but a JSON Schema validator like the ones in harnesses: each tool's schema lets through every call that its texts show, also under each other name that Deckhand takes for an argument, and not one without what it needs | How each harness reads a schema |
| `tests/formal/smt/capabilities.mjs`, `smt/scope.mjs` + `schema/smt/caps.json` | An agent that another one starts, or that acts on another machine, has at most what that one has, and reaches no farther. Nor does whoever it starts there. Held to every value of each limit and to examples of `AgentRights::child`, `visiting` and `Reach::carried_to` | That the core asks these functions. Its own test `policy::matrix::formal` sees that |
| `tests/formal/smt/safety_dial.mjs` + `schema/smt/safety_dial.json` | Of two presets the stricter one sets nothing looser. One that is chosen for a role sets nothing of another role, of scripts or of the level | What the import makes of v1's settings. Its own tests see that |
| `tests/formal/smt/bit_packing_and_facts.mjs` + `smt/odin_bind.mjs` | Z3 bitvector proofs for `id_pack`/`id_machine`/`id_local` round trips, disjoint local and remote IDs, and the TypeScript safe ceiling, with mask and shift mutants | Persistence |
| `tests/formal/quint/holder_handover.qnt` + `traces/holder_handover.itf.json` + `src/holder/formal_itf_replay_test.odin` | `trust.peer_allowed` accept-time rejection before HELLO, single active core ownership per terminal, single-use successor secret exclusivity (`inv_only_secret_holder_takes_over`: even a legitimate trusted core cannot steal another core's reserved slot), and crash/handover terminal identity preservation without double-claim — verified by Quint simulation, JS ITF oracle, injected mutants, and step-by-step replay against real compiled `src/holder/` in CI | Real cross-user Unix socket peer credentials, `fork`/`setsid`/`execv`, or PTY I/O rendering (covered by `src/holder` tests and `keep-sessions`/`handover` scenes) |
| `tests/formal/quint/window_core_reconnect.qnt` + `traces/window_core_reconnect.itf.json` + `src/core/formal_itf_replay_test.odin` | Monotonic window serials and request correlation prevent stale replies across reconnects; UI previews disarm on disconnect or version change | Socket framing, UI click wiring, reconnect timing |
| `tests/formal/quint/recoverable_undo.qnt` + `traces/recoverable_undo.itf.json` + `src/core/formal_itf_replay_test.odin` | Serial `Available -> Restoring -> restore_disk_bytes -> Held -> Released` progression (including the non-atomic crash window after disk restore and before durable `Held` receipt), no double-undo, untouched later groups after first late failure, crash-restart resume without re-installing `Held` groups, and real `Applied -> Spent` approval-pin non-revival after restoring original bytes — verified by Quint simulation, JS ITF oracle, injected mutants, and step-by-step replay against real compiled `src/core/ledger.odin` and `src/core/pending_proposals.odin` in CI | POSIX symlink TOCTOU checks on real filesystems (covered by `ledger_test.odin`) |

**How `./build.sh test` runs.** It is one sliding pool of jobs (`TEST_JOBS`, default 6 on 8+
cores), each logging to `build/test/NAME.log`. The unit tests start first, as one job: the mod host
and the test binary build at once (with `-internal-module-per-file`, ~10–20 s), then
`tests/unit.py` runs while the checks (JavaScript, guards, the runner tests, targets, wires, …)
finish beside it. The timing group waits for those (`--timing-after build/test/.checks-done`) so it
still runs alone. The last line prints each job's seconds (`build.sh: jobs (N s in all): unit …`).
`./build.sh test I/N` runs share I of N of the unit tests (any `1 <= I <= N`); shard 1 also runs
every other job.

The unit tests share the global `State`, so each process runs one thread. `tests/unit.py` runs one
process per source file, at most two thirds of the CPUs (max 8; `UNIT_JOBS=1` for one at a time), each with
its own short `TMPDIR`. The slowest single tests get a process of their own (`ALONE`), as does
every test of a `PER_TEST` file (the transcripts: one that panics hides no other), and the
slowest files are dealt over several processes (`SPLIT`; each of their tests must pass when run
alone), since the slowest process bounds the run. Shards (`--shard I/N`, with `--package PKG` one
package's) are balanced by `tests/unit-weights.json`: each process's seconds measured on CI's macOS
unit jobs (largest first onto the lightest shard; a process never measured counts by its number of
tests). Every shard computes the same split from the checked-in file. When tests got much faster or
slower, refresh it from a run's artifacts: `gh run download RUN -p 'unit-times-*'`, then
`python3 tests/unit.py --merge-weights tests/unit-weights.json unit-times-*/unit-times.json` (on a
Mac: it drops processes that no longer exist). It fails when a test fails, and when the number of tests that ran differs
from the number of `@(test)` procs, so a test can't silently drop out. Logs: `build/unit/`. Every
test process makes and removes its own temp folder (`src/core/tmpdir_test.odin`). Odin's test
runner polls for its test thread with 1 µs sleeps on the main thread, about a core of system time
per process; in the core's test binary `src/core/test_runner_poll_test.odin` makes those polls
1 ms (the tests themselves sleep as written). The summary's `unit: CPU` line shows the test
processes' user and system seconds: system time well above user time means a busy poll is back.
Each process (including the timing-tests phase) has a wall-clock limit of **600 s** (10 minutes;
override with `UNIT_TIMEOUT` or `--timeout SECONDS`). On expiry the runner captures a 2 s stack
sample on macOS (`build/unit/<chunk>.sample.txt`, when `sample` is available), terminates the
child's process group (`SIGTERM`, then `SIGKILL` after 2 s), logs
`unit: TIMEOUT: <chunk> after <N> s` with the log tail, the chunk's `-tests:` list, and a rerun
command, then continues with the remaining files and exits non-zero. Because Odin's test runner
normally prints only a header before its final summary, a hung process's log may not name which
test stalled; narrow it down by rerunning individual tests from the printed list with `--only NAME`.
If the runner itself receives `SIGINT`, `SIGTERM`, or `SIGHUP` (or exits on an error), it sends
`SIGTERM` then `SIGKILL` to every live child process group before exiting `128+signo`; `SIGKILL` of
the runner itself cannot be caught, so child test groups may outlive a hard-killed runner.
`--only NAME,…` runs named tests, `--file STEM,…` a file's; `--no-build` skips the test build.

Atlas's deterministic 20-session offline replay regression suite (`src/core/atlas_replay_eval_test.odin`) runs in `tests/unit.py` over isolated synthetic pi, Claude Code, and Codex (`.jsonl`/`.jsonl.zst`) fixtures with no network or real agent processes.
It guards noise filtering, worktree canonicalization, prose-to-guardrail escalation, Codex skill usage, review inventory/dedup, holdout attribution, z-tested quarantine undo, native importer safety, and skill command grounding.

Atlas's real-engine memory retrieval, scent, long-horizon, and isolation evaluation suite (`src/core/memory_eval_test.odin`) also runs in `tests/unit.py`, asserting CL-Bench-style `tool_fts` schema-migration `recall@5 == 1.0` without prose BM25 dilution, deep-offset & Porter-stemmed `scent@5 == 1.0`, >365d/>600-turn/oversized/`.jsonl.zst`/`stale_ref`/fail-closed checks, and unified `q3 = true` / privilege isolation + bounded `memory_query` cache teardown.
For local-only search telemetry inspection, `python3 tests/memory_bench.py --metrics-report` summarizes 7d/30d zero-hit rate, search-to-open ratio, and latency percentiles from `<data_dir>/memory-metrics.jsonl` (and its `.1` sibling) without committing or printing private query strings.

### The programmable UI

The window and its panels ([DEVELOPING.md](DEVELOPING.md#the-programmable-ui)) are tested at each of
their layers. `./build.sh test` runs all of them but the web client's; each runs alone as below.

**Live edits.** A development build reads the checkout's `window/defaults/`; a packaged one its own
`Contents/Resources/window/defaults`. Verify the changed view itself, not just that it reloaded. If
the old view stays up, look for `<name>.error` beside the file, or run `deckhand check`, fix what it
says and save again. Don't restart to hide a failed reload.

**What to keep automated.** Protect the file watcher, rejection of a bad file without losing the last
good one, recovery on the next valid save, the emergency reset, the trust rules (what a mod's script
cannot reach) and the protected layer. Test the outcome of a control (including who can use it), not
a list of labels, colors or parent nodes. Layout matters when it affects access: clipping,
scrolling, keyboard focus, readable contrast and reachable actions are behavior.

| Part | Command | What it protects |
|---|---|---|
| the panels' runtime | `python3 tests/window.py deckhand-shell` | files read, watched and rejected, layouts, keys, each provider's limits, what a mod's script may call, the generated types |
| the design system | `python3 tests/window.py deckhand-kit` | themes and their contrast, controls, dialogs and what Escape does, the palette, the actions |
| the window | `python3 tests/window.py deckhand` | the menus, the protected layer, what an action sends, reconnecting, the scene driver |
| one native view | `python3 tests/window.py deckhand-terminal` (or `-editor`, `-browser`, `-surfaces`, `-app-tab`) | that view |
| the shipped panels | `cd window/defaults && bun test && bun run typecheck`, and `node scripts/check-ui-kit.mjs` | their models and types; built from the design system |
| their look | `build/deckhand shot --panel NAME --mode dark out.png` (and `light`) | for a person to look at |
| the core's side | `python3 tests/unit.py --package src/core --file ui_view_test,view_stream_test,viewport_web_test` | the views and their redaction, the stream's deltas, what a browser may read and do |
| the web client | `cd web && npm run check` | the store against the view stream, the client's helpers, the types |

A test in `window/` takes every folder it writes to from `tempfile`. `deckhand_core_client::paths` stops a test
that asks it for this user's own home or data folder (the crate's `test-support` feature, in the
`[dev-dependencies]` of the crates that use it): a running Deckhand has its files there, and without the test
hooks the data folder is the account's, whatever `HOME` says.

## Testing practices

### Deckhand Verification Decision Matrix & Practices

Start with the requirement, reported bug or independent invariant **before** reading the
implementation. Extend an existing check first. Show it fails before the fix or against a
plausible fault. Choose the cheapest layer that can establish the contract; these are ways to
write checks, not six new CI jobs or dependencies.

| Layer | When to use it | What to check in Deckhand |
|---|---|---|
| 1. Parse into strict types | Wire messages, commands, saved files | Reject malformed input at the edge. Use Odin enums and tagged unions, strict TypeScript discriminated unions and exhaustive switches. |
| 2. Invariants and reachability | State shared across paths | Assert what must **always** hold after writes; prove the run **sometimes** reached each hard path. |
| 3. Exhaustive search or SMT | Small lifecycles, authority rules, arithmetic | Enumerate transitions or caller × command cells in real code. Reserve a solver for domains too large to sweep. |
| 4. Property, differential and metamorphic checks | Codecs, persistence, ranking, UI | Round-trip a value, compare two implementations or change one input and check the promised relation. |
| 5. CI-bound formal specification | Concurrent handoff, crash and retry | Replay allowed event sequences against the implementation or check real traces against one protocol rule. |
| 6. Seeded deterministic simulation and thin end-to-end smoke | Long sequences, faults, OS and process wiring | Control the clock, random seed and fault schedule. Keep a short replay in PR CI and a small real-boundary smoke check; deeper runs supplement them. |

**The Odin core (`src/core/`) and the window (`window/`).** For a core command use a
[transcript](#transcripts): send wire JSON and check the reply, stream or file written. For the
window, click or type and check what is drawn or sent. Pin exact wording only if promised. Read internals only for setup or a
named property the surface cannot show, such as buffer ownership. A refactor preserving behaviour
must not break the test.

- Extend the command scripts (`tests/cmd/`), areas in
  `src/core/transcript_test.odin`, authority and codec matrices (`tests/authority/`,
  `tests/command-codec/`) or wire vectors before adding a runner. Check that a refusal reached
  the intended gate, not just the parser, and left the protected state unchanged.
- Pair O(1) assertions at writes with a `*_check()` beside the owning state. Run it automatically
  in tests and simulations. `session_check` (`src/core/panes.odin`) checks that the focused pane
  shows the active tab. Restore calls it too. At command boundaries, use `workspace_panes_check`
  to check each session and tab id uniqueness across sessions. The transcripts' `check panes`
  asks the same.
- Before mocking `ledger.odin`, `harness_overlay.odin`, `panes.odin` or
  `window_link.odin` in `src/core/`, run a depth- or breadth-first search (DFS/BFS) in compiled
  Odin. Start each sequence fresh with `tk_state` (`src/core/testkit_test.odin`). Enumerate all
  operations on 2–3 objects to depth 2–4, including invalid moves. After each step run the
  invariant and compare observable results with a tiny independent model. For example, track just
  tab ownership and focus through split, focus and close. In properties, fuzzers and simulations,
  fail if a required `sometimes` counter stays zero: a second pane created, a refusal, a recovery.
- Keep the oldest released bytes in `tests/persist/fixtures/`. Use the real loader, save and reload;
  compare the promised persistent fields, not transient `State`. A second pass must preserve them.
  For `memory_index.odin` search, a stricter filter can only remove matches **before** truncation.
  Compare toggle-off with the baseline and count allocations or draws rather
  than pinning every frame.

**TypeScript and Node (`web/`, `integrations/pi/`).** Parse incoming messages before narrowing by
kind. Exercise the public store (`web/src/state.ts`), Deck and Atlas actions (`web/src/app/`) or
extension lifecycle (`integrations/pi/test/deckhand.test.ts`) through events and emitted messages.
For two tabs or sessions, use a zero-dependency DFS in Node over the same small scope. For larger
spaces, use `fast-check` stateful properties: generate commands with `fc.commands`, run them with
`fc.modelRun` against a fresh plain-JS model and the real API, and compare after each step. Aim for
30–50 runs in PR CI. Prefer a thin smoke check at a real boundary (such as the manual
`tests/web-smoke.py`) to mock-heavy DOM or React Testing Library snapshots. Never start a real agent.

**Python (`tests/`, `scripts/`).** Check schemas and codecs strictly, including malformed types,
missing required fields and round-trips. Keep private evaluation data out of tests.

Use Python `z3-solver` only for unbounded integers or impractically large bit-packing, bounds or
budget domains. Match the implementation's widths, signedness and overflow rules. Ask for a
counterexample: only `unsat` proves the claim. Pin the exact version, set a per-query timeout
of `<= 5 s` and fail CI on `unknown` or timeout. Simplify a slow query or use native enumeration.
Keep transcendental floats and OS calls out of SMT; compare results or relations instead.

**Protocols, not volatile UI.** If native exploration cannot cover the interleavings, model one
aspect of a holder handoff or window reconnect in Quint (~100–250 lines). Use only observable
calls, replies and durable outcomes. Replay deterministic ITF traces against the real code in CI
or validate recorded traces in CI with a time limit. No unbound specs or global locks to snapshot
multithreaded internals. For a long run, extend a seeded check such as `stream_determinism`;
use a focused scene to check real wiring, not sleeps to force ordering.

**Shrink failures and keep the protection.** Report the seed, minimal steps, expected and actual
results and how to rerun alone. Shrink failing sequences before pinning the regression alongside
the invariant. Delete true duplicates. Before removing unique coverage, run both checks on the
broken revision or inject the same realistic fault. Show equivalent detection at the same blocking
tier on the same platforms, then delete the subsumed examples in the same commit. Never weaken
bounds or quarantine failures. Report footprint (including fixtures and goldens), coupling to
internals, elapsed time on comparable runs and faults caught as trends, not quotas.

## Transcripts

A transcript test is a script and the text it is expected to produce. A behaviour change shows as
a diff of that text. They run in `tests/unit.py` with the other unit tests, in process, with
no processes, sockets or sleeps.

- **Command transcripts:** `tests/cmd/NAME.cmd`, run by `cmdlog` (`src/core/transcript_test.odin`)
  in the core's test binary. A script names fixtures, picks a caller (`as panel:101`) and sends
  commands as the wire's JSON (`> {...}`) through `parse_command` and `run_command`. Under each
  line the harness writes each reply, the state stream's fields that changed (`~ path = value`),
  what went out through a stub (`! bridge ...`) and the files written under the fixture home
  (`@ ...`; a symlink as where it points, `@ FILE -> TARGET`, never followed). After every line a replica applies the stream's delta and must write the changed
  sections back unchanged; at the end of the script it must write every section back unchanged.
  `never TEXT` (a secret: never written, never in a reply, a file or what the command log keeps)
  and `check NAME` (a relation, such as two counts that must agree) fail the test themselves.
  Some lines pick what is written, never what runs:
  - `reply GLOB..`: a reply's data as `= path = value` lines, the fields the globs pick (`-GLOB`:
    not those); `reply` alone: the whole reply on one line again;
  - `files GLOB..`: the `@` lines for those files only (`files -data/ledger.json`);
  - `mask NAME REGEX`: what is random (a backup's name) written as `<NAME>`; a `never` text a
    mask would hide fails the script.

  In a `>` line `$last(PATH)` is a field of the last reply, as JSON (a hash to compare and swap,
  an id to undo; `created_id` too), written under the line (`$last(PATH) = value`); after a reply
  with no data there is none, and using one fails the script. `$last(token)` is the confirmation
  token the last reply that parked one gave (whatever replies came since: a used one can be sent
  again); none parked, or the last parked only for the user (no token), fails the line. A
  confirmation token is random, so every one (a reply's, State's, the fake window's, `$last`'s)
  is written `<token#N>`, N the order the script saw it; a `never` still sees it. Every line
  written, a stub's or the fake window's too, is masked so. An id from the shared counter is
  never written as a number: `keep NAME TEXT` holds one for later lines as `$keep(NAME)`,
  `$sent(STUB)` is what a stub was last sent (a request id, an attachment id), and
  `$pane(TAB)` / `$split(TAB)` are the pane holding a tab and the split above it. `as control:TAB`
  is a control caller bound to a tab (Atlas's control token), for the guards on a caller's own
  tab or session. `$HOME` in any line is the fixture home. The script language is at the top of
  `transcript_test.odin`.
**What a line writes.**
- **Clocks.** An integer that reads as a time within 400 days of the script's start, in
  nanoseconds (`time.Time` on the wire, stamps such as `shown_at` and `status_since`),
  milliseconds or seconds since the epoch, is written relative to that start, so a golden does not
  hold the day it ran. The start is one moment per script (`Tr.now`, taken by `tr_begin`), which
  fixtures' ages count back from too:
  - a fixture's age reads exactly as written (`<now-9m>`), however long the script took to reach
    the line that writes it;
  - what the product stamped while the script ran (up to 10 minutes after its start) reads
    `<now>`;
  - any other reads to the second (`<now+2h>`, `<now-90s>`);
  - milliseconds and seconds say so: `<now:ms>`, `<now-1h:s>`.

  Nothing is hidden: a clock that moves from one time to another writes a line, and one that moves
  but reads the same (two moments both `<now>`) is followed by `(changed)`. A product stamp made
  relative to the product's own now (an hour ahead of a command) reads to the second from the
  script's start, so it holds while the script reaches that line in under half a second. A number
  in the window that is not a clock (a hash, an id a script chose) is written as it is after
  `raw PATH`: PATH as the `~` or `@` line writes it (`raw tabs:10[0].hash`,
  `raw workspace.json layout.seed`), `*` for any text (`raw jobs.jobs[*].seed`). A `raw` that
  matches no field written fails the script.
- **Zero values.** A field a script line brings in is written with its value, zero ones too, so
  `""` and `null`, an empty list and none, and `answer_selected[0] = 0` all show. What fixtures
  set up is not written (the stream is read quietly before the next line that is not a fixture).
- **List elements.** A list's element that is new is one line holding every field it has, zero
  ones and lists inside it too (`~ notifications.notices.items[6] = {at = …, id = 40, kind =
  "error", read = false, …}`, fields sorted); one that went is one line (`~ …items[6] gone`). A
  field that changed in an element that was there is its own line, as any field. The same holds
  for a reply's `=` lines and a JSON file's `@` lines (`cmd_harness_clocks_and_diff`).
- **`set`.** `set PATH VALUE` (or a named poke such as `set restore`) changes State directly.
  When State changed, it then calls `after_change` (`commands.odin`), the same proc `run_command`
  calls after a command that changed State: the tidy project list, a tab's `status_since`, the
  jobs' owners, the version. A `set` that changed nothing (the value it already had, or one
  refused) derives nothing. So the stream under a `set` shows only what the product could send,
  and what the poke caused is written under the `set` line, not under the next command.
- **Verbs take only what they declare.** Each fixture, poke, view and check names the `k=` keys it
  takes and how many words (`Tr_Verb`); the window's own verbs take no `k=`. Any other key, a key
  given twice or a word too many fails the line, which does not run. So do a quote left open and
  anything after the JSON object on a `>` line.
- **Golden text, not failures.** `parse: ERROR` (the parser refused a command), `restore: ...`,
  `(not drawn)` (the element is not in the layout) and `(no menu)` are what happened, part of the
  golden: a change to them is a diff, like any other line.
- **Failures.** A `FAILED:` line fails the test whatever the golden says, also while
  `DECKHAND_GOLDEN_UPDATE=1` writes it: a mistake in the script (an indented line, an unknown verb,
  caller, fixture, key or modifier, a `k=` or a word a verb does not take, a quote left open,
  something after a `>` line's JSON, a number, bool or age that does not parse, a missing argument
  such as `tabs=`, a `$rep` whose text holds a `)`, a `raw` that matches nothing), a `never` or a
  `check`, the replica refusing a delta or writing a section back differently, an audit's problem.
  The lines after it still run. `cmd_harness_reports` proves each kind
  fails; `cmd_harness_clocks_and_diff` and `cmd_harness_files_masks_and_state` prove the clocks,
  diffs and `set`.

**The authority matrix** (`tests/authority/matrix.golden`, `authority_matrix` in
`src/core/authority_matrix_test.odin`): every command by every kind of caller (the user here, a
hub's, a browser's, control, a script, Deckhand, nobody, a pi tab's bridge for its own tab and
another's, a Claude tab's, Atlas's, an app's, a page's, a mod with every capability and with each
one alone, a plain caller whose window's link is a hub's), and the fields the gate reads (another
mod's namespace, a memory or atlas query's scope, which a section of its own runs by the callers the
scope reads, with two projects unlinked and linked).
Each cell goes through `run_command` with `authority_probing` on (test builds only): its gate
(`job_caller_refusal`, `caller_may`) answers and nothing after it runs. A refused cell must leave
State as it was; any answer but the gate's fails the test. What no golden update may loosen is
checked in the test itself, while one is written too: nobody's caller and an app's program send
nothing, another machine never sends this Mac's user's commands, no agent, script, tab, page or mod
sends the user's or Deckhand's own, no mod (whatever its caps) sends a command above its ceiling or
one denied to mods, the tab host sends `TAB_HOST_COMMANDS` and nothing else,
every `machine_*` command and `copy_control_token` are this Mac's user's, and no hub or browser
sends a pi tab's reports (`pi.session`, `pi.status`). A test of who may send a command
reads its cell here instead of asserting it; refusals made inside a command (its own tab, its
session, a job run's) stay in that command's tests. `DECKHAND_GOLDEN_UPDATE=1` writes the golden.

**When to write which.**
- A transcript for anything a user or a caller can do: commands, who may send them, what the
  stream and the files show, what is drawn and what a click or key does.
- A table (`tests/markdown/`, `tests/vt-corpus/`) for a pure function's input and output.
- A hand-written test only for what a transcript cannot reach or state:
  - races and locks, real processes, the holder, crash safety;
  - code the wire cannot reach (the parser refuses first: `action_items_over_the_limit`);
  Keep it short, beside the module's script.

**Adding a script.** Write `tests/cmd/NAME.cmd` and add its one-line test
beside the others at the end of the harness's file, or of its area's file (below): `cmd_NAME`
(`cmdlog(t, "NAME")`). `cmd_scripts_have_tests` fails on a script that has no test. Each script is its own test, so
`python3 -I tests/unit.py --only cmd_NAME` runs one,
and `tests/unit.py` runs each in its own process (`PER_TEST`, however many scripts there are), so
one that panics does not hide the others.
Then make its golden, as below. Keep scripts independent: each starts from a new State (`tk_state`)
and leaves nothing behind.

**Fixtures** are one table (`TR_FIXTURES` in `transcript_test.odin`) that both kinds share. It is
built on the test kit (`tk_*`): State in memory, and a temp folder only for `fixture home`.
- `project`; `session` with tabs in a given state (`tabs=301:waiting:9m,302:pi.working`: see
  `tr_tab`); `history`; `machine` (another machine and a mirrored session);
- `home`, `file` (`n=N`: N of them, PATH's `%02d` 0..N-1), `dir`, `link` (a symlink), `rm` (under
  the home only; a link itself, never what it points at), `workspace` (the workspace saved in the home), `notes` (a notes folder, data dir
  and user's home under the home, the ledger's files there, no index built behind the script);
  the mods area's `mods` (after `notes`: the mods' host on its data dir, none spawned);
- `clear sessions|machines`.

To add one, add a row to the table (its name, the `k=` keys it takes, how many words, its proc),
a comment line with its arguments, and a proc beside
`tr_session` when hand-written tests need it too. Pokes (`set PATH VALUE` sets any State field by
path), views (`show`) and checks (`check`) are tables too; the window adds its own (`UI_SHOWS`,
`UI_SETS`).

**Areas.** A module's own fixtures, pokes, views, stubs and `!` lines live in its area's file,
`src/core/transcript_AREA_test.odin`, not in `transcript_test.odin`. An area is a `Tr_Area`: its tables, looked up after the core's, and
`begin` and `stop` procs that set up and undo its stubs (run at the end of `tr_begin` and, in
reverse, at the start of `tr_stop`). It is registered with one line in `TR_AREAS`, and its file
has its own `cmd_harness_AREA` test proving its verbs refuse what they cannot read.
- A script that does not use an area must run as if it were not there. So `begin` only notes the
  hooks it may change and `stop` puts them back as they were; a stub or clock goes in with the
  fixture that asks for it (`fixture window`, `fixture bell_clock`).
- A fixture, `set`, `show` or `check` name is defined once across the core's tables, every
  area's: a line runs the first one found, so a second would be hidden. `tr_begin` fails every script while one is defined twice
  (`tr_verbs_twice`).

**Updating and reviewing a golden.** A run writes its text to `build/cmd/NAME.out`. A failure prints the first differing lines. When the change is meant, run the test
with `DECKHAND_GOLDEN_UPDATE=1` (for example
`DECKHAND_GOLDEN_UPDATE=1 python3 -I tests/unit.py --only cmd_NAME`), which writes the golden.
Then read its `git diff` as you would code. A pull request lists every golden it changes, and why.
A `FAILED` line fails the test even after an update.

## Scenes

Tiers: **required** = every push to `main` (a pull request runs the `pr-smoke` scenes); **full** = `--all` and nightly; **manual** = run by name
only; **paid** = real pi, never from the runner. Tag **smoke** = also in every `--changed` run.
Typical times and tags are in `tests/scenes.txt`; each script's header says what it checks.

### Required

| Scene | Protects |
|---|---|
| `menus` | every right-click menu row's effect or refusal |
| `menu` (smoke) | the menu bar: items, key equivalents, enable and check rules, the shortcuts sheet |
| `jobs` | Atlas's jobs: every run outcome, limits, redaction, the run environment (no socket or tokens), no Keychain code |
| `setup` | the first-run sheet: vault detection, folders made, `PI_KIT_NOTES_DIR`, the Claude accounts step |
| `markdown` | the Markdown tab: preview and source, find, live reload, links (external never opened), the built-in guide |
| `settings` | Settings as files: the allowlist, credential files never shown, a dummy secret never drawn or logged |
| `mods-page` | the Mods page with three mods in a temp data dir: Deckhand's own prompt for the one that asks to run commands (rejected, then approved from **Review & enable…**), the Bridge's count and mark, status words, the details, a mod turned off, **Open** opening a browser tab labelled **Opened by mod**, Settings' Mods leading to the page. Their unit tests: `mod_open_test` (open and icon accepted iff a reference predicate says so, ~6000 values; the approval hash unchanged without them), `mod_open_reads_the_approved_version`, `mod_open_url_tab_keeps_its_label` |
| `projects` | the Projects tree: repos, `_scratch` groups, nesting, hidden temp and missing folders, restore |
| `restore` (smoke) | workspace save and restore through quit, lazy session start, a 20-session launch |
| `term-links` (smoke) | terminal links: ⌘-hover and click, OSC 8, wrapped URLs, `javascript:` refused |
| `panes`, `panes-capture`, `panes-drag`, `panes-restore` | split panes: splits, focus, dividers, pointer capture, dragging tabs, restore |
| `no-window` | the core with no window: commands a window hosts answer `no_window`, the rest still answer |
| `fail-fast-test` | a failed script line fails its scene, with and without fail-fast |
| `fetch-cef-test` | `scripts/fetch-cef.sh`: a bad archive deleted, concurrent fetches |

### Full (nightly, `--all`)

| Scene | Protects |
|---|---|
| `two-process` | a separate core: the window launches it, attaches, closes; the core and a shell run on; a second window shows the same terminal |
| `quit-notice` | the first close over a separate core: the window says that the sessions run on, and stays until that is answered; Keep Working keeps it with nothing written, Close Window writes the marker and closes; then it is not said again; ⌘Q while it asks closes; the Dock's Quit asks too, and brings Deckhand forward for it; Stop All Sessions and Quit… quits with nothing written |
| `other-login` | a core and a holder from another login (#202, `DECKHAND_TEST_ASID`): a window in a new login stops that core and launches its own, which replaces the holder; the session restores with a new process, and both toasts show |
| `window-attach` | the window killed during a pi turn (the turn runs on); the core killed (the window relaunches one, which adopts from the holder) |
| `holder-stall` | the core stopped (SIGSTOP) past the holder's 30 s pong timeout, as a sleep or a long stall would (#108): once continued it attaches to the same holder again; its pi tab still runs, same process, input and output through it, nothing started twice |
| `services-basic` | a service (a stand-in HTTP server, `tests/scripts/svc-server.py`) seeded in a test-mode core's data dir starts with the core under the session holder through `svc-run` (exec'd, its own group, a kept PTY slave fd and the inherited run lock; a second `svc-run` for it says "already running" and exits), answers, logs its start line; a control caller is refused its log ("available on your Mac") and no log text is in `get_state` or `service_list`; Stop keeps it stopped, Start and Restart start it, SIGKILL restarts it after a backoff (counted); Quit and Stop All leaves nothing (`tests/scripts/services-scene.py`, as every services-* scene; each checks core.log has no `BUG: services_check`) |
| `services-page` | the Services page in a window with its background core: the Bridge's Services, the empty page, **New service…** with a stand-in server's `service.toml` pasted and saved, **Start**, running (the Bridge's count), **Logs** following the log (the start line, then the exit line after **Stop**), the Stop All confirmation naming the service, **Delete** asked first. Its unit test: `ui_view_services_by_caller` |
| `services-handover` | the core quits with Keep sessions running on, then crashes: each next core claims the same process; nothing starts twice |
| `services-stopall` | the background core's Quit and Stop All (one service ignores SIGTERM: SIGKILL after 10 s, all within 12 s) |
| `services-orphan` | the holder is killed: a plain server ends with it, one that ignores SIGHUP is an orphan the core kills (identity-checked) before both start again under a new holder |
| `services-holder-away` | the holder stopped (SIGSTOP) across a core restart: the service is away and never started twice, also past the 30 s pong timeout; Start is refused; once the holder answers the next core claims the same process |
| `services-group` | Stop ends a service's whole process group; a program that exits at once leaving its port to a child (it daemonized) fails, and the child is killed |
| `handover` | a core handed over to another: same holder and session pids, terminals exact from the snapshot, a job run finished, no secret in any log; the supervisor relaunches a killed core |
| `keep-sessions` | the holder through a quit, a kill -9 of the app and of the holder; Stop All; *Restart session holder* in place |
| `hidden-window` | the core loop while the window is hidden: output, the bell and exits still land; a quit while hidden |
| `reload-separate` | pi hot reload with a separate core: the window's watcher feeds the core |
| `sign-dr` | the DR checks with real signatures (fails without the signing identity) |
| `browser-a` … `browser-g` | browser tabs (rendering, input, focus, popups, comment mode, agents reading and acting, navigation, restore, split panes); every socket loopback only |
| `browser-rlz` | Chromium never touches Google Chrome's files during a 100 s idle |
| `browser-netpolicy` (`noci`) | which hosts Chromium's own services try: Safe Browsing only |
| `app-tab`, `app-calls`, `app-open` | app tabs: frames, input, resize, crash, restart; `app_call` under load; an agent opens only its project's declared app |
| `comments` | pending comments from a page and the fake app reaching the agent |
| `claude`, `claude-accounts`, `claude-feeds`, `claude-runtime`, `claude-sessions`, `claude-wait` | Claude Code tabs with a fake claude running the plugin's hooks and CLI ([CLAUDE-TABS.md](CLAUDE-TABS.md)) |
| `usage-codex`, `usage-section` | the USAGE section: a fake Codex app-server per home (`fake-codex.py app-server`; each home's `auth.json` a FIFO that no reader may hold): reads one at a time, the twin of an account merged, API key and signed out, the hover, a narrow column, Refresh usage, folded, a restart (saved reads, no read while folded); rows from a saved workspace (faded, a reset passed), no read while folded, hidden or on the Files tab, only the accounts due. Their unit tests: `usage_test` (Codex's app-server answers, the rows, staleness, merging, the salt, saving, when reads may run), `core_loop_timer_sends_window_facts` |
| `codex` | Codex tabs with a fake codex that checks Deckhand's command line (`--no-daemon`, the hooks' TOML and trust hashes) and runs its hooks at the first prompt; signed out, too old ([CODEX.md](CODEX.md)) |
| `agent`, `run-home`, `agent-show`, `agent-status`, `panels`, `bell` | Atlas's drawer, show a file, OSC 7501 status, right-column panels, the bell |
| `pi-chat-start` (smoke) | every start of a chat's pi is full pi with the bundled integration and `DECKHAND_*` |
| `reload`, `dead-tab` | pi hot reload; a pi tab that exited |
| `changes`, `files`, `files-nested`, `worktrees`, `editor`, `sidebar` | the Changes tab, the Files tab, worktrees, the editor, the left column |
| `polish`, `polish-beep`, `buttons` | palette, title bar, text input; no AppKit beep; every button |
| `login-path`, `fish-shell`, `pi-login-lookup`, `harness-setup` | the GUI launch environment, non-POSIX shells, finding pi, the coding agents checklist |
| `update`, `release-checks` | self-update from local fixtures; `release.sh`'s and `update-sign`'s refusals |
| `remote-link`, `remote-sidebar`, `remote-terms`, `remote-page`, `remote-install`, `remote-atlas`, `remote-codex`, `remote-folder` | other machines, with a second core on this Mac reached through `--via` (no ssh or sshd: `DECKHAND_HUB_WITHOUT_SSHD=1`): the link, online and offline; its sessions in the sidebar; its terminals relayed; a machine's web page in a local tab; install and one-click update; Atlas and jobs across machines; a Codex tab started there (a stand-in codex: its argv, socket and token are that core's); a folder added on a fresh machine (no pi, no Claude Code) and a terminal opened there. Real `ssh` is not covered |

### Manual (tools, not tests: run by name)

They take screenshots or print numbers for a person to read. They never run in CI and don't count
as coverage.

| Scene | What it is for |
|---|---|
| `looks`, `font`, `shots`, `text-shots`, `readme-shot` | screenshots (`readme-shot` makes the README's clip and `docs/images/deckhand.png` from demo data: check them by eye; it needs Screen Recording for the app that runs it) |
| `persist-cpu`, `panels-cpu`, `text-flood`, `run-frame-pause`, `term-bench` | CPU, frame and terminal-stream numbers to read |
| `update-from-release` | the current release's updater installs a new zip (`release.sh` runs it) |

### By hand (no scene)

Checked by a person before a release that touches them:

- **The minimised window:** minimise during a pi turn, restore: the output is there, and a toast
  raised meanwhile shows after.
- **Dock › Quit** and `osascript -e 'quit app "Deckhand"'`: as ⌘Q; `pgrep -fl deckhand-core-serve`
  still shows the core.
- **Logout** and restart: everything saves and exits; the next launch restores.
- **Force Quit** (⌥⌘⎋) of the window and of Deckhand Core; macOS 14 and 15.
- **Web access on real devices:** a phone (Safari and Chrome), a desktop browser, over Tailscale,
  and a Linux core serving the page: pairing, the key bar and raw keys, pi, Claude Code and Codex
  keys in the browser's terminal (Shift+Enter, Esc, Ctrl), Take back both ways, Revoke. None of
  these has been checked on real hardware yet.

### Paid (real pi, never from the runner)

| Scene | Protects |
|---|---|
| `bridge-e2e` | real pi with the bundled integration publishes panels (a tool for now: its shells-panel check needs pi-kit) |
| `home-e2e` | Atlas as a real pi with the desk tools |
| `text-pi` | text rendering of a real pi screen (shots) |
| `looks-real` (`LOOKS_PI=real looks.sh`) | real pi re-themes on a look switch |

## Running scenes in parallel

Each scene has its own work folder (`build/<scene>/`), fake HOME, data dir and runtime dir, so most
run side by side. What they share, and how the runner keeps them apart (tags in `tests/scenes.txt`):

- **`test-data`**: scenes with no `DECKHAND_DATA_DIR` share `build/test-data`: one at a time.
- **`test-trash`**: test mode's Trash, `build/test-trash`: one at a time.
- **`cef`**: each Chromium scene holds 0.6–1.1 GB: at most `--cef-jobs` at a time (3 on a Mac with
  10+ CPUs, else 1).
- **`idle`**: `browser-rlz` and `browser-netpolicy` sit idle on purpose; they take no `-j` slot (at
  most two at a time), but still a Chromium slot.
- **`alone`**: benchmarks run with nothing beside them.
- **The clipboard**: a scene's window has one of its own, whatever copies: AppKit itself gives it that
  in place of the user's (`leave_the_clipboard`, `window/src/os.rs`).

Concurrency: `-j 8` on a Mac with 10+ CPUs, 4 with 8+, 2 otherwise (`SCENE_JOBS`, `SCENE_CEF_JOBS`).
A memory budget (`--mem-gb`, `SCENE_MEM_GB`, default 3.5 GB of total RSS) holds a scene back while
it would pass the budget. All scenes are in the runner's process group, so a timeout on the runner
reaches them.

The runner retries a failed scene once and reports one that then passes as **FLAKY** (first log
kept as `build/scenes/<scene>.1.log`); it doesn't fail the run unless `--strict`. Logs:
`build/scenes/<scene>.log`, summary `build/scenes/summary.txt`, last times
`build/scene-times.json` (longest first).

**Failing fast.** A scene stops at its first failed check, wait or missing element: the app logs
`ASSERT FAILED (stopped at line N of SCRIPT…)` (or `TIMEOUT` for a wait) and exits 1
(`DECKHAND_SCRIPT_FAIL_FAST=1`, set by the runner and `fresh-build.sh`; `--no-fail-fast` runs every
line, to see all of a new script's failures at once). The runner kills a scene after 3× its typical
time (`SCENE_TIMEOUT_X`; CI uses 5), at least 120 s (`--timeout` for all), and doesn't retry it. `--max-minutes`
(`SCENE_MAX_MINUTES`) is the whole run's budget: past it no scene starts (**NOT RUN**, a failure),
so the summary always prints. Each script line goes to `build/scenes/<scene>.step` as it starts, so
a killed scene's row says where it was.

## Waits

A scene script waits in three ways (commands: `window/src/autotest.rs`):

- **Until something happens:** `waitfor TEXT`, `waitstate MS PATH VALUE`, `waitresult MS PATH
  VALUE` (runs the read-only `command` before it again until it matches), and `eventually [MS]`
  (the checks right after it are retried every frame, up to 10 s). They cost what the app takes.
- **Element lines wait for the layout:** `clickid`, `rclickid`, `hover`, `clickmenu`… wait for a
  frame drawn after the last input, and up to 5 s for an element not laid out yet.
- **`wait MS`**, a fixed sleep, only where time itself is tested: something must *stay* as it was,
  a script's first line, CPU and frame windows, idle periods, and the input guards that refuse a
  click too soon (`BAR_GUARD` 300 ms, `BARS_GUARD` 500 ms, `TIP_DELAY` 500 ms).

A scene's window never has the user's keyboard, so nothing in it hears that it has the focus: no field
tells the core `focus.id`, and a page and an app take no keys. **`window key`** has it as if the window had
the keyboard, until `window back`.

To turn fixed waits into `eventually` in a new script: run its scene with `DECKHAND_WAIT_AUDIT=1`,
then `tests/wait_audit.py --apply build/<scene>/*.log` and review the diff. It converts a wait only
when every check after it failed before the wait and passed after it in every run seen; it never
converts a script's first wait, a wait before an action, or one before a negative check.

## Timing tests

Time budgets report; they rarely gate. They are there to catch an accidentally quadratic change,
not a few percent: under load single runs are 2–3× slower, CPU time too.

Every budget goes through `perf_expect` (`src/core/cpu_clock_test.odin`). It prints
`PERF label: took X (budget Y)`; over the budget it prints `PERF OVER BUDGET …`, which
`tests/unit.py` lists as a warning. The test fails only past **10×** the budget, or **3×**
(`PERF_GATE_USER`) for what a user waits on. `tests/unit.py --perf-strict`
(`DECKHAND_PERF_STRICT=1`) fails at the budget itself, for a quiet machine. The nightly `perf` job
and `release.sh --run-tests` run `--timing-only --perf-strict` as a report.

| Test | Measures | Budget |
|---|---|---|
| `memory_snapshot_warm_perf_5000_entries_and_virtualization` | CPU time, best of 5 | 10 ms (100/5000 warm `memory_list`) |
| `tool_calls_perf_and_row_size_10000` | CPU time | 4.5 s (10k calls across 500 subagents + 50 shadows) |
| `reload_burst` | CPU time, best of 5 | 25 ms (20k events; 40 on CI), 5 ms (the report) |
| `buffer_large_file` | CPU time | 200 ms index, 500 ms edits |

The window's budgets go through `window/crates/tests/time_budget.rs`: the same rule, output and
`DECKHAND_PERF_STRICT=1`, on the processor time of the test's own thread. They are the terminal's frames,
the headings and SVGs of the editor, and what a mod may cost before it is stopped.

Waits on fake processes are deadlines, not budgets: generous (20 s; in the window's tests a minute), and
no slower when they pass. What a wait must not reach is longer still (`sleep 300`), so that a wait that
ends by itself is no pass.

### The frame never waits on the disk

The core's tick must not wait for a slow `open(2)` (#635): every client's views come from it. In test-hook
builds `src/core/frame_io.odin` checks it: `frame_io_scope` marks the path of a
view (`ui_window_view`, `ui_cp_now`, the view stream), and every filesystem call the control plane's gathers
can reach passes its path through `fio` (`fio_c` for a C string). Inside a scope the call is
counted by its site and part (`frame_io_take`), and a dev build logs each new site once. Inside a
gather's `fsnap_scope` (below) such a call is a failure: a unit test logs an error, a scene fails at
its end (`frame_io_failures`). Nothing is allowed. The projection and permission checks around the
gather run live and are only reported.
A filesystem call added on that path goes through `fio` too, and through a helper that answers
from the snapshot (`path_stat`, `path_lstat`, `fs_real`, `path_read`, `fsnap_list`).

`frame_io_stall_set(prefix, wait)` makes every `fio` on a folder wait, on any thread, until
`frame_io_stall_release` (a test's stand-in for a scanner holding `open`).
`frame_io_baseline_project_switch` uses it without the snapshot: a switch to a stalled project
holds the frame for every read. `FRAME_IO_REPORT=1` prints what the frame read for a switch, Atlas
and the Tools page.

The gathers read the control plane's file snapshot (`src/core/fsnap.odin`): a thread keeps the
files they asked for fresh, and inside `fsnap_scope` (the core's views) the
file helpers answer from it. A gather is read again when the snapshot moves (a file changed, or
a command's poke was answered), never on a timer. It is off in unit tests (the gather reads the
disk) but in `src/core/fsnap_test.odin`, which turns it on: the twin for every part (the
snapshot's answer equals the disk's), a frame that reads nothing for a switch, Atlas and the Tools
page with every path slow, a miss that keeps the last result until the next pass, a command's
poke, no credential bytes and no latching cache. `FRAME_IO_REPORT=1` prints the frame's calls.

## Flakes

The causes seen so far, and the rule each one taught:

- **Wall-clock limits under load.** Measure CPU time, run timing tests alone, gate only at 10×.
- **Fixed waits on a fake process** (a fake app's start, a fake shell, a commit landing). Wait for
  the condition with a generous deadline, or for the last line the fake prints, not the first.
- **State left by the previous test** (late git results landing on the next test's editor). Wait
  for in-flight work in setup, and keep ids increasing across tests.
- **Shared system state** (the system pasteboard, a `$TMPDIR` sweep). Keep it per scene.
- **The developer's umask.** With 077 every fixture file is 0600, and Deckhand takes a private
  file in pi's agent folder for a sign-in (not listed, watched or opened): `settings` and `reload`
  saw none of theirs. The runner and `fresh-build.sh` set 022.
- **Order that depends on the clock** (commits in the same second). Give fixtures fixed dates.
- **Rows found by position.** Use `clickid`/`rclickid NAME @PATH`, so a new row above can't move it.
- **A fake's writes in the wrong order** (argv before env). Write what the test reads last.
- **A fake's "ready" said by the wrong process** (a parent's `echo $!` before its child's `trap`).
  Have the process the test depends on say it, once it is set up.
- **A file watcher's backlog.** A scene that makes 10,000 files just before the app starts queues
  their FSEvents ahead of everything after; under load they took over 10 s to drain, and the Files
  tab of a separate core's window waited behind them for Deckhand's own New file, rename and
  delete (`files`, `menus`). Deckhand's own changes now reach the window at once
  (`window.request` `path_changed`); a script waits for a condition, never a fixed time.
- **A file written while another test thread forks** (the holder tests): a child that never
  execs keeps the write fd, and on Linux an execve of that file fails with ETXTBSY. Write
  executables under `fork_lock`.

A failure seen once and not reproduced (`browser-slots`' stray UDP socket, `browser-rlz`'s access
times) is left to the runner's **FLAKY** report. Still open under heavy load: `menus` (near line
40) and `files` (`files-1.txt:100`), tracked in [#146](https://github.com/McFalljb/deckhand/issues/146).

## Open clean-ups

1. The screenshot tools `shots`, `font` and `looks` overlap; one before/after tool would do.
2. `bridge-e2e`: fix or rewrite. Its shells-panel check needs pi-kit's shell extension, which is
   not bundled.
3. `tests/markdown/` (the CommonMark and GFM examples) has no reader since the window's Odin Markdown
   parser went: run it against `window/crates/deckhand-editor`, or drop it.
4. Stale pi-kit wording in scene comments (`fake-bridge.sh`, `fake-claude.py`, `fake-atlas.py`,
   `pi-chat-start.sh`, `bridge-e2e`).
