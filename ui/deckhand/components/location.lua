-- Machine and split context for the active workspace, under its title.
return ui.component{
	id = "deckhand.location",
	select = function(v)
		local st, ws, machine = v.desk or v.status or {}, v.workspaces or {}, "This Mac"
		local no = st.machine or 0
		for _, x in ipairs(ws.items or {}) do
			if x.id == (st.session_project or ws.selected) then no = x.machine or no end
		end
		for _, x in ipairs(ws.machines or {}) do if x.no == no then machine = x.name end end
		local split
		local mode = st.left_tab or "sessions"
		if mode == "sessions" or mode == "files" or mode == "changes" then
			for _, s in ipairs((v.panes or {}).sessions or {}) do
				if s.session == st.current_session then
					local view = mode == "sessions" and s or s.ide or {}
					local count = #(view.panes or {})
					split = (view.zoomed or 0) ~= 0 and "Zoomed" or count > 1 and count .. " panes" or nil
					break
				end
			end
		end
		return {address = split and (machine .. " · " .. split) or machine}
	end,
	render = function(p)
		return ui.text{key = "location", p.address, tone = "muted", w = "grow", clip = true, elide = "end"}
	end,
}
