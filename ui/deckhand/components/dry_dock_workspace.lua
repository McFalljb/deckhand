-- A dock is a normal project: route IDE, Jobs and Tools to the real work modes.
local METHOD_LABEL = {clone = "Clone", worktree = "Worktree", copy = "Copy", symlink = "Symlink"}
local VIEWS = {{id = "resources", label = "Resources"}, {id = "ide", label = "IDE"}, {id = "jobs", label = "Jobs"}, {id = "tools", label = "Tools"}}

local function trim(s) return ((s or ""):gsub("^%s+", ""):gsub("%s+$", "")) end

local function resource_row(d, r, compact, web)
	return ui.column{key = "resource:" .. r.alias, gap = 5, pad = {8, 10}, bg = "pop", border = "line", radius = "radius.md", role = "listitem",
		ui.row{key = "line", gap = 6, wrap = true, align = "center",
			ui.icon{key = "folder", name = "folder", fg = (ui.tokens.dock_accent or "green")},
			ui.text{key = "alias", r.alias, weight = "semibold", wrap = true},
			ui.badge{key = "method", METHOD_LABEL[r.method] or r.method, tone = "secondary"},
			r.live_write and ui.badge{key = "live", "Live writes", tone = "waiting"} or ui.badge{key = "isolated", "Isolated", tone = "done"},
			ui.spacer{key = "gap", grow = 1},
			ui.button{key = "remove", h = 27, pad = {0, 8}, label = r.method == "symlink" and "Unlink" or "Remove", tone = "secondary",
				disabled = web, on_press = not web and deck.act("dry_dock_remove_resource", {dock_id = d.id, alias = r.alias}) or nil},
		},
		(r.branch or "") ~= "" and ui.text{key = "branch", "Branch · " .. r.branch, tone = "secondary", wrap = true} or false,
		(not compact and (r.source or "") ~= "") and ui.text{key = "source", r.source, tone = "muted", wrap = true} or false,
		r.live_write and ui.text{key = "warning", r.live_write_warning, tone = "waiting", role = "alert", wrap = true} or false,
	}
end

