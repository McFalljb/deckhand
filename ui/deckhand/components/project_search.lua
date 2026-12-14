-- ⇧⌘F searches content, independently of the Explorer's file-name filter.
return ui.component{
	id = "deckhand.project_search",
	slot = "workspace.overlay",
	state = {schema = 1, defaults = {query = ""}},
	select = function(v)
		local open = (v.status or {}).focus_widget == "project_search" and (v.client or {}).platform ~= "web"
		return {open = open, results = open and (v.files or {}).search_results or {}}
	end,
	render = function(p, st, ctx)
		if not p.open then return ui.row{key = "closed", hidden = true} end
		local rows = {}
		for i, m in ipairs(p.results) do
			rows[i] = ui.tree_item{key = "match:" .. i, label = m.text, desc = m.path .. ":" .. m.line, icon = "file_code",
				on_press = ui.intent("open", {path = m.path, line = m.line})}
		end
		local close = deck.act("set_focus", {widget = ""})
		return ui.dialog{key = "search", label = "Find in project", modal = true, on_toggle = close, w = ctx.profile == "compact" and 338 or 640,
			ui.column{key = "body", gap = 10, pad = 14,
				ui.row{key = "header", gap = 6, align = "center",
					ui.text{key = "title", "Find in project", grow = 1, weight = "semibold"},
					ui.button{key = "close", icon = "close", on_press = close}},
				ui.field{key = "query", value = st.query, bg = "bg_field", placeholder = "Search file contents · case sensitive",
					on_change = ui.intent("search"), on_submit = rows[1] and ui.intent("open", {path = p.results[1].path, line = p.results[1].line}) or nil},
				ui.text{key = "count", #rows .. (#rows == 200 and "+ matches" or (#rows == 1 and " match" or " matches")), tone = "muted"},
				ui.scroll{key = "results", max_h = 340, ui.tree{key = "matches", label = "Matches", table.unpack(rows)}},
			},
		}
	end,
	intents = {
		search = function(st, a)
			st.query = a.value or ""
			deck.actions.dispatch({kind = "native", action = "search_project", args = {text = st.query}})
		end,
		open = function(st, a)
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			deck.actions.dispatch(deck.act("open_file", a))
		end,
	},
}
