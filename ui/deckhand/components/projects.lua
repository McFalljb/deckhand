-- The links and the keyboard shortcut share the picker focus. A mode is
-- good for one opening: Escape and Cmd-K change focus without an intent.
local opening, focused, consumed = 0, false, 0

local function view(p, st, compact)
	local dialog
	if p.focused then
		local mode = st.opening == opening and st.serial == p.serial and st.mode or p.request or "start"
		local function open(id) return ui.intent("open", {mode = id, serial = p.serial}) end
		local close = deck.act("set_focus", {widget = ""})
		if mode == "rename_project" then
			dialog = ui.dialog{key = "rename", title = "Rename project", modal = true, w = compact and "grow" or 420, on_toggle = close,
				ui.field{key = "rename_text", value = p.name, placeholder = "Project name (empty: the folder’s)", w = "grow",
					on_submit = ui.intent("rename", {project = p.selected})}}
		elseif mode == "new_chat" then
			dialog = ui.use("deckhand.chats", {key = "new_chat"})
		elseif mode == "chats" then
			dialog = ui.use("deckhand.chats", {key = "chats"})
		else
			dialog = ui.dialog{key = "library", modal = true, w = compact and "grow" or 920, pad = 1, gap = 1, on_toggle = close,
				ui.row{key = "head", h = 48, pad = {0, 14}, gap = 8,
					ui.text{key = "title", mode == "projects" and "Projects" or "Start work", w = "grow", role = "heading", weight = "semibold"},
					ui.button{key = "dock", label = "Create Dry Dock", icon = "anchor", bg = "dock_bg", fg = "dock_accent", border = "dock_line",
						on_press = deck.act("set_focus", {widget = "dry_dock"})},
					ui.button{key = "close", icon = "close", tone = "muted", on_press = close}},
				ui.separator{key = "line"},
				(st.folder == opening or mode == "add_project") and ui.field{key = "path", placeholder = "Absolute folder path on this Mac · Enter to add project", bg = "bg_field", h = 34, on_submit = ui.intent("add")}
					or ui.use("deckhand.picker", {key = mode == "new_session" and "new_session" or "picker"}),
				ui.separator{key = "footer_line"},
				ui.row{key = "footer", pad = {8, 12}, gap = 6, wrap = compact,
					ui.button{key = "folder", icon = "folder_open", label = st.folder == opening and "Cancel" or p.projects == 0 and "Add project…" or "Open folder…", tone = "muted", on_press = p.web and ui.intent("folder") or ui.intent("run", {act = {kind = "native", action = "add_project"}})},
					p.missing and ui.button{key = "forget", label = "Forget missing", on_press = deck.act("projects_forget_missing")} or false,
					ui.text{key = "gap", compact and "" or "Still in " .. p.place, tone = "muted", clip = true, w = "grow"},
					ui.button{key = "new_chat", label = "New chat", icon = "chat", border = "line", disabled = not p.chat, on_press = p.chat and open("new_chat") or nil},
					ui.button{key = "chats", label = "Chats →", fg = "hi", on_press = open("chats")}}}
		end
	end
	if compact or not p.left then return ui.column{key = "overlay", dialog} end
	return ui.column{key = "links",
		ui.button{key = "open:projects", icon = "folder", label = "Projects", desc = tostring(p.projects), w = "grow", h = 29,
			on_press = ui.intent("open", {mode = "projects", serial = p.serial})},
		ui.row{key = "chat_links", gap = 4,
			ui.button{key = "open:chats", icon = "chat", label = "Chats", desc = tostring(p.chats), w = "grow", h = 29,
				on_press = ui.intent("open", {mode = "chats", serial = p.serial})},
			ui.button{key = "open:new_chat", icon = "plus", h = 29, tone = "muted", disabled = not p.chat,
				on_press = p.chat and ui.intent("open", {mode = "new_chat", serial = p.serial}) or nil,
				ui.tooltip{key = "tip", "New chat"}}}, dialog}
end

return ui.component{
	id = "deckhand.projects", slot = "picker.library",
	state = {schema = 1, defaults = {}},
	select = function(v)
		local ss, ws = v.sessions or {}, v.workspaces or {}
		local n, count, missing, id = 0, 0, false
		for _, x in ipairs(ws.items or {}) do
			if x.group == "chats" then
				if (x.machine or 0) == 0 and not x.missing then id = x.id end
			else
				count = count + 1
				if x.missing then missing = true end
			end
		end
		for _, x in ipairs(ss.open or {}) do if id and not x.home and x.project == id then n = n + 1 end end
		for _, x in ipairs(ss.chat_history or {}) do if id and x.project_id == id then n = n + 1 end end
		local status, window = v.status or {}, v.window or {}
		local r = window.request or {}
		local target = status.focus_widget == "picker" and status.focus_target
		local serial = r.serial or 0
		local active = status.focus_widget == "picker"
		if active and not focused then opening = opening + 1 end
		if not active then consumed = serial end
		focused = active
		local place = ({inventory = "All workspace tools", all_jobs = "All jobs", files = "IDE", jobs = "Jobs", tools = "Tools", docks = "Dry Docks"})[status.left_tab]
		return {place = place or (status.home_open and "Atlas") or ((v.tabs or {}).session_title or "Sessions"), projects = count, chats = n, chat = id, missing = missing, focused = active,
			selected = ws.selected, name = window.rename_name, request = target or (serial > consumed and r.id), serial = serial,
			left = status.left_open ~= false, web = (v.client or {}).platform == "web"}
	end,
	render = function(p, st, ctx)
		if ctx.placement == "idle" then return ui.row{key = "closed", hidden = true} end
		return view(p, st, ctx.profile == "compact")
	end,
	intents = {
		open = function(st, a)
			st.mode, st.opening, st.serial, st.folder = a.mode, focused and opening or opening + 1, a.serial, nil
			deck.actions.dispatch(deck.act("set_focus", {widget = "picker"}))
		end,
		rename = function(st, a)
			deck.actions.dispatch(deck.act("rename_project", {project_id = a.project, name = a.value or ""}))
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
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
