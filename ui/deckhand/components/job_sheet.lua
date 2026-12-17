-- The window reads the complete note only on Edit, and applies the form to that
-- revision with the core's note writer. Never save from a redacted list preview.
local k = ui.kit
local KINDS = {"Script", "Prompt", "Follow-up", "Handoff"}
local ADVANCED = {{"hours", "Active hours · 07-22"}, {"max_cost", "Max cost · USD"}, {"timeout", "Timeout · 20m"},
	{"max_turns", "Max turns"}, {"touches", "Touches · comma-separated paths"}, {"script_timeout", "Script timeout · 5m"},
	{"script_env", "Script environment · variable names only"}, {"max_sessions", "Handoff · max sessions (1–20)"}}
local ACCESS = {{"Read only", "read"}, {"Full", "full"}}
local NOTIFY = {{"Always", "always"}, {"Needs attention", "attention"}, {"Never", "never"}}
local PRESETS = {{"Manual", "manual"}, {"Hourly", "0 * * * *"}, {"Every N hours", "every 2h"}, {"Daily", "0 7 * * *"}, {"Weekdays", "0 7 * * 1-5"}}
local function blank()
	return {name = "", schedule = "manual", for_project = "none", folder = "", access = "read", notify = "always",
		steps = {{kind = 1, name = "", text = ""}}}
end

-- Only serials can reach persisted state. Drafts (including the source note)
-- survive a live UI reload, never a cold start. Each placement has its own state.
local incoming, placed, request, loaded, last_seq, web = nil, nil, 0, 0, 0, false
local focus_new -- nil on reload, false after observing a different focus
local reply, validation, preview, history, parsed = {seq = 0}, {}, {}, {}, {}
local function start(data)
	local f = data.form or blank()
	for i = #f.steps, (f.n_steps or #f.steps) + 1, -1 do f.steps[i] = nil end
	local job = data.job ~= "" and data.job or nil
	incoming = {form = f, job = job, based_on = job and data.based_on, seq = last_seq, advanced = job ~= nil,
		owner = data.owner, place = data.place, readonly = data.readonly, dirty = data.dirty, base_note = data.base_note,
		request = data.request, loaded = not data.request and not data.place and loaded or nil}
	validation, preview = {}, {}
end
local function draft(st)
	if incoming and (incoming.fresh or incoming.request and st.request ~= incoming.request or incoming.loaded and st.loaded ~= incoming.loaded
		or incoming.place and st.place ~= incoming.place) then return incoming end
	return st.draft
end
local function edit(st)
	local d = draft(st)
	st.draft, st.request, st.loaded, st.place = d, request, loaded, d and d.place
	if d then d.fresh = nil end
	if d and d.edit_note and not d.note and preview.ok and preview.seq > d.seq then d.note = preview.data.note end
	return d
end
local function native(action, args)
	deck.actions.dispatch({kind = "native", action = action, args = args})
end
local function payload(d)
	return {form = not d.note and d.form or nil, note = d.note, job = d.job, based_on = d.based_on, base_note = d.base_note,
		project_id = d.owner, place = d.place}
end
local function changed(d)
	d.dirty, d.preview, d.picker, d.confirm = true, false, nil, nil
	d.error = nil
	if not web then deck.timer.after(180, "validate") end
end
local function leave(st, action)
	local d = edit(st)
	if not d then return end
	if d.dirty and d.confirm ~= action then d.confirm = action; return end
	if action == "editor" then deck.actions.dispatch(deck.act("job_open", {job = d.job, what = "note"})) end
	if action == "reload" then
		d.confirm = nil
		native("job_form_load", {job = d.job})
		return
	end
	if focus_new then deck.actions.dispatch(deck.act("set_focus", {widget = ""})) end
	-- A result belongs to one placement. Don't replay a closed edit in the
	-- other Jobs page when an appearance change reloads the package.
	if not web and d.loaded then native("job_form_close", {}) end
	st.draft, incoming, parsed, preview, validation = nil, nil, {}, {}, {}
