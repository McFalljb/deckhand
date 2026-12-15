-- Keep project and machine changes local to the status bar, not the shell.
return ui.component{
	id = "deckhand.location",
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
		return {address = machine .. (project ~= "" and " · " .. project or "")}
	end,
	render = function(p)
		return ui.text{key = "location", p.address, tone = "muted", clip = true}
	end,
}
