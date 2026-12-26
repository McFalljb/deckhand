# Deckhand v2: Clean-Slate Rust Core, Holder, CLI & Plugin Host

> **Status:** in work since 2026-12-23 ([state](rust-core-state.md), [changes](rust-core-changes.md)). Drafted 2026-12-21; replaces the staged R1/R2/R3 port plan. Every fact about v1 was checked again on 2026-12-23 against release tag `v0.32.0` (`f01ccf0c2`); the counts and line numbers here are that tag's. **What v2 has to do is what v1 does at `v0.32.3`** (`ba332e3e3`), where the parity list stands ([§5.1](#51-how-parity-is-enforced)). Revised the same day for the findings of two adversarial reviews. Nothing was built or run for it except one SQLite build probe ([§2.2](#22-crate-choices)). Revised 2026-12-22 for the tooling-friction audit and the agent interface design: the agent surface ([§3.14](#314-agent-surface)), its lanes, and D11–D14; and for project apps ([§3.15](#315-project-apps), D18). Revised once more that day after two final reviews, mainly the switch from v1 ([§4](#4-user-data-preservation-import--cut-over)), agent identity and waiting, and the order of the lanes ([§7](#7-ordered-waves--disjoint-lanes)). **All decisions D1–D20 are resolved** ([§8](#8-decisions)), and there is no separate experiment stage: each lane tries its own unproven part first ([§9](#9-try-first--risks)).
>
> **Started:** the GPUI window (`docs/plans/gpui-frontend-rewrite.md`) merged as PR #710 and shipped in the stable release 0.32.0 on 2026-12-23. That was the condition for Wave 0.
>
> **Delivery:** one feature branch, one release. The Rust core, holder, CLI and plugin host ship together with the updated GPUI window, `web/` and `integrations/`. No release mixes Odin and Rust processes.

