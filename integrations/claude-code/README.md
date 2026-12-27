# Deckhand plugin for Claude Code

Deckhand loads this plugin automatically in [Claude Code tabs](../../docs/GUIDE.md#claude-code-tabs).
Choose **New session** with Claude Code or **New Claude tab** (⌥⌘T) in an existing session.
There's no separate plugin install to configure.

- Ask Claude to **show you a file**. `deckhand file show` opens Markdown rendered or other text
  in the editor beside the conversation.
- To **report a page issue**, open a [browser tab](../../docs/BROWSER.md) in the same session,
  choose **Annotate**, mark the problem and send Claude your next message. Use
  [Inspect UI](../../docs/GUIDE.md#inspect-ui) for Deckhand's own controls instead.
- To see what Claude can do, ask it to run `deckhand help` for the current command manual.

## What the plugin provides

- **`deckhand` command** (`bin/deckhand`, on the Bash tool's `PATH` while the plugin is enabled):
  `file`, `memory`, `skill`, `agent`, `wait`, `action-item`, `browser`, `app`, `comment`, and
  `state`. It runs the CLI inside the Deckhand app that started the tab (`$DECKHAND_CLI`), so the
  plugin and the app always match. Page and app content comes back fenced as untrusted data.
- **Deferred MCP server** (`.mcp.json`): runs `bin/deckhand mcp --profile claude` to expose
  Deckhand's structured native tools (`agent_start`, `agent_stop`, `agent_send`, `agent_reply`,
  `agent_status`, `wait`, `ask_user`, `browser_screenshot`, `app_screenshot`) as deferred tools
  under `mcp__plugin_deckhand_deckhand__*`.
- **Skill** (`skills/deckhand`): generated from `deckhand-protocol`; lists read-only and
  interactive `deckhand` CLI verbs in `allowed-tools` while leaving `app open`, `app restart`,
  `app close`, and other mutating commands to Claude Code's permission mode.
- **Hooks** (`hooks/hooks.json`): SessionStart tells Deckhand the Claude session id (so the tab can
  be resumed and restored), UserPromptSubmit / Stop / StopFailure / Notification tell it when a
  turn starts, ends or waits for the user (Deckhand types into the tab only when Claude is idle and
  nothing is typed), and UserPromptSubmit hands Claude the user's pending comments and news with the
  message. Async hooks (todos, tasks, subagents, background shells, model switches, skill usage)
  feed the activity panels and print nothing. Both overlapping `PreToolUse` matchers (`Agent|Task`
  and `*`) are intentional.
- **Agents** (`agents/`): four bundled subagents matching Deckhand's pi integration — `worker`
  (isolated worktree implementation), `reviewer` (read-only adversarial review), `researcher`
  (read-only external web/docs/papers/talks research), and `simplifier` (read-only design &
  simplification critic, ad-hoc or when review rounds keep surfacing issues).

All rules (own session only, no JavaScript, refused password/card/one-time-code fields, the
user's Allow for uploads and downloads, Take over, Stop) are enforced by Deckhand, not here. See
[docs/GUIDE.md](../../docs/GUIDE.md#claude-code-tabs) ("Claude Code tabs") and [docs/PROTOCOL.md](../../docs/PROTOCOL.md).

## How it is loaded

Deckhand stages the bundled plugin with the enabled subagents and starts Claude Code with
`claude --plugin-dir <staged-plugin>` (plus `--resume <id>` to resume). This loads the plugin
for one run without installing it in your Claude Code configuration. See the
[launch details](../../docs/CLAUDE-TABS.md#1-the-tab). Outside a Deckhand Claude tab the
command explains the limitation and the hooks do nothing.

## Installing it yourself (optional, not needed for Deckhand)

The folder is also a one-plugin marketplace (`.claude-plugin/marketplace.json`). To install it
by hand, in Claude Code:

```
/plugin marketplace add /path/to/deckhand/integrations/claude-code
/plugin install deckhand@deckhand
```

It is not published anywhere. Installed this way it still only works inside Deckhand's Claude
tabs, which set `DECKHAND_SOCKET`, `DECKHAND_TOKEN` and `DECKHAND_CLI`.
