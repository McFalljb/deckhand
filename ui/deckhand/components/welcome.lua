-- The empty desk: chatting never requires adding a project.
local k = ui.kit
local function view(p, st, compact)
	local hints = {}
	for _, hint in ipairs({{"⇧⌘N", "New session"}, {"⌘N", "New…"}, {"⌘K", "Command palette"}, {"⌘,", "Settings"}}) do
		hints[#hints + 1] = ui.row{key = hint[1], gap = 4,
			ui.badge{key = "key", hint[1], tone = "muted"},
			ui.text{key = "action", hint[2], tone = "muted"},
		}
	end
	return ui.column{key = "welcome", grow = 1, pad = compact and 8 or 16, align = "center", justify = "center", role = "region",
		k.card{key = "card", w = "grow", max_w = 520, pad = compact and 12 or 24, gap = 12, align = "center",
			ui.row{key = "brand", gap = 8,
				ui.icon{key = "icon", name = "deck", fg = "accent"},
				k.title{key = "title", label = "Deckhand"},
			},
			ui.text{key = "subtitle", "Chat outside a project, or start a session in a project folder.", tone = "muted", wrap = true},
			k.toolbar{key = "actions", label = "Start work", justify = "center",
				p.web and ui.use("deckhand.chats", {key = "chat_button"}) or
					k.button{key = "new_chat", label = "New chat", icon = "chat", intent = "primary",
						on_press = {kind = "native", action = "new_chat"}},
				k.button{key = "new", label = "New…", icon = "plus", on_press = deck.act("set_focus", {widget = "picker:new"})},
				k.button{key = "folder", label = "Add project…", icon = "folder_open",
					on_press = p.web and ui.intent("folder") or deck.act("set_focus", {widget = "picker:add_project"})},
				k.button{key = "docks", label = "Dry Docks", icon = "anchor", bg = "dock_bg", fg = "dock_accent", border = "dock_line",
					on_press = deck.act("set_left_tab", {tab = "docks", keep_layout = true})},
			},
			p.web and st.folder and k.field{key = "path", label = "Absolute folder path on this Mac", help = "Press Enter to add the project.",
				on_submit = ui.intent("add")} or false,
			not compact and ui.separator{key = "line", w = "grow"} or false,
			not compact and ui.row{key = "shortcuts", gap = 12, wrap = true, table.unpack(hints)} or false,
		},
	}
end

return ui.component{
	id = "deckhand.welcome",
	state = {schema = 1, defaults = {folder = false}},
	select = function(v)
		return {web = (v.client or {}).platform == "web"}
	end,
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
