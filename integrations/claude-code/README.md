# Deckhand plugin for Claude Code

Deckhand loads this plugin automatically in [Claude Code tabs](../../docs/GUIDE.md#claude-code-tabs).
Choose **New session** with Claude Code or **New Claude tab** (⌥⌘T) in an existing session.
There's no separate plugin install or MCP server to configure.

- Ask Claude to **show you a file**. `deckhand show` opens Markdown rendered or other text
  in the editor beside the conversation.
- To **report a page issue**, open a [browser tab](../../docs/BROWSER.md) in the same session,
  choose **Annotate**, mark the problem and send Claude your next message. Use
  [Inspect UI](../../docs/GUIDE.md#inspect-ui) for Deckhand's own controls instead.
- To see what Claude can do, ask it to run `deckhand --skill` for the current command manual.

## What the plugin provides

- **`deckhand` command** (`bin/deckhand`, on the Bash tool's `PATH` while the plugin is enabled;
  `pi-desk` (`bin/pi-desk`) is a kept alias from Deckhand's old name): `show`, `memory`, `skill`, your session's
  browser tabs (tabs, open, read, screenshot, wait, click, type, press, scroll, select, hover,
  upload, console, network, comments) and app tabs (list-declared, open, restart, close, call,
  screenshot, input, events), and `state` (your session as data; when the user split it into
  panes, which tabs sit side by side: only the user splits). It runs the CLI inside the Deckhand app that started the tab (`$DECKHAND_CLI`), so the
  plugin and the app always match. One JSON object per call; page and app content only inside a
  fenced `content` string, as untrusted data.
- **Skill** (`skills/deckhand`): a short stub, so only its name and description sit in context; it
  tells Claude to run `deckhand --skill`, which prints the manual for the running Deckhand.
  Its `allowed-tools` approves the `deckhand` verbs while the skill is in use, **except `app open`,
  `app restart` and `app close`**: those go through Claude Code's own permission mode (it asks in
  its default mode), because Deckhand itself asks nothing before running a declared app
  ([docs/ENGINE-BRIDGE.md](../../docs/ENGINE-BRIDGE.md), apps.json's trust model). `tools/deckhand-cli/cli_test.odin`
  (`skill_leaves_app_open_to_claude`) checks the list.
- **Hooks** (`hooks/hooks.json`): SessionStart tells Deckhand the Claude session id (so the tab can
  be resumed and restored), UserPromptSubmit / Stop / StopFailure / Notification tell it when a
  turn starts, ends or waits for the user (Deckhand types into the tab only when Claude is idle and
  nothing is typed), and UserPromptSubmit hands Claude the user's pending comments with the
  message. Async hooks (todos, tasks, subagents, background shells, model switches) feed the
  activity panels and print nothing. The full list: [docs/CLAUDE-TABS.md](../../docs/CLAUDE-TABS.md) §2.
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
tabs, which set `DECKHAND_SOCKET`, `DECKHAND_CLAUDE_TOKEN` and `DECKHAND_CLI`, and the same under
their old pi-desk names (`PI_DESK_*`) beside them. `bin/deckhand` falls back to `PI_DESK_CLI` for a
tab started before Deckhand 0.1.7.
