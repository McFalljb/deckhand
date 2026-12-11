# Deckhand user guide

Deckhand is a desktop app for coding agents: [pi](https://pi.dev),
[Claude Code](https://code.claude.com) and [Codex](https://github.com/openai/codex). It keeps your
projects and their sessions in one window:
the list on the left, the agent's normal terminal screen in the middle, more tabs (shells, files,
web pages) beside it, a built-in assistant, **Atlas**, in its own unified session, and **jobs**:
prompts that pi runs for you on a schedule.

This guide covers what is in Deckhand today. Developers: the wire protocol and every command are in
[PROTOCOL.md](PROTOCOL.md); building and the code in [DEVELOPING.md](DEVELOPING.md); the saved
workspace in [PERSISTENCE.md](PERSISTENCE.md); the design of jobs (and what comes next for
them) in [ATLAS.md](ATLAS.md).

Every action has a button and most have a shortcut, and the menu bar lists them by menu (Deckhand,
File, Edit, View, Window, Help). When you forget one: **⌘K** searches every action by name, and
**⌘/** lists every shortcut, grouped like the menus.

## Contents

1. [The window](#the-window) ([installing](#installing) and [the first run](#the-first-run))
2. [How Deckhand runs](#how-deckhand-runs): the window, Deckhand Core, the session holder, ⌘Q
3. [Projects, sessions and chats](#projects-sessions-and-chats)
4. [Tabs](#tabs)
5. [The terminal](#the-terminal)
6. [Editor tabs](#editor-tabs)
7. [The Files tab](#the-files-tab)
8. [The Changes tab](#the-changes-tab)
9. [The Settings page](#the-settings-page)
10. [Hot reload](#hot-reload)
11. [Atlas](#atlas)
12. [Jobs](#jobs)
13. [Notifications](#notifications)
14. [The palette and the gear](#the-palette-and-the-gear)
15. [Deckhand in a browser](#deckhand-in-a-browser)
16. [Updates](#updates)
17. [Your data](#your-data) (and [your folders](#your-folders))
18. [Troubleshooting](#troubleshooting)
19. [All shortcuts](#all-shortcuts)
20. [All palette actions](#all-palette-actions)
21. [Coming soon](#coming-soon)

## The window

From left to right:

- **The left column** (⌘B shows or hides it). Three tabs at its top: **Sessions** (your projects,
  sessions and chats), **Files** (⇧⌘E) and **Jobs** (a dot when a job's run is unread). When the
  column is narrow the tabs show icons instead of names.
- **The centre**: the tabs of the session you are looking at, and the tab itself (pi, a shell, a
  file or the session's changes). **Settings** (⌘,) is a page here too: see
  [The Settings page](#the-settings-page).
- **The right column** (⌥⌘B): open **Action items** and panels that the session's pi publishes,
  such as its todo list, background shells and subagents. Click a section's heading to fold it.
- **Atlas** (⌘J): opens Atlas as a full multi-tab workspace session from the blue **Atlas** button in the left sidebar directly under `Sessions | Files | Jobs` (which shows an amber pending badge when mod/rule approvals wait or a pause is active), with five pinned tabs in the main top tab bar (**Chat**, **Inbox**, **Memory**, **Insights & Problems**, and **Activity & Audit**) alongside dynamic tabs (files, shells, Claude/Codex/Antigravity/Copilot, browsers, apps) and split panes, paired with Deckhand's right sidebar bound to Atlas's own status & Model card, Subagents, Shells, Todos, and Usage. Configuration and authoring (instructions, subagents, skills, policies, mods) live in **Settings**, and scheduled jobs in the left sidebar's **Jobs** tab. In narrow windows or split panes, the four pinned live tabs collapse cleanly to icon-only pills (hover any tab to see its full name and shortcut, while **Chat** keeps its label longest).

The top bar holds, from left to right: show/hide the left column (⌘B), New chat (⌘N), the
search pill (⌘K), the session's tabs with **+** (new shell tab, ⌘T) and its **⌄** menu (new
tab, chat or session), **±** (the session's [changed files](#the-changes-tab)), the
[fleet pill](#what-needs-you-everywhere), the **bell**, the **gear** ([quick settings](#the-gear-quick-settings)), show/hide the right column
(⌥⌘B) and Atlas (⌘J). When a tab strip overflows (in the top bar or inside a split pane, for both
project sessions and Atlas), scroll horizontally with the trackpad or mouse wheel; subtle left/right
edge borders show when more tabs lie off-screen, and switching tabs auto-scrolls the active tab into
view while keeping **+** and the right-side controls visible. Empty parts of the top bar move the window; a double-click there zooms
it. Hover any button to see its name and shortcut.

To resize a column, drag its edge. To reset its width, double-click the edge.

When Deckhand needs you to confirm something (closing a running tab, quitting, removing an
account), a bar appears above the tabs with **Cancel** and **Confirm** (plus a **1 of N** queue
count when multiple confirmations wait). Confirmations raised directly by your own local UI action
auto-focus the bar (showing an accent border and `Esc` / `Enter` hints) while no modal sheet,
picker, menu or text field has focus — press **Enter** to confirm or **Esc** to cancel, or type
anything / click away / switch tabs to yield focus straight back to your active terminal, editor,
browser or app tab. Confirmations raised by agents, scripts, mods or remote clients never
auto-focus the bar or intercept keys from your active tab: click **Confirm** / **Cancel**, click
the bar to focus it, or run **Confirm pending prompt** / **Cancel pending prompt** from ⌘K.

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

The first time Deckhand starts without a main folder, a **Set up Deckhand** sheet opens over the window. It has four steps (five when
Deckhand finds more than one Claude Code account):

0. **Your coding agents**: a checklist per harness (pi, Claude Code, Codex), from the
   [harness manifest](HARNESSES.md#6-the-harness-manifest):
   - **The harness**: installed or not, its version against the minimum
     ([Installing](#installing)) and how it was installed (its installer, Homebrew, npm, bun,
     pnpm, nix, mise). Deckhand finds this by looking where the binary links to; it never runs
     pi or claude to ask (for Codex it runs `codex login status`, to see whether you are signed
     in). A harness you don't have is one collapsed line, **Not installed**, with
     its official install command and **Install**: one harness is enough.
   - **Deckhand's integration** (its pi extensions, its Claude Code plugin): **Built in**. It ships
     inside the app; there is nothing to install. "Not loaded" says why (a pi older than 1.4.0).
   - **Recommended**: third-party items, each with a one-line reason, ticked when installed. For pi:
     [pi-subagents](https://www.npmjs.com/package/pi-subagents) and
     [rpiv-todo](https://www.npmjs.com/package/@juicesharp/rpiv-todo), which feed the Subagents and
     Todos panels, [pi-ask-user](https://www.npmjs.com/package/pi-ask-user) (the agent asks you
     instead of guessing), [pi-web-access](https://www.npmjs.com/package/pi-web-access) (web search
     and fetching) and [rpiv-btw](https://www.npmjs.com/package/@juicesharp/rpiv-btw) (`/btw` side
     questions), found in `~/.pi/agent/settings.json` (read, never written by Deckhand). Claude
     Code needs nothing more: Deckhand's own plugin loads with every Claude tab ("Nothing else to
     install").

   Every **Install** and **Update** shows its exact command first and runs only when you click it,
   in a terminal on the sheet (⌃C stops it). Something already installed is never installed
   again, and an update runs the copy Deckhand found, by its full path. Deckhand updates official
   installer, Homebrew, npm, bun and pnpm installs; for the others it shows the command with
   **Copy**. Deckhand never runs `sudo`: an npm folder that needs it is left to you. A pi package
   installed from git or a local folder counts as found, without a version; one only in a
   project's `.pi/settings.json` never counts. Settings › **Harnesses & Accounts** lists the same, and its
   **Install…** and **Update…** open this step.
1. **The main folder**, where your notes, jobs, memory, Atlas's prompt and chats live (see
   [Your folders](#your-folders)):
   - **Use your notes folder**: offered when Deckhand finds one, with the path and why it found
     it: a folder named in pi's global `AGENTS.md`
     (`~/.pi/agent/AGENTS.md`), else in Claude Code's global `CLAUDE.md` (`~/.claude/CLAUDE.md`,
     or `$CLAUDE_CONFIG_DIR/CLAUDE.md`), that has a `sessions/` folder. Those two files are the
     only ones it reads, and only the path it finds is shown. pi's and Claude Code's own folders
     (`~/.pi/agent`, `~/.claude` and above), your home folder and git checkouts are never offered.
     A `PI_KIT_NOTES_DIR` set in your environment or login profile that names a folder is offered
     first. Earlier versions used it as the notes folder while no main folder was set; Deckhand
     now uses only the main folder. So once after upgrading, while no main folder is set, this
     sheet opens again (even if you skipped it) with that folder offered. Nothing changes until
     you pick it.
   - **Create ~/Deckhand**: the default when nothing is found.
   - **Choose another folder…**: any folder.
2. **Chats**: **Inside the main folder (chats/)** or a **Separate folder** (pre-selected when you
   picked one before, or when `~/Chats` already has chats; **Choose separate folder…** picks
   another). Files pi creates in chats land in that folder.
3. **Claude Code accounts**, only when two or more are found (see
   [Claude accounts](#claude-accounts)): each with a checkbox (offer it in Deckhand or not), its
   name (click to change it) and its folder, and **Default** (where new Claude sessions start).
   Type a folder's path (`~/…` or `/…`) and press **Add**, or **Add folder…** to pick one
   anywhere; a folder without Claude Code's files is added with a warning (Claude Code makes them
   at its first sign-in there). Nothing is written until **Done**, which saves the same list the
   Settings page edits. With one account (or none) there is no such step.
4. **Antigravity accounts**, only when two or more are found (see
   [Antigravity accounts](#antigravity-accounts)): the same list for pi's Antigravity accounts:
   a checkbox each (Deckhand's own **Default** profile is always kept), its name (click to change
   it), its folder, and **Default** (the account pi's `antigravity` tool and the `/antigravity`
   commands use when you name none). **Add** and **Add folder…** add an agy profile folder; one
   without agy's files is added with a warning. **Done** sends the same changes as Settings.
5. **Your folders**: the layout as a small tree. **Done** makes the missing folders, empty, and
   closes the sheet. Nothing already there is moved or changed. The step also says whether
   Claude Code is installed (Deckhand looks for `claude`, never runs it): Claude tabs need it,
   nothing else does; with one account it names its folder. It says the same of Codex. With two or
   more of pi, Claude Code and Codex it says that **New session** asks which one to start; with one
   alone, that **New session** starts it (and, without pi, that Atlas and jobs need pi); with none,
   how to install one. When your pi is older than 1.4.0
   it says so too (see [pi in Deckhand](#pi-in-deckhand)).

**Skip for now** (or Esc on the first step) closes it for good: jobs stay off, and the Jobs tab
and Atlas offer **Set up Deckhand…**. Reopen it any time from Settings › Deckhand
(**Set up Deckhand…**), the palette or the menu bar (Deckhand → Set up Deckhand…), or, while no
main folder is set, Settings › **Folders**. It starts at the coding agents with your current
folders filled in, and Esc there closes it without changing anything. Enter goes to the next step (Done on the
last), Esc goes back, ↑↓ change the choice.

### pi in Deckhand

Deckhand brings its own pi integration, so a pi tab needs nothing else installed: the status
marks, Atlas's tools, waits and prompts between tabs, reloads, comments for the agent, the Todos
and Subagents panels, and the agents' browser and app-tab tools all come from it. It ships inside
`Deckhand.app` and Deckhand loads it into every pi it starts (`pi -e`, for that run only). Nothing
is installed into pi or written to `~/.pi`: pi outside Deckhand runs exactly as before.

It needs **pi 1.4.0 or newer**. When Deckhand sees (from pi's files on disk; it never runs pi to
ask) that your pi is older, it starts pi without the integration and a bar over the tab says so,
with **Copy update command** (`pi update --self`) and **Dismiss**; the setup sheet says so too, with
**Update** for the layouts it can update. Update pi,
then restart the tab.

The Todos panel reads [rpiv-todo](https://www.npmjs.com/package/@juicesharp/rpiv-todo) and the
Subagents panel [pi-subagents](https://www.npmjs.com/package/pi-subagents), when you have them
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
briefs via a `0600` temp file (`DECKHAND_WORKER_BRIEF_FILE`). Each
pi-subagents run (and each leaf step of a multi-step workflow, grouped under a collapsible
`workflow · N agents` header card with a `▸`/`▾` chevron and indented child cards, plus expanded
nested children) renders as a **Subagent card** showing the agent name, a two-line redacted task
summary (recovered from the session's `subagent` tool calls across reloads and resumes, or the
step's session name), a state badge (**Waiting on supervisor**, **Needs attention**, **Running**,
**Queued**, **Paused**, **Done**, **Partial**, **Failed**, **Rejected**, or **Stopped** — waiting
and needs-attention cards get a warning accent border and sort to the top), a live local elapsed
counter, optional USD cost (`$0.14`) in the header, a thin context-occupancy bar along the bottom
of the card (dim below 75%, amber 75–85%, red at 85%+), and compact chips for model, thinking
level, context usage (`42k/200k` or raw tokens when no limit is known), and current tool while
running. Cards are ordered waiting/attention first, then running/queued/paused, then finished
(newest first within each group), capped at 24 cards plus `+N more` for additional cards;
completed runs stay for 5 minutes and other ended runs for 10 minutes. At this Mac (never from a
paired browser or another machine, and disabled in read-only or child sessions), click a card to
open the child's output file inside its run folder (falling back to its transcript or session file
inside pi's sessions directory, or — while running before output files exist — a live-refreshing
transcript peek snapshot via `pi-subagents`; a child whose session is saved outside pi's sessions
directory cannot be opened from its card) in a tab, or click a grouped workflow header to collapse
or expand its child cards. Right-click a card for **Copy id** (always copies the run id) and —
when supported for the run's current state — **Reply to supervisor…** (opens an inline prompt bar
in the right sidebar to answer a waiting subagent), **Steer…** (opens an inline prompt bar to
steer a running subagent), **Resume…** (opens an inline prompt bar to send a follow-up to a
finished/failed/stopped run), **Re-run** (re-spawns a finished/failed/stopped single card with its
original agent and task), **Open Changes / Diff** (opens the Changes view for a writer card's
worktree), **Collapse / Expand** on workflow groups, **Interrupt** (pauses a running single-step
native pi child), **Stop run** (stops a queued or paused single run, a single-card workflow, or an
external CLI run), or **Stop whole run** (stops the whole live multi-step workflow from any of its
cards; runners whose capabilities disallow stopping, such as external jobs, show no stop action).
Prompted actions (**Steer…**, **Reply to supervisor…**, **Resume…**) open a compact inline input
directly under the card (Enter sends, Esc cancels). Destructive control actions always ask in
Deckhand's confirmation bar (`Run “<action>” on “<card>” (Subagents, <session>)?`) before
anything is sent; if the run finishes or its state changes while the bar is up, Confirm sends
nothing. Claude Code and standalone Antigravity tabs render matching structured **Subagent cards**
in the right sidebar (with agent kind, task summary, **Running** / **Done** badge, live elapsed
time, chips for model, current tool or tool count, and todo progress, indented live todo rows
under running subagents, and click-to-open transcript when a local transcript path is reported). When
`rpiv-todo` is loaded in a Deckhand pi tab, Deckhand also restates the session's open todos to the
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
path (Settings › Harnesses & Accounts can also install it for you: **Install agy…**, see
[Harnesses & Accounts](#harnesses--accounts)); once it is set, the rest turns on in the same tab. Deckhand runs your own agy for each pi session (`agy acp`) and agy does the whole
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
  threshold—both at safe post-tool boundaries mid-turn during long tool loops and after a
  completed turn: the model's context window minus `reserveTokens` (or its `<provider>/<modelId>`
  override in `modelOverrides`). Set `compaction.enabled` to `false` to turn automatic compaction
  off.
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
  or reports no reduction), then summarizes pi's transcript; when pi's cut would drop the answer
  that links pi's transcript to agy's session, agy's `/compact` is skipped and the next turn starts
  a new agy session from pi's summary.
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
  panels, and returns the result (including screenshots) to agy. On Deckhand-managed profiles,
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
  unchanged). To opt out for an account, set `"enabled": false` on the `"deckhand-first"` entry in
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
shells and jobs keep running. The first time, a bar at the top of the window says so, and the
window stays open until you click one of its buttons: **Close Window** (or press ⌘Q again)
closes it, and the bar doesn't come back; **Stop All Sessions and Quit…** is the menu item
below; **Cancel** keeps the window. If Deckhand's background core has stopped, the window just
closes. Open Deckhand again and everything is as you left it, a turn that went on meanwhile
included. Unsaved files keep the window open until you save or close them.

**Quit Deckhand and Stop All Sessions…** (the Deckhand menu) stops everything: the window,
Deckhand Core, the holder and every tab's program. It asks first while something runs. The next
start restores your sessions as after any quit: pi and Claude resume their conversations, shells
start fresh.

**What survives what:**

- **⌘Q, or closing the window**: pi, Claude, shells and jobs keep running, schedules too.
  Browser pages close and load again when you open Deckhand; app tabs stop.
- **[An update](#updates)**: sessions keep running, and their screens come back as they were.
  Pages reload and app tabs restart. A job run has up to two minutes to finish, then stops
  ("stopped (update)").
- **Deckhand Core crashes**: sessions keep running in the holder, and their screens are rebuilt
  from the last 1 MiB they printed. A job run in progress stops.
- **The Mac sleeps, or Deckhand Core stalls for a while**: sessions keep running. If the holder
  stopped hearing from Deckhand Core meanwhile, the core attaches to it again and its tabs carry
  on. Both logs (`holder.log`, `core.log` in the runtime folder) give each line's time in UTC.
- **The session holder crashes, or stops answering** and attaching to it again fails: a bar over
  the centre says so. The sessions it kept can't be reached from here (after a crash they have
  ended; pi, Claude and Codex resume from their files when you restart them, shells start
  fresh), and tabs you open meanwhile run in Deckhand Core itself, so they don't outlive it.
  **Restart session holder** on the bar: if the old holder still runs, Deckhand attaches to it
  again and its sessions come back to their tabs; if it is gone, a new holder starts and the
  ended tabs restart as usual. If the old holder runs but still doesn't answer, Deckhand never
  starts a second one beside it: the button then reads **Stop it (ends its N sessions) and start
  a new one**. Either way, new tabs keep running again.
- **Stop All Sessions, a logout or a restart of the Mac**: everything stops. The next start
  restores your sessions. Scheduled jobs wait until Deckhand runs again.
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
comes up), the window offers **Use Previous Core** (the one from before the last update) or **Run
Sessions in Deckhand Itself**. The palette's **Use previous core** does the first at any time;
that choice holds until you install another version.

**Settings that change this** (both on by default, both in Settings › Sessions & chats and the
palette, and only you can change them):

- **Keep sessions running when Deckhand quits**:
  tabs' programs run in the session holder. Off, they stop whenever Deckhand Core stops.
- **Run sessions in a background core** (applies at the next launch): off, Deckhand runs as one program again, and ⌘Q asks while sessions run (Keep
  sessions still keeps them in the holder). It takes effect once Deckhand Core has stopped (**Quit
  Deckhand and Stop All Sessions…**).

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

## Projects, sessions and chats

- A **project** is a folder you work in. Its **sessions** are the pi sessions you ran there (pi
  stores them in `~/.pi/agent/sessions`, or `$PI_CODING_AGENT_DIR/sessions` when you set that, a
  leading `~` meaning your home folder as pi reads it; Deckhand lists them, it does not copy them).
  pi's `PI_CODING_AGENT_SESSION_DIR` and its `sessionDir` setting are not followed yet: sessions
  kept there do not show in Deckhand.
- A **chat** is a conversation (pi, Claude Code or Codex) outside any project. Chats run in one
  folder, the main folder's `chats/` (or `~/Chats` without a main folder, or the folder you
  chose), so `cd <that folder> && pi --resume` finds them too. Codex Desktop's Chat-mode
  conversations (each in its own folder under `~/Documents/Codex`) list in Chats too and resume in
  their own folder. The chats folder has its own **chat
  instructions** (`AGENTS.md`, which pi and Codex read there besides your global one): the
  starter makes the agent a conversation partner and researcher, not a coding agent. It
  explains, looks things up, cites sources and draws diagrams in text. Edit them with the
  palette's **Edit chat instructions** or Settings › Sessions & chats
  ([Chats settings](#chats-settings)).
- An **open session** is a session running in Deckhand now, with its tabs.
- A **Claude session** or **Codex session** is a [Claude Code](#claude-code-tabs) or
  [Codex](#codex-tabs) conversation in a project: a session of its own, beside your pi sessions,
  whose main tab is Claude or Codex, with no pi tab.

The Sessions tab has three sections, and a fourth at its foot:

- **Open**: every open session, the one on screen first. A project's session shows a folder icon
  and `project ·` before its title; a chat shows a speech bubble. Only shown while something is
  open.
- **Projects**: a tree. Git repositories are top-level rows; other folders nest under the
  folder they sit in, or share a group row (see [A tidy project list](#a-tidy-project-list)).
  The selected project is expanded with its sessions (the first eight, then **Show more**),
  and **+ New session**. Its Claude sessions are listed with its pi sessions, marked **Claude**.
- **Chats**: your chats, with **+ New chat**.
- **Usage**: after Chats and the other machines, how much of each coding-agent account's plan
  limits you have used (Codex and Claude Code; see [Usage](#usage)). Click its header to fold it to one
  line per account.

**Other machines** (with **Machines over SSH** on, as it is by default). **+ Add a machine…** at
the end of the sidebar (or **Add a machine…** in the palette) opens the add field in Settings ›
Machines. Type how you reach it with ssh, `user@host` or a name from `~/.ssh/config`, then Enter
(for another port, add a `Host` entry with its `Port` to `~/.ssh/config` and type that name).
Deckhand calls it by its host's name (`nuc` for `me@nuc.local`; **Rename…** changes it). Once it
is added, Settings closes and you are back at your session, with the machine in the sidebar (an
add started on the Settings page stays there).

**Its header.** This Mac's own sections (Open, Projects, Chats) sit under a header of their own:
a green dot, this Mac's name and *this Mac*. Each machine follows under its name, with a dot
(green online, amber when it needs you, red when its install failed, grey offline) and its status
in a word or two (*Online*, *Offline*, *Connecting…*, *Needs you to log in*: the Jobs tab and
Settings use the same words), or a note of up to two lines that says what is wrong. Point at its
name for why, and ssh's own words. Its button, when there is something to do: **Log in…** (ssh
wants a password, a host key or a code: a shell tab here runs `ssh` to it so you can answer, in a
new chat if no session is open, and the link connects once you are in), **Connect**, **Take
back**, **Try again**, **Install…**, **Retry** (a failed install), **Update** or **Keep
running…** (see [Installing and updating other machines](#installing-and-updating-other-machines)),
and **Cancel** while an install runs. Its **…** (or a right click) has **Connect**, **Log in…** or
**Take back**, **Add folder on nuc…**, **Open web page…**, **Rename…**, **Remove…** and
**Machines settings…**; this Mac's **…** has **Add a machine…** and **Machines settings…**. Click
a header (this Mac's too) to fold it: a folded machine shows only its sessions that wait for you,
and its header counts its open sessions. This Mac's fold is saved; other machines' last until
Deckhand quits. A machine that refuses this Mac says to turn on **Allow other machines to
connect** on it, and one that is not a Mac or Linux says so; fix it there, then click **Try
again**. Deckhand retries an offline machine on its own, less and less often, but never one that
needs you (to log in, or to allow this Mac) until you click.

**Its sessions and projects.** Under the header are its open sessions, then its projects, drawn
as this Mac's (an open session's age is not known here) and thinned by the filter and the
Running, Waiting and Pinned chips. Its projects are the folders where pi or Claude Code have
sessions there, and the folders you add with **Add folder on nuc…** (its **…** menu, and under a
machine with no projects yet): type the folder's path on that machine in the palette
(`~/code/app` or `/srv/app`; there is no file browser of another machine). That machine's
Deckhand checks it is a folder there and keeps the project as if you had added it at its own
window; it is offered only while both Deckhands are new enough. The palette names the machine of
items on another one (*… · on nuc*). Click an open session to show it, or a project's session to
open it there. **+ New session** under a project starts one there, with that machine's own coding
agents and accounts (Codex only once that machine's Deckhand starts Codex tabs; an older one says
to update it). On a machine with no coding agent yet, **+ New session** still opens a session:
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
on nuc*). It selects that project and starts a fresh session there, as **+ New session** does.
If the machine went offline or restarted, or the project moved, after the menu was drawn,
nothing starts and a toast says so. **New session on another machine…** in the palette does the
same for the selected project. Nothing of this Mac's goes with it: not the conversation, not
your uncommitted changes, not a path, account or git state. Push or sync your work first.

**Continue this conversation on another machine.** A pi session of one of this Mac's projects
(its row's or open row's menu) also has **Continue this conversation on nuc in api** for each
such project on a machine whose Deckhand can take one; **Continue this conversation on another
machine…** in the palette does it for the session on screen. It copies pi's transcript file to
that machine, whose Deckhand forks it into a **new session** in that project's folder with
`pi --fork` (pi 1.4.0 or later there): the conversation goes on there with a new id. The session
here stays as it is. The whole transcript goes, with everything in it: what you and the agent
wrote, and the file contents, command output and anything else its tools read or printed. Only
pi sessions (not Claude Code or Codex), only from this Mac to another machine, only from your
click in this window (not Atlas, a script or another machine viewing this one), one at a time,
at most 256 MB. Paths in the history still name this Mac's folders, and your working tree does
not go with it: push or sync it yourself. Sending the same conversation again opens the same
session there; after more turns here it makes another one.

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
- **Missing folders are hidden.** A project whose folder is gone (deleted, or on a drive that is
  not plugged in) is hidden unless pinned, open or waiting for you. **Show hidden** lists it,
  greyed and tagged **folder missing**, and the filter finds it. It comes back by itself at the next scan once the folder
  is there again (the gear's "Rescan sessions" scans now).

Under **Show hidden** every hidden project carries its reason: **temp**, **folder missing**, or
**hidden** (hidden by you). To see every folder as its own top-level row again, turn off **Tidy
project list** in Settings › Sessions & chats (or the palette); it is on by default and remembered.

### Status marks

A mark on a tab says what the program in it is doing, and a mark after a session's row says the
same for the most urgent of its tabs (a project's row: of its open sessions). Each status has its
own shape as well as its colour, so you can tell them apart without the colour:

| Mark | Meaning |
|---|---|
| a quiet small dot | open, nothing going on (or not reporting yet); a row that is not open has no mark |
| a turning arc (blue-green) | working; it holds still with **Reduce motion** |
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

Waiting work is never hidden: hidden rows, folded sections and filters always leave sessions
that wait for you visible.

### What needs you, everywhere

**The fleet pill** sits in the top bar, left of the bell, whenever anything is going on in your
open sessions, on this Mac and on every machine that is online. It counts sessions, each once, at
its most urgent:

| Part | Counts |
|---|---|
| a solid disc and a number (amber; red when an error is among them; **!** when all are errors) | sessions that need you: waiting for you (a permission, a question, a login) or stopped with an error |
| a check and a number (the accent) | sessions that finished while you were not looking |
| a turning arc and a number | sessions where something is working and nothing needs you |

A part with nothing to count is left out, and with nothing going on there is no pill. When the
top bar is narrow it shows only its most urgent part. Hover it to read the counts in words ("2
need you, 1 finished, 3 working"). Click it to go to the next session that needs you, as ⌥⌘A
does ([To go to what needs you](#tabs)); when only work is going on, a click goes to the next
working session. The same numbers are on the Dock icon (the sessions that need you) and next to
each machine's name in the left column (that machine's alone, also while it is folded; an
offline machine shows none, and on a narrow column they give way before the name).

**With no session open**, the centre shows the same counts in words instead of "No session
open", and up to five of those sessions, the ones that need you first (in ⌥⌘A's order): each
with its mark, its project and title, which machine it runs on (when you have more than one) and
for how long. Click a row to go there. **Go to next** (⌥⌘A) shows while something needs you,
next to **New chat** and **Add project…**. With nothing going on, it says "No session open" as
before.

**The Attention view** turns the Sessions tab into one list of your open sessions on every
machine, ordered by what needs you. Switch with **By project | Attention** at the top of the
Sessions tab, ⌥⌘. (**Attention view** in the View menu; **Toggle Attention view** in the
palette); Deckhand remembers which one you use.

```
NEEDS YOU  2
 api · Schema              9m · Which index?        nuc       ?
 web · Login page          3m · Apply these edits?  this Mac  ⚿
FINISHED  1
 infra · Bump deps                              1m  studio    ✓
WORKING  3
 deckhand · Relay                              12m  this Mac  ◜
IDLE  4 ›
```

- **NEEDS YOU** is waiting for you (a permission, a question, a login), then stopped with an
  error; **FINISHED** finished while you were not looking; **WORKING** is busy and needs nothing;
  **IDLE** is every other open session (folded: click its heading to show them). An empty group
  is left out.
- Within a group, the one that has been in that state longest comes first. ⌥⌘A walks this same
  order, starting after the session you are in.
- Each row is an open session's row, as in the Open section: its project, title, how long, what it
  asks, its mark, and the machine it runs on when you have more than one. Click a row (or press
  Enter) to go to that session, on the tab that needs you. With the filter field focused (⌥⇧⌘F),
  ↑ and ↓ move through the rows. The filter and the **Running**, **Waiting** and **Pinned** chips
  work on the list too; waiting sessions always show.
- Machine headings, Projects, Chats and **+ Add a machine…** are not shown here. The line at the
  bottom ("3 machines · By project") goes back to the tree.

**The Deck view** shows the whole fleet at a glance: the centre becomes a grid of cards, one for
each open session on this Mac and on every machine that is online, in the Attention view's order
(needs you, finished, working, idle), each group under its own label. Open it with ⇧⌘\ (as
Safari shows all its tabs), the four-cards button left of the fleet pill in the top bar, **Deck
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
- Click a card, or move to it with the arrow keys and press Enter (↩), to go to that session, on
  the tab that needs you; the deck goes away. Hover a card for **Peek** (look at it without going
  there: [Peek](#peek)) and its **…** (the session's menu, as on its row; right-click works too;
  another machine's card has Peek only). Esc, ⇧⌘\ again or the button goes back to the session.
  Opening a session any other way (its row, ⌥⌘A, a notification) closes the deck too.
- Since no session is on screen, nothing you type, paste, click or scroll reaches one, and none is
  marked seen: a session that finishes meanwhile stays unread. Shortcuts that act on a tab (⌘W,
  ⌘T, split…) do nothing, as with no session open; the ones that go somewhere (⌥⌘A, the session
  shortcuts, ⌥⌘`) go there, and the deck goes. The window's title is "Deckhand" and the Open
  section has no current row while it shows. If ⌘Q closes only the window while the deck
  shows (the default), the window comes back to the deck; if Deckhand Core stops too (**Quit
  Deckhand and Stop All Sessions…**, ⌘Q with the background core off, a restart of the Mac),
  Deckhand opens next time on the session you were in.
- [Peek](#peek) works over the deck: **Peek** in a card's **…** menu, or ⌃⌥⌘A, shows that session
  in its panel over the cards (the session you were in too); Esc closes the peek and leaves the
  deck, **Open** (⌘↩) goes to the session and the deck goes too. Opening the deck closes a peek.
- Every card is 288 px wide, as many columns as fit, never stretched (one column: up to 360 px);
  the grid scrolls when it is taller than the window. Opened with no session on screen, the deck
  keeps the empty centre's buttons; with nothing open at all it says "No sessions open" and what
  to do, with **New chat** and **Add project…**.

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
  **Peek at next needing you** (⌃⌥⌘A, Window menu or the palette) peeks at where ⌥⌘A would go.
- **Peek is for looking**: nothing you type, paste or click reaches the peeked tab. **Open (⌘↩) to
  answer**. Its keys work like the notifications popover's:

  | Keys | What they do |
  |---|---|
  | ⌘↩ | **Open**: the peeked tab becomes the tab on screen, and the peek closes |
  | Esc | **Close** the peek |
  | ⌘W | close the peek (never the tab under it) |
  | ⌥⌘A, ⌃⌥⌘A | peek at the next one that needs you; ⌥⇧⌘A the one before |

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

- **To add a project**, click **+** on the PROJECTS heading and pick a folder, drop a folder onto
  the left column (anywhere but the Files tab's list, where a drop copies files: see the Files
  tab), or use the palette's "Add project…" (with nothing open, the centre has an
  **Add project…** button beside **New chat**). From a terminal, `build/deckhand DIR`
  adds DIR and starts a new session there.
- **To open a session**, click it. If it is already open, Deckhand shows it instead of starting it
  twice.
- **To start a new session in a project**, click **+ New session** under it (or the **+** on its
  row), use the **⌄** menu, or press ⇧⌘N (in the selected project). `build/deckhand --claude DIR`
  starts a Claude session in DIR.
- **To start a new chat**, click the New chat button in the top bar or **+ New chat**, or press ⌘N.
- **Which agent starts.** Deckhand looks for pi, Claude Code and Codex the same way, as a new tab
  would find them: on your PATH, in the folder its own installer uses, in nvm's and fnm's folders
  (nvm loaded lazily too), then by asking your login shell (so one that another setup in
  `~/.zprofile` puts on PATH is found too); a tab starts the copy Deckhand found. It never runs
  them to find out. With more than one installed, **New session** and **New chat** open a small picker: **pi**,
  **Claude Code** and **Codex** (once per account when you have several), each with its icon,
  under the button or row you used. ↑↓ and Enter, a number key (1, 2…, the keypad's too) or a click picks; Esc closes it. The one you used last comes first and is selected, so
  Enter starts it again. With only one installed it starts at once, without a picker; with
  neither, a message says how to install one. Deckhand looks again each time you start one, so a
  harness you just installed is offered. The same picker opens from a project's **…** menu
  (**New session**) and a worktree's **New session here**.
- **To select a project**, click it; click it again to fold it.
- **To act on a row**, hover it and click **…**, or right-click it (or ⌃-click). A hovered session
  row's buttons float over its right end (its time and status), so its title keeps its full width
  even in a narrow column; the Files tab's rows do the same with their **…**. A project row's
  buttons take their place in the row, so its **N folders** toggle stays in view. Projects offer
  Pin, New session, New job for this project…, Rename…, the session order, Reveal in Finder, Copy
  path and Hide. Sessions offer Pin, Reveal in Finder, Copy path (of the session file), Copy
  session info, Send to Atlas, [Peek](#peek) (open sessions that can be peeked), Mark as unread
  (open sessions; Mark as read when it is), Hide, Restart session and Close session. Another
  machine's open session, while that machine is online, offers Peek, Mark as unread (or read) and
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
- **To start a job for a project**, click **New job…** under the selected project (below
  **+ New session**), or use its menu's **New job for this project…**: the [job
  sheet](#the-job-sheet) opens with that project chosen.
- **To give Atlas a session's details**, hover the session and click **ⓘ**: a menu shows the
  session's info (its id, session file, project, folder, title, when it was created and last
  changed, and its model when the session file's header names one) with **Copy session info** and
  **Send to Atlas**. The same two are on the session's right-click menu. The info is a short
  block of `key: value` lines that Atlas can use to look the session up; Deckhand reads only the
  session file's first line (its header) and the file's dates, never the conversation. **Send to
  Atlas** switches to Atlas's Chat tab and puts the block into Atlas's input without sending it: type
  your question after it and press Enter. While Atlas's pi is starting the block waits for it.
  When it cannot go in (Atlas waits for you, its model selector is opening, or its input does
  not take pasted text), the block is copied to the clipboard instead and the bell says why.
- **To pin** a project or session to the top of its section, click the pin on its row or use
  **…** → Pin. Pinned rows get Move up / Move down in the same menu.
- **To rename a project**, use **…** → Rename…, or the palette's "Rename project". A pi session
  is named in pi: type `/name My title` in the session, or, while it is open here and pi is idle,
  **…** → Rename… on its row (type the name, Enter): Deckhand asks that pi to name it, as `/name`
  does, so pi's own session list shows the name too. A Claude row: **…** → Rename….
- **To hide** a project or session, use **…** → Hide. Nothing is deleted.
- **To see hidden rows**, click the sort button on a section heading and tick **Show hidden**
  (or the palette's "Show hidden projects and sessions"). Hidden rows then show, and their menu
  offers **Show again**.
- **To sort** a section, click the sort button on its heading: Recent activity, Name, Created or
  Needs attention (sessions waiting for you or stopped with an error first, then those that
  finished while you were away, then working ones, then the rest).
- **To fold** a section, click its heading. A folded Open section still shows waiting sessions.
- **To filter**, press ⌥⇧⌘F (or click the Filter field) and type: words match project names and
  paths and session titles, loosely. The **Running**, **Waiting** and **Pinned** chips under it
  narrow the list further. Esc in the field clears it.
- **New sessions** started outside Deckhand (pi, Claude Code or Codex in a terminal, Codex
  Desktop) show when you come back to the window, or a paired browser connects: Deckhand looks
  again then, at most once every 3 minutes. To look now, use the gear's "Rescan sessions".

### Chats settings

In Settings › Sessions & chats, and the palette.

Chats start as full agents (pi, Claude Code or Codex), as in a project. What a chat's agent may
do is up to the chats folder's own instructions, which you write: its `AGENTS.md` (pi and Codex;
**Edit chat instructions**) and a `CLAUDE.md` there for Claude Code.

- **Chats folder…** picks another folder for new chats; chats already in the old folder stay
  there, and that folder becomes an ordinary project. **Chats folder: back to the default**
  undoes it (the main folder's `chats/`, or `~/Chats` without a main folder). The same as
  Settings › Folders' chats row (see [Your folders](#your-folders)).

### Action items

A pi agent can leave non-blocking questions, choices, or clarifications for you using its
`action_item` tool without pausing its current turn. Open items appear at the top of the session's
right sidebar (regular sessions, Chats, and Atlas Control Center) in the native macOS window under
**Action items**. Paired desktop web and phone clients also show open action items read-only at the
top of the session's right panels (and as previews on Deck cards); answering stays in the native
macOS window:

- **Answering:** click any item in the right sidebar — or run **Answer open action item** from the
  command palette (⌘K) — to open its overlay with the asking tab/session, title, framed Markdown
  context (rendered strictly as data), optional fallback plan ("Agent's plan if you don't answer"),
  choices, and multi-line answer box (capped at 4,096 bytes). Clicking outside the card does
  nothing.
- **Drafts and edited questions:** closing with **Esc**, **×**, or **Cancel** keeps a draft of your
  choices and typed text in memory until you submit or the item disappears. If the agent edits an
  open question while you have it open (or while a draft is saved), Deckhand clears any stale
  option ticks, keeps your typed text, and shows *"The agent changed this question. Review it and
  answer again."*
- **Keyboard controls:** press **1**–**9** to pick or toggle the first nine choices while the
  answer box is not focused (options 10–12 have no digit shortcut), **↑** / **↓** to move through
  choices and **Space** or **Return** to pick/toggle the highlighted choice, **Tab** / **⇧Tab** to
  move between choices, the answer box, Cancel, and Submit, **⌘↩** to submit, and **Esc** to close.
- **Long content:** everything wraps inside the card, long unbroken paths and URLs too (in the
  context, the choices, your answer and the footer's message), and the card's body scrolls while
  **Cancel** and **Submit** stay in view. Tabbing into the answer box, typing, **Return**, pasting,
  an input method's text, the arrow keys, **Home**/**End**, ⌘←/⌘→, **Delete** and **Backspace**
  scroll it back into view, keeping the line with the caret on screen.
- **Delivery and editing:** answers submitted while the agent is working queue as **queued** and
  arrive together as one follow-up message when the turn finishes normally (or start a turn
  immediately if the agent is idle). If you stop the agent with **Esc** or navigate with `/tree`,
  queued answers are held (including across `/reload` or restart) instead of restarting the agent:
  they go with the agent's next run (normally your next prompt, or any run another extension
  starts), and answering or editing an item while the agent is idle sends all held answers
  together right away. Click a queued item before delivery to edit your answer.
