-- Atlas keeps the Home terminal and three review surfaces. Settings and Jobs live at their own destinations.
local function N(ctor, props, ...)
	for i = 1, select("#", ...) do
		local c = select(i, ...)
		if c then props[#props + 1] = c end
	end
	return ctor(props)
end

local SECTIONS = {
	{id = "chat", name = "Chat"},
	{id = "inbox", name = "Inbox"},
	{id = "memory", name = "Memory"},
	{id = "log", name = "Ship's Log"},
}
local ACTIVE_KINDS = {customization = true}
local KIND_NAMES = {customization = "Customization"}
local LOG_KINDS = {"all", "mod", "skill", "memory", "prompt"}
local function here_only(web) return web and ui.text{key = "at_mac", "At your Mac", tone = "muted"} or nil end

-- ---- Chat ----
local function chat(p)
	if p.tab > 0 then
		return ui.surface{key = "terminal", kind = "terminal", view = "tab:" .. p.tab, grow = 1, min_w = 200, min_h = 160}
	end
	return ui.column{key = "start", grow = 1, gap = 8, align = "center", justify = "center", role = "status", label = "Atlas is not running",
		ui.text{key = "title", p.name .. " is not running", weight = "semibold"},
		ui.text{key = "hint", "Start " .. p.name .. " to chat here", tone = "muted"},
		ui.button{key = "start", h = 27, pad = {0, 8}, label = "Start " .. p.name, on_press = deck.act("start_home", {})},
	}
end

-- ---- Inbox ----
local function card(p, st, c)
	local approve = not p.web or p.allowed.proposal_approve == true
	local dismiss = not p.web or p.allowed.proposal_dismiss == true
	local retired = c.retired or not ACTIVE_KINDS[c.kind]
	local open = st.preview == c.id
	local details
	if open and not retired then
		local kids = {}
		if (c.preview or "") ~= "" then kids[#kids + 1] = ui.text{key = "change", c.preview, wrap = true} end
		if (c.custom or "") ~= "" then kids[#kids + 1] = ui.text{key = "custom", "Runs " .. c.custom, wrap = true} end
		if (c.conflict or "") ~= "" then kids[#kids + 1] = ui.text{key = "conflict", c.conflict, tone = "waiting", wrap = true} end
		details = ui.column{key = "details", gap = 5, pad = 10, bg = "bg_field", radius = "radius.md", table.unpack(kids)}
	end
	return N(ui.column, {key = "card:" .. c.id, gap = 13, pad = {15, 16}, bg = retired and "rail" or "bg_field", border = "line", radius = "radius.lg", role = "listitem", label = c.summary},
		ui.text{key = "origin", ((c.scope or "") ~= "" and c.scope or "Across projects") .. " · " .. (c.provenance or "Atlas")
			.. " · " .. ((c.target or "") ~= "" and c.target or KIND_NAMES[c.kind] or c.kind), tone = "muted", wrap = true},
		ui.text{key = "summary", c.summary ~= "" and c.summary or c.id, weight = "semibold", fg = retired and "muted" or "fg", wrap = true},
		open and (c.why or "") ~= "" and ui.text{key = "why", c.why, tone = "secondary", wrap = true},
		open and (c.seen_sessions or 0) > 1 and ui.text{key = "seen", "Seen in " .. c.seen_sessions .. " sessions", tone = "muted"},
		retired and ui.text{key = "retired", "Retired · No longer available for approval.", tone = "muted", wrap = true},
		details,
		N(ui.row, {key = "actions", gap = 5, wrap = true, role = "toolbar"},
			not retired and ui.button{key = "preview", h = 29, pad = {0, 9}, label = open and "Hide change" or "Review change",
				bg = open and "sel" or "hi", fg = open and "hi" or "text_on_accent", on_press = ui.intent("preview", {id = c.id})},
			open and not retired and ui.button{key = "approve", label = "Approve · A", shortcut = "a", bg = "hi", fg = "text_on_accent", disabled = not approve,
				on_press = approve and deck.act("proposal_approve", {id = c.id}) or nil},
			ui.button{key = "dismiss", label = open and "Dismiss · D" or "Dismiss", shortcut = open and not retired and "d" or nil, disabled = not dismiss,
				on_press = dismiss and deck.act("proposal_dismiss", {id = c.id, remember = not retired}) or nil},
			open and not retired and ui.button{key = "defer", label = "Not now · X", shortcut = "x", disabled = not dismiss,
				on_press = dismiss and deck.act("proposal_dismiss", {id = c.id}) or nil},
			(not dismiss or not retired and not approve) and ui.text{key = "at_mac", "Decide at your Mac · " .. p.host, wrap = true, tone = "muted"}))
end

local function inbox(p, st)
	local active = {}
	for _, c in ipairs(p.inbox.items or {}) do
		if not c.retired and ACTIVE_KINDS[c.kind] then active[#active + 1] = card(p, st, c) end
	end
	local undo = (p.undo.change_id or 0) > 0
	return N(ui.column, {key = "inbox", gap = 8, role = "region", label = "Inbox"},
		undo and N(ui.row, {key = "head", gap = 6, align = "center", wrap = true},
			ui.text{key = "title", #active .. " to decide", weight = "semibold"},
			ui.spacer{key = "gap", grow = 1},
			undo and ui.button{key = "undo", h = 27, pad = {0, 8}, fg = "hi", bg = "selected", label = "Undo last approval", on_press = deck.act("ledger_undo", {change_id = p.undo.change_id})}),
		(p.inbox.error or "") ~= "" and ui.text{key = "error", p.inbox.error, tone = "error", wrap = true, role = "alert", pad = 12, bg = "rail", radius = "radius.md"},
		#active == 0 and ui.text{key = "empty", "Nothing waiting for you", tone = "muted"},
		#active > 0 and ui.column{key = "active", gap = 14, role = "list", table.unpack(active)})
end

-- A reply can replace an unrelated preview in this window. Bind each request to the
-- sequence already on screen, plus the reviewed entity. Render is read-only: derive
-- preview data from the private selector, never from persisted state or a global cache.
local function request(p, command, args)
	return ui.intent("request", {command = command, args = args, seq = p.result.seq or 0})
end

local function reply(p, st, command)
	local r, pending = p.result, st.pending
	if pending and pending.command == command and r.command == command and (r.seq or 0) > pending.seq then
		if not r.ok then return nil, r.error or r.reason or "Command failed" end
		if type(r.data) == "table" then return r.data end
	end
end

-- ---- Memory ----
local function matches(st, x)
	if st.tier ~= "all" and st.tier ~= x.tier or st.kind ~= "all" and st.kind ~= x.kind then return false end
	local hay = table.concat({x.title or x.preview or "", x.kind or "", x.body or x.text or "", x.project or "", x.source or ""}, " "):lower()
	for w in st.query:lower():gmatch("%S+") do if not hay:find(w, 1, true) then return false end end
	return true
end

local function chips(st, key, values)
	local picks = {}
	for _, v in ipairs(values) do
		local active = st[key] == v
		picks[#picks + 1] = ui.button{key = key .. ":" .. v, label = v == "all" and "All " .. key .. "s" or v,
			selected = active, bg = active and (ui.tokens.atlas_sel or "sel") or nil, fg = active and (ui.tokens.atlas_accent or "purple") or "muted",
			on_press = ui.intent(key, {value = v})}
	end
	return ui.row{key = key .. "s", gap = 4, wrap = true, table.unpack(picks)}
end

-- Match memory_write's marker check, including [REDACTED JWT] and [REDACTED PRIVATE KEY].
local function redacted(text) return text:find("[REDACTED", 1, true) ~= nil end

local function note(st, x, web, can_write, strict)
	local approval = web and strict and x.tier == "loaded"
	local show = st.note == x.id
	local body = x.body or x.text or ""
	local masked = redacted(body)
	local edit = st.edit == x.id and not masked
	local function curate(op, to) return deck.act("memory_curate", {op = op, id = x.id, version = x.version, to = to}) end
	local blocked = not can_write or approval or x.locked or x.archived
	local no_curate = web or x.locked or x.archived
	local can_save = edit and not blocked and st.text ~= "" and st.version == x.version and not redacted(st.text)
	return N(ui.column, {key = "note:" .. x.id, gap = 6, pad = 12, bg = "pop", border = "line", radius = "radius.md", role = "listitem"},
		N(ui.row, {key = "head", gap = 6, align = "center", wrap = true},
			ui.badge{key = "tier", x.tier, fg = (ui.tokens.atlas_accent or "purple"), bg = (ui.tokens.atlas_sel or "sel")},
			ui.badge{key = "kind", x.kind, tone = "secondary"},
			ui.text{key = "title", x.title or x.preview or x.id, weight = "semibold", wrap = true, grow = 1},
			x.archived and ui.badge{key = "archived", "Archived", tone = "muted"},
			ui.button{key = "expand", label = show and "Collapse" or "View", on_press = ui.intent("note", {id = x.id})},
			ui.button{key = "lock", label = x.locked and "Unlock" or "Lock", disabled = web or x.archived, on_press = curate(x.locked and "unlock" or "lock")}),
		show and ui.text{key = "metadata", table.concat({x.date or "", x.project or "", x.source or ""}, " · "), tone = "secondary", wrap = true},
		show and ui.text{key = "body", body, wrap = true},
		show and web and ui.text{key = "write_reason", not can_write and "Agent memory is off" or approval and "Strict Safety Dial: approve loaded memory edits at your Mac" or "Saved as an agent write", tone = "muted", wrap = true},
		show and masked and ui.text{key = "redacted", "Contains redacted text — edit in file on disk", tone = "waiting", wrap = true},
		show and edit and ui.field{key = "edit_body", value = st.text, bg = "bg_field", on_change = ui.intent("text")},
		show and N(ui.row, {key = "actions", gap = 5, wrap = true},
			ui.button{key = "edit", label = edit and "Cancel" or "Edit", disabled = blocked or masked,
				on_press = not blocked and not masked and ui.intent("edit", {id = x.id, text = body, version = x.version}) or nil},
			edit and ui.button{key = "save_note", label = "Save", disabled = not can_save, on_press = can_save and ui.intent("save_note") or nil},
			not edit and ui.button{key = "archive", label = "Archive", disabled = no_curate, on_press = curate("archive")},
			not edit and ui.button{key = "move", label = x.tier == "loaded" and "Move to recall" or "Load into memory", disabled = no_curate,
				on_press = curate("move", x.tier == "loaded" and "recall" or "memory")}))
end

local function memory(p, st)
	local m, web = p.memory, p.allowed.memory_curate == false
	local enabled = m.atlas_learns == true and not m.learning_paused
	local allowed = p.allowed
	local page, err = reply(p, st, "memory_list")
	local notes, seen = {}, {}
	for _, list in ipairs({m.recent or {}, page and page.items or {}}) do
		for _, x in ipairs(list) do
			if not seen[x.id] and matches(st, x) then notes[#notes + 1] = note(st, x, web, not web or allowed.memory_write == true, p.strict_memory) end
			seen[x.id] = true
		end
	end
	local cursor = page or m
	local caps = m.capacities or {}
	return N(ui.column, {key = "memory", gap = 8, role = "region", label = "Memory"},
		N(ui.row, {key = "switches", gap = 8, wrap = true},
			ui.toggle{key = "agent-memory", label = "Agent memory", on = enabled, disabled = not allowed.set_atlas_learns, on_toggle = deck.act("set_atlas_learns", {on = not enabled})},
			ui.toggle{key = "recall", label = "Prompt recall", on = m.prompt_recall, disabled = not allowed.set_prompt_recall or not enabled, on_toggle = deck.act("set_prompt_recall", {on = not m.prompt_recall})},
			ui.toggle{key = "cross", label = "Cross-project search", on = m.cross_project, disabled = not allowed.set_memory_cross_project, on_toggle = deck.act("set_memory_cross_project", {on = not m.cross_project})},
			not allowed.set_atlas_learns and ui.text{key = "here", "Edit at your Mac · " .. p.host, tone = "muted"}),
		not enabled and ui.text{key = "recall-hint", "Turn on Agent memory to use prompt recall.", tone = "waiting", wrap = true},
		ui.text{key = "stats", (m.total or 0) .. " notes · USER.md " .. (caps.user_used or 0) .. "/" .. (caps.user_cap or 0) .. " · MEMORY.md " .. (caps.memory_used or 0) .. "/" .. (caps.memory_cap or 0)
			.. " · transcripts kept " .. ((m.fts_retention_days or 0) == 0 and "forever" or (m.fts_retention_days .. " days")), tone = "muted", wrap = true},
		N(ui.row, {key = "index", gap = 6, wrap = true, align = "center"},
			m.indexing and ui.badge{key = "indexing", "Indexing…", tone = "running"},
			ui.button{key = "rebuild", h = 27, pad = {0, 8}, label = "Rebuild index", disabled = m.indexing, on_press = deck.act("memory_rebuild", {async = true})}),
		ui.field{key = "search", bg = "bg_field", value = st.query, placeholder = "Search notes", on_change = ui.intent("query")},
		N(ui.row, {key = "remember", gap = 4, wrap = true, align = "center"},
			ui.field{key = "text", bg = "bg_field", value = st.remember, placeholder = "Remember…", grow = 1, on_change = ui.intent("remember")},
			ui.button{key = "save", h = 27, pad = {0, 8}, fg = "hi", bg = "sel", label = "Remember", disabled = st.remember == "", on_press = deck.act("remember", {text = st.remember})}),
		(m.error or "") ~= "" and ui.text{key = "error", m.error, tone = "error", wrap = true},
		chips(st, "tier", {"all", "loaded", "recall"}),
		chips(st, "kind", {"all", "user", "memory", "fact", "preference", "lesson", "project"}),
		ui.column{key = "notes", gap = 7, role = "list", table.unpack(notes)},
		err and ui.text{key = "page_error", err, tone = "error", wrap = true},
		cursor.has_more and (cursor.next_cursor or "") ~= "" and ui.button{key = "more", label = "Load more", disabled = allowed.memory_list == false,
			on_press = request(p, "memory_list", {after = cursor.next_cursor})},
		#notes == 0 and ui.text{key = "empty", st.query ~= "" and "No notes match" or "No notes yet", tone = "muted"})
end

-- ---- Ship's Log ----
-- The sandbox has no OS clock. Convert Unix seconds to a UTC civil date using
-- March-based years, so leap day falls at the end of each 400-year cycle.
local function timestamp(ts)
	local days = ts // 86400 + 719468
	local era, day = days // 146097, days % 146097
	local y = (day - day // 1460 + day // 36524 - day // 146096) // 365
	day = day - (365 * y + y // 4 - y // 100)
	local m = (5 * day + 2) // 153
	return string.format("%04d-%02d-%02d · %02d:%02d UTC", era * 400 + y + (m >= 10 and 1 or 0),
		(m + 2) % 12 + 1, day - (153 * m + 2) // 5 + 1, ts // 3600 % 24, ts // 60 % 60)
end

local function controls(p)
	return N(ui.row, {key = "safety", gap = 8, pad = 10, bg = "rail", radius = "radius.md", border = "line", wrap = true, role = "group", label = "Safety"},
		ui.button{key = "safety_link", label = "Settings › Safety →", fg = (ui.tokens.atlas_accent or "purple"), on_press = deck.act("set_focus", {widget = "settings"})},
		ui.button{key = "check", h = 27, pad = {0, 8}, label = "Check integrity", on_press = deck.act("ledger_check", {})})
end

local function ship_log(p, st)
	local lg, web = p.log, p.web
	local rows = {}
	for i, entry in ipairs(st.dismissed and p.dismissed or {}) do
		rows[#rows + 1] = ui.column{key = "dismissed:" .. i, gap = 5, pad = 10, bg = "pop", border = "line", radius = "radius.md",
			ui.text{key = "time", timestamp(entry.created_ts or 0), tone = "muted"},
			ui.text{key = "summary", entry.summary, weight = "medium", wrap = true},
			ui.text{key = "reason", entry.reason or "", tone = "secondary", wrap = true}}
	end
	for _, c in ipairs(not st.dismissed and lg.items or {}) do
		if st.log_kind == "all" or c.kind == st.log_kind then
			rows[#rows + 1] = N(ui.column, {key = "change:" .. c.change_id, gap = 5, pad = {9, 12}, bg = "pop", border = "line", radius = "radius.md", role = "listitem", label = c.summary},
				N(ui.row, {key = "head", gap = 6, align = "center", wrap = true},
					(c.ts or 0) > 0 and ui.badge{key = "time", timestamp(c.ts), tone = "secondary"},
					ui.badge{key = "actor", c.actor ~= "" and c.actor or "unknown", tone = c.actor == "user" and "secondary" or "accent"},
					ui.badge{key = "kind", c.kind, tone = "muted"},
					ui.text{key = "action", c.action, tone = "secondary"},
					ui.text{key = "entry", c.entry, tone = "secondary", wrap = true},
					ui.spacer{key = "gap", grow = 1},
					ui.text{key = "id", "#" .. c.change_id, tone = "muted"},
					(c.ts or 0) > 0 and ui.button{key = "since", label = "Undo since", desc = "Undo all changes since this time", disabled = web,
						on_press = not web and ui.intent("undo_since", {ts = c.ts, id = c.change_id}) or nil},
					c.undoable and ui.button{key = "undo", h = 27, pad = {0, 8}, fg = "hi", bg = "selected", label = "Undo", on_press = deck.act("ledger_undo", {change_id = c.change_id})}),
				(c.summary or "") ~= "" and ui.text{key = "summary", c.summary, weight = "medium", wrap = true},
				not web and st.undo_since and st.undo_id == c.change_id and st.undo_since == c.ts and ui.row{key = "confirm", gap = 6, wrap = true,
					ui.text{key = "warning", "Undo every change since " .. timestamp(c.ts) .. "? This can't be redone.", tone = "waiting", wrap = true},
					ui.button{key = "confirm_undo", label = "Confirm Undo", on_press = ui.intent("confirm_undo", {ts = c.ts})},
					ui.button{key = "cancel", label = "Cancel", on_press = ui.intent("undo_since")}})
		end
	end
	local kinds = {}
	for _, k in ipairs(LOG_KINDS) do
		kinds[#kinds + 1] = ui.tab{key = "kind:" .. k, h = 27, pad = {0, 8}, label = k == "all" and "All" or k, active = st.log_kind == k, bg = st.log_kind == k and "sel" or nil, on_press = ui.intent("log_kind", {kind = k})}
	end
	local adopted = {}
	for _, a in ipairs(not st.dismissed and lg.adoptions or {}) do
		adopted[#adopted + 1] = N(ui.row, {key = "adoption:" .. a.id, gap = 6, align = "center", wrap = true, role = "listitem", label = a.name},
			ui.badge{key = "kind", a.kind, tone = "muted"},
			ui.text{key = "name", a.name, weight = "medium"},
			ui.text{key = "harness", a.harness, tone = "secondary"},
			a.restored and ui.badge{key = "restored", "Restored", tone = "muted"},
			not a.restored and ui.button{key = "restore", h = 27, pad = {0, 8}, label = "Restore", disabled = web, on_press = deck.act("adoption_restore", {id = a.id})})
	end
	return N(ui.column, {key = "log", gap = 8, role = "region", label = "Ship's Log"},
		controls(p),
		ui.toggle{key = "dismissed", label = "Dismissed · " .. #p.dismissed, on = st.dismissed, on_toggle = ui.intent("dismissed")},
		not st.dismissed and ui.scroll{key = "kinds", axis = "x", ui.tabs{key = "list", label = "Kind", table.unpack(kinds)}},
		(lg.error or "") ~= "" and ui.text{key = "error", lg.error, tone = "error", wrap = true, role = "alert"},
		ui.column{key = "changes", gap = 7, role = "list", table.unpack(rows)},
		#rows == 0 and ui.text{key = "empty", "No changes recorded", tone = "muted"},
		#adopted > 0 and ui.text{key = "adoptions_title", "Adopted", weight = "semibold"},
		#adopted > 0 and ui.column{key = "adoptions", gap = 2, role = "list", table.unpack(adopted)})
end

local pages = {chat = chat, inbox = inbox, memory = memory, log = ship_log}
local function body(p, st, compact)
	local sec = p.target or (p.want ~= "" and p.want_serial ~= st.seen and p.want or st.section)
	if not pages[sec] then sec = "inbox" end -- old Tools, Jobs and Mods menu requests
	local tabs, title = {}, ""
	for _, item in ipairs(SECTIONS) do
		local active = sec == item.id
		if active then title = item.name end
		tabs[#tabs + 1] = ui.tab{key = "section:" .. item.id, h = 36, pad = {0, compact and 6 or 11},
			label = item.name,
			active = active, icon = item.id == "chat" and "file_shell" or nil, fg = (active or item.id == "inbox" and p.pending > 0) and (ui.tokens.atlas_accent or "purple") or "muted",
			on_press = ui.intent("section", {id = item.id, serial = p.want_serial, direct = p.target ~= nil})}
		if item.id == "inbox" and p.pending > 0 then
			tabs[#tabs + 1] = ui.badge{key = "pending", tostring(p.pending), fg = ui.tokens.atlas_accent or "purple", bg = ui.tokens.atlas_sel or "sel"}
		end
	end
	return N(ui.column, {key = "atlas", bg = "bg", grow = 1, role = "main", label = "Atlas"},
		ui.row{key = "header", h = 46, pad = {0, 14}, gap = 9, align = "center", bg = (ui.tokens.atlas_bg or "rail"), border = (ui.tokens.atlas_line or "line"),
			ui.text{key = "name", "✦  " .. p.name, weight = "semibold", fg = (ui.tokens.atlas_accent or "purple")},
			ui.text{key = "divider", "/", tone = "muted"},
			ui.text{key = "section", sec == "chat" and "Across projects" or title, weight = "semibold", w = "grow", clip = true},
			ui.button{key = "back", label = compact and "←" or "←  " .. p.back, h = 29, max_w = 240, clip = true, border = (ui.tokens.atlas_line or "line"), on_press = ui.intent("back", {focus = p.focus})},
			ui.button{key = "settings", icon = "sliders", h = 29, pad = {0, 6}, on_press = deck.act("set_focus", {widget = "settings"})},
			not compact and ui.button{key = "inspector", icon = p.right and "sidebar_right_on" or "sidebar_right", h = 29, pad = {0, 6}, on_press = deck.act("set_layout", {right_open = not p.right})} or false},
		ui.scroll{key = "sections", axis = "x", ui.tabs{key = "list", label = "Atlas", table.unpack(tabs)}},
		ui.separator{key = "section_line"},
		p.notes ~= "" and ui.text{key = "notes_warning", p.notes, pad = 8, role = "alert", tone = "waiting", wrap = true},
		sec == "chat" and chat(p) or ui.scroll{key = "content", grow = 1,
			ui.column{key = "page", pad = compact and 10 or {24, 28}, gap = 12,
				ui.text{key = "eyebrow", "ATLAS  ·  ACROSS PROJECTS", fg = "muted", weight = "medium"},
				ui.text{key = "heading", title, weight = "bold", role = "heading"}, pages[sec](p, st),
				sec == "log" and ui.row{key = "links", gap = 6, wrap = true,
					ui.button{key = "tools_link", label = "All workspace tools →", fg = "atlas_accent", on_press = deck.act("set_left_tab", {tab = "inventory", keep_layout = true})},
					ui.button{key = "jobs_link", label = "All jobs →", fg = "atlas_accent", on_press = deck.act("set_left_tab", {tab = "all_jobs", keep_layout = true})}} or false}})
end

return ui.component{
	id = "deckhand.atlas",
	state = {schema = 1, defaults = {section = "chat", seen = 0, preview = "", query = "", remember = "", log_kind = "all",
		tier = "all", kind = "all", dismissed = false}, persist = {"section", "seen"}},
	select = function(v)
		local a, w = v.atlas or {}, v.window or {}
		local status, desk = a.status or {}, v.status or {}
		local back = "Back to desk"
		for _, s in ipairs((v.sessions or {}).open or {}) do
			if s.id == (desk.return_session or desk.current_session) and not s.home and (s.title or "") ~= "" then back = s.title; break end
		end
		return {
			back = back, right = desk.right_open ~= false, allowed = desk.allowed or {}, host = desk.host_name or "Deckhand host",
			focus = desk.focus_widget == "atlas", target = desk.focus_widget == "atlas" and desk.focus_target or nil, want = w.atlas_section or "", want_serial = (w.boot or "") .. ":" .. (w.atlas_serial or 0), result = w.last_result or {},
			name = a.name or "Atlas", tab = a.tab or 0, pending = status.pending_proposals or a.pending or 0,
			notes = a.notes_warning or "", dismissed = a.dismissed_log or {},
			inbox = a.inbox or {}, undo = a.undo or {},
			memory = a.memory or {}, strict_memory = (a.safety or {}).dial_atlas_memory == "strict", log = a.log or {},
			web = (v.client or {}).platform == "web",
		}
	end,
	render = function(p, st, ctx) return body(p, st, ctx.profile == "compact") end,
	intents = {
		back = function(st, a)
			-- Menu deep links can show Atlas without ever opening the Home session.
			st.pending, st.undo_since = nil, nil
			if a.focus then deck.actions.dispatch(deck.act("set_focus", {widget = ""})) end
			deck.actions.dispatch(deck.act("set_home", {open = false}))
		end,
		section = function(st, a)
			st.section, st.pending, st.undo_since = a.id, nil, nil
			st.seen = a.serial
			if a.direct then deck.actions.dispatch(deck.act("set_focus", {widget = "atlas"})) end
		end,
		request = function(st, a)
			st.pending = a
			deck.actions.dispatch(deck.act(a.command, a.args))
		end,
		close = function(st) st.pending = nil end,
		preview = function(st, a) st.preview = st.preview == a.id and "" or a.id end,
		query = function(st, a) st.query = a.value or "" end,
		tier = function(st, a) st.tier = a.value end,
		kind = function(st, a) st.kind = a.value end,
		note = function(st, a) st.note, st.edit = st.note ~= a.id and a.id or nil, nil end,
		edit = function(st, a) st.edit, st.text, st.version = st.edit ~= a.id and a.id or nil, a.text, a.version end,
		text = function(st, a) st.text = a.value or "" end,
		save_note = function(st)
			if not st.edit or redacted(st.text) then return end
			deck.actions.dispatch(deck.act("memory_write", {op = "update", id = st.edit, version = st.version, text = st.text}))
			st.edit = nil
		end,
		remember = function(st, a) st.remember = a.value or "" end,
		undo_since = function(st, a) st.undo_since, st.undo_id = a.ts, a.id end,
		confirm_undo = function(st, a)
			if not st.undo_since or st.undo_since ~= a.ts then return end
			deck.actions.dispatch(deck.act("ledger_undo", {since_ts = st.undo_since}))
			st.undo_since, st.undo_id = nil, nil
		end,
		log_kind = function(st, a) st.log_kind, st.undo_since = a.kind, nil end,
		dismissed = function(st) st.dismissed, st.undo_since = not st.dismissed, nil end,
	},
}
