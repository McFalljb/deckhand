-- Extending a slot (W13 example; docs/UI-API.md "Extend"): the finished sessions as an ordinary
-- component in the inspector (workspace.inspector), under the bundled "Needs you" list, instead
-- of the old fixed mod panel schema. It reads deck.view.notifications (the finished ones; a
-- press focuses that session) and
-- keeps one bit of ui.state (collapsed, saved across restarts).
deck.ui.extend("workspace.inspector", "finished-sessions-panel.panel", {order = 50})

return ui.component{
	id = "finished-sessions-panel.panel",
	api = 1,
	state = {schema = 1, defaults = {collapsed = false}, persist = {"collapsed"}},
	select = function(v)
		local done = {}
		for _, n in ipairs((v.notifications or {}).items or {}) do
			if n.kind == "finished" and #done < 16 then done[#done + 1] = n end
		end
		return {done = done}
	end,
	render = function(p, st, ctx)
		local rows = {}
		if not st.collapsed then
			for _, n in ipairs(p.done) do
				rows[#rows + 1] = ui.button{key = "finished:" .. n.id, label = (n.title or "") ~= "" and n.title or "Finished session",
					on_press = deck.act("focus_session", {session = n.session or 0})}
			end
		end
		return ui.column{key = "finished", gap = 4, pad = 8, role = "region", label = "Finished sessions",
			ui.row{key = "header", align = "center", gap = 6,
				ui.text{key = "title", "Finished", weight = "semibold"},
				ui.badge{key = "count", tostring(#p.done), tone = "done"},
				ui.spacer{key = "gap", grow = 1},
				ui.button{key = "collapse", label = st.collapsed and "Show" or "Hide", on_press = ui.intent("toggle")},
			},
			#p.done == 0 and ui.text{key = "none", "Nothing finished yet", tone = "muted"} or nil,
			table.unpack(rows),
		}
	end,
	compact = function(p, st, ctx)
		return ui.badge{key = "finished", #p.done .. " finished", tone = "done"}
	end,
	intents = {
		toggle = function(st) st.collapsed = not st.collapsed end,
	},
}
