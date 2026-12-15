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
	if s.question then return s.working and "Working · Question" or "Question", "waiting" end
	if s.unseen then return not s.working and "Finished · Unread" or "Unread", "done" end
	if s.working then return "Working", "accent" end
	if s.done then return "Finished", "done" end
	return nil, nil
end

local HARNESS = {pi = "harness_pi", claude = "harness_claude", codex = "harness_codex", agy = "harness_agy", copilot = "harness_copilot", shell = "file_shell"}
local function session_info(s, to)
	return deck.act("session_info", {project_id = s.project, pi_session_id = s.pi_session_id, to = to})
end

local function local_record(s, p)
	return p.allowed.session_info ~= false and (s.machine or 0) == 0 and (s.project or 0) ~= 0 and (s.pi_session_id or "") ~= ""
end

local function waiting(s)
	return s.waiting or s.question or s.quick == "waiting"
end

local function working(s)
	return s.quick == "running" or (not s.quick and s.working and not waiting(s))
end

local function shown(p, query, collapsed)
	local out = {}
	for _, s in ipairs(p.open) do
		local g = p.group_of[s.project or 0]
		local match = not collapsed and (not s.hidden or p.show_hidden or s.error)
			and (not p.pinned or s.pinned) and (not (p.running or p.waiting) or p.running and working(s))
			and matches(query, title(s), g and g.label or "Chats", s.cwd or "", p.machine_name[s.machine or 0] or "", s.harness or s.agent or "", mark(s) or "Ready")
		-- Optional questions stay in the default list but never override a
		-- deliberate search or quick filter. Blocked sessions always stay.
		local optional = s.question and s.working and not s.waiting and s.quick ~= "waiting"
		local filtered = (query or ""):find("%S") or p.running or p.waiting or p.pinned
		if not s.home and (p.enabled or (s.machine or 0) == 0) and (match or waiting(s) and not (optional and filtered)) then
			p.kept[s.id] = not match
			out[#out + 1] = s
		end
	end
	return out
end

local function row(s, p)
	local desc, tone = mark(s)
	local g = p.group_of[s.project or 0]
	local active = s.id == p.selected
	local sid = s.pi_session_id or ""
	if s.waiting then desc = "Needs you · Waiting" end
	local activity = p.page_activity[tostring(s.id)]
	local tip = p.tips["session:" .. s.id]
	if p.kept[s.id] then desc, tone = (s.question and not s.waiting and desc or "Waiting") .. " · kept in view", "waiting" end
	local meta = (activity or (g and g.label or "Chats")) .. " · " .. (desc or "Ready") .. (s.hidden and " · Hidden" or "")
	local host = p.machine_name[s.machine or 0]
	if host then meta = host .. " · " .. meta end
	if activity then tone = tone or "accent" end
	local offline = p.offline[s.machine]
	if offline then tone = "muted" end
	local action = deck.act("focus_session", {session = s.id})
	local result = ui.row{key = "row:" .. s.id, bg = active and "sel" or nil, radius = "radius.md", align = "center",
		ui.button{key = "session:" .. s.id, selected = active, bg = active and "sel" or nil, w = "grow", h = p.dense and 35 or 52,
			pad = {0, 8}, gap = 9, radius = "radius.md",
			on_press = p.phone and ui.intent("action", {act = action}) or action,
			on_select = (s.active_tab or 0) ~= 0 and ui.intent("peek", {tab = s.active_tab, title = title(s)}) or nil,
			on_context = ui.intent("row_menu", {session = s.id}),
			ui.icon{key = "harness", name = HARNESS[s.harness or s.agent] or "harness_pi", fg = s.harness == "codex" and "green" or s.agent == "claude" and "warm" or "hi"},
			ui.column{key = "copy", w = "grow", gap = 3,
				ui.text{key = "title", p.dense and host and (host .. " · " .. title(s)) or title(s), tone = offline and "muted" or nil, weight = active and "semibold" or nil, clip = true},
				not p.dense and ui.text{key = "meta", meta, h = 15, tone = tone or "muted", clip = true} or false},
			(s.comments or 0) > 0 and ui.badge{key = "comments", s.comments .. (s.comments == 1 and " comment" or " comments"), tone = "accent"} or false,
			p.dense and tone and ui.icon{key = "status", name = "mark_idle", tone = tone} or false,
			(tip or p.dense) and ui.tooltip{key = "info", tip or meta} or false},
		p.phone and ui.button{key = "actions", label = "…", on_press = ui.intent("row_menu", {session = s.id})} or false,
		local_record(s, p) and ui.button{key = "info:" .. s.id, focus_order = -1, label = "ⓘ", tone = "muted", pad = {0, 5},
			on_press = ui.intent("info", {act = session_info(s), seq = p.reply.seq or 0}),
			ui.tooltip{key = "tip", "Session info: copy it, or send it to " .. p.agent}} or false,
		s.pinned and sid ~= "" and ui.button{key = "pin:" .. s.id, focus_order = -1, label = "★", pad = {0, 5}, fg = "hi",
			on_press = deck.act("set_pinned", {pi_session_id = sid, pinned = false}), ui.tooltip{key = "tip", "Unpin"}} or false}
	p.session_rows[result] = true
	if waiting(s) then p.waiting_rows[result] = true end
	if not p.kept[s.id] then p.actions[result] = ui.intent("action", {act = action}) end
	return result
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

local MACHINE_STATUS = {online = "Online", connecting = "Connecting…", offline = "Offline", needs_login = "Needs you to log in",
	needs_update = "Needs update", not_installed = "Not installed", taken = "In use there", refused = "Not allowed", unsupported = "Not supported"}

local function section(p, key, label, rows, group)
	local closed = p.folded[key]
	local visible = rows
	if closed then
		visible = {}
		for _, r in ipairs(rows) do if p.waiting_rows[r] then visible[#visible + 1] = r end end
	end
	for _, r in ipairs(visible) do
		p.first = p.first or p.actions[r]
		-- Pinned and Recent can repeat a machine row. Number only its first
		-- visible copy after folding and sorting, just like the Window menu.
		if p.numbered and p.number < 6 and p.session_rows[r] then
			local button = r[1]
			if not p.numbered[button.key] then
				p.numbered[button.key] = true
				p.number = p.number + 1
				button.shortcut = "opt+cmd+" .. p.number
			end
		end
	end
	local menu = group and group.project and not group.remote and ui.intent("project_menu", {project = group.project}) or nil
	return ui.column{key = key, gap = 1,
		ui.row{key = "heading", align = "center",
			ui.button{key = "fold", focus_order = -1, icon = closed and "chevron_right" or "chevron_down", label = label,
				desc = group and group.desc or tostring(#rows), h = 25, pad = {0, 7}, tone = "muted", w = "grow",
				on_press = ui.intent("fold", {key = key}), on_context = menu},
			menu and ui.button{key = "project_more", focus_order = -1, label = "…", h = 25, tone = "muted", on_press = menu,
				ui.tooltip{key = "tip", "Project actions"}} or false},
		table.unpack(visible)}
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

local function page_range(st, key, rows, count, size)
	local pages = math.max(1, math.ceil(count / size))
	local page = math.min(st.pages and st.pages[key] or 1, pages)
	if pages > 1 then
		rows[1] = ui.row{key = "pages", gap = 5,
			ui.button{key = "previous", label = "Previous", disabled = page == 1, on_press = ui.intent("page", {group = key, page = page - 1})},
			ui.text{key = "at", page .. " / " .. pages, w = "grow", tone = "muted"},
			ui.button{key = "next", label = "Next", disabled = page == pages, on_press = ui.intent("page", {group = key, page = page + 1})}}
	end
	return (page - 1) * size + 1, math.min(count, page * size)
end

-- The core mirrors history only for the selected project. Search and quick
-- filters have their own paged results below the machine tree.
local function machine_projects(p, st, m, kids)
	if p.running or p.waiting or p.pinned or (p.query or st.query):find("%S") then return end
	local projects, online = p.by_machine[m.no] or {}, m.status == "online"
	if online and #projects == 0 and m.hub_add_project then
		local denied = p.allowed.add_project == false
		kids[#kids + 1] = ui.button{key = "add_folder", icon = "plus", label = "Add folder on " .. m.name .. "…" .. (denied and p.note or ""),
			h = 30, fg = "hi", disabled = denied, on_press = not denied and ui.intent("machine_do", {key = "folder", no = m.no}) or nil}
	end
	local key, rows = "projects:" .. m.no, {}
	local visible = {}
	for _, pr in ipairs(projects) do if not pr.hidden or p.show_hidden then visible[#visible + 1] = pr end end
	local first, last = page_range(st, key, rows, #visible, 24)
	for i = first, last do
		local pr = visible[i]
		local id, selected = pr.id, pr.id == p.selected_project
		local menu = m.no == 0 and ui.intent("project_menu", {project = id}) or nil
		rows[#rows + 1] = ui.row{key = "project_row:" .. id,
			ui.button{key = "machine_project:" .. id, icon = "folder", label = p.group_of[id].label, h = 30, clip = true, w = "grow",
				selected = selected, disabled = not online or pr.missing, on_context = menu, on_press = deck.act("select_project", {project_id = id})},
			menu and ui.button{key = "project_more", label = "…", on_press = menu, tone = "muted"} or false}
		if selected then
			local n, history = 0, "history:" .. id
			for _, x in ipairs(p.history) do if x.project_id == id and not x.gone and (not x.hidden or p.show_hidden) then
				n = n + 1
				if n > (st.pages and st.pages[history] or 1) * 8 then
					rows[#rows + 1] = ui.button{key = "more", label = "Show more", on_press = ui.intent("page", {group = history, page = (n - 1) // 8 + 1})}
					break
				end
				rows[#rows + 1] = ui.button{key = "machine_session:" .. x.id, label = title(x), clip = true, icon = "clock", h = 28,
					disabled = not online, on_press = ui.intent("action", {act = deck.act("open_session", {project_id = id, pi_session_id = x.resume_id or x.id})}),
					on_context = menu and ui.intent("row_menu", {session = x.id}) or nil}
			end end
		end
		if selected or m.no ~= 0 then
			rows[#rows + 1] = ui.button{key = "new:" .. id, label = "New session", icon = "plus", h = 28, tone = "muted",
				disabled = not online or pr.missing or p.allowed.new_chat == false, on_press = ui.intent("new", {project = id, revision = pr.launch_revision})}
		end
	end
	if #rows > 0 then kids[#kids + 1] = section(p, key, "Projects", rows, {desc = tostring(#visible)}) end
end

-- Link state belongs to the core (machine_status_text / machine_action_label),
-- including pending installs. Session counts are independent of the search.
local function machine_section(p, st, m, sessions)
	local no, online = m.no, m.status == "online"
	local key, menu = "machine:" .. no, ui.intent("machine", {no = no})
	local closed = (no == 0 and st.local_fold) or p.folded[key]
	local facts, count = p.facts[no] or {}, p.count[no] or {open = 0, needs = 0, working = 0}
	local status = m.label or MACHINE_STATUS[m.status] or m.status or "Offline"
	local why = facts.why or ""
	local tip = m.name .. (facts.target and facts.target ~= m.name and (" (" .. facts.target .. ")") or "") .. ": " .. (why ~= "" and why or status)
	if facts.raw and facts.raw ~= why then tip = tip .. "\n" .. facts.raw end
	local tone = m.action == "Retry" and "error" or online and "done" or m.status == "connecting" and "accent"
		or (m.status == "offline" or m.status == "taken") and "muted" or "waiting"
	local action = m.action or ""
	local command = ({Connect = "machine_connect", ["Try again"] = "machine_connect", ["Take back"] = "machine_connect",
		["Log in…"] = "machine_login", ["Keep running…"] = "machine_linger", ["Install…"] = "machine_install",
		Update = "machine_install", Retry = "machine_install", Cancel = "machine_install"})[action]
	local blocked = command and p.allowed[command] == false
	local kids = {key = key, gap = 2, on_context = menu,
		ui.row{key = "heading", gap = 3, align = "center",
			ui.button{key = "machine_fold", focus_order = -1, w = "grow", h = 42, pad = {0, 5}, gap = 5,
				on_press = ui.intent("fold", {key = key}), on_context = menu,
				ui.icon{key = "fold", name = closed and "chevron_right" or "chevron_down", tone = "muted"},
				ui.icon{key = "dot", name = "mark_idle", tone = tone},
				ui.column{key = "copy", gap = 2, w = "grow",
					ui.text{key = "name", m.name, weight = "semibold", clip = true},
					ui.text{key = "status", status .. (closed and " · " .. count.open .. " open" or ""), tone = "muted", clip = true}},
				ui.tooltip{key = "reason", tip}},
			command and ui.button{key = "action", label = action, h = 26, pad = {0, 6}, bg = "pop", fg = "hi", radius = "radius.md",
				disabled = blocked, on_press = not blocked and ui.intent("machine_do", {act = deck.act(command, {no = no, cancel = action == "Cancel" or nil})}) or nil,
				blocked and ui.tooltip{key = "note", action .. p.note} or false} or false,
			ui.button{key = "machine_more", label = "…", h = 26, pad = {0, 5}, tone = "muted", on_press = menu,
				ui.tooltip{key = "tip", "Machine actions"}}},
		blocked and ui.text{key = "local_only", "at your Mac · " .. p.host, tone = "muted", wrap = true} or false,
		why ~= "" and (not online or facts.update == "command_only") and ui.text{key = "problem", why, wrap = true, max_h = 36, clip = true, tone = "muted"} or false,
		online and count.needs + count.working > 0 and ui.row{key = "counts", gap = 5, pad = {0, 8}, wrap = true,
			count.needs > 0 and ui.badge{key = "needs", "Needs you " .. count.needs, tone = "waiting"} or false,
			count.working > 0 and ui.badge{key = "working", "Working " .. count.working, tone = "accent"} or false} or false}
	if closed then
		for _, s in ipairs(sessions) do if waiting(s) then
			local r = row(s, p)
			kids[#kids + 1], p.first = r, p.first or p.actions[r]
		end end
	else
		groups(p, sessions, kids)
		if not st.collapsed then machine_projects(p, st, m, kids) end
	end
	return ui.column(kids)
end

local function list(p, st)
	p.actions, p.kept = {}, {}
	local shown = shown(p, p.query or st.query, st.collapsed)
	p.dense, p.folded, p.grouped = st.dense, st.folded or {}, st.grouped or #p.machines > 0
	p.waiting_rows, p.session_rows = {}, {}
	p.numbered, p.number = not st.collapsed and {} or nil, 0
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
	local pins, pinned, recent = {}, {}, {}
	for _, s in ipairs(sorted(shown, "recent")) do
		if s.pinned then pins[#pins + 1] = s
		elseif #p.machines > 0 and (s.shown_at or 0) > 0 and s.id ~= p.current and #recent < 5 then
			recent[#recent + 1] = row(s, p)
		end
	end
	table.sort(pins, function(a, b) return (a.pin_index or 0) < (b.pin_index or 0) end)
	for i, s in ipairs(pins) do pinned[i] = row(s, p) end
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
	if not p.enabled then
		groups(p, here, kids)
	else
		p.count = {}
		for _, s in ipairs(p.open) do if not s.home then
			local no = s.machine or 0
			local c = p.count[no] or {open = 0, needs = 0, working = 0}
			p.count[no], c.open = c, c.open + 1
			if tier(s) == 1 then c.needs = c.needs + 1 end
			if working(s) then c.working = c.working + 1 end
		end end
		kids[#kids + 1] = machine_section(p, st, {no = 0, name = p.host, label = "this Mac", status = "online"}, here)
		for _, m in ipairs(p.machines) do kids[#kids + 1] = machine_section(p, st, m, away[m.no] or {}) end
	end
	return kids, #shown
end

-- Search the same history as Projects and Chats. Page after filtering so even a
-- broad search cannot put thousands of rows into a single tree.
local function library(p, st, query, kids)
	if p.running or p.waiting or (not p.pinned and not query:find("%S")) then return 0 end
	local count = 0
	for _, source in ipairs({p.projects, p.history, p.chats}) do
		local rows, projects, matches_in_group = {}, source == p.projects, {}
		local label = projects and "Projects" or source == p.chats and "Saved chats" or "Saved sessions"
		for _, x in ipairs(source) do
			local g = p.group_of[x.project_id or x.id]
			local name = projects and g and g.label or title(x)
			if not x.missing and not x.gone and (not projects or x.group ~= "chats")
				and (p.show_hidden or not x.hidden) and (not p.pinned or x.pinned)
				and (p.enabled or not g or not g.remote) and matches(query, name, x.cwd or "", g and g.label or "", x.harness or "", g and g.host or "") then
				matches_in_group[#matches_in_group + 1] = x
			end
		end
		local n = #matches_in_group
		count = count + n
		local first, last = page_range(st, label, rows, n, 40)
		for i = first, last do
			local x = matches_in_group[i]
			local g = p.group_of[x.project_id or x.id]
			local action = projects and ui.intent("new", {project = x.id, revision = x.launch_revision}) or ui.intent("action", {
				act = deck.act("open_session", {project_id = x.project_id, pi_session_id = x.resume_id or x.id})})
			if g and p.offline[g.machine] then action = nil end
			local r = ui.button{key = (projects and "project:" or "resume:") .. x.id, label = projects and g.label or title(x), clip = true,
				icon = projects and "folder" or "clock", desc = g and (g.host or not projects and g.label) or nil,
				w = "grow", h = 32, disabled = not action, on_press = action,
				on_context = g and not g.remote and (projects and ui.intent("project_menu", {project = x.id}) or ui.intent("row_menu", {session = x.id})) or nil}
			rows[#rows + 1], p.actions[r] = r, action
		end
		if #rows > 0 then kids[#kids + 1] = section(p, "matches:" .. label, label, rows) end
	end
	return count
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
	local needs, running, count = 0, 0, 0
	for _, s in ipairs(p.open) do
		if not s.home and (p.enabled or (s.machine or 0) == 0) and (not s.hidden or p.show_hidden or tier(s) == 1) then
			count = count + 1
			if tier(s) == 1 then needs = needs + 1 end
			if working(s) then running = running + 1 end
		end
	end
	local function pill(key, label, active, tone)
		return ui.button{key = "view:" .. key, label = label, selected = active, h = 25, pad = {0, 4}, focus_order = -1,
			bg = active and "pop" or nil, fg = tone or (active and "fg" or "muted"), on_press = ui.intent("view", {id = key, on = not active})}
	end
	return ui.column{key = "view_bar",
		not st.collapsed and ui.row{key = "filters", gap = 3, pad = {0, 10, 8, 10}, align = "center", wrap = true,
			pill("all", "All " .. count, not p.running and not p.waiting and not p.pinned and p.view ~= "attention"),
			pill("attention", "Needs you " .. needs, p.view == "attention", needs > 0 and "warm" or nil),
			pill("working", "Working " .. running, p.running, running > 0 and "hi" or nil),
			pill("waiting", "Waiting", p.waiting), pill("pinned", "Pinned", p.pinned)} or false,
		ui.separator{key = "list_line"},
		ui.row{key = "header", h = 34, pad = {0, 10}, gap = 2,
			ui.button{key = "collapse", focus_order = -1, label = "OPEN SESSIONS", w = "grow", h = 25, pad = {0, 5}, tone = "muted", weight = "semibold",
				icon = st.collapsed and "chevron_right" or nil, on_press = ui.intent("toggle")},
			ui.button{key = "sort", focus_order = -1, icon = "sort", h = 25, pad = {0, 4}, tone = "muted", on_press = ui.intent("sort"),
				ui.tooltip{key = "tip", "Sort: " .. (SORT_LABEL[p.sort] or "Recent")}},
			ui.button{key = "show_hidden", focus_order = -1, icon = p.show_hidden and "eye" or "eye_off", h = 25, pad = {0, 4}, fg = p.show_hidden and "hi" or "muted", selected = p.show_hidden,
				on_press = deck.act("set_filter", {show_hidden = not p.show_hidden}), ui.tooltip{key = "tip", p.show_hidden and "Hide hidden sessions" or "Show hidden"}},
			ui.button{key = "more", focus_order = -1, label = "…", h = 25, pad = {0, 4}, disabled = p.current == 0, on_press = ui.intent("row_menu", {session = p.current})}},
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
	if not st.machine or not p.enabled then return false end
	local items = {}
	local function item(key, label, act, disabled)
		local command = act and act.action or ({folder = "add_project", page = "machine_open_page", rename = "machine_rename"})[key]
		local blocked = p.allowed[key == "add" and "machine_add" or command] == false
		items[#items + 1] = ui.menu_item{key = key, label = blocked and label .. p.note or label, disabled = disabled or blocked,
			on_press = not blocked and ui.intent("machine_do", {key = key, act = act}) or nil}
	end
	if st.machine == 0 then
		item("add", "Add a machine…", deck.act("set_focus", {widget = "settings:machine_add"}))
	else
		local m
		for _, x in ipairs(p.machines) do if x.no == st.machine then m = x end end
		if not m then return false end
		local online = m.status == "online"
		if m.status == "needs_login" then
			item("login", "Log in…", deck.act("machine_login", {no = m.no}))
		elseif not online then
			item("connect", m.status == "taken" and "Take back" or m.action == "Try again" and "Try again" or "Connect", deck.act("machine_connect", {no = m.no}))
			item("login", "Log in…", deck.act("machine_login", {no = m.no}), m.status ~= "needs_login")
		end
		if online and m.hub_add_project then item("folder", "Add folder on " .. m.name .. "…") end
		item("page", "Open web page…", nil, not online)
		item("rename", "Rename…")
		item("remove", "Remove…", deck.act("machine_remove", {no = m.no}))
	end
	item("settings", "Machines settings…", deck.act("set_focus", {widget = "settings:machines"}))
	return ui.menu{key = "machine_menu", w = 300, on_toggle = ui.intent("machine"), table.unpack(items)}
end

local function machine_prompt(p, st)
	local ask = st.machine_prompt
	if not ask then return false end
	local name = p.machine_name[ask.no]
	if not name or not p.enabled then return false end
	local title, key, hint
	if ask.key == "folder" then title, key, hint = "Add folder on " .. name, "path", "Full path or ~/folder"
	elseif ask.key == "page" then title, key, hint = "Open web page on " .. name, "port", "Port or port/path, e.g. 3000/docs"
	elseif ask.key == "rename" then title, key, hint = "Rename " .. name, "name", "Machine name"
	end
	return ui.dialog{key = ask.key, title = title, modal = true, w = 420, on_toggle = ui.intent("machine_cancel"),
		ui.field{key = key, placeholder = hint .. " · Enter to submit", w = "grow", on_submit = ui.intent("machine_submit")}}
end

-- The open actions of one session (st.menu), as a menu under the bar.
local function row_menu(p, session)
	if not session or session == 0 then return false end
	local s
	for _, x in ipairs(p.open) do if x.id == session then s = x; break end end
	-- Saved session IDs are strings, unlike open sessions' numeric IDs.
	if type(session) == "string" then
		for _, x in ipairs(p.history) do if x.id == session then
			s = {saved = true, title = x.title, pi_session_id = x.resume_id or x.id, project = x.project_id, agent = x.harness}
			break
		end end
	end
	if s == nil then return false end
	local sid = s.pi_session_id or ""
	local g = p.group_of[s.project or 0]
	local known = local_record(s, p)
	local file = known and (s.agent ~= "claude" or s.transcript)
	local function item(key, label, act)
		local blocked = p.allowed[act.action] == false
		return ui.kit.menu_item{key = key, label = blocked and label .. p.note or label, disabled = blocked, on_press = not blocked and ui.intent("action", {act = act}) or nil}
	end
	local tabs = {}
	if s.pinned and s.pin_index then
		for _, dir in ipairs({-1, 1}) do
			local at = s.pin_index + dir
			if at >= 0 and at < s.pin_count then
				tabs[#tabs + 1] = item(dir < 0 and "move_up" or "move_down", dir < 0 and "Move up" or "Move down",
					deck.act("set_pinned", {pi_session_id = sid, pinned = true, index = at}))
			end
		end
	end
	local targets = g and g.targets or {}
	for i, target in ipairs(targets) do if not target.continue_only then
		if target.project_id > 0 then
			tabs[#tabs + 1] = ui.kit.menu_item{key = "remote:" .. target.project_id, label = target.label, disabled = p.allowed.new_chat == false,
				on_press = ui.intent("new", {project = target.project_id, revision = p.revisions[target.project_id]})}
		else
			tabs[#tabs + 1] = ui.kit.menu_item{key = "more:" .. i, label = target.label, disabled = true}
		end
	end end
	if s.agent == "pi" and sid ~= "" and (s.saved or p.allowed.pi_handoff == false) then
		for i, target in ipairs(targets) do
			if target.can_continue then
				tabs[#tabs + 1] = item("continue:" .. target.project_id, target.label:gsub("^New session", "Continue this conversation"), deck.act("pi_handoff", {
					project_id = s.project, pi_session_id = sid, to_project_id = target.project_id, run = target.run, folder = target.folder}))
			elseif target.continue_only then
				tabs[#tabs + 1] = ui.kit.menu_item{key = "continue_more:" .. i, label = target.label, disabled = true}
			end
		end
	end
	if s.saved then
		table.insert(tabs, 1, item("resume", "Resume", deck.act("open_session", {project_id = s.project, pi_session_id = sid})))
		return ui.kit.menu{key = "row_menu", label = title(s), w = 390, on_toggle = ui.intent("row_menu"), table.unpack(tabs)}
	end
	for i, target in ipairs(s.handoff or {}) do
		tabs[#tabs + 1] = target.to_project_id == 0 and ui.kit.menu_item{key = "continue_more:" .. i, label = target.label, disabled = true} or
			item("continue:" .. target.to_project_id, "Continue this conversation on " .. target.label, deck.act("pi_handoff", {
			project_id = s.project, pi_session_id = sid, to_project_id = target.to_project_id, run = target.run, folder = target.folder}))
	end
	if (s.agent == "claude" or s.agent == "pi") and (s.machine or 0) == 0 then
		for _, h in ipairs(p.harnesses) do
			if h.installed and h.id ~= "pi" then
				local label = "New " .. (h.id == "claude" and "Claude" or h.name or h.id) .. " tab here"
				if #(h.accounts or {}) > 1 then
					for i, account in ipairs(h.accounts) do
						tabs[#tabs + 1] = item("new:" .. h.id .. ":" .. i, label .. " · " .. account,
							deck.act("new_claude_tab", {session = s.id, harness = h.id, account = account}))
					end
				else
					tabs[#tabs + 1] = item("new:" .. h.id, label, deck.act("new_claude_tab", {session = s.id, harness = h.id}))
				end
			end
		end
	end
	local path = {project_id = s.project, pi_session_id = sid}
	local menu = {key = "row_menu", label = title(s), w = 390, on_toggle = ui.intent("row_menu"),
		ui.kit.menu_item{key = "peek", label = "Peek", desc = (s.active_tab or 0) == 0 and "No active tab" or "Space", disabled = (s.active_tab or 0) == 0,
			on_press = ui.intent("peek", {tab = s.active_tab, title = title(s)})},
		ui.kit.menu_item{key = "focus", label = "Focus", on_press = ui.intent("row_do", {op = "focus", session = s.id})},
		ui.separator{key = "before_pin"},
		ui.kit.menu_item{key = "pin", label = s.pinned and "Unpin" or "Pin", disabled = sid == "", desc = sid == "" and "Not saved" or nil,
			on_press = ui.intent("row_do", {op = "pin", sid = sid, on = not s.pinned})},
		(s.machine or 0) == 0 and sid ~= "" and (s.agent == "claude" or s.pi_rename) and ui.kit.menu_item{key = "rename", label = "Rename…",
			on_press = ui.intent("rename_session", {sid = sid, pi = s.pi_rename, title = title(s)})} or false,
		known and ui.kit.menu_item{key = "info", label = "Session info", on_press = ui.intent("info", {act = session_info(s), seq = p.reply.seq or 0})} or false,
		file and item("reveal", "Reveal in Finder", deck.act("reveal", path)) or false,
		file and item("copy_path", "Copy path", deck.act("copy_path", path)) or false,
		known and item("copy_info", "Copy session info", session_info(s, "clipboard")) or false,
		known and item("send", "Send to " .. p.agent, session_info(s, "agent")) or false,
		ui.kit.menu_item{key = "hide", label = s.hidden and "Show" or "Hide", disabled = sid == "", desc = sid == "" and "Not saved" or nil,
			on_press = ui.intent("row_do", {op = "hide", sid = sid, on = not s.hidden})},
		ui.kit.menu_item{key = "unread", label = s.unseen and "Mark as read" or "Mark as unread", desc = (s.active_tab or 0) == 0 and "No active tab" or nil, disabled = (s.active_tab or 0) == 0,
			on_press = ui.intent("row_do", {op = "unread", seen = s.unseen, sid = s.unseen and sid ~= "" and sid or nil,
				tab = (not s.unseen or sid == "") and s.active_tab or nil})},
		g and g.project and ui.separator{key = "before_project"} or false,
		g and g.project and ui.kit.menu_item{key = "new", label = "New session in project", desc = g.missing and "Missing folder" or nil, disabled = g.missing,
			on_press = not g.missing and ui.intent("new", {project = g.project, revision = p.revisions[g.project]}) or nil} or false,
		g and g.project and not g.remote and ui.kit.menu_item{key = "rename_project", label = "Rename project…",
			on_press = ui.intent("rename", {project = g.project, name = g.name})} or false,
		ui.separator{key = "before_close"},
		ui.kit.menu_item{key = "restart", label = "Restart session", on_press = ui.intent("row_do", {op = "restart", session = s.id})},
		ui.kit.menu_item{key = "close", label = "Close session", intent = "danger", on_press = ui.intent("row_do", {op = "close", session = s.id})},
	}
	for i, tab in ipairs(tabs) do table.insert(menu, 4 + i, tab) end
	return ui.kit.menu(menu)
end

-- A project's name field (st.rename): Save renames it ("" = its folder's name again).
local function rename_form(st)
	if st.rename == 0 then return false end
	return ui.row{key = "rename_form", gap = 4, align = "center",
		ui.field{key = "rename_name", value = st.rename_text, placeholder = "Project name (empty: the folder's)", grow = 1,
			on_change = ui.intent("rename_text"), on_submit = ui.intent("rename_save")},
		ui.button{key = "rename_save", label = "Save", on_press = ui.intent("rename_save")},
		ui.button{key = "rename_cancel", label = "Cancel", on_press = ui.intent("rename", {project = st.rename})},
	}
end

local function session_dialog(p, st)
	if st.peek then
		return ui.dialog{key = "peek_dialog", title = st.peek.title, modal = true, w = 680, on_toggle = ui.intent("peek"),
			ui.surface{key = "mirror", kind = "terminal", view = "tab:" .. st.peek.tab, mirror = true, h = 340},
			ui.button{key = "done", label = "Done", on_press = ui.intent("peek")}}
	elseif st.renaming then
		return ui.dialog{key = "rename_session", title = "Rename session", modal = true, w = 410, on_toggle = ui.intent("rename_session"),
			ui.field{key = "name", placeholder = st.renaming.title, w = "grow", on_submit = ui.intent("save_session")}}
	elseif st.info and p.allowed.session_info ~= false then
		local info, data = st.info, p.reply.data
		local received = p.reply.command == "session_info" and p.reply.seq > info.seq and data and data.id == info.act.args.pi_session_id
		return ui.dialog{key = "session_info", title = "Session info", modal = true, w = 560, on_toggle = ui.intent("info"),
			ui.text{key = "facts", received and data.text or p.reply.error or "Loading…", wrap = true},
			received and ui.row{key = "actions", gap = 6,
				ui.button{key = "copy_info", label = "Copy session info", on_press = ui.intent("info", {to = "clipboard"})},
				ui.button{key = "send", label = "Send to " .. p.agent, on_press = ui.intent("info", {to = "agent"})}} or false}
	end
	return false
end

local function props(v, card)
	local ws, ss = v.workspaces or {}, v.sessions or {}
	local reply = (v.window or {}).last_result or {}
	local group_of, machine_name, by_machine = {}, {}, {}
	local machines = ws.machines_enabled ~= false and ws.machines or {}
	if #machines > 0 then machine_name[0] = "this Mac" end
	for _, m in ipairs(machines) do machine_name[m.no] = m.name end
	local project, revisions = nil, {}
	if card then
		for _, s in ipairs(ss.open or {}) do if s.id == card then project = s.project; break end end
	end
	for _, pr in ipairs(ws.items or {}) do
		if pr.launch_revision then revisions[pr.id] = pr.launch_revision end
		if not card or pr.id == project then
			if not card and pr.group ~= "chats" then
				local no = pr.machine or 0
				by_machine[no] = by_machine[no] or {}
				table.insert(by_machine[no], pr)
			end
			local name = (pr.name ~= nil and pr.name ~= "") and pr.name or pr.label or "Project"
			group_of[pr.id] = pr.group == "chats" and {key = "chats", label = "Chats"} or
				{key = "project:" .. pr.id, label = name, desc = pr.missing and "Missing" or nil,
					project = pr.id, name = pr.name or "", missing = pr.missing, targets = pr.targets, machine = pr.machine, host = machine_name[pr.machine or 0], remote = (pr.machine or 0) ~= 0}
		end
	end
	for _, d in ipairs(ws.docks or {}) do
		if (d.project or 0) ~= 0 and (not card or d.project == project) then group_of[d.project] = {key = "dock:" .. d.id, label = "Dry Dock · " .. d.name, dock = true} end
	end
	local p = {allowed = ws.allowed or {}, revisions = revisions, note = " · at your Mac · " .. (ws.host or "Deckhand host"),
		reply = reply.command == "session_info" and reply or {}, agent = ss.agent_name or "Atlas",
		harnesses = (v.settings or {}).harnesses or {}, open = ss.open or {}, group_of = group_of}
	if card then return p end
	-- The core projects global-page selection here, so focus changes alone never invalidate this list.
	p.host = ws.host and ws.host ~= "" and ws.host or "This Mac"
	p.enabled, p.by_machine, p.selected_project = ws.machines_enabled == true or #machines > 0, by_machine, ws.selected
	p.facts, p.offline = {}, {}
	for _, m in ipairs(((v.settings or {}).machines or {}).items or {}) do p.facts[m.no] = m end
	for _, m in ipairs(machines) do p.offline[m.no] = m.status ~= "online" end
	p.current, p.selected = ss.current or 0, not ss.global_view and ss.current
	p.machines, p.machine_name = machines, machine_name
	p.page_activity, p.tips = (v.window or {}).page_activity or {}, (v.window or {}).status_tips or {}
	p.query, p.running, p.waiting, p.pinned = ss.filter, ss.only_running, ss.only_waiting, ss.only_pinned
	p.projects, p.history, p.chats = ws.items or {}, ss.history or {}, ss.chat_history or {}
	p.view, p.sort, p.show_hidden = ss.view or "projects", ss.sort or "recent", ss.show_hidden == true
	return p
end

-- A card is a separate instance of the Bridge menu. Once dismissed it reads no
-- views, so changes to the desk cannot wake a second navigator.
local function card_menu(v, st, card)
	local popup
	if st.launch then
		popup = ui.use("deckhand.picker", {key = st.launch})
	elseif st.rename ~= 0 then
		popup = ui.dialog{key = "rename_project", title = "Rename project", modal = true, w = 480,
			on_toggle = ui.intent("rename", {project = st.rename}), rename_form(st)}
	elseif st.menu == nil then
		popup = row_menu(props(v, card), card)
	elseif st.peek or st.renaming or st.info then
		popup = session_dialog(st.info and props(v, card), st)
	end
	if not popup then return ui.row{key = "closed", hidden = true} end
	return ui.column{key = "card_menu", popup}
end

local function navigator(v, st, phone)
	local p = props(v)
	if phone then p.view, p.phone = "projects", true end
	local kids, n = list(p, st)
	local query = p.query or st.query
	if not st.collapsed then n = n + library(p, st, query, kids) end
	local open = not st.collapsed
	if open and p.view ~= "attention" then
		local blocked = p.allowed.machine_add == false
		kids[#kids + 1] = ui.button{key = "add_machine", icon = "plus", label = "Add a machine…", tone = "muted", h = 32, w = "grow",
			disabled = blocked, on_press = not blocked and ui.intent("action", {act = deck.act("set_focus", {widget = p.enabled and "settings:machine_add" or "settings:machines"})}) or nil,
			ui.tooltip{key = "tip", blocked and "Add a machine…" .. p.note or "Add a machine you reach with ssh: user@host or an SSH alias"}}
		if blocked then kids[#kids + 1] = ui.text{key = "machine_note", "at your Mac · " .. p.host, tone = "muted", wrap = true} end
	end
	return ui.focus_group{key = "sidebar", nav = "vertical", grow = 1, w = "grow", role = "navigation",
		st.collapsed and ui.use("deckhand.bridge", {key = "session_keys"}) or false,
		open and ui.row{key = "search", pad = {0, 12, 8, 12},
			ui.field{key = "filter", icon = "search", w = "grow", h = 33, value = query, placeholder = "Find projects and sessions",
				bg = "bg_field", border = "line", radius = "radius.md", on_change = ui.intent("query"), on_submit = p.first, on_toggle = ui.intent("clear_filter")}} or false,
		view_bar(p, st),
		sort_menu(p, st), machine_menu(p, st), machine_prompt(p, st),
		row_menu(p, st.menu), session_dialog(p, st),
		open and rename_form(st) or false,
		not phone and st.launch and ui.use("deckhand.picker", {key = st.launch}) or false,
		open and st.project_menu and ui.use("deckhand.picker", {key = "project:" .. st.project_menu .. ":" .. st.serial}) or false,
		ui.scroll{key = "session_scroll", grow = 1, pad = {0, 8},
			(open or n > 0) and ui.column{key = "sessions", gap = 3, table.unpack(kids)} or false,
			(open and n == 0 and (query ~= "" or p.running or p.waiting or p.pinned)) and ui.text{key = "no_match", "Nothing matches", tone = "muted"} or false,
		},
	}
end

return ui.component{
	id = "deckhand.sidebar",
	slot = "workspace.navigator",
	state = {schema = 1, defaults = {collapsed = false, query = "", rename = 0, rename_text = ""}, persist = {"collapsed", "local_fold"}, retain = {"folded", "launch", "serial"}},
	-- The host tracks only keys read from this lazy view, so a dismissed card menu subscribes to nothing.
	select = function(v) return v end,
	render = function(v, st, ctx)
		local card = tonumber(ctx.placement:match("^card:(%d+):"))
		if card then return card_menu(v, st, card) end
		return navigator(v, st)
	end,
	compact = function(v, st, ctx)
		if ctx.placement == "phone_machines" then
			-- The tree owns its modal so navigation can retire it immediately,
			-- including when tapping the already-focused session. A remote
			-- launch replaces the dialog rather than nesting under it.
			return ui.column{key = "machine_control",
				ui.button{key = "machines", label = "Machines", h = 28, on_press = ui.intent("machines")},
				st.machines and ui.dialog{key = "machine_tree", title = "Machines", modal = true, w = "grow", h = 510,
					on_toggle = ui.intent("machines"), navigator(v, st, true)} or false,
				st.launch and ui.use("deckhand.picker", {key = st.launch}) or false}
		end
		local card = tonumber(ctx.placement:match("^card:(%d+):"))
		if card then return card_menu(v, st, card) end
		local p = props(v)
		-- a tab strip (one visible session at a time); its view bar and the current session's
		-- actions are deckhand.session_actions' (under it)
		p.kept = {}
		local tabs, list = {}, shown(p, p.query or st.query)
		for _, s in ipairs(sorted(list, p.view == "attention" and "attention" or p.sort)) do
			local desc = mark(s)
			local host = p.machine_name[s.machine or 0]
			tabs[#tabs + 1] = ui.tab{key = "session:" .. s.id, label = host and (host .. " · " .. title(s)) or title(s),
				desc = desc, active = s.id == p.selected, on_press = deck.act("focus_session", {session = s.id})}
		end
		return ui.tabs{key = "sessions", table.unpack(tabs)}
	end,
	intents = {
		toggle = function(st) st.collapsed = not st.collapsed end,
		fold = function(st, a)
			if a.key == "machine:0" then st.local_fold = not st.local_fold; return end
			st.folded = st.folded or {}
			st.folded[a.key] = not st.folded[a.key]
		end,
		group = function(st) st.grouped, st.sorting = not st.grouped, false end,
		density = function(st) st.dense, st.sorting = not st.dense, false end,
		page = function(st, a)
			st.pages = st.pages or {}
			st.pages[a.group] = a.page
		end,
		query = function(st, a)
			st.query, st.pages = a.value or "", nil
			deck.actions.dispatch(deck.act("set_filter", {text = st.query}))
		end,
		clear_filter = function(st)
			st.query, st.pages = "", nil
			deck.actions.dispatch(deck.act("set_filter", {text = ""}))
		end,
		-- a session's actions: open (again: closed); one of them runs and closes them
		view = function(st, a)
			if a.id ~= "all" and a.id ~= "attention" then
				deck.actions.dispatch(deck.act("set_filter", {[a.id == "working" and "running" or a.id] = a.on}))
				return
			end
			deck.actions.dispatch(deck.act("set_filter", {running = false, waiting = false, pinned = false}))
			deck.actions.dispatch(deck.act("set_sidebar_view", {view = a.id == "attention" and "attention" or "projects"}))
		end,
		sort = function(st, a)
			st.menu, st.machine, st.sorting = 0, nil, not st.sorting
			if a.by then deck.actions.dispatch(deck.act("set_sort", {section = "sessions", by = a.by})) end
		end,
		machines = function(st)
			st.machines, st.machine, st.menu, st.sorting = not st.machines, nil, 0, false
		end,
		machine = function(st, a) st.menu, st.sorting, st.machine = 0, false, a.no end,
		machine_do = function(st, a)
			local no = a.no or st.machine
			st.machine = nil
			if a.act then
				if a.act.action == "set_focus" or a.act.action == "machine_login" then st.machines = false end
				deck.actions.dispatch(a.act)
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
			end
			if ask.key ~= "rename" then st.machines = false end
			st.machine_prompt = nil
		end,
		peek = function(st, a) st.menu, st.peek = 0, a.tab and a or nil end,
		new = function(st, a)
			st.menu, st.machines = 0, false
			deck.actions.dispatch(deck.act("select_project", {project_id = a.project}))
			if a.revision then
				st.serial = (st.serial or 0) + 1
				st.launch = "remote:" .. a.project .. ":" .. a.revision .. ":" .. st.serial
			else deck.actions.dispatch(deck.act("set_focus", {widget = "picker:new_session"})) end
		end,
		project_menu = function(st, a)
			st.project_menu, st.serial, st.menu = a.project, (st.serial or 0) + 1, 0
		end,
		row_menu = function(st, a)
			st.project_menu = nil
			st.sorting, st.machine = false, nil
			st.menu = (st.menu == a.session) and 0 or (a.session or 0)
		end,
		action = function(st, a) st.menu, st.machines = 0, false; deck.actions.dispatch(a.act) end,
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
			deck.actions.dispatch(st.renaming.pi and deck.act("pi_rename", {pi_session_id = st.renaming.sid, name = a.value or ""})
				or deck.act("claude_rename", {claude_session_id = st.renaming.sid, title = a.value or ""}))
			st.renaming = nil
		end,
		row_do = function(st, a)
			st.menu = 0
			if a.op == "focus" or a.op == "close" then st.machines = false end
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
