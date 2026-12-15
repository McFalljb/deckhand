-- Review only the submitted values. An edited copy is a separate proposal,
-- never the overlay identified by the Approve and Reject actions.
local k = ui.kit
local FIELDS = {{"min_version", "Minimum version"}, {"install_cmd", "Install command"}, {"update_cmd", "Update command"}}

local function form(p, st, x)
	local id, content = x.id or "new", x.content or {}
	local fields, args = {}, {harness = x.harness, row_id = x.row_id}
	local function field(name, label, initial)
		local value = st.values[name] or initial or ""
		if value:find("%S") then args[name] = value end
		fields[#fields + 1] = k.field{key = name, label = label, value = value, on_change = ui.intent("input", {key = name})}
	end
	if not x.id then field("harness", "Harness", "pi"); field("row_id", "Row ID", "pi") end
	for _, pair in ipairs(FIELDS) do field(pair[1], pair[2], content[pair[1]]) end
	local ready = args.harness and args.row_id and (args.min_version or args.install_cmd or args.update_cmd)
	return k.card{key = "proposal:" .. id,
		k.section{key = "title", label = x.id and "New overlay for " .. x.harness .. " · " .. x.row_id or "New overlay"},
		ui.text{key = "help", "Specify at least one version or command. Saving does not approve another proposal.", tone = "secondary", wrap = true},
		ui.column{key = "fields", gap = 8, table.unpack(fields)},
		st.seq and p.seq > st.seq and p.error and k.feedback{key = "error", kind = "error", label = "Couldn’t save overlay", detail = p.error} or false,
		k.toolbar{key = "actions", label = "New overlay", justify = "end",
			k.button{key = "cancel", label = "Cancel", on_press = ui.intent("edit")},
			k.button{key = "save:" .. id, label = "Save as new overlay", intent = "primary", disabled = not ready, on_press = ui.intent("save", {args = args, seq = p.seq})}}}
end

local function overlay(p, st, x, editing)
	if p.local_user and editing == x.id then return form(p, st, x) end
	local pending, facts = x.status == "pending", {}
	for _, pair in ipairs(FIELDS) do
		local value = (p.local_user or pair[1] == "min_version") and (x.content or {})[pair[1]] or nil
		if (value or "") ~= "" then facts[#facts + 1] = k.key_value{key = pair[1], label = pair[2], value = value, stacked = p.compact} end
	end
	return k.card{key = "overlay:" .. x.id,
		k.section{key = "title", label = x.harness .. " · " .. x.row_id,
			action = pending and k.status{key = "status", state = "approval", label = "Pending approval"} or ui.badge{key = "status", x.status or "Unknown"}},
		x.scope and k.key_value{key = "scope", label = "Scope", value = x.scope} or false,
		ui.column{key = "facts", gap = 8, table.unpack(facts)},
		p.local_user and k.button{key = "copy:" .. x.id, label = "Use as template…", intent = "quiet", on_press = ui.intent("edit", {id = x.id})} or false,
		pending and k.toolbar{key = "decision", label = "Review " .. x.row_id, justify = "end",
			k.button{key = "reject", disabled = not p.local_user, label = "Reject", intent = "danger", on_press = deck.act("harness_overlay_approve", {overlay_id = x.id, reject = true})},
			k.button{key = "approve", disabled = not p.local_user, label = "Approve", on_press = deck.act("harness_overlay_approve", {overlay_id = x.id})}}
			or k.button{key = "remove", disabled = not p.local_user, label = "Remove", intent = "danger", on_press = deck.act("harness_overlay_remove", {overlay_id = x.id})}}
end

return ui.component{
	id = "deckhand.settings_overlays",
	state = {schema = 1, defaults = {values = {}}, retain = {"values", "editing", "seq"}},
	select = function(v)
		local client, status = v.client or {}, v.status or {}
		local local_window = (client.caps or {}).local_window
		if local_window == nil then local_window = client.platform == "macos" end
		local reply = (v.window or {}).last_result or {}
		return {rows = (v.settings or {}).harness_overlays or {}, local_user = local_window and (status.allowed or {}).harness_overlay_approve ~= false,
			host = status.host_name or "Deckhand host", compact = client.profile == "compact", seq = reply.seq or 0,
			error = reply.command == "harness_overlay_set" and not reply.ok and reply.error or nil}
	end,
	render = function(p, st)
		local rows = {}
		local editing = st.editing
		if st.seq and p.seq > st.seq and not p.error then editing = nil end
		if not p.local_user then
			rows[1] = k.feedback{key = "here", kind = "mac", host = p.host, label = "Create and review overlays", detail = "Install and update commands run on the host."}
		else
			if editing == "new" then rows[1] = form(p, st, {})
			else rows[1] = k.button{key = "new", label = "New overlay…", icon = "plus", on_press = ui.intent("edit", {id = "new"})} end
			if #p.rows == 0 and not editing then rows[#rows + 1] = k.feedback{key = "empty", kind = "empty", label = "No overlays yet"} end
		end
		for _, x in ipairs(p.rows) do rows[#rows + 1] = overlay(p, st, x, editing) end
		return ui.column{key = "overlays", gap = 12, ui.text{key = "intro", "Review version requirements and install or update commands for each harness.", tone = "secondary", wrap = true}, table.unpack(rows)}
	end,
	intents = {
		edit = function(st, a) st.editing, st.values, st.seq = a.id, {}, nil end,
		input = function(st, a) st.values[a.key], st.seq = a.value, nil end,
		save = function(st, a) st.seq = a.seq; deck.actions.dispatch(deck.act("harness_overlay_set", a.args)) end,
	},
}
