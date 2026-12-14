-- Project IDE. Open documents use the native editor; Project Files and the
-- file-name filter are separate from ⇧⌘F's content search.
local function matches(q, s)
	q = (q or ""):lower()
	s = (s or ""):lower()
	for w in q:gmatch("%S+") do
		if not s:find(w, 1, true) then return false end
	end
	return true
end

-- Project Files: a nested tree (folders first, as the core lists them), or with a filter (the
-- Explorer's, Project Find's) the matching files flat.
local function project_files(p, st)
	local q = ((st.filter or "") .. " " .. (p.find or "")):match("^%s*(.-)%s*$")
	local rows = {}
	if q ~= "" then
		for _, e in ipairs(p.entries) do
			if not e.dir and #rows < 200 and matches(q, e.rel or e.name) then
				rows[#rows + 1] = ui.tree_item{key = "path:" .. (e.rel or e.name), label = e.name, icon = "file", desc = e.rel,
					on_press = deck.act("open_file", {path = e.path}), on_context = ui.intent("rename", {path = e.path, rel = e.rel or e.name})}
			end
		end
	else
		-- entries come depth first, folders first: a stack of open folders builds the nesting
		local stack = {{rel = "", kids = rows}}
		for _, e in ipairs(p.entries) do
			local rel = e.rel or e.name
			while #stack > 1 and rel:sub(1, #stack[#stack].rel + 1) ~= stack[#stack].rel .. "/" do
				local top = table.remove(stack)
				local parent = stack[#stack].kids
				parent[#parent + 1] = ui.tree_item{key = "dir:" .. top.rel, label = top.name, icon = "folder", tone = "secondary", weight = "medium",
					on_context = ui.intent("rename", {path = top.path, rel = top.rel, dir = true}), table.unpack(top.kids)}
			end
			if e.dir then
				stack[#stack + 1] = {rel = rel, name = e.name, path = e.path, kids = {}}
			else
				local kids = stack[#stack].kids
				kids[#kids + 1] = ui.tree_item{key = "path:" .. rel, label = e.name, icon = "file", on_press = deck.act("open_file", {path = e.path}),
					on_context = ui.intent("rename", {path = e.path, rel = rel})}
			end
		end
		while #stack > 1 do
			local top = table.remove(stack)
			local parent = stack[#stack].kids
			parent[#parent + 1] = ui.tree_item{key = "dir:" .. top.rel, label = top.name, icon = "folder", tone = "secondary", weight = "medium",
				on_context = ui.intent("rename", {path = top.path, rel = top.rel, dir = true}), table.unpack(top.kids)}
		end
	end
	if #rows == 0 then
		return ui.text{key = "project_empty", q ~= "" and "No file matches" or "No project files", tone = "muted"}
	end
	return ui.scroll{key = "project_scroll", grow = 1, ui.tree{key = "project", label = "Project files", table.unpack(rows)}}
end

-- New file, New folder and Rename: a name inside the project's folder (p.root), then the command.
local function file_ops(p, st)
	if p.root == "" then return false end
	local undo = p.undo and p.undo.seq > st.trash_seq and p.undo.path == st.trash_path and p.undo
	local pasted = st.copied ~= "" and st.copied:match("[^/]+$")
	local source = (st.op == "rename" or st.op == "trash") and st.from:sub(1, #p.root + 1) == p.root .. "/" and st.from
	local dest = source and (st.directory and source or source:match("^(.*)/")) or p.root
	local bar = ui.row{key = "file_ops", gap = 3, wrap = true, role = "toolbar", label = "Project files",
		ui.button{key = "new_file", h = 27, pad = {0, 5}, label = "File", icon = "new_file", fg = "hi", selected = st.op == "file", on_press = ui.intent("op", {op = "file"})},
		ui.button{key = "new_folder", h = 27, pad = {0, 5}, label = "Folder", icon = "new_folder", fg = "hi", selected = st.op == "folder", on_press = ui.intent("op", {op = "folder"})},
		ui.button{key = "refresh", h = 27, pad = {0, 5}, label = "Refresh", icon = "refresh", fg = "muted", on_press = {kind = "native", action = "files_refresh", args = {}}},
		ui.toggle{key = "show_ignored", label = "Show ignored files", h = 25, on = p.show_ignored,
			on_toggle = deck.act("set_files_hide_ignored", {hide = p.show_ignored})},
		pasted and ui.button{key = "paste", label = "Paste", h = 25, desc = pasted .. " → " .. dest,
			on_press = deck.act("fs_copy", {from = st.copied, to = dest .. "/" .. pasted, unique = true})} or false,
		undo and ui.button{key = "undo", label = "Undo Trash", h = 25, desc = undo.path,
			on_press = ui.intent("undo", {id = undo.id})} or false,
	}
	if st.op == "" or ((st.op == "rename" or st.op == "trash") and not source) then return bar end
	if st.op == "trash" then
		return ui.column{key = "file_ops_box", gap = 4, bar,
			ui.text{key = "warning", "Move " .. source:sub(#p.root + 2) .. " to the Trash?", wrap = true},
			ui.row{key = "confirm", gap = 4, wrap = true,
				ui.button{key = "cancel_trash", label = "Cancel", on_press = ui.intent("op", {op = "rename"})},
				ui.button{key = "confirm_trash", label = "Confirm Trash", tone = "error", on_press = ui.intent("trash", {path = source, seq = p.seq})}}}
	end
	local name = st.name:gsub("^/+", "")
	local ok = name ~= "" and not name:find("%.%.")
	local target = (p.root:gsub("/+$", "")) .. "/" .. name
	local act
	if ok and st.op == "file" then act = deck.act("create_file", {path = target})
	elseif ok and st.op == "folder" then act = deck.act("create_dir", {path = target})
	elseif ok and st.op == "rename" then act = deck.act("rename_path", {from = st.from, to = target}) end
	return ui.column{key = "file_ops_box", gap = 4,
		bar,
		source and ui.row{key = "selection", gap = 3, wrap = true,
			ui.button{key = "copy", h = 25, label = "Copy", on_press = ui.intent("copy")},
			ui.button{key = "duplicate", h = 25, label = "Duplicate", on_press = deck.act("fs_copy", {from = source, to = source, unique = true})},
			ui.button{key = "reveal", h = 25, label = "Reveal in Finder", icon = "reveal", on_press = deck.act("reveal_in_finder", {path = source})},
			ui.button{key = "trash", h = 25, label = "Trash…", tone = "error", on_press = ui.intent("op", {op = "trash"})},
		} or false,
		ui.row{key = "file_form", gap = 5, pad = 6, bg = "pop", radius = "radius.md", border = "line", wrap = true,
			ui.field{key = "file_name", w = 194, value = st.name, bg = "bg_field", on_change = ui.intent("name"),
				placeholder = st.op == "rename" and "New path in project" or (st.op == "folder" and "Folder · src/lib" or "File · src/main.odin")},
			ui.button{key = "file_go", h = 27, pad = {0, 8}, label = st.op == "rename" and "Rename" or "Create", bg = "sel", fg = "hi", disabled = not ok, on_press = act},
			ui.button{key = "file_cancel", h = 27, pad = {0, 8}, label = "Cancel", tone = "secondary", on_press = ui.intent("op", {op = ""})},
		},
	}
end

local function explorer(p, st, doc)
	local rows = {}
	for _, d in ipairs(p.docs) do
		if matches(st.filter, d.name ~= "" and d.name or d.title) then
			local marks = {}
			if d.dirty then marks[#marks + 1] = "●" end
			marks[#marks + 1] = d.preview and "Preview" or "Pinned"
			rows[#rows + 1] = ui.tree_item{key = "file:" .. d.tab, label = d.name ~= "" and d.name or d.title,
				icon = d.kind == "markdown" and "file_doc" or "file_code", desc = table.concat(marks, " · "), selected = d.doc ~= 0 and d.doc == doc,
				on_press = ui.intent("open", {active = p.active, doc = d.doc, tab = d.tab})}
		end
	end
	for _, o in ipairs(p.open) do
		if not p.in_session[o.id] and matches(st.filter, o.name) then
			rows[#rows + 1] = ui.tree_item{key = "doc:" .. o.id, label = o.name, desc = o.dirty and "● Open elsewhere" or "Open elsewhere",
				icon = "file", selected = o.id == doc, on_press = ui.intent("open", {active = p.active, doc = o.id, tab = 0})}
		end
	end
	return ui.column{key = "explorer", gap = 7, w = 228, h = "grow", pad = {10, 9}, bg = "rail",
		ui.text{key = "title", "Files", weight = "semibold"},
		ui.row{key = "search", pad = {0, 6}, bg = "bg_field", border = "line", radius = "radius.md", align = "center",
			ui.icon{key = "icon", name = "search", fg = "muted"},
			ui.field{key = "filter", bg = "bg_field", border = "bg_field", w = "grow", value = st.filter, placeholder = "Filter files", on_change = ui.intent("filter")},
		},
		#rows > 0 and ui.scroll{key = "open_scroll", max_h = 160, ui.tree{key = "files", label = "Open files", gap = 2, table.unpack(rows)}} or ui.text{key = "empty", "No open files", tone = "muted"},
		ui.separator{key = "open_line"},
		p.root ~= "" and ui.button{key = "project_search", label = "Find in project  ⇧⌘F", icon = "search", fg = "hi",
			on_press = {kind = "native", action = "search_project", args = {}}} or false,
		ui.field{key = "find", bg = "bg_field", value = st.find, placeholder = "Filter project paths", on_change = ui.intent("find"),
			on_submit = (st.find ~= "" or p.find ~= "") and deck.act("set_files_filter", {text = st.find}) or nil},
		ui.text{key = "project_title", "Project files", weight = "semibold", tone = "secondary"},
		file_ops(p, st),
		project_files(p, st),
	}
end

local function checkout(p, st)
	local kids = {ui.icon{key = "branch", name = "branch", fg = "muted"},
		ui.text{key = "label", wrap = true, p.checkouts[1] and ("Checkout · " .. p.checkouts[1]) or "Checkout · the project's folder", tone = "secondary"},
		ui.spacer{key = "gap", grow = 1},
		ui.button{key = "changes", h = 27, pad = {0, 8}, label = "Changes", bg = "sel", fg = "hi", disabled = p.session == 0, on_press = p.session ~= 0 and ui.intent("changes", {session = p.session, path = p.root}) or nil},
	}
	return ui.row{key = "checkout", wrap = true, bg = "rail", pad = {5, 12}, gap = 6, align = "center", table.unpack(kids)}
end

local function outline(p)
	local rows = {}
	for i, sym in ipairs(p.symbols) do
		rows[i] = ui.button{key = "symbol:" .. i, label = sym.name .. "  ·  " .. sym.line, desc = sym.kind, clip = true,
			pad = {0, 4, 0, 4 + 10 * (sym.depth or 0)}, h = 26, on_press = deck.act("goto", {tab_id = p.active, line = sym.line})}
	end
	return ui.column{key = "outline", w = 200, h = "grow", pad = 10, gap = 6, bg = "rail",
		ui.text{key = "title", "Outline", weight = "semibold", fg = "muted"},
		ui.button{key = "goto", h = 27, pad = {0, 8}, label = "Go to symbol…  ⇧⌘O", on_press = {kind = "native", action = "goto_symbol", args = {}}},
		#rows > 0 and ui.scroll{key = "symbols", grow = 1, table.unpack(rows)} or ui.text{key = "no_symbols", "No symbols", tone = "muted"},
	}
end

local function editor(d, st, p)
	if d == nil or d.doc == 0 then
		return ui.column{key = "editor_empty", grow = 1, align = "center", justify = "center",
			ui.text{key = "hint", "Choose a file to edit.", tone = "muted"}}
	end
	local md = d.kind == "markdown"
	local bar = {ui.text{key = "name", (d.dirty and "● " or "") .. (d.name ~= "" and d.name or d.title), weight = "medium"},
		ui.spacer{key = "gap", grow = 1}}
	if d.preview then bar[#bar + 1] = ui.button{key = "keep", h = 27, pad = {0, 8}, label = "Keep open", bg = "sel", fg = "hi", on_press = deck.act("keep_tab", {tab_id = d.tab})} end
	if md then bar[#bar + 1] = ui.toggle{key = "source", label = "Source", on = st.source, on_toggle = ui.intent("source")} end
	if not md and d.tab == p.active then
		if not p.web then
			bar[#bar + 1] = ui.button{key = "find_file", icon = "search", h = 27, pad = {0, 5}, on_press = {kind = "native", action = "find_in_file"}, ui.tooltip{key = "tip", "Find in file"}}
		end
		bar[#bar + 1] = ui.toggle{key = "outline", label = "Outline", on = st.outline, on_toggle = ui.intent("outline")}
		bar[#bar + 1] = ui.button{key = "save", label = "Save", h = 27, pad = {0, 8}, bg = "hi", fg = "text_on_accent", disabled = not d.dirty,
			on_press = deck.act("save_file", {tab_id = d.tab})}
	end
	return ui.column{key = "document", grow = 1, bg = "bg",
		ui.row{key = "doc_bar", wrap = true, bg = "rail", pad = {5, 12}, gap = 6, align = "center", table.unpack(bar)},
		ui.separator{key = "doc_line"},
		ui.row{key = "doc_body", grow = 1,
			ui.surface{key = "editor", kind = (md and not st.source) and "markdown" or "editor", view = "doc:" .. d.doc, grow = 1, min_w = 200, min_h = 120},
			st.outline and d.tab == p.active and outline(p) or false,
		},
	}
end

-- Retain the last restore handle across unrelated window replies. Only a
-- confirmed trash of this exact path after the recorded sequence can use it.
local undo
return ui.component{
	id = "deckhand.ide",
	state = {schema = 1, defaults = {filter = "", find = "", doc = 0, tab = 0, source = false, outline = false, op = "", name = "", from = "", copied = "", directory = false, trash_path = "", trash_seq = 0}},
	select = function(v)
		local st, dv, fv = v.status or {}, v.docs or {}, v.files or {}
		local cur = st.current_session or 0
		local docs, in_session = {}, {}
		for _, d in ipairs(dv.items or {}) do
			if d.session == cur then
				docs[#docs + 1] = d
				if (d.doc or 0) ~= 0 then in_session[d.doc] = true end
			end
		end
		local result = (v.window or {}).last_result or {}
		local restore = result.ok and result.command == "delete_path" and ((result.data or {}).restore or {})[1]
		if restore and result.seq then undo = {id = restore.id, path = restore.path, seq = result.seq} end
		return {symbols = fv.outline_symbols or {}, web = (v.client or {}).platform == "web",
			show_ignored = fv.show_ignored == true, seq = result.seq or (undo and undo.seq) or 0, undo = undo,
			session = cur, docs = docs, in_session = in_session, open = dv.open or {}, checkouts = fv.checkout_names or {},
			active = st.active_tab or 0, entries = fv.entries or {}, find = fv.filter or "", root = fv.root or ""}
	end,
	render = function(p, st, ctx)
		local cur, tabs = nil, {}
		local tab = st.opened_from == p.active and st.tab ~= 0 and st.tab or p.active
		for _, d in ipairs(p.docs) do
			if d.tab == tab then cur = d end
			if d.doc ~= 0 then
				tabs[#tabs + 1] = ui.tab{key = "tab:" .. d.tab, label = (d.name ~= "" and d.name or d.title) .. (d.dirty and " •" or ""),
					active = d.tab == tab, icon = d.kind == "markdown" and "file_doc" or "file_code", h = 36, max_w = 160, clip = true,
					on_press = ui.intent("open", {active = p.active, doc = d.doc, tab = d.tab})}
				tabs[#tabs + 1] = ui.button{key = "close:" .. d.tab, icon = "close", h = 24, w = 22, pad = {0, 4}, tone = "muted",
					on_press = deck.act("close_tab", {tab_id = d.tab})}
			end
		end
		if st.doc ~= 0 and st.tab == 0 and st.opened_from == p.active then
			for _, o in ipairs(p.open) do if o.id == st.doc then cur = {doc = o.id, tab = 0, name = o.name, title = o.name, dirty = o.dirty, kind = "editor"} end end
		end
		return ui.column{key = "ide", grow = 1, role = "region",
			checkout(p, st), ui.separator{key = "bar_line"},
			ui.row{key = "panes", grow = 1, explorer(p, st, cur and cur.doc or 0), ui.separator{key = "pane_line"},
				ui.column{key = "workspace", grow = 1,
					#tabs > 0 and ui.scroll{key = "tab_scroll", axis = "x", h = 36, ui.tabs{key = "tabs", table.unpack(tabs)}} or false,
					editor(cur, st, p)}},
		}
	end,
	compact = function(p, st, ctx)
		local rows = {}
		for _, d in ipairs(p.docs) do
			rows[#rows + 1] = ui.button{key = "file:" .. d.tab, h = 27, pad = {0, 8}, icon = "file", w = "grow", clip = true, selected = p.active == d.tab, label = (d.dirty and "● " or "") .. (d.name ~= "" and d.name or d.title),
				on_press = deck.act("focus_tab", {tab_id = d.tab})}
		end
		return ui.column{key = "ide", gap = 4,
			checkout(p, st),
			#rows > 0 and ui.column{key = "files", gap = 2, table.unpack(rows)} or ui.text{key = "empty", "No open files", tone = "muted"},
		}
	end,
	intents = {
		filter = function(st, a) st.filter = a.value or "" end,
		find = function(st, a) st.find = a.value or "" end,
		open = function(st, a)
			st.doc, st.tab, st.opened_from = a.doc or 0, a.tab or 0, a.active
			if st.tab ~= 0 then deck.actions.dispatch(deck.act("focus_tab", {tab_id = st.tab})) end
		end,
		changes = function(st, a)
			deck.actions.dispatch(deck.act("changes_open", a))
			deck.actions.dispatch(deck.act("set_left_tab", {tab = "sessions", keep_layout = true}))
		end,
		copy = function(st) st.copied, st.op = st.from, "" end,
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
		-- New file / New folder (again, or Cancel: closed); a file's right-click: Rename
		op = function(st, a)
			if a.op == "trash" or a.op == "rename" then st.op = a.op
			elseif a.op == "" or st.op == a.op then st.op = "" else st.op, st.name, st.from = a.op, "", "" end
		end,
		rename = function(st, a) st.op, st.from, st.name, st.directory = "rename", a.path or "", a.rel or "", a.dir == true end,
		name = function(st, a) st.name = a.value or "" end,
	},
}
