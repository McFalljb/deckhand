-- deckhand.atlas: the Atlas Control Center (D10). One page with its own sections:
--   Chat: Atlas's own pi (the Home session's terminal, a ui.surface), or Start Atlas;
--   Inbox: the active cards (fix_brief, policy, customization): Approve, Dismiss, Dismiss and
--     never suggest again, Preview, and Undo of the last approval (its ledger change). Every other
--     kind is a retired legacy card (#619-#621): it says so and can only be dismissed;
--   Insights: Cases (open, muted, closed) with Investigate, Mute, Unmute, Resolve, Draft issue and
--     the Fix Session preview (ordinary, and in an isolated worktree at this Mac), and Loop v4
--     Findings with the actions the core lists for each;
--   Memory: the recall and cross-project switches, the newest notes (a search narrows them),
--     Remember, lock and unlock, and Rebuild of the search index;
--   Ship's Log: the ledger's changes (Activity & Audit) with who made each and its Undo, the
--     learning and mods pause, the integrity check, and adoptions with Restore;
--   Tools & Instructions: deckhand.instructions, deckhand.tools and deckhand.templates;
--   Mods: each mod's state with Approve, Disable, Revert and Reload;
--   Jobs: deckhand.jobs.
-- A command only this Mac's user may send (User_Here) is shown disabled in a browser, saying so.
--
-- Compact (a phone): the sections as a horizontal strip of short names over one section.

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
	{id = "insights", name = "Cases"},
	{id = "memory", name = "Memory"},
	{id = "log", name = "Ship's Log", short = "Log"},
	{id = "controls", name = "Controls"},
	{id = "tools", name = "Tools & Instructions", short = "Tools"},
	{id = "mods", name = "Mods"},
	{id = "jobs", name = "Jobs"},
}
local ACTIVE_KINDS = {fix_brief = true, policy = true, customization = true}
local KIND_NAMES = {fix_brief = "Fix brief", policy = "Policy", customization = "Customization"}
local MOD_STATES = {
	loaded = {"Active", "done"}, pending_approval = {"Pending approval", "waiting"}, disabled = {"Disabled", "muted"},
	disabled_blame = {"Quarantined", "error"}, out_of_band = {"Changed outside Deckhand", "error"}, error = {"Error", "error"},
}
local LOG_KINDS = {"all", "mod", "skill", "memory", "prompt", "policy"}
-- Loop v4 Finding actions (loop_findings.odin's list): the command each sends
local FINDING_ACTS = {
	fix = {"Fix", "loop_finding_fix", {action = "fix"}}, stop = {"Stop", "loop_finding_fix", {action = "stop"}},
	revert = {"Revert", "loop_finding_fix", {action = "revert"}}, merge_preview = {"Merge…", "loop_finding_merge_preview", {}},
	later = {"Later", "loop_finding_decide", {kind = "later"}}, keep = {"Keep", "loop_finding_decide", {kind = "keep"}},
	-- not_this needs one of LOOP_REASONS (loop_findings.odin); the core offers it with the first
	not_this = {"Not this", "loop_finding_decide", {kind = "not_this", reason = "not_a_problem"}},
	restore = {"Restore", "loop_finding_decide", {kind = "restore"}}, untracked = {"Untracked", "loop_finding_decide", {kind = "untracked"}},
}

local function here_only(web) return web and ui.text{key = "at_mac", "At your Mac", tone = "muted"} or nil end

-- an action with extra keys (a finding's id and version)
local function with(base, extra)
	local out = {}
	for k, v in pairs(base) do out[k] = v end
	for k, v in pairs(extra) do out[k] = v end
	return out
end

-- ---- Chat ----
local function chat(p)
	if p.tab ~= 0 then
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
	local web = p.web
	local retired = c.retired or not ACTIVE_KINDS[c.kind]
	local open = st.preview == c.id
	local details
	if open and not retired then
		local kids = {}
		if (c.preview or "") ~= "" then kids[#kids + 1] = ui.text{key = "preview", c.preview, wrap = true} end
		if c.policy then
			kids[#kids + 1] = ui.text{key = "policy", c.policy.kind:gsub("_", " ") .. ": " .. (c.policy.rule or "") .. " (threshold " .. (c.policy.threshold or 0) .. ")", wrap = true}
			kids[#kids + 1] = ui.text{key = "check", "Would have fired in " .. (c.policy.would_fire or 0) .. " of " .. (c.policy.sessions or 0) .. " recent sessions", tone = "secondary", wrap = true}
		end
		if c.fix then
			kids[#kids + 1] = ui.text{key = "fix", "Target: " .. c.fix.target_kind .. " " .. c.fix.target_name, wrap = true}
			if (c.fix.cause or "") ~= "" then kids[#kids + 1] = ui.text{key = "cause", c.fix.cause, tone = "secondary", wrap = true} end
		end
		if (c.custom or "") ~= "" then kids[#kids + 1] = ui.text{key = "custom", "Runs " .. c.custom, wrap = true} end
		if (c.conflict or "") ~= "" then kids[#kids + 1] = ui.text{key = "conflict", c.conflict, tone = "waiting", wrap = true} end
		details = ui.column{key = "details", gap = 5, pad = 10, bg = "bg_field", radius = "radius.md", table.unpack(kids)}
	end
	return N(ui.column, {key = "card:" .. c.id, gap = 7, pad = {11, 13}, bg = retired and "rail" or "pop", border = "line", radius = "radius.md", role = "listitem", label = c.summary},
		N(ui.row, {key = "head", gap = 6, align = "center", wrap = true},
			ui.badge{key = "kind", retired and (c.kind:gsub("_", " ") .. " · retired") or (KIND_NAMES[c.kind] or c.kind), tone = retired and "muted" or "accent"},
			ui.text{key = "origin", c.provenance or "Atlas", tone = "secondary", wrap = true},
			(c.scope or "") ~= "" and ui.text{key = "scope", c.scope, tone = "secondary", wrap = true},
			c.case and ui.badge{key = "case", "Case · " .. (c.case.status or ""), tone = "muted"},
			(c.seen_sessions or 0) > 1 and ui.text{key = "seen", "seen in " .. c.seen_sessions .. " sessions", tone = "muted"}),
		ui.text{key = "summary", c.summary ~= "" and c.summary or c.id, weight = "semibold", fg = retired and "muted" or "fg", wrap = true},
		(c.why or "") ~= "" and not retired and ui.text{key = "why", c.why, tone = "secondary", wrap = true},
		retired and ui.text{key = "retired", "No longer available for approval.", tone = "muted", wrap = true},
		details,
		N(ui.row, {key = "actions", gap = 4, justify = "end", wrap = true},
			not retired and ui.button{key = "approve", h = 27, pad = {0, 8}, label = "Approve", bg = "sel", fg = "hi", disabled = web, on_press = deck.act("proposal_approve", {id = c.id})},
			ui.button{key = "dismiss", h = 27, pad = {0, 8}, label = "Dismiss", disabled = web, on_press = deck.act("proposal_dismiss", {id = c.id})},
			not retired and ui.button{key = "never", h = 27, pad = {0, 8}, label = "Don't suggest again", tone = "secondary", disabled = web, on_press = deck.act("proposal_dismiss", {id = c.id, remember = true})},
			not retired and ui.button{key = "chat", h = 27, pad = {0, 8}, label = "Open chat", fg = "purple", on_press = ui.intent("section", {id = "chat", serial = p.want_serial})},
			not retired and ui.button{key = "preview", h = 27, pad = {0, 8}, fg = "hi", label = open and "Hide preview" or "Preview", on_press = ui.intent("preview", {id = c.id})},
			here_only(web)))
end

local function inbox(p, st)
	local active, retired = {}, {}
	for _, c in ipairs(p.inbox.items or {}) do
		if c.retired or not ACTIVE_KINDS[c.kind] then retired[#retired + 1] = card(p, st, c) else active[#active + 1] = card(p, st, c) end
	end
	local undo = (p.undo.change_id or 0) > 0
	return N(ui.column, {key = "inbox", gap = 8, role = "region", label = "Inbox"},
		N(ui.row, {key = "head", gap = 6, align = "center", wrap = true},
			ui.text{key = "title", #active .. " to decide", weight = "semibold"},
			ui.spacer{key = "gap", grow = 1},
			undo and ui.button{key = "undo", h = 27, pad = {0, 8}, fg = "hi", bg = "selected", label = "Undo last approval", on_press = deck.act("ledger_undo", {change_id = p.undo.change_id})}),
		(p.inbox.error or "") ~= "" and ui.text{key = "error", p.inbox.error, tone = "error", wrap = true, role = "alert"},
		#active == 0 and ui.text{key = "empty", "Nothing waiting for you", tone = "muted"},
		#active > 0 and ui.column{key = "active", gap = 6, role = "list", table.unpack(active)},
		#retired > 0 and ui.text{key = "retired_title", "Retired (dismiss only)", tone = "secondary"},
		#retired > 0 and ui.column{key = "retired", gap = 6, role = "list", table.unpack(retired)})
end

-- ---- Insights ----
local function case_row(p, st, c)
	local web = p.web
	local open = c.group == "open"
	return N(ui.column, {key = "case:" .. c.id, gap = 7, pad = {11, 13}, bg = "pop", border = "line", radius = "radius.md", role = "listitem", label = c.title},
		N(ui.row, {key = "head", gap = 6, align = "center", wrap = true},
			ui.badge{key = "tier", "Tier " .. (c.tier or 0), tone = c.tier == 1 and "error" or "muted"},
			ui.text{key = "title", c.title, weight = "semibold", wrap = true},
			ui.badge{key = "occurrences", (c.occurrences or 0) .. (c.occurrences == 1 and " occurrence" or " occurrences"), tone = "accent"},
			ui.badge{key = "status", c.status, tone = c.investigating and "running" or "secondary"},
			c.muted and ui.badge{key = "muted", "Muted", tone = "muted"}),
		ui.text{key = "facts", (c.sessions or 0) .. " sessions · " .. (c.friction_minutes or 0) .. " min lost",
			tone = "secondary", wrap = true},
		(c.evidence_summary or "") ~= "" and ui.text{key = "evidence", c.evidence_summary, tone = "muted", wrap = true},
		(c.cause or "") ~= "" and ui.text{key = "cause", "Cause: " .. c.cause, wrap = true},
		N(ui.row, {key = "actions", gap = 4, justify = "end", wrap = true},
			open and ui.button{key = "investigate", h = 27, pad = {0, 8}, label = c.investigating and "Investigating…" or "Investigate", disabled = web or c.investigating,
				on_press = deck.act("atlas_investigate", {case_id = c.id})},
			open and not c.breakage and ui.button{key = "mute", h = 27, pad = {0, 8}, label = "Mute 30 days", disabled = web, on_press = deck.act("atlas_case_mute", {case_id = c.id, days = 30})},
			c.muted and ui.button{key = "unmute", h = 27, pad = {0, 8}, label = "Unmute", disabled = web, on_press = deck.act("atlas_case_unmute", {case_id = c.id})},
			c.group ~= "closed" and ui.button{key = "resolve", h = 27, pad = {0, 8}, label = "Close", disabled = web, on_press = deck.act("atlas_case_resolve", {case_id = c.id})},
			c.fix_session and ui.button{key = "fix", h = 27, pad = {0, 8}, label = "Open fix session…", bg = "sel", fg = "hi", on_press = deck.act("atlas_fix_session_preview", {case_id = c.id})},
			c.fix_isolated and ui.button{key = "fix_isolated", h = 27, pad = {0, 8}, label = "Preview in worktree…", fg = "hi", on_press = deck.act("atlas_fix_session_preview", {case_id = c.id, isolate = true})},
			ui.button{key = "issue", h = 27, pad = {0, 8}, label = "Draft issue", on_press = deck.act("atlas_case_issue_draft", {case_id = c.id})},
			here_only(web)))
end

local function finding_row(f)
	local acts = {}
	for _, a in ipairs(f.actions or {}) do
		local x = FINDING_ACTS[a]
		if x then acts[#acts + 1] = ui.button{key = "act:" .. a, h = 27, pad = {0, 8}, label = x[1], on_press = deck.act(x[2], with(x[3], {id = f.id, v = f.v}))} end
	end
	return N(ui.column, {key = "finding:" .. f.id, gap = 7, pad = {11, 13}, bg = "pop", border = "line", radius = "radius.md", role = "listitem", label = f.title},
		N(ui.row, {key = "head", gap = 6, align = "center", wrap = true},
			ui.text{key = "title", f.title, weight = "medium", wrap = true},
			ui.badge{key = "status", f.status, tone = "secondary"},
			(f.lane or "") ~= "" and ui.badge{key = "lane", f.lane, tone = "running"}),
		(f.cause or "") ~= "" and ui.text{key = "cause", f.cause, tone = "secondary", wrap = true},
		(f.blocker or "") ~= "" and ui.text{key = "blocker", f.blocker, tone = "waiting", wrap = true},
		#acts > 0 and ui.row{key = "actions", gap = 4, justify = "end", wrap = true, table.unpack(acts)})
end

local function insights(p, st)
	local rows, counts = {}, {open = 0, muted = 0, closed = 0}
	for _, c in ipairs(p.cases.items or {}) do
		counts[c.group] = (counts[c.group] or 0) + 1
		if c.group == st.cases then rows[#rows + 1] = case_row(p, st, c) end
	end
	local finds = {}
	for _, f in ipairs(p.findings.items or {}) do
		if (st.cases == "closed") == (f.group == "done" or f.group == "dismissed") then finds[#finds + 1] = finding_row(f) end
	end
	local tabs = {}
	for _, g in ipairs({{"open", "Open"}, {"muted", "Muted"}, {"closed", "Closed"}}) do
		tabs[#tabs + 1] = ui.tab{key = "filter:" .. g[1], h = 27, pad = {0, 8}, label = g[2] .. " " .. counts[g[1]], active = st.cases == g[1], bg = st.cases == g[1] and "sel" or nil, on_press = ui.intent("cases", {group = g[1]})}
	end
	return N(ui.column, {key = "insights", gap = 8, role = "region", label = "Cases"},
		ui.tabs{key = "filters", label = "Cases", table.unpack(tabs)},
		(p.cases.error or "") ~= "" and ui.text{key = "error", p.cases.error, tone = "error", wrap = true, role = "alert"},
		ui.column{key = "cases", gap = 6, role = "list", table.unpack(rows)},
		#rows == 0 and ui.text{key = "empty", "No cases here", tone = "muted"},
		ui.text{key = "findings_title", "Findings", weight = "semibold"},
		(p.findings.error or "") ~= "" and ui.text{key = "findings_error", p.findings.error, tone = "error", wrap = true},
		ui.column{key = "findings", gap = 6, role = "list", table.unpack(finds)},
		#finds == 0 and ui.text{key = "findings_empty", "No findings here", tone = "muted"})
end

-- ---- Memory ----
local function matches(q, x)
	if q == "" then return true end
	local hay = string.lower((x.preview or "") .. " " .. (x.kind or "") .. " " .. (x.project or ""))
	for w in string.gmatch(string.lower(q), "%S+") do
		if not string.find(hay, w, 1, true) then return false end
	end
	return true
end

local function memory(p, st)
	local m, web = p.memory, p.web
	local notes = {}
	for _, x in ipairs(m.recent or {}) do
		if matches(st.query, x) then
			notes[#notes + 1] = N(ui.row, {key = "note:" .. x.id, gap = 6, align = "center", wrap = true, role = "listitem", label = x.preview},
				ui.badge{key = "tier", x.tier, tone = x.tier == "loaded" and "accent" or "muted"},
				ui.badge{key = "kind", x.kind, tone = "secondary"},
				ui.text{key = "preview", x.preview, wrap = true, grow = 1},
				x.locked and ui.badge{key = "locked", "Locked", tone = "muted"},
				ui.button{key = "lock", h = 27, pad = {0, 8}, label = x.locked and "Unlock" or "Lock", disabled = web,
					on_press = deck.act("memory_curate", {op = x.locked and "unlock" or "lock", id = x.id, version = x.version})})
		end
	end
	local caps = m.capacities or {}
	return N(ui.column, {key = "memory", gap = 8, role = "region", label = "Memory"},
		N(ui.row, {key = "switches", gap = 8, wrap = true},
			ui.toggle{key = "recall", label = "Prompt recall", on = m.prompt_recall, disabled = web, on_toggle = deck.act("set_prompt_recall", {on = not m.prompt_recall})},
			ui.toggle{key = "cross", label = "Cross-project search", on = m.cross_project, disabled = web, on_toggle = deck.act("set_memory_cross_project", {on = not m.cross_project})},
			here_only(web)),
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
		ui.column{key = "notes", gap = 2, role = "list", table.unpack(notes)},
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
	local s, web = p.safety, p.web
	return N(ui.row, {key = "safety", gap = 8, pad = 10, bg = "rail", radius = "radius.md", border = "line", wrap = true, role = "group", label = "Safety"},
		ui.toggle{key = "learning", label = "Learning paused", on = s.learning_paused, disabled = web and s.learning_paused,
			on_toggle = deck.act("set_learning_paused", {paused = not s.learning_paused})},
		ui.toggle{key = "mods", label = "Mods paused", on = s.mods_paused, disabled = web and s.mods_paused,
			on_toggle = deck.act("set_mods_paused", {paused = not s.mods_paused})},
		ui.badge{key = "dial", "Mods · " .. (s.dial_mods or "—"), tone = "muted"},
		ui.badge{key = "memory_dial", "Memory · " .. (s.dial_atlas_memory or "—"), tone = "muted"},
		ui.badge{key = "skills_dial", "Skills · " .. (s.dial_atlas_skills or "—"), tone = "muted"},
		ui.button{key = "check", h = 27, pad = {0, 8}, label = "Check integrity", on_press = deck.act("ledger_check", {})})
end

local function ship_log(p, st)
	local lg, web = p.log, p.web
	local rows = {}
	for _, c in ipairs(lg.items or {}) do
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
					c.undoable and ui.button{key = "undo", h = 27, pad = {0, 8}, fg = "hi", bg = "selected", label = "Undo", on_press = deck.act("ledger_undo", {change_id = c.change_id})}),
				(c.summary or "") ~= "" and ui.text{key = "summary", c.summary, weight = "medium", wrap = true})
		end
	end
	local kinds = {}
	for _, k in ipairs(LOG_KINDS) do
		kinds[#kinds + 1] = ui.tab{key = "kind:" .. k, h = 27, pad = {0, 8}, label = k == "all" and "All" or k, active = st.log_kind == k, bg = st.log_kind == k and "sel" or nil, on_press = ui.intent("log_kind", {kind = k})}
	end
	local adopted = {}
	for _, a in ipairs(lg.adoptions or {}) do
		adopted[#adopted + 1] = N(ui.row, {key = "adoption:" .. a.id, gap = 6, align = "center", wrap = true, role = "listitem", label = a.name},
			ui.badge{key = "kind", a.kind, tone = "muted"},
			ui.text{key = "name", a.name, weight = "medium"},
			ui.text{key = "harness", a.harness, tone = "secondary"},
			a.restored and ui.badge{key = "restored", "Restored", tone = "muted"},
			not a.restored and ui.button{key = "restore", h = 27, pad = {0, 8}, label = "Restore", disabled = web, on_press = deck.act("adoption_restore", {id = a.id})})
	end
	return N(ui.column, {key = "log", gap = 8, role = "region", label = "Ship's Log"},
		controls(p),
		ui.scroll{key = "kinds", axis = "x", ui.tabs{key = "list", label = "Kind", table.unpack(kinds)}},
		(lg.error or "") ~= "" and ui.text{key = "error", lg.error, tone = "error", wrap = true, role = "alert"},
		ui.column{key = "changes", gap = 7, role = "list", table.unpack(rows)},
		#rows == 0 and ui.text{key = "empty", "No changes recorded", tone = "muted"},
		#adopted > 0 and ui.text{key = "adoptions_title", "Adopted", weight = "semibold"},
		#adopted > 0 and ui.column{key = "adoptions", gap = 2, role = "list", table.unpack(adopted)})
end

-- ---- Mods ----
local function mods(p)
	local web, rows = p.web, {}
	for _, m in ipairs(p.mods.items or {}) do
		local stt = MOD_STATES[m.status] or {m.status, "muted"}
		local held = m.status == "disabled" or m.status == "disabled_blame"
		rows[#rows + 1] = N(ui.column, {key = "mod:" .. m.id, gap = 6, pad = {10, 12}, bg = "pop", border = "line", radius = "radius.md", role = "listitem", label = m.name},
			N(ui.row, {key = "head", gap = 6, align = "center", wrap = true},
				ui.text{key = "name", m.name ~= "" and m.name or m.id, weight = "medium"},
				(m.version or "") ~= "" and ui.text{key = "version", "v" .. m.version, tone = "muted"},
				ui.badge{key = "status", stt[1], tone = stt[2]},
				(m.created_by or "") ~= "" and ui.badge{key = "by", m.created_by, tone = "secondary"}),
			(m.description or "") ~= "" and ui.text{key = "description", m.description, tone = "secondary", wrap = true},
			#(m.pending_caps or {}) > 0 and ui.text{key = "caps", "Asks for: " .. table.concat(m.pending_caps, ", "), tone = "waiting", wrap = true},
			(m.last_error or "") ~= "" and ui.text{key = "last_error", m.last_error, tone = "error", wrap = true},
			N(ui.row, {key = "actions", gap = 4, justify = "end", wrap = true},
				(m.status == "pending_approval" or held) and ui.button{key = "approve", h = 27, pad = {0, 8}, label = held and "Enable" or "Approve", disabled = web,
					on_press = deck.act("mod_approve", {id = m.id, hash = m.hash})},
				m.status ~= "disabled" and ui.button{key = "disable", h = 27, pad = {0, 8}, label = "Disable", on_press = deck.act("mod_disable", {id = m.id})},
				ui.button{key = "revert", h = 27, pad = {0, 8}, label = "Revert", on_press = deck.act("mod_revert", {id = m.id})},
				ui.button{key = "reload", h = 27, pad = {0, 8}, label = "Reload", disabled = web, on_press = deck.act("mod_reload", {id = m.id})},
				here_only(web)))
	end
	return N(ui.column, {key = "mods", gap = 8, role = "region", label = "Mods"},
		N(ui.row, {key = "head", gap = 6, align = "center", wrap = true},
			ui.text{key = "title", #rows .. " mods", weight = "semibold"},
			p.mods.paused and ui.badge{key = "paused", "Paused", tone = "waiting"},
			ui.spacer{key = "gap", grow = 1},
			ui.button{key = "reload_all", h = 27, pad = {0, 8}, label = "Reload all", disabled = web, on_press = deck.act("mod_reload", {})}),
		(p.mods.error or "") ~= "" and ui.text{key = "error", p.mods.error, tone = "error", wrap = true},
		ui.column{key = "list", gap = 7, role = "list", table.unpack(rows)},
		#rows == 0 and ui.text{key = "empty", "No mods", tone = "muted"})
end

local function section(p, st, s)
	if s == "chat" then return chat(p) end
	if s == "inbox" then return inbox(p, st) end
	if s == "insights" then return insights(p, st) end
	if s == "memory" then return memory(p, st) end
	if s == "log" then return ship_log(p, st) end
	if s == "controls" then return controls(p) end
	if s == "mods" then return mods(p) end
	if s == "tools" then
		return ui.column{key = "tools_instructions", gap = 12,
			ui.use("deckhand.instructions", {key = "instructions"}),
			ui.use("deckhand.tools", {key = "tools"}),
			ui.use("deckhand.templates", {key = "templates"}),
		}
	end
	return ui.use("deckhand.jobs", {key = "jobs"})
end

local function switcher(p, st, compact, sec)
	local tabs = {}
	for _, s in ipairs(SECTIONS) do
		local label = compact and (s.short or s.name) or s.name
		if s.id == "inbox" and p.pending > 0 then label = label .. " " .. p.pending end
		tabs[#tabs + 1] = ui.tab{key = "section:" .. s.id, h = 27, pad = {0, 8}, label = label, active = sec == s.id,
			bg = sec == s.id and "sel" or nil, fg = sec == s.id and "hi" or "muted",
			on_press = ui.intent("section", {id = s.id, serial = p.want_serial})}
	end
	return ui.scroll{key = "sections", axis = "x", ui.tabs{key = "list", label = "Atlas", table.unpack(tabs)}}
end

local function header(p)
	local s = p.safety
	return N(ui.row, {key = "header", gap = 7, align = "center", wrap = true, role = "status", label = p.name},
		ui.text{key = "name", "✦ " .. p.name, weight = "semibold", fg = "purple"},
		ui.badge{key = "running", p.tab ~= 0 and "Running" or "Not running", tone = p.tab ~= 0 and "done" or "muted"},
		p.health.paused and ui.badge{key = "health", "Paused", tone = "error"},
		p.health.paused and ui.text{key = "reason", (p.health.error or "") ~= "" and p.health.error or "Model unavailable", tone = "error", wrap = true},
		p.health.paused and not p.web and ui.button{key = "retry", h = 27, pad = {0, 8}, label = "Retry", on_press = deck.act("atlas_health_retry", {})},
		ui.spacer{key = "gap", grow = 1},
		ui.badge{key = "learning", s.learning_paused and "Learning paused" or (s.atlas_learns and "Learning on" or "Learning off"), tone = s.learning_paused and "waiting" or "secondary"},
		ui.badge{key = "mods", s.mods_paused and "Mods paused" or (s.mods_enabled and "Mods on" or "Mods off"), tone = s.mods_paused and "waiting" or "secondary"})
end

-- The section shown: one an Atlas action asked for (deck.view.window, the window's atlas_tab_*
-- actions) until the user picks another, else the user's last.
local function shown(p, st)
	if p.want ~= "" and p.want_serial > (st.seen or 0) then return p.want end
	return st.section
end

local function body(p, st, compact)
	local sec = shown(p, st)
	return ui.column{key = "atlas", bg = "bg", gap = 10, grow = 1, pad = compact and 8 or 14, role = "main", label = "Atlas",
		header(p),
		switcher(p, st, compact, sec),
		ui.separator{key = "section_line"},
		sec == "chat" and section(p, st, sec) or ui.scroll{key = "content", grow = 1, section(p, st, sec)},
	}
end

return ui.component{
	id = "deckhand.atlas",
	state = {schema = 1, defaults = {section = "chat", seen = 0, preview = "", cases = "open", query = "", remember = "", log_kind = "all"}, persist = {"section", "seen"}},
	select = function(v)
		local a, w = v.atlas or {}, v.window or {}
		return {
			want = w.atlas_section or "", want_serial = w.atlas_serial or 0,
			name = a.name or "Atlas", tab = a.tab or 0, pending = a.pending or 0,
			health = a.health or {}, safety = a.safety or {}, inbox = a.inbox or {}, undo = a.undo or {},
			cases = a.cases or {}, findings = a.findings or {}, memory = a.memory or {}, log = a.log or {}, mods = a.mods or {},
			web = (v.client or {}).platform == "web",
		}
	end,
	render = function(p, st, ctx) return body(p, st, false) end,
	compact = function(p, st, ctx) return body(p, st, true) end,
	intents = {
		section = function(st, a)
			st.section = a.id
			if (a.serial or 0) > (st.seen or 0) then st.seen = a.serial end
		end,
		preview = function(st, a) st.preview = st.preview == a.id and "" or a.id end,
		cases = function(st, a) st.cases = a.group end,
		query = function(st, a) st.query = a.value or "" end,
		remember = function(st, a) st.remember = a.value or "" end,
		log_kind = function(st, a) st.log_kind = a.kind end,
	},
}
