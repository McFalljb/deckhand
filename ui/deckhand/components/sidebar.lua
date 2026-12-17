-- deckhand.sidebar: the Bridge's session list (W09 D02; workspace.navigator, under deckhand.bridge's
-- header). A live filter, Pinned and Recent, then every open session grouped by
-- machine (a header with its link's status when there are other machines), then by Dry Dock,
-- project or Chats; each row marks what needs the user (waiting, error, question, unread) and
-- whether it works. It reads workspaces and sessions, so nothing else
-- (a terminal printing, a job finishing, a notification) re-renders it. Compact (a phone): the
-- same rows and menus, with search and sort in session_actions.
local k = ui.kit
-- Harness brand colours (POLISH-V2.md Colour). pi's and Claude's logos keep their own colours.
local BRAND = {pi = "running", claude = "warm", codex = "green", agy = "question", copilot = "purple"}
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

-- quick also counts some questions as waits. A question alone is not a wait.
local function waiting(s)
	return s.waiting or (s.quick == "waiting" and not s.question)
end

local function working(s)
	return not waiting(s) and (s.working or s.quick == "running")
end

-- The word, its colour (a theme token: POLISH-V2.md Colour) and its glyph.
local function mark(s)
	if waiting(s) then return "Waiting for you", "waiting", "mark_waiting" end
	if s.error then return "Error", "error", "mark_error" end
	if s.question then return working(s) and "Working · Question" or "Question", "question", "mark_question" end
	if s.unseen then return working(s) and "Working · Unread" or s.done and "Finished · Unread" or "Unread", "accent", "bell" end
	if working(s) then return "Working", "running", "mark_working" end
	if s.done then return "Finished", "done", "check" end
	return nil, nil
end

local function session_info(s)
	return deck.act("session_info", {project_id = s.project, pi_session_id = s.pi_session_id})
end

local function local_record(s, p)
	return p.allowed.session_info ~= false and (s.machine or 0) == 0 and (s.project or 0) ~= 0 and (s.pi_session_id or "") ~= ""
end

local function shown(p, query, collapsed)
	local out = {}
	for _, s in ipairs(p.open) do
		local g = p.group_of[s.project or 0]
		local visible = waiting(s) or not collapsed and (not s.hidden or p.show_hidden or s.error)
		if not s.home and visible and (p.enabled or (s.machine or 0) == 0) and (not p.pinned or s.pinned)
			and (not (p.running or p.waiting) or p.running and working(s) or p.waiting and waiting(s))
			and matches(query, title(s), g and g.label or "Chats", s.cwd or "", p.machine_name[s.machine or 0] or "", s.harness or s.agent or "", mark(s) or "") then
			out[#out + 1] = s
		end
	end
	return out
end

-- kit.list_row, except that the title is regular weight: medium only for the selected or an
-- unread session, so the list reads as text and the one you are on stands out. The button's fg
-- inks only its harness glyph (the brand colour); the title keeps the text colour. The status
-- word leads the second line in its status colour, the rest stays quiet.
local function session_button(p)
	p.hide_label, p.w, p.min_h = true, "grow", (p.secondary or p.state) and 44 or 32
	p.radius, p.pad, p.gap = "radius.md", {4, 8}, 8
	local line = p.state and ui.row{key = "meta", w = "100%",
		ui.text{key = "state", p.state, size = "caption", fg = p.state_fg},
		p.secondary and ui.text{key = "secondary", " · " .. p.secondary, size = "caption", fg = "text_secondary", clip = true, elide = p.secondary_elide} or false}
		or p.secondary and ui.text{key = "secondary", p.secondary, size = "caption", fg = "text_secondary", clip = true, elide = p.secondary_elide}
	local kids = {p.leading or false,
		ui.column{key = "copy", w = "grow", gap = 2,
			ui.text{key = "title", p.label, weight = p.strong and "medium" or nil, fg = "text", clip = true, elide = p.title_elide},
			line or false},
		p.status or false}
	for i, c in ipairs(kids) do p[i] = c end
	p.leading, p.status, p.secondary, p.strong, p.title_elide, p.secondary_elide, p.state, p.state_fg = nil, nil, nil, nil, nil, nil, nil, nil
	return ui.button(p)
end

-- under: the section's own label (a project group). The row repeats neither it nor the machine
-- its section already names.
local function row(s, p, under)
	local desc, tone, icon = mark(s)
	local g = p.group_of[s.project or 0]
	local active = s.id == p.selected
	if active then p.active_project = s.project end
	local sid = s.pi_session_id or ""
	local host = p.machine_name[s.machine or 0]
	local activity = p.page_activity[tostring(s.id)]
	local place = activity or (g and g.label or "Chats")
	if host then place = host .. " · " .. place end
	local full = place
	if under and not activity and under == (g and g.label or "Chats") then place = nil end
	if p.offline[s.machine] then
		full = full .. (desc and " · " .. desc or "")
		place, desc, tone, icon = place and full or desc, "Offline", "offline", k.status_icon("offline")
	end
	local parts = {}
	for _, x in ipairs({s.hidden and "Hidden" or false, place or false,
		(s.comments or 0) > 0 and s.comments .. (s.comments == 1 and " comment" or " comments") or false}) do
		if x then parts[#parts + 1] = x end
	end
	local rest = #parts > 0 and table.concat(parts, " · ") or nil
	local action = deck.act("focus_session", {session = s.id, reopen = true})
	local menu = ui.intent("row_menu", {session = s.id})
	local tip = p.tips["session:" .. s.id] or (title(s) .. " · " .. (desc and desc .. " · " or "") .. (s.hidden and "Hidden · " or "") .. full)
	local glyph = k.session_icon(s, g and g.key == "chats")
	local ink = glyph == "chat" and "purple" or BRAND[s.harness] or BRAND[s.agent]
	local alert = not p.offline[s.machine] and (waiting(s) or s.question)
	-- A little amber ! above the agent, inside the usual icon slot. Keep the
	-- separate status mark: it distinguishes a question from a blocking wait.
	local head = alert and ui.column{key = "attention", w = 14, align = "center", gap = p.dense and 1 or 2,
		ui.spacer{key = "stroke", w = p.dense and 3 or 5, h = p.dense and 4 or 11, bg = "waiting", radius = "radius.sm"},
		ui.spacer{key = "dot", w = p.dense and 2 or 4, h = p.dense and 2 or 4, bg = "waiting", radius = "radius.sm"},
		ui.icon{key = "agent", name = glyph, fg = ink}} or nil
	local button = session_button{key = "session:" .. s.id, label = title(s), secondary = not p.dense and rest or nil, strong = active or s.unseen,
		state = not p.dense and desc or nil, state_fg = tone, fg = ink,
		title_elide = "end", secondary_elide = "end", icon = not alert and glyph or nil, leading = head, selected = active,
		on_press = p.phone and ui.intent("action", {act = action}) or action,
		on_select = (s.active_tab or 0) ~= 0 and ui.intent("peek", {tab = s.active_tab, title = title(s)}) or nil,
		on_context = menu, status = icon and ui.icon{key = "status", name = icon, fg = tone} or nil}
	button[#button + 1] = ui.tooltip{key = "info", tip}
	local result = ui.row{key = "row:" .. s.id, radius = "radius.md", align = "center", button,
		-- ⋯ on every row (right-click opens the same menu); on desktop quiet, out of the arrow order and
		-- shown on hover, focus or selection (reveal), like the ⓘ; the ★ says a state, so it stays.
		k.icon_button{key = "actions", icon = "more", label = "Actions for " .. title(s), on_press = menu,
			dense = not p.phone or nil, focus_order = not p.phone and -1 or nil, fg = not p.phone and "text_secondary" or nil, reveal = not p.phone and "hover" or nil},
		not p.phone and local_record(s, p) and k.icon_button{key = "info:" .. s.id, focus_order = -1, dense = true, icon = "info", fg = "text_secondary", label = "Session info: copy it, or send it to " .. p.agent,
			reveal = "hover", on_press = ui.intent("info", {act = session_info(s), seq = p.reply.seq or 0})} or false,
		not p.phone and s.pinned and sid ~= "" and k.button{key = "pin:" .. s.id, focus_order = -1, label = "★", intent = "quiet", pad = 4, fg = "text_secondary",
			on_press = deck.act("set_pinned", {pi_session_id = sid, pinned = false}), ui.tooltip{key = "tip", "Unpin"}} or false}
	p.session_rows[result] = true
	if waiting(s) then p.waiting_rows[result] = true end
	p.actions[result] = ui.intent("action", {act = action})
	return result
end

-- What needs the user, as the Needs you view and the attention sort rank it (set_sort's
-- attention: needs you, then finished and not seen, then working, then the rest).
local TIERS = {{key = "needs", label = "Needs you"}, {key = "finished", label = "Finished"}, {key = "working", label = "Working"}, {key = "idle", label = "Idle"}}
local function tier(s)
	if waiting(s) or s.error or s.question and not working(s) then return 1 end
	if s.unseen then return 2 end
	if working(s) then return 3 end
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
		if p.number and p.number < 6 and p.session_rows[r] then
			p.number = p.number + 1
			r[1].shortcut = "opt+cmd+" .. p.number
		end
	end
	local menu = group and group.project and not group.remote and ui.intent("project_menu", {project = group.project}) or nil
	return ui.column{key = key, w = "100%", gap = 1,
		ui.row{key = "heading", align = "center",
			k.button{key = "fold", intent = "quiet", justify = "start", hide_label = true, focus_order = -1, icon = closed and "chevron_right" or "chevron_down", label = label,
				dense = true, pad = {0, 8}, gap = 6, fg = "text_secondary", w = "grow",
				ui.text{key = "label", label, elide = "end", w = "grow", size = "caption", weight = "medium", fg = "text_secondary"},
				ui.text{key = "count", group and group.desc or tostring(#rows), size = "caption", fg = "text_secondary", tabular = true},
				on_press = ui.intent("fold", {key = key}), on_context = menu},
			menu and k.icon_button{key = "project_more", focus_order = -1, label = "Project actions", icon = "more", dense = true, on_press = menu,
				reveal = not p.phone and "hover" or nil} or false},
		table.unpack(visible)}
end

-- Flat by recency unless grouped by project. The machine view keeps its
-- cross-machine shortcuts above the individual computers' project trees.
local function groups(p, list, kids)
	local by, order = {}, {}
	for _, s in ipairs(p.grouped and p.sort == "recent" and list or sorted(list, p.sort)) do
		local g = p.group_of[s.project or 0] or {key = "chats", label = "Chats"}
		if not p.grouped then
			g = g.dock and {key = "docks", label = "Dry Docks"} or {key = "recent", label = p.sort ~= "recent" and SORT_LABEL[p.sort] or "Active"}
		end
		if not by[g.key] then
			by[g.key] = {g = g, rows = {}}
			order[#order + 1] = g.key
		end
		local rows = by[g.key].rows
		rows[#rows + 1] = row(s, p, p.grouped and g.label or nil)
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

-- Desktop project browsing and history live in the Projects popup. The
-- phone's separate Machines sheet keeps its touch launch controls.
local function machine_projects(p, st, m, kids)
	if p.filtered then return end
	local projects, online = p.by_machine[m.no] or {}, m.status == "online"
	if online and not p.has_projects[m.no] and m.hub_add_project then
		local denied = p.allowed.add_project == false
		kids[#kids + 1] = ui.button{key = "add_folder", icon = "plus", label = "Add folder on " .. m.name .. "…" .. (denied and p.note or ""),
			h = 30, fg = "hi", disabled = denied, on_press = not denied and ui.intent("machine_do", {key = "folder", no = m.no}) or nil}
	end
	if not p.phone then return end
	local key, rows = "projects:" .. m.no, {}
	local visible = {}
	for _, pr in ipairs(projects) do if k.project_listed(pr, p.show_hidden) then visible[#visible + 1] = pr end end
	local first, last = page_range(st, key, rows, #visible, 24)
	for i = first, last do
		local pr = visible[i]
		local id, selected = pr.id, pr.id == p.selected_project
		local menu = m.no == 0 and ui.intent("project_menu", {project = id}) or nil
		rows[#rows + 1] = ui.row{key = "project_row:" .. id,
			ui.button{key = "machine_project:" .. id, icon = "folder", label = p.group_of[id].label, hide_label = true, min_h = 30, w = "grow",
				ui.text{key = "label", p.group_of[id].label, elide = "middle", w = "grow"},
				selected = selected and id ~= p.active_project, disabled = not online or pr.missing, on_context = menu, on_press = deck.act("select_project", {project_id = id})},
			menu and k.icon_button{key = "project_more", label = "Project actions", icon = "more", dense = true, on_press = menu} or false,
			-- Another machine's project has no menu here: a stable + on its own row starts a session there.
			-- This Mac's projects start one from their … menu, the New… button or the palette.
			m.no ~= 0 and k.icon_button{key = "new:" .. id, label = "New session", icon = "plus", dense = true,
				disabled = not online or pr.missing or p.allowed.new_chat == false, on_press = ui.intent("new", {project = id, revision = pr.launch_revision})} or false}
		if selected then
			local n, history = 0, "history:" .. id
			for _, x in ipairs(p.history) do if x.project_id == id and not p.open_ids[x.resume_id or x.id] and not x.gone and (not x.hidden or p.show_hidden) then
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
			-- One line: the machine's name, then its link's status in quiet text.
			ui.button{key = "machine_fold", focus_order = -1, w = "grow", h = 32, pad = {0, 6}, gap = 6, radius = "radius.md",
				on_press = ui.intent("fold", {key = key}), on_context = menu,
				ui.icon{key = "fold", name = closed and "chevron_right" or "chevron_down", fg = "text_secondary"},
				ui.icon{key = "dot", name = "mark_idle", tone = tone},
				ui.row{key = "copy", gap = 6, w = "grow", align = "center", clip = true,
					ui.text{key = "name", m.name, weight = "medium", clip = true, elide = "end"},
					ui.text{key = "status", status .. (closed and " · " .. count.open .. " open" or ""), size = "caption", fg = "text_secondary", w = "grow", clip = true, elide = "end"}},
				ui.tooltip{key = "reason", tip}},
			command and k.button{key = "action", label = action, dense = true, pad = {0, 8},
				disabled = blocked, on_press = not blocked and ui.intent("machine_do", {act = deck.act(command, {no = no, cancel = action == "Cancel" or nil})}) or nil,
				blocked and ui.tooltip{key = "note", action .. p.note} or false} or false,
			k.icon_button{key = "machine_more", label = "Machine actions", icon = "more", dense = true, fg = "text_secondary", on_press = menu,
				reveal = not p.phone and "hover" or nil}},
		blocked and ui.text{key = "local_only", "at your Mac · " .. p.host, tone = "muted", wrap = true} or false,
		why ~= "" and (not online or facts.update == "command_only") and ui.text{key = "problem", why, wrap = true, max_h = 36, clip = true, size = "caption", fg = "text_secondary", pad = {0, 8}} or false,
		p.phone and online and count.open > 0 and ui.text{key = "counts", "Needs you " .. count.needs .. " · Working " .. count.working,
			pad = {0, 8}, tone = "secondary", clip = true} or false}
	if closed then
		for _, s in ipairs(sessions) do if waiting(s) then
			local r = row(s, p)
			kids[#kids + 1], p.first = r, p.first or p.actions[r]
		end end
	else
		groups(p, sessions, kids)
		if not st.collapsed and not p.drawer then machine_projects(p, st, m, kids) end
	end
	return ui.column(kids)
end

local function list(p, st)
	p.actions, p.open_ids = {}, {}
	for _, s in ipairs(p.open) do if (s.pi_session_id or "") ~= "" then p.open_ids[s.pi_session_id] = true end end
	p.filtered = p.running or p.waiting or p.pinned or (p.query or st.query):find("%S")
	local shown = shown(p, p.query or st.query, st.collapsed)
	p.dense, p.folded, p.grouped = st.dense, st.folded or {}, st.grouped or #p.machines > 0
	p.waiting_rows, p.session_rows = {}, {}
	p.number = not st.collapsed and not p.phone and 0 or nil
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
	local pins, pinned, recent, placed = {}, {}, {}, {}
	for _, s in ipairs(sorted(shown, "recent")) do
		if s.pinned then pins[#pins + 1], placed[s.id] = s, true
		elseif #p.machines > 0 and (s.shown_at or 0) > 0 and s.id ~= p.current and #recent < 5 then
			recent[#recent + 1], placed[s.id] = row(s, p), true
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
		if not placed[s.id] and m == 0 then
			here[#here + 1] = s
		elseif not placed[s.id] then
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
			if p.phone then
				if tier(s) == 1 then c.needs = c.needs + 1 end
				if working(s) then c.working = c.working + 1 end
			end
		end end
		if not (p.filtered or p.drawer) or #here > 0 then kids[#kids + 1] = machine_section(p, st, {no = 0, name = p.host, label = "this Mac", status = "online"}, here) end
		for _, m in ipairs(p.machines) do
			if not (p.filtered or p.drawer) or away[m.no] then kids[#kids + 1] = machine_section(p, st, m, away[m.no] or {}) end
		end
	end
	return kids, #shown
end

-- Search the same history as Projects and Chats. Page after filtering so even a
-- broad search cannot put thousands of rows into a single tree.
local function library(p, st, query, kids)
	if p.running or p.waiting or (not p.pinned and not query:find("%S")) then return 0 end
	local count, searching = 0, query:find("%S") ~= nil
	for _, source in ipairs({p.projects, p.history, p.chats}) do
		local rows, projects, matches_in_group = {}, source == p.projects, {}
		local label = projects and "Projects" or source == p.chats and "Saved chats" or "Saved sessions"
		for _, x in ipairs(source) do
			local g = p.group_of[x.project_id or x.id]
			local name = projects and g and g.label or title(x)
			local listed = projects and k.project_listed(x, p.show_hidden, searching) or not projects and not x.missing and not x.gone
				and not p.open_ids[x.resume_id or x.id] and (p.show_hidden or not x.hidden)
			if listed and (not p.pinned or x.pinned)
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

-- The session filters, behind one control that names what is shown (All, Needs you, Working,
-- Waiting, Pinned; "Working +1" for two). Beside the search field, so the list starts sooner.
local function filter_control(p, st)
	local menu = {key = "filter_menu", label = "Session filters", w = 200, on_toggle = ui.intent("filters")}
	local active = {}
	local function option(id, label, on)
		if on and id ~= "all" then active[#active + 1] = label end
		if st.filters then
			menu[#menu + 1] = k.menu_item{key = "view:" .. id, label = label, selected = on, icon = on and "check" or nil,
				on_press = ui.intent("view", {id = id, on = not on})}
		end
	end
	option("all", "All", not p.running and not p.waiting and not p.pinned and p.view ~= "attention")
	option("attention", "Needs you", p.view == "attention")
	option("working", "Working", p.running)
	option("waiting", "Waiting", p.waiting)
	option("pinned", "Pinned", p.pinned)
	local label = active[1] or "All"
	if #active > 1 then label = label .. " +" .. (#active - 1) end
	return ui.row{key = "filters", align = "center",
		k.button{key = "filters_more", focus_order = -1, label = "Filter: " .. label, hide_label = true, intent = "quiet", dense = true,
			pad = {4, 6}, gap = 4, selected = #active > 0 or st.filters, fg = #active > 0 and "text" or "text_secondary", on_press = ui.intent("filters"),
			ui.icon{key = "glyph", name = "sliders"},
			p.wide and ui.text{key = "filter_label", label} or false,
			ui.tooltip{key = "tip", "Filter: " .. label}},
		st.filters and k.menu(menu) or false}
end

local function view_bar(p, st)
	local heading = "Sessions"
	return ui.column{key = "view_bar",
		ui.row{key = "header", h = 28, pad = {0, 8}, gap = 2, align = "center",
			k.button{key = "collapse", focus_order = -1, label = heading, hide_label = true, w = "grow", intent = "quiet", dense = true, pad = {0, 4}, gap = 6, justify = "start",
				fg = "text_secondary", on_press = ui.intent("toggle"),
				ui.icon{key = "fold", name = st.collapsed and "chevron_right" or "chevron_down"},
				ui.text{key = "label", heading, size = "caption", weight = "medium", w = "grow"}},
			k.icon_button{key = "sort", focus_order = -1, icon = "sort", dense = true, fg = "text_secondary", label = "Sort: " .. (SORT_LABEL[p.sort] or "Recent"), on_press = ui.intent("sort")},
			k.icon_button{key = "show_hidden", focus_order = -1, icon = p.show_hidden and "eye" or "eye_off", dense = true, selected = p.show_hidden, fg = "text_secondary",
				on_press = deck.act("set_filter", {show_hidden = not p.show_hidden}), label = p.show_hidden and "Hide hidden sessions" or "Show hidden"},
			k.icon_button{key = "more", focus_order = -1, label = "More actions for current session", icon = "more", dense = true, fg = "text_secondary", disabled = p.current == 0, on_press = ui.intent("row_menu", {session = p.current})}},
	}
end

local function sort_menu(p, st)
	if not st.sorting then return false end
	local items = {}
	for i, by in ipairs(SORTS) do
		items[i] = k.menu_item{key = by, label = SORT_LABEL[by], selected = p.sort == by, icon = p.sort == by and "check" or nil,
			on_press = ui.intent("sort", {by = by})}
	end
	if #p.machines == 0 then
		items[#items + 1] = k.menu_item{key = "group", label = "Group by project", icon = st.grouped and "check" or nil, on_press = ui.intent("group")}
	end
	items[#items + 1] = k.menu_item{key = "density", label = "Compact rows", icon = st.dense and "check" or nil, on_press = ui.intent("density")}
	return k.menu{key = "sort_menu", label = "Sort sessions", w = 190, on_toggle = ui.intent("sort"), table.unpack(items)}
end

local function machine_menu(p, st)
	if not st.machine or not p.enabled then return false end
	local items = {}
	local function item(key, label, act, disabled)
		local command = act and act.action or ({folder = "add_project", page = "machine_open_page", rename = "machine_rename"})[key]
		local blocked = p.allowed[key == "add" and "machine_add" or command] == false
		items[#items + 1] = k.menu_item{key = key, label = blocked and label .. p.note or label, disabled = disabled or blocked,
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
	return k.menu{key = "machine_menu", label = "Machine actions", w = 300, on_toggle = ui.intent("machine"), table.unpack(items)}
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
	return k.dialog{key = ask.key, label = title, w = 420, on_toggle = ui.intent("machine_cancel"),
		k.field{key = key, label = hint, value = ask.value, error = ask.error, on_change = ui.intent("machine_edit"), on_submit = ui.intent("machine_submit")},
		k.toolbar{key = "actions", label = "Machine actions", justify = "end",
			k.button{key = "cancel", label = "Cancel", on_press = ui.intent("machine_cancel")},
			k.button{key = "submit", label = ({folder = "Add folder", page = "Open page", rename = "Rename machine"})[ask.key], intent = "primary",
				disabled = (ask.value or "") == "", on_press = ui.intent("machine_submit")}}}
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
	local moves = #tabs
	local targets = g and g.targets or {}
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
	local path = {project_id = s.project, pi_session_id = sid}
	local menu = {key = "row_menu", label = title(s), w = #tabs > moves and 390 or 260, on_toggle = ui.intent("row_menu"),
		ui.kit.menu_item{key = "peek", label = "Peek", desc = (s.active_tab or 0) == 0 and "No active tab" or "Space", disabled = (s.active_tab or 0) == 0,
			on_press = ui.intent("peek", {tab = s.active_tab, title = title(s)})},
		ui.kit.menu_item{key = "focus", label = "Focus", on_press = ui.intent("row_do", {op = "focus", session = s.id})},
		ui.separator{key = "before_pin"},
		ui.kit.menu_item{key = "pin", label = s.pinned and "Unpin" or "Pin", disabled = sid == "", desc = sid == "" and "Not saved" or nil,
			on_press = ui.intent("row_do", {op = "pin", sid = sid, on = not s.pinned})},
		(s.machine or 0) == 0 and sid ~= "" and (s.agent == "claude" or s.pi_rename) and ui.kit.menu_item{key = "rename", label = "Rename…",
			on_press = ui.intent("rename_session", {sid = sid, pi = s.pi_rename, title = title(s)})} or false,
		known and ui.separator{key = "before_info"} or false,
		known and ui.kit.menu_item{key = "info", label = "Session info", on_press = ui.intent("info", {act = session_info(s), seq = p.reply.seq or 0})} or false,
		file and item("reveal", "Reveal in Finder", deck.act("reveal", path)) or false,
		file and item("copy_path", "Copy path", deck.act("copy_path", path)) or false,
		known and ui.separator{key = "before_hide"} or false,
		ui.kit.menu_item{key = "hide", label = s.hidden and "Show" or "Hide", disabled = sid == "", desc = sid == "" and "Not saved" or nil,
			on_press = ui.intent("row_do", {op = "hide", sid = sid, on = not s.hidden})},
		ui.kit.menu_item{key = "unread", label = s.unseen and "Mark as read" or "Mark as unread", desc = (s.active_tab or 0) == 0 and "No active tab" or nil, disabled = (s.active_tab or 0) == 0,
			on_press = ui.intent("row_do", {op = "unread", seen = s.unseen, sid = s.unseen and sid ~= "" and sid or nil,
				tab = (not s.unseen or sid == "") and s.active_tab or nil})},
		ui.separator{key = "before_close"},
		ui.kit.menu_item{key = "restart", label = "Restart session", on_press = ui.intent("row_do", {op = "restart", session = s.id})},
		ui.kit.menu_item{key = "close", label = "Close session", intent = "danger", on_press = ui.intent("row_do", {op = "close", session = s.id})},
	}
	-- Keep moves by Pin and handoff with the selected conversation.
	if #tabs > moves then table.insert(tabs, moves + 1, ui.separator{key = "before_tabs"}) end
	for i, tab in ipairs(tabs) do table.insert(menu, 4 + i, tab) end
	return ui.kit.menu(menu)
end

local function session_dialog(p, st)
	if st.peek then
		return k.dialog{key = "peek_dialog", label = st.peek.title, w = 680, on_toggle = ui.intent("peek"),
			ui.surface{key = "mirror", kind = "terminal", view = "tab:" .. st.peek.tab, mirror = true, h = 340},
			ui.button{key = "done", label = "Done", on_press = ui.intent("peek")}}
	elseif st.renaming then
		return k.dialog{key = "rename_session", label = "Rename session", w = 410, on_toggle = ui.intent("rename_session"),
			k.field{key = "name", label = "Session name", value = st.renaming.title, on_change = ui.intent("session_name"), on_submit = ui.intent("save_session")},
			k.toolbar{key = "actions", label = "Rename session", justify = "end",
				k.button{key = "cancel", label = "Cancel", on_press = ui.intent("rename_session")},
				k.button{key = "save", label = "Save", intent = "primary", on_press = ui.intent("save_session")}}}
	elseif st.info and p.allowed.session_info ~= false then
		local info, data = st.info, p.reply.data
		local received = p.reply.command == "session_info" and p.reply.seq > info.seq and data and data.id == info.act.args.pi_session_id
		return k.dialog{key = "session_info", label = "Session info", w = 560, on_toggle = ui.intent("info"),
			ui.text{key = "facts", received and data.text or p.reply.error or "Loading…", wrap = true},
			received and k.toolbar{key = "actions", label = "Session actions",
				k.button{key = "copy_info", label = "Copy session info", on_press = ui.intent("info", {to = "clipboard"})},
				k.button{key = "send", label = "Send to " .. p.agent, on_press = ui.intent("info", {to = "agent"})}} or false}
	end
	return false
end

local function props(v, card)
	local ws, ss = v.workspaces or {}, v.sessions or {}
	local reply = (v.window or {}).last_result or {}
	local group_of, machine_name, by_machine, has_projects = {}, {}, {}, {}
	local machines = ws.machines_enabled ~= false and ws.machines or {}
	if #machines > 0 then machine_name[0] = "this Mac" end
	for _, m in ipairs(machines) do machine_name[m.no] = m.name end
	local project
	if card then
		for _, s in ipairs(ss.open or {}) do if s.id == card then project = s.project; break end end
	end
	for _, pr in ipairs(ws.items or {}) do
		if not card or pr.id == project then
			if not card and pr.group ~= "chats" then
				local no = pr.machine or 0
				has_projects[no] = true
				if v.client.profile == "compact" then
					by_machine[no] = by_machine[no] or {}
					table.insert(by_machine[no], pr)
				end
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
	local p = {allowed = ws.allowed or {}, note = " · at your Mac · " .. (ws.host or "Deckhand host"),
		reply = reply.command == "session_info" and reply or {}, agent = ss.agent_name or "Atlas",
		open = ss.open or {}, group_of = group_of}
	if card then return p end
	-- The core projects global-page selection here, so focus changes alone never invalidate this list.
	p.host = ws.host and ws.host ~= "" and ws.host or "This Mac"
	p.enabled, p.by_machine, p.selected_project = ws.machines_enabled == true or #machines > 0, by_machine, ws.selected
	p.has_projects = has_projects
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
	if st.menu == nil then
		popup = row_menu(props(v, card), card)
	elseif st.peek or st.renaming or st.info then
		popup = session_dialog(st.info and props(v, card), st)
	end
	if not popup then return ui.row{key = "closed", hidden = true} end
	return ui.column{key = "card_menu", popup}
end

local function navigator(v, st, phone, drawer)
	local p = props(v)
	p.phone, p.drawer = phone, drawer
	p.short = v.client.height_class == "short"
	p.wide = v.client.width_class == "wide" and ((v.desk or {}).left_width or 300) >= 270
	if phone and not drawer then p.view = "projects" end
	local kids, n = list(p, st)
	local query = p.query or st.query
	if not st.collapsed and not drawer then n = n + library(p, st, query, kids) end
	local open = not st.collapsed
	if open and not drawer and not p.filtered and p.view ~= "attention" then
		local blocked = p.allowed.machine_add == false
		kids[#kids + 1] = ui.button{key = "add_machine", icon = "plus", label = "Add a machine…", tone = "muted", h = 32, w = "grow",
			disabled = blocked, on_press = not blocked and ui.intent("action", {act = deck.act("set_focus", {widget = p.enabled and "settings:machine_add" or "settings:machines"})}) or nil,
			ui.tooltip{key = "tip", blocked and "Add a machine…" .. p.note or "Add a machine you reach with ssh: user@host or an SSH alias"}}
		if blocked then kids[#kids + 1] = ui.text{key = "machine_note", "at your Mac · " .. p.host, tone = "muted", wrap = true} end
	end
	local empty = open and n == 0 and p.filtered and k.feedback{key = "no_match", kind = "no_matches", label = "No matching sessions",
		action = k.button{key = "clear", label = "Clear filters", on_press = ui.intent("reset")}} or false
	if open and (not phone or drawer) then kids[#kids + 1] = ui.use("deckhand.folders", {key = "recent_folders"}) end
	local rows = (open or n > 0) and ui.column{key = "sessions", w = "100%", gap = 4, table.unpack(kids)} or false
	return (drawer and ui.column or ui.focus_group){key = "sidebar", nav = "vertical", grow = not drawer and 1 or nil, w = "100%", role = "navigation",
		st.collapsed and ui.use("deckhand.bridge", {key = "session_keys"}) or false,
		not drawer and open and ui.row{key = "search", pad = {2, 8, 4, 8}, gap = 4, align = "center",
			ui.field{key = "filter", icon = "search", w = "grow", min_w = 64, h = 28, value = query, label = "Find projects and sessions", placeholder = p.wide and "Find sessions and projects" or "Find",
				bg = "bg_field", border = "line_strong", radius = "radius.md", on_change = ui.intent("query"), on_submit = p.first, on_toggle = ui.intent("clear_filter")},
			filter_control(p, st)} or false,
		not drawer and view_bar(p, st) or false,
		sort_menu(p, st), machine_menu(p, st), machine_prompt(p, st),
		row_menu(p, st.menu), session_dialog(p, st),
		(not phone or drawer) and st.launch and ui.use("deckhand.picker", {key = st.launch}) or false,
		open and st.project_menu and ui.use("deckhand.picker", {key = "project:" .. st.project_menu .. ":" .. st.serial}) or false,
		drawer and rows or ui.scroll{key = "session_scroll", grow = 1, min_h = 48, w = "100%", clip = true, pad = {0, 8}, rows, empty},
		not phone and ui.column{key = "footer_boundary", pad = {2, 0}, ui.separator{key = "footer_line"}} or false,
		drawer and empty or false,
	}
end

return ui.component{
	id = "deckhand.sidebar",
	slot = "workspace.navigator",
	state = {schema = 1, defaults = {collapsed = false, query = ""}, persist = {"collapsed", "local_fold"}, retain = {"folded", "launch", "serial"}},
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
				st.machines and k.dialog{key = "machine_tree", label = "Machines", w = "grow", h = 510,
					on_toggle = ui.intent("machines"), navigator(v, st, true)} or false,
				st.launch and ui.use("deckhand.picker", {key = st.launch}) or false}
		end
		local card = tonumber(ctx.placement:match("^card:(%d+):"))
		if card then return card_menu(v, st, card) end
		return navigator(v, st, true, true)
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
		filters = function(st) st.filters = not st.filters end,
		reset = function(st)
			st.query, st.pages = "", nil
			deck.actions.dispatch(deck.act("set_filter", {text = "", running = false, waiting = false, pinned = false}))
		end,
		view = function(st, a)
			st.filters, st.pages = false, nil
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
		machine_edit = function(st, a) st.machine_prompt.value, st.machine_prompt.error = a.value, nil end,
		machine_submit = function(st, a)
			local ask = st.machine_prompt
			local value = a.value or ask.value or ""
			if value == "" then return end
			if ask.key == "page" then
				local digits, path = value:match("^:?(%d+)(.*)$")
				local port = tonumber(digits)
				if not port or port < 1 or port > 65535 or (path ~= "" and not path:match("^[/?#]")) then
					ask.error = "Enter a port from 1 to 65535, optionally followed by a path."
					return
				end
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
		session_name = function(st, a) st.renaming.title = a.value end,
		save_session = function(st, a)
			local name = a.value or st.renaming.title
			deck.actions.dispatch(st.renaming.pi and deck.act("pi_rename", {pi_session_id = st.renaming.sid, name = name})
				or deck.act("claude_rename", {claude_session_id = st.renaming.sid, title = name}))
			st.renaming = nil
		end,
		row_do = function(st, a)
			st.menu = 0
			if a.op == "focus" or a.op == "close" then st.machines = false end
			local op = ROW_OPS[a.op]
			if op then deck.actions.dispatch(op(a)) end
		end,
	},
}
