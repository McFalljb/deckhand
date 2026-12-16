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

local k = ui.kit
local PAUSE_HELP = "Pausing prevents future starts, including later steps of this run; it does not interrupt a step in progress."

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
	if j.running then return k.status{key = "running", label = "Running", state = "working"} end
	if j.broken then return k.status{key = "status", label = "Invalid note", state = "error"} end
	if j.last_status == "needs_you" or #(j.needs_you or {}) > 0 then return k.status{key = "status", label = "Needs you", state = "waiting"} end
	if j.queued then return k.status{key = "status", label = "Queued", state = "ready", icon = "clock"} end
	if (j.last_status or ""):match("^stopped") or j.last_status == "failed" and j.last_headline == "stopped by the user" then
		return k.status{key = "status", state = "stopped"}
	end
	if j.paused and ((j.last_status or "") == "" or j.last_status == "ok") then return false end
	if j.last_status == "ok" then return k.status{key = "status", label = "Passed", state = "success"} end
	if (j.last_status or "") ~= "" then
		return k.status{key = "status", label = j.last_status:gsub("_", " "), state = (j.last_status == "quiet" or j.last_status == "unchanged") and "idle" or "error"}
	end
	if j.enabled == false then return k.status{key = "status", label = "Disabled", state = "idle"} end
	return k.status{key = "status", state = j.enabled and "ready" or "unknown"}
end

local function paused(j)
	return j.paused and k.status{key = "paused", label = "Paused", state = "idle", icon = "pause"} or false
end

local function execution(p, j, primary)
	if j.running then return k.button{key = "stop", label = "Stop run", icon = "stop", intent = "danger", on_press = deck.act("job_stop", {job = j.id})} end
	return k.button{key = "run", label = "Run now", icon = "play", intent = primary and "primary" or "secondary",
		disabled = p.paused, on_press = deck.act("job_run_now", {job = j.id})}
end

local function pause_job(j)
	return k.button{key = j.paused and "resume" or "pause_one", label = j.paused and "Resume job" or "Pause job",
		icon = j.paused and "play" or "pause", intent = "quiet",
		on_press = deck.act(j.paused and "jobs_resume" or "jobs_pause", {job = j.id})}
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
	local why = table.concat(j.needs_you or {}, " · ")
	return ui.column{key = "remote:" .. j.machine .. ":" .. j.id, pad = {8, 12}, gap = 4,
		ui.row{key = "head", gap = 8, align = "center", wrap = true,
			ui.text{key = "name", j.name, weight = "medium", wrap = true}, status(j), paused(j)},
		ui.text{key = "schedule", (j.schedule or "") .. " · Read only", tone = "secondary", clip = true},
		why ~= "" and ui.text{key = "why", why, tone = "waiting", wrap = true} or
			(j.last_headline or "") ~= "" and ui.text{key = "headline", j.last_headline, tone = "secondary", wrap = true} or false}
end

local function run_of(p, id)
	for _, r in ipairs(p.runs) do if r.job_id == id then return r end end
	return nil
end

local function kill_switch(p)
	return k.toolbar{key = "kill", label = "All jobs on " .. p.host,
		ui.text{key = "state", (p.paused and "All jobs are paused · " or "") .. p.host, tone = "secondary", w = 210, clip = true,
			ui.tooltip{key = "tip", p.host}},
		p.limit_reached and k.status{key = "limit", label = "Spending limit reached", state = "error"} or false,
		k.button{key = p.paused and "resume" or "pause", label = p.paused and "Resume all jobs" or "Pause all jobs",
			icon = p.paused and "play" or "pause",
			on_press = deck.act(p.paused and "jobs_resume" or "jobs_pause", {})}}
end

-- Reassign owner: a workspace, Atlas, Chats or none (job_owner_reassign keeps folder and run_dir)
local function reassign(p, j)
	local kids = {}
	for _, w in ipairs(p.workspaces) do
		kids[#kids + 1] = k.button{key = "to:" .. w.id, label = w.label, selected = j.owner_project == w.id,
			on_press = deck.act("job_owner_reassign", {job = j.id, project_id = w.id})}
	end
	for _, o in ipairs({{"atlas", "Atlas"}, {"chats", "Chats"}, {"none", "None"}}) do
		kids[#kids + 1] = k.button{key = "to:" .. o[1], label = o[2], selected = j.owner_kind == o[1],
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
		#lines == 0 and ui.text{key = "none", r and "No completed runs yet" or "No runs yet", tone = "secondary"},
		#lines > 0 and ui.column{key = "runs", gap = 2, role = "list", table.unpack(lines)},
		r and N(ui.column, {key = "log", gap = 2, role = "log", label = "Log"},
			ui.text{key = "title", "Running " .. r.id .. " · " .. duration(r.duration) .. " · " .. (r.turns or 0) .. " turns", weight = "medium"},
			ui.text{key = "tail", (r.log_tail or "") ~= "" and r.log_tail or "No output yet", tone = "secondary", wrap = true}),
		(j.last_run or "") ~= "" and not compact and k.button{key = "report", label = "Open last report",
			on_press = deck.act("job_open", {job = j.id, what = "report"})})
