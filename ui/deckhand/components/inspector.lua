-- deckhand.inspector: the contextual Inspector (W09 D04; workspace.inspector). The same session-side
-- information in the desktop right column and, on a phone, the Study 03 pull-up Inspector
-- (collapsed: a dot and counts; peek: short summaries; expanded: every section). Sections, each
-- folding on its own: Needs you (pending confirmations as the protected native approval: Odin
-- draws and answers it, Lua never sees its token; waiting as a counted Next action),
-- Questions (an agent's action items: choices and a reply draft of their own, never the
-- terminal's), Todos, Crew (subagents: status, model, output and controls through the row's
-- own actions: panel.action, which asks to confirm where the row says so), Background shells,
-- other agent panels, Context (harness, model, project tools), Usage and notifications on
-- phones, and the inspector.sections slot (mod panels). An update re-renders it,
-- never takes focus. Reads deck.view.attention, .notifications, .agents, .status, .usage,
-- .tools, .tabs and .client.
local k = ui.kit
local SECTIONS = {questions = "Action items", todos = "Todos", crew = "Crew", shells = "Background shells",
	panels = "Panels", usage = "Usage", context = "Context", notices = "Notifications"}
local PANEL_SECTION = {subagents = "crew", crew = "crew", todos = "todos", todo = "todos", shells = "shells", background = "shells"}
local TONE = {accent = "accent", muted = "muted", dim = "muted", warning = "waiting", success = "done", error = "error"}

local function fold(st, id, kids, extra, request)
	local folded = st.folded[id] == true and not request
	return ui.column{key = "section:" .. id, w = "100%", gap = 4, pad = {4, 0, 0, 0}, role = "region",
		ui.row{key = "head", align = "center", gap = 4, min_h = 32,
			k.button{key = "fold", intent = "quiet", justify = "start", icon = folded and "chevron_right" or "chevron_down", label = SECTIONS[id],
				w = "grow", weight = "semibold", pad = 0, on_press = ui.intent("fold", {id = id, request = request})},
			extra or false,
		},
		(not folded) and ui.column{key = "body", w = "grow", gap = 8, pad = {0, 0, 8, 0}, table.unpack(kids)} or false,
		ui.separator{key = "line"},
	}
end

-- A key for id unique among its siblings: the id the first time, then id#2, id#3 (pi's
-- continuation rows repeat their head's id); #i (its place) without an id. '#' is never in an id.
local function unique_key(seen, id, i)
	if (id or "") == "" then return "#" .. tostring(i) end
	local n = (seen[id] or 0) + 1
	seen[id] = n
	return n == 1 and id or (id .. "#" .. tostring(n))
end

-- Match the panel's badge, not its color. Paused, Partial and Needs attention
-- also use warning ink but are not evidence of a wait.
local function crew_state(r)
	local badge = (r.badge or ""):lower()
	if badge == "running" or badge == "working" then return "working", "Working" end
	if badge == "waiting" or badge == "waiting for you" then return "waiting", "Waiting for you" end
	if badge == "waiting on supervisor" then return "waiting", r.badge end
	if badge == "done" then return "success", "Done" end
	if badge == "failed" then return "error", r.badge end
	return badge, (r.badge or ""):gsub("^%l", string.upper)
end

-- Crew is for monitoring and stopping runs. The parent session directs the work.
local CREW_ICON = {open = "eye", ["open-diff"] = "branch", ["toggle-group"] = "chevron_down",
	stop = "close", ["stop-run"] = "close", interrupt = "pause", kill = "close"}
