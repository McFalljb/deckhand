<p align="center">
  <img src="assets/icon/deckhand.svg" width="96" height="96" alt="Deckhand icon" />
</p>

<h1 align="center">Deckhand</h1>

<p align="center">
  <strong>A native macOS desk for coding agents.</strong><br />
  Run <a href="https://pi.dev">pi</a>, <a href="https://code.claude.com">Claude Code</a>, and <a href="https://github.com/openai/codex">Codex</a> side by side in their full terminal UIs — with persistent background sessions, split panes, a built-in browser and code editor, multi-machine SSH, and an optional local learning layer.
</p>

<p align="center">
  <a href="https://github.com/McFalljb/deckhand/releases/latest"><img src="https://img.shields.io/github/v/release/McFalljb/deckhand?style=flat-square" alt="Latest release" /></a>
  <a href="#requirements"><img src="https://img.shields.io/badge/macOS-14%2B%20Apple%20silicon-1f2937?style=flat-square" alt="macOS 14+ Apple silicon" /></a>
  <a href="#how-it-works"><img src="https://img.shields.io/badge/built%20with-Odin%20%2B%20Metal%20%2B%20libghostty--vt-2563eb?style=flat-square" alt="Built with Odin, Metal, and libghostty-vt" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-MIT-22c55e?style=flat-square" alt="MIT licence" /></a>
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#why-deckhand">Why Deckhand</a> ·
  <a href="#features">Features</a> ·
  <a href="#atlas">Atlas</a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="#documentation">Docs</a>
</p>

![A pi session at work in Deckhand: the prompt is typed, the agent reads, edits and tests while its todo list fills in; then a Markdown tab is dragged into a split pane and a browser tab opens beside the agent](docs/images/deckhand-demo.gif)

```sh
curl -fsSL https://raw.githubusercontent.com/McFalljb/deckhand/main/scripts/install.sh | sh
```

---

## Why Deckhand?

Running one coding agent in a terminal is easy. Running five across three repos, a remote Linux box, a local dev server, and a pile of diffs turns into tab soup fast.

