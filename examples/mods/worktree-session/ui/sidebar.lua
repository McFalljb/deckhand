-- Replacing a component cleanly (W13 example; docs/UI-API.md "Replace"): the navigator's
-- sidebar, wrapped. deck.ui.replace(target, by, {wrap = true}) puts this component in
-- deckhand.sidebar's place, and ctx.original() places the stock sidebar inside it, so the mod
-- adds its button and keeps everything the stock one does. When another mod replaces the
-- sidebar too, neither applies until the user picks one (Edit UI's Conflict Chooser).
deck.ui.replace("deckhand.sidebar", "worktree-session.sidebar", {wrap = true})

return ui.component{
	id = "worktree-session.sidebar",
	api = 1,
	render = function(p, st, ctx)
		return ui.column{key = "worktree", grow = 1, gap = 4,
			ui.button{key = "new", label = "New session in worktree…",
				on_press = {action = "new_worktree_session", kind = "mod"}},
			ctx.original(),
		}
	end,
	compact = function(p, st, ctx)
		return ui.column{key = "worktree", ctx.original()}
	end,
}
