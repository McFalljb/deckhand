-- The first item of the navigator: the Bridge header and primary actions. Its overlays
-- are dialogs, not part of the scrollable session list. Compact keeps the drawer.
local WIDGET = {picker = "picker:new", projects = "picker:projects", chats = "picker:chats", dock = "dry_dock", palette = "palette", fleet = "fleet", usage = "usage", bell = "notifications"}
local OVERLAYS = {{"projects", "Projects"}, {"chats", "Chats"}, {"dock", "New Dry Dock"}, {"palette", "Search"}, {"fleet", "Fleet"}, {"usage", "Usage"}, {"bell", "Bell"}}

local function counts(p)
	local list = {}
	local function add(key, n, label, tone)
		if n > 0 then list[#list + 1] = ui.badge{key = key, n .. " " .. label, tone = tone, live = "polite"} end
	end
	add("waiting", p.waiting, "waiting", "waiting")
	add("approval", p.approvals, p.approvals == 1 and "approval" or "approvals", "error")
	add("questions", p.questions, p.questions == 1 and "question" or "questions", "secondary")
	add("errors", p.errors, p.errors == 1 and "error" or "errors", "error")
	add("unread", p.unread, "unread", "accent")
	return list
end

local function actions(p, st)
	local row1, row2 = {}, {}
	row1[1] = p.web and ui.use("deckhand.chats", {key = "chat_button"}) or
		ui.button{key = "new_chat", label = "New chat", icon = "chat", on_press = {kind = "native", action = "new_chat"}}
	for i, o in ipairs(OVERLAYS) do
		local btn = ui.button{key = "open:" .. o[1], label = o[1] == "bell" and ("Bell · " .. p.unread) or o[2],
			on_press = ui.intent("open", {id = o[1]})}
		if i <= 3 then row1[#row1 + 1] = btn else row2[#row2 + 1] = btn end
	end
	row1[#row1 + 1] = ui.button{key = "folder", label = "Open folder…" .. (p.folder_note or ""), disabled = p.folder_note ~= nil, on_press = not p.folder_note and deck.act("set_focus", {widget = "picker:open_folder"}) or nil}
	row2[#row2 + 1] = ui.button{key = "deck", label = "Deck", on_press = deck.act("show_no_session")}
	row2[#row2 + 1] = ui.button{key = "atlas", label = "Atlas", selected = p.home_open, on_press = p.atlas_action}
	row2[#row2 + 1] = ui.button{key = "settings", label = "Settings", on_press = deck.act("set_focus", {widget = "settings"})}
	return ui.column{key = "actions", gap = 4, role = "toolbar",
		ui.row{key = "primary", gap = 4, wrap = true, table.unpack(row1)},
		ui.row{key = "secondary", gap = 4, wrap = true, table.unpack(row2)},
	}
end

local function search()
	return ui.button{key = "search", icon = "search", pad = {0, 4}, tone = "muted", on_press = ui.intent("open", {id = "palette"}),
		ui.tooltip{key = "tip", "Quick switch · ⌘K"}}
end

local function header(p)
	return ui.row{key = "header", h = 45, pad = {0, 12}, gap = 2,
		p.mac and ui.spacer{key = "lights", w = 70} or false,
		ui.text{key = "title", "The Bridge", weight = "semibold", role = "heading"},
		ui.spacer{key = "gap", grow = 1},
		search(),
		ui.button{key = "open:fleet", icon = "deck", pad = {0, 4}, tone = "muted", on_press = ui.intent("open", {id = "fleet"})},
		ui.button{key = "open:bell", icon = "bell", label = p.unread > 0 and tostring(p.unread) or nil, pad = {0, 4},
			fg = p.unread > 0 and "hi" or "muted", on_press = ui.intent("open", {id = "bell"})},
		ui.button{key = "hide_rail", icon = "sidebar_left", pad = {0, 4}, tone = "muted", on_press = deck.act("set_layout", {left_open = false})},
	}
end

return ui.component{
	id = "deckhand.bridge",
	slot = "workspace.navigator",
	order = -20, -- first: its header and actions never shift the session rows' focus order
	state = {schema = 1, defaults = {drawer = false, more = false}},
	select = function(v)
		local a, n, status = v.attention or {}, v.notifications or {}, v.navigation or v.status or {}
		local visible = (status.left_tab or "sessions") == "sessions" and (status.home_open == true or status.focus_widget == "atlas")
		local ws = v.workspaces or {}
		return {folder_note = ws.open_folder == false and " · at your Mac · " .. (ws.host or "Deckhand host") or nil, home_open = visible, web = (v.client or {}).platform == "web", mac = (v.client or {}).platform == "macos",
			atlas_action = visible and not status.home_open and deck.act("set_focus", {widget = ""}) or deck.act("set_home", {open = not visible}),
			session_keys = a.session_keys or {}, needing = a.needing_you or 0,
			waiting = a.waiting or 0, approvals = #(a.confirmations or {}), questions = a.questions or 0,
			errors = a.errors or 0, unread = n.unread or 0, proposals = ((v.atlas or {}).status or {}).pending_proposals or 0}
	end,
	render = function(p, st, ctx)
		-- Only mounted when Open Sessions is collapsed or the rail is absent.
		if ctx.placement == "session_keys" then
			local keys = {}
			for i, id in ipairs(p.session_keys) do
				keys[i] = ui.button{key = "fallback:" .. i, focusable = false, shortcut = "opt+cmd+" .. i,
					on_press = deck.act("focus_session", {session = id})}
			end
			return ui.row{key = "session_keys", hidden = true, table.unpack(keys)}
		end
		local c = counts(p)
		if p.needing > 0 then
			c[#c + 1] = ui.button{key = "next", label = "Next", h = 22, on_press = deck.act("next_needing_you")}
		end
		return ui.column{key = "bridge", role = "navigation", w = "grow",
			header(p), ui.separator{key = "header_line"},
			ui.row{key = "primary", pad = {12, 12, 10, 12}, gap = 8,
				ui.button{key = "open:picker", label = "New…", icon = "plus", grow = 1, h = 32, justify = "center",
					bg = "pop", border = "line", radius = "radius.md", weight = "semibold", on_press = ui.intent("open", {id = "picker"}), on_context = ui.intent("more")},
				ui.button{key = "atlas", label = "Atlas", icon = "file_agent", grow = 1, h = 32, justify = "center",
					bg = p.home_open and "sel" or "pop", border = "line", radius = "radius.md", weight = "medium", fg = "purple", selected = p.home_open, on_press = p.atlas_action,
					p.proposals > 0 and ui.badge{key = "unread", tostring(p.proposals), fg = "purple"} or false},
			},
			(#c > 0) and ui.row{key = "counts", gap = 4, pad = {0, 12, 6, 12}, wrap = true, table.unpack(c)} or false,
			st.more and ui.menu{key = "bridge_menu", w = 190, on_toggle = ui.intent("more"),
				ui.menu_item{key = "open:dock", label = "New Dry Dock", icon = "plus", on_press = ui.intent("open", {id = "dock"})},
				ui.menu_item{key = "open:palette", label = "Search", icon = "search", desc = "⌘K", on_press = ui.intent("open", {id = "palette"})},
				ui.menu_item{key = "open:fleet", label = "Fleet", icon = "deck", on_press = ui.intent("open", {id = "fleet"})},
				ui.menu_item{key = "open:bell", label = "Notifications", icon = "bell", desc = tostring(p.unread), on_press = ui.intent("open", {id = "bell"})},
				ui.menu_item{key = "open:usage", label = "Usage", icon = "clock", on_press = ui.intent("open", {id = "usage"})},
				ui.menu_item{key = "deck", label = "Deck", icon = "deck", on_press = ui.intent("deck")}} or false,
		}
	end,
	compact = function(p, st, ctx)
		local c = counts(p)
		return ui.column{key = "bridge", gap = 4, pad = 6, role = "navigation",
			ui.row{key = "drawer", align = "center", gap = 6,
				ui.button{key = "menu", label = st.drawer and "Close" or "Bridge", on_press = ui.intent("drawer")},
				ui.button{key = "open:picker", label = "New…", icon = "plus", on_press = ui.intent("open", {id = "picker"})},
				ui.row{key = "counts", gap = 4, wrap = true, grow = 1, table.unpack(c)},
				ui.spacer{key = "gap", grow = 1},
				search(),
				p.needing > 0 and ui.button{key = "next", label = "Next", on_press = deck.act("next_needing_you")} or false,
			},
			st.drawer and actions(p, st) or false,
		}
	end,
	intents = {
		more = function(st) st.more = not st.more end,
		deck = function(st) st.more = false; deck.actions.dispatch(deck.act("show_no_session")) end,
		open = function(st, a)
			st.more = false
			st.drawer = false
			deck.actions.dispatch(deck.act("set_focus", {widget = WIDGET[a.id]}))
		end,
		drawer = function(st) st.drawer = not st.drawer end,
	},
}
