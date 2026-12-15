-- deckhand.handoff: explicit handoff (W09 D05; placed by the root over the work area). Keeps the
-- single-view model: when a paired browser holds the view, say which one (the core names it) and
-- offer Take Back on the Mac (focus_session: the session shows here again; the agent never restarts);
-- when the session on screen is another machine's, name it and offer Reconnect or Take Back
-- (machine_connect: "Take back from its own window, or retry"). Nothing to say: an empty hidden
-- row (no layout, no focus stop). A notification never moves control by itself.
-- Reads deck.view.notifications (.web), deck.view.status and deck.view.workspaces (.machines).
local k = ui.kit
local function view(p, compact)
	local kids = {}
	if p.viewer ~= "" then
		kids[#kids + 1] = ui.text{key = "viewer", "Viewed in " .. p.viewer, weight = "medium", live = "polite", grow = 1, wrap = true}
		if p.session ~= 0 then kids[#kids + 1] = k.button{key = "view_here", label = p.mac and "Take Back" or "View here", on_press = deck.act("focus_session", {session = p.session})} end
	elseif p.machine ~= 0 then
		local m = p.machines[p.machine]
		kids[#kids + 1] = ui.text{key = "machine", "On " .. (m and m.name or "another machine") ..
			((m and m.status ~= "online") and (" · " .. m.status) or ""), weight = "medium", live = "polite", grow = 1, wrap = true}
		if m and m.status ~= "online" and not p.connect then
			kids[#kids + 1] = k.feedback{key = "host", kind = "mac", label = "Reconnect " .. m.name, host = p.host,
				detail = "Only the host can reconnect a machine."}
		elseif m and m.status ~= "online" then
			kids[#kids + 1] = k.button{key = "take_back", label = m.status == "taken" and "Take Back" or "Reconnect", on_press = deck.act("machine_connect", {no = p.machine})}
		end
	end
	if #kids == 0 then return ui.row{key = "handoff", hidden = true} end
	return ui.row{key = "handoff", gap = 8, align = "center", pad = compact and 4 or {4, 8, 4, p.clearance and 82 or 8}, bg = "bg_elevated", border = "border", role = "status",
		table.unpack(kids)}
end

return ui.component{
	id = "deckhand.handoff",
	select = function(v)
		local n, st, ws = v.notifications or {}, v.desk or v.status or {}, v.workspaces or {}
		local machines = {}
		for _, m in ipairs(ws.machines or {}) do machines[m.no] = m end
		return {connect = (ws.allowed or {}).machine_connect == true, host = st.host_name or "Deckhand host",
			mac = v.client.caps.local_window, clearance = st.left_open == false and v.client.caps.local_window,
			viewer = (n.web or {}).viewer or "", session = st.current_session or 0, machine = st.machine or 0, machines = machines}
	end,
	render = function(p) return view(p, false) end,
	compact = function(p) return view(p, true) end,
}
