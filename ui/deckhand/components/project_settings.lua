-- Project settings describe the next launch, not the state of a running agent.
-- Resolve labels and provenance from the same snapshots as Settings and Tools.
local k = ui.kit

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
		k.section{key = "instructions", label = "Instructions & tools"},
		ui.use("deckhand.agent_setup", {key = "embedded:" .. p.project.id})}
end

return ui.component{
	id = "deckhand.project_settings",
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
			workspace = st.workspace, path = not web and st.workspace_path or nil}
	end,
	render = body, compact = body,
	intents = {
		launch = function(_, a)
			deck.actions.dispatch(deck.act("select_project", a))
			deck.actions.dispatch(deck.act("set_focus", {widget = "picker:new_session_flags"}))
		end,
	},
}
