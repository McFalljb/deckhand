-- The shared Start work / Projects library. Selecting a project refreshes the
-- core's transcript list. Never resume by path or launch into a filtered-out row.
local NAMES = {pi = "pi", claude = "Claude Code", codex = "Codex", agy = "Antigravity", copilot = "Copilot"}
local ORDER = {"pi", "claude", "codex", "agy", "copilot"}
local COLORS = {"hi", "purple", "green", "dock_accent", "warm"}
local consumed = 0 -- window.request survives closing its dialog; do not reuse it on the next opening

-- The wire takes argv, not a command string. Match core.flags_split: quotes and
-- escapes only, no expansion. Defaults are already added by the core at launch.
local function words(line)
	local args, word, quote, i = {}, nil, nil, 1
	while i <= #line do
		local c = line:sub(i, i)
		if not quote and c:match("%s") then
			if word then args[#args + 1], word = word, nil end
		elseif quote == c then quote = nil
		elseif not quote and (c == "'" or c == '"') then quote, word = c, word or ""
		else
			if c == "\\" and quote ~= "'" and (not quote or line:sub(i + 1, i + 1):match('[$`"\\]')) then
				i = i + 1
				if i > #line then return nil end
				c = line:sub(i, i)
			end
			word = (word or "") .. c
		end
		i = i + 1
	end
	if quote then return nil end
	if word then args[#args + 1] = word end
	return args
end

local function tile(pr, size)
	-- Take two whole characters, including non-ASCII project names.
	local initials = pr.name:match("^.[\128-\191]*.?[\128-\191]*") or "?"
	return ui.row{key = "tile", w = size, h = size, align = "center", justify = "center", radius = "radius.md", bg = "sel",
		ui.text{key = "initials", initials:upper(), fg = COLORS[(pr.id - 1) % #COLORS + 1], weight = "semibold"}}
end

local function finish(p, act, options)
	local args = options or {}
	args.act, args.serial, args.local_dialog = act, p.request.serial, not p.focused
	return ui.intent("run", args)
end

local function project_list(p, st, compact)
	local list, first, chosen, pills = {}, nil, nil, {}
	local query = st.filter:lower()
	for _, x in ipairs(p.projects) do
		if (st.scope == "All" or st.scope == "Pinned" and x.pinned or st.scope == "Remote" and x.remote)
			and x.search:find(query, 1, true) then
			list[#list + 1] = x
			if not x.missing then
				first = first or x
				if x.id == (st.project or p.selected) then chosen = x end
			end
		end
	end
	chosen = chosen or first
	for i, x in ipairs(list) do
		local active = chosen == x
		list[i] = ui.row{key = "row:" .. x.id, align = "center", bg = active and "sel" or nil, radius = "radius.md",
			ui.button{key = "project:" .. x.id, w = "grow", h = 50, pad = {0, 7}, selected = active, bg = active and "sel" or nil,
				disabled = x.missing, on_press = not x.missing and ui.intent("project", {id = x.id, chat = x.id == p.chat}) or nil,
				tile(x, 28), ui.column{key = "copy", gap = 3, w = "grow",
					ui.text{key = "name", x.name, clip = true},
					ui.text{key = "subtitle", x.missing and "Folder missing" or x.host .. " · " .. x.branch, clip = true, tone = "muted"}}},
			x.id ~= p.chat and ui.button{key = "pin:" .. x.id, label = x.pinned and "★" or "☆", pad = {0, 6}, fg = x.pinned and "hi" or "muted",
				on_press = deck.act("set_pinned", {project_id = x.id, pinned = not x.pinned})} or false}
	end
	for i, scope in ipairs({"All", "Pinned", "Remote"}) do
		pills[i] = ui.button{key = scope, label = scope, selected = st.scope == scope, h = 25, pad = {0, 6},
			bg = st.scope == scope and "sel" or nil, on_press = ui.intent("scope", {id = scope})}
	end
	pills[4], pills[5] = ui.spacer{key = "gap", w = "grow"}, ui.text{key = "count", tostring(#list), tone = "muted"}
	return chosen, ui.column{key = "projects", w = compact and "grow" or 270, h = compact and 215 or "grow", pad = 10, gap = 8, bg = "rail",
		ui.field{key = "filter", icon = "search", value = st.filter, placeholder = "Project, branch or machine", h = 32, bg = "bg_field",
			on_change = ui.intent("filter"), on_submit = chosen and (chosen.id == p.chat and finish(p, deck.act("new_chat", {project_id = chosen.id})) or ui.intent("project", {id = chosen.id})) or nil},
		ui.row{key = "filters", gap = 4, table.unpack(pills)},
		#list > 0 and ui.scroll{key = "list", grow = 1, gap = 2, table.unpack(list)} or ui.text{key = "no_projects", "No matching projects", tone = "muted"}}
end

local function launch(p, st, pr, n, compact)
	local requested = p.request.id or ""
	local tab = requested:match("^new_(%a+)_tab_flags$")
	local id = st.harness or tab or "pi"
	local h, tabs, accounts, presets = p.harness[id], {}, {}, {}
	for _, key in ipairs(ORDER) do
		local active = key == id
		tabs[#tabs + 1] = ui.tab{key = "harness:" .. key, label = NAMES[key], active = active, h = 27, pad = {0, 6},
			bg = active and "sel" or "rail", fg = active and "hi" or "muted", disabled = tab ~= nil and key ~= tab,
			on_press = ui.intent("harness", {id = key})}
	end
	for i, a in ipairs(h and h.accounts or {}) do
		accounts[i] = ui.button{key = "account:" .. i, label = a, h = 26, selected = (st.account or h.chosen) == a, on_press = ui.intent("account", {name = a})}
	end
	for _, template in ipairs(p.templates) do
		if not tab and pr.id ~= p.chat and template.harness == id then
			presets[#presets + 1] = ui.button{key = "preset:" .. template.id, label = template.name, selected = st.preset == template.id,
				on_press = ui.intent("preset", {id = template.id})}
		end
	end
	local flags = st.flags_open or requested ~= ""
	local argv = words(flags and st.flags or "")
	local enabled = argv and (not h or h.installed) and (not tab or p.session > 0)
	local args = {project_id = pr.id}
	if tab then args.project_id, args.session = nil, p.session end
	if id ~= "pi" then args.harness, args.account = id, st.account end
	if argv and #argv > 0 then args.args = argv end
	local go = tab and deck.act("new_claude_tab", args) or id == "pi" and deck.act("new_chat", args) or deck.act("new_claude_session", args)
	local start = enabled and finish(p, go, {project = pr.id, preset = #presets > 0 and st.preset or nil}) or nil
	local function mode(key, title, to, icon)
		return ui.button{key = key, label = title, icon = icon, border = "line", h = 30, pad = {0, 7}, on_press = finish(p,
			deck.act("set_left_tab", {tab = to, keep_layout = true}), {select = pr.id ~= p.chat and pr.id or nil})}
	end
	return ui.column{key = "", gap = 9, pad = 12, border = "line", radius = "radius.lg", bg = "rail",
		ui.row{key = "branch", gap = 6, ui.icon{key = "icon", name = "branch", fg = "hi"},
			ui.text{key = "name", pr.branch, w = "grow", clip = true}, ui.text{key = "count", n .. " open", tone = "muted"}},
		ui.row{key = "", gap = 6, wrap = compact,
			ui.button{key = "start", label = tab and "New " .. NAMES[id] .. " tab" or "New session", h = 30, weight = "semibold",
				bg = enabled and "hi" or "sel", fg = enabled and "text_on_accent" or "muted", disabled = not enabled, on_press = start},
			not tab and mode("ide", "IDE", "files", "file") or false,
			not tab and mode("jobs", "Jobs · " .. (p.jobs[pr.id] or 0), "jobs", "clock") or false,
			not tab and mode("tools", "Tools", "tools", "file_package") or false,
			requested == "" and ui.button{key = "flags_toggle", label = "Flags…", h = 27, fg = "hi", pad = {0, 4}, on_press = ui.intent("flags_toggle")} or false},
		(compact and ui.row or ui.tabs){key = "harnesses", label = "Primary terminal", gap = 4, wrap = compact, table.unpack(tabs)},
		h and not h.installed and ui.text{key = "missing", NAMES[id] .. " is not installed", tone = "waiting"} or false,
		#accounts > 1 and ui.row{key = "accounts", gap = 4, wrap = true, table.unpack(accounts)} or false,
		#presets > 0 and ui.row{key = "presets", gap = 4, wrap = true, ui.text{key = "hint", "Apply setup to project", tone = "muted"}, table.unpack(presets)} or false,
		flags and ui.field{key = "flags", value = st.flags, placeholder = "Extra flags · saved defaults apply automatically", h = 30, bg = "bg_field",
			on_change = ui.intent("flags"), on_submit = start} or false,
		not argv and ui.text{key = "invalid", "Finish the quote or escape before starting", tone = "waiting"} or false}
end

local function detail(p, st, pr, compact)
	if not pr then return ui.text{key = "empty", "Select a project or open a folder.", pad = 18, tone = "muted"} end
	local rows, n = {}, 0
	local path = pr.path
	if #path > 56 then path = path:gsub("^.*(/[^/]+/[^/]+/[^/]+)$", "…%1") end
	local function heading(key, title) rows[#rows + 1] = ui.text{key = key, title, pad = {12, 0, 2, 0}, weight = "semibold", tone = "muted"} end
	local function session(x, open)
		local title = (x.title or "") ~= "" and x.title or "Untitled session"
		local status = open and ((x.waiting or x.question) and "Needs you" or x.working and "Working" or "Ready") or "Previous conversation"
		local act = open and deck.act("focus_session", {session = x.id}) or deck.act("open_session", {project_id = x.project_id, pi_session_id = x.resume_id or x.id})
		rows[#rows + 1] = ui.button{key = (open and "open:" or "resume:") .. x.id, icon = "clock", fg = open and "green" or "muted", h = 50, w = "grow",
			disabled = x.gone, on_press = not x.gone and finish(p, act) or nil,
			ui.column{key = "copy", w = "grow", gap = 3,
				ui.text{key = "name", title, clip = true, fg = "fg"}, ui.text{key = "subtitle", (x.harness or x.agent or "pi") .. " · " .. status, clip = true, tone = "muted"}},
			ui.text{key = "action", open and "Open" or x.gone and "Missing" or "Resume", fg = open and "hi" or "muted"}}
		rows[#rows + 1] = ui.separator{key = "line:" .. #rows}
	end
	for _, x in ipairs(p.open) do
		if not x.home and x.project == pr.id then
			if n == 0 then heading("open_now", "OPEN NOW") end
			n = n + 1
			session(x, true)
		end
	end
	heading("recent", "RECENT SESSIONS")
	local before = #rows
	for _, x in ipairs(pr.id == p.chat and p.chat_history or p.history) do if x.project_id == pr.id then session(x, false) end end
	if #rows == before then rows[#rows + 1] = ui.text{key = "empty_history", "No recent sessions", tone = "muted"} end
	return ui.scroll{key = "", grow = 1, w = compact and "grow" or 587, pad = compact and 8 or 18, gap = 7,
		ui.row{key = "project", gap = 10, h = 48, tile(pr, 40),
			ui.column{key = "copy", gap = 4, w = "grow", ui.text{key = "name", pr.name, weight = "semibold", clip = true},
				ui.text{key = "path", pr.host .. (path ~= "" and " · " .. path or ""), clip = true, tone = "muted"}}},
		launch(p, st, pr, n, compact), table.unpack(rows)}
end

local function view(p, st, compact)
	if st.closed then return ui.row{key = "closed", hidden = true} end
	if st.chats then return ui.use("deckhand.chats", {key = "conversations"}) end
	local pr, list = project_list(p, st, compact)
	local close = finish(p)
	return ui.dialog{key = "picker", modal = true, w = compact and "grow" or 860, pad = 1, gap = 1, on_toggle = close,
		ui.row{key = "head", h = 48, pad = {0, 14}, gap = 8,
			ui.text{key = "title", p.focused and "Start work" or "Projects", w = "grow", role = "heading", weight = "semibold"},
			ui.button{key = "dock", label = "Create Dry Dock", icon = "branch", bg = "dock_bg", fg = "dock_accent", border = "dock_line",
				on_press = finish(p, deck.act("set_focus", {widget = "dry_dock"}))},
			ui.button{key = "close", label = "×", tone = "muted", on_press = close}},
		ui.separator{key = "line"},
		(compact and ui.column or ui.row){key = "", h = 540, list, ui.separator{key = "divide"}, detail(p, st, pr, compact)},
		ui.separator{key = "footer_line"},
		ui.row{key = "footer", pad = {8, 12}, gap = 6, wrap = compact,
			ui.button{key = "folder", icon = "folder_open", label = "Open folder…", tone = "muted", on_press = p.web and ui.intent("folder") or finish(p, {kind = "native", action = "add_project"})},
			p.missing and ui.button{key = "forget", label = "Forget missing", on_press = deck.act("projects_forget_missing")} or false,
			ui.spacer{key = "gap", w = "grow"},
			ui.button{key = "new_chat", label = "New chat", border = "line", on_press = finish(p, p.chat and deck.act("new_chat", {project_id = p.chat}) or {kind = "native", action = "new_chat"})},
			ui.button{key = "chats", label = "Chats →", fg = "hi", on_press = ui.intent("chats", {serial = p.request.serial})}},
		st.folder and ui.field{key = "path", placeholder = "Folder on this Mac · Enter to open", bg = "bg_field", on_submit = ui.intent("add")} or false}
end

return ui.component{
	id = "deckhand.picker",
	state = {schema = 1, defaults = {scope = "All", filter = "", flags = ""}},
	select = function(v)
		local ws, ss, status = v.workspaces or {}, v.sessions or {}, v.status or {}
		local r = (v.window or {}).request or {}
		local request = status.focus_widget == "picker" and (r.serial or 0) > consumed and (r.id == "new_session_flags" or (r.id or ""):match("^new_%a+_tab_flags$"))
		local chat_history = ss.chat_history or {}
		local p = {projects = {}, jobs = {}, harness = {}, selected = ws.selected, chat = chat_history[1] and chat_history[1].project_id,
			focused = status.focus_widget == "picker", request = request and r or {}, session = status.current_session or ss.current or 0,
			web = (v.client or {}).platform == "web", templates = ((v.tools or {}).templates or {}).items or {},
			open = ss.open or {}, history = ss.history or {}, chat_history = chat_history}
		local machines, branches = {}, {}
		for _, h in ipairs((v.settings or {}).harnesses or {}) do p.harness[h.id] = h end
		for _, m in ipairs(ws.machines or {}) do machines[m.no] = m.name end
		for _, w in ipairs((v.files or {}).worktrees or {}) do if w.path then branches[w.path] = w.branch end end
		for _, j in ipairs((v.jobs or {}).items or {}) do if j.owner_project then p.jobs[j.owner_project] = (p.jobs[j.owner_project] or 0) + 1 end end
		for i, x in ipairs(ws.items or {}) do
			local name = (x.name or "") ~= "" and x.name or x.label or "Project"
			local remote = (x.machine or 0) ~= 0
			local host = remote and "on " .. (machines[x.machine] or "Remote") or "This Mac"
			local branch = x.branch or branches[x.cwd] or (x.repo and "Repository" or "Folder")
			if not p.chat and not remote and name:lower() == "chats" then p.chat = x.id end
			if x.missing then p.missing = true end
			p.projects[i] = {id = x.id, name = name, path = x.cwd or "", host = host, branch = branch, remote = remote, missing = x.missing,
				pinned = x.pinned == true, order = i, search = table.concat({name, x.cwd or "", host, branch}, " "):lower()}
		end
		table.sort(p.projects, function(a, b) return a.pinned and not b.pinned or a.pinned == b.pinned and a.order < b.order end)
		return p
	end,
	render = function(p, st) return view(p, st, false) end,
	compact = function(p, st) return view(p, st, true) end,
	intents = {
		filter = function(st, a) st.filter, st.preset = a.value or "", nil end,
		scope = function(st, a) st.scope, st.preset = a.id, nil end,
		project = function(st, a)
			st.project, st.preset = a.id, nil
			if not a.chat then deck.actions.dispatch(deck.act("select_project", {project_id = a.id})) end
		end,
		chats = function(st, a) consumed, st.chats = a.serial or consumed, true end,
		folder = function(st) st.folder = not st.folder end,
		add = function(st, a)
			if (a.value or "") == "" then return end
			st.folder, st.project, st.filter = false, nil, ""
			deck.actions.dispatch(deck.act("add_project", {cwd = a.value}))
		end,
		harness = function(st, a) st.harness, st.account, st.preset, st.flags = a.id, nil, nil, "" end,
		account = function(st, a) st.account = a.name end,
		preset = function(st, a) if st.preset == a.id then st.preset = nil else st.preset = a.id end end,
		flags_toggle = function(st) st.flags_open = not st.flags_open end,
		flags = function(st, a) st.flags = a.value or "" end,
		run = function(st, a)
			consumed = a.serial or consumed
			st.closed = a.local_dialog
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			if a.select then deck.actions.dispatch(deck.act("select_project", {project_id = a.select})) end
			if a.preset then deck.actions.dispatch(deck.act("setup_template_apply", {template_id = a.preset, project_id = a.project, mode = "pinned"})) end
			if a.act then deck.actions.dispatch(a.act) end
		end,
	},
}
