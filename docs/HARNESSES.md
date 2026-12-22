# Harnesses: setup, accounts and integrations

A harness is the command-line agent that runs in a tab. Open **Settings → Harnesses**
to check what’s installed, then choose a harness. Install only the ones you use. You’ll
need **pi** for [Atlas and agent jobs](ATLAS.md), even if you usually work in another tab.

| Choose | Integration minimum | Where to sign in |
|---|---|---|
| [pi](#3-the-pi-integration) | 1.4.0 | `/login` in a pi tab. For [Antigravity through pi](#3a-antigravity-in-pi-tabs-preview), use `/antigravity`. |
| [Claude Code](CLAUDE-TABS.md) | 2.1.295 | Select a Claude config folder, then **Sign in…**. [Accounts](CLAUDE-TABS.md#1b-accounts) |
| [Codex](CODEX.md) | 0.163.0 | Select a Codex home, then **Sign in…**. [Accounts](CODEX.md#6a-accounts) |
| [Antigravity](GUIDE.md#antigravity-tabs) | agy 1.5.1; 1.5.25 recommended | Choose a profile and follow **Sign in…**. [Profile and Keychain rules](#profiles-and-sign-in) |
| [Copilot](GUIDE.md#copilot-tabs) | 1.0.119 | Sign in inside the Copilot tab. |

### Set up a tab

1. **Check the installer.** Review the command before choosing **Install** or **Update**.
   If Deckhand offers **Copy** instead, run it yourself if you trust it. Recommended pi
   packages are optional. [How detection works](#6-the-harness-manifest) · [Update commands](#7-install-and-update)
2. **Choose an account on the Mac.** For Claude Code, Codex or Antigravity, open
   **Add account → Choose a folder…** or **Type a folder path…**. For Antigravity you
   can also choose **New profile…**. Adding a folder does **not** sign you in. To launch a
   sign-in tab, use a local session (not Files only) or select a local project.
3. **Pick a default.** In the account’s **…** menu choose **Set as default**. Look for
   **Used for new tabs**, not an account named “Default”. **Remove…** leaves a folder you
   added in place; switch any projects using it first. Removing a managed Antigravity
   profile via `/antigravity remove` is different: it can delete its history (§3a).
4. **Override just one project** in **Project settings → Harnesses**. Account, model,
   thinking and launch options are separate choices. For accounts, a project choice wins
   over the global default, then the last account used. **Harness** leaves the choice to
   the CLI or shell. Project launch options replace the global options; bypassing permission
   prompts requires approval on your Mac. **Use default** clears an override.
5. Start a **New session** or open a new tab. Changes to defaults don’t switch a running
   tab. If a project account is unavailable, choose another account or clear the override.
   For a remote project, [check the other machine](#other-machines), not this Mac’s setup.

### Choose instructions and tools

- **Settings → Instructions** manages shared `AGENTS.md` and per-harness overrides.
- **Settings → Tool library** manages **Skills**, **Crew** (subagent profiles), prompts,
  extensions and other tools. Pick a tool and edit **Where it applies** to change several
  projects. Changing the library default asks first and can affect future projects.
- For one project, open **Tools** or **Project settings → Instructions & tools**. Use
  **Add from library…** or **… → Use library default**. Project choices apply to new pi,
  Claude Code, Codex and Copilot sessions and to jobs running in that project’s folder.
  Standalone Antigravity shares library defaults across projects. [Assign tools](GUIDE.md#assign-tools)
- pi loads project Crew profiles only for trusted projects. For [skills](GUIDE.md#skills),
  inspect changed sibling files before **Trust changed files…**. **Verify** previews the
  checks. **Run checks** executes them as you, not in a sandbox.
- A tool being available is not permission to change it. Review delegated changes under
  **Settings → Safety → Agent Access** and pending requests in [Atlas → Inbox](ATLAS.md#6a-memory-and-customizations).

### Integration reference

[pi loading](#2-pi-loading-from-a-path) · [Extensions](#3-the-pi-integration) ·
[Antigravity in pi](#3a-antigravity-in-pi-tabs-preview) · [Conflicts](#4-overlap-how-deckhand-steps-back) ·
[Claude Code](#5-claude-code---plugin-dir) · [Codex](#5a-codex-hooks-per-run) ·
[Standalone Antigravity and Copilot](#5b-standalone-antigravity-and-copilot) ·
[Manifest](#6-the-harness-manifest) · [Install rules](#6a-harness-rule-overlays) ·
[Shared context](#6b-cross-harness-atlas-integration) · [Verification limits](#9-not-verified-without-a-real-pi)

**Where the integrations live.** In the app bundle: `Contents/Resources/pi` and
`Contents/Resources/claude-code` in `Deckhand.app`, and `Contents/Resources/integrations/{pi,claude-code}`
in the nested `Deckhand Core.app`. Codex's hooks and MCP server are the bundled CLI, by its
absolute path ([CLAUDE-TABS.md](CLAUDE-TABS.md) §1, "Plugin and CLI paths"). The core uses its own copy. A separate core runs from its
installed copy under `<data>/core/<version>-<sha12>/`. pi tabs get the integration through the
link `<data>/core/current/…` when that points at the running core's version (below, *Loading*), so
an update needs only their `/reload`. An old version is removed once the next installed core has
adopted the tabs and nothing uses it: no process names it in its command line (a holder, a core, a
Claude tab's status line, a Codex tab's hooks) and no running pi tab loads the integration from
its own folder (`src/core/core_versions.odin`).

## 1. Origin: pi-kit

The original pi bridge, panels, desk and browser tools and several optional extensions
came from [pi-kit](https://github.com/McFalljb/pi-kit). The table in §3 records their origins;
the bundled code lives in `integrations/pi`. Claude Code’s plugin is Deckhand’s own.

## 2. pi: loading from a path

- **`pi -e, --extension <path>`** loads an extension file or directory for one run and can be
  repeated (pi docs/cli.md "Resources"). Nothing is written to settings (packages.md). The
  packages pi supplies to extensions (`pi-coding-agent`, `pi-tui`, `pi-ai`, `typebox`) are mapped
  in, so the integration needs no `node_modules`: it imports only those, `node:*` and its own files.
- **No env var or settings override exists.** `PI_CODING_AGENT_DIR` would swap the user's whole
  config. `-e` is the only way, and it fits.
- **Load order.** `-e` paths come first, then the user's configured and discovered extensions
  (resource-loader.js `mergePaths(cli, enabled)`); the same resolved path loads once.
- **Duplicate tool names stop pi.** Two extensions that register one tool (or flag) name *while
  loading* are an error (`Tool "x" conflicts with <path>`, resource-loader.js
  `detectExtensionConflicts`), and any extension error makes pi exit 1 before the session starts
  (main.js; pi 1.4.0 and 1.5.0). A tool registered later, at `session_start`, is never checked
  (pi docs/extensions.md "Dynamic Tool Loading"); at run time the first extension in load order that
  has the name wins (runner.js `getAllRegisteredTools`). Duplicate commands get suffixes
  (`/cmd:1`, `/cmd:2`), on every copy. Shortcuts: the last wins, with a warning. **Event handlers
  from every copy run.** Only built-in extensions can be "replaceable".
- So **two copies of the bridge would break**: both would connect as the tab and both would answer
  `pi.prompt` and `pi.attach` (prompts and comments sent twice). §4 is how that is avoided.
- **Minimum pi: 1.4.0** (`PI_MIN_VERSION`, `src/core/pi_integration.odin`). Deckhand's code relies on
  pi 1.4 behaviour (`--tools` allowlists, image prompts) and pi-kit, where this code was proven,
  pins 1.5.0 (recommended). `-e` itself is much older. Another machine needs it too to take a
  conversation continued from this Mac (`pi --fork` there). **Still to confirm with one real-pi run
  on 1.4.0** (§9).

## 3. The pi integration

`integrations/pi/` (its [README](../integrations/pi/README.md)), copied into the bundles by
`build.sh` and `scripts/bundle-app.sh` (`build/pi` beside a bare build). `DECKHAND_PI_INTEGRATION`
overrides it in test mode only; test mode is itself set by the environment, the same trust
boundary as `DECKHAND_CMD`. It is watched like pi's own extensions: a change shows the reload bar
over pi tabs. Tests: `node --test` on `integrations/pi/test/*.test.ts`, run by `./build.sh test`;
they never start pi.

**Layout.** One folder per extension under `extensions/`, shared code in `lib/`, and
`extensions.json`, the manifest: each extension's name, whether it is required, and what it
does, in load order.

| Extension | From pi-kit | Active when |
|---|---|---|
| `bridge` | `extensions/desk-bridge` (+ `protocol.ts` → `lib/protocol.ts`) | `DECKHAND_SOCKET` + `DECKHAND_TOKEN`, TUI |
| `desk` | `extensions/desk` (+ `state.ts`, `commands.ts`, `app.ts` → `lib/`) | also `DECKHAND_CONTROL_TOKEN` (Atlas and full jobs) |
| `browser` | `extensions/desk-browser` (+ `browser.ts` → `lib/`) | `DECKHAND_SOCKET` + `DECKHAND_TOKEN`, TUI |
| `panels` | `extensions/sidebar` | interactive tab; Crew, Todos and background shells (details below) |
| `antigravity` | Deckhand's own (ACP client after t3code's; `acp.ts`, `agy.ts`, `agy-accounts.ts`, `agy-approvals.ts`, `agy-login.ts`, `antigravity.ts` in `lib/`) | an agy binary found (§3a); every mode |
| `guardrails` (optional, on) | `extensions/guardrails` (`core.ts` → `lib/guardrails.ts`) | always (every mode); read-only with `PI_KIT_READONLY=1` |
| `shell` (optional, on) | `extensions/shell` (`lines.ts` → `lib/shell.ts`) | except read-only sessions; background tasks, monitors and timers |
| `agents` (optional, on) | `agents/`, `skills/`, `prompts/` (+ `researcher`, `simplifier`) | registers `deckhand.worker`, `deckhand.reviewer`, `deckhand.researcher`, `deckhand.simplifier` via `pi-subagents:runtime-agent-register:v1`; exposes bundled skills (excluding `deckhand-desk`) and prompts via `resources_discover` |
| `model-rules` (optional, on) | `extensions/model-rules` + `rules/gpt.md` | GPT models only (`~/.pi/agent/rules/gpt.md` wins; steps back if `gpt_rules` is already set) |
| `memory` (optional, on) | `extensions/memory` | not pi-subagents children; every tool but `memory_read` and `memory_note` (notes root, directly) goes through the core and refuses without a Deckhand connection; see [startup context](ATLAS.md#6-memory) |
| `action-items` (optional, on) | Deckhand | `action_item` in interactive tabs; steps back if another extension owns it |
| `skills/deckhand-desk` | `skills/desk` | `--skill` for Atlas and full jobs |

`lib/text.ts` carries the helpers the rows need from the shell and guardrails (`clip`,
`redact`, `duration`).

**Panel data.** `lib/rows.ts` and `lib/subagent-cards.ts` build Crew cards from
pi-subagents status RPC, `subagent:control-event`, the session branch and cached per-run
`status.json`. `panel.action` opens a file with `show_file` or requests a confirmed interrupt
or stop via RPC. Controls are disabled in read-only and pi-subagents child sessions.
`panels` restates open `rpiv-todo` tasks in a `deckhand-todos` message after compaction,
`/tree`, resume or 40 assistant messages. This is independent of `panels:todos` claims and
inert without `todo`, in read-only sessions or in children. Compaction inside `prepareRequest`
delays the reminder one call. A third-party steer at compaction can cost an extra model call;
Deckhand’s senders announce theirs on `deckhand:extension:steer`.

**Background work.** `bash_bg` answers inline within `FAST_EXIT_MS` (1 s). Idle notices
within `MERGE_WINDOW_MS` (250 ms) share a bounded `deckhand-shell` follow-up. During a run,
notices wait for `agent_end`; after an abort they append at `agent_settled` without starting
a turn. Aborting during post-run auto-compaction can leave a follow-up queued until the next prompt.

The `deckhand-shell` provider (`Symbol.for("pi-subagents.background-work.v1")`, wake event
`deckhand-shell:task-ended`) lets `bg_wait` wait for a task in this session. It lists tasks
only during a `bg_wait` tool call, never a task under `monitor`. Neither `bg_wait({all: true})`
nor a child’s end-of-turn drain waits on a monitored server. Child tasks die with the child.
When the last wait returns, held notices share one `deliverAs: "steer"` message after the
result. Later notices wait for `agent_end` until that steer is injected. Esc or a cancelled
wait appends undelivered notices once at the aborted run’s end (`triggerTurn: false`).

**Subagent children** (`lib/subagent-child.ts`). "A pi-subagents child" above and below means
`isSubagentChild()`: `PI_SUBAGENT_CHILD=1`, and `PI_SUBAGENT_RUNNER_PID` either unset (or empty)
or equal to this process's pid, every extension asking through it. pi-subagents (0.84.0) sets both
only in its async runner, the process that hosts every background child session. A process a child
starts (a `pi`, `agy` or test run from its bash) inherits both with a pid of its own, so it is an
ordinary session: its memory tools, action items, panels and `antigravity` tool are those of a pi
started anywhere else. `PI_SUBAGENT_RUNNER_PID` first appears in pi-subagents 0.79.0; an older one
sets `PI_SUBAGENT_CHILD` alone, so with no runner pid the mark still means a child, and a process
such a child starts is taken for one too, as before (Deckhand recommends 0.84.0).
A local foreground child runs inside the parent pi, which has neither mark, so it counts as the
parent, as it always has: it gets only the agent's `subagentOnlyExtensions` (a writer role
`guardrails`, `shell`, `model-rules` and `antigravity`; a read-only role `guardrails/readonly.ts`,
`model-rules` and `antigravity`, no `shell`), and `antigravity` offers its delegate tool there. Telling a
foreground Deckhand worker apart per session (its `<active_agent name="deckhand.…">` prompt) is a
possible follow-up. A pane child (herdr, rex) is a pi started with neither mark; an external CLI
child (Claude Code, Codex) is not pi. `DECKHAND_WORKER_BRIEF_FILE`, the only `DECKHAND_*`
variable `adoptEnv` leaves in `process.env` (the parent's `memory` sets it there for the runner it
spawns), is read only by such a child; a process one starts inherits the path but neither reads
the brief nor removes it.

**Loading** (`src/core/pi_integration.odin`). Every pi start (`start_pi`: a new tab, session or chat,
Atlas, a restore, Restart, a dead tab's restart, a hot-reload restart) gets one
`-e <dir>/extensions/<name>` per required extension, and per optional one turned on
(`pi_extension_on`: the user's choice on the Settings page (Harnesses › pi; `set_pi_extension`,
this Mac's user only), else the manifest's `default`), in the manifest's order, before pi's own arguments.

*The folder* (`pi_integration_launch_of`). An installed core runs from
`<data>/core/<version>-<sha12>/`. When `current` points at that version, every `-e`, Atlas's
`--skill` and `DECKHAND_PI_DIR` go through the link: `<data>/core/current/…`. A core
reached through `previous` (*Use previous core*), a bare or development build and the test-mode
folder (`DECKHAND_PI_INTEGRATION`) give their own folder, as before. pi (1.8.0) keeps an `-e`
path as given (`resolveCliPaths`: `path.resolve`, no realpath) and loads it again on `/reload`,
so after an update a tab's `/reload` loads the new version. It imports the file's realpath
(`jiti.import(canonicalizePath(path))`), though, so `import.meta.url` names the version's own
folder. The integration therefore takes its folder from `DECKHAND_PI_DIR`
(`lib/integration-dir.ts`; `adoptEnv` leaves it in `process.env`, so subagent children inherit it)
for what it hands its children or reads later: the agents' `subagentOnlyExtensions` and
`skillPath`, its `resources_discover` skills and prompts, the agent defaults, `rules/gpt.md` and
agy's MCP shim. Until a tab's `/reload`, its children already run the new version's extensions
(a foreground one inside the tab's own process): the `Symbol.for("deckhand.*")` registries, the
`deckhand:*` events and the agy shim's config only ever grow, so an older tab and newer children
work together. Each pi tab records where it loads the integration from (`Tab_Reload.origin` and
the version's build; in `tokens.json` for the next core). After an update, a tab through the link
whose integration changed is on the reload bar ("Deckhand updated — Reload N idle tabs"); a tab
on an older version's own folder, one an older core started (no record), one through the link
adopted by a core that is not `current`'s (*Use previous core*), or one whose `-e` list differs
from what a start passes now (`/reload` loads the paths a process started with, so a renamed or
added extension needs a restart) is on the restart bar ("on an older Deckhand version") even when
the content is the same, and keeps that version
installed while it runs (an unknown one keeps every version).

Each pi tab
records which optional ones it started with; a later change marks it for the restart bar ("pi
extensions changed — Restart N idle tabs"), since `-e` is fixed for a process's life. Atlas also
gets `--skill <dir>/skills/deckhand-desk`. pi 1.5.0 lists `--skill` paths after the user's and
packages' skills (resource-loader.js `mergePaths([...cli, ...enabled], additionalSkillPaths)`) and
keeps the first skill of a name, so ours has its own name, which the Atlas prompt names. Jobs run `pi --mode json` and get
none: the required parts are inert there (each starts only in the interactive TUI), and the
optional ones are for pi tabs, not jobs (the Settings rows say so). Two exceptions: the optional
`memory`, and for an `access: full` run the required `desk` with the deckhand-desk skill, which
starts in JSON mode when `DECKHAND_JOB` is set (its own control connection, ATLAS.md §3.7; the
`memory` extension then uses that connection as Atlas's does). A pi known to be older than
1.4.0 (its version read from its package on disk, never by running it) gets none either: its tabs show a bar ("pi X is older than
1.4.0…", Copy update command, Dismiss) and so does the setup sheet. Without the integration in the
build, pi starts without it.

**Read-only.** Read-only jobs (`access: read`) pass `--tools read,grep,find,ls --exclude-tools
mcp__* --no-mcp`, which keeps every extension tool from the model. `PI_KIT_READONLY=1` also keeps
`shell` from registering at all, and turns the optional `guardrails` read-only: files change only in
the session's scratch folder and only with `bash` (`edit` and `write` are refused), and secrets are
redacted in what `read` returns. `lib/confine.ts` has the operating system hold `bash` to that
(`sandbox-exec`; `bwrap` on Linux) and lists what that does not cover: it stops mistakes, not hostile
code. `lib/shell-scanner.ts`, an accident guard rather than a sandbox, then only
refuses what acts elsewhere (`git push`, `ssh`); where nothing confines commands it alone refuses the
mutating ones, as follows. Refusals name the
reason and fail closed on syntax it cannot parse. In scope: output redirections to files, mutating
command words and wrappers, `git` subcommand rules, in-place `sed`/`perl`/`awk`,
`find -delete`/`-exec`, `fd -x`, dynamic `$(...)`/backtick/brace command words, literal nested
command text scanned as written, and piping directly into a shell. Out of scope: tool options,
config and mini-languages such as sed/awk scripts, `git -c`, `git fetch` refspecs, `--output` or
`curl -o`; input the guard cannot see such as script files and plain `$VAR` command words; and
interpreters. A finding is in scope only if it falls in an in-scope category or is a missing
command word or wrapper. Chats run full pi. The chats folder’s `AGENTS.md` supplies instructions, not a sandbox.

## 3a. Antigravity in pi tabs (preview)

**Choose the route first.** In a pi tab, run `/antigravity` to check the CLI, accounts
and models. Use `/antigravity login` for the default Google account, then `/model` to
choose `antigravity/<model>` or `antigravity-<name>/<model>`. There’s no automatic account
switch on quota exhaustion. To send only one task, the pi agent can call the `antigravity`
tool instead. For agy’s own terminal and approval prompts, open a [standalone tab](#5b-standalone-antigravity-and-copilot).

In pi, **allow** is the default, not a workspace boundary. Use `/antigravity approvals ask`
for additional confirmation. This is a pi command, not a standalone agy setting.
[Profiles and sign-in](#profiles-and-sign-in) · [Commands](#antigravity-commands) ·
[Tool routing](#tool-routing) · [Approvals](#approval-rules) · [Models and sessions](#models-and-sessions)

### Provider and delegation

`extensions/antigravity` gives pi one provider per Antigravity account, backed by the user's own
Google Antigravity CLI over ACP (`agy acp`: JSON-RPC 2.0, one message per line on stdio), as t3code
drives it. agy runs the whole turn (model, tools, system prompt) and keeps the conversation and the
sign-in; pi keeps its transcript. Deckhand never reads agy's credentials or calls Google.

- **Without agy, only `/antigravity`.** `findAgy` (`lib/acp.ts`): the `agyPath` the user set with
  `/antigravity path` in `accounts.json` (used only when it is an absolute path to an executable
  file, never looked up; else ignored, and the status says so), else `agy` on `PATH`
  (only that name, as t3code: `antigravity` may be the Antigravity IDE's launcher; another name
  needs `/antigravity path`); a few stats at load. No environment variable picks the binary (what Deckhand ships reads
  only the variables `scripts/check-env-reads.py` lists). Not found: the extension registers
  only `/antigravity`, which says where to get agy (1.5.25 or newer) and offers `/antigravity path`
  (on a Mac, Settings › Harnesses can install it: **Install agy…**, §6);
  no provider, hook, status line or output. Found (at load, or when `/antigravity path` sets a path
  later in the session): the accounts' providers and hooks for
  `session_start`, `session_shutdown` and `session_before_compact` (pi takes providers and hooks
  after load; the command's context stands in for the `session_start` already past). No new
  command then: pi 1.5.2 builds its autocomplete list only at start, `/reload` and a session
  switch, so a command registered later would not be offered (an earlier `/antigravity-login` was
  folded into `/antigravity login` for that reason). No flags.
- **The `antigravity` tool** (`lib/agy-delegate.ts`): any pi model can hand a self-contained
  task to agy (`task`, optional `account` and `model`) and gets agy's final answer, with what was
  refused and whether agy left its default mode. Each call is a fresh agy session in the tab's
  folder on the chosen account (else `default`, else the first signed in), started like a tab's
  (the account's profile and environment, `deckhand-pi`, no fs or terminal capability, agy's
  requests answered by the approvals below with the calling tab's UI, folder and the account's
  mode, `default` mode confirmed before the prompt or nothing is sent), closed at the end; abort sends `session/cancel`. Tool calls, the plan and the answer
  so far stream as tool updates. Registered at `session_start` (never while loading), after a
  sign-in in the session too, only when agy is found, the session is not a pi-subagents child
  (`isSubagentChild()`, where the `antigravity/*` provider still works but the `antigravity`
  delegate tool is not offered), an account can be used (any Google or Agent
  Platform account, since only agy can tell a keychain sign-in; an API-key account with its key in
  pi's store) and no other extension has the name. In a non-child read-only session
  (`PI_KIT_READONLY=1`), `delegate` stays available (its approvals apply `readonly`) and passes a
  standalone `nodelegate:` deny file via `DECKHAND_AGY_FIRST` (failing closed if the initial write
  fails, and removing its temp dir in `finally` on completion, error, or abort).
- **Handshake** (`lib/agy.ts`): `initialize` as `deckhand-pi` (v2's fields and v1's
  `clientInfo`/`clientCapabilities`: agy 1.5.18 answers `protocolVersion: 1` in the v1 shape,
  `agentInfo.version` a bare `1.5.18`), no fs and no terminal capability; agy older than 1.5.1
  is refused; prompt blocks go only in the kinds `promptCapabilities` names (1.5.18: images and
  embedded resources, no audio; another becomes a short note); `session/new`, `session/resume`, or
  `session/fork` (agy 1.5.23+ advertises `sessionCapabilities.fork`, validated to return a distinct
  `sessionId` and honoring `_meta.antigravity.systemPrompt.append`), agy's `default` mode, then the
  model and thinking by config option
  (`session/set_config_option`, `model` and the `thought_level` category). `authenticate` with
  the account's method always comes before `session/new`, as in t3code (agy picks its credential
  source from it). A sign-in link on agy's output, auth_required (-32000) or "No browser is
  available here" (-32603) mean "not signed in", and the error names the account's command.

### Profiles and sign-in

- **Accounts** (`lib/agy-accounts.ts`, after t3code's provider instances): `accounts.json` in
  `<data dir>/antigravity` (macOS `~/Library/Application Support/Deckhand`, or `pi-desk` when only
  that exists; Linux always `~/.local/share/deckhand`, as the core, never `$XDG_DATA_HOME`; tests
  set `HOME`) holds names, methods (`oauth-personal`, `oauth-business`, `gemini-api-key`,
  `agent-platform`), GCP project/location and agy's path when set, mode 0600, never a secret.
  Deckhand's core writes it too, under the same lock (`accounts.json.lock`, `lib/agy-lock.ts`),
  and each writer keeps the keys it does not understand. Also there: `defaultAccount` (the account
  used when none is named: the tool, `/antigravity login|logout|models`), `removedDirs` (found
  folders the user removed), and per account `label` (shown in the status), `dir` (an absolute
  folder used in place, e.g. `~/.gemini`), `source` (`found`, `added`) and `storage` (`keyring`,
  else file). An account with `dir` is the user's own folder: only its `antigravity-acp/` is
  written (0700), it is never chmod'ed, linked into or deleted (`remove` drops the entry; a found
  one's folder goes to `removedDirs`). accounts.json is read again whenever the extension acts; an
  account Deckhand adds gets its provider at pi's next start or `/reload`. `agy-models.json` beside
  it caches each account's model count for Deckhand's Settings. The account `default` is
  implicit (a Google account). Each account is a provider (`antigravity`, `antigravity-<name>`)
  and a profile, `profiles/<name>` (0700) or its `dir`: agy runs as `agy acp --gemini-dir <profile>
  --app-data-dir antigravity-acp`, with the method in `antigravity-acp/settings.json`, and, for managed profiles only, the
  user’s `~/.gemini` `config/skills`, `antigravity-cli/skills`, `config/skills.json`, `AGENTS.md`
  and `GEMINI.md` linked in. No automatic switching, rotation or fallback between accounts.
- **Deckhand's side** (`src/core/agy_accounts.odin`): the core is the accounts' UI (Settings ›
  Harnesses › Antigravity, the setup sheet's step, `add_antigravity_account`,
  `rename_antigravity_account`, `remove_antigravity_account`, `set_antigravity_account_default`:
  the user's only, so an agent never names a folder). One file is the list, so pi outside Deckhand
  keeps working and neither side keeps a copy to drift: the core implements `agy-lock.ts`'s
  protocol byte for byte (lock content `{"pid":N}` hard-linked from `.new-<pid>-<random>`; stale
  when the pid is gone, or empty and older than 2 s; taken over by rename to `.stale-…` and an
  inode check), waits at most 200 ms (else "try again"), re-reads inside the lock, never writes
  over a file that is not a JSON object, and writes temp + rename. Discovery is by stat only,
  never opening a file: agy's default profile (`~/.gemini`: agy 1.5.18 has no variable for it;
  the string `GEMINI_HOME` is not in its binary, and `GEMINI_DIR`, `GEMINI_CLI_HOME`,
  `XDG_CONFIG_HOME` and `ANTIGRAVITY_GEMINI_DIR` do not move it either; only `--gemini-dir`
  does), `~/.gemini*`, `~/.config/gemini*` (or `$XDG_CONFIG_HOME/gemini*`), folders holding
  `antigravity-acp/acp_token.json` (agy's file sign-in) or an `installation_id` in agy's app data:
  `antigravity-acp/` (`agy acp`, as Deckhand runs it) or `antigravity-cli/` (agy's interactive
  CLI's default). agy writes one on its first run. At most 32. `~/.gemini/antigravity/` (with
  `installation_id` and `conversation_summaries.db`) is the Antigravity IDE's: it does not make a
  folder an account, but such a folder is guarded like a profile (the core's `AGY_GUARD_MARKS`,
  `PROFILE_MARKS` in `lib/agy-accounts.ts`). New ones are
  written in as `source: "found"` unless in `removedDirs`; a found one whose folder is gone is
  dropped. Unlisted folders under `profiles/` are listed too. Signed in by stat, a display hint
  (agy is asked, `authenticate`, and only its own answer means "sign in"): the file sign-in;
  `Keychain` for the keyring account; `Key` for API-key methods (pi's store); else `no`, shown for
  a Google account as "no sign-in of its own" (pi refuses it: it would run as the keychain
  account, `riderReason`), else as "sign-in unknown until agy is used". **Keyring or file** (tried
  against the real agy 1.5.18 on macOS with throwaway profiles, `authenticate` and the start of
  `--login`, no sign-in completed): agy signs in to one OS keychain entry shared by every profile
  unless `AGY_CLI_FORCE_FILE_TOKEN_STORAGE` is set ("Using file-based token storage because
  AGY_CLI_FORCE_FILE_TOKEN_STORAGE is set"; then the profile's `antigravity-acp/acp_token.json`).
  `SSH_CONNECTION` and `AGY_ACP_FORCE_FILE_STORAGE` change nothing there. It reads a sign-in from
  the profile's file, else from the keychain, in either mode: a fresh profile in forced file mode
  "authenticated via keyring". So at most one account uses the keychain, signing in and running
  in keychain mode: the first `storage: "keyring"` entry, else the default account (a Google
  account not marked `storage: "file"`), else agy's own default profile found without a file
  sign-in. The rule is one, `keychainHolder` in `lib/agy-accounts.ts` and the core's
  `default_holds_keyring` with `accounts_make`: the first Google entry marked
  `storage: "keyring"` with no sign-in file of its own holds the keychain; with none marked, the
  default (a Google account not marked `"file"`, with no file of its own); a scan marks agy's own
  `~/.gemini` found without a file sign-in `"keyring"` only while nothing holds it, else
  `"file"`. Every other account runs and signs in in file mode, and a Google account in file mode
  with no file of its own is refused (it would run as the holder's sign-in: `riderReason`); for
  `~/.gemini` the refusal (and its Settings row) says that `/antigravity login <name>` writes a
  sign-in file into it, which agy outside Deckhand then uses too. The holder is not removed from
  Settings (its row says why, `agy_keyring_remove_hint`): removed there, its keychain sign-in
  would pass to the next holder. `/antigravity remove` signs it out of the keychain first and
  keeps the entry when that fails (`--force` removes it anyway and names the account that now
  uses the keychain sign-in). Checked against agy 1.5.18 (a throwaway profile, no sign-in
  completed): in forced file mode `agy acp --login` prints a Google sign-in link and asks for the
  code, writing no `acp_token.json` until one is entered, so a file account can sign in while
  the keychain holds another's. Unverified (needs a real second sign-in): that a profile's own
  `acp_token.json` is read before the keychain once both exist; the rider refusal and the
  holder rule rest on it. Not handled: two entries marked `"keyring"` after a hand edit (the
  first wins, the other is a rider), and re-adding `default` under another method and then Google
  again drops its `storage`. **The guard** (`agy_credential`, in `settings_credential`): any `acp_token.json`; all of
  `profiles/`; in every listed, found or removed-but-marked profile and any folder holding agy's
  marks, everything but `GEMINI.md`, `AGENTS.md`, `config/skills/`, `config/skills.json` and
  `antigravity-cli/skills/`; the sign-in files' hard links; the profiles are credential places for
  the Files tree. An account folder may not be HOME or above it, nor hold a project, the main,
  chats or data folder, nor be, be inside or hold a Claude config folder or Codex home.
- **agy's environment** (`agyEnvFor`): pi's, without t3code's list (`GEMINI_API_KEY`,
  `GOOGLE_API_KEY`, `GOOGLE_CLOUD_*`, `GOOGLE_GENAI_USE_VERTEXAI`,
  `GCLOUD_PROJECT`, `CLOUDSDK_CORE_PROJECT`, `AGY_ACP_*`, `GEMINI_HOME` (ignored by agy 1.5.18, scrubbed for
  other builds), `BROWSER`, …, matched case-insensitively), any other `GOOGLE_*` and `DECKHAND_*`;
  then (the profile is `--gemini-dir`, never a variable) `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1` (file mode), `AGY_CLI_DISABLE_AUTO_UPDATE=true`, `TMPDIR`
  (the process's own folder, below), and the account's key as `GEMINI_API_KEY` (`gemini-api-key`)
  or `GOOGLE_API_KEY` (`agent-platform`). A Google account (`oauth-personal`) in file mode also gets
  `SSH_CONNECTION=127.0.0.1 0 127.0.0.1 0`, so agy never opens a browser by itself when it has no
  sign-in (it answers "No browser is available here"). The keyring account gets neither (an
  inherited `SSH_CONNECTION` is passed on as it is): agy uses the keychain entry; its sign-in is not
  checked ("signed in through the system keychain (not checked)"). `/antigravity login` runs with
  the account's own session environment, so it stores where the sessions read (the keyring account
  in the keychain, by agy's pasted code, which works without SSH too). `BROWSER` is not set (t3code points it at a helper; here agy's link is shown in pi).
  `GOOGLE_APPLICATION_CREDENTIALS`, `CLOUDSDK_CONFIG` and `CLOUDSDK_AUTH_*` reach only an
  `agent-platform` account with a project and no key (Application Default Credentials are its
  sign-in); t3code drops the first for every method and keeps `CLOUDSDK_*`.
- **agy's processes**: each gets its own TMPDIR, `antigravity-acp/tmp/<pi's pid>-<random>` (0700),
  marked with agy's pid and removed when it ends. (agy 1.5.18 on macOS, no sign-in: nothing in
  TMPDIR; about 920 KB in the profile, `builtin/`, `config/`, databases and
  `log/acp-server-<date>-<pid>.log`; one process, no children; it exits 0 within 200 ms of its
  stdin's end or SIGTERM. The folder per run is kept: it costs nothing and keeps runs apart.)
  Each launch keeps agy's newest 20 `acp-server-*.log` per profile, removing older ones only when
  the agy in their name is gone. Before each
  launch, folders whose pi and agy processes are both gone are removed (t3code's
  `retireAntigravityRuntimeTempDirs` removes all of them, as one process owns its profile; pi
  processes share one). agy runs as the leader of its own process group (spawned detached), and
  every signal goes to the group, so what agy starts ends with it (t3code signals agy alone).
  Closing agy: its stdin first, SIGTERM to the group if agy is still there after 1 s, SIGKILL
  after 2 s more; once agy exits, whatever is left in its group is ended (SIGTERM, then SIGKILL)
  before its run folder is removed. All of a pi's agy processes close in parallel, so the end of a
  session or quitting waits about 3 s at most; pi's own exit SIGTERMs every group at once. The
  sweep ends an agy whose pi is gone (only if its command line names the profile, so never a reused
  pid) and what a dead agy left in its group, then removes the folder. A run folder is made only
  when agy is started.
- **Mode and model, fail closed, before every prompt**: agy's own `config_option_update` and
  `current_mode_update` for the session are tracked whether or not a turn runs (as t3code does).
  Before every prompt, `continue` included, the session is set to `default` again (no request when
  it already is) and the chosen model checked against agy's current options. A session that reports
  no mode option and no modes, or whose mode does not go back to `default`, gets no prompt; so does
  a model other than `default` when agy offers no model option. A resumed session that cannot
  confirm `default` gives way to a new one with catch-up text (a new one that cannot is refused).
  agy changing its mode during a turn cannot be undone: the thinking shows a note, and the next
  prompt waits for `default`. t3code tracks both updates but does not set the mode again or refuse.
- **API keys**: `gemini-api-key` and key-based `agent-platform` accounts use pi's own credential
  store: the provider's `auth.apiKey.login` asks with pi's masked secret prompt (`/login
  antigravity-<name>`), pi keeps the key in `~/.pi/agent/auth.json` (0600) like every API key, and
  passes it to the provider per turn; it reaches agy only in its process environment. `/logout`
  removes it.

### Antigravity commands

- **`/antigravity`** (`remove` needs `--yes` without a UI; accounts.json changes are made under a
  lock file and read again inside): the status (agy's path and version from an `initialize`, each account's
  provider, method, sign-in state and model count; "signed in" is the existence of agy's
  `acp_token.json`, which is never read, or a key in pi's store) and, with a UI, a menu;
  `add <name> [method]`, `login`, `logout` (agy's ACP `logout`, when advertised; the history
  stays; the keychain account's clears the one keychain entry, so the other Google accounts with
  no sign-in file of their own, which agy signs in from it, are named in a confirm first; without
  a UI it is refused unless `--yes`), `remove` (confirmed; deletes a managed profile and its history, never an in-place folder;
  `default` stays), `models [name]`, `approvals [allow|ask] [name]` (shows or sets the account's approvals mode) and `path [/abs/agy]` (sets agy's path after the same check, or with no
  argument clears it; every account's provider then runs the new binary). `/antigravity login`
  with no name signs in the default account. Gemini Enterprise
  signs in by agy's own browser flow (`authenticate`, its link shown, up to 5 minutes).
  `SUBSCRIPTION_REQUIRED` from agy becomes a message that links https://antigravity.google/docs/plans.

### Tool routing

- **Pi extension tools and system prompt bridge** (`lib/agy-mcp.ts`, `lib/agy-mcp-stdio.mjs`):
  all non-built-in pi tools active in the tab (`browser_*`, `desk_show`, `app_*`, Home's `desk_*`,
  `bash_bg`/`monitor`/`wake_later`, `todo`, `subagent`, and any installed pi extension tools —
  excluding pi's built-in file/shell tools and `antigravity` itself), plus pi `exposure: "deferred"`
  tools (routed through the hidden `antigravity_deferred_tool` proxy), are served to agy through an
  authenticated loopback TCP bridge reached by `agy-mcp-stdio.mjs` (configured via a `0600` file
  in a `0700` temp dir; no secrets in argv, no extra env reads) and passed in `session/new` and
  `session/resume` `mcpServers` (`deckhand-pi`). Because agy 1.5.18 declares every `mcpServers` tool
  eagerly under a shared session byte budget (~51–60 KB, shared with everything else in the session
  including skills, rules, and any MCP servers the user configured in agy themselves, packing
  smallest schemas first and silently dropping the rest — which would otherwise drop large core
  tools such as `subagent`, `todo`, and `ask_user`), `planBridgeTools` packs tools deterministically
  inside a conservative 32 KB margin (`BRIDGE_EAGER_BUDGET_BYTES`, measured as
  `{"name","description","parameters"}` UTF-8 bytes; a safety margin, not an absolute guarantee when
  user-configured agy MCP servers consume substantial budget): when every bridged tool (active and
  deferred) fits, all are declared directly with no gateway; otherwise room is reserved for one
  bridge-served gateway tool (`deckhand_tool`, whose listed names are capped at 4 KB with
  `...and N more; use action "search"`), `BRIDGE_PRIORITY_TOOLS` are packed in priority order while
  they fit regardless of exposure (so deferred priority tools such as `intercom` keep their place),
  remaining room is filled smallest-first from active (non-deferred) tools only (ties by name), and
  every other active or deferred tool stays gateway-only and reachable via
  `search`/`describe`/`call` (removing the old 32-tool deferred count cap). `search` and `describe`
  are answered directly by the bridge with no pi tool call; `call` routes through the same
  `onToolCall` path as a direct call so pi executes and renders the real tool. When agy invokes one
  of these tools (directly or via `deckhand_tool`), `decide` auto-allows the `deckhand-pi` call
  quietly, `antigravity.ts` emits a real pi `toolCall` (`stopReason: "toolUse"`), parks the MCP
  `tools/call` response on a Promise until pi executes the tool under pi's own guardrails, tokens
  and panels, and delivers the `toolResult` (including images) on the next `streamSimple` call to
  unblock agy (same park-and-resume pattern as `pi-claude-bridge`). Parallel MCP tool calls coalesce
  into one pi `toolUse` turn, and dynamic wire-list changes (including gateway tool-list updates)
  notify agy via `notifications/tools/list_changed`. pi's skills (such as Atlas's `deckhand-desk`),
  appended instructions and custom extension sections are forwarded via `session/new`
  `_meta.antigravity.systemPrompt.append` when advertised (else prepended on a new session's first
  prompt).
  - **Deckhand-first & no-delegation PreToolUse hook** (`AGY_DECKHAND_FIRST_RULES`,
    `ensureDeckhandFirstHook`, `createDenyListFile`): on Deckhand-managed profiles
    (`prepareProfile`, never for `inPlace` user folders), Deckhand maintains a `deckhand-first`
    entry in `<profile>/config/hooks.json` (mode `0600`, atomic temp+rename, preserving all other
    entries and their order, skipped without throwing if `config` or `hooks.json` is a symlink or
    not a JSON object) with anchored `PreToolUse` rules for agy's built-in delegation tools
    `invoke_subagent`, `define_subagent`, and `swarm` (replaced by `subagent`; the hook itself
    does not block `manage_subagents`). If the user's `deckhand-first` entry has `"enabled": false`, Deckhand preserves
    that flag when refreshing the entry and treats the hook as not installed (omitting
    `DECKHAND_AGY_FIRST` and the instructions sentence). A single per-session `0600` `deny-tools`
    file is passed to agy in `DECKHAND_AGY_FIRST` (`agyEnvFor`) and supports two denial classes:
    - **Deckhand-first** (plain line `<tool>`): written by `createPiToolBridge` inside its `0700`
      temp directory (`dh-agymcp-*`) only while `subagent` is callable AND an authenticated MCP
      client has listed tools at a version that can reach it (empty when no client is connected or
      after the last client disconnects; immediate when `deckhand_tool` was already declared to that
      client; cleared immediately when `subagent` stops being callable; fails open by removing
      `deny-tools` on write failure in ordinary sessions).
    - **No-delegation** (prefixed line `nodelegate:<tool>`): in read-only sessions
      (`PI_KIT_READONLY=1`, `readonlySession()`) or pi-subagents child sessions
      (`isSubagentChild()`), `invoke_subagent`, `define_subagent`, and
      `swarm` are denied for the whole session from before agy starts until the session ends,
      regardless of MCP client connection or reachability (if `subagent` IS reachable in such a
      session, e.g. a child explicitly allowed to nest, those entries switch to plain `<tool>` so
      the Deckhand-first reason applies instead, and switch back to `nodelegate:<tool>` if
      `subagent` is removed or disconnected). When a no-delegation session has zero bridged tools,
      `createDenyListFile` creates a standalone `0700` temp directory (`dh-agydeny-*`) holding the
      `0600` `deny-tools` file, passes it via `DECKHAND_AGY_FIRST`, and removes it on session close
      or process exit (if bridged tools are added later in the same session, `createPiToolBridge`
      reuses that same `DenyListFile` so there is always one writer). If the initial deny-file
      write fails at session start (standalone, bridge, or `antigravity` delegate tool), Deckhand
      fails closed and refuses to start agy (also on a user-owned or opted-out profile, where no
      hook reads the file: the check does not depend on the profile). A file that went missing is
      written again on the next launch. On a later rewrite failure after one good write, the
      existing `deny-tools` file is preserved rather than deleted, one line is logged to stderr, and
      the next update retries. For the `antigravity` delegate tool (`lib/agy-delegate.ts`),
      pi-subagents child sessions (`isSubagentChild()`) do not register the tool at all (the
      `antigravity/*` provider still works), while non-child read-only sessions keep the tool and
      give each run a standalone `nodelegate:` deny file cleaned up in `finally` (including on
      abort or error).
    Each hook command uses pure POSIX `sh` built-ins with zero external binaries (no `cat` or
    `grep`, so it works even with `PATH=""`), drains stdin, scans `$DECKHAND_AGY_FIRST`
    line-by-line (plain `<tool>` always takes precedence over `nodelegate:<tool>` regardless of
    line order) using only compile-time constants, prints the matching deny reason or
    `{"decision":"allow"}`, and explicitly exits `0` on every branch. Live-verified agy 1.5.25
    `PreToolUse` semantics: hooks fail open on errors, missing binaries, non-zero exit codes, or
    timeouts (hence pure built-ins and explicit `exit 0` on every branch); `{"decision":"allow"}`
    proceeds to agy's normal policy (not an auto-approve; permission requests still fire as normal,
    and `invoke_subagent` does not trigger a permission request in ACP either way — a subagent's
    own edits and commands still arrive as normal permission requests and are judged by
    `agy-approvals.ts`), `{}` is treated by agy as a deny with an empty reason (`tool call denied
    by pre-tool hook: `, so `PreToolUse` hooks must never print `{}`), and empty stdout also
    proceeds normally. **Limits and threat model:** in a
    **writable** child session this hook block is steering, not a security boundary, because agy's
    own shell commands could alter or delete the deny file; in read-only sessions mutating commands
    are refused, and in every session any subagent's own edits and commands still go through
    Deckhand's approvals (`agy-approvals.ts`). `inPlace` user profile folders receive no hook and
    users who set `"enabled": false` on `deckhand-first` opt out of the hook, so neither the
    Deckhand-first nor the no-delegation denial applies there; standalone native Antigravity tabs
    are unaffected because they never set `DECKHAND_AGY_FIRST` (the hook answers `allow`). When the
    hook is active, `[Deckhand pi session]` adds the Deckhand-first sentence in ordinary sessions,
    or a no-delegation sentence ("Antigravity's built-in invoke_subagent, define_subagent and swarm
    are blocked in this session.") in read-only/child sessions (printing the Deckhand-first
    sentence alongside it only when `subagent` is bridged).
  - **Normal pi provider sessions**: once `agy-seen.json` or ACP `initialize` identifies `agy 1.5.25+`,
    Deckhand launches managed sessions with `--include-default-customizations=false --agent deckhand-pi`.
    The standalone `antigravity` delegate does not mount the pi MCP bridge, so it keeps agy's
    default tools unless the session is tool-less.
    `ensurePiAgent` installs `<profile>/config/agents/deckhand-pi.md` with the same file safeguards
    as `deckhand-notools.md` below. The agent sets `inheritMcp: true` and lists only `read_file`,
    `edit_file`, `write_file`, `run_command` and `manage_task`. Verified live on `agy 1.5.30`: agy
    automatically attaches `call_mcp_tool`, `list_resources` and `read_resource`, so lazy tools on
    the `deckhand-pi` ACP MCP server remain callable. Do not list those helpers or `mcp` in `tools:`;
    agy rejects them. The ten overlapping built-ins (`invoke_subagent`, `define_subagent`,
    `manage_subagents`, `send_message`, `swarm`, `schedule`, `search_web`, `ask_question`,
    `update_steps`, `run_workflow`) and six bundled skills (`agy-customizations`, `antigravity-guide`,
    `conversations`, `run-workflow`, `swarm_monitor`, `swarm_pane`) are absent. Workspace `AGENTS.md`
    and `.agents/skills` still load. Older or unknown versions and failed agent installs use neither
    flag; the `deckhand-first` hook remains a fallback on managed profiles. `inPlace` folders keep
    their own configuration: Deckhand installs neither agent nor hook there.
  - **Atlas tool-less runs (`DECKHAND_NO_TOOLS=1`)**: on `agy 1.5.25+` (once the binary version is
    known via `agy-seen.json` or an ACP `initialize` handshake), session launches pass
    `--include-default-customizations=false` and, on Deckhand-managed profiles (`prepareProfile`
    with `noTools: true`, never `inPlace`), `ensureNoToolsAgent` writes
    `<profile>/config/agents/deckhand-notools.md` (`tools: []`, `0600` atomic write, refusing
    symlinks on `config/`, `agents/`, and the file, skipping identical rewrites) and `agyArgs`
    adds `--agent deckhand-notools` (never on `--login` or non-session probes/version/logout).
    This strips built-in tools down to `agy`'s always-present `manage_task` and persists across
    `session/resume`, while `agy-approvals.ts` `noToolsSession()` always enforces fail-closed
    refusal underneath on every `agy` version and in-place profile.

### Approval rules

- **Approvals** (`lib/agy-approvals.ts` `decide`, during a turn of a tab or of the tool; outside a
  turn, and in probes, everything is declined as before: `answerAgentRequest`). agy stays in its
  `default` mode (fail closed, as above), where it asks, and each request is answered once: agy's
  `allow_once` option, never `allow_always` (no `allow_once` offered: rejected), a rejection
  `reject_once` (else `cancelled`); a dialog takes the turn's abort signal and an abort answers
  `cancelled`. Calls to Deckhand's own `deckhand-pi` MCP bridge (`isBridgeMcpCall`) are
  auto-allowed because pi itself executes and gates them. The policy matches a pi tab's for pi's
  own tools (`lib/guardrails.ts`, which just run): allowed with no dialog, except, in this order
  (refusals are a note, never a dialog):
  - a path (locations, diffs, rawInput `TargetFile`/`AbsolutePath`/`path`/…) that is an actual
    credential or private-key file (`agentCredentialPath` in `lib/credential-paths.ts`), or a
    command whose words name one: rejected. Every readable path is checked, however many and
    whatever else the call holds; an id-only request adds the tracked call's paths and command to
    its own. `agentCredentialPath` blocks real sign-in/token files: pi's sign-ins in its agent dir
    (`auth.json`, `oauth.json`, `mcp-auth.json`, `models-store.json`, `cursor-sdk*.json`,
    `intercom/`) and secret folders/names below it; Claude's `.credentials.json` and
    `.claude.json*`; Codex's `auth.json`; agy/Gemini token files (`acp_token.json`,
    `oauth_creds.json`, `google_accounts.json`); and SSH private keys (`~/.ssh/id_*` excluding
    `.pub`, `*.key`, `*.pem`, `*.p12`). Session transcripts (`~/.claude/projects/`,
    `~/.codex/sessions/`), agy's own `brain/` and `tmp/` folders, and ordinary folders are allowed.
    `agentCredentialFolder` refuses direct searches/listings only inside `.ssh`, `intercom/`, and
    secret subfolders under pi's agent dir. (`credentialPath` remains in `lib/credential-paths.ts`
    for `tests/credential-paths/cases.json` parity with the core's Settings file tree guard.) Path
    fields are read in `rawInput` and one level down (objects and arrays: `{ args: { AbsolutePath }
    }`, `files: [{ path }]`); a read-only session rejects a request with a path it cannot read. In
    a command, quotes and backslashes inside a word are dropped, `$'…'` decoded, braces expanded
    (`{auth,x}.json`), `$HOME`/`${HOME}`/`~`/`~<this user>` expanded, and a glob in a pure secret
    folder counts. A command Deckhand cannot read is checked by its title and every string of its
    input, nested, for credentials (as a command line) and against guardrails' block rules. Best
    effort, not seen: a path relative to a folder the command moves to
    (`cd ~/.pi/agent && cat auth.json`) or to `$PWD`, a variable, a script. Usage is not summed for
    a turn that ends early (an error before agy's answer). After Esc every request is `cancelled`.
    The approvals mode is pi-only (`/antigravity approvals`), not a Settings row;
  - `switch_mode`: rejected;
  - a command (kind `execute`, or rawInput `CommandLine`/`command_line`/`commandLine`/`command`, as
    t3code normalizes): guardrails' `checkCommand` with the tab's folder and PI_KIT_READONLY (the
    user's rules apply whether or not the optional guardrails extension is on, as for `shell`): a
    `block` rule rejects, an `ask` rule confirms; a command it cannot read runs (read-only: rejected);
  - an edit, delete or move: rejected in a read-only session, else allowed wherever it is (no
    folder check, as pi's own edit and write);
  - any other kind in a read-only session but read, search, fetch and think: rejected;
  - the account's `approvals: "ask"` (`accounts.json`, `/antigravity approvals`): everything left
    is confirmed.
  "Confirmed" is `ctx.ui.confirm`, only for the user's `ask` rules and `ask` mode; without a UI
  (print/json mode, the tool where there is none) it is a rejection. A request naming its tool call by id only takes the call's kind, input and paths from
  agy's `tool_call` updates (`ToolCallTracker`, as t3code's `withTrackedPermissionToolCall`). A
  question (`interaction_…`) is a `ctx.ui.select` of agy's options; a form elicitation a select
  (enum, oneOf, boolean) or an input (string, number) per field; without a UI cancelled or
  declined. agy 1.5.18 also asks in its message: a `tool_call` titled `Run ask_question`, its
  choices as `- [1] (Recommended) scratch.md` lines, then `end_turn`, and the next
  `session/prompt` is the answer ("Responding to pending ask_question"). With a UI those choices
  (rawInput's options, when it has them) are a `ctx.ui.select` plus "Type my own answer…", and the
  pick is sent as the next prompt into the same answer (5 per turn at most). Otherwise the status
  is "Antigravity is waiting for your answer". agy 1.5.18 also ends its turn when an action is
  rejected (`end_turn` 7 ms after the reject, or `cancelled`; its log: "CancelCascadeInvocation")
  and waits. When a turn ends right after Deckhand's own refusal (`Decision.refusedBy` "deckhand",
  with no assistant text emitted after it — sibling `tool_call`s or concurrent approvals in a
  parallel batch do not clear the refusal), one follow-up prompt asks it to carry on without that
  action (`[Deckhand] This was refused: …`), into the same answer, at most `AUTO_CONTINUES` (3)
  times a user turn. Never after the user's own no (the turn ends with a note) or Esc. t3code
  asks the user for every permission and has no such follow-up; its `cancelBehavior:
  "wait-for-prompt"` only waits out a user's cancel. `fs/*` and `terminal/*` stay "method not
  found". Commands, mutations, non-bridged `other` tools, user confirmations, questions and refusals
  each add one line of thinking (`✓ ran: npm test`, `✗ blocked by guardrails: rm -rf …`; commands
  redacted and clipped, never file contents), while routine auto-allowed reads/searches and bridged
  pi tools (which pi already renders as native `toolCall` blocks) set `quiet: true` and show in the
  tab's status line only. Unlike t3code: no "allow for this thread" (Deckhand never stores a grant), agy's
  own `auto` mode is not offered, reads of credential files are refused rather than always
  allowed, and the default is to allow everywhere (a pi tab's) rather than to ask or to keep
  changes inside the workspace.

### Models and sessions

- **Sign-in** (`lib/agy-login.ts`): `agy acp --login` in the account's profile; the accounts.google.com link is checked
  and shown, the pasted code (or the callback page's URL for this sign-in) is checked and written
  to agy's stdin as one line; agy stores the credential.
- **Models**: `<provider>/default` (agy's own choice) always; the account's from a session's
  `model` option (a throwaway session on `/antigravity models` and after sign-in; every real
  session too). The last list of each account is cached in `agy-model-lists.json` (ids, names,
  thinking levels, when; 0600, pi's only) and is in `/model` as soon as pi starts. A few seconds
  after `session_start`, an account whose list is over 10 minutes old (or that was never listed,
  or was tried that recently by any pi) is listed again in the background, one account at a time,
  never as a sign-in: no link is taken and a Google account gets `SSH_CONNECTION`, so agy says it
  has no sign-in. Then the cached models stay and the account is marked; the status says
  `sign in: /antigravity login <name>` until a listing or session works again. Known, not fixed:
  each listing is a throwaway session, so it leaves a conversation in agy's own history; a Google
  sign-in's pasted code is on screen as typed (agy's code is single-use and short-lived).
- **Turns** (`lib/antigravity.ts`): one agy process and session per pi session and account
  (`options.sessionId`); its id is each answer's `responseId`, also on an answer that failed before
  its prompt. Only the user messages after the last answer are sent. An agy session is picked up
  again (`session/resume`, after a restart, crash, idle close, `/resume` or `/fork`) when
  `lib/agy-ledger.ts` says it ends at the transcript's last answer and no other pi session holds
  it: per profile, `antigravity-acp/deckhand-sessions/` keeps each session's answers ({ts, ok},
  written temp then rename) and a lock (O_EXCL, with the holder's pid; a dead holder's is taken
  over). When the session ends at the last answer (`endsAt`) but another live pi session holds its
  lock (e.g. `/fork` while the parent tab stays open and idle), Deckhand calls `session/fork`
  (agy 1.5.23+) to fork a distinct child session with full history and its own MCP bridge without
  disturbing the parent's lock, seeding the new session's ledger record immediately. When the
  parent session is mid-turn (tracked in-process and cross-process via `busyPid`/`rev` in the
  ledger) or races during fork, when a `resume` claim races with another tab, when `session/resume`
  or `session/fork` is unsupported, returns ACP `-32002` (`RESOURCE_NOT_FOUND`), cannot confirm
  `default` mode, or returns the parent's own session id, or when history diverged (another
  provider answered, `/tree` or `/fork` to an older answer, no record), Deckhand falls back cleanly
  to a new agy session with the transcript as text first. Idle
  `agy` processes (not busy, no active turn, not waiting for an answer, and advertising
  `sessionCapabilities.resume` or having no produced turns yet) are closed automatically after 15
  minutes (`DEFAULT_IDLE_TIMEOUT_MS`) to reclaim RAM while keeping the session id and ledger claim
  intact; the next prompt awaits any in-flight idle close and transparently resumes via
  `session/resume` with the MCP bridge remounted. A turn that reached agy (`session/prompt` went out) and then failed
  or was aborted stays in agy's session, though pi may drop it from its transcript; a message pi
  sends again after it (its auto-retry) gets a note first that agy may already have it; Deckhand's own error texts do
  not match pi's retry patterns. Text streams as text, thoughts as thinking, and plan, failures,
  commands, mutations, confirmations and refusals as single lines of thinking (routine auto-allowed
  reads/searches and live tool-call activity show in the status line, while bridged pi extension
  tools stream as native pi `toolCall` blocks). Abort sends
  `session/cancel` and waits 10 s, then stops the process. Usage maps agy's per-turn
  `PromptResponse.usage` onto `input`/`output`/`cacheRead`/`cacheWrite` (cost 0), while
  `totalTokens` (which pi's `calculateContextTokens()` reads for the context meter) tracks ACP
  `usage_update.used` (and updates the model's `contextWindow` from `usage_update.size`), falling
  back to a per-round average when `usage_update` is absent on multi-round turns so summed tool-step
  totals cannot blow past 100%. `AgySession` also tracks ACP `available_commands_update`
  (`supportsCompactCommand`), because `agy --agent deckhand-pi` omits `/compact` from its
  advertised slash commands and forwards literal `"/compact"` to the model as chat text. On
  `agy 1.5.32+`, Deckhand scrubs inherited `AGY_CLI_AUTO_COMPACT_OVERRIDE` (`REMOVED_ENV`) and
  passes pi's computed compaction threshold (`compaction.enabled`, `reserveTokens`, and per-model
  `modelOverrides`) via `AGY_CLI_AUTO_COMPACT_OVERRIDE` (transparently recycling via
  `session/resume` when the threshold changes across model switches or after first-turn version
  discovery), so `agy` compacts natively at the exact limit without mid-turn cancellations; large
  native `usage_update` drops reset section hashes, emit a thinking note, and fire `onCompacted`
  (`deferred: true`) so pi cuts its transcript in sync. Deckhand's `/compact` auto-trigger (at a
  safe post-tool boundary mid-turn or after a completed turn) only runs when `agy` advertises
  `compact` and does not already have a matching native `AGY_CLI_AUTO_COMPACT_OVERRIDE`. Inside a
  turn it compacts at a
  tool boundary: once agy's usage is over the threshold, a tool has finished and no announced tool
  call, approval or bridged MCP call is outstanding, it waits for about 0.75 s of quiet from agy,
  then sends `session/cancel`, `/compact` and a continuation prompt (at most 6 times a turn). agy
  announces a tool call only when the tool starts running, not when the model issues it, so a
  shorter wait cancelled tools the model had already issued.
  Only a reported drop in usage updates the completed answer's context meter; when agy completes
  `/compact` as a silent internal checkpoint summarization turn (reporting the summarizer call's own
  `totalTokens` in `usage_update` with no assistant text or tool calls) or reports post-compaction
  usage still above the threshold, the compaction is still recognized, pi's immediate post-turn
  `threshold` compaction runs as pi's own (a real summary and cut, below), and the new occupancy
  appears on the next turn. Mid-turn bridged
  `toolUse` legs omit over-threshold usage stamps so pi does not trigger auto-compaction from
  agy's occupancy while agy is paused for a tool result (pi's own trailing-message estimate can
  still cross the threshold if a prior turn ended just below it); other automatic
  threshold/overflow compactions (including subsequent turns that stay above the threshold during
  agy's 20,000-token cooldown) are cancelled without cutting pi's transcript. If usage stays above
  the threshold, another attempt waits for 20,000 tokens of growth unless usage first drops back
  to the threshold or below. `/antigravity compact` runs the same bounded command on the live idle
  branch without editing the transcript, and emits `deckhand:antigravity:compacted` (as does
  auto-compaction, with `deferred: true` when pi may also emit `session_compact` so `panels` waits
  for `session_compact` and catches up at `before_agent_start` if agy's smaller window kept usage
  below pi's own threshold) so `panels`
  restates open todos as an ordinary persisted `deckhand-todos` custom message for the next turn.
  `extractTrailingToolResults` keeps `deckhand-todos` restatements separate from `[User steer: …]`
  on parked bridged MCP calls, and `planTurn` preserves unparked trailing tool results alongside
  any trailing user/restatement blocks. (On separate `claude-bridge*` forks, `deckhand-todos` rides
  as ordinary persisted transcript content like shell notices; not verified against that fork.)
  Pi's explicit `/compact` runs agy's `/compact` first and leaves the transcript unchanged if agy
  fails or does not compact; when agy does not advertise `/compact` (`status: "unsupported"`, e.g.
  `deckhand-pi` agent sessions), pi's manual `/compact` summarizes and cuts pi's transcript and
  detaches the old agy session (clearing both in-memory state and its ledger record on
  `session_compact`) so the next turn starts a fresh agy session from pi's summary, while
  `/antigravity compact` warns that `/compact` is unavailable in agent mode. When pi's preparation
  would cut the anchor (the last assistant entry,
  which links pi's transcript to agy's session), agy's `/compact` is skipped and pi's cut goes
  ahead. Whenever agy compacts, pi's transcript is cut too: the threshold hook lets pi's own
  compaction run once after a verified end-of-turn compaction, and `agent_settled` calls
  `ctx.compact()` after a mid-turn one (or when pi's transcript estimate is over the threshold).
  One attempt per agy compaction: a pending one (`pendingAgy`, the branch tip then) is used up by
  the first pi compaction attempted, whether it works or fails (also before the hook, as "Nothing
  to compact"), so a failure is never retried at every run's end. Never while a compaction, a tool
  call or an agy step runs, never in print/json mode, never at the last attempt's tip; a pending
  agy compaction is dropped when the transcript since the last compaction is under twice
  `keepRecentTokens` or its tip is on a branch left by `/tree`, and Deckhand's own compaction is
  cancelled when pi's preparation has no messages to summarize. pi's summaries (compaction and branch
  summaries) are written by a fresh agy session launched with no tools (`deckhand-notools`; an
  account used in place gets only `--include-default-customizations=false`, because Deckhand never
  writes into the user's own folder): the prompt is bounded to half the model's window (the end of
  pi's `<conversation>` kept, and the stored summary prefixed with a fixed line saying its start is
  not covered), the call ends after 90 s without an update from agy (an idle limit) or 360 s in
  all, an abort or timeout cancels and stops agy as a turn does (at once while agy still starts:
  no prompt is sent), and any tool call or request agy makes fails the summary at once
  (`session/cancel`, then the process killed). In an account used in place, a tool the user's own
  agy settings auto-approve may still run once before that kill. A failure is an `error`, so pi
  cancels its compaction and cuts nothing. The summary's usage stays on pi's compaction or
  branch-summary entry, where Deckhand's Usage reads it; agy's `/compact` calls and a failed
  summary's tokens (pi drops it) ride on the next reply's `usage.agyActual`, so they are lost if pi
  exits first. Replays (`disableContinuation`) are refused.
- **Locks and pruning** (`lib/agy-lock.ts`): a session's lock and `accounts.json.lock` are
  written to a temp file and hard-linked into place, so they appear whole and only when no lock is
  there; a lock with no content counts as held for 2 s. A stale lock (its pid gone) is renamed
  aside under a unique name and taken over only if the file moved is the one seen stale (its
  inode); else it is put back. Each launch's sweep prunes a session record not written for 30 days
  (its agy session is then not picked up again: a new one, with catch-up text), locks whose
  process is gone, and lock temp files over an hour old.
- **Tests**: `test/antigravity.test.ts` and `test/agy-approvals.test.ts` against `test/fake-agy.mjs`, a stand-in agy (t3code's
  fixtures' shapes; it checks the method against the profile's settings and its environment, and
  logs the variables it got), with a temporary HOME and accounts folder; never a real agy. `test/temp-home.ts`, imported first
  by every test that loads the extension, points `HOME` and `XDG_DATA_HOME` into a temporary folder,
  and loading refuses to go on when they or Deckhand's data dir are not in it.

## 4. Overlap: how Deckhand steps back

1. **A namespace of its own.** The bundled copy reads `DECKHAND_SOCKET`,
   `DECKHAND_TOKEN`, `DECKHAND_CONTROL_TOKEN` and `DECKHAND_SHOTS_DIR`, moves them out of
   `process.env` at load (`adoptEnv`, `lib/protocol.ts`), keeps tokens under
   `Symbol.for("deckhand.*")`, uses `deckhand:*` for its internal events (`deckhand:command`,
   `deckhand:control:command`, `deckhand:control`, `deckhand:tab`) and `/deckhand-reload`. A pi
   tab never gets the old `PI_DESK_SOCKET`, `PI_DESK_TOKEN` or `PI_DESK_CONTROL_TOKEN`
   (`socket_pi_env`). App tabs ([ENGINE-BRIDGE.md](ENGINE-BRIDGE.md)) and Claude tabs
   ([CLAUDE-TABS.md](CLAUDE-TABS.md) §3) have their own variables.
2. **The event bus as a public contract.** The bridge keeps emitting `kit:desk:mode` and accepting
   `kit:desk:panels` (merged by panel name, so several producers can publish); a terminal
   sidebar that hears the mode hands its panels over and doesn't draw its column in Deckhand. The
   mode is said again after every extension's `session_start` and on `kit:desk:mode?` (PROTOCOL.md
   §4), since the bridge loads first (`-e`) and such a sidebar may listen only once its own
   `session_start` ran.
3. **Capability claims.** At session start `panels` emits `deckhand:capabilities?`
   `{from: "deckhand", capabilities: ["panels:todos", "panels:subagents", "panels:shells"]}`. An extension that
   provides one itself answers `deckhand:capabilities` `{capability, owner, version}` (then or any
   time later), and Deckhand's producer leaves that panel to it, first publishing it once empty
   (the bridge keeps one copy per panel name, the last one any producer published, and the claimant
   may publish nothing). Another
   producer that publishes the panel with rows on `kit:desk:panels` takes it over the same way; an empty one (`rows: []`) takes nothing over.
4. **Hooks of the optional extensions.** pi runs every copy's hooks, so two guardrails would ask
   twice for one command. Deckhand's `guardrails` steps back
   (no hooks act; its `/guardrails` says so) when an extension claims `guardrails`; it says so once
   at session start. Another `/guardrails` alone leaves ours on. Deckhand's `shell` steps back
   whole when a tool already loaded has one of its names (item 5 below), and uses its own widget,
   status and notice keys (`deckhand-shell`).
5. **Tool and command names.** No bundled extension registers a tool or flag while loading, so a
   user's extension with the same names can never stop pi (`test/conflicts.test.ts`, against a
   model of pi's rules from its source, `test/pi-rules.ts`). The required `desk` and `browser`
   register theirs at `session_start` and win by load order (`-e` first). The optional `shell`
   registers its tools at `session_start` only when `pi.getAllTools()` has none of their names;
   otherwise the other copy is the user's shell, ours registers nothing and publishes nothing (the
   Shells panel shows the other's `kit:shell:rows`), and a notice in the tab says
   `Deckhand's shell stepped back: … already loaded from <path>`. `/shells` and `/guardrails` are
   registered only when no copy of the name is loaded (`pi.getCommands()`), so the user's keeps its
   plain name. The decision happens inside pi, from what pi actually loaded (settings, packages,
   project `.pi`, `-e`), so Deckhand never has to re-implement pi's resolution of them.
6. **A static view in setup** (§6): Deckhand reads `~/.pi/agent/settings.json` `packages` (read
   only, already watched by hot reload) to tick the recommended packages the user already has.

## 5. Claude Code: `--plugin-dir`

Source: code.claude.com/docs/en/plugins/loading.md, "Name conflicts". The integration itself is
described in [CLAUDE-TABS.md](CLAUDE-TABS.md).

- `--plugin-dir` loads the folder as `<name>@inline` for that session only, in place; nothing goes
  into `~/.claude`.
- A plugin the user installed with the same name is **silently replaced** for that session.
  Outside Deckhand the installed copy is inert (its hooks exit 0 without `DECKHAND_*`).
- It can fail to load: managed settings that name the plugin id win; an admin can turn the flag
  off; `"<name>@inline": false` disables it. Deckhand's "hooks silent" bar catches all of these.
- **Minimum Claude Code 2.1.295** (`CLAUDE_MIN_VERSION`): OSC 7501 and hook `onFailure`. An older
  one still starts; its status comes from the hooks only and a bar says how to update
  ([CLAUDE-TABS.md §5a](CLAUDE-TABS.md#5a-any-setup-older-claude-code-hooks-that-do-not-run)).

## 5a. Codex: hooks per run

Codex has no plugin folder to load from a path. Deckhand passes its hooks on the command line for
that run (`-c hooks.<Event>=[…]`, the bundled `deckhand-cli` by absolute path) and trusts exactly
those for that run in the same layer (`-c hooks.state={…}` with each hook's `trusted_hash`,
Codex 0.167.2's recipe), so Codex shows no "Hooks need review" dialog for them and the user's own
hooks keep their own trust. Nothing goes into `~/.codex` or any Codex home; `CODEX_HOME` is set only for a tab of an account the user added ([CODEX.md §6a](CODEX.md#6a-accounts)); the user's own
settings (model, sandbox, approvals, profiles, `notify`, folder trust) apply untouched (the user's
extra flags and **Full access in new Codex tabs** come before Deckhand's own: CODEX.md §1a), and
`--no-daemon` keeps the TUI and its hooks in the tab's own process tree. A Codex that changes the
recipe shows its review dialog for Deckhand's hooks; status still works from its OSC 7501 and the
tab's bar explains. The details: [CODEX.md](CODEX.md).

- **Minimum Codex 0.163.0** (`CODEX_MIN_VERSION`): OSC 7501 program status. Older ones from
  0.157.0 (`CODEX_PLAIN_MIN_VERSION`, `--no-daemon`) start as plain tabs: no hooks, no MCP server,
  no token, nothing typed into them by Deckhand, a bar saying how to update; older still are not
  started. The version is read from the install's files; only an install that gives none runs
  `codex --version`, with `CODEX_HOME` at a new empty temp folder, so nothing is written under
  `~/.codex` ([CODEX.md §5](CODEX.md#5-installed-version-signed-in)).
- Codex starts its session at the first prompt: SessionStart (the session id, the row) comes then.
- Deckhand's tools: a per-run stdio MCP server (`-c mcp_servers.deckhand={…}`, `deckhand-cli mcp`),
  the tab's token passed by name in `env_vars` ([CODEX.md §7](CODEX.md#7-deckhands-tools-a-per-run-mcp-server)).
- Built and tested against a stand-in for Codex; checked against a real Codex 0.167.2 only for
  its argv, hook trust and MCP config ([CODEX.md](CODEX.md), "How it was tested").

## 5b. Standalone Antigravity and Copilot

**Antigravity** starts `agy` in the session folder. It uses its own sign-in, trust and
permission prompts, not pi’s `/antigravity approvals` policy. A standalone tab uses the
selected profile (`--gemini_dir`, `--app_data_dir antigravity-acp`); check the tab warning
if the installed CLI falls back to its own default folder. Only Deckhand-managed profiles
get the `config/plugins/deckhand-skills` and `deckhand-subagents` links. Because a profile
can serve multiple projects, the latter exports only global, non-project-restricted Crew
profiles. See [Antigravity tabs](GUIDE.md#antigravity-tabs).

**Copilot** loads the bundled plugin via `--plugin-dir` and `deckhand-cli mcp` via
`--additional-mcp-config` for that run. Deckhand passes `--session-id <uuid>` to resume
the same conversation. It waits for the session hook rather than pressing Enter through
login or trust dialogs. Automated pastes reject control characters and leading `/`, `!`
or `@`. Native Copilot files are discovered read-only; adoption copies them rather than
modifying `~/.copilot/`. See [Copilot tabs](GUIDE.md#copilot-tabs).

## 6. The harness manifest

One data table, `HARNESS_MANIFEST` in
[`src/core/harness_manifest.odin`](../src/core/harness_manifest.odin), one row per item. It
covers the checklist only: a new harness adds its rows and its `Harness` value here, and code of
its own elsewhere (its tab and how it starts, its integration, its flag rule, its sessions found
on disk). Some of those places are an exhaustive `switch` on `Harness`, so the compiler names
them (`harness_version_of`, `harness_args_check`, `disk_files`, `disk_first_line`). The setup sheet and **Settings → Harnesses** show the checklist.

**Tab representation.** pi has `Pi_Tab`. Claude Code, Codex, standalone Antigravity and
Copilot share the Claude tab infrastructure. `Claude_Tab.harness` selects the implementation;
`.Pi` is the enum’s zero value, never a valid Claude tab. Don’t infer the harness from a
command name: Codex, for example, uses `"harness":"codex"` with Claude-family commands.
See `src/core/state_wire.odin` for the state representation.

**A row** (`Harness_Row`): `harness`; `id` (stable: the state snapshot, Settings rows, the
runner); `name`; `kind` (`Harness`, `Built_In`: Deckhand's own, ships in the app, never installed,
or `Third_Party`); `need` (`Required` or `Recommended`); `min_version`; `detect` (`Binary`,
`Integration`, `Pi_Package` with `detect_arg` the npm name, `Agy`);
`install` (the command when it is missing; "" for built-ins and for `antigravity`, whose
Install agy… is its own code, below); `update` per install layout (§7) or
`update_any` for a third-party item; `why` (one line); `source` (where the command comes from).

| id | Harness | Kind | Need | Min | Detected by | Install | Source |
|---|---|---|---|---|---|---|---|
| `pi` | pi | harness | required | 1.4.0 (`PI_MIN_VERSION`) | `pi` on the tabs' PATH or in `$PI_CODING_AGENT_DIR/bin`, `~/.pi/agent/bin`, else the login shell's `command -v pi` (`harness_installed`); version from its `package.json` | `curl --proto '=https' --proto-redir '=https' -fsSL https://pi.dev/install.sh \| sh` | pi README "Getting started", `docs/quickstart.md` |
| `pi-integration` | pi | built in | required | (pi 1.4.0) | `integrations/pi` in the build | — | §3 |
| `pi-subagents` | pi | third-party | recommended | 0.84.0 (GHSA-6v8j-6w28-2w8r) | `npm:pi-subagents…` in `~/.pi/agent/settings.json` `packages`; version from `~/.pi/agent/npm/node_modules/pi-subagents`, else the spec | `pi install npm:pi-subagents@0.84.0` | npmjs.com/package/pi-subagents; pin: the first version with the GHSA-6v8j-6w28-2w8r fix (nicobailon/pi-subagents advisory); `pi install`: pi `docs/cli.md` |
| `rpiv-todo` | pi | third-party | recommended | — | `npm:@juicesharp/rpiv-todo…` in `packages` | `pi install npm:@juicesharp/rpiv-todo@2.15.0` | npmjs.com/package/@juicesharp/rpiv-todo; pin: a version in daily use; no advisories (juicesharp/rpiv-mono) |
| `pi-ask-user` | pi | third-party | recommended | — | `npm:pi-ask-user…` in `packages` | `pi install npm:pi-ask-user@0.17.0` | npmjs.com/package/pi-ask-user; pin: a version in daily use; no advisories (edlsh/pi-ask-user) |
| `pi-web-access` | pi | third-party | recommended | 0.24.1 (GHSA-8phw-6qw6-xhq6) | `npm:pi-web-access…` in `packages` | `pi install npm:pi-web-access@0.47.0` | npmjs.com/package/pi-web-access; pin: npm's latest on 2026-11-09; minimum: the GHSA-8phw-6qw6-xhq6 fix (nicobailon/pi-web-access advisory, ≤ 0.24.0) |
| `rpiv-btw` | pi | third-party | recommended | — | `npm:@juicesharp/rpiv-btw…` in `packages` | `pi install npm:@juicesharp/rpiv-btw@2.15.0` | npmjs.com/package/@juicesharp/rpiv-btw; pin: a version in daily use; no advisories (juicesharp/rpiv-mono) |
| `antigravity` | pi | third-party | recommended | 1.5.1 (`AGY_MIN_VERSION`) | the path `/antigravity path` saved in `<data dir>/antigravity/accounts.json` when it is an executable file, else `agy` on the tabs' PATH (`agy_detect`, as `lib/acp.ts` `findAgy`); version from `agy-seen.json`, which the extension writes when agy reports it, trusted only while the binary's size and mtime match. Never run | macOS, in Settings only: **Install agy…** when missing (nothing at `~/.local/bin/agy`), **Update agy…** when the agy found is `~/.local/bin/agy` and below `AGY_RECOMMENDED_VERSION`; `install_agy` (below the table); else "install agy 1.5.25+" and Google's link | antigravity.google/docs/getting-started, antigravity.google/cli/install.sh |
| `claude` | Claude Code | harness | required | 2.1.295 (`CLAUDE_MIN_VERSION`) | `claude` on the tabs' PATH or in `~/.local/bin`, `~/.claude/local`, else the login shell's `command -v claude`; version from where it links (`claude_version_of`) | `curl --proto '=https' --proto-redir '=https' -fsSL https://claude.ai/install.sh \| bash` | code.claude.com/docs/en/setup, "Native Install (Recommended)" |
| `claude-plugin` | Claude Code | built in | required | (Claude 2.1.295) | `integrations/claude-code` in the build | — | §5 |
| `codex` | Codex | harness | required | 0.163.0 (`CODEX_MIN_VERSION`) | `codex` on the tabs' PATH, else the login shell's `command -v codex`; version from where it links (the npm package's `package.json`, Homebrew's `Caskroom/codex/<v>/`, Codex's installer's `releases/<v>-<target>/`), else `codex --version` under a throwaway `CODEX_HOME` (`codex_version_of`); signed in: `codex login status` per Codex home (exit 1 = signed out, a note), run on a worker | `npm install -g @openai/codex@latest` | github.com/openai/codex README |
| `agy` | Antigravity | harness | required | 1.5.1 (`AGY_MIN_VERSION`) | `agy` via `agy_detect` (configured `agyPath`, tabs' PATH), `~/.local/bin/agy`, else the login shell's `command -v agy`; version from `agy-seen.json` (`agy_seen_version`). Never run | macOS, in Settings only: **Install agy…** / **Update agy…** (`agy_install.odin`, shared with `antigravity`); else "install agy 1.5.25+" and Google's link | antigravity.google/docs/getting-started, antigravity.google/cli/install.sh |
| `copilot` | Copilot | harness | required | 1.0.119 (`COPILOT_MIN_VERSION`) | `copilot` on the tabs' PATH or `~/.local/bin/copilot`, else the login shell's `command -v copilot`; version from Homebrew Caskroom/Cellar or npm `@github/copilot` `package.json` (`copilot_version_of`). Never run | `brew install --cask copilot-cli` (updates via Homebrew or npm/bun/pnpm) | github.com/github/copilot-cli |

Why these: pi-subagents and rpiv-todo feed the bundled `panels` extension's Crew and Todos
panels (§3); without them those panels stay empty. pi-ask-user (an `ask_user` tool), pi-web-access
(web search and fetching) and rpiv-btw (`/btw` side questions) are the tools we recommend with pi.
Each install is pinned to an exact version; advisories were checked on GitHub (the global advisory
database and each package's repository) when the pin was set. Claude Code needs nothing
third-party: its plugin is sh and Deckhand's own CLI and loads with every Claude tab, so its
Recommended list is empty and the sheet says "Nothing else to install". Codex needs nothing
either: its hooks are Deckhand's own CLI, passed per run (§5a).

**Install agy…** ([`src/core/agy_install.odin`](../src/core/agy_install.odin); its header has the
detail). Google's installer (antigravity.google/cli/install.sh) reads a manifest, downloads a
tarball, checks its SHA-512, copies the one member `antigravity` to `~/.local/bin/agy`, removes
the quarantine flag and runs `agy install` (which edits shell profiles). Deckhand does the first
four with more checks and never the last, nor runs agy at all: on macOS only, on the user's click
on the Settings row and the bar's confirmation (`install_agy`, `User_Here`, `force_ask`), a worker
fetches `https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/<platform>.json`
(curl, https only, no redirects, 16 KiB at most), reads `{version, url, sha512}` strictly (version
`N.N.N` and at least `AGY_MIN_VERSION`; an update's newer than the installed one; sha512 128 hex;
the URL exactly `https://storage.googleapis.com/antigravity-public/antigravity-cli/<version>-<digits>/<darwin-arm|darwin-x64>/cli_mac_<arm64|x64>.tar.gz`,
t3code's check), downloads it (512 MB at most) into a private folder (mkdtemp, 0700) inside
`~/.local/bin` (the same volume, so the last step is one link or rename), checks the SHA-512,
lists the tarball (exactly one regular-file member, `antigravity`), extracts that member alone
(`--no-same-owner --no-xattrs --no-acls --no-fflags --no-mac-metadata`, a file size limit) and
checks it by lstat, then `codesign --verify --strict` with Google's Developer ID requirement
(leaf OU `EQHXZ8M8AV`), `codesign -dvv` (first Authority `Developer ID Application: Google LLC
(EQHXZ8M8AV)`, TeamIdentifier `EQHXZ8M8AV`) and `spctl -a -vv -t install` (accepted, `source=Notarized
Developer ID`), and only then removes the quarantine flag, sets 0755 and puts it in place: an
install by link(2) (never over a file that appeared meanwhile), an update by rename(2) over the
regular file it found, unchanged since the click (size, mtime). The private folder is removed on
every path; any failure leaves `~/.local/bin/agy` as it was and puts the reason on the row and in
a toast. Afterwards the core writes `<data dir>/antigravity/agy-seen.json` as the extension's
`noteAgySeen` does (path, size, mtime in seconds, version; 0600, temp + rename), so the row shows
the version without running agy, and never `accounts.json`. When `~/.local/bin` is not on the
tabs' PATH (`agy_install_dir_on_path`) the row says to set agy's path with `/antigravity path`.
Update agy… is offered only for `~/.local/bin/agy` itself (a regular file, not a link) older
than `AGY_RECOMMENDED_VERSION`. Test mode never downloads from Google:
`DECKHAND_TEST_AGY_RELEASE` (a `file:` release folder) and `DECKHAND_TEST_AGY_BIN_DIR` (the folder
in place of `~/.local/bin`) must both be set or nothing is offered, and `DECKHAND_TEST_AGY_SIGNED=1`
stands in for the signature verdict (scene `harness-setup`, run 5); the unit tests
(`src/core/agy_install_test.odin`) check every refusal against fixtures, the real codesign
refusing unsigned, ad-hoc and Apple-signed binaries.

**States** (`Harness_Item_State`) and what each shows:

| State | When | Shows |
|---|---|---|
| `missing` | a harness not found; a third-party item not in pi's own `settings.json` `packages` (a project's `.pi/settings.json` listing is only noted: a cloned repo never makes a package found) | Not installed, the install command, **Install**. A missing harness is one collapsed line |
| `too_old` | a known version below `min_version`, pi's own or a project's `.pi/settings.json` npm pin (that one: a note to change it there, nothing run) | the version, the update command, **Update** (runnable layouts) or **Copy** |
| `ok` | found, new enough, or its version unknown (never "too old" on a guess) | ✓, the version and layout |
| `unchecked` | a pi package from a `git:` or local-path source in pi's own settings: its version cannot be checked | ? Found, version not checked; no Install (another copy would be a second one) |
| `unchecked` (a harness's row) | the harness not found by stat while the login shell is still being asked (`command -v <name>`): New session still offers it; the row is made again when the shell answers | Looking in the login shell… |
| `built_in` | Deckhand's own integration, in the build | ✓ Built in |
| `not_loaded` | in the build but pi is older than 1.4.0, or not in the build | why |
| `needs_harness` | a third-party item whose harness is missing or too old | Needs pi first |

The checklist is looked at again when the sheet opens, on Settings' **Refresh**, after Refresh
shell environment, and when a run ends; after Refresh shell environment and a run's end the cached
`harness_installed` answers are dropped too, the login shell's included (after a run's end, pi's
version is probed again as well), and a tab whose command exits 127 (not found) drops its own.

**Whether a harness is installed** (`harness_installed`, `src/core/harness.odin`) is checked in the order a tab's own command finds it: the PATH new tabs get, then the folders its
own installer uses (`harness_folders`: pi's `$PI_CODING_AGENT_DIR/bin` and `~/.pi/agent/bin`,
Claude Code’s `~/.local/bin` and `~/.claude/local`, `~/.local/bin` for agy and Copilot, none for Codex; the same ones `PI_TAB_CMD` and
`CLAUDE_TAB_CMD` fall back to), then the Node version managers' folders read from disk
(`src/core/harness_node.odin`: nvm's under `$NVM_DIR` or `~/.nvm`, its default alias's version
first, so nvm loaded lazily from `.zshrc` is found; fnm's default alias and versions), then the
login shell's `command -v <name>` on a worker (at most 10 s), so one that only a `.zprofile` puts
on PATH (asdf, mise, pnpm) is found. The shell's answer is the last line of its output that is an
absolute path (rc and logout noise around it); a shell function or alias does not count. Stat,
`access(X_OK)`, reading alias files and `command -v` only: a harness, nvm, fnm or node is never run
to find it. Until the shell answers, the harness counts as there. Only a clean "no" says it is
missing (`command -v`'s exit 1, or a path that is not a runnable binary); a timeout, a signal, any
other exit or exit 0 naming no path is unknown: never cached, the harness counts as there, and the
shell is asked again later (after 15 s, doubling to 5 min; a recheck resets it). What is cached has
its folder's links resolved, so fnm's per-shell folder (`fnm_multishells/<id>`), which goes away
with its shell, becomes the install it points to.

**Which binary a tab starts.** Each start decides its binary once (`harness_path`: by stat, else
what the login shell named) and uses it for both its version checks (Codex's minimum, pi's `-e`
rule) and what the tab runs: the command gets that folder (`_dh_found=<dir>`, `harness_found_sh`)
and puts it first on PATH (the node next to it comes too). A Codex start with no binary to check
(the login shell still asked, or no clear answer) does not start: the tab says why.

**Versions** are read from where the binary links, per harness (`harness_version_of`). A Volta shim
(`~/.volta/bin/<name>` -> `volta-shim`) is read through the package Volta installed
(`tools/image/packages/<package>/lib/node_modules/<package>`), and with none there it has no
version. That is Volta's default copy: in a project whose `package.json` depends on the same
package, Volta's shim runs the project's own copy instead, which Deckhand does not read, so the
version shown can differ from the one that tab runs. Nothing is run for a version, with one
exception: a Codex install whose layout Deckhand does not recognise (a plain `~/.local/bin/codex`
from Codex's older installer) gets `codex --version` run once per binary, with a throwaway
`CODEX_HOME` (`codex_version_run`, [CODEX.md §5](CODEX.md#5-installed-version-signed-in)); never
for a Volta shim, and never to find Codex. Test mode never looks at PATH (`detect_path`) or asks
the login shell (unless `DECKHAND_REAL_PI=1`), only the fake HOME's install folders; unit tests ask
the login shell only when a test turns `harness_lookup_in_unit_tests` on.

### Other machines

With Machines over SSH, each machine's core checks its own
harnesses with this manifest. This Mac shows that machine's checklist read-only under Settings ›
Machines (`<machine>: <item>`, its state, the version found there and the command to run there,
with **Copy**; at most 16 rows, the text cleaned: `machines[].checklist` in the state snapshot,
PROTOCOL.md §5a). No harness is installed on another machine from here (`machine_install` installs
only Deckhand’s core).

Remote new sessions offer pi, Claude Code and Codex when listed as found (`ok`, `too_old`
or `unchecked`; pi alone before the checklist arrives). Codex also requires `codex_tabs` in
the remote core’s hello. Standalone Antigravity and Copilot tabs are local only. Remote tabs
use that machine’s accounts, folders and flags, never this Mac’s (`machine_harnesses` in
`src/core/harness.odin`). **Continue this conversation on _machine_** moves pi conversations only,
from this Mac outward (GUIDE.md, [Projects, sessions and chats](GUIDE.md#projects-sessions-and-chats)).

## 6a. Harness-rule overlays

Open **Settings → Harnesses → Install rules** to review overrides.

`src/core/harness_overlay.odin` (`harness_overlay_list`, `harness_overlay_set`,
`harness_overlay_approve`, `harness_overlay_remove`) lets the local user or an approved mod with the
`harness_overlay` capability extend `HARNESS_MANIFEST` rows with tighter minimum version pins,
install/update command overrides, and status-mapping rules. Overlays persist in
`<data dir>/harness-overlays.json` (`0600` atomic write). Mod-owned overlays are skipped whenever
`!mods_active()` and automatically deactivated when their owning mod is disabled, blamed, reverted
or archived.

Three unconditional guards apply regardless of the Safety Dial:

1. **Literal expanded install/update commands.** `install_cmd` and `update_cmd` are sanitized and
   expanded before storage, flagged `install_literal` / `update_literal` on the effective
   `Harness_Row`, and recorded verbatim in the ledger `diff_summary` and notification.
2. **Tighten-only `min_version` pins.** Strict `major.minor.patch` semver (aligned with
   `version_triple`) is checked against both the built-in `Harness_Row.min_version` and any active
   overlay pin for `(harness, row_id)`; loosening below either is refused.
3. **No status downgrade.** Wired into `status_apply` (`src/core/agent_status.odin` →
   `harness_overlay_eval_status`), an overlay status rule can never downgrade an active, working,
   waiting or error core status (`working`, `progress`, `waiting`, `permission`, `question`, `auth`,
   `error`) to `idle`, `none`, `done` or `exited`.

## 6b. Cross-harness Atlas integration

The core separates **instructions**, **memory** and **skills**. With Agent memory on,
participating integrations receive scoped Loaded context (`memory_loaded`). Managed
instructions do not require Agent memory. Skills depend on activation, project, harness
and model; a model-scoped skill is eligible for recall, not a global export.

- pi loads the memory extension; Claude Code and Codex receive session hooks.
- Managed Antigravity profiles link to `<data dir>/harness-skills/agy-plugin/`. pi’s
  Antigravity route uses `DECKHAND_AGY_ACP=1` to avoid duplicate native skill injection.
- Copilot loads `copilot-plugin/` and project-scoped `copilot-projects/<hash>/` under
  `<data dir>/harness-skills/` with repeated `--plugin-dir` flags.

See [Atlas storage and permissions](ATLAS.md#6a-memory-and-customizations) for the search
index, approval rules and change history.

## 7. Install and update

For agy use [Install agy…](#6-the-harness-manifest). Copilot uses `brew install --cask copilot-cli`
and supports Homebrew and npm/bun/pnpm updates. For the three CLIs below,
`src/core/harness_install.odin` works out a harness’s
layout from where its binary links to, without running it (`install_layout`).

| Layout (by real path) | pi | Claude Code | Codex | Runs after a click? |
|---|---|---|---|---|
| official installer (pi: under `~/.pi/agent`; Claude: `…/claude/versions/`; Codex: `…/packages/standalone/releases/`) | `pi update --self` | `claude update` | its installer again, `curl -fsSL https://chatgpt.com/codex/install.sh \| sh` | pi, Claude: yes; Codex: shown only (to copy) |
| npm global (`/node_modules/`, Homebrew's node too) | `pi update --self` | `npm install -g @anthropic-ai/claude-code@latest` | `npm install -g @openai/codex@latest` | yes, when its `node_modules` is writable (no `sudo`) |
| Homebrew (`/Caskroom/`, `/Cellar/`) | none named (no pi formula is known) | `brew upgrade --cask claude-code` (or `claude-code@latest`) | `brew upgrade --cask codex` | Claude, Codex: yes; pi: shown only |
| bun (`/.bun/`, `/install/global/node_modules/`) | `pi update --self` | `bun add -g @anthropic-ai/claude-code@latest` | `bun add -g @openai/codex@latest` | yes |
| pnpm (`/pnpm/`, `/.pnpm/`) | `pi update --self` | `pnpm add -g @anthropic-ai/claude-code@latest` | `pnpm add -g @openai/codex@latest` | yes |
| yarn (`/yarn/`, `/.yarn/`) | `pi update --self` | none named | none named | shown only |
| nix (`/nix/store/`) | `nix profile upgrade pi` (pi `docs/quickstart.md`) | none named | none named | shown only |
| mise (`/mise/installs/`) | none named | none named | none named | shown only |
| unknown | `pi update --self` | `claude update` | none named | shown only |

The table gives the command's shape; the one shown and run is aimed at the copy Deckhand detected
(`harness_plan`): the detected binary by absolute path (`/Users/me/.pi/agent/bin/pi update
--self`, `/Users/me/.local/bin/claude update`), and for brew, npm, bun and pnpm the package manager
next to that copy's prefix (`<prefix>/bin/npm install -g --prefix <prefix> …`; a prefix it cannot place shows as `PREFIX`, `<prefix>/bin/brew`,
`<bun root>/bin/bun`, `<PNPM_HOME>/pnpm`), never whichever one the login shell finds first. No
package manager there, or an npm prefix (`lib/node_modules` and `bin`) that is not writable: shown
only. The pm's folder goes first on PATH for the run, so `pi update --self` uses it too.

`pi update --self` updates pi only (not its packages) and handles pi's own installer, npm, bun,
pnpm and yarn; a user's `selfUpdateCommand`/`PI_SELF_UPDATE_COMMAND` runs through it.
`claude_update_command` (the Claude version bar) takes its command from the same table.
A third-party pi package updates with `<detected pi> install npm:<name>@<pin>`, whatever pi's
layout. The version bar keeps bare names (`harness_update_bare`), as a user types them.

**Running one.** Only the user's click on **Install** or **Update**, one run at a time, in a
terminal on the setup sheet's first step: the command shows before the click (on the row) and at
the top of the output; the keyboard is the terminal's while it runs and shows (⌃C stops it; ⌘Q still works;
Enter is ignored for a second after the click, so the habitual Enter cannot answer a prompt);
the sheet is modal until it ends: nothing moves the keyboard off it, an agent or the user's own
menus (`set_focus`, closing the sheet, a job sheet are refused; anything else is undone on the next
frame, back on the run's step), so its terminal and ⌃C stay reachable. Settings' **Install…**/**Update…** open that step. The
script (`harness_run_script`) runs in the login shell (`/bin/sh` for fish and co., as Deckhand's
other scripts), sets `pipefail` where the shell has it, and for a harness install first stops if
`command -v <name>` or the installer's own folder (`$PI_CODING_AGENT_DIR/bin`, a leading `~`
expanded as pi does) finds one: never a second copy. An update first checks that the detected
binary is still there and still links to the same file, by `/bin/realpath` (one on PATH only if
that is missing), with the login shell's own PATH (the run's PATH is set just before the command);
no realpath, no answer from it, or another file: it refuses and prints both paths. `command -v`
finding another copy is only noted. Never `sudo`:
the run's PATH starts with a temp folder whose `sudo` prints "Deckhand doesn't run sudo; run this
yourself: <command>" and exits 1, and `SUDO_ASKPASS=/usr/bin/false`; if that folder or its
executable `sudo` cannot be made, the run does not start. Leftover folders go at quit (this
Deckhand's) and at start (those whose Deckhand is gone, owned by the user). (A tool that calls
`/usr/bin/sudo` by absolute path gets past the shim and then asks in the terminal, where nothing
answers for the user.) The curl installers add `--proto '=https' --proto-redir '=https'` to the
official command.
`pi install` writes pi's own `settings.json`: that is pi's package manager doing it on the user's
click; Deckhand itself only reads it.

**Test mode** never runs a real install: `DECKHAND_INSTALL_CMD` stands in and gets the item's id and
the exact command as `"$@"` (`tests/scripts/fake-install.sh`); without it the run prints a refusal
and exits 127, and Deckhand's stderr says "test mode: refusing to run the real install command".
Afterwards the existing "restart N idle tabs" bars take over for tabs on the old version.

## 9. Not verified without a real pi

The integration's tests never start pi. These still need a check against a real pi (Codex's
open checks are in [CODEX.md](CODEX.md), "How it was tested"):

- the bundled extensions loading from `-e <dir>` (a folder with `index.ts`, next to a
  `package.json` with `"type": "module"`), on pi 1.5.0 and on 1.4.0 (the minimum);
- the bridge connecting and reporting with `DECKHAND_*` (`bridge-e2e.sh`, `home-e2e.sh`);
- `-e` extensions reloading on `/deckhand-reload` (the code suggests yes);
- whether a Homebrew formula for pi exists;
- the optional extensions under a real pi: shell's tools, widget and Shells panel, guardrails'
  ask dialog and pi's conflict reports for the shell tools;
- Atlas with `--skill`: `deckhand-desk` listed (pi's `loadSkills` is tested, the CLI path is not).
- Antigravity against a real agy (none was available): the sign-in, accounts, profiles, models,
  streaming, cancel and resume are tested against a stand-in only (where agy 1.5.18 stores and
  reads a sign-in was checked against the real agy with throwaway profiles, §3a; a completed
  second-account sign-in was not); one offline pi 1.5.2 print run with no
  credentials used the provider against the stand-in (two turns, one agy session). `/model`
  listing the models published after start, and the TUI's status line, are unchecked in a real pi.
