-- Place once in the compact session header, keyed by session. The three
-- launchers share one modal, so Back never stacks sheets over a terminal.
local k = ui.kit
local titles = {tabs = "Tabs", changes = "Changes", review_queue = "Review Queue", plan = "PLAN.md",
	subagents = "Subagents", todos = "Todos", read = "Read", actions = "Actions", action_items = "Action items"}

local function button(key, label, press, primary)
	return k.button{key = key, label = label, w = "grow", min_h = 44, justify = primary and "center" or "start",
		intent = primary and "primary" or "secondary", disabled = not press, on_press = press}
end

local function note(key, text)
	return ui.text{key = key, text, fg = "text_secondary", wrap = true}
end

local function show(sheet)
	return ui.intent("show", {sheet = sheet})
end

local function run(action)
	return ui.intent("run", {action = action})
end

local function focus(tab)
	return run(deck.act("focus_tab", {tab_id = tab}))
end

local function device(id, tab)
	return ui.intent("palette_device", {id = id, tab = tab, doc = 0})
end

local function fonts(p)
	local function step(delta)
		if p.web then return device(delta > 0 and "text_bigger" or "text_smaller", p.active) end
		return deck.act("set_terminal_text_size", {pt = math.max(9, math.min(28, p.pt + delta))})
	end
	return ui.row{key = "font", align = "center", gap = 8,
		ui.text{key = "label", "Font size", w = "grow"},
		k.button{key = "smaller", label = "A−", min_h = 44, on_press = step(-1)},
		p.web and k.button{key = "reset", label = "Reset", min_h = 44, on_press = device("text_reset", p.active)}
			or ui.text{key = "size", p.pt .. " pt"},
		k.button{key = "larger", label = "A+", min_h = 44, on_press = step(1)}}
end

local function dock(d)
	local teal = ui.tokens.dock_accent and "dock_accent" or "green"
	local rows = {ui.text{key = "name", "Dry Dock · " .. d.name, fg = teal, weight = "medium", wrap = true}}
	for i, r in ipairs(d.resources or {}) do
		rows[#rows + 1] = ui.row{key = "folder:" .. i, align = "center", gap = 6,
			ui.text{key = "alias", r.alias, w = "grow", elide = "middle"},
			ui.badge{key = "method", r.method, fg = teal},
			r.live_write and ui.badge{key = "live", "Live", fg = teal} or false}
	end
	return k.card{key = "dock", border = teal, table.unpack(rows)}
end

local function queue(p)
	return button("review_queue", "Review Queue · " .. p.pending .. (p.pending == 1 and " comment" or " comments"), show("review_queue"))
end

