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

local function stopped(j)
	return (j.last_status or ""):match("^stopped") or j.last_status == "failed" and j.last_headline == "stopped by the user"
end

local function attention(j)
	local s = j.last_status or ""
	return j.broken or #(j.needs_you or {}) > 0 or
		(s ~= "" and s ~= "ok" and s ~= "quiet" and s ~= "unchanged" and not stopped(j))
end

local function status(j)
	if j.running then return k.status{key = "running", label = "Running", state = "working"} end
	if j.broken then return k.status{key = "status", label = "Invalid note", state = "error"} end
	if j.last_status == "needs_you" or #(j.needs_you or {}) > 0 then return k.status{key = "status", label = "Needs you", state = "waiting"} end
	if j.queued then return k.status{key = "status", label = "Queued", state = "ready", icon = "clock"} end
	if stopped(j) then
		return k.status{key = "status", state = "stopped"}
	end
	if j.paused and ((j.last_status or "") == "" or j.last_status == "ok") then return false end
	if j.last_status == "ok" then return k.status{key = "status", label = "Passed", state = "success"} end
	if (j.last_status or "") ~= "" then
		return k.status{key = "status", label = j.last_status:gsub("_", " "):gsub("^%l", string.upper), state = attention(j) and "error" or "idle"}
	end
	if j.enabled == false then return k.status{key = "status", label = "Disabled", state = "idle"} end
	return k.status{key = "status", state = j.enabled and "ready" or "unknown", fg = j.enabled and "done" or nil}
end

local function paused(j)
	return j.paused and k.status{key = "paused", label = "Paused", state = "idle", icon = "pause"} or false
end

local function execution(p, j)
	if j.running then return k.button{key = "stop", label = "Stop run", icon = "stop", intent = "danger", on_press = deck.act("job_stop", {job = j.id})} end
	return k.button{key = "run", label = "Run now", icon = "play", intent = "secondary",
		disabled = p.paused, on_press = deck.act("job_run_now", {job = j.id})}
end

local function pause_job(j)
	return k.button{key = j.paused and "resume" or "pause_one", label = j.paused and "Resume job" or "Pause job",
		icon = j.paused and "play" or "pause", intent = "quiet",
		on_press = deck.act(j.paused and "jobs_resume" or "jobs_pause", {job = j.id})}
end

local function groups(p, st, split)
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
		if split and st.activity and st.activity ~= "all" then
			match = match and (st.activity == "running" and j.running or st.activity == "attention" and attention(j) or st.activity == "paused" and j.paused)
		end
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
-- local controls, a local note, or a selection in the local details pane.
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

local function kill_switch(p, split)
	return k.toolbar{key = "kill", label = "All jobs on " .. p.host,
		split and ui.icon{key = "machine", name = "mark_idle", fg = p.paused and "text_secondary" or "done"} or false,
		ui.text{key = "state", (p.paused and "All jobs are paused · " or "") .. p.host, tone = "secondary", w = split and "grow" or 210, min_w = split and 64 or nil, clip = not split, wrap = split,
			ui.tooltip{key = "tip", p.host}},
		p.limit_reached and k.status{key = "limit", label = "Spending limit reached", state = "error"} or false,
		k.button{key = p.paused and "resume" or "pause", label = p.paused and "Resume all jobs" or "Pause all jobs",
			icon = p.paused and "play" or "pause", dense = split,
			on_press = deck.act(p.paused and "jobs_resume" or "jobs_pause", {})}}
end

