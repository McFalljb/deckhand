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
-- Compact (a phone): one column, the same actions; the form and the log open in place.

local function N(ctor, props, ...)
	for i = 1, select("#", ...) do
		local c = select(i, ...)
		if c then props[#props + 1] = c end
	end
	return ctor(props)
end

local STATUS_TONES = {ok = "done", needs_you = "waiting", quiet = "muted", unchanged = "muted", over_limit = "error", folder_missing = "error"}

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
	return p.project == 0 and "all" or st.scope
end

-- the jobs this scope lists: Project, the focused workspace's own; All, every one
local function visible(p, st)
	local out = {}
	for _, j in ipairs(p.items) do
		if scope_of(p, st) ~= "project" or j.owner_project == p.project then out[#out + 1] = j end
	end
	return out
end

local function run_of(p, id)
	for _, r in ipairs(p.runs) do if r.job_id == id then return r end end
	return nil
end

local function kill_switch(p)
	return N(ui.row, {key = "kill", gap = 6, align = "center", pad = {10, 14}, radius = "radius.md", border = "line",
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

local function job_row(p, st, j, web)
	-- running: the row's own word (State), so Run now, Stop and Delete never disagree with its badge,
	-- whatever moment the runs list is from
	local running = j.running == true
	local open = st.open == j.id
	local facts = {}
	if (j.model or "") ~= "" then facts[#facts + 1] = j.model end
	if (j.timeout or 0) > 0 then facts[#facts + 1] = "timeout " .. duration(j.timeout) end
	return N(ui.column, {key = "job:" .. j.id, gap = 4, pad = {7, 10}, radius = "radius.md", role = "listitem", label = j.name, selected = open},
		N(ui.row, {key = "head", gap = 6, align = "center", wrap = true},
			ui.text{key = "name", j.name, weight = "semibold", w = 146, clip = true},
			ui.badge{key = "schedule", j.schedule ~= "" and j.schedule or "manual", tone = "muted"},
			scope_of(p, st) ~= "project" and ui.badge{key = "owner", owner_label(j), tone = "secondary"},
			j.running and ui.badge{key = "running", (j.progress or "") ~= "" and j.progress or "Running", tone = "running"},
			j.queued and ui.badge{key = "queued", "Queued", tone = "waiting"},
			not j.enabled and ui.badge{key = "disabled", "Disabled", tone = "muted"},
			j.paused and ui.badge{key = "paused", "Paused", tone = "waiting"},
			j.broken and ui.badge{key = "broken", "Note does not parse", tone = "error"},
			(j.last_status or "") ~= "" and ui.badge{key = "last", (j.last_status:gsub("_", " ")), tone = STATUS_TONES[j.last_status] or "error"},
			(j.unread or 0) > 0 and ui.badge{key = "unread", j.unread .. " unread", tone = "accent"},
			ui.spacer{key = "gap", grow = 1},
			ui.button{key = "more", tone = "accent", label = open and "Less" or "More", on_press = ui.intent("open", {id = j.id})}),
		(j.last_headline or "") ~= "" and ui.text{key = "headline", j.last_headline, tone = "secondary", wrap = true},
		(j.error or "") ~= "" and ui.text{key = "error", j.error, tone = "error", wrap = true},
		(j.paused_why or "") ~= "" and ui.text{key = "why", j.paused_why, tone = "waiting", wrap = true},
		(j.prompt or "") ~= "" and ui.text{key = "prompt", j.prompt, tone = "muted", wrap = true},
		#facts > 0 and ui.text{key = "facts", table.concat(facts, " · "), tone = "muted", wrap = true},
		N(ui.row, {key = "actions", gap = 4, wrap = true},
			not running and ui.button{h = 26, pad = {0, 7}, key = "run", label = "Run now", icon = "play", tone = "accent", disabled = p.paused, on_press = deck.act("job_run_now", {job = j.id})},
			running and ui.button{h = 26, pad = {0, 7}, key = "stop", label = "Stop", on_press = deck.act("job_stop", {job = j.id})},
			j.paused and ui.button{h = 26, pad = {0, 7}, key = "resume", label = "Resume", on_press = deck.act("jobs_resume", {job = j.id})},
			not j.paused and ui.button{h = 26, pad = {0, 7}, key = "pause_one", label = "Pause", on_press = deck.act("jobs_pause", {job = j.id})},
			ui.toggle{h = 26, key = "enabled", label = "Enabled", on = j.enabled, on_toggle = deck.act("job_set_enabled", {job = j.id, on = not j.enabled})},
			not web and ui.button{h = 26, pad = {0, 7}, key = "edit", label = "Edit", on_press = deck.act("job_open", {job = j.id, what = "note"})},
			ui.button{h = 26, pad = {0, 7}, key = "owner", label = "Reassign owner", on_press = ui.intent("reassign", {id = j.id})},
			ui.button{h = 26, pad = {0, 7}, key = "delete", label = "Delete", tone = "error", disabled = running, on_press = deck.act("job_delete", {job = j.id})}),
		st.reassign == j.id and reassign(p, j),
		open and history(p, j, web))
end

-- New job: name, schedule, prompt, owner workspace (job_create; it writes the note, enabled)
local function form(p, st, web)
	local owners = {ui.button{key = "for:none", label = "None", selected = st.f_owner == 0 and st.f_special == "none",
		on_press = ui.intent("f_owner", {id = 0, special = "none"})}}
	for _, o in ipairs({{"atlas", "Atlas"}, {"chats", "Chats"}}) do
		owners[#owners + 1] = ui.button{key = "for:" .. o[1], label = o[2], selected = st.f_special == o[1], on_press = ui.intent("f_owner", {id = 0, special = o[1]})}
	end
	for _, w in ipairs(p.workspaces) do
		owners[#owners + 1] = ui.button{key = "for:" .. w.id, label = w.label, selected = st.f_owner == w.id, on_press = ui.intent("f_owner", {id = w.id, special = ""})}
	end
	local args = {name = st.f_name, schedule = st.f_schedule ~= "" and st.f_schedule or "manual", prompt = st.f_prompt}
	-- a workspace by its id (its label is a name, which two workspaces may share)
	if st.f_special ~= "" then args.for_project = st.f_special elseif st.f_owner ~= 0 then args.project_id = st.f_owner end
	if not web and st.f_folder ~= "" then args.folder = st.f_folder end
	return ui.column{key = "form", gap = 4, pad = 8, bg = "bg_panel", radius = "radius.md", role = "group", label = "New job",
		ui.text{key = "title", "New job", weight = "semibold"},
		ui.field{key = "name", value = st.f_name, placeholder = "Name", on_change = ui.intent("f", {field = "f_name"})},
		ui.field{key = "schedule", value = st.f_schedule, placeholder = "Schedule (manual, every 30m, at 2026-12-01 09:00, cron: 15 8 * * *)", on_change = ui.intent("f", {field = "f_schedule"})},
		ui.field{key = "prompt", value = st.f_prompt, placeholder = "What pi should do", on_change = ui.intent("f", {field = "f_prompt"})},
		not web and ui.field{key = "folder", value = st.f_folder, placeholder = "Folder it runs in (default: the owner's)", on_change = ui.intent("f", {field = "f_folder"})} or ui.spacer{key = "folder"},
		ui.text{key = "owner_title", "Owner", tone = "secondary"},
		ui.row{key = "owners", gap = 4, wrap = true, table.unpack(owners)},
		ui.text{key = "harness", "Runs pi; limits: the job note's, else Settings › Jobs", tone = "muted", wrap = true},
		ui.row{key = "actions", gap = 4,
			ui.button{key = "create", label = "Create", disabled = st.f_name == "", on_press = deck.act("job_create", args)},
			ui.button{key = "cancel", label = "Cancel", on_press = ui.intent("new")},
		},
	}
end

local function body(p, st, compact)
	local web = p.web
	local rows = {}
	local scope = scope_of(p, st)
	for _, j in ipairs(visible(p, st)) do
		if #rows > 0 then rows[#rows + 1] = ui.separator{key = "line:" .. j.id} end
		rows[#rows + 1] = job_row(p, st, j, web)
	end
	return N(ui.column, {key = "jobs", gap = 8, pad = compact and 6 or {14, 18}, grow = 1, role = "region", label = "Jobs"},
		kill_switch(p),
		N(ui.row, {key = "head", gap = 6, align = "center", wrap = true},
			ui.tabs{key = "scope", label = "Scope",
				ui.tab{key = "project", label = compact and "Project" or ("Project · " .. (p.project_label ~= "" and p.project_label or "none")),
					active = scope == "project", disabled = p.project == 0, on_press = ui.intent("scope", {scope = "project"})},
				ui.tab{key = "all", label = "All jobs", active = scope ~= "project", on_press = ui.intent("scope", {scope = "all"})},
			},
			ui.spacer{key = "gap", grow = 1},
			(p.other_machines or 0) > 0 and not compact and ui.badge{key = "machines", p.other_machines .. " on other machines", tone = "muted"},
			ui.button{key = "new", h = 28, bg = "pop", border = "line", icon = "plus", label = st.creating and "Close" or "New job…", on_press = ui.intent("new")}),
		st.creating and form(p, st, web),
		-- (a scroll: every job reachable however many there are)
		ui.scroll{key = "list", grow = 1, gap = 2, pad = {0, 0, 24, 0}, role = "list", table.unpack(rows)},
		#rows == 0 and ui.text{key = "empty", scope == "project" and "No jobs belong to this workspace" or "No jobs yet", tone = "muted"})
end

return ui.component{
	id = "deckhand.jobs",
	slot = "workspace.jobs", -- deckhand.work's Jobs mode (Atlas › Jobs places it too)
	state = {schema = 1, defaults = {scope = "project", open = "", reassign = "", creating = false,
		f_name = "", f_schedule = "", f_prompt = "", f_folder = "", f_owner = 0, f_special = "none"}, persist = {"scope"}},
	select = function(v)
		local j = v.jobs or {}
		local st = v.status or {}
		local project, label = 0, ""
		for _, s in ipairs((v.sessions or {}).open or {}) do
			if s.id == st.current_session and not s.home then project = s.project or 0 end
		end
		for _, w in ipairs(j.workspaces or {}) do if w.id == project then label = w.label end end
		return {
			items = j.items or {}, runs = j.runs or {}, workspaces = j.workspaces or {}, paused = j.paused == true,
			limit_reached = j.limit_reached == true, other_machines = j.other_machines or 0,
			project = project, project_label = label, web = (v.client or {}).platform == "web",
		}
	end,
	render = function(p, st, ctx) return body(p, st, false) end,
	compact = function(p, st, ctx) return body(p, st, true) end,
	intents = {
		scope = function(st, a) st.scope = a.scope end,
		open = function(st, a) st.open = st.open == a.id and "" or a.id end,
		reassign = function(st, a) st.reassign = st.reassign == a.id and "" or a.id end,
		new = function(st)
			st.creating = not st.creating
			st.f_name, st.f_schedule, st.f_prompt, st.f_folder, st.f_owner, st.f_special = "", "", "", "", 0, "none"
		end,
		f = function(st, a) st[a.field] = a.value or "" end,
		f_owner = function(st, a) st.f_owner, st.f_special = a.id or 0, a.special or "" end,
	},
}
