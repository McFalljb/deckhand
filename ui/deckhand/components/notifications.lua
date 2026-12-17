-- A notification is a destination, not permission to move control.
local k = ui.kit
local KIND = {finished = "Finished", waiting = "Waiting for you", error = "Error", exited = "Exited", job = "Job", update = "Update"}
local ICON = {finished = k.status_icon("success"), waiting = k.status_icon("waiting"), error = k.status_icon("error"), exited = k.status_icon("stopped"), job = "clock", update = "refresh"}
-- Each kind's colour (POLISH-V2.md Colour): its glyph and its word. A job is the Jobs area's amber.
local INK = {finished = "done", waiting = "waiting", error = "error", exited = "text_secondary", job = "warm", update = "accent"}

local function view(p, st, compact)
	local rows = {}
	for _, n in ipairs(p.items) do
		local kind = KIND[n.kind] or "Notification"
		local tab, session = (n.tab or 0) ~= 0, (n.session or 0) ~= 0
		local destination = tab and deck.act("focus_tab", {tab_id = n.tab}) or session and deck.act("focus_session", {session = n.session})
		local title = (n.title or "") ~= "" and n.title or kind
		local place = (n.place or "") ~= "" and " · " .. n.place or ""
		local action = destination and (tab and "Open tab" or "Open session") or not n.read and "Mark read" or nil
		local detail = (n.read and "Read" or "Unread") .. (title ~= kind and " · " .. kind or "") .. place
		local ink = INK[n.kind] or "text_secondary"
		-- The kind leads the second line in its colour; read state and place stay quiet.
		local named = title ~= kind
		local line = ui.row{key = "meta", w = "100%",
			named and ui.text{key = "state", kind, size = "caption", fg = ink} or false,
			ui.text{key = "secondary", (named and " · " or "") .. (n.read and "Read" or "Unread") .. place, size = "caption", fg = "text_secondary", clip = true, elide = "end"}}
		if n.code == "project_account_unavailable" or n.code == "project_harness_unreadable" then
			rows[#rows + 1] = ui.use("deckhand.harness", {key = "notice:" .. n.id})
		elseif action then
			local item = k.list_row{key = "n:" .. n.id, label = title, icon = ICON[n.kind] or "bell", secondary = detail, fg = ink,
				status = ui.text{key = "action", action, tone = "accent"},
				[4] = ui.tooltip{key = "tip", action .. ": " .. title},
				on_press = destination and ui.intent("visit", {id = not n.read and n.id or nil, destination = destination})
					or deck.act("notifications_mark_read", {id = n.id})}
			-- the button's fg inks the glyph; the title keeps the text colour
			item[1][1].fg, item[1][2] = "text", line
			rows[#rows + 1] = item
		else
			rows[#rows + 1] = ui.row{key = "n:" .. n.id, pad = {4, 8}, gap = 8, align = "center",
				ui.icon{key = "icon", name = ICON[n.kind] or "bell", fg = ink},
				ui.column{key = "copy", gap = 4, w = "grow", ui.text{key = "title", title, wrap = true}, line}}
		end
	end
	local web = p.web
	return ui.column{key = "bell", gap = 12, w = compact and "grow" or 496, role = "region",
		ui.row{key = "header", gap = 8, align = "center",
			ui.text{key = "unread", p.unread .. " unread", w = "grow", tone = "secondary", live = "polite"},
			k.icon_button{key = "more", label = "Notification actions", icon = "more", disabled = #rows == 0, on_press = ui.intent("more")},
			st.more and k.menu{key = "notification_menu", label = "Notification actions", w = 224, on_toggle = ui.intent("more"),
				k.menu_item{key = "read_all", label = "Mark all read", disabled = p.unread == 0, on_press = ui.intent("more", {read = true})},
				k.menu_item{key = "clear", label = "Clear notifications", intent = "danger", on_press = ui.intent("more", {clear = true})}} or false},
		#rows > 0 and ui.scroll{key = "items", max_h = compact and 320 or 416,
			ui.focus_group{key = "notices", nav = "vertical", gap = 4, table.unpack(rows)}}
			or k.feedback{key = "empty", kind = "empty", label = "No notifications"},
		ui.separator{key = "line"},
		ui.text{key = "web", web.listening and ("Web access on" .. (web.devices and " · " .. web.devices .. " paired" or "") .. ". Enable Web Push in each browser.")
			or "Web access is off. Turn it on to use Web Push on browsers and phones.", tone = "secondary", wrap = true}}
end

return ui.component{
	id = "deckhand.notifications",
	state = {schema = 1, defaults = {more = false}},
	select = function(v)
		local n = v.notifications or {}
		return {unread = n.unread or 0, items = n.items or {}, web = n.web or {}}
	end,
	render = function(p, st) return view(p, st, false) end,
	compact = function(p, st) return view(p, st, true) end,
	intents = {
		more = function(st, a)
			st.more = not st.more
			if a.read then deck.actions.dispatch(deck.act("notifications_mark_read", {all = true})) end
			if a.clear then deck.actions.dispatch(deck.act("notifications_clear")) end
		end,
		visit = function(_, a)
			if a.id then deck.actions.dispatch(deck.act("notifications_mark_read", {id = a.id})) end
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			deck.actions.dispatch(a.destination)
		end,
	},
}
