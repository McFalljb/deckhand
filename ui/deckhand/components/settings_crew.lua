-- Keep source identity separate from the destination, including across a live reload.
local function field(st, key, hint, initial, id)
	return ui.field{key = id or key, value = st.drafts[key] or initial or "", placeholder = hint, w = "grow", bg = "bg_field", on_change = ui.intent("input", {key = key})}
end

local function chip(key, label, active, action)
	return ui.button{key = key, label = label, h = 28, pad = {0, 9}, bg = active and "sel" or "rail", fg = active and "hi" or "fg", on_press = action}
end

local function scope(x)
	if x.scope ~= "project" then return "Global" end
	return (x.project_cwd or ""):match("([^/]+)/?$") or "Project"
end

local function shadow(x, native)
	if x.pi_native_wins == nil then return false end
	return ui.badge{key = "shadow", x.pi_native_wins and (native and "Shadows Deckhand" or "Shadowed in pi") or "Name collision", tone = "waiting"}
end

-- Never silently retarget a draft when the focused project changes.
local function destination(p, st, args)
	local global = st.target == "global"
	local valid = global or (p.project ~= nil and st.target == p.project)
	args.scope, args.project_cwd = global and "global" or "project", not global and st.target or nil
	return ui.column{key = "destination", gap = 4,
		ui.row{key = "scope", gap = 5, align = "center", wrap = true,
			ui.text{key = "label", "Save to", tone = "secondary"},
			chip("target:global", "Global", global, ui.intent("target", {value = "global"})),
			p.project and chip("target:project", "This project", not global and valid, ui.intent("target", {value = p.project})) or false},
		not valid and ui.text{key = "stale", "Choose a destination for this profile.", tone = "waiting", wrap = true}
			or not global and ui.text{key = "folder", p.project, tone = "muted", wrap = true} or false}, valid
end

