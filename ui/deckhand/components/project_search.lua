-- ⇧⌘F searches content, independently of the Explorer's file-name filter.
local k = ui.kit
return ui.component{
	id = "deckhand.project_search",
	slot = "workspace.overlay",
	state = {schema = 1, defaults = {query = ""}},
	select = function(v)
		local open = (v.status or {}).focus_widget == "project_search"
		return {open = open, results = open and (v.files or {}).search_results or {}}
	end,
	render = function(p, st, ctx)
		if not p.open then return ui.row{key = "closed", hidden = true} end
		local rows, first = {}, nil
		for i, m in ipairs(p.results) do
			local action = ui.intent("open", {path = m.path, line = m.line})
			first = first or action
			rows[i] = k.list_row{key = "match:" .. i, label = m.text:find("%S") and m.text or "Blank line", secondary = m.path:gsub("^@%x+/", "") .. ":" .. m.line,
				secondary_elide = "middle", code = true, icon = "file_code", selected = i == 1, on_press = action}
		end
		local close = deck.act("set_focus", {widget = ""})
		local count = #rows .. (#rows == 200 and "+ matches" or (#rows == 1 and " match" or " matches"))
		return k.dialog{key = "search", label = "Find in project", on_toggle = close, w = ctx.profile == "compact" and "grow" or 530,
			ui.focus_group{key = "body", nav = "vertical", gap = 8,
				ui.field{key = "query", label = "Search file contents", icon = "search", value = st.query, min_h = 32, bg = "bg_field", border = "line_strong",
					placeholder = "Search file contents · case sensitive", on_change = ui.intent("search"), on_submit = first},
				#rows > 0 and ui.text{key = "count", count, role = "status", live = "polite", size = "caption", fg = "text_secondary", tabular = true} or false,
				#rows > 0 and ui.scroll{key = "results", max_h = 340, role = "list", label = "Matches", table.unpack(rows)}
					or st.query ~= "" and k.feedback{key = "empty", label = "No matching lines", detail = "Check spelling and capitalization.",
						action = k.button{key = "clear", label = "Clear search", on_press = ui.intent("search", {value = ""})}} or false}}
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
