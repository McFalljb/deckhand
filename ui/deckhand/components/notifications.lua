-- deckhand.notifications: the bell (W09 D05; placed by the Bridge's Bell). Newest first; a
-- notification is a destination, never permission to move control: pressing one opens its
-- session (focus_session), its tab (focus_tab) or marks it read; Mark all read and Clear.
-- Web access shows whether browsers can reach this Mac, and Web Push is per browser (each one
-- opts in itself). Reads deck.view.notifications only.
local KIND = {finished = "Finished", waiting = "Waiting", error = "Error", exited = "Exited", job = "Job", update = "Update"}

local ICON = {finished = "check", waiting = "mark_question", error = "alert", exited = "mark_exited", job = "clock", update = "refresh"}
local TONE = {finished = "done", waiting = "waiting", error = "error", exited = "muted"}

local function destination(n)
	if (n.tab or 0) ~= 0 then return deck.act("focus_tab", {tab_id = n.tab}) end
	if (n.session or 0) ~= 0 then return deck.act("focus_session", {session = n.session}) end
	return deck.act("notifications_mark_read", {id = n.id})
end

local function view(p, compact)
	local rows = {}
	for i, n in ipairs(p.items) do
		if i > (compact and 20 or 50) then break end
		local kind = KIND[n.kind] or "Notification"
		local open = (n.tab or 0) ~= 0 or (n.session or 0) ~= 0
		local detail = (n.place or "") ~= "" and n.place or kind
		rows[#rows + 1] = ui.menu_item{key = "n:" .. n.id, pad = {10, 11}, radius = "radius.md", border = "line",
			bg = n.read and "rail" or "sel", on_press = open and ui.intent("visit", {id = not n.read and n.id or nil, destination = destination(n)}) or destination(n),
			ui.icon{key = "icon", name = ICON[n.kind] or "bell", tone = n.read and "muted" or (TONE[n.kind] or "accent")},
			ui.column{key = "copy", gap = 4, w = "grow",
				ui.text{key = "title", (n.title or "") ~= "" and n.title or kind, weight = "semibold", clip = true},
				ui.row{key = "meta", gap = 6,
					ui.badge{key = "status", n.read and "Read" or "Unread", tone = n.read and "muted" or "accent"},
					ui.text{key = "detail", detail, tone = "muted", clip = true},
				},
			},
			(open or not n.read) and ui.badge{key = "action", open and "Open" or "Mark read", tone = "accent"} or false,
		}
	end
	local web = p.web
	return ui.column{key = "bell", gap = 10, w = compact and "grow" or 498, role = "region",
		ui.row{key = "header", gap = 6,
			ui.badge{key = "unread", p.unread .. " unread", tone = p.unread > 0 and "accent" or "muted", live = "polite"},
			ui.spacer{key = "gap", w = "grow"},
			ui.button{key = "read_all", label = "Mark all read", h = 27, fg = "hi", disabled = p.unread == 0, on_press = deck.act("notifications_mark_read", {all = true})},
			ui.button{key = "clear", label = "Clear", h = 27, tone = "muted", disabled = #p.items == 0, on_press = deck.act("notifications_clear")},
		},
		#rows > 0 and ui.scroll{key = "items", max_h = compact and 320 or 410,
			ui.menu{key = "", gap = 6, table.unpack(rows)}}
			or ui.text{key = "empty", "Nothing new", tone = "muted", pad = 14},
		ui.separator{key = "line"},
		ui.text{key = "web", web.listening and ("Web access on · " .. (web.devices or 0) .. " paired · Enable Web Push in each browser.")
			or "Web access is off. Turn it on to use Web Push on browsers and phones.", tone = "muted", wrap = true},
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
	intents = {
		visit = function(_, a)
			if a.id then deck.actions.dispatch(deck.act("notifications_mark_read", {id = a.id})) end
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			deck.actions.dispatch(a.destination)
		end,
	},
}
