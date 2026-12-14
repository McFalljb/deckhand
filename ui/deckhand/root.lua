-- deckhand.root: the stock shell (W02's minimal root, W06's desk). Three slots other components
-- extend (workspace.navigator, workspace.work, workspace.inspector), the current session's tab
-- strip, and its panes: each pane's tab as a ui.surface (a terminal, an editor...; Odin owns its
-- pixels, input, clipping and lifetime; Lua never sees its text), two or more panes side by side in
-- a split. Settings (deckhand.settings) opens over the desk when it has the keyboard
-- (status.focus_widget == "settings"); a pending confirmation is the protected native approval at
-- the very top of the desk (nothing above it to move or cover it), and over Settings while that is
-- open. The compact profile (a phone) stacks the same slots around the focused tab's surface.
--
-- Reads status, tabs, panes and attention only (never sessions or notifications: the sidebar's
-- and the inspector's), so a session opening re-renders the sidebar alone.

local SURFACE = {
	shell = "terminal", pi = "terminal", claude = "terminal", editor = "editor",
	markdown = "markdown", changes = "diff", browser = "browser", app = "app",
}

local function surface(tab, key)
	local kind = SURFACE[tab.kind] or "terminal"
	return ui.surface{key = key or (kind == "terminal" and "terminal" or kind), kind = kind,
		view = "tab:" .. tab.id, grow = 1, min_w = 200, min_h = 120}
end

local function empty()
	return ui.column{key = "empty", grow = 1, align = "center", justify = "center",
		ui.text{"No session open", tone = "muted"},
	}
end

-- the focused tab alone (one pane, a zoomed one, or a phone)
local function focused(p)
	if p.tab == 0 then return empty() end
	return surface(p.tabs[p.tab] or {id = p.tab, kind = "shell"}, "terminal")
end

-- two or more panes: each its active tab, side by side (nested splits past two)
local function panes(p, i)
	local pane = p.panes[i]
	local tab = p.tabs[pane.active] or {id = pane.active, kind = "shell"}
	local cell = ui.column{key = "pane:" .. pane.id, grow = 1, surface(tab, "surface")}
	if i == #p.panes then return cell end
	return ui.split{key = "split:" .. pane.id, dir = "row", ratio_key = "panes:" .. p.session .. ":" .. pane.id, grow = 1,
		cell, panes(p, i + 1)}
end

local function strip(p)
	local items = {}
	for _, t in ipairs(p.order) do
		items[#items + 1] = ui.tab{key = "tab:" .. t.id, label = (t.title ~= nil and t.title ~= "") and t.title or t.kind,
			active = t.id == p.tab, on_press = deck.act("focus_tab", {tab_id = t.id})}
	end
	if #items == 0 then return nil end
	return ui.tabs{key = "tabs", label = "Tabs", table.unpack(items)}
end

local function approvals(p, key)
	local kids = {}
	for _, c in ipairs(p.confirmations) do
		kids[#kids + 1] = ui.native{key = "approve:" .. c.id, kind = "approval", ref = "confirmation:" .. c.id, label = c.summary}
	end
	if #kids == 0 then return nil end
	return ui.column{key = key, gap = 4, role = "alert", table.unpack(kids)}
end

-- a node whose optional children may be nil: the nils are dropped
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
		local st, tv, pv, av = v.status or {}, v.tabs or {}, v.panes or {}, v.attention or {}
		local session = st.current_session or 0
		local tabs, order = {}, {}
		for _, t in ipairs(tv.items or {}) do
			if t.session == session then
				tabs[t.id] = t
				order[#order + 1] = t
			end
		end
		local list = {}
		for _, s in ipairs(pv.sessions or {}) do
			if s.session == session and (s.zoomed or 0) == 0 then
				for _, pane in ipairs(s.panes or {}) do
					if (pane.active or 0) ~= 0 then list[#list + 1] = pane end
				end
			end
		end
		table.sort(list, function(a, b) return (a.slot or 0) < (b.slot or 0) end)
		return {
			tab = st.active_tab or 0, session = session, tabs = tabs, order = order,
			panes = #list >= 2 and list or {}, settings = st.focus_widget == "settings",
			confirmations = av.confirmations or {},
		}
	end,
	render = function(p, st, ctx)
		local work = #p.panes >= 2 and panes(p, 1) or focused(p)
		return N(ui.column, {key = "desk", grow = 1, bg = "bg"},
			-- first in the desk: no node is before it to push, cover or hide it
			(not p.settings) and approvals(p, "approvals") or nil,
			-- the tab strip spans the desk, ahead of the navigator in the tree: a session row
			-- added there never renumbers the tabs' actions (no patch for them)
			strip(p),
			N(ui.row, {key = "shell", grow = 1, bg = "bg", role = "main", align = "start"},
				ui.slot("workspace.navigator", {key = "navigator", w = 300, grow = 1, bg = "rail", border = "line",
					fallback = ui.text{"No navigator", tone = "muted"}}),
				ui.column{key = "work", grow = 1,
					ui.slot("workspace.work", {key = "work.bar"}),
					work,
				},
				ui.slot("workspace.inspector", {key = "inspector", w = 320, grow = 1, bg = "rail", border = "line"})),
			p.settings and ui.use("deckhand.settings", {key = "settings"}) or nil,
			-- over Settings (declared after it: painted above it)
			(p.settings and #p.confirmations > 0) and ui.dialog{key = "approval", title = "Approval needed", modal = true,
				approvals(p, "approvals")} or nil)
	end,
	compact = function(p, st, ctx)
		return N(ui.column, {key = "desk", grow = 1, bg = "bg"},
			approvals(p, "approvals"),
			ui.column{key = "shell", grow = 1, bg = "bg", role = "main",
				ui.slot("workspace.navigator", {key = "navigator", h = 48}),
				focused(p),
				ui.slot("workspace.inspector", {key = "inspector"}),
			},
			p.settings and ui.use("deckhand.settings", {key = "settings"}) or nil)
	end,
}
