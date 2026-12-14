-- deckhand.sidebar: the Bridge's session list (W09 D02; workspace.navigator, under deckhand.bridge's
-- header and the Dry Docks). A live filter, Pinned and Recent, then every open session grouped by
-- machine (a header with its link's status when there are other machines), then by Dry Dock,
-- project or Chats; each row marks what needs the user (waiting, error, question, unread) and
-- whether it works. It reads only deck.view.workspaces and deck.view.sessions, so nothing else
-- (a terminal printing, a job finishing, a notification) re-renders it. Compact (a phone): the
-- open sessions as a tab strip (one visible session at a time).
local function matches(q, ...)
	q = (q or ""):lower()
	local hay = table.concat({...}, "\n"):lower()
	for w in q:gmatch("%S+") do
		if not hay:find(w, 1, true) then return false end
	end
	return true
end

local function title(s)
	return (s.title ~= nil and s.title ~= "") and s.title or "Untitled session"
end

-- What the row says needs the user, most urgent first, and its tone.
local function mark(s)
	if s.waiting then return "Waiting", "waiting" end
	if s.error then return "Error", "error" end
	if s.question then return "Question", "waiting" end
	if s.unseen then return "Unread", "accent" end
	if s.working then return "Working", "running" end
	return nil, nil
end

local function row(s, p, prefix)
	local desc, tone = mark(s)
	return ui.tree_item{
		key = prefix .. s.id,
		label = title(s),
		desc = desc,
		tone = tone,
		selected = s.id == p.current,
		on_press = deck.act("focus_session", {session = s.id}),
	}
end

local MACHINE_STATUS = {online = "Online", connecting = "Connecting…", offline = "Offline", needs_login = "Needs login",
	needs_update = "Needs update", not_installed = "Not installed", taken = "Taken back", refused = "Refused"}

-- The groups of one machine's sessions: Dry Docks, projects, then Chats.
local function groups(p, list, kids)
	local by, order = {}, {}
	for _, s in ipairs(list) do
		local g = p.group_of[s.project or 0] or {key = "chats", label = "Chats"}
		if not by[g.key] then
			by[g.key] = {g = g, rows = {}}
			order[#order + 1] = g.key
		end
		by[g.key].rows[#by[g.key].rows + 1] = row(s, p, "session:")
	end
	for _, k in ipairs(order) do
		local x = by[k]
		kids[#kids + 1] = ui.tree_item{key = "group:" .. k, label = x.g.label, desc = x.g.desc, table.unpack(x.rows)}
	end
end

local function list(p, st)
	local shown = {}
	for _, s in ipairs(p.open) do
		local g = p.group_of[s.project or 0]
		if not s.home and matches(st.query, title(s), g and g.label or "Chats", p.machine_name[s.machine or 0] or "") then
			shown[#shown + 1] = s
		end
	end
	local kids = {}
	-- Pinned and Recent (the recently shown, not the current one)
	local pinned, recent = {}, {}
	for _, s in ipairs(shown) do
		if s.pinned then pinned[#pinned + 1] = row(s, p, "session:") end
	end
	local by_recent = {}
	for _, s in ipairs(shown) do
		if (s.shown_at or 0) > 0 and s.id ~= p.current and not s.pinned then by_recent[#by_recent + 1] = s end
	end
	table.sort(by_recent, function(a, b) return a.shown_at > b.shown_at or (a.shown_at == b.shown_at and a.id < b.id) end)
	for i, s in ipairs(by_recent) do
		if i > 5 then break end
		recent[#recent + 1] = row(s, p, "session:")
	end
	if #pinned > 0 then kids[#kids + 1] = ui.tree_item{key = "pinned", label = "Pinned", table.unpack(pinned)} end
	if #recent > 0 then kids[#kids + 1] = ui.tree_item{key = "recent", label = "Recent", table.unpack(recent)} end
	-- this Mac's, then each machine's under its header
	local here, away = {}, {}
	for _, s in ipairs(shown) do
		local m = s.machine or 0
		if m == 0 then here[#here + 1] = s
		else
			away[m] = away[m] or {}
			table.insert(away[m], s)
		end
	end
	if #p.machines == 0 then
		groups(p, here, kids)
	else
		local mine = {}
		groups(p, here, mine)
		kids[#kids + 1] = ui.tree_item{key = "machine:0", label = "This Mac", table.unpack(mine)}
		for _, m in ipairs(p.machines) do
			local theirs = {}
			groups(p, away[m.no] or {}, theirs)
			kids[#kids + 1] = ui.tree_item{key = "machine:" .. m.no, label = m.name,
				desc = MACHINE_STATUS[m.status] or m.status, tone = m.status == "online" and "done" or "muted",
				on_context = m.status ~= "online" and deck.act("machine_connect", {no = m.no}) or nil,
				table.unpack(theirs)}
		end
	end
	return kids, #shown
end

return ui.component{
	id = "deckhand.sidebar",
	slot = "workspace.navigator",
	state = {schema = 1, defaults = {collapsed = false, query = ""}, persist = {"collapsed"}},
	select = function(v)
		local ws, ss = v.workspaces or {}, v.sessions or {}
		local group_of, machine_name = {}, {}
		for _, pr in ipairs(ws.items or {}) do
			local name = (pr.name ~= nil and pr.name ~= "") and pr.name or pr.label or "Project"
			group_of[pr.id] = {key = "project:" .. pr.id, label = name, desc = pr.missing and "Missing" or nil}
		end
		for _, d in ipairs(ws.docks or {}) do
			if (d.project or 0) ~= 0 then group_of[d.project] = {key = "dock:" .. d.id, label = "Dry Dock · " .. d.name} end
		end
		for _, m in ipairs(ws.machines or {}) do machine_name[m.no] = m.name end
		return {open = ss.open or {}, current = ss.current or 0, group_of = group_of,
			machines = ws.machines or {}, machine_name = machine_name}
	end,
	render = function(p, st, ctx)
		local kids, n = {}, 0
		if not st.collapsed then kids, n = list(p, st) end
		return ui.column{key = "sidebar", grow = 1, pad = {8, 6}, gap = 2, role = "navigation",
			ui.row{key = "header", align = "center",
				ui.text{key = "title", "Sessions", weight = "semibold", fg = "muted"},
				ui.spacer{key = "gap", grow = 1},
				ui.button{key = "collapse", label = st.collapsed and "Show" or "Hide", on_press = ui.intent("toggle")},
			},
			(not st.collapsed) and ui.field{key = "filter", value = st.query, placeholder = "Filter sessions", on_change = ui.intent("query")} or false,
			(not st.collapsed) and ui.tree{key = "sessions", label = "Open sessions", table.unpack(kids)} or false,
			(not st.collapsed and n == 0 and st.query ~= "") and ui.text{key = "no_match", "Nothing matches", tone = "muted"} or false,
		}
	end,
	compact = function(p, st, ctx)
		local tabs = {}
		for _, s in ipairs(p.open) do
			if not s.home then
				local desc = mark(s)
				tabs[#tabs + 1] = ui.tab{key = "session:" .. s.id, label = (s.title ~= nil and s.title ~= "") and s.title or "Untitled",
					desc = desc, active = s.id == p.current, on_press = deck.act("focus_session", {session = s.id})}
			end
		end
		return ui.tabs{key = "sessions", table.unpack(tabs)}
	end,
	intents = {
		toggle = function(st) st.collapsed = not st.collapsed end,
		query = function(st, a) st.query = a.value or "" end,
	},
}
