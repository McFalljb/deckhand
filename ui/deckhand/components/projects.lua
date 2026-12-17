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
			key == "folder" and ui.tooltip{key = "tip", "Open a project or folder in the IDE"} or false}
	end
	local chat = p.chat and deck.act("set_focus", {widget = "picker:new_chat"})
	if p.chat and p.only then
		local args = {project_id = p.chat}
		if p.only ~= "pi" then args.harness = p.only end
		chat = ui.intent("run", {act = deck.act(p.only == "pi" and "new_chat" or "new_claude_session", args)})
	end
	row("current", "New session…", "plus", deck.act("set_focus", {widget = "picker:new_session"}))
	row("chat", "New chat", "chat", chat)
	row("dock", "New Dry Dock", "anchor", deck.act("set_focus", {widget = "dry_dock"}))
	row("add", "Add project…", "folder", deck.act("set_focus", {widget = "picker:add_project"}))
	row("folder", "Open in IDE…", "folder_open", deck.act("set_focus", {widget = "picker:open_folder"}))
	return k.dialog{key = "new", label = "New", w = compact and "grow" or 420, on_toggle = close,
		ui.focus_group{key = "new_menu", nav = "vertical", ui.scroll{key = "results", gap = 4, max_h = 360, table.unpack(rows)}}}
end

