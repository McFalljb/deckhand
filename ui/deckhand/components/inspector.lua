-- deckhand.inspector: the contextual Inspector (W09 D04; workspace.inspector). The same session-side
-- information in the desktop right column and, on a phone, the Study 03 pull-up Inspector
-- (collapsed: a dot and counts; peek: short summaries; expanded: every section). Sections, each
-- folding on its own: Needs you (pending confirmations as the protected native approval: Odin
-- draws and answers it, Lua never sees its token; waiting as the native attention mark),
-- Questions (an agent's action items: choices and a reply draft of their own, never the
-- terminal's), Todos, Crew (subagents: status, model, reply, pause and stop, through the row's
-- own actions: panel.action, which asks to confirm where the row says so), Background shells,
-- other agent panels, Usage (per harness and account), Context (harness, model, project tools),
-- the notifications, and the inspector.sections slot (mod panels). An update re-renders it,
-- never takes focus. Reads deck.view.attention, .notifications, .agents, .status, .usage,
-- .tools and .client (a browser: answering and a row's actions are at the Mac); never .sessions.
local SECTIONS = {questions = "Action items", todos = "Todos", crew = "Crew", shells = "Background shells",
	panels = "Panels", usage = "Usage", context = "Context", notices = "Notifications"}
local PANEL_SECTION = {subagents = "crew", crew = "crew", todos = "todos", todo = "todos", shells = "shells", background = "shells"}
local TONE = {accent = "accent", muted = "muted", dim = "muted", warning = "waiting", success = "done", error = "error"}

local function fold(st, id, kids, extra)
	local folded = st.folded[id] == true
	return ui.column{key = "section:" .. id, gap = 6, pad = {5, 0, 0, 0}, role = "region",
		ui.row{key = "head", align = "center", gap = 6, h = 32,
			ui.button{key = "fold", icon = folded and "chevron_right" or "chevron_down", label = SECTIONS[id],
				w = "grow", weight = "semibold", pad = {0, 2}, on_press = ui.intent("fold", {id = id})},
			extra or false,
		},
		(not folded) and ui.column{key = "body", gap = 5, pad = {0, 2, 6, 2}, table.unpack(kids)} or false,
		ui.separator{key = "line"},
	}
end

-- Answering (action_item_answer) and a row's actions (panel.action) are the local user's, at this
-- Mac (who = .User_Here): a browser or a hub sees them off, with why.
local AT_MAC = "At your Mac"

-- One agent's action item: its choices and a reply draft of its own (keyed by tab and item: two
-- agents' items with one id never share a draft). Single choice answers with one press; multi
-- choice picks options (ui.state) and Submit sends them all.
local function question(a, q, st, web)
	local k = tostring(a.tab) .. ":" .. tostring(q.id)
	local draft = st.drafts[k] or ""
	local multi = q.mode == "multi"
	local picked = st.picked[k] or {}
	local off = web or q.status ~= "open"
	local opts, sel = {}, {}
	for i, o in ipairs(q.options or {}) do
		if multi then
			if picked[tostring(i)] then sel[#sel + 1] = i - 1 end
			opts[#opts + 1] = ui.toggle{key = "opt:" .. i, label = o.label, desc = o.description, on = picked[tostring(i)] == true,
				disabled = off, on_toggle = (not off) and ui.intent("pick", {id = k, i = i}) or nil}
		else
			opts[#opts + 1] = ui.button{key = "opt:" .. i, label = o.label, desc = o.description,
				disabled = q.mode == "open" or off,
				on_press = (not off) and deck.act("action_item_answer", {tab_id = a.tab, item_id = q.id, selected = {i - 1}, rev = q.rev}) or nil}
		end
	end
	local texted = q.free_text or q.mode == "open"
	local send
	if multi then
		local ready = not off and (#sel > 0 or draft ~= "")
		send = ui.button{key = "send", label = "Submit", disabled = not ready,
			on_press = ready and deck.act("action_item_answer", {tab_id = a.tab, item_id = q.id, selected = #sel > 0 and sel or nil, text = draft ~= "" and draft or nil, rev = q.rev}) or nil}
	elseif texted then
		local ready = not web and draft ~= ""
		send = ui.button{key = "send", label = "Answer →", h = 25, fg = "warm", bg = "rail", border = "warm", disabled = not ready,
			on_press = ready and deck.act("action_item_answer", {tab_id = a.tab, item_id = q.id, text = draft, rev = q.rev}) or nil}
	end
	return ui.column{key = "q:" .. a.tab .. ":" .. q.id, gap = 6, pad = 10, bg = "pop", border = "warm", radius = "radius.md",
		ui.text{key = "title", q.title, weight = "medium", wrap = true},
		(q.context or "") ~= "" and ui.markdown{key = "context", src = q.context} or false,
		#opts > 0 and ui.row{key = "options", gap = 4, wrap = true, table.unpack(opts)} or false,
		texted and ui.field{key = "draft", value = draft, placeholder = "Reply to this question", disabled = web,
			on_change = (not web) and ui.intent("draft", {id = k}) or nil} or false,
		send or false,
		web and ui.text{key = "at_mac", AT_MAC, tone = "muted"} or false,
		q.status ~= "open" and ui.text{key = "pending", "Answered: the agent has not taken it yet", tone = "muted"} or false,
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

-- A panel row: its text, badge and its own actions (Crew: reply, pause, stop). i: its place in
-- the panel (the key of a row without an id: plain rows, heads, "+N more"); seen: the panel's
-- row ids so far (a continuation row repeats its head's id).
local function panel_row(a, panel, r, i, seen, st, web)
	local rkey = "row:" .. unique_key(seen, r.id, i)
	local acts, seen = {}, {}
	local reply
	for j, x in ipairs(r.actions or {}) do
		if (x.prompt or "") ~= "" then
			reply = x
		else
			acts[#acts + 1] = ui.button{key = "act:" .. unique_key(seen, x.id, j), label = x.label .. (x.asks and "…" or ""),
				disabled = web, on_press = (not web) and deck.act("panel.action", {tab_id = a.tab, panel = panel.id, row = r.id, action = x.id}) or nil}
		end
	end
	local rk = tostring(a.tab) .. ":" .. panel.id .. ":" .. rkey
	local draft = st.drafts[rk] or ""
	local label = (r.title ~= "" and r.title) or r.text
	if r.head then return ui.text{key = rkey, label, weight = "semibold", fg = "muted"} end
	local ready = not web and draft ~= ""
	local sec = PANEL_SECTION[panel.id]
	local done = r.badge == "done" or r.tone == "success"
	local icon = sec == "shells" and "file_shell" or (done and "check" or "mark_idle")
	local elapsed = sec == "crew" and r.title ~= "" and (r.text or ""):match("(%d+m%s*%d+s)")
		or (sec == "crew" and r.title ~= "" and (r.text or ""):match("(%d+s)%f[%W]"))
	local status = ({waiting = "Reply needed", running = "Running", working = "Running"})[r.badge] or r.badge
	local tone = r.badge == "waiting" and "waiting" or (status == "Running" and "accent" or TONE[r.tone])
	return ui.column{key = rkey, gap = 3, pad = {sec == "todos" and 3 or 6, 4 + 8 * (r.indent or 0)},
		ui.row{key = "line", gap = 6, align = "center",
			ui.icon{key = "icon", name = icon, tone = tone or (sec == "shells" and "done" or "muted")},
			ui.text{key = "text", label, weight = sec == "crew" and "medium" or nil, clip = true},
			(r.badge or "") ~= "" and sec ~= "crew" and ui.badge{key = "badge", status, tone = tone or "secondary"} or false,
			elapsed and ui.text{key = "elapsed", elapsed, tone = "muted"} or false,
		},
		(r.subtitle or "") ~= "" and ui.text{key = "sub", r.subtitle, tone = "muted", clip = true, pad = {0, 0, 0, 22}} or false,
		sec == "crew" and (status or "") ~= "" and ui.text{key = "badge", status, tone = tone or "secondary", pad = {0, 0, 0, 22}} or false,
		#acts > 0 and ui.row{key = "acts", gap = 4, wrap = true, table.unpack(acts)} or false,
		reply and ui.row{key = "reply", gap = 4,
			ui.field{key = "draft", value = draft, placeholder = reply.prompt, grow = 1, disabled = web,
				on_change = (not web) and ui.intent("draft", {id = rk}) or nil},
			ui.button{key = "send", label = reply.label, disabled = not ready,
				on_press = ready and deck.act("panel.action", {tab_id = a.tab, panel = panel.id, row = r.id, action = reply.id, text = draft}) or nil},
		} or false,
		(web and (#acts > 0 or reply)) and ui.text{key = "at_mac", AT_MAC, tone = "muted"} or false,
	}
end

local function gather(p, st)
	local s = {questions = {}, todos = {}, crew = {}, shells = {}, panels = {}}
	local open_q, todo_done, todo_all, crew_n, waiting, running, shells = 0, 0, 0, 0, 0, 0, 0
	for _, a in ipairs(p.agents) do
		for _, q in ipairs(a.action_items or {}) do
			s.questions[#s.questions + 1] = question(a, q, st, p.web)
			if q.status == "open" then open_q = open_q + 1 end
		end
		for _, panel in ipairs(a.panels or {}) do
			local sec = PANEL_SECTION[panel.id] or "panels"
			local rows, seen = {}, {}
			for i, r in ipairs(panel.rows or {}) do
				rows[#rows + 1] = panel_row(a, panel, r, i, seen, st, p.web)
				if not r.head then
					if sec == "todos" then
						todo_all = todo_all + 1
						if r.tone == "success" or r.badge == "done" then todo_done = todo_done + 1 end
					elseif sec == "crew" then
						crew_n = crew_n + 1
						if r.tone == "warning" or r.badge == "waiting" then waiting = waiting + 1
						elseif r.badge == "running" or r.badge == "working" then running = running + 1 end
					elseif sec == "shells" then shells = shells + 1 end
				end
			end
			s[sec][#s[sec] + 1] = ui.column{key = "panel:" .. a.tab .. ":" .. panel.id, gap = 2,
				sec == "panels" and ui.text{key = "title", panel.title ~= "" and panel.title or panel.id, weight = "medium"} or false,
				table.unpack(rows)}
		end
	end
	if todo_all > 0 then
		table.insert(s.todos, 1, ui.row{key = "progress", h = 3, bg = "line", radius = "radius.sm",
			todo_done > 0 and ui.spacer{key = "done", w = math.floor(100 * todo_done / todo_all) .. "%", h = 3, bg = "green", radius = "radius.sm"} or false})
	end
	return s, {questions = open_q, todo_done = todo_done, todo_all = todo_all, crew = crew_n, waiting = waiting, running = running, shells = shells}
end

local function usage_rows(p)
	local rows = {}
	for i, u in ipairs(p.usage) do
		local bar = (u.bars or {})[1]
		local used = (bar and bar.known) and (bar.used .. "% used") or (u.status ~= "" and u.status or "not read")
		rows[#rows + 1] = ui.row{key = "usage:" .. i, gap = 6,
			ui.text{key = "who", u.label ~= "" and u.label or u.source, grow = 1, clip = true},
			ui.badge{key = "used", u.limit_hit and "limit reached" or used, tone = u.limit_hit and "error" or "secondary"},
		}
	end
	return rows
end

local function context_rows(p)
	local rows = {}
	for _, a in ipairs(p.agents) do
		rows[#rows + 1] = ui.text{key = "agent:" .. a.tab, a.harness .. ((a.model or "") ~= "" and (" · " .. a.model) or "") .. " · " .. (a.state == "unknown" and a.status or a.state), clip = true}
	end
	if p.project ~= "" then
		rows[#rows + 1] = ui.text{key = "tools", p.project .. " · " .. p.tools_on .. " tools on here", tone = "muted"}
	end
	if #rows == 0 then rows[1] = ui.text{key = "none", "No agent in this session", tone = "muted"} end
	return rows
end

local function natives(p)
	local kids = {}
	for _, c in ipairs(p.confirmations) do
		kids[#kids + 1] = ui.native{key = "confirm:" .. c.id, kind = "approval", ref = "confirmation:" .. c.id, label = c.summary}
	end
	if p.waiting > 0 then
		kids[#kids + 1] = ui.native{key = "attention", kind = "attention", ref = "attention:waiting", label = p.waiting .. " waiting for you"}
	end
	return kids
end

local function notices(p)
	local kids = {}
	for i, n in ipairs(p.items) do
		if i > 20 then break end
		local destination = (n.tab or 0) ~= 0 and deck.act("focus_tab", {tab_id = n.tab})
			or ((n.session or 0) ~= 0 and deck.act("focus_session", {session = n.session}) or deck.act("notifications_mark_read", {id = n.id}))
		local detail = ((n.kind or "Notification"):gsub("^job_", ""):gsub("_", " "):gsub("^%l", string.upper))
		if (n.place or "") ~= "" then detail = n.place .. " · " .. detail end
		kids[#kids + 1] = ui.tree_item{key = "notice:" .. n.id, label = (n.title or "") ~= "" and n.title or detail,
			desc = detail, icon = (n.job or "") ~= "" and "clock" or "bell", pad = {6, 5},
			weight = not n.read and "medium" or nil, tone = n.read and "muted" or "accent", on_press = destination}
	end
	return kids
end

local function header(p)
	local a = p.agents[1]
	local sub = p.project ~= "" and p.project or "This Mac"
	if a then
		local status = a.waiting and "Needs you" or ({working = "Working", error = "Error", idle = "Ready", done = "Finished"})[a.state] or a.status
		sub = sub .. " · " .. a.harness .. (status and (" · " .. status) or "")
	end
	local n = p.unread + #p.confirmations + p.waiting
	return ui.row{key = "header", h = 46, pad = {6, 14}, gap = 6,
		ui.column{key = "address", w = "grow", gap = 1,
			ui.text{key = "title", "Inspector", weight = "semibold"},
			ui.text{key = "subtitle", sub, tone = "muted", clip = true},
		},
		n > 0 and ui.badge{key = "unread", tostring(n), tone = "waiting", live = "polite"} or false,
		ui.button{key = "settings", icon = "sliders", tone = "muted", pad = {0, 4}, on_press = deck.act("set_focus", {widget = "settings"})},
		ui.button{key = "hide_inspector", icon = "sidebar_right", tone = "muted", pad = {0, 4}, on_press = deck.act("set_layout", {right_open = false})},
	}
end

local function sections(p, st, s, counts, compact)
	local kids = {}
	local function add(id, list, extra)
		if #list > 0 then kids[#kids + 1] = fold(st, id, list, extra) end
	end
	local crew = {}
	if counts.waiting > 0 then crew[#crew + 1] = counts.waiting .. " waiting" end
	if counts.running > 0 then crew[#crew + 1] = counts.running .. " running" end
	add("questions", s.questions, ui.text{key = "questions", counts.questions .. " open", tone = "waiting"})
	add("todos", s.todos, ui.text{key = "todo", counts.todo_done .. "/" .. counts.todo_all, tone = "done"})
	add("crew", s.crew, ui.text{key = "crew", #crew > 0 and table.concat(crew, " · ") or tostring(counts.crew), tone = counts.waiting > 0 and "waiting" or "accent"})
	add("shells", s.shells, ui.text{key = "shells", tostring(counts.shells), tone = "muted"})
	add("panels", s.panels)
	if compact then add("usage", usage_rows(p)) end
	add("context", context_rows(p))
	add("notices", notices(p))
	return kids
end

local function usage(p)
	local rows = usage_rows(p)
	return ui.column{key = "section:usage", pad = {10, 14}, gap = 6,
		ui.row{key = "heading", gap = 4,
			ui.text{key = "title", "Usage", weight = "semibold"},
			ui.text{key = "where", "· This Mac", tone = "muted"},
			ui.spacer{key = "gap", grow = 1},
			ui.button{key = "details", label = "Details ↗", h = 24, tone = "accent", on_press = deck.act("set_focus", {widget = "usage"})},
		},
		#rows > 0 and ui.scroll{key = "summary", h = math.min(#rows, 3) * 23, gap = 4, table.unpack(rows)}
			or ui.text{key = "none", "No usage reported", tone = "muted"},
	}
end

local function pick(v)
	local a, n, ag, st, us, tl = v.attention or {}, v.notifications or {}, v.agents or {}, v.status or {}, v.usage or {}, v.tools or {}
	local web = (v.client or {}).platform == "web"
	local cur = st.current_session or 0
	local agents = {}
	for _, x in ipairs(ag.items or {}) do if x.session == cur then agents[#agents + 1] = x end end
	local project, on = "", 0
	if type(tl.project) == "table" then
		project = tl.project.label or ""
		for _, t in ipairs((tl.catalog or {}).items or {}) do if t.here and t.here.on then on = on + 1 end end
	end
	if project == "" then
		for _, x in ipairs((v.workspaces or {}).items or {}) do if x.id == st.session_project then project = x.label or "" end end
	end
	return {confirmations = a.confirmations or {}, waiting = a.waiting or 0, unread = n.unread or 0, items = n.items or {},
		agents = agents, usage = us.items or {}, project = project, tools_on = on, web = web}
end

return ui.component{
	id = "deckhand.inspector",
	slot = "workspace.inspector",
	state = {schema = 1, defaults = {folded = {}, drafts = {}, picked = {}, size = "collapsed"}},
	select = pick,
	render = function(p, st, ctx)
		local s, counts = gather(p, st)
		local kids = natives(p)
		for _, k in ipairs(sections(p, st, s, counts)) do kids[#kids + 1] = k end
		kids[#kids + 1] = ui.slot("inspector.sections", {key = "mods"})
		return ui.column{key = "inspector", grow = 1, role = "complementary",
			header(p), ui.separator{key = "header_line"},
			ui.scroll{key = "sections", grow = 1, pad = {0, 14}, table.unpack(kids)},
			ui.separator{key = "usage_line"}, usage(p),
		}
	end,
	-- Study 03's pull-up Inspector: collapsed, peek, expanded (only the user opens it)
	compact = function(p, st, ctx)
		local s, counts = gather(p, st)
		local total = p.unread + #p.confirmations + p.waiting
		local bar = ui.row{key = "inspector_bar", align = "center", gap = 6, pad = 6,
			ui.badge{key = "unread", total > 0 and (total .. " need you") or "0 need you", tone = "accent", live = "polite"},
			counts.todo_all > 0 and ui.badge{key = "todo", counts.todo_done .. "/" .. counts.todo_all, tone = "secondary"} or false,
			counts.crew > 0 and ui.badge{key = "crew", counts.crew .. " crew", tone = "secondary"} or false,
			counts.questions > 0 and ui.badge{key = "questions", counts.questions .. " questions", tone = "waiting"} or false,
			ui.spacer{key = "gap", grow = 1},
			st.size ~= "collapsed" and ui.button{key = "collapse_sheet", label = "Collapse", on_press = ui.intent("size", {size = "collapsed"})} or false,
			st.size ~= "expanded" and ui.button{key = "expand", label = st.size == "collapsed" and "Peek" or "Expand",
				on_press = ui.intent("size", {size = st.size == "collapsed" and "peek" or "expanded"})} or false,
		}
		if st.size == "collapsed" then return ui.column{key = "inspector", role = "complementary", bar} end
		local kids = natives(p)
		if st.size == "peek" then
			kids[#kids + 1] = ui.text{key = "peek", (#s.questions > 0 and (#s.questions .. " questions · ") or "") ..
				(#s.crew > 0 and (counts.crew .. " crew · ") or "") .. (#s.shells > 0 and "background shells running" or "no background shells"), tone = "muted"}
		else
			for _, k in ipairs(sections(p, st, s, counts, true)) do kids[#kids + 1] = k end
			kids[#kids + 1] = ui.slot("inspector.sections", {key = "mods"})
		end
		return ui.column{key = "inspector", gap = 6, role = "complementary", bar,
			ui.scroll{key = "sections", gap = 8, h = st.size == "peek" and 160 or 420, table.unpack(kids)},
		}
	end,
	intents = {
		fold = function(st, a) st.folded[a.id] = not st.folded[a.id] end,
		draft = function(st, a) st.drafts[a.id] = a.value or "" end,
		pick = function(st, a)
			local m = st.picked[a.id] or {}
			local i = tostring(a.i)
			m[i] = (not m[i]) or nil
			st.picked[a.id] = m
		end,
		size = function(st, a) if a.size == "collapsed" or a.size == "peek" or a.size == "expanded" then st.size = a.size end end,
	},
}
