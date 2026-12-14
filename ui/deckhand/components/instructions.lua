-- deckhand.instructions: Shared Instructions (D07). One shared AGENTS.md, edited in place with
-- the real editor (a ui.surface on the core Document Service's buffer: Lua never sees its
-- text), and per harness the effective instructions in that adapter's own order: the shared
-- AGENTS.md, the project's AGENTS.md, the harness addition and the native files Deckhand does
-- not manage. Each layer says how it arrives (managed: in the text Deckhand delivers; native:
-- the harness reads the file itself; excluded: not delivered, and why), conflicts are called
-- out, and the apply evidence says fresh, stale or none. Apply writes every harness's plan
-- through the ledger (instruction_plan apply); Undo takes one back (ledger_undo).
--
-- Reads deck.view.tools.instructions (and its project) only.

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
			ui.badge{key = "apply", "Apply · " .. plan.apply, tone = "muted"},
			#conflicts > 0 and ui.badge{key = "conflicts", #conflicts .. " conflict" .. (#conflicts == 1 and "" or "s"), tone = "error"},
			ui.spacer{key = "gap", grow = 1},
			(plan.change_id or 0) > 0 and ui.button{key = "undo", h = 27, pad = {0, 8}, fg = "hi", bg = "selected", label = "Undo",
				on_press = deck.act("ledger_undo", {change_id = plan.change_id})}),
		(plan.reason or "") ~= "" and ui.text{key = "why", plan.reason, tone = "muted", wrap = true},
		ui.column{key = "layers", bg = "rail", radius = "radius.md", pad = {8, 10}, gap = 6, role = "list", table.unpack(layers)},
		#conflicts > 0 and ui.column{key = "conflict-list", gap = 2, table.unpack(conflicts)})
end

local function editor(p, st)
	local sh = p.shared
	if (sh.doc or 0) > 0 and st.editing then
		return ui.column{key = "editor", gap = 8, pad = 10, bg = "pop", border = "line", radius = "radius.md", grow = 1,
			ui.row{key = "bar", gap = 6, align = "center", wrap = true,
				ui.text{key = "title", "AGENTS.md", weight = "semibold"},
				ui.badge{key = "scope", "Global", fg = "purple"},
				ui.badge{key = "dirty", sh.dirty and "Unsaved" or "Saved", tone = sh.dirty and "waiting" or "done"},
				ui.spacer{key = "gap", grow = 1},
				ui.button{key = "save", h = 27, pad = {0, 8}, fg = "hi", bg = "sel", label = "Save", disabled = not sh.dirty, on_press = deck.act("doc_save", {doc_id = sh.doc})},
				ui.button{key = "done", h = 27, pad = {0, 8}, label = "Done", on_press = ui.intent("edit", {on = false})},
			},
			ui.surface{key = "shared-editor", kind = "editor", view = "doc:" .. sh.doc, grow = 1, min_h = 160, min_w = 200},
		}
	end
	local open
	if (sh.doc or 0) > 0 then
		open = ui.button{key = "edit", h = 27, pad = {0, 8}, label = "Edit", fg = "hi", bg = "sel", icon = "compose", on_press = ui.intent("edit", {on = true})}
	elseif (sh.path or "") ~= "" then
		open = ui.button{key = "edit", h = 27, pad = {0, 8}, label = "Open", fg = "hi", bg = "sel", on_press = deck.act("doc_open", {path = sh.path})}
	else
		open = ui.text{key = "edit", sh.present and "Edit it at your Mac" or "No notes folder yet: set the main folder first", tone = "muted", wrap = true}
	end
	return ui.row{key = "editor", gap = 6, align = "center", wrap = true, bg = "pop", border = "line", pad = 12, radius = "radius.md",
		ui.text{key = "title", "AGENTS.md", weight = "semibold"},
		ui.badge{key = "scope", "Global", fg = "purple"},
		ui.badge{key = "state", sh.dirty and "Unsaved" or (sh.present and "Shared" or "Not set up"), tone = sh.dirty and "waiting" or (sh.present and "done" or "muted")},
		ui.spacer{key = "gap", grow = 1},
		open,
	}
end

local function body(p, st, compact)
	local cards = {}
	for _, plan in ipairs(p.plans) do cards[#cards + 1] = plan_card(plan) end
	local unsupported = {}
	for _, h in ipairs(p.unsupported) do unsupported[#unsupported + 1] = HARNESS_NAMES[h] or h end
	local scope = p.project and ("Effective for " .. (p.project.label ~= "" and p.project.label or "this project")) or "Effective without a project"
	return N(ui.column, {key = "instructions", gap = 10, grow = 1, role = "region", label = "Shared instructions"},
		editor(p, st),
		N(ui.row, {key = "actions", gap = 6, align = "center", wrap = true},
			ui.badge{key = "kind", p.project and "Project" or "Global", tone = "accent"},
			ui.text{key = "scope", scope, tone = "secondary", wrap = true},
			ui.spacer{key = "gap", grow = 1},
			ui.button{key = "apply", h = 27, pad = {0, 8}, label = "Apply to every harness", fg = "hi", bg = "sel",
				on_press = deck.act("instruction_plan", {project_id = p.project and p.project.id or 0, apply = true})}),
		#unsupported > 0 and ui.text{key = "unsupported", "No instruction support: " .. table.concat(unsupported, ", "), tone = "muted", wrap = true},
		#cards == 0 and ui.text{key = "empty", "No effective instructions yet", tone = "muted"},
		table.unpack(cards))
end

return ui.component{
	id = "deckhand.instructions",
	state = {schema = 1, defaults = {editing = false}},
	select = function(v)
		local t = v.tools or {}
		local ins = t.instructions or {}
		return {
			shared = ins.shared or {}, plans = ins.plans or {}, unsupported = ins.unsupported or {},
			project = type(t.project) == "table" and t.project or nil,
		}
	end,
	render = function(p, st, ctx) return body(p, st, false) end,
	compact = function(p, st, ctx) return body(p, st, true) end,
	intents = {
		edit = function(st, a) st.editing = a.on == true end,
	},
}
