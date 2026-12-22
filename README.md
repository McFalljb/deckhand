<p align="center"><img src="assets/icon/Mark.svg" width="88" alt="Skipper, Deckhand’s orange-capped robot" /></p>
<h1 align="center">Deckhand</h1>
<p align="center"><strong>A terminal-first IDE for coding with agents on macOS.</strong></p>
<p align="center">
  <a href="#install">Install</a> · <a href="docs/GUIDE.md#start-your-first-session">First session</a> · <a href="docs/images/deckhand-demo.mp4">15-second tour</a> · <a href="#documentation">Documentation</a> · <a href="https://github.com/McFalljb/deckhand/releases/latest">Latest release</a>
</p>

Run **pi, Claude Code, Codex, Antigravity and Copilot** in their own terminal interfaces.
Keep a shell and browser beside an agent, switch to the editor to review its changes, then
return to the same prompt. Manage instructions, tools and accounts across projects without
giving up each agent’s own commands or configuration.

[![Deckhand imports recipes from CSV: a pi session edits and tests code, the IDE previews the README, and a browser opens beside the terminal while Crew reports progress.](docs/images/deckhand-demo.gif)](docs/images/deckhand-demo.mp4)

[Watch the full-resolution MP4](docs/images/deckhand-demo.mp4) · [Open the screenshot](docs/images/deckhand.png)

*Recorded in the native app with fictional projects and scripted agent output.*

## Install

