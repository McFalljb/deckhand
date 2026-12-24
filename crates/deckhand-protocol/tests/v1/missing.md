# Fields of v1's answers that `answers.toml` has no answer for

For the orchestrator and step 2; delete it afterwards. One line for each field, 1364 in all. They come from `list.txt` as it is now, by the rules of `tests/v1_commands.rs`.

- **118** that a user or an agent would notice, or that need a yes from you: first, by what is lost.
- **165** where I am not sure that v2 says the same: second, by command.
- **1081** that v2 has under another name, or that nobody needs: last, by command.

By what v2's types have: 964 are there, 199 are not and should be, 201 aren't needed.

**How to read a line.** `v1:` is who reads the field. `≈` marks a place that was found by the word, in a file that sends the command; it wasn't read by eye and can be another use of the word. "Nobody" is followed by the files that send the command: nothing there takes the word out of an object (`.word`, `{ word }`, `get_text(…, "word")`). Atlas can send nearly every command with `desk_run` and reads the whole answer; that isn't counted as a reader. `v2:` is where v2 has it. A program checked that every place named there exists in `schema/v2/protocol.schema.json`, and that no field proposed with `add` is there already; whether the meaning is the same is my reading. After the arrow comes the proposal, where the place alone isn't enough.

**`get_state`.** Its whole text goes to agents: `deckhand state` prints it (`tools/deckhand-cli/format.odin:505`), and pi's `desk_state` with `full` does (`integrations/pi/lib/state.ts:147`). "Nobody picks it out" means that no client reads this field by itself. The askers were found with `rg get_state` in `window/`, `web/`, `integrations/` and `tools/deckhand-cli/`, and read by eye: `integrations/pi/extensions/desk/index.ts:131`, `integrations/pi/extensions/browser/index.ts:403`, `window/src/app.rs:167`, and the panels `settings/main.js:667`, `overlays/main.js:452` and `jobs/form.js:357`. The window and the browser draw from views of their own.

**For step 2.** Many lines are the same word again. `[words.answer]` in `answers.toml` is empty now; `project_id`, `session_id`, `tab_id`, `ref`, `cwd` and `harness` there would answer many at once.

**Not a command, but found with them.** `hello` answers `mod_caps`, `peer_tab`, `reconnect_token` and `reconnect_hello` (read in `tools/deckhand-cli/conn.odin:78`, `integrations/pi/extensions/bridge/index.ts:468`, `integrations/pi/lib/protocol.ts:191`). `list.txt` has commands only, so no check asks where these went.

## 1. What would be noticed

### What a plugin adds (36)

What a plugin adds, now and in the version that waits for approval. v1 shows both on the plugin's page, so the user sees what they approve. `PluginManifest` has the parts already (`actions`, `events`, `panes`, `link_handlers`); `PluginRow` has only the actions a plugin registered while it ran.

- `mod_list` `mods.contributes.actions.id`: an action the approved version adds: its `id`. **v1:** `window/defaults/panels/mods/model.js:126`, `window/defaults/panels/mods/detail.js:158`. **v2:** no. **→** add `PluginRow.adds`.
- `mod_list` `mods.contributes.actions.label`: an action the approved version adds: its `label`. **v1:** `window/defaults/panels/mods/model.js:126`, `window/defaults/panels/mods/detail.js:158`. **v2:** no. **→** add `PluginRow.adds`.
- `mod_list` `mods.contributes.actions.shortcut`: an action the approved version adds: its `shortcut`. **v1:** `window/defaults/panels/mods/model.js:126`, `window/defaults/panels/mods/detail.js:158`. **v2:** no. **→** add `PluginRow.adds`.
- `mod_list` `mods.contributes.actions.description`: an action the approved version adds: its `description`. **v1:** `window/defaults/panels/mods/model.js:126`, `window/defaults/panels/mods/detail.js:158`. **v2:** no. **→** add `PluginRow.adds`.
- `mod_list` `mods.contributes.actions.handler`: an action the approved version adds: its `handler`. **v1:** `window/defaults/panels/mods/model.js:126`, `window/defaults/panels/mods/detail.js:158`. **v2:** no. **→** add `PluginRow.adds`.
- `mod_list` `mods.contributes.events`: what it listens to. **v1:** `window/defaults/panels/mods/model.js:126`, `window/defaults/panels/mods/detail.js:161`. **v2:** no. **→** add `PluginRow.adds`.
- `mod_list` `mods.contributes.panes.id`: a pane the approved version adds: its `id`. **v1:** `window/defaults/panels/mods/model.js:126`, `window/defaults/panels/mods/detail.js:159`. **v2:** no. **→** add `PluginRow.adds`.
- `mod_list` `mods.contributes.panes.title`: a pane the approved version adds: its `title`. **v1:** `window/defaults/panels/mods/model.js:126`, `window/defaults/panels/mods/detail.js:159`. **v2:** no. **→** add `PluginRow.adds`.
- `mod_list` `mods.contributes.panes.kind`: a pane the approved version adds: its `kind`. **v1:** `window/defaults/panels/mods/model.js:126`, `window/defaults/panels/mods/detail.js:159`. **v2:** no. **→** add `PluginRow.adds`.
- `mod_list` `mods.contributes.panes.placement`: a pane the approved version adds: its `placement`. **v1:** `window/defaults/panels/mods/model.js:126`, `window/defaults/panels/mods/detail.js:159`. **v2:** no. **→** add `PluginRow.adds`.
- `mod_list` `mods.contributes.panes.entry`: a pane the approved version adds: its `entry`. **v1:** `window/defaults/panels/mods/model.js:126`, `window/defaults/panels/mods/detail.js:159`. **v2:** no. **→** add `PluginRow.adds`.
- `mod_list` `mods.contributes.panes.command`: a pane the approved version adds: its `command`. **v1:** `window/defaults/panels/mods/model.js:126`, `window/defaults/panels/mods/detail.js:159`. **v2:** no. **→** add `PluginRow.adds`.
- `mod_list` `mods.contributes.panes.args`: a pane the approved version adds: its `args`. **v1:** `window/defaults/panels/mods/model.js:126`, `window/defaults/panels/mods/detail.js:159`. **v2:** no. **→** add `PluginRow.adds`.
- `mod_list` `mods.contributes.panes.cwd`: a pane the approved version adds: its `cwd`. **v1:** `window/defaults/panels/mods/model.js:126`, `window/defaults/panels/mods/detail.js:159`. **v2:** no. **→** add `PluginRow.adds`.
- `mod_list` `mods.contributes.link_handlers.id`: the links it opens itself: its `id`. **v1:** `window/defaults/panels/mods/model.js:126`, `window/defaults/panels/mods/detail.js:160`. **v2:** no. **→** add `PluginRow.adds`.
- `mod_list` `mods.contributes.link_handlers.pattern`: the links it opens itself: its `pattern`. **v1:** `window/defaults/panels/mods/model.js:126`, `window/defaults/panels/mods/detail.js:160`. **v2:** no. **→** add `PluginRow.adds`.
- `mod_list` `mods.contributes.link_handlers.action`: the links it opens itself: its `action`. **v1:** `window/defaults/panels/mods/model.js:126`, `window/defaults/panels/mods/detail.js:160`. **v2:** no. **→** add `PluginRow.adds`.
- `mod_list` `mods.contributes.link_handlers.pane`: the links it opens itself: its `pane`. **v1:** `window/defaults/panels/mods/model.js:126`, `window/defaults/panels/mods/detail.js:160`. **v2:** no. **→** add `PluginRow.adds`.
- `mod_list` `mods.pending_contributes.actions.id`: an action the waiting version would add: its `id`. **v1:** `window/defaults/panels/mods/model.js:127`, `window/defaults/panels/mods/detail.js:158`. **v2:** no. **→** add `PluginRow.would_add`.
- `mod_list` `mods.pending_contributes.actions.label`: an action the waiting version would add: its `label`. **v1:** `window/defaults/panels/mods/model.js:127`, `window/defaults/panels/mods/detail.js:158`. **v2:** no. **→** add `PluginRow.would_add`.
- `mod_list` `mods.pending_contributes.actions.shortcut`: an action the waiting version would add: its `shortcut`. **v1:** `window/defaults/panels/mods/model.js:127`, `window/defaults/panels/mods/detail.js:158`. **v2:** no. **→** add `PluginRow.would_add`.
- `mod_list` `mods.pending_contributes.actions.description`: an action the waiting version would add: its `description`. **v1:** `window/defaults/panels/mods/model.js:127`, `window/defaults/panels/mods/detail.js:158`. **v2:** no. **→** add `PluginRow.would_add`.
- `mod_list` `mods.pending_contributes.actions.handler`: an action the waiting version would add: its `handler`. **v1:** `window/defaults/panels/mods/model.js:127`, `window/defaults/panels/mods/detail.js:158`. **v2:** no. **→** add `PluginRow.would_add`.
- `mod_list` `mods.pending_contributes.events`: what the waiting version would listen to. **v1:** `window/defaults/panels/mods/model.js:127`, `window/defaults/panels/mods/detail.js:161`. **v2:** no. **→** add `PluginRow.would_add`.
- `mod_list` `mods.pending_contributes.panes.id`: a pane the waiting version would add: its `id`. **v1:** `window/defaults/panels/mods/model.js:127`, `window/defaults/panels/mods/detail.js:159`. **v2:** no. **→** add `PluginRow.would_add`.
- `mod_list` `mods.pending_contributes.panes.title`: a pane the waiting version would add: its `title`. **v1:** `window/defaults/panels/mods/model.js:127`, `window/defaults/panels/mods/detail.js:159`. **v2:** no. **→** add `PluginRow.would_add`.
- `mod_list` `mods.pending_contributes.panes.kind`: a pane the waiting version would add: its `kind`. **v1:** `window/defaults/panels/mods/model.js:127`, `window/defaults/panels/mods/detail.js:159`. **v2:** no. **→** add `PluginRow.would_add`.
- `mod_list` `mods.pending_contributes.panes.placement`: a pane the waiting version would add: its `placement`. **v1:** `window/defaults/panels/mods/model.js:127`, `window/defaults/panels/mods/detail.js:159`. **v2:** no. **→** add `PluginRow.would_add`.
- `mod_list` `mods.pending_contributes.panes.entry`: a pane the waiting version would add: its `entry`. **v1:** `window/defaults/panels/mods/model.js:127`, `window/defaults/panels/mods/detail.js:159`. **v2:** no. **→** add `PluginRow.would_add`.
- `mod_list` `mods.pending_contributes.panes.command`: a pane the waiting version would add: its `command`. **v1:** `window/defaults/panels/mods/model.js:127`, `window/defaults/panels/mods/detail.js:159`. **v2:** no. **→** add `PluginRow.would_add`.
- `mod_list` `mods.pending_contributes.panes.args`: a pane the waiting version would add: its `args`. **v1:** `window/defaults/panels/mods/model.js:127`, `window/defaults/panels/mods/detail.js:159`. **v2:** no. **→** add `PluginRow.would_add`.
- `mod_list` `mods.pending_contributes.panes.cwd`: a pane the waiting version would add: its `cwd`. **v1:** `window/defaults/panels/mods/model.js:127`, `window/defaults/panels/mods/detail.js:159`. **v2:** no. **→** add `PluginRow.would_add`.
- `mod_list` `mods.pending_contributes.link_handlers.id`: the links the waiting version would open: its `id`. **v1:** `window/defaults/panels/mods/model.js:127`, `window/defaults/panels/mods/detail.js:160`. **v2:** no. **→** add `PluginRow.would_add`.
- `mod_list` `mods.pending_contributes.link_handlers.pattern`: the links the waiting version would open: its `pattern`. **v1:** `window/defaults/panels/mods/model.js:127`, `window/defaults/panels/mods/detail.js:160`. **v2:** no. **→** add `PluginRow.would_add`.
- `mod_list` `mods.pending_contributes.link_handlers.action`: the links the waiting version would open: its `action`. **v1:** `window/defaults/panels/mods/model.js:127`, `window/defaults/panels/mods/detail.js:160`. **v2:** no. **→** add `PluginRow.would_add`.
- `mod_list` `mods.pending_contributes.link_handlers.pane`: the links the waiting version would open: its `pane`. **v1:** `window/defaults/panels/mods/model.js:127`, `window/defaults/panels/mods/detail.js:160`. **v2:** no. **→** add `PluginRow.would_add`.

### What an agent reads of the desk (18)

What `state.get` doesn't answer. Agents read the desk with it (Atlas's `desk_state`, `deckhand state`), and v1 tells them how a session is split into panes, which project is chosen, what waits for the user's yes, and what the other machines are called and whether they are reached. v2 has all of it in views, which an agent's command doesn't get. Proposal for all of them: `StateGetReply` gets `panes`, `project`, `asks` and `machines`, each with the view's own rows.

- `get_state` `selected_project`: the project that is chosen. **v1:** `integrations/pi/lib/state.ts:171`. **v2:** yes, `view.desk: project`.
- `get_state` `open_sessions.focused_pane`: the pane with the keyboard. **v1:** `integrations/pi/lib/state.ts:94`, `tools/deckhand-cli/format.odin:531`. **v2:** yes, `view.panes: focused`.
- `get_state` `open_sessions.zoomed_pane`: the pane that fills the session. **v1:** nobody picks it out. **v2:** yes, `view.panes: zoomed`.
- `get_state` `open_sessions.panes.id`: a pane. **v1:** `integrations/pi/lib/state.ts:93`, `tools/deckhand-cli/format.odin:534`. **v2:** yes, `view.panes: nodes.pane`.
- `get_state` `open_sessions.panes.active_tab`: the tab it shows. **v1:** `integrations/pi/lib/state.ts:103`, `tools/deckhand-cli/format.odin:545`. **v2:** yes, `view.panes: nodes.active`.
- `get_state` `open_sessions.panes.tabs`: its tabs in order. **v1:** `tools/deckhand-cli/format.odin:535`. **v2:** yes, `view.panes: nodes.tabs`.
- `get_state` `open_sessions.layout.pane`: the pane at this place of the tree. **v1:** `integrations/pi/lib/state.ts:85`, `tools/deckhand-cli/format.odin:557`. **v2:** yes, `view.panes: nodes.pane`.
- `get_state` `open_sessions.layout.split`: the split at this place of the tree. **v1:** nobody picks it out. **v2:** yes, `view.panes: nodes.split`.
- `get_state` `open_sessions.layout.dir`: side by side or one above the other. **v1:** `integrations/pi/lib/state.ts:87`, `tools/deckhand-cli/format.odin:568`. **v2:** yes, `view.panes: nodes.side_by_side`.
- `get_state` `open_sessions.layout.ratio`: how the split divides the room. **v1:** nobody picks it out. **v2:** yes, `view.panes: nodes.per_mille`.
- `get_state` `open_sessions.layout.a`: what is in that half of the split. **v1:** `integrations/pi/lib/state.ts:87`, `tools/deckhand-cli/format.odin:561`. **v2:** yes, `view.panes: nodes.within`.
- `get_state` `open_sessions.layout.b`: what is in that half of the split. **v1:** `integrations/pi/lib/state.ts:87`, `tools/deckhand-cli/format.odin:561`. **v2:** yes, `view.panes: nodes.within`.
- `get_state` `open_sessions.tabs.pane`: the pane it is in. **v1:** `integrations/pi/lib/state.ts:102`. **v2:** yes, `view.panes: nodes.tabs`.
- `get_state` `machines.name`: the machine's name. **v1:** `integrations/pi/lib/state.ts:220`. **v2:** yes, `view.workspaces: machines.name`.
- `get_state` `machines.status`: whether it is reached. **v1:** `integrations/pi/lib/state.ts:226`. **v2:** yes, `view.workspaces: machines.state`.
- `get_state` `pending_confirmations.summary`: what the user is asked to agree to. **v1:** `integrations/pi/lib/state.ts:212` (and the window from its own view: `window/src/protected.rs:150`). **v2:** yes, `view.confirmations: asked.summary`.
- `get_state` `pending_confirmations.caller`: who wants it. **v1:** `integrations/pi/lib/state.ts:212` (and the window from its own view: `window/src/protected.rs:150`). **v2:** yes, `view.confirmations: by`.
- `get_state` `pending_confirmations.class`: what kind of thing it is. **v1:** `integrations/pi/lib/state.ts:212` (and the window from its own view: `window/src/protected.rs:150`). **v2:** yes, `view.confirmations: asked.command`. **→** The command says the kind.

### How a switch stands (5)

Switches that a command sets and nothing tells. Settings can't show how they stand: `update.set_check`, `usage.set`, `agent.extension`, `plugin.allow_hide_rows`.

- `get_state` `update.checks`: whether Deckhand looks for updates by itself. **v1:** the window, from its own view of the same state: `window/defaults/panels/settings/switches.js:38`. **v2:** no. **→** add `UpdateView.checks`.
- `get_state` `settings.claude_usage_statusline`: Claude Code's status line reports the usage. **v1:** the window, from its own view of the same state: `window/defaults/panels/settings/switches.js:20`. **v2:** no. **→** add `SettingsView.usage_status_line`.
- `get_state` `settings.claude_usage_background`: the usage is also read in the background. **v1:** the window, from its own view of the same state: `window/defaults/panels/settings/switches.js:21`. **v2:** no. **→** add `SettingsView.usage_background`.
- `get_state` `settings.pi_extensions`: which of Deckhand's extensions pi loads. **v1:** the window, from its own view of the same state: `src/core/ui_view_control_plane.odin:196`, `window/defaults/panels/settings/switches.js:10`. **v2:** no. **→** add `SettingsView.extensions`.
- `get_state` `settings.mod_allow_hide_rows`: plugins may hide rows of the sidebar. **v1:** the window, from its own view of the same state: `window/defaults/panels/settings/switches.js:29`. **v2:** no. **→** add `SettingsView.plugins_hide_rows`.

### Where the folders are (8)

Where the folders are that `folder.set` sets, and whether the user chose them. v2 tells only the main folder. Without it Settings can't show them, and the job form doesn't know where a job of Atlas or of the chats runs.

- `get_state` `settings.folders.jobs.path`: where these are kept. **v1:** `window/defaults/panels/settings/sessions.js:55`. **v2:** no. **→** add `SettingsView.folders`.
- `get_state` `settings.folders.memory.path`: where these are kept. **v1:** `window/defaults/panels/settings/sessions.js:55`. **v2:** no. **→** add `SettingsView.folders`.
- `get_state` `settings.folders.atlas.path`: where these are kept. **v1:** `window/defaults/panels/settings/sessions.js:55`, `window/defaults/panels/jobs/form.js:359`. **v2:** no. **→** add `SettingsView.folders`.
- `get_state` `settings.folders.chats.path`: where chats are kept. **v1:** `window/defaults/panels/settings/sessions.js:55`, `window/defaults/panels/jobs/form.js:359`. **v2:** no. **→** add `SettingsView.folders`.
- `get_state` `settings.folders.jobs.custom`: the user chose it. **v1:** `window/defaults/panels/settings/sessions.js:55`. **v2:** no. **→** add `SettingsView.folders`.
- `get_state` `settings.folders.memory.custom`: the user chose it. **v1:** `window/defaults/panels/settings/sessions.js:55`. **v2:** no. **→** add `SettingsView.folders`.
- `get_state` `settings.folders.atlas.custom`: the user chose it. **v1:** `window/defaults/panels/settings/sessions.js:55`. **v2:** no. **→** add `SettingsView.folders`.
- `get_state` `settings.folders.chats.custom`: the user chose it. **v1:** `window/defaults/panels/settings/sessions.js:55`. **v2:** no. **→** add `SettingsView.folders`.

### The command that installs a harness (4)

The command that installs or updates a harness. Setup shows it before the user presses Install, and `agent.install` takes back exactly the command that was shown (`command`), but nothing in v2 says it.

- `get_state` `machines.checklist.command`: the command that installs it there. **v1:** nobody picks it out. **v2:** no. **→** add `StartRow.install`.
- `get_state` `focus.agents.action`: whether it would be installed or updated. **v1:** nobody picks it out. **v2:** no. **→** add `StartRow.install`.
- `get_state` `focus.agents.command`: the command Deckhand would run. **v1:** `window/defaults/panels/overlays/setup.js:37`. **v2:** no. **→** add `StartRow.install`.
- `get_state` `focus.agents.runnable`: Deckhand can run it here. **v1:** `window/defaults/panels/overlays/setup.js:40`. **v2:** no. **→** add `StartRow.install`.

### Single fields (15)

