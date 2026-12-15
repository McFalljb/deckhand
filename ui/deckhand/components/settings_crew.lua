-- Project-scoped profiles keep their registered project identity on every operation.
local function field(st, key, hint, initial)
	return ui.field{key = key, value = st.drafts[key] or initial or "", placeholder = hint, w = "grow", bg = "bg_field", on_change = ui.intent("input", {key = key})}
end
local function profile(st, x, i, local_user)
	local key = x.scope .. ":" .. (x.project_cwd or "") .. ":" .. x.id
	local model, clone = "model:" .. key, "clone:" .. key
	local role = (x.role or "") ~= "" and x.role or x.id
	local editable = local_user and not x.archived and (x.path or "") ~= ""
	local reset = editable and x.builtin and x.customized and (x.hash or "") ~= ""
	local confirming = reset and st.reset == x.path and st.reset_hash == x.hash
	local harnesses = table.concat(x.harnesses or {}, ", ")
	local projects = table.concat(x.projects or {}, ", ")
	if projects == "" then projects = x.scope == "project" and (x.project_cwd or "This project") or "All projects" end
	local current = (x.model or "") ~= "" and x.model or "Inherit"
	local thinking = (x.thinking or "") ~= "" and x.thinking or "Inherit"
	local function args(t)
		t.role, t.scope, t.project_cwd = role, x.scope, x.project_cwd
		return t
	end
	return ui.column{key = "profile:" .. i, gap = 7, pad = 12, bg = "bg_panel", radius = "radius.md", border = "line",
		ui.row{key = "head", gap = 6, align = "center", wrap = true,
			ui.text{key = "name", x.name, weight = "semibold"}, ui.badge{key = "scope", x.scope or "global", tone = "secondary"},
			ui.badge{key = "state", x.archived and "Archived" or x.builtin and (x.customized and "Customized" or "Built-in") or "Active", tone = "muted"},
			editable and ui.button{key = "edit:" .. x.id, label = "Edit prompt & sharing", bg = "hi", fg = "text_on_accent",
				on_press = ui.intent("edit", {path = x.path})} or false,
			reset and ui.button{key = "reset:" .. x.id, label = confirming and "Confirm reset" or "Reset to default…",
				on_press = confirming and ui.intent("reset", {args = args{reset = true, expected_hash = x.hash, expected_path = x.path}, model = model})
					or ui.intent("reset", {path = x.path, hash = x.hash})} or false,
			confirming and ui.button{key = "cancel", label = "Cancel", on_press = ui.intent("reset")} or false,
			local_user and not x.builtin and ui.button{key = "archive:" .. x.id, label = x.archived and "Unarchive" or "Archive",
				on_press = deck.act("subagent_profile_archive", args{archived = not x.archived})} or false,
			local_user and x.archived and ui.button{key = "purge", label = st.purge == key and "Confirm permanent deletion" or "Purge…",
				on_press = st.purge == key and deck.act("subagent_profile_purge", args{}) or ui.intent("purge", {key = key})} or false},
		confirming and ui.text{key = "impact", "Replace the custom prompt and settings with the built-in defaults?", tone = "waiting", wrap = true} or false,
		local_user and not x.archived and not editable and ui.text{key = "missing", "Set a main folder to edit this profile.", tone = "waiting", wrap = true} or false,
		local_user and not x.archived and ui.text{key = "description", (x.description or "") ~= "" and x.description or "No description", wrap = true} or false,
		ui.text{key = "role", "Role: " .. role .. ((x.mode or "") ~= "" and "  ·  Mode: " .. x.mode or ""), tone = "secondary", wrap = true},
		ui.text{key = "model-info", "Model: " .. current .. (local_user and "  ·  Thinking: " .. thinking or ""), tone = "secondary", wrap = true},
		local_user and not x.archived and ui.text{key = "sharing-harnesses", "Harnesses: " .. (harnesses ~= "" and harnesses or "All harnesses"), wrap = true} or false,
		local_user and not x.archived and ui.text{key = "sharing-projects", "Projects: " .. projects, wrap = true} or false,
		local_user and (x.project_cwd or "") ~= "" and ui.text{key = "project", "Defined in: " .. x.project_cwd, tone = "muted", wrap = true} or false,
		local_user and (x.path or "") ~= "" and ui.text{key = "file", "Source: " .. x.path, tone = "muted", wrap = true} or false,
		editable and ui.row{key = "edit", gap = 6, field(st, model, "Default model", x.model),
			ui.button{key = "save", label = "Save model", on_press = deck.act("subagent_profile_set", args{model = st.drafts[model] or x.model or "", expected_hash = x.hash, expected_path = x.path})}} or false,
		local_user and not x.archived and ui.row{key = "clone", gap = 6, field(st, clone, "New profile slug"),
			ui.button{key = "copy", label = "Clone", disabled = (st.drafts[clone] or "") == "", on_press = deck.act("subagent_profile_clone",
				{source_role = role, target_slug = st.drafts[clone], source_scope = x.scope, source_project_cwd = x.project_cwd, scope = x.scope, project_cwd = x.project_cwd})}} or false}
end

return ui.component{
	id = "deckhand.settings_crew",
	state = {schema = 1, defaults = {drafts = {}}, retain = {"editing", "drafts"}},
	select = function(v)
		local local_user = (v.client or {}).platform == "macos"
		local reply = local_user and (v.window or {}).last_result or {}
		return {rows = (v.settings or {}).subagent_profiles or {}, local_user = local_user, edit_path = ((reply.data or {}).edit or {}).path}
	end,
	render = function(p, st)
		local rows, d = {}, st.drafts
		if p.local_user and st.editing and (not p.edit_path or p.edit_path == st.editing) then rows[1] = ui.use("deckhand.tool_editor", {key = "crew-editor"}) end
		for i, x in ipairs(p.rows) do rows[#rows + 1] = profile(st, x, i, p.local_user) end
		return ui.column{key = "crew", gap = 10,
			p.local_user and ui.column{key = "new", gap = 6,
				ui.row{key = "create", gap = 6, field(st, "slug", "Profile slug"),
					ui.button{key = "create", label = "Create profile", bg = "sel", disabled = (d.slug or "") == "", on_press = deck.act("subagent_profile_create", {slug = d.slug})}},
				ui.row{key = "adopt", gap = 6, field(st, "path", "Native subagent file"),
					ui.button{key = "adopt", label = "Adopt", disabled = (d.path or "") == "", on_press = deck.act("subagent_adopt", {source_path = d.path})}}}
				or ui.text{key = "here", "Only you, at this Mac", tone = "muted"}, table.unpack(rows)}
	end,
	intents = {
		edit = function(st, a)
			st.editing = a.path
			deck.actions.dispatch(deck.act("subagent_profiles_get", {edit_path = a.path}))
		end,
		reset = function(st, a)
			st.reset, st.reset_hash = a.path, a.hash
			if a.args then
				st.drafts[a.model] = nil
				deck.actions.dispatch(deck.act("subagent_profile_set", a.args))
			end
		end,
		input = function(st, a) st.drafts[a.key] = a.value end, purge = function(st, a) st.purge = a.key end},
}
