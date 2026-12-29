# The UI API

How Deckhand's window is made of files you can change: themes, shortcuts, the layout, and panels
written in JavaScript. Also what a mod's pane may do, and what stays protected.

The short version for a coding agent is [`window/defaults/AGENTS.md`](../window/defaults/AGENTS.md);
Deckhand writes a copy of it into your own `ui` folder at every launch, with the types of
everything a panel can import (`*.d.ts`). Those types are generated from the runtime and are the
reference for each function and control. This page explains the parts and documents the state.

There is no compatibility promise before 1.0.

## Where the files are

| Folder | Whose | Trust |
| --- | --- | --- |
| `Deckhand.app/Contents/Resources/window/defaults/` (`window/defaults/` in the repository) | Deckhand's | bundled |
| `<data dir>/ui/` | yours | user: as the window's own, reloaded when you save |
| `<data dir>/mods/<id>/ui/` | a mod's | mod: only the bytes you approved, never the file on disk |

The data dir is `~/Library/Application Support/Deckhand`. Both `defaults/` and your `ui/` hold:

| File | What it is |
| --- | --- |
| `themes/<name>.json` | a look: its colours, dark and light. Settings offers `deckhand`, `standard`, `warm` and `ghostty`: yours replaces the one it is named after |
| `keys.json`, `keys-macos.json`, `keys-linux.json`, `keys-windows.json` | shortcuts, by action id |
| `layouts/main.json` | where the slots are |
| `panels/<name>/panel.json`, `panels/<name>/main.js` | a panel: its slot, and its script |
| `lib/*.js` | modules your panels share |

Your file wins over Deckhand's of the same name. Delete it to have Deckhand's back.

## When a file is wrong

The window keeps what it had and says why in `<name>.error` beside the file (`keys.error`,
`layouts/main.error`, `themes/mine.error`, `panels/notes.error`). The file goes when the next save
loads. Two commands check without a window in the way:

- `deckhand check` reads every file, Deckhand's and yours, and says what is wrong.
- `deckhand shot [--panel NAME] [--theme T] [--mode dark|light] [--size WxH] OUT.png` draws the
  window to a picture, without Screen Recording permission.

**Ctrl-Alt-Shift-Escape** (or **Help › Emergency UI Reset**) goes back to the shipped layout and
shortcuts until the next save. No file can take that key.

## Themes

Copy a shipped theme (`window/defaults/themes/*.json`): every value has to be there but `area`. `name` is the
file's name without `.json`. `dark` and `light` have the same
colours each, as `#rrggbb` or `#rrggbbaa`. A theme with a value missing or
wrong is refused. `area` is how Atlas and the Dry Docks are told from the rest: for `atlas` and
`dock` each, an `accent`, the `band` of a header, what is `selected`, and a `line`. Without it they
are in the theme's own accent. Keep text readable on `bg.base`, `bg.panel` and `bg.elevated`: that is not checked
for you. The browser client and the terminals' colours come from
the same files (`web/tools/theme.mjs`, `tools/theme-sync.py`).

## Shortcuts

An action's id and its shortcut, `null` for none:

```json
{ "palette": "cmd-k", "new_shell_tab": "shift-cmd-t", "usage_page": null }
```

Name only what you change. A shortcut needs `cmd`, `ctrl` or `alt`, or is a function key. Giving one
to an action takes it from the action that had it. The Edit and Window menus' own (`cmd-c`, `cmd-z`,
`cmd-m`, …) cannot be taken. The ids are `ActionId` in `deckhand.d.ts`.

## Layouts

A tree of `row`, `column` and `slot`. The slots are `sidebar`, `work`, `inspector`, `ide`,
`overlays`, `status_bar`, `update_bar` and `kit_gallery`, each at most once. `grow` takes the space
that is left; `size` is a number of pixels or a field that has it; `when` names a field of the state
that must be true (`!` before it turns that around). With `collapsed_size` too, the slot stays that wide
while the field is not true, and its panel draws what fits (the shipped sidebar: 48 pixels while
`desk.left_open` is false). Columns have a line between them; the user drags the edge of one whose size
is from `desk.left_width`, `desk.right_width` or a `ui.` field, and a double click sets its `default`
again. The column that grows keeps 360 pixels, the others get narrower for it. `layers` are slots over the whole window:
keep `overlays`, which has the dialogs. `window/defaults/layouts/main.json` is the shipped one.

