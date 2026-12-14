-- deckhand.palette: the command palette (W09 D03; placed by the Bridge's Search, ⌘K, ⌘P). One
-- query over the actions (in the window: every action of its action table, deck.view.actions,
-- each a window action it runs as a click on it; elsewhere, or before that table is read, the
-- Desk's own rows), the mods' palette actions, the open sessions, the open files, the projects
-- and the project's files (deck.view.files.entries: the window's only, never a browser's), any of
-- which it opens; Enter runs the first. A row run closes the palette first. Every word of the
-- query must match. Reads deck.view.actions, .workspaces, .sessions, .docs, .files and .tools.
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
	{title = "Refresh usage", action = "refresh_usage"},
	{title = "Rescan projects", action = "rescan"},
}

local function matches(q, s)
	q = (q or ""):lower()
	s = (s or ""):lower()
	if q:match("^%s*$") then return true end
	for w in q:gmatch("%S+") do
		if not s:find(w, 1, true) then return false end
	end
	return true
end

local function results(p, st)
	local out = {}
	local function add(key, label, desc, act, disabled)
		if #out < 40 and matches(st.query, label .. " " .. desc) then
			out[#out + 1] = {key = key, label = label, desc = desc, act = act, disabled = disabled}
		end
	end
	for _, s in ipairs(p.sessions) do
		if not s.home then add("session:" .. s.id, (s.title ~= "" and s.title) or "Untitled session", "Session", deck.act("focus_session", {session = s.id})) end
	end
	for _, d in ipairs(p.docs) do
		add("file:" .. d.tab, (d.name ~= nil and d.name ~= "") and d.name or d.title, "Open file", deck.act("focus_tab", {tab_id = d.tab}))
	end
	if p.live then
		-- the window's actions: one that does not apply now is listed greyed
		for _, a in ipairs(p.actions) do
			local desc = "Action"
			if (a.shortcut or "") ~= "" then desc = desc .. " · " .. a.shortcut end
			if (a.detail or "") ~= "" then desc = desc .. " · " .. a.detail end
			add("action:" .. a.id, a.title, desc, {action = a.id, kind = "native"}, a.enabled == false)
		end
	else
		for i, a in ipairs(DESK) do add("desk:" .. i, a.title, "Action", deck.act(a.action, a.args)) end
	end
	for _, a in ipairs(p.mod_actions) do
		add("mod:" .. a.mod .. ":" .. a.id, a.title, "Mod · " .. a.mod, deck.act("mod.action", {mod_id = a.mod, action_id = a.id}))
	end
	for _, pr in ipairs(p.projects) do
		add("project:" .. pr.id, (pr.name ~= "" and pr.name) or pr.label, "Project", deck.act("select_project", {project_id = pr.id}))
	end
	-- the project's files (open or not): open_file opens one (the core resolves the path)
	for _, e in ipairs(p.entries) do
		if not e.dir then add("path:" .. (e.rel or e.name), e.name, "File · " .. (e.rel or e.name), deck.act("open_file", {path = e.path})) end
	end
	return out
end

local function view(p, st, compact)
	local list = results(p, st)
	local rows = {}
	for _, r in ipairs(list) do
		rows[#rows + 1] = ui.menu_item{key = r.key, label = r.label, desc = r.desc, disabled = r.disabled,
			on_press = (not r.disabled) and ui.intent("run", {act = r.act}) or nil}
	end
	local first
	for _, r in ipairs(list) do
		if not r.disabled then first = r; break end
	end
	return ui.column{key = "palette", gap = 4, pad = 6, bg = "bg_elevated", border = "line", radius = "radius.md", role = "dialog",
		ui.field{key = "query", value = st.query, placeholder = "Search actions, sessions, projects and files",
			on_change = ui.intent("query"), on_submit = first and ui.intent("run", {act = first.act}) or nil},
		#rows > 0 and ui.menu{key = "results", table.unpack(rows)} or ui.text{key = "empty", "Nothing matches", tone = "muted"},
	}
end

return ui.component{
	id = "deckhand.palette",
	state = {schema = 1, defaults = {query = ""}},
	select = function(v)
		local ws, ss, dv, tl, av, fv = v.workspaces or {}, v.sessions or {}, v.docs or {}, v.tools or {}, v.actions or {}, v.files or {}
		return {projects = ws.items or {}, sessions = ss.open or {}, docs = dv.items or {}, mod_actions = tl.actions or {},
			live = av.live == true, actions = av.items or {}, entries = fv.entries or {}}
	end,
	render = function(p, st) return view(p, st, false) end,
	compact = function(p, st) return view(p, st, true) end,
	intents = {
		query = function(st, a) st.query = a.value or "" end,
		-- a row: the palette closes, then what it names runs (an action that opens a dialog of its
		-- own keeps the focus it sets)
		run = function(st, a)
			st.query = ""
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			if type(a.act) == "table" then deck.actions.dispatch(a.act) end
		end,
	},
}