- `get_state` `projects.repo`: whether it is a git repository. **v1:** the window, from its own view of the same state: `window/defaults/panels/sidebar/act.js:51`. **v2:** no. **→** add `ProjectRow.repository`.
- `get_state` `open_sessions.tabs.opened_by_mod`: the plugin whose card opened it. **v1:** the window, from its own view of the same state: `window/defaults/panels/work/model.js:58`, `window/defaults/panels/work/main.js:554`. **v2:** no. **→** add `TabRow.opened_by_plugin`.
- `get_state` `open_sessions.tabs.typed`: the user is typing into it, so nothing is sent. **v1:** `integrations/pi/lib/state.ts:74`. **v2:** no. **→** add `AgentTab.held_why`. the same field: this is one of the reasons.
- `get_state` `open_sessions.tabs.held_wait`: why they wait. **v1:** `integrations/pi/lib/state.ts:73`. **v2:** no. **→** add `AgentTab.held_why`.
- `get_state` `claude_accounts.dir`: the folder an account is in. **v1:** `window/defaults/panels/settings/harnesses.js:84`. **v2:** no. **→** add `AccountRow.folder`. Settings shows it. `view.rs:6` leaves account folders out of every view on purpose, so this is yours to decide: it could be in an answer only the user's own window gets.
- `get_state` `codex_accounts.dir`: the folder an account is in. **v1:** `window/defaults/panels/settings/harnesses.js:84`. **v2:** no. **→** add `AccountRow.folder`. Settings shows it. `view.rs:6` leaves account folders out of every view on purpose, so this is yours to decide: it could be in an answer only the user's own window gets.
- `get_state` `antigravity_accounts.dir`: the folder an account is in. **v1:** `window/defaults/panels/settings/harnesses.js:84`. **v2:** no. **→** add `AccountRow.folder`. Settings shows it. `view.rs:6` leaves account folders out of every view on purpose, so this is yours to decide: it could be in an answer only the user's own window gets.
- `get_state` `antigravity_accounts.method`: how it signs in: Google, an API key, a cloud project. **v1:** the window, from its own view of the same state: `window/defaults/panels/settings/harnesses.js:116`. **v2:** no. **→** add `AccountRow.method`.
- `get_state` `usage.credits`: what is left of its credits, or the extra spend. **v1:** the window, from its own view of the same state: `window/defaults/panels/modals/usage.js:54`. **v2:** no. **→** add `UsageRow.credits`.
- `get_state` `usage.windows.window_mins`: how long the limit runs: five hours, a week. **v1:** the window, from its own view of the same state: `window/defaults/panels/modals/usage.js:16`. **v2:** no. **→** add `UsageLimit.minutes`.
- `get_state` `claude_sessions.gone`: its file is gone. **v1:** the window, from its own view of the same state: `window/defaults/panels/sidebar/menus.js:191`, `window/defaults/panels/sidebar/main.js:403`. **v2:** no. **→** add `ConversationRow.gone`.
- `get_state` `settings.setup_seen`: the user has seen Setup, so it isn't opened by itself. **v1:** the window, from its own view of the same state: `window/src/app.rs:2672`. **v2:** no. **→** add `SettingsView.setup_done`.
- `session_info` `agent`: which harness it is. **v1:** `window/defaults/panels/sidebar/dialogs.js:125`. **v2:** no. **→** add `SessionInfoReply.harness`.
- `mod_disable` `warning`: it is off, but something of it couldn't be stopped or saved. **v1:** `window/defaults/panels/mods/main.js:169`. **v2:** no. **→** add plugin.disable's answer `warnings`.
- `mod_revert` `reverted`: true when an earlier version is there again, false when there was none and it was only turned off. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`, `window/defaults/panels/mods/detail.js`, `tools/deckhand-cli/mod.odin` and 1 more). **v2:** yes, `state` in `plugin.revert`. **→** v2 has a revision to go back to or refuses; the reply has to say which of the two happened, and `state` alone doesn't (`package` does, when it differs).

### Usage by model (4)

The usage of each model. v1's Usage page lists it under every account.

- `get_state` `usage.models.model`: a model. **v1:** the window, from its own view of the same state: `window/defaults/panels/modals/usage.js:67`. **v2:** no. **→** add `UsageRow.models`.
- `get_state` `usage.models.turns`: what was used of it. **v1:** nobody picks it out. **v2:** no. **→** add `UsageRow.models`.
- `get_state` `usage.models.total_tokens`: what was used of it. **v1:** the window, from its own view of the same state: `window/defaults/panels/modals/usage.js:53`. **v2:** no. **→** add `UsageRow.models`.
- `get_state` `usage.models.cost`: what was used of it. **v1:** the window, from its own view of the same state: `window/defaults/panels/modals/usage.js:53`. **v2:** no. **→** add `UsageRow.models`.

### The files that changed (10)

Which files changed when an agent should reload or restart. The bar over the tab offers "Which files changed"; `Banner` has one line of text.

- `get_state` `reload.changed`: the files that changed. **v1:** the window, from its own view of the same state: `window/defaults/panels/work/notices.js:111`. **v2:** no. **→** add `Banner.files`.
- `get_state` `reload.changed_more`: how many more. **v1:** the window, from its own view of the same state: `window/defaults/panels/work/notices.js:111`. **v2:** no. **→** add `Banner.files`.
- `get_state` `reload.claude.changed`: the files of `claude` that changed. **v1:** the window, from its own view of the same state: `window/defaults/panels/work/notices.js:111`. **v2:** no. **→** add `Banner.files`.
- `get_state` `reload.claude.changed_more`: the files of `claude` that changed. **v1:** the window, from its own view of the same state: `window/defaults/panels/work/notices.js:111`. **v2:** no. **→** add `Banner.files`.
- `get_state` `reload.codex.changed`: the files of `codex` that changed. **v1:** the window, from its own view of the same state: `window/defaults/panels/work/notices.js:111`. **v2:** no. **→** add `Banner.files`.
- `get_state` `reload.codex.changed_more`: the files of `codex` that changed. **v1:** the window, from its own view of the same state: `window/defaults/panels/work/notices.js:111`. **v2:** no. **→** add `Banner.files`.
- `get_state` `reload.agy.changed`: the files of `agy` that changed. **v1:** the window, from its own view of the same state: `window/defaults/panels/work/notices.js:111`. **v2:** no. **→** add `Banner.files`.
- `get_state` `reload.agy.changed_more`: the files of `agy` that changed. **v1:** the window, from its own view of the same state: `window/defaults/panels/work/notices.js:111`. **v2:** no. **→** add `Banner.files`.
- `get_state` `reload.copilot.changed`: the files of `copilot` that changed. **v1:** the window, from its own view of the same state: `window/defaults/panels/work/notices.js:111`. **v2:** no. **→** add `Banner.files`.
- `get_state` `reload.copilot.changed_more`: the files of `copilot` that changed. **v1:** the window, from its own view of the same state: `window/defaults/panels/work/notices.js:111`. **v2:** no. **→** add `Banner.files`.

### macOS notifications and sounds (8)

How a notice reaches the user. v1 has three choices for macOS (never, in the background, always) and a sound by its name. `NotifyBy` has a yes or no for each. `answers.toml` already maps the arguments that way (`set_notifications`), so this may be decided; if so, say it there as a loss.

- `get_state` `settings.bell.macos.finished`: when the system shows these: never, in the background, always. **v1:** the window, from its own view of the same state: `window/defaults/panels/settings/alerts.js:26`. **v2:** yes, `view.settings: settings.value.finished.system`.
- `get_state` `settings.bell.macos.waiting`: when the system shows these: never, in the background, always. **v1:** the window, from its own view of the same state: `window/defaults/panels/settings/alerts.js:26`. **v2:** yes, `view.settings: settings.value.waiting.system`.
- `get_state` `settings.bell.macos.errors`: when the system shows these: never, in the background, always. **v1:** the window, from its own view of the same state: `window/defaults/panels/settings/alerts.js:26`. **v2:** yes, `view.settings: settings.value.errors.system`.
- `get_state` `settings.bell.macos.jobs`: when the system shows these: never, in the background, always. **v1:** the window, from its own view of the same state: `window/defaults/panels/settings/alerts.js:26`. **v2:** yes, `view.settings: settings.value.jobs.system`.
- `get_state` `settings.bell.sound.finished`: which sound they make. **v1:** the window, from its own view of the same state: `window/defaults/panels/settings/alerts.js:26`. **v2:** yes, `view.settings: settings.value.finished.sound`.
- `get_state` `settings.bell.sound.waiting`: which sound they make. **v1:** the window, from its own view of the same state: `window/defaults/panels/settings/alerts.js:26`. **v2:** yes, `view.settings: settings.value.waiting.sound`.
- `get_state` `settings.bell.sound.errors`: which sound they make. **v1:** the window, from its own view of the same state: `window/defaults/panels/settings/alerts.js:26`. **v2:** yes, `view.settings: settings.value.errors.sound`.
- `get_state` `settings.bell.sound.jobs`: which sound they make. **v1:** the window, from its own view of the same state: `window/defaults/panels/settings/alerts.js:26`. **v2:** yes, `view.settings: settings.value.jobs.sound`.

### Warnings about instruction files (3)

Warnings about instruction files: too long for the harness, or said twice. v1's window doesn't show them, but pi's tool `instructions_get` gives an agent the whole answer (`integrations/pi/extensions/memory/index.ts:1203`). The first is about lost text: what comes after the limit never reaches the harness.

- `instructions_get` `harnesses.truncated`: it is too long, so the end is cut off. **v1:** ≈ `integrations/pi/extensions/memory/index.ts:242`, `integrations/pi/extensions/memory/index.ts:260`. **v2:** no. **→** add `InstructionRow.warnings`.
- `instructions_get` `harnesses.hook_cap_warning`: the harness takes only so much. **v1:** nobody (looked in `window/defaults/panels/settings/instructions.js`, `integrations/pi/extensions/memory/index.ts`). **v2:** no. **→** add `InstructionRow.warnings`.
- `instructions_get` `harnesses.duplicate_warning`: the harness's own file says the same again. **v1:** nobody (looked in `window/defaults/panels/settings/instructions.js`, `integrations/pi/extensions/memory/index.ts`). **v2:** no. **→** add `InstructionRow.warnings`.

### What a job's note says (7)

What a job's note says. v1's job list answers it in parts, for the job page and for agents. In v2 it is only in the note itself, which a client opens with `doc.open` and reads on its own, as v1's window does for the steps. Then the window needs the note's form, and an agent has to read a file. Either that is meant, or `JobRow` gets a `note` with these parts.

- `job_list` `jobs.model`: the model its note asks for. **v1:** ≈ `window/defaults/panels/jobs/main.js:688`, `window/defaults/panels/jobs/form.js:20`. **v2:** yes, `doc.open: text`.
- `job_list` `jobs.prompt`: what it is told. **v1:** ≈ `window/defaults/panels/jobs/main.js:241`, `window/defaults/panels/jobs/main.js:726` …. **v2:** yes, `doc.open: text`.
- `job_list` `jobs.access`: whether it may change things. **v1:** ≈ `window/defaults/panels/jobs/main.js:686`, `window/defaults/panels/jobs/form.js:75` …. **v2:** yes, `doc.open: text`.
- `job_list` `jobs.notify`: when the user hears of it. **v1:** ≈ `window/defaults/panels/jobs/main.js:687`, `window/defaults/panels/jobs/form.js:76` …. **v2:** yes, `doc.open: text`.
- `job_list` `jobs.timeout`: how long a run may take. **v1:** ≈ `window/defaults/panels/jobs/main.js:690`, `window/defaults/panels/jobs/form.js:20`. **v2:** yes, `doc.open: text`.
- `job_list` `jobs.max_turns`: how many turns a run may take. **v1:** ≈ `window/defaults/panels/jobs/main.js:689`, `window/defaults/panels/jobs/form.js:20`. **v2:** yes, `doc.open: text`.
- `job_list` `jobs.steps`: its steps. **v1:** ≈ `window/defaults/panels/jobs/main.js:241`, `window/defaults/panels/jobs/main.js:245` …. **v2:** yes, `doc.open: text`.

## 2. Not sure (165)

### `get_state` (120)

- `get_state` `projects.group_in`: the project that group row stands under. **v1:** nobody picks it out. **v2:** yes, `projects.parent` in `state.get`. **→** A group row under a project: `group` and `parent` together must say it.
- `get_state` `projects.group_up`: the group row that group row is inside of. **v1:** nobody picks it out. **v2:** yes, `projects.group` in `state.get`. **→** Groups inside groups: `group` names one folder only.
- `get_state` `open_sessions.ide.active_tab`: the same for the files side of the session. **v1:** `integrations/pi/lib/state.ts:101`. **v2:** no. **→** add `PaneLayout.files`. v2's `view.panes` has one tree for each session; v1 has two, one for the terminals and one for the files, and does it stay so?
- `get_state` `open_sessions.ide.focused_pane`: the same for the files side of the session. **v1:** `integrations/pi/lib/state.ts:94`. **v2:** no. **→** add `PaneLayout.files`. v2's `view.panes` has one tree for each session; v1 has two, one for the terminals and one for the files, and does it stay so?
- `get_state` `open_sessions.ide.zoomed_pane`: the same for the files side of the session. **v1:** nobody picks it out. **v2:** no. **→** add `PaneLayout.files`. v2's `view.panes` has one tree for each session; v1 has two, one for the terminals and one for the files, and does it stay so?
- `get_state` `open_sessions.ide.panes.id`: the same for the files side of the session. **v1:** `integrations/pi/lib/state.ts:99`. **v2:** no. **→** add `PaneLayout.files`. v2's `view.panes` has one tree for each session; v1 has two, one for the terminals and one for the files, and does it stay so?
- `get_state` `open_sessions.ide.panes.slot`: the same for the files side of the session. **v1:** nobody picks it out. **v2:** no. **→** add `PaneLayout.files`. v2's `view.panes` has one tree for each session; v1 has two, one for the terminals and one for the files, and does it stay so?
- `get_state` `open_sessions.ide.panes.active_tab`: the same for the files side of the session. **v1:** `integrations/pi/lib/state.ts:103`. **v2:** no. **→** add `PaneLayout.files`. v2's `view.panes` has one tree for each session; v1 has two, one for the terminals and one for the files, and does it stay so?
- `get_state` `open_sessions.ide.panes.tabs`: the same for the files side of the session. **v1:** nobody picks it out. **v2:** no. **→** add `PaneLayout.files`. v2's `view.panes` has one tree for each session; v1 has two, one for the terminals and one for the files, and does it stay so?
- `get_state` `open_sessions.ide.layout.pane`: the same for the files side of the session. **v1:** `integrations/pi/lib/state.ts:85`. **v2:** no. **→** add `PaneLayout.files`. v2's `view.panes` has one tree for each session; v1 has two, one for the terminals and one for the files, and does it stay so?
- `get_state` `open_sessions.ide.layout.split`: the same for the files side of the session. **v1:** nobody picks it out. **v2:** no. **→** add `PaneLayout.files`. v2's `view.panes` has one tree for each session; v1 has two, one for the terminals and one for the files, and does it stay so?
- `get_state` `open_sessions.ide.layout.dir`: the same for the files side of the session. **v1:** `integrations/pi/lib/state.ts:87`. **v2:** no. **→** add `PaneLayout.files`. v2's `view.panes` has one tree for each session; v1 has two, one for the terminals and one for the files, and does it stay so?
- `get_state` `open_sessions.ide.layout.ratio`: the same for the files side of the session. **v1:** nobody picks it out. **v2:** no. **→** add `PaneLayout.files`. v2's `view.panes` has one tree for each session; v1 has two, one for the terminals and one for the files, and does it stay so?
- `get_state` `open_sessions.ide.layout.a`: the same for the files side of the session. **v1:** `integrations/pi/lib/state.ts:87`. **v2:** no. **→** add `PaneLayout.files`. v2's `view.panes` has one tree for each session; v1 has two, one for the terminals and one for the files, and does it stay so?
- `get_state` `open_sessions.ide.layout.b`: the same for the files side of the session. **v1:** `integrations/pi/lib/state.ts:87`. **v2:** no. **→** add `PaneLayout.files`. v2's `view.panes` has one tree for each session; v1 has two, one for the terminals and one for the files, and does it stay so?
- `get_state` `open_sessions.missing`: its folder or its conversation's file is gone. **v1:** nobody picks it out. **v2:** no. **→** add `SessionRow.missing`. `view.projects` says `missing` of the project only.
- `get_state` `open_sessions.comments.end_line`: the last line of several. **v1:** nobody picks it out. **v2:** no. **→** add `CommentRow.end_line`. `comment.add` takes it (`on.end_line`), `comment.list` doesn't say it.
- `get_state` `open_sessions.comments.hunk`: the lines of the change it is on. **v1:** nobody picks it out. **v2:** no. **→** add `CommentRow.hunk`. `comment.add` takes it (`on.hunk`), `comment.list` doesn't say it.
- `get_state` `open_sessions.comments.created`: when it was made. **v1:** nobody picks it out. **v2:** no. **→** add `CommentRow.at`. nobody shows it in v1.
- `get_state` `open_sessions.comments_wait`: why its comments can't go with the next message. **v1:** nobody picks it out. **v2:** no. **→** add `SessionRow.comments_wait`. the count is there (`unsent_comments`), the reason isn't.
- `get_state` `open_sessions.tabs.status`: running, exited, or not started yet. **v1:** `integrations/pi/lib/state.ts:66`. **v2:** yes, `tabs.shows.state` in `state.get`. **→** v1 also has `not_started`, for a restored tab that begins when it is shown; `ShellState` has no word for it.
- `get_state` `open_sessions.tabs.pinned`: the user pinned the tab. **v1:** the window, from its own view of the same state: `window/defaults/panels/work/model.js:57`. **v2:** no. **→** add `TabRow.pinned`. v2 has no command that pins a tab, only `tab.keep`.
- `get_state` `open_sessions.tabs.exit`: how its program ended, in words. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.exit_code` in `state.get`. **→** A signal isn't said: `ShellTab` and `AppTab` have `exit_code` only.
- `get_state` `open_sessions.tabs.downloads.path`: where it was saved. **v1:** nobody picks it out. **v2:** no. **→** add `DownloadRow.path`. `browser.download` opens or shows the file, so nobody needs the path to act; the user may want to see it.
- `get_state` `open_sessions.tabs.agent.doing`: what it does there now, in a word. **v1:** the window, from its own view of the same state: `window/crates/deckhand-browser/src/agent.rs:793`. **v2:** no. **→** add `BrowserTab.doing`. v1's bar over the page says it to the user.
- `get_state` `open_sessions.tabs.agent.busy`: it is acting now. **v1:** the window, from its own view of the same state: `window/crates/deckhand-browser/src/agent.rs:793`. **v2:** no. **→** add `BrowserTab.doing`. the same field: there is something to say only while it acts.
- `get_state` `open_sessions.tabs.permission_mode`: the harness's own permission mode. **v1:** nobody picks it out. **v2:** yes, `agents.confinement` in `state.get`. **→** `confinement` says what Deckhand holds it to, not the mode its own screen shows.
- `get_state` `open_sessions.tabs.agent_status.osc7501.state`: what the program in the tab says it is doing. **v1:** `integrations/pi/lib/state.ts:348`. **v2:** yes, `tabs.mark` in `state.get`. **→** `TabReport` has message, per cent and time, but not the state word itself.
- `get_state` `open_sessions.tabs.agent_status.osc7501.kind`: what it waits for: a permission, an answer…. **v1:** nobody picks it out. **v2:** yes, `tabs.report.message` in `state.get`. **→** The kind isn't said by itself.
- `get_state` `open_sessions.tabs.reload.queued`: it reloads or restarts as soon as it is idle. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.banner.text` in `state.get`. **→** `Banner` has no field for it.
- `get_state` `open_sessions.tabs.reload.step`: how far that is. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.banner.text` in `state.get`. **→** `Banner` has no field for it.
- `get_state` `open_sessions.tabs.reload.version`: the harness's version it was started with. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.banner.text` in `state.get`. **→** `Banner` has no field for it.
- `get_state` `antigravity_accounts.models`: how many models it offers. **v1:** the window, from its own view of the same state: `window/defaults/panels/settings/harnesses.js:117`. **v2:** no. **→** add `AccountRow.models`. Settings shows the number.
- `get_state` `usage.no_limits_why`: why it has no limits: an API key, Bedrock…. **v1:** nobody picks it out. **v2:** yes, `view.usage: rows.problem`. **→** `problem` reads as if something were wrong.
- `get_state` `usage.provider`: the provider behind a pi account. **v1:** the window, from its own view of the same state: `window/defaults/panels/modals/usage.js:52`. **v2:** no. **→** add `UsageRow.provider`. a user of pi with several providers sees rows with the same name.
- `get_state` `subagent_summary.subagent_runs`: how many subagents ran. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.parent_today.turns`: what the `parent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.parent_today.input`: what the `parent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.parent_today.output`: what the `parent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.parent_today.cache_read`: what the `parent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.parent_today.cache_write`: what the `parent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.parent_today.total_tokens`: what the `parent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.parent_today.cost`: what the `parent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.parent_week.turns`: what the `parent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.parent_week.input`: what the `parent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.parent_week.output`: what the `parent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.parent_week.cache_read`: what the `parent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.parent_week.cache_write`: what the `parent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.parent_week.total_tokens`: what the `parent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.parent_week.cost`: what the `parent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.parent_month.turns`: what the `parent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.parent_month.input`: what the `parent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.parent_month.output`: what the `parent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.parent_month.cache_read`: what the `parent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.parent_month.cache_write`: what the `parent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.parent_month.total_tokens`: what the `parent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.parent_month.cost`: what the `parent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.subagent_today.turns`: what the `subagent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.subagent_today.input`: what the `subagent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.subagent_today.output`: what the `subagent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.subagent_today.cache_read`: what the `subagent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.subagent_today.cache_write`: what the `subagent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.subagent_today.total_tokens`: what the `subagent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.subagent_today.cost`: what the `subagent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.subagent_week.turns`: what the `subagent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.subagent_week.input`: what the `subagent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.subagent_week.output`: what the `subagent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.subagent_week.cache_read`: what the `subagent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.subagent_week.cache_write`: what the `subagent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.subagent_week.total_tokens`: what the `subagent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.subagent_week.cost`: what the `subagent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.subagent_month.turns`: what the `subagent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.subagent_month.input`: what the `subagent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.subagent_month.output`: what the `subagent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.subagent_month.cache_read`: what the `subagent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.subagent_month.cache_write`: what the `subagent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.subagent_month.total_tokens`: what the `subagent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.subagent_month.cost`: what the `subagent` agents used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.roles.role`: a role: its name, its runs and how long one takes. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.roles.runs`: a role: its name, its runs and how long one takes. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.roles.today_runs`: a role: its name, its runs and how long one takes. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.roles.week_runs`: a role: its name, its runs and how long one takes. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.roles.avg_duration_ms`: a role: its name, its runs and how long one takes. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.roles.today.turns`: what that role used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.roles.today.input`: what that role used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.roles.today.output`: what that role used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.roles.today.cache_read`: what that role used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.roles.today.cache_write`: what that role used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.roles.today.total_tokens`: what that role used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.roles.today.cost`: what that role used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.roles.week.turns`: what that role used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.roles.week.input`: what that role used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.roles.week.output`: what that role used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.roles.week.cache_read`: what that role used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.roles.week.cache_write`: what that role used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.roles.week.total_tokens`: what that role used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.roles.week.cost`: what that role used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.roles.month.turns`: what that role used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.roles.month.input`: what that role used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.roles.month.output`: what that role used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.roles.month.cache_read`: what that role used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.roles.month.cache_write`: what that role used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.roles.month.total_tokens`: what that role used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `subagent_summary.roles.month.cost`: what that role used in that time. **v1:** nobody picks it out. **v2:** no. **→** add `UsageView.subagents`. v1 works it out for its Usage page, but no panel shows it; the plan gives `usage` "cost by role" (W4-H).
- `get_state` `update.skipped`: the version the user skipped. **v1:** nobody picks it out. **v2:** no. **→** add `UpdateView.skipped`. `update.skip` sets it, and nothing shows it or takes it back.
- `get_state` `update.can_install`: whether this copy can replace itself. **v1:** the window, from its own view of the same state: `window/defaults/panels/update_bar/main.js:101`. **v2:** yes, `view.status: update.problem`. **→** The update bar turns its button off and says why; `problem` must hold that reason.
- `get_state` `jobs.model`: what its note says: its `model`. **v1:** nobody picks it out. **v2:** yes, `doc.open: text`. **→** As in `job_list`: the note at `jobs.path` holds it, and a client has to read the note.
- `get_state` `jobs.prompt`: what its note says: its `prompt`. **v1:** nobody picks it out. **v2:** yes, `doc.open: text`. **→** As in `job_list`: the note at `jobs.path` holds it, and a client has to read the note.
- `get_state` `jobs.access`: what its note says: its `access`. **v1:** nobody picks it out. **v2:** yes, `doc.open: text`. **→** As in `job_list`: the note at `jobs.path` holds it, and a client has to read the note.
- `get_state` `jobs.notify`: what its note says: its `notify`. **v1:** nobody picks it out. **v2:** yes, `doc.open: text`. **→** As in `job_list`: the note at `jobs.path` holds it, and a client has to read the note.
- `get_state` `jobs.timeout`: what its note says: its `timeout`. **v1:** nobody picks it out. **v2:** yes, `doc.open: text`. **→** As in `job_list`: the note at `jobs.path` holds it, and a client has to read the note.
- `get_state` `jobs.max_turns`: what its note says: its `max_turns`. **v1:** nobody picks it out. **v2:** yes, `doc.open: text`. **→** As in `job_list`: the note at `jobs.path` holds it, and a client has to read the note.
- `get_state` `jobs.steps`: what its note says: its `steps`. **v1:** nobody picks it out. **v2:** yes, `doc.open: text`. **→** As in `job_list`: the note at `jobs.path` holds it, and a client has to read the note.
- `get_state` `focus.agents.state`: whether it is there, too old, or still looked for. **v1:** `window/defaults/panels/overlays/main.js:458`. **v2:** yes, `view.start: everywhere.ready`. **→** `still looking` isn't told apart from `missing`.
- `get_state` `focus.run.item`: what is being installed. **v1:** nobody picks it out. **v2:** yes, `tabs.title` in `state.get`. **→** An install runs in a terminal; which tab that is isn't said (`agent.install` answers nothing).
- `get_state` `focus.run.status`: how far it is. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.state` in `state.get`. **→** As above.
- `get_state` `focus.run.code`: the code it ended with. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.exit_code` in `state.get`. **→** As above.
- `get_state` `layout.drawer_width`: Atlas's drawer: its width, and whether it stays open. **v1:** nobody picks it out. **v2:** no. **→** add `NavigationView.drawer_width`. `view.layout` sets both, and no view says them.
- `get_state` `layout.drawer_pinned`: Atlas's drawer: its width, and whether it stays open. **v1:** nobody picks it out. **v2:** no. **→** add `NavigationView.drawer_pinned`. `view.layout` sets both, and no view says them.
- `get_state` `settings.prompt_recall_enabled`: fitting notes and skills are added to a prompt. **v1:** the window, from its own view of the same state: `window/defaults/panels/settings/atlas.js:60`. **v2:** yes, `view.settings: memory_on`. **→** A switch of its own in v1; `memory.set_enabled` is the only one in v2.

### `machine_login` (1)

- `machine_login` `created_id`: the shell tab for the login. **v1:** nobody (looked in `window/defaults/panels/sidebar/model.js`, `window/defaults/panels/modals/machines.js`, `window/defaults/panels/work/notices.js`). **v2:** no. **→** add machine.pair's answer `tab`. no v1 client picks it out, but an agent that sends it by `desk_run` learns the tab only this way.

### `panel.action` (1)

- `panel.action` `hint`: what to tell the user now. **v1:** nobody (looked in `window/defaults/panels/inspector/session.js`, `window/defaults/panels/inspector/main.js`, `window/defaults/panels/inspector/detail.js` and 2 more). **v2:** yes, `Refusal: message`. **→** A hint that comes with success has no place; `tab` is all `panel.action` answers.

### `job_runs` (1)

- `job_runs` `runs.meta.no_summary`: it ended without a report. **v1:** nobody (looked in `window/defaults/panels/jobs/main.js`). **v2:** yes, `job.report: text`. **→** `RunRow` doesn't say it; v1's window never reads it.

### `job_open` (1)

- `job_open` `created_id`: the tab it opened. **v1:** nobody (looked in `window/defaults/panels/jobs/main.js`). **v2:** no. **→** add job.open's answer `tab`. no v1 client picks it out, but an agent that sends it by `desk_run` learns the tab only this way.

### `notifications_list` (2)

- `notifications_list` `notifications.status`: how the job's run ended: finished, needs you, failed. **v1:** ≈ `integrations/pi/lib/state.ts:66`, `integrations/pi/lib/state.ts:67` …. **v2:** yes, `notices.kind` in `notice.list`. **→** Does `NoticeKind` tell the three apart? Otherwise `job.runs` says it.
- `notifications_list` `notifications.pi_session_id`: the conversation, when the session is closed by now. **v1:** ≈ `integrations/pi/lib/state.ts:38`, `integrations/pi/lib/state.ts:173`. **v2:** no. **→** add `NoticeRow.conversation`. v1's docs say that a closed session is opened again with it; no v1 client picks it out, an agent may.

### `markdown_link` (4)

- `markdown_link` `follow`: what the link was: a place in the page, a file, an address. **v1:** nobody (looked in `window/src/surfaces.rs`). **v2:** no. **→** add doc.follow_link's answer `tab`. no v1 client picks it out, but an agent that sends it by `desk_run` learns the tab only this way.
- `markdown_link` `path`: the file it led to. **v1:** ≈ `window/src/surfaces.rs:448`, `window/src/surfaces.rs:467` …. **v2:** no. **→** add doc.follow_link's answer `tab`. no v1 client picks it out, but an agent that sends it by `desk_run` learns the tab only this way.
- `markdown_link` `anchor`: the heading it led to. **v1:** ≈ `window/src/surfaces.rs:1338`, `window/src/surfaces.rs:1422` …. **v2:** no. **→** add doc.follow_link's answer `tab`. no v1 client picks it out, but an agent that sends it by `desk_run` learns the tab only this way.
- `markdown_link` `created_id`: the tab it opened. **v1:** ≈ `window/src/surfaces.rs:1338`, `window/src/surfaces.rs:1423` …. **v2:** no. **→** add doc.follow_link's answer `tab`. no v1 client picks it out, but an agent that sends it by `desk_run` learns the tab only this way.

### `ledger_list` (2)

- `ledger_list` `changes.linked_change_id`: the change this one takes back. **v1:** nobody (no client sends the command by name). **v2:** no. **→** add `LedgerRow.undoes`. an undone change has the state `undone`; which one did it isn't said.
- `ledger_list` `changes.group_id`: changes made together. **v1:** nobody (no client sends the command by name). **v2:** no. **→** add `LedgerRow.group`. `grant.undo_group` takes a group, and `grant.list` lists them.

### `subagent_profiles_get` (11)

- `subagent_profiles_get` `edit.frontmatter`: the head of the file as it stands there. **v1:** ≈ `window/defaults/panels/settings/tools.js:456`. **v2:** yes, `profiles.fields` in `subagent.list`. **→** A head line that v2's fields don't know is kept only if the core keeps it.
- `subagent_profiles_get` `profiles.shadowed_by.harness`: the harness that has its own of the same name. **v1:** ≈ `window/defaults/panels/settings/tools.js:32`, `window/defaults/panels/settings/tools.js:36` …. **v2:** yes, `profiles.shadowed_by` in `subagent.list`. **→** A line of words for each; of a skill v2 says the parts (`Shadow`).
- `subagent_profiles_get` `profiles.shadowed_by.account`: in which account. **v1:** ≈ `window/defaults/panels/settings/tools.js:381`, `window/defaults/panels/settings/tools.js:404`. **v2:** yes, `profiles.shadowed_by` in `subagent.list`. **→** A line of words for each; of a skill v2 says the parts (`Shadow`).
- `subagent_profiles_get` `profiles.shadowed_by.source_path`: its file. **v1:** ≈ `window/defaults/panels/settings/tools.js:158`, `window/defaults/panels/settings/tools.js:173` …. **v2:** yes, `profiles.shadowed_by` in `subagent.list`. **→** A line of words for each; of a skill v2 says the parts (`Shadow`).
- `subagent_profiles_get` `profiles.shadowed_by.scope_kind`: whether that one is a project's or everyone's. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`). **v2:** yes, `profiles.shadowed_by` in `subagent.list`. **→** As above.
- `subagent_profiles_get` `profiles.shadowed_by.pi_native_wins`: which of the two an agent gets. **v1:** ≈ `window/defaults/panels/settings/tools.js:567`, `window/defaults/panels/settings/tools.js:585`. **v2:** yes, `profiles.shadowed_by` in `subagent.list`. **→** A line of words for each; of a skill v2 says the parts (`Shadow`).
- `subagent_profiles_get` `archived.shadowed_by.harness`: the harness that has its own of the same name. **v1:** ≈ `window/defaults/panels/settings/tools.js:32`, `window/defaults/panels/settings/tools.js:36` …. **v2:** yes, `profiles.shadowed_by` in `subagent.list`. **→** A line of words for each; of a skill v2 says the parts (`Shadow`).
- `subagent_profiles_get` `archived.shadowed_by.account`: in which account. **v1:** ≈ `window/defaults/panels/settings/tools.js:381`, `window/defaults/panels/settings/tools.js:404`. **v2:** yes, `profiles.shadowed_by` in `subagent.list`. **→** A line of words for each; of a skill v2 says the parts (`Shadow`).
- `subagent_profiles_get` `archived.shadowed_by.source_path`: its file. **v1:** ≈ `window/defaults/panels/settings/tools.js:158`, `window/defaults/panels/settings/tools.js:173` …. **v2:** yes, `profiles.shadowed_by` in `subagent.list`. **→** A line of words for each; of a skill v2 says the parts (`Shadow`).
- `subagent_profiles_get` `archived.shadowed_by.scope_kind`: whether that one is a project's or everyone's. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`). **v2:** yes, `profiles.shadowed_by` in `subagent.list`. **→** As above.
- `subagent_profiles_get` `archived.shadowed_by.pi_native_wins`: which of the two an agent gets. **v1:** ≈ `window/defaults/panels/settings/tools.js:567`, `window/defaults/panels/settings/tools.js:585`. **v2:** yes, `profiles.shadowed_by` in `subagent.list`. **→** A line of words for each; of a skill v2 says the parts (`Shadow`).

### `mod_check` (1)

