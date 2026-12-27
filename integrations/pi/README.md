# Deckhand's pi integration

Deckhand loads these extensions for [pi tabs](../../docs/GUIDE.md#pi-in-deckhand) and Atlas.
You don't need to install them in `~/.pi`. They don't change how pi runs outside Deckhand.

1. Check **Settings → Harnesses → pi**. Use **pi 1.4.0 or newer** (`PI_MIN_VERSION`);
   an older pi starts without the integration. After updating, restart the tab.
2. Start **New session** with pi in your project. Use `/login` in the tab if needed.
3. Ask pi to show you a file (`desk_show`), or open a [browser tab](../../docs/BROWSER.md)
   in that session and **Annotate** a page. Send a normal message, not a slash command,
   to include your comments.

To change optional extensions, use **Deckhand’s pi extensions** on the same settings page
on your Mac. Changes apply at the tab's next start. For example, enable `shell` for background
work and `/shells`. The `agents` extension needs `pi-subagents` for its Crew roles.

## Rust core (protocol v2)

Load `-e <folder>/extensions/core` **instead of** the v1 entries below. The launcher gives a process
its own `DECKHAND_SOCKET` and `DECKHAND_TOKEN`; an in-process host must pass each agent's identity
explicitly. The extension keeps a single link across reloads and reports the tools Pi actually
registered. The core starts agents, selects their profiles and supplies startup context. The shell
profile uses `bg_shell`, `bg_control` and `wait`; in a no-shell session the CLI's restricted line
parser serves `deckhand_read` and `deckhand_run`. `node scripts/share-link.mjs` packages the link,
profile and resources together. `scripts/test-js.sh pi` tests with stand-ins, not a running Pi.

## Extension reference (v1)

Deckhand passes `-e <folder>/extensions/<name>` for each required or enabled extension in
`extensions.json` order, for that run only. The manifest supplies defaults until you choose.
See [the integration design](../../docs/HARNESSES.md).

| Extension | What it does | Active when |
|---|---|---|
| `bridge` | The tab's connection to Deckhand ([docs/PROTOCOL.md](../../docs/PROTOCOL.md) §4): `pi.session`, `pi.status`, `pi.prompt`, `pi.wait_idle`, `pi.reload` (`/deckhand-reload`), comments (`pi.attach`, the `input` hook), panels (`panel.set`), and other extensions' commands over its connection | `DECKHAND_SOCKET` + `DECKHAND_TOKEN`, interactive TUI |
| `desk` | Atlas's tools: `desk_state`, `desk_run`, `desk_prompt`, `desk_wait`, `desk_watch`, `desk_events`, `app_call`, `app_screenshot`, `app_input`, `app_events` | also `DECKHAND_CONTROL_TOKEN` (Home only, in the TUI; and an `access: full` job run, JSON mode with `DECKHAND_JOB`) |
| `browser` | `browser_*` (read and act), `desk_show` (show the user a file in a tab next to the pi tab: Markdown rendered, others in the editor) and a pi tab's `app_*` tools, for its own session's tabs | `DECKHAND_SOCKET` + `DECKHAND_TOKEN`, TUI |
| `panels` | The Todos (rpiv-todo), Crew (pi-subagents) and Shells (`kit:shell:rows`) panels | `DECKHAND_SOCKET` + `DECKHAND_TOKEN`, TUI |
| `antigravity` | Google Antigravity through the user's own `agy acp` (ACP): a provider per account (`antigravity`, `antigravity-<name>`, each with its own agy profile and sign-in method) and their models in `/model`, `/antigravity` (status, add, login, logout, remove, models, approvals, path; `/antigravity login` alone signs in the default account); bridges all active non-built-in pi extension tools (`browser_*`, `desk_show`, `app_*`, `desk_*`, `shell`, `todo`, `subagent`, etc.) into agy via a local MCP server (`lib/agy-mcp.ts`, `deckhand-pi`) and forwards pi skills and extension prompt sections; the `antigravity` tool (hand a self-contained task to a fresh agy session; agy says whether an account is signed in, never a file check); the default account signs in and runs in agy's keychain, the others in their own profiles; agy's approvals answered as pi's own tools are (allowed once; guardrails rules, read-only and actual credential files as in `lib/agy-approvals.ts`; `/antigravity approvals ask` confirms everything; [HARNESSES.md §3a](../../docs/HARNESSES.md#3a-antigravity-in-pi-tabs-preview)) | an agy binary found (the path set by `/antigravity path`, else `agy` on `PATH`); otherwise only `/antigravity` (where to get agy; setting its path turns the rest on in the same session) |
| `guardrails` | Optional, on by default. The user's ask/block rules on shell commands (`<agent-dir>/extensions/guardrails/config.json`, a project's `.pi/guardrails.json`), read-only with `PI_KIT_READONLY=1` (writes only in the scratch folder, below), secrets redacted from tool output, `/guardrails`; and, even when stepped back, sibling tool calls of one message (`lib/tool-batch.ts`): a built-in `read` that hits ENOENT while an earlier sibling `bash` naming the path (as a whole path) runs waits for it (until it ends, or Esc) and reads again with the session's image setting, a `subagent` whose missing `cwd` (a per-task one resolved against the call's) such a `bash` names is blocked with a re-issue note (its `tool_call` runs before any sibling starts, so it cannot wait), and a `subagent` whose `{tasks|chain, task}` or `args` is over 15 KB has its largest task texts (over 512 bytes, with no `{task}`/`{previous}`/`{outputs.<name>}` placeholder; `chain[].parallel[]` included) moved until it fits to 0600 brief files in `$TMPDIR/deckhand-briefs/<session id>/` (pruned after 7 days at session start); nothing for a call or item on another `machine` | always; steps back for another guardrails (below) |
| `shell` | Optional, on by default. `bash_bg`, `monitor`, `wake_later`, `shell_stop`, `shell_list`, `/shells`; rows on `kit:shell:rows` (the Shells panel, the bridge's blockers); a `pi-subagents` background-work provider, so `subagent_wait` (and legacy `bg_wait`) blocks until a running `bash_bg` task ends (listed only while a wait call is open, never a task under a `monitor`; notices held meanwhile go into the run as one steer when it returns) | not in read-only sessions |
| `agents` | Optional, on by default. Registers `deckhand.worker`, `deckhand.reviewer`, `deckhand.researcher` and `deckhand.simplifier` with `pi-subagents` (`pi-subagents:runtime-agent-register:v1`), loading optional 1-file role profiles from `<PI_KIT_NOTES_DIR>/instructions/agents/{worker,reviewer,researcher,simplifier}.md` (32 KiB cap, symlink-safe, redacted, frontmatter stripped, code-owned tools/guardrails/runtime footer, live-refreshed on `before_agent_start`; a name one of pi-subagents' own agent files (in `~/.pi/agent/agents`, `~/.agents`, `agentScanDirs`, `PI_SUBAGENT_EXTRA_AGENT_DIRS` or a pi package, and in a trusted project its `.pi/agents` / `.agents`, settings and packages) already uses as its name or an alias is left to that file and reported once, since registering both makes pi-subagents fail every `subagent` call), and loads bundled skills (`delegate`, `adversarial-review`, `research`, `simplify`, `worktree-discipline`) and prompts (`/delegate`, `/review`, `/research`, `/simplify`) | `pi-subagents` installed (no-ops otherwise) |
| `model-rules` | Optional, on by default. Adds `rules/gpt.md` (or `<agent-dir>/rules/gpt.md`) as `<gpt_rules>` on GPT models; steps back if `gpt_rules` is already set | GPT models |
| `memory` | The extension is on by default. **Agent memory** (Settings → Atlas) is off by default and gates agent writes, skill usage tracking, core-provided Loaded notes and recall. Shared Atlas memory through the core (`memory_search`, `memory_open`, `memory_query`, `memory_note`, `memory_timeline`, `memory_nap`, `memory_write`, `remember`, `skill_list`, `skill_write`, …; without a core connection each refuses, "requires a live Deckhand connection", and touches no file), plus `memory_read` on the notes root directly, connected or not, frozen startup snapshot / prompt-time recall, top-level `tool_result` error-fix recall (capped at 3/session), and automatic `SKILL.md` usage tracking; in `pi-subagents` children, skips tools and injects only a core-gated, frozen, read-only worker brief (`<= 1,500` chars) when connected to core with Agent memory on | with a notes root (`PI_KIT_NOTES_DIR`) or a core connection (the core tools refuse without a connection; Atlas and jobs without one get the notes root's read-only USER.md snapshot); core-gated brief only in `pi-subagents` children |
| `action-items` | Optional, on by default. Non-blocking `action_item` tool for questions, choices, or clarifications persisted on the session branch and published via `action_items.set`; user answers (`pi.action_item_answer`) queue as `answered_pending` while working and deliver as one batched `followUp` custom message when the turn ends (or immediately when idle) | `DECKHAND_SOCKET` + `DECKHAND_TOKEN`, interactive TUI, not in a pi-subagents child (`lib/subagent-child.ts`) or `PI_KIT_READONLY=1` |

## Working alongside other extensions

`skills/deckhand-desk` is Atlas's desk
skill, passed with `--skill` to Atlas only. It has its own name because pi lists `--skill` paths
last and keeps the first skill of a name.

Shared code is in `lib/`. How it fits next to the user's own extensions:

- **Namespace.** `DECKHAND_*` variables (`DECKHAND_SOCKET`, `DECKHAND_TOKEN`,
  `DECKHAND_CONTROL_TOKEN`, `DECKHAND_SHOTS_DIR`), tokens kept under `Symbol.for("deckhand.*")`,
  internal events `deckhand:*` and the reload command `/deckhand-reload`. Deckhand never sets the
  old `PI_DESK_SOCKET`/`PI_DESK_TOKEN`/`PI_DESK_CONTROL_TOKEN` in pi tabs.
- **Panels.** Producers emit `kit:desk:panels`, the bridge emits `kit:desk:mode`, so a terminal
  sidebar can hand its panels over. Loaded first (`-e`), the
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
- **Hooks** (the optional ones): `guardrails` steps back on a `guardrails` claim, and blocks a
  write or edit that would put this session's `[REDACTED]` marker into a file. `shell` steps back
  whole next to any extension with one of its tool names: it registers and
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
lets files change only in the session's scratch folder. Every session and subagent gets a private scratch folder,
`$TMPDIR/deckhand-scratch/<session-id>` (0700; `/tmp/deckhand-scratch-<uid>/<session-id>` when
`$TMPDIR` is too long for a socket under it), as `DECKHAND_SCRATCH` and `TMPDIR` in its `bash`,
`bash_bg` and `monitor` shells (never in pi's own environment, which subagents in one process
share). A read-only session has no `write` and `edit`; its `bash` commands run confined to the folder
by the operating system (`lib/confine.ts`, which lists what that does not cover: `sandbox-exec`, or
`bwrap` on Linux).
`lib/shell-scanner.ts` then only refuses early what acts elsewhere (`git push`, `ssh`). With no
working confinement, or a `bash` tool that is not pi's own, the scanner alone refuses mutating
commands, as said once per session: best effort, interpreters and scripts can still write anywhere.

## Tests

`node --test --import ./test/subagent-env.ts test/unit.test.ts test/deckhand.test.ts test/kit.test.ts test/optional.test.ts test/conflicts.test.ts test/mode.test.ts test/antigravity.test.ts test/agy-approvals.test.ts test/agy-mcp.test.ts test/agents.test.ts test/memory.test.ts test/action-items.test.ts test/tool-batch.test.ts test/confine.test.ts`
(Node 22.18 or newer strips the types; no `node_modules`, no pi). `./build.sh test` runs them.
One file runs alone too: `node --test test/unit.test.ts`. `test/subagent-env.ts`, each file's first
import, gives the test process a home, pi folder, temp folder and environment of its own (in
`$DECKHAND_SCRATCH` when set, so a read-only session can run a test file), and starts it as one a
subagent child started (the child marks inherited, the runner's pid not its own), so the
tests run the same inside a subagent and out; a test that wants a real child sets `SUBAGENT_CHILD`.
They never start pi, or a real agy: `antigravity.test.ts` drives the ACP client, sign-in and provider
against `test/fake-agy.mjs`, a stand-in agy, and `agy-approvals.test.ts` the approvals. `kit.test.ts` tests the guardrails and shell code;
`conflicts.test.ts` loads the extensions into a model of pi's own name rules (`test/pi-rules.ts`,
from pi's source: a tool or flag name registered by two extensions while loading stops pi).
`mode.test.ts` loads the bridge and a stand-in sidebar into that model against a fake Deckhand on a
unix socket (`kit:desk:mode` reaches a sidebar that gets ready late, by the time every `session_start` has run).
