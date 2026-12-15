-- The Yard is a work mode. Opening it must not resize either rail.
return ui.component{
	id = "deckhand.dry_dock_reopen",
	slot = "workspace.navigator",
	order = 1,
	select = function(v)
		local ws = v.workspaces or {}
		return {count = #(ws.docks or {}), active = ws.docks_active == true}
	end,
	render = function(p, st, ctx)
		return ui.column{key = "docks", pad = {1, 10},
			ui.button{key = ctx.profile == "compact" and "toggle" or "open_docks", label = "Dry Docks", icon = "anchor",
				fg = p.active and (ui.tokens.dock_accent or "green") or "muted", selected = p.active,
				bg = p.active and (ui.tokens.dock_sel or "sel") or nil, desc = tostring(p.count), w = "grow", h = 29,
				on_press = deck.act("set_left_tab", {tab = "docks", keep_layout = true})}}
	end,
}
