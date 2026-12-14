-- deckhand.dry_dock_reopen: the navigator's compact, searchable list of Dry Docks and saved
-- recipes (workspace.navigator, below the sessions). A dock reopens as the ordinary project it is
-- (select_project; one never opened as a project yet: add_project on its folder, this Mac's
-- window only); a recipe makes a new dock (dry_dock_create). New Dry Dock places
-- deckhand.dry_dock_create. Reads deck.view.workspaces only. Compact (a phone): one button that
-- opens the same list.
local function matches(q, ...)
	q = (q or ""):lower()
	local hay = table.concat({...}, "\n"):lower()
	for w in q:gmatch("%S+") do
		if not hay:find(w, 1, true) then return false end
	end
	return true
end

local function live_count(list)
	local n = 0
	for _, r in ipairs(list or {}) do if r.live_write then n = n + 1 end end
	return n
end

local function aliases(list)
	local out = {}
	for _, r in ipairs(list or {}) do out[#out + 1] = r.alias .. " " .. r.method end
	return table.concat(out, " ")
end

local function open_action(d)
	if (d.project or 0) ~= 0 then return deck.act("select_project", {project_id = d.project}) end
	if d.root ~= nil and d.root ~= "" then return deck.act("add_project", {cwd = d.root}) end
	return nil
end

local function items(p, st)
	local rows = {}
	for _, d in ipairs(p.docks) do
		if matches(st.query, d.name, d.id, aliases(d.resources)) then
			local live = live_count(d.resources)
			local act = open_action(d)
			rows[#rows + 1] = ui.tree_item{key = "dock:" .. d.id, label = d.name,
				desc = #(d.resources or {}) .. " folders" .. (live > 0 and (" · " .. live .. " live") or ""),
				selected = (d.project or 0) ~= 0 and d.project == p.selected,
				disabled = act == nil, on_press = act}
		end
	end
	for _, r in ipairs(p.recipes) do
		if matches(st.query, r.name, r.id, r.description, aliases(r.resources)) then
			rows[#rows + 1] = ui.tree_item{key = "recipe:" .. r.id, label = "Recipe: " .. r.name,
				desc = r.description, on_press = deck.act("dry_dock_create", {recipe_id = r.id, open = true})}
		end
	end
	return rows
end

local function list(p, st, compact)
	local rows = items(p, st)
	return ui.column{key = "dry_docks", gap = 4, pad = compact and 6 or {8, 6},
		ui.row{key = "header", align = "center", gap = 6,
			ui.text{key = "title", "Dry Docks", weight = "semibold", fg = "muted"},
			ui.spacer{key = "gap", grow = 1},
			ui.button{key = "new", label = st.creating and "Cancel" or "New Dry Dock", on_press = ui.intent("new")},
			compact and ui.button{key = "close", label = "Close", on_press = ui.intent("toggle")} or false,
		},
		ui.field{key = "query", value = st.query, placeholder = "Search docks and recipes", on_change = ui.intent("query")},
		#rows > 0 and ui.tree{key = "items", label = "Dry Docks and recipes", table.unpack(rows)}
			or ui.text{key = "empty", (#p.docks + #p.recipes) > 0 and "Nothing matches" or "No Dry Docks yet", tone = "muted"},
		st.creating and ui.use("deckhand.dry_dock_create", {key = "create"}) or false,
	}
end

return ui.component{
	id = "deckhand.dry_dock_reopen",
	slot = "workspace.navigator",
	order = 1, -- pinned below the session scroll
	state = {schema = 1, defaults = {query = "", creating = false, open = false}, persist = {"query"}},
	select = function(v)
		local ws = v.workspaces or {}
		return {docks = ws.docks or {}, recipes = ws.dock_recipes or {}, selected = ws.selected or 0}
	end,
	render = function(p, st, ctx)
		return ui.column{key = "docks",
			ui.separator{key = "footer_line"},
			ui.row{key = "bar", pad = {6, 8, 0, 8},
				ui.button{key = "open_docks", label = "Dry Docks", icon = "branch", desc = tostring(#p.docks), w = "grow", h = 29,
					on_press = ui.intent("toggle")},
			},
			st.open and ui.dialog{key = "dialog", w = 560, modal = true, on_toggle = ui.intent("toggle"),
				list(p, st, false), ui.button{key = "close", label = "Close", on_press = ui.intent("toggle")}} or false,
		}
	end,
	compact = function(p, st, ctx)
		if not st.open then
			return ui.row{key = "dry_docks", pad = 6,
				ui.button{key = "toggle", label = "Dry Docks · " .. #p.docks, on_press = ui.intent("toggle")},
			}
		end
		return list(p, st, true)
	end,
	intents = {
		query = function(st, a) st.query = a.value or "" end,
		new = function(st) st.creating = not st.creating end,
		toggle = function(st) st.open = not st.open end,
	},
}
