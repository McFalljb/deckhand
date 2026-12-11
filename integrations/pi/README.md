# Deckhand's pi integration

What makes pi feel native in Deckhand's **pi tabs** and lets **Atlas** drive Deckhand. Deckhand
ships this folder inside `Deckhand.app` (`Contents/Resources/pi`) and starts every pi tab with
one `-e <folder>/extensions/<name>` per extension in `extensions.json` (the required ones, and
optional ones the user turned on, in that order). `-e` loads them for that run only: nothing is
written to `~/.pi`, and pi outside Deckhand runs exactly as before. It needs pi 1.4.0 or newer (`PI_MIN_VERSION`; an older pi starts without it)
([docs/HARNESSES.md](../../docs/HARNESSES.md), the design).

| Extension | What it does | Active when |
|---|---|---|
| `bridge` | The tab's connection to Deckhand ([docs/PROTOCOL.md](../../docs/PROTOCOL.md) §4): `pi.session`, `pi.status`, `pi.prompt`, `pi.wait_idle`, `pi.reload` (`/deckhand-reload`), comments (`pi.attach`, the `input` hook), panels (`panel.set`), and other extensions' commands over its connection | `DECKHAND_SOCKET` + `DECKHAND_TOKEN`, interactive TUI |
| `desk` | Atlas's tools: `desk_state`, `desk_run`, `desk_prompt`, `desk_wait`, `desk_watch`, `desk_events`, `app_call`, `app_screenshot`, `app_input`, `app_events` | also `DECKHAND_CONTROL_TOKEN` (Home only, in the TUI; and an `access: full` job run, JSON mode with `DECKHAND_JOB`) |
| `browser` | `browser_*` (read and act), `desk_show` (show the user a file in a tab next to the pi tab: Markdown rendered, others in the editor) and a pi tab's `app_*` tools, for its own session's tabs | `DECKHAND_SOCKET` + `DECKHAND_TOKEN`, TUI |
| `panels` | The Todos (rpiv-todo), Subagents (pi-subagents) and Shells (`kit:shell:rows`) panels | `DECKHAND_SOCKET` + `DECKHAND_TOKEN`, TUI |
| `antigravity` | Google Antigravity through the user's own `agy acp` (ACP): a provider per account (`antigravity`, `antigravity-<name>`, each with its own agy profile and sign-in method) and their models in `/model`, `/antigravity` (status, add, login, logout, remove, models, approvals, path; `/antigravity login` alone signs in the default account); bridges all active non-built-in pi extension tools (`browser_*`, `desk_show`, `app_*`, `desk_*`, `shell`, `todo`, `subagent`, etc.) into agy via a local MCP server (`lib/agy-mcp.ts`, `deckhand-pi`) and forwards pi skills and extension prompt sections; the `antigravity` tool (hand a self-contained task to a fresh agy session; agy says whether an account is signed in, never a file check); the default account signs in and runs in agy's keychain, the others in their own profiles; agy's approvals answered as pi's own tools are (allowed once; guardrails rules, read-only and actual credential files as in `lib/agy-approvals.ts`; `/antigravity approvals ask` confirms everything; [HARNESSES.md §3a](../../docs/HARNESSES.md#3a-antigravity-in-pi-tabs-preview)) | an agy binary found (the path set by `/antigravity path`, else `agy` on `PATH`); otherwise only `/antigravity` (where to get agy; setting its path turns the rest on in the same session) |
| `guardrails` | Optional, on by default. pi-kit's guardrails: the user's ask/block rules on shell commands (pi-kit's config files), read-only with `PI_KIT_READONLY=1`, secrets redacted from tool output, `/guardrails`; and, even when stepped back, sibling tool calls of one message (`lib/tool-batch.ts`): a built-in `read` that hits ENOENT while an earlier sibling `bash` naming the path (as a whole path) runs waits for it (until it ends, or Esc) and reads again with the session's image setting, a `subagent` whose missing `cwd` (a per-task one resolved against the call's) such a `bash` names is blocked with a re-issue note (its `tool_call` runs before any sibling starts, so it cannot wait), and a `subagent` whose `{tasks|chain, task}` or `args` is over 15 KB has its largest task texts (over 512 bytes, with no `{task}`/`{previous}`/`{outputs.<name>}` placeholder; `chain[].parallel[]` included) moved until it fits to 0600 brief files in `$TMPDIR/deckhand-briefs/<session id>/` (pruned after 7 days at session start); nothing for a call or item on another `machine` | always; steps back for another guardrails (below) |
| `shell` | Optional, on by default. pi-kit's shell: `bash_bg`, `monitor`, `wake_later`, `shell_stop`, `shell_list`, `/shells`; rows on `kit:shell:rows` (the Shells panel, the bridge's blockers); a `pi-subagents` background-work provider, so `bg_wait` blocks until a running `bash_bg` task ends (listed only while a `bg_wait` call is open, never a task under a `monitor`; notices held meanwhile go into the run as one steer when it returns) | not in read-only sessions |
| `agents` | Optional, on by default. Registers `deckhand.worker`, `deckhand.reviewer`, `deckhand.researcher` and `deckhand.simplifier` with `pi-subagents` (`pi-subagents:runtime-agent-register:v1`), loading optional 1-file role profiles from `<PI_KIT_NOTES_DIR>/instructions/agents/{worker,reviewer,researcher,simplifier}.md` (32 KiB cap, symlink-safe, redacted, frontmatter stripped, code-owned tools/guardrails/runtime footer, live-refreshed on `before_agent_start`; a name one of pi-subagents' own agent files (in `~/.pi/agent/agents`, `~/.agents`, `agentScanDirs`, `PI_SUBAGENT_EXTRA_AGENT_DIRS` or a pi package, and in a trusted project its `.pi/agents` / `.agents`, settings and packages) already uses as its name or an alias is left to that file and reported once, since registering both makes pi-subagents fail every `subagent` call), and loads bundled skills (`delegate`, `adversarial-review`, `research`, `simplify`, `worktree-discipline`) and prompts (`/delegate`, `/review`, `/research`, `/simplify`) | `pi-subagents` installed (no-ops otherwise) |
| `model-rules` | Optional, on by default. Adds `rules/gpt.md` (or `<agent-dir>/rules/gpt.md`) as `<gpt_rules>` on GPT models; steps back if `gpt_rules` is already set | GPT models |
| `memory` | Optional, on by default. Shared Atlas memory (`memory_search`, `memory_open`, `memory_read`, `memory_note`, `memory_update`, `memory_write`, `remember`, `papercut_report`, `skill_list`, `skill_write`), frozen startup snapshot / prompt-time recall, top-level `tool_result` error-fix recall (capped at 3/session), automatic `SKILL.md` usage tracking, and core's runtime policies (loop-breakers on `tool_result`; vetted `command_guard` rules on a foreground `bash` `tool_call`, never blocking: each hit is recorded with core first and nudges only if core's reply allows it; a shadow hit is only recorded; `no_foreground_sleep` is backtested with `scripts/policy-backtest.mjs`); in `pi-subagents` children, skips tools and policy nudges and injects only a core-gated, frozen, read-only worker brief (`<= 1,500` chars) when connected to core with Atlas learning enabled | `PI_KIT_NOTES_DIR` set or connected to core; core-gated brief only in `pi-subagents` children |
| `notes` | Optional, off by default. pi-kit's notes reminder: past `PI_KIT_NOTES_REMIND_PERCENT` (75) of the context, one note to update the session note (in `PI_KIT_NOTES_DIR` when set) | not in pi-subagents children |
| `action-items` | Optional, on by default. Non-blocking `action_item` tool for questions, choices, or clarifications persisted on the session branch and published via `action_items.set`; user answers (`pi.action_item_answer`) queue as `answered_pending` while working and deliver as one batched `followUp` custom message when the turn ends (or immediately when idle) | `DECKHAND_SOCKET` + `DECKHAND_TOKEN`, interactive TUI, not in a pi-subagents child (`lib/subagent-child.ts`) or `PI_KIT_READONLY=1` |

Optional ones are the user's switches under **Deckhand's pi extensions** (Settings › Harnesses & Accounts ›
pi; `extensions.json` `default` until chosen; only the user at this Mac changes them) and apply at
a tab's next start. `skills/deckhand-desk` is Atlas's desk
skill, passed with `--skill` to Atlas only. It has its own name because pi lists `--skill` paths
last and keeps the first skill of a name, so it cannot share pi-kit's `desk`.

Shared code is in `lib/`. It came from pi-kit (`extensions/desk-bridge`, `desk`, `desk-browser`,
`sidebar/rows.ts`, `guardrails/core.ts` → `guardrails.ts`, `shell/lines.ts` → `shell.ts`) and
keeps pi-kit's extension API usage. The differences:

- **Namespace.** `DECKHAND_*` variables (`DECKHAND_SOCKET`, `DECKHAND_TOKEN`,
  `DECKHAND_CONTROL_TOKEN`, `DECKHAND_SHOTS_DIR`), tokens kept under `Symbol.for("deckhand.*")`,
  internal events `deckhand:*` and the reload command `/deckhand-reload`. Deckhand no longer sets
  `PI_DESK_SOCKET`/`PI_DESK_TOKEN`/`PI_DESK_CONTROL_TOKEN` in pi tabs, so an installed pi-kit's
  desk extensions stay inert next to this copy.
- **Panels.** pi-kit's contract is kept: producers emit `kit:desk:panels`, the bridge emits
  `kit:desk:mode`, so pi-kit's sidebar keeps handing its panels over. Loaded first (`-e`), the
  bridge says the mode again once every `session_start` has run (`resources_discover`) and on
  `kit:desk:mode?`, for a producer that listens only once its own `session_start` ran. The bridge merges panels from
  several producers by name.
- **Stepping back** (`lib/claims.ts`): at session start `panels` emits `deckhand:capabilities?`;
  an extension that answers `deckhand:capabilities` `{capability: "panels:todos" |
  "panels:subagents" | "panels:shells", owner, version}` (then or later) takes that panel over (ours is cleared
  first: one empty copy), as does any other producer that publishes it with rows on
  `kit:desk:panels`.
- **Tool names.** pi refuses to start (exit 1) when two extensions register one tool or flag name
  while loading, so none of these does: tools are registered at `session_start`, which pi never
  checks, and at run time the first extension in load order (`-e`: ours) has the name. `desk` and
  `browser` keep theirs that way; `shell` registers only when no tool already loaded has one of its
  names (`lib/claims.ts` `loadedTools`), and `/shells` and `/guardrails` only when no copy of the
  command is loaded (pi would rename both `name:1`, `name:2`).
- **Hooks** (the optional ones): `guardrails` steps back on a `guardrails` claim or when pi-kit's
  `/guardrails` is registered (its entry file, by `sourceInfo.path`), and blocks a write or edit
  that would put this session's `[REDACTED]` marker into a file; `notes` drops its reminder when pi-kit's
  (`pi-kit-notes`) is on the branch since it became due, or on a `notes` claim; `shell` steps back
  whole next to pi-kit's shell (or any extension with one of its tool names): it registers and
  publishes nothing and says so in the tab, and the Shells panel shows the other's `kit:shell:rows`.
  Standing, it draws under its own keys (`deckhand-shell`) and tags its rows, so another producer's
  empty `kit:shell:rows` never clears the Shells panel or the blockers.
- **Environment.** Every extension takes the `DECKHAND_*` variables out of `process.env` when it
  loads and keeps them in memory (`lib/protocol.ts` `adoptEnv`), so the children pi spawns after
  that (its bash tool, `!` commands, the rest) inherit none of them; a reload or session switch
  finds them in memory. Children pi spawned before the integration loaded (its own package
  installs at startup) may still have inherited them.
  Deckhand sets them only for a pi that loads this integration. One stays: `memory` sets
  `DECKHAND_WORKER_BRIEF_FILE` (the path of a `0600` read-only worker brief, no secret) in
  `process.env` for pi-subagents' async runner, which pi-subagents spawns with a copy of it.
- **Subagent children.** `isSubagentChild()` (`lib/subagent-child.ts`) is the one test every
  extension uses: `PI_SUBAGENT_CHILD=1` and `PI_SUBAGENT_RUNNER_PID` equal to `process.pid` (or
  unset, as pi-subagents before 0.79 leaves it), true only in pi-subagents' async runner, which
  hosts the background children. A `pi` or `agy` a child
  runs from its bash inherits both variables with a pid of its own and is an ordinary session that
  never reads the brief. A local foreground child runs inside the parent pi and counts as the
  parent (docs/HARNESSES.md, "Subagent children").

Read-only jobs (`access: read`) run pi with `--tools read,grep,find,ls --exclude-tools mcp__* --no-mcp`,
which keeps every tool here away from the model. The bridge needs no tools: its status, waits and
comments are hooks. With `PI_KIT_READONLY=1`, `shell` registers nothing and `guardrails` (when on)
blocks edits, writes and mutating bash. A read-only session (`PI_KIT_READONLY=1` or a read-only
subagent) gets a private scratch folder, `$TMPDIR/deckhand-scratch/<session-id>` (0700), exported
as `DECKHAND_SCRATCH`; its bash may write there (redirects, `mkdir`, `rm`, plain-file `cp`, `touch`,
`tee`, only in the command's own shell; `lib/shell-scanner.ts`). Best effort, not a sandbox: interpreters and scripts can still write anywhere.

## Tests

`node --test --import ./test/subagent-env.ts test/unit.test.ts test/deckhand.test.ts test/kit.test.ts test/optional.test.ts test/conflicts.test.ts test/mode.test.ts test/antigravity.test.ts test/agy-approvals.test.ts test/agy-mcp.test.ts test/agents.test.ts test/memory.test.ts test/action-items.test.ts test/tool-batch.test.ts`
(Node 22.18 or newer strips the types; no `node_modules`, no pi). `./build.sh test` runs them.
`test/subagent-env.ts` starts each test process as one a subagent child started (the child marks
inherited, the runner's pid not its own; the outer `DECKHAND_WORKER_BRIEF_FILE` removed), so the
tests run the same inside a subagent and out; a test that wants a real child sets `SUBAGENT_CHILD`.
They never start pi, or a real agy: `antigravity.test.ts` drives the ACP client, sign-in and provider
against `test/fake-agy.mjs`, a stand-in agy, and `agy-approvals.test.ts` the approvals. `kit.test.ts` is pi-kit's tests of the guardrails and shell code;
`conflicts.test.ts` loads the extensions into a model of pi's own name rules (`test/pi-rules.ts`,
from pi's source: a tool or flag name registered by two extensions while loading stops pi).
`mode.test.ts` loads the bridge and a stand-in sidebar into that model against a fake Deckhand on a
unix socket (`kit:desk:mode` reaches a sidebar that gets ready late, by the time every `session_start` has run).
`PI_KIT_DIR=<a pi-kit checkout>` adds the overlap tests (`optional.test.ts`, `conflicts.test.ts`, `mode.test.ts`),
which load pi-kit's own extensions next to ours.