- `mod_check` `out_of_band.missing`: its files are gone. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`, `window/defaults/panels/mods/main.js`, `tools/deckhand-cli/mod.odin`). **v2:** yes, `plugins.archived` in `plugin.check`. **→** `archived` doesn't say that somebody deleted the folder.

### `mod_propose` (1)

- `mod_propose` `unchanged`: it is the same as the version there is. **v1:** nobody (looked in `tools/deckhand-cli/mod.odin`, `window/src/host.rs`, `window/src/app.rs`). **v2:** yes, `state` in `plugin.propose`. **→** The same `package` as `current` says it; is that meant?

### `mod_ui_prompt` (1)

- `mod_ui_prompt` `reason`: why there is no answer: closed, no window, too late. **v1:** nobody (looked in `window/src/protected.rs`, `src/js_sandbox/prelude.js`, `tools/deckhand-mod-host/main.odin`). **v2:** yes, `accepted` in `plugin.prompt`. **→** `accepted: false` doesn't say whether the user said no or nobody could be asked.

### `mod_open` (1)

- `mod_open` `again`: it was asked a moment ago, so nothing new was started. **v1:** nobody (looked in `window/defaults/panels/mods/main.js`, `window/defaults/panels/mods/detail.js`). **v2:** yes, `note` in `plugin.open`. **→** `note` can say it, no field does.

### `mod_exec_status` (1)

- `mod_exec_status` `error`: why it couldn't be started. **v1:** nobody (no client sends the command by name). **v2:** yes, `state` in `plugin.exec_status`. **→** `ExecStatusReply` has no field for a program that never started; or is that a refusal of `plugin.exec`?

### `instruction_plan` (2)

- `instruction_plan` `unsupported`: the harness that was asked for has no such file. **v1:** nobody (looked in `window/defaults/panels/settings/instructions.js`, `window/defaults/panels/settings/main.js`). **v2:** no. **→** add `InstructionPlanReply.unsupported`. a refusal would do, when only one harness was asked for.
- `instruction_plan` `evidence_error`: the record of what was written can't be read. **v1:** ≈ `window/defaults/panels/settings/instructions.js:48`. **v2:** yes, `plans.failed` in `library.instruction_plan`. **→** `failed` belongs to one harness, this to the whole answer.

### `setup_template_save` (4)

- `setup_template_save` `previews.items.mode`: whether it sets the tool on or off. **v1:** ≈ `window/defaults/panels/settings/setups.js:14`, `window/defaults/panels/settings/setups.js:45` …. **v2:** no. **→** add `TemplateProjectRow.changes`. v1's window doesn't show it, an agent that asks for the preview gets it.
- `setup_template_save` `previews.items.reason`: why it doesn't. **v1:** `window/defaults/panels/settings/setups.js:34`. **v2:** yes, `projects.blocked` in `library.template_save`. **→** Is the reason in that line?
- `setup_template_save` `previews.items.change`: whether it would change something. **v1:** nobody (looked in `window/defaults/panels/settings/setups.js`). **v2:** no. **→** add `TemplateProjectRow.changes`. v1's window doesn't show it, an agent that asks for the preview gets it.
- `setup_template_save` `previews.removed`: tools the template no longer sets. **v1:** nobody (looked in `window/defaults/panels/settings/setups.js`). **v2:** no. **→** add `TemplateProjectRow.changes`. v1's window doesn't show it, an agent that asks for the preview gets it.

### `setup_template_apply` (4)

- `setup_template_apply` `preview.items.mode`: whether it sets the tool on or off. **v1:** ≈ `window/defaults/panels/settings/setups.js:14`, `window/defaults/panels/settings/setups.js:45` …. **v2:** no. **→** add `TemplateProjectRow.changes`. v1's window doesn't show it, an agent that asks for the preview gets it.
- `setup_template_apply` `preview.items.reason`: why it doesn't. **v1:** `window/defaults/panels/settings/setups.js:34`. **v2:** yes, `projects.blocked` in `library.template_apply`. **→** Is the reason in that line?
- `setup_template_apply` `preview.items.change`: whether it would change something. **v1:** nobody (looked in `window/defaults/panels/settings/setups.js`). **v2:** no. **→** add `TemplateProjectRow.changes`. v1's window doesn't show it, an agent that asks for the preview gets it.
- `setup_template_apply` `preview.removed`: tools the template no longer sets. **v1:** nobody (looked in `window/defaults/panels/settings/setups.js`). **v2:** no. **→** add `TemplateProjectRow.changes`. v1's window doesn't show it, an agent that asks for the preview gets it.

### `setup_template_sync` (4)

- `setup_template_sync` `previews.items.mode`: whether it sets the tool on or off. **v1:** ≈ `window/defaults/panels/settings/setups.js:14`, `window/defaults/panels/settings/setups.js:45` …. **v2:** no. **→** add `TemplateProjectRow.changes`. v1's window doesn't show it, an agent that asks for the preview gets it.
- `setup_template_sync` `previews.items.reason`: why it doesn't. **v1:** `window/defaults/panels/settings/setups.js:34`. **v2:** yes, `projects.blocked` in `library.template_sync`. **→** Is the reason in that line?
- `setup_template_sync` `previews.items.change`: whether it would change something. **v1:** nobody (looked in `window/defaults/panels/settings/setups.js`). **v2:** no. **→** add `TemplateProjectRow.changes`. v1's window doesn't show it, an agent that asks for the preview gets it.
- `setup_template_sync` `previews.removed`: tools the template no longer sets. **v1:** nobody (looked in `window/defaults/panels/settings/setups.js`). **v2:** no. **→** add `TemplateProjectRow.changes`. v1's window doesn't show it, an agent that asks for the preview gets it.

### `dry_dock_create` (1)

- `dry_dock_create` `dock.root_dir`: its folder. **v1:** nobody (looked in `window/defaults/panels/dry_dock/main.js`). **v2:** yes, `dock.list: docks.folder`. **→** An agent that makes a dock wants its folder at once.

### `dry_dock_add_resource` (1)

- `dry_dock_add_resource` `dock.root_dir`: its folder. **v1:** nobody (looked in `window/defaults/panels/dry_dock/main.js`). **v2:** yes, `dock.list: docks.folder`. **→** An agent that makes a dock wants its folder at once.

### `dry_dock_remove_resource` (1)

- `dry_dock_remove_resource` `dock.root_dir`: its folder. **v1:** nobody (looked in `window/defaults/panels/dry_dock/main.js`). **v2:** yes, `dock.list: docks.folder`. **→** An agent that makes a dock wants its folder at once.

## 3. There under another name, or not needed (1081)

### `get_state` (509)

- `get_state` `projects.id`: the project's number. **v1:** `integrations/pi/lib/state.ts:18`. **v2:** yes, `projects.project` in `state.get`.
- `get_state` `projects.machine`: the name of the machine it is on; left out here. **v1:** `integrations/pi/lib/state.ts:39`. **v2:** yes, `projects.project` in `state.get`. **→** The machine is in the id (`…@16 hex digits`), its name in view.workspaces: machines.name.
- `get_state` `projects.cwd`: its folder. **v1:** `integrations/pi/lib/state.ts:20`. **v2:** yes, `projects.folder` in `state.get`.
- `get_state` `projects.label`: its folder, shortened for reading. **v1:** `integrations/pi/lib/state.ts:20`. **v2:** yes, `projects.name` in `state.get`. **→** A client shortens the folder itself.
- `get_state` `projects.dir`: the folder where pi keeps its sessions. **v1:** nobody picks it out. **v2:** no. **→** not needed: only pi's own files; a conversation is opened by its id.
- `get_state` `projects.hidden_reason`: why it isn't listed: by the user, temporary, or its folder is gone. **v1:** nobody picks it out. **v2:** yes, `projects.hidden` in `state.get`. **→** `temporary` and `missing` beside it say the rest.
- `get_state` `projects.temp`: whether it is a temporary folder. **v1:** nobody picks it out. **v2:** yes, `projects.temporary` in `state.get`.
- `get_state` `projects.group_dir`: the folder whose group row it stands in. **v1:** nobody picks it out. **v2:** yes, `projects.group` in `state.get`.
- `get_state` `sessions.id`: a saved pi conversation of the chosen project. **v1:** `integrations/pi/lib/state.ts:242`. **v2:** yes, `view.history: conversation`.
- `get_state` `sessions.path`: the file it is in. **v1:** nobody picks it out. **v2:** no. **→** not needed: the core finds a conversation's file by its id; no client opens it.
- `get_state` `sessions.when`: when it was last used. **v1:** `integrations/pi/lib/state.ts:242`. **v2:** yes, `view.history: changed`.
- `get_state` `chats.id`: a saved chat. **v1:** `integrations/pi/lib/state.ts:55`. **v2:** yes, `view.history: conversation`.
- `get_state` `chats.path`: the file it is in. **v1:** nobody picks it out. **v2:** no. **→** not needed: the core finds a conversation's file by its id; no client opens it.
- `get_state` `chats.when`: when it was last used. **v1:** nobody picks it out. **v2:** yes, `view.history: changed`.
- `get_state` `chats.title`: its title. **v1:** nobody picks it out. **v2:** yes, `view.history: title`.
- `get_state` `sidebar.pinned_projects`: the pinned projects. **v1:** nobody picks it out. **v2:** yes, `projects.pinned` in `state.get`.
- `get_state` `sidebar.pinned_sessions`: the pinned sessions. **v1:** nobody picks it out. **v2:** yes, `sessions.pinned` in `state.get`.
- `get_state` `sidebar.hidden_projects`: the hidden projects. **v1:** nobody picks it out. **v2:** yes, `projects.hidden` in `state.get`.
- `get_state` `sidebar.hidden_sessions`: the hidden sessions. **v1:** nobody picks it out. **v2:** yes, `sessions.hidden` in `state.get`.
- `get_state` `sidebar.sort.projects`: how that part of the sidebar is sorted. **v1:** nobody picks it out. **v2:** yes, `view.navigation: sort.projects`.
- `get_state` `sidebar.sort.sessions`: how that part of the sidebar is sorted. **v1:** nobody picks it out. **v2:** yes, `view.navigation: sort.sessions`.
- `get_state` `sidebar.sort.chats`: how that part of the sidebar is sorted. **v1:** nobody picks it out. **v2:** yes, `view.navigation: sort.chats`.
- `get_state` `sidebar.folded.open`: whether that part of the sidebar is folded. **v1:** nobody picks it out. **v2:** yes, `view.navigation: folded`.
- `get_state` `sidebar.folded.projects`: whether that part of the sidebar is folded. **v1:** nobody picks it out. **v2:** yes, `view.navigation: folded`.
- `get_state` `sidebar.folded.chats`: whether that part of the sidebar is folded. **v1:** nobody picks it out. **v2:** yes, `view.navigation: folded`.
- `get_state` `sidebar.folded.this_mac`: whether that part of the sidebar is folded. **v1:** nobody picks it out. **v2:** yes, `view.navigation: folded`.
- `get_state` `sidebar.folded.usage`: whether that part of the sidebar is folded. **v1:** nobody picks it out. **v2:** yes, `view.navigation: folded`.
- `get_state` `sidebar.view`: how the sidebar groups the sessions. **v1:** nobody picks it out. **v2:** yes, `view.navigation: sidebar`.
- `get_state` `sidebar.show_hidden`: whether hidden rows are shown. **v1:** nobody picks it out. **v2:** yes, `view.navigation: filter.show_hidden`.
- `get_state` `sidebar.expanded`: the rows that are open. **v1:** nobody picks it out. **v2:** yes, `view.navigation: expanded`.
- `get_state` `sidebar.filter.text`: the sidebar's filter. **v1:** nobody picks it out. **v2:** yes, `view.navigation: filter.text`.
- `get_state` `sidebar.filter.running`: the sidebar's filter. **v1:** nobody picks it out. **v2:** yes, `view.navigation: filter.running`.
- `get_state` `sidebar.filter.waiting`: the sidebar's filter. **v1:** nobody picks it out. **v2:** yes, `view.navigation: filter.waiting`.
- `get_state` `sidebar.filter.pinned`: the sidebar's filter. **v1:** nobody picks it out. **v2:** yes, `view.navigation: filter.pinned`.
- `get_state` `open_sessions.id`: the session's number. **v1:** `integrations/pi/lib/state.ts:174`, `tools/deckhand-cli/format.odin:527`. **v2:** yes, `sessions.session` in `state.get`.
- `get_state` `open_sessions.machine`: the name of the machine it is on. **v1:** nobody picks it out. **v2:** yes, `sessions.placement` in `state.get`. **→** The machine is in the id, its name in view.workspaces: machines.name.
- `get_state` `open_sessions.agent`: whether pi, Claude Code or no agent is its main tab. **v1:** `integrations/pi/lib/state.ts:173`, `window/src/app.rs:174`. **v2:** yes, `agents.harness` in `state.get`. **→** Of the agent in its `active` tab.
- `get_state` `open_sessions.claude_session_id`: its Claude Code conversation. **v1:** `integrations/pi/lib/state.ts:38`. **v2:** yes, `sessions.conversation` in `state.get`.
- `get_state` `open_sessions.pi_session_id`: its pi conversation. **v1:** `integrations/pi/lib/state.ts:38`. **v2:** yes, `sessions.conversation` in `state.get`.
- `get_state` `open_sessions.session_dir`: the folder of its pi session file. **v1:** nobody picks it out. **v2:** no. **→** not needed: the core finds a conversation's file by its id; no client opens it.
- `get_state` `open_sessions.session_file`: its pi session file. **v1:** nobody picks it out. **v2:** no. **→** not needed: the core finds a conversation's file by its id; no client opens it.
- `get_state` `open_sessions.project_id`: its project. **v1:** `integrations/pi/lib/state.ts:172`. **v2:** yes, `sessions.project` in `state.get`.
- `get_state` `open_sessions.cwd`: its folder. **v1:** nobody picks it out. **v2:** yes, `sessions.folder` in `state.get`.
- `get_state` `open_sessions.active_tab`: the tab that is shown. **v1:** `integrations/pi/lib/state.ts:101`. **v2:** yes, `sessions.active` in `state.get`.
- `get_state` `open_sessions.panes.slot`: v1's place for it in memory. **v1:** nobody picks it out. **v2:** no. **→** not needed: a number inside v1's core; no client uses it.
- `get_state` `open_sessions.panes.rect.x`: where the pane was drawn last, in points. **v1:** nobody picks it out. **v2:** no. **→** not needed: the window lays its panes out itself; the core needs only the terminal's size.
- `get_state` `open_sessions.panes.rect.y`: where the pane was drawn last, in points. **v1:** nobody picks it out. **v2:** no. **→** not needed: the window lays its panes out itself; the core needs only the terminal's size.
- `get_state` `open_sessions.panes.rect.w`: where the pane was drawn last, in points. **v1:** nobody picks it out. **v2:** no. **→** not needed: the window lays its panes out itself; the core needs only the terminal's size.
- `get_state` `open_sessions.panes.rect.h`: where the pane was drawn last, in points. **v1:** nobody picks it out. **v2:** no. **→** not needed: the window lays its panes out itself; the core needs only the terminal's size.
- `get_state` `open_sessions.ide.panes.rect.x`: where the pane was drawn last, in points. **v1:** nobody picks it out. **v2:** no. **→** not needed: the window lays its panes out itself; the core needs only the terminal's size.
- `get_state` `open_sessions.ide.panes.rect.y`: where the pane was drawn last, in points. **v1:** nobody picks it out. **v2:** no. **→** not needed: the window lays its panes out itself; the core needs only the terminal's size.
- `get_state` `open_sessions.ide.panes.rect.w`: where the pane was drawn last, in points. **v1:** nobody picks it out. **v2:** no. **→** not needed: the window lays its panes out itself; the core needs only the terminal's size.
- `get_state` `open_sessions.ide.panes.rect.h`: where the pane was drawn last, in points. **v1:** nobody picks it out. **v2:** no. **→** not needed: the window lays its panes out itself; the core needs only the terminal's size.
- `get_state` `open_sessions.home`: it is Atlas's own session. **v1:** `window/src/app.rs:174`. **v2:** yes, `view.atlas: session`.
- `get_state` `open_sessions.origin.job`: the job whose run opened it. **v1:** `integrations/pi/lib/state.ts:44`. **v2:** yes, `view.jobs: jobs.last.opened.session`. **→** `JobRow.last.opened` and `job.runs` name the sessions a run opened.
- `get_state` `open_sessions.origin.run`: that run. **v1:** nobody picks it out. **v2:** yes, `job.runs: runs.run`.
- `get_state` `open_sessions.comments.id`: a comment that wasn't sent yet. **v1:** nobody picks it out. **v2:** yes, `comment.list: comments.comment`.
- `get_state` `open_sessions.comments.source`: what it is on. **v1:** nobody picks it out. **v2:** yes, `comment.list: comments.source`.
- `get_state` `open_sessions.comments.tab_id`: the tab it is on. **v1:** nobody picks it out. **v2:** yes, `comment.list: comments.tab`.
- `get_state` `open_sessions.comments.what`: the thing it is on, in words. **v1:** nobody picks it out. **v2:** yes, `comment.list: comments.what`.
- `get_state` `open_sessions.comments.text`: its text. **v1:** nobody picks it out. **v2:** yes, `comment.list: comments.text`.
- `get_state` `open_sessions.comments.crop`: the file with its picture. **v1:** nobody picks it out. **v2:** yes, `comment.list: comments.has_crop`.
- `get_state` `open_sessions.comments.file`: the file it is on. **v1:** nobody picks it out. **v2:** yes, `comment.list: comments.path`.
- `get_state` `open_sessions.comments.line`: the line. **v1:** nobody picks it out. **v2:** yes, `comment.list: comments.line`.
- `get_state` `open_sessions.comments.resolved`: whether it is done with. **v1:** nobody picks it out. **v2:** yes, `comment.list: comments.resolved`.
- `get_state` `open_sessions.comments_sending`: they are on their way now. **v1:** nobody picks it out. **v2:** no. **→** not needed: the count (`sessions.unsent_comments`) goes to 0 when they were taken; nobody shows the moment between.
- `get_state` `open_sessions.agent_status`: the session's dot. **v1:** nobody picks it out. **v2:** yes, `sessions.mark` in `state.get`.
- `get_state` `open_sessions.tabs.id`: the tab's number. **v1:** `integrations/pi/lib/state.ts:65`. **v2:** yes, `tabs.tab` in `state.get`.
- `get_state` `open_sessions.tabs.machine`: the name of the machine it is on. **v1:** nobody picks it out. **v2:** yes, `tabs.placement` in `state.get`. **→** The machine is in the id, its name in view.workspaces: machines.name.
- `get_state` `open_sessions.tabs.kind`: what it is: pi, shell, editor…. **v1:** `integrations/pi/lib/state.ts:65`. **v2:** yes, `tabs.shows.kind` in `state.get`.
- `get_state` `open_sessions.tabs.title`: its title. **v1:** `integrations/pi/lib/state.ts:65`. **v2:** yes, `tabs.title` in `state.get`.
- `get_state` `open_sessions.tabs.view`: which view it is: a diff's side, or a page of Atlas. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.view` in `state.get`.
- `get_state` `open_sessions.tabs.on_screen`: whether the user sees it. **v1:** nobody picks it out. **v2:** yes, `view.panes: nodes.active`. **→** With view.desk: session; `browser.screenshot` says `on_screen` itself.
- `get_state` `open_sessions.tabs.holder_term`: the holder's number for its terminal. **v1:** nobody picks it out. **v2:** no. **→** not needed: a number between the core and the holder.
- `get_state` `open_sessions.tabs.pid`: the process number. **v1:** nobody picks it out. **v2:** no. **→** not needed: v2 stops and asks by `TabId`; the holder knows the process.
- `get_state` `open_sessions.tabs.inexact`: after a restart its picture isn't exactly what it was. **v1:** nobody picks it out. **v2:** no. **→** not needed: §3.4: v2 rebuilds it from the bytes, so there is no such case.
- `get_state` `open_sessions.tabs.holder_lost`: the holder that ran it stopped. **v1:** nobody picks it out. **v2:** yes, `view.status: holder`.
- `get_state` `open_sessions.tabs.holder_degraded`: an older holder still runs it after an update. **v1:** nobody picks it out. **v2:** yes, `view.status: holder`.
- `get_state` `open_sessions.tabs.cwd`: its folder. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.folder` in `state.get`.
- `get_state` `open_sessions.tabs.path`: the file it shows. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.path` in `state.get`.
- `get_state` `open_sessions.tabs.preview`: it is a preview that the next file replaces. **v1:** nobody picks it out. **v2:** yes, `tabs.preview` in `state.get`.
- `get_state` `open_sessions.tabs.dirty`: it has changes that aren't saved. **v1:** nobody picks it out. **v2:** yes, `view.docs: saved_rev`. **→** Unsaved when `rev` isn't `saved_rev`.
- `get_state` `open_sessions.tabs.root`: the checkout whose changes it shows. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.root` in `state.get`.
- `get_state` `open_sessions.tabs.mode`: how the page is commented: off, element, area…. **v1:** nobody picks it out. **v2:** no. **→** not needed: a matter of the window that draws it.
- `get_state` `open_sessions.tabs.annot_ready`: the page is ready to be commented on. **v1:** nobody picks it out. **v2:** no. **→** not needed: a matter of the window that draws it.
- `get_state` `open_sessions.tabs.doc_url`: the address the comments are on. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.url` in `state.get`.
- `get_state` `open_sessions.tabs.markers.comment_id`: the comment of a mark on the page. **v1:** nobody picks it out. **v2:** yes, `comment.list: comments.comment`.
- `get_state` `open_sessions.tabs.markers.n`: the number in the mark. **v1:** nobody picks it out. **v2:** yes, `comment.list: comments.number`.
- `get_state` `open_sessions.tabs.markers.kind`: where the mark is drawn on the page. **v1:** nobody picks it out. **v2:** no. **→** not needed: the window draws its marks from what the user pointed at; no other client can.
- `get_state` `open_sessions.tabs.markers.selector`: where the mark is drawn on the page. **v1:** nobody picks it out. **v2:** no. **→** not needed: the window draws its marks from what the user pointed at; no other client can.
- `get_state` `open_sessions.tabs.markers.url`: where the mark is drawn on the page. **v1:** nobody picks it out. **v2:** no. **→** not needed: the window draws its marks from what the user pointed at; no other client can.
- `get_state` `open_sessions.tabs.markers.box`: where the mark is drawn on the page. **v1:** nobody picks it out. **v2:** no. **→** not needed: the window draws its marks from what the user pointed at; no other client can.
- `get_state` `open_sessions.tabs.markers.where`: where the mark is drawn on the page. **v1:** nobody picks it out. **v2:** no. **→** not needed: the window draws its marks from what the user pointed at; no other client can.
- `get_state` `open_sessions.tabs.markers.badge`: where the mark is drawn on the page. **v1:** nobody picks it out. **v2:** no. **→** not needed: the window draws its marks from what the user pointed at; no other client can.
- `get_state` `open_sessions.tabs.zoom`: how large the page is shown. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.per_cent_zoom` in `state.get`.
- `get_state` `open_sessions.tabs.crashed`: the page crashed. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.error` in `state.get`.
- `get_state` `open_sessions.tabs.devtools`: its developer tools are open. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.devtools` in `state.get`.
- `get_state` `open_sessions.tabs.dialog.kind`: the page asks: which kind of question. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.asks.kind` in `state.get`.
- `get_state` `open_sessions.tabs.dialog.message`: its text. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.asks.message` in `state.get`.
- `get_state` `open_sessions.tabs.dialog.origin`: whose page asks. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.asks.origin` in `state.get`.
- `get_state` `open_sessions.tabs.permission.what`: what the page wants to be allowed. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.asks.what` in `state.get`.
- `get_state` `open_sessions.tabs.permission.origin`: whose page asks. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.asks.origin` in `state.get`.
- `get_state` `open_sessions.tabs.download_ask.id`: a download that asks first. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.downloads.download` in `state.get`. **→** With `asks_first`.
- `get_state` `open_sessions.tabs.download_ask.name`: its file name. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.downloads.name` in `state.get`.
- `get_state` `open_sessions.tabs.popups_blocked`: how many windows of the page were stopped. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.popups_blocked` in `state.get`.
- `get_state` `open_sessions.tabs.find.text`: the find bar. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.find.text` in `state.get`.
- `get_state` `open_sessions.tabs.find.matches`: the find bar. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.find.matches` in `state.get`.
- `get_state` `open_sessions.tabs.find.active`: the find bar. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.find.active` in `state.get`.
- `get_state` `open_sessions.tabs.downloads.id`: a download. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.downloads.download` in `state.get`.
- `get_state` `open_sessions.tabs.downloads.name`: its file name. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.downloads.name` in `state.get`.
- `get_state` `open_sessions.tabs.downloads.state`: running, done or failed. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.downloads.done` in `state.get`. **→** With `failed`.
- `get_state` `open_sessions.tabs.downloads.received`: how much is here. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.downloads.received` in `state.get`.
- `get_state` `open_sessions.tabs.downloads.total`: how much it will be. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.downloads.total` in `state.get`.
- `get_state` `open_sessions.tabs.downloads.dismissed`: the user closed its row. **v1:** nobody picks it out. **v2:** no. **→** not needed: a closed row isn't in the list.
- `get_state` `open_sessions.tabs.downloads.quarantined`: macOS marked the file as from the web. **v1:** nobody picks it out. **v2:** no. **→** not needed: the system's own mark on the file; nobody shows it.
- `get_state` `open_sessions.tabs.agent.who`: the agent that drives the page. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.agent` in `state.get`.
- `get_state` `open_sessions.tabs.agent.recording`: the page's console and network are recorded for it. **v1:** nobody picks it out. **v2:** yes, `browser.console: recording.on`.
- `get_state` `open_sessions.tabs.agent.target`: where on the page it points. **v1:** nobody picks it out. **v2:** no. **→** not needed: a matter of the window that draws it.
- `get_state` `open_sessions.tabs.agent.acting`: it acted a moment ago. **v1:** nobody picks it out. **v2:** no. **→** not needed: a matter of the window that draws it.
- `get_state` `open_sessions.tabs.agent.control`: the user took the page over. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.taken_over` in `state.get`.
- `get_state` `open_sessions.tabs.upload_ask.files`: the files an agent wants to upload. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.asks.files` in `state.get`.
- `get_state` `open_sessions.tabs.upload_ask.who`: which agent. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.asks.by` in `state.get`.
- `get_state` `open_sessions.tabs.url`: the page's address. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.url` in `state.get`.
- `get_state` `open_sessions.tabs.loading`: it is loading. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.loading` in `state.get`.
- `get_state` `open_sessions.tabs.can_back`: there is a page before. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.can_go_back` in `state.get`.
- `get_state` `open_sessions.tabs.can_forward`: there is a page after. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.can_go_forward` in `state.get`.
- `get_state` `open_sessions.tabs.blocked_popup`: the address of the last one. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.blocked_popup` in `state.get`.
- `get_state` `open_sessions.tabs.opened_by_name`: that plugin's name. **v1:** nobody picks it out. **v2:** yes, `view.plugins: about.name`.
- `get_state` `open_sessions.tabs.page`: whether the page has a place in the browser: open, waiting, unloaded, closed. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.page` in `state.get`.
- `get_state` `open_sessions.tabs.app_status`: how the app is. **v1:** `integrations/pi/lib/state.ts:67`, `integrations/pi/lib/app.ts:135`. **v2:** yes, `tabs.shows.state` in `state.get`.
- `get_state` `open_sessions.tabs.exit_code`: the code its program ended with. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.exit_code` in `state.get`.
- `get_state` `open_sessions.tabs.frames`: how many pictures the app drew. **v1:** nobody picks it out. **v2:** no. **→** not needed: measurements of the window; no client reads them.
- `get_state` `open_sessions.tabs.inspect`: the app is being inspected. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.inspected` in `state.get`.
- `get_state` `open_sessions.tabs.boxes`: how many parts the app named. **v1:** nobody picks it out. **v2:** no. **→** not needed: measurements of the window; no client reads them.
- `get_state` `open_sessions.tabs.ring_gen`: the picture memory it shares with the window. **v1:** nobody picks it out. **v2:** no. **→** not needed: measurements of the window; no client reads them.
- `get_state` `open_sessions.tabs.ring_w`: the picture memory it shares with the window. **v1:** nobody picks it out. **v2:** no. **→** not needed: measurements of the window; no client reads them.
- `get_state` `open_sessions.tabs.ring_h`: the picture memory it shares with the window. **v1:** nobody picks it out. **v2:** no. **→** not needed: measurements of the window; no client reads them.
- `get_state` `open_sessions.tabs.claude_session_id`: the agent's conversation. **v1:** `integrations/pi/lib/state.ts:38`. **v2:** yes, `agents.conversation` in `state.get`.
- `get_state` `open_sessions.tabs.turn`: whether its turn runs. **v1:** `integrations/pi/lib/state.ts:72`. **v2:** yes, `agents.activity.state` in `state.get`.
- `get_state` `open_sessions.tabs.held`: how many texts wait to be typed into it. **v1:** `integrations/pi/lib/state.ts:73`. **v2:** yes, `tabs.shows.held` in `state.get`.
- `get_state` `open_sessions.tabs.argc`: how many arguments it was started with. **v1:** nobody picks it out. **v2:** no. **→** not needed: a number for v1's own tests.
- `get_state` `open_sessions.tabs.harness`: which harness it is. **v1:** nobody picks it out. **v2:** yes, `agents.harness` in `state.get`.
- `get_state` `open_sessions.tabs.account`: its account. **v1:** nobody picks it out. **v2:** yes, `agents.account` in `state.get`.
- `get_state` `open_sessions.tabs.model`: its model. **v1:** nobody picks it out. **v2:** yes, `agents.model` in `state.get`.
- `get_state` `open_sessions.tabs.background`: work it started still runs. **v1:** nobody picks it out. **v2:** yes, `agents.tasks` in `state.get`.
- `get_state` `open_sessions.tabs.hooks`: its hooks never spoke, so Deckhand can't see what it does. **v1:** nobody picks it out. **v2:** yes, `agents.activity.state` in `state.get`. **→** `unknown`.
- `get_state` `open_sessions.tabs.signed_out`: its harness isn't signed in. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.banner.kind` in `state.get`.
- `get_state` `open_sessions.tabs.claude_version_old`: this Claude Code is too old for some of what Deckhand does. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.banner.kind` in `state.get`. **→** `update`.
- `get_state` `open_sessions.tabs.codex_version_old`: the same for Codex. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.banner.kind` in `state.get`. **→** `update`.
- `get_state` `open_sessions.tabs.source`: a Markdown tab shows its source. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.view` in `state.get`. **→** `editor` instead of `page`.
- `get_state` `open_sessions.tabs.line`: the line at the top. **v1:** nobody picks it out. **v2:** yes, `doc.state: visible.from`.
- `get_state` `open_sessions.tabs.links`: how many of them the page has. **v1:** nobody picks it out. **v2:** no. **→** not needed: counts for v1's own tests; no client reads them.
- `get_state` `open_sessions.tabs.headings`: how many of them the page has. **v1:** nobody picks it out. **v2:** no. **→** not needed: counts for v1's own tests; no client reads them.
- `get_state` `open_sessions.tabs.matches`: how many of them the page has. **v1:** nobody picks it out. **v2:** no. **→** not needed: counts for v1's own tests; no client reads them.
- `get_state` `open_sessions.tabs.agent_status.dot`: the tab's dot. **v1:** nobody picks it out. **v2:** yes, `tabs.mark` in `state.get`.
- `get_state` `open_sessions.tabs.agent_status.source`: whether the agent or its program said so. **v1:** nobody picks it out. **v2:** no. **→** not needed: the mark is worked out in one place; `tabs.report` shows what the program itself said.
- `get_state` `open_sessions.tabs.agent_status.unseen`: it finished and the user hasn't looked. **v1:** nobody picks it out. **v2:** yes, `tabs.mark` in `state.get`. **→** `unseen`.
- `get_state` `open_sessions.tabs.agent_status.at`: when that was said. **v1:** nobody picks it out. **v2:** yes, `agents.activity.since` in `state.get`.
- `get_state` `open_sessions.tabs.agent_status.osc7501.progress`: how far it is. **v1:** nobody picks it out. **v2:** yes, `tabs.report.per_cent` in `state.get`.
- `get_state` `open_sessions.tabs.agent_status.osc7501.app`: which program says it. **v1:** nobody picks it out. **v2:** yes, `tabs.report.by` in `state.get`.
- `get_state` `open_sessions.tabs.agent_status.osc7501.id`: that program's own number for it. **v1:** nobody picks it out. **v2:** no. **→** not needed: a program's own number; the core joins its reports by it.
- `get_state` `open_sessions.tabs.agent_status.osc7501.title`: the report's title. **v1:** nobody picks it out. **v2:** yes, `tabs.report.message` in `state.get`.
- `get_state` `open_sessions.tabs.agent_status.osc7501.message`: the report's text. **v1:** nobody picks it out. **v2:** yes, `tabs.report.message` in `state.get`.
- `get_state` `open_sessions.tabs.agent_status.osc7501.records`: how many reports are open at once. **v1:** nobody picks it out. **v2:** no. **→** not needed: the tab shows the most urgent one.
- `get_state` `open_sessions.tabs.agent_status.osc7501.at`: when it was made. **v1:** nobody picks it out. **v2:** yes, `tabs.report.at` in `state.get`.
- `get_state` `open_sessions.tabs.waiting`: it waits for the user. **v1:** `integrations/pi/lib/state.ts:348`. **v2:** yes, `agents.activity.state` in `state.get`. **→** `needs_user`.
- `get_state` `open_sessions.tabs.question`: it ended with a question. **v1:** `integrations/pi/lib/state.ts:348`. **v2:** yes, `tabs.mark` in `state.get`. **→** `question`.
- `get_state` `open_sessions.tabs.thinking`: how hard it thinks. **v1:** nobody picks it out. **v2:** yes, `agents.thinking` in `state.get`.
- `get_state` `open_sessions.tabs.blockers`: what in the background keeps it from being done. **v1:** `integrations/pi/lib/state.ts:76`. **v2:** yes, `agents.activity.what` in `state.get`. **→** With agents.tasks.title.
- `get_state` `open_sessions.tabs.reload.stale`: a file it reads at its start changed. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.banner.kind` in `state.get`. **→** `reload` or `restart`.
- `get_state` `open_sessions.tabs.reload.note`: what went wrong with it. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.banner.text` in `state.get`.
- `get_state` `open_sessions.tabs.panels.panel`: a panel's name. **v1:** `integrations/pi/lib/state.ts:77`. **v2:** yes, `tabs.shows.panels.panel` in `state.get`.
- `get_state` `open_sessions.tabs.panels.title`: its title. **v1:** `integrations/pi/lib/state.ts:77`. **v2:** yes, `tabs.shows.panels.title` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.text`: a row of the panel: its `text`. **v1:** `integrations/pi/lib/state.ts:77`. **v2:** yes, `tabs.shows.panels.rows.text` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.tone`: a row of the panel: its `tone`. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.tone` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.head`: the row is a heading. **v1:** `integrations/pi/lib/state.ts:77`. **v2:** yes, `tabs.shows.panels.rows.heading` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.id`: a row of the panel: its `id`. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.id` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.copy_id`: what a click copies. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.copy` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.title`: a row of the panel: its `title`. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.title` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.subtitle`: a row of the panel: its `subtitle`. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.subtitle` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.badge`: a row of the panel: its `badge`. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.badge` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.chips.label`: a small label in the row. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.chips.label` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.chips.tone`: a small label in the row. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.chips.tone` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.started_ms`: when it began. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.started` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.ended_ms`: when it ended. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.ended` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.clickable`: a click does something. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.opens` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.actions.id`: a button in the row. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.actions.id` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.actions.label`: a button in the row. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.actions.label` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.actions.tone`: a button in the row. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.actions.tone` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.actions.confirm`: the button asks first. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.actions.asks_first` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.actions.prompt`: a button in the row. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.actions.prompt` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.progress`: a row of the panel: its `progress`. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.progress` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.progress_tone`: a row of the panel: its `progress_tone`. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.progress_tone` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.cost_text`: what it cost. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.cost` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.indent`: a row of the panel: its `indent`. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.indent` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.collapsed`: a row of the panel: its `collapsed`. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.collapsed` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.group_id`: the row it folds away with. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.group` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.worktree_cwd`: the worktree a subagent works in. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.details.worktree` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.task`: a subagent's `task`. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.details.task` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.output`: a subagent's `output`. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.details.output` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.cwd`: a subagent's folder. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.details.folder` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.exit_code`: a subagent's `exit_code`. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.details.exit_code` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.skills`: a subagent's `skills`. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.details.skills` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.tokens_in`: a subagent's `tokens_in`. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.details.tokens_in` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.tokens_out`: a subagent's `tokens_out`. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.details.tokens_out` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.tokens_cache`: tokens it read from the cache. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.details.tokens_cached` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.context_tokens`: how full its context is. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.details.context_used` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.context_limit`: how large its context is. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.details.context_window` in `state.get`.
- `get_state` `open_sessions.tabs.panels.rows.thinking`: a subagent's `thinking`. **v1:** nobody picks it out. **v2:** yes, `tabs.shows.panels.rows.details.thinking` in `state.get`.
- `get_state` `shown_before`: the session that was shown before this one. **v1:** nobody picks it out. **v2:** yes, `view.desk: back_to`.
- `get_state` `pi_installed`: whether that harness is installed. **v1:** nobody picks it out. **v2:** yes, `view.tools: harnesses.installed`.
- `get_state` `claude_installed`: whether that harness is installed. **v1:** nobody picks it out. **v2:** yes, `view.tools: harnesses.installed`.
- `get_state` `codex_installed`: whether that harness is installed. **v1:** nobody picks it out. **v2:** yes, `view.tools: harnesses.installed`.
- `get_state` `agy_installed`: whether that harness is installed. **v1:** nobody picks it out. **v2:** yes, `view.tools: harnesses.installed`.
- `get_state` `claude_accounts.label`: an account's name. **v1:** `window/defaults/panels/settings/harnesses.js:84`. **v2:** yes, `view.settings: accounts.account`.
- `get_state` `codex_accounts.label`: an account's name. **v1:** `window/defaults/panels/settings/harnesses.js:84`. **v2:** yes, `view.settings: accounts.account`.
- `get_state` `claude_accounts.source`: whether the user added it or Deckhand found it. **v1:** nobody picks it out. **v2:** no. **→** not needed: what follows from it is whether it can be removed, and `agent.account.remove` refuses when not.
- `get_state` `codex_accounts.source`: whether the user added it or Deckhand found it. **v1:** nobody picks it out. **v2:** no. **→** not needed: what follows from it is whether it can be removed, and `agent.account.remove` refuses when not.
- `get_state` `claude_accounts.default`: it is the harness's own account. **v1:** nobody picks it out. **v2:** yes, `view.settings: accounts.is_default`.
- `get_state` `codex_accounts.default`: it is the harness's own account. **v1:** nobody picks it out. **v2:** yes, `view.settings: accounts.is_default`.
- `get_state` `claude_accounts.chosen`: it is the one new agents get. **v1:** nobody picks it out. **v2:** yes, `view.settings: accounts.is_default`.
- `get_state` `codex_accounts.chosen`: it is the one new agents get. **v1:** nobody picks it out. **v2:** yes, `view.settings: accounts.is_default`.
- `get_state` `antigravity_accounts.name`: an account's name. **v1:** `window/defaults/panels/settings/harnesses.js:84`. **v2:** yes, `view.settings: accounts.account`.
- `get_state` `antigravity_accounts.label`: an account's name. **v1:** `window/defaults/panels/settings/harnesses.js:84`. **v2:** yes, `view.settings: accounts.account`.
- `get_state` `antigravity_accounts.source`: whether the user added it or Deckhand found it. **v1:** nobody picks it out. **v2:** no. **→** not needed: what follows from it is whether it can be removed, and `agent.account.remove` refuses when not.
- `get_state` `antigravity_accounts.signed_in`: whether it is signed in. **v1:** nobody picks it out. **v2:** yes, `view.settings: accounts.signed_in`.
- `get_state` `antigravity_accounts.keyring`: its sign-in is in the system's keychain. **v1:** nobody picks it out. **v2:** no. **→** not needed: where the sign-in is kept matters to the core and pi's extension, which look at the store themselves.
- `get_state` `antigravity_accounts.chosen`: it is the one new agents get. **v1:** nobody picks it out. **v2:** yes, `view.settings: accounts.is_default`.
- `get_state` `machines.no`: its number, which v1 packs into ids. **v1:** nobody picks it out. **v2:** no. **→** not needed: in v2 an id names its machine by itself.
- `get_state` `machines.version`: the machine's `version`. **v1:** nobody picks it out. **v2:** yes, `view.workspaces: machines.version`.
- `get_state` `machines.os`: the machine's `os`. **v1:** nobody picks it out. **v2:** yes, `view.workspaces: machines.os`.
- `get_state` `machines.arch`: the machine's `arch`. **v1:** nobody picks it out. **v2:** yes, `view.workspaces: machines.arch`.
- `get_state` `machines.error`: what is wrong. **v1:** nobody picks it out. **v2:** yes, `view.workspaces: machines.problem`.
- `get_state` `machines.job`: what Deckhand does there now. **v1:** nobody picks it out. **v2:** yes, `view.workspaces: machines.doing`.
- `get_state` `machines.job_note`: what Deckhand does there now. **v1:** nobody picks it out. **v2:** yes, `view.workspaces: machines.doing`.
- `get_state` `machines.update`: an update is offered. **v1:** nobody picks it out. **v2:** yes, `view.workspaces: machines.can_update`.
- `get_state` `machines.linger`: its programs run on after the user logs out. **v1:** nobody picks it out. **v2:** yes, `view.workspaces: machines.starts_at_login`.
- `get_state` `machines.codex`: whether that harness is installed there. **v1:** nobody picks it out. **v2:** yes, `view.start: machines.rows.ready`.
- `get_state` `machines.agy`: whether that harness is installed there. **v1:** nobody picks it out. **v2:** yes, `view.start: machines.rows.ready`.
- `get_state` `machines.checklist.id`: a harness on that machine. **v1:** nobody picks it out. **v2:** yes, `view.start: machines.rows.harness`.
- `get_state` `machines.checklist.state`: whether it is there and signed in. **v1:** nobody picks it out. **v2:** yes, `view.start: machines.rows.needs`.
- `get_state` `machines.checklist.version`: its version there. **v1:** nobody picks it out. **v2:** no. **→** not needed: nobody shows it; `view.start` says what is missing.
- `get_state` `usage.key`: v1's number for the account. **v1:** nobody picks it out. **v2:** no. **→** not needed: the harness and the account's name say which it is.
- `get_state` `usage.source`: which harness it is. **v1:** nobody picks it out. **v2:** yes, `view.usage: rows.harness`.
- `get_state` `usage.home`: the account's folder. **v1:** nobody picks it out. **v2:** no. **→** not needed: §3.14, `view.rs:6`: no view has account folders.
- `get_state` `usage.label`: the account's name. **v1:** nobody picks it out. **v2:** yes, `view.usage: rows.account`.
- `get_state` `usage.plan`: its plan. **v1:** nobody picks it out. **v2:** yes, `view.usage: rows.plan`.
- `get_state` `usage.status`: read, signed out, or without limits. **v1:** nobody picks it out. **v2:** yes, `view.usage: rows.problem`.
- `get_state` `usage.limit_hit`: it is at its limit. **v1:** nobody picks it out. **v2:** yes, `view.usage: rows.limits.used.percent`.
- `get_state` `usage.read_at`: when it was read. **v1:** nobody picks it out. **v2:** yes, `view.usage: rows.at`.
- `get_state` `usage.tried_at`: when it was tried last. **v1:** nobody picks it out. **v2:** no. **→** not needed: `rows.at` and `rows.problem` say what the user needs.
- `get_state` `usage.reading`: it is being read. **v1:** nobody picks it out. **v2:** yes, `view.usage: refreshing`.
- `get_state` `usage.stale`: it is too old to trust. **v1:** nobody picks it out. **v2:** yes, `view.usage: rows.at`. **→** The client compares the time.
- `get_state` `usage.error`: why it couldn't be read. **v1:** nobody picks it out. **v2:** yes, `view.usage: rows.problem`.
- `get_state` `usage.via`: by which way it was read. **v1:** nobody picks it out. **v2:** no. **→** not needed: how the core got it; nobody shows it.
- `get_state` `usage.extra_at`: when the extra numbers were read. **v1:** nobody picks it out. **v2:** no. **→** not needed: nobody shows it.
- `get_state` `usage.live_note`: that a running agent reports it. **v1:** nobody picks it out. **v2:** no. **→** not needed: how the core got it; nobody shows it.
- `get_state` `usage.also`: other accounts that are the same one. **v1:** nobody picks it out. **v2:** no. **→** not needed: one row is shown for them, as in v1; nobody names the others.
- `get_state` `usage.windows.name`: the limit's name. **v1:** nobody picks it out. **v2:** yes, `view.usage: rows.limits.name`.
- `get_state` `usage.windows.used_percent`: how much of it is used. **v1:** nobody picks it out. **v2:** yes, `view.usage: rows.limits.used.percent`.
- `get_state` `usage.windows.resets_at`: when it begins anew. **v1:** nobody picks it out. **v2:** yes, `view.usage: rows.limits.used.resets`.
- `get_state` `usage.bars.label`: the same limits, worded for a screen. **v1:** nobody picks it out. **v2:** yes, `view.usage: rows.limits`. **→** A client words them itself.
- `get_state` `usage.bars.percent`: the same limits, worded for a screen. **v1:** nobody picks it out. **v2:** yes, `view.usage: rows.limits`. **→** A client words them itself.
- `get_state` `usage.bars.level`: the same limits, worded for a screen. **v1:** nobody picks it out. **v2:** yes, `view.usage: rows.limits`. **→** A client words them itself.
- `get_state` `usage.bars.passed`: the same limits, worded for a screen. **v1:** nobody picks it out. **v2:** yes, `view.usage: rows.limits`. **→** A client words them itself.
- `get_state` `usage.bars.note`: the same limits, worded for a screen. **v1:** nobody picks it out. **v2:** yes, `view.usage: rows.limits`. **→** A client words them itself.
- `get_state` `usage.note`: the whole row in one line of words. **v1:** nobody picks it out. **v2:** no. **→** not needed: a client words it from the row.
- `get_state` `usage.line`: the whole row in one line of words. **v1:** nobody picks it out. **v2:** no. **→** not needed: a client words it from the row.
- `get_state` `usage.today.turns`: turns in that time. **v1:** nobody picks it out. **v2:** yes, `view.usage: rows.today.turns`.
- `get_state` `usage.today.input`: the same tokens, by kind. **v1:** nobody picks it out. **v2:** no. **→** not needed: no client shows the kinds, only the sum.
- `get_state` `usage.today.output`: the same tokens, by kind. **v1:** nobody picks it out. **v2:** no. **→** not needed: no client shows the kinds, only the sum.
- `get_state` `usage.today.cache_read`: the same tokens, by kind. **v1:** nobody picks it out. **v2:** no. **→** not needed: no client shows the kinds, only the sum.
- `get_state` `usage.today.cache_write`: the same tokens, by kind. **v1:** nobody picks it out. **v2:** no. **→** not needed: no client shows the kinds, only the sum.
- `get_state` `usage.today.total_tokens`: tokens in that time. **v1:** nobody picks it out. **v2:** yes, `view.usage: rows.today.tokens`.
- `get_state` `usage.today.cost`: what they cost. **v1:** nobody picks it out. **v2:** yes, `view.usage: rows.today.usd`.
- `get_state` `usage.week.turns`: turns in that time. **v1:** nobody picks it out. **v2:** yes, `view.usage: rows.week.turns`.
- `get_state` `usage.week.input`: the same tokens, by kind. **v1:** nobody picks it out. **v2:** no. **→** not needed: no client shows the kinds, only the sum.
- `get_state` `usage.week.output`: the same tokens, by kind. **v1:** nobody picks it out. **v2:** no. **→** not needed: no client shows the kinds, only the sum.
- `get_state` `usage.week.cache_read`: the same tokens, by kind. **v1:** nobody picks it out. **v2:** no. **→** not needed: no client shows the kinds, only the sum.
- `get_state` `usage.week.cache_write`: the same tokens, by kind. **v1:** nobody picks it out. **v2:** no. **→** not needed: no client shows the kinds, only the sum.
- `get_state` `usage.week.total_tokens`: tokens in that time. **v1:** nobody picks it out. **v2:** yes, `view.usage: rows.week.tokens`.
- `get_state` `usage.week.cost`: what they cost. **v1:** nobody picks it out. **v2:** yes, `view.usage: rows.week.usd`.
- `get_state` `usage.month.turns`: turns in that time. **v1:** nobody picks it out. **v2:** yes, `view.usage: rows.month.turns`.
- `get_state` `usage.month.input`: the same tokens, by kind. **v1:** nobody picks it out. **v2:** no. **→** not needed: no client shows the kinds, only the sum.
- `get_state` `usage.month.output`: the same tokens, by kind. **v1:** nobody picks it out. **v2:** no. **→** not needed: no client shows the kinds, only the sum.
- `get_state` `usage.month.cache_read`: the same tokens, by kind. **v1:** nobody picks it out. **v2:** no. **→** not needed: no client shows the kinds, only the sum.
- `get_state` `usage.month.cache_write`: the same tokens, by kind. **v1:** nobody picks it out. **v2:** no. **→** not needed: no client shows the kinds, only the sum.
- `get_state` `usage.month.total_tokens`: tokens in that time. **v1:** nobody picks it out. **v2:** yes, `view.usage: rows.month.tokens`.
- `get_state` `usage.month.cost`: what they cost. **v1:** nobody picks it out. **v2:** yes, `view.usage: rows.month.usd`.
- `get_state` `claude_sessions.id`: a past conversation of Claude Code, Codex…. **v1:** `integrations/pi/lib/state.ts:56`. **v2:** yes, `view.history: conversation`.
- `get_state` `claude_sessions.cwd`: its folder. **v1:** nobody picks it out. **v2:** yes, `view.history: folder`.
- `get_state` `claude_sessions.project`: the project it belongs to. **v1:** `integrations/pi/lib/state.ts:56`. **v2:** yes, `view.history: project`.
- `get_state` `claude_sessions.title`: its `title`. **v1:** nobody picks it out. **v2:** yes, `view.history: title`.
- `get_state` `claude_sessions.model`: its `model`. **v1:** nobody picks it out. **v2:** yes, `view.history: model`.
- `get_state` `claude_sessions.used`: when it was used last. **v1:** nobody picks it out. **v2:** yes, `view.history: changed`.
- `get_state` `claude_sessions.open`: it is open now. **v1:** nobody picks it out. **v2:** yes, `sessions.conversation` in `state.get`.
- `get_state` `claude_sessions.harness`: its `harness`. **v1:** nobody picks it out. **v2:** yes, `view.history: harness`.
- `get_state` `claude_sessions.account`: its `account`. **v1:** nobody picks it out. **v2:** yes, `view.history: account`.
- `get_state` `claude_sessions.created`: when it began. **v1:** nobody picks it out. **v2:** yes, `session.info: created`.
- `get_state` `claude_sessions.found`: Deckhand didn't start it, it found it on the disk. **v1:** `integrations/pi/lib/state.ts:149`. **v2:** no. **→** not needed: it can be opened in the same way.
- `get_state` `home.session`: Atlas's session. **v1:** nobody picks it out. **v2:** yes, `view.atlas: session`.
- `get_state` `home.tab_id`: Atlas's tab. **v1:** nobody picks it out. **v2:** yes, `view.atlas: tab`.
- `get_state` `home.open`: Atlas is on the screen. **v1:** nobody picks it out. **v2:** yes, `view.desk: home_open`.
- `get_state` `agent.unread`: Atlas said something the user hasn't seen. **v1:** nobody picks it out. **v2:** yes, `view.atlas: mark`. **→** `unseen`.
- `get_state` `agent.needs_user`: Atlas waits for the user. **v1:** nobody picks it out. **v2:** yes, `view.atlas: mark`. **→** `waiting`.
- `get_state` `agent.model`: Atlas's model. **v1:** nobody picks it out. **v2:** yes, `view.atlas: model`.
- `get_state` `agent.notified`: notifications of the system Atlas sent. **v1:** nobody picks it out. **v2:** no. **→** not needed: a count for v1's own tests; no client reads it.
- `get_state` `notifications.count`: how many there are. **v1:** nobody picks it out. **v2:** yes, `view.notifications: rows`.
- `get_state` `notifications.unread`: how many are unread. **v1:** nobody picks it out. **v2:** yes, `view.notifications: unread`.
- `get_state` `notifications.os_notified`: how many the system showed. **v1:** nobody picks it out. **v2:** no. **→** not needed: a count for v1's own tests; no client reads it.
- `get_state` `update.current`: the version that runs. **v1:** nobody picks it out. **v2:** yes, `view.status: version`.
- `get_state` `update.phase`: how far the update is. **v1:** nobody picks it out. **v2:** yes, `view.status: update.state`.
- `get_state` `update.available`: there is a newer one. **v1:** nobody picks it out. **v2:** yes, `view.status: update.state`.
- `get_state` `update.latest`: which. **v1:** nobody picks it out. **v2:** yes, `view.status: update.version`.
- `get_state` `update.dismissed`: the user said Later. **v1:** nobody picks it out. **v2:** no. **→** not needed: a dismissed update isn't told to that client any more.
- `get_state` `update.last_check`: when it looked last. **v1:** nobody picks it out. **v2:** yes, `view.status: update.checked`.
- `get_state` `update.message`: what went wrong. **v1:** nobody picks it out. **v2:** yes, `view.status: update.problem`.
- `get_state` `jobs.id`: the job. **v1:** `integrations/pi/lib/state.ts:58`. **v2:** yes, `view.jobs: jobs.job`.
- `get_state` `jobs.name`: the job's `name`. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.name`.
- `get_state` `jobs.path`: the job's `path`. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.path`.
- `get_state` `jobs.project`: the job's `project`. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.project`.
- `get_state` `jobs.folder`: the job's `folder`. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.folder`.
- `get_state` `jobs.owner`: the job's `owner`. **v1:** `integrations/pi/lib/state.ts:42`. **v2:** yes, `view.jobs: jobs.owner`.
- `get_state` `jobs.owner_name`: the job's `owner_name`. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.owner_name`.
- `get_state` `jobs.owner_path`: its owner's folder. **v1:** `integrations/pi/lib/state.ts:42`. **v2:** yes, `view.jobs: jobs.owner_folder`.
- `get_state` `jobs.owner_unmatched`: its note names a project that isn't listed. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.owner_unknown`.
- `get_state` `jobs.schedule`: the job's `schedule`. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.schedule`.
- `get_state` `jobs.enabled`: the job's `enabled`. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.enabled`.
- `get_state` `jobs.paused`: the job's `paused`. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.paused`.
- `get_state` `jobs.running`: the job's `running`. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.running`.
- `get_state` `jobs.queued`: the job's `queued`. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.queued`.
- `get_state` `jobs.next_due`: when it runs next. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.next`.
- `get_state` `jobs.last_at`: when it ran last. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.last.started`.
- `get_state` `jobs.unread`: the job's `unread`. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.unread`.
- `get_state` `jobs.paused_why`: the job's `paused_why`. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.paused_why`.
- `get_state` `jobs.error`: why its note can't be used. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.broken`.
- `get_state` `jobs.last_status`: how the last run ended. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.last.status`.
- `get_state` `jobs.last_headline`: what it said. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.last.headline`.
- `get_state` `jobs.last_run`: which run that was. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.last.run`.
- `get_state` `jobs.progress`: the job's `progress`. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.progress`.
- `get_state` `jobs.warnings`: the job's `warnings`. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.warnings`.
- `get_state` `jobs.recent`: the job's `recent`. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.recent`.
- `get_state` `jobs.needs_you`: what the user has to do. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.last.needs_you`.
- `get_state` `jobs.needs_you_handled`: the user did it. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.last.handled`.
- `get_state` `jobs_unread`: runs the user hasn't read. **v1:** nobody picks it out. **v2:** yes, `view.jobs: unread`.
- `get_state` `jobs_notified`: notifications of the system for jobs. **v1:** nobody picks it out. **v2:** no. **→** not needed: a count for v1's own tests; no client reads it.
- `get_state` `machine_jobs.id`: a job on another machine. **v1:** `integrations/pi/lib/state.ts:224`. **v2:** yes, `view.jobs: jobs.job`.
- `get_state` `machine_jobs.machine`: which machine. **v1:** `integrations/pi/lib/state.ts:43`. **v2:** yes, `view.jobs: jobs.placement`. **→** The machine is in the id, its name in view.workspaces: machines.name.
- `get_state` `machine_jobs.name`: that job's `name`. **v1:** `integrations/pi/lib/state.ts:224`. **v2:** yes, `view.jobs: jobs.name`.
- `get_state` `machine_jobs.owner`: that job's `owner`. **v1:** `integrations/pi/lib/state.ts:43`. **v2:** yes, `view.jobs: jobs.owner`.
- `get_state` `machine_jobs.owner_name`: that job's `owner_name`. **v1:** `integrations/pi/lib/state.ts:43`. **v2:** yes, `view.jobs: jobs.owner_name`.
- `get_state` `machine_jobs.schedule`: that job's `schedule`. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.schedule`.
- `get_state` `machine_jobs.enabled`: that job's `enabled`. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.enabled`.
- `get_state` `machine_jobs.paused`: that job's `paused`. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.paused`.
- `get_state` `machine_jobs.running`: that job's `running`. **v1:** `integrations/pi/lib/state.ts:224`. **v2:** yes, `view.jobs: jobs.running`.
- `get_state` `machine_jobs.next_due`: when it runs next. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.next`.
- `get_state` `machine_jobs.last_at`: when it ran last. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.last.started`.
- `get_state` `machine_jobs.last_status`: how the last run ended. **v1:** `integrations/pi/lib/state.ts:224`. **v2:** yes, `view.jobs: jobs.last.status`.
- `get_state` `machine_jobs.last_headline`: what it said. **v1:** `integrations/pi/lib/state.ts:224`. **v2:** yes, `view.jobs: jobs.last.headline`.
- `get_state` `machine_jobs.unread`: that job's `unread`. **v1:** nobody picks it out. **v2:** yes, `view.jobs: jobs.unread`.
- `get_state` `machine_jobs.needs_you`: what the user has to do. **v1:** `integrations/pi/lib/state.ts:223`. **v2:** yes, `view.jobs: jobs.last.needs_you`.
- `get_state` `reload.gen`: v1's count of changes. **v1:** nobody picks it out. **v2:** no. **→** not needed: a view's own revision says that something changed.
- `get_state` `reload.from_save`: the user saved one of them here. **v1:** nobody picks it out. **v2:** no. **→** not needed: it only decided when the bar came.
- `get_state` `reload.dismissed`: the user closed the bar. **v1:** nobody picks it out. **v2:** no. **→** not needed: a closed bar isn't in the view.
- `get_state` `reload.pi_version`: pi's version on the disk. **v1:** nobody picks it out. **v2:** yes, `view.tools: harnesses.version`.
- `get_state` `reload.restart_dismissed`: the user closed the bar. **v1:** nobody picks it out. **v2:** no. **→** not needed: a closed bar isn't in the view.
- `get_state` `reload.claude.gen`: v1's count of changes. **v1:** nobody picks it out. **v2:** no. **→** not needed: a view's own revision says that something changed.
- `get_state` `reload.claude.from_save`: the user saved one of them here. **v1:** nobody picks it out. **v2:** no. **→** not needed: it only decided when the bar came.
- `get_state` `reload.claude.dismissed`: the user closed the bar. **v1:** nobody picks it out. **v2:** no. **→** not needed: a closed bar isn't in the view.
- `get_state` `reload.claude.version`: its version on the disk. **v1:** nobody picks it out. **v2:** yes, `view.tools: harnesses.version`.
- `get_state` `reload.claude.update_dismissed`: the user closed the bar. **v1:** nobody picks it out. **v2:** no. **→** not needed: a closed bar isn't in the view.
- `get_state` `reload.codex.gen`: v1's count of changes. **v1:** nobody picks it out. **v2:** no. **→** not needed: a view's own revision says that something changed.
- `get_state` `reload.codex.from_save`: the user saved one of them here. **v1:** nobody picks it out. **v2:** no. **→** not needed: it only decided when the bar came.
- `get_state` `reload.codex.dismissed`: the user closed the bar. **v1:** nobody picks it out. **v2:** no. **→** not needed: a closed bar isn't in the view.
- `get_state` `reload.codex.version`: its version on the disk. **v1:** nobody picks it out. **v2:** yes, `view.tools: harnesses.version`.
- `get_state` `reload.codex.update_dismissed`: the user closed the bar. **v1:** nobody picks it out. **v2:** no. **→** not needed: a closed bar isn't in the view.
- `get_state` `reload.agy.gen`: v1's count of changes. **v1:** nobody picks it out. **v2:** no. **→** not needed: a view's own revision says that something changed.
- `get_state` `reload.agy.from_save`: the user saved one of them here. **v1:** nobody picks it out. **v2:** no. **→** not needed: it only decided when the bar came.
- `get_state` `reload.agy.dismissed`: the user closed the bar. **v1:** nobody picks it out. **v2:** no. **→** not needed: a closed bar isn't in the view.
- `get_state` `reload.agy.version`: its version on the disk. **v1:** nobody picks it out. **v2:** yes, `view.tools: harnesses.version`.
- `get_state` `reload.agy.update_dismissed`: the user closed the bar. **v1:** nobody picks it out. **v2:** no. **→** not needed: a closed bar isn't in the view.
- `get_state` `reload.copilot.gen`: v1's count of changes. **v1:** nobody picks it out. **v2:** no. **→** not needed: a view's own revision says that something changed.
- `get_state` `reload.copilot.from_save`: the user saved one of them here. **v1:** nobody picks it out. **v2:** no. **→** not needed: it only decided when the bar came.
- `get_state` `reload.copilot.dismissed`: the user closed the bar. **v1:** nobody picks it out. **v2:** no. **→** not needed: a closed bar isn't in the view.
- `get_state` `reload.copilot.version`: its version on the disk. **v1:** nobody picks it out. **v2:** yes, `view.tools: harnesses.version`.
- `get_state` `reload.copilot.update_dismissed`: the user closed the bar. **v1:** nobody picks it out. **v2:** no. **→** not needed: a closed bar isn't in the view.
- `get_state` `focus.kind`: whether a terminal or a part of the window has the keyboard. **v1:** nobody picks it out. **v2:** yes, `view.navigation: focus`.
- `get_state` `focus.id`: which part of the window. **v1:** nobody picks it out. **v2:** yes, `view.navigation: focus`.
- `get_state` `focus.step`: at which page of Setup the user is. **v1:** nobody picks it out. **v2:** no. **→** not needed: Setup is the window's own (`setup.open` only opens it).
- `get_state` `focus.steps`: how many pages it has. **v1:** nobody picks it out. **v2:** no. **→** not needed: Setup is the window's own (`setup.open` only opens it).
- `get_state` `focus.error`: what is wrong on that page. **v1:** nobody picks it out. **v2:** no. **→** not needed: Setup is the window's own (`setup.open` only opens it).
- `get_state` `focus.agents.id`: a harness. **v1:** `window/defaults/panels/overlays/setup.js:37`. **v2:** yes, `view.tools: harnesses.harness`.
- `get_state` `focus.agents.harness`: which harness it is. **v1:** nobody picks it out. **v2:** yes, `view.tools: harnesses.harness`.
- `get_state` `focus.agents.kind`: whether it is a harness or a tool it needs. **v1:** nobody picks it out. **v2:** yes, `view.start: everywhere.needs`.
- `get_state` `focus.agents.need`: what is missing. **v1:** nobody picks it out. **v2:** yes, `view.start: everywhere.needs`.
- `get_state` `focus.agents.version`: its version. **v1:** nobody picks it out. **v2:** yes, `view.tools: harnesses.version`.
- `get_state` `focus.agents.layout`: how it was installed: npm, Homebrew, its own installer. **v1:** nobody picks it out. **v2:** no. **→** not needed: it only decides which command is right, and the core does that.
- `get_state` `focus.accounts.label`: an account Setup found. **v1:** nobody picks it out. **v2:** yes, `view.settings: accounts.account`.
- `get_state` `focus.accounts.dir`: its folder. **v1:** nobody picks it out. **v2:** no. **→** not needed: Setup is the window's own (`setup.open` only opens it).
- `get_state` `focus.accounts.name`: an account Setup found. **v1:** nobody picks it out. **v2:** yes, `view.settings: accounts.account`.
- `get_state` `focus.accounts.keep`: what the user ticked in Setup, before anything is saved. **v1:** nobody picks it out. **v2:** no. **→** not needed: Setup is the window's own (`setup.open` only opens it).
- `get_state` `focus.accounts.marked`: what the user ticked in Setup, before anything is saved. **v1:** nobody picks it out. **v2:** no. **→** not needed: Setup is the window's own (`setup.open` only opens it).
- `get_state` `focus.accounts.default`: the account new agents get. **v1:** nobody picks it out. **v2:** yes, `view.settings: accounts.is_default`.
- `get_state` `focus.accounts.added`: what the user ticked in Setup, before anything is saved. **v1:** nobody picks it out. **v2:** no. **→** not needed: Setup is the window's own (`setup.open` only opens it).
- `get_state` `focus.agy_accounts.label`: an Antigravity account Setup found. **v1:** nobody picks it out. **v2:** yes, `view.settings: accounts.account`.
- `get_state` `focus.agy_accounts.dir`: its folder. **v1:** nobody picks it out. **v2:** no. **→** not needed: Setup is the window's own (`setup.open` only opens it).
- `get_state` `focus.agy_accounts.name`: an Antigravity account Setup found. **v1:** nobody picks it out. **v2:** yes, `view.settings: accounts.account`.
- `get_state` `focus.agy_accounts.keep`: what the user ticked in Setup, before anything is saved. **v1:** nobody picks it out. **v2:** no. **→** not needed: Setup is the window's own (`setup.open` only opens it).
- `get_state` `focus.agy_accounts.marked`: what the user ticked in Setup, before anything is saved. **v1:** nobody picks it out. **v2:** no. **→** not needed: Setup is the window's own (`setup.open` only opens it).
- `get_state` `focus.agy_accounts.default`: the account new agents get. **v1:** nobody picks it out. **v2:** yes, `view.settings: accounts.is_default`.
- `get_state` `focus.agy_accounts.added`: what the user ticked in Setup, before anything is saved. **v1:** nobody picks it out. **v2:** no. **→** not needed: Setup is the window's own (`setup.open` only opens it).
- `get_state` `focus.message`: what the last account that was added said. **v1:** nobody picks it out. **v2:** yes, `agent.account.add: account`. **→** A refusal or `AccountRow.problem` says what is wrong.
- `get_state` `focus.tab_id`: which tab. **v1:** nobody picks it out. **v2:** yes, `view.desk: tab`.
- `get_state` `layout.left_width`: the window's `left_width`. **v1:** nobody picks it out. **v2:** yes, `view.navigation: left_width`.
- `get_state` `layout.right_width`: the window's `right_width`. **v1:** nobody picks it out. **v2:** yes, `view.navigation: right_width`.
- `get_state` `layout.left_open`: the window's `left_open`. **v1:** `window/src/app.rs:181`. **v2:** yes, `view.navigation: left_open`.
- `get_state` `layout.right_open`: the window's `right_open`. **v1:** nobody picks it out. **v2:** yes, `view.navigation: right_open`.
- `get_state` `layout.panels`: the panels that are on, in order. **v1:** nobody picks it out. **v2:** yes, `view.navigation: panels`.
- `get_state` `layout.collapsed`: the panels that are folded. **v1:** nobody picks it out. **v2:** yes, `view.navigation: collapsed_panels`.
- `get_state` `layout.left_tab`: what the left side shows. **v1:** nobody picks it out. **v2:** yes, `view.desk: left_tab`.
- `get_state` `page_detail.page`: the page whose details are open. **v1:** nobody picks it out. **v2:** yes, `view.navigation: page`.
- `get_state` `page_detail.id`: the plugin or service it shows. **v1:** nobody picks it out. **v2:** yes, `view.navigation: plugin`. **→** Or `service`.
- `get_state` `files.filter`: the Files filter. **v1:** nobody picks it out. **v2:** yes, `view.files: filter`.
- `get_state` `files.hide_ignored`: whether ignored files are left out. **v1:** nobody picks it out. **v2:** yes, `view.files: hide_ignored`.
- `get_state` `files.expanded.root`: the folders that are open in Files. **v1:** nobody picks it out. **v2:** yes, `view.files: expanded`.
- `get_state` `files.expanded.dirs`: the folders that are open in Files. **v1:** nobody picks it out. **v2:** yes, `view.files: expanded`.
- `get_state` `files.checkouts.base`: a project. **v1:** nobody picks it out. **v2:** yes, `view.files: root`.
- `get_state` `files.checkouts.path`: the checkout of it that Files shows. **v1:** nobody picks it out. **v2:** yes, `view.files: root`.
- `get_state` `pending_confirmations.id`: the question. **v1:** the window, from its own view of the same state: `window/src/protected.rs:150`. **v2:** yes, `view.confirmations: ask`.
- `get_state` `pending_confirmations.command`: the whole command, without secrets. **v1:** nobody picks it out. **v2:** yes, `view.confirmations: asked.command`. **→** With `asked.detail`.
- `get_state` `comments_ask.session`: a session was closed with comments that weren't sent. **v1:** nobody picks it out. **v2:** no. **→** not needed: `session.close` and `tab.close` are refused then, and are sent again with `comments`.
- `get_state` `comments_ask.tab_id`: the same for a tab. **v1:** nobody picks it out. **v2:** no. **→** not needed: `session.close` and `tab.close` are refused then, and are sent again with `comments`.
- `get_state` `settings.confirm.tab_close`: whether a script or an agent has to ask before it does this. **v1:** nobody picks it out. **v2:** yes, `view.settings: policy.set.everywhere.roles.acts`.
- `get_state` `settings.confirm.session_restart`: whether a script or an agent has to ask before it does this. **v1:** nobody picks it out. **v2:** yes, `view.settings: policy.set.everywhere.roles.acts`.
- `get_state` `settings.confirm.settings_write`: whether a script or an agent has to ask before it does this. **v1:** nobody picks it out. **v2:** yes, `view.settings: policy.set.everywhere.roles.acts`.
- `get_state` `settings.confirm.app_quit`: whether a script or an agent has to ask before it does this. **v1:** nobody picks it out. **v2:** yes, `view.settings: policy.set.everywhere.roles.acts`.
- `get_state` `settings.confirm.delete`: whether a script or an agent has to ask before it does this. **v1:** nobody picks it out. **v2:** yes, `view.settings: policy.set.everywhere.roles.acts`.
- `get_state` `settings.confirm.fs_write`: whether a script or an agent has to ask before it does this. **v1:** nobody picks it out. **v2:** yes, `view.settings: policy.set.everywhere.roles.acts`.
- `get_state` `settings.confirm.open_link`: whether a script or an agent has to ask before it does this. **v1:** nobody picks it out. **v2:** yes, `view.settings: policy.set.everywhere.roles.acts`.
- `get_state` `settings.confirm.panel_action`: whether a script or an agent has to ask before it does this. **v1:** nobody picks it out. **v2:** yes, `view.settings: policy.set.everywhere.roles.acts`.
- `get_state` `settings.confirm.library_write`: whether a script or an agent has to ask before it does this. **v1:** nobody picks it out. **v2:** yes, `view.settings: policy.set.everywhere.roles.acts`.
- `get_state` `settings.confirm_close.pi`: when closing such a tab asks. **v1:** nobody picks it out. **v2:** yes, `view.settings: settings.value.rule`.
- `get_state` `settings.confirm_close.shell`: when closing such a tab asks. **v1:** nobody picks it out. **v2:** yes, `view.settings: settings.value.rule`.
- `get_state` `settings.confirm_close.editor`: when closing such a tab asks. **v1:** nobody picks it out. **v2:** yes, `view.settings: settings.value.rule`.
- `get_state` `settings.confirm_close.changes`: when closing such a tab asks. **v1:** nobody picks it out. **v2:** yes, `view.settings: settings.value.rule`.
- `get_state` `settings.confirm_close.markdown`: when closing such a tab asks. **v1:** nobody picks it out. **v2:** yes, `view.settings: settings.value.rule`.
- `get_state` `settings.confirm_close.browser`: when closing such a tab asks. **v1:** nobody picks it out. **v2:** yes, `view.settings: settings.value.rule`.
- `get_state` `settings.confirm_close.app`: when closing such a tab asks. **v1:** nobody picks it out. **v2:** yes, `view.settings: settings.value.rule`.
- `get_state` `settings.confirm_close.claude`: when closing such a tab asks. **v1:** nobody picks it out. **v2:** yes, `view.settings: settings.value.rule`.
- `get_state` `settings.confirm_close.atlas_view`: when closing such a tab asks. **v1:** nobody picks it out. **v2:** yes, `view.settings: settings.value.rule`.
- `get_state` `settings.theme`: the setting `theme`. **v1:** `window/src/app.rs:182`. **v2:** yes, `view.settings: settings.value`.
- `get_state` `settings.reduce_motion`: the setting `reduce_motion`. **v1:** nobody picks it out. **v2:** yes, `view.settings: settings.value`.
- `get_state` `settings.dim_panes`: the setting `dim_panes`. **v1:** nobody picks it out. **v2:** yes, `view.settings: settings.value`.
- `get_state` `settings.terminal_text_size`: the setting `terminal_text_size`. **v1:** nobody picks it out. **v2:** yes, `view.settings: settings.value`.
- `get_state` `settings.appearance`: the setting `appearance`. **v1:** nobody picks it out. **v2:** yes, `view.settings: settings.value`.
- `get_state` `settings.light`: whether it is light now, when the system decides. **v1:** nobody picks it out. **v2:** no. **→** not needed: the window and the browser ask their own system.
- `get_state` `settings.text_size`: the setting `text_size`. **v1:** nobody picks it out. **v2:** yes, `view.settings: settings.value`.
- `get_state` `settings.claude_skip_permissions`: Claude Code starts without its own questions. **v1:** nobody picks it out. **v2:** yes, `view.start: everywhere.skips_permissions`.
- `get_state` `settings.codex_full_access`: the same for Codex. **v1:** nobody picks it out. **v2:** yes, `view.start: everywhere.skips_permissions`.
- `get_state` `settings.agent_model`: Atlas's model. **v1:** nobody picks it out. **v2:** yes, `view.atlas: model`.
- `get_state` `settings.agent_name`: Atlas's name. **v1:** nobody picks it out. **v2:** yes, `view.atlas: name`.
- `get_state` `settings.notify`: Atlas may send notifications. **v1:** nobody picks it out. **v2:** yes, `view.settings: settings.value`.
- `get_state` `settings.tidy_projects`: the setting `tidy_projects`. **v1:** nobody picks it out. **v2:** yes, `view.settings: settings.value`.
- `get_state` `settings.keep_sessions`: the setting `keep_sessions`. **v1:** nobody picks it out. **v2:** yes, `view.settings: settings.value`.
- `get_state` `settings.remote_machines`: whether other machines are used at all. **v1:** nobody picks it out. **v2:** yes, `view.settings: machines_on`.
- `get_state` `settings.machines_reachable`: whether this one can be reached. **v1:** nobody picks it out. **v2:** yes, `view.settings: reachable`.
- `get_state` `settings.web_access`: whether browsers can connect. **v1:** nobody picks it out. **v2:** yes, `view.settings: web.on`.
- `get_state` `settings.web_listen`: the address they use. **v1:** nobody picks it out. **v2:** yes, `view.settings: web.address`.
- `get_state` `settings.bell.finished`: whether the bell collects these. **v1:** nobody picks it out. **v2:** yes, `view.settings: settings.value.finished.bell`.
- `get_state` `settings.bell.waiting`: whether the bell collects these. **v1:** nobody picks it out. **v2:** yes, `view.settings: settings.value.waiting.bell`.
- `get_state` `settings.bell.errors`: whether the bell collects these. **v1:** nobody picks it out. **v2:** yes, `view.settings: settings.value.errors.bell`.
- `get_state` `settings.bell.jobs`: whether the bell collects these. **v1:** nobody picks it out. **v2:** yes, `view.settings: settings.value.jobs.bell`.
- `get_state` `settings.bell.os`: whether any of them reaches the system. **v1:** nobody picks it out. **v2:** yes, `view.settings: settings.value.finished.system`. **→** From the four groups.
- `get_state` `settings.bell.dock`: the number on the Dock icon. **v1:** nobody picks it out. **v2:** yes, `view.settings: settings.value.dock_badge`.
- `get_state` `settings.home_dir`: the main folder. **v1:** nobody picks it out. **v2:** yes, `home.overview: main_folder`.
- `get_state` `settings.notes_env.value`: what agents get as the notes folder. **v1:** nobody picks it out. **v2:** yes, `home.overview: main_folder`.
- `get_state` `settings.pi_path`: the pi that jobs run. **v1:** nobody picks it out. **v2:** yes, `view.settings: job_pi`.
- `get_state` `settings.jobs_paused`: all jobs are paused. **v1:** nobody picks it out. **v2:** yes, `view.jobs: paused`.
- `get_state` `settings.job_limits.max_cost`: what one run may cost. **v1:** nobody picks it out. **v2:** yes, `view.jobs: limits.run_usd`.
- `get_state` `settings.job_limits.timeout`: how long one run may take. **v1:** nobody picks it out. **v2:** yes, `view.jobs: limits.run_seconds`.
- `get_state` `settings.job_limits.max_turns`: how many turns one run may take. **v1:** nobody picks it out. **v2:** yes, `view.jobs: limits.run_turns`.
- `get_state` `settings.job_limits.day`: what all jobs may cost in that time. **v1:** nobody picks it out. **v2:** yes, `view.jobs: limits.day_usd`.
- `get_state` `settings.job_limits.week`: what all jobs may cost in that time. **v1:** nobody picks it out. **v2:** yes, `view.jobs: limits.week_usd`.
- `get_state` `settings.job_limits.month`: what all jobs may cost in that time. **v1:** nobody picks it out. **v2:** yes, `view.jobs: limits.month_usd`.
- `get_state` `settings.job_limits.concurrency`: how many run at once. **v1:** nobody picks it out. **v2:** yes, `view.jobs: limits.at_once`.
- `get_state` `settings.job_limits.loop_calls`: how often a run may repeat one call. **v1:** nobody picks it out. **v2:** yes, `view.jobs: limits.same_call`.
- `get_state` `settings.job_limits.stall`: how long a run may be silent. **v1:** nobody picks it out. **v2:** yes, `view.jobs: limits.silent_seconds`.
- `get_state` `settings.job_limits.fail_pause`: after how many failures a job pauses. **v1:** nobody picks it out. **v2:** yes, `view.jobs: limits.failures`.
- `get_state` `settings.permission_level`: the permission level. **v1:** nobody picks it out. **v2:** yes, `view.settings: policy.name`.
- `get_state` `settings.dial_mods`: whether agents change these by themselves. **v1:** nobody picks it out. **v2:** yes, `view.settings: policy.set.everywhere.roles.acts`.
- `get_state` `settings.dial_atlas_memory`: whether agents change these by themselves. **v1:** nobody picks it out. **v2:** yes, `view.settings: policy.set.everywhere.roles.acts`.
- `get_state` `settings.dial_atlas_skills`: whether agents change these by themselves. **v1:** nobody picks it out. **v2:** yes, `view.settings: policy.set.everywhere.roles.acts`.
- `get_state` `settings.atlas_learns`: whether memory is on. **v1:** nobody picks it out. **v2:** yes, `view.settings: memory_on`.
- `get_state` `settings.mods_enabled`: whether plugins run at all. **v1:** nobody picks it out. **v2:** yes, `view.settings: plugins_on`.
- `get_state` `settings.mods_paused`: plugins are paused until the next start. **v1:** nobody picks it out. **v2:** yes, `plugin.list: paused`.
- `get_state` `settings.memory_project_links.a`: two projects that read each other's notes. **v1:** nobody picks it out. **v2:** yes, `projects.linked` in `state.get`.
- `get_state` `settings.memory_project_links.b`: two projects that read each other's notes. **v1:** nobody picks it out. **v2:** yes, `projects.linked` in `state.get`.
- `get_state` `settings.memory_fts_retention_days`: how long chats stay in the search. **v1:** nobody picks it out. **v2:** yes, `view.settings: memory_days`.
- `get_state` `services.id`: a service. **v1:** nobody picks it out. **v2:** yes, `view.services: service`.
- `get_state` `services.owner`: the plugin or person it belongs to. **v1:** nobody picks it out. **v2:** yes, `view.services: plugin`.
- `get_state` `services.name`: its `name`. **v1:** nobody picks it out. **v2:** yes, `view.services: name`.
- `get_state` `services.name_is_data`: its name is somebody's text, not an instruction. **v1:** nobody picks it out. **v2:** no. **→** not needed: whatever comes from others is marked as data by the surface that shows it, always.
- `get_state` `services.status`: its `status`. **v1:** nobody picks it out. **v2:** yes, `view.services: status`.
- `get_state` `services.health`: its `health`. **v1:** nobody picks it out. **v2:** yes, `view.services: health`.
- `get_state` `services.ports`: its ports. **v1:** nobody picks it out. **v2:** yes, `view.services: spec.ports`.
- `get_state` `services.open`: its `open`. **v1:** nobody picks it out. **v2:** yes, `view.services: open`.
- `get_state` `services.restarts`: its `restarts`. **v1:** nobody picks it out. **v2:** yes, `view.services: restarts`.
- `get_state` `services.last_exit.code`: the code it ended with. **v1:** nobody picks it out. **v2:** yes, `view.services: exit_code`.
- `get_state` `services.last_exit.signal`: the signal that ended it. **v1:** nobody picks it out. **v2:** yes, `view.services: signal`.

