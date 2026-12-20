-- Harness settings describe the next launch; memory links apply to the next request.
-- Resolve labels and provenance from the same snapshots as Settings and Tools.
local k = ui.kit

local function memory_projects(p, st)
	local rows = {k.section{key = "heading", label = "Linked memory projects"}}
	if not p.can_link then
		rows[#rows + 1] = k.feedback{key = "here", kind = "mac", label = "Link memory projects", host = p.host}
	elseif #p.targets == 0 then
		rows[#rows + 1] = ui.text{key = "empty", "No other local projects available.", tone = "secondary", wrap = true}
	else
		rows[#rows + 1] = ui.text{key = "scope", "Share transcript search, recent sessions and project notes both ways. Account limits still apply.", tone = "secondary", wrap = true}
		local first = st.project == p.project.id and st.first or 1
		if first > #p.targets then first = 1 end
		for i = first, math.min(first + 9, #p.targets) do
			local target = p.targets[i]
			rows[#rows + 1] = ui.toggle{key = "link:" .. target.id, label = target.label, on = target.linked,
				on_toggle = deck.act("set_project_memory_link", {project_id = p.project.id, target_project_id = target.id, linked = not target.linked})}
		end
		if #p.targets > 10 then
			rows[#rows + 1] = k.toolbar{key = "pages", label = "Memory projects",
				k.button{key = "previous", label = "Previous", disabled = first == 1, on_press = ui.intent("page", {project = p.project.id, first = first - 10})},
				k.button{key = "next", label = "Next", disabled = first + 10 > #p.targets, on_press = ui.intent("page", {project = p.project.id, first = first + 10})}}
		end
	end
	return k.card{key = "memory", gap = 8, table.unpack(rows)}
end

local function body(p, st, ctx)
	local compact = ctx.profile == "compact"
	if not p.project then
		return ui.column{key = "empty", grow = 1, pad = 16, gap = 12, align = "center", justify = "center",
			ui.text{key = "title", p.workspace or "Project settings", weight = "semibold"},
			ui.text{key = "hint", p.workspace and "Add this folder as a project to use Jobs, Tools and Settings." or "Choose a local project to see its settings.", fg = "text_secondary", wrap = true, justify = "center"},
			p.workspace and k.button{key = "promote", label = p.path and "Add as project" or "Add as project at your Mac · " .. p.host, disabled = not p.path,
				on_press = p.path and deck.act("add_project", {cwd = p.path}) or nil} or k.button{key = "choose", label = "Projects…", on_press = deck.act("set_focus", {widget = "picker"})}}
	end
	return ui.scroll{key = "settings", grow = 1, gap = 12, pad = compact and 12 or 16,
		k.title{key = "project", label = p.project.label},
		k.list_row{key = "default_harness", content = ui.column{key = "summary", w = "grow", gap = 4,
			ui.text{key = "label", "Listed first in New session", weight = "medium", wrap = true},
			ui.text{key = "value", p.last .. " · the last one you used", tone = "secondary", wrap = true}},
			trailing = k.button{key = "edit:default_harness", label = "New session…", on_press = ui.intent("launch", {project_id = p.project.id})}},
		ui.use("deckhand.harness", {key = "project:" .. p.project.id}),
		k.list_row{key = "environment", content = ui.text{key = "label", "Environment · inherited from the host", w = "grow", wrap = true, tone = "secondary"},
			trailing = k.button{key = "edit:environment", label = "Configuration files", intent = "quiet", disabled = p.web,
				on_press = not p.web and deck.act("set_focus", {widget = "settings:project_files"}) or nil}},
		memory_projects(p, st),
		k.section{key = "instructions", label = "Instructions & tools"},
		ui.use("deckhand.agent_setup", {key = "embedded:" .. p.project.id})}
end

return ui.component{
	id = "deckhand.project_settings",
	state = {schema = 1, defaults = {}},
	select = function(v)
		local client = v.client or {}
		local local_window = (client.caps or {}).local_window
		if local_window == nil then local_window = client.platform == "macos" end
		local st, web = v.status or {}, not local_window
		local tools, settings = v.tools or {}, v.settings or {}
		local project = tools.project
		if type(project) ~= "table" or project.id ~= st.session_project or st.workspace then project = nil end
		local id = settings.last_harness or "pi"
		local last = id
		for _, h in ipairs(settings.harnesses or {}) do if h.id == id then last = h.name or id end end
		return {project = project, last = last, web = web, host = st.host_name or "Deckhand host",
			targets = settings.memory_projects or {}, can_link = not web and (st.allowed or {}).set_project_memory_link,
			workspace = st.workspace, path = not web and st.workspace_path or nil}
	end,
	render = body, compact = body,
	intents = {
		page = function(st, a) st.project, st.first = a.project, a.first end,
		launch = function(_, a)
			deck.actions.dispatch(deck.act("select_project", a))
			deck.actions.dispatch(deck.act("set_focus", {widget = "picker:new_session_flags"}))
		end,
	},
}
