-- deckhand.ide: the Project IDE (W09 D05; deckhand.work's IDE mode, the left tab "files"). Its own
-- working set, independent of the last focused session: the Explorer (the open documents and the
-- current session's file tabs, filtered) and Project Files (the project's folders and files,
-- deck.view.files.entries: a click on any file opens it, open_file), Preview versus Pinned tabs
-- (Keep makes a preview a tab of its own), the document as the core-owned editor
-- (ui.surface{kind = "editor", view = "doc:<id>"}: one buffer per file identity, never a second
-- writable copy; a Markdown file as its preview or its source), Outline (the editor's own, go to
-- symbol), Project Find (set_files_filter: Project Files narrowed to it) and Changes (the
-- checkout's diff: changes_open). Never a query whose reply Lua would not see (find_files,
-- list_worktrees).
-- Paths reach Lua only in the window's own view (files.entries; a browser's is empty): the open
-- files are named by their last part, the core resolves them.
-- W15: New file and New folder (create_file, create_dir: a name inside the project's folder,
-- deck.view.files.root) and Rename (rename_path: right-click a file or folder of Project Files,
-- then its new name inside the project). The window's own view only (a browser has no root).
-- Reads deck.view.docs, .files, .tabs and .status. Compact (a phone): the open files and Changes;
-- sustained editing stays on a larger layout (Web-and-Phone).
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
				rows[#rows + 1] = ui.tree_item{key = "path:" .. (e.rel or e.name), label = e.name, desc = e.rel,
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
				parent[#parent + 1] = ui.tree_item{key = "dir:" .. top.rel, label = top.name,
					on_context = ui.intent("rename", {path = top.path, rel = top.rel}), table.unpack(top.kids)}
			end
			if e.dir then
				stack[#stack + 1] = {rel = rel, name = e.name, path = e.path, kids = {}}
			else
				local kids = stack[#stack].kids
				kids[#kids + 1] = ui.tree_item{key = "path:" .. rel, label = e.name, on_press = deck.act("open_file", {path = e.path}),
					on_context = ui.intent("rename", {path = e.path, rel = rel})}
			end
		end
		while #stack > 1 do
			local top = table.remove(stack)
			local parent = stack[#stack].kids
			parent[#parent + 1] = ui.tree_item{key = "dir:" .. top.rel, label = top.name,
				on_context = ui.intent("rename", {path = top.path, rel = top.rel}), table.unpack(top.kids)}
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
	local bar = ui.row{key = "file_ops", gap = 4, wrap = true,
		ui.button{key = "new_file", label = "New file", selected = st.op == "file", on_press = ui.intent("op", {op = "file"})},
		ui.button{key = "new_folder", label = "New folder", selected = st.op == "folder", on_press = ui.intent("op", {op = "folder"})},
	}
	if st.op == "" then return bar end
	local name = st.name:gsub("^/+", "")
	local ok = name ~= "" and not name:find("%.%.")
	local target = (p.root:gsub("/+$", "")) .. "/" .. name
	local act
	if ok and st.op == "file" then act = deck.act("create_file", {path = target})
	elseif ok and st.op == "folder" then act = deck.act("create_dir", {path = target})
	elseif ok and st.op == "rename" then act = deck.act("rename_path", {from = st.from, to = target}) end
	return ui.column{key = "file_ops_box", gap = 4,
		bar,
		ui.row{key = "file_form", gap = 4, align = "center",
			ui.field{key = "file_name", value = st.name, grow = 1, on_change = ui.intent("name"),
				placeholder = st.op == "rename" and "New name inside the project" or (st.op == "folder" and "Folder name (e.g. src/lib)" or "File name (e.g. src/main.odin)")},
			ui.button{key = "file_go", label = st.op == "rename" and "Rename" or "Create", disabled = not ok, on_press = act},
			ui.button{key = "file_cancel", label = "Cancel", on_press = ui.intent("op", {op = ""})},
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
				desc = table.concat(marks, " · "), selected = d.doc ~= 0 and d.doc == doc,
				on_press = ui.intent("open", {doc = d.doc, tab = d.tab})}
		end
	end
	for _, o in ipairs(p.open) do
		if not p.in_session[o.id] and matches(st.filter, o.name) then
			rows[#rows + 1] = ui.tree_item{key = "doc:" .. o.id, label = o.name, desc = o.dirty and "● Open elsewhere" or "Open elsewhere",
				selected = o.id == doc, on_press = ui.intent("open", {doc = o.id, tab = 0})}
		end
	end
	return ui.column{key = "explorer", gap = 8, w = 250, grow = 1, pad = 12, bg = "rail",
		ui.text{key = "title", "Explorer", weight = "semibold", fg = "muted"},
		ui.field{key = "filter", bg = "bg_field", value = st.filter, placeholder = "Filter files", on_change = ui.intent("filter")},
		#rows > 0 and ui.tree{key = "files", label = "Open files", table.unpack(rows)} or ui.text{key = "empty", "No open files", tone = "muted"},
		ui.text{key = "find_title", "Find in project", weight = "semibold", fg = "muted"},
		ui.field{key = "find", bg = "bg_field", value = st.find, placeholder = "Search the project", on_change = ui.intent("find"),
			on_submit = st.find ~= "" and deck.act("set_files_filter", {text = st.find}) or nil},
		ui.text{key = "project_title", "Project files", weight = "semibold", fg = "muted"},
		file_ops(p, st),
		project_files(p, st),
	}
end

local function checkout(p, st)
	local kids = {ui.text{key = "label", p.checkouts[1] and ("Checkout · " .. p.checkouts[1]) or "Checkout · the project's folder", tone = "secondary"},
		ui.spacer{key = "gap", grow = 1},
		ui.button{key = "changes", label = "Changes", disabled = p.session == 0, on_press = p.session ~= 0 and deck.act("changes_open", {session = p.session}) or nil},
	}
	return ui.row{key = "checkout", pad = {4, 14}, gap = 6, align = "center", table.unpack(kids)}
end

local function editor(d, st)
	if d == nil or d.doc == 0 then
		return ui.column{key = "editor_empty", grow = 1, align = "center", justify = "center",
			ui.text{key = "hint", "Open a file from the Explorer", tone = "muted"}}
	end
	local md = d.kind == "markdown"
	local bar = {ui.text{key = "name", (d.dirty and "● " or "") .. (d.name ~= "" and d.name or d.title), weight = "medium"},
		ui.spacer{key = "gap", grow = 1}}
	if d.preview then bar[#bar + 1] = ui.button{key = "keep", label = "Keep open", on_press = deck.act("keep_tab", {tab_id = d.tab})} end
	if md then bar[#bar + 1] = ui.toggle{key = "source", label = "Source", on = st.source, on_toggle = ui.intent("source")} end
	bar[#bar + 1] = ui.toggle{key = "outline", label = "Outline", on = st.outline, on_toggle = ui.intent("outline")}
	return ui.column{key = "document", grow = 1, gap = 4,
		ui.row{key = "doc_bar", pad = {4, 14}, gap = 6, align = "center", table.unpack(bar)},
		ui.row{key = "doc_body", grow = 1, gap = 6,
			ui.surface{key = "editor", kind = (md and not st.source) and "markdown" or "editor", view = "doc:" .. d.doc, grow = 1, min_w = 200, min_h = 120},
			st.outline and ui.column{key = "outline", w = 200, gap = 4,
				ui.text{key = "title", "Outline", weight = "semibold", fg = "muted"},
				ui.text{key = "hint", "The editor lists this file's symbols; go to one with ⇧⌘O", tone = "muted", wrap = true},
				ui.button{key = "goto", label = "Go to symbol…", on_press = deck.act("set_focus", {widget = "palette"})},
			} or false,
		},
	}
end

return ui.component{
	id = "deckhand.ide",
	state = {schema = 1, defaults = {filter = "", find = "", doc = 0, tab = 0, source = false, outline = false, op = "", name = "", from = ""}},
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
		return {session = cur, docs = docs, in_session = in_session, open = dv.open or {}, checkouts = fv.checkout_names or {},
			active = st.active_tab or 0, entries = fv.entries or {}, find = fv.filter or "", root = fv.root or ""}
	end,
	render = function(p, st, ctx)
		-- the document: the IDE's own choice, else the session's focused file tab
		local cur
		for _, d in ipairs(p.docs) do
			if (st.tab ~= 0 and d.tab == st.tab) or (st.tab == 0 and st.doc == 0 and d.tab == p.active) then cur = d end
		end
		if cur == nil and st.doc ~= 0 then
			for _, o in ipairs(p.open) do if o.id == st.doc then cur = {doc = o.id, tab = 0, name = o.name, title = o.name, dirty = o.dirty, kind = "editor"} end end
		end
		return ui.column{key = "ide", grow = 1, role = "region",
			checkout(p, st), ui.separator{key = "bar_line"},
			ui.row{key = "panes", grow = 1, explorer(p, st, cur and cur.doc or 0), ui.separator{key = "pane_line"}, editor(cur, st)},
		}
	end,
	compact = function(p, st, ctx)
		local rows = {}
		for _, d in ipairs(p.docs) do
			rows[#rows + 1] = ui.button{key = "file:" .. d.tab, label = (d.dirty and "● " or "") .. (d.name ~= "" and d.name or d.title),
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
		open = function(st, a) st.doc, st.tab = a.doc or 0, a.tab or 0 end,
		source = function(st) st.source = not st.source end,
		outline = function(st) st.outline = not st.outline end,
		-- New file / New folder (again, or Cancel: closed); a file's right-click: Rename
		op = function(st, a)
			if a.op == "" or st.op == a.op then st.op = "" else st.op, st.name, st.from = a.op, "", "" end
		end,
		rename = function(st, a) st.op, st.from, st.name = "rename", a.path or "", a.rel or "" end,
		name = function(st, a) st.name = a.value or "" end,
	},
}
