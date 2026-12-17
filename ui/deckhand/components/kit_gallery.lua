-- deckhand.kit_gallery: every ui.kit helper in its states, for people building components and for
-- visual review (Edit UI › Kit gallery; the polish capture shoots it in every look). Demo state only:
-- nothing here dispatches a command.

local k = ui.kit
local SIZES = {"caption", "body", "title", "heading", "display"}
local STATES = {"working", "waiting", "question", "approval", "error", "blocked", "ready", "idle", "stopped", "offline", "success", "unknown"}

local function demo(label)
	return ui.intent("note", {what = label})
end

local function section(key, label, desc, ...)
	return k.group{key = key, label = label, desc = desc, ...}
end

local function body(p, st)
	local type_rows = {}
	for _, size in ipairs(SIZES) do
		type_rows[#type_rows + 1] = k.setting{key = "type:" .. size, label = size,
			control = ui.row{key = "sample", gap = 12, align = "center",
				ui.text{key = "regular", "Harbor checkout", size = size},
				ui.text{key = "medium", "Harbor checkout", size = size, weight = "medium"},
				ui.text{key = "quiet", "Harbor checkout", size = size, fg = "text_secondary"}}}
	end
	local pills = {}
	for _, s in ipairs(STATES) do pills[#pills + 1] = k.status{key = "status:" .. s, state = s} end
	local options = {{"system", "System"}, {"light", "Light"}, {"dark", "Dark"}}
	local looks = {{"study06", "Study 06"}, {"graphite", "Graphite"}, {"warm", "Warm"}, {"ghostty", "Ghostty"}}
	local pick = function(v) return ui.intent("pick", {value = v}) end
	return ui.column{key = "kit_gallery", w = "grow", gap = 24, pad = {8, 0, 24, 0}, role = "region", label = "Kit gallery",
		k.page{key = "page", label = "Kit gallery", desc = "Every ui.kit helper in its states. Build components from these and they follow the theme.",
			scope = k.scope{key = "scope", label = "Scope example", parts = {"Applying settings for",
				k.select{key = "scope_project", label = "Project", value = "global", options = {{"global", "All projects"}, {"harbor", "Harbor"}},
					open = st.open == "scope_project", toggle = ui.intent("open", {id = "scope_project"}), action = pick, min_w = 120, dense = true},
				"on", ui.badge{key = "machine", "This Mac", tone = "secondary"}}}},
		section("type", "Type", "size is independent of tone; quiet text keeps its size with fg = text_secondary.", table.unpack(type_rows)),
		section("buttons", "Buttons", nil,
			k.setting{key = "intents", label = "Intents", desc = "One primary per decision, at the end.",
				control = k.toolbar{key = "row", label = "Button intents",
					k.button{key = "quiet", label = "Quiet", intent = "quiet", on_press = demo("quiet")},
					k.button{key = "danger", label = "Delete…", intent = "danger", on_press = demo("danger")},
					k.button{key = "secondary", label = "Secondary", on_press = demo("secondary")},
					k.button{key = "primary", label = "Primary", intent = "primary", on_press = demo("primary")}}},
			k.setting{key = "disabled", label = "Disabled and loading", desc = "Explain why nearby, never in the button.",
				control = k.toolbar{key = "row", label = "Disabled buttons",
					k.button{key = "off", label = "Unavailable", disabled = true},
					k.button{key = "busy", label = "Saving…", intent = "primary", loading = true}}},
			k.setting{key = "icons", label = "Icon buttons", desc = "Every icon-only control is named.",
				control = k.toolbar{key = "row", label = "Icon buttons",
					k.icon_button{key = "more", label = "More actions for the gallery", icon = "more", on_press = demo("more")},
					k.icon_button{key = "search", label = "Search", icon = "search", on_press = demo("search")},
					k.icon_button{key = "close", label = "Close", icon = "close", on_press = demo("close")}}}),
		section("choices", "Choices", nil,
			k.setting{key = "segmented", label = "Segmented", desc = "Two to five exclusive options.",
				control = k.segmented{key = "mode", label = "Color mode", value = st.mode, options = options, action = function(v) return ui.intent("mode", {value = v}) end}},
			k.setting{key = "select", label = "Select", desc = "Longer lists; the menu floats in bundled components.",
				control = k.select{key = "look", label = "Look", value = st.look, options = looks, open = st.open == "look",
					toggle = ui.intent("open", {id = "look"}), action = function(v) return ui.intent("look", {value = v}) end}},
			k.setting{key = "toggle", label = "Switch", desc = "On or off, applied at once.",
				control = ui.toggle{key = "switch", label = "Example switch", on = st.on, on_toggle = ui.intent("toggle")}}),
		section("fields", "Fields", nil,
			k.setting{key = "field", label = "Name", desc = "A permanent label, help and a local error.",
				control = ui.column{key = "field", w = 280,
					k.field{key = "name", label = "Job name", value = st.name, placeholder = "Nightly checkout", help = "Shown in the sidebar and notifications.",
						error = st.name == "" and "Enter a name" or nil, on_change = ui.intent("name")}}}),
		section("status", "Status", "A glyph and a word, never a colour alone.", ui.row{key = "pills", gap = 8, wrap = true, pad = 16, table.unpack(pills)}),
		k.group{key = "table_group", label = "Table", count = 3,
			k.table{key = "table", label = "Example jobs", columns = {
				{key = "name", label = "Name"}, {key = "schedule", label = "Schedule", w = 150, quiet = true},
				{key = "last", label = "Last run", w = 120, quiet = true, tabular = true}, {key = "status", label = "Status", w = 130, align = "end"}},
				rows = {
					{key = "job:1", label = "Nightly checkout", selected = true, cells = {name = "Nightly checkout", schedule = "Daily at 09:00", last = "2 h ago", status = k.status{key = "s", state = "working"}}},
					{key = "job:2", label = "Weekly accessibility review", cells = {name = "Weekly accessibility review", schedule = "Mondays at 08:30", last = "6 d ago", status = k.status{key = "s", state = "success"}}},
					{key = "job:3", label = "Morning triage", cells = {name = "Morning triage", schedule = "Weekdays at 08:30", last = "Never", status = k.status{key = "s", state = "ready"}}},
				}}},
		k.group{key = "md_group", label = "List and details",
			k.master_detail{key = "md", label = "Harnesses", list_w = 220,
				list = ui.column{key = "items", gap = 0,
					k.list_row{key = "pi", label = "pi", secondary = "Installed 0.70.0", selected = true, on_press = demo("pi")},
					k.list_row{key = "claude", label = "Claude Code", secondary = "Update available", on_press = demo("claude")}},
				detail = ui.column{key = "detail", gap = 0,
					k.setting{key = "model", label = "Model", desc = "Default for new tabs.", control = ui.text{key = "v", "anthropic/sonnet", fg = "text_secondary"}},
					ui.separator{key = "line"},
					k.setting{key = "thinking", label = "Thinking", control = k.segmented{key = "t", label = "Thinking", value = "high", dense = true,
						options = {{"low", "Low"}, {"high", "High"}}, action = function(v) return demo(v) end}}}}},
		k.group{key = "empty_group", label = "Empty state",
			k.empty{key = "empty", label = "No scheduled jobs yet", icon = "clock",
				desc = "A job runs a prompt on a schedule in its project's folder and reports back here.",
				action = k.button{key = "new", label = "New job…", intent = "primary", on_press = demo("new")}}},
		k.feedback{key = "feedback", kind = "error", label = "Couldn't load jobs", detail = "The core did not answer.", action = k.button{key = "retry", label = "Retry", on_press = demo("retry")}},
		(st.note or "") ~= "" and ui.text{key = "note", "Last pressed: " .. st.note, size = "caption", fg = "text_secondary"} or false}
end

return ui.component{
	id = "deckhand.kit_gallery",
	api = 1,
	state = {schema = 1, defaults = {mode = "dark", look = "study06", on = true, name = "Nightly checkout", open = "", note = ""}, retain = {"mode", "look", "on", "name"}},
	select = function(v) return {} end,
	render = function(p, st) return body(p, st) end,
	intents = {
		open = function(st, a) st.open = st.open == a.id and "" or a.id end,
		pick = function(st, a) st.open, st.note = "", a.value end,
		mode = function(st, a) st.mode = a.value end,
		look = function(st, a) st.look, st.open = a.value, "" end,
		toggle = function(st) st.on = not st.on end,
		name = function(st, a) st.name = a.value or "" end,
		note = function(st, a) st.note = a.what end,
	},
}
