-- The root's dry_dock overlay starts at Setup. The navigator's dialog starts in
-- the Yard, where saved recipes prefill the same form. Neither needs a nested dialog.
local METHODS = {clone = "Clone", worktree = "Worktree", copy = "Copy", symlink = "Symlink"}
local COLOR = {clone = "hi", worktree = "purple", copy = "green", symlink = "warm"}
local function trim(s) return ((s or ""):gsub("^%s+", ""):gsub("%s+$", "")) end
local function git(method) return method == "clone" or method == "worktree" end

local function matches(q, text)
	local hay = text:lower()
	for w in q:lower():gmatch("%S+") do if not hay:find(w, 1, true) then return false end end
	return true
end

local function yard(p, st, compact)
	local cards = {}
	for _, d in ipairs(st.templates and p.recipes or p.docks) do
		local aliases, terms = {}, {d.name, d.id, d.description or ""}
		for _, r in ipairs(d.resources or {}) do
			aliases[#aliases + 1] = r.alias
			terms[#terms + 1] = r.alias .. " " .. r.method .. " " .. (r.source or "")
		end
		local agent = p.harness[d.project] or ""
		if matches(st.query, agent .. " " .. table.concat(terms, " ")) then
			local active = (d.project or 0) > 0 and d.project == p.selected
			local key, action = "dock:" .. d.id
			if st.templates then
				key = "recipe:" .. d.id
				if not p.web then action = ui.intent("new", {id = d.id, name = d.name, resources = d.resources}) end
			elseif (d.project or 0) > 0 then action = deck.act("select_project", {project_id = d.project})
			elseif (d.root or "") ~= "" then action = deck.act("add_project", {cwd = d.root}) end
			local sub = st.templates and d.description or agent
			cards[#cards + 1] = ui.row{key = "card:" .. key, pad = 12, gap = 10, align = "center", radius = "radius.md",
				bg = active and (ui.tokens.dock_bg or "rail") or "rail", border = active and (ui.tokens.dock_line or "line") or "line",
				ui.icon{key = "icon", name = "folder", fg = (ui.tokens.dock_accent or "green")},
				ui.column{key = "summary", grow = 1, gap = 5,
					ui.text{key = "name", d.name, weight = "semibold", wrap = true},
					ui.text{key = "folders", ((sub or "") ~= "" and sub .. " · " or "") .. table.concat(aliases, " / "), tone = "secondary", wrap = true}},
				ui.button{key = key, label = st.templates and "Use recipe →" or "Open →", selected = active, border = (ui.tokens.dock_line or "line"), disabled = not action, on_press = action}}
		end
	end
	return ui.column{key = "dry_docks", gap = 12,
		ui.column{key = "banner", gap = 8, pad = compact and 12 or 18, bg = (ui.tokens.dock_bg or "rail"), border = (ui.tokens.dock_line or "line"), radius = "radius.lg",
			ui.text{key = "eyebrow", "DRY DOCK", fg = (ui.tokens.dock_accent or "green"), weight = "medium"},
			ui.text{key = "headline", "One session, multiple folders.", weight = "bold", role = "heading", wrap = true},
			ui.text{key = "summary", "Choose projects or folders and how they connect.", fg = "muted", wrap = true},
			ui.row{key = "actions", gap = 8, wrap = true,
				ui.button{key = "new", label = "Create Dry Dock", icon = "plus", h = 30, pad = {0, 10}, bg = (ui.tokens.dock_accent or "green"), fg = "text_on_accent", disabled = p.web, on_press = ui.intent("new")},
				ui.button{key = "recipes", label = st.templates and "Docks" or "Templates / Recipes", bg = (ui.tokens.dock_sel or "sel"), fg = (ui.tokens.dock_accent or "green"), on_press = ui.intent("recipes")}}},
		ui.field{key = "query", value = st.query, bg = "bg_field", placeholder = "Find a dock, folder or agent", on_change = ui.intent("query")},
		#cards > 0 and ui.scroll{key = "items", max_h = compact and 290 or 370, ui.column{key = "cards", gap = 7, table.unpack(cards)}}
			or ui.text{key = "empty", st.query ~= "" and "Nothing matches" or (st.templates and "No recipes yet" or "No Dry Docks yet"), tone = "muted"}}
end

local function check(st)
	local errors, seen, links, worktrees = {}, {}, 0, 0
	local name, hint = trim(st.name), ""
	if name == "" or #name > 120 or name:find("[<>/\\]") then hint = "Enter a dock name without slashes or angle brackets."
	elseif #st.rows == 0 then hint = "Choose at least one folder." end
	for i, r in ipairs(st.rows) do
		local a = trim(r.alias)
		local key = a:lower()
		if a == "" or #a > 64 or a:find("[^%w%._%-]") or a:find("%.%.") or a:find("^[%.%-]") then errors[i] = "Use a simple alias: letters, digits, . - _"
		elseif seen[key] then errors[i] = "Duplicate alias (same as row " .. seen[key] .. ")"
		elseif trim(r.source):sub(1, 1) ~= "/" then errors[i] = "Choose an absolute source path" end
		if errors[i] and hint == "" then hint = errors[i] end
		seen[key] = seen[key] or i
		if r.method == "symlink" then links = links + 1 end
		if r.method == "worktree" then worktrees = worktrees + 1 end
	end
	return hint, errors, links, worktrees
end

local function resources(st)
	local out = {}
	for _, r in ipairs(st.rows) do
		local x = {alias = trim(r.alias), method = r.method, source_path = trim(r.source)}
		if git(r.method) and trim(r.branch) ~= "" then x.branch = trim(r.branch) end
		out[#out + 1] = x
	end
	return out
end

local function sources(p, st, compact)
	local projects, folders = {}, st.folders
	local full = #st.rows >= 32
	for _, pr in ipairs(p.projects) do
		local path = pr.cwd or ""
		local name = (pr.name or "") ~= "" and pr.name or pr.label
		if (pr.machine or 0) == 0 and path ~= "" and matches(st.search, name .. " " .. path) then
			projects[#projects + 1] = ui.row{key = "project:" .. pr.id, gap = 6, pad = {7, 4}, align = "center",
				ui.icon{key = "branch", name = "branch", fg = "muted"},
				ui.column{key = "info", grow = 1, gap = 4,
					ui.row{key = "title", gap = 5, align = "center", wrap = true,
						ui.text{key = "label", name, weight = "semibold", wrap = true},
						p.open[pr.id] and ui.badge{key = "open", "Open", fg = "muted", border = "line"} or false},
					ui.text{key = "path", path, fg = "muted", wrap = true}},
				ui.button{key = "add_project", label = "+", fg = (ui.tokens.dock_accent or "green"), disabled = full or pr.missing,
					on_press = ui.intent("add_row", {source = path, alias = name:gsub("[^%w%-_%.]", "-"), method = pr.repo == false and "copy" or "clone"})}}
		end
	end
	return ui.column{key = "sources", gap = 10, grow = not compact and 2 or nil, pad = 12, bg = "rail", radius = "radius.md",
		ui.row{key = "modes", pad = 3, bg = "bg_field", border = "line", radius = "radius.md",
			ui.button{key = "projects", grow = 1, label = "Projects", selected = not folders, bg = not folders and (ui.tokens.dock_sel or "sel") or nil, fg = (ui.tokens.dock_accent or "green"), on_press = ui.intent("folders", {on = false})},
			ui.button{key = "folders", grow = 1, label = "Folders", selected = folders, bg = folders and (ui.tokens.dock_sel or "sel") or nil, fg = (ui.tokens.dock_accent or "green"), on_press = ui.intent("folders", {on = true})}},
		folders and ui.column{key = "custom", gap = 7,
			ui.field{key = "folder_source", value = st.source, placeholder = "/path/to/folder", bg = "bg_field", on_change = ui.intent("source")},
			ui.field{key = "folder_alias", value = st.alias, placeholder = "Alias", bg = "bg_field", on_change = ui.intent("alias")},
			ui.field{key = "folder_branch", value = st.branch, placeholder = "Branch (optional)", bg = "bg_field", on_change = ui.intent("branch")},
			ui.button{key = "add_row", label = "Add folder", icon = "plus", bg = (ui.tokens.dock_sel or "sel"), fg = (ui.tokens.dock_accent or "green"),
				disabled = full or trim(st.source):sub(1, 1) ~= "/" or trim(st.alias) == "", on_press = ui.intent("add_row")}}
		or ui.column{key = "pick", gap = 8,
			ui.field{key = "search", value = st.search, bg = "bg_field", placeholder = "Find a folder…", on_change = ui.intent("search")},
			ui.text{key = "host", "This Mac · Projects", tone = "secondary"},
			#projects > 0 and ui.scroll{key = "list", max_h = compact and 145 or 340, ui.column{key = "items", gap = 4, table.unpack(projects)}}
				or ui.text{key = "empty", "No matching projects", tone = "muted"}}}
end

local function mount(i, r, err)
	local picks = {}
	for _, m in ipairs({"clone", "worktree", "copy", "symlink"}) do
		picks[#picks + 1] = ui.button{key = "method:" .. m, label = METHODS[m], selected = r.method == m,
			bg = r.method == m and (ui.tokens.dock_sel or "sel") or nil, fg = r.method == m and COLOR[m] or "muted",
			on_press = ui.intent("method", {row = i, method = m})}
	end
	return ui.column{key = "row:" .. i, gap = 6, pad = 10, bg = "rail", border = (ui.tokens.dock_line or "line"), radius = "radius.md", role = "group",
		ui.row{key = "fields", gap = 6, align = "center",
			ui.text{key = "slash", "/", fg = (ui.tokens.dock_accent or "green")},
			ui.field{key = "alias", value = r.alias, placeholder = "alias", bg = "bg_field", grow = 1, on_change = ui.intent("alias", {row = i})},
			ui.button{key = "remove", label = "×", on_press = ui.intent("remove_row", {row = i})}},
		ui.text{key = "source", r.source, fg = "muted", wrap = true},
		ui.row{key = "methods", gap = 4, wrap = true, role = "toolbar", table.unpack(picks)},
		git(r.method) and ui.field{key = "branch", value = r.branch, placeholder = "Branch (optional)", bg = "bg_field", on_change = ui.intent("branch", {row = i})} or false,
		(r.method == "worktree" or r.method == "symlink") and ui.badge{key = "live", r.method == "symlink" and "Edits affect the original." or "Shares Git data.", fg = "warm"} or false,
		err and ui.text{key = "error", err, tone = "error", role = "alert", wrap = true} or false}
end

local function setup(p, st, compact)
	local hint, errors, links, worktrees = check(st)
	local rows = {}
	for i, r in ipairs(st.rows) do rows[i] = mount(i, r, errors[i]) end
	local split = compact and ui.column or ui.row
	return ui.column{key = "setup", gap = 12,
		ui.column{key = "form", pad = 12, gap = 7, bg = "selected", radius = "radius.md",
			ui.text{key = "label", "Dock name", weight = "semibold"},
			ui.field{key = "name", value = st.name, bg = "bg_field", border = (ui.tokens.dock_accent or "green"), h = 36, placeholder = "e.g. Checkout redesign", on_change = ui.intent("name")}},
		split{key = "split", gap = 12, min_h = compact and 0 or 415,
			sources(p, st, compact),
			ui.column{key = "inside", pad = 12, gap = 12, grow = not compact and 3 or nil,
				ui.row{key = "header", align = "center", gap = 6, wrap = true,
					ui.text{key = "title", "Inside this dock", weight = "bold", grow = 1},
					ui.text{key = "count", #rows .. " selected", tone = "secondary"}},
				#rows > 0 and ui.scroll{key = "mounts", max_h = compact and 240 or 348, ui.column{key = "rows", gap = 8, table.unpack(rows)}}
					or ui.text{key = "empty", "Choose one or more projects or folders. Set each folder's name and connection method here.", tone = "secondary", pad = 16, wrap = true},
				ui.spacer{key = "space", grow = 1}, ui.separator{key = "line"},
				links + worktrees > 0 and ui.text{key = "live_warning", links > 0 and (links .. " live link" .. (links == 1 and "" or "s") .. " · Changes reach the original.") or "Worktrees share live Git data.", fg = "warm", wrap = true}
					or ui.text{key = "isolated", "Curated workspace, not a sandbox. Folder selection does not restrict agent access.", tone = "secondary", wrap = true}}},
		ui.row{key = "actions", gap = 6, align = "center", wrap = true,
			ui.text{key = "hint", hint, grow = 1, tone = "secondary", wrap = true},
			ui.button{key = "cancel", label = p.direct and "Cancel" or "Back", on_press = ui.intent("cancel", {direct = p.direct})},
			ui.button{key = "review", label = "Review setup →", bg = (ui.tokens.dock_accent or "green"), fg = "text_on_accent", disabled = hint ~= "",
				on_press = hint == "" and ui.intent("review") or nil}}}
end

local function review(p, st)
	local hint, _, links = check(st)
	local rows = {}
	for i, r in ipairs(st.rows) do
		rows[i] = ui.row{key = "mount:" .. i, gap = 8, align = "center", pad = 7, wrap = true,
			ui.text{key = "alias", (i == #st.rows and "└ " or "├ ") .. trim(r.alias) .. "/", weight = "semibold"},
			ui.text{key = "source", trim(r.source) .. (trim(r.branch) ~= "" and " · " .. trim(r.branch) or ""), grow = 1, fg = "muted", wrap = true},
			ui.badge{key = "method", METHODS[r.method], fg = COLOR[r.method], bg = "selected"}}
	end
	local ok = hint == "" and not p.web and (links == 0 or st.ack)
	return ui.column{key = "summary", gap = 14,
		ui.column{key = "banner", gap = 8, pad = 16, bg = (ui.tokens.dock_bg or "rail"), border = (ui.tokens.dock_line or "line"), radius = "radius.md",
			ui.text{key = "name", trim(st.name), weight = "bold", fg = (ui.tokens.dock_accent or "green")},
			ui.text{key = "agent", "This Mac · Opens with your default agent", fg = "muted"}},
		ui.scroll{key = "tree", max_h = 310, ui.column{key = "paths", gap = 6,
			ui.text{key = "root", trim(st.name) .. "/", weight = "semibold"}, table.unpack(rows)}},
		links > 0 and ui.toggle{key = "ack", label = "I understand live-linked folders edit the original files", on = st.ack, fg = "warm", on_toggle = ui.intent("ack")} or false,
		ui.row{key = "actions", gap = 6, wrap = true,
			ui.button{key = "save_recipe", label = "Save as recipe", disabled = p.web, on_press = deck.act("dry_dock_recipe_save", {name = trim(st.name), resources = resources(st)})},
			ui.spacer{key = "space", grow = 1}, ui.button{key = "back", label = "← Back", on_press = ui.intent("back")},
			ui.button{key = "create", label = "Create & open session", bg = (ui.tokens.dock_accent or "green"), fg = "text_on_accent", disabled = not ok,
				on_press = ok and ui.intent("create", {direct = p.direct}) or nil}}}
end

local function reset(st)
	st.name, st.rows, st.recipe, st.review, st.ack = "", {}, nil, false, false
	st.alias, st.source, st.branch, st.search, st.folders = "", "", "", "", false
	st.creating, st.templates, st.query = false, false, ""
end

-- Esc and Close unmount this placement. Keep the wizard non-persistent so a
-- remount starts from exactly the same state as Cancel, including ack = false.
local defaults = {}
reset(defaults)

return ui.component{
	id = "deckhand.dry_dock_create",
	state = {schema = 1, defaults = defaults},
	select = function(v)
		local ws = v.workspaces or {}
		local open, harness, session = {}, {}, {}
		for _, s in ipairs((v.sessions or {}).open or {}) do
			if s.project and s.id then open[s.project], session[s.id] = true, s.project end
		end
		for _, t in ipairs((v.tabs or {}).items or {}) do
			local project = session[t.session]
			if project and not harness[project] and (t.harness or "") ~= "" then harness[project] = t.harness end
		end
		return {projects = ws.items or {}, recipes = ws.dock_recipes or {}, docks = ws.docks or {}, selected = ws.selected,
			open = open, harness = harness, direct = (v.status or {}).focus_widget == "dry_dock", web = (v.client or {}).platform == "web"}
	end,
	render = function(p, st, ctx)
		local compact = ctx.profile == "compact"
		if not p.direct and not st.creating then return yard(p, st, compact) end
		return ui.column{key = "dry_dock_create", role = "group", label = "Create Dry Dock", gap = 12, w = "grow", max_w = 920,
			ui.text{key = "step", st.review and "Review Dry Dock / 2 of 2" or "Create Dry Dock / 1 of 2", fg = (ui.tokens.dock_accent or "green"), weight = "semibold"},
			st.review and review(p, st) or setup(p, st, compact)}
	end,
	intents = {
		query = function(st, a) st.query = a.value or "" end,
		recipes = function(st) st.templates, st.query = not st.templates, "" end,
		new = function(st, a)
			reset(st)
			st.creating, st.name, st.recipe = true, a.name or "", a.id
			for i, r in ipairs(a.resources or {}) do st.rows[i] = {alias = r.alias, source = r.source or "", method = r.method, branch = r.branch or ""} end
		end,
		name = function(st, a) st.name = a.value or "" end,
		search = function(st, a) st.search = a.value or "" end,
		folders = function(st, a) st.folders = a.on end,
		alias = function(st, a) local r = st.rows[a.row] or st; r.alias = a.value or "" end,
		source = function(st, a) st.source = a.value or "" end,
		branch = function(st, a) local r = st.rows[a.row] or st; r.branch = a.value or "" end,
		method = function(st, a)
			local r = st.rows[a.row]
			r.method = a.method
			if not git(a.method) then r.branch = "" end
		end,
		add_row = function(st, a)
			if #st.rows >= 32 then return end
			st.rows[#st.rows + 1] = {alias = a.alias or st.alias, source = a.source or st.source, method = a.method or "clone", branch = a.source and "" or st.branch}
			if not a.source then st.alias, st.source, st.branch = "", "", "" end
		end,
		remove_row = function(st, a) table.remove(st.rows, a.row) end,
		cancel = function(st, a)
			reset(st)
			if a.direct then deck.actions.dispatch(deck.act("set_focus", {widget = ""})) end
		end,
		review = function(st) st.review, st.ack = true, false end,
		back = function(st) st.review, st.ack = false, false end,
		ack = function(st) st.ack = not st.ack end,
		create = function(st, a)
			local hint, _, links = check(st)
			if not st.review or hint ~= "" or (links > 0 and not st.ack) then return end
			deck.actions.dispatch(deck.act("dry_dock_create", {name = trim(st.name), resources = resources(st), recipe_id = st.recipe, open = true}))
			reset(st)
			if a.direct then deck.actions.dispatch(deck.act("set_focus", {widget = ""})) end
		end,
	},
}
