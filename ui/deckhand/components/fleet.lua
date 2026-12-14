-- deckhand.fleet: Fleet, Deck and Peek (W09 D02/D03; placed by the Bridge's Fleet). Fleet: what
-- needs the user across this Mac and every machine, by session (waiting first, then errors,
-- questions, unread); Next goes to the next one (next_needing_you). Deck shows no session in the
-- centre, every session running on (show_no_session). Peek looks at one waiting agent's tab
-- without switching: its terminal; a mirror (ui.surface mirror = true) when the root already
-- shows that tab in one of this session's panes (never a second interactive surface for it),
-- else the tab itself (a mirror of a tab no pane holds shows nothing). Machines show their
-- link's status. Reads deck.view.agents, .workspaces (.machines), .status and .panes.
local function rank(a)
	if a.waiting then return 1 end
	if a.state == "error" then return 2 end
	if a.question or #(a.action_items or {}) > 0 then return 3 end
	if a.unseen then return 4 end
	return 9
end

local WHY = {"Waiting", "Error", "Question", "Unread"}

-- The root holds tab interactively (deckhand.root: the focused tab's pane alone when zoomed or
-- one pane, else every pane's active tab).
local function shown(p, tab)
	for _, x in ipairs(p.on_screen) do if x == tab then return true end end
	return false
end

local function view(p, st, compact)
	local list = {}
	for _, a in ipairs(p.agents) do if rank(a) < 9 then list[#list + 1] = a end end
	table.sort(list, function(x, y) return rank(x) < rank(y) or (rank(x) == rank(y) and x.tab < y.tab) end)
	local rows = {}
	for _, a in ipairs(list) do
		rows[#rows + 1] = ui.row{key = "agent:" .. a.tab, gap = 6, align = "center",
			ui.badge{key = "why", WHY[rank(a)], tone = rank(a) == 2 and "error" or "waiting"},
			ui.text{key = "who", a.harness .. " · session " .. a.session, grow = 1, lines = 1},
			(not compact) and ui.button{key = "peek", label = st.peek == a.tab and "Hide" or "Peek", on_press = ui.intent("peek", {tab = a.tab})} or false,
			ui.button{key = "go", label = "Open", on_press = deck.act("focus_tab", {tab_id = a.tab})},
		}
	end
	local machines = {}
	for _, m in ipairs(p.machines) do
		machines[#machines + 1] = ui.badge{key = "machine:" .. m.no, m.name .. " · " .. m.status, tone = m.status == "online" and "done" or "muted"}
	end
	local peeking = false
	for _, a in ipairs(list) do if a.tab == st.peek then peeking = true end end
	return ui.column{key = "fleet", gap = 6, pad = 8, bg = "bg_elevated", border = "line", radius = "radius.md", role = "region",
		ui.row{key = "header", gap = 6, align = "center",
			ui.text{key = "title", "Fleet", weight = "semibold", role = "heading"},
			ui.badge{key = "count", #list .. " need you", tone = #list > 0 and "waiting" or "muted", live = "polite"},
			ui.spacer{key = "gap", grow = 1},
			ui.button{key = "next", label = "Next", disabled = #list == 0, on_press = deck.act("next_needing_you")},
			ui.button{key = "deck", label = "Deck", on_press = deck.act("show_no_session")},
		},
		#machines > 0 and ui.row{key = "machines", gap = 4, wrap = true, table.unpack(machines)} or false,
		#rows > 0 and ui.column{key = "agents", gap = 4, table.unpack(rows)} or ui.text{key = "calm", "Nothing needs you", tone = "muted"},
		(peeking and not compact) and ui.surface{key = "peek_view", kind = "terminal", view = "tab:" .. st.peek, mirror = shown(p, st.peek), h = 220, min_w = 200} or false,
	}
end

return ui.component{
	id = "deckhand.fleet",
	state = {schema = 1, defaults = {peek = 0}},
	select = function(v)
		local ag, ws, stv, pv = v.agents or {}, v.workspaces or {}, v.status or {}, v.panes or {}
		local cur, active = stv.current_session or 0, stv.active_tab or 0
		local on_screen = {}
		if active ~= 0 then
			for _, s in ipairs(pv.sessions or {}) do
				if s.session == cur and #(s.panes or {}) >= 2 and (s.zoomed or 0) == 0 then
					for _, x in ipairs(s.panes) do if (x.active or 0) ~= 0 then on_screen[#on_screen + 1] = x.active end end
				end
			end
			if #on_screen == 0 then on_screen[1] = active end
		end
		return {agents = ag.items or {}, machines = ws.machines or {}, on_screen = on_screen}
	end,
	render = function(p, st) return view(p, st, false) end,
	compact = function(p, st) return view(p, st, true) end,
	intents = {peek = function(st, a) st.peek = (st.peek == a.tab) and 0 or (a.tab or 0) end},
}