- **Attention:** while the agent works, its status stays working; once it becomes idle with open
  action items still unanswered, the session shows a **?** mark.
- **Turning it off:** toggle **Action items** (`action-items`) in Settings › Harnesses & Accounts › pi.

### Usage

The **USAGE** section at the bottom of the right sidebar (below Todos, Subagents and Background
shells) shows how much of each coding-agent account's plan limits and recent local token/cost spend
you have used: one row per Codex account (Settings › Harnesses & Accounts › Codex), once Codex is
installed; one per Claude Code account (Settings › Harnesses & Accounts › Claude Code: each config folder
its own row, even two folders signed in to one account), once Claude Code is installed; and one per
provider used in pi sessions over the last 30 days — **Antigravity** (per account) and every other
pi provider (Anthropic, OpenAI, Google, OpenRouter, OpenCode, and custom providers), aggregated
incrementally from `~/.pi/agent/sessions/` with zero network calls and zero credential reads.
Other machines' accounts come later.

- **A row**: the account's name and how old its numbers are (*4m ago*), then one bar per limit
  window: **5h** (the five-hour window) and **wk** (the weekly one), each with the percent used
  and when it resets (*resets 15:40*, or *Tue 9:00* further off). A bar turns amber from 80% and
  red from 95%, or when Codex says a limit is reached (the row then also says *limit reached*);
  the percent is always written beside it, so the colour is never the only sign; *?* is a
  percent Codex did not say. A reset time already gone when Codex answered reads *reset passed*.
  A narrow column drops the reset time first.
- **Instead of bars**: *not read yet*; *no plan limits (API key)* (an account signed in with an
  API key has no plan windows; a Claude Code account on *Bedrock*, *Vertex* or another provider
  says which); *signed out* (sign in on Codex's own screen in a Codex tab of that account, or run
  `CODEX_HOME=<its folder> codex login`; for Claude Code, `/login` in a Claude tab of that
  account); *can't read: …* (the agent could not answer, and why).
- **Point at a row** for the plan, every window (a model's own limits too: Claude Code's weekly
  Opus and Sonnet windows), credits or Claude Code's extra usage and spend, where the numbers come
  from (*Codex app-server*, *Claude status line* or *background check*), the account's folder and
  when it was read, and why the last read failed, if it did.
- **Folded** (click **USAGE**): one line per account, its fullest window (*5h 82% · 4m ago*).
- **Room for the rest**: the section takes at most about a third of the sidebar's height; more
  accounts scroll inside it. While the tab has open **Action items**, USAGE folds on its own; click
  **USAGE** to unfold it anyway on that tab (until it has no open Action item; other tabs with open items keep it folded). That click never changes your own fold.
- **Old numbers**: a row read more than an hour ago fades. Once a window's reset time has passed
  since the read, it says *reset at 15:40, no new data* instead of an old percent. A read that
  fails keeps the last numbers (the hover says why). After a restart the last numbers show again,
  with their age.
