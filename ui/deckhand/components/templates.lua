-- deckhand.templates: Context and reusable setups (D09). The context line says what this
-- agent uses here (project, harness, tools on, changes waiting for a reload or restart); Setup
-- Templates save a named harness, model and tool selection (references only: never credentials,
-- consent or terminal data) and link a project to one, Live (it follows the template's edits)
-- or Pinned (it keeps one revision). Each linked project's preview says, per selection, whether
-- it applies, is blocked, missing, overridden locally (a local choice no sync touches) or
-- unmanaged (the harness manages that kind itself). Sync all Live links, Unlink (the choices
-- stay, as the project's own) and Undo (the last change's ledger group) are here too.
--
-- Reads deck.view.tools only.

local function N(ctor, props, ...)
	for i = 1, select("#", ...) do
		local c = select(i, ...)
		if c then props[#props + 1] = c end
	end
	return ctor(props)
end

local STATUS_TONES = {applies = "done", blocked = "error", missing = "error", overridden_locally = "waiting", unmanaged = "secondary"}
local STATUS_NAMES = {applies = "Applies", blocked = "Blocked", missing = "Missing", overridden_locally = "Overridden locally", unmanaged = "Unmanaged"}

-- what applying a selection here would do, from the resolver's answer (template_preview_sync's rules)
local function local_status(items, sel)
	for _, t in ipairs(items) do
		if t.id == sel.id then
			local r = t.here or t.global or {}
			if r.source == "external" then return "unmanaged" end
			if r.source == "unsupported" or r.source == "restricted" or r.source == "lock" or r.source == "missing" then return "blocked" end
			if r.source == "workspace" then return "overridden_locally" end
			return "applies"
		end
	end
	return "missing"
end

local function context_line(p)
	local on, pending = 0, 0
	for _, t in ipairs(p.items) do
		local r = t.here or t.global or {}
		if r.on then on = on + 1 end
		if r.runtime == "pending_reload" or r.runtime == "restart_required" then pending = pending + 1 end
	end
	local where = p.project and (p.project.label ~= "" and p.project.label or "This project") or "No project"
	local harness = p.project and p.project.harness ~= "" and p.project.harness or "no agent focused"
	return N(ui.row, {key = "context", gap = 6, align = "center", wrap = true, role = "status", label = "Context"},
		ui.text{key = "where", where, weight = "semibold"},
		ui.text{key = "harness", harness, tone = "secondary"},
		ui.badge{key = "tools", on .. " tools", tone = "accent"},
		pending > 0 and ui.badge{key = "pending", pending .. " change" .. (pending == 1 and "" or "s") .. " pending", tone = "waiting"})
end

local function link_of(p, tid)
	for _, l in ipairs(p.links) do
		if l.template == tid and p.project and l.project == p.project.id then return l end
	end
	return nil
end

local function preview_rows(key, list)
	local kids, applies = {}, 0
	for i, x in ipairs(list) do
		if x.status == "applies" then applies = applies + 1 end
		kids[#kids + 1] = N(ui.row, {key = "sel:" .. i, gap = 6, align = "center", wrap = true},
			ui.text{key = "id", x.id, wrap = true},
			ui.text{key = "mode", x.mode, tone = "muted"},
			ui.badge{key = "status", STATUS_NAMES[x.status] or x.status, tone = STATUS_TONES[x.status] or "muted"},
			(x.reason or "") ~= "" and ui.text{key = "reason", x.reason, tone = "muted", wrap = true})
	end
	return ui.column{key = key, gap = 5, pad = {8, 10}, bg = "rail", radius = "radius.md", role = "list",
		ui.text{key = "summary", #list > 0 and ("Preview · " .. applies .. " of " .. #list .. " apply") or "No tool selections", tone = "secondary", weight = "medium"},
		table.unpack(kids),
	}
end

local function template_card(p, t)
	local l = link_of(p, t.id)
	local pid = p.project and p.project.id or 0
	local preview
	if l then
		preview = preview_rows("preview", (l.preview or {}).items or {})
	else
		local list = {}
		for _, s in ipairs(t.selections or {}) do list[#list + 1] = {id = s.id, mode = s.mode, status = local_status(p.items, s)} end
		preview = preview_rows("preview", list)
	end
	local linked = 0
	for _, x in ipairs(p.links) do if x.template == t.id and x.mode == "live" then linked = linked + 1 end end
	return N(ui.column, {key = "template:" .. t.id, gap = 8, pad = {10, 12}, bg = "pop", border = "line", radius = "radius.md", role = "group", label = t.name},
		N(ui.row, {key = "head", gap = 6, align = "center", wrap = true},
			ui.text{key = "name", t.name, weight = "semibold"},
			ui.badge{key = "rev", "rev " .. t.rev, tone = "muted"},
			ui.badge{key = "harness", t.harness, tone = "secondary"},
			(t.model or "") ~= "" and ui.text{key = "model", t.model, tone = "muted", wrap = true},
			l and ui.badge{key = "link", l.mode == "live" and "Live" or ("Pinned · rev " .. l.pinned_rev), tone = l.mode == "live" and "accent" or "secondary"},
			l and l.mode == "live" and ui.badge{key = "sync_state", l.applied_rev == t.rev and "Synced" or "Sync pending", tone = l.applied_rev == t.rev and "done" or "waiting"},
			l and #(l.overrides or {}) > 0 and ui.badge{key = "overrides", #l.overrides .. " local override" .. (#l.overrides == 1 and "" or "s"), tone = "waiting"}),
		preview,
		N(ui.row, {key = "actions", gap = 4, justify = "end", wrap = true},
			pid ~= 0 and not l and ui.button{key = "live", disabled = p.locked, h = 27, pad = {0, 8}, label = "Apply · Live", bg = "sel", fg = "hi",
				on_press = deck.act("setup_template_apply", {template_id = t.id, project_id = pid, mode = "live"})},
			pid ~= 0 and not l and ui.button{key = "pinned", disabled = p.locked, h = 27, pad = {0, 8}, label = "Apply · Pinned", fg = "hi",
				on_press = deck.act("setup_template_apply", {template_id = t.id, project_id = pid, mode = "pinned"})},
			l and ui.button{key = "unlink", disabled = p.locked, h = 27, pad = {0, 8}, label = "Unlink", on_press = deck.act("setup_template_unlink", {project_id = pid})},
			linked > 0 and ui.button{key = "sync", disabled = p.locked, h = 27, pad = {0, 8}, label = "Sync " .. linked .. " Live", fg = "hi", bg = "sel", icon = "refresh", on_press = deck.act("setup_template_sync", {template_id = t.id})},
			ui.button{key = "edit", disabled = p.locked, h = 27, pad = {0, 8}, label = "Edit", on_press = ui.intent("edit", {id = t.id, name = t.name, harness = t.harness})}))
end

-- the selections a new template saves: this project's own choices (its workspace entries, a
-- template's included), on or off; never what is only on by default (global) or locked
local function selections(p)
	local out = {}
	if not p.project then return out end
	for _, t in ipairs(p.items) do
		local r = t.here or {}
		if r.source == "workspace" or r.source == "template" then out[#out + 1] = t.id .. (r.on and "=on" or "=off") end
	end
	return out
end

local function template_of(p, id)
	for _, t in ipairs(p.templates) do if t.id == id then return t end end
	return nil
end

-- Save: a new template takes this project's choices; an edit keeps the template's own
-- selections and model (whatever project is focused, or none)
local function editor(p, st)
	local harness = st.harness ~= "" and st.harness or (p.project and p.project.harness ~= "" and p.project.harness or "pi")
	local args = {name = st.name, harness = harness}
	local missing = false
	if st.edit_id ~= "" then
		local t = template_of(p, st.edit_id)
		missing = t == nil
		args.id, args.selections = st.edit_id, {}
		for _, s in ipairs(t and t.selections or {}) do args.selections[#args.selections + 1] = s.id .. "=" .. s.mode end
		if t and (t.model or "") ~= "" then args.model = t.model end
	else
		args.selections = selections(p)
	end
	return ui.column{key = "editor", gap = 8, pad = {10, 12}, bg = "pop", border = "line", radius = "radius.md", role = "group", label = "Save a setup",
		ui.text{key = "title", st.edit_id ~= "" and "Edit setup" or "Save this project's setup", weight = "semibold"},
		ui.field{key = "name", bg = "bg_field", value = st.name, placeholder = "Setup name", on_change = ui.intent("name")},
		ui.text{key = "what", #args.selections .. " tools on " .. harness .. " (references only: never credentials or approvals)", tone = "muted", wrap = true},
		ui.row{key = "actions", gap = 4, justify = "end", wrap = true,
			ui.button{key = "save", h = 27, pad = {0, 8}, fg = "hi", bg = "sel", label = "Save", disabled = p.locked or st.name == "" or missing, on_press = deck.act("setup_template_save", args)},
			ui.button{key = "cancel", h = 27, pad = {0, 8}, label = "Cancel", on_press = ui.intent("cancel")},
		},
	}
end

local function body(p, st, compact)
	local cards = {}
	for _, t in ipairs(p.templates) do cards[#cards + 1] = template_card(p, t) end
	local undo = p.undo.area == "templates" and (p.undo.change_id or 0) > 0
	return N(ui.column, {key = "templates", gap = 10, grow = 1, role = "region", label = "Setup templates"},
		context_line(p),
		p.locked and ui.text{key = "here", "Edit at your Mac · " .. p.host, tone = "muted", wrap = true},
		N(ui.row, {key = "head", gap = 6, align = "center", wrap = true},
			ui.text{key = "title", "Setup templates", weight = "semibold"},
			ui.spacer{key = "gap", grow = 1},
			undo and ui.button{key = "undo", h = 27, pad = {0, 8}, fg = "hi", bg = "selected", label = "Undo", on_press = deck.act("ledger_undo", {change_id = p.undo.change_id})},
			not st.editing and ui.button{key = "new", h = 27, pad = {0, 8}, label = "Save setup…", icon = "plus", bg = "sel", fg = "hi", on_press = ui.intent("edit", {id = "", name = "", harness = ""}), disabled = p.locked or not p.project}),
		(p.error or "") ~= "" and ui.text{key = "error", p.error, tone = "error", wrap = true, role = "alert"},
		st.editing and editor(p, st),
		#cards == 0 and ui.text{key = "empty", "No setups saved yet", tone = "muted"},
		table.unpack(cards))
end

return ui.component{
	id = "deckhand.templates",
	state = {schema = 1, defaults = {editing = false, edit_id = "", name = "", harness = ""}},
	select = function(v)
		local t = v.tools or {}
		local tp = t.templates or {}
		return {
			locked = (v.settings or {}).can_manage_tools == false, host = (v.status or {}).host_name or "Deckhand host",
			templates = tp.items or {}, links = tp.links or {}, error = tp.error, undo = t.undo or {},
			items = (t.catalog or {}).items or {}, project = type(t.project) == "table" and t.project or nil,
		}
	end,
	render = function(p, st, ctx) return body(p, st, false) end,
	compact = function(p, st, ctx) return body(p, st, true) end,
	intents = {
		edit = function(st, a)
			st.editing = not (st.editing and (a.id or "") == st.edit_id)
			st.edit_id, st.name, st.harness = a.id or "", a.name or "", a.harness or ""
		end,
		cancel = function(st) st.editing, st.edit_id, st.name, st.harness = false, "", "", "" end,
		name = function(st, a) st.name = a.value or "" end,
	},
}