## Panels

A panel is a folder with a `panel.json` (`{ "slot": "inspector", "order": 20, "height": 240 }`) and a
`main.js` whose default export is a view:

```js
import { View } from "gpui-kit";
import { Button, EmptyState, Panel, Row, Section, Text } from "deckhand-ui";
import { command, run, watch } from "deckhand";

export default class extends View {
  init() {
    this.open = watch((s) => s.sessions.open);
  }

  render() {
    const open = this.open.value ?? [];
    if (open.length === 0) return EmptyState.new("No sessions").action(Button.new("new").label("New session").on_click(() => run("new_session")));
    return Panel.new().child(
      Section.new("Sessions").count(open.length).children(open.map((s) =>
        Row.new().on_click(() => command({ type: "focus_session", session: s.id })).child(Text.new(s.title)))),
    );
  }
}
```

What a panel can import: `deckhand` (the state and what can be done), `deckhand-ui` (the controls
and page shells), `gpui-kit` (`View`, `div()` and the rest), `../../lib/store.js` (`shallow`) and
your own files by a relative path. There is no npm, no network and no file access.

- `watch(selector)` in `init` draws the view again when what it returns changes, and only then.
- `command(…)` sends a core command ([PROTOCOL.md](PROTOCOL.md)) as you and resolves to its
  answer: look at `ok`. `run(id)` does what a shortcut does. `setUi({…})` changes the `ui` slice,
  which every panel sees. None of them works in `render`. `run("undo_replace")`,
  `run("connect_again")`, `run("take_back")` and `run("restart_session_holder")` are only taken in the handler of a click, key or submit, before the first `await`. `replace(…)`, which writes to a
  project's files, is for Deckhand's own panels only.
- `ui.editor` is how the user wants the editors, as Settings › Editor shows it: `autosave` (`"off"`, `"pause"`,
  `"leave"`), `trim_spaces`, `final_newline`, `wrap_code`, `wrap_markdown`, `line_numbers`, `indent_guides`, `tab_size`,
  `hard_tabs`, and `problem` and `path` of the file they are in: `editor.json` in the data dir, which is not in `ui/`.
  `command({ type: "set_editor", tab_size: 2 })` changes those it names. Call it in the handler of a click, key or submit,
  before the first `await`; a mod cannot. `ui.editor` has the new value at once, and the old one again if the answer is
  not `ok`. The window keeps what it does not know in that file as it is, and refuses
  while the file is open with changes that are not saved. Every `CodeEditor` follows them.
- `pickFolder()` opens the Mac's own folder chooser and resolves to the path, or `null` if it was
  cancelled. Call it in the handler of a click, key or submit, before the first `await`; it rejects
  while another chooser is open. It picks folders of this Mac only.
- Use `deckhand-ui`'s controls and tokens instead of colours and pixels of your own. For
  Deckhand's own panels, `scripts/check-ui-kit.mjs` enforces that. **Edit UI…** in the palette
  opens the kit gallery, which shows every control in its states.
- `Area.new("atlas" | "dock")` around a place puts it in that area's colours: its header (`HeaderBar`,
  or a page's own), primary buttons, chosen rows and accents. Nothing in it is coloured by hand.
- `Surface.new(id, { kind })` is a place the window fills with a native view: a terminal, an
  editor, a diff, a page. JavaScript never sees what is in it.

## State

`deckhand`'s store has one slice per selector of the core's view stream
([PROTOCOL.md](PROTOCOL.md), "View stream"), and `ui`, the window's own. The browser client reads
the same slices. Any field can be missing.

Selectors: `workspaces`, `sessions`, `agents`, `tabs`, `panes`, `files`, `docs`, `jobs`, `atlas`, `settings`, `status`, `desk`, `usage`, `tools`, `notifications`, `attention`, `client`, `actions`, `navigation`, `library`, `services`.
Bundled only: `library`.

A mod never gets a bundled-only selector, nor queued answers, the text of diffs or search results.
No selector carries a confirmation token, a secret or terminal output.

