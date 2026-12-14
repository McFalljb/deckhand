-- Projects and Chats are library destinations, not core focus-widget names.
-- Give each opening a fresh picker instance so a previous filter or flags never carry over.
return ui.component{
	id = "deckhand.projects",
	state = {schema = 1, defaults = {page = "", serial = 0}},
	select = function(v)
		local ss, ws = v.sessions or {}, v.workspaces or {}
		local chats = ss.chat_history or {}
		local id = chats[1] and chats[1].project_id
		local n, count = #chats, #(ws.items or {})
		for _, x in ipairs(ws.items or {}) do
			if x.id == id or (not id and (x.machine or 0) == 0 and (x.label or ""):lower() == "chats") then
				id, count = x.id, count - 1
				break
			end
		end
		for _, x in ipairs(ss.open or {}) do
			if not x.home and ((x.project or 0) == 0 or x.project == id) then n = n + 1 end
		end
		return {projects = count, chats = n}
	end,
	render = function(p, st)
		return ui.column{key = "links",
			ui.button{key = "open:projects", icon = "folder", label = "Projects", desc = tostring(p.projects), w = "grow", h = 27,
				on_press = ui.intent("open", {page = "picker"})},
			ui.button{key = "open:chats", icon = "chat", label = "Chats", desc = tostring(p.chats), w = "grow", h = 27,
				on_press = ui.intent("open", {page = "chats"})},
			st.page ~= "" and ui.use("deckhand." .. st.page, {key = st.page .. ":" .. st.serial}) or false}
	end,
	intents = {open = function(st, a) st.page, st.serial = a.page, st.serial + 1 end},
}
