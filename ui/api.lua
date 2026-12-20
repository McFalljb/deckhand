-- The UI API, revision 1 (W01 §3.2; the reference is docs/UI-API.md): what a component may use.
-- Generated from src/uiir (node kinds, surface and native kinds, events, profiles, trusts) and
-- src/lua_sandbox/ui_vm.odin (the prop names the walker reads, the ui/deck functions, the
-- ui.component fields); token names are the themes' (ui/deckhand/themes/*.lua: every theme
-- gives the same ones). uilua_test and api_contract_test check every list against the Odin it
-- came from, and that docs/UI-API.md names every entry.
--
-- Editor support (LuaLS / lua-language-server): add this file to "workspace.library" in your
-- .luarc.json; the ---@ annotations below type `ui`, `deck` and a component's functions.

---@alias UiKey string|integer
---@alias UiSize number|"grow"|"fit"|string  -- a number (points), "grow", "fit" or "N%"
---@alias UiTone "default"|"muted"|"secondary"|"accent"|"running"|"waiting"|"done"|"error"|"on_accent"
---@alias UiWeight "regular"|"medium"|"semibold"|"bold"
---@alias UiTextSize "caption"|"body"|"title"|"heading"|"display"  -- text size, independent of tone
---@alias UiAlign "start"|"center"|"end"|"stretch"|"between"
---@alias UiMotion "hover"|"switch"|"slide"
---@alias UiReveal "hover"  -- drawn only while its parent is hovered, focused within or selected (touch: always)
---@alias UiNav "vertical"|"horizontal"|"grid"
---@alias UiLive "polite"|"assertive"
---@alias UiRole "button"|"link"|"heading"|"list"|"listitem"|"tab"|"tablist"|"tree"|"treeitem"|"dialog"|"status"|"region"|"navigation"|"main"|"complementary"|"toolbar"|"menu"|"menuitem"|"textbox"|"checkbox"|"img"|"separator"|"alert"|"log"|"group"
---@alias UiSurfaceKind "terminal"|"editor"|"browser"|"image"|"diff"|"app"|"markdown"
---@alias UiNativeKind "approval"|"origin_label"|"attention"|"recovery"
---@alias UiActionKind "core"|"native"|"intent"|"mod"
---@alias UiProfile "desktop"|"compact"
---@alias UiToken string  -- a theme token name (api.tokens), e.g. "bg_panel", "radius.md"
---@alias UiColor string  -- a colour token, or "<token>/<NN>": it at NN% (1-99) of its alpha, e.g. "accent/12"

---An event's action: deck.act(id, args) (a core command), ui.intent(name, args) (the component's
---own intent) or {action = id, args = {...}, kind = "native"|"mod"}.
---@class UiAction
---@field action string
---@field args? table
---@field kind? UiActionKind

---A node: what ui.* constructors return ({t = kind, key = ..., props..., [1..n] = children}).
---@class UiNode: table

