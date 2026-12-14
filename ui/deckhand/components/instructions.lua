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

local function file_card(key, title, file, local_user)
	local path = file.path or ""
	local available = (file.doc or 0) > 0 or path ~= ""
	local display = #path > 60 and ("…/" .. (path:match("([^/]+/[^/]+/[^/]+)$") or file.name or "AGENTS.md")) or path
	return ui.row{key = key, gap = 10, pad = 14, min_h = 66, align = "center", border = "line", bg = "bg_panel", radius = "radius.md",
		ui.icon{key = "icon", name = "file_doc", fg = "hi"},
		ui.column{key = "title", w = "grow", gap = 4,
			ui.text{key = "name", title, weight = "semibold", wrap = true},
			ui.text{key = "path", display ~= "" and display or ((file.name or "") ~= "" and file.name or "Set the main folder in Settings first"), tone = "muted", clip = true}},
		local_user and available and ui.button{key = "edit", label = "Edit here →", h = 29, pad = {0, 8}, bg = "pop", border = "line",
			on_press = ui.intent("edit", {key = key, path = path})} or false}
end

local function editor(p, st, file)
	local doc = file.doc or 0
	if doc == 0 then
		return ui.column{key = "opening", gap = 8,
			ui.text{key = "status", p.reply.ok == false and p.reply.error or "Waiting for the document…", tone = "muted", wrap = true},
			ui.button{key = "cancel", label = "Back", on_press = ui.intent("leave")}}
	end
	local save = deck.act("doc_save", {doc_id = doc})
	local data = p.reply.command == "doc_open" and p.reply.ok and p.reply.data or {}
	local preview = st.preview and data.doc_id == doc and data.text
	return ui.column{key = "editor", gap = 9, pad = 10, bg = "bg_panel", border = "line", radius = "radius.md",
		ui.row{key = "bar", gap = 6, align = "center", wrap = true,
			ui.text{key = "title", file.name or "AGENTS.md", weight = "semibold"},
			ui.badge{key = "dirty", file.dirty and "Unsaved" or "Saved", tone = file.dirty and "waiting" or "done"},
			ui.button{key = "preview", label = "Preview", selected = st.preview, disabled = (file.path or "") == "",
				on_press = ui.intent("preview", {path = file.path})},
			ui.button{key = "source", label = "Source", selected = not st.preview, on_press = ui.intent("preview")},
			ui.button{key = "save", h = 29, pad = {0, 9}, fg = "text_on_accent", bg = "hi", label = "Save ⌘S", disabled = not file.dirty, on_press = save},
			ui.button{key = "done", label = "Done", on_press = ui.intent("leave", {dirty = file.dirty})}},
		st.leaving and file.dirty and ui.column{key = "confirm", gap = 7, bg = "rail", pad = 12,
			ui.text{key = "question", "Save changes before leaving?", weight = "semibold"},
			ui.row{key = "actions", gap = 6, wrap = true,
				ui.button{key = "discard", label = "Discard", on_press = ui.intent("leave", {doc = doc, discard = true})},
				ui.button{key = "keep", label = "Keep editing", on_press = ui.intent("keep")},
				ui.button{key = "save", label = "Save", bg = "sel", on_press = ui.intent("leave", {doc = doc})}}} or false,
		st.preview and ui.scroll{key = "preview-body", h = 340,
			preview and ui.markdown{key = "markdown", src = preview} or ui.text{key = "message", "Choose Preview to refresh this document.", tone = "muted"}}
			or ui.surface{key = "shared-editor", kind = "editor", view = "doc:" .. doc, h = 340, min_w = 200},
		ui.text{key = "footer", "Markdown · UTF-8", tone = "muted"}}
end

