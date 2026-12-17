-- Loaded once per VM, before components. Like ui.* constructors, these consume a fresh props table.
local kit = {}

local function named(p)
	assert(type(p.label) == "string" and p.label:find("%S"), "ui.kit: label required")
end

function kit.button(p)
	named(p)
	-- A pinned destination keeps its button identity, action and selection.
	-- Stack the count below its glyph so the strip fits at the rail minimum.
	if p.strip then
		local count = tonumber(p.desc)
		p[1] = ui.column{key = "tile", align = "center",
			ui.icon{key = "glyph", name = p.icon},
			count and ui.badge{key = "count", count > 99 and "99+" or tostring(count), h = 15, pad = {0, 1}} or ui.spacer{key = "space", h = 15}}
		p[2] = ui.tooltip{key = "tip", p.label .. (p.desc and " · " .. p.desc or "")}
		p.strip, p.icon, p.desc, p.hide_label, p.justify, p.pad, p.h = nil, nil, nil, true, "center", 1, 34
	end
	local intent = p.intent or "secondary"
	if intent == "primary" then
		p.bg, p.fg, p.weight = "accent", "text_on_accent", "semibold"
	elseif intent == "secondary" then
		-- a tinted label gets a matching edge (its colour at 30%); an explicit border wins
		local tinted = p.fg and not p.fg:find("/", 1, true) and p.fg .. "/30"
		p.bg, p.border = p.bg or "bg_elevated", p.border or tinted or "border"
	elseif intent == "danger" then
		p.fg = "error"
	else
		assert(intent == "quiet", "ui.kit.button: unknown intent")
	end
	p.disabled = p.disabled or p.loading
	if p.selected and intent ~= "primary" then p.bg = p.selected_bg or "sel" end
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

local HARNESS = {pi = "harness_pi", claude = "harness_claude", codex = "harness_codex", agy = "harness_agy", copilot = "harness_copilot", shell = "file_shell"}
function kit.session_icon(session, chat)
	if chat then return "chat" end
	return HARNESS[session.harness] or HARNESS[session.agent] or "folder"
end

function kit.status_icon(state)
	return (states[state] or states.unknown)[2]
end

function kit.status(p)
	local s = states[p.state] or states.unknown
	p.label, p.icon, p.fg, p.role = p.label or s[1], p.icon or kit.status_icon(p.state), s[3], "status"
	return ui.badge(p)
end

-- All destination pickers use workspaces.items. A picker rank incorporates the
-- core's visibility exceptions (e.g. a hidden project with waiting work).
function kit.project_listed(x, show_hidden, searching)
	if x.group == "chats" or x.missing then return false end
	-- Tidy removes rows from browsing, never from an explicit search.
	if searching then return show_hidden or not x.hidden end
	if x.rank then return x.rank > 0 end
	return show_hidden or not (x.hidden or x.tidied)
end

