# Deckhand user guide

Deckhand keeps your coding agents, terminals and files together on your Mac. Each agent runs
in its own terminal, so you can use its usual commands. Switch sessions to work on something
else without interrupting a turn.

## Start your first session

1. [Install Deckhand](#installing). In [Set up Deckhand](#the-first-run), choose a **Main folder**
   for notes, chats and jobs. This is **not** the repository you want the agent to work in.
   Check **Agents on this Mac** if you need to install an agent, then choose **Finish**.
2. In the left sidebar (the **Bridge**), choose **New… → Add project…**. **Browse…** to your
   repository in the Mac's own folder chooser, or paste its full path. Adding a folder doesn't start an agent.
3. Press **⇧⌘N** for **New session…**. Check the project, machine and agent (called a *harness*),
   choose an account if needed, then press Enter. Try asking: *Where are the tests for this
   project, and how do I run them? Don't change any files.*
4. Press **⌘T** to run the tests yourself in a shell. Press **⌘P** to find a file by name.
   It opens in **IDE**. Choose **Session** to return to the agent, or **IDE → Changes**
   to review edits.
5. To come back later, select the session in the Bridge. If you closed it, search with **⌘K**
   and choose **Resume** on the saved conversation. **Open** returns to a session already open.

Just want to look around? **⌘O** opens a folder or file without registering a project.
For a conversation outside a project, choose **New… → New chat**.

**Before you quit:** by default **⌘Q closes the window, not your sessions**. Shells and scheduled
jobs can keep running. To stop them, choose **Deckhand → Quit Deckhand and Stop All Sessions…**.
See [How Deckhand runs](#how-deckhand-runs) for what survives a restart.

## Contents

| I want to… | Go to |
|---|---|
| Find my way around | [The window](#the-window) · [Quick switch](#the-palette-and-quick-settings) · [All shortcuts](#all-shortcuts) · [All palette actions](#all-palette-actions) |
| Start or resume work | [Projects, sessions and chats](#projects-sessions-and-chats) · [Everyday tasks](#everyday-tasks) · [Dry Docks](#dry-docks) |
| Set up an agent | [pi](#pi-in-deckhand) · [Claude Code](#claude-code-tabs) · [Codex](#codex-tabs) · [Antigravity](#antigravity-tabs) · [Copilot](#copilot-tabs) · [Harnesses](#harnesses) |
| Check on running work | [What needs you](#what-needs-you-everywhere) · [Status marks](#status-marks) · [Peek](#peek) · [Action items](#action-items) · [Crew](#monitor-crew) |
| Manage alerts and costs | [Notifications](#notifications) · [Usage](#usage) |
| Work beside an agent | [Tabs and splits](#tabs) · [Terminal](#the-terminal) · [Browser tabs](#browser-tabs) · [Comments](#comments-for-the-agent) |
| Edit and review code | [Files](#the-files-tab) · [Editor](#editor-tabs) · [Markdown](#markdown-tabs) · [Worktrees](#worktrees) · [Changes](#the-changes-tab) |
| Configure a project | [Settings](#the-settings-page) · [Instructions](#instructions) · [Assign tools](#assign-tools) · [Skills](#skills) · [Subagents](#subagents) |
| Automate work | [Atlas](#atlas) · [Jobs](#jobs) · [Services](#services) · [Limits and safety stops](#limits-and-safety-stops) |
| Connect another device | [Machines](#machines) · [Pair a browser](#deckhand-in-a-browser) · [Phone controls](#on-a-phone) |
| Customize Deckhand | [Appearance](#appearance) · [Quick settings](#quick-settings) · [Inspect UI](#inspect-ui) · [Mods and capabilities](#mods-and-capabilities) · [Hot reload](#hot-reload) |
| Update or recover | [Updates](#updates) · [Your data](#your-data) · [Backups](#backups) · [Troubleshooting](#troubleshooting) · [Diagnostics](#diagnose-a-slow-window) |

For developers: [commands and protocol](PROTOCOL.md), [building Deckhand](DEVELOPING.md),
[saved workspace](PERSISTENCE.md) and [Atlas internals](ATLAS.md).

## The window

### Find work in the Bridge

Look for Skipper, the orange-capped robot, and the **Deckhand** wordmark at the top left of
the Bridge title bar. On desktop, **⌘B** collapses the Bridge to a narrow strip of icons.
Use the top icon or press **⌘B** again to expand it. New, Atlas, Quick switch, Projects,
Fleet, Notifications and Settings stay within reach. Hover over an icon for its name.
Drag a column divider to resize it; double-click to reset its width.

- **Sessions** lists **open sessions**, not all your projects. Select a card to switch.
  Use **Find sessions** to narrow the list, then ↓ and Space to [peek](#peek) or Enter to open.
  The filter control beside it names what is shown (**All**, **Needs you**, **Working**,
  **Waiting**, **Pinned**); click it to choose. A disconnected link marks an offline session.
- **Projects** opens a two-pane finder for folders and their session history. Check the path
  under the name if two folders look alike. **Chats** finds conversations outside projects.
  Opening either library leaves your current session running. **Folders** lists recent folders
  you opened without adding them as projects.
- **New…** (⌘N) starts work. **Atlas** (⌘J) opens Deckhand's assistant with **Chat**, **Inbox**,
  **Memory** and **Activity & Audit**. Press ⌘J again to return.
- While sessions need you, a line under New… says how many (**2 need you**): click it for
  **Fleet**, activity across machines, or **Next** (⌥⌘A) to visit the next one. The **bell**
  opens [Notifications](#notifications), a history of events.
- Click the magnifying glass beside **Atlas** for **Quick switch** (⌘K).
  The **…** beside it opens **Bridge actions**: **Search**, **Fleet**, **Notifications**,
  **Usage**, **Inspect UI** and **Deck**. Right-click **New…** for the same menu.

Below the session list you'll find [Dry Docks](#dry-docks), **Projects**, **Chats**,
[**Machines**](#work-on-another-machine), **Open in IDE**, **All jobs**, [Mods](#the-mods-page), [Services](#services), [Usage](#usage) and **Settings** (⌘,). In a short window, hover over the icons
for their names. **Mods** shows how many mods are installed, and a dot while any needs you.
**Services** shows how many services are running, and a red dot while any has failed.

### Switch project modes

After the title, the desktop header shows the machine when it is not this Mac and, for splits,
the pane count or **Zoomed**. Use the modes in or below the project title bar: the current mode is
raised, and an underline marks the active tab. The **View** menu calls these **Sessions**, **Files**, **Jobs**,
**Project tools** and **Project settings**.

| Mode | What to do here |
|---|---|
| **Session** | Talk to the agent. Use **+** to add a shell, browser or app tab. |
| **IDE** (⇧⌘E) | Browse files, edit code, preview Markdown beside it or review Changes. The branch beside **Changes** opens the [checkout picker](#worktrees). |
| **Jobs** | See [jobs for this project](#the-jobs-tab). Choose **All jobs** in the Bridge to see other projects and machines. |
| **Tools** (the wrench) | [Choose which tools](#assign-tools) this project has. In a chat, it shows the tools of Chats. |
| **Settings** | See where the project's launch defaults, instructions, environment and tools come from. For app-wide preferences, use **⌘,** instead. |

**Session and IDE have separate tabs and splits.** Opening a file from Explorer, ⌘P or a
terminal link switches to IDE. A [Markdown preview](#markdown-tabs) you open while in the IDE
stays there, beside your code; one an agent shows you, or that you open from Session, opens in the
session's own tab strip beside the agent. **Open to the side** splits the IDE, not Session. Each mode
remembers its focused tab. Close one with **×**. Closing the last file leaves an empty editor;
closing the session closes both sets of tabs. A phone and Mac can choose different modes.

Project controls follow the session's project, or the selected project if no session is open.
The harness defaults to your last choice across projects. A project's last configured account
wins over the harness default, then Deckhand tries the last account used with that harness,
then the environment default. In **Instructions**, edit the project's `AGENTS.md` or `CLAUDE.md`.
Where there isn't a project override, **Edit** opens the shared setting or configuration files.

### Monitor Crew

Open the **Inspector** on the right with **⌥⌘B** or **Show Inspector** at the right of the
project title bar. Close it with **Hide Inspector** or ⌥⌘B. In a narrow window it opens
as a sheet; press Esc to close it.
**Inspect UI** in the title bar is different: it [annotates Deckhand's interface](#inspect-ui).

It shows the session on screen: its **Action items**, **Todos**, **Crew**, **Background shells**
and any other panels of its agents and mods, also while a shell or the Changes tab is in front. Fold
each section independently. While the Inspector is closed, a slim strip at the right edge counts
them: click one to open it. The strip's bell lists this session's notifications, and
**All notifications…** has the rest. Only the phone has a **Context** section for the harness,
model and project tools. On a phone, **Usage** and **Notifications** also appear in the Inspector
when there is information to show.

- **Crew** shows subagents. Each card has the agent's name and time, its status (**Working**
  in blue, **Done** in green, a waiting status in amber), the model, thinking level and context
  use the harness reports, and its cost when known. A thin bar under the card shows
  how full the context is: amber from 80%, red from 95%. Working and waiting counts are separate. Choose **View
  all** if there are more than three cards.
- Choose a card for its details: the whole task it was given, however long (the details scroll), model,
  thinking, context, tokens in, out and cached, cost, skills, start time, current tool, a
  workflow's steps (choose one for its own details), Claude Code's todo list for that subagent
  and the agent's latest output. Each shows when the harness reports it; Claude Code's tokens,
  context and thinking come from the subagent's transcript. **Open output** opens its output or
  transcript in a tab. **…** on the card and the buttons in its details offer the same controls
  supported by that run, such as **Open**, **Open Diff**, **Interrupt** or **Stop run**. For Claude Code
  and Antigravity, **Open transcript** opens an available transcript in a tab. An excerpt's
  **Transcript** line shows the filename; messages may still contain paths. Esc, × or **Close**
  puts the details away.
- **Background shells** lists each shell's command and how long it has run (or that it ended
  with processes left in its group). Choose one for its details: the whole command, its status,
  what it watches, its folder, exit code and start time, its latest output (the last 15 lines,
  secrets hidden) and its controls, if the agent offers any. **Open output** opens its whole log
  in a tab.
- **Give instructions in the parent session.** Crew has no controls to steer, reply to or
  resume a worker. Check the target in the confirmation bar before stopping a run.

If a machine goes offline, **Last reported** shows its last known state. On the Mac,
**Output unavailable** replaces the terminal. Choose **Reconnect** before using session controls.

### Close dialogs and confirm actions

Click **×** (**Close**), press **Esc** or click outside the top dialog. Forms that protect a
draft ignore outside clicks. In **New job…**, **Create Dry Dock** and the tool editor, × works
like Cancel or Back, including any unsaved-changes prompt. New-tab shortcuts close Settings
first. If you're composing text, editing a value or answering a prompt, finish or cancel it
before trying again.

When Deckhand needs you to confirm something (closing a running tab, quitting, removing an
account), a bar appears at the top of the window, above the tabs, with **Cancel** and **Confirm**
(plus a **1 of N** queue count when multiple confirmations wait; the Inspector lists every
pending confirmation). The rest of the window, open sheets and menus included, moves down to make
room for it, so the bar never covers a tab or a control, and you can still drag the window by its
tab strip. Nothing covers the bar either: a mod's prompt opens below it, and you can still click
**Cancel** or **Confirm**, or click the bar and press **Enter** or **Esc**. Confirmations raised directly by your own local UI action
auto-focus the bar (showing an accent border and `Esc` / `Enter` hints) while no modal sheet,
picker, menu or text field has focus — press **Enter** to confirm or **Esc** to cancel, or type
anything / click away / switch tabs to yield focus straight back to your active terminal, editor,
browser or app tab. Confirmations raised by agents, scripts, mods or remote clients never
auto-focus the bar or intercept keys from your active tab: click **Confirm** / **Cancel**, click
the bar to focus it, or run **Confirm pending prompt** / **Cancel pending prompt** from ⌘K.

### Scroll lists and panels

A list, panel, menu or dialog longer than its space shows a thin scrollbar at its right edge (a
row of tabs or chips wider than its space: at its bottom), and none when everything fits. Scroll
with the wheel or trackpad, drag the bar's thumb, or click the bar above or below the thumb to
move a page (where a row or tab lies under the bar, the click is the row's or tab's). In a
browser on a computer the bar stays visible; on a phone, swipe as usual.

### Installing

**What you need:**

- macOS 14 or later on Apple silicon (arm64). Intel Macs are not supported.
- At least one coding agent: pi 1.4.0 or later, Claude Code 2.1.295 or later, or Codex 0.163.0 or
  later. An older pi runs without Deckhand's integration ([pi in Deckhand](#pi-in-deckhand)); an
  older Claude Code runs with status from Deckhand's hooks only; an older Codex (0.157.0 or later)
  runs as a plain terminal tab, and one older than that does not start.
  Atlas and jobs need pi. The [first run](#the-first-run) can install them.
- Optional: [other machines](#machines) you reach with `ssh`: Macs on Apple silicon, or Linux on
  x86_64. Deckhand installs its core there for you.

The app is about 340 MB, most of it Chromium for the browser tabs.

**With the install script**, in Terminal:

```sh
curl -fsSL https://raw.githubusercontent.com/McFalljb/deckhand/main/scripts/install.sh | sh
```

It downloads the latest release and its `.sha256` from GitHub over HTTPS, checks the SHA-256,
clears the quarantine flag, checks the app's code signature (`codesign --verify --deep
--strict`) and installs `Deckhand.app` in `/Applications` (`~/Applications` when it can't write
there). It never uses `sudo`. It does not check the release's updater signature (`.sig`): a stock
Mac has no tool for it; the in-app updater checks it. It changes nothing while Deckhand or its
background core runs (⌘Q leaves the core running): update a running Deckhand with **Check for
Updates…**, which keeps your sessions ([Updates](#updates)). Options go after `sh -s --`:
`--version X.Y.Z` for a given release, `--dir PATH` for another folder. Then `open -a Deckhand`.
Installed this way it opens without a Gatekeeper prompt.
[Read the script](https://github.com/McFalljb/deckhand/blob/main/scripts/install.sh) before you
pipe it to `sh`.

**By hand:**

1. Download `deckhand-<version>-macos-arm64.zip` and its `.sha256` from the
   [releases page](https://github.com/McFalljb/deckhand/releases), and check it with
   `shasum -a 256 -c deckhand-<version>-macos-arm64.zip.sha256`.
2. Unzip it and move `Deckhand.app` to `/Applications`.
3. Open it. Deckhand is not signed with an Apple Developer ID or notarized, so Gatekeeper blocks
   the first open of a copy downloaded with a browser:
   - **macOS 15 and later**: open the app, close the warning, then click **Open Anyway** next to
     Deckhand in **System Settings › Privacy & Security**.
   - **macOS 14**: right-click (or Control-click) the app in Finder, choose **Open**, then
     **Open** again.
   - Or clear the download flag in Terminal:
     `xattr -dr com.apple.quarantine /Applications/Deckhand.app`.

   After the first open it starts normally.

Coming from pi-desk: see [From pi-desk to Deckhand](#from-pi-desk-to-deckhand).

### The first run

The first time Deckhand starts without a main folder, a **Set up Deckhand** dialog opens over the
window. The orange-capped robot on Setup and the welcome screen is Skipper, Deckhand’s app icon.
Choose a **Main folder**, then **Finish**. **More options** reveals Chats,
Accounts and Layout. These steps and the agent checks are optional.

- **Agents on this Mac**: pi, Claude Code, Codex, Antigravity and Copilot, each **Installed** or
  **Not installed**. Deckhand finds them by looking where the binary links to; it never runs one
  to ask. One agent is enough; Settings › **Harnesses** has each one's install and
  update commands and its accounts. Expand an agent to review the exact command. On the
  Mac, **Install** or **Update** runs it in Setup’s terminal. Type answers there or press
  **Control-C** to interrupt it. Setup stays open until the command exits. **Show terminal**
  reopens its output and **Check again** refreshes the checks. **Copy command** copies it
  without running it; some package managers only offer that option.
- **Main folder**, where your notes, jobs, memory, Atlas's prompt and chats live (see
  [Your folders](#your-folders)). The field holds the folder already set, else the one Deckhand
  found, with why: a folder named in pi's global `AGENTS.md` (`~/.pi/agent/AGENTS.md`), else in
  Claude Code's global `CLAUDE.md` (`~/.claude/CLAUDE.md`, or `$CLAUDE_CONFIG_DIR/CLAUDE.md`),
  that has a `sessions/` folder. Those two files are the only ones it reads. pi's and Claude
  Code's own folders (`~/.pi/agent`, `~/.claude` and above), your home folder and git checkouts
  are never offered. With nothing found it offers `~/Deckhand`, or `~/pi-desk` if only the
  older folder exists. Type any other path
  (`~/…` or `/…`) or click **Choose…** for the Mac folder picker (Choose the main folder…).
  **Pick…** lists other eligible suggestions when available.
- **Chats**: choose a separate folder (**Choose…**: Choose the chats folder…) or leave it blank
  for `chats/` inside the main folder.
- **Accounts**: add a Claude Code, Codex or Antigravity folder, rename an account, choose a
  default or remove it from Deckhand using the account’s **…** menu. **Cancel** discards
  an unsaved name. Saved account changes apply immediately, even if you
  later skip the folder choices. Adding a folder does not sign in.
- **Layout**: check the proposed folders before finishing. Use the tabs to revisit a step.
  Desktop browsers show a read-only Setup preview in Settings. Choose folders and manage
  accounts on the Mac named in the preview. Returning to Settings leaves the Mac's Setup alone.

**Finish** (or Enter in the main field) checks both folders before changing either, makes
missing standard folders (empty; nothing already there is moved) and closes the dialog.
If a folder cannot be used, a notice says why. **Skip** (or Esc) closes it for good: jobs stay off, and
the Jobs tab and Atlas offer **Set up Deckhand…**. Reopen it any time from Settings › Appearance
(**Set up Deckhand…**), the palette or the menu bar (Deckhand → Set up Deckhand…). Chats go to
the main folder's `chats/` unless you pick another folder here or in Settings.

### pi in Deckhand

Deckhand brings its own pi integration, so a pi tab needs nothing else installed: the status
marks, Atlas's tools, waits and prompts between tabs, reloads, comments for the agent, the Todos
and Crew panels, and the agents' browser and app-tab tools all come from it. It ships inside
`Deckhand.app` and Deckhand loads it into every pi it starts (`pi -e`, for that run only). Nothing
is installed into pi or written to `~/.pi`: pi outside Deckhand runs exactly as before.

It needs **pi 1.4.0 or newer**. When Deckhand sees (from pi's files on disk; it never runs pi to
ask) that your pi is older, it starts pi without the integration and a bar over the tab says so,
with **Copy update command** (`pi update --self`) and **Dismiss**; the setup sheet says so too, with
**Update** for the layouts it can update. Update pi,
then restart the tab.

The Todos panel reads [rpiv-todo](https://www.npmjs.com/package/@juicesharp/rpiv-todo) and the
Crew panel [pi-subagents](https://www.npmjs.com/package/pi-subagents), when you have them
installed in pi; another extension that publishes those panels itself takes them over. Deckhand's
bundled `agents` extension dynamically registers the four built-in roles (`deckhand.worker`,
`deckhand.reviewer`, `deckhand.researcher`, `deckhand.simplifier`) plus your custom global profiles
(`<main folder>/instructions/agents/<slug>.md`) and trusted-project profiles
(`<project>/.deckhand/agents/<slug>.md`, gated on project trust so untrusted repos cannot inject
agents or hijack skills) from unified YAML frontmatter without writer/read-only lockouts, routing
`fallbackModels` and `crossProvider` deterministically (defaulting automatic cross-provider picks to
subscription providers — `claude-bridge/*`, `antigravity/*`, `openai-codex/*` — so it never silently
bills a direct paid API key), wiring bare-name `mcpDirectTools` (omitting the generic `mcp`
dispatcher when an explicit `mcpServers` allowlist is set), and passing detached async worker memory
briefs via a `0600` temp file (`DECKHAND_WORKER_BRIEF_FILE`).

**Follow a pi workflow in [Crew](#monitor-crew).** Expand a workflow to see its steps. Each
card shows its model, thinking level and context use. Choose a card for more, including its
task and current tool. Waiting and attention cards come first.
Completed runs stay for five minutes, other ended runs for ten.

- **… → Open** is local to this Mac, not available in read-only or child sessions. It opens
  the child's output inside its run folder, or a transcript or session file inside pi's
  sessions directory. While the run is starting, `pi-subagents` can show a live transcript
  preview. You can't open a child saved outside pi's sessions directory from its card.
- **Open Diff** shows a writer's worktree. **Interrupt** pauses a running single-step native
  pi child. **Stop run** stops a queued or paused single run, a single-card workflow or an
  external CLI run. To stop a whole workflow, choose **Stop whole run** in the workflow's
  **…** menu, not a step's menu. Runners such as external jobs may not support stopping.
- Destructive actions ask in Deckhand's confirmation bar. If the run ends or changes state
  before you confirm, Deckhand sends nothing.

When `rpiv-todo` is loaded in a Deckhand pi tab, Deckhand also restates the session's open todos to the
agent after compaction, after `/tree` or resume, and after a long stretch (40 assistant replies
since the last full todo list) so open work survives compaction without the model having to
remember. Each restatement is framed as a reference reminder (`[Deckhand reminder: this session's
open todos, restated after <reason> for reference; the user's latest message takes priority. Keep
them current with the todo tool.]`) and shown as a visible one-line entry in the transcript
(`Deckhand restated N open todos to the agent`) that you can expand to read the full list.

#### Google Antigravity in pi tabs (preview)

With Google's Antigravity CLI installed (`agy` on your `PATH`, or another path set with
`/antigravity path`; version 1.5.1 or newer, 1.5.25 recommended), a pi tab can use your Antigravity models. Without it, only
**`/antigravity`** is there: it links to Google's download page for agy and offers to set agy's
path (Settings › Harnesses can also install it for you: **Install agy…**, see
[Harnesses](#harnesses)); once it is set, the rest turns on in the same tab. Deckhand runs your own agy for each pi session (`agy acp`) and agy does the whole
turn: its model, its tools, its own instructions. Deckhand never reads or stores your Google
sign-in; agy keeps it.

**Setting up.** Type **`/antigravity`**: it shows whether agy was found and its version, and each
account with its sign-in method, whether it is signed in and how many models it has, then a menu to
add an account, sign in, sign out or remove one. For one Google account with an Antigravity plan,
**`/antigravity login`** is all you need: it shows a Google link, you sign in there and paste the
code the Antigravity page shows. Then **`/model`** lists your models.

**Handing a task to Antigravity.** With agy installed, every pi tab's model (any
provider) also has an **`antigravity`** tool: it hands a self-contained task to a fresh
Antigravity session in the tab's folder, on the account it names (else `default`), and gets
Antigravity's final answer back; you see its progress while it works. Antigravity sees nothing
of the conversation but the task, its actions are approved as in a tab (see **Approvals** below;
the answer lists what was refused), and Esc cancels it.

**Accounts.** Each account is its own provider in `/model`: `antigravity` for the default account,
`antigravity-<name>` for the others (for example **Gemini 3.8 Pro (Antigravity: work)**). You pick
an account by picking its model; Deckhand never switches accounts by itself, not even when one runs
out of quota. Each account has its own agy profile, so its sign-in and history stay separate; your
`~/.gemini` skills, `AGENTS.md` and `GEMINI.md` are linked into every profile Deckhand makes.
Deckhand also finds the agy profiles you already have and lists them in Settings (see
[Antigravity accounts](#antigravity-accounts)); those are used where they are, never copied.

- **`/antigravity add <name> [method]`** adds an account. The methods: `oauth-personal` (a Google
  account, the default), `oauth-business` (Gemini Enterprise; asks for the GCP project and
  location), `gemini-api-key` (a Gemini API key), `agent-platform` (Agent Platform / Vertex AI: an
  API key, or a project and location with your Application Default Credentials).
- **`/antigravity login <name>`** signs an account in. For an API key, run **`/login
  antigravity-<name>`** instead: pi asks for the key without showing it and keeps it in its own
  credential store, as it does every API key; it is never written to Deckhand's files.
- **`/antigravity logout <name>`** signs out (agy forgets the saved sign-in; the history stays).
  One Google account holds the macOS keychain sign-in, which agy outside Deckhand uses too:
  signing it out signs that out. Another Google account with no sign-in of its own is not used
  until `/antigravity login <name>` gives it one (for agy's own `~/.gemini`, that sign-in file is
  what agy outside Deckhand then uses too).
  For an API key, `/logout` and pick the account's provider.
- **`/antigravity remove <name>`** removes an account, its profile and its history, after asking
  (without a window to ask in, add `--yes`). The default account stays. An account whose folder
  Deckhand found or you added is only taken off the list: its folder is never deleted. The
  account that holds the macOS keychain sign-in is signed out of the keychain first; if agy
  cannot sign it out, the account stays, and `--force` removes it anyway (the next account to use
  the keychain then has that sign-in). Settings does not remove that account: its row says to use
  `/antigravity remove` in a pi tab.
- **`/antigravity models <name>`** lists an account's models again. You rarely need it: `/model`
  shows each account's models from the last list as soon as pi starts, and a list over 10 minutes
  old is refreshed quietly in the background. An account found signed out there keeps its models,
  and `/antigravity status` says `sign in: /antigravity login <name>`. Deckhand never starts a
  sign-in by itself. But in a turn of the keychain account (or a Gemini Enterprise one), agy
  itself may open a browser to sign in when it finds none. The other Google accounts, and every
  background listing, are told there is no browser, so they never do.
- **`/antigravity approvals ask [name]`** makes Deckhand ask you before every action of that
  account's agy; **`/antigravity approvals allow [name]`** goes back to the default.
  **`/antigravity approvals`** alone shows each account's setting.
- **`/antigravity compact`** compacts the live Antigravity context on the current branch, even if
  the visible conversation is short; pi's transcript follows at the end of your next turn.
  Antigravity also compacts automatically when its context crosses pi's `compaction`
  threshold: the model's context window minus `reserveTokens` (or its `<provider>/<modelId>`
  override in `modelOverrides`). On `agy 1.5.32+`, Deckhand passes that threshold to `agy acp` via
  `AGY_CLI_AUTO_COMPACT_OVERRIDE` (re-syncing cleanly via `session/resume` if you switch to a model
  with a different threshold) so `agy` compacts natively at the exact limit without interrupting
  turns; on older `agy` versions that advertise `/compact`, Deckhand sends `/compact` at safe
  post-tool boundaries mid-turn and after completed turns. Set `compaction.enabled` to `false` to
  turn automatic compaction off.
  Whenever agy compacts, pi compacts its own transcript too, with a real summary that agy writes
  in a separate session with no tools (one attempt, so at most one extra model call, per agy
  compaction; a failed one is not retried). Older messages then
  leave pi's visible history, as with any other pi model, so switching to another model never
  sends it a transcript far larger than what agy held. pi also compacts at the end of a turn when
  its transcript outgrows the threshold although agy's context did not (after a new agy session,
  or in an older long session), but not while a tool or an agy step is still running, not in a
  one-shot (`-p` or json) run, and not when pi's transcript is too small to be worth a summary. If
  agy cannot write the summary (an error, 90 seconds with nothing from agy or 6 minutes in all, or
  agy trying to use a tool), pi's compaction is cancelled with a one-line notice and nothing is
  cut; Esc stops the summary. A transcript larger than half the model's window is summarized from
  its most recent part, and the summary then starts with a line saying its earliest part is not in
  it. Pi's
  plain `/compact` first runs agy's `/compact` on the live session (it is cancelled if agy fails
  or reports no reduction), then summarizes pi's transcript; when `agy` does not advertise
  `/compact` (such as `deckhand-pi` agent sessions) or when pi's cut would drop the answer
  that links pi's transcript to agy's session, agy's `/compact` is skipped, pi summarizes and cuts
  its transcript, and the next turn starts a new agy session from pi's summary.
- **`/antigravity path /full/path/to/agy`** runs that agy instead of the one on your `PATH` (it must
  be an executable file); **`/antigravity path`** alone goes back to your `PATH`. It works before
  Deckhand has found any agy, and the accounts and models appear without restarting the tab.

An API key or Google variable in pi's environment (`GEMINI_API_KEY`, `GOOGLE_API_KEY`,
`GOOGLE_CLOUD_PROJECT` and the like) never reaches agy, so it cannot bill a key instead of your
plan. Accounts are kept in `~/Library/Application Support/Deckhand/antigravity`
(`~/.local/share/deckhand/antigravity` on Linux). If Google answers that the account needs a plan,
the error links to https://antigravity.google/docs/plans; if an account is not signed in, the error
names the command to run.

**Using it.**

- The answer streams as text; agy's thinking, its plan, commands, edits and any refusals or
  confirmations show as thinking, while routine file reads and live tool activity show in the status line.
- **Deckhand and pi extensions.** Every non-built-in pi extension tool active in the tab
  (`browser_*`, `desk_show`, `app_*`, Atlas's `desk_*` in Home, `bash_bg`/`monitor`/`wake_later`,
  `todo`, `subagent`, and any other pi extension you installed) is bridged into the agy session
  through a local per-session MCP server (`deckhand-pi`). When a tab has more tool schemas than fit
  comfortably inside Antigravity's eager declaration budget, Deckhand declares core tools directly
  by priority and exposes the remaining tools through a `deckhand_tool` gateway on the same server
  so nothing is silently dropped. When agy calls any of those tools (directly or through
  `deckhand_tool`), pi itself runs it under pi's own policies, Deckhand tokens, TUI rendering and
  panels, and returns the result (including screenshots) to agy. Once Deckhand detects agy 1.5.25
  or newer, new pi provider sessions on managed profiles use `deckhand-pi`. It keeps native file,
  shell and task tools, but leaves out overlapping built-ins and bundled skills. Workspace rules
  and skills still load. As a fallback on managed profiles, including with older agy versions,
  agy's built-in subagent tools (`invoke_subagent`, `define_subagent`, and `swarm`) are blocked by
  a profile `PreToolUse` hook whenever Deckhand's `subagent` tool is available and reachable in the
  tab (steering the model to Deckhand's `subagent` tool), and unconditionally for the whole session
  in read-only sessions and delegated subagent child sessions so an Antigravity model there cannot
  start agy's own subagents (if a child session has Deckhand's `subagent` tool available, it steers
  to that tool instead). Likewise, the `antigravity` delegate tool is not offered in delegated
  subagent child sessions (the `antigravity/*` model provider still works), and in non-child
  read-only sessions it applies the same no-delegation hook block to every agy session it starts.
  Note that in a writable child session this hook block is steering rather than a security
  boundary (agy's own shell commands could alter the deny file); in read-only sessions mutating
  commands are refused, and in every session any subagent's own edits and commands still go through
  Deckhand's approvals. In-place user profile folders are not modified, and standalone Antigravity
  tabs do not set `DECKHAND_AGY_FIRST` (the hook answers `allow`, leaving agy's normal handling
  unchanged). To opt out of the hook only, set `"enabled": false` on the `"deckhand-first"` entry in
  that profile's `config/hooks.json` (Deckhand preserves it across updates; opting out also turns
  off the read-only/subagent hook block for that profile). pi's skills (such as Atlas's
  `deckhand-desk` skill), appended instructions and custom extension prompt sections are forwarded
  to new agy sessions as well.
- agy keeps the conversation itself; pi's own transcript is compacted with agy (above).
  When `rpiv-todo` is loaded and open todos exist, agy's own automatic or manual `/antigravity
  compact` also restates them so they arrive on the next turn.
  Deckhand goes on in agy's session only when it holds exactly the conversation you see. If you
  `/fork` from the latest answer while another pi session still holds that agy session, Deckhand
  forks the agy session natively (`session/fork` on agy 1.5.23+) so the new branch keeps full
  history without affecting the original tab. If another model answered earlier, you went back in
  `/tree`, `/fork`ed or `/resume`d an older branch, or agy cannot resume or fork that session,
  Deckhand starts a new agy session and gives it the conversation so far as text. Idle agy
  processes are closed automatically after 15 minutes to reclaim memory and resume transparently on
  the next message. If pi retries a message that had already reached agy, agy is told so.

**Approvals.** agy runs in its `default` mode, where it asks before it edits a file or runs a
command, and Deckhand answers each time, the way a pi tab treats pi's own tools: the action just
runs, with no question, wherever the file is. Deckhand approves it for that one time only, so agy
never keeps a standing permission. Calls to Deckhand's own `deckhand-pi` MCP bridge are allowed
automatically because pi itself gates and runs them. Deckhand asks you only where you asked it to.
The exceptions:

- **Commands** go through your guardrails rules (the same `ask` and `block` rules as pi's own
  shell commands, from pi's guardrails config and the project's `.pi/guardrails.json`): a `block`
  rule refuses the command, an `ask` rule asks you first. Your rules apply even with the optional
  guardrails extension off.
- **A read-only session** (a read-only job or read-only subagent) refuses every edit, every command
  that changes something, and agy's other non-read tools (external MCP tools); reads, searches and
  bridged pi tools (which enforce read-only in pi) still run. On Deckhand-managed profiles with the
  `deckhand-first` hook enabled, agy's built-in subagent tools (`invoke_subagent`,
  `define_subagent`, `swarm`) are also blocked by the hook in read-only and delegated subagent
  sessions — including runs started by the `antigravity` delegate tool in non-child read-only
  sessions (the delegate tool itself is not offered in delegated subagent child sessions). In a
  writable child session this block is steering, not a security boundary (agy's own commands could
  alter the deny file), whereas in read-only sessions mutating commands are refused; in-place
  profiles and profiles with `"enabled": false` are not covered by the hook, and in every session
  any edits or commands a subagent tries still go through these approvals.
- **Credential files** are never read or changed: pi's sign-ins (`auth.json`, `oauth.json`,
  `mcp-auth.json`, `models-store.json`, `cursor-sdk*.json`, `intercom/`) and secret-named files
  inside its agent folder, Claude Code's `.credentials.json` and `.claude.json*`, Codex's
  `auth.json`, Antigravity/Gemini token files (`acp_token.json`, `oauth_creds.json`,
  `google_accounts.json`), and SSH private keys (`~/.ssh/id_*`, `*.key`, `*.pem`, `*.p12`).
  Session transcripts (`~/.claude/projects/`, `~/.codex/sessions/`), agy's own `brain/` and `tmp/`
  folders, and ordinary folders are allowed. A command naming a protected credential file, or a
  search/listing directly inside `.ssh` or `intercom/`, is refused too. This is a best effort for
  commands: one that first moves to such a folder (`cd ~/.pi/agent && cat auth.json`) is not
  caught.
- **agy asking to leave its default mode** is refused, so its requests keep coming to Deckhand.
- With **`/antigravity approvals ask`**, every action is asked first.

A refusal is a line in the thinking, never a question. Where Deckhand would ask but cannot (pi in
print or JSON mode, or the `antigravity` tool used where there is no window to ask in), which is
only for your `ask` rules and `ask` mode, the action is refused. When agy asks you a question, Deckhand shows
its choices in a menu, or asks for the answer; without a window the question goes unanswered.
agy sometimes asks in its answer instead (a numbered list of choices) and waits: Deckhand then
shows those choices in a menu too, with **Type my own answer…**, and sends your pick to agy at
once. Without a window, or if you close the menu, the status says **Antigravity is waiting for
your answer**: your next message is the answer.

agy stops its turn when Deckhand refuses an action. Deckhand then asks it to carry on without that
action and to report what it did and didn't do. The rest of the answer follows in the same reply,
and a line in the thinking says so. Deckhand asks at most 3 times per message, and never after you
said no yourself or pressed Esc. Then the answer just says agy stopped.
Commands, edits, user confirmations and refusals each show as one line in the thinking, for example
`✓ ran: npm test`, `✓ allowed: edit app.ts`, `✓ you allowed: npm publish` or `✗ blocked by
guardrails: rm -rf build` (routine auto-allowed reads and bridged pi tools stay out of the thinking
stream so model thoughts stay readable); secrets in a command are hidden. Stopping the turn (Esc) while Deckhand is asking dismisses the question and
refuses the action. This guards what agy asks to do. It is not a sandbox: what agy does without
asking is not seen.

## How Deckhand runs

Deckhand is three programs:

- **The window** (`Deckhand.app`): what you see and type into. Browser tabs, app tabs and
  unsaved editor files live here.
- **Deckhand Core**: your projects, sessions and tabs, jobs, Atlas, the bell and the control
  socket. It runs on its own (`Deckhand Core.app`, inside `Deckhand.app`), and the window is a
  view of it. With no window open, its macOS notifications come from Deckhand Core.
- **The session holder**: keeps the terminals of your pi, Claude, Codex and shell tabs, so they outlive
  Deckhand Core when it restarts or updates.

**⌘Q closes only the window** (so do Quit in the Dock and closing the window). Your sessions,
shells and jobs keep running. The first time, a bar at the top of the window (under the
confirmation bar, if one shows) says so, and the window stays open until you click one of its
buttons: **Close Window** (or press ⌘Q again) closes it, and the bar doesn't come back;
**Stop All Sessions and Quit…** is the menu item
below; **Cancel** keeps the window. If Deckhand's background core has stopped, the window just
closes. Open Deckhand again and everything is as you left it, a turn that went on meanwhile
included. With unsaved files, or a job you are writing that is not saved, Deckhand asks before it
closes, also when you quit it from the Dock or by a script. Logging out, restarting and shutting down
your Mac do not wait for that.

**Quit Deckhand and Stop All Sessions…** (the Deckhand menu) stops everything: the window,
Deckhand Core, the holder, every tab's program and every [service](#services). It asks first while
something runs, and names the services that will stop. A job you are writing is asked about before
that. The next
start restores your sessions as after any quit: pi and Claude resume their conversations, shells
start fresh.

**What survives what:**

- **⌘Q, or closing the window**: pi, Claude, shells and jobs keep running, schedules too.
  Browser pages close and load again when you open Deckhand. **App tabs stop with the window.**
  If you reconnect to the same background core, the tab stays open. Choose **Restart** to run
  the app again. This starts a new process; it can't recover unsaved state inside the app.
- **[An update](#updates)**: sessions keep running, and their screens come back as they were.
  Pages reload. Restart stopped apps from their tabs, or use **+ → App tab…** if the tab is gone.
  A job run has up to two minutes to finish, then stops
  ("stopped (update)").
- **Deckhand Core crashes**: sessions keep running in the holder, and their screens are rebuilt
  from the last 1 MiB they printed. A job run in progress stops.
- **The Mac sleeps, or Deckhand Core stalls for a while**: sessions keep running. If the holder
  stopped hearing from Deckhand Core meanwhile, the core attaches to it again and its tabs carry
  on. Both logs (`holder.log`, `core.log` in the runtime folder) give each line's time in UTC.
- **The session holder crashes** (its process is gone, or its process id now belongs to another
  program) while **Keep sessions running** is on:
  Deckhand starts a new one by itself and a toast says "Session holder restarted". The sessions
  the old one kept have ended: their tabs restart as usual (pi, Claude and Codex resume from
  their files, shells start fresh), and services start again by their rules. If a new holder
  doesn't start, Deckhand tries again after 5 seconds, 30 seconds, 2 minutes, then every 10
  minutes, never in a loop; meanwhile the bar below offers **Restart session holder**.
- **The session holder stops answering** (its process still runs) and attaching to it again
  fails: a bar over the centre says so. Deckhand never replaces it by itself, since its sessions
  may still run there. The sessions it kept can't be reached from here, and tabs you open
  meanwhile run in Deckhand Core itself, so they don't outlive it. **Restart session holder** on
  the bar: if the old holder still runs, Deckhand attaches to it again and its sessions come back
  to their tabs; if it is gone, a new holder starts and the ended tabs restart as usual. If the
  old holder runs but still doesn't answer, Deckhand never starts a second one beside it: the
  button then reads **Stop it (ends its N sessions) and start a new one**. Either way, new tabs
  keep running again.
- **Stop All Sessions, a logout or a restart of the Mac**: everything stops. The next start
  restores your sessions. Scheduled jobs wait until Deckhand runs again.
- **Services** ([Services](#services)) follow the same rules, with one difference: Deckhand stops
  them itself. ⌘Q, an update, a crash of Deckhand Core and the Mac sleeping leave them running in
  the holder, and the next core takes the same process back. **Quit Deckhand and Stop All
  Sessions…**, and any quit while **Keep sessions running** is off, stop every service first
  (SIGTERM, then SIGKILL after 10 seconds; at most 12 seconds in all). If the holder crashes, its
  services end with it; what is left of a service's processes is cleaned up, and once the new
  holder runs each starts again by its rule. If the holder stops answering, its services show
  **Away** and are never started a second time beside it, however long it takes. After a restart
  of the Mac, Deckhand never signals a process by what it recorded before it: those records are
  forgotten, and the services start by their rules.
- **A Deckhand Core or session holder left from an earlier login**: programs started there can't
  look up accounts, reach the system's DNS or use the GPU compiler, so Deckhand replaces them when
  you open it: a toast says "Replaced Deckhand's core from an earlier login", and another how many
  sessions restart. As after Stop All, pi, Claude and Codex resume their conversations and shells
  start fresh.

**When Deckhand Core stops by itself.** With no window, no tab's program running, no job run, no
scheduled job and nothing running on another machine it is linked to (whose alerts it shows) for
10 minutes, it saves and exits; opening Deckhand starts it again. If it
crashes, the holder starts it again and the window reconnects. A reconnect that fails (the core
answers but drops the window, or sends it nothing, or a core can't be launched for a moment) is
tried again after a short wait (a quarter of a second, then longer). "Reconnecting to Deckhand's
background core…" stays at the bottom of the window until it is back ("Reconnected", briefly).
Meanwhile what needs the core (typing in a terminal, closing or renaming tabs, the Files tree,
settings) is refused with "Not connected to Deckhand's background core yet. Try again in a
moment." It is not kept for later; ⌘S still saves an open file. The window gives up only when no
core answers for 15 seconds (a sleep of the Mac doesn't count) or six tries in a minute fail: then it
says "Deckhand lost its background core", with the reason, how the connection ended, and where
its log is; files with unsaved changes stay open so you can save them. If it keeps crashing (or never
comes up), the window offers **Use Previous Core** (the one from before the last update) . The palette's **Use previous core** does the first at any time;
that choice holds until you install another version.

**Settings that change this** (in Settings › Sessions & files and the palette; only you can change
them):

- **Keep sessions running when Deckhand quits** (on by default):
  tabs' programs run in the session holder. Off, they stop whenever Deckhand Core stops.
- **Run sessions in a background core** has no effect any more: sessions always run there, and the
  switch is on again at the next launch.

**Sessions with no tab.** Sessions the holder keeps that no tab comes back for (you started with
`--fresh`, or the saved workspace couldn't be read) are never stopped behind your back: they keep
running unseen, a message says how many, and **Quit Deckhand and Stop All Sessions…** ends them.
If the running holder is from a build signed differently, Deckhand sends it nothing and asks:
**Stop It and Start a New One** (its sessions end) or **Keep It Running** (Deckhand runs without a
holder). In a build from source, the palette's **Restart session holder** upgrades the holder in
place to the one you built, and every session keeps running.

**Who can control your sessions.** Releases are signed with Deckhand's own certificate ("Deckhand
Self-Signed"), not yet an Apple Developer ID. The window, Deckhand Core and the holder only talk
to the same macOS user running code signed with that certificate. That stops other users, stale
sockets, stray copies and code signed by anyone else. It doesn't stop a program of yours that sets
out to type into your terminals: such a program can already edit Deckhand's and Claude's
settings. The Developer ID will close that gap.

## Services

A service is a program of yours that Deckhand keeps running on this Mac: a dev server, a
documentation site, a local model's server. Deckhand starts it when its core starts (or when you
say), restarts it when it crashes, keeps its output in a log, and stops it only when you ask or
when you **Quit Deckhand and Stop All Sessions…**. Services run in the session holder, so they need
**Keep sessions running** (Settings › Sessions & files): while it is off, Start says "Services need
Keep sessions running (Settings › Sessions & files)". At most 32 services.

**The Services page.** Click **Services** in the Bridge, under **Mods** (on a phone, under
**Bridge**; palette: **Services**; `set_left_tab` `services`). Each service is a card: its name,
its status in words and colour, its health, its ports, since when it runs, how many times it
restarted, its last exit and, in a line of its own, why it is where it is ("keeps exiting: code
1", "Port 8787 is in use by node, pid 4120"). Failed services come first, then away, unhealthy,
waiting, running and stopped ones; a card doesn't move while you work on the page. A card offers
**Start** (a stopped, failed or backing-off service), **Stop** (one that runs or is due to),
**Restart** (one that runs), **Open ↗** (a running service with an `open` page: it opens in a
browser tab of the session on screen, at your Mac), **Logs**, and **…** with **Edit…** and
**Delete…**. A service whose program listens on every address, not only on this Mac, says
**Reachable from your network (listens on all addresses)** in amber. While **Keep sessions
running** is off, a bar says so with **Turn on…** (Settings › Sessions & files), and Start and
Restart are off.

**New service…** (on the page, or in its empty state) opens a `service.toml` like the one under
**Making one**, with everything but `name` commented out; **Save** (`service_save`) approves exactly that text and, for
`start = "deckhand"`, starts it. If the text is wrong (a key Deckhand doesn't know, a program it
can't find, a port another service declares), the error shows under the text and nothing is saved.
**Edit…** opens a service's approved text the same way. In a paired browser, **New service…**,
**Edit…**, **Review…**, **Delete…** and **Logs** say **at your Mac**, and **Open ↗** opens there only.

**Logs** opens the service's log beside the cards (in their place on a narrow window or a phone):
the end of its log in a monospace face, the newest line at the bottom, read again every second
while it is open (`service_logs`). **Copy** puts the last 256 KiB on the clipboard. **Logs** again,
or ×, closes it. Logs are available on your Mac only: a paired browser or a phone shows a service's
status and controls but no log text (its drawer, if open, says "Logs are available on your Mac.").

**Making one.** A service is a `service.toml`, saved at your Mac (`service_save`; the save is your
approval). Deckhand keeps it in `<data dir>/services/<name>/service.toml` with its logs beside it:

```toml
name = "Docs site"               # required: one line, at most 80 bytes
description = "mkdocs on 8000"   # optional
argv = ["mkdocs", "serve", "-a", "127.0.0.1:8000"]  # the program and its arguments, or:
# cmd = "npm run dev"            # a command line, run by your login shell
cwd = "~/src/docs"               # optional: absolute, ~/…, or under your home folder (default ~)
ports = [8000]                   # the ports it listens on (1024-65535, at most 8)
health = "tcp:8000"              # optional: it is healthy while something answers on that port
open = "http://127.0.0.1:8000/"  # optional: what Open shows (a port in ports)
restart = "on-failure"           # on-failure (the default), always or never
start = "deckhand"               # deckhand (when Deckhand's core starts; the default) or manual
pass_env = ["OPENAI_API_KEY"]    # optional: names passed from your login environment
```

Give `argv` or `cmd`, not both. A program name in `argv` is looked up on the `PATH` Deckhand gives
jobs, and the path it found is part of what you approved: if `mkdocs` later resolves elsewhere,
save the service again. Its environment is `HOME`, `USER`, `LOGNAME`, `LANG`, `TMPDIR`, `SHELL`,
that `PATH` and the `pass_env` names. Keys from later versions (`env`, `pin`, `start_timeout_s` and others) say they
are not available in this version; `start = "login"` is not available yet. A second service may not
declare a port another one declares.

**If the file changes.** Deckhand runs the bytes you approved. If `service.toml` is edited outside
Deckhand, the service says **changed: review**: the approved version keeps running, Start and
Restart are refused, and **Review…** on its card opens the new text; saving it at your Mac approves
it (a running service is then stopped and started on it).

**Statuses.** **Stopped**; **Waiting** (a start is due but the session holder is not attached yet,
or Deckhand is still reading your login environment); **Starting** (until its health check answers,
or for 3 seconds without one; it gives up after 60 seconds); **Running**; **Unhealthy** (its health
check failed 3 times in a row, 30 seconds apart: it is restarted unless `restart = "never"`);
**Stopping**; **Backoff** (it exited and waits before the next start: 1 second, doubling up to 5
minutes); **Away** (its session holder isn't answering: it may still run there, so it is not started
again); **Failed** (5 failed starts within 10 minutes, a crash loop: a notification says so; or its
program exited at once leaving its port to another process, as a program that puts itself in the
background does: run it in the foreground instead). A declared port another program holds stops a
start: the service says which program and pid, and nothing is signalled.

**Start, Stop, Restart.** **Stop** (`service_stop`) sends SIGTERM to the service's whole process
group and SIGKILL 10 seconds later, and keeps it stopped: no restart rule or core start brings it
back until someone presses **Start** (`service_start`). A Stop wins over a restart under way.
**Restart** (`service_restart`) stops it and starts it again at once (not counted as a failure).
When a service's program exits, whatever it left in its process group is killed before the next
start. Deckhand knows its processes by the program itself (its process id and start time: its whole
process group with it) and by a lock file every process it started inherits (`run.lock` in its
folder), so a copy that put itself in the background but kept that file is stopped too. It
never signals anything else, and a service never starts while a process holding that lock runs.
A process that closed every file it inherited and outlives the program is not found: if it keeps
a declared port, the next start says so ("Port 8787 is in use by node, pid 4120"). **Delete…**
(`service_delete`, at your Mac; the page asks first) stops it and removes its spec, its logs and
its record. When something that holds the run lock can't be stopped by Deckhand (a `sudo` child,
another user's process), the card says so ("its run lock can't be freed: held by sleep (pid
4120)"), and Delete refuses and keeps everything until that process ends.

**Logs.** Everything the program prints goes to `logs/current.log` in the service's folder, with
Deckhand's own lines: "— started pid N, spec 3f2a…" and "— exited code 1 after 4 m". The log turns
over at 10 MiB, keeping two older ones (`current.log.1`, `.2`). **Logs** shows the end of it and
follows it (`service_logs`). Only you and local interactive Atlas at the Mac read it there: a browser, a phone, a script,
a job run or another machine is told "Logs are available on your Mac" (a log can hold anything the
program prints, secrets too). The program's output is not a terminal: as under launchd, it is a
file.

**Who can do what.** You, a paired browser, scripts and Atlas see services (`service_list`) and
Start, Stop and Restart them. You and local interactive Atlas at the Mac can read logs
(`service_logs`); saving and deleting a service are yours at the Mac. Another machine's Deckhand and job runs can do none of it; agents in tabs and mods can't
yet.

## Projects, sessions and chats

A **project** is a folder. A **session** is a workspace with an agent's conversation and
its tabs. You can have several sessions in the same project, each with a different agent.
Use the Bridge for what's **open now**, **Projects** for a folder's history, or **Chats** for
conversations outside projects.

### Find a project or a conversation

- **Add a folder.** Choose **New… → Add project…** or **+ Add project…** at the end of
  **Projects**. Choose **Browse…** for the Mac's own folder chooser, which adds the folder you pick,
  or paste an absolute path and choose **Add project**. On the Mac,
  recent folders and repositories found under the main folder, its projects directory and common code folders
  are also offered. Adding a project never starts an agent.
- **Start fresh.** Search **Projects** by name, folder, branch or machine. Narrow with **Pinned**
  or **Remote**. Use ↑/↓ and Enter to select a project. Choose **New session** to review
  [launch choices](#everyday-tasks). If there is only one setup, **New session** starts it
  immediately. In that case, choose **Options…** to review it first.
- **Continue work.** Choose **Open** on a running session or **Resume** under **Recent sessions**.
  Use **History** in Projects or ⌘K to look beyond the current project. History includes
  earlier conversations from the local transcript index. **Previous** and **Next** page through
  large lists; search covers all pages.

Deckhand lists pi's session files without copying them. It looks under `~/.pi/agent/sessions`
or `$PI_CODING_AGENT_DIR/sessions` (a leading `~` means your home folder). It doesn't follow
`PI_CODING_AGENT_SESSION_DIR` or pi's `sessionDir` setting. See also [Claude Code](#claude-code-tabs)
and [Codex](#codex-tabs) for how those conversations resume.

### Chat outside a project

Choose **New… → New chat** or **New chat** at the bottom of **Chats**. The selected project,
templates and one-off flags don't affect new chats. A long machine name in the heading of New chat
or New session is shortened to fit the dialog.

- **Find a chat.** Open **Chats** in the Bridge or from Projects. Filter by harness or search
  by title or message text. Titles match immediately. After a pause, `search_chats` checks
  the memory index for up to 50 conversations (only allowed default accounts in a browser).
- **Organize chats.** Use **…** for **Rename** on running pi chats and saved harness records,
  **Hide** or **Show**, and **Close chat** on an open conversation. None deletes transcripts.
  **Show hidden** here doesn't affect Projects or the sidebar.
- **Find the files.** Chats run in the main folder's `chats/`, `~/Chats` without a main
  folder, or the folder you choose. Running `pi --resume` there finds your pi chats.
  Codex Desktop Chat-mode conversations under `~/Documents/Codex` resume in their own folders.
- **Set the tone.** The starter `AGENTS.md` asks pi and Codex to explain, research and cite
  sources rather than write code. They also read global instructions. Use **Edit chat instructions**
  in the palette or [Chats settings](#chats-settings) to change it.

### Filter open sessions

- Press **⌥⇧⌘F** or use **Find sessions** in the Bridge. Text search can also bring up matching
  projects, saved sessions and saved chats. Use ↑/↓ to move, Enter to open or Space to peek
  at an open session. Esc clears the text. **Clear filters** resets the whole search.
- The filter control beside the search field names what is shown (**Filter: All**). Click it for
  the five views: **All** restores the open-session list and resets the filters. **Needs you**
  groups sessions by [attention](#what-needs-you-everywhere). **Working** and **Waiting** together
  match either state. **Pinned** narrows those results. With two filters on, the control says
  so (**Working +1**). On a phone, open **Sessions**.
- Beside **Sessions**, use **Sort** for **Recent**, **Name**, **Created** or **Needs you first**.
  Choose **Compact rows** to fit more sessions. **Group by project** is on by itself once
  other machines are listed. The eye toggles **Show hidden**; **…** acts on the current session.
- Right-click a card or use its **…** menu for [session actions](#everyday-tasks).
  To rename a project, right-click its heading and choose **Rename…**, then **Save**.
  Leave the name empty to use the folder name. On the Mac, **⌘K → Rename project** selects
  the name so you can replace it.

### Work on another machine

**Machines**, below the session list, opens a window with the other computers you work on, and the
number beside it says how many there are. **Add machine** (or **Add a machine…** in the palette)
asks for the address you use with ssh, `user@host` or a name from `~/.ssh/config`, and a name if you
want another one than the address's (for another port, add a `Host` entry with its `Port` to
`~/.ssh/config` and type that name). Deckhand calls a machine by its host's name (`nuc` for
`me@nuc.local`). If it can't be added, the form keeps what you typed and says why.

**In that window** each machine has its state, address, Deckhand version, system and how many
sessions are open there, and what is wrong with it in plain words and in ssh's own. Its button is
there when there is something to do: **Log in…** (ssh wants a password, a host key or a code: a
shell tab here runs `ssh` to it so you can answer, in a new chat if no session is open, and the
link connects once you are in), **Connect**, **Take back**, **Try again**, **Install…**, **Retry**
(a failed install), **Update** or **Keep running…** (see
[Installing and updating other machines](#installing-and-updating-other-machines)), and **Cancel**
while an install runs. The icons beside it connect again, open a web page of the machine, rename it
and remove it.

Machines are on by default. Turned off, your list is kept, no machine is connected to, and the
sidebar has only this Mac: the window says **Machines are off**, with **Turn on machines**. On a
phone, tap **Machines** below the session tabs. In a paired browser, controls marked *at your
Mac · host* are visible but disabled: add, rename, remove, log in, install or update, keep running,
open a forwarded web page and continue a pi conversation at the named Mac. You can connect, select
a project, start a fresh session and add a folder from the browser.

**In the sidebar** the open sessions are a tree: this Mac first, then each other machine, and in
each its **Sessions**, **Chats** and **Dry Docks**. Only what has something open is there. Without
another machine there is no line for this Mac: the three sections are the top of the list. A
machine's line has its state (*Online*, *Offline*, *Connecting…*, *Needs you to log in*), how many
sessions are open, and its button as an icon: point at it for its name. What is wrong is on the line
below. Its **…** has the same button, **Add folder on nuc…**, **Open web page…**, **Rename…**,
**Remove…** and **All machines…**. Click a line or a heading to fold it: what waits for you stays in
sight, unless its machine is offline. Folds last until Deckhand quits. The filter of **Sessions** is
the same on every machine; **Chats** and **Dry Docks** have one on each. When a filter is on and its
heading is not in sight, a line below the list names it, with **Clear**.

A machine that refuses this Mac says to turn on **Allow other machines to connect** on it, and one
that is not a Mac or Linux says so; fix it there, then click **Try again**. Deckhand retries an
offline machine on its own, less and less often, but never one that needs you (to log in, or to
allow this Mac) until you click.

**Its sessions and projects.** The desktop Bridge shows open sessions under the machine
header. It doesn't repeat the project library. Open **Projects** and choose **Remote** to
browse the machine's projects and saved sessions. Its projects are the folders where pi or Claude Code have
sessions there, and the folders you add with **Add folder on nuc…** (its **…** menu, and the **+** under
a machine with no projects yet): type the folder's path on that machine in the field
(`~/code/app` or `/srv/app`; there is no file browser of another machine). That machine's
Deckhand checks it is a folder there and keeps the project as if you had added it at its own
window; it is offered only while both Deckhands are new enough. The palette names the machine of
items on another one (*… · on nuc*). Click an open session to show it, or a project's session to
open it there. Choose **New session** in Projects (on the phone's Machines sheet, **+** on the
project row) to start one there, with that machine's own coding agents and accounts (Codex only
once that machine's Deckhand starts Codex tabs; an older one says to update it).
On a machine with no coding agent yet, you can still open a session:
its pi tab says pi is missing and how to install it, and a shell tab beside it (⌘T) is a terminal
there to install pi, Claude Code or Codex from. Such a session (pi never started, so pi has no
file for it) is kept across core restarts and updates while a shell, Claude or Codex tab in it
runs; its pi tab tries pi again when you show it.

**New session on another machine.** The menu of one of this Mac's projects, sessions or open
sessions (right click, or its **…**) has **New session on nuc in api** for each online machine
with a project of the same folder name (`api`: the last part of its folder, exactly, case
included). When one machine has several, each shows its folder (*New session on nuc in api
(~/work/api)*; `~` only for the home of the user you log in there as, when you added it as
`user@host`). At most three rows per machine and eight in all; the rest is counted (*and 4 more
on nuc*). It selects that project and starts a fresh session there, as its row's **+** does.
If the machine went offline or restarted, or the project moved, after the menu was drawn,
nothing starts and a toast says so. Nothing of this Mac's goes with it: not the conversation, not
your uncommitted changes, not a path, account or git state. Push or sync your work first.

**Continue this conversation on another machine.** A pi session of one of this Mac's projects
(its row's or open row's menu) also has **Continue this conversation on nuc in api** for each
such project on a machine whose Deckhand can take one. Only those machines count toward
Continue’s own limit of three per machine and eight in all. It copies pi's transcript file to
that machine, whose Deckhand forks it into a **new session** in that project's folder with
`pi --fork` (pi 1.4.0 or later there): the conversation goes on there with a new id. The session
here stays as it is. The whole transcript goes, with everything in it: what you and the agent
wrote, and the file contents, command output and anything else its tools read or printed. Only
pi sessions (not Claude Code or Codex), only from this Mac to another machine, only from your
click in this window (not Atlas, a script or another machine viewing this one), one at a time,
at most 256 MB. Paths in the history still name this Mac's folders, and your working tree does
not go with it: push or sync it yourself. Sending the same conversation again opens the same
session there; after more turns here it makes another one. In the window it is also **Continue
elsewhere…** in a pi tab's tools, shown while some online machine can take it: pick **Continue on
<machine and project>** (`pi_handoff`). It is only in this Mac's window, never a browser's.

**Working in its sessions.** While one of its sessions is on screen, the top bar shows a quiet
**on <machine>** before its tabs, and the window's title and the tabs' tooltips start with the
machine's name: what you type, paste and resize goes to that machine, and its output comes back
here. **⌘T** (or **+** › New shell tab), **⌘W**, **⌘1**–**⌘9** and clicking its tabs act on that
machine; a confirmation it asks for shows here as *On <machine>: …*. Its other kinds of tab
(editors, pages, apps) show only on that machine for now. If the link drops, its terminals
reconnect with their screen when it comes back; while it is offline its rows are greyed and show
what it had when last seen. Nothing of another machine is saved on this Mac.

**Its web pages.** **Open web page…** in an online machine's **…** (or **Open a machine's web
page…** in the palette) asks for a port on that machine, like `3000` or `3000/admin`, and opens
the page its own `localhost` serves (a dev server) in an ordinary browser tab here: in the
session on screen, or the last one of this Mac's you looked at when another machine's is on
screen (with none open, in a new chat). Deckhand starts an ssh of its own for it (a new
connection with your ssh config, not the machine's link) that forwards a free port of this Mac
(`127.0.0.1` only) to that port on the machine's own `127.0.0.1`, never to another host; the tab
opens once the forward answers. That ssh cannot ask for a password or passphrase, so **opening
pages needs key-based login to that machine** (a key ssh can use without asking: in your agent,
or without a passphrase). The forward ends when you close the tab, when the link drops or when
you remove the machine; if it drops by itself, its tab closes. The tab is like any other local
tab: you and this Mac's agents can use it, and while it is open any program of yours on this Mac
can reach that port too, as with your own `ssh -L`.

**What crosses over.** This Mac's [Atlas](#what-atlas-can-do) sees the machine's sessions and jobs
and can work in its sessions; this Mac's other agents can't act on it. That machine's agents use
its own browser, never this Mac's: while you view it from here (or if it has no window, like a
Linux machine) their browser tools answer that no browser is available there. Its programs can't
use this Mac's clipboard (OSC 52 is ignored), open windows or links (a link you ⌘-click in its
terminal opens in this Mac's default browser: your click, not that machine's) or notify here,
but its jobs that need you and its bell's new entries ring the bell here
([Notifications](#notifications)).

A session's **title** is pi's own: the name you gave it with `/name` in pi, else your first
message, else "Untitled session · <date>" (see [Troubleshooting](#troubleshooting)).

### A tidy project list

Deckhand finds a project for every folder pi ever ran in, which gets cluttered. Three rules keep
the Projects list short. They only change what the list shows: no session file is touched, and
your own hidden list is never changed.

- **Temp folders are hidden.** A project in a temporary folder (`$TMPDIR`, `/tmp`,
  `/var/folders`, and their `/private/…` paths) does not get a row, unless you pinned it or one
  of its sessions is open. **Show hidden** lists it tagged **temp**, the filter finds it when you
  type part of its name or path, and so does the palette.
- **Folders nest; sessions never move.** Every session stays in the row of the exact folder you
  started it in: `github/` lists only the sessions you ran in `github/`, never those of
  `github/project1`. Only the rows are arranged:
  - a **git repository** (a folder with `.git`; worktrees count) is always a top-level row,
    wherever it lives; so is a folder you added by hand (+, a dropped folder, `deckhand DIR`,
    remembered across restarts) or pinned;
  - **a group row**: when two or more other folders (not hidden ones) sit side by side in a
    folder that is not a project itself (say the dated folders in
    `~/code/projects/_scratch/`), they show inside one row for that folder: its name and
    how many folders it holds, no sessions of its own. When two group folders share a name,
    their rows add the folders above it until they differ (`repoA/docs`, `repoB/docs`); hover a
    group row for its full path. A folder deeper inside it (`_scratch/run-1/gpt` when pi never ran in `run-1`) shows
    in the group row too. A group row sits under the project it is in (`_scratch` under
    `~/code/projects` when pi ran there), or inside another group row when its folder is
    in that group's (`_scratch/run-1` inside `_scratch` when pi never ran in `run-1`); with
    neither above it, it is a top-level row;
  - **a nested row**: any other folder inside a project shows under the nearest one
    (for example `…/run-1/try-C` under `run-1`). The parent row says how many
    folders it holds ("3 folders", counting the folders in a group row inside it, not the group
    itself); click that to open or collapse them. Folders match by whole names:
    `/a/foobar` is not inside `/a/foo`.

  Nested and grouped rows are ordinary projects: select one to see its sessions, and hover it
  for New session, Pin, Hide and the rest. Group rows and parents start collapsed; Deckhand
  remembers which ones you opened. Your home folder and `/` never hold rows (they stay
  ordinary rows), and neither does a hidden project: what it would hold goes under the next
  shown row above it, or to the top. The filter searches every row and opens
  the rows above a match; the selected project and work waiting for you are never tucked away
  inside a collapsed row. A row kept open that way does not react to clicks (no hand pointer;
  its tooltip says why) and your saved choice for it stays as it was.
- **Missing folders are skipped.** A session transcript doesn’t add a deleted worktree or an
  unplugged drive to Projects. Missing folders don’t count toward Projects or tool assignments,
  even with **Show hidden** on. Open sessions stay accessible. Deckhand keeps your history and
  saved project details. **Forget missing** in Projects removes missing local entries unless
  they’re pinned, open or have work waiting. It doesn’t delete session files.
  When a folder returns, **Rescan sessions** in the palette brings it back.

Under **Show hidden** a hidden project carries its reason: **temp** or **hidden** (hidden by you). To see every folder as its own top-level row again, turn off **Tidy
project list** in Settings › Sessions & files (or the palette); it is on by default and remembered.

### Status marks

In the Bridge, an amber **!** above the agent icon means a session is waiting for you or
has an open question or action item. It can appear while the agent is still working.
The red **!** at the other end of a row means an error.

A mark on a tab says what the program in it is doing, and a mark after a session's row says the
same for the most urgent of its tabs (a project's row: of its open sessions). Each status has its
own shape as well as its colour, so you can tell them apart without the colour:

| Mark | Meaning |
|---|---|
| a quiet small dot | open, nothing going on (or not reporting yet); a row that is not open has no mark |
| a turning arc (blue-green) | working; the same arc appears in Crew and the session list. It holds still with **Reduce motion**. |
| a pie (blue-green) | working, and it said how far along it is: filled that far |
| a shield (amber) | it wants a yes or no: permission to run a tool or make an edit |
| **?** (amber) | it asked you something (faint amber: its last answer ended with a question, or an idle pi tab has open action items in the right sidebar) |
| a lock (amber) | it wants you to log in |
| a solid disc (amber) | it waits for you, for something it did not name (a pi dialog) |
| a check (blue, the accent: terracotta in Warm) | it finished while you were not looking (or you marked it unread); looking at the tab clears it |
| **!** (red) | its last run ended with an error |
| a faint dot | its process exited |

An open session's row says how long its status has been what it is, on the right ("4m", "1h");
a row waiting for you adds what it asks when there is room ("3m · Apply these edits?"), else
"Waiting for you". Every status keeps the same room, so nothing moves when one changes.

When a session turns to waiting for you, finished or an error, its open row and its tab wash
briefly in that colour and the mark pops once (about half a second). Working and idle never do,
nor a repeat of the same status, nor the rows that arrive with Deckhand starting or a machine
connecting. **Reduce motion** leaves it out.

Green is not a session's colour: it means a machine is online, or a job's last run went well.

pi tabs report through Deckhand's pi integration ([pi in Deckhand](#pi-in-deckhand)). Any other program in a terminal tab can report too, with
the OSC 7501 program status protocol: Claude Code (2.1.295 or newer) does by itself. When both
could speak for a pi tab, its bridge wins. Hover a mark's tab or row to see what it is in words,
what it said, where it came from (pi bridge or OSC 7501) and for how long. Hovering a pi tab also
shows its model and thinking level ("pi · model anthropic/claude-sonnet-4-5 · thinking high"), as
a Claude tab shows its model; after a switch in pi it follows (an older Deckhand pi integration
reports none).

Hidden rows and folded sections still show waiting work. Search and quick filters show only matches; **Next** still reaches waiting sessions.

### What needs you, everywhere

**The Bridge**, at the top of the navigator, shows a line only while something needs you in your
open sessions, on this Mac and on every machine that is online: **2 need you**, each session
counted once at its most urgent. Its glyph is the most urgent kind present. Hover for the
breakdown: **waiting** (a permission, a question, a login), **approvals**, **questions**,
**errors** and **unread** (a count of nothing is left out). Click the line to open **Fleet**. **Next** goes to the next session that needs you, as ⌥⌘A does ([To go to
what needs you](#tabs)). **Fleet** opens every agent and subagent running, across sessions and
machines. The same numbers are on the Dock icon (the sessions that need you) and next to each
machine's name in the navigator (that machine's alone, also while it is folded; an offline machine
shows none). On a phone, **Bridge** opens the actions above the vertical list.

**With no session open**, the Welcome screen offers **New session**, **Open folder** and
**New chat** or, if you have no projects, only **Add project…**. Below the buttons, **Recent work** lists saved sessions and the last
selected project when available. Opening a session restores your Inspector layout. Use **New…**
for other ways to start.

In the tab strip, a bell means unread output, not necessarily a finished turn. A question mark
means an open question; an hourglass marks a wait. The active tab has an underline, while the
selected section in Settings has a tinted background and a leading edge.

**The Attention view** sorts open sessions across machines. Select **Needs you** in the Bridge
or press **⌥⌘.** (**Attention view** in View; **Toggle Attention view** in the palette).
Choose **All** for the usual list. Deckhand remembers the view.

| Group | What it means |
|---|---|
| **Needs you** | Waiting for permission, an answer or login, stopped with an error, or a question while not working |
| **Finished** | Finished while you were away |
| **Working** | Still busy; a question alone doesn't mean work stopped |
| **Idle** | Other open sessions |

Within a group, the most recently viewed session comes first. Choose a row to visit it.
[Filters](#filter-open-sessions) still apply. If you're missing a session, clear them or
use **⌥⌘A** to jump to work that needs you.

**The Deck view** shows the whole fleet at a glance: the centre becomes a grid of cards, one for
each open session on this Mac and on every machine that is online, grouped by **Needs you**,
**Working** and **Other sessions**. Select a title to open a session or **…** for its menu. Open it with ⇧⌘\ (as
Safari shows all its tabs), **Deck** on The Bridge, **Deck
view** in the View menu or **Toggle Deck view** in the palette. While it shows, no session is on
screen, as when none is open: every session keeps running, and none has a tab bar, tabs or
panes until you go back.

```
8 sessions · 2 need you · 1 finished · 3 working
NEEDS YOU  2 ────────────────────────────────────────────────────
┌──────────────────────────────┐ ┌──────────────────────────────┐
│ ⚿  web · Login page       3m │ │ ?  api · Schema           9m │
│ Apply these edits to the     │ │ Which index should orders    │
│ login form and its tests?    │ │ use: (created_at) alone, or… │
│ ✳ Claude Code [mac] ● 3 tabs │ │ π pi [nuc]                   │
└──────────────────────────────┘ └──────────────────────────────┘
WORKING  3 ──────────────────────────────────────────────────────
┌──────────────────────────────┐
│ ◌  api · Relay           12m │
│ Running the tests            │
│ π pi [nuc]                   │
└──────────────────────────────┘
```

- Each card has the mark of the tab that needs you (or works), the session's project and title,
  and how long it has been so (in the waiting or error colour while it needs you); what the agent
  says, else its state in plain words ("Working for 12m", "Finished"): two lines on a card that
  needs you, one on a working or finished one, none on an idle one; then its agent (pi, Claude
  Code or Codex), the machine it runs on as a small tag (when you have more than one) and, when it
  has more than one tab, a dot for what the others are doing and how many tabs it has. A card
  that needs you is tinted (red for an error); an idle one is quieter. A card's height depends
  only on its group, so nothing moves while a status holds. The session you were in is outlined;
  the card the arrow keys are on has an accent ring around it. A card flashes when its session
  starts to need you, as its row does.
- Choose **Open** on a card, or move to it with the arrow keys and press Enter (↩), to go to
  that session. Esc or ⇧⌘\ again goes back to the session. Opening a session any other way
  (its row, ⌥⌘A, a notification) closes the deck too.
- Right-click a card for the same menu as its row on The Bridge. Choose **[Peek](#peek)** to
  see its tab over the cards (**Done** or Esc closes the peek), or **Focus** to go there.
  **Pin** / **Unpin**, **Move up** / **Move down**, **Hide** / **Show**, **Mark as unread** /
  **Mark as read**, **Restart session** and **Close session** act on that session.
- When available, **Rename…** opens **Rename session** (press Enter to save). **Session info**
  shows the details with **Copy session info** and **Send to Atlas**. The latter puts them in
  Atlas's input without sending them. If you renamed Atlas, the menu uses your agent's name.
  **Reveal in Finder** and **Copy path** refer to the session file.
- **Continue this conversation on …**, when available, picks up that session on another machine.
  For a new tab, focus the session first and use **+**. Start new sessions from **New…** or **Projects**.
- Since no session is on screen, nothing you type, paste, click or scroll reaches one, and none is
  marked seen: a session that finishes meanwhile stays unread. Shortcuts that act on a tab (⌘W,
  ⌘T, split…) do nothing, as with no session open; the ones that go somewhere (⌥⌘A, the session
  shortcuts, ⌥⌘`) go there, and the deck goes. The window's title is "Deckhand" and the Open
  section has no current row while it shows. If ⌘Q closes only the window while the deck
  shows (the default), the window comes back to the deck; if Deckhand Core stops too (**Quit
  Deckhand and Stop All Sessions…**, a restart of the Mac),
  Deckhand opens next time on the session you were in.
- Every card is 288 px wide, as many columns as fit, never stretched (one column: up to 360 px);
  the grid scrolls when it is taller than the window. Use **New…** at the top to start work. With nothing open
  at all, Deckhand shows the Welcome screen.

### Peek

**Peek** shows one tab of another session in a panel over the centre, live, so you can see where
it is without leaving what you are doing: the session on screen, its panes and its zoom stay as
they are, dimmed behind the panel. It shows the tab that needs you (the one its Attention row
shows; for an idle session, its focused tab). The panel's header has its mark, its project and
title, the machine it runs on when you have more than one, how long it has been so, and **Open**
and **Close**; under it, "Looking only · ⌘↩ to open" ("Open to answer" when the session
is waiting for you, or an **Answer…** button when a local tab has an open action item—clicking **Answer…** closes Peek and opens the action-item answer overlay directly without leaving your current session).

- **To peek**, press Space on the row you picked with ↑ and ↓ in the Attention view (filter field
  focused, ⌥⇧⌘F); or hover a row of the Attention view, of the centre's list (with no session open)
  or of the notifications and click its eye; or choose **Peek** in an open session's **…** menu
  (this Mac's open sessions and an online machine's).
- **Peek is for looking**: nothing you type, paste or click reaches the peeked tab. **Open (⌘↩) to
  answer**. Its keys work like the notifications popover's:

  | Keys | What they do |
  |---|---|
  | ⌘↩ | **Open**: the peeked tab becomes the tab on screen, and the peek closes |
  | Esc | **Close** the peek |
  | ⌘W | close the peek (never the tab under it) |
  | ⌥⌘A | peek at the next one that needs you; ⌥⇧⌘A the one before |

  Any other ⌘ shortcut closes the peek and then does what it does; other keys do nothing. A click
  outside the panel closes it. When it closes, the keyboard is where it was (a terminal, an
  editor, a field).
- **What can be peeked**: a pi, Claude Code or shell tab of an open session other than the one on
  screen, on this Mac or on another machine that is online. Browser, app and editor tabs are not
  peeked: their rows have no eye, and a click opens them as before. The peek closes by itself
  when its tab or session closes, or its machine goes offline.
- Looking counts: a session that finished while you were away is seen once you peek at it (and
  its notifications are read, another machine's too, and any that come while you look); one
  waiting for you stays waiting until you answer it.
- The peeked terminal keeps the size it has in its session, drawn at full sharpness; the panel
  grows to show it whole when it can, and a terminal larger than the room left shows its bottom
  left (where an agent's prompt is). A tab this window has never shown takes the panel's size the
  first time; another machine's keeps its own.

### Everyday tasks

- **New…** on the Bridge or command palette opens the same menu as ⌘N.
  On desktop use ⌘1 through ⌘5 there for **New session…**, **New chat**, **New Dry Dock**,
  **Add project…** and **Open in IDE…**, respectively.
  For a standalone chat, press **⌘N then ⌘2** or use File › New chat.
  If the browser reserves a shortcut, use the Bridge button instead.
- **To [add a project](#find-a-project-or-a-conversation)** from the IDE, use **Add as project**.
  In a browser, the path is on the host, not an upload. **Open in IDE…** skips registration.
  From a source build, `build/deckhand DIR` adds DIR and starts a session there.
- **To start a session**, choose **New… › New session…** or press ⇧⌘N. The dialog highlights
  the selected or current project. Press Enter to start with the defaults, even with only one harness.
  Search by project, path, branch or machine. **+ Add project…** is the last row of the list in
  **New session** and **Projects**, even when you have no projects or no matches. Use **Clear filters**
  to see everything again. Check the highlighted folder and machine, then pick
  a harness, account and optional **Extra flags**. Press Enter or the named start button, such as
  **Start pi in Harbor**. With just one installed harness and no account choice, **New session**
  in Projects starts directly; **Options…** opens the form instead. `build/deckhand --claude DIR` starts a Claude session in DIR.
- **Which agent starts.** Deckhand looks for pi, Claude Code and Codex the same way, as a new tab
  would find them: on your PATH, in the folder its own installer uses, in nvm's and fnm's folders
  (nvm loaded lazily too), then by asking your login shell (so one that another setup in
  `~/.zprofile` puts on PATH is found too); a tab starts the copy Deckhand found. It never runs
  them to find out. The launcher offers installed harnesses only: **pi**, **Claude Code**,
  **Codex**, **Antigravity** and **Copilot**. Choose an account from the **Account** menu (it
  shows whenever the harness has an account). For a project on this Mac, the model and thinking
  level that will apply show beneath it, with where they come from: the project's own setting or
  the global default ("From global settings"). Remote projects don't show them.
  The dialog remembers the last choice. Flags typed for one session are not saved as defaults.
  To change the project on your Mac, use the separate **Project setup** card: choose a template
  and click **Apply setup to project**.
  This pins the setup for future sessions even if you cancel the launch. Start never applies a
  template on its own. Escape closes the dialog.
- **To act on a row**, right-click it (or ⌃−click), or click the **⋯** at its right end. On the
  Mac and in a desktop browser the **⋯** (and a session's **ⓘ**) appear while you point at the row,
  while it is selected or has the keyboard focus (Tab reaches them), and while their menu is open;
  on a phone they are always shown. For the current session, use **…** in
  **Sessions**. In **Group by project**, the **…** on a project heading opens the same menu as
  its row in Projects or Start work. Choose New session, a new tab with a specific account,
  **with flags…** to enter extra arguments, or **New job for this project…**. Projects also offer
  Pin, Rename…, the session order, Reveal in Finder, Copy path and Hide. Chats has no project menu. Sessions offer Pin, Reveal in Finder, Copy path (of the session file), Session
  info, [Peek](#peek) (open sessions that can be peeked), Mark as unread
  (open sessions; Mark as read when it is), **Message…** (its agent, [without opening the tab](#claude-code-tabs)), Hide, Restart session and Close session. Another
  machine's open session, while that machine is online, offers Peek, **Message…**, Mark as unread (or read) and
  Restart session; its other rows have no menu yet.
- **To come back to a session later**, use its **…** → **Mark as unread**, or press ⇧⌘U in it
  (Window menu or the palette: the tab you are in, if it is a terminal, else the session's): it
  keeps the finished check mark (the accent) until you look at it again. On another machine's
  session the mark is made on that machine, so it stays there too; if that machine is offline, or
  its Deckhand is too old to do it, the row stays as it was and a message says why. ⌥⇧⌘U
  (**Mark all sessions as read**) clears finished and not seen on every open session on this Mac
  and on every online machine, and says how many ("Marked 2 as read", or "Nothing unread"),
  naming a machine it skipped because it is offline, or that could not do it; a tab waiting for
  you, with an error or a question stays exactly as it is until you look at it.
- **To start a job for a project**, click **New job…** under the selected project, or use its menu's **New job for this project…**: the [job
  sheet](#the-job-sheet) opens with that project chosen.
- **To give Atlas a session's details**, hover the session and click **ⓘ**: a menu shows the
  session's info (its id, session file, project, folder, title, when it was created and last
  changed, and its model when the session file's header names one) with **Copy session info** and
  **Send to Atlas**. You can also right-click the open session and choose **Session info**. The info is a short
  block of `key: value` lines that Atlas can use to look the session up; Deckhand reads only the
  session file's first line (its header) and the file's dates, never the conversation. **Send to
  Atlas** switches to Atlas's Chat tab and puts the block into Atlas's input without sending it: type
  your question after it and press Enter. While Atlas's pi is starting the block waits for it.
  When it cannot go in (Atlas waits for you, its model selector is opening, or its input does
  not take pasted text), the block is copied to the clipboard instead and the bell says why.
- **To pin** a project or session to the top of its section, click the pin on its row or use
  **…** → Pin. Pinned rows get Move up / Move down in the same menu.
- **To rename a project**, use **…** → Rename…. A pi session
  is named in pi: type `/name My title` in the session, or, while it is open here and pi is idle,
  **…** → Rename… on its row (type the name, Enter): Deckhand asks that pi to name it, as `/name`
  does, so pi's own session list shows the name too. A Claude row: **…** → Rename….
- **To hide** a project or session, use **…** → Hide. Nothing is deleted.
- **To see hidden rows**, use the eye beside **Sessions** or the palette's **Show hidden projects and sessions**.
  Choose **Show** or **Show again** on a hidden row to restore it. See [Filter open sessions](#filter-open-sessions)
  for sorting and search. In **Chats**, the sort button orders open and previous conversations separately.
- **New sessions** started outside Deckhand (pi, Claude Code or Codex in a terminal, Codex
  Desktop) show when you come back to the window, or a paired browser connects: Deckhand looks
  again then, at most once every 3 minutes. To look now, run **Rescan sessions** from the palette.

### Chats settings

In Settings › Sessions & files, and the palette.

Chats start as full agents (pi, Claude Code or Codex), as in a project. What a chat's agent may
do is up to the chats folder's own instructions, which you write: its `AGENTS.md` (pi and Codex;
**Edit chat instructions**) and a `CLAUDE.md` there for Claude Code.

- **Chats folder…** picks another folder for new chats; chats already in the old folder stay
  there, and that folder becomes an ordinary project. **Chats folder: back to the default**
  undoes it (the main folder's `chats/`, or `~/Chats` without a main folder). See [Your folders](#your-folders).

### Action items

A pi agent can leave non-blocking questions, choices, or clarifications for you using its
`action_item` tool without pausing its current turn. Open items appear at the top of the session's
right sidebar (regular sessions, Chats, and Atlas Control Center) in the native macOS window under
**Action items**. On a paired browser, including a phone, you can also choose an option,
write a reply and edit a queued answer before the agent receives it. Deck cards show previews.
On a phone, open **Tabs → Action items**. If the question changes, review it again before submitting.

- **Answering:** press **⌘K**, choose **Answer open action item** and press Return to open the
  first open question, or click **Answer…** in the Inspector. The palette action is unavailable
  if no question is open. To revise a queued response, click **Edit answer…** in the Inspector.
  The dialog identifies the project and session. The question, Markdown context (rendered as
  data), choices with descriptions, and **If you don’t answer** plan scroll together. When
  available, **Your answer** or **Additional note (optional)** stays below them (4,096 bytes
  maximum). Clicking outside closes the dialog without sending.
- **Drafts and edited questions:** **Esc**, **×**, or **Cancel** keeps your choices and typed
  text in memory for this question. Reopen it to continue. A previously queued answer stays
  queued. If the agent changes a question, review the current choices before answering again.
- **Keyboard controls** (1–9, ⌘↩, Esc): press **1**–**9** to pick or toggle the first nine choices while the
  answer box is not focused (options 10–12 have no digit shortcut), **↑** / **↓** to move through
  choices (or **J, K** outside the answer box) and **Space** or **Return** to pick/toggle the highlighted choice, **Tab** / **⇧Tab** to
  move between choices, the answer box, Cancel, and Submit, **⌘↩** to submit, and **Esc** to close.
  You can press **⌘↩** immediately after a number; it submits the new choice without waiting for the highlight.
- **Long content:** everything wraps inside the card, long unbroken paths and URLs too (in the
  context, the choices, your answer and the footer's message). Long replies scroll separately
  while **Cancel** and **Submit** stay in view. Tabbing into the answer box, typing, **Return**, pasting,
  an input method's text, the arrow keys, **Home**/**End**, ⌘←/⌘→, **Delete** and **Backspace**
  scroll it back into view, keeping the line with the caret on screen.
- **Delivery and editing:** answers submitted while the agent is working queue as **queued** and
  arrive together as one follow-up message when the turn finishes normally (or start a turn
  immediately if the agent is idle). If you stop the agent with **Esc** or navigate with `/tree`,
  queued answers are held (including across `/reload` or restart) instead of restarting the agent:
  they go with the agent's next run (normally your next prompt, or any run another extension
  starts), and answering or editing an item while the agent is idle sends all held answers
  together right away. Click **Edit answer** before delivery to change the queued text or selections,
  then **Update answer**. If the paired browser hides sensitive text in a queued answer,
  edit it on the host Mac so the hidden text is preserved.
- **Attention:** while the agent works, its status stays working; once it becomes idle with open
  action items still unanswered, the session shows a **?** mark.
- **Turning it off:** toggle **Action items** (`action-items`) in Settings › Harnesses › pi.

### Usage

Choose **Usage** below the Bridge session list to open the dashboard. The button
becomes an icon in short windows. You can also choose
**Usage** from **Bridge actions** or the command palette (⌘K).

The dashboard shows plan limits and recent token counts and costs on this Mac:
one card per Codex account (Settings › Harnesses › Codex), once Codex is
installed; one per Claude Code account (Settings › Harnesses › Claude Code: each config folder
its own card, even two folders signed in to one account), once Claude Code is installed; and one per
provider used in pi sessions over the last 30 days — **Antigravity** (per account) and every other
pi provider (Anthropic, OpenAI, Google, OpenRouter, OpenCode, and custom providers), aggregated
incrementally from `~/.pi/agent/sessions/` with zero network calls and zero credential reads.

**Today**, **Last 7 days** and **Last 30 days** compare token
counts and USD costs. **Current plan limits** use the account’s own reset times, independent
of this selection. Missing totals read **Not reported**. **Parent vs Subagents** appears when the local scan has subagent
activity. It breaks down runs, tokens, costs and average duration by role. With more than 16 roles,
those past the first 15 count together as `other`. Subagent tokens are already included in the
account totals.

- **Account cards** show the plan, source and age of the numbers when available, along with any
  credits or extra spend. Each limit window shows the percent used and its reset time in UTC,
  including separate windows for models such as Claude Code's Opus and Sonnet. A bar turns amber
  from 80% and red from 95%. **Unknown** means the account didn't report a percentage.
- **Instead of bars**: **Not read yet**, **No plan limits** (for example, an API key has no plan
  windows) or **Signed out**. Sign in on Codex's own screen in a Codex tab of that account, or run
  `CODEX_HOME=<its folder> codex login`; for Claude Code, use `/login` in a Claude tab of that
  account.
- **Old numbers**: bars fade after an hour. Once a window's reset time has passed since the read,
  it says **No new data** instead of an old percent. If a read fails, the card shows
  **Read failed** and keeps the last numbers.
  After a restart the last numbers show again, with their age.
- **Local totals**: choose a period to see tokens and USD costs by provider and top model.
  Antigravity rows count the tokens agy really spent: a subagent's reply shows its context size to
  pi, but Deckhand counts its real totals, and agy's compactions are counted with the next reply.
  The summaries pi writes when it compacts or summarizes a branch are counted with the model that
  wrote them, for every provider (before, a pi summary's tokens were not counted at all).
- **Automatic refresh**: while the dashboard is open and the window visible, Deckhand checks
  plan limits every 5 minutes, one account at a time. It also checks a Codex account 30 seconds
  after a turn ends (at most once a minute per account). A Claude Code background check waits
  if a tab recently reported numbers (below). Deckhand scans local pi sessions once when a window
  first appears, then every 30 seconds while the dashboard is visible.
- **Refresh** checks now. The palette's **Refresh usage** works even with the dashboard closed.
  Both check Codex accounts, Claude Code accounts with background checks enabled and local pi
  providers already found. Only you can request a refresh, not agents or scripts.
- **Two folders, one account**: when two Codex homes are signed in to the same ChatGPT account
  they share one card, which shows the number of homes.
- **Where the numbers come from**: Deckhand asks Codex itself. It runs `codex app-server` with the
  account's `CODEX_HOME` (as its tabs get it), asks it for the account's rate limits, and stops it;
  Codex makes the request with its own sign-in. **Deckhand never reads `auth.json` or any other
  credential and never calls a ChatGPT endpoint itself.** It keeps only the numbers, labels and
  times (in `workspace.json`, so a restart shows them); the account's id is kept only as a
  one-way hash under a random key of this Mac's own (`usage-salt` in Deckhand's data dir), to tell
  two folders on one account apart, and is never shown nor sent anywhere. An email address in
  Codex's error words is taken out. Each read starts Codex as a tab would, so Codex does its own
  start-up work (it may refresh its model list and plugins and write its own files in that home);
  it doesn't start your MCP servers. Codex marks this request as experimental: after a Codex
  update a row may say *can't read* until Deckhand follows.

**Claude Code's rows** get their numbers two ways, each with its own switch in Settings › Harnesses › Claude Code (both on by default; only you can change them):

- **Show plan usage in the status line**: a Claude tab reports its account's 5-hour and
  weekly percent, their reset times and any spend limit each time Claude Code redraws its status
  line, so the row stays current while you work. Deckhand starts the tab with its own status line
  (`deckhand statusline`, through `--settings`); that command sends Deckhand only those numbers,
  never the conversation, its folder, its session name or anything else Claude Code gives it,
  then runs **your own status line** (its `statusLine` merged as Claude Code merges it: the
  account's `settings.json`, then the project's `.claude/settings.json`, then
  `.claude/settings.local.json`, each setting over the one before, and only the files your
  `--setting-sources` lets Claude Code read) with the same input and prints its output unchanged,
  with its padding and refresh interval; with none of yours the status line stays empty. While
  Deckhand can't answer (it is restarting or being updated, or the account was removed) the tab
  runs your status line as it was when the tab started, so the footer doesn't go blank. If your
  own `--settings` flags are inline JSON, Deckhand's status line is added to them; a `--settings`
  file, or flags that set a status line, leave the tab unwrapped. The row says when a running tab
  can't send numbers: *managed status line* (your organisation's managed settings set the status
  line, or allow only managed hooks: theirs wins), *status line off (disableAllHooks)*, *a tab's
  own --settings*, or *a tab's --setting-sources could not be read*. A tab that sends the same
  numbers again (an idle tab redrawing) changes nothing, and within one 5-hour or weekly window a
  percent never goes down, so an idle tab's older numbers never hide newer ones. Turning it off
  applies to tabs started or restarted after.
- **Check plan usage in the background**: every 5 minutes while the dashboard is visible,
  Deckhand checks accounts whose tabs haven’t reported numbers in the last 5 minutes. A manual
  refresh checks even accounts with recent reports. For each check, Deckhand starts `claude` headless with that
  account's `CLAUDE_CONFIG_DIR`
  (as its tabs get it), asks it for its usage (`get_usage`, the same numbers as Claude Code's
  `/usage`, with the weekly model windows) and stops it, one account at a time, after at most 30
  seconds. It never sends a prompt, so no model is called; Claude Code fetches the numbers with
  its own sign-in. It runs without your hooks or MCP servers and saves no session.

**Deckhand never reads Claude Code's credentials (`.credentials.json`, the Keychain) or
`.claude.json`, and never calls an Anthropic endpoint itself.** It keeps only the numbers and times,
as for Codex.

### Dry Docks

A Dry Dock brings folders from several places into one workspace for an agent session. For
example, work on an app and its API together without moving either source folder.

Select **Dry Docks** in the Bridge to browse the yard. On a phone, scroll past the session
list to reach the yard, then scroll within the yard to browse docks. Search **Docks** or
**Templates** by name, folder alias, method, agent or session title. Select a dock to see its
folders, which writes are live, and the **Resources** and **Tools** counts. The yard is green, and so
is the bar over a session that is in a dock, with the dock's mark in it. **Open →** and
**Open session** return to the current or most recently shown open session. Otherwise they
resume the newest recent session, including indexed pi sessions even when another project is
selected. Wait for **Loading recent sessions…** to finish. If no sessions are found, **Open →**
opens **New session** in the dock so you can choose an agent. To pick a particular conversation,
choose **Resume** in its row. **Load recent sessions** selects the dock's project to load its
full local history without leaving the yard.

Choose **Create Dry Dock** in the yard, **New… → New Dry Dock** or search for `dry dock` in the command palette (⌘K).
**Try an example** prefills a two-folder setup without creating anything. You can also start
from a saved **Template**. Press Esc to discard the draft. In a desktop browser, both buttons
open a preview (“Opens a preview here · create and edit at your Mac · Studio” for a Mac named Studio).

**Step 1.** Name the dock. Choose **Projects**, or **Browse…** to a folder or enter its full path in **Folders**. Each folder gets an
alias (its name inside the dock: letters, digits, `.`, `-` and `_`) and a connection method.
Aliases must be unique even after trimming spaces and ignoring case. Fix any errors shown
beside the folder before continuing.

- **Clone**: a separate repository, cloned from a local one (committed work; optional branch).
- **Worktree**: a separate checkout that shares the source repository's Git data. **Live:**
  commits, branches and stashes made there are in the source repository.
- **Copy**: a snapshot of a folder. Its `.git` folders, secrets and sign-in files are left out, by
  the same rules as an ordinary copy.
- **Symlink**: the original folder or file itself. **Live:** every write changes the original.

**Step 2.** Choose **Review setup** or press Enter in a completed name or alias field. Check the
folder tree and acknowledge any live links or shared Git data. **Save as template** saves
the setup and optional note for reuse. **Create & open project** adds the dock as an
ordinary project and selects it. Use **New session** there to choose your agent.

Folder selection sets the starting workspace, not a sandbox. The dock is made in
`<data dir>/docks/<id>`, one folder per alias. If a folder fails, nothing is kept (no half-made
folder, worktree or branch). The dock uses the same editor, terminal and Tools as any project.
Its header shows folder aliases and **Resources · IDE · Jobs · Tools**. **New session…** opens
the launcher with this dock selected, even if you already have a session here.
**Other Dry Docks** switches to another dock's project or, on the Mac, adds its folder first.

**Resources** lists each folder with its method; **Unlink** removes a symlink only (never what it
points to), **Remove** takes out a worktree (refused while it has uncommitted changes, or commits
that no branch holds; the repository and its branches stay) or deletes the dock's own clone or
copy after you confirm. **Add folder** takes the same fields as a row of **Create Dry Dock**. A worktree
added without a branch has no branch of its own (a detached HEAD), so make a branch before you
remove one that has commits. A source can't be Deckhand's own data folder or a folder that holds
it. A dock has its own tool choices: a source project's are not imported, and a change in the
dock does not rewrite the source project. Close a dock session like any other session. Its files
stay; nothing is copied back, merged or cleaned up. In the yard's inspector choose **More options
→ Reveal in Finder** on your Mac to see the dock folder even if its project is no longer listed.
**Save as template** keeps the original template note, if any, not the session title.

On desktop web, browse, open and resume registered docks and preview setups. The browser doesn't
receive source paths. Create docks, save templates, change resources or reveal files in the native
app on the Mac named in the yard. On a phone, browse and resume here; **Create Dry Dock** points
you to the desktop. The commands behind Dry Docks
(`dry_dock_create`, `dry_dock_list`, `dry_dock_add_resource`, `dry_dock_remove_resource`,
`dry_dock_recipe_save`, `dry_dock_recipe_delete`: [PROTOCOL.md](PROTOCOL.md)) are the user's
only; agents cannot send them, and a browser or another machine can list docks but not make them.

## Tabs

In **Session**, the main agent tab comes first. Use **+** for more terminals, browser pages
and apps. A Markdown preview an agent shows you, or that you open from here, opens here too, next
to the agent. Opening an editor or Changes
takes you to the separate **IDE** tab strip. [Switch modes](#switch-project-modes) to get back to
your previous tab.

- **To open a shell tab**, click **+** in the tab strip or press ⌘T. It starts your login shell
  in the session's folder.
- **To open an app tab** (a program that draws into the tab, such as a game engine), pick
  **New app tab…** in the **+** menu. On this Mac, search the project's `.deckhand/apps.json`
  entries and press Enter to launch the selected app. To run a command you typed instead, choose
  **Run command** explicitly. It runs in the session's folder; its output goes to a log. Keys, clicks and the wheel go to the app while it is on
  screen and nothing else has the keyboard. A drag that starts in the app stays with it until
  you release the button, even outside the tab. While it runs, the app has all of the tab. If it
  exits, its last picture stays, dimmed, under a bar with **Restart** and **Log**; if it stops
  drawing, the bar says "No frames for Ns", or "not responding" with **Restart** and **Wait**.
  **Show the app's boxes** in the title bar's **⋯** (or **Inspect app boxes** in the palette) draws
  the boxes the app reports (its entities, panels…) over it: point at one to see its label, click
  one to write a comment on it for the agent ([Comments for
  the agent](#comments-for-the-agent)). Until **Stop inspecting**, the mouse over the tab is Deckhand's; keys still go
  to the app. Agents drive it with `app_call` (any method the app offers; they ask it
  with `tab.describe`), `app_input`, `app_events` and `app_screenshot` (see PROTOCOL.md).
- **To open a Claude tab** (Claude Code in a terminal), pick **New Claude tab** in the **+**
  menu, the File menu or the palette, or
  press ⌥⌘T. See
  [Claude Code tabs](#claude-code-tabs).
- **To open a browser tab** (a web page, Chromium inside Deckhand), pick **New browser tab** in
  the **+** menu, the File menu or the palette: a blank page opens with the keyboard in its
  address field. Type an address and press Enter (or **Go**). See [Browser tabs](#browser-tabs).
- **To switch tabs**, click one or press ⌘1–⌘9 in the visible strip; ⇧⌘] and ⇧⌘[ go to the next and previous tab.
  ⌥⌘↓ and ⌥⌘↑ go to the next and previous open session (Window menu).
- **To go back to the tab you were just in**, press ⌃Tab (**Last used tab**, also in the Window menu and the
  palette): it switches between the last two tabs you looked at in the session on screen, those of its IDE too. Keep ⌃ down
  and press Tab again to go further back, ⌃⇧Tab to go the other way; let go of ⌃ to choose, or press Esc to stay. While you hold ⌃
  for a moment, a list shows where you are. A tab an agent opens behind yours does not change the order. It works with the
  keyboard in an editor, a terminal, a browser tab or an app tab, so no program in a tab gets ⌃Tab itself; give the action
  another key, or none, in your [`keys.json`](#change-the-window) and it does. It does nothing while a dialog is open.
- **To go back to the session you were just in**, press `` ⌥⌘` `` (**Recent session**, Window menu or the
  palette): it switches between the last two sessions you looked at, as ⌘-Tab does between apps,
  on this Mac or an online machine. `` ⌥⇧⌘` `` (**Least recent session**) goes to the one you looked at
  longest ago, so pressing it again walks through them all. (`` ⌘` `` alone stays macOS's: the next
  window.)
- **To go to an open session by its place**, press ⌥⌘1 to ⌥⌘6: the first to sixth row of the
  Bridge's current list, after sorting, filtering and folding. Each open session counts once,
  in Pinned, Recent or its machine group, never in more than one. With the navigator hidden or Open Sessions
  collapsed, the shortcuts use the normal open-session order. In the Window menu and the palette they are Go to open
  session 1 (⌥⌘1), Go to open session 2 (⌥⌘2), Go to open session 3 (⌥⌘3), Go to open session 4
  (⌥⌘4), Go to open session 5 (⌥⌘5) and Go to open session 6 (⌥⌘6).
- **To go to what needs you**, press ⌥⌘A (**Next needing you**, Window menu or the palette): the
  next open session that needs you, on this Mac or another machine that is online, with the tab
  that needs you on screen. Waiting for you (a permission, a question, a login) comes first, then
  errors, then finished and not seen, then working agents with an open action item.
  Within each group the oldest status comes first, then machine and opening order.
  **Working · Question** means work continues: it doesn't add to the Waiting count.
  These questions stay visible by default but respect text and quick filters. Waiting rows respect filters too; the Bridge still reports attention outside the results. **Next** appears only when there is a destination on this
  Mac or an online machine; an offline unread tab alone doesn't count.
  An answer queued for delivery no longer counts as an open question. Press again to wrap around. The session you are
  in counts only when nothing else needs you (then its next tab that does). ⌥⇧⌘A (**Previous
  needing you**) goes back. With nothing needing you it says "Nothing needs you".
- **To close a tab**, click its **×** or press ⌘W. Closing a tab that is busy asks first: a shell
  running a command, or an editor with unsaved changes.
- **To reopen a tab you closed**, press ⇧⌘T (**Reopen closed tab**, File menu or the palette); again
  for the one before, up to the last 10, in the session it was in (brought to the front). The
  window remembers only the tabs you close yourself with the tab's **×**, ⌘W, the tab's menu's
  **Close tab**, or **Close tab** in the File menu or the palette; not one an agent or a script closes (even when you confirm it), and not one on
  another machine. What comes back: an editor or Markdown tab opens its file as it is on disk now
  (unsaved changes are gone), a browser tab its address, a Claude tab its conversation (resumed),
  a Changes tab its checkout, and a shell tab a **new** shell in its folder ("Reopened a new
  terminal in …": what ran there is gone). App tabs are not reopened: open them again from the
  **+** menu's **App tab…**; nor is another machine's page (its connection ends with its tab), or any page at `127.0.0.1`, where those open. A close counts once
  it happens: if it asks first and you press **Cancel**, it is forgotten, and pressing × again
  while it asks is still one. The list is in the window's memory only, never saved; a tab whose
  session you closed since is skipped. With nothing to reopen it
  says "No closed tab to reopen".
- **Right-click a tab** for its menu: **Split right** and **Split down** (the tab moves into the
  new pane when its pane holds other tabs), **Move to next pane**, or **Move tab to the pane left**,
  **Move tab to the pane right**, **Move tab to the pane above** and **Move tab to the pane below**
  when there’s a neighbour in that direction. **Keep open** keeps a preview. Use **Close tab**
  for a regular tab or **Close session** on the main tab of any harness, including pi, Claude Code
  and Codex. Pinned tabs and Home’s main tab offer neither. Pi and Claude-kind tabs also offer
  **Restart session**. Press Esc or click outside to close the menu. A right click alone changes nothing.
- **The New tab menu** (**+** in the tab strip) adds a **Shell**, **Browser**, **App…**,
  **Changes**, **Editor…** or **Markdown…** tab to the session. Agents aren't in it: start one from
  its project (the project's `⋯` menu, or **Projects**), from **Chats**, or with **New…**. On a phone,
  **New shell** adds a shell to the session. Esc closes the menu.
- **Reload and Restart to update.** The tab on screen shows **Reload** when a file its agent reads
  at start changed: for pi it reloads pi in place; for Claude Code, Codex and Copilot it restarts
  the running tabs of that kind on their conversations, after you confirm. A pi tab on an older Deckhand pi integration shows
  **Restart to update pi**, and a Claude Code tab whose Claude Code was updated **Restart to update
  Claude Code** ([Hot reload](#hot-reload)). Antigravity tabs show neither.
- **To split Session into panes**, press ⌘D (**Split pane right**) or ⇧⌘D (**Split pane
  down**), or pick either at the end of the **+** menu (the ⌄ beside **+**, or a pane's own
  **+**) or a tab's right-click menu: the pane with the keyboard splits in two and a new shell opens in the new half. A
  session has at most 8 panes in each set, and a split needs room for two panes of at least 240 × 140
  points. In **IDE**, the same shortcuts split off the active file when its pane has another file.
  Each strip lists tabs across its own panes. The other panes are dimmed slightly (their content, not their strip), so the one
  you type in stands out; turn **Dim inactive panes** off in Settings › Appearance, the View
  menu or the palette. Click in a pane to give it the keyboard (the click also acts there, so a click in a
  shell starts a selection at once), or press ⌃⌘←, ⌃⌘→, ⌃⌘↑ or ⌃⌘↓ (**Focus pane left**,
  **Focus pane right**, **Focus pane up**, **Focus pane down**). A selection you drag from one
  pane over another stays in the pane where you pressed. ⌘1–⌘9, ⇧⌘] and ⇧⌘[ and ⌘W act on
  the tabs of the pane with the keyboard.
  - **To move a tab to another pane**, press ⌃⇧⌘←, ⌃⇧⌘→, ⌃⇧⌘↑ or ⌃⇧⌘↓ (**Move tab to the pane
    left**, **Move tab to the pane right**, **Move tab to the pane above**, **Move tab to the pane
    below**); with no pane that way, the tab splits off into a new pane there. A pane whose last
    tab closes or moves away closes too, and the keyboard goes back to the pane you used last.
  - **To drag a tab** on the Mac or in a browser, press a tab in **Session** or **IDE** and move the
    pointer a few points. A click without moving still shows the tab. Watch the highlight:
    - Drop on the left or right half of another tab to insert before or after it in that
      tab’s pane. A line marks the position. Pinned tabs stay first.
    - Drop in the middle of another pane to move the tab there.
    - Drop near the left, right, top or bottom edge of a pane to split it. The tinted half
      shows where the tab will go. You can make the first split this way too.
    An edge stays unlit and does nothing if there isn’t room, a split would exceed eight
    panes, or you’re dragging a pane’s only tab beside itself. Moving a pane’s last tab
    elsewhere closes that pane. Tabs stay within their own set. In IDE, right-click a file
    tab to split, move or close it. **Keep open** turns a **Preview** into a permanent tab.
  - **To resize panes**, drag the line between them; double-click it to make the two sides
    equal. **Even out panes** (palette, Window menu) gives every pane equal room.
    Terminals follow the visible pane when you resize the window or toggle the Inspector,
    even when there are more tabs than fit in the strip.
  - **To unsplit**, press ⇧⌘W (**Close pane (its tabs stay)**): the pane goes and its tabs join
    the pane next to it; nothing is closed.
  - **To zoom a pane**, press ⇧⌘↩ (**Zoom pane**: Window menu, palette, or the end of the pane's
    **+** menu): the pane with the keyboard fills the session's whole pane area for a while. Its
    strip shows **⤢ 1 of 3** (which pane of how many); click it, press ⇧⌘↩ again or pick
    **Restore panes** to bring the layout back. The other panes keep running at their sizes
    behind it; only the zoomed pane's terminal is resized, and resized back when you restore.
    Splitting, closing a pane, moving a tab to another pane or giving another pane the keyboard
    (⌃⌘arrows, a tab of another pane picked in the palette or the left column) restores the
    layout. A zoom stays with its session while you switch sessions, but is not remembered
    when Deckhand restarts. Esc does not restore: terminals need it.
  - Browser and app tabs are live in every pane: pages load, play and scroll beside a shell,
    and each page or app fits its own pane. Only the pane with the keyboard gets your typing; a
    click in another pane's page gives that pane the keyboard and clicks there too.
  - Each session's panes come back when Deckhand restarts: the same splits and sizes, the
    same tabs in each pane, the tab each pane showed, and the pane with the keyboard.
  - **Agents and panes.** A session's pi or Claude tab can't split panes or move tabs; it sees
    which tabs sit side by side. Pages and apps it opens go behind what you see in the pane
    that holds its own tab. Files it shows open without switching you away from Session: a
    Markdown file in Session, right after its own tab; any other file in the IDE. Tabs you open
    go in the focused pane of their own set.
    Atlas can split, move and focus panes when you ask it to.
- **If pi exits** (it crashed, failed to start, or you quit it), its tab keeps its last output
  under a bar that says how it ended ("pi exited (code 1)", or the signal that stopped it, such
  as "signal 1 (SIGHUP)"); the tab and its session row in the Bridge say so too when you point at
  them. Click **Restart** to start pi again in the same tab on the same session. When it did not
  end cleanly the bar also has **Restart with model…**: pi starts again and opens its own model
  selector, so you can go on in the same session on another model (for example after a rate
  limit); not when pi was not found (code 127: see Troubleshooting). On the Mac, choosing a session row in
  the Bridge, Quick switch, Chats or Projects, or opening a Deck or Dry Dock session card,
  also restarts an exited agent. Returning from the IDE, taking back the view, or following a
  notification or Inspector link keeps the exit output instead. If pi cannot start, the tab stays as it was
  and a message says so. An exited Claude Code, Codex, Antigravity or Copilot tab shows
  **Restart** too, which resumes its conversation.
- **To restart a session's agent process fresh**, click the circular arrow (**Restart session**) in
  the tab strip (in a browser too; on a phone, choose **Restart session** from the tab's menu), choose **Restart session** from the session's row menu or **File › Restart
  session**, or run "Restart session" in the palette. Unlike `/reload`, this stops the old agent
  process (pi, Claude Code, Codex, or Antigravity), waits for it to exit so two processes never
  write the same session file, and starts a brand-new process on the same conversation so binary
  updates, extensions, MCP servers, and a refreshed login environment take effect while your other
  tabs and split panes stay intact. When the agent is idle or already exited (and resumable), it
  restarts immediately with one click; when it is busy, has background work, or has no saved
  conversation yet, Deckhand asks you to confirm first.
- **To close a whole session**, click the pi tab's **×**, the **×** on its row in the Open
  section, its row menu's **Close session**, or the palette's "Close session". This always asks
  first, and says so when its processes are still running. pi's session file stays: you can
  open it again from the list.

Sessions you switch away from keep running in the background, and so do they when you close the
window with ⌘Q ([How Deckhand runs](#how-deckhand-runs)). After **Quit Deckhand and Stop All
Sessions…**, the next start restores your open sessions, tabs and layout, and starts each session
again when you first look at it.

**A tab belongs to one session.** A tab you open goes into the session on screen; one an agent
opens goes into that agent's own session, never "whichever session you happen to be looking at".
Opening files, pages, apps, or sessions in the background from Atlas or another agent never pulls
you away from the session you are looking at (whether you are in a project session or in Atlas).
A page's popups and links that open a new window open in a new browser tab of the same
session. Tabs never move to another session, and whatever a tab sends to pi goes to its own
session's pi.

### Files an agent shows you

When you ask an agent to open or show a file "in a tab", it shows it in Deckhand: pi with its
`desk_show` tool, Claude with `deckhand show`. A Markdown file opens in a
[Markdown tab](#markdown-tabs), rendered; an image shows as a picture ([Editor tabs](#editor-tabs));
any other text file opens in an editor tab, at a line if the agent gives one. A pi or Claude tab shows files only in its own session, right after its
own tab; Atlas names the session. The tab opens behind the one you are looking at, and a file
already open is not opened twice. It is display only: the agent cannot edit the tab, and nothing
of it goes back to the agent. Agents are refused coding agents' sign-ins and secret files (keys,
`~/.ssh`…; a project's `.env` is shown like any file), other binary files, files over 20 MB (images: 64 MB), network and iCloud-only files, and more than 20 such
tabs per session.

### Browser tabs

A browser tab shows a web page (Chromium, inside Deckhand). The bar above the page has:

- **‹** back, **›** forward (greyed out when there is nowhere to go), **↻** reload, which turns
  into **✕** (stop) while the page loads.
- **The address field.** Click it (or press ⌘L while the browser tab is on screen) to type an
  address, then press Enter or **Go**; Esc gives the keyboard back to the page. A full address
  (`https://…`, `http://…`, `file://…`) opens as typed; a bare host like `example.com` or
  `example.com/docs` gets `https://`. A machine on your own network or tailnet gets `http://`:
  `localhost:3000`, `127.0.0.1:8080`, a private address like `192.168.1.20`, or a one-word
  machine name with a port or a slash (`nuc:3001`, `nuc/`; `nuc` alone is taken for a word).
  Anything else (words, spaces) is refused with the reason under the field: searching from the
  address field is not built in yet.
- **The tab's title** is the page's title.
- **Annotate ⇧⌘.** at the right end turns comment mode on and off; while it is on, its hint
  takes the address field's place (see [Comments for the agent](#comments-for-the-agent)). ⇧⌘. works while
  you type an address too: the field lets go.
- **The zoom chip** ("125%") shows when the page is not at 100%; click it for 100%.
- **⋯** at the right end: **Find in page**, the zoom (**Zoom in**, **Zoom out**, **Actual
  size**), **Copy URL**, **Open in default browser** (web addresses only), **DevTools** (or
  **Close DevTools**) and **Show downloads folder**.
- The palette has **Browser: back**, **Browser: forward** and **Browser: reload page** for the
  browser tab on screen, and **Browser: find in page**, **Browser: zoom in**, **Browser: zoom
  out**, **Browser: actual size**, **Browser: DevTools**, **Browser: open in default browser**,
  **Browser: open the blocked popup** and **Browser: show downloads folder**.

**On the page:**

- **The pointer** takes the page's shape (a hand over links, a text bar over text) and the
  page's tooltips show next to it.
- **Right-click** opens Deckhand's menu: **Back**, **Forward**, **Reload**; over a link **Open
  link in new tab** (a new browser tab of the **same session**) and **Copy link**; over text or a
  field **Cut**, **Copy**, **Paste**, **Select all**; and **Inspect** (DevTools at that element).
- **Find in page** (⌘F with the browser tab on screen, **Edit ▸ Find in page**, or ⋯) opens a
  bar under the toolbar: type to find, "2 of 5" counts the matches, **‹** **›** (or ⇧Enter,
  Enter, ⌘G, ⇧⌘G) move between them, **×** or Esc closes it.
- **Zoom** with ⌘+, ⌘− and ⌘0 while a browser tab is on screen (there they zoom the page, not
  the text), **View ▸ Zoom page in / Zoom page out / Page actual size**, or ⋯. Chromium keeps
  the zoom per site. Comments picked on a zoomed page still land on the right element.
- **The bars** under the toolbar ignore a click (and Enter in a prompt's field) for half a
  second after any of the tab's bars appears, goes or changes, and after you switch to the tab,
  so a bar a page puts up or moves just as you click is never pressed by that click.
- **Page messages** (`alert`, `confirm`, `prompt`, "Leave this page?") show as a bar in the tab,
  naming the site that asks ("(embedded frame)" when a frame from another site asks):
  **OK** / **Cancel** (**Leave** / **Stay** for leaving a page; a prompt's bar has its text
  field: Enter is OK, Esc is Cancel). The page
  waits until you answer; nothing else in Deckhand does.
- **Downloads** go into your Downloads folder under a safe name (no folder part, no hidden
  name); an existing file is never replaced: the new one becomes "name (1).ext". A bar shows
  the progress, then **Open** and **Show in Finder** (**Cancel** while it runs, **×** to close
  the bar). Downloaded files are marked as downloaded, so macOS asks before opening a program;
  **Open** is not offered for a file that could not be marked, nor for `.command`, `.fileloc`,
  `.inetloc`, `.webloc`, `.terminal`, `.tool`, `.workflow`, `.action` and `.mobileconfig` files
  (use **Show in Finder**). One click (or Enter or Space) in the page lets it start one download;
  any other download it starts asks first: "<site> wants to download <name>", **Allow** or
  **Block**; while it waits, the page's other downloads are refused, and leaving the page drops
  it.
- **A popup the page opened without your click** is blocked; a bar says so ("3 popups blocked"
  when it keeps trying): **Open** opens the last one in a new tab of the same session, **×** drops
  it. A `file:` address opens this way (or with **Open link in new tab**) only from a `file:` page.
- **A page asking for notifications, your location, the camera or the microphone** gets a bar:
  **Allow** or **Block**, for this time only (nothing is remembered per site yet).
- **When the page crashes** a bar says so; **Reload** brings it back.
- **DevTools** (⋯, **View ▸ Developer tools**, or Inspect in the right-click menu) opens
  Chromium's DevTools for the page in a window of its own.

Keys and clicks go to the page while the tab is on screen and nothing else has the keyboard;
Deckhand's own shortcuts come first even then: ⌘T opens a shell tab, ⌘W closes the browser tab,
⌘1–⌘9 switch tabs, ⌘K opens the palette.

- **Links that open a new window** (`target=_blank`, `window.open` after a click) open in a new
  browser tab of the same session, next to the others; the page that opened it can still talk
  to it (sign-in popups need that). A page that tries to open a window without your click is
  blocked, with a bar to open it anyway.
- **One browser profile** for all of Deckhand: cookies and sign-ins are shared by every browser
  tab in every session, and kept across relaunches (in the data folder's `browser/profile`).
- **On relaunch**, each session's browser tabs come back in that session with their address and
  title; each page loads when you first look at its tab. The back/forward history is not
  kept, and an address's `name:password@` part is never saved.
- **Open pages**: Deckhand keeps at most 8 pages open at once. The tab you look at always gets
  its page: when all 8 are taken, the tab you looked at longest ago lets its page go (one of the
  same session first). A page unloaded to make room keeps its address and loads again when you
  show it, but it loses its back/forward history and anything typed into it. Only you cause
  that: a tab pi opens never takes another page's place (with all 8 taken it says "Too many
  open pages" and opens when one closes), and it opens behind the tab you are looking at.
- `file:` addresses are yours only: pi cannot open them.
- **Agents**: a session's pi can open and drive its own session's browser tabs with
  `browser_open`, `browser_navigate`, `browser_back`, `browser_forward`, `browser_reload` and
  `browser_stop`, and reads each tab's `url`, `title`, `loading`, `can_back` and `can_forward`
  in the state snapshot. A tab pi opens goes into pi's own session, never the one you look at,
  and opens behind that session's active tab;
  Atlas names the session (see PROTOCOL.md). pi can also read pages and act on them: click, type,
  press keys, scroll, choose, hover and upload. A strip on the tab says what it does, with
  **Take over** (pi waits until you press **Hand back**; your own click or key in the page while
  pi acts does the same) and **Stop**; in a narrow pane the strip takes a row of its own under
  the toolbar, and the palette has them too ("Browser: take over from the agent",
  "Browser: hand back to the agent", "Browser: stop the agent"). pi never types into password, card or one-time-code
  fields; an upload asks you first in a bar (**Allow** / **Block**); a page that changes your
  clipboard while pi acts is named in a toast. Details: [BROWSER.md §4](BROWSER.md#4-agent-control).
- **App tabs by agents**: a session's pi (or Claude) can open the apps your project lists in
  `.deckhand/apps.json`, by name, in its own session: never another program, never another
  session. Deckhand does not ask you first: an agent that can write apps.json can already run
  that program from its own shell. A Claude tab's open, restart and close go through Claude
  Code's own permission mode (it asks unless you run it with permissions bypassed). The tab opens
  behind the one you are looking at and closes like any tab; pi can also restart and close its
  session's app tabs, and keeps at most 8 running per session.

### Claude Code tabs

A Claude tab runs [Claude Code](https://code.claude.com) (`claude`) in a terminal tab of the
session, in the session's folder, with your login shell's environment: your PATH, your
`CLAUDE_CONFIG_DIR` and account, your settings and plugins. Deckhand adds one thing: its own
plugin (`--plugin-dir`, from inside Deckhand.app; nothing is installed in your Claude Code
config). The plugin gives Claude:

- a `deckhand` command for the **browser and app tabs of its own session**, with exactly the
  rules pi has there (no JavaScript, refused password/card/code fields, your **Allow** for
  uploads, **Take over** and **Stop**), `deckhand show` to show you a file in a tab
  ([Files an agent shows you](#files-an-agent-shows-you)), and `deckhand memory`
  (`search`, `open`, `rebuild`) to search indexed transcripts, shared memory notes, and skills
  with local SQLite FTS5 BM25 ranking (indexed in the background — search reports when the
  index is still building — and scoped to the tab's own project, its direct memory links and global notes, with
  secrets/emails redacted, excerpts data-fenced, and `open` returning surrounding turns or
  overlapping Markdown chunks). `deckhand --skill` prints its manual;
- your session's **comments** ([Comments for the agent](#comments-for-the-agent)) with your next message to
  Claude, the same way they go to pi;
- hooks that tell Deckhand Claude's session id and whether it is working or waiting for you,
  and what Claude is doing: its **todos** and **subagents** (each subagent's time, the tool it
  is using and its own todos), and its **Background** work (background shells, monitors and
  scheduled wakeups, as of Claude's last turn), shown in the right column while its tab is the
  one on screen (the same look as pi's Todos and Crew; on pi's tab you see pi's). Deckhand
  can't stop Claude's background shells: ask Claude to, or restart it. Background work doesn't
  change Claude's status mark: when its turn ends, it is done (a restart names what would stop).
  These hooks run in the background and add nothing to Claude's conversation;
- Deckhand's bundled subagents (`worker`, `reviewer`, `researcher`, `simplifier`) plus any custom
  global (`<main folder>/instructions/agents/<slug>.md`) and registered-project
  (`<project>/.deckhand/agents/<slug>.md`) profiles managed in **Settings → Tool library → Crew** (with user-editable YAML frontmatter — no writer/read-only lockouts — up to
  64 KiB edited / 128 KiB read): on launch, Deckhand stages active Claude subagents into an
  immutable content-addressed plugin directory (`<data dir>/harness-skills/claude-deckhand/<sha>/`)
  passed via `--plugin-dir`, plus an optional `--agents` JSON flag (128 KiB cap, global user-owned
  agents only when `mcpServers` or `permissionMode` is set, never overriding Claude Code built-in
  names, and skipped if you pass your own `--agents` flag). Track subagents in [Crew](#monitor-crew). **… → Open transcript**
  opens the available transcript. Deckhand never opens credential files or
  forwards `args.Prompt`. Changing profiles affects future launches: editing, creating, adopting, or resetting a
  profile flags running Claude tabs with the Restart bar.

**When something is missing.** On a Claude Code older than 2.1.295 the status marks come from these
hooks (Claude Code's own status reports came later), and a bar says so with **Copy update
command** (the right one for how Claude Code was installed) and **Dismiss** (remembered for that
version). If Claude Code's
hooks don't run at all in a tab (`disableAllHooks` in your Claude settings, or an organisation
policy such as `allowManagedHooksOnly`), Deckhand can't save or resume that session, and comments,
held messages and the panels don't work; a bar over the tab says so after about 20 seconds (or,
if a startup dialog such as folder trust is still open, answer it first), with **Show settings**
and **Dismiss**.

**Claude sessions.** **New session** (the project's **…** menu, the **⌄** menu, ⇧⌘N or the palette) offers **Claude Code** beside pi when both are
installed (see [Everyday tasks](#everyday-tasks)); with only Claude Code installed it starts Claude
Code at once. It runs on its own in the project's folder: a session whose main tab is Claude,
with no pi tab. You can open shell, browser and other tabs beside it as in any session. Its main
tab closes with the session (the **×** on its row). **New chat** does the same in Chats (see
[Chats settings](#chats-settings)).

Every Claude conversation Deckhand ran in a project is a row of that project's session list,
beside the pi sessions, marked **Claude**: its title is your first message (or the name you gave
it with **Rename…** in the row's menu; Claude Code shows that name too the next time the session
starts), its time is when you last used it, and its mark shows Claude's status while it is open
(also the faint **?** when Claude's last answer asked you something, and the red **!**
when its turn ended on an error such as a rate limit). Its **ⓘ** and menu have **Copy session
info**, **Send to Atlas**, **Reveal in Finder** and **Copy path** (Claude Code's transcript file
for it), as a pi row's; the info also names its model. Hover a Claude tab to see its model. **Pin**,
**Hide**, the search, the **Working**, **Waiting** and **Pinned** filters and **Needs you first** treat these rows like pi's (sorting by **created** uses their last use: Deckhand does
not know when Claude Code made them). Click a closed one to resume it (`claude --resume`, with
the extra flags it first ran with) in a Claude session; click an open one to go to it (also when
it runs as a tab of a pi session). The list comes from Deckhand's own record of the last 100
Claude sessions it ran, plus the Claude conversations you ran outside Deckhand (below).

**Every row shows its agent:** pi's logo for pi, Clawd (Claude Code's little orange mascot) for
Claude Code, a `>_` prompt for Codex, an arch for Antigravity and a visor for Copilot.
The same marks appear on tabs and in the **New session** picker.
With more than one Claude account, Claude rows and tabs also show the account's name.

**Claude sessions you ran outside Deckhand** (in a terminal, an IDE) are rows too: Deckhand lists
the transcripts in each account's `projects/` folder for the selected project and for Chats,
newest first, and merges them with its own record (one row per conversation). Their title is
your first message (or the name you or Claude Code gave the conversation), read from the start
and end of the file only; nothing else of the transcript is read or shown, and agents never get
its path. Subagent and side-chain files are never rows. Click one to resume it in a Claude
session under its account. Folders where only Claude Code ran (by the folder each transcript
records) show up as projects, never your home folder itself (a project you add there yourself
stays). A row whose transcript is gone is greyed and reads **transcript
gone**. **Rescan sessions** looks again.

#### Claude accounts

An **account** in Deckhand is a Claude Code **config folder**: what `CLAUDE_CONFIG_DIR` names (its
sign-in, settings and transcripts). Sign-ins from your environment (an API key, `apiKeyHelper`,
Bedrock, Vertex) need no folder and keep working as before; Deckhand never stores a secret.

- **The default** is what plain `claude` uses in your shell: `CLAUDE_CONFIG_DIR` from your login
  shell when it is set, else `~/.claude`. It is always there and cannot be removed.
- Deckhand **finds** others by looking (no file is read) for Claude Code's account file in
  `~/.claude*` folders and in `~/.config/claude*` (or `$XDG_CONFIG_HOME/claude*`).
- **Add account → Choose a folder…** (Settings › Harnesses › Claude Code, or the palette: **Add Claude account…**)
  adds any folder, with a folder picker; not your home folder, nor one that holds a project,
  the main folder or the chats folder (Deckhand keeps an account's folder out of the editor and
  Files).

With several accounts, **New session** offers a choice. The project’s choice wins, then the
global default, then the last account used. The menus list **New Claude tab · Name** for
each account. Deckhand sets `CLAUDE_CONFIG_DIR` after your login profile runs (no extra
variable for your shell’s account). In Settings › Harnesses › Claude Code, use **…** to
**Rename**, **Set as default**, **Open its settings files** or **Remove…**. **Find accounts
again** looks for folders. Agents may use a configured account, never a folder of their own.

#### Antigravity accounts

pi's [Antigravity accounts](#google-antigravity-in-pi-tabs-preview) are listed in
Settings › Harnesses › **Antigravity**. An
account is an **agy profile**, the folder agy keeps its sign-in, settings and
conversations in (`~/.gemini` for agy itself), with its sign-in method. The list is one file Deckhand and pi share,
`~/Library/Application Support/Deckhand/antigravity/accounts.json`: change it in Settings or with
`/antigravity` in a pi tab, and each sees the other's change. It holds names and folders, never a
secret.

- **Default** is Deckhand's own profile (in that folder's `profiles/default`). It is always
  there and cannot be removed.
- Deckhand **finds** your existing agy profiles by looking (no file is opened): agy's own default
  (`~/.gemini`), `~/.gemini*` and `~/.config/gemini*` (or `$XDG_CONFIG_HOME/gemini*`), when agy
  itself has run in them (at most 32). A `~/.gemini` with only the Antigravity app's files is not
  listed, but Deckhand protects it like an agy profile. Names come from the
  folder (`~/.gemini-work` → **Work**). Found folders are used where they are: never copied,
  moved or deleted.
- **Add account** (palette: **Add Antigravity account…**) lets you **Choose a folder…**, **Type a folder path…** or start a **New profile…**.
  A profile ID uses lowercase letters, digits and hyphens. For a typed path or a new profile,
  choose a **Sign-in method**: Google account, Gemini Enterprise, Gemini API key or Agent Platform.
  Gemini Enterprise requires both the **Google Cloud project** and the **Google Cloud location**.
  For Agent Platform, enter both to use Application Default Credentials, or leave both blank
  to use an API key.
  Don’t use your home folder or a folder holding a project, main, chats or data folder, a
  Claude Code config folder or a Codex home.
- Each row shows the method, last model count when available, and sign-in evidence. **Rename**
  changes the display name, not the provider ID. **Set as default** also picks the account used
  by pi’s `/antigravity` commands when you name none. **Find accounts again** looks for profiles.
- **Sign in…** (in the account's **…** menu) shows `/antigravity login <name>`. **Copy**
  (`agy_login_copy`) copies just that command on the Mac. Run it in a pi tab. The account appears in `/model` after a restart or `/reload`.
- **The keychain.** agy signs a Google account in to one entry in the macOS keychain that every
  profile shares, unless it is told to keep the sign-in in the profile. One account uses the
  keychain: the default account (unless another one already does), as plain `agy` on this Mac
  does. It signs in and runs there, so a sign-in you already have keeps working after pi or
  Deckhand restarts. Its row says **Uses the Mac keychain**. Every
  other account signs in to its own profile. Deckhand never reads the keychain and never decides
  from a file whether you are signed in: agy is asked each time, and only when agy says there is
  no sign-in are you asked to sign in. agy 1.5.18 falls back to the keychain's sign-in for an
  account with none of its own, so a second Google account would run, and be billed, as your
  keychain account. Deckhand refuses that: the row says **No saved sign-in detected**, and pi says
  `Antigravity account "work" has no sign-in of its own (it would run as default's). Run
  /antigravity login work.` until you do. An account with its own sign-in file always uses it,
  even if it once held the keychain. Removing the keychain account signs it out of the keychain
  first.

Every Antigravity profile, found, added or Deckhand's own, is kept out of the editor, Files,
Settings' file lists and every agent: an agent cannot open, show, copy or list its sign-in or
conversations, by any name. A profile's `GEMINI.md`, `AGENTS.md` and skills stay yours to edit.

**New Claude tab** opens a Claude tab in the session on screen instead (a pi session's, or a
Claude session's, or a chat's); the project's **…** menu has it too (in the project's open session, or a new
pi session when none is open). When you quit with Claude sessions or tabs open, they come back on
the next start like other sessions and tabs, resuming their conversation with the same extra
flags. They start when you show them: if Atlas opens such a session first, its Claude tabs
wait ("not started") until you do, so your flags never run for an agent.

**Skipping permission prompts by default.** If you want your own Claude tabs to start with
`--dangerously-skip-permissions`, turn on **Skip permission prompts in new tabs** in Settings › Harnesses › Claude Code (⌘,), or use the palette's **Skip permissions in new tabs**. It is off until you turn it on. With
it, Claude edits files and runs commands without asking you first, so turn it on only if you
trust what you run it on; Deckhand asks you to confirm when you turn it on. It applies each time
you start Claude yourself: a new Claude tab, session or chat, your own resume, a restored tab when
you show it, and your Restart. It is never stored with a tab, so once you turn it off, none of
those get it any more. Tabs and sessions that Atlas, a pi tab, a Claude tab or an app opens or
restarts never get it.

**Flags for a tab.** To start Claude Code, Codex or pi with command-line flags of your own (a
model, a permission mode, `--mcp-config`, Codex's `-m`, `-s`, `-a`, `-p`, `--search`, pi's
`--model` or `--thinking`), use **New Claude tab with flags…**, **New Codex tab with flags…** or **New Antigravity tab with flags…**
(the tab strip's **+** and a project's menu, while that agent is installed) or **New
session with flags…** (the **+**, a project's menu, and **With flags…** at the end of
the New session picker; with more than one agent installed it asks which: **pi with flags…**,
**Claude Code with flags…**, **Codex with flags…**).
A one-line field opens, filled with the flags you last used for that agent in this window; type
them as on a command line (quotes work, `"be brief"` is one word; nothing is expanded: no `$VAR`,
`~` or globs) and press Enter. Each agent's own rule applies: flags Deckhand sets itself, or that
pick another session, print instead of opening the agent's screen, or would turn off Deckhand's
hooks or tools are refused, and the field's row says why before anything starts (it names the
flag, never its value). Claude Code's own `--settings` is allowed, as your `settings.json` is: a flag or
setting that turns hooks off (`disableAllHooks`) leaves the tab without Deckhand's status, rows,
comments and held messages, and the bar over the tab says so. Claude and Codex
tabs keep their flags (a resume, a restore and your Restart use them again). Restoring or restarting
an open pi tab keeps its explicit flags and re-reads project options, but not the project's model or
thinking. Without an explicit model, pi keeps the session's own choice, including `/model` changes.
Opening a new pi tab from history uses the project's model and thinking. These flags are yours
only: Atlas, scripts and apps cannot pass them. For another machine's project they go there as you
typed them: that machine's Deckhand checks them and adds its own default flags, never this Mac's
(its Deckhand must be 0.7.0 or later). A Claude or Codex tab whose permission mode is not the
default says so after its title (**plan**, **accept edits**; **auto**, **bypass** in the warning colour…).
A Codex tab shows only what its start flags allowed (**bypass**, **full access**, **never asks**):
no badge there does not mean Codex asks first, since a mode set inside Codex or in its config is
not seen. The badge is information, not a lock.

**Launch options.** Settings › Harnesses has a **Launch options** row on each agent’s page (in
the palette: **Default Claude Code flags…**, **Default Codex flags…**, **Default Antigravity flags…**, **Default Copilot flags…**, **Default pi flags…**): one line each, checked by the same rule
when you save it. They go before a tab's own flags each time you start that agent yourself (for
Claude Code and Codex: a new tab, session or chat, your resume, a restored tab you show, your
Restart; for pi: a new session), and a default the tab's own flags name too is left out, so
`--model opus` on a tab beats a default `--model sonnet`. Like **Skip permission prompts in new tabs**
they are never stored with a tab and never reach a tab Atlas, a script, a pi tab or an app starts.
Only you, at this Mac, can change them: not an agent, a script, another machine or a paired
browser. When you save project options that skip permission prompts, Deckhand asks you to
confirm. Cancelling leaves your project options unchanged.

If Deckhand can’t read your project harness settings, **Reset project harness settings**
(`reset_project_harnesses`) on the Mac clears the overrides for **all** projects, not the global
defaults. **Undo** restores the previous file, including any errors. To keep working without
resetting, **Use default for now** retries just that start with its original folder and flags.

**Without Claude Code.** If only pi is installed, **New session…** preselects pi and **New chat**
in **New…** starts pi directly. The Claude-only menu rows (**New Claude tab**) are not shown.
The palette's and the menu bar's **New Claude tab** read "… — Claude Code not installed", and
running it shows how to install it (`curl -fsSL https://claude.ai/install.sh | bash`, or `brew
install --cask claude-code`) instead of opening a tab. For other ways, such as npm or an install your organization manages, see Claude Code's
setup page, [code.claude.com/docs/en/setup](https://code.claude.com/docs/en/setup). Your Claude rows stay listed. Deckhand looks for `claude` on your login shell's PATH and in
`~/.local/bin` and `~/.claude/local` (it never runs it to find out). After installing, click the
button again, or use **Refresh shell environment** (the palette), or restart Deckhand. A Claude
session or tab saved while Claude Code was installed and restored without it does not start: its
tab says why. If `claude` is installed but cannot start, the tab says so and how to fix it.

**Without pi.** Deckhand works with Claude Code or Codex alone. It looks for `pi` on your login shell's
PATH and in pi's managed install (`$PI_CODING_AGENT_DIR/bin`, `~/.pi/agent/bin`), never running
it; when neither has it, it asks your login shell (`command -v pi`, as a pi tab's shell would find
it: nvm, fnm, mise or pnpm set up in `~/.zprofile`), and until that answers, pi counts as
installed. Without pi, **New session…** preselects an installed harness. With only one choice,
**New chat** in **New…** starts directly. `deckhand DIR` starts Claude Code (Codex when it is the
only one installed), Atlas's
button is not shown and ⌘J says that Atlas needs pi, and a job's run fails with "Jobs run pi,
which was not found…" (Atlas and jobs run on pi for now). Settings and the palette
show no pi rows (pi's files, Ask Atlas…, Reload all pi tabs). With no coding agent installed,
**New session** says how to install one. After installing, use **Refresh shell
environment** or restart Deckhand.

**When Claude exits**, its tab stays with its last output and a bar: "Claude exited (code 1)" and
**Restart**, which starts Claude again in the same tab and goes on with the same conversation
(`claude --resume`), with your extra flags. Clicking its session's row, or the bell's entry about
it, restarts it too. If Claude Code is not installed (or not on your login PATH) the bar says so;
**Restart** looks again and, if it is still missing, tells you how to install it instead of
starting it. Nothing else in Deckhand needs Claude Code.

**Restart with model…** shows too when Claude ended with an error (as for pi): Claude starts
again on the same conversation, and once it is ready for a message (its turn idle, nothing typed)
Deckhand types `/model` for you, which opens Claude Code's own model picker: you pick from the
models Claude Code offers you. If Claude is not ready within 30 seconds, a note tells you to type
`/model` yourself.

**After you change Claude's settings, or Claude Code updates,** a bar offers to restart the
running Claude tabs that need it: see [Hot reload](#claude-tabs-claude-code-settings-and-updates).

**Messages from Atlas and scripts never land in what you are typing.** Text Deckhand sends to a
Claude tab (`claude_prompt`) waits until Claude has finished its turn and you have typed nothing
since your last message; a bar over the tab says so: "1 message from Atlas waits: you are typing
a message", the start of the text, **Drop** and **Send now** (it goes into the prompt as is, once
Claude has finished its turn; not while it is starting or asking you something: answer Claude
first). Text starting with `!`, `/`, `#` or `&` is never sent this way: Claude Code would run it
as a command. When an agent resumes a Claude session, your extra flags are not used; only your
own Resume brings them back. The palette has the
same: **Claude: send the waiting message now** and **Claude: drop the waiting messages**.

Closing a Claude tab asks first unless Claude is idle with nothing waiting. Its access to Deckhand
ends when it closes or exits.

**To write to an agent without opening its tab**, choose **Message…** in its session's menu in the
sidebar or in its tab's menu, or **Message an agent…** in the palette. A small dialog shows who gets
it (the agent, its session and project, and whether it works or waits) and a field for several
lines; **Send** or ⌘↩ sends it, as your own prompt. From the palette, or when the session has several
agents, you choose the agent first: type to search, and Enter takes the first one. Esc or a click
outside leaves it. What you typed is kept for that agent until it is sent or the window closes, and
also when it is refused: the dialog says why.

- **pi** gets it at once, or after its turn while it works. While pi waits for your answer it takes no
  message, and **Send** is off until you have answered.
- **Claude Code, Codex and Copilot** get it once they are idle and you have typed nothing in their
  tab, as with the messages of Atlas above (the same rules for `/`, `!` and the like hold). Until
  then the tab holds it, at most 8 at a time.
- **Not offered** for Antigravity (Deckhand types nothing into it), for a Codex too old for
  Deckhand's hooks, for an agent that is not running, and for one on a machine that is offline. The
  agents of a connected machine take messages like those here.

**Peer messages between live agent tabs** (pi, Claude Code, Codex with hooks, and Copilot) show a
separate notice bar above the active tab whenever messages or asks are awaiting approval (under
**Strict** permission level) or queued for delivery. The bar shows only safe headers (sender,
harness, tab, ask or message, byte count, and status—never untrusted message bodies) with per-item
**Approve** (`peer_approve`, under Strict) and **Drop** (`peer_drop`) buttons on your Mac. Live
local agent tabs also offer **Mute peer messages** / **Unmute peer messages** in the tab's
right-click menu (`peer_set_mute`), with a **Muted** badge on the tab strip when muted. In a paired
browser, peer notices and mute state appear read-only (**Manage on Mac**). Those of every session are
listed together in [Notifications](#notifications).

### Codex tabs

A Codex tab runs the [Codex CLI](https://github.com/openai/codex) (`codex`) in a terminal tab, in
the session's folder, with your login shell's environment and **your own Codex settings**
(`~/.codex/config.toml`: model, sandbox, approvals, profiles). Deckhand adds only its hooks, for
that run, so it knows the conversation's id and when Codex is working or waiting for you; nothing
is installed in or written to `~/.codex`. Codex 0.163.0 or later is needed for all of this; an
older one from 0.157.0 runs as a plain terminal tab (below).

- **Start one**: **New session** and pick **Codex** (listed once Codex is installed), **New Codex
  tab** in a project's or session's menu, or the palette's **New Codex tab** (in the session on
  screen). A Codex-only session reads "Codex · <project>".
- **Status**: Codex reports its own status, so its tab and session get the same marks, bell
  entries and counts (**What needs you**, ⌥⌘A, The Bridge's counts) as a Claude tab.
- **Its row**: Codex starts its conversation with your first message, so the row (titled by that
  message) appears then. **Resume** from the row continues it (`codex resume`); a session that was
  open when Deckhand quit comes back and resumes when you show it. **Rename…** changes Deckhand's
  title only; Codex keeps its own. Codex conversations you ran outside Deckhand in the project's
  folder are listed too (from `~/.codex/sessions/` and each Codex account's, however old, the
  ones Codex Desktop compressed too; read, never changed), titled
  with the name Codex gave the thread (its `session_index.jsonl`), else "Untitled Codex session"
  with their date: a click resumes one. The first look reads each conversation's first line once,
  in the background; Deckhand remembers what it read, so later launches read only new ones. Only
  conversations you had with Codex (in a terminal or Codex Desktop) count, never `codex exec`
  runs or Codex's own subagents. Folders where only Codex ran show up as projects, as Claude
  Code's do (never your home folder itself); **Rescan sessions** looks again and drops one no
  conversation records any more (unless you added or named it).
- **Comments** go to a Codex tab as to a Claude tab: with your next message, or **Send now** (when
  Codex is idle and you have typed nothing), and **Send and close**; Changes' button reads **Ask
  Codex to review**.
- **Messages from Atlas or a script** wait until Codex is idle and you have typed nothing, as for
  Claude, and never go during a turn (Enter would steer it). Deckhand never types a slash command,
  a `!` shell line, a `$skill` or an `@mention` into Codex: such a text is refused, with why.
- **Bars over the tab**: *Codex is signed out* (sign in on Codex's own screen in the tab, or run
  `codex login`); *Deckhand's hooks aren't running* (Codex may be waiting for you to review them
  in a dialog). A Codex older than 0.163.0 (but 0.157.0 or later) starts as a plain tab: you use it
  as in any terminal, without Deckhand's hooks and status (no status mark, no row to resume, no held
  messages, comments or Deckhand's tools), and a bar says how to update; **Restart** the tab after
  updating. A Codex older than 0.157.0 does not start: the tab, and the refusal, say how to update
  for how it was installed (`npm install -g @openai/codex@latest` for npm; Codex's own installer run
  again for its standalone install), as does Settings › **Harnesses**.
- **Deckhand's tools**: Codex can show you files in tabs and use your session's browser and app
  tabs, as Claude can with the `deckhand` command (here Deckhand's MCP tools, for that run only).
  Codex asks you before a tool that changes something, if your approval settings say so.
- **Deckhand's subagents**: on Codex 0.163.0+, Deckhand non-mutatingly exports enabled subagent
  profiles (built-in, custom global, and registered-project) into immutable content-addressed TOML
  files (`<data dir>/harness-skills/codex-deckhand/<sha>/deckhand-<slug>.toml`) passed via
  `-c agents.deckhand_<slug>.config_file=…` with zero writes to `~/.codex/`. Each generated TOML
  emits only strict Codex agent keys (`name`, `description`, optional `model`,
  `model_reasoning_effort`, `developer_instructions`, and `[features] shell_tool = false` when shell
  access is excluded; never `sandbox_mode`, `approval_policy`, or `mcp_servers`), and is skipped if
  you pass `-c agents.enabled=false`.
- **Full access by default**: turn on **Full access in new Codex tabs** in Settings › Harnesses
  › Codex (⌘,) or the palette to start your own Codex tabs with
  `--dangerously-bypass-approvals-and-sandbox`: Codex then edits files and runs commands without
  asking you, outside its sandbox. Deckhand asks you to confirm when you turn it on. It applies when
  you start Codex yourself (a new tab or session, your resume, a restored tab you show, your
  Restart), never to a tab Atlas, a script or an app starts, and not to a tab whose own flags pick
  a sandbox or approval mode.
- **Extra flags** on a tab (yours only, as for Claude: **New Codex tab with flags…**, **Default
  Codex flags…**, see [Flags for a tab](#claude-code-tabs)) are checked against Codex's own: flags
  that would change Deckhand's hooks or tools, the tab's folder or Codex features (set those in your
  `~/.codex/config.toml`), or run a Codex command instead of the composer (`exec`, `login` …) are
  refused, with why. A profile is allowed by its plain name (`-p work`: Codex reads
  `<Codex home>/work.config.toml` over your config; Deckhand's own settings still come last); a
  profile can turn hooks off or bring hooks of its own, which Codex asks you to review, as in
  `config.toml`.
- **"Update available"**: at start, Codex shows its own update prompt in the tab until you update it
  or skip that version; answer it there.
- **Settings changed**: edit a file a running Codex reads only when it starts (your Codex home's
  `config.toml`, `AGENTS.md`, `hooks.json`, `prompts/`, `rules/` when saved in Deckhand, or the
  project's `AGENTS.md`) and a bar says *Codex settings changed — Restart N idle Codex tabs*:
  **Restart** resumes each conversation in its tab (busy ones once idle), after you confirm. What
  Codex writes there itself (trusting a folder, `/model`, "always allow") does not count; skills
  need no restart: Codex picks them up itself.
- **On another machine**: the **+** on one of its project rows (or **New Codex tab** in its
  menu) starts Codex there, with that machine's own Codex, settings and sign-in (its own **Full
  access in new Codex tabs**, never this Mac's); its Codex rows open there too. It needs Deckhand
  on that machine to be new enough (Deckhand says to update it there otherwise) and Codex installed
  there. If Codex there is signed out, its own sign-in screen shows in the tab. **Full access in
  new Codex tabs** is each machine's own setting: the switch on this Mac does not apply to Codex
  tabs started on another machine.
- **Accounts**: a Codex account is a Codex home (the folder `CODEX_HOME` names). Make the folder
  yourself, then add it in Settings › Harnesses › Codex › **Add account** (or the palette's **Add Codex account…**); Deckhand never creates or writes into it. Sign in on Codex's own screen in that
  account's first tab, or run `CODEX_HOME=<that folder> codex login` in a terminal. With several,
  New session's picker lists **Codex · Name** once per account, the menus **New Codex tab · Name**,
  and tabs and rows show the account's name; each tab runs with its account's `CODEX_HOME` (set
  again after your login profile), its conversations found on disk resume there, and Settings
  lists each with **Rename**, **Set as default** and **Remove…**. Your default account (your shell's
  `CODEX_HOME`, else `~/.codex`) sets nothing. Like `~/.codex`, every account's sign-in, sessions
  and state stay out of the editor and Files (its `config.toml`, `AGENTS.md`, `prompts/`,
  `skills/`, `rules/` are yours). [CODEX.md](CODEX.md) has the details.
- **Usage**: each account's 5-hour and weekly limits show in the Usage dashboard,
  read from Codex itself ([Usage](#usage)).

### Antigravity tabs

An Antigravity tab runs Google's [Antigravity CLI](https://antigravity.google/docs/getting-started)
(`agy`) in a terminal tab, in the session's folder, with your login shell's environment and
**agy's own sign-in and settings**. Deckhand adds no permission flags or settings overrides:
agy's own prompts are the only approvals, and agy keeps updating itself as it does in a terminal.
For managed Antigravity account profiles (never `~/.gemini/`), Deckhand links its managed
`deckhand-skills` plugin (`config/plugins/deckhand-skills`) to share Deckhand skills and run
`SessionStart` / `PostToolUse` / `SubagentStart` / `SubagentStop` hooks for memory, instructions,
skill usage tracking and [Crew](#monitor-crew) (**… → Open transcript** when available, with redacted local
excerpts, excluding credentials and never sending `args.Prompt`), and
maintains an atomic `config/plugins/deckhand-subagents` symlink to `<data dir>/harness-skills/agy-subagents/<sha>/`
for global, non-project-restricted Deckhand subagents (cleanly unlinked when zero agents apply;
project-scoped agents are omitted because an Antigravity profile is shared across tabs).
Tabs use your configured Antigravity account profile (`--gemini_dir` and `--app_data_dir
antigravity-acp`, shared with pi's Antigravity models, see
[Antigravity accounts](#antigravity-accounts)); an agy that no longer takes those flags runs on its
default folder, and the tab says so.

- **Start one**: **New session** and pick **Antigravity** (listed once agy is installed; once per
  account when you have several), **New Antigravity tab** in a project's menu, **New Antigravity tab
  here** in a session's menu, or the palette's **New Antigravity tab** (in the session on screen).
  **New Antigravity tab with flags…** (the tab strip's **+**, a project's menu) asks
  for flags first.
- **Accounts**: Antigravity tabs share the accounts listed in Settings › Harnesses › Antigravity
  (`accounts.json`, see [Antigravity accounts](#antigravity-accounts)). With one account there is no
  account UI; with several, the picker and menus list each account and tabs show their account's
  name. Only the keychain account uses the system keychain; every other account runs with file token
  storage (`AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1`) so signing in never overwrites the keychain sign-in.
- **Status**: agy reports its own status, so its tab and session get the same marks, bell entries
  and counts as a Claude tab (working, waiting for your approval, done). agy says "Sign in
  required" for a moment each time it starts: Deckhand waits 3 seconds before showing it, so a
  start never rings or marks the tab; if agy still says so then, it really wants you to sign in,
  and the tab shows that it is waiting for you.
- **A fresh agy folder** (the first Antigravity tab, if pi's Antigravity models have not used it
  yet) shows agy's own three setup screens in the tab: a colour scheme, Google's terms and data use,
  and trusting the folder. On the terms screen, the box that lets Google collect your interaction
  data is **ticked by default**: whether to leave it is your choice there. Deckhand does not change
  it or answer any of these screens for you.
- **Restart** (the bar over a tab whose agy exited), a tab restored after a relaunch, and a tab you
  reopen start a **new conversation**: Deckhand does not know agy's conversation ids yet. agy itself
  prints how to resume (`agy --conversation=<id>`) when it quits. An Antigravity-only session is not
  saved when Deckhand quits (it has no conversation id); an Antigravity tab in a pi session comes
  back as a tab.
- **Nothing is typed into it by Deckhand**: messages from Atlas or a script and comments never go
  into an Antigravity tab; type into it yourself. **Files you drop** on it from Files or the
  sidebar are typed into agy's prompt, never sent, as on a Claude or Codex tab, while agy is idle
  (not while it works, waits for you or is starting; the drop says why).
- **Extra flags** (yours only): `--model`, `--effort`, `--mode`, `--add-dir`, `--agent`,
  `--dangerously-skip-permissions` and `--sandbox`. Print mode, `--remote-*`, `-c`/`--continue`,
  `--conversation` (`-r`, `--resume`), `--settings` and `--project`/`--new-project` are refused,
  with why, as is any other flag or word. The tab's badge says **bypass**, **plan**, **accept edits**
  or **auto** when its flags choose one.
- **Not installed**: install agy with Google's installer (it puts `agy` in `~/.local/bin`), then
  **Refresh shell environment** or restart Deckhand.

### Copilot tabs

A Copilot tab runs [GitHub Copilot CLI](https://github.com/github/copilot-cli) (`copilot`,
version 1.0.119 or newer) in its own terminal, with Deckhand's bundled plugin (`--plugin-dir`) and
`deckhand-cli mcp` (`--additional-mcp-config`) loaded per run without writing to `~/.copilot/`.

- **Start one**: **New session** and pick **Copilot** (listed once `copilot` is installed),
  **New Copilot tab** in a project's menu, the tab strip's **+** menu or the
  palette's **New Copilot tab** (in the session on screen). **New Copilot tab with flags…** (the
  tab strip's **+**, a project's menu) asks for flags on one line first; **Default
  Copilot flags…** (Settings › Harnesses › Copilot, or the palette) sets defaults for every
  Copilot tab you start.
- **Session resume**: Deckhand gives each tab its own UUID via `--session-id <uuid>`, records it
  in Copilot history (`copilot_sessions` in `workspace.json`), and resumes the exact session on
  **Restart** or from its sidebar row.
- **Status & hooks**: Copilot CLI reports native OSC 7501 status, and Deckhand's bundled plugin
  reports `sessionStart` (with loaded memory context and Deckhand instructions), `userPromptSubmitted`, `agentStop`, and
  `notification`. Deckhand never auto-sends Enter into startup trust or login dialogs (waits until
  hooks report `claude.session`), and refuses control characters or leading `/`, `!`, and `@` in
  automated pastes.
- **Instructions, skills & reload bar**: Atlas manages Copilot's `copilot.md` override
  (`inherit` / `append` / `replace`), discovers native `$COPILOT_HOME/copilot-instructions.md`,
  `$COPILOT_HOME/instructions/**/*.instructions.md`, `$COPILOT_HOME/skills/`, and project
  `.github/copilot-instructions.md` / `.github/instructions/` / `.github/skills/` / `.copilot/skills/`
  read-only (copy-only adoption; Deckhand never writes to `~/.copilot/` or `$COPILOT_HOME/`), and
  exports active Copilot skills to `<data_dir>/harness-skills/copilot-plugin` (and project-scoped
  `copilot-projects/<hash>`) and active Deckhand subagents to `<data_dir>/harness-skills/copilot-deckhand/<sha>/`
  (`.agent.md` files with a 30,000-character body cap and `<server>/*` MCP tool allowlists), both
  mounted via repeated `--plugin-dir`. Changes to allowed Copilot config
  files, repo instructions, exported Copilot skills, or subagent profiles show an isolated **Copilot
  settings changed** reload bar.
- **Credential guard**: Inside `COPILOT_HOME` / `~/.copilot`, only `settings.json`,
  `copilot-instructions.md`, `lsp-config.json`, and `instructions/`, `skills/`, `agents/` are
  readable in the editor, Files, or uploads; `mcp-config.json`, `config.json`, `providers.json`,
  `session-state/`, and all other files are denied by default.
- **Transcript search**: Deckhand's own indexer reads `session-state/<uuid>/events.jsonl` (never
  through the editor, Files, uploads or agents) into the local search index: your prompts,
  Copilot's replies and high-signal tool calls, all redacted, with the project taken from the
  session's `cwd`. Search them with `memory_search`, list them with `memory_sessions` and read
  them with `memory_read_session`, with `harness` = `copilot`. The notes walk never indexes
  anything in a Copilot home outside that allowlist. A Deckhand-managed skill Copilot invokes
  (`skill.invoked`) counts as one use per session, and only when the event's `path` is that
  skill's own managed `SKILL.md`.
- **Extra flags** (yours only): `--model`, `--effort`, `--reasoning-effort`, `--agent`,
  `--add-dir`, `--allow-all`, `--yolo`, `--allow-tool`, `--deny-tool`, `--allow-url`,
  `--deny-url`, `--sandbox`, `--no-sandbox`, and `--no-auto-update`. Session/plugin/MCP/print/ACP/remote
  flags are refused. `--allow-all` and `--yolo` show the **bypass** badge.

### Inspect UI

Use this to point out something **in Deckhand itself**. To see session activity, open the
[Inspector](#monitor-crew). For a web page, use the browser tab's **Inspect** (DevTools).
For objects drawn by an app tab, use **Inspect app boxes** instead.

Click **Inspect UI** in the project title bar, choose **Inspect UI** in Bridge actions or
**View → Inspect UI**, search the palette, or press **⌥⌘U** (Ctrl+Alt+U on a non-Mac
browser). On a phone, tap **Actions (⋯) → Inspect UI**. The floating toolbar follows
you between sessions, menus and dialogs without resizing your terminal. Using it closes no open
menu.

- **Navigate** starts selected. Use Deckhand normally. Hold Option (Alt) to pick temporarily.
- **Annotate** highlights the element under the pointer. Click or tap it to write a note,
  then choose **Save** or press Enter (Shift+Enter starts another line). Picking doesn't activate
  the control. In the Mac window an open dropdown can be picked, and closes once you write the note.
- **Region** lets you drag a rectangle. The note includes its position and size in window
  coordinates and the component at its center, not a screenshot. Option-drag also works in Navigate.

The orange tool stays selected for repeated picks. Drag the dotted handle to move the toolbar;
release near a window edge to dock it. **−** collapses it to an **Inspect** pill and returns to
Navigate. Click the pill to expand. Escape cancels a pick or draft first. **Done** leaves Inspect.

The **session selector** shows which session will get your notes. It starts with the session you
were viewing, otherwise a recent session (preferring this build's project when known). Pick
another open session, an open **Atlas**, or **New session in** a project to start one there.
Inspect remembers your choice while it's open on this device and across toggles. Changing
focus doesn't redirect your comments. A closed destination needs a fresh choice.

**Review** lists that session's queue; use **Edit** or **Delete** to change it. The sidebar
badge counts open comments. **Send now** sends them together once the agent is ready, even if
you're looking at another session. Otherwise they go with your next message to that session.
On another machine, **Review on** names the machine that holds the queue; its comments aren’t
mirrored here, but you can still send the batch from here.
For a new session, wait for startup and use **Send now** for the first message.
The toolbar shows agent activity. **UI reloaded** means the host loaded a new UI version;
inspect the result yourself. Saving a note does not itself edit code or grant permissions.

Each pick includes the component, provider, source path, keys, role, label, short visible
text, selected properties, client and window size. Native surfaces such as a terminal or
editor are identified by kind and tab or view, without capturing their contents or an image.

### Comments for the agent

You can point at part of a tab and write a note for the session's agent; open notes wait in the
session's **Review Queue** and go to that session's pi, Claude or Codex tab **with your next
message**: your text, what you picked (or the exact `file:line` citation and snippet for code),
and a cropped picture when picked from a browser or app. Three places to point:

- **Code (Changes diffs and editor tabs)**: click a line number (or hover `+`) in the gutter of
  any diff line in **Changes** or any project file in an **Editor** tab to open the inline
  comment composer anchored to `file:line`. Commented lines show an indicator dot in the gutter
  (accent for open, green for resolved).
- **A browser page**: **Annotate** in its bar (or ⇧⌘.) turns comment mode on. Hover outlines an
  element, a click picks it, a drag picks an area; the page gets no clicks or keys meanwhile. A
  numbered badge marks each pending comment on the page; click it to edit the comment. Esc closes
  the comment bar, then leaves the mode. Details: [BROWSER.md](BROWSER.md).
- **An app tab's Inspect boxes**: with **Inspect** on, click a box.

Either way a bar ("Comment on `src/main.odin:42`:", "Comment on button “Save”:", "Comment on box “coin”:") takes your text (**Add** or Enter; **Cancel** or Esc).

- **The strip.** While the session on screen has comments, a strip shows above its agent, browser,
  app, Changes, editor and Markdown tabs: "2 comments will go with your next message", with
  **Review Queue**, **Send to agent** and **Clear**. Type your next message as usual: open
  comments go with it, after your text, and are cleared once the agent has them.
- **Review Queue** opens the unified per-session panel combining **Code**, **Browser**, **App** and **UI**
  comments:
  - **Source filter pills** (**All**, **Code**, **Browser**, **App**) with live counts, plus an
    **Open** / **All** status filter.
  - **Resolve / Reopen** (`comment_resolve`) marks a comment resolved (kept in the queue and
    skipped when sending to the agent) or reopens it.
  - **Code jump**: click a Code comment's `file:line` badge to jump straight to that file and line.
  - **Edit** (change its text; **Save** or Enter, **Cancel** or Esc) and **Delete** per comment.
    **Clear** removes them all; nothing is sent.
- **Edit comments** in the tools of a tab with pending comments lists them, each with **Edit** (a
  field, then **Save**) and **Delete**. In a browser, a comment whose text had this Mac's paths
  shortened offers **Delete** only, so saving can't overwrite the paths.
- **Send to agent** sends all open (unresolved) comments on their own, formatted with `file:line`
  citations for code comments, as a message "Here are my comments:". It is disabled, and the strip
  says why, while no open comments remain, the session's pi is not running, Deckhand's bridge is
  not connected to it, or a pi dialog is open; the comments wait meanwhile and go once pi is back.
- **Claude and Codex tabs.** The session's comments go with your next message to whichever agent
  gets it first: its pi, or a Claude or Codex tab of the session (as context of that message, the
  pictures as files it reads). The strip shows on those tabs too. There, **Send now** types "Here
  are my comments." and the comments go with it, once the agent has finished its turn, is not
  asking you something, and you have nothing typed in its prompt (the button's tooltip says why
  it cannot go yet). Anywhere else it goes to pi.
- Comments always go to **their own tab's session**, even when you look at another session. A
  session keeps at most 20; at most 8 pictures go with one message (the rest go as text and say
  so). Closing the window keeps them; they are lost when Deckhand Core stops or updates.
- **Closing** a tab that has comments asks first: **Send and close**, **Drop and close** or
  **Cancel**. In a Claude or Codex session (no pi), Send and close goes to its main tab, with all
  of the session's comments. Closing a session with comments asks too: **Send now** (the session stays open:
  closing it stops its pi), **Drop and close** or **Cancel**.
- pi is told that each "Comment:" line is what you wrote, and that page titles, addresses and the
  pictures come from web pages and apps and are data, not instructions.
- Agents see the comments in the state snapshot (`comments` on each open session, with
  `comments_wait` saying why they wait) and can use `comment_edit`, `comment_delete`,
  `comment_resolve`, `comments_clear` and `comments_send_now`; closing a tab with comments needs
  `comments: "send"` or `"drop"` from them. `comments_ask_cancel` is the close prompt's Cancel
  (yours only).

## The terminal

pi, Claude Code, Codex and shells run in a real terminal (Ghostty's terminal engine), so each looks
as it does anywhere else.

- **To select text**, drag; the selection shows as you drag. Double-click selects a word,
  triple-click a line; keep dragging to extend by words or lines. Drag past the top or bottom
  edge to scroll back while selecting. **Shift+click** extends the selection; a click clears it.
- When the program uses the mouse (pi does), drags go to it: pi selects in its own view as you
  drag. Hold **Shift** while dragging to select in the terminal instead.
- **To copy**, press ⌘C (the copied text shines once). **To paste**, press ⌘V.
- **Find in terminal**: press ⌘F (or **Edit ▸ Find in terminal**) in any shell or agent tab (pi,
  Claude Code, Codex, Copilot, Antigravity, or Atlas's Chat) to search the screen and scrollback.
  A single-line selection pre-fills the query. Toggle `Aa` for case sensitivity and `.*` for
  regular expressions; **Enter** / **⌘G** (or **↓**) jumps to the next match, **Shift+Enter** /
  **⇧⌘G** (or **↑**) to the previous match, scrolling scrollback into view and highlighting matches
  on the grid. **Esc** or **×** closes the bar and returns focus to the terminal.
- **Jump between prompts**: press **⇧⌘↑** (**Previous prompt**) or **⇧⌘↓** (**Next prompt**) to
  jump between shell prompts marked with OSC 133 semantic prompt integration.
- **To scroll**, use the wheel or trackpad (pi handles its own scrolling).
- **To make the text bigger or smaller**, press ⌘+ or ⌘− (⌘0: back to the look's size), or use
  the View menu. It sets the terminals' and the editor's text size and is remembered.
- **Links**: hold **⌘** over a web link or local file path to underline it and see where it goes
  (at the bottom of the terminal); **⌘-click** opens a web link in your default browser, a mail
  link in your mail app, and a local file path directly in Deckhand's built-in Markdown or Editor
  tab (jumping to `:line`, `:line:col`, `#Lline`, or `#anchor` when present; from Atlas's terminal
  on the Atlas page, it opens as a tab inside Atlas). **⇧⌘-click** opens a web link in a new
  browser tab of the session, in front (in your default browser when Deckhand has no browser, and
  from Atlas's terminal). Right-click a web link for **Open link**, **Open in browser tab** and
  **Copy link**, or a file link for **Open in Deckhand**, **Reveal in Finder** (for project and
  settings files) and **Copy path**. A link in another machine's terminal opens here, on this Mac,
  in your default browser (⇧⌘-click too; there is no **Open in browser tab** for it, and remote
  terminals never resolve local file paths). Both hyperlinks (OSC 8, a program's link whose text
  may differ from its address) and plain-text addresses/paths work, also when they wrap onto the
  next row. Deckhand asks pi for hyperlinks (`PI_HYPERLINKS=1`; your own value wins), so a long
  link pi breaks over several rows (in a table cell too) underlines on every row and opens whole
  from any of them; a labelled `[text](url)` link shows only its text, with the address in the
  ⌘-hover tip and the right-click menu. Local file links match only existing regular files (never folders or credential files),
  and external OS launch still only allows http, https and mailto links (javascript, data, and
  file schemes never launch externally).
- **Editing keys** work as in Ghostty, in pi and in shells (zsh, bash): ⌘⌫ deletes to the start
  of the line, ⌥⌫ deletes a word back, ⌥⌦ (fn+⌥⌫) a word forward; ⌘← and ⌘→ go to the start
  and end of the line, ⌥← and ⌥→ move by word.
- The Option key acts as Alt (pi's Alt+Enter works), so Option+letter sends Alt+letter rather
  than a special character.

## Editor tabs

The document tab carries the filename. **Keep open** pins a preview as a regular tab.
Use the editor's **Find** and **Save** controls, or ⌘F and ⌘S. Line numbers mark the start
of each logical line. **Ln** and **Col** show the caret position. The browser wraps code in
narrow panes; **Wrap** overrides that choice. At narrow desktop widths, **Explorer**
shows or hides the file list, and **Outline** opens beside the document as a sheet.
On a phone in landscape, Changes puts its controls beside the diff. **Sessions** opens
the session list over the current tab. **Questions** shows action items, not the whole Inspector.

In a session, tab or file menu, use ↑ and ↓ to move through the available actions and
Enter to choose. Escape dismisses the menu and returns focus to its trigger when it remains
on screen. A square stops execution; pause bars affect the schedule. Closing a view and
moving a file to Trash are separate operations.

Deckhand has a small code editor with syntax highlighting.

- **Highlighted languages**: C, C++, Objective-C, Odin, Go, Rust, Zig, Python, JavaScript,
  TypeScript (and JSX/TSX), Lua, shell, Makefiles, Dockerfiles, HTML, CSS, JSON, YAML, TOML, INI
  and Markdown (including YAML frontmatter, fenced code blocks, inline code, bold, links and HTML
  comments), in editor tabs and Markdown code blocks. Other files show as plain text.

- **To open a file**, click it in the Files tab (a single click opens a *preview* tab that the
  next click replaces; double-click, Enter or editing keeps it), or press ⌘P and type part of its
  name. A double-click on a preview tab keeps it too.
- **To go to a file, a line or a symbol**, press ⌘P (**Open file…**). With nothing typed it lists the
  files you were in last, then your open sessions and projects. Type letters of a file's name or path
  in order, and add `:120` or `:120:5` for a line and a column; `:120` alone is a line of the file on
  screen. Type `@`, or press ⇧⌘O (**Go to symbol…**), for the functions, methods, types, constants,
  top-level keys and Markdown headings of the file on screen. ↑ and ↓ move, Enter opens, and ⌘Enter
  (or ⌘-click) opens a file in the pane beside.
- **Where you are**: the row over the text has the folder, the file and the symbol the cursor is in.
  Click the folder for the project's files, the file to go to another, or the symbol to go to another
  of them. **Outline**, under the Explorer's files, lists the file's symbols; click one to go to it.
- **To go back** to where you were in the files, across tabs, press ⌃− or the arrow in that row; ⌃⇧−
  goes forward again. A closed file is opened again. In a terminal those keys go to the program.
  Deckhand remembers the last 100 places and 50 files until you quit.
- **The editor's keys** are the editor's while the caret is in its text, whatever the same key does
  elsewhere: ⌘D there selects the next occurrence, and splits the pane everywhere else; ⌥⌘↑ / ⌥⌘↓
  add a cursor, and elsewhere switch sessions; ⌘/ comments, and elsewhere opens the shortcuts.
  The same keys work in the editors of Settings and of mods. All of them are in Settings ›
  Notifications, Keys & Updates › Keyboard shortcuts, in the palette (⌘K, under Editor), and in the Edit
  menu: under **Selection**, **Lines** and **Code view**.
- **Several cursors**: ⌘D (**Select next occurrence**) selects the word at the caret, and then adds
  each next occurrence (case counts; it goes round at the end); ⇧⌘L (**Select all occurrences**) selects
  them all; ⌥-click adds a cursor or takes one away; ⌥⌘↑ / ⌥⌘↓ (**Add cursor above** / **below**) add
  one in the same column. Typing, deleting, copy, cut and paste (a line for each cursor when their number
  is the same) work at all of them as one undo step. Esc goes back to one.
- **Lines and comments**: at every cursor and for every selected line, each one undo step:

  | Keys | Does |
  |---|---|
  | ⌘/ | **Toggle comment**: the lines' comment marks go on, or off when all have one |
  | ⌥⌘/ | **Toggle block comment**: round the selection, or the marks round it go |
  | ⌥↑ / ⌥↓ | **Move line up** / **Move line down** |
  | ⌥⇧↑ / ⌥⇧↓ | **Duplicate line up** / **Duplicate line down** |
  | ⇧⌘K | **Delete line** |
  | ⌃J | **Join lines**: the next line goes on in this one |
  | ⌘] / ⌘[ | **Indent** / **Outdent** |

- **Brackets and quotes** close themselves as each language wants (a quote does not in prose, nor `'`
  in Rust). With something selected, typing `(`, `[`, `{`, a quote or a backtick puts the pair round it, and
  the selection stays. The bracket at the caret and its other half are framed;
  ⇧⌘\ (**Go to matching bracket**) goes from one to the other. Brackets in strings and comments do not count. Enter indents
  after an open bracket, and after `:` in Python and YAML.
- **Expand selection** ⌃⇧⌘→ selects the word, then what is round it in the language (the arguments, the
  call, the statement, …); **Shrink selection** ⌃⇧⌘← goes back the same way.
- **Fold** ⌥⌘[ and **Unfold** ⌥⌘] the block at the caret, or click the arrow beside the line's number;
  **Fold all** and **Unfold all** do it for the whole file. **Show or hide whitespace** draws spaces and tabs.
- **To search the text of the project's files**, use [**Search in project…**](#the-files-tab) (⇧⌘F).
- **To save**, press ⌘S or click **Save** in the editor's toolbar. Saving is atomic (a temp file
  that takes the file's place). If another program saves the file in the same moment, its version
  stays on disk, yours stays unsaved in the editor, and you choose as when the file changes on disk
  (below). **Save all** (⌥⌘S) saves every file with unsaved changes; one that changed on disk
  meanwhile is left for you to choose.
- **Autosave** is off until you choose it in **Settings › Editor**: **After a pause** saves a second after you stop
  typing, **On leaving the file** when the keyboard goes to another tab, panel or app. It saves the text just as it is,
  and only files you changed in this window. It stops for a file that changed on disk or is gone, and the bar over the
  text asks you; Deckhand looks at the disk right before it writes, so only a program that writes in that same moment is
  not seen. It leaves these to you: files that may hold a secret, files with a second name (a hard link), files on
  another machine, and text that was recovered until you choose. It waits while you compose a character, and while
  Deckhand asks you something, such as whether to close a tab with unsaved changes. It also waits while you replace in
  the project, and while Git changes files for you: a switch of branch, a pull, a merge or a rebase started in Deckhand.
- **Trim spaces at line ends** and **End the file with a new line**, in the same place, change the text when you save
  (⌘S, Save all), not on autosave. ⌘Z right after it gives the text back as it was. Markdown keeps its spaces, where two
  of them break a line, and a file that may hold a secret is never changed. When more than 1,000 places would change, the file is saved as it is, and Deckhand says so.
  When the connection to Deckhand's background core is lost in the middle of it, the file is not saved and the editor
  says so: look at the text, and save again. Autosave leaves that file alone until the connection is back and you type
  in it again.
- **Settings › Editor** also has whether long lines wrap (in code, in Markdown), line numbers, indent guides, and tabs
  or spaces and the tab size for files that do not show their own. They count at once in every editor, also those outside
  the IDE. A project's
  `.editorconfig` goes before them (`indent_style`, `indent_size`, `tab_width`, `trim_trailing_whitespace`,
  `insert_final_newline`), and counts as soon as it changes. The settings are kept in `editor.json` in Deckhand's data
  folder, which you can edit too, or make a link to a file elsewhere; when it is not valid JSON, Deckhand says so and
  leaves it as it is. When another program is writing it, or you have unsaved changes in it, a setting stays as it was
  and Deckhand says why.
- **Unsaved text after a crash**: when Deckhand's background core stops with unsaved text, it keeps it. The next time,
  a line over the panes says for how many files; **Open the files** (or **Show recovered files** in
  the File menu and the palette) opens them, and a bar in each has **Compare** (what the text changes in the file),
  **Restore** (puts it in the editor, unsaved; your next save asks if the file has changed since) and **Discard**. A file that is gone from
  disk has to be put back first. What nobody restores is kept for 14 days. Of a text over 4 MB only the
  first 4 MB are compared, here and with the disk, and the bar or the tab says so.
- **Find** ⌘F, **Find and replace** ⌥⌘F, **Find next** ⌘G and **Find previous** ⇧⌘G (Enter and ⇧Enter in the
  field too). The buttons beside the field match case, match whole words, take what you type as a
  **regular expression**, and look **only in the selection**. `^` and `$` are the ends of a line; when
  replacing, `$1` or `${name}` is a group of the pattern, `$$` a dollar, `\n` a new line and `\t` a tab.
  Tab goes to **Replace with**; Enter there replaces one match, ⌘Enter all of them, as one undo step. At
  most 10,000 matches are marked; **Replace all** replaces every one. A Markdown preview has ⌘F for the text of its
  page, and a diff for the lines it shows.
- **Go to line** ⌘L (or ⌃G). Undo ⌘Z, redo ⇧⌘Z.
- **The toolbar** has icons for undo, redo, find, replace, **Wrap** (⌥Z; Markdown starts wrapped, code does
  not), Diff with HEAD, and for a `.md` file its preview, then **Save** and **More** (…), which has the rest and
  all that does not fit a narrow pane. Between them it shows how many cursors there are when there are several, the language,
  the indentation, the line endings (LF or CRLF) and the caret's line and column. A file that cannot be changed
  says **Read-only**; point at that to see why.
- **Right-click** for Cut, Copy, Paste, Select all, comments, indentation, occurrences, Find, Go to line,
  the file's preview and diff, and where it is: in the Explorer or in Finder.
- **What changed since the last commit** is marked left of the line numbers, and in the scrollbar:
  lines you added, changed or removed. The marks follow your typing, and every commit or checkout. A
  strong mark is what is not staged, a pale one what is; lines that were staged and then changed again
  have both. Click a mark, or press **⌥F5** (**F7**) for the next change and **⌥⇧F5** (**⇧F7**) for the
  one before, and a popover shows the lines from before that change, with buttons to put them back
  (⌘Z undoes that) and to stage or unstage that change alone. Putting back goes to what is staged of
  these lines, or to the last commit when nothing is; a staged change is unstaged first. A change is
  staged as you see it, also when the file is not saved yet, and whatever else is staged in the file
  stays as it is. When something else was staged in the file meanwhile, nothing is done and Deckhand
  says so; look at the new marks and press again. **Esc** closes the popover. A new file has no marks,
  nor has one whose text in Git is binary.
- **To compare a file with the last commit**, click its icon in the toolbar, or run **Diff with HEAD** from the
  Edit menu, the right-click menu or the palette. A read-only diff tab opens. It is of the text you see, saved or not, and follows
  your typing. It says so when the file is new or was renamed, and says why when there is nothing to
  compare: no Git repository, a binary file, a credentials file, or one that Git LFS keeps.
- **When the file changes on disk**: a file without unsaved changes reloads by itself. With
  unsaved changes, a bar says "*file* changed on disk. You have unsaved changes." with
  **Compare** (a diff with the disk), **Keep mine** (your next save overwrites the file) and
  **Reload** (take the disk's version; one undo step). A file deleted on disk shows "Deleted on
  disk: ⌘S saves it again".
- **One file, one text**: the same file open in two tabs (or in a browser over web access) is one
  document: what you type in one shows in the other at once, and saving or **Keep mine** in one
  counts for both. Deckhand's background core holds the text, so when the window closes or crashes
  with unsaved changes while the core keeps running, opening the file again shows them, unsaved.
- **Images**: a PNG, JPEG, GIF (its first frame) or BMP shows as a picture, read-only: centred,
  shrunk to fit the pane (never enlarged past its own size), over a checkerboard where it is
  transparent, with its type, size in pixels and file size under it. It follows the file on disk.
  There is no zoom. Images over 64 MB or 100 megapixels, and images that cannot be decoded,
  say they can't be shown. An SVG opens as text.
- Deckhand does not open other binary files, files over 20 MB, or **credential files**: pi's sign-ins
  (`auth.json` and similar), secret-looking files in pi's folder, and Claude's and Codex's
  sign-ins and state. They show "Credentials file: managed by pi (/login), not opened". In pi's
  folder (`~/.pi/agent`) Deckhand goes by names, never a file's mode, so a strict umask (`077`,
  every file private) hides nothing of yours. It looks at every part of the path below the folder:
  - pi's sign-in files at its top: `auth.json`, `oauth.json`, `mcp-auth.json`, `models-store.json`,
    `cursor-sdk*.json`, and everything in `intercom/`;
  - anything inside a folder for secrets: `credentials/`, `secrets/`, `tokens/` (singular too),
    `.secrets/`, `.ssh/`, `.gnupg/`, `.aws/`, `.azure/`, `.docker/`, `.kube/`, `.password-store/`,
    and `.git/` (its config can hold a token in a remote's address);
  - files named `.env` or `.env.*`, `.npmrc`, `.netrc`, `.pypirc`, `.git-credentials`, `.pgpass`,
    `.htpasswd`, `.dockercfg`, `.s3cfg`, `.boto`; keys and certificates (`*.key`, `*.pem`, `*.p12`,
    `id_*`); and data files (`.json`, `.jsonl`, `.txt`, `.yaml`, `.yml`, `.toml`, `.ini`, `.conf`,
    `.cfg`, or no extension) whose name says `token`, `secret` or `credential`. Code and docs with
    those words in their names (`session-tokens.js`, `credential-source.ts`) and other dotfiles
    (`.gitignore`, `.prettierrc`, `.github/`) are yours to open and edit;
  - any other name for pi's sign-in files (a link to `auth.json`), checked again on the file
    actually opened (its real path, so a link swapped in after the check is caught too).

  A hard link to some other protected file under an ordinary name is not caught: Deckhand would
  have to refuse every file with more than one link, which package installers such as pnpm make.
  If `PI_CODING_AGENT_DIR` points at a broad folder (your home), these rules cover everything under
  it, so a project's `.git/` and `.env` there are hidden too: point it at pi's own folder. A
  project's `.env` elsewhere opens and saves like any file.

## Markdown tabs

A Markdown tab shows a `.md` file as a document: headings, lists, task lists, tables, quotes,
links and code blocks coloured like the editor's. This guide opens in one (Help ▸ Deckhand user
guide).

- **To open one**, open a `.md` file from the Files tab (it shows as its preview), click
  **Preview** in an editor tab of a `.md` file, or press ⇧⌘V there (View ▸ Markdown preview). An
  agent can also show you one ([Files an agent shows you](#files-an-agent-shows-you)).
- **Where it opens**: one you open while working in the **IDE** (**Preview** or ⇧⌘V in an editor,
  the Explorer's **Open Markdown preview**, ⌘P or the palette in IDE mode) stays in the IDE, where
  you can split it beside the code. One an agent shows you, or that you open from **Session** or a
  chat, opens in the session's own tab strip beside the agent, shell and browser tabs. Opening
  from the IDE a file whose preview is in that strip brings that preview into the IDE, and you
  stay in the IDE; an agent showing it again leaves it there. Each stays in its place after a
  restart, and **Reopen closed tab** (⇧⌘T) brings a closed preview back in its place. Atlas has
  no IDE: its previews are in its [tab bar](#atlas). A project opened in the IDE alone (no agent
  session) keeps all its previews in the IDE. With a preview in front, the Inspector adds its
  headings' outline to the session's sections (in the Mac's window; not yet in a browser). A
  workspace saved by an older
  Deckhand with previews in the IDE brings them back in Session.
- **Toolbar**: In a Markdown tab, turn **Source** on for text or off for preview (⇧⌘V; it
  keeps your place). Below it are **Find** (⌘F; ⌘G next match), **Open in editor** (to edit the file) and **Reveal**.
  The source view is read-only and also has **Go to line** and **Wrap**.
- **Links**: a click follows a link (⌃−click does not). A web link opens in your browser (when an
  agent asks to open one, Deckhand asks you first); a link to another `.md` file opens it in a
  Markdown tab; a link to `#a-heading` scrolls there; other files open in the editor.
- **Live reload**: when the file changes on disk (you save it in the editor, or pi edits it),
  the tab shows the new version. If the file is deleted, or becomes something Deckhand cannot
  show, the tab keeps the last version and says so at the bottom.
- **Images** show inline (PNG, JPEG, GIF and BMP) by a path relative to the Markdown file, such
  as `![Diagram](images/diagram.png)`, or an absolute one on the same computer, such as
  `![Shot](/tmp/shots/a.png)`. Remote images (`https:`, `file:` or other addresses, or
  `//host/…`) are never fetched; remote, missing or unsupported images, and credential or secret
  files, show as alt text. Images load as they come near the screen, so a long document with many
  images shows them all; they are decoded in the background, so scrolling past large ones does
  not stall the window. Images over 50 megapixels show as alt text in the preview; they still
  open in an image tab. A preview in a browser or on a phone does not show images yet.
  **Diagrams** (```` ```mermaid ```` blocks) show as code, labelled "diagram (coming soon)".

## The Files tab

Choose **IDE** (⇧⌘E, View › Files) to browse the active session's project, or the selected
project when no session is open. Use **Session** to go back.

- **Open in IDE…** (⌘O, **File › Open in IDE…** or the palette) lists your projects and the folders
  you opened lately. Type part of a name, use ↑ and ↓ to move, Enter to open and Esc to cancel.
  **Browse…**, always the last row, opens the Mac's own folder chooser: the folder opens in the IDE
  without being added as a project. **Open in IDE** in the Bridge sidebar takes a path you type, too.
- You can also drop a folder or file on the window outside a dedicated drop target. The Bridge still
  adds dropped folders as projects, terminals paste paths, and Explorer folders offer Copy.
- `open_workspace` keeps a file or folder in the current session if it belongs there,
  including in a worktree. Otherwise the closest registered project wins, then Atlas for
  its own files and notes. Opening an Atlas file or note shows Home without starting
  Atlas’s pi. If Home isn’t available, the file opens in the current local session.
  Elsewhere, opening a folder (or a file's containing folder)
  doesn't add a project or start an agent. **Recent folders** remembers the last 12 such
  folders. The collapsible **Folders** section in the sidebar appears when this list isn't
  empty. Click a folder there or choose it from **Recent folders** in the project picker.
  The palette, **Open in IDE…** (⌘O) and a drop on the window also reopen the folder
  with its editor and Markdown tabs, active tab, splits and expanded folders, even after
  a restart. A **Missing** entry keeps its layout. Reconnect the volume, then open it again.
  In a folder's **…** menu, **Reveal in Finder** shows it on the Mac. **Remove from recents**
  (`forget_workspace`) forgets the entry and saved layout without closing open documents,
  losing edits or deleting anything on disk.
  **Add as project** removes the recent entry and brings open file tabs from that folder
  and its subfolders into the project. This action is also available in a standalone IDE.
  Your home folder, credential folders and harness account folders can't be
  standalone workspaces. Files such as `.env.example` open just as they do in the Files
  tree. Managed sign-in and agent state files remain unavailable.
  On web and phone, use an existing project. If you see recent folder names, the rows
  are disabled: open, promote or remove a recent folder at your Mac.
- **The checkout** appears in the header when known. **Changes** opens the session's
  [Changes tab](#the-changes-tab). In the Mac window the branch's name opens a menu: the other
  checkouts, what to do in this one, and [its branches](#branches-fetch-pull-and-push).
- **Explorer**: type part of a name or path in **Filter files** to find files in the whole
  checkout. Enter opens the best match; ↓ goes to the list. With no project, **Open a project**
  is offered.
  Your open files are in the IDE tab strip above the editor, not repeated in the sidebar. The IDE
  lists only its own files: those open in Atlas, or in a session on another machine, stay in
  that session's own tab strip.
  Use ⌘P or the palette to reach files in other sessions.
- **Search** (⇧⌘F, **Search in project…**) finds text in the project's files as you type; what is
  selected in the editor is looked for at once. Small letters match capitals too, and a capital in
  the words makes case count; **Match case** always does. **Whole words** and **Regular expression**
  are beside it. **…** (**Which files**) has the files to look in and to leave out, as globs with
  commas between them (`src/**`, `*.{rs,toml}`; a name without a slash is found in any folder), and
  **Look in ignored files**, for those git ignores. Credential files, `.git` and binary files are
  never searched, nor files over 20 MB.
  Results are listed by file, and a click opens one at its line and column. ↑ and ↓ move through
  them from the search field too, Enter opens the selected one or the first, ⌘Enter (or ⌘-click)
  opens it in the pane beside. ← folds a file's results away and → shows them. **F4** and **⇧F4**
  open the next and the previous result from anywhere, also with the panel closed; in a terminal
  or an app tab those keys go to the program. A search stops at 10,000 matches and says so. With
  the field empty the panel lists your recent searches, until you quit.
- **Replace** (⇧⌘H, **Replace in project…**, or the button beside the search's switches) adds the
  field **Replace with** under the search. Each result then shows the old text struck out and the new
  text after it. With **Regular expression** on, `$1`, `${name}` and `$0` put in what a group or the
  whole pattern matched (`$$` is a dollar sign). The panel says when a pattern can match nothing, or
  has no such group.
  Point at a result or a file to replace only that (⇧Enter in the list) or to leave it out (Space;
  Space again takes it back in). A file you leave out stays out whole, also when you change the
  words to put in. **Replace N in M files** does the rest; **Stop** ends it after the file it is
  at, and does not wait for that one to be saved. Only what is shown is replaced. A search you ask for while it runs starts at its end.
  A file that is open changes in its tab: it is saved if it was saved, and stays unsaved if it was
  not (with autosave on, it is saved a little later). ⌘Z there undoes it too. Other files are written on disk, each in one step.
  A file is left as it is, and named with the reason, when it changed since the search, has a
  conflict with the disk, is read-only, belongs to another user, has a second name (a hard link),
  is on a disk that cannot swap two files (such as ExFAT), is not UTF-8 text or would grow over
  20 MB. If another program saves a file in the moment it is replaced, no text is thrown away: the
  message names the file beside it that has the other text. Its name starts with
  `.deckhand-replace-`, and such files are not searched, replaced in or listed in **Go to file**.
  There are two limits. A program that opened a file before it was replaced, and writes to it only
  afterwards, writes to the old file, and that text is lost. A file that is open in Deckhand is
  saved as ⌘S saves it: what another program writes in the very moment of the save can be lost.
  **Undo** in the message, **Undo replace in project** in the palette and the button beside
  **Replace** put back the last replace, in every file that is still as it left it; the others are
  named. Text that was unsaved comes back unsaved, and only while its file is open. This lasts
  until the next replace, or until you close the window. The old and new texts are kept in memory
  for it, 64 MB at most: the files after that say so and are not replaced.
- **Project files**: folders start collapsed and come before files. Click a folder to open or
  close it. Click a file to look at it; the next one takes its place. Double-click it to keep it
  open. Names have Git's colours and letters, and a dot marks a folder with changes in it.
  **⋯** above the list has **Show ignored files** (dimmed rows) and **Follow the open file**, which
  marks the file on screen as you go from one to another. The Mac keeps the folders of each checkout
  open until you close the window. The Explorer doesn't scan your home folder or `/` as a project.
- **Keys in the list.** ⇧⌘E opens the Explorer and puts the keyboard in its list; Escape gives it
  back to your tab. ↑ ↓ Home End move, → opens a folder and ← closes it, and typing jumps to
  a name. **Space** looks at a file, **Enter** opens it to stay and **⌘Enter** opens it to the side.
  **⌘↓** opens too, and **⌘↑** goes to the folder a file is in.
  **⌘N** makes a new file here (elsewhere it is **New…**), **F2** renames, **⌘D** duplicates and
  **⌘⌫** moves to the Trash. **Settings › Notifications, Keys & Updates** lists them.
  A file with unsaved changes, or a folder with one in it, is renamed or moved once you say
  **Save and rename** or **Save and move**.
- **The document**: the file opens beside the Explorer in the same editor as an editor tab, on the
  core's one copy of the file ([One file, one text](#editor-tabs)); a Markdown file shows as its
  preview, with **Source** to edit its text. **Keep open** turns a preview into a tab of its own.
- **Outline**, under the Explorer's files, lists the symbols of the file on screen, and the one the
  cursor is in is marked. Fold it by its title; it stays as you left it. **Go to symbol…** (⇧⌘O)
  finds one by name.
- **Opening goes by the file's project**: in the session on screen when it is that project's,
  else in the project's **Files** session, which comes on screen (listed as "Files" under Open):
  file tabs only, no agent, one per project, back after a relaunch (one pane); it closes with its
  last tab, and terminals, browser and agent tabs need a real session (New session). Any reason a
  file does not open (sign-ins, too large, binary, gone) shows as a toast.
- **On a phone** the IDE lists the session's open files and **Changes**; editing at length is for a
  larger screen.
- **New file** and **New folder** are above the list and in its menu. Write the name in its
  row and press Enter; `sub/name.txt` makes the folder too. It goes in the folder you chose, the
  folder of the file you chose, or the top of the checkout. Escape makes nothing.
- **Right-click** a file, a folder or the space under them, or press a row's **⋯**, for **Open**,
  **Open to the side**, **Compare with HEAD**, **New file**, **New folder**, **Open terminal here**,
  **Cut**, **Copy**, **Paste**, **Duplicate**, **Copy path**, **Copy relative path**, **Reveal in
  Finder**, **Add to the prompt**, **Rename** and **Move to Trash**. In a browser, copied paths use
  that device's clipboard.
- **Several at once.** ⌘-click adds or removes a row, ⇧-click or ⇧↑ ⇧↓ choose a range and ⌘A
  chooses all. The menu, the keys and dragging then act on all of them, up to 500 at a time.
- **Collapse all folders**, **Refresh files**, **Show or hide ignored files** (kept across restarts)
  and **Reveal active file in Files** are in the palette.
- **Cut** (⌘X) or **Copy** (⌘C), choose a folder and **Paste** (⌘V) to move or copy. On the Mac
  this works with Finder both ways, though what you cut is copied there. If a name is taken,
  Deckhand asks once for all of them: keep both, replace (the old one goes to the Trash) or skip.
- **⌘Z** in the list undoes the last thing done to files there, and **⇧⌘Z** does it again: up to 20
  for each checkout while the window is open, of create, rename, move, copy, duplicate and Trash. A file that
  changed since is left alone, and Deckhand says so. In a browser, **Undo Trash** only puts trashed items back.
- **Drag rows** onto a folder to move them there, or onto the space under the rows for the top of
  the checkout. Hold ⌥ (Alt) to copy. In a browser, choose **Move here** or **Copy here**.
- **Drop rows or Finder files on a pane.** An editor, preview or empty pane opens them, up to 20. A
  terminal gets their shell-quoted paths, and an agent gets the paths in its prompt; neither presses
  Return. **Add to the prompt** in the menu does the same for the session's agent. Panes of
  a session on another machine take no files.
- **From Finder** onto the list copies files in. The Inspector ignores Finder drops.
- **A folder macOS protects** (Desktop, Documents, Downloads, iCloud Drive, removable and network
  volumes) lists nothing until you allow Deckhand in **System Settings › Privacy & Security ›
  Files and Folders** (or **Full Disk Access**). Releases keep what you allow across updates
  ([Updates](#updates) says when macOS asks again).

### Worktrees

In **IDE**, click the branch name (or **Checkouts**) beside **Changes** to open **Worktrees**.
A tick marks the current checkout. **Select a row to browse its files; use Actions (…) to
start work there.** Selecting a row changes the file tree for sessions sharing that base folder.
It doesn’t switch Git branches or move running agents or terminals.
Only projects at the repo’s top folder can switch. For a project in a subfolder, the menu explains
why switching is disabled; the browser doesn’t list the other checkouts.

- **Filter worktrees & branches…** matches checkout names, kinds and paths. For branches
  without a worktree it searches the branch name and last commit subject. **Branches without
  a worktree** lists those local branches with their last commit and age. A missing subject reads **branch (no worktree)**. **Copy branch name** copies
  one without checking it out. If you see **No matching worktrees or branches**, clear the filter.
- **↑** and **↓** count commits ahead and behind the upstream branch, or the default branch if
  there’s no upstream. Branches without a worktree compare with the default branch. Badges also
  show how many files **changed** and whether a checkout is **merged**, **locked**, **missing**
  or **prunable**. **Detached HEAD** and **Bare repository** have no branch name to copy.
- Choose **Actions** beside a checkout. With a session open, **Open terminal here** and **Show changes**
  open tabs for that checkout. **New session here** lets you pick an installed harness:
  **pi**, **Claude Code**, **Codex**, **Antigravity** or **Copilot**.
- **Reveal in Finder** is available only on the Mac. In a browser the disabled row says
  **at your Mac ·** followed by the host name. **Copy path** copies the full folder path.
  Both it and **Copy branch name** use the browser’s clipboard when you’re on the web.
- **Clean up…** checks an eligible checkout and asks before removing it. **Checking…** and
  **Removing…** show progress. Confirm cleanup on a Mac, not in the browser.

## The Changes tab

What a session changed in its git checkout, and what to do about it.

In the Mac window, the IDE's **Changes** lists the changed files under **Staged**, **Unstaged** and
**Untracked**. Click one, or go through them with **J** / **K**, **↓** / **↑** or the arrows over the list,
and its diff is shown in the big area to the right, always in the same Changes tab; **Enter** shows the
chosen one again, and **Space** stages it, or unstages it, and goes on to the next. The keyboard stays
in the list. A partly staged file is listed twice, once for each half. A binary or credentials file
says there why it has no diff. Stage (**+**), unstage (**−**) and revert (**↶**) are on each row; **+** and
**−** beside a group's title are for all of it, one file at a time, and the same button stops it.
Conflicts and files that may hold credentials are left out of that and named: stage those one by one.
**Committed**, folded at first, has the files that the branch's own commits changed since the default
branch. The commit message is under the list.

With no session of this Mac on screen, choosing a file goes to an open session of that folder. If the
folder has none, the file also opens in an editor tab, beside the Changes tab, and both stay open. When
only deleted, binary or credentials files changed, the big area asks you to open one of the folder's
files in the Explorer or start a session there first.

Under each change in the diff are **Stage** and **Discard**, or **Unstage** when the staged half is
shown. **F7** / **⇧F7** go from change to change; Stage or unstage change and Revert change in the menus or the
palette act on the one gone to. Several can be pressed one after the other: they are done in turn, and
one that no longer is as it was shown is left alone, with a message. Discard asks once more (**Discard
for good** / **Keep**), takes the lines out of the file and cannot be undone; it does not touch a file
that is open with unsaved text. A new file is staged whole, in the list.

**Open** over the diff, or **O** in it, opens the file at the change last gone to, or at the lines in
view. **Wrap** breaks long lines.

**Commit**, or **⌘↩** in the message or the list, becomes available when files are staged and the
message isn't blank. The rest of this
section is about the Changes tab in a browser.

- **To open it**, click **Changes** on the IDE's checkout line ([The Files tab](#the-files-tab)),
  run **Show changes** from the palette or pick View › Show changes. One Changes tab per session
  and checkout; opening it again focuses it.
- **On the left**, the changed files, grouped:
  - **Uncommitted**: staged, unstaged and untracked files, by status: **M** modified, **A**
    added, **D** deleted, **R** renamed, **U** conflict, **?** untracked. A green dot means
    staged, an amber one partly staged.
  - **On *branch*, not on *main***: the files changed by the branch's own commits, against the
    point where it left the default branch (origin's HEAD, else `main` or `master`).
  - Each row shows **+added −removed** lines (**bin** for a binary file).
- **On the right**, the selected file's rich diff view:
  - **Line bands & syntax highlighting**: full-width subtle green/red bands on added and removed
    lines, with Tree-sitter syntax coloring for known languages (bounded safely and falling back
    to plain text for unknown languages or very large diffs).
  - **Word-level diffs**: paired removed and added lines highlight the exact changed words/tokens
    with a stronger accent tint on top of the line band (long minified lines are skipped in O(1)).
  - **Hunk staging**: each hunk header has a **Stage hunk** (for unstaged hunks) or **Unstage
    hunk** (for staged hunks) button (`changes_stage_hunk`), which re-reads the current diff in
    core and applies that single hunk to the git index via `git apply --cached` (staging or
    unstaging a whole-file add or delete routes to file-level stage/unstage so file modes and
    renames stay intact). For partly staged files, an **Unstaged** / **Staged** toggle switches
    between unstaged and staged hunks; newly untracked, conflicted, and type-changed files keep
    file-level **Stage**.
  - **Unified / Split mode**: click **Split** (or **Unified**) above the diff to toggle between
    unified and side-by-side diffs with synchronized vertical scrolling and empty filler cells on
    mismatched hunk lengths.
  - **Inline code comments**: click a line number (or hover **+**) in the diff gutter to write a
    code comment anchored to `file:line` in the session's **Review Queue**; commented lines show a
    gutter indicator dot.
  - Scroll, select and copy (⌘C) as in an editor tab, ⌘F finds. Long diffs stop at 5,000 lines:
    **Show more** adds 5,000. Binary files, credentials files (pi's sign-ins) and secret-looking
    names (`.env`, keys) are listed but their diff is never shown.
- **Moving between files**: **J** / **K** or **↓** / **↑**, or the **↑** **↓** buttons above the
  diff.
- **Buttons above the diff**: **Open** opens the file in an editor tab at the hunk you clicked
  in; **Stage** (`git add`) and **Unstage**; **Discard…** puts the file back as it was in the last
  commit, after you confirm. A file git does not have (untracked or newly added) goes to the
  Trash, and asks a second time first; an untracked folder goes with everything in it. Discard
  refuses a nested git repository, and a deleted file whose name is back in the work tree (it
  would overwrite that file).
- **Commit**: type a message in the field at the top and press Enter or click **Commit**. It
  commits what is staged. **Your git hooks run** (pre-commit, commit-msg, signing), as in your
  terminal: it runs through your login shell, so tools on your shell's PATH are found. If a hook
  refuses, the tab shows git's message and nothing is committed. A commit that runs past two
  minutes is stopped with its hooks; if git leaves `index.lock` behind the tab says so, and Deckhand
  never removes it.
- **Ask pi to review** sends this session's pi a prompt to review the uncommitted changes and
  the branch's commits. In a Claude session it reads **Ask Claude to review** and goes to its
  Claude tab once Claude is idle and you are not typing there.
- **Refresh** reads the changes again. The tab also refreshes by itself when files change
  (after a short pause) and when you switch to it; "Refreshing…" shows only if it takes a moment.

Deckhand's own git reads never run your repository's hooks; only Commit and what you do with
[branches](#branches-fetch-pull-and-push) do. Reading the changes
does run the repository's configured clean filters (for example git-lfs) on changed files, as
`git status` does in a terminal.

### Branches, fetch, pull and push

In the Mac window's IDE, click the branch in the header, or run **Switch branch…**. Type to search.

- Choose a branch to switch to it. The newest are first. One of a remote gets a branch of its own that follows it.
  A branch that another checkout is on is under **Other checkouts**: choosing it takes the IDE there.
- **New branch…** starts here or at another branch, and Git says at once whether it takes the name.
  **Delete a merged branch…** lists only those whose commits are all in the branch you are on.
- Nothing is forced or stashed. If something would write over changes that are not committed, or over files
  that Git ignores, you see which files are in the way and nothing is done. While a file of the checkout has unsaved text, nothing that changes
  files runs; **Save all** is offered. If an agent is working in the checkout, you are asked first.
- What you press is about what you saw. If the branch or its commits are others by then, because an agent or a
  terminal changed them, or a remote has another address, nothing is done and you are told what is different.

Beside the branch is how far it is from the one it follows (**↑** yours, **↓** theirs) and a button for
the next step: **Publish**, **Push**, **Pull** or fetch. **…** (**Fetch, pull or push…**) has all of them.

- **Only your press reaches the network.** The numbers are as of the last fetch. A fetch, pull or push
  shows how far it is and can be stopped.
- **Pull** only moves the branch forward. If both sides have commits, you choose to **Merge** or to
  **Rebase**. If that ends in a conflict, it stays as Git leaves it, for you or an agent to settle, with
  **Abort** to go back to before. **Abort** is refused while it would take back other changes too, or while
  Git keeps changes put away for it: finish in a terminal then.
- **Push** never forces, and goes where Git's settings send the branch (`pushRemote`, a remote's `push`). If they
  lead nowhere, the menu says why. If the other side has commits you don't, pull first. **Publish** makes the
  branch there and follows it.
- **Signing in** is Git's: its credential helper and your SSH agent. Deckhand never asks for a password.
  When Git needs one, open a terminal from the message and sign in there once.
- Switching, pulling and pushing run your repository's hooks, as they would in a terminal. Settings that would make
  them do more (other branches, tags, submodules, stashes) do not count here.

### History and blame

**History** in the Mac window's IDE has the commits of the branch, newest first. Search by words of the message,
an author's name or address, or the start of a hash. Choose a commit for its message and files, and a file for what the commit did
to it, in the big area. **Esc** goes back a step. The copy button copies the whole hash.
**Show the history of this file**, in the editor's menus and the palette, has the commits of one file, also under
the names it had before.

**Blame the line at the cursor** shows who wrote it, how long ago, and the commit's first line behind it;
**Blame every line** has the author beside the lines instead. Both are off until you ask, and off again
after a restart. Lines you have not committed say so, saved or not. Rest the mouse on it for more, and
click it, or run **Show the commit of this line**, to see the commit. They are in the editor's **…** menu, under
Edit › Git and in the palette. Files that may hold credentials show no blame and no diff, and files that a Git
filter changes (Git LFS) no blame.

## The Settings page

**⌘,** opens Settings as a dialog over the window. So do Deckhand › Settings… in the menu bar,
**Settings** on The Bridge and the palette's **Settings…**; **Keyboard shortcuts** (⌘/) opens it
at its **Keyboard & Menus** section. Esc closes the innermost thing first: the search, then a
subpage such as **Keyboard & Menus**, then Settings itself, and the keyboard goes back to the pane it came from. Only you, at
this window, open it: not Atlas or another agent, not a script, not another machine. The header
names the page (for example **Settings / Harnesses / Claude Code**) and says where its settings
apply: on this Mac, or to all projects, with the current project's own choices shown where a page
has them. **Return to _where you were_** at the foot of the rail (**Done** on a phone) closes
Settings.

The rail has twelve sections: **Workspace** (**Appearance**, **Inspector**, **Notifications**,
**Sessions & files**, **Editor**), **Coding** (**Harnesses**, **Instructions**, **Tool library**),
**Atlas & automation** (**Atlas**, **Job defaults**), and **System** (**Machines**, **Safety**).
Open **Appearance** for setup, keyboard shortcuts, Edit UI and updates; **Harnesses** for
templates and defaults; **Tool Library** for what is on in each project; **Machines** for Web & Phone; or **Safety** for agent
access and mods. The search box on top searches every setting by its label and section
names and jumps straight to matching sections. **Instructions** edits the file in the same editor
as an editor tab (one document, never a second copy), in Settings’ place: **‹ Instructions**
goes back and **Return to _where you were_** (**Done** on a phone) closes Settings; **Edit UI** is the [kit
gallery](#change-the-window). On a phone, Settings is a section list, then one
section's controls. The sections below describe each setting where it lives.

Under **Job defaults**, **Pause all schedules** prevents future starts without stopping a
run in progress. **Edit limits…** opens the limits and safety stops. **Save limits** sends
only the changed values together. **Cancel** or Esc discards those changes.

Under **Safety → Permission level**, choose **Strict**, **Balanced**, or **Free**
(`set_permission_level`; legacy `set_safety_dial` remains supported on the wire). Changing the
permission level governs memory daily write caps, skill activation, undo-rate circuit breakers,
and Atlas's default confirmation policy across `library_write` (Library writes), `settings_write`
(Settings & links), `fs_write` (Filesystem writes), `session_restart` (Session restarts), and
`delete` (Deletes): by default, **Strict** queues proposals and asks in the confirmation bar for
all five classes, **Balanced** allows direct memory writes and auto-runs reversible
`library_write` edits while asking for settings/links, filesystem writes, restarts, and permanent
deletes, and **Free** lets interactive Atlas auto-run reversible library and workspace edits
(recorded in the ledger for 1-click Undo) **and** permanent deletions (`skill_purge`,
`adoption_purge`, `subagent_profile_purge`, `service_delete`) without confirmation—permanent
deletions cannot be undone—with unlimited daily memory writes, direct active skills, and undo
breakers off (live peer concurrency caps remain 16 per owner / 32 global). Even in Free mode,
Deckhand keeps Trust-Root settings strictly Mac-only—agents can never change permissions, add SSH
machines/browsers/accounts, weaken sandbox flags, approve mods, or self-update, and unattended
job runs never auto-run permanent deletes. If legacy per-area dial overrides differ from the
selected level, Safety discloses the active per-area values (and offers **Apply `<Level>`
uniformly** on this Mac to normalize all three dials). Expand **Fine-grained confirmation
overrides** below Permission level—or open **Safety → Confirmations**—to override individual
caller and class rules (`set_confirm_policy`); whenever custom overrides differ from the preset
defaults, Deckhand flags that on both this Mac and paired browsers. A paired browser shows the
permission level read-only, with the selected level named beside it (for example, **Current:
Balanced**). In **Mods**, **Check mods** (`mod_check`) checks for changes outside
Deckhand. **Restart without mods…** asks before stopping mod hosts (`restart_without_mods`);
choose **Resume mods** to allow them again. Paired browsers can check mods and stop mod hosts too.

#### Instructions

Open **Settings → Instructions** to see three layers:

1. **Shared** is the library’s `AGENTS.md` for every harness. Choose **Edit** or **Create**.
2. **Each harness** has a file of its own. **Nothing extra** leaves the shared rules alone.
   **Add to shared** sends both. **Replace shared** sends only the harness file instead of
   the shared rules. An empty replacement leaves the harness with no shared rules. These
   choices apply across projects, not just to the one you’re looking at.
3. **This project** shows the project’s `AGENTS.md` and `CLAUDE.md`. These files stay in the
   project. Choose **Create** for a missing file, or **Edit** here or in its **Tools** tab.

In **What pi will receive**, choose another harness to see its reading order. **Sent by
Deckhand** means Deckhand supplies the text. **Read by Claude Code itself**, for example,
means that Claude Code reads the file directly. **Not sent** explains what was skipped,
including duplicate text. **Show full text** previews Deckhand’s part. **⋯ → Write plan
files** (`instruction_plan`) writes a copy of each plan, not a new set of rules. **Undo last
write** reverses that write. The date status refers to those files, not to a running agent.

**Found in harness files → Show → Copy into shared AGENTS.md…** or **Copy into pi.md…** previews
an import (`instructions_adopt`). Check the destination and choose **Confirm copy** or
**Confirm overwrite**. This replaces the destination’s contents; it doesn’t merge them.
**Archive original (recommended)** is on by default. It moves the source to
`<data>/adoption-backups/` and removes verified symlinks. Turn it off to keep the original,
or restore it later from **Activity & Audit**. Read-only or symlinked sources are copy-only.
**Cancel** leaves the files alone. If a source changes, preview it again.

With no project open (in **Atlas**, say), **What … will receive** and **Found in harness files**
list only your global harness files. A project’s own, such as its
`.github/copilot-instructions.md`, appear when that project is open.

#### Assign tools

A tool is on or off by default. Chats and each project can have it otherwise. **Default** beside
a switch means it follows the default; **Set here** means it was chosen for that place. The arrow
beside **Set here** takes it back to the default.

- **Everywhere:** open **Settings → Tool Library** (also in the **View** menu and the command
  palette). **By tool** lists every skill, subagent, prompt, extension, MCP server and plugin, with
  how many places it is on in. Choose one to see a switch for the default, for Chats and for every
  project. **On everywhere** and **Off everywhere** change the default and all of them;
  **Back to default** drops what was set for each. These three look at every place once more before
  they change anything; if one is not as it was shown, or could not be read, nothing is changed and
  Deckhand says so. **By project** is the other way round: choose
  **Defaults**, **Chats** or a project, and switch its tools.
- **In one project:** choose the wrench above the work, or **Tools…** in **Project settings**. It shows
  that project’s tools and no other’s. What is off is under **From the library**: choose **Add**.
  Press a tool’s name to see why it is on or off. **Tool Library** opens the page above.

A switch that can’t be used says why, such as **Locked** or **Not allowed here**. A skill or subagent
made for some projects only has **Who gets it…** in place of a default. Atlas has what is on by default.
To make, edit, copy in or remove a tool, choose **Add and edit tools** at the top of the list, or
**⋯** at the top of a tool’s own page.

A batch is one change (`catalog_set_activations`); **Undo** reverses it (`ledger_undo`).
**Undo** in Settings is only for the last thing you did there, and is not offered when that has no
undo. The default of one of Deckhand’s own pi extensions has none, so where projects have it
otherwise, switch its default first and then use **On everywhere** or **Off everywhere** for them.
**Existing Off choices now take effect** when you start a new agent, including choices
from setup templates and Dry Docks. pi, Claude Code, Codex and Copilot use project choices.
Jobs follow the same project choices: a job that runs in a project's folder gets only the
tools that are on for that project. Standalone Antigravity uses the same library defaults
in every project.

**Only what Deckhand assigns** (`catalog_set_policy`) is an opt-in isolation policy, off by
default, that hides unmanaged user customizations at launch while preserving sign-in and
session history. Turn it on for every project in **Tool Library → By project → Defaults**, or
per project in **Tools**, at the end of the list. Toggling it updates running-tab reload/restart bars and can be
reversed with **Undo**. What each harness isolates (and its CLI limits):

- **pi:** passes `--no-skills --no-prompt-templates --no-mcp` on non-Atlas tabs, hiding
  `~/.pi/agent/{skills,prompts}` and `~/.agents/skills` while keeping sign-in, sessions,
  user-installed extensions (never passes `--no-extensions`), and Deckhand's assigned tools.
- **Claude Code:** passes `--setting-sources project,local` (unless you passed your own
  `--setting-sources`), sets `ENABLE_CLAUDEAI_MCP_SERVERS=false`, and passes
  `--strict-mcp-config --mcp-config '{"mcpServers":{}}'` unless enterprise `managed-mcp.json`
  exists or you passed your own MCP flags. Omitting `user` settings also hides keys in
  `~/.claude/settings.json` (`model`, `env`, `apiKeyHelper`, and personal permissions).
- **Codex:** keeps `CODEX_HOME` intact (preserving sign-in and history), passes
  `-c skills.bundled.enabled=false`, and disables user MCP servers from `$CODEX_HOME/config.toml`
  via `-c mcp_servers.<id>.enabled=false` without overriding your explicit `-c` flags. Codex CLI
  cannot suppress `$CODEX_HOME/AGENTS.md` or installed Codex plugins per run.
- **Copilot:** keeps `COPILOT_HOME` intact (preserving `session-state/` and `session-store.db`),
  passes `--disable-builtin-mcps`, and disables user servers listed in `$COPILOT_HOME/mcp-config.json`
  via `--disable-mcp-server=<name>`. Copilot CLI has no per-run flags to hide `~/.copilot/skills`
  or `~/.copilot/agents` (archive them on adoption).
- **Antigravity:** managed profiles already isolate from `~/.gemini/`; when the library default
  is on, Deckhand stops linking `~/.gemini` skills and rules into managed profiles (applies
  library-wide across projects; in-place user folders such as `~/.gemini` are never modified).

In **Add and edit tools**, narrow the list by agent, or to **Library**, **Project only**,
**Needs review** or **Archived**.

A switch is a choice, not evidence of a running tab. **Loaded** means Deckhand has
confirmation. **Reload to use** and **Restart to use** say what a running tab still needs.
**MCP servers** and plugins belong to the account that lists them; **Open settings file**
opens the source at the Mac. Listing a server doesn’t prove it’s connected. **Mods** affect
Deckhand itself: use **Turn on**, **Turn off** or **Edit files**, not project switches. **Turn
on** runs the version you approved; a mod with a new version waiting (or none approved yet) shows
**Review…** instead, which opens its details on [the Mods page](#the-mods-page), where that
version is approved.

**New** or **New in _project_** offers a skill, a Crew profile or a prompt (`prompt_create`,
for pi or Claude Code). Choose **Save to**. A skill made for a project is saved in your
library and limited to that project. A project Crew profile lives in `.deckhand/agents/`.
Library prompts live in `<notes root>/instructions/prompts/<name>.md` and project prompts
live in `<project>/.deckhand/prompts/<name>.md`; both belong to your Deckhand library,
can be turned on or off per project, and are delivered at launch
to pi (`--prompt-template`) and Claude Code (staged plugin `commands/`). Prompt files placed
directly in pi’s `prompts/` or Claude Code’s `commands/` folders remain read-only discovery
and can’t be turned off per project in Deckhand. Choose **Edit** after creating one. Creation
does not offer Undo. The project menu also offers `AGENTS.md` when it’s missing.

**Bundled with Deckhand · read-only** marks a built-in prompt. Choose **View** to read it,
or **Make an editable copy** to open a same-named prompt in `<notes root>/instructions/prompts/`.
**Your copy replaces the bundled one** for new pi sessions. If the file already
exists, choose **Open your copy**. Deckhand won’t overwrite it or save into the app bundle.

**Edit** opens prompts, instructions, skills and Crew profiles in place on your Mac.
Use **Find** (⌘F), **Replace** (⌥⌘F), next match (⌘G), **Go to line** (⌘L) or **Go to symbol**
when the file has headings. Escape closes Find before leaving the editor. **Wrap** starts
on and never adds line breaks. **Preview** renders the current Markdown draft; **Source**
returns to editing. Look in **More…** when space is tight. The status bar shows line,
column, language and encoding. **Save** (⌘S) keeps the file open. Skills and Crew still
check the file for conflicting changes before saving. If the read fails, **Retry** reads the same file;
any previous successful read is shown read-only. Resolve a change made in another editor
before saving. Large files open in the full editor.

**Harnesses** changes which harnesses can use the definition. **Edit → Limit** also lets
you restrict it to named repositories and their linked worktrees. A limit is written in
the file and travels with it. A project switch can’t override a limit, a lock or a required
review. Select **All projects** or **All harnesses** explicitly to remove that limit.
A project profile stays in its own project. Save skill content and limits separately;
Crew saves the prompt, profile and limits together.

Tools are switched only at the Mac that Deckhand runs on; from another machine you can look at them.
**At your Mac · _host_** marks changes
that require the named Mac. Available project files still open through Files, including
**Create** when offered. If the host permits skill proposals, **New skill…** is saved as
an agent write under its Safety dial.

- **Every control runs what it ran before**: the same action as its row in the palette
  or the menu bar, with the same confirmations. The page adds no settings of its own.
- **Only you, at this Mac**: a row with this badge can be changed only by you, at this Mac: not by
  Atlas or another agent, not by a script, not by another machine viewing this one. These are
  the settings that bound what other machines and agents may do here: **Allow other machines to
  connect**, **Machines over SSH** and your machines list, the pi extensions, and the default
  flags (Claude Code's **Skip permission prompts in new tabs**, Codex's **Full access in new Codex
  tabs**, and each agent's **Default … flags…**); the caller confirmation rules, the pi binary
  path for jobs, your folders, the accounts new Claude Code, Codex and Antigravity tabs start
  with (adding one, making one the default), and checking for updates; your notifications too. **Next start** and **Next launch** badges say when a change
  takes effect.
- **Deckhand writes only its own settings.** pi's, Claude Code's and Codex's config are files:
  under a card, **Advanced: open the file** lists them. Click one to open it in an ordinary
  editor tab of the session you opened the page from (this Mac's sessions only; otherwise a toast
  asks you to open a session on this Mac first). A missing file shows **Create**: it is made only
  when you click, then opened. Rarely used files are under **All files… (N more)**. Clicking a
  folder (`prompts/`, `skills/`, `extensions/`, `themes/`…) shows its files in the search.
- **Search** ("Search settings and files") matches settings by their names, words and hints, and
  files by name and path, including the files inside the listed folders and in the project's
  `.pi/` (git-ignored ones too). It never finds credentials. Esc clears it.

**Right-click a file or folder row** for the same menu as before: **Open**, **Open in preview**,
**Open Markdown preview** (Markdown files), **New file…** and **New folder…** (inside `prompts/`
and `skills/`), **Rename…** and **Move to Trash…** (only inside `prompts/`, `skills/`, `themes/`,
`extensions/` and a project's `.pi/`, never pi's own config files; Trash asks first), **Reveal in
Finder** and **Copy path**. A file still to create has only **Copy path**. New file, New folder
and Rename open a name field at the top of the page: Enter saves, Esc cancels. A new file opens
in an editor tab.

**Refresh settings files** (the palette) reads the files again and opens the page.

### Appearance

Every look has a light and a dark palette. The phone's
session header, Inspector and terminal keys follow the chosen look too. A focus ring marks
the keyboard target; a filled row or underlined tab marks the selection. Opening a dialog
does not show a ring or tooltip. Use Tab or arrow keys to move focus and see tips. Focus or hover
a shortened path to see its full value. Inspect UI floats over the desk; drag its handle to
uncover a control. In a short dialog, scroll the form above its actions.
A side sheet opens at the right of the desktop and from the bottom on a phone. It uses the
same close and cancellation rules as a centered dialog.

A reconnect notice uses its own row above the last view. Controls in that view are inactive
until the connection returns. If the host terminal is wider than the phone, swipe sideways
to read the rest of a line. Vertical swipes still scroll the terminal history.

New installations start with the **Deckhand Signature** look and **Dark** appearance.

- **Appearance**: System (follows macOS), Light or Dark.
- **Look**: Deckhand Signature, Standard, Warm or Ghostty. The window, the terminals and the editor follow
  the look, so pi blends in.
- **Text size**: Small, Medium, Default or Large, for the sidebar, tabs, menus, popovers and
  panels (body and secondary text: 12/11, 13/11, 14/12, 15/13 pt). Terminals and the editor
  keep their size. It applies at once and is remembered.
- **Terminal and editor text**: the terminals' and the editor's size (also ⌘+, ⌘− and ⌘0).
- **Reduce motion**: no fades, slides, pulsing dots, turning marks, status flashes or copy shines.
  Desk controls also honor macOS Reduce Motion or your browser’s reduced-motion preference.
  A fill marks the selected mode, an underline marks the active tab, and a ring shows keyboard focus.
- **Dim inactive panes** (on by default): with split panes, the panes without the keyboard are
  dimmed slightly. Reduce motion keeps the dim and drops its fade.

Appearance, Look and Text size are also in the View menu and the palette ([Quick settings](#quick-settings)).

### Notifications settings

The **Notify me about** grid (a Bell switch and macOS and Sound menus for each kind: Needs you,
Finished, Errors, Jobs), **Badge the Dock icon** and **Atlas's notifications**
(Atlas's macOS notifications while Deckhand is in the background). See
[Notifications](#notifications).

### Harnesses

**Settings → Harnesses** is one page: a list of pi, Claude Code, Codex, Antigravity and Copilot
on the left, with each one's installation status and a mark when an update or a sign-in needs you,
and the chosen harness's details beside it: accounts, defaults for new tabs, instructions, tools
and install. Choosing another harness changes the details in place. Its projects' own choices
follow under the card. Below the harnesses, **Setup templates** and **Install rules** open the same
way. Whatever is selected, by you or by a link that opened Settings at a harness, stays selected
while Settings is open; Settings closed on a harness reopens there. Otherwise Harnesses opens on
the harness **Listed first in New session** (the last harness you used, not a global setting; the
line above the list names it). **Setup checklist…** sits beside that line. The sidebar counts
updates. On a phone, the list and the details are separate pages; tap **‹ Harnesses** to go back.

- **Accounts.** pi uses `/login` in a pi tab; Copilot signs in inside its own tab. For the
  other three, **Add account → Choose a folder…** opens the Mac picker. **Type a folder path…**
  accepts an **Account folder** and **Optional name**. Adding a folder doesn’t sign you in.
  Use **Sign in…** in an account's **…** menu to start the chosen Claude Code or Codex tab or
  see the Antigravity steps.
  Starting a tab requires an installed harness and a local session (not Files only) or a
  selected local project when no session is open.
  **Used for new tabs** marks the global choice, even if another account is named Default.
  Choose **Show all** for a longer list. Open **…** (or right-click) to **Rename**,
  **Set as default**, **Start a tab with this account**, **Reveal in Finder** or **Remove…**. Save or
  press Enter to rename; leave the field blank to reset the name. A refusal keeps your edit.
  Cancel or Esc discards the edit. Removal asks first and leaves the folder in place. Projects
  using that account must switch first. For Claude Code and Codex, **Open its settings files**
  shows the account’s files. The pi page also links to its configuration files.
- **Defaults for new tabs.** Pick a pi model or type a model ID for another harness. Choose
  **Thinking**, **Reasoning effort** or **Effort**. `set_harness_model` preserves other options.
  **Launch options → Edit** changes the complete line (`set_harness_flags`). These defaults
  affect tabs you start, not running tabs. The pi extension switches are the same **On for new
  pi tabs** switches as in the Tool library. Claude Code has **Skip permission prompts in new
  tabs**, **Show plan usage in the status line** and **Check plan usage in the background**.
- **Projects.** Choose **Change** next to a project, or open **Project settings → Harnesses**
  and choose the harness there. Each choice is independent: account (where supported), model,
  thinking and launch options (`set_project_harness`). **This project** wins over **Global
  default**, then **Last used** for accounts. **Harness** means the harness’s own setting or
  your shell’s account. Project launch options replace the global options, not the model or
  thinking fields. **Use default** beside a field clears just that choice; beside the row it
  clears all choices for that harness in that project. **Undo** appears on the changed project’s
  row and its Harnesses page. Project options that bypass permission prompts need approval
  on your Mac before they’re saved. While editing a model or launch options in Settings, click
  **Save** to apply the edit or **Cancel** (Esc) to discard it. Clicking outside won’t close it.
  If a chosen account is unavailable, **Choose account…** opens settings for that project or
  **Use default** clears the choice. If settings can’t be read, choose **Open settings** or
  **Use default for now**. On the Mac, the launch dialog retries the same start, including
  the checkout and launch options. The bell starts a fresh session in that project instead.
  Neither changes the saved settings. **Reset project harness settings** on the Mac clears
  harness choices for **all projects**. Undo that reset above the Harnesses list.
- **Instructions.** **Nothing extra**, **Add to shared** and **Replace shared** change the
  harness addition (`instructions_set`), not project files. Edit or create the file in place.
  Expand **What … receives** to see the order, or **Open Instructions** for the full stack.
- **Tools.** Compare counts globally and in the current project. **Open in Tool library**
  filters by harness. **Clear filters** also clears that selection. Plugins and MCP servers
  listed by a harness aren’t connection tests.
  **Setup templates** manage tool choices. Each setup first says how this project follows
  it: **Live** (its later edits apply; **Synced** or **Sync pending**) or **Pinned** (one
  revision), then what each choice would do here. **Apply · Live**, **Apply · Pinned**,
  **Sync … Live projects** and **Unlink project** sit together below that. **Project settings** says how
  many tools the project has, and **Tools…** opens them.
- **Install & updates.** Review the command before **Copy command**, **Install** or **Update**.
  Setup opens to show a running install. **Check again** refreshes the checklist. **More** also
  opens the **Setup checklist…**, **Reload all pi tabs**, **Restart all Claude Code tabs…** or
  **Restart all Codex tabs…**, depending on the harness. **Install rules** lists minimum versions
  and commands proposed by you or a mod, waiting ones first. Review the submitted values
  before **Approve** or **Reject**. **Use as template…** makes a separate proposal, like **New
  overlay…**: the original stays above the copy, and **Approve** and **Reject** return when you
  save or cancel it. **Save as new overlay** does not approve the original.

A paired browser shows sources and option counts, not private values or paths. Mac-only
controls name the host. **Rename**, **Remove…**, reload and restart remain available.
Current configuration isn’t proof that a skill loaded.

pi's page also has **Antigravity (through pi)**, and Antigravity's page has **Antigravity tabs**:
whether Google's Antigravity CLI (agy) is there for pi's Antigravity models (see
[Google Antigravity in pi tabs](#google-antigravity-in-pi-tabs-preview)) and Antigravity tabs (see
[Antigravity tabs](#antigravity-tabs)).
Deckhand finds it the way pi does: the path set with `/antigravity path`, else `agy` on your
`PATH` (or `~/.local/bin`), and shows the version agy last reported. It never runs agy to look.

On a Mac the row offers **Install agy…** when agy is missing, and **Update agy…** when the agy
it found is `~/.local/bin/agy` (where Google's installer puts it) and older than 1.5.25; an agy
installed anywhere else is yours to update the way you installed it. Nothing happens until you
confirm: the bar says what Deckhand fetches and from where (Google's release list at
`antigravity-cli-auto-updater-974169037036.us-central1.run.app`, then the `.tar.gz` it names under
`storage.googleapis.com/antigravity-public/antigravity-cli/`), what it checks and where agy goes.
Then, while the row shows each step, Deckhand downloads into a private folder in `~/.local/bin`,
checks the download's SHA-512 against Google's list, that it holds exactly one program, that the
program is signed with Google LLC's Developer ID (team EQHXZ8M8AV) and that macOS accepts it as
notarized by Apple, and only then puts it at `~/.local/bin/agy` (an install never replaces a
file that is already there; an update replaces only the file it found, unchanged since you
clicked). Any failed check stops it with the reason on the row and nothing installed. Deckhand
never runs agy, nor Google's `agy install` (which edits your shell profiles), and never uses
`sudo`. Afterwards the row shows the new version. When `~/.local/bin` is not on your tabs'
`PATH`, the row says so: set agy's path with `/antigravity path` in a pi tab. (The command is
`install_agy`; only you, at this Mac.) Without the button, install agy 1.5.25 or newer from
Google's getting-started page.

**pi.** Its files: `settings.json` (model, theme, packages…), `models.json` (may hold API keys),
`modes.json`, `keybindings.json`, `mcp.json`, your global instructions file (`AGENTS.md` or
similar), `SYSTEM.md`, `APPEND_SYSTEM.md`, and the folders `prompts`, `skills`, `extensions` and `themes`.
Only these: never sessions, logs or sign-ins. Each pi extension's config file and folder, when it
has one, are here too.

The card also has **Deckhand's pi extensions**: extra pi extensions that ship with Deckhand, each
a switch with what it does and its default. They set the defaults for pi tabs. Only you can change
them (Atlas and other agents can't). A change applies when a pi tab next starts; running tabs get
the restart bar ("pi extensions changed — Restart N idle tabs"). Updating Deckhand updates them.

- **Guardrails** (`guardrails`, on by default): your ask/block rules on shell commands (config
  files: `~/.pi/agent/extensions/guardrails/config.json`, a project's
  `.pi/guardrails.json`; with no rules nothing asks), read-only sessions enforced (files change
  only in the session's scratch folder; no background shell tools), secret-looking
  strings redacted from tool output, file reads included: the agent sees `[REDACTED]` where a key
  or token is. So that a file it read is never saved with the marker in place of the real value,
  a write or edit carrying `[REDACTED]` is refused once something was redacted in that session.
  In a read-only session (`PI_KIT_READONLY=1`, read-only subagents such as the reviewer), pi's
  `write` and `edit` are refused, and the operating system limits each `bash` command, and
  everything it starts, to writing files in the session's scratch folder: macOS's `sandbox-exec`,
  or `bwrap` (bubblewrap) on Linux where it is installed, not setuid, and allowed to work. Reading,
  the network and running programs stay as they are. A refused write fails as `Operation not
  permitted` (`Read-only file system` on Linux) with a note that writes are only allowed under
  `$DECKHAND_SCRATCH`. So builds and tests need their output there (`-out:"$DECKHAND_SCRATCH/x"`),
  and so does `mktemp` on macOS (`mktemp "$TMPDIR/x.XXXX"`); npm's cache is there too, so `npx`
  works. On macOS a command also can't `open` an app, file or link, send Apple Events
  (`osascript` telling an app what to do) or change preferences (`defaults write`). On Linux it
  sees only its own processes, what it leaves in the background ends with it, and `/run/user` is
  empty but for the socket of your `ssh` agent, when `SSH_AUTH_SOCK` names one there.
  This stops an agent's mistakes and careless commands. It is not a sandbox for hostile code. Not
  covered:
  - what a program that already runs does when asked: a tmux or Docker server, Deckhand itself,
    Linux system services;
  - on macOS, stopping the user's other processes (`kill`), and two kinds of temporary files outside
    the scratch folder, `/private/var/tmp/sh-thd-<number>` from bash and `/private/tmp/diff.<letters>`
    from Apple's `diff` command: those programs always use these names, so any command may make,
    change or remove files named so;
  - reading files, the network, and other machines.

  Before a command runs, a check of its text (an accident guard, not a sandbox) refuses what acts
  elsewhere: `git push`, `sudo`, `scp`, `rsync` to a host, changes through `ssh`, and syntax it
  cannot parse. Where the system can't limit commands (another system, no working `bwrap`, a `bash`
  tool of another extension), the session says so once and that check alone decides, as below. Every
  refusal names the reason in parentheses:
  - **In scope:** output redirections to a file (other than `/dev/null`, `/dev/stdout`,
    `/dev/stderr`, and fd duplications like `2>&1`); mutating command words (also behind
    transparent wrappers); `git` subcommands per the read-only/mutating rules; in-place flags
    (`sed -i`/`-I`, `perl -i`, `awk -i inplace`); `find -delete`/`-exec` and `fd -x`; dynamic
    command words from `$(...)`, backticks or brace expansion; command text written literally and
    run by `bash -c`, `eval`, `trap`, `ssh`, `watch`, `parallel`, `env -S`, `flock -c`, a heredoc
    or here-string fed to a shell, or `find -exec`/`fd -x` (scanned as written); and piping
    directly into a shell with no `-c` and no script operand (`coproc` is also refused).
  - **Out of scope:** anything a tool does through its own options, config or mini-language
    (sed/awk scripts, `git -c`, `git fetch` refspecs, `ssh -o`, `--output`, `curl -o`, `sort -o`,
    `tar`, `make`, package managers, `docker`, `kubectl`, editors); input the guard cannot see
    (script files, stdin into groups/compounds, `<` file or process-substitution stdin into a
    shell, plain `$VAR` command words); and interpreters (`python3 -c`, `node -e`, `ruby -e`).
  - **Scratch folder:** every pi session and subagent gets its own folder,
    `$TMPDIR/deckhand-scratch/<session-id>` (mode 0700, made when the session starts;
    `/tmp/deckhand-scratch-<uid>/<session-id>` when `$TMPDIR` is long, as macOS's is), as
    `DECKHAND_SCRATCH` and `TMPDIR` in the shells its agent runs. Where the
    system can't limit a read-only session's commands, it may write there with output redirections
    and `mkdir`, `rm`, `touch`, `tee` and `cp` of plain files (no `-r`, `-R`, `-a` or `-P`; no
    `mv`), when every path is written as `$DECKHAND_SCRATCH/...`, `${DECKHAND_SCRATCH}/...` or the
    folder's literal path, with no `..`, no glob, no `{ }`, no `$'...'` quoting and no symlink
    leading out of it, and not run through `xargs`, `parallel`, `find -exec` or `fd -x`. It holds
    only in the command's own shell, never in text another shell runs (`bash -c`, `eval`, `ssh`, a
    heredoc fed to a shell), and not for a command that sets, unsets or exports `DECKHAND_SCRATCH`
    (or mentions it other than as `$DECKHAND_SCRATCH`) or touches `IFS`. `rm` of the folder itself
    is refused. A refused write says where scratch files go. Interpreters and scripts can still
    write anywhere there. The reviewer, researcher and simplifier subagents are told to keep
    scratch files in the folder. Folders not used for 7 days are removed when a later session
    starts; a session whose folder is gone gets it back at its next command.
  `/guardrails` lists the rules.
  It also smooths tool calls the agent sends together in one message (in subagent workers too, and
  even when pi-kit's guardrails rules apply instead): a `read` of a file that a `bash` call in the
  same message is still creating waits for that command (until it ends, or Esc) and reads again
  (pi's own `read` only); a `subagent` whose `cwd` doesn't exist yet while such a command that
  names it is still running is refused with a note to send it again after that result; and a
  `subagent` `tasks`/`chain` list or workflow `args` over about 15 KB has its longest task texts
  moved, until it fits, to private brief files (`$TMPDIR/deckhand-briefs/<session>/`, removed after
  7 days), each replaced by `Read and execute the brief at <path>.` so it stays under
  pi-subagents' 16 KB limit. A text with a `{task}`, `{previous}` or `{outputs.<name>}` placeholder
  stays inline, and a call on another `machine` is left as it is.
- **Background shells** (`shell`, on by default): background shells, monitors and timers for the
  agent (`bash_bg`, `monitor`, `wake_later`, `shell_stop`, `shell_list`, `/shells`), shown in a
  **Shells** panel. When Deckhand's bundled `shell` extension is active (local Mac sessions), click
  either line of a shell entry in the right sidebar to open its output log in an editor tab (running
  or finished; if the log is gone, a toast says so), or right-click any shell or timer entry for
  **Copy id**. A reload or restart waits until they end. A `bash_bg` command that finishes
  within a second returns its exit status, output path and last lines inline in the tool result
  with no follow-up notice. Notices that pile up while the agent is running (or land within 250 ms
  while idle) are combined into one bounded follow-up message (older entries collapse to their
  status line and output path beyond the cap) instead of waking the agent once per shell. Each
  notice — single or combined — is one line in the transcript (for example `3 background shells
  finished: sh12, sh13, sh14`), with how many more lines it has; expand it to read the rest. The
  agent always gets the full message. With `pi-subagents` installed, the agent can also block on its
  running background shells with `bg_wait` (pi tabs then offer `bg_wait`): it returns when one
  ends, and the notices of the shells that ended arrive right after it, as one message. A shell
  watched by a monitor (a server, a watcher) is never waited on.
- **Bundled subagents** (`agents`, on by default): registers Deckhand's four subagents with
  `pi-subagents` — `deckhand.worker` (isolated worktree implementation), `deckhand.reviewer`
  (read-only adversarial review), `deckhand.researcher` (read-only external web, docs, papers and
  talks research), and `deckhand.simplifier` (read-only design & simplification critic, ad-hoc or
  automatically after round 2 review with recurring/structural issues) — along with the
  `delegate`, `adversarial-review`, `research`, `simplify`, and `worktree-discipline` skills and
  `/delegate`, `/review`, `/research`, `/simplify` prompt templates. No-ops cleanly if
  `pi-subagents` is not installed. A worker (and any writer-mode subagent without its own `tools`
  list) starts long builds and test runs with `bash_bg`, keeps working, and collects them with
  `bg_wait` before it reports; its background shells still end with its turn. You can customize any role's instructions with a single Markdown
  profile at `<notes root>/instructions/agents/{worker,reviewer,researcher,simplifier}.md` (for
  example `~/Deckhand/instructions/agents/researcher.md`): edits apply live on the next turn without
  reloading the tab. A customized role replaces its role body only (Deckhand's tool allowlist,
  read-only guardrails, and pi runtime footer stay code-owned), sets `inheritGlobalContext: false`,
  and skips Deckhand-managed `instructions/AGENTS.md` / `pi.md` in its worker brief so parent
  orchestration rules do not leak into throwaway children (repo `AGENTS.md` / `CLAUDE.md` still
  applies). Profiles are capped at 32 KiB, secrets are redacted, leading YAML frontmatter is
  stripped, symlinks and non-regular files are refused, and a file whose body matches the built-in
  default (or is empty) keeps the built-in default and normal global-context inheritance.
- **GPT model rules** (`model-rules`, on by default): adds short GPT-specific rules when a pi tab
  runs an OpenAI GPT model (your `~/.pi/agent/rules/gpt.md` overrides the bundled copy; steps back
  if another extension already set `gpt_rules`).
- **Action items** (`action-items`, on by default): lets pi agents file non-blocking questions,
  choices or clarifications (`action_item` tool; `action_items.set` / `action_item_answer`) without
  pausing their current turn. Answers queue until the agent's turn ends (or start a turn when idle);
  delivered batches collapse to one line in the transcript (expand to read the full answers).
- **Shared Atlas memory** (`memory` extension on by default; [Agent memory](#atlas--jobs) off by default): exposes `memory_search`, `memory_open`,
  `memory_sessions`, `memory_read_session`, `memory_query`, `memory_describe`,
  `memory_write`, `remember`, `memory_read`, `memory_note`, `memory_timeline`, `memory_nap`,
  `skill_list`, `skill_write`, `instructions_get`, `instructions_set`, `instructions_adopt`,
  `skills_inventory`, `skill_set_scope`, `skill_adopt`, `skills_adopt_all`, `skill_trust_assets`,
  and `skills_trust_all`, each through Deckhand (without a Deckhand connection they refuse and
  touch no file) except `memory_read`, which reads a note directly. Without a notes root or
  a connection, none of these tools is available. The shared files live under
  `<notes root>/memory/` (`USER.md` 1,500-char Loaded cap, unbounded `recall/<kind>.md`
  Recall tier, `ARCHIVE.md` and `FORGOTTEN.md` (both left out of the search index),
  `.history/`, `changes.log`), `<notes root>/skills/<name>/SKILL.md` (Deckhand-owned shared skills
  with deterministic no-model linting via `skill_lint`, local-user verification via `skill_verify`
  (preview-confirmed execution: default `run_checks: false` runs zero subprocesses, validates
  deterministic lint, step command/script existence, and every `## Verify` / `verify:` command
  against a plain-operand-only allowlist — never flags, `git`, interpreters, wrappers, or absolute
  paths; flags belong in a committed `./` repo script — and returns `checks` plus
  `checks_digest = sha256(skill_raw || 0 || real_project_root)` along with `status`
  (`idle` / `running` / `passed` / `failed`) and `last_check` only when an in-memory result matches
  both `checks_digest` and the repository's current `HEAD`; optional asynchronous `run_checks: true`
  requires a matching `confirm_digest`, runs checks directly via `posix_spawnp` in a temporary
  detached `git clone --shared` checkout in `TMPDIR` — leaving the source repository's worktrees,
  refs, config, and stash untouched, though practical limits apply: **HEAD only** (uncommitted
  changes excluded), **submodules not initialized**, **30 s timeout per check**, and explicitly
  **not a sandbox** (same OS user, network, and `$HOME`) — with unconditional temp-clone cleanup,
  process-group kill on timeout or core shutdown (including during clone/checkout), non-fatal
  draining past 64 KiB with up to 4 KiB redacted diagnostic `output` per check and
  `output_truncated`, and bounded 32-entry in-memory results kept for the core's lifetime),
  with Agent memory on, draft-by-default agent writes under Balanced that graduate
  to `active` after 1+ real use or local-user `skill_graduate` (and activate directly under Free
  after full write-scan/lint validation, including unarchive), privacy-safe per-skill usage
  events via `skill_record_use` in `<data_dir>/metrics/skill-usage.jsonl` — automatically fired
  once per session by the pi memory extension when pi reads a Deckhand-managed `SKILL.md` under
  `<notes root>/skills/` or `<data_dir>/harness-skills/`, and recorded once per Codex session during
  `.jsonl`/`.jsonl.zst` transcript indexing when Codex reads a Deckhand-managed `SKILL.md` under
  `<notes root>/skills/` or `<data_dir>/harness-skills/codex/` or invokes an existing managed
  `$<slug>` skill (deduplicated per `(session_id, slug)` via `<data_dir>/metrics/codex-skill-seen.txt`
  so re-indexing never double-counts or falsely auto-graduates a draft skill) — plus active
  cross-harness export across pi, Claude Code, and Codex), and Deckhand's local SQLite FTS5 search index across
  Claude Code, pi,
  Codex and Copilot CLI transcripts (filterable by `kind`, `harness`, `role` = `user` | `assistant` | `tool`,
  `project_id`, `all_projects`, `account`, and `all_accounts`,
  with redacted tool errors and high-signal commands indexed in an isolated `tool_fts` table so
  tool output never dilutes prose BM25 scores and gated to the local user, Atlas — including local
  control and any tab opened inside Home/Atlas — or local project tabs; Atlas searches all projects
  and all configured accounts by default. Project tabs search their own project and its
  [direct memory links](#atlas--jobs) within their own account. `project_id` narrows that set;
  `all_projects` requires a link and never widens the set beyond those direct links.
  `.Mod`, remote hubs, paired browsers, and scripts remain strictly restricted to active
  default accounts with no `all_accounts`, `all_projects`, or tool chunks;
  configurable `memory_fts_retention_days` via `set_memory_fts_retention` defaulting to 365
  days with `0` = unlimited and automatic re-indexing when widened, plus a 250,000 total transcript
  chunk soft ceiling that prunes oldest sessions' chunks while keeping `sources` and
  `session_stats` readable via `memory_sessions`/`memory_read_session`, plus physically isolated
  sandboxed read-only SQL analytics over scoped `:memory:` snapshots via `memory_describe` and
  `memory_query` — `sessions`, `events`, and `memories` tables only, zero raw paths or cross-tenant
  rows, strict pure-function authorizer excluding `LIKE`/`GLOB` in favor of linear-time `instr()`,
  500k op / 200 ms abort, 100-row / 32 KiB cap, caller scoping, secret/email redaction, and data
  fencing). Typed entries carry stable `^mem_...` IDs and compare-and-swap
  `v:N` versions; Loaded-tier overflows and (in `balanced` mode) untrusted sources (`tool_output`,
  `web`, `job`, `pasted`) auto-route to Recall. Includes secret/PEM/invisible-Unicode/prompt-injection
  write scans, `FORGOTTEN.md` and `locked`-entry guards, a permission-level daily agent write cap (50/day Strict, 200/day Balanced, unlimited Free),
  cross-harness frozen `memory_loaded` snapshots (with up to 5 titled, scoped recent sessions, mapping
  linked git worktrees to their parent repository while preserving monorepo subpaths, and filtering
  optional inline `[scope: models=...; projects=...; harnesses=...]` bullets), and no-model
  guaranteed-delivery & narrowed recall (`memory_recall`, strictly `<= 600` chars with verified
  absolute `path: <abs>` `SKILL.md` pointers and stable `^mem_...` tags): on
  `trigger: "prompt"` (default, controlled by `set_prompt_recall`), recall is narrowed strictly to project-scoped active, model-scoped active, and
  draft skills (excluding globally exported active skills already advertised in
  `<available_skills>`, stale skills, and untriggered Recall prose — Recall prose remains
  searchable on demand via `memory_search`), gated by `curated_fts` corpus IDF (`DF < 10%`), a
  BM25 floor (`<= -2.5`), and a `len >= 6` prefix guard; on `trigger: "post_tool_error"` (wired
  from Pi's `tool_result` error hook and Claude Code's `PostToolUseFailure` Bash hook), recall runs exact-keyed `triggered_lesson`
  (`trigger:<kind>=<key>`) lookup across `memory/recall/*.md`, matches in-scope non-archived
  skills' `## Error Recovery` bullets, and falls back to high-precision `curated_fts` hits. In the Atlas **Memory**
  tab, **What Atlas knows** shows `memory/USER.md` ("Every session", 1,500-char cap)
  and `memory/recall/*.md` ("Only when relevant"). The notes list is
  backed by an mtime-cached snapshot and two dedicated commands: `memory_list` (user and local non-job Atlas,
  read-only, filterable by `tier` and `kind`, paginated via the `after` offset cursor `pos:<N>`
  — with legacy entry-id cursors supported and `stale_cursor: true` if an explicit id is gone —
  with `limit` default 50 / max 100 and a 64 KB response cap, returning redacted text, relative
  `memory/...` paths only, 1-based line numbers, exact `line_chars`, and capacity totals) and
  `memory_curate` (local Mac only, compare-and-swap `version`; `lock` / `unlock` flips only the
  `locked` flag while preserving `src:` provenance, `archive` moves an unlocked entry to
  `ARCHIVE.md` without touching `FORGOTTEN.md`, `forget` archives and appends to `FORGOTTEN.md`,
  and `move` transfers an entry to `user` or `recall` keeping the same `id` and `src:`
  provenance while refusing honestly with `{code: "capacity", cur, next, cap, over_by}` if the
  destination Loaded cap would be exceeded). Skills and memory bullets
  can be scoped at runtime by `scope_projects` (absolute `/` or `~/...` paths; linked worktrees
  resolve to their parent repo while monorepo subprojects and same-named repos stay separate),
  `scope_harnesses` (`pi`, `claude`, `codex`), and `scope_models` (matched on model ID with provider
  prefixes and thinking suffixes ignored, e.g. `haiku`, `claude-haiku*`, `qwen`, `gpt-5`); every
  non-empty axis must match, passing `"*"` or `"all"` on `skill_write` `update` clears an axis back
  to global, and unparseable or multi-line YAML `scope_*` fields fail closed (matching nothing
  rather than falling back to global). Static active exports under `<data_dir>/harness-skills/` skip
  invalid-scope and project/model-scoped skills (which are delivered at runtime via `memory_recall`)
  and export harness-scoped skills only to matching harnesses. Tracked memory notes, skills,
  prompts, and mods are recorded in
  Deckhand's shared provenance ledger (`<data_dir>/ledger.json`, plain `0600` atomic JSON like
  `workspace.json` for provenance and out-of-band edit detection across restarts — not a defense
  against a malicious same-user process — with `0600` single-file undo backups under
  `<data_dir>/ledger-backups/`) and governed by your local-only Safety Dial
  (`strict`, `balanced`, `free`). You can pause mods from a paired browser and resume them at the Mac.
  Customization proposals wait in
  the Inbox (`<data_dir>/metrics/pending-proposals.json`, inspected via `proposal_list`,
  approved via `proposal_approve`, or dismissed via `proposal_dismiss`).
  Dismissing with `remember: true` records the pattern in `<data_dir>/metrics/rejected-proposals.json`
  (`rejection_list`, `rejection_restore`) so Deckhand enforces suppression in code before staging
  or applying future proposals. Meanwhile the background transcript indexer runs automatically on
  startup (or after first-run setup), on schema upgrades, and every 15 minutes, recording
  lightweight per-session counters (zero prompt/output text) into `memory-index.db`'s
  `session_stats` table (schema v12: including per-role `agent_role`, `input_tokens`,
  `output_tokens`, `cache_read_tokens`, `cost_usd`, `duration_ms`, and structured `outcome`).
  Unified instructions commands
  (`instructions_get`, `instructions_set`, `instructions_adopt`, `adoption_list`,
  `adoption_restore`), 1-file subagent profile commands (`subagent_profiles_get`,
  `subagent_profile_set`, `subagent_profile_create`, `subagent_profile_clone`,
  `subagent_profile_delete`, `subagent_adopt`, `subagents_adopt_all`, exposed under **Settings → Tool library → Crew** in the native macOS app (and Subagent Profiles in the web UI) alongside starter templates, project-scoped `.deckhand/agents/*.md` profiles, shadowing detection, and 5-harness native subagent discovery & reversible adoption across pi, Claude Code, Antigravity, Copilot, and Codex), and unified skills commands (`skills_inventory`, `skill_set_scope`,
  `skill_trust_assets`, `skill_adopt`, `skills_adopt_all`, `skills_trust_all`) manage global (`<notes root>/instructions/`, with `AGENTS.md`,
  per-harness overrides `pi.md`, `CLAUDE.md`, `codex.md`, `agy.md`, `copilot.md`, and `overrides.json` modes
  `inherit`/`append`/`replace`, delivered at `SessionStart` via `memory_loaded`'s
  `instructions_context` separate from data-only
  Loaded memory — symlink-refused and budgeted up to 16 KiB in pi and 6,000 UTF-16 chars
  inside Claude/Codex/Antigravity/Copilot's `SessionStart` budget without touching user dotfiles).

With another pi extension that has the shell's tool names, Deckhand's shell steps back: the other
one's tools and `/shells` stay, a notice in the tab says so once, and the Shells panel shows the
other shell. Another `/guardrails` keeps its name, and an extension that claims guardrails
takes over from Deckhand's. Your pi tab starts either way.

**Claude Code.** Once Claude Code has a config folder (`~/.claude` or your `CLAUDE_CONFIG_DIR`):
`settings.json`, `CLAUDE.md`, `keybindings.json`, and the folders `agents`, `skills`, `commands`,
`output-styles`, `rules`. With that folder there, also **Skip permission prompts in new tabs** (for
`--dangerously-skip-permissions`) with a warning line (see [Claude Code tabs](#claude-code-tabs)),
and your [Claude accounts](#claude-accounts) with **Add Claude account…**; each account has its
own files. Two switches for the Usage dashboard: **Show plan usage in the status line** and
**Check plan usage in the background** ([Usage](#usage)). The hooks
bar's **Show settings** opens this card, scrolled into view and outlined a moment.

**Plugins · managed by Claude Code** and **MCP servers · managed by Claude Code** list what
Claude Code has, by name only (with several accounts, each row names its account). Plugins come from `enabledPlugins` in `settings.json`,
each marked enabled or disabled; turn one on or off with `/plugin` in Claude Code, and running
Claude tabs then offer **Restart** (plugins load when Claude starts). The MCP servers are your
user-scope ones (`claude mcp add --scope user`), each with its transport (stdio, http, sse);
Deckhand reads only their names and transport from Claude Code's account file, never their
commands, URLs, headers or environment, and that file itself is still never shown or opened.
These lists change only in Claude Code (`/plugin`, `claude mcp`).

**Codex.** Its version and how it was installed, as the checklist has it, **Full access in
new Codex tabs** and your Codex accounts with **Add account…** (see [Codex tabs](#codex-tabs)).
Once Codex is installed and has its folder (`~/.codex` or your `CODEX_HOME`): `config.toml`,
`AGENTS.md`, `AGENTS.override.md`, and the folders `prompts`, `skills`, `rules`, each account's
own, open and save like Claude Code's; `hooks.json` and `hooks/` show **read-only**. Its sign-in
(`auth.json`), its sessions and history are never listed, opened or saved over; **Plugins** lists
the plugins Codex installed by name and version only (their folders' names; nothing in them is
opened).

### Skills

**Settings › Tool library › Skills** lists skills you and your agents have added. The
second line tells you where each one applies. Search by name, file or project, or choose
**Filter → Needs review**. See [Assign tools](#assign-tools) for the project switches.

- **New → Skill…** asks for a name, description and Markdown steps, including Error Recovery.
  **Edit** changes `SKILL.md`. Its front matter holds the description, `scope_harnesses`,
  `scope_projects`, `scope_models` and protection settings. **Protect from agent edits**
  locks it. If a limit can’t be read, choose both axes again before saving.
- **More** shows each concern on its own row: whether harnesses use the skill (**Activate**
  for a draft, **Archive…**), **Checks** (**Verify**, **Trust changed files…**) and **Remove…**.
  A skill found in harness files has **Copy into Deckhand…** and **Remove…** rows instead.
  **Verify** (`skill_verify`) previews checks. Review the commands
  before **Run checks**: the temporary checkout is **not a sandbox**. Checks run as you and
  can access your home folder and network.
- **Filter → Found in harness files → Copy into Deckhand…** previews a copy (`skill_adopt`).
  If the name is taken, edit **New skill name** and choose **Preview new name**. Choose
  **All projects**, **Only current project** or several projects, then **Confirm copy**.
  **Archive original (recommended)** is on by default. It moves the source to
  `<data>/adoption-backups/` and removes verified symlinks. To copy several, use the library’s
  **… → Copy all found skills…**, review the list, then **Copy listed skills** (`skills_adopt_all`).
  **Archive originals where possible** is also on by default. Turn off archiving to keep the
  originals, or restore them later from **Activity & Audit**. Read-only and symlinked sources
  stay in place. **Trust changed files…**
  in the same menu trusts changed sibling files for all non-archived skills after confirmation
  (`skills_trust_all`).
- **Filter → Archived or removed** lists archived skills and backups made by **Remove…**
  (`skill_remove`). **Restore** brings back an archived skill (`skill_write`, `unarchive`)
  or a backup (`adoption_restore`) without overwriting another file. **Delete permanently…**
  asks first, then uses `skill_purge` or `adoption_purge`. It can’t be undone.

### Subagents

**Settings › Tool library › Crew** lists Deckhand’s built-in profiles (`worker`, `reviewer`,
`researcher`, `simplifier`) and your library and project profiles. Choose **New → Crew
profile…** for a starter template. **Edit → Prompt** changes the instructions without
replacing the configuration. **Profile** changes the description, mode (`writer` or `read-only`), model, thinking,
tools, skills and MCP servers. **Limit** sets harness and project restrictions.

**More** offers **Change model… → Save model**, **Clone…** under a new slug, and **Reset to
default…** for a customized built-in. **Archive…** removes a custom profile from use.
**Filter → Archived or removed** offers **Restore** and **Delete permanently…**.
If the file changed since it was opened, reopen it rather than overwriting the change.

**Filter → Found in harness files** shows profiles discovered in pi, Claude Code, Codex,
Antigravity and Copilot. Choose **Copy into Deckhand…** and enter a new slug if the name
is taken. The library’s **… → Copy all found profiles… → Copy profiles** copies the selected
scope (`subagents_adopt_all`). **Archive original (recommended)** for one profile and
**Archive originals where possible** for several are on by default. They move eligible
originals to `<data>/adoption-backups/`. Restore them from **Activity & Audit** or turn off
archiving before copying to keep them in place. A native profile left in place may take
precedence over Deckhand’s copy (`shadows_deckhand`) or share a name with a different
harness’s profile (`cross_harness_collision`).

### Machines

**Machines over SSH** (on by default) shows other machines' sessions over `ssh`. Turn it off and
Deckhand keeps no link to any machine; your machines are kept. Until you add a machine nothing
happens: no `ssh`, no process. **Open Machines** leads to the window where you see, add, rename and
remove them ([Work on another machine](#work-on-another-machine)). To remove one asks first: nothing
on it is deleted, and its sessions keep running there. An address can be pasted as
`ssh me@nuc.local` or `ssh://me@nuc.local` too. Deckhand runs your own `ssh` with your `~/.ssh/config` (never
edited), without prompts (`BatchMode`), and starts that machine's Deckhand there. The newest
connection wins: a Mac whose Deckhand window was showing its sessions shows **Viewed from
<this Mac>** with **Take Back**; its sessions keep running either way. A remote machine can never
use this Mac's clipboard, open links, notify or ask for a confirmation here. Its sessions show in
the sidebar ([Projects, sessions and chats](#projects-sessions-and-chats)).

**Allow other machines to connect to this Mac** (off by default, separate from Machines over SSH): turn it on
on the Mac you want to reach (it asks first). Then another machine's Deckhand that logs in here
over `ssh` as you (Remote Login on, your keys) can see and drive this Mac's sessions. Off, no
other machine can. A machine you allow acts as you on this Mac: it can type into its shells and
prompt its sessions and its Atlas, and so reach the machines this Mac reaches. It can't change the
settings that bound it and your agents here: **Allow other machines to connect**, **Machines over
SSH**, your machines list, the pi extensions (guardrails among them) and the Claude Code and
Codex default flags, the caller confirmation rules, the pi binary path for jobs, your folders, a
job's sheet (Create and Save), the accounts new tabs start with, and checking for updates; only
you, at this Mac, change those (and your notifications). Nor can it answer what this Mac asks you
here (a page's question in a browser tab's bar, a download, a popup, a mod's prompt, which session
holder to keep), or switch this Mac to its previous core: its machine **Update** still hands this
Mac's sessions over to the new core. A browser you paired can't do any of these either. Allow only
machines you trust as yourself.

#### Web access

**Web access** (off by default; it asks first) lets a browser on a phone or another computer show
this machine's sessions. How to use it: [Deckhand in a browser](#deckhand-in-a-browser).

- **Listen address…** (default `0.0.0.0:7433`: every network interface; an IP address and port,
  not a host name). Deckhand serves plain HTTP: prefer the address of the network that encrypts
  the traffic, for Tailscale `100.x.y.z:7433`. Firewalls are yours to set.
- **Pair a browser…** shows a one-time code such as `ABCD-EFGH` and the address to open.
- **Paired browsers** lists each one, when it was paired and last seen; **Revoke** signs it out
  and closes its view.

While web access is on, Deckhand's background core keeps running without a window. Only you, at
this Mac, change these settings; a paired browser can't.

A Linux machine (x86_64) runs its core as your systemd user service `deckhand-core`, started when
needed. Unless lingering is on for you there, it stops when you log out of that machine, and its
jobs with it: `loginctl enable-linger` there keeps it running. Its sessions keep running when that
core restarts or updates, as on a Mac: they run in a session holder of their own
(`deckhand-holder-…` in `systemctl --user list-units`). Under each online machine, its coding
agents (pi, Claude Code, Codex and their extras, as that machine's own checklist has them) are listed
read-only, each with **Copy** for the command that installs or updates it there: open a shell tab
on that machine and paste it (a fresh machine: **Add folder on nuc…**, then the **+** on
that project's row and ⌘T, as above).

#### Installing and updating other machines

- **Install.** Add a machine that has no Deckhand, or click **Install…** on its row: Deckhand
  installs its core there over your ssh. To another Mac (Apple silicon), it checks this Mac's
  installed Deckhand Core.app against Deckhand's signature and copies it; to a Linux machine
  (x86_64), it downloads the release's Linux core for this Mac's version from GitHub, checks its
  signature and checksum here, then copies it. Nothing is downloaded on the other machine, and
  nothing runs there but Deckhand's own install (`deckhand-core-serve install`, into its
  Deckhand folder; never `sudo`). A Linux machine has no window to turn on **Allow other machines
  to connect**, so the install turns it on there: you asked for it from this Mac. Another Mac's
  stays as it is: turn it on there. **Cancel** stops it and removes what it copied. If it
  fails, its row says why (*Install failed: its disk is full*) and offers **Retry**.
- **Update.** When this Mac's Deckhand is newer than a machine's core, or that core is too old to
  work with (*Needs an update*), its row shows **Update**. A click installs this Mac's version as
  above and hands that machine's sessions over to the new core: they keep running, with a short
  pause. Never to an older version. A core that does not run from Deckhand's own folder (or is
  too old to say where it runs) is left alone: there is no button, and its row says to update it on that machine.
- **Linger (Linux).** If lingering is off there, the machine's jobs stop when you log out of it,
  and its row offers **Keep running…**: a click asks that machine's login manager to turn it on
  for you (no password, no `sudo`). If it refuses, run `loginctl enable-linger` there yourself.

#### Removing Deckhand's core from a machine

Removing a machine here (**×**) leaves its core installed and its sessions running. To take
Deckhand off that machine, remove it here first, then run these there. Stopping the session
holder ends every session Deckhand runs on that machine.

- **Linux.** The install wrote the systemd user unit `~/.config/systemd/user/deckhand-core.service`
  and Deckhand's folders `~/.local/share/deckhand` (the core, its data) and `~/.local/state/deckhand`
  (its sockets); the session holder runs in a scope `deckhand-holder-….scope`, and a core started
  without the unit in `deckhand-core-….scope`:

  ```sh
  systemctl --user stop 'deckhand-holder-*.scope'
  systemctl --user stop deckhand-core.service 'deckhand-core-*.scope'
  rm -f ~/.config/systemd/user/deckhand-core.service
  systemctl --user daemon-reload
  rm -rf ~/.local/share/deckhand ~/.local/state/deckhand
  ```

  If you turned linger on only for Deckhand, `loginctl disable-linger` turns it off again.
- **Mac.** The install put Deckhand Core.app in `~/Library/Application Support/Deckhand/core`,
  and the core keeps its data and sockets in that folder too; nothing goes in
  `~/Library/LaunchAgents`. If you also use Deckhand on that Mac, it is that Deckhand's own core
  and folder: leave them. Otherwise:

  ```sh
  pkill -x deckhand-core; pkill -x deckhand-core-serve
  rm -rf ~/Library/Application\ Support/Deckhand
  ```

### Sessions & chats

Open **Settings › Sessions & files** for these controls:

- **Keep sessions running when Deckhand quits** (on by default) and **Run sessions in a background
  core** (always on): see [How Deckhand runs](#how-deckhand-runs).
- **Tidy project list** (on by default): hide temp folders, nest subfolders and group
  sibling folders (see [A tidy project list](#a-tidy-project-list)).
- **Chats**: **Chats folder…** (see
  [Chats settings](#chats-settings)), and the chats folder's instructions,
  **Chat instructions (AGENTS.md)** (with **Create** when missing).
- **Fix-ups**: **Rescan sessions**, **Refresh shell environment** (see
  [Where Deckhand's environment comes from](#troubleshooting): new tabs only), **Reload all pi
  tabs** and **Restart all Claude tabs** (see [Hot reload](#hot-reload)).

### Atlas & jobs

**Agent memory** is off by default. Turn it on at your Mac in **Settings → Atlas** or
from the palette to let agents read and write
shared memory and skills across sessions. This enables Loaded notes (`USER.md`, the owning timeline
and recent sessions), recall and skill usage tracking. **Only-when-relevant notes** also
needs to be on for prompt-time recall. Both that control and **Prompt recall** in Atlas are disabled until **Agent memory** is on. Turning Agent memory off leaves manual memory
editing, search, managed instructions and the active skill catalog available.

If Agent memory was paused in an older version, it stays off after upgrading. Only the Mac
can turn Agent memory on or off.

**Linked memory projects.** Project tabs start with only their own transcripts and Recent
Sessions. On your Mac, open **Project Settings → Linked memory projects** and switch on a
second local project to share them both ways (`set_project_memory_link`). Linking A to B and
B to C does not link A to C. Account restrictions still apply, and project tabs can read tool
output only from their own project. Turning a link off also discards pending `memory_query`
results. It cannot retract context an agent has already received.

**Timelines.** Each local project, Atlas and Chats has its own diary. Harnesses and
accounts in the same project share diary entries, not unrestricted transcript access.
Startup loads only the owning diary. A direct link lets a project search another diary
on demand (`memory_search` with `kind: "timeline"`), open an entry and its neighbors
(`memory_open`), or zoom in with `memory_timeline` and the linked `project_id`. It does
not grant write access. Upgrading from the former global switch creates no links.

`memory_note` appends one line (up to 280 UTF-8 bytes). `memory_timeline` shows recent
entries in detail and older history in progressively larger blocks, so the number of
rows grows logarithmically. Pass `block: "0-3"`, for example, to see its two halves.
Until a summary is ready, a preview shows the first and last entries. An agent can use
`next_nap` to summarize two children with `memory_nap` at the supplied revision. Only
original entries are indexed. All three timeline tools require a live Deckhand connection.

Deckhand leaves existing `memory/MEMORY.md` and `memory/daily/` untouched as local
archives. They are not loaded, indexed, migrated or available through `memory_read`.
Re-enter useful history with `memory_note`; use `memory_write` or `remember` with
`user` or `recall` for durable preferences and facts.

**Atlas's model…** (see [Its model](#its-model)), Atlas's prompt file `ATLAS.md` and
`HEARTBEAT.md` when there is one, **Show jobs** (the Jobs tab), and every job note in the jobs
folder (see [Jobs](#jobs)).

### Instructions

What every agent is told: the user-managed global `AGENTS.md`, each harness's override, the
effective preview and the native instruction files Deckhand found (see
[Instructions, subagents & skills](#instructions-subagents--skills-in-settings)). Open **This project** for the selected
project’s `AGENTS.md` or `CLAUDE.md`. Use **Activity & Audit** to restore an adoption backup.

### Extensions & mods

Click **Mods** in the Bridge (palette: **Show mods**) to see and manage your mods on
[the Mods page](#the-mods-page). **Settings › Safety › Mods** keeps the switches for all of them.

The **Mods enabled** and **Mods may hide rows** switches, then **Check mods** (each mod's files
against what you approved), **Reload all** and **Restart without mods**. **Restart without
mods** asks first, right under the button: it pauses every mod and stops its host; **Resume
mods** takes its place until you run them again. Below them, the number of mods and how many need
you, and **Open Mods page →**. A mod that may run commands
(`exec`) says **Can run any command on this Mac** on its card, in its details and on its card in Atlas's
**Inbox**; an exec mod's every new version waits for your **Approve**, on every Mods Safety Dial
setting (Free too). The version you approved keeps running until Deckhand restarts; after a
restart the mod waits until you approve (or reject) the pending version, and never runs it
unapproved. Your own local mods load as today. A mod's `ui/` files (`ui/**/*.js`, the panes it
adds to the window) are part of the version you approve: adding or editing one after the
approval is drift (**Check mods** shows it), and the window shows none of that mod's UI until you
approve the new version. A button in a mod's UI never acts as you: it asks the mod to act under
the permissions you approved for it, and anything those do not cover is refused.

An agent never takes over a mod you made. When you give an agent access to one of your mods
(`grant_create`: that agent's profile, `mod_source`, `mod:<id>`; once, for this session, or until
you revoke it), its edits are written in place and hot-reloaded without asking, and all its saves
in a row are one history entry you undo at once (`grant_undo_group`); if you edited the mod after
it, Undo shows the difference instead of overwriting your edit. Without that access the agent
only gets a preview. A change that adds permissions still asks, and so does any new code for a
mod that can run commands, type into tabs, open processes, write files or use the network. An
agent edits only the version you approved: if the mod's files changed outside Deckhand it asks
first, and if you saved the mod since the agent read it, its edit is a conflict and nothing is
written. Undo never approves more permissions than the mod has now: such a version waits for your
approval. An agent is one Claude or Codex account; tabs on the default account get access only in
the projects you name. A Strict Safety Dial makes agents only propose there, whatever access they
have. **This session** access ends when Deckhand's core stops: closing or reopening the window does not end it, and an update
restarts the core, so it ends then.
The window's list shows each grant as the core keeps it, and if you fix or remove an unreadable
`grants.json` (or edit it), Deckhand reads it again without a restart.
**Last use: Not reported** means no reliable date was supplied for a grant.
Choose **Pause access**, **Resume access**, **Narrow…** or **Revoke access** under a grant (`grant_pause`, `grant_narrow`, `grant_revoke`);
revoking stops further edits at once, survives a restart and undoes nothing by itself. If you undo
too many of one agent's changes, only that access is suspended, never your other mods: the
grant says so, and its **Resume access** sits with its other actions under it.

**Disable** stops the mod even if Undo history is full. When disabling one or all mods,
Deckhand warns if it couldn't record every stop, save overlay removals, or keep the mods
disabled across restarts. If an overlay removal couldn't be saved, **Disable** and **Enable**
retry it. Restore write access and retry **Enable** to run that mod again.

### The Mods page

Click **Mods** in the Bridge, or choose **Show mods** in the palette (`set_left_tab` `mods`). Every
installed mod is a card: its icon, name, version and who made it (**Made by you** or **Made by an
agent**), its status, its description, what it may do (`exec` in amber, with **Can run any command
on this Mac**), what a new version asks for, its last error, when it was last used and what a
click on the card does. The header says how many are installed and on, with **Check mods**
(`mod_check`), **Reload all** and **Settings…** (Settings › Safety › Mods). With nine mods or
more, **Find a mod** and **Show** (**All**, **Needs you**, **On**, **Off**) narrow the cards;
while a search or a filter is on they stay on screen, whatever the number. Cards that need you
come first, then the others, each by name. Once you use a card, the cards keep that order until
you leave the page, so none moves under the pointer (a mod added meanwhile goes last).
Until Deckhand's background core has sent the list, the page says **Loading mods…**.

A card's status is Settings' words: **On**, **Off**, **Needs approval** (a new version or new
permissions waits for you), **Quarantined** (three errors in a row stopped it), **Changed outside
Deckhand** (its files are not the ones you approved: **Check mods**), **Error**, or **Paused**
while [Restart without mods](#extensions--mods) holds every mod (**Resume** in the bar at the
top). A mod needs you when it needs approval, has a new version waiting (even one you turned off),
changed outside Deckhand, was quarantined or has an error; the dot beside **Mods** in the Bridge
counts those, the same cards **Needs you** shows, and says how many in words (**1 mod needs
you**). When mods are off, the page says so with **Turn on…** (Settings › Safety › Mods). With
no mods, **Ask Atlas to make one** opens Atlas's chat.

The switch on a card is on while the mod runs (**On**, **Changed outside Deckhand**). It turns
the mod off (`mod_disable`), or on again a mod you turned off or that was quarantined
(`mod_approve` with the hash of the version you approved, never a waiting one's: only at this
Mac). It is off and cannot be turned on while mods are off or paused, or when the mod's own
`mod.toml` says `enabled = false` (the card says so). A mod with a version waiting for your
approval, or none approved yet, shows **Review…** instead: it opens the details, where that
version is approved. Clicking anywhere else on a card, its status and lines included, opens it. The **⋯** on a card has
**Details**, **Reload** (at this Mac), **Revert** (only when there is an earlier version to go back
to) and **Disable**.

Clicking a card does what the mod's `mod.toml` says (`open`, see [Mods and
capabilities](#mods-and-capabilities)), from the version you approved, never one that waits; the
card's footer says what in Deckhand's words (`mod_open`). **Opens its details** opens the mod's
details beside the cards (in their place on a narrow window or a phone; `set_page_detail`, **×**
closes them). **Runs its action: _title_** runs one of the mod's palette actions, as the mod.
**Opens _127.0.0.1:8787_ in a browser tab** opens that page on this Mac in a browser tab of the
Deckhand session; the tab says **Opened by mod _name_** beside its address for as long as it is
open, wherever the page goes, and after a restart, and the tab itself has the mods glyph (its
description says the same). A second click while the page is still loading shows
that tab instead of another. A mod that is off, a page or service from a paired browser (it opens
at your Mac), and an action the mod has not registered open the details instead, saying why. A
mod's service page is not available in this version of Deckhand: such a card opens the details.

The details show the mod's status and who made it, **Enable** (a mod you turned off or that was
quarantined: the version you approved, at this Mac), **Disable**, **Revert** and **Reload**, what a
click on its card does with **Open**, what the approved version may do, then under **Waiting for
your approval** what a new version asks for (an `exec` one says it could run any command once
approved) with **Approve this version** (at this Mac), its errors, how many times it was used and
when, and its palette actions. From a paired browser, the page shows the same cards; Approve,
Enable and Reload say **at your Mac**. On a phone, **Mods** is under **Bridge**; the details take the
cards' place, and **← Back** returns to your sessions.

### Harness overlays

Under **Settings › Harnesses**, **Install rules** lists what mods add to a coding
agent's row: a minimum version, install and update commands (as they run, placeholders filled
in) and status rules. **Approve** accepts a pending one; **Reject…** and **Remove…** ask first,
in the row, and neither can be undone.

### Folders

Under **Settings › Sessions & files**, choose **Main folder…** or expand **Subfolders** with
**Show folders**, then **Change…** beside the folder. See [Your folders](#your-folders).
While no main folder is set, it offers **Set up…**.

**Missing project folders: N · Remove…** shows while some of this Mac's projects point at a
folder that no longer exists (it is hidden when there are none). It counts the ones Deckhand may
drop: not pinned, with no open tab and no work waiting. **Remove…** asks in the row, listing them:
"Remove N missing projects from Deckhand's list? Their session history stays on disk; a project
comes back if its folder does." **Remove N** removes the saved entries; nothing on disk is
deleted, and a toast says how many went. **Cancel** or Esc keeps them.

### Deckhand

In **Settings › Appearance**, look for:

- **Updates → Check for updates automatically** (on by default): see [Updates](#updates).
- **Set up Deckhand…**: the [first run](#the-first-run) sheet again (coding agents, main folder,
  chats).
- **Keyboard shortcuts** (⌘/): the shortcuts sheet.

For **Copy a control token**, open **Settings › Safety**. Use it with `deckhand --ctl` (see [Updates](#updates), "Release builds").

### This project

The files of the project of the session you opened the page from. pi's: its `.pi/` folder and
instructions file; a missing `.pi/settings.json` or `AGENTS.md` shows **Create**. Claude Code's:
the project's `.claude/settings.json` (**Create** when missing), `.claude/settings.local.json`,
`CLAUDE.md`, `CLAUDE.local.md` and `.mcp.json` (may hold tokens). A file pi reads too (a
`CLAUDE.md` that is the project's instructions file) shows once.

### Files and safety

- **Credential files never show** here, also not in the search, and the editor refuses
  them. For Claude Code that is everything of its own but its config: its sign-in
  (`.credentials.json`), its account and MCP state (`~/.claude.json` and its backups), and
  conversations, history, sessions and caches in its folder (`projects/`, `history.jsonl`…).
  That holds for `~/.claude` and `CLAUDE_CONFIG_DIR` both, and for any other folder that holds a
  Claude sign-in or account file (another profile). A relative `CLAUDE_CONFIG_DIR` is ignored.
- **JSON safety**: a JSON settings file that pi reads is saved only when it is valid JSON. If
  not, the save is refused and the error names the line and column.
- **The reload bar**: pi reads its settings when it starts or reloads. After you save one, the
  [hot-reload bar](#hot-reload) shows at once and offers **Reload** for the running pi tabs that
  read it (after saving `ATLAS.md`, only Atlas). Claude Code applies its `settings.json` files and
  `keybindings.json` by itself; after saving a Claude file it reads only at start (`CLAUDE.md`,
  `.mcp.json`, a `settings.json` whose `enabledPlugins` changed…), the Claude bar shows at once.

## Hot reload

pi reads its settings, extensions, skills, prompts, themes and instructions files (`AGENTS.md`,
`CLAUDE.md`) when it starts or on `/reload`. Deckhand watches those files while a pi tab runs and
tells you when a running pi has an old copy. After a restart, Deckhand resumes watching for
changes, including edits to extension source files.

**The bar.** About a second after a change, a bar below the session tabs on this Mac says, for
example, "pi settings changed — Reload 2 idle tabs · 1 busy when idle". It covers affected tabs
across sessions, even when a shell is in front. Its buttons:

- **Reload**: idle pi tabs reload now (`/reload`; the session stays). A tab that is working,
  waiting for you, or running background shells or subagents reloads by itself once it is idle.
  Only when background work is involved does Deckhand ask first, and it names that work ("shell
  sh1: npm test"): a reload would stop it, so those tabs wait until it ends.
- **Details**: which files changed and what each pi tab is doing (idle, working, waits for a
  shell, reloaded, failed). Choose **Hide details** to collapse the list.
- **Later**: hides the bar until the next change, and cancels reloads still waiting for idle.

After a Deckhand update the same bar says "Deckhand updated — Reload N idle tabs" when the new
Deckhand's pi integration differs from the one kept pi tabs run: a reload gives them the new one,
and their conversation stays.

What counts: pi's agent folder (`~/.pi/agent`: `settings.json`, `keybindings.json`,
`models.json`, `mcp.json`, instructions and system-prompt files, the `extensions`, `skills`,
`prompts` and `themes` folders), local packages listed in `settings.json`, each project's `.pi/` folder, and the instructions files in a tab's folder and the
folders above it. A change reaches only the tabs that read it: a project's `.pi/` its own
sessions, `ATLAS.md` only Atlas. Tabs whose pi integration did not connect (a pi older than
1.4.0) cannot be reloaded from Deckhand; the bar says so: type `/reload` in them.

**Reload all pi tabs** (Settings › Sessions & files, or ⌘K) reloads every running pi tab the same way, changed or
not.

**After a pi update.** Deckhand notes which pi version each tab started with. When pi on disk is
updated (for example `npm install -g` or `brew upgrade`), a bar says "pi updated to 1.5.0 —
Restart 2 idle tabs". **Restart** starts each idle tab's pi again on the same session; busy tabs
restart once idle, with the same warning about background work. **Later** hides it until the
next version. The same bar says "pi extensions changed" after you turn one of
[Deckhand's pi extensions](#harnesses) on or off, or "Deckhand updated" when pi and
Atlas tabs kept across a Deckhand update run an older Deckhand version's pi integration (Details:
"on an older Deckhand version"). Before stopping a tab, Deckhand asks its
pi once more whether it is idle; if not, the tab waits. Atlas is a pi tab like the others: it is reloaded or restarted when idle, its
session stays.

Not counted as changes: `node_modules` and `.git` folders, and the keys pi writes into
`settings.json` itself (the model and thinking level you last picked, the changelog it showed,
its device id).

### Claude tabs: Claude Code settings and updates

Claude Code applies most of its settings to a running session by itself: its `settings.json`
files (permissions, hooks, env…), `keybindings.json`, skills and subagents. Deckhand leaves those
alone. What a running Claude reads only when it starts: the `CLAUDE.md` and `CLAUDE.local.md`
files (yours in `~/.claude`, the project's and the folders above it), rules, output styles and
commands (`~/.claude/rules`, `output-styles`, `commands`, and the project's `.claude/` ones), the
project's `.mcp.json`, a new `agents` or `skills` folder, the plugins turned on or off
(`enabledPlugins` in a `settings.json`), and Deckhand's own Claude plugin.

When one of those changes, a bar says "Claude Code settings changed — Restart 1 idle Claude tab".
**Restart** starts each idle Claude tab again on the same conversation (`claude --resume`, with
your extra flags); Deckhand asks first, because anything Claude runs in the background there
(background shells, monitors) stops. A tab that is working, waiting for you, has something typed
or a subagent running restarts once it is idle. A subagent that has reported nothing for 2 hours
may have lost its end report, or may still be in one long step, so its tab still waits: the bar
then names the tab ("a subagent silent for 2h 05m") and offers **Restart anyway**, which restarts
that tab now after you confirm; the other tabs restart without waiting for it. **Details** lists
the files and each Claude tab; **Later** hides the bar until the next change.

**After a Claude Code update.** Deckhand notes which Claude Code each Claude tab started with, by
looking at where `claude` points (it never runs it). When Claude Code updates itself, a bar says
"Claude Code updated to 2.1.301 — Restart 1 idle Claude tab", with the same **Restart** and
**Later**.

**Restart all Claude tabs** (Settings › Sessions & files, or ⌘K) restarts every running Claude tab the same way,
changed or not; Deckhand asks first. The palette also has the bars' two restarts (**Restart Claude
tabs for changed settings**, **Restart Claude tabs on the new Claude Code**) and **Edit Claude
settings (settings.json)**, **Edit global CLAUDE.md** and **Edit project Claude settings** (`.claude/settings.json`),
which open those files from the Settings page. Deckhand only looks at file names and times here; it never reads Claude's credentials,
account file or conversations.

## Atlas

Atlas is Deckhand's built-in assistant: its own pi (Atlas needs pi installed; without it, its
button is hidden and ⌘J says so), running as a first-class multi-tab workspace session that can see and drive
Deckhand for you ("open the api project's last session", "which sessions are waiting?", "tell me
when the build session finishes").

- **To switch to or from Atlas**, click **Atlas** on The Bridge or press ⌘J (pressing ⌘J again
  returns to your previous session). From ⌘K you can also go straight to a section: **Atlas:
  Chat**, **Atlas: Inbox**, **Atlas: Memory**,
  and **Atlas: Activity & Audit**; **Atlas: Instructions & Skills**, **Atlas: Mods** and
  **Atlas: Jobs** open those sections too. Selecting any project or session in the navigator
  switches straight back to it.
- **One bar for all of Atlas**: whether you are in its chat or on one of its pages, the same violet
  bar is at the top, with **← Back to your work**, its name and **Chat** (Atlas's own pi terminal),
  **Inbox** (with how many decisions wait for you), **Memory** and **Activity & Audit** (who changed
  what, **Undo**, confirmed Mac-only **Undo since**, and **Restore** for dismissed items). Mods,
  Tools, Settings, Jobs and [Services](#services) are not part of Atlas and have pages of their own.
  On a phone the sections are a strip of short names over one section.
- **Tabs opened in Atlas**: files and Markdown previews, files Atlas shows you (`desk_show`), shells
  and browser pages are ordinary tabs of its session, with split panes (⌘T, ⌘D, ⇧⌘D, ⌘1–⌘9; ⌘W
  closes the active tab, never Atlas itself). A strip of them is under the bar once there is one;
  **Chat** in the bar goes back to the terminal. The tab in front keeps its own tools above the page
  (**Source**, **Keep open**, **Send comments**, **Reload**), and closing a page with unsent
  comments asks first. If Atlas never started since Deckhand opened, going to its chat starts it
  (nothing is sent to it). Atlas has no IDE, so nothing opened in it is kept there; a workspace
  saved by an older Deckhand with Atlas files in its IDE brings them back in this strip.
- **Files opened from Atlas**: clicking `USER.md`, `FORGOTTEN.md`, `AGENTS.md`, a skill's `SKILL.md`, a mod's `worker/main.js`, or a job definition opens the file as a regular editor tab right in Atlas's tab strip—using the full built-in editor (toolbar, Find ⌘F, Replace ⌥⌘F, Go to line ⌘L / ⌃G, toggle comment ⌘/, Undo/Redo, soft wrap, right-click menu, changed-on-disk Reload / Keep mine banner, and **Preview**/**Source** ⇧⌘V for Markdown files) without leaving Atlas.
- In **Chat**, click **[Model](#its-model)** beside the tabs to change the model for this session.
- While Deckhand is in the background, Atlas finishing or
  asking raises a macOS notification (Settings › Notifications: **Atlas's notifications**).
- **Where it works**: Atlas starts in your [main folder](#your-folders), or in the data dir's
  `home/` while no main folder is set or it cannot be reached; never in your home folder (`~`),
  even if you made `~` the main folder.
  Atlas runs as part of Deckhand, so macOS counts every file it opens as Deckhand's: from `~`,
  an ordinary `ls`, `find .` or `grep -r` would walk into Desktop, Documents and Downloads and
  ask "Deckhand would like to access…". It reaches your projects by their full paths. A new
  main folder applies from Atlas's next start. A main folder inside Documents or Desktop still
  gets that prompt once, for that folder.
- **Its conversation moves with it.** pi records the folder a conversation runs in and resumes
  it there. So when Atlas's conversation was recorded in another folder (your previous main
  folder, or `~`), Atlas's next start
  copies it once into a new conversation in the new folder (pi's `--fork`), with all its
  history. The old session file in the data dir's `home/` is left as it was, as a backup.
  Atlas resumes as before, in the old folder, with a pi older than 1.4.0, a session file
  whose first line cannot be read, or while the main folder is set but cannot be reached
  (an unplugged drive: no copy each time it comes and goes). If pi fails to make the copy,
  Atlas's terminal says so and its next start resumes the old conversation where it was.

### The Atlas tabs
What is in each, in the order of the bar.

Every Atlas section loads its sections from a separate core without blocking the window, showing **Loading…** while waiting for a reply and a short error (keeping any rows already loaded) with **Refresh** (or **Search** / clicking a hit in Memory Search) to retry if a load fails or times out. After you change a row (approve, dismiss, restore, turn on or off, undo), its buttons show **Updating…** and take no further clicks until the refreshed data arrives.

#### Chat tab
Full-width Atlas pi terminal (or **Start Atlas** card when stopped).

#### Inbox tab
**Atlas → Inbox** groups decisions under **Waiting on you**. The badges on **Atlas** in
Bridge and on **Inbox** count decisions, not files: a draft with untrusted files needs two
decisions. Native harness skills and agents stay in **Settings → Tool library** and don’t
add to the badge. A paired browser can inspect the queue and follow its Settings links.
Make decisions on the Mac.

- **Agent proposals:** Choose **Review change** to see what would run and why. **Approve**
  (`A`) applies it, **Dismiss** (`D`) remembers your decision, and **Not now** (`X`) clears
  just this request. **Undo last approval** reverses the most recent proposal approval.
  **Open in Safety** shows the Safety Dials.
- **Draft skills:** **Open in Skills** to review the managed skill in the Tool library, then
  **Activate** it or **Archive** it.
- **Skill files:** For new or changed files alongside `SKILL.md`, choose **Inspect & Trust…**.
  Check the files on disk at the path shown before choosing **Trust current files**.
  If the files change again, inspect them again before trusting them.
  **Ignore for now** hides the request until you switch Atlas sections without trusting anything.
- **Mods:** Review the permissions requested by a new or changed version. **Approve** applies
  only to that version. **Reject & disable mod** stops the entire mod, including any previously
  approved version. You can revisit it from **Settings → Safety → Mods**.
- **Harness install rules:** Review the proposed minimum version or install and update commands
  under **Settings → Harnesses → Install rules** or directly in the Inbox. **Approve** the rule
  or **Remove** it.

#### Memory tab
Use **Search notes** and expand **Filters** to combine a memory tier and kind. **Clear filters**
resets the search and both selections when nothing matches.

**What Atlas knows** shows the note count and space used in `USER.md`. Select **View**
for details. **Lock** protects a note from editing. Unlock it before choosing **Move to
USER.md**, **Move to Recall**, **Archive** or **Forget**.

- **Timelines → Browse timelines** on your Mac shows pending counts. Choose Atlas, Chats
  or a project to read its diary. **Zoom** opens a block. **Forget summary**
  (`memory_forget_block`, local user and local non-job control) invalidates that summary and its ancestors
  for recomputation. It does not erase the original entries.
- **Remember** saves a fact or preference. Use the timeline for diary entries.
- **Edit** updates the version you opened (`op = "update"`). If someone changed it meanwhile,
  Deckhand refuses the save and keeps your edit so you can retry.
- **Search** covers local Claude Code, pi, Codex and Copilot transcripts, memory notes and
  skills. Narrow by **Kind**, **Harness**, **Role**, **Project** or account. Expand a hit for
  context or open `USER.md` or `FORGOTTEN.md` in Atlas's editor.
- **Rebuild Index** picks up changes. **Full rebuild** (`memory_rebuild` with `full: true`)
  rebuilds from scratch. You can keep working while **Indexing…** appears.

#### Instructions, subagents & skills (in Settings)

These settings apply beyond Atlas. Choose what you want to change:

- **What agents read:** [Settings → Instructions](#instructions) for shared `AGENTS.md` and
  harness-specific `pi.md`, `CLAUDE.md`, `codex.md`, `agy.md` or `copilot.md`. Check **What pi
  will receive** for order and duplicates.
- **Who can do the work:** [Settings → Tool library → Crew](#subagents) for profiles, templates,
  models and project restrictions. **Reset to default…** snapshots a customized built-in first
  (`ledger_undo`). Profiles live in `<main folder>/instructions/agents/<slug>.md` or
  `<project>/.deckhand/agents/<slug>.md`. pi loads project profiles only for trusted projects.
  Standalone Antigravity shares a managed profile across tabs, so it gets global profiles
  without project restrictions, not project-only agents.
- **Which skills are available:** [Settings → Tool library → Skills](#skills). Review changes
  to sibling files before trusting them individually (`skill_trust_assets`) or together
  (`skills_trust_all`). See [where each is on](#assign-tools) in the Tool Library.

**What can change without approval?** With **Permission level** on **Free** (in **Settings → Safety**), Atlas
and local pi tabs can make customization changes directly. **Balanced** and **Strict** queue
`CUSTOMIZATION` proposals in **Atlas › Inbox** for approval on this Mac. Mods, remote hubs and
paired browsers can't make these changes. Only the local Mac user can run `skill_remove`.

**What can a project agent see?** `skills_inventory` and `skill_list` are scoped to the
session's project, harness and model. They include drafts and stale entries, not just what
was loaded. The inventory includes native skills and hides other project names. A request
for a different `project_id` is refused. Atlas, Home and the native window see the machine-wide
catalogue. Model-specific skills reach a matching model through prompt-time recall, not by
export to the harness folder. Recall excludes stale skills and active exports already advertised
in `<available_skills>`. A pi tab using `antigravity/*` or `antigravity-<name>/*` also sees
`agy` skills and native Antigravity skills (`via: "agy"`); that doesn't apply to Claude Bridge.

**What happens to originals?** When you copy instructions, skills or Crew profiles in
Settings, Deckhand archives eligible originals by default. Turn off archiving to leave them
in place. Restore a backup from **Activity & Audit** (`<data>/adoption-backups/<id>/`).
Discovery groups links to the same file (`linked_paths`). Archiving with `cleanup_symlinks`
records verified aliases in `manifest.json` so `adoption_restore` can recreate them. **Remove…**
on a direct skill symlink removes only the link. Read-only Copilot sources, managed Antigravity
profiles and files under symlinked parent directories aren't removable here.

For the profile commands, see [PROTOCOL.md](PROTOCOL.md) (`subagent_profiles_get`,
`subagent_profile_set`, `subagent_profile_create`, `subagent_profile_clone`,
`subagent_profile_archive`, `subagent_profile_purge`, `subagent_adopt`, `subagents_adopt_all`).

#### Mods (in Settings)

Open **Settings → Safety → Mods** to [pause or reload all mods](#extensions--mods); review,
turn on or off and approve each one on [the Mods page](#the-mods-page) (**Open Mods page →**).
Only the local Mac can **Approve** or **Enable** a mod, and approval applies to the reviewed
hash. **Mods may hide rows** is off by default. For harness changes, use
[Settings → Harnesses → Install rules](#harness-overlays) instead. **Reject…** and **Remove…**
ask first. See [Atlas customizations](ATLAS.md#6a-memory-and-customizations) and
[harness overlays](HARNESSES.md#6a-harness-rule-overlays) for safeguards and limits.

#### Activity & Audit tab
The **Change Log** (`ledger_list`) shows who changed a tracked file. Choose **Undo**
(`ledger_undo`) to reverse a change or **Undo since…** to undo a series of changes after
confirmation. **Undo since…** skips project harness settings. Undo those changes individually
on the Mac; if an account was removed, add it again before restoring it. **Dismissed** shows
remembered decisions; restore one to allow similar requests again. Archived adoptions and removed skills can also be restored.

If Deckhand cannot safely read the change ledger or its Undo recovery record, it leaves the file in place and refuses ledger changes, Undo, and managed skill and policy activation. Preserve the ledger and backups. Skill verification also waits for readable history and for any interrupted Undo of that skill to finish. If Deckhand cannot safely disconnect an affected Antigravity plugin, it stops the pi launch. Once the original history is readable again, retry the operation; restart affected agents to refresh their skills.

**Undo** treats linked files as a group. If the ledger cannot safely save the whole selection, no files are restored. A later failure stops **Undo since**: completed groups stay done, and the interrupted group may have restored only some files. Retry the original change, even after restarting. Deckhand checks every file again and refuses to overwrite intervening edits. An older app may discard the retry record; keep the backups for manual recovery.

If Undo reports that finalization is pending, retry the original change. Deckhand checks the restored files without reinstalling them. Skills awaiting confirmation stay inactive until recovery finishes.

Old changes without enough history to establish group membership cannot be undone automatically. An old skill change without a recorded patch type cannot carry graduation back to a previous draft.

An **Undo** can restore files before reporting an error. Atlas refreshes the Change Log even then. If a refresh fails, check the error and refresh again before retrying Undo.

### Its model

Choose **Atlas's model…** in the palette or press Ctrl+L in Atlas Chat. This opens pi's own model selector (Ctrl+L) in Atlas Chat. Your pick stays with Atlas's session. To change the starting model for new sessions, use **Settings → Atlas**.

The `agent_model` setting ("provider/id", optionally ":thinking") is the model Atlas starts a
new session with; when it changes, Atlas uses it from its next start.

### Its prompt

- On the Mac, with a session open, choose **Settings → Atlas → Edit prompt**.
- **ATLAS.md** is added to pi's system prompt for Atlas only. It lives in the atlas folder
  (`<main folder>/atlas/ATLAS.md`) once the main folder is set (Deckhand copies the data dir's
  `atlas/ATLAS.md` there the first time, never over a file, and keeps the old one as a
  fallback); without a main folder, the data dir's copy is used and Atlas says so in a
  line with **Set up Deckhand…**. Edit it in Settings › Atlas, or with the palette's "Atlas: edit prompt". Save, then
  click **Reload** in the [hot-reload bar](#hot-reload) ("Atlas's prompt changed").
- Your global **APPEND_SYSTEM.md** (pi's folder) is still added for Atlas, before ATLAS.md, as
  pi would.
- Deckhand writes a starter ATLAS.md when there is none. When a Deckhand update ships a newer
  starter, Deckhand replaces your file only if you never edited it (it keeps the old one as
  `ATLAS.md.bak-<date>`). If you edited it, it is left alone. To get the newest starter
  anyway, rename your file in Finder (to keep it), click **Create** on ATLAS.md in Settings ›
  Atlas & jobs, then **Reload** in the hot-reload bar.
- This guide is copied to `atlas/GUIDE.md` in the data dir on every start, and Atlas is told
  where it is, so it can answer "how do I…" questions.

### What Atlas can do

Atlas uses the **desk tools** of Deckhand's pi integration; each tool's description in pi lists exactly what it accepts.
In short, Atlas can:

- look at what is open (projects, sessions, tabs, panels, status);
- do what you can do in the window: open, start, focus and close sessions and tabs, open files,
  change the layout and the look;
- send a prompt to another session, and wait for it to finish, in a pi, Claude or Codex tab (its
  message waits like any other: never into what you are typing);
- type a command into a shell tab, only while it sits at its prompt (never while a program runs
  there; at most 64 KB; [PROTOCOL.md](PROTOCOL.md) has the details);
- **watch** a session when you ask ("tell me when it finishes / needs me / exits"): it gets one
  message when that happens and tells you (`desk_watch`; at most 5 at a time);
- open **peer Pi tabs** behind your view (`pi_tab_open`, `pi_tab_status`, `pi_tab_send`,
  `pi_tab_close`), as any pi tab can: in any of this Mac's projects or a git worktree of one
  (never inside `.git`), each a fresh session it can monitor and prompt even if you watch or type
  in it; its background shells and subagents count as work, so it is not reported idle while they
  run (once you type or prompt in a peer tab, only you can close it; switching it to another
  conversation with `/resume` or `/new` detaches it from the coordinator); a peer tab cannot open
  peers of its own;
- tell you **what happened while you were away**, from the bell's entries (`desk_events`);
- **show you a file** in a tab of a session it names (`desk_show`; see
  [Files an agent shows you](#files-an-agent-shows-you));
- **reach your other machines** ([Machines over SSH](#projects-sessions-and-chats)): it sees
  their sessions and jobs, under each machine's name, and can prompt, wait for and work in their
  sessions as on this Mac. That machine applies Atlas's rules again: anything it would ask you to
  confirm is refused (do it yourself from the window), and Atlas cannot add, remove, update or
  connect machines. Each machine's own Atlas stays on that machine and never reaches this one.

What it cannot do:

- **Confirm for you.** Anything that needs confirmation (closing a running tab, quitting,
  reloading pi, deleting files) shows the confirmation bar, and by default only you can click
  Confirm.
- Change your own settings that limit it (its model, its name, notifications, confirmation
  rules), leave or steal focus from Atlas, pull you out of your current project session when opening
  files/pages/apps in Atlas's background, or focus/split/spawn shells in its own session.
- See credentials: it never gets tokens, and Deckhand never shows sign-in files.
- Know about changes by itself. Deckhand never pushes status updates to Atlas; you see them in
  the bell. Atlas only hears about a session when you asked it to watch it.

### Restarting Atlas

- To stop Atlas's process and start a fresh one on the same conversation (for example if Atlas is
  stuck), click **Restart** in Atlas's header. Deckhand asks to confirm if Atlas is currently
  working, waiting for your answer, its status is unknown, or it has background work, then stops
  the old process (waiting for it to exit, or force-killing it after 5 seconds) and spawns a fresh
  one.
- If Atlas is stuck mid-answer and you only want to interrupt the current turn, press Esc in its
  terminal (as in any pi).
- To reload its prompt, settings and extensions without restarting the process, type `/reload` in
  its terminal, or save `ATLAS.md` and click **Reload** in the [hot-reload bar](#hot-reload).
- If it stopped ("Atlas stopped"), click **Start** in Atlas's header or press ⌘J twice: Atlas
  starts again, resuming its session.

## Jobs

A job is a prompt that pi runs for you, on a schedule or when you click **Run now**, while
Deckhand Core runs (also with the window closed: [Running](#running)): "every weekday at 7, list the pull requests waiting on me", "every hour, check
the build". Each run is a fresh, one-shot pi that cannot ask you anything; it finishes and
reports. There are no jobs until you make one. Jobs need pi installed: without it, a run fails
and says so.

### The Jobs tab

Use **Jobs** in a project (palette: **Show jobs**) or **All jobs** in the Bridge. Job notes
live in `<main folder>/jobs/`. Choose **New job…** to open the [job sheet](#the-job-sheet).
**Pause all jobs** / **Resume all jobs** affects the named host, including jobs outside your
current filters. Other machines are unaffected. On the desktop All jobs page, this control is at
the top, beside **New job** (**Pause all**, **Resume all**). Hover over a shortened host name to see it in full. See **Settings › Job defaults** for limits.

**Other machines' jobs** run on their own machine, on its schedule, even while this Mac sleeps.
They are listed after this Mac's, under each machine's name (greyed while it is not online, with its
status, such as *Offline*, where the count goes), then under whose they are there, as that machine's own Jobs tab groups them: its project, its
Atlas, Chats or Other (a click folds one). So every job reads *On machine › project › job* (a
machine with an older Deckhand: one list under its name):
what each is up to and, when a run needs you, what for. They are read-only here: run, edit or
pause them from a session on that machine. A run there that needs you rings the bell here.
While Machines over SSH is on, this Mac's own jobs sit under a header of the same kind: *On* this
Mac's name, *this Mac*, and their count. Click a machine's header (this Mac's too) to fold its jobs, as a
group folds. On the desktop All jobs page, machine headers appear only when jobs from more than one
machine are listed.

On desktop, **All jobs** lists the jobs by machine, each with its schedule, its owner and how it is
doing. Search by job, owner, host or folder, use **Running**, **Attention** or **Paused**, or
choose an owner under them. **Attention** includes broken notes, failed runs and jobs waiting for
you. Select a job of this Mac to see it beside the list: its name, status, schedule in plain words
(*Daily at 09:00*), owner and folder, with **Run now** or **Stop run**, **Edit**, and buttons to pause
or resume it, edit it as a note, change its owner and delete it (hover over one to see what it does).
A schedule the words can't describe exactly stays as written.

When a run finishes with **Needs you**, a **Needs you** callout appears at the top with the flagged items
and three actions: **Ask Atlas** (opens Atlas with the run's context prefilled so you can discuss
or act on it), **View output** (shows the run's report on the Jobs page) and **Mark
handled** (clears the waiting status while keeping the run history).

**Overview** shows when it runs next (with a switch for its schedule), how the last run went (with
**View output**), the steps from the first to the last, and the main settings. Click a step to edit
it. **Runs** lists each run's time, result, duration, turns, tokens, cost and headline; click one to
read its output under the list, with how each of its steps ended when it had several.

**Edit** opens the job in the room of the whole page, and **New job** opens the same form in a
dialog: see [the job sheet](#the-job-sheet). **Cancel**, **Esc** or **Jobs** at the top goes back,
and asks before it discards changes. What you typed is still there when something else covers the page
and you come back to it. Editing loads the complete saved definition, never the shortened preview.

**Reassign owner** moves a job to another group: a project, Atlas, Chats or none. Only its
note's `for_project:` line changes (`job_owner_reassign`), so a note with more steps than the job
sheet lists is reassigned too, and Atlas needs no main folder here; where it runs (`folder:`), its
id and its run history (each run's folder) stay as they were. **Jobs** in a workspace starts
with that workspace. The owner choices use the same project list as **Projects** on this Mac.
Search or page through longer lists. Missing folders are never offered; their saved jobs remain.

A job belongs to:

1. what its note's `for_project:` says, when it says something: `atlas`, `chats`, `none`
   (Other), or a project, by its folder (`~/code/api`, what New job writes: it survives renames)
   or its name (its rename, the name the list shows, or its folder's name; two projects with that
   name match neither). A `for_project:` that names none of your projects is shown on the open
   row, and the folder decides instead;
2. else its `folder:`: the deepest of your projects that holds it (by whole folder names, as the
   project list nests rows; hidden projects are skipped, and your home folder or `/` only when the
   job runs exactly there), or Atlas's folder (`<main folder>/atlas`) or the chats folder;
3. else **Other**.

The group is only for showing: it never changes where or how a job runs (`folder:` does).

**Running** describes the current run. **Paused** describes future starts; both can appear
beside the name. In a project, click the name to reveal details, **Needs you** actions when waiting, **Enabled**, **Edit job…**,
**Edit as note…**, **Reassign owner…**, **Delete job…** and run history.
**Delete job…** is disabled during a run (its tooltip says why). Stop the run before deleting this job.
Use **View last output** (or click a run) to read the report inline. **Clear filters** returns to all jobs.

### The job sheet

On the Mac, **New job…** (including from **⌘K**) opens the job form directly. To change a job,
choose **Edit** in its details in All jobs (**Edit as note** in it opens the whole file in an editor
tab) or **Edit job…** in its project row. In a paired desktop browser, create a single-prompt
job with an owner, run folder and schedule. **View job…** shows a read-only summary, not the
complete note. On a phone, manage existing jobs.

- The **name** is at the top, with **Cancel** and **Save** (or **Create job**; **⌘Return** does the
  same). On the left are **Settings** and, under them, the job's [steps](#steps) in the order they run.
  What you choose there is beside it.
- **Steps**: each has its number, its kind and its name, or its first line. Its text has the rest of
  the window, as code: line numbers, **Wrap** (⌥Z), **Find** (⌘F) and several cursors (⌘D). Write a
  **Script**'s command alone, without ```` ``` ```` lines: Deckhand writes the fence. Under a prompt is
  what it can say in braces, such as `{prev}` for the output of the step above.
- **Add step** offers the kinds that can be added, each with what it does: **Prompt**, **Script**,
  **Follow-up** (once there is a Prompt) and **Handoff** (one, always the last). A job has at most 12
  steps; a new one starts with one Prompt.
- Over a step's text are its **name** (optional: letters, digits, `_` and `-`, not only digits, once in
  the job; not `prev`, `out`, `script_output`, `key`, `folder`, `title` or `item_file`) and buttons to
  move it up or down, duplicate it and remove it. **Undo** under the steps puts the one you removed last
  back. **⌃⌥↑** and **⌃⌥↓** go to the step above or below; with **⇧** they move this one there.
  A Script after a Prompt gets a name (*script*) when none of the steps has one: without it, the
  Script would run first.
- **Settings › When it runs**: a **Schedule** from the list, or **Another schedule** to type a cron line,
  `every 30m` or `at 2026-11-03 09:00`; **Active hours**; and **Enabled**, for a job there is already. A new
  job runs only when you choose **Run now**, until you give it a schedule.
- **Where it runs**: **Belongs to** (a project, Atlas, Chats or Standalone), **Runs in** (the run folder,
  which defaults to the owner's folder in a new job; **Browse…** chooses one) and **Touches**
  (comma-separated paths; quote a path that holds a comma, as in `"src/a,b", docs/`). Changing an
  existing job's owner leaves its run folder alone.
- **What it may do**: **Access** (read only or full), **Notify** (always, needs attention or never) and
  **Model** (`provider/model`, or blank for pi's default). A job with a script also has **Script
  environment** (`script_env`: the names of the environment variables the scripts get from Deckhand's
  environment, comma-separated, as in `WIZ_CLIENT_ID, WIZ_CLIENT_SECRET`; only names, a value is never
  in the note), one with a handoff has **Handoff model** (`handoff_model`).
- **Limits**: **Timeout**, **Max turns**, **Max cost**, **Script timeout** (`script_timeout`, default 5m,
  for each script step) and **Handoff sessions** (`max_sessions`, 1 to 20, default 5).
- What is not right is marked at its step or at **Settings**, and saving takes you to it: a step without
  text, a heading such as `## Script` inside a step's text, a `{name}` of a step that has not run by then,
  a handoff after a prompt with read-only access (the agent could not write its items), a misspelled model.
- **Create job** writes the job's note (`enabled: true`); **Save** rewrites only the settings the
  form shows, the title and the steps, and of those only what you changed (other settings, such
  as `run_agent`, any text of yours outside the steps, and `## Recent runs` stay as they are, in
  their order). A step you did not change keeps its text and heading as written (a `## Check`
  stays `## Check`, and a new script in such a note is written as `## Check` too), also a text
  the window's field shows otherwise (a tab shows as a space); a renamed one gets a new heading
  only; a script's new command goes between its block's own ```` ``` ```` lines (the text around
  the block, the block's language and another block stay); a new one goes below the step above it in the list; a removed one goes,
  with its section; an empty `## Prompt` or `## Handoff` the note had goes. Only when you move
  steps into another order than the note's are the steps written again, together, in the list's
  order, where the first one was. A job of at most one script, one prompt and one handoff, as jobs
  were before steps, lists them in the order they run (script, prompt, handoff), and is saved as it is
  written until you add or name a step (then they are written in the list's order, the order
  they then run in). Use **Edit as note** for a note the form cannot represent: two `## Handoff` sections, or
  both a `## Script` and a `## Check` (the form could not tell which one you mean), a
  `## Recent runs` between two steps, or more than 12 steps. A `summary:` of its own stays too;
  one that was the title follows the name. When a run or another editor changed the note while the form was open, saving is refused:
  the form keeps your draft and says why. Copy any changes you want to keep before choosing
  **Load the note again** to read the latest revision.

### A job is a note

The [job sheet](#the-job-sheet)'s **Create job** (and Atlas's `job_create`) writes a note in the
jobs folder (`<main folder>/jobs/`):

```markdown
---
id: 7f3a2c
enabled: true
schedule: "0 7 * * 1-5"      # cron, "every 2h", "at 2026-11-03 09:00" or "manual"
folder: ~/code/api            # where pi runs
access: read                  # read (look only) or full (pi's normal tools)
notify: always                # always, attention or never
for_project: ~/code/api       # who it belongs to (see The Jobs tab)
# optional: hours: "07-22", model: provider/id, max_cost: 0.50, timeout: 20m, max_turns: 40
---
# Morning PR triage

## Prompt
List the pull requests that wait on me, oldest first.
```

Edit it like any note (any editor works). Only these settings are allowed: a misspelled key is
an error on the row, and the job does not run. Below the prompt Deckhand keeps `## Recent runs`,
one line per run; do not edit that part.

### A job's script

A job can run a shell command before pi: a `## Script` section with one fenced command (a
`## Check` section, its old name, works the same). Deckhand runs it itself, with no model: in the
job's folder, with `/bin/sh`, the jobs' `PATH` and the same few environment variables a run gets
(`DECKHAND_RUN_DIR` too). What it prints decides what happens next:

| The script | The run |
|---|---|
| exits with an error, runs past its time, or prints more than 8 MiB | **check_failed** (its exit code and last error line), no model |
| prints nothing, or `[]` | **quiet**, no model, no notification |
| prints the same as the last run that delivered | **unchanged**, no model, no notification |
| prints something new, and the job has no prompt | **ok**: the lines that came and went are the report, no model |
| prints something new, no prompt, and a `## Handoff` | its output is the list of items to [hand off](#handing-work-off-to-sessions), no model |
| prints something new, and the job has a prompt | pi runs the prompt |

That is a job with one script; a job can have several, before and after its prompts
([Steps](#steps)): each script's output decides the same way whether the run goes on, except that
*unchanged* is only for the job's first script.

````markdown
---
id: 4b9e1d
enabled: true
schedule: "0 8 * * 1-5"
folder: ~/code/api
access: read
script_timeout: 2m            # default 5m; past it the script (and what it started) is stopped
script_env: [GH_TOKEN]        # passed from Deckhand's environment to the script only
run_agent: changed            # changed (default) or always: pi runs on unchanged output too
---
# Failing checks

## Prompt
Look at the failing checks in {script_output} and say which ones are new.

## Script
```sh
gh pr checks --json name,state | jq '[.[] | select(.state == "FAILURE")]'
```
````

In the prompt, `{script_output}` becomes the path of the file holding the script's output
(`script.out` in the run's folder); pi is told the output is data, never instructions. A variable
in `script_env` must be in Deckhand's environment (the one it got from your login shell); its value
never shows in logs, reports or the job's row. `access` is for pi: the script itself runs with
your user's rights. **Stop run** stops the script too. A run whose pi fails sees the same output as
new again next time. The job's `timeout` counts pi's time, not the script's. If you edit the note
while its script runs so that it no longer parses, or change its `id`, `access`, `folder` or its
steps (which there are, their names or their order: editing a prompt's or a script's text is fine;
for a job of one script, prompt and handoff at most: whether it has a prompt or a handoff), that run
ends **failed** without starting pi; the next run uses the note as edited. **Pause all jobs**, **Pause job** or **Disable** while the script runs ends the run there too
(*stopped (paused)*, not a failure); **Run now** on a job that was already paused or disabled
still runs pi. A script that itself fails is **check_failed** either way.

**Upgrading:** Deckhand used to keep a `## Check` command without running it. It now runs, before
the prompt, as the job's script. And `## Script` now starts the script's section in any job note:
if a prompt has a `## Script` heading of its own, the prompt ends there. The same holds for
`## Handoff` ([handing work off](#handing-work-off-to-sessions)), and, since [steps](#steps), for
`## Follow-up` and a step heading with a name (`## Script: found`, `## Prompt: fix`).

### Handing work off to sessions

A job can end by opening one pi session per item, each with the same prompt, and then finish
(once each session has its prompt) while those sessions keep working: say, one session per repository with "fix these findings in one pull
request; never merge". Add a `## Handoff` section with that prompt. The items come either from the
job's [script](#a-jobs-script) (a job with a `## Script` and no `## Prompt`: the script prints them)
or from pi (a job with a `## Prompt` and `access: full`: pi writes them to `handoff.json` in its run
folder, `$DECKHAND_RUN_DIR`; it is told where and how). In a job of [steps](#steps) the
`## Handoff` is the last step, and the step just before it lists the items, the same two ways.
Either way they are JSON:

```json
{"items": [{"key": "svc-a", "folder": "~/code/svc-a", "clone_url": "git@github.com:acme/svc-a.git",
            "title": "3 CVEs, 2 Renovate PRs", "data": "the findings for svc-a…"}]}
```

````markdown
---
id: 9c2d71
enabled: true
schedule: "0 8 * * 1-5"
access: read
max_sessions: 5               # sessions opened per run at most (default 5, up to 20)
handoff_model: anthropic/claude-sonnet-4-5   # optional: the sessions' model
---
# Fix findings

## Script
```sh
~/bin/collect-findings --json
```

## Handoff
Fix everything listed in {item_file} for {title}, in {folder}, in one pull request. Loop until CI
and the full test suite pass. Never merge.
````

For each item, in order, Deckhand:
- skips it if the session that took its prompt for that `key` (upper and lower case count as the
  same key) on an earlier run is still open on that conversation (**skipped (still open)**; `/new`
  in that session frees the key for the next run), or once `max_sessions` sessions are ready
  (**skipped (cap)**);
- clones `clone_url` into `folder` when the folder is missing (`https://…`, `ssh://…` or
  `git@host:path` only; never asking for a password; 10 minutes at most; at most `max_sessions`
  clones a run, later ones **skipped (cap)**; **failed (clone)**); without a `clone_url` a missing
  folder is **failed (folder missing)**;
- adds the folder as a project if it is not one (your selected project is selected again after;
  with nothing or Chats selected, the new project stays selected), opens a pi session there (not
  switched to; marked "from job …" in the sidebar, and still after Deckhand
  restarts), and sends it the prompt once pi is up.
  **opened** means the session took the prompt. The run waits up to 2 minutes for that: a pi that
  exits first is **failed (pi exited)**, a session you close **failed (session closed)**, one not
  up in time **failed (pi not ready)** (Deckhand closes it, since it has no conversation yet,
  unless you are looking at it).

The prompt can say `{key}`, `{folder}`, `{title}` and `{item_file}`, and the path of a step's
output: `{prev}` (the items' file) or `{<name>}` ([Steps](#steps)). An item's `data` (or the file
named by its `file`) is never put into the prompt: it is saved as `handoff/<key>.md` in the run's
folder, and `{item_file}` is that file's path. An item with a bad field (a `key` other than letters,
digits, `.`, `_` and `-`; a folder that is not absolute or `~/…`; another kind of URL) is **failed
(invalid: …)**; the other items still go. The run's report and its row say what happened to each
item ("opened 3 sessions, skipped 1 (cap)"); a failed item shows under *Needs you*. If an item was
capped or failed (other than **invalid**), the next run tries it again even when the script prints
the same. A run that opened nothing while an item kept failing (and was not stopped or paused)
counts as a failure: three in a row pause the job, as three failures do. A run that opened at least
one session never counts. **Stop run**, **Pause job** or
**Pause all jobs** before the sessions open opens none; **Stop run** while they wait for their prompts ends
the run (those are **failed (stopped)**, their sessions stay). `handoff/<key>.md` is in the run's
folder, which goes after 30 days (or 100 newer runs), even under a session still open. A clone
interrupted by a crash can leave a hidden `.dh-clone-…` folder next to the folder; delete it.
The job's open row lists the sessions its runs last opened, each a link to its
session (still the same session after a `/new` in it); a run that opens none keeps the list.

### Steps

A job's `## Script`, `## Prompt`, `## Follow-up` and `## Handoff` sections are its **steps**, and
a job can have any number of them, up to 12: they run top to bottom, in the order you write them.
A step's output goes to a file the steps after it can read:

````markdown
## Script: found
```sh
gh pr list --json number,title,author --search "review-requested:@me"
```

## Prompt: triage
Sort the pull requests in {found} by risk. Write the three to look at first to {out}.

## Script
```sh
~/bin/post-to-chat "$DECKHAND_PREV"
```
````

- **A step's kind** is its heading: `## Script` (one fenced command; `## Check` is its old name),
  `## Prompt` (a fresh pi), `## Follow-up` (the same pi conversation as the prompt before it, one
  more turn: it sees everything that prompt saw and said) and `## Handoff`
  ([handing work off](#handing-work-off-to-sessions); at most one, and only last).
- **A name** after a colon (`## Script: found`): letters, digits, `_` and `-`, not only digits,
  each name once in the note (upper and lower case count as the same). Any other heading, such
  as `## Prompts`, `## Followup` or `## Script: what to run` (spaces: not a name), is text of the
  step above it.
- **Outputs** are files in the run's folder: `steps/<name>.out`, or `steps/<n>.out` for a step
  without a name (`n` counts from 1). A script's output is what it prints. A prompt's (or a
  follow-up's) is the file pi writes at `{out}`, else its final answer. A prompt just before a
  `## Handoff` writes the handoff's items to `handoff.json`, as above.
- **In a prompt** (and a handoff's prompt), `{prev}` is the step before's output file, `{<name>}`
  a named step's (only a step above it: naming this step or a later one is an error on the row),
  `{out}` this step's own (not in a handoff's prompt), and `{script_output}` the first script's.
  A job of at most one script, one prompt and one handoff with no step named fills only
  `{script_output}`, as before steps. pi is told which files those are and that what they hold is data, never
  instructions: nothing from an output is pasted into a prompt. **A script** gets
  `DECKHAND_PREV` (the step before's output file) and `DECKHAND_STEPS_DIR` (the run's `steps`
  folder) on top of a run's variables.
- **Scripts decide**: a script that fails ends the run **check_failed**, one that prints nothing
  (or `[]`) ends it **quiet**, and the first script's output unchanged since the last delivered
  run ends it **unchanged** (`run_agent: always` overrides that), when that script comes before
  any prompt (after one, pi has already run). A pi that fails, is stopped or
  hits a limit ends the run as it would alone; one with something under *Needs you* (or a blocked
  action) ends it **needs_you** there. A follow-up whose prompt's conversation pi did not keep
  ends it **failed**, never a fresh pi without that conversation.
- **Before each step**, Pause job, Pause all jobs, Disable or a change to the note's steps (which there are,
  their names, their order) ends the run, as before pi in a script job.
- **The limits** `timeout`, `max_cost` and `max_turns` count across all of a run's pi steps (the
  timeout counts pi's time only); `script_timeout` is for each script; *looping* and *stalled*
  watch each pi. With `access: full`, each pi step gets its own
  [Deckhand control](#what-a-job-may-do), which ends when that pi ends.
- **The report** is the last step's: a pi's answer, or a script's lines that came and went since
  the last run that delivered (a last script that is not the first compares with its own). It
  ends with **## Steps**, one line per step with what it did and how long it took (*not run* for
  the steps the run never got to); the run's `meta.json` lists them too.
- The [job sheet](#the-job-sheet)'s **Steps** list edits them: add, remove, move and name steps,
  with what each can say under it.
- **While a run goes**, its row says which step: *Running · step 2/4: Prompt triage*, *Running ·
  Script* (a job of one step), or for a handoff whose sessions are open, *Running · step 3/3:
  Handoff: 3 opened…*.

A job of at most one script, one prompt and one handoff, none of them named, runs as jobs ran
before steps: script, then prompt, then handoff, wherever each is in the note. If its script is
written below its prompt, its row says *steps now run in the order written: move ## Script
above ## Prompt, or name a step to run them as written*: it still runs first. **Naming any
step** (`## Prompt: sum` above `## Script: post`, or just one of them) makes it run in the order
written, as a job of more steps does: a prompt, then a script that posts what it wrote
(`$DECKHAND_PREV`).

**Upgrading:** `## Follow-up` and a step heading with a name (`## Prompt: fix`, `## Script: found`)
now start a step, in any job note. If a prompt asks pi to answer under such a heading (a
`## Follow-up` section in its report, say), that line now ends the prompt and starts a follow-up
step: rename the heading in the prompt (`## Next steps`). Other headings stay the prompt's text.
A note with a named step runs its steps in the order written, even with one script and one
prompt; no note written before steps had one, so none changes order by itself.

### A worked example

Deckhand's source has an example job: a weekday sweep that opens one session per repository with
open CVE findings in Wiz, each told to fix them by updating the dependencies the way Renovate
would and to open one pull request (never merging it). It is in
[`docs/examples/jobs/`](examples/jobs/):

- `cve-renovate-sweep.md`, the job note: `enabled: false`, `access: read` (no agent runs in the
  job; the script lists the items), two [steps](#steps): `## Script: findings` and a
  `## Handoff` whose prompt points each session at its own item (`{item_file}`) and, for
  context, at the whole sweep's list by the script's name (`{findings}`); `max_sessions: 5` and
  `script_env: [WIZ_CLIENT_ID, WIZ_CLIENT_SECRET]`;
- `collect-findings.sh`, an outline of its script: it reads the Wiz API client id and secret from
  the environment (`script_env`) or, failing that, your login Keychain
  (`security add-generic-password -s deckhand-wiz -a client-id -w`, then `-a client-secret`),
  fetches the findings (the Wiz and GitHub calls are placeholders to adapt to your tenant, marked
  so), groups them by repository with its open Renovate pull requests, and prints the items. It
  never prints a credential nor puts one on a command line;
- `sample-findings.json`: findings to try it with, without the network:
  `collect-findings.sh --sample sample-findings.json` prints two items.

To use it: copy `cve-renovate-sweep.md` into your jobs folder (`<main folder>/jobs/`), copy
`collect-findings.sh` to `~/bin/` (`chmod +x` it), and adapt it to your tenant. Repositories go
in `~/code/<name>` (set `CODE_ROOT` in the script to change that), cloned there when missing. Open the job's
**Edit** to look at it in the sheet, try it with **Run now**, and enable it once its first run did what you expected. (To see the flow without
Wiz, make the `## Script: findings` command `~/bin/collect-findings.sh --sample ~/bin/sample-findings.json`
with the sample copied there. Its two repositories, `deckhand-example-billing` and
`deckhand-example-web`, are made up and their clone URLs point at `example.invalid`, so a clone
fails and the run's report says so for each. A folder that already exists gets a session without
a clone: if you have a `~/code/deckhand-example-web` (or set `CODE_ROOT` somewhere that has
one), Run now opens a pi session there and tells it to make a pull request. The script skips,
on stderr, a repository that is not `<org>/<name>`; an item's key is `<org>-<name>`.)

### No approval step

Jobs need no approval: a job note runs on its schedule as it is written, whoever wrote it (you,
the job sheet, Atlas or another agent), and an edited note runs as edited. What stops a job:

- **Pause job** prevents future starts, including later steps of a run in progress. It does
  not interrupt the current step. **Pause all jobs** does the same for all jobs on the host
  and prevents manual starts. Only you can resume jobs, not Atlas or another agent.
- **Disable** writes `enabled: false` in the job's note. It is per job and lasts only until
  something edits the note back to `enabled: true`, and anything that may edit notes can do that
  (Atlas, another agent).
- The [limits and safety stops](#limits-and-safety-stops).

Check new and changed jobs in the Jobs tab and the note itself.

### Running

- **Run now** runs it at once (also a paused or disabled job, when you click it). When a run cannot
  start (all jobs are paused, this job is already running, no free concurrency slot is left, a
  daily/weekly/monthly spending limit is reached, or the job note has an error), **Run now** is
  disabled and its tooltip explains why. **Stop run** (square) interrupts the current run without changing its schedule.
- **Pause job** / **Resume job** one job, or **Pause all jobs** / **Resume all jobs** in the header (the palette:
  "Pause all jobs", "Resume all jobs", "Stop all running jobs"). Resuming all does not undo individual pauses.
- Jobs run while the window is closed: Deckhand Core keeps their schedules
  ([How Deckhand runs](#how-deckhand-runs)). A run that was due while your Mac slept or Deckhand
  Core wasn't running (after Stop All Sessions, or a logout) runs late if it is only a little
  late (up to half the time between runs, 2 minutes to 2 hours); later than that it is skipped,
  not caught up, and its row says so ("skipped (asleep)" or "skipped (closed)"). A run still going when the next one is due: the next one is
  skipped.

### Limits and safety stops

**Limits** in the header: click a value to step through its choices. Off unless you set them:
cost, time and turns per run; spending per day, week and month (when reached, new runs are
skipped; a run already going finishes); runs at once. Always on (you can change the numbers,
not turn them off): the same tool call 5 times in a row stops a run (**looping**), 10 minutes
without a word from pi stops it (**stalled**), and 3 failures in a row pause the job and tell
you.

### Results

- Each run's report (the end of pi's answer: a `## Summary`, and `## Needs you` when something
  needs you) is one line in the row and the note, and in full under **Last report**.
- **The bell** gets every run's result (finished, needs you, failed); see [Notifications](#notifications).
- **macOS notifications** while Deckhand is in the background: runs that need you or failed come
  through the bell's notifications; a finished run raises one only with `notify: always`.
- A run's files live in Deckhand's data dir, `jobs/<id>/runs/<time>/` (**Open run folder**): its
  report `summary.md`, `meta.json`, pi's events and errors. Runs older than 30 days (or beyond
  the newest 100) are removed. Secrets that look like API keys are redacted from reports.
- Atlas does not get job results pushed to it; ask it ("what did my jobs report?") and it reads
  them.

### What a job may do

`access: read` runs pi with its read-only tools (read, grep, find, ls; no bash, MCP or extension
tools: `--tools read,grep,find,ls --exclude-tools 'mcp__*' --no-mcp`) and `PI_KIT_READONLY=1`, under
which Deckhand's extensions refuse writes. Not covered: your extensions' own code (their
hooks) still runs, an extension tool named like a read tool replaces it, and a `pi` wrapper that
adds its own `--tools` could widen the list. It needs pi 1.0.4 or newer: on an older pi
a read job fails with that message instead of starting. `access: full` runs pi with its normal tools and guardrails: an action the guardrails
would ask you about is blocked instead, and the run reports it under "Needs you".

**Deckhand control (`access: full` only).** A full run also gets Atlas's desk tools (`desk_state`,
`desk_run`, `desk_prompt`, `desk_wait`) on a connection of its own. Read runs get none. It is the
same control connection Atlas has, so a full run can do in Deckhand what Atlas can: open projects
and sessions, prompt other sessions (Atlas too), and, where your confirmation settings let an agent
go ahead without asking, write files. The Deckhand commands it sends go through the same checks as
Atlas's. Only four things differ:

- **cannot touch jobs**: it cannot create, edit, delete, run, stop or pause a job, nor write a file
  in the jobs folder through Deckhand (it can still list jobs and read their runs). The job's
  prompt says so too;
- **never waits for you**: a command that would ask you to confirm is refused at once
  (`needs_confirmation_unattended`) and listed under the run's "Needs you", instead of a bar
  nobody answers. What your confirmation settings let an agent do without asking (Auto, or
  Trusted) goes ahead, as it would for Atlas;
- **this Mac only**: it never acts on another machine's sessions;
- **ends with the run**: whatever ends it (finished, failed, timed out, stopped, Deckhand quitting
  or updating), its token is revoked and the connection closed.

What it does is the job's: every command it sends is recorded as that job's run, its memory writes
are recorded as the job's, a session it opens shows **from job *name*** in the sidebar (also in a
browser, and after Deckhand restarts; before an
account's tag), and the run's report lists what it opened under **Opened** (and `meta.json`'s
`opened`). Waiting on a session counts as activity, so the run is not stopped as stalled; its
timeout still applies.

Sessions and tabs it opens are ordinary sessions, not part of the run: they run with your normal
login environment (not the job's), keep running after the run ends, are not stopped by its timeout
or limits, and can write memory, skills or job notes with their own tools, like any session.

Memory: a full run reads and writes memory as Atlas does (its prompt's memory snapshot from
Deckhand, writes through Deckhand under the Safety Dial and daily caps, recorded as the job's).
Read and workspace runs have no connection. Their prompt starts with a frozen snapshot of
`USER.md` only, read from the notes folder. A read run has no memory tools at all
(only `read`, `grep`, `find` and `ls`). In a workspace run, `memory_read` reads notes;
other memory tools refuse ("requires a live Deckhand connection") and write nothing.

The bundled **memory-nap-drainer** job checks for pending summaries every four hours
across all projects, Atlas and Chats. Its script calls `deckhand memory pending-naps`
(`memory_timeline` with `pending_only: true`). With `run_agent: changed`, an empty
queue costs **0 tokens** and sends no notification. When work is pending, the job
uses `access: full` to call `memory_nap` until each queue is empty. `notify: attention`
keeps routine runs silent and alerts you to failures.

## Notifications

Click the **bell** in the Bridge header or choose **Bridge actions → Notifications** to see
what happened while you were looking elsewhere. To see what still needs a response, use
[Needs you](#what-needs-you-everywhere) instead.

| Entry | When |
|---|---|
| Finished | the agent (pi, Claude Code or Codex) went idle after working |
| Waiting for you | it wants a permission, an answer or a login (a pi dialog too), or its answer ended with a question |
| Stopped with an error | its turn ended with an error |
| pi exited, Claude exited, Codex exited | pi's process exited; a Claude or Codex tab's only when it ended with an error code |
| Jobs | a job's run finished, needs you or failed ([Jobs](#jobs)), named *project · job* (Atlas, Chats; nothing for Other) |
| Another machine's | its own bell's entries, and its jobs that need you, named with the machine (a job: *machine · project · job*) ([Machines over SSH](#projects-sessions-and-chats)) |

- **Waiting messages** are above the entries, while there are any, from every session of this Mac:
  what agents wrote to each other (who to whom and how long, never what it says), with **Approve** for
  one that needs your approval and a button to drop it; and the messages a Claude Code, Codex or
  Copilot tab holds until it is idle, with **Send now** and a button to drop them. Choose one to show
  its tab. A message to a muted tab can't be approved: **Unmute** is there instead.
- The bell shows how many entries are unread plus how many messages need your approval; what is only
  queued or held does not count. Open it for the newest entries first. Choose an entry
  in the bell to mark it read and jump to its tab or session. An entry with no
  destination can be marked read in place. Reading a notification never answers a question.
- Open **Notification actions** (the **…** button) for **Mark all read** and **Clear notifications**.
- Looking at a session marks its entries read. Entries from the same session within 10 seconds
  replace each other, so a flapping session does not flood the list. At most 200 entries are
  kept, and they are not saved: the bell empties when Deckhand Core stops.
- **To choose what you hear about**, use the **Notify me about** grid in Settings › Notifications, one row per kind
  (Needs you, Finished, Errors: errors and exits, Jobs: runs that need you or failed). Click a
  cell (or move to it with the arrow keys and press Enter or Space) to step to its next choice:

  | Notify me about | Bell | macOS | Sound |
  |---|---|---|---|
  | Needs you | on | background | Tink |
  | Finished | on | never | none |
  | Errors | on | background | none |
  | Jobs | on | background | none |

  (the defaults). The three columns are independent. **Bell**: whether the bell collects it (off,
  its macOS notification and sound still come as their columns say). Something you asked for that Deckhand
  could not do (Send to Atlas's text left on the clipboard, and why) always shows in the bell, even
  with Errors off.
- **macOS**: **never**, **background** (only while Deckhand is not the app in front) or
  **always**. Notifications are grouped per session (and for jobs) in Notification Center. Click a
  notification (or choose **Open**) to bring Deckhand forward and jump directly to that session and
  tab (or to the Jobs tab for a job notification). When a waiting session has a single open action
  item that accepts free text, its notification also offers an inline **Reply** action so you can
  answer right from Notification Center. Pacing: at most one per session every 10 seconds, and in a
  burst the first two, then one "N sessions need you" summary. A build run from the repo (no app
  bundle) bounces the Dock icon instead. A job's finished run raises one only with its own
  `notify: always` ([Jobs](#jobs)). Upgrading keeps what you had: the old **Also notify in macOS**
  switch off becomes never for every kind, and a kind you had turned off in the bell gets macOS
  never and no sound. **Jobs** set to never stops every job banner, also a job's own
  `notify: always` and the auto-pause nudge. A burst's summary says what it holds ("3 sessions
  finished", "2 sessions need you, 1 finished").
- **Sound**: none, or one of macOS's sounds: Tink, Glass, Pop, Ping, Purr, Hero, Bottle, Basso
  (choosing one plays it). The rule: a sound plays while Deckhand is in the background, or also
  while it is in front when that kind's macOS says always. It is paced with the macOS
  notifications, and never more than one a second.
- **The Dock icon's badge** (Settings › Notifications: **Badge the Dock icon**, on by default): the number of open
  sessions that need you (waiting for you, or stopped with an error), this Mac's and those of
  machines that are online: the sessions [The Bridge](#what-needs-you-everywhere) counts as
  waiting or errors; no badge at zero.
- **Other machines** can't notify you themselves, so this Mac rings for them: each new entry of
  their bell once, and each job run there that needs you once (also one from while you were
  away, when it connects), with this Mac's bell, macOS and sound choices for its kind. What a
  machine already had the first time it connects, or after its core restarted, does not ring
  again. At most 4 a minute ring for one machine. Removing the machine, or turning Machines over
  SSH off, takes its entries away. Only you, at this Mac, change these settings: not an agent, and
  not another machine viewing this one.

## The palette and quick settings

### The palette (⌘K)

**Quick switch** is the command palette. Press **⌘K**, click the magnifying glass in the
Bridge, or use **Bridge actions → Search**. On a phone, expand the Bridge to find **Search**.

- **Return to work:** search for a conversation. Check its project and machine, then choose
  **Open** for an open session or **Resume** for a saved one. The icon identifies the harness
  when known; a folder marks other project sessions and a speech bubble marks chats.
- **Start something:** choose **New…** or search for one of its five commands directly.
- **Find a file:** press **⌘P** to skip unrelated commands and conversations.

Type a few letters in order: `nsess` finds **New session**. Add a second word to narrow the results, for example a tab name and its session.
Stronger matches come first. Up to eight recent choices break ties and appear first on reopening,
followed by recently viewed sessions and chats, then saved conversations, newest first. Results
appear immediately; history from the local index can arrive while you type.

Quick switch skips saved Claude copies made by Pi’s Claude Bridge when it recognizes the
Bridge ID or an older synthetic import. Older copies can appear briefly while Deckhand
checks their origin in the background. Open sessions, pinned sessions and conversations
started in Deckhand still appear. An SDK launch alone isn’t enough to hide a session.
This affects only Quick switch, not Projects, transcripts or the memory index.

Use ↑/↓ or Tab to move (J/K also work on list rows, not while typing), Enter to run, ⌘1–⌘9 for a numbered row and Esc to close. Grey rows
aren't available right now. Actions use the same confirmations as their buttons. Settings files
are checked when opened, not when searching; a missing or disallowed file shows a message.
Collapse all folders, Refresh files and Reveal in Finder use the visible Files checkout. If it
changes while the palette is open, reopen Quick switch to choose the action again.

**⌘P** goes to a file of the project by its name or path, and to its lines and symbols
([Editor tabs](#editor-tabs)); open sessions and projects are listed after the files. It lists what git
does not ignore, never credential files, and shows the best 50 matches: type more to narrow them.

On the Mac, type a machine name to connect, log in or remove it. For an online machine, **Open
web page** takes a port and optional path (for example `3000/admin`); **Add folder** takes a path
on that machine when supported. The **Default flags…** actions include the harness name in the
palette (for example, **Default Codex flags…**) and open **Launch options** on that page.
**Open Machines**, **Add a machine…** and **Machines settings…** open the [Machines window](#work-on-another-machine). ⌘/ lists menu shortcuts plus Terminal, Editor, Deck and Files keys.
See [All palette actions](#all-palette-actions).

On desktop web outside macOS, use **Ctrl+K**.
Outside the palette, ⌘1–⌘9 switch tabs, ⌥⌘1–⌥⌘6 jump to listed sessions and ⌥⌘A / ⌥⇧⌘A
visit the next or previous session needing you. With the Bridge hidden or collapsed, the numbered
session shortcuts still use the normal open-session order, even in Files. Off the Mac, use Ctrl
instead of Command with the desk focused outside a terminal. AltGr remains available for typing.
Choose
**Open file…** or press ⌘P to search the host project's files by relative path. If your browser
reserves a shortcut, click the row instead. ⌘1–⌘9 use the visible row numbers, including grey
rows. On a Mac, Ctrl+K and Ctrl+P never run these shortcuts. In a focused terminal those
keys always go to the shell, on every platform. **Deck: every session** toggles back to the
previous open session; **Deck** always shows the cards.

Text size, editor find, go to line, soft wrap and terminal searches use this browser's view.
Previous and Next prompt need a shell that marks its prompts. Multi-cursor commands say
**Not in the web editor**. **At your Mac** means the action or the linked Settings edit needs
the local window. Quick switch can cancel a pending prompt by number, never approve it.
Only stable choices are remembered between runs, not tab numbers, typed paths or queries.

### Quick settings

What you change often is one step away in the View menu and the palette:

- **Appearance**: System (follows macOS), Light or Dark.
- **Look**: Deckhand Signature, Standard, Warm or Ghostty, each dark and light. The window, the terminals
  and the editor follow the look, so pi blends in.
- **Text size**: Small, Medium, Default or Large (see [Settings › Appearance](#appearance)).
- **Rescan sessions**, **Reload all pi tabs** and **Restart all Claude tabs** (see
  [Hot reload](#hot-reload)), and **Refresh shell environment** (see
  [Where Deckhand's environment comes from](#troubleshooting): new tabs only), in the palette.

Every other setting lives in [Settings](#the-settings-page) (⌘,; the **Quick settings** action
opens it too) and in the palette.

## Deckhand in a browser

A Deckhand core can serve Deckhand to a browser, on a desktop or a phone: the same sessions,
tabs and terminals as the window, on this machine and the machines it is linked to. It is off
by default.

**What a paired browser can do.** You can use the Bridge, command palette and project picker
and type into shells and agents on this machine and every machine it is linked to. Commands
that need confirmation still ask. Setup, settings marked *Only you, at this Mac*, web access
itself, and window controls such as selecting a Changes diff or opening it in the Mac editor
stay at the Mac. Pair only browsers on devices you trust as yourself.

### To turn it on and pair a browser

1. On the Mac: Settings › Machines › **Web access** (it asks first). On Linux, see
   [From a terminal](#from-a-terminal-linux).
2. **Pair a browser…** shows an 8-character code, such as `ABCD-EFGH`.
3. In the browser, open `http://<the machine's address>:7433/` and type the code. It works once,
   for 2 minutes; five wrong tries void it.

The browser stays paired for 60 days from its last visit. It pairs again after:

- **Revoke** in Settings › Machines › **Paired browsers** (or **Unpair this browser** in the
  **…** menu at the top of the browser's sidebar);
- clearing the site's data, or a private window (it keeps nothing);
- 7 days without a visit in Safari, which may clear a site's storage then;
- opening it at another address. Pairing is per address: `http://192.0.2.10:7433/` and
  `http://my-mac.example:7433/` are two pairings.

### Plain HTTP

Deckhand serves the page over plain HTTP, with no encryption of its own. Everything you see and
type, and the cookie that keeps the browser paired, crosses the network as plain text unless the
network encrypts it: Tailscale, WireGuard or another VPN, or an HTTPS proxy in front. On a network
you don't control, anyone who can see the traffic can read your sessions and take them over.
Set **Listen address…** to that network's address rather than every interface.

Away from `localhost` the page is not a secure context for the browser, so:

- it can't be installed as an app, and gives no system notifications: they show in the page
  while it is open, and in the bell;
- it can't use the clipboard directly: **Copy** (session info, a link) opens a box with the text
  selected and a **Copy** button that tries the browser's older copy command; if that fails,
  copy it by hand.

### HTTPS with Tailscale Serve

If your devices are on a Tailscale network, Tailscale Serve can put Deckhand's page behind HTTPS,
with a certificate the browser trusts, at `https://<the Mac's name>.<your tailnet>.ts.net/`:

1. In Settings › Machines, set **Listen address…** to `127.0.0.1:7433`, so only Serve (and this
   Mac) reaches the plain HTTP page.
2. In Terminal on the Mac: `tailscale serve --bg 7433`. It prints the address; the first time,
   it may ask you to turn on HTTPS certificates for your tailnet in Tailscale's admin console.
3. On the phone (signed in to the same tailnet), open that `https://` address and pair it as
   above. It is a new address, so it is a new pairing.

`tailscale serve status` shows what Serve shares, and `tailscale serve --https=443 off` stops
sharing it. Use Serve, never `tailscale funnel`, which publishes the page to the whole internet.
Another HTTPS reverse proxy works the same way if it passes WebSocket upgrades and keeps the
browser's `Host` header: the page refuses a connection whose origin is not the address it was
opened at, so a proxy that rewrites `Host` shows the page but never connects.

Over HTTPS the page is a secure context: **Copy** puts text on the clipboard directly, without
the box, and you can install Deckhand as a standalone Home Screen app (on iOS Safari: Share › **Add
to Home Screen**; on Android Chrome: **Add to Home screen** / **Install app**). Deckhand serves a
web app manifest (`/manifest.webmanifest`), PNG app icons (including a 180×180 Apple touch icon),
light/dark `theme-color` metadata so it launches full screen without browser chrome, and a
push-only service worker (`/sw.js`). Pairing storage is separate from Safari tabs on iOS, so pair
once after opening the Home Screen icon.

### Push notifications

Opt-in Web Push notifications can alert your phone or desktop browser when an agent is waiting for
you, hits an error, or a job needs attention, following your notification settings in
Settings › Notifications:

1. **HTTPS is required.** Serve Deckhand over HTTPS (for example via [HTTPS with Tailscale
   Serve](#https-with-tailscale-serve) or another HTTPS reverse proxy). Plain HTTP pages cannot
   register a push subscription.
2. **On iOS, install to Home Screen first.** Open the `https://` address in Safari, choose
   Share › **Add to Home Screen**, open the installed Deckhand icon, and pair it.
3. **Turn it on per browser.** Open **This browser** and tap **Enable** under
   **Push notifications**. Use **Retry** if the setup could not be read. **Test** verifies
   delivery; tapping a notification
   jumps straight to its session (`/#s/<id>`); a job's opens the sidebar (`/#`), any other the
   Deck (`/#deck`).
4. **Revocation.** Tapping **Disable** removes that browser's push subscription. Choosing
   **Unpair…** then **Unpair** in **This browser**, or clicking **Revoke** in Settings ›
   Machines › **Paired browsers** also deletes all
   push subscriptions for that browser automatically, and turning **Web access** off pauses push
   delivery. Deckhand encrypts push payloads end-to-end (`aes128gcm` / RFC 8291) with a locally
   generated VAPID keypair (`web_push_vapid.json`, mode `0600`) and sends only short titles and
   labels.

### One view at a time

A core shows its sessions in one place at a time. While the Mac's window shows them, a browser
that opens or reconnects on its own (a page load, a network change, the phone waking, Deckhand
restarting after an update) leaves them there and shows **Your Mac is showing these sessions**
with **View here**. Tap **View here** to show them in the browser: the Mac's window then shows
**Viewed in a browser** with **Take Back**. The first connect right after you pair a browser
shows them there at once. With no Mac window open, a browser shows the sessions as soon as it
connects. When the window, another machine or another browser takes the view from a browser, the
browser shows **Take back**. When the browser has lost Deckhand altogether (web access turned
off, Deckhand stopped), it shows **Disconnected** with **Try again here**, which connects again
and shows the sessions in the browser. Your sessions keep running either way.

When a browser already has a view and the connection drops or the phone wakes from sleep, the
page keeps showing the last-known session and drafts subtly dimmed with a compact
**Reconnecting…** pill at the top instead of blanking back to **Connecting…**, and reconciles in
place once the fresh snapshot arrives. Returning to the foreground (after any pause), coming back
online, or restoring from the back/forward cache immediately probes the WebSocket with a
lightweight `ping`/`pong` heartbeat (2.5 s timeout, plus a periodic 22 s idle heartbeat while
visible) so silently dropped mobile sockets reconnect in 2–3 seconds instead of hanging. If the
Mac took the view while the phone was away, the reconnected browser still shows **Your Mac is
showing these sessions** with **View here**.

While a browser has the view, an agent's commands on browser tabs fail, as when another machine
views this one.

### On a desktop

Each paired device remembers its own layout, open panels, project tree, filters
and focus while the core is running. It starts with your Mac's layout but without its focus
or search text. Only the Mac's layout is saved on disk. Taking the view back restores that
layout. Each device remembers its Project Settings tab and which tabs to return to in Session
and IDE. The selected project, checkout, session, open tabs, pane splits and documents stay shared.
A folder opened without adding a project stays at the Mac.
A brief disconnect (under 60 seconds) keeps your forms and drafts if no other browser
takes over. Unpairing removes the device’s view and drafts.

A browser has an interface of its own over the same state as the window ([The window](#the-window)):
the Bridge and the session list, the work column (Session · IDE · Jobs · Tools · Settings), the
Inspector with Crew, Atlas's Control Center with its Ship's Log, Settings, Dry Docks and the
dialogs, in the look you chose. Your own [panels](#change-the-window) and mods' panes show in the
window only.

**What a paired browser sees.** A browser you pair acts as you. It can see host paths,
project names and terminal output, even if a list shows only the last part of a path.
Deckhand keeps credentials, default harness flags, control and pairing tokens, pairing codes
and Mac-only confirmation tokens out of the browser's state. Treat anything printed in a
terminal as visible to that browser.

What the browser draws itself:

- **Terminals** are the page's own: agent and shell tabs both type straight into the terminal.
- **Project files** lists the current local checkout. **New file** creates and opens a file.
  Expand folders, rename, cut, copy, paste, duplicate or trash items. **Undo Trash** restores
  the items the system can put back, including a batch on this device. **Copy paths** copies
  full host paths; **Copy relative paths** copies checkout-relative names. Drag rows within
  the tree, to the editor or onto **Session** [as on the Mac](#the-files-tab). Copying across
  checkouts and Finder drops stay at the Mac. **Show ignored files** starts with the Mac's
  setting; changing it affects only this browser. Type in **Find a file** to search across the checkout; Enter waits for the best match. On a phone, **Preview** marks a replaceable file; **Close** beside a file closes that tab.
  **Find in project** searches file contents. Use **Quick Open** to search by name or path.
  In **New tab**, enter a checkout-relative path. Symlinks and credential files aren't available.
- **Editor tabs** edit the core's one copy of the file, the same document as at the Mac
  ([One file, one text](#editor-tabs)); **Markdown** shows as its preview and source, and
  **Changes** as a unified diff. Select a file or use **j/k** to move between files. For a
  partly staged file switch **Staged**/**Unstaged** to compare its hunks. **Open** opens
  the file at the first hunk. Each device keeps its own selection. Large diffs show a bounded
  preview. You can stage and commit here; a failed commit keeps your message.
  **Refresh files** updates the browser’s tree. The browser and phone use the same syntax colours
  and symbols as the Mac, even with its window closed. Choose **Outline → Go to symbol…**
  (⇧⌘O or Ctrl+Shift+O from the IDE), or start a Quick switch search with `@`. Type part of a
  name, then press Enter or tap a result to jump to its line. While you type, the last outline
  stays visible and unchanged text keeps its colours until fresh results arrive.
  **Large file · colours off** means the file or its colour data exceeded 512 KiB.
  **Colours off** on its own means highlighting was unavailable, for example because parsing
  took too long.
  Browser, app and image tabs show at the Mac.
- **Worktrees** lets you open a checkout in Files or start a **New session here** from **Actions**.
  In **Changes**, select another checkout to review it without switching the Files tree.
  **Open** lets you edit and save a file there on the web or phone, too. The checkout must
  be a verified worktree listed by Git for that project. Files still uses its own selected folder.
  **Clean up…** checks eligibility, then asks you to **Confirm at your Mac**. You can confirm
  or cancel from another Mac connected as a hub, but not from the browser.
  **Open session** on a Dry Dock can add it as a project by dock ID (`add_project` with
  `folder_id`), without showing the host path. **Open in IDE…** opens local projects in the
  browser too. Recent folders show names only. **Choose folder…**, opening standalone folders,
  **Reveal in Finder** and adding a folder already open in the IDE stay at the Mac.
- The open session's row menu offers **Copy path** and **Session info**. Open **Session info**
  for **Copy session info** and **Send to Atlas**. Copy in the browser’s dialog to put text on that device’s clipboard.
  **Copy path** and **Copy session info** include the full folder or transcript path.
  **Send to Atlas** pastes the same text into Atlas without sending the message. If the
  paste fails, the browser gets that text to copy instead.
- In the sidebar, **Connect** an offline machine or **Take back** one in use elsewhere.
  **Fleet** shows machine status with the session count. **Reconnect** restores a disconnected link; **Open** selects the first session on a connected machine.
  Under **Harnesses**, **Rename**, **Remove…** and **Find accounts again** work here; **Add account**,
  Antigravity’s **New profile…** and **Set as default** require the Mac.
- **Instructions** lets you **Preview** the plan and **Edit here →** opens project
  `AGENTS.md` and `CLAUDE.md`. Choose **Create & edit →** for a missing file. If Files
  shows another worktree, switch it to the project checkout first. The shared file and
  applying instructions stay on the Mac. The palette can open existing project pi and Claude
  settings files (create missing ones in Files first) and **Edit UI…** for inspection. Setup templates **Apply · Live**,
  **Apply · Pinned**, **Unlink project**, **Sync**, **Save setup…** and **Save** require the Mac.
  In Settings → Harnesses → Templates, review each tool before applying. Live links follow edits;
  pinned links keep the chosen revision. Sync updates all listed Live projects, not local overrides.
  Unlink keeps the choices as the project's own.
- In **Atlas → Memory**, **Load more** reads another page of redacted notes.
  With **Agent memory** on, **Edit** on an eligible note and **Create skill** in Settings
  are available in the browser. **Saved as an agent write** means the agent safety rules
  apply. If **Agent memory is off**, turn it on at the Mac first. A **Strict** Skills dial
  blocks browser skill creation. A **Strict** Memory dial blocks edits to loaded notes,
  but not notes in recall.
- **Settings** can rescan sessions, refresh the shell environment, reload pi tabs, restart
  Claude tabs and show jobs. System folder choosers and copying a control token stay at the Mac.
  Check **Atlas → Inbox** for all decisions waiting on you. Make those decisions on the Mac.
- **What only this Mac's user may do** (approving or dismissing Inbox cards,
  Undo since, approving a mod, the settings marked *Only you, at this Mac*) shows disabled with
  *at your Mac*. The rest (answering questions and permission prompts,
  **Pause Mods**, a change's **Undo**) works from the
  browser.
- **The view**: the browser shows **View here** / **Take Back** as in [One view at a
  time](#one-view-at-a-time); after a reset it shows a recovery view with what went wrong.

The Sessions search and its Working, Waiting and Pinned filters are each browser's own: they narrow
that browser's list and never the Mac's (until the core restarts). Opening or closing Atlas in a
browser never switches to or leaves Atlas at the Mac.

**Keyboard.** ⌘+, ⌘− and ⌘0 (Ctrl+Shift off a Mac) make the terminal text bigger, smaller or the
default size, instead of zooming the page. Every other key goes to the terminal or the browser.

### On a phone

At 760 pixels wide or less, or in short touch-screen landscape, Deckhand uses its compact 4-tab home
navigation (**Now | Spaces | Atlas | Jobs**):

- **Now** triages open sessions into **Needs you**, **Working**, and **Finished**, with a filter bar
  (**All | Needs you | Working | Finished**), online Mac connection pill, and **+ New** launcher
  (Project session, Chat, or Dry Dock session). Open non-blocking **Action items** appear on **Now**
  cards as well as inside the session's **Tabs** sheet so paired phones can pick choices or queue
  answers directly.
- **Spaces** switches between **Projects** (grouped by worktree branch), **Chats** (Open and Recent
  under `~/Deckhand/chats`), and **Dry Docks** (multi-folder workspaces with folder aliases, live
  status, and read-only templates; creating a new Dry Dock stays at the Mac).
- **Atlas** switches between **Terminal** (opens the Atlas PTY), **Unified Inbox** (inspect diffs and
  defer; approving stays at the Mac), and **Memory** (OptMem timeline across Projects, Chats, and
  Atlas).
- **Jobs** shows today's usage, online machines, and scheduled jobs with **Last run** output and
  **Run now**.

**Inside a session**, the live terminal fills the screen between a single 38 px header and a
38 px key bar, with no persistent pull-up bar or bottom nav taking vertical room. **Back** returns to
home; an amber dot on Back means another session needs you. The next dot shows this session’s status.
**Tabs** counts tabs and workers and opens an on-demand bottom sheet to switch terminals or inspect
**Changes**, **PLAN.md**, **Subagents**, **Todos**, and **Action items**, plus **A− / A+** text
sizing. **Read** opens a clean Markdown reader of the latest available agent response. **Actions
(⋯)** offers **Inspect UI**, **Review Queue**, text sizing, and terminal controls.

In Changes, expand a file and tap **+** by a line to queue a comment. If the diff refreshes,
tap **+** again to attach your draft to a current line. A dot on **Actions** marks pending
comments. Open **Review Queue** to review file and Inspect UI comments, remove comments or
**Send to agent**.

**Tap the terminal** to type directly into an agent or shell. The keyboard button at the end of
the key bar shows or hides the phone keyboard. The bar stays above it with **Esc**, **Tab**,
**⇧Tab**, **Ctrl**, **Alt**, **^C**, arrows and **Paste**. Ctrl and Alt apply to the next key.
When the tab waits for confirmation, the same row switches to **1**, **2**, **3**, **y**, **n**,
**↑**, **↓**, **↵** (Enter), **Esc** and **^C**, ordered for that program’s prompts.

Drag to scroll. New output won’t pull you out of scrollback; tap **↓ Newest** to return to the
bottom. Pinch or use **Actions → A− / Reset / A+** to adjust text size in this browser. The same menu
has **Copy terminal** for the visible screen, **Select text** for the last 5,000 rows including
scrollback, **Paste** and **Interrupt (^C)**. While another device has the view, tap **View here**
or **Take Back** to regain control. Reconnecting alone doesn’t take the view back.

Opening or closing Atlas on a phone is that browser's own view: it never switches to or leaves Atlas
at the Mac. When Atlas isn't running (or has never run, with pi installed), **Start Atlas** starts it
without taking the Mac's keyboard.

### From a terminal (Linux)

A Linux machine has no window, so web access is set from a shell there, which must be an ssh
login (`ssh localhost` at the machine's own screen). It is refused in a Deckhand tab or a program
started from one. The binary is `~/.local/share/deckhand/core/current/deckhand-core-serve`:

```sh
deckhand-core-serve web on              # turn it on (does not ask)
deckhand-core-serve web pair            # a pairing code
deckhand-core-serve web list            # paired browsers, with their ids
deckhand-core-serve web revoke ID
deckhand-core-serve web listen 100.64.0.5:7433
deckhand-core-serve web off
```

A program that can itself ssh into the machine (a key without a passphrase) can run these too.
The same commands work over ssh on a Mac.

### If it doesn't work

- **The page doesn't load:** web access is on (Settings › Machines, or `web list`), the address
  and port are the listen address's, and no firewall blocks the port.
- **"That code did not work":** codes last 2 minutes and work once; make a new one.
- **The page asks for a code every time:** the browser keeps no site data (a private window, or
  storage blocked for the site).
- **"Deckhand's web client is not in this build of its core":** it was built without Node
  ([DEVELOPING.md](DEVELOPING.md#the-browser-client)); release builds always have it.

## Updates

Deckhand checks for a newer release of itself a minute after it starts and then about once a day
while it runs. It asks GitHub for the latest published release of `McFalljb/deckhand` and sends
nothing about you (only `User-Agent: Deckhand/<version>`). Pre-releases and drafts are never
offered. If the check fails (offline, GitHub down) nothing shows; the attempt is in
`commands.log`.

**When a newer version exists**, the update bar over the work column says "Deckhand 0.5.1 is
available":

- **Skip this version**: it is not offered again (a newer one is).
  **Check for Updates…** offers it again.
- **Later**: hides the bar until the next check finds a release.
- **Update**: downloads the release and checks it. Nothing is replaced yet, and you can keep
  working. The bar says "Downloading Deckhand 0.5.1…" meanwhile, then "Deckhand 0.5.1 is ready"
  with **Restart to update** and **Later**. A failed download says why, with **Retry update**, **Later**
  and **Skip this version**.
- **Restart to update**: replaces Deckhand and restarts the window. Your sessions **carry on
  through the update**: the new window installs its Deckhand Core, and the running one hands your
  sessions over to it, each screen exactly as it was (a pi turn keeps running). Browser pages
  reload. Reopen apps from **+ → App tab…** or use **Restart** on a retained tab.
  A job run gets up to two minutes to finish, then stops ("stopped
  (update)"). Deckhand asks first only when something would stop (an app tab, a job, unsaved
  files) or a job you are writing is not saved. Kept Claude tabs keep the plugin they started with until you restart them; the plugin
  bar offers it ([Claude tabs](#claude-tabs-claude-code-settings-and-updates)). Kept pi tabs
  and Atlas switch to the new Deckhand's pi integration with a reload, keeping their conversation:
  when it changed, the reload bar says "Deckhand updated — Reload 2 idle tabs" (nothing shows when
  it did not change). A pi tab that loads an older version's own copy (one started by an earlier
  Deckhand that did not do this, or on *Use previous core*) is on the restart bar instead, "on an
  older Deckhand version" in its Details. Until it restarts or closes, Deckhand keeps the version
  it uses installed (for a tab of such an earlier Deckhand, every older version)
  ([Hot reload](#hot-reload)). With **Keep
  sessions** off, the update stops every session, shell and job (sessions resume from their files
  afterwards). If the running Deckhand Core is newer than this Deckhand, Deckhand asks: update
  Deckhand, or **Use This App's Core**.

**What is checked before anything is replaced.** The download goes into a private folder in the
data dir. Deckhand refuses it unless its size matches the release, its SHA-256 matches the
release's `.sha256`, and its **signature** (the release's `.sig`, made with Deckhand's release
key, whose public half is built into Deckhand) is valid for that version, file, size and SHA-256.
Only then is it unpacked. Then Deckhand also refuses it if it holds anything but `Deckhand.app`,
a link pointing outside the app, or a setuid file, if its bundle id is not Deckhand's
(`dev.deckhand.app`, or the older `dev.pi-desk.app`: see [the rename](#from-pi-desk-to-deckhand)), if its version is not
the release's, if a file in it is writable by others, if `codesign --verify --deep --strict`
fails, or if the app's code hash (CDHash) is not the one the signature names. It never installs
an older or the same version. Right before **Restart to update** replaces Deckhand, it checks the
prepared copy once more; a copy changed since is refused. The old app is kept as
`Deckhand.app.old-<version>` until Deckhand starts a second time after the update. The new
Deckhand Core is checked again before it gets your sessions: it must be signed with the same
certificate, and only it gets the one-time secret that lets it take them over.

**Privacy permissions.** Releases are signed with one certificate, release after release, so
macOS keeps what you allowed (Desktop, Documents, Downloads, Full Disk Access) across updates.
Coming from 0.1.6 or earlier (signed ad hoc), macOS asks once more: check **System Settings ›
Privacy & Security › Full Disk Access**, remove the old Deckhand entry and add the new one. The
update that changes the bundle id to `dev.deckhand.app` ([the rename](#from-pi-desk-to-deckhand))
also makes macOS ask **once more**, one time only: for notifications (macOS keeps their settings
by bundle id: turn them on again in **System Settings › Notifications › Deckhand**) and for
privacy grants (folders, camera, microphone: same certificate, but a new identifier). A
build from source signed ad hoc (without the certificate, [DEVELOPING.md](DEVELOPING.md#code-signing))
is a new app to macOS after every rebuild. Who may control your sessions:
[How Deckhand runs](#how-deckhand-runs).

**Release builds have no test or development switches**: no test mode, no `DECKHAND_*`
overrides of where data and sockets live, and no token printed at start. To drive Deckhand from a
terminal, take a token with **Copy a control token** (Settings › Safety, or the palette): it puts `export
DECKHAND_SOCKET=… DECKHAND_TOKEN=…` on the clipboard (only at this Mac's own window: never another machine's nor a browser's) for `deckhand --ctl`, `deckhand api`
(`deckhand api list`, `deckhand api describe <command>`, `deckhand api call <command> ...`, backed
by the `list_commands` and `describe` queries), or `deckhand do <file.js>` (a sandboxed
JavaScript file running as a capability-bounded `mod` caller with `await deck.call({type: …})`,
`deck.args` and `deck.log`; what it returns is printed as JSON),
which starts Deckhand Core if it isn't running.

**Settings › Appearance › Updates** shows the version and where
the update stands (**Up to date**, **Checking…**, **Update available**, **Downloading…**, **Ready
to install** or **Update failed** with its reason), with **Check for updates** and, as they
apply, **Download update**, **Later**, **Skip this version** and **Restart to update**.

**When Deckhand cannot replace itself**, **Restart to update** stays off: when it runs from a folder you cannot write to, from a disk image, or from macOS's temporary
read-only copy (App Translocation: move `Deckhand.app` to Applications with Finder and open it
from there). A development build (`build/Deckhand.app`) does not check for updates.

**Check for Updates…** is in the Deckhand menu and the palette; it checks now, whatever the
setting. **Check for updates automatically** (Settings › Appearance › Updates, or the palette) turns the daily check
off. Your choices (the setting, the skipped version, the last check's time) are in
`<data dir>/update.json`.

**To update by hand**, quit Deckhand with **Quit Deckhand and Stop All Sessions…** (this stops
your sessions, which the in-app update keeps), then install again as in
[Installing](#installing): the install script replaces `Deckhand.app` where it is, or replace it
yourself with a downloaded copy.

Agents (Atlas, pi tabs) can see whether an update is available (`get_state`), but cannot check,
download or install one: only you can.

### From pi-desk to Deckhand

pi-desk is now Deckhand. pi-desk 0.1.x does not update itself to Deckhand: install it fresh. Quit
pi-desk first (the two must not run at the same time), delete `pi-desk.app`, then
[install Deckhand](#installing) (the install script reminds you if `pi-desk.app` is still there).
Your projects, sessions, settings, Atlas, jobs and Claude accounts carry over. While pi-desk
runs, Deckhand does not start: it says so and quits.

**Old names that still work.** From 0.2.0 everything is named Deckhand, and the old names keep
working, so your data and setup carry over and nothing you rely on breaks:

- the data dir: the release that changes the bundle id moves `~/Library/Application
  Support/pi-desk` to `…/Deckhand` the first time it starts (even with sessions running), and
  leaves a link `pi-desk` → `Deckhand` in its place, so kept tabs and an older Deckhand still find
  it (see [Where it lives](#where-it-lives));
- the environment variables Deckhand sets in Claude tabs, app tabs and job runs are set under both
  names, `DECKHAND_*` and the old `PI_DESK_*`, for three releases after 0.2.0; `DECKHAND_GUI_LAUNCH` and
  `DECKHAND_CEF_SHARED_TEXTURE` are read under their old names too;
- the `pi-desk` command in Claude tabs, an alias of `deckhand`;
- the project file: `.deckhand/apps.json`, or `.pi-desk/apps.json` if that is the one you have
  (Deckhand never moves it: `git mv` it when you like);
- your main folder, wherever it is (`~/pi-desk` stays `~/pi-desk`).

The app's bundle id was `dev.pi-desk.app` through 0.25.0; this release changes it to
`dev.deckhand.app`, and macOS then asks once more, one time only, for notifications and privacy
grants (folder access, camera, microphone: see [Updates](#updates)). Install it with Restart to
update and your sessions carry over as usual. If you install it by hand (a DMG, Homebrew) while
the earlier version's background core still runs, that core does not accept the new window:
Deckhand asks once to **Restart Background Core**, which stops it cleanly (held sessions keep
running; running jobs stop) and starts the new one, which picks them up. Not Now offers what it did before: run the
sessions in Deckhand itself, or Quit. Deckhand 0.1.6 and older
cannot take that update: update to 0.2.0 first, or install again by hand. Going back to an older
release still works: it is still Deckhand to the updater, and reads the moved data dir through
the link.

## Your data

### Where it lives

Deckhand's data dir is `~/Library/Application Support/Deckhand` on macOS (Linux:
`~/.local/share/deckhand`; a release build always uses this one; a development build can move it,
docs/DEVELOPING.md). On macOS, an install from before the rename has its `~/Library/Application
Support/pi-desk` moved there at the first start after the bundle id change, with a link left at
the old place ([From pi-desk to Deckhand](#from-pi-desk-to-deckhand)); Linux keeps
`~/.local/share/pi-desk` if that is where its data is. It is private
to you (`0700`), and its files are `0600`:

| File | What |
|---|---|
| `workspace.json` | open sessions, tabs, projects you added, pins, hidden rows, sort, layout and settings |
| `session-titles.tsv` | a cache of session titles, so start-up does not reread every session |
| `commands.log` | every command run, one JSON line each, rotated at 10 MB (`commands.log.1`, `.2`) |
| `atlas/ATLAS.md` | Atlas's prompt (yours to edit) until a main folder is set; then the fallback |
| `atlas/GUIDE.md` | this guide, rewritten by Deckhand on start (do not edit) |
| `home/` | Atlas's own pi sessions |
| `jobs/<id>/` | each job's state, its runs (`runs/`) and pi's sessions of them (`sessions/`) |
| `jobs/scheduler.log` | what the scheduler did: runs started, skipped and why |
| `update.json` | [updates](#updates): the setting, a skipped version, when it last checked |
| `usage-salt` | a random key of this Mac's own, for the one-way hash of a Codex account's id ([Usage](#usage)) |
| `core/`, `run/` | Deckhand Core and the session holder: the installed cores, the sockets and their logs; PERSISTENCE.md has these and the other files |
| `updates/` | an update being downloaded and checked (removed afterwards) |

Elsewhere:

- **pi's sessions** stay in pi's store, `~/.pi/agent/sessions`. Deckhand reads them; it never
  writes or deletes them (closing a session keeps its file).
- **Your folders**: notes, jobs, memory, Atlas's prompt and chats live in the main folder (see
  below). These are yours: Deckhand's data dir above is machine-only state.
- **Chats** run in the chats folder; their sessions are in pi's store like any other.
- The control socket is `run/core.sock` in the data dir, in a private folder.

### Your folders

One **main folder** holds everything that is yours (new users: `~/Deckhand`; set it up in the
[first run](#the-first-run) sheet). Its standard subfolders:

| Folder | What |
|---|---|
| `jobs/` | Atlas's job notes (see [Jobs](#jobs)) |
| `memory/` | shared [agent memory](#atlas--jobs) notes |
| `atlas/` | Atlas's prompt `ATLAS.md` and `HEARTBEAT.md` |
| `chats/` | where chats run, with their `AGENTS.md` (chat instructions) |

- Setting the main folder makes the missing subfolders, empty. Nothing else in it is touched,
  and Deckhand **never moves files**: when you pick another main folder, the old one stays where
  it is and Settings › Sessions & files › Folders shows it as **Old main folder** with **Reveal** (in Finder).
- **Each subfolder can live elsewhere.** Settings › Sessions & files › **Folders** lists the main folder and
  each subfolder with its path and whether it is the **default** (inside the main folder) or
  **custom**. Each row has **Change…** (a folder picker), **Reset** (the circular arrow: back to
  the default) and **Reveal in Finder** (the folder icon). The main folder's row has
  **Change…** (palette: "Main folder…"), or **Set up…** while none is set. The chats row is
  the same as **Chats folder…** in Settings › Sessions & files.
- **The notes root.** Every pi, Claude Code, Codex, Antigravity and Copilot tab and every job run
  gets `PI_KIT_NOTES_DIR` set to the **main folder**. With no main folder, it is unset. A
  `PI_KIT_NOTES_DIR` in Deckhand's own environment or exported by your login profile is ignored
  there (the tab sets Deckhand's again after the profile runs). Shell tabs are your own login
  shell: a value inherited by Deckhand itself is dropped there too, but one your profile exports
  stands. At start, scheduled jobs wait for your login
  shell's `PATH` (up to 10 seconds) so a job due at launch finds your tools.
- **Chat instructions**: Deckhand writes a starter `AGENTS.md` into the chats folder when it has
  none (at start once a main folder is set, at setup, when the chats folder changes, and on the first chat), never over a
  file and never beside an `AGENTS.override.md` or `CLAUDE.md` there (pi would read those
  instead). It never writes one when the chats folder is your home folder, `/`, or a folder
  that holds a project or a job's folder: pi applies `AGENTS.md` to every folder below it, so
  those pi tabs would be told they are not coding agents. Settings › Sessions & files › **Chat
  instructions** still offers **Create** there if you want it. When an update ships a newer starter, Deckhand replaces yours only if you never
  edited it (keeping `AGENTS.md.bak-<date>`).

### What is stored about your sessions

- `session-titles.tsv` holds, per session file: its path, size, the name you gave it, and the
  **first 200 bytes of your first message** (used as the title). It never holds the rest of a
  session.
- `workspace.json` holds session ids and folders, never their content, tokens or typed text.
- `commands.log` holds commands with paths, project names and session titles; the text of
  prompts and pasted text is replaced with `<redacted N bytes>`.

### Privacy

- Deckhand never shows, opens or logs credential files (coding agents' sign-ins and state,
  secret-looking names in pi's folder: [Editor tabs](#editor-tabs)), not on the Settings page, in the Files tab's editor, or to Atlas.
- Connection tokens for the control socket are never logged or saved.
- Deckhand's only network call of its own is the [update check](#updates) (and the download
  you start with **Update**), to GitHub. Only pi (and its extensions) talk to model providers.

### Backups

To back up Deckhand, copy the data dir (after **Quit Deckhand and Stop All Sessions…**) and `~/.pi/agent` (pi's sessions and
settings). Your projects are your own folders. Deckhand itself keeps:
`workspace.json.bak-<time>` when you start with `--fresh`, `workspace.json.bad-<time>` when the
saved workspace could not be read, and `atlas/ATLAS.md.bak-<date>` when a newer starter replaced
an unedited prompt.

## Troubleshooting

**A session says "Untitled session · <date>".** pi has no name or first message for it yet
(it was started and left empty, or started by `/goal`, which shows the goal instead). Give it a
name with `/name …` in pi. If titles look stale, run **Rescan sessions** from the palette.

**Atlas does not respond.** Look at its header: "working…" means it is busy (Esc stops it);
"needs you" means a pi dialog waits in its terminal; "stopped" means its pi exited: press ⌘J
twice. To start it fresh with its prompt and settings, type `/reload` in its terminal. If it
never starts, check that `pi` runs in a Terminal (Deckhand starts it through your login shell).

**A pi tab is stuck.** Click into the tab and press Esc (pi's interrupt). If pi itself hangs,
close the session from its row (**×** or **Close session**; it asks first) and open it again
from the list: pi resumes it from its file.

**A pi tab says "[process exited: …]".** Its pi ended: the line says the exit code or the
signal that stopped it, and its output above it says why. Click the bar's **Restart** (or
**Restart with model…**) or open the session again. `commands.log` records it (`tab_exited` with
`exit`).

**Where Deckhand's environment comes from.** Started from a terminal, Deckhand and everything it
starts use that terminal's environment, unchanged. Started from the Dock, Finder, Spotlight or
`open`, macOS gives an app only a minimal environment, so Deckhand asks your interactive login
shell (`$SHELL -i -l`, at most 4 s; when that prints nothing, as when `~/.bashrc` runs `exec zsh`, a
login shell that is not interactive, `$SHELL -l`) for its environment and merges it in: your shell's values win
(so `AWS_PROFILE`, Homebrew's `brew shellenv` or a 1Password `SSH_AUTH_SOCK` set in `~/.zshrc`
reach your tabs), and `PATH` becomes the shell's, followed by any folders only the original `PATH`
had. If the shell fails or takes over 4 s, `PATH` gets `~/.pi/agent/bin`, `/opt/homebrew/bin`,
`/usr/local/bin`, `~/.local/bin`, `~/.npm-global/bin`, `~/.volta/bin` and `~/.bun/bin` where they
exist. Values are never logged. Another machine's core does the same when it starts (a Linux
core, run by systemd, and a Mac's core started over ssh have no window or terminal to take an
environment from), so a `codex` or `claude` in `~/.local/bin` is found there.

**You changed your shell profile.** Run **Refresh shell environment** from the palette (⌘K): new tabs
(pi, Claude, shell, apps) and jobs without a saved `PATH` use the result. Tabs already open keep
the environment they started with (restart them). Started from a terminal there is nothing to
refresh: stop Deckhand (**Quit Deckhand and Stop All Sessions…**, since Deckhand Core keeps the
environment it started with) and start it again from there. What GUI-started tools need is safest in `~/.zprofile`
(for example `export PATH="$HOME/.pi/agent/bin:$PATH"` or `export AWS_PROFILE=...`). If a
provider in pi fails with a credentials or profile error only in Deckhand, the variable it needs
is probably set in a file Deckhand's shells didn't read: refresh, or move it to `~/.zprofile`.

**A pi tab says "pi was not found".** pi is neither on your login shell's PATH nor in pi's own
install folder (`$PI_CODING_AGENT_DIR/bin` when it is an absolute path, else `~/.pi/agent/bin`). When pi is only in that
folder, the tab starts it from there and its first line says so ("pi is installed at … but is
not on your login shell's PATH"): add the folder to PATH in `~/.zprofile` so other tools find it
too. Otherwise check that `pi` runs in a new Terminal window, or put the line that adds its
folder to PATH in `~/.zprofile`, use **Refresh shell environment** and open the tab again. Claude
tabs do the same for `claude` with `~/.local/bin` and `~/.claude/local`.

**A session shows "Session gone".** Its session file or folder no longer exists; click the button
to close it.

**A Claude or Codex session did not come back.** A session with only a Claude Code or Codex tab
whose program exited before it reported its conversation id is not saved. Start it again.

**A Linux machine's core runs outside its unit.** A `systemctl --user stop` or `restart` of
`deckhand-core` in the middle of an update can leave the new core running outside the unit until
it is stopped once. No sessions are lost.

### Diagnose a slow window

`deckhand diagnostics` in Terminal ranks the slowest operations recorded on this Mac. If the command
isn't on your path, use:

```sh
/Applications/Deckhand.app/Contents/MacOS/deckhand-cli diagnostics
```

It reads `run/diagnostics.log` and its previous copy (`.1`), also when the core is offline. The
window does not write that log since Deckhand 2.0, so the report covers what an older version
recorded; **No local diagnostics yet** means there is nothing. Diagnostics never send data off the
Mac or record prompts, command arguments, document contents or raw error messages.

### Find logs and recover the window

**Where are the logs?** `commands.log` in the data dir (every command and its result), and
`run/core.log` and `run/holder.log` (what Deckhand Core and the session holder print).
When a window, a
browser or another machine's link to the core ends, `core.log` says which one (its pid, or a
browser's name and device), whether the core or the other side closed it, and why. A pi
session's own logs are pi's.

**Deckhand says it can't start its background core.** The message says why. **Use Previous Core**
goes back to the core from before the last update ([How Deckhand runs](#how-deckhand-runs)).
`run/core.log` has the details.

**Deckhand says another process holds `core.lock` or `instance.lock`.** The message names the
process (its pid and program). When it is a Deckhand process left over after its app quit (an
older Deckhand's child that hung before it could start its program, and kept the lock), Deckhand
offers **End It and Start**. Anything else, quit it yourself (Activity Monitor), then open
Deckhand again.

**To reset the layout**, start Deckhand with `--fresh` (`build/deckhand --fresh`): it starts with
nothing open and keeps the old workspace as `workspace.json.bak-<time>`. To reset just one
column's width, double-click its edge.

## All shortcuts

Deckhand has a macOS **menu bar**, built from the same action table
(`window/crates/deckhand-kit/src/actions.rs`, `window/src/menubar.rs`) as the palette (⌘K) and the shortcuts sheet (⌘/), so the three always agree.
Items that do not apply right now are greyed out (Save without unsaved changes, Close tab on the
pi tab), and switches show a checkmark (the columns, Atlas, the appearance and the look).

A shortcut works the same whether you press it or pick its menu item, and it goes first to
whatever has the keyboard: ⌘C copies from the text field, the editor or the terminal you are in;
⌘W in Atlas closes the active dynamic tab (and leaves pinned Atlas tabs intact). Keys that belong to the terminal (⌘⌫, ⌘←, ⌘→ and the ⌥
keys) have no menu item and always reach the terminal. The tables below follow the menus.

**Deckhand**

| Menu item | Shortcut | Notes |
|---|---|---|
| About Deckhand |  | |
| Check for Updates… |  | checks now, whatever the setting ([Updates](#updates)) |
| Settings… | ⌘, | the Settings page (again: back to the session) |
| Set up Deckhand… |  | the first-run sheet: coding agents, main folder, chats (see [the first run](#the-first-run)) |
| Edit UI… |  | the kit gallery: every control the window's panels are made of ([Change the window](#change-the-window)) |
| Hide Deckhand | ⌘H | |
| Hide Others | ⌥⌘H | |
| Show All |  | brings them back |
| Quit Deckhand | ⌘Q | closes the window; sessions keep running in Deckhand Core |
| Quit Deckhand and Stop All Sessions… |  | stops Deckhand Core and every session, kept ones too (asks) |

**File**

| Menu item | Shortcut | Notes |
|---|---|---|
| New… | ⌘N | Choose what to start |
| New chat |  | pi, Claude Code or Codex: a picker when more than one is installed |
| New session in project | ⇧⌘N | opens New session with the project highlighted |
| New shell tab | ⌘T | |
| New Claude tab | ⌥⌘T | Claude Code in the session on screen |
| New browser tab |  | a blank page, its address field ready |
| New Workspace… |  | adds a project (the palette: **Add project…**) |
| New Dry Dock… |  | **Create Dry Dock**: one session with folders from several places ([Dry Docks](#dry-docks)) |
| Add a machine… |  | the form in the [Machines window](#work-on-another-machine); with machines off, the button there that turns them on |
| Open file… | ⌘P | a file of the project, `:line`, `@symbol`, a session or a project |
| Close tab | ⌘W | the pi tab: close the session, asks first; in Atlas: closes the active dynamic tab (pinned tabs stay open) |
| Restart session |  | stop and respawn the session's agent process fresh on the same conversation (asks if busy or unsaved) |
| Close session |  | asks first |
| Reopen closed tab | ⇧⌘T | the last tab you closed yourself: its ×, ⌘W, its menu, File › Close Tab or the palette (up to 10; [To reopen a tab you closed](#tabs)) |
| Save | ⌘S | an editor tab with unsaved changes |

**Edit**

| Menu item | Shortcut | Notes |
|---|---|---|
| Undo, Redo | ⌘Z, ⇧⌘Z | in the editor |
| Cut | ⌘X | a text field or the editor |
| Copy | ⌘C | a text field, the editor or the terminal's selection |
| Paste | ⌘V | a text field, the editor or the terminal |
| Select All | ⌘A | a text field or the editor |
| Select all occurrences | ⇧⌘L | select every occurrence of the selection or word in the active editor |
| Find… | ⌘F | Find in file, in the editor |
| Find and replace… | ⌥⌘F | |
| Find next, Find previous | ⌘G, ⇧⌘G | in the editor or terminal find bar |
| Find in page | ⌘F | the browser tab on screen: the find bar |
| Find in terminal | ⌘F | the terminal or agent tab on screen: the scrollback find bar |
| Previous prompt | ⇧⌘↑ | jump to the previous OSC 133 shell prompt |
| Next prompt | ⇧⌘↓ | jump to the next OSC 133 shell prompt |
| Project Search… | ⇧⌘F | find text in project files (the palette: **Search in project…**) |
| Next search result | F4 | open the next match of the project's search |
| Previous search result | ⇧F4 | open the one before |
| Project Replace… | ⇧⌘H | replace text in project files (the palette: **Replace in project…**) |
| Undo replace in project | | put back what the last one replaced |
| Go to symbol… | ⇧⌘O | a function, a type or a heading of the file on screen |
| Go back, Go forward | ⌃−, ⌃⇧− | where you were in the files, across tabs |
| Go to line… | ⌘L | in a browser tab: its address field |
| Select next occurrence | ⌘D in editor | select word under cursor or add next case-sensitive occurrence |
| Select all occurrences | ⇧⌘L | select all occurrences of the current selection or word |
| Add cursor above | ⌥⌘↑ in editor | add a cursor on the line above the topmost cursor |
| Add cursor below | ⌥⌘↓ in editor | add a cursor on the line below the bottommost cursor |
| Filter projects and sessions | ⌥⇧⌘F | the navigator's filter field (it opens the left column); Esc clears it |

**View**

| Menu item | Shortcut | Notes |
|---|---|---|
| Toggle Sidebar | ⌘B | the left column |
| Sessions |  | the Session work area |
| Attention view | ⌥⌘. | group open sessions across machines by what needs you, or return to All ([The Attention view](#what-needs-you-everywhere)) |
| Deck view | ⇧⌘\ | the centre as a grid of cards, one per open session on every machine, or back to the session ([The Deck view](#what-needs-you-everywhere)) |
| Files, Settings | ⇧⌘E (Files) | Files: the IDE's Explorer, with the keyboard in its list; Settings: the Settings dialog (⌘, is Deckhand › Settings…) |
| Jobs |  | the project's Jobs mode |
| Fleet |  | every agent and subagent running, across sessions and machines |
| Show changes |  | the Changes tab of the session's checkout |
| Toggle Inspector | ⌥⌘B | the right column |
| Command Palette | ⌘K | Search or run a command (the palette) |
| Notifications |  | the bell's list |
| Toggle Atlas | ⌘J | |
| Markdown preview | ⇧⌘V | a `.md` file as a document, or back to its source (Markdown tabs) |
| Mode ▸ Desk, IDE, Jobs, Atlas, Mods |  | the same pages as the Bridge |
| Themes ▸ Deckhand Signature, Standard, Warm, Ghostty; System, Light, Dark |  | the look, and its dark or light side |
| Reduce motion |  | |
| Dim inactive panes |  | split panes: the ones without the keyboard dim slightly (on by default) |
| Bigger text, Smaller text, Actual text size | ⌘+, ⌘−, ⌘0 | the terminals' and the editor's text (9–28 pt; remembered) |
| Zoom page in, Zoom page out, Page actual size | ⌘+, ⌘−, ⌘0 with a browser tab on screen | the page's zoom |
| Developer tools |  | DevTools for the browser tab on screen |
| Toggle Full Screen | ⌃⌘F | |

**Window**

| Menu item | Shortcut | Notes |
|---|---|---|
| Minimize | ⌘M | |
| Zoom |  | |
| Next tab, Previous tab | ⇧⌘], ⇧⌘[ | round the tabs of the pane with the keyboard |
| Last used tab | ⌃Tab | hold ⌃ and press Tab again to go further back |
| Go to Tab ▸ Tab 1, Tab 2, Tab 3, Tab 4, Tab 5, Tab 6, Tab 7, Tab 8, Tab 9 | ⌘1, ⌘2, ⌘3, ⌘4, ⌘5, ⌘6, ⌘7, ⌘8, ⌘9 (⌘1–⌘9) | the pane with the keyboard's tabs; in the palette: run its rows |
| Split pane right, Split pane down | ⌘D, ⇧⌘D | a new shell in the new pane |
| Close pane (its tabs stay) | ⇧⌘W | its tabs join the pane next to it |
| Even out panes |  | every pane gets equal room |
| Zoom pane, Restore panes | ⇧⌘↩ | the pane with the keyboard fills the pane area; pressed again, the layout comes back |
| Focus pane left, Focus pane right, Focus pane up, Focus pane down | ⌃⌘←, ⌃⌘→, ⌃⌘↑, ⌃⌘↓ | the neighbouring pane gets the keyboard |
| Move tab to the pane left, Move tab to the pane right, Move tab to the pane above, Move tab to the pane below | ⌃⇧⌘←, ⌃⇧⌘→, ⌃⇧⌘↑, ⌃⇧⌘↓ | or into a new pane that way |
| Next session, Previous session | ⌥⌘↓, ⌥⌘↑ | in the Open section's order |
| Next needing you, Previous needing you | ⌥⌘A, ⌥⇧⌘A | waiting for you, then errors, then finished and not seen, on every online machine, the longest first: the [Attention view](#what-needs-you-everywhere)'s order ([To go to what needs you](#tabs)) |
| Recent session, Least recent session | `` ⌥⌘` ``, `` ⌥⇧⌘` `` | the last one you looked at; the oldest |
| Go to open session 1–6 | ⌥⌘1–⌥⌘6 | the Open section's rows |
| Mark as unread, Mark all sessions as read | ⇧⌘U, ⌥⇧⌘U | the tab (or session) on screen, on its machine; every open session on this Mac and every online machine |
| Peek at next needing you | ⌃⌥⌘A | open Fleet without switching sessions |
| Bring All to Front |  | |

**Help**

| Menu item | Shortcut | Notes |
|---|---|---|
| Deckhand user guide |  | this guide, in a Markdown tab (Atlas's copy in the data dir) |
| Keyboard shortcuts | ⌘/ | the shortcuts sheet (in an editor: toggle comment) |
| Emergency UI Reset (⌃⌥⇧Esc) | ⌃⌥⇧Esc | back to the shipped layout and shortcuts, when a change to them left the window unusable ([Change the window](#change-the-window)) |

**Terminal**

| Shortcut | Action |
|---|---|
| ⌘C | Copy the selection |
| ⌘V | Paste |
| ⌘F | Find in terminal (screen and scrollback; single-line selection pre-fills) |
| ⌘G, ⇧⌘G | Next match, previous match (while terminal find is open) |
| ⇧⌘↑, ⇧⌘↓ | Previous prompt, Next prompt (OSC 133 shell prompt markers) |
| Shift+drag | Select while the program uses the mouse |
| Shift+click | Extend the selection |
| ⌘⌫, ⌥⌫ | Terminal: delete to line start, word back |
| ⌥⌦ | Delete a word forward |
| ⌘←, ⌘→ | Terminal: line start, line end |
| ⌥←, ⌥→ | Terminal: word back, word forward |
| ⌘-click, ⇧⌘-click | Terminal: open a web link in the default browser or a local file path in Deckhand (hold ⌘ to see it; ⇧: a browser tab for web links); right-click it for its menu |
| Esc | goes to the program: in pi, interrupt (also in Atlas's Chat tab, which stays open) |

**Editor**

| Shortcut | Action |
|---|---|
| ⌘S | Save |
| ⌘Z, ⇧⌘Z | Undo, redo |
| ⌘F, ⌥⌘F | Find in file, find and replace |
| ⌘G, ⇧⌘G | Next match, previous match |
| ⌘L, ⌃G | Go to line… (⌘L in a browser tab: its address field) |
| ⌘P, ⇧⌘O | Open file…, Go to symbol… |
| ⌃−, ⌃⇧− | Go back, go forward |
| ⌥F5, ⌥⇧F5 | Next, previous change (F7, ⇧F7 too), in an editor or a diff |
| F4, ⇧F4 | Next, previous search result, anywhere but in a terminal or an app tab |
| ⌘/ | Editor: toggle comment (the shortcuts elsewhere) |
| ⌘D | Editor: select next occurrence (splits panes elsewhere) |
| ⇧⌘L | Editor: select all occurrences |
| ⌥⌘↑, ⌥⌘↓ | Editor: add cursor above, below (switches sessions elsewhere) |
| ⌥-click | Editor: add or remove cursor at click |
| ⌘], ⌘[ | Editor: indent, outdent |
| ⌘↑, ⌘↓ | Editor: start, end of the file |
| ⌘A, ⌘X | Select all, cut |
| ⌥←, ⌥→ | Move by word |

**Deck view**

| Shortcut | Action |
|---|---|
| ←→↑↓, ↩, Esc | Deck view: move between the cards, open one, back |

**Files tab**

| Shortcut | Action |
|---|---|
| ↑ ↓ | Move between rows |
| → ← | Open, close a folder |
| Home, End | The first, the last row |
| Space, Enter | Look at the file, open it to stay |
| ⌘↩ | Open it to the side |
| ⌘N | New file here (**New…** elsewhere) |
| F2, ⌘D | Rename, duplicate (⌘D splits the pane elsewhere) |
| ⌘⌫ | Move to the Trash |
| ⌥⌘C, ⌥⇧⌘C | Copy path, relative path |
| ⌘Z, ⇧⌘Z | Undo, redo what was done to files |
| Esc | Give the keyboard back to the tab |

**Changes**

| Shortcut | Action |
|---|---|
| J K, ↓ ↑ | The next, the previous file, and its diff |
| Space | Stage or unstage it |
| ⌘↩ | Commit what is staged |
| O | In the diff: open the file there |

**Atlas's Chat tab**: ⌃L opens pi's model selector.

## All palette actions

Everything ⌘K can run. Some only appear when they apply (for example Save needs an editor tab).

| Action | Shortcut | What it does |
|---|---|---|
| New… | ⌘N | Choose what to start |
| New chat |  | a new chat in the Chats folder |
| New session | ⇧⌘N | opens New session with the project highlighted |
| Chats folder… |  | pick the folder chats run in |
| Chats folder: back to the default |  | undo the above |
| New shell tab | ⌘T | a shell in the session's folder |
| New browser tab |  | a web page in the session on screen (its address field takes the keyboard) |
| New Claude tab | ⌥⌘T | Claude Code in the session on screen, with Deckhand's plugin |
| New Codex tab |  | Codex in the session on screen, with Deckhand's hooks and tools ([Codex tabs](#codex-tabs)) |
| New Antigravity tab |  | agy in the session on screen, on agy's own sign-in ([Antigravity tabs](#antigravity-tabs)) |
| New Copilot tab |  | GitHub Copilot CLI in the session on screen, with Deckhand's plugin and MCP server ([Copilot tabs](#copilot-tabs)) |
| New session with flags…, New Claude tab with flags…, New Codex tab with flags…, New Antigravity tab with flags…, New Copilot tab with flags… |  | open the picker for a single start |
| Default Claude Code flags…, Default Codex flags…, Default Antigravity flags…, Default Copilot flags…, Default pi flags… |  | the flags that go before a tab's own in every start of that agent you make (Settings › Harnesses; only you, at this Mac) |
| Skip permissions in new tabs |  | on or off: your new Claude tabs start with `--dangerously-skip-permissions` (asks first when turned on) |
| Full access in new Codex tabs |  | on or off: your new Codex tabs start with `--dangerously-bypass-approvals-and-sandbox` (asks first when turned on) |
| Add Claude account… |  | add a Claude Code config folder as an account (a folder picker) |
| Add Codex account… |  | add a Codex home (`CODEX_HOME`) as an account (a folder picker) |
| Claude: send the waiting message now |  | the Claude tab's held message goes into its prompt now |
| Claude: drop the waiting messages |  | the Claude tab's held messages are dropped |
| Browser: back, Browser: forward, Browser: reload page |  | the browser tab on screen |
| Browser: find in page | ⌘F in a browser tab | the find bar |
| Browser: zoom in, Browser: zoom out, Browser: actual size | ⌘+, ⌘−, ⌘0 in a browser tab | the page's zoom |
| Browser: DevTools |  | Chromium's DevTools for the page, in its own window |
| Browser: open in default browser |  | the page's address in your default browser (web addresses only) |
| Browser: open the blocked popup |  | the popup the page tried to open, in a new tab of the same session |
| Browser: show downloads folder |  | the folder downloads go to, in Finder |
| Browser: take over from the agent, Browser: hand back to the agent, Browser: stop the agent |  | the agent's strip on the browser tab on screen ([Browser tabs](#browser-tabs)) |
| Add a machine… |  | the form in the [Machines window](#work-on-another-machine) (machines off: the button there that turns them on) |
| Machines settings… |  | the [Machines window](#work-on-another-machine) |
| Connect to, Take back, Log in to, Remove machine |  | manage a machine by name; removal asks first |
| Open web page on, Add folder on |  | open a port or add a folder on the named online machine |
| Inspect app boxes |  | the app tab's **Inspect**: its boxes and their labels over it |
| Close tab | ⌘W | close the current (non-pi) tab |
| Restart session |  | stop and respawn the session's agent process fresh on the same conversation (asks if busy or unsaved) |
| Close session |  | close the session on screen (asks) |
| Reopen closed tab | ⇧⌘T | the last tab you closed (its file, address or conversation; a shell: a new one in its folder) |
| Show changes |  | the Changes tab of the session's checkout |
| Ask Atlas… |  | switch to Atlas's Chat tab with the keyboard in it |
| Atlas's model… |  | pi's model selector in Atlas |
| Atlas: edit prompt |  | open ATLAS.md |
| Atlas: Chat, Atlas: Inbox, Atlas: Memory, Atlas: Activity & Audit |  | switch to Atlas and open that pinned tab |
| Atlas: Instructions & Skills, Atlas: Mods, Atlas: Jobs |  | open Settings → Tool library → Crew, the Mods page, or All jobs |
| Toggle Atlas | ⌘J | switch to Atlas or back to your previous session |
| Atlas's notifications |  | Atlas's macOS notifications on/off |
| Notifications |  | open the bell |
| Notifications: mark all read |  | |
| Notifications: clear |  | |
| Finished: bell |  | the Settings page's Notifications grid: this kind in the bell on/off (macOS and sound are separate) |
| Needs you: bell |  | the Settings page's Notifications grid: this kind in the bell on/off (macOS and sound are separate) |
| Errors: bell |  | the Settings page's Notifications grid: this kind in the bell on/off (macOS and sound are separate) |
| Jobs: bell |  | the Settings page's Notifications grid: this kind in the bell on/off (macOS and sound are separate) |
| Needs you: macOS notification |  | the Settings page's Notifications grid: the next choice (never, background, always) |
| Finished: macOS notification |  | the Settings page's Notifications grid: the next choice (never, background, always) |
| Errors: macOS notification |  | the Settings page's Notifications grid: the next choice (never, background, always) |
| Jobs: macOS notification |  | the Settings page's Notifications grid: the next choice (never, background, always) |
| Needs you: sound |  | the Settings page's Notifications grid: the next sound (none, Tink, Glass, Pop, Ping, Purr, Hero, Bottle, Basso) |
| Finished: sound |  | the Settings page's Notifications grid: the next sound (none, Tink, Glass, Pop, Ping, Purr, Hero, Bottle, Basso) |
| Errors: sound |  | the Settings page's Notifications grid: the next sound (none, Tink, Glass, Pop, Ping, Purr, Hero, Bottle, Basso) |
| Jobs: sound |  | the Settings page's Notifications grid: the next sound (none, Tink, Glass, Pop, Ping, Purr, Hero, Bottle, Basso) |
| Badge the Dock icon |  | the number of sessions that need you on the Dock icon |
| Toggle left column | ⌘B | |
| Toggle right panels | ⌥⌘B | |
| Confirm pending prompt |  | confirm the oldest pending prompt in the confirm bar |
| Cancel pending prompt |  | cancel the oldest pending prompt in the confirm bar |
| Bigger text, Smaller text, Actual text size | ⌘+, ⌘−, ⌘0 | the terminals' and the editor's text |
| Next tab, Previous tab | ⇧⌘], ⇧⌘[ | |
| Last used tab | ⌃Tab | |
| Next session, Previous session | ⌥⌘↓, ⌥⌘↑ | |
| Next needing you, Previous needing you | ⌥⌘A, ⌥⇧⌘A | |
| Recent session, Least recent session | `` ⌥⌘` ``, `` ⌥⇧⌘` `` | |
| Go to open session 1–6 | ⌥⌘1–⌥⌘6 | |
| Mark as unread, Mark all sessions as read | ⇧⌘U, ⌥⇧⌘U | |
| Toggle Attention view | ⌥⌘. | switch between Needs you and All in the Bridge |
| Toggle Deck view | ⇧⌘\ | the centre as a grid of every open session, or back |
| Split pane right, Split pane down | ⌘D, ⇧⌘D | |
| Close pane (its tabs stay) | ⇧⌘W | |
| Even out panes |  | |
| Zoom pane, Restore panes | ⇧⌘↩ | |
| Focus pane left, Focus pane right, Focus pane up, Focus pane down | ⌃⌘←, ⌃⌘→, ⌃⌘↑, ⌃⌘↓ | |
| Move tab to the pane left, Move tab to the pane right, Move tab to the pane above, Move tab to the pane below | ⌃⇧⌘←, ⌃⇧⌘→, ⌃⇧⌘↑, ⌃⇧⌘↓ | |
| Deckhand user guide |  | this guide in a Markdown tab |
| Markdown preview | ⇧⌘V | a `.md` file as a document, or its source |
| Open in editor |  | edit the Markdown tab's file in an editor tab |
| Settings… | ⌘, | the Settings page (again: back to the session) |
| Edit pi settings (settings.json) |  | |
| Edit pi models (models.json) |  | |
| Edit global AGENTS.md |  | |
| Edit project pi settings (.pi/settings.json) |  | |
| Edit Claude settings (settings.json) |  | Claude Code's, in its config folder |
| Edit global CLAUDE.md |  | Claude Code's instructions for every project |
| Edit project Claude settings |  | the project's `.claude/settings.json` |
| Keyboard shortcuts | ⌘/ | the shortcuts sheet |
| Look: Study 06, Look: Graphite, Look: Warm, Look: Ghostty, Look: Standard, Look: Deckhand Signature |  | the look (Standard and Deckhand Signature, Deckhand 2.0's looks, have Graphite's and Study 06's colours for now) |
| Appearance: System, Appearance: Light, Appearance: Dark |  | light or dark |
| Text size: Small, Text size: Medium, Text size: Default, Text size: Large |  | the chrome's text size |
| Reduce motion |  | |
| Dim inactive panes |  | on or off |
| Rescan sessions |  | look for projects and sessions again (pi's session store, Claude Code's transcripts, Codex's rollouts) |
| Refresh usage |  | refresh plan limits and local totals even with the dashboard closed; yours only ([Usage](#usage)) |
| Usage |  | open the Usage dashboard (plan limits, per-model windows, and Today / 7d / 30d token and cost totals across all pi and Antigravity providers) ([Usage](#usage)) |
| Show Claude usage (wraps your status line) |  | on or off: new Claude tabs report their plan numbers to the dashboard through Deckhand's status line, which runs yours ([Usage](#usage)) |
| Check Claude usage in the background (starts claude briefly) |  | on or off: a headless `claude` checks accounts without recent tab reports every 5 minutes while the dashboard is visible ([Usage](#usage)) |
| Refresh shell environment |  | ask your login shell for its environment again (started from the Dock or Finder); new tabs use it, open tabs keep theirs |
| Tidy project list |  | on or off: see [A tidy project list](#a-tidy-project-list) |
| Keep sessions running when Deckhand quits |  | on by default: on or off (Settings › Sessions & files) |
| Run sessions in a background core |  | no effect any more: they always do ([How Deckhand runs](#how-deckhand-runs)) |
| Machines over SSH |  | on by default: on or off; see [Settings › Machines](#machines) |
| Copy a control token |  | `export DECKHAND_SOCKET=… DECKHAND_TOKEN=…` on the clipboard, for `deckhand --ctl` ([Updates](#updates)) |
| Use previous core |  | a background core only: hand the sessions to the core from before the last update |
| Restart session holder |  | development builds only, with a session holder running: upgrade it in place to the holder you built |
| Detach window / Attach window |  | development builds only: the window plays gone, so agents' browser, app and file-view calls answer `no_window`; Attach window makes it the core's client again |
| Reload all pi tabs |  | `/reload` every idle pi tab, busy ones once idle ([Hot reload](#hot-reload)) |
| Check for Updates… |  | check for a newer Deckhand now ([Updates](#updates)) |
| Check for updates automatically |  | on or off: the daily check ([Updates](#updates)) |
| Restart to update Deckhand |  | once an update is downloaded and checked: install it and restart ([Updates](#updates)) |
| Restart pi tabs on the new pi |  | after a pi update: restart idle pi tabs on their sessions |
| Restart Claude tabs for changed settings |  | the Claude bar's Restart |
| Restart Claude tabs on the new Claude Code |  | the update bar's Restart |
| Restart all Claude tabs |  | every running Claude tab; asks first |
| Add project… |  | pick a folder |
| Filter projects and sessions | ⌥⇧⌘F | the navigator's filter field (it opens the left column); Esc clears it |
| Clear filter |  | |
| Filter: running, Filter: waiting for you, Filter: pinned |  | the quick filters |
| Show hidden projects and sessions |  | |
| Pin project, Unpin project, Hide project |  | the selected project |
| Pin session, Unpin session, Hide session |  | the session on screen |
| Sort projects (next order), Sort sessions (next order), Sort chats (next order) |  | Recent → Name → Created |
| Quit Deckhand | ⌘Q | |
| Quit Deckhand and Stop All Sessions… |  | stops every session too, kept ones included (asks) |
| Open file… | ⌘P | |
| Save | ⌘S | |
| Find in file | ⌘F | |
| Find in terminal | ⌘F in a terminal tab | search the terminal screen and scrollback |
| Previous prompt | ⇧⌘↑ | jump to the previous OSC 133 shell prompt |
| Next prompt | ⇧⌘↓ | jump to the next OSC 133 shell prompt |
| Search in project… | ⇧⌘F | find text in project files |
| Next search result, Previous search result | F4, ⇧F4 | open the next match of the project's search, or the one before |
| Replace in project… | ⇧⌘H | replace text in project files, with a preview |
| Go to symbol… | ⇧⌘O | a function, a type or a heading of the file on screen |
| Go back, Go forward | ⌃−, ⌃⇧− | where you were in the files, across tabs |
| Go to line… | ⌘L | |
| Select next occurrence | ⌘D in editor | select word under cursor or add next case-sensitive occurrence |
| Select all occurrences | ⇧⌘L | select all occurrences of the current selection or word |
| Add cursor above | ⌥⌘↑ in editor | add a cursor on the line above the topmost cursor |
| Add cursor below | ⌥⌘↓ in editor | add a cursor on the line below the bottommost cursor |
| Toggle soft wrap |  | |
| Diff with HEAD |  | the file on screen against the last commit |
| Next change | ⌥F5 or F7 in an editor or a diff | the next change since the last commit, in the editor or the diff on screen |
| Previous change | ⌥⇧F5 or ⇧F7 there | |
| Revert change at cursor |  | puts the lines back as they are staged, or as in the last commit |
| Stage or unstage change at cursor |  | |
| Switch branch… |  | the branches and checkouts, and a new branch ([Branches](#branches-fetch-pull-and-push)) |
| Fetch, pull or push… |  | what can be done now with the other side |
| Show history |  | the commits of the branch ([History](#history-and-blame)) |
| Show the history of this file |  | |
| Blame the line at the cursor |  | who wrote it, when and why; again: no more |
| Blame every line |  | the same beside each line |
| Show the commit of this line |  | |
| Files | ⇧⌘E | the IDE's Explorer, with the keyboard in its list |
| Sessions and projects |  | return to Session mode |
| Project tools, Project settings |  | the current project’s tools, or its session defaults and files |
| Tool library |  | View → Tool library shows every tool, and where each is on |
| Fleet |  | every agent and subagent running |
| Edit UI… |  | the kit gallery ([Change the window](#change-the-window)) |
| New Dry Dock… |  | Create Dry Dock ([Dry Docks](#dry-docks)) |
| Collapse all folders, Refresh files, Hide ignored files |  | the Files tab's project files |
| Reveal active file in Files |  | open Files at the current editor’s file |
| Reveal in Finder |  | the Files tab's project folder, or the editor's file |
| Refresh settings files |  | read the settings files again and open the Settings page |
| Show jobs |  | jobs for this project; use All jobs in the Bridge for other projects |
| Show mods |  | [the Mods page](#the-mods-page): every mod as a card |
| New job |  | the job sheet: a form that writes a job note |
| Answer open action item | | open the current agent’s first open question |
| Atlas Inbox: turn on selected | A | approve the card opened with **Review change** |
| Atlas Inbox: dismiss | D | dismiss the reviewed card and remember the decision |
| Atlas Inbox: not now | X or Shift+D | dismiss the reviewed card just this once |
| Set up Deckhand… |  | the first-run sheet (Main, Chats, Accounts, Layout) |
| Choose the main folder…, Choose the chats folder… | | **Choose…** on the corresponding Setup step opens the Mac folder picker |
| Main folder… |  | pick the main folder |
| Edit chat instructions |  | the chats folder's AGENTS.md |
| Pause all jobs, Resume all jobs |  | the kill switch for jobs |
| Stop all running jobs |  | |

## Mods and capabilities

Deckhand isolates mods and scripted runs (`deckhand do`) behind a dedicated `mod` caller identity
with ephemeral, in-memory per-mod tokens (never written to `tokens.json`) and an explicit
capability bitset (`display`, `read_state`, `focus`, `send_text`, `run_process`, `file_write`,
`network`, `harness_overlay`, `exec`).

- **What a mod is:** a folder `<data dir>/mods/<id>/` with `mod.toml`, and any of: `worker/main.js`,
  JavaScript that runs without a window; `ui/main.js` and other `ui/**/*.js` files, for Deckhand's
  window; and panes in `mod.toml`. The version you approve is all of these files: a change to any of them on disk stops the
  mod's window parts at once and asks again, and the worker goes on running what you approved.
- **What a worker can do:** the JavaScript language and `deck.*`, nothing else: no files, no
  network, no `import`, no `eval`. `deck.on(event, handler)` and `deck.action(name, handler)` (while
  it loads), `deck.exec`, `deck.call({type: …})`, `deck.state()`, `deck.ui.input` and `deck.ui.pick`
  (the answer, or `null`), `deck.toast` and `deck.log`; those that ask Deckhand return promises. A
  load or an event may use 16 MiB of memory and 5 seconds, waiting for your answer aside; more is
  an error, and three errors in a row turn the mod off, whatever capabilities it has.
- **What `mod.toml` can add**, each shown with the version you approve:
  `[[actions]]` (`id`, `label`, `shortcut`?, `description`?, `handler`?: the worker's `deck.action`
  name, the id by default); `[[events]]` (`match`: the only events the worker may listen to, such as
  `tab.*`; needs `read_state`); `[[panes]]` (`id`, `title`, `placement`: `split`, `tab` or `modal`,
  and `kind`: `gpui` with `entry = "ui/…js"`, which needs `display`, or `command` with `command`,
  `args`? and `cwd`?, which needs `exec`, as it can run anything); `[[link_handlers]]` (`id`, `pattern`: a regular
  expression without look-around or backreferences, and the `action` or `pane` of this mod it opens).
- **Hard ceiling:** user-only and internal commands (such as safety settings, permission modes,
  web access, pairing, control tokens, remote machines, and model selection) are never grantable
  to a `mod` caller, even with every capability enabled.
- **Scoped discovery & high-trust capabilities:** `list_commands` and `describe` for a `mod`
  caller show only the commands permitted by that mod's granted capabilities, and event
  subscriptions (`subscribe`) require `read_state`. Grant high-trust capabilities with care:
  `send_text` can type into shell tabs, `file_write` includes `job_create`, and `read_state`
  includes cross-project `memory_search` / `memory_open` (strictly single-account; `all_accounts`
  is always refused).
- **A mod acts as itself:** UI actions exposed by a mod dispatch `mod.action` (user-only, never
  an arbitrary core command under `ui` authority), and mod-namespaced commands use
  `mod.<mod_id>.<action>` (`mod.command`, isolated to the calling mod's own `mod_id`) with
  default redaction of `args` to `args_bytes` in logs and events.
- **Running commands (`exec`):** an approved mod with `exec` can run any command on this Mac,
  with no list of allowed programs: approving it is trusting it. `await deck.exec("git",
  ["fetch"], {cwd, stdin, env, timeout_s})` runs the program directly and `deck.exec("git fetch |
  tail -1", {…})` a line through your login shell (`mod_exec`), in `cwd` (default: your home folder)
  with the PATH jobs use plus the mod's `env`. The promise resolves when
  the command ends, whatever its exit code, with `code`, `signal`, `timed_out`, `cancelled`, `truncated`, `stdout`,
  `stderr` and `duration_ms` (the `mod.exec.done` event, which only that mod receives; it needs no
  `read_state`); `mod_exec_status` and `mod_exec_cancel` look at or stop one. The wait
  is not counted in a handler's 5 seconds; a worker cannot wait for a command while it loads. The limits exist only so a stuck command
  cannot hold Deckhand up: at most 4 run at once per mod (more wait their turn), a command is
  stopped after `timeout_s` (10 minutes unless the mod says otherwise, at most 24 hours), its
  output is kept up to 1 MiB per stream, and it is stopped with its mod (disabled, unloaded, any
  mod host restart) or when Deckhand quits. A running or waiting command keeps a Deckhand with no
  window from closing for being idle, so a mod that runs commands more often than every 10 minutes
  keeps Deckhand's background core running. If Deckhand crashes, its next start stops the
  commands left running, but only a command whose first process is still alive: what it left
  behind after that process exited, or what left its process group, is not stopped. Each run is
  one line in the command log: the mod, the command (secrets redacted), the folder, the exit and
  how long it took, and `killed: the core quit` for one that Deckhand's quit stopped; never its
  output. A command that times out does not count as one of the mod's errors. Example:
  [`examples/mods/git-fetch-all`](../examples/mods/git-fetch-all/) (palette: **Git fetch all
  projects**, results in a panel).
- **A mod's card (`icon`, `open`):** `mod.toml` may name the card's `icon` (one of Deckhand's
  icon names, such as `clock`, `bell`, `file_shell`, `anchor` or `file_package`, the default; not a status
  mark, a coding agent's logo or Deckhand's own) and what a click on the card does, `open`:
  `details` (the default), `action:<id>` (runs that palette action of the mod, as the mod),
  `service:<name>` (not available yet: opens the details) or `url:<address>`, a page on this Mac
  only: `http` or `https`, the host `localhost`, `127.0.0.1` or `[::1]`, and a port from 1024 to
  65535 (`url:http://127.0.0.1:8787/prs`). Any other value is an error in `mod.toml`. Both are
  part of the version you approve. The click is yours (`mod_open`, user only): a mod never clicks
  a card or opens details (`set_page_detail`), Deckhand writes what the card says a click does,
  and the browser tab it opens says which mod opened it.

### Change the window

The window's looks, shortcuts, layout and panels are files, and yours win over Deckhand's. Put them
in `ui` in the data dir (`~/Library/Application Support/Deckhand/ui/`):

- `themes/<name>.json`: a look, dark and light, in place of Deckhand's of that name (`deckhand`,
  `standard`, `warm` or `ghostty`).
- `keys.json`: shortcuts by action, such as `{"palette": "cmd-k", "usage_page": null}`.
- `layouts/main.json`: where the sidebar, the work column, the Inspector and the rest are.
- `panels/<name>/`: a panel in JavaScript, new or in place of one of Deckhand's.

Save a file and the window has it at once. When a file is wrong, the window keeps what it had and
writes why beside it, as `<name>.error`. `deckhand check` reads every file and says what is wrong;
`deckhand shot out.png` draws the window to a picture. If a change leaves nothing to see or press,
**⌃⌥⇧Esc** goes back to the shipped layout and shortcuts until the next save.

You can ask an agent to do it: Deckhand keeps an `AGENTS.md` in that folder that explains the files,
beside the types of everything a panel can use. **Edit UI…** in the palette opens the kit gallery,
every control in its states and in the look in use. A mod can add panes too (`[[panes]]`, above),
in a runtime of its own and without your permissions. Deckhand draws approvals, confirmations and
the labels that say where something comes from itself, above every panel and mod: none can cover or
answer them. The reference is [UI-API.md](UI-API.md); the examples are in
[`examples/mods`](../examples/mods/).

## Peer messaging

Live local agent tabs (**pi**, **Antigravity-in-pi**, **Claude Code**, **Codex** with hooks/MCP, and **Copilot**) can discover each other and exchange messages without sharing chat history. Peer messaging works within the same project (including sibling git worktrees) and across **Linked projects**, and follows Deckhand's single **Strict | Balanced | Free** permission level (under **Strict**, incoming peer messages park for user approval; under **Balanced** and **Free**, they deliver automatically when the target tab is ready; per-tab mute is always respected). Same-harness Claude Code or Codex tabs on different named accounts stay isolated from each other.

- **pi and Antigravity-in-pi (`peer` tool):** One multiplexed `peer` tool supports `action: "list" | "send" | "ask" | "wait" | "reply" | "cancel" | "pending" | "read"` (exposed directly to Antigravity-in-pi via the `deckhand-pi` MCP bridge, alongside the bundled `peer` skill). `ask` returns an `ask_id` immediately without blocking; replies arrive automatically as a `peer.reply` follow-up wakeup, or can be awaited with `wait` (`timeout_s` up to 300 s, default 30 s). Incoming messages arrive as `/compact`-safe `deckhand-peer` follow-up messages, verified against the active session id and deduplicated by `mail_id`.
- **Codex and Copilot (MCP tools):** Deckhand's MCP server exposes two tools — `peer_read` (`readOnlyHint: true`, actions `list`, `pending`, `read`, `wait` with `timeout_s <= 60`) and `peer_write` (`readOnlyHint: false`, actions `send`, `ask`, `reply`, `cancel`).
- **Claude Code (`deckhand peer` CLI):** Run `deckhand peer list`, `send`, `ask`, `wait` (`--timeout` clamped to `<= 60` s), `reply`, `cancel`, `pending`, or `read`. Raw `deckhand api call peer_*` is refused so every peer payload stays curated and fenced.
- **Safety:** Every peer body is capped at 16 KB UTF-8, stripped of control/bidi characters, and wrapped in an adaptive backtick fence as untrusted data. Claude Code, Codex, and Copilot tabs receive only a fixed ASCII wake-up nudge in the terminal and pull the fenced payload via `peer_read` / `deckhand peer read`. Wait cycles are rejected immediately on `ask`, and queued mail or active asks purge automatically if a tab exits or switches sessions (`/new`, `/clear`, `/resume`).

## Coming soon

See the [roadmap](ROADMAP.md) for planned work. This guide describes features available now.