local function body(p, st)
	local pills, cards, unsupported = {}, {}, {}
	local plan = p.plans[1]
	for _, x in ipairs(p.plans) do if st.harness == x.harness then plan = x end end
	local harness = plan and plan.harness or "pi"
	local name = HARNESS_NAMES[harness] or harness
	local layers = {shared = p.shared}
	local native = {}
	for _, l in ipairs(plan and plan.layers or {}) do
		if l.kind == "native_unmanaged" then native[#native + 1] = l
		elseif l.kind ~= "shared" then layers[l.kind] = l end
	end
	if st.editing and layers[st.editing] then return ui.column{key = "instructions", editor(p, st, layers[st.editing])} end
	for _, x in ipairs(p.plans) do
		local active = x.harness == harness
		if x.harness == "pi" or x.harness == "claude" or x.harness == "codex" then pills[#pills + 1] = ui.tab{key = "harness:" .. x.harness, label = x.harness == "claude" and "Claude" or HARNESS_NAMES[x.harness] or x.harness,
			icon = HARNESS_NAMES[x.harness] and "harness_" .. x.harness or "file_agent", active = active, bg = active and "sel" or "bg_field",
			h = 29, pad = {0, 8}, on_press = ui.intent("harness", {id = x.harness})} end
		if not active then cards[#cards + 1] = plan_card(x) end
	end
	for _, h in ipairs(p.unsupported) do unsupported[#unsupported + 1] = HARNESS_NAMES[h] or h end
	local project = p.project and p.project.id or 0
	local preview
	if p.reply.command == "instruction_plan" and p.reply.ok and p.reply.data and p.reply.data.workspace == (p.project and p.project.workspace or "") then
		for _, x in ipairs(p.reply.data.plans or {}) do if x.harness == harness then preview = x.managed_text end end
	end
	local adopt = {}
	if p.local_user and (harness == "pi" or harness == "claude" or harness == "codex") then
		for i, l in ipairs(native) do if (l.path or "") ~= "" then
			local r = p.reply.command == "instructions_adopt" and p.reply.ok and p.reply.data or {}
			local digest = r.dry_run and r.source_path == l.path and r.target == harness and r.digest or nil
			adopt[#adopt + 1] = ui.row{key = "native:" .. i, gap = 7,
				ui.text{key = "path", l.path, w = "grow", tone = "secondary", wrap = true},
				ui.button{key = "adopt", label = digest and "Confirm adoption" or "Adopt…", disabled = digest and r.conflict or false,
					on_press = deck.act("instructions_adopt", {source_path = l.path, target = harness, mode = "append", expected_digest = digest})}}
		end end
	end
	return N(ui.column, {key = "instructions", gap = 13, role = "region", label = "Shared instructions"},
		ui.text{key = "intro", "Write the common rules once. Add only what a project or harness does differently.", tone = "secondary", wrap = true},
		ui.text{key = "shared-label", "SHARED BY PI, CLAUDE CODE AND CODEX", tone = "muted", pad = {14, 0, 0, 0}, weight = "medium"},
		file_card("shared", "Shared AGENTS.md", p.shared, p.local_user),
		p.project and ui.text{key = "project-label", (p.project.label or "Project"):upper(), tone = "muted", pad = {14, 0, 0, 0}, weight = "medium"},
		p.project and file_card("project", "Project instructions", layers.project or {}, p.local_user),
		ui.row{key = "additions", align = "center", gap = 6,
			ui.text{key = "title", "HARNESS ADDITIONS", tone = "muted", w = "grow", wrap = true},
			ui.row{key = "pills", gap = 2, pad = 2, wrap = true, bg = "bg_field", radius = "radius.md", table.unpack(pills)}},
		layers.harness_addition and file_card("harness_addition", name .. " only", layers.harness_addition, p.local_user),
		plan and ui.column{key = "effective", gap = 12, pad = 15, bg = "rail", border = "line", radius = "radius.md",
			ui.row{key = "head", gap = 6, align = "center", ui.icon{key = "icon", name = "eye", fg = "hi"},
				ui.text{key = "title", "What " .. name .. " will receive", weight = "semibold", w = "grow", wrap = true},
				p.local_user and ui.button{key = "preview", label = "Preview", on_press = deck.act("instruction_plan", {project_id = project, harness = harness})} or false},
			preview and preview ~= "" and ui.markdown{key = "text", src = preview} or false, plan_card(plan)},
		layers.harness_addition and (layers.harness_addition.path or "") ~= "" and p.local_user and (harness == "pi" or harness == "claude" or harness == "codex") and ui.row{key = "mode", gap = 5, wrap = true,
			ui.button{key = "inherit", label = "Inherit", on_press = deck.act("instructions_set", {target = harness, mode = "inherit"})},
			ui.button{key = "append", label = "Append", on_press = deck.act("instructions_set", {target = harness, mode = "append"})},
			ui.button{key = "replace", label = "Replace", on_press = deck.act("instructions_set", {target = harness, mode = "replace"})}},
		#adopt > 0 and ui.column{key = "adoptions", gap = 4, table.unpack(adopt)},
		ui.button{key = "apply", h = 29, label = "Apply to every harness", fg = "hi", bg = "sel", on_press = deck.act("instruction_plan", {project_id = project, apply = true})},
		#unsupported > 0 and ui.text{key = "unsupported", "No instruction support: " .. table.concat(unsupported, ", "), tone = "muted", wrap = true},
		table.unpack(cards))
end

return ui.component{
	id = "deckhand.instructions",
	state = {schema = 1, defaults = {harness = "pi"}},
	select = function(v)
		local t = v.tools or {}
		local ins = t.instructions or {}
		local local_user = (v.client or {}).platform == "macos"
		local reply = local_user and (v.window or {}).last_result or {}
		if reply.command ~= "instruction_plan" and reply.command ~= "doc_open" and reply.command ~= "instructions_adopt" and reply.command ~= "open_file" then reply = {} end
		return {shared = ins.shared or {}, plans = ins.plans or {}, unsupported = ins.unsupported or {},
			project = type(t.project) == "table" and t.project or nil, local_user = local_user, reply = reply}
	end,
	render = body, compact = body,
	intents = {
		harness = function(st, a) st.harness = a.id end,
		edit = function(st, a)
			st.editing, st.preview, st.leaving = a.key, false, false
			if a.path ~= "" then deck.actions.dispatch(deck.act("open_file", {path = a.path, background = true})) end
		end,
		preview = function(st, a)
			st.preview = a.path ~= nil
			if a.path then deck.actions.dispatch(deck.act("doc_open", {path = a.path})) end
		end,
		leave = function(st, a)
			if a.dirty then st.leaving = true; return end
			if a.doc then deck.actions.dispatch(deck.act(a.discard and "doc_reload" or "doc_save", {doc_id = a.doc})) end
			st.editing, st.leaving, st.preview = nil, false, false
		end,
		keep = function(st) st.leaving = false end,
	},
}
