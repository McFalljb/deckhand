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
	{title = "Usage", action = "set_focus", args = {widget = "usage"}},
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
	local out, projects, sessions = {}, {}, {}
	local function add(key, label, group, icon, detail, act, shortcut, disabled)
		if #out < 40 and matches(st.query, label) then
			out[#out + 1] = {key = key, label = label, group = group, icon = icon, detail = detail, act = act, shortcut = shortcut, disabled = disabled}
		end
	end
	for _, pr in ipairs(p.projects) do projects[pr.id] = (pr.name ~= "" and pr.name) or pr.label end
	for _, s in ipairs(p.sessions) do
		sessions[s.id] = projects[s.project]
		if not s.home then
			add("session:" .. s.id, (s.title ~= "" and s.title) or "Untitled session", "Sessions", "chat", sessions[s.id] or "Session",
				deck.act("focus_session", {session = s.id}))
		end
	end
	for _, d in ipairs(p.docs) do
		add("file:" .. d.tab, (d.name ~= "" and d.name) or d.title, "Open files", "file", sessions[d.session], deck.act("focus_tab", {tab_id = d.tab}))
	end
	if p.live then
		for _, a in ipairs(p.actions) do
			add("action:" .. a.id, a.title, "Actions", "play", a.detail, {action = a.id, kind = "native"}, a.shortcut, a.enabled == false)
		end
	else
		for i, a in ipairs(DESK) do add("desk:" .. i, a.title, "Actions", "play", nil, deck.act(a.action, a.args)) end
	end
	for _, a in ipairs(p.mod_actions) do
		add("mod:" .. a.mod .. ":" .. a.id, a.title, "Mods", "file_package", a.mod, deck.act("mod.action", {mod_id = a.mod, action_id = a.id}))
	end
	for _, pr in ipairs(p.projects) do
		add("project:" .. pr.id, projects[pr.id], "Projects", "folder", pr.cwd, deck.act("select_project", {project_id = pr.id}))
	end
	for _, e in ipairs(p.entries) do
		if not e.dir then add("path:" .. (e.rel or e.name), e.name, "Files", "file", e.rel, deck.act("open_file", {path = e.path})) end
	end
	return out
end

local function view(p, st, compact)
	local rows, first, group = {}, nil, nil
	for _, r in ipairs(results(p, st)) do
		if not first and not r.disabled then first = r end
		local selected = first == r
		local hint = (r.shortcut or "") ~= "" and r.shortcut or (selected and "Enter" or nil)
		-- Keep every result a direct, activatable child of results. Section labels don't
		-- consume a result index or a keyboard stop.
		rows[#rows + 1] = ui.menu_item{key = r.key, pad = {0, 1}, selected = selected, bg = "pop", disabled = r.disabled,
			on_press = not r.disabled and ui.intent("run", {act = r.act}) or nil,
			ui.column{key = "item", w = "grow",
				group ~= r.group and ui.text{key = "section", r.group:upper(), weight = "medium", tone = "muted", pad = {9, 9, 5, 9}} or false,
				ui.row{key = "row", gap = 10, pad = {7, 9}, bg = selected and "sel" or nil, radius = "radius.md",
					ui.icon{key = "icon", name = r.icon, fg = selected and "hi" or "muted", disabled = r.disabled},
					ui.column{key = "copy", w = "grow", gap = 2,
						ui.text{key = "title", r.label, clip = true, weight = selected and "semibold" or nil},
						(r.detail or "") ~= "" and ui.text{key = "detail", r.detail, clip = true, tone = "muted", disabled = r.disabled} or false,
					},
					hint and ui.badge{key = "hint", hint, tone = selected and "accent" or "muted", disabled = r.disabled} or false,
				},
			},
		}
		group = r.group
	end
	return ui.focus_group{key = "palette", nav = "vertical", w = compact and "grow" or (p.live and 548 or 498), gap = 6, role = "region",
		-- An unkeyed layout row keeps the field at deckhand.palette/query.
		ui.row{key = "", gap = 9,
			ui.icon{key = "search", name = "search", tone = "muted"},
			ui.field{key = "query", value = st.query, placeholder = "Search sessions, files and actions", w = "grow", h = 34, bg = "bg_field",
				on_change = ui.intent("query"), on_submit = first and ui.intent("run", {act = first.act}) or nil},
			ui.badge{key = "esc", "Esc", tone = "muted"},
		},
		#rows > 0 and ui.scroll{key = "results", role = "menu", max_h = compact and 340 or 412, gap = 2, table.unpack(rows)}
			or ui.text{key = "empty", "Nothing matches", pad = 12, tone = "muted"},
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
