-- The window reads the complete note only on Edit, and applies the form to that
-- revision with the core's note writer. Never save from a redacted list preview.
local k = ui.kit
local KINDS = {"Script", "Prompt", "Follow-up", "Handoff"}
local ADVANCED = {{"hours", "Active hours", "07-22"}, {"max_cost", "Max cost", "USD"}, {"timeout", "Timeout", "20m"},
	{"max_turns", "Max turns", ""}, {"touches", "Touches", "Comma-separated paths"}, {"script_timeout", "Script timeout", "5m"},
	{"script_env", "Script environment", "Variable names only"}, {"max_sessions", "Handoff sessions", "1–20"}}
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
	-- A placement's state goes with it (All jobs left): a draft with unsaved changes is still the user's.
	return st.draft or incoming and incoming.dirty and incoming or nil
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
		d.saving, d.error, d.failed, st.sent = a.save_serial, nil, nil, a.save_serial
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

local function field(key, value, hint, index, which, h, label)
	return ui.field{key = key, label = label or hint, value = value or "", placeholder = hint, bg = "bg_field", border = "line_strong", w = "grow",
		h = h or (which == "text" and 148 or 32), code = which == "text", wrap = which == "text", on_change = ui.intent("field", {key = which or key, index = index})}
end
-- Two to five exclusive choices. Option keys stay `<key>:<label>`, as the scenes press them.
local function segmented(key, label, current, values)
	local options = {}
	for _, v in ipairs(values) do options[#options + 1] = {v[2], v[1], key .. ":" .. v[1]} end
	return k.segmented{key = key == "schedule" and "presets" or key, label = label, value = current, wrap = true, options = options,
		action = function(v) return ui.intent("field", {key = key, value = v}) end}
end
-- A form row: the label (and one line) left, the control right; narrow rows put it underneath.
local function row(key, label, control, desc, w)
	return k.setting{key = key, label = label, desc = desc, pad = {10, 14},
		control = control and ui.row{key = "control", w = w or 320, justify = "end", control} or nil}
end
-- A field-like trigger for a choice that opens below it (the owner list pages and searches).
local function trigger(label, value, open, action)
	return k.button{key = "pick", label = label .. ": " .. value, hide_label = true, bg = "bg_field", border = "line_strong", w = "grow", min_h = 32,
		justify = "start", pad = {4, 8, 4, 10}, on_press = action,
		ui.text{key = "value", value, w = "grow", clip = true}, ui.icon{key = "arrow", name = open and "chevron_down" or "chevron_right", fg = "text_secondary"}}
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
			think[#think + 1] = {(base or value) .. (name == "Default" and "" or ":" .. name:lower()), name}
		end
	end
	return ui.column{key = "picker:" .. key, gap = 6, w = "grow",
		ui.row{key = "name", gap = 4, w = "grow", field(key, value, "pi default · provider/model"),
			k.button{key = "pick", label = "Pick…", dense = true, on_press = ui.intent("picker", {key = key}), ui.tooltip{key = "tip", "Pick a model"}}},
		#rows > 0 and ui.field{key = "query", value = query, placeholder = "Find a model or enter a custom ID", bg = "bg_field", border = "line_strong", h = 30, on_change = ui.intent("query")} or false,
		#rows > 0 and ui.scroll{key = "models", max_h = 160, k.menu{key = "list", label = "Models", table.unpack(rows)}} or false,
		#think > 0 and ui.row{key = "thinking", gap = 8, align = "center", w = "grow",
			ui.text{key = "title", "Thinking", fg = "text_secondary", w = "grow"},
			k.select{key = "level", label = "Thinking", value = value, options = think, min_w = 120, dense = true, open = d.picker == "think:" .. key,
				toggle = ui.intent("picker", {key = "think:" .. key}), action = function(v) return ui.intent("field", {key = key, value = v}) end}} or false}
end
local STEP_HINTS = {[0] = "Enter the command without code fences.", "Describe the task and what to report.",
	"Continue the last prompt · {prev}", "One session per item · {key} {folder} {title} {item_file}"}
local STEP_ABOUT = {[0] = "Run a shell command", "Ask pi to do a task", "Continue the last prompt", "One session per item"}
local function steps(d, hints, inline)
	local f, rows = d.form, {}
	for i, step in ipairs(f.steps) do
		local kind = KINDS[step.kind + 1]
		local hint = hints[i] and hints[i] ~= "" and hints[i] or STEP_HINTS[step.kind]
		local menu = d.picker == "step:" .. i and k.menu{key = "step_menu", label = "Step " .. i .. " actions", w = 200, on_toggle = ui.intent("picker", {key = "step:" .. i}),
			k.menu_item{key = "up", label = "Move up", disabled = i == 1, on_press = ui.intent("step", {index = i, move = -1})},
			k.menu_item{key = "down", label = "Move down", disabled = i == #f.steps, on_press = ui.intent("step", {index = i, move = 1})},
			k.menu_item{key = "remove", label = "Remove step", intent = "danger", on_press = ui.intent("step", {index = i, move = 0})}} or false
		rows[#rows + 1] = ui.column{key = "step:" .. i, w = "grow", gap = 8, pad = {10, 12, 12, 12}, bg = "bg_panel", border = "border", radius = "radius.lg",
			ui.row{key = "head", gap = 8, align = "center", w = "grow",
				ui.badge{key = "number", tostring(i), fg = "text_secondary", bg = "bg_field"},
				ui.text{key = "title", kind, weight = "medium", w = 76},
				field("step_name", step.name, "Name (optional)", i, "name"),
				k.icon_button{key = "options", label = "Step " .. i .. " actions", icon = "more", selected = menu and true or nil, on_press = ui.intent("picker", {key = "step:" .. i})},
				menu},
			ui.text{key = "hint", hint, fg = "text_secondary", size = "caption", wrap = true},
			field(i == 1 and step.kind == 1 and "prompt" or "text", step.text, step.kind == 0 and "Command without code fences" or "What should pi do?", i, "text",
				inline and 336 or 148, kind)}
	end
	local add = {}
	if d.picker == "add" then
		for i, name in ipairs(KINDS) do
			add[i] = k.menu_item{key = "add:" .. name:lower(), label = name, desc = STEP_ABOUT[i - 1], disabled = #f.steps >= 12, on_press = ui.intent("step", {kind = i - 1})}
		end
	end
	rows[#rows + 1] = ui.row{key = "add", gap = 8, align = "center",
		k.button{key = "add_step", label = "Add step", icon = "plus", intent = "quiet", dense = true, disabled = #f.steps >= 12, on_press = ui.intent("picker", {key = "add"})},
		#add > 0 and k.menu{key = "add_menu", label = "Add step", w = 260, on_toggle = ui.intent("picker", {key = "add"}), table.unpack(add)} or false}
	return ui.column{key = "steps", gap = 8, w = "grow", table.unpack(rows)}
end
local function enabled(f)
	return ui.toggle{key = "enabled", label = "Enabled", clip = true, w = 44, on = not f.disabled, on_toggle = ui.intent("enabled")}
end
local function advanced(p, d)
	local f, rows = d.form, {}
	for _, x in ipairs(ADVANCED) do
		rows[#rows + 1] = row("limit:" .. x[1], x[2], field(x[1], f[x[1]], x[3] ~= "" and x[3] or "Default", nil, nil, nil, x[2]), nil, 200)
	end
	rows[#rows + 1] = row("isolate", "Worktree", segmented("worktree", "Worktree", f.worktree or "", {{"Default", ""}, {"On", "true"}, {"Off", "false"}}), "Run in a fresh worktree", "fit")
	rows[#rows + 1] = row("handoff", "Handoff model", model(p, d, "handoff_model"))
	return k.group{key = "limits", label = "Advanced", table.unpack(rows)}
end

-- The whole form, one column of groups: name, steps, schedule, workspace and run settings.
local function form_body(p, d, info, choices, inline)
	local f = d.form
	local every = d.every_n or f.schedule:match("^every (%d+)h$")
	local m, h, days = f.schedule:match("^(%d+) (%d+) %* %* (.+)$")
	local at = d.at or h and (days == "*" or days == "1-5") and string.format("%02d:%02d", tonumber(h), tonumber(m))
	local expression = not every and not at and f.schedule ~= "manual" and f.schedule ~= "0 * * * *"
	local custom = d.custom == true or (d.custom == nil and expression)
	-- The preset the schedule is a form of. A half-typed count or time ("every xh", "Invalid time")
	-- selects none, so each preset can be pressed again to restore a valid schedule.
	local preset = f.schedule
	if every and f.schedule:match("^every %d+h$") then preset = "every 2h"
	elseif at and h and (days == "*" or days == "1-5") then preset = days == "1-5" and "0 7 * * 1-5" or "0 7 * * *" end
	local current = p.items[d.job] or {}
	local owner = ({none = "Standalone", atlas = "Atlas", chats = "Chats"})[f.for_project]
	local selected = d.owner or (not d.changed_owner and p.owners[d.job])
	if not owner then
		for _, w in ipairs(p.workspaces) do
			if w.id == selected then owner = w.label; break end
		end
		if not owner and not d.changed_owner and (current.owner or "") ~= "" then owner = current.owner end
	end
	local advanced_open = inline and d.inline_advanced or not inline and d.advanced
	return ui.column{key = "fields", w = "grow", max_w = not inline and 760 or nil, gap = 24,
		k.field{key = "name", label = "Name", value = f.name, placeholder = "Give this job a name", on_change = ui.intent("field", {key = "name"})},
		ui.column{key = "definition", w = "grow", gap = 8,
			ui.text{key = "instructions", d.readonly and "Steps · prompt preview" or "Steps", size = "title", weight = "medium", pad = {0, 2}},
			steps(d, info.hints or {}, inline)},
		k.group{key = "when", label = "Schedule",
			footer = info.schedule == f.schedule and info.line and ui.text{key = "next", info.line, fg = info.valid and "text_secondary" or nil, tone = not info.valid and "error" or nil, wrap = true, pad = {0, 2}} or nil,
			row("repeat", "Repeat", segmented("schedule", "Repeat", preset, PRESETS), nil, "fit"),
			every and row("count", "Every", ui.row{key = "hours", gap = 8, align = "center", w = 140, field("every_n", every, "N"), ui.text{key = "unit", "hours", fg = "text_secondary"}}, nil, 140) or false,
			at and row("time", "Time", field("at", at, "HH:MM"), "Local time, 24-hour", 96) or false,
			ui.column{key = "custom_row", w = "grow", gap = 8, pad = custom and {0, 0, 12, 0} or nil,
				row("expression", "Custom schedule", k.button{key = "custom", label = custom and "Hide" or "Edit", intent = "quiet", dense = true,
					on_press = ui.intent("custom", {open = not custom})}, not custom and expression and f.schedule or "An interval, a date or cron", "fit"),
				custom and ui.column{key = "custom_field", w = "grow", pad = {0, 14},
					k.field{key = "schedule", label = "Interval, date or cron", value = f.schedule, help = "For example, every 30m or 15 8 * * *", on_change = ui.intent("field", {key = "schedule"})}} or false},
			d.job and row("enabled_row", "Enabled", enabled(f), not f.disabled and "Runs on its schedule" or "Runs only when you choose Run now", "fit") or false},
		k.group{key = "where", label = "Workspace",
			ui.column{key = "select:owner", w = "grow", gap = 0,
				row("owner_row", "Belongs to", trigger("Belongs to", owner or "Choose a project", d.picker == "owner", ui.intent("picker", {key = "owner"})), "Where it runs and its reports stay"),
				d.picker == "owner" and ui.column{key = "choices_box", w = "grow", pad = {0, 14, 12, 14}, choices} or false},
			row("folder_row", "Runs in", field("folder", f.folder, d.readonly and "On " .. p.host or "Use the owner's folder"), "A folder on " .. p.host)},
		k.group{key = "run", label = "Run settings",
			footer = ui.text{key = "harness", "Runs pi · Limits: Settings › Job defaults", fg = "text_secondary", size = "caption", wrap = true, pad = {0, 2}},
			row("model_row", "Model", model(p, d, "model")),
			row("access_row", "Access", segmented("access", "Access", f.access, ACCESS), "What pi may change", "fit"),
			row("notify_row", "Notify", segmented("notify", "Notify", f.notify, NOTIFY), "When a run tells you", "fit"),
			row("advanced_row", "Advanced", k.button{key = "advanced", label = advanced_open and "Hide" or "Show", intent = "quiet", dense = true,
				on_press = ui.intent(inline and "inline_advanced" or "advanced")}, "Limits, active hours, worktree and handoff", "fit")},
		advanced_open and advanced(p, d) or false}
end

local function run_history(p, d)
	local rows = {}
	local data = history.data or {}
	if data.job == d.job then
		for i, run in ipairs(data.runs or {}) do
			local m = run.meta or {}
			rows[#rows + 1] = ui.column{key = "run:" .. i, gap = 4, pad = {10, 14}, w = "grow",
				ui.text{key = "status", (run.run or "") .. " · " .. (m.status or "") .. " · " .. (m.turns or 0) .. " turns · $" .. (m.cost or 0), tabular = true, wrap = true},
				(m.headline or "") ~= "" and ui.text{key = "headline", m.headline, wrap = true, fg = "text_secondary"} or false}
		end
	end
	if #rows == 0 then
		for i, line in ipairs((p.items[d.job] or {}).history or {}) do rows[#rows + 1] = ui.text{key = "run:" .. i, line, wrap = true, pad = {10, 14}} end
	end
	return ui.column{key = "runs", gap = 12, w = "grow", max_w = 760,
		ui.row{key = "head", gap = 8, align = "center", w = "grow",
			ui.text{key = "title", "Run history", size = "title", weight = "medium", w = "grow"},
			k.button{key = "refresh", label = "Refresh", dense = true, intent = "quiet", on_press = deck.act("job_runs", {job = d.job, limit = 30})}},
		#rows == 0 and ui.text{key = "none", history.error or "No runs yet", fg = "text_secondary"} or k.group{key = "list", table.unpack(rows)}}
end

-- A browser cannot submit a whole note with job_create. Keep all the fields in
-- sight, but never pretend the redacted list preview is an editable definition.
local SIMPLE = {folder = true, schedule = true, prompt = true, at = true, every_n = true, filter = true, owners = true, presets = true, ["select:owner"] = true}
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
				elseif r.command == "job_form_close" then
					reply = r
					-- Closed, the draft with it; but a form in All jobs keeps its changes (and a save in
					-- flight) when the list picks another job.
					if incoming and not (status.left_tab == "all_jobs" and (incoming.dirty or incoming.saving)) then incoming = nil end
				elseif r.command == "job_form_preview" then preview = r
				elseif r.command == "job_form_validate" then validation = r end
			end
		end
		-- The jobs and the models only for a draft: the desk places this component for its guard
		-- too, which reads neither (a view read is a subscription). A browser's read-only view
		-- starts from the list.
		local owners, items, models = {}, {}, {}
		if web or incoming then
			for _, j in ipairs((v.jobs or {}).items or {}) do owners[j.id], items[j.id] = j.owner_project, j end
			models = ((v.settings or {}).choices or {}).models or {}
		end
		-- All jobs' selected job, as its details pane shows it (the window reads that job's note)
		local selected = type(w.job_detail) == "table" and w.job_detail.job or nil
		return {workspaces = k.local_projects(v), owners = owners, web = web, items = items, narrow = (v.client.width_class or "wide") ~= "wide", selected = selected,
			host = status.host_name or "Deckhand host", request = request, loaded = loaded, history = history, seq = last_seq,
			models = models, reply = reply, preview = preview, validation = validation}
	end,
	render = function(p, st, ctx)
		if ctx.placement == "guard" then
			-- A draft with unsaved changes, on screen or not (All jobs left, another job picked): its
			-- hidden mark holds quit, a new form and another job's form off it (job_sheet_modal).
			if web or not (incoming and incoming.dirty) then return ui.row{key = "none", hidden = true} end
			return ui.row{key = "draft", ui.dialog{key = "unsaved", hidden = true, modal = false, dismiss = false, label = incoming.job and "Edit job" or "New job", desc = "Unsaved changes"}}
		end
		if ctx.placement == "new_button" then
			-- A new form would replace a draft with unsaved changes: save or discard it first.
			return ui.row{key = "launch", k.button{key = "new", icon = "plus", label = "New job", intent = "primary", dense = true,
				disabled = incoming ~= nil and incoming.dirty == true or nil, on_press = {kind = "native", action = "job_form_new", args = {}}}}
		end
		local inline = ctx.placement == "inline" and not p.web
		local project = (ctx.placement or ""):match("^for:(%d+):%d+$")
		local view = p.web and (ctx.placement or ""):match("^view:(.+):%d+$")
		local place = (project or view) and ctx.placement or nil
		if ctx.profile == "compact" then return ui.text{key = "desktop", "Edit jobs at your Mac · " .. p.host, fg = "text_secondary"} end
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
		-- All jobs' form: picking another job closes it from outside, never with unsaved changes or a
		-- save in flight. A draft of another job than the list's waits on its own job (out of sight,
		-- its changes still held): the list and the form never name different jobs, except while
		-- a save is in flight or after it failed (its reason and the edits stay in sight).
		local held = inline and (d and (d.dirty or d.saving))
		local away = inline and d and d.job and p.selected and p.selected ~= d.job and not d.saving and not d.failed
		if not d or away or (p.reply.seq > d.seq and p.reply.ok and not (held and p.reply.command == "job_form_close")) then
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
		local current = p.items[d.job] or {}
		local body = ui.scroll{key = "body", w = "grow", grow = 1, gap = 16, pad = {16, 4, 24, 4}, align = "center",
			note and note.ok and ui.column{key = "preview", w = "grow", max_w = 760, pad = 14, bg = "bg_panel", border = "border", radius = "radius.lg",
				ui.markdown{key = "note", src = note.data.note}} or false,
			form_body(p, d, info, choices, inline)}
		if p.web then read_only(body, not d.job) end
		if raw then body = ui.field{key = "source", value = raw, code = true, wrap = true, w = "grow", grow = 1, bg = "bg_field", border = "line_strong", on_change = ui.intent("note")} end
		if d.history then body = ui.scroll{key = "history_body", grow = 1, pad = {16, 4}, align = "center", run_history(p, d)} end
		local tools = (not p.web or d.job) and k.toolbar{key = "head", label = "Job definition", gap = 4,
			d.job and k.button{key = "history", label = d.history and "Back to form" or "Run history", intent = "quiet", dense = true, on_press = ui.intent("history")} or false,
			not p.web and not d.history and k.button{key = "edit_note", label = raw and "Back to form" or "Edit as note", intent = "quiet", dense = true,
				on_press = raw and ui.intent("parse") or ui.intent("save", {preview = true, as_note = true})} or false,
			not p.web and not raw and not d.history and k.button{key = "preview_note", label = note and "Hide preview" or "Preview note", intent = "quiet", dense = true,
				on_press = ui.intent("save", {preview = true})} or false} or false
		local error_line = err and err ~= "" and ui.text{key = "error", err, tone = "error", pad = {4, 4}, wrap = true} or false
		local state = d.saving and "Saving…" or d.dirty and "Unsaved changes" or d.job and "No changes" or "Draft"
		-- The footer stays put under the scrolling body: the quiet note actions left, Cancel and the primary right.
		local footer = d.confirm and k.toolbar{key = "confirm", label = "Discard changes", w = "grow", pad = {10, 0},
					ui.text{key = "ask", "Discard unsaved changes?", weight = "medium", w = "grow"},
					k.button{key = "keep", label = "Keep editing", on_press = ui.intent("keep")},
					k.button{key = "discard", label = "Discard", intent = "danger", on_press = ui.intent("leave", {action = d.confirm})}} or
				k.toolbar{key = "actions", label = "Job form actions", w = "grow", pad = {10, 0}, gap = 6,
					ui.text{key = "state", state, fg = "text_secondary"},
					d.job and not inline and k.button{key = "open_editor", label = p.web and "Open note" or "Open in Editor", intent = "quiet", dense = true, on_press = ui.intent("leave", {action = "editor"})} or false,
					d.job and not p.web and k.button{key = "reload", label = "Reload", intent = "quiet", dense = true, on_press = ui.intent("leave", {action = "reload"})} or false,
					ui.spacer{key = "space", grow = 1}, k.button{key = "cancel", label = "Cancel", on_press = close},
					k.button{key = "create", label = d.job and "Save" or "Create", save_key = true, intent = "primary", disabled = not ready or d.saving ~= nil,
						on_press = ready and ui.intent("save", {web = p.web, save_serial = math.max(st.sent or 0, p.seq) + 1, web_result = p.web and "job_create" or nil}) or nil}}
		local status = (current.running or current.paused) and ui.row{key = "state", gap = 8, wrap = true,
			current.running and k.status{key = "running", state = "working", label = "Running"} or false,
			current.paused and k.status{key = "paused", state = "idle", icon = "pause", label = "Paused"} or false} or false
		if inline then
			-- In place of the job's details (jobs.lua; replace_parent, not modal: drawn in the details
			-- region's place, the job list, the Bridge and the menus live beside it): the same centred
			-- column, at most 800 wide, the same insets, Save and Cancel at the top. The window still
			-- holds quit while it has unsaved changes (job_sheet_modal).
			footer.max_w, footer.w, footer.pad = 800, "grow", {0, 0}
			body.max_w = 800
			return ui.column{key = "editor", grow = 1,
				ui.dialog{key = "form", label = title, desc = d.dirty and "Unsaved changes" or nil, replace_parent = true, modal = false, dismiss = false,
					w = "grow", h = "grow", align = "center", gap = 12, pad = p.narrow and {12, 16, 0, 16} or {20, 32, 0, 32}, on_toggle = close,
					ui.row{key = "header", gap = 12, align = "center", min_h = 36, wrap = true, w = "grow", max_w = 800,
						ui.column{key = "title_box", gap = 2, grow = 1, min_w = 200,
							ui.text{key = "title", current.name or title, role = "heading", size = "heading", weight = "semibold", wrap = true},
							ui.text{key = "editing", d.job and "Editing the job note" or "A new job note", fg = "text_secondary"}},
						status, tools},
					footer, ui.separator{key = "top", max_w = 800}, error_line and ui.row{key = "error_row", w = "grow", max_w = 800, error_line} or false, body}}
		end
		return ui.column{key = "launcher", new,
			k.dialog{key = "form", pad = {16, 20}, gap = 8, dismiss = false, label = title,
				header = k.dialog_header{label = title, close = close, trailing = ui.row{key = "tools", gap = 8, align = "center", status, tools}},
				desc = d.dirty and "Unsaved changes" or nil, modal = true, w = 800, h = "grow", max_h = 760, on_toggle = close,
				ui.separator{key = "top"}, body,
				p.web and ui.text{key = "at_mac", (d.job and "Read-only preview. Save the complete job" or "Create a single-prompt job here. Set model, steps and limits") .. " at your Mac · " .. p.host, fg = "text_secondary", wrap = true, pad = {4, 4}} or false,
				error_line, ui.separator{key = "bottom"}, footer}}
	end,
	intents = {
		new = function(st)
			incoming = {form = blank(), seq = last_seq} -- the one draft (its guard and lists read it)
			st.request, st.loaded, st.draft = request, loaded, incoming
		end,
		validate = function(st)
			local d = st.draft
			if d and d.dirty and not d.saving and not web then native("job_form_validate", payload(d)) end
		end,
		save_result = function(st, r)
			local d = st.draft
			if not d or d.saving ~= r.save_serial or r.command ~= (web and "job_create" or "job_form_save") then return end
			if not r.ok then d.saving, d.error, d.failed = nil, r.error, true; return end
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
