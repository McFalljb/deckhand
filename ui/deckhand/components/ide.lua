-- deckhand.ide: the Project IDE (W09 D05; deckhand.work's IDE mode). Its own working set,
-- independent of the last focused session: the Explorer (the open documents and the current
-- session's file tabs, filtered), Preview versus Pinned tabs (Keep makes a preview a tab of its
-- own), the document as the core-owned editor (ui.surface{kind = "editor", view = "doc:<id>"}:
-- one buffer per file identity, never a second writable copy; a Markdown file as its preview
-- or its source), Outline (the editor's own, go to symbol), Project Find (the Files tree's filter:
-- set_files_filter, shown by set_left_tab), Changes (the checkout's diff: changes_open) and the
-- checkouts (the Files tab's checkout switcher: set_left_tab). Never a query whose reply Lua
-- would not see (find_files, list_worktrees).
-- Paths never reach Lua: files are named by their last part, the core resolves them.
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
	return ui.column{key = "explorer", gap = 4, w = 240,
		ui.text{key = "title", "Explorer", weight = "semibold", fg = "muted"},
		ui.field{key = "filter", value = st.filter, placeholder = "Filter files", on_change = ui.intent("filter")},
		#rows > 0 and ui.tree{key = "files", label = "Open files", table.unpack(rows)} or ui.text{key = "empty", "No open files", tone = "muted"},
		ui.text{key = "find_title", "Find in project", weight = "semibold", fg = "muted"},
		ui.field{key = "find", value = st.find, placeholder = "Search the project", on_change = ui.intent("find"),
			on_submit = st.find ~= "" and deck.act("set_files_filter", {text = st.find}) or nil},
		ui.button{key = "show_files", label = "Show in Files", on_press = deck.act("set_left_tab", {tab = "files"})},
	}
end

local function checkout(p, st)
	local kids = {ui.text{key = "label", p.checkouts[1] and ("Checkout · " .. p.checkouts[1]) or "Checkout · the project's folder", tone = "secondary"},
		ui.spacer{key = "gap", grow = 1},
		ui.button{key = "worktrees", label = "Worktrees", desc = "The Files tab's checkouts", on_press = deck.act("set_left_tab", {tab = "files"})},
		ui.button{key = "changes", label = "Changes", disabled = p.session == 0, on_press = p.session ~= 0 and deck.act("changes_open", {session = p.session}) or nil},
	}
	return ui.row{key = "checkout", gap = 6, align = "center", table.unpack(kids)}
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
		ui.row{key = "doc_bar", gap = 6, align = "center", table.unpack(bar)},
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
	state = {schema = 1, defaults = {filter = "", find = "", doc = 0, tab = 0, source = false, outline = false}},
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
			active = st.active_tab or 0}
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
		return ui.column{key = "ide", grow = 1, gap = 6, role = "region",
			checkout(p, st),
			ui.row{key = "panes", grow = 1, gap = 8, explorer(p, st, cur and cur.doc or 0), editor(cur, st)},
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
	},
}
