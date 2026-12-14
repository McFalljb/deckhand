-- Project-scoped profiles keep their registered project identity on every operation.
local function field(st, key, hint, initial)
	return ui.field{key = key, value = st.drafts[key] or initial or "", placeholder = hint, w = "grow", bg = "bg_field", on_change = ui.intent("input", {key = key})}
end
local function profile(st, x, i, local_user)
	local key = x.scope .. ":" .. (x.project_cwd or "") .. ":" .. x.id
	local model, clone = "model:" .. key, "clone:" .. key
	local role = (x.role or "") ~= "" and x.role or x.id
	local function args(t)
		t.role, t.scope, t.project_cwd = role, x.scope, x.project_cwd
		return t
	end
	return ui.column{key = "profile:" .. i, gap = 7, pad = 12, bg = "bg_panel", radius = "radius.md", border = "line",
		ui.row{key = "head", gap = 6, align = "center", wrap = true,
			ui.text{key = "name", x.name, weight = "semibold"}, ui.badge{key = "scope", x.scope or "global", tone = "secondary"},
			ui.badge{key = "state", x.archived and "Archived" or (x.builtin and "Built-in" or "Active"), tone = "muted"},
			local_user and not x.builtin and ui.button{key = "archive:" .. x.id, label = x.archived and "Unarchive" or "Archive",
				on_press = deck.act("subagent_profile_archive", args{archived = not x.archived})} or false,
			local_user and x.archived and ui.button{key = "purge", label = st.purge == key and "Confirm permanent deletion" or "Purge…",
				on_press = st.purge == key and deck.act("subagent_profile_purge", args{}) or ui.intent("purge", {key = key})} or false},
		(x.project_cwd or "") ~= "" and ui.text{key = "project", x.project_cwd, tone = "muted", wrap = true} or false,
		local_user and not x.archived and ui.row{key = "edit", gap = 6, field(st, model, "Default model", x.model),
			ui.button{key = "save", label = "Save model", on_press = deck.act("subagent_profile_set", args{model = st.drafts[model] or x.model or ""})}} or false,
		local_user and not x.archived and ui.row{key = "clone", gap = 6, field(st, clone, "New profile slug"),
			ui.button{key = "copy", label = "Clone", disabled = (st.drafts[clone] or "") == "", on_press = deck.act("subagent_profile_clone",
				{source_role = role, target_slug = st.drafts[clone], source_scope = x.scope, source_project_cwd = x.project_cwd, scope = x.scope, project_cwd = x.project_cwd})}} or false}
end

return ui.component{
	id = "deckhand.settings_crew",
	state = {schema = 1, defaults = {drafts = {}}},
	select = function(v) return {rows = (v.settings or {}).subagent_profiles or {}, local_user = (v.client or {}).platform == "macos"} end,
	render = function(p, st)
		local rows, d = {}, st.drafts
		for i, x in ipairs(p.rows) do rows[#rows + 1] = profile(st, x, i, p.local_user) end
		return ui.column{key = "crew", gap = 10,
			p.local_user and ui.column{key = "new", gap = 6,
				ui.row{key = "create", gap = 6, field(st, "slug", "Profile slug"),
					ui.button{key = "create", label = "Create profile", bg = "sel", disabled = (d.slug or "") == "", on_press = deck.act("subagent_profile_create", {slug = d.slug})}},
				ui.row{key = "adopt", gap = 6, field(st, "path", "Native subagent file"),
					ui.button{key = "adopt", label = "Adopt", disabled = (d.path or "") == "", on_press = deck.act("subagent_adopt", {source_path = d.path})}}}
				or ui.text{key = "here", "Only you, at this Mac", tone = "muted"}, table.unpack(rows)}
	end,
	intents = {input = function(st, a) st.drafts[a.key] = a.value end, purge = function(st, a) st.purge = a.key end},
}
