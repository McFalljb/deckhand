-- Project settings describe the next launch, not the state of a running agent.
-- Resolve labels and provenance from the same snapshots as Settings and Tools.
local KINDS = {{"skills", "Skills"}, {"subagents", "Crew"}, {"mcp", "MCP servers"}, {"extensions", "Extensions"}}
local SOURCES = {workspace = "Project", template = "Project template", external = "Harness", lock = "Locked", global = "Global"}

local function body(p, st, ctx)
	local compact = ctx.profile == "compact"
	if not p.project then
		return ui.column{key = "empty", grow = 1, pad = 20, gap = 12, align = "center", justify = "center",
			ui.text{key = "title", p.workspace or "Project settings", weight = "semibold"},
			ui.text{key = "hint", p.workspace and "Add this folder as a project to use Jobs, Tools and Settings." or "Choose a local project to see its settings.", tone = "muted", wrap = true},
			p.workspace and ui.button{key = "promote", label = p.path and "Add as project" or "Add as project · at your Mac", disabled = not p.path,
				on_press = p.path and deck.act("add_project", {cwd = p.path}) or nil} or ui.button{key = "choose", label = "Projects…", on_press = deck.act("set_focus", {widget = "picker"})}}
	end
	local function row(id, name, value, source, target, local_only)
		local mac = local_only and p.web
		local action
		if target == "tools" then action = deck.act("set_left_tab", {tab = "tools", keep_layout = true})
		elseif target == "launch" then action = ui.intent("launch", {project_id = p.project.id})
		elseif target then action = deck.act("set_focus", {widget = target}) end
		return ui.row{key = id, gap = 8, pad = compact and 9 or 13, align = "center", bg = "bg_panel", border = "line", radius = "radius.md",
			ui.column{key = "summary", w = "grow", gap = 5,
				ui.row{key = "head", gap = 7, wrap = true, align = "center",
					ui.text{key = "name", name, weight = "medium"}, ui.badge{key = "source", source, tone = "secondary"}},
				ui.text{key = "value", value, tone = "muted", wrap = true}},
			action and ui.button{key = "edit:" .. id, label = mac and "At your Mac" or p.web and target == "settings_instructions" and "View" or "Edit",
				h = 28, fg = "hi", disabled = mac, on_press = not mac and action or nil} or false}
	end
	local h = p.harness
	local title = h.name or h.id
	local accounts = h.id == "claude" or h.id == "codex" or h.id == "agy"
	local account = h.project_account or h.launch_account or (h.account_hidden and "Account hidden · set at your Mac") or "Environment default"
	local destination = "settings:" .. h.id .. "_default_flags"
	local rows = {
		ui.row{key = "hero", pad = 16, gap = 12, bg = "sel", border = "line", radius = "radius.lg",
			ui.icon{key = "icon", name = "sliders", fg = "hi"},
			ui.column{key = "summary", w = "grow", gap = 7,
				ui.text{key = "scope", "PROJECT SETTINGS", fg = "hi", weight = "medium"},
				ui.text{key = "project", p.project.label, weight = "bold", role = "heading", wrap = true},
				ui.text{key = "note", "Defaults for new sessions. Editing a shared setting affects other projects, not running agents.", tone = "secondary", wrap = true}}},
		ui.text{key = "launch", "SESSION DEFAULTS", pad = {9, 0, 2, 0}, tone = "muted"},
		row("default_harness", "Default harness", title .. " · New session", "Global", "launch"),
		row("default_account", "Default account", account, h.project_account and "Project" or "Harness", accounts and "settings:" .. h.id .. "_accounts" or nil, true),
		row("default_flags", "Default flags", p.web and "Private launch settings" or (p.flags ~= "" and p.flags or "No additional flags"), "Harness", destination, true),
		row("environment", "Environment", "Inherited from the host · review project configuration files in Settings", "Harness", "settings:project_files", true),
		ui.text{key = "instructions", "INSTRUCTIONS", pad = {9, 0, 2, 0}, tone = "muted"},
		row("agents_md", "AGENTS.md", "Project instructions", "Project", "settings_instructions", false),
		row("claude_md", "CLAUDE.md", "Claude Code instructions", "Project", "settings_instructions", false),
		ui.text{key = "tools", "ENABLED HERE", pad = {9, 0, 2, 0}, tone = "muted"},
	}
	for _, kind in ipairs(KINDS) do
		local count, sources, seen = 0, {}, {}
		for _, t in ipairs(p.tools) do
			if t.kind == kind[1] and t.here and t.here.on then
				count = count + 1
				local source = SOURCES[t.here.source] or t.here.source or "Unknown"
				if not seen[source] then sources[#sources + 1], seen[source] = source, true end
			end
		end
		rows[#rows + 1] = row(kind[1] == "subagents" and "crew" or kind[1], kind[2], count .. " enabled", count > 0 and table.concat(sources, " · ") or "Project", "tools")
	end
	return ui.scroll{key = "settings", grow = 1, gap = 6, pad = compact and 9 or 18, table.unpack(rows)}
end

return ui.component{
	id = "deckhand.project_settings",
	select = function(v)
		local st, web = v.status or {}, (v.client or {}).platform == "web"
		if st.workspace then return {workspace = st.workspace, path = not web and st.workspace_path or nil} end
		local tools, settings = v.tools or {}, v.settings or {}
		local project = tools.project
		if type(project) ~= "table" or project.id ~= st.session_project then return {} end
		local id = settings.last_harness or "pi"
		local harness
		for _, h in ipairs(settings.harnesses or {}) do
			if h.installed and (not harness or h.id == id) then harness = h end
		end
		harness = harness or {id = id}
		return {project = project, harness = harness, web = web, tools = (tools.catalog or {}).items or {},
			flags = not web and ((v.window or {}).default_flags or {})[harness.id] or ""}
	end,
	render = body, compact = body,
	intents = {
		launch = function(_, a)
			deck.actions.dispatch(deck.act("select_project", a))
			deck.actions.dispatch(deck.act("set_focus", {widget = "picker:new_session_flags"}))
		end,
	},
}
