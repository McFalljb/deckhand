-- deckhand.bridge: The Bridge's header (W09 D01/D02; workspace.navigator, above the Dry Docks and
-- the session list deckhand.sidebar). What needs the user across every session (waiting,
-- approvals, questions, errors, unread: counts only, never a wall of question cards), Next, and
-- the quick actions: New Session (deckhand.picker), New Dry Dock, Open Folder, Search
-- (deckhand.palette), Fleet / Deck / Peek (deckhand.fleet), Usage (deckhand.usage), Atlas,
-- Settings and the bell (deckhand.notifications). The overlays are placed in line under the
-- header while open (each its own ui.use instance). Other components extend workspace.navigator
-- beside it. Reads deck.view.attention and deck.view.notifications only: opening a session never
-- re-renders it. Compact (a phone): a drawer: one row (counts, Next, Menu) that opens the actions.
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

local function header(p, st)
	local total = p.waiting + p.approvals + p.questions + p.errors
	return ui.row{key = "header", align = "center", gap = 6,
		ui.text{key = "title", "Bridge", weight = "semibold", role = "heading"},
		ui.spacer{key = "gap", grow = 1},
		ui.button{key = "next", label = "Next", disabled = total == 0, on_press = deck.act("next_needing_you")},
	}
end

return ui.component{
	id = "deckhand.bridge",
	slot = "workspace.navigator",
	order = -20, -- first: its header and actions never shift the session rows' focus order
	state = {schema = 1, defaults = {open = "", path = "", drawer = false}},
	select = function(v)
		local a, n = v.attention or {}, v.notifications or {}
		return {waiting = a.waiting or 0, approvals = #(a.confirmations or {}), questions = a.questions or 0,
			errors = a.errors or 0, unread = n.unread or 0}
	end,
	render = function(p, st, ctx)
		return ui.column{key = "bridge", gap = 6, pad = {8, 6}, role = "navigation",
			header(p, st),
			ui.row{key = "counts", gap = 4, wrap = true, table.unpack(counts(p))},
			actions(p, st),
			overlay(st),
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
		}
	end,
	intents = {
		open = function(st, a) st.open = (st.open == a.id) and "" or (a.id or "") end,
		path = function(st, a) st.path = a.value or "" end,
		drawer = function(st) st.drawer = not st.drawer end,
	},
}