local function create(p, st)
	local choices, selected = {}, st.template or "blank"
	local description
	for _, t in ipairs(p.templates) do
		choices[#choices + 1] = chip("template:" .. t.id, t.title, t.id == selected, ui.intent("template", {id = t.id}))
		if t.id == selected then description = t.description end
	end
	local args = {slug = st.drafts.slug, template = selected}
	local target, valid = destination(p, st, args)
	return ui.column{key = "new", gap = 9, pad = 12, bg = "bg_panel", radius = "radius.md", border = "line",
		ui.text{key = "title", "Starter template", weight = "semibold"},
		ui.row{key = "templates", wrap = true, gap = 5, table.unpack(choices)},
		description and ui.text{key = "hint", description, tone = "secondary", wrap = true} or false,
		target,
		ui.row{key = "name", gap = 6, field(st, "slug", "Profile slug"),
			ui.button{key = "create", label = "Create profile", bg = "hi", fg = "text_on_accent", disabled = not valid or (args.slug or "") == "", on_press = deck.act("subagent_profile_create", args)}}}
end

local function native(p, st, x, i)
	local key = "native:" .. x.path
	local open = st.panel == key
	local copy
	if open then
		local args = {source_path = x.path, archive_native = false, slug = st.drafts[key]}
		local target, valid = destination(p, st, args)
		copy = ui.column{key = "copy", gap = 7,
			ui.text{key = "hint", x.already_in_deckhand and "A profile already uses this name. Choose a new slug to keep both." or "Copy into Deckhand and leave the original in place.", wrap = true, tone = "secondary"},
			target,
			ui.row{key = "name", gap = 6, field(st, key, "New slug (optional)", nil, "adopt-slug"),
				ui.button{key = "adopt", label = "Adopt copy", bg = "hi", fg = "text_on_accent", disabled = not valid, on_press = deck.act("subagent_adopt", args)}}}
	end
	return ui.column{key = key, pad = 10, gap = 6, bg = "bg_panel", radius = "radius.md", border = "line",
		ui.row{key = "head", gap = 6, wrap = true, align = "center",
			ui.text{key = "name", x.name, weight = "semibold"}, ui.badge{key = "harness", x.harness, tone = "secondary"},
			ui.badge{key = "scope", scope(x), tone = "muted"}, shadow(x, true),
			ui.button{key = "adopt:" .. i, label = open and "Cancel" or "Adopt…", fg = "hi", on_press = ui.intent("panel", {key = key, target = x.scope == "project" and x.project_cwd or "global"})}},
		ui.text{key = "file", x.path, tone = "muted", wrap = true}, copy or false}
end

local function profile(p, st, x, i, first)
	local key = (x.archived and "archived:" or "profile:") .. x.scope .. ":" .. (x.project_cwd or "") .. ":" .. x.id
	if not p.local_user then key = "profile:" .. i end
	local open = st.selected == key or (not st.selected and first)
	local head = ui.row{key = "head", gap = 6, wrap = true, align = "center",
		chip("select:" .. i, x.name, open, ui.intent("select", {key = key})),
		p.local_user and not x.builtin and x.id ~= x.name and ui.text{key = "slug", x.id, tone = "muted", clip = true} or false,
		ui.badge{key = "scope", p.local_user and scope(x) or x.scope, tone = "secondary"},
		ui.badge{key = "state", x.archived and "Archived" or x.builtin and (p.local_user and x.customized and "Customized" or "Built-in") or "Active", tone = "muted"},
		p.local_user and shadow(x) or false}
	if not open then return ui.column{key = key, pad = 6, bg = "rail", radius = "radius.md", head} end
	local model, clone = "model:" .. key, "clone:" .. key
	local role = (x.role or "") ~= "" and x.role or x.id
	local local_user = p.local_user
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
	local drawer
	if local_user and not x.archived and st.panel == clone then
		local a = {source_role = role, source_scope = x.scope, source_project_cwd = x.project_cwd, target_slug = st.drafts[clone]}
		local target, valid = destination(p, st, a)
		drawer = ui.column{key = "duplicate", gap = 6, target,
			ui.row{key = "name", gap = 6, field(st, clone, "New profile slug", nil, "clone-slug"),
				ui.button{key = "copy", label = "Clone profile", disabled = not valid or (a.target_slug or "") == "", on_press = deck.act("subagent_profile_clone", a)}}}
	elseif local_user and not x.builtin and st.panel == key then
		drawer = ui.row{key = "confirm", wrap = true, gap = 6,
			ui.button{key = "confirm-archive", label = x.archived and "Confirm permanent deletion" or "Confirm archive",
				on_press = x.archived and deck.act("subagent_profile_purge", args{}) or deck.act("subagent_profile_archive", args{archived = true})},
			ui.button{key = "cancel", label = "Cancel", on_press = ui.intent("panel")}}
	end
	return ui.column{key = key, gap = 7, pad = 12, bg = "bg_panel", radius = "radius.md", border = "line", head,
		local_user and not x.archived and ui.text{key = "description", (x.description or "") ~= "" and x.description or "No description", wrap = true} or false,
		ui.text{key = "role", "Role: " .. role .. ((x.mode or "") ~= "" and "  ·  Mode: " .. x.mode or ""), tone = "secondary", wrap = true},
		ui.text{key = "model-info", "Model: " .. current .. (local_user and "  ·  Thinking: " .. thinking or ""), tone = "secondary", wrap = true},
		local_user and not x.archived and ui.text{key = "sharing-harnesses", "Harnesses: " .. (harnesses ~= "" and harnesses or "All harnesses"), wrap = true} or false,
		local_user and not x.archived and ui.text{key = "sharing-projects", "Projects: " .. projects, wrap = true} or false,
		local_user and (x.project_cwd or "") ~= "" and ui.text{key = "project", "Defined in: " .. x.project_cwd, tone = "muted", wrap = true} or false,
		local_user and (x.path or "") ~= "" and ui.text{key = "file", "Source: " .. x.path, tone = "muted", wrap = true} or false,
		local_user and not x.archived and not editable and ui.text{key = "missing", "Set a main folder to edit this profile.", tone = "waiting", wrap = true} or false,
		editable and ui.row{key = "edit", gap = 6, field(st, model, "Default model", x.model),
			ui.button{key = "save", label = "Save model", on_press = deck.act("subagent_profile_set", args{model = st.drafts[model] or x.model or "", expected_hash = x.hash, expected_path = x.path})}} or false,
		local_user and ui.row{key = "actions", gap = 6, align = "center", wrap = true,
			editable and ui.button{key = "edit:" .. x.id, label = "Edit prompt & sharing", bg = "hi", fg = "text_on_accent",
				on_press = ui.intent("edit", {path = x.path})} or false,
			not x.archived and ui.button{key = "clone", label = st.panel == clone and "Cancel" or "Clone…",
				on_press = ui.intent("panel", {key = clone, target = x.scope == "project" and x.project_cwd or "global"})} or false,
			reset and ui.button{key = "reset:" .. x.id, label = confirming and "Confirm reset" or "Reset to default…",
				on_press = confirming and ui.intent("reset", {args = args{reset = true, expected_hash = x.hash, expected_path = x.path}, model = model})
					or ui.intent("reset", {path = x.path, hash = x.hash})} or false,
			confirming and ui.button{key = "cancel", label = "Cancel", on_press = ui.intent("reset")} or false,
			not x.builtin and ui.button{key = "archive:" .. x.id, label = x.archived and "Unarchive" or "Archive…",
				on_press = x.archived and deck.act("subagent_profile_archive", args{archived = false}) or ui.intent("panel", {key = key})} or false,
			not x.builtin and x.archived and ui.button{key = "purge", label = "Purge…", on_press = ui.intent("panel", {key = key})} or false} or false,
		confirming and ui.text{key = "impact", "Replace the custom prompt and settings with the built-in defaults?", tone = "waiting", wrap = true} or false,
		drawer or false}
end

return ui.component{
	id = "deckhand.settings_crew",
	state = {schema = 1, defaults = {drafts = {}, target = "global", page = "managed"}, retain = {"editing", "drafts", "page", "selected", "template", "target"}},
	select = function(v)
		local s = v.settings or {}
		local local_user = (v.client or {}).platform == "macos" and s.can_manage_tools ~= false
		local reply = local_user and (v.window or {}).last_result or {}
		return {host = (v.status or {}).host_name or "Deckhand host", rows = s.subagent_profiles or {}, local_user = local_user, edit_path = ((reply.data or {}).edit or {}).path,
			project = local_user and s.subagent_project or nil, templates = local_user and s.subagent_templates or {}, native = local_user and s.subagent_native or {}}
	end,
	render = function(p, st)
		local rows = {}
		local page = p.local_user and st.page or "managed"
		if page == "new" then rows[1] = create(p, st)
		elseif page == "native" then
			for i, x in ipairs(p.native) do rows[#rows + 1] = native(p, st, x, i) end
			if #rows == 0 then rows[1] = ui.text{key = "empty", "No native subagents found.", tone = "muted"} end
		else
			for i, x in ipairs(p.rows) do rows[#rows + 1] = profile(p, st, x, i, i == 1) end
		end
		local bulk
		if p.local_user and st.panel == "bulk" then
			local args = {archive_native = st.archive == true}
			local target, valid = destination(p, st, args)
			bulk = ui.column{key = "bulk", gap = 6, pad = 10, bg = "bg_panel",
				ui.text{key = "hint", "Copy native profiles from the selected scope. Existing Deckhand profiles are skipped.", wrap = true},
				target,
				ui.toggle{key = "archive-originals", label = "Archive originals where possible", on = st.archive, on_toggle = ui.intent("archive-native")},
				ui.button{key = "confirm-crew", label = "Adopt profiles", disabled = not valid, on_press = ui.intent("adopt-all", {args = args})}}
		end
		return ui.column{key = "crew", gap = 7,
			ui.button{key = "crew-adopt", label = bulk and "Cancel" or "Adopt all native profiles…", disabled = not p.local_user,
				on_press = ui.intent("panel", {key = "bulk", target = "global"})}, bulk or false,
			p.local_user and st.editing and (not p.edit_path or p.edit_path == st.editing) and ui.use("deckhand.tool_editor", {key = "crew-editor"}) or false,
			p.local_user and ui.row{key = "sections", gap = 5, wrap = true,
				chip("managed", "Profiles", page == "managed", ui.intent("page", {id = "managed"})),
				chip("native-files", "Native · " .. #p.native, page == "native", ui.intent("page", {id = "native"})),
				chip("new-profile", "+ New profile", page == "new", ui.intent("page", {id = "new"}))}
				or ui.row{key = "locked", gap = 6, wrap = true,
					ui.button{key = "new-locked", label = "New profile", disabled = true},
					ui.text{key = "here", "Edit at your Mac · " .. p.host, tone = "muted"}}, table.unpack(rows)}
	end,
	intents = {
		["archive-native"] = function(st) st.archive = not st.archive end,
		["adopt-all"] = function(st, a)
			st.panel, st.archive = nil, nil
			deck.actions.dispatch(deck.act("subagents_adopt_all", a.args))
		end,
		page = function(st, a) st.page, st.panel, st.reset, st.target = a.id, nil, nil, "global" end,
		select = function(st, a) st.selected, st.panel, st.reset = a.key, nil, nil end,
		panel = function(st, a)
			if st.panel == a.key then st.panel = nil else st.panel = a.key end
			st.reset, st.target, st.archive = nil, a.target or "global", nil
		end,
		template = function(st, a) st.template = a.id end,
		target = function(st, a) st.target = a.value end,
		edit = function(st, a)
			st.editing = a.path
			deck.actions.dispatch(deck.act("subagent_profiles_get", {edit_path = a.path}))
		end,
		reset = function(st, a)
			st.reset, st.reset_hash, st.panel = a.path, a.hash, nil
			if a.args then
				st.drafts[a.model] = nil
				deck.actions.dispatch(deck.act("subagent_profile_set", a.args))
			end
		end,
		input = function(st, a) st.drafts[a.key] = a.value end},
}
