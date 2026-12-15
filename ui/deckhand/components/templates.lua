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

local k = ui.kit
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
	local harness = p.project and (p.project.harness or "") ~= "" and p.project.harness or "no agent focused"
	return ui.column{key = "context", gap = 4, role = "status", label = "Context",
		k.key_value{key = "where", label = "Project", value = where .. " · " .. harness},
		k.key_value{key = "tools", label = "Enabled", value = on .. " tools"},
		pending > 0 and k.key_value{key = "pending", label = "Pending", value = pending .. " change" .. (pending == 1 and " needs" or "s need") .. " a reload or restart"} or false}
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
		kids[#kids + 1] = ui.column{key = "sel:" .. i, gap = 4, role = "listitem",
			ui.row{key = "choice", gap = 8, align = "start", wrap = true,
				ui.text{key = "id", x.id, w = "grow", wrap = true},
				ui.text{key = "mode", x.mode, tone = "secondary"},
				ui.text{key = "status", STATUS_NAMES[x.status] or x.status, tone = (x.status == "missing" or x.status == "blocked") and "error" or "default", wrap = true}},
			(x.reason or "") ~= "" and ui.text{key = "reason", x.reason, tone = "secondary", wrap = true} or false}
	end
	return ui.column{key = key, gap = 8, role = "list",
		ui.text{key = "summary", #list > 0 and ("Preview · " .. applies .. " of " .. #list .. " apply") or "No tool selections", tone = "secondary"},
		table.unpack(kids)}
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
	local overrides = l and #(l.overrides or {}) or 0
	return k.card{key = "template:" .. t.id, w = "grow", role = "group", label = t.name,
		k.section{key = "head", label = t.name, action = k.button{key = "edit", intent = "quiet", label = "Edit", disabled = p.locked,
			on_press = ui.intent("edit", {id = t.id, name = t.name, harness = t.harness})}},
		ui.text{key = "rev", t.harness .. ((t.model or "") ~= "" and " · " .. t.model or "") .. " · Revision " .. t.rev, tone = "secondary", wrap = true},
		l and ui.row{key = "connection", gap = 8, wrap = true,
			ui.text{key = "link", l.mode == "live" and "Live" or "Pinned · revision " .. l.pinned_rev, weight = "medium"},
			l.mode == "live" and ui.text{key = "sync_state", l.applied_rev == t.rev and "Synced" or "Sync pending", tone = "secondary"} or false,
			overrides > 0 and ui.text{key = "overrides", overrides .. " local override" .. (overrides == 1 and "" or "s"), tone = "secondary"} or false} or false,
		ui.separator{key = "line"}, preview, ui.separator{key = "bottom"},
		pid ~= 0 and not l and ui.text{key = "effect", "Live follows future edits. Pinned keeps revision " .. t.rev .. ".", tone = "secondary", wrap = true} or false,
		k.toolbar{key = "actions", label = "Setup actions for " .. t.name,
			pid ~= 0 and not l and k.button{key = "live", disabled = p.locked, label = "Apply · Live",
				on_press = deck.act("setup_template_apply", {template_id = t.id, project_id = pid, mode = "live"})} or false,
			pid ~= 0 and not l and k.button{key = "pinned", disabled = p.locked, label = "Apply · Pinned",
				on_press = deck.act("setup_template_apply", {template_id = t.id, project_id = pid, mode = "pinned"})} or false,
			linked > 0 and k.button{key = "sync", disabled = p.locked, label = "Sync " .. linked .. " Live " .. (linked == 1 and "project" or "projects"), icon = "refresh", on_press = deck.act("setup_template_sync", {template_id = t.id})} or false,
			l and k.button{key = "unlink", intent = "quiet", disabled = p.locked, label = "Unlink project", on_press = deck.act("setup_template_unlink", {project_id = pid})} or false}}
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
	local harness = st.harness ~= "" and st.harness or (p.project and (p.project.harness or "") ~= "" and p.project.harness or "pi")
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
	return k.card{key = "editor", role = "group", label = "Save a setup",
		k.section{key = "title", label = st.edit_id ~= "" and "Edit setup" or "Save this project's setup"},
		k.field{key = "name", label = "Setup name", value = st.name, on_change = ui.intent("name"), error = missing and "This setup no longer exists." or nil},
		ui.text{key = "what", #args.selections .. " tools on " .. harness .. " (references only: never credentials or approvals)", tone = "secondary", wrap = true},
		k.toolbar{key = "actions", label = "Edit setup", justify = "end",
			k.button{key = "cancel", label = "Cancel", intent = "quiet", on_press = ui.intent("cancel")},
			k.button{key = "save", label = "Save", intent = "primary", disabled = p.locked or not st.name:find("%S") or missing, on_press = deck.act("setup_template_save", args)}}}
end

local function body(p, st)
	local cards = {}
	for _, t in ipairs(p.templates) do cards[#cards + 1] = template_card(p, t) end
	local undo = p.undo.area == "templates" and (p.undo.change_id or 0) > 0
	return ui.column{key = "templates", gap = 12, grow = 1, role = "region", label = "Setup templates",
		context_line(p),
		p.locked and ui.text{key = "here", "Edit at your Mac · " .. p.host, tone = "secondary", wrap = true} or false,
		not p.project and k.feedback{key = "no_project", kind = "unavailable", label = "Select a project to apply or save a setup."} or false,
		k.toolbar{key = "head", label = "Manage setups",
			not st.editing and k.button{key = "new", label = "Save setup…", icon = "plus", on_press = ui.intent("edit", {id = "", name = "", harness = ""}), disabled = p.locked or not p.project} or false,
			undo and k.button{key = "undo", intent = "quiet", label = "Undo", on_press = deck.act("ledger_undo", {change_id = p.undo.change_id})} or false},
		(p.error or "") ~= "" and k.feedback{key = "error", kind = "error", label = "Couldn’t update the setup", detail = p.error} or false,
		st.editing and editor(p, st) or false,
		#cards == 0 and k.feedback{key = "empty", label = "No setups saved yet"} or false,
		table.unpack(cards)}
end

return ui.component{
	id = "deckhand.templates",
	state = {schema = 1, retain = {"editing", "edit_id", "name", "harness"}, defaults = {editing = false, edit_id = "", name = "", harness = ""}},
	select = function(v)
		local t = v.tools or {}
		local tp = t.templates or {}
		return {
			locked = (v.settings or {}).can_manage_tools == false, host = (v.status or {}).host_name or "Deckhand host",
			templates = tp.items or {}, links = tp.links or {}, error = tp.error, undo = t.undo or {},
			items = (t.catalog or {}).items or {}, project = type(t.project) == "table" and t.project or nil,
		}
	end,
	render = body,
	intents = {
		edit = function(st, a)
			st.editing = not (st.editing and (a.id or "") == st.edit_id)
			st.edit_id, st.name, st.harness = a.id or "", a.name or "", a.harness or ""
		end,
		cancel = function(st) st.editing, st.edit_id, st.name, st.harness = false, "", "", "" end,
		name = function(st, a) st.name = a.value or "" end,
	},
}
