-- A toolbar badge (W13 example; docs/UI-API.md): blocked-permission-bell.badge extends the work
-- bar slot (workspace.work) with how many tabs wait on the user, read from deck.view.attention.
-- Extending adds beside what is there: nothing bundled is replaced. It only reads (select) and
-- draws (render): pressing it focuses the next tab needing the user, a core command the client
-- sends with this mod's provenance.
deck.ui.extend("workspace.work", "blocked-permission-bell.badge", {order = 20})

return ui.component{
	id = "blocked-permission-bell.badge",
	api = 1,
	select = function(v)
		local a = v.attention or {}
		return {waiting = (a.waiting or 0) + #(a.confirmations or {})}
	end,
	render = function(p, st, ctx)
		if p.waiting == 0 then
			return ui.row{key = "bell", pad = {2, 8}, ui.badge{key = "count", "No one blocked", tone = "muted"}}
		end
		return ui.row{key = "bell", pad = {2, 8}, gap = 6, align = "center", role = "toolbar", label = "Blocked tabs",
			ui.badge{key = "count", p.waiting .. " blocked", tone = "waiting", live = "polite"},
			ui.button{key = "next", label = "Go to next", on_press = deck.act("next_needing_you", {})},
		}
	end,
	compact = function(p, st, ctx)
		return ui.badge{key = "bell", p.waiting .. " blocked", tone = p.waiting > 0 and "waiting" or "muted"}
	end,
}
