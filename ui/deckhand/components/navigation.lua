-- Fixed destinations after the scrolling session list and Dry Docks.
local k = ui.kit
return ui.component{
	id = "deckhand.navigation", slot = "workspace.navigator", order = 2,
	select = function(v)
		local mac = v.client.caps.local_window
		local ws = v.workspaces or {}
		return {narrow = v.client.width_class == "narrow", folder_note = (not mac or ws.open_folder == false) and "at your Mac · " .. (ws.host or "Deckhand host") or nil, mac = mac, jobs = (v.tabs or {}).job_count, tab = (v.navigation or v.status or {}).left_tab}
	end,
	render = function(p, st)
		local function nav(key, icon, label, desc, action, selected)
			return k.button{intent = "quiet", dense = true, justify = "start", clip = true, key = key, icon = icon, label = label, desc = desc, w = "grow", selected = selected, on_press = action}
		end
		return ui.column{key = "actions", pad = {0, 8, 8, 8}, role = "navigation",
			ui.slot("picker.library", {key = "library_links"}),
			not p.narrow and k.button{intent = "quiet", dense = true, justify = "start", clip = true, key = "folder", icon = "folder_open", label = "Open folder…", desc = p.folder_note or p.mac and "⌘O" or nil, w = "grow",
				disabled = p.folder_note ~= nil, on_press = not p.folder_note and {kind = "native", action = "open_folder"} or nil,
				p.mac and ui.tooltip{key = "tip", "Open a folder or file in the IDE without adding a project"} or false} or false,
			not p.narrow and nav("jobs", "clock", "All jobs", tostring(p.jobs or 0), deck.act("set_left_tab", {tab = "all_jobs", keep_layout = true}), p.tab == "all_jobs") or false,
			not p.narrow and nav("tools", "deck", "All workspace tools", nil, deck.act("set_left_tab", {tab = "inventory", keep_layout = true}), p.tab == "inventory") or false,
			not p.narrow and nav("library", "file_package", "Tool library", nil, deck.act("set_focus", {widget = "settings_tools"})) or false,
			ui.separator{key = "settings_line"},
			nav("settings", "sliders", "Settings", "⌘,", deck.act("set_focus", {widget = "settings"}))}
	end,
	compact = function() return ui.row{key = "actions", hidden = true} end,
}
