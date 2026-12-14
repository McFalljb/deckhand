-- deckhand.root: the stock shell (W09 D01). Five slots other components extend
-- (workspace.navigator: deckhand.bridge, the Dry Docks and deckhand.sidebar; workspace.work:
-- deckhand.work's modes and tab strip; workspace.inspector: deckhand.inspector; workspace.overlay
-- for a mod's layer) around the current session's panes. Each pane's active tab is a ui.surface
-- (terminal, editor, browser, app, markdown, diff): Odin owns its pixels, input, clipping and
-- lifetime; Lua never sees its text. A tab is shown by exactly one interactive surface (a zoomed
-- pane hides the others); the focused one is keyed "terminal" when it is a terminal.
-- The panes are laid out as the core's layout tree (nested splits, each its direction and share).
-- Atlas's page (deckhand.atlas) takes the panes' place while its Home session, a pinned Atlas
-- view or focus "atlas" is up; the palette, New Session, Fleet, Usage, the bell and Edit UI open
-- as a dialog on their focus (OVERLAYS; Settings › Edit UI places Edit UI too).
-- The compact profile (a phone) stacks the same slots around one visible tab. Reads
-- deck.view.status and .panes (each pane's tab kind): nothing a notification, a job, a session
-- list or a tab's agent state, loading or comments changes. Deckhand's update bar is its own
-- component (deckhand.update_bar, reading deck.view.settings.updates), so an update offered
-- re-renders it alone.
-- macOS: the window's traffic lights sit centred in the top bar (src/native/platform_macos.m,
-- src/theme.odin TAB_STRIP_H): the navigator starts under them, so nothing it draws is covered.
local TITLEBAR_H = 40

-- The overlays a shortcut or a menu opens by focus (set_focus{widget}: ⌘K the palette, the menus'
-- New Session, Fleet, Usage, the bell, Edit UI, New Dry Dock, and the first run's Set up Deckhand):
-- a modal dialog over the desk; Esc (its toggle) gives the keyboard back to the pane. Settings
-- opens on "settings", and on "shortcuts" at its Keyboard section.
local OVERLAYS = {
	palette = {title = "Search", component = "deckhand.palette"},
	picker = {title = "New Session", component = "deckhand.picker"},
	fleet = {title = "Fleet", component = "deckhand.fleet"},
	usage = {title = "Usage", component = "deckhand.usage"},
	notifications = {title = "Notifications", component = "deckhand.notifications"},
	edit_ui = {title = "Edit UI", component = "deckhand.edit_ui"},
	setup = {title = "Set up Deckhand", component = "deckhand.setup"},
	dry_dock = {title = "New Dry Dock", component = "deckhand.dry_dock_create"},
}

local SURFACE = {shell = "terminal", pi = "terminal", claude = "terminal", editor = "editor", browser = "browser",
	app = "app", markdown = "markdown", changes = "diff"}

local function surface(p, tab, kind_name, focused, i, weight)
	local kind = SURFACE[kind_name ~= "" and kind_name or "shell"]
	if kind == nil then
		return ui.column{key = "pane:" .. i, grow = weight or 1, align = "center", justify = "center",
			ui.text{key = "other", "This tab is drawn by its own view", tone = "muted"}}
	end
	local key = focused and (kind == "terminal" and "terminal" or kind) or ("pane:" .. i)
	return ui.surface{key = key, kind = kind, view = "tab:" .. tab, grow = weight or 1, min_w = 200, min_h = 120}
end

-- The core's layout tree as nested splits: each split its direction (right: side by side; down:
-- stacked), its set_split id as the ratio key and its children's shares as grow weights.
local function layout(p, n, weight, depth, top)
	if type(n) ~= "table" or depth > 16 then return nil end
	if n.pane ~= nil then
		local pane
		for _, x in ipairs(p.panes) do if x.id == n.pane then pane = x end end
		if pane == nil or (pane.active or 0) == 0 then return nil end
		return surface(p, pane.active, pane.kind or "", pane.active == p.tab, pane.id, weight)
	end
	local share = n.per_100k and n.per_100k / 100000 or (n.per_mille or 500) / 1000
	share = math.min(math.max(share, 0.05), 0.95)
	local a, b = layout(p, n.a, share, depth + 1), layout(p, n.b, 1 - share, depth + 1)
	if a == nil then return layout(p, n.b, weight, depth + 1, top) end -- one side shows nothing: the other takes its place
	if b == nil then return layout(p, n.a, weight, depth + 1, top) end
	-- a divider the hand moved (a drag, its keys, a double-click evening it): the core's set_split,
	-- the ratio as its value (the window sends it as "ratio"), so the layout keeps it and restores it
	return ui.split{key = top and "panes" or ("split:" .. tostring(n.split)), grow = weight, dir = n.dir == "down" and "vertical" or nil,
		ratio_key = "split:" .. tostring(n.split), on_change = deck.act("set_split", {split = n.split}), a, b}
end

local function panes(p, compact)
	if p.tab == 0 then
		return ui.column{key = "no_session", grow = 1, ui.use("deckhand.welcome", {key = "welcome"})}
	end
	local list = p.panes
	if compact or #list < 2 or p.zoomed ~= 0 then
		return surface(p, p.tab, p.kind, true, 0) -- one pane on screen: the focused tab's
	end
	local tree = p.layout and layout(p, p.layout, 1, 0, true)
	if tree ~= nil then return tree end
	local leaves = {}
	for _, pane in ipairs(list) do
		if pane.active ~= 0 then leaves[#leaves + 1] = surface(p, pane.active, pane.kind or "", pane.active == p.tab, pane.id) end
	end
	return ui.split{key = "panes", grow = 1, ratio_key = "session:" .. p.session, table.unpack(leaves)}
end

local function approvals(p, key)
	local kids = {}
	for _, c in ipairs(p.confirmations) do
		kids[#kids + 1] = ui.native{key = "approve:" .. c.id, kind = "approval", ref = "confirmation:" .. c.id, label = c.summary}
	end
	if #kids == 0 then return nil end
	return ui.column{key = key, gap = 4, role = "alert", table.unpack(kids)}
end

local function overlay(p)
	local o = OVERLAYS[p.overlay]
	if o == nil then return nil end
	-- closing Set up Deckhand is its Skip (setup_sheet: it opens by itself no more)
	local close = p.overlay == "setup" and deck.act("setup_sheet", {open = false}) or deck.act("set_focus", {widget = ""})
	return ui.dialog{key = "overlay:" .. p.overlay, title = o.title, modal = true, on_toggle = close,
		ui.use(o.component, {key = p.overlay})}
end

local function N(ctor, props, ...)
	for i = 1, select("#", ...) do
		local c = select(i, ...)
		if c then props[#props + 1] = c end
	end
	return ctor(props)
end

return ui.component{
	id = "deckhand.root",
	select = function(v)
		local st, pv, av = v.status or {}, v.panes or {}, v.attention or {}
		local cur = st.current_session or 0
		local list, zoomed, tree, kind = {}, 0, nil, ""
		for _, s in ipairs(pv.sessions or {}) do
			if s.session == cur then list, zoomed, tree, kind = s.panes or {}, s.zoomed or 0, s.layout, s.active_kind or "" end
		end
		table.sort(list, function(a, b) return (a.slot or 0) < (b.slot or 0) end)
		local fw = st.focus_widget or ""
		return {
			tab = st.active_tab or 0, session = cur, panes = list, zoomed = zoomed, layout = tree, kind = kind,
			settings = fw == "settings" or fw == "shortcuts", confirmations = av.confirmations or {},
			-- ⌘B and ⌥⌘B: the navigator and the inspector (shown unless the layout says closed)
			left = st.left_open ~= false, right = st.right_open ~= false,
			-- Atlas's page stands in the work area for its Home session, a pinned Atlas view or ⌘J
			atlas = fw == "atlas" or st.home_open == true or kind == "atlas_view",
			overlay = OVERLAYS[fw] and fw or "",
			mac = (v.client or {}).platform == "macos",
		}
	end,
	render = function(p, st, ctx)
		return N(ui.column, {key = "desk", grow = 1, bg = "bg"},
			-- first in the desk: no node is before it to push, cover or hide it
			(not p.settings) and approvals(p, "approvals") or nil,
			N(ui.row, {key = "shell", grow = 1, bg = "bg", role = "main", align = "start",
					-- the navigator hidden: the work column starts under the traffic lights instead
					pad = (p.mac and not p.left) and {TITLEBAR_H, 0, 0, 0} or nil},
				p.left and ui.slot("workspace.navigator", {key = "navigator", w = 300, grow = 1, bg = "rail", border = "line",
					pad = p.mac and {TITLEBAR_H, 0, 0, 0} or nil,
					fallback = ui.text{"No navigator", tone = "muted"}}),
				ui.column{key = "work", grow = 1,
					ui.use("deckhand.update_bar", {key = "update_bar"}),
					ui.use("deckhand.handoff", {key = "handoff"}),
					ui.slot("workspace.work", {key = "work.bar"}),
					p.atlas and ui.use("deckhand.atlas", {key = "atlas"}) or panes(p, false),
				},
				p.right and ui.slot("workspace.inspector", {key = "inspector", w = 320, grow = 1, bg = "rail", border = "line"})),
			ui.slot("workspace.overlay", {key = "overlay"}),
			p.settings and ui.use("deckhand.settings", {key = "settings"}) or nil,
			overlay(p),
			(p.settings and #p.confirmations > 0) and ui.dialog{key = "approval", title = "Approval needed", modal = true,
				approvals(p, "approvals")} or nil)
	end,
	compact = function(p, st, ctx)
		return N(ui.column, {key = "desk", grow = 1, bg = "bg"},
			approvals(p, "approvals"),
			ui.column{key = "shell", grow = 1, bg = "bg", role = "main",
				ui.slot("workspace.navigator", {key = "navigator"}),
				ui.use("deckhand.update_bar", {key = "update_bar"}),
				ui.use("deckhand.handoff", {key = "handoff"}),
				ui.slot("workspace.work", {key = "work.bar"}),
				p.atlas and ui.use("deckhand.atlas", {key = "atlas"}) or panes(p, true),
				ui.slot("workspace.inspector", {key = "inspector"}),
				ui.slot("workspace.overlay", {key = "overlay"}),
			},
			p.settings and ui.use("deckhand.settings", {key = "settings"}) or nil,
			overlay(p))
	end,
}
