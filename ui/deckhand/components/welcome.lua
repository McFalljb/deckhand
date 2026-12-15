-- The empty desk. The picker owns harness availability and project selection.
local function view(p, st, compact)
	local hints = {}
	for _, hint in ipairs({{"⇧⌘N", "New session"}, {"⌘K", "Command palette"}, {"⌘,", "Settings"}}) do
		hints[#hints + 1] = ui.row{key = hint[1], gap = 5,
			ui.badge{key = "key", hint[1], tone = "muted"},
			ui.text{key = "action", hint[2], tone = "muted"},
		}
	end
	return ui.column{key = "welcome", grow = 1, pad = compact and 8 or 16, align = "center", justify = "center", role = "region",
		ui.column{key = "card", w = "grow", max_w = 520, pad = compact and 14 or 22, gap = 14, align = "center",
			bg = "rail", border = "line", radius = "radius.lg",
			ui.row{key = "brand", gap = 8,
				ui.icon{key = "icon", name = "deck", fg = "hi"},
				ui.text{key = "title", "Deckhand", weight = "semibold", role = "heading"},
			},
			ui.text{key = "subtitle", "Open a folder to add a project, then start a session.", tone = "muted"},
			ui.row{key = "actions", gap = 8, justify = "center",
				ui.button{key = "new", label = "New session", icon = "plus", h = 32, bg = "hi", fg = "text_on_accent",
					weight = "semibold", radius = "radius.md", on_press = deck.act("set_focus", {widget = "picker"})},
				ui.button{key = "folder", label = "Open folder…", icon = "folder_open", h = 32, bg = "pop", radius = "radius.md",
					on_press = p.web and ui.intent("folder") or {kind = "native", action = "add_project"}},
			},
			p.web and st.folder and ui.field{key = "path", w = "grow", bg = "bg_field", placeholder = "Absolute folder path on this Mac · Enter to add project",
				on_submit = ui.intent("add")} or false,
			not compact and ui.separator{key = "line", w = "grow"} or false,
			not compact and ui.row{key = "shortcuts", gap = 12, table.unpack(hints)} or false,
		},
	}
end

return ui.component{
	id = "deckhand.welcome",
	state = {schema = 1, defaults = {folder = false}},
	select = function(v) return {web = (v.client or {}).platform == "web"} end,
	render = function(p, st) return view(p, st, false) end,
	compact = function(p, st) return view(p, st, true) end,
	intents = {
		folder = function(st) st.folder = not st.folder end,
		add = function(st, a)
			if (a.value or "") == "" then return end
			st.folder = false
			deck.actions.dispatch(deck.act("add_project", {cwd = a.value}))
			deck.actions.dispatch(deck.act("set_focus", {widget = "picker"}))
		end,
	},
}
