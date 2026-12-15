-- deckhand.session_actions: the phone's Bridge controls (W15; workspace.navigator, under
-- deckhand.sidebar's tab strip). The same as the desktop navigator's view bar and row menu
-- (deckhand.sidebar): All / Needs you (set_sidebar_view), the sort menu (set_sort), Hidden
-- (set_filter show_hidden), and … for the session on screen: Pin / Unpin (set_pinned), Hide /
-- Show (set_hidden), Mark as unread (set_unread on its active tab), Rename project…
-- (rename_project) and Close session (close_session: the core asks while something runs).
-- Desktop: nothing (deckhand.sidebar has them, with a right-click on any row).
-- Reads deck.view.sessions and deck.view.workspaces (as the sidebar does).
local k = ui.kit
local SORTS = {"recent", "name", "created", "attention"}
local SORT_LABEL = {recent = "Recent", name = "Name", created = "Created", attention = "Needs you first"}

local ROW_OPS = {
	pin = function(a) return deck.act("set_pinned", {pi_session_id = a.sid, pinned = a.on}) end,
	hide = function(a) return deck.act("set_hidden", {pi_session_id = a.sid, hidden = a.on}) end,
	unread = function(a) return deck.act("set_unread", {tab_id = a.tab, pi_session_id = a.sid, unread = not a.seen}) end,
	close = function(a) return deck.act("close_session", {session = a.session}) end,
}

