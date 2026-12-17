-- One stack for Settings and the two project surfaces. The plan comes in
-- adapter order; its managed text is fetched by an intent, never by render.
local k = ui.kit
local HARNESSES = {pi = "pi", claude = "Claude Code", codex = "Codex", agy = "Antigravity", copilot = "Copilot"}
-- each harness's brand colour (POLISH-V2.md "Colour"); pi's and Claude's logos draw their own
local BRAND = {pi = "running", claude = "warm", codex = "green", agy = "question", copilot = "purple"}
local MODES = {inherit = "Nothing extra", append = "Add to shared", replace = "Replace shared"}
local EVIDENCE = {fresh = "Up to date", stale = "Changed since written", none = "Not written yet"}
local FRESH = {fresh = "done", stale = "waiting"}
local TIMING = {reload = "Reload to use", restart = "Restart to use", next_session = "New sessions"}

local function N(ctor, props, ...)
	for i = 1, select("#", ...) do
		local c = select(i, ...)
		if c then props[#props + 1] = c end
	end
	return ctor(props)
end

local function home(path) return (path:gsub("^/Users/[^/]+/", "~/")) end

-- kit.segmented's look, but every segment keeps its action: re-sending the current choice is
-- harmless, and the scenes press each one.
local function segmented(key, label, choices, value, action, compact)
	local kids = {}
	for _, choice in ipairs(choices) do
		local on = choice == value
		kids[#kids + 1] = ui.button{key = choice, label = MODES[choice], selected = on, bg = on and "bg_overlay" or nil, border = on and "accent/45" or nil,
			fg = on and "text" or "text_secondary", weight = on and "medium" or nil, radius = "radius.sm", min_h = 24, pad = compact and {2, 4} or {2, 10}, justify = "center", size = compact and "caption" or nil,
			disabled = action == nil, on_press = action and action(choice) or nil}
	end
	return ui.row{key = key, gap = 2, pad = 2, bg = "bg_field", border = "border", radius = "radius.md", align = "center", role = "group", label = label, table.unpack(kids)}
end

local function layer(l, i, harness, mode, compact)
	local kind = ({shared = "Shared", project = "This project", harness_addition = harness .. " only", native_unmanaged = "Harness file"})[l.kind]
	local reason = l.reason or ""
	if l.kind == "harness_addition" and mode == "inherit" then reason = "Nothing extra is chosen"
	elseif l.kind == "shared" and mode == "replace" then reason = "Replace shared is chosen"
	elseif not l.present then reason = "File not created"
	elseif reason == "" then reason = "No rules in this file" end
	local delivery = l.delivery == "managed" and "Sent by Deckhand" or l.delivery == "native" and ("Read by " .. harness .. " itself") or ("Not sent: " .. reason)
	-- what happens to the file at the end of the row; on a phone, under its name
	local said = ui.text{key = "delivery", delivery, fg = l.delivery == "managed" and "done" or "text_secondary", wrap = compact, size = compact and "caption" or nil}
	return ui.row{key = "layer:" .. i, w = "grow", gap = 12, min_h = 36, pad = {6, 16}, align = "center", role = "listitem",
		ui.text{key = "order", tostring(i), fg = "text_secondary", tabular = true, w = 16},
		ui.column{key = "file", w = "grow", min_w = 120, gap = 2,
			ui.text{key = "name", (l.name or "") ~= "" and l.name or "AGENTS.md", clip = true, elide = "middle"},
			ui.text{key = "kind", kind or "Harness file", size = "caption", fg = "text_secondary"},
			compact and said or false},
		not compact and said or false}
end

-- A file as a setting row: its name and where it lives on the left, Edit or Create on the right.
-- embedded: beside a project's other settings, not in a group card on the Instructions page.
local function file_card(p, key, title, file, scope, note, embedded, compact)
	local path = p.local_user and file.path or ""
	local create = file.create or file.present == false
	local web_file = not p.local_user and file.handle
	local available = web_file or p.local_user and (path ~= "" or (file.doc or 0) > 0)
	local desc = note or (path ~= "" and home(path) or not p.local_user and scope or "Set the main folder in Settings first")
	return k.setting{key = key, label = title, pad = embedded and {6, 0} or compact and {10, 8} or nil, min_h = not embedded and 52 or nil,
		leading = ui.icon{key = "icon", name = "file_doc", fg = "text_secondary"},
		extra = N(ui.column, {key = "where", w = "grow", gap = 2},
			ui.text{key = "path", desc, size = "caption", fg = "text_secondary", w = "grow", elide = "middle", desc = path ~= "" and path or nil},
			file.reason and ui.text{key = "reason", file.reason, size = "caption", fg = "text_secondary", wrap = true}),
		-- Mac-only: stays visible, disabled, and says where it works (PLATFORM-EXCEPTIONS); the
		-- Instructions page says it once, at the top.
		control = k.button{key = "edit", label = web_file and (file.create and "Create" or "Open file") or p.local_user and create and "Create" or "Edit", disabled = not available,
			intent = embedded and "quiet" or nil,
			desc = embedded and not available and not p.local_user and ("Edit at your Mac · " .. (p.host or "this Mac")) or nil,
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
	local back = ui.intent("leave", {dirty = dirty, close = false})
	local close = ui.intent("leave", {dirty = dirty, close = true})
	local function save(leave, discard)
		return ui.intent("finish", {doc_id = doc, leave = leave, discard = discard, seq = p.seq})
	end
	local inset = compact and {0, 12} or {0, 16}
	local content
	if st.leaving then
		content = ui.column{key = "confirm", pad = compact and 16 or {24, 32}, gap = 12, grow = 1, w = "grow", max_w = 560,
			ui.text{key = "question", "Save changes before leaving?", size = "title", weight = "medium"},
			ui.text{key = "which", x.dirty and (name .. " already had unsaved changes when you opened Settings.") or name, fg = "text_secondary", wrap = true},
			ui.row{key = "actions", gap = 8, wrap = true, w = "grow",
				k.button{key = "discard", label = "Discard", intent = "danger", disabled = x.dirty, on_press = save(true, true)},
				ui.spacer{key = "gap", grow = 1},
				k.button{key = "keep", label = "Keep editing", on_press = ui.intent("keep")},
				k.button{key = "save", label = "Save", intent = "primary", on_press = save(true, false)}}}
	elseif doc == 0 then
		content = k.empty{key = "opening", label = err and "Couldn’t open " .. name or "Opening " .. name .. "…", icon = "file_doc",
			desc = err or nil,
			action = err == "no such file" and k.button{key = "create", label = "Create " .. name, intent = "primary", on_press = ui.intent("create")} or nil}
	else
		content = ui.surface{key = "shared-editor", kind = "editor", view = "doc:" .. doc, grow = 1, min_w = 120}
	end
	-- Takes Settings' place at Settings' size: the same header, the same way back.
	return ui.dialog{key = "settings-editor", dismiss = false, label = "Settings editor", modal = true, replace_parent = true,
		w = "grow", max_w = not compact and 1160 or nil, max_h = not compact and 880 or nil,
		grow = 1, pad = 1, gap = 0, bg = "bg_overlay", radius = "radius.xl", on_toggle = st.leaving and ui.intent("keep") or back,
		ui.column{key = "editor", grow = 1, gap = 0,
			ui.row{key = "header", min_h = 48, gap = compact and 4 or 12, pad = compact and {8, 12} or {8, 56, 8, 16}, align = "center",
				k.button{key = "back", label = "‹ Instructions", intent = "quiet", dense = true, disabled = st.leaving, on_press = back},
				ui.text{key = "breadcrumb", (compact and "" or "Settings / Instructions / ") .. name, role = "heading", w = "grow", clip = true, elide = "end", weight = "medium"},
				ui.text{key = "scope-tag", x.scope, max_w = compact and 90 or 320, fg = "text_secondary"}},
			ui.separator{key = "top"},
			st.leaving and content or ui.row{key = "body", grow = 1, align = "stretch",
				ui.column{key = "ide", grow = 1, gap = 0,
					ui.row{key = "bar", min_h = 44, align = "center", gap = 8, pad = inset,
						not compact and ui.text{key = "context", home(x.path), fg = "text_secondary", w = "grow", clip = true, elide = "middle", desc = x.path} or false,
						ui.text{key = "dirty", dirty and "Unsaved" or "", fg = "waiting", w = compact and "grow" or nil},
						k.button{key = "save", save_key = true, intent = "primary", dense = true, label = compact and "Save" or "Save ⌘S",
							disabled = not dirty or st.leaving, on_press = save(false, false)}},
					ui.separator{key = "rule"},
					doc ~= 0 and err and ui.text{key = "error", err, role = "alert", fg = "error", wrap = true, pad = {8, 16}} or false,
					content}},
			ui.separator{key = "bottom"},
			-- Leaving Settings from here, as from its rail: one quiet way back to the desk.
			ui.row{key = "bar", min_h = 44, pad = compact and {4, 8} or {4, 12}, align = "center", gap = 8,
				k.button{key = "done", label = compact and "Done" or "Return to " .. p.origin, intent = "quiet", icon = not compact and "arrow_left" or nil, justify = "start", clip = true,
					fg = "text_secondary", disabled = st.leaving, on_press = close}}}}
end

local function adoption(p, st, l, i, plan, name)
	local path = p.can_adopt and l.path or ""
	local r = p.reply.command == "instructions_adopt" and p.reply.ok and p.reply.data or {}
	local harness = plan.harness
	local preview = path ~= "" and r.dry_run and r.source_path == path and (r.target == "global" or r.target == harness) and (r.digest or "") ~= ""
	local mode = st.mode_seq == p.seq and st.adopt_mode or (plan.mode == "replace" and "replace" or "append")
	local archive = r.can_archive == true and st.keep_source_seq ~= p.seq
	return N(ui.column, {key = "native:" .. i, w = "grow", gap = 10, pad = {12, 16}},
		ui.row{key = "source", w = "grow", gap = 12, align = "center",
			ui.icon{key = "icon", name = "file_doc", fg = "text_secondary"},
			ui.text{key = "path", path ~= "" and home(path) or l.name or "Harness file", w = "grow", clip = true, elide = "middle", desc = path ~= "" and path or nil}},
		ui.row{key = "targets", gap = 8, wrap = true,
			k.button{key = "global", label = "Copy into shared AGENTS.md…", disabled = path == "",
				on_press = path ~= "" and deck.act("instructions_adopt", {source_path = path, target = "global"}) or nil},
			k.button{key = "adopt", label = "Copy into " .. name .. "…", disabled = path == "",
				on_press = path ~= "" and deck.act("instructions_adopt", {source_path = path, target = harness}) or nil}},
		preview and st.cancelled_seq ~= p.seq and N(ui.column, {key = "preview", w = "grow", gap = 10, pad = 12, bg = "bg_field", border = "border", radius = "radius.md"},
			ui.text{key = "dest", "Copy to " .. r.dest_path, wrap = true},
			r.conflict and ui.text{key = "overwrite", "Confirming will overwrite the existing instructions in this file.", fg = "waiting", wrap = true},
			r.target == harness and segmented("delivery", "Delivery", {"append", "replace"}, mode,
				function(m) return ui.intent("adopt_mode", {seq = p.seq, mode = m}) end),
			ui.toggle{key = "archive", label = archive and "Archive original (recommended)" or "Archive original", disabled = not r.can_archive, on = archive,
				on_toggle = ui.intent("archive", {seq = p.seq})},
			not r.can_archive and ui.text{key = "archive-reason", r.has_symlink_ancestor and "Archive disabled: inside a symlinked folder (copy-only)" or "Archive disabled: source is read-only (copy-only)", size = "caption", fg = "text_secondary", wrap = true},
			ui.row{key = "actions", w = "grow", gap = 8, wrap = true, justify = "end",
				k.button{key = "cancel", label = "Cancel", on_press = ui.intent("cancel_adoption", {seq = p.seq})},
				k.button{key = "confirm", label = r.conflict and "Confirm overwrite" or "Confirm copy", intent = "primary",
					on_press = deck.act("instructions_adopt", {source_path = path, target = r.target, mode = r.target == harness and mode or nil,
						archive_source = archive, cleanup_symlinks = archive, expected_digest = r.digest})}}))
end

local function body(p, st, ctx)
	local compact = ctx.profile == "compact"
	local project = p.project and p.project.id or 0
	local label = p.project and p.project.label or ""
	local embedded = ctx.placement:match("^project:(.*)")
	local single = ctx.placement:match("^harness:(%w+)$")
	local page = not embedded and not single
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
	-- rows sit inside a group card on the page; in a harness's details they share its inset
	local inset = single and {10, 0} or compact and {10, 8} or nil
	for _, x in ipairs(p.plans) do
		local id = x.harness
		local title = HARNESSES[id] or id
		choices[#choices + 1] = k.menu_item{key = "harness:" .. id, label = title, selected = id == harness, icon = id == harness and "mark_done" or nil,
			on_press = ui.intent("harness", {id = id, project = project, fetch = p.can_preview})}
		if not embedded and HARNESSES[id] and (not single or id == single) then
			local key, f = "file:" .. id, files["file:" .. id] or {}
			local filename = (f.name or "") ~= "" and f.name or (id == "claude" and "CLAUDE" or id) .. ".md"
			local current = x.mode or "inherit"
			local path = p.local_user and f.path or ""
			local file = filename .. (current == "inherit" and " · not sent" or "")
			-- a setting row: the harness (or, in its own details, its file) left; delivery and Edit right
			modes[#modes + 1] = k.setting{key = key, label = single and file or title, pad = inset, copy_min_w = 160,
				leading = single and ui.icon{key = "icon", name = "file_doc", fg = "text_secondary"} or ui.icon{key = "icon", name = "harness_" .. id, fg = BRAND[id], w = 20, h = 20},
				extra = N(ui.column, {key = "file", w = "grow", gap = 2},
					not single and ui.text{key = "filename", file, size = "caption", fg = "text_secondary", wrap = true},
					single and path ~= "" and ui.text{key = "path", home(path), w = "grow", size = "caption", fg = "text_secondary", elide = "middle", desc = path},
					current == "replace" and (not f.present or f.bytes == 0) and ui.text{key = "warning", title .. " gets no shared rules while " .. filename .. " is empty.", size = "caption", fg = "waiting", wrap = true}),
				control = ui.row{key = "controls", gap = 8, align = "center", wrap = true,
					segmented("mode:" .. id, title .. " delivery", {"inherit", "append", "replace"}, current,
						p.local_user and function(choice) return deck.act("instructions_set", {target = id, mode = choice}) end or nil, compact),
					k.button{key = "edit", label = f.present and "Edit" or "Create", dense = true, disabled = path == "",
						on_press = path ~= "" and ui.intent("edit", {key = key, path = path, scope = title, doc = f.doc or 0, dirty = f.dirty, seq = p.seq}) or nil}}}
		end
	end
	local layers, conflicts = {}, {}
	for i, l in ipairs(plan and plan.layers or {}) do
		if i > 1 then layers[#layers + 1] = ui.separator{key = "line:" .. i} end
		layers[#layers + 1] = layer(l, i, name, mode, compact)
		if l.kind == "native_unmanaged" and HARNESSES[harness] then
			native[#native + 1] = adoption(p, st, l, #native + 1, plan, (files["file:" .. harness] or {}).name or name)
		end
	end
	for i, c in ipairs(plan and plan.conflicts or {}) do
		local text = c:gsub("^duplicate: (.+)", "%1 have the same text. Sent once."):gsub("^replace mode: native files still load beside the harness addition", name .. " still reads its own files.")
			:gsub("^replace mode with no addition: the harness gets no shared rules", name .. " gets no shared rules because its file is empty.")
		conflicts[i] = ui.text{key = "conflict:" .. i, text, fg = "waiting", wrap = true, role = "alert"}
	end
	for _, h in ipairs(p.unsupported) do unsupported[#unsupported + 1] = HARNESSES[h] or h end
	local preview
	if p.reply.command == "instruction_plan" and p.reply.ok and p.reply.data and (p.reply.data.project_id == project or p.local_user and p.reply.data.workspace == (p.project and p.project.workspace or "")) then
		for _, x in ipairs(p.reply.data.plans or {}) do if x.harness == harness then preview = x.managed_text end end
	end
	local why = (plan and plan.reason or ""):gsub("^the last apply failed: ", "Couldn’t write the plan: ")
		:gsub("^the plan changed since it was applied$", "The plan has changed since it was written.")
	local expanded = page or st.expanded
	local full = st.full and expanded
	local notes = (#conflicts > 0 or why ~= "") and N(ui.column, {key = "notes", w = "grow", gap = 6, pad = {10, 16}},
		#conflicts > 0 and ui.column{key = "conflicts", w = "grow", gap = 4, table.unpack(conflicts)},
		why ~= "" and ui.text{key = "why", why, fg = "text_secondary", wrap = true})
	-- the harness choice looks like kit.select: a field-like trigger and a floating menu
	local picker = not single and ui.column{key = "pick", gap = 0,
		ui.button{key = "pick-harness", label = name, hide_label = true, min_w = 150, min_h = 28, pad = {4, 8, 4, 10}, gap = 8, radius = "radius.md",
			bg = "bg_field", border = "line_strong", justify = "start", on_press = ui.intent("pick"),
			ui.icon{key = "icon", name = "harness_" .. harness, fg = BRAND[harness] or "text_secondary"},
			ui.text{key = "value", name, w = "grow", clip = true},
			ui.icon{key = "chevron", name = "chevron_down", fg = "text_secondary"},
			ui.tooltip{key = "tip", "Harness: " .. name}},
		st.picking and k.menu{key = "choose", label = "Harness", on_toggle = ui.intent("pick"), table.unpack(choices)} or false}
	return N(ui.column, {key = "instructions", w = "grow", gap = page and 24 or embedded and 6 or 8, role = "region", label = "Instructions"},
		single and not p.local_user and k.feedback{key = "here", kind = "mac", host = p.host, label = "Edit instructions"},
		page and (p.local_user and ui.text{key = "intro", "Write shared rules once. Each harness and project can add its own.", fg = "text_secondary", wrap = true}
			or N(ui.column, {key = "intro-block", w = "grow", gap = 4},
				ui.text{key = "intro", "Write shared rules once. Each harness and project can add its own.", fg = "text_secondary", wrap = true},
				ui.text{key = "here", "Edit at your Mac · " .. p.host, fg = "text_secondary", wrap = true})),
		page and k.group{key = "base", label = "Shared", file_card(p, "shared", "Shared AGENTS.md", files.shared, "Library", nil, false, compact)},
		page and #modes > 0 and k.group{key = "harnesses", label = "Each harness", desc = "What each harness gets besides the shared rules.", table.unpack(modes)},
		single and #modes > 0 and ui.column{key = "additions", w = "grow", gap = 0, table.unpack(modes)},
		single and k.button{key = "expand", label = "What " .. name .. " receives" .. for_project, intent = "quiet", icon = expanded and "chevron_down" or "chevron_right",
			on_press = ui.intent("expand", {project = project, id = harness, fetch = p.can_preview})},
		embedded and k.toolbar{key = "section", label = "Instructions",
			ui.text{key = "title", "Instructions", w = "grow", weight = "semibold"},
			k.button{key = "expand", label = expanded and "Hide preview" or "What " .. name .. " gets", intent = "quiet", on_press = ui.intent("expand", {project = project, id = harness, fetch = p.can_preview})}},
		p.project and page and k.group{key = "local", label = "This project · " .. label,
			file_card(p, "project", "AGENTS.md", files.project or {}, label, nil, false, compact),
			files["CLAUDE.md"] and file_card(p, "CLAUDE.md", "CLAUDE.md", files["CLAUDE.md"], label, "Read by Claude Code itself", false, compact) or false},
		p.project and embedded and file_card(p, "project", "AGENTS.md", files.project or {}, label, "This project", true),
		p.project and embedded and files["CLAUDE.md"] and harness == "claude" and file_card(p, "CLAUDE.md", "CLAUDE.md", files["CLAUDE.md"], label, "Read by Claude Code itself", true),
		embedded and k.toolbar{key = "global", label = "Library instructions",
			ui.text{key = "summary", "Shared AGENTS.md · " .. name .. ": " .. (MODES[mode] or MODES.inherit), w = "grow", fg = "text_secondary", wrap = true},
			k.button{key = "edit:agents_md", label = "Open in Settings", intent = "quiet", on_press = ui.intent("open", {project = project, fetch = p.can_preview})}},
		not plan and expanded and k.empty{key = "empty", label = "No delivery plan available", icon = "file_doc", pad = page and {32, 24} or {16, 8},
			desc = "Install or select a supported harness to preview its instructions."},
		plan and expanded and k.group{key = "effective", label = not single and ("What " .. name .. " will receive" .. for_project) or nil, action = picker or nil,
			N(ui.column, {key = "plan:" .. harness, w = "grow", gap = 0},
				ui.column{key = "layers", w = "grow", gap = 0, pad = {4, 0}, role = "list", label = "Reading order", table.unpack(layers)},
				#layers > 0 and ui.separator{key = "line:layers"},
				notes, notes and ui.separator{key = "line:notes"},
				k.toolbar{key = "evidence", label = "Plan files", w = "grow", pad = {8, 12, 8, 16}, min_h = 44,
					ui.text{key = "freshness", EVIDENCE[plan.evidence] or EVIDENCE.none, fg = FRESH[plan.evidence] or "text_secondary"},
					TIMING[plan.apply] and ui.text{key = "timing", "· " .. TIMING[plan.apply], fg = "text_secondary"} or false,
					ui.spacer{key = "gap", grow = 1},
					k.button{key = "preview", label = full and "Hide full text" or "Show full text", dense = true, disabled = not p.can_preview, on_press = ui.intent("full", {project = project, id = harness, fetch = preview == nil and p.can_preview})},
					(plan.change_id or 0) > 0 and k.button{key = "undo", label = "Undo last write", intent = "quiet", dense = true, disabled = not p.local_user, on_press = p.local_user and deck.act("ledger_undo", {change_id = plan.change_id}) or nil} or false,
					page and k.icon_button{key = "more", label = "More", icon = "more", dense = true, selected = st.more, disabled = not p.local_user, on_press = ui.intent("more")} or false,
					page and st.more and p.local_user and k.menu{key = "more-menu", label = "Plan files", on_toggle = ui.intent("more"),
						k.menu_item{key = "apply", label = "Write plan files", on_press = ui.intent("more", {action = deck.act("instruction_plan", {project_id = project, apply = true})}),
							ui.tooltip{key = "tip", "Save a copy of each harness’s plan. This doesn’t change the rules agents receive."}}} or false}),
			p.reply.command == "instruction_plan" and not p.reply.ok and k.feedback{key = "error", kind = "error", label = "Couldn’t load instructions", detail = p.reply.error} or false,
			full and preview and ui.column{key = "full", w = "grow", pad = {12, 16},
				preview ~= "" and ui.markdown{key = "text", src = preview} or ui.text{key = "empty-text", "No text sent by Deckhand.", fg = "text_secondary"}} or false},
		page and #native > 0 and k.group{key = "harness-files", label = "Found in harness files", count = #native,
			desc = "Rules a harness reads from its own files. Copy them into Deckhand’s.",
			action = k.button{key = "found", label = st.found and "Hide" or "Show", intent = "quiet", dense = true, icon = st.found and "chevron_down" or "chevron_right", on_press = ui.intent("found")},
			table.unpack(st.found and native or {})},
		#unsupported > 0 and page and ui.text{key = "unsupported", "No instruction support: " .. table.concat(unsupported, ", "), size = "caption", fg = "text_secondary", wrap = true})
end

local function fetch(a)
	if a.fetch then deck.actions.dispatch(deck.act("instruction_plan", {project_id = a.project, harness = a.id})) end
end

-- The window has a single result slot. Keep the acknowledged leave across later replies.
local finished
return ui.component{
	id = "deckhand.instructions",
	state = {schema = 1, defaults = {}, retain = {"editing", "harness", "pending"}},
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
		more = function(st, a)
			st.more = not st.more
			if a and a.action then deck.actions.dispatch(a.action) end
		end,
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
			st.editing, st.leaving, st.pending = a, false, nil
			if a.path ~= "" then
				if a.create and a.doc == 0 then deck.actions.dispatch(deck.act("create_file", {path = a.path})) end
				deck.actions.dispatch(deck.act("open_file", {path = a.path, background = true}))
			end
		end,
		create = function(st)
			deck.actions.dispatch(deck.act("create_file", {path = st.editing.path}))
			deck.actions.dispatch(deck.act("open_file", {path = st.editing.path, background = true}))
		end,
		leave = function(st, a)
			if a.dirty then st.leaving, st.close = true, a.close; return end
			st.editing, st.leaving = nil, false
			if a.close then deck.actions.dispatch(deck.act("set_focus", {widget = ""})) end
		end,
		finish = function(st, a)
			if a.discard and st.editing.dirty then return end
			st.pending, st.leaving = a.leave and {seq = a.seq + 1, doc = a.doc_id} or nil, false
			deck.actions.dispatch({kind = "native", action = "instructions_finish", args = {path = st.editing.path,
				doc_id = a.doc_id, discard = a.discard, close = a.leave and st.close or false}})
		end,
		keep = function(st) st.leaving = false end,
	},
}
