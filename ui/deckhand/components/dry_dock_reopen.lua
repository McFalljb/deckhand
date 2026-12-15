-- The Yard is a work mode. Opening it must not resize either rail.
return ui.component{
	id = "deckhand.dry_dock_reopen",
	slot = "workspace.navigator",
	order = 1,
	select = function(v)
		local ws = v.workspaces or {}
		return {strip = v.client.height_class == "short", count = #(ws.docks or {}), active = ws.docks_active == true}
	end,
	render = function(p, st, ctx)
		local shortcut, touch = ctx.placement == "shortcut", ctx.profile == "compact"
		if p.strip and not shortcut and ctx.placement ~= "pinned_docks" then return ui.row{hidden = true} end
		local button = ui.kit.button{strip = p.strip and not shortcut, key = touch and "toggle" or "open_docks", label = "Dry Docks", icon = "anchor",
			intent = "quiet", selected = p.active, fg = p.active and "dock_accent" or "text_secondary",
			w = shortcut and "fit" or "grow", min_h = touch and 44 or 30, justify = "start",
			desc = p.count > 0 and tostring(p.count) or nil,
			on_press = deck.act("set_left_tab", {tab = "docks", keep_layout = true})}
		return ui.column{key = "docks", pad = (shortcut or p.strip) and 0 or {0, 8}, button}
	end,
}
