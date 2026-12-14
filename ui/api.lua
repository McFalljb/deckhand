-- The UI API, revision 1 (W01 §3.2): what a component may use. Generated from src/uiir
-- (node kinds, surface and native kinds, events, profiles) and src/lua_sandbox/ui_vm.odin (the
-- prop names the walker reads); token names are the themes' (ui/deckhand/themes/*.lua: every
-- theme gives the same ones). uilua_test checks every list against the Odin it came from.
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
		"press", "change", "submit", "select", "toggle", "drop", "context",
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
	aligns = {
		"start", "center", "end", "stretch", "between",
	},
	motions = {
		"hover", "switch", "slide",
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
	slots = {"workspace.navigator", "workspace.work", "workspace.inspector", "workspace.overlay", "workspace.jobs", "inspector.sections"},
	selectors = {
		"workspaces", "sessions", "agents", "tabs", "panes", "files", "docs", "jobs", "atlas",
		"settings", "status", "usage", "tools", "mods", "notifications", "attention", "client",
	},
	tokens = {
		"accent", "bg", "bg_app", "bg_elevated", "bg_field", "bg_panel",
		"bg_sidebar", "border", "done", "editor.current_line", "editor.diff_added", "editor.diff_modified",
		"editor.diff_removed", "editor.find_match", "editor.line_number", "editor.syntax.attribute", "editor.syntax.comment", "editor.syntax.constant",
		"editor.syntax.escape", "editor.syntax.function", "editor.syntax.heading", "editor.syntax.keyword", "editor.syntax.link", "editor.syntax.number",
		"editor.syntax.operator", "editor.syntax.plain", "editor.syntax.property", "editor.syntax.punctuation", "editor.syntax.string", "editor.syntax.tag",
		"editor.syntax.type", "error", "fg", "font_family", "green", "hi",
		"hover", "line", "muted", "pane_dim", "pop", "purple",
		"radius.lg", "radius.md", "radius.sm", "rail", "running", "scrim",
		"sel", "selected", "selection", "shadow", "term.ansi.1", "term.ansi.10",
		"term.ansi.11", "term.ansi.12", "term.ansi.13", "term.ansi.14", "term.ansi.15", "term.ansi.16",
		"term.ansi.2", "term.ansi.3", "term.ansi.4", "term.ansi.5", "term.ansi.6", "term.ansi.7",
		"term.ansi.8", "term.ansi.9", "term.bg", "term.cursor", "term.fg", "term_selection",
		"text", "text_muted", "text_on_accent", "text_secondary", "waiting", "warm",
	},
}
