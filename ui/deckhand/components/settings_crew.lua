-- Keep source identity separate from the destination, including across a live reload.
local k = ui.kit
local function field(st, key, hint, initial, id)
	return k.field{key = id or key, value = st.drafts[key] or initial or "", label = hint, on_change = ui.intent("input", {key = key})}
end

local function chip(key, label, active, action)
	return k.button{key = key, label = label, selected = active, intent = "quiet", on_press = action}
end

local function scope(x)
	if x.scope ~= "project" then return "Library" end
	return (x.project_cwd or ""):match("([^/]+)/?$") or "Project"
end

local function shadow(x, native)
	if x.pi_native_wins == nil then return false end
	return ui.badge{key = "shadow", x.pi_native_wins and "pi uses its own copy with this name" or "Name collision", tone = "waiting"}
end

-- Never silently retarget a draft when the focused project changes.
local function destination(p, st, args)
	local global = st.target == "global"
	local valid = global or (p.project ~= nil and st.target == p.project)
	args.scope, args.project_cwd = global and "global" or "project", not global and st.target or nil
	return ui.column{key = "destination", gap = 4,
		ui.row{key = "scope", gap = 4, align = "center", wrap = true,
			ui.text{key = "label", "Save to", tone = "secondary"},
			chip("target:global", "Library", global, ui.intent("target", {value = "global"})),
			p.project and chip("target:project", "This project", not global and valid, ui.intent("target", {value = p.project})) or false},
		not valid and ui.text{key = "stale", "Choose a destination for this profile.", tone = "waiting", wrap = true}
			or not global and ui.text{key = "folder", p.project, tone = "secondary", wrap = true} or false}, valid
end

local function native(p, st, x, i)
	local key = "native:" .. x.path
	local open = st.panel == key
	local copy
	if open then
		local archive = x.can_archive == true and not st.keep_source
		local args = {source_path = x.path, archive_native = archive, slug = st.drafts[key]}
		local target, valid = destination(p, st, args)
		copy = ui.column{key = "copy", gap = 8,
			ui.text{key = "hint", x.already_in_deckhand and "A profile already uses this name. Choose a new slug to keep both."
				or archive and "You can restore the original from Activity & Audit." or "Copy into Deckhand and leave the original in place.", wrap = true, tone = "secondary"},
			target,
			ui.toggle{key = "archive", label = archive and "Archive original (recommended)" or "Archive original", disabled = not x.can_archive, on = archive,
				on_toggle = ui.intent("archive-native")},
			ui.column{key = "name", gap = 8, field(st, key, "New slug (optional)", nil, "adopt-slug"),
				k.button{key = "adopt", label = "Copy profile", intent = "primary", disabled = not valid, on_press = deck.act("subagent_adopt", args)}}}
	end
	return k.card{key = key,
		ui.row{key = "head", gap = 8, wrap = true, align = "center",
			ui.text{key = "name", x.name, weight = "semibold"}, ui.badge{key = "harness", p.harness[x.harness] or "Harness", tone = "secondary"},
			ui.badge{key = "scope", scope(x), tone = "secondary"}, shadow(x, true),
			k.button{key = "adopt:" .. i, label = open and "Cancel" or "Copy into Deckhand…", on_press = ui.intent("panel", {key = key, target = x.scope == "project" and x.project_cwd or "global"})}},
		ui.text{key = "file", x.path, tone = "secondary", wrap = true}, copy or false}
end