### `new_chat` (2)

- `new_chat` `project_id`: the project whose agent is no longer there. **v1:** ≈ `window/defaults/panels/sidebar/menus.js:152`, `window/defaults/panels/sidebar/menus.js:186` …. **v2:** no. **→** not needed: the client has its own command still, and sends it again with `use_default_for_now` (`agent.start`, `worktree.session`).
- `new_chat` `harness`: the agent that isn't there. **v1:** ≈ `window/defaults/panels/sidebar/menus.js:8`, `window/defaults/panels/sidebar/menus.js:60` …. **v2:** no. **→** not needed: the client has its own command still, and sends it again with `use_default_for_now` (`agent.start`, `worktree.session`).

### `set_home` (1)

- `set_home` `created_id`: Atlas's session. **v1:** ≈ `window/src/app.rs:2491`, `window/src/app.rs:2492` …. **v2:** yes, `view.atlas: session`.

### `agent_model_picker` (1)

- `agent_model_picker` `created_id`: Atlas's tab. **v1:** nobody (looked in `window/src/host.rs`). **v2:** yes, `view.atlas: tab`.

### `session_info` (1)

- `session_info` `used`: when it was used last. **v1:** `window/defaults/panels/sidebar/dialogs.js:125`. **v2:** yes, `changed` in `session.info`.