---The props every node may take (the walker reads exactly these: api.props).
---@class UiProps
---@field key? UiKey             -- stable identity among siblings (a logical id, never a row index)
---@field text? string           -- also [1]: ui.text{"hello"}
---@field label? string          -- accessible name (and a button's text)
---@field desc? string           -- accessible description / tooltip
---@field icon? string           -- an icon name the client draws (free-form; unknown: none)
---@field w? UiSize
---@field h? UiSize
---@field grow? boolean|number
---@field min_w? number
---@field max_w? number
---@field min_h? number
---@field max_h? number
---@field pad? number|number[]   -- n, {v, h} or {top, right, bottom, left}
---@field gap? number
---@field align? UiAlign
---@field justify? UiAlign
---@field bg? UiColor
---@field fg? UiColor
---@field border? UiColor
---@field radius? UiToken
---@field weight? UiWeight
---@field size? UiTextSize      -- text size; unset: body, or caption for muted/secondary text
---@field tone? UiTone
---@field motion? UiMotion
---@field reveal? UiReveal|false  -- "hover": a row action shown on hover; its space stays reserved
---@field role? UiRole
---@field live? UiLive
---@field focusable? boolean
---@field focus_order? integer
---@field hide_label? boolean  -- button: accessible label without visible text
---@field hidden? boolean
---@field selected? boolean
---@field active? boolean        -- the same flag as selected (tabs)
---@field disabled? boolean
---@field wrap? boolean
---@field code? boolean  -- monospaced text, or a multiline field with a source gutter
---@field tabular? boolean  -- equal-width digits in text
---@field replace_parent? boolean  -- a page within a modal, not a second overlay
---@field save_key? boolean  -- the modal's Save button
---@field file_keys? boolean  -- ui.tree: reserve file commands while a bundled row has focus
---@field shortcut? 'f2'|'cmd+backspace'|'cmd+z'|'j'|'k'|'a'|'d'|'x'|'cmd+1'|'cmd+2'|'cmd+3'|'cmd+4'|'cmd+5'|'cmd+6'|'cmd+7'|'cmd+8'|'cmd+9'|'opt+cmd+1'|'opt+cmd+2'|'opt+cmd+3'|'opt+cmd+4'|'opt+cmd+5'|'opt+cmd+6'|'cmd+c'|'cmd+x'|'cmd+v'|'cmd+d'|'cmd+a'|'space'  -- workspace buttons or pane tabs
---@field clip? boolean
---@field elide? "middle"|"end"  -- single-line ui.text, full value retained
---@field on_press? UiAction
---@field on_change? UiAction
---@field on_submit? UiAction
---@field on_select? UiAction  -- focused bundled button with on_press: Space
---@field on_toggle? UiAction
---@field on_drop? UiAction
---@field on_context? UiAction
---@field on_double_click? UiAction
---@field on_drag? UiAction   -- source intent preset, not invoked; accepting on_drop receives payload, zone and alt
---@field [integer] UiNode|string|false|nil  -- children (false/nil: skipped)

---@class UiScrollProps: UiProps
---@field axis? "x"|"y"
---@class UiSplitProps: UiProps
---@field dir? "row"|"column"|"vertical"
---@field ratio_key? string
---@class UiFocusGroupProps: UiProps
---@field nav? UiNav
---@class UiToggleProps: UiProps
---@field on? boolean
---@class UiFieldProps: UiProps
---@field value? string
---@field placeholder? string
---@class UiDialogProps: UiProps
---@field title? string
---@field placement? "center"|"end"
---@field modal? boolean
---@field dismiss? boolean  -- default true: outside click and Close use on_toggle; false leaves Esc unchanged
---@class UiMarkdownProps: UiProps
---@field src? string
---@class UiDiffProps: UiProps
---@field view? string
---@class UiIconProps: UiProps
---@field name? string  -- skipper: small full-colour mark; deckhand: app tile. Both ignore fg; equal w and h (16–128).
---@class UiVirtualListProps: UiProps
---@field items table
---@field render fun(item: any): UiNode
---@field key? fun(item: any): UiKey
---@class UiSurfaceProps: UiProps
---@field kind UiSurfaceKind
---@field view string|integer    -- "tab:<id>" | "doc:<id>" (a number: a tab id)
---@field mirror? boolean
---@class UiNativeProps: UiProps
---@field kind UiNativeKind      -- bundled components only (protected: Odin draws and answers it)
---@field ref? string
---@class UiSlotProps: UiProps
---@field fallback? UiNode

---What render() and compact() get as ctx.
---@class UiCtx
---@field profile UiProfile
---@field component string
---@field original? fun(): UiNode  -- a wrapping replacement: the component it replaced

---@class UiState
---@field schema? integer
---@field defaults? table
---@field persist? string[]
---@field retain? string[]  -- live reload only, not written to ui-state.json
---@field migrate? fun(old: table, from: integer): table

---@class UiComponentSpec
---@field id? string             -- default: "<provider>.<file name>"
---@field slot? string           -- extend this slot (like deck.ui.extend)
---@field order? integer
---@field api? integer           -- the UI API it was written for (another: refused, with a diagnostic)
---@field select? fun(view: DeckView): table
---@field render fun(props: table, st: table, ctx: UiCtx): UiNode
---@field compact? fun(props: table, st: table, ctx: UiCtx): UiNode
---@field state? UiState
---@field intents? table<string, fun(st: table, args: table)>

---@class UiKit
---@field banner fun(props: table): UiNode
---@field button fun(props: table): UiNode
---@field card fun(props: table): UiNode
---@field dialog fun(props: table): UiNode
---@field dialog_header fun(props: table): UiNode
---@field feedback fun(props: table): UiNode
---@field field fun(props: table): UiNode
---@field icon_button fun(props: table): UiNode
---@field key_value fun(props: table): UiNode
---@field list_row fun(props: table): UiNode
---@field local_projects fun(view: table): table[]
---@field project_choices fun(props: table): UiNode
---@field project_listed fun(project: table, show_hidden?: boolean): boolean
---@field project_name fun(project: table): string
---@field menu fun(props: table): UiNode
---@field menu_item fun(props: table): UiNode
---@field section fun(props: table): UiNode
---@field status fun(props: table): UiNode
---@field session_icon fun(session: table, chat?: boolean): string
---@field status_icon fun(state: string): string
---@field title fun(props: table): UiNode
---@field toolbar fun(props: table): UiNode

---@class UI
---@field kit UiKit
---@field api integer
---@field tokens table<string, string>  -- the theme's token names (values stay in the host)
---@field row fun(props: UiProps|string): UiNode
---@field column fun(props: UiProps|string): UiNode
---@field stack fun(props: UiProps|string): UiNode
---@field grid fun(props: UiProps|string): UiNode
---@field split fun(props: UiSplitProps): UiNode
---@field scroll fun(props: UiScrollProps): UiNode
---@field virtual_list fun(props: UiVirtualListProps): UiNode
---@field spacer fun(props?: UiProps): UiNode
---@field separator fun(props?: UiProps): UiNode
---@field text fun(props: UiProps|string): UiNode
---@field icon fun(props: UiIconProps): UiNode
---@field badge fun(props: UiProps|string): UiNode
---@field markdown fun(props: UiMarkdownProps): UiNode
---@field diff fun(props: UiDiffProps): UiNode
---@field button fun(props: UiProps): UiNode
---@field toggle fun(props: UiToggleProps): UiNode
---@field field fun(props: UiFieldProps): UiNode
---@field menu fun(props: UiProps): UiNode
---@field menu_item fun(props: UiProps): UiNode
---@field tree fun(props: UiProps): UiNode
---@field tree_item fun(props: UiProps): UiNode
---@field tabs fun(props: UiProps): UiNode
---@field tab fun(props: UiProps): UiNode
---@field table fun(props: UiProps): UiNode
---@field dialog fun(props: UiDialogProps): UiNode
---@field tooltip fun(props: UiProps): UiNode
---@field focus_group fun(props: UiFocusGroupProps): UiNode
---@field surface fun(props: UiSurfaceProps): UiNode
---@field native fun(props: UiNativeProps): UiNode
---@field slot fun(id: string, props?: UiSlotProps): UiNode
---@field use fun(component_id: string, props?: {key?: UiKey}): UiNode
---@field component fun(spec: UiComponentSpec): UiComponentSpec
---@field intent fun(name: string, args?: table): UiAction

---deck.view: select()'s argument; each field a selector's JSON (read = a dependency).
---@class DeckView
---@field workspaces? table items[]: kind ("chat"|"dry_dock"|"project"), listed (boolean), display (disambiguated string).
---@field window? {last_result?: {seq: integer, command: string, ok: boolean, error: string, data: any}, default_flags: table<string, string>, request?: table} Bundled local components only
---@field sessions? table open[]: attention_tier ("needs_you"|"working"|"done"), attention_rank (1..4), sort_order (recent, name, created, attention: 1-based positions).
---@field agents? table items[].fleet_rank: 1 waiting, 2 error, 3 question, 4 unseen, 9 other.
---@field tabs? table
---@field panes? table
---@field files? table
---@field docs? table
---@field jobs? table
---@field atlas? table mods.items[]: waiting_approval and needs_you (booleans). Memory capacities describe USER.md. Timeline replies are private to window.last_result.
---@field settings? table Project Settings: memory_projects is a list of {id, label, linked} on the local Mac.
---@field status? table Check allowed.memory_timeline and allowed.memory_forget_block before timeline actions.
---@field desk? table
---@field usage? table
---@field tools? {actions?: table[], kinds?: string[], adapters?: {id: string, name: string, builtin: boolean, isolation_support?: "none"|"partial"|"full", isolation_note?: string, order?: string[], native_files?: string[]}[], caps?: table[], project?: table, catalog?: {error?: string, managed_only_default?: boolean, managed_only_here?: "inherit"|"on"|"off", managed_only_effective?: boolean, items?: table[]}, compare?: table, templates?: table, instructions?: table, undo?: table}
---@field mods? table
---@field notifications? table
---@field attention? table `inbox_pending` counts Atlas Inbox decisions; `pending_proposals` counts agent proposals only.
---@field client? {profile: UiProfile, platform: string, width_class: "wide"|"medium"|"narrow", height_class: "tall"|"short", caps: {surfaces: boolean, local_window: boolean}}
---@field actions? table
---@field navigation? table
---@field library? table Bundled components only
---@field services? table

---The deck.ui.inspect() snapshot (bundled components; select or an intent).
---@class DeckUiSnapshot
---@field components table[]     -- {id, provider, trust, status, render, slot, winner, overridden, restored, diagnostics, last_error, name, source?, path?, override_path?, extensions, replacers}
---@field conflicts table[]      -- {component, winner, candidates = {{provider, by}}}
---@field diagnostics table[]    -- {provider, component, name, source?, path?, line, level, text}
---@field broken table[]         -- {provider, component, name, source?, path?, line, text, fallback}
---@field themes string[]
---@field active_theme string
---@field safe_mode boolean
---@field local boolean          -- false: a web or compact client (no paths)

---@class DeckUi
---@field api integer
---@field extend fun(slot: string, component_id: string, opts?: {order?: integer})
---@field replace fun(component_id: string, by_id: string, opts?: {wrap?: boolean})
---@field layout fun(name: string, render: (fun(props: table, st: table, ctx: UiCtx): UiNode)|UiComponentSpec)
---@field theme fun(id: string, theme: {name?: string, appearance: {dark: table, light: table}})
---@field command fun(id: string, spec?: {title?: string, action?: string})
---@field keybinding fun(chord: string, action_id: string)
---@field inspect (fun(node_key_or_component_id: string): table|nil)|(fun(): DeckUiSnapshot)
---@field restore fun(component_id: string)
---@field choose fun(component_id: string, provider_id: string)

---@class DeckActions
---@field dispatch fun(action: UiAction)
---@field list fun(): {id: string, title: string, action: string}[]
---@field applicable fun(id: string, args?: table): boolean

---@class DeckTimer
---@field after fun(ms: integer, intent_name: string)

---@class Deck
---@field log fun(...: any)
---@field act fun(id: string, args?: table): UiAction
---@field exec fun(spec: {argv?: string[], cmd?: string, cwd?: string})
---@field actions DeckActions
---@field timer DeckTimer
---@field ui DeckUi

---@type UI
ui = ui
---@type Deck
deck = deck

return {
	API_REVISION = 1,
	IR_WIRE = 1,
	node_kinds = {
		"row", "column", "stack", "grid", "split", "scroll", "virtual_list", "spacer",
		"separator", "text", "icon", "badge", "markdown", "diff", "button", "toggle",
		"field", "menu", "menu_item", "tree", "tree_item", "tabs", "tab", "table",
		"dialog", "tooltip", "focus_group", "slot", "surface", "native",
	},
	surface_kinds = {
		"terminal", "editor", "browser", "image", "diff", "app", "markdown",
	},
	native_kinds = {
		"approval", "origin_label", "attention", "recovery",
	},
	events = {
		"press", "change", "submit", "select", "toggle", "drop", "context", "double_click", "drag",
	},
	profiles = {
		"desktop", "compact",
	},
	tones = {
		"default", "muted", "secondary", "accent", "running", "waiting", "done", "error",
		"on_accent",
	},
	weights = {
		"regular", "medium", "semibold", "bold",
	},
	sizes = {
		"caption", "body", "title", "heading", "display",
	},
	aligns = {
		"start", "center", "end", "stretch", "between",
	},
	motions = {
		"hover", "switch", "slide",
	},
	reveals = {
		"hover",
	},
	navs = {
		"vertical", "horizontal", "grid",
	},
	lives = {
		"polite", "assertive",
	},
	roles = {
		"button", "link", "heading", "list", "listitem", "tab", "tablist", "tree",
		"treeitem", "dialog", "status", "region", "navigation", "main", "complementary", "toolbar",
		"menu", "menuitem", "textbox", "checkbox", "img", "separator", "alert", "log",
		"group",
	},
	action_kinds = {
		"core", "native", "intent", "mod",
	},
	view_kinds = {"tab", "doc"},
	trusts = {"bundled", "user", "mod"},
	-- ui.* beside the node constructors (node_kinds minus "slot": ui.slot is its own)
	kit = {"banner", "button", "card", "dialog", "dialog_header", "empty", "feedback", "field", "group", "icon_button", "key_value", "list_row", "local_projects", "master_detail", "menu", "menu_item", "page", "project_choices", "project_listed", "project_name", "scope", "section", "segmented", "select", "session_icon", "setting", "status", "status_icon", "table", "title", "toolbar"},
	ui_functions = {"slot", "use", "component", "intent"},
	deck_functions = {"log", "act", "exec"},
	deck_ui = {"extend", "replace", "layout", "theme", "command", "keybinding", "inspect", "restore", "choose"},
	deck_actions = {"dispatch", "list", "applicable"},
	deck_timer = {"after"},
	component_fields = {"id", "slot", "order", "api", "select", "render", "compact", "state", "intents"},
	-- the props the walker reads (sorted)
	props = {
		"active", "align", "axis", "bg", "border", "clip", "code", "desc", "dir", "disabled", "dismiss", "elide", "fallback",
		"fg", "file_keys", "focus_order", "focusable", "gap", "grow", "h", "hidden", "hide_label", "icon", "items", "justify",
		"key", "kind", "label", "live", "max_h", "max_w", "min_h", "min_w", "mirror", "modal",
		"motion", "name", "nav", "on", "on_change", "on_context", "on_double_click", "on_drag", "on_drop", "on_press", "on_select", "on_submit",
		"on_toggle", "pad", "placeholder", "placement", "radius", "ratio_key", "ref", "render", "replace_parent", "reveal", "role", "save_key", "selected", "shortcut", "size", "src",
		"tabular", "text", "title", "tone", "value", "view", "w", "weight", "wrap",
	},
	slots = {"workspace.navigator", "workspace.work", "workspace.inspector", "workspace.overlay", "workspace.jobs", "inspector.sections", "picker.library"},
	-- Core projections in delivery order.
	selectors = {
		"workspaces", "sessions", "agents", "tabs", "panes", "files", "docs", "jobs", "atlas",
		"settings", "status", "desk", "usage", "tools", "mods", "notifications", "attention", "client",
		"actions", "navigation", "library", "services",
	},
	bundled_selectors = {"library"},
	tokens = {
		"accent", "atlas_accent", "atlas_bg", "atlas_line", "atlas_sel", "bg",
		"bg_app", "bg_elevated", "bg_field", "bg_overlay", "bg_panel", "bg_sidebar",
		"border", "dock_accent", "dock_bg", "dock_line", "dock_sel", "done",
		"editor.current_line", "editor.diff_added", "editor.diff_modified", "editor.diff_removed", "editor.find_match", "editor.line_number",
		"editor.syntax.attribute", "editor.syntax.comment", "editor.syntax.constant", "editor.syntax.escape", "editor.syntax.function", "editor.syntax.heading",
		"editor.syntax.keyword", "editor.syntax.link", "editor.syntax.number", "editor.syntax.operator", "editor.syntax.plain", "editor.syntax.property",
		"editor.syntax.punctuation", "editor.syntax.string", "editor.syntax.tag", "editor.syntax.type", "error", "fg",
		"focus", "font_family", "green", "hi", "hover", "line",
		"line_strong", "motion.base", "motion.fast", "motion.sheet", "muted", "offline",
		"pane_dim", "pop", "pressed", "purple", "question", "radius.lg",
		"radius.md", "radius.sm", "radius.xl", "rail", "running", "scrim",
		"sel", "selected", "selection", "shadow", "term.ansi.1", "term.ansi.10",
		"term.ansi.11", "term.ansi.12", "term.ansi.13", "term.ansi.14", "term.ansi.15", "term.ansi.16",
		"term.ansi.2", "term.ansi.3", "term.ansi.4", "term.ansi.5", "term.ansi.6", "term.ansi.7",
		"term.ansi.8", "term.ansi.9", "term.bg", "term.cursor", "term.fg", "term_selection",
		"text", "text_disabled", "text_muted", "text_on_accent", "text_secondary", "waiting",
		"warm",
	},
}