local function folders(p, st, compact, close, add)
	local rows, projects, recent = {}, p.ide, p.recent
	local query = not add and st.filter_open == opening and st.filter or ""
	if query ~= "" then
		local needle = query:lower()
		local function matching(items)
			local matches = {}
			for _, x in ipairs(items) do
				if x.label:lower():find(needle, 1, true) or (x.path or ""):lower():find(needle, 1, true) then matches[#matches + 1] = x end
			end
			return matches
		end
		projects, recent = matching(projects), matching(recent)
	end
	local total = #projects + #recent + (add and not p.web and #p.repositories or 0)
	local pages = math.max(1, math.ceil(total / 60))
	local page = math.min(st.folder_open == opening and st.page or 1, pages)
	local first, last = (page - 1) * 60 + 1, page * 60
	local note = "at your Mac · " .. p.host
	local function heading(title) rows[#rows+1] = k.section{key = title, label = title} end
	local enter
	if first <= #projects then heading("Projects") end
	for i = first, math.min(#projects, last) do
		local x = projects[i]
		local action = not x.reason and ui.intent("ide", {project = x.id, session = x.session}) or nil
		enter = enter or action
		rows[#rows+1] = k.list_row{key = "project:" .. x.id, label = x.label, copy_clip = not compact, title_elide = "end",
			secondary = x.reason or x.path, secondary_elide = "middle",
			disabled = not action, on_press = action}
	end
	first, last = math.max(1, first - #projects), last - #projects
	if first <= #recent and last > 0 then heading(add and "Recent folders" or "Folders") end
	for i = first, math.min(#recent, last) do
		local x = recent[i]
		local path = not p.web and x.path
		local act = path and not (add and x.missing) and (add and deck.act("add_project", {cwd = path}) or deck.act("open_workspace", {path = path}))
		local action = act and ui.intent(add and "promote" or "run", {act = act}) or nil
		enter = enter or action
		rows[#rows+1] = k.list_row{key = "recent:" .. x.id, icon = "folder", label = x.label, disabled = not act, on_press = action,
			secondary = not path and (add and "Add " or "Open ") .. note or path, secondary_elide = "middle",
			meta = x.missing and "Missing" or path and add and "Add as project" or nil}
	end
	if add and not p.web and #p.repositories > 0 and last > #p.recent then
		heading("Discovered repositories")
		for i = math.max(first - #p.recent, 1), math.min(last - #p.recent, #p.repositories) do
			local path = p.repositories[i]
			rows[#rows+1] = k.list_row{key = "repo:" .. i, icon = "folder", label = path:match("[^/]+$") or path,
				secondary = path, secondary_elide = "middle", meta = "Add", on_press = ui.intent("add", {value = path})}
		end
	end
	if query ~= "" and total == 0 then rows[1] = k.feedback{key = "empty", label = "No matching projects or folders"} end
	local path = st.editing == opening and st.path or ""
	local browse = not p.web and ui.intent("run", {act = {kind = "native", action = add and "add_project" or "open_folder_browse"}}) or nil
	local choose = k.button{key = "browse", label = "Choose folder…", icon = "folder_open", disabled = not browse, on_press = browse}
	-- Keep enabled destinations first. With no filter, Return browses on Mac
	-- and opens the first available project on a paired device.
	local body = (add and ui.scroll or ui.focus_group){key = add and "body" or "choices", nav = not add and "vertical" or nil,
		gap = add and 12 or 8, max_h = add and 420 or nil, w = "grow",
		add and k.field{key = "path", label = "Folder on " .. p.host, value = path, placeholder = "Absolute folder path",
			error = st.invalid == opening and "Enter an absolute path beginning with /" or nil,
			on_change = ui.intent("path"), on_submit = ui.intent("add")} or
			ui.field{key = "filter", focus_order = 1, icon = "search", label = "Find a project or folder", placeholder = "Find a project or folder",
				value = query, min_h = 32, w = "grow", bg = "bg_field", border = "line_strong", on_change = ui.intent("filter"),
				on_toggle = close, on_submit = query == "" and browse or enter},
		browse and choose or add and k.feedback{key = "browse", kind = "mac", label = "Browse folders", host = p.host,
			detail = "The folder picker uses the Mac’s file system."} or false,
		p.loading and k.feedback{key = "loading", kind = "loading", label = "Looking for repositories…"} or false,
		#rows > 0 and ui.column{key = "folders", gap = 4, table.unpack(rows)} or false,
		pages > 1 and k.toolbar{key = "pages", label = "Folder pages",
			k.button{key = "prev", label = "Previous", disabled = page == 1, on_press = ui.intent("page", {index = page - 1})},
			ui.text{key = "page", page .. " / " .. pages, fg = "text_secondary"},
			k.button{key = "next", label = "Next", disabled = page == pages, on_press = ui.intent("page", {index = page + 1})}} or false,
		not add and p.web and k.feedback{key = "here", kind = "mac", label = "Browse folders", host = p.host, action = choose} or false}
	return k.dialog{key = add and "add_project" or "open_folder", label = add and "Add project" or "Open in IDE",
		w = compact and "grow" or 530, on_toggle = close,
		add and body or ui.scroll{key = "body", max_h = compact and 600 or 510, body},
		footer = k.toolbar{key = "actions", label = "Folder actions", justify = "end",
			k.button{key = "cancel", label = "Cancel", intent = "quiet", on_press = close},
			add and k.button{key = "add", label = "Add project", intent = "primary", disabled = path == "", on_press = ui.intent("add", {value = path})} or false}}
end

local function view(p, st, compact)
	local dialog
	if p.focused then
		local mode = p.target or st.opening == opening and st.serial == p.serial and st.mode or p.request or "start"
		if mode == "choose" then mode = "new_session" end -- Legacy picker:choose focus target.
		local close = deck.act("set_focus", {widget = ""})
		if mode == "new" then
			dialog = new_menu(p, compact, close)
		elseif mode == "add_project" or mode == "open_folder" then
			dialog = folders(p, st, compact, close, mode == "add_project")
		elseif mode == "rename_project" then
			local name = st.renaming == opening and st.name or p.name
			dialog = k.dialog{key = "rename", label = "Rename project", w = compact and "grow" or 420, on_toggle = close,
				k.field{key = "rename_text", label = "Project name", value = name, selected = not p.web, help = "Leave empty to use the folder name.",
					on_change = ui.intent("name"), on_submit = ui.intent("rename", {project = p.selected})},
				footer = k.toolbar{key = "actions", label = "Rename project", justify = "end",
					k.button{key = "cancel", label = "Cancel", intent = "quiet", on_press = close},
					k.button{key = "save", label = "Save", intent = "primary", on_press = ui.intent("rename", {project = p.selected, value = name})}}}
		elseif mode == "new_chat" then
			dialog = ui.use("deckhand.chats", {key = "new_chat"})
		elseif mode == "chats" then
			dialog = ui.use("deckhand.chats", {key = "chats"})
		else
			local creating = mode == "new_session" or mode:match("_flags$")
			dialog = k.dialog{key = "library", w = compact and "grow" or 920, h = "grow", max_h = 640, gap = 8, pad = 12, on_toggle = close,
				label = mode == "projects" and "Projects" or mode:match("_tab_flags$") and "New tab" or creating and "New session" or "Start work",
				ui.use("deckhand.picker", {key = mode == "new_session" and mode or "picker", grow = 1})}
		end
	end
	if compact or not p.left then return ui.column{key = "overlay", dialog} end
	-- The button's fg inks its glyph in the area's colour (POLISH-V2.md Colour); the label keeps the text colour.
	local function link(key, icon, label, desc, ink, action)
		return k.button{strip = p.strip, intent = "quiet", justify = "start", key = key, icon = icon, label = label, desc = p.strip and desc or nil, w = "grow",
			fg = ink, hide_label = not p.strip or nil, on_press = action,
			not p.strip and ui.text{key = "label", label, fg = "text", clip = true, elide = "end"} or false,
			not p.strip and desc and ui.text{key = "count", desc, size = "caption", fg = "text_secondary", tabular = true} or false}
	end
	return (p.strip and ui.row or ui.column){key = "links", w = "100%",
		link("open:projects", "folder", "Projects", p.projects > 0 and tostring(p.projects) or nil, "accent", ui.intent("open", {mode = "projects", serial = p.serial})),
		link("open:chats", "chat", "Chats", p.chats > 0 and tostring(p.chats) or nil, "purple", ui.intent("open", {mode = "chats", serial = p.serial})),
		link("open:folder", "folder_open", "Open in IDE", nil, "green", deck.act("set_focus", {widget = "picker:open_folder"})), dialog}
end

return ui.component{
	id = "deckhand.projects", slot = "picker.library",
	state = {schema = 1, defaults = {}},
	select = function(v)
		local ss, ws = v.sessions or {}, v.workspaces or {}
		local n, count, id = 0, 0
		local status = v.navigation or v.status or {}
		for _, x in ipairs(ws.items or {}) do
			if x.group == "chats" then
				if (x.machine or 0) == 0 and not x.missing then id = x.id end
			elseif k.project_listed(x, ss.show_hidden) then
				count = count + 1
			end
		end
		for _, x in ipairs(ss.open or {}) do if id and not x.home and x.project == id then n = n + 1 end end
		for _, x in ipairs(ss.chat_history or {}) do if id and x.project_id == id then n = n + 1 end end
		local window = v.window or {}
		local r = window.request or {}
		local target = status.focus_widget == "picker" and status.focus_target
		local serial = r.serial or 0
		local active = status.focus_widget == "picker"
		local can_open = local_window(v) and ws.open_folder ~= false
		local ide = {}
		if target == "open_folder" then
			-- focus_session also starts lazy-restored terminals. Never start work
			-- on an IDE visit. Prefer saved Files, then current, then most recent.
			local lazy, best, machines = {}, {}, {}
			for _, t in ipairs((v.tabs or {}).items or {}) do
				if t.status == "not_started" and t.set ~= "ide" then lazy[t.session] = true end
			end
			for _, s in ipairs(ss.open or {}) do
				if s.project and not s.home and not s.missing and not lazy[s.id] then
					local prev = best[s.project]
					if not prev or s.agent == "files" or prev.agent ~= "files" and (s.id == ss.current or
						prev.id ~= ss.current and (s.shown_at or 0) > (prev.shown_at or 0)) then best[s.project] = s end
				end
			end
			for _, m in ipairs(ws.machines or {}) do machines[m.no] = m.name end
			for _, x in ipairs(ws.items or {}) do if k.project_listed(x, ss.show_hidden) then
				local remote = (x.machine or 0) ~= 0
				local label = k.project_name(x)
				ide[#ide + 1] = {id = x.id, label = remote and label .. " · " .. (machines[x.machine] or "Remote") or label,
					path = can_open and x.cwd or nil, session = best[x.id] and best[x.id].id,
					reason = remote and "IDE isn't available for remote projects yet" or x.missing and "Missing" or nil}
			end end
		end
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
		return {ide = ide,
			only = only, host = ws.host or "This Mac", recent = ws.recent_folders or {},
			repositories = folders.repositories or {}, loading = folders.loading,
			strip = v.client.height_class == "short", projects = count, chats = n, chat = id, focused = active,
			selected = ws.selected, name = window.rename_name, target = target, request = serial > consumed and r.id, serial = serial,
			left = status.left_open ~= false, web = not can_open}
	end,
	render = function(p, st, ctx)
		if ctx.placement == "idle" then return ui.row{key = "closed", hidden = true} end
		return view(p, st, ctx.profile == "compact")
	end,
	intents = {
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
		filter = function(st, a) st.filter, st.filter_open, st.page = a.value or "", opening, 1 end,
		ide = function(st, a)
			if a.value and a.value ~= (st.filter_open == opening and st.filter or "") then return end
			deck.actions.dispatch(a.session and deck.act("focus_session", {session = a.session}) or deck.act("show_no_session"))
			deck.actions.dispatch(deck.act("select_project", {project_id = a.project}))
			deck.actions.dispatch(deck.act("set_left_tab", {tab = "files", keep_layout = true}))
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
			if a.value and a.value ~= (st.filter_open == opening and st.filter or "") then return end
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			deck.actions.dispatch(a.act)
		end,
	},
}
