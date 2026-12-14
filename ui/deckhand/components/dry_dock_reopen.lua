-- The navigator owns the modal and Close. Yard and wizard share one child state so
-- choosing a template can seed the form without creating anything or nesting dialogs.
return ui.component{
	id = "deckhand.dry_dock_reopen",
	slot = "workspace.navigator",
	order = 1,
	state = {schema = 1, defaults = {open = false}},
	select = function(v)
		local ws = v.workspaces or {}
		return {count = #(ws.docks or {}), selected = ws.selected or 0, direct = (v.status or {}).focus_widget == "dry_dock"}
	end,
	render = function(p, st, ctx)
		local compact = ctx.profile == "compact"
		local open = st.open and st.selected == p.selected and not p.direct
		return ui.column{key = "docks", pad = {5, 8},
			ui.button{key = compact and "toggle" or "open_docks", label = "Dry Docks", icon = "folder", fg = (ui.tokens.dock_accent or "green"),
				desc = tostring(p.count), w = "grow", h = 29, on_press = ui.intent("open", {selected = p.selected})},
			open and ui.dialog{key = "dialog", w = "grow", max_w = 968, modal = true, border = (ui.tokens.dock_line or "line"), on_toggle = ui.intent("close"),
				ui.row{key = "title", align = "center",
					ui.text{key = "yard", "Dry Docks", fg = (ui.tokens.dock_accent or "green"), weight = "semibold", grow = 1},
					ui.button{key = "close", label = "Close", on_press = ui.intent("close")}},
				ui.use("deckhand.dry_dock_create", {key = "yard_body"})} or false,
		}
	end,
	intents = {
		open = function(st, a) st.open, st.selected = true, a.selected end,
		close = function(st) st.open, st.selected = false, nil end,
	},
}
