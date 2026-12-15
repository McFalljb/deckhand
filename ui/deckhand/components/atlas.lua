-- Atlas keeps the Home terminal and four review surfaces. Settings and Jobs live at their own destinations.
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
	{id = "insights", name = "Insights"},
	{id = "log", name = "Ship's Log"},
}
local ACTIVE_KINDS = {fix_brief = true, policy = true, customization = true}
local KIND_NAMES = {fix_brief = "Fix brief", policy = "Policy", customization = "Customization"}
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
	return N(ui.column, {key = "card:" .. c.id, gap = 13, pad = {15, 16}, bg = retired and "rail" or "bg_panel", border = "line", radius = "radius.lg", role = "listitem", label = c.summary},
		ui.text{key = "origin", ((c.scope or "") ~= "" and c.scope or "Across projects") .. " · " .. (c.provenance or "Atlas")
			.. " · " .. ((c.target or "") ~= "" and c.target or KIND_NAMES[c.kind] or c.kind), fg = "muted", wrap = true},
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
	local active, retired = {}, {}
	for _, c in ipairs(p.inbox.items or {}) do
		if c.retired or not ACTIVE_KINDS[c.kind] then retired[#retired + 1] = card(p, st, c) else active[#active + 1] = card(p, st, c) end
	end
	local undo = (p.undo.change_id or 0) > 0
	return N(ui.column, {key = "inbox", gap = 8, role = "region", label = "Inbox"},
		undo and N(ui.row, {key = "head", gap = 6, align = "center", wrap = true},
			ui.text{key = "title", #active .. " to decide", weight = "semibold"},
			ui.spacer{key = "gap", grow = 1},
			undo and ui.button{key = "undo", h = 27, pad = {0, 8}, fg = "hi", bg = "selected", label = "Undo last approval", on_press = deck.act("ledger_undo", {change_id = p.undo.change_id})}),
		(p.inbox.error or "") ~= "" and ui.text{key = "error", p.inbox.error, tone = "error", wrap = true, role = "alert"},
		#active == 0 and ui.text{key = "empty", "Nothing waiting for you", tone = "muted"},
		#active > 0 and ui.column{key = "active", gap = 14, role = "list", table.unpack(active)},
		#retired > 0 and ui.text{key = "retired_title", "Retired (dismiss only)", tone = "secondary"},
		#retired > 0 and ui.column{key = "retired", gap = 6, role = "list", table.unpack(retired)})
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

local function close()
	return ui.button{key = "close", label = "Close", on_press = ui.intent("close")}
end

local function message(text)
	return ui.row{key = "message", wrap = true, gap = 6,
		ui.text{key = "reason", text, tone = "secondary", wrap = true, grow = 1}, close()}
end

local function fix_request(p, id, isolate, project)
	return request(p, "atlas_fix_session_preview", {case_id = id, project_id = project, isolate = isolate})
end

local function case_preview(p, st, c)
	local pending = st.pending
	if not pending or pending.args.case_id ~= c.id then return end
	local d, err = reply(p, st, pending.command)
	if err then return message(err) end
	if not d or d.case_id ~= c.id then return message("Waiting for a matching preview…") end
	if pending.command == "atlas_case_issue_draft" then
		local body = st.draft or ("# " .. d.title .. "\n\n" .. (d.body or ""))
		return ui.column{key = "draft", gap = 8, pad = 12, bg = (ui.tokens.atlas_bg or "rail"), border = (ui.tokens.atlas_line or "line"), radius = "radius.md",
			ui.text{key = "title", "Issue draft", weight = "semibold", fg = (ui.tokens.atlas_accent or "purple")},
			ui.markdown{key = "body", src = body},
			ui.text{key = "hint", "Edit Markdown or select and copy (⌘A, ⌘C). Nothing is posted.", tone = "secondary", wrap = true},
			ui.field{key = "markdown", value = body, bg = "bg_field", on_change = ui.intent("draft")}, close()}
	end
	local iso, project = d.isolate, d.project_id or 0
	if (pending.args.isolate == true) ~= (iso ~= nil) or (pending.args.project_id and pending.args.project_id ~= project) then
		return message("The reviewed project or isolation changed. Preview again.")
	end
	local projects = {}
	for _, x in ipairs(d.projects or {}) do
		projects[#projects + 1] = ui.button{key = "project:" .. x.project_id, label = x.label .. (x.remembered and " · suggested" or ""),
			selected = project == x.project_id, on_press = fix_request(p, c.id, pending.args.isolate, x.project_id)}
	end
	local ready = not p.web and project > 0 and (d.prompt_hash or "") ~= "" and (d.prompt or "") ~= "" and (not iso or iso.ready)
	return ui.column{key = "fix_preview", gap = 8, pad = 12, bg = (ui.tokens.atlas_bg or "rail"), border = (ui.tokens.atlas_line or "line"), radius = "radius.md",
		ui.text{key = "target", "Fix Session · " .. (d.target_name or c.title), weight = "semibold", fg = (ui.tokens.atlas_accent or "purple"), wrap = true},
		ui.text{key = "isolation", iso and (iso.ready and ("Isolated worktree · " .. (iso.branch or "") .. " · " .. (iso.destination or "")) or iso.reason or "Not ready")
			or "In place · No isolated worktree", tone = iso and not iso.ready and "waiting" or "secondary", wrap = true},
		project == 0 and ui.text{key = "choose", "Choose a local project to continue", tone = "secondary"} or false,
		ui.row{key = "projects", gap = 4, wrap = true, table.unpack(projects)},
		ui.text{key = "prompt", d.prompt or "", wrap = true, pad = 10, bg = "bg_field"},
		ui.row{key = "actions", gap = 5, wrap = true, close(),
			ui.button{key = "open_fix", label = "Open Fix Session", bg = (ui.tokens.atlas_accent or "purple"), fg = "text_on_accent", disabled = not ready,
				on_press = ready and ui.intent("confirm", {command = "atlas_fix_session_open", seq = p.result.seq, args = {case_id = c.id, project_id = project,
					expected_prompt_hash = d.prompt_hash, isolate = pending.args.isolate}}) or nil}}}
end

local function evidence(c)
	local rows = {}
	for _, x in ipairs({{"what_tried", "Tried"}, {"expected", "Expected"}, {"actual", "Actual"}, {"suggested_fix", "Suggested fix · unverified"}}) do
		if (c[x[1]] or "") ~= "" then rows[#rows + 1] = ui.text{key = x[1], x[2] .. ": " .. c[x[1]], wrap = true} end
	end
	for i, ref in ipairs(c.evidence_refs or {}) do rows[#rows + 1] = ui.text{key = "ref:" .. i, ref, tone = "secondary", wrap = true} end
	if #rows == 0 then rows[1] = ui.text{key = "none", "No additional evidence", tone = "muted"} end
	return ui.column{key = "evidence_panel", gap = 6, pad = 10, bg = "bg_field", table.unpack(rows)}
end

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
			ui.button{key = "details", label = st.evidence == c.id and "Hide evidence" or "Evidence", on_press = ui.intent("evidence", {id = c.id})},
			open and ui.button{key = "investigate", h = 27, pad = {0, 8}, label = c.investigating and "Investigating…" or "Investigate", disabled = web or c.investigating,
				on_press = deck.act("atlas_investigate", {case_id = c.id})},
			open and not c.breakage and ui.button{key = "mute", h = 27, pad = {0, 8}, label = "Mute 30 days", disabled = web, on_press = deck.act("atlas_case_mute", {case_id = c.id, days = 30})},
			c.muted and ui.button{key = "unmute", h = 27, pad = {0, 8}, label = "Unmute", disabled = web, on_press = deck.act("atlas_case_unmute", {case_id = c.id})},
			c.group ~= "closed" and ui.button{key = "resolve", h = 27, pad = {0, 8}, label = "Resolve", disabled = web, on_press = deck.act("atlas_case_resolve", {case_id = c.id})},
			c.fix_session and ui.button{key = "fix", label = "Preview Fix Session", bg = (ui.tokens.atlas_sel or "sel"), fg = (ui.tokens.atlas_accent or "purple"), disabled = web, on_press = fix_request(p, c.id)},
			c.fix_isolated and not web and ui.button{key = "fix_isolated", label = "Preview in worktree…", fg = "hi", on_press = fix_request(p, c.id, true)},
			ui.button{key = "issue", label = "Draft issue", disabled = web, on_press = request(p, "atlas_case_issue_draft", {case_id = c.id})},
			here_only(web)),
		st.evidence == c.id and evidence(c), case_preview(p, st, c))
end

local function merge_preview(p, st, f)
	local pending = st.pending
	if not pending or pending.args.id ~= f.id or pending.args.v ~= f.v then return end
	local d, err = reply(p, st, "loop_finding_merge_preview")
	if not d then return message(err or "Checking pull request readiness…") end
	if d.outcome ~= "preview_ready" or (d.merge_token or "") == "" then return message(d.reason or "Continue on Mac") end
	return ui.column{key = "merge_preview", gap = 7, pad = 12, bg = (ui.tokens.atlas_bg or "rail"), border = (ui.tokens.atlas_line or "line"), radius = "radius.md",
		ui.text{key = "pr", d.repo .. " #" .. d.pr_number, weight = "semibold", fg = (ui.tokens.atlas_accent or "purple")},
		ui.text{key = "ci", "CI · " .. (d.ci_state or "unknown") .. "   +" .. (d.additions or 0) .. " −" .. (d.deletions or 0), wrap = true},
		ui.text{key = "files", table.concat(d.files or {}, "\n"), wrap = true},
		ui.row{key = "actions", gap = 4, wrap = true, close(),
			ui.button{key = "confirm_merge", label = "Confirm merge", bg = (ui.tokens.atlas_accent or "purple"), fg = "text_on_accent",
				on_press = ui.intent("confirm", {command = "loop_finding_merge_confirm", seq = p.result.seq, args = {id = f.id, v = f.v, merge_token = d.merge_token}})}}}
end

local function finding_row(p, st, f)
	local acts = {}
	for _, a in ipairs(f.actions or {}) do
		local x = FINDING_ACTS[a]
		if x then
			local args = with(x[3], {id = f.id, v = f.v})
			acts[#acts + 1] = ui.button{key = "act:" .. a, h = 27, pad = {0, 8}, label = x[1], disabled = a == "merge_preview" and p.web,
				on_press = a == "merge_preview" and request(p, x[2], args) or deck.act(x[2], args)}
		end
	end
	return N(ui.column, {key = "finding:" .. f.id, gap = 7, pad = {11, 13}, bg = "pop", border = "line", radius = "radius.md", role = "listitem", label = f.title},
		N(ui.row, {key = "head", gap = 6, align = "center", wrap = true},
			ui.text{key = "title", f.title, weight = "medium", wrap = true},
			ui.badge{key = "status", f.status, tone = "secondary"},
			(f.lane or "") ~= "" and ui.badge{key = "lane", f.lane, tone = "running"}),
		(f.cause or "") ~= "" and ui.text{key = "cause", f.cause, tone = "secondary", wrap = true},
		(f.blocker or "") ~= "" and ui.text{key = "blocker", f.blocker, tone = "waiting", wrap = true},
		#acts > 0 and ui.row{key = "actions", gap = 4, justify = "end", wrap = true, table.unpack(acts)}, merge_preview(p, st, f))
end

-- A confirmation may change or remove the reviewed row. Show failures above the lists.
local function confirmation_result(p, st)
	local command = st.pending and st.pending.command
	if command ~= "loop_finding_merge_confirm" and command ~= "atlas_fix_session_open" then return end
	if (p.result.seq or 0) <= st.pending.seq then
		return ui.text{key = "waiting", command == "atlas_fix_session_open" and "Opening Fix Session…" or "Confirming merge…", role = "status"}
	end
	local d, err = reply(p, st, command)
	if not err and (not d or d.ok ~= false) then return end
	local status = d and d.status or "refused"
	local reason = err or d.reason or ""
	return ui.row{key = "outcome", gap = 6, pad = 10, wrap = true, role = "alert", bg = "rail",
		ui.text{key = "reason", status .. ": " .. reason, tone = "error", grow = 1, wrap = true},
		ui.button{key = "dismiss", label = "Dismiss", on_press = ui.intent("close")}}
end

local function insights(p, st)
	local rows, counts = {}, {open = 0, muted = 0, closed = 0}
	for _, c in ipairs(p.cases.items or {}) do
		counts[c.group] = (counts[c.group] or 0) + 1
		if c.group == st.cases then rows[#rows + 1] = case_row(p, st, c) end
	end
	local finds = {}
	for _, f in ipairs(p.findings.items or {}) do
		if (st.cases == "closed") == (f.group == "done" or f.group == "dismissed") then finds[#finds + 1] = finding_row(p, st, f) end
	end
	local tabs = {}
	for _, g in ipairs({{"open", "Open"}, {"muted", "Muted"}, {"closed", "Closed"}}) do
		tabs[#tabs + 1] = ui.tab{key = "filter:" .. g[1], h = 27, pad = {0, 8}, label = g[2] .. " " .. counts[g[1]], active = st.cases == g[1], bg = st.cases == g[1] and "sel" or nil, on_press = ui.intent("cases", {group = g[1]})}
	end
	return N(ui.column, {key = "insights", gap = 8, role = "region", label = "Cases"},
		confirmation_result(p, st),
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

local function note(st, x, web)
	local show = st.note == x.id
	local body = x.body or x.text or ""
	local masked = redacted(body)
	local edit = st.edit == x.id and not masked
	local function curate(op, to) return deck.act("memory_curate", {op = op, id = x.id, version = x.version, to = to}) end
	local blocked = web or x.locked or x.archived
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
		show and masked and ui.text{key = "redacted", "Contains redacted text — edit in file on disk", tone = "waiting", wrap = true},
		show and edit and ui.field{key = "edit_body", value = st.text, bg = "bg_field", on_change = ui.intent("text")},
		show and N(ui.row, {key = "actions", gap = 5, wrap = true},
			ui.button{key = "edit", label = edit and "Cancel" or "Edit", disabled = blocked or masked,
				on_press = not blocked and not masked and ui.intent("edit", {id = x.id, text = body, version = x.version}) or nil},
			edit and ui.button{key = "save_note", label = "Save", disabled = not can_save, on_press = can_save and ui.intent("save_note") or nil},
			not edit and ui.button{key = "archive", label = "Archive", disabled = blocked, on_press = curate("archive")},
			not edit and ui.button{key = "move", label = x.tier == "loaded" and "Move to recall" or "Load into memory", disabled = blocked,
				on_press = curate("move", x.tier == "loaded" and "recall" or "memory")}))
end

local function memory(p, st)
	local m, web = p.memory, p.web
	local page, err = reply(p, st, "memory_list")
	local notes, seen = {}, {}
	for _, list in ipairs({m.recent or {}, page and page.items or {}}) do
		for _, x in ipairs(list) do
			if not seen[x.id] and matches(st, x) then notes[#notes + 1] = note(st, x, web) end
			seen[x.id] = true
		end
	end
	local cursor = page or m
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
		chips(st, "tier", {"all", "loaded", "recall"}),
		chips(st, "kind", {"all", "user", "memory", "fact", "preference", "lesson", "project"}),
		ui.column{key = "notes", gap = 7, role = "list", table.unpack(notes)},
		err and ui.text{key = "page_error", err, tone = "error", wrap = true},
		cursor.has_more and (cursor.next_cursor or "") ~= "" and ui.button{key = "more", label = "Load more", disabled = web,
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
	local s, web = p.safety, p.web
	return N(ui.row, {key = "safety", gap = 8, pad = 10, bg = "rail", radius = "radius.md", border = "line", wrap = true, role = "group", label = "Safety"},
		ui.toggle{key = "learning", label = "Learning paused", on = s.learning_paused, disabled = web and s.learning_paused,
			on_toggle = deck.act("set_learning_paused", {paused = not s.learning_paused})},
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

local pages = {chat = chat, inbox = inbox, memory = memory, insights = insights, log = ship_log}
local function body(p, st, compact)
	local sec = p.target or (p.want ~= "" and p.want_serial > st.seen and p.want or st.section)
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
	local learning = p.learning and not p.health.paused
	return N(ui.column, {key = "atlas", bg = "bg", grow = 1, role = "main", label = "Atlas"},
		ui.row{key = "header", h = 46, pad = {0, 14}, gap = 9, align = "center", bg = (ui.tokens.atlas_bg or "rail"), border = (ui.tokens.atlas_line or "line"),
			ui.text{key = "name", "✦  " .. p.name, weight = "semibold", fg = (ui.tokens.atlas_accent or "purple")},
			ui.text{key = "divider", "/", tone = "muted"},
			ui.text{key = "section", sec == "chat" and "Across projects" or title, weight = "semibold", w = "grow", clip = true},
			compact and ui.badge{key = "learning", learning and "Learning on" or "Paused", fg = learning and "green" or "warm", bg = (ui.tokens.atlas_sel or "sel")} or false,
			ui.button{key = "back", label = compact and "←" or "←  " .. p.back, h = 29, max_w = 240, clip = true, border = (ui.tokens.atlas_line or "line"), on_press = ui.intent("back", {focus = p.focus})},
			ui.button{key = "settings", icon = "sliders", h = 29, pad = {0, 6}, on_press = deck.act("set_focus", {widget = "settings"})},
			not compact and ui.button{key = "inspector", icon = p.right and "sidebar_right_on" or "sidebar_right", h = 29, pad = {0, 6}, on_press = deck.act("set_layout", {right_open = not p.right})} or false},
		ui.scroll{key = "sections", axis = "x", ui.tabs{key = "list", label = "Atlas", table.unpack(tabs)}},
		ui.separator{key = "section_line"},
		p.health.paused and ui.row{key = "health", gap = 6, pad = 8, wrap = true,
			ui.text{key = "reason", (p.health.error or "") ~= "" and p.health.error or "Model unavailable", tone = "error", wrap = true},
			not p.web and ui.button{key = "retry", label = "Retry", on_press = deck.act("atlas_health_retry", {})} or false},
		p.receipts ~= "" and ui.text{key = "receipts_warning", p.receipts, pad = 8, role = "alert", tone = "waiting", wrap = true},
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
	state = {schema = 1, defaults = {section = "chat", seen = 0, preview = "", cases = "open", query = "", remember = "", log_kind = "all",
		tier = "all", kind = "all", dismissed = false}, persist = {"section", "seen"}},
	select = function(v)
		local a, w = v.atlas or {}, v.window or {}
		local status, safety, desk = a.status or {}, a.safety or {}, v.status or {}
		local back = "Back to desk"
		for _, s in ipairs((v.sessions or {}).open or {}) do
			if s.id == (desk.return_session or desk.current_session) and not s.home and (s.title or "") ~= "" then back = s.title; break end
		end
		return {
			back = back, right = desk.right_open ~= false, allowed = desk.allowed or {}, host = desk.host_name or "Deckhand host",
			focus = desk.focus_widget == "atlas", target = desk.focus_widget == "atlas" and desk.focus_target or nil, want = w.atlas_section or "", want_serial = w.atlas_serial or 0, result = w.last_result or {},
			name = a.name or "Atlas", tab = a.tab or 0, pending = status.pending_proposals or a.pending or 0,
			learning = status.learning_on or (status.learning_on == nil and safety.atlas_learns and not safety.learning_paused),
			receipts = a.receipts_warning or "", notes = a.notes_warning or "", dismissed = a.dismissed_log or {},
			health = a.health or {}, safety = safety, inbox = a.inbox or {}, undo = a.undo or {},
			cases = a.cases or {}, findings = a.findings or {}, memory = a.memory or {}, log = a.log or {},
			web = (v.client or {}).platform == "web",
		}
	end,
	render = function(p, st, ctx) return body(p, st, ctx.profile == "compact") end,
	intents = {
		back = function(st, a)
			-- Menu deep links can show Atlas without ever opening the Home session.
			st.pending, st.draft, st.undo_since = nil, nil, nil
			if a.focus then deck.actions.dispatch(deck.act("set_focus", {widget = ""})) end
			deck.actions.dispatch(deck.act("set_home", {open = false}))
		end,
		section = function(st, a)
			st.section, st.pending, st.draft, st.undo_since = a.id, nil, nil, nil
			if a.serial > st.seen then st.seen = a.serial end
			if a.direct then deck.actions.dispatch(deck.act("set_focus", {widget = "atlas"})) end
		end,
		request = function(st, a)
			st.pending, st.draft = a, nil
			deck.actions.dispatch(deck.act(a.command, a.args))
		end,
		confirm = function(st, a)
			-- Retain the reply binding, not the one-shot token or preview arguments.
			st.pending = {command = a.command, seq = a.seq, args = {}}
			deck.actions.dispatch(deck.act(a.command, a.args))
		end,
		close = function(st) st.pending, st.draft = nil, nil end,
		draft = function(st, a) st.draft = a.value or "" end,
		preview = function(st, a) st.preview = st.preview == a.id and "" or a.id end,
		evidence = function(st, a) st.evidence = st.evidence ~= a.id and a.id or nil end,
		cases = function(st, a) st.cases, st.pending = a.group, nil end,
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
