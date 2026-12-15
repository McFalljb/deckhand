-- Keep project and machine changes local to the status bar, not the shell.
local function applied(p)
	local x = p.applied
	local rows = {}
	local function row(key, title, value, source)
		local known = value ~= nil and value ~= ""
		rows[#rows + 1] = ui.row{key = key, gap = 8, pad = {6, 0}, align = "center",
			ui.column{key = "info", gap = 3, w = "grow",
				ui.text{key = "label", title, weight = "medium", wrap = true},
				ui.text{key = "source", known and source or "Unknown", tone = "muted", wrap = true}},
			known and ui.badge{key = "value", tostring(value), tone = "secondary"} or false}
	end
	row("model", "Model", x.model, "Reported by this session")
	if (x.thinking or "") ~= "" then row("thinking", "Thinking", x.thinking, "Reported by this session") end
	row("account", "Account", x.account, "Tab · saved for this session")
	row("flags", "Tab flags", x.overrides, "Overrides on this tab")
	row("defaults", "Harness flags", x.flag_count, "Configured default (applies to new sessions)")
	for _, group in ipairs({{"layer", "Instructions", x.instructions}, {"skill", "Skills", x.skills}}) do
		local key, title, items = table.unpack(group)
		local state = not items and "Unknown" or #items == 0 and "None configured" or key == "layer" and ("Apply evidence: " .. (x.evidence or "none")) or "Configured for this harness"
		row(key, title, state, "Current configuration · not a launch record")
		for i, item in ipairs(items or {}) do
			row(key .. ":" .. i, item.name, item.source, key == "skill" and "Configured · not confirmed for this tab" or item.delivery or "Unknown")
		end
	end
	local close = ui.intent("applied")
	return ui.dialog{key = "applied-dialog", label = "What's applied to this tab", modal = true, w = 474, max_h = 540, gap = 10, pad = 16, bg = "pop", on_toggle = close,
		ui.row{key = "head", gap = 8, align = "center",
			ui.text{key = "title", "What's applied to this tab", weight = "bold", role = "heading", w = "grow"},
			ui.badge{key = "harness", x.harness, tone = "accent"}, ui.button{key = "done", label = "Done", on_press = close}},
		ui.scroll{key = "facts", grow = 1, pad = 10, bg = "bg_panel", radius = "radius.md", table.unpack(rows)},
		ui.row{key = "foot", gap = 8, wrap = true,
			ui.button{key = "edit-flags", label = "Edit flags…", disabled = not p.local_user,
				on_press = p.local_user and ui.intent("applied", {edit = x.harness}) or nil},
			not p.local_user and ui.text{key = "here", "Edit at your Mac · " .. p.host, tone = "muted"} or false}}
end

return ui.component{
	id = "deckhand.location",
	state = {schema = 1, defaults = {tab = 0}},
	select = function(v)
		local st, ws, project, machine = v.status or {}, v.workspaces or {}, "", "This Mac"
		if st.workspace then return {address = "This Mac · " .. st.workspace .. " / Folder"} end
		if st.left_tab == "all_jobs" then return {address = "All machines · Job schedules"} end
		if st.left_tab == "inventory" then return {address = "All workspace tools"} end
		if st.left_tab == "docks" then return {address = "This Mac · Dry Docks"} end
		if (st.left_tab or "sessions") == "sessions" and (st.focus_widget == "atlas" or st.home_open) then
			return {address = "This Mac · Atlas / Across projects"}
		end
		local no = st.machine or 0
		for _, x in ipairs(ws.items or {}) do
			if x.id == (st.session_project or ws.selected) then project, no = x.name ~= nil and x.name ~= "" and x.name or x.label or "", x.machine or no end
		end
		for _, x in ipairs(ws.machines or {}) do if x.no == no then machine = x.name end end
		local x = (v.tabs or {}).applied
		return {address = machine .. (project ~= "" and " · " .. project or ""),
			applied = x and x.tab == st.active_tab and st.left_tab ~= "files" and x or nil,
			local_user = (v.client or {}).platform == "macos", host = st.host_name or "Deckhand host"}
	end,
	render = function(p, st)
		if not p.applied then return ui.text{key = "location", p.address, tone = "muted", clip = true} end
		return ui.row{key = "location", align = "center", gap = 8,
			ui.text{key = "address", p.address, tone = "muted", clip = true},
			ui.button{key = "applied", label = "What's applied to this tab", icon = "sliders", fg = "hi", h = 22, pad = {0, 4}, on_press = ui.intent("applied", {tab = p.applied.tab})},
			st.tab == p.applied.tab and applied(p) or false}
	end,
	intents = {
		applied = function(st, a)
			st.tab = a.tab or 0
			if a.edit then deck.actions.dispatch(deck.act("set_focus", {widget = "settings:" .. a.edit .. "_default_flags"})) end
		end,
	},
}
