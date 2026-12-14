-- deckhand.jobs: Jobs (D11). Every job note Deckhand schedules (deck.view.jobs: the scheduler's
-- rows, each with its owner from jobs_owner.odin, its note's schedule, limits, model and prompt,
-- and the run going now), seen two ways:
--   Project: the jobs the focused workspace owns (a Dry Dock's too: it is a workspace; no
--            workspace focused, as on Atlas's Home session: All jobs);
--   All jobs: every job, with its owner.
-- The kill switch pauses every job (jobs_pause) and resumes them (jobs_resume): neither takes an
-- `on`. Each job: Run now, Stop, Enable or Disable, Delete (the core asks first), Reassign owner
-- (job_owner_reassign: only its owner moves; its folder, id and every run's run_dir stay), its
-- run history and the running run's log. New job and Edit write the note (job_create, job_save is
-- the native sheet's: Edit opens the note itself).
--
-- Compact: the same controls with a narrower modal and wrapping actions.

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
	if (j.owner or "") ~= "" then return j.owner end
	return j.owner_kind == "atlas" and "Atlas" or j.owner_kind == "chats" and "Chats" or "Other"
end

-- the scope shown: the one chosen, but All where no workspace is focused (Home, Atlas's own
-- session): Project would be a disabled tab with nothing in it
local function scope_of(p, st)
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
	local list, by_owner = {}, {}
	for _, j in ipairs(p.items) do
		local kind = j.owner_kind
		if kind == "project" then kind = p.docks[j.owner_project] and "docks" or "projects" end
		local host = p.machines[j.machine] or "This Mac"
		local owner = owner_label(j)
		local match = scope == "all" or scope == kind or (scope == "project" and j.owner_project == p.project)
		if match and table.concat({j.name, owner, host, j.folder or ""}, " "):lower():find(query, 1, true) then
			-- Keep the row under the pointer while its owner picker is open.
			local label = st.reassign == j.id and st.original_group or (host .. " / " .. (kind == "other" and "Standalone" or owner))
			if not by_owner[label] then
				by_owner[label] = {label = label, jobs = {}}
				list[#list + 1] = by_owner[label]
			end
			local jobs = by_owner[label].jobs
			jobs[#jobs + 1] = j
		end
	end
	return list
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
local function history(p, j, web)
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
		(j.last_run or "") ~= "" and not web and ui.button{key = "report", label = "Open last report",
			on_press = deck.act("job_open", {job = j.id, what = "report"})})
end

local function job_row(p, st, j, web, group, compact)
	-- running: the row's own word (State), so Run now, Stop and Delete never disagree with its badge,
	-- whatever moment the runs list is from
	local running = j.running == true
	local open = st.open == j.id
	local facts = {}
	if (j.model or "") ~= "" then facts[#facts + 1] = j.model end
	if (j.timeout or 0) > 0 then facts[#facts + 1] = "timeout " .. duration(j.timeout) end
	local state, tone, icon = status(j)
	local select = ui.intent("open", {id = j.id})
	local schedule = (j.schedule or "manual") .. ((j.folder or "") ~= "" and " · " .. j.folder or "")
	local detail = open or scope_of(p, st) == "project" or p.project == 0
	return N(ui.column, {key = "job:" .. j.id, gap = 3, pad = {8, 10}, radius = "radius.md", role = "listitem", label = j.name,
		selected = open, bg = open and "rail" or nil, border = open and "sel" or nil},
		N(ui.row, {key = "head", gap = 6, align = "center", wrap = true},
			ui.icon{key = "glyph", name = icon, tone = tone},
			ui.button{key = "name", label = j.name, weight = "semibold", h = 27, pad = {0, 2}, max_w = compact and 130 or 320, clip = true, on_press = select},
			ui.spacer{key = "gap", grow = 1},
			scope_of(p, st) ~= "project" and ui.badge{key = "owner", owner_label(j), tone = "muted"},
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
			detail and not web and ui.button{h = 26, pad = {0, 7}, key = "edit", label = "Edit note", on_press = deck.act("job_open", {job = j.id, what = "note"})},
			ui.button{h = 26, pad = {0, 7}, key = "owner", label = detail and "Reassign owner" or "Owner…", tone = "muted", on_press = ui.intent("reassign", {id = j.id, group = group})},
			ui.button{h = 26, pad = {0, 7}, key = "delete", label = "Delete", tone = detail and "error" or "muted", disabled = running, on_press = deck.act("job_delete", {job = j.id})}),
		st.reassign == j.id and reassign(p, j),
		open and history(p, j, web))
end

local function body(p, st, compact)
	local scope = scope_of(p, st)
	local rows, filters = {}, {}
	for _, f in ipairs(FILTERS) do
		filters[#filters + 1] = ui.tab{key = f[1], label = f[2], active = scope == f[1], h = 29, pad = {0, 8},
			fg = scope == f[1] and "hi" or "muted", bg = scope == f[1] and "sel" or nil, on_press = ui.intent("scope", {scope = f[1]})}
	end
	filters[#filters + 1] = ui.tab{key = "project", label = p.project_label ~= "" and p.project_label or "This project", h = 29,
		active = scope == "project", disabled = p.project == 0, on_press = ui.intent("scope", {scope = "project"})}
	local running, waiting = 0, 0
	for _, j in ipairs(p.items) do
		if j.running then running = running + 1 end
		if j.last_status == "needs_you" or #(j.needs_you or {}) > 0 then waiting = waiting + 1 end
	end
	for i, group in ipairs(groups(p, st)) do
		rows[#rows + 1] = ui.text{key = "group:" .. i, group.label:upper() .. "   " .. #group.jobs, weight = "medium", tone = "muted", pad = {9, 4}}
		for _, j in ipairs(group.jobs) do
			rows[#rows + 1] = job_row(p, st, j, p.web, group.label, compact)
			rows[#rows + 1] = ui.separator{key = "line:" .. j.id}
		end
	end
	local result = p.result
	local replied = (result.seq or 0) > st.seq and result.command == "job_create"
	local creating = st.creating and ((result.seq or 0) == st.seq or (replied and not result.ok))
	local close = ui.intent("close")
	return N(ui.column, {key = "jobs", gap = 10, pad = compact and 6 or {8, 16}, grow = 1, role = "region", label = "Jobs"},
		ui.scroll{key = "filters", axis = "x", h = 31, ui.tabs{key = "scope", label = "Scope", table.unpack(filters)}},
		ui.row{key = "head", gap = 10, pad = compact and 10 or {16, 18}, align = "center", wrap = true, bg = "sel", border = "line", radius = "radius.lg",
			ui.column{key = "hero", gap = 7, w = compact and "100%" or "74%",
				ui.text{key = "eyebrow", "ALL MACHINES", fg = "hi", weight = "medium"},
				ui.text{key = "title", "All jobs", weight = "semibold", role = "heading"},
				not compact and ui.text{key = "hint", "Standalone jobs belong to no project. Each has its own run folder.", tone = "secondary", wrap = true} or false,
				ui.row{key = "metrics", gap = 12, wrap = true,
					ui.text{key = "total", #p.items .. " total", weight = "medium"},
					ui.text{key = "running", running .. " running", fg = "hi", weight = "medium"},
					ui.text{key = "waiting", waiting .. " need you", fg = "warm", weight = "medium"},
					p.other_machines > 0 and ui.text{key = "remote", p.other_machines .. " on other machines", tone = "muted"} or false}},
			ui.spacer{key = "cta_space", grow = 1},
			ui.button{key = "new", h = 30, bg = "hi", fg = "text_on_accent", icon = "plus", label = "New job", on_press = ui.intent("new", {seq = result.seq or 0})}},
		creating and ui.dialog{key = "form", label = "New job", modal = true, w = compact and 330 or 540, on_toggle = close,
			ui.text{key = "title", "New job", weight = "semibold", pad = 12},
			ui.use("deckhand.job_sheet", {key = "sheet:" .. st.form_id, w = "grow"}),
			replied and ui.text{key = "error", result.error, tone = "error", wrap = true} or false,
			ui.button{key = "cancel", label = "Cancel", on_press = close}},
		ui.field{key = "search", h = 33, bg = "bg_field", border = "line", value = st.query,
			placeholder = "Filter by job, owner, host or folder", on_change = ui.intent("search")},
		#rows == 0 and ui.text{key = "empty", st.query ~= "" and "No matching jobs" or (scope == "project" and "No jobs belong to this workspace" or "No jobs yet"), tone = "muted"},
		ui.scroll{key = "list", grow = 1, gap = 2, pad = {0, 0, 24, 0}, role = "list", table.unpack(rows)},
		kill_switch(p))
end

return ui.component{
	id = "deckhand.jobs",
	slot = "workspace.jobs", -- deckhand.work's Jobs mode (Atlas › Jobs places it too)
	state = {schema = 1, defaults = {scope = "project", open = "", reassign = "", creating = false,
		seq = 0, form_id = 0, query = ""}, persist = {"scope"}},
	select = function(v)
		local j = v.jobs or {}
		local st = v.status or {}
		local project, label = 0, ""
		for _, s in ipairs((v.sessions or {}).open or {}) do
			if s.id == st.current_session and not s.home then project = s.project or 0 end
		end
		for _, w in ipairs(j.workspaces or {}) do if w.id == project then label = w.label end end
		local ws, docks, machines = v.workspaces or {}, {}, {}
		for _, d in ipairs(ws.docks or {}) do if (d.project or 0) ~= 0 then docks[d.project] = true end end
		for _, m in ipairs(ws.machines or {}) do machines[m.no] = m.name end
		local result = (v.window or {}).last_result or {}
		return {
			docks = docks, machines = machines, result = {seq = result.seq, command = result.command, ok = result.ok, error = result.error},
			items = j.items or {}, runs = j.runs or {}, workspaces = j.workspaces or {}, paused = j.paused == true,
			limit_reached = j.limit_reached == true, other_machines = j.other_machines or 0,
			project = project, project_label = label, web = (v.client or {}).platform == "web",
		}
	end,
	render = function(p, st, ctx) return body(p, st, false) end,
	compact = function(p, st, ctx) return body(p, st, true) end,
	intents = {
		scope = function(st, a) st.scope, st.open, st.reassign = a.scope, "", "" end,
		search = function(st, a) st.query = a.value or "" end,
		open = function(st, a) st.open = st.open == a.id and "" or a.id end,
		reassign = function(st, a) st.reassign, st.original_group = st.reassign == a.id and "" or a.id, a.group end,
		new = function(st, a) st.creating, st.seq, st.form_id = true, a.seq, st.form_id + 1 end,
		close = function(st) st.creating = false end,
	},
}
