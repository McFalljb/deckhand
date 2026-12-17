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
		-- The anchor is always Dry Dock teal (POLISH-V2.md Colour); the label turns teal while the Yard is open.
		local strip = p.strip and not shortcut
		local teal = ui.tokens.dock_accent and "dock_accent" or "green" -- a user theme may predate the Dry Dock tokens
		local desc = p.count > 0 and tostring(p.count) or nil
		local button = ui.kit.button{strip = strip, key = touch and "toggle" or "open_docks", label = "Dry Docks", icon = "anchor",
			intent = "quiet", selected = p.active, fg = teal, hide_label = not strip or nil,
			w = shortcut and "fit" or "grow", min_h = touch and 44 or 30, justify = "start",
			desc = strip and desc or nil,
			on_press = deck.act("set_left_tab", {tab = "docks", keep_layout = true}),
			not strip and ui.text{key = "label", "Dry Docks", fg = p.active and teal or "text", clip = true, elide = "end"} or false,
			not strip and desc and ui.text{key = "count", desc, size = "caption", fg = "text_secondary", tabular = true} or false}
		return ui.column{key = "docks", pad = (shortcut or p.strip) and 0 or {0, 8}, button}
	end,
}
