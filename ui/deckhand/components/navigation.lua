-- Keep the same targets below the session viewport in either height class.
local k = ui.kit
return ui.component{
	id = "deckhand.navigation", slot = "workspace.navigator", order = 2,
	select = function(v)
		return {strip = v.client.height_class == "short", jobs = (v.tabs or {}).job_count, tab = (v.desk or v.navigation or v.status or {}).left_tab}
	end,
	render = function(p, st)
		-- The button's fg inks its glyph in the area's colour (POLISH-V2.md Colour); the label keeps the text colour.
		local function nav(key, icon, label, desc, action, selected, ink)
			return k.button{strip = p.strip, intent = "quiet", dense = true, justify = "start", clip = true, key = key, icon = icon, label = label, desc = p.strip and desc or nil,
				w = "grow", selected = selected, on_press = action, fg = ink, hide_label = not p.strip or nil,
				not p.strip and ui.text{key = "label", label, fg = "text", clip = true, elide = "end"} or false,
				not p.strip and desc and ui.text{key = "count", desc, size = "caption", fg = "text_secondary", tabular = true} or false}
		end
		return (p.strip and ui.row or ui.column){key = "actions", pad = p.strip and {0, 2, 2, 2} or {0, 8, 8, 8}, role = "navigation",
			p.strip and ui.use("deckhand.dry_dock_reopen", {key = "pinned_docks", w = "14%"}) or false,
			ui.slot("picker.library", {key = "library_links", w = p.strip and "43%" or nil}),
			nav("jobs", "clock", "All jobs", (p.jobs or 0) > 0 and tostring(p.jobs) or nil, deck.act("set_left_tab", {tab = "all_jobs", keep_layout = true}), p.tab == "all_jobs", "warm"),
			nav("usage", "info", "Usage", nil, deck.act("set_focus", {widget = "usage"}), nil, "running"),
			not p.strip and ui.separator{key = "settings_line"} or false,
			nav("settings", "sliders", "Settings", "⌘,", deck.act("set_focus", {widget = "settings"}), nil, "offline")}
	end,
	compact = function() return ui.row{key = "actions", hidden = true} end,
}
