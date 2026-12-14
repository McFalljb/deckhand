-- The desktop shell owns the rails, status bar and host overlays. deckhand.bridge places the
-- navigator between its actions and footer. deckhand.work places exactly one canvas under the
-- mode switcher: the session panes, Atlas, IDE, Jobs or Tools.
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
		local panes, zoomed = 0, false
		for _, x in ipairs(pv.sessions or {}) do
			if x.session == cur then panes, zoomed = #(x.panes or {}), (x.zoomed or 0) ~= 0 end
		end
		local ws, project, machine = v.workspaces or {}, "", "This Mac"
		for _, x in ipairs(ws.items or {}) do
			if x.id == (st.session_project or ws.selected) then project = x.label or "" end
		end
		for _, x in ipairs(ws.machines or {}) do if x.no == st.machine then machine = x.name end end
		local fw = st.focus_widget or ""
		return {
			address = machine .. (project ~= "" and " · " .. project or ""),
			status = zoomed and "Zoomed" or (panes > 1 and panes .. " panes" or (cur == 0 and "No session" or "Connected")),
			settings = fw == "settings" or fw == "shortcuts", confirmations = av.confirmations or {},
			-- ⌘B and ⌥⌘B: the navigator and the inspector (shown unless the layout says closed)
			left = st.left_open ~= false, right = st.right_open ~= false,
			overlay = OVERLAYS[fw] and fw or "",
		}
	end,
	render = function(p, st, ctx)
		return N(ui.column, {key = "desk", w = "100%", h = "100%", bg = "bg"},
			-- first in the desk: no node is before it to push, cover or hide it
			(not p.settings) and approvals(p, "approvals") or nil,
			N(ui.row, {key = "shell", grow = 1, bg = "bg", role = "main", align = "start"},
				p.left and ui.slot("workspace.bridge", {key = "navigator", w = 310, grow = 1, bg = "rail"}),
				p.left and ui.separator{key = "left_line"},
				ui.column{key = "work", grow = 1, bg = "bg",
					ui.use("deckhand.update_bar", {key = "update_bar"}),
					ui.use("deckhand.handoff", {key = "handoff"}),
					ui.slot("workspace.work", {key = "work.bar", grow = 1}),
					ui.separator{key = "status_line"},
					ui.row{key = "status", h = 28, pad = {4, 14}, gap = 8, bg = "rail", tone = "muted",
						ui.text{key = "address", p.address, tone = "muted", clip = true},
						ui.text{key = "state", p.status, tone = "muted"},
					},
				},
				p.right and ui.separator{key = "right_line"},
				p.right and ui.slot("workspace.inspector", {key = "inspector", w = 318, grow = 1, bg = "rail"})),
			ui.slot("workspace.overlay", {key = "overlay"}),
			p.settings and ui.use("deckhand.settings", {key = "settings"}) or nil,
			overlay(p),
			(p.settings and #p.confirmations > 0) and ui.dialog{key = "approval", title = "Approval needed", modal = true,
				approvals(p, "approvals")} or nil)
	end,
	compact = function(p, st, ctx)
		return N(ui.column, {key = "desk", w = "100%", h = "100%", bg = "bg"},
			approvals(p, "approvals"),
			ui.column{key = "shell", grow = 1, bg = "bg", role = "main",
				ui.slot("workspace.bridge", {key = "navigator"}),
				ui.use("deckhand.update_bar", {key = "update_bar"}),
				ui.use("deckhand.handoff", {key = "handoff"}),
				ui.slot("workspace.work", {key = "work.bar", grow = 1}),
				ui.slot("workspace.inspector", {key = "inspector"}),
				ui.slot("workspace.overlay", {key = "overlay"}),
			},
			p.settings and ui.use("deckhand.settings", {key = "settings"}) or nil,
			overlay(p))
	end,
}
