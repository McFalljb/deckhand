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
		ui.toggle{key = "archive", label = "Archive original and clean up symlinks", disabled = not r.can_archive, on = archive,
			on_toggle = ui.intent("archive_source", {seq = seq})},
		not ready and ui.text{key = "scope-warning", "Choose available projects or reset to All projects.", tone = "waiting", wrap = true} or false,
		k.button{key = "confirm", label = "Confirm copy", disabled = not ready,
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
	local confirming = not purge and target and st.remove == target and st.remove_version == x.version
	local manage = p.local_user
	-- Each concern is its own row: whether harnesses use it, checks, copying it in, removal.
	local state = manage and not native and k.setting{key = "state", label = archived and "Archived" or x.enabled and "Active" or "Not active yet", pad = {8, 12}, min_h = 48,
		desc = archived and "Harnesses no longer get it." or x.enabled and "Harnesses get it where it applies." or "Harnesses get it once it’s active.",
		control = k.button{key = "enable", dense = true, label = archived and "Restore" or x.enabled and (st.archive_id == x.id and "Confirm archive" or "Archive…") or "Activate",
			on_press = x.enabled and not archived and st.archive_id ~= x.id and ui.intent("archive_one", {id = x.id}) or toggle}} or false
	local check = manage and not native and k.setting{key = "check", label = "Checks", desc = "Lint it and list the commands its checks run.", pad = {8, 12}, min_h = 48,
		control = ui.row{key = "controls", gap = 8, wrap = true, align = "center",
			not x.trusted and k.button{key = "trust", label = "Trust changed files…", dense = true, on_press = deck.act("skill_trust_assets", {name = x.name})} or false,
			k.button{key = "verify:" .. x.id, label = "Verify", dense = true, on_press = deck.act("skill_verify", {name = x.name, project_root = p.project})}}} or false
	local copy = native and k.setting{key = "copy", label = "Copy into Deckhand", pad = {8, 12}, min_h = 48,
		desc = "Deckhand manages the copy and shares it with every harness.",
		control = not adopting and k.button{key = "adopt", label = "Copy into Deckhand…", dense = true, disabled = not can_adopt,
			on_press = can_adopt and deck.act("skill_adopt", {source_path = x.path}) or nil} or nil,
		extra = adopting and ui.column{key = "adoption", w = "grow", gap = 8, pad = 12, bg = "bg_field", border = "border", radius = "radius.md", adoption(p, st, result)} or nil} or false
	local removal = manage and k.setting{key = "removal", pad = {8, 12}, min_h = 48,
		label = purge and "Delete permanently" or "Remove",
		desc = purge and "Deletes the archived skill and its files." or native and "Deletes the harness’s own copy." or "Removes it from Deckhand. Restore it from Archived or removed.",
		control = ui.row{key = "actions", gap = 8, wrap = true, align = "center", role = "toolbar", label = "Remove " .. x.name,
			purge and k.button{key = "remove", intent = "danger", dense = true, label = st.purge == x.id and "Confirm permanent deletion" or "Delete permanently…",
				on_press = st.purge == x.id and deck.act("skill_purge", a) or ui.intent("purge", {id = x.id})}
				or confirming and k.button{key = "confirm_remove", label = "Confirm remove", intent = "danger", dense = true, on_press = ui.intent("remove", {args = remove})}
				or k.button{key = "remove", label = "Remove…", intent = "danger", dense = true, on_press = ui.intent("remove", {id = target, version = x.version})},
			confirming and k.button{key = "cancel", label = "Cancel", dense = true, on_press = ui.intent("remove")} or false}} or false
	local results = (#checks > 0 or verified) and ui.column{key = "results", w = "grow", gap = 8, pad = {10, 12},
		#checks > 0 and ui.column{key = "checks", w = "grow", gap = 8,
			ui.text{key = "commands", table.concat(checks, "\n"), code = true, wrap = true},
			ui.text{key = "warning", "Runs as you in a temporary checkout of " .. p.project .. " with access to your home and network. Not sandboxed.", fg = "waiting", wrap = true},
			k.button{key = "run-checks", label = "Run checks", dense = true, disabled = result.status == "running",
				on_press = deck.act("skill_verify", {name = x.name, project_root = p.project, run_checks = true, confirm_digest = result.checks_digest})}} or false,
		verified and ui.text{key = "verify-result", (result.lint_ok and "Lint passed" or "Lint failed") .. " · " .. (result.status or "") .. " · Missing commands: " .. #(result.commands_missing or {}),
			fg = result.lint_ok and "done" or "error", wrap = true} or false} or false
	return k.group{key = "skill:" .. i, state, check, results, copy, removal}
