-- Overview when no session has the canvas. Each session appears exactly once.
local GROUPS = {{"needs", "Needs you", "warm"}, {"working", "Working", "hi"}, {"ready", "Ready", "green"}}

-- Match the Bridge's row intents, including which records have local session info.
local function row_menu(p, s, name)
	local sid = s.pi_session_id or ""
	local here = (s.machine or 0) == 0 and sid ~= ""
	local known = here and (s.project or 0) ~= 0 and p.info
	local function info(to)
		return deck.act("session_info", {project_id = s.project, pi_session_id = sid, to = to})
	end
	return ui.menu{key = "row_menu", label = name, w = 288, on_toggle = ui.intent("row_menu"),
		ui.menu_item{key = "pin", label = s.pinned and "Unpin" or "Pin", disabled = sid == "",
			on_press = ui.intent("row_do", {op = "pin", sid = sid, on = not s.pinned})},
		here and (s.agent == "claude" or s.pi_rename) and ui.menu_item{key = "rename", label = "Rename…",
			on_press = ui.intent("rename_session", {sid = sid, pi = s.pi_rename, title = name})} or false,
		known and ui.menu_item{key = "info", label = "Session info", on_press = ui.intent("info", {act = info(), seq = p.reply.seq or 0})} or false,
		known and ui.menu_item{key = "send", label = "Send to " .. p.agent, on_press = ui.intent("action", {act = info("agent")})} or false,
		ui.menu_item{key = "hide", label = s.hidden and "Show" or "Hide", disabled = sid == "",
			on_press = ui.intent("row_do", {op = "hide", sid = sid, on = not s.hidden})},
		ui.menu_item{key = "unread", label = s.unseen and "Mark as read" or "Mark as unread", disabled = (s.active_tab or 0) == 0,
			on_press = ui.intent("row_do", {op = "unread", seen = s.unseen, sid = s.unseen and sid ~= "" and sid or nil,
				tab = (not s.unseen or sid == "") and s.active_tab or nil})},
		ui.menu_item{key = "restart", label = "Restart session", on_press = ui.intent("row_do", {op = "restart", session = s.id})},
		ui.menu_item{key = "close", label = "Close session", on_press = ui.intent("row_do", {op = "close", session = s.id})},
	}
end

