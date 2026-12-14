-- A palette command and a work-bar button (W13 example; docs/UI-API.md "Commands"): the mod's
-- palette action (init.lua's deck.action "git_fetch_all") also as a deck.ui.command and a
-- button extending workspace.work. A "mod" action goes to the mod (mod.action) under its own
-- identity; the UI only says which action, never runs it.
deck.ui.command("git-fetch-all.run", {title = "Git fetch all projects", action = "git_fetch_all"})
deck.ui.extend("workspace.work", "git-fetch-all.button", {order = 30})

return ui.component{
	id = "git-fetch-all.button",
	api = 1,
	render = function(p, st, ctx)
		return ui.row{key = "fetch", pad = {2, 8},
			ui.button{key = "run", label = "Fetch all", desc = "git fetch --all --prune in every project",
				on_press = {action = "git_fetch_all", kind = "mod"}},
		}
	end,
}
