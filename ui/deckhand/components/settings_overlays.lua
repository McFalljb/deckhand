-- Overlay edits are proposals: the core validates pins and owns approval.
local function form(st, x)
	local id, content = x.id or "new", x.content or {}
	local fields, args = {}, {harness = x.harness, row_id = x.row_id}
	local function field(name, label, initial)
		local key = id .. ":" .. name
		local value = st.values[key] or initial or ""
		if value ~= "" then args[name] = value end
		fields[#fields + 1] = ui.row{key = name, gap = 6, align = "center",
			ui.text{key = "label", label, w = "34%", wrap = true},
			ui.field{key = "input", w = "grow", bg = "bg_field", value = value, on_change = ui.intent("input", {key = key})}}
	end
	if not x.id then field("harness", "Harness", "pi"); field("row_id", "Row ID", "pi") end
	field("min_version", "Minimum version", content.min_version)
	field("install_cmd", "Install command", content.install_cmd)
	field("update_cmd", "Update command", content.update_cmd)
	local pending = x.status == "pending"
	return ui.column{key = "overlay:" .. id, gap = 12, pad = 14, border = "line", radius = "radius.md", bg = "bg_panel",
		ui.text{key = "title", x.id and (x.harness .. " · " .. x.row_id .. " · " .. (x.status or "") .. " · " .. (x.scope or "")) or "New overlay", weight = "semibold", wrap = true},
		ui.column{key = "fields", gap = 9, table.unpack(fields)},
		ui.row{key = "actions", gap = 6, wrap = true,
			ui.button{key = "save:" .. id, label = x.id and "Save as new overlay" or "Create overlay", bg = "sel", disabled = not args.harness or not args.row_id or not (args.min_version or args.install_cmd or args.update_cmd), on_press = deck.act("harness_overlay_set", args)},
			pending and ui.button{key = "approve", label = "Approve", on_press = deck.act("harness_overlay_approve", {overlay_id = id})} or false,
			pending and ui.button{key = "reject", label = "Reject", on_press = deck.act("harness_overlay_approve", {overlay_id = id, reject = true})} or false,
			x.id and not pending and ui.button{key = "remove", label = "Remove", on_press = deck.act("harness_overlay_remove", {overlay_id = id})} or false}}
end

return ui.component{
	id = "deckhand.settings_overlays",
	state = {schema = 1, defaults = {values = {}}},
	select = function(v) return {rows = (v.settings or {}).harness_overlays or {}, local_user = (v.client or {}).platform == "macos"} end,
	render = function(p, st)
		local rows = {}
		if p.local_user then
			rows[1] = ui.button{key = "new", label = st.creating and "Cancel" or "New overlay", on_press = ui.intent("new")}
			if st.creating then rows[#rows + 1] = form(st, {}) end
			for _, x in ipairs(p.rows) do rows[#rows + 1] = form(st, x) end
		else rows[1] = ui.text{key = "here", "Only you, at this Mac", tone = "muted"} end
		return ui.column{key = "overlays", gap = 14, ui.text{key = "intro", "Propose version requirements and install or update commands for review.", tone = "muted", wrap = true}, table.unpack(rows)}
	end,
	intents = {
		new = function(st) st.creating = not st.creating end,
		input = function(st, a) st.values[a.key] = a.value end,
	},
}
