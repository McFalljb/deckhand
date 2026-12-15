-- Fixed destinations after the scrolling session list and Dry Docks.
return ui.component{
	id = "deckhand.navigation", slot = "workspace.navigator", order = 2,
	state = {schema = 1, defaults = {folder = false}},
	select = function(v)
		local platform = (v.client or {}).platform
		return {web = platform == "web", mac = platform == "macos", jobs = (v.tabs or {}).job_count, tab = (v.status or {}).left_tab}
	end,
	render = function(p, st)
		local function nav(key, icon, label, desc, action, selected)
			return ui.button{key = key, icon = icon, label = label, desc = desc, w = "grow", h = 29, selected = selected, on_press = action}
		end
		return ui.column{key = "actions", pad = {0, 8, 6, 8}, role = "navigation",
			ui.slot("picker.library", {key = "library_links"}),
			ui.button{key = "folder", icon = "folder_open", label = "Open folder…", w = "grow", h = 29,
				on_press = p.web and ui.intent("folder") or {kind = "native", action = "add_project"},
				p.mac and ui.tooltip{key = "tip", "Open a folder or drop folders on the Bridge to add projects"} or false},
			nav("jobs", "clock", "All jobs", tostring(p.jobs or 0), deck.act("set_left_tab", {tab = "all_jobs", keep_layout = true}), p.tab == "all_jobs"),
			nav("tools", "deck", "All workspace tools", nil, deck.act("set_left_tab", {tab = "inventory", keep_layout = true}), p.tab == "inventory"),
			nav("library", "file_package", "Tool library", nil, deck.act("set_focus", {widget = "settings_tools"})),
			ui.separator{key = "settings_line"},
			nav("settings", "sliders", "Settings", "⌘,", deck.act("set_focus", {widget = "settings"})),
			st.folder and ui.dialog{key = "dialog", title = "Open folder", modal = true, on_toggle = ui.intent("folder"),
				ui.field{key = "path", placeholder = "Folder on this Mac · Enter to open", on_submit = ui.intent("add")}} or false}
	end,
	compact = function() return ui.row{key = "actions", hidden = true} end,
	intents = {
		folder = function(st) st.folder = not st.folder end,
		add = function(st, a)
			if (a.value or "") == "" then return end
			st.folder = false
			deck.actions.dispatch(deck.act("add_project", {cwd = a.value}))
		end,
	},
}