end

-- A removed skill: its name and Restore first; deleting the backup is a separate, confirmed step.
local function removed(p, st, a)
	local confirm = p.local_user and st.backup == a.id
	return ui.row{key = "removed:" .. a.id, w = "grow", align = "center", gap = 8, wrap = true, min_h = 44, pad = {6, 8},
		ui.icon{key = "icon", name = "mark_exited", fg = "text_secondary"},
		ui.column{key = "copy", w = "grow", min_w = 120, gap = 2,
			ui.text{key = "name", a.name, wrap = true},
			ui.text{key = "state", "Removed · a backup can be restored", size = "caption", fg = "text_secondary", wrap = true}},
		k.button{key = "restore", label = "Restore", dense = true, disabled = not p.local_user, on_press = deck.act("adoption_restore", {id = a.id})},
		k.button{key = "delete-backup", label = confirm and "Cancel" or "Delete permanently…", intent = confirm and "secondary" or "quiet", dense = true, disabled = not p.local_user,
			on_press = ui.intent("backup", {id = a.id})},
		confirm and k.button{key = "confirm-delete", label = "Delete backup forever", intent = "danger", dense = true, on_press = ui.intent("backup", {confirm = a.id})} or false}
end

return ui.component{
	id = "deckhand.settings_skills",
	state = {schema = 1, defaults = {name = "", description = "", body = ""}, retain = {"name", "description", "body", "creating", "actions"}},
	select = function(v)
		local client = v.client or {}
		local local_window = (client.caps or {}).local_window
		if local_window == nil then local_window = client.platform == "macos" end
		local local_user = local_window
		local safety = (v.atlas or {}).safety or {}
		local result = local_user and (v.window or {}).last_result or {}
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
			agent_write = ((v.status or {}).allowed or {}).skill_write, host = (v.status or {}).host_name or "Deckhand host", result = result, project = local_user and (v.settings or {}).subagent_project or nil,
			backups = ((v.atlas or {}).log or {}).adoptions or {}}
	end,
	render = function(p, st, ctx)
		local at = tonumber(ctx.placement:match("^skill:(%d+):"))
		if at and p.rows[at] then return skill(p, st, p.rows[at], at) end
		local bulk, backups, web = ctx.placement == "bulk-skills", ctx.placement == "backups", ctx.placement == "web-skill"
		local rows = {}
		if not bulk and not backups and not web then
			for i, x in ipairs(p.rows) do if x.source == "native" then rows[#rows + 1] = skill(p, st, x, i) end end
		end
		local data = p.result.command == "skills_adopt_all" and p.result.ok and p.result.data or {}
		local preview = p.local_user and data.dry_run and data.digest
		local names = {}
		for _, item in ipairs(data.items or {}) do names[#names + 1] = item.slug end
		for _, a in ipairs(not bulk and not web and p.backups or {}) do
			if not a.restored and (a.kind == "skill_removed" or a.kind == "native_skill_removed") then rows[#rows + 1] = removed(p, st, a) end
		end
		if backups then return ui.column{key = "list", w = "grow", gap = 2, table.unpack(rows)} end
		local can_create = not bulk and (p.local_user or p.agent_write)
		local create = can_create and st.creating
		-- Installed skills first; a new skill is its own form below them; bulk copying and trust
		-- are separate rows after that.
		return ui.column{key = "skills", w = "grow", gap = 16,
			not bulk and k.section{key = "installed", label = "Skills",
				action = can_create and k.button{key = "new-skill", label = create and "Cancel" or "New skill…", icon = not create and "plus" or nil, on_press = ui.intent("create")} or nil} or false,
			not bulk and not web and not p.can_adopt and (p.agent_write ~= nil or p.local_user) and ui.text{key = "here", "Edit at your Mac · " .. p.host, fg = "text_secondary", wrap = true} or false,
			#rows > 0 and ui.column{key = "list", w = "grow", gap = 12, table.unpack(rows)} or false,
			create and k.group{key = "create", label = "New skill",
				ui.column{key = "fields", w = "grow", gap = 12, pad = {12, 16},
					p.agent_write and ui.text{key = "here", "Saved as an agent write", fg = "text_secondary"} or false,
					k.field{key = "name", value = st.name, label = "Skill name", on_change = ui.intent("input", {key = "name"})},
					k.field{key = "description", value = st.description, label = "Description", on_change = ui.intent("input", {key = "description"})},
					k.field{key = "body", value = st.body, label = "Markdown steps and Error Recovery", wrap = true, h = 108, on_change = ui.intent("input", {key = "body"})}},
				footer = k.toolbar{key = "actions", label = "New skill", justify = "end", w = "grow",
					k.button{key = "create", label = "Create skill", intent = "primary", disabled = st.name == "" or st.description == "" or st.body == "",
						on_press = deck.act("skill_write", {op = "add", name = st.name, description = st.description, body = st.body})}}} or false,
			p.local_user and p.result.ok == false and (p.result.command or ""):match("^skill") and k.feedback{key = "error", kind = "error", label = "Couldn’t update skills", detail = p.result.error} or false,
			not web and k.group{key = "bulk", label = bulk and "Skills" or "All skills",
				k.setting{key = "copy-all", label = "Copy found skills", desc = "Copy skills found in harness files into Deckhand.", pad = {8, 12}, min_h = 48,
					control = k.button{key = "skills-adopt", label = "Copy all found skills…", dense = true, disabled = not p.local_user,
						on_press = p.local_user and deck.act("skills_adopt_all", {}) or nil},
					extra = preview and ui.column{key = "preview-all", w = "grow", gap = 8, pad = 12, bg = "bg_field", border = "border", radius = "radius.md",
						ui.text{key = "names", "To copy: " .. (#names == 0 and "None" or table.concat(names, ", ")) .. " · " .. #(data.skipped or {}) .. " skipped", wrap = true},
						ui.toggle{key = "archive-originals", label = "Archive originals where possible", on = st.archive == preview, on_toggle = ui.intent("archive", {id = preview})},
						k.button{key = "confirm-adopt", label = "Copy listed skills", intent = "primary", dense = true, disabled = #names == 0,
							on_press = deck.act("skills_adopt_all", {expected_digest = preview, archive_source = st.archive == preview, cleanup_symlinks = st.archive == preview})}} or nil},
				k.setting{key = "trust-all", label = "Trust changed files", desc = "Approve changed sibling files for every skill and sync them to harnesses.", pad = {8, 12}, min_h = 48,
					control = k.button{key = "sync-assets", label = st.trust and "Cancel" or "Trust changed files…", dense = true, disabled = not p.local_user, on_press = ui.intent("trust")},
					extra = p.local_user and st.trust and ui.row{key = "trust", w = "grow", gap = 8, wrap = true, align = "center",
						ui.text{key = "scope", "Trust changed sibling files for all non-archived skills and sync them to harnesses?", w = "grow", fg = "waiting", wrap = true},
						k.button{key = "confirm-sync", label = "Trust all updated files", dense = true, on_press = ui.intent("trust", {confirm = true})}} or nil}} or false,
			not bulk and not can_create and ui.row{key = "locked", gap = 8, wrap = true, align = "center",
				k.button{key = "create", label = "Create skill", disabled = true},
				ui.text{key = "here", p.agent_write == false and (p.strict and "Strict Safety Dial: approve skill writes at your Mac" or "Agent memory is off") or "Edit at your Mac · " .. p.host, fg = "text_secondary", wrap = true}} or false}
	end,
	intents = {
		archive_one = function(st, a) st.archive_id = a.id end,
		create = function(st) st.creating = not st.creating end,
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
		input = function(st, a) st[a.key] = a.value end,
		purge = function(st, a) st.purge = a.id end,
		remove = function(st, a)
			st.remove, st.remove_version = a.id, a.version
			if a.args then deck.actions.dispatch(deck.act("skill_remove", a.args)) end
		end,
	},
}
