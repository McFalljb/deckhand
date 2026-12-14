-- deckhand.sidebar: the Bridge's session list (W09 D02; workspace.navigator, under deckhand.bridge's
-- header). A live filter, Pinned and Recent, then every open session grouped by
-- machine (a header with its link's status when there are other machines), then by Dry Dock,
-- project or Chats; each row marks what needs the user (waiting, error, question, unread) and
-- whether it works. It reads workspaces and sessions, so nothing else
-- (a terminal printing, a job finishing, a notification) re-renders it. Compact (a phone): the
-- open sessions as a tab strip (one visible session at a time).
-- W15: the view bar (All / Needs you: set_sidebar_view; Sort: set_sort's cycle; Hidden:
-- set_filter show_hidden) and each session's actions (right-click a row, or … for the current
-- one): Pin / Unpin (set_pinned), Hide / Show (set_hidden), Mark as unread (set_unread on its
-- active tab), Rename project… (rename_project; also a project header's right-click) and Close
-- session (close_session: the core asks while something runs). Compact: the same bar and the
-- current session's actions are deckhand.session_actions', under the tab strip.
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
	if s.working then return "Working", "accent" end
	return nil, nil
end

local HARNESS = {pi = "harness_pi", claude = "harness_claude", codex = "harness_codex", agy = "harness_agy", copilot = "harness_copilot", shell = "file_shell"}
local function row(s, p, prefix)
	local desc, tone = mark(s)
	local g = p.group_of[s.project or 0]
	if s.waiting then desc = "Needs you · Waiting" end
	if s.unseen and not s.working and not (s.waiting or s.question or s.error) then desc, tone = "Finished · Unread", "done" end
	desc = (g and g.label or "Chats") .. " · " .. (desc or "Ready") .. (s.hidden and " · Hidden" or "")
	return ui.tree_item{
		key = prefix .. s.id,
		label = title(s), desc = desc, tone = tone or "muted", weight = "semibold",
		icon = HARNESS[s.agent] or "harness_pi",
		pad = {8, 10}, radius = "radius.md",
		selected = s.id == p.current,
		on_press = deck.act("focus_session", {session = s.id}),
		on_context = ui.intent("row_menu", {session = s.id}),
	}
end

-- What needs the user, as the Needs you view and the attention sort rank it (set_sort's
-- attention: needs you, then finished and not seen, then working, then the rest).
local TIERS = {{key = "needs", label = "Needs you"}, {key = "finished", label = "Finished"}, {key = "working", label = "Working"}, {key = "idle", label = "Idle"}}
local function tier(s)
	if s.waiting or s.error or s.question then return 1 end
	if s.unseen then return 2 end
	if s.working then return 3 end
	return 4
end

-- the rows in the section's sort (recent: the core's order, as it lists them)
local SORTS = {"recent", "name", "created", "attention"}
local SORT_LABEL = {recent = "Recent", name = "Name", created = "Created", attention = "Needs you first"}
local function sorted(list, by)
	if by == "recent" or SORT_LABEL[by] == nil then return list end
	local out = {table.unpack(list)}
	table.sort(out, function(a, b)
		if by == "name" then
			local x, y = title(a):lower(), title(b):lower()
			if x ~= y then return x < y end
		elseif by == "created" then
			return a.id > b.id -- an open session's id grows with each one opened
		else
			local x, y = tier(a), tier(b)
			if x ~= y then return x < y end
			if (a.shown_at or 0) ~= (b.shown_at or 0) then return (a.shown_at or 0) > (b.shown_at or 0) end
		end
		return a.id < b.id
	end)
	return out
end

local MACHINE_STATUS = {online = "Online", connecting = "Connecting…", offline = "Offline", needs_login = "Needs login",
	needs_update = "Needs update", not_installed = "Not installed", taken = "Taken back", refused = "Refused"}

