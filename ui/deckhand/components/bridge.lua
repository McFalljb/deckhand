-- The first item of the navigator: the Bridge header and primary actions. Its overlays
-- are dialogs, not part of the scrollable session list. Compact keeps the drawer.
local k = ui.kit
local WIDGET = {picker = "picker:new", projects = "picker:projects", chats = "picker:chats", dock = "dry_dock", palette = "palette", fleet = "fleet", usage = "usage", bell = "notifications"}
local OVERLAYS = {{"projects", "Projects"}, {"chats", "Chats"}, {"dock", "New Dry Dock"}, {"palette", "Search"}, {"fleet", "Fleet"}, {"usage", "Usage"}, {"bell", "Notifications"}}

-- One line, including when an update changes the number of active categories.
-- The full breakdown is available without moving search or the session rows.
local function counts(p)
	local list = {}
	local function add(n, label)
		if n > 0 then list[#list + 1] = n .. " " .. label end
	end
	add(p.waiting, "waiting")
	add(p.approvals, p.approvals == 1 and "approval" or "approvals")
	add(p.errors, p.errors == 1 and "error" or "errors")
	add(p.questions, p.questions == 1 and "question" or "questions")
	add(p.unread, "unread")
	local detail = table.concat(list, " · ")
	local summary = #list == 0 and "Fleet" or #list > 2 and p.needing > 0 and (p.needing .. (p.needing == 1 and " needs attention" or " need attention")) or detail
	return ui.row{key = "counts", min_h = 32, pad = {0, 8}, align = "center",
		k.button{key = "open:fleet", label = "Fleet" .. (#list > 0 and " · " .. detail or ""), intent = "quiet", dense = true, pad = 4, hide_label = true, icon = "deck", w = "grow",
			on_press = ui.intent("open", {id = "fleet"}),
			ui.text{key = "summary", summary, w = "grow", clip = true, live = "polite", tone = p.waiting > 0 and "waiting" or p.errors > 0 and "error" or "secondary"},
			ui.tooltip{key = "detail", "Fleet · " .. (#list > 0 and detail or "No alerts")}},
		p.needing > 0 and k.button{key = "next", label = "Next", intent = "quiet", dense = true, on_press = deck.act("next_needing_you")} or false}
end

local function actions(p)
	local row1, row2 = {}, {}
	row1[1] = not p.mac and ui.use("deckhand.chats", {key = "chat_button"}) or
		k.button{key = "new_chat", label = "New chat", icon = "chat", on_press = {kind = "native", action = "new_chat"}}
	for i, o in ipairs(OVERLAYS) do
		local btn = k.button{key = "open:" .. o[1], label = o[1] == "bell" and ("Notifications · " .. p.unread) or o[2],
			on_press = ui.intent("open", {id = o[1]})}
		if i <= 3 then row1[#row1 + 1] = btn else row2[#row2 + 1] = btn end
	end
	row1[#row1 + 1] = k.button{key = "folder", label = "Open folder…" .. (p.folder_note or ""), disabled = p.folder_note ~= nil, on_press = not p.folder_note and deck.act("set_focus", {widget = "picker:open_folder"}) or nil}
	row2[#row2 + 1] = k.button{key = "deck", label = "Deck", on_press = deck.act("show_no_session")}
	row2[#row2 + 1] = k.button{key = "atlas", label = "Atlas", selected = p.home_open, on_press = p.atlas_action}
	row2[#row2 + 1] = k.button{key = "settings", label = "Settings", on_press = deck.act("set_focus", {widget = "settings"})}
	return ui.column{key = "actions", gap = 4, role = "toolbar",
		ui.row{key = "primary", gap = 4, wrap = true, table.unpack(row1)},
		ui.row{key = "secondary", gap = 4, wrap = true, table.unpack(row2)},
	}
end

local function search()
	return k.icon_button{key = "search", icon = "search", dense = true, label = "Quick switch · ⌘K", on_press = ui.intent("open", {id = "palette"})}
end

local function header(p)
	return ui.row{key = "header", min_h = 46, pad = {0, 8}, align = "center",
		p.mac and ui.spacer{key = "lights", w = 70} or ui.text{key = "title", "Bridge", weight = "semibold", role = "heading", clip = true},
		ui.spacer{key = "gap", grow = 1},
		search(),
		k.icon_button{key = "open:bell", icon = "bell", label = "Notifications · " .. p.unread .. " unread", dense = true,
			fg = p.unread > 0 and "accent" or "text_secondary", on_press = ui.intent("open", {id = "bell"})},
		k.icon_button{key = "more", icon = "more", label = "Bridge actions", dense = true, on_press = ui.intent("more")},
		k.icon_button{key = "hide_rail", icon = "sidebar_left", label = "Hide Bridge", dense = true, on_press = deck.act("set_layout", {left_open = false})},
	}
end

return ui.component{
	id = "deckhand.bridge",
	slot = "workspace.navigator",
	order = -20, -- first: its header and actions never shift the session rows' focus order
	state = {schema = 1, defaults = {drawer = false, more = false}},
	select = function(v)
		local a, n, status = v.attention or {}, v.notifications or {}, v.desk or v.navigation or v.status or {}
		local visible = (status.left_tab or "sessions") == "sessions" and (status.home_open == true or status.atlas_focus or status.focus_widget == "atlas")
		local ws = v.workspaces or {}
		return {narrow = v.client.width_class == "narrow", folder_note = (not v.client.caps.local_window or ws.open_folder == false) and " · at your Mac · " .. (ws.host or "Deckhand host") or nil, home_open = visible, mac = v.client.caps.local_window,
			atlas_action = visible and not status.home_open and deck.act("set_focus", {widget = ""}) or deck.act("set_home", {open = not visible}),
			session_keys = a.session_keys or {}, needing = a.needing_you or 0,
			waiting = a.waiting or 0, approvals = #(a.confirmations or {}), questions = a.questions or 0,
			errors = a.errors or 0, unread = n.unread or 0, proposals = ((v.atlas or {}).status or {}).pending_proposals or (v.atlas or {}).pending or 0}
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
		return ui.column{key = "bridge", role = "navigation", w = "100%",
			header(p), ui.separator{key = "header_line"},
			ui.row{key = "primary", pad = {8, 8, 4, 8}, gap = 8,
				k.button{key = "open:picker", label = "New…", icon = "plus", w = "grow", weight = "semibold", on_press = ui.intent("open", {id = "picker"}), on_context = ui.intent("more")},
				k.button{key = "atlas", label = "Atlas", icon = "file_agent", w = "grow", fg = ui.tokens.atlas_accent or "purple", bg = ui.tokens.atlas_bg, border = ui.tokens.atlas_line, selected = p.home_open, on_press = p.atlas_action,
					ui.tooltip{key = "tip", "Toggle Atlas ⌘J"},
					p.proposals > 0 and ui.badge{key = "unread", tostring(p.proposals), fg = ui.tokens.atlas_accent or "purple"} or false},
			},
			counts(p),
			st.more and k.menu{key = "bridge_menu", label = "Bridge actions", w = 224, on_toggle = ui.intent("more"),
				k.menu_item{key = "open:dock", label = "New Dry Dock", icon = "plus", on_press = ui.intent("open", {id = "dock"})},
				k.menu_item{key = "open:palette", label = "Search", icon = "search", desc = "⌘K", on_press = ui.intent("open", {id = "palette"})},
				k.menu_item{key = "open:fleet", label = "Fleet", icon = "deck", on_press = ui.intent("open", {id = "fleet"})},
				k.menu_item{key = "open:bell", label = "Notifications", icon = "bell", desc = tostring(p.unread), on_press = ui.intent("open", {id = "bell"})},
				k.menu_item{key = "open:usage", label = "Usage", icon = "clock", on_press = ui.intent("open", {id = "usage"})},
				k.menu_item{key = "deck", label = "Deck", icon = "deck", on_press = ui.intent("deck")},
				p.narrow and k.menu_item{key = "folder", label = "Open folder…" .. (p.folder_note or ""), disabled = p.folder_note ~= nil,
					on_press = not p.folder_note and ui.intent("go", {action = {kind = "native", action = "open_folder"}}) or nil} or false,
				p.narrow and k.menu_item{key = "jobs", label = "All jobs", on_press = ui.intent("go", {action = deck.act("set_left_tab", {tab = "all_jobs", keep_layout = true})})} or false,
				p.narrow and k.menu_item{key = "tools", label = "All workspace tools", on_press = ui.intent("go", {action = deck.act("set_left_tab", {tab = "inventory", keep_layout = true})})} or false,
				p.narrow and k.menu_item{key = "library", label = "Tool library", on_press = ui.intent("go", {action = deck.act("set_focus", {widget = "settings_tools"})})} or false} or false,
		}
	end,
	compact = function(p, st, ctx)
		return ui.column{key = "bridge", gap = 4, pad = 8, role = "navigation",
			ui.row{key = "drawer", align = "center", gap = 8,
				k.button{key = "menu", label = st.drawer and "Close" or "Bridge", intent = "quiet", on_press = ui.intent("drawer")},
				k.button{key = "open:picker", label = "New…", icon = "plus", on_press = ui.intent("open", {id = "picker"})},
				ui.spacer{key = "gap", grow = 1}, search()},
			counts(p),
			st.drawer and actions(p) or false,
		}
	end,
	intents = {
		more = function(st) st.more = not st.more end,
		go = function(st, a) st.more = false; deck.actions.dispatch(a.action) end,
		deck = function(st) st.more = false; deck.actions.dispatch(deck.act("show_no_session")) end,
		open = function(st, a)
			st.more = false
			st.drawer = false
			deck.actions.dispatch(deck.act("set_focus", {widget = WIDGET[a.id]}))
		end,
		drawer = function(st) st.drawer = not st.drawer end,
	},
}
