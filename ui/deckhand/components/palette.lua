-- deckhand.palette: the command palette (W09 D03; placed by the Bridge's Search, ⌘K, ⌘P). One
-- query over the actions (in the window: every action of its action table, deck.view.actions,
-- each a window action it runs as a click on it; elsewhere, or before that table is read, the
-- Desk's own rows), the mods' palette actions, the open sessions, the open files, the projects
-- and the project's files (deck.view.files.entries: the window's only, never a browser's), any of
-- which it opens; Enter runs the first. A row run closes the palette first. Every word of the
-- query must match. Reads deck.view.actions, .workspaces, .sessions, .docs, .files and .tools.
-- A theme action reloads the VM. Retain its action key, never a query, payload or path.
local PAGE = 60
local DESK = {
	{title = "Next needing you", action = "next_needing_you"},
	{title = "Deck: every session", action = "show_no_session"},
	{title = "Atlas", action = "set_home", args = {open = true}},
	{title = "Settings", action = "set_focus", args = {widget = "settings"}},
	{title = "Shortcuts", action = "set_focus", args = {widget = "shortcuts"}},
	{title = "Mark all read", action = "mark_all_read"},
	{title = "Split right", action = "split_pane", args = {direction = "right"}},
	{title = "Split down", action = "split_pane", args = {direction = "down"}},
	{title = "Zoom pane", action = "zoom_pane"},
	{title = "Equalize panes", action = "equalize_panes"},
	{title = "Usage", action = "set_focus", args = {widget = "usage"}},
	{title = "Refresh usage", action = "refresh_usage"},
	{title = "Rescan projects", action = "rescan"},
}

local function matches(q, s)
	if q == "" then return true end
	s = (s or ""):lower()
	for w in q:gmatch("%S+") do
		if not s:find(w, 1, true) then return false end
	end
	return true
end

local function results(p, st)
	local out, projects, secondary = {}, {}, {}
	local query = st.query:lower()
	local function add(key, label, group, icon, act, disabled, detail)
		local recent = query == "" and key == st.recent and not disabled
		local direct = matches(query, label)
		if not direct and (not detail or not matches(query, label .. " " .. detail)) then return end
		local row = {key = key, label = label, group = group, icon = icon, act = act, disabled = disabled, detail = detail}
		if not direct then secondary[#secondary + 1] = row
		elseif recent then table.insert(out, 1, row)
		else out[#out + 1] = row end
	end
	if query:sub(1, 1) == "@" or query:sub(1, 1) == ":" then
		local prefix = query:sub(1, 1)
		query = query:sub(2)
		local function jump(key, label, line)
			if p.tab > 0 and line and line > 0 and line <= 2147483647 then
				add(key, label, "Line " .. line, "file", deck.act("goto", {tab_id = p.tab, line = line}))
			end
		end
		if prefix == "@" then
			for i, x in ipairs(p.symbols) do jump("symbol:" .. i, x.name, x.line) end
		elseif query:match("^%d+$") then jump("line", "Go to line " .. query, tonumber(query)) end
		return out
	end
	if query == "" or p.web then
		local function quick(key, title, icon, act)
			add("quick:" .. key, title, "Action", icon, act)
		end
		local settings = deck.act("set_focus", {widget = "settings"})
		local library = deck.act("set_focus", {widget = "settings_tools"})
		quick("instructions", "Shared instructions", "file", deck.act("set_focus", {widget = "settings_instructions"}))
		quick("library", "Tool library", "file_package", library)
		quick("new", "New session", "plus", deck.act("set_focus", {widget = "picker"}))
		if p.web then quick("chat", "New chat", "chat", nil) end
		quick("dock", "Create Dry Dock", "anchor", deck.act("set_focus", {widget = "dry_dock"}))
		quick("inbox", "Atlas inbox", "file_agent", p.live and {kind = "native", action = "atlas_tab_inbox"} or deck.act("set_home", {open = true}))
		quick("bridge", "The Bridge · Sessions", "file_shell", deck.act("set_left_tab", {tab = "sessions"}))
		quick("crew", "Crew · Subagent profiles", "file_agent", deck.act("set_focus", {widget = "settings_crew"}))
		quick("log", "Ship’s Log · Atlas activity", "clock", p.live and {kind = "native", action = "atlas_tab_history_safety"} or deck.act("set_home", {open = true}))
		quick("settings", "Settings", "sliders", settings)
		quick("folder", "Open folder…", "folder_open", not p.web and {kind = "native", action = "add_project"} or nil)
		quick("jobs", "All jobs", "clock", deck.act("set_left_tab", {tab = "all_jobs", keep_layout = true}))
		quick("tools", "All workspace tools", "deck", deck.act("set_left_tab", {tab = "inventory", keep_layout = true}))
		quick("deck", "Deck", "deck", deck.act("show_no_session"))
	end
	if p.app_session then
		add("quick:app", "New app tab…", "Action", "deck", deck.act("app_declared", {session = p.app_session}))
	end
	for _, pr in ipairs(p.projects) do projects[pr.id] = pr.group == "chats" and "Chats" or (pr.name ~= "" and pr.name) or pr.label end
	for _, s in ipairs(p.sessions) do
		if not s.home then
			add("session:" .. s.id, (s.title ~= "" and s.title) or "Untitled session", "Session", "chat",
				deck.act("focus_session", {session = s.id}), false, projects[s.project])
		end
	end
	local function saved()
		for _, list in ipairs({p.history, p.chats}) do
			for _, s in ipairs(list) do
				add("session:" .. s.id, (s.title or "") ~= "" and s.title or "Untitled session", "Session", "chat",
					deck.act("open_session", {project_id = s.project_id, pi_session_id = s.resume_id or s.id}), s.gone, projects[s.project_id])
			end
		end
	end
	if query ~= "" then saved() end
	for _, d in ipairs(p.docs) do
		add("file:" .. d.tab, (d.name ~= "" and d.name) or d.title, "File", "file", deck.act("focus_tab", {tab_id = d.tab}))
	end
	for _, e in ipairs(p.entries) do
		if not e.dir then add("path:" .. (e.rel or e.name), e.name, "File", "file", deck.act("open_file", {path = e.path}), false, e.rel) end
	end
	for _, pr in ipairs(p.projects) do
		if pr.group ~= "chats" then
			add("project:" .. pr.id, projects[pr.id], "Project", "folder", deck.act("select_project", {project_id = pr.id}), pr.missing, pr.cwd)
		end
	end
	if p.live then
		for _, a in ipairs(p.actions) do
			add("action:" .. a.id, a.title, "Action", "play", {action = a.id, kind = "native"}, a.enabled == false, a.shortcut)
		end
	else
		for i, a in ipairs(DESK) do add("desk:" .. i, a.title, "Action", "play", deck.act(a.action, a.args)) end
	end
	for _, a in ipairs(p.mod_actions) do
		add("mod:" .. a.mod .. ":" .. a.id, a.title, "Action", "file_package", deck.act("mod.action", {mod_id = a.mod, action_id = a.id}), false, a.mod)
	end
	if query == "" then saved() end
	for _, row in ipairs(secondary) do out[#out + 1] = row end
	return out
end

local function run(r)
	if not r.act then return ui.intent("form", {key = r.key}) end
	return ui.intent("run", {act = r.act, recent = (r.key:match("^action:") or r.key:match("^quick:")) and r.key or nil})
end

local function view(p, st, compact)
	if st.form == "quick:chat" then return ui.column{key = "form", ui.use("deckhand.picker", {key = "chat_controls"})} end
	if st.form == "quick:folder" then
		return ui.field{key = "path", placeholder = "Absolute folder path on this Mac · Enter to add project", w = "grow", on_submit = ui.intent("add")}
	end
	local rows, first = {}, nil
	local found = results(p, st)
	local pages = math.max(1, math.ceil(#found / PAGE))
	local page = math.min(st.page or 1, pages)
	for i = (page - 1) * PAGE + 1, math.min(#found, page * PAGE) do
		local r = found[i]
		if not first and not r.disabled then first = r end
		local selected = first == r
		rows[#rows + 1] = ui.menu_item{key = r.key, w = compact and "grow" or 492, pad = {0, 10}, h = 34, selected = selected, bg = selected and "sel" or "pop", disabled = r.disabled,
			on_press = not r.disabled and run(r) or nil,
			ui.icon{key = "icon", name = r.icon, fg = "hi"},
			ui.text{key = "title", r.label, w = "grow", clip = true, weight = selected and "semibold" or nil},
			(r.detail or "") ~= "" and ui.text{key = "detail", r.detail, max_w = 156, clip = true, tone = "muted"} or false,
			ui.text{key = "type", r.group, tone = "muted"},
		}
	end
	return ui.focus_group{key = "palette", nav = "vertical", w = compact and "grow" or 498, gap = 10, role = "region",
		ui.field{key = "query", icon = "search", value = st.query, placeholder = "Search sessions, projects, files and actions", w = "grow", h = 40, bg = "bg_field", border = "hi",
			on_change = ui.intent("query"), on_submit = first and run(first) or nil},
		#rows > 0 and ui.scroll{key = "results", w = compact and "grow" or 498, role = "menu", max_h = compact and 340 or 420, gap = 1, table.unpack(rows)}
			or ui.text{key = "empty", "Nothing matches", pad = 12, tone = "muted"},
		pages > 1 and ui.row{key = "pages", gap = 6, align = "center",
			ui.button{key = "prev", label = "Previous", h = 25, disabled = page == 1, on_press = page > 1 and ui.intent("page", {index = page - 1}) or nil},
			ui.text{key = "page", page .. " / " .. pages, tone = "muted", w = "grow"},
			ui.button{key = "next", label = "Next", h = 25, disabled = page == pages, on_press = page < pages and ui.intent("page", {index = page + 1}) or nil}} or false,
		ui.separator{key = "line"},
		ui.text{key = "hint", "↑ ↓ Navigate   ↵ Open   Esc Close", tone = "muted"},
	}
end

return ui.component{
	id = "deckhand.palette",
	state = {schema = 1, defaults = {query = "", recent = ""}, persist = {"recent"}},
	select = function(v)
		local ws, ss, dv, tl, av, fv = v.workspaces or {}, v.sessions or {}, v.docs or {}, v.tools or {}, v.actions or {}, v.files or {}
		local status, tabs = v.status or {}, v.tabs or {}
		local tab, session = status.active_tab or 0, status.current_session or 0
		local editor
		for _, x in ipairs(tabs.items or {}) do if x.id == tab and x.kind == "editor" then editor = tab; break end end
		local local_apps = session ~= 0 and (status.machine or 0) == 0 and not tabs.files_only and not ss.global_view and (v.client or {}).platform ~= "web"
		return {projects = ws.items or {}, sessions = ss.open or {}, history = ss.history or {}, chats = ss.chat_history or {},
			app_session = local_apps and session or nil,
			docs = dv.items or {}, mod_actions = tl.actions or {},
			tab = editor or 0, symbols = editor and fv.outline_symbols or {}, web = (v.client or {}).platform == "web",
			live = av.live == true, actions = av.items or {}, entries = fv.entries or {}}
	end,
	render = function(p, st) return view(p, st, false) end,
	compact = function(p, st) return view(p, st, true) end,
	intents = {
		query = function(st, a) st.query, st.page = a.value or "", nil end,
		page = function(st, a) st.page = a.index end,
		form = function(st, a) st.form = a.key end,
		add = function(st, a)
			if (a.value or "") == "" then return end
			deck.actions.dispatch(deck.act("add_project", {cwd = a.value}))
			deck.actions.dispatch(deck.act("set_focus", {widget = "picker"}))
		end,
		-- a row: the palette closes, then what it names runs (an action that opens a dialog of its
		-- own keeps the focus it sets)
		run = function(st, a)
			st.query, st.page = "", nil
			if a.recent then st.recent = a.recent end
			deck.actions.dispatch(deck.act("set_focus", {widget = a.act.action == "select_project" and "picker" or ""}))
			if type(a.act) == "table" then deck.actions.dispatch(a.act) end
		end,
	},
}
