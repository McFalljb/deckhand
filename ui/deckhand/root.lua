-- deckhand.root: the stock shell (W09 D01). Five slots other components extend
-- (workspace.navigator: deckhand.bridge, the Dry Docks and deckhand.sidebar; workspace.work:
-- deckhand.work's modes and tab strip; workspace.inspector: deckhand.inspector; workspace.overlay
-- for a mod's layer) around the current session's panes. Each pane's active tab is a ui.surface
-- (terminal, editor, browser, app, markdown, diff): Odin owns its pixels, input, clipping and
-- lifetime; Lua never sees its text. A tab is shown by exactly one interactive surface (a zoomed
-- pane hides the others); the focused one is keyed "terminal" when it is a terminal.
-- The compact profile (a phone) stacks the same slots around one visible tab. Reads
-- deck.view.status, .panes and .tabs: nothing a notification, a job or a session list changes.
local SURFACE = {shell = "terminal", pi = "terminal", claude = "terminal", editor = "editor", browser = "browser",
	app = "app", markdown = "markdown", changes = "diff"}

local function surface(p, tab, focused, i)
	local t = p.tabs[tab]
	local kind = SURFACE[t and t.kind or "shell"]
	if kind == nil then
		return ui.column{key = "pane:" .. i, grow = 1, align = "center", justify = "center",
			ui.text{key = "other", (t and t.title or "Tab") .. " is drawn by its own view", tone = "muted"}}
	end
	local key = focused and (kind == "terminal" and "terminal" or kind) or ("pane:" .. i)
	return ui.surface{key = key, kind = kind, view = "tab:" .. tab, grow = 1, min_w = 200, min_h = 120}
end

local function panes(p, compact)
	if p.tab == 0 then
		return ui.column{key = "no_session", grow = 1, ui.use("deckhand.welcome", {key = "welcome"})}
	end
	local list = p.panes
	if compact or #list < 2 or p.zoomed ~= 0 then
		return surface(p, p.tab, true, 0) -- one pane on screen: the focused tab's
	end
	local leaves = {}
	for i, pane in ipairs(list) do
		if pane.active ~= 0 then leaves[#leaves + 1] = surface(p, pane.active, pane.active == p.tab, pane.id) end
	end
	return ui.split{key = "panes", grow = 1, ratio_key = "session:" .. p.session, table.unpack(leaves)}
end

return ui.component{
	id = "deckhand.root",
	select = function(v)
		local st, pv, tv = v.status or {}, v.panes or {}, v.tabs or {}
		local cur = st.current_session or 0
		local list, zoomed = {}, 0
		for _, s in ipairs(pv.sessions or {}) do
			if s.session == cur then list, zoomed = s.panes or {}, s.zoomed or 0 end
		end
		table.sort(list, function(a, b) return (a.slot or 0) < (b.slot or 0) end)
		local tabs = {}
		for _, t in ipairs(tv.items or {}) do
			if t.session == cur then tabs[t.id] = {kind = t.kind, title = t.title} end
		end
		return {tab = st.active_tab or 0, session = cur, panes = list, zoomed = zoomed, tabs = tabs}
	end,
	render = function(p, st, ctx)
		return ui.stack{key = "desk", grow = 1,
			ui.row{key = "shell", grow = 1, bg = "bg", role = "main",
				ui.slot("workspace.navigator", {key = "navigator", w = 300, bg = "rail", border = "line",
					fallback = ui.text{"No navigator", tone = "muted"}}),
				ui.column{key = "work", grow = 1,
					ui.use("deckhand.handoff", {key = "handoff"}),
					ui.slot("workspace.work", {key = "work.bar"}),
					panes(p, false),
				},
				ui.slot("workspace.inspector", {key = "inspector", w = 320, bg = "rail", border = "line"}),
			},
			ui.slot("workspace.overlay", {key = "overlay"}),
		}
	end,
	compact = function(p, st, ctx)
		return ui.column{key = "shell", grow = 1, bg = "bg", role = "main",
			ui.slot("workspace.navigator", {key = "navigator"}),
			ui.use("deckhand.handoff", {key = "handoff"}),
			ui.slot("workspace.work", {key = "work.bar"}),
			panes(p, true),
			ui.slot("workspace.inspector", {key = "inspector"}),
			ui.slot("workspace.overlay", {key = "overlay"}),
		}
	end,
}
