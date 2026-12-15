-- No session: a project, an ad-hoc folder or a chat. Never launch on selection.
local k = ui.kit

local function view(p, st, compact)
	if p.setup then return ui.column{key = "welcome", grow = 1} end
	local recent = {}
	for _, x in ipairs(p.recent) do
		recent[#recent + 1] = k.list_row{key = "recent:" .. x.id, label = (x.title or "") ~= "" and x.title or "Untitled session",
			icon = "clock", secondary = p.projects[x.project_id],
			on_press = deck.act("open_session", {project_id = x.project_id, pi_session_id = x.resume_id or x.id})}
	end
	if p.selected then
		recent[#recent + 1] = k.list_row{key = "project", label = p.projects[p.selected], icon = "folder",
			secondary = "Last selected project · " .. p.host, on_press = deck.act("set_focus", {widget = "picker:projects"})}
	end
	return ui.column{key = "welcome", grow = 1, pad = compact and 8 or 16, align = "center", justify = "center", role = "region",
		ui.scroll{key = "content", w = "grow", max_w = 520,
		k.card{key = "card", w = "grow", pad = compact and 12 or 24, gap = 12,
			ui.row{key = "brand", w = "grow", gap = 8, align = "center",
				ui.icon{key = "icon", name = "deckhand", w = 64, h = 64},
				k.title{key = "title", label = "Welcome to Deckhand", w = "grow"}},
			ui.text{key = "subtitle", "Start a session in a project, or chat outside a project.", tone = "secondary", wrap = true},
			k.toolbar{key = "actions", label = "Start work",
				k.button{key = "new", label = "New session", icon = "plus", intent = "primary", on_press = deck.act("set_focus", {widget = "picker:choose"})},
				k.button{key = "open_folder", label = "Open in IDE…", icon = "folder_open", disabled = not p.can_open,
					on_press = p.can_open and {kind = "native", action = "open_folder"} or nil,
					ui.tooltip{key = "tip", "Browse a folder or file without adding a project"}},
				k.button{key = "new_chat", label = "New chat", icon = "chat", on_press = deck.act("set_focus", {widget = "picker:new_chat"})}},
			not p.can_open and k.feedback{key = "host", kind = "mac", label = "Open in IDE", host = p.host,
				detail = "Browse a folder or file without adding a project"} or false,
			#recent > 0 and ui.column{key = "recent", gap = 4, w = "grow",
				k.section{key = "heading", label = "Recent work"}, table.unpack(recent)} or false,
			ui.separator{key = "line", w = "grow"},
			k.toolbar{key = "other", label = "Project options",
				k.button{key = "folder", label = "Add project…", intent = "quiet", icon = "plus",
					on_press = not p.mac and ui.intent("folder") or deck.act("set_focus", {widget = "picker:add_project"})},
				k.button{key = "docks", label = "Dry Docks", intent = "quiet", icon = "anchor", fg = ui.tokens.dock_accent or "green",
					on_press = deck.act("set_left_tab", {tab = "docks", keep_layout = true})}},
			not p.mac and st.folder and k.field{key = "path", label = "Absolute folder path on " .. p.host, help = "Press Enter to add the project.",
				on_submit = ui.intent("add")} or false}}}
end

return ui.component{
	id = "deckhand.welcome",
	state = {schema = 1, defaults = {folder = false}},
	select = function(v)
		local ws, ss = v.workspaces or {}, v.sessions or {}
		local mac = v.client.caps.local_window
		local projects, recent = {}, {}
		for _, x in ipairs(ws.items or {}) do
			if not x.hidden and not x.missing and (x.machine or 0) == 0 and x.group ~= "chats" then
				projects[x.id] = (x.name or "") ~= "" and x.name or x.label
			end
		end
		for _, x in ipairs(ss.history or {}) do
			if projects[x.project_id] and not x.hidden and not x.gone then
				local i = 1
				while recent[i] and (recent[i].updated_ts or 0) >= (x.updated_ts or 0) do i = i + 1 end
				if i <= 3 then table.insert(recent, i, x); recent[4] = nil end
			end
		end
		return {mac = mac, setup = (v.status or {}).focus_widget == "setup" and (mac or (v.window or {}).setup ~= nil),
			can_open = mac and ws.open_folder ~= false, host = ws.host or "Deckhand host",
			projects = projects, selected = projects[ws.selected] and ws.selected, recent = recent}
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
