-- Review only the submitted values. An edited copy is a separate proposal,
-- never the overlay identified by the Approve and Reject actions.
local k = ui.kit
local FIELDS = {{"min_version", "Minimum version"}, {"install_cmd", "Install command"}, {"update_cmd", "Update command"}}
local NAMES = {pi = "pi", claude = "Claude Code", codex = "Codex", agy = "Antigravity", copilot = "Copilot"}

local function title(x) return (NAMES[x.harness] or x.harness) .. " · " .. x.row_id end

-- One labelled value per row: the label in a fixed column, the value (commands in code) beside it;
-- on a phone the label sits above its value.
local function value_row(key, label, value, code, compact)
	if compact then
		return ui.column{key = key, w = "grow", gap = 2, pad = {8, 12},
			ui.text{key = "label", label, size = "caption", fg = "text_secondary"},
			ui.text{key = "value", value, code = code, w = "grow", wrap = true}}
	end
	return ui.row{key = key, w = "grow", gap = 12, min_h = 36, pad = {8, 16}, align = "start", wrap = true,
		ui.text{key = "label", label, fg = "text_secondary", w = 150},
		ui.text{key = "value", value, code = code, w = "grow", min_w = 160, wrap = true}}
end

local function form(p, st, x)
	local id, content = x.id or "new", x.content or {}
	local rows, args = {}, {harness = x.harness, row_id = x.row_id}
	local function field(name, label, initial)
		local value = st.values[name] or initial or ""
		if value:find("%S") then args[name] = value end
		local input = ui.field{key = name, label = label, value = value, w = p.compact and "grow" or 300, min_h = 30, bg = "bg_field", border = "line_strong", radius = "radius.md",
			code = name == "install_cmd" or name == "update_cmd", on_change = ui.intent("input", {key = name})}
		-- on a phone the label stacks above a full-width field
		rows[#rows + 1] = p.compact and ui.column{key = "field:" .. name, w = "grow", gap = 4, pad = {8, 12}, ui.text{key = "label", label}, input}
			or k.setting{key = "field:" .. name, label = label, pad = {8, 16}, min_h = 48, copy_min_w = 140, control = input}
	end
	if not x.id then field("harness", "Harness", "pi"); field("row_id", "Row ID", "pi") end
	for _, pair in ipairs(FIELDS) do field(pair[1], pair[2], content[pair[1]]) end
	local ready = args.harness and args.row_id and (args.min_version or args.install_cmd or args.update_cmd)
	return k.group{key = "proposal:" .. id, label = x.id and "New overlay from " .. title(x) or "New overlay",
		desc = x.id and "A separate copy: saving it proposes a new overlay and leaves the one above as submitted."
			or "Specify at least one version or command. Saving does not approve another proposal.",
		table.unpack(rows),
		footer = ui.column{key = "end", w = "grow", gap = 8,
			st.seq and p.seq > st.seq and p.error and k.feedback{key = "error", kind = "error", label = "Couldn’t save overlay", detail = p.error} or false,
			k.toolbar{key = "actions", label = "New overlay", justify = "end", w = "grow",
				k.button{key = "cancel", label = "Cancel", on_press = ui.intent("edit")},
				k.button{key = "save:" .. id, label = "Save as new overlay", intent = "primary", disabled = not ready, on_press = ui.intent("save", {args = args, seq = p.seq})}}}}
end

-- The submitted overlay as it is: who proposed it and its values, then the decision. While a copy
-- is being edited the decision waits, so Approve never sits beside the copy's Save.
local function overlay(p, st, x, copying)
	local pending, rows = x.status == "pending", {}
	if x.scope then rows[1] = value_row("scope", "Scope", x.scope, false, p.compact) end
	for _, pair in ipairs(FIELDS) do
		local value = (p.local_user or pair[1] == "min_version") and (x.content or {})[pair[1]] or nil
		if (value or "") ~= "" then rows[#rows + 1] = value_row(pair[1], pair[2], value, pair[1] ~= "min_version", p.compact) end
	end
	local decision = k.toolbar{key = "decision", label = "Review " .. x.row_id, w = "grow", pad = p.compact and {8, 12} or {8, 16}, min_h = 48, gap = 8,
		p.local_user and k.button{key = "copy:" .. x.id, label = "Use as template…", intent = "quiet", dense = true, disabled = copying,
			on_press = ui.intent("edit", {id = x.id})} or false,
		ui.spacer{key = "gap", grow = 1},
		copying and ui.text{key = "waiting", "Decide after saving or cancelling the copy", fg = "text_secondary", wrap = true} or false,
		pending and not copying and k.button{key = "reject", disabled = not p.local_user, label = "Reject", intent = "danger", dense = true,
			on_press = deck.act("harness_overlay_approve", {overlay_id = x.id, reject = true})} or false,
		pending and not copying and k.button{key = "approve", disabled = not p.local_user, label = "Approve", dense = true,
			on_press = deck.act("harness_overlay_approve", {overlay_id = x.id})} or false,
		not pending and not copying and k.button{key = "remove", disabled = not p.local_user, label = "Remove", intent = "danger", dense = true,
			on_press = deck.act("harness_overlay_remove", {overlay_id = x.id})} or false}
	rows[#rows + 1] = decision
	return k.group{key = "overlay:" .. x.id, label = title(x),
		action = pending and k.status{key = "status", state = "approval", label = "Pending approval"} or k.status{key = "status", state = "success", label = (x.status or "Unknown"):gsub("^%l", string.upper)},
		table.unpack(rows)}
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
		local editing = st.editing
		if st.seq and p.seq > st.seq and not p.error then editing = nil end
		local rows = {}
		if p.local_user and editing == "new" then rows[1] = form(p, st, {}) end
		-- waiting for review first, then the overlays in use
		for _, pending in ipairs({true, false}) do
			for _, x in ipairs(p.rows) do if (x.status == "pending") == pending then
				local copying = p.local_user and editing == x.id
				rows[#rows + 1] = overlay(p, st, x, copying)
				if copying then rows[#rows + 1] = form(p, st, x) end
			end end
		end
		if #p.rows == 0 and not editing then
			rows[#rows + 1] = k.empty{key = "empty", label = "No overlays yet", icon = "file_package",
				desc = "You or a mod can propose a minimum version, or install and update commands, for a harness."}
		end
		return ui.column{key = "overlays", w = "grow", gap = 16,
			ui.row{key = "head", w = "grow", gap = 12, align = "center", wrap = true,
				ui.text{key = "intro", "Review version requirements and install or update commands for each harness.", fg = "text_secondary", w = "grow", min_w = 200, wrap = true},
				p.local_user and editing ~= "new" and k.button{key = "new", label = "New overlay…", icon = "plus", on_press = ui.intent("edit", {id = "new"})} or false},
			not p.local_user and k.feedback{key = "here", kind = "mac", host = p.host, label = "Create and review overlays", detail = "Install and update commands run on the host."} or false,
			table.unpack(rows)}
	end,
	intents = {
		edit = function(st, a) st.editing, st.values, st.seq = a.id, {}, nil end,
		input = function(st, a) st.values[a.key], st.seq = a.value, nil end,
		save = function(st, a) st.seq = a.seq; deck.actions.dispatch(deck.act("harness_overlay_set", a.args)) end,
	},
}
