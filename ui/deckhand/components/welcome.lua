-- No session: start in a project, or add the first one.
local k = ui.kit

-- kit.list_row always sets its title in medium; a recent session is ordinary text.
local function recent_row(p)
	return ui.button{key = p.key, label = p.label, hide_label = true, w = "grow", min_h = 44, pad = {4, 8}, gap = 10,
		radius = "radius.md", on_press = p.on_press,
		ui.icon{key = "icon", name = p.icon, fg = "text_secondary"},
		ui.column{key = "copy", w = "grow", gap = 2,
			ui.text{key = "title", p.label, clip = true, elide = "end"},
			ui.text{key = "secondary", p.secondary, size = "caption", fg = "text_secondary", clip = true, elide = "end"}}}
end

local function view(p, compact)
	if p.setup then return ui.column{key = "welcome", grow = 1} end
	local recent = {}
	for _, x in ipairs(p.recent) do
		recent[#recent + 1] = recent_row{key = "recent:" .. x.id, label = (x.title or "") ~= "" and x.title or "Untitled session",
			icon = "clock", secondary = p.projects[x.project_id],
			on_press = deck.act("open_session", {project_id = x.project_id, pi_session_id = x.resume_id or x.id})}
	end
	if p.selected then
		recent[#recent + 1] = recent_row{key = "project", label = p.projects[p.selected], icon = "folder",
			secondary = "Last selected project · " .. p.host, on_press = deck.act("set_focus", {widget = "picker:projects"})}
	end
	-- No project yet: the one thing to do is add one. Otherwise start a session, open a folder or a chat.
	local actions = k.toolbar{key = "actions", label = "Start work", justify = "center",
		k.button{key = p.available and "new" or "folder", label = p.available and "New session" or "Add project…", icon = "plus", intent = "primary",
			on_press = deck.act("set_focus", {widget = p.available and "picker:new_session" or "picker:add_project"})},
		p.available and k.button{key = "open_folder", label = "Open folder", icon = "folder_open", on_press = deck.act("set_focus", {widget = "picker:open_folder"})} or false,
		p.available and k.button{key = "new_chat", label = "New chat", icon = "chat", on_press = deck.act("set_focus", {widget = "picker:new_chat"})} or false}
	return ui.column{key = "welcome", grow = 1, pad = compact and 8 or 24, align = "center", justify = "center", role = "region",
		ui.scroll{key = "content", w = "grow", max_w = 480,
			ui.column{key = "intro", w = "grow", gap = 8, align = "center", pad = {0, 0, 24, 0},
				ui.icon{key = "icon", name = "deckhand", w = compact and 48 or 56, h = compact and 48 or 56},
				ui.text{key = "title", "Welcome to Deckhand", size = compact and "heading" or "display", role = "heading", justify = "center", wrap = true},
				ui.text{key = "subtitle", p.available and "Choose a project and an agent to start." or "Add a project folder to start your first session.",
					fg = "text_secondary", justify = "center", wrap = true}},
			actions,
			#recent > 0 and ui.column{key = "recent", gap = 2, w = "grow", pad = {32, 0, 0, 0},
				ui.text{key = "heading", "Recent work", size = "caption", weight = "medium", fg = "text_secondary", role = "heading", pad = {0, 8, 4, 8}},
				table.unpack(recent)} or false}}
end

return ui.component{
	id = "deckhand.welcome",
	select = function(v)
		local ws, ss = v.workspaces or {}, v.sessions or {}
		local mac = v.client.caps.local_window
		local projects, recent, available = {}, {}, false
		for _, x in ipairs(ws.items or {}) do
			if not x.hidden and not x.missing and x.group ~= "chats" then
				available = true
				if (x.machine or 0) == 0 then
					projects[x.id] = (x.name or "") ~= "" and x.name or x.label
				end
			end
		end
		for _, x in ipairs(ss.history or {}) do
			if projects[x.project_id] and not x.hidden and not x.gone then
				local i = 1
				while recent[i] and (recent[i].updated_ts or 0) >= (x.updated_ts or 0) do i = i + 1 end
				if i <= 3 then table.insert(recent, i, x); recent[4] = nil end
			end
		end
		return {available = available, setup = (v.status or {}).focus_widget == "setup" and (mac or (v.window or {}).setup ~= nil),
			host = ws.host or "Deckhand host",
			projects = projects, selected = projects[ws.selected] and ws.selected, recent = recent}
	end,
	render = function(p) return view(p, false) end,
	compact = function(p) return view(p, true) end,
}
