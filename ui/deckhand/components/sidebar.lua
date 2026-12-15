-- deckhand.sidebar: the Bridge's session list (W09 D02; workspace.navigator, under deckhand.bridge's
-- header). A live filter, Pinned and Recent, then every open session grouped by
-- machine (a header with its link's status when there are other machines), then by Dry Dock,
-- project or Chats; each row marks what needs the user (waiting, error, question, unread) and
-- whether it works. It reads workspaces and sessions, so nothing else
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
	if s.working then return "Working", "accent" end
	return nil, nil
end

local HARNESS = {pi = "harness_pi", claude = "harness_claude", codex = "harness_codex", agy = "harness_agy", copilot = "harness_copilot", shell = "file_shell"}
local function session_info(s, to)
	return deck.act("session_info", {project_id = s.project, pi_session_id = s.pi_session_id, to = to})
end

local function local_record(s, p)
	return not p.web and (s.machine or 0) == 0 and (s.project or 0) ~= 0 and (s.pi_session_id or "") ~= ""
end

local function row(s, p)
	local desc, tone = mark(s)
	local g = p.group_of[s.project or 0]
	local active = s.id == p.selected
	local sid = s.pi_session_id or ""
	if s.waiting then desc = "Needs you · Waiting" end
	if s.unseen and not s.working and not (s.waiting or s.question or s.error) then desc, tone = "Finished · Unread", "done" end
	local activity = p.page_activity[tostring(s.id)]
	local tip = p.tips["session:" .. s.id]
	local meta = (activity or (g and g.label or "Chats")) .. " · " .. (desc or "Ready") .. (s.hidden and " · Hidden" or "")
	if activity then tone = tone or "accent" end
	return ui.row{key = "row:" .. s.id, bg = active and "sel" or nil, radius = "radius.md", align = "center",
		ui.button{key = "session:" .. s.id, selected = active, bg = active and "sel" or nil, w = "grow", h = p.dense and 35 or 52,
			pad = {0, 8}, gap = 9, radius = "radius.md",
			on_press = deck.act("focus_session", {session = s.id}),
			on_context = ui.intent("row_menu", {session = s.id}),
			ui.icon{key = "harness", name = HARNESS[s.harness or s.agent] or "harness_pi", fg = s.harness == "codex" and "green" or s.agent == "claude" and "warm" or "hi"},
			ui.column{key = "copy", w = "grow", gap = 3,
				ui.text{key = "title", title(s), weight = active and "semibold" or nil, clip = true},
				not p.dense and ui.text{key = "meta", meta, h = 15, tone = tone or "muted", clip = true} or false},
			p.dense and tone and ui.icon{key = "status", name = "mark_idle", tone = tone} or false,
			(tip or p.dense) and ui.tooltip{key = "info", tip or meta} or false},
		local_record(s, p) and ui.button{key = "info:" .. s.id, label = "ⓘ", tone = "muted", pad = {0, 5},
			on_press = ui.intent("info", {act = session_info(s), seq = p.reply.seq or 0}),
			ui.tooltip{key = "tip", "Session info: copy it, or send it to " .. p.agent}} or false,
		s.pinned and sid ~= "" and ui.button{key = "pin:" .. s.id, label = "★", pad = {0, 5}, fg = "hi",
			on_press = deck.act("set_pinned", {pi_session_id = sid, pinned = false}), ui.tooltip{key = "tip", "Unpin"}} or false}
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

-- The flat list sorts by last shown; grouped projects retain their core order.
local SORTS = {"recent", "name", "created", "attention"}
local SORT_LABEL = {recent = "Recent", name = "Name", created = "Created", attention = "Needs you first"}
local function sorted(list, by)
	if SORT_LABEL[by] == nil then return list end
	local out = {table.unpack(list)}
	table.sort(out, function(a, b)
		if by == "recent" then
			if (a.shown_at or 0) ~= (b.shown_at or 0) then return (a.shown_at or 0) > (b.shown_at or 0) end
		elseif by == "name" then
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

local function section(p, key, label, rows, group)
	local closed = p.folded[key]
	return ui.column{key = key, gap = 1,
		ui.button{key = "fold", icon = closed and "chevron_right" or "chevron_down", label = label,
			desc = group and group.desc or tostring(#rows), h = 25, pad = {0, 7}, tone = "muted", w = "grow",
			on_press = ui.intent("fold", {key = key}),
			on_context = group and group.project and ui.intent("rename", {project = group.project, name = group.name}) or nil},
		table.unpack(closed and {} or rows)}
end

-- Flat by recency unless grouped by project. The machine view keeps its
-- cross-machine shortcuts above the individual computers' project trees.
local function groups(p, list, kids)
	local by, order = {}, {}
	for _, s in ipairs(p.grouped and p.sort == "recent" and list or sorted(list, p.sort)) do
		local g = p.group_of[s.project or 0] or {key = "chats", label = "Chats"}
		if not p.grouped then
			g = g.dock and {key = "docks", label = "Dry Docks"} or {key = "recent", label = SORT_LABEL[p.sort] or "Recent"}
		end
		if not by[g.key] then
			by[g.key] = {g = g, rows = {}}
			order[#order + 1] = g.key
		end
		local rows = by[g.key].rows
		rows[#rows + 1] = row(s, p)
	end
	for _, k in ipairs(order) do
		local x = by[k]
		kids[#kids + 1] = section(p, "group:" .. k, x.g.label, x.rows, x.g)
	end
end

local function list(p, st)
	local shown = {}
	p.dense, p.folded, p.grouped = st.dense, st.folded or {}, st.grouped or #p.machines > 0
	for _, s in ipairs(p.open) do
		local g = p.group_of[s.project or 0]
		-- a hidden one shows with Hidden on, or while it needs the user (waiting work always shows)
		if not s.home and (not st.working or s.working) and (not st.needs or p.view ~= "attention" or tier(s) == 1) and (not s.hidden or p.show_hidden or tier(s) == 1)
			and matches(st.query, title(s), g and g.label or "Chats", p.machine_name[s.machine or 0] or "", s.agent or "", mark(s) or "Ready") then
			shown[#shown + 1] = s
		end
	end
	local kids = {}
	-- Needs you: one list of the open sessions on every machine, by what needs the user
	if p.view == "attention" then
		local by = {{}, {}, {}, {}}
		for _, s in ipairs(sorted(shown, "attention")) do table.insert(by[tier(s)], row(s, p)) end
		for i, x in ipairs(TIERS) do
			if #by[i] > 0 then kids[#kids + 1] = section(p, "tier:" .. x.key, x.label, by[i]) end
		end
		return kids, #shown
	end
	local pinned, recent = {}, {}
	for _, s in ipairs(sorted(shown, "recent")) do
		if s.pinned then pinned[#pinned + 1] = row(s, p)
		elseif #p.machines > 0 and (s.shown_at or 0) > 0 and s.id ~= p.current and #recent < 5 then
			recent[#recent + 1] = row(s, p)
		end
	end
	if #pinned > 0 then kids[#kids + 1] = section(p, "pinned", "Pinned", pinned) end
	if #recent > 0 then kids[#kids + 1] = section(p, "recent", "Recent", recent) end
	-- this Mac's, then each machine's under its header
	local here, away = {}, {}
	for _, s in ipairs(shown) do
		local m = s.machine or 0
		if m == 0 then
			if not s.pinned or p.grouped then here[#here + 1] = s end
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
		local here_menu = not p.web and ui.intent("machine", {no = 0}) or nil
		kids[#kids + 1] = ui.tree_item{key = "machine:0", label = "This Mac", desc = here_menu and "…" or nil,
			on_press = here_menu, on_context = here_menu, table.unpack(mine)}
		for _, m in ipairs(p.machines) do
			local theirs = {}
			groups(p, away[m.no] or {}, theirs)
			local menu = not p.web and ui.intent("machine", {no = m.no}) or nil
			kids[#kids + 1] = ui.tree_item{key = "machine:" .. m.no, label = m.name,
				desc = (MACHINE_STATUS[m.status] or m.status) .. (menu and "  …" or ""), tone = m.status == "online" and "done" or "muted",
				on_press = menu, on_context = menu,
				table.unpack(theirs)}
		end
	end
	return kids, #shown
end

-- A session's actions (row_do): each the core command it is.
local ROW_OPS = {
	focus = function(a) return deck.act("focus_session", {session = a.session}) end,
	restart = function(a) return deck.act("restart_session", {session = a.session}) end,
	pin = function(a) return deck.act("set_pinned", {pi_session_id = a.sid, pinned = a.on}) end,
	hide = function(a) return deck.act("set_hidden", {pi_session_id = a.sid, hidden = a.on}) end,
	unread = function(a) return deck.act("set_unread", {tab_id = a.tab, pi_session_id = a.sid, unread = not a.seen}) end,
	close = function(a) return deck.act("close_session", {session = a.session}) end,
}

local function view_bar(p, st)
	local needs, working, count = 0, 0, 0
	for _, s in ipairs(p.open) do
		if not s.home and (not s.hidden or p.show_hidden or tier(s) == 1) then
			count = count + 1
			if tier(s) == 1 then needs = needs + 1 end
			if s.working then working = working + 1 end
		end
	end
	local function pill(key, label, active, tone)
		return ui.button{key = "view:" .. key, label = label, selected = active, h = 25, pad = {0, 4},
			bg = active and "pop" or nil, fg = tone or (active and "fg" or "muted"), on_press = ui.intent("view", {id = key})}
	end
	return ui.column{key = "view_bar",
		not st.collapsed and ui.row{key = "filters", gap = 3, pad = {0, 10, 8, 10}, align = "center",
			pill("all", "All " .. count, not st.working and p.view ~= "attention"), ui.spacer{key = "gap1", w = "grow"},
			pill("attention", "Needs you " .. needs, not st.working and p.view == "attention", needs > 0 and "warm" or nil), ui.spacer{key = "gap2", w = "grow"},
			pill("working", "Working " .. working, st.working, working > 0 and "hi" or nil)} or false,
		ui.separator{key = "list_line"},
		ui.row{key = "header", h = 34, pad = {0, 10}, gap = 2,
			ui.button{key = "collapse", label = "OPEN SESSIONS", w = "grow", h = 25, pad = {0, 5}, tone = "muted", weight = "semibold",
				icon = st.collapsed and "chevron_right" or nil, on_press = ui.intent("toggle")},
			ui.button{key = "sort", icon = "sort", h = 25, pad = {0, 4}, tone = "muted", on_press = ui.intent("sort"),
				ui.tooltip{key = "tip", "Sort: " .. (SORT_LABEL[p.sort] or "Recent")}},
			ui.button{key = "show_hidden", icon = p.show_hidden and "eye" or "eye_off", h = 25, pad = {0, 4}, fg = p.show_hidden and "hi" or "muted", selected = p.show_hidden,
				on_press = deck.act("set_filter", {show_hidden = not p.show_hidden}), ui.tooltip{key = "tip", p.show_hidden and "Hide hidden sessions" or "Show hidden"}},
			ui.button{key = "more", label = "…", h = 25, pad = {0, 4}, disabled = p.current == 0, on_press = ui.intent("row_menu", {session = p.current})}},
	}
end

local function sort_menu(p, st)
	if not st.sorting then return false end
	local items = {}
	for i, by in ipairs(SORTS) do
		items[i] = ui.menu_item{key = by, label = SORT_LABEL[by], selected = p.sort == by, icon = p.sort == by and "check" or nil,
			on_press = ui.intent("sort", {by = by})}
	end
	if #p.machines == 0 then
		items[#items + 1] = ui.menu_item{key = "group", label = "Group by project", icon = st.grouped and "check" or nil, on_press = ui.intent("group")}
	end
	items[#items + 1] = ui.menu_item{key = "density", label = "Compact rows", icon = st.dense and "check" or nil, on_press = ui.intent("density")}
	return ui.menu{key = "sort_menu", w = 190, on_toggle = ui.intent("sort"), table.unpack(items)}
end

local function machine_menu(p, st)
	if not st.machine or p.web then return false end
	local items = {}
	local function item(key, label, act, disabled)
		items[#items + 1] = ui.menu_item{key = key, label = label, disabled = disabled,
			on_press = ui.intent("machine_do", {key = key, act = act})}
	end
	if st.machine == 0 then
		item("add", "Add a machine…")
	else
		local m
		for _, x in ipairs(p.machines) do if x.no == st.machine then m = x end end
		if not m then return false end
		local online = m.status == "online"
		if not online then
			item("connect", m.status == "taken" and "Take back" or "Connect", deck.act("machine_connect", {no = m.no}))
			item("login", "Log in…", deck.act("machine_login", {no = m.no}), m.status ~= "needs_login")
		end
		if online and m.hub_add_project then item("folder", "Add folder on " .. m.name .. "…") end
		item("page", "Open web page…", nil, not online)
		item("rename", "Rename…")
		item("remove", "Remove…", deck.act("machine_remove", {no = m.no}))
	end
	item("settings", "Settings › Machines…", deck.act("set_focus", {widget = "settings"}))
	return ui.menu{key = "machine_menu", w = 220, on_toggle = ui.intent("machine"), table.unpack(items)}
end

local function machine_prompt(p, st)
	local ask = st.machine_prompt
	if not ask or p.web then return false end
	local name = p.machine_name[ask.no]
	if ask.no ~= 0 and not name then return false end
	local title, key, hint
	if ask.key == "folder" then title, key, hint = "Add folder on " .. name, "path", "Full path or ~/folder"
	elseif ask.key == "page" then title, key, hint = "Open web page on " .. name, "port", "Port or port/path, e.g. 3000/docs"
	elseif ask.key == "rename" then title, key, hint = "Rename " .. name, "name", "Machine name"
	else title, key, hint = "Add a machine", "target", "user@host or SSH alias" end
	return ui.dialog{key = ask.key, title = title, modal = true, w = 420, on_toggle = ui.intent("machine_cancel"),
		ui.field{key = key, placeholder = hint .. " · Enter to submit", w = "grow", on_submit = ui.intent("machine_submit")}}
end

-- The open actions of one session (st.menu), as a menu under the bar.
local function row_menu(p, st)
	if st.menu == 0 then return false end
	local s
	for _, x in ipairs(p.open) do if x.id == st.menu then s = x end end
	if s == nil then return false end
	local sid = s.pi_session_id or ""
	local g = p.group_of[s.project or 0]
	local known = local_record(s, p)
	local file = known and (s.agent ~= "claude" or s.transcript)
	local function item(key, label, act)
		return ui.menu_item{key = key, label = label, on_press = ui.intent("action", {act = act})}
	end
	local tabs = {}
	if (s.agent == "claude" or s.agent == "pi") and (s.machine or 0) == 0 then
		for _, h in ipairs(p.harnesses) do
			if h.installed and h.id ~= "pi" then
				tabs[#tabs + 1] = item("new:" .. h.id, "New " .. (h.id == "claude" and "Claude" or h.name or h.id) .. " tab here",
					deck.act("new_claude_tab", {session = s.id, harness = h.id}))
			end
		end
	end
	local path = {project_id = s.project, pi_session_id = sid}
	local menu = {key = "row_menu", label = title(s), w = 216, on_toggle = ui.intent("row_menu"),
		ui.menu_item{key = "peek", label = "Peek", disabled = (s.active_tab or 0) == 0,
			on_press = ui.intent("peek", {tab = s.active_tab, title = title(s)})},
		ui.menu_item{key = "focus", label = "Focus", on_press = ui.intent("row_do", {op = "focus", session = s.id})},
		ui.menu_item{key = "pin", label = s.pinned and "Unpin" or "Pin", disabled = sid == "",
			on_press = ui.intent("row_do", {op = "pin", sid = sid, on = not s.pinned})},
		known and s.agent == "claude" and ui.menu_item{key = "rename", label = "Rename…", on_press = ui.intent("rename_session", {sid = sid, title = title(s)})} or false,
		known and ui.menu_item{key = "info", label = "Session info", on_press = ui.intent("info", {act = session_info(s), seq = p.reply.seq or 0})} or false,
		file and item("reveal", "Reveal in Finder", deck.act("reveal", path)) or false,
		file and item("copy_path", "Copy path", deck.act("copy_path", path)) or false,
		known and item("copy_info", "Copy session info", session_info(s, "clipboard")) or false,
		known and item("send", "Send to " .. p.agent, session_info(s, "agent")) or false,
		ui.menu_item{key = "hide", label = s.hidden and "Show" or "Hide", disabled = sid == "",
			on_press = ui.intent("row_do", {op = "hide", sid = sid, on = not s.hidden})},
		ui.menu_item{key = "unread", label = s.unseen and "Mark as read" or "Mark as unread", disabled = (s.active_tab or 0) == 0,
			on_press = ui.intent("row_do", {op = "unread", seen = s.unseen, sid = s.unseen and sid ~= "" and sid or nil,
				tab = (not s.unseen or sid == "") and s.active_tab or nil})},
		ui.menu_item{key = "restart", label = "Restart session", on_press = ui.intent("row_do", {op = "restart", session = s.id})},
		g and g.project and ui.menu_item{key = "new", label = "New session in project", disabled = g.missing,
			on_press = not g.missing and ui.intent("new", {project = g.project}) or nil} or false,
		g and g.project and ui.menu_item{key = "rename_project", label = "Rename project…",
			on_press = ui.intent("rename", {project = g.project, name = g.name})} or false,
		ui.menu_item{key = "close", label = "Close session", on_press = ui.intent("row_do", {op = "close", session = s.id})},
	}
	for i, tab in ipairs(tabs) do table.insert(menu, 3 + i, tab) end
	return ui.menu(menu)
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
		local reply = (v.window or {}).last_result or {}
		local group_of, machine_name = {}, {}
		for _, pr in ipairs(ws.items or {}) do
			local name = (pr.name ~= nil and pr.name ~= "") and pr.name or pr.label or "Project"
			group_of[pr.id] = pr.group == "chats" and {key = "chats", label = "Chats"} or
				{key = "project:" .. pr.id, label = name, desc = pr.missing and "Missing" or nil,
					project = pr.id, name = pr.name or "", missing = pr.missing}
		end
		for _, d in ipairs(ws.docks or {}) do
			if (d.project or 0) ~= 0 then group_of[d.project] = {key = "dock:" .. d.id, label = "Dry Dock · " .. d.name, dock = true} end
		end
		for _, m in ipairs(ws.machines or {}) do machine_name[m.no] = m.name end
		-- The core projects global-page selection here, so focus changes alone never invalidate this list.
		return {web = (v.client or {}).platform == "web", reply = reply.command == "session_info" and reply or {}, agent = ss.agent_name or "Atlas",
			harnesses = (v.settings or {}).harnesses or {}, open = ss.open or {}, current = ss.current or 0, selected = not ss.global_view and ss.current, group_of = group_of,
			machines = ws.machines or {}, machine_name = machine_name, page_activity = (v.window or {}).page_activity or {},
			tips = (v.window or {}).status_tips or {},
			view = ss.view or "projects", sort = ss.sort or "recent", show_hidden = ss.show_hidden == true}
	end,
	render = function(p, st, ctx)
		local kids, n = {}, 0
		if not st.collapsed then kids, n = list(p, st) end
		local open = not st.collapsed
		local info, data = st.info, p.reply.data
		local received = info and p.reply.command == "session_info" and p.reply.seq > info.seq and data and data.id == info.act.args.pi_session_id
		return ui.column{key = "sidebar", grow = 1, role = "navigation",
			open and ui.row{key = "search", pad = {0, 12, 8, 12},
				ui.field{key = "filter", icon = "search", w = "grow", h = 33, value = st.query, placeholder = "Find open sessions",
					bg = "bg_field", border = "line", radius = "radius.md", on_change = ui.intent("query"), on_toggle = ui.intent("clear_filter")}} or false,
			view_bar(p, st),
			sort_menu(p, st), machine_menu(p, st), machine_prompt(p, st),
			st.peek and ui.dialog{key = "peek_dialog", title = st.peek.title, modal = true, w = 680, on_toggle = ui.intent("peek"),
				ui.surface{key = "mirror", kind = "terminal", view = "tab:" .. st.peek.tab, mirror = true, h = 340},
				ui.button{key = "done", label = "Done", on_press = ui.intent("peek")}} or false,
			row_menu(p, st),
			st.renaming and ui.dialog{key = "rename_session", title = "Rename session", modal = true, w = 410, on_toggle = ui.intent("rename_session"),
				ui.field{key = "name", placeholder = st.renaming.title, w = "grow", on_submit = ui.intent("save_session")}} or false,
			info and ui.dialog{key = "session_info", title = "Session info", modal = true, w = 560, on_toggle = ui.intent("info"),
				ui.text{key = "facts", received and data.text or p.reply.error or "Loading…", wrap = true},
				received and ui.row{key = "actions", gap = 6,
					ui.button{key = "copy_info", label = "Copy session info", on_press = ui.intent("info", {to = "clipboard"})},
					ui.button{key = "send", label = "Send to " .. p.agent, on_press = ui.intent("info", {to = "agent"})}} or false} or false,
			open and rename_form(p, st) or false,
			ui.scroll{key = "session_scroll", grow = 1, pad = {0, 8},
				open and ui.column{key = "sessions", gap = 3, table.unpack(kids)} or false,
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
				desc = desc, active = s.id == p.selected, on_press = deck.act("focus_session", {session = s.id})}
		end
		return ui.tabs{key = "sessions", table.unpack(tabs)}
	end,
	intents = {
		toggle = function(st) st.collapsed = not st.collapsed end,
		fold = function(st, a)
			st.folded = st.folded or {}
			st.folded[a.key] = not st.folded[a.key]
		end,
		group = function(st) st.grouped, st.sorting = not st.grouped, false end,
		density = function(st) st.dense, st.sorting = not st.dense, false end,
		query = function(st, a) st.query = a.value or "" end,
		clear_filter = function(st) st.query = "" end,
		-- a session's actions: open (again: closed); one of them runs and closes them
		view = function(st, a)
			st.working, st.needs = a.id == "working", a.id == "attention"
			deck.actions.dispatch(deck.act("set_sidebar_view", {view = a.id == "attention" and "attention" or "projects"}))
		end,
		sort = function(st, a)
			st.menu, st.machine, st.sorting = 0, nil, not st.sorting
			if a.by then deck.actions.dispatch(deck.act("set_sort", {section = "sessions", by = a.by})) end
		end,
		machine = function(st, a) st.menu, st.sorting, st.machine = 0, false, a.no end,
		machine_do = function(st, a)
			local no = st.machine
			st.machine = nil
			if a.act then deck.actions.dispatch(a.act)
			else st.machine_prompt = {no = no, key = a.key} end
		end,
		machine_cancel = function(st) st.machine_prompt = nil end,
		machine_submit = function(st, a)
			local ask, value = st.machine_prompt, a.value or ""
			if value == "" then return end
			if ask.key == "page" then
				local digits, path = value:match("^:?(%d+)(.*)$")
				local port = tonumber(digits)
				if not port or port < 1 or port > 65535 or (path ~= "" and not path:match("^[/?#]")) then return end
				deck.actions.dispatch(deck.act("machine_open_page", {no = ask.no, port = port, path = path}))
			elseif ask.key == "folder" then deck.actions.dispatch(deck.act("add_project", {machine = ask.no, cwd = value}))
			elseif ask.key == "rename" then deck.actions.dispatch(deck.act("machine_rename", {no = ask.no, name = value}))
			elseif ask.key == "add" then deck.actions.dispatch(deck.act("machine_add", {target = value})) end
			st.machine_prompt = nil
		end,
		peek = function(st, a) st.menu, st.peek = 0, a.tab and a or nil end,
		new = function(st, a)
			st.menu = 0
			deck.actions.dispatch(deck.act("select_project", {project_id = a.project}))
			deck.actions.dispatch(deck.act("set_focus", {widget = "picker"}))
		end,
		row_menu = function(st, a)
			st.sorting, st.machine = false, nil
			st.menu = (st.menu == a.session) and 0 or (a.session or 0)
		end,
		action = function(st, a) st.menu = 0; deck.actions.dispatch(a.act) end,
		info = function(st, a)
			st.menu = 0
			if a.to and st.info then
				local args = st.info.act.args
				args.to = a.to
				deck.actions.dispatch(deck.act("session_info", args))
			end
			st.info = a.act and a or nil
			if a.act then deck.actions.dispatch(a.act) end
		end,
		rename_session = function(st, a) st.menu, st.renaming = 0, a.sid and a or nil end,
		save_session = function(st, a)
			deck.actions.dispatch(deck.act("claude_rename", {claude_session_id = st.renaming.sid, title = a.value or ""}))
			st.renaming = nil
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
