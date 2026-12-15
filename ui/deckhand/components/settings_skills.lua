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
	local checks = {}
	if verified and p.project and result.checks_digest then
		for _, argv in ipairs(result.checks or {}) do checks[#checks + 1] = table.concat(argv, " ") end
	end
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
			not native and ui.button{key = "verify:" .. x.id, label = "Verify", on_press = deck.act("skill_verify", {name = x.name, project_root = p.project})} or false,
			purge and ui.button{key = "remove", label = st.purge == x.id and "Confirm permanent deletion" or "Purge…",
				on_press = st.purge == x.id and deck.act("skill_purge", a) or ui.intent("purge", {id = x.id})}
				or confirming and ui.button{key = "confirm_remove", label = "Confirm remove", on_press = ui.intent("remove", {args = remove})}
				or ui.button{key = "remove", label = "Remove", on_press = ui.intent("remove", {id = target, version = x.version})},
			confirming and ui.button{key = "cancel", label = "Cancel", on_press = ui.intent("remove")} or false} or false,
		adopting and ui.text{key = "preview", (result.conflict and "Conflict: " or "Copy to ") .. (result.dest_path or result.slug or x.name) .. " · " .. (result.file_count or 1) .. " files", wrap = true} or false,
		#checks > 0 and ui.column{key = "checks", gap = 6,
			ui.text{key = "commands", table.concat(checks, "\n"), wrap = true},
			ui.text{key = "warning", "Runs as you in a temporary checkout of " .. p.project .. " with access to your home and network. Not sandboxed.", tone = "waiting", wrap = true},
			ui.button{key = "run-checks", label = "Run checks", disabled = result.status == "running",
				on_press = deck.act("skill_verify", {name = x.name, project_root = p.project, run_checks = true, confirm_digest = result.checks_digest})}} or false,
		verified and ui.text{key = "verify-result", (result.lint_ok and "Lint passed" or "Lint failed") .. " · " .. (result.status or "") .. " · Missing commands: " .. #(result.commands_missing or {}), wrap = true} or false}
end

return ui.component{
	id = "deckhand.settings_skills",
	state = {schema = 1, defaults = {name = "", description = "", body = ""}, retain = {"name", "description", "body", "editing"}},
	select = function(v)
		local local_user = (v.client or {}).platform == "macos"
		local safety = (v.atlas or {}).safety or {}
		local result = local_user and (v.window or {}).last_result or {}
		local edit = (result.data or {}).edit
		return {rows = (v.settings or {}).skills or {}, local_user = local_user and (v.settings or {}).can_manage_tools ~= false,
			strict = safety.atlas_learns and not safety.learning_paused and safety.dial_atlas_skills == "strict",
			agent_write = ((v.status or {}).allowed or {}).skill_write, host = (v.status or {}).host_name or "Deckhand host", result = result, edit = edit, project = local_user and (v.settings or {}).subagent_project or nil,
			backups = ((v.atlas or {}).log or {}).adoptions or {}}
	end,
	render = function(p, st)
		local rows = {}
		if p.local_user and st.editing and (not p.edit or p.edit.path == st.editing) then rows[1] = ui.use("deckhand.tool_editor", {key = "skill-editor"}) end
		for i, x in ipairs(p.rows) do rows[#rows + 1] = skill(p, st, x, i) end
		local data = p.result.command == "skills_adopt_all" and p.result.ok and p.result.data or {}
		local preview = p.local_user and data.dry_run and data.digest
		local names = {}
		for _, item in ipairs(data.items or {}) do names[#names + 1] = item.slug end
		for _, a in ipairs(p.backups) do
			if not a.restored and (a.kind == "skill_removed" or a.kind == "native_skill_removed") then
				local confirm = p.local_user and st.backup == a.id
				rows[#rows + 1] = ui.row{key = "removed:" .. a.id, align = "center", gap = 6, wrap = true,
					ui.text{key = "name", "Removed · " .. a.name, w = "grow", wrap = true},
					ui.button{key = "restore", label = "Restore", disabled = not p.local_user, on_press = deck.act("adoption_restore", {id = a.id})},
					ui.button{key = "delete-backup", label = confirm and "Cancel" or "Delete permanently…", disabled = not p.local_user,
						on_press = ui.intent("backup", {id = a.id})},
					confirm and ui.button{key = "confirm-delete", label = "Delete backup forever", on_press = ui.intent("backup", {confirm = a.id})} or false}
			end
		end
		return ui.column{key = "skills", gap = 10,
			ui.row{key = "bulk", gap = 6, wrap = true,
				ui.button{key = "skills-adopt", label = "Preview adopting all skills…", disabled = not p.local_user,
					on_press = p.local_user and deck.act("skills_adopt_all", {}) or nil},
				ui.button{key = "sync-assets", label = st.trust and "Cancel" or "Sync updated files…", disabled = not p.local_user, on_press = ui.intent("trust")}},
			p.local_user and st.trust and ui.row{key = "trust", gap = 6, wrap = true,
				ui.text{key = "scope", "Trust changed sibling files for all non-archived skills and sync them to harnesses?", w = "grow", wrap = true},
				ui.button{key = "confirm-sync", label = "Trust all updated files", on_press = ui.intent("trust", {confirm = true})}} or false,
			preview and ui.column{key = "preview-all", gap = 6,
				ui.text{key = "names", "To copy: " .. (#names == 0 and "None" or table.concat(names, ", ")) .. " · " .. #(data.skipped or {}) .. " skipped", wrap = true},
				ui.toggle{key = "archive-originals", label = "Archive originals where possible", on = st.archive == preview, on_toggle = ui.intent("archive", {id = preview})},
				ui.button{key = "confirm-adopt", label = "Adopt listed skills", disabled = #names == 0,
					on_press = deck.act("skills_adopt_all", {expected_digest = preview, archive_source = st.archive == preview, cleanup_symlinks = st.archive == preview})}} or false,
			(p.local_user or p.agent_write) and ui.column{key = "create", gap = 6,
				p.agent_write and ui.text{key = "here", "Saved as an agent write", tone = "muted"} or false,
				ui.field{key = "name", value = st.name, placeholder = "Skill name", on_change = ui.intent("input", {key = "name"})},
				ui.field{key = "description", value = st.description, placeholder = "Description", on_change = ui.intent("input", {key = "description"})},
				ui.field{key = "body", value = st.body, placeholder = "Markdown steps and Error Recovery", wrap = true, h = 108, on_change = ui.intent("input", {key = "body"})},
				ui.button{key = "create", label = "Create skill", bg = "sel", disabled = st.name == "" or st.description == "" or st.body == "",
					on_press = deck.act("skill_write", {op = "add", name = st.name, description = st.description, body = st.body})}}
				or ui.row{key = "locked", gap = 6, wrap = true,
					ui.button{key = "create", label = "Create skill", disabled = true},
					ui.text{key = "here", p.agent_write == false and (p.strict and "Strict Safety Dial: approve skill writes at your Mac" or "Agent memory is off") or "Edit at your Mac · " .. p.host, tone = "muted", wrap = true}}, table.unpack(rows)}
	end,
	intents = {
		trust = function(st, a)
			if st.trust and a.confirm then deck.actions.dispatch(deck.act("skills_trust_all", {})) end
			st.trust = not st.trust
		end,
		archive = function(st, a) st.archive = st.archive ~= a.id and a.id or nil end,
		backup = function(st, a)
			if a.confirm and st.backup == a.confirm then deck.actions.dispatch(deck.act("adoption_purge", {id = a.confirm})) end
			st.backup = st.backup ~= a.id and a.id or nil
		end,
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