### `pi_restart` (1)

- `pi_restart` `created_id`: the tab the new pi is in. **v1:** nobody (looked in `window/defaults/panels/work/model.js`, `window/defaults/panels/work/notices.js`). **v2:** yes, `now` in `agent.restart`. **→** An agent keeps its tab and its id.

### `pi_reload_all` (1)

- `pi_reload_all` `restarting`: how many are restarted instead, since pi itself is newer. **v1:** nobody (looked in `window/defaults/panels/settings/sessions.js`, `window/defaults/panels/work/notices.js`, `window/src/host.rs`). **v2:** yes, `agent.restart: now`.

### `pi_restart_updated` (1)

- `pi_restart_updated` `reloading`: how many are only reloaded. **v1:** nobody (looked in `window/defaults/panels/settings/harnesses.js`, `window/defaults/panels/work/notices.js`, `window/src/host.rs`). **v2:** yes, `agent.reload: now`.

### `panel.action` (4)

- `panel.action` `kind`: the file it opened: its `kind`. **v1:** ≈ `window/defaults/panels/inspector/session.js:28`, `window/defaults/panels/inspector/session.js:33` …. **v2:** yes, `view.tabs: shows.kind`.
- `panel.action` `path`: the file it opened: its `path`. **v1:** nobody (looked in `window/defaults/panels/inspector/session.js`, `window/defaults/panels/inspector/main.js`, `window/defaults/panels/inspector/detail.js` and 2 more). **v2:** yes, `view.tabs: shows.path`.
- `panel.action` `session`: the session it is in. **v1:** ≈ `window/defaults/panels/inspector/session.js:21`, `window/defaults/panels/inspector/main.js:17` …. **v2:** yes, `view.tabs: session`.
- `panel.action` `already_open`: the file was open. **v1:** nobody (looked in `window/defaults/panels/inspector/session.js`, `window/defaults/panels/inspector/main.js`, `window/defaults/panels/inspector/detail.js` and 2 more). **v2:** no. **→** not needed: the client shows `tab` either way.

### `editor_state` (2)

- `editor_state` `selection.from.col`: where the selection begins. **v1:** nobody (looked in `window/defaults/panels/ide/explorer.js`, `window/src/surfaces.rs`). **v2:** yes, `selection.from.column` in `doc.state`.
- `editor_state` `selection.to.col`: where it ends. **v1:** nobody (looked in `window/defaults/panels/ide/explorer.js`, `window/src/surfaces.rs`). **v2:** yes, `selection.to.column` in `doc.state`.

### `doc_recover` (3)

- `doc_recover` `doc_id`: the document. **v1:** ≈ `window/src/surfaces.rs:120`, `window/src/surfaces.rs:121` …. **v2:** yes, `doc` in `doc.recover`.
- `doc_recover` `rev`: its revision. **v1:** ≈ `window/src/surfaces.rs:1706`, `window/src/surfaces.rs:3757` …. **v2:** yes, `view.docs: rev`.
- `doc_recover` `mod_override`: it is a file of the window's own look, whose edits show only when it is saved. **v1:** nobody (looked in `window/src/surfaces.rs`). **v2:** no. **→** not needed: a remark for v1's window; `ui/` is used in place and its errors are said by the window.

### `worktree_session` (2)

- `worktree_session` `project_id`: the project whose agent is no longer there. **v1:** ≈ `window/defaults/panels/ide/checkouts.js:130`, `window/defaults/panels/sidebar/main.js:294` …. **v2:** no. **→** not needed: the client has its own command still, and sends it again with `use_default_for_now` (`agent.start`, `worktree.session`).
- `worktree_session` `harness`: the agent that isn't there. **v1:** ≈ `window/defaults/panels/ide/checkouts.js:130`, `window/defaults/panels/sidebar/main.js:14` …. **v2:** no. **→** not needed: the client has its own command still, and sends it again with `use_default_for_now` (`agent.start`, `worktree.session`).

### `job_list` (1)

- `job_list` `jobs.needs_you_handled`: the user did what the last run asked for. **v1:** nobody (looked in `window/defaults/panels/jobs/main.js`, `window/defaults/panels/jobs/form.js`, `integrations/pi/lib/state.ts`). **v2:** yes, `jobs.last.handled` in `job.list`.

### `job_runs` (35)

- `job_runs` `job`: the job. **v1:** ≈ `window/defaults/panels/jobs/main.js:206`, `window/defaults/panels/jobs/main.js:228` …. **v2:** no. **→** not needed: only repeats what the caller sent.
- `job_runs` `runs.summary_path`: the file with the run's report. **v1:** nobody (looked in `window/defaults/panels/jobs/main.js`). **v2:** yes, `job.report: text`. **→** `job.open` with `report` opens it.
- `job_runs` `runs.meta.v`: the version of v1's file. **v1:** nobody (looked in `window/defaults/panels/jobs/main.js`). **v2:** no. **→** not needed: v1's own file; the reply is typed.
- `job_runs` `runs.meta.job`: the job. **v1:** ≈ `window/defaults/panels/jobs/main.js:206`, `window/defaults/panels/jobs/main.js:228` …. **v2:** no. **→** not needed: only repeats what the caller sent.
- `job_runs` `runs.meta.status`: the run's `status`. **v1:** ≈ `window/defaults/panels/jobs/main.js:16`, `window/defaults/panels/jobs/main.js:127` …. **v2:** yes, `runs.status` in `job.runs`.
- `job_runs` `runs.meta.scheduled_at`: when it was due. **v1:** ≈ `window/defaults/panels/jobs/main.js:269`. **v2:** yes, `runs.scheduled` in `job.runs`.
- `job_runs` `runs.meta.started`: the run's `started`. **v1:** ≈ `window/defaults/panels/jobs/main.js:268`, `window/defaults/panels/jobs/main.js:269`. **v2:** yes, `runs.started` in `job.runs`.
- `job_runs` `runs.meta.ended`: the run's `ended`. **v1:** ≈ `window/defaults/panels/jobs/main.js:268`. **v2:** yes, `runs.ended` in `job.runs`.
- `job_runs` `runs.meta.exit`: the code pi ended with. **v1:** ≈ `window/defaults/panels/jobs/main.js:280`. **v2:** yes, `runs.exit_code` in `job.runs`.
- `job_runs` `runs.meta.cost`: what it cost. **v1:** ≈ `window/defaults/panels/jobs/main.js:279`, `window/defaults/panels/jobs/main.js:793`. **v2:** yes, `runs.cost_usd` in `job.runs`.
- `job_runs` `runs.meta.turns`: the run's `turns`. **v1:** ≈ `window/defaults/panels/jobs/main.js:277`, `window/defaults/panels/jobs/main.js:762` …. **v2:** yes, `runs.turns` in `job.runs`.
- `job_runs` `runs.meta.tokens`: the run's `tokens`. **v1:** ≈ `window/defaults/panels/jobs/main.js:278`. **v2:** yes, `runs.tokens` in `job.runs`.
- `job_runs` `runs.meta.delivered`: whether its notification went out. **v1:** nobody (looked in `window/defaults/panels/jobs/main.js`). **v2:** no. **→** not needed: v1's own note to itself; no client reads it.
- `job_runs` `runs.meta.read`: the run's `read`. **v1:** ≈ `window/defaults/panels/jobs/main.js:686`. **v2:** yes, `runs.read` in `job.runs`.
- `job_runs` `runs.meta.headline`: the run's `headline`. **v1:** ≈ `window/defaults/panels/jobs/main.js:275`, `window/defaults/panels/jobs/main.js:281` …. **v2:** yes, `runs.headline` in `job.runs`.
- `job_runs` `runs.meta.needs_you`: the run's `needs_you`. **v1:** ≈ `window/defaults/panels/jobs/main.js:576`. **v2:** yes, `runs.needs_you` in `job.runs`.
- `job_runs` `runs.meta.blocked.tool`: what it wasn't allowed to do: its `tool`. **v1:** nobody (looked in `window/defaults/panels/jobs/main.js`). **v2:** yes, `runs.blocked.tool` in `job.runs`.
- `job_runs` `runs.meta.blocked.command`: what it wasn't allowed to do: its `command`. **v1:** nobody (looked in `window/defaults/panels/jobs/main.js`). **v2:** yes, `runs.blocked.command` in `job.runs`.
- `job_runs` `runs.meta.blocked.cwd`: in which folder. **v1:** ≈ `window/defaults/panels/jobs/main.js:38`, `window/defaults/panels/jobs/main.js:142` …. **v2:** yes, `runs.blocked.folder` in `job.runs`.
- `job_runs` `runs.meta.blocked.sha256`: what it wasn't allowed to do: its `sha256`. **v1:** nobody (looked in `window/defaults/panels/jobs/main.js`). **v2:** yes, `runs.blocked.sha256` in `job.runs`.
- `job_runs` `runs.meta.opened.kind`: what it opened: a session, a project. **v1:** ≈ `window/defaults/panels/jobs/main.js:38`, `window/defaults/panels/jobs/main.js:726` …. **v2:** yes, `runs.opened.session` in `job.runs`. **→** Or `project`, whichever is there.
- `job_runs` `runs.meta.opened.id`: its number. **v1:** ≈ `window/defaults/panels/jobs/main.js:38`, `window/defaults/panels/jobs/main.js:39` …. **v2:** yes, `runs.opened.session` in `job.runs`.
- `job_runs` `runs.meta.opened.cwd`: its folder. **v1:** ≈ `window/defaults/panels/jobs/main.js:38`, `window/defaults/panels/jobs/main.js:142` …. **v2:** yes, `runs.opened.folder` in `job.runs`.
- `job_runs` `runs.meta.opened.pi_session_id`: its conversation. **v1:** ≈ `window/defaults/panels/jobs/main.js:39`, `window/defaults/panels/jobs/main.js:374` …. **v2:** yes, `runs.opened.conversation` in `job.runs`.
- `job_runs` `runs.meta.handoff.key`: work it handed on: its `key`. **v1:** ≈ `window/defaults/panels/jobs/main.js:38`. **v2:** yes, `runs.handoff.key` in `job.runs`.
- `job_runs` `runs.meta.handoff.status`: work it handed on: its `status`. **v1:** ≈ `window/defaults/panels/jobs/main.js:16`, `window/defaults/panels/jobs/main.js:127` …. **v2:** yes, `runs.handoff.status` in `job.runs`.
- `job_runs` `runs.meta.handoff.folder`: work it handed on: its `folder`. **v1:** ≈ `window/defaults/panels/jobs/main.js:38`, `window/defaults/panels/jobs/main.js:584`. **v2:** yes, `runs.handoff.folder` in `job.runs`.
- `job_runs` `runs.meta.handoff.reason`: work it handed on: its `reason`. **v1:** nobody (looked in `window/defaults/panels/jobs/main.js`). **v2:** yes, `runs.handoff.reason` in `job.runs`.
- `job_runs` `runs.meta.handoff.detail`: work it handed on: its `detail`. **v1:** nobody (looked in `window/defaults/panels/jobs/main.js`). **v2:** yes, `runs.handoff.detail` in `job.runs`.
- `job_runs` `runs.meta.handoff.session`: work it handed on: its `session`. **v1:** ≈ `window/defaults/panels/jobs/main.js:38`, `window/defaults/panels/jobs/main.js:180` …. **v2:** yes, `runs.handoff.session` in `job.runs`.
- `job_runs` `runs.meta.handoff.pi_session_id`: the conversation that took it. **v1:** ≈ `window/defaults/panels/jobs/main.js:39`, `window/defaults/panels/jobs/main.js:374` …. **v2:** yes, `runs.handoff.conversation` in `job.runs`.
- `job_runs` `runs.meta.steps.kind`: a step of the run: its `kind`. **v1:** ≈ `window/defaults/panels/jobs/main.js:38`, `window/defaults/panels/jobs/main.js:726` …. **v2:** yes, `runs.steps.kind` in `job.runs`.
- `job_runs` `runs.meta.steps.name`: a step of the run: its `name`. **v1:** ≈ `window/defaults/panels/jobs/main.js:140`, `window/defaults/panels/jobs/main.js:143` …. **v2:** yes, `runs.steps.name` in `job.runs`.
- `job_runs` `runs.meta.steps.status`: a step of the run: its `status`. **v1:** ≈ `window/defaults/panels/jobs/main.js:16`, `window/defaults/panels/jobs/main.js:127` …. **v2:** yes, `runs.steps.status` in `job.runs`.
- `job_runs` `runs.meta.steps.seconds`: a step of the run: its `seconds`. **v1:** ≈ `window/defaults/panels/jobs/main.js:821`. **v2:** yes, `runs.steps.seconds` in `job.runs`.

### `job_run_report` (7)

- `job_run_report` `job`: the job. **v1:** ≈ `window/defaults/panels/jobs/main.js:206`, `window/defaults/panels/jobs/main.js:228` …. **v2:** no. **→** not needed: only repeats what the caller sent.
- `job_run_report` `status`: the run's `status`. **v1:** ≈ `window/defaults/panels/jobs/main.js:16`, `window/defaults/panels/jobs/main.js:127` …. **v2:** yes, `run.status` in `job.report`.
- `job_run_report` `headline`: the run's `headline`. **v1:** ≈ `window/defaults/panels/jobs/main.js:275`, `window/defaults/panels/jobs/main.js:281` …. **v2:** yes, `run.headline` in `job.report`.
- `job_run_report` `turns`: the run's `turns`. **v1:** ≈ `window/defaults/panels/jobs/main.js:277`, `window/defaults/panels/jobs/main.js:762` …. **v2:** yes, `run.turns` in `job.report`.
- `job_run_report` `cost`: what it cost. **v1:** ≈ `window/defaults/panels/jobs/main.js:279`, `window/defaults/panels/jobs/main.js:793`. **v2:** yes, `run.cost_usd` in `job.report`.
- `job_run_report` `read`: the run's `read`. **v1:** ≈ `window/defaults/panels/jobs/main.js:686`. **v2:** yes, `run.read` in `job.report`.
- `job_run_report` `needs_you`: the run's `needs_you`. **v1:** ≈ `window/defaults/panels/jobs/main.js:576`, `web/src/views/Jobs.tsx:19` …. **v2:** yes, `run.needs_you` in `job.report`.

### `notifications_list` (11)

- `notifications_list` `notifications.id`: the entry. **v1:** ≈ `integrations/pi/lib/state.ts:18`, `integrations/pi/lib/state.ts:33` …. **v2:** yes, `notices.notice` in `notice.list`.
- `notifications_list` `notifications.time`: when. **v1:** `integrations/pi/lib/state.ts:467`. **v2:** yes, `notices.at` in `notice.list`.
- `notifications_list` `notifications.kind`: its `kind`. **v1:** `integrations/pi/lib/state.ts:467`. **v2:** yes, `notices.kind` in `notice.list`.
- `notifications_list` `notifications.read`: its `read`. **v1:** `integrations/pi/lib/state.ts:467`. **v2:** yes, `notices.read` in `notice.list`.
- `notifications_list` `notifications.title`: its `title`. **v1:** `integrations/pi/lib/state.ts:467`. **v2:** yes, `notices.title` in `notice.list`.
- `notifications_list` `notifications.machine`: the machine it comes from. **v1:** ≈ `integrations/pi/lib/state.ts:39`, `integrations/pi/lib/state.ts:42` …. **v2:** yes, `notices.session` in `notice.list`. **→** The machine is in the id.
- `notifications_list` `notifications.job_id`: the job. **v1:** `integrations/pi/lib/state.ts:466`. **v2:** yes, `notices.job` in `notice.list`.
- `notifications_list` `notifications.summary`: its `summary`. **v1:** `integrations/pi/lib/state.ts:467`. **v2:** yes, `notices.summary` in `notice.list`.
- `notifications_list` `notifications.project`: the project's name. **v1:** `integrations/pi/lib/state.ts:466`. **v2:** yes, `view.sessions: project`.
- `notifications_list` `notifications.session_id`: the session to open. **v1:** `integrations/pi/lib/state.ts:466`. **v2:** yes, `notices.session` in `notice.list`.
- `notifications_list` `notifications.tab_id`: the tab. **v1:** `integrations/pi/lib/state.ts:466`. **v2:** yes, `notices.tab` in `notice.list`.

### `comment_add` (1)

- `comment_add` `created_id`: the comment. **v1:** ≈ `window/src/app.rs:2491`, `window/src/app.rs:2492` …. **v2:** yes, `comment` in `comment.add`.

### `inspect_comment` (1)

- `inspect_comment` `created_id`: the comment. **v1:** ≈ `window/src/app.rs:2491`, `window/src/app.rs:2492` …. **v2:** yes, `comment` in `comment.add`.

### `browser_network` (2)

- `browser_network` `recording.started_now`: this call began the recording, so what came before is missing. **v1:** `integrations/pi/lib/browser.ts:295`. **v2:** yes, `recording.began_now` in `browser.network`.
- `browser_network` `recording.for_s`: for how long it has recorded. **v1:** `integrations/pi/lib/browser.ts:292`. **v2:** yes, `recording.seconds` in `browser.network`.

### `browser_type` (5)

- `browser_type` `hit.ref`: the element's number in the last outline. **v1:** `integrations/pi/lib/browser.ts:323`, `tools/deckhand-cli/format.odin:365`. **v2:** yes, `page.hit.reference` in `browser.type`.
- `browser_type` `download`: what happened on the page: `download`. **v1:** `integrations/pi/lib/browser.ts:367`, `tools/deckhand-cli/format.odin:405`. **v2:** yes, `page.download` in `browser.type`.
- `browser_type` `dialog`: what happened on the page: `dialog`. **v1:** nobody (looked in `integrations/pi/lib/browser.ts`, `integrations/pi/extensions/browser/index.ts`, `tools/deckhand-cli/args.odin` and 2 more). **v2:** yes, `page.dialog` in `browser.type`.
- `browser_type` `popup`: what happened on the page: `popup`. **v1:** `integrations/pi/lib/browser.ts:368`, `tools/deckhand-cli/format.odin:407`. **v2:** yes, `page.popup` in `browser.type`.
- `browser_type` `clipboard_changed`: what happened on the page: `clipboard_changed`. **v1:** `integrations/pi/lib/browser.ts:369`, `tools/deckhand-cli/format.odin:409`. **v2:** yes, `page.clipboard_changed` in `browser.type`.

### `browser_press` (4)

- `browser_press` `hit.ref`: the element's number in the last outline. **v1:** `integrations/pi/lib/browser.ts:323`, `tools/deckhand-cli/format.odin:365`. **v2:** yes, `page.hit.reference` in `browser.press`.
- `browser_press` `dialog`: what happened on the page: `dialog`. **v1:** nobody (looked in `integrations/pi/lib/browser.ts`, `integrations/pi/extensions/browser/index.ts`, `tools/deckhand-cli/args.odin` and 2 more). **v2:** yes, `page.dialog` in `browser.press`.
- `browser_press` `popup`: what happened on the page: `popup`. **v1:** `integrations/pi/lib/browser.ts:368`, `tools/deckhand-cli/format.odin:407`. **v2:** yes, `page.popup` in `browser.press`.
- `browser_press` `clipboard_changed`: what happened on the page: `clipboard_changed`. **v1:** `integrations/pi/lib/browser.ts:369`, `tools/deckhand-cli/format.odin:409`. **v2:** yes, `page.clipboard_changed` in `browser.press`.

### `browser_scroll` (7)

- `browser_scroll` `hit.ref`: the element's number in the last outline. **v1:** `integrations/pi/lib/browser.ts:323`, `tools/deckhand-cli/format.odin:365`. **v2:** yes, `page.hit.reference` in `browser.scroll`.
- `browser_scroll` `navigated`: what happened on the page: `navigated`. **v1:** `integrations/pi/lib/browser.ts:365`, `tools/deckhand-cli/format.odin:403`. **v2:** yes, `page.navigated` in `browser.scroll`.
- `browser_scroll` `loading`: what happened on the page: `loading`. **v1:** `integrations/pi/lib/browser.ts:366`, `tools/deckhand-cli/format.odin:404`. **v2:** yes, `page.loading` in `browser.scroll`.
- `browser_scroll` `download`: what happened on the page: `download`. **v1:** `integrations/pi/lib/browser.ts:367`, `tools/deckhand-cli/format.odin:405`. **v2:** yes, `page.download` in `browser.scroll`.
- `browser_scroll` `dialog`: what happened on the page: `dialog`. **v1:** nobody (looked in `integrations/pi/lib/browser.ts`, `integrations/pi/extensions/browser/index.ts`, `tools/deckhand-cli/args.odin` and 2 more). **v2:** yes, `page.dialog` in `browser.scroll`.
- `browser_scroll` `popup`: what happened on the page: `popup`. **v1:** `integrations/pi/lib/browser.ts:368`, `tools/deckhand-cli/format.odin:407`. **v2:** yes, `page.popup` in `browser.scroll`.
- `browser_scroll` `clipboard_changed`: what happened on the page: `clipboard_changed`. **v1:** `integrations/pi/lib/browser.ts:369`, `tools/deckhand-cli/format.odin:409`. **v2:** yes, `page.clipboard_changed` in `browser.scroll`.

### `browser_select` (7)

- `browser_select` `hit.ref`: the element's number in the last outline. **v1:** `integrations/pi/lib/browser.ts:323`, `tools/deckhand-cli/format.odin:365`. **v2:** yes, `page.hit.reference` in `browser.select`.
- `browser_select` `navigated`: what happened on the page: `navigated`. **v1:** `integrations/pi/lib/browser.ts:365`, `tools/deckhand-cli/format.odin:403`. **v2:** yes, `page.navigated` in `browser.select`.
- `browser_select` `loading`: what happened on the page: `loading`. **v1:** `integrations/pi/lib/browser.ts:366`, `tools/deckhand-cli/format.odin:404`. **v2:** yes, `page.loading` in `browser.select`.
- `browser_select` `download`: what happened on the page: `download`. **v1:** `integrations/pi/lib/browser.ts:367`, `tools/deckhand-cli/format.odin:405`. **v2:** yes, `page.download` in `browser.select`.
- `browser_select` `dialog`: what happened on the page: `dialog`. **v1:** nobody (looked in `integrations/pi/lib/browser.ts`, `integrations/pi/extensions/browser/index.ts`, `tools/deckhand-cli/args.odin` and 2 more). **v2:** yes, `page.dialog` in `browser.select`.
- `browser_select` `popup`: what happened on the page: `popup`. **v1:** `integrations/pi/lib/browser.ts:368`, `tools/deckhand-cli/format.odin:407`. **v2:** yes, `page.popup` in `browser.select`.
- `browser_select` `clipboard_changed`: what happened on the page: `clipboard_changed`. **v1:** `integrations/pi/lib/browser.ts:369`, `tools/deckhand-cli/format.odin:409`. **v2:** yes, `page.clipboard_changed` in `browser.select`.

### `browser_hover` (7)

- `browser_hover` `hit.ref`: the element's number in the last outline. **v1:** `integrations/pi/lib/browser.ts:323`, `tools/deckhand-cli/format.odin:365`. **v2:** yes, `page.hit.reference` in `browser.hover`.
- `browser_hover` `navigated`: what happened on the page: `navigated`. **v1:** `integrations/pi/lib/browser.ts:365`, `tools/deckhand-cli/format.odin:403`. **v2:** yes, `page.navigated` in `browser.hover`.
- `browser_hover` `loading`: what happened on the page: `loading`. **v1:** `integrations/pi/lib/browser.ts:366`, `tools/deckhand-cli/format.odin:404`. **v2:** yes, `page.loading` in `browser.hover`.
- `browser_hover` `download`: what happened on the page: `download`. **v1:** `integrations/pi/lib/browser.ts:367`, `tools/deckhand-cli/format.odin:405`. **v2:** yes, `page.download` in `browser.hover`.
- `browser_hover` `dialog`: what happened on the page: `dialog`. **v1:** nobody (looked in `integrations/pi/lib/browser.ts`, `integrations/pi/extensions/browser/index.ts`, `tools/deckhand-cli/args.odin` and 2 more). **v2:** yes, `page.dialog` in `browser.hover`.
- `browser_hover` `popup`: what happened on the page: `popup`. **v1:** `integrations/pi/lib/browser.ts:368`, `tools/deckhand-cli/format.odin:407`. **v2:** yes, `page.popup` in `browser.hover`.
- `browser_hover` `clipboard_changed`: what happened on the page: `clipboard_changed`. **v1:** `integrations/pi/lib/browser.ts:369`, `tools/deckhand-cli/format.odin:409`. **v2:** yes, `page.clipboard_changed` in `browser.hover`.

### `browser_upload` (7)

- `browser_upload` `hit.ref`: the element's number in the last outline. **v1:** `integrations/pi/lib/browser.ts:323`, `tools/deckhand-cli/format.odin:365`. **v2:** yes, `page.hit.reference` in `browser.upload`.
- `browser_upload` `navigated`: what happened on the page: `navigated`. **v1:** `integrations/pi/lib/browser.ts:365`, `tools/deckhand-cli/format.odin:403`. **v2:** yes, `page.navigated` in `browser.upload`.
- `browser_upload` `loading`: what happened on the page: `loading`. **v1:** `integrations/pi/lib/browser.ts:366`, `tools/deckhand-cli/format.odin:404`. **v2:** yes, `page.loading` in `browser.upload`.
- `browser_upload` `download`: what happened on the page: `download`. **v1:** `integrations/pi/lib/browser.ts:367`, `tools/deckhand-cli/format.odin:405`. **v2:** yes, `page.download` in `browser.upload`.
- `browser_upload` `dialog`: what happened on the page: `dialog`. **v1:** nobody (looked in `integrations/pi/lib/browser.ts`, `integrations/pi/extensions/browser/index.ts`, `tools/deckhand-cli/args.odin` and 2 more). **v2:** yes, `page.dialog` in `browser.upload`.
- `browser_upload` `popup`: what happened on the page: `popup`. **v1:** `integrations/pi/lib/browser.ts:368`, `tools/deckhand-cli/format.odin:407`. **v2:** yes, `page.popup` in `browser.upload`.
- `browser_upload` `clipboard_changed`: what happened on the page: `clipboard_changed`. **v1:** `integrations/pi/lib/browser.ts:369`, `tools/deckhand-cli/format.odin:409`. **v2:** yes, `page.clipboard_changed` in `browser.upload`.

### `new_claude_tab` (8)

- `new_claude_tab` `project_id`: the project whose agent is no longer there. **v1:** ≈ `window/defaults/panels/overlays/model.js:368`, `window/defaults/panels/overlays/model.js:459` …. **v2:** no. **→** not needed: the client has its own command still, and sends it again with `use_default_for_now` (`agent.start`, `worktree.session`).
- `new_claude_tab` `harness`: the agent that isn't there. **v1:** ≈ `window/defaults/panels/overlays/model.js:320`, `window/defaults/panels/overlays/model.js:450` …. **v2:** no. **→** not needed: the client has its own command still, and sends it again with `use_default_for_now` (`agent.start`, `worktree.session`).
- `new_claude_tab` `retry.type`: the same command once more, with the default agent for this one time. **v1:** ≈ `window/defaults/panels/overlays/model.js:367`, `window/defaults/panels/overlays/model.js:368` …. **v2:** no. **→** not needed: the client has its own command still, and sends it again with `use_default_for_now` (`agent.start`, `worktree.session`).
- `new_claude_tab` `retry.project_id`: the same command once more, with the default agent for this one time. **v1:** ≈ `window/defaults/panels/overlays/model.js:368`, `window/defaults/panels/overlays/model.js:459` …. **v2:** no. **→** not needed: the client has its own command still, and sends it again with `use_default_for_now` (`agent.start`, `worktree.session`).
- `new_claude_tab` `retry.session`: the same command once more, with the default agent for this one time. **v1:** ≈ `window/defaults/panels/overlays/model.js:367`, `window/defaults/panels/overlays/model.js:455` …. **v2:** no. **→** not needed: the client has its own command still, and sends it again with `use_default_for_now` (`agent.start`, `worktree.session`).
- `new_claude_tab` `retry.harness`: the same command once more, with the default agent for this one time. **v1:** ≈ `window/defaults/panels/overlays/model.js:320`, `window/defaults/panels/overlays/model.js:450` …. **v2:** no. **→** not needed: the client has its own command still, and sends it again with `use_default_for_now` (`agent.start`, `worktree.session`).
- `new_claude_tab` `retry.use_default_for_now`: the same command once more, with the default agent for this one time. **v1:** nobody (looked in `window/defaults/panels/settings/shortcuts.js`, `window/defaults/panels/overlays/model.js`, `window/defaults/panels/work/handoff.js` and 4 more). **v2:** no. **→** not needed: the client has its own command still, and sends it again with `use_default_for_now` (`agent.start`, `worktree.session`).
- `new_claude_tab` `retry.command`: the same command once more, with the default agent for this one time. **v1:** ≈ `window/defaults/panels/overlays/model.js:433`, `window/defaults/panels/overlays/model.js:434` …. **v2:** no. **→** not needed: the client has its own command still, and sends it again with `use_default_for_now` (`agent.start`, `worktree.session`).

### `new_claude_session` (7)

- `new_claude_session` `project_id`: the project whose agent is no longer there. **v1:** ≈ `window/defaults/panels/ide/checkouts.js:130`, `window/defaults/panels/sidebar/menus.js:152` …. **v2:** no. **→** not needed: the client has its own command still, and sends it again with `use_default_for_now` (`agent.start`, `worktree.session`).
- `new_claude_session` `harness`: the agent that isn't there. **v1:** ≈ `window/defaults/panels/ide/checkouts.js:130`, `window/defaults/panels/sidebar/menus.js:8` …. **v2:** no. **→** not needed: the client has its own command still, and sends it again with `use_default_for_now` (`agent.start`, `worktree.session`).
- `new_claude_session` `retry.type`: the same command once more, with the default agent for this one time. **v1:** ≈ `window/defaults/panels/ide/checkouts.js:49`, `window/defaults/panels/ide/checkouts.js:57` …. **v2:** no. **→** not needed: the client has its own command still, and sends it again with `use_default_for_now` (`agent.start`, `worktree.session`).
- `new_claude_session` `retry.project_id`: the same command once more, with the default agent for this one time. **v1:** ≈ `window/defaults/panels/ide/checkouts.js:130`, `window/defaults/panels/sidebar/menus.js:152` …. **v2:** no. **→** not needed: the client has its own command still, and sends it again with `use_default_for_now` (`agent.start`, `worktree.session`).
- `new_claude_session` `retry.harness`: the same command once more, with the default agent for this one time. **v1:** ≈ `window/defaults/panels/ide/checkouts.js:130`, `window/defaults/panels/sidebar/menus.js:8` …. **v2:** no. **→** not needed: the client has its own command still, and sends it again with `use_default_for_now` (`agent.start`, `worktree.session`).
- `new_claude_session` `retry.use_default_for_now`: the same command once more, with the default agent for this one time. **v1:** nobody (looked in `window/defaults/panels/ide/checkouts.js`, `window/defaults/panels/sidebar/menus.js`, `window/defaults/panels/settings/harnesses.js` and 6 more). **v2:** no. **→** not needed: the client has its own command still, and sends it again with `use_default_for_now` (`agent.start`, `worktree.session`).
- `new_claude_session` `retry.command`: the same command once more, with the default agent for this one time. **v1:** ≈ `window/defaults/panels/ide/checkouts.js:4`, `window/defaults/panels/settings/harnesses.js:102` …. **v2:** no. **→** not needed: the client has its own command still, and sends it again with `use_default_for_now` (`agent.start`, `worktree.session`).

