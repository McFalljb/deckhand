-- The Bridge places the navigator slot between its header and pinned footer. Its overlays
-- are dialogs, not part of the scrollable session list. Compact keeps the drawer.
local OVERLAYS = {
	{id = "picker", label = "New Session", component = "deckhand.picker"},
	{id = "dock", label = "New Dry Dock", component = "deckhand.dry_dock_create"},
	{id = "palette", label = "Search", component = "deckhand.palette"},
	{id = "fleet", label = "Fleet", component = "deckhand.fleet"},
	{id = "usage", label = "Usage", component = "deckhand.usage"},
	{id = "bell", label = "Bell", component = "deckhand.notifications"},
}

local function counts(p)
	local list = {}
	local function add(key, n, label, tone)
		if n > 0 then list[#list + 1] = ui.badge{key = key, n .. " " .. label, tone = tone, live = "polite"} end
	end
	add("waiting", p.waiting, "waiting", "waiting")
	add("approval", p.approvals, p.approvals == 1 and "approval" or "approvals", "error")
	add("questions", p.questions, p.questions == 1 and "question" or "questions", "secondary")
	add("errors", p.errors, p.errors == 1 and "error" or "errors", "error")
	add("unread", p.unread, "unread", "accent")
	return list
end

local function actions(p, st)
	local row1, row2 = {}, {}
	for i, o in ipairs(OVERLAYS) do
		local btn = ui.button{key = "open:" .. o.id, label = o.id == "bell" and ("Bell · " .. p.unread) or o.label,
			selected = st.open == o.id, on_press = ui.intent("open", {id = o.id})}
		if i <= 3 then row1[#row1 + 1] = btn else row2[#row2 + 1] = btn end
	end
	row1[#row1 + 1] = ui.button{key = "folder", label = "Open Folder", selected = st.open == "folder", on_press = ui.intent("open", {id = "folder"})}
	row2[#row2 + 1] = ui.button{key = "deck", label = "Deck", on_press = deck.act("show_no_session")}
	row2[#row2 + 1] = ui.button{key = "atlas", label = "Atlas", on_press = deck.act("set_home", {open = true})}
	row2[#row2 + 1] = ui.button{key = "settings", label = "Settings", on_press = deck.act("set_focus", {widget = "settings"})}
	return ui.column{key = "actions", gap = 4, role = "toolbar",
		ui.row{key = "primary", gap = 4, wrap = true, table.unpack(row1)},
		ui.row{key = "secondary", gap = 4, wrap = true, table.unpack(row2)},
	}
end

local function overlay(st)
	if st.open == "folder" then
		return ui.column{key = "folder", gap = 4, pad = 6, bg = "bg_panel", border = "line", radius = "radius.md",
			ui.text{key = "hint", "A folder on this machine (a typed path; never an upload)", tone = "muted"},
			ui.field{key = "path", value = st.path, placeholder = "~/code/project", on_change = ui.intent("path"),
				on_submit = st.path ~= "" and deck.act("add_project", {cwd = st.path}) or nil},
			ui.button{key = "add", label = "Open", disabled = st.path == "", on_press = st.path ~= "" and deck.act("add_project", {cwd = st.path}) or nil},
		}
	end
	for _, o in ipairs(OVERLAYS) do
		if st.open == o.id then return ui.use(o.component, {key = "overlay:" .. o.id}) end
	end
	return false
end

local function header(p)
	local total = p.waiting + p.approvals + p.questions + p.errors
	return ui.row{key = "header", h = 46, pad = {0, 12}, gap = 6,
		p.mac and ui.spacer{key = "lights", w = 72} or false,
		ui.text{key = "title", "The Bridge", weight = "semibold", role = "heading"},
		ui.spacer{key = "gap", grow = 1},
		ui.button{key = "next", label = "Next", disabled = total == 0, on_press = deck.act("next_needing_you")},
		ui.button{key = "hide_rail", icon = "sidebar_left", pad = {0, 4}, tone = "muted", on_press = deck.act("set_layout", {left_open = false})},
	}
end

local function footer(p)
	local function nav(key, icon, label, desc, action)
		return ui.button{key = key, icon = icon, label = label, desc = desc, w = "grow", h = 29,
			on_press = action or ui.intent("open", {id = key:gsub("^open:", "")})}
	end
	return ui.column{key = "actions", pad = {0, 8, 6, 8}, role = "navigation",
		ui.row{key = "projects",
			nav("open:projects", "folder", "Projects", tostring(#p.projects)),
			nav("deck", "deck", "Deck", nil, deck.act("show_no_session")),
		},
		nav("folder", "folder_open", "Open folder…"),
		nav("open:palette", "search", "Search", "⌘K"),
		ui.row{key = "machines", nav("open:fleet", "deck", "Fleet"), nav("open:bell", "bell", "Notifications", tostring(p.unread))},
		ui.row{key = "utilities", nav("open:dock", "plus", "New Dry Dock"), nav("open:usage", "clock", "Usage")},
		ui.separator{key = "settings_line"},
		nav("settings", "sliders", "Settings", "⌘,", deck.act("set_focus", {widget = "settings"})),
	}
end

local function dialog(p, st)
	if st.open == "" then return false end
	local title = "Open folder"
	for _, o in ipairs(OVERLAYS) do if o.id == st.open then title = o.label end end
	local body = overlay(st)
	if st.open == "projects" then
		local rows = {}
		for _, x in ipairs(p.projects) do
			rows[#rows + 1] = ui.menu_item{key = "project:" .. x.id, icon = "folder", label = x.label, clip = true,
				disabled = x.missing, selected = x.id == p.selected, on_press = ui.intent("project", {id = x.id})}
		end
		title = "Projects"
		body = #rows > 0 and ui.menu{key = "choices", table.unpack(rows)} or ui.text{key = "empty", "Open a folder to add a project", tone = "muted"}
	end
	return ui.dialog{key = "dialog", title = title, modal = true, w = 530, on_toggle = ui.intent("open"),
		body, ui.button{key = "close", label = "Close", on_press = ui.intent("open")}}
end

return ui.component{
	id = "deckhand.bridge",
	slot = "workspace.bridge",
	order = -20, -- first: its header and actions never shift the session rows' focus order
	state = {schema = 1, defaults = {open = "", path = "", drawer = false}},
	select = function(v)
		local a, n, ws = v.attention or {}, v.notifications or {}, v.workspaces or {}
		return {mac = (v.client or {}).platform == "macos", projects = ws.items or {}, selected = ws.selected,
			waiting = a.waiting or 0, approvals = #(a.confirmations or {}), questions = a.questions or 0,
			errors = a.errors or 0, unread = n.unread or 0}
	end,
	render = function(p, st, ctx)
		local c = counts(p)
		return ui.column{key = "bridge", grow = 1, role = "navigation",
			header(p), ui.separator{key = "header_line"},
			ui.row{key = "primary", pad = {10, 12, 6, 12}, gap = 8,
				ui.button{key = "open:picker", label = "New…", icon = "plus", grow = 1, h = 32, justify = "center",
					bg = "pop", border = "line", radius = "radius.md", weight = "semibold", on_press = ui.intent("open", {id = "picker"})},
				ui.button{key = "atlas", label = "Atlas", icon = "file_agent", grow = 1, h = 32, justify = "center",
					bg = "pop", border = "line", radius = "radius.md", fg = "purple", on_press = deck.act("set_home", {open = true}),
					p.unread > 0 and ui.badge{key = "unread", tostring(p.unread), fg = "purple"} or false},
			},
			(#c > 1 or (#c == 1 and p.unread == 0)) and ui.row{key = "counts", gap = 4, pad = {0, 12, 6, 12}, wrap = true, table.unpack(c)} or false,
			ui.slot("workspace.navigator", {key = "sessions_slot", grow = 1}),
			footer(p),
			dialog(p, st),
		}
	end,
	compact = function(p, st, ctx)
		local c = counts(p)
		return ui.column{key = "bridge", gap = 4, pad = 6, role = "navigation",
			ui.row{key = "drawer", align = "center", gap = 6,
				ui.button{key = "menu", label = st.drawer and "Close" or "Bridge", on_press = ui.intent("drawer")},
				ui.row{key = "counts", gap = 4, table.unpack(c)},
				ui.spacer{key = "gap", grow = 1},
				ui.button{key = "next", label = "Next", on_press = deck.act("next_needing_you")},
			},
			st.drawer and actions(p, st) or false,
			st.drawer and overlay(st) or false,
			ui.slot("workspace.navigator", {key = "sessions_slot"}),
		}
	end,
	intents = {
		open = function(st, a) st.open = (st.open == a.id) and "" or (a.id or "") end,
		project = function(st, a)
			st.open = ""
			deck.actions.dispatch(deck.act("select_project", {project_id = a.id}))
		end,
		path = function(st, a) st.path = a.value or "" end,
		drawer = function(st) st.drawer = not st.drawer end,
	},
}
