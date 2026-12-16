-- No session: start in a project, or add the first one.
local k = ui.kit

local function view(p, compact)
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
		k.card{key = "card", w = "grow", pad = compact and 12 or 24, gap = 16,
			ui.row{key = "brand", w = "grow", gap = 12, align = "center",
				ui.icon{key = "icon", name = "deckhand", w = 64, h = 64},
				ui.column{key = "intro", w = "grow", gap = 4,
					k.title{key = "title", label = "Welcome to Deckhand", w = "grow"},
					ui.text{key = "subtitle", p.available and "Choose a project and an agent to start." or "Add a project folder to start your first session.", tone = "secondary", wrap = true}}},
			k.toolbar{key = "actions", label = "Start work",
				k.button{key = p.available and "new" or "folder", label = p.available and "New session" or "Add project…", icon = "plus", intent = "primary", w = "grow",
					on_press = deck.act("set_focus", {widget = p.available and "picker:new_session" or "picker:add_project"})}},
			#recent > 0 and ui.separator{key = "recent_line"} or false,
			#recent > 0 and ui.column{key = "recent", gap = 4, w = "grow",
				k.section{key = "heading", label = "Recent work"}, table.unpack(recent)} or false}}}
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