### `claude_restart` (1)

- `claude_restart` `created_id`: the tab the new Claude Code is in. **v1:** nobody (looked in `window/defaults/panels/work/model.js`, `window/defaults/panels/work/notices.js`). **v2:** yes, `now` in `agent.restart`. **→** An agent keeps its tab and its id.

### `memory_note` (11)

- `memory_note` `seq`: the line's number in the diary. **v1:** `integrations/pi/extensions/memory/index.ts:996`. **v2:** no. **→** not needed: §3.16: v2 has no diary; a note has an id.
- `memory_note` `scope`: whose diary it is. **v1:** ≈ `integrations/pi/extensions/memory/index.ts:1005`, `integrations/pi/extensions/memory/index.ts:1026` …. **v2:** yes, `owner` in `memory.note`.
- `memory_note` `next_nap.lo`: which lines of the diary should be summed up next. **v1:** `integrations/pi/extensions/memory/index.ts:1007`. **v2:** no. **→** not needed: §3.16: v2 has no diary, so nothing in it is summed up.
- `memory_note` `next_nap.hi`: which lines of the diary should be summed up next. **v1:** `integrations/pi/extensions/memory/index.ts:1007`. **v2:** no. **→** not needed: §3.16: v2 has no diary, so nothing in it is summed up.
- `memory_note` `next_nap.width`: which lines of the diary should be summed up next. **v1:** `integrations/pi/extensions/memory/index.ts:1007`. **v2:** no. **→** not needed: §3.16: v2 has no diary, so nothing in it is summed up.
- `memory_note` `next_nap.rev`: which lines of the diary should be summed up next. **v1:** `integrations/pi/extensions/memory/index.ts:1007`. **v2:** no. **→** not needed: §3.16: v2 has no diary, so nothing in it is summed up.
- `memory_note` `next_nap.children.lo`: those lines. **v1:** `integrations/pi/extensions/memory/index.ts:1007`. **v2:** no. **→** not needed: §3.16: v2 has no diary, so nothing in it is summed up.
- `memory_note` `next_nap.children.hi`: those lines. **v1:** `integrations/pi/extensions/memory/index.ts:1007`. **v2:** no. **→** not needed: §3.16: v2 has no diary, so nothing in it is summed up.
- `memory_note` `next_nap.children.width`: those lines. **v1:** `integrations/pi/extensions/memory/index.ts:1007`. **v2:** no. **→** not needed: §3.16: v2 has no diary, so nothing in it is summed up.
- `memory_note` `next_nap.children.kind`: those lines. **v1:** `integrations/pi/extensions/memory/index.ts:1007`. **v2:** no. **→** not needed: §3.16: v2 has no diary, so nothing in it is summed up.
- `memory_note` `next_nap.children.text`: those lines. **v1:** `integrations/pi/extensions/memory/index.ts:1007`. **v2:** no. **→** not needed: §3.16: v2 has no diary, so nothing in it is summed up.

### `remember` (1)

- `remember` `superseded_id`: the note this one replaces. **v1:** nobody (looked in `window/defaults/panels/atlas/memory.js`, `integrations/pi/lib/agy-mcp.ts`, `integrations/pi/lib/claims.ts` and 2 more). **v2:** no. **→** not needed: the caller names it itself (`replace`).

### `skill_list` (10)

- `skill_list` `edit.path`: the skill's file. **v1:** ≈ `window/defaults/panels/settings/tools.js:46`, `window/defaults/panels/settings/tools.js:49` …. **v2:** yes, `skills.path` in `skill.list`. **→** `skill.list` with `edit` answers it with its text.
- `skill_list` `edit.name`: its name. **v1:** ≈ `window/defaults/panels/settings/tools.js:46`, `window/defaults/panels/settings/tools.js:80` …. **v2:** yes, `skills.skill` in `skill.list`.
- `skill_list` `edit.description`: its `description`. **v1:** ≈ `window/defaults/panels/settings/tools.js:110`, `window/defaults/panels/settings/tools.js:112` …. **v2:** yes, `skills.description` in `skill.list`.
- `skill_list` `edit.text`: its `text`. **v1:** ≈ `window/defaults/panels/settings/tools.js:125`, `window/defaults/panels/settings/tools.js:456` …. **v2:** yes, `skills.text` in `skill.list`.
- `skill_list` `edit.hash`: its `hash`. **v1:** ≈ `window/defaults/panels/settings/tools.js:127`, `window/defaults/panels/settings/tools.js:148` …. **v2:** yes, `skills.hash` in `skill.list`.
- `skill_list` `edit.project_roots`: the folders of the projects it is for. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`, `integrations/pi/lib/claims.ts`, `integrations/pi/extensions/memory/index.ts` and 1 more). **v2:** yes, `skills.scope.projects` in `skill.list`.
- `skill_list` `edit.harnesses`: the harnesses it is for. **v1:** ≈ `window/defaults/panels/settings/tools.js:46`, `window/defaults/panels/settings/tools.js:80` …. **v2:** yes, `skills.scope.harnesses` in `skill.list`.
- `skill_list` `edit.projects`: the projects it is for. **v1:** ≈ `window/defaults/panels/settings/tools.js:46`, `window/defaults/panels/settings/tools.js:49` …. **v2:** yes, `skills.scope.projects` in `skill.list`.
- `skill_list` `edit.scope_invalid`: its list of projects or harnesses can't be read. **v1:** ≈ `window/defaults/panels/settings/tools.js:143`, `window/defaults/panels/settings/tools.js:255`. **v2:** yes, `skills.scope_unreadable` in `skill.list`.
- `skill_list` `edit.version`: its `version`. **v1:** ≈ `window/defaults/panels/settings/tools.js:127`, `window/defaults/panels/settings/tools.js:148` …. **v2:** yes, `skills.version` in `skill.list`.

### `skill_write` (2)

- `skill_write` `hash`: what to save against next time. **v1:** ≈ `window/defaults/panels/settings/tools.js:127`, `window/defaults/panels/settings/tools.js:148` …. **v2:** yes, `skill.list: skills.hash`.
- `skill_write` `project_roots`: the folders of the projects it is for. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`, `window/defaults/panels/atlas/inbox.js`, `integrations/pi/lib/claims.ts` and 2 more). **v2:** yes, `skill.list: skills.scope.projects`.

### `ledger_record` (3)

- `ledger_record` `entry.snapshot_path`: where the text before is kept. **v1:** nobody (no client sends the command by name). **v2:** yes, `ledger.list: changes.undoable`.
- `ledger_record` `entry.last_oob`: when somebody else changed the file last. **v1:** nobody (no client sends the command by name). **v2:** yes, `ledger.check: changed_outside`.
- `ledger_record` `entry.pre_oob_status`: what the entry said before that. **v1:** nobody (no client sends the command by name). **v2:** no. **→** not needed: v1's own note to itself; no client reads it.

### `instructions_get` (24)

- `instructions_get` `harnesses.override_path`: the file for one harness. **v1:** nobody (looked in `window/defaults/panels/settings/instructions.js`, `integrations/pi/extensions/memory/index.ts`). **v2:** yes, `files.path` in `library.instructions`.
- `instructions_get` `harnesses.override_exists`: whether it is there. **v1:** nobody (looked in `window/defaults/panels/settings/instructions.js`, `integrations/pi/extensions/memory/index.ts`). **v2:** yes, `files.hash` in `library.instructions`.
- `instructions_get` `harnesses.override_text`: its text. **v1:** ≈ `window/defaults/panels/settings/instructions.js:25`. **v2:** yes, `files.text` in `library.instructions`.
- `instructions_get` `harnesses.override_hash`: what to save against. **v1:** ≈ `window/defaults/panels/settings/instructions.js:28`. **v2:** yes, `files.hash` in `library.instructions`.
- `instructions_get` `harnesses.effective_text`: what the harness gets in the end, both files together. **v1:** nobody (looked in `window/defaults/panels/settings/instructions.js`, `integrations/pi/extensions/memory/index.ts`). **v2:** yes, `library.instruction_plan: plans.text`.
- `instructions_get` `harnesses.effective_bytes`: how long that is. **v1:** nobody (looked in `window/defaults/panels/settings/instructions.js`, `integrations/pi/extensions/memory/index.ts`). **v2:** no. **→** not needed: how much of an agent's context it takes is said once, as `tokens`.
- `instructions_get` `harnesses.estimated_tokens`: how much of an agent's context it takes. **v1:** nobody (looked in `window/defaults/panels/settings/instructions.js`, `integrations/pi/extensions/memory/index.ts`). **v2:** yes, `files.tokens` in `library.instructions`.
- `instructions_get` `harnesses.native_files.harness`: an instruction file the harness keeps itself: which harness. **v1:** ≈ `window/defaults/panels/settings/instructions.js:46`, `window/defaults/panels/settings/instructions.js:48` …. **v2:** yes, `native.harness` in `library.instructions`.
- `instructions_get` `harnesses.native_files.account`: in which account. **v1:** ≈ `integrations/pi/extensions/memory/index.ts:190`, `integrations/pi/extensions/memory/index.ts:201` …. **v2:** yes, `native.account` in `library.instructions`.
- `instructions_get` `harnesses.native_files.source_path`: an instruction file the harness keeps itself. **v1:** ≈ `window/defaults/panels/settings/instructions.js:56`, `window/defaults/panels/settings/instructions.js:58` …. **v2:** yes, `native.path` in `library.instructions`.
- `instructions_get` `harnesses.native_files.filename`: its file name. **v1:** nobody (looked in `window/defaults/panels/settings/instructions.js`, `integrations/pi/extensions/memory/index.ts`). **v2:** yes, `native.name` in `library.instructions`.
- `instructions_get` `harnesses.native_files.bytes`: how large it is. **v1:** ≈ `window/defaults/panels/settings/instructions.js:113`, `integrations/pi/extensions/memory/index.ts:1234`. **v2:** no. **→** not needed: how much of an agent's context it takes is said once, as `tokens`.
- `instructions_get` `harnesses.native_files.digest`: what to take it over against. **v1:** ≈ `window/defaults/panels/settings/instructions.js:71`, `window/defaults/panels/settings/instructions.js:83`. **v2:** yes, `library.instructions_adopt: digest`.
- `instructions_get` `harnesses.native_files.has_symlink_ancestor`: it lies below a link, so it can't be archived. **v1:** nobody (looked in `window/defaults/panels/settings/instructions.js`, `integrations/pi/extensions/memory/index.ts`). **v2:** yes, `native.under_link` in `library.instructions`.
- `instructions_get` `harnesses.native_files.can_archive`: it can be archived. **v1:** ≈ `window/defaults/panels/settings/instructions.js:63`, `window/defaults/panels/settings/instructions.js:67`. **v2:** yes, `native.can_archive` in `library.instructions`.
- `instructions_get` `harnesses.native_files.read_only`: Deckhand only shows it. **v1:** nobody (looked in `window/defaults/panels/settings/instructions.js`, `integrations/pi/extensions/memory/index.ts`). **v2:** yes, `native.can_archive` in `library.instructions`.
- `instructions_get` `harnesses.native_files.linked_paths`: other paths that lead to it. **v1:** nobody (looked in `window/defaults/panels/settings/instructions.js`, `integrations/pi/extensions/memory/index.ts`). **v2:** yes, `native.links` in `library.instructions`.
- `instructions_get` `agy.native_files.source_path`: an instruction file the harness keeps itself. **v1:** ≈ `window/defaults/panels/settings/instructions.js:56`, `window/defaults/panels/settings/instructions.js:58` …. **v2:** yes, `native.path` in `library.instructions`.
- `instructions_get` `agy.native_files.filename`: its file name. **v1:** nobody (looked in `window/defaults/panels/settings/instructions.js`, `integrations/pi/extensions/memory/index.ts`). **v2:** yes, `native.name` in `library.instructions`.
- `instructions_get` `agy.native_files.bytes`: how large it is. **v1:** ≈ `window/defaults/panels/settings/instructions.js:113`, `integrations/pi/extensions/memory/index.ts:1234`. **v2:** no. **→** not needed: how much of an agent's context it takes is said once, as `tokens`.
- `instructions_get` `agy.native_files.digest`: what to take it over against. **v1:** ≈ `window/defaults/panels/settings/instructions.js:71`, `window/defaults/panels/settings/instructions.js:83`. **v2:** yes, `library.instructions_adopt: digest`.
- `instructions_get` `agy.native_files.has_symlink_ancestor`: it lies below a link, so it can't be archived. **v1:** nobody (looked in `window/defaults/panels/settings/instructions.js`, `integrations/pi/extensions/memory/index.ts`). **v2:** yes, `native.under_link` in `library.instructions`.
- `instructions_get` `agy.native_files.read_only`: Deckhand only shows it. **v1:** nobody (looked in `window/defaults/panels/settings/instructions.js`, `integrations/pi/extensions/memory/index.ts`). **v2:** yes, `native.can_archive` in `library.instructions`.
- `instructions_get` `agy.native_files.linked_paths`: other paths that lead to it. **v1:** nobody (looked in `window/defaults/panels/settings/instructions.js`, `integrations/pi/extensions/memory/index.ts`). **v2:** yes, `native.links` in `library.instructions`.

### `subagent_profiles_get` (47)

- `subagent_profiles_get` `edit.path`: the profile's file. **v1:** ≈ `window/defaults/panels/settings/tools.js:46`, `window/defaults/panels/settings/tools.js:49` …. **v2:** yes, `profiles.path` in `subagent.list`. **→** `subagent.list` with `edit` answers it with its text.
- `subagent_profiles_get` `edit.role`: its name. **v1:** ≈ `window/defaults/panels/settings/tools.js:414`, `window/defaults/panels/settings/tools.js:502`. **v2:** yes, `profiles.role` in `subagent.list`.
- `subagent_profiles_get` `edit.scope`: for whom it is. **v1:** ≈ `window/defaults/panels/settings/tools.js:302`, `window/defaults/panels/settings/tools.js:414` …. **v2:** yes, `profiles.scope.kind` in `subagent.list`.
- `subagent_profiles_get` `edit.project_cwd`: the project it is for. **v1:** ≈ `window/defaults/panels/settings/tools.js:414`, `window/defaults/panels/settings/tools.js:421` …. **v2:** yes, `profiles.scope.project` in `subagent.list`.
- `subagent_profiles_get` `edit.project_roots`: the folders of the projects it is limited to. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`). **v2:** yes, `profiles.fields.projects` in `subagent.list`.
- `subagent_profiles_get` `edit.text`: what it is told. **v1:** ≈ `window/defaults/panels/settings/tools.js:125`, `window/defaults/panels/settings/tools.js:456` …. **v2:** yes, `profiles.text` in `subagent.list`.
- `subagent_profiles_get` `edit.description`: its `description`. **v1:** ≈ `window/defaults/panels/settings/tools.js:110`, `window/defaults/panels/settings/tools.js:112` …. **v2:** yes, `profiles.fields.description` in `subagent.list`.
- `subagent_profiles_get` `edit.model`: its `model`. **v1:** ≈ `window/defaults/panels/settings/tools.js:447`, `window/defaults/panels/settings/tools.js:475` …. **v2:** yes, `profiles.fields.model` in `subagent.list`.
- `subagent_profiles_get` `edit.thinking`: its `thinking`. **v1:** ≈ `window/defaults/panels/settings/tools.js:447`, `window/defaults/panels/settings/tools.js:465` …. **v2:** yes, `profiles.fields.thinking` in `subagent.list`.
- `subagent_profiles_get` `edit.mode`: its `mode`. **v1:** ≈ `window/defaults/panels/settings/tools.js:447`, `window/defaults/panels/settings/tools.js:474` …. **v2:** yes, `profiles.fields.mode` in `subagent.list`.
- `subagent_profiles_get` `edit.cross_provider`: it may run at another provider. **v1:** ≈ `window/defaults/panels/settings/tools.js:449`, `window/defaults/panels/settings/tools.js:456`. **v2:** yes, `profiles.fields.other_provider` in `subagent.list`.
- `subagent_profiles_get` `edit.harnesses`: its `harnesses`. **v1:** ≈ `window/defaults/panels/settings/tools.js:46`, `window/defaults/panels/settings/tools.js:80` …. **v2:** yes, `profiles.fields.harnesses` in `subagent.list`.
- `subagent_profiles_get` `edit.projects`: its `projects`. **v1:** ≈ `window/defaults/panels/settings/tools.js:46`, `window/defaults/panels/settings/tools.js:49` …. **v2:** yes, `profiles.fields.projects` in `subagent.list`.
- `subagent_profiles_get` `edit.skills`: its `skills`. **v1:** ≈ `window/defaults/panels/settings/tools.js:161`, `window/defaults/panels/settings/tools.js:336` …. **v2:** yes, `profiles.fields.skills` in `subagent.list`.
- `subagent_profiles_get` `edit.mcp_servers`: its `mcp_servers`. **v1:** ≈ `window/defaults/panels/settings/tools.js:372`, `window/defaults/panels/settings/tools.js:447` …. **v2:** yes, `profiles.fields.mcp_servers` in `subagent.list`.
- `subagent_profiles_get` `edit.tools`: its `tools`. **v1:** ≈ `window/defaults/panels/settings/tools.js:447`, `window/defaults/panels/settings/tools.js:481`. **v2:** yes, `profiles.fields.tools` in `subagent.list`.
- `subagent_profiles_get` `edit.exclude_tools`: the tools it doesn't get. **v1:** ≈ `window/defaults/panels/settings/tools.js:447`, `window/defaults/panels/settings/tools.js:482`. **v2:** yes, `profiles.fields.without_tools` in `subagent.list`.
- `subagent_profiles_get` `edit.fallback_models`: its `fallback_models`. **v1:** ≈ `window/defaults/panels/settings/tools.js:447`, `window/defaults/panels/settings/tools.js:476`. **v2:** yes, `profiles.fields.fallback_models` in `subagent.list`.
- `subagent_profiles_get` `edit.hash`: what to save against. **v1:** ≈ `window/defaults/panels/settings/tools.js:127`, `window/defaults/panels/settings/tools.js:148` …. **v2:** yes, `profiles.hash` in `subagent.list`.
- `subagent_profiles_get` `profiles.shadowed_by.reason`: the same in words. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`). **v2:** no. **→** not needed: a client words it.
- `subagent_profiles_get` `profiles.archived_ts`: when it was archived. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`). **v2:** yes, `profiles.archived` in `subagent.list`.
- `subagent_profiles_get` `archived.is_builtin`: it comes with Deckhand. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`). **v2:** yes, `profiles.builtin` in `subagent.list`.
- `subagent_profiles_get` `archived.description`: an archived profile's `description`. **v1:** ≈ `window/defaults/panels/settings/tools.js:110`, `window/defaults/panels/settings/tools.js:112` …. **v2:** yes, `profiles.fields.description` in `subagent.list`.
- `subagent_profiles_get` `archived.mode`: an archived profile's `mode`. **v1:** ≈ `window/defaults/panels/settings/tools.js:447`, `window/defaults/panels/settings/tools.js:474` …. **v2:** yes, `profiles.fields.mode` in `subagent.list`.
- `subagent_profiles_get` `archived.model`: an archived profile's `model`. **v1:** ≈ `window/defaults/panels/settings/tools.js:447`, `window/defaults/panels/settings/tools.js:475` …. **v2:** yes, `profiles.fields.model` in `subagent.list`.
- `subagent_profiles_get` `archived.thinking`: an archived profile's `thinking`. **v1:** ≈ `window/defaults/panels/settings/tools.js:447`, `window/defaults/panels/settings/tools.js:465` …. **v2:** yes, `profiles.fields.thinking` in `subagent.list`.
- `subagent_profiles_get` `archived.fallback_models`: an archived profile's `fallback_models`. **v1:** ≈ `window/defaults/panels/settings/tools.js:447`, `window/defaults/panels/settings/tools.js:476`. **v2:** yes, `profiles.fields.fallback_models` in `subagent.list`.
- `subagent_profiles_get` `archived.cross_provider`: it may run at another provider. **v1:** ≈ `window/defaults/panels/settings/tools.js:449`, `window/defaults/panels/settings/tools.js:456`. **v2:** yes, `profiles.fields.other_provider` in `subagent.list`.
- `subagent_profiles_get` `archived.tools`: an archived profile's `tools`. **v1:** ≈ `window/defaults/panels/settings/tools.js:447`, `window/defaults/panels/settings/tools.js:481`. **v2:** yes, `profiles.fields.tools` in `subagent.list`.
- `subagent_profiles_get` `archived.exclude_tools`: the tools it doesn't get. **v1:** ≈ `window/defaults/panels/settings/tools.js:447`, `window/defaults/panels/settings/tools.js:482`. **v2:** yes, `profiles.fields.without_tools` in `subagent.list`.
- `subagent_profiles_get` `archived.skills`: an archived profile's `skills`. **v1:** ≈ `window/defaults/panels/settings/tools.js:161`, `window/defaults/panels/settings/tools.js:336` …. **v2:** yes, `profiles.fields.skills` in `subagent.list`.
- `subagent_profiles_get` `archived.mcp_servers`: an archived profile's `mcp_servers`. **v1:** ≈ `window/defaults/panels/settings/tools.js:372`, `window/defaults/panels/settings/tools.js:447` …. **v2:** yes, `profiles.fields.mcp_servers` in `subagent.list`.
- `subagent_profiles_get` `archived.harnesses`: an archived profile's `harnesses`. **v1:** ≈ `window/defaults/panels/settings/tools.js:46`, `window/defaults/panels/settings/tools.js:80` …. **v2:** yes, `profiles.fields.harnesses` in `subagent.list`.
- `subagent_profiles_get` `archived.projects`: an archived profile's `projects`. **v1:** ≈ `window/defaults/panels/settings/tools.js:46`, `window/defaults/panels/settings/tools.js:49` …. **v2:** yes, `profiles.fields.projects` in `subagent.list`.
- `subagent_profiles_get` `archived.async`: it works in the background. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`). **v2:** yes, `profiles.fields.background` in `subagent.list`.
- `subagent_profiles_get` `archived.timeout_ms`: an archived profile's `timeout_ms`. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`). **v2:** yes, `profiles.fields.timeout_ms` in `subagent.list`.
- `subagent_profiles_get` `archived.exists`: its file is there. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`). **v2:** yes, `profiles.path` in `subagent.list`.
- `subagent_profiles_get` `archived.bytes`: how large it is. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`). **v2:** no. **→** not needed: how much of an agent's context it takes is said once, as `tokens`.
- `subagent_profiles_get` `archived.lines`: how large it is. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`). **v2:** no. **→** not needed: how much of an agent's context it takes is said once, as `tokens`.
- `subagent_profiles_get` `archived.estimated_tokens`: how much of an agent's context it takes. **v1:** ≈ `window/defaults/panels/settings/tools.js:552`. **v2:** yes, `profiles.tokens` in `subagent.list`.
- `subagent_profiles_get` `archived.shadowed_by.reason`: the same in words. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`). **v2:** no. **→** not needed: a client words it.
- `subagent_profiles_get` `custom_files.shadows.harness`: the profile it stands in the way of: `harness`. **v1:** ≈ `window/defaults/panels/settings/tools.js:32`, `window/defaults/panels/settings/tools.js:36` …. **v2:** yes, `native.shadows` in `subagent.list`.
- `subagent_profiles_get` `custom_files.shadows.account`: the profile it stands in the way of: `account`. **v1:** ≈ `window/defaults/panels/settings/tools.js:381`, `window/defaults/panels/settings/tools.js:404`. **v2:** yes, `native.shadows` in `subagent.list`.
- `subagent_profiles_get` `custom_files.shadows.source_path`: the profile it stands in the way of: `source_path`. **v1:** ≈ `window/defaults/panels/settings/tools.js:158`, `window/defaults/panels/settings/tools.js:173` …. **v2:** yes, `native.shadows` in `subagent.list`.
- `subagent_profiles_get` `custom_files.shadows.scope_kind`: the profile it stands in the way of: `scope_kind`. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`). **v2:** yes, `native.shadows` in `subagent.list`.
- `subagent_profiles_get` `custom_files.shadows.pi_native_wins`: the profile it stands in the way of: `pi_native_wins`. **v1:** ≈ `window/defaults/panels/settings/tools.js:567`, `window/defaults/panels/settings/tools.js:585`. **v2:** yes, `native.shadows` in `subagent.list`.
- `subagent_profiles_get` `custom_files.shadows.reason`: the profile it stands in the way of: `reason`. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`). **v2:** yes, `native.shadows` in `subagent.list`.

### `subagent_profile_set` (3)

- `subagent_profile_set` `project_roots`: the folders of the projects it is limited to. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`). **v2:** yes, `subagent.list: profiles.fields.projects`.
- `subagent_profile_set` `scope_projects`: the projects it is limited to. **v1:** ≈ `window/defaults/panels/settings/tools.js:112`. **v2:** yes, `subagent.list: profiles.fields.projects`.
- `subagent_profile_set` `scope_harnesses`: the harnesses it is limited to. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`). **v2:** yes, `subagent.list: profiles.fields.harnesses`.

### `subagents_adopt_all` (10)

- `subagents_adopt_all` `adopted.slug`: a profile that was taken over. **v1:** ≈ `window/defaults/panels/settings/tools.js:160`, `window/defaults/panels/settings/tools.js:164` …. **v2:** yes, `items.name` in `subagent.adopt`.
- `subagents_adopt_all` `adopted.scope_kind`: whether it is a project's or everyone's. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`). **v2:** yes, `items.to` in `subagent.adopt`. **→** The path says it.
- `subagents_adopt_all` `adopted.source_path`: where it was. **v1:** ≈ `window/defaults/panels/settings/tools.js:158`, `window/defaults/panels/settings/tools.js:173` …. **v2:** yes, `items.source` in `subagent.adopt`.
- `subagents_adopt_all` `adopted.dest_path`: where it is now. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`). **v2:** yes, `items.to` in `subagent.adopt`.
- `subagents_adopt_all` `adopted.adoption_id`: what puts it back. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`). **v2:** yes, `items.backup` in `subagent.adopt`.
- `subagents_adopt_all` `adopted.change_id`: the change in the ledger. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`). **v2:** yes, `change` in `subagent.adopt`.
- `subagents_adopt_all` `skipped.source_path`: one that was left. **v1:** ≈ `window/defaults/panels/settings/tools.js:158`, `window/defaults/panels/settings/tools.js:173` …. **v2:** yes, `items.source` in `subagent.adopt`.
- `subagents_adopt_all` `skipped.harness`: its `harness`. **v1:** ≈ `window/defaults/panels/settings/tools.js:32`, `window/defaults/panels/settings/tools.js:36` …. **v2:** yes, `items.harness` in `subagent.adopt`.
- `subagents_adopt_all` `skipped.name`: its `name`. **v1:** ≈ `window/defaults/panels/settings/tools.js:46`, `window/defaults/panels/settings/tools.js:80` …. **v2:** yes, `items.name` in `subagent.adopt`.
- `subagents_adopt_all` `skipped.reason`: why. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`). **v2:** yes, `items.skipped` in `subagent.adopt`.

### `skills_inventory` (1)

- `skills_inventory` `deckhand_skills.last_used_ts`: when it was used last. **v1:** nobody (looked in `integrations/pi/extensions/memory/index.ts`). **v2:** yes, `skills.last_used` in `skill.list`.

### `skill_set_scope` (2)

- `skill_set_scope` `hash`: what to save against next time. **v1:** ≈ `window/defaults/panels/settings/tools.js:127`, `window/defaults/panels/settings/tools.js:148` …. **v2:** yes, `skill.list: skills.hash`.
- `skill_set_scope` `project_roots`: the folders of the projects it is for. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`, `integrations/pi/extensions/memory/index.ts`). **v2:** yes, `skill.list: skills.scope.projects`.

### `skills_adopt_all` (20)