`client` is `{profile, platform, width_class, caps}` (`platform` is `"web"` in a browser).
`client.width_class` is `"wide"` at 1200 points or more, `"medium"` from 960 to 1199 and `"narrow"`
below that and for every compact profile. `client.caps.local_window` is true only in the Mac's own
window: use it to decide what to show, not what is allowed. `workspaces.docks_active` is true while
the yard is open, and `workspaces.host` names the core's machine. The booleans in
`workspaces.machines[].harnesses` (`pi`, `claude`, `codex`) are each machine's launch options. A
browser gets no dock roots, sources or mount paths.

- `tabs.session_comments` contains comments without a tab (including Inspect UI). Together with
  the current session’s `tabs.items[].comment_list`, unresolved entries make up `tabs.pending_comments`.
- `tabs.items[].set` is `"ide"` for local `editor`, `markdown` and `changes`, `"session"` otherwise.
  `panes.sessions[]` describes Session; its `ide` object describes IDE. Both expose `active`
  (tab ID, 0 if empty), `active_kind`, `focused`, `zoomed`, `panes`, and, where applicable,
  `layout` and `split_axes`. `split_axes[destinationPane][sourcePane]` lists allowed axes for
  a tab drag (`x` for left/right, `y` for up/down, `xy` for both, or empty). `Panel.new().frame("work")`
  clips the top corners to the theme's medium radius and outlines the top and sides, including notices.
  `.frame("sidebar")` clips a square, transparent drawer over the shared background. Neither adds
  padding or shrinks the drop target. The Work panel gives `DropArea.on_tab_drop` the tab IDs allowed to join, split horizontally or split
  vertically. Only internal `/deckhand-tab/<id>/<name>` drags use those targets; Finder
  drops still go to the file handler. Pane and split IDs are unique across both trees. `status.active_tab`
  follows the current device's `status.left_tab`. Number shortcuts count tabs of the visible
  focused pane. For a path drop onto Session use the Session `active`, not the IDE's.
- `sessions.open[].comments`, when present, counts unresolved comments for the session,
  including Inspect UI picks. The `inspect_comment` command is user-only, not a mod action.
  Paired clients can check `status.allowed.inspect_comment`. See PROTOCOL.md, Pending comments.
- `sessions.open[]` and `tabs.items[]` expose `waiting`, `question`, `unseen` and `done`.
  `done` is an explicit program completion (OSC 7501), not inferred from inactivity. `unseen`
  can also be set manually. An open action item sets `question` even during work; queued
  answers do not. Use `attention.questions` for open item count, not for blocking state.
  `attention.needing_you` counts the actual Next destinations, skipping offline machines.
  The desktop's `attention.session_keys` lists up to six local session IDs in the window
  menu's unfiltered fallback order for a collapsed or hidden Bridge.
- `sessions.open[].attention_tier` is `needs_you` (waiting, error, or a question while
  not working), `working`, or `done` (otherwise, not the explicit completion flag).
  `attention_rank` puts needs-you first (1), then unseen (2), working (3), and idle (4).
  `sort_order` gives one-based positions among all emitted open sessions: `recent` by
  descending `shown_at`, `name` by lowercase title (default “Untitled session”), `created`
  by descending ID, and `attention` by rank then recency. Ties use ascending ID.
- `workspaces.items[].kind` is `chat`, `dry_dock` (local dock root), or `project`.
  `listed` means visible by default outside search. `display` is the scope-safe label,
  with ` · #<id>` appended to names that still collide on the same machine.
- `agents.items[].fleet_rank` is 1 for waiting, 2 for error, 3 for a question or open
  action item, 4 for unseen and 9 otherwise, in that priority order.
- `atlas.mods.items[].waiting_approval` means a nonempty hash differs from the approved
  hash. `needs_you` includes those versions and statuses `pending_approval`, `out_of_band`,
  `disabled_blame` and `error`.
- Quick switch combines `sessions.open[].shown_at` with `sessions.history`, `chat_history`
  and the asynchronous `library.history` snapshot. Saved rows use `updated_ts` (Unix seconds).
  An empty or loading library never blocks the initial render.
- `status.session_project` follows the active session, else the selected project. `status.left_tab`
  maps Session, IDE, Jobs, Tools and Settings to `sessions`, `files`, `jobs`, `tools` and
  `project_settings` (`set_left_tab` with `keep_layout=true` preserves the rails). Legacy
  `settings` still means Sessions. `tabs.project_sessions`, `project_jobs` and `project_tools`
  count the current project's agent sessions, jobs and enabled tools when known.