-- The groups of one machine's sessions: Dry Docks, projects, then Chats.
local function groups(p, list, kids)
	local by, order = {}, {}
	for _, s in ipairs(sorted(list, p.sort)) do
		local g = p.group_of[s.project or 0] or {key = "chats", label = "Chats"}
		if not by[g.key] then
			by[g.key] = {g = g, rows = {}}
			order[#order + 1] = g.key
		end
		by[g.key].rows[#by[g.key].rows + 1] = row(s, p, "session:")
	end
	for _, k in ipairs(order) do
		local x = by[k]
		kids[#kids + 1] = ui.tree_item{key = "group:" .. k, label = x.g.label, desc = x.g.desc, align = "stretch", tone = "muted",
			on_context = x.g.project and ui.intent("rename", {project = x.g.project, name = x.g.name}) or nil,
			table.unpack(x.rows)}
	end
end

local function list(p, st)
	local shown = {}
	for _, s in ipairs(p.open) do
		local g = p.group_of[s.project or 0]
		-- a hidden one shows with Hidden on, or while it needs the user (waiting work always shows)
		if not s.home and (not s.hidden or p.show_hidden or tier(s) == 1)
			and matches(st.query, title(s), g and g.label or "Chats", p.machine_name[s.machine or 0] or "") then
			shown[#shown + 1] = s
		end
	end
	local kids = {}
	-- Needs you: one list of the open sessions on every machine, by what needs the user
	if p.view == "attention" then
		local by = {{}, {}, {}, {}}
		for _, s in ipairs(sorted(shown, "attention")) do table.insert(by[tier(s)], row(s, p, "session:")) end
		for i, x in ipairs(TIERS) do
			if #by[i] > 0 then kids[#kids + 1] = ui.tree_item{key = "tier:" .. x.key, label = x.label, desc = tostring(#by[i]), align = "stretch", tone = "muted", table.unpack(by[i])} end
		end
		return kids, #shown
	end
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
	if #pinned > 0 then kids[#kids + 1] = ui.tree_item{key = "pinned", label = "Pinned", desc = tostring(#pinned), align = "stretch", tone = "muted", table.unpack(pinned)} end
	if #recent > 0 then kids[#kids + 1] = ui.tree_item{key = "recent", label = "Recent", desc = tostring(#recent), align = "stretch", tone = "muted", table.unpack(recent)} end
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

-- A session's actions (row_do): each the core command it is.
local ROW_OPS = {
	pin = function(a) return deck.act("set_pinned", {pi_session_id = a.sid, pinned = a.on}) end,
	hide = function(a) return deck.act("set_hidden", {pi_session_id = a.sid, hidden = a.on}) end,
	unread = function(a) return deck.act("set_unread", {tab_id = a.tab, unread = true}) end,
	close = function(a) return deck.act("close_session", {session = a.session}) end,
}

-- All / Needs you, the sort cycle, Hidden, and … (the current session's actions).
local function view_bar(p, st)
	local next_sort = "recent"
	for i, x in ipairs(SORTS) do if x == p.sort then next_sort = SORTS[i % #SORTS + 1] end end
	local needs = 0
	for _, s in ipairs(p.open) do if not s.home and tier(s) == 1 then needs = needs + 1 end end
	return ui.row{key = "view_bar", gap = 4, pad = {0, 12, 6, 12}, align = "center",
		ui.button{key = "view:all", label = p.count and "All " .. p.count or "All", selected = p.view ~= "attention", h = 25, pad = {0, 5},
			bg = p.view ~= "attention" and "selected" or nil, fg = p.view ~= "attention" and "fg" or "muted", on_press = deck.act("set_sidebar_view", {view = "projects"})},
		ui.button{key = "view:attention", label = "Needs you " .. needs, selected = p.view == "attention", h = 25, pad = {0, 5},
			bg = p.view == "attention" and "selected" or nil, fg = needs > 0 and "warm" or "muted", on_press = deck.act("set_sidebar_view", {view = "attention"})},
		ui.spacer{key = "gap", grow = 1},
		ui.button{key = "sort", icon = "sort", label = "Sort: " .. (SORT_LABEL[p.sort] or "Recent"), clip = true, w = 22, h = 25, pad = {0, 3}, tone = "muted",
			on_press = deck.act("set_sort", {section = "sessions", by = next_sort})},
		ui.button{key = "show_hidden", label = "Show hidden", icon = p.show_hidden and "eye" or "eye_off", clip = true, w = 22, h = 25, pad = {0, 3}, tone = "muted", selected = p.show_hidden,
			on_press = deck.act("set_filter", {show_hidden = not p.show_hidden})},
		ui.button{key = "more", label = "…", h = 25, pad = {0, 3}, disabled = p.current == 0,
			on_press = ui.intent("row_menu", {session = p.current})},
	}
end

-- The open actions of one session (st.menu), as a menu under the bar.
local function row_menu(p, st)
	if st.menu == 0 then return false end
	local s
	for _, x in ipairs(p.open) do if x.id == st.menu then s = x end end
	if s == nil then return false end
	local sid = s.pi_session_id or ""
	local g = p.group_of[s.project or 0]
	return ui.menu{key = "row_menu", label = title(s), w = 198, on_toggle = ui.intent("row_menu"),
		ui.menu_item{key = "pin", label = s.pinned and "Unpin" or "Pin", disabled = sid == "",
			on_press = ui.intent("row_do", {op = "pin", sid = sid, on = not s.pinned})},
		ui.menu_item{key = "hide", label = s.hidden and "Show" or "Hide", disabled = sid == "",
			on_press = ui.intent("row_do", {op = "hide", sid = sid, on = not s.hidden})},
		ui.menu_item{key = "unread", label = "Mark as unread", disabled = (s.active_tab or 0) == 0,
			on_press = ui.intent("row_do", {op = "unread", tab = s.active_tab or 0})},
		ui.menu_item{key = "rename_project", label = "Rename project…", disabled = not (g and g.project),
			on_press = (g and g.project) and ui.intent("rename", {project = g.project, name = g.name}) or nil},
		ui.menu_item{key = "close", label = "Close session", on_press = ui.intent("row_do", {op = "close", session = s.id})},
		ui.menu_item{key = "cancel", label = "Cancel", on_press = ui.intent("row_menu", {session = s.id})},
	}
end

-- A project's name field (st.rename): Save renames it ("" = its folder's name again).
local function rename_form(p, st)
	if st.rename == 0 then return false end
	return ui.row{key = "rename_form", gap = 4, align = "center",
		ui.field{key = "rename_name", value = st.rename_text, placeholder = "Project name (empty: the folder's)", grow = 1,
			on_change = ui.intent("rename_text"), on_submit = ui.intent("rename_save")},
		ui.button{key = "rename_save", label = "Save", on_press = ui.intent("rename_save")},
		ui.button{key = "rename_cancel", label = "Cancel", on_press = ui.intent("rename", {project = st.rename})},
	}
end

return ui.component{
	id = "deckhand.sidebar",
	slot = "workspace.navigator",
	state = {schema = 1, defaults = {collapsed = false, query = "", menu = 0, rename = 0, rename_text = ""}, persist = {"collapsed"}},
	select = function(v)
		local ws, ss = v.workspaces or {}, v.sessions or {}
		local group_of, machine_name = {}, {}
		for _, pr in ipairs(ws.items or {}) do
			local name = (pr.name ~= nil and pr.name ~= "") and pr.name or pr.label or "Project"
			group_of[pr.id] = {key = "project:" .. pr.id, label = name, desc = pr.missing and "Missing" or nil,
				project = pr.id, name = pr.name or ""}
		end
		for _, d in ipairs(ws.docks or {}) do
			if (d.project or 0) ~= 0 then group_of[d.project] = {key = "dock:" .. d.id, label = "Dry Dock · " .. d.name} end
		end
		for _, m in ipairs(ws.machines or {}) do machine_name[m.no] = m.name end
		return {open = ss.open or {}, count = ss.count, current = ss.current or 0, group_of = group_of,
			machines = ws.machines or {}, machine_name = machine_name,
			view = ss.view or "projects", sort = ss.sort or "recent", show_hidden = ss.show_hidden == true}
	end,
	render = function(p, st, ctx)
		local kids, n = {}, 0
		if not st.collapsed then kids, n = list(p, st) end
		local open = not st.collapsed
		return ui.column{key = "sidebar", grow = 1, role = "navigation",
			open and ui.row{key = "search", pad = {0, 12, 8, 12},
				ui.field{key = "filter", icon = "search", w = "grow", h = 30, value = st.query, placeholder = "Find open sessions",
					bg = "bg_field", border = "line", radius = "radius.md", on_change = ui.intent("query")}} or false,
			open and view_bar(p, st) or false,
			ui.separator{key = "list_line"},
			ui.row{key = "header", h = 32, pad = {0, 16},
				ui.text{key = "title", "OPEN SESSIONS", weight = "semibold", tone = "muted"},
				ui.spacer{key = "gap", grow = 1},
				ui.button{key = "collapse", icon = st.collapsed and "chevron_right" or "chevron_down", tone = "muted", on_press = ui.intent("toggle")},
			},
			open and row_menu(p, st) or false,
			open and rename_form(p, st) or false,
			ui.scroll{key = "session_scroll", grow = 1, pad = {0, 8},
				open and ui.tree{key = "sessions", label = "Open sessions", table.unpack(kids)} or false,
				(open and n == 0 and st.query ~= "") and ui.text{key = "no_match", "Nothing matches", tone = "muted"} or false,
			},
		}
	end,
	compact = function(p, st, ctx)
		-- a tab strip (one visible session at a time); its view bar and the current session's
		-- actions are deckhand.session_actions' (under it)
		local tabs, list = {}, {}
		for _, s in ipairs(p.open) do
			if not s.home and (not s.hidden or p.show_hidden or tier(s) == 1) then list[#list + 1] = s end
		end
		for _, s in ipairs(sorted(list, p.view == "attention" and "attention" or p.sort)) do
			local desc = mark(s)
			tabs[#tabs + 1] = ui.tab{key = "session:" .. s.id, label = (s.title ~= nil and s.title ~= "") and s.title or "Untitled",
				desc = desc, active = s.id == p.current, on_press = deck.act("focus_session", {session = s.id})}
		end
		return ui.tabs{key = "sessions", table.unpack(tabs)}
	end,
	intents = {
		toggle = function(st) st.collapsed = not st.collapsed end,
		query = function(st, a) st.query = a.value or "" end,
		-- a session's actions: open (again: closed); one of them runs and closes them
		row_menu = function(st, a)
			st.menu = (st.menu == a.session) and 0 or (a.session or 0)
		end,
		row_do = function(st, a)
			st.menu = 0
			local op = ROW_OPS[a.op]
			if op then deck.actions.dispatch(op(a)) end
		end,
		-- a project's Rename…: its name field, then Save (rename_project) or Cancel
		rename = function(st, a)
			st.menu = 0
			if st.rename == a.project then st.rename = 0 else st.rename, st.rename_text = a.project or 0, a.name or "" end
		end,
		rename_text = function(st, a) st.rename_text = a.value or "" end,
		rename_save = function(st)
			if st.rename ~= 0 then
				deck.actions.dispatch(deck.act("rename_project", {project_id = st.rename, name = st.rename_text}))
			end
			st.rename = 0
		end,
	},
}