local function view(p, st, compact)
	local groups, rows, menu = {{}, {}, {}}, {}, false
	for _, s in ipairs(p.sessions) do
		if not s.home then
			local i = (s.waiting or s.error or s.question or s.unseen) and 1 or s.working and 2 or 3
			local g = groups[i]
			local sid = s.pi_session_id or ""
			local name = (s.title or "") ~= "" and s.title or "Untitled session"
			local state = s.error and "Error" or s.question and "Question" or s.waiting and "Waiting" or s.unseen and "Unread" or GROUPS[i][2]
			if st.menu == s.id then menu = row_menu(p, s, name) end
			local context = ui.intent("row_menu", {session = s.id})
			g[#g + 1] = ui.column{key = "card:" .. s.id, pad = 12, gap = 8, w = "grow", bg = "rail", border = "line", radius = "radius.lg",
				on_context = context,
				ui.row{key = "heading", gap = 6,
					ui.icon{key = "icon", name = s.agent == "files" and "folder" or "harness_" .. (s.agent or "pi"), fg = GROUPS[i][3]},
					ui.text{key = "title", name, weight = "semibold", w = "grow", clip = true}},
				ui.text{key = "project", p.projects[s.project] or "Chats", tone = "muted", clip = true},
				ui.text{key = "status", state, fg = s.error and "error" or GROUPS[i][3]},
				ui.row{key = "actions", gap = 4,
					ui.button{key = "open", label = "Open", fg = "hi", bg = "sel", on_context = context, on_press = deck.act("focus_session", {session = s.id})},
					sid ~= "" and ui.button{key = "pin", label = s.pinned and "Unpin" or "Pin", pad = {0, 4}, on_context = context, on_press = deck.act("set_pinned", {pi_session_id = sid, pinned = not s.pinned})} or false,
					ui.button{key = "close", label = "×", tone = "muted", pad = {0, 5}, on_context = context, on_press = deck.act("close_session", {session = s.id})}},
			}
		end
	end
	for i, g in ipairs(groups) do
		if #g > 0 then
			local k = GROUPS[i]
			rows[#rows + 1] = ui.column{key = k[1], gap = 8,
				ui.text{key = "title", k[2] .. " · " .. #g, fg = k[3], weight = "semibold"},
				ui.grid{key = "cards", gap = 10, table.unpack(g)}}
		end
	end
	local data = p.reply.data
	local received = st.info and data and p.reply.seq > st.info.seq and data.id == st.info.act.args.pi_session_id
	return ui.focus_group{key = "deck", grow = 1, nav = "grid", pad = compact and 8 or 18, gap = 14,
		ui.row{key = "head", ui.text{key = "title", "Deck", weight = "semibold", role = "heading", w = "grow"},
			ui.button{key = "new", label = "New…", icon = "plus", bg = "hi", fg = "text_on_accent", on_press = deck.act("set_focus", {widget = "picker:new"})}},
		menu,
		st.renaming and ui.dialog{key = "rename_session", title = "Rename session", modal = true, w = 410, on_toggle = ui.intent("rename_session"),
			ui.field{key = "name", placeholder = st.renaming.title, w = "grow", on_submit = ui.intent("save_session")}} or false,
		st.info and p.info and ui.dialog{key = "session_info", title = "Session info", modal = true, w = 560, on_toggle = ui.intent("info"),
			ui.text{key = "facts", received and data.text or p.reply.error or "Loading…", wrap = true}} or false,
		ui.scroll{key = "groups", grow = 1, gap = 18, table.unpack(rows)}}
end

return ui.component{
	id = "deckhand.deck",
	state = {schema = 1, defaults = {menu = 0}},
	select = function(v)
		local ws, ss = v.workspaces or {}, v.sessions or {}
		local reply = (v.window or {}).last_result or {}
		local names = {}
		for _, x in ipairs(ws.items or {}) do names[x.id] = x.label end
		return {sessions = ss.open or {}, projects = names, agent = ss.agent_name or "Atlas",
			info = (ws.allowed or {}).session_info ~= false, reply = reply.command == "session_info" and reply or {}}
	end,
	render = function(p, st) return view(p, st, false) end,
	compact = function(p, st) return view(p, st, true) end,
	intents = {
		row_menu = function(st, a) st.menu = st.menu == a.session and 0 or (a.session or 0) end,
		action = function(st, a) st.menu = 0; deck.actions.dispatch(a.act) end,
		info = function(st, a)
			st.menu, st.info = 0, a.act and a or nil
			if a.act then deck.actions.dispatch(a.act) end
		end,
		rename_session = function(st, a) st.menu, st.renaming = 0, a.sid and a or nil end,
		save_session = function(st, a)
			deck.actions.dispatch(st.renaming.pi and deck.act("pi_rename", {pi_session_id = st.renaming.sid, name = a.value or ""})
				or deck.act("claude_rename", {claude_session_id = st.renaming.sid, title = a.value or ""}))
			st.renaming = nil
		end,
		row_do = function(st, a)
			st.menu = 0
			if a.op == "pin" then deck.actions.dispatch(deck.act("set_pinned", {pi_session_id = a.sid, pinned = a.on}))
			elseif a.op == "hide" then deck.actions.dispatch(deck.act("set_hidden", {pi_session_id = a.sid, hidden = a.on}))
			elseif a.op == "unread" then deck.actions.dispatch(deck.act("set_unread", {tab_id = a.tab, pi_session_id = a.sid, unread = not a.seen}))
			elseif a.op == "restart" then deck.actions.dispatch(deck.act("restart_session", {session = a.session}))
			elseif a.op == "close" then deck.actions.dispatch(deck.act("close_session", {session = a.session})) end
		end,
	},
}
