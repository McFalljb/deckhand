-- Atlas keeps the Home terminal and three review surfaces. Settings and Jobs live at their own destinations.
-- Atlas has no IDE: the tabs opened in its Home session (shells, browsers, files, Markdown
-- previews, an agent's desk_show) follow the sections in its tab bar, and the one in front
-- stands in for the section's page.
local kit = ui.kit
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
local KIND = {shell = "Shell", editor = "Editor", markdown = "Markdown", browser = "Browser", app = "App", claude = "Claude Code", changes = "Changes", pi = "pi"}
local SURFACE = {shell = "terminal", pi = "terminal", claude = "terminal", editor = "editor", browser = "browser",
	app = "app", markdown = "markdown", changes = "diff"}

-- ---- A tab opened in Atlas ----
local function opened(p, t)
	local kind = SURFACE[t.kind] or "terminal"
	-- A Changes tab in a browser: this device's selected unified diff, as the Session canvas draws it
	-- (root.lua), never the native window's diff surface
	if kind == "diff" and p.web then
		local f = p.change
		local notice = not f and "Select a changed file" or f.diff_loading and "Loading diff…" or f.diff_notice
		return ui.column{key = "diff", grow = 1, min_w = 200, min_h = 120,
			notice and notice ~= "" and ui.text{key = "notice", notice, tone = "muted", pad = {12, 16}, wrap = true} or false,
			f and (f.diff or "") ~= "" and ui.scroll{key = "diff_scroll", grow = 1,
				ui.diff{key = "selected_diff", view = f.diff, w = "grow"}} or false}
	end
	return ui.surface{key = kind, kind = kind, view = "tab:" .. t.id, grow = 1, min_w = 200, min_h = 160}
end

-- ---- Chat ----
local function chat(p)
	if p.tab > 0 then
		return ui.surface{key = "terminal", kind = "terminal", view = "tab:" .. p.tab, grow = 1, min_w = 200, min_h = 160}
	end
	return ui.column{key = "start", grow = 1, gap = 8, align = "center", justify = "center", role = "status", label = "Atlas is not running",
		ui.text{key = "title", p.name .. " is not running", weight = "semibold"},
		ui.text{key = "hint", "Start " .. p.name .. " to chat here", tone = "secondary"},
		kit.button{key = "start", label = "Start " .. p.name, on_press = deck.act("start_home", {})},
	}
end

-- ---- Inbox ----
-- Count the same decisions we render, not the source inventories. A draft can
-- independently need its sibling files trusted. Native discoveries never do.
local function reviews(a, settings)
	local q = {proposals = {}, drafts = {}, assets = {}, mods = {}, overlays = {}}
	for _, c in ipairs((a.inbox or {}).items or {}) do
		if not c.retired and ACTIVE_KINDS[c.kind] then q.proposals[#q.proposals + 1] = c end
	end
	for _, x in ipairs(settings.skills or {}) do
		if x.source == "deckhand" and x.status ~= "archived" then
			if x.status == "draft" then q.drafts[#q.drafts + 1] = x end
			if x.trusted == false then q.assets[#q.assets + 1] = x end
		end
	end
	for _, m in ipairs((a.mods or {}).items or {}) do
		-- Reject holds the whole mod disabled; the candidate remains on the Mods page.
		if not m.archived and m.hold ~= "disabled" and m.waiting_approval then
			q.mods[#q.mods + 1] = m
		end
	end
	for _, x in ipairs(settings.harness_overlays or {}) do
		if x.status == "pending" then q.overlays[#q.overlays + 1] = x end
	end
	local proposals = (a.inbox or {}).items and #q.proposals or (a.status or {}).pending_proposals or a.pending or 0
	return q, proposals + #q.drafts + #q.assets + #q.mods + #q.overlays
end

local function link(name, widget)
	return kit.button{key = "settings", label = "Open in " .. name .. " →", intent = "quiet", fg = "atlas_accent",
		on_press = deck.act("set_focus", {widget = widget})}
end

local function card(p, st, c)
	local approve = p.local_user and p.allowed.proposal_approve ~= false
	local dismiss = p.local_user and p.allowed.proposal_dismiss ~= false
	local retired = c.retired or not ACTIVE_KINDS[c.kind]
	local open = st.preview == c.id
	local details
	if open and not retired then
		local kids = {}
		if (c.preview or "") ~= "" then kids[#kids + 1] = ui.text{key = "change", c.preview, wrap = true} end
		if (c.custom or "") ~= "" then kids[#kids + 1] = ui.text{key = "custom", "Runs " .. c.custom, wrap = true} end
		if (c.conflict or "") ~= "" then kids[#kids + 1] = ui.text{key = "conflict", c.conflict, tone = "waiting", wrap = true} end
		details = ui.column{key = "details", gap = 4, pad = 12, bg = "bg_field", radius = "radius.md", table.unpack(kids)}
	end
	return N(kit.card, {key = "card:" .. c.id, w = "grow", role = "listitem", label = c.summary},
		ui.text{key = "origin", ((c.scope or "") ~= "" and c.scope or "Across projects") .. " · " .. (c.provenance or "Atlas")
			.. " · " .. ((c.target or "") ~= "" and c.target or KIND_NAMES[c.kind] or c.kind), tone = "secondary", wrap = true},
		ui.text{key = "summary", c.summary ~= "" and c.summary or c.id, weight = "semibold", fg = retired and "text_secondary" or "text", wrap = true},
		open and (c.why or "") ~= "" and ui.text{key = "why", c.why, tone = "secondary", wrap = true},
		open and (c.seen_sessions or 0) > 1 and ui.text{key = "seen", "Seen in " .. c.seen_sessions .. " sessions", tone = "secondary"},
		retired and ui.text{key = "retired", "Retired · No longer available for approval.", tone = "secondary", wrap = true},
		details,
		N(kit.toolbar, {key = "actions", label = "Review change"},
			not retired and kit.button{key = "preview", icon = open and "chevron_down" or "chevron_right", label = open and "Hide change" or "Review change",
				intent = "quiet", fg = "atlas_accent", on_press = ui.intent("preview", {id = c.id})},
			kit.button{key = "dismiss", intent = "quiet", label = open and "Dismiss · D" or "Dismiss", shortcut = open and not retired and "d" or nil, disabled = not dismiss,
				on_press = dismiss and deck.act("proposal_dismiss", {id = c.id, remember = not retired}) or nil},
			open and not retired and kit.button{key = "defer", intent = "quiet", label = "Not now · X", shortcut = "x", disabled = not dismiss,
				on_press = dismiss and deck.act("proposal_dismiss", {id = c.id}) or nil},
			open and not retired and kit.button{key = "approve", label = "Approve · A", shortcut = "a", intent = "primary", disabled = not approve,
				on_press = approve and deck.act("proposal_approve", {id = c.id}) or nil},
			link("Safety", "settings:safety"),
			(not dismiss or not retired and not approve) and ui.text{key = "at_mac", "Decide at your Mac · " .. p.host, wrap = true, tone = "secondary"}))
end

local function decision(p, key, label, command, args)
	local enabled = p.local_user and p.allowed[command] ~= false
	return kit.button{key = key, label = label, disabled = not enabled,
		on_press = enabled and deck.act(command, args) or nil}
end

local function review(key, title, detail, ...)
	return N(kit.card, {key = key, w = "grow", role = "listitem", label = title},
		ui.text{key = "title", title, weight = "semibold", wrap = true},
		(detail or "") ~= "" and ui.text{key = "detail", detail, tone = "secondary", wrap = true},
		N(kit.toolbar, {key = "actions", label = "Review " .. title}, ...))
end

local function inbox(p, st)
	local groups = {}
	local function group(key, title, rows)
		if #rows == 0 then return end
		groups[#groups + 1] = ui.column{key = key, gap = 8, role = "list", label = title,
			ui.text{key = "heading", title .. " · " .. #rows, weight = "semibold"}, table.unpack(rows)}
	end
	local q = p.reviews
	local rows = {}
	for _, c in ipairs(q.proposals) do rows[#rows + 1] = card(p, st, c) end
	group("proposals", "Agent proposals", rows)
	rows = {}
	for _, x in ipairs(q.drafts) do
		rows[#rows + 1] = review("draft:" .. x.name, x.name, x.description,
			decision(p, "activate", "Activate", "skill_graduate", {name = x.name, expected_version = x.version}),
			decision(p, "archive", "Archive", "skill_write", {op = "archive", name = x.name, expected_version = x.version}),
			link("Skills", "settings:skills"))
	end
	group("drafts", "Draft skills", rows)
	rows = {}
	for _, x in ipairs(q.assets) do
		if st.ignored[x.name] ~= x.version then
			local inspect = st.inspect == x.name
			local trust = p.local_user and p.allowed.skill_trust_assets ~= false
			rows[#rows + 1] = review("assets:" .. x.name, x.name,
				inspect and "Check the files beside " .. (x.path or "SKILL.md") .. " before trusting all current files in this skill." or "New or changed files are not trusted.",
				kit.button{key = inspect and "confirm" or "trust", label = inspect and "Trust current files" or "Inspect & Trust…", disabled = not trust,
					on_press = trust and ui.intent(inspect and "confirm_trust" or "inspect", {name = x.name}) or nil},
				kit.button{key = "ignore", label = "Ignore for now", disabled = not p.local_user,
					on_press = p.local_user and ui.intent("ignore", {name = x.name, version = x.version}) or nil},
				link("Skills", "settings:skills"))
		end
	end
	group("assets", "Skill files", rows)
	rows = {}
	for _, m in ipairs(q.mods) do
		local caps = m.pending_caps or {}
		local detail = m.id .. " · Requests: " .. (#caps > 0 and table.concat(caps, ", ") or "none")
		for _, cap in ipairs(caps) do if cap == "exec" then detail = detail .. " · Can run any command on this Mac" end end
		rows[#rows + 1] = review("mod:" .. m.id, m.name or m.id, detail,
			decision(p, "approve", "Approve", "mod_approve", {id = m.id, hash = m.hash}),
			decision(p, "disable", "Reject & disable mod", "mod_disable", {id = m.id}),
			link("Mods", "settings_mods"))
	end
	group("mods", "Mods", rows)
	rows = {}
	for _, x in ipairs(q.overlays) do
		local content, detail = x.content or {}, {}
		if (content.min_version or "") ~= "" then detail[#detail + 1] = "Minimum version: " .. content.min_version end
		if not p.web then
			if (content.install_cmd or "") ~= "" then detail[#detail + 1] = "Install: " .. content.install_cmd end
			if (content.update_cmd or "") ~= "" then detail[#detail + 1] = "Update: " .. content.update_cmd end
		end
		rows[#rows + 1] = review("overlay:" .. x.id, x.harness .. " · " .. x.row_id, table.concat(detail, "\n"),
			decision(p, "approve", "Approve", "harness_overlay_approve", {overlay_id = x.id}),
			decision(p, "remove", "Remove", "harness_overlay_remove", {overlay_id = x.id}),
			link("Harnesses", "settings:overlays"))
	end
	group("overlays", "Harness install rules", rows)
	return N(ui.column, {key = "inbox", gap = 12, role = "region", label = "Inbox"},
		(p.undo.change_id or 0) > 0 and decision(p, "undo", "Undo last approval", "ledger_undo", {change_id = p.undo.change_id}),
		(p.inbox.error or "") ~= "" and kit.feedback{key = "error", kind = "error", label = "Couldn’t load proposals", detail = p.inbox.error},
		#groups == 0 and (p.inbox.error or "") == "" and kit.feedback{key = "empty", kind = "empty", label = "Nothing waiting for you"},
		#groups > 0 and not p.local_user and ui.text{key = "local", "Make decisions at your Mac · " .. p.host, tone = "secondary", wrap = true},
		table.unpack(groups))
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
		picks[#picks + 1] = kit.button{key = key .. ":" .. v, label = v == "all" and "All " .. key .. "s" or v,
			selected = active, intent = "quiet",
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
	return N(kit.card, {key = "note:" .. x.id, w = "grow", role = "listitem"},
		kit.list_row{key = "head",
			content = ui.column{key = "copy", w = "grow", gap = 4,
				ui.row{key = "badges", gap = 8, wrap = true,
					ui.badge{key = "tier", x.tier, fg = "atlas_accent", bg = "atlas_sel"},
					ui.badge{key = "kind", x.kind, tone = "secondary"},
					x.archived and ui.badge{key = "archived", "Archived", tone = "secondary"} or false},
				ui.text{key = "title", x.title or x.preview or x.id, weight = "semibold", wrap = true}},
			trailing = ui.row{key = "controls", gap = 4,
				kit.button{key = "expand", intent = "quiet", label = show and "Collapse" or "View", on_press = ui.intent("note", {id = x.id})},
				kit.button{key = "lock", intent = "quiet", label = x.locked and "Unlock" or "Lock", disabled = web or x.archived, on_press = curate(x.locked and "unlock" or "lock")}}},
		show and ui.text{key = "metadata", table.concat({x.date or "", x.project or "", x.source or ""}, " · "), tone = "secondary", wrap = true},
		show and ui.text{key = "body", body, wrap = true},
		show and web and ui.text{key = "write_reason", not can_write and "Agent memory is off" or approval and "Strict Safety Dial: approve loaded memory edits at your Mac" or "Saved as an agent write", tone = "secondary", wrap = true},
		show and masked and ui.text{key = "redacted", "Contains redacted text — edit in file on disk", tone = "waiting", wrap = true},
		show and edit and ui.field{key = "edit_body", value = st.text, bg = "bg_field", on_change = ui.intent("text")},
		show and N(ui.row, {key = "actions", gap = 4, wrap = true},
			kit.button{key = "edit", label = edit and "Cancel" or "Edit", disabled = blocked or masked,
				on_press = not blocked and not masked and ui.intent("edit", {id = x.id, text = body, version = x.version}) or nil},
			edit and kit.button{key = "save_note", intent = "primary", label = "Save", disabled = not can_save, on_press = can_save and ui.intent("save_note") or nil},
			not edit and kit.button{key = "archive", label = "Archive", disabled = no_curate, on_press = curate("archive")},
			not edit and kit.button{key = "forget", label = "Forget", disabled = no_curate, on_press = curate("forget")},
			not edit and kit.button{key = "move", label = x.tier == "loaded" and "Move to Recall" or "Move to USER.md", disabled = no_curate,
				on_press = curate("move", x.tier == "loaded" and "recall" or "user")}))
end

-- Timeline data belongs only to the requesting window, not the shared Atlas snapshot.
local function timelines(p, st)
	local data, err = reply(p, st, "memory_timeline")
	local forgotten, failure = reply(p, st, "memory_forget_block")
	local function view(args) return request(p, "memory_timeline", args) end
	local rows = {kit.toolbar{key = "heading", label = "Timelines",
		ui.text{key = "title", "Timelines", weight = "semibold"},
		kit.button{key = "pending", label = "Browse timelines", on_press = view{pending_only = true}}}}
	if err or failure then
		rows[#rows + 1] = ui.text{key = "error", err or failure, tone = "error", wrap = true}
	elseif data and data.scopes then
		rows[#rows + 1] = ui.text{key = "count", data.total_pending .. " pending summaries", tone = "secondary"}
		local counts = {}
		for i, x in ipairs(data.scopes) do
			if x.project_id == 0 and x.scope ~= "atlas" then
				rows[#rows + 1] = kit.button{key = "closed:" .. i, label = x.label .. " · " .. x.pending_count, on_press = view{scope = x.scope}}
			else counts[x.project_id] = x.pending_count end
		end
		local function project(id, label, args)
			rows[#rows + 1] = kit.button{key = "project:" .. id, label = label .. (counts[id] and " · " .. counts[id] or ""), on_press = view(args)}
		end
		project(0, "Atlas", {scope = "atlas"})
		for _, x in ipairs(p.projects) do
			if (x.machine or 0) == 0 then project(x.id, x.label, {project_id = x.id}) end
		end
	elseif data or forgotten then
		local scope = (data or forgotten).scope
		rows[#rows + 1] = ui.text{key = "scope", scope, tone = "secondary", wrap = true}
		if forgotten then
			rows[#rows + 1] = kit.button{key = "refresh", label = "Summary forgotten · Reload timeline", on_press = view{scope = scope}}
		elseif #data.lines == 0 then
			rows[#rows + 1] = ui.text{key = "empty", "No entries yet", tone = "secondary"}
		else
			for _, x in ipairs(data.lines) do
				local range = x.lo .. "-" .. x.hi
				rows[#rows + 1] = N(ui.row, {key = "block:" .. x.lo, gap = 4, wrap = true},
					ui.text{key = "text", x.text, grow = 1, wrap = true},
					x.width > 1 and kit.button{key = "zoom", label = "Zoom " .. range, on_press = view{scope = scope, block = range}},
					x.kind == "summary" and p.allowed.memory_forget_block ~= false and kit.button{key = "forget_block", label = "Forget summary",
						on_press = request(p, "memory_forget_block", {scope = scope, lo = x.lo, width = x.width})})
			end
		end
	end
	return ui.column{key = "timelines", gap = 4, table.unpack(rows)}
end

local function memory(p, st)
	local m, web = p.memory, p.allowed.memory_curate == false
	local enabled = m.atlas_learns == true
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
	local filtered = st.kind ~= "all" or st.tier ~= "all" or st.query ~= ""
	local retention = m.fts_retention_days and (m.fts_retention_days == 0 and "forever" or m.fts_retention_days .. " days") or "not reported"
	return N(ui.column, {key = "memory", gap = 8, role = "region", label = "Memory"},
		N(ui.row, {key = "switches", gap = 8, wrap = true},
			ui.toggle{key = "agent-memory", label = "Agent memory", on = enabled, disabled = not allowed.set_atlas_learns, on_toggle = deck.act("set_atlas_learns", {on = not enabled})},
			ui.toggle{key = "recall", label = "Prompt recall", on = m.prompt_recall, disabled = not allowed.set_prompt_recall or not enabled, on_toggle = deck.act("set_prompt_recall", {on = not m.prompt_recall})},
			not allowed.set_atlas_learns and ui.text{key = "here", "Edit at your Mac · " .. p.host, tone = "secondary"}),
		ui.text{key = "links", "Link projects for shared memory in Project Settings.", tone = "secondary", wrap = true},
		not enabled and ui.text{key = "recall-hint", "Turn on Agent memory to use prompt recall.", tone = "secondary", wrap = true},
		ui.text{key = "stats", (m.total or "Unknown") .. " notes · USER.md " .. (caps.user_used or "?") .. "/" .. (caps.user_cap or "?")
			.. " · Transcript retention: " .. retention, tone = "secondary", wrap = true},
		N(ui.row, {key = "index", gap = 8, wrap = true, align = "center"},
			m.indexing and ui.badge{key = "indexing", "Indexing…", tone = "running"},
			kit.button{key = "rebuild", label = "Rebuild index", disabled = m.indexing, on_press = deck.act("memory_rebuild", {async = true})}),
		not p.web and allowed.memory_timeline ~= false and timelines(p, st),
		kit.toolbar{key = "find", label = "Search and filter notes",
			ui.field{key = "search", label = "Search notes", w = "grow", min_h = 32, bg = "bg_field", value = st.query, placeholder = "Search notes", on_change = ui.intent("query")},
			kit.button{key = "filters", label = "Filters" .. (st.tier ~= "all" and " · " .. st.tier or "") .. (st.kind ~= "all" and " · " .. st.kind or ""), icon = st.filters and "chevron_down" or "chevron_right", on_press = ui.intent("filters")}},
		st.filters and chips(st, "tier", {"all", "loaded", "recall"}),
		st.filters and chips(st, "kind", {"all", "user", "memory", "fact", "preference", "lesson", "project"}),
		N(ui.row, {key = "remember", gap = 4, wrap = true, align = "center"},
			ui.field{key = "text", label = "New note", min_h = 32, bg = "bg_field", value = st.remember, placeholder = "Remember…", grow = 1, on_change = ui.intent("remember")},
			kit.button{key = "save", label = "Remember", disabled = st.remember == "", on_press = deck.act("remember", {text = st.remember})}),
		(m.error or "") ~= "" and ui.text{key = "error", m.error, tone = "error", wrap = true},
		ui.column{key = "notes", gap = 8, role = "list", table.unpack(notes)},
		err and ui.text{key = "page_error", err, tone = "error", wrap = true},
		cursor.has_more and (cursor.next_cursor or "") ~= "" and kit.button{key = "more", label = "Load more", disabled = allowed.memory_list == false,
			on_press = request(p, "memory_list", {after = cursor.next_cursor})},
		#notes == 0 and not err and (m.error or "") == "" and kit.feedback{key = "empty", kind = filtered and "no_matches" or "empty",
			label = filtered and "No notes match" or "No notes yet", action = filtered and kit.button{key = "clear", label = "Clear filters", on_press = ui.intent("clear")} or nil})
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
	return N(ui.row, {key = "safety", gap = 8, pad = 12, bg = "bg_sidebar", radius = "radius.md", border = "border", wrap = true, role = "group", label = "Safety"},
		kit.button{key = "safety_link", label = "Settings › Safety →", fg = "atlas_accent", on_press = deck.act("set_focus", {widget = "settings"})},
		kit.button{key = "check", label = "Check integrity", on_press = deck.act("ledger_check", {})})
end

local function ship_log(p, st)
	local lg, web = p.log, p.web
	local rows = {}
	for i, entry in ipairs(st.dismissed and p.dismissed or {}) do
		rows[#rows + 1] = ui.column{key = "dismissed:" .. i, gap = 4, pad = 12, bg = "bg_elevated", border = "border", radius = "radius.md",
			ui.text{key = "time", timestamp(entry.created_ts or 0), tone = "secondary"},
			ui.text{key = "summary", entry.summary, weight = "medium", wrap = true},
			ui.text{key = "reason", entry.reason or "", tone = "secondary", wrap = true}}
	end
	for _, c in ipairs(not st.dismissed and lg.items or {}) do
		if st.log_kind == "all" or c.kind == st.log_kind then
			rows[#rows + 1] = N(kit.card, {key = "change:" .. c.change_id, w = "grow", role = "listitem", label = c.summary},
				(c.summary or "") ~= "" and ui.text{key = "summary", c.summary, weight = "medium", wrap = true},
				N(ui.row, {key = "head", gap = 8, align = "center", wrap = true},
					(c.ts or 0) > 0 and ui.text{key = "time", timestamp(c.ts), tone = "secondary"},
					ui.text{key = "actor", c.actor ~= "" and c.actor or "unknown", tone = "secondary"},
					ui.badge{key = "kind", c.kind, tone = "secondary"},
					ui.text{key = "action", c.action, tone = "secondary"},
					ui.text{key = "entry", c.entry, tone = "secondary", wrap = true},
					ui.spacer{key = "gap", grow = 1},
					ui.text{key = "id", "#" .. c.change_id, tone = "secondary"}),
				N(kit.toolbar, {key = "actions", label = "Undo change " .. c.change_id},
					(c.ts or 0) > 0 and kit.button{key = "since", label = "Undo since…", intent = "quiet", disabled = web,
						on_press = not web and ui.intent("undo_since", {ts = c.ts, id = c.change_id}) or nil},
					c.undoable and kit.button{key = "undo", label = "Undo", on_press = deck.act("ledger_undo", {change_id = c.change_id})}),
				not web and st.undo_since and st.undo_id == c.change_id and st.undo_since == c.ts and ui.row{key = "confirm", gap = 8, wrap = true,
					ui.text{key = "warning", "Undo every change since " .. timestamp(c.ts) .. "? This can't be redone.", tone = "waiting", wrap = true},
					kit.button{key = "confirm_undo", label = "Confirm undo", intent = "danger", on_press = ui.intent("confirm_undo", {ts = c.ts})},
					kit.button{key = "cancel", label = "Cancel", on_press = ui.intent("undo_since")}})
		end
	end
	local kinds = {}
	for _, k in ipairs(LOG_KINDS) do
		kinds[#kinds + 1] = ui.tab{key = "kind:" .. k, label = k == "all" and "All" or k, active = st.log_kind == k, bg = st.log_kind == k and "sel" or nil, on_press = ui.intent("log_kind", {kind = k})}
	end
	local adopted = {}
	for _, a in ipairs(not st.dismissed and lg.adoptions or {}) do
		adopted[#adopted + 1] = N(ui.row, {key = "adoption:" .. a.id, gap = 8, align = "center", wrap = true, role = "listitem", label = a.name},
			ui.badge{key = "kind", a.kind, tone = "secondary"},
			ui.text{key = "name", a.name, weight = "medium"},
			ui.text{key = "harness", a.harness, tone = "secondary"},
			a.restored and ui.badge{key = "restored", "Restored", tone = "secondary"},
			not a.restored and kit.button{key = "restore", label = "Restore", disabled = web, on_press = deck.act("adoption_restore", {id = a.id})})
	end
	return N(ui.column, {key = "log", gap = 8, role = "region", label = "Ship's Log"},
		controls(p),
		web and ui.text{key = "here", "Undo a series of changes or restore files at your Mac · " .. p.host, wrap = true, tone = "secondary"},
		ui.toggle{key = "dismissed", label = "Dismissed · " .. #p.dismissed, on = st.dismissed, on_toggle = ui.intent("dismissed")},
		not st.dismissed and ui.scroll{key = "kinds", axis = "x", ui.tabs{key = "list", label = "Kind", table.unpack(kinds)}},
		(lg.error or "") ~= "" and ui.text{key = "error", lg.error, tone = "error", wrap = true, role = "alert"},
		ui.column{key = "changes", gap = 8, role = "list", table.unpack(rows)},
		#rows == 0 and (lg.error or "") == "" and kit.feedback{key = "empty", kind = "empty", label = st.dismissed and "No dismissed entries" or st.log_kind == "all" and "No changes recorded" or "No matching changes"},
		#adopted > 0 and ui.text{key = "adoptions_title", "Adopted", weight = "semibold"},
		#adopted > 0 and ui.column{key = "adoptions", gap = 2, role = "list", table.unpack(adopted)})
end

local pages = {chat = chat, inbox = inbox, memory = memory, log = ship_log}
local function body(p, st, compact)
	local sec = p.target or (p.want ~= "" and p.want_serial ~= st.seen and p.want or st.section)
	if not pages[sec] then sec = "inbox" end -- old Tools, Jobs and Mods menu requests
	local shown = p.shown
	local pending = p.pending
	for _, x in ipairs(p.reviews.assets) do if st.ignored[x.name] == x.version then pending = pending - 1 end end
	local tabs, title = {}, ""
	for _, item in ipairs(SECTIONS) do
		local active = not shown and sec == item.id
		if sec == item.id then title = item.name end
		tabs[#tabs + 1] = ui.tab{key = "section:" .. item.id, min_h = 32, pad = {0, compact and 8 or 12},
			label = item.name,
			active = active, icon = item.id == "chat" and "file_shell" or nil, fg = (active or item.id == "inbox" and pending > 0) and "atlas_accent" or "text_secondary",
			on_press = ui.intent("section", {id = item.id, serial = p.want_serial, direct = p.target ~= nil, leave = shown and p.main ~= 0 and p.main or nil})}
		if item.id == "chat" and not compact and p.home ~= 0 and p.tab > 0 then
			tabs[#tabs + 1] = kit.icon_button{key = "restart", icon = "refresh", dense = true, fg = "text_secondary", focus_order = -1,
				label = "Restart " .. p.name,
				on_press = deck.act("restart_session", {session = p.home, tab_id = p.tab})}
		end
		if item.id == "inbox" and pending > 0 then
			tabs[#tabs + 1] = ui.badge{key = "pending", tostring(pending), fg = "atlas_accent", bg = "atlas_sel"}
		end
	end
	for _, t in ipairs(p.opened) do
		local name = (t.title or "") ~= "" and t.title or KIND[t.kind] or t.kind
		local active = shown ~= nil and shown.id == t.id
		if active then title = name end
		tabs[#tabs + 1] = ui.tab{key = "tab:" .. t.id, min_h = 32, pad = {0, compact and 8 or 12}, label = name,
			active = active, fg = active and "atlas_accent" or "text_secondary", on_press = deck.act("focus_tab", {tab_id = t.id})}
		tabs[#tabs + 1] = kit.icon_button{key = "close:" .. t.id, icon = "close", dense = true, label = "Close tab: " .. name,
			on_press = deck.act("close_tab", {tab_id = t.id})}
	end
	return N(ui.column, {key = "atlas", bg = "bg_app", grow = 1, role = "main", label = "Atlas"},
		ui.row{key = "header", min_h = 46, pad = {0, 12, 0, p.clearance and 48 or 12}, gap = 8, align = "center", bg = "atlas_bg", border = "atlas_line",
			ui.icon{key = "mark", name = "atlas", fg = "atlas_accent"}, ui.text{key = "name", p.name, weight = "semibold", fg = "atlas_accent"},
			ui.text{key = "divider", "/", tone = "secondary"},
			ui.text{key = "section", not shown and sec == "chat" and "Across projects" or title, weight = "semibold", w = "grow", clip = true},
			kit.button{key = "back", label = "← Back", ui.tooltip{key = "tip", p.back}, border = "atlas_line", on_press = ui.intent("back", {focus = p.focus})},
			kit.icon_button{key = "settings", label = "Open settings", icon = "sliders", on_press = deck.act("set_focus", {widget = "settings"})},
			not compact and kit.icon_button{key = "inspect_ui", label = "Inspect UI · point at an element or region", icon = "compose", dense = true, fg = "text_secondary",
				on_press = ui.intent("inspect_ui", {web = p.web})} or false,
			not compact and (p.sheet or not p.right) and kit.icon_button{key = "inspector", label = "Show Inspector", icon = "sidebar_right",
				on_press = p.sheet and deck.act("set_focus", {widget = "inspector"}) or deck.act("set_layout", {right_open = true})} or false},
		ui.row{key = "tab_bar", align = "center", bg = "atlas_bg",
			ui.scroll{key = "sections", axis = "x", grow = 1, ui.tabs{key = "list", label = "Atlas", table.unpack(tabs)}}},
		ui.separator{key = "section_line"},
		p.notes ~= "" and ui.text{key = "notes_warning", p.notes, pad = 8, role = "alert", tone = "waiting", wrap = true},
		shown and opened(p, shown) or sec == "chat" and chat(p) or ui.scroll{key = "content", grow = 1,
			ui.column{key = "page", pad = compact and 12 or 16, gap = 12,
				kit.title{key = "heading", label = sec == "inbox" and "Waiting on you" or title}, pages[sec](p, st),
				sec == "log" and ui.row{key = "links", gap = 8, wrap = true,
					kit.button{key = "tools_link", label = "Compare projects’ tools →", fg = "atlas_accent", on_press = deck.act("set_left_tab", {tab = "inventory", keep_layout = true})},
					kit.button{key = "jobs_link", label = "All jobs →", fg = "atlas_accent", on_press = deck.act("set_left_tab", {tab = "all_jobs", keep_layout = true})}} or false}})
end

return ui.component{
	id = "deckhand.atlas",
	state = {schema = 1, defaults = {section = "chat", seen = 0, preview = "", query = "", remember = "", log_kind = "all",
		tier = "all", kind = "all", dismissed = false, ignored = {}}, persist = {"section", "seen"}},
	select = function(v)
		local a, w = v.atlas or {}, v.window or {}
		local local_window = v.client.caps.local_window == true
		local settings, desk = v.settings or {}, v.status or {}
		local queue, pending = reviews(a, settings)
		local back = "Back to desk"
		for _, s in ipairs((v.sessions or {}).open or {}) do
			if s.id == (desk.return_session or desk.current_session) and not s.home and (s.title or "") ~= "" then back = s.title; break end
		end
		-- the Home session's own tabs: its pinned ones are the sections; the rest follow them, and
		-- the one in front (Atlas on screen) takes the page
		local home, main, opened, shown = (v.sessions or {}).home or 0, 0, {}, nil
		for _, t in ipairs((v.tabs or {}).items or {}) do
			if home ~= 0 and t.session == home then
				if t.pinned then
					if main == 0 then main = t.id end
				elseif t.kind ~= "atlas_view" then
					opened[#opened + 1] = t
					if desk.current_session == home and t.id == desk.active_tab then shown = t end
				end
			end
		end
		local change
		local changes = (v.files or {}).changes or {}
		if shown and shown.kind == "changes" and changes.selected == shown.id then
			for _, f in ipairs(changes.files or {}) do if f.selected then change = f; break end end
		end
		return {
			home = home, main = main, opened = opened, shown = shown, change = change,
			back = back, clearance = local_window and desk.left_open == false, right = desk.right_open ~= false, sheet = (v.client.width_class or "wide") ~= "wide",
			allowed = desk.allowed or {}, host = desk.host_name or "Deckhand host",
			focus = desk.focus_widget == "atlas", target = desk.focus_widget == "atlas" and desk.focus_target or nil, want = w.atlas_section or "", want_serial = (w.boot or "") .. ":" .. (w.atlas_serial or 0), result = w.last_result or {},
			name = a.name or "Atlas", tab = a.tab or 0, pending = pending, reviews = queue,
			local_user = local_window and settings.can_manage_tools ~= false,
			notes = a.notes_warning or "", dismissed = a.dismissed_log or {},
			inbox = a.inbox or {}, undo = a.undo or {},
			projects = (v.workspaces or {}).items or {}, memory = a.memory or {}, strict_memory = (a.safety or {}).dial_atlas_memory == "strict", log = a.log or {},
			web = not local_window,
		}
	end,
	render = function(p, st, ctx) return body(p, st, ctx.profile == "compact") end,
	intents = {
		inspect_ui = function(_, a)
			if not a.web then deck.actions.dispatch{kind = "native", action = "inspect_ui"} end
		end,
		back = function(st, a)
			-- Menu deep links can show Atlas without ever opening the Home session.
			st.pending, st.undo_since = nil, nil
			if a.focus then deck.actions.dispatch(deck.act("set_focus", {widget = ""})) end
			deck.actions.dispatch(deck.act("set_home", {open = false}))
		end,
		section = function(st, a)
			st.section, st.pending, st.undo_since = a.id, nil, nil
			st.ignored, st.inspect = {}, nil
			st.seen = a.serial
			if a.direct then deck.actions.dispatch(deck.act("set_focus", {widget = "atlas"})) end
			-- a tab opened in Atlas is in front: the section takes the page back (Chat's tab in front)
			if a.leave then deck.actions.dispatch(deck.act("focus_tab", {tab_id = a.leave})) end
		end,
		request = function(st, a)
			st.pending = a
			deck.actions.dispatch(deck.act(a.command, a.args))
		end,
		close = function(st) st.pending = nil end,
		inspect = function(st, a) st.inspect = a.name end,
		confirm_trust = function(st, a)
			if st.inspect ~= a.name then return end
			st.inspect = nil
			deck.actions.dispatch(deck.act("skill_trust_assets", {name = a.name}))
		end,
		ignore = function(st, a) st.ignored[a.name], st.inspect = a.version, nil end,
		preview = function(st, a) st.preview = st.preview == a.id and "" or a.id end,
		filters = function(st) st.filters = not st.filters end,
		clear = function(st) st.query, st.tier, st.kind = "", "all", "all" end,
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
