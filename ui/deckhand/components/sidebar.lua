-- deckhand.sidebar: the navigator's open sessions (workspace.navigator). It reads only
-- deck.view.workspaces and deck.view.sessions, so nothing else (a terminal printing, a job
-- finishing, a notification) re-renders it.
return ui.component{
	id = "deckhand.sidebar",
	slot = "workspace.navigator",
	state = {schema = 1, defaults = {collapsed = false}, persist = {"collapsed"}},
	select = function(v)
		local ws, ss = v.workspaces or {}, v.sessions or {}
		return {projects = ws.items or {}, open = ss.open or {}, current = ss.current or 0}
	end,
	render = function(p, st, ctx)
		local rows = {}
		for _, s in ipairs(p.open) do
			if not s.home then
				rows[#rows + 1] = ui.tree_item{
					key = "session:" .. s.id,
					label = (s.title ~= nil and s.title ~= "") and s.title or "Untitled session",
					selected = s.id == p.current,
					on_press = deck.act("focus_session", {session = s.id}),
				}
			end
		end
		return ui.column{key = "sidebar", grow = 1, pad = {8, 6}, gap = 2,
			ui.row{key = "header", align = "center",
				ui.text{key = "title", "Sessions", weight = "semibold", fg = "muted"},
				ui.spacer{key = "gap", grow = 1},
				ui.button{key = "collapse", label = st.collapsed and "Show" or "Hide", on_press = ui.intent("toggle")},
			},
			(not st.collapsed) and ui.tree{key = "sessions", label = "Open sessions", table.unpack(rows)} or nil,
		}
	end,
	compact = function(p, st, ctx)
		local tabs = {}
		for _, s in ipairs(p.open) do
			if not s.home then
				tabs[#tabs + 1] = ui.tab{key = "session:" .. s.id, label = (s.title ~= nil and s.title ~= "") and s.title or "Untitled",
					active = s.id == p.current, on_press = deck.act("focus_session", {session = s.id})}
			end
		end
		return ui.tabs{key = "sessions", table.unpack(tabs)}
	end,
	intents = {
		toggle = function(st) st.collapsed = not st.collapsed end,
	},
}
