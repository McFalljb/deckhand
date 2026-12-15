-- The links and the keyboard shortcut share the picker focus. A mode is
-- good for one opening: Escape and Cmd-K change focus without an intent.
local opening, focused, consumed = 0, false, 0

local function new_menu(p, compact, close)
	local rows = {}
	local function row(key, label, icon, action)
		rows[#rows + 1] = ui.menu_item{key = key, label = label, icon = icon, h = compact and 44 or 37,
			w = "grow", clip = true, desc = not compact and "⌘" .. (#rows + 1) or nil, disabled = not action, on_press = action}
	end
	local function start(project, chat)
		if not project then return end
		local only = p.only
		if only and not project.remote then
			local args = {project_id = project.id}
			if only ~= "pi" then args.harness = only end
			return ui.intent("run", {act = deck.act(only == "pi" and "new_chat" or "new_claude_session", args)})
		end
		if not chat and project.id ~= p.selected then return ui.intent("current", {id = project.id}) end
		return deck.act("set_focus", {widget = chat and "picker:new_chat" or "picker:new_session"})
	end
	row("current", "New session in " .. (p.current and p.current.name or "current project"), "plus", start(p.current))
	row("pick", "New session in…", "folder", deck.act("set_focus", {widget = "picker:choose"}))
	row("chat", "New chat", "chat", start(p.chat and {id = p.chat}, true))
	row("dock", "New Dry Dock", "anchor", deck.act("set_focus", {widget = "dry_dock"}))
	row("add", "Add project…", "plus", deck.act("set_focus", {widget = "picker:add_project"}))
	row("folder", "Open folder…" .. p.folder_note, "folder_open", p.can_open and
		ui.intent("run", {act = {kind = "native", action = "open_folder"}}) or nil)
	return ui.dialog{key = "new", title = "New…", modal = true, w = compact and "grow" or 390, on_toggle = close,
		ui.focus_group{key = "new_menu", nav = "vertical", ui.column{key = "results", gap = 3, table.unpack(rows)}}}
end

local function folders(p, st, compact, close, add)
	local rows = {}
	local total = #p.recent + (add and not p.web and #p.repositories or 0)
	local pages = math.max(1, math.ceil(total / 60))
	local page = math.min(st.folder_open == opening and st.page or 1, pages)
	local first, last = (page - 1) * 60 + 1, page * 60
	local note = "at your Mac · " .. p.host
	local function heading(title) rows[#rows+1] = ui.text{key = title, title, tone = "muted", weight = "semibold"} end
	if first <= #p.recent then heading("Recent folders") end
	for i = first, math.min(#p.recent, last) do
		local x = p.recent[i]
		local path = not p.web and x.path
		local act = path and not (add and x.missing) and (add and deck.act("add_project", {cwd = path}) or deck.act("open_workspace", {path = path}))
		rows[#rows+1] = ui.button{key = "recent:" .. x.id, icon = "folder", w = "grow", h = 38, disabled = not act,
			on_press = act and ui.intent(add and "promote" or "run", {act = act}) or nil,
			ui.text{key = "name", x.label .. (x.missing and " · Missing" or ""), w = "grow", clip = true}, ui.text{key = "note", not path and (add and "Add " or "Open ") .. note or add and "Add as project" or "Open in IDE", tone = "muted"}}
	end
	if add and not p.web and #p.repositories > 0 and last > #p.recent then
		heading("Discovered repositories")
		for i = math.max(first - #p.recent, 1), math.min(last - #p.recent, #p.repositories) do
			local path = p.repositories[i]
			rows[#rows+1] = ui.button{key = "repo:" .. i, icon = "folder", w = "grow", h = 36, label = path, clip = true, desc = "Add",
				on_press = ui.intent("add", {value = path})}
		end
	end
	return ui.dialog{key = add and "add_project" or "open_folder", title = add and "Add project…" or "Open folder…",
		w = compact and "grow" or 540, gap = 12, pad = 16, modal = true, on_toggle = close,
		add and ui.field{key = "path", placeholder = "Absolute folder path on " .. p.host .. " · Enter to add", bg = "bg_field", w = "grow", h = 35, on_submit = ui.intent("add")} or false,
		add and st.invalid == opening and ui.text{key = "error", "Enter an absolute path beginning with /", tone = "waiting"} or false,
		not p.web and ui.button{key = "browse", label = "Choose folder…", icon = "folder_open", on_press = ui.intent("run", {act = {kind = "native", action = add and "add_project" or "open_folder"}})} or
			ui.text{key = "browse", "Browse for folders " .. note, tone = "muted", wrap = true},
		p.loading and ui.text{key = "loading", "Looking for repositories…", tone = "muted"} or false,
		#rows > 0 and ui.scroll{key = "folders", max_h = compact and 290 or 430, gap = 5, table.unpack(rows)} or false,
		ui.row{key = "pages", gap = 6, align = "center",
			pages > 1 and ui.button{key = "prev", label = "Previous", disabled = page == 1, on_press = ui.intent("page", {index = page - 1})} or false,
			pages > 1 and ui.text{key = "page", page .. " / " .. pages, tone = "muted"} or false,
			pages > 1 and ui.button{key = "next", label = "Next", disabled = page == pages, on_press = ui.intent("page", {index = page + 1})} or false,
			ui.spacer{key = "gap", grow = 1}, ui.button{key = "cancel", label = "Cancel", on_press = close}}}
end

local function view(p, st, compact)
	local dialog
	if p.focused then
		local mode = p.target or st.opening == opening and st.serial == p.serial and st.mode or p.request or "start"
		local function open(id)
			return p.target and deck.act("set_focus", {widget = "picker:" .. id}) or ui.intent("open", {mode = id, serial = p.serial})
		end
		local close = deck.act("set_focus", {widget = ""})
		if mode == "new" then
			dialog = new_menu(p, compact, close)
		elseif mode == "open_folder" and not p.can_open then
			dialog = ui.dialog{key = "open_folder", title = "Open folder…", modal = true, on_toggle = close,
				ui.button{key = "browse", label = "Open folder…" .. p.folder_note, disabled = true}, ui.button{key = "cancel", label = "Cancel", on_press = close}}
		elseif mode == "add_project" or mode == "open_folder" then
			dialog = folders(p, st, compact, close, mode == "add_project")
		elseif mode == "rename_project" then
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
					ui.text{key = "title", mode == "projects" and "Projects" or mode == "new_session" and "New session" or "Start work", w = "grow", role = "heading", weight = "semibold"},
					ui.button{key = "new", label = "New…", icon = "plus", on_press = deck.act("set_focus", {widget = "picker:new"})},
					ui.button{key = "dock", label = compact and "Dry Dock" or "Create Dry Dock", icon = "anchor", bg = "dock_bg", fg = "dock_accent", border = "dock_line",
						on_press = deck.act("set_focus", {widget = "dry_dock"})},
					ui.button{key = "close", icon = "close", tone = "muted", on_press = close}},
				ui.separator{key = "line"},
				ui.use("deckhand.picker", {key = (mode == "new_session" or mode == "choose") and mode or "picker"}),
				ui.separator{key = "footer_line"},
				ui.row{key = "footer", pad = {8, 12}, gap = 6, wrap = compact,
					ui.button{key = "folder", icon = "folder_open", label = "Add project…", tone = "muted", on_press = deck.act("set_focus", {widget = "picker:add_project"})},
					ui.button{key = "open_folder", label = "Open folder…" .. p.folder_note, tone = "muted", disabled = not p.can_open, on_press = p.can_open and deck.act("set_focus", {widget = "picker:open_folder"}) or nil},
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
		local status = v.navigation or v.status or {}
		local current, active_project
		for _, x in ipairs(ss.open or {}) do if x.id == ss.current and not x.home then active_project = x.project end end
		for _, x in ipairs(ws.items or {}) do
			if x.group == "chats" then
				if (x.machine or 0) == 0 and not x.missing then id = x.id end
			else
				count = count + 1
				if not x.missing and (x.id == ws.selected or not current and x.id == active_project) then
					current = {id = x.id, name = (x.name or "") ~= "" and x.name or x.label or "project", remote = (x.machine or 0) ~= 0}
				end
				if x.missing then missing = true end
			end
		end
		for _, x in ipairs(ss.open or {}) do if id and not x.home and x.project == id then n = n + 1 end end
		for _, x in ipairs(ss.chat_history or {}) do if id and x.project_id == id then n = n + 1 end end
		local window = v.window or {}
		local r = window.request or {}
		local target = status.focus_widget == "picker" and status.focus_target
		local serial = r.serial or 0
		local active = status.focus_widget == "picker"
		local folders = target == "add_project" and (v.client or {}).platform ~= "web" and v.library or {}
		local only
		if target == "new" then
			for _, h in ipairs((v.settings or {}).harnesses or {}) do if h.installed then
				if only or #(h.accounts or {}) > 1 then only = nil; break end
				only = h.id
			end end
		end
		if active and not focused then opening = opening + 1 end
		if not active then consumed = serial end
		focused = active
		local place = ({inventory = "All workspace tools", all_jobs = "All jobs", files = "IDE", jobs = "Jobs", tools = "Tools", docks = "Dry Docks"})[status.left_tab]
		return {can_open = ws.open_folder ~= false, folder_note = ws.open_folder == false and " · at your Mac · " .. (ws.host or "Deckhand host") or "",
			current = current, only = only, host = ws.host or "This Mac", recent = ws.recent_folders or {},
			repositories = folders.repositories or {}, loading = folders.loading,
			place = place or (status.home_open and "Atlas") or (active and (v.tabs or {}).session_title or "Sessions"), projects = count, chats = n, chat = id, missing = missing, focused = active,
			selected = ws.selected, name = window.rename_name, target = target, request = serial > consumed and r.id, serial = serial,
			left = status.left_open ~= false, web = (v.client or {}).platform == "web"}
	end,
	render = function(p, st, ctx)
		if ctx.placement == "idle" then return ui.row{key = "closed", hidden = true} end
		return view(p, st, ctx.profile == "compact")
	end,
	intents = {
		current = function(st, a)
			deck.actions.dispatch(deck.act("select_project", {project_id = a.id}))
			deck.actions.dispatch(deck.act("set_focus", {widget = "picker:new_session"}))
		end,
		open = function(st, a)
			st.mode, st.opening, st.serial = a.mode, focused and opening or opening + 1, a.serial
			deck.actions.dispatch(deck.act("set_focus", {widget = "picker"}))
		end,
		rename = function(st, a)
			deck.actions.dispatch(deck.act("rename_project", {project_id = a.project, name = a.value or ""}))
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
		end,
		page = function(st, a) st.page, st.folder_open = a.index, opening end,
		promote = function(st, a)
			deck.actions.dispatch(a.act)
			deck.actions.dispatch(deck.act("set_focus", {widget = "picker:projects"}))
		end,
		add = function(st, a)
			if not (a.value or ""):match("^/") then st.invalid = opening; return end
			deck.actions.dispatch(deck.act("add_project", {cwd = a.value}))
			deck.actions.dispatch(deck.act("set_focus", {widget = "picker:projects"}))
		end,
		run = function(st, a)
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			deck.actions.dispatch(a.act)
		end,
	},
}
