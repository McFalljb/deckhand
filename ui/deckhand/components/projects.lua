-- The links and the keyboard shortcut share the picker focus. A mode is
-- good for one opening: Escape and Cmd-K change focus without an intent.
local opening, focused = 0, false

local function view(p, st, compact)
	local dialog
	if p.focused then
		local mode = st.opening == opening and st.mode or "start"
		local close = deck.act("set_focus", {widget = ""})
		if mode == "chats" then
			dialog = ui.use("deckhand.chats", {key = "chats"})
		else
			dialog = ui.dialog{key = "library", modal = true, w = compact and "grow" or 920, pad = 1, gap = 1, on_toggle = close,
				ui.row{key = "head", h = 48, pad = {0, 14}, gap = 8,
					ui.text{key = "title", mode == "projects" and "Projects" or "Start work", w = "grow", role = "heading", weight = "semibold"},
					ui.button{key = "dock", label = "Create Dry Dock", icon = "branch", bg = "dock_bg", fg = "dock_accent", border = "dock_line",
						on_press = deck.act("set_focus", {widget = "dry_dock"})},
					ui.button{key = "close", icon = "close", tone = "muted", on_press = close}},
				ui.separator{key = "line"},
				ui.use("deckhand.picker", {key = "picker"}),
				ui.separator{key = "footer_line"},
				ui.row{key = "footer", pad = {8, 12}, gap = 6, wrap = compact,
					ui.button{key = "folder", icon = "folder_open", label = "Open folder…", tone = "muted", on_press = p.web and ui.intent("folder") or ui.intent("run", {act = {kind = "native", action = "add_project"}})},
					p.missing and ui.button{key = "forget", label = "Forget missing", on_press = deck.act("projects_forget_missing")} or false,
					ui.text{key = "gap", compact and "" or "Still in " .. p.place, tone = "muted", clip = true, w = "grow"},
					ui.button{key = "new_chat", label = "New chat", border = "line", on_press = ui.intent("run", {act = p.chat and deck.act("new_chat", {project_id = p.chat}) or {kind = "native", action = "new_chat"}})},
					ui.button{key = "chats", label = "Chats →", fg = "hi", on_press = ui.intent("open", {mode = "chats"})}},
				st.folder == opening and ui.field{key = "path", placeholder = "Folder on this Mac · Enter to open", bg = "bg_field", on_submit = ui.intent("add")} or false}
		end
	end
	if compact or not p.left then return dialog end
	return ui.column{key = "links",
		ui.button{key = "open:projects", icon = "folder", label = "Projects", desc = tostring(p.projects), w = "grow", h = 29,
			on_press = ui.intent("open", {mode = "projects"})},
		ui.button{key = "open:chats", icon = "chat", label = "Chats", desc = tostring(p.chats), w = "grow", h = 29,
			on_press = ui.intent("open", {mode = "chats"})}, dialog}
end

return ui.component{
	id = "deckhand.projects", slot = "picker.library",
	state = {schema = 1, defaults = {}},
	select = function(v)
		local ss, ws = v.sessions or {}, v.workspaces or {}
		local chats = ss.chat_history or {}
		local id = chats[1] and chats[1].project_id
		local n, count, missing = #chats, #(ws.items or {}), false
		for _, x in ipairs(ws.items or {}) do
			if x.missing then missing = true end
			if x.id == id or (not id and (x.machine or 0) == 0 and (x.label or ""):lower() == "chats") then
				id, count = x.id, count - 1
			end
		end
		for _, x in ipairs(ss.open or {}) do
			if not x.home and ((x.project or 0) == 0 or x.project == id) then n = n + 1 end
		end
		local status = v.status or {}
		local active = status.focus_widget == "picker"
		if active and not focused then opening = opening + 1 end
		focused = active
		local place = ({inventory = "All workspace tools", all_jobs = "All jobs", files = "IDE", jobs = "Jobs", tools = "Tools", docks = "Dry Docks"})[status.left_tab]
		return {place = place or (status.home_open and "Atlas") or ((v.tabs or {}).session_title or "Sessions"), projects = count, chats = n, chat = id, missing = missing, focused = active,
			left = status.left_open ~= false, web = (v.client or {}).platform == "web"}
	end,
	render = function(p, st) return view(p, st, false) end,
	compact = function(p, st) return view(p, st, true) end,
	intents = {
		open = function(st, a)
			st.mode, st.opening = a.mode, focused and opening or opening + 1
			deck.actions.dispatch(deck.act("set_focus", {widget = "picker"}))
		end,
		folder = function(st) st.folder = st.folder ~= opening and opening or nil end,
		add = function(st, a)
			if (a.value or "") == "" then return end
			st.folder = nil
			deck.actions.dispatch(deck.act("add_project", {cwd = a.value}))
		end,
		run = function(st, a)
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			deck.actions.dispatch(a.act)
		end,
	},
}