local function view(p, st)
	local s = p.cur
	local function chip(id, label, active)
		return k.button{key = "view:" .. id, label = label, selected = active, intent = "quiet",
			on_press = ui.intent("view", {id = id, on = not active})}
	end
	local selected = p.waiting and (p.pinned and "Waiting + Pinned" or "Waiting") or p.pinned and "Pinned"
	local kids = {
		ui.field{key = "filter", label = "Find sessions", value = p.filter, icon = "search", placeholder = "Find sessions", min_h = 44, w = "grow",
			bg = "bg_field", border = "line_strong", radius = "radius.md", on_change = ui.intent("query"), on_toggle = ui.intent("clear")},
		ui.column{key = "view_bar", gap = 4,
			k.toolbar{key = "views", label = "Session filters",
				chip("all", "All", p.view ~= "attention" and not p.running and not selected),
				chip("attention", "Needs you", p.view == "attention"), chip("working", "Working", p.running),
				k.button{key = "filters", label = selected or "Filters", selected = not not selected, intent = "quiet",
					icon = st.filters and "chevron_down" or "chevron_right", on_press = ui.intent("filters")}},
			st.filters and k.toolbar{key = "extra", label = "More filters",
				chip("waiting", "Waiting", p.waiting), chip("pinned", "Pinned", p.pinned)} or false,
			k.toolbar{key = "manage", label = "Session list actions",
				ui.use("deckhand.sidebar", {key = "phone_machines"}),
				k.button{key = "sort", label = "Sort: " .. (SORT_LABEL[p.sort] or "Recent"), intent = "quiet", on_press = ui.intent("sort")},
				ui.toggle{key = "show_hidden", label = "Hidden", on = p.show_hidden,
					on_toggle = deck.act("set_filter", {show_hidden = not p.show_hidden})},
				k.icon_button{key = "more", label = "Actions for " .. (s and s.title or "this session"), icon = "more", disabled = s == nil,
					on_press = ui.intent("menu")}},
		},
	}
	if st.sorting then
		local items = {}
		for i, by in ipairs(SORTS) do
			items[i] = k.menu_item{key = by, label = SORT_LABEL[by], selected = p.sort == by, icon = p.sort == by and "check" or nil,
				on_press = ui.intent("sort", {by = by})}
		end
		kids[#kids + 1] = k.menu{key = "sort_menu", label = "Sort sessions", w = 190, on_toggle = ui.intent("sort"), table.unpack(items)}
	end
	if st.open and s ~= nil then
		local sid = s.pi_session_id or ""
		kids[#kids + 1] = k.menu{key = "row_menu", on_toggle = ui.intent("menu"), label = (s.title or "") ~= "" and s.title or "Untitled session",
			k.menu_item{key = "pin", label = s.pinned and "Unpin" or "Pin", disabled = sid == "",
				on_press = ui.intent("row_do", {op = "pin", sid = sid, on = not s.pinned})},
			k.menu_item{key = "hide", label = s.hidden and "Show" or "Hide", disabled = sid == "",
				on_press = ui.intent("row_do", {op = "hide", sid = sid, on = not s.hidden})},
			k.menu_item{key = "unread", label = s.unseen and "Mark as read" or "Mark as unread", disabled = (s.active_tab or 0) == 0,
				on_press = ui.intent("row_do", {op = "unread", seen = s.unseen, sid = s.unseen and sid ~= "" and sid or nil,
					tab = (not s.unseen or sid == "") and s.active_tab or nil})},
			p.project and k.menu_item{key = "rename_project", label = "Rename project…", disabled = p.project == nil,
				on_press = p.project and ui.intent("rename", {project = p.project.id, name = p.project.name}) or nil} or false,
			k.menu_item{key = "close", label = "Close session", intent = "danger", on_press = ui.intent("row_do", {op = "close", session = s.id})},
		}
	end
	if st.rename ~= 0 then
		kids[#kids + 1] = ui.column{key = "rename_form", gap = 8,
			k.field{key = "rename_name", label = "Project name", value = st.rename_text, help = "Leave blank to use the folder name.",
				on_change = ui.intent("rename_text"), on_submit = ui.intent("rename_save")},
			k.toolbar{key = "actions", label = "Rename project", justify = "end",
				k.button{key = "rename_cancel", label = "Cancel", on_press = ui.intent("rename", {project = st.rename})},
				k.button{key = "rename_save", label = "Save", intent = "primary", on_press = ui.intent("rename_save")}},
		}
	end
	return ui.column{key = "session_actions", gap = 4, table.unpack(kids)}
end

return ui.component{
	id = "deckhand.session_actions",
	slot = "workspace.navigator",
	order = 5, -- under the sessions
	state = {schema = 1, defaults = {open = false, rename = 0, rename_text = ""}},
	select = function(v)
		local ws, ss = v.workspaces or {}, v.sessions or {}
		local cur, project
		for _, s in ipairs(ss.open or {}) do if s.id == (ss.current or 0) and not s.home then cur = s end end
		for _, pr in ipairs(ws.items or {}) do
			if cur and (pr.machine or 0) == 0 and pr.group ~= "chats" and pr.id == cur.project and (cur.project or 0) ~= 0 then project = {id = pr.id, name = pr.name or ""} end
		end
		return {cur = cur, project = project, filter = ss.filter or "", running = ss.only_running, waiting = ss.only_waiting, pinned = ss.only_pinned,
			view = ss.view or "projects", sort = ss.sort or "recent", show_hidden = ss.show_hidden == true}
	end,
	render = function() return ui.column{key = "session_actions", hidden = true} end,
	compact = function(p, st) return view(p, st) end,
	intents = {
		filters = function(st) st.filters = not st.filters end,
		query = function(st, a) deck.actions.dispatch(deck.act("set_filter", {text = a.value or ""})) end,
		clear = function() deck.actions.dispatch(deck.act("set_filter", {text = ""})) end,
		view = function(st, a)
			if a.id ~= "all" and a.id ~= "attention" then
				deck.actions.dispatch(deck.act("set_filter", {[a.id == "working" and "running" or a.id] = a.on}))
				return
			end
			deck.actions.dispatch(deck.act("set_filter", {running = false, waiting = false, pinned = false}))
			deck.actions.dispatch(deck.act("set_sidebar_view", {view = a.id == "attention" and "attention" or "projects"}))
		end,
		sort = function(st, a)
			st.open, st.sorting = false, not st.sorting
			if a.by then deck.actions.dispatch(deck.act("set_sort", {section = "sessions", by = a.by})) end
		end,
		menu = function(st) st.sorting, st.open = false, not st.open end,
		row_do = function(st, a)
			st.open = false
			local op = ROW_OPS[a.op]
			if op then deck.actions.dispatch(op(a)) end
		end,
		rename = function(st, a)
			st.open = false
			if st.rename == a.project then st.rename = 0 else st.rename, st.rename_text = a.project or 0, a.name or "" end
		end,
		rename_text = function(st, a) st.rename_text = a.value or "" end,
		rename_save = function(st)
			if st.rename ~= 0 then
				deck.actions.dispatch(deck.act("rename_project", {project_id = st.rename, name = st.rename_text}))
			end
			st.rename = 0
		end,
	},
}
