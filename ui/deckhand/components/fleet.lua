-- deckhand.fleet: Fleet, Deck and Peek (W09 D02/D03; placed by the Bridge's Fleet). Fleet: what
-- needs the user across this Mac and every machine, by session (waiting first, then errors,
-- questions, unread); Next goes to the next one (next_needing_you). Deck shows no session in the
-- centre, every session running on (show_no_session). Peek looks at one waiting agent's tab
-- without switching: a mirror of its terminal (ui.surface mirror = true: never a second
-- interactive surface for that tab, even one no pane shows: an interactive Peek would fit the
-- agent's PTY to the Peek box and take its keys; the focused one stays the root's). Machines
-- show their link's status. Counts open sessions per machine; Atlas is not a session.
local kit = ui.kit
local function rank(a)
	if a.waiting then return 1 end
	if a.state == "error" then return 2 end
	if a.question or #(a.action_items or {}) > 0 then return 3 end
	if a.unseen then return 4 end
	return 9
end

-- Like the picker, snapshot the last unfocused request at mount, not on a button press.
local defaults = {peek = 0, consumed = 0}
local function leave(act)
	return ui.intent("leave", {act = act})
end

local WHY = {"Waiting for you", "Error", "Question", "Unread"}
-- Harness brand colours (POLISH-V2.md Colour). pi's and Claude's logos keep their own colours.
local BRAND = {pi = "running", claude = "warm", codex = "green", agy = "question", copilot = "purple"}
local STATES = {"waiting", "error", "question", "idle"}

local function machine(p, m)
	local online = m.status == "online"
	local count = p.count[m.no] or 0
	local status = m.label or (m.status or "Unknown"):gsub("_", " ")
	local can_open = online and count > 0
	return kit.list_row{key = "machine:" .. m.no, pad = {10, 12},
		content = ui.column{key = "info", gap = 4, w = "grow",
			ui.text{key = "name", m.name, wrap = true},
			ui.row{key = "meta", gap = 8, wrap = true, align = "center",
				kit.status{key = "status", label = status, state = online and "success" or m.status == "offline" and "offline" or "unknown"},
				ui.text{key = "sessions", count .. (count == 1 and " session" or " sessions"), size = "caption", fg = "text_secondary"}}},
		trailing = ui.row{key = "controls", gap = 4,
			m.no ~= 0 and kit.button{key = "connect", label = "Reconnect", intent = "quiet", disabled = not p.connect or m.status == "connecting",
				on_press = deck.act("machine_connect", {no = m.no})} or false,
			kit.button{key = "open", label = "Open", disabled = not can_open, ui.tooltip{key = "tip", "Open the first session on " .. m.name},
				on_press = can_open and leave(deck.act("focus_session", {session = p.first[m.no]})) or nil}},
	}
end

local function view(p, st, compact)
	if p.closed then return ui.row{key = "closed", hidden = true} end
	local peek = st.serial == p.serial and st.peek or p.serial > st.consumed and p.tab or 0
	local list = {}
	for _, a in ipairs(p.agents) do if rank(a) < 9 then list[#list + 1] = a end end
	table.sort(list, function(x, y) return rank(x) < rank(y) or (rank(x) == rank(y) and x.tab < y.tab) end)
	local rows = {}
	for _, a in ipairs(list) do
		rows[#rows + 1] = ui.row{key = "agent:" .. a.tab, gap = 8, pad = 8, wrap = true, align = "center",
			kit.status{key = "why", label = WHY[rank(a)], state = STATES[rank(a)]},
			BRAND[a.harness] and ui.icon{key = "harness", name = kit.session_icon(a), fg = BRAND[a.harness]} or false,
			ui.text{key = "who", a.harness .. " · session " .. a.session .. (p.hosts[a.session] or ""), w = "grow", wrap = true},
			(not compact) and kit.button{key = "peek", intent = "quiet", label = peek == a.tab and "Hide" or "Peek", on_press = ui.intent("peek", {tab = a.tab, current = peek, serial = p.serial})} or false,
			kit.button{key = "go", label = "Open", on_press = leave(deck.act("focus_tab", {tab_id = a.tab}))},
		}
	end
	local machines = {machine(p, {no = 0, name = p.host, status = "online", label = "This Mac"})}
	for _, m in ipairs(p.machines) do
		machines[#machines + 1] = ui.separator{key = "line:" .. m.no}
		machines[#machines + 1] = machine(p, m)
	end
	local peeking = false
	for _, a in ipairs(list) do if a.tab == peek then peeking = true end end
	return kit.dialog{key = "fleet", label = "Fleet", w = compact and "grow" or 530, modal = true, on_toggle = leave(),
		kit.toolbar{key = "header", label = "Fleet navigation",
			ui.badge{key = "count", #list .. " need you", tone = #list > 0 and "waiting" or "muted", live = "polite"},
			ui.spacer{key = "gap", grow = 1},
			kit.button{key = "next", label = "Next", disabled = #list == 0, on_press = leave(deck.act("next_needing_you"))},
			kit.button{key = "deck", tone = "secondary", label = "Deck", on_press = leave(deck.act("show_no_session"))},
		},
		ui.scroll{key = "body", w = "grow", max_h = 600, gap = 12,
			-- the machines as rows of one quiet group, hairlines between them
			ui.column{key = "machines", gap = 0, bg = "bg_panel", border = "border", radius = "radius.lg", clip = true, table.unpack(machines)},
			ui.row{key = "manage", gap = 8,
				ui.text{key = "hint", #p.machines == 0 and "No remote machines added" or "Machines & SSH", w = "grow", fg = "text_secondary", clip = true},
				kit.button{key = "settings", label = "Settings…", intent = "quiet", dense = true, on_press = leave(deck.act("set_focus", {widget = "settings:machines"}))},
			},
			ui.separator{key = "line"},
			#rows > 0 and ui.column{key = "agents", gap = 4, table.unpack(rows)} or kit.feedback{key = "calm", kind = "empty", label = "Nothing needs you"},
			(peeking and not compact) and ui.surface{key = "peek_view", kind = "terminal", view = "tab:" .. peek, mirror = true, h = 220, min_w = 200} or false},
	}
end

return ui.component{
	id = "deckhand.fleet",
	state = {schema = 1, defaults = defaults},
	select = function(v)
		local ag, ws = v.agents or {}, v.workspaces or {}
		local count, first, hosts, names = {}, {}, {}, {[0] = "this Mac"}
		for _, m in ipairs(ws.machines or {}) do names[m.no] = m.name end
		for _, s in ipairs((v.sessions or {}).open or {}) do
			if not s.home then
				local no = s.machine or 0
				if ws.machines_enabled ~= false and #(ws.machines or {}) > 0 and names[no] then hosts[s.id] = " · " .. names[no] end
				count[no], first[no] = (count[no] or 0) + 1, first[no] or s.id
			end
		end
		local r = (v.window or {}).request or {}
		local request = r.id == "peek_next_needing_you"
		if (v.status or {}).focus_widget ~= "fleet" and request then
			defaults.consumed = r.serial or 0
			return {closed = true}
		end
		return {serial = request and r.serial or 0, tab = request and r.tab or 0, agents = ag.items or {}, host = ws.host or "This Mac", hosts = hosts, machines = ws.machines_enabled ~= false and ws.machines or {}, count = count, first = first, connect = (ws.allowed or (v.status or {}).allowed or {}).machine_connect ~= false}
	end,
	render = function(p, st) return view(p, st, false) end,
	compact = function(p, st) return view(p, st, true) end,
	intents = {
		peek = function(st, a) st.serial, st.peek = a.serial, a.current == a.tab and 0 or a.tab end,
		leave = function(st, a)
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			if a.act then deck.actions.dispatch(a.act) end
		end,
	},
}
