-- policy_set replaces a rule in full. Read its scopes and thresholds before offering
-- edits: settings.policies is a summary, not a safe write-back payload.
local KINDS = {"exact_retry_blocker", "error_streak_redirect", "command_guard"}
local RULES = {"prefer_rg_over_grep", "prefer_fd_over_find", "require_tests_before_push", "no_foreground_sleep"}
local function choices(st, key, options)
	local buttons = {}
	for _, value in ipairs(options) do
		buttons[#buttons + 1] = ui.button{key = value, label = (value:gsub("_", " ")), selected = st[key] == value,
			on_press = ui.intent("pick", {key = key, value = value})}
	end
	return ui.row{key = key, wrap = true, gap = 5, table.unpack(buttons)}
end

local function editor(st, x)
	local id, kind = x and x.id or st.id, x and x.kind or st.kind
	local key = x and x.id or "new"
	local args = {id = id, kind = kind, enabled = not x or x.enabled, rule = x and x.rule or (kind == "command_guard" and st.rule or nil),
		why = st.notes[key] or (x and x.why) or ""}
	if x then
		args.threshold, args.max_triggers_per_session = x.threshold, x.max_triggers_per_session
		args.scope_projects, args.scope_harnesses, args.scope_models = x.scope_projects, x.scope_harnesses, x.scope_models
		args.shadow_mode = x.shadow_mode
	end
	local save = deck.act("policy_set", args)
	local toggle = {}
	for k, v in pairs(args) do toggle[k] = v end
	toggle.enabled = not args.enabled
	return ui.column{key = "editor:" .. key, gap = 6, pad = 12, bg = "bg_panel", border = "line", radius = "radius.md",
		(not x) and ui.field{key = "id", value = id, placeholder = "Policy ID", on_change = ui.intent("pick", {key = "id"})} or false,
		not x and choices(st, "kind", KINDS) or false,
		not x and kind == "command_guard" and choices(st, "rule", RULES) or false,
		ui.field{key = "why", value = args.why, placeholder = "Why use this guardrail?", on_change = ui.intent("note", {id = key})},
		args.shadow_mode and ui.text{key = "shadow", "Saving keeps the existing shadow period.", tone = "muted", wrap = true} or false,
		ui.row{key = "actions", gap = 6, wrap = true,
			x and ui.toggle{key = "toggle:" .. id, label = "Enabled", on = args.enabled, on_toggle = deck.act("policy_set", toggle)} or false,
			ui.button{key = "save", label = x and "Save" or "Create policy", disabled = id == "", bg = "sel", on_press = save}}}
end

return ui.component{
	id = "deckhand.settings_policies",
	state = {schema = 1, defaults = {id = "", notes = {}, kind = KINDS[1], rule = RULES[1]}},
	select = function(v)
		local reply = (v.window or {}).last_result or {}
		return {rows = (v.settings or {}).policies or {}, local_user = (v.client or {}).platform == "macos",
			full = reply.ok and reply.command == "policy_list" and reply.data and reply.data.policies or {}}
	end,
	render = function(p, st)
		local rows, full = {}, {}
		for _, x in ipairs(p.full) do full[x.id] = x end
		for i, x in ipairs(p.rows) do
			local policy = st.editing == x.id and full[x.id] or nil
			rows[#rows + 1] = ui.column{key = "policy:" .. i, gap = 8, pad = 14, bg = "bg_panel", border = "line", radius = "radius.md",
				ui.row{key = "head", wrap = true, gap = 6,
					ui.text{key = "name", (x.name:gsub("_", " ")) .. " · " .. x.id, weight = "semibold", wrap = true},
					ui.badge{key = "state", x.enabled and "Enabled" or "Disabled", tone = x.enabled and "done" or "muted"},
					p.local_user and ui.button{key = "edit:" .. x.id, label = policy and "Cancel" or "Edit…", on_press = ui.intent("edit", {id = x.id, close = policy ~= nil})} or false},
				ui.text{key = "summary", x.summary or "", tone = "secondary", wrap = true},
				p.local_user and policy and editor(st, policy) or false}
		end
		if st.creating and p.local_user then table.insert(rows, 1, editor(st)) end
		return ui.column{key = "policies", gap = 14,
			p.local_user and ui.button{key = "new", label = st.creating and "Cancel" or "New policy", icon = not st.creating and "plus" or nil,
				on_press = ui.intent("new")} or ui.text{key = "here", "Only you, at this Mac", tone = "muted"}, table.unpack(rows)}
	end,
	intents = {
		new = function(st) st.creating, st.editing = not st.creating, nil end,
		edit = function(st, a)
			st.creating, st.editing = false, nil
			if not a.close then
				st.editing = a.id
				deck.actions.dispatch(deck.act("policy_list", {}))
			end
		end,
		pick = function(st, a) st[a.key] = a.value end,
		note = function(st, a) st.notes[a.id] = a.value end,
	},
}
