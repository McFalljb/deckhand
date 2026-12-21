-- deckhand.inspector: the contextual Inspector (W09 D04; workspace.inspector). The same session-side
-- information in the desktop right column and, on a phone, the Study 03 pull-up Inspector
-- (collapsed: a dot and counts; peek: short summaries; expanded: every section). Sections, each
-- folding on its own: Needs you (pending confirmations as the protected native approval: Odin
-- draws and answers it, Lua never sees its token; waiting as a counted Next action),
-- Questions (an agent's action items: choices and a reply draft of their own, never the
-- terminal's), Todos, Crew (subagent cards: status, model, thinking, context; a card's details
-- and controls through the row's own actions: panel.action, which asks to confirm where the row
-- says so), Background shells (each command; its details), other agent panels, Context (harness, model, project tools), Usage and notifications on
-- phones, and the inspector.sections slot (mod panels). An update re-renders it,
-- never takes focus. Reads deck.view.attention, .notifications, .agents, .status, .usage,
-- .tools, .tabs and .client.
local k = ui.kit
local SECTIONS = {questions = "Action items", todos = "Todos", crew = "Crew", shells = "Background shells",
	panels = "Panels", usage = "Usage", context = "Context", notices = "Notifications", outline = "Outline"}
local PANEL_SECTION = {subagents = "crew", crew = "crew", todos = "todos", todo = "todos", shells = "shells", background = "shells"}
-- Harness brand colours (POLISH-V2.md Colour). pi's and Claude's logos keep their own colours.
local BRAND = {pi = "running", claude = "warm", codex = "green", agy = "question", copilot = "purple"}
local HARNESS_NAMES = {pi = "pi", claude = "Claude Code", codex = "Codex", agy = "Antigravity", copilot = "Copilot"}
local TONE = {accent = "accent", muted = "muted", dim = "muted", warning = "waiting", success = "done", error = "error"}
local inspector_job_report = {}