end

local function edit_form(j, web)
	if web then return k.button{key = "edit_form", label = "View job…", intent = "quiet",
		on_press = ui.intent("view_job", {id = j.id})} end
	return k.button{key = "edit_form", label = "Edit job…", intent = "quiet", on_press = {kind = "native", action = "job_form_load", args = {job = j.id}}}
end

local function job_row(p, st, j, web, group, compact, selected)
	-- running: the row's own word (State), so Run now, Stop and Delete never disagree with its badge,
	-- whatever moment the runs list is from
	local running = j.running == true
	local open = selected or st.open == j.id
	local facts = {}
	if (j.model or "") ~= "" then facts[#facts + 1] = j.model end
	if (j.timeout or 0) > 0 then facts[#facts + 1] = "timeout " .. duration(j.timeout) end
	local select = ui.intent("open", {id = j.id, pick = p.global and not compact, show = p.global and not compact and not p.right})
	local schedule = (j.schedule or "manual") .. (open and (j.folder or "") ~= "" and " · " .. j.folder or "")
	local separate = p.global and not compact
	local detail = not separate and (open or scope_of(p, st) == "project" or p.project == 0)
	-- Keep job:<id>/head, actions and manage addressable by the Jobs scene.
	return k.list_row{key = "row:" .. j.id, gap = 4, align = "start", pad = {8, 12}, radius = "radius.md", bg = open and "sel" or nil,
		leading = k.button{key = "chevron", intent = "quiet", label = j.name, hide_label = true, focusable = false, pad = {4, 0},
			icon = not separate and open and "chevron_down" or "chevron_right", on_press = select},
		content = N(ui.column, {key = "job:" .. j.id, w = "grow", gap = 4, role = "listitem", label = j.name, selected = open},
			N(ui.row, {key = "head", gap = 8, align = "center", wrap = true},
				k.button{key = "name", label = j.name, intent = "quiet", weight = "medium", pad = {4, 0}, clip = true, w = "grow", min_w = 96,
					justify = "start", on_press = select},
				status(j), paused(j),
				(j.unread or 0) > 0 and ui.badge{key = "unread", tostring(j.unread), tone = "accent"},
				not separate and scope_of(p, st) ~= "project" and j.owner_kind ~= "other" and ui.badge{key = "owner", owner_label(j), tone = "secondary"}),
			ui.text{key = "schedule", schedule, tone = "secondary", wrap = true},
			not separate and open and (j.progress or "") ~= "" and ui.text{key = "progress", j.progress, tone = "accent"},
			not separate and open and (j.last_headline or "") ~= "" and ui.text{key = "headline", j.last_headline, tone = "secondary", wrap = true},
			(j.error or "") ~= "" and ui.text{key = "error", j.error, tone = "error", wrap = true},
			(j.paused_why or "") ~= "" and ui.text{key = "why", j.paused_why, tone = "waiting", wrap = true},
			not separate and open and (j.prompt or "") ~= "" and ui.text{key = "prompt", j.prompt, tone = "secondary", wrap = true},
			not separate and open and #facts > 0 and ui.text{key = "facts", table.concat(facts, " · "), tone = "secondary", wrap = true},
			detail and k.toolbar{key = "actions", label = "Job actions for " .. j.name, execution(p, j), pause_job(j)},
			not separate and detail and running and ui.text{key = "pause_help", PAUSE_HELP, tone = "secondary", wrap = true},
			not separate and open and k.toolbar{key = "manage", label = "Manage " .. j.name,
				ui.toggle{key = "enabled", label = "Enabled", on = j.enabled, on_toggle = deck.act("job_set_enabled", {job = j.id, on = not j.enabled})},
				not compact and edit_form(j, web) or false,
				not compact and k.button{intent = "quiet", key = "edit", label = web and "Open note" or "Edit note", on_press = deck.act("job_open", {job = j.id, what = "note"})} or false,
				k.button{key = "owner", label = "Reassign owner…", intent = "quiet", on_press = ui.intent("reassign", {id = j.id, group = group})},
				k.button{key = "delete", label = "Delete job…", intent = "danger", disabled = running, on_press = deck.act("job_delete", {job = j.id})}},
			not separate and open and running and ui.text{key = "delete_help", "Stop the run before deleting this job.", tone = "secondary", wrap = true},
			not separate and st.reassign == j.id and reassign(p, j),
			not separate and open and history(p, j, compact))}
end

-- The cross-workspace page keeps selection next to the list. Its actions use the
-- selected job id, never the session behind this page or a filtered-out row.
local function inspector(p, st, j, group)
	local head = ui.row{key = "header", h = 46, pad = {0, 14}, align = "center",
		ui.text{key = "title", "Job details", w = "grow", weight = "semibold"},
		k.icon_button{key = "hide", label = "Hide job details", icon = "sidebar_right", on_press = deck.act("set_layout", {right_open = false})}}
	if not j then return ui.column{key = "details", w = 306, bg = "bg_sidebar", head, ui.text{key = "empty", "No job selected", pad = 16, tone = "secondary"}} end
	local tabs = {}
	for _, label in ipairs({"Overview", "Runs", "Note"}) do
		tabs[#tabs + 1] = ui.tab{key = label, label = label, active = st.detail == label, w = "grow", justify = "center", min_h = 32, on_press = ui.intent("detail", {tab = label})}
	end
	local note = st.detail == "Note"
	return ui.column{key = "details", w = 306, h = "grow", bg = "bg_sidebar", head, ui.separator{key = "line"},
		N(ui.scroll, {key = "job_details:" .. j.id, w = 306, grow = 1, pad = 16, gap = 12},
			ui.text{key = "host", p.host, tone = "secondary", wrap = true},
			ui.row{key = "state", gap = 8, wrap = true, align = "center", k.title{key = "name", label = j.name}, status(j), paused(j)},
			k.toolbar{key = "actions", label = "Run actions", execution(p, j, true)},
			k.card{key = "summary", w = "grow",
				k.key_value{key = "schedule", label = "Schedule", value = j.schedule or "Manual", stacked = true}, pause_job(j),
				j.running and ui.text{key = "pause_help", PAUSE_HELP, tone = "secondary", wrap = true} or false,
				k.key_value{key = "owner", label = "Belongs to", value = owner_label(j), stacked = true},
				(j.folder or "") ~= "" and k.key_value{key = "folder", label = "Runs in", value = j.folder, stacked = true} or false},
			edit_form(j, p.web),
			ui.tabs{key = "detail", label = "Job details", min_h = 32, w = "100%", table.unpack(tabs)},
			st.detail == "Runs" and history(p, j, false),
			st.detail ~= "Runs" and ui.text{key = "prompt", (j.prompt or "") ~= "" and j.prompt or "No prompt available", wrap = true, tone = "secondary"},
			not note and (j.progress or "") ~= "" and ui.text{key = "progress", j.progress, wrap = true, fg = "accent"},
			not note and (j.last_headline or "") ~= "" and ui.text{key = "headline", j.last_headline, wrap = true},
			(j.error or "") ~= "" and ui.text{key = "error", j.error, tone = "error", wrap = true},
			(j.paused_why or "") ~= "" and ui.text{key = "why", j.paused_why, tone = "waiting", wrap = true},
			note and (j.model or "") ~= "" and ui.text{key = "model", j.model, wrap = true},
			note and (j.timeout or 0) > 0 and ui.text{key = "timeout", "Timeout: " .. duration(j.timeout)},
			note and k.button{key = "edit", label = p.web and "Open note" or "Edit note", on_press = deck.act("job_open", {job = j.id, what = "note"})},
			note and ui.toggle{key = "enabled", label = "Enabled", on = j.enabled, on_toggle = deck.act("job_set_enabled", {job = j.id, on = not j.enabled})},
			note and k.button{key = "reassign_owner", label = "Reassign owner…", on_press = ui.intent("reassign", {id = j.id, group = group})},
			note and st.reassign == j.id and reassign(p, j),
			note and k.button{key = "delete", label = "Delete job…", intent = "danger", disabled = j.running, on_press = deck.act("job_delete", {job = j.id})},
			note and j.running and ui.text{key = "delete_help", "Stop the run before deleting this job.", tone = "secondary", wrap = true})}
end

local function body(p, st, compact)
	local scope = scope_of(p, st)
	local rows, filters = {}, {}
	local title = p.project_label ~= "" and p.project_label or "This project"
	for _, f in ipairs(FILTERS) do
		if scope == f[1] then title = f[2] end
		filters[#filters + 1] = ui.tab{key = f[1], label = f[2], active = scope == f[1], min_h = 32, pad = {0, 8},
			fg = scope == f[1] and "accent" or "text_secondary", on_press = ui.intent(p.global and "filter" or "scope", {scope = f[1]})}
	end
	if not p.global then filters[#filters + 1] = ui.tab{key = "project", label = p.project_label ~= "" and p.project_label or "This project", min_h = 32,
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
				icon = closed and "chevron_right" or "chevron_down", h = 32, w = "grow", weight = "semibold", bg = "bg_sidebar",
				on_press = ui.intent("fold", {key = key})}
		end
		for _, group in ipairs(m.owners) do
			if not closed and scope ~= "project" then rows[#rows + 1] = k.section{key = "group:" .. m.no .. ":" .. group.label, label = group.label, count = #group.jobs} end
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
	local filtered = st.query ~= "" or scope ~= "project" and scope ~= "all"
	local list = N(compact and ui.scroll or ui.column, {key = "jobs", gap = 8, pad = compact and 8 or {8, 16}, grow = 1, role = "region", label = "Jobs"},
		p.global and ui.row{key = "address", min_h = 46, gap = 8, align = "center", pad = p.clearance and {0, 0, 0, 32} or nil,
			ui.icon{key = "clock", name = "clock", fg = "accent"}, ui.text{key = "title", "Jobs", weight = "medium", w = "grow"},
			k.button{key = "back", label = "← Back", intent = "quiet", on_press = deck.act("set_left_tab", {tab = "sessions", keep_layout = true}), ui.tooltip{key = "tip", p.back}},
			not compact and not p.right and k.icon_button{key = "inspector", label = "Toggle job details", icon = "sidebar_right", on_press = deck.act("set_layout", {right_open = true})} or false},
		k.toolbar{key = "head", label = "Jobs", min_h = 48, gap = 4,
			ui.row{key = "hero", w = "100%", gap = 8, align = "center",
				k.title{key = "title", label = scope == "all" and "All jobs" or title, w = "grow"},
				ui.use("deckhand.job_sheet", {key = "sheet"}),
				st.view_job and ui.use("deckhand.job_sheet", {key = st.view_job}) or false},
			ui.row{key = "metrics", gap = 8, wrap = true,
				ui.text{key = "total", total .. " total", tone = "secondary"},
				ui.text{key = "running", running .. " running", tone = running > 0 and "running" or "secondary"},
				waiting > 0 and ui.text{key = "waiting", waiting .. " need you", tone = "waiting"} or false,
				scope == "all" and st.query == "" and p.enabled and p.other_machines > 0 and ui.text{key = "remote", p.other_machines .. " on other machines", tone = "secondary"} or false}},
		ui.scroll{key = "filters", axis = "x", min_h = 32, ui.tabs{key = "scope", label = "Scope", table.unpack(filters)}},
		k.toolbar{key = "search_bar", label = "Filter and manage jobs",
			ui.field{key = "search", min_h = 32, min_w = 160, w = "grow", bg = "bg_field", border = "line_strong", value = st.query,
				label = "Filter jobs", placeholder = "Job, owner, host or folder", on_change = ui.intent("search")}, kill_switch(p)},
		total == 0 and k.feedback{key = "empty", kind = filtered and "no_matches" or "empty",
			label = filtered and "No matching jobs" or (scope == "project" and "No jobs belong to this workspace" or "No jobs yet"),
			action = filtered and k.button{key = "clear", label = "Clear filters", on_press = ui.intent("clear")} or nil},
		(compact and ui.column or ui.scroll){key = "list", grow = not compact and 1 or nil, gap = 4, pad = {0, 0, 24, 0}, role = "list", table.unpack(rows)})
	if compact then return ui.column{key = "page", grow = 1, list} end
	if not p.global or not p.right then return list end
	return ui.row{key = "all_jobs", grow = 1, align = "stretch", list, inspector(p, st, selected, owner)}
end

return ui.component{
	id = "deckhand.jobs",
	slot = "workspace.jobs", -- deckhand.work's Jobs mode (Atlas › Jobs places it too)
	state = {schema = 1, defaults = {folded = {}, scope = "project", open = "", reassign = "", query = "", detail = "Overview"}, persist = {"scope"}, retain = {"query", "open", "detail", "filter", "folded"}},
	select = function(v)
		local j = v.jobs or {}
		local local_window = v.client.caps.local_window == true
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
			project = project, project_label = label, web = not local_window, clearance = local_window and st.left_open == false,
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
		clear = function(st) st.query, st.scope, st.filter, st.reassign = "", "all", "all", "" end,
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
