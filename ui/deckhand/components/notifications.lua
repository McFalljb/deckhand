-- deckhand.notifications: the bell (W09 D05; placed by the Bridge's Bell). Newest first; a
-- notification is a destination, never permission to move control: pressing one opens its
-- session (focus_session), its tab (focus_tab) or marks it read; Mark all read and Clear.
-- Web access shows whether browsers can reach this Mac, and Web Push is per browser (each one
-- opts in itself). Reads deck.view.notifications only.
local KIND = {finished = "Finished", waiting = "Waiting", error = "Error", job = "Job", update = "Update"}

local function destination(n)
	if (n.tab or 0) ~= 0 then return deck.act("focus_tab", {tab_id = n.tab}) end
	if (n.session or 0) ~= 0 then return deck.act("focus_session", {session = n.session}) end
	return deck.act("notifications_mark_read", {id = n.id})
end

local function view(p, compact)
	local rows = {}
	for i, n in ipairs(p.items) do
		if i > (compact and 20 or 50) then break end
		rows[#rows + 1] = ui.menu_item{key = "n:" .. n.id, label = n.title ~= "" and n.title or (KIND[n.kind] or n.kind),
			desc = (KIND[n.kind] or n.kind) .. ((n.place or "") ~= "" and (" · " .. n.place) or ""),
			tone = n.read and "muted" or nil, on_press = destination(n)}
	end
	local web = p.web
	return ui.column{key = "bell", gap = 6, pad = 8, bg = "bg_elevated", border = "line", radius = "radius.md", role = "dialog",
		ui.row{key = "header", gap = 6, align = "center",
			ui.text{key = "title", "Notifications", weight = "semibold", role = "heading"},
			ui.badge{key = "unread", tostring(p.unread), tone = "accent", live = "polite"},
			ui.spacer{key = "gap", grow = 1},
			ui.button{key = "read_all", label = "Mark all read", disabled = p.unread == 0, on_press = deck.act("notifications_mark_read", {all = true})},
			ui.button{key = "clear", label = "Clear", disabled = #p.items == 0, on_press = deck.act("notifications_clear")},
		},
		#rows > 0 and ui.menu{key = "items", table.unpack(rows)} or ui.text{key = "empty", "Nothing new", tone = "muted"},
		ui.text{key = "web", web.listening and ("Web access on · " .. (web.devices or 0) .. " browsers paired · Web Push is per browser")
			or "Web access off: browsers and phones get no Web Push", tone = "muted", wrap = true},
	}
end

return ui.component{
	id = "deckhand.notifications",
	select = function(v)
		local n = v.notifications or {}
		return {unread = n.unread or 0, items = n.items or {}, web = n.web or {}}
	end,
	render = function(p) return view(p, false) end,
	compact = function(p) return view(p, true) end,
}