function kit.local_projects(v)
	local projects, labels, show_hidden = {}, {}, (v.sessions or {}).show_hidden
	for _, x in ipairs((v.workspaces or {}).items or {}) do
		if (x.machine or 0) == 0 and kit.project_listed(x, show_hidden) then
			-- Owner buttons have no separate path row. Keep the core's disambiguated
			-- label and distinguish any remaining collisions on path-free clients.
			local label = (x.label or "") ~= "" and x.label or kit.project_name(x)
			labels[label] = (labels[label] or 0) + 1
			projects[#projects + 1] = {id = x.id, label = label, cwd = x.cwd}
		end
	end
	for _, x in ipairs(projects) do
		if labels[x.label] > 1 then x.label = x.label .. " · #" .. x.id end
	end
	return projects
end

-- Search the full list, but only mount one page of controls. A large library
-- must never consume the component's node budget just to open a form.
function kit.project_choices(p)
	local query, found, page_size = (p.query or ""):lower(), {}, 6
	local current
	for _, x in ipairs(p.projects) do
		if x.id == p.selected then current = x end
		if query == "" or x.label:lower():find(query, 1, true) or (x.cwd or ""):lower():find(query, 1, true) then
			found[#found + 1] = x
		end
	end
	local pages = math.max(1, math.ceil(#found / page_size))
	local page = math.min(p.page or 1, pages)
	local buttons = p.leading or {}
	local function choice(x)
		buttons[#buttons + 1] = kit.button{key = p.prefix .. x.id, label = x.label, max_w = 240, clip = true,
			selected = x.id == p.selected, dense = true, intent = "quiet", on_press = p.pick(x),
			ui.tooltip{key = "tip", (x.cwd or "") ~= "" and x.cwd or x.label}}
	end
	for i = (page - 1) * page_size + 1, math.min(page * page_size, #found) do
		choice(found[i])
		if found[i] == current then current = nil end
	end
	if current then choice(current) end
	return ui.column{key = "owners", w = "grow", gap = 6,
		#p.projects > page_size and ui.field{key = "filter", label = "Find a project or Dry Dock", placeholder = "Find a project or Dry Dock",
			value = p.query or "", w = "grow", h = 32, bg = "bg_field", border = "line_strong", on_change = p.search} or false,
		ui.row{key = "choices", w = "grow", gap = 4, wrap = true, table.unpack(buttons)},
		#found == 0 and query ~= "" and ui.text{key = "empty", "No matching projects", tone = "secondary"} or false,
		pages > 1 and ui.row{key = "pages", gap = 6, align = "center",
			kit.button{key = "prev", label = "Previous", dense = true, disabled = page == 1, on_press = p.move(page - 1)},
			ui.text{key = "page", page .. " / " .. pages, tone = "secondary"},
			kit.button{key = "next", label = "Next", dense = true, disabled = page == pages, on_press = p.move(page + 1)}} or false}
end

-- The core may disambiguate equal folder names with a path. Project rows
-- already show the path separately; never shorten a user-supplied name.
function kit.project_name(project)
	if (project.name or "") ~= "" then return project.name end
	local label = project.label or ""
	return label:match("/([^/]+)/?$") or (label ~= "" and label) or "Project"
end

-- Rows with their own controls use content instead of nesting buttons. Only
-- that column can wrap: the leading glyph and trailing rail stay in place.
function kit.list_row(p)
	if p.content then
		p.w, p.gap, p.align = p.w or "grow", p.gap or 8, p.align or "center"
		p[1], p[2], p[3] = p.leading or false, p.content, p.trailing or false
		return ui.row(p)
	end
	named(p)
	p.hide_label, p.w, p.min_h = true, p.w or "grow", p.secondary and 48 or 32
	p.radius, p.pad, p.gap = "radius.md", {4, 8}, 8
	p[1] = ui.column{key = "copy", w = "grow", clip = p.copy_clip, gap = 4,
		ui.text{key = "title", p.label, weight = p.strong and "medium" or nil, code = p.code, clip = true, elide = p.title_elide},
		p.secondary and ui.text{key = "secondary", p.secondary, w = p.copy_clip and "100%" or nil, tone = "secondary", clip = true, elide = p.secondary_elide} or false}
	p[2] = p.meta and ui.text{key = "meta", p.meta, tone = "secondary"} or false
	p[3] = p.status or false
	if p.leading then table.insert(p, 1, p.leading) end
	if p.trailing then p[#p + 1] = p.trailing end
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
	local label = ui.text{key = "label", p.label, w = not p.stacked and (p.label_w or 96) or "grow", tone = "secondary", wrap = true}
	local value = ui.text{key = "value", p.value == nil and "Unknown" or tostring(p.value), w = "grow", wrap = true}
	if p.stacked and p.trailing then
		return kit.list_row{key = p.key, content = ui.column{key = "copy", w = "grow", gap = 4, label, value}, trailing = p.trailing}
	end
	return (p.stacked and ui.column or ui.row){key = p.key, w = "grow", gap = p.stacked and 4 or 8, align = "start", label, value, p.trailing or false}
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

-- ---- v2: page, form and data patterns (POLISH-V2.md). Plain nodes, no new authority. ----

-- A surface's header: one heading, an optional one-line description, an optional scope sentence
-- (kit.scope) and trailing actions.
function kit.page(p)
	named(p)
	return ui.column{key = p.key or "page_header", w = "grow", gap = 8,
		ui.row{key = "head", w = "grow", gap = 8, align = "center", min_h = 32,
			ui.text{key = "title", p.label, size = p.size or "heading", weight = "semibold", role = "heading", w = "grow", wrap = true},
			p.actions or false},
		p.desc and ui.text{key = "desc", p.desc, fg = "text_secondary", wrap = true} or false,
		p.scope or false}
end

-- "Applying settings for [Global ⌄] on [This Mac ⌄]": strings are quiet words, nodes (selects,
-- badges) sit inline. Names the scope once, instead of a badge on every page.
function kit.scope(p)
	named(p)
	local row = {key = p.key or "scope", gap = 6, align = "center", wrap = p.wrap, role = "group", label = p.label}
	for i, part in ipairs(p.parts) do
		row[#row + 1] = type(part) == "string" and ui.text{key = "word:" .. i, part, fg = "text_secondary"} or part
	end
	return ui.row(row)
end

-- A titled group of rows: the title and an optional action sit outside, the rows inside one
-- quiet card with hairlines between them. Children are rows (kit.setting or any row).
function kit.group(p)
	local kids = {}
	for i = 1, #p do kids[#kids + 1] = p[i]; p[i] = nil end
	local body, n = {key = "rows", w = "grow", gap = 0, bg = "bg_panel", border = "border", radius = "radius.lg", clip = true}, 0
	for _, c in ipairs(kids) do if c then
		if n > 0 then body[#body + 1] = ui.separator{key = "line:" .. tostring(c.key or n)} end
		n = n + 1
		body[#body + 1] = c
	end end
	local head = (p.label or p.action) and ui.row{key = "head", w = "grow", gap = 8, align = "center", pad = {0, 2}, min_h = 28,
		p.label and ui.text{key = "title", p.label, size = "title", weight = "medium", w = "grow", wrap = true} or ui.spacer{key = "space", grow = 1},
		p.count and ui.text{key = "count", tostring(p.count), fg = "text_secondary", tabular = true} or false,
		p.action or false} or false
	return ui.column{key = p.key, w = "grow", gap = 8, role = p.label and "group" or nil, label = p.label,
		head, p.desc and ui.text{key = "desc", p.desc, fg = "text_secondary", wrap = true, pad = {0, 2}} or false,
		n > 0 and ui.column(body) or false, p.footer or false}
end

-- One setting: label and an optional one-line description on the left, the control on the right.
-- Narrow rows wrap the control under the text. `extra` goes under the description (a status, an
-- error); `leading` is an icon column.
function kit.setting(p)
	named(p)
	local copy = ui.column{key = "copy", w = "grow", min_w = p.copy_min_w or 200, gap = 3,
		ui.text{key = "label", p.label, wrap = true, fg = p.disabled and "text_disabled" or nil, weight = p.strong and "medium" or nil},
		p.desc and ui.text{key = "desc", p.desc, size = "caption", fg = "text_secondary", wrap = true} or false,
		p.extra or false}
	return ui.row{key = p.key, w = "grow", gap = 16, align = "center", wrap = true, pad = p.pad or {10, 16}, min_h = p.min_h or (p.desc and 56 or 44),
		role = "listitem", label = p.label, bg = p.highlight and "sel" or nil,
		p.leading or false, copy, p.control or false}
end

-- A segmented control for two to five exclusive choices: a recessed track with a raised
-- selected segment. options: {{value, label[, key], icon = name}}; action(value) returns the action.
-- The track fits its segments (w to override).
function kit.segmented(p)
	named(p)
	local kids = {}
	for i, o in ipairs(p.options) do
		local value, label = o[1], o[2]
		local on = value == p.value
		kids[#kids + 1] = ui.button{key = o[3] or ("segment:" .. tostring(value)), label = label, icon = o.icon, selected = on,
			bg = on and "bg_overlay" or nil, border = on and "accent/45" or nil, fg = on and "text" or "text_secondary",
			weight = on and "medium" or nil, radius = "radius.sm", min_h = p.dense and 22 or 24, pad = {2, 10}, justify = "center",
			disabled = p.disabled or o.disabled, on_press = not on and p.action(value) or nil}
	end
	return ui.row{key = p.key, w = p.w or "fit", gap = 2, pad = 2, bg = "bg_field", border = "border", radius = "radius.md", align = "center",
		role = "group", label = p.label, wrap = p.wrap, table.unpack(kids)}
end

-- A dropdown: a field-like trigger showing the current choice, and (while `open`) a floating menu
-- of the options. The caller owns `open`; `toggle` opens and closes it, action(value) picks.
-- options: {{value, label[, desc]}}. Bundled components float the menu; user and mod copies show
-- it in place (the host keeps floating chrome bundled-only).
function kit.select(p)
	named(p)
	local current
	for _, o in ipairs(p.options) do if o[1] == p.value then current = o[2] end end
	local trigger = ui.button{key = "trigger", label = p.label, hide_label = true, w = p.w, min_w = p.min_w or 160, max_w = p.max_w,
		min_h = p.dense and 28 or 30, pad = {4, 8, 4, 10}, gap = 8, radius = "radius.md", bg = "bg_field", border = "line_strong",
		justify = "start", disabled = p.disabled, on_press = not p.disabled and p.toggle or nil,
		ui.text{key = "value", current or p.placeholder or "Choose…", w = "grow", clip = true, elide = "end", fg = current and "text" or "text_secondary"},
		ui.icon{key = "chevron", name = "chevron_down", fg = "text_secondary"},
		ui.tooltip{key = "tip", p.label .. (current and ": " .. current or "")}}
	local items = {}
	local open = p.open and not p.disabled -- a disabled select never keeps a live menu
	if open then
		for _, o in ipairs(p.options) do
			items[#items + 1] = kit.menu_item{key = "option:" .. tostring(o[1]), label = o[2], desc = o[3], icon = o[1] == p.value and "mark_done" or nil,
				on_press = p.action(o[1])}
		end
	end
	return ui.column{key = p.key, gap = 0, trigger,
		open and kit.menu{key = "options", label = p.label, on_toggle = p.toggle, w = p.menu_w, table.unpack(items)} or false}
end

-- A table: a quiet header row and aligned rows with hairlines. columns: {{key, label, w
-- ("grow" or points), align ("end" for numbers and actions), tabular}}; rows: {key, label,
-- selected, cells = {[column key] = string or node}}.
function kit.table(p)
	named(p)
	local function cell(c, v, head)
		if type(v) == "string" then
			local t = {key = "cell:" .. c.key, v, w = c.w or "grow", clip = true, elide = "end", tabular = c.tabular,
				size = head and "caption" or nil, fg = (head or c.quiet) and "text_secondary" or nil, justify = c.align == "center" and "center" or nil}
			if c.align ~= "end" then return ui.text(t) end
			-- text justifies only to the centre: an end-aligned cell is a row that puts its text at the end
			t.key, t.w = "text", nil
			return ui.row{key = "cell:" .. c.key, w = c.w or "grow", justify = "end", align = "center", clip = true, ui.text(t)}
		end
		return ui.row{key = "cell:" .. c.key, w = c.w or "grow", gap = 6, align = "center", justify = c.align, v or false}
	end
	local head = {key = "columns", w = "grow", gap = 12, pad = {0, 12}, min_h = 28, align = "center"}
	for _, c in ipairs(p.columns) do head[#head + 1] = cell(c, c.label or "", true) end
	local body = {key = "rows", w = "grow", gap = 0, role = "list", label = p.label}
	for i, r in ipairs(p.rows) do
		if i > 1 then body[#body + 1] = ui.separator{key = "line:" .. tostring(r.key)} end
		local row = {key = r.key, w = "grow", gap = 12, pad = {6, 12}, min_h = p.dense and 36 or 44, align = "center",
			role = "listitem", label = r.label, selected = r.selected, bg = r.selected and "sel" or nil}
		for _, c in ipairs(p.columns) do row[#row + 1] = cell(c, r.cells[c.key]) end
		body[#body + 1] = ui.row(row)
	end
	return ui.column{key = p.key, w = "grow", gap = 0,
		p.header ~= false and ui.row(head) or false,
		p.header ~= false and ui.separator{key = "head_line"} or false,
		ui.column(body)}
end

-- An empty, first-run or cleared state: a glyph, a title, one or two sentences, an action, and
-- optional examples or explainer cards beneath.
function kit.empty(p)
	named(p)
	return ui.column{key = p.key or "empty", w = "grow", gap = 16, align = "center", pad = p.pad or {32, 24}, role = "status",
		p.icon and ui.icon{key = "glyph", name = p.icon, fg = "text_secondary"} or false,
		ui.column{key = "copy", w = "grow", gap = 6, align = "center", max_w = 480,
			ui.text{key = "title", p.label, size = "title", weight = "medium", justify = "center", wrap = true},
			p.desc and ui.text{key = "desc", p.desc, fg = "text_secondary", justify = "center", wrap = true} or false},
		p.action or false, p.extra or false}
end

-- A list beside the selected item's details, in one card (the harness and account pattern).
function kit.master_detail(p)
	-- No clip: the layout never narrows a clipping row's children, so details ran past the card on
	-- narrow windows (Settings at 900x600).
	return ui.row{key = p.key, w = "grow", gap = 0, align = "stretch", bg = "bg_panel", border = "border", radius = "radius.lg",
		ui.column{key = "list", w = p.list_w or 264, gap = 0, role = "list", label = p.label, p.list},
		ui.separator{key = "split"},
		ui.column{key = "detail", w = "grow", gap = 0, p.detail}}
end

function kit.card(p)
	p.bg, p.border, p.radius = "bg_elevated", p.border or "border", "radius.lg"
	p.gap, p.pad = p.gap or 8, p.pad or 12
	return ui.column(p)
end

function kit.banner(p)
	p.w, p.role, p.min_h = "grow", "status", 46
	p.align, p.wrap, p.gap = "center", false, p.gap or 8
	return ui.row(p)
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

-- A protected form must route × through Cancel (including its dirty-draft
-- confirmation) without enabling click-outside dismissal.
function kit.dialog_header(p)
	named(p)
	return ui.row{key = p.key or "dialog_header", min_h = 40, pad = p.pad, gap = 8, align = "center",
		p.leading or false, kit.title{key = "title", label = p.label, w = "grow"}, p.trailing or false,
		kit.icon_button{key = "dialog_close", label = "Close", icon = "close", on_press = assert(p.close)}}
end

function kit.dialog(p)
	named(p)
	p.title, p.bg, p.radius = p.label, "bg_overlay", "radius.xl"
	p.modal, p.pad, p.gap = p.modal ~= false, p.pad or 16, p.gap or 12
	if p.footer then
		if p.footer.t == "row" then p.footer.w, p.footer.justify = "grow", "end" end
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
	if p.header then
		p.title = nil
		table.insert(p, 1, p.header)
	end
	return ui.dialog(p)
end

return kit