- `workspaces.machines_enabled` is the Machines over SSH switch, independent of the number
  of configured machines. `workspaces.machines[].label` and `settings.machines.items[].label`
  are the core's short status. Both rows have `action` (empty if none); the settings row also
  supplies optional `why` and, in the local window only, `raw` for a diagnostic tooltip.
- `workspaces.items[].targets` lists matching projects for a fresh session if the caller can
  launch one. `can_continue` marks a transcript destination, **not** caller authority.
  The two lists each allow three matches per machine and eight total; `continue_only` rows
  belong only to Continue. `project_id` zero is an overflow count, never a command. The
  `handoff` arguments on sessions and tabs are only supplied to authorised callers; a
  `to_project_id` of zero likewise marks a non-interactive count. Pass an online remote
  project's opaque `launch_revision` unchanged to `new_chat` or `new_claude_session`.
  The core rechecks the run and folder before forwarding, even if the picker hasn't redrawn.
- `jobs.no_folder` is true while no job can be kept: neither a main folder nor one of the jobs' own.
  A released core may leave it out.
- `jobs.remote[]` contains read-only mirrors, separate from `jobs.items`: `machine`, `id`,
  `name`, `owner_kind`, `owner`, `schedule`, `running`, `enabled`, `paused`, `last_status`,
  `last_headline` and `needs_you`. IDs are machine-local. Never use them in local job actions.
- `workspaces.open_folder` says whether the local folder picker is available.
  `workspaces.allowed` mirrors `status.allowed` for `machine_connect`, `machine_add`,
  `machine_remove`, `machine_login`, `machine_open_page`, `machine_rename`, `machine_install`,
  `machine_linger`, `set_remote_machines`, `set_machines_reachable`, `add_project`, `new_chat`
  and `pi_handoff`, without invalidation on focus changes. Web also has `reveal`, `session_info`
  and `copy_path`.
  Use `workspaces.host` for local-only notes. A visible Dry Dock's `id` can be passed as
  `add_project{folder_id=...}`; recent and ad-hoc folder ids cannot.
- `workspaces.recent_folders` contains up to 12 `{id, label, path?, missing?}` entries, newest first.
  `missing` marks a folder unavailable on restore; opening it retries the location.
  `id` is opaque, not authority. An ad-hoc workspace has `status.session_project=0`,
  `status.workspace` (label), optional `status.back_session`, and native-only `workspace_path`.
  Only the window can send `open_workspace{path}`. Promote with `add_project{cwd=path}`. Recent paths
  and `tools.instructions.project_files` exact-file editor paths are not sent to the browser.
  `settings.harnesses[].launch_account` is the next session’s account label (not an id or home);
  `project_account` is present when the project supplied that choice. On a remote view,
  `account_hidden` replaces a private account label, not the choice itself.
  `settings.claude_accounts[]`, `settings.codex_accounts[]` and `settings.agy_accounts[]`
  omit account directories even locally.
- `settings.memory_projects[]` lists other linkable local projects as `{id, label, linked}`
  for the current project (`status.session_project`). Empty on web and hub views. Only if
  `status.allowed.set_project_memory_link` is true, send `set_project_memory_link` with
  `{project_id, target_project_id, linked}` to set the mutual link.
- `settings.harnesses[].pending` is true while the login shell is still being asked where that
  harness is: `installed` is true meanwhile, and settles once `pending` is false.
- `settings.harnesses[].update_command` and `update_note` are there while `update_available`, on the
  Mac only: how the copy that was found is updated (`nix profile upgrade pi`), and why Deckhand cannot
  tell or run it. Without a command there is none to offer: an installer would add a second copy.
- `settings.harnesses[]` includes `flag_count`, `instruction_mode` and `global_tools` plus
  `project_tools` when resolved, each with `skills`, `subagents`, `extensions` and `mcp` counts.
  `tools.instructions.plans[].mode` is the same override. `tools.catalog` includes
  `managed_only_default` (boolean), `managed_only_here` (`"inherit"|"on"|"off"`) and
  `managed_only_effective` (boolean), and each `tools.adapters[]` entry includes
  `isolation_support` (`"none"|"partial"|"full"`) and `isolation_note` (user-facing isolation
  summary). `settings.can_manage_tools` is the
  caller’s local customization permission, not a grant. Flag values never enter a selector.
