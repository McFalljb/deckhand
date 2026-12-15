-- Project IDE. Open documents use the native editor; Project Files and the
-- file-name filter are separate from ⇧⌘F's content search.
local k = ui.kit

-- The projection selects data decoding and reply routing only: opaque file
-- handles, server-rendered diffs and web_result. A compact Mac isn't web.
local function web_projection(v)
	return (v.client or {}).platform == "web"
end

local function matches(q, s)
	q = (q or ""):lower()
	s = (s or ""):lower()
	for w in q:gmatch("%S+") do
		if not s:find(w, 1, true) then return false end
	end
	return true
end

-- A cut is temporary, never restored from saved UI state. Copy can cross checkouts.
local cut
-- Never save a Finder path in component state or put it in an action before confirmation.
local drop
-- Only the displayed rows can participate in a range. Neither the selection
-- nor a batch clipboard survives a reload, a checkout switch or hidden sources.
local visible, multi, clip = {}, nil, nil
local function extend(st, a)
	local anchor = multi and multi.anchor or st.from
	local chosen = multi and multi.chosen or {[st.from] = true}
	local start, finish
	for i, e in ipairs(visible) do
		if e.path == anchor then start = i end
		if e.path == a.path then finish = i end
	end
	if not finish then return end
	if not start or st.op == "" then
		chosen, anchor = {[a.path] = true}, a.path
	elseif a.toggle then
		chosen[a.path] = not chosen[a.path]
		anchor = a.path
	else
		chosen = {}
		for i = math.min(start, finish), math.max(start, finish) do chosen[visible[i].path] = true end
	end
	local paths, one = {}, visible[finish]
	for _, e in ipairs(visible) do
		if chosen[e.path] then paths[#paths + 1], one = e.path, e end
	end
	if #paths < 2 then
		multi = nil
		st.op, st.from, st.name, st.directory = "selected", one.path, one.rel or one.name, one.dir == true
	else
		multi = {anchor = anchor, paths = paths, chosen = chosen}
		st.op, st.from = "multi", ""
	end
end

-- Local matches are only a preview. Live Enter submits the field text even
-- before the first Change round trip; the host waits for the full ranking.
local function project_files(p, st)
	if p.web and p.root == "" then return ui.text{key = "project_empty", "Select a local project to browse files.", tone = "muted", wrap = true} end
	local q = (st.filter or p.filter):match("^%s*(.-)%s*$")
	local rows, first = {}, nil
	local ranked = p.live and p.filter == (st.filter or p.filter) and not p.pending
	local entries = p.entries
	-- The palette index includes descendants of closed folders. Only descend
	-- through expanded parents, but keep the full index for file searches.
	if not p.live and q == "" then
		local open = {}
		entries = {}
		for _, e in ipairs(p.entries) do
			local rel = e.rel or e.name
			local parent = rel:match("^(.+)/")
			if not parent or open[parent] then
				entries[#entries + 1] = e
				if e.dir and e.expanded then open[rel] = true end
			end
		end
	end
	visible = {}
	local shown = {}
	for _, e in ipairs(entries) do
		if p.paths[e.path] and (q == "" or not e.dir and (ranked or matches(q, e.rel or e.name))) then
			visible[#visible + 1], shown[e.path] = e, true
		end
	end
	if st.op ~= "multi" then multi = nil end
	if multi then
		for _, path in ipairs(multi.paths) do if not shown[path] then multi = nil break end end
	end
	if clip then
		for _, path in ipairs(clip.paths) do if not shown[path] then clip = nil break end end
	end
	local function target(path, dir)
		return ui.intent("drop_row", {root = p.root, path = path, dir = dir, accept_drag = true, accept_files = not p.web})
	end
	local function item(e, kids)
		local rel = e.rel or e.name
		if e.error then
			return ui.button{key = "retry:" .. rel, label = "Retry", desc = e.error, tone = "waiting", w = "grow",
				on_press = {kind = "native", action = "files_refresh"}, ui.tooltip{key = "tip", e.error .. ". Retry lists the folder again"}}
		end
		if e.more then return ui.text{key = "note:" .. rel, e.more .. " more…", tone = "muted"} end
		local selected = st.op ~= "" and st.from == e.path or multi and multi.chosen[e.path] or false
		local args = {path = e.path, rel = rel, dir = e.dir, expanded = e.expanded, preview = p.live and not e.dir or nil, clear_focus = p.legacy_focus}
		local press = ui.intent("select_file", args)
		if not p.live and q ~= "" and not first then first = press end
		return ui.tree_item{key = (e.dir and "dir:" or "path:") .. rel, label = e.name, icon = e.dir and "folder" or "file",
			desc = q ~= "" and rel or nil, weight = e.dir and "medium" or nil, selected = selected,
			tone = (e.ignored or cut and cut.path == e.path or clip and clip.cut and clip.chosen[e.path]) and "muted" or (e.dir and "secondary" or nil),
			on_drag = shown[e.path] and ui.intent("source", {kind = "file", handle = e.path, selection = multi and selected or nil}) or nil,
			on_drop = shown[e.path] and not e.path:find("%c") and target(e.path, e.dir) or nil,
			on_press = press, on_context = ui.intent("file_menu", args),
			-- The preview may still be opening when the second click arrives. A
			-- permanent open by path also keeps an existing preview of that file.
			on_double_click = not e.dir and (e.preview_tab and deck.act("keep_tab", {tab_id = e.preview_tab}) or deck.act("open_file", {path = e.path})) or nil,
			on_select = shown[e.path] and ui.intent("extend", {path = e.path}) or nil,
			on_toggle = shown[e.path] and ui.intent("extend", {path = e.path, toggle = true}) or nil, table.unpack(kids or {})}
	end
	if q ~= "" then
		for _, e in ipairs(entries) do
			if not e.dir and (ranked or matches(q, e.rel or e.name)) then rows[#rows + 1] = item(e) end
		end
	else
		-- Entries come depth first, folders first: close each folder when the next path leaves it.
		local stack = {{kids = rows}}
		local function close_folder()
			local top = table.remove(stack)
			local parent = stack[#stack].kids
			parent[#parent + 1] = item(top.entry, top.kids)
		end
		for _, e in ipairs(entries) do
			local rel = e.rel or e.name
			while #stack > 1 and rel:sub(1, #stack[#stack].prefix) ~= stack[#stack].prefix do close_folder() end
			if e.dir then
				stack[#stack + 1] = {prefix = rel .. "/", entry = e, kids = {}}
			else
				local kids = stack[#stack].kids
				kids[#kids + 1] = item(e)
			end
		end
		while #stack > 1 do close_folder() end
	end
	local root_drop = p.root ~= "" and target(p.root, true) or nil
	local searching = q ~= "" and p.live and not ranked
	return ui.scroll{key = "project_scroll", grow = 1,
		searching and #rows > 0 and ui.text{key = "searching", "Searching…", tone = "muted"} or false,
		#rows > 0 and ui.tree{key = "project", file_keys = true, label = "Project files", table.unpack(rows)} or
			ui.text{key = "project_empty", searching and "Searching…" or q ~= "" and "No file matches" or "No project files", tone = "muted", on_drop = root_drop},
		root_drop and ui.column{key = "project_root", grow = 1, min_h = 24, on_drop = root_drop} or false}, first
end

-- On web the host resolves the checkout handles before sending fs_copy.
local function copy_action(p, from, to)
	local args = {from = from, to = to, unique = true}
	return ui.intent("copy_file", {args = args, root = p.root, seq = p.seq, web_result = p.web and "fs_copy" or nil})
end

-- A paste goes into the selected folder, a selected file's parent, or the checkout root.
-- Refuse known clashes here; rename_path checks the actual filesystem, including unlisted files.
local function file_ops(p, st)
	if p.root == "" then return false end
	if drop then
		local move = drop.internal and not drop.alt and not p.paths[drop.to]
		return ui.column{key = "drop", gap = 4, pad = 6, bg = "pop", border = "line", radius = "radius.md",
			ui.text{key = "source", #drop.paths == 1 and drop.paths[1] or #drop.paths .. " items", wrap = true},
			ui.text{key = "destination", "Into " .. drop.folder .. "/", wrap = true},
			ui.row{key = "actions", gap = 4, wrap = true,
				ui.button{key = "cancel_drop", label = "Cancel", on_press = ui.intent("cancel_drop")},
				ui.button{key = "confirm_copy", label = "Copy here", on_press = ui.intent("confirm_drop", {seq = p.seq})},
				move and ui.button{key = "confirm_move", label = "Move here", on_press = ui.intent("confirm_drop", {move = true, seq = p.seq})} or false}}
	end
	local undo = p.undo and p.undo.seq > st.trash_seq and p.undo.path == st.trash_path and p.undo
	local source = st.op ~= "" and p.paths[st.from] and st.from
	local dest = source and (st.directory and source or source:match("^(.*)/")) or p.root
	local pasted = (cut and cut.path or st.copied):match("[^/]+$")
	local paste_path = pasted and dest .. "/" .. pasted
	local refused, paste
	if clip then
		paste = ui.intent("paste_batch", {dir = dest})
	elseif cut then
		if paste_path == cut.path then refused = "Already here"
		elseif dest == cut.path or dest:sub(1, #cut.path + 1) == cut.path .. "/" then refused = "Inside itself"
		elseif p.paths[paste_path] then refused = "Name taken"
		else paste = ui.intent("move", {to = paste_path, seq = p.seq, web_result = p.web and "rename_path" or nil}) end
	elseif pasted then
		paste = copy_action(p, st.copied, paste_path)
	end
	local new_file = ui.intent("op", {op = "file", base = dest, root = p.root})
	local new_folder = ui.intent("op", {op = "folder", base = dest, root = p.root})
	local bar = ui.row{key = "file_ops", gap = 3, wrap = true, role = "toolbar", label = "Project files",
		ui.button{key = "new_file", h = 27, pad = {0, 5}, label = "File", icon = "new_file", fg = "hi", selected = st.op == "file", on_press = new_file},
		ui.button{key = "new_folder", h = 27, pad = {0, 5}, label = "Folder", icon = "new_folder", fg = "hi", selected = st.op == "folder", on_press = new_folder},
		ui.button{key = "refresh", h = 27, pad = {0, 5}, label = "Refresh", icon = "refresh", fg = "muted", on_press = {kind = "native", action = "files_refresh", args = {}}},
		ui.toggle{key = "show_ignored", label = "Show ignored files", h = 25, on = p.show_ignored,
			on_toggle = deck.act("set_files_hide_ignored", {hide = p.show_ignored})},
		cut and ui.text{key = "cut_target", "Move " .. pasted .. " → " .. (dest == p.root and "Project root" or dest:sub(#p.root + 2) .. "/"),
			w = 194, clip = true, tone = "secondary"} or false,
		clip and ui.button{key = "paste", shortcut = "cmd+v", label = "Paste " .. #clip.paths .. " items", h = 25, on_press = paste} or false,
		pasted and ui.button{key = "paste", shortcut = "cmd+v", label = "Paste", h = 25, desc = refused, disabled = not paste, on_press = paste,
			ui.tooltip{key = "tip", refused or (pasted .. " → " .. dest)}} or false,
		(cut or clip and clip.cut) and ui.button{key = "cancel_cut", label = "Cancel cut", h = 25, on_press = ui.intent("cancel_cut")} or false,
		p.move_error and st.move_root == p.root and p.seq > st.move_seq and ui.text{key = "move_error", "Not moved: " .. p.move_error,
			role = "alert", w = 194, wrap = true, tone = "error"} or false,
		p.copy_error and st.copy_root == p.root and p.seq > st.copy_seq and ui.text{key = "copy_error", "Not copied: " .. p.copy_error,
			role = "alert", w = 194, wrap = true, tone = "error"} or false,
		p.batch_undo and ui.button{key = "undo_batch", label = p.undo_trash and "Undo Trash" or "Undo", h = 25, shortcut = "cmd+z",
			on_press = {kind = "native", action = "explorer_undo", args = {serial = p.batch_undo}}} or false,
		not p.batch_undo and undo and ui.button{key = "undo", shortcut = "cmd+z", label = "Undo Trash", h = 25, desc = undo.path,
			on_press = ui.intent("undo", {id = undo.id, web_result = p.web and "restore_path" or nil})} or false,
	}
	local function insert(relative)
		local reason = not p.insert and (p.session == 0 and "No session" or "No local terminal") or nil
		return k.menu_item{key = relative and "insert_relative" or "insert", desc = reason, disabled = not p.insert,
			label = relative and "Insert relative path" or "Insert path in " .. (p.insert or "Session"),
			on_press = p.insert and ui.intent("insert", {tab_id = p.session_active, relative = relative}) or nil}
	end
	local selection
	if multi or st.op == "selected" and source then
		selection = ui.row{key = "file_keys", gap = 3, wrap = true,
			ui.button{key = "cut", label = "Cut", h = 25, pad = {0, 4}, shortcut = "cmd+x",
				on_press = multi and ui.intent("batch", {op = "cut"}) or ui.intent("cut", {root = p.root, keep = true})},
			ui.button{key = "copy", label = "Copy", h = 25, pad = {0, 4}, shortcut = "cmd+c",
				on_press = multi and ui.intent("batch", {op = "copy"}) or ui.intent("copy", {keep = true})},
			ui.button{key = "duplicate", label = "Duplicate", h = 25, pad = {0, 4}, shortcut = "cmd+d",
				on_press = multi and ui.intent("batch", {op = "duplicate"}) or copy_action(p, source, source)},
			not multi and not st.directory and ui.button{key = "preview", icon = "eye", h = 25, pad = {0, 4}, shortcut = "space",
				on_press = deck.act("open_file", {path = source, preview = true}), ui.tooltip{key = "tip", "Preview · Space"}} or false}
	end
	if multi then
		local count = #multi.paths
		local trash = ui.intent("batch", {op = "trash", paths = multi.paths, web_result = p.web and "delete_path" or nil})
		return ui.column{key = "file_ops_box", gap = 4, bar,
			ui.row{key = "multi", gap = 4, align = "center",
				ui.text{key = "count", count .. " selected", grow = 1},
				ui.button{key = "actions", label = "Actions…", h = 25, on_press = ui.intent("multi_menu")},
				ui.button{key = "trash", shortcut = "cmd+backspace", label = "Trash", h = 25, on_press = trash}}, selection,
			multi.menu and k.menu{key = "multi_menu", label = count .. " selected files", w = 320, on_toggle = ui.intent("dismiss_batch"),
				k.menu_item{key = "cut", label = "Cut", desc = "⌘X", on_press = ui.intent("batch", {op = "cut"})},
				k.menu_item{key = "copy", label = "Copy", desc = "⌘C", on_press = ui.intent("batch", {op = "copy"})},
				k.menu_item{key = "duplicate", label = "Duplicate", desc = "⌘D", on_press = ui.intent("batch", {op = "duplicate"})},
				ui.separator{key = "after_duplicate"},
				k.menu_item{key = "paths", label = "Copy paths", on_press = ui.intent("batch", {op = "paths"})},
				k.menu_item{key = "relative", label = "Copy relative paths", on_press = ui.intent("batch", {op = "relative"})},
				insert(false), insert(true),
				ui.separator{key = "before_trash"},
				k.menu_item{key = "trash", intent = "danger", icon = "trash", label = "Move " .. count .. " items to Trash", on_press = trash}} or false}
	end
	if st.op == "" or (not source and st.op ~= "file" and st.op ~= "folder") then return bar end
	if st.op == "menu" then
		local function action(key, label, act, disabled)
			return k.menu_item{key = key, label = label, disabled = disabled, on_press = not disabled and ui.intent("menu_action", {act = act}) or nil}
		end
		local function native(id, args) return {kind = "native", action = id, args = args} end
		local file = not st.directory
		return ui.column{key = "file_ops_box", gap = 4, bar,
			k.menu{key = "file_menu", label = st.name, w = 320, on_toggle = ui.intent("op", {op = "selected"}),
				file and action("open", "Open", deck.act("open_file", {path = source})) or false,
				file and action("side", "Open to the side", native("explorer_open_side", {path = source})) or false,
				file and source:lower():match("%.md$") and action("markdown", "Open Markdown preview", deck.act("markdown_open", {path = source})) or false,
				k.menu_item{key = "new_file", label = "New file here", on_press = new_file},
				k.menu_item{key = "new_folder", label = "New folder here", on_press = new_folder},
				ui.separator{key = "after_new"},
				k.menu_item{key = "cut", label = "Cut", desc = "⌘X", on_press = ui.intent("cut", {root = p.root})},
				k.menu_item{key = "copy", label = "Copy", desc = "⌘C", on_press = ui.intent("copy")},
				k.menu_item{key = "paste", label = "Paste", desc = paste and "⌘V" or refused or "Nothing copied", disabled = not paste, on_press = paste},
				action("paths", "Copy path", native("explorer_copy_paths", {paths = {source}, relative = false})),
				action("relative", "Copy relative path", native("explorer_copy_paths", {paths = {source}, relative = true})),
				insert(false), insert(true),
				p.terminal_here and action("terminal", "Open terminal here", native("explorer_open_terminal", {path = source})) or false,
				ui.separator{key = "after_terminal"},
				k.menu_item{key = "rename", label = "Rename", desc = "F2", on_press = ui.intent("op", {op = "rename"})},
				k.menu_item{key = "duplicate", label = "Duplicate", desc = "⌘D", on_press = copy_action(p, source, source)},
				action("reveal", p.can_reveal and "Reveal in Finder" or "Reveal in Finder at your Mac · " .. p.host, deck.act("reveal_in_finder", {path = source}), not p.can_reveal),
				ui.separator{key = "before_trash"},
				k.menu_item{key = "trash", label = "Move to Trash", intent = "danger", icon = "trash", on_press = ui.intent("op", {op = "trash"})}}}
	end
	if st.op == "selected" then
		return ui.column{key = "file_ops_box", gap = 4, bar,
			ui.row{key = "selected", align = "center", gap = 4, pad = {2, 5}, bg = "sel", radius = "radius.md",
				ui.text{key = "name", st.name, grow = 1, clip = true},
				ui.button{key = "file_actions", label = "Actions…", shortcut = "f2", fg = "hi", h = 25, on_press = ui.intent("op", {op = "rename"}),
					ui.tooltip{key = "tip", "Rename and file actions · F2"}},
				ui.button{key = "trash", label = "Trash…", shortcut = "cmd+backspace", h = 25, pad = {0, 4}, on_press = ui.intent("op", {op = "trash"}),
					ui.tooltip{key = "tip", "Move to Trash… · ⌘⌫"}},
				ui.button{key = "deselect", icon = "close", h = 25, pad = {0, 4}, on_press = ui.intent("op", {op = ""}), ui.tooltip{key = "tip", "Clear selection"}}}, selection}
	end
	if st.op == "trash" then
		return ui.column{key = "file_ops_box", gap = 4, bar,
			ui.text{key = "warning", "Move " .. source:sub(#p.root + 2) .. " to the Trash?", wrap = true},
			ui.row{key = "confirm", gap = 4, wrap = true,
				ui.button{key = "cancel_trash", label = "Cancel", on_press = ui.intent("op", {op = "rename"})},
				ui.button{key = "confirm_trash", label = "Confirm Trash", tone = "error", on_press = ui.intent("trash", {path = source, seq = p.seq, web_result = p.web and "delete_path" or nil})}}}
	end
	local name = p.web and st.name or st.name:gsub("^/+", "")
	local base = st.op == "rename" and p.root or st.base or p.root
	if st.op ~= "rename" and st.base_root ~= p.root then return bar end
	local target = (base:gsub("/+$", "")) .. "/" .. name
	local taken = target ~= source and p.paths[target]
	local ok = not taken and name ~= "" and name:sub(1, 1) ~= "/" and not name:find("%.%.") and target ~= source
	local act
	if ok and st.op == "file" then
		act = p.live and not p.web and {kind = "native", action = "create_and_open", args = {path = target}} or deck.act("create_file", {path = target})
	elseif ok and st.op == "folder" then act = deck.act("create_dir", {path = target})
	elseif ok and st.op == "rename" then act = deck.act("rename_path", {from = st.from, to = target}) end
	local submit = act and ui.intent("submit_name", {act = act, seq = p.seq, web_result = p.web and act.action or nil}) or nil
	local reply = st.submitted == target and st.submit_seq < p.seq and p.operation == st.operation
	if reply and not p.file_error then return bar end
	local problem = taken and "Name already exists" or (reply and p.file_error)
	return ui.column{key = "file_ops_box", gap = 4,
		bar,
		source and ui.row{key = "selection", gap = 3, wrap = true,
			ui.button{key = "cut", h = 25, label = "Cut", on_press = ui.intent("cut", {root = p.root})},
			ui.button{key = "copy", h = 25, label = "Copy", on_press = ui.intent("copy")},
			ui.button{key = "duplicate", h = 25, label = "Duplicate", on_press = copy_action(p, source, source)},
			ui.button{key = "reveal", h = 25, label = not p.can_reveal and "Reveal in Finder · at your Mac · " .. p.host or "Reveal in Finder", icon = "reveal", disabled = not p.can_reveal, on_press = p.can_reveal and deck.act("reveal_in_finder", {path = source}) or nil},
			ui.button{key = "trash", shortcut = "cmd+backspace", h = 25, label = "Trash…", tone = "error", on_press = ui.intent("op", {op = "trash"})},
		} or false,
		k.toolbar{key = "file_form", label = "File actions", pad = 4, bg = "bg_elevated", radius = "radius.md", border = "border",
			ui.field{key = "file_name", label = "File or folder name", w = "grow", min_w = 156, min_h = 32, value = st.name, bg = "bg_field", border = problem and "error" or "line_strong", radius = "radius.md", on_change = ui.intent("name"),
				on_submit = submit,
				placeholder = st.op == "rename" and "New path in project" or (st.op == "folder" and "Folder · src/lib" or "File · src/main.odin")},
			k.button{key = "file_cancel", intent = "quiet", dense = true, label = "Cancel", on_press = ui.intent("op", {op = ""})},
			k.button{key = "file_go", intent = "primary", dense = true, label = st.op == "rename" and "Rename" or "Create", disabled = not ok, on_press = submit},
		},
		problem and ui.text{key = "file_error", problem, role = "alert", live = "assertive", tone = "error", w = "grow", wrap = true} or false,
	}
end

local function explorer(p, st)
	local tree, first = project_files(p, st)
	return ui.column{key = "explorer", gap = 8, w = p.small and 196 or 228, h = "grow", pad = {12, 8}, bg = "bg_sidebar",
		k.section{key = "title", label = "Explorer"},
		ui.row{key = "search", align = "center",
			ui.field{key = "filter", label = "Find a file", icon = "search", bg = "bg_field", border = "line_strong", radius = "radius.md", min_h = 32, w = "grow", value = st.filter or p.filter, placeholder = "Find a file",
				on_change = ui.intent("filter"), on_toggle = ui.intent("filter"), on_submit = p.live and ui.intent("submit_filter") or first},
		},
		p.root ~= "" and k.button{key = "project_search", label = "Find in project", desc = "⇧⌘F", intent = "quiet", w = "grow", justify = "start",
			on_press = {kind = "native", action = "search_project", args = {}}} or false,
		ui.row{key = "project_header", align = "center",
			ui.text{key = "project_title", "Project files", grow = 1, tone = "secondary", wrap = true},
			#visible > 0 and k.button{key = "select_all", label = "Select all", intent = "quiet", dense = true, shortcut = "cmd+a", on_press = ui.intent("select_all")} or false},
		p.pages > 1 and ui.row{key = "pages", align = "center", gap = 5,
			ui.button{key = "prev_page", label = "Previous", disabled = p.page == 0,
				on_press = {kind = "native", action = "explorer_page", args = {page = p.page - 1}}},
			ui.text{key = "page", (p.page + 1) .. " / " .. p.pages, tone = "muted", w = "grow"},
			ui.button{key = "next_page", label = "Next", disabled = p.page + 1 >= p.pages,
				on_press = {kind = "native", action = "explorer_page", args = {page = p.page + 1}}}} or false,
		tree,
		-- Selection actions grow below the rows, not between the two clicks.
		file_ops(p, st),
	}
end

local function checkout(p, st)
	if p.workspace_at_mac then
		return ui.text{key = "workspace_at_mac", "The IDE is open on a folder at your Mac" .. (p.host ~= "" and " · " .. p.host or ""), wrap = true, tone = "muted", pad = 12}
	end
	local rows = {}
	if st.recent then
		for _, folder in ipairs(p.recent) do
			local local_path = not p.web and folder.path
			local promote = local_path and not folder.missing
			rows[#rows + 1] = ui.row{key = "folder:" .. folder.id, gap = 6, align = "center",
				ui.button{key = "recent:" .. folder.id, icon = "folder", label = folder.label .. (folder.missing and " · Missing" or ""), w = "grow", clip = true,
					disabled = not local_path, on_press = local_path and deck.act("open_workspace", {path = local_path}) or nil,
					ui.tooltip{key = "tip", local_path or "Open at your Mac · " .. p.host}},
				ui.button{key = "promote:" .. folder.id, label = local_path and "Add as project" or "Add at your Mac · " .. p.host, fg = "hi",
					disabled = not promote, on_press = promote and deck.act("add_project", {cwd = local_path}) or nil}}
		end
	end
	return ui.column{key = "workspace_bar", bg = "rail",
		k.toolbar{key = "checkout", label = "Workspace", pad = {4, 12},
			p.narrow and #p.docs > 0 and k.button{key = "show_files", intent = "quiet", label = "Explorer", selected = st.files_open, icon = "sidebar_left", on_press = ui.intent("files_open")} or false,
			k.button{key = "workspace_open", intent = "quiet", label = not p.can_open and "Open folder at your Mac · " .. p.host or "Open folder…", icon = "folder_open", dense = true, wrap = true,
				disabled = not p.can_open, on_press = p.can_open and {kind = "native", action = "open_folder"} or nil,
				ui.tooltip{key = "tip", "Open a folder or file without adding a project · ⌘O"}},
			#p.recent > 0 and ui.button{key = "recent_folders", label = "Recent folders", h = 28, selected = st.recent == true,
				icon = st.recent and "chevron_up" or "chevron_down", on_press = ui.intent("recent")} or false,
			ui.spacer{key = "gap", grow = 1},
			p.workspace and ui.button{key = "promote", label = p.path and "Add as project" or "Add as project at your Mac · " .. p.host, h = 28, bg = "sel", fg = "hi",
				disabled = not p.path, on_press = p.path and deck.act("add_project", {cwd = p.path}) or nil} or
			k.button{key = "changes", dense = true, icon = "branch", label = "Changes", intent = "quiet", selected = p.show_changes, disabled = p.session == 0, on_press = p.session ~= 0 and ui.intent("changes", {session = p.session, path = not p.web and p.root or nil}) or nil}},
		#rows > 0 and ui.scroll{key = "recent_list", max_h = 200, pad = {4, 12}, gap = 3, table.unpack(rows)} or false}
end

local function outline(p, st)
	local rows = {}
	for i, sym in ipairs(p.symbols) do if not p.web or not st.picking or matches(st.symbol_query or "", sym.name) then
		rows[#rows + 1] = ui.button{key = "symbol:" .. i, label = sym.name .. "  ·  " .. sym.line, desc = sym.kind, clip = true,
			pad = {0, 4, 0, 4 + 10 * (sym.depth or 0)}, h = 26, on_press = deck.act("goto", {tab_id = p.active, line = sym.line})}
	end end
	return ui.column{key = "outline", w = p.small and "grow" or 200, h = "grow", pad = 8, gap = 8, bg = "bg_sidebar",
		not p.small and k.section{key = "title", label = "Outline"} or false,
		ui.button{key = "goto", h = 27, pad = {0, 8}, label = not p.web and "Go to symbol…  ⇧⌘O" or st.picking and "Cancel" or "Go to symbol…",
			disabled = p.web_outline and #p.symbols == 0, on_press = p.web and ui.intent("pick_symbol") or {kind = "native", action = "goto_symbol", args = {}}},
		p.web and st.picking and ui.field{key = "symbol_query", placeholder = "Filter symbols", value = st.symbol_query or "", on_change = ui.intent("symbol_query")} or false,
		#rows > 0 and ui.scroll{key = "symbols", grow = 1, table.unpack(rows)} or ui.text{key = "no_symbols", p.web and #p.symbols == 0 and "View symbols at your Mac · " .. p.host .. " — no outline shared." or "No symbols", wrap = true, tone = "muted"},
	}
end

local function editor(d, st, p, strip)
	local pane = d and p.tab_panes[d.tab]
	local open = ui.intent("drop_open", {root = p.root, accept_drag = true, accept_files = p.local_window, pane = pane or p.focused, split_axes = p.split_axes and p.split_axes[tostring(pane or p.focused)], focused = not pane or pane == p.focused})
	if d and d.kind == "changes" then
		if not p.web then return ui.surface{key = "diff", kind = "diff", view = "tab:" .. d.tab, grow = 1, on_drop = open} end
		local f = d.tab == p.active and p.change or nil
		local notice = not f and "Select a changed file" or f.diff_loading and "Loading diff…" or f.diff_notice
		return ui.column{key = "diff", grow = 1, on_drop = open,
			notice and notice ~= "" and k.feedback{key = "notice", kind = f and f.diff_loading and "loading" or "unavailable", label = notice} or false,
			f and (f.diff or "") ~= "" and ui.scroll{key = "diff_scroll", grow = 1,
				ui.diff{key = "selected_diff", view = f.diff, w = "grow"}} or false}
	end
	if d == nil then
		return ui.column{key = "editor_empty", grow = 1, align = "center", justify = "center", on_drop = open,
			ui.text{key = "drop_open", p.local_window and "Choose a file or drop one here to open it." or "Choose a file in Explorer to open it.", tone = "secondary", wrap = true, on_drop = open}}
	end
	local md = d.kind == "markdown"
	-- The tab identifies the document. Find and Save belong to the live buffer
	-- on both platforms so they always act on the latest local draft.
	local bar = {strip or false}
	if p.local_window then bar[#bar + 1] = ui.row{key = "drop_open", pad = {4, 8}, on_drop = open,
		ui.text{key = "hint", p.small and "Drop file" or "Drop a file to open", tone = "secondary"}} end
	if d.preview then bar[#bar + 1] = k.button{key = "keep", dense = true, intent = "quiet", label = "Keep open", on_press = deck.act("keep_tab", {tab_id = d.tab})} end
	local source = p.web and st.source or not p.web and p.sources[d.tab]
	if md then bar[#bar + 1] = ui.toggle{key = "source", label = "Source", on = source,
		on_toggle = p.web and ui.intent("source") or deck.act("markdown_view", {tab_id = d.tab, source = not source})} end
	if not md and d.tab == p.active then
		bar[#bar + 1] = ui.toggle{key = "outline", label = "Outline", on = st.outline, on_toggle = ui.intent("outline")}
	end
	local name = (d.name or "") ~= "" and d.name or d.title
	return ui.column{key = "document", grow = 1, bg = "bg_app",
		k.toolbar{key = "doc_bar", label = "Document actions", bg = "bg_sidebar", pad = {0, 8}, table.unpack(bar)},
		ui.separator{key = "doc_line"},
		ui.row{key = "doc_body", grow = 1,
			ui.surface{key = "editor", label = name, on_drop = open, kind = (md and not source) and "markdown" or "editor", view = "tab:" .. d.tab, grow = 1, min_h = 120},
			st.outline and d.tab == p.active and (p.small and ui.dialog{key = "outline_sheet", placement = "end", label = "Outline",
				on_toggle = ui.intent("outline"), outline(p, st)} or outline(p, st)) or false,
		},
	}
end

local function leaf(p, st, pane, d, weight)
	local strip = #p.docs > 0 and ui.use("deckhand.tab_strip", {key = "strip:" .. pane, w = "grow", h = 38}) or false
	local file = d and d.kind ~= "changes"
	return ui.column{key = "pane:" .. pane, grow = weight,
		not file and strip or false,
		p.show_changes and d and d.tab == p.active and ui.use("deckhand.changes", {key = "changes"}) or false,
		editor(d, st, p, file and strip)}
end

-- A split's id is also its ratio key, just as on the Session canvas.
local function editors(p, st, node, weight)
	if node.pane then
		local active = p.shown[node.pane]
		for _, d in ipairs(p.docs) do
			if d.tab == active then return leaf(p, st, node.pane, d, weight) end
		end
		return nil
	end
	local share = (node.per_100k or 50000) / 100000
	local a, b = editors(p, st, node.a, share), editors(p, st, node.b, 1 - share)
	if not a or not b then return a or b end
	return ui.split{key = "split:" .. node.split, grow = weight, dir = node.dir == "down" and "vertical" or nil,
		ratio_key = "split:" .. node.split, on_change = deck.act("set_split", {split = node.split}), a, b}
end

-- The browser receives a single restore handle instead of a stack serial.
-- The Mac uses only its guarded stack, never a previous reply after Undo.
local undo
return ui.component{
	id = "deckhand.ide",
	state = {schema = 1, retain = {"outline", "source", "hide_ignored"}, defaults = { source = false, outline = false, op = "", name = "", from = "", copied = "", directory = false, trash_path = "", trash_seq = 0}},
	select = function(v)
		local st, dv, fv = v.status or {}, v.docs or {}, v.files or {}
		local cur = st.current_session or 0
		local docs, tab_panes, sources, focused = {}, {}, {}, nil
		local insert, change
		local session_active, ide, shown = st.active_tab, {}, {}
		for _, s in ipairs((v.panes or {}).sessions or {}) do
			if s.session == cur then
				session_active, ide = s.active or session_active, s.ide or {}
				focused = ide.focused or s.focused
				for _, pane in ipairs(ide.panes or {}) do shown[pane.id] = pane.active end
			end
		end
		local active = ide.active or st.active_tab or 0
		local changes = fv.changes or {}
		if changes.selected == active then
			for _, f in ipairs(changes.files or {}) do if f.selected then change = f; break end end
		end
		for _, t in ipairs((v.tabs or {}).items or {}) do
			if t.session == cur then
				tab_panes[t.id], sources[t.id] = t.pane, t.source
				if t.id == session_active and (t.kind == "shell" or t.kind == "pi" or t.kind == "claude") and t.status == "running" and (t.machine or 0) == 0 then
					insert = (t.title or "") ~= "" and t.title or t.kind
				end
			end
		end
		for _, d in ipairs(dv.items or {}) do
			if d.session == cur then docs[#docs + 1] = d end
		end
		local client = v.client or {}
		local local_window = (client.caps or {}).local_window == true
		local web = web_projection(v)
		-- A browser checkout is an opaque handle, never a native snapshot's path.
		if web and not (fv.root or ""):match("^@%x+$") then fv = {} end
		local paths = {}
		for _, e in ipairs(fv.visible or fv.entries or {}) do
			if not e.more and not e.error and e.path == (fv.root or "") .. "/" .. (e.rel or e.name) then paths[e.path] = e.dir and "dir" or "file" end
		end
		if cut and (cut.root ~= fv.root or not paths[cut.path]) then cut = nil end
		if drop and (drop.root ~= fv.root or drop.target ~= fv.root and paths[drop.target] ~= drop.kind) then drop = nil end
		if drop and drop.internal then
			for _, path in ipairs(drop.paths) do if not paths[path] then drop = nil break end end
		end
		local result = (v.window or {}).last_result or {}
		local restore = web and result.ok and result.command == "delete_path" and ((result.data or {}).restore or {})[1]
		if restore and result.seq then undo = {id = restore.id, path = restore.path, seq = result.seq} end
		-- Legacy left_tab="changes" still uses the session mount in deckhand.work.
		local show_changes = false
		for _, doc in ipairs(docs) do if doc.tab == active and doc.kind == "changes" and (st.left_tab or fv.left_tab) == "files" then show_changes = true end end
		return {show_changes = show_changes, local_window = local_window, small = client.width_class ~= "wide", narrow = client.width_class == "narrow" and client.profile == "desktop",
			undo_trash = web or (v.window or {}).explorer_undo_trash, batch_undo = fv.explorer_undo or (v.window or {}).explorer_undo, symbols = fv.outline_symbols or {}, web_outline = (fv.root or ""):sub(1, 1) == "@", web = web,
			show_ignored = fv.show_ignored == true, seq = result.seq or (undo and undo.seq) or 0, undo = undo,
			operation = result.command, file_error = not result.ok and result.error,
			move_error = not result.ok and result.command == "rename_path" and result.error,
			copy_error = not result.ok and result.command == "fs_copy" and result.error,
			terminal_here = fv.terminal_here == true, insert = insert, session = cur, sources = sources, tab_panes = tab_panes, focused = focused, docs = docs, recent = (v.workspaces or {}).recent_folders or {},
			workspace_at_mac = web and st.workspace_at_mac, host = (v.workspaces or {}).host or "Deckhand host",
			can_open = (v.workspaces or {}).open_folder ~= false, can_reveal = (st.allowed or {}).reveal_in_finder ~= false and (fv.root or ""):sub(1, 1) ~= "@",
			workspace = st.workspace, path = not web and st.workspace_path or nil,
			legacy_focus = st.focus_widget == "files" or st.focus_widget == "files_name" or st.focus_widget == "files_filter",
			live = fv.visible ~= nil, pending = fv.filter_pending, page = fv.page or 0, pages = fv.pages or 0,
			active = active, session_active = session_active, change = change, shown = shown, split_axes = ide.split_axes, layout = (ide.zoomed or 0) == 0 and ide.layout, paths = paths, entries = fv.visible or fv.entries or {}, filter = fv.filter or "", root = fv.root or ""}
	end,
	render = function(p, st, ctx)
		local cur
		for _, d in ipairs(p.docs) do if d.tab == p.active then cur = d end end
		local files = not p.narrow or st.files_open or not cur
		return ui.column{key = "ide", grow = 1, role = "region",
			checkout(p, st), ui.separator{key = "bar_line"},
			ui.row{key = "panes", grow = 1, files and explorer(p, st) or false, files and ui.separator{key = "pane_line"} or false,
				ui.column{key = "workspace", grow = 1,
					p.layout and p.layout.split and editors(p, st, p.layout, 1) or leaf(p, st, p.tab_panes[p.active] or 0, cur, 1)}},
		}
	end,
	compact = function(p, st, ctx)
		local rows, cur = {}, nil
		for _, d in ipairs(p.docs) do
			if d.tab == p.active then cur = d end
			rows[#rows + 1] = ui.row{key = "row:" .. d.tab, align = "center",
				ui.button{key = "file:" .. d.tab, h = 30, pad = {0, 8}, icon = "file", grow = 1, clip = true, selected = p.active == d.tab,
					label = (d.preview and "Preview · " or "") .. (d.dirty and "● " or "") .. (d.title or d.name), on_press = deck.act("focus_tab", {tab_id = d.tab})},
				not d.pinned and ui.button{key = "close:" .. d.tab, h = 30, label = "Close", on_press = deck.act("close_tab", {tab_id = d.tab})} or false}
		end
		return ui.column{key = "ide", grow = 1, gap = 4,
			checkout(p, st),
			#rows > 0 and ui.scroll{key = "files", max_h = 110, gap = 2, table.unpack(rows)} or ui.text{key = "empty", "No open files", tone = "muted"},
			p.show_changes and ui.use("deckhand.changes", {key = "changes"}) or false,
			cur and editor(cur, st, p) or false,
		}
	end,
	intents = {
		files_open = function(st) st.files_open = not st.files_open end,
		recent = function(st) st.recent = not st.recent end,
		pick_symbol = function(st) st.picking, st.symbol_query = not st.picking, "" end,
		symbol_query = function(st, a) st.symbol_query = a.value or "" end,
		copy_file = function(st, a)
			if st.op == "menu" then st.op = "selected" end
			st.copy_root, st.copy_seq = a.root, a.seq
			deck.actions.dispatch(deck.act("fs_copy", a.args))
		end,
		filter = function(st, a)
			st.filter = a.value or ""
			deck.actions.dispatch(deck.act("set_files_filter", {text = st.filter}))
		end,
		submit_filter = function(st, a)
			local text = a.value or st.filter or ""
			if text:find("%S") then
				st.filter = text
				deck.actions.dispatch{kind = "native", action = "explorer_filter_submit", args = {text = text}}
			end
		end,
		changes = function(st, a)
			deck.actions.dispatch(deck.act("changes_open", a))
		end,
		insert = function(st, a)
			if multi then multi.menu = false else st.op = "selected" end
			deck.actions.dispatch{kind = "native", action = "explorer_insert",
				args = {paths = multi and multi.paths or {st.from}, tab_id = a.tab_id, relative = a.relative}}
		end,
		drop_open = function(st, a)
			if drop then return end
			local src = a.payload
			if src and src.kind == "tab" then
				if a.zone == "center" then
					if src.pane ~= a.pane then deck.actions.dispatch(deck.act("move_tab", {tab_id = src.id, pane = a.pane})) end
				else
					local axis = (a.zone == "left" or a.zone == "right") and "x" or "y"
					if a.split_axes and not (a.split_axes[tostring(src.pane)] or ""):find(axis, 1, true) then return end
					local dir = ({top = "up", bottom = "down"})[a.zone] or a.zone
					deck.actions.dispatch(deck.act("split_pane", {tab_id = src.id, pane = a.pane, direction = dir}))
				end
				return
			end
			local path = a.row and a.row.root == a.root and not a.row.dir and a.row.path or a.file
			local paths = src and src.kind == "file" and (src.handles or {src.handle}) or {path}
			local pane = (src or not a.focused) and a.pane or nil
			-- A folder can be pasted, but never counts against the 20-file open limit.
			local files = {}
			if src then for _, row in ipairs(visible) do if not row.dir then files[row.path] = true end end end
			local opened = 0
			for _, file in ipairs(paths) do
				if not src or files[file] then
					deck.actions.dispatch{kind = "native", action = "drop_open", args = {path = file, pane = pane}}
					opened = opened + 1
					if opened == 20 then break end
				end
			end
		end,
		drop_row = function(st, a)
			local src = a.payload
			if drop or a.row and a.row.root ~= a.root or src and src.kind ~= "file" then return end
			local folder = a.dir and a.path or a.path:match("^(.*)/")
			local paths = src and (src.handles or {src.handle}) or a.row and (multi and multi.chosen[a.row.path] and multi.paths or {a.row.path}) or a.files or {a.file}
			if not folder or #paths == 0 then return end
			local to
			for _, from in ipairs(paths) do
				if from:find("%c") or (src and from:sub(1, #a.root + 1) ~= a.root .. "/") or (not src and from:sub(1, 1) ~= "/") then return end
				local name = from:match("[^/]+$")
				if not name or name == "." or name == ".." or folder == from or folder:sub(1, #from + 1) == from .. "/" then return end
				if #paths == 1 then to = folder .. "/" .. name end
			end
			drop = {root = a.root, target = a.path, kind = a.dir and "dir" or "file", folder = folder, paths = paths,
				internal = src ~= nil or a.row ~= nil, alt = a.alt, to = to}
		end,
		cancel_drop = function() drop = nil end,
		confirm_drop = function(st, a)
			if not drop or a.move and (not drop.internal or drop.alt) then return end
			if a.move then st.move_root, st.move_seq = drop.root, a.seq
			else st.copy_root, st.copy_seq = drop.root, a.seq end
			if #drop.paths > 1 then
				local id = not drop.internal and "explorer_import" or a.move and "explorer_move" or "explorer_copy"
				deck.actions.dispatch{kind = "native", action = id, args = {paths = drop.paths, dir = drop.folder}}
			else
				local from, to = drop.paths[1], drop.to
				deck.actions.dispatch(a.move and deck.act("rename_path", {from = from, to = to}) or deck.act("fs_copy", {from = from, to = to, unique = true}))
			end
			drop, st.op = nil, ""
		end,
		extend = extend,
		select_all = function(st)
			if #visible == 0 then return end
			multi, st.op, st.from = nil, "selected", visible[1].path
			extend(st, {path = visible[#visible].path})
		end,
		multi_menu = function() if multi then multi.menu = true end end,
		dismiss_batch = function() if multi then multi.menu = false end end,
		batch = function(st, a)
			if not multi then return end
			multi.menu = false
			if a.op == "trash" then
				st.trash_path, st.op = "", ""
				deck.actions.dispatch(deck.act("delete_path", {paths = multi.paths, undoable = true}))
			elseif a.op == "duplicate" then
				deck.actions.dispatch{kind = "native", action = "explorer_copy", args = {paths = multi.paths}}
			else
				if a.op ~= "cut" then
					deck.actions.dispatch{kind = "native", action = "explorer_copy_paths", args = {paths = multi.paths, relative = a.op == "relative", quote = a.op == "copy"}}
				end
				if a.op == "copy" or a.op == "cut" then
					clip, cut, st.copied, st.op = multi, nil, "", ""
					clip.cut = a.op == "cut"
				end
			end
		end,
		paste_batch = function(st, a)
			if not clip then return end
			deck.actions.dispatch{kind = "native", action = clip.cut and "explorer_move" or "explorer_copy", args = {paths = clip.paths, dir = a.dir}}
			clip = nil
			if st.op == "menu" then st.op = "selected" end
		end,
		copy = function(st, a)
			deck.actions.dispatch{kind = "native", action = "explorer_copy_paths", args = {paths = {st.from}, quote = true}}
			clip, cut, st.copied, st.op = nil, nil, st.from, a and a.keep and "selected" or ""
		end,
		cut = function(st, a)
			clip, cut = nil, {path = st.from, root = a.root}
			st.copied, st.op = "", a.keep and "selected" or ""
		end,
		cancel_cut = function(st) cut, clip = nil, nil end,
		move = function(st, a)
			if not cut then return end
			st.move_root, st.move_seq = cut.root, a.seq
			deck.actions.dispatch(deck.act("rename_path", {from = cut.path, to = a.to}))
			cut, st.op = nil, ""
		end,
		trash = function(st, a)
			st.trash_seq, st.trash_path, st.op = a.seq, a.path, ""
			deck.actions.dispatch(deck.act("delete_path", {path = a.path, undoable = true}))
		end,
		undo = function(st, a)
			st.trash_path = ""
			deck.actions.dispatch(deck.act("restore_path", {id = a.id}))
		end,
		source = function(st) st.source = not st.source end,
		outline = function(st) st.outline = not st.outline end,
		-- A create is relative to the selection; Rename still accepts a project path.
		op = function(st, a)
			st.submitted = nil
			if a.op == "trash" or a.op == "rename" or a.op == "selected" then st.op = a.op
			elseif a.op == "" or st.op == a.op then st.op = "" else st.op, st.name, st.from, st.base, st.base_root = a.op, "", "", a.base, a.root end
		end,
		select_file = function(st, a)
			-- The Lua tree owns selection, even after a client requested legacy Files focus.
			if a.clear_focus then deck.actions.dispatch(deck.act("set_focus", {widget = ""})) end
			st.move_root = nil
			st.op, st.from, st.name, st.directory = "selected", a.path, a.rel, a.dir == true
			if a.dir then
				deck.actions.dispatch(deck.act("files_expand", {path = a.path, expanded = not a.expanded}))
			else
				deck.actions.dispatch(deck.act("open_file", {path = a.path, preview = a.preview}))
			end
		end,
		menu_action = function(st, a)
			st.op = "selected"
			deck.actions.dispatch(a.act)
		end,
		file_menu = function(st, a)
			if multi and multi.chosen[a.path] then multi.menu = true return end
			st.move_root = nil
			st.op, st.from, st.name, st.directory = "menu", a.path, a.rel, a.dir == true
		end,
		submit_name = function(st, a)
			st.submitted, st.submit_seq, st.operation = a.act.args.path or a.act.args.to, a.seq, a.act.action
			deck.actions.dispatch(a.act)
		end,
		name = function(st, a) st.name, st.submitted = a.value or "", nil end,
	},
}
