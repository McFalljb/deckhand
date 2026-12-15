-- Loaded once per VM, before components. Like ui.* constructors, these consume a fresh props table.
local kit = {}

local function named(p)
	assert(type(p.label) == "string" and p.label:find("%S"), "ui.kit: label required")
end

function kit.button(p)
	named(p)
	local intent = p.intent or "secondary"
	if intent == "primary" then
		p.bg, p.fg, p.weight = "accent", "text_on_accent", "semibold"
	elseif intent == "secondary" then
		p.bg, p.border = p.bg or "bg_elevated", p.border or "border"
	elseif intent == "danger" then
		p.fg = "error"
	else
		assert(intent == "quiet", "ui.kit.button: unknown intent")
	end
	p.disabled = p.disabled or p.loading
	if p.selected and intent ~= "primary" then p.bg = "sel" end
	p.radius, p.pad, p.gap = "radius.md", p.pad or {4, 8}, p.gap or 8
	p.min_h, p.justify = p.min_h or (p.dense and 28 or 30), p.justify or "center"
	return ui.button(p)
end

function kit.icon_button(p)
	named(p)
	assert(type(p.icon) == "string" and p.icon ~= "", "ui.kit.icon_button: icon required")
	p.intent, p.hide_label, p.min_w, p.pad = p.intent or "quiet", true, p.dense and 28 or 30, 4
	p[1] = ui.tooltip{key = "tip", p.label}
	return kit.button(p)
end

local states = {
	working = {"Working", "mark_working", "running"},
	waiting = {"Waiting for you", "mark_waiting", "waiting"},
	question = {"Question", "mark_question", "question"},
	approval = {"Approval", "mark_permission", "question"},
	error = {"Error", "mark_error", "error"},
	blocked = {"Blocked", "mark_auth", "text_secondary"},
	ready = {"Ready", "mark_idle", "text_secondary"},
	idle = {"Idle", "mark_idle", "text_secondary"},
	stopped = {"Stopped", "mark_exited", "text_secondary"},
	offline = {"Offline", "mark_offline", "offline"},
	success = {"Succeeded", "mark_done", "done"},
	unknown = {"Unknown", "info", "text_secondary"},
}

function kit.status(p)
	local s = states[p.state] or states.unknown
	p.label, p.icon, p.fg, p.role = p.label or s[1], p.icon or s[2], s[3], "status"
	return ui.badge(p)
end

function kit.list_row(p)
	named(p)
	p.hide_label, p.w, p.min_h = true, p.w or "grow", p.secondary and 48 or 32
	p.radius, p.pad, p.gap = "radius.md", {4, 8}, 8
	p[1] = ui.column{key = "copy", w = "grow", gap = 4,
		ui.text{key = "title", p.label, weight = "medium", clip = true, elide = p.title_elide},
		p.secondary and ui.text{key = "secondary", p.secondary, tone = "secondary", clip = true, elide = p.secondary_elide} or false}
	p[2] = p.meta and ui.text{key = "meta", p.meta, tone = "secondary"} or false
	p[3] = p.status or false
	return ui.button(p)
end

function kit.title(p)
	named(p)
	p.text, p.role, p.weight, p.wrap = p.label, "heading", "semibold", true
	return ui.text(p)
end

function kit.section(p)
	named(p)
	return ui.row{key = p.key, w = "grow", gap = 8, align = "center",
		ui.text{key = "label", p.label, weight = "semibold", grow = 1, wrap = true},
		p.count and ui.text{key = "count", tostring(p.count), tone = "secondary"} or false, p.action or false}
end

function kit.key_value(p)
	named(p)
	return (p.stacked and ui.column or ui.row){key = p.key, w = "grow", gap = p.stacked and 4 or 8, align = "start",
		ui.text{key = "label", p.label, w = not p.stacked and (p.label_w or 96) or "grow", tone = "secondary", wrap = true},
		ui.text{key = "value", p.value == nil and "Unknown" or tostring(p.value), w = "grow", wrap = true}}
end

function kit.field(p)
	named(p)
	local key = assert(p.key, "ui.kit.field: key required")
	p.w, p.min_h, p.bg, p.radius = "grow", p.min_h or 32, "bg_field", "radius.md"
	p.border = p.error and "error" or "line_strong"
	return ui.column{key = "field:" .. key, w = "grow", gap = 4,
		ui.text{key = "label", p.label, wrap = true}, ui.field(p),
		p.help and ui.text{key = "help", p.help, tone = "secondary", wrap = true} or false,
		p.error and ui.text{key = "error", p.error, role = "alert", live = "assertive", tone = "error", wrap = true} or false}
end

function kit.feedback(p)
	named(p)
	local failed = p.kind == "error"
	local message = p.label
	if p.kind == "mac" then message = message .. " at your Mac · " .. assert(p.host, "ui.kit.feedback: host required") end
	return ui.column{key = p.key, w = "grow", gap = 8, pad = 12, role = failed and "alert" or "status", live = "polite",
		ui.text{key = "message", message, tone = failed and "error" or "default", wrap = true},
		p.detail and ui.text{key = "detail", p.detail, tone = "secondary", wrap = true} or false, p.action or false}
end

function kit.card(p)
	p.bg, p.border, p.radius = "bg_elevated", "border", "radius.lg"
	p.gap, p.pad = p.gap or 8, p.pad or 12
	return ui.column(p)
end

function kit.toolbar(p)
	named(p)
	p.role, p.gap, p.align = "toolbar", p.gap or 8, "center"
	p.wrap = p.wrap ~= false
	return ui.row(p)
end

function kit.menu(p)
	named(p)
	p.bg, p.radius, p.nav = "bg_overlay", "radius.lg", "vertical"
	return ui.menu(p)
end

function kit.menu_item(p)
	named(p)
	p.radius, p.min_h = "radius.md", 28
	if p.intent == "danger" then p.fg = "error" end
	return ui.menu_item(p)
end

function kit.dialog(p)
	named(p)
	p.title, p.bg, p.radius = p.label, "bg_overlay", "radius.xl"
	p.modal, p.pad, p.gap = p.modal ~= false, p.pad or 16, p.gap or 12
	if p.footer then
		-- Keep one scroll container, not a scroll inside another scroll. The
		-- header and action rail remain direct children of the capped dialog.
		if #p ~= 1 or not p[1] or p[1].t ~= "scroll" then
			local body = {key = "dialog_body", w = "grow", gap = p.gap}
			if p.h == "grow" or type(p.h) == "number" or p.placement == "end" then body.h = "grow" end
			for i = 1, #p do body[i], p[i] = p[i], nil end
			p[1] = ui.scroll(body)
		end
		p[2] = p.footer
	end
	return ui.dialog(p)
end

return kit
