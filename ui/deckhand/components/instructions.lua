-- deckhand.instructions: Shared Instructions (D07). One shared AGENTS.md, edited in place with
-- the real editor (a ui.surface on the core Document Service buffer), and per harness the effective instructions in that adapter's own order: the shared
-- AGENTS.md, the project's AGENTS.md, the harness addition and the native files Deckhand does
-- not manage. Each layer says how it arrives (managed: in the text Deckhand delivers; native:
-- the harness reads the file itself; excluded: not delivered, and why), conflicts are called
-- out, and the apply evidence says fresh, stale or none. Apply writes every harness's plan
-- through the ledger (instruction_plan apply); Undo takes one back (ledger_undo).
--
-- The local window supplies the user-requested Markdown preview, never persisted.

local function N(ctor, props, ...)
	for i = 1, select("#", ...) do
		local c = select(i, ...)
		if c then props[#props + 1] = c end
	end
	return ctor(props)
end

local KIND_NAMES = {
	shared = "Shared", project = "Project",
	harness_addition = "Harness addition", native_unmanaged = "Native file (unmanaged)",
}
local DELIVERY_TONES = {managed = "accent", native = "secondary", excluded = "muted"}
local FRESH_TONES = {fresh = "done", stale = "waiting", none = "muted"}
local HARNESS_NAMES = {pi = "pi", claude = "Claude Code", codex = "Codex", agy = "Antigravity", copilot = "Copilot"}

local function layer(l, i)
	return N(ui.row, {key = "layer:" .. i, gap = 6, align = "center", wrap = true, role = "listitem"},
		ui.text{key = "order", tostring(i) .. ".", tone = "muted"},
		ui.text{key = "kind", KIND_NAMES[l.kind] or l.kind, weight = "medium"},
		(l.name or "") ~= "" and ui.text{key = "name", l.name, tone = "secondary", wrap = true},
		ui.badge{key = "delivery", l.delivery, tone = DELIVERY_TONES[l.delivery] or "muted"},
		not l.present and ui.badge{key = "missing", "missing", tone = "muted"},
		(l.reason or "") ~= "" and ui.text{key = "reason", l.reason, tone = "muted", wrap = true})
end

local function plan_card(plan)
	local layers, conflicts = {}, {}
	for i, l in ipairs(plan.layers or {}) do layers[#layers + 1] = layer(l, i) end
	for i, c in ipairs(plan.conflicts or {}) do
		conflicts[#conflicts + 1] = ui.text{key = "conflict:" .. i, c, tone = "error", wrap = true, role = "alert"}
	end
	return N(ui.column, {key = "plan:" .. plan.harness, gap = 8, pad = {10, 12}, bg = "pop", border = "line", radius = "radius.md", role = "group",
		label = HARNESS_NAMES[plan.harness] or plan.harness},
		N(ui.row, {key = "head", gap = 6, align = "center", wrap = true},
			ui.text{key = "name", HARNESS_NAMES[plan.harness] or plan.harness, weight = "semibold"},
			ui.badge{key = "freshness", plan.evidence, tone = FRESH_TONES[plan.evidence] or "muted"},
			ui.badge{key = "timing", "Apply · " .. plan.apply, tone = "muted"},
			#conflicts > 0 and ui.badge{key = "conflicts", #conflicts .. " conflict" .. (#conflicts == 1 and "" or "s"), tone = "error"},
			ui.spacer{key = "gap", grow = 1},
			(plan.change_id or 0) > 0 and ui.button{key = "undo", h = 27, pad = {0, 8}, fg = "hi", bg = "selected", label = "Undo",
				on_press = deck.act("ledger_undo", {change_id = plan.change_id})}),
		(plan.reason or "") ~= "" and ui.text{key = "why", plan.reason, tone = "muted", wrap = true},
		ui.column{key = "layers", bg = "rail", radius = "radius.md", pad = {8, 10}, gap = 6, role = "list", table.unpack(layers)},
		#conflicts > 0 and ui.column{key = "conflict-list", gap = 2, table.unpack(conflicts)})
end

local function file_card(key, title, file, local_user, scope, seq)
	local path = file.path or ""
	local available = path ~= "" or (file.doc or 0) > 0
	local display = #path > 60 and ("…/" .. (path:match("([^/]+/[^/]+/[^/]+)$") or file.name or "AGENTS.md")) or path
	return ui.row{key = key, gap = 10, pad = 14, min_h = 66, align = "center", border = "line", bg = "bg_panel", radius = "radius.md",
		ui.icon{key = "icon", name = "file_doc", fg = "hi"},
		ui.column{key = "title", w = "grow", gap = 4,
			ui.text{key = "name", title, weight = "semibold", wrap = true},
			ui.text{key = "path", display ~= "" and display or ((file.name or "") ~= "" and file.name or not local_user and scope or "Set the main folder in Settings first"), tone = "muted", clip = true},
			file.reason and ui.text{key = "reason", file.reason, tone = "muted", wrap = true} or false},
		(not local_user or available) and ui.button{key = "edit", disabled = not local_user and not file.handle, label = file.create and "Create & edit →" or "Edit here →", h = 29, pad = {0, 8}, bg = "pop", border = "line",
			on_press = local_user and ui.intent("edit", {key = key, path = path, scope = scope, doc = file.doc or 0, dirty = file.dirty, seq = seq}) or file.handle and ui.intent("project_edit", {path = file.handle, create = file.create}) or nil} or false}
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
		content = ui.column{key = "confirm", pad = 22, gap = 14, grow = 1,
			ui.text{key = "question", "Save changes before leaving?", weight = "semibold"},
			ui.text{key = "which", x.dirty and (name .. " already had unsaved changes when you opened Settings.") or name, tone = "muted", wrap = true},
			ui.row{key = "actions", gap = 8, wrap = true,
				ui.button{key = "discard", label = "Discard", disabled = x.dirty, on_press = save(true, true)},
				ui.spacer{key = "gap", grow = 1},
				ui.button{key = "keep", label = "Keep editing", border = "line", on_press = ui.intent("keep")},
				ui.button{key = "save", label = "Save", bg = "hi", fg = "text_on_accent", on_press = save(true, false)}}}
	elseif doc == 0 then
		content = ui.column{key = "opening", grow = 1, pad = 22, gap = 12,
			ui.text{key = "status", err or "Waiting for the document…", tone = err and "error" or "muted", wrap = true},
			err == "no such file" and ui.button{key = "create", label = "Create " .. name, on_press = ui.intent("create")} or false}
	elseif st.preview then
		content = ui.scroll{key = "preview-body", grow = 1, pad = 22,
			preview and #preview <= 16384 and ui.markdown{key = "markdown", src = preview}
				or ui.text{key = "message", preview and "This document is too large to preview." or "Preview unavailable.", tone = "muted"}}
	else
		content = ui.surface{key = "shared-editor", kind = "editor", view = "doc:" .. doc, grow = 1, min_w = 120}
	end
	return ui.dialog{key = "settings-editor", label = "Settings editor", modal = true, replace_parent = true, w = compact and "grow" or 1200,
		grow = 1, max_h = 686, pad = 1, gap = 1, bg = "pop", on_toggle = st.leaving and ui.intent("keep") or back,
		ui.column{key = "editor", grow = 1,
			ui.row{key = "header", h = 49, gap = compact and 4 or 8, pad = compact and {0, 8} or {0, 12, 0, 18}, align = "center",
				ui.button{key = "back", label = "‹ Settings", disabled = st.leaving, on_press = back},
				ui.text{key = "breadcrumb", "Instructions / " .. name, w = "grow", clip = true, weight = "semibold"},
				ui.badge{key = "scope-tag", x.scope, max_w = compact and 90 or 320, clip = true, fg = "hi"},
				ui.button{key = "esc", label = "✕", h = 30, w = 32, disabled = st.leaving, on_press = close}},
			ui.separator{key = "top"},
			st.leaving and content or ui.row{key = "body", grow = 1, align = "stretch",
				not compact and ui.scroll{key = "context", w = 258, h = "grow", pad = {18, 12}, bg = "rail",
					ui.text{key = "label", "EDITING IN PLACE", tone = "muted", weight = "medium", pad = {15, 8, 7, 8}},
					ui.tab{key = "file", label = name, icon = "file_doc", active = true, bg = "sel", w = "grow", h = 31, pad = {0, 8}, disabled = st.leaving, on_press = source},
					ui.text{key = "path", x.path:gsub("^/Users/[^/]+/", "~/"), tone = "muted", w = 216, wrap = true, pad = {14, 8}},
					ui.text{key = "note", "Changes save to this file. No project tab is added.", tone = "muted", w = 216, wrap = true, pad = {0, 8, 14, 8}},
					ui.button{key = "return", label = "← Back to Instructions", h = 31, pad = {0, 8}, disabled = st.leaving, on_press = back}} or false,
				not compact and ui.separator{key = "divider"} or false,
				ui.column{key = "ide", grow = 1, bg = "bg_field",
					ui.row{key = "bar", h = 49, align = "center", gap = compact and 4 or 8, pad = compact and {0, 8} or {0, 12, 0, 18},
						ui.text{key = "title", name, weight = "semibold", clip = true},
						ui.text{key = "dirty", dirty and "Unsaved" or "", tone = "waiting", w = "grow", clip = true},
						ui.button{key = st.preview and "source" or "preview", label = st.preview and "Source" or "Preview", h = 30, pad = {0, 8}, border = "line",
							disabled = st.leaving or doc == 0 or x.path == "", on_press = st.preview and source or ui.intent("preview", {path = x.path})},
						ui.button{key = "save", save_key = true, h = 30, pad = {0, 8}, fg = "text_on_accent", bg = "hi", label = compact and "Save" or "Save ⌘S",
							disabled = not dirty or st.leaving, on_press = save(false, false)}},
					ui.separator{key = "rule"},
					doc ~= 0 and err and ui.text{key = "error", err, role = "alert", tone = "error", wrap = true, pad = 8} or false,
					content,
					st.preview and ui.text{key = "format", "Markdown · UTF-8", tone = "muted", pad = {7, 16}} or false}},
			ui.separator{key = "bottom"},
			ui.row{key = "bar", h = 48, pad = {7, 16}, align = "center", gap = 8,
				ui.text{key = "origin", "Return to " .. p.origin, tone = "muted", w = "grow", clip = true},
				ui.button{key = "done", label = "Done", h = 30, pad = {0, 8}, border = "line", bg = "bg_panel", disabled = st.leaving, on_press = close}}}}
end

local function adoption(p, st, l, i, plan, name)
	local path = p.can_adopt and l.path or ""
	local r = p.reply.command == "instructions_adopt" and p.reply.ok and p.reply.data or {}
	local harness = plan.harness
	local preview = path ~= "" and r.dry_run and r.source_path == path and (r.target == "global" or r.target == harness) and (r.digest or "") ~= ""
	local mode = st.mode_seq == p.seq and st.adopt_mode or (plan.mode == "replace" and "replace" or "append")
	local archive = r.can_archive == true and st.keep_source_seq ~= p.seq
	return N(ui.column, {key = "native:" .. i, gap = 7},
		ui.text{key = "path", path ~= "" and path or l.name or "Native file", tone = "secondary", wrap = true},
		ui.row{key = "targets", gap = 6, wrap = true,
			ui.button{key = "global", label = "Adopt into shared AGENTS.md…", disabled = path == "",
				on_press = path ~= "" and deck.act("instructions_adopt", {source_path = path, target = "global"}) or nil},
			ui.button{key = "adopt", label = "Adopt into " .. name .. "…", disabled = path == "",
				on_press = path ~= "" and deck.act("instructions_adopt", {source_path = path, target = harness}) or nil}},
		preview and st.cancelled_seq ~= p.seq and N(ui.column, {key = "preview", gap = 6},
			ui.text{key = "dest", "Copy to " .. r.dest_path, wrap = true},
			r.conflict and ui.text{key = "overwrite", "Confirming will overwrite the existing instructions in this file.", tone = "waiting", wrap = true},
			r.target == harness and ui.row{key = "delivery", gap = 6, wrap = true,
				ui.button{key = "append", label = "Append", selected = mode == "append", on_press = ui.intent("adopt_mode", {seq = p.seq, mode = "append"})},
				ui.button{key = "replace", label = "Replace", selected = mode == "replace", on_press = ui.intent("adopt_mode", {seq = p.seq, mode = "replace"})}},
			ui.toggle{key = "archive", label = archive and "Archive native copy (recommended)" or "Archive native copy", disabled = not r.can_archive, on = archive,
				on_toggle = ui.intent("archive", {seq = p.seq})},
			not r.can_archive and ui.text{key = "archive-reason", r.has_symlink_ancestor and "Archive disabled: inside a symlinked folder (copy-only)" or "Archive disabled: source is read-only (copy-only)", tone = "muted", wrap = true},
			ui.row{key = "actions", gap = 6, wrap = true,
				ui.button{key = "cancel", label = "Cancel", on_press = ui.intent("cancel_adoption", {seq = p.seq})},
				ui.button{key = "confirm", label = r.conflict and "Confirm overwrite" or "Confirm adoption",
					on_press = deck.act("instructions_adopt", {source_path = path, target = r.target, mode = r.target == harness and mode or nil,
						archive_source = archive, cleanup_symlinks = archive, expected_digest = r.digest})}}))
end

local function body(p, st, ctx)
	local pills, cards, unsupported = {}, {}, {}
	local plan = p.plans[1]
	for _, x in ipairs(p.plans) do if st.harness == x.harness then plan = x end end
	local harness = plan and plan.harness or "pi"
	local name = HARNESS_NAMES[harness] or harness
	local layers = {shared = p.shared}
	for _, file in ipairs(p.project_files) do layers[file.name] = file end
	local native = {}
	for _, l in ipairs(plan and plan.layers or {}) do
		if l.kind == "native_unmanaged" then native[#native + 1] = l
		elseif l.kind ~= "shared" then layers[l.kind] = l end
	end
	layers.project = layers["AGENTS.md"] or layers.project
	if st.editing and not (st.pending and p.finished and p.finished.seq == st.pending.seq and p.finished.doc == st.pending.doc) then
		return editor(p, st, layers[st.editing.key], ctx.profile == "compact")
	end
	for _, x in ipairs(p.plans) do
		local active = x.harness == harness
		if HARNESS_NAMES[x.harness] then pills[#pills + 1] = ui.tab{key = "harness:" .. x.harness, label = x.harness == "claude" and "Claude" or HARNESS_NAMES[x.harness] or x.harness,
			icon = HARNESS_NAMES[x.harness] and "harness_" .. x.harness or "file_agent", active = active, bg = active and "sel" or "bg_field",
			h = 29, pad = {0, 8}, on_press = ui.intent("harness", {id = x.harness})} end
		if not active then cards[#cards + 1] = plan_card(x) end
	end
	for _, h in ipairs(p.unsupported) do unsupported[#unsupported + 1] = HARNESS_NAMES[h] or h end
	local project = p.project and p.project.id or 0
	local preview
	if p.reply.command == "instruction_plan" and p.reply.ok and p.reply.data and (p.reply.data.project_id == project or p.local_user and p.reply.data.workspace == (p.project and p.project.workspace or "")) then
		for _, x in ipairs(p.reply.data.plans or {}) do if x.harness == harness then preview = x.managed_text end end
	end
	local adopt = {}
	if HARNESS_NAMES[harness] then
		for i, l in ipairs(native) do adopt[i] = adoption(p, st, l, i, plan, name) end
	end
	return N(ui.column, {key = "instructions", gap = 13, role = "region", label = "Shared instructions"},
		ui.text{key = "intro", "Write the common rules once. Add only what a project or harness does differently.", tone = "secondary", wrap = true},
		not p.local_user and ui.text{key = "here", "Edit at your Mac · " .. p.host, tone = "muted", wrap = true},
		ui.text{key = "shared-label", "SHARED BY PI, CLAUDE CODE, CODEX, ANTIGRAVITY AND COPILOT", tone = "muted", pad = {14, 0, 0, 0}, weight = "medium"},
		file_card("shared", "Shared AGENTS.md", p.shared, p.local_user, "Global", p.seq),
		p.project and ui.text{key = "project-label", (p.project.label or "Project"):upper(), tone = "muted", pad = {14, 0, 0, 0}, weight = "medium"},
		p.project and file_card("project", "Project instructions · AGENTS.md", layers.project or {}, p.local_user, p.project.label or "Project", p.seq),
		p.project and layers["CLAUDE.md"] and file_card("CLAUDE.md", "Claude Code · CLAUDE.md", layers["CLAUDE.md"], p.local_user, p.project.label or "Project", p.seq),
		ui.row{key = "additions", align = "center", gap = 6, wrap = true,
			ui.text{key = "title", "HARNESS ADDITIONS", tone = "muted", w = "grow", wrap = true},
			ui.row{key = "pills", gap = 2, pad = 2, wrap = true, bg = "bg_field", radius = "radius.md", table.unpack(pills)}},
		layers.harness_addition and file_card("harness_addition", name .. " only", layers.harness_addition, p.local_user, name, p.seq),
		plan and ui.column{key = "effective", gap = 12, pad = 15, bg = "rail", border = "line", radius = "radius.md",
			ui.row{key = "head", gap = 6, align = "center", ui.icon{key = "icon", name = "eye", fg = "hi"},
				ui.text{key = "title", "What " .. name .. " will receive", weight = "semibold", w = "grow", wrap = true},
				ui.button{key = "preview", label = "Preview", disabled = not p.can_preview, on_press = deck.act("instruction_plan", {project_id = project, harness = harness})}},
			preview and preview ~= "" and ui.markdown{key = "text", src = preview} or false, plan_card(plan)},
		layers.harness_addition and HARNESS_NAMES[harness] and ui.row{key = "mode", gap = 5, wrap = true,
			ui.button{key = "inherit", label = "Inherit", selected = plan.mode == "inherit", disabled = not p.local_user, on_press = deck.act("instructions_set", {target = harness, mode = "inherit"})},
			ui.button{key = "append", label = "Append", selected = plan.mode == "append", disabled = not p.local_user, on_press = deck.act("instructions_set", {target = harness, mode = "append"})},
			ui.button{key = "replace", label = "Replace", selected = plan.mode == "replace", disabled = not p.local_user, on_press = deck.act("instructions_set", {target = harness, mode = "replace"})}},
		#adopt > 0 and ui.column{key = "adoptions", gap = 4, table.unpack(adopt)},
		ui.button{key = "apply", h = 29, label = "Apply to every harness", disabled = not p.local_user, fg = "hi", bg = "sel", on_press = deck.act("instruction_plan", {project_id = project, apply = true})},
		#unsupported > 0 and ui.text{key = "unsupported", "No instruction support: " .. table.concat(unsupported, ", "), tone = "muted", wrap = true},
		table.unpack(cards))
end

-- The window has a single result slot. Keep the acknowledged leave across later replies.
local finished
return ui.component{
	id = "deckhand.instructions",
	state = {schema = 1, defaults = {harness = "pi"}, retain = {"editing", "harness", "preview", "pending"}},
	select = function(v)
		local t = v.tools or {}
		local ins = t.instructions or {}
		local status = v.status or {}
		local allowed = status.allowed or {}
		local local_user = (v.client or {}).platform == "macos" and allowed.instructions_set ~= false and (v.settings or {}).can_manage_tools ~= false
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
		harness = function(st, a) st.harness = a.id end,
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
			if a.path ~= "" then deck.actions.dispatch(deck.act("open_file", {path = a.path, background = true})) end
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
