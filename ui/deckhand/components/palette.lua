-- Quick switch: ⌘K across the desk, ⌘P for files. The window sends only the best
-- matches from the project index. Never persist a query, path or action payload.
local k = ui.kit
local PAGE = 60
local function local_window(v)
	local client = v.client or {}
	if (client.caps or {}).local_window ~= nil then return client.caps.local_window end
	return client.platform ~= "web"
end

local DESK = {
	{title = "Next needing you", action = "next_needing_you"},
	{title = "Previous needing you", action = "next_needing_you", args = {back = true}},
	{title = "Fleet", action = "set_focus", args = {widget = "fleet"}},
	{title = "Notifications", action = "set_focus", args = {widget = "notifications"}},
	{title = "Atlas", action = "set_home", args = {open = true}},
	{title = "Mark all read", action = "mark_all_read"},
	{title = "Split right", action = "split_pane", args = {direction = "right"}},
	{title = "Split down", action = "split_pane", args = {direction = "down"}},
	{title = "Zoom pane", action = "zoom_pane"},
	{title = "Equalize panes", action = "equalize_panes"},
	{title = "Usage", action = "set_focus", args = {widget = "usage"}},
	{title = "Refresh usage", action = "refresh_usage"},
	{title = "Rescan projects", action = "rescan"},
}

-- core.fuzzy_score (v0.25): prefer a contiguous word start, then a substring,
-- then a subsequence with bonuses for word starts and consecutive characters.
local function starts(text, pos)
	return pos == 1 or not text:sub(pos - 1, pos - 1):match("[%w_]")
end

