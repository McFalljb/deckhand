-- One stack for Settings and the two project surfaces. The plan comes in
-- adapter order; its managed text is fetched by an intent, never by render.
local k = ui.kit
local HARNESSES = {pi = "pi", claude = "Claude Code", codex = "Codex", agy = "Antigravity", copilot = "Copilot"}
local MODES = {inherit = "Nothing extra", append = "Add to shared", replace = "Replace shared"}
local EVIDENCE = {fresh = "Up to date", stale = "Changed since written", none = "Not written yet"}
local TIMING = {reload = "Reload to use", restart = "Restart to use", next_session = "New sessions"}

local function N(ctor, props, ...)
	for i = 1, select("#", ...) do
		local c = select(i, ...)
		if c then props[#props + 1] = c end
	end
	return ctor(props)
end

local function layer(l, i, harness, mode)
	local kind = ({shared = "Shared", project = "This project", harness_addition = harness .. " only", native_unmanaged = "Harness file"})[l.kind]
	local reason = l.reason or ""
	if l.kind == "harness_addition" and mode == "inherit" then reason = "Nothing extra is chosen"
	elseif l.kind == "shared" and mode == "replace" then reason = "Replace shared is chosen"
	elseif not l.present then reason = "File not created"
	elseif reason == "" then reason = "No rules in this file" end
	local delivery = l.delivery == "managed" and "Sent by Deckhand" or l.delivery == "native" and ("Read by " .. harness .. " itself") or ("Not sent: " .. reason)
	return ui.row{key = "layer:" .. i, gap = 8, min_h = 28, align = "center", wrap = true, role = "listitem",
		ui.text{key = "order", tostring(i) .. ".", tone = "secondary"},
		ui.text{key = "name", (l.name or "") ~= "" and l.name or "AGENTS.md", weight = "medium"},
		ui.text{key = "kind", kind or "Harness file", tone = "secondary"},
		ui.text{key = "delivery", delivery, tone = "secondary"}}
end

local function file_card(p, key, title, file, scope, note)
	local path = p.local_user and file.path or ""
	local create = file.create or file.present == false
	local web_file = not p.local_user and file.handle
	local available = web_file or p.local_user and (path ~= "" or (file.doc or 0) > 0)
	local desc = note or (path ~= "" and path:gsub("^/Users/[^/]+/", "~/") or not p.local_user and scope or "Set the main folder in Settings first")
	return ui.row{key = key, gap = 8, min_h = 40, align = "center",
		ui.icon{key = "icon", name = "file_doc", fg = "text_secondary"},
		ui.column{key = "title", w = "grow", gap = 2,
			ui.text{key = "name", title, weight = "medium", wrap = true},
			ui.text{key = "path", desc, tone = "secondary", w = "grow", elide = "middle"},
			file.reason and ui.text{key = "reason", file.reason, tone = "secondary", wrap = true} or false},
		-- Mac-only: stays visible, disabled, and says where it works (PLATFORM-EXCEPTIONS).
		k.button{key = "edit", label = web_file and (file.create and "Create" or "Open file") or p.local_user and create and "Create" or "Edit", intent = "quiet", disabled = not available,
			desc = not available and not p.local_user and ("Edit at your Mac · " .. (p.host or "this Mac")) or nil,
			on_press = web_file and ui.intent("project_edit", {path = file.handle, create = file.create}) or available and ui.intent("edit", {key = key, path = path, scope = scope, create = create, doc = file.doc or 0, dirty = file.dirty, seq = p.seq}) or nil}}
end

local function editor(p, st, file, compact)
	local x, reply = st.editing, p.reply
	local name = x.path:match("[^/]+$") or "AGENTS.md"
	-- Never retarget the editor (or Save) to a new project with the same file name.
	local same = file and (file.path or "") == x.path
	local doc = x.doc ~= 0 and x.doc or (same and file.doc or 0)
	local dirty = same and file.doc == doc and file.dirty or false
	for _, d in ipairs(p.docs) do if d.id == doc then dirty = d.dirty end end
	local result = (reply.seq or 0) > x.seq and reply or {}
	local err = result.ok == false and result.error or (result.command == "open_file" and (result.data or {}).refused)
	local data = result.command == "doc_open" and result.ok and result.data or {}
	local preview = data.doc_id == doc and data.text
	local back = ui.intent("leave", {dirty = dirty, close = false})
	local close = ui.intent("leave", {dirty = dirty, close = true})
	local source = ui.intent("preview")
	local function save(leave, discard)
		return ui.intent("finish", {doc_id = doc, leave = leave, discard = discard, seq = p.seq})
	end
	local content
	if st.leaving then
		content = ui.column{key = "confirm", pad = 16, gap = 12, grow = 1,
			ui.text{key = "question", "Save changes before leaving?", weight = "semibold"},
			ui.text{key = "which", x.dirty and (name .. " already had unsaved changes when you opened Settings.") or name, tone = "secondary", wrap = true},
			ui.row{key = "actions", gap = 8, wrap = true,
				k.button{key = "discard", label = "Discard", intent = "danger", disabled = x.dirty, on_press = save(true, true)},
				ui.spacer{key = "gap", grow = 1},
				k.button{key = "keep", label = "Keep editing", border = "border", on_press = ui.intent("keep")},
				k.button{key = "save", label = "Save", intent = "primary", on_press = save(true, false)}}}
	elseif doc == 0 then
		content = ui.column{key = "opening", grow = 1, pad = 16, gap = 12,
			ui.text{key = "status", err or "Waiting for the document…", tone = err and "error" or "muted", wrap = true},
			err == "no such file" and k.button{key = "create", label = "Create " .. name, on_press = ui.intent("create")} or false}
	elseif st.preview then
		content = ui.scroll{key = "preview-body", grow = 1, pad = 16,
			preview and #preview <= 16384 and ui.markdown{key = "markdown", src = preview}
				or ui.text{key = "message", preview and "This document is too large to preview." or "Preview unavailable.", tone = "secondary"}}
	else
		content = ui.surface{key = "shared-editor", kind = "editor", view = "doc:" .. doc, grow = 1, min_w = 120}
	end
	return ui.dialog{key = "settings-editor", dismiss = false, label = "Settings editor", modal = true, replace_parent = true, w = compact and "grow" or 1200,
		grow = 1, max_h = 686, pad = 1, gap = 1, bg = "bg_overlay", on_toggle = st.leaving and ui.intent("keep") or back,
		ui.column{key = "editor", grow = 1,
			ui.row{key = "header", min_h = 48, gap = compact and 4 or 8, pad = compact and {0, 8} or {0, 12, 0, 18}, align = "center",
				k.button{key = "back", label = "‹ Instructions", disabled = st.leaving, on_press = back},
				ui.text{key = "breadcrumb", "Instructions / " .. name, w = "grow", clip = true, weight = "semibold"},
				ui.badge{key = "scope-tag", x.scope, max_w = compact and 90 or 320, clip = true, fg = "accent"}},
			ui.separator{key = "top"},
			st.leaving and content or ui.row{key = "body", grow = 1, align = "stretch",
				ui.column{key = "ide", grow = 1, bg = "bg_field",
					ui.row{key = "bar", min_h = 48, align = "center", gap = compact and 4 or 8, pad = compact and {0, 8} or {0, 12, 0, 18},
						not compact and ui.text{key = "context", x.path:gsub("^/Users/[^/]+/", "~/"), tone = "secondary", w = "grow", clip = true, desc = x.path} or false,
						ui.text{key = "dirty", dirty and "Unsaved" or "", tone = "waiting", w = "grow", clip = true},
						k.button{key = st.preview and "source" or "preview", label = st.preview and "Source" or "Preview", border = "border",
							disabled = st.leaving or doc == 0 or x.path == "", on_press = st.preview and source or ui.intent("preview", {path = x.path})},
						k.button{key = "save", save_key = true, intent = "primary", label = compact and "Save" or "Save ⌘S",
							disabled = not dirty or st.leaving, on_press = save(false, false)}},
					ui.separator{key = "rule"},
					doc ~= 0 and err and ui.text{key = "error", err, role = "alert", tone = "error", wrap = true, pad = 8} or false,
					content,
					st.preview and ui.text{key = "format", "Markdown · UTF-8", tone = "secondary", pad = {8, 16}} or false}},
			ui.separator{key = "bottom"},
			ui.row{key = "bar", min_h = 48, pad = {8, 16}, align = "center", gap = 8,
				ui.text{key = "origin", "Return to " .. p.origin, tone = "secondary", w = "grow", clip = true},
				k.button{key = "done", label = "Done", border = "border", bg = "bg_panel", disabled = st.leaving, on_press = close}}}}
end

local function adoption(p, st, l, i, plan, name)
	local path = p.can_adopt and l.path or ""
	local r = p.reply.command == "instructions_adopt" and p.reply.ok and p.reply.data or {}
	local harness = plan.harness
	local preview = path ~= "" and r.dry_run and r.source_path == path and (r.target == "global" or r.target == harness) and (r.digest or "") ~= ""
	local mode = st.mode_seq == p.seq and st.adopt_mode or (plan.mode == "replace" and "replace" or "append")
	local archive = r.can_archive == true and st.keep_source_seq ~= p.seq
	return N(ui.column, {key = "native:" .. i, gap = 8},
		ui.text{key = "path", path ~= "" and path or l.name or "Harness file", tone = "secondary", wrap = true},
		ui.row{key = "targets", gap = 8, wrap = true,
			k.button{key = "global", label = "Copy into shared AGENTS.md…", disabled = path == "",
				on_press = path ~= "" and deck.act("instructions_adopt", {source_path = path, target = "global"}) or nil},
			k.button{key = "adopt", label = "Copy into " .. name .. "…", disabled = path == "",
				on_press = path ~= "" and deck.act("instructions_adopt", {source_path = path, target = harness}) or nil}},
		preview and st.cancelled_seq ~= p.seq and N(ui.column, {key = "preview", gap = 8},
			ui.text{key = "dest", "Copy to " .. r.dest_path, wrap = true},
			r.conflict and ui.text{key = "overwrite", "Confirming will overwrite the existing instructions in this file.", tone = "waiting", wrap = true},
			r.target == harness and ui.row{key = "delivery", gap = 8, wrap = true,
				k.button{key = "append", label = MODES.append, selected = mode == "append", on_press = ui.intent("adopt_mode", {seq = p.seq, mode = "append"})},
				k.button{key = "replace", label = MODES.replace, selected = mode == "replace", on_press = ui.intent("adopt_mode", {seq = p.seq, mode = "replace"})}},
			ui.toggle{key = "archive", label = archive and "Archive original (recommended)" or "Archive original", disabled = not r.can_archive, on = archive,
				on_toggle = ui.intent("archive", {seq = p.seq})},
			not r.can_archive and ui.text{key = "archive-reason", r.has_symlink_ancestor and "Archive disabled: inside a symlinked folder (copy-only)" or "Archive disabled: source is read-only (copy-only)", tone = "secondary", wrap = true},
			ui.row{key = "actions", gap = 8, wrap = true,
				k.button{key = "cancel", label = "Cancel", on_press = ui.intent("cancel_adoption", {seq = p.seq})},
				k.button{key = "confirm", label = r.conflict and "Confirm overwrite" or "Confirm copy",
					on_press = deck.act("instructions_adopt", {source_path = path, target = r.target, mode = r.target == harness and mode or nil,
						archive_source = archive, cleanup_symlinks = archive, expected_digest = r.digest})}}))
end

local function body(p, st, ctx)
	local compact = ctx.profile == "compact"
	local project = p.project and p.project.id or 0
	local label = p.project and p.project.label or ""
	local embedded = ctx.placement:match("^project:(.*)")
	local single = ctx.placement:match("^harness:(%w+)$")
	local target = single or st.harness or ctx.placement:match("^instructions:(%w+)$") or (embedded and embedded ~= "" and embedded) or (p.project or {}).harness or "pi"
	local plan, files, modes, choices, native, unsupported = not single and p.plans[1], {shared = p.shared}, {}, {}, {}, {}
	for _, f in ipairs(p.project_files) do files[f.name == "AGENTS.md" and "project" or f.name] = f end
	for _, x in ipairs(p.plans) do
		if x.harness == target then plan = x end
		for _, l in ipairs(x.layers or {}) do
			if l.kind == "harness_addition" then files["file:" .. x.harness] = l
			elseif l.kind == "project" or l.kind == "shared" then
				local file = {}
				for k, v in pairs(files[l.kind] or l) do file[k] = v end
				file.present = l.present
				files[l.kind] = file
			end
		end
	end
	if st.editing and not (st.pending and p.finished and p.finished.seq == st.pending.seq and p.finished.doc == st.pending.doc) then
		return editor(p, st, files[st.editing.key], compact)
	end
	local harness = plan and plan.harness or single or "pi"
	local name = HARNESSES[harness] or harness
	local for_project = label ~= "" and " in " .. label or ""
	local mode = plan and plan.mode or "inherit"
	for _, x in ipairs(p.plans) do
		local id = x.harness
		local title = HARNESSES[id] or id
		choices[#choices + 1] = k.menu_item{key = "harness:" .. id, label = title, selected = id == harness,
			on_press = ui.intent("harness", {id = id, project = project, fetch = p.can_preview})}
		if not embedded and HARNESSES[id] and (not single or id == single) then
			local key, f = "file:" .. id, files["file:" .. id] or {}
			local filename = (f.name or "") ~= "" and f.name or (id == "claude" and "CLAUDE" or id) .. ".md"
			local current, buttons = x.mode or "inherit", {}
			for _, choice in ipairs({"inherit", "append", "replace"}) do
				buttons[#buttons + 1] = k.button{key = choice, label = MODES[choice], intent = "quiet", dense = true, pad = compact and {4, 2} or nil,
					selected = choice == current, disabled = not p.local_user, on_press = p.local_user and deck.act("instructions_set", {target = id, mode = choice}) or nil}
			end
			local path = p.local_user and f.path or ""
			modes[#modes + 1] = N(ui.column, {key = key, gap = 4},
				(compact and ui.column or ui.row){key = "row", gap = 6, align = compact and "start" or "center", wrap = true,
					ui.text{key = "name", title, weight = "medium", w = compact and "grow" or 94},
					ui.row{key = "mode:" .. id, gap = 2, wrap = not compact, pad = 2, bg = "bg_field", radius = "radius.md", table.unpack(buttons)},
					ui.row{key = "file", gap = 4, align = "center", wrap = true,
						ui.text{key = "filename", filename .. (current == "inherit" and " (not sent)" or ""), tone = "secondary", wrap = true},
						k.button{key = "edit", label = f.present and "Edit" or "Create", intent = "quiet", dense = true, disabled = path == "",
							on_press = path ~= "" and ui.intent("edit", {key = key, path = path, scope = title, doc = f.doc or 0, dirty = f.dirty, seq = p.seq}) or nil}}},
				single and path ~= "" and ui.text{key = "path", path:gsub("^/Users/[^/]+/", "~/"), w = "grow", tone = "secondary", elide = "middle"},
				current == "replace" and (not f.present or f.bytes == 0) and ui.text{key = "warning", title .. " gets no shared rules while " .. filename .. " is empty.", tone = "waiting", wrap = true})
		end
	end
	local layers, conflicts = {}, {}
	for i, l in ipairs(plan and plan.layers or {}) do
		layers[i] = layer(l, i, name, mode)
		if l.kind == "native_unmanaged" and HARNESSES[harness] then
			native[#native + 1] = adoption(p, st, l, #native + 1, plan, (files["file:" .. harness] or {}).name or name)
		end
	end
	for i, c in ipairs(plan and plan.conflicts or {}) do
		local text = c:gsub("^duplicate: (.+)", "%1 have the same text. Sent once."):gsub("^replace mode: native files still load beside the harness addition", name .. " still reads its own files.")
			:gsub("^replace mode with no addition: the harness gets no shared rules", name .. " gets no shared rules because its file is empty.")
		conflicts[i] = ui.text{key = "conflict:" .. i, text, tone = "waiting", wrap = true, role = "alert"}
	end
	for _, h in ipairs(p.unsupported) do unsupported[#unsupported + 1] = HARNESSES[h] or h end
	local preview
	if p.reply.command == "instruction_plan" and p.reply.ok and p.reply.data and (p.reply.data.project_id == project or p.local_user and p.reply.data.workspace == (p.project and p.project.workspace or "")) then
		for _, x in ipairs(p.reply.data.plans or {}) do if x.harness == harness then preview = x.managed_text end end
	end
	local why = (plan and plan.reason or ""):gsub("^the last apply failed: ", "Couldn’t write the plan: ")
		:gsub("^the plan changed since it was applied$", "The plan has changed since it was written.")
	local expanded = not (embedded or single) or st.expanded
	local full = st.full and expanded
	local function heading(key, text) return ui.text{key = key, text, weight = "semibold", wrap = true} end
	return N(ui.column, {key = "instructions", gap = embedded and 6 or 8, role = "region", label = "Instructions"},
		single and not p.local_user and k.feedback{key = "here", kind = "mac", host = p.host, label = "Edit instructions"},
		not embedded and not single and ui.text{key = "intro", "Write shared rules once. Each harness and project can add its own.", tone = "secondary", wrap = true},
		not p.local_user and not embedded and not single and ui.text{key = "here", "Edit at your Mac · " .. p.host, tone = "secondary", wrap = true},
		not embedded and not single and heading("base", "1   Shared · every harness"),
		not embedded and not single and file_card(p, "shared", "Shared AGENTS.md", files.shared, "Library"),
		not single and #modes > 0 and heading("harnesses", "2   Each harness"),
		#modes > 0 and ui.column{key = "additions", gap = compact and 10 or 4, table.unpack(modes)},
		single and k.button{key = "expand", label = "What " .. name .. " receives" .. for_project, intent = "quiet", icon = expanded and "chevron_down" or "chevron_right",
			on_press = ui.intent("expand", {project = project, id = harness, fetch = p.can_preview})},
		embedded and k.toolbar{key = "section", label = "Instructions",
			ui.text{key = "title", "Instructions", w = "grow", weight = "semibold"},
			k.button{key = "expand", label = expanded and "Hide preview" or "What " .. name .. " gets", intent = "quiet", on_press = ui.intent("expand", {project = project, id = harness, fetch = p.can_preview})}},
		p.project and not embedded and not single and heading("local", "3   This project · " .. label),
		p.project and not single and file_card(p, "project", "AGENTS.md", files.project or {}, label, embedded and "This project"),
		p.project and not single and files["CLAUDE.md"] and (not embedded or harness == "claude") and file_card(p, "CLAUDE.md", "CLAUDE.md", files["CLAUDE.md"], label, "Read by Claude Code itself"),
		embedded and k.toolbar{key = "global", label = "Library instructions",
			ui.text{key = "summary", "Shared AGENTS.md · " .. name .. ": " .. (MODES[mode] or MODES.inherit), w = "grow", tone = "secondary", wrap = true},
			k.button{key = "edit:agents_md", label = "Open in Settings", intent = "quiet", on_press = ui.intent("open", {project = project, fetch = p.can_preview})}},
		not plan and expanded and k.feedback{key = "empty", kind = "unavailable", label = "No delivery plan available", detail = "Install or select a supported harness to preview its instructions."},
		plan and expanded and N(k.card, {key = "effective", gap = 8},
			k.toolbar{key = "head", label = "Instruction preview",
				ui.text{key = "title", "What " .. name .. " will receive" .. for_project, weight = "semibold", w = "grow", wrap = true},
				not single and k.button{key = "pick-harness", label = name, icon = "chevron_down", on_press = ui.intent("pick")} or false},
			st.picking and k.menu{key = "choose", label = "Harness", on_toggle = ui.intent("pick"), table.unpack(choices)},
			N(ui.column, {key = "plan:" .. harness, gap = 6},
				ui.column{key = "layers", gap = 4, role = "list", table.unpack(layers)},
				#conflicts > 0 and ui.column{key = "conflicts", gap = 4, table.unpack(conflicts)},
				why ~= "" and ui.text{key = "why", why, tone = "secondary", wrap = true},
				k.toolbar{key = "evidence", label = "Plan files",
					ui.text{key = "freshness", EVIDENCE[plan.evidence] or EVIDENCE.none, tone = "secondary"},
					TIMING[plan.apply] and ui.text{key = "timing", TIMING[plan.apply], tone = "secondary"} or false,
					k.button{key = "preview", label = full and "Hide full text" or "Show full text", disabled = not p.can_preview, on_press = ui.intent("full", {project = project, id = harness, fetch = preview == nil and p.can_preview})},
					(plan.change_id or 0) > 0 and k.button{key = "undo", label = "Undo last write", intent = "quiet", disabled = not p.local_user, on_press = p.local_user and deck.act("ledger_undo", {change_id = plan.change_id}) or nil} or false}),
			p.reply.command == "instruction_plan" and not p.reply.ok and k.feedback{key = "error", kind = "error", label = "Couldn’t load instructions", detail = p.reply.error},
			full and preview and (preview ~= "" and ui.markdown{key = "text", src = preview} or ui.text{key = "empty-text", "No text sent by Deckhand.", tone = "secondary"})),
		not embedded and not single and #native > 0 and k.button{key = "found", label = "Found in harness files (" .. #native .. ")", intent = "quiet", icon = st.found and "chevron_down" or "chevron_right", on_press = ui.intent("found")},
		not embedded and not single and st.found and ui.column{key = "adoptions", gap = 8, table.unpack(native)},
		not embedded and not single and k.button{key = "more", label = "More", icon = "chevron_down", disabled = not p.local_user, on_press = ui.intent("more")},
		not embedded and not single and st.more and p.local_user and ui.text{key = "explain", "Save a copy of each harness’s plan. This doesn’t change the rules agents receive.", tone = "secondary", wrap = true},
		not embedded and not single and st.more and p.local_user and k.button{key = "apply", label = "Write plan files", disabled = not plan, on_press = deck.act("instruction_plan", {project_id = project, apply = true})},
		#unsupported > 0 and not embedded and not single and ui.text{key = "unsupported", "No instruction support: " .. table.concat(unsupported, ", "), tone = "secondary", wrap = true})
end

local function fetch(a)
	if a.fetch then deck.actions.dispatch(deck.act("instruction_plan", {project_id = a.project, harness = a.id})) end
end

-- The window has a single result slot. Keep the acknowledged leave across later replies.
local finished
return ui.component{
	id = "deckhand.instructions",
	state = {schema = 1, defaults = {}, retain = {"editing", "harness", "preview", "pending"}},
	select = function(v)
		local t = v.tools or {}
		local ins = t.instructions or {}
		local status = v.status or {}
		local allowed = status.allowed or {}
		local client = v.client or {}
		local local_window = (client.caps or {}).local_window
		if local_window == nil then local_window = client.platform == "macos" end
		local local_user = local_window and allowed.instructions_set ~= false and (v.settings or {}).can_manage_tools ~= false
		local reply = (v.window or {}).last_result or {}
		local origin = (t.project or {}).label or "workspace"
		for _, x in ipairs((v.sessions or {}).open or {}) do
			if x.id == status.current_session and (x.title or "") ~= "" then origin = origin .. " / " .. x.title end
		end
		for _, x in ipairs((v.tabs or {}).items or {}) do
			if x.id == status.active_tab and (x.title or "") ~= "" then origin = origin .. " / " .. x.title end
		end
		local seq = reply.seq or 0
		if reply.command == "instructions_finish" and reply.ok then finished = {seq = seq, doc = (reply.data or {}).doc_id} end
		if reply.command ~= "instruction_plan" and reply.command ~= "doc_open" and reply.command ~= "instructions_adopt" and reply.command ~= "open_file" and reply.command ~= "instructions_finish" and reply.command ~= "create_file" then reply = {} end
		return {shared = ins.shared or {}, project_files = ins.project_files or {}, can_preview = allowed.instruction_plan ~= false, plans = ins.plans or {}, unsupported = ins.unsupported or {},
			can_adopt = local_user and allowed.instructions_adopt ~= false,
			host = status.host_name or "Deckhand host", origin = origin, seq = seq, finished = finished, docs = (v.docs or {}).open or {},
			project = type(t.project) == "table" and t.project or nil, local_user = local_user, reply = reply}
	end,
	render = body, compact = body,
	intents = {
		harness = function(st, a) st.harness, st.picking, st.found = a.id, false, false; fetch(a) end,
		pick = function(st) st.picking = not st.picking end,
		more = function(st) st.more = not st.more end,
		found = function(st) st.found = not st.found end,
		full = function(st, a) st.full = not st.full; if st.full then fetch(a) end end,
		expand = function(st, a) st.expanded = not st.expanded; if st.expanded then fetch(a) end end,
		open = function(_, a)
			deck.actions.dispatch(deck.act("set_focus", {widget = "settings_instructions"}))
			fetch(a)
		end,
		adopt_mode = function(st, a) st.mode_seq, st.adopt_mode = a.seq, a.mode end,
		archive = function(st, a) st.keep_source_seq = st.keep_source_seq ~= a.seq and a.seq or nil end,
		cancel_adoption = function(st, a) st.cancelled_seq = a.seq end,
		project_edit = function(st, a)
			-- The browser's exclusive create opens only the file it created.
			deck.actions.dispatch(deck.act(a.create and "create_file" or "show_file", {path = a.path}))
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
		end,
		edit = function(st, a)
			st.editing, st.preview, st.leaving, st.pending = a, false, false, nil
			if a.path ~= "" then
				if a.create and a.doc == 0 then deck.actions.dispatch(deck.act("create_file", {path = a.path})) end
				deck.actions.dispatch(deck.act("open_file", {path = a.path, background = true}))
			end
		end,
		create = function(st)
			deck.actions.dispatch(deck.act("create_file", {path = st.editing.path}))
			deck.actions.dispatch(deck.act("open_file", {path = st.editing.path, background = true}))
		end,
		preview = function(st, a)
			st.preview = a.path ~= nil
			if a.path then deck.actions.dispatch(deck.act("doc_open", {path = a.path})) end
		end,
		leave = function(st, a)
			if a.dirty then st.leaving, st.close = true, a.close; return end
			st.editing, st.leaving, st.preview = nil, false, false
			if a.close then deck.actions.dispatch(deck.act("set_focus", {widget = ""})) end
		end,
		finish = function(st, a)
			if a.discard and st.editing.dirty then return end
			st.pending, st.leaving, st.preview = a.leave and {seq = a.seq + 1, doc = a.doc_id} or nil, false, false
			deck.actions.dispatch({kind = "native", action = "instructions_finish", args = {path = st.editing.path,
				doc_id = a.doc_id, discard = a.discard, close = a.leave and st.close or false}})
		end,
		keep = function(st) st.leaving = false end,
	},
}
