-- Overview when no session has the canvas. Each session appears exactly once.
local k = ui.kit
local GROUPS = {{"needs", "Needs you"}, {"working", "Working"}, {"ready", "Other sessions"}}

local function view(p, st, compact)
	local groups, rows, menu = {{}, {}, {}}, {}, false
	for _, s in ipairs(p.sessions) do
		if not s.home then
			local i = (s.waiting or s.error or s.question and not s.working or s.unseen) and 1 or s.working and 2 or 3
			local g = groups[i]
			local sid = s.pi_session_id or ""
			local name = (s.title or "") ~= "" and s.title or "Untitled session"
			local state = s.waiting and "waiting" or s.error and "error" or s.working and "working" or s.question and "question" or s.done and "success" or "unknown"
			if st.menu == s.id then menu = ui.use("deckhand.sidebar", {key = "card:" .. s.id .. ":" .. st.turn}) end
			local context = ui.intent("row_menu", {session = s.id})
			g[#g + 1] = k.card{key = "card:" .. s.id, w = "grow", on_context = context,
				k.list_row{key = "open", label = name, secondary = (p.projects[s.project] or "Chats") .. (p.hosts[s.machine or 0] or ""),
					on_context = context, on_press = deck.act("focus_session", {session = s.id, reopen = true})},
				k.toolbar{key = "status", label = "Session status",
					k.status{key = "state", state = state, label = s.done and state == "success" and "Finished" or nil},
					s.question and state ~= "question" and k.status{key = "question", state = "question"} or false,
					s.unseen and ui.badge{key = "unread", "Unread"} or false},
				k.toolbar{key = "actions", label = "Session actions",
					sid ~= "" and k.button{key = "pin", label = s.pinned and "Unpin" or "Pin", intent = "quiet", on_context = context, on_press = deck.act("set_pinned", {pi_session_id = sid, pinned = not s.pinned})} or false,
					k.icon_button{key = "more", icon = "more", label = "Actions for " .. name, on_press = context},
					k.icon_button{key = "close", icon = "close", label = "Close session: " .. name, on_press = deck.act("close_session", {session = s.id})}}}
		end
	end
	for i, g in ipairs(groups) do
		if #g > 0 then
			local group = GROUPS[i]
			rows[#rows + 1] = ui.column{key = group[1], gap = 8,
				k.section{key = "title", label = group[2], count = #g},
				ui.grid{key = "cards", gap = 8, table.unpack(g)}}
		end
	end
	return ui.focus_group{key = "deck", grow = 1, nav = "grid", pad = compact and 8 or 16, gap = 12,
		ui.row{key = "head", k.title{key = "title", label = "Deck", w = "grow"},
			k.button{key = "new", label = "New…", icon = "plus", intent = "primary", on_press = deck.act("set_focus", {widget = "picker:new"})}},
		menu,
		ui.scroll{key = "groups", grow = 1, gap = 16, table.unpack(rows)}}
end

return ui.component{
	id = "deckhand.deck",
	state = {schema = 1, defaults = {turn = 0}},
	select = function(v)
		local ws, names, hosts = v.workspaces or {}, {}, {}
		for _, x in ipairs(ws.items or {}) do names[x.id] = x.label end
		for _, m in ipairs(ws.machines_enabled ~= false and ws.machines or {}) do
			hosts[0], hosts[m.no] = " · this Mac", " · " .. m.name
		end
		return {sessions = (v.sessions or {}).open or {}, projects = names, hosts = hosts}
	end,
	render = function(p, st) return view(p, st, false) end,
	compact = function(p, st) return view(p, st, true) end,
	intents = {
		-- Alternate placements so the same card can reopen a dismissed menu.
		row_menu = function(st, a) st.menu, st.turn = a.session, 1 - st.turn end,
	},
}