end
local function save(st, a)
	local d = edit(st)
	if not d or d.readonly or d.saving then return end
	if not a.preview then
		d.saving, d.error, st.sent = a.save_serial, nil, a.save_serial
		if focus_new then deck.actions.dispatch(deck.act("set_focus", {widget = ""})) end
	end
	local f = d.form
	if a.web then
		d.seq = last_seq -- open until the browser's own job_create outcome (web_result) is ok
		deck.actions.dispatch(deck.act("job_create", {name = f.name, schedule = f.schedule, prompt = f.steps[1].text,
			folder = f.folder ~= "" and f.folder or nil, project_id = d.owner, for_project = f.for_project}))
		return
	end
	d.seq, d.preview, d.edit_note = last_seq, a.preview, a.as_note
	local args = payload(d)
	args.as_note, args.save_serial = a.as_note, a.save_serial
	native(a.preview and "job_form_preview" or "job_form_save", args)
end

local function field(key, value, hint, index, which, step_kind)
	return ui.field{key = key, label = step_kind or hint, value = value or "", placeholder = hint, bg = "bg_field", border = "line_strong", w = "grow",
		h = step_kind and 336 or which == "text" and 148 or 32, code = which == "text", wrap = which == "text", on_change = ui.intent("field", {key = which or key, index = index})}
end
local function chips(key, current, values)
	local buttons = {}
	for _, v in ipairs(values) do
		local selected = current == v[2]
		buttons[#buttons + 1] = k.button{key = key .. ":" .. v[1], label = v[1], selected = selected, intent = "quiet", dense = true,
			on_press = ui.intent("field", {key = key, value = v[2]})}
	end
	return ui.row{key = key == "schedule" and "presets" or key, gap = 4, wrap = true, table.unpack(buttons)}
