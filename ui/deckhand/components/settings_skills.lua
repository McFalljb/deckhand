-- Native skills remain harness-owned until a digest-checked adoption. Managed
-- skills use the projected version for archive, restore, graduation and removal.
local k = ui.kit
local function adoption(p, st, r)
	local seq = p.result.seq or 0
	if r.conflict then
		local name = st.name_seq == seq and st.adopt_name or r.slug:sub(1, 55) .. "-imported"
		return ui.column{key = "conflict", gap = 8,
			ui.text{key = "taken", r.slug .. " is taken. Choose a different name.", tone = "waiting", wrap = true},
			k.field{key = "adopt-name", value = name, label = "New skill name", on_change = ui.intent("adopt_name", {seq = seq})},
			k.button{key = "preview-name", label = "Preview new name", disabled = name == r.slug or not name:match("^[a-z0-9][a-z0-9_-]*$") or #name > 64,
				on_press = deck.act("skill_adopt", {source_path = r.source_path, name = name})}}
	end
	-- Only the previewed slug may be confirmed. Scope and archival belong to this preview.
	local projects = st.scope_seq == seq and st.projects or nil
	local archive = r.can_archive == true and st.archive_seq == seq
	local rows, selected, current, count = {}, {}, nil, 0
	for _, path in ipairs(projects or {}) do selected[path] = true end
	for _, item in ipairs(p.projects) do
		if item.id == p.focused then current = item.cwd end
		if selected[item.cwd] then count = count + 1 end
		rows[#rows + 1] = k.button{key = "project:" .. item.id, label = item.label, selected = selected[item.cwd] == true,
			on_press = ui.intent("scope", {seq = seq, path = item.cwd})}
	end
	-- An empty or moved selection must not silently become global.
	local ready = not projects or (count > 0 and count == #projects)
	return ui.column{key = "preview", gap = 8,
		ui.text{key = "dest", "Copy to " .. r.slug .. " · " .. (r.file_count or 0) .. " sibling files", wrap = true},
		ui.row{key = "scope", gap = 8, wrap = true,
			k.button{key = "all-projects", label = "All projects", selected = not projects, on_press = ui.intent("scope", {seq = seq})},
			current and k.button{key = "only", label = "Only current project", on_press = ui.intent("scope", {seq = seq, only = current})} or false},
		#rows > 0 and ui.row{key = "projects", gap = 8, wrap = true, table.unpack(rows)} or false,
		ui.toggle{key = "archive", label = "Archive native copy and clean up symlinks", disabled = not r.can_archive, on = archive,
			on_toggle = ui.intent("archive_source", {seq = seq})},
		not ready and ui.text{key = "scope-warning", "Choose available projects or reset to All projects.", tone = "waiting", wrap = true} or false,
		k.button{key = "confirm", label = "Confirm adoption", disabled = not ready,
			on_press = ready and deck.act("skill_adopt", {source_path = r.source_path, name = r.slug, projects = projects and table.concat(projects, ",") or "",
				archive_source = archive, cleanup_symlinks = archive, expected_digest = r.digest}) or nil}}
end

local function skill(p, st, x, i)
	local native = x.source == "native"
	local archived = x.status == "archived"
	local a = {name = x.name, expected_version = x.version}
	local reply = p.result
	local result = reply.ok and reply.data or {}
	local can_adopt = native and p.can_adopt and (x.path or "") ~= ""
	local adopting = can_adopt and reply.command == "skill_adopt" and result.dry_run and result.source_path == x.path and (result.digest or "") ~= ""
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
	local expanded = st.actions == target and target ~= nil
	local confirming = not purge and target and st.remove == target and st.remove_version == x.version
	return k.card{key = "skill:" .. i,
		ui.row{key = "head", gap = 8, wrap = true, align = "center",
			ui.text{key = "name", x.name, weight = "medium", wrap = true}, ui.badge{key = "scope", x.scope or "global", tone = "secondary"},
			ui.badge{key = "harness", (x.harness or "") ~= "" and x.harness or "All harnesses", tone = "secondary"},
			ui.badge{key = "trust", x.trusted and "Trusted" or "Needs review", tone = x.trusted and "done" or "waiting"},
			ui.badge{key = "status", x.status or (native and "Native" or x.enabled and "Enabled" or "Disabled"), tone = "secondary"}},
		(x.description or "") ~= "" and ui.text{key = "summary", x.description, tone = "secondary", wrap = true} or false,
		p.local_user and not native and ui.text{key = "sharing-projects", "Projects: " .. (x.scope_invalid and "Scope unreadable" or #(x.projects or {}) > 0 and table.concat(x.projects, ", ") or "All projects"), wrap = true} or false,
		p.local_user and k.toolbar{key = "main", label = "Manage " .. x.name,
			not native and not archived and x.path and x.path ~= "" and k.button{key = "edit:" .. x.id, label = "Edit skill & sharing",
				on_press = ui.intent("edit", {path = x.path})} or false,
			not native and ui.toggle{key = "enable", label = "Enabled", on = x.enabled, on_toggle = toggle} or false,
			k.button{key = "options:" .. i, label = "More actions", intent = "quiet", icon = expanded and "chevron_down" or "chevron_right", on_press = ui.intent("options", {id = target})}} or false,
		p.local_user and expanded and k.toolbar{key = "actions", label = "Advanced actions for " .. x.name,
			not native and not x.trusted and k.button{key = "trust", label = "Trust assets", on_press = deck.act("skill_trust_assets", {name = x.name})} or false,
			not native and k.button{key = "verify:" .. x.id, label = "Verify", on_press = deck.act("skill_verify", {name = x.name, project_root = p.project})} or false,
			purge and k.button{key = "remove", intent = "danger", label = st.purge == x.id and "Confirm permanent deletion" or "Purge…",
				on_press = st.purge == x.id and deck.act("skill_purge", a) or ui.intent("purge", {id = x.id})}
				or confirming and k.button{key = "confirm_remove", label = "Confirm remove", intent = "danger", on_press = ui.intent("remove", {args = remove})}
				or k.button{key = "remove", label = "Remove…", intent = "danger", on_press = ui.intent("remove", {id = target, version = x.version})},
			confirming and k.button{key = "cancel", label = "Cancel", on_press = ui.intent("remove")} or false} or false,
		native and not adopting and k.button{key = "adopt", label = "Adopt…", disabled = not can_adopt,
			on_press = can_adopt and deck.act("skill_adopt", {source_path = x.path}) or nil} or false,
		adopting and adoption(p, st, result) or false,
		#checks > 0 and ui.column{key = "checks", gap = 8,
			ui.text{key = "commands", table.concat(checks, "\n"), wrap = true},
			ui.text{key = "warning", "Runs as you in a temporary checkout of " .. p.project .. " with access to your home and network. Not sandboxed.", tone = "waiting", wrap = true},
			k.button{key = "run-checks", label = "Run checks", disabled = result.status == "running",
				on_press = deck.act("skill_verify", {name = x.name, project_root = p.project, run_checks = true, confirm_digest = result.checks_digest})}} or false,
		verified and ui.text{key = "verify-result", (result.lint_ok and "Lint passed" or "Lint failed") .. " · " .. (result.status or "") .. " · Missing commands: " .. #(result.commands_missing or {}), wrap = true} or false}
end

return ui.component{
	id = "deckhand.settings_skills",
	state = {schema = 1, defaults = {name = "", description = "", body = ""}, retain = {"name", "description", "body", "editing", "creating", "actions"}},
	select = function(v)
		local client = v.client or {}
		local local_window = (client.caps or {}).local_window
		if local_window == nil then local_window = client.platform == "macos" end
		local local_user = local_window
		local safety = (v.atlas or {}).safety or {}
		local result = local_user and (v.window or {}).last_result or {}
		local edit = (result.data or {}).edit
		local manage = local_user and (v.settings or {}).can_manage_tools ~= false
		local can_adopt = manage and ((v.status or {}).allowed or {}).skill_adopt ~= false
		local workspaces, projects = v.workspaces or {}, {}
		if can_adopt and result.command == "skill_adopt" then
			for _, x in ipairs(workspaces.items or {}) do
				-- Skill scope is CSV. A comma must never turn one folder into two projects.
				if x.machine == 0 and x.group ~= "chats" and not x.missing and (x.cwd or ""):match("^/.") and not x.cwd:find(",") and not x.cwd:match("%s$") then
					projects[#projects + 1] = x
				end
			end
		end
		return {rows = (v.settings or {}).skills or {}, local_user = manage, can_adopt = can_adopt, projects = projects, focused = workspaces.selected,
			strict = safety.atlas_learns and safety.dial_atlas_skills == "strict",
			agent_write = ((v.status or {}).allowed or {}).skill_write, host = (v.status or {}).host_name or "Deckhand host", result = result, edit = edit, project = local_user and (v.settings or {}).subagent_project or nil,
			backups = ((v.atlas or {}).log or {}).adoptions or {}}
	end,
	render = function(p, st)
		local rows = {}
		if p.local_user and st.editing and (not p.edit or p.edit.path == st.editing) then rows[1] = ui.use("deckhand.tool_editor", {key = "skill-editor:" .. st.editing:gsub("%%", "%%25"):gsub("/", "%%2F")}) end
		for i, x in ipairs(p.rows) do rows[#rows + 1] = skill(p, st, x, i) end
		if #p.rows == 0 then rows[#rows + 1] = k.feedback{key = "empty", kind = "empty", label = "No installed skills"} end
		local data = p.result.command == "skills_adopt_all" and p.result.ok and p.result.data or {}
		local preview = p.local_user and data.dry_run and data.digest
		local names = {}
		for _, item in ipairs(data.items or {}) do names[#names + 1] = item.slug end
		for _, a in ipairs(p.backups) do
			if not a.restored and (a.kind == "skill_removed" or a.kind == "native_skill_removed") then
				local confirm = p.local_user and st.backup == a.id
				rows[#rows + 1] = ui.row{key = "removed:" .. a.id, align = "center", gap = 8, wrap = true,
					ui.text{key = "name", "Removed · " .. a.name, w = "grow", wrap = true},
					k.button{key = "restore", label = "Restore", disabled = not p.local_user, on_press = deck.act("adoption_restore", {id = a.id})},
					k.button{key = "delete-backup", label = confirm and "Cancel" or "Delete permanently…", disabled = not p.local_user,
						on_press = ui.intent("backup", {id = a.id})},
					confirm and k.button{key = "confirm-delete", label = "Delete backup forever", on_press = ui.intent("backup", {confirm = a.id})} or false}
			end
		end
		local can_create = p.local_user or p.agent_write
		local create = can_create and st.creating
		return ui.column{key = "skills", gap = 12,
			ui.text{key = "purpose", "Manage the skills available to your agents and where they’re shared.", tone = "secondary", wrap = true},
			k.section{key = "installed", label = "Installed skills", count = #p.rows,
				action = can_create and k.button{key = "new-skill", label = create and "Cancel" or "New skill…", on_press = ui.intent("create")} or nil},
			not p.can_adopt and (p.agent_write ~= nil or p.local_user) and ui.text{key = "here", "Edit at your Mac · " .. p.host, tone = "secondary", wrap = true} or false,
			create and k.card{key = "create",
				p.agent_write and ui.text{key = "here", "Saved as an agent write", tone = "secondary"} or false,
				k.field{key = "name", value = st.name, label = "Skill name", on_change = ui.intent("input", {key = "name"})},
				k.field{key = "description", value = st.description, label = "Description", on_change = ui.intent("input", {key = "description"})},
				k.field{key = "body", value = st.body, label = "Markdown steps and Error Recovery", wrap = true, h = 108, on_change = ui.intent("input", {key = "body"})},
				k.button{key = "create", label = "Create skill", intent = "primary", disabled = st.name == "" or st.description == "" or st.body == "",
					on_press = deck.act("skill_write", {op = "add", name = st.name, description = st.description, body = st.body})}} or false,
			ui.column{key = "list", gap = 12, table.unpack(rows)},
			p.local_user and p.result.ok == false and (p.result.command or ""):match("^skill") and k.feedback{key = "error", kind = "error", label = "Couldn’t update skills", detail = p.result.error} or false,
			k.toolbar{key = "bulk", label = "All skills",
				k.button{key = "skills-adopt", label = "Preview adopting all skills…", disabled = not p.local_user,
					on_press = p.local_user and deck.act("skills_adopt_all", {}) or nil},
				k.button{key = "sync-assets", label = st.trust and "Cancel" or "Sync updated files…", disabled = not p.local_user, on_press = ui.intent("trust")}},
			p.local_user and st.trust and ui.row{key = "trust", gap = 8, wrap = true,
				ui.text{key = "scope", "Trust changed sibling files for all non-archived skills and sync them to harnesses?", w = "grow", wrap = true},
				k.button{key = "confirm-sync", label = "Trust all updated files", on_press = ui.intent("trust", {confirm = true})}} or false,
			preview and ui.column{key = "preview-all", gap = 8,
				ui.text{key = "names", "To copy: " .. (#names == 0 and "None" or table.concat(names, ", ")) .. " · " .. #(data.skipped or {}) .. " skipped", wrap = true},
				ui.toggle{key = "archive-originals", label = "Archive originals where possible", on = st.archive == preview, on_toggle = ui.intent("archive", {id = preview})},
				k.button{key = "confirm-adopt", label = "Adopt listed skills", disabled = #names == 0,
					on_press = deck.act("skills_adopt_all", {expected_digest = preview, archive_source = st.archive == preview, cleanup_symlinks = st.archive == preview})}} or false,
			not can_create and ui.row{key = "locked", gap = 8, wrap = true,
					k.button{key = "create", label = "Create skill", disabled = true},
					ui.text{key = "here", p.agent_write == false and (p.strict and "Strict Safety Dial: approve skill writes at your Mac" or "Agent memory is off") or "Edit at your Mac · " .. p.host, tone = "secondary", wrap = true}} or false}
	end,
	intents = {
		create = function(st) st.creating = not st.creating end,
		options = function(st, a)
			st.actions, st.remove, st.purge = st.actions ~= a.id and a.id or nil, nil, nil
		end,
		trust = function(st, a)
			if st.trust and a.confirm then deck.actions.dispatch(deck.act("skills_trust_all", {})) end
			st.trust = not st.trust
		end,
		archive = function(st, a) st.archive = st.archive ~= a.id and a.id or nil end,
		archive_source = function(st, a) st.archive_seq = st.archive_seq ~= a.seq and a.seq or nil end,
		adopt_name = function(st, a) st.name_seq, st.adopt_name = a.seq, a.value end,
		scope = function(st, a)
			if st.scope_seq ~= a.seq then st.scope_seq, st.projects = a.seq, nil end
			if not a.path then st.projects = a.only and {a.only} or nil; return end
			st.projects = st.projects or {}
			for i, path in ipairs(st.projects) do if path == a.path then table.remove(st.projects, i); return end end
			table.insert(st.projects, a.path)
		end,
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
