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
local DELETE_HELP = "Stop the run before deleting this job."
local last_seq, runs_cache, report_cache, followup_reply = 0, {}, {}, {}

local function N(ctor, props, ...)
	for i = 1, select("#", ...) do
		local c = select(i, ...)
		if c then props[#props + 1] = c end
	end
	return ctor(props)
end

local FILTERS = {{"all", "All"}, {"projects", "Projects"}, {"docks", "Dry Docks"}, {"other", "Standalone"}, {"atlas", "Atlas"}, {"chats", "Chats"}}
local MONTHS = {"Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"}
local WEEKDAYS = {[0] = "Sundays", "Mondays", "Tuesdays", "Wednesdays", "Thursdays", "Fridays", "Saturdays", "Sundays"}

local function duration(s)
	s = s or 0
	if s < 60 then return s .. " s" end
	if s < 3600 then return math.floor(s / 60) .. " min" end
	return math.floor(s / 3600) .. " h " .. math.floor((s % 3600) / 60) .. " min"
end

-- A schedule in plain words, read only from what the note says (the sandbox has no clock, so
-- never a next run here): manual, every N[mhd], at YYYY-MM-DD HH:MM and the cron forms whose
-- fire times the words describe exactly (core jobs_cron.odin: a step starts at 0 and stops at
-- the field's limit, so */N is only "every N" when N divides the hour or the day). Anything
-- else stays as written: a wrong description is worse than the note's own text.
local function cron_set(s, lo, hi) -- "a", "a-b" and lists of them; nil for anything else
	local set = {}
	for part in (s .. ","):gmatch("([^,]*),") do
		local a, b = part:match("^(%d+)%-(%d+)$")
		if not a then a = part:match("^(%d+)$"); b = a end
		a, b = tonumber(a), tonumber(b)
		if not a or a < lo or b > hi or a > b then return nil end
		for v = a, b do set[v] = true end
	end
	return set
end

local function schedule_words(schedule)
	local s = (schedule or ""):match("^%s*(.-)%s*$")
	if s == "manual" then return "Manual" end
	local n, unit = s:match("^every (%d+)([mhd])$")
	if n and tonumber(n) > 0 then
		local name = ({m = "minute", h = "hour", d = "day"})[unit]
		return tonumber(n) == 1 and "Every " .. name or "Every " .. tonumber(n) .. " " .. name .. "s"
	end
	local y, mo, d, at = s:match("^at (%d%d%d%d)%-(%d%d)%-(%d%d) (%d%d:%d%d)$")
	if y then
		local year, month, day, hh, mm = tonumber(y), tonumber(mo), tonumber(d), tonumber(at:sub(1, 2)), tonumber(at:sub(4, 5))
		local leap = year % 4 == 0 and year % 100 ~= 0 or year % 400 == 0
		local last = ({31, leap and 29 or 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31})[month]
		if last and day >= 1 and day <= last and hh < 24 and mm < 60 then
			return "Once, " .. MONTHS[month] .. " " .. day .. ", " .. year .. " at " .. at
		end
		return s
	end
	local f = {}
	for x in s:gmatch("%S+") do f[#f + 1] = x end
	if #f ~= 5 or f[4] ~= "*" then return s end
	local m, h, dom, dow = f[1], f[2], f[3], f[5]
	local minute = m:match("^%d%d?$") and tonumber(m) < 60 and tonumber(m)
	local hour = h:match("^%d%d?$") and tonumber(h) < 24 and tonumber(h)
	if dom == "*" and dow == "*" then
		if m == "*" and h == "*" then return "Every minute" end
		local every = tonumber(m:match("^%*/(%d+)$"))
		if h == "*" and every then
			if every < 1 then return s end -- */0: the core refuses it; never divide by it
			if every == 1 then return "Every minute" end
			return every < 60 and 60 % every == 0 and "Every " .. every .. " minutes" or s
		end
		if h == "*" and minute then return minute == 0 and "Every hour" or string.format("Every hour at :%02d", minute) end
		every = tonumber(h:match("^%*/(%d+)$"))
		if every and minute then
			local at_minute = minute == 0 and "" or string.format(" at :%02d", minute)
			if every < 1 then return s end
			if every == 1 then return "Every hour" .. at_minute end
			return every < 24 and 24 % every == 0 and "Every " .. every .. " hours" .. at_minute or s
		end
	end
	if not (minute and hour) then return s end
	local time = string.format("%02d:%02d", hour, minute)
	if dom ~= "*" then
		local day = dow == "*" and dom:match("^%d%d?$") and tonumber(dom)
		return day and day >= 1 and day <= 31 and "Monthly on day " .. day .. " at " .. time or s
	end
	if dow == "*" then return "Daily at " .. time end
	local set = cron_set(dow, 0, 7)
	if not set then return s end
	if set[7] then set[0], set[7] = true, nil end -- 7 is Sunday too
	local names, count = {}, 0
	for _, i in ipairs({1, 2, 3, 4, 5, 6, 0}) do if set[i] then names[#names + 1], count = WEEKDAYS[i], count + 1 end end
	if count == 7 then return "Daily at " .. time end
	if count == 5 and not set[0] and not set[6] then return "Weekdays at " .. time end
	if count == 2 and set[0] and set[6] then return "Weekends at " .. time end
	local list = #names == 1 and names[1] or table.concat(names, ", ", 1, #names - 1) .. " and " .. names[#names]
	return list .. " at " .. time
end

-- A run line as the core writes it: "- YYYY-MM-DD HH:MM <glyph> <status> <duration>[ $cost]
-- — <headline> · [run](…)", or a skip "… ⏭ skipped (reason)". nil for any other line.
local RESULTS = {ok = {"success", "Passed"}, needs_you = {"waiting", "Needs you"}, failed = {"error", "Failed"},
	check_failed = {"error", "Check failed"}, timeout = {"error", "Timed out"}, over_limit = {"error", "Over limit"},
	looping = {"error", "Looping"}, stalled = {"error", "Stalled"}, folder_missing = {"error", "Folder missing"},
	quiet = {"idle", "Quiet"}, unchanged = {"idle", "Unchanged"}, skipped = {"idle", "Skipped"}}
local function run_line(line)
	local mo, d, hm, rest = line:match("^%-?%s*%d%d%d%d%-(%d%d)%-(%d%d) (%d%d:%d%d)%s+(.*)$")
	local status, tail = (rest or ""):match("^%S+%s+([%w_]+)%s*(.*)$")
	if not status or not MONTHS[tonumber(mo)] then return nil end
	local h, m, s = tail:match("^(%d+)h(%d+)m"), nil, nil
	if not h then m, s = tail:match("^(%d+)m(%d+)s") end
	if not h and not m then s = tail:match("^(%d+)s") end
	local cost = tail:match("^%S*%s+%$(%d+%.%d+)")
	local took = h and duration(tonumber(h) * 3600 + tonumber(tail:match("^%d+h(%d+)m")) * 60) or m and duration(tonumber(m) * 60 + tonumber(s)) or s and duration(tonumber(s)) or ""
	local headline = status == "skipped" and (tail:gsub("^%((.-)%)", "%1")) or (tail:match("—%s*(.*)$") or "")
	headline = headline:gsub("%s*·%s*%[run%]%b()%s*$", "")
	local result = RESULTS[status] or {"idle", (status:gsub("_", " "):gsub("^%l", string.upper))}
	if status == "failed" and headline == "stopped by the user" then result = {"stopped", "Stopped"} end
	if cost then took = (took ~= "" and took .. " · " or "") .. "$" .. cost end
	return {when = MONTHS[tonumber(mo)] .. " " .. tonumber(d) .. ", " .. hm, state = result[1], label = result[2], took = took, headline = headline}
end

-- kit.empty's copy column fits its text, which collapses to one character inside a plain column;
-- let it take the width (kit proposal: copy w = "grow").
local function empty_state(props)
	local n = k.empty(props)
	for _, c in ipairs(n) do if type(c) == "table" and c.key == "copy" then c.w = "grow" end end
	return n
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

local function needs_you_active(j)
	return not j.needs_you_handled and (j.last_status == "needs_you" or #(j.needs_you or {}) > 0)
end

local function attention(j)
	local s = j.last_status or ""
	if s == "needs_you" and j.needs_you_handled and #(j.needs_you or {}) == 0 then return false end
	return j.broken or needs_you_active(j) or
		(s ~= "" and s ~= "ok" and s ~= "quiet" and s ~= "unchanged" and not stopped(j))
end

local function status(j)
	if j.running then return k.status{key = "running", label = "Running", state = "working"} end
	if j.broken then return k.status{key = "status", label = "Invalid note", state = "error"} end
	if needs_you_active(j) then return k.status{key = "status", label = "Needs you", state = "waiting"} end
	if j.last_status == "needs_you" and j.needs_you_handled then return k.status{key = "status", label = "Handled", state = "idle"} end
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

local function needs_you_banner(j)
	if not needs_you_active(j) then return false end
	local items = {}
	for i, line in ipairs(j.needs_you or {}) do
		items[#items + 1] = ui.text{key = "item:" .. i, "• " .. line, wrap = true}
	end
	if #items == 0 and (j.last_headline or "") ~= "" then
		items[1] = ui.text{key = "item:1", j.last_headline, wrap = true}
	end
	return N(ui.column, {key = "needs_you_card", w = "grow", gap = 8, pad = {12, 16}, bg = "bg_panel", border = "border", radius = "radius.lg", role = "region", label = "Needs you"},
		ui.row{key = "head", gap = 8, align = "center", wrap = true,
			k.status{key = "badge", label = "Needs you", state = "waiting"},
			ui.text{key = "hint", "Review and follow up with Atlas or mark handled", fg = "text_secondary", size = "caption", w = "grow", wrap = true}},
		#items > 0 and ui.column{key = "items", gap = 4, w = "grow", table.unpack(items)},
		k.toolbar{key = "actions", label = "Needs you actions", gap = 6,
			k.button{key = "ask_atlas", label = "Ask Atlas", icon = "compose", intent = "primary", dense = true,
				on_press = deck.act("job_follow_up", {job = j.id})},
			(j.last_run or "") ~= "" and k.button{key = "view_output", label = "View output", icon = "file", intent = "secondary", dense = true,
				on_press = ui.intent("view_report", {job = j.id, run = j.last_run})} or false,
			k.button{key = "dismiss", label = "Mark handled", intent = "quiet", dense = true,
				on_press = deck.act("job_mark_read", {job = j.id, dismiss = true})}})
end

local function paused(j)
	return j.paused and k.status{key = "paused", label = "Paused", state = "idle", icon = "pause"} or false
end

local function execution(p, j)
	if j.running then return k.button{key = "stop", label = "Stop run", icon = "stop", intent = "danger", on_press = deck.act("job_stop", {job = j.id})} end
	return k.button{key = "run", label = "Run now", icon = "play", intent = "secondary",
		disabled = p.paused, on_press = deck.act("job_run_now", {job = j.id}),
		p.paused and ui.tooltip{key = "tip", "All jobs are paused"} or false}
end

-- Pause semantics are a tooltip, not a paragraph under the buttons.
local function pause_job(j)
	return k.button{key = j.paused and "resume" or "pause_one", label = j.paused and "Resume job" or "Pause job",
		icon = j.paused and "play" or "pause", intent = "quiet",
		on_press = deck.act(j.paused and "jobs_resume" or "jobs_pause", {job = j.id}),
		ui.tooltip{key = "tip", j.paused and "Resume future starts of this job" or PAUSE_HELP}}
end

local function delete_job(j, menu)
	local props = {key = "delete", label = "Delete job…", intent = "danger", disabled = j.running == true, on_press = deck.act("job_delete", {job = j.id})}
	if menu then
		props.desc = j.running and "Stop the run first" or nil
		props.on_press = ui.intent("pick", {action = props.on_press})
		return k.menu_item(props)
	end
	props[1] = j.running and ui.tooltip{key = "tip", DELETE_HELP} or false
	return k.button(props)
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
local function remote_row(j, machine)
	local why = table.concat(j.needs_you or {}, " · ")
	local line = {machine or nil}
	if schedule_words(j.schedule) ~= "" then line[#line + 1] = schedule_words(j.schedule) end
	line[#line + 1] = "Read only"
	return ui.column{key = "remote:" .. j.machine .. ":" .. j.id, pad = {8, 12}, gap = 4,
		ui.row{key = "head", gap = 8, align = "center", wrap = true,
			ui.text{key = "name", j.name, wrap = true}, status(j), paused(j)},
		ui.text{key = "schedule", table.concat(line, " · "), fg = "text_secondary", size = "caption", clip = true},
		why ~= "" and ui.text{key = "why", why, tone = "waiting", wrap = true} or
			(j.last_headline or "") ~= "" and ui.text{key = "headline", j.last_headline, fg = "text_secondary", size = "caption", wrap = true} or false}
end

local function run_of(p, id)
	for _, r in ipairs(p.runs) do if r.job_id == id then return r end end
	return nil
end

local function kill_switch(p, split)
	return k.toolbar{key = "kill", label = "All jobs on " .. p.host,
		split and ui.icon{key = "machine", name = p.paused and "pause" or "mark_idle", fg = p.paused and "text_secondary" or "done"} or false,
		ui.text{key = "state", (p.paused and "All jobs are paused · " or "") .. p.host, fg = "text_secondary", w = split and "grow" or 210, min_w = split and 64 or nil, clip = not split, wrap = split,
			ui.tooltip{key = "tip", p.host}},
		p.limit_reached and k.status{key = "limit", label = "Spending limit reached", state = "error"} or false,
		k.button{key = p.paused and "resume" or "pause", label = p.paused and "Resume all jobs" or "Pause all jobs",
			icon = p.paused and "play" or "pause", dense = true, intent = split and "quiet" or "secondary",
			on_press = deck.act(p.paused and "jobs_resume" or "jobs_pause", {})}}
end

-- Reassign owner: a workspace, Atlas, Chats or none (job_owner_reassign keeps folder and run_dir)
local function reassign(p, st, j, close)
	local kids = {}
	for _, o in ipairs({{"atlas", "Atlas"}, {"chats", "Chats"}, {"none", "None"}}) do
		kids[#kids + 1] = k.button{key = "to:" .. o[1], label = o[2], selected = j.owner_kind == o[1], intent = "quiet", dense = true,
			on_press = deck.act("job_owner_reassign", {job = j.id, owner = o[1]})}
	end
	return ui.column{key = "reassign", gap = 8, role = "group", label = "Reassign owner", w = "grow",
		pad = close and 12 or nil, bg = close and "bg_panel" or nil, border = close and "border" or nil, radius = close and "radius.lg" or nil,
		ui.row{key = "head", gap = 8, align = "center", w = "grow",
			ui.text{key = "title", "Reassign owner", weight = "medium", w = "grow"},
			close or false},
		ui.text{key = "hint", "Its folder and run history stay where they are.", fg = "text_secondary", size = "caption", wrap = true},
		k.project_choices{projects = p.workspaces, leading = kids, selected = j.owner_project, prefix = "to:",
			query = st.owner_query, page = st.owner_page, search = ui.intent("owner_filter"),
			move = function(page) return ui.intent("owner_page", {page = page}) end,
			pick = function(w) return deck.act("job_owner_reassign", {job = j.id, project_id = w.id}) end},
	}
end

-- One run: when, the result (glyph and word), how long, its headline. Clickable when a run id is known.
local function run_row(i, line, job_id, run_id, selected)
	local r = run_line(line)
	local press = run_id and run_id ~= "" and ui.intent("view_report", {job = job_id, run = run_id}) or nil
	if not r then
		if press then
			return k.list_row{key = "run:" .. i, label = line, bg = selected and "sel" or nil, pad = {8, 12}, on_press = press}
		end
		return ui.text{key = "run:" .. i, line, pad = {8, 12}, wrap = true, fg = i > 1 and "text_secondary" or nil}
	end
	local inner = ui.row{key = press and "inner" or ("run:" .. i), w = "grow", gap = 12, pad = press and {4, 0} or {8, 12}, min_h = 36, align = "center", wrap = true,
		role = not press and "listitem" or nil, label = not press and (r.when .. " · " .. r.label) or nil,
		ui.text{key = "when", r.when, w = 104, tabular = true, fg = "text_secondary"},
		ui.row{key = "result", w = 116, k.status{key = "status", state = r.state, label = r.label}},
		ui.text{key = "took", r.took, w = 112, tabular = true, fg = "text_secondary"},
		ui.text{key = "headline", r.headline, w = "grow", min_w = 160, wrap = true}}
	if not press then return inner end
	return k.button{key = "run:" .. i, label = r.when .. " · " .. r.label, hide_label = true, intent = "quiet",
		w = "grow", pad = {4, 12}, justify = "start", bg = selected and "sel" or nil, on_press = press, inner}
end

local function report_panel(p, st, j, close_label)
	if st.report_job ~= j.id or (st.report_run or "") == "" then return false end
	local rep = p.report_data or {}
	local d = rep.data or {}
	local matched = rep.command == "job_run_report" and (not rep.ok or (d.job == j.id and d.run == st.report_run))
	local meta_parts = {}
	if matched and rep.ok then
		if (d.turns or 0) > 0 then meta_parts[#meta_parts + 1] = tostring(d.turns) .. " turns" end
		if (d.cost or 0) > 0 then meta_parts[#meta_parts + 1] = string.format("$%.2f", d.cost) end
	end
	local rinfo = matched and rep.ok and RESULTS[d.status or ""] or nil
	local src = matched and rep.ok and (d.summary or "") or ""
	if #src > 14500 then src = src:sub(1, 14500) .. "\n\n…(truncated)" end
	return N(ui.column, {key = "report_view", w = "grow", gap = 10, pad = {12, 16}, bg = "bg_panel", border = "border", radius = "radius.lg", role = "region", label = "Run output"},
		ui.row{key = "head", w = "grow", gap = 8, align = "center", wrap = true,
			k.button{key = "close", label = close_label, intent = "quiet", dense = true, on_press = ui.intent("close_report")},
			ui.text{key = "run_id", st.report_run, weight = "medium", tabular = true, w = "grow", clip = true},
			rinfo and k.status{key = "status", state = rinfo[1], label = rinfo[2]} or false,
			#meta_parts > 0 and ui.text{key = "meta", table.concat(meta_parts, " · "), fg = "text_secondary", size = "caption", tabular = true} or false,
			k.button{key = "ask_atlas", label = "Ask Atlas", icon = "compose", intent = "secondary", dense = true,
				on_press = deck.act("job_follow_up", {job = j.id, run = st.report_run})}},
		not matched and ui.text{key = "loading", "Loading run output…", fg = "text_secondary"},
		matched and not rep.ok and ui.text{key = "error", rep.error or "Could not load run output.", tone = "error", wrap = true},
		matched and rep.ok and (src ~= "" and ui.markdown{key = "markdown", src = src} or ui.text{key = "empty", "No output recorded for this run.", fg = "text_secondary"}),
		matched and rep.ok and d.truncated and ui.text{key = "truncated", "Showing the first 14 KB of this run's report.", fg = "text_secondary", size = "caption"})
end

-- the run history (the note's run lines, newest first), inline run output viewer, and running log.
local function history(p, st, j, compact, titled)
	local run_ids = {}
	local rdata = p.runs_data and p.runs_data.ok and p.runs_data.data or nil
	if rdata and rdata.job == j.id then
		for i, run in ipairs(rdata.runs or {}) do run_ids[i] = run.run end
	end
	if not run_ids[1] and (j.last_run or "") ~= "" then run_ids[1] = j.last_run end
	local lines = {}
	for i, l in ipairs(j.history or {}) do
		local rid = run_ids[i]
		lines[#lines + 1] = run_row(i, l, j.id, rid, st.report_job == j.id and rid ~= nil and st.report_run == rid)
	end
	-- the run going now's log: only while the row says it runs (the runs may say an older moment)
	local r = j.running == true and run_of(p, j.id) or nil
	local viewing = st.report_job == j.id and (st.report_run or "") ~= ""
	return N(ui.column, {key = "history", gap = 12, w = "grow", role = "log", label = "Run history"},
		titled and ui.text{key = "title", "Run history", weight = "medium"},
		r and N(ui.column, {key = "log", gap = 6, pad = 12, w = "grow", bg = "bg_panel", border = "border", radius = "radius.lg", role = "log", label = "Log"},
			ui.row{key = "head", gap = 8, align = "center", wrap = true,
				k.status{key = "now", state = "working", label = "Running now"},
				ui.text{key = "title", r.id .. " · " .. duration(r.duration) .. " · " .. (r.turns or 0) .. " turns", fg = "text_secondary", tabular = true}},
			ui.text{key = "tail", (r.log_tail or "") ~= "" and r.log_tail or "No output yet", code = true, fg = "text_secondary", wrap = true}),
		viewing and report_panel(p, st, j, titled and "Hide output" or "← All runs"),
		(not viewing or titled) and #lines == 0 and ui.text{key = "none", r and "No completed runs yet" or "No runs yet", fg = "text_secondary"},
		(not viewing or titled) and #lines > 0 and k.group{key = "runs", table.unpack(lines)},
		(not viewing) and (j.last_run or "") ~= "" and not compact and k.button{key = "report", label = "View last output", icon = "file", dense = true,
			on_press = ui.intent("view_report", {job = j.id, run = j.last_run})})
end

local function edit_form(j, web)
	if web then return k.button{key = "edit_form", label = "View job…", intent = "quiet",
		on_press = ui.intent("view_job", {id = j.id})} end
	return k.button{key = "edit_form", label = "Edit job…", intent = "quiet", on_press = {kind = "native", action = "job_form_load", args = {job = j.id}}}
end

-- A project's Jobs mode: rows that open in place, with the job's controls under its name.
local function job_row(p, st, j, web, group, compact)
	-- running: the row's own word (State), so Run now, Stop and Delete never disagree with its badge,
	-- whatever moment the runs list is from
	local open = st.open == j.id
	local facts = {}
	if (j.model or "") ~= "" then facts[#facts + 1] = j.model end
	if (j.timeout or 0) > 0 then facts[#facts + 1] = "timeout " .. duration(j.timeout) end
	local select = ui.intent("open", {id = j.id})
	local schedule = schedule_words(j.schedule) .. (open and (j.folder or "") ~= "" and " · " .. j.folder or "")
	schedule = schedule:gsub("^ · ", "")
	local detail = open or scope_of(p, st) == "project" or p.project == 0
	-- Keep job:<id>/head, actions and manage addressable by the Jobs scene.
	return k.list_row{key = "row:" .. j.id, gap = 4, align = "start", pad = {8, 12}, radius = "radius.md", bg = open and "sel" or nil,
		leading = k.button{key = "chevron", intent = "quiet", label = j.name, hide_label = true, focusable = false, pad = {4, 0}, fg = "text_secondary",
			icon = open and "chevron_down" or "chevron_right", on_press = select},
		content = N(ui.column, {key = "job:" .. j.id, w = "grow", gap = 6, role = "listitem", label = j.name, selected = open},
			N(ui.row, {key = "head", gap = 8, align = "center", wrap = true},
				k.button{key = "name", label = j.name, intent = "quiet", weight = "medium", pad = {4, 0}, clip = true, w = "grow", min_w = 96,
					justify = "start", on_press = select},
				status(j), paused(j),
				(j.unread or 0) > 0 and ui.badge{key = "unread", tostring(j.unread), tone = "accent"},
				scope_of(p, st) ~= "project" and j.owner_kind ~= "other" and ui.text{key = "owner", owner_label(j), fg = "text_secondary", clip = true, max_w = 200}),
			ui.text{key = "schedule", schedule, fg = "text_secondary", wrap = true},
			open and needs_you_banner(j),
			open and (j.progress or "") ~= "" and ui.text{key = "progress", j.progress, tone = "accent"},
			open and (j.last_headline or "") ~= "" and ui.text{key = "headline", j.last_headline, fg = "text_secondary", wrap = true},
			(j.error or "") ~= "" and ui.text{key = "error", j.error, tone = "error", wrap = true},
			(j.paused_why or "") ~= "" and ui.text{key = "why", j.paused_why, tone = "waiting", wrap = true},
			open and (j.prompt or "") ~= "" and ui.text{key = "prompt", j.prompt, fg = "text_secondary", wrap = true},
			open and #facts > 0 and ui.text{key = "facts", table.concat(facts, " · "), fg = "text_secondary", wrap = true},
			detail and k.toolbar{key = "actions", label = "Job actions for " .. j.name, gap = 4, execution(p, j), pause_job(j)},
			open and k.toolbar{key = "manage", label = "Manage " .. j.name, gap = 4,
				ui.toggle{key = "enabled", label = "Enabled", on = j.enabled, on_toggle = deck.act("job_set_enabled", {job = j.id, on = not j.enabled})},
				not compact and edit_form(j, web) or false,
				not compact and not web and k.button{intent = "quiet", key = "edit", label = "Edit as note…", on_press = {kind = "native", action = "job_form_load", args = {job = j.id, raw = true}}} or false,
				k.button{key = "owner", label = "Reassign owner…", intent = "quiet", on_press = ui.intent("reassign", {id = j.id, group = group})},
				delete_job(j)},
			st.reassign == j.id and reassign(p, st, j),
			open and history(p, st, j, compact, true))}
end

-- All jobs: the entire row selects; only the local selection gets actions.
local function sidebar_row(j, selected)
	local state = status(j) or paused(j)
	local hint = state.label .. (j.paused and state.key ~= "paused" and " · Paused" or "")
	return ui.column{key = "job:" .. j.id, role = "listitem", label = j.name, selected = selected,
		ui.row{key = "head",
			k.list_row{key = "name", label = j.name, secondary = schedule_words(j.schedule), copy_clip = true, min_h = 52,
				-- The listitem carries the selection; a selected wide button would also draw an accent edge.
				bg = selected and "sel" or nil,
				on_press = ui.intent("open", {id = j.id, pick = true}),
				leading = ui.column{key = "badges", pad = {2, 0, 18, 2},
					ui.icon{key = state.key, name = state.icon, fg = state.fg, role = "status", label = hint}},
				trailing = ui.tooltip{key = "tip", j.name .. " · " .. hint},
				status = (j.unread or 0) > 0 and ui.badge{key = "unread", tostring(j.unread), tone = "accent"} or false}}}
end

-- A read-only value in a details group: the label left, the value right.
local function fact(key, label, value)
	return ui.row{key = key, w = "grow", gap = 16, pad = {10, 16}, min_h = 40, align = "center", wrap = true, role = "listitem", label = label,
		ui.text{key = "label", label, w = 120, fg = "text_secondary"},
		ui.text{key = "value", value, w = "grow", min_w = 160, wrap = true}}
end

local function definition(j, data)
	local f = data and data.job == j.id and data or j
	local steps = f ~= j and f.steps or {{kind = 1, text = j.prompt}}
	local cards = {}
	for i, step in ipairs(steps) do
		local kind = ({[0] = "Script", "Prompt", "Follow-up", "Handoff"})[step.kind] or "Step"
		cards[i] = ui.column{key = i == 1 and "step" or "step:" .. i, w = "grow", gap = 8, pad = {12, 16}, bg = "bg_panel", border = "border", radius = "radius.lg",
			ui.row{key = "head", gap = 8, align = "center", w = "grow",
				ui.badge{key = "number", tostring(i), fg = "text_secondary", bg = "bg_field"},
				ui.text{key = "label", kind, weight = "medium"},
				ui.text{key = "name", step.name or "", grow = 1, clip = true, fg = "text_secondary"},
				ui.text{key = "agent", step.kind == 0 and "Shell" or "pi", fg = "text_secondary", size = "caption"}},
			ui.text{key = "prompt", (step.text or "") ~= "" and step.text or "Open the note to see this step.", w = "grow", wrap = true,
				fg = (step.text or "") ~= "" and nil or "text_secondary"}}
	end
	local latest = j.last_headline or ""
	if latest == "" then latest = (j.history or {})[1] or (j.running and "Running" or "No runs yet") end
	local timeout = type(f.timeout) == "number" and f.timeout > 0 and duration(f.timeout) or type(f.timeout) == "string" and f.timeout or ""
	return ui.column{key = "definition", gap = 24, w = "grow",
		N(ui.column, {key = "job", w = "grow", gap = 8},
			ui.row{key = "title", w = "grow", gap = 8, align = "center", pad = {0, 2},
				ui.text{key = "label", "Steps", size = "title", weight = "medium", w = "grow"},
				f == j and ui.text{key = "preview", "Prompt preview", fg = "text_secondary", size = "caption"} or false},
			ui.column{key = "steps", gap = 8, w = "grow", table.unpack(cards)}),
		k.group{key = "schedule", label = "Schedule",
			schedule_words(j.schedule) ~= "" and fact("repeat", "Repeat", schedule_words(j.schedule)) or false,
			k.setting{key = "enabled_row", label = "Enabled", desc = j.enabled and "Runs on its schedule" or "Runs only when you choose Run now",
				control = ui.toggle{key = "enabled", label = "Enabled", clip = true, w = 44, on = j.enabled, on_toggle = deck.act("job_set_enabled", {job = j.id, on = not j.enabled})}}},
		k.group{key = "workspace", label = "Workspace",
			fact("owner", "Belongs to", owner_label(j)), fact("folder", "Runs in", (j.folder or "") ~= "" and j.folder or "Owner’s folder")},
		k.group{key = "settings", label = "Run settings",
			f.model ~= nil and fact("model", "Model", f.model ~= "" and f.model or "pi default") or false,
			(f.access or "") ~= "" and fact("access", "Access", ({read = "Read only", full = "Full"})[f.access] or f.access) or false,
			(f.notify or "") ~= "" and fact("notify", "Notify", ({attention = "Needs attention", always = "Always", never = "Never"})[f.notify] or f.notify) or false,
			(tonumber(f.max_turns) or 0) > 0 and fact("turns", "Max turns", tostring(f.max_turns)) or false,
			timeout ~= "" and fact("timeout", "Timeout", timeout) or false,
			-- a job without steps: the core sends no model, access or notify
			f.model == nil and ui.text{key = "unavailable", "Open the note for run settings.", fg = "text_secondary", pad = {10, 16}, wrap = true} or false},
		k.group{key = "latest", label = "Latest run",
			ui.row{key = "latest_row", w = "grow", gap = 12, pad = {10, 16}, align = "center", wrap = true,
				ui.text{key = "headline", latest, w = "grow", min_w = 180, wrap = true},
				(j.last_run or "") ~= "" and k.button{key = "view_output", label = "View output", icon = "file", intent = "quiet", dense = true,
					on_press = ui.intent("view_report", {job = j.id, run = j.last_run})} or false}}}
end

local function details(p, st, j, group, empty)
	if not j then return ui.column{key = "details", grow = 1, justify = "center", align = "center", pad = 24,
		empty or empty_state{key = "none", label = "No local job selected", icon = "clock", desc = "Select a job on " .. p.host .. ". Jobs on other machines are read only."}} end
	local tabs = {}
	for _, label in ipairs({"Overview", "Runs", "Note"}) do
		tabs[#tabs + 1] = ui.tab{key = label, label = label, active = st.detail == label,
			fg = st.detail == label and "text" or "text_secondary", min_h = 36, pad = {0, 12}, on_press = ui.intent("detail", {tab = label, job = j.id})}
	end
	local note = st.detail == "Note"
	local year, month, day = (j.last_run or ""):match("^(%d%d%d%d)%-?(%d%d)%-?(%d%d)")
	local meta = {owner_label(j)}
	if schedule_words(j.schedule) ~= "" then table.insert(meta, 1, schedule_words(j.schedule)) end
	if year and MONTHS[tonumber(month)] then meta[#meta + 1] = "Last run " .. MONTHS[tonumber(month)] .. " " .. tonumber(day) .. ", " .. year end
	local failed = st.loading_job == j.id and p.load_error
	local more = st.more == j.id and k.menu{key = "job_menu", label = "Actions for " .. j.name, w = 240, on_toggle = ui.intent("more", {id = j.id}),
		p.web and k.menu_item{key = "edit_form", label = "View job…", on_press = ui.intent("view_job", {id = j.id})} or false,
		not p.web and k.menu_item{key = "edit", label = "Edit as note…", on_press = ui.intent("edit_job", {id = j.id, raw = true})} or false,
		k.menu_item{key = "reassign_owner", label = "Reassign owner…", on_press = ui.intent("reassign", {id = j.id, group = group})},
		delete_job(j, true)} or false
	return ui.column{key = "details", grow = 1, align = "center", pad = p.narrow and {12, 16} or {20, 32},
		N(ui.scroll, {key = "job_details:" .. j.id, w = "grow", max_w = 800, grow = 1, gap = 16},
			ui.row{key = "header", gap = 12, align = "center", wrap = true, w = "grow",
				ui.column{key = "title", gap = 4, grow = 1, min_w = 220,
					ui.row{key = "name_row", gap = 10, align = "center", wrap = true,
						ui.text{key = "name", j.name, role = "heading", size = "heading", weight = "semibold", wrap = true}, status(j), paused(j)},
					ui.text{key = "schedule", table.concat(meta, " · "), fg = "text_secondary", wrap = true}},
				ui.row{key = "actions", gap = 4, align = "center",
					execution(p, j), pause_job(j),
					-- Edit opens the job's form here, in place of these details (job_sheet's inline modal).
					not p.web and k.button{key = "edit_form", label = "Edit", icon = "compose", intent = "quiet", on_press = ui.intent("edit_job", {id = j.id})} or false,
					k.icon_button{key = "more", label = "More actions for " .. j.name, icon = "more", selected = st.more == j.id, on_press = ui.intent("more", {id = j.id})},
					more}},
			needs_you_banner(j),
			(j.progress or "") ~= "" and ui.text{key = "progress", j.progress, wrap = true, fg = "accent"},
			(j.error or "") ~= "" and ui.text{key = "error", j.error, tone = "error", wrap = true},
			(j.paused_why or "") ~= "" and ui.text{key = "why", j.paused_why, tone = "waiting", wrap = true},
			failed and ui.text{key = "load_error", failed, tone = "error", wrap = true},
			st.reassign == j.id and reassign(p, st, j, k.button{key = "done", label = "Done", dense = true, intent = "quiet", on_press = ui.intent("reassign", {id = j.id, group = group})}),
			ui.column{key = "tabbar", gap = 0, w = "grow",
				ui.tabs{key = "detail", label = "Job details", min_h = 36, table.unpack(tabs)},
				ui.separator{key = "line"}},
			st.detail == "Overview" and definition(j, p.definition),
			st.detail == "Runs" and history(p, st, j, false),
			note and (j.prompt or "") ~= "" and k.group{key = "note", label = "Prompt",
				ui.text{key = "prompt", j.prompt, wrap = true, pad = {10, 16}, w = "grow"}},
			note and ((j.model or "") ~= "" or (j.timeout or 0) > 0) and k.group{key = "limits", label = "Model and limits",
				(j.model or "") ~= "" and fact("model", "Model", j.model) or false,
				(j.timeout or 0) > 0 and fact("timeout", "Timeout", duration(j.timeout)) or false},
			note and k.button{key = "edit", label = p.web and "View job…" or "Edit note", icon = "file",
				on_press = p.web and ui.intent("view_job", {id = j.id}) or ui.intent("edit_job", {id = j.id})})}
end

-- The first-run state: what a job is, New job, and how a run works.
local function first_run(new)
	local function step(key, icon, title, desc)
		return ui.column{key = key, gap = 4, pad = 12, w = "grow", min_w = 160, bg = "bg_panel", border = "border", radius = "radius.lg",
			ui.row{key = "head", gap = 8, align = "center", ui.icon{key = "icon", name = icon, fg = "text_secondary"}, ui.text{key = "title", title, weight = "medium"}},
			ui.text{key = "desc", desc, fg = "text_secondary", size = "caption", wrap = true}}
	end
	return empty_state{key = "empty", label = "No jobs yet", icon = "clock",
		desc = "A job runs pi on a prompt, on a schedule or when you choose Run now, in its owner's folder on this Mac.",
		action = new,
		extra = ui.column{key = "how", gap = 8, w = "grow", max_w = 720,
			ui.text{key = "title", "How a run works", fg = "text_secondary", weight = "medium"},
			ui.row{key = "steps", gap = 8, w = "grow", wrap = true,
				step("when", "clock", "On schedule", "It starts at its time while Deckhand runs, or now with Run now."),
				step("where", "folder", "In its folder", "pi works in its owner's folder with the job's model and limits."),
				step("report", "bell", "Reports back", "Each run leaves a report; Needs you marks the ones to read.")}}}
end

local function body(p, st, compact)
	local scope, split = scope_of(p, st), p.global and not compact
	local rows, filters = {}, {}
	local title = p.project_label ~= "" and p.project_label or "This project"
	for _, f in ipairs(FILTERS) do
		if scope == f[1] then title = f[2] end
		filters[#filters + 1] = split and k.button{key = f[1], label = f[2], selected = scope == f[1], intent = "quiet", dense = true, pad = {4, 7},
			fg = scope == f[1] and "text" or "text_secondary", on_press = ui.intent("filter", {scope = f[1]})}
			or ui.tab{key = f[1], label = f[2], active = scope == f[1], min_h = 32, pad = {0, 8},
			fg = scope == f[1] and "text" or "text_secondary", on_press = ui.intent(p.global and "filter" or "scope", {scope = f[1]})}
	end
	if not p.global then filters[#filters + 1] = ui.tab{key = "project", label = p.project_label ~= "" and p.project_label or "This project", min_h = 32, pad = {0, 8},
		fg = scope == "project" and "text" or "text_secondary", active = scope == "project", disabled = p.project == 0, on_press = ui.intent("scope", {scope = "project"})} end
	local total, running, waiting = 0, 0, 0
	local visible, selected, owner = groups(p, st, split)
	-- All jobs names machines only when more than one has jobs listed
	local listed = 0
	for _, m in ipairs(visible) do if m.count > 0 then listed = listed + 1 end end
	local headers = p.enabled and scope ~= "project" and (not split or listed > 1)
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
		if headers and (m.count > 0 or not split and scope == "all" and st.query == "") then
			rows[#rows + 1] = ui.button{key = key, label = "On " .. m.name, desc = m.status .. " · " .. m.count, fg = "text_secondary",
				icon = closed and "chevron_right" or "chevron_down", h = 30, w = "grow", weight = "medium", radius = "radius.md", pad = {4, 8},
				on_press = ui.intent("fold", {key = key})}
		end
		for _, group in ipairs(m.owners) do
			if not closed and scope ~= "project" then
				local key = "group:" .. m.no .. ":" .. group.label
				rows[#rows + 1] = split and ui.row{key = key, gap = 8, align = "center", pad = {12, 8, 4, 8},
					ui.text{key = "label", group.label, size = "caption", weight = "medium", fg = "text_secondary", grow = 1, wrap = true},
					ui.text{key = "count", tostring(#group.jobs), size = "caption", fg = "text_secondary", tabular = true}}
					or k.section{key = key, label = group.label, count = #group.jobs}
			end
			for _, j in ipairs(group.jobs) do
				total = total + 1
				if j.running then running = running + 1 end
				if needs_you_active(j) then waiting = waiting + 1 end
				if not closed then
					rows[#rows + 1] = m.no ~= 0 and remote_row(j, not headers and m.name) or split and sidebar_row(j, j == selected) or job_row(p, st, j, p.web, group.label, compact)
					if not split then rows[#rows + 1] = ui.separator{key = "line:" .. m.no .. ":" .. j.id} end
				end
			end
		end
	end
	local filtered = st.query ~= "" or scope ~= "project" and scope ~= "all" or split and (st.activity or "all") ~= "all"
	local search = ui.field{key = "search", min_h = 32, min_w = 160, w = "grow", bg = "bg_field", border = "border", value = st.query,
		label = "Filter jobs", icon = "search", placeholder = split and "Search jobs or owners" or "Job, owner, host or folder", on_change = ui.intent("search")}
	local new = not p.web and not compact and k.button{key = "new_job", label = "New job", icon = "plus", intent = "primary",
		on_press = {kind = "native", action = "job_form_new", args = {}}} or nil
	local empty = total == 0 and (filtered and k.feedback{key = "empty", kind = "no_matches", label = "No matching jobs",
			action = k.button{key = "clear", label = "Clear filters", on_press = ui.intent("clear")}}
		or scope == "project" and empty_state{key = "empty", label = "No jobs belong to this workspace", icon = "clock", pad = {24, 16},
			desc = "A job runs pi on a prompt in this workspace's folder, on a schedule or when you choose Run now.", action = split and new or nil}
		or first_run(split and new or nil))
	local sheet = ui.use("deckhand.job_sheet", {key = split and not p.web and "new_button" or "sheet"})
	local view = st.view_job and ui.use("deckhand.job_sheet", {key = st.view_job}) or false
	local metrics = ui.row{key = "metrics", gap = 12, wrap = true,
		ui.text{key = "total", total .. " total", fg = "text_secondary", tabular = true},
		ui.text{key = "running", running .. " running", fg = running > 0 and "running" or "text_secondary", tabular = true},
		waiting > 0 and ui.text{key = "waiting", waiting .. " need you", tone = "waiting"} or false,
		scope == "all" and st.query == "" and p.enabled and p.other_machines > 0 and ui.text{key = "remote", p.other_machines .. " on other machines", fg = "text_secondary"} or false}
	local items = (compact and ui.column or ui.scroll){key = "list", grow = not compact and 1 or nil, gap = 2, pad = {0, 0, 24, 0}, role = "list", table.unpack(rows)}
	if split then
		local activity = {}
		for _, f in ipairs({{"all", "All"}, {"running", "Running"}, {"attention", "Attention"}, {"paused", "Paused"}}) do
			local on = (st.activity or "all") == f[1]
			activity[#activity + 1] = k.button{key = f[1], label = f[2], dense = true, pad = {4, p.narrow and 5 or 8}, intent = "quiet",
				fg = on and "text" or "text_secondary", weight = on and "medium" or nil, selected = on, on_press = ui.intent("activity", {id = f[1]})}
		end
		local sidebar = ui.column{key = "jobs", w = p.narrow and 272 or 324, gap = 10, pad = {12, 10}, bg = "bg_sidebar", role = "region", label = "Jobs",
			ui.row{key = "address", min_h = 40, gap = 6, align = "center", wrap = true, pad = p.clearance and {0, 0, 0, 32} or nil,
				k.button{key = "back", label = "←", intent = "quiet", pad = 4, fg = "text_secondary", on_press = deck.act("set_left_tab", {tab = "sessions", keep_layout = true}), ui.tooltip{key = "tip", p.back}},
				ui.icon{key = "glyph", name = "clock", fg = "warm"}, -- the Jobs area's colour (POLISH-V2.md Colour)
				ui.text{key = "title", "All jobs", role = "heading", size = "title", weight = "medium"},
				ui.text{key = "total", tostring(total), fg = "text_secondary", tabular = true},
				ui.spacer{key = "space", grow = 1}, sheet, view},
			ui.row{key = "find", gap = 6, align = "center", search,
				k.icon_button{key = "owners", label = "Filter by owner", icon = "sliders", selected = st.owners or scope ~= "all", on_press = ui.intent("owners")}},
			ui.row{key = "activity", gap = 2, wrap = true, role = "group", label = "Activity", table.unpack(activity)},
			(st.owners or scope ~= "all") and ui.row{key = "scope", gap = 2, wrap = true, role = "group", label = "Owner", table.unpack(filters)} or false,
			items, ui.separator{key = "line"},
			kill_switch(p, true)}
		return ui.row{key = "all_jobs", grow = 1, align = "stretch", sidebar, ui.separator{key = "divider"},
			ui.column{key = "panel", grow = 1, role = "region", label = "Job details",
				not p.web and ui.use("deckhand.job_sheet", {key = "inline"}) or false,
				details(p, st, selected, owner, empty)}}
	end
	local list = N(compact and ui.scroll or ui.column, {key = "jobs", gap = 12, pad = compact and 8 or {12, 20}, grow = 1, role = "region", label = "Jobs"},
		p.global and ui.row{key = "address", min_h = 40, gap = 8, align = "center", pad = p.clearance and {0, 0, 0, 32} or nil,
			ui.text{key = "title", "Jobs", size = "title", weight = "medium", w = "grow"},
			k.button{key = "back", label = "← Back", intent = "quiet", on_press = deck.act("set_left_tab", {tab = "sessions", keep_layout = true}), ui.tooltip{key = "tip", p.back}}},
		k.toolbar{key = "head", label = "Jobs", min_h = 40, gap = 4,
			ui.row{key = "hero", w = "100%", gap = 8, align = "center",
				ui.icon{key = "glyph", name = "clock", fg = "warm"},
				ui.text{key = "title", scope == "all" and "All jobs" or title, role = "heading", size = "heading", weight = "semibold", w = "grow", wrap = true}, sheet, view}, metrics},
		ui.scroll{key = "filters", axis = "x", min_h = 32, ui.tabs{key = "scope", label = "Scope", table.unpack(filters)}},
		k.toolbar{key = "search_bar", label = "Filter and manage jobs", search, kill_switch(p)}, empty, items)
	if compact then return ui.column{key = "page", grow = 1, list} end
	return list
end

return ui.component{
	id = "deckhand.jobs",
	slot = "workspace.jobs", -- deckhand.work's Jobs mode (Atlas › Jobs places it too)
	state = {schema = 1, defaults = {folded = {}, scope = "project", open = "", reassign = "", query = "", detail = "Overview", more = ""}, persist = {"scope"}, retain = {"query", "open", "detail", "filter", "folded", "report_job", "report_run"}},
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
		local win = v.window or {}
		local result = win.last_result or {}
		if (result.seq or 0) > last_seq then
			last_seq = result.seq
			if result.command == "job_runs" then runs_cache = result
			elseif result.command == "job_run_report" then report_cache = result
			elseif result.command == "job_follow_up" then followup_reply = result end
		end
		local window = local_window and st.left_tab == "all_jobs" and win or {}
		for _, w in ipairs(projects) do if w.id == project then label = w.label end end
		local ws, docks, machines = v.workspaces or {}, {}, {}
		for _, x in ipairs(ws.items or {}) do if x.kind == "dry_dock" then docks[x.id] = true end end
		for _, m in ipairs(ws.machines or {}) do machines[m.no] = m.name end
		return {
			host = ws.host or "This Mac", enabled = ws.machines_enabled == true or (ws.machines_enabled ~= false and #(ws.machines or {}) > 0),
			links = ws.machines or {}, remote = j.remote or {}, docks = docks, machines = machines, global = st.left_tab == "all_jobs", narrow = (v.client.width_class or "wide") ~= "wide", back = back,
			definition = window.job_detail, load_error = result.command == "job_form_load" and not result.ok and result.error,
			runs_data = runs_cache, report_data = report_cache, followup_reply = followup_reply,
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
			st.loading_job, st.more = a.id, ""
			local args = {job = a.id}
			if a.raw then args.raw = true end
			deck.actions.dispatch({kind = "native", action = "job_form_load", args = args})
		end,
		view_report = function(st, a)
			report_cache = {}
			st.report_job, st.report_run, st.more = a.job, a.run, ""
			st.detail = "Runs"
			deck.actions.dispatch(deck.act("job_run_report", {job = a.job, run = a.run}))
			deck.actions.dispatch(deck.act("job_mark_read", {job = a.job, run = a.run}))
		end,
		close_report = function(st)
			st.report_job, st.report_run = nil, nil
		end,
		view_job = function(st, a)
			st.view_seq, st.more = (st.view_seq or 0) + 1, ""
			st.view_job = "view:" .. a.id .. ":" .. st.view_seq
			deck.actions.dispatch(deck.act("job_runs", {job = a.id, limit = 30}))
		end,
		more = function(st, a) st.more = st.more ~= a.id and a.id or "" end,
		-- a ⋯ menu item: close the menu, then send its action
		pick = function(st, a)
			st.more = ""
			deck.actions.dispatch(a.action)
		end,
		scope = function(st, a) st.scope, st.open, st.reassign, st.report_job, st.report_run = a.scope, "", "", nil, nil end,
		clear = function(st) st.query, st.scope, st.filter, st.reassign, st.activity = "", "all", "all", "", "all" end,
		activity = function(st, a) st.activity, st.open, st.reassign, st.detail, st.report_job, st.report_run = a.id, "", "", "Overview", nil, nil end,
		owners = function(st) st.owners = not st.owners end,
		search = function(st, a) st.query = a.value or "" end,
		filter = function(st, a) st.filter, st.open, st.reassign, st.detail, st.report_job, st.report_run = a.scope, "", "", "Overview", nil, nil end,
		detail = function(st, a)
			st.detail = a.tab
			st.report_job, st.report_run = nil, nil
			if a.tab == "Runs" and (a.job or "") ~= "" then
				deck.actions.dispatch(deck.act("job_runs", {job = a.job, limit = 30}))
			end
		end,
		open = function(st, a)
			local next_open = a.pick and a.id or (st.open == a.id and "" or a.id)
			st.open = next_open
			st.detail, st.reassign, st.more, st.report_job, st.report_run = "Overview", "", "", nil, nil
			if not a.pick and next_open ~= "" then
				deck.actions.dispatch(deck.act("job_runs", {job = next_open, limit = 30}))
			end
		end,
		owner_filter = function(st, a) st.owner_query, st.owner_page = a.value, 1 end,
		owner_page = function(st, a) st.owner_page = a.page end,
		reassign = function(st, a)
			st.reassign, st.original_group, st.more = st.reassign == a.id and "" or a.id, a.group, ""
			st.owner_query, st.owner_page = "", 1
		end,
	},
}
