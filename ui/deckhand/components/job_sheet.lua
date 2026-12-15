-- The window reads the complete note only on Edit, and applies the form to that
-- revision with the core's note writer. Never save from a redacted list preview.
local KINDS = {"Script", "Prompt", "Follow-up", "Handoff"}
local ADVANCED = {{"hours", "Active hours · 07-22"}, {"max_cost", "Max cost · USD"}, {"timeout", "Timeout · 20m"},
	{"max_turns", "Max turns"}, {"touches", "Touches · comma-separated paths"}, {"script_timeout", "Script timeout · 5m"},
	{"script_env", "Script environment · variable names only"}, {"max_sessions", "Handoff · max sessions (1–20)"}}
local PRESETS = {{"Manual", "manual"}, {"Hourly", "0 * * * *"}, {"Every N hours", "every 2h"}, {"Daily", "0 7 * * *"}, {"Weekdays", "0 7 * * 1-5"}}
local function blank()
	return {name = "", schedule = "manual", for_project = "none", folder = "", access = "read", notify = "always",
		steps = {{kind = 1, name = "", text = ""}}}
end

-- A palette request or a local Edit starts a new draft. Retain the matching
-- reply even when another command replaces window.last_result.
local initial, generation, last_request, last_seq, placed = nil, 0, 0, 0, nil
local mac
local reply, schedule, preview = {seq = 0}, {}, {}
local function start(data)
	generation = generation + 1
	initial = {form = data.form or blank(), job = data.job, based_on = data.based_on, seq = last_seq, advanced = data.job ~= nil,
		owner = data.owner, place = data.place}
	schedule, preview = {}, {}
end
local function draft(st)
	if st.generation ~= generation then return initial end
	return st.draft
end
local function edit(st)
	st.draft, st.generation = draft(st), generation
	return st.draft
end
local function native(action, args)
	deck.actions.dispatch({kind = "native", action = action, args = args})
end
local function save(st, a)
	local d = edit(st)
	local f = d.form
	if a.web then
		d.seq = last_seq
		deck.actions.dispatch(deck.act("job_create", {name = f.name, schedule = f.schedule, prompt = f.steps[1].text,
			project_id = d.owner, for_project = f.for_project}))
		return
	end
	d.seq, d.preview = last_seq, a.preview
	native(a.preview and "job_form_preview" or "job_form_save", {form = f, job = d.job, based_on = d.based_on, project_id = d.owner})
end

local function field(key, value, hint, index, which)
	return ui.field{key = key, value = value or "", placeholder = hint, bg = "bg_field", border = "line", w = "grow",
		h = which == "text" and 88 or 32, code = which == "text", on_change = ui.intent("field", {key = which or key, index = index})}
end
local function chips(key, current, values)
	local buttons = {}
	for _, v in ipairs(values) do
		local selected = current == v[2]
		buttons[#buttons + 1] = ui.button{key = key .. ":" .. v[1], label = v[1], selected = selected, h = 28,
			bg = selected and "sel" or "rail", fg = selected and "hi" or "muted", radius = "radius.md",
			on_press = ui.intent("field", {key = key, value = v[2]})}
	end
	return ui.row{key = key == "schedule" and "presets" or key, gap = 5, wrap = true, table.unpack(buttons)}