- `skills_adopt_all` `items.slug`: a skill that would be taken over. **v1:** ≈ `window/defaults/panels/settings/tools.js:160`, `window/defaults/panels/settings/tools.js:164` …. **v2:** yes, `items.name` in `skill.adopt`.
- `skills_adopt_all` `items.source_path`: where it is. **v1:** ≈ `window/defaults/panels/settings/tools.js:158`, `window/defaults/panels/settings/tools.js:173` …. **v2:** yes, `items.source` in `skill.adopt`.
- `skills_adopt_all` `items.digest`: what to take it over against. **v1:** ≈ `window/defaults/panels/settings/tools.js:173`, `window/defaults/panels/settings/tools.js:269`. **v2:** yes, `digest` in `skill.adopt`. **→** One for the whole list.
- `skills_adopt_all` `items.file_count`: how many files it has. **v1:** ≈ `window/defaults/panels/settings/tools.js:164`, `integrations/pi/extensions/memory/index.ts:1415`. **v2:** yes, `items.files` in `skill.adopt`.
- `skills_adopt_all` `items.linked_paths`: other paths that lead to it. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`, `integrations/pi/extensions/memory/index.ts`). **v2:** yes, `items.links_kept` in `skill.adopt`.
- `skills_adopt_all` `skipped.name`: one that would be left: its `name`. **v1:** ≈ `window/defaults/panels/settings/tools.js:46`, `window/defaults/panels/settings/tools.js:80` …. **v2:** yes, `items.name` in `skill.adopt`.
- `skills_adopt_all` `skipped.source_path`: where it is. **v1:** ≈ `window/defaults/panels/settings/tools.js:158`, `window/defaults/panels/settings/tools.js:173` …. **v2:** yes, `items.source` in `skill.adopt`.
- `skills_adopt_all` `skipped.harness`: one that would be left: its `harness`. **v1:** ≈ `window/defaults/panels/settings/tools.js:32`, `window/defaults/panels/settings/tools.js:36` …. **v2:** yes, `items.harness` in `skill.adopt`.
- `skills_adopt_all` `skipped.reason`: why. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`, `integrations/pi/extensions/memory/index.ts`). **v2:** yes, `items.skipped` in `skill.adopt`.
- `skills_adopt_all` `adopted.slug`: a skill that was taken over. **v1:** ≈ `window/defaults/panels/settings/tools.js:160`, `window/defaults/panels/settings/tools.js:164` …. **v2:** yes, `items.name` in `skill.adopt`.
- `skills_adopt_all` `adopted.adopt_id`: what puts it back. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`, `integrations/pi/extensions/memory/index.ts`). **v2:** yes, `items.backup` in `skill.adopt`.
- `skills_adopt_all` `adopted.source_path`: where it was. **v1:** ≈ `window/defaults/panels/settings/tools.js:158`, `window/defaults/panels/settings/tools.js:173` …. **v2:** yes, `items.source` in `skill.adopt`.
- `skills_adopt_all` `adopted.dest_path`: where it is now. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`, `integrations/pi/extensions/memory/index.ts`). **v2:** yes, `items.to` in `skill.adopt`.
- `skills_adopt_all` `adopted.assets_trusted`: the files beside it are trusted. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`, `integrations/pi/extensions/memory/index.ts`). **v2:** yes, `items.files_trusted` in `skill.adopt`.
- `skills_adopt_all` `adopted.file_count`: how many files it has. **v1:** ≈ `window/defaults/panels/settings/tools.js:164`, `integrations/pi/extensions/memory/index.ts:1415`. **v2:** yes, `items.files` in `skill.adopt`.
- `skills_adopt_all` `adopted.removed_symlinks`: links that were taken away. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`, `integrations/pi/extensions/memory/index.ts`). **v2:** yes, `items.links_removed` in `skill.adopt`.
- `skills_adopt_all` `adopted.kept_symlinks`: links that were left. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`, `integrations/pi/extensions/memory/index.ts`). **v2:** yes, `items.links_kept` in `skill.adopt`.
- `skills_adopt_all` `failed.slug`: one that couldn't be taken over. **v1:** ≈ `window/defaults/panels/settings/tools.js:160`, `window/defaults/panels/settings/tools.js:164` …. **v2:** yes, `items.name` in `skill.adopt`.
- `skills_adopt_all` `failed.source_path`: where it is. **v1:** ≈ `window/defaults/panels/settings/tools.js:158`, `window/defaults/panels/settings/tools.js:173` …. **v2:** yes, `items.source` in `skill.adopt`.
- `skills_adopt_all` `failed.error`: why. **v1:** ≈ `window/defaults/panels/settings/tools.js:288`, `window/defaults/panels/settings/tools.js:682` …. **v2:** yes, `items.failed` in `skill.adopt`.

### `skills_trust_all` (5)

- `skills_trust_all` `trusted.name`: a skill whose files are trusted now. **v1:** ≈ `window/defaults/panels/settings/tools.js:46`, `window/defaults/panels/settings/tools.js:80` …. **v2:** yes, `trusted` in `skill.trust`.
- `skills_trust_all` `trusted.manifest_sha256`: the hash of those files. **v1:** ≈ `integrations/pi/extensions/memory/index.ts:1415`. **v2:** yes, `skill.list: skills.files.hash`.
- `skills_trust_all` `trusted.file_count`: how many they are. **v1:** ≈ `window/defaults/panels/settings/tools.js:164`, `integrations/pi/extensions/memory/index.ts:1415`. **v2:** yes, `skill.list: skills.files.count`.
- `skills_trust_all` `failed.name`: one that couldn't be trusted. **v1:** ≈ `window/defaults/panels/settings/tools.js:46`, `window/defaults/panels/settings/tools.js:80` …. **v2:** yes, `failed.skill` in `skill.trust`.
- `skills_trust_all` `failed.error`: why. **v1:** ≈ `window/defaults/panels/settings/tools.js:288`, `window/defaults/panels/settings/tools.js:682` …. **v2:** yes, `failed.why` in `skill.trust`.

### `mod_list` (31)

- `mod_list` `dial`: whether agents may change plugins by themselves. **v1:** nobody (looked in `window/defaults/panels/mods/main.js`, `window/defaults/panels/mods/model.js`, `tools/deckhand-cli/mod.odin` and 1 more). **v2:** yes, `view.settings: policy.set.everywhere.roles.acts`.
- `mod_list` `mods.id`: the plugin. **v1:** ≈ `window/defaults/panels/mods/main.js:48`, `window/defaults/panels/mods/main.js:75` …. **v2:** yes, `plugins.plugin` in `plugin.list`.
- `mod_list` `mods.name`: its `name`. **v1:** `window/defaults/panels/mods/detail.js:45`. **v2:** yes, `plugins.name` in `plugin.list`.
- `mod_list` `mods.version`: its `version`. **v1:** ≈ `window/defaults/panels/mods/main.js:336`, `window/src/protected.rs:1593` …. **v2:** yes, `plugins.version` in `plugin.list`.
- `mod_list` `mods.description`: its `description`. **v1:** `window/defaults/panels/mods/detail.js:20`. **v2:** yes, `plugins.description` in `plugin.list`.
- `mod_list` `mods.created_by`: whether the user or an agent made it. **v1:** nobody (looked in `window/defaults/panels/mods/main.js`, `window/defaults/panels/mods/model.js`, `tools/deckhand-cli/mod.odin` and 1 more). **v2:** yes, `plugins.by_agent` in `plugin.list`.
- `mod_list` `mods.claim`: what it is meant to make better. **v1:** `window/defaults/panels/mods/detail.js:120`. **v2:** yes, `plugins.promise.claim` in `plugin.list`.
- `mod_list` `mods.metric`: by which number. **v1:** nobody (looked in `window/defaults/panels/mods/main.js`, `window/defaults/panels/mods/model.js`, `tools/deckhand-cli/mod.odin` and 1 more). **v2:** yes, `plugins.promise.metric` in `plugin.list`.
- `mod_list` `mods.status`: how it is: running, waiting, turned off…. **v1:** `window/defaults/panels/mods/detail.js:88`. **v2:** yes, `plugins.state` in `plugin.list`.
- `mod_list` `mods.hold`: why it is held: the user turned it off, or Deckhand did. **v1:** ≈ `window/defaults/panels/mods/model.js:37`, `window/defaults/panels/mods/model.js:45` …. **v2:** yes, `plugins.state` in `plugin.list`. **→** `disabled` or `quarantined`.
- `mod_list` `mods.hash`: the version shown. **v1:** ≈ `window/defaults/panels/mods/main.js:336`, `window/defaults/panels/mods/model.js:45` …. **v2:** yes, `plugins.package` in `plugin.list`.
- `mod_list` `mods.approved_hash`: the approved version. **v1:** `window/defaults/panels/mods/detail.js:23`. **v2:** yes, `plugins.approved` in `plugin.list`.
- `mod_list` `mods.has_previous`: there is a version to go back to. **v1:** `window/defaults/panels/mods/detail.js:43`, `window/defaults/panels/settings/tools.js:650`. **v2:** yes, `plugins.can_revert` in `plugin.list`. **→** v2's type has it by now.
- `mod_list` `mods.caps`: what it may do. **v1:** `window/defaults/panels/mods/detail.js:23`. **v2:** yes, `plugins.capabilities` in `plugin.list`.
- `mod_list` `mods.pending_caps`: what the waiting version wants to do. **v1:** `window/defaults/panels/mods/detail.js:109`. **v2:** yes, `plugins.asks_for` in `plugin.list`.
- `mod_list` `mods.errors`: its `errors`. **v1:** ≈ `window/defaults/panels/mods/main.js:338`. **v2:** yes, `plugins.errors` in `plugin.list`.
- `mod_list` `mods.use_count`: how often it ran. **v1:** nobody (looked in `window/defaults/panels/mods/main.js`, `window/defaults/panels/mods/model.js`, `tools/deckhand-cli/mod.odin` and 1 more). **v2:** yes, `plugins.used.runs` in `plugin.list`.
- `mod_list` `mods.error_count_total`: how often it failed. **v1:** nobody (looked in `window/defaults/panels/mods/main.js`, `window/defaults/panels/mods/model.js`, `tools/deckhand-cli/mod.odin` and 1 more). **v2:** yes, `plugins.used.errors` in `plugin.list`.
- `mod_list` `mods.total_ms`: how long it ran. **v1:** nobody (looked in `window/defaults/panels/mods/main.js`, `window/defaults/panels/mods/model.js`, `tools/deckhand-cli/mod.odin` and 1 more). **v2:** yes, `plugins.used.ms` in `plugin.list`.
- `mod_list` `mods.last_used_ts`: when it ran last. **v1:** nobody (looked in `window/defaults/panels/mods/main.js`, `window/defaults/panels/mods/model.js`, `tools/deckhand-cli/mod.odin` and 1 more). **v2:** yes, `plugins.used.last` in `plugin.list`.
- `mod_list` `mods.first_seen_ts`: when it ran first. **v1:** nobody (looked in `window/defaults/panels/mods/main.js`, `window/defaults/panels/mods/model.js`, `tools/deckhand-cli/mod.odin` and 1 more). **v2:** yes, `plugins.used.first` in `plugin.list`.
- `mod_list` `mods.baseline_metric`: that number before the plugin. **v1:** nobody (looked in `window/defaults/panels/mods/main.js`, `window/defaults/panels/mods/model.js`, `tools/deckhand-cli/mod.odin` and 1 more). **v2:** yes, `plugins.promise.before` in `plugin.list`.
- `mod_list` `mods.current_metric`: that number now. **v1:** nobody (looked in `window/defaults/panels/mods/main.js`, `window/defaults/panels/mods/model.js`, `tools/deckhand-cli/mod.odin` and 1 more). **v2:** yes, `plugins.promise.now` in `plugin.list`.
- `mod_list` `mods.archived`: its `archived`. **v1:** ≈ `window/defaults/panels/mods/model.js:39`, `window/defaults/panels/mods/model.js:50` …. **v2:** yes, `plugins.archived` in `plugin.list`.
- `mod_list` `mods.last_error`: its `last_error`. **v1:** ≈ `window/defaults/panels/mods/main.js:338`. **v2:** yes, `plugins.last_error` in `plugin.list`.
- `mod_list` `mods.host_mode`: how v1 ran its code. **v1:** nobody (looked in `window/defaults/panels/mods/main.js`, `window/defaults/panels/mods/model.js`, `tools/deckhand-cli/mod.odin` and 1 more). **v2:** no. **→** not needed: §3.10: v2 runs every plugin in one way.
- `mod_list` `mods.icon`: its `icon`. **v1:** nobody (looked in `window/defaults/panels/mods/main.js`, `window/defaults/panels/mods/model.js`, `tools/deckhand-cli/mod.odin` and 1 more). **v2:** yes, `plugins.icon` in `plugin.list`.
- `mod_list` `mods.open`: its `open`. **v1:** ≈ `window/defaults/panels/mods/model.js:16`, `window/defaults/panels/mods/model.js:22`. **v2:** yes, `plugins.open` in `plugin.list`.
- `mod_list` `mods.actions.action_id`: an action it registered. **v1:** `window/defaults/panels/mods/detail.js:158`. **v2:** yes, `plugins.actions.id` in `plugin.list`.
- `mod_list` `mods.actions.title`: its title. **v1:** `window/defaults/panels/mods/detail.js:158`. **v2:** yes, `plugins.actions.title` in `plugin.list`.
- `mod_list` `mods.actions.subtitle`: its second line. **v1:** `window/defaults/panels/mods/detail.js:158`. **v2:** yes, `plugins.actions.subtitle` in `plugin.list`.

### `mod_check` (6)

- `mod_check` `checked`: how many were compared. **v1:** ≈ `window/defaults/panels/settings/tools.js:673`, `window/defaults/panels/settings/tools.js:677`. **v2:** no. **→** not needed: the list has every plugin.
- `mod_check` `clean`: whether none changed. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`, `window/defaults/panels/mods/main.js`, `tools/deckhand-cli/mod.odin`). **v2:** yes, `plugins.state` in `plugin.check`. **→** None is `changed`.
- `mod_check` `out_of_band.id`: a plugin whose files changed under it. **v1:** ≈ `window/defaults/panels/settings/tools.js:80`, `window/defaults/panels/settings/tools.js:99` …. **v2:** yes, `plugins.plugin` in `plugin.check`. **→** With `state` = `changed`.
- `mod_check` `out_of_band.kind`: which kind of file changed. **v1:** ≈ `window/defaults/panels/settings/tools.js:108`, `window/defaults/panels/settings/tools.js:125` …. **v2:** no. **→** not needed: v2 runs its own copy (§3.10 A), so a changed file is only a new candidate.
- `mod_check` `out_of_band.expected_hash`: what was approved. **v1:** ≈ `window/defaults/panels/settings/tools.js:127`, `window/defaults/panels/settings/tools.js:148` …. **v2:** yes, `plugins.approved` in `plugin.check`.
- `mod_check` `out_of_band.actual_hash`: what is there now. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`, `window/defaults/panels/mods/main.js`, `tools/deckhand-cli/mod.odin`). **v2:** yes, `plugins.package` in `plugin.check`.

### `mod_reload` (3)

- `mod_reload` `id`: the plugin. **v1:** ≈ `window/defaults/panels/settings/tools.js:80`, `window/defaults/panels/settings/tools.js:99` …. **v2:** yes, `plugins.plugin` in `plugin.reload`.
- `mod_reload` `status`: how it is now. **v1:** ≈ `window/defaults/panels/settings/tools.js:197`, `window/defaults/panels/settings/tools.js:207` …. **v2:** yes, `plugins.state` in `plugin.reload`.
- `mod_reload` `count`: how many were read again. **v1:** ≈ `window/defaults/panels/settings/tools.js:284`, `window/src/app.rs:573` …. **v2:** no. **→** not needed: how many there are is the length of the list.

### `mod_propose` (3)

- `mod_propose` `id`: the plugin. **v1:** ≈ `window/src/host.rs:53`, `window/src/host.rs:60` …. **v2:** yes, `plugin` in `plugin.propose`.
- `mod_propose` `status`: how it is now. **v1:** ≈ `window/src/app.rs:1099`, `window/src/app.rs:1108` …. **v2:** yes, `state` in `plugin.propose`.
- `mod_propose` `host_mode`: how v1 ran its code. **v1:** nobody (looked in `tools/deckhand-cli/mod.odin`, `window/src/host.rs`, `window/src/app.rs`). **v2:** no. **→** not needed: §3.10: v2 runs every plugin in one way.

### `mod_approve` (3)

- `mod_approve` `id`: the plugin. **v1:** ≈ `window/src/protected.rs:150`, `window/src/protected.rs:359` …. **v2:** yes, `plugin` in `plugin.approve`.
- `mod_approve` `status`: how it is now. **v1:** ≈ `window/src/protected.rs:1224`, `window/src/protected.rs:1225` …. **v2:** yes, `state` in `plugin.approve`.
- `mod_approve` `host_mode`: how v1 ran its code. **v1:** nobody (looked in `tools/deckhand-cli/mod.odin`, `window/src/protected.rs`, `window/src/host.rs` and 1 more). **v2:** no. **→** not needed: §3.10: v2 runs every plugin in one way.

### `mod_disable` (3)

- `mod_disable` `disabled`: it is off. **v1:** ≈ `window/defaults/panels/settings/tools.js:398`, `window/defaults/panels/settings/tools.js:610` …. **v2:** no. **→** not needed: an answer that is no refusal says so.
- `mod_disable` `id`: the plugin. **v1:** ≈ `window/defaults/panels/settings/tools.js:80`, `window/defaults/panels/settings/tools.js:99` …. **v2:** no. **→** not needed: only repeats what the caller sent.
- `mod_disable` `status`: how it is now. **v1:** ≈ `window/defaults/panels/settings/tools.js:197`, `window/defaults/panels/settings/tools.js:207` …. **v2:** yes, `plugin.list: plugins.state`.

### `mod_revert` (2)

- `mod_revert` `id`: the plugin. **v1:** ≈ `window/defaults/panels/settings/tools.js:80`, `window/defaults/panels/settings/tools.js:99` …. **v2:** yes, `plugin` in `plugin.revert`.
- `mod_revert` `status`: how it is now. **v1:** ≈ `window/defaults/panels/settings/tools.js:197`, `window/defaults/panels/settings/tools.js:207` …. **v2:** yes, `state` in `plugin.revert`.

### `mod_register_action` (3)

- `mod_register_action` `mod_id`: the plugin. **v1:** nobody (looked in `src/js_sandbox/prelude.js`). **v2:** no. **→** not needed: only repeats what the caller sent.
- `mod_register_action` `action_id`: the action. **v1:** ≈ `src/js_sandbox/prelude.js:145`. **v2:** no. **→** not needed: only repeats what the caller sent.
- `mod_register_action` `actions`: how many it has now. **v1:** ≈ `src/js_sandbox/prelude.js:149`. **v2:** yes, `plugin.list: plugins.actions`.

### `mod_report_error` (2)

- `mod_report_error` `mod_id`: the plugin. **v1:** ≈ `tools/deckhand-mod-host/main.odin:485`. **v2:** no. **→** not needed: only repeats what the caller sent.
- `mod_report_error` `disabled`: it failed too often, so Deckhand turned it off. **v1:** ≈ `tools/deckhand-mod-host/main.odin:392`, `tools/deckhand-mod-host/main.odin:438`. **v2:** yes, `plugin.list: plugins.state`. **→** `quarantined`.

### `restart_without_mods` (1)

- `restart_without_mods` `mods_paused`: plugins are paused. **v1:** ≈ `window/defaults/panels/settings/tools.js:658`. **v2:** no. **→** not needed: an answer that is no refusal says so.

### `mod_open` (4)

- `mod_open` `mod_id`: the plugin. **v1:** ≈ `window/defaults/panels/mods/main.js:194`, `window/defaults/panels/mods/detail.js:41`. **v2:** no. **→** not needed: only repeats what the caller sent.
- `mod_open` `asked`: its action runs, and its answer comes later. **v1:** ≈ `window/defaults/panels/mods/main.js:32`, `window/defaults/panels/mods/main.js:127` …. **v2:** yes, `opened` in `plugin.open`. **→** `action`.
- `mod_open` `action_id`: the action its card runs. **v1:** ≈ `window/defaults/panels/mods/main.js:194`. **v2:** yes, `plugin.list: plugins.open`.
- `mod_open` `payload_len`: how long the text was that the action got. **v1:** nobody (looked in `window/defaults/panels/mods/main.js`, `window/defaults/panels/mods/detail.js`). **v2:** no. **→** not needed: a number for v1's log.

### `service_list` (24)

- `service_list` `service.id`: the service that was asked for. **v1:** ≈ `window/defaults/panels/services/main.js:42`, `window/defaults/panels/services/main.js:57` …. **v2:** yes, `services.service` in `service.list`. **→** `service.list` with `service` answers a list of one.
- `service_list` `service.name`: its `name`. **v1:** ≈ `window/defaults/panels/services/main.js:42`, `window/defaults/panels/services/main.js:79` …. **v2:** yes, `services.name` in `service.list`.
- `service_list` `service.description`: what it is for. **v1:** ≈ `window/defaults/panels/services/main.js:191`, `window/defaults/panels/services/main.js:294`. **v2:** yes, `services.spec.description` in `service.list`.
- `service_list` `service.owner`: the plugin or person it belongs to. **v1:** nobody (looked in `window/defaults/panels/atlas/ask.js`, `window/defaults/panels/services/main.js`). **v2:** yes, `services.plugin` in `service.list`.
- `service_list` `service.status`: its `status`. **v1:** ≈ `window/defaults/panels/services/main.js:41`, `window/defaults/panels/services/main.js:45` …. **v2:** yes, `services.status` in `service.list`.
- `service_list` `service.health`: its `health`. **v1:** ≈ `window/defaults/panels/services/main.js:256`. **v2:** yes, `services.health` in `service.list`.
- `service_list` `service.ports`: its ports. **v1:** ≈ `window/defaults/panels/services/main.js:191`, `window/defaults/panels/services/main.js:245` …. **v2:** yes, `services.spec.ports` in `service.list`.
- `service_list` `service.open`: its `open`. **v1:** ≈ `window/defaults/panels/services/main.js:45`, `window/defaults/panels/services/main.js:276`. **v2:** yes, `services.open` in `service.list`.
- `service_list` `service.pid`: its `pid`. **v1:** nobody (looked in `window/defaults/panels/atlas/ask.js`, `window/defaults/panels/services/main.js`). **v2:** yes, `services.pid` in `service.list`.
- `service_list` `service.started_at`: when it began. **v1:** nobody (looked in `window/defaults/panels/atlas/ask.js`, `window/defaults/panels/services/main.js`). **v2:** yes, `services.since` in `service.list`.
- `service_list` `service.restarts`: its `restarts`. **v1:** ≈ `window/defaults/panels/services/main.js:258`. **v2:** yes, `services.restarts` in `service.list`.
- `service_list` `service.last_exit.known`: it has ended once. **v1:** ≈ `window/defaults/panels/services/main.js:259`. **v2:** yes, `services.last_exit` in `service.list`.
- `service_list` `service.last_exit.code`: the code it ended with. **v1:** ≈ `window/defaults/panels/services/main.js:259`. **v2:** yes, `services.exit_code` in `service.list`.
- `service_list` `service.last_exit.signal`: the signal that ended it. **v1:** ≈ `window/defaults/panels/services/main.js:259`. **v2:** yes, `services.signal` in `service.list`.
- `service_list` `service.hash`: its `hash`. **v1:** nobody (looked in `window/defaults/panels/atlas/ask.js`, `window/defaults/panels/services/main.js`). **v2:** yes, `services.hash` in `service.list`.
- `service_list` `service.changed`: its `changed`. **v1:** ≈ `window/defaults/panels/services/main.js:45`, `window/defaults/panels/services/main.js:79` …. **v2:** yes, `services.changed` in `service.list`.
- `service_list` `service.stopped_by_user`: its `stopped_by_user`. **v1:** nobody (looked in `window/defaults/panels/atlas/ask.js`, `window/defaults/panels/services/main.js`). **v2:** yes, `services.stopped_by_user` in `service.list`.
- `service_list` `service.start`: when it starts by itself. **v1:** ≈ `window/defaults/panels/services/main.js:260`, `window/defaults/panels/services/main.js:273` …. **v2:** yes, `services.spec.start` in `service.list`.
- `service_list` `service.restart`: when it is started again. **v1:** ≈ `window/defaults/panels/services/main.js:274`, `window/defaults/panels/services/main.js:296`. **v2:** yes, `services.spec.restart` in `service.list`.
- `service_list` `service.wildcard`: it can be reached from other machines. **v1:** ≈ `window/defaults/panels/services/main.js:297`. **v2:** yes, `services.every_interface` in `service.list`.
- `service_list` `service.note`: its `note`. **v1:** ≈ `window/defaults/panels/services/main.js:8`, `window/defaults/panels/services/main.js:177` …. **v2:** yes, `services.note` in `service.list`.
- `service_list` `spec`: its approved description. **v1:** ≈ `window/defaults/panels/services/main.js:155`. **v2:** yes, `services.spec` in `service.list`.
- `service_list` `argv0`: the program it runs. **v1:** nobody (looked in `window/defaults/panels/atlas/ask.js`, `window/defaults/panels/services/main.js`). **v2:** yes, `services.program` in `service.list`.
- `service_list` `changed_spec`: its description as it is now in the file. **v1:** ≈ `window/defaults/panels/services/main.js:155`. **v2:** yes, `services.changed` in `service.list`.

### `mod_exec_status` (2)

- `mod_exec_status` `stdout_bytes`: how much it wrote. **v1:** nobody (no client sends the command by name). **v2:** no. **→** not needed: only written where the text itself isn't.
- `mod_exec_status` `stderr_bytes`: how much it wrote to its error output. **v1:** nobody (no client sends the command by name). **v2:** no. **→** not needed: only written where the text itself isn't.

### `mod_exec_cancel` (2)

- `mod_exec_cancel` `exec_id`: the run. **v1:** nobody (no client sends the command by name). **v2:** no. **→** not needed: only repeats what the caller sent.
- `mod_exec_cancel` `state`: how it is now. **v1:** nobody (no client sends the command by name). **v2:** yes, `plugin.exec_status: state`.

### `harness_overlay_list` (11)

- `harness_overlay_list` `overlays.overlay_id`: the rule. **v1:** nobody (no client sends the command by name). **v2:** yes, `rules.rule` in `agent.rule_list`.
- `harness_overlay_list` `overlays.owner_kind`: whether the user or a plugin made it. **v1:** nobody (no client sends the command by name). **v2:** yes, `rules.plugin` in `agent.rule_list`.
- `harness_overlay_list` `overlays.mod_id`: which plugin. **v1:** nobody (no client sends the command by name). **v2:** yes, `rules.plugin` in `agent.rule_list`.
- `harness_overlay_list` `overlays.row_id`: the rule's name at that plugin. **v1:** nobody (no client sends the command by name). **v2:** yes, `rules.rule` in `agent.rule_list`.
- `harness_overlay_list` `overlays.install_cmd`: the command that installs the harness. **v1:** nobody (no client sends the command by name). **v2:** yes, `rules.install` in `agent.rule_list`.
- `harness_overlay_list` `overlays.update_cmd`: the command that updates it. **v1:** nobody (no client sends the command by name). **v2:** yes, `rules.update` in `agent.rule_list`.
- `harness_overlay_list` `overlays.expanded_install_cmd`: the same as it would run. **v1:** nobody (no client sends the command by name). **v2:** yes, `rules.runs_install` in `agent.rule_list`.
- `harness_overlay_list` `overlays.expanded_update_cmd`: the same as it would run. **v1:** nobody (no client sends the command by name). **v2:** yes, `rules.runs_update` in `agent.rule_list`.
- `harness_overlay_list` `overlays.created_ts`: when it was made. **v1:** nobody (no client sends the command by name). **v2:** yes, `rules.created` in `agent.rule_list`.
- `harness_overlay_list` `overlays.status_rules.match_text`: what to look for on the screen. **v1:** nobody (no client sends the command by name). **v2:** yes, `rules.status.pattern` in `agent.rule_list`.
- `harness_overlay_list` `overlays.status_rules.target_status`: what that means. **v1:** nobody (no client sends the command by name). **v2:** yes, `rules.status.means` in `agent.rule_list`.

### `harness_overlay_set` (3)

- `harness_overlay_set` `owner_kind`: whether the user or a plugin made it. **v1:** nobody (looked in `window/defaults/panels/settings/harnesses.js`). **v2:** yes, `rules.plugin` in `agent.rule_set`.
- `harness_overlay_set` `status_rules.match_text`: what to look for on the screen. **v1:** nobody (looked in `window/defaults/panels/settings/harnesses.js`). **v2:** yes, `rules.status.pattern` in `agent.rule_set`.
- `harness_overlay_set` `status_rules.target_status`: what that means. **v1:** nobody (looked in `window/defaults/panels/settings/harnesses.js`). **v2:** yes, `rules.status.means` in `agent.rule_set`.

### `harness_overlay_approve` (13)

- `harness_overlay_approve` `owner_kind`: whether the user or a plugin made it. **v1:** nobody (looked in `window/defaults/panels/settings/harnesses.js`, `window/defaults/panels/atlas/inbox.js`). **v2:** yes, `agent.rule_list: rules.plugin`.
- `harness_overlay_approve` `mod_id`: which plugin. **v1:** nobody (looked in `window/defaults/panels/settings/harnesses.js`, `window/defaults/panels/atlas/inbox.js`). **v2:** yes, `agent.rule_list: rules.plugin`.
- `harness_overlay_approve` `harness`: the harness. **v1:** ≈ `window/defaults/panels/settings/harnesses.js:14`, `window/defaults/panels/settings/harnesses.js:19` …. **v2:** yes, `agent.rule_list: rules.harness`.
- `harness_overlay_approve` `row_id`: the rule's name at that plugin. **v1:** ≈ `window/defaults/panels/settings/harnesses.js:357`, `window/defaults/panels/settings/harnesses.js:362` …. **v2:** yes, `agent.rule_list: rules.rule`.
- `harness_overlay_approve` `min_version`: the oldest version that will do. **v1:** ≈ `window/defaults/panels/settings/harnesses.js:363`, `window/defaults/panels/settings/harnesses.js:367` …. **v2:** yes, `agent.rule_list: rules.min_version`.
- `harness_overlay_approve` `install_cmd`: the command that installs the harness. **v1:** ≈ `window/defaults/panels/settings/harnesses.js:364`, `window/defaults/panels/settings/harnesses.js:367` …. **v2:** yes, `agent.rule_list: rules.install`.
- `harness_overlay_approve` `update_cmd`: the command that updates it. **v1:** ≈ `window/defaults/panels/settings/harnesses.js:365`, `window/defaults/panels/settings/harnesses.js:367` …. **v2:** yes, `agent.rule_list: rules.update`.
- `harness_overlay_approve` `expanded_install_cmd`: the same as it would run. **v1:** nobody (looked in `window/defaults/panels/settings/harnesses.js`, `window/defaults/panels/atlas/inbox.js`). **v2:** yes, `agent.rule_list: rules.runs_install`.
- `harness_overlay_approve` `expanded_update_cmd`: the same as it would run. **v1:** nobody (looked in `window/defaults/panels/settings/harnesses.js`, `window/defaults/panels/atlas/inbox.js`). **v2:** yes, `agent.rule_list: rules.runs_update`.
- `harness_overlay_approve` `why`: why it is wanted. **v1:** ≈ `window/defaults/panels/settings/harnesses.js:241`, `window/defaults/panels/atlas/inbox.js:156`. **v2:** yes, `agent.rule_list: rules.why`.
- `harness_overlay_approve` `created_ts`: when it was made. **v1:** nobody (looked in `window/defaults/panels/settings/harnesses.js`, `window/defaults/panels/atlas/inbox.js`). **v2:** yes, `agent.rule_list: rules.created`.
- `harness_overlay_approve` `status_rules.match_text`: what to look for on the screen. **v1:** nobody (looked in `window/defaults/panels/settings/harnesses.js`, `window/defaults/panels/atlas/inbox.js`). **v2:** yes, `agent.rule_list: rules.status.pattern`.
- `harness_overlay_approve` `status_rules.target_status`: what that means. **v1:** nobody (looked in `window/defaults/panels/settings/harnesses.js`, `window/defaults/panels/atlas/inbox.js`). **v2:** yes, `agent.rule_list: rules.status.means`.

### `mod_panel_set` (3)

- `mod_panel_set` `mod_id`: `mod_id`. **v1:** nobody (looked in `src/js_sandbox/prelude.js`). **v2:** no. **→** not needed: only repeats what the caller sent.
- `mod_panel_set` `panel_id`: `panel_id`. **v1:** ≈ `src/js_sandbox/prelude.js:192`. **v2:** no. **→** not needed: only repeats what the caller sent.
- `mod_panel_set` `session_id`: `session_id`. **v1:** ≈ `src/js_sandbox/prelude.js:180`. **v2:** no. **→** not needed: only repeats what the caller sent.

### `mod_panel_action` (4)

- `mod_panel_action` `mod_id`: `mod_id`. **v1:** nobody (no client sends the command by name). **v2:** no. **→** not needed: only repeats what the caller sent.
- `mod_panel_action` `panel_id`: `panel_id`. **v1:** nobody (no client sends the command by name). **v2:** no. **→** not needed: only repeats what the caller sent.
- `mod_panel_action` `action_id`: `action_id`. **v1:** nobody (no client sends the command by name). **v2:** no. **→** not needed: only repeats what the caller sent.
- `mod_panel_action` `session_id`: `session_id`. **v1:** nobody (no client sends the command by name). **v2:** no. **→** not needed: only repeats what the caller sent.

### `bar.set` (3)

- `bar.set` `mod_id`: `mod_id`. **v1:** nobody (looked in `src/js_sandbox/prelude.js`). **v2:** no. **→** not needed: only repeats what the caller sent.
- `bar.set` `bar_id`: `bar_id`. **v1:** ≈ `src/js_sandbox/prelude.js:196`. **v2:** no. **→** not needed: only repeats what the caller sent.
- `bar.set` `session_id`: `session_id`. **v1:** ≈ `src/js_sandbox/prelude.js:180`. **v2:** no. **→** not needed: only repeats what the caller sent.

### `mod_style_set` (2)

- `mod_style_set` `mod_id`: `mod_id`. **v1:** nobody (looked in `src/js_sandbox/prelude.js`). **v2:** no. **→** not needed: only repeats what the caller sent.
- `mod_style_set` `target_kind`: `target_kind`. **v1:** ≈ `src/js_sandbox/prelude.js:200`. **v2:** no. **→** not needed: only repeats what the caller sent.

### `harness_capabilities` (13)

- `harness_capabilities` `ops`: the words for what can be done. **v1:** nobody (no client sends the command by name). **v2:** yes, `harnesses.can` in `agent.capabilities`.
- `harness_capabilities` `adapters.id`: the harness. **v1:** nobody (no client sends the command by name). **v2:** yes, `harnesses.harness` in `agent.capabilities`.
- `harness_capabilities` `adapters.name`: its name. **v1:** nobody (no client sends the command by name). **v2:** yes, `harnesses.name` in `agent.capabilities`.
- `harness_capabilities` `adapters.isolation_support`: whether it can be shut in. **v1:** nobody (no client sends the command by name). **v2:** yes, `harnesses.isolation` in `agent.capabilities`.
- `harness_capabilities` `adapters.isolation_note`: what to know about that. **v1:** nobody (no client sends the command by name). **v2:** yes, `harnesses.isolation_note` in `agent.capabilities`.
- `harness_capabilities` `adapters.builtin`: it comes with Deckhand. **v1:** nobody (no client sends the command by name). **v2:** no. **→** not needed: all five do; a harness of a plugin's own is no case in v2.
- `harness_capabilities` `adapters.terminals`: it runs in a terminal. **v1:** nobody (no client sends the command by name). **v2:** yes, `harnesses.terminals` in `agent.capabilities`.
- `harness_capabilities` `adapters.instruction_order`: which instruction files it reads, in order. **v1:** nobody (no client sends the command by name). **v2:** yes, `harnesses.instructions` in `agent.capabilities`.
- `harness_capabilities` `adapters.rows.kind`: skills, hooks, MCP servers…. **v1:** nobody (no client sends the command by name). **v2:** yes, `harnesses.library.kind` in `agent.capabilities`.
- `harness_capabilities` `adapters.rows.ops`: what Deckhand can do with them. **v1:** nobody (no client sends the command by name). **v2:** yes, `harnesses.library.can` in `agent.capabilities`.
- `harness_capabilities` `adapters.rows.apply`: when a change counts. **v1:** nobody (no client sends the command by name). **v2:** yes, `harnesses.library.applies` in `agent.capabilities`.
- `harness_capabilities` `adapters.rows.externally_managed`: something else manages them. **v1:** nobody (no client sends the command by name). **v2:** yes, `harnesses.library.managed_elsewhere` in `agent.capabilities`.
- `harness_capabilities` `adapters.rows.note`: what to know about them. **v1:** nobody (no client sends the command by name). **v2:** yes, `harnesses.library.note` in `agent.capabilities`.

### `catalog_list` (42)

- `catalog_list` `workspace`: the project it is about. **v1:** ≈ `window/defaults/panels/settings/main.js:303`, `window/defaults/panels/settings/main.js:308` …. **v2:** yes, `tools.project` in `library.tools`.
- `catalog_list` `harness`: the harness it is about. **v1:** ≈ `window/defaults/panels/settings/main.js:170`, `window/defaults/panels/settings/main.js:204` …. **v2:** no. **→** not needed: only repeats what the caller sent.
- `catalog_list` `digest`: v1's number for this state of the list. **v1:** nobody (looked in `window/defaults/panels/settings/main.js`). **v2:** no. **→** not needed: a view's own revision says that something changed.
- `catalog_list` `managed_only_default`: only tools Deckhand manages, everywhere. **v1:** nobody (looked in `window/defaults/panels/settings/main.js`). **v2:** yes, `managed_only.everywhere` in `library.tools`.
- `catalog_list` `managed_only_here`: the same for this project. **v1:** nobody (looked in `window/defaults/panels/settings/main.js`). **v2:** yes, `managed_only.here` in `library.tools`.
- `catalog_list` `managed_only_effective`: what it comes to. **v1:** nobody (looked in `window/defaults/panels/settings/main.js`). **v2:** yes, `managed_only.on` in `library.tools`.
- `catalog_list` `tab_observed`: what a running agent said it really has. **v1:** nobody (looked in `window/defaults/panels/settings/main.js`). **v2:** yes, `tools.state` in `library.tools`.
- `catalog_list` `tools.local`: the tool is the project's own. **v1:** nobody (looked in `window/defaults/panels/settings/main.js`). **v2:** yes, `tools.project` in `library.tools`.
- `catalog_list` `tools.resolution.id`: the tool. **v1:** ≈ `window/defaults/panels/settings/main.js:66`, `window/defaults/panels/settings/main.js:75` …. **v2:** yes, `tools.tool` in `library.tools`.
- `catalog_list` `tools.resolution.kind`: the tool's `kind`. **v1:** ≈ `window/defaults/panels/settings/main.js:67`, `window/defaults/panels/settings/main.js:79` …. **v2:** yes, `tools.kind` in `library.tools`.
- `catalog_list` `tools.resolution.on`: the tool's `on`. **v1:** ≈ `window/defaults/panels/settings/main.js:684`. **v2:** yes, `tools.on` in `library.tools`.
- `catalog_list` `tools.resolution.source`: which rule decided. **v1:** ≈ `window/defaults/panels/settings/main.js:684`. **v2:** yes, `tools.why` in `library.tools`.
- `catalog_list` `tools.resolution.reason`: the tool's `reason`. **v1:** nobody (looked in `window/defaults/panels/settings/main.js`). **v2:** yes, `tools.reason` in `library.tools`.
- `catalog_list` `tools.resolution.global`: what is chosen everywhere. **v1:** nobody (looked in `window/defaults/panels/settings/main.js`). **v2:** yes, `tools.everywhere` in `library.tools`.
- `catalog_list` `tools.resolution.workspace`: what is chosen in this project. **v1:** ≈ `window/defaults/panels/settings/main.js:303`, `window/defaults/panels/settings/main.js:308` …. **v2:** yes, `tools.here` in `library.tools`.
- `catalog_list` `tools.resolution.origin`: the tool's `origin`. **v1:** ≈ `window/defaults/panels/settings/main.js:158`, `window/defaults/panels/settings/main.js:965`. **v2:** yes, `tools.origin` in `library.tools`.
- `catalog_list` `tools.resolution.runtime`: what an agent has of it now. **v1:** nobody (looked in `window/defaults/panels/settings/main.js`). **v2:** yes, `tools.state` in `library.tools`.
- `catalog_list` `tools.resolution.apply`: when a change counts. **v1:** ≈ `window/defaults/panels/settings/main.js:103`. **v2:** yes, `tools.applies` in `library.tools`.
- `catalog_list` `tools.resolution.next_action`: what to do about it. **v1:** nobody (looked in `window/defaults/panels/settings/main.js`). **v2:** yes, `tools.next_step` in `library.tools`.
- `catalog_list` `tools.resolution.steps.step`: each rule that was asked. **v1:** nobody (looked in `window/defaults/panels/settings/main.js`). **v2:** yes, `tools.steps.step` in `library.tools`.
- `catalog_list` `tools.resolution.steps.outcome`: each rule that was asked. **v1:** nobody (looked in `window/defaults/panels/settings/main.js`). **v2:** yes, `tools.steps.outcome` in `library.tools`.
- `catalog_list` `trace.id`: the tool that is explained. **v1:** ≈ `window/defaults/panels/settings/main.js:66`, `window/defaults/panels/settings/main.js:75` …. **v2:** yes, `trace.tool` in `library.tools`.
- `catalog_list` `trace.in.workspace`: a project. **v1:** ≈ `window/defaults/panels/settings/main.js:303`, `window/defaults/panels/settings/main.js:308` …. **v2:** yes, `trace.project` in `library.tools`.
- `catalog_list` `trace.in.resolution.id`: the tool. **v1:** ≈ `window/defaults/panels/settings/main.js:66`, `window/defaults/panels/settings/main.js:75` …. **v2:** yes, `trace.tool` in `library.tools`.
- `catalog_list` `trace.in.resolution.kind`: the tool's `kind` there. **v1:** ≈ `window/defaults/panels/settings/main.js:67`, `window/defaults/panels/settings/main.js:79` …. **v2:** yes, `tools.name` in `library.tools`. **→** `library.tools` for that project says it.
- `catalog_list` `trace.in.resolution.on`: the tool's `on` there. **v1:** ≈ `window/defaults/panels/settings/main.js:684`. **v2:** yes, `trace.on` in `library.tools`.
- `catalog_list` `trace.in.resolution.source`: which rule decided there. **v1:** ≈ `window/defaults/panels/settings/main.js:684`. **v2:** yes, `trace.why` in `library.tools`.
- `catalog_list` `trace.in.resolution.reason`: the tool's `reason` there. **v1:** nobody (looked in `window/defaults/panels/settings/main.js`). **v2:** yes, `trace.reason` in `library.tools`.
- `catalog_list` `trace.in.resolution.global`: the tool's `global` there. **v1:** nobody (looked in `window/defaults/panels/settings/main.js`). **v2:** yes, `tools.name` in `library.tools`. **→** `library.tools` for that project says it.
- `catalog_list` `trace.in.resolution.workspace`: the tool's `workspace` there. **v1:** ≈ `window/defaults/panels/settings/main.js:303`, `window/defaults/panels/settings/main.js:308` …. **v2:** yes, `tools.name` in `library.tools`. **→** `library.tools` for that project says it.
- `catalog_list` `trace.in.resolution.origin`: the tool's `origin` there. **v1:** ≈ `window/defaults/panels/settings/main.js:158`, `window/defaults/panels/settings/main.js:965`. **v2:** yes, `tools.name` in `library.tools`. **→** `library.tools` for that project says it.
- `catalog_list` `trace.in.resolution.runtime`: the tool's `runtime` there. **v1:** nobody (looked in `window/defaults/panels/settings/main.js`). **v2:** yes, `tools.name` in `library.tools`. **→** `library.tools` for that project says it.
- `catalog_list` `trace.in.resolution.apply`: the tool's `apply` there. **v1:** ≈ `window/defaults/panels/settings/main.js:103`. **v2:** yes, `tools.name` in `library.tools`. **→** `library.tools` for that project says it.
- `catalog_list` `trace.in.resolution.next_action`: the tool's `next_action` there. **v1:** nobody (looked in `window/defaults/panels/settings/main.js`). **v2:** yes, `tools.name` in `library.tools`. **→** `library.tools` for that project says it.
- `catalog_list` `trace.in.resolution.steps.step`: each rule that was asked there. **v1:** nobody (looked in `window/defaults/panels/settings/main.js`). **v2:** yes, `tools.steps.step` in `library.tools`. **→** `library.tools` for that project says it.
- `catalog_list` `trace.in.resolution.steps.outcome`: each rule that was asked there. **v1:** nobody (looked in `window/defaults/panels/settings/main.js`). **v2:** yes, `tools.steps.outcome` in `library.tools`. **→** `library.tools` for that project says it.
- `catalog_list` `compare.workspaces`: the projects that were compared. **v1:** ≈ `window/defaults/panels/settings/main.js:115`, `window/defaults/panels/settings/main.js:147` …. **v2:** yes, `compare.project` in `library.tools`.
- `catalog_list` `compare.tools.id`: a tool. **v1:** ≈ `window/defaults/panels/settings/main.js:66`, `window/defaults/panels/settings/main.js:75` …. **v2:** yes, `compare.tool` in `library.tools`.
- `catalog_list` `compare.tools.in.on`: whether it is on in one project. **v1:** ≈ `window/defaults/panels/settings/main.js:684`. **v2:** yes, `compare.on` in `library.tools`.
- `catalog_list` `compare.tools.in.source`: which rule decided there. **v1:** ≈ `window/defaults/panels/settings/main.js:684`. **v2:** yes, `compare.why` in `library.tools`.
- `catalog_list` `compare.tools.global_on`: whether it is on everywhere. **v1:** nobody (looked in `window/defaults/panels/settings/main.js`). **v2:** yes, `compare.on` in `library.tools`. **→** The row without a project.
- `catalog_list` `compare.tools.differs`: the projects don't agree. **v1:** nobody (looked in `window/defaults/panels/settings/main.js`). **v2:** no. **→** not needed: a client sees it from the rows.

### `catalog_set_activation` (7)

- `catalog_set_activation` `resolution.id`: the tool. **v1:** nobody (no client sends the command by name). **v2:** yes, `library.tools: tools.tool`.
- `catalog_set_activation` `resolution.source`: which rule decides now. **v1:** nobody (no client sends the command by name). **v2:** yes, `library.tools: tools.why`.
- `catalog_set_activation` `resolution.global`: what is chosen everywhere. **v1:** nobody (no client sends the command by name). **v2:** yes, `library.tools: tools.everywhere`.
- `catalog_set_activation` `resolution.workspace`: what is chosen in the project. **v1:** nobody (no client sends the command by name). **v2:** yes, `library.tools: tools.here`.
- `catalog_set_activation` `resolution.runtime`: what an agent has of it now. **v1:** nobody (no client sends the command by name). **v2:** yes, `library.tools: tools.state`.
- `catalog_set_activation` `resolution.apply`: when the change counts. **v1:** nobody (no client sends the command by name). **v2:** yes, `library.tools: tools.applies`.
- `catalog_set_activation` `resolution.next_action`: what to do about it. **v1:** nobody (no client sends the command by name). **v2:** yes, `library.tools: tools.next_step`.

### `catalog_set_activations` (14)

- `catalog_set_activations` `workspace`: the project. **v1:** nobody (looked in `window/defaults/panels/settings/library.js`). **v2:** no. **→** not needed: only repeats what the caller sent.
- `catalog_set_activations` `resolution.id`: the tool. **v1:** ≈ `window/defaults/panels/settings/library.js:29`, `window/defaults/panels/settings/library.js:39` …. **v2:** yes, `library.tools: tools.tool`.
- `catalog_set_activations` `resolution.kind`: how the tool is now: its `kind`. **v1:** ≈ `window/defaults/panels/settings/library.js:40`, `window/defaults/panels/settings/library.js:58` …. **v2:** yes, `library.tools: tools.kind`.
- `catalog_set_activations` `resolution.on`: how the tool is now: its `on`. **v1:** ≈ `window/defaults/panels/settings/library.js:60`, `window/defaults/panels/settings/library.js:62` …. **v2:** yes, `library.tools: tools.on`.
- `catalog_set_activations` `resolution.source`: which rule decides now. **v1:** ≈ `window/defaults/panels/settings/library.js:50`, `window/defaults/panels/settings/library.js:55` …. **v2:** yes, `library.tools: tools.why`.
- `catalog_set_activations` `resolution.reason`: how the tool is now: its `reason`. **v1:** ≈ `window/defaults/panels/settings/library.js:285`, `window/defaults/panels/settings/library.js:303` …. **v2:** yes, `library.tools: tools.reason`.
- `catalog_set_activations` `resolution.global`: what is chosen everywhere. **v1:** ≈ `window/defaults/panels/settings/library.js:285`. **v2:** yes, `library.tools: tools.everywhere`.
- `catalog_set_activations` `resolution.workspace`: what is chosen in the project. **v1:** nobody (looked in `window/defaults/panels/settings/library.js`). **v2:** yes, `library.tools: tools.here`.
- `catalog_set_activations` `resolution.origin`: how the tool is now: its `origin`. **v1:** ≈ `window/defaults/panels/settings/library.js:147`, `window/defaults/panels/settings/library.js:166` …. **v2:** yes, `library.tools: tools.origin`.
- `catalog_set_activations` `resolution.runtime`: what an agent has of it now. **v1:** ≈ `window/defaults/panels/settings/library.js:415`. **v2:** yes, `library.tools: tools.state`.
- `catalog_set_activations` `resolution.apply`: when the change counts. **v1:** nobody (looked in `window/defaults/panels/settings/library.js`). **v2:** yes, `library.tools: tools.applies`.
- `catalog_set_activations` `resolution.next_action`: what to do about it. **v1:** ≈ `window/defaults/panels/settings/library.js:328`. **v2:** yes, `library.tools: tools.next_step`.
- `catalog_set_activations` `resolution.steps.step`: each rule that was asked. **v1:** nobody (looked in `window/defaults/panels/settings/library.js`). **v2:** yes, `library.tools: tools.steps.step`.
- `catalog_set_activations` `resolution.steps.outcome`: each rule that was asked. **v1:** nobody (looked in `window/defaults/panels/settings/library.js`). **v2:** yes, `library.tools: tools.steps.outcome`.

### `prompt_create` (1)

- `prompt_create` `doc_id`: the prompt as an open document. **v1:** nobody (looked in `window/defaults/panels/settings/tools.js`). **v2:** yes, `path` in `library.prompt_create`. **→** `file.open` with the path opens it.

### `instruction_plan` (16)

- `instruction_plan` `workspace`: the project it is about. **v1:** ≈ `window/defaults/panels/settings/instructions.js:166`, `window/defaults/panels/settings/instructions.js:169` …. **v2:** no. **→** not needed: only repeats what the caller sent.
- `instruction_plan` `plans.apply`: when a change counts. **v1:** ≈ `window/defaults/panels/settings/instructions.js:46`, `window/defaults/panels/settings/instructions.js:48` …. **v2:** yes, `plans.applies` in `library.instruction_plan`.
- `instruction_plan` `plans.layers.digest`: a layer's hash. **v1:** ≈ `window/defaults/panels/settings/instructions.js:71`, `window/defaults/panels/settings/instructions.js:83`. **v2:** yes, `plans.layers.hash` in `library.instruction_plan`.
- `instruction_plan` `plans.managed_text`: the text Deckhand would write. **v1:** ≈ `window/defaults/panels/settings/instructions.js:51`, `window/defaults/panels/settings/instructions.js:89`. **v2:** yes, `plans.text` in `library.instruction_plan`.
- `instruction_plan` `plans.managed_digest`: its hash. **v1:** nobody (looked in `window/defaults/panels/settings/instructions.js`, `window/defaults/panels/settings/main.js`). **v2:** yes, `plans.digest` in `library.instruction_plan`.
- `instruction_plan` `plans.destination`: where it would be written. **v1:** nobody (looked in `window/defaults/panels/settings/instructions.js`, `window/defaults/panels/settings/main.js`). **v2:** yes, `plans.to` in `library.instruction_plan`.
- `instruction_plan` `plans.evidence.status`: whether what was written is still right. **v1:** ≈ `window/defaults/panels/settings/instructions.js:49`, `window/defaults/panels/settings/instructions.js:91` …. **v2:** yes, `plans.stale` in `library.instruction_plan`.
- `instruction_plan` `plans.evidence.reason`: why not. **v1:** ≈ `window/defaults/panels/settings/instructions.js:87`, `window/defaults/panels/settings/instructions.js:177`. **v2:** yes, `plans.stale` in `library.instruction_plan`.
- `instruction_plan` `plans.evidence.change_id`: the change that wrote it. **v1:** ≈ `window/defaults/panels/settings/instructions.js:82`, `window/defaults/panels/settings/instructions.js:92` …. **v2:** yes, `plans.change` in `library.instruction_plan`.
- `instruction_plan` `plans.evidence.applied`: when it was written. **v1:** nobody (looked in `window/defaults/panels/settings/instructions.js`, `window/defaults/panels/settings/main.js`). **v2:** yes, `plans.written` in `library.instruction_plan`.
- `instruction_plan` `targets.harness`: a harness that was written for. **v1:** ≈ `window/defaults/panels/settings/instructions.js:46`, `window/defaults/panels/settings/instructions.js:48` …. **v2:** yes, `plans.harness` in `library.instruction_plan`.
- `instruction_plan` `targets.destination`: where. **v1:** nobody (looked in `window/defaults/panels/settings/instructions.js`, `window/defaults/panels/settings/main.js`). **v2:** yes, `plans.to` in `library.instruction_plan`.
- `instruction_plan` `targets.status`: whether it worked. **v1:** ≈ `window/defaults/panels/settings/instructions.js:49`, `window/defaults/panels/settings/instructions.js:91` …. **v2:** yes, `plans.up_to_date` in `library.instruction_plan`.
- `instruction_plan` `targets.error`: why not. **v1:** ≈ `window/defaults/panels/settings/instructions.js:50`, `window/defaults/panels/settings/main.js:472` …. **v2:** yes, `plans.failed` in `library.instruction_plan`.
- `instruction_plan` `targets.change_id`: the change. **v1:** ≈ `window/defaults/panels/settings/instructions.js:82`, `window/defaults/panels/settings/instructions.js:92` …. **v2:** yes, `plans.change` in `library.instruction_plan`.
- `instruction_plan` `partial`: some were written and some not. **v1:** nobody (looked in `window/defaults/panels/settings/instructions.js`, `window/defaults/panels/settings/main.js`). **v2:** yes, `plans.failed` in `library.instruction_plan`. **→** At least one plan has it.

### `setup_template_save` (5)

- `setup_template_save` `previews.project_id`: a project that would change. **v1:** ≈ `window/defaults/panels/settings/setups.js:39`, `window/defaults/panels/settings/setups.js:45` …. **v2:** yes, `projects.project` in `library.template_save`.
- `setup_template_save` `previews.mode`: whether it follows the template or gets a copy once. **v1:** ≈ `window/defaults/panels/settings/setups.js:14`, `window/defaults/panels/settings/setups.js:45` …. **v2:** no. **→** not needed: only repeats what the caller sent.
- `setup_template_save` `previews.rev`: the template's version. **v1:** ≈ `window/defaults/panels/settings/setups.js:44`, `window/defaults/panels/settings/setups.js:63` …. **v2:** yes, `rev` in `library.template_save`.
- `setup_template_save` `previews.items.id`: a tool the template sets. **v1:** `window/defaults/panels/settings/setups.js:34`. **v2:** yes, `projects.applied` in `library.template_save`.
- `setup_template_save` `previews.items.status`: whether that works there. **v1:** `window/defaults/panels/settings/setups.js:34`. **v2:** yes, `projects.blocked` in `library.template_save`. **→** Or `overridden`.

### `setup_template_apply` (5)

- `setup_template_apply` `preview.project_id`: the project. **v1:** ≈ `window/defaults/panels/settings/setups.js:39`, `window/defaults/panels/settings/setups.js:45` …. **v2:** yes, `projects.project` in `library.template_apply`.
- `setup_template_apply` `preview.mode`: whether it follows the template or gets a copy once. **v1:** ≈ `window/defaults/panels/settings/setups.js:14`, `window/defaults/panels/settings/setups.js:45` …. **v2:** no. **→** not needed: only repeats what the caller sent.
- `setup_template_apply` `preview.rev`: the template's version. **v1:** ≈ `window/defaults/panels/settings/setups.js:44`, `window/defaults/panels/settings/setups.js:63` …. **v2:** yes, `rev` in `library.template_apply`.
- `setup_template_apply` `preview.items.id`: a tool the template sets. **v1:** `window/defaults/panels/settings/setups.js:34`. **v2:** yes, `projects.applied` in `library.template_apply`.
- `setup_template_apply` `preview.items.status`: whether that works there. **v1:** `window/defaults/panels/settings/setups.js:34`. **v2:** yes, `projects.blocked` in `library.template_apply`. **→** Or `overridden`.

### `setup_template_sync` (5)

- `setup_template_sync` `previews.project_id`: a project that would change. **v1:** ≈ `window/defaults/panels/settings/setups.js:39`, `window/defaults/panels/settings/setups.js:45` …. **v2:** yes, `projects.project` in `library.template_sync`.
- `setup_template_sync` `previews.mode`: whether it follows the template or gets a copy once. **v1:** ≈ `window/defaults/panels/settings/setups.js:14`, `window/defaults/panels/settings/setups.js:45` …. **v2:** no. **→** not needed: only repeats what the caller sent.
- `setup_template_sync` `previews.rev`: the template's version. **v1:** ≈ `window/defaults/panels/settings/setups.js:44`, `window/defaults/panels/settings/setups.js:63` …. **v2:** yes, `rev` in `library.template_sync`.
- `setup_template_sync` `previews.items.id`: a tool the template sets. **v1:** `window/defaults/panels/settings/setups.js:34`. **v2:** yes, `projects.applied` in `library.template_sync`.
- `setup_template_sync` `previews.items.status`: whether that works there. **v1:** `window/defaults/panels/settings/setups.js:34`. **v2:** yes, `projects.blocked` in `library.template_sync`. **→** Or `overridden`.

### `setup_template_unlink` (1)

- `setup_template_unlink` `template_id`: the template. **v1:** ≈ `window/defaults/panels/settings/setups.js:39`, `window/defaults/panels/settings/setups.js:45` …. **v2:** no. **→** not needed: only what the project had; `library.template_sync` with `preview` lists who follows it.

### `dry_dock_create` (13)

- `dry_dock_create` `dock.id`: the dock. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:141`, `window/defaults/panels/dry_dock/main.js:216` …. **v2:** yes, `dock` in `dock.create`.
- `dry_dock_create` `dock.name`: its name. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:116`, `window/defaults/panels/dry_dock/main.js:120` …. **v2:** yes, `dock.list: docks.name`.
- `dry_dock_create` `dock.workspace_id`: its project. **v1:** nobody (looked in `window/defaults/panels/dry_dock/main.js`). **v2:** yes, `project` in `dock.create`.
- `dry_dock_create` `dock.recipe_id`: the recipe it was made from. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:220`. **v2:** yes, `dock.list: docks.recipe`.
- `dry_dock_create` `dock.created_at`: when it was made. **v1:** nobody (looked in `window/defaults/panels/dry_dock/main.js`). **v2:** yes, `dock.list: docks.created`.
- `dry_dock_create` `dock.last_opened_at`: when it was opened last. **v1:** nobody (looked in `window/defaults/panels/dry_dock/main.js`). **v2:** yes, `dock.list: docks.opened`.
- `dry_dock_create` `dock.resources.alias`: what is in it: its `alias`. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:38`, `window/defaults/panels/dry_dock/main.js:42` …. **v2:** yes, `dock.list: docks.resources.resource.alias`.
- `dry_dock_create` `dock.resources.method`: what is in it: its `method`. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:38`, `window/defaults/panels/dry_dock/main.js:59` …. **v2:** yes, `dock.list: docks.resources.resource.method`.
- `dry_dock_create` `dock.resources.branch`: what is in it: its `branch`. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:38`, `window/defaults/panels/dry_dock/main.js:59` …. **v2:** yes, `dock.list: docks.resources.resource.branch`.
- `dry_dock_create` `dock.resources.live_write`: an edit in the dock changes the original. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:317`, `window/defaults/panels/dry_dock/main.js:339`. **v2:** yes, `dock.list: docks.resources.live`.
- `dry_dock_create` `dock.resources.live_write_warning`: the warning about that. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:339`. **v2:** yes, `dock.list: docks.resources.warning`.
- `dry_dock_create` `dock.resources.source_path`: where the original is. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:59`, `window/defaults/panels/dry_dock/main.js:384` …. **v2:** yes, `dock.list: docks.resources.resource.source`.
- `dry_dock_create` `dock.resources.mount_path`: where it is in the dock. **v1:** nobody (looked in `window/defaults/panels/dry_dock/main.js`). **v2:** yes, `dock.list: docks.resources.at`.