**Apple silicon Mac · macOS 14 or later.** [Read the installer](scripts/install.sh) or
[download the Mac ZIP](https://github.com/McFalljb/deckhand/releases/latest).

```sh
curl -fsSL https://raw.githubusercontent.com/McFalljb/deckhand/main/scripts/install.sh | sh
open -a Deckhand
```

The script checks the download’s SHA-256 and the app’s code signature, clears quarantine and
installs without `sudo`. Releases are **self-signed, not Apple-notarized**. For a manual install,
see [first-open instructions](docs/GUIDE.md#installing). Already running Deckhand? Use
**Deckhand → Check for Updates…** instead. The updater verifies the release signature.

### Requirements

Bring your own agent account. Setup can install agents and shows the command before running it.
For full integration use pi 1.4.0+, Claude Code 2.1.295+, Codex 0.163.0+, Antigravity CLI 1.5.1+
or Copilot CLI 1.0.119+. **Atlas and agent jobs require pi.** [Set up agents and accounts](docs/HARNESSES.md).

## Why Deckhand?

Suppose one agent is changing a CSV importer, another is running tests in a different project,
and a third needs a decision. Here’s how to work through that without losing your place:

1. **Start in a project.** Choose a main folder for Deckhand’s notes, chats and jobs. Then use
   **New… → Add project…** for your repository and **⇧⌘N** to start a session. Just browsing?
   **⌘O** opens a folder or file without registering a project.
2. **Try the change.** In **Session**, open a shell with **⌘T** or split a browser beside the
   agent. Use **Annotate** on a browser tab to point out a problem in your app.
3. **Read the code.** Press **⌘P** to open a file in **IDE**. Review diffs, stage changes and
   commit in **Changes**. Go back to **Session** to find your terminal layout as you left it.
4. **Answer the waiting agent.** Press **⌥⌘A** to jump there. The **Bridge** sidebar lists open
   sessions across machines. **⌘K** finds open work, saved conversations and commands.
5. **Come back later.** With the default background core, **⌘Q closes the window and leaves
   sessions running**. To stop everything, choose **Deckhand → Quit Deckhand and Stop All Sessions…**.

## Features

| To… | Use… |
|---|---|
| See what needs an answer | [Fleet and notifications](docs/GUIDE.md#what-needs-you-everywhere), or [Peek](docs/GUIDE.md#peek) without switching sessions. |
| Follow a long task | The [Inspector](docs/GUIDE.md#monitor-crew) for todos, questions and Crew. Open a worker’s output or diff from **…**. Give instructions in the parent session. |
| Reuse a setup | [Tools](docs/GUIDE.md#assign-tools) for shared definitions and workspace choices. Share [instructions](docs/GUIDE.md#instructions) across agents, then override them for a project or harness. |
| Work across repositories | A [Dry Dock](docs/GUIDE.md#dry-docks) brings selected directories together using clones, worktrees, copies or symlinks. |
| Check a running app | [Browser tabs](docs/BROWSER.md) for local previews, comments and supported agent controls. Take over the page whenever you need to. |
| Change Deckhand itself | **Inspect** (⌥⌘U) to [send a UI comment](docs/GUIDE.md#inspect-ui) to a chosen session. Save a theme, shortcut, layout or JavaScript panel in your [`ui` folder](docs/UI-API.md) and see it reload. A comment alone doesn’t edit code. |

## Atlas

Press **⌘J** to open a pi assistant that works across projects. Ask it to find an earlier
decision in local history or open a project session. In **Memory**, see which notes load into
sessions and which are available for search. Review proposed changes in **Inbox** and check
what changed in **Ship’s Log**.

For repeat work, create a [job](docs/GUIDE.md#jobs) in a project or use **All jobs**. Choose
which project owns it and where it runs, then schedule it once or on a recurring basis.
[Explore Atlas and job permissions](docs/ATLAS.md).

## How it works

The native window is Rust on [GPUI](https://github.com/longbridge/gpui-kit), drawn by the GPU with no
Electron or web view. Its panels are JavaScript you can change (QuickJS-JIT); approvals, input and
recovery stay in compiled code. Mods run apart from it, sandboxed in QuickJS-NG. Terminals use
`libghostty-vt`. A background core, written in Odin, manages sessions and jobs, and a separate process
holds the terminals so they can stay connected through a core update. [What survives a restart](docs/GUIDE.md#how-deckhand-runs).

### Status and limits

- **Other machines:** connect to Apple silicon Macs or Linux x86-64 hosts over SSH. Linux runs
  the core, not the desktop window. Only allow [machines](docs/GUIDE.md#machines) you trust to
  act as you. Continuing a conversation across machines is currently pi-only.
- **Web and phone:** [browser access](docs/GUIDE.md#deckhand-in-a-browser) is optional and off
  by default. Pair a trusted device and explicitly hand over the active view. The built-in server
  uses HTTP; use a private network, VPN or HTTPS proxy. Phone layouts have been checked in a
  browser, not on physical phone hardware.

## Documentation

| Start here | What you’ll find |
|---|---|
| [User guide](docs/GUIDE.md) | [First session](docs/GUIDE.md#start-your-first-session), [shortcuts](docs/GUIDE.md#all-shortcuts), [troubleshooting](docs/GUIDE.md#troubleshooting) and [local diagnostics](docs/GUIDE.md#diagnose-a-slow-window). Also under **Help → Deckhand user guide**. |
| [Harnesses](docs/HARNESSES.md) | Accounts and agent capabilities, [Claude Code](docs/CLAUDE-TABS.md), [Codex](docs/CODEX.md), bundled [pi](integrations/pi/README.md) and [Claude](integrations/claude-code/README.md) integrations. |
| [Atlas](docs/ATLAS.md) · [Persistence](docs/PERSISTENCE.md) | Jobs, memory, skills, approvals and what Deckhand stores locally. |
| [Browser](docs/BROWSER.md) · [App tabs](docs/TAB-PROTOCOL.md) · [Engine bridge](docs/ENGINE-BRIDGE.md) | Web previews and the draft interfaces for embedding native applications. |
| [UI API](docs/UI-API.md) · [Example mods](examples/mods/) · [Control protocol](docs/PROTOCOL.md) | Customize the interface or communicate with Deckhand from another program. |
| [Development](docs/DEVELOPING.md) · [Testing](docs/TESTING.md) | Build instructions, architecture, scenes, CI and releases. [Roadmap](docs/ROADMAP.md) · [Design records](docs/plans/) |

## Building and contributing

Check the [build requirements](docs/DEVELOPING.md#requirements) first, including the pinned
Odin and Rust toolchains and Xcode Command Line Tools.

```sh
git clone --recursive https://github.com/McFalljb/deckhand.git
cd deckhand
./build.sh run
./build.sh test
```

[Contributing](CONTRIBUTING.md) · [Report a security issue](SECURITY.md)

## Licence

[MIT](LICENSE) · [Third-party notices](THIRD_PARTY_NOTICES.md)