end
local function model(p, d, key)
	local value = d.form[key] or ""
	local rows = {}
	if d.picker == key then
		for i, m in ipairs(p.models) do
			rows[#rows + 1] = ui.menu_item{key = "model:" .. i, label = m.id, h = 28, on_press = ui.intent("field", {key = key, value = m.id})}
		end
	end
	local base, level = value:match("^(.+/.+):(%a+)$")
	if not ({off = true, minimal = true, low = true, medium = true, high = true, xhigh = true})[level] then base = nil end
	local think = {}
	if key == "model" and value ~= "" then
		for _, name in ipairs({"Default", "Off", "Low", "Medium", "High", "XHigh"}) do
			think[#think + 1] = {name, (base or value) .. (name == "Default" and "" or ":" .. name:lower())}
		end
	end
	return ui.column{key = "picker:" .. key, gap = 5,
		ui.row{key = "name", gap = 5, field(key, value, "pi default · provider/model"),
			#p.models > 0 and ui.button{key = "pick", label = "Pick…", on_press = ui.intent("picker", {key = key})} or false},
		#rows > 0 and ui.scroll{key = "models", max_h = 140, ui.menu{key = "list", table.unpack(rows)}} or false,
		#think > 0 and ui.text{key = "title", "Thinking", tone = "muted"} or false,
		#think > 0 and chips(key, value, think) or false}
end
local function steps(f)
	local rows, add = {}, {}
	for i, step in ipairs(f.steps) do
		local function button(key, label, move, disabled)
			return ui.button{key = key, label = label, h = 26, disabled = disabled, on_press = ui.intent("step", {index = i, move = move})}
		end
		local kind = KINDS[step.kind + 1]
		rows[#rows + 1] = ui.column{key = "step:" .. i, gap = 6, pad = 10, bg = "rail", radius = "radius.md",
			ui.row{key = "head", gap = 4, align = "center", wrap = true,
				ui.text{key = "title", i .. ". " .. kind, w = "grow", weight = "semibold"},
				button("up", "Up", -1, i == 1), button("down", "Down", 1, i == #f.steps), button("remove", "Remove", 0, false)},
			field("step_name", step.name, "Optional name", i, "name"),
			field(i == 1 and step.kind == 1 and "prompt" or "text", step.text, step.kind == 0 and "Command without code fences" or "What should pi do?", i, "text")}
	end
	for i, name in ipairs(KINDS) do
		add[i] = ui.button{key = "add:" .. name:lower(), label = "+ " .. name, h = 28, disabled = #f.steps >= 12, fg = "hi",
			on_press = ui.intent("step", {kind = i - 1})}
	end
	rows[#rows + 1] = ui.row{key = "add", gap = 4, wrap = true, table.unpack(add)}
	return ui.column{key = "steps", gap = 7, table.unpack(rows)}
end
local function advanced(p, d)
	local f, rows = d.form, {}
	if d.job then rows[1] = ui.toggle{key = "enabled", label = "Enabled", on = not f.disabled, on_toggle = ui.intent("enabled")} end
	for _, x in ipairs(ADVANCED) do
		rows[#rows + 1] = ui.text{key = "label:" .. x[1], x[2], tone = "secondary"}
		rows[#rows + 1] = field(x[1], f[x[1]], "Use default")
	end
	rows[#rows + 1] = ui.text{key = "isolate", "Worktree", tone = "secondary"}
	rows[#rows + 1] = chips("worktree", f.worktree or "", {{"Default", ""}, {"On", "true"}, {"Off", "false"}})
	rows[#rows + 1] = ui.text{key = "handoff", "Handoff model", tone = "secondary"}
	rows[#rows + 1] = model(p, d, "handoff_model")
	return ui.column{key = "limits", gap = 6, pad = 10, bg = "rail", radius = "radius.md", table.unpack(rows)}
end

return ui.component{
	id = "deckhand.job_sheet",
	state = {schema = 2, defaults = {generation = 0}},
	select = function(v)
		local w, web = v.window or {}, (v.client or {}).platform == "web"
		mac = (v.client or {}).platform == "macos"
		local r, req = w.last_result or {}, w.request or {}
		if (r.seq or 0) > last_seq then
			last_seq = r.seq
			-- a browser's own outcome (web_result): the draft stays open until its create succeeds
			if web then if r.command == "job_create" then reply = r end
			elseif r.command == "job_form_load" then
				if r.ok then
					local f = r.data.form
					for i = #f.steps, f.n_steps + 1, -1 do f.steps[i] = nil end
					start(r.data)
				else reply = r end
			elseif r.command == "job_form_save" then reply = r
			elseif r.command == "job_form_preview" then preview = r
			elseif r.command == "job_schedule" then schedule = r end
		end
		if (v.status or {}).focus_widget == "jobs" and (v.status or {}).focus_target == "new" then
			if last_request ~= "new" then last_request = "new"; start({}) end
		elseif last_request == "new" then last_request = 0 end
		if not web and req.id == "job_new" and req.serial ~= last_request then
			last_request = req.serial
			start({})
		end
		local folders, owners = {}, {}
		for _, x in ipairs((v.workspaces or {}).items or {}) do folders[x.id] = x.cwd end
		for _, j in ipairs((v.jobs or {}).items or {}) do owners[j.id] = j.owner_project end
		return {workspaces = (v.jobs or {}).workspaces or {}, folders = folders, owners = owners, web = web, generation = generation,
			models = ((v.settings or {}).choices or {}).models or {}, reply = reply, preview = preview, schedule = schedule}
	end,
	render = function(p, st, ctx)
		-- A project menu mounts the form for that project (placement for:<project>:<serial>): a
		-- new draft owned by the row that was clicked, shown by this instance only.
		local project = (ctx.placement or ""):match("^for:(%d+):%d+$")
		local place = project and ctx.placement or nil
		if place and placed ~= place then
			placed = place
			start({owner = tonumber(project), place = place})
		end
		local d = draft(st)
		if d and d == initial and initial.place ~= place then d = nil end
		local new = not place and ui.button{key = "new", h = 30, bg = "hi", fg = "text_on_accent", icon = "plus", label = "New job", on_press = ui.intent("new")} or false
		if not d or (p.reply.seq > d.seq and p.reply.ok) then
			if place then return ui.row{key = "closed", hidden = true} end
			return ui.column{key = "launcher", new, p.reply.command == "job_form_load" and ui.text{key = "error", p.reply.error, tone = "error", wrap = true} or false}
		end
		local f, compact = d.form, ctx.profile == "compact"
		local close, owners = ui.intent("close"), {}
		local function owner(id, special, label, path)
			local selected = d.owner or (not d.changed_owner and p.owners[d.job])
			local on = id and selected == id or special and f.for_project == special or path and f.for_project == path
			owners[#owners + 1] = ui.button{key = "for:" .. (id or special), label = label, selected = on or false, h = 27,
				bg = on and "sel" or "rail", on_press = ui.intent("owner", {id = id, special = special, folder = path})}
		end
		owner(nil, "none", "Standalone")
		owner(nil, "atlas", "Atlas")
		owner(nil, "chats", "Chats")
		for _, w in ipairs(p.workspaces) do
			if w.label:lower():find((d.filter or ""):lower(), 1, true) then owner(w.id, nil, w.label, p.folders[w.id]) end
		end
		local line = p.schedule.data and p.schedule.data.schedule == f.schedule and p.schedule.data.line
		local ready = f.name:find("%S") and #f.steps > 0 and (not p.web or f.steps[1].text:find("%S"))
		local title = d.job and "Edit job" or "New job"
		local note = d.preview and (p.preview.seq or 0) > d.seq and p.preview
		local err = note and not note.ok and note.error or p.reply.seq > d.seq and p.reply.error
		local body = ui.scroll{key = "body", w = "grow", max_h = compact and 360 or 490,
			ui.column{key = "fields", w = "100%", gap = 8, pad = {6, 16, 16, 16},
				note and note.ok and ui.markdown{key = "note", src = note.data.note} or false,
				ui.text{key = "what", "Name", weight = "medium"}, field("name", f.name, "Job name"),
				ui.text{key = "owner_title", "Belongs to", weight = "medium"},
				#p.workspaces > 8 and field("filter", d.filter, "Find a project or Dry Dock") or false,
				ui.row{key = "owners", gap = 4, wrap = true, table.unpack(owners)},
				not p.web and ui.text{key = "where", "Runs in", weight = "medium"} or false,
				not p.web and field("folder", f.folder, "Use the owner's folder") or false,
				ui.text{key = "when", "Schedule", weight = "medium"},
				not p.web and chips("schedule", f.schedule, PRESETS) or false,
				field("schedule", f.schedule, "Custom · every 30m · 15 8 * * *"),
				line and ui.text{key = "next", line, tone = p.schedule.ok and "secondary" or "error", wrap = true} or false,
				not p.web and ui.text{key = "agent", "Model", weight = "medium"} or false,
				not p.web and model(p, d, "model") or false,
				ui.text{key = "instructions", p.web and "Prompt" or "Steps", weight = "medium"},
				p.web and field("prompt", f.steps[1].text, "What should pi do?", 1, "text") or steps(f),
				not p.web and ui.text{key = "access_title", "Access", weight = "medium"} or false,
				not p.web and chips("access", f.access, {{"Read only", "read"}, {"Full", "full"}}) or false,
				not p.web and ui.text{key = "notify_title", "Notify", weight = "medium"} or false,
				not p.web and chips("notify", f.notify, {{"Always", "always"}, {"Needs attention", "attention"}, {"Never", "never"}}) or false,
				ui.text{key = "harness", "Runs pi · Limits: Settings › Job defaults", tone = "muted", wrap = true},
				not p.web and ui.button{key = "advanced", label = "Advanced", icon = d.advanced and "chevron_down" or "chevron_right", on_press = ui.intent("advanced")} or false,
				d.advanced and advanced(p, d) or false}}
		return ui.column{key = "launcher", new,
			ui.dialog{key = "form", label = title, modal = true, w = compact and 330 or 576, on_toggle = close,
				ui.row{key = "head", pad = 14, align = "center", ui.text{key = "title", title, weight = "bold", role = "heading", w = "grow"},
					not p.web and ui.button{key = "preview_note", label = note and "Hide preview" or "Preview note", fg = "hi", on_press = ui.intent("save", {preview = true})} or false},
				body, err and ui.text{key = "error", err, tone = "error", pad = {4, 14}, wrap = true} or false,
				ui.row{key = "actions", w = "100%", gap = 6, pad = 12, ui.spacer{key = "space", grow = 1},
					ui.button{key = "cancel", label = "Cancel", on_press = close},
					ui.button{key = "create", label = d.job and "Save" or "Create", save_key = true, bg = "hi", fg = "text_on_accent", disabled = not ready,
						on_press = ready and ui.intent("save", {web = p.web}) or nil}}}}
	end,
	intents = {
		new = function(st) st.generation, st.draft = generation, {form = blank(), seq = last_seq} end,
		close = function(st) st.generation, st.draft = generation, nil end,
		save = function(st, a)
			if a.preview and edit(st).preview then st.draft.preview = false else save(st, a) end
		end,
		advanced = function(st) local d = edit(st); d.advanced = not d.advanced end,
		enabled = function(st, a) local d = edit(st); d.form.disabled, d.preview = not a.value, false end,
		picker = function(st, a) local d = edit(st); d.picker = d.picker ~= a.key and a.key or nil end,
		field = function(st, a)
			local d = edit(st)
			d.preview, d.picker = false, nil
			local target = a.index and d.form.steps[a.index] or a.key == "filter" and d or d.form
			target[a.key] = a.value or ""
			if a.key == "schedule" and mac then native("job_schedule", {schedule = target.schedule}) end
		end,
		owner = function(st, a)
			local d = edit(st)
			d.owner, d.form.for_project, d.preview, d.changed_owner = a.id, a.special, false, true
			d.form.folder = a.folder or (a.id and not d.job and d.form.folder or "")
		end,
		step = function(st, a)
			local d = edit(st)
			d.preview = false
			local list = d.form.steps
			if a.kind then
				local at = #list + 1
				if list[#list] and list[#list].kind == 3 then at = at - 1 end
				table.insert(list, at, {kind = a.kind, name = "", text = ""})
			else
				local step = table.remove(list, a.index)
				if a.move ~= 0 then table.insert(list, a.index + a.move, step) end
			end
		end,
	},
}