- `tabs.applied` is present for the focused local agent with matching control-plane evidence.
  Match `tab` with `status.active_tab`. It includes `harness`, reported `model`, optional
  `thinking` and `account` label, configured `flag_count`, optional retained `overrides` count,
  `evidence` and lists of `instructions` and `skills` with `name`, `source` and instruction `delivery`.
  Skills describe configuration, not load status: a workspace digest cannot confirm an individual tab.
  Missing is unknown, not zero. No historical launch defaults are inferred.
- `attention.inbox_pending` counts Atlas Inbox decisions even with Atlas closed: agent
  proposals, managed skill drafts, untrusted skill files, new or changed mods and pending
  harness overlays. `attention.pending_proposals` counts just the agent proposals.
- `atlas.status` gives the current `model` and `pending_proposals` count.
  `atlas.memory.atlas_learns` is the Agent memory switch; only the Mac can change it.
  `atlas.memory.capacities` reports `user_used` and `user_cap` for USER.md. The timeline
  is the answer to `memory_timeline`, not in a selector. Use `pending_only` for counts, `project_id` or `scope` for
  rows and `block` for zoom. Only a local user can `memory_forget_block` on a summary
  (`scope`, `lo`, `width`).
- `status.allowed` exposes command permissions for `mod_check`, `restart_without_mods`,
  `set_atlas_learns`, `set_prompt_recall`, `set_project_memory_link`, `memory_timeline`,
  `memory_forget_block`, `action_item_answer` and `panel.action` in every scope.
  `status.allowed.action_item_answer` enables the local or paired web user, never a hub,
  to answer open questions and edit queued answers with the question's current `rev`.
  Queued text and choices are private to the bundled answer controls. Paired browsers cannot
  edit a queued answer whose text was redacted. `agents.items[].last_message`
  is an optional redacted program status summary, not a terminal transcript.
  `status.allowed["panel.action"]` enables Inspector row buttons and prompt fields for the
  local user and paired browsers, not hubs. A row’s `asks` still requires confirmation.
  On web it also covers `job_save`, `proposal_approve`, `proposal_dismiss`,
  `set_home_dir`, `set_folder`, `add_claude_account`, `add_antigravity_account`,
  `set_claude_account_default`, `set_antigravity_account_default`, `machine_connect`,
  `reveal_in_finder`, `add_project`, `worktree_cleanup`, `worktree_session`, `files_set_root`,
  `memory_list`, `memory_curate`, `memory_write`, `skill_write`, `instruction_plan`,
  `instructions_set`, `new_shell_tab`, `new_claude_session` and `changes_open`. Browser writes
  to memory and skills require Agent memory and count as agent writes. A Strict Skills dial
  disables `skill_write`. With `atlas.safety.dial_atlas_memory`
  set to `strict`, disable editing `tier="loaded"` notes even if `memory_write` is true.
  These flags control presentation only; the core still authorizes each command. Browser
  `attention.confirmations` omits Mac-only prompts; a hub's list still includes them.
- `files.filter_pending` means the Explorer still has the prior visible rows. Filter these
  locally until the ranked `files.visible` arrives for the current `files.filter`; fuzzy
  matches need not contain the literal query.
- The Explorer projects `files.terminal_here` when rendering the current checkout. Only offer
  **Open terminal here** when true: a local, terminal-capable session owns that checkout.
  The core rechecks on dispatch. `files.visible[].preview_tab`, when present, identifies the
  current session's preview of that exact file for `keep_tab`; a permanent `open_file` by path
  also works before the preview arrives.
- `files.worktrees[]` has `branch`, `path`, `current`, `main`, `bare`, `locked`, `missing`,
  `prunable`, `merged`, `ahead`, `behind`, `cleanable`, `dirty` and optional `cleanup`/`cleanup_error`.
  Negative counts mean unknown. `files.worktree_branches[]` lists local branches without a
  checkout: `name`, `subject`, optional `age`, `ahead`, `behind` and `merged` relative to
  `files.worktree_default_branch`. When `files.worktree_switchable` is false, disable switching.
  A browser gets no sibling rows for a subfolder project and no missing or bare checkouts.
  In a browser, pass the opaque `path` handle as `path` to `files_set_root`,
  `worktree_session` (pi), `changes_open` or `worktree_cleanup`, or as `cwd` to `new_shell_tab`
  or `new_claude_session` (other harnesses). The core rechecks the checkout. `reveal_in_finder` is refused on web. Opening
  Changes does not change Files. Confirm cleanup on the Mac or a connected Mac, not in a browser.