- **Full Usage page**: click **Details** in the USAGE header, click any row in the USAGE section,
  or run **Usage** from the command palette to open the full Usage view in the centre — showing all
  plan-limit accounts (including per-model windows like Claude Code's Opus and Sonnet limits), a
  Today / 7d / 30d breakdown of tokens, USD cost, and top models across every pi and Antigravity
  provider, and a **Subagents Breakdown** section (hidden when zero 30-day subagent spend exists,
  and showing a period-accurate empty state when the selected period has no subagent activity) with
  the **Parent vs Subagents** spend split and **By Role** table (`deckhand.worker`,
  `deckhand.reviewer`, `deckhand.researcher`, custom roles: runs, tokens, USD cost, and average
  duration — capping at 16 rows and folding overflow roles past 15 into an `other` bucket so By Role
  always sums to the Subagents total). Click **Refresh** (or press **R**; the button shows
  **Refreshing…** while a refresh is in flight) to re-read usage now, or press Esc / click **Close**
  to return to your session.
  Antigravity rows count the tokens agy really spent: a subagent's reply shows its context size to
  pi, but Deckhand counts its real totals, and agy's compactions are counted with the next reply.
  The summaries pi writes when it compacts or summarizes a branch are counted with the model that
  wrote them, for every provider (before, a pi summary's tokens were not counted at all).
- **In a browser** ([Deckhand in a browser](#deckhand-in-a-browser)): the same page, from
  **Usage** at the foot of the left column, the top bar's Usage button or the palette, and a
  compact **Usage** footer at the foot of the right column
  ([the Usage page in a browser](#usage-jobs-and-diffs-in-a-browser)).
- **When it reads**: only while you can see the section: the right sidebar open, the section
  unfolded and in view (or the full Usage page open), and the window shown (not hidden, minimised, on another Space or behind a
  locked screen). Then every 5
  minutes, and 30 seconds after a turn in a Codex tab of that account ends (at most once a minute
  per account), one account at a time. A Claude Code account's background check waits while one
  of its tabs gave newer numbers (below). **Refresh usage** (the palette) reads every account now,
  folded or not; it is yours only (agents and scripts can't run it).
- **Two folders, one account**: when two Codex homes are signed in to the same ChatGPT account
  they share one row (the first one's), and the hover names both folders.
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

**Claude Code's rows** get their numbers two ways, each with its own switch in Settings › Harnesses &
Accounts › Claude Code (both on by default; only you can change them):

- **Show Claude usage (wraps your status line)**: a Claude tab reports its account's 5-hour and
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
- **Check Claude usage in the background (starts claude briefly)**: while the section is shown,
  every 5 minutes (and with **Refresh usage**), for an account none of whose tabs gave numbers in
  the last 5 minutes, Deckhand starts `claude` headless with that account's `CLAUDE_CONFIG_DIR`
  (as its tabs get it), asks it for its usage (`get_usage`, the same numbers as Claude Code's
  `/usage`, with the weekly model windows) and stops it, one account at a time, after at most 30
  seconds. It never sends a prompt, so no model is called; Claude Code fetches the numbers with
  its own sign-in. It runs without your hooks or MCP servers and saves no session.

**Deckhand never reads Claude Code's credentials (`.credentials.json`, the Keychain) or
`.claude.json`, and never calls an Anthropic endpoint itself.** It keeps only the numbers and times,
as for Codex.

## Tabs

Each open session has one main tab, always first: **pi**, or **Claude** or **Codex** in a Claude or
Codex session. Beside it go any number of **shell tabs**, **Claude tabs**, **Codex tabs**,
**editor tabs**, **browser tabs** and **app tabs**.

- **To open a shell tab**, click **+** in the tab strip or press ⌘T. It starts your login shell
  in the session's folder. The Files tab's row menu also has **Open terminal here**.
- **To open an app tab** (a program that draws into the tab, such as a game engine), pick
  **New app tab…** in the **+** menu or the palette, then type the command to run (or pick one
  of the project's `.deckhand/apps.json` entries) and press Enter. It runs in the session's
  folder; its output goes to a log. Keys, clicks and the wheel go to the app while it is on
  screen and nothing else has the keyboard. If the app exits, its last picture stays, dimmed,
  under a bar with **Restart** and **Log**; if it stops drawing, the bar says "No frames for Ns",
  or "not responding" with **Restart** and **Wait**. The bar's **Inspect** button (or **Inspect
  app boxes** in the palette) draws the boxes the app reports (its entities, panels…) over it:
  point at one to see its label, click one to write a comment on it for the agent ([Comments for
  the agent](#comments-for-the-agent)). While Inspect is on, the mouse over the tab is Deckhand's; keys still go
  to the app. Agents drive it with `app_call` (any method the app offers; they ask it
  with `tab.describe`), `app_input`, `app_events` and `app_screenshot` (see PROTOCOL.md).
- **To open a Claude tab** (Claude Code in a terminal), pick **New Claude tab** in the **+**
  menu, the File menu or the palette, or **New Claude tab here** in a session row's menu, or
  press ⌥⌘T. See
  [Claude Code tabs](#claude-code-tabs).
- **To open a browser tab** (a web page, Chromium inside Deckhand), pick **New browser tab** in
  the **+** menu, the File menu or the palette: a blank page opens with the keyboard in its
  address field. Type an address and press Enter (or **Go**). See [Browser tabs](#browser-tabs).
- **To switch tabs**, click one or press ⌘1–⌘9; ⇧⌘] and ⇧⌘[ go to the next and previous tab.
  ⌥⌘↓ and ⌥⌘↑ go to the next and previous open session (Window menu).
- **To go back to the session you were just in**, press `` ⌥⌘` `` (**Recent session**, Window menu or the
  palette): it switches between the last two sessions you looked at, as ⌘-Tab does between apps,
  on this Mac or an online machine. `` ⌥⇧⌘` `` (**Least recent session**) goes to the one you looked at
  longest ago, so pressing it again walks through them all. (`` ⌘` `` alone stays macOS's: the next
  window. ⌃⇥ stays the program's in the tab.)
- **To go to an open session by its place**, press ⌥⌘1 to ⌥⌘6: the first to sixth row of the
  sidebar's Open section as it is ordered now (the session on screen is row 1, then those waiting
  for you, then the most recently shown). In the Window menu and the palette they are Go to open
  session 1 (⌥⌘1), Go to open session 2 (⌥⌘2), Go to open session 3 (⌥⌘3), Go to open session 4
  (⌥⌘4), Go to open session 5 (⌥⌘5) and Go to open session 6 (⌥⌘6).
- **To go to what needs you**, press ⌥⌘A (**Next needing you**, Window menu or the palette): the
  next open session that needs you, on this Mac or another machine that is online, with the tab
  that needs you on screen. Waiting for you (a permission, a question, a login) comes first, then
  errors, then finished and not seen; within each, the one that has been so longest first (then
  this Mac's sessions and each machine's, in the order you opened them), the order of the
  [Attention view](#what-needs-you-everywhere). Press it again for the next one; it goes round. The session you are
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
  palette's **New app tab…**; nor is another machine's page (**Open a machine's web page…**: its
  connection ends with its tab), or any page at `127.0.0.1`, where those open. A close counts once
  it happens: if it asks first and you press **Cancel**, it is forgotten, and pressing × again
  while it asks is still one. The list is in the window's memory only, never saved; a tab whose
  session you closed since is skipped. With nothing to reopen it
  says "No closed tab to reopen".
- **Right-click a tab** for its menu: **Split pane right**, **Split pane down**, the **Move tab to
  the pane …** that apply, and **Close tab** (on the pi tab: **Close session**, which asks first).
- **To split the centre into panes**, press ⌘D (**Split pane right**) or ⇧⌘D (**Split pane
  down**), or pick either at the end of the **+** menu (the ⌄ beside **+**, or a pane's own
  **+**) or a tab's right-click menu: the pane with the keyboard splits in two and a new shell opens in the new half. A
  session has at most 8 panes, and a split needs room for two panes of at least 240 × 140
  points. Once split, each pane has its own strip of tabs (they leave the title bar), with a
  **+** whose menu opens a new shell, Claude, browser or app tab in that pane; the pane with the
  keyboard has an accent line under its strip, which glides to the next pane's strip when the
  keyboard moves. The other panes are dimmed slightly (their content, not their strip), so the one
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
  - **To drag a tab**, press it and move the pointer a few points (a click without moving still
    just shows the tab). A copy of the tab follows the pointer and shows where it will land:
    - over a strip of tabs (a pane's, or the title bar's while there is one pane): a line
      between two tabs; drop to put the tab there, which also reorders tabs in their own strip;
    - over a pane's edge (its outer quarter on each side): the half the tab would take is
      tinted; drop to split that pane that way with the tab in the new half. This is also how a
      session with one pane gets its first split from the title bar;
    - over the middle of another pane: the pane is tinted; drop to move the tab into it.
    Elsewhere the pointer shows that the tab can't go there, and letting go there (or outside
    the window) changes nothing. Press Esc to cancel. A split the session has no room for (8
    panes, or a pane too small for two halves) shows red with why, and dropping there changes
    nothing; a pane's only tab dropped beside another pane is never refused for the 8-pane limit,
    since its own pane closes. The session's pi tab (or Claude main tab) can move to another pane
    or split one too, but it always stays first in its strip.
  - **To resize panes**, drag the line between them; double-click it to make the two sides
    equal. **Even out panes** (palette, Window menu) gives every pane equal room.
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
    which tabs sit side by side, and the tabs it opens (a file it shows, a page, an app, a
    page its click opened) go behind what you see, in the pane that holds its own tab (a file
    right next to it), wherever you have moved that tab. Tabs you open go in the pane with the
    keyboard.
    Atlas can split, move and focus panes when you ask it to.
- **If pi exits** (it crashed, failed to start, or you quit it), its tab keeps its last output
  under a bar that says how it ended ("pi exited (code 1)", or the signal that stopped it, such
  as "signal 1 (SIGHUP)"); the tab and its row in the Open section say so too when you point at
  them. Click **Restart** to start pi again in the same tab on the same session. When it did not
  end cleanly the bar also has **Restart with model…**: pi starts again and opens its own model
  selector, so you can go on in the same session on another model (for example after a rate
  limit); not when pi was not found (code 127: see Troubleshooting). Opening the session again
  (its row, the palette, the bell) restarts it too. If pi cannot start, the tab stays as it was
  and a message says so.
- **To restart a session's agent process fresh**, click the circular arrow (**Restart session**) in
  the tab strip, choose **Restart session** from the session's row menu or **File › Restart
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
  index is still building — and scoped to the tab's own project and global notes, with
  secrets/emails redacted, excerpts data-fenced, and `open` returning surrounding turns or
  overlapping Markdown chunks). `deckhand --skill` prints its manual;
- your session's **comments** ([Comments for the agent](#comments-for-the-agent)) with your next message to
  Claude, the same way they go to pi;
- hooks that tell Deckhand Claude's session id and whether it is working or waiting for you,
  and what Claude is doing: its **todos** and **subagents** (each subagent's time, the tool it
  is using and its own todos), and its **Background** work (background shells, monitors and
  scheduled wakeups, as of Claude's last turn), shown in the right column while its tab is the
  one on screen (the same look as pi's Todos and Subagents; on pi's tab you see pi's). Deckhand
  can't stop Claude's background shells: ask Claude to, or restart it. Background work doesn't
  change Claude's status mark: when its turn ends, it is done (a restart names what would stop).
  These hooks run in the background and add nothing to Claude's conversation;
- Deckhand's bundled subagents (`worker`, `reviewer`, `researcher`, `simplifier`) plus any custom
  global (`<main folder>/instructions/agents/<slug>.md`) and registered-project
  (`<project>/.deckhand/agents/<slug>.md`) profiles managed in **Settings → Subagents** (with user-editable YAML frontmatter — no writer/read-only lockouts — up to
  64 KiB edited / 128 KiB read): on launch, Deckhand stages active Claude subagents into an
  immutable content-addressed plugin directory (`<data dir>/harness-skills/claude-deckhand/<sha>/`)
  passed via `--plugin-dir`, plus an optional `--agents` JSON flag (128 KiB cap, global user-owned
  agents only when `mcpServers` or `permissionMode` is set, never overriding Claude Code built-in
  names, and skipped if you pass your own `--agents` flag). Running subagents render as structured
  clickable **Subagent cards** in the right sidebar (with live elapsed time, model/tool/todo chips,
  indented live todos, and click-to-open redacted local transcript excerpt — never opening
  credential files and never forwarding `args.Prompt`); editing, creating, adopting, or resetting a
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

**Claude sessions.** **New session** (**+ New session** under the selected project, the project's
**…** menu, the **⌄** menu, ⇧⌘N or the palette) offers **Claude Code** beside pi when both are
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
**Hide**, the filter, the **Running**, **Waiting** and **Pinned** chips and **Sort sessions by
attention** treat these rows like pi's (sorting by **created** uses their last use: Deckhand does
not know when Claude Code made them). Click a closed one to resume it (`claude --resume`, with
the extra flags it first ran with) in a Claude session; click an open one to go to it (also when
it runs as a tab of a pi session). The list comes from Deckhand's own record of the last 100
Claude sessions it ran, plus the Claude conversations you ran outside Deckhand (below).

**Every row shows its agent:** pi's logo for pi, Clawd (Claude Code's little orange mascot) for
Claude Code, a `>_` prompt for Codex, also on the tabs and in the **New session** picker.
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
- **Add account…** (Settings › Harnesses & Accounts › Claude Code, or the palette: **Add Claude account…**)
  adds any folder, with a folder picker; not your home folder, nor one that holds a project,
  the main folder or the chats folder (Deckhand keeps an account's folder out of the editor and
  Files).

With one account nothing changes: no names on rows. With several, **New session**'s picker lists
**Claude Code · Name** once per account (the project's last account first, else your default,
else the last one used), the menus list one **New Claude tab · Name** row per account, and every
Claude tab starts with its account's folder (`CLAUDE_CONFIG_DIR`, set again after your login
profile ran; the default gets nothing). In Settings › Harnesses & Accounts, the **Claude Code** card
lists each account with **Rename…**, **Make default** and **Remove…** (asks for confirmation in the
confirm bar before dropping it from Deckhand's list; its folder is untouched), then **Add account…** and **Scan again** (look for
folders again; with one account there is only a quiet **More accounts…** row); each account
also has its own settings files. Agents may start Claude
under an account you configured, never a folder of their own.

#### Antigravity accounts

pi's [Antigravity accounts](#google-antigravity-in-pi-tabs-preview) are listed beside Claude's, in
Settings › Harnesses & Accounts › **Antigravity**, once agy is installed (or there are several). An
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
- **Add account…** (or the palette's **Add Antigravity account…**) adds any folder with a folder
  picker; not your home folder, nor one that holds a project, the main, chats or data folder, a
  Claude Code config folder or a Codex home.
- Each row shows the sign-in method, whether it is signed in (Deckhand only checks that agy's
  sign-in file is there; it never reads it), how many models agy listed for it last, and its
  folder. **Rename…** changes its name in lists (its provider in `/model` keeps its id),
  **Make default** picks the account pi's `antigravity` tool and the `/antigravity` commands use
  when you name none, **Remove…** asks for confirmation in the confirm bar before taking it off the
  list (its folder is untouched and is not found again; add it again to bring it back). **Scan again** looks for profiles again. With one
  account there is only a quiet **More accounts…** row.
- **Signing in** is in a pi tab: `/antigravity login <name>` (the row says which). New accounts
  appear in pi's `/model` after the tab's next start or `/reload`.
- **The keychain.** agy signs a Google account in to one entry in the macOS keychain that every
  profile shares, unless it is told to keep the sign-in in the profile. One account uses the
  keychain: the default account (unless another one already does), as plain `agy` on this Mac
  does. It signs in and runs there, so a sign-in you already have keeps working after pi or
  Deckhand restarts. Its row says **signed in through the system keychain (not checked)**. Every
  other account signs in to its own profile. Deckhand never reads the keychain and never decides
  from a file whether you are signed in: agy is asked each time, and only when agy says there is
  no sign-in are you asked to sign in. agy 1.5.18 falls back to the keychain's sign-in for an
  account with none of its own, so a second Google account would run, and be billed, as your
  keychain account. Deckhand refuses that: the row says **no sign-in of its own**, and pi says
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
`--dangerously-skip-permissions`, turn on **Skip permissions in new tabs** in Settings › Harnesses &
Accounts › Claude Code (⌘,), or use the palette's **Skip permissions in new tabs**. It is off until you turn it on. With
it, Claude edits files and runs commands without asking you first, so turn it on only if you
trust what you run it on; Deckhand asks you to confirm when you turn it on. It applies each time
you start Claude yourself: a new Claude tab, session or chat, your own resume, a restored tab when
you show it, and your Restart. It is never stored with a tab, so once you turn it off, none of
those get it any more. Tabs and sessions that Atlas, a pi tab, a Claude tab or an app opens or
restarts never get it.

**Flags for a tab.** To start Claude Code, Codex or pi with command-line flags of your own (a
model, a permission mode, `--mcp-config`, Codex's `-m`, `-s`, `-a`, `-p`, `--search`, pi's
`--model` or `--thinking`), use **New Claude tab with flags…**, **New Codex tab with flags…** or **New Antigravity tab with flags…**
(the tab strip's **+**, a project's menu and the palette, while that agent is installed) or **New
session with flags…** (the **+**, a project's menu, the palette, and **With flags…** at the end of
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
tabs keep their flags (a resume, a restore and your Restart use them again); a pi session uses them
when it starts (pi itself remembers the session's model when it resumes). These flags are yours
only: Atlas, scripts and apps cannot pass them. For another machine's project they go there as you
typed them: that machine's Deckhand checks them and adds its own default flags, never this Mac's
(its Deckhand must be 0.7.0 or later). A Claude or Codex tab whose permission mode is not the
default says so after its title (**plan**, **accept edits**; **auto**, **bypass** in the warning colour…).
A Codex tab shows only what its start flags allowed (**bypass**, **full access**, **never asks**):
no badge there does not mean Codex asks first, since a mode set inside Codex or in its config is
not seen. The badge is information, not a lock.

**Default flags.** Settings › Harnesses & Accounts has a **Default flags…** row in each agent's card (in
the palette: **Default Claude Code flags…**, **Default Codex flags…**, **Default Antigravity flags…**, **Default Copilot flags…**, **Default pi flags…**): one line each, checked by the same rule
when you save it. They go before a tab's own flags each time you start that agent yourself (for
Claude Code and Codex: a new tab, session or chat, your resume, a restored tab you show, your
Restart; for pi: a new session), and a default the tab's own flags name too is left out, so
`--model opus` on a tab beats a default `--model sonnet`. Like **Skip permissions in new tabs**
they are never stored with a tab and never reach a tab Atlas, a script, a pi tab or an app starts.
Only you, at this Mac, can change them: not an agent, a script, another machine or a paired
browser.

**Without Claude Code.** Deckhand works the same without it: **New session** and **New chat**
start pi at once (no picker), and the Claude-only menu rows (**New Claude tab**) are not shown.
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
installed. Without pi, **New session** and **New chat** start the one you have at once (no
picker when only one is installed), `deckhand DIR` starts Claude Code (Codex when it is the
only one installed), Atlas's
button is not shown and ⌘J says that Atlas needs pi, and a job's run fails with "Jobs run pi,
which was not found…" (Atlas and jobs run on pi for now). The Settings page, the palette and the gear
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
  entries and counts (**What needs you**, ⌥⌘A, the fleet pill) as a Claude tab.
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
  again for its standalone install), as does Settings › **Harnesses & Accounts**.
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
- **Full access by default**: turn on **Full access in new Codex tabs** in Settings › Harnesses & Accounts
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
- **On another machine**: **+ New session** under one of its projects (or **New Codex tab** in its
  menu) starts Codex there, with that machine's own Codex, settings and sign-in (its own **Full
  access in new Codex tabs**, never this Mac's); its Codex rows open there too. It needs Deckhand
  on that machine to be new enough (Deckhand says to update it there otherwise) and Codex installed
  there. If Codex there is signed out, its own sign-in screen shows in the tab. **Full access in
  new Codex tabs** is each machine's own setting: the switch on this Mac does not apply to Codex
  tabs started on another machine.
- **Accounts**: a Codex account is a Codex home (the folder `CODEX_HOME` names). Make the folder
  yourself, then add it in Settings › Harnesses & Accounts › Codex › **Add account…** (or **More
  accounts…**, or the palette's **Add Codex account…**); Deckhand never creates or writes into it. Sign in on Codex's own screen in that
  account's first tab, or run `CODEX_HOME=<that folder> codex login` in a terminal. With several,
  New session's picker lists **Codex · Name** once per account, the menus **New Codex tab · Name**,
  and tabs and rows show the account's name; each tab runs with its account's `CODEX_HOME` (set
  again after your login profile), its conversations found on disk resume there, and Settings
  lists each with **Rename…**, **Make default** and **Remove**. Your default account (your shell's
  `CODEX_HOME`, else `~/.codex`) sets nothing. Like `~/.codex`, every account's sign-in, sessions
  and state stay out of the editor and Files (its `config.toml`, `AGENTS.md`, `prompts/`,
  `skills/`, `rules/` are yours). [CODEX.md](CODEX.md) has the details.
- **Usage**: each account's 5-hour and weekly limits show in the right sidebar's USAGE section,
  read from Codex itself ([Usage](#usage)).

### Antigravity tabs

An Antigravity tab runs Google's [Antigravity CLI](https://antigravity.google/docs/getting-started)
(`agy`) in a terminal tab, in the session's folder, with your login shell's environment and
**agy's own sign-in and settings**. Deckhand adds no permission flags or settings overrides:
agy's own prompts are the only approvals, and agy keeps updating itself as it does in a terminal.
For managed Antigravity account profiles (never `~/.gemini/`), Deckhand links its managed
`deckhand-skills` plugin (`config/plugins/deckhand-skills`) to share Deckhand skills and run
`SessionStart` / `PostToolUse` / `SubagentStart` / `SubagentStop` hooks for memory, instructions,
skill usage tracking, and structured right-sidebar **Subagent cards** (with click-to-open redacted
local transcript excerpts, strictly excluding credentials and never sending `args.Prompt`), and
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
  **New Antigravity tab with flags…** (the tab strip's **+**, a project's menu, the palette) asks
  for flags first.
- **Accounts**: Antigravity tabs share the accounts listed in Settings › Harnesses & Accounts › Antigravity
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
  **New Copilot tab** in a project's menu, **New Copilot tab here** in a session's menu, or the
  palette's **New Copilot tab** (in the session on screen). **New Copilot tab with flags…** (the
  tab strip's **+**, a project's menu, the palette) asks for flags on one line first; **Default
  Copilot flags…** (Settings › Harnesses & Accounts › Copilot, or the palette) sets defaults for every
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
- **Review Queue** opens the unified per-session panel combining **Code**, **Browser** and **App**
  comments:
  - **Source filter pills** (**All**, **Code**, **Browser**, **App**) with live counts, plus an
    **Open** / **All** status filter.
  - **Resolve / Reopen** (`comment_resolve`) marks a comment resolved (kept in the queue and
    skipped when sending to the agent) or reopens it.
  - **Code jump**: click a Code comment's `file:line` badge to jump straight to that file and line.
  - **Edit** (change its text; **Save** or Enter, **Cancel** or Esc) and **Delete** per comment.
    **Clear** removes them all; nothing is sent.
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
- **To paste a file's path**, drag its row from the Files tab onto the terminal (a selection of
  several: all their paths, separated by spaces). It goes to the pane you let go over, not the
  focused one.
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

Deckhand has a small code editor with syntax highlighting.

- **Highlighted languages**: C, C++, Objective-C, Odin, Go, Rust, Zig, Python, JavaScript,
  TypeScript (and JSX/TSX), Lua, shell, Makefiles, Dockerfiles, HTML, CSS, JSON, YAML, TOML, INI
  and Markdown (including YAML frontmatter, fenced code blocks, inline code, bold, links and HTML
  comments), in editor tabs and Markdown code blocks. Other files show as plain text.

- **To open a file**, click it in the Files tab (a single click opens a *preview* tab that the
  next click replaces; double-click, Enter or editing keeps it), or press ⌘P and type part of its
  name. A double-click on a preview tab keeps it too.
- **To jump to a symbol** in the active editor tab, press ⇧⌘O (**Go to symbol…**) or type `@` in
  ⌘P (for example `@init`): Deckhand lists functions, methods, structs, types, classes, constants,
  top-level keys and Markdown headings from the file's syntax tree, and selecting one jumps straight
  to its line.
- **Document breadcrumbs and Outline**: a slim breadcrumbs strip sits below the editor toolbar (hidden in images and refused files) showing the
  file path and enclosing Tree-sitter symbol chain (or nested Markdown headings) at the cursor line.
  Click any breadcrumb segment or the **Outline** button to toggle an inline scrollable Document
  Outline popover; click any symbol (or press Enter) to jump to its line, or press Esc / click
  outside to close.
- **Multi-cursor editing**: in any focused editable code editor (not Markdown preview, read-only
  diffs, refused files, or images), press ⌘D (**Select next occurrence**) to select the word under
  the cursor and add each next case-sensitive occurrence (wrapping around), ⇧⌘L (**Select all
  occurrences**) to select every occurrence at once, ⌥-click to add a cursor (or remove one by
  ⌥-clicking it again), and ⌥⌘↑ / ⌥⌘↓ (**Add cursor above** / **Add cursor below**) to add cursors
  vertically while keeping the column. Typing, Enter, Tab / ⇧Tab, Backspace, Delete, word/line
  edits, navigation, Copy/Cut (joining selections with newlines), and Paste (distributing one line
  per cursor when line counts match) apply across all cursors as one atomic undo step (⌘Z / ⇧⌘Z).
  The status bar shows the active cursor count; press Esc or click normally to collapse back to a
  single cursor. Elsewhere, ⌘D still splits panes (or duplicates in Files) and ⌥⌘↑ / ⌥⌘↓ still
  switch sessions.
- **To search across the project**, press ⇧⌘F (**Search in project…**): opens a full-centre search
  view over the current project's files (respecting `.gitignore`, skipping binary files, files over
  1 MB, credentials and `.git`). Toggle **Aa** for case-sensitive matching, **.\*** for regular
  expressions, and optionally narrow by file path or glob (`*.odin`, `src/`). Use ↑ and ↓ to move
  across grouped file matches, Enter (or click) to open the file at that exact line, and Esc (or
  ⇧⌘F again) to return; your last query and results stay remembered for the project.
- **To save**, press ⌘S or click **Save** in the editor's toolbar. Saving is atomic (a temp file,
  then a rename).
- **Find** ⌘F, **Find and replace** ⌥⌘F, next match ⌘G (⇧⌘G back), **Go to line** ⌘L (or ⌃G). Undo ⌘Z,
  redo ⇧⌘Z, toggle comment ⌘/, indent ⌘] and outdent ⌘[. The toolbar's **Wrap** toggles soft wrap.
  Right-click for Cut, Copy, Paste and more.
- **To diff a file with git HEAD**, click **Diff** in the toolbar (or right-click → Diff with
  HEAD, or the palette's "Diff with HEAD"). It opens a read-only diff tab.
- **When the file changes on disk**: a file without unsaved changes reloads by itself. With
  unsaved changes, a bar says "*file* changed on disk. You have unsaved changes." with
  **Compare** (a diff with the disk), **Keep mine** (your next save overwrites the file) and
  **Reload** (take the disk's version; one undo step). A file deleted on disk shows "Deleted on
  disk: ⌘S saves it again".
- **Images**: a PNG, JPEG, GIF (its first frame) or BMP shows as a picture, read-only: centred,
  shrunk to fit the pane (never enlarged past its own size), over a checkerboard where it is
  transparent, with its type, size in pixels and file size under it. It follows the file on disk.
  There is no zoom. Images over 64 MB or 100 megapixels, and images that cannot be decoded,
  say they can't be shown. WebP shows in a browser only; an SVG opens as text (a browser also
  previews it).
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

- **To open one**, right-click a `.md` file in the Files tab → **Open Markdown preview**, click
  **Preview** in an editor tab of a `.md` file, or press ⇧⌘V there (View ▸ Markdown preview). An
  agent can also show you one ([Files an agent shows you](#files-an-agent-shows-you)).
- **Toolbar**: **Source**/**Preview** switches between the document and its text (⇧⌘V; it keeps
  your place), **Find** (⌘F; ⌘G next match), **Open in editor** (to edit the file) and **Reveal**.
  The source view is read-only and also has **Go to line** and **Wrap**.
- **Links**: a click follows a link (⌃-click does not). A web link opens in your browser (when an
  agent asks to open one, Deckhand asks you first); a link to another `.md` file opens it in a
  Markdown tab; a link to `#a-heading` scrolls there; other files open in the editor.
- **Live reload**: when the file changes on disk (you save it in the editor, or pi edits it),
  the tab shows the new version. If the file is deleted, or becomes something Deckhand cannot
  show, the tab keeps the last version and says so at the bottom.
- **Images** with paths relative to the Markdown file, such as `![Diagram](images/diagram.png)`,
  show inline (PNG, JPEG, GIF and BMP; WebP too in the browser). The browser reads only files
  it can open inside a project or checkout. Remote images are never fetched; remote, missing or
  unsupported images show as alt text. Images load as they come near the screen, so a long
  document with many images shows them all; they are decoded in the background, so scrolling past
  large ones does not stall the window. Images over 50 megapixels show as alt text in the
  preview; they still open in an image tab.
  **Diagrams** (```` ```mermaid ```` blocks) show as code, labelled "diagram (coming soon)".

## The Files tab

**⇧⌘E** (or the Files tab at the top of the left column) shows the file tree of what you picked
last: the session you showed, or a project you selected in the Sessions tab (even while a session
of another project stays on screen). The header names the project. Press ⇧⌘E again to go back to
Sessions.

- **Git status** colours rows and adds a letter: green **A** (added) and **U** (untracked),
  amber **M** (modified), **R** (renamed) and **•** (a folder with changes inside), red **D**
  (deleted) and **!** (conflict). Gitignored files show dimmed; the header's eye (Hide ignored files /
  Show ignored files) hides them and takes them out of the selection, and is kept across restarts.
  `.git` never shows.
- **Icons**: each row has a folder (open or closed) or a file icon by kind: code, docs, config,
  images, shell scripts, package manifests and lock files, git files, `.env` files, archives and
  binaries, and agent instructions (`AGENTS.md`, `CLAUDE.md`).
- **Mouse**: a click opens a folder or previews a file; ⌘-click adds or removes a row, shift-click
  selects a range (neither opens anything); a right-click selects the row (one already selected
  keeps the selection), then opens its menu; drag a row out of the tree onto a pane (below).
- **To drop files on a pane**, drag a row (or a selection it is in) out of the tree. Only the pane
  under the pointer when you let go gets it, whichever pane is focused; it is outlined while you
  drag, and the dragged name says what will happen:
  - **Paste path**: a terminal gets the paths, each quoted for the shell, separated by spaces.
  - **Insert into prompt**: a pi, Claude Code or Codex tab gets the paths typed into its prompt,
    separated by spaces (quoted only when a name has a space or a quote; for Codex also one
    starting with / ! $ or @). Nothing is sent: you press Enter. Codex refuses it while it is
    working or asking something; a toast says why.
  - **Open here**: an editor, Markdown, browser, Changes or app tab (or an empty pane) opens the
    files as tabs in that pane; folders are not opened. A file already open in another pane moves
    here, unless it is that pane's only tab. A file Deckhand will not open (a credential, for
    example) is named in a toast.

  A tab whose program has exited takes nothing. Letting go over no pane (the title bar or
  sidebar) does nothing; **Esc** cancels. A name with a control character (a newline) is never
  typed anywhere.
- **To copy files in from Finder**, drop them on the Files tab's list: onto a folder to copy into
  it, onto a file to copy next to it, below the last row to copy to the top of the project. The
  target folder is highlighted while you hover. A name that is taken gets " copy" ("a copy.txt",
  then "a copy 2.txt"); nothing is ever overwritten. Folders are copied whole, except `.git`
  folders and sign-in files (credentials), which are left out; links are copied as links. Files
  that look like secrets (keys such as `id_ed25519` or `*.pem`, `~/.ssh`, `~/.aws`, `.netrc`, …)
  are never copied in this way: dropped alone they are refused, inside a folder they are left out,
  and the toast names them. Move them yourself if you mean to. A toast
  says what was copied where and what was left out ("Copied a.txt, pics to src/"). Only you, in
  Deckhand's own window, can copy files from outside your projects this way; a browser, scripts
  and agents cannot. Dropped on the left column outside the list (or on the Sessions tab), a
  folder becomes a project as before.
- **To move files**, drag a row (or a selection it is in) within the tree: onto a folder to move
  it there, onto a file to move it next to that file, below the last row to move it to the top of
  the project. The target folder is highlighted while you drag. Hold the pointer over a closed
  folder to open it, or near the top or bottom of the list to scroll. **Esc** cancels the drag;
  other keys and ⌘V do nothing until you let go.
  Nothing asks first; a toast says where the items went ("Moved a.txt to src/"). Nothing moves
  if the target is the item itself, a folder inside it, or the folder it is already in. Nothing
  moves either if the target has an item with the same name; a toast says so. If a move is
  refused part-way (a terminal working in that folder, for example), the toast names the item;
  what already moved stays moved.
  **Hold ⌥ when you let go** to copy instead (the dragged label
  reads "+ Copy …"): a name the folder already has gets " copy" ("a copy.txt"), and dropping on
  the items' own folder duplicates them.
- **To copy, cut and paste**: ⌘C copies the selection, ⌘X cuts it (its rows dim until you paste or
  press Esc), ⌘V pastes into the selected folder (or the selected file's folder, else the top of
  the project). A copy whose name is taken there becomes "name copy" ("a copy.txt", then
  "a copy 2.txt"); a cut never renames: if the name is taken, nothing moves and a toast says so.
  A cut stays in its project: showing another project or checkout drops it. A copy can be pasted
  into another project. Items hidden since (ignored files hidden) are not pasted.
  ⌘D duplicates the selection next to itself. ⌘C also puts the paths on the clipboard as text,
  quoted for a shell, so ⌘V in a terminal pastes them; text on the clipboard never pastes into the
  tree. One copy runs at a time: a toast says "Copying 3 items…", then what was copied, what was
  left out (a `.git` folder and sign-in files are never copied; the toast counts them and names each `.git`, a sign-in only as "a credential"),
  or where it stopped; the copies are then selected. Pasting while a copy runs says "A copy is
  still running".
- **Undo** (⌘Z while the tree has the keyboard, or the **Undo** button on the toast): undoes the
  tree's last operation done in this window: a new file or folder goes to the Trash (only while it
  is unchanged: a file with the same size and modification time, an empty folder), a rename or
  move goes back (not if something now has the old name), a copy goes to the Trash (only while
  unchanged; a copied folder: nothing in it changed, and the confirmation bar asks first), a Move
  to Trash comes back from the Trash (all of a batch; if part of it cannot, the toast says how many
  came back and ⌘Z tries the rest again). The last 20 operations
  are kept until the tree shows another project or checkout; there is no redo. Anything changed
  since is not undone ("Not undone: a.txt changed since"). In an editor tab ⌘Z is the editor's.
- **To copy files to another app** (macOS), drag rows out of the window: Finder copies them (never
  moves them), a terminal gets their paths, other apps get the files. Credential files, and folders
  holding one (or too large to check), stay behind.
- **Keyboard** (while the tree has focus): ↑/↓ move (⇧ extends the selection), ←/→ close or open
  (or go to the parent or child), Enter opens, Space previews, F2 renames, ⌘A selects every row
  shown, ⌘⌫ moves the selection to the Trash, ⌘C ⌘X ⌘V ⌘D copy, cut, paste and duplicate, ⌘Z
  undoes, Esc clears a selection of several (then a cut), else gives the keyboard back. Typing letters jumps to the next
  row whose name starts with them (a pause of a second starts over); they never reach a terminal.
- **Opening goes by the file's project**: in the session on screen when it is that project's,
  else in the project's **Files** session, which comes on screen (listed as "Files" under Open):
  file tabs only, no agent, one per project, back after a relaunch (one pane); it closes with its
  last tab, and terminals, browser and agent tabs need a real session (New session). Any reason a
  file does not open (sign-ins, too large, binary, gone) shows as a toast.
- **Header buttons**: New file, New folder, Collapse all, Hide/Show ignored files, Refresh, Reveal
  in Finder. In a column too narrow for them all and the folder's name, the header keeps the name,
  **New file** and a **…** with the rest.
- **New file / New folder**: the name field opens as the first row of the folder (the selected
  folder, the selected file's, else the project's), opened and scrolled to; an error shows under
  it. Enter (or a click elsewhere) creates and selects it; Esc, or no name, cancels.
- **Move to Trash** (⌘⌫ or the menu): nothing asks first, as in Finder; the toast says what went
  and has **Undo**. It asks first (the confirmation bar: how many folders and files, the first five
  names) when Deckhand cannot promise to put it back: an item on another disk than your home
  folder's (a USB disk, a network share), or more than 200 items. Agents, scripts, browsers and
  other machines always ask, as before.
- **Rename**: Enter or a click elsewhere renames, Esc cancels. Changing only the case
  (`readme.md` → `README.md`) works. Only your own click or shortcut commits; a focus change
  from an agent or script cancels.
- **Row menu** (**…** or right-click): Open, Open in preview, Open to the side (in a new pane on
  the right), New file…, New folder…, Cut, Copy, Paste (muted while nothing is cut or copied),
  Duplicate, Rename…, Move to Trash, Reveal in Finder, Copy path, Copy relative path, Open
  terminal here, and for `.md` files Open Markdown preview. On a selection of several: Move N
  items to Trash, Cut, Copy, Duplicate, Copy paths and Copy relative paths (one per line).
- **Refused**: renaming or trashing a folder a running terminal tab works in (the message names
  the tab; close it first). It knows the folder a tab started in, not one a shell `cd`'d to later.
  Only you, in the window, can rename a credential's file (a sign-in, in any case; a key) to a
  name that is not a credential's, or move or trash anything into, out of or above an agent's
  sign-in folder (pi's agent folder, Claude's and Codex's folders); agents and browsers cannot.
- **Trash on a Linux core**: the XDG Trash (`~/.local/share/Trash`, where file managers restore
  from); a file on another disk is refused, never deleted for good.
- **Filter**: type in the field above the tree to match paths loosely.
- **Folders inside folders**: a folder that is a project of its own (or a session's worktree)
  opens in the tree it sits in like any other folder, and so does a symlinked folder (in place,
  wherever it points). You, in the window, can rename, move, trash or duplicate such a folder
  there (once moved or trashed, its project shows as missing); agents, scripts and browsers
  cannot, and nobody can on a project folder that is not inside another.
- **A folder that cannot be opened** shows a red line under it saying why, with **Retry**. "macOS
  needs permission" means macOS privacy protects it (Desktop, Documents, Downloads, iCloud Drive,
  removable and network volumes): allow Deckhand in **System Settings › Privacy & Security ›
  Files and Folders** (or **Full Disk Access**), then click **Retry**. Releases keep what you
  allow across updates ([Updates](#updates) says when macOS asks again).

### Worktrees

Under the project's name, the **checkout switcher** shows the active branch first so narrow
sidebars do not clip it (`<branch> · main`, `<branch> · worktree`). Click it to open the
searchable, scrollable picker listing the repository's **Worktrees** (main first) and its
**Branches without a worktree**, each with its state:

| Badge | Meaning |
|---|---|
| ↑2 ↓1 | commits ahead of / behind its upstream (or the default branch) |
| ● 3 | 3 changed files |
| ✓ merged | merged into the default branch |
| ⚠ missing, ⚠ prunable | the worktree's folder is gone |
| locked | git-locked |

- **To show another checkout in the tree**, click it or filter by typing and press `Enter` (scroll
  or navigate with `↑`/`↓`/`PgUp`/`PgDn`/`Home`/`End`; `Esc` closes). Deckhand remembers the choice
  per project.
- **Row actions** (**…**, right-click, or `→` on the keyboard while the search box is empty; typing
  or pressing `Space` filters the list): Open terminal here, **New session
  here** (pi, Claude Code or Codex, as **New session** offers them; kept with the project's sessions),
  Show changes, Reveal in Finder, Copy path, Copy branch name.
- **Clean up…** appears for a worktree that is clean and merged. It runs `git worktree remove`
  (never forced) and `git branch -d`, after you confirm. It never touches the main checkout,
  and refuses while an ignored file in it looks like a secret.

Branches are only listed; Deckhand never checks them out.

## The Changes tab

What a session changed in its git checkout, and what to do about it.

- **To open it**, click **±** in the top bar (it shows how many files changed; it hides when the
  top bar has no room), run **Show changes** from the palette, or pick **Show changes** in a
  worktree row's menu in the Files tab (that worktree's changes). One Changes tab per session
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

Deckhand's own git reads never run your repository's hooks; only Commit does. Reading the changes
does run the repository's configured clean filters (for example git-lfs) on changed files, as
`git status` does in a terminal.

## The Settings page

**⌘,** opens Settings in the centre, in place of the session on screen. So do Deckhand ›
Settings… in the menu bar, the palette's **Settings…** and the gear's **All settings…**. **⌘,**
again, or Esc, goes back to the session you opened it from. Esc closes the innermost thing first:
an open field, then a confirmation, then an open form (such as + New subagent), then a narrow
window's detail (back to its list), then the search, and only then Settings itself. Settings and the [Deck view](#what-needs-you-everywhere)
(⇧⌘\) replace each other; they never stack. Showing any session closes it. Only you, at this
window, open it: not Atlas or another agent, not a script, not another machine.

On the left is a 4-group list of sections:

- **Workspace & App:** **General & Appearance**, **Sessions, Folders & Safety** (including confirmation rules and close prompts), **Notifications**
- **Coding Harnesses & Authoring:** **Harnesses & Accounts** (pi, Claude Code, Codex, Antigravity, Copilot, plus Harness Overlays), **Instructions** (Global `AGENTS.md`, per-harness overrides, effective preview, native adoption, and repo `AGENTS.md` proposals), **Subagents** (built-in and custom profiles with their model, thinking, harnesses, skills and MCP servers, the profile file and harness preview; **Delete…** moves a custom profile to **Archived**), **Skills** (Deckhand and native skills with `+ New skill`, Open in editor for the `SKILL.md`, Lock/Unlock, Pin, Atlas patch governance, model/project/harness scopes, verify/lint, native adoption, and **Delete…** to **Archived**)
- **Atlas, Autonomy & Automation:** **Atlas & Learning** (Atlas name, grouped model pickers, learning switches including **Auto-investigate** (off by default; at most one budgeted background investigation a day, which only proposes changes for your approval; only you, at this Mac), safety dials, 24h review token budget, and transcript retention), **Policies & Guardrails** (runtime policies and vetted command guardrails CRUD), **Automation & Jobs** (pause all, custom `pi` path, and all 10 global job limits with presets and custom numeric input), **Extensions & Mods** (mod switches, Lua mods management, and integrity check)
- **Connectivity:** **Machines & Web Access** (including machine SSH target and optional display name), and at the bottom **This project · <name>**: the files of the project of the session you opened it from.

Click a section to show it. A section's name cut short (…) in a narrow list shows whole in its
tooltip, with its note (such as "1 update") when that is cut too. The body shows the section as cards or master-detail editors, with a global search box on top that searches settings, files, subagents, skills, policies, and mods across all sections.
A master-detail section fits the window instead of growing into one long page: its list and its
detail each scroll on their own, and the detail's header (its name, badges and buttons such as
Save and Delete…) stays at the top of the detail, where a confirmation also opens, next to the
button that asked for it. Long text, such as a skill's body, comes last in the detail and is
never cut: the detail scrolls, never a box inside it. In the list, ↑ and ↓ select the next or previous item and ⌘F goes to the list's
filter. In a narrow window the section shows one pane at a time: pick an item to see its detail,
and **← Back** (or Esc) returns to the list with the item still selected. On a very wide window
these sections stop at a comfortable width, and in a short window the section list on the left
uses shorter rows so every section stays in reach.

- **Every control runs what it ran before**: the same action as its row in the palette, the gear
  or the menu bar, with the same confirmations. The page adds no settings of its own.
- **Only you, at this Mac**: a row with this badge can be changed only by you, at this Mac: not by
  Atlas or another agent, not by a script, not by another machine viewing this one. These are
  the settings that bound what other machines and agents may do here: **Allow other machines to
  connect**, **Machines over SSH** and your machines list, the pi extensions, and the default
  flags (Claude Code's **Skip permissions in new tabs**, Codex's **Full access in new Codex
  tabs**, and each agent's **Default … flags…**); your notifications too. **Next start** and **Next launch** badges say when a change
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

- **Appearance**: System (follows macOS), Light or Dark.
- **Look**: Graphite, Warm or Ghostty. The terminals follow the look, so pi blends in.
- **Text size**: Small, Medium, Default or Large, for the sidebar, tabs, menus, popovers and
  panels (body and secondary text: 12/11, 13/11, 14/12, 15/13 pt). Terminals and the editor
  keep their size. It applies at once and is remembered.
- **Terminal and editor text**: the terminals' and the editor's size (also ⌘+, ⌘− and ⌘0).
- **Reduce motion**: no fades, slides, pulsing dots, turning marks, status flashes or copy shines.
- **Dim inactive panes** (on by default): with split panes, the panes without the keyboard are
  dimmed slightly. Reduce motion keeps the dim and drops its fade.

Appearance, Look and Text size are also in [the gear](#the-gear-quick-settings).

### Notifications settings

The **Notify me about** grid (Bell, macOS and Sound for each kind: Needs you, Finished, Errors,
Jobs; point at a cell for its rule), **Badge the Dock icon** and **Atlas's notifications**
(Atlas's macOS notifications while Deckhand is in the background). See
[Notifications](#notifications).

### Harnesses & Accounts

Shared Global instructions, per-harness overrides, unified multi-file skills, and non-destructive native adoption are managed in **Settings → Instructions**, **Settings → Subagents** and **Settings → Skills**.

One card per coding agent: **pi**, **Claude Code** and **Codex**. Each starts with the
[first run](#the-first-run)'s checklist: the harness (its version and how it was installed, or
**Not installed**) and, once installed, Deckhand's integration (**Built in**) and the
recommended items. **Install…**, **Update…** and **Show…** open the setup sheet's coding agents
step, where the command shows and runs. **Refresh** looks again. pi's card shows only when pi is
installed; Claude Code's files once it has been used.

pi's card also has **Antigravity (through pi)**, and Antigravity's card has **Antigravity tabs**:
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
a switch with what it does and its default. They apply to pi tabs (not jobs). Only you can change
them (Atlas and other agents can't). A change applies when a pi tab next starts; running tabs get
the restart bar ("pi extensions changed — Restart N idle tabs"). Updating Deckhand updates them.

- **Guardrails** (`guardrails`, on by default): your ask/block rules on shell commands (config
  files: `~/.pi/agent/extensions/guardrails/config.json`, a project's
  `.pi/guardrails.json`; with no rules nothing asks), read-only sessions enforced (blocks `edit`,
  `write`, background shell tools, and mutating `bash` commands), secret-looking
  strings redacted from tool output, file reads included: the agent sees `[REDACTED]` where a key
  or token is. So that a file it read is never saved with the marker in place of the real value,
  a write or edit carrying `[REDACTED]` is refused once something was redacted in that session.
  In a read-only session (`PI_KIT_READONLY=1`, read-only subagents and jobs), shell commands are
  checked by an accident guard (not a sandbox), and every refusal names the reason in parentheses
  (and fails closed on syntax the scanner cannot parse with confidence):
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
  - **Scratch folder:** a read-only pi session gets its own folder,
    `$TMPDIR/deckhand-scratch/<session-id>` (mode 0700, made when the session starts), as
    `DECKHAND_SCRATCH` in its shell environment. There, output redirections and `mkdir`, `rm`,
    `touch`, `tee` and `cp` of plain files (no `-r`, `-R`, `-a` or `-P`; no `mv`) are allowed
    when every path is under that folder: written as `$DECKHAND_SCRATCH/...`,
    `${DECKHAND_SCRATCH}/...` or the folder's literal path, with no `..`, no glob, no `{ }`, no
    `$'...'` quoting and no symlink leading out of it, and not run through `xargs`, `parallel`,
    `find -exec` or `fd -x`. It holds only in the command's own shell, never in text another
    shell runs (`bash -c`, `eval`, `ssh`, a heredoc fed to a shell), and not for a command that
    sets, unsets or exports `DECKHAND_SCRATCH` (or mentions it other than as
    `$DECKHAND_SCRATCH`) or touches `IFS`. `rm` of the folder itself is refused. A refused write
    says where scratch files go. The reviewer, researcher and simplifier subagents are told to
    keep scratch files there. Everything else stays blocked. Folders not used for 7 days are
    removed when a later read-only session starts; a session whose folder is gone gets it back
    at its next command. Interpreters and scripts (including one written to the scratch folder
    and then run) can still write anywhere: the read-only guard is best effort, not a sandbox.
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
- **Shared Atlas memory** (`memory`, on by default): exposes `memory_search`, `memory_open`,
  `memory_sessions`, `memory_read_session`, `memory_query`, `memory_describe`,
  `memory_write`, `remember`, `memory_read`, `memory_note`, `papercut_report`,
  `skill_list`, `skill_write`, `instructions_get`, `instructions_set`, `instructions_adopt`,
  `skills_inventory`, `skill_set_scope`, `skill_adopt`, `skills_adopt_all`, `skill_trust_assets`,
  and `skills_trust_all`, each through Deckhand (without a Deckhand connection they refuse and
  touch no file) except `memory_read` (reads a note) and `memory_note` (appends a line to today's
  `daily/YYYY-MM-DD.md`), which work on the notes root directly, connected or not (with neither a
  notes root nor a connection, none of these tools is there), over
  `<notes root>/memory/` (`USER.md` 1,500-char Loaded cap, `MEMORY.md` 4,000-char Loaded cap,
  unbounded `recall/<kind>.md` Recall tier, `ARCHIVE.md`, `FORGOTTEN.md`, `daily/YYYY-MM-DD.md`,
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
  draft-by-default agent writes that graduate
  to `active` after 3+ real uses or local-user `skill_graduate`, privacy-safe per-skill usage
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
  and all configured accounts by default while project tabs default to their own canonical project
  and may opt in to cross-project search via `all_projects` or `project_id` — still within their
  own account — when **Cross-project memory search in project tabs** (`memory_cross_project`, toggled
  in **Settings → Atlas & Learning**, or via local-user `set_memory_cross_project`)
  is enabled; `.Mod`, remote hubs, paired browsers, and scripts remain strictly restricted to active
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
  write scans, `FORGOTTEN.md` and `locked`-entry guards, a 20-changes/day agent write cap,
  cross-harness frozen `memory_loaded` snapshots (with up to 5 scoped recent sessions, mapping
  linked git worktrees to their parent repository while preserving monorepo subpaths, and filtering
  optional inline `[scope: models=...; projects=...; harnesses=...]` bullets), and no-model
  guaranteed-delivery & narrowed recall (`memory_recall`, strictly `<= 600` chars with verified
  absolute `path: <abs>` `SKILL.md` pointers, stable `^mem_...` tags, deterministic ~15%
  per-session holdout control suppression for stable `^mem_...` entries when Atlas learning is
  active, and privacy-safe exposure telemetry with zero prompt text and hashed 16-hex
  `session_hash` / `holdout` flags in `<data_dir>/metrics/memory-exposures.jsonl`): on
  `trigger: "prompt"` (default, controlled by `set_prompt_recall` when `atlas_learns` is on and
  not paused), recall is narrowed strictly to project-scoped active, model-scoped active, and
  draft skills (excluding globally exported active skills already advertised in
  `<available_skills>`, stale skills, and untriggered Recall prose — Recall prose remains
  searchable on demand via `memory_search`), gated by `curated_fts` corpus IDF (`DF < 10%`), a
  BM25 floor (`<= -2.5`), and a `len >= 6` prefix guard; on `trigger: "post_tool_error"` (wired
  from Pi's `tool_result` error hook and Claude Code's `PostToolUseFailure` Bash hook, active
  whenever `atlas_learns` is on and not paused), recall runs exact-keyed `triggered_lesson`
  (`trigger:<kind>=<key>`) lookup across `memory/recall/*.md`, matches in-scope non-archived
  skills' `## Error Recovery` bullets, and falls back to high-precision `curated_fts` hits)
  for pi, Claude Code, and Codex when `atlas_learns` is on and not paused. In the Atlas **Memory**
  tab, **What Atlas knows** (default, alongside **Search**) shows a calm, virtualized browser over
  `memory/USER.md` ("Every session", 1,500-char cap), `memory/MEMORY.md` ("Every session",
  4,000-char cap), and `memory/recall/*.md` ("Only when relevant") with capacity meters and a
  fixed-height detail pane (read-only in paired Web browsers with "Manage on your Mac"). It is
  backed by an mtime-cached snapshot and two dedicated commands: `memory_list` (user-only,
  read-only, filterable by `tier` and `kind`, paginated via the `after` offset cursor `pos:<N>`
  — with legacy entry-id cursors supported and `stale_cursor: true` if an explicit id is gone —
  with `limit` default 50 / max 100 and a 64 KB response cap, returning redacted text, relative
  `memory/...` paths only, 1-based line numbers, exact `line_chars`, and capacity totals) and
  `memory_curate` (local Mac only, compare-and-swap `version`; `lock` / `unlock` flips only the
  `locked` flag while preserving `src:` provenance, `archive` moves an unlocked entry to
  `ARCHIVE.md` without touching `FORGOTTEN.md`, `forget` archives and appends to `FORGOTTEN.md`,
  and `move` transfers an entry to `user`, `memory`, or `recall` keeping the same `id` and `src:`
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
  prompts, and Lua mods are recorded in
  Deckhand's shared provenance ledger (`<data_dir>/ledger.json`, plain `0600` atomic JSON like
  `workspace.json` for provenance and out-of-band edit detection across restarts — not a defense
  against a malicious same-user process — with `0600` single-file undo backups under
  `<data_dir>/ledger-backups/`) and governed by your local-only Safety Dial
  (`strict`, `balanced`, `free`), master switches (`atlas_learns`, `mods_enabled`), and
  emergency pauses (`learning_paused`, `mods_paused`, which can be paused from a paired
  browser and resumed locally). End-of-session reviews (`review_digest`, `review_run`,
  `set_review_enabled`, `set_review_budget`) run a deterministic, model-free digest builder across
  Claude Code, pi, and Codex transcripts (extracting corrections, post-interrupt/denied turns,
  fail-then-succeed command episodes with up to 240-byte redacted commands and 120-byte error
  snippets, up to 6 redacted `contact_supervisor`/`subagent_supervisor` decisions, repeated
  prompts, and Recall-only `papercut_report` /
  `papercut_list` friction reports under `<notes root>/memory/papercuts/`, and reading the 64 KiB
  header plus the recent 4 MiB tail for transcripts larger than 16 MB instead of skipping them),
  enforce a rolling 24h token budget
  (`<data_dir>/metrics/review-budget.json`), and auto-pause learning with a notification if the
  7-day agent undo rate exceeds 30% or if the rolling 7-day Inbox dismissal rate
  (`<data_dir>/metrics/review-quality.json`, tracking `memory` and `skill` proposals only and
  excluding model-free `policy` loop-breakers) reaches 75% over at least 8 decided proposals
  (resetting cleanly when you approve a proposal or click **Resume Learning**, and surfacing the
  7-day Inbox dismissal rate in **Activity & Audit** while paused). When `review_run` or
  `review_digest` is called without `session_id` or `transcript_path` (for example via **Review now**
  or **Review last session now** in Atlas), it automatically targets the most recent eligible open or
  recently closed local session (excluding Home and Chats by default), or skips cleanly if none has a
  transcript. `review_run` (`/learn`) is explicit and on demand only: Deckhand never starts it on
  idle or session close, and phrasing such as "always" or "never" no longer decides whether a
  session is worth reviewing. It runs on the shared Atlas runner queue (behind on-demand
  investigations, ahead of auto-investigation) as a
  `pi --no-session --mode json --no-tools --no-mcp --exclude-tools mcp__* --no-extensions --no-skills --no-context-files --no-prompt-templates --no-themes`
  run (no tools—including agy's own tools on Antigravity models—no socket credentials, and at most one `-e <path>` for the chosen model's provider), so a structured
  auth error pauses that model in Harness Health on the first strike and other failures count
  toward its 3-strike breaker. Its prompt is owned by Deckhand (it no longer reads
  `<notes root>/prompts/review.md`) and carries a bounded, data-fenced Deckhand-owned
  inventory (`USER.md`/`MEMORY.md` capacity headers and redacted `^id` one-liners plus existing skill
  summaries — never untrusted repo `AGENTS.md` or untrusted Recall bullets — counted in the token
  estimate, with all `<<<…>>>` fence sequences neutralized) and redacted, fence-neutralized body
  excerpts (with `version`) for up to 2 skills actually surfaced or used in that session. The model
  may return at most 3 typed proposals, which Deckhand validates and **stages to the Inbox only,
  under every Safety Dial setting (including `free`)**: a `skill_patch` (`append_step` or
  `append_recovery`, only for a skill surfaced in the reviewed session, with Deckhand filling in the
  live `base_version` and body hash), a `rule_proposal` (through the same line budgets and weekly cap
  as `rule_propose`), a `triggered_lesson` (a one-line recovery hint with a valid trigger and a
  specific key), a `fix_brief` (needs a cause and a turn citation inside the reviewed session), or a
  `subagent_profile` change. Untargeted memory notes and new skills are no longer accepted from
  `/learn`; nothing is ever written directly. Before staging, Deckhand drops proposals that
  duplicate Loaded memory, Recall, the repo `AGENTS.md`, or a remembered dismissal, and keeps
  previously dismissed proposals suppressed. The per-run `applied.json` lists each proposal's
  `kind`, `status` (`pending` or `rejected`), `proposal_id`, and `message`.
  Atlas proposals wait in
  the pending inbox (`<data_dir>/metrics/pending-proposals.json`, inspected via `proposal_list`
  with optional `brief: true` to omit raw `skill_body` and `limit` up to 200,
  approved with optional scope and `target` overrides via `proposal_approve`, or dismissed via
  `proposal_dismiss`).
  Dismissing with `remember: true` records the pattern in `<data_dir>/metrics/rejected-proposals.json`
  (`rejection_list`, `rejection_restore`) so Deckhand enforces suppression in code before staging
  or applying future proposals. Meanwhile the background transcript indexer runs automatically on
  startup (or after first-run setup), on schema upgrades, and every 15 minutes, recording
  lightweight per-session counters (zero prompt/output text) into `memory-index.db`'s
  `session_stats` table (schema v11: including per-role `agent_role`, `input_tokens`,
  `output_tokens`, `cache_read_tokens`, `cost_usd`, `duration_ms`, and structured `outcome`) plus
  normalized per-tool-call telemetry (zero raw arguments, tool outputs,
  or error sample lines; kept for 60 days and pruned daily) into `tool_calls` for pi (including
  nested subagent runs) and Claude Code transcripts—using deterministic path-hash source IDs,
  deduplicating `claude-bridge` mirror rows at read time without hiding Claude conversations from
  search, and excluding benign no-match exits from search tools (`rg`, `grep`, `pgrep`, `git grep`,
  `git diff --quiet`) so they do not inflate error streaks (streaming >16 MB transcripts up to
  64 MB, scanning the 64 KiB header plus recent 16 MiB tail while preserving prior tool-call
  history for >64 MB transcripts, and re-normalising the last 60 days in the background whenever
  the normaliser version bumps). `session_clusters` includes subagent runs
  with `agent_role` attribution alongside parent sessions, routing telemetry surfaces per-role
  `(agent_role, model, provider)` performance and cost alongside parent project routing, and
  `atlas_problems` runs read-only cross-session detectors (`recurring_failure`, `polling_loop`,
  regression-based `slow_step`, `session_error_end`, subagent `retry_loop`, `high_compaction`,
  `subagent_failure_spike`, `rate_limit_hotspot`, and `cross_harness_failure`) over
  `tool_calls` and `session_stats` asynchronously on a
  bounded worker thread—answering `pending` and then a private `finished` event (two lines when
  called via `deckhand --ctl`, cancellable via `cancel`, disconnect, or tab close; default scope:
  active default accounts plus `pi` across projects; collapsing subagents to their root session,
  requiring at least 1 hour of inactivity for `session_error_end` and excluding user aborts, using
  local calendar days and scope-aware bridge deduplication, fencing sanitized normalized titles as
  untrusted data, and reading single-writer lifecycle state from
  `<data_dir>/metrics/problem-state.json` for default-scope callers). `atlas_problem_occurrences`
  returns newest-first paginated occurrences (`limit`, `offset`, using the same `days` window;
  `include_resolved` is not applicable) for one `prob_<tag>_<12hex>` ID in a single read transaction
  on the same worker pool—returning opaque `sess_<16hex>` handles, `turn_idx`, timestamp, harness,
  project label, operation, duration, retry position, and `agent_role` for subagent runs with zero
  transcript text; occurrences can
  point into subagent runs and `memory_read_session` reads them under the same project and account
  scope (while `memory_sessions` still lists top-level sessions only, and `parent_session_id` is
  emitted only when the parent is in the caller's scope). Review runs can also stage
  `"subagent_profile"` proposals targeting `<main folder>/instructions/agents/<slug>.md` into
  **Atlas Inbox** (always requiring local-user approval and never writing directly to protected
  prompt/instruction paths; approving applies via the CAS + ledger undo pipeline). Allowed for the local user, Home/Atlas,
  and local project tabs (own project only, even on a hub-attached machine) and refused fail-closed
  for hub callers, web, and `.Mod`. Plain pi tabs expose both commands as an ordinary
  `atlas_problems` tool in the memory extension (optional `problem_id` switches to occurrences and
  reuses the last list's `days` if omitted; output is fenced untrusted data), while on Antigravity
  it is reached through the `deckhand_tool` gateway when the eager schema budget is full.
  The memory extension also has a read-only `atlas_case_get` tool (one Case by `case_id`, as named
  in an Open Fix Session's text): it returns Deckhand's re-scanned, fenced copy of the Case as is,
  and a project tab may read only its own project's Cases or the Case its Fix Session was opened for.
  On-demand problem investigation (**Investigate a problem…** in the command palette ⌘K, calling
  `atlas_investigate`; configured via **Investigator model…** under Settings › Atlas & jobs /
  `set_investigator_model`, with no silent fallback; local user only, requiring `Atlas learns` on
  and learning not paused) sends redacted transcript excerpts including tool output from up to five
  recent root sessions to your investigator model in one tool-less call, marks citations verified
  only when fully inside a sent window, writes inert `finding.md` and `finding.json` artifacts under
  `<data_dir>/atlas-investigate/runs/` (keeping the newest 20, with no apply path), opens
  `finding.md` in a Markdown tab with a verdict and token-count toast, and records exact tokens in
  `review-budget.json` under `kind = "investigate"` excluded from review totals.
  An investigation works on one Atlas Case (`case_id`; a problem ID is matched to its Case) and
  waits its turn on the shared Atlas runner queue instead of failing when another Atlas run is
  busy: on-demand investigations go first, then `/learn`, then the opt-in auto-investigation, and
  asking again for the same Case joins the run already waiting. Pausing
  learning or turning it off (yourself, or the circuit breaker) stops the running Atlas run and
  cancels every waiting one, `/learn` included. The Case
  shows `investigating` while it waits or runs, and afterwards records the verdict, summary,
  cause and confidence. If you approve, dismiss or resolve the Case's change while it is being
  investigated, your decision wins: the finding stages nothing and leaves the Case's verdict as it is. Raw web pages fetched by a tool are cut to their status line, and memory
  entries from untrusted sources (`src:job`, `atlas_auto`, `web`, `tool_output`, `pasted`) are never
  sent. A `benign`, `cannot_tell` or `detector_noise` verdict only records on the Case
  (`detector_noise` flags it as a detector candidate and never hides anything); a `real_problem`
  with medium or high confidence and at least one citation Deckhand could verify stages exactly
  one change for your approval in the Atlas Inbox (a skill step or recovery note on an unlocked
  skill that allows Atlas patches, an AGENTS.md rule through the usual rule limits, a triggered
  lesson, or a fix brief), unless the Case is muted, you rejected the same change before, or the
  change repeats something already in your memory or the repo's `AGENTS.md`. That duplicate check
  for lessons is not yet scoped by project: a lesson Recall already holds for one project can stop
  Atlas proposing the same lesson for another project, so add it there by hand.
  Opt-in auto-investigation (the **Auto-investigate** switch in **Settings → Atlas & Learning**,
  `set_atlas_auto_investigate`, local user only, off by default; a paired browser shows it read-only;
  persisted as `atlas_auto_investigate` in workspace settings) lets Deckhand start at most one
  investigation per rolling 24 hours on its own, with the same propose-only rules: it can only stage
  a change in the Inbox for your approval. It starts only while learning is on and not paused,
  Harness Health has not paused your investigator model, and the daily review budget keeps room for
  the investigations you start yourself, and only for a papercut Case Deckhand stamped itself or a
  Harness / MCP Breakage Case that is not muted, not already waiting for your approval or applied,
  and has a new occurrence since it was last investigated (a Case with no readable evidence counts
  as investigated, and a Case whose investigation you cancelled is left alone for 24 hours).
  Turning it off cancels an
  auto-investigation that is still waiting; asking for that Case yourself turns it into an ordinary
  investigation. Its tokens count as `kind = "auto_investigate"` in `review-budget.json`, reserved
  only once the Case has evidence to send.
  For pi tabs only, Deckhand also supports two deterministic typed runtime policies stored in
  `<data_dir>/runtime-policies.json` (`error_streak_redirect` and `exact_retry_blocker`, managed
  via `policy_list`, `policy_set` — which writes the full policy definition for that `id` —
  `policy_active`, and `policy_trigger_record`), using fixed
  Deckhand-vetted nudge text, per-session auto-pause caps, privacy-safe trigger logs
  (`<data_dir>/metrics/policy-triggers.jsonl`), transient per-tab nudge notices, and per-policy
  ledger undo (`policy:<id>`). Instant SQL checks (`policy_check`) count how often a threshold
  would have fired in recent matching pi sessions (requiring at least 20 matching sessions), and
  deterministic cluster suggestions (`policy_suggest`, also run automatically after reviews
  complete and when background indexing updates `session_stats`) stage
  policy proposals into the pending inbox where they always require local approval (never
  auto-applied, even in `free` mode).
  Pattern synthesis is retired (Harness v3 PR 7): `synthesis_run` (local user only) stays for older
  clients and always refuses with "pattern synthesis was retired; use Investigate on a Case",
  reading, spawning and changing nothing; nothing starts it in the background. Recurring
  same-polarity corrections across sessions now become Atlas Cases with zero LLM tokens, and you
  diagnose a Case with **Investigate**. An old `<data_dir>/metrics/synth-state.json` is left on disk
  unread.
  Review runs write `0600` artifacts (`prompt.md`,
  `summary.md`, `stderr.log`, `meta.json`, `applied.json`) under
  `<data_dir>/jobs/atlas-review/runs/<stamp>/` with a hard timeout and clean shutdown reaping.
  Learned instruction rules (`rule_list`, `rule_propose`,
  `rule_approve`, `rule_prune`, `rule_drift_lint`), unified instructions commands
  (`instructions_get`, `instructions_set`, `instructions_adopt`, `adoption_list`,
  `adoption_restore`), 1-file subagent profile commands (`subagent_profiles_get`,
  `subagent_profile_set`, `subagent_profile_create`, `subagent_profile_clone`,
  `subagent_profile_delete`, `subagent_adopt`, `subagents_adopt_all`, exposed under **Settings → Subagents** in the native macOS app (and Subagent Profiles in the web UI) alongside starter templates, project-scoped `.deckhand/agents/*.md` profiles, shadowing detection, and 5-harness native subagent discovery & reversible adoption across pi, Claude Code, Antigravity, Copilot, and Codex), and unified skills commands (`skills_inventory`, `skill_set_scope`,
  `skill_trust_assets`, `skill_adopt`, `skills_adopt_all`, `skills_trust_all`) manage global (`<notes root>/instructions/`, with `AGENTS.md`,
  per-harness overrides `pi.md`, `CLAUDE.md`, `codex.md`, `agy.md`, `copilot.md`, and `overrides.json` modes
  `inherit`/`append`/`replace`, delivered at `SessionStart` via `memory_loaded`'s
  `instructions_context` independently of Atlas learning and separate from data-only
  Loaded memory — symlink-refused and budgeted up to 16 KiB in pi and 6,000 UTF-16 chars
  inside Claude/Codex/Antigravity/Copilot's `SessionStart` budget without touching user dotfiles)
  and registered project `CLAUDE.md`/`AGENTS.md` files under strict 5/week proposal caps,
  150/200-line net-zero budgets, 90-day uncited / automatic post-rule friction re-measurement
  (computing observed weekly rates from `<notes root>/memory/papercuts/` after 14+ days when
  post-rule papercuts are active, scoped to the rule's project for project rules), cross-harness drift
  linting, mandatory local (`User_Here`) approval via `rule_approve` for all non-local proposals
  (even under Safety Dial `free`), and warning highlights whenever a proposal loosens a safety
  constraint. Local users can also preview or atomically apply durable `src:user_approved`
  project-scoped conventions from `MEMORY.md`, `recall/lesson.md`, and `recall/fact.md` into a
  repository's `AGENTS.md` under `## Learned Conventions` via `agents_md_propose` (dry-run unified
  diff by default with zero disk writes, returning `preview_digest` as
  `sha256(prev_raw || 0 || next_raw)` while excluding personal `USER.md` preferences, untrusted
  sources, superseded/locked entries, harness- or model-scoped entries, secrets/prompt injections,
  and lines already covered in `AGENTS.md`/`CLAUDE.md` at Jaccard `>= 0.65`; `apply: true` requires
  matching `expected_digest` from the preview before touching disk or the ledger, refuses
  hard-linked `AGENTS.md` files (`st_nlink > 1`) so atomic replace never breaks links, creates a
  brand-new `AGENTS.md` baseline exclusively with `O_CREAT|O_EXCL` on the pinned directory fd so
  concurrent file creation is refused untouched, re-verifies `AGENTS.md` before `renameat`, writes
  atomically via `O_NOFOLLOW` preserving CRLF line endings when present, and records a ledger
  baseline so `ledger_undo` restores an existing `AGENTS.md` to its previous contents or restores a
  newly created `AGENTS.md` to an empty file and `undoable` is reported, without ever committing or
  pushing).
  Weekly curation (`curator_report`, deterministic; it no longer seeds a
  `<notes root>/prompts/curator.md` prompt and its `prompt_seeded` field is always `false`) summarizes 7d & 30d North Star metrics (`session_stats`
  error/retry streaks, interrupts per session, and weekly recall/skill exposures from
  `<data_dir>/metrics/memory-exposures.jsonl`, also exposed in `atlas_overview`'s `north_star`
  object), short-window 7d & 30d search health telemetry (`search_health` from
  `<data_dir>/memory-metrics.jsonl`: search count, zero-hit rate, open count / search-to-open
  ratio, and p95 latency), exposure-driven Promote-to-L0 candidates (`promote_to_l0`, surfacing
  Recall entries with `>= 3` exposures or `memory_open` opens across `>= 2` distinct days over the
  last 60 days — never auto-promoted without your approval), Loaded capacity health (`loaded_health`,
  reporting `USER.md` and `MEMORY.md` utilization excluding verifiable `refs:...` citations from
  the L0 budget and listing oldest unlocked entries for review when `>= 75%` full), 7-day undo rates, papercut clusters, drift warnings, rule pruning candidates, 14d stale
  / 30d archival of unused agent skills & mods, holdout outcome attribution & auto-quarantine
  (`quarantine`, joining 60-day exposed vs. deterministic ~15% holdout session hashes against
  `session_stats` with strict statistical guardrails — `>= 20` exposed sessions, `>= 8` holdout
  sessions, `> +15%` worse bad-session rate, and one-sided two-proportion `z >= 1.96` — for
  unlocked, unpinned Recall entries only, honoring prior `ledger_undo` so any entry whose
  quarantine you undid is protected from re-quarantine for 60 days while retained in ledger
  history), 60-day zero-exposure unlocked
  Recall memory decay (`recall_decay`, aging entries by per-entry ledger timestamp with file mtime
  as fallback, skipped until the exposure log has at least 60 days of history; quarantine and decay
  share the same at-most-one-`recall/<kind>.md`-file-per-run atomic `ARCHIVE.md` batch budget so
  every run stays one-click undoable via `ledger_undo` — deferring any other files to the next run
  — when `--apply-archival` runs locally while Atlas learning is active; report-only by default and
  on first run; never touches user, pinned, or locked items, `USER.md`, `MEMORY.md`, or
  `FORGOTTEN.md`), and read-only native Claude Code & Codex memory evidence import (`native_import`,
  gated on `atlas_learning_active()`, scanning `<claude_root>/projects/*/memory/*.md` and
  `<codex_root>/memories/*.md` with symlink refusal at every hop, secret/PEM/prompt-injection/code
  stripping, and Jaccard deduplication against Deckhand memory into
  `<data_dir>/metrics/native-memory-evidence.json` without ever modifying `USER.md`, `MEMORY.md`,
  or `recall/*.md`, and surfaced in both `curator_report` and cached `atlas_overview`), and
  read-only model/harness routing telemetry (`routing` JSON + `## Model & Harness Routing Insights`
  in the returned `report_md`, aggregating numeric 60-day `session_stats` friction counters per
  `(project_root, harness, model)` with minimum sample floor `n >= 10`, `>= 12%` bad-session rate
  spread, and two-proportion `z >= 1.96`, emitting sanitized project basenames only — disambiguated
  as `<parent>/<basename>` on collision — and cached in `atlas_overview`'s
  `routing_recommendations_count` and `routing_top_recommendation` with zero extra SQLite queries on
  warm hits). `curator_report` returns its report and never writes a markdown file; the old opt-in
  weekly curator job note and `memory/curator-latest.md` are replaced by the weekly curator sweep
  below. Nothing is deleted. If you had turned on the job note Deckhand seeded
  (`<jobs folder>/atlas-weekly-curator.md`), Deckhand turns it off once (`enabled: false`) and shows
  one Atlas notice; a job note you wrote yourself, or one you turn back on afterwards, is left alone.
- **Session-note reminder** (`notes`, off by default): reminds the session to update its session
  note before pi compacts its context, naming your notes folder (`PI_KIT_NOTES_DIR`, see
  [Your folders](#your-folders)). Useful only if you keep session notes.

With another pi extension that has the shell's tool names, Deckhand's shell steps back: the other
one's tools and `/shells` stay, a notice in the tab says so once, and the Shells panel shows the
other shell. Another `/guardrails` keeps its name, and an extension that claims guardrails or
notes takes over from Deckhand's. Your pi tab starts either way.

**Claude Code.** Once Claude Code has a config folder (`~/.claude` or your `CLAUDE_CONFIG_DIR`):
`settings.json`, `CLAUDE.md`, `keybindings.json`, and the folders `agents`, `skills`, `commands`,
`output-styles`, `rules`. With that folder there, also **Skip permissions in new tabs** (for
`--dangerously-skip-permissions`) with a warning line (see [Claude Code tabs](#claude-code-tabs)),
and your [Claude accounts](#claude-accounts) with **Add Claude account…**; each account has its
own files. Two switches for the USAGE section: **Show Claude usage (wraps your status line)** and
**Check Claude usage in the background (starts claude briefly)** ([Usage](#usage)). The hooks
bar's **Show settings** opens this card, scrolled into view and outlined a moment.

**Plugins** and **MCP servers (user)** list what Claude Code has, by name only (with several
accounts, each row names its account). Plugins come from `enabledPlugins` in `settings.json`,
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

**Settings › Skills** lists the skills Deckhand manages (yours and the ones Atlas learned) and
the native skills each agent loads by itself, beside the selected skill's detail. Above the list,
**+ New skill** opens a form in the detail (name, description, harnesses and projects; **Create
skill** or **Cancel**): the skill is made with a starter body and its `SKILL.md` opens in an editor
tab behind Settings, to write the rest. **Adopt all native (N)…** asks in the detail before it
copies the native skills Deckhand doesn't have yet (optionally archiving the originals), and
**Sync updated files (N)** shows when skills' extra files changed since they were last synced.

- **The list:** a filter box and the chips **All**, **Deckhand**, **Native**, **Atlas learned**,
  **Shadowed**, **Stale** and **Archived**. Each row shows the skill's status when it isn't
  active, compact badges (**Atlas learned**, **Locked**, **Pinned**, **Shadowed**, **Needs
  sync**, **Scope unreadable**, **Error**) and a line with its uses, when it was last used, its
  harnesses and the projects it's limited to.
- **The header** of the detail stays at the top with the skill's name, its badges (status;
  **Deckhand** or **Atlas learned**; **Locked**; **Needs sync**; **Shadowed**; **Error**) and its
  buttons: **Open in editor**, **Sync updated files**, **Lock** or **Unlock**, and **Delete…**. A locked skill can't be deleted: its Delete… is off and says
  "Unlock to delete".
- **Delete…** asks in the header, next to the button: "Delete *name*? It moves to Archived; you
  can restore it." Deleting archives the skill (`skill_write` with `op: archive` and the version
  you were looking at): agents stop loading it, and it moves to **Archived**.
- **Archived** lists archived skills, then the skills removed from their folders and kept in
  Deckhand's backups, each badged **Deckhand** or **Native** with the date it was removed. Both
  have **Restore** and **Delete permanently…**, which asks first: "Permanently delete *name*?
  This can't be undone." An archived skill's Restore is `skill_write` with `op: unarchive`, and
  Delete permanently is `skill_purge` (a locked one can't be: unlock it first). A removed skill's
  Restore puts it back where it was (`adoption_restore`); if something else is there now,
  Deckhand says so and leaves both as they are. Its Delete permanently deletes the backup
  (`adoption_purge`).
- **Editing a skill is editing its `SKILL.md`.** **Open in editor** opens the file in an editor
  tab of the session under Settings (with none, Atlas's, started without taking you there), behind
  the page: Settings stays where it was, its section, the skill selected and the scroll, and a
  toast says "Opened SKILL.md in *session*" with **Show** to go to the tab (⌘, comes back to the
  same place). Its front matter holds the name, `description`, `scope_harnesses`,
  `scope_projects` and `scope_models`, `locked`, `pinned` and `allow_atlas_patches`; the rest is
  the body. Saving the file is the change: Settings shows it, and the skill's exports to your
  harnesses are synced at once. A save is not a version of its own (Atlas's Change Log keeps the
  changes Atlas makes).
- **A file with a problem** (front matter that can't be read, a description over 512 bytes, or
  text Deckhand refuses to store, such as a key or invisible characters) is not exported until it's
  fixed: the save says why in a toast ("*name*/SKILL.md: …"), its row shows **Error** and the
  detail the problem. A `SKILL.md` whose front matter can't be read has no row: a line above the
  list says so, with **Open in editor**.
- **Summary** shows the description and the facts; **Raw SKILL.md** shows the whole file.
- **About** lists who created it, its status, version, uses and last use, harnesses, projects
  (with how many more a session can't see), models, whether it's locked or pinned, whether Atlas
  may patch it, its files (count, size, trusted or not), whether it needs a sync, its evidence and
  its path. Warnings above say when its scope can't be read or a native skill shadows it.
- Below: **Pin**, **Allow Atlas patches** and **Activate** (a draft or stale skill), its
  harnesses (**All** or each one), **Projects ▾** (the project picker: one entry per repository,
  its worktrees folded in, folders that are gone left out; none picked means **All projects**),
  then **Lint SKILL.md**, **Verify** and **Run checks**, then the body (read-only). Its models
  are `scope_models` in the file.
- **A native skill** shows its harness, account, files, path, the links to it and its
  `SKILL.md`, with **Adopt…** (it asks in the detail, with **Archive the native copy** and, when
  the name is taken, **Adopt as *name*-imported**), **Open SKILL.md** and **Delete…** where it
  can be removed. Delete… asks first ("Delete *name*? It moves to Archived; you can restore
  it."; for a link, only the link goes, never the folder it points to) and moves it into
  Deckhand's backups (`skill_remove`), which **Archived** lists.
- ↑ and ↓ pick the next or previous skill, ⌘F goes to the filter, and Esc closes a confirmation,
  then the new-skill form. In a narrow window the list and the detail show
  one at a time, with **← Back**.

### Subagents

The profiles of the subagents your coding agents hand work to: Deckhand's built-in ones
(`worker`, `reviewer`, `researcher`, `simplifier`), your own (for every project, or for one
project), and the native agent files Deckhand found in pi, Claude Code, Codex, Antigravity and
Copilot. Changes here are yours, at this Mac only.

- **The list** leads each row with the profile's slug, then where it applies (**Built-in**,
  **Customized**, **Global** or the project's name), any **lint** problems or **Shadowed**, its
  mode and model, and its description. Filter by **All**,
  **Built-in**, **Global**, **Project**, **Native** or **Archived**, or type in **Filter
  subagents…**.
- **The header** of the selected profile shows its slug and title, badges (Built-in or Custom,
  the scope, the model) and its buttons: **Open in editor**, **Model: *model* ▾** and **Thinking:
  *level* ▾**, **Clone…** (a copy under a new slug), and **Delete…** for your own profiles or
  **Reset to default…** for a built-in you changed. Delete… asks first: "Delete *slug*? It moves
  to Archived; you can restore it." Reset to default… puts back Deckhand's built-in profile; Undo
  it in Atlas's Change Log.
- **Editing a profile is editing its `.md` file.** **Open in editor** opens it in an editor tab of
  the session under Settings (with none, Atlas's, started without taking you there), behind the
  page: Settings stays where it was, and a toast says "Opened *slug*.md in *session*" with **Show**
  (⌘, comes back to the same place). A built-in you haven't changed gets its file first. Its front
  matter holds `description`, `mode` (`writer` or `read-only`), `model`, `thinking`,
  `fallbackModels`, `crossProvider`, `tools`, `excludeTools`, `skills`, `mcpServers`, `harnesses`,
  `projects`, `async` and `timeoutMs`; the rest is the prompt. Saving the file is the change: each
  harness gets it at its next start (a running Claude Code offers a restart). A hand edit is not in
  Atlas's Change Log.
- **Model ▾** (pi's models, **Inherit** first, or one you type) and **Thinking ▾** change those two
  keys of the file at once (`subagent_profile_set`), as long as nobody changed the file since
  Settings read it (else: "*slug*.md changed on disk; reloaded, try again"). On a file with an
  error they change nothing and say "Fix *slug*.md first: …" with **Open in editor**: rewriting it
  would drop what can't be read (a reviewer's misspelled `mode: read_only`, and it would run as a
  writer).
- **An error in the file** (front matter that can't be read; a `mode`, `thinking` or harness
  Deckhand doesn't know) keeps it out of Claude Code, Codex, Copilot and agy until it's fixed (a
  built-in role gets Deckhand's own there meanwhile); pi reads the file itself and ignores what it
  can't read. The save says so in a toast ("*slug*.md: invalid mode "read_only" … Not exported to
  Claude, Codex, Copilot or agy until it's fixed …"), its row shows **Error**, the detail each
  problem, and **Harness preview** "# Not exported: …". Deckhand doesn't check `model` names.
- **Summary** shows the facts; a label names its front-matter key where the two differ
  (**Fallback models (fallbackModels)**, **Excluded tools (excludeTools)**). **Profile file** shows
  the whole `.md` in a box of its own, and **Harness preview** what each harness gets.
- **+ New subagent** and **Clone…** select the new profile and open its file behind the page.
- **Archived** lists the profiles you deleted, each with the date. **Restore** brings one back;
  **Delete permanently…** asks "Permanently delete *slug*? This can't be undone." If something
  stands in the way (a profile with the same slug, say), Deckhand says why and changes nothing.
- **A native agent file** shows its harness, scope, format and path, with **Open in editor** and
  **Adopt…**, which copies it into Deckhand's profiles and can archive the native file (restorable
  from Atlas › Activity & Audit). **+ New subagent** (from a template, for all projects or only
  the one you're in) and **Adopt all…** open in the detail. Every **Open in editor** and **Open
  file** in Settings, in Atlas while Settings shows, and the palette's **Edit … settings** entries
  while Settings shows, opens behind the page the same way. The toast comes once the file has
  opened. A missing file's **Create** makes it first; if it then can't be opened (no session, and
  Atlas can't start), the toast says it was created and why it didn't open, and the row offers
  **Open**.

Esc cancels a confirmation, then closes Clone, New or Adopt all.

### Machines

**Machines over SSH** (on by default) shows other machines' sessions over `ssh`. Turn it off and
Deckhand keeps no link to any machine, and the section says *Machines over SSH is off* with
**Turn on**: your machines are kept. Until you add a machine nothing happens: no `ssh`, no process. **Your machines** lists each one you added
with what is wrong and what to do in plain words, or its status (*Online* and its Deckhand
version); point at it for its ssh address and ssh's own words. Its button is the sidebar's:
**Connect** tries now, **Log in…**, **Take back** takes it from whoever showed it last, and so on.
**Rename…** opens the page's name field. The **×** removes it after you confirm: nothing on it is
deleted, and its sessions keep running there. **Add a machine…**: type `user@host` or a name from
`~/.ssh/config` in the page's field, then Enter (a pasted `ssh me@nuc.local` or
`ssh://me@nuc.local` works too). Deckhand runs your own `ssh` with your `~/.ssh/config` (never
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
Codex default flags; only you, at this Mac, change those (and your notifications). Allow only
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
on that machine and paste it (a fresh machine: **Add folder on nuc…**, then **+ New session**
under that project and ⌘T, as above).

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

- **Keep sessions running when Deckhand quits** and **Run sessions in a background core** (both
  on by default): see [How Deckhand runs](#how-deckhand-runs).
- **Tidy project list** (on by default): hide temp and missing folders, nest subfolders and group
  sibling folders (see [A tidy project list](#a-tidy-project-list)).
- **Chats**: **Chats folder…** (see
  [Chats settings](#chats-settings)), and the chats folder's instructions,
  **Chat instructions (AGENTS.md)** (with **Create** when missing).
- **Fix-ups**: **Rescan sessions**, **Refresh shell environment** (see
  [Where Deckhand's environment comes from](#troubleshooting): new tabs only), **Reload all pi
  tabs** and **Restart all Claude tabs** (see [Hot reload](#hot-reload)).

### Atlas & jobs

**Atlas's model…** (see [Its model](#its-model)), Atlas's prompt file `ATLAS.md` and
`HEARTBEAT.md` when there is one, **Show jobs** (the Jobs tab), and every job note in the jobs
folder (see [Jobs](#jobs)).

### Instructions

What every agent is told: the global `AGENTS.md`, each harness's override, the effective
preview and the native instruction files Deckhand found (see
[Instructions, subagents & skills](#instructions-subagents--skills-in-settings)). Below them,
**Repository AGENTS.md** shows a project's own instructions: **Choose project ▾** is the same
project picker as everywhere in Settings (one entry per repository, missing folders left out).
**Preview suggestions** gathers the conventions you approved for that repository and shows the
whole change to its `AGENTS.md` below its buttons (the page scrolls); **Add to AGENTS.md** writes it
(Deckhand never commits or pushes it), **Dismiss** drops it. **Learned rules →** opens Atlas's
**Insights & Problems** tab, where the rules Atlas learned are; **Adoption backups →** opens
**Activity & Audit**, where an adoption can be undone from its backup.

### Policies & guardrails

Runtime policies watch pi, Claude Code and Codex tabs for loops (the same failing call again and
again) and risky commands, and step in with a short reminder to the agent. The section is a list
and a detail (see the layout above). Each row shows the policy, its kind and whether it is
**On**, **Off** or in **Shadow** (watching only). The detail's header holds **Edit**,
**Enable** or **Disable**, and **Undo** (its last change) while one can be undone; the detail
says what the policy does, why, its harnesses, projects and models, shadow mode (until when),
its shadow hits over 7 days, who created it and when it was created and updated, and what the
agent is told, below; the detail scrolls. **+ New policy** and **Edit** turn the detail
into the editor, with **Save** and **Cancel** in its header (Esc cancels too): the kind, the
rule for a command guardrail, **Enabled** and **Shadow mode** switches, the threshold, how often
it may step in per session, the harnesses (none picked: all three), **Projects ▾** (the project
picker; none picked: **All projects**), models and why. **Check past sessions for loops** looks
through recent sessions for loops a policy would have caught.

**No long foreground sleep.** A **Command guardrail** with the rule **No long foreground sleep**
(`no_foreground_sleep`) catches a foreground shell call that waits with a `sleep` of 15 seconds or
more: also in `;`, `&&` and `|` chains, `if`, `case` and `for`/`while`/`until` loops, `timeout N
sleep …` (at most N seconds), and a `wait` for a `sleep` started with `&`; not `bash_bg` or Claude
Code's background shells, and not a `sleep` whose whole command, group or loop a lone `&`
backgrounds. Nothing is on until you add the policy and save it: enabled, it sends the agent a
short reminder (pi: start long waits with `bash_bg` or `monitor`; Claude Code: Bash with
`run_in_background`, or `Monitor`); in shadow mode it only counts. It never blocks the command.
Like every command guardrail it applies in pi tabs as well as Claude Code; pi subagent children
don't get policies yet. To see how often it would fire, run
`node scripts/policy-backtest.mjs --rule no_foreground_sleep --days 14` in a Deckhand checkout: it
reads your pi, Deckhand subagent and Claude Code transcripts, writes nothing, and prints the
matches by harness, parent or subagent child and project, the seconds slept, and up to 15 sample
commands, each cut around the `sleep` that matched. Redacting secrets from the samples is best
effort (token shapes, `key=value`, `Bearer`, `--password`/`--token` values, mysql's `-p`,
`-u user:pass`, URL passwords), so read them before you paste them anywhere.

### Extensions & mods

The **Lua mods enabled** and **Mods may hide rows** switches, then **Run check** (each mod's files
against what you approved), **Reload all** and **Restart without mods**. **Restart without
mods** asks first, right under the button: it pauses every mod and stops its host; **Resume
mods** takes its place until you run them again. The installed mods are a list and a detail: a
row shows the mod's name, status, version and errors; the detail's header holds **Approve** (a
new version or new permissions) or **Enable**, **Disable**, **Revert** (back to the version you
approved), **Reload** and **View init.lua**, and the detail lists what the mod may do, what
waits for approval, its errors, uses and when it was last used. A mod that may run commands
(`exec`) says **Can run any command on this Mac** in its detail and on its card in Atlas's
**Inbox**; an exec mod's every new version waits for your **Approve**, on every Mods Safety Dial
setting (Free too). The version you approved keeps running until Deckhand restarts; after a
restart the mod waits until you approve (or reject) the pending version, and never runs it
unapproved. Your own local mods load as today.

### Harness overlays

Under **Settings › Harnesses & Accounts**, **Harness overlays** lists what mods add to a coding
agent's row: a minimum version, install and update commands (as they run, placeholders filled
in) and status rules. **Approve** accepts a pending one; **Reject…** and **Remove…** ask first,
in the row, and neither can be undone.

### Folders

The main folder (**Main folder…**) and **Subfolders**, each one default or yours: see [Your folders](#your-folders).
While no main folder is set, it offers **Set up…**.

**Missing project folders: N · Remove…** shows while some of this Mac's projects point at a
folder that no longer exists (it is hidden when there are none). It counts the ones Deckhand may
drop: not pinned, with no open tab and no work waiting. **Remove…** asks in the row, listing them:
"Remove N missing projects from Deckhand's list? Their session history stays on disk; a project
comes back if its folder does." **Remove N** takes them out of the project list (and out of
**Show hidden**); nothing on disk is deleted, and a toast says how many went. **Cancel** or Esc
keeps them. The sidebar's **Show hidden** view has a **Remove missing projects…** link under the
projects that opens this row.

### Deckhand

- **Check for updates automatically** (on by default): see [Updates](#updates).
- **Set up Deckhand…**: the [first run](#the-first-run) sheet again (coding agents, main folder,
  chats).
- **Keyboard shortcuts** (⌘/): the shortcuts sheet.
- **Copy a control token**: for `deckhand --ctl` (see [Updates](#updates), "Release builds").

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
tells you when a running pi has an old copy.

**The bar.** About a second after a change, a bar over the centre says, for example, "pi settings
changed — Reload 2 idle tabs · 1 busy when idle". Its buttons:

- **Reload**: idle pi tabs reload now (`/reload`; the session stays). A tab that is working,
  waiting for you, or running background shells or subagents reloads by itself once it is idle.
  Only when background work is involved does Deckhand ask first, and it names that work ("shell
  sh1: npm test"): a reload would stop it, so those tabs wait until it ends.
- **Details**: which files changed and what each pi tab is doing (idle, working, waits for a
  shell, reloaded, failed).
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

**Reload all pi tabs** (the gear while a pi tab runs, Settings › Sessions & chats, or ⌘K) reloads every running pi tab the same way, changed or
not.

**After a pi update.** Deckhand notes which pi version each tab started with. When pi on disk is
updated (for example `npm install -g` or `brew upgrade`), a bar says "pi updated to 1.5.0 —
Restart 2 idle tabs". **Restart** starts each idle tab's pi again on the same session; busy tabs
restart once idle, with the same warning about background work. **Later** hides it until the
next version. The same bar says "pi extensions changed" after you turn one of
[Deckhand's pi extensions](#harnesses--accounts) on or off, or "Deckhand updated" when pi and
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

**Restart all Claude tabs** (the gear while a Claude tab runs, Settings › Sessions & chats, or ⌘K) restarts every running Claude tab the same way,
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

- **To switch to or from Atlas**, click the blue **Atlas** button in the left sidebar directly under `Sessions | Files | Jobs` (clicking its amber pending badge jumps straight to **Inbox**), or press ⌘J (pressing ⌘J again returns to your previous session; you can also jump directly to any view from ⌘K: **Atlas: Chat**, **Atlas: Inbox**, **Atlas: Memory**, **Atlas: Insights & Problems**, **Atlas: Activity & Audit**; the older **Atlas: Instructions & Skills** and **Atlas: Mods** open **Settings → Subagents** and **Settings → Mods**, and **Atlas: Jobs** opens the left sidebar's **Jobs** tab). While Atlas is active, the **Atlas** button is highlighted, project rows clear their active highlight, and the **Files** sidebar shows Atlas's folder. Selecting any project or session in the sidebar switches straight back to it. (Older scripts and saved workspaces that reference "Dock the agent's drawer" remain supported.)
- **Unified top tab bar & panes**: Atlas uses the same top tab bar and pane engine as project sessions. Its five permanent pinned tabs (**Chat**, **Inbox**, **Memory**, **Insights & Problems**, **Activity & Audit**) sit compactly on the left with no close buttons (narrow windows shorten **Insights & Problems** to **Insights** and **Activity & Audit** to **Activity**, and **Inbox** shows its pending count or pause badge), separated by a subtle vertical divider from any dynamic tabs you open inside Atlas (files, Markdown previews, shells ⌘T, Claude/Codex/Antigravity/Copilot tabs, browsers, apps, or Changes). Press ⌘1–⌘9 to jump to tabs, cycle with ⇧⌘[ / ⇧⌘], and split panes with ⌘D / ⇧⌘D (you can even place Chat, an Atlas view, and an editor side by side). ⌘W closes the active dynamic tab (prompting if unsaved; ⇧⌘T reopens it), leaves pinned Atlas views intact, and never closes Atlas itself.
- **Files opened from Atlas**: clicking `USER.md`, `MEMORY.md`, `FORGOTTEN.md`, `AGENTS.md`, a skill's `SKILL.md`, a mod's `init.lua`, or a job definition opens the file as a regular editor tab right in Atlas's top tab bar—using the full built-in editor (toolbar, Find ⌘F, Replace ⌥⌘F, Go to line ⌘L / ⌃G, toggle comment ⌘/, Undo/Redo, soft wrap, right-click menu, changed-on-disk Reload / Keep mine banner, and **Preview**/**Source** ⇧⌘V for Markdown files) without leaving Atlas.
- **Dedicated Atlas Right Sidebar** (toggled with ⌥⌘B and resized with the same right divider): shows a calm status card (Atlas's running/working status, **Model** picker button, and `Learning on · N waiting` or `Learning off`, clickable to open **Inbox**) that expands only for real exceptions (undo breaker tripped, daily budget >90%, or learning/mods paused), followed by Atlas's own live **Subagents**, **Background Shells**, **Todos**, and mod panels, with **Usage** pinned at the bottom.
- The sidebar's blue **Atlas** button shows Atlas's live working/waiting status dot and counts runs that finished while Atlas was closed. While Deckhand is in the background, Atlas finishing or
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

### How Atlas learns

Atlas learning is **optional and off by default** (`Atlas learns: OFF`). Turn it on in **Atlas → Inbox** or **Settings → Atlas & Learning** when you want Deckhand to spot recurring habits and retry loops across your coding sessions. Turning it off stops end-of-session review model calls and new suggestions (local search indexing and any runtime policies you already turned on keep working).

One four-step loop governs everything:

1. **Watch (local only):** While you work in pi (including nested subagent runs), Claude Code, and Codex, Deckhand indexes transcripts locally (SQLite schema v11) for search and records per-role subagent telemetry (`agent_role`, `input_tokens`, `output_tokens`, `cache_read_tokens`, `cost_usd`, `duration_ms`, `outcome`), directly observable error streaks, subagent `retry_loop` and `high_compaction` problems (clustered separately from parent sessions so subagent patterns stay isolated), and normalized tool-call telemetry with zero extra model calls (benign no-match exits from search tools like `rg` or `grep` are not counted as errors, and `claude-bridge` mirror calls are deduplicated at read time without hiding Claude conversations from search).
2. **Suggest:** After a session ends, Deckhand sends a secret-redacted summary to the `review_model` you chose on your own account (capped by your 24-hour token budget) to propose memory notes, skills, rules, or `subagent_profile` improvements (`append_guidance`, `replace_text`, or `set_metadata`). Subagent profile proposals always stage in **Atlas → Inbox** (never auto-applied even in Free mode), reject YAML frontmatter injection, preserve existing YAML frontmatter verbatim, and pin the current file hash (or `"absent"` when creating a new override file) so stale edits cannot clobber your changes. Deckhand also checks your local history for repeated error or retry streaks and proposes pi runtime loop-breakers when the same pattern recurs.
3. **You decide:** Suggestions wait in **Atlas → Inbox** as calm, plain-English cards showing why the suggestion came up, how many sessions it appeared in, and what happens if you turn it on (with inline warnings for conflicts, duplicates, or replacements). Choose **Turn on** (`A`), **Dismiss** (`D`, clears and remembers in **Activity & Audit → Dismissed** so it is not re-suggested), or **Not now** (`X` or `Shift+D`, clears the card once without remembering it). Press `Enter` on any card for exact file/diff details, character budget, and **When agents see it** (`Every session` vs `Only when relevant`) and **Where** controls. Nothing changes how your agents behave without your say-so in the Inbox (unless you set a Safety Dial to Free), and runtime policies always require local approval at this Mac.
4. **Keep checking:** Every approved change has one-click **Undo** in **Activity & Audit**, every pi runtime policy auto-pauses for the current tab after its per-session cap (default 3×), and either a >30% 7-day undo rate or a >=75% 7-day Inbox dismissal rate over >=8 memory/skill decisions automatically pauses learning (and >30% undo rate pauses mods).

**What stays local vs. what leaves your machine:**
- **Stays local:** local transcript search indexing, per-session streak counts, past-session policy checks, your dismissed-suggestions list, active runtime policies, and live pi runtime nudges (zero model calls).
- **Sent to your own model account (only when `Atlas learns` is ON):** after a session ends, a secret-redacted summary goes to the `review_model` you configured on your own account, bounded by your 24-hour token budget.
- **Sent when you run an investigation (`Investigate a problem…` / `atlas_investigate`):** sends, to the `investigator_model` you chose, verbatim excerpts from up to five recent sessions (your messages, the agent's replies, tool calls, and their output such as file contents and command output, each cut to a size), possibly from more than one project, after secret redaction; the problem's title and counts, which come from every session in scope; the Case's title, summary and reported details; up to five of your recently rejected proposal summaries; and your trusted Atlas memory entries (`USER.md`, `MEMORY.md`, Recall, never entries from untrusted sources) and the names and descriptions of skills that apply. Raw web page content fetched by a tool is replaced by its status line.

**How Atlas isolates its `pi` model calls:** End-of-session reviews and problem investigations run `pi` with no tools—including agy's own tools on Antigravity models (Atlas's tool-less runs set `DECKHAND_NO_TOOLS=1`, which makes Deckhand's Antigravity gate refuse every agy action)—no MCP servers, skills, context files, prompt templates, themes, or extensions (`--no-tools --no-mcp --exclude-tools mcp__* --no-extensions --no-skills --no-context-files --no-prompt-templates --no-themes`, with `PI_OFFLINE=1` and a stripped environment), loading at most the single extension or package that provides the chosen model's provider (`-e <path>`, which loads that provider package's extensions—pi may also register resources bundled in that single package, though `--no-tools` still keeps tools off and skills out of the prompt). Atlas resolves the provider fresh on the run's worker thread using a packages-only rule: it uses a provider from Deckhand's bundled extensions (`antigravity` / `antigravity-*`), pi's built-ins and `models.json` (`pi --no-extensions --list-models`, called directly with no `-e`), or exactly one user pi package from `pi list` whose source calls `registerProvider`, and ignores overrides elsewhere (loose files in `<agentDir>/extensions/`, project-level `.pi/` extensions, non-matching packages, and pi's built-in extensions such as `llama.cpp` are never loaded or probed). If no pi package provides the model (install local providers with `pi install <path>`), two packages provide it, any candidate package cannot be scanned within its limit, a candidate package with `registerProvider` has an `extensions` or `autoload` filter in `settings.json`, or any candidate probe fails or times out, Atlas refuses the call and surfaces the pause reason in Atlas and Settings (investigations: as the failure toast) rather than guessing or loading all of your extensions; there is no cached latch or startup warm-up, so a lookup problem appears at the next run and clears automatically on the next run once the package is installed or fixed.

**How `Applies to` scoping works:**
- Every scoped memory note, skill, and pi runtime policy uses an AND filter across **project** (canonical git repo root, so worktrees under `repo-worktrees/<slug>` match `repo`), **harness** (`pi`, `claude`, `codex`), and **model** (provider-stripped, so `qwen` matches `openrouter/qwen-2.5-coder`).
- New suggestions use meaning-based default scope: personal preferences and globally scoped lessons apply across all projects, harnesses, and models; project lessons, facts, and skills default to the canonical git repo root (carrying across harnesses and models). You can broaden a project suggestion to **All projects** right on its Inbox card.
- Use ⌘K → **Atlas: what's applied to this tab** anytime to open **Settings → Instructions** for the focused tab's project, harness, and model: an **Applied to** chip with **Clear** tops the **Instructions**, **Subagents** and **Skills** pages, which then list only what applies to that tab (Instructions shows that project's files). The chip names what each page filters by: the project on **Instructions**, the project and harness on **Subagents**, and all three on **Skills**. **Clear**, closing Settings, or opening Settings any other way removes the filter. With no tab open (from Settings itself, say), Settings opens unfiltered and says so; if Settings cannot open, you see its error and no filter is set.

**Cross-harness policies, command guardrails & shadow mode:**
- **Cross-harness (pi, Claude Code, Codex):** local transcript search, Loaded memory at session start, shared skills, end-of-session review suggestions, weekly Curator, and cross-harness policy scoping (`scope_harnesses` accepts `pi`, `claude`, `codex`, or empty for all harnesses; `policy_active` is queryable across all three harnesses).
- **Live runtime enforcement by harness:**
  - **pi:** live runtime loop-breakers (`error_streak_redirect` after N consecutive failing tool calls; `exact_retry_blocker` after N identical tool calls in a row), and the same deterministic command guardrails as Claude Code, checked as a foreground `bash` call starts (never `bash_bg`); not yet in pi subagent children. `no_foreground_sleep` names each harness's own background tools; see [Policies & guardrails](#policies--guardrails) for it and its backtest.
  - **Claude Code (`PreToolUse` Bash hook):** deterministic command guardrails (`command_guard`) for fixed, Deckhand-vetted shell command rules (`prefer_rg_over_grep`, `prefer_fd_over_find`, `require_tests_before_push`, `no_foreground_sleep`) evaluated before Bash tool calls with zero LLM calls and fixed vetted guidance (never arbitrary regexes or LLM-authored text).
  - **Codex:** policies scoped to `codex` are schema-supported, persisted, and queryable via `policy_active` (live runtime hooks for Codex are not yet wired).
- **7-day shadow mode:** policies can start in shadow mode (`shadow_mode`, default 7 days), logging matching calls (`shadow: true`) to `policy-triggers.jsonl` without nudging or interfering, and surfacing a 7-day summary (`"would have caught N calls this week"`) in **Settings → Policies** (`policy_list`).
- **Prose→guardrail escalation:** when a user-approved Loaded memory rule (e.g., preferring `rg` over `grep`) is still violated by actual Bash/shell tool calls in 3+ recent matching sessions over 14 days, Atlas stages a 7-day shadow `command_guard` proposal in **Atlas → Inbox** (local approval required; never auto-applied).
- **Transient nudge notices:** when an enforced policy nudges a pi or Claude Code tab, a brief notice (`Deckhand nudged pi (…) · Why?` or `Deckhand nudged Claude (…) · Why?`) appears above the terminal and clears on your next prompt—no permanent pill is shown when nothing fired.

**Day-in-the-life walkthroughs:**
1. *Project build habit:* You repeatedly remind Claude Code to run `PATH=/usr/bin:$PATH ./build.sh test` in `deckhand`. After the session ends, a **Memory note** card appears in **Atlas → Inbox** scoped to `Only: deckhand`. Press `A` (**Turn on**) — future sessions in `deckhand` (including its worktrees) get the note, while other repos never see it.
2. *Model-specific retry loop (suggested from pi sessions):* A fast local model repeats the same failing command 5 times in a row across several pi sessions. Click **Check past sessions for loops** (or let it stage in **Inbox**): a **Runtime policy** card, scoped to pi, shows how the rule would have behaved on your past sessions once you have 20+ recent matching pi sessions (below 20, it says `"Not enough recent matching pi sessions to check yet"`), lets you keep it scoped to that model or broaden to all projects, and activates on `A`. Next time that model loops in pi, Deckhand sends a vetted reminder and shows the transient `Deckhand nudged pi · Why?` notice. Atlas looks for these loops, and checks a rule against past sessions, in pi sessions only.
3. *Dismissing or undoing a suggestion:* Don't want a suggestion? Press `D` (**Dismiss**) to clear it and remember the dismissal — Deckhand blocks that pattern from being suggested again, and you can always click **Restore** in **Activity & Audit → Dismissed Suggestions**. Just want to clear a card for now without remembering it? Press `X` or `Shift+D` (**Not now**). Changed your mind after turning something on? Click **Undo** in **Activity & Audit → Change Log** (or on the policy card itself).

**Unified Cases, hardened papercuts, and reversible mutes:**
- Deckhand tracks recurring friction, papercuts, regressions, and hygiene work in one unified Case store (`<data_dir>/metrics/atlas-cases.json`), ranked strictly by `(severity_tier, friction_minutes)` without distorting friction scores (`atlas_cases_list`, read-only fenced `atlas_case_get`, `atlas_case_resolve`).
- Cases synced from detected problems are retired to `resolved` automatically after 7 days unseen (or when the normaliser version bumps) and reopen as `observed` if the problem comes back; Cases you resolve yourself with `atlas_case_resolve` stay resolved.
- While `Atlas learns` is on and learning is not paused, the background index pass (at most once an hour, with no model calls) also opens two kinds of Case from your recent sessions: a **recurring correction** when you gave the agent the same correction (for example "don't use npm, use pnpm") in at least three separate sessions within 30 days, and **skill friction** when a tool failure or one of your corrections followed within four turns of an agent using one of your Deckhand skills, in at least two separate sessions. A session and its mirrored copy or compacted continuation count once. Only skills the agent actually read or invoked count, never a skill merely suggested in its context, and muted Cases are left alone.
- Papercuts reported via `papercut_report` are tamper-evidently stamped by core (recording the caller's registered numeric project ID and content SHA-256) and re-scanned on every read from disk so direct edits containing secrets, bidi characters, or prompt injection are quarantined, while forged stamps are flagged as unverified. Eligible papercut clusters promote to the v2 Inbox (`pending-proposals.json` v2 typed payloads) with a rolling 3-per-7-day cap on single-session agent promotions.
- **Weekly curator sweep** (no LLM): while Atlas learning is on and not paused, Deckhand runs one deterministic pass at most once every 7 days, in the background after a memory index pass (it never runs on the window's tick, and a failed pass retries later without recording a scan). Each pass:
  - recomputes the live skill and papercut counts (`curator_inventory` in `atlas_cases_list` and `atlas_overview`, with the time of the pass);
  - checks each applied Case 7–14 days after you turned its fix on (approving a fix brief counts as turning a fix on: it never runs anything and offers no Undo, but it means "I fixed it", so the Case is checked the same way, reopens if the problem is not gone, and its card comes back only after a new report or session; it never replaces a change you already turned on for the same Case, which keeps its own check and Undo), by re-running that Case's own counter over the days since and over the 14 days before the fix. The counter only counts runs of the operation that failed (for a recurring error: every run of the tool and command that produced it; for a polling loop: every run of that command; for a papercut: the sessions that used that tool or were given that skill), never all tool calls or sessions. The before-the-fix count is saved on the first weekly pass after you turn the fix on and is not recomputed later. The verdict is `verified` (a baseline of at least 5 hits and a drop of at least 60%), `no_effect` or `regressed` (the Case reopens, keeping its Undo and linked card), `inconclusive` (the normaliser changed, the operation ran fewer than 5 times by day 14, or the Case has no per-operation counter), or `unverifiable` (hygiene work). A Case with no such counter (repeated corrections, friction after a skill, a Deckhand papercut) is decided by new evidence instead: a new session or report dated more than a day after the fix reopens it as `regressed` (for repeated corrections, two new sessions, since only the session's last activity is known); with none by day 14 it is `inconclusive`, is not offered again until something new happens, and closes by itself once it has been quiet for 7 days. Cases verified in the last 14 days with at least 5 measured runs, with their before → after counts, are listed under `receipts` in `atlas_cases_list` and `atlas_overview`; a Case's verdict and counts are kept when new reports arrive for it;
  - files hygiene work as Cases (tier 4) and puts at most 2 hygiene cards in **Inbox** per pass, in this order: a one-time **Recall migration** card on the first sweep only (per note: promote it to Loaded or archive it; its preview counts each kind); **duplicate consolidation** (near-duplicate Recall notes are superseded into `ARCHIVE.md` and the kept note is the lowest-trust one of its group, so a `src:job` note is never upgraded; opposite instructions such as "always"/"never" are never merged; locked, pinned and `FORGOTTEN.md` entries are never touched); **AGENTS.md promotion** for an active registered repository with at least 2 approved lessons not yet in its `AGENTS.md` (approval re-checks the file and refuses if it changed); a **dead-weight** checklist of Recall notes and agent-created skills unused for 60 days (never `USER.md`/`MEMORY.md` entries or your own, pinned or locked skills); and a **keyed lesson** card for a note that names an exact error signature or op class found in your index (approved like any other keyed lesson; not offered while another card for the same trigger, for example one from an investigation, is waiting). Other hygiene Cases wait as `observed`, and Case mutes and dismissed suggestions are respected. A card never holds more than 64 notes; the rest roll over to a later week and the card says "N of M". Approving a card applies every note that is still as it was: a note you edited, a locked or pinned note, or a duplicate whose kept note changed since the card appeared is skipped and listed in the result, and approving never adds more cards. If every note on a card was skipped, the card still goes away with the list of skips, nothing is offered to undo, and the hygiene Case goes back to waiting so a later week can offer only the notes that still apply. One **Undo** restores every file the card archived from (and `ARCHIVE.md`). Notes a migration card promoted to Loaded are not part of that undo: move them back to undo. A later change to `ARCHIVE.md` or to one of those files (for example approving the next archive card, or archiving a note by hand) means the earlier card can no longer be undone in one step; Undo then refuses rather than restoring only some of the files.
- Local users can mute non-critical Cases (`atlas_case_mute`, default 30 days, max 90 days; Harness/MCP Breakage tier 1 cannot be muted) and unmute them at any time (`atlas_case_unmute`); mutes are stored in `rejected-proposals.json` and auto-lift automatically upon expiry or a `>= 2×` rate spike.
- **What the Atlas page shows about Cases** (the core's side; the redesigned page arrives separately): when Harness Health pauses your Atlas model, `atlas_overview` says which model, why and since when (`harness_health.since_ts`); **Retry** (`atlas_health_retry`) clears the pause so the next background run tries that model again (a new auth error pauses it again at once), and **Switch Model** is `set_atlas_model`; both are for you at this Mac only (not another machine or a paired browser). A pause keeps its start while the same model stays paused, and a provider error says since when too. Each Inbox card that came from a Case carries that Case's measured cost (`friction_minutes`, separate sessions), its `sess_#turn` evidence and what the weekly verification will watch (the Case's counter and its baseline). When nothing is waiting, `verifying` lists the fixes being verified and the days until the weekly pass must decide (7 days after you turned the fix on for a hygiene cleanup, 14 for any other fix, which may be decided from day 7), so the page can say "Nothing needs you · 2 fixes currently being verified (5d left)"; a fix past that day shows `awaiting_sweep` until the next weekly pass. For a Case about Deckhand itself, `atlas_case_issue_draft` drafts an issue title and body for you to copy (fields re-scanned, secrets redacted, paths in your home folder shown as `~/<path>` and your login name as `<user>`, best effort: a path with a space keeps its rest, and other paths and names stay; no session handles, ids or project names are added); Deckhand never posts it.
- **Open Fix Session** (a core-stamped Case only: a papercut Deckhand stamped from one of your project tabs; a papercut without that stamp is refused as **Unverified source**, and any other Case, such as a detector's, has no Fix Session: investigate it or fix it by hand). `atlas_fix_session_preview` shows the exact text first: a fixed template that names the Case and tells the agent to verify the report independently, reading the fenced evidence with the read-only `atlas_case_get` tool and the sessions and files it references. The Case's own words appear only as quoted data (its title, target and `sess_#turn` evidence), never its suggested fix as instructions, and every field of the Case is scanned again for secrets, hidden direction characters and prompt injection when the text is built; one that fails refuses the preview. You pick where to fix it from your registered projects on this Mac (by project, never guessed from a folder name; where a papercut was seen is often not the repository that owns the bug); the project you chose last time for the same target is offered first, except for `tool` targets (such as `rg`), which you always pick yourself. `atlas_fix_session_open` (this Mac's user only) refuses if the text changed since its preview, then opens a new pi session in that project and puts the text into its input once pi is ready, with control characters removed. It is never sent: you read it and press Enter. If pi does not take it in time, or exits, the text goes to the clipboard and a notice says why; if you close its session first, it is simply dropped (your clipboard is left alone) and you can open the Fix Session again at once; if an agent or another machine closes it, the text goes to the clipboard and a notice says so. The new session is linked to the Case (`linked_session_ids`, the 4 newest) with the project you opened it in, so each linked session may read the Case with `atlas_case_get` from that project only; a Fix Session closed or exited before its pi ever started is unlinked again.

### The Atlas tabs
Every Atlas tab loads its sections from a separate core without blocking the window, showing **Loading…** while waiting for a reply and a short error (keeping any rows already loaded) with **Refresh** (or **Search** / clicking a hit in Memory Search) to retry if a load fails or times out. After you change a row (approve, dismiss, restore, turn on or off, undo), its buttons show **Updating…** and take no further clicks until the refreshed data arrives.

#### Chat tab
Full-width Atlas pi terminal (or **Start Atlas** card when stopped).

**Above every Atlas tab** (the Atlas session only, under the title bar), two bars appear only when they have something to say:
- **Harness Health**, only while Deckhand has paused your Atlas model: `⚠ Atlas paused · Auth expired on <model>` (or **Repeated failures** or **Provider error**), then the reason and how long ago it paused. **Switch Model** opens the Atlas model picker (`set_atlas_model`); **Retry** (`atlas_health_retry`) clears the pause so the next background run tries the same model again, shows **Retrying…** while it runs, and then says what the reply says: **Pause cleared: the next background run tries <model> again**, **Nothing to retry: <model> was not paused**, or the core's error. Both are for you at this Mac. The bar (and Receipts) follows the pause as it starts or clears, on any Atlas tab, and goes away by itself once the model is no longer paused.
- **Receipts**, only when a fix has been measured as working: `✓ Receipts (last 14d): 2 fixes verified · MCP launch errors 12 → 0 (18 runs)`, up to 3 fixes and then **+N more**. A fix counts only after its counter ran at least 5 times since you approved it.

#### Inbox tab
The single place Deckhand asks for your approval: staged memory notes, skills, pi safety checks and every other suggestion kind (skill patches, rules, triggered lessons, fix briefs, hygiene cleanups, AGENTS.md promotions), pending project rule proposals, and pending Lua mods (draft skills live in **Settings → Skills**). Every suggestion uses one card shape:
- the header: its kind (**Memory note**, **Skill**, **Skill edit**, **Runtime policy**, **Customization**, **Subagent profile**, **Skill patch**, **Rule**, **Triggered lesson**, **Fix brief**, **Hygiene cleanup**, **AGENTS.md promotion**), what it changes, what it cost (`38 min across 2 sessions (2 repos)`, measured from the Case it came from, or how many sessions it came up in) and its age;
- its title, then its cause or why, then what it would change: a skill patch's diff (with **You wrote this skill.**, a locked skill, or a skill changed since the suggestion said on the card; when the patch can no longer apply, the card says why, shows no diff and **Apply patch** is off), a rule's text (`⚠ Loosens a safety rule` when it does; why, when its pending rule was already decided or is gone), a triggered lesson's text and when it is shown (`Shown when an error matches …`), a fix brief's **Suggested fix (from the investigation, not verified):**, or a hygiene cleanup's "N of M" and each item in plain words (`In recall/lesson.md:`, **Keep note**, **Archive note** (a copy of the note that stays, or from its file), **Move note … to USER.md**, **Archive unused skill**);
- **Evidence:** chips (`sess_8879d3a3#14`) for the sessions it cites. Clicking one opens an **Evidence** panel under the card with that turn and two turns either side (**Turn 14 · cited**), read from Deckhand's local search index on this Mac, redacted and never showing a file path. **Show more** reads the next turns; **Close**, `Esc` or clicking the chip again closes it. Only one panel is open at a time. If the session is not in the index, or belongs to a project or account this window cannot read, the panel says so;
- `Watching: <counter> (baseline …)`: what the weekly check measures after you approve it;
- a line saying what each button does, then the buttons: **Turn on**, **Apply patch**, **Save lesson**, **Clean up** or **Approve** (`A`), **Dismiss** (`D`, never suggest it again; restore it in **Activity & Audit → Dismissed**) and **Not now** (`X` or `Shift+D`, hide it; it may come back).

Approving says what actually happened once the core replies:
- a **Fix brief**: the card says how to fix it (a pre-filled Fix Session, opened from its Case in **Insights & Problems**, when Deckhand stamped the report itself) and "Approve once it is fixed: Deckhand verifies it over 7-14 days and may reopen it". Nothing is changed, so there is no Undo;
- a **Hygiene cleanup** whose notes were all edited, locked or gone since the card appeared: **Nothing left to clean** with what was skipped (not an error, and nothing to undo). Otherwise it says how many items it cleaned up and which it skipped, with one **Undo** in **Activity & Audit**;
- a **Rule** outside the Free Safety Dial (or one that loosens a safety rule) moves to **Project Rules** below for a final yes.

Below the queue (even when the queue is empty), **Learned this week** lists any project-scoped Recall notes auto-saved in Balanced mode from your short, typed lessons (`weekly-learned.json`), each with a one-click **Undo** button that archives that specific `^mem_id` out of Recall into `FORGOTTEN.md`. Long queues render the first 40 cards at a time with a **Show more (N remaining)** button so frame rates stay smooth. Navigate with `↑`/`↓` (or `j`/`k`), press `Enter` to toggle details (file/diff, **When agents see it** / **Where** controls, a cleanup's full list), `A` to approve, `D` to **Dismiss** (`remember: true`), and `X` or `Shift+D` for **Not now** (`remember: false`) (all also available in ⌘K). When empty, Inbox shows an honest explainer if learning is off; with learning on it says **Nothing needs you**, plus the fixes being verified when there are any (`Nothing needs you · 2 fixes being verified (5d left)`, each listed with its days left or **awaiting the weekly check**) and how many sessions were reviewed today, and nothing else, with **Review now** in the header. If the overview or the suggestion list failed to load, it shows that error instead of **Nothing needs you**. The browser client shows the same plain-English cards, matching waiting count, and expandable diff details in read-only mode ("Review and approve on your Mac").

#### Memory tab
**What Atlas knows** browses every memory entry with `USER.md` / `MEMORY.md` capacity meters (side by side, stacked when narrow) and a detail dock under the list that grows with the entry and scrolls when it is long. **+ Remember** opens an inline drawer to add a note (`memory_write` `op = "add"`) with **Target** (User, Long-term or Recall), **Kind** (Fact, Preference, Lesson, Project), an optional **Project** and **Why**; **Save** shows **Saving…**, keeps your text if the core refuses, and reports the result only when the core replies. **Edit** in the detail dock edits the selected entry's text (and an optional why) in place and saves with `op = "update"` against the version you opened (if the entry changed meanwhile, the save is refused and your edit stays so you can retry).

**Search** runs full-width local search across Claude Code, pi, Codex and Copilot transcripts, memory notes, and skills, with filters for **Kind** (All, Transcript, Memory, Skill), **Harness** (All, pi, Claude, Codex, Copilot), **Role** (All, User, Assistant, Tool), **Project** (All projects or one picked project) and **All accounts**; plus quick-open chips for `USER.md`, `MEMORY.md` and `FORGOTTEN.md` (opened as editor tabs in Atlas), index stats, inline context expansion, and non-blocking **Rebuild Index** (incremental) and **Full rebuild** (`memory_rebuild` with `full: true`), both showing **Indexing…** and disabled while a rebuild runs.

#### Insights & Problems tab
- **Cases:** the primary list (`atlas_cases_list` with `include_muted`), one card per Case in the core's order (most serious tier first, then the most friction minutes), with **Refresh**. Each card shows its tier (**Harness / MCP breakage**, **Recurring friction**, **Performance regression**, **Hygiene**), its source (**Detector**, **Papercut**, **Correction**, **Skill friction**, **Hygiene**, **Subagents**), a status chip when it is not simply open (for example **Investigating…**, **Fix waiting in Inbox**, **Verifying (6d left)** or **Verifying (awaiting sweep)**), the target, the title, "N min across M sessions (K repos)", **Cause:**, **Evidence:** chips (`sess_…#turn`), **Watching:** with the counter and its baseline, and **Last finding (high confidence), 1d ago:** once it was investigated. Its buttons:
  - **Problem details** (a detector Case only): its `atlas_problems` row for the last 30 days (matched by problem id), with hits, sessions, trend and top ops, and **Occurrences** (`atlas_problem_occurrences`, 10 at a time with **Load more**); "No detector rows for this Case in the last 30 days." when there is none, or "Not in the top 25 detector rows for the last 30 days." when 25 rows came back and its row is not among them.
  - **Investigate** (`atlas_investigate`, at your Mac; not for a Hygiene Case or one being verified) is queued, never busy: the card says "Queued for investigation (position N)" or "Investigating now", then shows the finding when it is done: the verdict, confidence, summary, **Cause:**, **Verified evidence:**, how many citations were checked, the suggested fix, where it went ("Sent to Inbox for your approval", "Recorded on the Case. Nothing to approve.") and **Open finding**. If the connection to Deckhand's background core ends while it is queued, the card says it lost track of it (its finding still lands on the Case if the run finishes) and **Investigate** is offered again.
  - **Mute 30d** (`atlas_case_mute`, at your Mac) hides the Case for 30 days. A **Harness / MCP breakage** Case is never muted, so it has no Mute button.
  - **Draft Issue** (`atlas_case_issue_draft`, for a Case about Deckhand itself) shows a title and body to paste into an issue, with **Copy** (it reads **Copied** once the clipboard has it) and **Close**. Deckhand posts nothing.
  - **Preview Fix Session** (`atlas_fix_session_preview`, for a core-stamped Case only: a papercut Deckhand stamped itself; an unstamped papercut, possibly hand-written, shows "Unverified source" instead, and detector, correction, skill-friction and hygiene Cases have no Fix Session at all) opens a preview under the card: **Fix in:** a registered project (the one remembered for this target first, "(remembered)"; picking another previews again), then "The text a new pi session's input is pre-filled with:" and the full text. **Open Fix Session** (`atlas_fix_session_open`, at your Mac) opens a new pi tab in that project, focuses it and puts the text in its input without sending it. If the core refuses (for example the Case changed since the preview, or one is still opening), the preview says why and shows the current text to read before you open again. **Cancel** or `Esc` closes the preview (not while it opens).
  - **Muted (N)** (folded) lists muted Cases with "Muted for N more days", **Reason:**, "Lifts by itself if its rate doubles" and **Unmute** (`atlas_case_unmute`). **Closed (N)** (folded) lists Resolved, Auto-retired, Verified (with its result) and Unverifiable Cases, without buttons.
  - Reloading the list (**Refresh**, or after a mute) closes an open preview or draft only when its Case changed or left the list. **Mute 30d** and **Unmute** stay pressed until the list has reloaded.
  - `Tab` / `Shift+Tab` move between these buttons and a card's evidence chips (with an open Evidence panel, its **Close** and **Show more** right after them; inside an open preview or draft, between its own), and `Enter` or `Space` presses the focused one. The focus stays on its Case when the list reloads or reorders, and drops if that Case is gone.
- **Model & Role Routing Telemetry** (with the **Curator Inventory** beside it, or under it in a narrow pane: **Skills**, **Made by agents** and **Papercuts**, "Counted 2d ago by the weekly sweep", or "Not counted yet" before the first sweep): opening or refreshing the tab never runs the curator report (each run is recorded; no report file is written). Until you run one, it shows the routing summary `atlas_overview` works out from recent sessions (cached for the day; project, harness and model recommendations only): "N routing recommendations from recent sessions: <top one>", or "No project, harness or model routing recommendations from recent sessions." (nothing while the overview is still loading or failed), and asks you to **Run Curator Report** for the full table, including subagent roles. That report (`curator_report` with `apply_archival: false`, no model calls) then fills it in: per-project best and worst harness/model with sessions, bad-rate spread and z-score, and per-subagent-role provider/model runs, success and error rate, average tokens, cost and duration. When there are too few sessions it says so (minimum sessions and window).
- **Rules Hygiene & Weekly Curator:** tracked Atlas rules with their line counts, status and **Open file**; **Run Drift Lint**, **Queue Pruning Proposals** with a minimum age (30d, 60d, 90d, 180d; it queues a removal proposal for approval for each rule uncited that long and not already proposed, and says how many: "Queued N rule removal proposals for approval", "N pruning candidates; none new to queue", or "No pruning candidates"), and **Run Curator Report**. Archiving unused skills and notes now comes as the weekly hygiene cards in **Inbox** (see the weekly curator sweep above), each with its own preview and **Undo**.

#### Instructions, subagents & skills (in Settings)
Atlas's former **Instructions & Skills** tab moved to **Settings → Instructions**, **Settings → Subagents**, **Settings → Skills** and **Settings → Policies** (a saved workspace or script that still asks for it lands there). What they manage:
- **Instructions:** manage your canonical **Global Instructions (`AGENTS.md`)** card (line/byte/token summary and **Edit AGENTS.md** in Atlas's built-in Markdown tab) and **Per-Harness Overrides** for **pi**, **Claude Code**, **Codex**, **Antigravity** (`agy`), and **Copilot** (`copilot`) with 3-way **Inherit** | **Append** | **Replace** pills and **Edit** buttons (`pi.md`, `CLAUDE.md`, `codex.md`, `agy.md`, `copilot.md`). Standalone Antigravity tabs using Deckhand-managed profiles receive Deckhand instructions, Loaded Memory, and active `agy` skills via `<data_dir>/harness-skills/agy-plugin/` (`plugin.json`, `hooks.json` with `SessionStart` and `PostToolUse` hooks, and `skills/`), while `pi` tabs using `antigravity/*` models set `DECKHAND_AGY_ACP=1` and deduplicate native plugin skills to prevent double-injection. Copilot tabs receive Deckhand instructions and Loaded Memory via `sessionStart` and active Copilot skills via `<data_dir>/harness-skills/copilot-plugin/` (and project-scoped `copilot-projects/<hash>/`) mounted with repeated `--plugin-dir`, while native `$COPILOT_HOME` and `.github/` instruction files remain read-only discovery (copy-only adoption; never writing to `~/.copilot/`). Toggle **Effective Preview** (`pi` | `Claude` | `Codex` | `Antigravity` | `Copilot`) to inspect composed effective text, estimated tokens, hook-cap warnings, and apply timing (*Next turn in pi · Next start/resume in Claude, Codex, Antigravity & Copilot*). **Discovered Native Instruction Files** list per-account native files (including `~/.gemini/AGENTS.md`, `~/.gemini/GEMINI.md`, and read-only `$COPILOT_HOME` / `.github/` Copilot instruction files, never `<data_dir>/antigravity/profiles/`) with **Open** and non-destructive **Adopt…** (dry-run preview with optional **Archive native copy**, disabled automatically for symlinked or read-only paths). **Settings → Subagents** ([Subagents](#subagents); `subagent_profiles_get`, `subagent_profile_set`, `subagent_profile_create`, `subagent_profile_clone`, `subagent_profile_archive`, `subagent_profile_purge`, `subagent_adopt`, `subagents_adopt_all`) manages for Deckhand's four built-in subagent roles (`worker`, `reviewer`, `researcher`, `simplifier`) and custom global (`<main folder>/instructions/agents/<slug>.md`) or registered-project (`<project>/.deckhand/agents/<slug>.md`) Deckhand-managed profiles (stored as canonical `.md` files with optional YAML frontmatter — `description`, `mode` (`writer` | `read-only` on any role), `model`, `thinking`, `fallbackModels`, `crossProvider`, `tools`, `excludeTools`, `skills`, `mcpServers`, `harnesses`, `projects`, `async`, `timeoutMs` — up to 64 KiB edited / 128 KiB read):
  - **Authoring & templates:** create custom global or project-scoped profiles from **7 starter templates** (`blank`, `worker`, `security-auditor`, `test-writer`, `blender-artist`, `docs-writer`, `migration-worker`), **Clone** any built-in or custom profile into a new slug, pick **Model** (provider-grouped, fuzzy-searchable floating picker with scrollable list and **Use custom: `<query>`** entry for unlisted model IDs) and **Thinking** in the profile's header, **Open in editor** to seed (if absent) and open `<slug>.md` in an editor tab behind Settings (every other key, the skills list included, is edited there), **Harness preview** of the effective text and apply timing (*Next turn in pi · Next start/restart in Claude Code, Codex, Copilot & Antigravity*), **Reset to default…** on a customized built-in (the current bytes are snapshotted into the change ledger, recoverable via **Activity & Audit → Change Log**, `ledger_undo`), or **Delete…** on a custom profile, which moves it to **Archived**, where **Restore** brings it back and **Delete permanently…** removes it for good. Each asks first, in the profile's header. Paired web browsers display the same Subagent Profiles in read-only mode.
  - **Non-mutating 5-harness export:** on launch, Deckhand exports active subagents to all five harnesses without writing to `~/.pi`, `~/.claude`, `~/.gemini`, `~/.copilot`, or `~/.codex`: `pi` loads global and trusted-project profiles live, **Claude Code** receives a staged `--plugin-dir` (plus optional global `--agents` JSON up to 128 KiB for `mcpServers`/`permissionMode` unless you pass your own `--agents`), **Copilot** receives a staged `--plugin-dir` with `.agent.md` files (30,000-char body cap and `<server>/*` MCP tool entries), **Codex** receives per-agent `-c agents.deckhand_<slug>.config_file=…` TOML overlays (with `[features] shell_tool = false` when shell is excluded, never `sandbox_mode`), and **standalone Antigravity** (managed profiles only) receives global non-project-restricted agents via an atomic `deckhand-subagents` plugin symlink (unlinked when zero agents apply; project-scoped agents are omitted because an Antigravity profile is shared across tabs).
  - **5-harness native discovery, shadowing & reversible adoption:** the **Native** filter lists the native subagent files found (each row **Native · <harness>**): it scans pi (`~/.pi/agent/agents/*.md`), Claude Code (`~/.claude/agents/*.md`, project `.claude/agents/*.md`), Antigravity (`~/.gemini/antigravity/agents/*.md`), Copilot (read-only `$COPILOT_HOME/agents/`, `.github/agents/`, `.copilot/agents/`), and Codex (`~/.codex/agents/*.toml`, `.codex/agents/*.toml`, parsed via built-in TOML parser), flags shadowing (`shadows_deckhand` / `cross_harness_collision`), and offers **Open in editor**, **Adopt…** (`subagent_adopt`, confirmed inline), and **Adopt all…** (`subagents_adopt_all`, confirmed in the detail pane, with optional reversible native archival into `<data dir>/adoption-backups/<id>/` with `kind = "subagent"`, restorable in **Activity & Audit**; read-only Copilot sources stay copy-only automatically).
  - **Lint:** a profile's detail shows its YAML frontmatter problems (syntax and keys); **Run Drift Lint** checks them too, beside the tracked Atlas rules, **Queue Pruning Proposals**, line budgets and tracking status, in Atlas (**Rules Hygiene & Weekly Curator**, above).
- **Skills:** one list ([Skills](#skills)) with filter pills (**All** | **Deckhand** | **Native** | **Atlas learned** | **Shadowed** | **Stale** | **Archived**), plus **Adopt all native (N)…** (`skills_adopt_all`, confirmed in the detail pane, **Adopt N native skills**, with an optional **Archive the native copies** toggle that also cleans up their verified symlinks; symlinked items stay copy-only automatically) and **Sync updated files (N)** (`skills_trust_all`) when multi-file skills have untrusted or changed sibling assets. A Deckhand skill's detail shows **Created by** (**You** or **Atlas**), **Status** (`active` / `draft` / `stale` / `archived`), **Uses**, multi-file asset badges with **Sync updated files** (`skill_trust_assets`, supporting both user-owned and explicitly trusted Atlas-authored multi-file skills; untrusted sibling files are never exported), **Harnesses** toggles (**All**, **pi**, **Claude**, **Codex**, **Agy**, **Copilot**), a **Projects** button (`Projects: All projects ▾`, `Projects: <project> ▾`, `Projects: <a>, <b> ▾` or `Projects: N projects ▾`; a scope that can't be read shows **Scope unreadable** and asks you to pick it again) opening a searchable, scrollable floating multi-project checklist picker (quick **All projects** and **Only `<focused>`** preset chips; one entry per repository, its worktrees folded in and folders that no longer exist left out unless already selected; fuzzy search with no 12-row cap, currently selected projects pinned first so moved/missing paths stay removable, and **Cancel** / **Apply** via `skill_set_scope`), shadowed-skill warnings (flagging when a native skill shadows a Deckhand skill), **Activate**, **Open in editor** (its `SKILL.md`, behind Settings), and **Delete…** (local Mac user only; asks in the skill's header, then moves an unlocked skill to **Archived**). Archived Deckhand skills are hidden from the other filters and shown under **Archived** (showing `Archived (N)` when non-empty) with **Restore** (`skill_write` `op = "unarchive"`) and **Delete permanently…** (`skill_purge`, which can't be undone). **Archived** also lists skills removed into Deckhand's backups (`skill_remove`, Deckhand or native), with **Restore** (`adoption_restore`, never overwriting) and **Delete permanently…** (`adoption_purge`). Native skill and instruction discovery deduplicates symlinks pointing to the same canonical realpath (preferring the canonical non-symlink path and noting `also symlinked at …` via `linked_paths`), and archiving with `cleanup_symlinks` unlinks verified alias symlinks while recording them in `manifest.json` so `adoption_restore` recreates them cleanly (never modifying `<data_dir>/antigravity/profiles/` or `~/.copilot/`). Local agents (Atlas and local `pi` tabs via MCP tools) can run customization mutations directly when the **Atlas Skills** Safety Dial is **Free**, or automatically queue a `CUSTOMIZATION` proposal in **Atlas › Inbox** for local Mac approval when **Balanced** or **Strict** (`.Mod`, remote hubs, and paired web browsers are always refused; `skill_remove` is always local Mac user only). In a project tab, `skills_inventory` returns every session-receivable non-archived Deckhand skill in scope for that session's canonical project, harness, and model (with its real `active`/`draft`/`stale` status — whereas prompt-time recall excludes globally exported active skills already advertised in `<available_skills>` and stale skills — withholding other projects from `scope_projects` into `scope_projects_other`) plus native skills from that harness's roots (marking the reply with `scope: "session"`, `project`, and `harness`, and refusing another `project_id`), and `skill_list` filters to the same session scope while keeping all statuses visible; Atlas / Home and the native window keep the full machine-wide catalogue (omitting `scope`). A model-scoped skill is listed when it matches the session's model, and reaches the session through prompt-time recall only (it is not exported to the harness's skills folder). A `pi` tab on an `antigravity/*` (or `antigravity-<name>/*`) model also sees `agy`-scoped Deckhand skills and `~/.gemini/antigravity/skills` native skills (with `via: "agy"`), whereas a bridged model's (such as `claude-bridge*`) own native skills are not listed. Native skills (the **Native** filter, each **Native · <harness>**) discovered across `~/.pi/agent/skills`, `~/.agents/skills`, `~/.claude/skills`, `~/.codex/skills`, `~/.gemini/antigravity/skills`, and read-only `$COPILOT_HOME/skills` / `.github/skills` / `.copilot/skills` offer **Open SKILL.md**, non-destructive **Adopt…** (`skill_adopt`, with target **Scope** selection — **All projects**, **Only `<focused>`**, or projects picked in the floating multi-select project picker (**Done** commits, **Cancel** / `Esc` leaves the current scope unchanged) — offering **Adopt as `<slug>-imported`** if a skill with that name already exists in Deckhand, plus optional native archival), and on writable native skills (`can_remove: true`) inline-confirmed **Delete…** (`skill_remove`, kept as a backup that **Archived** lists; for a direct symlink only the link goes, never its target; read-only Copilot, `antigravity/profiles/`, and symlinked parent directories are never removable). - **Runtime Policies & Guardrails:** cross-harness loop-breakers and vetted `command_guard` rules with **Enable** / **Disable** and **Undo** in the policy's header, 7-day shadow summaries, and **Check past sessions for loops** (see [Policies & guardrails](#policies--guardrails)). 
#### Mods (in Settings)
Atlas's former **Mods** tab moved to **Settings → Mods** (a saved Mods or Jobs view shows a card whose button goes to **Settings → Mods**, or to the left sidebar's **Jobs** tab): strictly **Lua mods**, with **Reload all**, **Restart without mods** (it asks first; **Resume mods** takes its place while mods are paused), per-mod status, capabilities, error counts, **View init.lua** (editor tab), **Approve** / **Enable** (local Mac only, hash-pinned), **Disable**, **Revert**, and **Reload**. Harness overlays live in **Settings → Harnesses & Accounts → Harness overlays** (**Reject…** and **Remove…** ask first). Mod UI surfaces: the **Mods may hide rows** switch (off by default; see [ATLAS.md](ATLAS.md#6a-self-improvement-loop-shipped) and [HARNESSES.md](HARNESSES.md#6a-harness-rule-overlays) for technical guards and caps).

#### Activity & Audit tab
Live meters and audit history; the switches, Safety Dials, Atlas learning model (**Atlas learning model…** in the palette; `set_atlas_model` / `set_review_model`, with an optional `set_investigator_model` override) and budgets themselves are in **Settings → Atlas & Learning** (**Configure in Settings →**). It shows the 24-hour Review Token Budget meter (**Edit cap →** opens Settings), the 7-day Undo Rate vs. 30% auto-pause breaker (or the Inbox dismiss rate while that pause is on), **Review last session now**, emergency pauses (**Pause Learning** / **Pause Mods** — paired web/phone clients can pause and undo, while resuming and changing dials remain local-Mac-only), **Adopted & Removed Files & Skills** (`adoption_list` / `adoption_restore`, showing archived adoptions and removed Deckhand or native skills with **Restore** for removed items, **Restore original** and inline-confirmed **Restore & remove Deckhand copy** for adoptions, and an inline **Overwrite & Restore** prompt if a file was recreated at the original path), **Dismissed Suggestions** (with **Restore**), and the unified **Change Log** with **Filter** chips by kind (All, memory, rules & prompts, skill, policy, mod; `ledger_list` `kind`; switching chips clears the list until the new one loads, and a failed load shows its error; "No recorded changes yet." means a list that loaded and is empty), one-click **Undo** (`ledger_undo`), **Undo since:** **Last 1h**, **Last 24h** or **Last 7d** (asks inline first, "Undo every tracked change since <time>? This includes your own edits to instructions, policies, skills and subagent profiles, and can't be redone.", then **Confirm Undo** runs `ledger_undo` with `since_ts`; the toast says how many changes were undone and how many were skipped, or "Nothing to undo in <window>"), and **Check Integrity** (`ledger_check`).

### Its model

Click **Model** in the Atlas right sidebar's status card (or **Atlas's model…** in Settings › Atlas & jobs or the palette). It opens pi's own model selector (Ctrl+L) in
Atlas's terminal. Your pick stays with Atlas's session.

The `agent_model` setting ("provider/id", optionally ":thinking") is the model Atlas starts a
new session with; when it changes, Atlas uses it from its next start.

### Its prompt

- **ATLAS.md** is added to pi's system prompt for Atlas only. It lives in the atlas folder
  (`<main folder>/atlas/ATLAS.md`) once the main folder is set (Deckhand copies the data dir's
  `atlas/ATLAS.md` there the first time, never over a file, and keeps the old one as a
  fallback); without a main folder, the data dir's copy is used and Atlas says so in a
  line with **Set up Deckhand…**. Edit it in Settings › Atlas & jobs, or with the palette's "Atlas: edit prompt". Save, then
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
  in it (once you type or prompt in a peer tab, only you can close it; switching it to another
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

Click **Jobs** at the top of the left column (palette: "Show jobs"). Job notes live in the jobs
folder (`<main folder>/jobs/`); without a main folder the tab says so and offers **Set up
Deckhand…**. The header has **New job** (+, the [job sheet](#the-job-sheet)), **Pause all** /
**Resume all** and **Limits**, and the count of unread runs.

**Other machines' jobs** run on their own machine, on its schedule, even while this Mac sleeps.
They are listed after this Mac's, under each machine's name (greyed while it is not online, with its
status, such as *Offline*, where the count goes), then under whose they are there, as that machine's own Jobs tab groups them: its project, its
Atlas, Chats or Other (a click folds one). So every job reads *On machine › project › job* (a
machine with an older Deckhand: one list under its name):
what each is up to and, when a run needs you, what for. They are read-only here: run, edit or
pause them from a session on that machine. A run there that needs you rings the bell here.
While Machines over SSH is on, this Mac's own jobs sit under a header of the same kind: *On* this
Mac's name, *this Mac*, and their count. Click a machine's header (this Mac's too) to fold its jobs, as a
group folds.

Jobs are grouped by **who they belong to**: each of your projects that has jobs (by name), then
**Atlas**, **Chats** and **Other**. A group's row shows its name and how many jobs it has (a dot
while one has an unread run). Click its chevron to fold it; click the row to go to the project
(its sessions in the Sessions tab), to Atlas or to Chats; on Other it folds. Hover it
for **+**: a new job for that group. Folding lasts until Deckhand quits.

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

Each row shows a status dot, the job's name, its folder when that is not its group's, the next
run or the last result (while a run goes, the step it is on: *Running · step 2/4: Prompt
triage*), and a dot while a run is unread. Click a row to open it: its warnings,
what it needs from you, the sessions its runs last opened (**Opened 3 sessions:**,
one line each with its folder and title: click one to show that session; one you have closed
says *(closed)*; a later run that opens none, quiet or with every item still open, keeps the list;
[handing work off](#handing-work-off-to-sessions), or a full run's
[Deckhand control](#what-a-job-may-do)), its last runs (skipped ones too, with why), and buttons: **Run now**,
**Stop**, **Edit**, **Open note**, **Last report** and **Mark read**. Its **…** menu (or a right
click) also has **Pause** / **Resume**, **Enable** / **Disable**, **Edit…**, **Open last
report**, **Open run folder** and **Delete…**.

### The job sheet

**New job** (and **Edit** on a job) opens a form over the window. The note stays the job's
definition: the form only writes it.

- **Name**; **Project** (searchable, scrollable floating picker across all your projects without a
  40-project cap, plus Atlas, Chats and None: it sets both `folder:` and `for_project:`);
  **Schedule**: Manual, Hourly, Every N hours, Daily or Weekdays at
  a time, or Custom (a cron line, `every 30m`, `at 2026-11-03 09:00`), with the next run (or what
  is wrong) under it as you type; **Model** (provider-grouped, fuzzy-searchable floating picker of
  your configured pi models, pi's default, **Use custom: `<query>`** for unlisted model IDs, or
  Custom model…) and **Thinking** (Default, Off, Low, Medium, High, XHigh — enabled once a model
  is chosen); **Steps** (below); **Access** (read or full); **Notify**
  (always, attention, never); **Advanced** (folded; open when one of its settings is set): **Enabled** (when editing a job; a new job is always created enabled), folder, hours, max cost, timeout, max turns, touches (comma-separated paths; put a path that holds a comma in double quotes, as in `"src/a,b", docs/`), worktree, and the scripts' and the handoff's settings:
  - **Script timeout** (`script_timeout`, default 5m, for each script step) and **Script env**
    (`script_env`: the names of the environment variables the scripts get from Deckhand's
    environment, comma-separated, as in `WIZ_CLIENT_ID, WIZ_CLIENT_SECRET`). Only names: a value
    is never in the note, and the sheet never shows one.
  - **Max sessions** (`max_sessions`, 1 to 20, default 5) and **Handoff model** (`handoff_model`:
    a dropdown like **Model**'s, pi's default, your models or **Custom model…**).

  What the job note's parser refuses shows in the footer as you type, as for any other setting:
  a `## Handoff` with neither a script nor a prompt, a handoff and a prompt with `access: read`
  (the agent could not write its items), `max_sessions` past 20, a misspelled model.
- **Steps** lists the job's [steps](#steps) in the order they run, one card each: its number and
  kind (*1. Script*), an optional **Name** (letters, digits, `_` and `-`, not only digits, once in
  the job; not `prev`, `out`, `script_output`, `key`, `folder`, `title` or `item_file`), **Up**,
  **Down** and **Remove**, and its text: a **Script**'s command (several lines are fine; no
  ```` ``` ```` lines: the sheet writes the fence), a **Prompt**'s, a **Follow-up**'s or the
  **Handoff**'s text. Under each, a hint lists what it can say: `{out}`, `{prev}`, the names of the
  steps above it and `{script_output}` in a prompt; `{key}` `{folder}` `{title}` `{item_file}`,
  `{prev}` and the names above in the Handoff (a job of at most one script, prompt and handoff
  with no names: only `{script_output}`, and the handoff's own four, as before steps). Below the
  cards, **+ Script**, **+ Prompt**, **+ Follow-up** and **+ Handoff** add a step (after the
  others, but above a Handoff that ends the list); a new job starts with one Prompt. The sheet
  refuses, in the footer and with the parser's own words, what the note could not run: a Handoff
  that is not last, two Handoffs, a Follow-up with no Prompt above it, more than 12 steps
  (**+** says so), a `{name}` of a step below (or of the step itself), an empty step (a Script:
  *a Script step needs a command*, also one whose command you cleared), a name that is not one,
  two steps of one name, or a Prompt above the Script in a job of at most one script, prompt and
  handoff with no name, which runs its script first whatever the order (*a job with one Script
  and one Prompt runs the Script first: keep the Script above the Prompt, or add or name a step to
  run them in the order shown*). To run a prompt before a script (a prompt that writes a report,
  then a script that posts it), **name** either step: a job with a named step runs its steps in
  the order shown. The parser's warnings show under the steps, such as *steps now run in the
  order written: move ## Script above ## Prompt, or name a step to run them as written*, and so
  does *Saving runs this job as steps, in the order shown: {out}, {prev} and step names in
  prompts become paths* when your changes make a job as jobs were before steps (script, prompt,
  handoff whatever the order; prompts get only `{script_output}`) one of steps: a name, or a
  step past one script, prompt and handoff.
- **Run History** (when editing a job) lists its last 30 runs (`job_runs`): when it ran, its status, duration, cost and turns, its headline and anything that needs you, with **Open summary** and **Refresh**. **Open summary** closes the sheet and opens that run's `summary.md` in the editor; with unsaved changes in the form it asks first, as **Open in Editor** does. Tab into an **Advanced** field below the fold scrolls the form to it.
- **Preview note** in the header toggles the live read-only Markdown preview on the right (hidden
  by default so the form and prompt have the full width).
- **Open in Editor** (when editing an existing job) closes the sheet and opens the job's note in an
  editor tab (asking first if you have unsaved edits in the sheet).
- **Edit as note** turns the sheet into the note's text (for Edit job: the whole note, its
  `## Recent runs` too) to edit by hand; **Back to form** reads it into the form again, and stays
  on the text while it cannot.
- **Create** writes the job's note (`enabled: true`); **Save** rewrites only the settings the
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
  were before steps, lists them in the order they run (script, prompt, handoff), may not be put
  in another order while no step is named (it would not run in it), and is saved as it is
  written until you add or name a step (then they are written in the list's order, the order
  they then run in). A note the list cannot hold opens as a note, saying why: two `## Handoff` sections, or
  both a `## Script` and a `## Check` (the form could not tell which one you mean), a
  `## Recent runs` between two steps, or more than 12 steps. A `summary:` of its own stays too;
  one that was the title follows the name. When a run or another editor changed the note while the sheet was open, Save is refused:
  the sheet keeps what you typed and says so, and **Reload** reads the note again (after asking
  "Discard unsaved changes and reload from disk?" when you changed something). Both say what is wrong
  instead when the note would not be a valid job. **Cancel** (Esc) changes nothing; after a
  change, Esc or Cancel opens an inline "Discard unsaved changes?" prompt with **Keep editing**
  (`Esc`, so a repeated Esc never throws away your edits) and **Discard** (`Enter`). ⌘↩ is Create or
  Save; Tab moves between the fields. While the sheet is open it keeps the keyboard: the app's
  shortcuts, the menu bar's actions and dropped files wait until it closes, and Quit with
  changes in it opens the discard prompt first.
- **Open note** still opens the note in an editor tab, to edit by hand.
- **In a browser** the sheet has the same **Steps**, its **Advanced** section also has **Enabled**,
  **Folder**, **Touches**, **Worktree** and the scripts' and the handoff's settings, and a job
  being edited has a **Run history** tab
  ([the job sheet in a browser](#usage-jobs-and-diffs-in-a-browser)).

### A job is a note

The [job sheet](#the-job-sheet)'s **Create** (and Atlas's `job_create`) writes a note in the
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
your user's rights. **Stop** stops the script too. A run whose pi fails sees the same output as
new again next time. The job's `timeout` counts pi's time, not the script's. If you edit the note
while its script runs so that it no longer parses, or change its `id`, `access`, `folder` or its
steps (which there are, their names or their order: editing a prompt's or a script's text is fine;
for a job of one script, prompt and handoff at most: whether it has a prompt or a handoff), that run
ends **failed** without starting pi; the next run uses the note as edited. **Pause all**, **Pause** or **Disable** while the script runs ends the run there too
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
  switched to; marked "from job …" in the sidebar, in a browser too, and still after Deckhand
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
one session never counts. **Stop**, **Pause** or
**Pause all** before the sessions open opens none; **Stop** while they wait for their prompts ends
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
- **Before each step**, Pause, Pause all, Disable or a change to the note's steps (which there are,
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

- **Pause all** in the header stops every job, and only you can resume it (**Resume all**):
  Atlas and other agents can pause jobs but cannot undo a pause. **Pause** on one job works the
  same way for that job. Use these when you want jobs stopped until you say otherwise.
- **Disable** writes `enabled: false` in the job's note. It is per job and lasts only until
  something edits the note back to `enabled: true`, and anything that may edit notes can do that
  (Atlas, another agent).
- The [limits and safety stops](#limits-and-safety-stops).

Check new and changed jobs in the Jobs tab and the note itself.

### Running

- **Run now** runs it at once (also a paused or disabled job, when you click it). When a run cannot
  start (all jobs are paused, this job is already running, no free concurrency slot is left, a
  daily/weekly/monthly spending limit is reached, or the job note has an error), **Run now** is
  disabled and its tooltip explains why. **Stop** ends a run (pi and everything it started).
- **Pause** / **Resume** one job, or **Pause all** / **Resume all** in the header (the palette:
  "Pause all jobs", "Resume all jobs", "Stop all running jobs"). Running runs finish.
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
`USER.md` and `MEMORY.md`, read from the notes folder. A read run has no memory tools at all
(only `read`, `grep`, `find` and `ls`). In a workspace run, `memory_note` appends to today's daily note
(as `job:<id>`) and `memory_read` reads notes; its other memory tools refuse ("requires a live
Deckhand connection") and write nothing.

## Notifications

The bell in the top bar collects what happened in sessions you were **not looking at**:

| Entry | When |
|---|---|
| Finished | the agent (pi, Claude Code or Codex) went idle after working |
| Waiting for you | it wants a permission, an answer or a login (a pi dialog too), or its answer ended with a question |
| Stopped with an error | its turn ended with an error |
| pi exited, Claude exited, Codex exited | pi's process exited; a Claude or Codex tab's only when it ended with an error code |
| Jobs | a job's run finished, needs you or failed ([Jobs](#jobs)), named *project · job* (Atlas, Chats; nothing for Other) |
| Another machine's | its own bell's entries, and its jobs that need you, named with the machine (a job: *machine · project · job*) ([Machines over SSH](#projects-sessions-and-chats)) |

- The bell shows the unread count. Click it to see the entries, newest first, under Today and
  Earlier. Click an entry to go to that session (it reopens a closed one) and mark it read.
- **Mark all read** and **Clear** are in its header (also in the palette).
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
  machines that are online: the same number as the [fleet pill](#what-needs-you-everywhere)'s
  first part; no badge at zero.
- **Other machines** can't notify you themselves, so this Mac rings for them: each new entry of
  their bell once, and each job run there that needs you once (also one from while you were
  away, when it connects), with this Mac's bell, macOS and sound choices for its kind. What a
  machine already had the first time it connects, or after its core restarted, does not ring
  again. At most 4 a minute ring for one machine. Removing the machine, or turning Machines over
  SSH off, takes its entries away. Only you, at this Mac, change these settings: not an agent, and
  not another machine viewing this one.

## The palette and the gear

### The palette (⌘K)

Press ⌘K (or click the search pill) and type: it searches actions, open tabs, sessions (the
selected project's and every open one) and projects, and remembers what you ran recently. ↑/↓ or
Tab move, Enter runs, ⌘1–⌘9 runs a numbered row, Esc closes. ⌘P opens it in file mode: the
current project's files. Every action in it runs exactly as its button does, confirmations
included. The full list is [below](#all-palette-actions).

### The gear: Quick settings

Click the gear in the top bar. Arrow keys move, Enter or Space runs, Esc closes. It holds only
what you change often:

**Display**

- **Appearance**: System (follows macOS), Light or Dark.
- **Look**: Graphite, Warm or Ghostty (one swatch each). The terminals follow the look, so pi
  blends in.
- **Text size**: Small, Medium, Default or Large (see
  [Settings › Appearance](#appearance)).

**Now**

- **Rescan sessions**, and, while such a tab runs, **Reload all pi tabs** and **Restart all Claude
  tabs** (see [Hot reload](#hot-reload)), and **Refresh shell environment** (see
  [Where Deckhand's environment comes from](#troubleshooting): new tabs only).

Then, under a line, **All settings…** (⌘,) opens [the Settings page](#the-settings-page). Every
other setting lives there (Reduce motion, Dim inactive panes, the notifications, Atlas's model,
chats, Machines over SSH, updates, Set up Deckhand…, Copy a control token and the rest), and in
the palette.

## Deckhand in a browser

A Deckhand core can serve Deckhand to a browser, on a desktop or a phone: the same sessions,
tabs and terminals as the window, on this machine and the machines it is linked to. It is off
by default.

**What a paired browser can do.** Everything you can do at the window except the settings marked
*Only you, at this Mac* (and web access itself). That includes typing into shells and agents on
this machine and on every machine it is linked to. Pair only browsers on devices you trust as
yourself.

### To turn it on and pair a browser

1. On the Mac: Settings › Machines › **Web access** (it asks first). On Linux, see
   [From a terminal](#from-a-terminal-linux).
2. **Pair a browser…** shows an 8-character code, such as `ABCD-EFGH`.
3. In the browser, open `http://<the machine's address>:7433/` and type the code. It works once,
   for 2 minutes; five wrong tries void it.

The browser stays paired for 60 days from its last visit. It pairs again after:

- **Revoke** in Settings › Machines › **Paired browsers** (or **Unpair this browser** in the
  browser's palette);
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
3. **Turn it on per browser.** Open Settings › Notifications › **Push notifications** in the
   paired browser and tap **Enable**. Use **Send test notification** to verify delivery; tapping a
   notification jumps straight to the session (`/#s/<id>`) or Jobs (`/#jobs`).
4. **Revocation.** Tapping **Disable** removes that browser's push subscription. Unpairing a
   browser or clicking **Revoke** in Settings › Machines › **Paired browsers** also deletes all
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
page keeps showing the last-known session, Files view and drafts subtly dimmed with a compact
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

The browser has the window's layout: the left column (Sessions, Files, Jobs, and **Usage** at its
foot), the session's tabs
and terminals, split panes, the Deck, the palette, the bell, the right column's panels (with a
**Usage** footer), the [Usage page](#usage-jobs-and-diffs-in-a-browser), Atlas's
unified session, Jobs and the job sheet, the Changes tab, the Files tab, and file tabs (Markdown rendered,
editor tabs with line numbers, syntax colours and editing; ⌘S saves, Ctrl+S off a Mac; images
as pictures, WebP too, up to 8 MB; an SVG has **Preview**/**Source**). A file changed on disk follows
when you have not edited it, and asks when you have. In the Files tab the arrows, Home and End move
the selection, Enter opens, F2 renames, Delete or ⌘⌫ moves to the Trash (the confirmation bar asks);
right-click or a row's **…** has Open, Open to the side, New file, New folder, Rename, Move to
Trash and Copy (relative) path; new names are typed in the tree where they go; the open file's row is
shown; git letters and colours are the window's; an icon shows each file's kind; gitignored files show dimmed, and the eye in the tree's header hides them (remembered per browser). ⌘-click, shift-click, shift-arrows and ⌘A (Ctrl off a Mac) select several rows (on a phone: **Select** in a row's sheet, then tap rows), Delete or the menu moves them all to the Trash with one confirmation (at most 500), **Copy paths** copies them one per line, and typing a name's first letters goes to it.
Drag rows (or the selection) onto a folder, a file (its folder) or the empty space below (the top folder) to move them there, without asking; a closed folder opens when you hover over it, and a name already there is refused, never renamed. On a phone, or from the keyboard, **Move to…** in the row's menu or the selection bar picks the folder. With a row focused, ⌘C / ⌘X / ⌘V / ⌘D (Ctrl off a Mac; also **Copy**, **Cut**, **Paste here**, **Duplicate** in the menu, sheet and selection bar) copy, cut, paste into the selected folder (else the selected file's folder, else the top) and duplicate in place; a copy's clash becomes `name copy`, a cut's clash is refused, and Option-dragging copies; this clipboard is the page's own (a Copy also puts the quoted paths on the system clipboard). ⌘Z in the tree, or a toast's **Undo**, undoes the page's last 20 tree operations (new item, rename, move, copy, a confirmed delete put back from the Trash), refused when the item changed since; it is cleared when the folder or session changes or the page reloads.
**Filter files** (the field under the tree's header; on a phone the magnifier shows it) lists the project's files that match every word you type, as a flat list (name, then its folder), best first; ↑ ↓ and Enter open one, and Esc clears the filter and goes back to the tree with the file you opened shown. Ignored files are never searched; past 100 matches it says to type more.
**Another checkout in a browser**: the tree's name (with its branch) opens the project's checkouts (a menu; on a phone a sheet). (Only for a project that is its repository's top folder.) Choosing one switches this page's tree only, never the window's, and the browser remembers it per project. There the tree is read-only (no New, Rename, Move, Trash, Copy, Cut, Paste, Duplicate or Undo; *Read-only here: open a session in this checkout to change files*): files open and read, but saving or changing them is refused until a session runs in that checkout (or the window's switcher shows it).
The Sessions column's filter and its Running, Waiting and Pinned chips are each browser's own:
they narrow that browser's list and never the Mac's (until the core restarts). On compact desktop
and tablet viewports (761–1080 pixels wide), the left sidebar narrows locally (resizing stays
browser-local between 200 and 280 px without changing the Mac's layout) and the right panels open
on demand as a browser-local overlay drawer over the session (dismissed via the right-panels
button, clicking outside, or **Esc**, never changing the Mac's right-panel state).
The Settings page shows every setting, in the window's four groups (Workspace & App, Coding
Harnesses & Authoring, Atlas, Autonomy & Automation, Connectivity) and twelve pages, in the
window's order, with the same search; the ones a browser can't change show their value and
*Change this at the Mac*. **Instructions**, **Subagents**, **Skills** and **Policies & Guardrails**
are written at the Mac (*Manage this in Deckhand on your Mac.*); a browser shows them read-only:
the global AGENTS.md, each agent's override mode and the effective preview; the subagent profiles;
the Deckhand and native skills; the runtime policies. **Extensions & Mods** also lists the installed
Lua mods, with **Disable** and **Revert** (approving and reloading a mod are at the Mac).
**Atlas & Learning** has **Open Atlas Operations →**, which opens Atlas at **Insights & Problems**
(on a phone, the Atlas drawer).

**Skills**, **Subagents**, **Policies & Guardrails** and **Extensions & Mods** show a list beside
the selected item's details. The page itself doesn't scroll: the list and the details each scroll on
their own, and the details' header (the name, its badges and its buttons) stays at the top. In a
window narrower than 1080 px the list is narrower. On a phone the list comes first; tap an item to
open it on its own screen (the item alone, without the page's own bars), and **Back** in the top bar
(or Esc) returns to the list where you left it. Long text, such
as a subagent's profile or a policy's nudge, sits in a box of fixed height that scrolls.

- **Skills**: the filters are **All**, **Deckhand**, **Native**, **Atlas learned** (skills that
  Atlas wrote), **Shadowed**, **Stale** and **Archived**. All of them except Stale and Archived leave
  archived skills out, as at the Mac. Each row shows the skill's status, whether Atlas learned it,
  Locked, Shadowed, *Needs sync*, its uses and when it was last used, and its harnesses and projects.
  The details add the version, the models, Pinned, Atlas patches, its files, the evidence and the
  path. **Archived** lists the archived skills, then the skills removed into Deckhand's backups and
  not restored, each marked *Deckhand* or *Native* with the date it was removed.
- **Subagents**: each profile is listed by its slug. The filters are **All**, **Built-in**,
  **Global**, **Project**, **Native** and **Archived**. The details show the title, scope, mode,
  model, fallback models, thinking, cross-provider, harnesses, projects, skills, MCP servers, tools,
  size and path, then the profile's text. **Archived** lists the archived profiles, with the date
  each was archived (a core older than 0.23.1 has none).
- **Policies & Guardrails** cover pi, Claude Code and Codex tabs. The details show each policy's
  kind, rule, threshold, scope, shadow mode, who created it and when, and its nudge text.
- The buttons that only the Mac's user may use, such as **Delete…**, **Restore**, **Delete
  permanently…**, **Adopt…**, **Clone…**, **Reset to default…**, **Edit**, **Disable** and
  **Enable**, show greyed in the header with *At your Mac*. A mod's **Approve** or **Enable** and
  **Reload** do too; its **Disable** and **Revert** work from the browser.

Settings › **Sessions, Folders & Safety** › **Folders** shows *Missing project folders: N* with
**Remove…** while Deckhand lists projects on this Mac whose folder is gone. N leaves out the pinned
projects and those with an open session. **Remove…** asks first, in the row: *Remove N missing
projects from Deckhand's list? Their session history stays on disk; a project comes back if its
folder does.* **Remove N** sends `projects_forget_missing` with the folders it listed, and only
those: a folder that went missing after the list was drawn stays. The toast reports how many projects
Deckhand removed, or why it couldn't remove them.
Hovering a Deck card
peeks at that session. **New session** offers what the window's picker does there (the coding agents
installed, once per account with the project's own first, the last used agent first; one starts
at once). Over a Claude, Codex or pi tab, a strip shows the window's bars as text (held messages,
hooks not running, an old version, Codex signed out, the hot-reload bars) with their buttons where
a browser may use them (**Send now**, **Drop**, **Reload**, **Restart**, **Restart anyway**,
**Later**, copying the update command); their **Dismiss** and **Details** are the window's.

Settings › **Harnesses & Accounts** lists every agent's status rows as the window does: pi's, Claude
Code's, Codex's, **Antigravity**'s (Antigravity tabs with its version, or why it is not there, and
Deckhand's integration once it is installed) and Copilot's. They are read-only in a browser:
**Install…**, **Update…**, **Install agy…** and **Update agy…** show greyed with *Change this at
the Mac* (they open the window's own checklist).

**Atlas in a browser** has the window's five tabs: **Chat**, **Inbox**, **Memory**, **Insights &
Problems** and **Activity & Audit**. A browser is read-mostly: it shows everything, and where an
action is this Mac's user's only it says *… at your Mac* instead of offering a button. Above
every Atlas tab, on a computer and a phone alike (over the Atlas session, or in a phone's Atlas
drawer), shown once:

- the **Harness Health** banner, only while Atlas's background model is paused: why (*Auth
  expired*, *Repeated failures* or *Provider error*), the model, the reason and when it paused,
  with *Switch model or retry at your Mac*;
- the **Receipts** strip, only once a fix has been verified: *Receipts (last 14d): 2 fixes
  verified*, then each fix's count before and after (*MCP launch errors 12 → 0 (18 runs)*).

If Atlas's status can't be read, one line says so there; it tries again after 3, 10 and 30
seconds, then every minute, and as soon as the page is back in view.

What a browser can do in each tab:

- **Inbox**: every waiting suggestion as one card (**Skill patch**, **Rule**, **Triggered lesson**,
  **Fix brief**, **Hygiene cleanup**, **AGENTS.md promotion**, **Subagent profile**, **Memory
  note** and the rest): its kind, what it changes, how much friction it cost (*38 min across 2
  sessions (2 repos)*) and its age; its cause; its body (a skill patch's added lines, the rule's
  text, the lesson and when it is shown, the fix brief's suggested fix, the cleanup's items); the
  evidence refs (`sess_…#turn`, as text to copy: a browser has no transcript to open them in); and
  what Deckhand watches to verify it (*Watching: …*). A fix brief says *Approve once it is fixed:
  Deckhand verifies it over 7-14 days and may reopen it.*, and its Fix Session is at the Mac; a
  brief for a report Deckhand did not stamp itself says *Unverified source*.
  A suggestion that no longer applies (a skill patch on a changed, locked or archived skill, a rule
  already decided) says why. Approving and dismissing are at the Mac (*Approve or dismiss at your
  Mac*). With nothing waiting it says so honestly: *Nothing needs you
  · 2 fixes being verified (5d left)* (the soonest; *due today* on the last day), and lists them.
- **Insights & Problems**:
  - **Cases**, costliest first: each Case's tier, source, status (*Investigating…*, *Fix waiting
    in Inbox*, *Verifying (5d left)*, *Verifying (awaiting sweep)*, *Fix had no effect*, *Came back
    after fix*), friction, cause, the last investigation's finding,
    its evidence refs and what it watches. A browser may use **Draft Issue** (a Deckhand Case: the
    title and body with **Copy**, which says *Copied* once the clipboard has it; Deckhand never
    posts it), **Preview Fix Session** (a Case Deckhand recorded itself: the full text a new pi
    session's input would be pre-filled with, and the projects it can open in; a report from a tab
    that Deckhand could not check says *Unverified source*) and, for a detector Case, **Problem
    details** (its detected problem's counts, trend and operations, from the 25 top rows of the
    last 30 days; **Hide problem details** closes them). A Case whose mute lifted by itself says
    *Unmuted by itself* and why. **Investigate**, **Mute 30d** (never offered for Harness / MCP
    breakage) and opening the Fix Session are at the Mac.
  - **Muted (N)**: each muted Case with when its mute ends and why, and that it lifts by itself if
    its rate doubles; Unmute is at the Mac. **Closed (N)**: resolved, auto-retired, verified (with
    its result) and unverifiable Cases, without actions.
  - **Model & Role Routing Telemetry** (opening the tab shows how many project, harness or model
    routing recommendations recent sessions give, and the top one; the full table, subagent roles
    included, comes with **Run Curator Report**, which a browser never runs on its own), with the
    **Curator Inventory** beside it (skills, the ones agents made, and papercuts, from the weekly
    sweep); and **Rules Hygiene & Weekly Curator**: the tracked rules, **Run Drift Lint**, **Queue
    Pruning Proposals** (with its minimum age: it queues rule removals for approval at the Mac and
    says how many, how many candidates had none new to queue, or that there are no candidates) and
    **Run Curator Report**. Occurrences are at the Mac.
- **Activity & Audit**: the 24-hour review token budget and the 7-day undo (or dismiss) rate,
  **Pause Learning** and **Pause Mods** (resuming is at the Mac), and **Configure in Settings →**;
  the **Change Log** with its kind filter (All, memory, rules & prompts, skill, policy, mod), **Check
  Integrity** and each change's **Undo**; and the adopted files and dismissed suggestions,
  read-only (restoring them is at the Mac). **Undo since** (every change in the last hour, day or
  week) is at the Mac only: Deckhand refuses it from a browser or another machine.

Settings › **Atlas & Learning** shows **Auto-investigate** on or off, read-only: *Change this at the
Mac*.

An Atlas tab from before (Instructions & Skills, Mods, Jobs) says where it lives now, with a button
to Settings › Subagents, Settings › Extensions & Mods or the left column's Jobs tab.

**Not in a browser:** browser tabs and app tabs (they show a note there; open them at the Mac),
adding or removing machines, **Continue this conversation on <machine>**, the Settings page's
*This project* section, and the window's pickers.

#### Usage, jobs and diffs in a browser

**The Usage page.** Open it with **Usage** at the foot of the left column (it shows the account
nearest its plan limit, such as *5h 82%*), the Usage button in the top bar, **Usage** in the
palette, or **Details** in the right column's Usage footer; `#usage` in the address opens it
directly. It is the window's [Usage](#usage) page:

- The header has **Usage**, a summary line (how many plan accounts and providers, today's and the
  last 7 days' cost or tokens), **Refresh** and **Close** (Esc closes too). **Refresh** reads every
  account now, as **Refresh usage** does at the Mac: it says **Refreshing…** and cannot be pressed
  again until Deckhand has answered and no account is still being read. When Deckhand refuses
  (nothing to read, or the page is not connected), the reason shows on the page under the header.
- **Plan limits**: a card per Claude Code and Codex account, with its plan, where the numbers come
  from and their age, and a bar for each limit window (5h, wk, and each model's, such as Opus):
  the percent used (amber from 80%, red from 95% or once the limit is reached), when it resets and
  how long until then (*resets 15:40 · in 3h 05m*). Times are the browser's local time. A card
  whose numbers are over an hour old is faded; a window whose reset has passed says so instead of
  an old percent; an account with nothing to show says why (*signed out*, *no plan limits (API
  key)*, *can't read: …*).
- **Providers (pi & Antigravity)**: a card per provider, with a **Today | 7d | 30d** switch (7
  days first): the period's cost, tokens and turns, all three periods at a glance, the tokens
  split (in, out, cache read, cache write), and each model used in the period.
- **Subagents breakdown** (only when subagents have run in the last 30 days): **Parent vs
  Subagents**, the subagents' share of spend (of tokens when nothing costs) as a bar, and a **By
  role** table: runs, tokens, cost and average duration per role in the period.
- With no usage data at all, the page says so and offers **Harnesses & Accounts settings…**.

Deckhand reads usage by itself only while the Mac's window shows its USAGE section; a browser
shows the last numbers with their age, and **Refresh** reads them now. On a phone the page takes
the whole screen: open it with **Usage** under the session list, or from the palette.

**The right column's Usage footer** sits under the session's panels, which scroll above it: one
line per account (its fullest limit window with a small bar, or a provider's total) and
**Details**, which opens the page. It takes at most about two fifths of the column and scrolls
past that. While the session has open action items it folds itself to a single line, so they stay
in view; click **Usage** to unfold or fold it yourself (this browser's own choice: the Mac's
USAGE section stays as it is).

**The Jobs tab** is the window's ([The Jobs tab](#the-jobs-tab)):

- Jobs are grouped by **who they belong to**: your projects by name, then Atlas, Chats and
  Other, each group's row with its count and a dot while one of its jobs has an unread run. Click
  a group to fold it (until the page reloads). Its **+** is New job for that group, with that
  project chosen (not shown for a project whose folder the page cannot tell; a job whose note
  names a project you no longer have never decides it). Other machines' jobs follow under their machine's
  name (*On studio*), grouped the same way and read-only; while Machines over SSH is on, this
  machine's own sit under its name too.
- The header shows the count of unread runs, **New job** (+), **Pause all** or **Resume all**
  (whichever applies), and **Limits**. While all jobs are paused a bar says so, with **Resume
  all**.
- **Run now** is greyed, with the reason as its tooltip and on the row, when it cannot run: all
  jobs are paused (*Resume all first*), the job's note does not parse, or the **Runs at once**
  limit is reached (*No free slot: 1 of 1 running*). A spending limit that is reached is
  Deckhand's to know: Run now then answers with that reason. A job that paused itself can still
  be run by hand.
- Click a job's name to open its row: its schedule and folder, its warnings, everything it needs
  you for, the sessions its runs last opened (click one to show it; a closed one
  says so; folders under your home read `~/…`), its
  recent runs, and **Edit**, **Run history** and **Mark read**. A session a job run opened says
  **from job *name*** in the session list, as in the window. Its **…** menu (or a
  right click) has Run now or Stop, Pause or Resume, Enable or Disable, **Edit…**, **Run
  history…**, Mark read and **Delete…**.
- **Limits** (the sliders button) lists all ten limits and safety stops with their values: Cost
  per run, Time per run, Turns per run, Spend per day, week and month, Runs at once, and the
  safety stops Looping after (same call), Stalled after (silence) and Pause after failures. Click
  a value to change it: the preset values the Mac's button steps through, as chips, and a field
  for any other value (an amount in USD, a time in minutes, or a whole number) with **Set**. 0
  turns a limit off; a safety stop cannot be turned off, and the field says so. What Deckhand
  refuses shows under the field.

**The job sheet** is the window's ([The job sheet](#the-job-sheet)), with two additions:

- **Advanced** also shows the note's settings the window's form leaves alone:
  **Enabled** (Off: it does not run on its schedule; Run now still runs it for you. For a job
  that exists; a new job is always created enabled, so there Off is greyed and the sheet says to
  turn it off after **Create**, with **Disable** in the job's menu or **Edit**), **Folder**
  (where it runs: `~/…` or an absolute path; choosing a Project sets it), **Touches** (the paths
  it changes, comma-separated; empty removes the line), **Worktree** (Not set or Off; **On**
  cannot be chosen, because Deckhand does not run jobs in a worktree of their own yet and refuses
  a note that says `worktree: true`: a note that already says so opens with On selected and says
  it cannot be saved or run until you pick Off or Not set). Each is written only when you change it; an unchanged one keeps its line in the note as
  it was.
- **Run history** (a tab beside **Job**, for a job being edited; also **Run history** on the
  open row and **Run history…** in its menu) lists the runs Deckhand kept for the job, newest
  first: its status, when it started, how long it took, its cost, turns and tokens, what it said,
  what it needs you for, and a dot on a run you have not read. **Refresh** reads them again; when
  that fails the reason shows there with **Try again**. Looking marks nothing read.

**The Changes tab's diff** has **Unified** and **Split** in the selected file's bar: Split shows
the old file's lines on the left and the new file's on the right, each with its own line numbers
(a removed line beside the line that replaced it; the line-number columns keep one width down
the whole diff). The choice is remembered per browser; a phone
keeps its own reading mode. **Open in editor** there opens the file in an editor tab of the
session, at its first change (greyed for a deleted file).

**Keyboard.** On a Mac, the browser keeps ⌘T, ⌘W, ⌘N and ⌘1–⌘9 for itself, so:

| Action | Window | Browser on a Mac |
|---|---|---|
| New chat | ⌘N | ⌥⌘N |
| New shell tab | ⌘T | ⌥⌘T |
| Close tab, Tab 1–9 | ⌘W, ⌘1–⌘9 | the palette, or the tab strip |
| Open file… | ⌘P | the Files tab |
| Bigger, smaller, actual terminal text | ⌘+, ⌘−, ⌘0 | the same (not the page's zoom) |

The other shortcuts the browser has match the window's (⌘K, ⌘B, ⌥⌘B, ⌘J, ⌘,, ⌘D, ⇧⌘D, ⇧⌘↩,
⇧⌘], ⇧⌘[, ⌥⌘↓, ⌥⌘↑, ⌥⌘A, ⌥⇧⌘F). On Windows and Linux, ⌘ is Ctrl+Shift (⌥ is Alt): Ctrl+Shift+K
opens the palette. Shortcuts that use ⇧ on a Mac have no key there; use the palette. Ctrl
without Shift goes to the terminal (Ctrl+S in a file tab saves).

### On a phone

Below 760 pixels wide the page is the phone's: the left column full width (or the Deck), then a
session one tab at a time. Opening Deckhand on a phone without an explicit link (`#s/…`, `#deck`,
`#jobs`, `#settings`) lands directly on the **Deck** once initial state arrives whenever any
session needs your attention (and stays where you navigate afterwards without hijacking you back).
On **Needs you** Deck cards, structured confirmations (**Confirm** / **Cancel**) and tab bar
actions (such as held messages' **Send now** / **Drop**) act inline without leaving the Deck, open
action items show a preview with **Answer** to open the session and its Panels sheet (action items
are answered at your Mac), and waiting terminal prompts offer **Reply** / **Open** to jump straight
into that tab without sending blind keystrokes from the Deck. Inside a session, when another
session or tab needs attention, a **Next** pill in the header (or a horizontal swipe across the
session header bar) jumps straight to the next or previous waiting target in Deck attention order.
**Agent tabs** (pi, Claude, Codex, Antigravity, Copilot, and Atlas's
**Chat** tab) open with a persistent, auto-growing multi-line **message composer** docked under the
terminal with autocorrect, autocapitalize, spellcheck and dictation enabled. Inside the composer,
**Return / Enter** inserts a newline so you can write multi-line prompts; tap **Send** (or press
⌘Enter / Ctrl+Enter on a hardware keyboard) to submit the whole message as one prompt, and the
composer stays open. Unsent drafts are preserved per tab while you switch tabs or visit Files,
Changes or the Deck. Compact controls above the composer offer **`/`** (insert a slash command),
**`@ File`** (open Files to insert a file path into your draft), **`⇧Tab`** (toggle agent mode),
**`Paste`** (paste clipboard text at the cursor) and **`Keys`** (also **Terminal keys** /
**Message composer** in the session menu ⋯) to switch temporarily to raw terminal typing with the
full key bar and **Show keyboard** — tap **Compose** to return without losing your draft. While an
agent waits for you, an agent-aware quick-reply bar keeping **`↑`**, **`↓`**, **`Enter`**,
**`Esc`**, and **`^C`** available alongside **`1`**, **`2`**, **`3`**, **`y`**, and **`n`**
(ordered for Claude/Codex choice menus or pi/shell prompts, with horizontal scroll for overflow)
appears above the composer without hiding it or clearing your draft, and stays available in raw
**Keys** mode too. **Shell tabs** keep raw terminal typing and the
key bar by default (Esc, Tab, the arrows, ^C, ⇧Tab, Ctrl and Alt that stay down for the next key,
and Paste): tap the terminal, or **Show keyboard** under it, to type straight in as on a desktop (a
menu, a sheet or another tab stops the typing until you tap again), or pick **Type in a text box**
in the session menu (⋯) for a one-time compose box (dictation, autocorrect, or long-press Paste)
that closes after sending. To copy part of a terminal, **Select text** in
the same menu shows its scrollback and screen (the last 5,000 rows, a wrapped line joined) as text:
touch and hold to select with the phone's own handles, then **Copy** (or **Copy all** with nothing
selected); **Copy screen text** copies the rows on screen. Drag a terminal up or down to scroll it as the
mouse wheel would: its scrollback, or inside a full-screen program (less, an agent) what the wheel
sends there; while scrolled back, a floating **↓ Newest** button jumps back to the bottom. Pinch with
two fingers on a terminal to adjust its text size (saved in this browser, as **Text smaller** / **Text larger**
in the session menu). A tab whose program exited shows **Restart** (an agent's) and **Close** (any but
pi's), as at the Mac. When the session's agents publish panels (pi's, or a Claude tab's Todos,
Subagents and Background) or open action items, the panels button in the session's bar shows how many and opens them
in a sheet, kept up to date; folding one there doesn't fold it at the Mac. A long press on a Deck card peeks at that session; on a row of the Files view
(the folder button) it opens that row's menu as a sheet, where **Insert path** inserts that file's
path into the composer draft (or types it straight into the terminal when using terminal keys,
as a drop does at the Mac; never Enter, and a name with a control character is refused). **Atlas** (its consolidated header button with a live status dot and unread badge on the home screen, or the palette) opens full screen with its
tabs (**Chat**, **Inbox**, **Memory**, **Insights**, **Activity** on phones; full names on desktop: see
[Atlas in a browser](#on-a-desktop));
its **Chat** tab uses the same agent composer and **Keys** / **Show keyboard** controls as a session. It is the
phone's own: opening or closing it never switches to or leaves Atlas at the Mac. When Atlas isn't
running (or has never run, with pi installed), **Start Atlas** starts it, without opening it at the
Mac or taking the Mac's keyboard. The filter box and its chips (Running,
Waiting, Pinned) are the phone's own: they never change the Mac's left column, nor another
browser's. The palette leaves out what would only change the Mac's window: split panes, the
columns, dim panes, Show changes, Show hidden and the left column's sorts.

**Reading diffs and code on a phone.** Open **Changes** from the session's **+** button (New tab).
A Changes tab on a phone uses the full height for the diff, with lines wrapped by default (tap
**Wrap** to switch back to horizontal scrolling). Tap the file picker header (`<file> (N/M) ▾`) to
open the changed-files bottom sheet (status badge, filename, staged/unstaged state, **Refresh**,
and **Ask <agent> to review**), tap **‹** / **›** or swipe left and right on the diff (when wrapped,
or at the horizontal edge when unwrapped) to move between files, and tap **Commit** to toggle the
commit message bar. A 44 px bottom action bar sits above the home indicator with **Stage** /
**Unstage**, **Discard** (with confirmation before discarding), and **Open**. Opening a code file on
a phone shows a read-only syntax-highlighted view by default with wrapped lines, selectable and
scrollable without raising the keyboard, at 13 px text size by default (**A−** / **A+** or a
two-finger pinch adjusts it from 10 to 22 px and remembers it in this browser, and **Wrap** toggles
line wrapping). Tap **Edit** to switch to the editor, and **Done** or **Save** to return to reading
mode (unsaved edits ask before leaving so changes are never silently discarded).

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

**When a newer version exists**, a bar over the centre says "Deckhand 0.5.1 is available":

- **Release notes**: the release's page on GitHub, in your browser.
- **Skip this version**: it is not offered again (a newer one is). **Check for Updates…** offers
  it again.
- **Later**: hides the bar until the next check finds a release.
- **Update**: downloads the release and checks it. Nothing is replaced yet, and you can keep
  working. Then the bar says "Deckhand 0.5.1 is ready" with **Restart to update**.
- **Restart to update**: replaces Deckhand and restarts the window. Your sessions **carry on
  through the update**: the new window installs its Deckhand Core, and the running one hands your
  sessions over to it, each screen exactly as it was (a pi turn keeps running). Browser pages
  reload and app tabs restart. A job run gets up to two minutes to finish, then stops ("stopped
  (update)"). Deckhand asks first only when something would stop (an app tab, a job, unsaved
  files). Kept Claude tabs keep the plugin they started with until you restart them; the plugin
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
(`dev.pi-desk.app` until the [rename](#from-pi-desk-to-deckhand) finishes), if its version is not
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
Privacy & Security › Full Disk Access**, remove the old Deckhand entry and add the new one. A
build from source signed ad hoc (without the certificate, [DEVELOPING.md](DEVELOPING.md#code-signing))
is a new app to macOS after every rebuild. Who may control your sessions:
[How Deckhand runs](#how-deckhand-runs).

**Release builds have no test or development switches**: no test mode, no `DECKHAND_*`
overrides of where data and sockets live, and no token printed at start. To drive Deckhand from a
terminal, take a token with **Copy a control token** (Settings › Deckhand, or the palette): it puts `export
DECKHAND_SOCKET=… DECKHAND_TOKEN=…` on the clipboard for `deckhand --ctl`, `deckhand api`
(`deckhand api list`, `deckhand api describe <command>`, `deckhand api call <command> ...`, backed
by the `list_commands` and `describe` queries), or `deckhand do <file.lua>` (sandboxed Lua 5.4
scripts running as a capability-bounded `mod` caller with `deck.call`, `deck.args`, and `deck.log`),
which starts Deckhand Core if it isn't running.

**When Deckhand cannot replace itself**, the bar says why and offers only **Release notes**:
when it runs from a folder you cannot write to, from a disk image, or from macOS's temporary
read-only copy (App Translocation: move `Deckhand.app` to Applications with Finder and open it
from there). A development build (`build/Deckhand.app`) does not check for updates.

**Check for Updates…** is in the Deckhand menu and the palette; it checks now, whatever the
setting. **Check for updates automatically** (Settings › Deckhand, or the palette) turns the daily check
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

- the data dir: Deckhand uses `~/Library/Application Support/pi-desk` while that is where your data
  is (a later release moves it to `…/Deckhand`; see [Where it lives](#where-it-lives));
- the environment variables Deckhand sets in Claude tabs, app tabs and job runs are set under both
  names, `DECKHAND_*` and the old `PI_DESK_*`, for three releases after 0.2.0; `DECKHAND_GUI_LAUNCH` and
  `DECKHAND_CEF_SHARED_TEXTURE` are read under their old names too;
- the `pi-desk` command in Claude tabs, an alias of `deckhand`;
- the project file: `.deckhand/apps.json`, or `.pi-desk/apps.json` if that is the one you have
  (Deckhand never moves it: `git mv` it when you like);
- your main folder, wherever it is (`~/pi-desk` stays `~/pi-desk`).

The app's bundle id is still `dev.pi-desk.app` (through 0.5.0); a later release changes it to
`dev.deckhand.app`, and macOS then asks once more for folder access and notifications.

## Your data

### Where it lives

Deckhand's data dir is `~/Library/Application Support/Deckhand` on macOS (Linux:
`~/.local/share/deckhand`; a release build always uses this one; a development build can move it,
docs/DEVELOPING.md). An install from before the rename keeps using `~/Library/Application
Support/pi-desk` (Linux: `~/.local/share/pi-desk`) until a later release moves it
([From pi-desk to Deckhand](#from-pi-desk-to-deckhand)). It is private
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
| `sessions/` | session notes (`sessions/…` in the notes root) |
| `jobs/` | Atlas's job notes (see [Jobs](#jobs)) |
| `memory/` | memory notes (for Atlas's shared memory, coming) |
| `atlas/` | Atlas's prompt `ATLAS.md` and `HEARTBEAT.md` |
| `chats/` | where chats run, with their `AGENTS.md` (chat instructions) |

- Setting the main folder makes the missing subfolders, empty. Nothing else in it is touched,
  and Deckhand **never moves files**: when you pick another main folder, the old one stays where
  it is and Settings › Folders shows it as **Old main folder** with **Reveal** (in Finder).
- **Each subfolder can live elsewhere.** Settings › **Folders** lists the main folder and
  each subfolder with its path and whether it is the **default** (inside the main folder) or
  **custom**. Each row has **Change…** (a folder picker), **Reset** (the circular arrow: back to
  the default) and **Reveal in Finder** (the folder icon). The main folder's row has
  **Change…** (palette: "Main folder…"), or **Set up…** while none is set. A sessions folder
  must be named `sessions` (session notes go to `sessions/` inside the notes root). A separate
  chats folder is common: the chats row is the same as **Chats folder…** in Settings › Sessions & chats.
- **The notes root.** Every pi, Claude Code, Codex, Antigravity and Copilot tab and every job run
  gets `PI_KIT_NOTES_DIR` set to the **sessions folder's parent**: the main folder unless you
  moved `sessions/`, then the folder that holds your `sessions/`; with no main folder, none. A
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
  those pi tabs would be told they are not coding agents. Settings › Sessions & chats › **Chat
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
name with `/name …` in pi. If titles look stale, use the gear's **Rescan sessions**.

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

**You changed your shell profile.** Use the gear's **Refresh shell environment** (or ⌘K): new tabs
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

**Where are the logs?** `commands.log` in the data dir (every command and its result), and
`run/core.log` and `run/holder.log` (what Deckhand Core and the session holder print).
`run/window.log` is the window's own: each time its link to the core ended and why, each
reconnect and its result, a give-up's full reason, another machine or a browser taking the
sessions, and the file watcher's failures. It is kept under 1 MB (the one before is
`window.log.1`), and key-, token- and password-shaped text in it is redacted. When a window, a
browser or another machine's link to the core ends, `core.log` says which one (its pid, or a
browser's name and device), whether the core or the other side closed it, and why. A pi
session's own logs are pi's.

**Deckhand says it can't start its background core.** The message says why. **Use Previous Core**
goes back to the core from before the last update; **Run Sessions in Deckhand Itself** turns off
[Run sessions in a background core](#how-deckhand-runs) so Deckhand runs as one program. `run/core.log`
has the details.

**Deckhand says another process holds `core.lock` or `instance.lock`.** The message names the
process (its pid and program). When it is a Deckhand process left over after its app quit (an
older Deckhand's child that hung before it could start its program, and kept the lock), Deckhand
offers **End It and Start**. Anything else, quit it yourself (Activity Monitor), then open
Deckhand again.

**To reset the layout**, start Deckhand with `--fresh` (`build/deckhand --fresh`): it starts with
nothing open and keeps the old workspace as `workspace.json.bak-<time>`. To reset just one
column's width, double-click its edge.

## All shortcuts

Deckhand has a macOS **menu bar**, built from the same action table (`src/actions.odin`,
`src/menubar.odin`) as the palette (⌘K) and the shortcuts sheet (⌘/), so the three always agree.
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
| Hide Deckhand | ⌘H | |
| Hide others | ⌥⌘H | Show all brings them back |
| Quit Deckhand | ⌘Q | closes the window; sessions keep running in Deckhand Core (with the background core off: asks while sessions run) |
| Quit Deckhand and Stop All Sessions… |  | stops Deckhand Core and every session, kept ones too (asks) |

**File**

| Menu item | Shortcut | Notes |
|---|---|---|
| New chat | ⌘N | pi, Claude Code or Codex: a picker when more than one is installed |
| New session in project | ⇧⌘N | in the selected project; pi, Claude Code or Codex, as New chat |
| New shell tab | ⌘T | |
| New Claude tab | ⌥⌘T | Claude Code in the session on screen |
| New browser tab |  | a blank page, its address field ready |
| Add project… |  | |
| Add a machine… |  | the add field in Settings › Machines; with Machines over SSH off, its row there, to turn it on |
| Open file… | ⌘P | the current project's files (prefix `@` for symbols in the active editor) |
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
| Select all | ⌘A | a text field or the editor |
| Select all occurrences | ⇧⌘L | select every occurrence of the selection or word in the active editor |
| Find… | ⌘F | Find in file, in the editor |
| Find and replace… | ⌥⌘F | |
| Find next, Find previous | ⌘G, ⇧⌘G | in the editor or terminal find bar |
| Find in page | ⌘F | the browser tab on screen: the find bar |
| Find in terminal | ⌘F | the terminal or agent tab on screen: the scrollback find bar |
| Previous prompt | ⇧⌘↑ | jump to the previous OSC 133 shell prompt |
| Next prompt | ⇧⌘↓ | jump to the next OSC 133 shell prompt |
| Search in project… | ⇧⌘F | search file contents across the current project |
| Go to line… | ⌘L | in a browser tab: its address field |
| Go to symbol… | ⇧⌘O | jump to a symbol in the active editor (same as ⌘P `@`) |
| Select next occurrence | ⌘D in editor | select word under cursor or add next case-sensitive occurrence |
| Select all occurrences | ⇧⌘L | select all occurrences of the current selection or word |
| Add cursor above | ⌥⌘↑ in editor | add a cursor on the line above the topmost cursor |
| Add cursor below | ⌥⌘↓ in editor | add a cursor on the line below the bottommost cursor |
| Filter projects and sessions | ⌥⇧⌘F | |

**View**

| Menu item | Shortcut | Notes |
|---|---|---|
| Toggle left column | ⌘B | |
| Sessions |  | the left column's Sessions tab |
| Attention view | ⌥⌘. | the Sessions tab as one list across every machine, by what needs you, or back to the tree ([The Attention view](#what-needs-you-everywhere)) |
| Deck view | ⇧⌘\ | the centre as a grid of cards, one per open session on every machine, or back to the session ([The Deck view](#what-needs-you-everywhere)) |
| Files, Settings | ⇧⌘E (Files) | Files: the left column's Files tab (⇧⌘E again: back to Sessions); Settings: the Settings page (⌘, is Deckhand › Settings…) |
| Jobs |  | the left column's Jobs tab (Atlas's jobs) |
| Show changes |  | the Changes tab of the session's checkout |
| Toggle right panels | ⌥⌘B | the right column |
| Command palette | ⌘K | Search or run a command (the palette) |
| Notifications |  | the bell's list |
| Toggle Atlas | ⌘J | |
| Markdown preview | ⇧⌘V | a `.md` file as a document, or back to its source (Markdown tabs) |
| Appearance ▸ System, Light, Dark |  | |
| Look ▸ Graphite, Warm, Ghostty |  | |
| Reduce motion |  | |
| Dim inactive panes |  | split panes: the ones without the keyboard dim slightly (on by default) |
| Bigger text, Smaller text, Actual text size | ⌘+, ⌘−, ⌘0 | the terminals' and the editor's text (9–28 pt; remembered) |
| Zoom page in, Zoom page out, Page actual size | ⌘+, ⌘−, ⌘0 with a browser tab on screen | the page's zoom |
| Developer tools |  | DevTools for the browser tab on screen |
| Enter full screen | ⌃⌘F | |

**Window**

| Menu item | Shortcut | Notes |
|---|---|---|
| Minimize | ⌘M | |
| Zoom |  | |
| Next tab, Previous tab | ⇧⌘], ⇧⌘[ | round the tabs of the pane with the keyboard |
| Tab 1, Tab 2, Tab 3, Tab 4, Tab 5, Tab 6, Tab 7, Tab 8, Tab 9 | ⌘1, ⌘2, ⌘3, ⌘4, ⌘5, ⌘6, ⌘7, ⌘8, ⌘9 (⌘1–⌘9) | the pane with the keyboard's tabs; in the palette: run its rows |
| Split pane right, Split pane down | ⌘D, ⇧⌘D | a new shell in the new pane |
| Close pane (its tabs stay) | ⇧⌘W | its tabs join the pane next to it |
| Even out panes |  | every pane gets equal room |
| Zoom pane, Restore panes | ⇧⌘↩ | the pane with the keyboard fills the pane area; pressed again, the layout comes back |
| Focus pane left, Focus pane right, Focus pane up, Focus pane down | ⌃⌘←, ⌃⌘→, ⌃⌘↑, ⌃⌘↓ | the neighbouring pane gets the keyboard |
| Move tab to the pane left, Move tab to the pane right, Move tab to the pane above, Move tab to the pane below | ⌃⇧⌘←, ⌃⇧⌘→, ⌃⇧⌘↑, ⌃⇧⌘↓ | or into a new pane that way |
| Next session, Previous session | ⌥⌘↓, ⌥⌘↑ | in the Open section's order |
| Next needing you, Previous needing you | ⌥⌘A, ⌥⇧⌘A | waiting for you, then errors, then finished and not seen, on every online machine, the longest first: the [Attention view](#what-needs-you-everywhere)'s order ([To go to what needs you](#tabs)) |
| Peek at next needing you | ⌃⌥⌘A | where ⌥⌘A would go, in a panel over the centre, without leaving the session on screen; look only, nothing you type reaches it ([Peek](#peek)) |
| Recent session, Least recent session | `` ⌥⌘` ``, `` ⌥⇧⌘` `` | the last one you looked at; the oldest |
| Go to open session 1–6 | ⌥⌘1–⌥⌘6 | the Open section's rows |
| Mark as unread, Mark all sessions as read | ⇧⌘U, ⌥⇧⌘U | the tab (or session) on screen, on its machine; every open session on this Mac and every online machine |
| Bring all to front |  | |

**Help**

| Menu item | Shortcut | Notes |
|---|---|---|
| Deckhand user guide |  | this guide, in a Markdown tab (Atlas's copy in the data dir) |
| Keyboard shortcuts | ⌘/ | the shortcuts sheet (in an editor: toggle comment) |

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
| ⇧⌘O | Go to symbol… (or type `@` in ⌘P) |
| ⇧⌘F | Search in project… |
| ⌘/ | Editor: toggle comment |
| ⌘D | Editor: select next occurrence (splits panes elsewhere; duplicates in Files) |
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
| ↑ ↓ ← → | Move, close or open folders |
| ⇧↑ ⇧↓ | Extend the selection |
| ⌘A | Select every row shown |
| Letters | Jump to the next row whose name starts with them |
| Enter | Open |
| Space | Open in preview |
| F2 | Files: rename |
| ⌘⌫ | Files: move the selection to Trash (no confirmation on your home folder's disk; Undo) |
| ⌘C ⌘X ⌘V | Files: copy, cut, paste into the selected folder |
| ⌘D | Files: duplicate the selection |
| ⌘Z | Files: undo the tree's last operation (new, rename, move, copy, Move to Trash) |
| ⌥ while dragging | Files: copy instead of move |
| Esc | Clear a selection of several, then a cut, else give the keyboard back (while dragging: cancel the move) |

**Atlas's Chat tab**: ⌃L opens pi's model selector (the Model button).

## All palette actions

Everything ⌘K can run. Some only appear when they apply (for example Save needs an editor tab).

| Action | Shortcut | What it does |
|---|---|---|
| New chat | ⌘N | a new chat in the Chats folder |
| New session | ⇧⌘N | a new session in the selected project (pi, Claude Code or Codex: a picker when more than one is installed) |
| New session on another machine… |  | a fresh session in the project of the same folder name on an online machine ([Other machines](#projects-sessions-and-chats)) |
| Continue this conversation on another machine… |  | a copy of the pi session on screen (its whole transcript) forked into a new session in the project of the same folder name on another machine; this one stays here ([Other machines](#projects-sessions-and-chats)) |
| Chats folder… |  | pick the folder chats run in |
| Chats folder: back to the default |  | undo the above |
| New shell tab | ⌘T | a shell in the session's folder |
| New browser tab |  | a web page in the session on screen (its address field takes the keyboard) |
| New Claude tab | ⌥⌘T | Claude Code in the session on screen, with Deckhand's plugin |
| New Codex tab |  | Codex in the session on screen, with Deckhand's hooks and tools ([Codex tabs](#codex-tabs)) |
| New Antigravity tab |  | agy in the session on screen, on agy's own sign-in ([Antigravity tabs](#antigravity-tabs)) |
| New Copilot tab |  | GitHub Copilot CLI in the session on screen, with Deckhand's plugin and MCP server ([Copilot tabs](#copilot-tabs)) |
| New Claude tab with flags…, New Codex tab with flags…, New Antigravity tab with flags…, New Copilot tab with flags… |  | the same, with flags you type on one line first ([Flags for a tab](#claude-code-tabs)) |
| New session with flags… |  | a new session in the selected project, picking the agent, with flags you type first |
| Default Claude Code flags…, Default Codex flags…, Default Antigravity flags…, Default Copilot flags…, Default pi flags… |  | the flags that go before a tab's own in every start of that agent you make (Settings › Harnesses & Accounts; only you, at this Mac) |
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
| New app tab… |  | a program that draws into the tab (asks for the command) |
| Open a machine's web page… |  | a page an online machine serves on its own `127.0.0.1` (asks for the port), in a local browser tab through its ssh connection; see [Projects, sessions and chats](#projects-sessions-and-chats) |
| Add a machine… |  | the add field in Settings › Machines (Machines over SSH off: its row there, to turn it on) |
| Remove a machine… |  | asks which, then to confirm: nothing on it is deleted |
| Connect to a machine |  | asks which: Connect, Log in…, Take back or Try again, as its button |
| Machines settings… |  | the Settings page, at Machines |
| Inspect app boxes |  | the app tab's **Inspect**: its boxes and their labels over it |
| Close tab | ⌘W | close the current (non-pi) tab |
| Restart session |  | stop and respawn the session's agent process fresh on the same conversation (asks if busy or unsaved) |
| Close session |  | close the session on screen (asks) |
| Reopen closed tab | ⇧⌘T | the last tab you closed (its file, address or conversation; a shell: a new one in its folder) |
| Show changes |  | the Changes tab of the session's checkout |
| Ask Atlas… |  | switch to Atlas's Chat tab with the keyboard in it |
| Atlas's model… |  | pi's model selector in Atlas |
| Atlas: edit prompt |  | open ATLAS.md |
| Atlas: Chat, Atlas: Inbox, Atlas: Memory, Atlas: Insights & Problems, Atlas: Activity & Audit |  | switch to Atlas and open that pinned tab |
| Atlas: Instructions & Skills, Atlas: Mods, Atlas: Jobs |  | open Settings → Subagents, Settings → Mods, or the left sidebar's Jobs tab (where these moved) |
| Atlas: what's applied to this tab |  | open Settings → Instructions showing only what applies to the focused tab's project, harness, and model (an **Applied to** chip with **Clear**) |
| Atlas Inbox: turn on selected |  | turn on the selected suggestion in Atlas → Inbox (key `A`) |
| Atlas Inbox: dismiss |  | dismiss and remember the selected suggestion in Atlas → Inbox (key `D`) |
| Atlas Inbox: not now |  | dismiss the selected suggestion from Atlas → Inbox once without remembering it (key `X` or `Shift+D`) |
| Toggle Atlas | ⌘J | switch to Atlas or back to your previous session |
| Dock the agent's drawer |  | legacy alias kept for older scripts and saved workspaces |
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
| Answer open action item |  | open the first open action item for the current session |
| Confirm pending prompt |  | confirm the oldest pending prompt in the confirm bar |
| Cancel pending prompt |  | cancel the oldest pending prompt in the confirm bar |
| Bigger text, Smaller text, Actual text size | ⌘+, ⌘−, ⌘0 | the terminals' and the editor's text |
| Next tab, Previous tab | ⇧⌘], ⇧⌘[ | |
| Next session, Previous session | ⌥⌘↓, ⌥⌘↑ | |
| Next needing you, Previous needing you | ⌥⌘A, ⌥⇧⌘A | |
| Peek at next needing you | ⌃⌥⌘A | [Peek](#peek) at where ⌥⌘A would go |
| Recent session, Least recent session | `` ⌥⌘` ``, `` ⌥⇧⌘` `` | |
| Go to open session 1–6 | ⌥⌘1–⌥⌘6 | |
| Mark as unread, Mark all sessions as read | ⇧⌘U, ⌥⇧⌘U | |
| Toggle Attention view | ⌥⌘. | the Sessions tab by what needs you, or by project |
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
| Look: Graphite, Look: Warm, Look: Ghostty |  | the look |
| Appearance: System, Appearance: Light, Appearance: Dark |  | light or dark |
| Text size: Small, Text size: Medium, Text size: Default, Text size: Large |  | the chrome's text size |
| Reduce motion |  | |
| Dim inactive panes |  | on or off |
| Rescan sessions |  | look for projects and sessions again (pi's session store, Claude Code's transcripts, Codex's rollouts) |
| Refresh usage |  | read every coding-agent account's plan limits now, for the USAGE section (Codex's own app-server, Claude Code's background check, one account at a time), folded or not; yours only ([Usage](#usage)) |
| Usage |  | open the full Usage page in the centre (plan limits, per-model windows, and Today / 7d / 30d token and cost totals across all pi and Antigravity providers) ([Usage](#usage)) |
| Show Claude usage (wraps your status line) |  | on or off: new Claude tabs report their plan numbers to the USAGE section through Deckhand's status line, which runs yours ([Usage](#usage)) |
| Check Claude usage in the background (starts claude briefly) |  | on or off: the USAGE section's Claude Code rows are also read by a headless `claude` every 5 minutes while shown ([Usage](#usage)) |
| Refresh shell environment |  | ask your login shell for its environment again (started from the Dock or Finder); new tabs use it, open tabs keep theirs |
| Tidy project list |  | on or off: see [A tidy project list](#a-tidy-project-list) |
| Keep sessions running when Deckhand quits |  | on by default: on or off (Settings › Sessions & chats) |
| Run sessions in a background core |  | on by default: on or off (Settings › Sessions & chats) |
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
| Rename project |  | rename the selected project |
| Filter projects and sessions | ⌥⇧⌘F | |
| Search in project… | ⇧⌘F | search file contents across the current project |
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
| Go to line… | ⌘L | |
| Go to symbol… | ⇧⌘O | jump to a symbol in the active editor (same as ⌘P `@`) |
| Select next occurrence | ⌘D in editor | select word under cursor or add next case-sensitive occurrence |
| Select all occurrences | ⇧⌘L | select all occurrences of the current selection or word |
| Add cursor above | ⌥⌘↑ in editor | add a cursor on the line above the topmost cursor |
| Add cursor below | ⌥⌘↓ in editor | add a cursor on the line below the bottommost cursor |
| Toggle soft wrap |  | |
| Diff with HEAD |  | |
| Files | ⇧⌘E | the Files tab |
| Sessions and projects |  | the Sessions tab |
| New file…, New folder… |  | in the Files tab |
| Collapse all folders, Refresh files |  | the Files tab |
| Reveal in Finder |  | the Files tab's row, or the editor's file |
| Reveal active file in Files |  | |
| Refresh settings files |  | read the settings files again and open the Settings page |
| Show jobs |  | the Jobs tab |
| New job |  | the job sheet: a form that writes a job note |
| Set up Deckhand… |  | the first-run sheet (coding agents, main folder, chats, summary) |
| Main folder… |  | pick the main folder |
| Edit chat instructions |  | the chats folder's AGENTS.md |
| Pause all jobs, Resume all jobs |  | the kill switch for jobs |
| Stop all running jobs |  | |

## Mods and capabilities

Deckhand isolates mods and scripted runs (`deckhand do`) behind a dedicated `mod` caller identity
with ephemeral, in-memory per-mod tokens (never written to `tokens.json`) and an explicit
capability bitset (`display`, `read_state`, `focus`, `send_text`, `run_process`, `file_write`,
`network`, `harness_overlay`, `exec`).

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
  with no list of allowed programs: approving it is trusting it. `deck.exec({argv = {...}} or
  {cmd = "..."}, cwd?, stdin?, env?, timeout_s?}, function(done) ... end)` returns an exec id at
  once (`mod_exec`); `argv` runs the program directly, `cmd` through your login shell, in `cwd`
  (default: your home folder) with the PATH jobs use plus the mod's `env`. The function runs when
  the command ends, with `code`, `signal`, `timed_out`, `cancelled`, `truncated`, `stdout`,
  `stderr` and `duration_ms` (the `mod.exec.done` event, which only that mod receives; it needs no
  `read_state`); `mod_exec_status` and `mod_exec_cancel` look at or stop one. There is no waiting
  inside a handler (handlers stop after 5 seconds). The limits exist only so a stuck command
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

## Coming soon

Planned; this guide covers each once it ships:

- **Jobs after Stop All Sessions and across a restart of the Mac** (Deckhand Core started at
  login), heartbeat jobs, and Atlas's shared memory (design:
  [ATLAS.md](ATLAS.md)). Jobs already run while the window is closed.
- **Several windows** on one Deckhand Core ([ROADMAP.md](ROADMAP.md)).
- **Merging** from the Changes tab.
- **Continue this conversation on another machine** for Claude Code and Codex sessions (pi's
  works today; [#115](https://github.com/McFalljb/deckhand/issues/115)).
