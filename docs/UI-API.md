# The Lua UI API (revision 1)

This is the reference for Deckhand's programmable interface: the contract a Lua UI component is
written against, how a user override or a mod extends or replaces a stock component, what stays
protected, and how a broken file is reported and recovered from. It matches `ui/api.lua`
revision 1 (`API_REVISION = 1`, `IR_WIRE = 1`); unit tests (`src/uilua/api_contract_test.odin`,
`src/core/ui_view_test.odin`) fail when this page, `ui/api.lua` and the Odin sources (`src/uiir`, `src/lua_sandbox/ui_vm.odin`,
`src/uilua`, `src/core/ui_view*.odin`) drift apart. The design behind it is
[W01 §3](programmable-ide/W01-ARCHITECTURE.md#3-shared-lua-ui-contract). There is no
compatibility promise before 1.0: a component says which revision it was written for
(`api = 1`), and another revision is refused with a diagnostic, never run half-understood.

## Where components live

| Path | Provider | Trust |
| --- | --- | --- |
| `ui/deckhand/**.lua` (inside the app) | `deckhand` | `bundled` |
| `<data_dir>/ui/overrides/<component id>.lua` | `user` | `user`: stands for the bundled component with that id |
| `<data_dir>/ui/components/<name>.lua` | `user` | `user`: a new one-file component, id `user.<name>` |
| `<data_dir>/mods/<mod id>/ui/**.lua` | the mod id | `mod` |

A file returns `ui.component{...}` (or a theme table). Its id defaults to
`<provider>.<file name>`; an override's file name is the id it stands for. Each module runs with its
own globals; `ui` and `deck` are read-only and shared. Deckhand isolates the three trust tiers into
three separate Lua VMs: bundled code runs in `VM_BUNDLED`, local user overrides and components in
`VM_USER`, and third-party mods in `VM_UNTRUSTED`. Nothing a user file or mod does can change what
a bundled component calls, and mods cannot see or affect either bundled or user VM state. Local UI
VMs (`VM_BUNDLED` and `VM_USER`) start at 32 MiB and grow on demand up to 256 MiB for large
workspaces; `VM_UNTRUSTED` stays fixed at 32 MiB. Selectors, intents, per-render instruction
budgets (2 M instructions per render) and purity are those of the runtime: `select()` and `render()`
may not act; only an intent may.

**String patterns in `VM_USER` and `VM_UNTRUSTED`.** In both the local user VM and the mod VM,
`string.find`, `string.match`, `string.gmatch` and `string.gsub` (and their method forms,
`s:find(…)`) are wrapped with the pattern guard and refuse, with an error naming the pattern and
"UI module", any call that could backtrack for too long (so an accidental catastrophic pattern in
a user override fails cleanly with a diagnostic and falls back to the bundled component instead of
hanging the main thread):

- the subject is at most 64 KiB for a plain find (`plain = true`, or a pattern with no special
  characters) and 16 KiB for a real pattern;
- the pattern is at most 256 bytes, with at most 8 quantifiers (`*`, `+`, `-`, `?`);
- a pattern whose worst case on that subject is quadratic or exponential (`.-.-.-x`, `a*a*a*b`,
  nested scans) is refused. Linear scans pass: `%S+`, trims, `gsub("%s+", " ")`, and a scan up
  to the literal that ends it (`(.-)\n`, `<(.-)>`) on text that has that literal. Such a scan
  over a long stretch without it (a 10 KB line with no newline) is refused: for `find` and `match`
  it is quadratic.

The bundled VM (`VM_BUNDLED`) is not wrapped; Lua's own step limit stays behind all three VMs.

## A minimal component

```lua
-- <data_dir>/ui/components/hello.lua: a one-file component (id user.hello) in the inspector
deck.ui.extend("workspace.inspector", "user.hello", {order = 10})

return ui.component{
	id = "user.hello",
	api = 1,
	state = {schema = 1, defaults = {open = true}, persist = {"open"}},
	select = function(v)
		return {waiting = (v.attention or {}).waiting or 0}
	end,
	render = function(p, st, ctx)
		return ui.column{key = "hello", gap = 4, pad = 8,
			ui.row{key = "head", gap = 6, align = "center",
				ui.text{key = "title", "Hello", weight = "semibold"},
				ui.badge{key = "n", tostring(p.waiting), tone = "waiting"},
				ui.button{key = "toggle", label = st.open and "Hide" or "Show", on_press = ui.intent("toggle")},
			},
			st.open and ui.button{key = "next", label = "Go to next", on_press = deck.act("next_needing_you", {})},
		}
	end,
	intents = {toggle = function(st) st.open = not st.open end},
}
```

Save it and choose **Reload UI** in Edit UI: the next tree has it. A mistake does not take the UI
down: see [Broken files](#broken-files-safe-mode-and-diagnostics).

## The component

`ui.component{...}` takes these fields (`id`, `slot`, `order`, `api`, `select`, `render`, `compact`, `state`, `intents`):

- `id`, `slot`, `order`: its identity, and the slot it extends (like `deck.ui.extend`) in that order.
- `api`: the UI API revision it was written for. Another revision is refused with an
  "incompatible api_version" diagnostic and its stock counterpart stands in.
- `select(view)`: reads `deck.view` (below) and returns the props `render` gets. Only the
  selectors it read make it run again.
- `render(props, st, ctx)` and `compact(props, st, ctx)` (the phone profile, when given): return
  one node. `st` is the instance's `ui.state`, read-only here. `ctx.profile` is `desktop` or
  `compact`, `ctx.component` its id, `ctx.placement` the last segment of its `ui.use` key
  (for example `strip:3` for one IDE pane), `ctx.original()` (a wrapping replacement) the component it
  replaced.
- `state`: `{schema, defaults, persist, retain, migrate}`; `persist` lists the fields saved across restarts.
  `retain` lists additional fields to carry in memory across a live reload of the same component,
  provider, trust level and placement. Use it for drafts that must never enter `ui-state.json`.
  Fields in neither list return to their defaults.
  For bundled window requests, persist **only** a consumption key such as
  `window.boot .. ":" .. request.serial`, not the serial alone. Compare the complete key for
  equality: `window.boot` identifies this launch; request and result counters restart on the
  next launch. Use the same convention for `last_result.seq` and `atlas_serial`. Components
  that only need to survive a live reload can use `retain` instead of `persist` (as the picker
  does); it does not survive unmounting.
- `intents`: `{name = function(st, args) ... end}`, the only place a component may change `st`
  or act (`deck.actions.dispatch`, `deck.exec`, `deck.timer.after`, `deck.ui.restore`,
  `deck.ui.choose`).

## `ui`: nodes

Constructors return plain tables; children go in the array part (`false`/`nil` children are
skipped, so `cond and ui.text{...}` works). Each node kind has its constructor:
`ui.row`, `ui.column`, `ui.stack`, `ui.grid`, `ui.split`, `ui.scroll`, `ui.spacer`, `ui.separator`, `ui.text`, `ui.icon`, `ui.badge`, `ui.markdown`, `ui.diff`, `ui.button`, `ui.toggle`, `ui.field`, `ui.menu`, `ui.menu_item`, `ui.tree`, `ui.tree_item`, `ui.tabs`, `ui.tab`, `ui.table`, `ui.dialog`, `ui.tooltip`, `ui.focus_group`, `ui.slot`, `ui.surface`, `ui.native`.
`ui.slot(id, {fallback = node})` is a slot other components extend, `ui.use(component_id,
{key = ...})` places a component by id, `ui.component{...}` defines one and `ui.intent(name, args)`
names the component's own intent (`ui.slot`, `ui.use`, `ui.component`, `ui.intent`). `ui.api` is the revision and
`ui.tokens` the theme's token names.

`ui.surface{kind = ..., view = "tab:<id>" | "doc:<id>"}` is a native view Odin owns (pixels, input,
clipping, lifetime); kinds: `terminal`, `editor`, `browser`, `image`, `diff`, `app`, `markdown`. One interactive surface per view: another is a
read-only `mirror`. Lua never sees terminal text or document content.

### Shared kit

`ui.kit` is a read-only table in every component VM (bundled, user and mod), shipped as
`ui/deckhand/kit.lua`. It is loaded once per generation and checked against `ui/api.lua`’s
`kit` exports. Edit the bundled file to reload it with the package. A failed candidate keeps
the last good generation. A mod supplies its own components, never a replacement kit. No
`require`, browser Lua, new event authority or extra wire kinds. Revision 1 now requires themes to update the semantic palette and motion tokens
(see Themes below). See the [design standard](programmable-ide/DESIGN-STANDARD.md).

Pass fresh props tables, as for `ui.*`; each helper returns an ordinary node. Give controls a
nonempty `label` and stable `key`. Supply real actions; there are no implicit commands.
Examples below use `local k = ui.kit` and intents supplied by the calling component.

- `ui.kit.button`: `intent` is `primary`, `secondary` (default), `quiet` or `danger`.
  `selected_bg` overrides the selected fill for non-primary controls. A secondary button with a
  plain `fg` token and no `border` gets that colour at 30% as its edge (`fg = "accent"` →
  `border = "accent/30"`).
  `dense` selects a 28-point desktop minimum instead of 30. `loading` disables the action;
  supply the in-progress label. `k.button{key="save", label="Save", intent="primary", on_press=ui.intent("save")}`.
- `ui.kit.icon_button`: same, quiet by default, requires `icon`; keeps the name as a tooltip and
  accessible label. `k.icon_button{key="more", label="More actions for Nightly", icon="more", on_press=ui.intent("menu")}`.
- `ui.kit.list_row`: a selectable button with optional `icon`, `secondary`, trailing `meta` and a
  title in regular weight (`strong = true` for medium: a selected or unread row), a
  `status` node. Use `leading` for a monogram and `trailing` for a badge or actions. For a row
  with its own controls, supply a growing `content` node instead of `label`; the result is a
  non-wrapping `ui.row`, not a button. Optional `title_elide` and `secondary_elide` take `"end"` or `"middle"` independently,
  as for `ui.text`. Omit either to keep normal clipping on that line. Set `copy_clip=true`
  to constrain the text column and size the secondary line to it, for example with long paths.
  `k.list_row{key="report", label="Report", secondary="Daily", meta="5m", selected=true, on_press=ui.intent("open")}`.
- `ui.kit.status`: glyph + text. `k.status{key="state", state="working"}`. States: `working`,
  `waiting`, `question`, `approval`, `error`, `blocked`, `ready`, `idle`, `stopped`, `offline`,
  `success`, `unknown` (fallback). Optional `label` and `icon` override the defaults. This is
  a status, never an approval control.
- `ui.kit.project_choices`: searchable, paged choices from `projects`, with `selected` id, optional `leading` buttons, key `prefix`, `query`, `page`, a `search` action and `pick(project)` and `move(page)` action builders. Used for creating, editing and reassigning jobs.
- `ui.kit.project_listed`: `k.project_listed(project, show_hidden)` checks project visibility, including the core's picker rank and temporary-folder rules. Chats and missing folders aren't project choices.
- `ui.kit.local_projects`: `k.local_projects(view)` returns the visible local projects in `workspaces.items` order. Use this for job owners; there is no separate `jobs.workspaces` list.
- `ui.kit.project_name`: `k.project_name(project)` returns the display name for a workspace row that shows its path
  separately. Keeps custom names intact and shortens path labels to the folder name.
- `ui.kit.session_icon`: `k.session_icon(session, is_chat)` returns the chat glyph for a chat,
  otherwise the session’s harness glyph, falling back to a project folder when unknown.
- `ui.kit.status_icon`: returns the glyph name for a status, not a control. Use beside a visible
  status label, e.g. `ui.icon{key="glyph", name=k.status_icon("working")}`.
- `ui.kit.title`: `k.title{key="title", label="Reports"}`. Use once, not below a dialog title.
- `ui.kit.section`: `k.section{key="recent", label="Recent work", count=3, action=more}`
  (`action` is an optional trailing node).
- `ui.kit.key_value`: `k.key_value{key="owner", label="Owner", value="Studio", stacked=true}`.
  Use `label_w` to align a group (default 96), or `stacked` on narrow panels. `trailing` adds a node after the value.
- `ui.kit.field`: wraps a normal field, retaining its key and events. The label, `help` and
  `error` stay beside it. `k.field{key="name", label="Name", value=st.name, help="Required", error=st.error, on_change=ui.intent("edit")}`.
  On Mac, `selected = true` selects the initial text when the field takes focus. Re-rendering does not reselect it.
- `ui.kit.feedback`: `k.feedback{key="state", kind="mac", label="Choose a folder", host=p.host}`
  appends “at your Mac · <host>”. Other `kind` values: `empty`, `no_matches`, `loading`,
  `error`, `unavailable`. Supply a specific message in `label`, optional `detail` and a real
  `action` node when available. Keep the previous list while refreshing.
- `ui.kit.card`: `k.card{key="facts", w="grow", owner, schedule}`. Neutral raised column.
- `ui.kit.banner`: `k.banner{key="update", icon, message, retry}`. A full-width status row,
  at least 46 high, with centered children and no row wrapping. Give the message `w="grow"`
  and `wrap=true`; `gap` defaults to 8.
- `ui.kit.toolbar`: `k.toolbar{key="actions", label="Report actions", justify="end", cancel, save}`.
  Wraps unless `wrap=false`. `gap` defaults to 8. Put the primary last.
- `ui.kit.menu_item`: `k.menu_item{key="remove", label="Remove…", intent="danger", on_press=ui.intent("remove")}`.
- `ui.kit.menu`: `k.menu{key="row_menu", label="Report actions", on_toggle=ui.intent("dismiss"), remove}`.
  Use a named button and/or `on_context` to open it; existing provider layering rules apply.
- `ui.kit.dialog_header`: `k.dialog_header{label="Edit report", close=ui.intent("cancel")}`.
  A heading with optional `leading` and `trailing` nodes and a required Close action. Pass as
  `header` to a `dismiss=false` kit dialog to keep × without accepting outside clicks.
- `ui.kit.dialog`: `k.dialog{key="edit", label="Edit report", on_toggle=ui.intent("cancel"), name, footer=actions}`.
  Defaults to modal where permitted. Passing `footer` end-aligns the actions, puts content in a scrolling body and
  keeps the title and footer visible, including on compact sheets. A sole `ui.scroll` child is
  reused; use a fit or grow height so it can shrink. A raw `ui.dialog` can likewise put a
  direct `ui.scroll` body before its action row. Dismissal is the normal `ui.dialog` contract.

Page, form and data patterns (all stateless; the caller owns any open state):

- `ui.kit.page`: `k.page{label="Jobs", desc="…", scope=k.scope{…}, actions=new_job}`. One heading
  per surface, an optional one-line description and scope sentence, trailing actions.
- `ui.kit.scope`: `k.scope{label="Scope", parts={"Applying settings for", project_select, "on", machine_select}}`. One line;
  `wrap = true` lets the parts wrap.
  Strings are quiet words; nodes sit inline.
- `ui.kit.group`: `k.group{key="defaults", label="Defaults for new tabs", action=reset, row1, row2}`.
  The title (and optional `count`, `desc`, `action`, `footer`) outside; the rows in one card with
  hairlines between them.
- `ui.kit.setting`: `k.setting{key="setting:x", label="Reduce motion", desc="…", control=toggle}`.
  Label and one-line description left, control right; wraps under the text when narrow. Optional
  `extra` (under the description), `leading`, `highlight`, `disabled`, `strong`, `min_h`,
  `copy_min_w` (the text column's minimum, 200 by default).
- `ui.kit.segmented`: `k.segmented{key="mode", label="Color mode", value=mode, options={{"system","System"},{"dark","Dark"}}, action=function(v) return deck.act("set_appearance", {mode=v}) end}`.
  Two to five exclusive choices. An option's optional third entry is its button key, `icon` its
  glyph. The track fits its segments (`w` to override). The selected segment has no action.
- `ui.kit.select`: `k.select{key="model", label="Model", value=v, options={{"a","A"},…}, open=st.open=="model", toggle=ui.intent("open",{id="model"}), action=function(v) return ui.intent("pick",{v=v}) end}`.
  A field-like trigger and, while `open`, the options as a menu (floating in bundled components;
  in place in user and mod components).
- `ui.kit.table`: `k.table{key="jobs", label="Jobs", columns={{key="name",label="Name"},{key="next",label="Next run",w=120,align="end",tabular=true}}, rows={{key="job:1", cells={name=…, next="09:00"}}}}`.
  A quiet header and aligned rows with hairlines; a cell is a string or a node. `header=false`
  hides the header; `dense` shortens rows.
- `ui.kit.empty`: `k.empty{label="No scheduled jobs yet", desc="…", icon="clock", action=new_job, extra=examples}`.
- `ui.kit.master_detail`: `k.master_detail{key="harnesses", label="Harnesses", list=rows, detail=details}`.
  A list beside the selected item's details, in one card.

### Props

A `ui.dialog` with `on_toggle` has a **Close** (×) button. Clicking it or clicking outside
sends the same `toggle` (`open = false`) as Esc, only to the top popup. The click is consumed;
dragging from inside does not close it. Set `dismiss = false` to omit the button and outside
click dismissal without changing Esc. A dialog without `on_toggle` has neither. These rules
also apply to non-modal and mod dialogs; a mod cannot dismiss a host modal.

Internal to bundled components: an inline `ui.field` with `dismiss=false` and `on_toggle`
protects its nearest bundled dialog from outside clicks and ×. Esc sends the field’s toggle
first, so it can cancel an unsaved draft. This does not cross provider boundaries or apply to
fields outside dialogs. User and mod fields cannot claim dialog dismissal.

`ui.dialog{placement = "end"}` requests a full-height trailing sheet on desktop (default
width 380; override with `w`). A compact client keeps its bottom sheet. Default `"center"`
uses the standard dialog. Placement changes no permissions or dismissal rules. Mod sheets
remain below protected controls. Wire flag `end_sheet` is dialog-only. Node flags use 32 bits
in memory; the wire still carries only the names.

For a native editor page, `ui.dialog{replace_parent = true}` takes the place of its containing
bundled modal without discarding that page's state. `ui.field{wrap = true, code = true}` uses
monospaced source with a line-number gutter. In a bundled native modal, a bundled multiline
code field uses the IDE editor, with Find, soft wrap and Markdown preview. Its in-memory
buffer has no path or document ID: edits emit `on_change`, a changed `value` replaces the
draft, and only the dialog can save. User overrides and non-modal fields keep the plain
field. `ui.button{save_key = true}` accepts ⌘S in the
topmost bundled modal. A visible bundled `ui.button` can set `shortcut` to `f2` or
`cmd+backspace` for an Explorer action, `cmd+z` for a focused undo button, `j` / `k` for the
Changes viewer, or `a` / `d` / `x` for Approve / Dismiss / Not now on a reviewed Inbox card.
`Shift+D` also activates the reviewed card's `x` binding. Bundled `ui.tab` nodes may declare
`shortcut = "cmd+1"` through `"cmd+9"` (append-only `focus.shortcut` bytes 9–17). Desktop web
uses the focused pane's declarations to press those tabs, Command on Mac or Ctrl with desk focus
elsewhere. The Bridge's bundled buttons use `opt+cmd+1` through `opt+cmd+6` (bytes 18–23),
numbered after filtering, folding and deduplication. When the list isn't shown, a hidden,
nonfocusable group declares the fallback targets without adding controls to the layout.
The native menu handles these keys once, ignoring the browser declarations.

With a bundled `ui.tree_item` focused, `cmd+c`, `cmd+x`, `cmd+v`, `cmd+d`, `cmd+a`,
`space` (bytes 24–29) and `cmd+z` (byte 5) activate an enabled, visible bundled button's
`on_press` in that component. Except for Paste, Select All and Undo, the row must be
`selected`. Holding a key does not repeat the action. Use Command on Mac (desktop web
also accepts Ctrl).

A bundled `ui.tree{file_keys = true}` reserves ⌘C/X/V/D/A/Z whenever one of its bundled
rows has focus, even without an enabled action. For example, ⌘V with nothing to paste
in Explorer never sends clipboard text to a terminal. Other trees take only their declared
shortcuts. A native click keeps focus on the row in a `file_keys` tree or when the row
declares `on_context` or `on_drag`. Fields, terminals and editors keep their own keys.

On a focused, enabled bundled `ui.button` that declares both `on_press` and `on_select`,
Space sends `on_select`; click and Enter still send `on_press`. A negative `focus_order` skips an
auxiliary control during focus-group arrow navigation without disabling clicks or Tab.
A focused text field, modal, or native typing surface keeps its keys. These options don't grant
file access or change provider trust.

The walker reads exactly these props: `active`, `align`, `axis`, `bg`, `border`, `clip`, `code`, `desc`, `dir`, `disabled`, `dismiss`, `elide`, `fallback`, `fg`, `file_keys`, `focus_order`, `focusable`, `gap`, `grow`, `h`, `hidden`, `hide_label`, `icon`, `justify`, `key`, `kind`, `label`, `live`, `max_h`, `max_w`, `min_h`, `min_w`, `mirror`, `modal`, `motion`, `name`, `nav`, `on`, `on_change`, `on_context`, `on_double_click`, `on_drag`, `on_drop`, `on_press`, `on_select`, `on_submit`, `on_toggle`, `pad`, `placeholder`, `placement`, `radius`, `ratio_key`, `ref`, `replace_parent`, `reveal`, `role`, `save_key`, `selected`, `shortcut`, `size`, `src`, `tabular`, `text`, `title`, `tone`, `value`, `view`, `w`, `weight`, `wrap`.

- `ui.text{key="path", path, w="grow", elide="middle"}` shortens a single line to its measured
  width, retaining both ends. `elide="end"` retains the beginning. Either takes precedence over
  wrapping, keeps the full text in the tree and exposes it on hover and keyboard focus. Omitting
  `elide` keeps normal clipping/wrapping. Wire flags: `elide_middle`, `elide_end` (exclusive).
- Sizes (`w`, `h`): a number of points, `"grow"`, `"fit"` or `"N%"`; `grow = true | n`.
- `pad`: `n`, `{v, h}` or `{top, right, bottom, left}`. `bg`, `fg`, `border`, `radius` name theme tokens.
- Tints: a colour prop (`bg`, `fg`, `border`, and kit props that pass one on, such as `selected_bg`)
  also takes `"<token>/<NN>"`, that token at NN percent of its alpha (NN is 1 to 99, no leading
  zero), drawn over whatever is beneath. `ui.row{key = "note", bg = "warm/12", border = "warm/40", ...}`
  is a warm wash with a stronger warm edge in every look. An unknown token or another suffix
  (`accent/0`, `accent/100`, `accent/x`, `accent/12/3`) is refused like an unknown token, naming
  the value. `radius` takes a token name only. Wire: `s.bg_alpha`, `s.fg_alpha`, `s.border_alpha`.
- `tone`: `default`, `muted`, `secondary`, `accent`, `running`, `waiting`, `done`, `error`, `on_accent`.
- `code` on text selects the monospaced font; on a multiline field it adds a source gutter. `tabular` on text gives digits equal advances without changing the rest of the typeface.
- `weight`: `regular`, `medium`, `semibold`, `bold` (medium is a true 500 weight where the face has one).
- `size` (text): `caption` (12), `body` (13), `title` (15, a section title), `heading` (18, once per surface),
  `display` (24, an empty-state hero). The points are Study 06's at the Default text size; every look
  keeps the steps from its body size (title +2, heading +5, display +11) and scales with the text
  size setting. Size is independent of `tone`: unset, text is `body`, except muted and secondary text,
  which stays `caption`; `code` text keeps its size too. In the window `tabular` applies to `caption` and `body`
  only, and `code` text other than `caption` is drawn at the terminals' text size.
- `align`, `justify`: `start`, `center`, `end`, `stretch`, `between`. `justify="center"` centres `ui.text` lines horizontally.
- `motion`: `hover`, `switch`, `slide`.
- `reveal = "hover"`: a row action shown only when wanted. The node is laid out as always (its
  space stays, so nothing shifts) but is not drawn and takes no pointer until its **scope**, its
  parent node, is revealed: the pointer is over the parent (and nothing else is on top there), the
  parent or a node in it has the focus, the parent or one of its children is selected (a toggle's
  `on` does not count), or the parent holds the trigger of the open menu (its own ⋯ menu, a context
  menu of a sibling). Keyboard users reach it by Tab as before, and focused it is shown; screen
  readers always find it; on a touch screen (no hover) it is always shown. Put it on the action
  itself, a direct child of the row: `ui.row{key = "row:" .. id, ui.button{...},
  ui.kit.icon_button{key = "actions", icon = "more", label = "Actions", on_press = menu, reveal = "hover"}}`.
  Use it for actions only, never for state (a status mark, a pin). `false` or nil is always shown;
  another value is refused naming it. It is for small row actions: it is refused on `ui.dialog`,
  `ui.menu`, `ui.tooltip`, `ui.scroll`, `ui.stack`, `ui.split`, `ui.surface`,
  `ui.native`, `ui.slot` and a node with `clip = true`, and any of those inside a reveal node is
  refused too, except a tooltip (the action's own, as `ui.kit.icon_button` adds). Open its menu as a
  separate node (a `ui.kit.menu` elsewhere in the component), never inside it. Wire: `s.reveal`
  (1; `uiir_check` and the browser refuse it on those kinds); a client without it draws the node
  always.
- `nav` (`ui.focus_group`): `vertical`, `horizontal`, `grid`.
- `live`: `polite`, `assertive`.
- `role`: `button`, `link`, `heading`, `list`, `listitem`, `tab`, `tablist`, `tree`, `treeitem`, `dialog`, `status`, `region`, `navigation`, `main`, `complementary`, `toolbar`, `menu`, `menuitem`, `textbox`, `checkbox`, `img`, `separator`, `alert`, `log`, `group`.
- `hide_label = true` on `ui.button` suppresses the visible text but keeps `label` in the
  semantics. Supply a tooltip for an icon-only control, or use `ui.kit.icon_button`.
- `icon`, `ui.icon{name = ...}`: a free-form icon name the client draws; there is no closed icon
  list in revision 1. Use `play` for run/resume, `stop` (square) for stopping execution,
  `pause` (bars) for pausing a schedule, `close` for dismissal and `trash` for deletion.
  `atlas` is the Atlas star, `anchor` is Dry Docks, `mark_offline` a disconnected link,
  `mark_waiting` an hourglass. For Deckhand identity only, `skipper` is the small full-colour
  [mark](../assets/icon/Mark.svg); `deckhand` is the full [app tile](../assets/icon/deckhand.svg).
  Both ignore `fg`. Set equal `w` and `h` (16–128); use the tile on light backgrounds or for
  larger placements: `ui.icon{key="icon", name="deckhand", w=64, h=64}`. Supply a label
  unless the adjacent text already names the image. Do not rely on an unknown glyph rendering.
- Kind-specific: `text` (or `[1]`), `label`, `desc`, `axis` (`ui.scroll`), `dir` and `ratio_key`
  (`ui.split`), `on` (`ui.toggle`), `value` and `placeholder` (`ui.field`), `title`, `modal` and `dismiss`
  (`ui.dialog`), `src` (`ui.markdown`), `view` and `mirror` (`ui.surface`), `kind` and `ref`
  (`ui.surface`, `ui.native`), `fallback`
  (`ui.slot`).

A `ui.scroll` (and a menu or dialog that scrolls) shows a thin scrollbar on
each axis its content overflows, and none while the content fits: on the right for vertical
scrolling, at the bottom for an `axis = "x"` scroll. On the Mac it overlays the content's edge and
works with the pointer (drag the thumb; click the track to page where no control of the area is
under it, else the control takes the click); in a desktop browser it stays
visible, and on a phone the platform's own scroll indicator shows while scrolling.

### Events and actions

Events: `press`, `change`, `submit`, `select`, `toggle`, `drop`, `context`, `double_click`, `drag`, given as `on_<event>` props whose value is an action. Action kinds:
`core`, `native`, `intent`, `mod`:

- `deck.act(id, args)`: a core command, sent by the client as the user with the node's
  provenance `{provider, component, node}` (so a command's own authority rules still apply).
- `ui.intent(name, args)`: the component's own intent, run in its VM.
- `{action = id, args = ..., kind = "native"}`: a window action (local UI: bundled and local user components; mods are refused).
- `{action = id, args = ..., kind = "mod"}`: the mod's own action (`mod.action`, under the mod's
  identity).

A `change` or `submit` event merges the client's `{value = ...}` into the action's args (never over
them). On macOS a split's `on_change` intent also receives `delta`, the change in the first
pane's size in logical points, and `first` and `second`, the two resulting pane sizes in points.
Its `value` is still the new ratio. A split's `on_toggle` can
supply a custom double-click reset; otherwise the two sides are equalized.

`on_double_click` replaces the second click's normal activation. The first click still
activates the row or tab immediately. Keyboard activation is unchanged.

A bundled `ui.tree_item` or `ui.tab` can drag to a bundled target in another component.
Declare the source with `on_drag`: its intent is a **preset only** and is never invoked.
The closest accepting surface or container receives a single `on_drop` intent. For example:

```lua
ui.tab{key = "tab:" .. tab, label = title, on_drag = ui.intent("source", {kind = "tab", id = tab})}
ui.surface{key = "pane:" .. pane, kind = "editor", view = "tab:" .. active,
    on_drop = ui.intent("land", {accept_drag = true, pane = pane})}
```

`land(st, a)` receives its preset `a.pane`, `a.payload` (the source preset), `a.zone`
(`"center"`, `"left"`, `"right"`, `"top"`, or `"bottom"`), and `a.alt` (boolean: Option/Alt
held at release). The outer quarter of each side, bounded to 40–120 points and at most a
third of that dimension, is an edge. At corners the nearest edge relative to its band wins.
A ghost follows the pointer and the destination highlights. Handle only payload kinds the
target understands. A file source can use `{kind = "file", path = path}` locally and
`{kind = "file", handle = handle}` with the opaque checkout handle on web. A browser
sends only `source` (node ID), `zone` and `alt` in the drop event's args; the host resolves
the payload from the current tree, never from client data. A tab drag expires on a new
generation. A bundled row drag can continue after repaint if the same enabled row still
has the same drag preset. The target is resolved again, and the host still refuses stale
web events and untrusted endpoints. Commands still go through normal caller checks.

In the bundled **Session** strip, a tab dragged over a tab uses its left and right halves
(`left` = before, `right` = after). The insertion mark is the gap in the target pane’s
strip. `move_tab.index` is zero-based **without** the dragged tab. A pane center moves the
tab to that pane; an edge calls `split_pane` with the target `pane`, the dragged `tab_id` and
`direction` (`top` → `up`, `bottom` → `down`). Even a zoomed pane uses its ID from `panes`.
The current `panes.sessions[]` entry projects `split_axes` keyed by destination pane ID,
then source pane ID (both strings). Pass `split_axes[tostring(destination)]` as the drop
preset’s `split_axes` and the source `pane` in the tab preset. The letters `x` (left/right)
and `y` (top/bottom) mark possible splits; an empty string means neither. Unsupported
edges have no tint or action. The command rechecks room and the pane limit at release.

A tree row dropped on a row or tab uses `center`. Project files use `{kind = "file",
handle = entry.path}`. With `selection = true` on a selected file source, the host adds
`payload.handles` at release, in tree order, from selected, enabled file sources in that
same bundled tree and component. The Mac uses local paths; web uses checkout handles only.
The IDE sends `drop_open` for files dropped on its editor or Markdown preview. Folder drops
keep the move/copy confirmation; `alt` limits it to copy. Dropping on the **Session** project
tab and the row menu’s **Insert path in …** and **Insert relative path** dispatch the
bundled-only `explorer_insert {tab_id, paths, relative?}`. The host checks the visible page
and focused local shell or agent before issuing `send_text` with `generated = true`, without
a newline or tab switch. The browser runner resolves handles only after checkout checks and
uses the normal browser caller for each command, including `show_file` and `move_tab` for
`drop_open`. No host path or assembled paste comes from the browser.

For legacy local row drops (no `on_drag`), the Mac window supplies the source row's
`on_drop` preset as `row` only to a visible bundled drop intent in the same component.
Like a typed row drag, this survives a new tree generation if the source row still has the
same preset. A bundled target with
`accept_files = true` can also receive one Finder path as `file`. A receiving slot with
`folders_only = true` gets `folders` instead; `ignore_files = true` consumes the drop. A
visible local terminal with its own `tab_id` receives shell-quoted paths as `text`.
These values do not come from a web event. A slot with only `on_drop` does not take a
title-bar press away from window dragging. Except for drops, an event on a node of an older
tree is refused unless that node's action is unchanged.

## `deck`

- `deck.log`, `deck.act`, `deck.exec`: `deck.log(...)` writes to the UI log; `deck.act(id, args)`
  makes a core action; `deck.exec(spec)` runs a command (an intent's effect).
- `deck.actions`: `deck.actions.dispatch`, `deck.actions.applicable`.
- `deck.timer`: `deck.timer.after``(ms, intent_name)` runs an intent later.
- `deck.view`: `select()`'s argument. Selectors: `workspaces`, `sessions`, `agents`, `tabs`, `panes`, `files`, `docs`, `jobs`, `atlas`, `settings`, `status`, `desk`, `usage`, `tools`, `notifications`, `attention`, `client`, `actions`, `navigation`, `library`, `services`.
  Bundled-only selectors: `library`. `deck.view.client` is
  `{profile, platform, width_class, caps}` (`platform` is `"web"` in a browser).
  `deck.view.client.width_class` is `"wide"` at 1200+ logical points, `"medium"` at 960–1199,
  and `"narrow"` below 960 or for every compact profile. Width is adjusted for enlarged UI
  text (13 pt native or 16 px browser base). The controlling browser's viewport sets the
  bucket for desktop browsers sharing its tree. Resizing within a bucket doesn't re-render
  a component. Older subscriptions without a width default to `"wide"` on desktop. `deck.view.client.caps.local_window`
  is true only in the Mac's own native window (in either profile), never in the windowless web
  host or on a phone. Use it to present window-only controls, not to authorize commands. Projections never carry
  confirmation tokens, secrets or terminal output. `deck.view.workspaces.docks_active` is true
  while the yard is open. `workspaces.host` names the core machine on native and web. The booleans
  in `workspaces.machines[].harnesses` (`pi`, `claude`, `codex`) describe each machine's launch
  options. Web omits dock roots, sources and mount paths. Live resources in both
  `workspaces.docks` and `workspaces.dock_recipes` carry a mode-specific `live_write_warning`.
  - `tabs.session_comments` contains comments without a tab (including Inspect UI). Together with
    the current session’s `tabs.items[].comment_list`, unresolved entries make up `tabs.pending_comments`.
  - `tabs.items[].set` is `"ide"` for local `editor`, `markdown` and `changes`, `"session"` otherwise.
    `panes.sessions[]` describes Session; its `ide` object describes IDE. Both expose `active`
    (tab ID, 0 if empty), `active_kind`, `focused`, `zoomed`, `panes`, and, where applicable,
    `layout` and `split_axes`. Pane and split IDs are unique across both trees. `status.active_tab`
    follows the current device's `status.left_tab`. Number shortcuts count tabs of the visible
    focused pane. For a path drop onto Session use the Session `active`, not the IDE's.
  - `sessions.open[].comments`, when present, counts unresolved comments for the session,
    including Inspect UI picks. Inspect UI is a local pointer overlay; it reads rendered keys
    and node source metadata. The `inspect_comment` command is user-only, not a mod action.
    On `ui.full` nodes and `ui.patch` puts, a component root's optional `src.component` is the
    id of the rendering component, independent of its placement key. `cp` remains its numeric index.
    Paired clients can check `status.allowed.inspect_comment`. See PROTOCOL.md, Pending comments.
  - `sessions.open[]` and `tabs.items[]` expose `waiting`, `question`, `unseen` and `done`.
    `done` is an explicit program completion (OSC 7501), not inferred from inactivity. `unseen`
    can also be set manually. An open action item sets `question` even during work; queued
    answers do not. Use `attention.questions` for open item count, not for blocking state.
    `attention.needing_you` counts the actual Next destinations, skipping offline machines.
    The desktop's `attention.session_keys` lists up to six local session IDs in the window
    menu's unfiltered fallback order for a collapsed or hidden Bridge.
    In vertical lists J/K follow Down/Up outside text fields. The bundled Answer dialog routes
    1–9 to choices and ⌘Return to submit. A browser shows `status.host_name` and no answer action.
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
    The bundled native picker action `open_folder` accepts either a folder or a file. Only the
    local UI can send `open_workspace{path}`. Promote with `add_project{cwd=path}`. Recent paths
    and `tools.instructions.project_files` exact-file editor paths are not sent to the browser.
    `settings.harnesses[].launch_account` is the next session’s account label (not an id or home);
    `project_account` is present when the project supplied that choice. On a remote view,
    `account_hidden` replaces a private account label, not the choice itself.
    `settings.claude_accounts[]`, `settings.codex_accounts[]` and `settings.agy_accounts[]`
    omit account directories even locally. The bundled Settings action `account_reveal` takes
    `harness` and `account`; the Mac window resolves the folder when clicked.
  - `settings.memory_projects[]` lists other linkable local projects as `{id, label, linked}`
    for the current project (`status.session_project`). Empty on web and hub views. Only if
    `status.allowed.set_project_memory_link` is true, send `set_project_memory_link` with
    `{project_id, target_project_id, linked}` to set the mutual link.
  - `settings.harnesses[].pending` is true while the login shell is still being asked where that
    harness is: `installed` is true meanwhile, and settles once `pending` is false.
  - `settings.harnesses[]` includes `flag_count`, `instruction_mode` and `global_tools` plus
    `project_tools` when resolved, each with `skills`, `subagents`, `extensions` and `mcp` counts.
    `tools.instructions.plans[].mode` is the same override. `tools.catalog` includes
    `managed_only_default` (boolean), `managed_only_here` (`"inherit"|"on"|"off"`) and
    `managed_only_effective` (boolean), and each `tools.adapters[]` entry includes
    `isolation_support` (`"none"|"partial"|"full"`) and `isolation_note` (user-facing isolation
    summary). `settings.can_manage_tools` is the
    caller’s local customization permission, not a grant. Only the private bundled window can
    supply `flag_defaults` (model and thinking); flag values never enter a shared selector.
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
    `atlas.memory.capacities` reports `user_used` and `user_cap` for USER.md. The bundled
    local Atlas window reads `memory_timeline` results from `window.last_result`, not
    the shared selector. Use `pending_only` for counts, `project_id` or `scope` for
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
    matches need not contain the literal query. The bundled `explorer_filter_submit{text}` intent
    flushes the typing delay and opens the first eligible result only after the scan finishes.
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
    In the bundled browser UI, pass the opaque `path` handle as `path` to `files_set_root`,
    `worktree_session` (pi), `changes_open` or `worktree_cleanup`, or as `cwd` to `new_shell_tab`
    or `new_claude_session` (other harnesses). The core rechecks the checkout. The bundled-only
    `worktree_copy` action checks the row before copying its branch name or full host path
    to the browser clipboard. `reveal_in_finder` is refused on web. Opening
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
    The bundled-only `library` selector reads an immutable worker snapshot while the finder, palette
    or Dry Dock yard is open. It carries branch labels and indexed history with live hidden and pin
    state. Only Add project on the Mac includes separately cached suggested folders.
    The browser's bundled Chats search receives opaque transcript handles, not message excerpts.
- `deck.ui`: `deck.ui.extend`, `deck.ui.replace`, `deck.ui.inspect`, `deck.ui.restore`, `deck.ui.choose` (and `deck.ui.api`):
  - `deck.ui.extend(slot, component_id, {order = n})`: place a component in a slot, ordered by
    `order` then id. Slots of the stock shell: `workspace.navigator`, `workspace.work`, `workspace.inspector`, `workspace.overlay`, `workspace.jobs`, `inspector.sections`, `picker.library`.
  - `deck.ui.replace(component_id, by_id, {wrap = true})`: put `by_id` in the component's place;
    with `wrap`, `ctx.original()` places the original inside it.
  - `deck.ui.inspect(node_key | component_id)`: one node's `{id, component, provider, source, bounds,
    focus, overflow, generation, diag}` (an intent only). `deck.ui.inspect()` with no argument is the
    authoring snapshot (local UI — bundled and local user components, in `select` or an intent;
    refused for mods): `{components, conflicts, diagnostics, broken, themes, active_theme,
    safe_mode, local}`.
  - `deck.ui.restore(component_id)`: drop its override and replacement (an intent; ignored for a
    component with no bundled one).
  - `deck.ui.choose(component_id, provider_id)`: the user's pick among competing replacements or
    overrides (an intent of a local UI component — bundled or local user; refused for mods): a
    provider id pins it, `"deckhand"` restores the default (refused when there is no bundled one),
    `""` clears the pin.
  These registrations (`extend`, `replace`) are made
  while the file loads, and only then.

## `ui.state`

Namespaced `provider/component/instance`; `defaults` fill it, `persist` fields are saved to
`<data_dir>/ui-state.json`. A schema change without a working `migrate` resets that instance with a
diagnostic. It is read-only in `render`.

## Extending, replacing and conflicts

- **Extend** adds a component to a slot beside what is there: nothing bundled changes.
- **Override**: `<data_dir>/ui/overrides/<id>.lua` stands for the bundled component `<id>` until it
  is restored. Every bundled component can be copied via Edit UI's **Edit copy** (which writes the
  bundled source there first, never over an existing file) and hot-reloaded live as a `.User`
  override in `VM_USER`. On the local Mac window, `.User` overrides have local-UI permissions —
  including `ui.native` controls, window (`kind = "native"`) and core actions, privileged selectors
  (`window`, `library`, `service_log`, `queued_answers`), `deck.ui.inspect()` / `deck.ui.choose`,
  and privileged props such as `ui.field{dismiss = false}` — while retaining the string-pattern
  guard, transactional reload, crash quarantine and safe-mode fallback to the stock bundled
  component. The first line, `-- deckhand:copied-from <id> sha256:<hex>`, records
  the bundled source hash. `deck.ui.inspect()` reports `outdated: true` when that hash no
  longer matches the bundled component, not when you edit your copy.
- **Replace**: `deck.ui.replace(target, by)` puts `by` in the target's place. One provider replacing
  a component applies at once.
- **Conflicts**: two or more providers replacing the same component is a conflict. Load order
  never decides: none of them applies (the stock component shows) and a diagnostic names them until
  the user picks a winner in Edit UI's **Conflict Chooser** (`deck.ui.choose`; `Restore default`
  pins the bundled one). The pins are one flat map, `{"<component>": "<provider>"}`, saved and
  restored as such, applied at once (the tree recomposes) and kept across reloads. A pin also
  picks between two overrides of one component (yours and a mod's).

## Protected host boundaries

Some things are never Lua's, whatever the trust:

- `ui.native` (kinds `approval`, `origin_label`, `attention`, `recovery`) is drawn and answered by Odin. Only local UI code
  (`bundled` and local `user` overrides) may place one: a third-party `mod` that tries is refused (the tree fails `uiir_check`). So no
  mod can draw a fake approval, spoof a tab's origin label, fake attention or hide recovery,
  and Lua never sees a confirmation's token.
- An event carries its node's provenance; a core command runs as the user only through the core's
  own authority checks, and a `mod` action runs as the mod. On the local Mac window, local UI
  (`bundled` and `user`) can run core commands and native window actions (`kind = "native"`), while
  a `mod` can raise only its own approved `mod.action` and is refused window actions, privileged
  selectors (`window`, `library`, `service_log`, `queued_answers`), local drag/drop and
  window-callback intents. On a paired browser (web and phone), an intent's `deck.actions.dispatch`
  runs through that browser's command link, including confirmations and error toasts: `user` files
  are still restricted to `Anyone` commands that neither ask for confirmation nor run long, a `mod`
  can raise only its own approved `mod.action`, and window actions (`kind = "native"`) are refused
  except the bundled explorer's browser equivalents
  for refreshing, paging, project search, batch operations, full or relative path copy, Trash undo,
  Changes selection and opening a hunk. Disable other window actions on web and say where
  they work. The bundled UI's `window.last_result` on web contains only this device's scoped
  outcomes (including single-item restore handles and Quick Open's relative matches), never
  the native window's private view. A bundled intent waiting on an outcome can name the
  command in its `web_result` preset so even a refused batch releases its draft. The bundled
  Job sheet matches the `save_serial` from its Create preset, not merely the latest reply.
  `job_runs` returns only redacted history rows, never summary paths.
  The browser host maps `web_result.last_result` to `window.last_result`:
  `{seq, command, ok, error, data?}`. Successful `memory_list` data is
  `{has_more, next_cursor, items}` with the same redacted notes as `atlas.memory.recent`;
  `instruction_plan` gives `{project_id, plans:[{harness, managed_text}]}` and `session_info`
  gives `{id, text}`. `worktree_cleanup` reports the outcome without `data` or a confirmation
  token. A browser can see the question but cannot confirm or cancel cleanup.
- A paired browser can see host paths, project names and terminal output. Views may shorten
  paths for display. **Copy path**, **Copy session info** and **Send to Atlas** use the real
  paths. Browser file actions use `@` handles as unforgeable checkout references for this
  core process, not as secrets or grants of access. The core rejects stale or forged handles.
- Bundled browser **Project files** and **Quick Open** use the current checkout's opaque
  `@` handle plus a relative path. Only after validating both does the core open the file
  with `show_file`. New tab accepts checkout-relative names only. `files.preview` contains
  the palette's bounded, relative preview from the cached index. Cold `find_files` replies
  can say `loading:true` to UI callers. Web Quick Open coalesces typing and waits for that
  index before answering the latest query. A reconnect of the same device retains the VM
  and its outcome sequence for the idle period, not old link tickets.
- The browser's `files.changes.files` marks the selected row with `selected`, `diff_loading`
  and `showing_staged`. `diff` is the redacted unified preview for that row, bounded below
  the 16 KiB IR string limit; `diff_notice` explains truncation or a failed read. A binary
  or credential file never supplies a diff. **Open** also works for a verified sibling
  checkout listed by Git for the project. It does not change the Files root.
- A user or mod file cannot claim the bundled provider, a mod file cannot claim the user provider
  (its files are refused), and a provider mixing user and mod files loads none of them.
- `deck.ui.inspect()` (the snapshot) and `deck.ui.choose` belong to local UI components (`VM_BUNDLED`
  and `VM_USER`): a third-party mod (`VM_UNTRUSTED`) can neither read every provider's state nor pick
  itself as a winner.
- From a browser or a phone the snapshot carries file names only, never this Mac's paths, and
  Edit UI's local-disk actions (**Open source**, **Edit a copy**, **Reload UI**) are off with
  "At your Mac".

## Broken files, safe mode and diagnostics

A user or mod file with a syntax error, a runtime error in `select`/`render`, an incompatible
`api`, or a tree `uiir_check` refuses (an unknown token, a native node, a second interactive
surface) never takes the interface down:

1. The load is transactional: a reload builds a new generation and swaps only if every profile's
   tree validates; otherwise the last good tree stays, with a diagnostic naming the provider, the
   file and the line.
2. When the UI loads (`host_load`), each such file is left out and the rest loads: the bundled
   component stands in for that one component only (a component with no bundled one is not shown
   meanwhile). Edit UI lists it under **Problems** with its exact error, file and line, "Using the
   bundled … meanwhile" (or "Not shown meanwhile") "; your file is unchanged", and **Open source**.
3. Your file is never deleted, moved or rewritten: it stays byte for byte as you left it. Fix it
   and reload.
4. A provider failing after it loaded (a render that starts failing) is quarantined: the stock UI
   comes back for it.
5. Three failures in a row turn on **safe mode**: only the bundled UI loads until you leave it (Edit
   UI's **Leave safe mode**). With no working UI at all, a recovery screen keeps the terminal
   reachable.

Diagnostics carry `{provider, component, file, line, level, text}`; levels `info`, `warn`, `error`.

## Edit UI

`deckhand.edit_ui` (place it with `ui.use("deckhand.edit_ui")`) is the Component Explorer: every
registered component with its active provider, its slots and extensions and a status badge
(**Bundled**, **Modified**, **Added**, **Conflict**, **Error**); a filter by component id or
provider; the Conflict Chooser; Problems (failed files and warnings); **Open source** (the core's
`open_file` in the editor), **Edit a copy**, **Restore default**, **Reload UI** and, in safe mode,
**Leave safe mode**. **Kit gallery** swaps the list for `deckhand.kit_gallery` (place it yourself
with `ui.use("deckhand.kit_gallery")`): every `ui.kit` helper in its states and the five `size`
steps, drawn with the theme in use. Its controls keep demo state only and dispatch no command;
**‹ Components** goes back.

## Themes

A theme file returns `{id, name, appearance = {dark = tokens, light = tokens}}`.
A theme gives every token name below (the bundled themes all do; components may use any of them)
in a `dark` and a `light` appearance, and passes the contrast check (`theme_check`) in the
appearance in use, else the default look is used with a diagnostic. Wave 4 adds `bg_overlay`,
`text_disabled`, `line_strong`, `focus`, `pressed`, `question`, `offline`, `radius.xl` and
`motion.fast`, `motion.base`, `motion.sheet` (decimal milliseconds, 0–1000; defaults 120/160/200).
The six surfaces require a contrast of at least 4.5:1 for readable text, accents and
status colors, and 3:1 for `focus`. `line_strong` (a field's edge) has no contrast floor: a field is
identified by its fill, keyboard focus by the `focus` ring. Missing or invalid required tokens
fall back to the default theme with a diagnostic.
Radius values are now 4/6/10/14 for sm/md/lg/xl. `shadow` and `scrim` control floating elevation.
`sel` is the selection fill (the bundled looks give the accent at 8–13% alpha; selected text keeps
4.5:1 on it over every surface, hovered or pressed). Selection: a selected, enabled node without a
`border` of its own draws a 2 px leading edge when it is a `ui.tab` in a vertical tab list, a
`ui.tree_item`, or a `ui.button` with `w = "grow"`, child nodes and no `justify = "center"`. The edge
is `<area>_accent` when the node's `bg` is `<area>_sel` (`dock_sel`, `atlas_sel`), else `accent`.
Token names may not contain `/` (`"name/NN"` is a tint): a theme that has one is refused.
`motion` selects the transition speed; pressed and focus feedback are immediate. Native UI
text size and web base font size scale intrinsic control minimums and insets; use `min_h`
instead of fixing text rows. Compact and coarse pointers have a minimum 44-point target.
Tokens:
`accent`, `atlas_accent`, `atlas_bg`, `atlas_line`, `atlas_sel`, `bg`, `bg_app`, `bg_elevated`, `bg_field`, `bg_overlay`, `bg_panel`, `bg_sidebar`, `border`, `dock_accent`, `dock_bg`, `dock_line`, `dock_sel`, `done`, `editor.current_line`, `editor.diff_added`, `editor.diff_modified`, `editor.diff_removed`, `editor.find_match`, `editor.line_number`, `editor.syntax.attribute`, `editor.syntax.comment`, `editor.syntax.constant`, `editor.syntax.escape`, `editor.syntax.function`, `editor.syntax.heading`, `editor.syntax.keyword`, `editor.syntax.link`, `editor.syntax.number`, `editor.syntax.operator`, `editor.syntax.plain`, `editor.syntax.property`, `editor.syntax.punctuation`, `editor.syntax.string`, `editor.syntax.tag`, `editor.syntax.type`, `error`, `fg`, `focus`, `font_family`, `green`, `hi`, `hover`, `line`, `line_strong`, `motion.base`, `motion.fast`, `motion.sheet`, `muted`, `offline`, `pane_dim`, `pop`, `pressed`, `purple`, `question`, `radius.lg`, `radius.md`, `radius.sm`, `radius.xl`, `rail`, `running`, `scrim`, `sel`, `selected`, `selection`, `shadow`, `term.ansi.1`, `term.ansi.10`, `term.ansi.11`, `term.ansi.12`, `term.ansi.13`, `term.ansi.14`, `term.ansi.15`, `term.ansi.16`, `term.ansi.2`, `term.ansi.3`, `term.ansi.4`, `term.ansi.5`, `term.ansi.6`, `term.ansi.7`, `term.ansi.8`, `term.ansi.9`, `term.bg`, `term.cursor`, `term.fg`, `term_selection`, `text`, `text_disabled`, `text_muted`, `text_on_accent`, `text_secondary`, `waiting`, `warm`.

## Examples

`examples/mods/` holds four mods. Each keeps its `mod.toml` and `init.lua` (core hooks) and adds
`ui/` components on this contract:

- `finished-sessions-panel/ui/panel.lua`: extends `workspace.inspector` (a slot) with a component
  and `ui.state`.
- `worktree-session/ui/sidebar.lua`: replaces `deckhand.sidebar`, wrapping it (`ctx.original()`).
- `blocked-permission-bell/ui/badge.lua` and `ui/theme.lua`: a work-bar badge (`workspace.work`) and
  a custom theme (`blocked-permission-bell.amber`).
- `git-fetch-all/ui/fetch.lua`: a button for the `git_fetch_all` action registered in `init.lua`.

Trust names: `bundled`, `user`, `mod`; view kinds: `tab`, `doc`; profiles: `desktop`, `compact`.
