-- deckhand.picker: New Session (W09 D02; placed by the Bridge's New Session). Pick the project
-- (a project on another machine shows that machine's name: two Harbors stay apart), the
-- harness (pi, Claude Code, Codex, Antigravity, Copilot; a harness that is not installed says
-- so and cannot start) and its account, then Start: pi is new_chat, the others
-- new_claude_session with their harness. A new chat (no project) starts in Chats. Until one is
-- picked the project is the one selected (⌘N selects Chats first, New session in project its own).
-- Reads deck.view.workspaces and deck.view.settings (its harnesses: never their flags).
local NAMES = {pi = "pi", claude = "Claude Code", codex = "Codex", agy = "Antigravity", copilot = "Copilot"}
local ORDER = {"pi", "claude", "codex", "agy", "copilot"}

local function start(p, st, proj)
	if proj == 0 then return nil end
	local h = p.harness[st.harness]
	if h ~= nil and not h.installed then return nil end
	if st.harness == "pi" then return deck.act("new_chat", {project_id = proj}) end
	local args = {project_id = proj, harness = st.harness}
	if st.account ~= "" then args.account = st.account end
	return deck.act("new_claude_session", args)
end

local function view(p, st, compact)
	local projects, first, chosen = {}, nil, nil
	local filter = (st.filter or ""):lower()
	local selected = st.project ~= 0 and st.project or p.selected
	for _, pr in ipairs(p.projects) do
		local name = (pr.name ~= "" and pr.name) or pr.label
		local machine = p.machines[pr.machine or 0]
		local path = pr.cwd or (pr.name ~= "" and pr.label) or ""
		if machine then path = "on " .. machine .. (path ~= "" and " · " .. path or "") end
		if (name .. " " .. path):lower():find(filter, 1, true) then
			if not pr.missing then
				first = first or pr.id
				if selected == pr.id then chosen = pr.id end
			end
			projects[#projects + 1] = {id = pr.id, name = name, path = path, missing = pr.missing}
		end
	end
	-- Filtering must never start a session in a project hidden by the query.
	chosen = chosen or (filter ~= "" and first) or 0
	for i, pr in ipairs(projects) do
		local active = chosen == pr.id
		projects[i] = ui.tree_item{key = "project:" .. pr.id, label = pr.name, icon = active and "folder_open" or "folder",
			desc = pr.missing and "Folder missing" or (pr.path ~= "" and pr.path or "This Mac"), tone = active and "accent" or "muted",
			pad = {7, 10}, weight = active and "semibold" or nil, selected = active, disabled = pr.missing,
			on_press = not pr.missing and ui.intent("project", {id = pr.id}) or nil}
	end
	local harnesses = {}
	for _, id in ipairs(ORDER) do
		local h = p.harness[id]
		local ok, active = h == nil or h.installed, st.harness == id
		harnesses[#harnesses + 1] = ui.tab{key = "harness:" .. id, label = NAMES[id], icon = "harness_" .. id,
			desc = not ok and "Not installed" or nil, active = active, h = 29, pad = {0, 7}, radius = "radius.md",
			bg = active and "sel" or "rail", fg = not ok and "text_muted" or (active and "hi" or "fg"),
			on_press = ui.intent("harness", {id = id})}
	end
	local accounts = {}
	local h = p.harness[st.harness]
	for i, a in ipairs(h and h.accounts or {}) do
		accounts[#accounts + 1] = ui.button{key = "account:" .. i, label = a, h = 26, selected = st.account == a or (st.account == "" and a == h.chosen),
			on_press = ui.intent("account", {name = a})}
	end
	local go = start(p, st, chosen)
	local tabs = compact and ui.row or ui.tabs
	return ui.column{key = "picker", gap = 10, w = compact and "grow" or 498, role = "region",
		ui.row{key = "head",
			ui.text{key = "title", "Coding agent", tone = "muted", weight = "medium"},
			ui.spacer{key = "gap", w = "grow"}, ui.badge{key = "esc", "Esc", tone = "muted"},
		},
		tabs{key = "harnesses", label = "Harness", role = "tablist", gap = 4, wrap = compact, table.unpack(harnesses)},
		h and not h.installed and ui.text{key = "missing", NAMES[st.harness] .. " is not installed", tone = "waiting"} or false,
		#accounts > 1 and ui.row{key = "accounts", gap = 4, wrap = true, table.unpack(accounts)} or false,
		ui.row{key = "search", gap = 8,
			ui.icon{key = "icon", name = "search", tone = "muted"},
			ui.field{key = "filter", value = st.filter, placeholder = "Filter projects by name or path", w = "grow", h = 32, bg = "bg_field",
				on_change = ui.intent("filter"), on_submit = go and ui.intent("start", {act = go}) or nil},
		},
		#projects > 0 and ui.scroll{key = "projects", max_h = compact and 218 or 272, bg = "rail", radius = "radius.md", border = "line", pad = 4,
			ui.tree{key = "", gap = 2, table.unpack(projects)}}
			or ui.text{key = "no_projects", filter ~= "" and "No matching projects" or "No projects yet: Open Folder first", tone = "muted", pad = 10},
		ui.row{key = "", gap = 6,
			ui.button{key = "folder", icon = "folder_open", label = "Open folder…", h = 29, tone = "secondary",
				on_press = p.web and ui.intent("folder") or {kind = "native", action = "add_project"}},
			ui.spacer{key = "gap", w = "grow"},
			ui.button{key = "start", label = "Start session", icon = "play", h = 32, weight = "semibold", radius = "radius.md",
				bg = go and "hi" or "rail", fg = go and "text_on_accent" or "muted", disabled = go == nil, on_press = go},
		},
		p.web and st.folder and ui.field{key = "path", placeholder = "Folder on this Mac · Enter to open", bg = "bg_field",
			on_submit = ui.intent("add")} or false,
	}
end

return ui.component{
	id = "deckhand.picker",
	state = {schema = 1, defaults = {project = 0, harness = "pi", account = "", filter = ""}},
	select = function(v)
		local ws, se = v.workspaces or {}, v.settings or {}
		local harness, machines = {}, {}
		for _, h in ipairs(se.harnesses or {}) do harness[h.id] = {installed = h.installed, accounts = h.accounts or {}, chosen = h.chosen or ""} end
		for _, m in ipairs(ws.machines or {}) do machines[m.no] = m.name end
		return {web = (v.client or {}).platform == "web", projects = ws.items or {}, selected = ws.selected or 0, harness = harness, machines = machines}
	end,
	render = function(p, st) return view(p, st, false) end,
	compact = function(p, st) return view(p, st, true) end,
	intents = {
		filter = function(st, a) st.filter = a.value or "" end,
		start = function(st, a) deck.actions.dispatch(a.act) end,
		folder = function(st) st.folder = not st.folder end,
		add = function(st, a)
			if (a.value or "") == "" then return end
			st.folder, st.project, st.filter = false, 0, ""
			deck.actions.dispatch(deck.act("add_project", {cwd = a.value}))
		end,
		project = function(st, a) st.project = a.id or 0 end,
		harness = function(st, a) if a.id == "pi" or a.id == "claude" or a.id == "codex" or a.id == "agy" or a.id == "copilot" then st.harness, st.account = a.id, "" end end,
		account = function(st, a) st.account = a.name or "" end,
	},
}