local function profile(p, st, x)
	local key = (x.archived and "archived:" or "profile:") .. x.scope .. ":" .. (x.project_cwd or "") .. ":" .. x.id
	local model, clone = "model:" .. key, "clone:" .. key
	local role = (x.role or "") ~= "" and x.role or x.id
	local local_user = p.local_user
	local editable = local_user and not x.archived and (x.path or "") ~= ""
	local reset = editable and x.builtin and x.customized and (x.hash or "") ~= ""
	local confirming = reset and st.reset == x.path and st.reset_hash == x.hash
	local function args(t)
		t.role, t.scope, t.project_cwd = role, x.scope, x.project_cwd
		return t
	end
	local drawer
	if editable and st.panel == model then
		drawer = ui.column{key = "edit", gap = 8, field(st, model, "Default model", x.model),
			k.toolbar{key = "model-actions", label = "Edit model", justify = "end",
				k.button{key = "cancel", label = "Cancel", on_press = ui.intent("panel")},
				k.button{key = "save", label = "Save model", intent = "primary", on_press = deck.act("subagent_profile_set", args{model = st.drafts[model] or x.model or "", expected_hash = x.hash, expected_path = x.path})}}}
	elseif local_user and not x.archived and st.panel == clone then
		local a = {source_role = role, source_scope = x.scope, source_project_cwd = x.project_cwd, target_slug = st.drafts[clone]}
		local target, valid = destination(p, st, a)
		drawer = ui.column{key = "duplicate", gap = 8, target,
			ui.column{key = "name", gap = 8, field(st, clone, "New profile slug", nil, "clone-slug"),
				k.button{key = "copy", label = "Clone profile", disabled = not valid or (a.target_slug or "") == "", on_press = deck.act("subagent_profile_clone", a)}}}
	elseif local_user and not x.builtin and st.panel == key then
		drawer = k.toolbar{key = "confirm", label = "Confirm changes to " .. x.name, justify = "end",
			k.button{key = "cancel", label = "Cancel", on_press = ui.intent("panel")},
			k.button{key = "confirm-archive", intent = "danger", label = x.archived and "Confirm permanent deletion" or "Confirm archive",
				on_press = x.archived and deck.act("subagent_profile_purge", args{}) or deck.act("subagent_profile_archive", args{archived = true})}}
	end
	return k.card{key = key,
		k.toolbar{key = "actions", label = "Manage " .. x.name,
			editable and st.panel ~= model and k.button{key = "model", label = "Change model…", on_press = ui.intent("panel", {key = model})} or false,
			not x.archived and k.button{key = "clone", label = st.panel == clone and "Cancel" or "Clone…",
				on_press = ui.intent("panel", {key = clone, target = x.scope == "project" and x.project_cwd or "global"})} or false,
			reset and k.button{key = "reset:" .. x.id, label = confirming and "Confirm reset" or "Reset to default…",
				on_press = confirming and ui.intent("reset", {args = args{reset = true, expected_hash = x.hash, expected_path = x.path}, model = model})
					or ui.intent("reset", {path = x.path, hash = x.hash})} or false,
			confirming and k.button{key = "cancel", label = "Cancel", on_press = ui.intent("reset")} or false,
			not x.builtin and k.button{key = "archive:" .. x.id, intent = x.archived and "secondary" or "danger", label = x.archived and "Restore" or "Archive…",
				on_press = x.archived and deck.act("subagent_profile_archive", args{archived = false}) or ui.intent("panel", {key = key})} or false,
			not x.builtin and x.archived and k.button{key = "purge", intent = "danger", label = "Delete permanently…", on_press = ui.intent("panel", {key = key})} or false},
		confirming and ui.text{key = "impact", "Replace the custom prompt and settings with the built-in defaults?", tone = "waiting", wrap = true} or false,
		drawer or false}
end

return ui.component{
	id = "deckhand.settings_crew",
	state = {schema = 1, defaults = {drafts = {}, target = "global"}, retain = {"drafts", "target", "panel", "keep_source"}},
	select = function(v)
		local s = v.settings or {}
		local local_user = v.client.caps.local_window and s.can_manage_tools ~= false
		local harness = {}
		for _, h in ipairs((v.tools or {}).adapters or {}) do harness[h.id] = h.name end
		return {rows = s.subagent_profiles or {}, harness = harness, local_user = local_user, project = local_user and s.subagent_project or nil,
			native = local_user and s.subagent_native or {}}
	end,
	render = function(p, st, ctx)
		local at = tonumber(ctx.placement:match("^profile:(%d+):"))
		if p.local_user and at and p.rows[at] then return profile(p, st, p.rows[at]) end
		at = tonumber(ctx.placement:match("^native:(%d+):"))
		if at and p.native[at] then return native(p, st, p.native[at], at) end
		local bulk
		if p.local_user and st.panel == "bulk" then
			local args = {}
			local target, valid = destination(p, st, args)
			local can_archive = false
			for _, x in ipairs(p.native) do
				if x.can_archive == true and x.scope == args.scope and (x.scope == "global" or x.project_cwd == args.project_cwd) then
					can_archive = true
					break
				end
			end
			args.archive_native = can_archive and not st.keep_source
			bulk = ui.column{key = "bulk", gap = 8, pad = 12, bg = "bg_panel",
				ui.text{key = "hint", "Copy profiles found in harness files. Existing Deckhand profiles are skipped.", wrap = true},
				target,
				ui.toggle{key = "archive-originals", label = "Archive originals where possible", disabled = not can_archive, on = args.archive_native, on_toggle = ui.intent("archive-native")},
				k.button{key = "confirm-crew", label = "Copy profiles", disabled = not valid, on_press = ui.intent("adopt-all", {args = args})}}
		end
		return ui.column{key = "crew", gap = 12,
			k.button{key = "crew-adopt", label = bulk and "Cancel" or "Copy all found profiles…", disabled = not p.local_user,
				on_press = ui.intent("panel", {key = "bulk", target = "global"})}, bulk or false}
	end,
	intents = {
		["archive-native"] = function(st) st.keep_source = not st.keep_source end,
		["adopt-all"] = function(st, a)
			st.panel, st.keep_source = nil, nil
			deck.actions.dispatch(deck.act("subagents_adopt_all", a.args))
		end,
		panel = function(st, a)
			if st.panel == a.key then st.panel = nil else st.panel = a.key end
			st.reset, st.target, st.keep_source = nil, a.target or "global", nil
		end,
		target = function(st, a) st.target = a.value end,
		reset = function(st, a)
			st.reset, st.reset_hash, st.panel = a.path, a.hash, nil
			if a.args then
				st.drafts[a.model] = nil
				deck.actions.dispatch(deck.act("subagent_profile_set", a.args))
			end
		end,
		input = function(st, a) st.drafts[a.key] = a.value end},
}
