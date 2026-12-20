-- deckhand.compact_home: Compact 4-tab home shell (Now | Spaces | Atlas | Jobs) for mobile/compact
-- profile when no active session canvas owns the screen. Driven by core-computed attention tiers,
-- workspaces, Dry Docks, Atlas Unified Inbox & OptMem memory, usage, and scheduled jobs.
local k = ui.kit

local function N(ctor, props, ...)
	for i = 1, select("#", ...) do
		local c = select(i, ...)
		if c then props[#props + 1] = c end
	end
	return ctor(props)
end

local HARNESS_NAME = {
	pi = "pi",
	claude = "Claude Code",
	codex = "Codex",
	agy = "Antigravity",
	copilot = "Copilot",
	shell = "Shell",
}

local BRAND = {
	pi = "running",
	claude = "warm",
	codex = "green",
	agy = "question",
	copilot = "purple",
	shell = "text_secondary",
}

local NAV_TABS = {
	{id = "now", label = "Now", icon = "grid"},
	{id = "spaces", label = "Spaces", icon = "layers"},
	{id = "atlas", label = "Atlas", icon = "atlas"},
	{id = "jobs", label = "Jobs", icon = "clock"},
}

local NOW_FILTERS = {
	{"all", "All"},
	{"needs_you", "Needs you"},
	{"working", "Working"},
	{"done", "Finished"},
}

local SPACE_TABS = {
	{"projects", "Projects"},
	{"chats", "Chats"},
	{"docks", "Dry Docks"},
}

local NEW_MODES = {
	{"project", "Project session"},
	{"chat", "Chat"},
	{"dock", "Dry Dock session"},
}

local PAGE_NOW = 20
local PAGE_PROJECTS = 15
local PAGE_PROJECT_SESSIONS = 8
local PAGE_CHATS = 20
local PAGE_DOCKS = 10
local PAGE_DOCK_SESSIONS = 8
local PAGE_INBOX = 20
local PAGE_MEMORY_SCOPES = 12
local PAGE_MEMORY_ENTRIES = 24
local PAGE_JOBS = 20
local PAGE_PICKER = 12
local PAGE_RECIPES = 10
local PAGE_MACHINES = 12

local function non_empty(s, fallback)
	if type(s) == "string" and s:find("%S") then return s end
	return fallback
end

local function session_title(s)
	return non_empty(s.title, "Untitled session")
end

local function session_harness(s)
	local h = s.harness or s.agent or "pi"
	return HARNESS_NAME[h] or h
end

local function session_tier(s)
	if s.attention_tier == "needs_you" or s.attention_tier == "working" or s.attention_tier == "done" then
		return s.attention_tier
	end
	if s.waiting or s.error or (s.question and not s.working) then return "needs_you" end
	if s.working then return "working" end
	return "done"
end

local function format_tokens(n)
	n = tonumber(n) or 0
	if n >= 1000000 then return string.format("%.1fM", n / 1000000) end
	if n >= 1000 then return string.format("%.1fk", n / 1000) end
	return tostring(math.floor(n))
end

local function format_duration(sec)
	sec = math.floor(tonumber(sec) or 0)
	if sec < 60 then return sec .. "s" end
	if sec < 3600 then return math.floor(sec / 60) .. "m " .. (sec % 60) .. "s" end
	return math.floor(sec / 3600) .. "h " .. math.floor((sec % 3600) / 60) .. "m"
end

local function tilde_path(path)
	if type(path) ~= "string" or path == "" then return "~/Deckhand/chats" end
	return (path:gsub("^/Users/[^/]+/", "~/"))
end

-- Bound rendered list slices so even 1,600+ projects/history/jobs stay well below MAX_NODES_PER_COMPONENT.
local function paginate(total, st, section_key, size)
	local pages = math.max(1, math.ceil(total / size))
	local cur = (st.pages or {})[section_key] or 1
	local at = math.min(math.max(1, cur), pages)
	local lo = (at - 1) * size + 1
	local hi = math.min(total, at * size)
	local controls = pages > 1 and ui.row{
		key = "pager:" .. section_key,
		w = "grow",
		gap = 8,
		align = "center",
		k.button{
			key = "prev:" .. section_key,
			label = "Previous",
			dense = true,
			disabled = at <= 1,
			on_press = at > 1 and ui.intent("page", {section = section_key, index = at - 1}) or nil,
		},
		ui.text{key = "at:" .. section_key, at .. " / " .. pages, size = "caption", fg = "text_secondary", tabular = true, justify = "center", w = "grow"},
		k.button{
			key = "next:" .. section_key,
			label = "Next",
			dense = true,
			disabled = at >= pages,
			on_press = at < pages and ui.intent("page", {section = section_key, index = at + 1}) or nil,
		},
	} or false
	return lo, hi, controls
end

-- Equal-width segmented switcher suited to 390 px viewports with zero horizontal overflow.
local function segmented(key, label, value, options, action, opts)
	opts = opts or {}
	local active_bg = opts.active_bg or "bg_overlay"
	local active_border = opts.active_border or "accent/45"
	local active_fg = opts.active_fg or "text"
	local bg = opts.bg or "bg_field"
	local border = opts.border or "border"
	local kids = {}
	for _, o in ipairs(options) do
		local id, text, act = o[1], o[2], o.action
		local on = id == value
		kids[#kids + 1] = ui.button{
			key = "seg:" .. tostring(id),
			label = text,
			selected = on,
			active = on,
			w = "grow",
			min_h = 34,
			pad = {4, 6},
			justify = "center",
			radius = "radius.sm",
			bg = on and active_bg or nil,
			border = on and active_border or nil,
			fg = on and active_fg or "text_secondary",
			weight = on and "semibold" or "medium",
			on_press = act or (not on and action(id)) or nil,
		}
	end
	return ui.row{
		key = key,
		w = "grow",
		gap = 2,
		pad = 3,
		bg = bg,
		border = border,
		radius = "radius.md",
		align = "center",
		wrap = opts.wrap == true,
		role = "tablist",
		label = label,
		table.unpack(kids),
	}
end

local function connection_pill(p)
	return ui.button{
		key = "connection",
		label = "Mac online · " .. p.host,
		hide_label = true,
		min_h = 32,
		pad = {4, 10},
		gap = 6,
		radius = "radius.xl",
		bg = "bg_elevated",
		border = "border",
		on_press = ui.intent("open_sheet", {sheet = "connection"}),
		ui.row{key = "dot", w = 7, h = 7, bg = "done", radius = "radius.sm"},
		ui.text{key = "text", "Mac online · " .. p.host, size = "caption", fg = "text_secondary", clip = true, elide = "end", max_w = 160},
	}
end

local function section_heading(key, icon_name, color, title, count)
	return ui.row{
		key = key,
		w = "grow",
		gap = 6,
		align = "center",
		pad = {4, 2, 0, 2},
		ui.icon{key = "icon", name = icon_name, fg = color},
		ui.text{key = "title", title, size = "title", weight = "semibold", w = "grow"},
		ui.badge{key = "count", tostring(count), fg = color, bg = color .. "/16"},
	}
end

local function empty_panel(key, text, icon_name, color)
	return ui.row{
		key = key,
		w = "grow",
		gap = 8,
		pad = 12,
		align = "center",
		bg = "bg_panel",
		border = "border",
		radius = "radius.lg",
		ui.icon{key = "icon", name = icon_name or "mark_done", fg = color or "done"},
		ui.text{key = "text", text, fg = "text_secondary", wrap = true, w = "grow"},
	}
end

-- ---- Workspace metadata for a session ----
local function session_space_info(p, s)
	local ws = p.ws_by_id[s.project or 0]
	if ws then
		if ws.kind == "chat" then return "Chat", "chat", "purple" end
		if ws.kind == "dry_dock" then return "Dry Dock · " .. ws.name, "dry_dock", "dock_accent" end
		return ws.display, "project", "text_secondary"
	end
	if s.project == p.chat_id and p.chat_id ~= 0 then return "Chat", "chat", "purple" end
	return "Session", "project", "text_secondary"
end

-- ---- Tab 1: Now ----
local function needs_reason(s)
	if s.error then return "Error", "error" end
	if s.waiting then return "Waiting for you", "waiting" end
	if s.question then return "Question", "question" end
	return "Needs you", "waiting"
end

local function ticket_card(p, s)
	local space_name, space_kind, space_fg = session_space_info(p, s)
	local reason, reason_fg = needs_reason(s)
	local harness = session_harness(s)
	local glyph = k.session_icon(s, space_kind == "chat")
	local ink = space_kind == "chat" and "purple" or BRAND[s.harness or s.agent or "pi"] or "accent"
	local items = p.action_items[s.id] or {}
	local preview = items[1] and non_empty(items[1].title, "Action item") or nil
	if preview and #items > 1 then preview = preview .. " (+" .. (#items - 1) .. ")" end
	return ui.button{
		key = "ticket:" .. s.id,
		label = session_title(s) .. " · " .. reason,
		hide_label = true,
		w = "grow",
		pad = 12,
		bg = "bg_elevated",
		border = reason_fg .. "/45",
		radius = "radius.lg",
		on_press = deck.act("focus_session", {session = s.id, reopen = true}),
		ui.column{
			key = "body",
			w = "grow",
			gap = 6,
			ui.row{
				key = "meta",
				w = "grow",
				gap = 6,
				align = "center",
				ui.icon{key = "glyph", name = glyph, fg = ink},
				ui.text{key = "space", space_name, size = "caption", weight = "medium", fg = space_fg, clip = true, elide = "end"},
				ui.text{key = "harness", "· " .. harness, size = "caption", fg = "text_secondary", w = "grow", clip = true, elide = "end"},
				ui.icon{key = "next", name = "chevron_right", fg = "text_secondary"},
			},
			ui.text{key = "title", session_title(s), weight = "semibold", fg = "text", wrap = true, w = "grow"},
			N(ui.row, {key = "badges", w = "grow", gap = 6, wrap = true, align = "center"},
				ui.badge{key = "reason", reason, fg = reason_fg, bg = reason_fg .. "/16"},
				preview and ui.badge{key = "action_item", preview, icon = "question", fg = "question", bg = "question/16"}),
		},
	}
end

local function session_row(p, s, key_prefix, show_space)
	local space_name, space_kind, space_fg = session_space_info(p, s)
	local harness = session_harness(s)
	local tier = session_tier(s)
	local glyph = k.session_icon(s, space_kind == "chat")
	local ink = space_kind == "chat" and "purple" or BRAND[s.harness or s.agent or "pi"] or "accent"
	local crew = p.crew_count[s.id] or 0
	local status_icon = tier == "working" and "mark_working" or tier == "needs_you" and "mark_waiting" or "mark_done"
	local status_fg = tier == "working" and "running" or tier == "needs_you" and "waiting" or "done"
	local meta_kids = {}
	if show_space ~= false then
		if space_kind == "chat" then
			meta_kids[#meta_kids + 1] = ui.badge{key = "chat_badge", "Chat", fg = "accent", bg = "accent/16"}
		else
			meta_kids[#meta_kids + 1] = ui.text{key = "space", space_name, size = "caption", fg = space_fg, clip = true, elide = "end"}
		end
	end
	meta_kids[#meta_kids + 1] = ui.text{key = "harness", (show_space ~= false and "· " or "") .. harness, size = "caption", fg = "text_secondary", clip = true, elide = "end"}
	if tier == "working" and crew > 0 then
		meta_kids[#meta_kids + 1] = ui.badge{key = "crew", crew .. (crew == 1 and " worker" or " workers"), icon = "users", fg = "running", bg = "running/14"}
	end
	return ui.button{
		key = (key_prefix or "session:") .. s.id,
		label = session_title(s),
		hide_label = true,
		w = "grow",
		min_h = 52,
		pad = {10, 12},
		gap = 10,
		radius = "radius.md",
		on_press = deck.act("focus_session", {session = s.id, reopen = true}),
		ui.icon{key = "glyph", name = glyph, fg = ink},
		ui.column{
			key = "copy",
			w = "grow",
			gap = 3,
			ui.text{key = "title", session_title(s), weight = "medium", fg = "text", clip = true, elide = "end"},
			ui.row{key = "meta", w = "grow", gap = 6, align = "center", wrap = true, table.unpack(meta_kids)},
		},
		ui.icon{key = "state", name = status_icon, fg = status_fg},
		ui.icon{key = "next", name = "chevron_right", fg = "text_secondary"},
	}
end

local function panel_list(key, rows)
	local kids = {key = key, w = "grow", gap = 0, bg = "bg_panel", border = "border", radius = "radius.lg", clip = true}
	for i, r in ipairs(rows) do
		if i > 1 then kids[#kids + 1] = ui.separator{key = "sep:" .. i} end
		kids[#kids + 1] = r
	end
	return ui.column(kids)
end

local function now_tab(p, st)
	local filter = st.now_filter or "all"
	local header = ui.column{
		key = "header",
		w = "grow",
		gap = 10,
		pad = {12, 12, 10, 12},
		bg = "bg",
		ui.row{
			key = "top",
			w = "grow",
			gap = 8,
			align = "center",
			ui.icon{key = "skipper", name = "skipper", w = 22, h = 22},
			ui.text{key = "title", "Now", role = "heading", size = "heading", weight = "semibold"},
			connection_pill(p),
			ui.spacer{key = "gap", grow = 1},
			k.button{key = "new", label = "New", icon = "plus", intent = "primary", on_press = ui.intent("open_new", {mode = "project"})},
		},
		segmented("now_filters", "Filter sessions", filter, NOW_FILTERS, function(v) return ui.intent("now_filter", {id = v}) end),
	}
	local sections = {}
	if filter == "all" or filter == "needs_you" then
		local lo, hi, pager = paginate(#p.needs_you, st, "needs_you", PAGE_NOW)
		local cards = {}
		for i = lo, hi do cards[#cards + 1] = ticket_card(p, p.needs_you[i]) end
		sections[#sections + 1] = N(ui.column, {
			key = "section:needs_you",
			w = "grow",
			gap = 8,
			role = "region",
			label = "Needs you",
		},
			section_heading("head", "bell", "waiting", "Needs you", #p.needs_you),
			#cards > 0 and ui.column{key = "tickets", w = "grow", gap = 8, table.unpack(cards)} or empty_panel("empty", "All caught up."),
			pager)
	end
	if filter == "all" or filter == "working" then
		local lo, hi, pager = paginate(#p.working, st, "working", PAGE_NOW)
		local rows = {}
		for i = lo, hi do rows[#rows + 1] = session_row(p, p.working[i], "working:") end
		sections[#sections + 1] = N(ui.column, {
			key = "section:working",
			w = "grow",
			gap = 8,
			role = "region",
			label = "Working",
		},
			section_heading("head", "mark_working", "running", "Working", #p.working),
			#rows > 0 and panel_list("list", rows) or empty_panel("empty", "No active sessions.", "mark_idle", "text_secondary"),
			pager)
	end
	if filter == "all" or filter == "done" then
		local lo, hi, pager = paginate(#p.done, st, "done", PAGE_NOW)
		local rows = {}
		for i = lo, hi do rows[#rows + 1] = session_row(p, p.done[i], "done:") end
		sections[#sections + 1] = N(ui.column, {
			key = "section:done",
			w = "grow",
			gap = 8,
			role = "region",
			label = "Finished",
		},
			section_heading("head", "mark_done", "done", "Finished", #p.done),
			#rows > 0 and panel_list("list", rows) or empty_panel("empty", "No finished sessions.", "mark_done", "text_secondary"),
			pager)
	end
	return header, ui.column{key = "now_body", w = "grow", gap = 16, pad = 12, table.unpack(sections)}
end

-- ---- Tab 2: Spaces (Projects | Chats | Dry Docks) ----
local function dock_folders(key_prefix, resources)
	local rows = {}
	local limit = math.min(#(resources or {}), 32)
	for i = 1, limit do
		local r = resources[i]
		local live = r.live_write == true or r.method == "worktree" or r.method == "symlink"
		rows[#rows + 1] = ui.row{
			key = key_prefix .. ":" .. i,
			w = "grow",
			gap = 6,
			align = "center",
			wrap = true,
			ui.icon{key = "icon", name = "folder", fg = "dock_accent"},
			ui.text{key = "alias", non_empty(r.alias, "folder"), code = true, fg = "text", w = "grow", clip = true, elide = "end"},
			ui.badge{key = "method", non_empty(r.method, "copy"), fg = "dock_accent", bg = "dock_sel"},
			live and ui.badge{key = "live", "Live", icon = "dot", fg = "dock_accent", bg = "dock_sel"} or false,
		}
	end
	return ui.column{key = key_prefix .. ":list", w = "grow", gap = 6, table.unpack(rows)}
end

local function projects_space(p, st)
	if #p.projects == 0 then
		return ui.column{
			key = "projects_empty",
			w = "grow",
			gap = 10,
			empty_panel("empty", "No projects listed yet.", "folder", "text_secondary"),
			k.button{key = "add_project_btn", label = "Add project…", icon = "plus", intent = "primary", on_press = deck.act("set_focus", {widget = "picker:add_project"})},
		}
	end
	local lo, hi, pager = paginate(#p.projects, st, "projects", PAGE_PROJECTS)
	local groups = {}
	for i = lo, hi do
		local pr = p.projects[i]
		local list = p.open_by_project[pr.id] or {}
		local rows = {}
		local shown = math.min(#list, PAGE_PROJECT_SESSIONS)
		for j = 1, shown do rows[#rows + 1] = session_row(p, list[j], "proj_sess:", false) end
		groups[#groups + 1] = N(ui.column, {
			key = "project:" .. pr.id,
			w = "grow",
			gap = 8,
		},
			ui.row{
				key = "head",
				w = "grow",
				gap = 8,
				align = "center",
				ui.icon{key = "icon", name = pr.repo and "branch" or "folder", fg = "accent"},
				ui.column{
					key = "copy",
					w = "grow",
					gap = 2,
					ui.text{key = "name", pr.display, weight = "semibold", clip = true, elide = "end"},
					pr.branch ~= "" and ui.text{key = "branch", pr.branch, size = "caption", code = true, fg = "text_secondary", clip = true, elide = "end"} or false,
				},
				ui.badge{key = "count", tostring(#list), fg = "text_secondary", bg = "bg_field"},
				k.button{
					key = "add_session:" .. pr.id,
					label = "Session",
					icon = "plus",
					dense = true,
					fg = "accent",
					on_press = ui.intent("open_new", {mode = "project", project = pr.id}),
				},
			},
			#rows > 0 and panel_list("sessions", rows) or empty_panel("empty", "No open sessions.", "mark_idle", "text_secondary"),
			#list > shown and ui.text{key = "more", "+" .. (#list - shown) .. " more open sessions", size = "caption", fg = "text_secondary"})
	end
	if pager then groups[#groups + 1] = pager end
	return ui.column{key = "projects_view", w = "grow", gap = 16, table.unpack(groups)}
end

local function chats_space(p, st)
	local open_lo, open_hi, open_pager = paginate(#p.chat_open, st, "chat_open", PAGE_CHATS)
	local open_rows = {}
	for i = open_lo, open_hi do
		open_rows[#open_rows + 1] = session_row(p, p.chat_open[i], "chat_open:", false)
	end
	local rec_lo, rec_hi, rec_pager = paginate(#p.chat_recent, st, "chat_recent", PAGE_CHATS)
	local recent_rows = {}
	for i = rec_lo, rec_hi do
		local x = p.chat_recent[i]
		local title = non_empty(x.title, "Untitled chat")
		local harness = HARNESS_NAME[x.harness or "pi"] or (x.harness or "pi")
		recent_rows[#recent_rows + 1] = ui.button{
			key = "chat_recent:" .. tostring(x.id),
			label = title,
			hide_label = true,
			w = "grow",
			min_h = 48,
			pad = {8, 12},
			gap = 10,
			radius = "radius.md",
			disabled = x.gone == true,
			on_press = not x.gone and deck.act("open_session", {project_id = x.project_id or p.chat_id, pi_session_id = x.resume_id or x.id}) or nil,
			ui.icon{key = "icon", name = "clock", fg = "text_secondary"},
			ui.column{
				key = "copy",
				w = "grow",
				gap = 2,
				ui.text{key = "title", title, weight = "medium", fg = "text", clip = true, elide = "end"},
				ui.text{key = "meta", harness .. (x.gone and " · Missing" or " · Resume"), size = "caption", fg = "text_secondary", clip = true, elide = "end"},
			},
			ui.text{key = "resume", x.gone and "Missing" or "Resume", size = "caption", fg = x.gone and "text_disabled" or "accent"},
		}
	end
	local new_chat_action = p.chat_id > 0 and deck.act("new_chat", {project_id = p.chat_id}) or ui.intent("open_new", {mode = "chat"})
	return ui.column{
		key = "chats_view",
		w = "grow",
		gap = 14,
		ui.row{
			key = "chat_actions",
			w = "grow",
			gap = 8,
			align = "center",
			ui.text{key = "path", p.chat_path, code = true, size = "caption", fg = "text_secondary", w = "grow", clip = true, elide = "middle"},
			k.button{key = "new_chat", label = "New chat", icon = "plus", fg = "accent", bg = "accent/14", border = "accent/35", on_press = new_chat_action},
		},
		N(ui.column, {key = "chats_open", w = "grow", gap = 8},
			section_heading("head", "chat", "accent", "Open", #p.chat_open),
			#open_rows > 0 and panel_list("list", open_rows) or empty_panel("empty", "No open chats.", "chat", "text_secondary"),
			open_pager),
		N(ui.column, {key = "chats_recent", w = "grow", gap = 8},
			section_heading("head", "clock", "text_secondary", "Recent", #p.chat_recent),
			#recent_rows > 0 and panel_list("list", recent_rows) or empty_panel("empty", "No recent chats.", "clock", "text_secondary"),
			rec_pager),
	}
end

local function docks_space(p, st)
	local lo, hi, pager = paginate(#p.docks, st, "docks", PAGE_DOCKS)
	local cards = {}
	for idx = lo, hi do
		local d = p.docks[idx]
		local open_list = p.open_by_project[d.project or 0] or {}
		local recent_list = p.recent_by_project[d.project or 0] or {}
		local session_rows = {}
		local open_cap = math.min(#open_list, PAGE_DOCK_SESSIONS)
		for i = 1, open_cap do
			local s = open_list[i]
			local tier = session_tier(s)
			session_rows[#session_rows + 1] = ui.button{
				key = "dock_open:" .. s.id,
				label = session_title(s),
				hide_label = true,
				w = "grow",
				min_h = 44,
				pad = {6, 10},
				gap = 8,
				radius = "radius.md",
				bg = "dock_sel",
				on_press = deck.act("focus_session", {session = s.id, reopen = true}),
				ui.column{
					key = "copy",
					w = "grow",
					gap = 2,
					ui.text{key = "title", session_title(s), weight = "medium", fg = "text", clip = true, elide = "end"},
					ui.text{key = "meta", session_harness(s) .. " · " .. (tier == "working" and "Working" or tier == "needs_you" and "Needs you" or "Open"), size = "caption", fg = "text_secondary", clip = true, elide = "end"},
				},
				ui.icon{key = "next", name = "chevron_right", fg = "dock_accent"},
			}
		end
		local rec_cap = math.min(#recent_list, PAGE_DOCK_SESSIONS)
		for i = 1, rec_cap do
			local x = recent_list[i]
			local title = non_empty(x.title, "Untitled session")
			local harness = HARNESS_NAME[x.harness or "pi"] or (x.harness or "pi")
			session_rows[#session_rows + 1] = ui.button{
				key = "dock_recent:" .. tostring(x.id),
				label = "Resume " .. title,
				hide_label = true,
				w = "grow",
				min_h = 44,
				pad = {6, 10},
				gap = 8,
				radius = "radius.md",
				bg = "dock_sel",
				on_press = deck.act("open_session", {project_id = d.project, pi_session_id = x.resume_id or x.id}),
				ui.column{
					key = "copy",
					w = "grow",
					gap = 2,
					ui.text{key = "title", title, weight = "medium", fg = "text", clip = true, elide = "end"},
					ui.text{key = "meta", harness .. " · Recent", size = "caption", fg = "text_secondary", clip = true, elide = "end"},
				},
				ui.text{key = "resume", "Resume", size = "caption", weight = "semibold", fg = "dock_accent"},
			}
		end
		local primary_action
		if open_list[1] then
			primary_action = deck.act("focus_session", {session = open_list[1].id, reopen = true})
		elseif recent_list[1] and (d.project or 0) > 0 then
			primary_action = deck.act("open_session", {project_id = d.project, pi_session_id = recent_list[1].resume_id or recent_list[1].id})
		elseif (d.project or 0) > 0 then
			primary_action = deck.act("new_chat", {project_id = d.project})
		else
			primary_action = ui.intent("open_new", {mode = "dock", project = d.project or 0})
		end
		local res_count = #(d.resources or {})
		local tool_count = p.dock_tools[d.id] or 0
		local summary = res_count .. (res_count == 1 and " resource" or " resources")
		if tool_count > 0 then summary = summary .. " · " .. tool_count .. (tool_count == 1 and " tool" or " tools") end
		cards[#cards + 1] = ui.column{
			key = "dock:" .. tostring(d.id),
			w = "grow",
			gap = 10,
			pad = 12,
			bg = "dock_bg",
			border = "dock_line",
			radius = "radius.lg",
			ui.row{
				key = "head",
				w = "grow",
				gap = 8,
				align = "center",
				ui.icon{key = "anchor", name = "anchor", fg = "dock_accent"},
				ui.text{key = "name", non_empty(d.name, "Dry Dock"), weight = "semibold", fg = "dock_accent", w = "grow", clip = true, elide = "end"},
				ui.badge{key = "tag", "Dry Dock", fg = "dock_accent", bg = "dock_sel"},
			},
			res_count > 0 and dock_folders("folders", d.resources) or false,
			ui.text{key = "summary", summary, size = "caption", fg = "text_secondary"},
			ui.text{key = "counts", #open_list .. " open · " .. #recent_list .. " recent", size = "caption", weight = "medium", fg = "text_secondary"},
			#session_rows > 0 and ui.column{key = "sessions", w = "grow", gap = 6, table.unpack(session_rows)} or false,
			ui.button{
				key = "open_dock:" .. tostring(d.id),
				label = "Open session",
				icon = "terminal",
				w = "grow",
				min_h = 40,
				pad = {6, 12},
				justify = "center",
				radius = "radius.md",
				bg = "dock_accent",
				fg = "text_on_accent",
				weight = "semibold",
				on_press = primary_action,
			},
		}
	end
	return N(ui.column, {key = "docks_view", w = "grow", gap = 12},
		ui.row{
			key = "yard_head",
			w = "grow",
			gap = 8,
			align = "center",
			ui.text{key = "title", "Yard", size = "title", weight = "semibold", fg = "dock_accent", w = "grow"},
			k.button{
				key = "create_dry_dock",
				label = "Create Dry Dock",
				icon = "plus",
				bg = "dock_sel",
				border = "dock_line",
				fg = "dock_accent",
				on_press = ui.intent("open_sheet", {sheet = "create_dock"}),
			},
		},
		#cards > 0 and ui.column{key = "dock_cards", w = "grow", gap = 12, table.unpack(cards)}
			or ui.column{
				key = "docks_empty",
				w = "grow",
				gap = 6,
				pad = 14,
				bg = "dock_bg",
				border = "dock_line",
				radius = "radius.lg",
				ui.text{key = "title", "No Dry Docks yet", weight = "semibold", fg = "dock_accent"},
				ui.text{key = "detail", "Create or edit Dry Docks at your Mac (" .. p.host .. ").", fg = "text_secondary", wrap = true},
			},
		pager)
end

local function spaces_tab(p, st)
	local space = st.space or "projects"
	local new_mode = space == "chats" and "chat" or space == "docks" and "dock" or "project"
	local header = ui.column{
		key = "header",
		w = "grow",
		gap = 10,
		pad = {12, 12, 10, 12},
		bg = "bg",
		ui.row{
			key = "top",
			w = "grow",
			gap = 8,
			align = "center",
			ui.text{key = "title", "Spaces", role = "heading", size = "heading", weight = "semibold", w = "grow"},
			k.button{key = "new", label = "New", icon = "plus", intent = "primary", on_press = ui.intent("open_new", {mode = new_mode})},
		},
		segmented("space_tabs", "Spaces", space, SPACE_TABS, function(v) return ui.intent("space", {id = v}) end),
	}
	local body = space == "chats" and chats_space(p, st) or space == "docks" and docks_space(p, st) or projects_space(p, st)
	return header, ui.column{key = "spaces_body", w = "grow", pad = 12, body}
end

-- ---- Tab 3: Atlas (Terminal | Unified Inbox | Memory) ----
local function lock_banner(key, host)
	return ui.row{
		key = key,
		w = "grow",
		gap = 10,
		pad = 12,
		align = "start",
		bg = "atlas_bg",
		border = "atlas_line",
		radius = "radius.lg",
		ui.icon{key = "lock", name = "mark_auth", fg = "waiting"},
		ui.column{
			key = "copy",
			w = "grow",
			gap = 2,
			ui.text{key = "title", "Approve at Mac", weight = "semibold", fg = "text"},
			ui.text{key = "detail", "Inspect changes on this phone. Only your Mac (" .. host .. ") can grant trust or approve an install.", size = "caption", fg = "text_secondary", wrap = true},
		},
	}
end

local function atlas_inbox_view(p, st)
	local deferred = st.deferred_inbox or {}
	local visible, deferred_count = {}, 0
	for _, item in ipairs(p.inbox_items) do
		if deferred[item.id] then
			deferred_count = deferred_count + 1
		else
			visible[#visible + 1] = item
		end
	end
	local lo, hi, pager = paginate(#visible, st, "inbox", PAGE_INBOX)
	local cards = {}
	for i = lo, hi do
		local item = visible[i]
		cards[#cards + 1] = ui.button{
			key = "inbox:" .. item.id,
			label = item.title,
			hide_label = true,
			w = "grow",
			pad = 12,
			bg = "bg_elevated",
			border = "atlas_line",
			radius = "radius.lg",
			on_press = ui.intent("open_sheet", {sheet = "inspect", id = item.id}),
			ui.column{
				key = "body",
				w = "grow",
				gap = 6,
				ui.row{
					key = "head",
					w = "grow",
					gap = 6,
					align = "center",
					ui.text{key = "category", item.category, size = "caption", weight = "semibold", fg = "atlas_accent", w = "grow", clip = true, elide = "end"},
					ui.icon{key = "next", name = "chevron_right", fg = "text_secondary"},
				},
				ui.text{key = "title", item.title, weight = "semibold", fg = "text", wrap = true, w = "grow"},
				item.desc ~= "" and ui.text{key = "desc", item.desc, size = "caption", fg = "text_secondary", wrap = true, w = "grow"} or false,
				ui.row{
					key = "foot",
					w = "grow",
					ui.badge{key = "approve_at_mac", "Approve at Mac", icon = "mark_auth", fg = "waiting", bg = "waiting/16"},
				},
			},
		}
	end
	return N(ui.column, {key = "atlas_inbox", w = "grow", gap = 10},
		lock_banner("lock_note", p.host),
		(p.inbox_error or "") ~= "" and k.feedback{key = "inbox_error", kind = "error", label = "Couldn't load proposals", detail = p.inbox_error},
		#cards > 0 and ui.column{key = "inbox_cards", w = "grow", gap = 10, table.unpack(cards)}
			or empty_panel("empty", deferred_count > 0 and "All remaining items deferred for now." or "Nothing waiting in Unified Inbox."),
		pager,
		deferred_count > 0 and k.button{
			key = "restore_deferred",
			label = "Bring back deferred items (" .. deferred_count .. ")",
			w = "grow",
			on_press = ui.intent("restore_inbox"),
		})
end

local function memory_node(scope, items, lo, hi, expanded, depth)
	if lo == hi or depth >= 6 then
		local x = items[lo]
		local title = non_empty(x.title or x.preview or x.body or x.text, "Memory entry")
		local body = non_empty(x.body or x.text, "")
		local meta_parts = {}
		if (x.date or "") ~= "" then meta_parts[#meta_parts + 1] = x.date end
		if (x.tier or "") ~= "" then meta_parts[#meta_parts + 1] = x.tier end
		if (x.kind or "") ~= "" then meta_parts[#meta_parts + 1] = x.kind end
		return ui.column{
			key = "leaf:" .. lo,
			w = "grow",
			gap = 4,
			pad = 10,
			bg = "bg_elevated",
			border = "border",
			radius = "radius.md",
			ui.row{
				key = "head",
				w = "grow",
				gap = 8,
				align = "center",
				ui.badge{key = "idx", "#" .. (lo - 1), code = true, fg = "atlas_accent", bg = "atlas_sel"},
				ui.text{key = "title", title, weight = "medium", w = "grow", wrap = true},
			},
			#meta_parts > 0 and ui.text{key = "meta", table.concat(meta_parts, " · "), size = "caption", fg = "text_secondary"} or false,
			body ~= "" and body ~= title and ui.text{key = "body", body, size = "caption", fg = "text_secondary", wrap = true} or false,
		}
	end
	local node_key = scope .. ":" .. lo .. ":" .. hi
	local open = expanded[node_key] == true
	local first_title = non_empty(items[lo].title or items[lo].preview or items[lo].text, "Entry " .. (lo - 1))
	local last_title = non_empty(items[hi].title or items[hi].preview or items[hi].text, "Entry " .. (hi - 1))
	local summary = first_title == last_title and first_title or (first_title .. " · " .. last_title)
	local mid = math.floor((lo + hi) / 2)
	local children = false
	if open then
		children = ui.column{
			key = "children:" .. lo .. ":" .. hi,
			w = "grow",
			gap = 6,
			pad = {0, 0, 0, 12},
			memory_node(scope, items, lo, mid, expanded, depth + 1),
			memory_node(scope, items, mid + 1, hi, expanded, depth + 1),
		}
	end
	return ui.column{
		key = "range:" .. lo .. ":" .. hi,
		w = "grow",
		gap = 6,
		ui.button{
			key = "toggle:" .. lo .. ":" .. hi,
			label = "#" .. (lo - 1) .. "-" .. (hi - 1) .. " · " .. (hi - lo + 1) .. " events",
			hide_label = true,
			w = "grow",
			pad = 10,
			bg = open and "atlas_bg" or "bg_elevated",
			border = "atlas_line",
			radius = "radius.md",
			selected = open,
			on_press = ui.intent("toggle_memory_node", {node = node_key}),
			ui.column{
				key = "body",
				w = "grow",
				gap = 4,
				ui.row{
					key = "head",
					w = "grow",
					gap = 6,
					align = "center",
					ui.text{key = "range", "#" .. (lo - 1) .. "-" .. (hi - 1), code = true, weight = "semibold", fg = "atlas_accent", w = "grow"},
					ui.text{key = "count", (hi - lo + 1) .. " events", size = "caption", fg = "text_secondary"},
					ui.icon{key = "chevron", name = open and "chevron_down" or "chevron_right", fg = "atlas_accent"},
				},
				ui.text{key = "summary", summary, size = "caption", fg = "text", wrap = true, w = "grow"},
			},
		},
		children,
	}
end

local function atlas_memory_view(p, st)
	local m = p.memory
	local caps = m.capacities or {}
	local scope = st.memory_scope or ""
	if scope == "" or not p.memory_scopes_by_id[scope] then
		scope = p.default_memory_scope
	end
	local sc_lo, sc_hi, sc_pager = paginate(#p.memory_scopes, st, "memory_scopes", PAGE_MEMORY_SCOPES)
	local scope_chips, saw_active = {}, false
	local function add_scope_chip(sc)
		local active = sc.id == scope
		if active then saw_active = true end
		scope_chips[#scope_chips + 1] = ui.button{
			key = "scope:" .. sc.id,
			label = sc.label,
			selected = active,
			min_h = 34,
			pad = {4, 10},
			radius = "radius.xl",
			bg = active and "atlas_sel" or "bg_elevated",
			border = active and "atlas_line" or "border",
			fg = active and "atlas_accent" or "text_secondary",
			weight = active and "semibold" or "medium",
			on_press = ui.intent("memory_scope", {scope = sc.id}),
		}
	end
	for i = sc_lo, sc_hi do add_scope_chip(p.memory_scopes[i]) end
	if not saw_active and p.memory_scopes_by_id[scope] then add_scope_chip(p.memory_scopes_by_id[scope]) end

	local all_entries = p.memory_by_scope[scope] or {}
	local ent_lo, ent_hi, ent_pager = paginate(#all_entries, st, "memory_entries", PAGE_MEMORY_ENTRIES)
	local page_entries = {}
	for i = ent_lo, ent_hi do page_entries[#page_entries + 1] = all_entries[i] end
	local expanded = st.expanded_nodes or {}
	local stats = (m.total or #all_entries) .. " notes"
	if caps.user_used ~= nil and caps.user_cap ~= nil then
		stats = stats .. " · USER.md " .. caps.user_used .. "/" .. caps.user_cap
	end
	return N(ui.column, {key = "atlas_memory", w = "grow", gap = 10},
		ui.row{
			key = "head",
			w = "grow",
			gap = 8,
			align = "center",
			ui.column{
				key = "copy",
				w = "grow",
				gap = 2,
				ui.text{key = "title", "OptMem", size = "title", weight = "semibold", fg = "atlas_accent"},
				ui.text{key = "stats", stats, size = "caption", fg = "text_secondary", wrap = true},
			},
			m.indexing and ui.badge{key = "indexing", "Indexing…", fg = "running", bg = "running/16"} or false,
		},
		ui.row{key = "memory_scopes", w = "grow", gap = 6, wrap = true, role = "group", label = "Memory scopes", table.unpack(scope_chips)},
		sc_pager,
		#page_entries > 0 and N(ui.column, {key = "memory_tree", w = "grow", gap = 8},
			memory_node(scope, page_entries, 1, #page_entries, expanded, 0),
			ent_pager,
			ui.text{key = "hint", "Tap a summary to zoom into its two halves. Tap again to collapse.", size = "caption", fg = "text_secondary", wrap = true})
			or empty_panel("empty", "No memory entries for this scope yet.", "atlas", "atlas_accent"))
end

local function atlas_tab(p, st)
	local sub = st.atlas_tab == "memory" and "memory" or "inbox"
	local pending = 0
	for _, item in ipairs(p.inbox_items) do
		if not (st.deferred_inbox or {})[item.id] then pending = pending + 1 end
	end
	local inbox_label = pending > 0 and ("Unified Inbox (" .. pending .. ")") or "Unified Inbox"
	local atlas_options = {
		{"terminal", "Terminal", action = ui.intent("open_atlas_terminal", {tab = p.atlas_tab})},
		{"inbox", inbox_label},
		{"memory", "Memory"},
	}
	local header = ui.column{
		key = "header",
		w = "grow",
		gap = 10,
		pad = {12, 12, 10, 12},
		bg = "atlas_bg",
		border = "atlas_line",
		ui.row{
			key = "top",
			w = "grow",
			gap = 8,
			align = "center",
			ui.icon{key = "mark", name = "atlas", fg = "atlas_accent"},
			ui.text{key = "title", p.atlas_name, role = "heading", size = "heading", weight = "semibold", fg = "atlas_accent", w = "grow"},
		},
		segmented("atlas_tabs", "Atlas", sub, atlas_options,
			function(v) return ui.intent("atlas_tab", {id = v}) end,
			{bg = "bg_field", border = "atlas_line", active_bg = "atlas_sel", active_border = "atlas_line", active_fg = "atlas_accent"}),
	}
	local body = sub == "memory" and atlas_memory_view(p, st) or atlas_inbox_view(p, st)
	return header, ui.column{key = "atlas_body", w = "grow", pad = 12, body}
end

-- ---- Tab 4: Jobs ----
local JOB_STATUS_MAP = {
	ok = {"Passed", "done"},
	needs_you = {"Needs you", "waiting"},
	failed = {"Failed", "error"},
	error = {"Error", "error"},
	check_failed = {"Check failed", "error"},
	looping = {"Looping", "error"},
	stalled = {"Stalled", "error"},
	over_limit = {"Over limit", "error"},
	timeout = {"Timed out", "error"},
	folder_missing = {"Folder missing", "error"},
	cancelled = {"Cancelled", "text_secondary"},
	quiet = {"Quiet", "text_secondary"},
	unchanged = {"Unchanged", "text_secondary"},
	skipped = {"Skipped", "text_secondary"},
}

-- Matches src/core/jobs.odin's emitted last_status values; never marks failed or never-run jobs Passed.
local function job_status_badge(j)
	if j.running then return "Running", "running" end
	if j.broken then return "Invalid note", "error" end
	if j.last_status == "needs_you" or #(j.needs_you or {}) > 0 then return "Needs you", "waiting" end
	if j.queued then return "Queued", "accent" end
	local s = j.last_status or ""
	if s == "failed" and j.last_headline == "stopped by the user" then return "Stopped", "text_secondary" end
	if s:match("^stopped") then return "Stopped", "text_secondary" end
	if s ~= "" then
		local mapped = JOB_STATUS_MAP[s]
		if mapped then return mapped[1], mapped[2] end
		return (s:gsub("_", " "):gsub("^%l", string.upper)), "error"
	end
	if j.paused then return "Paused", "text_secondary" end
	if j.enabled == false then return "Disabled", "text_secondary" end
	return "Ready", "text_secondary"
end

local function jobs_tab(p, st)
	local header = ui.column{
		key = "header",
		w = "grow",
		gap = 8,
		pad = {12, 12, 10, 12},
		bg = "bg",
		ui.row{
			key = "top",
			w = "grow",
			gap = 8,
			align = "center",
			ui.text{key = "title", "Jobs", role = "heading", size = "heading", weight = "semibold", w = "grow"},
			connection_pill(p),
		},
	}
	local usage_pct = p.usage_pct
	local usage_tone = usage_pct and (usage_pct >= 95 and "error" or usage_pct >= 80 and "waiting" or "dock_accent") or "dock_accent"
	local today = (p.usage_totals or {}).today or {}
	local usage_line = usage_pct and (usage_pct .. "% of limit")
		or ((today.tokens or 0) > 0 and (format_tokens(today.tokens) .. " tokens"))
		or "No usage yet"
	local cost_line = (today.cost or 0) > 0 and string.format("$%.2f today", today.cost)
		or ((today.tokens or 0) > 0 and (format_tokens(today.tokens) .. " tokens today"))
		or "Today"
	local stats_panel = ui.row{
		key = "job_stats",
		w = "grow",
		gap = 12,
		pad = 12,
		wrap = true,
		bg = "bg_elevated",
		border = "border",
		radius = "radius.lg",
		ui.column{
			key = "usage_stat",
			grow = 1,
			min_w = 130,
			gap = 4,
			ui.text{key = "label", "Usage · today", size = "caption", fg = "text_secondary"},
			ui.text{key = "value", usage_line, size = "title", weight = "semibold", tabular = true},
			usage_pct and ui.row{
				key = "track",
				w = "grow",
				h = 5,
				bg = "border",
				radius = "radius.sm",
				usage_pct > 0 and ui.spacer{key = "fill", h = 5, w = math.min(100, usage_pct) .. "%", bg = usage_tone, radius = "radius.sm"} or false,
			} or false,
			ui.text{key = "sub", cost_line, size = "caption", fg = "text_secondary"},
		},
		ui.column{
			key = "machines_stat",
			grow = 1,
			min_w = 120,
			gap = 4,
			ui.text{key = "label", "Machines", size = "caption", fg = "text_secondary"},
			ui.row{
				key = "online",
				gap = 6,
				align = "center",
				ui.row{key = "dot", w = 7, h = 7, bg = "done", radius = "radius.sm"},
				ui.text{key = "count", p.online_machines .. " online", size = "title", weight = "semibold", tabular = true},
			},
			ui.text{key = "host", p.host, size = "caption", fg = "text_secondary", clip = true, elide = "end"},
		},
	}
	local lo, hi, pager = paginate(#p.jobs, st, "jobs", PAGE_JOBS)
	local cards = {}
	for i = lo, hi do
		local j = p.jobs[i]
		local badge_label, badge_fg = job_status_badge(j)
		local headline = j.running and non_empty(j.progress, "Running on " .. p.host .. "…")
			or non_empty(j.last_headline, (j.history or {})[1] or "No runs yet")
		local can_run = not j.running and not p.jobs_paused
		cards[#cards + 1] = ui.column{
			key = "job:" .. tostring(j.id),
			w = "grow",
			gap = 8,
			pad = 12,
			bg = "bg_elevated",
			border = "border",
			radius = "radius.lg",
			ui.row{
				key = "head",
				w = "grow",
				gap = 6,
				align = "center",
				wrap = true,
				ui.text{key = "name", non_empty(j.name, tostring(j.id)), weight = "semibold", w = "grow", wrap = true},
				ui.badge{key = "status", badge_label, fg = badge_fg, bg = badge_fg .. "/16"},
				(j.paused and badge_label ~= "Paused") and ui.badge{key = "paused", "Paused", fg = "text_secondary", bg = "text_secondary/16"} or false,
			},
			ui.text{key = "schedule", non_empty(j.schedule, "Manual"), size = "caption", fg = "text_secondary"},
			ui.text{key = "headline", headline, fg = "text", wrap = true},
			ui.row{
				key = "actions",
				w = "grow",
				gap = 8,
				k.button{
					key = "last_run:" .. tostring(j.id),
					label = "Last run",
					icon = "clock",
					w = "grow",
					on_press = ui.intent("open_sheet", {sheet = "last_run", id = tostring(j.id)}),
				},
				k.button{
					key = "run_now:" .. tostring(j.id),
					label = j.running and "Running…" or "Run now",
					icon = j.running and "mark_working" or "play",
					w = "grow",
					fg = can_run and "accent" or nil,
					bg = can_run and "accent/14" or nil,
					border = can_run and "accent/35" or nil,
					disabled = not can_run,
					on_press = can_run and deck.act("job_run_now", {job = j.id}) or nil,
				},
			},
		}
	end
	return header, N(ui.column, {key = "jobs_body", w = "grow", gap = 14, pad = 12},
		stats_panel,
		p.jobs_paused and ui.row{
			key = "paused_note",
			w = "grow",
			gap = 8,
			pad = 10,
			bg = "bg_panel",
			border = "waiting/40",
			radius = "radius.md",
			ui.icon{key = "icon", name = "pause", fg = "waiting"},
			ui.text{key = "text", "All scheduled jobs are paused.", fg = "waiting", wrap = true, w = "grow"},
		},
		section_heading("scheduled_head", "clock", "accent", "Scheduled", #p.jobs),
		#cards > 0 and ui.column{key = "jobs_list", w = "grow", gap = 10, table.unpack(cards)}
			or empty_panel("empty", "No scheduled jobs yet.", "clock", "text_secondary"),
		pager)
end

-- ---- Bottom Sheets ----
local function connection_sheet(p, st)
	local lo, hi, pager = paginate(#p.machines, st, "machines", PAGE_MACHINES)
	local machine_rows = {
		ui.row{
			key = "host",
			w = "grow",
			gap = 10,
			pad = 12,
			align = "center",
			bg = "bg_panel",
			border = "border",
			radius = "radius.lg",
			ui.icon{key = "icon", name = "terminal", fg = "dock_accent"},
			ui.column{
				key = "copy",
				w = "grow",
				gap = 2,
				ui.text{key = "name", p.host, weight = "semibold"},
				ui.text{key = "desc", "Paired · Remote session control", size = "caption", fg = "text_secondary"},
			},
			ui.row{key = "dot", w = 8, h = 8, bg = "done", radius = "radius.sm"},
		},
	}
	for i = lo, hi do
		local m = p.machines[i]
		local online = m.status == "online"
		machine_rows[#machine_rows + 1] = ui.row{
			key = "machine:" .. m.no,
			w = "grow",
			gap = 10,
			pad = 10,
			align = "center",
			bg = "bg_panel",
			border = "border",
			radius = "radius.md",
			ui.text{key = "name", non_empty(m.name, "Machine"), w = "grow"},
			ui.badge{key = "status", non_empty(m.label or m.status, "Offline"), fg = online and "done" or "text_secondary"},
		}
	end
	local appearance = p.appearance
	return N(ui.column, {key = "connection_sheet", w = "grow", gap = 12},
		ui.column{key = "machines", w = "grow", gap = 8, table.unpack(machine_rows)},
		pager,
		ui.column{
			key = "appearance_box",
			w = "grow",
			gap = 8,
			ui.row{
				key = "theme_row",
				w = "grow",
				align = "center",
				ui.text{key = "label", "Theme", fg = "text_secondary", w = "grow"},
				ui.text{key = "value", p.theme_name, weight = "medium"},
			},
			segmented("appearance_tabs", "Appearance", appearance,
				{{"dark", "Dark"}, {"light", "Light"}, {"system", "System"}},
				function(v) return deck.act("set_appearance", {mode = v}) end),
		})
end

local function create_dock_sheet(p, st)
	local lo, hi, pager = paginate(#p.dock_recipes, st, "recipes", PAGE_RECIPES)
	local recipe_cards = {}
	for i = lo, hi do
		local r = p.dock_recipes[i]
		local tools = tonumber(r.tools) or 0
		recipe_cards[#recipe_cards + 1] = ui.column{
			key = "recipe:" .. tostring(r.id),
			w = "grow",
			gap = 8,
			pad = 12,
			bg = "dock_bg",
			border = "dock_line",
			radius = "radius.lg",
			ui.row{
				key = "head",
				w = "grow",
				gap = 8,
				align = "center",
				ui.text{key = "name", non_empty(r.name, "Template"), weight = "semibold", fg = "dock_accent", w = "grow"},
				tools > 0 and ui.badge{key = "tools", tools .. (tools == 1 and " tool" or " tools"), fg = "dock_accent", bg = "dock_sel"} or false,
			},
			(r.description or "") ~= "" and ui.text{key = "desc", r.description, size = "caption", fg = "text_secondary", wrap = true} or false,
			dock_folders("res:" .. tostring(r.id), r.resources),
		}
	end
	return N(ui.column, {key = "create_dock_sheet", w = "grow", gap = 12},
		ui.row{
			key = "mac_only",
			w = "grow",
			gap = 10,
			pad = 12,
			align = "start",
			bg = "dock_bg",
			border = "dock_line",
			radius = "radius.lg",
			ui.icon{key = "lock", name = "mark_auth", fg = "dock_accent"},
			ui.text{
				key = "text",
				"Browse & resume Dry Docks on mobile · Create or edit Dry Docks at your Mac (" .. p.host .. ")",
				fg = "text",
				wrap = true,
				w = "grow",
			},
		},
		ui.text{key = "heading", "Saved templates · Read-only", size = "title", weight = "semibold"},
		#recipe_cards > 0 and ui.column{key = "recipes", w = "grow", gap = 10, table.unpack(recipe_cards)}
			or empty_panel("empty", "No saved Dry Dock templates yet.", "anchor", "dock_accent"),
		pager)
end

local function inspect_sheet(p, st)
	local item
	for _, x in ipairs(p.inbox_items) do
		if x.id == st.sheet_id then item = x; break end
	end
	if not item then
		return empty_panel("missing", "This item is no longer in the inbox.", "info", "text_secondary")
	end
	local preview = item.preview or ""
	local is_diff = preview:find("@@", 1, true) ~= nil and (preview:find("\n+", 1, true) ~= nil or preview:find("\n-", 1, true) ~= nil)
	return ui.column{
		key = "inspect_sheet",
		w = "grow",
		gap = 12,
		ui.column{
			key = "head",
			w = "grow",
			gap = 4,
			ui.text{key = "category", item.category, size = "caption", weight = "semibold", fg = "atlas_accent"},
			ui.text{key = "title", item.title, size = "title", weight = "semibold", wrap = true},
			item.desc ~= "" and ui.text{key = "desc", item.desc, fg = "text_secondary", wrap = true} or false,
		},
		(item.path ~= "" or preview ~= "") and ui.column{
			key = "change_box",
			w = "grow",
			gap = 8,
			pad = 12,
			bg = "bg_field",
			border = "border",
			radius = "radius.md",
			item.path ~= "" and ui.text{key = "path", item.path, code = true, size = "caption", fg = "atlas_accent", wrap = true} or false,
			preview ~= "" and (is_diff and ui.diff{key = "diff", view = preview, w = "grow"}
				or ui.text{key = "preview", preview, code = true, size = "caption", fg = "text", wrap = true}) or false,
			(item.conflict or "") ~= "" and ui.text{key = "conflict", item.conflict, tone = "waiting", wrap = true} or false,
		} or false,
		lock_banner("lock_note", p.host),
		k.button{
			key = "defer",
			label = "Not now",
			w = "grow",
			on_press = ui.intent("defer_inbox", {id = item.id}),
		},
	}
end

local function last_run_sheet(p, st)
	local job
	for _, j in ipairs(p.jobs) do
		if tostring(j.id) == st.sheet_id then job = j; break end
	end
	if not job then
		return empty_panel("missing", "Job not found.", "clock", "text_secondary")
	end
	local run = p.runs_by_job[job.id]
	local badge_label, badge_fg = job_status_badge(job)
	local can_run = not job.running and not p.jobs_paused
	local log_lines = {}
	if run then
		log_lines[#log_lines + 1] = ui.text{
			key = "live_meta",
			"Run " .. non_empty(run.id, "active") .. " · " .. format_duration(run.duration) .. " · " .. (run.turns or 0) .. " turns",
			size = "caption",
			fg = "running",
			tabular = true,
		}
		log_lines[#log_lines + 1] = ui.text{
			key = "log_tail",
			non_empty(run.log_tail, "Waiting for output…"),
			code = true,
			size = "caption",
			fg = "text",
			wrap = true,
		}
	end
	for i, line in ipairs(job.history or {}) do
		if i <= 6 then
			log_lines[#log_lines + 1] = ui.text{key = "hist:" .. i, line, code = true, size = "caption", fg = i == 1 and "text" or "text_secondary", wrap = true}
		end
	end
	if #log_lines == 0 then
		log_lines[1] = ui.text{key = "empty", "No run output recorded yet.", size = "caption", fg = "text_secondary"}
	end
	return ui.column{
		key = "last_run_sheet",
		w = "grow",
		gap = 12,
		ui.row{
			key = "head",
			w = "grow",
			gap = 8,
			align = "center",
			ui.text{key = "name", non_empty(job.name, tostring(job.id)), size = "title", weight = "semibold", w = "grow", wrap = true},
			ui.badge{key = "status", badge_label, fg = badge_fg, bg = badge_fg .. "/16"},
		},
		ui.text{key = "meta", non_empty(job.schedule, "Manual") .. " · " .. p.host, size = "caption", fg = "text_secondary"},
		(job.last_headline or "") ~= "" and ui.text{key = "headline", job.last_headline, wrap = true} or false,
		(job.error or "") ~= "" and ui.text{key = "error", job.error, tone = "error", wrap = true} or false,
		ui.column{key = "log_box", w = "grow", gap = 6, pad = 12, bg = "bg_field", border = "border", radius = "radius.md", table.unpack(log_lines)},
		k.button{
			key = "sheet_run_now",
			label = job.running and "Running…" or "Run now",
			icon = job.running and "mark_working" or "play",
			intent = "primary",
			w = "grow",
			disabled = not can_run,
			on_press = can_run and deck.act("job_run_now", {job = job.id}) or nil,
		},
	}
end

local function new_session_sheet(p, st)
	local mode = st.new_mode
	if mode ~= "project" and mode ~= "chat" and mode ~= "dock" then mode = "project" end
	local target_id = 0
	local target_block
	if mode == "chat" then
		target_id = p.chat_id
		target_block = ui.row{
			key = "chat_target",
			w = "grow",
			gap = 8,
			pad = 10,
			align = "center",
			bg = "bg_panel",
			border = "border",
			radius = "radius.md",
			ui.icon{key = "icon", name = "chat", fg = "purple"},
			ui.text{key = "label", "Chats · " .. p.chat_path, code = true, fg = "text", w = "grow", clip = true, elide = "middle"},
		}
	elseif mode == "dock" then
		local chosen
		for _, d in ipairs(p.docks) do
			if (d.project or 0) > 0 and d.project == st.new_project then chosen = d end
		end
		if not chosen then
			for _, d in ipairs(p.docks) do if (d.project or 0) > 0 then chosen = d; break end end
		end
		if chosen then target_id = chosen.project end
		local lo, hi, pager = paginate(#p.docks, st, "new_docks", PAGE_PICKER)
		local rows, saw_chosen = {}, false
		local function add_dock_row(d)
			local active = chosen == d
			if active then saw_chosen = true end
			local enabled = (d.project or 0) > 0
			rows[#rows + 1] = ui.button{
				key = "pick_dock:" .. tostring(d.id),
				label = non_empty(d.name, "Dry Dock"),
				icon = "anchor",
				w = "grow",
				min_h = 40,
				pad = {6, 10},
				justify = "start",
				radius = "radius.md",
				selected = active,
				disabled = not enabled,
				bg = active and "dock_sel" or "bg_panel",
				border = active and "dock_line" or "border",
				fg = active and "dock_accent" or "text",
				on_press = enabled and ui.intent("new_target", {project = d.project}) or nil,
			}
		end
		for i = lo, hi do add_dock_row(p.docks[i]) end
		if chosen and not saw_chosen then add_dock_row(chosen) end
		target_block = N(ui.column, {key = "dock_targets", w = "grow", gap = 6},
			ui.text{key = "label", "Existing Dry Dock", size = "caption", weight = "medium", fg = "dock_accent"},
			#rows > 0 and ui.column{key = "list", w = "grow", gap = 6, table.unpack(rows)}
				or empty_panel("empty", "No Dry Docks available yet.", "anchor", "dock_accent"),
			pager)
	else
		local chosen
		for _, pr in ipairs(p.projects) do
			if pr.id == st.new_project then chosen = pr; break end
		end
		chosen = chosen or p.projects[1]
		if chosen then target_id = chosen.id end
		local lo, hi, pager = paginate(#p.projects, st, "new_projects", PAGE_PICKER)
		local rows, saw_chosen = {}, false
		local function add_project_row(pr)
			local active = chosen == pr
			if active then saw_chosen = true end
			rows[#rows + 1] = ui.button{
				key = "pick_project:" .. pr.id,
				label = pr.display,
				icon = pr.repo and "branch" or "folder",
				w = "grow",
				min_h = 40,
				pad = {6, 10},
				justify = "start",
				radius = "radius.md",
				selected = active,
				bg = active and "sel" or "bg_panel",
				border = active and "accent/45" or "border",
				fg = "text",
				on_press = ui.intent("new_target", {project = pr.id}),
			}
		end
		for i = lo, hi do add_project_row(p.projects[i]) end
		if chosen and not saw_chosen then add_project_row(chosen) end
		target_block = N(ui.column, {key = "project_targets", w = "grow", gap = 6},
			ui.text{key = "label", "Project", size = "caption", weight = "medium", fg = "text_secondary"},
			#rows > 0 and ui.column{key = "list", w = "grow", gap = 6, table.unpack(rows)}
				or empty_panel("empty", "No projects listed yet.", "folder", "text_secondary"),
			pager)
	end

	local open_for_target = (p.open_by_project[target_id] or {})[1]
	local harness = st.new_harness or "pi"
	if mode == "chat" and harness == "shell" then harness = "pi" end
	local harness_ids = mode == "chat" and {"pi", "claude", "codex"} or {"pi", "claude", "codex", "shell"}
	local harness_buttons = {}
	for _, id in ipairs(harness_ids) do
		local active = harness == id
		local info = p.harnesses[id]
		-- Shell tabs require an existing open session (new_shell_tab); never silently launch pi instead.
		local disabled = (id == "shell" and open_for_target == nil) or (id ~= "shell" and info ~= nil and info.installed == false)
		harness_buttons[#harness_buttons + 1] = ui.button{
			key = "harness:" .. id,
			label = HARNESS_NAME[id],
			icon = id == "shell" and "terminal" or ("harness_" .. id),
			selected = active,
			disabled = disabled,
			min_h = 38,
			pad = {6, 10},
			radius = "radius.md",
			bg = active and "sel" or "bg_panel",
			border = active and "accent/45" or "border",
			fg = active and (BRAND[id] or "text") or "text_secondary",
			on_press = not disabled and ui.intent("new_harness", {harness = id}) or nil,
		}
	end

	local shell_unavailable = harness == "shell" and open_for_target == nil
	local selected_info = p.harnesses[harness]
	local harness_missing = harness ~= "shell" and selected_info ~= nil and selected_info.installed == false
	local can_start = target_id > 0 and not shell_unavailable and not harness_missing
	local start_label = mode == "chat" and "Start chat" or (harness == "shell" and "Open shell tab" or "Start session")
	return N(ui.column, {key = "new_sheet", w = "grow", gap = 14},
		segmented("new_modes", "Session kind", mode, NEW_MODES, function(v) return ui.intent("new_mode", {mode = v}) end, {wrap = true}),
		target_block,
		ui.column{
			key = "harness_section",
			w = "grow",
			gap = 6,
			ui.text{key = "label", "Harness", size = "caption", weight = "medium", fg = "text_secondary"},
			ui.row{key = "new_harnesses", w = "grow", gap = 6, wrap = true, role = "group", label = "Harness", table.unpack(harness_buttons)},
			shell_unavailable and ui.text{key = "shell_hint", "Open an agent session in this workspace first to add a Shell tab.", size = "caption", fg = "text_secondary", wrap = true} or false,
		},
		k.button{
			key = "start_new",
			label = start_label,
			icon = "terminal",
			intent = "primary",
			w = "grow",
			min_h = 44,
			disabled = not can_start,
			on_press = can_start and ui.intent("start_new", {
				project_id = target_id,
				harness = harness,
				open_session = open_for_target and open_for_target.id or 0,
			}) or nil,
		})
end

local function active_sheet(p, st)
	if (st.sheet or "") == "" then return false end
	local titles = {
		new = "New session",
		connection = "Paired Mac",
		create_dock = "Create Dry Dock",
		inspect = "Inspect change",
		last_run = "Last run",
	}
	local title = titles[st.sheet]
	if not title then return false end
	local body
	if st.sheet == "new" then body = new_session_sheet(p, st)
	elseif st.sheet == "connection" then body = connection_sheet(p, st)
	elseif st.sheet == "create_dock" then body = create_dock_sheet(p, st)
	elseif st.sheet == "inspect" then body = inspect_sheet(p, st)
	elseif st.sheet == "last_run" then body = last_run_sheet(p, st)
	end
	return ui.dialog{
		key = "sheet:" .. st.sheet,
		title = title,
		placement = "end",
		modal = true,
		w = "grow",
		bg = "bg_overlay",
		on_toggle = ui.intent("close_sheet"),
		ui.scroll{key = "sheet_scroll", w = "grow", max_h = 560, body},
	}
end

-- ---- Pinned 4-Tab Bottom Navigation ----
local function bottom_nav(p, st)
	local current = st.tab or "now"
	local items = {}
	for _, item in ipairs(NAV_TABS) do
		local active = current == item.id
		local is_atlas = item.id == "atlas"
		local fg = active and (is_atlas and "atlas_accent" or "accent") or "text_secondary"
		local bg = active and (is_atlas and "atlas_sel" or "sel") or nil
		items[#items + 1] = ui.button{
			key = "nav:" .. item.id,
			label = item.label,
			hide_label = true,
			role = "tab",
			selected = active,
			active = active,
			w = "grow",
			min_h = 52,
			pad = {6, 4},
			justify = "center",
			radius = "radius.md",
			bg = bg,
			fg = fg,
			on_press = ui.intent("tab", {id = item.id}),
			ui.column{
				key = "tile",
				align = "center",
				gap = 3,
				ui.row{
					key = "glyph_row",
					align = "center",
					justify = "center",
					gap = 3,
					ui.icon{key = "glyph", name = item.icon, fg = fg},
					(item.id == "now" and p.has_needs_you) and ui.row{key = "waiting_dot", w = 7, h = 7, bg = "waiting", radius = "radius.sm"} or false,
				},
				ui.text{key = "label", item.label, size = "caption", weight = active and "semibold" or "medium", fg = fg},
			},
		}
	end
	return ui.row{
		key = "bottom_nav",
		w = "grow",
		gap = 4,
		pad = {6, 8},
		bg = "bg_sidebar",
		align = "center",
		role = "navigation",
		label = "Home navigation",
		table.unpack(items),
	}
end

-- ---- Data projection from deck.view ----
local function select_view(v)
	local ws = v.workspaces or {}
	local ss = v.sessions or {}
	local ag = v.agents or {}
	local at = v.atlas or {}
	local jb = v.jobs or {}
	local us = v.usage or {}
	local sg = v.settings or {}
	local st = v.status or {}
	local fl = v.files or {}
	local cl = v.client or {}
	local web = not (cl.caps or {}).local_window
	local host = non_empty(st.host_name, non_empty(ws.host, "This Mac"))
	local show_hidden = ss.show_hidden == true

	local active_branches = {}
	for _, wt in ipairs(fl.worktrees or {}) do
		if wt.path and wt.branch then active_branches[wt.path] = wt.branch end
	end

	local tl = v.tools or {}
	local compare = tl.compare or {}
	local catalog_items = (tl.catalog or {}).items or {}
	local function active_tools_for(project)
		if (project or 0) <= 0 or #catalog_items == 0 then return 0 end
		local col, cells = nil, {}
		for i, w in ipairs(compare.workspaces or {}) do
			if w.project == project then col = i; break end
		end
		if col then
			for _, row in ipairs(compare.rows or {}) do cells[row.id] = (row.cells or {})[col] end
		end
		local n = 0
		for _, t in ipairs(catalog_items) do
			local r = (tl.project or {}).id == project and t.here or cells[t.id] or not t["local"] and t.global
			if t.kind ~= "instructions" and r and r.on then n = n + 1 end
		end
		return n
	end

	local docks = ws.docks or {}
	local dock_by_project = {}
	local dock_tools = {}
	for _, d in ipairs(docks) do
		if (d.project or 0) > 0 then dock_by_project[d.project] = d end
		dock_tools[d.id] = d.tools ~= nil and (tonumber(d.tools) or 0) or active_tools_for(d.project)
	end

	local ws_by_id, projects = {}, {}
	local chat_id, chat_path = 0, "~/Deckhand/chats"
	for _, x in ipairs(ws.items or {}) do
		local kind = x.kind
		if not kind then
			if x.group == "chats" then kind = "chat"
			elseif dock_by_project[x.id] then kind = "dry_dock"
			else kind = "project" end
		end
		local name = k.project_name(x)
		local display = non_empty(x.display, name)
		local branch = non_empty(x.branch, active_branches[x.cwd or ""] or "")
		local entry = {
			id = x.id,
			name = name,
			display = display,
			kind = kind,
			cwd = x.cwd or "",
			branch = branch,
			repo = x.repo == true,
			machine = x.machine or 0,
			missing = x.missing == true,
		}
		ws_by_id[x.id] = entry
		if kind == "chat" and (x.machine or 0) == 0 then
			chat_id = x.id
			chat_path = tilde_path(x.cwd)
		elseif kind == "project" and k.project_listed(x, show_hidden) then
			projects[#projects + 1] = entry
		end
	end

	-- Agent side-channel: open action items & crew/subagent counts per session.
	local action_items, crew_count = {}, {}
	for _, a in ipairs(ag.items or {}) do
		local sid = a.session
		if sid then
			for _, ai in ipairs(a.action_items or {}) do
				if ai.status == nil or ai.status == "open" then
					action_items[sid] = action_items[sid] or {}
					table.insert(action_items[sid], ai)
				end
			end
			for _, panel in ipairs(a.panels or {}) do
				if panel.id == "subagents" or panel.id == "crew" then
					local n, heads = 0, 0
					for _, r in ipairs(panel.rows or {}) do
						if r.head then heads = heads + 1 else n = n + 1 end
					end
					if n == 0 then n = heads end
					crew_count[sid] = (crew_count[sid] or 0) + n
				end
			end
		end
	end

	-- Open sessions sorted by U1 core-computed sort_order.attention.
	local open_sessions = {}
	for _, s in ipairs(ss.open or {}) do
		if not s.home then open_sessions[#open_sessions + 1] = s end
	end
	table.sort(open_sessions, function(a, b)
		local ao = (a.sort_order or {}).attention or a.id or 0
		local bo = (b.sort_order or {}).attention or b.id or 0
		if ao ~= bo then return ao < bo end
		return (a.id or 0) < (b.id or 0)
	end)

	local needs_you, working, done = {}, {}, {}
	local open_by_project, chat_open, open_pi_ids = {}, {}, {}
	for _, s in ipairs(open_sessions) do
		local tier = session_tier(s)
		if tier == "needs_you" then needs_you[#needs_you + 1] = s
		elseif tier == "working" then working[#working + 1] = s
		else done[#done + 1] = s end
		local pid = s.project or 0
		open_by_project[pid] = open_by_project[pid] or {}
		table.insert(open_by_project[pid], s)
		if pid ~= 0 and pid == chat_id then chat_open[#chat_open + 1] = s end
		if (s.pi_session_id or "") ~= "" then open_pi_ids[s.pi_session_id] = true end
	end

	local chat_recent = {}
	for _, x in ipairs(ss.chat_history or {}) do
		local sid = x.resume_id or x.id
		if not open_pi_ids[sid] and (not x.hidden or show_hidden) then
			chat_recent[#chat_recent + 1] = x
		end
	end

	local recent_by_project = {}
	for _, x in ipairs(ss.history or {}) do
		local sid = x.resume_id or x.id
		local pid = x.project_id or 0
		if pid > 0 and not open_pi_ids[sid] and not x.gone and (not x.hidden or show_hidden) then
			recent_by_project[pid] = recent_by_project[pid] or {}
			table.insert(recent_by_project[pid], x)
		end
	end

	-- Unified Atlas Inbox (#674): matches atlas.lua's live review categories directly from
	-- v.atlas.inbox, v.settings.skills (drafts & untrusted sibling files), v.atlas.mods, and v.settings.harness_overlays.
	local inbox_items = {}
	for _, c in ipairs((at.inbox or {}).items or {}) do
		if not c.retired and (c.kind == nil or c.kind == "" or c.kind == "customization") then
			inbox_items[#inbox_items + 1] = {
				id = "proposal:" .. tostring(c.id),
				category = "Agent proposal",
				title = non_empty(c.summary, tostring(c.id)),
				desc = non_empty(c.why, non_empty(c.scope, "Across projects")),
				path = c.target or "",
				preview = c.preview or "",
				conflict = c.conflict or "",
			}
		end
	end
	for _, x in ipairs(sg.skills or {}) do
		if x.source == "deckhand" and x.status ~= "archived" then
			if x.status == "draft" then
				inbox_items[#inbox_items + 1] = {
					id = "draft:" .. tostring(x.name or x.id),
					category = "Draft skill",
					title = non_empty(x.name or x.id, "Draft skill"),
					desc = non_empty(x.description, "Draft skill awaiting activation"),
					path = x.path or "SKILL.md",
					preview = non_empty(x.description, "Inspect and activate this draft skill at your Mac."),
				}
			end
			if x.trusted == false then
				inbox_items[#inbox_items + 1] = {
					id = "asset:" .. tostring(x.name or x.id),
					category = "Skill files",
					title = non_empty(x.name or x.id, "Skill"),
					desc = "New or changed sibling files are not trusted.",
					path = x.path or "SKILL.md",
					preview = "Check the files beside " .. non_empty(x.path, "SKILL.md") .. " at your Mac before trusting.",
				}
			end
		end
	end
	for _, m in ipairs((at.mods or {}).items or {}) do
		if not m.archived and m.hold ~= "disabled" and m.waiting_approval then
			local caps = #(m.pending_caps or {}) > 0 and table.concat(m.pending_caps, ", ") or "none"
			inbox_items[#inbox_items + 1] = {
				id = "mod:" .. tostring(m.id),
				category = "Mod approval",
				title = non_empty(m.name or m.id, "Mod"),
				desc = non_empty(m.description, "Requests: " .. caps),
				path = tostring(m.id),
				preview = "Requests: " .. caps .. ((m.hash or "") ~= "" and ("\nHash: " .. m.hash) or ""),
			}
		end
	end
	for _, ov in ipairs(sg.harness_overlays or {}) do
		if ov.status == "pending" then
			local content, lines = ov.content or {}, {}
			if (content.min_version or "") ~= "" then lines[#lines + 1] = "Minimum version: " .. content.min_version end
			if not web then
				if (content.install_cmd or "") ~= "" then lines[#lines + 1] = "Install: " .. content.install_cmd end
				if (content.update_cmd or "") ~= "" then lines[#lines + 1] = "Update: " .. content.update_cmd end
			end
			inbox_items[#inbox_items + 1] = {
				id = "overlay:" .. tostring(ov.id),
				category = "Harness install rule",
				title = non_empty(ov.harness, "Harness") .. " · " .. non_empty(ov.row_id or ov.id, "overlay"),
				desc = "Pending harness install rule",
				path = tostring(ov.row_id or ov.id),
				preview = table.concat(lines, "\n"),
			}
		end
	end

	-- OptMem Memory scopes and entries.
	local memory = at.memory or {}
	local memory_scopes, memory_scopes_by_id, memory_by_scope = {}, {}, {}
	local function add_scope(id, label)
		if not memory_scopes_by_id[id] then
			local sc = {id = id, label = label}
			memory_scopes[#memory_scopes + 1] = sc
			memory_scopes_by_id[id] = sc
			memory_by_scope[id] = {}
		end
	end
	add_scope("atlas", "Atlas")
	add_scope("chats", "Chats")
	local scope_by_name = {}
	for _, pr in ipairs(projects) do
		local sid = "project:" .. pr.id
		add_scope(sid, pr.display)
		scope_by_name[pr.display] = scope_by_name[pr.display] or sid
		scope_by_name[pr.name] = scope_by_name[pr.name] or sid
		if pr.cwd ~= "" then scope_by_name[pr.cwd] = sid end
	end
	local function match_memory_scope(x)
		local proj = x.project or ""
		if proj == "" or proj:lower() == "atlas" then return "atlas" end
		if proj:lower() == "chats" then return "chats" end
		local sid = scope_by_name[proj]
		if sid then return sid end
		local base = proj:match("/([^/]+)/?$") or proj
		if scope_by_name[base] then return scope_by_name[base] end
		add_scope("other:" .. base, base)
		return "other:" .. base
	end
	for _, x in ipairs(memory.recent or {}) do
		local sid = match_memory_scope(x)
		table.insert(memory_by_scope[sid], x)
	end
	local default_memory_scope = "atlas"
	if #memory_by_scope.atlas == 0 then
		for _, sc in ipairs(memory_scopes) do
			if #(memory_by_scope[sc.id] or {}) > 0 then default_memory_scope = sc.id; break end
		end
	end

	-- Machines & usage summary for Jobs tab.
	local machines = ws.machines or {}
	local online_machines = 1
	for _, m in ipairs(machines) do
		if m.status == "online" then online_machines = online_machines + 1 end
	end
	local usage_pct
	for _, u in ipairs(us.items or {}) do
		for _, bar in ipairs(u.bars or {}) do
			if bar.known and bar.used ~= nil and not bar.passed then
				if not usage_pct or bar.used > usage_pct then usage_pct = bar.used end
			end
		end
	end
	local runs_by_job = {}
	for _, r in ipairs(jb.runs or {}) do
		if r.job_id then runs_by_job[r.job_id] = r end
	end

	-- Harnesses & theme info for sheets.
	local harnesses = {}
	for _, h in ipairs(sg.harnesses or {}) do harnesses[h.id] = h end
	local theme_name = non_empty(sg.theme, "Study 06")
	for _, l in ipairs(sg.looks or {}) do
		if l.current then theme_name = non_empty(l.name, theme_name); break end
	end

	return {
		host = host,
		web = web,
		ws_by_id = ws_by_id,
		projects = projects,
		chat_id = chat_id,
		chat_path = chat_path,
		docks = docks,
		dock_recipes = ws.dock_recipes or {},
		dock_tools = dock_tools,
		needs_you = needs_you,
		working = working,
		done = done,
		has_needs_you = #needs_you > 0,
		open_by_project = open_by_project,
		recent_by_project = recent_by_project,
		chat_open = chat_open,
		chat_recent = chat_recent,
		action_items = action_items,
		crew_count = crew_count,
		atlas_name = non_empty(at.name, "Atlas"),
		atlas_session = at.session or 0,
		atlas_tab = at.tab or 0,
		inbox_items = inbox_items,
		inbox_error = (at.inbox or {}).error or "",
		memory = memory,
		memory_scopes = memory_scopes,
		memory_scopes_by_id = memory_scopes_by_id,
		memory_by_scope = memory_by_scope,
		default_memory_scope = default_memory_scope,
		jobs = jb.items or {},
		jobs_paused = jb.paused == true,
		runs_by_job = runs_by_job,
		usage_pct = usage_pct,
		usage_totals = us.totals or {},
		machines = machines,
		online_machines = online_machines,
		harnesses = harnesses,
		theme_name = theme_name,
		appearance = non_empty(sg.appearance, "dark"),
	}
end

local function render_home(p, st)
	local tab = st.tab or "now"
	local header, content
	if tab == "spaces" then header, content = spaces_tab(p, st)
	elseif tab == "atlas" then header, content = atlas_tab(p, st)
	elseif tab == "jobs" then header, content = jobs_tab(p, st)
	else header, content = now_tab(p, st) end
	return ui.column{
		key = "compact_home",
		w = "100%",
		h = "100%",
		grow = 1,
		bg = "bg",
		clip = true,
		header,
		ui.separator{key = "header_line"},
		ui.scroll{key = "content", w = "grow", grow = 1, content},
		ui.separator{key = "nav_line"},
		bottom_nav(p, st),
		active_sheet(p, st),
	}
end

return ui.component{
	id = "deckhand.compact_home",
	state = {
		schema = 1,
		defaults = {
			tab = "now",
			now_filter = "all",
			space = "projects",
			atlas_tab = "inbox",
			sheet = "",
			sheet_id = "",
			new_mode = "project",
			new_project = 0,
			new_harness = "pi",
			memory_scope = "",
			expanded_nodes = {},
			deferred_inbox = {},
			pages = {},
		},
		persist = {"tab", "now_filter", "space", "atlas_tab"},
		retain = {
			"tab", "now_filter", "space", "atlas_tab", "sheet", "sheet_id",
			"new_mode", "new_project", "new_harness", "memory_scope", "expanded_nodes", "deferred_inbox", "pages",
		},
	},
	select = select_view,
	render = render_home,
	compact = render_home,
	intents = {
		tab = function(st, a)
			st.tab = a.id or "now"
			st.sheet, st.sheet_id = "", ""
		end,
		now_filter = function(st, a)
			st.now_filter = a.id or "all"
		end,
		space = function(st, a)
			st.space = a.id or "projects"
		end,
		atlas_tab = function(st, a)
			st.atlas_tab = a.id or "inbox"
		end,
		open_atlas_terminal = function(st, a)
			st.sheet, st.sheet_id = "", ""
			-- Open Atlas Home, focus its terminal tab, and target atlas:chat LAST
			-- (focus_tab clears focus_widget in commands.odin, so set_focus must run after it).
			deck.actions.dispatch(deck.act("set_home", {open = true}))
			if (a.tab or 0) > 0 then
				deck.actions.dispatch(deck.act("focus_tab", {tab_id = a.tab}))
			end
			deck.actions.dispatch(deck.act("set_focus", {widget = "atlas:chat"}))
		end,
		page = function(st, a)
			if not a.section then return end
			st.pages = st.pages or {}
			st.pages[a.section] = a.index or 1
		end,
		open_sheet = function(st, a)
			st.sheet = a.sheet or ""
			st.sheet_id = tostring(a.id or "")
		end,
		close_sheet = function(st)
			st.sheet, st.sheet_id = "", ""
		end,
		open_new = function(st, a)
			st.sheet, st.sheet_id = "new", ""
			st.new_mode = a.mode or "project"
			if a.project ~= nil then st.new_project = a.project end
		end,
		new_mode = function(st, a)
			st.new_mode = a.mode or "project"
			if st.new_mode == "chat" and st.new_harness == "shell" then st.new_harness = "pi" end
		end,
		new_target = function(st, a)
			st.new_project = a.project or 0
		end,
		new_harness = function(st, a)
			st.new_harness = a.harness or "pi"
		end,
		start_new = function(st, a)
			local pid = a.project_id or 0
			if pid <= 0 then return end
			local harness = a.harness or "pi"
			if harness == "shell" then
				if (a.open_session or 0) <= 0 then return end
				st.sheet, st.sheet_id = "", ""
				deck.actions.dispatch(deck.act("new_shell_tab", {session = a.open_session}))
				deck.actions.dispatch(deck.act("focus_session", {session = a.open_session, reopen = true}))
				return
			end
			st.sheet, st.sheet_id = "", ""
			if harness == "pi" then
				deck.actions.dispatch(deck.act("new_chat", {project_id = pid}))
			else
				deck.actions.dispatch(deck.act("new_claude_session", {project_id = pid, harness = harness}))
			end
		end,
		defer_inbox = function(st, a)
			if not a.id or a.id == "" then return end
			st.deferred_inbox = st.deferred_inbox or {}
			st.deferred_inbox[a.id] = true
			st.sheet, st.sheet_id = "", ""
		end,
		restore_inbox = function(st)
			st.deferred_inbox = {}
		end,
		memory_scope = function(st, a)
			st.memory_scope = a.scope or ""
			st.pages = st.pages or {}
			st.pages.memory_entries = 1
		end,
		toggle_memory_node = function(st, a)
			if not a.node or a.node == "" then return end
			st.expanded_nodes = st.expanded_nodes or {}
			st.expanded_nodes[a.node] = not st.expanded_nodes[a.node]
		end,
	},
}
