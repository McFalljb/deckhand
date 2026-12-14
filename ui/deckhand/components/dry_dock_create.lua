-- deckhand.dry_dock_create: New → Create Dry Dock (core/dry_dock.odin). A name, a list of
-- resources (alias, source folder, method: Clone, Worktree, Copy or Symlink, optional branch), a
-- recipe loader and saver. Worktree and Symlink are live: a badge on the row and one callout say
-- that writes there reach the original. A duplicate alias (any case or spacing) is marked on its
-- row and Create stays off; the core refuses it again before writing anything. Placed by
-- deckhand.dry_dock_reopen (ui.use); reads deck.view.workspaces only.
local METHODS = {
	{id = "clone", label = "Clone"},
	{id = "worktree", label = "Worktree"},
	{id = "copy", label = "Copy"},
	{id = "symlink", label = "Symlink"},
}
local LIVE = {worktree = true, symlink = true}
local LIVE_NOTE = "Worktree and Symlink are live: writes there change the original folder or the shared Git repository. Clone and Copy are separate copies."

local function trim(s) return ((s or ""):gsub("^%s+", ""):gsub("%s+$", "")) end

-- what is wrong with each row ("" = nothing), and whether the whole form may be sent
local function check(st)
	local errs, seen, ok = {}, {}, trim(st.name) ~= "" and #st.rows > 0
	for i, r in ipairs(st.rows) do
		local a = trim(r.alias)
		local key = a:lower()
		local e = ""
		if a == "" then e = "Needs an alias"
		elseif a:find("[^%w%._%-]") or a:find("%.%.") or a:sub(1, 1) == "." or a:sub(1, 1) == "-" then e = "Letters, digits, . - _ only"
		elseif seen[key] then e = "Duplicate alias (same as row " .. seen[key] .. ")"
		elseif trim(r.source) == "" then e = "Needs a source folder"
		end
		if seen[key] == nil and a ~= "" then seen[key] = i end
		errs[i] = e
		if e ~= "" then ok = false end
	end
	return errs, ok
end

local function resources(st)
	local out = {}
	for _, r in ipairs(st.rows) do
		local x = {alias = trim(r.alias), method = r.method, source_path = trim(r.source)}
		if trim(r.branch) ~= "" then x.branch = trim(r.branch) end
		out[#out + 1] = x
	end
	return out
end

local function row_view(i, r, err)
	local picks = {}
	for _, m in ipairs(METHODS) do
		picks[#picks + 1] = ui.button{key = "method:" .. m.id, label = m.label, selected = r.method == m.id,
			on_press = ui.intent("method", {row = i, method = m.id})}
	end
	return ui.column{key = "row:" .. i, gap = 4, pad = {4, 0}, role = "group",
		ui.row{key = "fields", gap = 6, align = "center",
			ui.field{key = "alias", value = r.alias, placeholder = "alias", w = 120, on_change = ui.intent("alias", {row = i})},
			ui.field{key = "source", value = r.source, placeholder = "/path/to/folder", grow = 1, on_change = ui.intent("source", {row = i})},
			(r.method == "clone" or r.method == "worktree") and ui.field{key = "branch", value = r.branch, placeholder = "branch (optional)", w = 140, on_change = ui.intent("branch", {row = i})} or false,
			ui.button{key = "remove", label = "Remove", on_press = ui.intent("remove_row", {row = i})},
		},
		ui.row{key = "methods", gap = 4, align = "center", role = "toolbar",
			table.unpack(picks),
		},
		ui.row{key = "marks", gap = 6, align = "center",
			LIVE[r.method] and ui.badge{key = "live", "Live writes", tone = "waiting"} or ui.badge{key = "isolated", "Isolated", tone = "muted"},
			err ~= "" and ui.text{key = "error", err, tone = "error", role = "alert"} or false,
		},
	}
end

local function form(p, st, compact)
	local errs, ok = check(st)
	local rows, live = {}, false
	for i, r in ipairs(st.rows) do
		rows[#rows + 1] = row_view(i, r, errs[i])
		if LIVE[r.method] then live = true end
	end
	local recipes = {}
	for _, r in ipairs(p.recipes) do
		recipes[#recipes + 1] = ui.menu_item{key = "recipe:" .. r.id, label = r.name,
			on_press = ui.intent("load_recipe", {name = r.name, resources = r.resources})}
	end
	return ui.column{key = "dry_dock_create", role = "group", label = "Create Dry Dock", pad = compact and 8 or 12, gap = 8,
		ui.field{key = "name", value = st.name, placeholder = "Dry Dock name", on_change = ui.intent("name")},
		#recipes > 0 and ui.menu{key = "recipes", label = "Start from a recipe", table.unpack(recipes)} or false,
		ui.column{key = "rows", gap = 6, table.unpack(rows)},
		ui.button{key = "add_row", label = "Add folder", on_press = ui.intent("add_row")},
		live and ui.text{key = "live_warning", LIVE_NOTE, tone = "waiting", role = "alert", wrap = true} or false,
		ui.row{key = "actions", gap = 6, justify = "end",
			ui.button{key = "save_recipe", label = "Save as recipe", disabled = not ok,
				on_press = ok and deck.act("dry_dock_recipe_save", {name = trim(st.name), resources = resources(st)}) or nil},
			ui.button{key = "create", label = "Create", tone = "accent", disabled = not ok,
				on_press = ok and deck.act("dry_dock_create", {name = trim(st.name), resources = resources(st), open = true}) or nil},
		},
	}
end

local function row_index(st, a)
	local i = math.tointeger(a.row)
	if i and st.rows[i] then return i end
end

return ui.component{
	id = "deckhand.dry_dock_create",
	state = {schema = 1, defaults = {name = "", rows = {{alias = "", source = "", method = "clone", branch = ""}}}},
	select = function(v)
		local ws = v.workspaces or {}
		return {recipes = ws.dock_recipes or {}}
	end,
	render = function(p, st, ctx) return form(p, st, false) end,
	compact = function(p, st, ctx) return form(p, st, true) end,
	intents = {
		name = function(st, a) st.name = a.value or "" end,
		alias = function(st, a) local i = row_index(st, a); if i then st.rows[i].alias = a.value or "" end end,
		source = function(st, a) local i = row_index(st, a); if i then st.rows[i].source = a.value or "" end end,
		branch = function(st, a) local i = row_index(st, a); if i then st.rows[i].branch = a.value or "" end end,
		method = function(st, a)
			local i = row_index(st, a)
			if i and (a.method == "clone" or a.method == "worktree" or a.method == "copy" or a.method == "symlink") then
				st.rows[i].method = a.method
				if not (a.method == "clone" or a.method == "worktree") then st.rows[i].branch = "" end
			end
		end,
		add_row = function(st) st.rows[#st.rows + 1] = {alias = "", source = "", method = "clone", branch = ""} end,
		remove_row = function(st, a) local i = row_index(st, a); if i then table.remove(st.rows, i) end end,
		load_recipe = function(st, a)
			st.name = a.name or ""
			st.rows = {}
			for _, r in ipairs(a.resources or {}) do
				st.rows[#st.rows + 1] = {alias = r.alias or "", source = r.source or "", method = r.method or "clone", branch = r.branch or ""}
			end
		end,
	},
}
