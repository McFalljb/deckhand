-- Machine and split context for the active workspace, after its title in the header: the
-- machine only when it is not this one, and the pane count while split or zoomed.
return ui.component{
	id = "deckhand.location",
	select = function(v)
		local st, ws = v.desk or v.status or {}, v.workspaces or {}
		local no, machine = st.machine or 0, nil
		for _, x in ipairs(ws.items or {}) do
			if x.id == (st.session_project or ws.selected) then no = x.machine or no end
		end
		if no ~= 0 then
			for _, x in ipairs(ws.machines or {}) do if x.no == no then machine = x.name end end
		end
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
		local parts = {}
		if machine then parts[#parts + 1] = machine end
		if split then parts[#parts + 1] = split end
		return {address = #parts > 0 and table.concat(parts, " · ") or nil}
	end,
	render = function(p)
		-- A column of its own measures the elided text in one pass (a long machine name ends in …).
		return ui.column{key = "location", w = "grow", min_w = 72, clip = true, hidden = p.address == nil,
			ui.text{key = "address", p.address or "", size = "caption", fg = "text_secondary", w = "100%", elide = "end"}}
	end,
}