### `dry_dock_list` (2)

- `dry_dock_list` `recipes.resources.live_write`: an edit in the dock would change the original. **v1:** nobody (no client sends the command by name). **v2:** yes, `recipes.resources.method` in `dock.list`. **→** It follows from the way it is put in.
- `dry_dock_list` `recipes.resources.source_path`: where the original is. **v1:** nobody (no client sends the command by name). **v2:** yes, `recipes.resources.source` in `dock.list`.

### `dry_dock_add_resource` (13)

- `dry_dock_add_resource` `dock.id`: the dock. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:141`, `window/defaults/panels/dry_dock/main.js:216` …. **v2:** yes, `dock` in `dock.add_resource`.
- `dry_dock_add_resource` `dock.name`: its name. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:116`, `window/defaults/panels/dry_dock/main.js:120` …. **v2:** yes, `dock.list: docks.name`.
- `dry_dock_add_resource` `dock.workspace_id`: its project. **v1:** nobody (looked in `window/defaults/panels/dry_dock/main.js`). **v2:** yes, `project` in `dock.add_resource`.
- `dry_dock_add_resource` `dock.recipe_id`: the recipe it was made from. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:220`. **v2:** yes, `dock.list: docks.recipe`.
- `dry_dock_add_resource` `dock.created_at`: when it was made. **v1:** nobody (looked in `window/defaults/panels/dry_dock/main.js`). **v2:** yes, `dock.list: docks.created`.
- `dry_dock_add_resource` `dock.last_opened_at`: when it was opened last. **v1:** nobody (looked in `window/defaults/panels/dry_dock/main.js`). **v2:** yes, `dock.list: docks.opened`.
- `dry_dock_add_resource` `dock.resources.alias`: what is in it: its `alias`. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:38`, `window/defaults/panels/dry_dock/main.js:42` …. **v2:** yes, `dock.list: docks.resources.resource.alias`.
- `dry_dock_add_resource` `dock.resources.method`: what is in it: its `method`. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:38`, `window/defaults/panels/dry_dock/main.js:59` …. **v2:** yes, `dock.list: docks.resources.resource.method`.
- `dry_dock_add_resource` `dock.resources.branch`: what is in it: its `branch`. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:38`, `window/defaults/panels/dry_dock/main.js:59` …. **v2:** yes, `dock.list: docks.resources.resource.branch`.
- `dry_dock_add_resource` `dock.resources.live_write`: an edit in the dock changes the original. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:317`, `window/defaults/panels/dry_dock/main.js:339`. **v2:** yes, `dock.list: docks.resources.live`.
- `dry_dock_add_resource` `dock.resources.live_write_warning`: the warning about that. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:339`. **v2:** yes, `dock.list: docks.resources.warning`.
- `dry_dock_add_resource` `dock.resources.source_path`: where the original is. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:59`, `window/defaults/panels/dry_dock/main.js:384` …. **v2:** yes, `dock.list: docks.resources.resource.source`.
- `dry_dock_add_resource` `dock.resources.mount_path`: where it is in the dock. **v1:** nobody (looked in `window/defaults/panels/dry_dock/main.js`). **v2:** yes, `dock.list: docks.resources.at`.

### `dry_dock_remove_resource` (13)

- `dry_dock_remove_resource` `dock.id`: the dock. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:141`, `window/defaults/panels/dry_dock/main.js:216` …. **v2:** yes, `dock` in `dock.remove_resource`.
- `dry_dock_remove_resource` `dock.name`: its name. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:116`, `window/defaults/panels/dry_dock/main.js:120` …. **v2:** yes, `dock.list: docks.name`.
- `dry_dock_remove_resource` `dock.workspace_id`: its project. **v1:** nobody (looked in `window/defaults/panels/dry_dock/main.js`). **v2:** yes, `project` in `dock.remove_resource`.
- `dry_dock_remove_resource` `dock.recipe_id`: the recipe it was made from. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:220`. **v2:** yes, `dock.list: docks.recipe`.
- `dry_dock_remove_resource` `dock.created_at`: when it was made. **v1:** nobody (looked in `window/defaults/panels/dry_dock/main.js`). **v2:** yes, `dock.list: docks.created`.
- `dry_dock_remove_resource` `dock.last_opened_at`: when it was opened last. **v1:** nobody (looked in `window/defaults/panels/dry_dock/main.js`). **v2:** yes, `dock.list: docks.opened`.
- `dry_dock_remove_resource` `dock.resources.alias`: what is in it: its `alias`. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:38`, `window/defaults/panels/dry_dock/main.js:42` …. **v2:** yes, `dock.list: docks.resources.resource.alias`.
- `dry_dock_remove_resource` `dock.resources.method`: what is in it: its `method`. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:38`, `window/defaults/panels/dry_dock/main.js:59` …. **v2:** yes, `dock.list: docks.resources.resource.method`.
- `dry_dock_remove_resource` `dock.resources.branch`: what is in it: its `branch`. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:38`, `window/defaults/panels/dry_dock/main.js:59` …. **v2:** yes, `dock.list: docks.resources.resource.branch`.
- `dry_dock_remove_resource` `dock.resources.live_write`: an edit in the dock changes the original. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:317`, `window/defaults/panels/dry_dock/main.js:339`. **v2:** yes, `dock.list: docks.resources.live`.
- `dry_dock_remove_resource` `dock.resources.live_write_warning`: the warning about that. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:339`. **v2:** yes, `dock.list: docks.resources.warning`.
- `dry_dock_remove_resource` `dock.resources.source_path`: where the original is. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:59`, `window/defaults/panels/dry_dock/main.js:384` …. **v2:** yes, `dock.list: docks.resources.resource.source`.
- `dry_dock_remove_resource` `dock.resources.mount_path`: where it is in the dock. **v1:** nobody (looked in `window/defaults/panels/dry_dock/main.js`). **v2:** yes, `dock.list: docks.resources.at`.

### `dry_dock_recipe_save` (9)

- `dry_dock_recipe_save` `recipe.id`: the recipe. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:141`, `window/defaults/panels/dry_dock/main.js:216` …. **v2:** yes, `recipe` in `dock.recipe_save`.
- `dry_dock_recipe_save` `recipe.name`: its `name`. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:116`, `window/defaults/panels/dry_dock/main.js:120` …. **v2:** yes, `dock.list: recipes.name`.
- `dry_dock_recipe_save` `recipe.description`: its `description`. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:117`, `window/defaults/panels/dry_dock/main.js:120` …. **v2:** yes, `dock.list: recipes.description`.
- `dry_dock_recipe_save` `recipe.tool_overrides`: the tools it sets. **v1:** nobody (looked in `window/defaults/panels/dry_dock/main.js`). **v2:** yes, `dock.list: recipes.tools`.
- `dry_dock_recipe_save` `recipe.resources.alias`: what it puts in: its `alias`. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:38`, `window/defaults/panels/dry_dock/main.js:42` …. **v2:** yes, `dock.list: recipes.resources.alias`.
- `dry_dock_recipe_save` `recipe.resources.method`: what it puts in: its `method`. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:38`, `window/defaults/panels/dry_dock/main.js:59` …. **v2:** yes, `dock.list: recipes.resources.method`.
- `dry_dock_recipe_save` `recipe.resources.branch`: what it puts in: its `branch`. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:38`, `window/defaults/panels/dry_dock/main.js:59` …. **v2:** yes, `dock.list: recipes.resources.branch`.
- `dry_dock_recipe_save` `recipe.resources.live_write`: an edit in the dock would change the original. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:317`, `window/defaults/panels/dry_dock/main.js:339`. **v2:** yes, `dock.list: recipes.resources.method`. **→** It follows from the way it is put in.
- `dry_dock_recipe_save` `recipe.resources.source_path`: where the original is. **v1:** ≈ `window/defaults/panels/dry_dock/main.js:59`, `window/defaults/panels/dry_dock/main.js:384` …. **v2:** yes, `dock.list: recipes.resources.source`.

### `grant_create` (1)

- `grant_create` `created_id`: the grant. **v1:** nobody (looked in `window/defaults/panels/settings/safety.js`). **v2:** yes, `grant` in `grant.create`.

### `grant_pause` (2)

- `grant_pause` `id`: the grant. **v1:** ≈ `window/defaults/panels/settings/safety.js:117`, `window/defaults/panels/settings/safety.js:118` …. **v2:** no. **→** not needed: only repeats what the caller sent.
- `grant_pause` `changed`: whether it wasn't paused already. **v1:** nobody (looked in `window/defaults/panels/settings/safety.js`). **v2:** no. **→** not needed: the end is the same: it is paused.

### `grant_resume` (2)

- `grant_resume` `id`: the grant. **v1:** ≈ `window/defaults/panels/settings/safety.js:117`, `window/defaults/panels/settings/safety.js:118` …. **v2:** no. **→** not needed: only repeats what the caller sent.
- `grant_resume` `changed`: whether it was paused. **v1:** nobody (looked in `window/defaults/panels/settings/safety.js`). **v2:** no. **→** not needed: the end is the same: it runs.

### `grant_narrow` (2)

- `grant_narrow` `id`: the grant. **v1:** ≈ `window/defaults/panels/settings/safety.js:117`, `window/defaults/panels/settings/safety.js:118` …. **v2:** no. **→** not needed: only repeats what the caller sent.
- `grant_narrow` `changed`: whether something was taken away. **v1:** nobody (looked in `window/defaults/panels/settings/safety.js`). **v2:** no. **→** not needed: the end is the same: it reaches no further than asked.

### `peer_send` (2)

- `peer_send` `ask_id`: the question an answer is waited for under. **v1:** ≈ `integrations/pi/lib/peer-mail.ts:123`, `integrations/pi/lib/peer-mail.ts:134` …. **v2:** yes, `mail` in `agent.send`.
- `peer_send` `expires_in_s`: how long an answer is waited for. **v1:** ≈ `integrations/pi/lib/peer-mail.ts:238`, `integrations/pi/lib/peer-mail.ts:284` …. **v2:** yes, `expires` in `agent.send`.

### `*` (7)

- `*` `error`: why it was refused, in words. **v1:** every client. **v2:** yes, `Refusal: message`.
- `*` `pending`: the answer comes later. **v1:** every client. **v2:** yes, `Pending`. **→** `Said::Pending` in message.rs.
- `*` `needs_confirmation.token`: what the yes is sent with. **v1:** every client. **v2:** yes, `NeedsConfirmation: token`.
- `*` `needs_confirmation.summary`: what the user is asked. **v1:** every client. **v2:** yes, `NeedsConfirmation: summary`.
- `*` `needs_confirmation.by`: who asked for it. **v1:** every client. **v2:** yes, `view.confirmations: by`.
- `*` `needs_confirmation.id`: the question. **v1:** every client. **v2:** yes, `NeedsConfirmation: ask`.
- `*` `machine`: the machine that answered; its text is somebody else's. **v1:** `integrations/pi/lib/state.ts:120`. **v2:** no. **→** not needed: v2 knows it from the id in the command, and the surface marks what comes from others as data, always.
