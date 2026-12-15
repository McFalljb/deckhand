-- Project settings describe the next launch, not the state of a running agent.
-- Resolve labels and provenance from the same snapshots as Settings and Tools.
local KINDS = {{"skills", "Skills"}, {"subagents", "Crew"}, {"mcp", "MCP servers"}, {"extensions", "Extensions"}}
local SOURCES = {workspace = "Project", template = "Project template", external = "Harness", lock = "Locked", global = "Global"}

local function body(p, st, ctx)
	local compact, matrix = ctx.profile == "compact", ctx.placement == "matrix"
	if not matrix and not p.project then
		return ui.column{key = "empty", grow = 1, pad = 20, gap = 12, align = "center", justify = "center",
			ui.text{key = "title", p.workspace or "Project settings", weight = "semibold"},
			ui.text{key = "hint", p.workspace and "Add this folder as a project to use Jobs, Tools and Settings." or "Choose a local project to see its settings.", tone = "muted", wrap = true},
			p.workspace and ui.button{key = "promote", label = p.path and "Add as project" or "Add as project · at your Mac", disabled = not p.path,
				on_press = p.path and deck.act("add_project", {cwd = p.path}) or nil} or ui.button{key = "choose", label = "Projects…", on_press = deck.act("set_focus", {widget = "picker"})}}
	end
	local function row(id, name, value, source, target, local_only, control)
		local mac = local_only and p.web
		local action
		if matrix and target == "tools" then action = deck.act("set_focus", {widget = "settings_tools"})
		elseif target == "tools" then action = deck.act("set_left_tab", {tab = "tools", keep_layout = true})
		elseif target == "launch" then action = ui.intent("launch", {project_id = p.project.id})
		elseif target then action = deck.act("set_focus", {widget = target}) end
		return ui.row{key = id, gap = 8, pad = matrix and {8, 0} or compact and 9 or 13, align = "center", bg = "bg_panel", border = not matrix and "line" or nil, radius = "radius.md",
			ui.column{key = "summary", w = "grow", gap = 5,
				ui.row{key = "head", gap = 7, wrap = true, align = "center",
					ui.text{key = "name", name, weight = "medium"}, ui.badge{key = "source", source, tone = "secondary"}},
				ui.text{key = "value", value, tone = "muted", wrap = true}},
			control or action and ui.button{key = "edit:" .. id, label = mac and "At your Mac" or p.web and target == "settings_instructions" and "View" or "Edit",
				h = 28, fg = "hi", disabled = mac, on_press = not mac and action or nil} or false}
	end
	local h = p.harness
	local tabs = {}
	if matrix then
		for _, x in ipairs(p.harnesses) do if st.selected == x.id then h = x end end
		for _, x in ipairs(p.harnesses) do
			local state = not x.installed and "Not installed" or (x.version or "") ~= "" and x.version or "Installed"
			if x.state == "unchecked" then state = "Not checked" end
			tabs[#tabs + 1] = ui.column{key = "choose:" .. x.id, gap = 3, w = "grow",
				ui.tab{key = "select:" .. x.id, active = x == h, label = x.id == "copilot" and "Copilot" or x.name or x.id,
					h = 30, pad = {0, 5}, bg = x == h and "sel" or "bg_field", on_press = ui.intent("select", {id = x.id})},
				ui.text{key = "version", state, tone = x.installed and "secondary" or "muted", clip = true}}
		end
	end
	local defaults = p.defaults[h.id] or {}
	local function value(key)
		if p.web then return "Private launch settings" end
		return (defaults[key] or "") ~= "" and defaults[key] or "Harness default"
	end
	local modes = {}
	if (h.instruction_mode or "") ~= "" then
		for _, label in ipairs({"Inherit", "Append", "Replace"}) do
			local mode = label:lower()
			modes[#modes + 1] = ui.button{key = "mode:" .. mode, label = label, h = 27, pad = {0, 7}, disabled = p.web,
				selected = mode == h.instruction_mode, bg = mode == h.instruction_mode and "sel" or "bg_field",
				on_press = not p.web and deck.act("instructions_set", {target = h.id, mode = mode}) or nil}
		end
	end
	local title = h.name or h.id
	local accounts = h.id == "claude" or h.id == "codex" or h.id == "agy"
	local hidden = h.account_hidden and "Account hidden · set at your Mac" or nil
	local account = h.project_account or h.launch_account or hidden or "Environment default"
	if matrix then
		account = (h.chosen or "") ~= "" and h.chosen or hidden or "Environment default"
		if #(h.accounts or {}) > 0 then account = account .. " · " .. table.concat(h.accounts, ", ") end
	end
	local destination = "settings:" .. h.id .. "_default_flags"
	local rows = matrix and {
		ui.row{key = "harnesses", gap = 5, table.unpack(tabs)},
		p.web and ui.text{key = "here", "Edit at your Mac · " .. p.host, tone = "muted"} or false,
	} or {
		ui.row{key = "hero", pad = 16, gap = 12, bg = "sel", border = "line", radius = "radius.lg",
			ui.icon{key = "icon", name = "sliders", fg = "hi"},
			ui.column{key = "summary", w = "grow", gap = 7,
				ui.text{key = "scope", "PROJECT SETTINGS", fg = "hi", weight = "medium"},
				ui.text{key = "project", p.project.label, weight = "bold", role = "heading", wrap = true},
				ui.text{key = "note", "Defaults for new sessions. Editing a shared setting affects other projects, not running agents.", tone = "secondary", wrap = true}}},
		ui.text{key = "launch", "SESSION DEFAULTS", pad = {9, 0, 2, 0}, tone = "muted"},
		row("default_harness", "Default harness", title .. " · New session", "Global", "launch"),
	}
	local function add(r) rows[#rows + 1] = r end
	add(row("default_account", "Default account", account, not matrix and h.project_account and "Project" or "Harness", accounts and "settings:" .. h.id .. "_accounts" or nil, true))
	add(row("default_model", "Default model", value("model"), "Harness", destination, true))
	add(row("default_thinking", "Thinking level", value("thinking"), "Harness", destination, true))
	add(row("default_flags", "Default flags", h.flag_count and h.flag_count .. " configured" or "Not reported", "Harness", destination, true))
	if not matrix then
		add(row("environment", "Environment", "Inherited from the host · review project configuration files in Settings", "Harness", "settings:project_files", true))
		add(ui.text{key = "instructions", "INSTRUCTIONS", pad = {9, 0, 2, 0}, tone = "muted"})
		add(row("agents_md", "AGENTS.md", "Project instructions", "Project", "settings_instructions"))
		add(row("claude_md", "CLAUDE.md", "Claude Code instructions", "Project", "settings_instructions"))
	end
	if #modes > 0 then add(row("instruction_mode", "Instructions", title .. " additions", "Harness", nil, false,
		ui.row{key = "modes", gap = 2, wrap = true, table.unpack(modes)})) end
	add(ui.text{key = "tools", matrix and "ACTIVE TOOLS" or "ENABLED HERE", pad = {9, 0, 2, 0}, tone = "muted"})
	for _, kind in ipairs(KINDS) do
		local count, sources, seen = 0, {}, {}
		for _, t in ipairs(p.tools) do
			if t.kind == kind[1] and t.here and t.here.on then
				count = count + 1
				local source = SOURCES[t.here.source] or t.here.source or "Unknown"
				if not seen[source] then sources[#sources + 1], seen[source] = source, true end
			end
		end
		local k = kind[1]
		local summary = count .. " enabled"
		if h.global_tools then
			summary = (h.global_tools[k] or 0) .. " global"
			if h.project_tools then summary = summary .. " · " .. (h.project_tools[k] or 0) .. " here" end
			local n = 0
			for _, x in ipairs(k == "mcp" and p.mcp or k == "extensions" and p.plugins or {}) do if x.harness == h.id then n = n + 1 end end
			if n > 0 then summary = summary .. " · " .. n .. " listed by harness" end
		end
		add(row(k == "subagents" and "crew" or k, kind[2], summary, matrix and title or count > 0 and table.concat(sources, " · ") or "Project", "tools"))
	end
	if matrix then return ui.column{key = "matrix:" .. h.id, gap = 4, pad = 14, bg = "bg_panel", border = "line", radius = "radius.md", table.unpack(rows)} end
	if p.web then table.insert(rows, 2, ui.text{key = "here", "Edit private settings at your Mac · " .. p.host, tone = "muted"}) end
	return ui.scroll{key = "settings", grow = 1, gap = 6, pad = compact and 9 or 18, table.unpack(rows)}
end

return ui.component{
	id = "deckhand.project_settings",
	state = {schema = 1, defaults = {selected = ""}},
	select = function(v)
		local st, web = v.status or {}, (v.client or {}).platform ~= "macos"
		local tools, settings = v.tools or {}, v.settings or {}
		local project = tools.project
		if type(project) ~= "table" or project.id ~= st.session_project or st.workspace then project = nil end
		local id = settings.last_harness or "pi"
		local harness
		for _, h in ipairs(settings.harnesses or {}) do
			if h.installed and (not harness or h.id == id) then harness = h end
		end
		harness = harness or {id = id}
		return {project = project, harness = harness, web = web, tools = (tools.catalog or {}).items or {},
			harnesses = settings.harnesses or {}, defaults = not web and (v.window or {}).flag_defaults or {}, host = st.host_name or "Deckhand host",
			workspace = st.workspace, path = not web and st.workspace_path or nil, plugins = settings.plugins or {}, mcp = settings.mcp_servers or {}}
	end,
	render = body, compact = body,
	intents = {
		select = function(st, a) st.selected = a.id end,
		launch = function(_, a)
			deck.actions.dispatch(deck.act("select_project", a))
			deck.actions.dispatch(deck.act("set_focus", {widget = "picker:new_session_flags"}))
		end,
	},
}