local CREW_BG = {working = "selected", success = "dock_bg", waiting = "editor.find_match"}
local CREW_EDGE = {working = "running", success = "done", waiting = "waiting", error = "error"}
local function panel_row(a, panel, r, rkey, st, p, expanded, parent_stop)
	local acts, replies, seen = {}, {}, {}
	local allowed = p.panel_actions
	local sec = PANEL_SECTION[panel.id]
	local member = sec == "crew" and not r.head
	local brief = member and (not expanded or st.row == "")
	local indent = r.indent or 0
	local draft = false
	local rk = tostring(a.tab) .. ":" .. panel.id .. ":" .. rkey
	local menu_open = member and st.crew_menu == rk
	local has_menu = brief
	local details = ui.intent("drill", {section = sec, row = rk, session = a.session, active = p.active})
	if menu_open and brief then
		acts[1] = k.menu_item{key = "details", label = "View details", icon = "info", on_press = details}
	end
	for j, x in ipairs(r.actions or {}) do
		local key = unique_key(seen, x.id, j)
		local args = {tab_id = a.tab, panel = panel.id, row = r.id, action = x.id}
		if (x.prompt or "") ~= "" then
			if sec ~= "crew" then
				local id = rk .. ":" .. key
				args.text = st.drafts[id] or ""
				local filled = args.text:find("%S") ~= nil
				draft = draft or filled
				local ready = allowed and filled
				replies[#replies + 1] = ui.row{key = "reply:" .. key, align = "end", gap = 8,
					k.field{key = "draft", label = x.prompt, value = args.text, disabled = not allowed,
						on_change = allowed and ui.intent("draft", {id = id}) or nil},
					k.button{key = "send", label = x.label, disabled = not ready,
						on_press = ready and deck.act("panel.action", args) or nil}}
			end
		elseif sec ~= "crew" or (CREW_ICON[x.id] and not (parent_stop and x.id == "stop-run")) then
			has_menu = true
			local danger = x.id == "stop" or x.id == "stop-run" or x.id == "kill" or x.id == "interrupt"
			local action = {key = "act:" .. key, label = x.label .. (x.asks and "…" or ""), disabled = not allowed}
			if not member then
				action.intent = danger and "danger" or "secondary"
				action.on_press = allowed and deck.act("panel.action", args) or nil
				acts[#acts + 1] = k.button(action)
			elseif menu_open then
				action.icon = CREW_ICON[x.id]
				if x.id == "toggle-group" and x.label:match("^Expand") then action.icon = "chevron_right" end
				action.intent = danger and "danger" or nil
				action.on_press = allowed and ui.intent("crew_action", {act = deck.act("panel.action", args)}) or nil
				acts[#acts + 1] = k.menu_item(action)
			end
		end
	end
	local label = ((r.title or "") ~= "" and r.title) or r.text or ""
	if member and not label:find("%S") then label = "Worker" end
	if r.head then return ui.text{key = rkey, label, weight = "medium", tone = "secondary", wrap = true} end
	if panel.id == "background" and (r.tone == "dim" or r.tone == "muted") and #acts == 0 and #replies == 0 then
		return ui.text{key = rkey, label, tone = "muted", wrap = true, pad = {2, 4}}
	end
	local done = r.badge == "done" or r.tone == "success"
	local state_icon = done and "success" or r.badge == "running" and "working" or r.badge
	local icon = sec == "shells" and "file_shell" or k.status_icon(state_icon and state_icon ~= "" and state_icon or "idle")
	local elapsed = member and r.title ~= "" and ((r.text or ""):match("(%d+m%s*%d+s)") or (r.text or ""):match("(%d+s)%f[%W]"))
	local status = r.badge and r.badge:gsub("^%l", string.upper)
	local tone = TONE[r.tone]
	local inspect = (brief or (not expanded and sec == "shells" and indent == 0)) and label:find("%S")
	local state
	if member then state, status = crew_state(r) end
	local chips = {}
	for i, chip in ipairs(r.chips or {}) do chips[i] = ui.badge{key = "chip:" .. i, chip, tone = "muted"} end
	local body = ui.column{key = member and "card" or rkey, w = member and "grow" or nil, gap = brief and 2 or 4,
		pad = member and {4, 8, 8, 8} or {4, 4 + 8 * indent},
		bg = member and (CREW_BG[state] or "bg_elevated") or nil, radius = member and "radius.md" or nil,
		ui.row{key = "line", w = member and "100%" or nil, gap = 6, align = "center",
			not member and ui.icon{key = "icon", name = icon, tone = tone or "secondary"} or false,
			inspect and k.button{key = "inspect", label = label, intent = "quiet", pad = 0, grow = 1, justify = "start", clip = true,
				hide_label = member, dense = member, on_press = details,
				member and ui.text{key = "name", label, w = "grow", weight = "medium", clip = true, elide = "end"} or false}
				or ui.text{key = "text", label, weight = member and "medium" or nil, grow = 1, clip = brief, wrap = expanded and not brief, elide = (not expanded or brief) and "end" or nil},
			(r.badge or "") ~= "" and sec ~= "crew" and ui.badge{key = "badge", status, tone = tone or "secondary"} or false,
			member and has_menu and k.icon_button{key = "more", label = "Actions for " .. label,
				icon = "more", dense = true, selected = menu_open, on_press = ui.intent("crew_menu", {row = rk})} or false,
			menu_open and #acts > 0 and k.menu{key = "crew_actions", label = label, w = 218,
				on_toggle = ui.intent("crew_menu"), table.unpack(acts)} or false,
			inspect and sec == "shells" and ui.icon{key = "more", name = "chevron_right", tone = "muted"} or false,
		},
		member and (status ~= "" or elapsed) and ui.row{key = "state", align = "center", gap = 6, wrap = true,
			status ~= "" and k.status{key = "badge", state = state, label = status} or false,
			elapsed and ui.text{key = "elapsed", elapsed, tone = "muted"} or false} or false,
		expanded and not brief and r.text ~= label and ui.text{key = "detail", r.text, wrap = true, tone = "secondary"} or false,
		(draft or (r.subtitle or "") ~= "") and ui.text{key = "sub", (draft and "Draft · " or "") .. (r.subtitle or ""), tone = "secondary",
			w = brief and "100%" or nil, clip = brief, wrap = not brief, elide = brief and "end" or nil} or false,
		not brief and #chips > 0 and ui.row{key = "chips", wrap = true, gap = 4, table.unpack(chips)} or false,
		not member and #acts > 0 and k.toolbar{key = "acts", label = "Panel actions", table.unpack(acts)} or false,
		#replies > 0 and ui.column{key = "reply", gap = 4, table.unpack(replies)} or false,
	}
	if not member then return body end
	return ui.row{key = rkey, w = "100%", pad = {0, 0, 0, 12 * indent},
		ui.row{key = "edge", w = 3, h = "grow", bg = CREW_EDGE[state] or "border", radius = "radius.sm"}, body}
end

local function progress(key, done, total, color, width)
	return ui.row{key = key, w = width or "grow", h = 3, bg = "border", radius = "radius.sm",
		done > 0 and ui.row{key = "done", grow = done, h = 3, bg = color, radius = "radius.sm"} or false,
		done < total and ui.spacer{key = "remaining", h = 3, grow = total - done} or false}
end

local function gather(p, st)
	local s = {questions = {}, todos = {}, crew = {}, shells = {}, panels = {}}
	if p.offline then return s, {questions = 0, todo_all = 0, crew = 0} end
	local completed, crew_done = st.completed == p.session, 0
	local open_q, todo_done, todo_all, crew_n, waiting, running, shells = 0, 0, 0, 0, 0, 0, 0
	-- The active agent owns its panels, not the other tabs' outstanding questions.
	local active = p.agent
	for _, a in ipairs(p.agents) do
		for _, q in ipairs(a.action_items or {}) do
			if #s.questions == 0 then s.questions[1] = ui.use("deckhand.answer", {key = "answers"}) end
			if q.status == "open" then open_q = open_q + 1 end
		end
		for _, panel in ipairs((not active or a.tab == active.tab) and a.panels or {}) do
			local sec = PANEL_SECTION[panel.id] or "panels"
			local rows, seen = {}, {}
			local expanded = st.section == sec and st.session == p.session and st.active == p.active
			local show, group_stop = true, false
			for i, r in ipairs(panel.rows or {}) do
				local rkey = "row:" .. unique_key(seen, r.id, i)
				if not r.head and (r.indent or 0) == 0 then
					show = not expanded or st.row == "" or st.row == a.tab .. ":" .. panel.id .. ":" .. rkey
					if sec == "todos" then
						todo_all = todo_all + 1
						if r.tone == "success" or r.badge == "done" then
							todo_done = todo_done + 1
							show = completed
						end
					elseif sec == "crew" then
						-- Pi repeats the same whole-run action on every workflow step.
						group_stop = false
						for _, x in ipairs(r.actions or {}) do if x.id == "stop-run" then group_stop = true end end
						crew_n = crew_n + 1
						if crew_n > 3 and not expanded then show = false end
						local state = crew_state(r)
						if state == "waiting" then waiting = waiting + 1
						elseif state == "working" then running = running + 1
						elseif state == "success" then crew_done = crew_done + 1 end
					elseif sec == "shells" and not (panel.id == "background" and (r.tone == "dim" or r.tone == "muted")) then shells = shells + 1 end
				end
				local child = sec == "crew" and (r.indent or 0) > 0
				if show or (child and expanded and st.row == a.tab .. ":" .. panel.id .. ":" .. rkey) then
					rows[#rows + 1] = panel_row(a, panel, r, rkey, st, p, expanded, group_stop and child)
				end
			end
			s[sec][#s[sec] + 1] = ui.column{key = "panel:" .. a.tab .. ":" .. panel.id, w = sec == "crew" and "100%" or nil, gap = sec == "crew" and 6 or 2,
				sec == "panels" and ui.text{key = "title", panel.title ~= "" and panel.title or panel.id, weight = "medium"} or false,
				table.unpack(rows)}
		end
	end
	if crew_n > 3 and (st.section ~= "crew" or st.session ~= p.session or st.active ~= p.active) then
		s.crew[#s.crew + 1] = k.button{key = "view_all", intent = "quiet", label = "View all " .. crew_n .. (crew_done > 0 and " · " .. crew_done .. " done" or ""),
			on_press = ui.intent("drill", {section = "crew", session = p.session, active = p.active})}
	end
	if todo_all > 0 then table.insert(s.todos, 1, progress("progress", todo_done, todo_all, "done")) end
	if todo_done > 0 then
		s.todos[#s.todos + 1] = k.button{key = "completed", intent = "quiet", label = (completed and "Hide " or "Show ") .. todo_done .. " completed",
			on_press = ui.intent("completed", {session = p.session})}
	end
	return s, {questions = open_q, todo_done = todo_done, todo_all = todo_all, crew = crew_n, waiting = waiting, running = running, shells = shells}
end

-- Phone rows show the last snapshot. Only tapping a row opens Usage.
local USAGE_NOTES = {signed_out = "Signed out", no_limits = "No plan limits", error = "Read failed", unknown = "Not read yet"}
local function usage_rows(p)
	local rows = {}
	for i, u in ipairs(p.usage) do
		local bars, tip = {}, {}
		if (u.plan or "") ~= "" then tip[#tip + 1] = u.plan .. " plan" end
		for _, w in ipairs(u.bars or {}) do
			local main = (w.name or "") == ""
			local pct = w.passed and "reset" or w.known and (w.used .. "%") or "?"
			local text = (w.label or "limit") .. " " .. pct
			tip[#tip + 1] = (main and "" or w.name .. " ") .. text
			if main and #bars < 2 then
				local value = not w.passed and w.known and w.used
				local color = (u.stale or not value) and "text_secondary" or value >= 95 and "error" or value >= 80 and "waiting" or "running"
				bars[#bars + 1] = ui.row{key = "window:" .. (#bars + 1), grow = 1, gap = 4, align = "center",
					ui.text{key = "share", text .. (value and #u.bars == 1 and " used" or ""), fg = color},
					value and progress("meter", value, 100, color) or false}
			end
		end
		local note = USAGE_NOTES[u.status]
		local local_usage = u.month and (u.month.turns or 0) > 0
		if local_usage then note = string.format("30d · %d tokens", u.month.tokens) end
		if (u.credits or "") ~= "" then tip[#tip + 1] = "Credits: " .. u.credits end
		if u.source == "codex" then tip[#tip + 1] = "Codex app-server" end
		if u.via == "status_line" then tip[#tip + 1] = "Claude status line" end
		if u.via == "background" then tip[#tip + 1] = "Background check" end
		if (u.also_count or 0) > 0 then tip[#tip + 1] = (u.also_count + 1) .. " homes" end
		if u.failed then tip[#tip + 1] = "Read failed" end
		local status = u.reading and "Reading…" or u.limit_hit and "Limit reached" or u.failed and "Read failed" or note
		if not local_usage and (u.age or "") ~= "" then status = status and (status .. " · " .. u.age) or u.age end
		rows[#rows + 1] = k.button{key = "usage:" .. i, label = "Open Usage for " .. (u.label or u.source or "account"), hide_label = true, intent = "quiet", w = "grow", pad = 0,
			on_press = deck.act("set_focus", {widget = "usage"}),
			ui.column{key = "account", grow = 1, gap = 4,
				ui.row{key = "head", gap = 6,
					ui.text{key = "who", (u.label or "") ~= "" and u.label or u.source, grow = 1, clip = true, tone = u.stale and "muted" or nil},
					status and ui.text{key = "status", status, tone = (u.limit_hit or u.failed) and "error" or "muted"} or false},
				#bars > 0 and ui.row{key = "windows", gap = 8, table.unpack(bars)} or false},
			#tip > 0 and ui.tooltip{key = "tip", table.concat(tip, " · ")} or false}
	end
	return rows
end

local function enabled(p)
	return p.tools_on .. (p.tools_on == 1 and " tool" or " tools") .. " enabled for this project"
end

local function activity(a)
	if a.status == "exited" then return "stopped" end
	if a.waiting then return "waiting" end
	return a.state == "done" and "success" or a.state
end

local function context_rows(p)
	local rows = {}
	for _, a in ipairs(p.agents) do
		local name = a.harness .. ((a.model or "") ~= "" and (" · " .. a.model) or "")
		rows[#rows + 1] = k.toolbar{key = "agent:" .. a.tab, label = name,
			ui.text{key = "name", name, wrap = true}, k.status{key = "state", state = activity(a)}}
	end
	if p.project ~= "" then
		rows[#rows + 1] = k.key_value{key = "tools", label = p.project, value = enabled(p), stacked = true}
	end
	return rows
end

local function natives(p)
	local kids = {}
	for _, c in ipairs(p.confirmations) do
		kids[#kids + 1] = ui.native{key = "confirm:" .. c.id, kind = "approval", ref = "confirmation:" .. c.id, label = c.summary}
	end
	if p.mode == "sessions" and p.session ~= 0 and p.waiting > 0 then
		kids[#kids + 1] = k.button{key = "attention", label = "Needs you · " .. p.waiting, icon = k.status_icon("waiting"),
			w = "grow", justify = "start", on_press = deck.act("next_needing_you"), ui.tooltip{key = "tip", "Next session that needs you"}}
	end
	return kids
end

local function notices(p)
	local kids = {}
	for i, n in ipairs(p.items) do
		if i > 20 then break end
		local destination = (n.tab or 0) ~= 0 and deck.act("focus_tab", {tab_id = n.tab})
			or (n.session or 0) ~= 0 and deck.act("focus_session", {session = n.session}) or nil
		local detail = ((n.kind or "Notification"):gsub("^job_", ""):gsub("_", " "):gsub("^%l", string.upper))
		if (n.place or "") ~= "" then detail = n.place .. " · " .. detail end
		kids[#kids + 1] = ui.tree_item{key = "notice:" .. n.id, label = (n.title or "") ~= "" and n.title or detail,
			desc = detail, icon = (n.job or "") ~= "" and "clock" or "bell", pad = {6, 5},
			weight = not n.read and "medium" or nil, tone = n.read and "muted" or "accent",
			on_press = n.read and destination or not n.read and ui.intent("visit", {id = n.id, destination = destination}) or nil}
	end
	return kids
end

-- Keep the destination outside the scrolling sections: Context also works while
-- drilled into a worker, without moving the keyboard or scrolling another draft.
local PROCESS = {running = "Running", exited = "Stopped", not_started = "Not started"}
local function header(p, compact)
	local a, tab, title = p.agent, p.tab, p.title
	local session = p.mode == "sessions" and p.session ~= 0
	local name = tab and (tab.title or "") or ""
	if session then
		if a then
			title = a.harness .. ((a.model or "") ~= "" and (" · " .. a.model) or "")
			if name ~= "" and name:lower() ~= a.harness:lower() then title = name .. " · " .. title end
		elseif tab and tab.kind == "shell" then
			title = name ~= "" and ("Shell · " .. name) or "Shell"
		else
			title = name ~= "" and name or "Session details"
		end
	end
	local status = a and a.status or tab and tab.status
	local process = PROCESS[status] or "Unknown"
	local fill = p.mode == "atlas" and "atlas_bg" or (p.dock and "dock_bg" or nil)
	local fg = p.mode == "atlas" and "atlas_accent" or (p.dock and "dock_accent" or nil)
	return ui.column{key = "header", min_h = 48, pad = {8, 12}, gap = 4, bg = fill,
		ui.row{key = "address", w = "grow", gap = 4, align = "center",
			ui.text{key = "title", title, fg = fg, weight = "semibold", grow = 1, elide = "end"},
			not compact and not p.sheet and k.icon_button{key = "hide_inspector", label = "Hide Inspector", icon = "sidebar_right", on_press = deck.act("set_layout", {right_open = false})} or false},
		p.offline and k.status{key = "offline", state = "offline", label = "Offline · " .. p.offline} or session and ui.row{key = "subtitle", gap = 8, align = "center", wrap = true,
			a and k.status{key = "activity", state = activity(a)} or ui.text{key = "scope", "Session panels", tone = "secondary"},
			(a or tab and tab.kind == "shell") and ui.text{key = "process", "Process: " .. process, tone = "secondary"} or false} or false,
	}
end

local function job_details(p, compact)
	local k, j = ui.kit, p.job
	if not j then return k.feedback{key = "none", kind = "empty", label = "No jobs yet"} end
	local args = {job = j.id}
	local stopped = (j.last_status or ""):match("^stopped") or j.last_status == "failed" and j.last_headline == "stopped by the user"
	local status = j.running and "Running" or (stopped and "Stopped") or ({needs_you = "Needs you", ok = "Passed"})[j.last_status]
		or ((j.last_status or "") ~= "" and j.last_status) or (not j.paused and (j.enabled and "Ready" or "Disabled"))
	return ui.column{key = "job_details", w = "100%", pad = {16, 0}, gap = 12,
		ui.text{key = "host", p.host, tone = "secondary", wrap = true},
		ui.row{key = "head", gap = 8, align = "center", wrap = true,
			k.title{key = "name", label = j.name},
			status and k.status{key = "state", label = status, state = ({Running = "working", ["Needs you"] = "waiting", Passed = "success", Stopped = "stopped", Ready = "ready", Disabled = "idle", quiet = "idle", unchanged = "idle"})[status] or "error"} or false,
			j.paused and k.status{key = "paused", label = "Paused", state = "idle", icon = "pause"} or false},
		k.toolbar{key = "actions", label = "Run actions",
			j.running and k.button{key = "stop", label = "Stop run", icon = "stop", intent = "danger", on_press = deck.act("job_stop", args)}
				or k.button{key = "run", label = "Run now", icon = "play", intent = "primary", disabled = p.paused, on_press = deck.act("job_run_now", args)},
			p.paused and ui.text{key = "global", "All jobs are paused", tone = "secondary", wrap = true} or false},
		k.card{key = "summary", w = "grow",
			k.key_value{key = "schedule", label = "Schedule", value = j.schedule or "Manual", stacked = true},
			j.paused and k.button{key = "resume", label = "Resume job", icon = "play", on_press = deck.act("jobs_resume", args)}
				or k.button{key = "pause", label = "Pause job", icon = "pause", on_press = deck.act("jobs_pause", args)},
			j.running and ui.text{key = "help", "Pausing prevents future starts, including later steps of this run; it does not interrupt a step in progress.", tone = "secondary", wrap = true} or false,
			k.key_value{key = "owner", label = "Belongs to", stacked = true, value = j.owner_kind == "other" and "Standalone" or j.owner or "Standalone"},
			k.key_value{key = "folder", label = "Runs in", stacked = true, value = (j.folder or "") ~= "" and j.folder or "Default folder"}},
		k.toolbar{key = "manage", label = "Manage job",
			compact and ui.text{key = "edit_hint", "Edit jobs at your Mac · " .. p.host, tone = "secondary", wrap = true} or
				p.web and k.button{key = "edit_form", label = "View job…", intent = "quiet", on_press = ui.intent("view_job", {id = j.id})} or
				k.button{key = "edit_form", label = "Edit job…", intent = "quiet", on_press = {kind = "native", action = "job_form_load", args = args}},
			not compact and k.button{key = "edit", label = p.web and "Open note" or "Edit note", on_press = deck.act("job_open", {job = j.id, what = "note"})} or false,
			k.button{key = "delete", label = "Delete job…", intent = "danger", disabled = j.running, on_press = deck.act("job_delete", args)}},
		j.running and ui.text{key = "delete_help", "Stop the run before deleting this job.", tone = "secondary", wrap = true} or false,
		(j.prompt or "") ~= "" and ui.text{key = "prompt", j.prompt, wrap = true, tone = "secondary"} or false,
		(j.last_headline or "") ~= "" and ui.text{key = "last", j.last_headline, wrap = true} or false,
		(j.last_run or "") ~= "" and not compact and k.button{key = "report", label = "Last report →", intent = "quiet", on_press = deck.act("job_open", {job = j.id, what = "report"})} or false,
	}
end

local function workspace_details(p)
	local rows = {}
	if p.dock then
		rows[1] = ui.text{key = "name", "Dry Dock · " .. p.dock.name, weight = "semibold", fg = "dock_accent", wrap = true}
		for _, r in ipairs(p.dock.resources or {}) do
			rows[#rows + 1] = k.card{key = "folder:" .. r.alias, w = "grow",
				ui.row{key = "head", align = "center", gap = 5,
					ui.text{key = "alias", r.alias .. "/", weight = "semibold", grow = 1, clip = true},
					ui.badge{key = "method", r.method, fg = "dock_accent", bg = "dock_sel"}},
				(r.source or "") ~= "" and ui.text{key = "source", r.source, wrap = true, tone = "secondary"} or false,
				r.live_write and ui.text{key = "warning", r.live_write_warning or "Changes affect the original.", tone = "waiting", wrap = true} or false}
		end
		rows[#rows + 1] = k.button{key = "tools", label = enabled(p), intent = "quiet", on_press = deck.act("set_left_tab", {tab = "tools", keep_layout = true})}
	elseif p.mode == "files" then
		local d = p.doc
		local changes = d and d.kind == "changes"
		local name = changes and (p.change and p.change.path or "Select a changed file") or
			d and ((d.name or d.title) .. (d.dirty and " · Modified" or "")) or "No file selected"
		rows[1] = ui.text{key = "project", p.project, tone = "secondary", elide = "middle"}
		rows[2] = k.card{key = "document", w = "grow",
			ui.text{key = "name", name, weight = "medium", elide = "middle"},
			ui.text{key = "counts", #p.docs .. " open · " .. p.dirty .. " unsaved", tone = "secondary", wrap = true}}
		-- The editor's Outline owns code navigation. Markdown has no Outline toggle.
		if not d or d.kind ~= "markdown" or #p.symbols == 0 then return ui.column{key = "details", pad = {12, 0}, gap = 8, table.unpack(rows)} end
		rows[3] = k.section{key = "outline", label = "Outline"}
		for i, sym in ipairs(p.symbols) do
			-- Up to 2,000 symbols: keep each row to one IR node.
			rows[#rows + 1] = k.button{key = "symbol:" .. i, icon = "file_code", intent = "quiet", justify = "start", w = "grow", clip = true,
				label = sym.name .. "  ·  " .. sym.line .. (sym.kind and "  ·  " .. sym.kind or ""),
				pad = {4, 4, 4, 4 + 8 * math.min(4, sym.depth or 0)}, on_press = deck.act("goto", {tab_id = p.active, line = sym.line})}
		end
	else
		rows[1] = ui.text{key = "project", p.project, weight = "semibold"}
		rows[2] = ui.text{key = "count", enabled(p), tone = "secondary", wrap = true}
		for i, tool in ipairs(p.tools) do
			if tool.here and tool.here.on then
				rows[#rows + 1] = ui.row{key = "tool:" .. i, gap = 6, pad = {6, 0},
					ui.text{key = "name", tool.name or tool.id, grow = 1, clip = true},
					ui.text{key = "scope", tool.here.source or "", tone = "muted"}}
			end
		end
	end
	return ui.column{key = "details", pad = {12, 0}, gap = 8, table.unpack(rows)}
end

local function sections(p, st, s, counts, compact)
	if p.offline then
		local a = p.agent
		local status = a and a.status or p.tab and p.tab.status
		return {k.card{key = "last", w = "grow",
			k.section{key = "title", label = "Last reported"},
			a and k.status{key = "activity", state = activity(a)} or false,
			k.key_value{key = "process", label = "Process", value = PROCESS[status]},
			ui.text{key = "reason", "Reconnect to see current activity and use session controls.", tone = "secondary", wrap = true}}}
	end
	if p.mode == "jobs" then
		return {job_details(p, compact), st.view_job and ui.use("deckhand.job_sheet", {key = st.view_job}) or false}
	end
	if p.mode == "files" or p.mode == "tools" then return {workspace_details(p)} end
	local request = p.answer and p.answer ~= st.seen_answer and p.answer
	if not request and st.section ~= "" and st.session == p.session and st.active == p.active and s[st.section] then
		return {ui.column{key = "drill", gap = 8, pad = {10, 0},
			k.button{key = "back", label = "Back", icon = "chevron_left", intent = "quiet", on_press = ui.intent("drill", {})},
			ui.text{key = "title", SECTIONS[st.section], weight = "semibold"},
			table.unpack(s[st.section])}}
	end
	local kids = {}
	if p.mode == "atlas" then
		local h = p.atlas.status or {}
		local pending = h.pending_proposals or p.atlas.pending or 0
		kids[1] = ui.column{key = "atlas_health", pad = 12, gap = 10, bg = "atlas_bg", border = "atlas_line", radius = "radius.md",
			ui.row{key = "status", gap = 6,
				ui.text{key = "title", "Atlas", fg = "atlas_accent", weight = "semibold", grow = 1}},
			ui.row{key = "model", gap = 6, align = "center",
				ui.button{key = "picker", label = "Model", icon = "chevron_down", h = 28, pad = {0, 6}, fg = "atlas_accent", bg = "atlas_sel",
					on_press = p.web and deck.act("agent_model_picker", {}) or {kind = "native", action = "agent_model", args = {}},
					ui.tooltip{key = "tip", "Change the model: pi's model selector ⌃L"}},
				ui.text{key = "name", (h.model or "") ~= "" and h.model or "Default", w = "grow", clip = true, tone = "muted"}},
			ui.button{key = "inbox", label = pending .. (pending == 1 and " proposal in Inbox →" or " proposals in Inbox →"), fg = "atlas_accent",
				on_press = p.web and deck.act("set_home", {open = true}) or {kind = "native", action = "atlas_tab_inbox", args = {}}}}
	end
	local function add(id, list, extra)
		if #list > 0 then kids[#kids + 1] = fold(st, id, list, extra, id == "questions" and request or nil) end
	end
	local crew = {}
	if counts.running > 0 then crew[#crew + 1] = counts.running .. " working" end
	if counts.waiting > 0 then crew[#crew + 1] = counts.waiting .. " waiting" end
	add("questions", s.questions, ui.text{key = "questions", counts.questions .. " open", tone = "muted", fg = counts.questions > 0 and "question" or nil})
	add("todos", s.todos, ui.text{key = "todo", counts.todo_done .. "/" .. counts.todo_all, tone = "muted"})
	add("crew", s.crew, ui.text{key = "crew", #crew > 0 and table.concat(crew, " · ") or tostring(counts.crew), tone = "secondary",
		fg = counts.waiting > 0 and counts.running == 0 and "waiting" or nil})
	add("shells", s.shells, ui.text{key = "shells", tostring(counts.shells), tone = "muted"})
	add("panels", s.panels)
	if p.dock then kids[#kids + 1] = workspace_details(p) end
	if compact then
		add("usage", usage_rows(p))
		add("context", context_rows(p))
		add("notices", notices(p))
	end
	return kids
end

local answer_request
local function pick(v)
	local a, ag, st = v.attention or {}, v.agents or {}, v.desk or v.status or {}
	local phone = v.client.profile == "compact"
	local n, us = phone and v.notifications or {}, phone and v.usage or {}
	local web = not v.client.caps.local_window
	local cur = st.current_session or 0
	-- A menu deep link can show Atlas over an unrelated project session.
	-- Never put that project's running agent or questions under Atlas status.
	local mode = st.left_tab or "sessions"
	if mode == "sessions" and (st.atlas_focus or st.focus_widget == "atlas") and not st.home_open then
		cur = (v.sessions or {}).home or 0
	end
	local agents = {}
	for _, x in ipairs(ag.items or {}) do if x.session == cur then agents[#agents + 1] = x end end
	local tl = (phone or mode == "files" or mode == "tools") and v.tools or {}
	local project, on = "", 0
	if type(tl.project) == "table" then
		project = tl.project.label or ""
		for _, t in ipairs((tl.catalog or {}).items or {}) do if t.here and t.here.on then on = on + 1 end end
	end
	local cur_project = st.session_project or 0
	if mode == "sessions" and (st.home_open or st.atlas_focus or st.focus_widget == "atlas") then mode, project = "atlas", "Atlas" end
	local files = mode == "files" and v.files or {}
	local jobs = mode == "jobs" and v.jobs or {}
	local dock, doc, job, host, tab, agent, change, offline
	if mode == "sessions" and (st.machine or 0) ~= 0 then
		for _, m in ipairs((v.workspaces or {}).machines or {}) do
			if m.no == st.machine and m.status == "offline" then offline = m.name; break end
		end
	end
	if mode == "sessions" or mode == "files" then
		for _, t in ipairs((v.tabs or {}).items or {}) do
			if t.id == st.active_tab and t.session == cur then tab = t; break end
		end
		if mode == "sessions" then
			for _, x in ipairs(agents) do if x.tab == st.active_tab then agent = x; break end end
		end
	end
	local docs, dirty = {}, 0
	host = "This Mac"
	if mode == "tools" or (mode == "sessions" and cur ~= 0 and cur_project ~= 0) then
		local ws = v.workspaces or {}
		if project == "" then
			for _, x in ipairs(ws.items or {}) do if x.id == cur_project then project = x.label or "" end end
		end
		if mode == "sessions" then
			for _, d in ipairs(ws.docks or {}) do if d.project == cur_project then dock = d; break end end
		end
	elseif mode == "files" then
		for _, d in ipairs((v.docs or {}).items or {}) do
			if d.session == cur and d.tab == st.active_tab and d.kind == "changes" then
				doc = d
				for _, f in ipairs((files.changes or {}).files or {}) do if f.selected then change = f; break end end
			elseif d.session == cur and d.kind ~= "changes" then
				docs[#docs + 1] = d
				if d.dirty then dirty = dirty + 1 end
				if d.tab == st.active_tab then doc = d end
			end
		end
	elseif mode == "jobs" then
		for _, j in ipairs(jobs.items or {}) do
			if not job or (j.last_status == "needs_you" and job.last_status ~= "needs_you") then job = j end
			if j.running then job = j; break end
		end
		if job and (job.machine or 0) ~= 0 then host = "Machine " .. job.machine end
	end
	local titles = {jobs = "Job details", atlas = "Atlas status", files = "Document", tools = "Workspace details"}
	if doc and doc.kind == "changes" then titles.files = "Changes" end
	local r = (v.window or {}).request or {}
	answer_request = r.id == "answer_action_item" and r.target == cur and (((v.window or {}).boot or "") .. ":" .. r.serial) or nil
	return {answer = answer_request, sheet = (v.client.width_class or "wide") ~= "wide", offline = offline, agent = agent, tab = tab, change = change, mode = mode, title = titles[mode] or "Inspector", session = cur, active = st.active_tab, dock = dock, doc = doc, docs = docs, dirty = dirty, job = job, host = host, paused = jobs.paused,
		symbols = files.outline_symbols or {}, atlas = mode == "atlas" and v.atlas or {}, tools = (tl.catalog or {}).items or {},
		confirmations = a.confirmations or {}, waiting = a.waiting or 0, items = n.items or {},
		panel_actions = (st.allowed or {})["panel.action"] == true,
		agents = agents, usage = us.items or {}, project = project, tools_on = on, web = web}
end

return ui.component{
	id = "deckhand.inspector",
	slot = "workspace.inspector",
	state = {schema = 1, defaults = {folded = {}, drafts = {}, section = "", row = "", session = 0, size = "collapsed"}, persist = {"seen_answer"}, retain = {"drafts", "folded"}},
	select = pick,
	render = function(p, st, ctx)
		local s, counts = gather(p, st)
		local kids = natives(p)
		for _, k in ipairs(sections(p, st, s, counts)) do kids[#kids + 1] = k end
		kids[#kids + 1] = ui.slot("inspector.sections", {key = "mods"})
		return ui.column{key = "inspector", grow = 1, role = "complementary",
			header(p), ui.separator{key = "header_line"},
			ui.scroll{key = "sections", w = "grow", grow = 1, pad = {0, 12}, table.unpack(kids)},
		}
	end,
	-- Study 03's pull-up Inspector: collapsed, peek, expanded (only the user opens it)
	compact = function(p, st, ctx)
		local s, counts = gather(p, st)
		local total = #p.confirmations + p.waiting
		local bar = ui.row{key = "inspector_bar", align = "center", gap = 6, pad = 6,
			ui.badge{key = "unread", total > 0 and (total .. " need you") or "Inspector", tone = "accent", live = "polite"},
			counts.todo_all > 0 and ui.badge{key = "todo", counts.todo_done .. "/" .. counts.todo_all, tone = "secondary"} or false,
			counts.crew > 0 and ui.badge{key = "crew", counts.crew .. " crew", tone = "secondary"} or false,
			counts.questions > 0 and ui.badge{key = "questions", counts.questions .. (counts.questions == 1 and " question" or " questions"), fg = "question"} or false,
			ui.spacer{key = "gap", grow = 1},
			st.size ~= "collapsed" and ui.button{key = "collapse_sheet", label = "Collapse", on_press = ui.intent("size", {size = "collapsed"})} or false,
			st.size ~= "expanded" and ui.button{key = "expand", label = st.size == "collapsed" and "Peek" or "Expand",
				on_press = ui.intent("size", {size = st.size == "collapsed" and "peek" or "expanded"})} or false,
		}
		if st.size == "collapsed" then return ui.column{key = "inspector", role = "complementary", bar} end
		local kids = natives(p)
		if st.size == "peek" then
			kids[#kids + 1] = ui.text{key = "peek", (counts.questions > 0 and (counts.questions .. " questions · ") or "") ..
				(#s.crew > 0 and (counts.crew .. " crew · ") or "") .. (#s.shells > 0 and (counts.shells .. " background shells") or "no background shells"), tone = "muted"}
		else
			if p.mode == "sessions" then kids[#kids + 1] = header(p, true) end
			for _, k in ipairs(sections(p, st, s, counts, true)) do kids[#kids + 1] = k end
			kids[#kids + 1] = ui.slot("inspector.sections", {key = "mods"})
		end
		return ui.column{key = "inspector", gap = 6, role = "complementary", bar,
			ui.scroll{key = "sections", gap = 8, h = st.size == "peek" and 160 or 420, table.unpack(kids)},
		}
	end,
	intents = {
		visit = function(_, a)
			deck.actions.dispatch(deck.act("notifications_mark_read", {id = a.id}))
			if a.destination then deck.actions.dispatch(a.destination) end
		end,
		view_job = function(st, a)
			st.view_seq = (st.view_seq or 0) + 1
			st.view_job = "view:" .. a.id .. ":" .. st.view_seq
			deck.actions.dispatch(deck.act("job_runs", {job = a.id, limit = 30}))
		end,
		completed = function(st, a) st.completed = st.completed ~= a.session and a.session or nil end,
		crew_menu = function(st, a) st.crew_menu = a.row end,
		crew_action = function(st, a)
			st.crew_menu = nil
			deck.actions.dispatch(a.act)
		end,
		fold = function(st, a)
			st.crew_menu = nil
			if a.request then st.seen_answer, st.section = a.request, "" end
			st.folded[a.id] = a.request ~= nil or not st.folded[a.id]
		end,
		draft = function(st, a) st.drafts[a.id] = a.value or "" end,
		drill = function(st, a)
			st.crew_menu = nil
			st.seen_answer, st.active = answer_request, a.active
			st.section, st.row, st.session = a.section or "", a.row or "", a.session or 0
		end,
		size = function(st, a) if a.size == "collapsed" or a.size == "peek" or a.size == "expanded" then st.size = a.size end end,
	},
}