- For the tab menu, `panes.sessions[].panes[]` includes optional `left`, `right`, `up` and `down`
  neighbour IDs. Pass the chosen neighbour as `move_tab.pane` with the clicked tab’s `tab_id`.
  `tabs.main_tab` is the current session’s main tab ID (0 for Files); `tabs.home` identifies
  Home. The main tab uses `close_session` like the sidebar, never `close_tab`. Pinned tabs
  and Home’s main tab offer neither action.
- On web `tools.instructions.project_files[]` names `AGENTS.md` and `CLAUDE.md` with a
  checked `handle` for `show_file` or a disabled `reason`. With `create=true`, pass that
  handle to `create_file` instead; only a successful exclusive create opens the editor.
- `desk` shares `status`'s session and layout fields but reports `atlas_focus` and `files_focus`
  instead of the focus widget and target. `actions` lists browser palette actions and their
  availability while the palette, settings or shortcuts are open. `services` lists this Mac's
  services and whether the caller may run, save or delete them.
- `navigation` carries `focus_widget`, optional
  `focus_target`, `left_tab`, `left_open` and `home_open` without the active tab or pane geometry.
  The `library` selector, which a mod never gets, reads an immutable worker snapshot while the finder, palette
  or Dry Dock yard is open. It carries branch labels and indexed history with live hidden and pin
  state. Only Add project on the Mac includes separately cached suggested folders.

A browser names files by handles (`@…/path`), never by paths it made up: a handle stands for a
checkout in this run of the core, and the core refuses a stale or forged one. It is a reference, not
a grant.

## Mods

A mod's pane is a `[[panes]]` with `kind = "gpui"` and `entry = "ui/main.js"` in its `mod.toml`
([GUIDE.md](GUIDE.md#mods-and-capabilities)). It is written as a panel is, but it is not trusted as
you are:

- It runs only as you approved it. The core sends the approved bytes to the window, and a changed
  file has to be approved again.
- It has a QuickJS runtime of its own with 64 MB, and 100 ms for a `render`, 250 ms for an event and
  500 ms to load. One stopped three times is not run again until its files change.
- `action(id)` runs one of its own actions, as the mod, and only in the handler of your click, key
  or submit, before the first `await`. `command`, `run`, `replace`, `toast`, `pickFolder`, `copyFiles`,
  `copiedFiles`, `fileStamps`, `Surface`, `ModSlot`, dialogs, page shells, the file tree, the menu at the
  pointer, the clipboard and links are not for it.
- It cannot take the keyboard, draw outside its pane or open anything over the window.

The logic of a mod is its `worker/main.js`, which runs without a window in `deckhand-mod-host`
(QuickJS-NG, no JIT). The examples are in [`examples/mods`](../examples/mods/).

## What stays protected

- Approvals, the confirmation bar, a mod's review, the quit notice and the labels that say where
  something comes from are drawn by the window's Rust code, on a layer above every script
  (`window/src/protected.rs`). No panel or mod can cover, move or answer them, and none sees a
  confirmation's token.
- The core decides what a caller may do, whatever the UI offers. Your panels act as you; a mod acts
  as the mod, within the capabilities you approved.
- Deckhand's panels, yours and each mod's run in separate JavaScript runtimes that share nothing.
  Your panels share one: a mistake there cannot reach Deckhand's own. A panel of yours whose
  `render` takes over half a second is stopped.

## Checking a change

```sh
deckhand check                               # every file, without a window
deckhand shot --panel notes out.png          # look at it, in light and in dark
bun run --cwd window/defaults typecheck      # Deckhand's own panels against the types
```

In your own `ui` folder, `tsc -p .` checks your panels (Deckhand writes a `tsconfig.json` when there
is none). How the runtime is built: [DEVELOPING.md](DEVELOPING.md#the-programmable-ui).