local function add_form(d, st)
	local picks = {}
	for _, m in ipairs({"clone", "worktree", "copy", "symlink"}) do
		picks[#picks + 1] = ui.button{key = "method:" .. m, h = 27, pad = {0, 8}, label = METHOD_LABEL[m], selected = st.method == m, bg = st.method == m and (ui.tokens.dock_sel or "sel") or nil, fg = st.method == m and (ui.tokens.dock_accent or "green") or "muted", on_press = ui.intent("method", {method = m})}
	end
	local taken = false
	for _, r in ipairs(d.resources or {}) do
		if r.alias:lower() == trim(st.alias):lower() then taken = true end
	end
	local ok = trim(st.alias) ~= "" and trim(st.source) ~= "" and not taken
	local git = st.method == "clone" or st.method == "worktree"
	local args = {dock_id = d.id, alias = trim(st.alias), method = st.method, source_path = trim(st.source)}
	-- a worktree with no branch is detached: its commits are kept only on a branch (the core
	-- refuses to remove one whose commits no branch holds)
	if git and trim(st.branch) ~= "" then args.branch = trim(st.branch) end
	return ui.column{key = "add", gap = 7, pad = 10, bg = "pop", border = "line", radius = "radius.md",
		ui.text{key = "title", "Add a folder", weight = "semibold"},
		ui.row{key = "fields", gap = 6, wrap = true,
			ui.field{key = "alias", bg = "bg_field", value = st.alias, placeholder = "Alias", w = 112, on_change = ui.intent("alias")},
			ui.field{key = "source", bg = "bg_field", value = st.source, placeholder = "/path/to/folder", grow = 1, on_change = ui.intent("source")},
			git and ui.field{key = "branch", bg = "bg_field", value = st.branch, placeholder = "Branch (optional)", w = 140, on_change = ui.intent("branch")} or false,
		},
		ui.row{key = "methods", gap = 4, wrap = true, role = "toolbar", table.unpack(picks)},
		taken and ui.text{key = "duplicate", "Duplicate alias: this dock already has " .. trim(st.alias), tone = "error", role = "alert", wrap = true} or false,
		(st.method == "worktree" or st.method == "symlink") and ui.text{key = "live_warning", "Live: writes here change the original folder or the shared Git repository.", tone = "waiting", role = "alert", wrap = true} or false,
		ui.row{key = "actions", justify = "end", wrap = true,
			ui.button{key = "add_button", h = 27, pad = {0, 8}, label = "Add", bg = (ui.tokens.dock_sel or "sel"), fg = (ui.tokens.dock_accent or "green"), icon = "plus", disabled = not ok,
				on_press = ok and deck.act("dry_dock_add_resource", args) or nil},
		},
	}
end

local function resources(d, st, compact, host)
	local kids = {key = "resources", gap = 6, role = "list"}
	for _, r in ipairs(d.resources or {}) do kids[#kids + 1] = resource_row(d, r, compact, host ~= nil) end
	if host then
		kids[#kids + 1] = ui.text{key = "host", "Add or remove folders at your Mac · " .. host, tone = "secondary", wrap = true}
		kids[#kids + 1] = ui.button{key = "add_button", label = "Add a folder", disabled = true}
	else kids[#kids + 1] = add_form(d, st) end
	return ui.scroll{key = "content", max_h = compact and 210 or 240, ui.column(kids)}
end

local function view(p, st, compact)
	local d = p.dock
	if d == nil then return ui.row{key = "dry_dock", hidden = true} end
	local expanded = st.view == "resources" and st.dock == d.id
	local pills, tabs, other = {}, {}, {}
	for _, r in ipairs(d.resources or {}) do
		pills[#pills + 1] = ui.badge{key = "res:" .. r.alias, r.alias .. "/ · " .. (METHOD_LABEL[r.method] or r.method),
			bg = (ui.tokens.dock_sel or "sel"), fg = r.live_write and "warm" or (ui.tokens.dock_accent or "green")}
	end
	for _, v in ipairs(VIEWS) do
		local resource = v.id == "resources"
		local mode = v.id == "ide" and "files" or v.id
		local active = resource and expanded or mode == p.mode
		tabs[#tabs + 1] = ui.tab{key = "view:" .. v.id, h = 26, pad = {0, 7}, label = v.label, selected = active,
			fg = active and (ui.tokens.dock_accent or "green") or "muted",
			on_press = resource and ui.intent("resources", {dock = d.id}) or deck.act("set_left_tab", {tab = mode, keep_layout = true})}
	end
	for _, x in ipairs(p.docks) do
		if x.id ~= d.id then
			local act = (x.project or 0) > 0 and deck.act("select_project", {project_id = x.project}) or
				p.add_dock and deck.act("add_project", {folder_id = x.id}) or
				((x.root or "") ~= "" and deck.act("add_project", {cwd = x.root}) or nil)
			other[#other + 1] = ui.button{key = "dock:" .. x.id, label = x.name .. " →", fg = (ui.tokens.dock_accent or "green"), disabled = not act, on_press = act}
		end
	end
	return ui.column{key = "dry_dock", gap = 3, pad = {5, 10}, bg = (ui.tokens.dock_bg or "rail"), border = (ui.tokens.dock_line or "line"), role = "region",
		ui.row{key = "header", gap = 6, align = "center", wrap = true,
			ui.icon{key = "kind", name = "anchor", fg = (ui.tokens.dock_accent or "green")},
			ui.text{key = "name", d.name, weight = "semibold", role = "heading", wrap = true, fg = (ui.tokens.dock_accent or "green")},
			ui.scroll{key = "mounts", axis = "x", grow = 1, ui.row{key = "pills", gap = 4, table.unpack(pills)}},
			ui.button{key = "session", h = 26, label = "New session", icon = "file_shell", on_press = deck.act("set_focus", {widget = "picker"})},
			ui.button{key = "new", h = 26, label = "New Dry Dock", icon = "plus", bg = (ui.tokens.dock_sel or "sel"), fg = (ui.tokens.dock_accent or "green"), on_press = deck.act("set_focus", {widget = "dry_dock"})}},
		ui.row{key = "modes", gap = 5, align = "center", wrap = true,
			ui.row{key = "views", gap = 3, role = "toolbar", wrap = true, table.unpack(tabs)},
			#other > 0 and ui.text{key = "other", "Other Dry Docks", tone = "muted"} or false,
			#other > 0 and ui.scroll{key = "switcher", axis = "x", grow = 1, ui.row{key = "list", gap = 3, table.unpack(other)}} or false},
		expanded and resources(d, st, compact, p.host) or false,
	}
end

return ui.component{
	id = "deckhand.dry_dock_workspace",
	slot = "workspace.work",
	state = {schema = 1, defaults = {view = "", alias = "", source = "", method = "clone", branch = ""}},
	select = function(v)
		local ws = v.workspaces or {}
		local selected = ws.selected or 0
		for _, d in ipairs(ws.docks or {}) do if selected > 0 and d.project == selected then
			return {docks = ws.docks, dock = d, add_dock = ((v.status or {}).allowed or {}).add_project == true, mode = (v.status or {}).left_tab,
				host = (v.client or {}).platform == "web" and ((ws.host or "") ~= "" and ws.host or "Deckhand host") or nil}
		end end
		return {}
	end,
	render = function(p, st, ctx) return view(p, st, false) end,
	compact = function(p, st, ctx) return view(p, st, true) end,
	intents = {
		resources = function(st, a)
			if st.dock ~= a.dock then st.alias, st.source, st.branch, st.method = "", "", "", "clone" end
			st.view, st.dock = st.dock == a.dock and st.view == "resources" and "" or "resources", a.dock
		end,
		alias = function(st, a) st.alias = a.value or "" end,
		source = function(st, a) st.source = a.value or "" end,
		branch = function(st, a) st.branch = a.value or "" end,
		method = function(st, a) st.method = a.method end,
	},
}