local function send(p)
	return button("send", "Send to agent", #p.comments == p.pending and run(deck.act("comments_send_now", {session = p.session})) or nil, true)
end

local function changes(p)
	return ui.intent("changes", {session = p.session, load = (p.changes.selected or 0) == 0})
end

local function tabs(p, rows)
	if p.dock then rows[#rows + 1] = dock(p.dock) end
	for _, a in ipairs(p.agents) do
		local status = a.waiting and "Waiting" or a.state == "working" and "Working" or a.state == "error" and "Error" or "Finished"
		rows[#rows + 1] = button("agent:" .. a.tab, (a.harness or a.kind or "Agent") .. " · " .. status, focus(a.tab))
	end
	for _, t in ipairs(p.shells) do rows[#rows + 1] = button("shell:" .. t.id, "Shell · " .. t.title, focus(t.id)) end
	if #p.shells == 0 then rows[#rows + 1] = button("shell", "New shell", run(deck.act("new_shell_tab", {session = p.session}))) end
	rows[#rows + 1] = button("changes", "Changes (" .. #p.files .. ")", changes(p))
	rows[#rows + 1] = button("plan", "PLAN.md", show("plan"))
	rows[#rows + 1] = ui.separator{key = "line"}
	rows[#rows + 1] = button("subagents", "Subagents (" .. #p.crew .. ")", show("subagents"))
	rows[#rows + 1] = button("todos", "Todos (" .. p.done .. " / " .. #p.todos .. ")", show("todos"))
	if p.questions > 0 then
		rows[#rows + 1] = k.button{key = "action_items", label = "Action items", min_h = 44, w = "grow", on_press = show("action_items"),
			ui.badge{key = "count", tostring(p.questions), fg = "question", bg = "sel"}}
	end
	if p.pending > 0 then rows[#rows + 1] = queue(p) end
	rows[#rows + 1] = fonts(p)
end

-- The core owns the selected diff. Bind drafts to its exact generation and
-- zero-based row, not a filename or line number shared by both sides.
-- Keep the receipt even when another command replaces window.last_result.
local reply = {seq = 0}
local function draft(rows, st, args, pending, receipt)
	rows[#rows + 1] = k.field{key = "note:" .. (st.draft_seq or 0), label = "Inline comment", wrap = true, min_h = 72, disabled = pending,
		value = st.note, on_change = not pending and ui.intent("note") or nil}
	if not args then rows[#rows + 1] = note("refresh", "Select + on a current line to attach this draft.") end
	if st.sent and not pending and not receipt.ok then rows[#rows + 1] = note("refused", receipt.error or "Comment not queued.") end
	rows[#rows + 1] = ui.row{key = "form", gap = 4,
		button("cancel", "Cancel", not pending and ui.intent("cancel") or nil),
		args and button("queue", "Queue comment", not pending and st.note:find("%S") and ui.intent("queue", {args = args, seq = receipt.seq, web_result = "comment_add"}) or nil, true) or false}
end

local function diff(rows, f, args, st, editing, pending, receipt)
	if f.diff_loading or not f.selected then rows[#rows + 1] = note("loading", "Loading diff…"); return end
	if (f.diff_notice or "") ~= "" then rows[#rows + 1] = note("notice", f.diff_notice) end
	if (f.diff or "") == "" then rows[#rows + 1] = note("empty", "No text diff available."); return end
	local start, row, limit, attached = st.start or 0, 0, 48, false
	if start > 0 then rows[#rows + 1] = button("previous", "Previous lines", ui.intent("page", {start = start - limit})) end
	for text in (f.diff .. "\n"):gmatch("([^\n]*)\n") do
		if row >= start + limit then rows[#rows + 1] = button("next", "More lines", ui.intent("page", {start = row})); break end
		if row >= start and text ~= "" then
			local op = text:sub(1, 1)
			local color = op == "+" and "green" or op == "-" and "error" or op == "@" and "accent" or nil
			rows[#rows + 1] = ui.row{key = "line:" .. row, w = "grow", gap = 6,
				k.button{key = "add", label = "+", desc = "Comment on this line", min_h = 40, min_w = 40,
					disabled = pending, on_press = not pending and ui.intent("comment", {row = row, gen = f.diff_gen, keep = editing}) or nil},
				ui.text{key = "code", text, fg = color, w = "grow", wrap = true}}
			if editing and st.row == row and st.gen == f.diff_gen then
				args.row, args.diff_gen, args.text = row, f.diff_gen, st.note
				draft(rows, st, args, pending, receipt)
				attached = true
			end
		end
		row = row + 1
	end
	return attached
end

local function files(p, st, rows)
	local c, receipt = p.changes, p.receipt
	local pending = st.sent ~= nil and receipt.seq <= st.sent
	local editing = st.row ~= nil and (not st.sent or pending or not receipt.ok)
	local attached = false
	if (c.error or "") ~= "" then rows[#rows + 1] = note("error", c.error) end
	if #p.files == 0 then rows[#rows + 1] = note("empty", c.loading and "Checking changes…" or "No changes yet.") end
	for i, f in ipairs(p.files) do
		local args = {tab_id = c.selected, path = f.path, scope = f.scope or "uncommitted", status = f.status,
			staged = f.staged and not f.unstaged or nil}
		local key = (c.selected or 0) .. ":" .. args.scope .. ":" .. f.status .. ":" .. f.path
		local open = st.file == key
		local delta = (f.additions or -1) >= 0 and ("   +" .. f.additions .. " −" .. (f.deletions or 0)) or ""
		rows[#rows + 1] = button("file:" .. i, (open and "⌄ " or "› ") .. f.path .. (f.binary and " · Binary" or delta),
			not f.binary and not f.credential and ui.intent("file", {key = key, args = args}) or nil)
		if open then attached = diff(rows, f, args, st, editing, pending, receipt) end
	end
	if editing and not attached then draft(rows, st, nil, pending, receipt) end
end

local function sheet(p, st, name)
	local rows, footer = {}, nil
	if name == "tabs" then tabs(p, rows)
	elseif name == "changes" then
		files(p, st, rows)
		if p.pending > 0 then footer = ui.row{key = "strip", gap = 6, queue(p), send(p)} end
	elseif name == "review_queue" then
		for _, c in ipairs(p.comments) do
			rows[#rows + 1] = k.card{key = "comment:" .. c.id,
				ui.row{key = "head", align = "center", ui.text{key = "ref", c.ref, fg = "accent", w = "grow", wrap = true},
					k.button{key = "remove", label = "Remove", on_press = deck.act("comment_delete", {comment_id = c.id})}},
				ui.text{key = "body", c.text, wrap = true}}
		end
		if #p.comments ~= p.pending then rows[#rows + 1] = note("incomplete", "Waiting for all queued comments…")
		elseif p.pending == 0 then rows[1] = note("empty", "No queued comments.") end
		rows[#rows + 1] = button("review", "Review changes", changes(p))
		if p.pending > 0 then footer = send(p) end
	elseif name == "plan" then
		rows[1] = note("hint", "No plan preview available. Open PLAN.md in the editor or review the changes.")
		if p.root then rows[2] = button("edit", "Open PLAN.md", run(deck.act("open_file", {path = p.root .. "/PLAN.md"}))) end
		rows[#rows + 1] = button("review", "Review changes", changes(p))
	elseif name == "read" then
		rows[1] = k.title{key = "title", label = p.title}
		rows[2] = p.message and ui.markdown{key = "summary", src = p.message} or note("empty", "No agent summary yet.")
		if p.output then rows[3] = note("output", "Close to read the live output in " .. p.output .. ".") end
	elseif name == "subagents" then
		for i, worker in ipairs(p.crew) do
			local r = worker.row
			rows[i] = k.card{key = "worker:" .. i,
				ui.row{key = "head", gap = 4, ui.text{key = "title", (r.title or "") ~= "" and r.title or r.text, w = "grow", wrap = true},
					ui.badge{key = "status", (r.badge or "") ~= "" and r.badge or r.tone}},
				note("task", r.task or r.subtitle or ""), button("focus", "Focus agent", focus(worker.tab))}
		end
		if #rows == 0 then rows[1] = note("empty", "No subagents in this session.") end
	elseif name == "todos" then
		for i, r in ipairs(p.todos) do rows[i] = ui.text{key = "todo:" .. i, (r.done and "✓  " or "○  ") .. r.text,
			fg = r.done and "green" or nil, wrap = true, pad = 8} end
		if #rows == 0 then rows[1] = note("empty", "No todos yet.") end
	elseif name == "actions" then
		rows[1] = fonts(p)
		if p.pending > 0 then rows[#rows + 1] = queue(p) end
		for _, x in ipairs({{"term_copy", "Copy terminal"}, {"term_select", "Select text"}, {"term_paste", "Paste"}, {"term_interrupt", "Interrupt (^C)"}}) do
			rows[#rows + 1] = button(x[1], x[2], p.terminal and device(x[1], p.active) or nil)
		end
		rows[#rows + 1] = button("inspect", "Inspect UI", ui.intent("inspect_ui", {web = p.web}))
	elseif name == "action_items" then
		rows[1] = p.questions > 0 and ui.use("deckhand.answer", {key = "answers"}) or note("empty", "No action items.")
	end
	local back = name ~= "tabs" and name ~= "read" and name ~= "actions"
	return k.dialog{key = "sheet", label = titles[name], placement = "end", w = "grow", on_toggle = show(""),
		header = ui.row{key = "header", w = "fit", align = "center", gap = 8,
			back and k.button{key = "back", label = "‹ Tabs", on_press = show("tabs")} or false,
			k.title{key = "title", label = titles[name]},
			k.icon_button{key = "close", label = "Close", icon = "close", on_press = show("")}},
		ui.scroll{key = name, w = "grow", max_h = 520, gap = 8, table.unpack(rows)}, footer = footer}
end

return ui.component{
	id = "deckhand.compact_sheets",
	state = {schema = 1, defaults = {sheet = "", note = "", draft_seq = 0}},
	select = function(v)
		local s, tabs, files = v.desk or v.status or {}, v.tabs or {}, v.files or {}
		local result = (v.window or {}).last_result or {}
		if result.command == "comment_add" and (result.seq or 0) > reply.seq then
			reply = {seq = result.seq, ok = result.ok, error = result.error}
		end
		local pt = (v.settings or {}).term_text_pt or 0
		local p = {session = s.current_session, active = s.active_tab or 0, changes = files.changes or {}, root = files.root,
			title = tabs.session_title or "Session", pt = pt > 0 and pt or 14, web = not v.client.caps.local_window, receipt = reply, pending = tabs.pending_comments or 0,
			count = 0, agents = {}, shells = {}, todos = {}, crew = {}, comments = {}, questions = 0, done = 0}
		p.files = p.changes.files or {}
		local fw = s.focus_widget or ""
		p.covered = fw == "palette" or fw == "picker" or fw == "setup" or fw == "fleet" or fw == "usage" or fw == "notifications"
			or fw == "edit_ui" or fw == "dry_dock" or fw == "shortcuts" or fw:match("^settings") ~= nil
		for _, c in ipairs(tabs.session_comments or {}) do if not c.resolved then
			p.comments[#p.comments + 1] = {id = c.id, text = c.text, ref = "Session"}
		end end
		for _, d in ipairs((v.workspaces or {}).docks or {}) do if d.project ~= 0 and d.project == s.session_project then p.dock = d end end
		for _, t in ipairs(tabs.items or {}) do if t.session == p.session then
			p.count = p.count + 1
			if t.kind == "shell" then p.shells[#p.shells + 1] = t end
			if t.id == p.active then
				p.terminal = t.kind == "shell" or t.kind == "pi" or t.kind == "claude"
				p.output = (t.title or "") ~= "" and t.title or t.kind
			end
			for _, c in ipairs(t.comment_list or {}) do if not c.resolved then
				p.comments[#p.comments + 1] = {id = c.id, text = c.text, ref = c.file and (c.file .. ":" .. c.line) or t.title}
			end end
		end end
		for _, a in ipairs((v.agents or {}).items or {}) do if a.session == p.session then
			p.agents[#p.agents + 1] = a
			if (a.last_message or "") ~= "" and (not p.message or a.tab == p.active) then p.message = a.last_message end
			p.questions = p.questions + #(a.action_items or {})
			for _, panel in ipairs(a.panels or {}) do
				for _, r in ipairs(panel.rows or {}) do if not r.head and (r.indent or 0) == 0 then
					if panel.id == "todos" or panel.id == "todo" then
						local done = r.tone == "success" or r.badge == "done"
						if done then p.done = p.done + 1 end
						p.todos[#p.todos + 1] = {done = done, text = (r.text or "") ~= "" and r.text or r.title}
					elseif (panel.id == "subagents" or panel.id == "crew") and ((r.id or "") ~= "" or (r.badge or "") ~= "") then
						if r.badge ~= "closed" then p.count = p.count + 1 end
						p.crew[#p.crew + 1] = {row = r, tab = a.tab}
					end
				end end
			end
		end end
		return p
	end,
	render = function(p, st)
		local function trigger(key, icon, label, badge)
			return ui.button{key = key, icon = icon, label = label, hide_label = true, w = 38, h = 36, pad = 0,
				on_press = show(key), badge or false}
		end
		return ui.row{key = "launchers", h = 36, gap = 4, align = "center",
			trigger("tabs", "layers", "Tabs · " .. p.count, ui.text{key = "count", tostring(p.count), bg = "accent", fg = "text_on_accent", radius = "radius.md"}),
			trigger("read", "file_doc", "Read"),
			trigger("actions", "more", "Actions", p.pending > 0 and ui.row{key = "comments_dot", w = 8, h = 8, radius = "radius.md", bg = "accent", label = "Review Queue"}),
			not p.covered and titles[st.sheet] and sheet(p, st, st.sheet) or false}
	end,
	intents = {
		show = function(st, a) st.sheet = a.sheet end,
		changes = function(st, a)
			st.sheet = "changes"
			if a.load then deck.actions.dispatch(deck.act("changes_open", {session = a.session})) end
		end,
		file = function(st, a)
			st.start = 0
			if st.file == a.key then st.file = nil; return end
			st.file = a.key
			deck.actions.dispatch{kind = "native", action = "changes_select", args = a.args}
		end,
		page = function(st, a) st.start = a.start end,
		comment = function(st, a)
			st.row, st.gen, st.sent = a.row, a.gen, nil
			if not a.keep then st.note, st.draft_seq = "", (st.draft_seq or 0) + 1 end
		end,
		cancel = function(st) st.row, st.gen, st.sent, st.note, st.draft_seq = nil, nil, nil, "", (st.draft_seq or 0) + 1 end,
		note = function(st, a) st.note, st.sent = a.value, nil end,
		queue = function(st, a)
			st.sent = a.seq
			deck.actions.dispatch{kind = "native", action = "comment_add", args = a.args}
		end,
		run = function(st, a) st.sheet = ""; deck.actions.dispatch(a.action) end,
		palette_device = function(st, a)
			if a.id ~= "text_bigger" and a.id ~= "text_smaller" and a.id ~= "text_reset" then st.sheet = "" end
		end,
		inspect_ui = function(st, a)
			st.sheet = ""
			if not a.web then deck.actions.dispatch{kind = "native", action = "inspect_ui"} end
		end,
	},
}
