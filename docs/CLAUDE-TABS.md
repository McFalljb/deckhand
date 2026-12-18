# Claude Code tabs

**Using Claude Code?** Start with the [current user guide](GUIDE.md#claude-code-tabs).
Check **Settings → Harnesses → Claude Code**, then choose a project in **Projects** and
start **New session** (⇧⌘N) with Claude Code. To add Claude beside an existing agent, use
**New Claude tab** (⌥⌘T). Deckhand loads its [plugin](../integrations/claude-code/README.md)
for the tab; you don't need to install it separately.

**Design reference.** The sections below describe the [Claude Code](https://code.claude.com)
integration, including its original UI and implementation decisions. Menu names and locations
can differ from today's desktop. For the wire format see [PROTOCOL.md](PROTOCOL.md)
(§2 tokens, §3 "Claude Code tabs"). Code: `src/core/claude.odin`, `src/ui_claude.odin`, `src/core/claude_panels.odin`, `src/core/claude_status.odin`, `src/core/dead_tab.odin`,
`src/core/claude_reload.odin`, `src/ui_claude_reload.odin`, `src/core/claude_accounts.odin`, `src/core/claude_disk.odin`,
`integrations/claude-code/`, `tools/deckhand-cli/`. Codex tabs reuse this machinery (a Claude tab
record with harness `.Codex`); what differs is in [CODEX.md](CODEX.md). Antigravity tabs (Google's
`agy`, harness `.Agy`) do too, with far less: §9.

**Where it runs.** A Claude tab's process is a child of the session holder, like every terminal
tab. The core runs everything else: tokens and the socket, the hooks' reports, held prompts and
waits, the panels. The window only draws the tab. So a Claude tab keeps
running when the window closes (⌘Q), when the core restarts, and through an update
([GUIDE.md](GUIDE.md#how-deckhand-runs)); the hooks and the `deckhand` CLI reach the core on
`core.sock` with or without a window.

## 1. The tab

- **The command.** A Claude tab is a terminal tab (`Tab_Kind` `Claude_Tab`) inside an open
  session, never in Home. It starts `$SHELL -l -c '<check>; exec claude "$@"' claude --plugin-dir
  <staged-plugin> [--agents <global-agents-json>] [--settings <Deckhand's status line, Inline mode's tui>] [--resume <id>] [flags]` (the status line: §6c; Inline mode below) in the session's folder (or one inside it), so `claude` gets
  the user's login PATH and environment. The staged plugin (`subagent_export.odin` / `claude_staged_plugin_dir`, `<data dir>/harness-skills/claude-deckhand/<sha16>/`) overlays Deckhand's bundled plugin with active built-in, custom global, and registered-project subagent `.md` files (unified YAML frontmatter, zero writer/read-only lockouts); `--agents` is emitted only for global user-owned agents setting `mcpServers` or `permissionMode` (128 KiB cap, never overriding Claude Code built-in names, and omitted if the user passed `--agents`). When `claude` is not on that PATH, the check tries
  `~/.local/bin` and `~/.claude/local`, else prints why and how to fix it (exit 127). **Inline
  mode** (`set_claude_inline`, on by default; `claude_inline_settings`, `core/usage_claude.odin`):
  `"tui":"default"` goes into that `--settings` (Deckhand's status line object, the tab's own
  inline `--settings`, or `--settings '{"tui":"default"}'` alone), so Claude Code keeps its classic
  renderer, in the terminal's scrollback, over a user's `"tui":"fullscreen"` (`--settings` is above
  user, project and local settings, below managed ones; the `tui` key exists since Claude Code
  2.1.110, older than CLAUDE_MIN_VERSION). The tab's own `--settings` that sets `tui`, names a file
  or does not parse is left as it is. `CLAUDE_CODE_NO_FLICKER` / `CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN`
  in the environment still beat it, as Claude Code documents. Deckhand
  does not set `CLAUDE_CODE_DISABLE_TERMINAL_TITLE`, respects an inherited `CLAUDE_CONFIG_DIR` and
  never switches accounts on its own (§1b). Claude Code's session markers (`CLAUDECODE`,
  `CLAUDE_CODE_CHILD_SESSION`, `CLAUDE_CODE_SESSION_ID`, `CLAUDE_PID`…) never reach a tab, or a
  Deckhand started from inside Claude Code would start its tabs as that session's children (no
  transcript saved). Started there, the parent's other `CLAUDE_*` settings count only when the
  login shell sets them too (DEVELOPING.md "Launch environment"; `DECKHAND_GUI_LAUNCH=0` keeps
  them).
- **Where it opens.** `new_claude_tab` with `session`; or with `project_id`: the project's session
  on screen, else its most recently shown open session, else a new pi session to hold it.
- **Claude-only sessions.** `new_claude_session {project_id, cwd?, args?}` is the user's one **New
  session** (**+ New session**, a project's **+** and **…** menu, the **⌄** menu, ⇧⌘N, File, the
  palette) when its harness picker picks **Claude Code**, or at once when Claude Code is the only
  harness installed (`src/core/harness.odin`). It makes an open session with `agent = .Claude`
  (`Session_Agent`): its first tab is a Claude tab (its *main tab*) and it has no pi tab; other
  tabs open beside it as in a pi session. Where pi sessions assume a pi tab:
  - **Key.** `Open_Session.pi_session_id` holds the main tab's Claude session id (set by its
    `claude.session`, also after `/clear`); pins, hide, unread, `open_session`, the bell and the
    snapshot key on it. `""` until SessionStart reported (no row, not saved).
  - **Close.** The main tab closes only with the session.
  - **pi-only machinery** (the bridge, pi's panels, pi's hot reload, `pi_restart`) finds no pi tab
    and does nothing. Claude has its own: the dead-tab bar and `claude_restart` (§4), the Claude
    bars (§4a), Todos and Subagents (§6a), and comments' Send now, Send and close and Changes'
    **Ask Claude to review**, which go to the main tab (§6, §4b).
  - **Status** rolls up from its tabs like any session; the bell's "looking at it" is its main tab
    on screen. **Title**: the history entry's (§4), "Untitled Claude session" before the first
    prompt; the main tab reads "Claude · <project>".
  - **Claude chats.** `new_claude_session` with the Chats `project_id` (**New chat**'s picker:
    **+ New chat**, ⌘N, the **⌄** menu, File, the palette) starts one in the chats folder; its row
    is in Chats, marked Claude. A Claude tab may open in a pi chat too (**New Claude tab**). They
    start as full agents (§1a).
  - **Who.** `new_claude_session` is `Anyone` (the user, Atlas, scripts; never a pi or Claude
    tab). An agent's opens behind the user's view and cannot pass flags.
- **Default flags** (`set_claude_default_flags`, off by default: **Skip permissions in new tabs**
  under Settings › Harnesses & Accounts › Claude Code, and the palette). `User_Here`: only the user at
  this Mac changes it, never an agent, a script or a machine allowed to connect. Turning it on is
  confirmed. It adds `--dangerously-skip-permissions` after the tab's flags at each start the
  USER makes (`new_claude_tab`, `new_claude_session`, `claude_resume` with caller `ui`, a
  restored tab shown, the user's restart). It is never saved into a tab's or a record's flags, so
  turning it off takes it from every later start. Not when the flags name it or set
  `--permission-mode` or `--allow-dangerously-skip-permissions`, nor past `CLAUDE_ARGS_MAX`.
  Agents, scripts, panels and apps never get it.
- **The user's flags from the window** (`ui_flags.odin`, `core/harness_flags.odin`). **New Claude
  tab with flags…** (the tab strip's **+**, the palette) and **New session with flags…** →
  **Claude Code with flags…** open the palette as a one-line field, prefilled with the
  flags last used from that window; Enter splits the line as a shell splits words (quotes
  honoured, nothing expanded: `flags_split`) and sends them as `args`. The row shows
  `claude_args_check`'s reason (or an open quote) before anything starts. A project's menu has
  **New session with flags…** and **New Claude tab with flags…**, the New session picker ends with
  **With flags…**. Another machine's start takes them as typed: only the quoting is checked here,
  that machine's core checks them by its own rule and adds its own defaults, never this Mac's
  (`machine_takes_flags`: refused to a core before 0.7.0). The same entries exist for
  Codex (CODEX.md §1a) and pi (`pi_args_check`: `--provider`, `--model`, `--thinking`, `--models`,
  `--tui-mode`, `--use-theme`, `--offline`, `--verbose`, `--no-mcp`; never a session, extension,
  print, RPC or tool-switching flag; a pi session uses them when it starts, and pi keeps the
  session's model when it resumes).
- **Default Claude Code flags** (`set_harness_flags` with `"harness": "claude"`, Settings › Harnesses &
  Accounts › Claude Code › **Default flags…**, the palette's **Default Claude Code flags…**; `User_Here`, like the switch
  above). One line, checked by `claude_args_check` when set and again when used, put BEFORE the
  tab's own flags at the same starts as skip-permissions (`harness_with_defaults`): a default whose
  flag the tab's flags name too is left out (with the words after it), so the tab's own wins; all
  of them past `CLAUDE_ARGS_MAX`. Skip-permissions still comes after, and not when a default sets
  `--permission-mode`. Never saved into a tab's or a record's flags; never an agent's, a script's,
  a panel's or an app's start. Not in `get_state`'s snapshot nor a hub's or a browser's state stream (flags may hold a secret), and the
  log has its length only.
- **Refusals name the flag, never its value** (`flag_shown`: the text before `=` when it looks like
  a flag), and a word that is not a flag is not quoted: errors reach the log and agents' events.
- **Flags that turn hooks off are not refused.** `--settings` is allowed (the user's own
  `settings.json` can do the same): `--settings '{"disableAllHooks":true}'` leaves the tab without
  Deckhand's hooks, so no status from them, no row or resume for a new session, no comments, held
  messages or panels; the "hooks aren't running" bar (`claude_status_message`) appears as for any
  tab whose hooks never report, and names this flag as a likely cause.
- **On another machine.** A Claude tab there runs on that machine's core: its `claude`, plugin,
  accounts and default flags, never this Mac's. A start this Mac forwards as the user's is the
  user's there (that machine's default flags apply). Only the tab's kind and status come back
  (`machine_mirror.odin`): that core's bars are not shown here. The shared rules: CODEX.md §8.
- **Claude Code not installed.** `claude_installed()` looks for an executable `claude` (stat and
  `access(X_OK)`, never run) on the PATH new tabs get and in `~/.local/bin` and `~/.claude/local`,
  else asks the login shell (`command -v claude`, on a worker; there meanwhile): the one lookup
  pi and Codex use too (`harness_installed`, [HARNESSES.md §6](HARNESSES.md#6-the-harness-manifest)).
  Cached; looked up again after **Refresh shell environment**, after a Claude tab exits 127, and at
  the user's click while the cache says "no" (by stat: the login shell's answer is kept). While missing, every command that would start
  claude is refused with how to install it (`CLAUDE_MISSING`, a toast for the user); the menu,
  **+** and palette rows read "… — Claude Code not installed"; past Claude sessions still list;
  and a restored Claude tab shows as exited (127) with why, no bell entry and no retry. The
  snapshot says `claude_installed`.
- **Flags.** Extra `args` come only from the user (and test scripts), at most 16. Flags Deckhand
  sets, or that pick another conversation (`--plugin-dir`, `--resume`/`-r`, `--continue`/`-c`,
  `--session-id`, `--fork-session`, `--print`/`-p`), are refused. They are kept with the tab and
  the history entry and passed again on the user's resume and restore. Only their count is logged.
- **Plugin and CLI paths** come from the bundle of the process that runs the core, so the plugin,
  the CLI and the core always match (`claude_plugin_dir`, `claude_cli_path`). A separate core
  (`Deckhand Core.app`, installed under `<data>/core/<version>-<sha12>/`):
  `Resources/integrations/claude-code` and `MacOS/deckhand`. The core in the window's process
  (the opt-out): `Deckhand.app/Contents/Resources/claude-code` and `MacOS/deckhand-cli`. A bare
  build: `claude-code` and `deckhand-cli` next to the binary. `DECKHAND_CLAUDE_PLUGIN` (absolute)
  overrides the plugin for development. The CLI's path goes to the tab in `DECKHAND_CLI`.
- **Tests.** `DECKHAND_CLAUDE_CMD` replaces the whole command line after `-c` (like `DECKHAND_CMD`
  for pi) and gets the same arguments as `"$@"`. `tests/scripts/fake-claude.py` is a fake claude
  that runs the plugin's hooks with Claude Code's JSON and logs what it got.

## 1a. Chats

A Claude tab in a chat (a Claude chat, or a Claude tab in a pi chat) starts like a project's: a
full agent with the user's flags and defaults. What it may do is the chats folder's own
`CLAUDE.md`'s to say (the user's file; pi and Codex read its `AGENTS.md`). The former **Start chats
read-only** setting and its read-only profile are gone: an older saved tab, history entry or
`claude_readonly_ids` marked read-only loads as a normal one.

## 1b. Accounts

`src/core/claude_accounts.odin`. **An account in Deckhand is a Claude Code config folder**: what
`CLAUDE_CONFIG_DIR` names (its sign-in, settings, transcripts). Sign-ins from the environment
(`ANTHROPIC_API_KEY`, `apiKeyHelper`, Bedrock, Vertex) need no folder and are untouched: claude
inherits the login environment. Deckhand stores folders and names, never a secret.

- **Sources** (all optional): the **default**, `CLAUDE_CONFIG_DIR` of the login environment when
  absolute, else `~/.claude` (always listed; never removed); `~/.claude` when the default is
  another; folders **found by stat only** (never read): `~/.claude*` and `~/.config/claude*`
  (or `$XDG_CONFIG_HOME/claude*`) holding `.claude.json` or `.credentials.json` (at most 32);
  folders the user **adds** anywhere (`add_claude_account`: Settings, the palette, the setup
  sheet). Labels come from the folder's name (`.claude-work` → `Work`); the user renames,
  removes (not the default) and chooses the **default for new sessions**
  (`set_claude_account_default`). No alias or folder name is assumed.
- **One account**: no account UI at all (no picker, no tags, no Settings rows but one quiet
  **More accounts…**; **Add account…** and **Scan again** show once there are several), and
  starts set no account.
- **Starting.** A tab and a history entry keep their account's folder, written at a start (an
  entry without one uses the default as resolved then). Every start (new, resume, restore,
  restart) sets it: nothing for the default; else
  `CLAUDE_CONFIG_DIR=<folder>` in the tab's environment and again in its shell after the login
  profile ran (`CLAUDE_ACCOUNT_SH`), so a profile that exports `CLAUDE_CONFIG_DIR` cannot move a tab
  to another account; `~/.claude` while the default is another: `CLAUDE_CONFIG_DIR` unset. A tab
  or entry whose account is no longer configured does not start (its tab says why).
- **Picking.** `account` on `new_claude_tab` / `new_claude_session` names a configured account
  (label or folder); agents can never name a folder of their own. Left out: the project's last
  account, else the chosen default, else the last used, else the environment's default.
- **The guard covers every account.** `claude_config_dirs` is `~/.claude`, the default, every
  found folder and every folder in the setting, removed ones included while they hold Claude
  Code's files (a removed hand-added folder without them is given back). So an account folder
  may not be HOME or above it, nor hold a project, the main folder or the chats folder
  (`claude_account_dir_refused`): their transcripts,
  state and sign-ins are refused to agents and the Files and Settings trees exactly as
  `~/.claude`'s (§3), the transcript-path check (§4b) accepts any of their `projects/`, and hot
  reload (§4a) watches each running account's config.
- **First run.** The setup sheet (GUIDE.md "The first run") has an accounts step when two or more
  are found: tick, rename, add (picker or typed path; a folder without the marker files is added
  with a warning), default. Done sends the same commands as Settings.

## 2. The plugin

`integrations/claude-code/` (copied into the bundle by `scripts/bundle-app.sh`):

| File | What |
|---|---|
| `.claude-plugin/plugin.json` | name `deckhand` |
| `.claude-plugin/marketplace.json` | lets the folder be added as a marketplace; **not published** (Deckhand passes `--plugin-dir`, nothing is installed) |
| `bin/deckhand` (and `bin/pi-desk`, an alias kept for older sessions) | on Claude's Bash PATH: `exec "$DECKHAND_CLI" "$@"`. Outside a Deckhand Claude tab: `hook …` exit 0 silently, anything else prints an error JSON (exit 2) |
| `hooks/hooks.json` | SessionStart → `deckhand hook session-start`; UserPromptSubmit → `prompt-submit`; Stop → `stop`; StopFailure → `stop-failure`; Notification → `notification`; PostToolUseFailure `Bash` → `tool-error-recall` (sync, short timeout); async (§6a): PostModelSwitch → `model`, PostToolUse `TodoWrite` → `todos`, PostToolUse `TaskUpdate` → `task-update`, PostToolUse `Bash` → `bash-bg`, PostToolUse `Skill\|Read` → `skill-use`, TaskCreated → `task-created`, TaskCompleted → `task-completed`, PreToolUse `Agent\|Task` → `agent-launch`, PreToolUse `*` → `agent-tool`, SubagentStart → `subagent-start`, SubagentStop → `subagent-stop` |
| `skills/deckhand/SKILL.md` | a short stub: what the command is for; `deckhand --skill` prints the manual (`tools/deckhand-cli/manual.md`, embedded in the CLI) |

**The CLI** (`tools/deckhand-cli/`, Odin, no dependencies) mirrors the pi integration's `browser` and
`desk` extensions (`integrations/pi/extensions/`): `tabs`, `open`, `navigate`/`back`/`forward`/`reload`/`stop`, `read`,
`screenshot`, `wait`, `click`, `type`, `press`, `scroll`, `select`, `hover`, `upload`,
`console`, `network`, `comments`, `state`, `app call|screenshot|input|events`,
`app open|close|restart|list-declared`, and `show PATH [--line N | --anchor HEADING]`
(`show_file`, pi's `desk_show`: show the user a file in a tab of its own session, behind the
user's view; display only). `deckhand --help` lists them. It prints one
JSON object per call. Page and app text is never a top-level field: it goes in `content`, after
the same untrusted-data note as the pi integration's browser tools and inside a fence longer than
any run of backticks in it. Screenshots are PNG files Deckhand writes in `DECKHAND_SHOTS_DIR`; the CLI checks the path
is directly in that folder, named `<tab>-<n>.png`, a PNG and at most 8 MB, then prints it (Claude
opens it with Read). Refusals keep Deckhand's `code` and add the same `hint` as the pi integration.

**The hooks** (`deckhand hook <event>`, reading Claude Code's hook JSON on stdin; never fail
Claude: errors exit 0 with nothing printed):

- `session-start` → `claude.session {session_id, cwd, source, transcript_path, model}` (the
  transcript's path only, never its content), and `claude.turn idle` for the sources `startup`,
  `resume` and `clear` only (a `compact` can run in the middle of a turn; a fork's state is
  unknown: their next Stop reports idle). When Deckhand answers with the user's title (§4b) it
  prints `{"hookSpecificOutput":{"hookEventName":"SessionStart","sessionTitle":…}}` and nothing
  else.
- `prompt-submit` → `claude.turn submitted` (with the prompt's first line as `title`), then
  `claude.comments`; if there are comments it prints
  `{"hookSpecificOutput":{"hookEventName":"UserPromptSubmit","additionalContext":…}}` (the
  comments' text, then each crop's file path with the image number the text gives it; all of it
  under the hook's 10,000 character limit, or nothing at all and the comments stay pending) and
  sends `claude.attached`.
- `notification` `idle_prompt` → `claude.turn idle` with `idle_prompt: true` (not a turn's end:
  the dots stay).
- `stop` → `claude.background snapshot` (its `background_tasks` and `session_crons`, when Claude
  Code sends them: §6b), then `claude.turn idle`, with `question: true` when
  `last_assistant_message` ends with `?` (only the flag goes; the text never leaves the hook); `stop-failure` → `claude.turn error`
  (never the error's words); `model` (async, PostModelSwitch) → `claude.model {to_model}`;
  `notification`: `permission_prompt`, `elicitation_dialog`,
  `elicitation_url_dialog`, `agent_needs_input` → `claude.turn waiting`; `idle_prompt` → `idle`.
- `todos`, `task-*`, `agent-launch`, `agent-tool`, `subagent-*` → `claude.todos`, `claude.task`,
  `claude.subagent` (§6a); `bash-bg` and `subagent-stop`'s snapshot → `claude.background` (§6b);
  `skill-use` (async, PostToolUse `Skill|Read`) → `skill_record_use` for Deckhand-managed skills
  (deduped per session). `agent-tool` runs at every tool call (async) and reports only inside a
  subagent (`agent_id`); for the main conversation's calls it exits without connecting. Async
  (`"async": true`): Claude never waits for them; they print nothing ever (Claude Code would hand
  an async hook's JSON output to Claude on its next turn), so they add nothing to Claude's context
  or token use.
- `tool-error-recall` (sync, PostToolUseFailure `Bash`, short timeout, fail-open): skips
  interrupts and empty errors with zero socket I/O; otherwise sends a scrubbed `<= 240`-char query
  to `memory_recall` (deduped per session, max 3 hints) and prints
  `{"hookSpecificOutput":{"hookEventName":"PostToolUseFailure","additionalContext":…}}` (`<= 400`
  chars) when a known fix is found.

## 3. The credential and its threat model

**What the tab gets.** At each start Deckhand mints a fresh 256-bit token (any earlier token of
the tab is revoked first) and puts it in the claude process's environment as
`DECKHAND_CLAUDE_TOKEN`, with `DECKHAND_SOCKET`, `DECKHAND_CLI`, `DECKHAND_SHOTS_DIR` and
`DECKHAND_CLAUDE_TAB`; also `PI_KIT_NOTES_DIR` as pi tabs get it (`notes_env`: the main folder;
an inherited one is dropped). Shell tabs and other children never get these (they are removed from their
environment, `term.odin` `child_env`). The token is never in State, events, replies, the command
log or the workspace file.

**What it is.** Caller `{kind: panel, tab_id: <the Claude tab>, claude: true}`:

- every check that applies to a pi tab's bridge applies unchanged (`caller_may` in
  `src/core/commands.odin`, the command table's `who`, and each command's own session checks:
  `browser_*` and `app_call`/`app_screenshot`/`app_input`/`app_events`/`app_restart`/`app_close`
  only on its own session's tabs; `new_app_tab` only by an `apps.json` name, in its own session,
  behind the user's view (`deckhand app open NAME`; Deckhand asks nothing: the plugin's skill does not pre-approve `app open`,
  `app restart` or `app close`, so Claude Code's permission mode decides, docs/ENGINE-BRIDGE.md
  trust model); `show_file` (`deckhand show`) in its own session, behind the user's view;
  `get_state` filtered to its own session; the self-reference rule; confirmation policy of
  the `panel` caller);
- **minus** the pi bridge's reports: `pi.session`, `pi.status`, `panel.set`, `panel.remove`,
  `pi.attached` (`who` `Report`/`Bridge` are refused for a claude caller, and a claude connection
  never counts as the session's bridge: no `pi.attach`/`pi.prompt` is routed to it);
- **plus** `claude.session`, `claude.turn`, `claude.comments`, `claude.attached`,
  `claude.todos`, `claude.task`, `claude.subagent`, `claude.background`, `claude.model` (`who` `Claude`) for **its own tab only** (the tab id is filled from the token; another id is
  refused). A pi tab's token cannot send these.
- Not valid for anything of the control set: no `send_text`, `pi_prompt`, `claude_prompt`, `claude_wait_idle`,
  `new_claude_tab`, `claude_restart`, `close_tab`, settings, Home, jobs, confirmations, Take over/Stop or Allow
  (those are the user's). `list_commands` lists exactly what it may send.

So a Claude tab can never do more than its session's pi tab can; it can do less.

**Multi-use, but only from its own processes.** pi's bridge swaps its env token for an
in-memory reconnect token at its first hello. That does not work here: the plugin's CLI and hooks
are a new process per call and have nowhere private to keep a second token. So the env token
stays valid until the tab exits or closes, and Deckhand adds a process check: at `hello` it reads
the connecting process's pid (`getsockopt(LOCAL_PEERPID)` on the Unix socket) and walks its
parents (`proc_pidinfo` `PROC_PIDTBSDINFO`, at most 64 steps) until it reaches the tab's own
process (the login shell that execs claude, recorded at start). On a Linux core the same walk uses
`SO_PEERCRED` and `/proc/<pid>/stat` (`proc_linux.odin`). Anything else gets `"this token works
only from its Claude tab's own processes"`; a pid that cannot be read fails closed.

**What the check is worth.** It stops naive reuse of a token read from outside the tab (`ps
eww`, a log, a crash report → connect from another program). It does **not** stop a same-user
attacker: code the user's account runs can arrange to run below the tab's process. The root is
`$SHELL -l`, so `~/.zprofile` (or `~/.bash_profile`) runs inside it; Claude Code runs the user's
own hooks (`~/.claude/settings.json`), MCP servers and commands; a shim earlier on PATH runs in
place of a tool Claude calls. Each of those is a descendant and gets the token. Against same-user
code the boundary is the user's account, as it is for pi tabs.

**Revocation.** When the tab's process exits or the tab closes, the token is revoked and its open
connections are shut (`socket_forget_tab`); held messages are dropped. Closing the window
revokes nothing. The tokens of tabs the holder keeps are saved, MAC'd, in `tokens.json`, so a
core that adopts the tab after a restart or handover still knows them (PROTOCOL.md §2).

**Threats and what stops them:**

| Threat | Mitigation | Left over |
|---|---|---|
| Another program reads the token (`ps eww`, a log, a crash report) and connects | the process check: it is not below the tab's process | anything that runs below the tab's process may use it: what Claude runs (Bash commands, MCP servers, the user's hooks) is the same trust as Claude, which can run `deckhand` anyway; same-user code that plants itself there (login profile, Claude settings hooks, a PATH shim) is not stopped |
| Prompt injection from a web page or app makes Claude misuse its powers | the same server-side rules as pi tabs: own session only, no JS eval, refused password/card/OTP fields and iframes, uploads and downloads wait for the user's Allow, Take over/Stop; page text fenced and labelled untrusted | whatever a pi tab could be talked into in its own session's tabs |
| Claude (or something it runs) reaches other sessions, closes or types into tabs, changes settings, approves its own requests | `caller_may` and the per-command session checks, as for pi tabs; confirmations are the user's | — |
| A token outlives its tab | revoked on exit/close; a restart mints a new one | — |
| Reports forged for another tab (hijacking resume, clearing another session's comments, writing another tab's panels) | claude.* only for the token's own tab; ids checked (`claude_id_ok`) before they reach argv; a session id already in another project's history is refused (`"that Claude session belongs to another project"`), so its entry's folder and flags are never rewritten | — |
| Page text typed into Claude's prompt by Send now (`@path` could attach a file) | Send now types only a fixed line; the comments go as hook context, fenced and labelled data | — |
| Claude's todo and subagent text (untrusted: a page can put words in Claude's mouth) shown in Deckhand | Deckhand builds the rows itself (no tones, ids or rows from the token); text one line, control, bidi and invisible characters dropped, ≤ 140 bytes; at most 50 todos, 16 subagents, 8 launches per tab; only on the token's own tab, never on pi's tab or panels (`panel.set` is pi tabs' only); refused once the tab is not running; never saved or logged | a todo can still *say* something misleading, as Claude's own output can |
| Text from an agent becoming a command, a file attachment or a dialog answer | `claude_prompt` refuses text starting with `!`, `/`, `#` or `&` (shell, slash command, memory; `&` in case a newer Claude Code uses it), text with an `@file` mention (`@/`, `@~`, `@.` at a word's start) and text with control characters other than tab and newline; held text goes only as a bracketed paste; **Send now** only at an idle turn | a dialog that opens without any hook while the turn is idle |
| A tab's own agent posting usage numbers (`deckhand statusline`'s `claude.usage` with its tab's token) | accepted: the same trust as its hooks, which that token already sends (`claude.turn`, `claude.todos`…). It can only set its own account's row (percents clamped, reset times checked; a lower percent in the same window is ignored), and the next background check or another tab's numbers correct it. It cannot read anything with it: the answer is its own account's status line command, from settings files it can read itself | a row's numbers are display only: nothing acts on them |
| An agent's resume replaying the user's flags (a permission bypass, `--settings`, `--allowedTools`, `--mcp-config`, …) | only the user's own resume or restart (caller `ui`) replays a session's saved flags; anyone else's `claude_resume` or `claude_restart` (Atlas, control, scripts) starts claude with only `--plugin-dir`, Deckhand's own status line `--settings` (§6c: no permission, hook or tool setting in it) and `--resume <id>` (the history and the tab keep the flags for the user); an agent that opens or focuses a restored session, or brings it to the front any other way (a new tab in it, a file opened in it, closing the one before it), never starts its Claude tabs (they keep the user's flags and wait, `not_started`, for the user to show them) | by design, a restored tab (§4) starts with its own saved flags whoever shows its session first |
| A Claude tab claiming another session's id (a prompt-injected Claude reporting its pi session's id, so that the pi row resumes Claude with the user's flags; or a `/resume` to a conversation open elsewhere) | `claude.session` refuses an id that is a pi session's (listed, its file in the project, or an open session's) or that another tab runs (`"that id is another session's"`); `open_session` looks for the pi session's file before the Claude history; a history entry with a pi session's id (older data) is not a second row | — |
| pid reuse: the tab's process exits and its pid is reused by another program | the token is revoked when the process exits, before the pid is recorded again | the window between exit and Deckhand reaping it (milliseconds) |
| A user's own `deckhand` or `pi-desk` executable earlier on PATH shadows the plugin's `bin/deckhand` or `bin/pi-desk` | none (Claude Code appends plugin `bin/` to PATH) | it would get the token from the environment like any child; document, do not ship such a tool |
| The comment crops Claude reads | copies in `DECKHAND_SHOTS_DIR` (the user's data dir), created 0600, removed after a day | — |
| Same-user code that can read Claude's memory or ptrace it | none: out of scope (as for pi tabs) | — |

The error for a wrong process (vs `unknown token`) tells a caller holding a valid token that it
is valid; it learns nothing it can use from outside the tab.

## 4. Resume and restore

- **History.** `claude.session` (SessionStart, also after `/clear`, `/compact`, `--resume` and a
  fork) keeps Claude's session id with the tab and moves it to the front of `claude_history`
  (saved as `claude_sessions`, at most 100, with its folder, project and flags). Its title is the
  first submitted prompt's first line (≤ 80 characters), unless the user renamed it
  (`claude_rename`, **Rename…**: Deckhand's own title, §4b). Titles are never logged.
- **Rows.** Each entry is a row of its project's session list (`claude_rows`, `Session.claude`),
  with the pi sessions, marked **Claude**, sorted, filtered, pinned and hidden as they are. Its
  created date is its transcript file's when §4c found it, else its last use. A click sends
  `open_session` with its id: an open one is focused; a closed one resumes (`claude_resume`) in a
  new Claude-only session with `--resume <id>`, in the folder it ran in while that is still
  inside the project.
- **Flags on resume.** Only the user's own resume or restart (caller `ui`) replays the saved
  flags; anyone else's starts claude with only `--plugin-dir`, Deckhand's status line (§6c) and `--resume <id>` (§3).
- **Restore.** A Claude tab is saved with its id, folder and flags (PERSISTENCE.md) and comes back
  `not_started`. It starts with `--resume <id>` and its own saved flags when the user (or
  Deckhand at launch, or a test script) shows its session. An agent that brings the session to
  the front by any path (`focus_session`, `focus_tab`, `open_session`, `claude_resume`, a new tab
  or file in it, closing the session before it: `focus_session` always takes the caller) leaves
  it `not_started`, so the user's flags never start for an agent. Claude-only sessions (saved with
  `"agent": "claude"`) and Claude chats restore the same way. Without Claude Code installed, the tab does not start (§1). A tab the session holder
  kept running is adopted as it is, not restored (PERSISTENCE.md "Restore").
- **A dead tab.** When claude exits, the tab keeps its output under a bar, "Claude exited (code
  N) — its last output is below", with **Restart** (`claude_restart`): claude again in the same
  tab, `--resume <id>` (plain without one), a new token. Opening the session from its row, or the
  bell's entry, restarts it too; a dead Claude-only session's main tab restarts in place, never as
  a second session. Exit 127 ("Claude Code isn't installed (or not on your login PATH)"): Restart
  first looks for `claude` (`claude_installed`) and, still missing, says how to install it: no
  restart loop and no bell entry. Any other non-zero exit makes a "Claude exited" bell entry; exit
  0 (`/exit`) makes none. A process that closed its terminal without exiting is killed after 5 s,
  as for pi.
- **Restart with model…** (a failed exit other than 127; `claude_restart` `pick_model`): the same
  restart, then Deckhand pastes `/model` and Enter once under §5's rules
  (`claude_paste_message` with `slash`, which takes only that fixed text: agents' `claude_prompt`
  still refuses every `/`). Not ready within 30 s: a toast says to type `/model`. The user picks
  from what their Claude Code offers, and the model is never a flag an agent could pass.

## 4a. Hot reload and Claude Code updates

`src/core/claude_reload.odin` (the bars: `src/ui_claude_reload.odin`), parity with pi's hot reload
(PROTOCOL.md "Hot reload"):

- **Deckhand updates and kept tabs.** A Claude tab keeps the plugin, hooks and CLI it started
  with for its whole life: the session holder keeps it through ⌘Q, a core restart and an update,
  and its installed core copy stays while it runs. After an update the new plugin reaches it only
  when it restarts, and nothing restarts by itself: the plugin bar offers that **Restart** as for
  any other change to Deckhand's plugin. The plugin's files are watched in development builds
  (`DECKHAND_CLAUDE_PLUGIN`, `build/claude-code`).
- **What is watched.** Only what a running Claude Code reads at start (its docs, "When edits take
  effect"; skills, subagents and memory pages): `CLAUDE.md`/`CLAUDE.local.md`/`.claude/CLAUDE.md`
  in the tab's folder and above it and the config folder's `CLAUDE.md`; `rules/`, `output-styles/`,
  `commands/` (config folder and the cwd's `.claude/`); the cwd's `.mcp.json`; `agents/` and
  `skills/` folders appearing (Claude Code only watches those that existed at its start); Deckhand's
  plugin; and `enabledPlugins` in the config folder's `settings.json` and the cwd's
  `.claude/settings.json` and `settings.local.json` (`CLAUDE_RESTART_KEYS`: plugins load at start).
  The rest of the settings files, `keybindings.json` and skills/subagents in existing folders are
  applied live by Claude Code: no bar (`claude_file_class`: Live / Restart / Ignored). The config
  folder is `$CLAUDE_CONFIG_DIR` (as the children get it), else `~/.claude`. A stat poll every 2 s
  while a Claude tab runs; folders by their entries' names, times and sizes. The only file read is
  a settings file whose stamp changed, for `enabledPlugins` alone (a file that does not parse
  changes nothing).
- **Restart** (`claude_restart_changed`; `all`: every running Claude tab, changed or not, as pi's
  **Reload all pi tabs**; the palette's **Restart all Claude tabs** and the gear's row): idle tabs (hooks' turn idle, OSC 7501 not working or
  blocked, nothing typed or held, no subagent running) are stopped (hung up on, as a pi restart)
  and started again once the old process exited, through the dead tab's restart wait, with
  `--resume <session id>` and a new token; busy ones queue and go from the core's tick once idle.
  A subagent counts as running until its SubagentStop, however long it is silent (one long step
  looks the same as a lost stop). When every running subagent of a queued tab has reported nothing
  for `CLAUDE_AGENT_STALE` (2 h), its note says so ("a subagent silent for 2h 05m") and the bar
  offers **Restart anyway** (`claude_restart_anyway`: the user's, always confirmed) for that tab;
  nothing restarts it by itself, and the other queued tabs go without it.
  A tab without a Claude session id is never restarted (no `--resume`: it would lose the
  conversation). Always confirmed: Claude's background shells and monitors stop; the confirmation
  names those Claude's last turn reported (§6b; a Claude Code without them: none named). Only the
  user's restart replays the saved flags (§3), also for a queued one. The
  palette also has **Restart Claude tabs for changed settings** and **Restart Claude tabs on the
  new Claude Code** (the bars' Restart), and **Edit Claude settings (settings.json)**, **Edit
  global CLAUDE.md** and **Edit project Claude settings** (`.claude/settings.json`; pi's
  `edit_pi_*` parity; listed while the file is there).
- **Claude Code's version.** The `claude` a tab would start (children's PATH, `~/.local/bin`,
  `~/.claude/local`) and where it links to, by stat and readlink: `…/versions/<v>` (native),
  `Caskroom/claude-code/<v>` (Homebrew), `@anthropic-ai/claude-code/package.json` (npm, bun,
  mise's npm backend), `/nix/store/<hash>-claude-code-<v>/` (nix), `mise/installs/<…claude-code…>/<v>/`
  (mise), and a small `#!` wrapper or shim script's path to `node_modules/@anthropic-ai/claude-code`
  (pnpm's shim, nix's makeWrapper; that script and the package.json are the only files read),
  else the file's identity ("a new build": a mise shim, for one). **Never run** (`claude --version` would
  start Claude Code's own config and update checks). Each Claude tab records it when first seen
  running; another one on disk shows the update bar. Tests: `DECKHAND_CLAUDE_BIN`; none while
  `DECKHAND_CLAUDE_CMD` replaces claude.
- **Never touched** (`claude_credential`, also via `settings_credential` for the Settings page, the
  editor, Files and the reload watchers): `.credentials.json`, `.claude.json` and its backups
  anywhere, and everything in a Claude config folder except `settings.json`, `settings.local.json`,
  `CLAUDE.md`, `keybindings.json` and the folders `agents`, `skills`, `commands`, `output-styles`,
  `rules`, `hooks`, `themes`, `workflows` (so `projects/` transcripts, `history.jsonl`,
  `sessions/`, `file-history/`, caches, plugin data and whatever a newer Claude Code adds are
  refused); hard links to those files by inode. Config folders: `~/.claude` and
  `$CLAUDE_CONFIG_DIR` both (whichever one is in use; each also where it links to), and any other
  folder that directly holds a `.credentials.json` or `.claude.json` (another profile's; a user's
  home folder is not one). A config folder that is HOME or above it (by any name): the file names
  only. A relative `CLAUDE_CONFIG_DIR` is ignored (`~/.claude` is used and guarded).
- **Who**: an agent's (`control`, a script's) `claude_restart_changed` is always confirmed by the
  user, whatever its confirm policy, and stays the agent's after the user's Confirm (its own
  session's tabs left out, no saved flags). `claude_reload_later` is the user's;
  `claude_restart`'s `pick_model` is honored for the user only.
- **Settings page**: Claude Code's files under Harnesses & Accounts › Claude Code and This project (once
  the config folder exists; ui_settings_page.odin); Claude's settings JSON is saved only when valid (strict); a save of a
  restart-class file shows the Claude bar at once.
- **Plugins and MCP servers (user)** (`claude_lists.odin`): two read-only lists in the Claude Code
  card, per account. Plugins: the ids of `enabledPlugins` in `<config>/settings.json` with
  enabled/disabled (an entry that is not true or false is left out); `plugins/` stays unlisted.
  MCP servers: the names under the top-level `mcpServers` of the account file (`~/.claude.json`
  for `~/.claude`, else `<config>/.claude.json`) and each one's `type` when it is a short word
  (stdio when there is none and it has a `command`). Nothing else of that file is kept: no
  command, args, env, headers or URL, no project's servers, no account data; it stays a
  credential file for everything else (never listed, opened, watched or given to an agent), and
  it is read member by member (`json_members_raw`, its depth guard first), at most 64 MB. Both
  are read on a worker, at most every 2 s while the rows are built, and only again once a file's
  time, size or inode changed; the page is told when a list changed (`claude_lists_tick` in
  `settings_poll`). Names are shown without control characters, at most 100 bytes, 200 per list.
- **First run**: the notes folder may also be found in the config folder's `CLAUDE.md` (after
  pi's `AGENTS.md`; only the path is shown; the config folder itself never qualifies); step 3 says
  whether Claude Code is installed (`claude_installed`, never run).

## 4b. Rows and tabs at parity with pi's

`src/core/claude_rows.odin`. What a pi row and tab show, from what Claude Code's hooks report (never
its files):

- **Transcript path and model.** SessionStart's `transcript_path` and `model` go with
  `claude.session` and are kept in the history entry (saved: PERSISTENCE.md). The path is kept
  only when it is a `.jsonl` under an account's config folder's `projects/` (§1b): absolute, no `.` or `..` parts, and its real path (symlinks
  resolved; for a file not written yet, its folder's) still inside. Otherwise it is ignored. The
  first path kept for an id stays: a later report (another `projects/<slug>` or file) never
  repoints it. It is
  checked again, file and real path, each time Reveal or Copy path uses it, and on load. The model
  (letters, digits and `-_.:/@[]`, at most 100) also comes from `claude.model` (async
  PostModelSwitch: `/model`, or Claude Code's own switch).
- **Row actions.** A Claude row has pi's ⓘ and menu: **Copy session info** and **Send to Atlas**
  (`session_info`: a `claude-session` block with `id`, `agent`, `file`, `project`, `folder`,
  `title`, `used`, `model`, from Deckhand's record), **Reveal in Finder** and **Copy path**
  (`reveal`, `copy_path` with its id: the transcript, only while the checks above pass; not
  offered otherwise).
- **Model** in the tab's tooltip ("Claude Code · model …"), its session info and the snapshot.
- **Dots.** Stop's `last_assistant_message` ending with `?` → the question dot; StopFailure → the
  error dot (and the turn is over, so held text may go). The CLI looks at the message and sends
  only the flag. They show while the tab runs and OSC 7501 says nothing stronger (working,
  waiting, its own error). Every Stop decides anew (also a turn with no prompt: a background
  wake, `/loop`, after a compaction), so a statement clears an old question or error; the next
  prompt, a dialog, a new conversation (not a compaction) or a new process clears them too.
  Notification's `idle_prompt` (idle a while after the Stop) is sent flagged and leaves them.
- **Title.** The user's **Rename…** (`claude_rename`) marks the entry `named`; at the next
  SessionStart (resume, restart, restore) Deckhand answers `claude.session` with it and the hook
  prints it as `sessionTitle`, so Claude Code shows that name too. A title taken from the first
  prompt is not pushed. A `/rename` inside Claude Code has no hook: Deckhand's name stays its own.
- **Bell.** A Claude tab that exits with a code other than 0 and 127 makes a "Claude exited" entry
  (§4).
- **Worktrees and Changes.** A worktree row's **New session here** (its picker's **Claude Code**) starts a Claude-only
  session of the project in that checkout (`new_claude_session` with `cwd`: a listed checkout of
  the project's repository may be outside the project folder; it resumes there later). In a
  Claude-only session the Changes tab's button reads **Ask Claude to review** and sends the same
  fixed prompt with `claude_prompt` to its main tab (held until it is idle and nothing is typed).
- **Starting one.** There is no separate Claude session action or shortcut:
  **New session** and **New chat** offer the installed harnesses (`src/core/harness.odin`), and
  `deckhand --claude DIR` adds DIR and starts a Claude session there (the user's own:
  in front; without Claude Code, the toast says how to install it). If DIR cannot be added
  (Chats' folder, say) nothing starts, never in the project selected before; the same for a
  plain `deckhand DIR`'s chat.
- **Permission mode** (`src/core/claude_mode.odin`): a quiet word after the tab's title (and
  "· plan mode" in its tooltip, the browser's tab too) when it is not the default: **plan**,
  **accept edits**, **don't ask**; **auto**, **bypass** and any mode word Deckhand does not know
  in the warning colour; `Claude_Tab.permission_mode` on the state stream, `permission_mode` in
  the snapshot. From the hooks' `permission_mode` (`claude.session`, `claude.turn`: Shift+Tab's
  switch shows at the next prompt or turn's end; `default` clears it), else the start's flags
  (`--permission-mode`, `--dangerously-skip-permissions`, the defaults as they went); never
  guessed. A tab started with skip-permissions keeps **bypass** until its process starts again.
  The badge is information, not a security boundary: any process in the tab holds its token and
  can report a mode.

## 4c. Sessions found on disk

`src/core/claude_disk.odin`. Claude conversations run outside Deckhand are rows too. Deckhand reads
them **in its own process only**: no transcript path or content ever reaches an agent (the
snapshot's found rows have id, title, dates, account; `session_info`, `reveal` and `copy_path`
work only from Deckhand's own record, so a found row gives them nothing).

- **Where.** For the selected project and Chats, each account's `projects/<folder>/` where
  `<folder>` is Claude Code's own name for the working folder (from Claude Code 2.1.317's
  code, never by running it): every UTF-16 unit that is not an ASCII letter or digit becomes
  `-`; longer than 200: the first 200, `-`, and the base-36 absolute value of its 32-bit
  `h = h*31 + unit` hash. Also the real path's name, and `CLAUDE_CODE_PROJECT_DIR_NAME` (honoured
  as Claude does: only with `CLAUDE_CONFIG_DIR` set, 1–64 of `[A-Za-z0-9_-]`). Names are lossy, so
  a file counts only when the `cwd` it records is the project's folder; a name is **never turned
  back into a path**. Projects where only Claude ran come from the same `cwd` (the newest files of
  each folder, on the Rescan worker); never the home folder itself (`found_project`, shared with Codex's:
  a project added at `~` by hand is left as it is).
- **Rows.** Only `<uuid>.jsonl` files (never `agent-*` or side-chain ones); title: a
  `custom-title` or the first real prompt (meta, command and reminder lines skipped), else
  `ai-title` or `summary`; read from the first and last 64 KB only. A line is parsed only when it
  can still change something: in the tail, a title line; in the head, until the cwd, the side-chain
  flag and the first prompt are known, then only title lines. At most 256 KB a listing is read on
  the main thread (`CLAUDE_DISK_INLINE_BUDGET`: two transcripts), the rest on a worker (cached
  by size and date), which has the rows made again when it has drained, or every 250 ms while it
  drains (`FOUND_PUBLISH_EVERY`), never once per transcript. Sorted by the
  file's date; created from the file. Merged by id with Deckhand's record (one row each), under
  the MAX_SESSIONS cap. A line goes to the JSON
  parser only when it is at most 64 KB and nested at most 64 deep (the parser recurses). The
  title cache drops its oldest entries when full.
- **Projects where only Claude ran** read each folder's newest transcripts' first 8 KB for the
  `cwd` (cached by path, size and date), on the Rescan worker; the launch's first scan reads no
  transcript, nor does restoring the saved workspace (a Rescan follows once the saved accounts
  are back; it drops a saved Claude-only folder no account has transcripts for any more). A
  line is parsed as strict JSON (JSON5's single quotes would hide brackets from the depth
  check). No project, main folder or chats folder may be inside another account's folder.
- **Resume** runs `claude --resume <absolute transcript path>` under the row's account, in a
  Claude-only session; a record whose transcript is gone (by stat: its reported file, else its
  id in its account's folder for the folder it ran in or the project's; a non-ASCII or long name
  never decides) shows greyed, "transcript gone". A recorded session stays in its account:
  `new_claude_tab` with `resume` refuses another `account`.
  **Rescan sessions** covers Claude too.

## 5. Text from agents never lands in a half-typed prompt

`send_text` from `control` into a Claude tab is refused. `claude_prompt` holds the text (at most 8,
64 KB each) and `claude_tick` delivers the first one when `claude_ready` says so:

- the tab is running;
- its **turn** is `idle`: the hooks report `idle` at SessionStart and Stop, `working` at
  UserPromptSubmit (and when Deckhand delivers a text), `waiting` at a permission, question or
  elicitation Notification (`idle_prompt` reports `idle`); `unknown` until the first hook (a
  tab without hooks never receives held text unless the user presses **Send now**);
- Claude's input has **bracketed paste** on (mode 2004, which its prompt turns on): without it a
  newline would send each line as a message and the Enter could answer a startup dialog;
- **nothing typed**: Deckhand marks the tab "typed" when a key that types or edits text, a paste or
  IME text reaches its terminal (not Enter, Esc or ⌘ shortcuts), and clears it when
  UserPromptSubmit reports the user's message went. Text typed and then deleted by hand still
  counts as typed until the next submit: the safe side.

Delivery is a bracketed paste, then Enter 80 ms later; the turn becomes `working` so only one goes
per turn. The user's bar over the tab says who waits and why, with a one-line preview of the
text (control characters shown as spaces, at most 48 bytes), **Drop** and **Send now**. Send now
goes into whatever is typed, and only at an idle turn: refused while Claude works (`"Claude is
busy: wait for its turn to end"`; a permission dialog can be up before its hook reports it),
while it is starting or waiting in a dialog (`"… : answer Claude first"`: its Enter would pick the
dialog's highlighted answer), and without bracketed paste. The preview drops bidi controls and
invisible characters (U+200B–200F, U+202A–202E, U+2066–2069, U+FEFF). `claude_prompt` refuses
text whose first non-blank character is `!`, `/`, `#` or `&` (Claude Code reads the first three
as a shell command, a slash command and a memory) and text with control characters other than tab
and newline (escapes, CR, DEL); and text with an `@file` mention (a word starting `@/`, `@~` or `@.`), which
Claude Code would turn into an attached file.

**Program status.** When Claude Code reports OSC 7501 program status (PROTOCOL.md §5), a held
text and the bar's **Send now** also need it not working and not blocked: `claude_ready` and Send
now require idle per both the hooks' turn and `tab_status_view`, so when they disagree nothing
goes in (never into a dialog). Once OSC 7501 is seen in a tab's process, the tab's status dot,
the unseen dot after a finished turn and the attention sort come from it alone, as for any
terminal tab. Until then (an older Claude Code, §5a) they come from the hooks' turn.

## 5a. Any setup: older Claude Code, hooks that do not run

`src/core/claude_status.odin` (bars: `src/ui_claude.odin`).

- **Dots from the hooks.** OSC 7501 needs Claude Code 2.1.295 or later. Until a tab's process has
  reported it (`tab.prog`), its dot comes from the hooks' turn (`claude_status_dot`): working →
  working, waiting → waiting; a turn that ends (Stop or StopFailure, not `idle_prompt`) while the
  user looks elsewhere leaves the unseen dot and a bell entry (`claude_status_turn`), as OSC
  7501's done does; the next prompt clears it. The tooltip names "Claude Code hooks" as the
  source; the snapshot's `agent_status.source` is `none`.
- **Background work never changes the dot** (both paths, one rule): a turn that ends with a dev
  server still running is a finished turn: its question or error dot shows, the unseen dot and
  the bell entry come as for any end of turn. What runs is in the Background panel (§6b), the
  restart confirmation and a wait's result; as pi's blockers, which feed only pi's reload
  confirmation.
- **Hooks not running.** Every feed is a hook, so `disableAllHooks` (any settings file; also turns
  the status line off), a managed `allowManagedHooksOnly` (only managed and force-enabled plugins'
  hooks run: a `--plugin-dir` plugin's do not) or a plugin that fails to load leave the tab with no
  session id (a new one is not saved, no resume, no row), no comments, no held texts, empty
  panels. When a full tab has had no turn report in this run (SessionStart's hook always sends
  one, also when Deckhand refuses its session id; a restored tab's saved id does not count) 20 s
  (`CLAUDE_HOOKS_GRACE`) after its prompt came up (bracketed paste on, or OSC 7501 other than
  blocked), a bar over it names these causes, with **Show settings** (the Settings page: Harnesses &
  Accounts) and **Dismiss** (for this run of the tab); a redraw is scheduled when it becomes
  due. A startup dialog (folder trust, login) may have bracketed paste on too, and hooks run only
  after it: Deckhand cannot tell the two apart from outside, so the bar waits the grace and also
  says to answer such a dialog first. The snapshot says `"hooks":"silent"`.
  `strictPluginOnlyCustomization` does not stop plugin hooks (settings-reference).
- **Minimum version.** The version the tab started with (§4a, where `claude` links to; never
  run). Below `CLAUDE_MIN_VERSION` (2.1.295: OSC 7501 and `onFailure`), a bar says what is
  missing, with **Copy update command** (`claude update`; `brew upgrade --cask claude-code` for a
  Homebrew cask; `bun add -g …` and `pnpm add -g …` for bun and pnpm installs;
  `npm install -g @anthropic-ai/claude-code@latest` for npm) and **Dismiss** (for
  that version; saved in `<data>/claude-hints.json`, so it stays hidden after a relaunch). An unknown layout ("a new build", a mise shim) gets no hint; a nix or mise install shows its version and no command to copy: the bar says to update it with the package manager that installed it (nix, mise), as `claude update` cannot replace a managed install. The snapshot
  says `claude_version_old`. With hooks not running too, the hooks bar names the old version
  among the causes.
- **API-key, Bedrock, Vertex.** Nothing here depends on the account or provider: hooks and the
  version by stat work the same.

**Waiting until Claude is idle** (`claude_wait_idle`, `src/core/claude_wait.odin`; PROTOCOL.md): the
same signals (hooks idle, OSC 7501 not working or blocked), nothing held, nobody typing, for
300 ms; it ends with `tab_gone` when Claude exits or restarts in the tab, and with `dropped` when
the user drops the held text it names (`prompt_id`). Waits and held texts are driven by the
core's timer, so they go on with the window hidden or closed. A wait in flight when the core
hands over to another (an update) is lost: its caller sees the connection close. Two known limits:

- **Another plugin's Stop hook can block the stop** (`decision: "block"`): Claude goes on working
  after our Stop hook already said idle. With OSC 7501 the tab still reads working and the wait
  goes on; a Claude Code that reports no OSC 7501 status looks idle, and the wait can end early.
- **An interrupt (Esc) runs no Stop hook**: the turn stays `working` until the next prompt, so a
  wait times out (and held texts wait) even though Claude is idle. The user's next message, or
  OSC 7501 idle plus a new turn, puts it right.

## 6. Comments

A session's pending comments go with the user's next message to whichever agent takes them
first: its pi (`pi.attach`) or a Claude tab of the session. For Claude, UserPromptSubmit calls
`claude.comments` (whole comments only, as many as fit in 9,500 characters; the rest stay for
the next message), prints them as `additionalContext` (the same note and fence as for pi; images
as file paths) and then calls `claude.attached`, which clears those comments (an edited one stays)
and tells pi's bridge `pi.attach_clear`. A hook that fails before `claude.attached` leaves them
pending: they go with the next message instead.

**Send now** on the comment strip goes to the session's active agent tab: the active tab when it
is a running Claude tab, else pi (with no Claude tab, or a dead one, it goes to pi). Into Claude, Send now types only a fixed line, "Here are my comments.", never comment
or page text (Claude Code may read `@path` in a message as a file to attach), and the
UserPromptSubmit hook adds the comments as that message's context, exactly as for a message the
user types (whole comments, crops as file paths; cleared by `claude.attached`, so once). The line
is pasted with bracketed paste and Enter under §5's rules, stricter than the held bar's Send now:
only when the turn is idle per the hooks **and** OSC 7501, the input takes bracketed paste and
**nothing is typed** (it never joins a half-typed prompt); otherwise the strip's Send now is
disabled and its tooltip (and the command's refusal) says why. If Claude's hooks do not run, the
comments stay pending for the next message. If the session's pi or another of its Claude tabs takes the comments
first (a message sent there in between), the fixed line reaches Claude with nothing attached.
Send now for one tab's comments only (the close prompt's **Send and close**) goes by pi's path:
Claude's hook takes all of the session's comments. In a Claude-only session (no pi) it goes to
the main Claude tab by the rules above, and so takes all of the session's comments with that
message; the tab closes at once and the comments stay pending until the hook takes them.

## 6a. Todos and subagents in the right column

While a Claude tab (or standalone Antigravity tab) is the active tab, the right column shows
**its** panels, in the same look as pi's: structured clickable **Subagent cards** (title,
redacted task summary, **Running** / **Done** badge, live elapsed time, model/tool/todo chips,
and indented live todo rows under running subagents) and **Todos**
(`Todos 1/3`, `✓` done, `▸` in progress with its active form, `○` pending). On pi's tab (or any
other) the column shows pi's panels; a Claude tab with nothing yet shows "Nothing
running · Todos and subagents from Claude".

- **Where they come from**: the plugin's async hooks (§2): TodoWrite's list (`claude.todos`, the
  main conversation's only), the Task tools one task at a time (`claude.task`: TaskCreated,
  TaskUpdate, TaskCompleted; Claude Code uses these or TodoWrite, depending on the model and
  `CLAUDE_CODE_ENABLE_TASKS`), and subagents (`claude.subagent`: the Agent tool's PreToolUse gives
  type, description, and optional `model`; SubagentStart/SubagentStop give the agent's id and
  optional local `transcript_path`; never `args.Prompt` or a subagent's result). Clicking a card
  with a reported local transcript path dispatches `panel.action` (local Mac user only) to open a
  `memory_redact`-sanitized excerpt in a tab (strictly excluding credential paths and cleaning up
  temporary excerpt files on tab close).
- **Untrusted, bounded**: §3's table. Deckhand builds the structured `Panel_Row` cards itself; the
  CLI also cuts what it sends (100 todos, 200 bytes each).
- **Out of order**: async hooks can arrive in any order. Each report carries `seq` (the hook's
  start, monotonic ns): an older list or task change never overwrites a newer one; a subagent's
  launch and start pair by type either way round; a stop before its start stays done.
- **Subagents at work**: Deckhand times each from its SubagentStart to its SubagentStop and shows
  its current tool (`claude.subagent tool`: PreToolUse inside it carries `agent_id`, hooks docs
  "common input fields") and, once done, how many tool calls it made: `● Explore · 1m 05s ·
  Grep`, `✓ Explore · 2m 03s · 14 tools` (times under a second are left out; redrawn once a
  second while one runs, `claude_panels_tick`, but not for one silent 2 h: a lost SubagentStop). A TodoWrite inside a subagent is its own list
  (`claude.todos` with `agent_id`), shown under it (`Todos 1/3`, its items while it runs). The
  Task tools are one shared list (the main Todos panel). A report for a subagent Deckhand does
  not know yet (async order, an in-process teammate) is dropped.
- **Lifetime**: finished subagents go at the user's next message; everything goes with a new
  process (Restart, restore), a new conversation (`/clear`, a resume or fork; a compaction keeps
  them) and the tab's exit. Not saved.

## 6b. Background work

Claude Code's Stop and SubagentStop hooks carry `background_tasks` (id, type such as `shell`,
`subagent`, `monitor`, `workflow`; status, description, command for shells) and `session_crons`
(CronCreate, ScheduleWakeup, `/loop`: schedule, recurring, prompt), "so hooks can distinguish
'session is done' from 'session is paused waiting for background work'" (hooks docs, "Stop
input"; SubagentStop's are the parent session's). The plugin sends them as `claude.background
snapshot` before the turn's idle, and a background Bash's launch at once (`bash-bg`: PostToolUse,
`tool_response.backgroundTaskId`). Deckhand:

- shows them in a **Background** panel (between Subagents and Todos): `● shell · Start the dev
  server`, `✓ …` once a newer snapshot no longer lists it (until the user's next message),
  `⏲ */5 * * * * · repeats` with its prompt, "As of Claude's last turn" and "Deckhand can't stop
  these: ask Claude". A subagent's task is left to the Subagents panel. A task that ends between
  turns shows running until Claude's next Stop.
- **counts** only what a snapshot reports running (statuses `running`, `pending`, `in_progress`,
  `queued`, `starting`; any other is over) and one-shot wakeups; recurring crons never. A launch
  alone is shown but never counted, and a Stop that comes without a snapshot (an older Claude
  Code, which sends `backgroundTaskId` but no `background_tasks`; or a lost one) ends the
  launches still unconfirmed. A snapshot's task pairs with a launch by id, or for a shell by one
  id being the other's prefix or suffix (the two ids are documented separately). At most 16 kept;
  a running one is never pushed out (past 16 they are counted, "+N more running").
- **blocks nothing** (as pi's blockers, which feed only pi's reload confirmation): no dot change
  (§5a), and `claude_wait_idle` ends at the idle turn with `data.background: [{kind, label}]` and
  `data.background_count`. The restart confirmation names them (`claude_restart_changed`).
- **cannot stop them**: there is no documented way to stop one of Claude's tasks from outside
  (only Claude's own tools, or ending the process). Display only.
- text: Claude's, untrusted: one line, cleaned, bounded (§3). Names that leave the panel (a wait's
  result, the confirmation: both are broadcast and logged) are the description or `<kind>
  #<id>`, never the command. The panel (and the snapshot's panel rows) shows a shell's command
  only when it has no description, with secret-looking parts masked (`claude_mask_secrets`:
  `NAME=…` when the name says TOKEN, KEY, SECRET, PASSWORD, PASSWD or AUTH; the value after
  `--token`, `--password`, `--api-key`; an `Authorization:` header's value). A heuristic, as pi's
  shell panel shows its commands. The command log has ids and counts only.
- An older Claude Code sends no arrays: nothing is shown or counted.

## 6c. Usage: the status line and the background check

The USAGE section (GUIDE "Usage"; `src/core/usage.odin`, `src/core/usage_claude.odin`) has a row
per Claude Code config folder (`claude:<dir>`, never merged by identity). Its numbers come two
ways, each with its own switch (`set_claude_usage`, both on by default).

**The status line.** Claude Code gives a status line command (settings `statusLine`, `type:
"command"`) a JSON on stdin at each footer update, with `rate_limits.five_hour` and `seven_day`
(`used_percentage`, `resets_at` in Unix seconds) for a subscriber after the first answer, and a
gateway's `spend_limit`; it runs the command through `/bin/sh -c`, trims its output and drops blank
lines (Claude Code 2.1.332). There is no status line text without a command.

- **Injection.** With the switch on, `claude_start` puts `--settings '{"statusLine":{"type":
  "command","command":"'<deckhand-cli>' statusline",…}}'` right after `--plugin-dir` at every
  start (new tab, resume, restore, Restart, an agent's resume), copying the user's own status
  line's `padding`, `refreshInterval` and `hideVimModeIndicator` (Claude Code applies those, not
  the command). It is never saved into the tab's flags or the history. The user's flags: an
  inline `--settings JSON` (or `--settings=JSON`), the last one, gets our `statusLine` member
  added to its text instead (one `--settings`, theirs merged); a `--settings` file, JSON that is
  not an object, or one that sets `statusLine` leaves the tab unwrapped (*a tab's own
  --settings*). Not added either when managed settings (`/Library/Application
  Support/ClaudeCode/managed-settings.json` and `managed-settings.d/*.json`) set `statusLine` or
  `allowManagedHooksOnly` (*managed status line*: Claude Code's merge puts policy first), or when
  `disableAllHooks` is on in managed settings, the flag, the project's local or shared settings or
  the account's, the first of those that says (*status line off (disableAllHooks)*). The tab's
  last `--setting-sources` (or `=`; a comma-separated list of `user`, `project`, `local`) leaves
  out the files it does not name, here and for the user's status line; a value Claude Code would
  refuse leaves the tab unwrapped (*a tab's --setting-sources could not be read*). A restricted
  session (`--restricted` in the tab's flags or the Default flags line, or `CLAUDE_CODE_RESTRICTED`
  1, true, yes or on in the environment a tab gets) reads none of the three, as Claude Code
  2.1.332 does: no status line of the user's and an empty fallback. A tab a restarted core finds
  gets the sources of its saved flags with the Default flags line as they are now, never more than
  its saved flags alone allow. MDM profiles and
  server-managed settings are not seen: a status line set there wins silently, and the row gets
  no live numbers. A change of those settings after the tab started is not seen until it
  restarts.
- **`deckhand statusline`** (`tools/deckhand-cli/statusline.odin`) reads stdin, sends
  `claude.usage` with the numbers only (never the transcript path, cwd, session name, model or
  cost), and the core answers with the user's own status line command for the tab's account and
  folder (claude_start's: its own folder while it is one, else its session's; also for a tab a
  restarted core finds running): `statusLine` deep-merged from the account's `settings.json`,
  the project's `.claude/settings.json`, then `.claude/settings.local.json`, each key over the
  one before, within its `--setting-sources` (regular files of at most 1 MB, opened non-blocking
  and checked with `fstat` once open, so a FIFO is never waited on; Deckhand's own command,
  exactly `'<this CLI>' statusline`, is skipped). The CLI runs it with `/bin/sh -c`, the same
  stdin and default signal dispositions (SIGPIPE reset in the child) and copies its stdout byte
  for byte, with its exit status (`DECKHAND_STATUSLINE_DEPTH` set, so a copy of ours in the user's
  settings prints nothing rather than run itself). It waits at most 1.5 s in all (0.7 s to
  connect, 0.8 s for the answer). When Deckhand does not answer (a core restart or handover, a
  slow answer, the account removed) it runs `DECKHAND_STATUSLINE_USER`, the user's command as
  resolved at the tab's start, which `claude_start` sets in a wrapped tab's environment (each
  start resolves it again; always set, empty when there is none). It and
  `DECKHAND_STATUSLINE_DEPTH` are Deckhand's names (`DESK_SET_ENV`): never inherited by a tab
  (a Deckhand started from a Claude tab) nor taken from the login shell. That trusts nothing new: it is the user's own settings' command,
  which Claude Code would run itself, and it reaches only processes of that tab, whose agent can
  read those settings anyway. Deckhand answering "none" (`{}`) wins over it. Outside a Deckhand
  tab with neither, it prints nothing and exits 0.
- **The core** (`usage_claude_report_apply`): only the tab's own token (`claude_command_tab`),
  only a Claude Code tab with a configured account; percents clamped, unknown -1, reset times
  checked. A report the same as that tab's last one changes nothing, `read_at` included (Claude
  Code re-sends at each redraw and `refreshInterval`), so an idle tab never keeps the background
  check from falling due; a tab's new numbers replace the account's main windows (`via:
  status_line`), but within one window (its length and its reset time within 60 s) a percent
  never goes down, so one tab's older numbers (an idle one, another tab of the account) never hide
  newer ones from another tab or a background read. A background read's model windows stay.
  `claude.usage` is never an event and is logged as numbers.

**The background check.** With its switch on, while the section is seen, every 5 minutes for an
account whose live numbers are older than that (Refresh usage: now), one account at a time, the
core runs `claude --print --input-format stream-json --output-format stream-json --verbose
--no-session-persistence --settings '{"disableAllHooks":true}' --strict-mcp-config --mcp-config
'{"mcpServers":{}}'` (the last two left out when `managed-mcp.json` exists: Claude Code refuses
them then) through the user's login shell as a tab finds claude, with the account's
`CLAUDE_CONFIG_DIR`, `ENABLE_CLAUDEAI_MCP_SERVERS=false`, the IDE link off, `DISABLE_AUTOUPDATER=1`
and `CLAUDE_CODE_DISABLE_OFFICIAL_MARKETPLACE_AUTOINSTALL=1` (no update or marketplace install
from a read; background plugin refresh is opt-in in 2.1.332, `CLAUDE_CODE_ENABLE_BACKGROUND_PLUGIN_REFRESH`,
so it stays off; whether a configured marketplace's own auto-update can run at a print-mode start
is not clear from the binary); from `/`, its
stderr to /dev/null, its own process group, 30 s, 256 KB of output at most, then SIGTERM and
SIGKILL to the group (the exchange is Codex's, `usage_exchange`). It writes the Agent SDK's
control requests, never a user message: `{"type":"control_request","request_id":"deckhand-usage-1",
"request":{"subtype":"initialize"}}`, then `get_usage` with `skip_behaviors: true` (no local
transcript scan); each answer is a `control_response` with that `request_id`. `initialize`'s
`account` tells an API key, Bedrock, Vertex or another provider (*no plan limits*) and a missing
sign-in; `get_usage` (`rate_limits_available`, `rate_limits.five_hour`, `seven_day`,
`seven_day_opus`, `seven_day_sonnet`, `seven_day_oauth_apps`, `model_scoped[]`, `extra_usage`:
`utilization` 0–100 and ISO 8601 `resets_at`) gives the windows. In Claude Code 2.1.332 it is
described as "plan rate-limit utilization windows from the claude.ai usage endpoint" (OAuth
`/api/oauth/usage`), not a model call; with no prompt sent, no Messages request is made. Not
measured on the wire: Claude Code's own start-up requests (feature flags, its profile) still
happen, as when a tab starts. A background read that began before the last live numbers keeps
their main windows.

## 7. Tests

- **Unit:** `src/claude_test.odin` (flags, ids, who may send what, held prompts, comments, save
  and restore), `src/claude_extras_test.odin` (the dead tab, 127, flags only for the user, the
  panels, Send now), `src/claude_sessions_test.odin` (Claude-only sessions and rows),
  `src/core/claude_review_test.odin` (ids a tab may not claim, agents and restored tabs),
  `src/claude_chats_test.odin` (§1a: chats start as full agents; an older read-only file loads),
  `src/claude_rows_test.odin` (§4b), `src/claude_feeds_test.odin` (§5a, §6a, §6b),
  `src/reload_test.odin` `claude_*` (§4a), `src/settings_files_test.odin`
  `settings_files_claude_*`, `src/dead_tab_test.odin` `claude_restart_with_model`,
  `src/socket_test.odin` `socket_claude_token_scope` (the process check, scope, revocation), and
  `tools/deckhand-cli/cli_test.odin` (the CLI and its hooks, `statusline_*`),
  `src/core/usage_claude_test.odin` (§6c).
- **Scenes** (with the fake claude, `tests/scripts/fake-claude.py`, and a stand-in `claude` in the
  fake HOME's `~/.local/bin`, never run): `claude.sh` (tab, hooks, CLI, held prompts, comments,
  panels, resume, Restart, restore), `claude-runtime.sh` (§4a bars), `claude-sessions.sh`,
  `claude-feeds.sh`, `usage-claude.sh` (§6c: the status line through the fake, and its print
  mode's `initialize` and `get_usage`).
- Never a real `claude`, and never the user's `~/.claude`: the test binary drops an inherited
  `CLAUDE_CONFIG_DIR` before any test, and the scene scripts unset it.

## 8. Not yet

- Secret redaction of tool output for Claude (pi's bundled guardrails redact; a sync PostToolUse
  `updatedToolOutput` hook could): not built.
- **Continue this conversation on <machine>** is pi only: a Claude Code conversation cannot be
  moved to another machine yet ([#115](https://github.com/McFalljb/deckhand/issues/115)).
- A Claude-only session whose claude exits before SessionStart reported an id is not saved
  ([#146](https://github.com/McFalljb/deckhand/issues/146)).

## 9. Antigravity tabs

An Antigravity tab ([GUIDE.md](GUIDE.md#antigravity-tabs), `src/core/agy.odin`) is a Claude tab
record with harness `.Agy`: Google's `agy` CLI in the tab, in the chosen Antigravity account's
profile (`--gemini_dir <profile> --app_data_dir antigravity-acp`, shared with pi's Antigravity
extension, `agy_accounts.odin`; falls back to agy's default folder with a note if an `agy` rejects
those flags). Non-keyring accounts run with `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1`, matching pi's
keyring rule. Deckhand adds no permission flag, settings override, or MCP server, and never turns
off agy's self-update. For Deckhand-managed profiles (never `~/.gemini/` or user `.Found`/`.Added`
folders), Deckhand links two managed plugins under `<profile>/config/plugins/`: `deckhand-skills`
(shared skills + `SessionStart`, `PostToolUse`, `SubagentStart`, and `SubagentStop` hooks, passing
`DECKHAND_CLI`/`DECKHAND_SOCKET`/`DECKHAND_CLAUDE_TOKEN` so hooks feed memory, skill usage, and
structured right-sidebar Subagent cards with redacted non-credential transcript open, never sending
`args.Prompt`) and an atomic `deckhand-subagents` symlink to `<export_root>/agy-subagents/<sha16>/`
for global, non-project-restricted managed subagents (unlinked when zero agents apply; project
agents are omitted because an Antigravity profile is shared across tabs).
Status is agy's own OSC 7501: agy asks `ESC]7501;?` (BEL) and reports only once answered, as
`app=antigravity`, with no `id=`. Its start-up `blocked:kind=auth` is held back for 3 s
(`AGY_AUTH_DEBOUNCE`): an idle in that time replaces it unseen; still the latest then, it shows as
waiting. Nothing is typed into it but the user's own drop (as on a Codex tab, while agy's OSC 7501
says idle or done). The checklist has a separate `Harness.Agy` row (`"agy"`, **Antigravity tabs**)
reusing `agy_detect` and `agy_install`, while `"antigravity"` stays pi's item.

What was learned from agy 1.5.18 (one spike, a throwaway profile) that later steps rely on:

- `--gemini_dir` and `--app_data_dir` hold for the whole run; `agy --app_data_dir X help` is a
  check that writes nothing (an unknown flag exits 2). `<gemini_dir>/config/` (plugins among it) is
  shared by every app-data folder; `~/Library/Application Support/Antigravity/credential-user-scope`
  is shared by every profile.
- agy's status line (`--settings` `statusLine`) runs on every UI change with the full environment.
  Its JSON has `conversation_id` (empty before the first prompt), the model, quotas, the plan tier
  and **the signed-in user's email**. The rule for any step that reads it, or anything else agy
  reports: **drop the email and every account identifier before anything is stored, logged or
  sent on the wire** (the window, a hub, a paired browser, events); only the conversation id and
  the fields a feature needs are kept.
- Plugins (`plugin.json`, `hooks.json`, `mcp_config.json` under `<gemini_dir>/config/plugins/<name>`)
  load without a trust prompt; hooks run with the plugin folder as cwd and the inherited
  environment plus `PLUGIN_ROOT` and `PLUGIN_DATA`, with camelCase payloads (`conversationId`).
  SessionStart fires at the first prompt, not on a resume. **A PreToolUse hook must answer
  `{"decision":"ask"}` to leave the decision to agy's own prompt: `{}` blocks the tool.** agy asks
  before each MCP tool call.

The steps after this one:

1. **Conversation ids, rows and resume** (step 4), from `<gemini_dir>/antigravity-acp/
   conversation_summaries.db` with the vendored SQLite (`src/sqlite`), its `conversation_summaries`
   table only, never a conversation's own database or `brain/`. Open it `mode=ro` first, which
   reads agy's `-wal` through its `-shm` while agy runs, so a new conversation shows at once;
   `immutable=1` (what `src/sqlite` does today) only as the fallback when there is no `-shm` (agy
   not running). To check before building it: that a read-only connection never blocks agy (no
   lock held past a short read, `busy_timeout` 0 on our side, no checkpoint by us), and what a
   read during agy's checkpoint returns. The tab's id: the newest row whose `workspace_uris` hold
   the tab's folder and whose time is after the tab's start (or the status line, under the rule
   above). Then `--conversation <id>` on Restart, restore and Resume; Agy-only sessions saved.
2. **The plugin** (hooks and MCP tools): Deckhand's tools for agy, the rules above.
