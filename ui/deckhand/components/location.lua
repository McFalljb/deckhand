-- Keep project and machine changes local to the status bar, not the shell.
return ui.component{
	id = "deckhand.location",
	select = function(v)
		local st, ws, project, machine = v.status or {}, v.workspaces or {}, "", "This Mac"
		for _, x in ipairs(ws.items or {}) do
			if x.id == (st.session_project or ws.selected) then project = x.label or "" end
		end
		for _, x in ipairs(ws.machines or {}) do if x.no == st.machine then machine = x.name end end
		return {address = machine .. (project ~= "" and " · " .. project or "")}
	end,
	render = function(p)
		return ui.text{key = "location", p.address, tone = "muted", clip = true}
	end,
}