local function score(word, text)
	if not text or text == "" then return end
	text = text:lower()
	local pos = text:find(word, 1, true)
	if pos then
		local base = 10 * (utf8.len(word) or #word)
		if pos == 1 then return base + 45 end
		while pos do
			if starts(text, pos) then return base + 15 end
			pos = text:find(word, pos + 1, true)
		end
		return base
	end
	local total, next_pos = 0, 1
	for ch in word:gmatch(utf8.charpattern) do
		pos = text:find(ch, next_pos, true)
		if not pos then return end
		total = total + 1 + (starts(text, pos) and 6 or 0) + (next_pos > 1 and next_pos == pos and 4 or 0)
		next_pos = pos + #ch
	end
	return total
end

local KIND = {Action = 1, Tab = 2, Session = 3, Project = 4, File = 5, Page = 6, Machine = 7, Folder = 8, Mod = 9, Problem = 10}
local function better(a, b)
	if a.score ~= b.score then return a.score > b.score end
	if a.recent ~= b.recent then return a.recent < b.recent end
	if a.kind ~= b.kind then return a.kind < b.kind end
	if a.stamp ~= b.stamp then return a.stamp > b.stamp end
	return a.order < b.order
end

local function command_action(command)
	local args = {}
	for k, v in pairs(command) do if k ~= "type" then args[k] = v end end
	return deck.act(command.type, next(args) and args or nil)
end

local function results(p, st, limit)
	local out, projects, sessions, recent, words = {}, {}, {}, {}, {}
	local total = 0
	local query = (p.symbols_only and "@" or "") .. st.query:lower()
	local prefix = query:sub(1, 1)
	if prefix == "@" or prefix == ":" then query = query:sub(2) end
	for word in query:gmatch("%S+") do words[#words + 1] = word end
	for i, k in ipairs(st.recents) do recent[k] = i end
	local ordered = true
	local function rank(label, detail)
		local total = 0
		for _, w in ipairs(words) do
			local n = score(w, label)
			if not n then
				n = score(w, detail)
				if not n then return end
				n = n // 2
			end
			total = total + n
		end
		return total
	end
	local function add(key, label, group, icon, act, disabled, detail, hint, file_score, select_project, stamp)
		local s = file_score or rank(label, detail)
		if not s then return end
		total = total + 1
		local identity = act and act.action == "open_session" and ("saved:" .. key:sub(9)) or key
		-- Explicit choices first, then recently viewed sessions and saved
		-- conversations. Never compare a local shown_at with a disk mtime.
		local priority = not disabled and recent[identity] or nil
		if not priority and not disabled and (stamp or 0) > 0 then priority = act.action == "focus_session" and 9 or 10 end
		-- When unfiltered, items with no recent/stamp priority (11) sort strictly by order;
		-- once `limit` items of priority <= 11 are collected, later priority-11 items cannot
		-- appear on pages 1..page, so skip allocating and sorting them.
		if not priority and #words == 0 and limit and #out >= limit then return end
		local row = {key = key, preview = key == "quick:instructions" and p.preview or nil, identity = identity, select = select_project, label = label, group = group, icon = icon, act = act, disabled = disabled,
			detail = hint and hint ~= "" and hint or detail, score = s, order = total - 1,
			kind = #words > 0 and KIND[group] or 0, recent = priority or 11, stamp = stamp or 0}
		if ordered and #out > 0 and better(row, out[#out]) then ordered = false end
		out[#out + 1] = row
	end
	local function ranked()
		if not ordered then table.sort(out, better) end
		return out, total
	end
	if prefix == "@" or prefix == ":" then
		local function jump(key, label, line)
			if p.tab > 0 and line and line > 0 and line <= 2147483647 then
				local act = p.web and prefix == "@" and {device = "goto_symbol", tab = p.tab, doc = p.doc, line = line}
					or deck.act("goto", {tab_id = p.tab, line = line})
				add(key, label, "Line " .. line, "file", act)
			end
		end
		if prefix == "@" then
			for i, x in ipairs(p.symbols) do jump("symbol:" .. i, x.name, x.line) end
		elseif query:match("^%d+$") then jump("line", "Go to line " .. query, tonumber(query)) end
		return ranked()
	end
	local listed = {}
	local function files()
		if p.files_only and not p.web and query:sub(1, 1) == "/" then
			add("workspace", st.query, "File", "file", deck.act("open_workspace", {path = st.query}), false, "Open in IDE")
		end
		for _, d in ipairs(p.docs) do
			if p.files_only or not listed[d.tab] then add("file:" .. d.tab, (d.name or "") ~= "" and d.name or d.title, "File", "file", deck.act("focus_tab", {tab_id = d.tab})) end
		end
		if p.web then
			-- The link resolves a relative path against the permitted project. Never
			-- use an absolute path from a local projection or an old search reply.
			local function file(rel)
				if not rel or rel == "" or rel:sub(1, 1) == "/" or ("/" .. rel .. "/"):find("/../", 1, true) then return end
				add("path:" .. rel, rel:match("[^/]+$"), "File", "file", deck.act("show_file", {path = p.root .. "/" .. rel}), false, rel)
			end
			if not p.root then return end
			if #words == 0 then
				for _, e in ipairs(p.entries) do if not e.dir and not e.error and not e.more then file(e.rel) end end
			elseif st.root == p.root and (p.reply.seq or 0) > (st.after or 0) and p.reply.ok and p.reply.command == "find_files" then
				local data = p.reply.data or {}
				if data.query == st.query and data.root == p.root then
					for _, rel in ipairs(data.paths or {}) do file(rel) end
				end
			end
		elseif p.find and #words > 0 then
			if p.quick.query == st.query and p.quick.root == p.root then
				for _, hit in ipairs(p.quick.hits) do
					local rel = hit.rel
					add("path:" .. rel, rel:match("[^/]+$"), "File", "file", deck.act("open_file", {path = p.root .. "/" .. rel}), false, rel, nil, hit.score // 2)
				end
			end
		else
			for _, e in ipairs(p.entries) do
				if not e.dir then add("path:" .. (e.rel or e.name), e.name, "File", "file", deck.act("open_file", {path = e.path}), false, e.rel) end
			end
		end
	end
	if p.files_only then files(); return ranked() end
	do
		local aliases = {}
		if p.web then
			for _, a in ipairs(p.actions) do
				if a.id == "atlas_tab_inbox" then aliases.inbox = a
				elseif a.id == "atlas_tab_history_safety" then aliases.log = a end
			end
		end
		local function quick(key, title, icon, act)
			local row = aliases[key]
			if row and row.command then act = command_action(row.command) end
			add("quick:" .. key, title, "Action", icon, act, row and not row.enabled)
		end
		local settings = deck.act("set_focus", {widget = "settings"})
		local library = true
		for _, a in ipairs(p.actions) do if a.id == "show_tool_library" then library = false; break end end
		quick("instructions", "Shared instructions", "file", deck.act("set_focus", {widget = "settings_instructions"}))
		if library then quick("library", "Tool library", "file_package", deck.act("set_focus", {widget = "settings_tools"})) end
		-- Pin one launcher. Search uses the host's command index, including its enabled states.
		local fallback = not p.live and #p.actions == 0
		if query == "" or fallback then quick("new_menu", "New…", "plus", deck.act("set_focus", {widget = "picker:new"})) end
		if query ~= "" and fallback then
			quick("new", "New session", "plus", deck.act("set_focus", {widget = "picker:new_session"}))
			quick("chat", "New chat", "chat", deck.act("set_focus", {widget = "picker:new_chat"}))
			quick("dock", "Create Dry Dock", "anchor", deck.act("set_focus", {widget = "dry_dock"}))
			quick("add", "Add project…", "folder_open", deck.act("set_focus", {widget = "picker:add_project"}))
			add("quick:folder", "Open in IDE…", "Action", "folder_open", deck.act("set_focus", {widget = "picker:open_folder"}), false, "⌘O")
		end
		quick("projects", "Projects", "folder", deck.act("set_focus", {widget = "picker:projects"}))
		quick("chats", "Chats", "chat", deck.act("set_focus", {widget = "picker:chats"}))
		if p.web and p.session > 0 then quick("shell", "New shell tab", "file_shell", deck.act("new_shell_tab", {session = p.session})) end
		quick("inbox", "Atlas inbox", "file_agent", p.live and {kind = "native", action = "atlas_tab_inbox"} or deck.act("set_focus", {widget = "atlas:inbox"}))
		quick("bridge", "The Bridge · Sessions", "file_shell", deck.act("set_left_tab", {tab = "sessions"}))
		quick("crew", "Crew · Subagent profiles", "file_agent", deck.act("set_focus", {widget = "settings_crew"}))
		quick("log", "Ship’s Log · Atlas activity", "clock", p.live and {kind = "native", action = "atlas_tab_history_safety"} or deck.act("set_focus", {widget = "atlas:log"}))
		if query == "" or not p.live then quick("settings", "Settings", "sliders", settings) end
		quick("jobs", "All jobs", "clock", deck.act("set_left_tab", {tab = "all_jobs", keep_layout = true}))
		quick("mods", "Mods", "file_package", deck.act("set_left_tab", {tab = "mods", keep_layout = true}))
		quick("services", "Services", "refresh", deck.act("set_left_tab", {tab = "services", keep_layout = true}))
		quick("tools", "Compare projects’ tools", "deck", deck.act("set_left_tab", {tab = "inventory", keep_layout = true}))
		quick("deck", "Deck", "deck", deck.act("show_no_session"))
		if p.web then
			quick("shortcuts", "Shortcuts", "file", deck.act("set_focus", {widget = "shortcuts"}))
			quick("open_file", "Open file…", "file", deck.act("set_focus", {widget = "palette:open_file"}))
			if p.session > 0 and p.allowed.new_app_tab then quick("app", "New app tab…", "deck", nil) end
		end
	end
	for _, folder in ipairs(p.recent_folders) do
		local path = not p.web and folder.path
		add("recent:" .. folder.id, folder.label .. (folder.missing and " · Missing" or ""), "Folder", "folder_open", path and deck.act("open_workspace", {path = path}),
			not path, path or "at your Mac · " .. p.host)
	end
	-- These decisions come from the same machine_action_label and command
	-- authority as the native window. An install in progress offers Cancel.
	local function local_row(key, title, kind, icon, command, args, disabled, detail)
		local denied = p.machine_allowed ~= nil and not p.machine_allowed[command]
		add(key, title, kind, icon, args and deck.act(command, args), denied or disabled, detail, denied and "At your Mac · " .. p.host)
	end
	local hosts, project_hosts = {}, {}
	for _, m in ipairs(p.machines) do
		hosts[m.no] = m.name
		local action = m.action or (m.status == "offline" and "Connect" or "")
		local args = {no = m.no}
		if m.status == "online" then
			local_row("page:" .. m.no, "Open web page on " .. m.name .. "…", "Page", "file", "machine_open_page", nil, false, m.target)
			if m.hub_add_project then local_row("folder:" .. m.no, "Add folder on " .. m.name .. "…", "Folder", "folder_open", "add_project", nil, false, m.target) end
		end
		if action ~= "" then
			local command, key = "machine_connect", "connect"
			if action == "Log in…" then command, key = "machine_login", "login"
			elseif action == "Keep running…" then command, key = "machine_linger", "linger"
			elseif action == "Cancel" or action == "Install…" or action == "Update" or action == "Retry" then
				command, key = "machine_install", "install"
				args.cancel = action == "Cancel"
			end
			local label = action == "Connect" and "Connect to" or action == "Cancel" and "Cancel installation on" or action
			local_row(key .. ":" .. m.no, label .. " " .. m.name, "Machine", "file_shell", command, args, false, m.target)
		end
		local_row("remove:" .. m.no, "Remove machine " .. m.name .. "…", "Machine", "file_shell", "machine_remove", {no = m.no}, false, m.target)
	end
	if p.app_session then
		add("quick:app", "New app tab…", "Action", "deck", deck.act("app_declared", {session = p.app_session}))
	end
	local function on_machine(label, host)
		return host and (label .. " · on " .. host) or label
	end
	local chat_id, revisions, targets = nil, {}, {}
	for _, pr in ipairs(p.projects) do
		if pr.launch_revision then revisions[pr.id] = pr.launch_revision end
		if pr.targets then targets[pr.id] = pr.targets end
		if pr.group == "chats" and (pr.machine or 0) == 0 then chat_id = pr.id end
		project_hosts[pr.id] = hosts[pr.machine]
		projects[pr.id] = pr.group == "chats" and "Chats" or (pr.name ~= "" and pr.name) or pr.label
	end
	local function place(project, machine)
		local host = hosts[machine] or project_hosts[project]
		return (projects[project] or "Session") .. " on " .. (host or p.host)
	end
	for _, s in ipairs(p.sessions) do
		sessions[s.id] = s
		if not s.home then
			add("session:" .. s.id, (s.title ~= "" and s.title) or "Untitled session", "Session", k.session_icon(s, chat_id and s.project == chat_id),
				deck.act("focus_session", {session = s.id, reopen = true}), false, place(s.project, s.machine), nil, nil, nil, s.shown_at)
		end
	end
	local function saved()
		local seen = {}
		for _, x in ipairs(p.sessions) do if x.pi_session_id then seen[x.pi_session_id] = true end end
		for _, list in ipairs({p.history, p.chats, p.index}) do
			for _, s in ipairs(list) do
				-- Pi's Claude Bridge marks new mirrors at creation. The host recognizes
				-- older imports off-thread. Explicitly opened or pinned sessions win.
				local mirror = s.harness == "claude" and not s.pinned and not s.record and
					(p.bridge_mirrors[s.id] or (#s.id == 36 and s.id:sub(1, 15) == "c1a0deb0-1d6e-4"))
				if not mirror and not seen[s.id] and (not s.hidden or p.show_hidden) then
					seen[s.id] = true
					-- Codex disk rows are resumable only in the selected project's listing.
					local select = s.indexed and s.harness == "codex" and s.project_id ~= chat_id and s.project_id or nil
					add("session:" .. s.id, (s.title or "") ~= "" and s.title or "Untitled session", "Session", k.session_icon(s, list == p.chats or chat_id and s.project_id == chat_id),
						deck.act("open_session", {project_id = s.project_id, pi_session_id = s.resume_id or s.id}), s.gone, place(s.project_id, s.machine), nil, nil, select, s.updated_ts)
				end
			end
		end
	end
	if query ~= "" then saved() end
	-- Direct choices retain the exact destination. The legacy action names are
	-- searchable aliases, so selecting a match never needs a second menu.
	for _, target in ipairs(targets[p.selected] or {}) do
		local id = target.project_id
		if not target.continue_only and revisions[id] then
			add("remote:" .. id, target.label, "Machine", "plus", {launch = id, revision = revisions[id]}, false, "New session on another machine…")
		end
	end
	local current = sessions[p.session]
	if current and current.agent == "pi" and (current.pi_session_id or "") ~= "" then
		for _, target in ipairs(targets[current.project] or {}) do if target.can_continue then
			local denied = p.machine_allowed and p.machine_allowed.pi_handoff == false
			local act = not denied and deck.act("pi_handoff", {project_id = current.project, pi_session_id = current.pi_session_id,
				to_project_id = target.project_id, run = target.run, folder = target.folder}) or nil
			add("continue:" .. target.project_id, target.label:gsub("^New session", "Continue this conversation"), "Machine", "chat",
				act, denied, "Continue this conversation on another machine…", denied and "at your Mac · " .. p.host)
		end end
	end
	for _, t in ipairs(p.tabs) do
		local session = sessions[t.session]
		if not (session and session.home and t.pinned) then
			add("tab:" .. t.id, on_machine((t.title or "") ~= "" and t.title or t.kind, hosts[t.machine or (session and session.machine)]), "Tab", "file", deck.act("focus_tab", {tab_id = t.id}), false, session and session.title)
			listed[t.id] = true
		end
	end
	files()
	for _, pr in ipairs(p.projects) do
		if k.project_listed(pr, p.show_hidden or #words > 0, #words > 0) then
			add("project:" .. pr.id, on_machine(projects[pr.id], project_hosts[pr.id]), "Project", "folder", deck.act("select_project", {project_id = pr.id}), pr.missing, pr.cwd)
		end
	end
	if p.live then
		local skip_rest = #words == 0 and limit and #out >= limit
		for _, a in ipairs(p.actions) do
			local key = "action:" .. a.id
			if skip_rest and not recent[key] then
				total = total + 1
			else
				local tree = a.id == "files_collapse_all" or a.id == "files_refresh" or a.id == "files_reveal_finder"
				add(key, a.title, "Action", "play", {action = a.id, kind = "native", args = tree and {root = p.root} or nil}, a.enabled == false, a.detail, a.shortcut)
			end
		end
	elseif p.web and #p.actions > 0 then
		local skip_rest = #words == 0 and limit and #out >= limit
		for _, a in ipairs(p.actions) do
			local key = "action:" .. a.id
			if skip_rest and not recent[key] and a.id ~= "deck_view" then
				total = total + 1
			else
				local command, act = a.command
				if a.device and a.id == "files_refresh" then
					act = {kind = "native", action = "files_refresh"}
				elseif a.device and a.id == "goto_symbol" then
					act = deck.act("set_focus", {widget = "palette:goto_symbol"})
				elseif a.device then
					act = {device = a.id, tab = p.active, doc = p.doc}
				elseif command then
					act = command_action(command)
				end
				if a.id == "deck_view" then add("quick:all_sessions", "Deck: every session", "Action", "deck", act, not a.enabled) end
				local detail = (a.reason or a.local_edit) and "At your Mac · " .. p.host or a.shortcut
				if a.reason == "Not in the web editor" or a.reason and (a.id == "edit_project_settings" or a.id == "edit_claude_project_settings") then detail = a.reason end
				local blocked = a.id == "machine_add" and p.machine_allowed and p.machine_allowed.machine_add == false
				add(key, a.title, "Action", "play", act, blocked or not act or not a.enabled, blocked and ("at your Mac · " .. p.host) or detail)
			end
		end
	else
		for i, a in ipairs(DESK) do add("desk:" .. i, a.title, "Action", "play", deck.act(a.action, a.args)) end
	end
	for _, a in ipairs(p.mod_actions) do
		add("mod:" .. a.mod .. ":" .. a.id, a.title, "Mod", "file_package", deck.act("mod.action", {mod_id = a.mod, action_id = a.id}), false, a.mod)
	end
	if query == "" then saved() end
	return ranked()
end

-- Only durable identities get a boost after a restart. In particular, tab,
-- document and open-session numbers can belong to different objects next run.
local function stable(key)
	return key and key:match("^[%w_]+:[%w_.:%-]+$") and (key:match("^action:") or key:match("^quick:") or key:match("^mod:") or key:match("^project:") or key:match("^saved:"))
end

local function run(r)
	if not r.act then return ui.intent("form", {key = r.key, label = r.label}) end
	if r.act.launch then return ui.intent("launch", r.act) end
	if r.act.device then return ui.intent("palette_device", {id = r.act.device, tab = r.act.tab, doc = r.act.doc, line = r.act.line}) end
	if r.act.action == "browser_find" and r.act.kind ~= "native" then return ui.intent("form", {key = r.key, tab = r.act.args.tab_id}) end
	local remember = stable(r.identity) and r.identity or nil
	return ui.intent("run", {act = r.act, recent = remember, select = r.select, preview = r.preview})
end

local function view(p, st, compact)
	if st.form == "action:browser_find" then
		return ui.focus_group{key = "palette", nav = "vertical", w = compact and "grow" or 498,
			k.field{key = "query", label = "Find in page", w = "grow", on_submit = ui.intent("browser_find"), on_toggle = ui.intent("close")}}
	end
	if st.form == "quick:app" then
		return k.field{key = "command", label = "Command to run in this session", w = "grow", on_submit = ui.intent("app", {session = p.session})}
	end
	if st.form then
		local page = st.form:match("^page:")
		return ui.focus_group{key = "palette", nav = "vertical", gap = 8, w = compact and "grow" or 498,
			k.field{key = "query", label = st.label, value = st.query, on_change = ui.intent("query"), error = st.error,
				placeholder = page and "Port and optional path · 3000/admin" or "Folder path · /… or ~/…", on_submit = ui.intent("remote")}}
	end
	local rows, first = {}, nil
	local found, total = results(p, st, (st.page or 1) * PAGE)
	local symbols = p.symbols_only or st.query:sub(1, 1) == "@"
	local searching = not symbols and p.quick.query == st.query and not p.quick.done
	if not symbols and p.web and st.root == p.root and st.after then searching = (p.reply.seq or 0) <= st.after end
	local pages = math.max(1, math.ceil(total / PAGE))
	local page = math.min(st.page or 1, pages)
	for i = (page - 1) * PAGE + 1, math.min(#found, page * PAGE) do
		local r = found[i]
		if not first and not r.disabled then first = r end
		local selected = first == r
		local session = r.group == "Session"
		local detail = (r.detail or "") ~= "" and r.detail or nil
		local path = r.group == "Project" or r.group == "File" or r.group == "Folder"
		local second = detail and (session or path)
		rows[#rows + 1] = k.button{key = r.key, role = "menuitem", w = "grow", min_h = second and (compact and 56 or 48) or nil, intent = "quiet", justify = "start", selected = selected, disabled = r.disabled,
			label = session and detail and r.label .. " · " .. detail or r.label, hide_label = true, icon = r.icon, on_press = not r.disabled and run(r) or nil,
			ui.column{key = "copy", gap = 4, w = "grow",
				ui.text{key = "title", r.label, clip = true, elide = "end", weight = "medium"},
				second and ui.text{key = "detail", detail, clip = true, elide = path and "middle" or "end",
					tone = session and "default" or "secondary", fg = session and "text_secondary" or nil} or false},
			detail and not second and ui.text{key = "detail", detail, max_w = 156, clip = true, fg = "text_secondary"} or false,
			ui.text{key = "type", session and (r.disabled and "Missing" or r.act.action == "open_session" and "Resume" or "Open") or r.group, fg = "text_secondary"},
			(r.key == "quick:folder" or r.key == "action:open_folder") and ui.tooltip{key = "tip", "Open a project or folder in the IDE"} or false}
	end
	local group = ui.focus_group{key = p.symbols_only and "goto_symbol" or p.files_only and "quick_open" or "palette", nav = "vertical", w = compact and "grow" or 498, gap = 8, role = "region",
		ui.field{key = "query", label = p.symbols_only and "Go to symbol" or p.files_only and "Search files" or "Quick switch", icon = "search", value = st.query, placeholder = p.symbols_only and "Filter symbols" or p.files_only and "Search project files by name or path" or "Search sessions, projects, files and actions", w = "grow", min_h = 32, bg = "bg_field", border = "line_strong",
			on_change = ui.intent("query", {find = p.find, root = p.web and not p.symbols_only and p.root or nil, seq = p.reply.seq, web_result = p.web and p.root and "find_files" or nil}), on_submit = first and run(first) or nil,
			on_toggle = p.web and ui.intent("close") or nil},
		#rows > 0 and ui.scroll{key = "results", w = compact and "grow" or 498, role = "menu", max_h = compact and 288 or 360, gap = 1, table.unpack(rows)}
			or k.feedback{key = "empty", kind = searching and "loading" or "no_matches", label = searching and "Searching project files…" or symbols and #p.symbols == 0 and "No symbols" or "No matching results",
				action = not searching and st.query ~= "" and k.button{key = "clear", label = "Clear search", on_press = ui.intent("query", {value = "", find = p.find, root = p.web and not p.symbols_only and p.root or nil})} or false},
		pages > 1 and k.toolbar{key = "pages", label = "Result pages",
			k.button{key = "prev", label = "Previous", dense = true, disabled = page == 1, on_press = page > 1 and ui.intent("page", {index = page - 1}) or nil},
			ui.text{key = "page", page .. " / " .. pages, fg = "text_secondary", w = "grow"},
			k.button{key = "next", label = "Next", dense = true, disabled = page == pages, on_press = page < pages and ui.intent("page", {index = page + 1}) or nil}} or false,
		st.launch and ui.use("deckhand.picker", {key = st.launch}) or false,
		not compact and ui.separator{key = "line"} or false,
		ui.text{key = "hint", compact and (searching and "Searching…" or "Tap a result to open it.") or searching and "↑ ↓ Navigate   ↵ Open   Esc Close   ·   Searching…" or "↑ ↓ Navigate   ↵ Open   Esc Close", size = "caption", fg = "text_secondary"},
	}
	-- The host replaces the component root's key with its placement ID.
	-- Keep the browser focus group below it so changing modes remounts the field.
	return p.web and ui.column{key = "panel", w = compact and "grow" or 498, group} or group
end

return ui.component{
	id = "deckhand.palette",
	state = {schema = 3, defaults = {query = "", recents = {}}, persist = {"recents"},
		migrate = function(old)
			local keys = {}
			for _, key in ipairs(old.recents or {old.recent}) do if stable(key) then keys[#keys + 1] = key end end
			return {recents = keys}
		end},
	select = function(v)
		local ws, ss, dv, tl, av, fv = v.workspaces or {}, v.sessions or {}, v.docs or {}, v.tools or {}, v.actions or {}, v.files or {}
		local status, tabs = v.status or {}, v.tabs or {}
		local web = not local_window(v)
		local window = v.window or {}
		local root = fv.root
		if web and not (root or ""):match("^@%x+$") then root = nil end
		local files_only = status.focus_target == "open_file" or (window.request or {}).id == "open_file"
		local tab, session = status.active_tab or 0, status.current_session or 0
		local editor, doc
		for _, x in ipairs(tabs.items or {}) do if x.id == tab and x.kind == "editor" then editor, doc = tab, x.doc; break end end
		-- a machine's ssh target (native only) comes from Settings' view, never workspaces;
		-- skip subscribing to v.settings when there are no remote machines.
		local targets, machines = {}, {}
		local raw_machines = ws.machines_enabled ~= false and ws.machines or {}
		if #raw_machines > 0 then
			for _, m in ipairs((((v.settings or {}).machines or {}).items) or {}) do targets[m.no] = m.target end
			for i, m in ipairs(raw_machines) do
				machines[i] = setmetatable({target = targets[m.no]}, {__index = m})
			end
		end
		local local_apps = session ~= 0 and (status.machine or 0) == 0 and not tabs.files_only and not ss.global_view and not web
		return {selected = ws.selected, projects = ws.items or {}, sessions = ss.open or {}, history = ss.history or {}, chats = ss.chat_history or {}, show_hidden = ss.show_hidden,
			index = not files_only and (v.library or {}).history or {}, bridge_mirrors = not files_only and (v.library or {}).bridge_mirrors or {},
			recent_folders = ws.recent_folders or {}, host = ws.host or "This Mac",
			app_session = local_apps and session or nil, session = session, tabs = tabs.items or {}, machines = machines,
			allowed = av.allowed or {}, machine_allowed = status.allowed or ws.allowed or av.allowed, files_only = files_only,
			reply = web and window.last_result or {},
			find = not web and av.live and (fv.root or "") ~= "", root = root, quick = window.quick or {},
			docs = dv.items or {}, mod_actions = tl.actions or {}, preview = (status.allowed or {}).instruction_plan ~= false and ((tl.project or {}).id or 0),
			symbols_only = web and status.focus_target == "goto_symbol", active = tab, doc = doc or 0, tab = editor or 0, symbols = editor and fv.outline_symbols or {}, web = web,
			live = not web and av.live == true, actions = av.items or {}, entries = web and (fv.preview or {}) or fv.entries or {}}
	end,
	render = function(p, st) return view(p, st, false) end,
	compact = function(p, st) return view(p, st, true) end,
	intents = {
		query = function(st, a)
			st.query, st.page = a.value or "", nil
			st.error = nil
			local text = st.query:find("%S") and not st.query:match("^[@:]") and st.query or ""
			st.root, st.after = nil, nil
			if a.root then
				if text ~= "" then st.root, st.after = a.root, a.seq or 0 end
				deck.actions.dispatch(deck.act("find_files", {root = a.root, query = text}))
			elseif a.find then
				deck.actions.dispatch({kind = "native", action = "palette_files", args = {text = text}})
			end
		end,
		launch = function(st, a)
			st.serial = (st.serial or 0) + 1
			st.launch = "remote:" .. a.launch .. ":" .. a.revision .. ":" .. st.serial
			deck.actions.dispatch(deck.act("select_project", {project_id = a.launch}))
		end,
		close = function() deck.actions.dispatch(deck.act("set_focus", {widget = ""})) end,
		page = function(st, a) st.page = a.index end,
		form = function(st, a) st.form, st.label, st.query, st.browser = a.key, a.label, "", a.tab end,
		palette_device = function(st, a)
			if a.value and a.value ~= st.query then return end
			st.query, st.page, st.root, st.after = "", nil, nil, nil
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
		end,
		browser_find = function(st, a)
			if not st.browser or (a.value or "") == "" then return end
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			deck.actions.dispatch(deck.act("browser_find", {tab_id = st.browser, text = a.value}))
		end,
		remote = function(st, a)
			local no, value = tonumber(st.form:match(":(%d+)$")), a.value or st.query
			local act
			if st.form:match("^page:") then
				local digits, path = value:match("^:?(%d+)(.*)$")
				local port = tonumber(digits)
				if not port or port < 1 or port > 65535 or (path ~= "" and not path:match("^[/?#]")) then
					st.error = "Enter a port from 1 to 65535 and an optional path"
					return
				end
				act = deck.act("machine_open_page", {no = no, port = port, path = path})
			else
				if not value:match("^~?/") then st.error = "Enter a path starting with / or ~/"; return end
				act = deck.act("add_project", {machine = no, cwd = value})
			end
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			deck.actions.dispatch(act)
		end,
		app = function(st, a)
			if (a.value or "") == "" then return end
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			deck.actions.dispatch(deck.act("new_app_tab", {session = a.session, command = a.value}))
		end,
		-- a row: the palette closes, then what it names runs (an action that opens a dialog of its
		-- own keeps the focus it sets)
		run = function(st, a)
			-- A browser can submit before its latest live Change has reached the host.
			if a.value and a.value ~= "" and a.value ~= st.query then return end
			st.query, st.page, st.root, st.after = "", nil, nil, nil
			if a.recent then
				for i, k in ipairs(st.recents) do if k == a.recent then table.remove(st.recents, i); break end end
				table.insert(st.recents, 1, a.recent)
				st.recents[9] = nil
			end
			if a.act.action ~= "set_focus" then deck.actions.dispatch(deck.act("set_focus", {widget = a.act.action == "select_project" and "picker" or ""})) end
			if a.act.action == "files_reveal" then deck.actions.dispatch(deck.act("set_left_tab", {tab = "files"})) end
			if a.select then deck.actions.dispatch(deck.act("select_project", {project_id = a.select})) end
			if type(a.act) == "table" then deck.actions.dispatch(a.act) end
			if a.preview then deck.actions.dispatch(deck.act("instruction_plan", {project_id = a.preview})) end
		end,
	},
}
