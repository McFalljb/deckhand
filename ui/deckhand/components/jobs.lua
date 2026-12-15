-- deckhand.jobs: Jobs (D11). Every job note Deckhand schedules (deck.view.jobs: the scheduler's
-- rows, each with its owner from jobs_owner.odin, its note's schedule, limits, model and prompt,
-- and the run going now), seen two ways:
--   Project: the jobs the focused workspace owns (a Dry Dock's too: it is a workspace; no
--            workspace focused, as on Atlas's Home session: All jobs);
--   All jobs: every job, with its owner.
-- The kill switch pauses every job (jobs_pause) and resumes them (jobs_resume): neither takes an
-- `on`. Each job: Run now, Stop, Enable or Disable, Delete (the core asks first), Reassign owner
-- (job_owner_reassign: only its owner moves; its folder, id and every run's run_dir stay), its
-- run history and the running run's log. The local sheet edits whole notes; a browser
-- can create a simple prompt or inspect listed metadata. Compact manages existing jobs.

local function N(ctor, props, ...)
	for i = 1, select("#", ...) do
		local c = select(i, ...)
		if c then props[#props + 1] = c end
	end
	return ctor(props)
end

local FILTERS = {{"all", "All"}, {"projects", "Projects"}, {"docks", "Dry Docks"}, {"other", "Standalone"}, {"atlas", "Atlas"}, {"chats", "Chats"}}

local function duration(s)
	s = s or 0
	if s < 60 then return s .. " s" end
	if s < 3600 then return math.floor(s / 60) .. " min" end
	return math.floor(s / 3600) .. " h " .. math.floor((s % 3600) / 60) .. " min"
end

local function owner_label(j)
	if j.owner_kind == "other" then return "Standalone" end
	if (j.owner or "") ~= "" then return j.owner end
	return j.owner_kind == "atlas" and "Atlas" or j.owner_kind == "chats" and "Chats" or "Other"
end

-- the scope shown: the one chosen, but All where no workspace is focused (Home, Atlas's own
-- session): Project would be a disabled tab with nothing in it
local function scope_of(p, st)
	if p.global then return st.filter or "all" end
	if st.scope == "project" and p.project == 0 then return "all" end
	return st.scope
end

local function status(j)
	if j.running then return "Running", "accent", "mark_working" end
	if j.last_status == "needs_you" or #(j.needs_you or {}) > 0 then return "Needs you", "waiting", "alert" end
	if j.broken then return "Invalid note", "error", "alert" end
	if j.paused then return "Paused", "muted", "pause" end
	if j.queued then return "Queued", "waiting", "clock" end
	if j.last_status == "ok" then return "Passed", "done", "check" end
	if (j.last_status or "") ~= "" then return (j.last_status:gsub("_", " ")), "error", "alert" end
	if not j.enabled then return "Disabled", "muted", "pause" end
	return "Ready", "muted", "clock"
end

local function groups(p, st)
	local scope, query = scope_of(p, st), st.query:lower()
	local list, hosts = {}, {}
	local function machine(no, name, status)
		local group = {no = no, name = name, status = status, count = 0, owners = {}, by_owner = {}}
		list[#list + 1], hosts[no] = group, group
	end
	machine(0, p.host, "this Mac")
	if p.enabled and scope ~= "project" then
		for _, m in ipairs(p.links) do machine(m.no, m.name, m.label or m.status) end
	end
	for _, source in ipairs({p.items, p.remote}) do for _, j in ipairs(source) do
		local group, kind = hosts[j.machine or 0], j.owner_kind
		if kind == "project" then kind = p.docks[j.owner_project] and "docks" or "projects" end
		local owner = owner_label(j)
		local match = scope == "all" or scope == kind or (scope == "project" and j.owner_project == p.project)
		if group and (source ~= p.remote or group.no ~= 0) and match and table.concat({j.name, owner, group.name, j.folder or ""}, " "):lower():find(query, 1, true) then
			-- Keep the row under the pointer while its owner picker is open.
			local label = group.no == 0 and st.reassign == j.id and st.original_group or owner
			if not group.by_owner[label] then
				group.by_owner[label] = {label = label, jobs = {}}
				group.owners[#group.owners + 1] = group.by_owner[label]
			end
			group.count = group.count + 1
			table.insert(group.by_owner[label].jobs, j)
		end
	end end
	return list
end

-- A mirrored job ID can be identical to a local one. Never give this row
-- local controls, a local note, or an inspector selection.
local function remote_row(j)
	local state, tone, icon = status(j)
	local why = table.concat(j.needs_you or {}, " · ")
	return ui.column{key = "remote:" .. j.machine .. ":" .. j.id, pad = {8, 12}, gap = 4,
		ui.row{key = "head", gap = 8, align = "center",
			ui.icon{key = "icon", name = icon, tone = tone},
			ui.text{key = "name", j.name, weight = "semibold", w = "grow", clip = true},
			ui.badge{key = "status", state, tone = tone}},
		ui.text{key = "schedule", (j.schedule or "") .. " · Read only", tone = "muted", clip = true},
		why ~= "" and ui.text{key = "why", why, tone = "waiting", wrap = true} or
			(j.last_headline or "") ~= "" and ui.text{key = "headline", j.last_headline, tone = "secondary", wrap = true} or false}
end

local function run_of(p, id)
	for _, r in ipairs(p.runs) do if r.job_id == id then return r end end
	return nil
end

local function kill_switch(p)
	return N(ui.row, {key = "kill", gap = 6, align = "center", pad = {2, 8}, radius = "radius.md", border = "line",
		bg = p.paused and "pop" or "rail", role = p.paused and "alert" or "status", label = "All jobs"},
		ui.text{key = "state", p.paused and "All jobs are paused" or "Jobs run on their schedules", weight = "medium", tone = p.paused and "waiting" or "default"},
		p.limit_reached and ui.badge{key = "limit", "Spending limit reached", tone = "error"},
		ui.spacer{key = "gap", grow = 1},
		p.paused and ui.button{key = "resume", label = "Resume all", on_press = deck.act("jobs_resume", {})}
			or ui.button{key = "pause", label = "Pause all", on_press = deck.act("jobs_pause", {})})
end

-- Reassign owner: a workspace, Atlas, Chats or none (job_owner_reassign keeps folder and run_dir)
local function reassign(p, j)
	local kids = {}
	for _, w in ipairs(p.workspaces) do
		kids[#kids + 1] = ui.button{key = "to:" .. w.id, label = w.label, selected = j.owner_project == w.id,
			on_press = deck.act("job_owner_reassign", {job = j.id, project_id = w.id})}
	end
	for _, o in ipairs({{"atlas", "Atlas"}, {"chats", "Chats"}, {"none", "None"}}) do
		kids[#kids + 1] = ui.button{key = "to:" .. o[1], label = o[2], selected = j.owner_kind == o[1],
			on_press = deck.act("job_owner_reassign", {job = j.id, owner = o[1]})}
	end
	return ui.column{key = "reassign", gap = 4, role = "group", label = "Reassign owner",
		ui.text{key = "title", "Owner (where it runs and its run folders stay)", tone = "secondary", wrap = true},
		ui.row{key = "owners", gap = 4, wrap = true, table.unpack(kids)},
	}
end

-- the run history (the note's run lines, newest first) and the running run's log
local function history(p, j, compact)
	local lines = {}
	for i, l in ipairs(j.history or {}) do
		lines[#lines + 1] = ui.text{key = "run:" .. i, l, tone = i == 1 and "default" or "secondary", wrap = true}
	end
	-- the run going now's log: only while the row says it runs (the runs may say an older moment)
	local r = j.running == true and run_of(p, j.id) or nil
	return N(ui.column, {key = "history", gap = 4, pad = 8, bg = "bg_panel", radius = "radius.md", role = "log", label = "Run history"},
		ui.text{key = "title", "Run history", weight = "semibold"},
		#lines == 0 and ui.text{key = "none", "No runs yet", tone = "muted"},
		#lines > 0 and ui.column{key = "runs", gap = 2, role = "list", table.unpack(lines)},
		r and N(ui.column, {key = "log", gap = 2, role = "log", label = "Log"},
			ui.text{key = "title", "Running " .. r.id .. " · " .. duration(r.duration) .. " · " .. (r.turns or 0) .. " turns", weight = "medium"},
			ui.text{key = "tail", (r.log_tail or "") ~= "" and r.log_tail or "No output yet", tone = "secondary", wrap = true}),
		(j.last_run or "") ~= "" and not compact and ui.button{key = "report", label = "Open last report",
			on_press = deck.act("job_open", {job = j.id, what = "report"})})
end

local function edit_form(j, web)
	if web then return ui.button{key = "edit_form", label = "View job…", h = 27, fg = "hi",
		on_press = ui.intent("view_job", {id = j.id})} end
	return ui.button{key = "edit_form", label = "Edit job…", h = 27, fg = "hi", on_press = {kind = "native", action = "job_form_load", args = {job = j.id}}}
end

local function job_row(p, st, j, web, group, compact, selected)
	-- running: the row's own word (State), so Run now, Stop and Delete never disagree with its badge,
	-- whatever moment the runs list is from
	local running = j.running == true
	local open = selected or st.open == j.id
	local facts = {}
	if (j.model or "") ~= "" then facts[#facts + 1] = j.model end
	if (j.timeout or 0) > 0 then facts[#facts + 1] = "timeout " .. duration(j.timeout) end
	local state, tone, icon = status(j)
	local select = ui.intent("open", {id = j.id, pick = p.global and not compact, show = p.global and not compact and not p.right})
	local schedule = (j.schedule or "manual") .. (open and (j.folder or "") ~= "" and " · " .. j.folder or "")
	if p.global and not compact then
		return ui.row{key = "job:" .. j.id, h = 63, pad = {6, 12}, gap = 10, align = "center", radius = "radius.md",
			role = "listitem", label = j.name, bg = selected and "rail" or nil, border = selected and "sel" or nil,
			ui.icon{key = "glyph", name = icon, tone = tone},
			ui.column{key = "description", grow = 1, gap = 2,
				ui.button{key = "name", label = j.name, weight = "semibold", w = "grow", h = 25, pad = {0, 2}, clip = true, on_press = select},
				ui.text{key = "schedule", schedule, tone = "muted", clip = true}},
			ui.text{key = "status", state, tone = tone},
			ui.button{key = "more", icon = "chevron_right", w = 26, pad = {0, 4}, on_press = select}}
	end
	local detail = open or scope_of(p, st) == "project" or p.project == 0
	return N(ui.column, {key = "job:" .. j.id, gap = 3, pad = {8, 10}, radius = "radius.md", role = "listitem", label = j.name,
		selected = open, bg = open and "rail" or nil, border = open and "sel" or nil},
		N(ui.row, {key = "head", gap = 6, align = "center", wrap = true},
			ui.icon{key = "glyph", name = icon, tone = tone},
			ui.button{key = "name", label = j.name, weight = "semibold", h = 27, pad = {0, 2}, max_w = compact and 130 or 320, clip = true, on_press = select},
			ui.spacer{key = "gap", grow = 1},
			scope_of(p, st) ~= "project" and j.owner_kind ~= "other" and ui.badge{key = "owner", owner_label(j), tone = "muted"},
			ui.text{key = running and "running" or "status", state, tone = tone},
			(j.unread or 0) > 0 and ui.badge{key = "unread", tostring(j.unread), tone = "accent"},
			ui.button{key = "more", icon = open and "chevron_down" or "chevron_right", tone = "secondary", w = 26, h = 26, pad = {0, 4}, on_press = select}),
		open and (j.progress or "") ~= "" and ui.text{key = "progress", j.progress, tone = "accent"},
		open and (j.last_headline or "") ~= "" and ui.text{key = "headline", j.last_headline, tone = "secondary", wrap = true},
		(j.error or "") ~= "" and ui.text{key = "error", j.error, tone = "error", wrap = true},
		(j.paused_why or "") ~= "" and ui.text{key = "why", j.paused_why, tone = "waiting", wrap = true},
		open and (j.prompt or "") ~= "" and ui.text{key = "prompt", j.prompt, tone = "muted", wrap = true},
		open and #facts > 0 and ui.text{key = "facts", table.concat(facts, " · "), tone = "muted", wrap = true},
		detail and ui.text{key = "schedule", schedule, pad = {0, 0, 0, 22}, tone = "muted", clip = true},
		N(ui.row, {key = "actions", gap = 4, align = "center", wrap = detail or compact},
			not detail and ui.text{key = "schedule", schedule, w = "grow", pad = {0, 0, 0, 22}, tone = "muted", clip = true},
			detail and not running and ui.button{h = 26, pad = {0, 7}, key = "run", label = "Run now", icon = "play", tone = "accent", disabled = p.paused, on_press = deck.act("job_run_now", {job = j.id})},
			detail and running and ui.button{h = 26, pad = {0, 7}, key = "stop", label = "Stop", on_press = deck.act("job_stop", {job = j.id})},
			detail and j.paused and ui.button{h = 26, pad = {0, 7}, key = "resume", label = "Resume", on_press = deck.act("jobs_resume", {job = j.id})},
			detail and not j.paused and ui.button{h = 26, pad = {0, 7}, key = "pause_one", label = "Pause", on_press = deck.act("jobs_pause", {job = j.id})},
			detail and ui.toggle{h = 26, key = "enabled", label = "Enabled", on = j.enabled, on_toggle = deck.act("job_set_enabled", {job = j.id, on = not j.enabled})},
			detail and not compact and edit_form(j, web),
			detail and not compact and ui.button{h = 26, pad = {0, 7}, key = "edit", label = web and "Open note" or "Edit note", on_press = deck.act("job_open", {job = j.id, what = "note"})},
			ui.button{h = 26, pad = {0, 7}, key = "owner", label = detail and "Reassign owner" or "Owner…", tone = "muted", on_press = ui.intent("reassign", {id = j.id, group = group})},
			ui.button{h = 26, pad = {0, 7}, key = "delete", label = "Delete", tone = detail and "error" or "muted", disabled = running, on_press = deck.act("job_delete", {job = j.id})}),
		st.reassign == j.id and reassign(p, j),
		open and history(p, j, compact))
end

-- The cross-workspace page keeps selection next to the list. Its actions use the
-- selected job id, never the session behind this page or a filtered-out row.
local function inspector(p, st, j, group)
	local head = ui.row{key = "header", h = 46, pad = {0, 14}, align = "center",
		ui.text{key = "title", "Job details", w = "grow", weight = "semibold"},
		ui.button{key = "hide", icon = "sidebar_right", pad = {0, 4}, on_press = deck.act("set_layout", {right_open = false})}}
	if not j then return ui.column{key = "details", w = 306, bg = "rail", head, ui.text{key = "empty", "No job selected", pad = 16, tone = "muted"}} end
	local state, tone = status(j)
	local tabs = {}
	for _, label in ipairs({"Overview", "Runs", "Note"}) do
		tabs[#tabs + 1] = ui.tab{key = label, label = label, active = st.detail == label, w = 88, justify = "center", h = 28,
			bg = st.detail == label and "sel" or nil, on_press = ui.intent("detail", {tab = label})}
	end
	local note = st.detail == "Note"
	return ui.column{key = "details", w = 306, h = "grow", bg = "rail", head, ui.separator{key = "line"},
		N(ui.scroll, {key = "job_details:" .. j.id, w = 306, grow = 1, pad = 16, gap = 14},
			ui.row{key = "state", align = "center", ui.text{key = "host", (p.machines[j.machine] or "This Mac"):upper(), tone = "muted", w = "grow"},
				ui.text{key = "status", state, tone = tone}},
			ui.text{key = "name", j.name, weight = "bold", role = "heading", wrap = true},
			N(ui.column, {key = "summary", bg = "sel", pad = 14, gap = 8, radius = "radius.md"},
				ui.text{key = "owner_label", "Belongs to", tone = "muted"}, ui.text{key = "owner", owner_label(j), weight = "semibold", wrap = true},
				(j.folder or "") ~= "" and ui.text{key = "location", "Runs in", tone = "muted"},
				(j.folder or "") ~= "" and ui.text{key = "folder", j.folder, fg = "hi", w = 244, wrap = true},
				ui.text{key = "schedule", j.schedule or "Manual", tone = "secondary", wrap = true}),
			N(ui.row, {key = "actions", gap = 6, wrap = true},
				ui.button{key = "run", label = j.running and "Stop" or "Run now", icon = j.running and "pause" or "play", bg = "hi", fg = "text_on_accent",
					disabled = not j.running and p.paused, on_press = deck.act(j.running and "job_stop" or "job_run_now", {job = j.id})},
				ui.button{key = "pause", label = j.paused and "Resume" or "Pause", on_press = deck.act(j.paused and "jobs_resume" or "jobs_pause", {job = j.id})}),
			edit_form(j, p.web),
			ui.tabs{key = "detail", label = "Job details", h = 34, w = "100%", pad = 3, bg = "bg", table.unpack(tabs)},
			st.detail == "Runs" and history(p, j, false),
			st.detail ~= "Runs" and ui.text{key = "prompt", (j.prompt or "") ~= "" and j.prompt or "No prompt available", wrap = true, tone = "secondary"},
			not note and (j.progress or "") ~= "" and ui.text{key = "progress", j.progress, wrap = true, fg = "hi"},
			not note and (j.last_headline or "") ~= "" and ui.text{key = "headline", j.last_headline, wrap = true},
			(j.error or "") ~= "" and ui.text{key = "error", j.error, tone = "error", wrap = true},
			(j.paused_why or "") ~= "" and ui.text{key = "why", j.paused_why, tone = "waiting", wrap = true},
			note and (j.model or "") ~= "" and ui.text{key = "model", j.model, wrap = true},
			note and (j.timeout or 0) > 0 and ui.text{key = "timeout", "Timeout: " .. duration(j.timeout)},
			note and ui.button{key = "edit", label = p.web and "Open note →" or "Edit note →", fg = "hi", on_press = deck.act("job_open", {job = j.id, what = "note"})},
			note and ui.toggle{key = "enabled", label = "Enabled", on = j.enabled, on_toggle = deck.act("job_set_enabled", {job = j.id, on = not j.enabled})},
			note and ui.button{key = "reassign_owner", label = "Reassign owner…", on_press = ui.intent("reassign", {id = j.id, group = group})},
			note and st.reassign == j.id and reassign(p, j),
			note and ui.button{key = "delete", label = "Delete job…", tone = "error", disabled = j.running, on_press = deck.act("job_delete", {job = j.id})})}
end

local function body(p, st, compact)
	local scope = scope_of(p, st)
	local rows, filters = {}, {}
	local title = p.project_label ~= "" and p.project_label or "This project"
	for _, f in ipairs(FILTERS) do
		if scope == f[1] then title = f[2] end
		filters[#filters + 1] = ui.tab{key = f[1], label = f[2], active = scope == f[1], h = 29, pad = {0, 8},
			fg = scope == f[1] and "hi" or "muted", bg = scope == f[1] and "sel" or nil, on_press = ui.intent(p.global and "filter" or "scope", {scope = f[1]})}
	end
	if not p.global then filters[#filters + 1] = ui.tab{key = "project", label = p.project_label ~= "" and p.project_label or "This project", h = 29,
		active = scope == "project", disabled = p.project == 0, on_press = ui.intent("scope", {scope = "project"})} end
	local total, running, waiting = 0, 0, 0
	local visible, selected, owner = groups(p, st)
	local headers = p.enabled and scope ~= "project"
	if p.global and not compact and not (headers and st.folded["machine:0"]) then
		for _, group in ipairs(visible[1].owners) do
			for _, j in ipairs(group.jobs) do
				if not selected or j.id == st.open then selected, owner = j, group.label end
			end
		end
	end
	for _, m in ipairs(visible) do
		local key = "machine:" .. m.no
		local closed = headers and st.folded[key]
		if headers and (m.count > 0 or scope == "all" and st.query == "") then
			rows[#rows + 1] = ui.button{key = key, label = "On " .. m.name, desc = m.status .. " · " .. m.count,
				icon = closed and "chevron_right" or "chevron_down", h = 32, w = "grow", weight = "semibold", bg = "rail",
				on_press = ui.intent("fold", {key = key})}
		end
		for i, group in ipairs(m.owners) do
			if not closed then rows[#rows + 1] = ui.text{key = "group:" .. m.no .. ":" .. i, group.label:upper() .. "   " .. #group.jobs, weight = "medium", tone = "muted", pad = {9, 4}} end
			for _, j in ipairs(group.jobs) do
				total = total + 1
				if j.running then running = running + 1 end
				if j.last_status == "needs_you" or #(j.needs_you or {}) > 0 then waiting = waiting + 1 end
				if not closed then
					rows[#rows + 1] = m.no == 0 and job_row(p, st, j, p.web, group.label, compact, j == selected) or remote_row(j)
					rows[#rows + 1] = ui.separator{key = "line:" .. m.no .. ":" .. j.id}
				end
			end
		end
	end
	local hint = (scope == "other" or p.global) and "Standalone jobs belong to no project. Each has its own run folder." or nil
	if st.query ~= "" then hint = "Matching “" .. st.query .. "”" end
	local list = N(ui.column, {key = "jobs", gap = 10, pad = compact and 6 or {8, 16}, grow = 1, role = "region", label = "Jobs"},
		p.global and ui.row{key = "address", h = 42, gap = 7, align = "center",
			ui.icon{key = "clock", name = "clock", fg = "hi"}, ui.text{key = "title", "/   All jobs", weight = "semibold", w = "grow"},
			ui.button{key = "back", label = "←  " .. p.back, h = 29, max_w = 260, clip = true, border = "line", on_press = deck.act("set_left_tab", {tab = "sessions", keep_layout = true})},
			not compact and ui.button{key = "inspector", icon = p.right and "sidebar_right_on" or "sidebar_right", pad = {0, 4}, on_press = deck.act("set_layout", {right_open = not p.right})} or false},
		ui.scroll{key = "filters", axis = "x", h = 31, ui.tabs{key = "scope", label = "Scope", table.unpack(filters)}},
		ui.row{key = "head", gap = 10, pad = compact and 10 or {16, 18}, align = "center", wrap = true, bg = "sel", border = "line", radius = "radius.lg",
			ui.column{key = "hero", gap = 7, w = compact and "100%" or "74%",
				ui.text{key = "eyebrow", scope == "project" and "THIS WORKSPACE" or "ALL MACHINES", fg = "hi", weight = "medium"},
				ui.text{key = "title", scope == "all" and "All jobs" or title, weight = "bold", role = "heading"},
				not compact and hint and ui.text{key = "hint", hint, tone = "secondary", wrap = true} or false,
				ui.row{key = "metrics", gap = 12, wrap = true,
					ui.text{key = "total", total .. " total", weight = "medium"},
					ui.text{key = "running", running .. " running", fg = "hi", weight = "medium"},
					ui.text{key = "waiting", waiting .. " need you", fg = "warm", weight = "medium"},
					scope == "all" and st.query == "" and p.enabled and p.other_machines > 0 and ui.text{key = "remote", p.other_machines .. " on other machines", tone = "muted"} or false}},
			ui.spacer{key = "cta_space", grow = 1},
			ui.use("deckhand.job_sheet", {key = "sheet"}),
			st.view_job and ui.use("deckhand.job_sheet", {key = st.view_job}) or false},
		ui.field{key = "search", h = 33, bg = "bg_field", border = "line", value = st.query,
			placeholder = "Filter by job, owner, host or folder", on_change = ui.intent("search")},
		#rows == 0 and ui.text{key = "empty", st.query ~= "" and "No matching jobs" or (scope == "project" and "No jobs belong to this workspace" or "No jobs yet"), tone = "muted"},
		ui.scroll{key = "list", grow = 1, gap = 2, pad = {0, 0, 24, 0}, role = "list", table.unpack(rows)},
		kill_switch(p))
	if not p.global or compact or not p.right then return list end
	return ui.row{key = "all_jobs", grow = 1, align = "stretch", list, inspector(p, st, selected, owner)}
end

return ui.component{
	id = "deckhand.jobs",
	slot = "workspace.jobs", -- deckhand.work's Jobs mode (Atlas › Jobs places it too)
	state = {schema = 1, defaults = {folded = {}, scope = "project", open = "", reassign = "", query = "", detail = "Overview"}, persist = {"scope"}, retain = {"query", "open", "detail", "filter", "folded"}},
	select = function(v)
		local j = v.jobs or {}
		local st = v.status or {}
		local project, label, back = st.session_project or 0, "", "Back to desk"
		if st.session_project == nil or st.left_tab == "all_jobs" then
			for _, s in ipairs((v.sessions or {}).open or {}) do
				if s.id == st.current_session then
					project = not s.home and s.project or 0
					if (s.title or "") ~= "" then back = s.title end
					break
				end
			end
		end
		for _, w in ipairs(j.workspaces or {}) do if w.id == project then label = w.label end end
		local ws, docks, machines = v.workspaces or {}, {}, {}
		for _, d in ipairs(ws.docks or {}) do if (d.project or 0) ~= 0 then docks[d.project] = true end end
		for _, m in ipairs(ws.machines or {}) do machines[m.no] = m.name end
		return {
			host = ws.host or "This Mac", enabled = ws.machines_enabled == true or (ws.machines_enabled ~= false and #(ws.machines or {}) > 0),
			links = ws.machines or {}, remote = j.remote or {}, docks = docks, machines = machines, global = st.left_tab == "all_jobs", right = st.right_open ~= false, back = back,
			items = j.items or {}, runs = j.runs or {}, workspaces = j.workspaces or {}, paused = j.paused == true,
			limit_reached = j.limit_reached == true, other_machines = j.other_machines or 0,
			project = project, project_label = label, web = (v.client or {}).platform == "web",
		}
	end,
	render = function(p, st, ctx) return body(p, st, false) end,
	compact = function(p, st, ctx) return body(p, st, true) end,
	intents = {
		fold = function(st, a) st.folded[a.key] = not st.folded[a.key] end,
		view_job = function(st, a)
			st.view_seq = (st.view_seq or 0) + 1
			st.view_job = "view:" .. a.id .. ":" .. st.view_seq
			deck.actions.dispatch(deck.act("job_runs", {job = a.id, limit = 30}))
		end,
		scope = function(st, a) st.scope, st.open, st.reassign = a.scope, "", "" end,
		search = function(st, a) st.query = a.value or "" end,
		filter = function(st, a) st.filter, st.open, st.reassign, st.detail = a.scope, "", "", "Overview" end,
		detail = function(st, a) st.detail = a.tab end,
		open = function(st, a)
			st.open = a.pick and a.id or (st.open == a.id and "" or a.id)
			st.detail, st.reassign = "Overview", ""
			if a.show then deck.actions.dispatch(deck.act("set_layout", {right_open = true})) end
		end,
		reassign = function(st, a) st.reassign, st.original_group = st.reassign == a.id and "" or a.id, a.group end,
	},
}
