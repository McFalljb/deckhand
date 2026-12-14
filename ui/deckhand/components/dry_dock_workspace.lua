-- deckhand.dry_dock_workspace: when the selected project is a Dry Dock, its header and the
-- Resources · IDE · Jobs · Tools views above the work area (workspace.work). Resources lists each
-- mounted folder with its method and, for Worktree and Symlink, a live-write badge and the core's
-- warning; Remove and Add go to the core (dry_dock_remove_resource asks before deleting a dock's
-- own clone or copy; a symlink's target is never touched). IDE, Jobs and Tools are the ordinary
-- ones for the dock's folder: nothing here manages a dock's end (no release, park or merge).
-- Reads deck.view.workspaces only; another project: nothing is shown.
local METHOD_LABEL = {clone = "Clone", worktree = "Worktree", copy = "Copy", symlink = "Symlink"}
local VIEWS = {{id = "resources", label = "Resources"}, {id = "ide", label = "IDE"}, {id = "jobs", label = "Jobs"}, {id = "tools", label = "Tools"}}

local function trim(s) return ((s or ""):gsub("^%s+", ""):gsub("%s+$", "")) end

local function resource_row(d, r, compact)
	return ui.column{key = "res:" .. r.alias, gap = 2, role = "listitem",
		ui.row{key = "line", gap = 6, align = "center",
			ui.text{key = "alias", r.alias, weight = "medium"},
			ui.badge{key = "method", METHOD_LABEL[r.method] or r.method, tone = "secondary"},
			r.live_write and ui.badge{key = "live", "Live writes", tone = "waiting"} or false,
			(not compact and r.source ~= nil) and ui.text{key = "source", r.source, tone = "muted", lines = 1, grow = 1} or ui.spacer{key = "gap", grow = 1},
			ui.button{key = "remove", label = r.method == "symlink" and "Unlink" or "Remove",
				on_press = deck.act("dry_dock_remove_resource", {dock_id = d.id, alias = r.alias})},
		},
		r.live_write and ui.text{key = "warning", r.live_write_warning, tone = "waiting", role = "alert", wrap = true} or false,
	}
end

local function add_form(d, st)
	local picks = {}
	for _, m in ipairs({"clone", "worktree", "copy", "symlink"}) do
		picks[#picks + 1] = ui.button{key = "method:" .. m, label = METHOD_LABEL[m], selected = st.method == m, on_press = ui.intent("method", {method = m})}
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
	return ui.column{key = "add", gap = 4,
		ui.row{key = "fields", gap = 6,
			ui.field{key = "alias", value = st.alias, placeholder = "alias", w = 120, on_change = ui.intent("alias")},
			ui.field{key = "source", value = st.source, placeholder = "/path/to/folder", grow = 1, on_change = ui.intent("source")},
			git and ui.field{key = "branch", value = st.branch, placeholder = "branch (optional)", w = 140, on_change = ui.intent("branch")} or false,
		},
		ui.row{key = "methods", gap = 4, role = "toolbar", table.unpack(picks)},
		taken and ui.text{key = "duplicate", "Duplicate alias: this dock already has " .. trim(st.alias), tone = "error", role = "alert"} or false,
		(st.method == "worktree" or st.method == "symlink") and ui.text{key = "live_warning", "Live: writes here change the original folder or the shared Git repository.", tone = "waiting", role = "alert"} or false,
		ui.button{key = "add_button", label = "Add", disabled = not ok,
			on_press = ok and deck.act("dry_dock_add_resource", args) or nil},
	}
end

local function body(d, st, compact)
	if st.view == "ide" then
		return ui.text{key = "ide", "The IDE opens this dock's folder like any project: files, editor and changes.", tone = "muted", wrap = true}
	elseif st.view == "jobs" then
		return ui.text{key = "jobs", "Jobs for this dock run in its folder, as for any project.", tone = "muted", wrap = true}
	elseif st.view == "tools" then
		return ui.text{key = "tools", "This dock has its own tool choices: a source project's are not imported, and a change here does not touch it.", tone = "muted", wrap = true}
	end
	-- children in one list: table.unpack only spreads as the last argument
	local kids = {key = "resources", gap = 6, role = "list"}
	for _, r in ipairs(d.resources or {}) do kids[#kids + 1] = resource_row(d, r, compact) end
	kids[#kids + 1] = ui.separator{key = "sep"}
	kids[#kids + 1] = add_form(d, st)
	return ui.column(kids)
end

local function view(p, st, compact)
	local d
	for _, x in ipairs(p.docks) do
		if (x.project or 0) ~= 0 and x.project == p.selected then d = x end
	end
	if d == nil then return ui.row{key = "dry_dock", hidden = true} end
	local live = 0
	for _, r in ipairs(d.resources or {}) do if r.live_write then live = live + 1 end end
	local tabs = {}
	for _, v in ipairs(VIEWS) do
		tabs[#tabs + 1] = ui.tab{key = "view:" .. v.id, label = v.label, active = st.view == v.id, on_press = ui.intent("view", {view = v.id})}
	end
	return ui.column{key = "dry_dock", gap = 6, pad = compact and 6 or {8, 12}, bg = "bg_panel", border = "line", role = "region",
		ui.row{key = "header", gap = 6, align = "center",
			ui.badge{key = "kind", "Dry Dock", tone = "accent"},
			ui.text{key = "name", d.name, weight = "semibold", role = "heading"},
			ui.text{key = "count", #(d.resources or {}) .. " folders", tone = "muted"},
			live > 0 and ui.badge{key = "live", live .. " live", tone = "waiting"} or false,
		},
		ui.tabs{key = "views", table.unpack(tabs)},
		body(d, st, compact),
	}
end

return ui.component{
	id = "deckhand.dry_dock_workspace",
	slot = "workspace.work",
	state = {schema = 1, defaults = {view = "resources", alias = "", source = "", method = "clone", branch = ""}, persist = {"view"}},
	select = function(v)
		local ws = v.workspaces or {}
		return {docks = ws.docks or {}, selected = ws.selected or 0}
	end,
	render = function(p, st, ctx) return view(p, st, false) end,
	compact = function(p, st, ctx) return view(p, st, true) end,
	intents = {
		view = function(st, a) if a.view == "resources" or a.view == "ide" or a.view == "jobs" or a.view == "tools" then st.view = a.view end end,
		alias = function(st, a) st.alias = a.value or "" end,
		source = function(st, a) st.source = a.value or "" end,
		branch = function(st, a) st.branch = a.value or "" end,
		method = function(st, a) st.method = a.method end,
	},
}
