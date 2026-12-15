-- Native skills remain harness-owned until a digest-checked adoption. Managed
-- skills use the projected version for archive, restore, graduation and removal.
local function skill(p, st, x, i)
	local native = x.source == "native"
	local archived = x.status == "archived"
	local a = {name = x.name, expected_version = x.version}
	local reply = p.result
	local result = reply.ok and reply.data or {}
	local adopting = native and reply.command == "skill_adopt" and result.dry_run and result.source_path == x.path and result.digest
	local verified = not native and reply.command == "skill_verify" and result.name == x.name
	local toggle
	if x.enabled or archived then
		toggle = deck.act("skill_write", {op = archived and "unarchive" or "archive", name = x.name, expected_version = x.version})
	else toggle = deck.act("skill_graduate", a) end
	local remove = native and {kind = "native", source_path = x.path} or {kind = "deckhand", name = x.name, expected_version = x.version}
	local purge = archived and not native
	local target = native and x.path or x.id
	local confirming = not purge and target and st.remove == target and st.remove_version == x.version
	return ui.column{key = "skill:" .. i, pad = 12, gap = 8, bg = "bg_panel", border = "line", radius = "radius.md",
		ui.row{key = "head", gap = 6, wrap = true, align = "center",
			ui.text{key = "name", x.name, weight = "semibold"}, ui.badge{key = "scope", x.scope or "global", tone = "secondary"},
			ui.badge{key = "harness", (x.harness or "") ~= "" and x.harness or "All harnesses", tone = "muted"},
			ui.badge{key = "trust", x.trusted and "Trusted" or "Needs review", tone = x.trusted and "done" or "waiting"},
			ui.badge{key = "status", x.status or "Native", tone = "muted"}},
		p.local_user and not native and ui.text{key = "sharing-projects", "Projects: " .. (x.scope_invalid and "Scope unreadable" or #(x.projects or {}) > 0 and table.concat(x.projects, ", ") or "All projects"), wrap = true} or false,
		p.local_user and ui.row{key = "actions", gap = 6, wrap = true,
			not native and not archived and x.path and x.path ~= "" and ui.button{key = "edit:" .. x.id, label = "Edit skill & sharing", bg = "hi", fg = "text_on_accent",
				on_press = ui.intent("edit", {path = x.path})} or false,
			native and x.path and ui.button{key = "adopt", label = adopting and "Confirm adoption" or "Adopt…", disabled = adopting and result.conflict or false,
				on_press = deck.act("skill_adopt", {source_path = x.path, expected_digest = adopting or nil})} or false,
			not native and ui.toggle{key = "enable", label = "Enabled", on = x.enabled, on_toggle = toggle} or false,
			not native and not x.trusted and ui.button{key = "trust", label = "Trust assets", on_press = deck.act("skill_trust_assets", {name = x.name})} or false,
			not native and ui.button{key = "verify:" .. x.id, label = "Verify", on_press = deck.act("skill_verify", {name = x.name})} or false,
			purge and ui.button{key = "remove", label = st.purge == x.id and "Confirm permanent deletion" or "Purge…",
				on_press = st.purge == x.id and deck.act("skill_purge", a) or ui.intent("purge", {id = x.id})}
				or confirming and ui.button{key = "confirm_remove", label = "Confirm remove", on_press = ui.intent("remove", {args = remove})}
				or ui.button{key = "remove", label = "Remove", on_press = ui.intent("remove", {id = target, version = x.version})},
			confirming and ui.button{key = "cancel", label = "Cancel", on_press = ui.intent("remove")} or false} or false,
		adopting and ui.text{key = "preview", (result.conflict and "Conflict: " or "Copy to ") .. (result.dest_path or result.slug or x.name) .. " · " .. (result.file_count or 1) .. " files", wrap = true} or false,
		verified and ui.text{key = "verify-result", (result.lint_ok and "Lint passed" or "Lint failed") .. " · " .. (result.status or "") .. " · Missing commands: " .. #(result.commands_missing or {}), wrap = true} or false}
end

return ui.component{
	id = "deckhand.settings_skills",
	state = {schema = 1, defaults = {name = "", description = "", body = ""}, retain = {"name", "description", "body", "editing"}},
	select = function(v)
		local local_user = (v.client or {}).platform == "macos"
		local result = local_user and (v.window or {}).last_result or {}
		local edit = (result.data or {}).edit
		return {rows = (v.settings or {}).skills or {}, local_user = local_user, result = result, edit = edit}
	end,
	render = function(p, st)
		local rows = {}
		if p.local_user and st.editing and (not p.edit or p.edit.path == st.editing) then rows[1] = ui.use("deckhand.tool_editor", {key = "skill-editor"}) end
		for i, x in ipairs(p.rows) do rows[#rows + 1] = skill(p, st, x, i) end
		return ui.column{key = "skills", gap = 10,
			p.local_user and ui.column{key = "create", gap = 6,
				ui.field{key = "name", value = st.name, placeholder = "Skill name", on_change = ui.intent("input", {key = "name"})},
				ui.field{key = "description", value = st.description, placeholder = "Description", on_change = ui.intent("input", {key = "description"})},
				ui.field{key = "body", value = st.body, placeholder = "Markdown steps and Error Recovery", wrap = true, h = 108, on_change = ui.intent("input", {key = "body"})},
				ui.button{key = "create", label = "Create skill", bg = "sel", disabled = st.name == "" or st.description == "" or st.body == "",
					on_press = deck.act("skill_write", {op = "add", name = st.name, description = st.description, body = st.body})}}
				or ui.text{key = "here", "Only you, at this Mac", tone = "muted"}, table.unpack(rows)}
	end,
	intents = {
		edit = function(st, a)
			st.editing = a.path
			deck.actions.dispatch(deck.act("skill_list", {edit_path = a.path}))
		end,
		input = function(st, a) st[a.key] = a.value end,
		purge = function(st, a) st.purge = a.id end,
		remove = function(st, a)
			st.remove, st.remove_version = a.id, a.version
			if a.args then deck.actions.dispatch(deck.act("skill_remove", a.args)) end
		end,
	},
}
