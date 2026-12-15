-- The links and the keyboard shortcut share the picker focus. A mode is
-- good for one opening: Escape and Cmd-K change focus without an intent.
local k = ui.kit
local function local_window(v)
	local client = v.client or {}
	if (client.caps or {}).local_window ~= nil then return client.caps.local_window end
	return client.platform ~= "web"
end

local opening, focused, consumed = 0, false, 0

local function new_menu(p, compact, close)
	local rows = {}
	local function row(key, label, icon, action)
		rows[#rows + 1] = k.menu_item{key = key, label = label, icon = icon, min_h = compact and 44 or 32,
			w = "grow", clip = true, desc = action and not compact and "⌘" .. (#rows + 1) or nil, disabled = not action, on_press = action,
			key == "folder" and ui.tooltip{key = "tip", "Browse a folder or file without adding a project"} or false}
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
	row("current", p.current and ("New session in " .. p.current.name .. " · " .. p.current.host) or "No current project", "plus", start(p.current))
	row("pick", "Choose a project…", "folder", deck.act("set_focus", {widget = "picker:choose"}))
	row("chat", "New chat", "chat", start(p.chat and {id = p.chat}, true))
	row("dock", "New Dry Dock", "anchor", deck.act("set_focus", {widget = "dry_dock"}))
	row("add", "Add project…", "plus", deck.act("set_focus", {widget = "picker:add_project"}))
	row("folder", "Open in IDE…" .. p.folder_note, "folder_open", p.can_open and
		ui.intent("run", {act = {kind = "native", action = "open_folder"}}) or nil)
	return k.dialog{key = "new", label = "New", w = compact and "grow" or 530, on_toggle = close,
		ui.focus_group{key = "new_menu", nav = "vertical", ui.scroll{key = "results", gap = 4, max_h = 360, table.unpack(rows)}}}
end

local function folders(p, st, compact, close, add)
	local rows = {}
	local total = #p.recent + (add and not p.web and #p.repositories or 0)
	local pages = math.max(1, math.ceil(total / 60))
	local page = math.min(st.folder_open == opening and st.page or 1, pages)
	local first, last = (page - 1) * 60 + 1, page * 60
	local note = "at your Mac · " .. p.host
	local function heading(title) rows[#rows+1] = k.section{key = title, label = title} end
	if first <= #p.recent then heading("Recent folders") end
	for i = first, math.min(#p.recent, last) do
		local x = p.recent[i]
		local path = not p.web and x.path
		local act = path and not (add and x.missing) and (add and deck.act("add_project", {cwd = path}) or deck.act("open_workspace", {path = path}))
		rows[#rows+1] = k.list_row{key = "recent:" .. x.id, icon = "folder", label = x.label, disabled = not act,
			on_press = act and ui.intent(add and "promote" or "run", {act = act}) or nil,
			secondary = not path and (add and "Add " or "Open ") .. note or path, secondary_elide = "middle",
			meta = x.missing and "Missing" or path and (add and "Add as project" or "Open in IDE") or nil}
	end
	if add and not p.web and #p.repositories > 0 and last > #p.recent then
		heading("Discovered repositories")
		for i = math.max(first - #p.recent, 1), math.min(last - #p.recent, #p.repositories) do
			local path = p.repositories[i]
			rows[#rows+1] = k.list_row{key = "repo:" .. i, icon = "folder", label = path:match("[^/]+$") or path,
				secondary = path, secondary_elide = "middle", meta = "Add", on_press = ui.intent("add", {value = path})}
		end
	end
	local path = st.editing == opening and st.path or ""
	return k.dialog{key = add and "add_project" or "open_folder", label = add and "Add project" or "Open in IDE",
		w = compact and "grow" or 530, on_toggle = close,
		ui.scroll{key = "body", gap = 12, max_h = 420,
			add and k.field{key = "path", label = "Folder on " .. p.host, value = path, placeholder = "Absolute folder path",
				error = st.invalid == opening and "Enter an absolute path beginning with /" or nil,
				on_change = ui.intent("path"), on_submit = ui.intent("add")} or false,
			not p.web and k.button{key = "browse", label = add and "Choose folder…" or "Open in IDE…", icon = "folder_open", on_press = ui.intent("run", {act = {kind = "native", action = add and "add_project" or "open_folder"}})} or
				k.feedback{key = "browse", kind = "mac", label = "Browse folders", host = p.host, detail = "The folder picker uses the Mac’s file system."},
			p.loading and k.feedback{key = "loading", kind = "loading", label = "Looking for repositories…"} or false,
			#rows > 0 and ui.column{key = "folders", gap = 4, table.unpack(rows)} or false,
			pages > 1 and k.toolbar{key = "pages", label = "Folder pages",
				k.button{key = "prev", label = "Previous", disabled = page == 1, on_press = ui.intent("page", {index = page - 1})},
				ui.text{key = "page", page .. " / " .. pages, tone = "secondary"},
				k.button{key = "next", label = "Next", disabled = page == pages, on_press = ui.intent("page", {index = page + 1})}} or false},
		footer = k.toolbar{key = "actions", label = "Folder actions", justify = "end",
			k.button{key = "cancel", label = "Cancel", intent = "quiet", on_press = close},
			add and k.button{key = "add", label = "Add project", intent = "primary", disabled = path == "", on_press = ui.intent("add", {value = path})} or false}}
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
			dialog = k.dialog{key = "open_folder", label = "Open in IDE", on_toggle = close,
				k.feedback{key = "here", kind = "mac", label = "Open in IDE", host = p.host, detail = "Browse a folder or file without adding a project"},
				k.button{key = "browse", label = "Open in IDE…", disabled = true}, k.button{key = "cancel", label = "Cancel", on_press = close}}
		elseif mode == "add_project" or mode == "open_folder" then
			dialog = folders(p, st, compact, close, mode == "add_project")
		elseif mode == "rename_project" then
			local name = st.renaming == opening and st.name or p.name
			dialog = k.dialog{key = "rename", label = "Rename project", w = compact and "grow" or 420, on_toggle = close,
				k.field{key = "rename_text", label = "Project name", value = name, help = "Leave empty to use the folder name.",
					on_change = ui.intent("name"), on_submit = ui.intent("rename", {project = p.selected})},
				footer = k.toolbar{key = "actions", label = "Rename project", justify = "end",
					k.button{key = "cancel", label = "Cancel", intent = "quiet", on_press = close},
					k.button{key = "save", label = "Save", intent = "primary", on_press = ui.intent("rename", {project = p.selected, value = name})}}}
		elseif mode == "new_chat" then
			dialog = ui.use("deckhand.chats", {key = "new_chat"})
		elseif mode == "chats" then
			dialog = ui.use("deckhand.chats", {key = "chats"})
		else
			local creating = mode == "new_session" or mode == "choose" or mode:match("_flags$")
			dialog = k.dialog{key = "library", w = compact and "grow" or 920, h = "grow", max_h = 640, gap = 8, pad = 12, on_toggle = close,
				label = mode == "projects" and "Projects" or mode:match("_tab_flags$") and "New tab" or creating and "New session" or "Start work",
				k.toolbar{key = "navigation", label = "Library",
					k.button{key = "folder", icon = "folder_open", label = "Add project…", on_press = deck.act("set_focus", {widget = "picker:add_project"})},
					not compact and k.button{key = "open_folder", label = "Open in IDE…" .. p.folder_note, intent = "quiet", disabled = not p.can_open, on_press = p.can_open and deck.act("set_focus", {widget = "picker:open_folder"}) or nil} or false,
					p.missing and k.button{key = "forget", label = "Forget missing", intent = "quiet", on_press = deck.act("projects_forget_missing")} or false,
					k.button{key = "dock", label = compact and "Dry Dock" or "Create Dry Dock", icon = "anchor", intent = "quiet", on_press = deck.act("set_focus", {widget = "dry_dock"})},
					k.button{key = "new", label = "New…", icon = "plus", intent = "quiet", on_press = deck.act("set_focus", {widget = "picker:new"})},
					ui.spacer{key = "gap", w = "grow"},
					(not creating or p.projects == 0) and k.toolbar{key = "footer", label = "Chats",
						k.button{key = "chats", label = "Chats", icon = "chat", intent = "quiet", on_press = open("chats")},
						k.button{key = "new_chat", label = "New chat", intent = "quiet", disabled = not p.chat, on_press = p.chat and open("new_chat") or nil}} or false},
				ui.separator{key = "line"},
				ui.use("deckhand.picker", {key = (mode == "new_session" or mode == "choose") and mode or "picker", grow = 1})}
		end
	end
	if compact or not p.left then return ui.column{key = "overlay", dialog} end
	return ui.column{key = "links",
		k.button{intent = "quiet", justify = "start", key = "open:projects", icon = "folder", label = "Projects", desc = p.projects > 0 and tostring(p.projects) or nil, w = "grow",
			on_press = ui.intent("open", {mode = "projects", serial = p.serial})},
		ui.row{key = "chat_links", gap = 4,
			k.button{intent = "quiet", justify = "start", key = "open:chats", icon = "chat", label = "Chats", desc = p.chats > 0 and tostring(p.chats) or nil, w = "grow",
				on_press = ui.intent("open", {mode = "chats", serial = p.serial})},
			k.icon_button{key = "open:new_chat", icon = "plus", label = "New chat", disabled = not p.chat,
				on_press = p.chat and ui.intent("open", {mode = "new_chat", serial = p.serial}) or nil}}, dialog}
end

return ui.component{
	id = "deckhand.projects", slot = "picker.library",
	state = {schema = 1, defaults = {}},
	select = function(v)
		local ss, ws = v.sessions or {}, v.workspaces or {}
		local n, count, missing, id = 0, 0, false
		local status = v.navigation or v.status or {}
		local current, active_project
		local hosts = {}
		for _, m in ipairs(ws.machines or {}) do hosts[m.no] = m.name end
		for _, x in ipairs(ss.open or {}) do if x.id == ss.current and not x.home then active_project = x.project end end
		for _, x in ipairs(ws.items or {}) do
			if x.group == "chats" then
				if (x.machine or 0) == 0 and not x.missing then id = x.id end
			else
				count = count + 1
				if not x.missing and (x.id == ws.selected or not current and x.id == active_project) then
					current = {id = x.id, name = (x.name or "") ~= "" and x.name or x.label or "project", remote = (x.machine or 0) ~= 0, host = (x.machine or 0) ~= 0 and (hosts[x.machine] or "Remote") or ws.host or "This Mac"}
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
		local can_open = ws.open_folder
		if can_open == nil then can_open = local_window(v) end
		local folders = target == "add_project" and can_open and v.library or {}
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
		return {can_open = can_open, folder_note = not can_open and " · at your Mac · " .. (ws.host or "Deckhand host") or "",
			current = current, only = only, host = ws.host or "This Mac", recent = ws.recent_folders or {},
			repositories = folders.repositories or {}, loading = folders.loading,
			projects = count, chats = n, chat = id, missing = missing, focused = active,
			selected = ws.selected, name = window.rename_name, target = target, request = serial > consumed and r.id, serial = serial,
			left = status.left_open ~= false, web = not can_open}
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
		name = function(st, a) st.name, st.renaming = a.value or "", opening end,
		path = function(st, a) st.path, st.editing, st.invalid = a.value or "", opening, nil end,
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
