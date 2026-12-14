-- deckhand.picker: New Session (W09 D02; placed by the Bridge's New Session). Pick the project
-- (a project on another machine shows that machine's name: two Harbors stay apart), the
-- harness (pi, Claude Code, Codex, Antigravity, Copilot; a harness that is not installed says
-- so and cannot start) and its account, then Start: pi is new_chat, the others
-- new_claude_session with their harness. A new chat (no project) starts in Chats. Until one is
-- picked the project is the one selected (⌘N selects Chats first, New session in project its own).
-- Reads deck.view.workspaces and deck.view.settings (its harnesses: never their flags).
local NAMES = {pi = "pi", claude = "Claude Code", codex = "Codex", agy = "Antigravity", copilot = "Copilot"}
local ORDER = {"pi", "claude", "codex", "agy", "copilot"}

-- The project picked, else the selected one when it is listed and there.
local function project(p, st)
	if st.project ~= 0 then return st.project end
	for _, pr in ipairs(p.projects) do if pr.id == p.selected and not pr.missing then return pr.id end end
	return 0
end

local function start(p, st)
	local proj = project(p, st)
	if proj == 0 then return nil end
	local h = p.harness[st.harness]
	if h ~= nil and not h.installed then return nil end
	if st.harness == "pi" then return deck.act("new_chat", {project_id = proj}) end
	local args = {project_id = proj, harness = st.harness}
	if st.account ~= "" then args.account = st.account end
	return deck.act("new_claude_session", args)
end

local function view(p, st, compact)
	local projects = {}
	local chosen = project(p, st)
	for _, pr in ipairs(p.projects) do
		local name = (pr.name ~= "" and pr.name) or pr.label
		local m = p.machines[pr.machine or 0]
		projects[#projects + 1] = ui.menu_item{key = "project:" .. pr.id, label = name,
			desc = m and ("on " .. m) or (pr.missing and "missing" or nil), selected = chosen == pr.id, disabled = pr.missing,
			on_press = ui.intent("project", {id = pr.id})}
	end
	local harnesses = {}
	for _, id in ipairs(ORDER) do
		local h = p.harness[id]
		local ok = h == nil or h.installed
		harnesses[#harnesses + 1] = ui.tab{key = "harness:" .. id, label = NAMES[id], desc = ok and nil or "not installed",
			active = st.harness == id, on_press = ui.intent("harness", {id = id})}
	end
	local accounts = {}
	local h = p.harness[st.harness]
	for i, a in ipairs(h and h.accounts or {}) do
		accounts[#accounts + 1] = ui.button{key = "account:" .. i, label = a, selected = st.account == a or (st.account == "" and a == h.chosen),
			on_press = ui.intent("account", {name = a})}
	end
	local go = start(p, st)
	return ui.column{key = "picker", gap = 6, pad = 8, bg = "bg_elevated", border = "line", radius = "radius.md", role = "dialog",
		ui.text{key = "title", "New session", weight = "semibold", role = "heading"},
		ui.tabs{key = "harnesses", label = "Harness", table.unpack(harnesses)},
		#accounts > 1 and ui.row{key = "accounts", gap = 4, wrap = true, table.unpack(accounts)} or false,
		#projects > 0 and ui.menu{key = "projects", table.unpack(projects)} or ui.text{key = "no_projects", "No projects yet: Open Folder first", tone = "muted"},
		ui.button{key = "start", label = "Start", disabled = go == nil, on_press = go},
	}
end

return ui.component{
	id = "deckhand.picker",
	state = {schema = 1, defaults = {project = 0, harness = "pi", account = ""}},
	select = function(v)
		local ws, se = v.workspaces or {}, v.settings or {}
		local harness, machines = {}, {}
		for _, h in ipairs(se.harnesses or {}) do harness[h.id] = {installed = h.installed, accounts = h.accounts or {}, chosen = h.chosen or ""} end
		for _, m in ipairs(ws.machines or {}) do machines[m.no] = m.name end
		return {projects = ws.items or {}, selected = ws.selected or 0, harness = harness, machines = machines}
	end,
	render = function(p, st) return view(p, st, false) end,
	compact = function(p, st) return view(p, st, true) end,
	intents = {
		project = function(st, a) st.project = a.id or 0 end,
		harness = function(st, a) if a.id == "pi" or a.id == "claude" or a.id == "codex" or a.id == "agy" or a.id == "copilot" then st.harness, st.account = a.id, "" end end,
		account = function(st, a) st.account = a.name or "" end,
	},
}
