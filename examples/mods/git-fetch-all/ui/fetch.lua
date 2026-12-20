-- Extend workspace.work with a button for the palette action registered in init.lua.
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