**Contents:** [1 Goal](#1-goal-invariants--non-goals) · [2 Baseline](#2-verified-baseline--crate-choices) · [3 Architecture](#3-v2-architecture) · [4 User data](#4-user-data-preservation-import--cut-over) · [5 Feature parity](#5-feature-parity) · [6 Testing](#6-testing-strategy) · [7 Waves](#7-ordered-waves--disjoint-lanes) · [8 Decisions](#8-decisions) · [9 Try first, risks](#9-try-first--risks)

In this plan, **v1** is today's Odin core, holder, CLI and mod host. **v2** is their Rust replacement (standardised on **plugins** everywhere per D8).

---

## 1. Goal, Invariants & Non-Goals

### Goal
Replace all remaining Odin (at v0.32.0 about 197,000 production and 135,000 test lines) with Rust. End with a **full-featured, working Deckhand**: everything the user can get done today, in v2's way ([§5](#5-feature-parity)). Keep **all user content**. Keep **no** v1 protocol, state format or process interop.

Six design choices carry the plan:
1. **One synchronous, single-owner core** over explicit I/O traits, in the TigerStyle manner, with no async runtime.
2. **A battle-tested network edge.** Tokio, `axum` and `quinn` live only inside `deckhand-serve`.
3. **Direct QUIC between machines.** SSH only installs and pairs.
4. **Plugins and managed services are part of the core and holder design from day one**, not features added on top ([§3.10](#310-plugins), [§3.11](#311-managed-services)).
5. **One disposable importer** is the only v2 code that knows a v1 state format.
6. **One agent interface, generated from the protocol.** Every harness uses the `deckhand` CLI first, a few native tools second, through an adapter of its own ([§3.14](#314-agent-surface)).

### Prerequisites
| # | Before Wave 0 | State at v0.32.0 |
|---|---|---|
| P1 | GPUI PR merged, including W5-B (Odin window and Lua deletion) and W5-C (core tests moved into `src/core`) | **Met:** PR #710. The Odin window and Lua are gone |
| P2 | One stable GPUI release shipped | **Met:** 0.32.0, 2026-12-23. Its tag is the baseline for the speed numbers and the last-v1 updater ([Wave 0](#wave-0-foundations)); the inventory has moved on to 0.32.3. Without a release of its own, a regression couldn't be pinned to the window or the core |
| P3 | Counts and paths here re-checked at the merge commit | **Met** for this plan, at the tag. The parity list and the inventory are being taken again at the tag (W0-B). 956 commits touched `src/core` or `src/holder` in the 60 days before it, so a 0.32.1 means looking again |
| P4 | D1–D20 ([§8](#8-decisions)) answered | **Done** on 2026-12-22 |

### Non-negotiable invariants
1. **No user content is lost or changed by the cut.** The importer never writes to a v1 file or an external session store, and v2 installs nothing until the user agrees to the switch ([§4](#4-user-data-preservation-import--cut-over)).
2. **From the first v2 release on, no kept session is lost** by an update, a core crash or *Use previous core*. *Kept* means the holder has it. With *Keep sessions running* off, terminals, services and stdio agents belong to the core and end with it, as in v1, and Settings says so. The v1→v2 cut is the one other exception: running processes end once, after the user agrees, and conversations resume (D1).
3. **Turns commit in order.** A command's turn commits, durable writes included, before the next turn starts, and the client applies its `view.delta` before it sees its `result`, on every transport. A command that must wait for someone else registers a **pending request**, answers `pending` and ends its turn; it completes later, in a turn of its own. No handler ever waits, and no command runs inside another ([§3.2](#32-the-core)).
4. **Every request ends exactly once**, pending ones included, even when cancelled or stale. Only the requester's connection closing removes it silently. That drops the reply, not the record of a command that can't be repeated ([§3.4](#34-holder-v2)).
5. **Authority depends on the caller** (`AGENTS.md`). Every caller × command cell is in one table and tested. Results are never rewritten for a browser, except to withhold secrets the caller can't answer.
6. **`deckhand-core`, `deckhand-holder` and `deckhand-cli` never link Tokio.** CI enforces it with `cargo tree`.
7. **No raw `fork` in a multithreaded process, the GPUI window included.** `fork` exists only in the single-threaded holder and in short-lived helpers. Rust's `pre_exec` counts as a `fork`.
8. **No user-facing cap without a stated reason.** Limits protect memory and the network ([§3.3](#33-limits)).
9. **Release binaries hold no test hooks**, and every environment read names a known variable.
10. **No test starts a real `pi`, `claude`, `codex`, `agy` or `copilot`**, and no lane runs a `paid` scene. Two exceptions: the [agent evals](#agent-evals), a separate job with its own accounts, throwaway folders and a spending cap, and U9, the first step of W4-B, which is run by hand with the user's agreement. No other command starts one.
11. **A plugin runs only approved bytes, only with approved capabilities, and never as the user.** Its data never reaches an agent through Deckhand.
12. **Zero Odin at the end.** When Wave 6 finishes, the repository holds no `.odin` file and no Odin build step, flag, toolchain pin or CI job. CI enforces it ([Wave 6](#wave-6-converge-delete-odin-ship)).
13. **One truth about agents.** The core holds one `Activity` per agent, whatever its harness. The sidebar, notices, peer status and Atlas read only that. An agent is never shown idle while work it waits on runs, and work that finished with warnings is never reported as failed ([§3.14](#314-agent-surface)).
14. **One definition of what agents see.** Every agent-facing command, help text, tool schema, skill and error hint is generated from `deckhand-protocol`. CI fails on a hand-written or stale one.

### Non-goals
- **Interop with v1:** no mixed holder, hub or rollback, no command or tool-name aliases, no `PI_DESK_*` or `pi-desk` names, no `state.subscribe`, no byte-for-byte replay against Odin.
- Rewriting `web/` or `integrations/` in Rust. They move to the v2 protocol and stay TypeScript.
- A Windows core or holder.
- TLS for web access, or replacing the user's `git`, `ssh` and `curl`.
- New end-user features beyond those in §3 and the [named acceptance checks](#named-acceptance-checks).
- **Sandboxing agents** (issue #625). v2 only adds the seams it needs ([§3.12](#312-sandbox-seams-issue-625-readiness)): no driver, broker, guest shim or sandbox UI.

---

## 2. Verified Baseline & Crate Choices

### 2.1 What v1 looks like
| Fact | Evidence | v2 answer |
|---|---|---|
| Global state | About 520 top-level mutable globals in `src/core`; unit tests need one process per file | One owned `Core` |
| One giant switch | `apply` in `src/core/commands.odin`, about 1,430 lines | One typed handler per command |
| Polling | 32 `*_tick()` calls in `core_tick_body` (`src/core/core_loop.odin`), every 50 ms, or 500 ms idle | Deadline queue and event wakeups |
| Loose threads | 61 thread starts, 258 atomic uses | Bounded worker slots |
| `fork` in a threaded core | `mod_check_syntax_bytes` and `mod_host_spawn_group` in `src/core/mod_host.odin`; `forkpty` in `pty_spawn` (`src/core/pty_posix.odin`) | `posix_spawn` and an exec trampoline |
| Hand-copied wire types | Odin, `window/crates/deckhand-wire`, `web/src/wire.ts`, `integrations/pi/lib/protocol.ts` | Generated from `deckhand-protocol` |
| Hand-written codec | `json_write` 1,706 lines, `json_read` 1,372, plus `jsonguard` | `serde`, with depth and size limits at the frame boundary |
| Two state streams | `state.subscribe` (19 sections, 154 types) beside `view.*`. The window and `web/` still take both | `view.*` only |
| Agent tools written by hand, several times | 32 MCP tools in `tools/deckhand-cli/mcp.odin`, 67 Pi tools (63 under `integrations/pi/extensions/`, 4 in `integrations/pi/lib/app-tools.ts`), the CLI's `manual.md`, its hints in `format.odin`, and two skills. Only the `app_*` tools have one definition (`integrations/pi/lib/app-tools.ts`, since #706) | One catalogue in `deckhand-protocol`; everything else is generated ([§3.14 B](#314-agent-surface)) |
| Per-harness command sprawl | `claude_*`, `pi_*`, `agy_*`, `*_claude_account`, `*_antigravity_account` | One `agent.*` family |
| Other machines | `ssh … connect` pumps bytes; a hub **takes** the remote's window link (`hub.taken`); ids packed at bit 40 (`MACHINE_ID_SHIFT`, `src/core/machine_mirror.odin`) | QUIC, peer viewers, structured ids |
| Plugin approval covers part of the package | `mod_snapshot_hash` (`src/core/mod_host.odin`) hashes `mod.toml`, `ui/` and `worker/main.js` only; any other file can change unnoticed | Hash and store the whole package |
| Plugin UI boxed into small tables and Markdown | `src/core/mod_surfaces.odin`: 8 panels, 64 rows, 4,096 characters | Real UI code over a reactive store |
| Services exist for the user only | `src/core/services.odin` is phase P3 of `docs/plans/mods-and-services.md`. Services owned by plugins (P5) and starting at login (P6) were designed, never built | Both ship in v2 |

**Inventory to cover**
- **Commands:** 468 rows in `COMMAND_SPECS` at v0.32.0, 51 of them internal. **`COMMAND_SPECS` is the inventory**; `schema/released-v1.json` lists only the other 417. Three are new with the GPUI window: `explorer_page`, `search_project` and `changes_select`. They move what **one** window or browser shows, and are never saved.
- **Streams:** 15 events (one, `missed`, only reports a gap), 28 `Window_Op` requests, 21 view selectors plus `queued_answers`. `view.subscribe` (`src/core/view_stream.odin`) also carries `mods.ui_bundle`, leaves the `bundled_only` selectors and what the user looks at out of a mod's stream, and names a browser's checkouts and files by handle (`@<hex>`) instead of by path.
- **Odin to remove:** 601 tracked `.odin` files. The Odin window and the `vendor/sokol-odin` and `vendor/clay` submodules are already gone.
- **Core size:** 244 production files (173,494 lines) in the 20 domains of [§5.2](#52-core-domains).
- **Local binaries:** core 35.4 MB, holder 472 KB. The Linux tarball of 0.32.0 is 11.8 MB. The two binary sizes are from before the tag.

**Already Rust, and kept:** the window (about 109,000 lines with tests, plus 22,000 lines of panels in JavaScript), edition 2024, toolchain 1.98.1. It is a workspace of its own with 11 crates beside the program itself:

| Crate in `window/crates/` | What it holds | In v2 |
|---|---|---|
| `ghostty-sys` | libghostty-vt bindings | Moves to `crates/` (W0-A) |
| `deckhand-wire` | v1's wire by hand; `src/trust/{mod,darwin}.rs`, `src/transport.rs`, `src/watcher.rs` | Replaced by `deckhand-protocol`: the link by W2-F, each screen by the lane that moves it. Whoever moves the last one deletes the crate (W2-I or W5-B). Trust moves to `crates/` (W0-A) |
| `deckhand-core-client` | Finding, starting and reaching a core: `launch.rs`, `login_env.rs`, `successor.rs`, `paths.rs`, `ctl.rs` | Stays, on v2 (W2-F) |
| `deckhand-app-tab`, `deckhand-browser`, `deckhand-surfaces` | App tabs, Chromium tabs, shared frames | Stay |
| `deckhand-terminal`, `deckhand-editor` | Terminal view; editor, diff, Markdown preview and document sync | Stay |
| `deckhand-find` | Search and replace in a project, symbols, **and a copy of the core's credential rules** (`src/guard.rs`) | Stays |
| `deckhand-kit`, `deckhand-shell` | Design system and actions; the panels' JavaScript runtime | Stay |

The window's own program does more than draw. It runs `git` itself for branches, fetch, pull, push, history and blame (`window/src/git/`), replaces text across a project with one undo (`window/src/replace.rs`), and keeps the editor's settings (`window/src/editor_file.rs`). That is the window's own work, so v2 doesn't rebuild it, but its rules must agree with the core's. Its patched dependencies (`window/vendor/{gpui-fast,gpui-fast-apple,gpui-fast-macos,gpui-pre-macros}`, `window/crates/deckhand-shell/vendor/gpui-shell`) stay as they are.

`vendor/quickjs-ng` and `src/js_sandbox/guard.c` are also reusable. v1's prelude and its conformance fixture are where v2's own began.

### 2.2 Crate choices
Versions come from the crates.io index, 2026-12-21. Re-check when pinning in W0-A.

| Job | Choice | Notes |
|---|---|---|
| Async runtime (**serve only**) | `tokio` 1.53.x LTS (1.53.4), `current_thread` | Stays on `~1.53.4`, the LTS line, though 1.55.0 is out |
| HTTP and WebSocket | `axum` 0.8.9 with `ws`, `hyper` 1.13.1, `hyper-util` 0.1.22, `tokio-tungstenite` | axum 0.8.9 uses `tokio-tungstenite` 0.29; don't add 0.30 beside it |
| QUIC and TLS | `quinn` 0.11.12, `rustls` 0.23.49, `ring` provider | Turn off quinn's default `platform-verifier`: we pin keys. rustls 0.24 is still a dev release |
| TCP fallback | `tokio-rustls` 0.26.6, `yamux` 0.14.1 | Only when UDP is blocked |
| JSON, schema, TypeScript | `serde` 1.0.230, `serde_json` ≥ 1.0.157, `schemars` 1.2.3, `ts-rs` 12.0.1 | RUSTSEC-2026-0650 (stack overflow) is fixed in 1.0.157. Exporters sit behind an `export` feature |
| Unix and PTY | `rustix` 1.1.7, `libc` | macOS has no `MSG_CMSG_CLOEXEC`: set `FD_CLOEXEC` right after `recvmsg`. `portable-pty` allocates after `fork` |
| Child processes | `process-wrap` 11.1.0 | No `pre_exec` in the core: it forces `fork` |
| SQLite | `rusqlite` 0.44.0 with `bundled`, `backup` and `hooks` | `bundled` turns on neither the backup API nor the authorizer (`hooks`), and it drops v1's hardening flags: see *SQLite build* below. Agent-written SQL also gets `DEFENSIVE`, `trusted_schema=OFF` and the authorizer |
| Zstd | `zstd` 0.14.6, no default features | Cap the window log and the output on every decode |
| Crypto | `ed25519-dalek` 3.0.0, `sha2` 0.11.3, `p256` 0.14.0, `aes-gcm` 0.11.1, `hkdf` 0.13.0, `sha1_smol` 1.0.1 (names a certificate in a code requirement) | Update signatures and Web Push |
| macOS trust | `security-framework` 3.7.0 plus small FFI | It lacks `SecCodeCopySigningInformation` |
| Mod engine | Deckhand's patched QuickJS-NG 0.18.0 | Stock `rquickjs` reopens the escapes that `vendor/quickjs-ng/deckhand.patch` closes. The window's `quickjs-jit` exports the same `JS_*` symbols: **never link both** |
| Syntax | `tree-sitter` 0.27.3 with one changed line (`vendor/tree-sitter/rust/`, for the core and the window), and the vendored grammars | Highlighting **and** symbol outlines (`src/syntax/symbols.odin`) |
| Base64 | `base64` 0.23.1 | Keys and `.sig` files. Read as v1 reads them: padding may be missing |
| Archives | `tar` 0.4.47, `flate2` 1.1.11 with its Rust backend | To check and unpack a core archive (W1-E) |
| TOML, time | `toml_edit` 0.25.22, `jiff` 1.1.1 | Job notes rewrite only the keys Deckhand knows |
| Tests and policy | `trybuild` 1.0.128 for compile-fail tests, because `nextest` runs no doctests; `proptest` 1.12.0, `proptest-state-machine` 0.9.0, `itf` 0.4.0, `cargo-nextest` 0.9.146, `cargo-deny` 0.20.2 (the newest that devbox has), `cargo-fuzz` 0.13.2 | No `turmoil`, no `madsim` |

`git`, `ssh` and `curl` stay the user's own programs, so their config, proxies and certificates keep working.

**SQLite build**
- The root `.cargo/config.toml` sets `LIBSQLITE3_FLAGS`, with `force = true`, to the flags of `DEFS` in `scripts/build-sqlite.sh` that `bundled` lacks: `OMIT_LOAD_EXTENSION=1`, `DQS=0`, `OMIT_DEPRECATED=1`, `OMIT_SHARED_CACHE=1` and `LIKE_DOESNT_MATCH_BLOBS=1`.
- **The flags can vanish without an error.** Cargo finds that file from the folder it runs in. In a probe, all three features built with these flags, but the same crate built through `--manifest-path` from another folder had none of them. So a W1-C test reads `PRAGMA compile_options` and requires `OMIT_LOAD_EXTENSION`, `DQS=0`, `OMIT_DEPRECATED`, `OMIT_SHARED_CACHE`, `LIKE_DOESNT_MATCH_BLOBS` and `ENABLE_FTS5`. `deckhand-core-serve check` prints the same list, so W6-C can test the shipped binary.
- `bundled` still lists `ENABLE_LOAD_EXTENSION`; `OMIT_LOAD_EXTENSION` wins. The test requires the second, not the absence of the first.
- Every connection runs `PRAGMA foreign_keys = ON` when it opens, rather than relying on a build default.
- **Fallback:** compile `vendor/sqlite/sqlite3.c` with those flags through `cc`, and use `libsqlite3-sys` with `bundled_bindings`.

### 2.3 Deckhand's own sub-agents, in place of `pi-subagents`
**Deckhand has sub-agents of its own** (D11, the user's decision of 2026-12-26). Its core starts every agent that an agent starts through it, for Pi, Claude Code and Codex in the same way. `pi-subagents` (MIT, `nicobailon/pi-subagents`) is neither forked nor shipped.

| Topic | Rule |
|---|---|
| **Principle** | Deterministic rails, free driver. The core holds what must always be so. How many agents, which model and how much review stays with the agent that starts them |
| **What it does** | Start one or several, status with the end of the transcript, a word into a running turn, going on in the same conversation, stop with all that was started, `wait`, a child's question and its answer, a card for each. Each end is told exactly once |
| **The rails** | One program and one token for each, with its starter's rights or less. One writer in a checkout among the agents that agents start; the user's own aren't counted. An agent that stands still is told of once. A generous limit of time. If its starter asks for it, a check of the result, at most twice again, which holds nobody up. A child starts none itself unless its profile says so. It ends with its starter when that is closed for good |
| **Left out of what the package can do** | Workflow scripts, `/council`, missions, chains, schedules (Deckhand has jobs), sharing by Gist, a child that begins with its starter's whole chat, tight budgets of tokens or tools, the bundled `scout` and `oracle`, and the watchdog on sub-agents. Everything else moves |
| **Later** | Children on a paired machine, with Deckhand's own machines (W4-G) |
| **Never** | A guard that reads command lines, a fixed order of work, a hook that blocks |
| **A copy the user has installed** | Works as before in a Pi outside Deckhand. In one that Deckhand started, either its tools are on or Deckhand's, never both, decided in one place. It can be chosen until Deckhand's own have passed real runs with several workers, reviewers, resumes, questions, a compaction and restarts, without one lost end |

## 3. v2 Architecture

### 3.1 Two workspaces, 16 crates

```text
Cargo.toml                 root workspace, own Cargo.lock, exclude = ["window"], profiles `release` and `release-cli`
.cargo/config.toml         LIBSQLITE3_FLAGS (§2.2)
crates/
  deckhand-protocol        commands, results, events, views, ids, frames, hello, authority table, error codes,
                           the agent catalogue; bin `deckhand-gen` (feature `export`, never shipped)
  deckhand-holder-wire     Holder v2 frames and handoff state
  deckhand-trust           peer and code identity: `kernel` (safe after fork), `secframework` (never after fork)
  deckhand-os              poll loop, framed sockets, wake fds, fd passing, PTY primitives
  deckhand-files           bounded reads, atomic writes, credential refusal, parsers, transcripts, SQLite stores
  deckhand-release         update manifest, Ed25519, CDHash; bin `update-sign`
  deckhand-syntax          tree-sitter highlighting and symbols
  ghostty-sys              libghostty-vt bindings (moved from window/crates)
  deckhand-core            the deep module: model, engine, every domain
  deckhand-serve           bin deckhand-core-serve: real I/O, lifecycle, network edge, import_v1, macOS shims
  deckhand-holder          bin deckhand-core
  deckhand-client          one link to the core, for every program of ours but the window and a browser
  deckhand-session         the window's link to the core: what was asked, the copy of the views, terminals
  deckhand-cli             bin deckhand-cli (installed as `deckhand`)
  deckhand-plugin-host     bin deckhand-plugin-host: workers, `do`, the QuickJS sandbox
  deckhand-sim             test only: the World simulator
  deckhand-fake-app        test only: replaces tests/fake-app/fake_app.odin
window/                    its own workspace and Cargo.lock; uses protocol, trust and ghostty-sys by path
```

- **Domains are modules, not crates:** `crates/deckhand-core/src/<domain>/**`. v1's tab refresh alone reads terminal, holder, Claude, Codex and Changes state in one function, so crate walls there would only add pass-through code. Lanes stay disjoint by folder.
- **A domain has one front door.** `<domain>/mod.rs` says what the others may use; its parts are private modules and the fields of its state are private, so the compiler keeps others out. Which domain may use which is a written list without circles: two domains never use each other. A new line in it is seen in review. v1's core is one package of 173,000 lines in which every procedure reaches everything; this is what keeps v2 from growing back into that.
- **That list is `domains!` in `crates/deckhand-core/src/tables.rs`,** the lowest first. A domain may call those on its line and hears their news; one that names somebody who doesn't stand above it in the list doesn't compile. As it was approved on 2026-12-24:

  | Domain | Uses | | Domain | Uses |
  |---|---|---|---|---|
  | `settings` | – | | `claude`, `pi`, `agents` | terminal activity usage memory harness; `agents` also acp |
  | `policy` | – | | `acp_harness` | activity harness acp |
  | `terminal` | settings | | `sessions` | settings workspace docs terminal launch activity library harness |
  | `launch` | policy terminal | | `mail` | workspace activity harness sessions |
  | `workspace` | settings policy launch | | `viewer` | workspace docs sessions |
  | `ledger` | policy workspace | | `tabhost` | workspace terminal activity sessions |
  | `docs` | workspace | | `comments` | docs activity harness sessions tabhost |
  | `activity` | settings terminal | | `web` | docs activity sessions tabhost |
  | `usage` | settings activity | | `atlas` | settings memory ledger harness activity sessions |
  | `memory` | settings workspace ledger | | `jobs` | settings workspace terminal launch activity ledger harness sessions viewer atlas |
  | `library` | workspace ledger | | `plugins` | settings launch ledger services activity harness sessions tabhost jobs |
  | `services` | workspace terminal launch activity ledger | | `updates` | terminal docs activity services sessions jobs |
  | `harness` | settings policy terminal launch workspace ledger activity usage memory library | | `machines` | settings terminal activity harness sessions tabhost services plugins updates |
  | `acp` | terminal launch activity harness | | `toolset` | nearly all |

  `launch` keeps one stored record for each program that somebody wants, so it is a domain like any other (2026-12-24).
- **Four rules for two that seem to need each other:**
  - A command stands in the highest domain that it touches. So one that names a tab or a session is in `sessions` or above it.
  - What a lower one has to know of a higher one, the higher one tells it beforehand, as a fact in the lower one's row.
  - A lower one that has to call upwards defines a trait, and one shared table names who implements it. There are two: `harness` and its adapters, and closing (`sessions::InTabs`), which asks whoever has something in a tab what would be lost with it.
  - A view that several domains know something of is put together in the shared table `views!`: the first on its line makes it, the others fill in what is theirs. So `settings` or `confirmations` make nobody call upwards.
- **TigerStyle guides, it isn't a gate** (user, 2026-12-23). About 70 lines is where one asks whether a function does more than one thing. Reviewers judge that; no tool refuses a build for it.
- **Binary names stay.** `deckhand-core` (holder) and `deckhand-core-serve` keep their signing identity `dev.deckhand.core`, so macOS privacy grants should carry over (W2-B checks that first, U4).
- **Two release profiles.** Cargo can't set `panic` per package, so `[profile.release-cli]` inherits `release` and adds `panic = "abort"`. Only `cargo build --profile release-cli -p deckhand-cli` uses it, and packaging takes the CLI from `target/release-cli/`. Everything else is built with `release`, which unwinds. `deckhand-core`, `-serve`, `-holder` and `-plugin-host` refuse to compile under `cfg(panic = "abort")`.
- **`transport.rs` and `watcher.rs`** move into the window's `deckhand-core-client`. `deckhand-serve` watches the folders that somebody looks at, whether a window is there or not; what the window watches is for itself.

**Boundary check** (`scripts/check-rust-boundary.sh`, new; replaces `scripts/check-core-boundary.sh`). It runs `cargo tree -e normal,build --target all` per package, and each rule has a planted violation:

| Rule | Applies to |
|---|---|
| Only listed crates may lead to these, asked of the workspace as it is built whole, with every feature: Tokio, `mio`, `hyper`, `axum`, `quinn` | `deckhand-serve` alone |
| The same for SQLite, AppKit and Cocoa, and the plugin host with its JS engine | SQLite: `-files`, `-core`, `-serve`, `-sim`. AppKit: `-serve`. Plugin host: itself |
| No `gpui*` | the whole root `Cargo.lock` |
| Never both QuickJS engines | both lockfiles: the root's has none but ours, the window's exactly the one it has today |
| No dependency on `deckhand-core` | every crate but `-serve` and `-sim`, so limits can't form a cycle ([§3.3](#33-limits)) |
| A domain of `deckhand-core` uses only the domains on its line of the list, and all of them once it has no `stubs!` left. No part of it is public for more than itself, nobody passes on what is another domain's, and a command's handler is in its domain's folder. Of our other crates the core uses only data and what works on nothing but what it is given (`scripts/check-rust-domains.py`; that no two use each other, the list's macro refuses) | `deckhand-core`, without what only its tests have |
| No `CommandExt::pre_exec` (Clippy `disallowed-methods`) | both workspaces, except tests. The script looks for them too, since Clippy sees only the code of the system it runs on |
| v1 names (`workspace.json`, `machines.json`, `PI_DESK_`, `pi-desk`) appear only in `import_v1` and its tests | every text file under `crates/` and `window/`. The script lists how often each file has one; a lane that changes a listed file changes its number. **Staged:** W0-A starts with a list of the files in `window/` that use them today, and the list may only shrink. At v0.32.0 there are eleven: `window/crates/deckhand-core-client/src/{client,ctl,env,launch,login_env,paths}.rs`, `crates/deckhand-trust/src/lib.rs` (moved by W0-A; W1-B clears it), `window/crates/deckhand-app-tab/src/wire.rs`, `window/crates/deckhand-browser/src/files.rs` and `window/src/{autotest,surfaces}.rs`. W2-F and W5-B empty it, and W6-D requires it empty. Names in the credential refusal lists stay, since they protect old folders |

### 3.2 The core

```rust
pub enum Event { Opened, Said, Closed, Room, Done, Deadline }                   // of a link, a job, or the time
pub trait Io: Clock + Chance + Storage + MessageBus + Process + Watch + Log {}           // engine/io.rs; nothing in it waits

pub struct Core { model: Model, io: Box<dyn Io>, waits: Waits, … }

impl Core {
    pub fn start(io: Box<dyn Io>, setup: Setup) -> Result<Core, String>;        // an error: the store can't be read
    pub fn turn(&mut self, event: Event) -> Result<(), Broken>;                  // Broken: the next core goes on from the last commit
    pub fn next_deadline(&self) -> Option<Moment>;
    pub fn check(&self);                                                         // every invariant; runs after each test and sim turn
}
```

How it is built, and what a lane writes to add a domain: [`rust-core-engine.md`](rust-core-engine.md).

- **One writer thread** runs `loop { core.turn(bus.wait(core.next_deadline())) }`. Handlers are straight-line code: read, change the model, reply. What leaves the core is collected in between, and goes once the change is stored. There is no saved half-finished handler: what waits is a request with a step.
- **No handler waits.** The writer waits only between turns: never for a window, a child or a worker inside one, and it never runs a command inside another. v1 waits for its window in seven places and for the holder, git, ssh and others in about twenty more. Spike U2 and its review went through all of them and found none that needs it ([result](#already-answered)). Each becomes one of these:
  - **A pushed fact.** Every client sends the grid and cell size of its panes when it attaches and when layout, font or scale change. **A fact is a hint, never a permission:** "no unsaved text" may be out of date by one key press.
  - **An action of the client itself.** Copying a selection, opening a link the user clicked and closing the job form need no core round trip. A secret on the clipboard is cleared by the window that put it there, on its own timer and only if the clipboard is unchanged, so a lost answer can't leave it there.
  - **A pending request** (below), for everything else.
- **Permission questions from a stdio agent are pending requests that are stored,** so a new core can still answer them.
- **A new terminal starts at its real size.** A command from a visible client carries the size of the pane it will fill. If that pane isn't laid out yet, the start waits as a pending request for the first layout, up to a short limit, then uses the last known size. Starts without a viewer use the saved or default size, and an adopted terminal keeps its own. Later resizes follow D3. Tests read the size **when the program starts**, since a program that draws once never corrects itself.
- **Pending requests.** A command that depends on another caller or on slow work ends its turn by registering a request and answering `pending`. The queue then moves on, so a `wait` can't block the `agent.reply` it is waiting for. The request completes **exactly once**, in the turn that ends it: an answer, a timeout, a cancel or the target going away. That turn sends its `view.delta`, then the one `finished`. A second completion finds nothing registered and does nothing. Ending once isn't enough by itself, so:
  - **It names what it is about:** the requester, the target's own identity (this window, this page, this document revision), the domain's stamp and a deadline. Authority and target are checked **again** before anything irreversible, and before the answer is shown.
  - **What happens next is explicit.** Some answers start a second step, such as opening the file a Markdown link resolved to. A late answer runs that step or refuses it, never drops it silently. A late success isn't reported as a timeout.
  - **It is registered before the work is sent out.** An answer that arrives first still finds it.
- **Nothing is thrown away on an old answer.** Closing, reloading, replacing a preview, removing a worktree, quitting and updating name the document revisions they were approved for. The window sends its unsent text and saves **the revision the core accepted**. If a key was pressed since, or the edit was refused, the approval no longer counts and the user is asked again. An agent's save reports success only if the window's own text is in the file.
- **Starting a program is pending too, and has an owner from the first moment.** The core stores a launch id before it sends the start. If the tab closes, the wait ends or the core dies meanwhile, the core settles with the holder by that id: adopt, release or `unknown`. It never starts a second one on a guess. Input meant only for an idle shell stays one conditional write in the holder.
- **A shell that is still starting isn't a running program.** v1 calls a shell busy when any other process group holds its terminal (`pty_foreground`, `src/core/pty_posix.odin`). dash and zsh hand the terminal to the programs their startup files run, so v1 asks before closing a shell opened a moment ago and refuses text sent to it. In v2 a shell is `Starting`, `AtPrompt`, `Running` or `Unknown`. It is `Starting` from its launch until one of these, whichever comes first:
  - **`AtPrompt`, only on evidence:** a prompt mark (OSC 133), or the launched shell itself is in front, still the same program, and has switched the terminal to line editing (no `ICANON`), as zsh, bash and fish do at a prompt. Silence alone proves nothing: a startup file's `read` is silent too.
  - **`Running`:** another program in front has taken the whole screen or raw input, or is still in front after a short limit. A startup file may open one on purpose.
  - **`Unknown`:** the limit passed with the shell in front and no evidence, as with dash.

  Closing a starting shell asks nothing. Text sent by a command waits for `AtPrompt` as a pending request. On `Unknown` it is sent as v1 does, if the shell itself is in front. If someone types first, or the deadline passes, it is refused. The holder checks the same facts again in the conditional write. It also keeps them, with the launch time, so a restarted core doesn't start the clock again. One function decides, and close, `send_text`, restart and `Activity` all read it.
- **Slow work uses `Process::start`:** git, ssh, curl, indexing, long scans, child exits. Results return with a slot and generation. A stale payload is discarded, **never its reply**: the requester gets one private failure. A cancelled job keeps its slot until its end arrives. The generation says *which job*, not *whether its rows may still be seen*: that is the domain's stamp.
- **Programs start one way.** A job, terminal or service that runs a program is built from a `LaunchPlan` ([§3.12](#312-sandbox-seams-issue-625-readiness)). Domains can't spawn directly. **Whatever goes on without the job that wanted it is the holder's child,** a job's script and a plugin's program too. Workers run what looks (`git status`, `claude --version`), what git changes, and a program that changes something and then ends (a skill's check, a dock's recipe): each with a time limit and in a group of its own that is killed at its end. If the core is killed meanwhile, only such a one goes on, to its own end; whoever began it finds what it did by looking again.
- **Projections take `&Model`**, so building a view can't do I/O.
- **One pipeline per command:** read → authority → confirmation → handler → the domains above hear its news → one commit, only if something durable changed → `view.delta` → what goes to others → `finished` or `result` (final, `pending` or a question). A turn does several of these one after the other if one ends what another waited for, but at most 1,000: then the next turn goes on.
- **A refused command changes nothing.** The tables remember what was changed, and the engine takes it back. So a handler may refuse at any point of its work.
- **Determinism:** Clippy bans `std::{fs,net,process,thread}`, ambient clocks, `std::env` and `HashMap` in `deckhand-core`. Randomness comes from `rng`.
- **Panics:** `turn` is caught at its boundary. If the turn provably changed and sent nothing, only its request fails. Otherwise the core exits and the holder's supervisor starts a fresh one from the last committed state; terminals are unaffected. `check()` can't decide this, because a half-done change can pass every invariant. The mark *this did something* covers the whole model (terminals' screens, tokens and used confirmations are in it) and anything that is to leave.
- **A state file that can't be written is an expected error, not a panic.** Starts and messages leave only after the durable write, so a failed one has nothing outside to take back. On a full disk the durable sections go back to what they were before the turn, its command is refused with a typed error, and no view shows the change. A file the user saves is written by a worker, between two commits: a dead network folder stops nobody else, and a commit that fails never takes back that the file *was* saved. The worker is told what it is to replace, and writes nothing over anything else. The core keeps running on the last good state and says so in the window; a full disk doesn't keep it from starting either. A state file that can't be *read* isn't the same as none: the core never starts empty over it.
- **An older core opens a newer one's store,** for *Use previous core*, which is needed just when the newer one crashes. So what is stored only grows: a new field has a default, and an old name stays. A row of every table is kept in the repository, and a test reads all of them. A row that a core can't read stays as it is, its key stays taken, the log names it, and nobody may more because it is missing. Anything else is a numbered step, done once.
- **How safe a write is, is decided per store in W1-C:** surviving a core crash needs no sync, and surviving a power cut needs `F_FULLFSYNC` on macOS and a sync of the folder. U2 measured 0.2 ms for v1's `fsync` and 4.6 ms for the full one on a small file.
- **At most one full flush for each operation**, however many files or steps it has: `F_FULLFSYNC` takes about 15 ms and makes every program on the Mac wait. What only has to be in order before a rename gets `F_BARRIERFSYNC`. A counter of syncs, which tests read, holds each operation to its number. (SQLite flushes a second time at a checkpoint, and at the first commit after one. Nothing avoids that.) (So does a write to a disk that can't put writes in order, some network disks: the text has to be there before its name is, or a power cut leaves an empty file.)

**Three deliberate departures from TigerBeetle**

| TigerBeetle | Deckhand | Why |
|---|---|---|
| Asynchronous storage completions | Synchronous `Storage` | Invariant 3 forbids overlapping turns, so completions add states and no speed. The cost: a slow disk delays the writer, as in v1. U2 measured about 0.1 s for a 20 MB save, 0.3 s at worst, on a local disk; a stalled network folder has no bound |
| A constant tick | Sleep until the next deadline | Laptop battery. Time is still an input |
| All memory allocated at startup | Bounded, but dynamic | Tabs, JSON and transcripts vary too much for fixed pools |

### 3.3 Limits
Each limit has one home, and dependencies point one way:

| Home | Holds |
|---|---|
| `deckhand-protocol::limits` (Wave 1) | Client frame size, JSON depth and keys, hello and text lengths |
| `deckhand-holder-wire::limits` (Wave 1) | Holder frame size, and the count of each kind of child in the handoff state |
| `deckhand-core::limits` (Wave 2) | Everything operational: pending requests and their deadlines, inboxes, worker slots and queues, HTTP, forwarded ports, package fetches. It re-exports the two above, so one file shows them all |

Other leaf crates, such as `deckhand-files`, take their bounds as arguments. No leaf crate reads a limit from the core.

Each entry names its class and **what happens when it is full**: refuse, wait, merge, or drop the link.

| Class | Examples | Policy |
|---|---|---|
| **Security, wire and backpressure** | 8 KiB HTTP headers; 4 KiB body before authentication; 16 MiB frames; JSON depth and keys; pending requests per link; inbox and outbound queue per link; decompressed size; remote package bytes and file count; 16 forwarded ports | Fixed and tested at the exact value |
| **Worker slots** | git, ssh, curl, indexing, transcript reads, mod exec | A bounded number run at once; the rest **wait in a visible queue that is bounded too**, with the overflow rule below |
| **User-facing** | HTTP connections, WebSocket relays, listed sessions, projects, tabs, panes, machines | No arbitrary cap. Start at **64 connections and 32 relays**, configurable upward. Large lists are paged, never cut short |

v1 caps this removes: `WEB_CONNS_MAX` 16, `WEB_RELAYS_MAX` 4, `MAX_SESSIONS` 300, `MIRROR_PROJECTS_MAX` 300, `PANES_MAX` 8. Limits the user sets, such as job cost, stay.

**Progress when queues are full.** Bounds alone can deadlock, so these rules guarantee that something always moves:
- **Admission is per link.** Each link has its own inbox, bounded in frames and bytes, and the writer serves them in turn. A full inbox stops reading **that link only**. No shared queue exists for link B to fill while link A's answer is due. A user's save or focus change waits at most one round of the other links, and `World` measures that wait.
- **A client keeps reading and sending while its command is pending.** So no answer needs reserved room.
- **Wakes never block.** Wake fds are nonblocking, and `EAGAIN` on a write counts as success because a wake is already pending. The reader clears the wake **before** it drains the queues, so none is lost.
- **Neither thread waits for the other.** A full inbox parks that one connection's task on the edge until the writer signals room. When a client is slow, the writer replaces its waiting `view.delta`s with one `view.full` and its terminal output with a snapshot. The `view.full` takes the place of the **first** delta it replaces, or a waiting result would overtake its view. A half-sent frame is never replaced, and deltas behind a waiting window request stay behind it. If the full view doesn't fit yet, the link keeps a mark and gets it as soon as it can be written to, even if nothing changes again. If even control messages don't fit, it drops the link.
- **Worker queues say what overflow does.** Something the user started is refused with a typed `busy`. A refresh merges with the one already waiting for the same target. A background scan leaves a "look again" mark. Every admitted job owns a completion slot, so its result always has a place.

### 3.4 Holder v2
A new protocol and state format, keeping v1's hard-won safety rules.

- **One thread, one `poll` loop** from `deckhand-os`, with `kqueue` (macOS) or pidfd (Linux) for exits, and a polling fallback where pidfd fails (below). No Tokio, no background threads.
- **Clean wire:** one bounded frame header, typed control messages and raw byte frames with a `u64` offset. It covers what the 26 v1 kinds do, including write-only-if-the-shell-is-idle and supervision of the core.
- **Three kinds of child from the start: terminals, services** ([§3.11](#311-managed-services)) **and stdio agents**, which speak a protocol over pipes instead of drawing a terminal ([§3.14 E](#314-agent-surface)). All three survive a core crash, window close and update. The holder keeps the process and reports facts; the core decides what to do. It refuses any child kind or confinement field it doesn't know ([§3.12](#312-sandbox-seams-issue-625-readiness)).
- **A stdio agent survives a core crash because each side keeps one thing.** Both directions are byte streams with offsets.
  - **Output:** the holder keeps every byte the core hasn't confirmed. When its buffer is full it stops reading and the agent waits. The core stores all it reads before it confirms it: a whole message **together with what it causes and the new offset**, the front of an unfinished one as bytes. A new core confirms its stored offset, and the output goes on from there. A message past the core's limit, newline included, ends that child with a typed error.
  - **Input:** the core stores input with its byte range before sending it. The holder skips what it already accepted, refuses a gap, and goes on writing what it accepted with no core there. Written doesn't mean read. A prompt that waits for another stays in the store.
  - **Ends:** input closed or broken and process ended are separate facts; the exit status may be unknown. The holder notes where the child's own output ends and passes on nothing after it. A request is settled when the process ended and its output has been handled, even if someone else holds the pipe open.
  - **Children** have a key that the core stores before the start. The holder keeps a child's end, or its failed start, until the core has stored the outcome and releases it. Releasing a child that runs kills it. A terminal is hung up first, so that a shell can end its jobs, and killed if it still runs after 5 s.
  - **What a stdio child leaves in its process group ends with it,** however it ended and whether or not a core is there. The holder kills the group before it reaps the first process, because the number is the group's until then. So a plugin's program and a job's script leave nothing running, as in v1. Whoever is to outlive its starter leads a group of its own. A child that a keeper adopted is reaped by the system, and then its number says little. On Linux its pidfd names the group all the same (since 6.9; before, what it left stays). macOS has nothing like it, so there the holder goes by this: no other process gets the number while anybody is in the group, and if one has it, nobody is signalled. What remains there is that a stranger's group is ended if, between the child's end and the moment the holder reads of it, its group emptied, its number was given out anew, and that process led a group and is gone, too. Terminals are hung up, and services have their own rules ([§3.11](#311-managed-services)).
  - **Failed means proven never to have run.** A start that isn't settled after 10 s is killed. If the holder can't be certain that the program never ran, it counts as run, and its end is reported.
  - **A terminal's last output:** when its program has ended, the holder reads on until a read finds nothing, at most 64 KiB, and the output ends there. Linux counts only a part of what a terminal holds (4,095 of 12,288 bytes).
  - **Input that a terminal's program doesn't read** is refused when the holder's buffer for it is full, and the core is told. v1 threw it away after 2 s and wrote that in a log.
- **Only the newest core counts.** The core takes its store's lock, **then** connects and says `HELLO`. The holder looks at the version; then it does what an older attached connection sent, which its core had stored, within a limit of bytes and time, also if its answers have no room; only then it looks whether the place is kept for a successor; then it closes all older ones, those never attached unread, and answers. A refused `HELLO` ends nobody's link.
- **It ends by itself** after 10 s with no core and nothing to keep. A child's end that no core has stored yet is something to keep, but not with kept sessions off: the next holder has another name, so no core takes such a child for one that never ran.
- **At the end of everything,** asked for by a core or by the system, the holder hangs up or tells every child, reads and throws away what they still say, waits a second, kills what is left and waits at most another. The system's word to end wins over an upgrade that runs just then. It is lost only if the new program has started and then fails.
- **What can't be laid to the process that was let in doesn't count.** On macOS the system names nobody once a process is gone, so there that is everything it left unread. Nothing is lost by it: the next core goes on by the offsets. But a core waits for `BYE` before it ends, for up to 5 s, or its goodbye may count as a crash. **Nothing of a core outlives its lock:** the wait is part of its end, so whoever has the lock knows that no older core says anything more, to the holder or to a client.
- **Answers and the children's news take turns on a link,** and a child's turn is at most 16 KiB of each of its streams, so neither many questions nor much output keeps the other waiting without a limit.
- **The holder stands still only while a program is checked:** 2 s at most for a window that asks or a core it starts, 5 s for an upgrade's file check and dry run together. Children only wait at a full buffer meanwhile. A core waits 12 s for its welcome or for an upgrade. **One that begins waits 8 s in all,** for looking, starting, welcome and list; then it serves without a holder, refuses to start programs, and goes on looking.
- **Only the attached core asks for an upgrade,** as the last thing on its link. The request names the new program's file. The core commits nothing until the holder refuses or welcomes it again: commands wait at their links, and no handler does. That time is longer than the holder's limits for sending what is queued and for the dry run together (3 s and 5 s in v1); after it the core attaches again.
- **A core that doesn't read isn't upgraded away.** If what is queued for it isn't taken within those 3 s, the holder refuses the upgrade as `Busy`, and the link and its queue stay, as in v1: a terminal's oldest output leaves the holder as soon as it is queued. The core reads on and asks again.
- **A command is never retried by guesswork.** Its outcome is `running`, `done` with the result, `not_run` or `unknown`. `not_run` needs proof. Every outcome is stored before it is said, and is said the same way each time, but for the power cut below. What can happen twice depends on where the effect is:
  - *Inside the store:* one commit, exactly once.
  - *A program on this machine:* it runs as a child of the holder, which knows how it ended. An effect the core performs itself first commits `started`; cut off after that, it is `unknown`. Before a file is saved, that commit has to last a crash only: the one full flush is the file's, and after a power cut the new epoch makes the request `unknown` anyway.
  - *Another machine or agent:* it gets the request id, and only its own duplicate check prevents a second time. Without one, a lost answer is `unknown`, also when the program that sent it reports failure.
- **The holder keeps a mark of the store,** which it doesn't understand: the core sends its epoch and revision when it has attached, and after every commit before acting on it. If the mark is later than the store, the store was put back: stdio children end, and open, waiting and missing requests are `unknown`. With the holder gone this can't be seen, so three rules cover it:
  - **Synced to the drive first:** every commit after which something leaves that acts outside: a prompt, a job, an answer, a tool's reply, a click in a page. So outside work is never repeated. What only looks (a question to the window, a `git status`) needs no sync, and neither does a save (above).
  - **Not synced:** outcomes and commands that change only the store. A power cut can take back the last of them, also one that was already answered.
  - **A new epoch begins** when the store is opened after a reboot, when it is marked `restored`, and when old request ids are cleaned out. A client asks with the epoch it sent under: its request ids hold it. A missing id from an earlier epoch is `unknown`, never `not_run`, and a command that arrives with one is not started.
  Messages, fields and the order of commits are in `REPORT.md` on `rust/spike-u10` until W1-B has them in `schema/holder-v2.json` (U10).
- **A small frozen core.** A running holder outlives app updates, so the frame's header, `HELLO`, `WELCOME`, `REFUSED` (a code beside its text) and `UPGRADE` (with the file's path) freeze at the first v2 release in `schema/holder-v2.json`. `HELLO` and `UPGRADE` name the oldest and the newest version the core speaks, so an upgrade to a holder it couldn't talk to is refused. Everything else is versioned and may only grow.
- **There is one holder for a runtime folder because of its lock, which is an `flock` on the folder itself,** `<run>/v2`. There is no lock file that somebody could remove, replace or write into. The holder takes it before it has a socket and has it for its whole life, through every upgrade; a keeper that adopts has it then. A new program that is only tried gets the folder without the lock, so one that hangs can't keep it. The core does the same with `<data dir>/v2`, first of all and before anything slow, and an install with `<data dir>/v2/core` while it is at work. One that finds another waits 3 s for it, which may just be ending, and then ends with **exit code 3: there is one already**. Whoever starts them can't see to that, because nobody knows whether a start that was asked for earlier still comes. So a launcher may start one twice; after a 3 it waits for the other one's answer, and starts again if that one is gone by then. systemd does nothing, and says nothing, if it is asked for a start while the unit's last core still ends; so a unit that then stands ended with 0 is started again as well. **A launch waits for the core alone.** It ends what is left of a login that has ended (the core first, then its holder), looks for a core, says so at once if there is one, and starts one if there is none. It starts no holder: the core finds its own, starts one if there is none, and says what is wrong with it. What the system's programs may take for that (4 s) and what a core waits for its holder (8 s) fit into the 15 s of a launch. **Whoever asks for a core gets one,** however many have crashed: a launch clears systemd's limit on starts. That limit is for what starts by itself: systemd's own restarts, and the holder's, whose launch says so (`--again`). Which process it is, only the system says: the peer at the socket. If nobody answers and the lock is held, no process is named.
- **Live upgrades between v2 holders keep the proven sequence** (`src/holder/upgrade.odin`, `keeper.odin`): check the file, dry-run the new image, fork a keeper that holds the descriptors, `execve` in place, hand over, and serve only after `GO`. The pid stays, so sessions stay its children. Never downgrade.
  - Nobody reads the terminals during an upgrade, and macOS throws away the last output of a program that ends while nobody reads for about 0.6 s. With 200 children an upgrade takes about 0.1 s there (longest of 202: 0.16 s; one earlier run, unexplained: 0.59 s). Up to the 5 s that the holder may stand still, that output can be lost, as in v1.
  - **A program's file is never written over in place:** macOS then forgets the signature of the running one and refuses its next upgrade. Each version gets a folder of its own (W2-D, W4-H).
- **`deckhand-core relaunch` carries sessions across a macOS app update.** The app that is updating starts this helper (`src/holder/relaunch.odin`) after swapping the new bundle in. The helper:
  1. listens on `<run>/v2/successor.sock` (0600, in our own 0700 folder) and says it is ready. Only a socket of this user's is replaced there; with anything else in that place it goes on without a secret;
  2. reads the holder's successor secret from stdin, never from argv, the environment, a file or a log;
  3. waits for the old app to exit, then opens the new one;
  4. gives the secret to the first peer that passes **every** check: our user, the pid it claims, the new bundle's executable, and Deckhand's designated requirement. A peer that fails is closed, and the helper keeps waiting;
  5. wipes the secret and removes its socket, at the latest when the secret expires, and exits. If the old app hangs until then, it still waits for its end and opens the new one, without a secret.

  The window's half already exists in `window/crates/deckhand-core-client/src/successor.rs`. The helper isn't in `COMMAND_SPECS`, so the parity file lists each binary's own subcommands too ([§5](#5-feature-parity)).

**Safety rules that carry over**

| Rule | Why (v1 source) |
|---|---|
| After `fork`, check peers with kernel calls only (`csops_audittoken`; `SO_PASSCRED` on Linux) | Security.framework uses XPC and is unsafe after `fork` (`src/trust/code_darwin.odin:11-18`). The keeper's code can only name the `kernel` module, so the compiler enforces it. The framework also leaves threads behind for seconds, and only a process with one thread may fork: the holder has a file's or a peer's signature checked by a short-lived program that it starts |
| A keeper that had to adopt the terminals refuses upgrades and supervision, and ends with its sessions | It may own the only copies (`src/holder/keeper.odin:278-285`, `supervisor.odin:252-255`) |
| The handoff state is versioned, length-checked and refused whole if wrong | Never half-applied (`src/holder/state.odin`) |
| A panic on one connection closes that connection, never the terminals | One bad core must not end sessions |
| **A child whose pidfd can't be opened is never taken for gone.** On `ENOSYS`, a seccomp denial or no free descriptors, the holder polls. For its own children it uses `waitpid`. For adopted ones it checks that the pid exists and that `/proc/<pid>/stat` shows no zombie and the recorded start time. An unreadable `/proc` counts as still running. This covers every kind of child | Without it, an adopted process's exit is never noticed (`src/holder/sys_linux.odin:423-478`; fault test at `src/holder/holder_test.odin:1292-1321`) |
| **On macOS the holder is responsible for itself.** At a cold start it asks the system who is. Only if that is somebody else does it start itself again and decline (`--again`). Under launchd it already is; started directly it isn't | Privacy prompts must name the holder, not Deckhand.app. v1 always did the second start (`src/holder/sys_darwin.odin:260`). An upgrade in place keeps it (`crates/deckhand-holder/tests/responsible.sh`). After a failed upgrade that the keeper adopts, each program counts for itself until that holder ends, as in v1 |

**Children of the core** use `process-wrap` without `pre_exec`. **With kept sessions off there is a holder too,** and the core tells it that nothing is to be kept: every child ends as soon as its core is gone and no successor is expected, and how it ended is there for the next core. No upgrade is taken while one is being ended. So terminals, services and stdio agents run in one way, whatever is set, and there is no `__pty`.

### 3.5 `deckhand-serve` and its network edge

```text
writer thread (sync)                               edge thread (Tokio current_thread)
poll(2): core.sock · holder.sock · wake fd   <-->  axum/hyper: web access   0.0.0.0:7433
owns Core and the terminal emulators               quinn: other machines    UDP
                                                   rustls + yamux: fallback TCP
          bounded queues of Frame { header, Arc<[u8]> }, one inbox per link, one wake fd each way
```

- **The writer only polls.** The edge's links look like any others, and no handler waits on one ([§3.2](#32-the-core)), so a phone on a bad network can't stall the writer. Full queues follow [§3.3](#33-limits). In-process queues with a wake fd, rather than socketpairs, keep terminal bytes zero-copy.
- **The edge is lazy.** Its thread exists only while web access is on, this machine accepts links, or a paired machine is enabled. Otherwise there are no idle threads.
- **The edge holds no policy of its own.** It checks syntax and sizes. Pairing, keys and authority are typed events the core answers, so the simulator covers them.

**Web access** keeps v1's contract (`src/core/web_http.odin`) on library code:

| Rule | Enforcement |
|---|---|
| 8 KiB of headers, 4 KiB of POST body, and **one 10 s deadline from accept for both together** | hyper `max_buf_size(8192)`, its minimum, and `header_read_timeout`; the body is then collected under **what is left of the same deadline**, since hyper's timeout stops at the headers. One request per connection, as in v1. This needs our own accept loop, since `axum::serve` doesn't expose them |
| GET and POST only. `Transfer-Encoding`, a GET with a body, and a POST without `Content-Length` are refused. No CORS headers | Guard layer before routing |
| Every response, errors and 304s included, carries v1's `Content-Security-Policy`, `X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY` and `Referrer-Policy: no-referrer`. The service worker's script also carries `Service-Worker-Allowed` (`src/core/web_http.odin:563-614`) | Outermost layer, so no route can skip it |
| Duplicate `Host`, `Origin`, `Cookie` or `X-Deckhand-Key` refused | Guard layer |
| `Origin` host and port must equal `Host` on every POST and upgrade | Guard layer |
| `/ws` needs the cookie to upgrade **and** the key in the first message; a wrong key closes with 4401 | Core event |
| One binary WebSocket message is exactly one frame; text closes the link | Relay |
| Hashed assets immutable, `index.html` with an ETag, `web/dist` embedded at build time | Static handler. With `DECKHAND_WEB_REQUIRED`, a build without `web/dist` fails |

### 3.6 Machines: SSH to pair, QUIC to work

**Pairing (once)**
1. The user picks a target from `~/.ssh/config`. The hub runs `uname`, verifies the signed core archive for that system (below), copies it into a staging folder and enables linger on Linux, as `src/core/machine_install.odin` does today. If v1 runs there, the switch follows [§4.5](#45-cut-over).
2. Over that same SSH session it runs `deckhand-core-serve pair-hub`. The two sides swap Ed25519 public keys, machine ids, protocol versions, ports and candidate addresses. The user's trusted SSH host key vouches for the exchange.
3. Before SSH closes, the hub tests a direct connection. If none works, it says so and suggests Tailscale or opening the port (D2). There is no SSH fallback.

SSH then runs only when the user clicks **Repair**. The commands are `machine.pair`, `machine.update` (the archive over QUIC, below) and `machine.repair` (over SSH). When `ssh` wants a password, a host key or a second factor, pairing or repairing opens a shell tab on this Mac where the user logs in, as v1's `machine_login` does.

**Updates travel over QUIC as the release's own signed archive, the same way for every system.** `scripts/release.sh` signs `deckhand-core-<version>-linux-x86_64.tar.gz` today but has no Mac equivalent, only the whole app. v2 adds `deckhand-core-<version>-macos-<arch>.tar.gz`, holding `Deckhand Core.app`, with its own `.sig`.
- The hub downloads the archive from the release and pushes it. It never packs up its own installed copy.
- Archives hold plain files and folders only. Of tar's extended headers only `path` and `mtime` are read; any other refuses the archive. So W6-C packs with `tar --no-mac-metadata --no-xattrs` on a Mac and `--format=gnu` on Linux.
- **The remote checks everything itself before unpacking:** Ed25519 signature, name, size, hash, system, architecture, and that the version is newer than its own. Unpacking takes regular files and folders only. A Mac then also checks the `Core.app` against Deckhand's designated requirement.
- A locally built hub has no signed archive, so it never updates a machine over QUIC. It installs only over SSH, when pairing or with **Repair**, by copying its own build as v1 does.

**The live link**

| Concern | Design |
|---|---|
| What is mirrored | Projects, sessions, jobs, notices, **plugins, services and plugin data**, each filtered by the hub's authority and cleaned on arrival ([§3.10](#310-plugins)) |
| Identity | Mutual TLS 1.3 with each side pinned to one Ed25519 key. No certificate authority. No 0-RTT, because replayed data could repeat a command |
| Exposure | The listener runs only while *Allow other machines to connect* is on (off by default). Removing a machine deletes its key and drops its link |
| Streams | High-priority control (commands, results, keystrokes, heartbeats) · a zstd `view.*` stream · **one stream per attached terminal** with its own flow control · one per forwarded page or port |
| Order across streams | Every result names the view revision it needs, and the hub holds it until that revision is applied (below) |
| Forwarded ports | The stream's header is one `port: u16` and nothing else. The remote dials `127.0.0.1:<port>` only (below) |
| Failure detection | Heartbeat every second while a viewer is attached: *stale* at 3 s, *reconnecting* by 5 s. With no viewer it slows to 15 s to save battery |
| Network change | QUIC migration carries the connection when the **hub's** address changes. A server can't migrate, so if the **remote's** address changes, the hub redials its known addresses |
| Sleep or a long gap | **Resume.** Commands and input carry sequence numbers and terminals carry byte offsets, so the remote replays what was missed or sends a snapshot. Nothing runs or types twice, and the UI keeps the last picture |
| UDP blocked | TLS over TCP with `yamux`, same keys and messages. One lost packet can then stall every stream, so the hub keeps retrying QUIC |

- **Dead-peer detection and migration pull against each other.** At 3–5 s the core marks the link stale and starts a parallel redial, but QUIC's own idle timeout stays at 30 s. Whichever path answers first wins, and an epoch number shuts out the other.
- **A result never overtakes the state it describes.** QUIC orders bytes within one stream only, so a stalled `view.*` stream could let a result arrive over old state. v1 promises the mirror before the result (`docs/PROTOCOL.md`, *Working on another machine*).
  - Every `result` and `finished` carries `view_rev`: the core's epoch and the last revision given to that link's view stream when the turn committed. A turn that changed nothing for the link repeats the current one.
  - **A result may name something already gone.** `created: 7` can arrive with a newer view that no longer has 7. Clients accept that.
  - The hub delivers it only after applying the view stream **up to that revision**. A `view.full` at or past it counts.
  - **Resume keeps the rule.** Unconfirmed results are replayed with their original `view_rev` and wait again. After a core restart, the new epoch's `view.full` satisfies older ones.
  - The view stream never waits for control, so this can't deadlock. Held results count against the link's bound, and a dead link ends them as `machine_offline`. TCP fallback follows the same rule. One Unix socket or WebSocket is already in order.
- **Forwarded ports can't become a way into the network.** The header can't express a host name or address, and port 0 is refused. The hub's listener is on its own loopback too. Only `Caller::User` in the hub's own window may open one, never a browser, agent, plugin or another hub. At most 16 run at once, v1's `PAGE_FORWARDS_MAX`, and each ends when its tab closes, the link drops or the machine is removed.
- **Resume, ordering and de-duplication are plain synchronous code** in `deckhand-core/src/machines/`, so `World` tests them. The edge only maps channels to streams.
- **Every viewer is a peer.** The local window, each browser and each hub have their own slot, selection, focus and subscriptions. *Take back*, `hub.taken` and `Viewed_From` disappear. The viewer that last typed in or focused a terminal sets its columns and rows; the others scale or scroll (D3).
- **This machine's native window is the only tab host.** An agent, the CLI, a job, a plugin or the core itself may cause a window request: `browser_*`, `app_*`, `Mod_UI_Prompt`, `Window_Unsaved_Files`, `Open_Url` and the rest of `Window_Op`. It always goes to the local native window's link, never to a browser or a hub, however many are attached. With no such window it fails at once with `no_window`, or `browser_not_here` for browser commands, as `src/core/tabhost_route.odin` does today (`tab_host_up`). What a browser or hub user does on their own screen, such as opening a link they clicked, is that client's own job.
- **Ids are structured:** `{ machine_id, id }`, with `machine_id` left out for this machine. The type system replaces v1's bit-packing and its overflow proof.
- **Remote text stays untrusted:** cleaned and bounded, with snapshots as VT replay only (`src/core/machine_route.odin`, `machine_mirror.odin`).
- **A hub never drives a third machine** through a remote, and never acts above its user's authority.
- **An agent's command travels as the agent's, never as the user's.** Its `.Agent` envelope carries `{ role, capabilities, scope }` as the hub worked them out. The remote applies its own policy on top, so the result is the narrower of the two, also for an agent started there. An envelope it can't read is refused.
- **Version skew between v2 machines:** the hello compares protocol versions. A mismatch shows "Update <machine>" with one click.
- **An accepting machine keeps its core running**, because no SSH login starts it any more: a login agent on macOS, an enabled user unit with linger on Linux. On a Mac, pairing asks the user to turn on *Start at login* (D9). If they don't, the machine is reachable only while Deckhand runs there, and both sides say so.

### 3.7 One protocol
`deckhand-protocol` is the only definition. `schemars` and `ts-rs` generate the schema and `*.gen.ts`, and `deckhand-gen` generates what agents see: CLI commands and help, tool schemas, skills and docs ([§3.14 B](#314-agent-surface)). CI fails on a diff.

- **One stream.** `view.subscribe { views }` honours its filter; today's core ignores it. `view.*` gains the five things only `state.subscribe` gave the web client (projects, sessions, `files.checkouts`, confirmations, `web.new`), one `mirror` selector for hubs, and one `chat` section for agents on a stdio channel ([§3.14 E](#314-agent-surface)).
- **One agent family over one `Harness` trait.** Pi, Claude Code, Codex, Antigravity and Copilot each have an adapter of their own, and `AcpHarness` covers other agents that speak ACP. An adapter implements launch, resume, prompt, status, context use, compaction, quota outcomes, accounts, install and reload ([§3.14](#314-agent-surface)). What one can't do is a declared capability, not a special command.

| v2 | Replaces, for example |
|---|---|
| `action_item.{set,withdraw,list,answer}` | `action_items.set`, `action_item_answer`, and the list that Pi's `action_item` tool kept itself |
| `agent.start`, `agent.resume`, `agent.stop`, `agent.restart`, `agent.reload` | `new_claude_tab`, `pi_tab_open`, `claude_resume`, `restart_session`, `pi_reload`. `pi_restart` and `claude_restart` took only a tab whose agent had ended and asked nobody: they are `agent.resume` |
| `agent.send`, `agent.reply`, `agent.status`, `agent.rename`, `agent.held` | `pi_prompt`, `claude_prompt`, `peer_send`, `peer_ask`, `peer_reply`, `pi_rename`, `claude_rename`, `claude_held` |
| `wait` | `pi_wait_idle`, `claude_wait_idle`, `peer_wait`. Waiting for a page to load stays `browser.wait`, since it isn't work that finishes |
| `ask_user` | The question tools of Pi packages, which the core saw only as an open dialog |
| `agent.account.{add,rename,remove,set_default}` | `add_claude_account`, `add_antigravity_account` and their siblings |
| `agent.install`, `agent.configure` | `harness_install`, `install_agy`, `set_claude_default_flags`, `set_harness_flags`, `set_harness_model` |
| `folder.set` | `set_folder`, `set_home_dir` |

- **One name in three spellings.** The command `browser.read` is `deckhand browser read` in the CLI and would be `browser_read` as a tool. No surface invents a name.
- **Typed errors:** every refusal has a code, a sentence and, for agents, a **next step**: what to try, whom to ask, or to stop. Clients match the code. The next step is part of the code's definition, so it replaces v1's hand-written hints (`browser_hint` and `app_hint` in `tools/deckhand-cli/format.odin`). It names commands by type and is printed the way the caller would type them. **A refusal that a setting could lift also names it:** `{ code, capability, scope_needed, setting }`. The agent can then say "allow *App tabs* for *Linked projects*", and the window can offer the button. The setting id comes from the policy table, so it can't point at nothing. A trust-root refusal names no setting and says only the user can do it.
- **No aliases for commands or tools.** `docs/PROTOCOL.md` gets a table of old and new names. Agents' tool **arguments** get one small fixed set at the edge ([§3.14 B](#314-agent-surface)). `PI_KIT_NOTES_DIR` stays, because users' own skills and notes read it.

### 3.8 CLI and plugin host
- **`deckhand-client` is their one way to the core:** connect, hello, ask, wait, take up a lost link, hear events. It holds the client's side of the promises at the head of `deckhand-protocol`'s `message.rs`, so no program of ours has rules of its own for that. It speaks frames like every other client, blocks, and has no threads. Whoever calls it gives a moment until which it may take, and hears of each command how it ended or what is known of it; it never sends one twice. Its tests run against the core's real engine over a real socket: `deckhand-bridge`, an example of the crate, puts `deckhand-sim stand-in` behind one, also for the CLI's and Pi's tests.
- **`deckhand-cli` is the default agent interface** ([§3.14 C](#314-agent-surface)) and also covers hooks, the MCP server and the status line. Its commands, flags and help come from the catalogue, linked in as constant data. It stays small and instant: no SQLite, no JS engine, no Tokio, no schema library. It alone is built with the `release-cli` profile, so with `panic = "abort"`; the core and holder keep unwinding, which §3.2 and §3.4 rely on ([§3.1](#31-two-workspaces-16-crates)).
- **`deckhand do`** runs the sibling `deckhand-plugin-host do`, so the CLI carries no JS engine. **Its script never gets more than its caller has.** In v1 the caller names the script's capabilities itself (`conn_line`, `src/core/socket.odin`), so a restricted Atlas could widen its own rights. In v2 they are what was asked for *and* what the caller may do, within the caller's scope: `--cap display` alone can post a notice and can't read. One JSON object comes of it whatever happens, and if the answer to a command stays away, that says that nobody can tell whether it was done. Its flags are the catalogue's; v1's three other spellings are refused with today's. Linux installs must therefore include the plugin host, which v1 leaves out (`src/core/launch_linux.odin:240-251`).
  - **Notices, bars and styles are for scripts and agents, too** (`notice.post`, `plugin.bar_*`, `plugin.style_*`), on their own machine: v1's `do` could show them, whoever ran it. **Each shows only its own:** each plugin, each agent, and all scripts together. Nobody changes or removes another's. An agent's bars and styles go when it does; what it put into the bell stays until the user has read it, and only they are shown it then. An action and a prompt (`plugin.register_action`, `plugin.prompt`) stay the plugins' alone. **Both may propose rules for a harness, too** (`agent.rule.set`, `agent.rule.remove`, with `--cap harness_rules`): below Free one waits for the user, whoever proposed it, and it outlasts its agent. None of this is for a job's agent, as in v1.
- **`deckhand-plugin-host`** runs approved workers for the core, a script for `deckhand do`, and `check FILE`, which says whether a worker parses and runs none of it. Plugins always run in this separate process and never get a JIT.
  - **Standard input is the one pipe between it and the core.** The settings come first (`HostSettings` in `deckhand-protocol`: a length, then JSON with each worker's token, package hash, source, events, actions and budget), then nothing more. It stays open for as long as the core lives, and its end is the host's end, at once, whatever the host is doing. So the core gives nobody else that pipe. It replaces `--config-fd` and `--keepalive-fd`.
  - **Each worker has a thread, an engine and a link of its own**, so one that hangs holds up no other. It begins to listen before it is loaded and misses nothing.
  - **Only the core counts failures.** The host reports each run that failed, and the first that goes well after that (`plugin.report`). A worker whose report isn't taken ends. A run in which the core gave no answer (the link was lost, or it took too long) says nothing about the worker: it is logged, and not reported. A worker that gets none while it loads ends without a report. So whoever ended like that didn't fail, and the core decides whether it is started again. After the third the core ends the worker's link before it answers.
  - **A worker that ran out of memory** is loaded again from the same source on the same link, and what waited for the old engine is told to nobody.
  - **A command that the user is asked about first** fails at once with the code `needs_confirmation`. The question stays with the user, and what they agree to is done, also when the script or the worker has ended.

### 3.9 Performance rules
1. **Incremental views.** The model is made of tables, and each counts its changes and notes who reads it. So the engine knows what a view was built from, and builds only those again of which something moved; nobody writes a list of it. In `World`, every delta-built view must equal a fresh projection.
2. **Zero-copy terminals.** One `Arc<[u8]>` goes from the holder socket to the emulator to each viewer.
3. **Fair turns.** A round-robin byte budget per turn covers **all** terminals. v1 allows 4 MiB *per terminal*, so one flood can starve the rest.
4. **Lean hooks.** Agents run the CLI on every hook, so its start-up time is a release gate.
5. **Know the size.** 19.6 MB of v1's 35.4 MB core is constant data, nearly all of it grammar tables (U1, [§9](#already-answered)).

### 3.10 Plugins
The layout and features are those of the GPUI plan's §3, standardised on **plugins** everywhere (D8). **Personal customisation** in `<data dir>/ui/` (settings, keys, themes, layouts, your own panels) is yours and reloads live. A **plugin** in `<data dir>/plugins/<id>/` is a package that must be approved:

| Part | Purpose |
|---|---|
| `plugin.toml` | Metadata, capabilities, `[[actions]]`, `[[events]]`, `[[panes]]`, `[[link_handlers]]`, and new in v2 `[[services]]` |
| `ui/main.js` | Panels and panes, in its own QuickJS context inside the GPUI window |
| `worker/main.js` | Logic without a window, in `deckhand-plugin-host`; also on Linux |

**A. Whole-package trust**
- **The hash covers every file** in the package: sorted paths, lengths, executable bits and contents. That includes `plugin.toml`, all of `ui/` and `worker/`, `[[services]]` specs, and any script or server the package carries. Symlinks and special files are refused.
- **There are two kinds of approval, stored apart. Neither implies the other**, even for the same hash:

| Record | Made by reviewing | Allows |
|---|---|---|
| `LocalApproved { id, hash, capabilities }` | A plugin installed on this machine | Its UI, worker, `exec` and services, here |
| `RemoteUiApproved { hash }` | A plugin that runs on another machine | **Drawing its UI here, for that machine's plugin.** Never a local `worker/main.js`, `exec` or `[[services]]` |

- **Local approval copies the package** to `<data dir>/v2/packages/<id>/<hash>/`, read-only. The UI, worker and services all run from that copy. Editing the original only creates a candidate waiting for review, and **revert** points back to the previous copy.
- **Packages don't hold data.** A plugin writes to its store or to `<data dir>/plugin-data/<id>/`, so running it never changes its hash.
- **The core serves UI bytes** in `plugins.ui_bundle` over `core.sock`, keyed by package hash, each file with its SHA-256. It holds the `LocalApproved` and the `RemoteUiApproved` bundles, marked as such. The window never loads a plugin from disk.
- **Limit of the promise:** a program outside the package, such as Homebrew's `node`, is approved by its resolved path, not its contents. The approval card says so. None of this defends against another process already running as the user.

**B. Authority**
- **A plugin UI has one verb, `PluginAction`.** The core runs it under that plugin's own `.Plugin` token and capabilities. It can never send a user command.
- **The window says who is asking; the plugin can't.** Each UI context is created with a fixed `(Option<MachineId>, PluginId, Hash)`, and the host stamps it on every `PluginAction`, store writes included. The JavaScript API has no parameter for any of the three. The core then checks that this machine's plugin has that hash `LocalApproved`, or that the remote's has it `RemoteUiApproved`. A remote plugin's panel therefore can't act on this Mac, or on a third machine.
- **Capabilities are a bitset checked in one place:** v1's nine plus `service`. A command with no mapping is refused.
- **`exec` and `service` always need approval** of the exact version, on every safety-dial setting.
- **Three strikes** (errors, overruns or crashes in a row) quarantine the plugin: token revoked, worker and services stopped, user told.

**C. `plugin.store`: reactive plugin state**
- Each plugin gets a **namespaced JSON key-value store** in the core's SQLite. The namespace comes from the caller's token, never from an argument.
- **A write streams a `view.delta` for `plugins.<id>.data`**, changed keys only, to the window and `web/`. There it feeds that plugin's Zustand store and no other's. This replaces how v1 fills its fixed tables, bars and Markdown boxes. **What a plugin may show outside its own panel stays** ([§5.2](#52-core-domains)): bars, row and file styles, palette actions, and questions to the user. They are fixed shapes that Deckhand draws, so they get a view field of their own, `plugins.<id>.shown`, which W4-I fills and W1-A types.
- The worker writes directly. A UI writes through a built-in `PluginAction`, so a plugin without a worker still works.
- **Works with no window.** A plugin that declares `background = true` keeps the core running. v1's core exits after 10 idle minutes and takes the workers with it (`CORE_IDLE_EXIT`, `src/core/core_loop.odin`).
- **Agents never see it.** Plugin data is left out of `get_state`, events, MCP, the command log and the memory index. An agent with a shell can still read files on disk, so this blocks injection through Deckhand, not file access.
- **Limits:** quotas per value and per plugin, and coalesced deltas. A full store refuses the write with a typed error.
- **Versions:** approving a new version snapshots the store, and revert offers *keep data* or *restore the snapshot*. Removing a plugin asks before deleting its data.

**D. An SDK that can't drift**
- `ts-rs` generates `deckhand.d.ts` from the same Rust types the core uses: views, events, `PluginAction`, the store, capabilities and the `plugin.toml` schema. The window generates `gpui-kit.d.ts` and `deckhand-ui.d.ts`.
- CI fails if the committed file differs, and runs `tsc --noEmit` on every bundled example.

**E. Plugins on other machines**
- A remote's plugins, services and `plugins.<id>.data` arrive on the mirror stream as `{ machine_id, id }` and show under that machine's name.
- **A remote can't send UI code to run.** The Mac draws a remote plugin's panel only if that **exact package hash** is `RemoteUiApproved` on the Mac. Otherwise it shows a plain card with status and services.
- ***Review* fetches the package within fixed bounds:** total bytes, bytes per file and file count, in `limits.rs`. They are checked against the file list before the first byte and again while it arrives. The Mac verifies the hash, asks for approval of the UI only, and keeps just `plugin.toml`, `ui/` and the list of file hashes. So there is no worker or service on disk to start by mistake.
- **An action travels in its own `.Plugin` envelope:** `{ plugin_id, package_hash, action, args }`. It never uses v1's `on_behalf` form, which would run it as the user (`src/core/machine_route.odin:8-12`). The remote core checks that the plugin is active, not quarantined and running exactly `package_hash`, then runs the action as `Caller::Plugin(plugin_id)` under that machine's rules. Anything else gets a typed refusal.
- Data is size-limited, and Deckhand's own cards show it as cleaned plain text.

### 3.11 Managed services
A service is a long-running program that Deckhand starts, watches and restarts, like a small systemd. The design follows `docs/plans/mods-and-services.md` §4 and drops the workarounds that plan needed to avoid changing the holder.

**Who does what**

| Holder v2: keeps the process | Core: decides |
|---|---|
| Starts it with no terminal, in its own process group, holding its `run.lock`, with output going straight to `logs/current.log` | Specs, approval, start and restart policy |
| Keeps it across core crashes and in-place upgrades: same pid, no gap in the log | Health checks, backoff, crash-loop detection |
| Reports exits and lists what it holds, by service id, pid and start time | Log rotation and streaming, ports, status, commands |

- **Native service children** replace v1's `svc-run` wrapper and its hidden terminal; v2 has no `svc-run`. **The holder does that setup itself**, between its single-threaded `fork` and `execve`. It opens `current.log` for append without following links, takes `run.lock` with `LOCK_EX | LOCK_NB` and keeps it at fd 100. Then it reads stdin from `/dev/null`, raises the open-file limit and writes the start line. If the lock is taken, the start is refused as *already running*.
- **Who belongs to a service is decided as in v1** (`svc_may_run`, `svc_group_ours` in `src/core/services_run.odin:578-642`), because neither the lock nor the pid is enough alone. A program can close the lock's descriptor and live on, and a daemon can leave a child holding the lock after its first process has gone.
  - **No second start** while the recorded first process lives (same pid and start time) **or** anything holds the inherited run lock.
  - **Only these are signalled:** the group of a first process that still checks out, and processes that hold the lock themselves.
  - **In doubt it is *away*:** neither started nor signalled.
- Your services use the same `<data dir>/services/<name>/run.lock` as v1, so a copy that outlived v1 blocks a second start too.
- **If the holder itself dies**, a service without a terminal gets no hangup and may live on. The next core finds it by its run lock, stops it and starts it again by policy.
- **Policy pauses while no core runs.** The process keeps running, but an exit isn't acted on until the holder's supervisor has a core back.

**Spec:** command, folder, environment names to pass, ports, `tcp:` health check, `restart` (`always`, `on-failure`, `never`), `start` (`login`, `deckhand`, `manual`) and an `open` address.

**Owners:** you (`<data dir>/services/<name>/service.toml`), or a plugin (`[[services]]`). Every start checks the approved hash; an edited spec waits for review while the approved one keeps running. A plugin's services stop when it is disabled, quarantined or reverted. Services that agents declare in a project (phase P4) aren't in this release; the owner type leaves room for them.

| Event | A running service |
|---|---|
| Window closed, core crash, Deckhand update | Keeps running, same pid |
| It crashes | Restarted with backoff of 1 s up to 5 min. Five failed starts in 10 min stop it and ring the bell |
| *Stop All Sessions* | Stops, and starts again by policy with the next core |
| Logout or reboot | Ends. With *Start at login* on, a **login agent** starts the core, which starts `login` services. The switch is off until the user turns it on (D9) |
| Holder not answering | Shown as *away*. Never started twice |

**From another Mac:** a hub can list, start, stop and restart a remote's services as its user. v1 refuses all of these from a hub. The user can also approve a remote's plugins and services and read their logs there, only in this Mac's own window, which names the machine (D10). Browsers, phones, agents, plugins and jobs are refused, as in v1.

### 3.12 Sandbox seams (issue #625 readiness)
Sandboxed agents are a later project. Nine small seams go in now, because each sits in a type, wire format or launch path that would be costly to change after release. In this release everything runs as `Placement::Host`, and a sandbox request gets a typed refusal.

| # | Crate | Seam | Rule from day one | Lane |
|---:|---|---|---|---|
| 1 | `deckhand-protocol` | `Placement { Host, Sandbox(SandboxId) }` on every session, tab, subagent, job and service | Always present and stored, never assumed. Imported v1 items are `Host` | W1-A |
| 2 | `deckhand-protocol` | Separate `HostPath` and `GuestPath` newtypes | No implicit conversion between them | W1-A |
| 3 | `deckhand-protocol` | `Caller::Sandboxed { sandbox, session }` in the authority table | Fail-closed: denied unless a row allows it, and no row does yet | W1-A |
| 4 | `deckhand-protocol` | `SandboxProfile` → `ResolvedSandbox`: canonical, hashed, versioned | Unknown fields and versions are refused | W1-A |
| 5 | `deckhand-core` | Pure `CapSet::is_subset_of`, `Isolation`, `PolicySnapshot` and `decide` | A child's capabilities never exceed its parent's, proved in Z3 | W2-A |
| 6 | `deckhand-core` | One `LaunchPlan { spec, role, placement, speaks }` for every spawn. What its agent may isn't in it: `policy` says that when it starts, and again when it runs | Only the `launch` domain turns a plan into a holder request, and only it makes what a worker may run | W2-A builds it; W2-E and every Wave 3–4 domain use it |
| 7 | `deckhand-holder-wire` | Extensible child kinds: `Pty`, `Service`, `Stdio`, and a reserved number for `SandboxHelper` | An unknown or reserved kind, or an unknown confinement field, is **refused, never ignored** | W1-B; enforced in W2-B |
| 8 | `deckhand-serve` | Links run over any `ByteStream`, not only Unix sockets | A new stream type is refused until the hello matrix has a row for it | W2-D |
| 9 | `deckhand-files` | One hardened `git` launcher and one copy-out helper | See below | W1-C; used by W3-A |

```rust
// deckhand-core: pure and sync
pub struct LaunchPlan { spec: SpawnSpec, placement: Placement, caps: CapSet }
pub enum Isolation { None, OsPolicy, SharedKernel, OwnKernel }
pub struct PolicySnapshot { sandbox: SandboxId, epoch: u64, rules: Arc<[Rule]> }   // immutable
pub fn decide(p: &PolicySnapshot, req: &RequestHead) -> Decision;
```

- **Policy stays in the core; bytes stay on the edge.** The core publishes a snapshot, and a changed rule is a new epoch. A later broker on the Tokio edge can call `decide` without waiting for the writer thread.
- **Why the holder rule can't wait:** a running holder outlives app updates. One that ignored a confinement field it didn't know would start the program unconfined.
- **`ByteStream` carries bytes only,** so `AF_VSOCK` or `yamux` over stdio can be added later. Peer credentials and fd passing stay on Unix sockets.
- **The `git` launcher** always passes a trusted `--git-dir` and `--work-tree`, which Deckhand records when a host project or worktree is added. It never discovers a repository inside an untrusted or guest-writable folder, submodules included, and refuses a git dir that a guest can write. It keeps v1's flags on every run: no hooks, no `core.fsmonitor`, no optional locks (`src/core/changes_run.odin:224`). This protects the Changes view from a planted `core.fsmonitor` or a `--separate-git-dir` redirect.
- **The copy-out helper** never follows a symlink, takes regular files only, and has size and count limits. It is ready for `/artifacts`.

**First consumer: read-only sessions.** Until #706, reviewers and researchers were read-only because a parser read each shell command (`integrations/pi/lib/guardrails.ts`). It couldn't see variables or what a program does. It wrongly refused 1,052 of 1,336 recorded commands (79%), and it wasn't a real boundary either. **Since #706 (merged 2026-12-22), v1 confines Pi's `bash` with the OS** (`integrations/pi/lib/confine.ts`): `sandbox-exec` on macOS and `bwrap` on Linux, with writes only in the scratch folder. It guards against mistakes, not hostile code. The parser still runs in front of it, because the OS limits files and not the network: it refuses `git push`, `ssh`, `scp`, remote `rsync` and `sudo` (`integrations/pi/lib/shell-scanner.ts:44-48`). It also judges local writes where neither OS tool works, and all of Antigravity's own commands (issue #707).
- **The boundary moves to the OS.** Every shell command of a read-only agent runs from a `LaunchPlan` whose profile makes the project read-only and leaves only the scratch folder writable. It may still connect to `core.sock`, so the `deckhand` CLI works there under that agent's own token. The agent process stays outside it, since it writes its own transcript. The parser's rules for local writes are then deleted. **Its rules for commands that act elsewhere stay** until #625 limits the network.
- **Moving that into the core is the first driver built on these seams**, and the smallest useful piece of #625. It comes after v2, like every driver, and covers all five harnesses. In v2, W1-A proves that `SandboxProfile` can express it.
- **Until then (W5-D)** v2 keeps #706's confinement as it is, in Pi's TypeScript, with its tests (`integrations/pi/test/confine.test.ts`). A confined agent has no `write` or `edit` tool, and must still reach `core.sock`.
- **A regression corpus guards both.** #706 already has a cleaned one (`integrations/pi/test/fixtures/scratch-commands.json`). W0-D copies it to `tests/readonly-corpus/` and extends it under these rules. Collecting more private commands needs the user's permission again.
  1. Host names, paths, project names and ids are replaced and the shape of the command is kept, because the recordings are private.
  2. Each row has a hand-checked verdict: *reads only*, *writes scratch*, *writes elsewhere*, *acts on another machine* or *invalid shell*.
  3. Deliberate repository writes are added, since the recordings hold almost none.
  4. **Each row has two expected answers,** confined by the OS and judged by the parser alone, because the parser must refuse some harmless commands. Confined, a row that should run may never be refused. In both, a write outside scratch or an act elsewhere may never pass.
  5. New false refusals are added as they are found. The same rows later test the OS profile, by running them in a throwaway repository.

**Left to issue #625:** sandbox drivers (Seatbelt, `bubblewrap`, OCI, `libkrun`), network and LLM brokers, the guest shim, `/artifacts` itself, and all sandbox UI. Expect that work to add core code; the seams are there to avoid a model or wire redesign.

### 3.13 Configurable agent policy & scope
In v1, what a tab agent (`Panel`) or Atlas (`Control`) could do to Deckhand and app/engine tabs (like Keel) was split across hardcoded `Command_Who` enums (`src/core/command_table.odin:10-21`) and a coarse 3-level dial whose confirmation rules applied only to `.Control` (`src/core/safety_dial.odin:146-148`). v2 replaces those scattered walls with a **two-layer policy** configurable in Settings:

1. **Immutable trust root (`Caller::UserHere` only, proved in Z3):** Changing permission or scope settings, pairing machines or browsers, approving plugins or service specs, weakening sandbox profiles, copying control tokens, and self-updating. No preset or setting can ever delegate these to an agent.
2. **User-configurable agent policy (global default + per-project override + per-role: `Atlas`, `TabAgent`, `Job`):** `Sandboxed` exists in the schema only. It is fixed to *deny everything* and doesn't show in Settings until #625.
   - **Settings shows three choices for each role.** *Preset:* `Strict`, `Balanced` or `Free`. *Reach:* how far from its own session an agent may go. *Control:* what it may handle there: its own work, the whole workspace, or Deckhand itself. `Custom` opens two lists: **areas** (the capability matrix) say what it may work in, and **changes** (acts) say which kinds need a yes in any area. The strictest that applies counts.
   - **No two of these can be one.** Reading a file and deleting it are one area and two kinds of change, which v1 set apart. An agent may message an agent in another project without being allowed to close the user's tabs there. The preset's level also stays beside changed lists, for the rules that no list loosens: jobs that can do more than their author, Atlas on `Strict`, and saved grants.
   - **A refusal names every setting it takes to lift it.** If the agent that started this one gave it less, the refusal says that and names no setting. What a browser may ask for but not agree to waits for the window.
   - **Areas (`Deny` / `Ask` / `Allow` for each):**
     - **App / Engine tabs (e.g. Keel):** `new_app_tab`, `app_call`, `app_input`, `app_screenshot`, `app_events`. Opening a program that no list declares also needs an unconfined shell ([§3.15](#315-project-apps))
     - **Deckhand workspace control:** `read_state`, open/focus/split/close tabs & panes, shells, `send_text`, `restart_session`, `desk_show`
     - **Browser automation:** `browser_open`, `browser_read`, `browser_act`, `browser_comments`
     - **Multi-agent / peer control:** `peer` messaging, `pi_tab_*`, `pi_prompt`
     - **Files, Git, Memory, Library, Jobs, Services**
   - **Reach, in order:** `OwnSession` ⊂ `SameProject` ⊂ `LinkedProjects` ⊂ `AllLocal` ⊂ `PairedMachines`.
   - **Monotonicity (proved in Z3):** whatever an agent starts gets at most that agent's effective capabilities and scope, and a confined agent starts only confined ones (`child_caps ⊆ parent_caps`, `child_scope ≤ parent_scope`, `confined(parent) ⇒ confined(child)`). This covers subagents, **new agent tabs**, agents on a paired machine, and jobs it runs. They can narrow, never widen.

**Rules that the matrix can't loosen**
- **Jobs that can do more than their author.** A job with a script, `script_env` or `access: full` runs outside any agent's limits. So creating or changing one asks the user, except on `Free` (D19). A read-only or confined agent can neither write one nor run one, and a job still can't create jobs.
- **Talking to other agents keeps v1's limits** (`src/core/peer_pi.odin:14-21`, `src/core/peer_mail.odin:10-26`): a tab that an agent opened can't open more; once the user has typed in such a tab, only the user closes it; agents of the same harness on different accounts don't see each other; a muted tab is left alone; and on `Strict`, no agent can message Atlas.
- **Saved grants** (`src/core/delegation.odin`: "this agent may edit this skill without asking") stay, with their undo groups and their automatic pause after repeated undos. **The matrix decides first.** `Deny` and `Strict` always win, and a grant only answers an `Ask`.
- **For an agent, an `Ask` about something in the library is a proposal** that waits in the user's Inbox for as long as it takes, also after the agent and the core are gone, as in v1. Every other `Ask` is a question that goes with whoever asked. What is stored is the whole command, and approving it does just that or nothing. Checking a skill's commands stays a question, since nobody wants that answer days later.

**Standing approvals.** "Merge and push without asking" lives only in conversation text today, so it is lost at compaction or in a new session. v2 stores it per project as `{ text, scope, granted_at }`.
- Only the user in the window can add or change one. Settings lists them, and one click revokes one.
- Every session in that project gets the current list when it starts and after a compaction.
- An approval never widens the matrix above and never reaches the trust root. Deckhand doesn't gate `git push` itself, so for such things it is a stored instruction, not enforcement, and Settings says so.

**What v1's confirmation settings become.** v1 has a mode for each kind of caller (`Script`, `Control`, `Panel`) and class of command. `ask` stays `Ask`. `auto` and `trusted` both become `Allow`: a `trusted` caller confirms itself with its own token, so the user is never asked in v1 either. A script keeps its own rows, with v1's default `Ask`, but for changing files outside its project: that is `Allow`, because v1 asked only Atlas and jobs about it, so what stood there for scripts decided nothing. No imported setting may allow more than it did in v1, for any caller, class and preset.

The settings commands themselves stay in the trust root (`UserHere`). Changing a capability or scope takes effect on the next committed turn and is recorded in the ledger.

### 3.14 Agent surface
This is how agents use Deckhand, and what Deckhand says about them. In short (D14): **one typed API, the CLI first, a few native tools, one adapter per harness, and evals with real agents.** An eval failure stops a release (D17).

In v1 each feature brought its own tools, ids and inbox. The audit of 1.24 million tool calls found these costs:

| What was measured | Cause in v1 |
|---|---|
| 1,859 waits answered "Nothing to wait for". 93% of the empty `bg_wait`s came within a second of the finished task's own notice | The shell extension holds the notice until the wait returns, and the wait reports only running tasks |
| 3,643 "needs attention" notices, 3,077 only because a shell command had been open 240 s. 94% were sent twice | A timer, not evidence, and two delivery paths |
| 77 of 144 "is now idle" notices listed work still running | Then only subagents held back *idle*. Since #706 shell commands do too, still matched by a string prefix (`pi_has_work_blocker`, `src/core/peer_pi.odin`) |
| 58 of 76 "unavailable child tools" failures held a finished result | A missing tool fails the whole run |
| `desk_state` replies average 44 KB, 429 KB at most. `app_call` hit its 50 KB cap 43 times, 39 of them on `tab.describe` | Whole dumps |
| `panel.set` is 80% of the core's command log | Panels resend every row |
| A tab is `tab_id`, `tabId` or `tab`, depending on the tool. All 30 validation errors on Deckhand's own tools came from Antigravity | Tools written by hand |
| 253 "No such tool" errors, all through claude-bridge: the model left out the `mcp__custom-tools__` prefix or invented a name | Tool names change with the harness, and texts name them in one form only |
| 93 bridged tools overran Antigravity's budget, and `subagent`, `todo`, `ask_user` and `intercom` silently disappeared | Every feature is a tool with an always-loaded schema |

**A. `Activity`: one per agent**

```rust
pub struct Activity { agent: AgentId, harness: HarnessId, tasks: Vec<Task>, facts: Facts }  // fields private; who started it, the core's record of it says

pub enum ActivityState {                       // computed by state(), never stored or set
    Working,
    WaitingOnBackground { what: NonEmpty<TaskId> },
    NeedsUser { ask: RequestId },
    Parked { why: Quota, until: Option<Wall> },
    Idle,
    Unknown { since: Wall },                   // its reporter is gone or silent: claim nothing
    Exited { outcome: Outcome },
}
pub enum Outcome { Done { warnings: Vec<Warning> }, Failed { code: ErrorCode }, Stopped { by: Caller }, Lost }
```

- **Everything reports in; nothing else decides.** Pi, Claude Code, Codex, Antigravity and Copilot send facts through one `activity::report`: a turn began, a task started, output arrived, a process ended. No integration sends a state, and no reader works one out for itself.
- **`Idle` can't be claimed while owned work runs.** `state()` returns it only when no held task is left. A task is *held* if it is work that will wake its agent when it ends or matches: a shell command, a CI watch, a subagent. Two kinds are listed but hold nothing: a dev server, declared detached when it starts, and a **timer**, which only starts a turn later. Neither is ever checked for a stall.
- **When several states fit, the first of these wins:** `Exited`, `Unknown`, `NeedsUser`, `Parked`, `Working`, `WaitingOnBackground`, `Idle`. An agent that asks a question while a subagent runs therefore shows as needing you.
- **A run with a valid result is `Done`**, with warnings if a tool was missing or the process exited badly afterwards. Only a run without one can be `Failed`.
- **Tools are checked before launch.** A missing required tool refuses the start by name, and a missing optional one is a warning.
- **A lost reporter means `Unknown`**, never *idle* or *stopped*. Claude Code and Copilot report through short hooks, so there is no link to lose. They are `Unknown` until their first hook arrives, and again when a hook that must follow a prompt doesn't come in time. A hook can also come late or twice. What it saw is of one conversation, and counts whole, or not at all if that one is over. Of each thing the newest word counts, by when its hook began. An end that was told stays, and a task whose end comes before its beginning is never shown. Harness texts such as Antigravity's "all your subagents have been stopped" are replaced with facts from the core.

**B. One typed API, everything else generated**
- **`deckhand-protocol` holds one catalogue.** Each entry has a command, its arguments, a one-line description, an authority row, an output budget, its error codes with their next steps ([§3.7](#37-one-protocol)), and the profiles that offer it as a native tool.
- **`deckhand-gen` writes every surface from it.** Nothing in this table is written by hand twice:

| Generated | Replaces in v1 |
|---|---|
| CLI commands, flags and `deckhand help` | `tools/deckhand-cli/{args,api}.odin`, `manual.md` |
| Pi tool registrations (`*.gen.ts`) | The hand-written tools in `integrations/pi/extensions/*/index.ts` |
| MCP tool schemas, one list per profile | `MCP_TOOLS` in `tools/deckhand-cli/mcp.odin` |
| Skills: one `deckhand` for every harness, `deckhand-atlas` for what is different for Atlas, and for Pi its workflow skills and prompts. With them the four roles, one text each for Pi and Claude. Each page of Pi's says what it can't do without (`PAGES` in `pi.gen.ts`), and isn't offered to an agent that lacks it. What holds in a role whatever the user wrote in its place is made when an agent starts, for what that one has (`roleAlways`). The skill `deckhand` says when to use Deckhand and what always holds. **How a thing is used is told by the running program when it is asked:** `deckhand help browser` has a guide under the group's commands, so it fits the version, names only what the caller may use, reaches agents without a shell, and costs nothing until then. Claude's `deckhand` has an `allowed-tools` list. That list holds what an ordinary tab's agent can be allowed and what `Does::unasked` says yes to: commands that read, that only show, and that act in a page or an app, where the user can watch, take over and stop. As today, Claude still asks before the others | `integrations/claude-code/{skills,agents}/`, `integrations/pi/{skills,prompts,lib/agent-defaults}/`, the manual behind `deckhand --skill` |
| Error hints | `browser_hint` and `app_hint` in `tools/deckhand-cli/format.odin` |
| Command reference and TypeScript types | Hand-kept docs, `integrations/pi/lib/protocol.ts` |

- **Skills keep hand-written guidance** (when to use what) in templates. Every command, flag and tool name in them is a reference that the generator resolves, so a renamed or missing one fails the build.
- **One name per idea (D12):** `tab`, `id`, `text`, `command`. Ids carry their kind (`tab_`, `ses_`, `conv_`, `run_`), and passing the wrong kind says so.
- **Old names are gone.** A short fixed table of argument aliases seen in the audit (`tab_id` and `tabId` for `tab`, `cmd` for `command`, `content` for `text`) is applied at the agent edge only: the CLI's parser, `deckhand mcp` and the Pi registration. The core never sees an alias. Sending both names with different values is refused. **Pi and MCP clients check arguments against the schema before Deckhand sees them,** so a strict schema would reject the alias first. A tool with an aliased argument therefore lists that argument as optional and allows extra ones, and Deckhand checks for missing and unknown arguments itself, after applying the aliases.
- **Generated texts name a tool as that harness shows it,** prefix included, so an agent never has to guess one.
- **What an agent is told is made for what it has, when it is told.** Two lists decide what can be named: its tools as they are registered, and the commands it may use, which the core says to each caller in its welcome. A description and an argument's text name only the tool itself and lines that it takes. Whatever names another tool or command is a sentence by itself, and is left out for an agent that hasn't got that one. In a next step it becomes "Ask the user to …". The generated lists are what an agent with everything is told, made by the function that the MCP server uses; Pi's file has each sentence with what it needs.
- **A tool's schema and Deckhand mean the same.** What the schema lets through is taken, or refused for a reason that no schema can say, such as an id that isn't one. What Deckhand takes besides, like `"3"` for 3, is a kindness for a harness that doesn't check, and no schema promises it. What goes only with something else, like a `reason` with `place` `tab`, is such a reason too: some harnesses flatten or drop conditions between arguments, so no schema has them, and the argument's own text and the refusal say it instead.
- **Panels keep one command, `panel.set`.** Pi already sends it at most once a second and only on a change, and a panel is small. Its share of the command log is fixed by leaving routine updates out of the log, not by a second protocol.

**C. CLI first, a small native set second**

The `deckhand` CLI is the default interface in **every** harness. Claude Code tabs already work this way: a skill, a Bash allowlist and the CLI. An unused CLI command costs an agent no context, and adding one needs no change in any integration.

| CLI rule | Detail |
|---|---|
| **Compact text by default** | `--json` gives the same page as data. v1 prints JSON only |
| **Summary first, within a budget** | 8 KB unless the command says otherwise, in both forms. Past it comes a cursor for the rest, never a value cut in half. State queries take a selector (`needs_me`, `project`, `session`, `agent`), and there is no unbounded `full`. `tab.describe` answers with an outline, then detail by id |
| **Help on demand** | `deckhand help` lists the commands this caller may use, and `deckhand help <cmd>` shows one with an example. Without a core it lists all of them |
| **Identity from the environment** | Deckhand puts the socket and the agent's own token in the environment of that agent's shells, never in argv. So [§3.13](#313-configurable-agent-policy--scope) applies to every call |
| **One token per agent process** | A token works only from inside its agent's process tree and ends with the agent. An agent that Deckhand starts gets its own token, never wider than its parent's ([below](#who-gets-a-token-of-its-own)) |
| **Outside text stays data** | Text from pages, apps and peers is fenced as untrusted in both forms, as in v1 (`tools/deckhand-cli/format.odin`) |

**Native tools exist only where a structured call beats a shell command:** it blocks for a long time, asks the user, carries a brief to another agent, or returns an image. There are nine, and CI refuses a profile with more than 12:

| Native tool | Does | Replaces, for example |
|---|---|---|
| `wait` | See D | `bg_wait`, `subagent_wait`, `desk_wait` |
| `ask_user` | Asks the user a question or for an approval and waits. The agent is `NeedsUser` meanwhile | The `ask_user` of `pi-ask-user`, blocking `action_item` use |
| `agent_start` | Starts a `child` (the default) or a `tab`, which needs a reason. The core checks authority, tools and quota, gives the id and starts it. The same `key` returns the agent already running | `subagent`, `pi_tab_open`, `desk_run new_*_tab`, Pi's `antigravity` tool (now `harness: "antigravity"`) |
| `agent_send` | One message to one agent: `wake`, `expects_reply`, optional `images`, and `parent` as a target. The core picks the route, steering included | `intercom`, `peer`, `desk_prompt`, `pi_tab_send`, `contact_supervisor`, steering |
| `agent_reply` | Answers a request. A late one gets `already_answered` or `expired`, with the outcome | `subagent_reply`, `peer` replies |
| `agent_status` | Reads the `Activity` and collects a finished agent's result, with `tail` also the last entries of its conversation | `pi_tab_status`, `subagent_status` |
| `agent_stop` | Ends the agent | `pi_tab_close`, `subagent_stop` |
| `app_screenshot`, `browser_screenshot` | Return the image itself. The CLI versions write a file and print its path | The same names, and a file to open by hand |

- **All nine are CLI commands too,** so an agent without MCP loses convenience, not ability. Everything else is CLI only: browser, apps, desk state, memory, skills, jobs, panels.
- **Two uses that don't wait stay, as CLI commands:**
  - **Leaving the user a question without stopping** (`action_item` today). `action_item.set` makes or changes one, by the agent's own name for it; `action_item.withdraw` takes one back; `action_item.list` says what became of each. **The core keeps them** and counts their revisions, so an agent never has to repeat the others.
  - **Being told once when another session finishes** (`desk_watch`), as a notice: `agent.watch`. It also follows a tab without an agent, by its dot (`tab.changed`): it has finished when it no longer works, unless it waits, and it needs the user when it waits or ends with a question.
- **An agent that has ended can go on:** `agent.resume` takes an agent as well as a conversation, with a `prompt` and a `model` if they are wanted. It stays what it was: a child stays its parent's child, with the rights it had, never more. One that still runs is refused with `still_running`, and the next step is `agent.send`. An agent may do this with what it started itself. **With a `prompt`, an agent that it didn't start is told something, so that asks like `agent.send`,** and whatever refuses a message refuses it; without one nobody is asked, as in v1. Either way the one that goes on keeps its own rights, whoever has it go on.
- **`deckhand shot --live` draws what Deckhand shows now** (v1's `--attach`). The window's program makes the picture over a link of its own, **as the caller**: it reads the views with the caller's rights, never as the window. So the user's window stays open, and no terminal is shown that the caller couldn't read.
- **Tools that must run inside the harness** are a kind of their own in the catalogue, `harness_local`. They count toward the budget and the handshake list but have no CLI twin. Only Pi has any, two in all: `bg_shell` starts a background command, a watch or a timer, and `bg_control` lists and stops them. They replace six of today's tools, which brings Pi to 11.
- **Agents are offered only what they may use.** The native list a session gets is its harness's profile, narrowed by the authority table and its policy ([§3.13](#313-configurable-agent-policy--scope)). The core still checks every call. If a permission changes mid-session, harnesses that can refresh their list do so, and elsewhere the refusal explains it.
- **Budgets in CI:** at most 12 tools and 16 KB of definitions per profile, Pi's own extras included. That is half of the 32 KB that v1 allows itself for Antigravity.
- **An agent whose shell the user turned off gets two more native tools** (decided by the user, 2026-12-22), so it keeps what it can do today: `deckhand_read` for commands that change nothing, and `deckhand_run` for the rest. Each runs one CLI command, with the same text, budgets and authority as the CLI.
  - **`deckhand_read` changes nothing that lasts, and nothing that anybody else notices.** Four of its commands do a little more, for the caller alone: a message that `agent inbox` shows whole counts as read, a `wait` takes the place of the caller's earlier one, and from the first `browser console` or `browser network` on, what the page says is kept. Each says so in its own text.
  - **Neither can start a program:** no shell, script, job run or service start, no `deckhand do`, and no app that isn't open yet. The catalogue marks those commands, and the core refuses them for this caller, not just the tool. Otherwise the two tools would be a way around the switch the user turned off.
  - Only such an agent gets them, and a sandboxed Codex, unless W4-B shows that its shell can reach Deckhand's socket (D15). A Pi agent then doesn't get `bg_shell` and `bg_control`, so it still has at most 12 tools.
  - Deckhand's own helpers and read-only jobs don't get them, as today.

#### Who gets a token of its own
Deckhand can only tell agents apart when they are separate processes. So each one that it starts is a program of its own. Those that a harness starts itself mostly aren't.

| Agent | Process | Rights |
|---|---|---|
| Any agent tab, and any agent on a stdio channel | Its own | Its own token |
| Any agent that an agent starts through Deckhand (`agent.start`), whether its starter waits for it or not | Its own, started by the core | **Its own token, always,** with its starter's rights or less. A token says who asks: two reviewers with the same rights are still two, each with its own news, its own `wait` and its own questions |
| Subagents that Claude Code, Codex or Copilot start themselves | Inside their parent | The parent's. Deckhand can't narrow them and **never shows them as narrower** |

- **Asking for less than can be enforced is refused.** `agent_start` with narrower rights on a harness that can't separate them fails with that reason.
- **The core makes an agent's token,** and gives it to that process alone. So no answer of the core ever holds a secret.
- **A token is bound after the process starts,** and does nothing before. It belongs to that one start: an agent with two processes, such as a Codex terminal beside its app-server (D16), has two starts and two tokens.
- **Tokens outlive the core.** Terminals and stdio agents keep working while the core restarts, so the core stores each token's hash with its processes (pid and start time) and its holder child, but not its rights: the gate asks `policy` for those each time. At start it keeps those whose process still checks out and drops the rest. After that the system is asked at each command whether that very process is still there, because nobody tells the core of its end while the holder's link is away.
- **What a token is for:** knowing which agent is calling, and holding a well-behaved agent to its limits. It doesn't stop a hostile program that already runs as the user.

**D. One `wait`, one notice stream**
- **`wait { any: [task, agent, reply, time], timeout }` is a pending request** ([§3.2](#32-the-core)). It returns **everything that finished since this agent's last wait**: id, outcome, exit code and last lines, cleaned of secrets. If something already finished, it returns at once.
- **It never says "nothing" while a notice is held.** With nothing finished it says what still runs. With nothing running it says so and lists the last results.
- **Each event has one owner at a time,** so it can't arrive both ways:
  1. A finished event goes into its agent's queue.
  2. **While a turn runs or a `wait` is open, no notice is sent.** Only `wait` takes from the queue. What somebody says to this agent isn't a notice: a word of its starter, a child's question and the answer to its own go into the running turn where the harness can take them, with the same numbers and the same confirmation.
  3. When the turn ends, what is left goes out as one notice batch. While that batch is on its way, `wait` answers with the same batch and the same ids instead of "nothing".
  4. The receiver confirms a batch by its cursor, and only then does it leave the queue.
- **If the link or a process dies before the confirmation, the batch comes again with the same ids.** The integration drops ids it has already shown. `deckhand wait` confirms after it has printed, so a kill in between can repeat an event but never lose one.
- **Not every harness can be sent a notice.** Pi, and Codex and Antigravity on their stdio channels, take one at any time. Claude Code and Copilot only have hooks, so theirs come with the next prompt, at the end of a turn, or from `wait`. If such an agent sits idle, Deckhand may type one line into its terminal, as v1 does. That line isn't a confirmation.
- **Attention needs evidence of a stall:** no output **and** no CPU time in the task's own process group, past the task's own timeout if it has one. This applies only where that process is known, which means Pi's shell commands and stdio agents. The CPU time of a whole Claude Code tab says nothing about one command in it, so there Deckhand claims no stall. Work done by another program, such as Docker or a remote build, uses no CPU here, so a task can be marked as such. An open shell command is activity, not a stall. The default window is chosen by replaying recorded runs, and it is a setting.
- **One signal per stall, sent once.** Another needs new activity in between. It goes to the agent that owns the task and to the bell, and it wakes nobody else, Atlas included.

**E. The `Harness` trait: one adapter per harness**

Each of the five first-class harnesses has a dedicated adapter that uses that agent's **own** channel. It owns three things: control, the facts it reports to the core (`Activity`, usage, compaction, quota), and its tool profile. What it can't do is a declared capability.

| Harness | Control | Facts from | Tool profile |
|---|---|---|---|
| **Pi** | Deckhand's extension | The extension | The nine as Pi tools, plus the three `harness_local` ones ([above](#314-agent-surface)). CLI and skill |
| **Claude Code** | Hooks and the plugin | Hooks, status line, transcripts | The nine from the plugin's MCP server, with deferred loading. CLI and skill |
| **Codex** | Its app-server | App-server events, hooks, rollouts | The nine over MCP. CLI and skill. Two more while its sandbox can't reach Deckhand (D15) |
| **Antigravity** | ACP (`agy acp`) | ACP updates, hooks | The nine over ACP's `mcpServers`. CLI and skill. **No gateway:** `deckhand_tool` and its packing in `integrations/pi/lib/agy-mcp.ts` go |
| **Copilot** | Hooks and MCP | Hooks, OSC 7501, session events | The nine over MCP. CLI and skill |

- **Terminal tabs stay.** Codex and Antigravity run in their own terminal interface today, and parity keeps that. W4-B tries first how the native channel and the terminal can share one conversation (D16). Where they can't, the chat view is offered beside it, and the terminal tab declares what is missing, such as sending a prompt to `agy`.
- **An agent on a stdio channel is a `Stdio` child of the holder** ([§3.4](#34-holder-v2)), so a core crash doesn't end its turn. Deckhand draws its conversation as a chat view.
- **`AcpHarness` is a generic fallback, at lower priority,** for other agents that speak ACP, such as Gemini CLI, OpenCode, Goose, Qwen and Kimi. It is chat-style, not a terminal, with the same `Activity`, policy, native tools and CLI. It shares one ACP client with the Antigravity adapter (`deckhand-core::acp`). Nothing depends on it, so it is the first lane to move past v2 if time runs short.
- **A Pi tab that runs an Antigravity model** keeps its bridge, because that model must also reach the user's other Pi extensions. Deckhand's part is the nine. A third-party tool that doesn't fit is named in the handshake, never dropped silently.

| Concern | Contract |
|---|---|
| **Context use** | `context() -> { used, window, source: Reported or Estimated, at }`. The UI marks an estimate. Each harness is tested against recorded provider usage |
| **Compaction** | Exactly one owner per session, declared by the harness: itself, its bridge, or Deckhand. The others never trigger one. A second compaction soon after the first raises one warning instead of looping |
| **Quota** | Checked at launch, and a typed `quota_exhausted { account, resets_at }` afterwards. It is never a plain failure |
| **When it runs out (D13)** | Switch **only** to the fallback model the user configured. Otherwise the agent is `Parked` until the reset and then continues once. Without a reset time, it waits for the user. If the fallback runs out too, it parks. A harness that can't change model mid-conversation parks |

**F. Restarts and versions**
- **Peer ownership is stored** by conversation id. In v1 it is a map in memory (`peer_tabs`, `src/core/peer_pi.odin`). After any restart an owner finds its peers again, and two live tabs for one conversation can't exist.
- **Each integration's hello carries its version and the tool names it really registered.** The core compares them with what it ships and with every tool its agent profiles and prompts name. A mismatch shows as "2 sessions need a restart", with one button that acts when each is idle. The [agent evals](#agent-evals) check the same on real agents. This catches the December regression, where an old core kept telling workers to call `bg_wait` after `pi-subagents` 0.91 had renamed it.
- **Prompts name only tools the session has,** because they are filled in from that list.
- **MCP doesn't answer the tool listing until registration has finished** or failed by name, so a harness that asks once never gets half a list.

**G. Later: `deckhand_script`.** One more native tool would run a short typed script against this API in one round trip, for jobs of many steps. It would run in the sandboxed plugin host, as `deckhand do` does, but as the calling agent, with every call checked under that agent's token. It comes after v2, or at the end of Wave 5 if the evals show that agents lose many turns to such jobs. No lane builds it yet.

### 3.15 Project apps
An app tab runs a program that draws into Deckhand, such as a Keel game. A project can list its apps in `.deckhand/apps.json`, so that the user and agents open them by name instead of knowing the build command. The file is optional and belongs to the project.

Two v1 rules made it awkward (D18):
- **Only the session's own folder is read** (`app_json_path`, `src/core/app_tab_core.odin`). A session in `games/engine` can't open an app listed in `games`.
- **An agent may open only what is listed** (`New_App_Tab`, same file). So each one-off preview became an entry that nobody removed. On 2026-12-22 one list held 19 entries: 5 no longer started, and 3 ran the same command.

In v2:
- **The lookup walks up.** It starts at the session's folder and stops at the outermost Deckhand project that contains it. Nothing above that is read, and a session outside every project reads only its own folder. If two lists use a name, the nearest wins. An app runs relative to the folder whose list declares it, and every listing shows that folder. Files are read as in v1: capped in size, never through a symlink.
- **An agent can open a one-off program** in its own session by giving `argv` instead of a name. Nothing is saved.
- **It never gets past a confined shell.** An app tab starts its program outside the agent's shell. So every open needs the *App tabs* capability ([§3.13](#313-configurable-agent-policy--scope)), and:

  | Agent | Listed app | One-off program |
  |---|---|---|
  | Normal shell | Yes | Yes |
  | Sandboxed but may write, such as Codex by default | Yes, and the harness still asks as it does today | Refused |
  | Read-only | Refused, since the list is a file in the project. It can still read an open app tab | Refused |
  | No shell, because the user turned it off | Refused, since it would start a program. It can use an open app tab | Refused |

  In v2 most of these limits live in the harness, not in a `LaunchPlan`: Pi's read-only mode, Codex's sandbox, Claude's plan mode. So each adapter reports `confinement: None`, `Sandboxed` or `ReadOnly` for its agent, from how it was started and when it changes. Not known counts as `ReadOnly` here.
- **The list is for permanent apps.** The `deckhand` skill tells agents to open previews as one-offs and not to add them.
- **An app keeps its own protocol, the hello included.** The programs of app tabs aren't Deckhand's: engines and tools with releases of their own, written after `docs/ENGINE-BRIDGE.md` and `docs/TAB-PROTOCOL.md`. So their link speaks those lines (`"v": 1`) from the first to the last, and one that was built for v1 runs in v2 unchanged. The hello's answer has the door, the display and a `reconnect_token`, which is the same token again. The core knows such a link by its first line, and to the engine it is a client like any other.
- **The window goes on being the app's host:** it starts the program, gives it surfaces, tells it whether it is seen and how fast to draw, passes on what the user types, and asks it to end. For that there are five small messages, only between the core and this machine's window: `app.starts` (I am about to start it: the core answers with `app.env`, the token among it), `app.line` (one line for the app, as it is), `app.said` (an answer to one of those lines, or the boxes for Inspect) and `app.link` (it connected, or is gone). `AppNews` also says the program's pid, which its token is bound to. **The core holds the hello's answer back until the window has said the pid and the door,** at most as long as any hello may take. An agent's `app.call` and `app.input` go through the window as in v1, since it alone knows whether the app is there.
- **`.pi-desk/apps.json` is no longer read.** It was the name before the rename, and a search of the user's projects found none left.

### 3.16 Memory
Memory tells the next agent **what happened here**: what was said, decided, tried or fixed. v1 has twelve tools for it, two tiers, four kinds, a diary with summaries, and three ways into an agent's context, each with a check of its own. A review of its real use found that any project's agent can find and overwrite any other project's notes, that a forgotten note could still be found, and that 23 of 47 note writes failed. v2 has **one kind of note for facts, a timeline for what happened, and one check for every route**. The user approved this on 2026-12-22, and changed two things on 2026-12-26: **all of it lives in SQLite,** and v1's timelines with their summaries stay.

**A. The commands**

| Command | Does |
|---|---|
| `memory search [<words>]` | Searches notes, past chats and skills, ranked by plain BM25: any word may match. Without words it lists chats, newest first and paged, those too old for the index included. Five results of three lines each: what it is, its owner and date, a snippet, and the exact `memory open` command. It says which words matched nowhere, and never that something doesn't exist. Filters: `--notes`, `--chats`, `--project`, `--since`, `--harness`, `--model`, `--errors` (chats with failed tool calls) |
| `memory open <id>` | A note, a skill, or a place or range of turns in a chat, paged. A chat's id alone gives its outline. A chat that is no longer in the index is read from its file. The references in v1's notes still open |
| `memory note <text>` | Saves a note. `--replace <id>` replaces one, `--keep-both` keeps a similar one, `--error <text>` ties it to an exact error, `--pin` asks for it at every start |
| `memory forget <id>` | Removes a note or an entry of a timeline from every route an agent can reach. The chat where it was said stays, and the reply says so |
| `memory log <text>` | Adds an entry to the timeline of the caller's project: one line of at most 280 bytes. The answer has the next block that waits for a summary, if there is one |
| `memory timeline [<block>]` | The timeline, new entries one by one and older ones summed up; with a block its two halves. `--pending`: the blocks that wait for a summary, in each timeline that the caller may write |
| `memory nap <block> <summary>` | Sums a block up. It names the block with its revision, so nobody sums up what has changed since. The answer has the next one |

- They are CLI commands in all five harnesses. None is a native tool.
- `memory sql` runs one read-only query over a snapshot (v1's `memory_query`) and is for the user and Atlas only. The window's Memory page has all of this, plus undo through the ledger, pin, lock, move to another owner, and *rebuild index*.
- **An id carries its revision.** What search and open print names the note *and* its revision. Replace, forget, pin, lock and move need it, so nobody changes a text they haven't seen. A stale id is refused with the present text.
- **Gone:** tiers, kinds, reminders, hints that were guessed from similar words, drafts of skills that switch themselves on, prompt-time recall, and the separate memory permission setting. Memory is one capability in the matrix of [§3.13](#313-configurable-agent-policy--scope): `Deny` turns it off for an agent, start-up text included. *Agent memory* stays the one switch for the whole feature, off by default.

**B. A note**
- **Fields:** id, version, text (at most 1,000 characters), date, author (the user, or an agent by harness and conversation), owner, the chats it came from, pinned, locked, and optionally the exact error it answers. The core fills in author and chat from the caller's token.
- **Pinning by an agent asks the user,** except on `Free`, like D19. The core can't know whether an agent took a text from a web page, so it doesn't claim to. It does know when a job wrote a note, and an agent can never pin that one.
- **Owner:** `everyone`, a folder, or a project. A worktree counts as its main project. **What an agent writes belongs to its own project.** Only the user or Atlas can give a note to everyone or to a folder. An owner that can't be told is `unknown`: only the user and Atlas see it.
- **The store is the truth:** a note is a row in the core's own store (`<data dir>/v2/`), like everything else that the core keeps. So whether a note may be saved, the note itself and the ledger's line about it are decided and written in one step, and are there together or not at all. No file of notes is read, watched or changed. **All that exists nowhere else is copied once a day** through SQLite's backup API into `<data dir>/backups/`: the core's store, and whose each chat is, which is kept beside the index (E). The last seven copies stay. The index itself is a cache and isn't copied. **An export** writes all notes and timelines as Markdown, for a person to read; nothing ever reads it again.
- **What a change replaced is kept with it** for as long as the ledger keeps the change, and undo puts it back.
- **Replacing beats adding.** If a new note is close to one that the caller may change, nothing is saved. The answer shows the old one and asks for `--replace` or `--keep-both`. Closeness is one pure function of the two texts, with its bound tested on examples.
- **Forgotten stays forgotten:** a fingerprint is kept (v1's `FORGOTTEN.md`), so an agent can't save the same text again, and a rebuild doesn't bring it back. It covers the text by v1's own comparison and the v1 note it came from. **Every import first takes over the fingerprints of the store it replaces,** so taking over from v1 again doesn't bring it back either. Only the user's undo removes one. No agent, Atlas included, undoes what the user did to a note, a pin that they agreed to or a forgetting, or any change of a note from before that.
- v1's write checks stay: no secrets, no invisible characters, no text that poses as instructions. A refusal names its reason and a next step. `src` can't be chosen by the agent, which caused 20 of v1's 23 failed writes. The daily caps of v1 stay as limits per permission level.

**C. Who sees and changes what**

| Who asks | Sees | May change |
|---|---|---|
| An agent in a project | Chats, notes and timelines of its project and of projects linked directly to it; notes for everyone; notes of a folder that holds its project. **From a linked project's chats only what was said, never tool output,** as in v1 | Notes of its own project that aren't locked, and its own project's timeline |
| Atlas | Everything on this machine | Everything that isn't locked |
| The user, in the window | Everything | Everything, locks included |
| A paired browser, or the user of a paired machine | Notes and skills of which somebody knows whose they are. Of chats what is said, with the accounts that the user has chosen, **never tool output,** as in v1 | Such notes, if they aren't locked, as its permissions allow |
| A job's agent | As an agent of the job's project. Without a project: notes and skills for everyone | The same, but nothing if it is read-only |
| A plugin, a script without an agent's token, an agent of another machine, a run that has ended | Nothing, unless the matrix gives it memory, and then notes and skills for everyone | Nothing |

- **One function decides:** `memory::may(caller, action, row)`, where a row says its owner, account, conversation, and whether it is a note, speech, tool output or a skill. Search, open (its neighbours too), start-up text, error hints, note, log, timeline, nap, forget, the window's page, the export, SQL snapshots and jobs that run without a connection all go through it, and no query runs before it. The index stores those facts with each row, so the filter is in the query, not after it. Every field that leaves is cleaned of secrets and fenced as data, as in v1. No score leaves either, only an order: BM25 counts how common a word is in all texts, also in those that the caller may not see.
- **The narrowest rule wins:** this table, the capability and the reach of [§3.13](#313-configurable-agent-policy--scope) (`SameProject` leaves linked projects out), and for a call from another machine both machines' policies. *Atlas* and *the user* here mean this machine's own. On `Ask`, start-up text and error hints are left out, because an automatic route can't ask.
- **Every job run has an identity of its own,** with the job's project and access, set by the core. The core writes a job's start-up text when it launches it, so a job without a connection gets it too. The Pi extension's reading of `USER.md` by itself goes.
- **Whoever sees notes for everyone sees skills for everyone, too.** That holds for each row of the table.
- **The chat that an agent says is its own is only its word.** It opens that chat, calls and all, only if it is in no project. One that is in a project goes by that project's row.
- Links go both ways between two projects and aren't passed on. One is made only between two folders that somebody has just seen, and stays with them when they go elsewhere. It is taken away by what is stored, also when a disk is away. With it goes what an agent had that was started over it, at once. A linked project's notes can be found and never land in the start-up text. v1's account limits on chats stay.
- **Honest limit:** this keeps projects out of each other's way. It doesn't stop planted text inside one project, and an agent with a shell can open the store's file until sandboxes exist (#625).

**D. How it reaches an agent**
1. **At the start:** pinned notes for everyone, for its folders and for its own project; its project's timeline, the newest entry always and then as far back as fits; and up to five recent chats of its project that have a title. At most 6,000 characters (v1: 10,240), of which pinned notes take at most 2,600. Whole lines only, never an empty one, and marked as data. If pinned notes don't fit, pinning is refused with the numbers. If something of the timeline is left out, a line says how many entries, and the command that shows them.
2. **When it searches.**
3. **After an error:** only when a note's `--error` text matches the failed command's output exactly, apart from paths and numbers. Nothing is guessed.

**E. The index**
- **A chat is one account's:** the harness's own conversation id in that account. Files of one account with one id are one chat, however many paths lead to them, and the one with more of it is read. A copy in another account is another chat, also if every byte is the same. Whoever sees both is shown the newest. A chat's project and account are kept in the store, not in the index, from the moment it is first seen, so neither removing a worktree nor a rebuild loses them. When a project's folder goes elsewhere, its chats go along. All five harnesses' chats are read ([§4.2](#42-content-used-in-place)); subagents' chats hang below their parent.
- The index is a cache, built on a worker, newest first, usable meanwhile with a line that says how far it is. The retention setting stays (365 days by default, 0 for no limit), and so does a ceiling: 1,000,000 pieces. How old a chat is, its last message says. What is too old, or above the ceiling with the oldest first, stays in the lists and can be opened. Nothing of it is searched from then on. Its words leave the file later, at the latest when the index is rebuilt. That leaves nothing of the old file: whoever wants something gone at once has it rebuilt.
- Managed skills stay searchable as v1's `kind: skill`, under the same check. Counting how often a skill is used stays, as a number to look at. It switches nothing on. Skills for one project or model reached a session only through prompt-time recall; in v2 they are handed over when the session starts, like the others (W4-C).

**F. From v1** (W5-A)

| v1 | Becomes |
|---|---|
| Where v1 keeps them | `<main folder>/memory` by v1's own rule (`memory_store_dir`). The *Memory folder* setting only adds a second folder to search |
| Ownership, for every entry below | `[scope: projects=…]` and `project:` are both read. One project that both agree on, and that only one known project matches, is the owner (v1 cuts a project's label to 48 bytes, so two can look alike). Several projects, a conflict or a scope that can't be read: `unknown`, never everyone. An entry that was superseded is history |
| `USER.md` | Pinned notes, for everyone if nothing names a project |
| `recall/*.md` | Notes. `trigger:` becomes the note's error text. `[scope: models=…]` and `harnesses=…` stay in the text. Nothing names a project: `unknown`. Several source references all come along |
| Timelines (`memory-timelines.db`) | The same timelines: each entry with its number, date, author and text, each summary, and each block that still waits, with its revision. One of a folder that is no project any more stays with that folder |
| `FORGOTTEN.md`, read first | Fingerprints. v1 also writes a forgotten note's text into `ARCHIVE.md`, and such a text stays in the backup only, for the user. **If the file can't be read,** no note comes in before the user has decided |
| `ARCHIVE.md` | The rest of it is history for the user and Atlas |
| Other text files in the memory folders (`.md`, `.markdown`, `.txt`; not what v1 skips) | Stay where they are and are searchable, for the user and Atlas. One switch on the Memory page opens a folder to all agents |
| Skills with the status `draft` | Kept and off. The user turns them on |
| Deckhand's own curator and nap jobs | v2 has a nap job of its own. A note that is byte for byte one that Deckhand shipped is skipped **at every scan** of the jobs folder, by a list of hashes in the program, and the file stays. If the user edited one, it is imported paused, and the report says why |

- **v1's own files are read, never changed,** `USER.md` and `recall/` included, so *Go back* finds them as they were. Notes made in v2 aren't in v1 then, and the switch screen says so.
- A second import adds what isn't there by id. A v1 note whose text changed since comes in beside the older one, and the report lists it.

**G. Timelines**
- **Each project has one, and so has Atlas:** entries that are only added, numbered from 0 without a gap. An entry says when, by whom and what. A worktree counts as its main project.
- **Summaries make it short:** as in v1, each full block of 2, 4, 8 … entries gets one line, made from the lines of its two halves. So a timeline of any length is read in a number of lines that grows with its logarithm: what is new entry by entry, and older things summed up more and more. A block without its summary yet shows its first and its last entry, and says so.
- **Deckhand's own job makes the summaries** (v1's `memory-nap-drainer`): every four hours a script asks what waits, and only if something does an agent is started. An agent can also do the next one itself, since `memory log` and `memory nap` answer with it.
- **What is forgotten is in no summary:** forgetting an entry leaves its number and takes its text. Every summary above it goes, gets a new revision and waits to be made anew. The same happens to entries that say what a forgotten note said. `memory forget-block <block>` (the user and Atlas) has one block and all above it summed up anew, and touches no entry. The ledger has no undo for that: the next summary is the way back.
- **An agent at its start gets its own project's timeline,** and never that of a linked project. It finds, opens and zooms into a linked one's, and never writes there.
- An entry goes through the same checks as a note, counts for the same limits a day, and is found by search; a summary isn't, since the entries under it are.

---

## 4. User Data: Preservation, Import & Cut-over

### 4.1 Rule
**Content stays where it is, in the format it has. Deckhand's own state is imported once into a new folder.**

- New state lives in `<data dir>/v2/`. The data dir stays `~/Library/Application Support/Deckhand`, or `~/.local/share/deckhand` on Linux (under the account's `getpwuid_r` home, never `$XDG_DATA_HOME`, matching `data_dir_names` and `data_home` in `src/core/platform.odin` and `window/crates/deckhand-core-client/src/paths.rs`, so environment variables cannot redirect the data dir or bypass v1 locks and import). A folder from before the rename, `pi-desk` in the same place, is chosen by v1's own rule (`data_dir_pick`): it counts when there is no `Deckhand` folder, or when both exist and a holder still answers in the old one. v1's core moves it on macOS at its start (`data_dir_move`), so a user who comes straight from 0.25.0 or older still has it there. **That rule looks at a running holder, so it changes its answer once the holder is stopped.** v2 therefore asks it once, before anything is stopped. From then on the folder that holds `v2-switch.json` is the one ([the record](#the-switch-has-its-own-record)), and every step gets its path handed over. If something of v1 lives in both folders, the switch stops and says so.
- **v1 files are never modified, moved or deleted**, so the import can be repeated and the old app still works on its own files. Content that both use in place ([§4.2](#42-content-used-in-place)) is shared: a note changed in v2 is changed for v1 too.
- **v2's programs, sockets and system services have names of their own**, so neither version can start, stop or overwrite the other's by accident:

| | v1 | v2 |
|---|---|---|
| Installed cores, with `current` and `previous` | `<data dir>/core/` | `<data dir>/v2/core/`; the links are in the folder that `chosen` leads to, with a third one, `turned-away`, and while there is a trial a fourth, `trial-0` to `trial-2` |
| Locks for "one of these runs" ([§3.4](#34-holder-v2)) | the files `<data dir>/core.lock` and `<data dir>/instance.lock` | the folders `<data dir>/v2` and `<run>/v2` themselves |
| Sockets, where `<run>` is v1's runtime folder | `<run>/core.sock`, `<run>/holder-*.sock` | the same names under `<run>/v2/`, checked against the socket path limit |
| launchd label prefixes | `dev.deckhand.core.`, `dev.deckhand.hold.` | `dev.deckhand.v2.core.`, `dev.deckhand.v2.hold.` |
| systemd user unit and scopes | `deckhand-core.service`, `deckhand-{core,holder}-<rand>.scope` | `deckhand-core-v2.service`, `deckhand-v2-{core,holder}-<rand>.scope` |

- **`current` is the last version that worked here, and the only one that is ever started.** The unit, the launcher, the holder and the window look at nothing else. `previous` is the one before it, which has worked, too. **All links of a choice change in one step:** `v2/core/chosen` is a link to a folder beside it with the links in it. A change makes a new such folder and exchanges that one link, so nothing is ever between two choices. The unit starts `v2/core/chosen/current/deckhand-core-serve`.
- **A version that is installed stands beside `current`, on trial, and becomes `current` only by having worked.** That is a link of the choice, too, whose name says how often it was tried (`trial-0`, `trial-1`, `trial-2`: fixed from the first release on, since older and newer cores read each other's). If nothing is installed yet, the first version is `current` at once. If `current` isn't whole any more, `previous` takes its place, or else the new version. A choice that contradicts itself has no trial.
  - **A core of `current` that sees a version on trial gives it its place,** right after it has the core's lock and before it opens the store. It looks whether that version is whole and asks it what it is (`check`, 10 s); has a holder watch, which is told the name of the program that comes; counts, and reads back that it is counted; and becomes that program (`execve`, `serve --goes-on`) with its lock and its link to the holder open. So there are never two, and however the new one ends, whoever starts a core after it starts `current`, which sees the count. **After two starts that came to nothing `current` serves.** What can't be counted isn't tried.
  - **A clear no is final at once:** it is damaged, isn't signed as this Deckhand is, stores in another way, or can't speak with the holder that runs. If its `check` fails, that is a chance less. If it takes too long, or a holder is there and doesn't answer, nothing is counted and `current` serves this time. It says why in its log, once, and `launch` says it, too. If there is no holder and none can be started, the version is tried all the same: that may be what it mends.
  - **It works** if it has answered a hello on `core.sock` for a minute. A thread of its own asks every 5 s. Only time in which that thread ran counts, so neither a sleeping machine nor a stopped process is a core that hangs. If there is no answer for 30 s, it hangs, and is ended. A core that was told to end before it had worked gives its chance back. If it can't be written down that it works, it goes on and tries that again.
  - **Two chances, not one:** it can have been killed by somebody, or by a machine that went off.
  - **`launch` starts the version on trial without `current` only if `current` can't be started:** three times it ended by itself, or it is damaged. And only if both store in the same way, since else there would be no way back.
  - **Every update goes through the code of the version before it.** No update mends a mistake in that, so from the first release on a test installs each new version over the last released one (W6-C).
  - **A version whose store has a further numbered step can't come in this way,** since there would be no way back from it: how it does, with a copy of the store kept, is for the release that needs it (W4-H).
- ***Use previous core*** goes through no trial, since it is needed just when a core doesn't work. With a version on trial it ends that trial and `current` stays. With one that has failed it tries that once more. Else it changes `current` and `previous` around. What the user left is noted in `turned-away`: an install of that one, which the app does at every start, changes nothing, as with one that has failed. `use-previous --from VERSION` does nothing if that isn't the version that would be left any more, so two windows don't undo each other. `StatusView.failed_version` names a version that has failed, for whoever shows it.
- **`<data dir>/v2` and `<data dir>/v2/core` have to be real folders of this user's.** A link there would lead an install, or the removal of old versions, into v1's. What is above them is the user's business.

The code-signing identity stays `dev.deckhand.core` ([§3.1](#31-two-workspaces-16-crates)).

**Putting a store back** means replacing `v2/`'s state with an older copy. v2 itself never does it: an import makes a new store with a new epoch, *Use previous core* keeps the store it finds, and a `v2.kept-<generation>/` isn't put back by itself. A later feature that does must release the holder's stdio children first and mark the copy `restored`, with a new epoch.

### 4.2 Content used in place

| Content | Where (verified) | v2 |
|---|---|---|
| Pi sessions | `<pi agent dir>/sessions/**/*.jsonl` (`PI_CODING_AGENT_DIR`, else `~/.pi/agent`) | Read; Pi writes |
| Atlas's (Home) sessions | `<data dir>/home/*.jsonl` | Same folder, passed as `--session-dir` |
| Claude Code | `<account>/projects/**/*.jsonl` (`~/.claude` or `CLAUDE_CONFIG_DIR`) | Read only |
| Codex | `<home>/sessions/YYYY/MM/DD/rollout-*.jsonl[.zst]` (`~/.codex` or `CODEX_HOME`) | Read only |
| Antigravity | `~/.gemini*` and `<data dir>/antigravity/profiles/`: `conversations/`, `conversation_summaries.db` under `antigravity-cli/` or `antigravity-acp/` | Resumed by id; never rewritten or copied |
| Copilot | `$COPILOT_HOME/session-state/<uuid>/events.jsonl` (default `~/.copilot`) | Read by the indexer only |
| Memory notes | `<main folder>/memory/`: `USER.md`, `recall/*.md`, `ARCHIVE.md`, `FORGOTTEN.md`, and anything else there (`MEMORY.md`, `daily/`, `.history/`) | **Read, never changed** ([§3.16 F](#316-memory)) |
| Skills, instructions, subagents, Atlas's prompt, chats | `<main folder>/{skills,instructions,atlas,chats}/`, with `instructions/{agents,prompts}/`, `atlas/{ATLAS,HEARTBEAT}.md` and what was archived (`.archived/`); `<data dir>/atlas/ATLAS.md` until a main folder is set | Same files |
| Atlas's copy of the guide | `<data dir>/atlas/GUIDE.md` | Written again at each start by whichever version runs. Never the user's |
| What a project says for itself | `<project>/.deckhand/{skills,agents,prompts}/`, and `.deckhand/apps.json` ([§3.15](#315-project-apps)) | Same files |
| Managed instruction files | `<data dir>/instruction-plans/<harness>/<name>.md` | Same files. The record of what was applied is imported ([§4.3](#43-state-imported-once)) |
| Job notes and runs | `<main folder>/jobs/*.md`; `<data dir>/jobs/<id>/{runs,sessions,steps,script.last}` | Same layout, read and written, a run's `handoff.json`, `handoff/`, `script.{out,err}` and `stderr.log` and the shared `jobs/scheduler.log` included. Each run's `meta.json` also says whether the user has read it and what it cost, and spending limits are worked out from those |
| Dry Dock folders | `<data dir>/docks/<id>` | **Never moved:** worktrees and sessions hold absolute paths |
| Service specs | `<data dir>/services/*/{service.toml,logs}` | Same files; approval as in §4.3 |
| The user's own look, keys, layout and panels | `<data dir>/ui/{themes,layouts,panels}/`, `ui/keys.json` | Same files. The guides and types beside them (`AGENTS.md`, `*.d.ts`, `lib/store.d.ts`, `<name>.error`) are written again at each launch; `tsconfig.json` only if it isn't there |
| Editor settings | `<data dir>/editor.json` (`window/src/editor_file.rs`) | Same file, which may be a link to where the user keeps it. Keys v2 doesn't know stay. Never written if it isn't a JSON object |
| Browser tabs' cookies, sign-ins and site data | `<data dir>/browser/profile/`, with `Default/Preferences` in it. `browser/cef.log` is only a log | Same folder, so the user stays signed in. Never copied into the backup (§4.4). Chromium upgrades a profile in place and may not open one from a newer version, so W6-C checks that *Go back* still opens it with the last v1's Chromium, or says what is lost |

The main folder's subfolders can each be overridden (`src/core/folders.odin`). The importer uses the effective path, except for v1's memory notes, which v1 writes by a rule of its own ([§3.16 F](#316-memory)).

### 4.3 State imported once

| v1 store | Becomes |
|---|---|
| `workspace.json` | Projects, names, pins, order, open sessions with tabs and panes, Claude, Codex and Copilot history (`copilot_sessions` too, each with its title, model, account and arguments), account folders, folders, appearance and other settings. Old holder ids are dropped |
| `workspace-ids.json`, `project-harnesses.json`, `harness-overlays.json`, `tool-catalog.json`, `setup-templates.json` | Per-project choices |
| `instruction-plans/evidence.json` | Per harness and workspace: destination, digests, sources, status and change id (`Instruction_Evidence`, `src/core/tool_catalog.odin`). Without it, v2 couldn't tell an edited managed file from its own |
| `dry_docks.json` | Docks and recipes |
| `machines.json` | Names, SSH targets, OS. Each shows **Pair again**, since it has no key yet |
| `antigravity/accounts.json` | Account references only. The file stays live, because Pi's extension edits it too, under `accounts.json.lock` |
| **`memory-timelines.db`** | **Authoritative** (`MEMORY_TREE_DB_NAME`, `src/core/memory_tree.odin`): every entry, every summary, **and every block still waiting for its summary, with its revision** (`memory_tree_open`, `memory_tree_check`), read for [§3.16 F](#316-memory): entries, summaries and waiting blocks come over as they are |
| `memory-index.db` | Nothing. It is a cache of transcripts and notes: v2 builds a new index in the background and search shows progress |
| `jobs/<id>/state.json`, job settings | **Every field v1 reads back** (`job_load`, `src/core/jobs.odin`), so no job runs twice or is silently un-paused: next due time, last start and end, pause and reason, failure streak, last status, skip reason, the hash of the last script output, open handoffs and the sessions they opened, *needs you* items and whether they were handled, recent runs |
| `recovery/*.djr` | **Unsaved edits**, offered for restore at first launch |
| `services.json`, `mod-state.json`, `<data dir>/mods/`, `skill-asset-manifests.json` | Definitions and on/off choices; v1 `<data dir>/mods/<id>/` packages are copied into `<data dir>/plugins/<id>/` with `mod.toml` as `plugin.toml`, the same bytes under a new name (leaving v1 `<data dir>/mods/` untouched; Lua mods ended with the GPUI release). Each item asks for approval once, because v2 hashes whole packages |
| `ledger.json`, `ledger-backups/`, `adoption-backups/` | Read-only history. The backups stay on disk. **An Undo that v1 didn't finish** (a group marked as restoring, held or blocked) leaves some of its files old and some new. What it touched stays off, isn't exported and isn't changed until the user has looked at it; the report names it |
| `metrics/skill-usage.jsonl`, `metrics/skill-stats.json`, `metrics/*-proposals.json` | Usage history and pending or rejected proposals |
| `metrics/codex-skill-seen.txt` | Which old Codex and Copilot sessions already counted as a use of a skill. Without it, one re-read transcript could turn a draft skill into an active one (`skill_stat_record_use` and `skills_record_codex_session_uses`, `src/core/skills.odin`) |
| `metrics/{curator-job-seeded,curator-job-retired,nap-drainer-job-seeded}` | Which of its own jobs Deckhand already created or retired, so one the user deleted doesn't come back (`src/core/jobs.odin:1070-1170`) |
| `update.json`: `checks` | Whether Deckhand may look for updates by itself. **Without it, a user who turned that off would find it on again.** Nothing else in the file is imported; the switch screen reads the rest ([§4.5](#45-cut-over)) |
| Not imported: `tokens.json`, `handover*`, `window-floor`, the rest of `update.json`, `grants.json` with its `grant-bases/`, `web-devices.json`, `web_push_*`, `usage-salt`, `*.tsv` caches, `claude-hints.json`, `memory-metrics.jsonl`, Antigravity's seen and model caches, the window's `background-core-noticed` | Per-run, security or hint state. Browsers pair again and agent access is granted again (D5). The switch screen **reads** `handover.json` and `update.json`, and never writes them ([§4.5](#45-cut-over)). With the grants, *undo this agent's changes* ends for changes made in v1 |
| Not imported: `harness-skills/` (`pi-explicit`, `{pi,claude,agy,copilot}-projects`, `{claude,agy,copilot}-plugin`, `{claude,codex,copilot}-deckhand`, `agy-subagents` and the rest) | v2 makes its own from the skills and subagents, in `v2/`. A managed Antigravity profile holds a link to `agy-subagents/`, so v2 points it at its own before `agy` starts |
| Not imported, and left where they are: `commands.log`, `commands.log.1`, `commands.log.2`, `apps/<tab>.log` (what an app tab's program printed), `apps/shots/` (pictures agents took and page comments they were sent, `comment-*.png`) | Records. Old conversations name the pictures by path, so v2 doesn't delete them |
| Not imported, only for the moment: `comments/c-*.png` (or `deckhand-comments` in the temp folder), `pi-handoff/`, `machine-install/`, `updates/dl-*`, `core/.install.lock`, `.dh-clone-*` beside a job's clone, and in `<run>`: `window.token`, `core.refused`, `ssh-*.ctl`, `job-*`, logs | Work in progress of a v1 that has stopped. Page comments not yet sent live only in v1's memory and are lost at any restart |
| Not imported: `jobs/approval.key`, `machines-reachable.grant` | The first is a leftover v1 itself deletes. The second is the yes of an SSH install that no core has read yet; pairing replaces it |
| Read at the switch, not imported: `mod-execs` | Process groups that a mod's `exec` left behind when v1's core crashed: pid and start time of each (`mod_exec_reap_orphans`, `src/core/mod_exec.odin`). Any that still runs is stopped with v1 |

W0-B turns this into a checked list. Every data-dir file name in `src/core` and in `window/` needs a row, or the check fails. Files that 0.32.0 itself no longer reads (`docs/PERSISTENCE.md` names them) are left alone.

### 4.4 The `import_v1` module
`crates/deckhand-serve/src/import_v1/**` is the only code that knows these shapes. It outputs ordinary v2 store records and runs before `Core` exists, so nothing from v1 reaches `Model` or `deckhand-protocol`. Deleting the folder and one call removes it.

1. **Lock.** Take v1's own `core.lock` **and `instance.lock`, both with `LOCK_EX | LOCK_NB`**. Copying v1 here would be a bug: v1's core and holder both take `instance.lock` **shared** (`src/core/instance.odin:49-59`, `src/holder/holder.odin:207-220`), so a shared request succeeds beside a live v1 holder. The locks are kept for as long as v2 runs (*Keeping v1 out*, below), so a job can't run in both.
2. **Read everything and report**, writing nothing. Unknown keys are listed, not dropped silently.
3. **Back up** to `<data dir>/backups/v1-<time>/` with a hashed manifest: every store above, the memory and job notes, and `memory-timelines.db` through SQLite's backup API. **Credentials are never copied** (agy profiles, browser profile, tokens); the backup names what it left out.
4. **Import** everything into `v2.partial/`, plugins and notes included, and verify it. Then publish, in this order: each plugin package to `<data dir>/plugins/<id>/`, and `v2.partial/` to `v2/`. Then record the switch as `prepared` ([below](#the-switch-has-its-own-record)).
   - Each is one rename to a name that is free. An older `v2/` first moves aside as `….kept-<generation>`. A plugin folder with the same hash is left as it is; one with other contents is never overwritten, and the report names it.
   - A crash at any point starts again from step 1, and every step finds its own earlier work and does no harm twice.
5. **Verify:** counts per store; for the timelines, v1's own completeness check and a hash of every scope's entries, summaries and waiting blocks.
6. **Show the report**, including the user's own notes, skills and job scripts that mention a renamed command or agent tool. They are never edited.

**An unreadable store never blocks the rest, and never counts as empty.** It is named in the report and left alone, and what depends on it waits until the user repairs it, retries, or says to start that part fresh:

| Can't be read | Then |
|---|---|
| A job's state | That job stays paused |
| A run's `meta.json` while a spending limit is set, or the settings with the global pause and the limits | **All jobs stay paused:** limits add up the cost of every job, so one missing sum hides the total. The user can accept the gap |
| `memory-timelines.db`, or a scope that fails its check | The report names it, its entries that can be read come in, and the rest is shown as missing until the user repairs it, retries or gives it up |
| A note file, or one line of it | Everything readable in it comes in. The report names the file and the line |
| `workspace.json` can't be read, or one that v1 set aside as `workspace.json.bad-*` is newer than it, **or it holds almost nothing beside one set aside** | The import stops here and asks. v1 starts empty beside a file it couldn't read and saves that a moment *later*, so the times alone miss the usual case; and one set aside long ago beside a full, newer `workspace.json` stops nothing |
| Service or plugin definitions | Nothing starts from them |

**The first index build changes nothing else.** In v1, indexing also counts skill uses, and that can activate a draft or create a job. While v2 builds its first index it counts no uses, activates, exports, creates or retires nothing. Afterwards it goes on from the imported markers. (In v2 a use never switches a skill on: [§3.16](#316-memory).)

**No job note is rewritten.** The only ones Deckhand ever made itself are the curator, which ends with v1, and the nap drainer, whose place v2's own takes ([§3.16 F](#316-memory)).

#### The switch has its own record
Whether `v2/` exists doesn't say whether it is in use, or whether v1 has run since. So the importer writes `<data dir>/v2-switch.json`: a generation number, the phase, and a fingerprint of **what only v1 writes**: the files of [§4.3](#43-state-imported-once) that were imported, the names of those that weren't there, and for a database its contents, not its file. v1's notes folder with `FORGOTTEN.md` is in it, too: v2 reads that and never writes it, so a change there is v1's. Everything else that both versions use ([§4.2](#42-content-used-in-place)) and `accounts.json` are left out. Otherwise v2's own work would look like somebody had opened v1.

| Phase | Means | At the next start |
|---|---|---|
| none | Never imported | The switch screen, from step 1 |
| `started` | The user agreed, and v1 is being stopped or imported. Written before the first process is stopped, so the choice of folder outlives it | The same folder, from step 1. What still runs is shown again |
| `prepared` | Imported, but no v2 core has run on it | With both v1 locks held, the fingerprints are compared. Unchanged: it becomes `active`. Changed: v1 ran in between, so it is imported again as a new generation |
| `active` | v2 is in use | **Never imported over.** If v1's files have changed, someone opened v1 by hand: jobs stay paused and the user chooses, as below |
| `rolled_back` | The user went back to v1 | The switch screen, and the user chooses |

**The choice when both have been used** is *Take over from v1 again* or *Keep what v2 had*. After going back, the first is the default, because v1 was used last. The two are never merged. The v2 store that isn't chosen is kept as `v2.kept-<generation>/`, and no job or service starts before the choice.

**Keeping v1 out, across v2 core restarts too**
- v2 has its own lock for "one v2 core", on the folder `<data dir>/v2`. On top of that, the v2 core holds both v1 locks exclusively and **never downgrades `instance.lock` to shared**. With a shared lock, a v1 core could start beside v2's holder whenever v2's core was down.
- The core passes its `instance.lock` descriptor to the v2 holder over their socket, in a versioned message. An `flock` belongs to the open file, so both now hold the same lock and it lasts until the later one exits. A restarted core gets the descriptor back from the holder instead of locking again. The holder keeps it through upgrades and never passes it to a session or service.
- With no v2 holder, a starting core takes both locks itself. If that fails, it looks up **who** has the file open. A v1 process means the switch screen of [§4.5](#45-cut-over). A silent v2 holder is only *away*, and never leads to that screen.
- Only `import_v1` knows the two v1 file names. The holder and engine carry an opaque descriptor.

### 4.5 Cut-over
- **Getting v2:** the installed updater already accepts a signed zip under today's name and `v3` manifest, and it only swaps the app and reopens it (`src/core/update.odin`). v2 keeps that envelope, so the updater needs no compatibility code.
- **What v2 finds:** v1's updater has moved v1 to `Deckhand.app.old-<v1>` and quit v1's core, but **v1's holder still runs with the user's sessions**. After 20 s without a core (`SUP_LAUNCH_WAIT`) its supervisor starts `<data dir>/core/current` again.

**1. Look, and change nothing.** The v2 window runs `deckhand-core-serve import-v1 --check` from inside its own bundle, **before it writes or starts anything itself**. Today the window writes its guides into `<data dir>/ui/` and makes its runtime folder before it looks for a core (`run_window` in `window/src/app.rs`, which calls `install_guides`), and `--ctl` and `shot --attach` start in ways of their own. In v2 all of that waits for this check. v1's data is recognised by its own files (`workspace.json`, `core.lock`, `instance.lock`, `core/`), and v2's by its record, not by the folder being empty. Nothing is installed yet, so `<data dir>/core/current` is still v1's and its supervisor can only ever start v1's own core.
- **Is v1 alive?** Yes, if either lock refuses `LOCK_EX | LOCK_NB`, or if a `<run>/holder-*.sock` accepts a connection. The check sends no byte on it and releases the locks again.
- **What is running?** The list comes from disk, with no v1 wire:

| Source | Tells |
|---|---|
| `workspace.json` | Open sessions, tabs and folders, and which tabs the holder keeps |
| `handover.json`, if present | Which of those terminals v1 handed over. Its MAC key lives in v1's holder, so it only informs the list and decides nothing |
| `services.json`, and whether each `services/*/run.lock` is held | Services, and which are live now |
| Whether a `jobs/*/run.lock` is held | Jobs whose agent still runs. It keeps that lock even when the core is gone (`src/core/jobs_run.odin:30-31,200-206`) |

A service or job counts as live by the same rules that step 3 stops it by: its lock, or its recorded first process.

If a v1 process is alive but the files name no sessions, the screen says "Deckhand is still running" rather than "nothing is running".

**2. Ask once, always (D1).** One screen shows that list with **Stop them and continue** or **Go back to the previous Deckhand**. If nothing of v1 is alive, the list is empty and the first button is just **Continue**. Only a data dir with no v1 data skips the screen. **The yes is for that list.** v1 goes on working while the screen is open, so the list is read again right before stopping. If a session, job or service has been added, the screen shows it and asks again.

**3. Stop v1: the window, then the core, then the holder.** Before signalling a Deckhand process, it is checked again: our user, same pid and start time, and a Deckhand program.
   1. v1's window, if one is open, is asked to quit, since it starts a core when it loses one.
   2. **v1's core, while its holder still runs.** If the process that holds `core.lock` is the main process of `deckhand-core.service`, that is `systemctl --user stop`, since `Restart=on-failure` would otherwise bring it back. Otherwise, on macOS and for a Linux core that v1 started without the unit (`core_launch`, `scope_launch`), it is a `SIGTERM` to that process.
      - **The order protects data.** v1 saves once more as it stops, and that save needs live terminals: a session with no agent transcript is kept only while one of its terminals runs, and a shell's folder is read from the running shell (`src/core/persist.odin:181-193,214-222,370-379`). With the holder gone first, those sessions would be erased from `workspace.json` before the backup.
      - A stop like this tells the holder it was meant, so the supervisor doesn't start another core (`src/core/holder_adopt.odin:142-158`).
      - The importer waits until the core has exited and it holds `core.lock` exclusively. If the core hangs, the screen says so and offers to keep waiting or go back. It is killed only if the user chooses that.
      - If no core runs, its last save is already on disk.
   3. **v1's holder**, and with it the supervisor. First its children are written down with pid and start time, since it only sends them `SIGHUP` and waits a second (`shutdown` in `src/holder/holder.odin`). Then `instance.lock` is taken exclusively. A child that is still there after a few seconds gets a `SIGTERM`. **A conversation whose agent still lives, or can't be told, isn't resumed** until that process is gone, or two agents would write to it; its tab says so.
   4. A job's agent that still holds `jobs/*/run.lock` is stopped, since it was on the list the user agreed to. So is a process group in `mod-execs` whose first process is still the recorded one, as v1's own next core would do.
   5. Services that outlived the holder (ignoring `SIGHUP`), found by their recorded first process or by their `services/*/run.lock` (fd 100). Because `svc-run` `exec`s into the user's own executable (`src/coremain/svc_run.odin:8-12,105`), step 5 uses v1's own rule for what belongs to a service ([§3.11](#311-managed-services)) instead of the Deckhand-executable check.
   6. **Look again, as in step 1.** v1's core replaces a holder that died (`src/core/holder_recover.odin`), so one may have started in between. Repeat until **both** exclusive locks are held, every `services/*/run.lock` and `jobs/*/run.lock` is free, **and** no recorded service process lives. After three rounds, stop with an error and offer *Go back*.

**4. Import, then install, then start.** With the locks held, import ([§4.4](#44-the-import_v1-module)). Only then run `deckhand-core-serve install`, which writes `<data dir>/v2/core/` and v2's own launchd or systemd entry, and start the core. The importer has to let go of the locks for that, so the new core takes them again and compares the fingerprints before it marks the switch `active` ([the record](#the-switch-has-its-own-record)). If v1 slipped in between, the screen comes back and nothing is lost.

- **Afterwards**, agent tabs resume their conversations by id and shells reopen in their folder.
- **Going back** works from the switch screen, and later from Settings.
  - v1's `update.json` names the old bundle in `backup`, or in `staged` if v1 couldn't rename it. v2 only reads that file. It accepts the bundle only if it sits beside `Deckhand.app` under one of v1's own names, is signed as Deckhand, and is a v1 version.
  - v2 first turns off its own autostart and stops its jobs, services, agents, core and holder. It records `rolled_back`, and only then are the locks free. It then swaps the old bundle with `Deckhand.app` in one atomic rename (`renamex_np` with `RENAME_SWAP`, as v1's `swap_paths` does), starts the relaunch helper to open it, and quits. Only opening the old app isn't enough, since `Deckhand.app` is v2 by then.
  - If no such bundle exists, for example after an install by hand, the button is replaced by the steps to reinstall v1. v2's own updates never delete it; only the user does.
  - v1's own state is as it was at the switch: sessions, settings, job schedules. **Shared content isn't:** skills, job notes, run folders, `editor.json` and `ui/` keep what was done in v2. Memory notes and timeline entries made in v2 stay in v2's store, where v1 doesn't look.
  - v1 doesn't know which jobs v2 ran, so it may run one again. The screen names the jobs that ran since the switch before the user confirms.
- **Remote machines** run the same steps headless (`import-v1 --check`, then `--apply`, which stops v1 in the same order), started from the hub's **Pair again** with the same question. Both run from the staging folder; `install` comes last. Going back means not applying: v1's `core/current` and unit were never touched.
- ***Use previous core*** works only between v2 releases, so it first appears with the second one.

---

## 5. Feature Parity

**The goal is a finished Deckhand: full-featured and working.** Whatever the user or an agent can get done today, they can get done in v2, in v2's way. It isn't a copy of v1: how something works, looks or is named may change, and old formats, names and workarounds go. New features are extra: they are listed apart and never make up for a missing one.

**What this plan changes on purpose is already approved** and never counts as a gap. A row for it says `changed by plan` and names the place:
- no v1 protocol, old command or tool names, mixed versions or old state streams ([non-goals](#non-goals), D12);
- one stop at the switch (D1), machines without SSH links (D2), a view of its own for every viewer (D3, [§3.6](#36-machines-ssh-to-pair-quic-to-work));
- plugins instead of mods, with real panels instead of fixed tables (D8, [§3.10](#310-plugins));
- the CLI first, a few native tools, and compact text by default (D14, [§3.14](#314-agent-surface));
- project apps (D18), asking before some jobs (D19), v1's caps removed ([§3.3](#33-limits)), and anything else a section of this plan says outright.

Only a loss that **nobody planned** is a gap.

`docs/plans/rust-core-parity.toml` (W0-B) has one row for each v1 command, event, window request, view selector, scene, setting and store, for each tool an agent is offered today (Pi extensions and MCP, each now a CLI command, a native tool or both), and for each subcommand of **every** binary: CLI, `deckhand-core-serve`, `deckhand-core` and the mod host. A row says what it became (`kept`, `merged into X`, `changed by plan` with the section or decision, or `legacy` with a reason) and names the test that proves the v2 behaviour. `legacy` needs no test, and means only an old format, name, workaround or inside of v1. Something a person or an agent could do is never `legacy`. `scripts/check-parity.py` fails on a missing row, a finished row without a test that ran and passed, a `changed by plan` that names no real place, or an unplanned loss the user hasn't approved. Open rows are counted after every sub-wave; they fail a lane's own check (`--lane`) and the final gate.

- **The list must outlive v1's source,** because W6-D deletes it. So W0-B freezes what it found in `docs/plans/v1-inventory.json`, at v0.32.3 now (first at v0.32.0). It moves with each v1 release that changes what a person or an agent can do, and only what is new or changed is settled then. While v1's source exists, CI checks source against inventory. Always, it checks inventory against the parity file.
- **What clients take from `state.subscribe` has rows too,** its side effects included. The GPUI window still gets every tab's lifetime, the confirmation tokens and plugin prompts from it, and on attaching the core replays waiting toasts and reopens editor, Markdown and browser tabs (`link_message`, `src/core/window_link.odin`).
- **The window program counts as a binary:** its flags, `--ctl`, `shot`, `check`, and actions that exist only in the window.
- **Every scene gets an owner,** since a scene needs a client and v1's scenes use retired commands such as `connect` and `svc-run`. Window scenes belong to W5-B, browser and phone ones to W5-C, holder and update ones to W5-E, and the rest to W5-F, which also owns the shared runner. Each is rewritten, not just pointed at new binaries.

### 5.1 How parity is enforced
A list of names isn't enough. A command can exist in v2, have a test, and still do half of its job. So a lane is done only when all of this holds:

| # | Rule | Who or what enforces it |
|---:|---|---|
| 1 | **What it does is a row, not only its name.** v1's tests (2,171 in Odin at v0.32.0, plus about 1,090 in the window's Rust and 1,250 in its panels, `web/` and `integrations/`) and the promises in `docs/GUIDE.md` are read as a checklist of what Deckhand does. Each leads to a v2 test, a planned change, or `legacy`. Tests of v1's insides, such as its codecs and handshakes, are marked `legacy` in groups | `check-parity.py`, in every lane, not only at the end |
| 2 | **A second pair of eyes writes the list.** Before a domain lane starts, an agent that won't build it reads v1's source for that domain and adds what neither tests nor docs mention: limits, refusals, defaults, what happens after a restart, **and what a decision leads to**. The list holds every procedure of v1 that decides something, but in a trial on three unread domains a reader still found 19 of 96 behaviours only hinted at or missing | The orchestrator starts no lane without it |
| 3 | **For `kept` rows, the test is tried on v1 first** where the result can be seen from outside. The same scenario then runs on v2, and the *outcome* must match: the file is staged, the session is back, the refusal happens. Names, formats and wording don't count. This shows that the test describes something real. **`Changed by plan` rows are tested against this plan, never against v1** | W0-E's runner. `check-parity.py` wants a recorded v1 pass, or the reason there is none, for `kept` rows only. **A pass on v1 proves nothing about v2:** a row that names a scenario, `changed by plan` included, closes only with a recorded pass on v2 too, for the step that shows it. The release gate runs every scenario again |
| 4 | **The worker can't redefine the job.** A lane fills in a row's test and status, and may mark it `changed by plan` or `legacy` with the reason. An **unplanned** loss or change needs the user's yes. v1's bugs aren't kept: a fix is noted, not asked | `check-parity.py` compares with the branch point and lists every status change in the lane's report. The parity reviewer checks each reason |
| 5 | **One reviewer looks only for what is missing,** in every lane that replaces v1 code and on top of the reviewers listed ([below](#the-parity-reviewer)) | The orchestrator doesn't merge without its table |
| 6 | **No open rows, no merge.** `check-parity.py --lane <id>` must be clean. Each wave's gate shows the user the unplanned losses, if any, by name, and counts for the rest | CI, and the user at the gate |
| 7 | **v1 can't move away unnoticed.** A user-visible change to v1 during the rewrite fails CI until it has a row | The source-against-inventory check |
| 8 | **Finished means working, end to end** ([below](#finished-means-working)) | Each wave's gate, and the release |

#### The parity reviewer
It gets v1's files for the domain, the lane's rows and the lane's diff, **in that order**, and one question: *what could a user or an agent get done before that they can't get done now, and that this plan didn't change on purpose?* Code quality is someone else's job, and so is likeness to v1.
- **It returns a table:** what the v1 files let someone do, and what they protect against, with where v2 does it and which test shows it, or *changed by plan*, *legacy* or *missing*. A verdict without the table doesn't count.
- **It picks five rows** and checks that their tests would fail if the behaviour were gone. The orchestrator tries it by breaking each one.
- **It comes from another provider** than the worker's model, and never helped write the rows.
- A *missing* it finds becomes a new row, so the list grows with each review.

#### Finished means working
Rows prove the parts. This proves the whole, on the real app, with stand-in agents until W6-E and real ones there:
- **A list of journeys,** `docs/plans/rust-core-journeys.md`, written by W0-B from the user guide's chapters **as this plan changes them**. It is a test script for the builders: the parity file says *what* must exist, and this says it works together. The user needn't read it. For example: open a project, run three agents side by side, answer one, review and commit its work; create a job, watch it, open its result; use a phone; pair a Linux machine and work on it; install a plugin; restart in the middle of everything.
- **Every wave's gate runs the journeys that are possible by then.** W6-E runs all of them, on the user's Mac, a Linux machine and a phone.
- **Nothing half-built ships.** At release no command answers *not implemented*, no screen says *not available yet*, no button does nothing, and every feature in the guide can be reached where the guide says. W6-A checks this by script and by going through every screen.

**What this can't catch:** something no test, document or line of source makes plain, such as how a screen feels. That is what the user's own days with it in W6-E are for, and *Go back to the previous Deckhand* stays available.

### 5.2 Core domains
Line counts are v1 production lines at v0.32.0. They add up to all of `src/core`: the earlier audit's count per domain, plus what changed in each file since.

| Domain | Lines | v2 module | Lane | Must keep |
|---|---:|---|---|---|
| State, views | 11,726 | `model`, `views` | W2-A | Per-caller redaction, per-viewer selection |
| Commands, wire, socket | 15,725 | `engine`; `deckhand-protocol`; serve | W1-A, W2-A, W2-D | Confirmations, tokens, event replay |
| Persistence, files | 4,438 | `deckhand-files` | W1-C | Atomic 0600 writes, corrupt files moved aside |
| Projects, files, git | 9,918 | `workspace` | W3-A | Stage, hunk, commit, worktrees, Dry Docks, Trash and restore |
| Documents | 2,574 | `docs`, `viewer`; `deckhand-syntax` | W3-A | Revisioned edits, undo, crash journal, **symbol outline**. Text that was typed, deleted and brought back can be undone (v1 left it). Only the user gives up unsaved text, or whoever wrote all of it (in v1 any agent could) |
| Sessions, tabs, panes | 5,230 | `sessions` | W3-B | Split trees, lazy restore, titles, needing-you order |
| Settings of no other domain | – | `settings` | W2-A | Text size, motion, folders, the setup screen. (Its lines are counted in the first two rows) |
| Notifications | 776 | `sessions` | W3-B | Per-group policy, bursts |
| Harness common | 13,643 | `harness` | W3-C | Detect, install, flags, overlays, hot reload; plus §3.14 E and F |
| Memory, FTS5, Atlas | 17,454 | `memory`, `atlas`; `deckhand-files` | W3-D | Everything in [§3.16](#316-memory): search over notes and chats of all five harnesses, start-up text, error hints, links between projects, locks, undo, read-only SQL for the user and Atlas, `search_chats` |
| Web access, pairing, push | 3,244 | `web`, `comments`; serve edge | W3-E | Cookie plus key, revoke, Web Push, **page comments and Inspect** |
| Window link, tab host | 5,198 | `tabhost`; serve | W2-D, W3-E | Browser and app tools, `no_window` replies; plus §3.15 |
| Terminals, holder client | 7,950 | `terminal`; serve | W2-D, W2-E | Credit, snapshots, adoption, recovery |
| Claude Code | 7,717 | `claude` | W4-A | Accounts, hooks, status, held prompts, panels |
| Codex, Antigravity, Copilot | 5,127 | `agents`, `acp` | W4-B | Homes, per-run hooks and MCP, zstd rollouts, installs, **their terminal tabs**; plus §3.14 E |
| Skills, subagents, instructions | 18,723 | `library` | W4-C | Trust manifests, five-harness export, adoption, tool catalogue, setup templates, instruction plans |
| Plugins, grants, ledger, safety dial | 13,662 | `plugins`, `ledger` | W4-D, W4-I | Approval by hash, capabilities, quarantine, undo, proposals and rejections (W4-D); styling, actions, bars and the emergency pause (W4-I); plus §3.10 |
| Pi, peer mail | 7,619 | `pi`, `mail` | W4-E | Bridge, panels, models, handoff; ask, wait, reply, mute; stored ownership |
| Jobs, services | 10,013 | `jobs`, `services` | W4-F | Cron, steps, limits, watchdog; run lock, group cleanup; plus §3.11 |
| Machines | 5,159 | `machines`; serve edge | W4-G | Mirror, routing, install, login, web pages over a link |
| Updater, usage | 7,598 | `updates`, `usage` | W4-H | Signature, CDHash, swap and rollback; quotas, cost by role |

### 5.3 Outside the core
| Feature | v2 home | Lane | Must keep |
|---|---|---|---|
| CLI, hooks, MCP, status line (6,114 lines) | `deckhand-cli` | W1-G, W2-C | Exit codes, hook latency, everything the MCP tools could do, and `deckhand shot`, which needs no running core. v1 prints JSON by default; in v2 a script asks for it with `--json` |
| Agent interface, status and waiting (new, [§3.14](#314-agent-surface)) | `deckhand-protocol` catalogue; `deckhand-cli`; `deckhand-core::{activity,toolset}`; `integrations/` | W1-A, W1-G, W2-C, W2-H, W5-D | Everything an agent can do today, under one name each |
| Other ACP agents (new, [§3.14 E](#314-agent-surface)) | `deckhand-core::acp_harness` | W4-K | Nothing in v1. Lower priority |
| Agent evals (new, [§6](#agent-evals)) | `tests/agent-evals/` | W5-H | Nothing in v1 |
| Subagents (`pi-subagents`) | The core ([§2.3](#23-deckhands-own-sub-agents-in-place-of-pi-subagents)) | W4-J | Starting, steering, going on, worktrees; what is left out stands in §2.3 |
| Plugin host and `deckhand do` | `deckhand-plugin-host` | W1-F, W2-C | Budgets, isolation, prompts |
| Plugin SDK and `examples/plugins/` | `deckhand-protocol` exporter; `examples/plugins/` | W1-A, W5-G | Every documented extension point has a working example |
| Lifecycle | `deckhand-serve` | W2-D | `serve`, `check`, `install`, `launch`, `web`, `linger`, launchd, systemd, handover, idle exit. `svc-run` is merged into the holder's service children ([§3.11](#311-managed-services)) |
| macOS shims (`src/coremain/core_macos.m`) | `deckhand-serve/src/macos` | W2-D | App Nap; Trash that reports the new path; banners with no window, whose click opens the app |
| Holder | `deckhand-holder` | W2-B, W5-E | §3.4: `hold`, `check` (which it asks itself), and **`relaunch`** with its `successor.sock`; service setup (`run.lock`, `current.log`); the pidfd fallback |
| Linux install and tarball | `deckhand-serve`; `scripts/pack-linux.sh` | W2-D, W6-C | Core, holder, CLI, `pi/`, `claude-code/`; and two things v1 leaves out: **`copilot/`** (from the tarball and the install) and **`deckhand-plugin-host`** (v1 packs its mod host but doesn't install it: `scripts/pack-linux.sh:74`, `src/core/launch_linux.odin:289`) |
| Window, web client, integrations | `window/`, `web/`, `integrations/{pi,claude-code,copilot}` | W2-F, W2-G, W2-I, W5-B, W5-C, W5-D | Every screen, tool and hook |
| Signing and updates | `deckhand-release` | W1-E, W6-C | Key-file rules, `v3` manifest, `tests/scripts/sign-dr.sh`; plus the signed macOS core archive ([§3.6](#36-machines-ssh-to-pair-quic-to-work)) |
| `fake-app` (8 scenes and the window's app-tab tests) | `deckhand-fake-app` | W5-F | The same behaviour over the engine-bridge wire |

---

## 6. Testing Strategy

**Order of work in every lane:** write the contract from the docs and v1's tests, then the check, then the code. A new check must fail on a planted bug.

| Layer | Proves | In a PR | Nightly |
|---|---|---|---|
| **Invariants in code** | `Core::check()` after every turn; O(1) asserts where state is written | Always | Always |
| **Contract tests** | Each parity row's observable result: reply code, view, files, exit code | The lane's filter | All |
| **Properties** (`proptest`) | Round trips, refusals leave state unchanged, undo, parser and codec limits | 30–50 cases | 2,000+ |
| **`World`** (`deckhand-sim`) | Order, crashes, torn writes, slow peers, late and lost answers, full queues, link loss | 20 fixed seeds | Random seeds, then a liveness phase |
| **Formal** | Four Quint traces replayed with `itf`; Z3 on authority, scope matching, the safety dial and capability narrowing | All | All |
| **Fuzzing** (`cargo-fuzz`) | Frame, hello, HTTP guard and resume parsers | Seed corpus | Timed runs |
| **Real OS** | Sockets, PTY, `execve`, fd passing, QUIC, signing, launchd, systemd, TCC | Smokes | Full scenes |
| **Agent evals** ([below](#agent-evals)) | Real agents can do real work through the CLI and the native tools | The part that needs no model, always | Real agents, weekly and before each release (D17) |

**`World`** runs on one thread and never sleeps. It steps a hub core, a remote core, the holder's logic and scripted window, browser and agent clients over simulated `Io`.
- **`always`:** turns commit in order; each request ends once, and an answer that arrived in time is never reported as a timeout; no program is left without an owner; a save reported as done holds the text it was asked to save; no result is seen before its `view_rev`; one link's full queue never delays another's work; delta-built views equal fresh projections; no input byte or command applies twice across a resume; no two owners hold one terminal; no service runs twice; no launch holds a capability its parent lacks; no plugin acts past its capabilities, and its data never appears in an agent's reply; queues stay within bounds. For agents: **never idle, and never finished, while owned work runs**; **a run that finished with warnings is never reported as failed**; each event reaches an agent once, or again with the same id after a crash, and never both in a `wait` and as a notice; a call made with an agent's token never does more than that agent may; `wait` never returns empty while a notice is held; never two live tabs for one conversation, whatever restarts.
- **`sometimes`:** every fault, refusal and recovery path must have been reached, or the run fails. No mode is excused.
- **Replay:** every seed runs twice and the two I/O logs must match. A failure is shrunk and pinned by seed.
- **Liveness:** after the faults, connections heal, all queued work must drain, and **every client that is still connected ends on the newest view**.
- **Independent records:** the simulated clients, holder and disk keep their own list of what was asked, started and saved, and the run is judged against those, not against the core's own projection. U2's prototype lacked this. It passed with a client that stayed one view behind and with every pending answer thrown away.

**What `World` can't cover** gets real tests: `fork` and `execve`, fd passing, TCC, real packet loss and address changes, and browser behaviour.

**v1 tests are a source of cases, not an oracle.** Each of its tests leads to a v2 test, a planned change or `legacy`; tests of its insides are `legacy` in groups ([§5.1](#51-how-parity-is-enforced)). These are kept as data:

| v1 data | Use in v2 |
|---|---|
| `tests/credential-paths/cases.json`, `tests/codex-zst`, `tests/vt-corpus`, `tests/markdown` | Unchanged inputs |
| `tests/persist/fixtures/{current-*,hand-*}.json` | Importer fixtures |
| `tests/authority/matrix.golden` | Starting point for the v2 table; each changed cell is reviewed |
| `tests/cmd/*.cmd` (18 scripts) | Scenarios to re-express as contract tests |
| `tests/job-notes/cases.json` | How a job note is read, checked in Rust (W4-F) and in the window's JavaScript (W5-B) against the same rows |
| `integrations/pi/test/fixtures/scratch-commands.json` | The start of the read-only corpus ([§3.12](#312-sandbox-seams-issue-625-readiness)) |
| `tests/scripts/fake-{pi*,claude,codex,agy,copilot,atlas}*.py` | Stand-ins for real agents |

**Z3 goes from six exports to four:** authority, scope, safety dial and, new, capabilities. Structured ids remove the packing and mirrored-id proofs. W1-A writes the proofs. Only authority can be bound to real data in Wave 1; W2-A binds scope and capabilities, and W4-D the safety dial, when their code exists. Until then those three run on the schema's own examples, and the run says so. The 19-bit tool-fact packing, if kept, is swept over all 2^19 values.

### Named acceptance checks
Open issues that v2 must close, each with a check of its own. All five were open on 2026-12-22; v1 has since fixed the cause of #634. The times are proposals from the audit. W6-B confirms them with the speed gates (D7).

| Issue | Passes when | Built in | Final check |
|---|---|---|---|
| **#634** `deckhand state` takes about 30 s from a Claude tab | It answers within 200 ms on data the size of the user's, from a stand-in Claude tab and from a shell. **v1's cause is fixed in 0.32.0** (#709): `get_state` wrote the key `held` twice for an agent tab kept by the holder, and the CLI skipped a line it couldn't parse until it timed out. Now `write_state` (`src/core/json_write.odin`) writes the holder's terminal as `holder_term`, `held` is only the texts waiting in an agent tab (`claude_tab_json`, `src/core/claude.odin`), and the CLI ends the call at once with *not valid JSON* (`sock_call`, `tools/deckhand-cli/conn.odin`). v1 has a test for each, but none for time. So v2 must still show the 200 ms, that **no** reply of any command holds a key twice, and that a malformed line ends a call at once; the check times the core and the CLI's read apart | W2-C, W4-A | W6-B |
| **#635** 7–62 s freezes on session switches | With every scanned file's `open` stalled for 15 s, a switch still shows within 100 ms, Home included, and no project is scanned because Home has none. The window reads no disk and waits on no core reply on its render thread. A view being refreshed says so (`as_of`, `refreshing`) and never looks empty | W3-B, W4-C, W5-B | W6-B |
| **#537** Jobs page. v1 can already edit in place and show steps, so W0-B first lists what still fails | Edit, run, live step logs, preview and stop work without leaving the page. *Stopped* is not *failed*; stopping during a handoff leaves no blank session; *Run now* reads the changed note; a quiet run says why | W4-F, W5-B | W6-E |
| **#633** No images in Markdown previews in a browser or on a phone | Relative and absolute images show in the window, a browser and a phone. An image the open document doesn't reference, a non-image and an oversized file are refused, for every caller kind. The issue asks for the new read route to be approved first, so W1-A proposes it at the Wave 1 gate | W1-A, W3-E, W5-C | W6-E |
| **#196** Phone parity | On real iOS and Android browsers: panels as a sheet, select and copy terminal text, touch scrolling, the keyboard in every text field, file editing, and reconnecting after sleep and after an update. Notifications work over HTTPS with a documented setup. A failed connection shows a reason and a retry, never a black screen. What the issue lists as desktop-only stays so | W5-C | W6-E |

### Agent evals
Stand-ins prove the wiring. Only a real agent shows whether it finds the right command, reads the answer and recovers from an error. So W5-H builds two parts, because one can be exact and the other can't:

| Part | Checks | Runs |
|---|---|---|
| **1. No model** | For all five harnesses, with stand-ins: the handshake and tool list, names in prompts and skills, reply sizes, and that `wait` never comes back empty | **Required on every PR.** Any miss fails |
| **2. Real agents** | The tasks below, for real, in every first-class harness | Weekly, before each release, and on demand for a PR that changes the agent surface |

**A failure in part 2 stops the release, not a PR (D17).** Claude Code, Copilot and probably Antigravity can't use a local model, so a per-PR run would cover two of the five harnesses, and a model that slips once in twenty runs would fail PRs at random.

**Tasks:** open a tab · read an app tab · wait on a job · spawn a subagent and collect its result · write to scratch while read-only · exchange a message with a peer · answer one narrow question from desk state. The outcome is checked in the core's state and on disk, never by the agent's own word.

**Handshake check, in both parts and before any task:** the version and the tools the agent really registered match its profile, and every command and tool its prompts and skills name exists. A planted copy of December's `bg_wait` mismatch must fail it.

| Measure | v1 baseline, from the audit | Gate |
|---|---|---|
| Tool-call error rate | Pi 3.5% overall (claude-bridge 2.4%, openai-codex 4.9%, others 1.5–4.1%); Claude Code 1.9%; Codex about 4.1%, inferred from text; Copilot not seen | No worse than its row |
| Validation errors on Deckhand's own tools | 30, all from Antigravity | None for a documented alias (part 1). Otherwise within the margin |
| "No such tool" for a Deckhand tool | Part of claude-bridge's 253, most of which were Pi's own `bash` | No text names a missing tool (part 1). Otherwise within the margin |
| Empty waits | 1,859 | None (part 1) |
| Desk state reply | 44 KB on average | Within 8 KB (part 1) |
| Success rate, tokens, turns, wall time | Not measured per task | No worse than the first approved run, set beside one run of the same tasks on the last v1 release |

- **The audit's rates cover everyday work, not these tasks,** so they are a ceiling. After the first approved run, that run is the baseline for every measure.
- **App-tab tasks need a Mac with a screen,** since only the window hosts app tabs. So part 2 runs on a Mac, not on hosted Linux runners. Pi and Codex can use a cheap local model for on-demand runs.
- **Models vary, so each task runs once or twice a week per harness and is judged over several weeks.** The allowed margin comes from repeated runs of one unchanged build. It is written down beside the baseline, and only the user can raise either.
- **Isolation:** accounts made for this, a throwaway home and data folder, a spending cap, and no secrets for PRs from forks. Transcripts are kept as CI artifacts only after secrets are removed.
- **The results write the support table.** `docs/HARNESS-SUPPORT.md` lists each harness, its version, the date and what passed. Nobody edits it by hand.

**A reused script must prove what it ran:** it takes the binary as an argument and logs its hash. Several v1 scripts contain `odin build` or fall back to an Odin path.

---

## 7. Ordered Waves & Disjoint Lanes

**Rules**
- All work is for `feat/rust-core`. **Each lane has its own worktree and its own branch** (`rust/<lane>`), which the orchestrator merges, because git can't check out one branch twice.
- **When a lane may start:** a wave starts when the *previous* wave's exit gate has passed. The orchestrator may start a lane earlier if all it builds on is merged and it shares no file with a lane that is still open; W2-B begins during Wave 1, since it needs only W1-B. Such a lane is merged like any other, and the gates stay where they are. Within a wave, 2B starts when every 2A lane is merged and the **join check** is green. The orchestrator runs it after each sub-wave: `cargo build --workspace`, `cargo nextest run --workspace` and `python3 scripts/check-parity.py`.
- Lanes running together own **disjoint files**. W0-A creates every crate and declares every module, so no later lane edits a `lib.rs` or the root `Cargo.toml`.
- **Shared files have one owner, the orchestrator:** manifests, lockfiles, module roots, `deckhand-serve`'s router, and the scene map `tests/scenes.txt`. A lane that adds or ports a scene names it in its report. The parity file gives every scene to one lane, and that lane owns the scene's own files under `tests/scripts/` too. The core's shared tables need no such edits: W2-A gives every domain one line in the command table, `Model`, the views and the simulator, each pointing at a stub in that domain's own folder. A lane then fills in its own files, `crates/deckhand-sim/src/domains/<domain>.rs` included.
- **A check that needs a lane running beside it is marked *at the join*.** The lane tests against a stand-in, and the orchestrator repeats the check against the real thing before the sub-wave ends. The lane isn't done until that passes.
- **Try first.** A lane with a row in [§9](#9-try-first--risks) answers it before it builds the rest, writes the answer there, and takes the fallback if it fails. A worker doesn't need to ask for that, except where the row says *stop*.
- **Big lanes are split between workers** along folders, in the order given in [Lanes to split](#lanes-to-split). **A part is what one worker builds and tests in about an hour,** so that the first review comes early.
- **How a lane goes:**
  1. **Somebody reads first.** Before anything is built, a model of another provider reads v1's code and the lane's rows, and writes down what is easily lost and what can go wrong between two steps: killed there, two at once, late, twice, gone meanwhile. The builder takes each line up in a test. The parity reviewer checks that list at the end.
  2. **It is built,** and pushed as soon as its own checks are green, so that CI's macOS and Linux run beside the first review and not only before the merge.
  3. **The first review groups its findings by cause.** If three or more have one cause, that part is designed anew before anybody mends a line.
  4. Fixes, a second and last review, and the orchestrator's own check of what that one found.
  5. **From 25 December on the checking goes by the risk** (Waves 3 to 5, and what is left of Wave 2). Pieces of the core's engine, the holder, rights, undo, secrets, recovery after a crash and the way over from v1 get all of it: both reviews, planted faults, long random runs. All others get one review if that approves (a second only if it blocks or finds the design wrong), tests of their contracts and CI, and no sweeps of faults or long random runs; those come over everything together in W6-B. Where the lanes' tables say more, this counts. Which piece is which stands in [the state file](rust-core-state.md).
- **The agent surface ([§3.14](#314-agent-surface)) is one piece of work in six steps:** the catalogue (W1-A), its generator (W1-G), the CLI (W2-C), the core (W2-H), the adapters (W3-C for the trait, then W4-A, W4-B and W4-E, with their `integrations/` side in W5-D), and the evals (W5-H). The core comes before Wave 3 because every domain reports into it. W4-K, the generic ACP fallback, blocks nothing.
- **Two build machines:** a Linux machine builds and tests everything that isn't Mac-only; the Mac has the window, signing, the Keychain, launchd, Mac processes and terminals, and Mac speed. Code that differs by system is checked on both. A result names its system and its commit.
- `cargo` means `devbox run -- cargo`. Lanes run **only the filter shown**: never full suites, and never `scenes --all`. **`BINS`** in a filter stands for `cargo build -p deckhand-serve -p deckhand-holder -p deckhand-cli -p deckhand-plugin-host`. A test that starts another Deckhand binary needs it built first in the same worktree, never a leftover. **A filter that runs no test, or skips one for a missing tool or signing identity, has failed**, and every word in it must match at least one test. Two exceptions: W6-D tests both workspaces, because it deletes files either may read, and W6-E runs the full gate. Only W5-H and W6-E start real agents, through the [agent evals](#agent-evals). U9 does too, but the user runs it or watches it.
- **Frontier** is the strongest available model; **Mid** is a strong mid-tier one. "2 reviewers" means two independent reviewers with different narrow briefs; "cross-provider" means their models come from different providers.
- **Design question:** beside the one about losses, every lane's reviewer is asked: *what here is shaped only by how v1 did it, and what would be simpler?* What a person or an agent can get done stays; how it is done needn't. An ability that may not be worth keeping goes on a list for the user, is built as planned until they answer, and is never cut without their yes.
- **Parity gate:** a lane that replaces v1 code merges only under [§5.1](#51-how-parity-is-enforced), with its own parity reviewer besides the ones in the table. It fills in the test and status of its rows in `docs/plans/rust-core-parity.toml`; the orchestrator merges them.
- **Odin during the build:** normal work until Wave 3 starts, then fixes only. Every user-visible Odin change adds a parity row.

#### Lanes to split
Each of these holds several independent results or tens of thousands of v1 lines, which is too much for one worker. The first part goes first where the others need it.

| Lane | Parts |
|---|---|
| W1-A | 1. Ids, frames, codec, limits · 2. Authority, policy and Z3 · 3. The agent catalogue and `Activity` |
| W2-A | 1. Engine, `Model` and tokens · 2. The simulator · 3a. What is stored of `policy` · 3b. `launch` · 3c. Who may use whom, checked · 3d. The whole matrix and the proofs that bind it · 4. What a client and the core promise each other, and `deckhand-sim stand-in`: the real engine as a program that every client's tests talk to · 5a. What a worker has of files and folders, with one made-up disk that is proved equal to the real one · 5b. The same for git and programs that change something. Every domain that touches files needs 5, so it comes before W3-A, W3-D, W4-C and W4-D |
| W2-B | 1. The logic, against W1-B's traits: links, children, hand-over, supervision · 2. The real system: processes, `execve` and keeper, services' set-up, `relaunch`, the program |
| W2-C | 1a. `deckhand-client`: one link to the core for every program of ours but the window and a browser · 1b. The plugin host: workers, `deck.store`, `do` · 2. The CLI: 2a. one command, output, pages, help · 2b. `wait`, pictures, diagnostics · 2c. the MCP server · 2d. hooks and the status line · 3. The parity runner's side for v2 |
| W2-D | 1. Install, version folders, starting holder and core, `check`, `linger` · 2. `serve`: a. the real `Io`: store, workers, files, logs · b. the writer loop, `core.sock`, links, hello, tokens · c. attaching to the holder, idle, quitting, a successor and the way back · d. `web` from a server's shell, macOS shims. a and b side by side, c after both |
| W2-G | 1. The web client: a. its link, copy of the views and requests · b. documents and editor · c. all other screens · d. terminals · e. the whole page, then v1's link goes. b, c and d side by side after a · 2. Pi's `lib/protocol.ts` and its suites |
| W2-F | 1. Finding, checking, installing and starting a core; the login environment; no `pre_exec` · 2. The session: one link, the views, requests, streams, calls · 3. The watcher, the size of every pane, `--ctl` · 4. The window on it |
| W2-E | E1. The emulator · E2. Viewers: pictures, credit, sizes, typing · E3. The child behind it: starting, output, the same screen after a crash · E4. A starting shell · E5. Children over pipes · E6. The real holder in the simulator · E7. Replacing and recovering a holder, and the row's proofs together. E1 needs nothing, E3 and E5 the holder's link (W2-D 2c) |
| W3-A | D1. A document's text · P1. Projects, checkouts, reach · P2. Tree, finding, searching, watching · P3. New, move, copy, Trash · P4. Git · P5. Worktrees and Dry Docks · D2. A document on the disk: saving, the crash journal, recovering, syntax, images · V. `viewer`. D1 needs nothing; the others W2-A 5; V needs `sessions` |
| W3-D | M1. Who sees and changes what · M2. Chats and the index, with U7 · M3. Notes and forgetting, as rows of the store · M4. Search, open, SQL · M6. Timelines and their summaries · M5. Start-up text and error hints · A. What Atlas is started with. M3 needs the first part of W4-D; Atlas's session waits for W3-B and W3-C |
| W4-B | 1. The shared ACP client · 2. Codex · Antigravity · Copilot |
| W4-C | C1. What a file says, scope, scans · C2. Skills and trust · C3. Taking over and giving back · C4. Subagents' profiles · C5. Tools and templates · C6. Instructions · C7. What a session is given, for each of the five harnesses · C8. Checking a skill's commands. C1 needs W2-A 5a, the rest W4-D's first two parts too |
| W4-D | L1. A change from its beginning to its end, undo, the check · L2. Proposals · L3. Grants, their groups, policy's history, the proof. L1 comes before all that changes the library or a note |
| W4-F | `jobs` · `services` with the login agent |
| W5-B | 1. Cut-over and native host · 2. Settings · 3. Jobs · 4. Plugins, Services and Machines |
| W5-D | Pi · Claude Code · Codex, Antigravity and Copilot |

### Wave 0: Foundations
*0A: W0-A, W0-B, W0-D, W0-E and W0-F in parallel.*

There is no experiment lane. Each unproven part is tried first by the lane that builds it ([§9](#9-try-first--risks)).

**What may start:** all of it. The GPUI window is on `main` and in 0.32.0, so W0-A may move files out of `window/`, W0-F may run its browser scenes, and W0-B takes its frozen inventory from the tag.

**Between the merge and W0-A:**
1. **Met:** the stable GPUI release is 0.32.0, tag `v0.32.0` (`f01ccf0c2`). **In work:** its speed numbers, and two builds kept from that tag, because after W6-D nothing can make them: a **last-v1 updater for tests** (W6-C) and a **core with test hooks** for the parity runner (W0-E). The core is kept from `v0.32.3` too; the updater's code is the same there.
2. **Met** (2026-12-23): this plan's counts, paths and line numbers are checked against the tag, and the plan is committed so that every worker reads the same version.
3. Have ready: the Mac signing identity and a throwaway Linux machine with a real user service manager. W4-G needs a second real machine later.

| Lane | Goal and owned files | Prove first | Narrow filter | Model · review |
|---|---|---|---|---|
| **W0-A Workspace** | Root workspace, 15 crates and all module stubs. Move `ghostty-sys` and the `trust` code out of `window/` and fix its imports. Lints, `deny.toml`, boundary check, CI jobs, the `release-cli` profile, the SQLite flags, and `cargo nextest` writing its results as JUnit XML (`.config/nextest.toml`), which `check-parity.py --ran` reads. `ghostty-sys/build.rs`, CI's window job and `test_window` in `build.sh` assume its old place (`-p ghostty-sys` inside `window/`), so all three change with it. The window's own workspace, `Cargo.lock` and vendored patches stay as they are.<br>**Owns:** `Cargo.{toml,lock}`, `.cargo/config.toml`, `.config/nextest.toml`, `clippy.toml`, `deny.toml`, `rust-toolchain.toml`, `rustfmt.toml`, `devbox.*`, `crates/**` (stubs), `window/**` (moves and imports only), `scripts/check-rust-boundary.sh`, `scripts/check-rust.sh`, `tests/check-rust-boundary-test.sh`, `.gitignore`, `.github/workflows/ci.yml`, `.github/scripts/ci-lanes.sh`, `.github/actions/setup/**`, `test_window` in `build.sh` | 1. The window still builds and passes with the same GPUI versions, on all three systems CI covers (Linux and Windows run only at night or when the workflow is started by hand, so start it by hand), and a change in a shared root crate runs the window's CI too.<br>2. Every boundary rule fails on its planted violation, a leaf crate that depends on `deckhand-core`, a new `pre_exec`, and a v1 name in a file that isn't on the starting list included.<br>3. Building the core or holder with `release-cli` fails | `cargo build --workspace` · `cargo nextest run -p ghostty-sys` · `cargo build --manifest-path window/Cargo.toml` · `cargo test --manifest-path window/Cargo.toml -p deckhand-wire -p deckhand-core-client` · `tests/check-rust-boundary-test.sh` | Frontier · 1 reviewer |
| **W0-B Parity list** | The parity file and its check; the frozen inventory ([§5](#5-feature-parity)); the store inventory (§4.3); the v1→v2 command map; the v1→v2 agent tool map (CLI command, native tool, both, `harness_local`, or an approved drop); what clients take from `state.subscribe`; an owner for every scene; the [journeys](#finished-means-working).<br>**Owns:** `docs/plans/rust-core-parity.toml`, `docs/plans/v1-inventory.json`, `docs/plans/v1-logic.json`, `docs/plans/rust-core-journeys.md`, `docs/plans/rust-core-proposals.md`, `scripts/check-parity.py`, `scripts/parity_inventory.py` | 1. The check fails when a `COMMAND_SPECS` row, an agent tool, a binary's subcommand, a window-only action, a state section, a store name, a scene, a v1 test or a promise in `docs/GUIDE.md` is missing.<br>2. With v1's source taken away, the check still finds a missing row.<br>3. A removed or reworded row, an unplanned loss without approval, a `changed by plan` that points nowhere, and a `kept` row with neither a v1 pass nor a reason each fail | `python3 scripts/check-parity.py --self-test` | Frontier · 1 reviewer + user (drops) |
| **W0-D Fixtures** | A synthetic v1 data dir with every store, holding no real user data, plus broken ones: cut short, corrupt, with an unfinished SQLite log, a job stopped mid-run, a session with only a shell; the read-only corpus ([§3.12](#312-sandbox-seams-issue-625-readiness)).<br>**Owns:** `tests/import-v1/**`, `tests/readonly-corpus/**` | 1. Every store in §4.3 is in the fixture, and v1's own code reads it without complaint.<br>2. Every corpus row has both verdicts, and none holds a real host, home path or project name | `python3 tests/import-v1/make.py --check` · `python3 tests/readonly-corpus/check.py` | Mid · 1 reviewer |
| **W0-E Parity runner** | One scenario, two cores ([§5.1](#51-how-parity-is-enforced), rule 3): a small format for steps and expected results, a side that drives a real v1 build in a throwaway home with stand-in agents, and the same interface for v2, filled in from Wave 2 on. It takes v1 as a program, so the kept last v1 build still works after W6-D. **That must be a build with test hooks:** a release build finds the user's real data dir whatever `HOME` says (`data_home`, `src/core/platform.odin`), so the runner refuses to start one.<br>**Owns:** `tests/parity/**` | 1. Twenty scenarios from different domains, a restart, a refusal and a saved file among them, pass on v1.<br>2. A planted difference in each kind of result (reply, view, file, exit code) fails.<br>3. It never touches the user's data dir, sockets or agents, and refuses a v1 build without test hooks | `python3 tests/parity/run.py --core v1 --case NAME` · `python3 tests/parity/run.py --self-test` | Frontier · 1 reviewer |
| **W0-F Browser engine update** | The overdue Chromium update, as a small step of its own, first thing now that the GPUI window is on `main`. `vendor/cef/VERSION` has stood at 156.0.15 (Chromium 156.0.8078.80, built 2026-10-31) since the first public commit. That is older than Chrome's fix of 2026-11-09 for CVE-2026-125350, which was being exploited.<br>**1. Update:** take the newest stable CEF build for `macosarm64` that holds the fixes for all flaws known to be exploited, shown from Chrome's release notes. On 2026-12-22 the newest were 158.0.7 (2026-12-03) and, on the older 156 line, 156.0.35 (2026-12-14). Follow *A bump* in `docs/BROWSER.md` §1.6.<br>**2. Weekly check, without a model:** `scripts/check-cef-pin.py` compares the pin with CEF's public build index. It fails when the pinned build is over 30 days old by the index's date, so editing the file doesn't reset its age, or when a newer stable build with security fixes has been out for over 7 days. A build counts as that if it was built **later** and has a higher Chromium version, because the index doesn't say what it fixes and a higher number alone can be the older build (158.0.7 against 156.0.35). No answer from the index is a failure too.<br>**Merges to `main` in a PR of its own** (user, 2026-12-22; the merge itself needs their go-ahead, like any other), then into `feat/rust-core`: GitHub runs scheduled workflows only from the default branch, and otherwise today's users keep the old Chromium until v2 ships.<br>**If CEF's C API changed,** the orchestrator lends it `src/native/cef_*` and `window/crates/deckhand-browser/**` once W0-A's moves are merged.<br>**Owns:** `vendor/cef/VERSION`, `scripts/fetch-cef.sh`, `tests/scripts/fetch-cef-test.sh`, `scripts/check-cef-pin.py`, `tests/check-cef-pin-test.py`, `.github/workflows/cef-pin.yml`, `docs/BROWSER.md`. | 1. Before the update, the check is red on today's pin, for both reasons.<br>2. With a recorded index it is green on a fresh pin, and red at 31 days, at 8 days behind a newer build, and with no index.<br>3. The browser scenes pass on the new build, and its checksum is ours | `python3 tests/check-cef-pin-test.py` · `python3 scripts/check-cef-pin.py` · `tests/scripts/browser.sh` | Mid · 1 reviewer |

**Exit gate:** W0-A, W0-B, W0-D and W0-E are merged and green, and unplanned losses are approved or none are left. W0-F is merged and its check is green.

### Wave 1: Leaf crates
*1A: W1-A to W1-F in parallel. 1B: W1-G, which reads W1-A's catalogue.*

| Lane | Goal and owned files | Prove first | Narrow filter | Model · review |
|---|---|---|---|---|
| **W1-A Protocol** | Commands, results, events, views, ids, frames, hello, error codes, authority table; `limits` for its own frames and untrusted JSON; `view_rev` on results; the `.Plugin` and `.Agent` envelopes and both approval records; the `plugin.toml` and service spec types; sandbox seams 1–4 ([§3.12](#312-sandbox-seams-issue-625-readiness)); agent policy/scope schema and standing approvals ([§3.13](#313-configurable-agent-policy--scope)); **one design review of all commands**, once they and the authority table are together and before the catalogue is written; **the agent-surface contract** ([§3.14](#314-agent-surface)): `Activity`, `wait`, `ask_user`, notices, **the catalogue** (commands, budgets, authority, argument aliases, tool profiles, `harness_local` tools and the generator's contract), each agent's `confinement`, refusals that name their setting, quota outcomes, and the integration hello; the image route of #633; pane sizes pushed by every client, a start's pane size, and the document revisions a close, reload, quit or update was approved for ([§3.2](#32-the-core)); `deckhand-gen` with its exporters for schema, TypeScript, `deckhand.d.ts` and Z3.<br>**Owns:** `crates/deckhand-protocol/**`, `schema/v2/**`, `tests/formal/smt/**`, `tests/formal/package.json` (W1-G adds the agent outputs later) | 1. Any value round-trips; hostile JSON is refused within bounds.<br>2. Every v1 command maps to a v2 one or an approved drop.<br>3. A flipped authority row or trust-root bypass fails Z3, with no Odin program in the run.<br>4. Changing a plugin-visible type without regenerating `deckhand.d.ts` fails.<br>5. `Caller::Sandboxed` is refused every command by default, new ones included.<br>6. A `GuestPath` can't be passed as a `HostPath` (compile-fail test).<br>7. A profile hashes the same whatever its key order; an unknown field is refused.<br>8. A forwarded-port header can hold a port and nothing else.<br>9. No value of `Activity` with a held task has the state `Idle` or `Exited(Done)`, and `Done` with warnings never maps to a failure, over all small cases. A timer never holds one, and overlapping states follow the order of §3.14 A.<br>10. A catalogue entry without an authority row, a budget or an example fails the build. So does a second name for the same idea, and a native tool that is neither a CLI command nor `harness_local`, and a command that can start a program without being marked so.<br>11. Every refusal a setting could lift names one that exists, and trust-root refusals name none. Every error code has a next step.<br>12. `SandboxProfile` can express "project read-only, scratch writable, `core.sock` reachable" | `cargo nextest run -p deckhand-protocol --all-features` · `cd tests/formal && npm run test:smt` | Frontier · 2 cross-provider reviewers (API shape and agent surface; authority) |
| **W1-B Trust, holder wire, OS** | Peer and code identity with the `kernel`/`secframework` split; Holder v2 frames, their `limits`, child kinds (seam 7, `Stdio` included) and state; poll loop, framed sockets, wake fds, fd passing, PTY, CPU time of a process group (for stall evidence); **the I/O traits the holder is written against**, fixed here so that W2-A's simulator and W2-B can be built at the same time.<br>**Owns:** `crates/{deckhand-trust,deckhand-holder-wire,deckhand-os}/**`, `schema/holder-v2.json`, `tests/sign-dr/**`, `tests/scripts/sign-dr.sh` | 1. A malformed state is refused whole.<br>2. Code limited to `kernel` can't call Security.framework (compile-fail test).<br>3. No received fd leaks across `exec`.<br>4. An unknown or reserved child kind, or an unknown confinement field, is refused.<br>5. The wire can say what U10 settled: a version in `HELLO` and `WELCOME`; byte offsets both ways; input accepted and written; the ends of input and process; keys chosen by the core; a failed start; `CLOSE_INPUT`; one `CONFIRM` that frees and starts; `RELEASE` that kills; an opaque mark of the store; `UPGRADE` with the new file's path, from the attached core only; `REFUSED` with a code, key 0 for the link itself. All state but the links is in the handoff.<br>6. Two different wire versions speak the lower one, and an old holder reads a child record with new fields, and the reverse.<br>7. Every number and length is bounded; so is how much, and how long, `HELLO` reads from older connections, and how long a core waits for `WELCOME` | `cargo nextest run -p deckhand-trust -p deckhand-holder-wire -p deckhand-os` · `tests/scripts/sign-dr.sh` | Frontier · 2 reviewers (security; `unsafe`) |
| **W1-C Files and stores** | Bounded I/O, atomic writes, credential refusal, parsers, transcript decoders, the SQLite build check, clean SQLite schemas with foreign keys (memory, plugin store), the package hash and package copies, the shared `accounts.json.lock`, the `git` launcher and copy-out helper (seam 9). **Part 2: `secrets`,** the one place that takes secrets out of what a program printed, before it is kept or shown (tasks and results, jobs, services' logs, memory, the core's own logs, plugins' programs): v1's three lists in one, colours taken out first, hidden before it is cut. **The credential rules are one module that needs neither SQLite nor zstd** (crate features `sqlite` and `zstd`, on for the core), so the window can use the same one instead of its copy in `deckhand-find/src/guard.rs` (W5-B). **The save of a user's file** keeps v1's file steps (`save_look`, `save_holds`, `save_is` and `save_commit` in `src/core/doc_service.odin`, #709): the new text goes to a temporary file beside the target and is synced; it is *swapped* in, never renamed over; what came out is looked at with `lstat` and, if it isn't what was read, goes back; a missing target is made with an exclusive rename. Permissions only ever get narrower, and are never set through a link. The result says whether the file is saved, untouched, or kept beside it under a name the user is told. Each step has a hook, so a test can act as another program there.<br>**Owns:** `crates/deckhand-files/**` | 1. Every `cases.json` path gets its recorded verdict: credentials are refused **before** a read, and the 18 harmless ones are allowed.<br>2. A crash at any write step leaves the old or the new file. **Another program that writes, replaces, links, deletes or changes permissions at any step of a save never loses its version** (v1's cases: `src/core/doc_service_test.odin`), except where v1 can't help either: on a disk that can't swap, and through a handle opened before the save.<br>3. All `tests/codex-zst` files decode in bounded memory.<br>4. Untrusted SQL can't write, attach or load.<br>5. Node and Rust editing `accounts.json` together lose nothing.<br>6. Changing, adding or renaming **any** package file changes its hash.<br>7. A planted `core.fsmonitor`, hook, submodule or redirected `.git` in an untrusted folder never runs a program or changes which repository is read.<br>8. Copy-out refuses symlinks, special files and anything over its limits.<br>9. `PRAGMA compile_options` lists all six options of [§2.2](#22-crate-choices), the SQL function `load_extension` doesn't exist, and foreign keys are on for every connection | `cargo nextest run -p deckhand-files` | Frontier · 2 reviewers (data safety; SQL) |
| **W1-D Syntax** | Highlighting and symbol outline for every vendored grammar.<br>**Owns:** `crates/deckhand-syntax/**` | Spans and symbols for one sample per grammar; a cancelled parse sends nothing | `cargo nextest run -p deckhand-syntax` | Mid · 1 reviewer |
| **W1-E Release signing** | `v3` manifest, Ed25519, CDHash, `update-sign`; checking a signed core archive for either system before unpacking it.<br>**Owns:** `crates/deckhand-release/**` | 1. A changed byte in the zip, manifest or CDHash is refused.<br>2. A published v1 release's `.sig` verifies, since the format is unchanged.<br>3. A core archive for the wrong system or architecture, an older version, or one holding a link or `..` is refused before anything is written | `cargo nextest run -p deckhand-release` | Frontier · 1 reviewer (crypto) |
| **W1-F JS sandbox** | QuickJS-NG binding, memory guard, prelude, budgets. `guard.c` is read from `src/js_sandbox/` until W6-D moves it. The prelude and the conformance fixture are v2's own since W2-C.<br>**Owns:** `crates/deckhand-plugin-host/src/sandbox/**`, `crates/deckhand-plugin-host/build.rs` | 1. Every escape and leak case in `src/js_sandbox/js_sandbox_test.odin` stays closed.<br>2. The conformance fixture passes here and in the window's engine | `cargo nextest run -p deckhand-plugin-host sandbox` · `cargo test --manifest-path window/Cargo.toml -p deckhand-shell conformance` | Frontier · 2 reviewers (sandbox; `unsafe`) |
| **W1-G (1B) Agent surface: generator** | [§3.14 B](#314-agent-surface): `deckhand-gen`'s agent outputs. The CLI's command table and help, Pi and MCP tool schemas for each profile, skill templates, next steps, and the command reference. The outputs stay in `schema/v2/agent/` until the lane that owns each destination generates into it.<br>**Owns:** `crates/deckhand-protocol/src/gen/agent/**`, `crates/deckhand-protocol/templates/**`, `crates/deckhand-protocol/tests/gen_agent.rs`, `schema/v2/agent/**` | 1. Two runs give the same bytes, and a hand edit fails `--check`.<br>2. Renaming a command changes every surface, or fails the build where a template still names the old one.<br>3. For every catalogue entry, the same arguments given to the CLI, the MCP schema and the Pi schema make the same command.<br>4. Every profile has at most 12 tools and 16 KB of definitions, and one tool too many fails, the profile for an agent without a shell included.<br>5. Each next step names only commands that exist, spelled for the CLI or for the tool.<br>6. Every row of W0-B's agent tool map resolves to an entry | `cargo nextest run -p deckhand-protocol --all-features --test gen_agent` · `cargo run -p deckhand-protocol --features export --bin deckhand-gen -- --check` | Frontier · 2 cross-provider reviewers (agent experience; schema and authority) |

**Exit gate:** generated schema, types, CLI help, tool definitions and skills committed and stable, every crate green on macOS and Linux, and the user has approved the image route of #633.

### Wave 2: Core, holder and first attach
*2A: W2-A, W2-B and W2-C. 2B: W2-D and W2-H. 2C: W2-E, W2-F and W2-G. 2D: W2-I.*

| Lane | Goal and owned files | Prove first | Narrow filter | Model · review |
|---|---|---|---|---|
| **W2-A (2A) Engine and `World`** | `Model`, `turn`, gates, confirmations, deadlines, slots, pending requests, view deltas and `view_rev`, per-link inboxes, bounded worker queues, `limits.rs`, the simulator, with a scripted holder until W2-E; one line per domain in every shared table, each pointing at that domain's stub; **the token store** ([who gets a token](#who-gets-a-token-of-its-own)); `launch` and `policy` (seams 5 and 6 + [§3.13](#313-configurable-agent-policy--scope) agent policy & scope evaluation); `settings`, which holds what no other domain does.<br>**Also builds** the check of which domain uses which ([§3.1](#31-two-workspaces-16-crates)), with a planted violation for each part of the rule.<br>**Owns:** `crates/deckhand-core/src/{model,engine,views,launch,policy,settings,limits.rs,tables.rs}`, `crates/deckhand-sim/**` (W2-H adds `src/agents/**` and W2-E `src/holder/**` later), `schema/smt/{scope,caps}.json` | 1. Every `always` in §6 that needs no terminal or machine link holds.<br>2. The full authority matrix and every `(role, preset/custom, scope)` policy combination matches the table.<br>3. Each seed replays identically. `cargo check` after a one-domain edit is timed, and the split of `memory` and `library` is decided from it.<br>4. Every limit does what it says when full, each worker queue's overflow rule included.<br>5. What an agent starts, a tab or a remote agent included, never has more capabilities or scope than it has, a confined agent starts only confined ones, and no setting delegates a trust-root command; the Z3 proofs pass and fail on mutants.<br>6. A domain can't start a program without a `LaunchPlan` (compile-fail test), and a sandbox placement is refused.<br>7. **No handler waits:** the engine has no call that can wait inside a turn, and a command that arrives during a pending request runs in its own turn, in its link's order. Close-while-saving, type-after-approval and a changed target are refused or asked again, never lost.<br>8. **Pending:** a generic pending request registered in one committed turn is resolved by a later turn; reply, timeout and cancel in any order complete it once (the real `wait`/`agent.reply` race is tested in W4-E). These faults, planted on purpose, are caught: an answer in time thrown away, a client left one view behind, a start whose tab closed first and a save that left out unsent text.<br>9. **Saturation:** with every other inbox, worker queue and wake fd full, the window's answer still ends its pending request, and its next command waits no more than one round.<br>10. **Tokens:** after a core restart, one whose process still lives keeps the same rights, and one whose process is gone, or whose pid was reused, is refused. An unbound one does nothing.<br>11. **Lost answers:** a client that asks for a request's outcome gets `running`, `done`, `not_run` or `unknown`, stored before it is said and the same each time, and the command never runs twice, with the core killed before, during and after it. The rules of §3.4 for a power cut hold in `World`, which can take back every unsynced commit: no outside work twice, a new epoch after a reboot, a restore and a cleaning, and `unknown` for a missing id of an earlier one.<br>12. **Failures:** a panic at any point of a turn that did something ends the core, and the next one starts from the last committed state. A state file that can't be written refuses the command and shows nothing; one that can't be read never counts as empty | `cargo nextest run -p deckhand-core engine views limits launch policy` · `cargo run -p deckhand-sim -- --suite pr` · `cd tests/formal && npm run test:smt` | Frontier · 2 reviewers (ordering and determinism; authority and redaction) |
| **W2-B (2A) Holder** | §3.4 with **terminal, service and stdio children**, service setup (`run.lock`, `current.log`), the pidfd fallback, the `relaunch` helper, and the lock descriptor of [§4.4](#44-the-import_v1-module). Its logic uses W1-B's traits, so `World` can step it.<br>**Owns:** `crates/deckhand-holder/**` | 1. No two owners of one terminal, by exhaustive small-scope search and the replayed handover trace.<br>2. One thread at `fork`.<br>3. A keeper that adopted refuses `UPGRADE` and supervision.<br>4. A service keeps its pid and loses no log line across a core crash and an upgrade. A stdio child keeps its pid too, and no byte on its pipes is lost or repeated. U10's wire tests hold on the real holder, with a kill during `execve` and the real dry run; children on one link share it fairly.<br>5. A refused child kind or confinement field starts nothing (seam 7).<br>6. **pidfd failure:** with `ENOSYS`, `EPERM` and `EMFILE` injected, the exit of an own and an adopted child of every kind is still noticed. A live one, or one with an unreadable `/proc`, is never marked ended. This carries `src/holder/holder_test.odin:1292-1321`.<br>7. **`relaunch`:** the wrong user, pid, executable or signature gets no secret, and the right peer after it does. The secret is wiped, never appears in argv, the environment or a log, and expires.<br>8. A second start of a service whose `run.lock` is held is refused.<br>9. The lock descriptor survives a core restart and an upgrade, and no child inherits it | `cargo nextest run -p deckhand-holder` | Frontier · 2 reviewers (`unsafe` and fds; protocol) |
| **W2-C (2A) CLI and plugin host** | **The default agent interface** ([§3.14 C](#314-agent-surface)): every catalogue command, compact text and `--json`, paging, `deckhand help`, next steps, fenced outside text. Also hooks, `deckhand mcp --profile <harness>`, status line; workers, `deck.store` and `do`. `deckhand diagnostics` works again: v1's reads a file that nothing writes any more; v2's prints the last lines of the core's, the holder's and the window's logs, cleaned of secrets.<br>The parity runner learns to drive v2 through this CLI and to record what passes.<br>**Owns:** `crates/deckhand-cli/**`, `crates/deckhand-plugin-host/src/{main.rs,worker,run_do}/**`, `tests/parity/run.py`, `tests/parity/v2.py` (new) | 1. Exit codes and MCP tools match the parity rows, against a scripted core.<br>2. Hook start-up is no slower than v1.<br>3. A worker dies with its core.<br>4. The separately built `release-cli` (`panic = "abort"`) binary passes the CLI tests.<br>5. MCP lists exactly the profile's native tools that the core allows its token, and answers the listing only after registration finished or failed by name.<br>6. A reply of many megabytes is read in linear time, and a line that isn't valid JSON ends the call at once with an error that says so (#634).<br>7. No default output passes its budget, and following the cursor gives back the whole, as text and as `--json`.<br>8. `help` works with no core. With one, it lists only what the token may use.<br>9. Text from a page, app or peer can't close its fence.<br>10. The token never appears in argv or in any output.<br>11. The binary links no SQLite, JS engine, Tokio or schema library.<br>12. `deckhand do` never gives a script a capability or scope its caller lacks, whatever it asks for.<br>13. `deckhand wait` killed after printing and before confirming repeats the event with the same id and never loses it | `cargo build --profile release-cli -p deckhand-cli` · `DECKHAND_CLI_BIN=$PWD/target/release-cli/deckhand-cli cargo nextest run -p deckhand-cli` · `cargo nextest run -p deckhand-plugin-host worker run_do` | Frontier · 2 reviewers (agent experience; process and token safety) |
| **W2-D (2B) Serve and lifecycle** | Real `Io`, the writer loop, `core.sock`, links over any `ByteStream` (seam 8), hello and tokens, slow-client handling, v2's own lock, launchd, systemd, v2 handover, version folders under `<data dir>/v2/core/`, v2's names of [§4.1](#41-rule), the Linux install with the plugin host and `copilot/`, macOS shims.<br>**Owns:** `crates/deckhand-serve/src/{main.rs,io,link,launch,handover,versions,macos}`, `crates/deckhand-serve/tests/{hello,lifecycle}.rs`, `tests/linux-systemd-check.sh` | 1. The hello matrix below, its two edge rows **on the wire only**.<br>2. **Saturation, not just throughput:** with one client stalled and another flooding, all queues at their bounds and the wake pipe full, a third client's command and the window's answer to a pending request still finish in time.<br>3. A failed successor falls back.<br>4. `linux-systemd-check.sh --real` starts the unit through `launch` instead of the retired `connect`. It fails unless the install holds an executable `deckhand-plugin-host` and `copilot/`, and `deckhand do` succeeds against the running core.<br>5. `install` never touches a v1 path or service.<br>6. The same link code passes its tests over a Unix socket and a pipe pair | `BINS` · `cargo nextest run -p deckhand-serve --test hello --test lifecycle` · `tests/linux-systemd-check.sh --real target/debug/deckhand-core-serve` (Linux CI only: it needs `sudo` and a real user service manager) | Frontier · 2 reviewers (trust; OS integration) |
| **W2-E (2C) Terminals and stdio children** | Emulators, credit, snapshots, fair budget, adoption; the core's side of `Stdio` children ([§3.4](#34-holder-v2)), which W4-B builds on; the real holder in `World` instead of the scripted one.<br>**Owns:** `crates/deckhand-core/src/terminal/**`, `crates/deckhand-serve/tests/{terminals,stdio}.rs`, `crates/deckhand-sim/src/holder/**` | 1. After `kill -9` on the core, an adopted terminal shows the same screen.<br>2. One flooding terminal doesn't slow another's echo.<br>3. Throughput no worse than v1.<br>4. The viewer that last typed or focused sets the size (D3).<br>5. A terminal opened from any client starts at the size of its pane, read by the program as it starts, also right after a split, a font change or attaching. One without a viewer starts at the saved or default size.<br>6. **A starting shell** ([§3.2](#32-the-core)): with a slow program in the startup files of zsh, bash and dash, the shell is `Starting`, not `Running`; text sent to it arrives once, at the prompt; a program that a startup file leaves open becomes `Running`; a startup file's `read` never gets the text; a program that replaced the shell with `exec` isn't a prompt; typing first refuses the text; killing the core meanwhile changes none of this.<br>7. **Stdio:** U10's matrix on the real store: with the core killed at every point, half-way through a message included, every message in both directions is acted on once. A full buffer pauses the child and loses nothing. Many small messages in one read may share a commit. A waiting prompt goes out only when the read that ended the one before is dealt with whole, never to a child whose end the core knows.<br>8. With kept sessions off, children end with the core | `BINS` · `cargo nextest run -p deckhand-core terminal` · `cargo nextest run -p deckhand-serve --test terminals --test stdio` · `cargo run -p deckhand-sim -- --suite pr` | Frontier · 2 reviewers (VT and speed; process safety) |
| **W2-H (2B) Agent surface: core** | [§3.14](#314-agent-surface) A to D: the `Activity` store and its one `report` entry, `wait`, `ask_user`, the notice stream, stall evidence, the commands and native tools per caller, output budgets, selectors and paging.<br>**Owns:** `crates/deckhand-core/src/{activity,toolset}/**`, `crates/deckhand-sim/src/agents/**` | 1. **In `World`: never idle or finished while owned work runs**, and finished with warnings is never reported as failed, with reports lost, late, repeated and out of order.<br>2. No other module can set a state (compile-fail test).<br>3. `wait` returns every task that finished since the last one, with exit code and last lines, also when it ended just before the call. It never answers "nothing" while a notice is held.<br>4. Each event arrives once and never both ways, with `wait`, the end of a turn and the notice in any order. When the link drops before the confirmation, it comes again with the same id.<br>5. A command that prints, or uses CPU in its own process group, never raises attention, however long it is open. A stalled one raises it once. A timer, a detached server and a task whose process isn't known never do.<br>6. For every caller, role and scope, the native tools and the commands in `help` are exactly those the authority table allows, within the profile. A child's token never does more than its parent's, and dies with the child.<br>7. No reply exceeds its budget, and following the cursor gives back the whole.<br>8. A harness that can't be sent notices gets each event from `wait` or its next hook, and nothing claims it was confirmed before that.<br>9. `notice.post` is taken once in 5 s from each plugin, each agent, and all scripts together, and one of them never uses up another's turn | `cargo nextest run -p deckhand-core activity toolset` · `cargo run -p deckhand-sim -- --suite pr` | **Frontier** · 2 cross-provider reviewers (truth of status and delivery; tool API and authority) |
| **W2-F (2C) Window: link and launch** | Replace `deckhand-wire` with `deckhand-protocol` in the link and the start (the crate itself stays until the last screen has moved, W2-I or W5-B); move transport and watcher into `deckhand-core-client`; one viewer slot; **the size of every pane, sent on attach and on each change of layout, font or scale.** At v0.32.0 the *core asks* instead: it waits for the window's answer to `term_fit` before the program starts (`window_term_fit` in `src/core/window_hooks.odin`, `term_fit` in `window/src/surfaces.rs`). v2's core never waits for a window ([§3.2](#32-the-core)), so the window must have sent it; the sum in `term_fit` stays, its cases included (a pane not on screen, a session's only tab); v2's paths of [§4.1](#41-rule). **Replace all three `pre_exec` calls with `posix_spawn`** (`POSIX_SPAWN_SETSID`, default signals, empty mask): `launch_direct` in `window/crates/deckhand-core-client/src/launch.rs` (bridge thread), `run` in `login_env.rs` beside it, and the path for Unix other than macOS in `window/crates/deckhand-app-tab/src/process.rs` (on macOS that file uses `posix_spawn` already). **The check of [§4.5](#45-cut-over) step 1 comes before every write and every start:** guides, user panels, the runtime folder, `--ctl` and `shot --attach` included. `install` runs only when there is no v1 data, or the switch record says so.<br>**Owns:** `window/crates/{deckhand-wire,deckhand-core-client}/**`, `window/crates/deckhand-app-tab/src/{process,wire}.rs`, `window/src/{main,app}.rs`, wire imports elsewhere in `window/`, `tests/scripts/window-signed-attach.sh` (new); also `window/src/surfaces.rs`, as far as the new wire breaks it, so that the window builds and runs after this lane (W2-I then does the screens) | 1. **The real window**, built and signed by `scripts/sign-window-dev.sh`, passes the hello of a real v2 core, shows an empty workspace and reconnects after a core restart. An unsigned copy is refused.<br>2. No `pre_exec` is left anywhere in `window/` (macOS or Linux). A directly launched core has its own session, an empty signal mask, no extra descriptor, and its secret on stdin only.<br>3. With v1 data present and no consent (the check's answer is scripted until W5-A, which repeats this with the real one, and W5-B with the screen), nothing is installed, launched or written. The whole data dir and runtime folder are compared before, while the question is open, and after *Cancel*, for every way to start the window. A brand-new home still just works.<br>4. After a split, a font change or attaching, the window has sent each pane's real size before it asks for a start, against a scripted core. (W3-B repeats it with a real program) | `BINS` · `./build.sh fake-app` (v1's, until W5-F) · `cargo test --manifest-path window/Cargo.toml -p deckhand-core-client -p deckhand-app-tab` · `tests/scripts/window-signed-attach.sh` | Frontier · 1 reviewer |
| **W2-G (2C) TypeScript on v2** | Import the generated types; move the web client to `view.*`, its second copy of the state in `web/src/{net,store}/` included; move its projects, files and shell screens to v2 commands; move Pi's `lib/protocol.ts` to the v2 hello, version and tool list included, with the tests that speak v1. The `protocol:` test in `unit.test.ts` asserts v1 frames and hello, and the stand-in cores in the other suites of `scripts/test-js.sh pi` answer in v1. `web/tests/page.ts` reads `command_table.odin` and `commands.odin`; it reads the generated schema instead.<br>**Owns:** `web/**`, `integrations/pi/lib/protocol*.ts`, `integrations/pi/test/unit.test.ts` and the rest of `integrations/pi/test/**` | 1. No `state.subscribe` remains.<br>2. A hand edit to a generated file fails CI.<br>3. Every Pi suite passes on v2 frames, and a v1 frame is refused.<br>4. The browser reconnects with tabs open and an approval waiting, and shows each once.<br>5. `doc.patch` and `doc.anew` of a document can come before its text is there: keep them, apply the patches after its `rev`, and open it again after a `doc.anew` with a later one.<br>6. At one place the lower serial comes first, and with the same serial what is in the text already (one's own undo that comes back). `web/tests/edits.cases.json` has cases of both | `cd web && npm run check` · `scripts/test-js.sh pi` | Mid · 1 reviewer |
| **W2-I (2D) Window: screens on views** | Everything the window still takes from `state.subscribe` ([§5](#5-feature-parity)): each tab's lifetime, confirmation tokens, plugin prompts, waiting toasts, reopened editor, Markdown and browser tabs. The projects, files and shell panels send v2 commands. This is what lets a real window pass the Wave 3 gate; the other panels follow in W5-B.<br>**Owns:** `window/src/**`, `window/defaults/**`, `window/crates/deckhand-shell/**` | 1. No `state.subscribe` is left in `window/`.<br>2. Against a scripted v2 core, a reconnect with open tabs, an unsaved editor, a waiting approval and a plugin prompt loses none of them and shows none twice.<br>3. Approvals still show only in protected chrome, and no panel can read a token.<br>4. A panel that still speaks v1 says *not available yet* and never hangs. An unsaved job draft still stops a quit, Stop All and Restart to Update (`job_sheet_open`).<br>5. Typing after agreeing to close, reload or quit asks again, and an agent's save includes the text the editor hadn't sent yet | `cargo test --manifest-path window/Cargo.toml -p deckhand-shell` · `cargo test --manifest-path window/Cargo.toml --bin deckhand -- surfaces protected` · `cd window/defaults && bun test && bun run typecheck` · `node scripts/check-ui-kit.mjs` · `node scripts/check-native-kit.mjs` | Frontier · 2 reviewers (trust chrome; reconnects) |

**Hello matrix (W2-D).** A different user is refused at accept in every row. The edge doesn't exist in Wave 2, so *Browser* and *Another machine* are tested there **on the wire only**: a scripted in-process link of that kind says hello to the real core. The real clients follow with their code, browsers in W3-E and machines in W4-G.

| Client | macOS | Linux |
|---|---|---|
| CLI, agent or script with a valid token | Accepted, signed or not, within its token's rules. An agent's token only from inside the process it is bound to | Same |
| Window | Window token, live peer, Deckhand signature, not a child of the core or holder | Refused |
| Plugin | `.Plugin` token over the private pipe | Same |
| Browser | Cookie and key, through the edge only | Same |
| Another machine | Pinned key, through the edge only | Same |
| Sandboxed agent, or an unlisted stream type | Refused ([§3.12](#312-sandbox-seams-issue-625-readiness)) | Same |

**Exit gate:** the signed window attaches to a real core and shows an empty workspace. The web client does the same against a scripted core, since its edge comes in W3-E. Neither uses `state.subscribe`. In W2-E's test, a terminal started directly through the `terminal` module in a real holder survives `kill -9` on the core. `World` is green with core and holder together, saturation and the agent checks of [§6](#6-testing-strategy) included. Opening a shell from the window needs sessions and panes, so it belongs to W3-B.

### Wave 3: Foundation domains
*Five parallel lanes. Each owns `crates/deckhand-core/src/<module>/**` plus what is listed.*

| Lane | Goal and extra owned files | Prove first | Narrow filter | Model · review |
|---|---|---|---|---|
| **W3-A Workspace and documents** | `workspace`, `docs`, `viewer` (opening a file or its changes in a tab, which needs both and `sessions`; so it is built last): projects, files, git (only through W1-C's launcher), worktrees, Dry Docks, Trash, edits, journal, outline; per client, the page of the file list, the project search and the selected change (`explorer_page`, `search_project`, `changes_select`). **Saving** uses W1-C's steps and keeps v1's rules above them (`save_refusal`, `doc_save_apply` in `src/core/doc_service.odin`): a save goes ahead only over the version the document stands on, or the one the user chose to overwrite by its hash; after a refused save the file is read again, never trusted by its size and time | 1. Edits match a plain-string twin for all short sequences.<br>2. A torn journal recovers.<br>3. Git staging leaves unrelated changes alone.<br>4. A failed Dry Dock create leaves nothing behind.<br>5. **Pressing Save again after a refusal never writes over what is there**, also when another program's file has the old size and time. A refused save leaves the text, its journal and its *unsaved* mark | `cargo nextest run -p deckhand-core workspace docs viewer` | Frontier · 2 reviewers (data loss; git) |
| **W3-B Sessions** | `sessions`: tabs, panes, restore, titles, home, needing-you, notifications (how to show W2-H's notices, never whether they are true).<br>**Also owns:** `crates/deckhand-serve/tests/open_shell.rs` | 1. Exhaustive split, move and close sequences keep the pane invariants; restore is lazy.<br>2. **A native-window client opens a shell** in a real holder, and killing the core loses nothing.<br>3. The sidebar, needing-you order and bell read only `Activity`.<br>4. #635: a switch, to Home too, waits on no scan.<br>5. Closing a shell or session whose shell is still starting asks nothing; one with a running program asks.<br>6. A program started in the real window in a pane that was just split, or after a font change, reads that pane's size as it starts | `BINS` · `cargo nextest run -p deckhand-core sessions` · `cargo nextest run -p deckhand-serve --test open_shell` | Frontier · 1 reviewer |
| **W3-C Harness** | `harness`: the adapter trait ([§3.14 E](#314-agent-surface)) with its control channel, tool profile, declared capabilities, context use, compaction owner and quota outcomes; one conformance test that every adapter must pass; the fallback policy (D13); the version and tool-list handshake; `agent.*`, detection, install, flags, overlays, login environment, reload | 1. All five stand-ins launch, resume and report through one path.<br>2. Secrets never reach a reply or a log.<br>3. Context use matches recorded provider usage for each harness, or is marked an estimate.<br>4. A session has one compaction owner, and a loop gives one warning.<br>5. A spent quota switches only to a configured fallback, else parks, and continues once after the reset.<br>6. **A stand-in that registers `subagent_wait` while its profile names `bg_wait` is reported at connect**, by tool name, before any prompt is sent.<br>7. Each adapter reports its agent's `confinement`, and one that doesn't know says so.<br>8. Asking for a subagent with narrower rights is refused on a harness that can't separate it, and none is shown as narrower than it is | `cargo nextest run -p deckhand-core harness` | Frontier · 2 reviewers (API; secrets) |
| **W3-D Memory and Atlas** | `memory`: [§3.16](#316-memory) A to E: notes, timelines, the one check, search and index, start-up text, error hints, forgetting, SQL for the user and Atlas. `atlas`: its own session and prompt | 1. **The table of §3.16 C, every cell and every route** (search, open with its neighbours, start-up text, error hint, note, forget, page, SQL, a job without a connection), before and after a rebuild and a restart. One wrong cell fails by itself.<br>2. A forgotten note is found by no route, also after a rebuild, and can't be saved again.<br>3. A stricter filter never adds results.<br>4. Search is no worse than v1 on the cases of `memory_eval_test.odin`, asked with that project's rights.<br>5. Editing a note keeps every byte it doesn't own, and an edit made by another program meanwhile is never lost.<br>6. A note close to an existing one is not saved without `--replace` or `--keep-both`, and the answer never shows a note that the caller may not see.<br>7. One chat reached by three paths is in the index once, and keeps its project after its worktree is gone.<br>8. Start-up text is at most 3,000 characters of whole notes.<br>9. Unlinking a project in the middle of a query gives one private failure.<br>10. A stale id changes nothing.<br>11. Two accounts with different chats under one id never see each other's, also after a rebuild.<br>12. Every v1 use of `memory_sessions` and `memory_read_session` has a way in `search` and `open`.<br>13. Undo, skills, jobs and calls from other machines are tested against scripted stand-ins here, and again with the real ones *at the joins* of Wave 4 | `cargo nextest run -p deckhand-core memory atlas` | Frontier · 2 reviewers (privacy; retrieval) |
| **W3-E Web edge and tab host** | `web`, `tabhost`, `comments` (on pages, apps, documents and diffs; they go to the session's agent): runtime start and stop, HTTP guard, relay, pairing, push, browser and app routing, and project apps ([§3.15](#315-project-apps)).<br>**Also owns:** `crates/deckhand-serve/src/edge/{mod.rs,web}/**`, `crates/deckhand-serve/tests/web_http.rs`, `tests/web-smoke.py`, `.github/workflows/web-smoke.yml` | 1. Every rule in §3.5, at its exact limit, the security headers on every status included.<br>2. A slow or hostile client can't hold a slot past its deadline. Headers in time followed by a dripping body still end at 10 s in all.<br>3. No edge thread while everything is off.<br>4. 32 relays at once, with one viewer slot each.<br>5. **A real browser hello**, right and wrong, through the edge.<br>6. With a stalled browser and a hub-kind link attached, an agent's window request goes to the native window, or fails with `no_window` or `browser_not_here`. It ends as a pending request, and an answer that arrives before or after the page's own end finishes it once.<br>7. #633: the image route serves only images the open document references, per caller kind *(at the join, with W3-A's documents)*.<br>8. **Project apps** *(at the join, with W3-A's projects)*: from a nested folder, every list up to the outermost project is found, nearest first, and nothing above it is read. An app from a parent's list runs in that parent's folder. Every cell of the table in [§3.15](#315-project-apps) holds, an unknown confinement included, and a one-off changes no list | `BINS` · `cargo nextest run -p deckhand-core web tabhost comments` · `cargo nextest run -p deckhand-serve --test web_http` · `python3 tests/web-smoke.py target/debug/deckhand-core-serve` | Frontier · 2 reviewers (web security; routing) |

**Exit gate:** the window and a real browser work side by side on one core, with projects, files and shells opened from each. Memory, and every other domain whose screens come in Wave 5, is checked with a scripted client.

### Wave 4: Remaining domains
*4A: W4-A to W4-E. 4B: W4-F, W4-G, W4-H, W4-J and W4-K; W4-K uses W4-B's ACP client, jobs run Pi and record in the ledger, and W4-J's Pi agents report over W4-E's bridge, so they need 4A. 4C: W4-I, which builds on the ledger, services and machines.*

| Lane | Goal and extra owned files | Prove first | Narrow filter | Model · review |
|---|---|---|---|---|
| **W4-A (4A) Claude Code** | `claude`: its adapter over hooks and the plugin | 1. Recorded hook streams give the right `Activity`, native subagents and background tasks included.<br>2. A held prompt is delivered once.<br>3. #634: `deckhand state` from a stand-in Claude tab meets its time | `cargo nextest run -p deckhand-core claude` | Frontier · 1 reviewer |
| **W4-B (4A) Codex, Antigravity, Copilot** | `agents`, `acp`: three adapters, on Codex's app-server, `agy`'s ACP, and Copilot's hooks and MCP; the shared ACP client; their terminal tabs (D16).<br>**Also owns:** `crates/deckhand-serve/tests/stdio_agents.rs` | 1. Nothing is written to a user's own agent folder.<br>2. Versions below the floor are refused.<br>3. Recorded streams of all three give the right `Activity`.<br>4. Each passes W3-C's conformance test.<br>5. With the core killed in the middle of a turn, a stdio agent finishes it and the result arrives once.<br>6. Malformed, oversized or out-of-order ACP and app-server messages end that agent's link with a typed error and nothing else.<br>7. `agy` gets the native tools through `mcpServers` with no gateway | `BINS` · `cargo nextest run -p deckhand-core agents acp` · `cargo nextest run -p deckhand-serve --test stdio_agents` | Frontier · 2 reviewers (native channels; truth of status) |
| **W4-C (4A) Library** | `library` | 1. A changed file is never trusted under an old approval.<br>2. Exports load in all five harness formats, and a skill for one project or model reaches just the sessions it is for, when they start.<br>3. #635: scans run only on workers. With every `open` stalled, no turn waits for one | `cargo nextest run -p deckhand-core library` | Frontier · 2 reviewers (trust; export) |
| **W4-D (4A) Ledger, grants, agent policy** | `ledger`: undo history, grants, presets + granular capability/scope settings, standing approvals ([§3.13](#313-configurable-agent-policy--scope)).<br>**Also owns:** `schema/smt/safety_dial.json` | 1. The undo trace replays.<br>2. A saved grant never reaches past its files or its end, only ever answers an `Ask`, and never beats `Deny` or `Strict`.<br>3. The policy/dial Z3 proof passes (no preset or custom toggle delegates the trust root, and scope overrides remain monotonic) and fails on its mutant.<br>4. Only the user in the window can add a standing approval. It outlives a restart, revoking it reaches the next session, and it changes no authority cell | `cargo nextest run -p deckhand-core ledger` · `cd tests/formal && npm run test:smt` | Frontier · 2 reviewers (security; recovery) |
| **W4-E (4A) Pi and mail** | `mail`, for the agents of every harness, delivered through W3-C's trait: `agent.send`, `agent.reply`, `action_item.*`. `pi`: its adapter, the bridge, and stored peer ownership. Each agent in the background reports its own model, context and cost.<br>**Also owns:** `crates/deckhand-serve/tests/pi_wire.rs` | 1. A stand-in bridge completes the hello and every bridge call. (The real extension is ported in W5-D, which runs the same test.)<br>2. Mail arrives at most once across a restart.<br>3. **`wait`/`agent.reply` race** (v1's `peer_wait` and `peer_reply`): the reply runs while the `wait` is pending, and reply, timeout and cancel in any order complete the `wait` exactly once.<br>4. In `World`, a restart anywhere keeps each peer's owner and never leaves two live tabs for one conversation. `agent.start` with a used key returns the running agent.<br>5. Every peer rule kept from v1 ([§3.13](#313-configurable-agent-policy--scope)) refuses what it should: depth, a tab the user typed in, another account, a muted tab, Atlas on `Strict` | `BINS` · `cargo nextest run -p deckhand-core pi mail` · `cargo nextest run -p deckhand-serve --test pi_wire` | Frontier · 1 reviewer |
| **W4-F (4B) Jobs and services** | `jobs`, `services`: §3.11 for any owner, log streaming, health, the login agent.<br>**Also owns:** `crates/deckhand-serve/src/login_agent/**`, `crates/deckhand-serve/tests/services.rs` | 1. Cron is right over a year with clock changes.<br>2. Notes change only known keys, and every row of `tests/job-notes/cases.json` reads as recorded.<br>3. The supervisor trace replays, and an exhaustive sweep never starts a second copy.<br>4. Nothing outside the service's group or run lock is ever signalled. A service that closed the lock's descriptor, and one whose first process has gone but left a child, are neither started twice nor lost.<br>5. An edited spec never runs.<br>6. *Start at login* is off on a fresh install and after an import, and nothing is written to `~/Library/LaunchAgents` before the user turns it on. Turning it off removes the file. The login agent still works after an update.<br>7. #537: *stopped* is not *failed*, stopping during a handoff leaves no blank session, *Run now* reads the changed note, and a quiet run gives its reason.<br>8. An agent can't write or change a job with a script, `script_env` or `access: full` without the user's yes, except where D19 allows it, and a read-only one can't write or run one | `BINS` · `cargo nextest run -p deckhand-core jobs services` · `cargo nextest run -p deckhand-serve --test services` | Frontier · 2 reviewers (scheduling; process safety) |
| **W4-G (4B) Machines** | `machines`: pairing, resume, mirror, `view_rev` gating, routing with the `.Plugin` and `.Agent` envelopes, remote pages, updates from signed archives.<br>**Also owns:** `crates/deckhand-serve/src/edge/{quic,tcp}/**`, `crates/deckhand-serve/tests/machines.rs` | 1. In `World`, no command or byte is lost or applied twice across any cut.<br>2. An unknown key gets no answer beyond the TLS failure.<br>3. A flooded terminal doesn't delay typing in another.<br>4. Address change, UDP block and a 60 s pause all recover without a new terminal.<br>5. A hub and the remote's own window work together.<br>6. **A real machine hello**, right and wrong key, over QUIC and TCP.<br>7. **With the `view.*` stream stalled, no result is delivered** until its `view_rev` is applied, also when the link is cut and resumed in between.<br>8. **From a hub, only the user in the Mac's own window** can approve a remote's plugin or service or read its log, and the question names the machine. Every other caller is refused (D10).<br>9. A forwarded port reaches only the remote's `127.0.0.1`. The 17th, any caller but the user, and any other target are refused, and each ends with its tab.<br>10. A Mac and a Linux remote both refuse an archive that is unsigned, changed, older or for another system, tested with small archives signed by a test key. (W6-C repeats it with the real packages.)<br>11. An agent's command from the hub, `agent.start` included, never does more there than both machines' policies allow | `BINS` · `cargo nextest run -p deckhand-core machines` · `cargo nextest run -p deckhand-serve --test machines` | Frontier · 2 reviewers (security; protocol) |
| **W4-H (4B) Updates and usage** | `updates`, `usage` | 1. A tampered zip, manifest or CDHash is refused at each check.<br>2. The 26 cases of `src/core/update_test.odin` are covered.<br>3. Usage totals match the shared fixtures.<br>4. With sessions kept, the swap starts `deckhand-core relaunch` before the app quits. No update or clean-up deletes the last v1 bundle.<br>5. Each account's quota state and reset time reach the launch check of W3-C, from the adapters' reports, so no second reader asks the same agent | `cargo nextest run -p deckhand-core updates usage` | Frontier · 1 reviewer |
| **W4-J (4B) Deckhand's own sub-agents** | Every agent that an agent starts, started by the core ([§2.3](#23-deckhands-own-sub-agents-in-place-of-pi-subagents)): start, go on, stop and start again, a key that starts nothing twice, what a profile makes of a start (model, for D13 also another one; tools; rights; time), one writer in a checkout, a checkout of its own, a check of the result that its starter asked for.<br>**Owns:** `sessions/{children,checkout}.rs`, `harness/pick.rs`, `crates/deckhand-serve/tests/children.rs` | 1. A finished result with an optional tool missing is `Done` with a warning. A missing required tool is refused before anything is spawned.<br>2. Core, holder or agent killed at each step ends in exactly one outcome, and its starter hears it once, also while it streams, compacts or is loaded again.<br>3. An open shell command raises no notice, and no event is sent by two paths.<br>4. Of two that may write, in any order, one is refused in the same checkout, and none of the user's own.<br>5. A word that comes when a child is done is refused, never lost.<br>6. Each agent has a program and a token of its own, its shell holds that token, and it may never do more than its starter | `BINS` · `cargo nextest run -p deckhand-serve --test children` · `scripts/test-js.sh pi` | Frontier · 2 cross-provider reviewers (lifecycle; rights) |
| **W4-K (4B) Generic ACP agents** *(lower priority)* | `acp_harness`: `AcpHarness` for agents without an adapter of their own ([§3.14 E](#314-agent-surface)): start command from the user, chat-style session, native tools through `mcpServers`, CLI and skill. If it is moved past v2, its stub is removed and nothing else changes | 1. A scripted ACP agent passes W3-C's conformance test, with what it lacks declared.<br>2. Its permission requests go through the same policy as every other agent's.<br>3. An agent that dies or speaks a newer ACP ends in a typed error, never as *idle* | `cargo nextest run -p deckhand-core acp_harness` | Mid · 1 reviewer |
| **W4-I (4C) Plugins** | `plugins`: §3.10 A–C and E, from both kinds of approval to `plugin.store`, `plugins.ui_bundle`, bounded remote fetches, quarantine, revert, and plugin-owned services.<br>**Also owns:** `crates/deckhand-serve/tests/plugins.rs` | 1. For **every** command, a plugin acts only within its capabilities and never as the user.<br>2. A changed byte anywhere in a package never runs.<br>3. A canary written to `plugin.store` appears in no agent-facing reply, event or index.<br>4. A worker's write reaches a client that attaches later, on Linux too.<br>5. Quarantine and revert stop the plugin's services.<br>6. A remote's plugins and services show on the hub, its services restart from there, and a remote plugin's UI runs only if its hash is `RemoteUiApproved` here.<br>7. **`RemoteUiApproved` never starts a worker, `exec` or service here**, even with the same plugin installed, and `LocalApproved` doesn't approve a remote's UI.<br>8. A remote's action runs there as `Caller::Plugin`, never as the user. A wrong hash, or a quarantined or inactive plugin, is refused.<br>9. A package over the byte or file limit is refused, also when its list lied.<br>10. A bar or a style belongs to whoever set it: each plugin, each agent, all scripts together. With the same `id` nobody changes or removes another's, and an agent's are gone when it is. (The view `plugins` has a place only for a plugin's: those of agents and scripts need one)<br>11. A worker that ended without a report didn't fail | `BINS` · `cargo nextest run -p deckhand-core plugins` · `cargo nextest run -p deckhand-serve --test plugins` | Frontier · 2 reviewers (security; lifecycle) |

**Exit gate:** no module stub remains in `deckhand-core` (W4-K's may be removed instead of filled; `import_v1` comes in W5-A), and every core parity row has a green test on macOS and Linux, `deckhand-serve`'s integration tests included. Rows proven only by the ported Linux smokes or the fake app stay open until Wave 5, which owns those tools.

### Wave 5: Importer, clients and real-system tests
*5A: W5-A, W5-C, W5-D, W5-E and W5-F in parallel. 5B: W5-B (uses W5-F's Rust fake app and scene runner). 5C: W5-G and W5-H in parallel (both need the finished W5-B window; W5-H also needs W5-D's integrations).*

| Lane | Goal and owned files | Prove first | Narrow filter | Model · review |
|---|---|---|---|---|
| **W5-A (5A) Importer and cut-over** | §4.3–§4.5 on the core side: the check, the live list, the stop order, v1's locks, the import, the switch record and going back.<br>**Owns:** `crates/deckhand-serve/src/import_v1/**`, `crates/deckhand-serve/tests/import_v1.rs` | 1. v1 files are byte-identical before and after.<br>2. A crash at **every** write step ends in a clean retry.<br>3. **Every note, timeline entry and summary survives** as [§3.16 F](#316-memory) says, each with its owner. One whose owner can't be told is seen by the user and Atlas only. A forgotten note doesn't come back, also after a second import and after v1 → v2 → v1 → v2. **Back in v1, a private note made in v2 is found by no search,** with v1's index built again.<br>4. No credential enters the backup.<br>5. A bad store is reported and the rest imports. What depends on it stays paused or read-only, never empty: each row of §4.4's table, with W0-D's broken fixtures. The importer checks every timeline itself (v1's own `memory_tree_check` runs only in v1's tests, and v1 shows two of three damaged ones as sound).<br>6. **A lone v1 holder is found** when v1's core is gone and `core.lock` is free. A shared lock in the check fails this test.<br>7. Before consent nothing is written: `<data dir>/core/` is unchanged and `v2/` doesn't exist, even while the screen waits longer than `SUP_LAUNCH_WAIT`.<br>8. The stop order leaves no v1 process, with a supervisor that relaunches the core, a core that replaces its holder, a job whose agent outlived the core, **and a `SIGHUP`-ignoring service whose executable is not Deckhand** (`run.lock` verified released before import), also one that closed the lock's descriptor.<br>9. With v2's core killed and its holder alive, neither v1 process can start.<br>10. *Go back* restores the old bundle, from `backup` and from `staged`, and refuses one that isn't a signed v1 Deckhand.<br>11. **Nothing is lost by stopping:** a session with only a shell, and a shell that changed folder, are both in the import, and stopping the holder first fails this test.<br>12. **The switch record:** killed at every step between publishing, installing and the first start, and through v1 → v2 → v1 → v2, no active store is overwritten, no change made in v1 meanwhile is missed, and no job runs before the user has chosen.<br>13. The first index build leaves skill uses, drafts, exports and job notes as they were, and a seeded job the user deleted stays deleted.<br>14. **Two data folders:** with `pi-desk` and `Deckhand` both there and a holder in the old one, every step and the next start use the old one, also after a crash right after the holder was stopped.<br>15. An agent that ignores `SIGHUP` and goes on writing is noticed, and its conversation isn't resumed beside it.<br>16. A job or service that starts while the screen is open is never stopped without being shown.<br>17. v2's own work never looks like v1 had run; a v1 store that is new, or changed only in its WAL, does.<br>18. On Linux both a core in its unit and one started without it are stopped, also with no user service manager | `BINS` · `cargo nextest run -p deckhand-serve --test import_v1` | Frontier · 2 reviewers (data loss; privacy) |
| **W5-C (5A) Web client** | v2 commands, own selection per browser, re-pairing, plugin data and service status, `Activity`, the chat view for stdio agents, and the phone work of #633 and #196.<br>**Owns:** `web/**` | 1. Two browsers and the window don't move each other's view.<br>2. The checks of #633 and #196 that a scripted browser can run. The rest needs real phones (W6-E).<br>3. A failed connection shows a reason and a retry | `cd web && npm run check` | Mid · 1 reviewer |
| **W5-D (5A) Agent surface: harnesses** | The `integrations/` side of all five adapters ([§3.14 E](#314-agent-surface)). Each gets its generated tool profile, skill and CLI access, with W1-G's outputs now generated in place: Pi native tools, the Claude plugin's MCP server with deferred loading, the small set over MCP for Codex, Antigravity and Copilot. Facts go to `Activity`, every hello carries version and tool list, prompts are filled in from it, each reports its `confinement`, and standing approvals are passed on. v2 names in Pi extensions, Claude Code and Copilot plugins, bundled skills and prompts. Keep the read-only confinement of [§3.12](#312-sandbox-seams-issue-625-readiness). Remove `bin/pi-desk`, the `deckhand_tool` gateway and the hand-written tools, skills, waits and notices.<br>**Owns:** `integrations/**` | 1. No bundled text names a retired command or tool, and hooks work from a fresh install.<br>2. No tool is registered outside its profile, each stand-in's list equals the core's for that caller, and none passes 12 tools or 16 KB.<br>3. An aliased argument works from the CLI, MCP and Pi and never reaches the core; an old tool name is gone.<br>4. All five stand-ins run one scenario (start, background task, `wait`, warning, quota, restart) and give the same `Activity` sequence, except where a declared capability is missing.<br>5. The read-only corpus passes in both columns, and a confined agent still can't push, `ssh` or `scp`.<br>6. In every stand-in, a `deckhand` call from the agent's shell runs with the rights of the process it is in ([who gets a token](#who-gets-a-token-of-its-own)). A Pi subagent with narrower rights has its own (Codex as D15 settles).<br>7. A tool that doesn't fit Antigravity's budget is named in the handshake.<br>8. An aliased argument passes Pi's and MCP's own schema checks, not only ours.<br>9. The real Pi extension passes W4-E's and W4-J's tests, with its workflow tool | `BINS` · `scripts/test-js.sh pi` · `python3 integrations/test/harnesses.py` (new: the shared scenario, the hooks and the MCP server of all five, with stand-ins) · `cargo nextest run -p deckhand-serve --test pi_wire` · `cargo nextest run -p deckhand-core toolset` · `cargo run -p deckhand-protocol --features export --bin deckhand-gen -- --check` | **Frontier** · 2 cross-provider reviewers (agent experience across harnesses; authority and truth of status) |
| **W5-E (5A) Holder on real systems** | v2→v2 upgrades with terminals **and services**: normal, refused image, killed mid-exec, hung successor, many children; **a whole-app update through `relaunch`**; adoption; a TCC cold start.<br>**Owns:** `tests/holder-live/**`, `tests/linux-holder-smoke.py` | 1. Under constant output: same pids, no lost or repeated byte, no `SIGHUP`.<br>2. **Cold start:** with no holder running, the real launcher starts one, and a **new** child opening a protected folder is attributed to the holder, not Deckhand.app.<br>3. **App update:** the signed v2 app is swapped for the next build. The new window takes the secret from `successor.sock`, and every session and service keeps its pid. With the helper killed, sessions still survive, as after a core crash.<br>4. `linux-holder-smoke.py` passes on v2, with pidfd blocked by seccomp too | `BINS` · `python3 tests/holder-live/run.py --case NAME` · `python3 tests/linux-holder-smoke.py target/debug/deckhand-core-serve` | Frontier · 2 reviewers (failure paths; macOS trust) |
| **W5-F (5A) Test tools without Odin** | `fake-app`, Quint bindings, the Rust runner path in `tests/scenes.py` (`--rust-core`, building the Rust core, holder, CLI and window without Odin), the scenes it owns in the parity file, and the smoke scripts nobody else owns. Teach the app-tab tests to take the fake app from `DECKHAND_FAKE_APP`; the path to `build/fake-app` is fixed in them today (`fake_app` in `window/crates/deckhand-app-tab/tests/app_tab.rs`).<br>**Owns:** `crates/deckhand-fake-app/**`, `tests/fake-app/**`, `window/crates/deckhand-app-tab/tests/**`, `tests/formal/{quint,replay,traces}/**`, `tests/linux-core-smoke.py`, `tests/scripts/fake-*`, `tests/scenes.py` | 1. Building `deckhand-fake-app` (`cargo build -p deckhand-fake-app`) and running `window/crates/deckhand-app-tab` tests via `DECKHAND_FAKE_APP=target/debug/deckhand-fake-app` passes with no Odin `build/fake-app`, and the log shows its hash.<br>2. `linux-core-smoke.py` speaks v2 and passes on Linux.<br>3. `python3 -B tests/scenes.py --rust-core <NAME>` builds and runs cleanly against the Rust binaries | `BINS` · `cargo build -p deckhand-fake-app` · `cargo nextest run -p deckhand-fake-app` · `DECKHAND_FAKE_APP=$PWD/target/debug/deckhand-fake-app cargo test --manifest-path window/Cargo.toml -p deckhand-app-tab` · `python3 tests/linux-core-smoke.py target/debug/deckhand-core-serve` · `cd tests/formal && npm test` | Mid · 1 reviewer |
| **W5-B (5B) Window** | It closes every window row of the parity file: W2-I only moves the screens it names onto `view.*`. What the window does itself stays and is tested again on v2: branches, push and pull, history and blame (`window/src/git/`), replace in files, looks, recent and closed tabs, find, the editor's autosave and settings. v2 commands in every panel W2-I left; machines, viewers, pairing, import and cut-over screens; Settings → Permissions UI (presets, per-role & per-project capability toggles for Keel/app tabs, workspace, browser, peer, files, scope selector and standing approvals per [§3.13](#313-configurable-agent-policy--scope)); fallback model, context use and `Activity` on every agent row; the chat view for agents on a stdio channel; the "sessions need a restart" button; the Jobs page of #537; the *New app tab* list with each app's folder ([§3.15](#315-project-apps)); Plugins and Services pages, for remote machines too; `plugins.<id>.data` into each plugin's own context; the `(machine, plugin, hash)` stamp on `PluginAction`. **Replace the checks that read Odin source** with ones against `deckhand-protocol` and its generated schema. At v0.32.0 they are tests in `window/src/protected.rs` (`every_capability_of_the_core_is_described_…`, `mod_caller.odin`), `window/src/app.rs` (`CORE_QUIT`, `serve.odin`), `window/crates/deckhand-kit/src/actions.rs` (`covers_the_core_registry`, `commands_and_docs_sections_exist`), `window/crates/deckhand-editor/src/languages.rs` (`syntax.odin`), `window/defaults/lib/store.test.ts` and `window/defaults/tests/{jobs_atlas,modals,mods,settings,sidebar,work}.test.ts`. `window/crates/deckhand-shell/src/codegen.rs` also embeds `schema/released-v1.json`. **The window's own copy of the credential rules** (`window/crates/deckhand-find/src/guard.rs`) has to agree with W1-C's: it runs `tests/credential-paths/cases.json` too, which it doesn't today. Port the scenes the parity file gives this lane; for the browser's that means steps v1's window never had (`web_open`, `web_title`, `agent_assert` and others). **In test mode browser tabs are offline by themselves again:** v1's window is only if `DECKHAND_CEF_OFFLINE` is set (`window/src/surfaces.rs`), so a scene that forgets it reaches the network.<br>**Owns:** `window/**` | 1. Every window action in the parity file reaches a v2 command.<br>2. Approvals stay in protected chrome.<br>3. One plugin's context can't read another's data.<br>4. A plugin UI can't choose or change its machine, id or hash, whatever it passes.<br>5. No check in `window/` reads an `.odin` file, and each replaced one still fails when an action, command, capability or view field is missing.<br>6. App-tab tests and scenes pass against the Rust `deckhand-fake-app` and Rust core.<br>7. A refusal's button opens the setting it names, and only the user can change it.<br>8. #537 works without leaving the page. On the Memory page, search, open, edit, pin, lock, move, forget, undo and rebuild work, and v1's history opens.<br>9. #635: with the core stalled, the render thread still draws.<br>10. No file in `window/` reads `schema/released-v1.json` or uses a v1 name, and the kit checks still pass | `BINS` · `cargo build -p deckhand-fake-app` · `DECKHAND_FAKE_APP=$PWD/target/debug/deckhand-fake-app cargo test --manifest-path window/Cargo.toml -p <crate touched>` · `cd window/defaults && bun test && bun run typecheck` · `node scripts/check-ui-kit.mjs` · `node scripts/check-native-kit.mjs` · `python3 -B tests/scenes.py --rust-core <NAME>` | Frontier · 2 reviewers (trust chrome; UX) |
| **W5-G (5C) Plugin SDK and examples** | Port the five v1 examples from `examples/mods/` into `examples/plugins/`; add one with a reactive panel, a headless worker and a managed web server; write the plugin guide.<br>**Owns:** `examples/plugins/**`, `tests/plugins/**`, `docs/PLUGINS.md` | 1. Every example passes `tsc --noEmit` against the generated `deckhand.d.ts`.<br>2. End to end: propose, approve, live panel, window closed and reopened, service across a core restart, quarantine, revert.<br>3. The same plugin on a Linux machine shows on the Mac | `python3 tests/plugins/run.py --case NAME` | Mid · 1 reviewer |
| **W5-H (5C) Agent evals** | [§6](#agent-evals): both parts: the required PR check without a model, and the real runs with their task set, a runner for each harness, metrics, baseline, margins, schedule and the generated support table. It first adds the eval exception to the "never start a real agent" rule in `AGENTS.md`, with the user's approval.<br>**Owns:** `tests/agent-evals/**`, `.github/workflows/agent-evals.yml`, `docs/HARNESS-SUPPORT.md`, that rule in `AGENTS.md` | 1. Against stand-ins, a planted failure in each measure fails the gate: a wrong result, a tool error, too many tokens or turns, a slow run.<br>2. The planted `bg_wait` mismatch fails before any task runs.<br>3. An agent that only *says* it finished a task fails it.<br>4. Repeated runs of one unchanged build stay within the margin.<br>5. The spending cap stops a run, and the user's own accounts, home and data dir are never touched.<br>6. All five harnesses have a result, and the support table is generated from it | `python3 tests/agent-evals/run.py --self-test` · `python3 tests/agent-evals/run.py --no-model` · `python3 tests/agent-evals/run.py --harness NAME --model local` (Pi and Codex) · one full real run, after the user agrees to its cost | Frontier · 2 cross-provider reviewers (are the tasks and measures fair; isolation, cost and secrets) |

**Exit gate:** a copy of a real v1 data dir imports cleanly, every client works on it, and the example plugin passes end to end on macOS and Linux. The shared agent scenario of W5-D passes in all five stand-ins, and the [agent evals](#agent-evals) meet their gate with the real agents, with the support table committed. `linux-core-smoke.py`, `linux-holder-smoke.py` and the app-tab tests, all ported to v2, pass, which closes the rows Wave 4 left open.

### Wave 6: Converge, delete Odin, ship
*6A: W6-A and W6-B. 6B: W6-C. 6C: W6-D. 6D: W6-E.*

| Lane | Goal and owned files | Prove first | Narrow filter | Model · review |
|---|---|---|---|---|
| **W6-A (6A) Parity close-out** | Close every open row, and everything half-built, fixing one module at a time.<br>**Owns:** the parity file; modules lent by the orchestrator | 1. `check-parity.py` has no open row.<br>2. No stub, placeholder or dead button is left in any screen or command ([finished means working](#finished-means-working)) | `python3 scripts/check-parity.py` | Frontier · 1 reviewer per fix |
| **W6-B (6A) Soak and faults** | Long `World` runs, fuzzing, real networks between two machines, idle CPU, memory, start-up.<br>**Owns:** `crates/deckhand-sim/scenarios/**`, `crates/*/fuzz/**`, `tests/net/**` | 1. Seven clean nights.<br>2. Every fault reached.<br>3. Speed gates met (D7).<br>4. **#634 and #635 pass** on a copy of the user's real data size, with slow file opens injected | `cargo run -p deckhand-sim -- --suite nightly --seed N` · `cargo fuzz run <target> -- -max_total_time=N` for each target · `python3 tests/net/run.py --case NAME` (two machines) · `python3 tests/net/bench.py --against v1.json` (the numbers recorded at the GPUI release) | Frontier · 2 reviewers (liveness; performance) |
| **W6-C (6B) Packaging** | Bundle, sign, Linux tarball with the plugin host and `copilot/`, **the signed macOS core archive**, the separate CLI build, CI matrix, palette generation, release scripts. `update-from-release.sh` builds the previous release's updater with Odin today, since a published one accepts no test server. It switches to the last-v1 test updater kept from the GPUI release, checked by hash. **Checks that read Odin source and are still wanted are ported, not deleted with it:** `scripts/check-docs-coverage.py` and `scripts/check-ui-parity.py` (commands and actions against the guide), `scripts/check-env-reads.py` and `scripts/check-release-build.sh` (no test hook in a release), and `scripts/check-holder-rev.sh`: a change in `deckhand-holder`, `deckhand-holder-wire`, or what they use of `deckhand-os` and `deckhand-trust` needs a higher `REVISION` than the last release had, or running holders never get it. `scripts/gen-atlas-wire-ts.py` gives way to `deckhand-gen`.<br>**Owns:** `build.sh`, `scripts/**`, `tools/theme-sync.py`, `tests/scripts/{update,update-from-release,release-checks}.sh`, `tests/linux-release-check.sh`, `tests/scenes.{py,txt}`, `.github/**` | 1. **On a Mac without Odin,** the kept last-v1 app installs v2 through its own updater **over live v1 sessions**, in an account of its own, and the test follows it through the swap, the question, the import and the first start. `<data dir>/core/` is unchanged until consent, no v1 process is left after it, and *Go back* reopens v1 from its old bundle.<br>2. A v2 release updates to the next, with live sessions, and back.<br>3. No test hook in a release binary.<br>4. `check-minos.sh 14.0` passes on every Mach-O file. `check-linked-libs.sh` passes on the app and on the macOS core archive in `release.sh`, and on the Linux tarball where CI builds it: nothing loads what only the build machine has<br>5. `linux-release-check.sh` fails unless the tarball **and** the install hold an executable `deckhand-plugin-host` and `copilot/plugin.json`, and `deckhand do` succeeds with the installed files.<br>6. `release.sh` writes, signs and verifies `deckhand-core-<version>-macos-<arch>.tar.gz`, and one Mac updates another with it.<br>7. The CLI comes from `target/release-cli/`. A panic in a **release** core or holder is still caught.<br>8. The packaged core's `check` lists the six SQLite options.<br>9. CI still builds and tests the window on macOS, Linux and Windows, builds it once **with Chromium**, and every new check counts toward `ci-ok` | `tests/scripts/release-checks.sh target/release/update-sign` · `tests/scripts/update-from-release.sh ZIP VERSION` · `tests/linux-release-check.sh TARBALL X.Y.Z` | Frontier · 2 reviewers (signing; packaging) |
| **W6-D (6C) Delete Odin** | **Before anything is deleted, compare the baseline with the newest v1 release once more** and settle what is new; nothing v1 gained may be missing from the parity list. Then, in a commit of its own, move what outlives `src/`** ([list](#what-moves-out-of-src)). Then remove `src/`, `examples/mods/`, the Odin tools, test programs, build steps, guards, toolchain pins and CI jobs; rewrite the docs, with the renamed-command table and the generated command reference. Add the zero-Odin gate below.<br>**Owns:** `src/**`, `examples/mods/**`, `tools/**`, `vendor/**`, `.gitmodules`, v1 `schema/**` and `tests/**`, `docs/**`, `README.md`, `THIRD_PARTY_NOTICES.md`, `AGENTS.md`, `CONTRIBUTING.md`, `scripts/check-no-odin.sh`, `native/**` (new), `crates/deckhand-plugin-host/{build.rs,src/sandbox,tests}/**`, `crates/deckhand-fake-app/build.rs`, `window/crates/deckhand-surfaces/{build.rs,native,src,tests}/**`, `window/crates/deckhand-browser/{build.rs,src}/**`, any other `window/**` line that names a path in the root `src/`, and Odin lines left in `build.sh`, `scripts/**`, `.github/**` | 1. The gate passes, and fails on each planted violation.<br>2. Every v1 test is covered or marked obsolete.<br>3. No v1 name outside `import_v1` and its fixtures.<br>4. After the move and again after the deletion, **both workspaces** build and pass from a clean checkout, the window with Chromium too | `scripts/check-no-odin.sh` · `python3 scripts/check-parity.py --tests` · `cargo build --workspace` · `cargo build --profile release-cli -p deckhand-cli` · `cargo nextest run --workspace` · `cargo build --manifest-path window/Cargo.toml --workspace` · `cargo build -p deckhand-fake-app` · `DECKHAND_FAKE_APP=$PWD/target/debug/deckhand-fake-app cargo test --manifest-path window/Cargo.toml -p 'deckhand*'` · `python3 -B tests/scenes.py --check-map` | Mid · 2 reviewers (lost coverage; build and CI) |
| **W6-E (6D) Dogfood and release** | The user's Mac and their Linux desktop with real work, starting from a backup; then the full gate once: `./build.sh test`, `./build.sh scenes --all` (never `paid`), window, web, Pi, formal, and the agent evals with frontier models.<br>**Owns:** nothing | Import, resume, re-pair, a network change, sleep, and *Go back to the previous Deckhand* all work on real data, starting from v1's own updater with sessions running. **#537, #633 and #196 pass** by hand, on a real iPhone and a real Android phone | The full gate, once | User sign-off · 2 fresh reviewers |

#### What moves out of `src/`
W6-D moves these before it deletes anything, and updates every path that reads them:

| From | To | Read by |
|---|---|---|
| `src/native/frames_macos.m` | `native/frames_macos.m` | `window/crates/deckhand-surfaces/build.rs`, the Rust fake app |
| `src/native/{browser_act.js,browser_overlay.js,browser_read.js,cef_helper.c,cef_macos.m,cef_polish.inc,cef_polish_pure.h,cef_popup_slots.h}` | `native/browser/` | `window/crates/deckhand-browser/{build.rs,src/agent.rs,src/overlay.rs,src/cef.rs}`, `scripts/`, `tests/` |
| `src/js_sandbox/guard.c` | `crates/deckhand-plugin-host/src/sandbox/` | `crates/deckhand-plugin-host/build.rs` |
| Nothing: `src/js_sandbox/{prelude.js,conformance_fixture.js}` are v1's and go with it | v2's own are `crates/deckhand-plugin-host/{src/sandbox/prelude.js,tests/conformance.js}` | The window's `crates/deckhand-shell/src/tests/conformance.rs` and `defaults/tests/mods.test.ts` read v1's until then, and v2's from then on |
| Any other C, Objective-C or JavaScript file in `src/` that a kept build or test still reads | `native/` | Found by searching both workspaces, `web/`, `tests/` and `scripts/` for paths into the root `src/` |

The checks that read `.odin` source are already gone (W2-G, W5-B, W6-C), so none has to move. W2-D already keeps its own copy of `core_macos.m`.

**Wave 6C exit gate:** the zero-Odin gate passes, and **both** the root workspace and `window/` build and pass their tests without `src/`. A green root workspace alone proves nothing about the window, which has its own `Cargo.lock`.

**Zero-Odin gate** (`scripts/check-no-odin.sh`, a required CI job from W6-D on). On a clean checkout with submodules it fails unless all of these hold:
1. `find . -name '*.odin' -not -path './.git/*'` prints nothing. There is no exception for fixtures, examples or submodules.
2. No Odin compiler call, flag or version pin (`odin build|test|run|check`, `ODIN_*`) remains in `build.sh`, `scripts/`, `tests/`, `tools/`, `.github/`, `devbox.*` or any `*.nix` file. Today the pins are `ODIN_VERSION` and `ODIN_SHA256*` in `.github/workflows/`, and `.github/actions/setup/action.yml` also names Odin.
3. CI has no Odin install step, job or cache.
4. The root `src/` folder is gone, and no tracked build, script, test or source file names a path in it. `window/src/` is a different folder and stays.

The check looks for the toolchain, not the word: comments, history and highlighting of users' own Odin files are not violations.

The full build and test run then passes on a machine with no Odin installed.

**Release gate:** the zero-Odin gate passes, the parity file is closed, every [journey](#finished-means-working) works on the real app with nothing half-built left, imports proven on real data, `World` and soak clean, all five [named acceptance checks](#named-acceptance-checks) pass, the [agent evals](#agent-evals) show no regression in any first-class harness, web access checked from a phone, no speed measure worse than v1 without the user's agreement, and `python3 scripts/check-cef-pin.py` (W0-F) green **on the day of the release**.

---

## 8. Decisions

### Resolved
Signed off by the user: D1–D3 and D8 on 2026-12-21, the others on 2026-12-22. Their rule for the last eight: parity and more, no legacy, and nothing that holds the feature set back.

| # | Decision | Resolution |
|---:|---|---|
| **D1** | **Live sessions at the v1→v2 cut** | **One prompt for the one-time switch: stop and switch, or cancel.** v2 can't adopt processes from the Odin holder, so running shells and unfinished agent turns end at the switch. Conversations resume by id. Cancelling goes back to the previous Deckhand ([§4.5](#45-cut-over)) |
| **D2** | **Machines reachable only through SSH** | **Not supported: a machine needs Tailscale or an open port** for direct QUIC, or TLS over TCP. No SSH byte pump. Setups that work today only through a jump host lose live access until they add one ([§3.6](#36-machines-ssh-to-pair-quic-to-work)) |
| **D3** | **Terminal size with several viewers** | **The viewer that last typed or focused sets the columns and rows.** Others scale or scroll |
| **D4** | **How v2 reaches users** | **A pre-release first, then everyone.** The v1 updater ignores pre-releases (`release_parse`, `src/core/update_core.odin`), so it is opt-in at no cost. The user picks the version number before Wave 6; the GPUI plan already calls itself 2.0 |
| **D5** | **Pairings, agent access and approvals** | **Start fresh.** They are security state in v1's formats. The cost is one re-pair per phone and one approval per plugin and service, which the user accepted |
| **D6** | **Undo of v1 changes after import** | **History and backups are kept, read-only.** Undo works for everything done in v2. Undoing old entries would bring the v1 ledger's rules into v2 |
| **D7** | **Speed and size gates** | **Never slower than v1** at idle CPU, hook start-up and terminal speed, against the numbers recorded at the GPUI release. **Size may grow a little,** since Tokio, `axum`, QUIC and TLS add some: the orchestrator sets that gate from the first real release build at the end of Wave 2 |
| **D8** | **What users call these: "mods" or "plugins"** | **`plugins` everywhere** (`plugin.toml`, `<data dir>/plugins/`, `plugin.store`, `plugins.<id>.data`, `PluginAction`, `deckhand-plugin-host`, `examples/plugins/`). `import_v1` copies v1 `<data dir>/mods/` once without modifying v1 files ([§3.10](#310-plugins), [§4.3](#43-state-imported-once)) |
| **D9** | **Start at login on macOS** | **A plist in `~/Library/LaunchAgents`, off until the user turns it on.** `SMAppService` breaks on every update of a self-signed build (spike S1). This is the explicit approval that `mods-and-services.md` asks for, and it replaces the rule of never writing to that folder. Nothing else may write there |
| **D10** | **Approving plugins and services, and reading their logs, on a paired machine** | **Yes, from this Mac's own window only,** which names the machine. A headless Linux machine has no window of its own. This replaces the user's decision of 2026-12-18 that logs are read only at the machine. Browsers, phones, agents, plugins and jobs stay refused ([§3.11](#311-managed-services)) |
| **D11** | **Who runs subagents** | **The core starts every agent that an agent starts through Deckhand,** as it starts any other (the user's decision of 2026-12-26; before, a fork of `pi-subagents` was to start Pi's). Each is a program of its own. That package is neither forked nor shipped, and what of it is left out stands in §2.3. **The core owns the truth:** one `Activity` per agent in all five harnesses, one `wait`, one notice stream. The sidebar, notices, peer status and Atlas read only that ([§2.3](#23-deckhands-own-sub-agents-in-place-of-pi-subagents), [§3.14](#314-agent-surface)) |
| **D12** | **Old tool names** | **They go in v2.** One generated name per idea (`tab`, `id`, `text`) from `deckhand-protocol`. A small fixed set of known aliases is accepted from agents, at the edge only ([§3.14](#314-agent-surface)) |
| **D13** | **A quota runs out** | **Switch only to a fallback model the user configured; otherwise park until the reset** ([§3.14](#314-agent-surface)) |
| **D14** | **How agents use Deckhand** | **One typed API** in `deckhand-protocol` generates the CLI, tool schemas, skills, docs and types. **The `deckhand` CLI comes first** in every harness, with a small native tool set (nine now, 12 at most) where a structured call wins. **Pi, Claude Code, Codex, Antigravity and Copilot each get a dedicated adapter**; `AcpHarness` is a lower-priority fallback for the rest. **Real-agent evals gate merges** and write the support table (narrowed to releases by D17). `deckhand_script` comes later ([§3.14](#314-agent-surface), [§6](#agent-evals)) |
| **D15** | **How a sandboxed Codex reaches the CLI** | **Through `deckhand_read` and `deckhand_run`,** the two native tools that agents without a shell get, under the same rules ([§3.14 C](#314-agent-surface)). Its sandbox can't reach Deckhand's socket today (`docs/CODEX.md` §7). That makes 11 tools, within the 12. If W4-B's first step shows that Codex can allow just that one socket, the two tools go again. The user's sandbox is never turned off |
| **D16** | **Terminal tabs beside a native channel** (Codex, Antigravity) | **Both.** The terminal tab stays, attached to the native channel where the agent allows it, and the chat view is offered too. Dropping the terminal would take away something people use today |
| **D17** | **What a failed real-agent eval stops** | **A failure stops a release, not a PR.** PRs are stopped by the exact checks that need no model. This narrows "evals gate merges" in D14, because at least three of the five harnesses probably can't run a cheap local model and a model's random slips would fail good PRs. **Still open until Wave 5:** where they run, with which accounts, and the monthly cap. Recommended: a Mac of the user's with separate accounts, because app tabs need a Mac with a screen ([§6](#agent-evals)) |
| **D18** | **How apps are listed and opened** | **Keep `.deckhand/apps.json`, for permanent apps only.** The lookup includes parent folders up to the outermost project. Agents open one-off programs directly, unless their shell is confined ([§3.15](#315-project-apps)) |
| **D19** | **May Atlas save a job that runs a script or has `access: full` without asking?** | **It asks, except on `Free`.** Today it doesn't ask on `Balanced` either (`src/core/safety_dial.odin`, `confirm_default_for`). Such a job later runs outside the limits of the agent that wrote it ([§3.13](#313-configurable-agent-policy--scope)) |
| **D20** | **What memory is in v2** | **One kind of note, a timeline for each project with summaries, one check for every route, and all of it in SQLite.** Notes stay in their project unless the user or Atlas shares them. Tiers, kinds, reminders and self-activating skill drafts go, and everything written in them is kept ([§3.16](#316-memory)). Approved by the user on 2026-12-22; changed by them on 2026-12-26: no notes in Markdown files, and v1's timelines with their summaries stay |

### Open
**Nothing blocks the build.** Four things still need the user when their time comes:
- **Wave 1:** a yes to the image route of #633, which is a new way to read files.
- **Wave 4 and Wave 5:** a yes before real agents are started for U9 and the evals, and for the evals which accounts and what monthly cap (D17).
- **Wave 6:** the version number, and the usual go-ahead for merges and releases.
- **At any time:** a feature that would get lost without this plan saying so.

**Already decided, not open:** CEF stays the embedded browser (user, 2026-12-22; Helium was looked at and won't be embedded), the crate layout, synchronous core, Tokio in the edge only, SSH for pairing only, separate holder and core binaries, patched QuickJS-NG, the user's own `git`, `ssh` and `curl`, and sandbox seams without sandboxes ([§3.12](#312-sandbox-seams-issue-625-readiness)).

**Only an idea, not approved and not part of v2's gate:** once the window has shipped, blocking ads and trackers in CEF's request handler.

---

## 9. Try First & Risks

### Try first
These are the parts nobody has proven yet. Each belongs to something v2 must have, so a "no" changes *how* it is done, never *whether*. **Each is the first step of the lane that builds it,** on that lane's branch, with one recorded command per answer.

| # | Lane | Question | Test | If it fails |
|---|---|---|---|---|
| U2 | W2-A | **Core shape.** Do `turn`, a nested wait for the window and stale results read well and replay exactly? | Done | **Answered:** the nested wait is dropped, one crate is kept for now ([result](#already-answered)) |
| U4 | W2-B | **Holder on macOS.** Do in-place upgrade and TCC attribution both work from Rust, from a **cold start** too? Do existing privacy grants carry over? | Done | **Answered:** yes, but for what only a person at the screen can see ([result](#already-answered)) |
| U6 | W2-D | **Answered by leaving it out:** the `__pty` trampoline was a second way to run a terminal, only for kept sessions off. The holder does it all, and is told to keep nothing ([§3.4](#34-holder-v2)) | W2-D 2c: the core killed, ended and replaced, with nothing kept | – |
| U7 | W3-D | **Index rebuild.** v1's index is 488 MB on the user's Mac. How long does a new one take, and is it usable meanwhile? | Made-up transcripts of that size, newest first. W6-E repeats it on real data | Longer background build with recent sessions first |
| U5 | W3-E | **Edge bridge.** Do the queues and wake fds keep up, and does the HTTP guard hold at 8 KiB and 4 KiB? axum fixes its message size at upgrade, so can the first WebSocket message be held to 16 KiB? | Flood a relay while timing the window's commands; send boundary-sized requests | Drive `tokio-tungstenite` directly for `/ws` |
| U9 | W4-B | **Agent channels.** Can Codex's terminal interface attach to an app-server that Deckhand starts for one tab, with its hooks and MCP servers still working? Can `agy`'s terminal and ACP share a conversation? Can a command in Codex's sandbox reach one named socket? Which of the five run unattended, and with a local model? Do the nine tools fit beside a user's own in Antigravity? Do Claude Code, Codex, Copilot and Antigravity show the model an image that an MCP tool returns? | The five real agents, run by hand with the user's agreement, in throwaway profiles. May run any time earlier, and W5-H uses the answers | Keep v1's hooks for that harness and declare what is missing (D15, D16); gate it on scheduled runs only (D17); return a screenshot's path where images don't show |
| U8 | W4-F | **Login agent and services without a terminal.** Does the agent start the core after a real logout, a reboot and an update? Is a service reliably found and stopped after its holder is killed? | Real Mac with a self-signed build; a service that daemonises, one that ignores `SIGHUP` | Ship `start = deckhand` only; give services a terminal again, as v1 does |
| U3 | W4-G | **QUIC on real networks.** Pinned raw public keys with quinn; Wi-Fi to Ethernet to Tailscale; sleep; UDP blocked. Does macOS's Local Network permission or firewall prompt for a launchd-started core? | Two real machines, one terminal flooding while another echoes keys | Self-signed certificates with the same pinning; a guided permission step in pairing |

### Already answered

**U1 Size** (2026-12-23, `rust/w1-d`, stub at `0075dbe23`; Linux x86-64, stripped release build)
- **Decision:** the grammars stay compiled in. Loading them on demand isn't needed (D7).
- **Measured:** the 22 grammars add 21.8 MB, 19.4 MB of it constant tables that compress well. Alone on the same base, `quinn` adds 2.8 MB, Ghostty 2.4, SQLite 2.2, `rustls` 1.5, `axum` 1.1 and Tokio 0.3; they share code, so the numbers don't add up. A stub with everything has 33.3 MB, 6.1 MB compressed. v1's released Linux core has 38.7 MB; the stub has none of v2's own code yet.
- **For W6-C:** fat LTO with one codegen unit saves 1.7 MB. `-Os` for the grammars saves next to nothing. The Mac's sizes weren't measured; W6-C sees them in the release build.

**U2 Core shape** (2026-12-22, `rust/spike-u2` at `b23b4ee7`, reviewed by another provider's model)
- **Decision:** `turn`, pending requests, slots with generations and one pipeline stay. The nested wait for the window (`ask`, `now` commands, the 250 ms budget) is dropped. It worked, but needed six rules this plan didn't have and about 150 of the engine's 714 lines, and no command needs it.
- **Measured:** 10,000 seeds, each run twice, replay byte for byte with it and without it. All 12 planted bugs were caught with it on. A reference kept across a wait doesn't compile; an index does.
- **What the prototype does *not* prove:** that the replacements keep today's behaviour. Its run without waits started every shell at 80×24, could report a save that left out unsent text, and had no owner for a program whose tab closed first. Its checks also missed a client left one view behind and every pending answer thrown away. §3.2 and §3.3 now say what must hold, and W2-A, W2-E, W2-F and W2-I have to show it.
- **One crate, for now.** After an edit to one domain, `cargo check` took 8.6 CPU seconds for 100,000 lines and 13.4 for 170,000: in proportion, not worse. This is generated code on a busy Mac. Two sizes, no split version timed, so W2-A times both layouts on real code before Wave 3 starts.

**U4 Holder on macOS** (2026-12-24, `rust/w2-b-sys`; macOS 27.2.1, arm64; `crates/deckhand-holder/tests/responsible.sh`)
- **Decision:** the holder is the launchd job itself. It declines responsibility only when it was started some other way.
- **Shown:** started by launchd from cold, it is responsible for itself, its children and grandchildren, before and after an upgrade in place. It meets the signing requirement of v1's published 0.32.3 core; one signed ad hoc doesn't.
- **Not shown:** macOS 14 and 15, and a real prompt. A person checks that a permission given to v1 isn't asked for again, and that a new prompt names Deckhand Core.

**U10 Crashes in the middle of something** (2026-12-23, `rust/spike-u10` at `6b1a83585`)
- **Decision:** §3.4's rule holds, with changes that are now in it: both directions have byte offsets, the core confirms what it has stored, and a new core goes on from its own offset. Messages stay whole in the core, not in the holder.
- **Measured:** two full runs on Linux at one commit, 14,102 and 14,109 runs with 28,946 and 28,681 kills at 56 points: no message lost or acted on twice, and every `unknown` has evidence about its own child or holder. 40,000 more random runs with 151,847 kills had none either. The reviewer's planted faults are caught. On macOS only an earlier commit (`4a329336d`) had a short run, all right.
- **Known limit:** if the holder is gone **and** the store is older than what happened (a power cut, a restored copy), work can be repeated or misreported unnoticed: 62 and 65 of 338 runs. The synced commit and the new epoch of §3.4 are the answer; W2-A builds them.
- **Review:** two rounds, the second by another provider's model after a filter had stopped the first one's. The messages and the simplifier's cuts hold; its corrections are in §3.4. It also found the checker too lenient in two places; both runs above are with the stricter one.
- **For W2-A and W2-B:** a prompt that waits goes out only when all that was read is dealt with, and never to a child known to be over. The prototype has no limit of time or bytes for what `HELLO` still does for an older link, nor for the core's wait for `WELCOME`, and it blocks its loop during an upgrade: the real ones have the limits of §3.4 for all three.

### Risks

| Risk | Mitigation |
|---|---|
| **One big release** hides problems until late | Real clients attach at the Wave 2 gate; every wave ends in something usable; pre-release first (D4) |
| **A feature nobody listed** | The parity list is built from source, scenes and docs, and checked by script |
| **A data file nobody listed** | The store check, plus an importer that never touches v1's files |
| **v1's updater, supervisor or service manager acts during the switch** | Nothing installed before consent, separate names, exclusive locks on both v1 files, a fixed stop order with a second look (§4.5), and a test with the real v1 release (W6-C) |
| **Odin moves on during the build** | Fixes only from Wave 3; each change adds a parity row |
| **A subtle behaviour change slips through** | [§5.1](#51-how-parity-is-enforced): tests of kept features are tried on v1 first, a reviewer looks only for what is missing, and only the user approves an unplanned loss. Then dogfooding on real data |
| **More network code is exposed** | Off by default, lazy, pinned keys, fuzzed parsers, a security reviewer on W3-E and W4-G |
| **Plugins are a way into the core** | One verb, one capability check, isolated contexts, and a sweep over every command (W4-I) with a security reviewer |
| **Whole-package approval annoys authors**, who re-approve on every edit | Personal panels in `ui/` stay live. The safety dial's rules for low-risk plugins are unchanged |
| **Several viewers at once is new behaviour** | Per-viewer state from W2-A on, tested in `World`; D3 is resolved |
| **Users' scripts and notes use old command names** | Import report and a rename table in the docs |
| **Shared crates resolve differently in the two lockfiles** | CI builds and tests the shared crates from both workspaces |
| **Going back to v1 and forward again** leaves two histories | The switch record, no merging, nothing scheduled before the user chooses, and the other store kept (§4.4) |
| **Deckhand can't limit a subagent that lives inside its parent** (Claude Code, Codex, Copilot) | It says so and refuses to start one as narrower. Pi's narrower ones get a process of their own ([§3.14](#314-agent-surface)) |
| **A silent or wrong reporter makes `Activity` wrong** | A lost reporter gives `Unknown`, never *idle*. States are computed from facts, and all five harnesses run one shared scenario |
| **CLI-first puts a token in agents' shells.** v1 takes Pi's tokens out of the environment on purpose (`integrations/pi/lib/protocol.ts:27-53`), so any program Pi runs could now act as that agent | One token per agent process, never wider than its parent's, good only inside that process and only while it lives; the trust root stays out of reach; a token never in argv, output or logs. Claude Code tabs work this way today |
| **Agents don't find a CLI command they had as a tool** | The generated skill, `help` with examples, next steps on every error, and evals that measure it. A command that agents keep missing can join the native set, up to 12 |
| **A harness changes its native channel** | A version floor per adapter, declared capabilities, and scheduled evals that notice first |
| **Evals are noisy or costly** | PRs are gated by exact checks without a model; real runs are weekly, with a measured margin and a spending cap |
| **Scripts parse the CLI's JSON**, which is no longer the default | `--json`, the rename table, and the import report |
| **Agents and users' own skills know the old tool names** | Argument aliases at the edge, the rename table, and the import report |
| **The embedded Chromium gets old again** while agents open any site with it | W0-F's weekly check, and the release gate |
| **Very new crate versions** | Re-check advisories and changelogs at W0-A |

### Limits of this plan
- How §5 splits the files of `src/core` into domains, and most crate caveats, come from the earlier audit of `main` `3527d752`. File and line totals, command counts, data paths, view selectors, window requests, §5's line counts, and the files and procedures cited were checked again at v0.32.0. The counts of globals, threads and atomic uses are by search pattern, so take them as sizes, not as lists.
- Data paths were checked in source and against one real macOS install. That install has no `docks/`, `mods/`, `services/` or `recovery/` folder, so those rows rest on source alone.
- Library behaviour in §3.5 and §3.6 comes from their documentation, not from running them. The SQLite flags and features in §2.2 were built and queried once, on macOS only.
- The switch in §4.5 was worked out from v1's source. It hasn't been run against a live v1 holder. The stop order was corrected after a review showed that the earlier one could erase sessions.
- The counts in §3.14 and §3.12 come from the 2026-12-22 audit of transcripts on one Mac. `desk_state` and `app_*` figures rest on a few sessions, and Copilot and native Codex use of Deckhand's tools was barely seen, so those two harnesses are the least proven.
- A discard overrules another git that stages the same file within the same few milliseconds, as in v1: git has no way to change an entry of the index only if it is still a certain one. No file's text is lost, and the other's staged text stays in git's store.
- Stall evidence from CPU and output is a new rule. A quiet network wait uses neither, so it can still raise one signal. No threshold has been tried on recorded runs.
- The native channels in §3.14 E come from the agents' documentation and v1's code. Only Pi's use of `agy acp` and v1's quota reads from Codex's app-server run today. The limits of 12 tools and 16 KB are proposals, and no eval has been run.
- Each agent in the background is a program of its own now. How much memory that takes beside v1's shared runner hasn't been measured; it takes a real Pi.
- The sandbox seams come from research for #625. No sandbox driver has been tried against them.
- The multi-viewer, resume, package-copy, `plugin.store` and remote-plugin designs are new. v1 has nothing equivalent to copy.