- **Real terminal UIs, zero wrapper tax.** Deckhand runs `pi`, `claude`, and `codex` directly inside a native **Odin + Metal + `libghostty-vt`** terminal — no Electron, no chat-box skin, no accounts or API keys of its own. You keep your own installs, configs, and subscriptions.
- **Sessions outlive the window and updates.** Every terminal lives in a detached background core and session holder. Close the window (`⌘Q`), restart Deckhand Core, or install a Deckhand update — your running agents never stop.
- **Built for triaging many agents at once.** Live status indicators, urgency-ranked **Attention** (`⌥⌘.`), one-keystroke jump to **Next waiting** (`⌥⌘A`), **Peek** (`⌃⌥⌘A`), and the **Deck** overview (`⇧⌘\`) let you stay on top of parallel work without hunting through windows.
- **The whole loop in one window.** Terminals, a tree-sitter code editor, a Markdown viewer, file tree, git staging/diffs, and a built-in Chromium browser your agent can inspect and drive — plus point-and-comment visual annotations that send cropped screenshots straight to your agent.

![Deckhand with three sessions open: projects and sessions with status dots on the left, a pi session in a split pane with a browser tab on a demo app beside it, and pi's todo list on the right](docs/images/deckhand.png)

---

## Features

### Coding agents & accounts
- **pi, Claude Code, and Codex** in their full terminal UIs, side by side in the same sidebar.
- **Multi-account switching** for Claude Code and Codex — launch any tab under the account you pick.
- **Live session telemetry:** status dots (`working`, `waiting for you`, `finished`, `error`), elapsed wait time, and the exact prompt or permission waiting on you.
- **Clickable terminal file links:** `⌘`-hover underlines local file paths and `file://` URLs (including `:line`, `#L123`, `#heading`, and `file.odin(line:col)`); `⌘`-click opens them directly in Deckhand's built-in Editor or Markdown tabs.

### Triage what needs you
| Shortcut | View / Action | What it does |
|---|---|---|
| `⌥⌘A` | **Next waiting** | Jumps straight to the next session waiting on you, on any machine. |
| `⌥⌘.` | **Attention** | Lists every waiting session ranked by urgency and wait time. |
| `⌃⌥⌘A` | **Peek** | Inspects a waiting session in a read-only panel without leaving your current tab (`⌘↩` to open). |
| `⇧⌘\` | **The Deck** | Shows every open session as a live card — status, agent, machine, and tabs at a glance. |
| `⌘K` / `⌘/` | **Palette & Shortcuts** | Every action is searchable in the command palette; `⌘/` lists every binding. |

Plus per-kind macOS notifications, sounds, and the top-bar bell.

### Split panes, editor, git & built-in browser
- **Split any way you work:** drag any tab to a pane's edge to split shells, agents, code, docs, and web previews side by side.
- **Built-in Chromium browser:** your session's agent can open pages, read DOM/outline/console/network, click, type, and take screenshots — and you stay in control.
- **Point-and-comment visual feedback:** click **Annotate** (`⇧⌘.`) on a browser or app tab, point at any element, and write a note — it rides along with your next message to the agent, complete with a cropped screenshot.
- **Files, Markdown & Git Changes:** tree-sitter syntax highlighting (13 languages), live-reloading Markdown viewer, project file tree with git status, and a Changes view to review diffs, stage, discard, and commit.
- **Agent-driven file opening & App tabs:** agents can open files right beside themselves (`deckhand show`, `desk_show` in pi), and native tools or game engines can render directly into an **App tab** the agent can call.

### Other machines & browser access
- **One sidebar across machines:** add your other Apple silicon Macs or Linux (`x86_64`) machines over your own `ssh` and `~/.ssh/config`. Deckhand installs and updates its background core there (`systemd --user` on Linux), and remote sessions, jobs, and alerts show up right alongside local ones.
- **Cross-machine handoff:** start a fresh session in the matching project on another machine (**New session on \<host\>**), or fork an active `pi` conversation onto another machine (**Continue this conversation on \<host\>**).
- **Deckhand in a browser (optional, off by default):** pair a desktop or mobile browser with a one-time code to access your sessions, terminals, Files, Changes, and read-only Atlas views ([guide](docs/GUIDE.md#deckhand-in-a-browser)).

### Safe Lua mods & harness overlays
- **Sandboxed Lua 5.4.7** (`deckhand do`) and a supervised mod host (`deckhand-mod-host`) with hash-pinned local approval and automatic 3-error blame/disable.
- **Native UI hooks:** add session panels, top-bar pills, hint bars, rate-limited notifications, and sidebar/file-tree styling (see working examples in [`examples/mods/`](examples/mods/)).
- **Cross-harness rule overlays** with unconditional safety guards.

---

## Atlas

### Control Center & scheduled jobs
- **Atlas (`⌘J`):** a dedicated full-width `pi` agent that can drive Deckhand itself — opening sessions, sending prompts, waiting for runs to finish, and opening its own notes and files as tabs inside Atlas.
- **Scheduled jobs:** recurring or one-shot `pi` prompts stored as plain Markdown notes in your main folder, with a visual editor, live `pi` model & thinking-level picker, and project selector.

### Optional local learning (off by default)
Turn on **Atlas learns** in Settings if you want Deckhand to index your local history and help your agents improve over time across **pi**, **Claude Code**, and **Codex** — without sending anything to a third-party cloud.

- **Local-first & budgeted:** full-text search (`memory-index.db`, SQLite FTS5) and loop detection run locally. Post-session reviews send only a secret-redacted digest to the `review_model` you pick on your own account, capped by a daily token budget.
- **Calm, decision-ready Atlas Inbox:** nothing changes how your agents behave without your say-so (unless you set a per-area Safety Dial to Free). Every card explains **what changes**, **why**, and **what happens if turned on**, with explicit **Turn on (`A`)**, **Dismiss (`D`, remembered and restorable)**, **Not now (`X` / `Shift+D`)**, live `USER.md`/`MEMORY.md` capacity gauges, and one-click atomic **Undo**.
- **What Atlas knows (Memory browser):** inspect every Loaded (`USER.md`, `MEMORY.md`) and Recall entry, lock/unlock items, move between tiers with live capacity checks, archive, or forget — with paired undo across files.
- **Additive, hash-pinned skill evolution:** Atlas proposes strictly additive `append_step` and `append_recovery` diffs (never silent full rewrites), verified against the skill's SHA-256 `body_hash` at approval time.
- **Multi-session pattern synthesis:** detects recurring corrections across sessions locally (zero LLM calls) and grounds cross-session proposals in real transcript citations.
- **Managed global instructions:** injects `<notes_root>/instructions/{AGENTS.md,CLAUDE.md,pi.md}` at session start across pi, Claude Code, and Codex without modifying your personal dotfiles.

| When | What happens | Do you approve it? |
|---|---|---|
| **While you work** | Local FTS5 indexing, prompt-time Recall, and streak counting across pi, Claude Code, and Codex; enabled runtime policies can nudge pi out of retry loops (no model calls). | Only policies you already turned on |
| **After a session ends** | Sends a secret-redacted digest to your chosen `review_model` (within your daily cap) to suggest memory notes, additive skill edits, or rules; checks past sessions for recurring retry loops. | Yes — waits in **Atlas → Inbox** (configurable via Safety Dials) |
| **Across sessions** | Detects recurring user corrections off-thread and synthesizes grounded multi-session patterns (lowest priority, ≤ 30% of daily budget). | Yes — staged to **Atlas → Inbox** with **Pattern** badge |
| **Sunday 09:00 (opt-in)** | Weekly Curator flags skills unused for a month and rules that aren't helping. | Yes — archival and edits require your approval |

See [How Atlas learns](docs/GUIDE.md#how-atlas-learns) and [ATLAS.md](docs/ATLAS.md) for the full design.

---

## How it works

Deckhand splits the UI from session ownership so crashes, window closes, and app upgrades never kill running work:

```mermaid
flowchart LR
  Win["Deckhand.app — Native Metal UI, Browser & App tabs"]
  Core["Deckhand Core — Projects, Sessions, Atlas, Jobs & Socket"]
  Holder["Session Holder — Owns PTYs, survives Core restarts"]
  Remote["Remote Mac / Linux Core — Over ssh, systemd on Linux"]
  Web["Browser Client — Optional, one-time pairing code"]

  Win <-->|"Signed same-user IPC"| Core
  Core <-->|"Adopted PTYs"| Holder
  Core <-->|"SSH tunnel"| Remote
  Web -.->|"Local / VPN HTTP"| Core
```

- **The window (`Deckhand.app`):** native Odin + Metal + Clay UI, `libghostty-vt` terminal rendering, tree-sitter editor, Markdown viewer, CEF browser tabs, and app tabs.
- **Deckhand Core:** manages projects, sessions, jobs, Atlas, notifications, and the local JSON control socket. Runs headless; `⌘Q` closes only the window.
- **The session holder:** owns every tab's PTY so terminals survive a restart or upgrade of Deckhand Core. On macOS, the window, core, and holder verify each other's code signatures under the same user (`src/trust`).

See [How Deckhand runs](docs/GUIDE.md#how-deckhand-runs).

---

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/McFalljb/deckhand/main/scripts/install.sh | sh
```

The installer downloads the latest release, verifies its SHA-256 and code signature, and installs `Deckhand.app` into `/Applications` (or `~/Applications`) without `sudo`. It won't overwrite a running Deckhand — use **Deckhand › Check for Updates…** to update in place while keeping your sessions alive.

- **Inspect first:** [read `scripts/install.sh`](scripts/install.sh) before piping to `sh`, or download the zip manually from [GitHub Releases](https://github.com/McFalljb/deckhand/releases).
- **First launch (self-signed build):** releases are self-signed (not notarized with an Apple Developer ID), so macOS Gatekeeper blocks the first open. Right-click → **Open** (macOS 14), **Open Anyway** in System Settings › Privacy & Security (macOS 15+), or run `xattr -dr com.apple.quarantine /Applications/Deckhand.app`. See [Installing](docs/GUIDE.md#installing).
- **First-run setup:** offers to install or update your coding agents (showing every command before running it) and lets you pick your main folder for notes, jobs, and chats.
- **Other machines:** add a Mac or Linux `x86_64` host in **Settings › Machines**. Deckhand verifies the signed release tarball locally and installs/updates its core over `ssh` ([removing it](docs/GUIDE.md#removing-deckhands-core-from-a-machine)).
- **Auto-updates:** Deckhand checks GitHub Releases about once a day, asks before updating, and verifies every update against its Ed25519 signature — sessions keep running through the handover.

> Migrating from `pi-desk`? See [From pi-desk to Deckhand](docs/GUIDE.md#from-pi-desk-to-deckhand).

## Requirements

- **macOS 14 (Sonoma) or later on Apple silicon (arm64).** Intel Macs are not supported.
- **At least one coding agent:** [pi](https://www.npmjs.com/package/@earendil-works/pi-coding-agent) `1.4.0+`, [Claude Code](https://code.claude.com) `2.1.295+`, or [Codex](https://github.com/openai/codex) `0.163.0+`. *(Atlas and Jobs require `pi`.)*
- **Optional:** remote Apple silicon Macs or Linux `x86_64` machines reachable via `ssh`.

---

## Status and limits

Deckhand is an active, fast-moving project. Expect rough edges and occasional format or protocol evolution between releases.

- **Self-signed binaries:** not yet signed with an Apple Developer ID or notarized, so Gatekeeper prompts on first open.
- **macOS window only:** Linux runs Deckhand Core and the session holder (as a remote machine target); the desktop window is macOS arm64 only.
- **Remote & Codex testing:** Codex tabs were built against a stand-in for Codex, and **Continue this conversation** was tested with stand-ins rather than between two physical machines. Only `pi` conversations can be continued onto another machine, and only from this Mac ([#115](https://github.com/McFalljb/deckhand/issues/115)).
- **Trust boundary:** a remote machine you allow to connect to this Mac acts as you here ([Machines](docs/GUIDE.md#machines)).
- **Web access:** served over plain HTTP (pair behind Tailscale, a VPN, or an HTTPS reverse proxy), displays one active view at a time, and a paired browser acts as you; not yet verified on a physical phone.

---

## Documentation

| Document | What it covers |
|---|---|
| [GUIDE.md](docs/GUIDE.md) | Complete user guide: every feature, shortcut, setting, Atlas, mods, data layout, and troubleshooting (also in-app under **Help › Deckhand user guide**). |
| [ATLAS.md](docs/ATLAS.md) | Atlas Control Center, Jobs, Memory, Skills, Rules, Review Loop, Pattern Synthesis, and weekly Curator. |
| [HARNESSES.md](docs/HARNESSES.md) | How Deckhand integrates pi, Claude Code, and Codex, harness-rule overlays, and managed instructions. |
| [CLAUDE-TABS.md](docs/CLAUDE-TABS.md) | Claude Code tabs, bundled plugin, and multi-account setup. |
| [CODEX.md](docs/CODEX.md) | Codex tabs, per-run tools, accounts, and limits. |
| [BROWSER.md](docs/BROWSER.md) | Built-in Chromium tabs, Annotate/comment mode, and agent browser control. |
| [UI-API.md](docs/UI-API.md) | The Lua UI API: components, extending and replacing the interface, conflicts, protected boundaries, broken-file recovery, and Edit UI. |
| [PROTOCOL.md](docs/PROTOCOL.md) | Local control socket: commands, schemas, state, events, mods, and limits. |
| [PERSISTENCE.md](docs/PERSISTENCE.md) | Everything Deckhand stores and restores (workspace, ledger, memory index, metrics, mods, overlays). |
| [TAB-PROTOCOL.md](docs/TAB-PROTOCOL.md) | How an external program embeds as an App tab (draft). |
| [ENGINE-BRIDGE.md](docs/ENGINE-BRIDGE.md) | Embedding a game engine in an App tab (design draft). |
| [ROADMAP.md](docs/ROADMAP.md) | What is shipped and what comes next. |
| [DEVELOPING.md](docs/DEVELOPING.md) | Building from source, architecture (window, core, holder, mod host, Lua sandbox), signing, and releases. |
| [TESTING.md](docs/TESTING.md) | Unit tests, test-mode scenes, and CI. |
| [plans/](docs/plans/) | Architecture & design records (background core, split panes). |

Bundled agent integrations: [`integrations/pi`](integrations/pi/README.md) · [`integrations/claude-code`](integrations/claude-code/README.md) · [`examples/mods`](examples/mods/).

---

## Building and contributing

Requires macOS 14+ on Apple silicon, [Odin](https://odin-lang.org/) `dev-2026-09`, and `clang` from the Xcode Command Line Tools.

```sh
git clone --recursive https://github.com/McFalljb/deckhand.git
cd deckhand
./build.sh run    # first build downloads pinned CEF (~135 MB, checksummed)
./build.sh test   # run the full unit test suite
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for pull request guidelines, and [SECURITY.md](SECURITY.md) to report a security issue.

## Licence

MIT — see [LICENSE](LICENSE). Third-party components and licences are listed in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) and bundled inside the app at `Contents/Resources/licenses/`.
