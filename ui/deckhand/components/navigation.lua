-- The navigator's fixed destinations, after the scrolling sessions and Dry Docks.
local PAGES = {fleet = {"Fleet", "deckhand.fleet"}, bell = {"Notifications", "deckhand.notifications"},
	usage = {"Usage", "deckhand.usage"}}

local function dialog(p, st)
	if st.open == "" then return false end
	local title, body
	local page = PAGES[st.open]
	if page then
		title, body = page[1], ui.use(page[2], {key = "overlay:" .. st.open})
	elseif st.open == "folder" then
		title = "Open folder"
		local add = st.path ~= "" and deck.act("add_project", {cwd = st.path}) or nil
		body = ui.row{key = "folder", gap = 6,
			ui.field{key = "path", value = st.path, placeholder = "~/code/project", grow = 1, on_change = ui.intent("path"), on_submit = add},
			ui.button{key = "add", label = "Open", disabled = not add, on_press = add}}
	else
		local chats = st.open == "chats"
		title = chats and "Chats" or "Projects"
		local rows = {}
		for _, x in ipairs(chats and p.chats or p.projects) do
			rows[#rows + 1] = ui.menu_item{key = "choice:" .. x.id, icon = chats and "chat" or "folder",
				label = chats and (x.title ~= "" and x.title or "Untitled chat") or x.label, clip = true,
				disabled = x.missing, selected = not chats and x.id == p.selected, on_press = ui.intent("choose", {id = x.id})}
		end
		body = #rows > 0 and ui.menu{key = "choices", table.unpack(rows)} or ui.text{key = "empty",
			chats and "No open chats" or "Open a folder to add a project", tone = "muted"}
	end
	return ui.dialog{key = "dialog", title = title, modal = true, w = 560, on_toggle = ui.intent("open"),
		body, ui.button{key = "close", label = "Close", on_press = ui.intent("open")}}
end

return ui.component{
	id = "deckhand.navigation", slot = "workspace.navigator", order = 2,
	state = {schema = 1, defaults = {open = "", path = ""}},
	select = function(v)
		local ws, chats = v.workspaces or {}, {}
		for _, x in ipairs((v.sessions or {}).open or {}) do
			if not x.home and (x.project or 0) == 0 then chats[#chats + 1] = x end
		end
		return {projects = ws.items or {}, selected = ws.selected, chats = chats, jobs = (v.tabs or {}).job_count,
			unread = (v.notifications or {}).unread or 0}
	end,
	render = function(p, st)
		local function nav(key, icon, label, desc, action)
			return ui.button{key = key, icon = icon, label = label, desc = desc, w = "grow", h = 27,
				on_press = action or ui.intent("open", {id = key:gsub("^open:", "")})}
		end
		return ui.column{key = "actions", pad = {0, 8, 6, 8}, role = "navigation",
			nav("open:projects", "folder", "Projects", tostring(#p.projects)),
			nav("open:chats", "chat", "Chats", tostring(#p.chats)),
			nav("folder", "folder_open", "Open folder…"),
			nav("jobs", "clock", "All jobs", tostring(p.jobs or 0), deck.act("set_left_tab", {tab = "jobs", keep_layout = true})),
			nav("open:fleet", "deck", "Fleet"),
			nav("open:bell", "bell", "Notifications", tostring(p.unread)),
			nav("open:usage", "clock", "Usage"),
			ui.separator{key = "settings_line"},
			nav("settings", "sliders", "Settings", "⌘,", deck.act("set_focus", {widget = "settings"})),
			dialog(p, st)}
	end,
	compact = function() return ui.row{key = "actions", hidden = true} end,
	intents = {
		open = function(st, a) st.open = st.open == a.id and "" or (a.id or "") end,
		path = function(st, a) st.path = a.value or "" end,
		choose = function(st, a)
			deck.actions.dispatch(st.open == "chats" and deck.act("focus_session", {session = a.id}) or deck.act("select_project", {project_id = a.id}))
			st.open = ""
		end,
	},
}