end
local function model(p, d, key)
	local value, query = d.form[key] or "", d.query or ""
	local rows = {}
	if d.picker == key then
		local function option(id, label, v)
			rows[#rows + 1] = k.menu_item{key = id, label = label, on_press = ui.intent("field", {key = key, value = v})}
		end
		option("default", "pi default", "")
		if query:find("%S") then option("custom", "Use custom: " .. query, query) end
		for i, m in ipairs(p.models) do
			local pos, name = 1, m.id:lower()
			for c in query:lower():gmatch("%S") do
				local match = name:find(c, pos, true)
				if not match then pos = nil; break end
				pos = match + 1
			end
			if pos then option("model:" .. i, m.id, m.id) end
		end
	end
	local base, level = value:match("^(.+/.+):(%a+)$")
	if not ({off = true, minimal = true, low = true, medium = true, high = true, xhigh = true})[level] then base = nil end
	local think = {}
	if key == "model" and (value ~= "" or p.web) then
		for _, name in ipairs({"Default", "Off", "Low", "Medium", "High", "XHigh"}) do
			think[#think + 1] = {name, (base or value) .. (name == "Default" and "" or ":" .. name:lower())}
		end
	end
	return ui.column{key = "picker:" .. key, gap = 4,
		ui.row{key = "name", gap = 4, field(key, value, "pi default · provider/model"),
			k.button{key = "pick", label = "Pick model…", on_press = ui.intent("picker", {key = key})}},
		#rows > 0 and ui.field{key = "query", value = query, placeholder = "Find a model or enter a custom ID", bg = "bg_field", h = 30, on_change = ui.intent("query")} or false,
		#rows > 0 and ui.scroll{key = "models", max_h = 140, k.menu{key = "list", label = "Models", table.unpack(rows)}} or false,
		#think > 0 and ui.text{key = "title", "Thinking", tone = "secondary"} or false,
		#think > 0 and chips(key, value, think) or false}
end
local function steps(f, hints, inline)
	local rows, add = {}, {}
	for i, step in ipairs(f.steps) do
		local function button(key, label, move, disabled)
			return k.button{key = key, label = label, intent = move == 0 and "danger" or "quiet", dense = true, disabled = disabled, on_press = ui.intent("step", {index = i, move = move})}
		end
		local kind = KINDS[step.kind + 1]
		local options = not inline or inline.step_options == i
		local hint = hints[i] and hints[i] ~= "" and hints[i] or nil
		local controls = options and {button("up", "Up", -1, i == 1), button("down", "Down", 1, i == #f.steps), button("remove", "Remove", 0, false)}
		local head = inline and {ui.badge{key = "number", tostring(i), bg = "sel", fg = "accent"},
			ui.text{key = "title", kind, w = "grow", weight = "semibold"},
			(step.name or "") ~= "" and ui.text{key = "name", step.name, tone = "secondary", max_w = 120, clip = true} or false,
			k.button{key = "options", label = "Options", dense = true, intent = "quiet", icon = options and "chevron_down" or "chevron_right",
				on_press = ui.intent("step_options", {index = i})}} or
			{ui.text{key = "title", i .. ". " .. kind, w = "grow", weight = "semibold"}, table.unpack(controls)}
		rows[#rows + 1] = k.card{key = "step:" .. i, w = "grow", pad = inline and 0 or nil, gap = inline and 0 or nil,
			k.toolbar{key = "head", label = "Step " .. i, pad = inline and {6, 12} or nil, table.unpack(head)},
			inline and controls and k.toolbar{key = "controls", label = "Step " .. i .. " actions", table.unpack(controls)} or false,
			(options or hint or step.kind ~= 1) and ui.text{key = "hint", hint or (step.kind == 0 and "Enter the command without code fences." or
				step.kind == 3 and "One session per item · {key} {folder} {title} {item_file}" or step.kind == 2 and "Continue the last prompt · {prev}" or "Describe the task and what to report."),
				tone = "secondary", wrap = true, pad = inline and {6, 12} or nil} or false,
			options and field("step_name", step.name, "Optional name", i, "name") or false,
			field(i == 1 and step.kind == 1 and "prompt" or "text", step.text, step.kind == 0 and "Command without code fences" or "What should pi do?", i, "text", inline and kind)}
	end
	if inline then
		rows[#rows + 1] = k.button{key = "add_step", label = "Add step", icon = "plus", intent = "quiet", fg = "accent", disabled = #f.steps >= 12,
			on_press = ui.intent("picker", {key = "add"})}
	end
	if not inline or inline.picker == "add" then
		for i, name in ipairs(KINDS) do
			add[i] = k.button{key = "add:" .. name:lower(), label = "+ " .. name, intent = "quiet", disabled = #f.steps >= 12,
				on_press = ui.intent("step", {kind = i - 1})}
		end
		rows[#rows + 1] = ui.row{key = "add", gap = 4, wrap = true, table.unpack(add)}
	end
	return ui.column{key = "steps", gap = 8, table.unpack(rows)}
end
local function enabled(f)
	return ui.toggle{key = "enabled", label = "Enabled", on = not f.disabled, on_toggle = ui.intent("enabled")}
end
local function advanced(p, d, inline)
	local f, rows = d.form, {}
	if d.job and not inline then rows[1] = enabled(f) end
	for _, x in ipairs(ADVANCED) do
		rows[#rows + 1] = ui.text{key = "label:" .. x[1], x[2], tone = "secondary"}
		rows[#rows + 1] = field(x[1], f[x[1]], "Use default")
	end
	rows[#rows + 1] = ui.text{key = "isolate", "Worktree", tone = "secondary"}
	rows[#rows + 1] = chips("worktree", f.worktree or "", {{"Default", ""}, {"On", "true"}, {"Off", "false"}})
	rows[#rows + 1] = ui.text{key = "handoff", "Handoff model", tone = "secondary"}
	rows[#rows + 1] = model(p, d, "handoff_model")
	return ui.column{key = "limits", gap = 8, pad = 12, bg = "bg_panel", radius = "radius.md", table.unpack(rows)}
end

local function inline_fields(p, d, info, choices, at, every, custom, expression, current)
	local f = d.form
	local function picker(key, label, value, options)
		local open = d.picker == key
		return ui.column{key = "select:" .. key, gap = 6, w = "grow",
			ui.text{key = "label", label, weight = "medium"},
			k.button{key = "pick", label = label .. ": " .. value, hide_label = true, bg = "bg_field", border = "line_strong", w = "grow", min_h = 36,
				on_press = ui.intent("picker", {key = key}),
				ui.text{key = "value", value, w = "grow", clip = true}, ui.icon{key = "arrow", name = open and "chevron_down" or "chevron_right"}},
			open and options or false}
	end
	local function select_field(key, label, values, selected)
		local value = key == "schedule" and expression and "Custom" or f[key] or ""
		for _, v in ipairs(values) do
			if v[2] == selected then value = v[1]; break end
		end
		return picker(key, label, value ~= "" and value or "Default", d.picker == key and chips(key, selected, values))
	end
	local owner = ({none = "Standalone", atlas = "Atlas", chats = "Chats"})[f.for_project]
	local selected = d.owner or (not d.changed_owner and p.owners[d.job])
	if not owner then
		for _, w in ipairs(p.workspaces) do
			if w.id == selected then owner = w.label; break end
		end
		if not owner and not d.changed_owner and (current.owner or "") ~= "" then owner = current.owner end
	end
	local preset = every and "every 2h" or at and ((d.days == "1-5" or f.schedule:match("1%-5$")) and "0 7 * * 1-5" or "0 7 * * *") or f.schedule
	local definition = ui.column{key = "definition", w = "grow", min_w = not p.stack and 330 or nil, gap = 16,
		k.section{key = "head", label = "Job definition", action = d.job and enabled(f) or false},
		k.field{key = "name", label = "Name", value = f.name, placeholder = "Give this job a name", min_h = 36, on_change = ui.intent("field", {key = "name"})},
		steps(f, info.hints or {}, d),
		ui.column{key = "agent", gap = 6,
			ui.text{key = "label", "Model", weight = "medium"}, model(p, d, "model"),
			ui.text{key = "harness", "Runs pi · Limits: Settings › Job defaults", tone = "secondary", wrap = true}}}
	local settings = ui.column{key = "fields", w = "grow", min_w = not p.stack and 240 or nil, max_w = not p.stack and 294 or nil, gap = 16,
		k.section{key = "when", label = "Schedule"},
		ui.column{key = "repeat", gap = 6,
			ui.row{key = "timing", gap = 10, align = "start",
				select_field("schedule", "Repeat", PRESETS, preset),
				(every or at) and ui.column{key = "time", gap = 6, w = 90,
					ui.text{key = "label", every and "Hours" or "Local time", weight = "medium"},
					every and field("every_n", every, "N") or field("at", at, "HH:MM")} or false},
			k.button{key = "custom", label = "Custom schedule", icon = custom and "chevron_down" or "chevron_right", intent = "quiet", dense = true,
				on_press = ui.intent("custom", {open = not custom})},
			not custom and expression and ui.text{key = "expression", f.schedule, tone = "secondary", wrap = true} or false,
			custom and k.field{key = "schedule", label = "Interval, date or cron", value = f.schedule, help = "For example, every 30m or 15 8 * * *", on_change = ui.intent("field", {key = "schedule"})} or false,
			info.schedule == f.schedule and info.line and ui.text{key = "next", info.line, tone = info.valid and "secondary" or "error", wrap = true} or false},
		ui.separator{key = "owner_line"}, k.section{key = "workspace", label = "Workspace"},
		picker("owner", "Belongs to", owner or "Choose a project", choices),
		k.field{key = "folder", label = "Runs in", value = f.folder or "", placeholder = "Use the owner's folder", min_h = 36, on_change = ui.intent("field", {key = "folder"})},
		ui.separator{key = "access_line"}, k.section{key = "settings", label = "Run settings"},
		select_field("access", "Access", ACCESS, f.access), select_field("notify", "Notify", NOTIFY, f.notify),
		k.button{key = "advanced", label = "Advanced", icon = d.inline_advanced and "chevron_down" or "chevron_right", intent = "quiet", on_press = ui.intent("inline_advanced")},
		d.inline_advanced and advanced(p, d, true) or false}
	if p.stack then return ui.column{key = "columns", w = "grow", gap = 24, definition, settings} end
	return ui.row{key = "columns", w = "grow", gap = 32, wrap = true, align = "start", definition, settings}
end

local function run_history(p, d)
	local rows = {}
	local data = history.data or {}
	if data.job == d.job then
		for i, run in ipairs(data.runs or {}) do
			local m = run.meta or {}
			rows[i] = ui.column{key = "run:" .. i, gap = 4, pad = 8, bg = "bg_panel",
				ui.text{key = "status", (run.run or "") .. " · " .. (m.status or "") .. " · " .. (m.turns or 0) .. " turns · $" .. (m.cost or 0), wrap = true},
				ui.text{key = "headline", m.headline or "", wrap = true, tone = "secondary"}}
		end
	end
	if #rows == 0 then
		for i, line in ipairs((p.items[d.job] or {}).history or {}) do rows[i] = ui.text{key = "run:" .. i, line, wrap = true} end
	end
	if #rows == 0 then rows[1] = ui.text{key = "none", history.error or "No runs yet", tone = "secondary"} end
	return ui.column{key = "runs", gap = 8,
		k.button{key = "refresh", label = "Refresh history", on_press = deck.act("job_runs", {job = d.job, limit = 30})}, table.unpack(rows)}
end

-- A browser cannot submit a whole note with job_create. Keep all the fields in
-- sight, but never pretend the redacted list preview is an editable definition.
local SIMPLE = {folder = true, schedule = true, prompt = true, at = true, every_n = true, filter = true, owners = true, presets = true}
local function read_only(n, simple)
	if type(n) ~= "table" then return end
	if n.key == "advanced" or n.key == "custom" or simple and (SIMPLE[n.key] or n.key == "name" and n.t == "field") then return end
	if n.on_change or n.on_press or n.on_toggle then n.disabled, n.on_change, n.on_press, n.on_toggle = true, nil, nil, nil end
	for _, child in ipairs(n) do read_only(child, simple) end
end

return ui.component{
	id = "deckhand.job_sheet",
	state = {schema = 2, defaults = {request = 0, loaded = 0}, persist = {"request", "loaded"}, retain = {"draft", "place", "sent"}},
	select = function(v)
		local w, status = v.window or {}, v.status or {}
		web = v.client.caps.local_window ~= true
		local r, req = w.last_result or {}, w.request or {}
		local owners, items = {}, {}
		for _, j in ipairs((v.jobs or {}).items or {}) do owners[j.id], items[j.id] = j.owner_project, j end
		local boot = (w.boot or "") .. ":"
		local native_request = not web and req.id == "job_new" and boot .. req.serial
		if status.focus_widget == "jobs" and status.focus_target == "new" then
			if not focus_new then
				-- Releasing focus must not replay a standing native request.
				request = native_request or boot .. "focus:new"
				start({request = request})
				-- Re-entry is a new click; on reload respect the consumed request.
				incoming.fresh, focus_new = focus_new == false, true
			end
		else
			focus_new = false
			if native_request and native_request ~= request then
				request = native_request
				start({request = request})
			end
		end
		if (r.seq or 0) > last_seq then
			last_seq = r.seq
			if r.command == "job_runs" then
				history = r
			elseif not web then
				if r.command == "job_form_new" and r.ok then
					local f = blank()
					f.for_project, f.folder = r.data.for_project, r.data.folder
					loaded = boot .. r.seq
					start({form = f})
				elseif r.command == "job_form_load" or r.command == "job_form_parse" then
					if r.ok then
						loaded = boot .. r.seq
						start(r.data)
						if r.command == "job_form_parse" then
							incoming.base_note, incoming.dirty, incoming.place = parsed.note, true, parsed.place
							parsed = {}
						end
					else reply = r end
				elseif r.command == "job_form_close" then reply = r
				elseif r.command == "job_form_preview" then preview = r
				elseif r.command == "job_form_validate" then validation = r end
			end
		end
		return {workspaces = k.local_projects(v), owners = owners, web = web, items = items, stack = (v.client.width_class or "wide") ~= "wide",
			host = status.host_name or "Deckhand host", request = request, loaded = loaded, history = history, seq = last_seq,
			models = ((v.settings or {}).choices or {}).models or {}, reply = reply, preview = preview, validation = validation}
	end,
	render = function(p, st, ctx)
		if ctx.placement == "new_button" then
			return ui.row{key = "launch", k.button{key = "new", icon = "plus", label = "New job", intent = "primary", min_h = 34,
				on_press = {kind = "native", action = "job_form_new", args = {}}}}
		end
		local inline = ctx.placement == "inline" and not p.web
		local project = (ctx.placement or ""):match("^for:(%d+):%d+$")
		local view = p.web and (ctx.placement or ""):match("^view:(.+):%d+$")
		local place = (project or view) and ctx.placement or nil
		if ctx.profile == "compact" then return ui.text{key = "desktop", "Edit jobs at your Mac · " .. p.host, tone = "secondary"} end
		if place and placed ~= place then
			placed = place
			if project then
				start({owner = tonumber(project), place = place})
				incoming.form.for_project = nil
			elseif p.items[view] then
				local j, f = p.items[view], blank()
				f.name, f.schedule, f.model, f.folder, f.disabled = j.name, j.schedule or "manual", j.model, j.folder, not j.enabled
				f.access, f.notify, f.max_turns = j.access, j.notify, j.max_turns and tostring(j.max_turns)
				f.timeout, f.for_project = j.timeout and tostring(j.timeout) .. "s" or nil, j.owner_kind == "other" and "none" or j.owner_kind
				f.steps[1].text = j.prompt or ""
				start({form = f, job = j.id, readonly = true, place = place})
			end
		end
		local d = draft(st)
		if d and d.place ~= place then d = nil end
		local new = not place and k.button{key = "new", icon = "plus", label = "New job…", intent = "primary", on_press = ui.intent("new")} or false
		if not d or (p.reply.seq > d.seq and p.reply.ok) then
			if inline or place then return ui.row{key = "closed", hidden = true} end
			return ui.column{key = "launcher", new, p.reply.command == "job_form_load" and ui.text{key = "error", p.reply.error, tone = "error", wrap = true} or false}
		end
		local f = d.form
		local close, owners = ui.intent(d.confirm and "keep" or "leave", {action = "cancel"}), {}
		local selected = d.owner or (not d.changed_owner and p.owners[d.job])
		for _, o in ipairs({{"none", "Standalone"}, {"atlas", "Atlas"}, {"chats", "Chats"}}) do
			owners[#owners + 1] = k.button{key = "for:" .. o[1], label = o[2], selected = f.for_project == o[1],
				intent = "quiet", dense = true, on_press = ui.intent("owner", {special = o[1]})}
		end
		local choices = k.project_choices{projects = p.workspaces, leading = owners, selected = selected, prefix = "for:",
			query = d.filter, page = d.owner_page, search = ui.intent("field", {key = "filter"}),
			move = function(page) return ui.intent("owner_page", {page = page}) end,
			pick = function(w) return ui.intent("owner", {id = w.id, folder = w.cwd}) end}
		local check = (p.validation.seq or 0) > d.seq and p.validation or {}
		local info = check.data or {}
		local note = d.preview and (p.preview.seq or 0) > d.seq and p.preview
		local raw = d.note or (d.edit_note and note and note.ok and note.data.note)
		local ready = not d.readonly and (raw or (f.name:find("%S") and #f.steps > 0 and (not p.web or f.steps[1].text:find("%S"))))
		local title = d.readonly and "View job" or d.job and "Edit job" or "New job"
		local err = d.error or note and not note.ok and note.error or p.reply.seq > d.seq and p.reply.error or check.error
		local every = d.every_n or f.schedule:match("^every (%d+)h$")
		local m, h, days = f.schedule:match("^(%d+) (%d+) %* %* (.+)$")
		local at = d.at or h and (days == "*" or days == "1-5") and string.format("%02d:%02d", tonumber(h), tonumber(m))
		local expression = not every and not at and f.schedule ~= "manual" and f.schedule ~= "0 * * * *"
		local custom = d.custom == true or (d.custom == nil and expression)
		local current = p.items[d.job] or {}
		local definition = not inline and ui.column{key = "definition", w = "grow", min_w = 340, gap = 10,
				k.field{key = "name", label = "Name", value = f.name, placeholder = "Job name", on_change = ui.intent("field", {key = "name"})},
				(current.running or current.paused) and ui.row{key = "state", gap = 8, wrap = true,
					current.running and k.status{key = "running", state = "working", label = "Running"} or false,
					current.paused and k.status{key = "paused", state = "idle", icon = "pause", label = "Paused"} or false} or false,
				ui.text{key = "instructions", d.readonly and "Steps · prompt preview" or "Steps", weight = "medium"}, steps(f, info.hints or {}),
				ui.text{key = "agent", "Model", weight = "medium"}, model(p, d, "model"),
				ui.text{key = "harness", "Runs pi · Limits: Settings › Job defaults", tone = "secondary", wrap = true}}
		local settings = not inline and ui.column{key = "fields", w = "grow", min_w = 300, gap = 8,
				ui.text{key = "when", "Schedule", weight = "medium"}, chips("schedule", f.schedule, PRESETS),
				every and ui.row{key = "count", gap = 8, align = "center", ui.text{key = "prefix", "Every"}, field("every_n", every, "N"), ui.text{key = "hours", "hours"}} or false,
				at and ui.row{key = "time", gap = 8, align = "center", ui.text{key = "prefix", "At"}, field("at", at, "HH:MM")} or false,
				k.button{key = "custom", label = "Custom schedule", icon = custom and "chevron_down" or "chevron_right", intent = "quiet", on_press = ui.intent("custom", {open = not custom})},
				not custom and expression and ui.text{key = "expression", f.schedule, tone = "secondary", wrap = true} or false,
				custom and k.field{key = "schedule", label = "Interval, date or cron", value = f.schedule, help = "For example, every 30m or 15 8 * * *", on_change = ui.intent("field", {key = "schedule"})} or false,
				info.schedule == f.schedule and info.line and ui.text{key = "next", info.line, tone = info.valid and "secondary" or "error", wrap = true} or false,
				ui.separator{key = "owner_line"}, ui.text{key = "owner_title", "Belongs to", weight = "medium"},
				choices,
				ui.text{key = "where", "Runs in", weight = "medium"},
				field("folder", f.folder, d.readonly and "On " .. p.host or "Use the owner's folder"),
				ui.separator{key = "access_line"}, ui.text{key = "access_title", "Access", weight = "medium"}, chips("access", f.access, ACCESS),
				ui.text{key = "notify_title", "Notify", weight = "medium"}, chips("notify", f.notify, NOTIFY),
				k.button{key = "advanced", label = "Advanced", icon = d.advanced and "chevron_down" or "chevron_right", on_press = ui.intent("advanced")},
				d.advanced and advanced(p, d) or false}
		local body = ui.scroll{key = "body", w = "grow", grow = 1, gap = 12, pad = {8, 0, 12, 0},
			note and note.ok and ui.markdown{key = "note", src = note.data.note} or false,
			inline and inline_fields(p, d, info, choices, at, every, custom, expression, current) or
				ui.row{key = "columns", w = "grow", gap = 24, wrap = true, align = "start", definition, settings}}
		if p.web then read_only(body, not d.job) end
		if raw then body = ui.field{key = "source", value = raw, code = true, wrap = true, w = "grow", grow = 1, bg = "bg_field", on_change = ui.intent("note")} end
		if d.history then body = ui.scroll{key = "history_body", grow = 1, pad = 12, run_history(p, d)} end
		local tools = (not p.web or d.job) and k.toolbar{key = "head", label = "Job definition",
					d.job and k.button{key = "history", label = d.history and "Back" or "Run history", on_press = ui.intent("history")} or false,
					not p.web and not d.history and k.button{key = "edit_note", label = raw and "Back to form" or "Edit as note", on_press = raw and ui.intent("parse") or ui.intent("save", {preview = true, as_note = true})} or false,
					not p.web and not raw and not d.history and k.button{key = "preview_note", label = note and "Hide preview" or "Preview note", intent = "quiet", on_press = ui.intent("save", {preview = true})} or false} or false
		local error_line = err and err ~= "" and ui.text{key = "error", err, tone = "error", pad = {4, 12}, wrap = true} or false
		local footer = d.confirm and k.toolbar{key = "confirm", label = "Discard changes", pad = 12,
					ui.text{key = "ask", "Discard unsaved changes?", weight = "semibold", w = "grow"},
					k.button{key = "keep", label = "Keep editing", on_press = ui.intent("keep")},
					k.button{key = "discard", label = "Discard", intent = "danger", on_press = ui.intent("leave", {action = d.confirm})}} or
				k.toolbar{key = "actions", label = "Job form actions", w = "100%", pad = {8, 0},
					inline and ui.text{key = "state", d.saving and "Saving…" or d.dirty and "Unsaved changes" or d.job and "No changes" or "Draft", tone = "secondary"} or false,
					d.job and k.button{key = "open_editor", label = p.web and "Open note" or "Open in Editor", on_press = ui.intent("leave", {action = "editor"})} or false,
					d.job and not p.web and k.button{key = "reload", label = "Reload", on_press = ui.intent("leave", {action = "reload"})} or false,
					ui.spacer{key = "space", grow = 1}, k.button{key = "cancel", label = "Cancel", on_press = close},
					k.button{key = "create", label = d.job and "Save" or "Create", save_key = true, intent = "primary", disabled = not ready or d.saving ~= nil,
						on_press = ready and ui.intent("save", {web = p.web, save_serial = math.max(st.sent or 0, p.seq) + 1, web_result = p.web and "job_create" or nil}) or nil}}
		if inline then
			footer.max_w, footer.w = 1040, "grow"
			local owner = current.owner_kind == "other" and "Standalone" or current.owner
			return ui.column{key = "editor", ui.dialog{key = "form", label = title, replace_parent = true, modal = true, dismiss = false, bg = "bg_app",
				desc = d.dirty and "Unsaved changes" or nil, on_toggle = close, w = "grow", h = "grow", align = "center", pad = {0, p.stack and 12 or 24},
				ui.column{key = "panel", max_w = 1040, w = "grow", grow = 1, gap = 12, pad = {22, 0, 6, 0},
					ui.row{key = "location", gap = 8, align = "center", ui.icon{key = "folder", name = "folder", fg = "text_secondary"},
						ui.text{key = "owner", owner and owner .. "  /  Jobs" or "All jobs", tone = "secondary", clip = true}},
					ui.row{key = "header", gap = 12, align = "center", min_h = 36, wrap = true,
						ui.text{key = "title", current.name or title, role = "heading", weight = "bold", wrap = true},
						d.job and ui.badge{key = "editing", "Editing", fg = "accent", bg = "sel"} or false},
					tools,
					ui.separator{key = "top"}, body, error_line, ui.separator{key = "bottom"}}, footer}}
		end
		return ui.column{key = "launcher", new,
			k.dialog{key = "form", pad = 20, gap = 8, dismiss = false, label = title, header = k.dialog_header{label = title, close = close},
				desc = d.dirty and "Unsaved changes" or nil, modal = true, w = 960, h = "grow", max_h = 740, on_toggle = close,
				tools, body,
				p.web and ui.text{key = "at_mac", (d.job and "Read-only preview. Save the complete job" or "Create a single-prompt job here. Set model, steps and limits") .. " at your Mac · " .. p.host, tone = "secondary", wrap = true, pad = {4, 12}} or false,
				error_line, footer}}
	end,
	intents = {
		new = function(st)
			st.request, st.loaded, st.draft = request, loaded, {form = blank(), seq = last_seq}
		end,
		validate = function(st)
			local d = st.draft
			if d and d.dirty and not d.saving and not web then native("job_form_validate", payload(d)) end
		end,
		save_result = function(st, r)
			local d = st.draft
			if not d or d.saving ~= r.save_serial or r.command ~= (web and "job_create" or "job_form_save") then return end
			if not r.ok then d.saving, d.error = nil, r.error; return end
			st.draft, incoming, parsed, preview, validation = nil, nil, {}, {}, {}
		end,
		leave = function(st, a) leave(st, a.action) end,
		keep = function(st) edit(st).confirm = nil end,
		save = function(st, a)
			if a.preview and not a.as_note and edit(st).preview then st.draft.preview = false else save(st, a) end
		end,
		parse = function(st)
			local d = edit(st)
			parsed = payload(d)
			native("job_form_parse", parsed)
		end,
		note = function(st, a) local d = edit(st); d.note = a.value or ""; changed(d) end,
		history = function(st)
			local d = edit(st)
			d.history = not d.history
			if d.history then deck.actions.dispatch(deck.act("job_runs", {job = d.job, limit = 30})) end
		end,
		custom = function(st, a) edit(st).custom = a.open end,
		step_options = function(st, a) local d = edit(st); d.step_options = d.step_options ~= a.index and a.index or nil end,
		inline_advanced = function(st) local d = edit(st); d.inline_advanced = not d.inline_advanced end,
		advanced = function(st) local d = edit(st); d.advanced = not d.advanced end,
		enabled = function(st, a) local d = edit(st); d.form.disabled = not a.value; changed(d) end,
		picker = function(st, a) local d = edit(st); d.picker, d.query = d.picker ~= a.key and a.key or nil, "" end,
		query = function(st, a) edit(st).query = a.value or "" end,
		field = function(st, a)
			local d, value = edit(st), a.value or ""
			if a.key == "filter" then d.filter, d.owner_page = value, 1; return end
			local f = d.form
			if a.key == "every_n" then
				d.every_n, f.schedule = value, "every " .. value .. "h"
			elseif a.key == "at" then
				d.days = d.days or (f.schedule:match("1%-5$") and "1-5" or "*")
				local h, m = value:match("^(%d%d?):(%d%d)$")
				d.at, f.schedule = value, h and (tonumber(m) .. " " .. tonumber(h) .. " * * " .. d.days) or "Invalid time"
			else
				if a.key == "schedule" then d.every_n, d.at, d.days = nil, nil, nil end
				local target = a.index and f.steps[a.index] or f
				target[a.key] = value
			end
			changed(d)
		end,
		owner_page = function(st, a) edit(st).owner_page = a.page end,
		owner = function(st, a)
			local d = edit(st)
			d.owner, d.form.for_project, d.changed_owner = a.id, a.special, true
			if not d.job then d.form.folder = a.folder or (a.id and d.form.folder or "") end
			changed(d)
		end,
		step = function(st, a)
			local d = edit(st)
			local list = d.form.steps
			if a.kind then
				local at = #list + 1
				if list[#list] and list[#list].kind == 3 then at = at - 1 end
				table.insert(list, at, {kind = a.kind, name = "", text = ""})
			else
				local step = table.remove(list, a.index)
				if a.move ~= 0 then table.insert(list, a.index + a.move, step) end
			end
			changed(d)
		end,
	},
}
