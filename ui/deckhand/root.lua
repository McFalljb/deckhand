-- deckhand.root: the stock shell (W09 D01). Five slots other components extend
-- (workspace.navigator: deckhand.bridge, the Dry Docks and deckhand.sidebar; workspace.work:
-- deckhand.work's modes and tab strip; workspace.inspector: deckhand.inspector; workspace.overlay
-- for a mod's layer) around the current session's panes. Each pane's active tab is a ui.surface
-- (terminal, editor, browser, app, markdown, diff): Odin owns its pixels, input, clipping and
-- lifetime; Lua never sees its text. A tab is shown by exactly one interactive surface (a zoomed
-- pane hides the others); the focused one is keyed "terminal" when it is a terminal.
-- The panes are laid out as the core's layout tree (nested splits, each its direction and share).
-- The compact profile (a phone) stacks the same slots around one visible tab. Reads
-- deck.view.status and .panes (each pane's tab kind): nothing a notification, a job, a session
-- list or a tab's agent state, loading or comments changes.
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
	local share = math.min(math.max((n.per_mille or 500) / 1000, 0.05), 0.95)
	local a, b = layout(p, n.a, share, depth + 1), layout(p, n.b, 1 - share, depth + 1)
	if a == nil then return layout(p, n.b, weight, depth + 1, top) end -- one side shows nothing: the other takes its place
	if b == nil then return layout(p, n.a, weight, depth + 1, top) end
	return ui.split{key = top and "panes" or ("split:" .. tostring(n.split)), grow = weight, dir = n.dir == "down" and "vertical" or nil,
		ratio_key = "split:" .. tostring(n.split), a, b}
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

return ui.component{
	id = "deckhand.root",
	select = function(v)
		local st, pv = v.status or {}, v.panes or {}
		local cur = st.current_session or 0
		local list, zoomed, tree, kind = {}, 0, nil, ""
		for _, s in ipairs(pv.sessions or {}) do
			if s.session == cur then list, zoomed, tree, kind = s.panes or {}, s.zoomed or 0, s.layout, s.active_kind or "" end
		end
		table.sort(list, function(a, b) return (a.slot or 0) < (b.slot or 0) end)
		return {tab = st.active_tab or 0, session = cur, panes = list, zoomed = zoomed, layout = tree, kind = kind}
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
