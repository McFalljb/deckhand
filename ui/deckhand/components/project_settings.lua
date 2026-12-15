-- Project settings describe the next launch, not the state of a running agent.
-- Resolve labels and provenance from the same snapshots as Settings and Tools.
local k = ui.kit
local KINDS = {{"skills", "Skills"}, {"subagents", "Crew"}, {"mcp", "MCP servers"}, {"extensions", "Extensions"}}
local SOURCES = {workspace = "Project", template = "Project template", external = "Harness", lock = "Locked", global = "Global"}

local function body(p, st, ctx)
	local compact, matrix = ctx.profile == "compact", ctx.placement == "matrix"
	if not matrix and not p.project then
		return ui.column{key = "empty", grow = 1, pad = 16, gap = 12, align = "center", justify = "center",
			ui.text{key = "title", p.workspace or "Project settings", weight = "semibold"},
			ui.text{key = "hint", p.workspace and "Add this folder as a project to use Jobs, Tools and Settings." or "Choose a local project to see its settings.", tone = "muted", wrap = true},
			p.workspace and k.button{key = "promote", label = p.path and "Add as project" or "Add as project at your Mac · " .. p.host, disabled = not p.path,
				on_press = p.path and deck.act("add_project", {cwd = p.path}) or nil} or k.button{key = "choose", label = "Projects…", on_press = deck.act("set_focus", {widget = "picker"})}}
	end
	local function row(id, name, value, source, target, local_only, control)
		local mac = local_only and p.web
		local action
		if matrix and target == "tools" then action = deck.act("set_focus", {widget = "settings_tools"})
		elseif target == "tools" then action = deck.act("set_left_tab", {tab = "tools", keep_layout = true})
		elseif target == "launch" then action = ui.intent("launch", {project_id = p.project.id})
		elseif target then action = deck.act("set_focus", {widget = target}) end
		local action_label = target == "launch" and "New session…" or target == "tools" and "Project tools"
			or target == "settings_instructions" and "Instructions" or id == "environment" and "Configuration files"
			or id == "default_account" and "Accounts" or "Default flags"
		return (compact and ui.column or ui.row){key = id, gap = 8, pad = {8, 0}, align = compact and "start" or "center",
			ui.column{key = "summary", w = "grow", gap = 4,
				ui.row{key = "head", gap = 8, wrap = true, align = "center",
					ui.text{key = "name", name, weight = "medium", wrap = true}, ui.badge{key = "source", source, tone = "secondary"}},
				ui.text{key = "value", value, tone = "secondary", wrap = true}},
			control or action and k.button{key = "edit:" .. id, label = action_label, icon = "chevron_right", intent = "quiet",
				disabled = mac, on_press = not mac and action or nil} or false}
	end
	local h = p.harness
	local tabs = {}
	if matrix then
		for _, x in ipairs(p.harnesses) do if st.selected == x.id then h = x end end
		for _, x in ipairs(p.harnesses) do
			local state = not x.installed and "Not installed" or (x.version or "") ~= "" and x.version or "Installed"
			if x.state == "unchecked" then state = "Not checked" end
			tabs[#tabs + 1] = ui.column{key = "choose:" .. x.id, gap = 4, w = "grow",
				ui.tab{key = "select:" .. x.id, active = x == h, label = x.id == "copilot" and "Copilot" or x.name or x.id,
					min_h = 32, pad = 4, bg = x == h and "sel" or "bg_field", on_press = ui.intent("select", {id = x.id})},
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
			modes[#modes + 1] = k.button{key = "mode:" .. mode, label = label, intent = "quiet", disabled = p.web,
				selected = mode == h.instruction_mode,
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
		ui.row{key = "harnesses", gap = 4, wrap = true, table.unpack(tabs)},
		p.web and ui.text{key = "here", "Edit at your Mac · " .. p.host, tone = "muted"} or false,
	} or {
		ui.column{key = "hero", gap = 4,
			k.title{key = "project", label = p.project.label},
			ui.text{key = "note", "Defaults for new sessions. Shared changes affect other projects, not running agents.", tone = "secondary", wrap = true}},
		k.section{key = "launch", label = "Session defaults"},
		row("default_harness", "Default harness", title .. " · New session", "Global", "launch"),
	}
	local function add(r) rows[#rows + 1] = r end
	add(row("default_account", "Default account", account, not matrix and h.project_account and "Project" or "Harness", accounts and "settings:" .. h.id .. "_accounts" or nil, true))
	add(row("default_model", "Default model", value("model"), "Harness"))
	add(row("default_thinking", "Thinking level", value("thinking"), "Harness"))
	add(row("default_flags", "Default flags", h.flag_count and h.flag_count .. " configured" or "Not reported", "Harness", destination, true))
	if not matrix then
		add(row("environment", "Environment", "Inherited from the host · review project configuration files in Settings", "Harness", "settings:project_files", true))
		add(k.section{key = "instructions", label = "Instructions"})
		add(row("agents_md", "AGENTS.md", "Project instructions", "Project", "settings_instructions"))
		add(row("claude_md", "CLAUDE.md", "Claude Code instructions", "Project"))
	end
	if #modes > 0 then add(row("instruction_mode", "Instructions", title .. " additions", "Harness", nil, false,
		ui.row{key = "modes", gap = 2, wrap = true, table.unpack(modes)})) end
	add(k.section{key = "tools", label = matrix and "Tools by scope" or "Enabled for this project"})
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
		add(row(k == "subagents" and "crew" or k, kind[2], summary, matrix and title or count > 0 and table.concat(sources, " · ") or "Project", k == "skills" and "tools" or nil))
	end
	if matrix then return k.card{key = "matrix:" .. h.id, gap = 4, table.unpack(rows)} end
	if p.web then table.insert(rows, 2, k.feedback{key = "here", kind = "mac", label = "Edit private settings", host = p.host, detail = "Account defaults, flags and configuration files are managed locally."}) end
	return ui.scroll{key = "settings", grow = 1, gap = 8, pad = compact and 12 or 16, table.unpack(rows)}
end

return ui.component{
	id = "deckhand.project_settings",
	state = {schema = 1, defaults = {selected = ""}},
	select = function(v)
		local client = v.client or {}
		local local_window = (client.caps or {}).local_window
		if local_window == nil then local_window = client.platform == "macos" end
		local st, web = v.status or {}, not local_window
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
