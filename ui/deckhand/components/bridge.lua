-- The first item of the navigator: the Bridge header and primary actions. Its overlays
-- are dialogs, not part of the scrollable session list. Compact keeps the drawer.
local k = ui.kit
local WIDGET = {picker = "picker:new", projects = "picker:projects", chats = "picker:chats", folder = "picker:open_folder", palette = "palette", fleet = "fleet", usage = "usage", bell = "notifications"}
local OVERLAYS = {{"projects", "Projects"}, {"chats", "Chats"}, {"folder", "Open in IDE", "folder_open"}, {"palette", "Search"}, {"fleet", "Fleet"}, {"usage", "Usage"}, {"bell", "Notifications"}}

local function search()
	return k.icon_button{key = "search", icon = "search", dense = true, fg = "text_secondary", label = "Quick switch · ⌘K", on_press = ui.intent("open", {id = "palette"})}
end

-- What needs the user, on one line and only while something does: "2 need you" opens Fleet
-- (its label and tooltip keep the full breakdown), Next goes to the next one.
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
	if p.needing == 0 then return false end
	local summary = p.needing .. (p.needing == 1 and " needs you" or " need you")
	-- The glyph of the most urgent kind present: a wait (or approval), an error, a question, unread.
	local glyph, ink = k.status_icon("waiting"), "waiting"
	if p.waiting + p.approvals == 0 then
		if p.errors > 0 then glyph, ink = k.status_icon("error"), "error"
		elseif p.questions > 0 then glyph, ink = k.status_icon("question"), "question"
		else glyph, ink = "bell", "text_secondary" end
	end
	return ui.row{key = "counts", h = not p.phone and 28 or nil, min_h = p.phone and 32 or nil, pad = {0, 8}, gap = 4, align = "center",
		k.button{key = "open:fleet", label = "Fleet" .. (#list > 0 and " · " .. detail or ""), intent = "quiet", dense = true, pad = {4, 6}, hide_label = true, w = "grow",
			justify = "start", gap = 6, on_press = ui.intent("open", {id = "fleet"}),
			ui.icon{key = "glyph", name = glyph, fg = ink},
			ui.text{key = "summary", summary, w = "grow", fg = ink ~= "text_secondary" and ink or nil, clip = true, live = "polite"},
			ui.tooltip{key = "detail", "Fleet · " .. (#list > 0 and detail or "No alerts")}},
		k.button{key = "next", label = "Next", intent = "quiet", dense = true, on_press = deck.act("next_needing_you")}}
end

local function actions(p)
	local row1, row2 = {}, {}
	for i, o in ipairs(OVERLAYS) do
		local btn = k.button{key = "open:" .. o[1], icon = o[3], label = o[1] == "bell" and ("Notifications · " .. p.unread) or o[2],
			on_press = ui.intent("open", {id = o[1]})}
		if i <= 3 then row1[#row1 + 1] = btn else row2[#row2 + 1] = btn end
	end
	row2[#row2 + 1] = k.button{key = "inspect_ui", label = "Inspect UI", icon = "compose", on_press = ui.intent("inspect_ui", {web = not p.mac})}
	row2[#row2 + 1] = k.button{key = "deck", label = "Deck", on_press = deck.act("show_no_session")}
	row2[#row2 + 1] = k.button{key = "mods", label = "Mods", on_press = ui.intent("mods")}
	row2[#row2 + 1] = k.button{key = "services", label = "Services", on_press = ui.intent("services")}
	row2[#row2 + 1] = k.button{key = "atlas", label = "Atlas", selected = p.home_open, on_press = p.atlas_action}
	row2[#row2 + 1] = k.button{key = "settings", label = "Settings", on_press = deck.act("set_focus", {widget = "settings"})}
	return ui.column{key = "actions", gap = 4, role = "toolbar",
		ui.row{key = "primary", gap = 4, wrap = true, table.unpack(row1)},
		ui.row{key = "secondary", gap = 4, wrap = true, table.unpack(row2)},
	}
end

local function header(p)
	return ui.row{key = "header", h = 40, pad = {0, 4, 0, p.mac and 0 or 12}, gap = 2, align = "center",
		p.mac and ui.spacer{key = "lights", w = 92} or false,
		ui.icon{key = "skipper", name = "skipper", w = 18, h = 18},
		ui.spacer{key = "mark_gap", w = 6},
		-- Let the split shrink the wordmark without the previous frame's text width pushing controls out.
		p.mac and p.tight and ui.spacer{key = "gap", grow = 1} or
			ui.column{key = "wordmark", w = "grow", clip = true,
				ui.text{key = "title", "Deckhand", weight = "medium", role = "heading", w = "grow", clip = true, elide = "end"}},
		-- kit.icon_button, plus the unread count beside the glyph
		k.button{key = "open:bell", icon = "bell", label = "Notifications · " .. p.unread .. " unread", hide_label = true, intent = "quiet", dense = true,
			min_w = 28, pad = 4, gap = 2, fg = p.unread > 0 and "text" or "text_secondary", on_press = ui.intent("open", {id = "bell"}),
			ui.tooltip{key = "tip", "Notifications · " .. p.unread .. " unread"},
			p.unread > 0 and ui.text{key = "unread", p.unread > 99 and "99+" or tostring(p.unread), size = "caption", tabular = true} or false},
		k.icon_button{key = "hide_rail", icon = "sidebar_left", label = "Hide Bridge", dense = true, fg = "text_secondary", on_press = deck.act("set_layout", {left_open = false})},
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
		local phone = v.client.profile == "compact"
		return {phone = phone, short = v.client.height_class == "short", tight = not phone and (v.client.width_class ~= "wide" or (status.left_width or 300) < 270), home_open = visible, mac = v.client.caps.local_window,
			atlas_action = visible and not status.home_open and deck.act("set_focus", {widget = ""}) or deck.act("set_home", {open = not visible}),
			session_keys = a.session_keys or {}, needing = a.needing_you or 0,
			waiting = a.waiting or 0, approvals = #(a.confirmations or {}), questions = a.questions or 0,
			errors = a.errors or 0, unread = n.unread or 0, inbox = a.inbox_pending or a.pending_proposals or 0}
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
		if ctx.placement == "slim" then
			return ui.column{key = "rail", role = "navigation", label = "Bridge", w = 48, h = "grow", bg = "bg_sidebar",
				align = "center", gap = 6, pad = {p.mac and 44 or 8, 0, 8, 0},
				k.icon_button{key = "show_bridge", icon = "sidebar_left", label = "Show Bridge · ⌘B", on_press = deck.act("set_layout", {left_open = true})},
				k.icon_button{key = "open:picker", icon = "plus", label = "New… · ⌘N", intent = "primary", on_press = ui.intent("open", {id = "picker"})},
				k.icon_button{key = "atlas", icon = "file_agent", label = "Atlas · ⌘J", selected = p.home_open, fg = "atlas_accent", on_press = p.atlas_action},
				search(),
				k.icon_button{key = "open:projects", icon = "folder", label = "Projects", on_press = ui.intent("open", {id = "projects"})},
				k.icon_button{key = "open:fleet", icon = "deck", label = "Fleet · " .. p.needing .. " need attention", fg = p.needing > 0 and "waiting" or nil, on_press = ui.intent("open", {id = "fleet"})},
				ui.spacer{key = "gap", grow = 1},
				k.icon_button{key = "open:bell", icon = "bell", label = "Notifications · " .. p.unread .. " unread", fg = p.unread > 0 and "accent" or nil, on_press = ui.intent("open", {id = "bell"})},
				k.icon_button{key = "settings", icon = "sliders", label = "Settings · ⌘,", on_press = deck.act("set_focus", {widget = "settings"})}}
		end
		-- New… and Atlas side by side, Quick switch, and ⋯ for the rest (Fleet, Usage, Inspect UI, Deck). Atlas's
		-- violet stays on its own glyph and count.
		local atlas = ui.tokens.atlas_accent and "atlas_accent" or "purple"
		return ui.column{key = "bridge", role = "navigation", w = "100%",
			header(p),
			ui.row{key = "primary", pad = {p.short and 2 or 4, 8, 4, 8}, gap = 6, align = "center",
				-- The labels sit in clipping columns, so a narrow split shrinks them, never pushes ⋯ out.
				k.button{key = "open:picker", label = "New…", hide_label = true, dense = true, w = "grow", gap = 6, justify = "start", pad = {4, 10}, on_press = ui.intent("open", {id = "picker"}), on_context = ui.intent("more"),
					ui.icon{key = "glyph", name = "plus"},
					not p.tight and ui.column{key = "copy", w = "grow", clip = true, ui.text{key = "new_label", "New…", clip = true}} or false,
					p.tight and ui.tooltip{key = "tip", "New…"} or false},
				k.button{key = "atlas", label = "Atlas", hide_label = true, dense = true, w = "grow", gap = 6, justify = "start", pad = {4, 10}, selected = p.home_open, on_press = p.atlas_action,
					ui.icon{key = "glyph", name = "file_agent", fg = atlas},
					not p.tight and ui.column{key = "copy", w = "grow", clip = true, ui.text{key = "atlas_label", "Atlas", clip = true}} or false,
					ui.tooltip{key = "tip", "Toggle Atlas ⌘J"},
					p.inbox > 0 and ui.badge{key = "unread", tostring(p.inbox), fg = atlas} or false},
				ui.row{key = "tools", gap = 2, align = "center",
					search(),
					k.icon_button{key = "more", icon = "more", label = "Bridge actions", dense = true, fg = "text_secondary", selected = st.more, on_press = ui.intent("more")}}},
			counts(p),
			st.more and k.menu{key = "bridge_menu", label = "Bridge actions", w = 224, on_toggle = ui.intent("more"),
				k.menu_item{key = "open:palette", label = "Search", icon = "search", desc = "⌘K", on_press = ui.intent("open", {id = "palette"})},
				k.menu_item{key = "open:fleet", label = "Fleet", icon = "deck", on_press = ui.intent("open", {id = "fleet"})},
				k.menu_item{key = "open:bell", label = "Notifications", icon = "bell", desc = tostring(p.unread), on_press = ui.intent("open", {id = "bell"})},
				k.menu_item{key = "open:usage", label = "Usage", icon = "clock", on_press = ui.intent("open", {id = "usage"})},
				k.menu_item{key = "inspect_ui", label = "Inspect UI", icon = "compose", on_press = ui.intent("inspect_ui", {web = not p.mac})},
				k.menu_item{key = "deck", label = "Deck", icon = "deck", on_press = ui.intent("deck")}} or false,
		}
	end,
	compact = function(p, st, ctx)
		return ui.column{key = "bridge", gap = 4, pad = 8, role = "navigation",
			ui.row{key = "drawer", align = "center", gap = 8,
				k.button{key = "menu", label = st.drawer and "Close" or "Bridge", intent = "quiet", on_press = ui.intent("drawer")},
				k.button{key = "open:picker", label = "New…", icon = "plus", on_press = ui.intent("open", {id = "picker"})},
				ui.spacer{key = "gap", grow = 1}, search()},
			counts(p) or false,
			st.drawer and actions(p) or false,
		}
	end,
	intents = {
		inspect_ui = function(st, a)
			st.more, st.drawer = false, false
			if not a.web then deck.actions.dispatch{kind = "native", action = "inspect_ui"} end
		end,
		more = function(st) st.more = not st.more end,
		deck = function(st) st.more = false; deck.actions.dispatch(deck.act("show_no_session")) end,
		open = function(st, a)
			st.more = false
			st.drawer = false
			deck.actions.dispatch(deck.act("set_focus", {widget = WIDGET[a.id]}))
		end,
		drawer = function(st) st.drawer = not st.drawer end,
		-- the Mods page (the desktop's is in deckhand.navigation)
		mods = function(st)
			st.drawer = false
			deck.actions.dispatch(deck.act("set_left_tab", {tab = "mods", keep_layout = true}))
		end,
		services = function(st)
			st.drawer = false
			deck.actions.dispatch(deck.act("set_left_tab", {tab = "services", keep_layout = true}))
		end,
	},
}