-- Reassign owner: a workspace, Atlas, Chats or none (job_owner_reassign keeps folder and run_dir)
local function reassign(p, st, j)
	local kids = {}
	for _, o in ipairs({{"atlas", "Atlas"}, {"chats", "Chats"}, {"none", "None"}}) do
		kids[#kids + 1] = k.button{key = "to:" .. o[1], label = o[2], selected = j.owner_kind == o[1],
			on_press = deck.act("job_owner_reassign", {job = j.id, owner = o[1]})}
	end
	return ui.column{key = "reassign", gap = 4, role = "group", label = "Reassign owner",
		ui.text{key = "title", "Owner (where it runs and its run folders stay)", tone = "secondary", wrap = true},
		k.project_choices{projects = p.workspaces, leading = kids, selected = j.owner_project, prefix = "to:",
			query = st.owner_query, page = st.owner_page, search = ui.intent("owner_filter"),
			move = function(page) return ui.intent("owner_page", {page = page}) end,
			pick = function(w) return deck.act("job_owner_reassign", {job = j.id, project_id = w.id}) end},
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

local function edit_form(j, web, primary)
	if web then return k.button{key = "edit_form", label = "View job…", intent = "quiet",
		on_press = ui.intent("view_job", {id = j.id})} end
	return k.button{key = "edit_form", label = primary and "Edit" or "Edit job…", min_h = primary and 36 or nil, pad = primary and {6, 15} or nil, intent = primary and "primary" or "quiet", on_press = primary and ui.intent("edit_job", {id = j.id}) or {kind = "native", action = "job_form_load", args = {job = j.id}}}
end

local function job_row(p, st, j, web, group, compact)
	-- running: the row's own word (State), so Run now, Stop and Delete never disagree with its badge,
	-- whatever moment the runs list is from
	local running = j.running == true
	local open = st.open == j.id
	local facts = {}
	if (j.model or "") ~= "" then facts[#facts + 1] = j.model end
	if (j.timeout or 0) > 0 then facts[#facts + 1] = "timeout " .. duration(j.timeout) end
	local select = ui.intent("open", {id = j.id})
	local schedule = (j.schedule or "manual") .. (open and (j.folder or "") ~= "" and " · " .. j.folder or "")
	local detail = open or scope_of(p, st) == "project" or p.project == 0
	-- Keep job:<id>/head, actions and manage addressable by the Jobs scene.
	return k.list_row{key = "row:" .. j.id, gap = 4, align = "start", pad = {8, 12}, radius = "radius.md", bg = open and "sel" or nil,
		leading = k.button{key = "chevron", intent = "quiet", label = j.name, hide_label = true, focusable = false, pad = {4, 0},
			icon = open and "chevron_down" or "chevron_right", on_press = select},
		content = N(ui.column, {key = "job:" .. j.id, w = "grow", gap = 4, role = "listitem", label = j.name, selected = open},
			N(ui.row, {key = "head", gap = 8, align = "center", wrap = true},
				k.button{key = "name", label = j.name, intent = "quiet", weight = "medium", pad = {4, 0}, clip = true, w = "grow", min_w = 96,
					justify = "start", on_press = select},
				status(j), paused(j),
				(j.unread or 0) > 0 and ui.badge{key = "unread", tostring(j.unread), tone = "accent"},
				scope_of(p, st) ~= "project" and j.owner_kind ~= "other" and ui.badge{key = "owner", owner_label(j), tone = "secondary"}),
			ui.text{key = "schedule", schedule, tone = "secondary", wrap = true},
			open and (j.progress or "") ~= "" and ui.text{key = "progress", j.progress, tone = "accent"},
			open and (j.last_headline or "") ~= "" and ui.text{key = "headline", j.last_headline, tone = "secondary", wrap = true},
			(j.error or "") ~= "" and ui.text{key = "error", j.error, tone = "error", wrap = true},
			(j.paused_why or "") ~= "" and ui.text{key = "why", j.paused_why, tone = "waiting", wrap = true},
			open and (j.prompt or "") ~= "" and ui.text{key = "prompt", j.prompt, tone = "secondary", wrap = true},
			open and #facts > 0 and ui.text{key = "facts", table.concat(facts, " · "), tone = "secondary", wrap = true},
			detail and k.toolbar{key = "actions", label = "Job actions for " .. j.name, execution(p, j), pause_job(j)},
			detail and running and ui.text{key = "pause_help", PAUSE_HELP, tone = "secondary", wrap = true},
			open and k.toolbar{key = "manage", label = "Manage " .. j.name,
				ui.toggle{key = "enabled", label = "Enabled", on = j.enabled, on_toggle = deck.act("job_set_enabled", {job = j.id, on = not j.enabled})},
				not compact and edit_form(j, web) or false,
				not compact and k.button{intent = "quiet", key = "edit", label = web and "Open note" or "Edit note", on_press = deck.act("job_open", {job = j.id, what = "note"})} or false,
				k.button{key = "owner", label = "Reassign owner…", intent = "quiet", on_press = ui.intent("reassign", {id = j.id, group = group})},
				k.button{key = "delete", label = "Delete job…", intent = "danger", disabled = running, on_press = deck.act("job_delete", {job = j.id})}},
			open and running and ui.text{key = "delete_help", "Stop the run before deleting this job.", tone = "secondary", wrap = true},
			st.reassign == j.id and reassign(p, st, j),
			open and history(p, j, compact))}
end

local function schedule_label(schedule)
	if not schedule or schedule == "" or schedule == "manual" then return "Manual" end
	if schedule == "0 * * * *" then return "Hourly" end
	local m, h, day = schedule:match("^(%d+) (%d+) %* %* (.+)$")
	local repeat_on = ({["*"] = "Daily", ["1-5"] = "Weekdays", ["0"] = "Sundays", ["1"] = "Mondays", ["2"] = "Tuesdays", ["3"] = "Wednesdays", ["4"] = "Thursdays", ["5"] = "Fridays", ["6"] = "Saturdays"})[day]
	if repeat_on and tonumber(h) < 24 and tonumber(m) < 60 then return string.format("%s · %02d:%02d", repeat_on, tonumber(h), tonumber(m)) end
	return schedule
end

-- On All jobs the entire row selects; only the local selection gets actions.
local function sidebar_row(j, selected)
	local state = status(j) or paused(j)
	local hint = state.label .. (j.paused and state.key ~= "paused" and " · Paused" or "")
	return ui.column{key = "job:" .. j.id, role = "listitem", label = j.name, selected = selected,
		ui.row{key = "head",
			k.list_row{key = "name", label = j.name, secondary = schedule_label(j.schedule), copy_clip = true, h = 62,
				bg = selected and "sel" or nil, border = selected and "line_strong" or nil, selected = selected,
				on_press = ui.intent("open", {id = j.id, pick = true}),
				leading = ui.column{key = "badges", pad = {0, 0, 20, 4},
					ui.spacer{key = state.key, role = "status", label = hint, w = 8, h = 8, radius = "radius.md", bg = state.fg}},
				trailing = ui.tooltip{key = "tip", j.name .. " · " .. hint},
				status = (j.unread or 0) > 0 and ui.badge{key = "unread", tostring(j.unread), tone = "accent"} or false}}}
end

local function fact(key, label, value)
	return ui.column{key = key, gap = 6, w = "grow",
		ui.text{key = "label", label, weight = "medium", fg = "text_secondary"},
		ui.text{key = "value", value, w = "grow", min_h = 38, pad = {10, 12}, wrap = true, bg = "bg_field", border = "border", radius = "radius.md"}}
end

local function definition(j, data, stack)
	local f = data and data.job == j.id and data or j
	local steps = f ~= j and f.steps or {{kind = 1, text = j.prompt}}
	local cards = {}
	for i, step in ipairs(steps) do
		local kind = ({[0] = "Script", "Prompt", "Follow-up", "Handoff"})[step.kind] or "Step"
		cards[i] = ui.column{key = i == 1 and "step" or "step:" .. i, w = "grow", bg = "bg_field", border = "line_strong", radius = "radius.md",
			ui.row{key = "head", gap = 8, pad = {10, 14}, bg = "bg_panel", align = "center",
				ui.badge{key = "number", tostring(i), bg = "sel", fg = "accent"},
				ui.text{key = "label", kind .. (f == j and " preview" or ""), weight = "semibold"},
				ui.text{key = "name", step.name or "", grow = 1, clip = true, tone = "secondary"},
				ui.text{key = "agent", step.kind == 0 and "Shell" or "pi", tone = "secondary"}},
			ui.separator{key = "line"},
			ui.text{key = "prompt", (step.text or "") ~= "" and step.text or "Open the note to see this step.", w = "grow", min_h = i == 1 and 204 or 88, wrap = true, pad = 16}}
	end
	local latest = j.last_headline or ""
	if latest == "" then latest = (j.history or {})[1] or (j.running and "Running" or "No runs yet") end
	local timeout = type(f.timeout) == "number" and f.timeout > 0 and duration(f.timeout) or type(f.timeout) == "string" and f.timeout or ""
	return (stack and ui.column or ui.row){key = "definition", gap = stack and 24 or 32, wrap = not stack, align = "start", w = "grow",
		ui.column{key = "job", w = "grow", min_w = not stack and 330 or nil, gap = 16,
			k.section{key = "title", label = "Job definition", action = ui.badge{key = "enabled", j.enabled and "Enabled" or "Disabled", fg = j.enabled and "done" or "text_secondary"}},
			fact("name", "Name", j.name), ui.column{key = "steps", gap = 14, w = "grow", table.unpack(cards)},
			f.model ~= nil and fact("model", "Model", f.model ~= "" and f.model or "Use job default") or false,
			ui.separator{key = "line"}, k.section{key = "latest", label = "Latest run"},
			ui.text{key = "headline", latest, tone = "secondary", wrap = true},
			k.button{key = "history", label = "View run history  →", intent = "quiet", fg = "accent", on_press = ui.intent("detail", {tab = "Runs"})}},
		N(ui.column, {key = "settings", w = "grow", min_w = not stack and 240 or nil, max_w = not stack and 294 or nil, gap = 16},
			k.section{key = "title", label = "Schedule"}, fact("schedule", "Repeat", schedule_label(j.schedule)),
			ui.separator{key = "owner_line"}, k.section{key = "workspace", label = "Workspace"},
			fact("owner", "Belongs to", owner_label(j)), fact("folder", "Runs in", (j.folder or "") ~= "" and j.folder or "Owner’s folder"),
			ui.separator{key = "access_line"}, k.section{key = "settings", label = "Run settings"},
			(f.access or "") ~= "" and fact("access", "Access", ({read = "Read only", full = "Full"})[f.access] or f.access),
			(f.notify or "") ~= "" and fact("notify", "Notify", ({attention = "Needs attention", always = "Always", never = "Never"})[f.notify] or f.notify),
			(tonumber(f.max_turns) or 0) > 0 and fact("turns", "Max turns", tostring(f.max_turns)),
			timeout ~= "" and fact("timeout", "Timeout", timeout),
			f.model == nil and ui.text{key = "unavailable", "Open the note for run settings.", tone = "secondary", wrap = true})}
end

local function details(p, st, j, group, empty)
	if not j then return ui.column{key = "details", grow = 1, justify = "center", pad = 24,
		empty or k.feedback{key = "none", label = "No local job selected", detail = "Select a job on " .. p.host .. ". Jobs on other machines are read only."}} end
	local tabs = {}
	for _, label in ipairs({"Overview", "Runs", "Note"}) do
		tabs[#tabs + 1] = ui.tab{key = label, label = label == "Overview" and "Definition" or label, active = st.detail == label,
			icon = ({Overview = "sliders", Runs = "clock", Note = "file"})[label], fg = st.detail == label and "accent" or "text_secondary",
			min_h = 40, pad = {0, 12}, on_press = ui.intent("detail", {tab = label})}
	end
	local note = st.detail == "Note"
	local year, month, day = (j.last_run or ""):match("^(%d%d%d%d)%-?(%d%d)%-?(%d%d)")
	local last = year and ("   ·   Last run " .. year .. "-" .. month .. "-" .. day) or ""
	local failed = st.loading_job == j.id and p.load_error
	return ui.column{key = "details", grow = 1, align = "center", pad = p.narrow and {12, 14} or {24, 28},
		N(ui.scroll, {key = "job_details:" .. j.id, w = "grow", max_w = 1040, grow = 1, gap = 16},
			ui.row{key = "location", gap = 8, align = "center", ui.icon{key = "folder", name = "folder", fg = "text_secondary"},
				ui.text{key = "owner", owner_label(j) .. "  /  Jobs", tone = "secondary", w = "grow", wrap = true}},
			ui.row{key = "header", gap = 8, align = "center", wrap = true,
				ui.row{key = "title", gap = 10, align = "center", wrap = true, grow = 1, min_w = 220,
					ui.text{key = "name", j.name, role = "heading", weight = "bold", wrap = true}, status(j), paused(j)},
				execution(p, j), pause_job(j), edit_form(j, p.web, true)},
			ui.row{key = "meta", gap = 8, align = "center", ui.icon{key = "clock", name = "clock", fg = "text_secondary"},
				ui.text{key = "schedule", schedule_label(j.schedule) .. last, fg = "text_secondary", wrap = true}},
			j.running and ui.text{key = "pause_help", PAUSE_HELP, tone = "secondary", wrap = true},
			(j.progress or "") ~= "" and ui.text{key = "progress", j.progress, wrap = true, fg = "accent"},
			(j.error or "") ~= "" and ui.text{key = "error", j.error, tone = "error", wrap = true},
			(j.paused_why or "") ~= "" and ui.text{key = "why", j.paused_why, tone = "waiting", wrap = true},
			ui.tabs{key = "detail", label = "Job details", min_h = 34, table.unpack(tabs)},
			ui.separator{key = "line"},
			failed and ui.text{key = "load_error", failed, tone = "error", wrap = true},
			st.detail == "Overview" and definition(j, p.definition, p.narrow),
			st.detail == "Runs" and history(p, j, false),
			note and (j.prompt or "") ~= "" and ui.text{key = "prompt", j.prompt, wrap = true, tone = "secondary"},
			note and (j.model or "") ~= "" and ui.text{key = "model", j.model, wrap = true},
			note and (j.timeout or 0) > 0 and ui.text{key = "timeout", "Timeout: " .. duration(j.timeout)},
			note and k.button{key = "edit", label = p.web and "Open note" or "Edit note", on_press = deck.act("job_open", {job = j.id, what = "note"})},
			note and ui.toggle{key = "enabled", label = "Enabled", on = j.enabled, on_toggle = deck.act("job_set_enabled", {job = j.id, on = not j.enabled})},
			note and k.button{key = "reassign_owner", label = "Reassign owner…", on_press = ui.intent("reassign", {id = j.id, group = group})},
			note and st.reassign == j.id and reassign(p, st, j),
			note and k.button{key = "delete", label = "Delete job…", intent = "danger", disabled = j.running, on_press = deck.act("job_delete", {job = j.id})},
			note and j.running and ui.text{key = "delete_help", "Stop the run before deleting this job.", tone = "secondary", wrap = true})}
end

local function body(p, st, compact)
	local scope, split = scope_of(p, st), p.global and not compact
	local rows, filters = {}, {}
	local title = p.project_label ~= "" and p.project_label or "This project"
	for _, f in ipairs(FILTERS) do
		if scope == f[1] then title = f[2] end
		filters[#filters + 1] = split and k.button{key = f[1], label = f[2], selected = scope == f[1], intent = "quiet", dense = true,
			fg = scope == f[1] and "accent" or "text_secondary", on_press = ui.intent("filter", {scope = f[1]})}
			or ui.tab{key = f[1], label = f[2], active = scope == f[1], min_h = 32, pad = {0, 8},
			fg = scope == f[1] and "accent" or "text_secondary", on_press = ui.intent(p.global and "filter" or "scope", {scope = f[1]})}
	end
	if not p.global then filters[#filters + 1] = ui.tab{key = "project", label = p.project_label ~= "" and p.project_label or "This project", min_h = 32,
		active = scope == "project", disabled = p.project == 0, on_press = ui.intent("scope", {scope = "project"})} end
	local total, running, waiting = 0, 0, 0
	local visible, selected, owner = groups(p, st, split)
	local headers = p.enabled and scope ~= "project" and (not split or #visible > 1)
	if split and not (headers and st.folded["machine:0"]) then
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
			if not closed and scope ~= "project" then
				local key = "group:" .. m.no .. ":" .. group.label
				rows[#rows + 1] = split and ui.row{key = key, gap = 7, align = "center", pad = {14, 11, 4, 11},
					ui.icon{key = "folder", name = "folder", fg = "text_secondary"},
					ui.text{key = "label", group.label, weight = "semibold", tone = "secondary", grow = 1, wrap = true},
					ui.text{key = "count", tostring(#group.jobs), tone = "secondary"}}
					or k.section{key = key, label = group.label, count = #group.jobs}
			end
			for _, j in ipairs(group.jobs) do
				total = total + 1
				if j.running then running = running + 1 end
				if j.last_status == "needs_you" or #(j.needs_you or {}) > 0 then waiting = waiting + 1 end
				if not closed then
					rows[#rows + 1] = m.no ~= 0 and remote_row(j) or split and sidebar_row(j, j == selected) or job_row(p, st, j, p.web, group.label, compact)
					if not split then rows[#rows + 1] = ui.separator{key = "line:" .. m.no .. ":" .. j.id} end
				end
			end
		end
	end
	local filtered = st.query ~= "" or scope ~= "project" and scope ~= "all" or split and (st.activity or "all") ~= "all"
	local search = ui.field{key = "search", min_h = 32, min_w = 160, w = "grow", bg = "bg_field", border = "line_strong", value = st.query,
		label = "Filter jobs", icon = split and "search" or nil, placeholder = split and "Search jobs or owners" or "Job, owner, host or folder", on_change = ui.intent("search")}
	local empty = total == 0 and k.feedback{key = "empty", kind = filtered and "no_matches" or "empty",
		label = filtered and "No matching jobs" or (scope == "project" and "No jobs belong to this workspace" or "No jobs yet"),
		detail = split and not filtered and "Choose New job… to create your first job." or nil,
		action = filtered and k.button{key = "clear", label = "Clear filters", on_press = ui.intent("clear")} or nil}
	local sheet = ui.use("deckhand.job_sheet", {key = split and not p.web and "new_button" or "sheet"})
	local view = st.view_job and ui.use("deckhand.job_sheet", {key = st.view_job}) or false
	local metrics = ui.row{key = "metrics", gap = 8, wrap = true,
		ui.text{key = "total", total .. " total", tone = "secondary"},
		ui.text{key = "running", running .. " running", tone = running > 0 and "running" or "secondary"},
		waiting > 0 and ui.text{key = "waiting", waiting .. " need you", tone = "waiting"} or false,
		scope == "all" and st.query == "" and p.enabled and p.other_machines > 0 and ui.text{key = "remote", p.other_machines .. " on other machines", tone = "secondary"} or false}
	local items = (compact and ui.column or ui.scroll){key = "list", grow = not compact and 1 or nil, gap = 4, pad = {0, 0, 24, 0}, role = "list", table.unpack(rows)}
	if split then
		local activity = {}
		for _, f in ipairs({{"all", "All"}, {"running", "Running"}, {"attention", "Attention"}, {"paused", "Paused"}}) do
			activity[#activity + 1] = k.button{key = f[1], label = f[2], dense = true, pad = {4, p.narrow and 4 or 7}, intent = "quiet",
				fg = (st.activity or "all") == f[1] and "accent" or "text_secondary", selected = (st.activity or "all") == f[1], on_press = ui.intent("activity", {id = f[1]})}
		end
		local sidebar = ui.column{key = "jobs", w = p.narrow and 272 or 324, gap = 10, pad = {12, 10}, bg = "bg_sidebar", role = "region", label = "Jobs",
			ui.row{key = "address", min_h = 40, gap = 6, align = "center", wrap = true, pad = p.clearance and {0, 0, 0, 32} or nil,
				k.button{key = "back", label = "←", intent = "quiet", pad = 4, on_press = deck.act("set_left_tab", {tab = "sessions", keep_layout = true}), ui.tooltip{key = "tip", p.back}},
				k.title{key = "title", label = "All jobs"}, ui.badge{key = "total", tostring(total), tone = "secondary"},
				ui.spacer{key = "space", grow = 1}, sheet, view},
			ui.row{key = "find", gap = 6, align = "center", search,
				k.icon_button{key = "owners", label = "Filter by owner", icon = "sliders", selected = st.owners or scope ~= "all", on_press = ui.intent("owners")}},
			ui.row{key = "activity", gap = 2, wrap = true, role = "group", label = "Activity", table.unpack(activity)},
			(st.owners or scope ~= "all") and ui.row{key = "scope", gap = 8, wrap = true, role = "group", label = "Scope", table.unpack(filters)} or false,
			items, ui.separator{key = "line"},
			kill_switch(p, true)}
		return ui.row{key = "all_jobs", grow = 1, align = "stretch", sidebar, ui.separator{key = "divider"},
			ui.column{key = "panel", grow = 1, role = "region", label = "Job details",
				not p.web and ui.use("deckhand.job_sheet", {key = "inline"}) or false,
				details(p, st, selected, owner, empty)}}
	end
	local list = N(compact and ui.scroll or ui.column, {key = "jobs", gap = 8, pad = compact and 8 or {8, 16}, grow = 1, role = "region", label = "Jobs"},
		p.global and ui.row{key = "address", min_h = 46, gap = 8, align = "center", pad = p.clearance and {0, 0, 0, 32} or nil,
			ui.icon{key = "clock", name = "clock", fg = "accent"}, ui.text{key = "title", "Jobs", weight = "medium", w = "grow"},
			k.button{key = "back", label = "← Back", intent = "quiet", on_press = deck.act("set_left_tab", {tab = "sessions", keep_layout = true}), ui.tooltip{key = "tip", p.back}}},
		k.toolbar{key = "head", label = "Jobs", min_h = 48, gap = 4,
			ui.row{key = "hero", w = "100%", gap = 8, align = "center",
				k.title{key = "title", label = scope == "all" and "All jobs" or title, w = "grow"}, sheet, view}, metrics},
		ui.scroll{key = "filters", axis = "x", min_h = 32, ui.tabs{key = "scope", label = "Scope", table.unpack(filters)}},
		k.toolbar{key = "search_bar", label = "Filter and manage jobs", search, kill_switch(p)}, empty, items)
	if compact then return ui.column{key = "page", grow = 1, list} end
	return list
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
		local projects = k.local_projects(v)
		local window = local_window and st.left_tab == "all_jobs" and v.window or {}
		local result = window.last_result or {}
		for _, w in ipairs(projects) do if w.id == project then label = w.label end end
		local ws, docks, machines = v.workspaces or {}, {}, {}
		for _, d in ipairs(ws.docks or {}) do if (d.project or 0) ~= 0 then docks[d.project] = true end end
		for _, m in ipairs(ws.machines or {}) do machines[m.no] = m.name end
		return {
			host = ws.host or "This Mac", enabled = ws.machines_enabled == true or (ws.machines_enabled ~= false and #(ws.machines or {}) > 0),
			links = ws.machines or {}, remote = j.remote or {}, docks = docks, machines = machines, global = st.left_tab == "all_jobs", narrow = (v.client.width_class or "wide") ~= "wide", back = back,
			definition = window.job_detail, load_error = result.command == "job_form_load" and not result.ok and result.error,
			items = j.items or {}, runs = j.runs or {}, workspaces = projects, paused = j.paused == true,
			limit_reached = j.limit_reached == true, other_machines = j.other_machines or 0,
			project = project, project_label = label, web = not local_window, clearance = local_window and st.left_open == false,
		}
	end,
	render = function(p, st, ctx) return body(p, st, false) end,
	compact = function(p, st, ctx) return body(p, st, true) end,
	intents = {
		fold = function(st, a) st.folded[a.key] = not st.folded[a.key] end,
		edit_job = function(st, a)
			st.loading_job = a.id
			deck.actions.dispatch({kind = "native", action = "job_form_load", args = {job = a.id}})
		end,
		view_job = function(st, a)
			st.view_seq = (st.view_seq or 0) + 1
			st.view_job = "view:" .. a.id .. ":" .. st.view_seq
			deck.actions.dispatch(deck.act("job_runs", {job = a.id, limit = 30}))
		end,
		scope = function(st, a) st.scope, st.open, st.reassign = a.scope, "", "" end,
		clear = function(st) st.query, st.scope, st.filter, st.reassign, st.activity = "", "all", "all", "", "all" end,
		activity = function(st, a) st.activity, st.open, st.reassign, st.detail = a.id, "", "", "Overview" end,
		owners = function(st) st.owners = not st.owners end,
		search = function(st, a) st.query = a.value or "" end,
		filter = function(st, a) st.filter, st.open, st.reassign, st.detail = a.scope, "", "", "Overview" end,
		detail = function(st, a) st.detail = a.tab end,
		open = function(st, a)
			st.open = a.pick and a.id or (st.open == a.id and "" or a.id)
			st.detail, st.reassign = "Overview", ""
		end,
		owner_filter = function(st, a) st.owner_query, st.owner_page = a.value, 1 end,
		owner_page = function(st, a) st.owner_page = a.page end,
		reassign = function(st, a)
			st.reassign, st.original_group = st.reassign == a.id and "" or a.id, a.group
			st.owner_query, st.owner_page = "", 1
		end,
	},
}
