-- Overview when no session has the canvas. Each session appears exactly once.
local GROUPS = {{"needs", "Needs you", "warm"}, {"working", "Working", "hi"}, {"ready", "Ready", "green"}}
local function view(p, compact)
	local groups, rows = {{}, {}, {}}, {}
	for _, s in ipairs(p.sessions) do
		if not s.home then
			local i = (s.waiting or s.error or s.question or s.unseen) and 1 or s.working and 2 or 3
			local g = groups[i]
			local sid = s.pi_session_id or ""
			local name = (s.title or "") ~= "" and s.title or "Untitled session"
			local state = s.error and "Error" or s.question and "Question" or s.waiting and "Waiting" or s.unseen and "Unread" or GROUPS[i][2]
			g[#g + 1] = ui.column{key = "card:" .. s.id, pad = 12, gap = 8, w = "grow", bg = "rail", border = "line", radius = "radius.lg",
				ui.row{key = "heading", gap = 6,
					ui.icon{key = "icon", name = s.agent == "files" and "folder" or "harness_" .. (s.agent or "pi"), fg = GROUPS[i][3]},
					ui.text{key = "title", name, weight = "semibold", w = "grow", clip = true}},
				ui.text{key = "project", p.projects[s.project] or "Chats", tone = "muted", clip = true},
				ui.text{key = "status", state, fg = s.error and "error" or GROUPS[i][3]},
				ui.row{key = "actions", gap = 4,
					ui.button{key = "open", label = "Open", fg = "hi", bg = "sel", on_press = deck.act("focus_session", {session = s.id})},
					sid ~= "" and ui.button{key = "pin", label = s.pinned and "Unpin" or "Pin", pad = {0, 4}, on_press = deck.act("set_pinned", {pi_session_id = sid, pinned = not s.pinned})} or false,
					ui.button{key = "close", label = "×", tone = "muted", pad = {0, 5}, on_press = deck.act("close_session", {session = s.id})}},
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
	return ui.focus_group{key = "deck", grow = 1, nav = "grid", pad = compact and 8 or 18, gap = 14,
		ui.row{key = "head", ui.text{key = "title", "Deck", weight = "semibold", role = "heading", w = "grow"},
			ui.button{key = "new", label = "New session", icon = "plus", bg = "hi", fg = "text_on_accent", on_press = deck.act("set_focus", {widget = "picker"})}},
		ui.scroll{key = "groups", grow = 1, gap = 18, table.unpack(rows)}}
end

return ui.component{
	id = "deckhand.deck",
	select = function(v)
		local names = {}
		for _, x in ipairs((v.workspaces or {}).items or {}) do names[x.id] = x.label end
		return {sessions = (v.sessions or {}).open or {}, projects = names}
	end,
	render = function(p) return view(p, false) end,
	compact = function(p) return view(p, true) end,
}