-- A section: a quiet label (it folds) and its rows. Space separates sections, not boxes or rules.
local function fold(st, id, kids, extra, request)
	local folded = st.folded[id] == true and not request
	return ui.column{key = "section:" .. id, w = "100%", gap = 4, pad = {8, 0, folded and 0 or 8, 0}, role = "region",
		ui.row{key = "head", align = "center", gap = 4, min_h = 28,
			k.button{key = "fold", intent = "quiet", justify = "start", label = SECTIONS[id], hide_label = true, dense = true,
				w = "grow", pad = {0, 4}, gap = 6, fg = "text_secondary", on_press = ui.intent("fold", {id = id, request = request}),
				ui.icon{key = "glyph", name = folded and "chevron_right" or "chevron_down"},
				ui.text{key = "label", SECTIONS[id], size = "caption", weight = "medium", w = "grow"}},
			extra or false,
		},
		(not folded) and ui.column{key = "body", w = "grow", gap = 8, table.unpack(kids)} or false,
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

-- A run's time as its panel writes it: pi "45s", "12m05s"; Claude "1m 05s", "1h 02m".
local function took(text)
	text = text or ""
	return text:match("%d+h%s*%d+m") or text:match("%d+m%s*%d+s") or text:match("%f[%w]%d+s%f[%W]")
end

local function trim(s) return ((s or ""):gsub("^%s+", ""):gsub("%s+$", "")) end

-- Context use: "84k/200k" (pi's chip) or "12k tok"; k and M suffixes.
local function tokens(s)
	local n, unit = (s or ""):match("^(%d+%.?%d*)([kM]?)$")
	n = tonumber(n)
	return n and n * (unit == "k" and 1e3 or unit == "M" and 1e6 or 1)
end
-- A token count as the chips write it: 950, 12k, 1.2M.
local function count(n)
	if n >= 1e6 then return (string.format("%.1f", n / 1e6):gsub("%.0$", "")) .. "M" end
	if n >= 1e3 then return string.format("%d", math.floor(n / 1e3 + 0.5)) .. "k" end
	return tostring(math.floor(n))
end
local THINKING = {off = true, minimal = true, low = true, medium = true, high = true, xhigh = true, max = true}

-- What a Crew card's chips say. A panel sends its chips as labels in its own order (pi: model,
-- thinking, context, current tool, nested; Claude Code: model, current tool or tool count,
-- todos), so each is read by its shape. The current tool is the one the row's text also ends
-- with ("● reviewer 2m14s · read — task"); the first chip that is nothing else is the model.
local function crew_facts(r)
	local f, chips = {other = {}}, {}
	local tool = trim(((r.text or ""):gsub(" — .*$", "")):match("·([^·]+)$"))
	for i, c in ipairs(r.chips or {}) do
		c = trim(type(c) == "table" and c.label or tostring(c))
		local used, limit = c:match("^(%d[%d%.]*[kM]?)%s*/%s*(%d[%d%.]*[kM]?)$")
		if c == "" then
		elseif THINKING[c:lower()] and not f.thinking then f.thinking = c
		elseif used and (tokens(limit) or 0) > 0 then
			f.used, f.limit, f.ratio = used, limit, math.min(1, tokens(used) / tokens(limit))
		elseif c:match("^%d[%d%.]*[kM]? tok$") then f.used = c:match("^(%S+)")
		elseif c:match("^%+%d+ nested$") then f.nested = c:sub(2)
		elseif c:match("^%d+ active$") or c:match("^%d+ steps?$") then f.steps = c
		elseif c:match("^%d+ tools?$") then f.tools = c
		elseif c:match("^Todos %d+/%d+$") then f.todos = c:sub(7)
		elseif c == tool then f.tool = c
		elseif i == 1 then f.model = c
		else f.other[#f.other + 1] = c end
	end
	-- A row's details (docs/PROTOCOL.md §5) say it exactly where its chips don't: Claude Code
	-- sends its context and thinking only there.
	if not f.used and (r.context_tokens or 0) > 0 then
		f.used = count(r.context_tokens)
		if (r.context_limit or 0) > 0 then f.limit, f.ratio = count(r.context_limit), math.min(1, r.context_tokens / r.context_limit) end
	end
	if not f.thinking and (r.thinking or "") ~= "" then f.thinking = r.thinking end
	return f
end

-- "on" from Claude Code (it reports thinking, not a level).
local function thinking_text(t) return t:lower() == "on" and "thinking" or t .. " thinking" end

-- Context fill: amber from 80%, red from 95% (the Usage meters' thresholds).
local function fill_color(ratio, calm)
	return ratio >= 0.95 and "error" or ratio >= 0.8 and "waiting" or calm
end

local function progress(key, done, total, color, width)
	return ui.row{key = key, w = width or "grow", h = 3, bg = "border", radius = "radius.sm",
		done > 0 and ui.row{key = "done", grow = done, h = 3, bg = color, radius = "radius.sm"} or false,
		done < total and ui.spacer{key = "remaining", h = 3, grow = total - done} or false}
end

local function crew_label(r)
	local label = ((r.title or "") ~= "" and r.title) or r.text or ""
	return label:find("%S") and label or "Worker"
end

-- Crew is for monitoring and stopping runs. The parent session directs the work.
local CREW_ICON = {open = "eye", ["open-diff"] = "branch", ["toggle-group"] = "chevron_down",
	stop = "close", ["stop-run"] = "close", interrupt = "pause", kill = "close"}
local DANGER = {stop = true, ["stop-run"] = true, kill = true, interrupt = true}

-- A row's own actions (panel.action, which asks to confirm where the row says so): Crew's menu
-- items ("menu"), buttons that also close the details ("dialog") or buttons in the row
-- ("inline"), and reply fields. Crew shows only its CREW_ICON actions and never a prompt; a
-- workflow step leaves the whole-run Stop to its workflow (parent_stop).
local function row_actions(a, panel, r, rk, st, p, crew, parent_stop, mode)
	local acts, replies, seen, draft = {}, {}, {}, false
	local allowed = p.panel_actions
	for j, x in ipairs(r.actions or {}) do
		local key = unique_key(seen, x.id, j)
		local args = {tab_id = a.tab, panel = panel.id, row = r.id, action = x.id}
		if (x.prompt or "") ~= "" then
			if not crew then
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
		elseif not crew or (CREW_ICON[x.id] and not (parent_stop and x.id == "stop-run")) then
			local run = allowed and deck.act("panel.action", args) or nil
			local action = {key = "act:" .. key, label = x.label .. (x.asks and "…" or ""), disabled = not allowed}
			if mode == "menu" then
				action.icon = CREW_ICON[x.id]
				if x.id == "toggle-group" and x.label:match("^Expand") then action.icon = "chevron_right" end
				action.intent = DANGER[x.id] and "danger" or nil
				action.on_press = run and ui.intent("crew_action", {act = run}) or nil
				acts[#acts + 1] = k.menu_item(action)
			else
				action.intent = DANGER[x.id] and "danger" or "secondary"
				action.on_press = run and mode == "dialog" and ui.intent("crew_action", {act = run}) or run
				acts[#acts + 1] = k.button(action)
			end
		end
	end
	return acts, replies, draft
end

-- Todos, other agent panels and rows Crew and Background shells can't read: the row's text,
-- badge and subtitle, its actions as buttons and its replies.
local function panel_row(a, panel, r, rkey, st, p, sec)
	local rk = tostring(a.tab) .. ":" .. panel.id .. ":" .. rkey
	local acts, replies, draft = row_actions(a, panel, r, rk, st, p, false, false, "inline")
	local label = ((r.title or "") ~= "" and r.title) or r.text or ""
	if r.head then return ui.text{key = rkey, label, weight = "medium", tone = "secondary", wrap = true} end
	if panel.id == "background" and (r.tone == "dim" or r.tone == "muted") and #acts == 0 and #replies == 0 then
		return ui.text{key = rkey, label, tone = "muted", wrap = true, pad = {2, 4}}
	end
	local done = r.badge == "done" or r.tone == "success"
	local state_icon = done and "success" or r.badge == "running" and "working" or r.badge
	local icon = sec == "shells" and "file_shell" or k.status_icon(state_icon and state_icon ~= "" and state_icon or "idle")
	local tone = TONE[r.tone]
	return ui.column{key = rkey, gap = 4, pad = {4, 4 + 8 * (r.indent or 0)},
		ui.row{key = "line", gap = 6, align = "center",
			ui.icon{key = "icon", name = icon, tone = tone or "secondary"},
			ui.text{key = "text", label, grow = 1, elide = "end"},
			(r.badge or "") ~= "" and ui.badge{key = "badge", (r.badge:gsub("^%l", string.upper)), tone = tone or "secondary"} or false},
		(draft or (r.subtitle or "") ~= "") and ui.text{key = "sub", (draft and "Draft · " or "") .. (r.subtitle or ""), tone = "secondary", wrap = true} or false,
		#acts > 0 and k.toolbar{key = "acts", label = "Panel actions", table.unpack(acts)} or false,
		#replies > 0 and ui.column{key = "reply", gap = 4, table.unpack(replies)} or false,
	}
end

-- A Crew card: the agent's name and time, its status beside model, thinking and context use, its
-- task, and a thin context bar. Choosing it opens the details; ⋯ has its controls.
local function crew_card(e, st, p)
	local a, r = e.a, e.r
	local label, f = crew_label(r), crew_facts(r)
	local state, status = crew_state(r)
	local menu_open = st.crew_menu == e.rk
	local acts = row_actions(a, e.panel, r, e.rk, st, p, true, e.parent_stop, "menu")
	local meta, parts = {}, {f.model, f.thinking and thinking_text(f.thinking), f.steps, f.nested and f.nested .. " nested", f.tools,
		f.todos and "todos " .. f.todos, f.used and not f.ratio and f.used .. " tokens", r.cost}
	for i = 1, 8 do if parts[i] and parts[i] ~= "" then meta[#meta + 1] = parts[i] end end
	local pct = f.ratio and math.max(1, math.floor(f.ratio * 100 + 0.5))
	-- A long status ("Waiting on supervisor") keeps its own line: the model and thinking go below.
	local meta_text = ui.text{key = "meta", table.concat(meta, " · "), size = "caption", fg = "text_secondary", w = "grow", elide = "end"}
	local elapsed = took(r.text)
	local indent = r.indent or 0
	return ui.row{key = e.rkey, w = "100%", gap = 2, align = "start", pad = {0, 0, 0, 12 * indent},
		indent > 0 and ui.row{key = "edge", w = 2, h = "grow", bg = "border", radius = "radius.sm"} or false,
		k.button{key = "inspect", label = "Details for " .. label, hide_label = true, intent = "quiet", w = "grow", justify = "start",
			pad = {6, 8}, gap = 0, on_press = ui.intent("detail", {row = e.rk, session = p.session}),
			ui.column{key = "card", w = "grow", gap = 3,
				ui.row{key = "line", w = "grow", gap = 6, align = "center",
					ui.icon{key = "harness", name = k.session_icon(a), fg = BRAND[a.harness]},
					ui.text{key = "name", label, weight = "medium", grow = 1, elide = "end"},
					elapsed and ui.text{key = "elapsed", elapsed, size = "caption", fg = "text_secondary", tabular = true} or false},
				ui.row{key = "state", w = "grow", gap = 6, align = "center",
					status ~= "" and k.status{key = "badge", state = state, label = status} or false,
					#meta > 0 and #status <= 12 and meta_text or false},
				#meta > 0 and #status > 12 and meta_text or false,
				(r.subtitle or "") ~= "" and ui.text{key = "sub", r.subtitle, size = "caption", fg = "text_secondary", w = "grow", elide = "end"} or false,
				pct and ui.row{key = "context", w = "grow", gap = 8, align = "center",
					progress("bar", pct, 100, fill_color(f.ratio, "running")),
					ui.text{key = "used", f.used .. " / " .. f.limit, size = "caption", fg = fill_color(f.ratio, "text_secondary"), tabular = true}} or false}},
		#acts > 0 and k.icon_button{key = "more", label = "Actions for " .. label, icon = "more", dense = true, selected = menu_open,
			on_press = ui.intent("crew_menu", {row = e.rk})} or false,
		menu_open and #acts > 0 and k.menu{key = "crew_actions", label = label, w = 218,
			on_toggle = ui.intent("crew_menu"), table.unpack(acts)} or false,
	}
end

-- A background shell: pi sends "<id> <status>" and then the command on a row with the same id;
-- Claude Code sends "● bash · <command or description>" (✓ once it ended) without an id.
local SHELL_FG = {working = "running", warn = "waiting", success = "done", error = "error"}
-- Claude Code's mark: a running task (●) or one that ended (✓).
local function claude_mark(text) return text:match("^(●) ") or text:match("^(✓) ") end
local function shell_facts(e)
	local r, text = e.r, e.r.text or ""
	if (r.id or "") == "" then
		local mark = claude_mark(text)
		local rest = mark and text:sub(#mark + 2) or text
		local kind, command = rest:match("^(.-) · (.*)$")
		local running = mark == "●"
		return {command = command or rest, kind = kind, state = running and "working" or "success", status = running and "Running" or "Done"}
	end
	local command = e.lines[1] and trim(e.lines[1]) or ((r.title or "") ~= "" and r.title or text)
	local status = #e.lines > 0 and trim(text:sub(1, #r.id + 1) == r.id .. " " and text:sub(#r.id + 2) or text) or ""
	local state = r.tone == "warning" and "warn" or r.tone == "error" and "error" or r.tone == "success" and "success"
		or (status:match("^wakes in") and "timer") or ((r.tone == "accent" or status ~= "") and "working") or nil
	local f = {command = command, id = r.id, state = state, notes = {}}
	for i = 2, #e.lines do f.notes[#f.notes + 1] = trim(e.lines[i]) end
	if (r.badge or "") ~= "" then
		f.status = r.badge:gsub("^%l", string.upper)
	elseif state == "working" then
		f.runtime = status:match("^%d+m%d+s") or status:match("^%d+s")
		f.watch = status:match("· (watching .*)$")
		f.status = "Running"
	elseif status ~= "" then
		f.status = status:gsub("^%l", string.upper)
	end
	return f
end

local function shell_row(e, p)
	local f = shell_facts(e)
	local line = {}
	for _, x in ipairs({"status", "runtime", "watch"}) do if f[x] then line[#line + 1] = f[x] end end
	return ui.row{key = e.rkey, w = "100%",
		k.button{key = "inspect", label = "Details for " .. f.command, hide_label = true, intent = "quiet", w = "grow", justify = "start",
			pad = {4, 8}, gap = 0, on_press = ui.intent("detail", {row = e.rk, session = p.session}),
			ui.column{key = "entry", w = "grow", gap = 2,
				ui.row{key = "line", w = "grow", gap = 6, align = "center",
					ui.icon{key = "icon", name = "file_shell", fg = SHELL_FG[f.state] or "text_secondary"},
					ui.text{key = "command", f.command, code = true, grow = 1, elide = "middle"}},
				#line > 0 and ui.text{key = "status", table.concat(line, " · "), size = "caption", w = "grow", elide = "end",
					fg = f.state == "warn" and "waiting" or "text_secondary", pad = {0, 0, 0, 22}} or false}}}
end

local function gather(p, st)
	local s = {questions = {}, todos = {}, crew = {}, shells = {}, panels = {}}
	local details = {}
	if p.offline then return s, {questions = 0, todo_all = 0, crew = 0}, details end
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
			local show, group_stop, parents, entry = true, false, {}, nil
			for i, r in ipairs(panel.rows or {}) do
				local rkey = "row:" .. unique_key(seen, r.id, i)
				local rk = a.tab .. ":" .. panel.id .. ":" .. rkey
				local indent = r.indent or 0
				if sec == "crew" then
					-- A card has an id or a status; a line without either belongs to the card above it
					-- (Claude Code's subagent todos: its details) or the panel ("+N more").
					if r.head then -- the section's own heading counts them
					elseif (r.id or "") == "" and (r.badge or "") == "" then
						local owner = parents[indent - 1] or parents[0]
						if indent > 0 and owner then owner.notes[#owner.notes + 1] = trim(r.text)
						elseif show then rows[#rows + 1] = ui.text{key = rkey, r.text or "", size = "caption", fg = "text_secondary", pad = {2, 8}} end
					else
						if indent == 0 then
							-- Pi repeats the same whole-run action on every workflow step.
							group_stop = false
							for _, x in ipairs(r.actions or {}) do if x.id == "stop-run" then group_stop = true end end
							crew_n = crew_n + 1
							show = expanded or crew_n <= 3
							local state = crew_state(r)
							if state == "waiting" then waiting = waiting + 1
							elseif state == "working" then running = running + 1
							elseif state == "success" then crew_done = crew_done + 1 end
						end
						local e = {a = a, panel = panel, r = r, rkey = rkey, rk = rk, notes = {}, steps = {}, parent_stop = group_stop and indent > 0}
						local owner = indent > 0 and (parents[indent - 1] or parents[0])
						if owner then owner.steps[#owner.steps + 1] = e end
						parents[indent] = e
						for d = indent + 1, 2 do parents[d] = nil end
						details[rk] = e
						if show then rows[#rows + 1] = crew_card(e, st, p) end
					end
				elseif sec == "shells" then
					-- pi's command row repeats its shell's id: one entry with the rows after its head
					if entry and not r.head and (r.id or "") ~= "" and r.id == entry.r.id then
						entry.lines[#entry.lines + 1] = r.text or ""
					else
						entry = not r.head and ((r.id or "") ~= "" or claude_mark(r.text or "")) and
							{a = a, panel = panel, r = r, rkey = rkey, rk = rk, lines = {}} or nil
						if entry then
							details[rk] = entry
							rows[#rows + 1] = entry
							shells = shells + 1
						else
							rows[#rows + 1] = panel_row(a, panel, r, rkey, st, p, sec)
							if not r.head and indent == 0 and r.tone ~= "dim" and r.tone ~= "muted" then shells = shells + 1 end
						end
					end
				else
					if not r.head and indent == 0 and sec == "todos" then
						show = true
						todo_all = todo_all + 1
						if r.tone == "success" or r.badge == "done" then
							todo_done = todo_done + 1
							show = completed
						end
					end
					if show then rows[#rows + 1] = panel_row(a, panel, r, rkey, st, p, sec) end
				end
			end
			for i, x in ipairs(rows) do if x.lines then rows[i] = shell_row(x, p) end end
			s[sec][#s[sec] + 1] = ui.column{key = "panel:" .. a.tab .. ":" .. panel.id, w = (sec == "crew" or sec == "shells") and "100%" or nil,
				gap = sec == "crew" and 6 or 2,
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
	return s, {questions = open_q, todo_done = todo_done, todo_all = todo_all, crew = crew_n, waiting = waiting, running = running, shells = shells}, details
end

-- Everything a Crew card or a background shell row knows, and the same controls as its menu
-- or row. Esc, × and Close put it away; a row that left its panel says so.
local function details_dialog(p, st, details, compact)
	if not st.detail or st.detail_session ~= p.session then return false end
	local e = details[st.detail]
	local close = ui.intent("detail", {})
	local done = k.button{key = "close", label = "Close", intent = "quiet", on_press = close}
	local w = compact and "grow" or 520
	if not e then
		return k.dialog{key = "detail_gone", label = "No longer listed", w = compact and "grow" or 400, on_toggle = close,
			ui.text{key = "why", "It finished or left its panel.", fg = "text_secondary", wrap = true},
			footer = k.toolbar{key = "actions", label = "Details", done}}
	end
	local facts = {}
	local function fact(key, label, value)
		if value and value ~= "" then facts[#facts + 1] = k.key_value{key = key, label = label, value = value} end
	end
	local function heading(key, label) return ui.text{key = key, label, size = "caption", weight = "medium", fg = "text_secondary"} end
	-- The whole text, wrapped, never cut: the dialog's body scrolls when it is long.
	local function block(key, label, text, code)
		if (text or "") == "" then return false end
		return ui.column{key = key, w = "grow", gap = 4, heading("label", label),
			ui.column{key = "box", w = "grow", bg = code and "bg_field" or nil, radius = code and "radius.md" or nil, pad = code and {8, 10} or nil,
				ui.text{key = "text", text, code = code, wrap = true, size = code and "caption" or nil}}}
	end
	-- Its default action (panel.action "default": pi's output log or transcript), unless one of
	-- its own actions already opens it.
	local function open_output(acts, r, label)
		if not r.clickable then return end
		for _, x in ipairs(r.actions or {}) do if x.id == "open" then return end end
		local run = p.panel_actions and deck.act("panel.action", {tab_id = e.a.tab, panel = e.panel.id, row = r.id, action = "default"}) or nil
		table.insert(acts, 1, k.button{key = "act:default", label = label, intent = "secondary", disabled = not run,
			on_press = run and ui.intent("crew_action", {act = run}) or nil})
	end
	local function tokens_text(r)
		local t = {}
		if (r.tokens_in or 0) > 0 then t[#t + 1] = count(r.tokens_in) .. " in" end
		if (r.tokens_out or 0) > 0 then t[#t + 1] = count(r.tokens_out) .. " out" end
		if (r.tokens_cache or 0) > 0 then t[#t + 1] = count(r.tokens_cache) .. " cached" end
		return table.concat(t, " · ")
	end
	if e.lines then
		local f, r = shell_facts(e), e.r
		local acts, replies = row_actions(e.a, e.panel, r, e.rk, st, p, false, false, "dialog")
		open_output(acts, r, "Open output")
		fact("status", "Status", f.status)
		fact("runtime", "Running for", f.runtime)
		fact("watch", "Output", f.watch and f.watch:gsub("^%l", string.upper))
		fact("exit", "Exit code", r.exit_code and tostring(r.exit_code))
		fact("started", "Started", r.started_at)
		fact("cwd", "Folder", r.cwd)
		fact("kind", "Tool", f.kind)
		fact("id", "Shell", f.id)
		for i, note in ipairs(f.notes) do fact("note:" .. i, "Note", note) end
		acts[#acts + 1] = done
		return k.dialog{key = "shell_dialog", label = "Background shell", w = w, on_toggle = close, gap = 12,
			ui.column{key = "command_box", w = "grow", bg = "bg_field", radius = "radius.md", pad = {8, 10},
				ui.text{key = "command", (r.task or "") ~= "" and r.task or f.command, code = true, wrap = true}},
			#facts > 0 and ui.column{key = "facts", w = "grow", gap = 8, table.unpack(facts)} or false,
			block("output", "Latest output", r.output, true),
			#replies > 0 and ui.column{key = "reply", w = "grow", gap = 4, table.unpack(replies)} or false,
			footer = k.toolbar{key = "actions", label = "Shell actions", wrap = false, table.unpack(acts)}}
	end
	local a, r = e.a, e.r
	local label, f = crew_label(r), crew_facts(r)
	local state, status = crew_state(r)
	local acts = row_actions(a, e.panel, r, e.rk, st, p, true, e.parent_stop, "dialog")
	if #e.steps == 0 then open_output(acts, r, "Open output") end -- a run's own row: its default folds it
	acts[#acts + 1] = done
	fact("model", "Model", f.model)
	fact("thinking", "Thinking", f.thinking and (f.thinking:lower() == "on" and "On" or f.thinking))
	if f.used then fact("context", "Context", f.limit and (f.used .. " of " .. f.limit .. " tokens · " .. math.floor(f.ratio * 100 + 0.5) .. "%") or (f.used .. " tokens")) end
	fact("tokens", "Tokens", tokens_text(r))
	fact("cost", "Cost", r.cost)
	fact("skills", "Skills", r.skills and table.concat(r.skills, ", "))
	fact("started", "Started", r.started_at)
	fact("tool", "Current tool", f.tool)
	fact("tools", "Tool calls", f.tools)
	if #e.notes == 0 then fact("todo_count", "Todos", f.todos) end
	if #e.steps == 0 then fact("steps", "Steps", f.steps) end
	fact("nested", "Nested", f.nested)
	for i, c in ipairs(f.other) do fact("chip:" .. i, "Also", c) end
	local steps = {}
	for i, x in ipairs(e.steps) do
		local xs, xstatus = crew_state(x.r)
		local xf = crew_facts(x.r)
		steps[i] = k.button{key = "step:" .. x.rkey, label = "Details for " .. crew_label(x.r), hide_label = true, intent = "quiet", w = "grow",
			justify = "start", pad = {4, 8 + 12 * math.max(0, (x.r.indent or 0) - (r.indent or 0) - 1)}, on_press = ui.intent("detail", {row = x.rk, session = p.session}),
			ui.row{key = "line", w = "grow", gap = 8, align = "center",
				ui.text{key = "name", crew_label(x.r), weight = "medium", w = 120, elide = "end"},
				xstatus ~= "" and k.status{key = "badge", state = xs, label = xstatus} or false,
				ui.text{key = "model", xf.model or "", size = "caption", fg = "text_secondary", w = "grow", elide = "end"},
				took(x.r.text) and ui.text{key = "elapsed", took(x.r.text), size = "caption", fg = "text_secondary", tabular = true} or false}}
	end
	local todos = {}
	for i, line in ipairs(e.notes) do todos[i] = ui.text{key = "todo:" .. i, line, wrap = true} end
	return k.dialog{key = "crew_dialog", label = label, w = w, on_toggle = close, gap = 12,
		ui.row{key = "summary", w = "grow", gap = 8, align = "center",
			ui.icon{key = "harness", name = k.session_icon(a), fg = BRAND[a.harness]},
			ui.text{key = "harness_name", HARNESS_NAMES[a.harness] or a.harness or "", fg = "text_secondary"},
			status ~= "" and k.status{key = "badge", state = state, label = status} or false,
			ui.spacer{key = "gap", grow = 1},
			took(r.text) and ui.text{key = "elapsed", took(r.text), fg = "text_secondary", tabular = true} or false},
		block("task", "Task", (r.task or "") ~= "" and r.task or r.subtitle),
		#facts > 0 and ui.column{key = "facts", w = "grow", gap = 8, table.unpack(facts)} or false,
		f.ratio and progress("context_bar", math.max(1, math.floor(f.ratio * 100 + 0.5)), 100, fill_color(f.ratio, "running")) or false,
		#steps > 0 and ui.column{key = "steps", w = "grow", gap = 2, heading("label", "Steps" .. (f.steps and " · " .. f.steps or "")), table.unpack(steps)} or false,
		#todos > 0 and ui.column{key = "todos", w = "grow", gap = 4, heading("label", "Todos" .. (f.todos and " " .. f.todos or "")), table.unpack(todos)} or false,
		block("output", "Latest output", r.output, true),
		footer = k.toolbar{key = "actions", label = "Crew actions", wrap = false, table.unpack(acts)}}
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
			BRAND[a.harness] and ui.icon{key = "harness", name = k.session_icon(a), fg = BRAND[a.harness]} or false,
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
		kids[#kids + 1] = k.button{key = "attention", label = "Needs you · " .. p.waiting, icon = k.status_icon("waiting"), fg = "waiting",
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
	return ui.column{key = "header", min_h = 44, pad = {8, 8, 8, 12}, gap = 2, bg = fill,
		ui.row{key = "address", w = "grow", gap = 6, align = "center",
			session and a and BRAND[a.harness] and ui.icon{key = "harness", name = k.session_icon(a), fg = BRAND[a.harness]} or false,
			ui.text{key = "title", title, fg = fg, weight = "medium", grow = 1, elide = "end"},
			not compact and not p.sheet and k.icon_button{key = "hide_inspector", label = "Hide Inspector", icon = "sidebar_right", dense = true, fg = "text_secondary", on_press = deck.act("set_layout", {right_open = false})} or false},
		p.offline and k.status{key = "offline", state = "offline", label = "Offline · " .. p.offline} or session and ui.row{key = "subtitle", gap = 8, align = "center", wrap = true,
			a and k.status{key = "activity", state = activity(a)} or ui.text{key = "scope", "Session panels", size = "caption", fg = "text_secondary"},
			(a or tab and tab.kind == "shell") and ui.text{key = "process", "Process: " .. process, size = "caption", fg = "text_secondary"} or false} or false,
	}
end

local function job_details(p, st, compact)
	local k, j = ui.kit, p.job
	if not j then return k.feedback{key = "none", kind = "empty", label = "No jobs yet"} end
	local args = {job = j.id}
	local stopped = (j.last_status or ""):match("^stopped") or j.last_status == "failed" and j.last_headline == "stopped by the user"
	local needs_active = not j.needs_you_handled and (j.last_status == "needs_you" or #(j.needs_you or {}) > 0)
	local status = j.running and "Running" or (stopped and "Stopped") or (needs_active and "Needs you")
		or (j.last_status == "needs_you" and j.needs_you_handled and "Handled")
		or ({ok = "Passed"})[j.last_status]
		or ((j.last_status or "") ~= "" and (j.last_status:gsub("_", " "):gsub("^%l", string.upper))) or (not j.paused and (j.enabled and "Ready" or "Disabled"))
	local needs_items = {}
	if needs_active then
		for i, line in ipairs(j.needs_you or {}) do needs_items[#needs_items + 1] = ui.text{key = "need:" .. i, "• " .. line, wrap = true} end
	end
	local showing_report = st.job_report == j.id and (j.last_run or "") ~= ""
	local rep = p.job_report or {}
	local rd = rep.data or {}
	local rep_ready = rep.command == "job_run_report" and (not rep.ok or (rd.job == j.id and rd.run == j.last_run))
	local rep_src = rep_ready and rep.ok and (rd.summary or "") or ""
	if #rep_src > 14500 then rep_src = rep_src:sub(1, 14500) .. "\n\n…(truncated)" end
	return ui.column{key = "job_details", w = "100%", pad = {12, 0}, gap = 12,
		ui.text{key = "host", p.host, size = "caption", fg = "text_secondary", wrap = true},
		ui.row{key = "head", gap = 8, align = "center", wrap = true,
			k.title{key = "name", label = j.name},
			status and k.status{key = "state", label = status, state = ({Running = "working", ["Needs you"] = "waiting", Handled = "idle", Passed = "success", Stopped = "stopped", Ready = "ready", Disabled = "idle", Quiet = "idle", Unchanged = "idle"})[status] or "error"} or false,
			j.paused and k.status{key = "paused", label = "Paused", state = "idle", icon = "pause"} or false},
		needs_active and ui.column{key = "needs_you", w = "grow", gap = 6, pad = {10, 12}, bg = "bg_panel", border = "border", radius = "radius.md",
			#needs_items > 0 and ui.column{key = "items", gap = 4, w = "grow", table.unpack(needs_items)} or false,
			k.toolbar{key = "needs_actions", label = "Needs you actions", gap = 6,
				k.button{key = "ask_atlas", label = "Ask Atlas", icon = "compose", intent = "primary", dense = true, on_press = deck.act("job_follow_up", args)},
				k.button{key = "dismiss", label = "Mark handled", intent = "quiet", dense = true, on_press = deck.act("job_mark_read", {job = j.id, dismiss = true})}}} or false,
		k.toolbar{key = "actions", label = "Run actions",
			j.running and k.button{key = "stop", label = "Stop run", icon = "stop", intent = "danger", on_press = deck.act("job_stop", args)}
				or k.button{key = "run", label = "Run now", icon = "play", intent = "primary", disabled = p.paused, on_press = deck.act("job_run_now", args)},
			p.paused and ui.text{key = "global", "All jobs are paused", tone = "secondary", wrap = true} or false},
		ui.column{key = "summary", w = "grow", gap = 12,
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
			not compact and not p.web and k.button{key = "edit", label = "Edit as note…", intent = "quiet", on_press = {kind = "native", action = "job_form_load", args = {job = j.id, raw = true}}} or false,
			k.button{key = "delete", label = "Delete job…", intent = "danger", disabled = j.running, on_press = deck.act("job_delete", args)}},
		j.running and ui.text{key = "delete_help", "Stop the run before deleting this job.", tone = "secondary", wrap = true} or false,
		(j.prompt or "") ~= "" and ui.text{key = "prompt", j.prompt, wrap = true, tone = "secondary"} or false,
		(j.last_headline or "") ~= "" and ui.text{key = "last", j.last_headline, wrap = true} or false,
		(j.last_run or "") ~= "" and not compact and k.button{key = "report", label = showing_report and "Hide last output" or "View last output", intent = "quiet", justify = "start",
			on_press = ui.intent("toggle_job_report", {job = j.id, run = j.last_run})} or false,
		showing_report and ui.column{key = "report_box", w = "grow", gap = 6, pad = {10, 12}, bg = "bg_panel", border = "border", radius = "radius.md",
			not rep_ready and ui.text{key = "loading", "Loading output…", tone = "secondary"} or false,
			rep_ready and not rep.ok and ui.text{key = "error", rep.error or "Could not load output.", tone = "error", wrap = true} or false,
			rep_ready and rep.ok and (rep_src ~= "" and ui.markdown{key = "markdown", src = rep_src} or ui.text{key = "empty", "No output recorded.", tone = "secondary"}) or false} or false,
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
		rows[1] = ui.text{key = "project", p.project, size = "caption", fg = "text_secondary", elide = "middle"}
		rows[2] = ui.column{key = "document", w = "grow", gap = 2,
			ui.text{key = "name", name, weight = "medium", elide = "middle"},
			ui.text{key = "counts", #p.docs .. " open · " .. p.dirty .. " unsaved", size = "caption", fg = "text_secondary", wrap = true}}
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

local function peer_controls(p)
	local t = p.peer_tab
	if not t or not t.peer_supported then return nil end
	if not p.web then
		return ui.row{key = "peer_controls", w = "100%", pad = {8, 0, 4, 0}, align = "center", gap = 8,
			ui.toggle{key = "peer_mute", label = "Mute peer messages",
				on = t.peer_muted == true,
				on_toggle = deck.act("peer_set_mute", {tab_id = t.id, muted = not t.peer_muted}),
				ui.tooltip{key = "tip", t.peer_muted and "Unmute peer messages for this tab" or "Mute incoming peer messages for this tab"}}}
	elseif t.peer_muted then
		return ui.row{key = "peer_controls", w = "100%", pad = {8, 0, 4, 0}, align = "center", gap = 8,
			ui.badge{key = "peer_muted_status", "Peer messages muted · Manage on Mac", tone = "muted"}}
	end
	return nil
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
		return {job_details(p, st, compact), st.view_job and ui.use("deckhand.job_sheet", {key = st.view_job}) or false}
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
	local peer = peer_controls(p)
	if peer then kids[#kids + 1] = peer end
	local function add(id, list, extra)
		if #list > 0 then kids[#kids + 1] = fold(st, id, list, extra, id == "questions" and request or nil) end
	end
	local crew = {}
	if counts.running > 0 then crew[#crew + 1] = counts.running .. " working" end
	if counts.waiting > 0 then crew[#crew + 1] = counts.waiting .. " waiting" end
	add("questions", s.questions, ui.text{key = "questions", counts.questions .. " open", size = "caption", fg = "text_secondary"})
	add("todos", s.todos, ui.text{key = "todo", counts.todo_done .. "/" .. counts.todo_all, size = "caption", fg = "text_secondary", tabular = true})
	add("crew", s.crew, ui.text{key = "crew", #crew > 0 and table.concat(crew, " · ") or tostring(counts.crew), size = "caption", fg = "text_secondary"})
	add("shells", s.shells, ui.text{key = "shells", tostring(counts.shells), size = "caption", fg = "text_secondary", tabular = true})
	add("panels", s.panels)
	-- the Markdown preview in front: its headings (pick fills p.symbols only then)
	local outline = {}
	for i, sym in ipairs(p.symbols) do
		outline[i] = k.button{key = "symbol:" .. i, icon = "file_code", intent = "quiet", justify = "start", w = "grow", clip = true,
			label = sym.name .. "  ·  " .. sym.line, pad = {4, 4, 4, 4 + 8 * math.min(4, sym.depth or 0)}, on_press = deck.act("goto", {tab_id = p.active, line = sym.line})}
	end
	add("outline", outline)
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
	-- A Markdown preview in front of a session: its outline joins the session's sections (sections)
	if mode == "sessions" then
		for _, t in ipairs((v.tabs or {}).items or {}) do if t.id == st.active_tab and t.session == cur and t.kind == "markdown" then files = v.files or {} end end
	end
	local jobs = mode == "jobs" and v.jobs or {}
	local dock, doc, job, host, tab, peer_tab, agent, change, offline
	if mode == "sessions" and (st.machine or 0) ~= 0 then
		for _, m in ipairs((v.workspaces or {}).machines or {}) do
			if m.no == st.machine and m.status == "offline" then offline = m.name; break end
		end
	end
	if mode == "sessions" or mode == "files" or mode == "atlas" then
		local primary_peer
		local main_tab = (v.tabs or {}).main_tab or 0
		for _, t in ipairs((v.tabs or {}).items or {}) do
			if t.session == cur then
				if t.id == st.active_tab then tab = t end
				if t.peer_supported then
					if not primary_peer or t.id == main_tab or (t.pinned and not primary_peer.pinned) then
						primary_peer = t
					end
				end
			end
		end
		if mode == "sessions" then
			for _, x in ipairs(agents) do if x.tab == st.active_tab then agent = x; break end end
			if tab then
				if tab.peer_supported then peer_tab = tab end
			else
				peer_tab = primary_peer
			end
		elseif mode == "atlas" then
			if tab then
				if tab.peer_supported then peer_tab = tab end
			else
				peer_tab = primary_peer
			end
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
		-- the IDE's own documents, as its strip lists them (ide.lua): not the session's previews
		local sets = {}
		for _, t in ipairs((v.tabs or {}).items or {}) do sets[t.id] = t.set end
		for _, d in ipairs((v.docs or {}).items or {}) do
			if d.session == cur and d.tab == st.active_tab and d.kind == "changes" then
				doc = d
				for _, f in ipairs((files.changes or {}).files or {}) do if f.selected then change = f; break end end
			elseif d.session == cur and d.kind ~= "changes" and sets[d.tab] ~= "session" then
				docs[#docs + 1] = d
				if d.dirty then dirty = dirty + 1 end
				if d.tab == st.active_tab then doc = d end
			end
		end
	elseif mode == "jobs" then
		for _, j in ipairs(jobs.items or {}) do
			local j_needs = not j.needs_you_handled and (j.last_status == "needs_you" or #(j.needs_you or {}) > 0)
			local cur_needs = job and not job.needs_you_handled and (job.last_status == "needs_you" or #(job.needs_you or {}) > 0)
			if not job or (j_needs and not cur_needs) then job = j end
			if j.running then job = j; break end
		end
		if job and (job.machine or 0) ~= 0 then host = "Machine " .. job.machine end
	end
	local titles = {jobs = "Job details", atlas = "Atlas status", files = "Document", tools = "Workspace details"}
	if doc and doc.kind == "changes" then titles.files = "Changes" end
	local win = v.window or {}
	local r = win.request or {}
	local last_res = win.last_result or {}
	if last_res.command == "job_run_report" then inspector_job_report = last_res end
	answer_request = r.id == "answer_action_item" and r.target == cur and ((win.boot or "") .. ":" .. r.serial) or nil
	return {answer = answer_request, sheet = (v.client.width_class or "wide") ~= "wide", offline = offline, agent = agent, tab = tab, peer_tab = peer_tab, change = change, mode = mode, title = titles[mode] or "Inspector", session = cur, active = st.active_tab, dock = dock, doc = doc, docs = docs, dirty = dirty, job = job, job_report = inspector_job_report, host = host, paused = jobs.paused,
		symbols = files.outline_symbols or {}, tools = (tl.catalog or {}).items or {},
		confirmations = a.confirmations or {}, waiting = a.waiting or 0, items = n.items or {},
		panel_actions = (st.allowed or {})["panel.action"] == true,
		agents = agents, usage = us.items or {}, project = project, tools_on = on, web = web}
end

return ui.component{
	id = "deckhand.inspector",
	slot = "workspace.inspector",
	state = {schema = 1, defaults = {folded = {}, drafts = {}, section = "", session = 0, size = "collapsed"}, persist = {"seen_answer"}, retain = {"drafts", "folded"}},
	select = pick,
	render = function(p, st, ctx)
		local s, counts, details = gather(p, st)
		local kids = natives(p)
		for _, k in ipairs(sections(p, st, s, counts)) do kids[#kids + 1] = k end
		kids[#kids + 1] = ui.slot("inspector.sections", {key = "mods"})
		return ui.column{key = "inspector", grow = 1, role = "complementary",
			header(p), ui.separator{key = "header_line"},
			ui.scroll{key = "sections", w = "grow", grow = 1, pad = {0, 12}, table.unpack(kids)},
			details_dialog(p, st, details),
		}
	end,
	-- Study 03's pull-up Inspector: collapsed, peek, expanded (only the user opens it)
	compact = function(p, st, ctx)
		local s, counts, details = gather(p, st)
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
			kids[#kids + 1] = details_dialog(p, st, details, true)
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
		toggle_job_report = function(st, a)
			if st.job_report == a.job then st.job_report = nil; return end
			inspector_job_report = {}
			st.job_report = a.job
			deck.actions.dispatch(deck.act("job_run_report", {job = a.job, run = a.run}))
			deck.actions.dispatch(deck.act("job_mark_read", {job = a.job, run = a.run}))
		end,
		completed = function(st, a) st.completed = st.completed ~= a.session and a.session or nil end,
		crew_menu = function(st, a) st.crew_menu = a.row end,
		crew_action = function(st, a)
			st.crew_menu, st.detail = nil, nil
			deck.actions.dispatch(a.act)
		end,
		fold = function(st, a)
			st.crew_menu = nil
			if a.request then st.seen_answer, st.section = a.request, "" end
			st.folded[a.id] = a.request ~= nil or not st.folded[a.id]
		end,
		draft = function(st, a) st.drafts[a.id] = a.value or "" end,
		-- a Crew card's or a background shell's details (row: its key), or none
		detail = function(st, a)
			st.crew_menu = nil
			st.detail, st.detail_session = a.row, a.session
		end,
		drill = function(st, a)
			st.crew_menu = nil
			st.seen_answer, st.active = answer_request, a.active
			st.section, st.session = a.section or "", a.session or 0
		end,
		size = function(st, a) if a.size == "collapsed" or a.size == "peek" or a.size == "expanded" then st.size = a.size end end,
	},
}
