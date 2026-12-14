-- deckhand.root: the stock shell (W02's minimal root). Three slots other components extend
-- (workspace.navigator, workspace.work, workspace.inspector) and the focused tab's terminal as a
-- ui.surface: Odin owns its pixels, input, clipping and lifetime; Lua never sees its text.
-- The compact profile (a phone) stacks the same slots around the terminal.
local function terminal(p)
	if p.tab == 0 then
		return ui.column{key = "empty", grow = 1, align = "center", justify = "center",
			ui.text{"No session open", tone = "muted"},
		}
	end
	return ui.surface{key = "terminal", kind = "terminal", view = "tab:" .. p.tab, grow = 1, min_w = 200, min_h = 120}
end

return ui.component{
	id = "deckhand.root",
	select = function(v)
		local st = v.status or {}
		return {tab = st.active_tab or 0}
	end,
	render = function(p, st, ctx)
		return ui.row{key = "shell", grow = 1, bg = "bg", role = "main",
			ui.slot("workspace.navigator", {key = "navigator", w = 300, bg = "rail", border = "line",
				fallback = ui.text{"No navigator", tone = "muted"}}),
			ui.column{key = "work", grow = 1,
				ui.slot("workspace.work", {key = "work.bar"}),
				terminal(p),
			},
			ui.slot("workspace.inspector", {key = "inspector", w = 320, bg = "rail", border = "line"}),
		}
	end,
	compact = function(p, st, ctx)
		return ui.column{key = "shell", grow = 1, bg = "bg", role = "main",
			ui.slot("workspace.navigator", {key = "navigator", h = 48}),
			terminal(p),
			ui.slot("workspace.inspector", {key = "inspector"}),
		}
	end,
}
