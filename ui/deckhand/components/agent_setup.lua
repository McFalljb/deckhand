-- The placement selects the scope. Assignment is a workspace choice, not the
-- running tab's (harness-specific) resolution, nor a file's portable limit.
local k = ui.kit
local KINDS = {"skills", "subagents", "prompts", "extensions", "mods", "mcp"}
local LABEL = {all = "All", skills = "Skills", subagents = "Crew", prompts = "Prompts", extensions = "Extensions", mods = "Mods", mcp = "MCP servers"}
local ICON = {skills = "file_agent", subagents = "chat", prompts = "file_doc", extensions = "file_package", mods = "sliders", mcp = "deck"}
local HARNESS = {pi = "pi", claude = "Claude Code", codex = "Codex", agy = "Antigravity", copilot = "Copilot"}
local STATUS = {confirmed_loaded = "Loaded", pending_reload = "Reload to use", restart_required = "Restart to use",
	externally_managed = "Managed by the harness", unavailable = "Unavailable", configured = "Not running here", unknown = "Not checked"}
local SOURCE = {global = "Library default", workspace = "Set for this project", template = "From setup", lock = "Protected in library",
	restricted = "Not allowed here", external = "Managed by the harness", missing = "Missing", unsupported = "Not supported by this harness"}
local PAGE = 40

local function N(ctor, props, ...)
	for i = 1, select("#", ...) do
		local c = select(i, ...)
		if c then props[#props + 1] = c end
	end
	return ctor(props)
end

local function chip(key, label, active, action, disabled)
	return k.button{key = key, label = label, selected = active, intent = "quiet", dense = true, disabled = disabled, on_press = action}
end

local function text(key, value, inline)
	return ui.text{key = key, value, tone = "secondary", wrap = not inline}
end

local function path_line(key, value)
	return ui.text{key = key, value, tone = "secondary", w = "100%", elide = "middle", desc = value}
end

local function search(key, label, value)
	return ui.row{key = "search:" .. key, gap = 6, min_h = 32, w = "grow", min_w = 135, pad = {0, 8}, align = "center", bg = "bg_field", border = "border", radius = "radius.md",
		ui.icon{key = "icon", name = "search", fg = "text_secondary"},
		ui.field{key = key, label = label, value = value or "", placeholder = label, bg = "bg_field", border = "bg_field", w = "grow", on_change = ui.intent("search", {key = key})}}
end

local function source(p, r)
	if r.source == "template" then
		local id = (r.origin or ""):gsub("^template:", "")
		return "From setup " .. (p.templates[id] or id)
	end
	if r.source == "restricted" then return "Not allowed here: " .. ((r.reason or "") ~= "" and r.reason or "limited in file") end
	if r.source == "unsupported" then return (HARNESS[(p.project or {}).harness] or "This harness") .. " can’t use this tool" end
	return SOURCE[r.source] or "Not checked"
end

local function targets(t, x)
	if t.kind == "mods" then return "Deckhand itself" end
	if t.kind == "mcp" or t.plugin or t.native then return HARNESS[x.harness or t.owner] or "Harness" end
	if t.kind == "extensions" then return "pi" end
	if t.kind == "prompts" then return HARNESS[t.id:match("^prompt:([^:]+):")] or HARNESS[t.owner] or "pi, Claude Code" end
	local names = {}
	for id in (x.harness or table.concat(x.harnesses or {}, ",")):gmatch("[^, ]+") do names[#names + 1] = HARNESS[id] or "Harness" end
	return #names > 0 and table.concat(names, ", ") or "All harnesses"
end

local function receives(p, t, harness)
	local host = targets(t, p.defs[t.id] or {})
	if host == "All harnesses" then return not p.allowed[harness] or p.allowed[harness][t.kind] end
	return HARNESS[harness] and host:find(HARNESS[harness], 1, true)
end

local function default(t)
	if t.assign then return t.assign.all end
	return t.global and t.global.on or false
end

local function summary(p, t)
	local x, a = p.defs[t.id] or {}, t.assign
	if t.kind == "mods" then return "Deckhand itself" end
	local harness = targets(t, x)
	if t.found_by_harness then return (t["local"] and p.owner[t.id] or "Library") .. " · Found by " .. harness .. " itself" end
	if t.kind == "mcp" or t.plugin or t.native then
		return "Managed by " .. harness .. ((x.account or "") ~= "" and " · " .. x.account or "")
	end
	local where = default(t) and "All projects" or "Off by default"
	if t.archived then where = "Archived"
	elseif t["local"] then where = (p.owner[t.id] or "This project") .. " only"
	elseif x.scope_invalid then where = "Limit unreadable"
	elseif a and a.on == 0 then where = t.global.source == "restricted" and "Limited in file" or "No projects"
	elseif a and a.on < a.of then where = a.all and "All projects but " .. (a.of - a.on) or a.on .. " of " .. a.of .. " projects"
	elseif a and a.of > 0 then where = "All projects" end
	if not t.archived and (not t["local"]) and #(x.projects or {}) > 0 then
		local names = {}
		for _, path in ipairs(x.projects) do names[#names + 1] = p.labels[path] or path:match("[^/]+$") or "Project" end
		where = table.concat(names, ", ") .. (a and a.on == 0 and " · Off" or "")
	elseif a and a.on == 1 and not a.all then
		for _, row in ipairs(a.projects or {}) do if row.on then where = row.label; break end end
	end
	return where .. " · " .. harness
end

local function switchable(t)
	return t.global and t.kind ~= "mcp" and t.kind ~= "mods" and not t.found_by_harness and not t.plugin and not t.native and not t.archived
end

-- Index the core's assignment once, retaining the project registry (including
-- Dry Docks) for Compare and for hosts without saved workspace choices.
local function projects(p)
	local rows, seen, columns = {}, {}, {}
	for j, w in ipairs(p.compare.workspaces or {}) do if w.project > 0 then columns[w.project] = j end end
	local function add(id, label, dock, machine, path, column)
		if id > 0 and seen[id] then return end
		local row = {id = id, label = label, dock = dock, machine = machine or 0, path = path, column = column or columns[id]}
		rows[#rows + 1] = row
		if id > 0 then seen[id] = row end
	end
	for _, d in ipairs(p.docks) do add(d.project or 0, d.name, true, 0, d.root) end
	for _, x in ipairs(p.registry) do if x.group ~= "chats" and not x.missing then
		add(x.id, x.label or x.name, false, x.machine, x.cwd or (p.project and p.project.id == x.id and p.project.workspace))
	end end
	if p.project then add(p.project.id, p.project.label, false, 0, p.project.workspace) end
	for j, w in ipairs(p.compare.workspaces or {}) do add(w.project or 0, w.label, false, 0, w.key, j) end
	return rows
end

local function assignment(p, t, w)
	local row = (p.assignment[t.id] or {})[w.id]
	if row then return row end
	-- Older snapshots can omit an unconfigured project. Never borrow another
	-- project's current session, and never make a remote or missing row editable.
	local here = p.project and p.project.id == w.id and t.here
	local r = here or ((p.matrix[t.id] or {}).cells or {})[w.column] or t.global or {}
	local why = ""
	if (w.machine or 0) ~= 0 or w.id == 0 then why = "Open on its Mac"
	elseif t.locked then why = SOURCE.lock
	elseif r.source == "missing" or r.source == "restricted" or r.source == "external" then why = source(p, r) end
	return {ws = w.id, label = w.label, on = r.on, set = r.workspace or (r.source == "workspace" and (r.on and "on" or "off") or "inherit"), why = why}
end

local function reason(t, row)
	if t.locked then return SOURCE.lock end
	if (row.why or "") ~= "" then return row.why:match("^Not allowed here:") and row.why or "Not allowed here: " .. row.why end
end

local function batch(changes)
	return deck.act("catalog_set_activations", {changes = changes})
end

local function change(ws, id, mode) return ws .. "/" .. id .. "=" .. mode end

-- Inherit on a setup-owned entry restores the setup, not the library.
local function project_change(p, t, ws, on)
	local setup = (p.setup[ws] or {})[t.id] or p.project and ws == p.project.id and (t.here or {}).source == "template"
	return change(ws, t.id, not setup and on == default(t) and "inherit" or on and "on" or "off")
end

local function page(st, count, tools)
	local prefix = tools and "tools" or "projects"
	local pages = math.ceil(count / PAGE)
	local n = math.max(1, math.min((tools and st.tool_page or not tools and st.page) or 1, pages))
	local function turn(key, label, to)
		return k.button{key = prefix .. "-" .. key, label = label, dense = true, disabled = to < 1 or to > pages or n == to, on_press = ui.intent("page", {page = to, tools = tools})}
	end
	return (n - 1) * PAGE + 1, pages > 1 and k.toolbar{key = prefix .. "-pages", label = prefix,
		text("page", n .. " / " .. pages .. " · " .. prefix, true), turn("first", "First", 1), turn("previous", "Previous", n - 1), turn("next", "Next", n + 1), turn("last", "Last", pages)}
end

local function checklist(p, st, t)
	if p.awaiting then return text("loading", "Loading projects…") end
	local a, edit = t.assign or {}, p.manage
	local hits, rows, changes = {}, {}, {}
	local query = (st.project_search or ""):lower()
	local picks = st.pending == t.id and st.picks or {}
	local function add(row)
		if picks[row.ws] ~= nil and picks[row.ws] ~= row.on and not reason(t, row) then
			changes[#changes + 1] = project_change(p, t, row.ws, picks[row.ws])
		end
		if (not st.ws or row.ws == st.ws) and row.label:lower():find(query, 1, true) then hits[#hits + 1] = row end
	end
	if a.projects then for _, row in ipairs(a.projects) do add(row) end
	else for _, w in ipairs(p.spaces) do if w.id > 0 and w.machine == 0 then add(assignment(p, t, w)) end end end
	local first, paging = page(st, #hits)
	for i = first, math.min(first + PAGE - 1, #hits) do
		local row = hits[i]
		local blocked, on = reason(t, row), row.on
		if picks[row.ws] ~= nil and not blocked then on = picks[row.ws] end
		local label = blocked or (on and "On" or "Off for this project")
		rows[#rows + 1] = ui.button{key = "ws:" .. row.ws, label = row.label .. " · " .. label, hide_label = true, disabled = not edit or blocked ~= nil,
			min_h = p.compact and 44 or 32, pad = 4, gap = 8, w = "grow", align = "center",
			on_press = edit and not blocked and ui.intent("check", {id = t.id, ws = row.ws, on = not on}) or nil,
			ui.text{key = "check", blocked and "—" or on and "✓" or "", w = 18, h = 18, justify = "center", radius = "radius.sm", border = "line_strong", bg = on and "hi" or "bg_field", fg = "text_on_accent"},
			ui.column{key = "name", w = "grow", gap = 2,
				ui.text{key = "label", row.label, wrap = true}, blocked and text("why", blocked) or false},
			not blocked and text("state", label, true) or false}
	end
	local on = default(t)
	local extension = t.id:match("^extension:")
	if extension and p.exts[t.name] ~= nil then on = p.exts[t.name] end
	local restricted = t.global.source == "restricted"
	local function preset(key, label, value)
		return chip(key, label, on == value, on ~= value and ui.intent("confirm", {id = t.id, current = on}) or nil, not edit or restricted)
	end
	local confirm = edit and st.confirm == t.id and st.current == on
	return N(ui.column, {key = "projects", gap = 6},
		ui.text{key = "label", "Projects", weight = "medium"},
		extension and ui.toggle{key = "default", label = "On for new pi tabs", on = on, disabled = not edit, on_toggle = edit and deck.act("set_pi_extension", {name = t.name, on = not on}) or nil}
			or not t["local"] and k.toolbar{key = "defaults", label = "Library default", preset("all-projects", "All projects", true), preset("chosen-projects", "Only the projects I choose", false)},
		restricted and text("restricted", source(p, t.global)),
		confirm and k.dialog{key = "global-confirm", label = "Change library default?", w = p.compact and "grow" or 450, on_toggle = ui.intent("confirm"),
			text("impact", on and "Projects following the default will turn this tool off. New projects will start with it off." or "Projects you turned on will follow the default. New projects will start with this tool on."),
			k.toolbar{key = "actions", label = "Change default", justify = "end", k.button{key = "cancel", label = "Cancel", on_press = ui.intent("confirm")},
				k.button{key = "apply", label = on and "Only chosen projects" or "All projects", intent = "primary", on_press = ui.intent("apply", {changes = {change(0, t.id, on and "off" or "on")}})}}},
		k.toolbar{key = "find", label = "Search projects", search("project_search", "Search projects…", st.project_search),
			st.ws and k.button{key = "unpin", label = "Show all", on_press = ui.intent("unpin")} or a.of and text("count", a.on .. " of " .. a.of .. " on", true) or false},
		paging,
		#rows == 0 and text("empty", "No matching projects") or ui.scroll{key = "choices", max_h = p.compact and 310 or 158, gap = 2, table.unpack(rows)},
		#changes > 0 and k.toolbar{key = "save", label = "Save projects", justify = "end", k.button{key = "cancel", label = "Cancel", on_press = ui.intent("cancel")},
			k.button{key = "save-projects", label = "Save projects", disabled = not edit, intent = "primary", on_press = ui.intent("apply", {changes = changes})}})
end

local function harnesses(p, t, x)
	local labels, chosen, controls = {}, {}, {}
	local skill = t.kind == "skills"
	if not skill and t.kind ~= "subagents" then return nil end
	for id in (x.harness or table.concat(x.harnesses or {}, ",")):gmatch("[^, ]+") do chosen[id], labels[#labels + 1] = true, id end
	local function button(id, label)
		local list = {}
		if id ~= "" then
			for _, h in ipairs(labels) do if id ~= h then list[#list + 1] = h end end
			if not chosen[id] then list[#list + 1] = id end
		end
		local active = (id == "" and #labels == 0) or chosen[id] == true
		local disabled = not p.manage or x.scope_invalid or (x.path or "") == "" or active and #list == 0
		local action
		if not disabled then
			action = skill and deck.act("skill_set_scope", {name = x.name, expected_version = x.version, harnesses = table.concat(list, ",")}) or
				deck.act("subagent_profile_set", {role = (x.role or "") ~= "" and x.role or x.id, scope = x.scope, project_cwd = x.project_cwd,
					expected_path = x.path, expected_hash = x.hash, harnesses = #list > 0 and list or {""}})
		end
		controls[#controls + 1] = chip("target-harness:" .. id, label, active, action, disabled)
	end
	button("", "All")
	for _, id in ipairs({"pi", "claude", "codex", "agy", "copilot"}) do button(id, HARNESS[id]) end
	return ui.column{key = "harnesses", gap = 4,
		ui.text{key = "label", "Harnesses", weight = "medium"},
		k.toolbar{key = "chips", label = "Harnesses", table.unpack(controls)}}
end

local function trace(p, t)
	local function steps(key, name, r)
		if not r then return false end
		local rows = {}
		for i, step in ipairs(r.steps or {}) do
			local title = SOURCE[step.step] or ({definition = "Saved in", target = "Harness", restriction = "Limit"})[step.step] or step.step
			local outcome = SOURCE[step.outcome] or ({inherit = "Use library default", on = "On", off = "Off"})[step.outcome] or step.outcome
			rows[i] = text("step:" .. i, title .. " · " .. outcome)
		end
		return ui.column{key = key, gap = 4,
			ui.text{key = "title", name .. ": " .. (r.on and "On" or "Off") .. " · " .. source(p, r), weight = "medium", wrap = true}, table.unpack(rows)}
	end
	local cells = {}
	for j, w in ipairs(p.compare.workspaces or {}) do
		local r = ((p.matrix[t.id] or {}).cells or {})[j]
		if r then cells[#cells + 1] = text("in:" .. j, w.label .. " · " .. (r.on and "On" or "Off") .. " · " .. source(p, r)) end
	end
	return k.card{key = "trace", steps("global", "Library", t.global), steps("here", (p.project or {}).label or "This project", t.here), table.unpack(cells)}
end

local function bundled(t, path)
	return t.bundled or t.kind == "prompts" and t.owner == "deckhand" or (path or ""):match("/Deckhand[^/]*%.app/Contents/") ~= nil
end

local function detail(p, st, t)
	local x = p.defs[t.id] or {}
	local edit = p.manage
	local path = edit and (x.path or t.origin) or ""
	local file = path and path:sub(1, 1) == "/"
	local skill, crew = t.kind == "skills", t.kind == "subagents"
	local external = t.kind == "mcp" or t.plugin
	local is_mod = t.kind == "mods"
	local normal = not t.native and not t.archived
	local readonly = bundled(t, path)
	local prompt = t.kind == "prompts"
	local copy = p.copy and st.submitted.copy == t.id and p.copy
	local editable = normal and (skill or crew or prompt)
	local more = st.more == t.id and edit
	local key = p.slot[t.id]
	local mod = p.mods[t.id]
	-- a version waits (mod_list's hash is not the approved one's) or none was approved: reviewed in
	-- the Mods page's details, never turned on here; Turn on runs the approved version
	local review = mod and ((mod.approved_hash or "") == "" or (mod.hash or "") ~= mod.approved_hash)
	local held = mod and not review and (mod.status == "disabled" or mod.status == "disabled_blame")
	local scope = t["local"] and (p.owner[t.id] or "This project") or "Library"
	local function assignment_panel()
		local projects = table.concat(x.projects or {}, ", ")
		return N(ui.column, {key = "assignment", gap = 10},
			checklist(p, st, t), harnesses(p, t, x),
			text("sharing-harnesses", "Works with: " .. targets(t, x)),
			p.note[t.kind] and receives(p, t, "agy") and text("capability", p.note[t.kind]),
			(skill or crew) and edit and not readonly and path_line("sharing-projects", "Limit: " .. (x.scope_invalid and "Unreadable" or projects ~= "" and projects or "None") .. " · Edit › Limit"),
			(skill or crew) and edit and not readonly and (projects ~= "" or x.scope_invalid) and file and k.button{key = "limit", label = "Edit limit", on_press = ui.intent("source", {path = path, kind = t.kind, limit = true})})
	end
	local function action()
		if not edit or not file then return nil end
		if external or readonly and not prompt then return ui.intent("file", {path = path}) end
		return ui.intent("source", {path = path, kind = t.kind, view = readonly and t.id or nil, seq = p.reply.seq or 0})
	end
	local state = t.archived and "Archived" or t.native and "Found in harness files" or x.builtin and "Built-in" or skill and x.trusted == false and "Needs review"
	local switch = switchable(t)
	return N(ui.scroll, {key = "detail", grow = 1, gap = 10, pad = p.compact and 4 or 14, bg = "bg_panel"},
		k.toolbar{key = "head", label = "Tool details", text("kind", LABEL[t.kind]:upper(), true), state and ui.badge{key = "state", state, tone = "secondary"} or false},
		-- Constrain each unbroken slug and path to its column before elision.
		prompt and ui.column{key = "prompt-heading", w = "grow", clip = true,
			ui.text{key = "name", t.name, role = "heading", weight = "semibold", w = "100%", elide = "end"}} or
			ui.text{key = "name", t.name, role = "heading", weight = "semibold", wrap = true},
		readonly and text("bundled", "Bundled with Deckhand · read-only"),
		readonly and prompt and text("replaces", "Your copy replaces the bundled one"),
		(x.description or "") ~= "" and edit and text("description", x.description),
		x.pi_native_wins and edit and text("shadow", "pi uses its own copy with this name"),
		external and text("external", summary(p, t) .. " · Read-only"),
		external and (t.origin or "") == "" and text("unknown-file", "Settings file not known for this account"),
		t.found_by_harness and text("found", "Found by " .. targets(t, x) .. " itself · can’t be turned off per project here"),
		is_mod and text("external", "Applies to Deckhand itself"),
		is_mod and mod and #(mod.pending_caps or {}) > 0 and text("permissions", "Requests: " .. table.concat(mod.pending_caps, ", ")),
		is_mod and k.toolbar{key = "mod", label = "Manage mod",
			review and k.button{key = "mod-review", label = "Review…", on_press = ui.intent("mod_review", {id = mod.id})} or
			k.button{key = "mod-toggle", label = held and "Turn on" or "Turn off", disabled = not edit or not mod,
				on_press = edit and mod and (held and deck.act("mod_approve", {id = mod.id, hash = mod.approved_hash}) or deck.act("mod_disable", {id = mod.id})) or nil},
			k.button{key = "edit-files", label = "Edit files", disabled = not edit, on_press = edit and deck.act("set_focus", {widget = "edit_ui"}) or nil}},
		N(k.toolbar, {key = "actions", label = "Tool actions"},
			(editable or external) and k.button{key = readonly and "view" or "edit", label = readonly and "View" or external and "Open settings file" or "Edit", disabled = not file, on_press = action()},
			readonly and prompt and k.button{key = "copy-prompt", label = "Make an editable copy", disabled = not file,
				on_press = file and ui.intent("create", {command = "prompt_create", seq = p.reply.seq or 0,
					args = {from = t.id, name = t.name, harness = t.id:match("^prompt:([^:]+):"), scope = "global"}}) or nil},
			(skill or crew) and not readonly and not t.native and k.button{key = "more", label = "More", icon = "chevron_down", disabled = not edit or not key, on_press = edit and key and ui.intent("more", {id = t.id}) or nil},
			switch and k.button{key = "trace", label = "Why is it on?", intent = "quiet", on_press = ui.intent("trace", {id = t.id})}),
		copy and (not copy.ok or (copy.doc or 0) == 0) and k.feedback{key = "copy-result", label = copy.ok and "Prompt copied" or copy.error, kind = copy.ok and "info" or "error",
			action = copy.path and k.button{key = "open-copy", label = "Open your copy", on_press = ui.intent("source", {path = copy.path, kind = "prompts"})} or nil},
		key and not readonly and (more or t.native) and ui.use(skill and "deckhand.settings_skills" or "deckhand.settings_crew", {key = key}),
		st.trace == t.id and trace(p, t),
		switch and not p.compact and ui.text{key = "where-title", "Where it applies", weight = "semibold"},
		switch and (p.compact and k.button{key = "where", label = "Where it applies", icon = "chevron_right", on_press = ui.intent("where")} or assignment_panel()),
		switch and p.compact and st.where and k.dialog{key = "where-sheet", label = "Where it applies", placement = "end", w = "grow", h = "grow", on_toggle = ui.intent("where"),
			ui.scroll{key = "contents", grow = 1, gap = 8, not edit and text("here", "At your Mac · " .. p.host) or false, assignment_panel()}},
		crew and normal and text("role", "Role: " .. ((x.role or "") ~= "" and x.role or x.id or t.name) .. ((x.mode or "") ~= "" and " · " .. x.mode or "")),
		crew and normal and text("model-info", "Model: " .. ((x.model or "") ~= "" and x.model or "Harness default") .. ((x.thinking or "") ~= "" and " · Thinking: " .. x.thinking or "")),
		crew and edit and x.lines and x.estimated_tokens and text("size", x.lines .. " lines · ~" .. x.estimated_tokens .. " tokens"),
		prompt and edit and file and ui.column{key = "location", w = "grow", clip = true,
			path_line("file", "Saved in: " .. scope .. " · " .. path:gsub("^/Users/[^/]+/", "~/"))},
		edit and not prompt and not external and not is_mod and normal and path_line("file", "Saved in: " .. scope .. (file and " · " .. path:gsub("^/Users/[^/]+/", "~/") or x.builtin and " · Built-in" or "")),
		crew and edit and not file and text("missing", "Set a main folder to edit this profile."),
		skill and normal and not readonly and ui.toggle{key = "lock", label = "Protect from agent edits", on = t.locked, disabled = not edit or not x.version,
			on_toggle = edit and x.version and deck.act("skill_write", {op = "update", name = x.name, expected_version = x.version, locked = not t.locked, unlock = t.locked == true}) or nil})
end

local function matches(p, st, t, kind, adding)
	if kind ~= "all" and t.kind ~= kind then return false end
	local f, x = st.show, p.defs[t.id] or {}
	if p.local_scope and t["local"] and (t.here or {}).source == "missing" then return false end
	local here = p.project and assignment(p, t, p.project)
	if adding then
		if not switchable(t) or t["local"] or here.on or reason(t, here) then return false end
	elseif f == "Found in harness files" then
		if not t.native and not t.found_by_harness then return false end
	elseif f == "Archived or removed" then
		if not t.archived then return false end
	elseif t.native or t.archived then return false end
	if not adding then
		if f == "Project only" and not t["local"] or f == "Library" and t["local"] then return false end
		if f == "On here" and not (here and here.on) or f == "Off here" and here and here.on then return false end
		if f == "Off by default" and default(t) then return false end
		if f == "Needs review" and x.trusted ~= false and (t.here or {}).source ~= "restricted" and (t.here or {}).runtime ~= "unavailable" then return false end
		if f == "Set differently in a project" and not p.different[t.id] then return false end
	end
	if st.harness ~= "" and t.kind ~= "mods" and not receives(p, t, st.harness) then return false end
	local query = (adding and st.add_search or not adding and st.tool_search or ""):lower()
	if query == "" then return true end
	local haystack = table.concat({t.name, t.id, t.owner or "", LABEL[t.kind], summary(p, t), p.manage and (x.path or t.origin or "") or "", p.manage and x.description or ""}, " "):lower()
	if haystack:find(query, 1, true) then return true end
	for _, row in ipairs((t.assign or {}).projects or {}) do if row.on and row.label:lower():find(query, 1, true) then return true end end
	return false
end

local function filters(p, st, kind)
	local kinds, options, hosts, counts = {}, {}, {}, {}
	for _, t in ipairs(p.items) do if not t.native and not t.archived then counts[t.kind] = (counts[t.kind] or 0) + 1 end end
	local function category(id)
		local name = LABEL[id] .. (counts[id] and " " .. counts[id] or "")
		local act = ui.intent("kind", {kind = id})
		kinds[#kinds + 1] = p.compact and k.menu_item{key = "kind:" .. id, label = name, selected = kind == id, on_press = act} or chip("kind:" .. id, name, kind == id, act)
	end
	category("all")
	for _, id in ipairs(KINDS) do category(id) end
	hosts[1] = chip("harness:all", "All", st.harness == "", ui.intent("harness", {id = ""}))
	for _, h in ipairs(p.adapters) do hosts[#hosts + 1] = chip("harness:" .. h.id, HARNESS[h.id] or h.name, st.harness == h.id, ui.intent("harness", {id = h.id})) end
	local choices = {"All", "Project only", "Library", "Set differently in a project", "Off by default", "Needs review", "Found in harness files", "Archived or removed"}
	if p.local_scope then table.insert(choices, 2, "On here"); table.insert(choices, 3, "Off here") end
	for _, f in ipairs(choices) do options[#options + 1] = k.menu_item{key = "filter:" .. f, label = f, selected = f == st.show, on_press = ui.intent("show", {name = f})} end
	local filter = (p.local_scope and "Show" or "Filter") .. (st.show ~= "All" and " · " .. st.show or "") .. (HARNESS[st.harness] and " · " .. HARNESS[st.harness] or "")
	return N(ui.column, {key = "filters", gap = 6},
		not p.compact and not p.local_scope and k.toolbar{key = "kinds", label = "Tool kind", gap = 2, table.unpack(kinds)},
		k.toolbar{key = "query", label = "Find tools", gap = 6,
			p.compact and k.button{key = "kind-menu", label = LABEL[kind], icon = "chevron_down", on_press = ui.intent("menu", {id = "kinds"})} or false,
			search("tool_search", p.compact and "Find…" or "Find by name, file or project…", st.tool_search),
			k.button{key = "show", label = filter, icon = "chevron_down", on_press = ui.intent("menu", {id = "filters"})},
			not p.local_scope and not p.compact and k.button{key = "compare", label = "Compare projects", on_press = ui.intent("compare")} or false},
		p.compact and st.menu == "kinds" and k.menu{key = "kinds", label = "Tool kind", on_toggle = ui.intent("menu"), table.unpack(kinds)},
		(p.local_scope and not p.compact or st.menu == "filters") and k.toolbar{key = "harnesses", label = "Harness", gap = 3, text("label", "Harness", true), table.unpack(hosts)},
		st.menu == "filters" and ui.scroll{key = "choices", max_h = 180, k.menu{key = "scopes", label = "Tool status", on_toggle = ui.intent("menu"), table.unpack(options)}})
end

local function add_library(p, st)
	local rows, changes, kinds = {}, {}, {}
	local kind = st.add_kind or "all"
	for _, id in ipairs({"all", "skills", "subagents", "prompts", "extensions"}) do
		kinds[#kinds + 1] = chip("add-kind:" .. id, LABEL[id], kind == id, ui.intent("add-kind", {id = id}))
	end
	for _, t in ipairs(p.items) do
		local checked = st.add[t.id] == true
		if matches(p, st, t, kind, true) then rows[#rows + 1] = k.button{key = "add:" .. t.id,
			label = (checked and "✓   " or "□   ") .. t.name .. " · " .. LABEL[t.kind], selected = checked, min_h = 44, justify = "start", on_press = ui.intent("add", {id = t.id})} end
		if checked and switchable(t) and not t["local"] then
			local r = assignment(p, t, p.project)
			if not r.on and not reason(t, r) then changes[#changes + 1] = project_change(p, t, r.ws, true) end
		end
	end
	return k.dialog{key = "add-library-sheet", label = "Add from library to " .. p.project.label, w = p.compact and "grow" or 520, on_toggle = ui.intent("adding"),
		search("add_search", "Find…", st.add_search), k.toolbar{key = "kinds", label = "Kind", table.unpack(kinds)},
		#rows == 0 and text("empty", "No matching items are off here.") or ui.column{key = "items", gap = 4, table.unpack(rows)},
		footer = k.toolbar{key = "actions", label = "Add to project", k.button{key = "cancel", label = "Cancel", on_press = ui.intent("adding")},
			k.button{key = "turn-on", label = "Turn on " .. #changes .. " in " .. p.project.label, intent = "primary", disabled = #changes == 0 or not p.manage,
				on_press = #changes > 0 and ui.intent("apply", {changes = changes}) or nil}}}
end

local function new_form(p, st)
	local kind, draft, choices, templates = st.new, st.draft, {}, {}
	local project, valid = nil, st.target == 0
	for _, w in ipairs(p.spaces) do
		if w.machine == 0 and w.id > 0 and (w.path or ""):match("^/.") then
			if st.target == w.id and st.path == w.path then project, valid = w, true end
			choices[#choices + 1] = k.menu_item{key = "target:" .. w.id, label = w.label, selected = project == w, on_press = ui.intent("target", {id = w.id, path = w.path})}
		end
	end
	local function field(key, label, multiline)
		return k.field{key = key, label = label, value = draft[key] or "", h = multiline and 108 or nil, wrap = multiline, on_change = ui.intent("input", {key = key})}
	end
	local skill, crew = kind == "skills", kind == "subagents"
	local label = skill and "skill" or crew and "profile" or "prompt"
	local name = draft[crew and "slug" or "name"] or ""
	local args, command, description = {scope = project and "project" or "global"}
	if skill then
		valid = valid and (not project or not project.path:find(",") and not project.path:match("%s$")) and (draft.description or "") ~= "" and (draft.body or "") ~= ""
		command, args = "skill_write", {op = "add", name = name, description = draft.description, body = draft.body, scope_projects = project and project.path}
	elseif crew then
		command, args.slug, args.template, args.project_cwd = "subagent_profile_create", name, draft.template or "blank", project and project.path
		for _, item in ipairs(p.starters) do
			if args.template == item.id then description = item.description end
			templates[#templates + 1] = chip("template:" .. item.id, item.title, args.template == item.id, ui.intent("input", {key = "template", value = item.id}))
		end
	else command, args.name, args.project_id, args.harness = "prompt_create", name, project and project.id, draft.harness or "pi" end
	return k.dialog{key = "new-form", label = "New " .. label, w = p.compact and "grow" or 540, on_toggle = ui.intent("new"),
		k.toolbar{key = "destination", label = "Save to", text("label", "Save to", true), chip("target:global", "Library", st.target == 0, ui.intent("target", {id = 0})),
			k.button{key = "target:project", label = project and project.label or "A project", selected = project ~= nil, icon = "chevron_down", disabled = #choices == 0, on_press = ui.intent("menu", {id = "target"})}},
		st.menu == "target" and ui.scroll{key = "choices", max_h = 180, k.menu{key = "projects", label = "Save to project", on_toggle = ui.intent("menu"), table.unpack(choices)}} or false,
		st.target ~= 0 and not project and text("stale", "Choose a destination for this " .. label .. ".") or false,
		skill and project and text("scope", "Saved in your library, used only in " .. project.label .. ".") or false,
		crew and k.toolbar{key = "templates", label = "Starter template", table.unpack(templates)} or false,
		description and text("hint", description) or false,
		kind == "prompts" and k.toolbar{key = "harness", label = "Harness", chip("pi", "pi", args.harness == "pi", ui.intent("input", {key = "harness", value = "pi"})),
			chip("claude", "Claude Code", args.harness == "claude", ui.intent("input", {key = "harness", value = "claude"}))} or false,
		field(crew and "slug" or "name", crew and "Profile slug" or skill and "Skill name" or "Prompt name"),
		skill and field("description", "Description") or false, skill and field("body", "Markdown steps and Error Recovery", true) or false,
		p.reply.command == command and p.reply.ok == false and text("error", p.reply.error or "Couldn’t create " .. label) or false,
		footer = k.toolbar{key = "actions", label = "Create " .. label, k.button{key = "cancel", label = "Cancel", on_press = ui.intent("new")},
			k.button{key = "create", label = "Create " .. label, intent = "primary", disabled = not valid or name == "" or not p.manage, on_press = ui.intent("create", {command = command, args = args, seq = p.reply.seq or 0})}}}
end

local function compare(p, st)
	local cols, hits, visible, tabs, matrix, choices = {}, {}, {}, {}, {}, {}
	local filter, query = st.filter, (st.tool_search or ""):lower()
	local differences = not st.every
	for _, name in ipairs({"All", "Projects", "Dry Docks", "Overrides"}) do
		tabs[#tabs + 1] = chip("filter:" .. name, name, filter == name, ui.intent("filter", {name = name}))
	end
	for _, w in ipairs(p.spaces) do
		if (filter ~= "Projects" or not w.dock) and (filter ~= "Dry Docks" or w.dock) and
			(filter ~= "Overrides" or p.override[w.id]) and w.label:lower():find(query, 1, true) then hits[#hits + 1] = w end
	end
	local first, paging = page(st, #hits)
	for i = first, math.min(first + PAGE - 1, #hits) do
		local w = hits[i]
		w.key = "ws:" .. (w.id > 0 and w.id or "other:" .. i)
		visible[#visible + 1] = w
	end
	local function pick(id, label)
		choices[#choices + 1] = k.menu_item{key = "choice:" .. id, label = label, selected = st.track == id, on_press = ui.intent("track", {id = id})}
	end
	pick("", "All tools · counts")
	-- Count the visible project columns, but materialize controls for only
	-- forty tools as well. Even a dense 40 × 40 page fits the IR node cap.
	local tracked, tools = nil, {}
	for _, t in ipairs(p.items) do if switchable(t) then
		pick(t.id, t.name)
		if st.track == t.id then tracked = t end
		local on, differs = 0, false
		for j, w in ipairs(visible) do
			local r = assignment(p, t, w)
			if r.on then
				on, w.active = on + 1, (w.active or 0) + 1
				w[t.kind] = (w[t.kind] or 0) + 1
			end
			if r.on ~= default(t) then differs = true end
		end
		if (not differences or differs or st.track == t.id) and (st.track == "" or st.track == t.id) then
			tools[#tools + 1] = {tool = t, on = on, differs = differs}
		end
	end end
	local start, tool_pages = page(st, #tools, true)
	for i = start, math.min(start + PAGE - 1, #tools) do
		local row, cells = tools[i], {}
		local t = row.tool
		if p.compact then
			matrix[#matrix + 1] = k.button{key = "row:" .. t.id, min_h = 44, label = t.name .. " · On in " .. row.on .. " of " .. #visible .. " projects", selected = row.differs,
				on_press = ui.intent("select", {id = t.id, ws = st.ws})}
		else
			for j, w in ipairs(visible) do
				local r = assignment(p, t, w)
				cells[j] = k.button{key = w.key, label = reason(t, r) and "—" or r.on and "On" or "Off", w = 112, intent = "quiet", selected = r.on ~= default(t),
					on_press = ui.intent("select", {id = t.id, ws = w.id > 0 and w.id or nil}), ui.tooltip{key = "tip", w.label .. " · " .. (reason(t, r) or t.name)}}
			end
			matrix[#matrix + 1] = ui.row{key = "row:" .. t.id, selected = row.differs, gap = 4, align = "center",
				ui.text{key = "tool", t.name, w = 150, elide = "end"}, ui.text{key = "global", default(t) and "On" or "Off", w = 68, justify = "center"}, table.unpack(cells)}
		end
	end
	local totals = {}
	for j, w in ipairs(visible) do
		if w.id > 0 and w.id == st.ws then
			for _, kind in ipairs(KINDS) do
				totals[#totals + 1] = text(kind, LABEL[kind] .. " " .. (w[kind] or 0), true)
			end
		end
		local label = w.label .. " · " .. (w.active or 0) .. " on"
		cols[j] = k.button{key = w.key, label = label, hide_label = true, w = p.compact and "grow" or 112,
			selected = w.id > 0 and st.ws == w.id, disabled = w.id == 0, intent = "quiet", on_press = w.id > 0 and ui.intent("workspace", {id = w.id, label = w.label}) or nil,
			ui.column{key = "summary", gap = 2, w = "grow", ui.text{key = "name", w.label, w = "grow", elide = "end", justify = "center"},
				ui.text{key = "count", (w.active or 0) .. " on", tone = "secondary", justify = "center"}}, ui.tooltip{key = "tip", label}}
	end
	local grid = ui.column{key = "matrix", gap = 4,
		not p.compact and ui.row{key = "labels", gap = 4, align = "center",
			ui.text{key = "label", "Tool", w = 150}, ui.text{key = "global", "Library", w = 68, justify = "center"}, table.unpack(cols)} or false,
		#matrix == 0 and text("empty", "No matching differences") or false, table.unpack(matrix)}
	return N(p.compact and ui.scroll or ui.column, {key = "overview", gap = 8, grow = 1},
		k.toolbar{key = "head", label = "Compare projects", wrap = false,
			k.title{key = "title", label = "Compare projects", w = "grow"},
			k.button{key = "library", label = "‹ Tool library", intent = "quiet", on_press = ui.intent("compare", {close = true})}},
		k.toolbar{key = "tabs", label = "Projects", gap = 4, table.unpack(tabs)},
		k.toolbar{key = "find", label = "Find and trace", search("tool_search", "Find a project…", st.tool_search),
			k.button{key = "choose", icon = "chevron_down", label = tracked and tracked.name or "All tools · counts", on_press = ui.intent("menu", {id = "track"})},
			ui.toggle{key = "differences", label = "Only differences", on = differences, on_toggle = ui.intent("every")}},
		st.menu == "track" and ui.scroll{key = "choices", max_h = 160, k.menu{key = "options", label = "Trace tool", on_toggle = ui.intent("menu"), table.unpack(choices)}},
		paging, tool_pages,
		ui.row{key = "summary", gap = 8, align = "center", text("count", #hits .. " projects and Dry Docks", true),
			st.ws and k.button{key = "selected", label = st.workspace, on_press = ui.intent("unpin")} or false},
		#totals > 0 and k.toolbar{key = "counts", label = "Enabled by kind", table.unpack(totals)},
		(p.compact and ui.column or ui.scroll){key = "compare", grow = not p.compact and 1 or nil, #hits == 0 and k.feedback{key = "empty", label = p.awaiting and "Loading projects…" or "No matching projects", kind = "no_matches", action = not p.awaiting and k.button{key = "clear", label = "Clear filters", on_press = ui.intent("clear")}}
			or p.compact and grid or ui.scroll{key = "columns", axis = "x", grid}},
		p.compact and ui.column{key = "labels", gap = 4, table.unpack(cols)})
end

local function project_row(p, st, t)
	local r, x = assignment(p, t, p.project), p.defs[t.id] or {}
	local can = switchable(t)
	local blocked = reason(t, r)
	local actual = t.here or {}
	local status = STATUS[actual.runtime] or "Not checked"
	if st.harness ~= "" and st.harness ~= p.project.harness then status = "Not checked" end
	if not r.on and status == "Loaded" then status = "Off here" end
	local description = summary(p, t)
	if t.found_by_harness then description = description .. " · Can’t be turned off here" end
	if can then
		local origin = t["local"] and p.project.label .. " only" or x.builtin and "Built-in" or "Library"
		local choice = r.on and "On here" or "Off in " .. p.project.label
		if actual.source == "template" then origin = source(p, actual)
		elseif r.set == "inherit" and origin == "Library" then origin = "Library default" end
		description = blocked or origin .. " · " .. choice .. " · " .. targets(t, x)
	end
	local open = st.selected == t.id
	local edit = p.manage and not blocked
	local path = x.path or t.origin or ""
	local file = p.manage and path:sub(1, 1) == "/"
	local readonly = bundled(t, path)
	return N(ui.column, {key = "tool:" .. t.id, gap = 6},
		ui.row{key = "row", min_h = 44, gap = 8, align = "center",
			can and not blocked and ui.toggle{key = "switch:" .. t.id, label = t.name, clip = true, min_h = 44, on = r.on, disabled = not edit,
				on_toggle = edit and batch({project_change(p, t, r.ws, not r.on)}) or nil} or
				can and ui.text{key = "blocked", "—", w = 26, justify = "center"} or ui.icon{key = "icon", name = ICON[t.kind], fg = "text_secondary"},
			ui.column{key = "copy", w = "grow", gap = 3, on_press = ui.intent("row", {id = t.id}),
				ui.text{key = "name", t.name, weight = "medium", wrap = true}, text("scope", description),
				p.compact and can and text("runtime", status, true) or false},
			not p.compact and can and text("runtime", status, true) or false,
			k.icon_button{key = "options:" .. t.id, label = "Details for " .. t.name, icon = "more", min_h = 44, on_press = ui.intent("row", {id = t.id})}},
		open and N(k.toolbar, {key = "actions", label = "Manage " .. t.name},
			can and k.button{key = "inherit", label = "Use library default", disabled = not edit, on_press = edit and batch({change(r.ws, t.id, "inherit")}) or nil},
			k.button{key = "elsewhere", label = can and "Where else it’s on" or "Details", on_press = ui.intent("select", {id = t.id})},
			can and k.button{key = "trace", label = "Why is it on?", on_press = ui.intent("trace", {id = t.id})},
			(t.kind == "skills" or t.kind == "subagents" or t.kind == "prompts") and not t.native and not t.archived and k.button{key = readonly and "view" or "edit", label = readonly and "View" or "Edit", disabled = not file,
				on_press = file and ui.intent(readonly and t.kind ~= "prompts" and "file" or "source", {path = path, kind = t.kind, view = readonly and t.id or nil, seq = p.reply.seq or 0}) or nil}),
		open and st.trace == t.id and not st.detail and trace(p, t))
end

local function isolation_policy(p, st, project)
	if (p.error or "") ~= "" then return nil end
	local fh = st.harness ~= "" and st.harness or (project and project.harness or "")
	local info = fh ~= "" and p.isolation[fh] or nil
	local has_notes = false
	local notes = {}
	for _, a in ipairs(p.adapters) do
		if (a.isolation_note or "") ~= "" then
			has_notes = true
			if st.iso_notes then
				local lvl = a.isolation_support == "full" and "full" or a.isolation_support == "partial" and "partial" or "none"
				notes[#notes + 1] = text("iso-note:" .. a.id, (HARNESS[a.id] or a.name) .. " (" .. lvl .. "): " .. a.isolation_note)
			end
		end
	end
	local note_line
	if not st.iso_notes then
		if info and (info.note or "") ~= "" then
			note_line = text("isolation-note", (HARNESS[fh] or info.name or fh) .. ": " .. info.note)
		elseif (project and p.managed_only_effective) or (not project and p.managed_only_default) then
			note_line = text("isolation-note", "Hides unmanaged user tools per harness where supported while keeping sign-in and history intact.")
		end
	end
	local control
	if project then
		local here = p.managed_only_here
		local def_label = p.managed_only_default and "On" or "Off"
		control = N(k.toolbar, {key = "controls", label = "Only what Deckhand assigns", gap = 4},
			ui.text{key = "title", "Only what Deckhand assigns", weight = "medium"},
			chip("managed-only:inherit", "Inherit (" .. def_label .. ")", here == "inherit",
				p.manage and deck.act("catalog_set_policy", {project_id = project.id, managed_only = "inherit"}) or nil, not p.manage),
			chip("managed-only:on", "On", here == "on",
				p.manage and deck.act("catalog_set_policy", {project_id = project.id, managed_only = "on"}) or nil, not p.manage),
			chip("managed-only:off", "Off", here == "off",
				p.manage and deck.act("catalog_set_policy", {project_id = project.id, managed_only = "off"}) or nil, not p.manage),
			has_notes and chip("isolation-notes", st.iso_notes and "Hide notes" or "Harness notes", st.iso_notes == true, ui.intent("iso-notes")) or false)
	else
		control = N(k.toolbar, {key = "controls", label = "Only what Deckhand assigns", gap = 6},
			ui.toggle{key = "managed-only-default", label = "Only what Deckhand assigns", on = p.managed_only_default, disabled = not p.manage,
				on_toggle = p.manage and deck.act("catalog_set_policy", {project_id = 0, managed_only = p.managed_only_default and "off" or "on"}) or nil},
			has_notes and chip("isolation-notes", st.iso_notes and "Hide notes" or "Harness notes", st.iso_notes == true, ui.intent("iso-notes")) or false)
	end
	return N(ui.column, {key = "isolation-policy", gap = 4, pad = {6, 8}, bg = "bg_sidebar", border = "border", radius = "radius.md"},
		control, note_line, table.unpack(notes))
end

local function body(p, st, ctx)
	p.compact = ctx.profile == "compact"
	local embedded = ctx.placement:match("^embedded:")
	p.local_scope = embedded or ctx.placement:match("^project:") or ctx.placement == "project"
	local project = p.local_scope and p.project
	if p.local_scope and not project then return k.feedback{key = "empty", label = "Choose a local project to see its tools.", kind = "empty"} end
	local inventory = ctx.placement == "inventory" or ctx.placement == "deckhand.agent_setup" and p.inventory
	p.spaces = p.awaiting and {} or projects(p)
	if st.compare or inventory and st.compare == nil then return ui.column{key = "library", grow = 1, compare(p, st)} end
	local kind = st.kind or ctx.placement:match("^tools:(%w+)") or "all"
	local filter = ctx.placement:match("^tools:%w+:(%w+)$")
	if filter and not st.chosen_harness then
		local copy = {}
		for k, v in pairs(st) do copy[k] = v end
		copy.harness, st = filter, copy
	end
	local selected, first, rows = nil, nil, {}
	local matched = {}
	for _, t in ipairs(p.items) do if matches(p, st, t, kind, false) then
		first = first or t
		if st.selected == t.id then selected = t end
		matched[#matched + 1] = t
	end end
	local push = project or p.compact or p.small
	if not push then selected = selected or first end
	if project then
		for _, id in ipairs(KINDS) do
			local group, count = {}, 0
			for _, t in ipairs(matched) do if t.kind == id then
				if assignment(p, t, project).on then count = count + 1 end
				group[#group + 1] = project_row(p, st, t)
			end end
			if #group > 0 then
				local total = id == "mods" and "Deckhand itself" or id == "mcp" and "Listed by harnesses" or count .. " on here · " .. #group .. " total"
				rows[#rows + 1] = ui.column{key = id, gap = 4, ui.separator{key = "line"},
					k.toolbar{key = "group", label = LABEL[id], ui.text{key = "name", LABEL[id], weight = "semibold"}, text("count", total, true)}, table.unpack(group)}
			end
		end
	else
		for _, t in ipairs(matched) do
			local x = p.defs[t.id] or {}
			local badge = t.locked and "Protected" or x.builtin and "Built-in" or not t.native and x.trusted == false and "Needs review"
			rows[#rows + 1] = ui.button{key = "tool:" .. t.id, label = t.name, hide_label = true, selected = t == selected, bg = t == selected and "sel" or nil,
				w = "grow", gap = 8, min_h = 48, pad = 8, radius = "radius.md", align = "center", on_press = ui.intent("select", {id = t.id}),
				ui.icon{key = "icon", name = ICON[t.kind], fg = "text_secondary"},
				ui.column{key = "copy", w = "grow", gap = 4,
					ui.row{key = "head", gap = 4, align = "center",
						t.kind == "prompts" and ui.column{key = "title", w = "grow", clip = true,
							ui.text{key = "name", t.name, weight = "medium", w = "100%", elide = "end"}} or
							ui.text{key = "name", t.name, weight = "medium", w = "grow", elide = "end"},
						badge and ui.badge{key = "status", badge, tone = "secondary"} or false},
					text("scope", summary(p, t))}}
		end
	end
	if st.show == "Archived or removed" and (kind == "all" or kind == "skills") then rows[#rows + 1] = ui.use("deckhand.settings_skills", {key = "backups"}) end
	if #rows == 0 then rows[1] = k.feedback{key = "empty", label = "No matching tools", kind = "no_matches", action = k.button{key = "clear", label = "Clear filters", on_press = ui.intent("clear")}} end
	local head = N(k.toolbar, {key = "head", label = "Tool actions", gap = 6},
		project and not embedded and k.title{key = "title", label = "Agent setup · " .. project.label, w = "grow", min_w = 130},
		not project and not p.compact and ui.text{key = "intro", "Everything agents can use, and where it applies.", w = "grow", tone = "secondary", wrap = true},
		p.undo.area == "tools" and p.reply.command ~= "prompt_create" and (p.undo.change_id or 0) > 0 and k.button{key = "undo", label = "Undo", disabled = not p.manage, on_press = p.manage and deck.act("ledger_undo", {change_id = p.undo.change_id}) or nil},
		project and k.button{key = "add-library", label = "Add from library…", disabled = not p.manage, on_press = ui.intent("adding")},
		k.button{key = "new", icon = "plus", label = project and "New in " .. project.label or "New", clip = true, max_w = 182, disabled = not p.manage, on_press = ui.intent("menu", {id = "new"})},
		project and k.button{key = "library", label = "Library", icon = "sliders", intent = "quiet", on_press = deck.act("set_focus", {widget = "settings_tools"})},
		not project and p.compact and k.button{key = "compare", label = "Compare projects", on_press = ui.intent("compare")},
		not project and k.icon_button{key = "bulk", label = "More library actions", icon = "more", disabled = not p.manage, on_press = ui.intent("menu", {id = "bulk"})})
	local create = {}
	if st.menu == "new" and p.manage then
		if project and p.missing then create[#create + 1] = k.menu_item{key = "new-agents", label = "AGENTS.md", on_press = ui.intent("file", {path = p.missing, create = true})} end
		for _, entry in ipairs({{"skills", "Skill…"}, {"subagents", "Crew profile…"}, {"prompts", "Prompt…"}}) do
			create[#create + 1] = k.menu_item{key = "new:" .. entry[1], label = entry[2], on_press = ui.intent("new", {kind = entry[1], id = project and project.id or 0, path = project and project.workspace})}
		end
	end
	local answered = st.submitted and (p.reply.seq or 0) > st.submitted.seq
	local created = answered and (p.reply.command ~= st.submitted.command or p.reply.ok)
	local prompt = created and st.new == "prompts" and p.reply.command == "prompt_create" and p.reply.ok and (p.reply.data or {}).path
	p.copy = st.submitted and st.submitted.copy and p.copy and p.copy.seq == st.submitted.seq + 1 and p.copy
	local copied = p.copy and p.copy.ok and (p.copy.doc or 0) > 0 and p.copy.path
	local editing = copied or st.editing
	local prefix = copied and "prompt:" .. st.serial or st.prompt
	local list = (project or p.compact) and ui.column{key = "list", gap = project and 10 or 2, table.unpack(rows)} or N(ui.row, {key = "grid", grow = 1, bg = "bg_sidebar", border = "border", radius = "radius.md"},
		ui.scroll{key = "list", w = push and "grow" or "38%", h = "grow", pad = 6, gap = 2, role = "list", table.unpack(rows)},
		not push and selected and ui.separator{key = "divider"}, not push and selected and detail(p, st, selected))
	local page = N((project or p.compact) and not embedded and ui.scroll or ui.column, {key = "tools", gap = 8, pad = project and not embedded and (p.compact and 10 or 16) or 0, grow = not embedded and 1 or nil, role = "region", label = project and "Agent setup" or "Tool library"},
		head, not p.manage and text("here", "At your Mac · " .. p.host),
		not project and not p.manage and p.agent_write and ui.scroll{key = "proposal", max_h = 184, ui.use("deckhand.settings_skills", {key = "web-skill"})},
		#create > 0 and k.menu{key = "new-menu", label = "New", on_toggle = ui.intent("menu"), table.unpack(create)},
		st.menu == "bulk" and p.manage and ui.scroll{key = "maintenance", gap = 8, max_h = 184,
			ui.use("deckhand.settings_skills", {key = "bulk-skills"}), ui.use("deckhand.settings_crew", {key = "bulk-crew"})},
		(p.error or "") ~= "" and k.feedback{key = "error", label = "Couldn’t load tools", detail = p.error, kind = "error"},
		p.reply.ok == false and (p.reply.command == "catalog_set_activations" or p.reply.command == "catalog_set_policy") and k.feedback{key = "refused", label = p.reply.command == "catalog_set_policy" and "Policy unchanged" or "Projects unchanged", detail = p.reply.error, kind = "error"},
		filters(p, st, kind),
		isolation_policy(p, st, project),
		project and (st.harness == "agy" or project.harness == "agy") and p.shared_note and text("capability", p.shared_note),
		project and ui.use("deckhand.instructions", {key = "project:" .. st.harness}), list,
		st.new and not created and p.manage and new_form(p, st),
		prompt and p.manage and k.dialog{key = "created", label = "Prompt created", on_toggle = ui.intent("new"),
			text("path", prompt), k.toolbar{key = "actions", label = "New prompt",
				k.button{key = "done", label = "Done", on_press = ui.intent("new")},
				k.button{key = "edit", label = "Edit", intent = "primary", on_press = ui.intent("source", {path = prompt, kind = "prompts"})}}},
		project and st.add and p.manage and add_library(p, st),
		push and selected and st.detail and k.dialog{key = "pushed", label = selected.name, placement = "end", w = p.compact and "grow" or 510, h = "grow", on_toggle = ui.intent("back"),
			k.button{key = "back-list", label = project and "‹ Project tools" or "‹ Tool library", intent = "quiet", on_press = ui.intent("back")},
			not p.manage and text("here", "At your Mac · " .. p.host) or false, detail(p, st, selected)},
		p.manage and editing and (st.prompt or not p.edit_path or p.edit_path == editing) and ui.use("deckhand.tool_editor", {key = (prefix and prefix .. ":" or st.limit and "limit:" or "editor:") .. editing:gsub("%%", "%%25"):gsub("/", "%%2F")}))
	return page
end

-- A save replaces last_result. Keep only the local copy receipt keyed by
-- sequence, so the dialog stays on the exact file the command created.
local last_copy
local function select_view(v)
	local tools, s, status, ws = v.tools or {}, v.settings or {}, v.status or {}, v.workspaces or {}
	local catalog, templates = tools.catalog or {}, tools.templates or {}
	local manage = v.client.caps.local_window == true and s.can_manage_tools == true
	local reply = manage and (v.window or {}).last_result or {}
	if not manage then last_copy = nil
	elseif reply.command == "prompt_create" then
		local data = reply.data or {}
		last_copy = {seq = reply.seq, path = data.path, doc = data.doc_id, ok = reply.ok, error = reply.error}
	end
	local project = type(tools.project) == "table" and tools.project or nil
	local p = {items = {}, defs = {}, slot = {}, assignment = {}, matrix = {}, setup = {}, different = {}, override = {}, labels = {}, templates = {}, owner = {}, exts = {}, mods = {}, allowed = {}, note = {}, isolation = {},
		project = project, registry = ws.items or {}, docks = ws.docks or {}, compare = tools.compare or {}, adapters = tools.adapters or {}, undo = tools.undo or {},
		managed_only_default = catalog.managed_only_default == true, managed_only_here = catalog.managed_only_here or "inherit", managed_only_effective = catalog.managed_only_effective == true,
		manage = manage, host = status.host_name or "Deckhand host", inventory = status.left_tab == "inventory", error = catalog.error, small = v.client.width_class == "narrow",
		reply = reply, copy = last_copy, edit_path = ((reply.data or {}).edit or {}).path, starters = s.subagent_templates or {}, agent_write = (status.allowed or {}).skill_write}
	for _, a in ipairs(p.adapters) do
		if a.id then p.isolation[a.id] = {name = a.name, support = a.isolation_support, note = a.isolation_note} end
	end
	local seen = {}
	local function add(t, x, slot)
		if not t.id or not LABEL[t.kind] then return end
		if not seen[t.id] then p.items[#p.items + 1], seen[t.id] = t, true end
		if x then p.defs[t.id], p.slot[t.id] = x, slot end
	end
	for _, w in ipairs(p.registry) do if w.cwd then p.labels[w.cwd] = w.label end end
	for _, x in ipairs(templates.items or {}) do p.templates[x.id] = x.name end
	local function setup(ws, id)
		if not ws or ws == 0 then return end
		p.setup[ws] = p.setup[ws] or {}
		p.setup[ws][id] = true
	end
	for _, link in ipairs(templates.links or {}) do
		for _, x in ipairs(link.overrides or {}) do setup(link.project, x.id) end
	end
	for _, x in ipairs(s.items or {}) do if (x.ext or "") ~= "" then p.exts[x.ext] = x.value end end
	for _, x in ipairs(((v.atlas or {}).mods or {}).items or {}) do p.mods["mod:" .. x.id] = x end
	for _, c in ipairs(tools.caps or {}) do
		local ops = p.allowed[c.harness] or {}
		if c.harness == "agy" and (c.kind == "skills" or c.kind == "subagents") and (c.note or "") ~= "" then
			p.note[c.kind] = c.note:gsub("^agy ", HARNESS.agy .. " ")
			p.shared_note = p.note[c.kind]
		end
		for _, op in ipairs(c.ops or {}) do if op == "inspect" or op == "local_activate" or op == "session_select" then ops[c.kind] = true end end
		if c.ops then p.allowed[c.harness] = ops end
	end
	for _, row in ipairs(p.compare.rows or {}) do
		p.matrix[row.id] = row
		for j, c in ipairs(row.cells or {}) do
			local w = (p.compare.workspaces or {})[j]
			if c.source == "workspace" then
				if w then p.override[w.project] = true end
				p.different[row.id] = true
			elseif w and c.source == "template" then setup(w.project, row.id) end
		end
	end
	for _, t in ipairs(catalog.items or {}) do if t.id and LABEL[t.kind] and not (t.kind == "mcp" and #(s.mcp_servers or {}) > 0) then
		add(t)
		if t.assign and not t.assign.projects and not tools.compare then p.awaiting = true end
		if t.here and t.here.source == "workspace" then
			p.different[t.id] = true
			if project then p.override[project.id] = true end
		end
		local by_id = {}
		if t["local"] then
			p.owner[t.id] = project and t.here and t.here.source ~= "missing" and project.label or "Another project"
		end
		for _, row in ipairs((t.assign or {}).projects or {}) do
			local id = row.ws
			by_id[id] = row
			if t["local"] and (row.why or "") == "" then p.owner[t.id] = row.label end
			if row.set == "on" or row.set == "off" then p.override[id], p.different[t.id] = true, true end
		end
		p.assignment[t.id] = by_id
	end end
	for i, x in ipairs(s.skills or {}) do
		local native, archived = x.source == "native", x.status == "archived"
		local id = native and "native:skill:" .. i or "skill:" .. x.name
		add({id = id, name = x.name, kind = "skills", archived = archived, native = native}, x, "skill:" .. i .. ":" .. x.name)
	end
	for i, x in ipairs(s.subagent_profiles or {}) do
		local scoped = x.scope == "project"
		if not scoped or project and (not manage or x.project_cwd == (project.workspace or s.subagent_project)) then
			local id = (scoped and "profile:project:" or "subagent:") .. x.id
			if x.archived then id = "archived:" .. id end
			add({id = id, name = x.name, kind = "subagents", archived = x.archived, ["local"] = scoped}, x, "profile:" .. i .. ":" .. id)
		end
	end
	for i, x in ipairs(manage and s.subagent_native or {}) do
		add({id = "native:crew:" .. i, name = x.name, kind = "subagents", native = true}, x, "native:" .. i .. ":" .. x.name)
	end
	-- Account listings, not a name lookup: two profiles can both have a
	-- server named git but store its settings in different files.
	for i, x in ipairs(s.mcp_servers or {}) do
		add({id = "account:mcp:" .. i, name = x.name, kind = "mcp", owner = x.harness, origin = x.origin}, x)
	end
	for i, x in ipairs(s.plugins or {}) do
		add({id = "plugin:" .. i, name = x.name, kind = "extensions", plugin = true, owner = x.harness, origin = x.origin}, x)
	end
	for _, plan in ipairs((tools.instructions or {}).plans or {}) do
		for _, l in ipairs(plan.layers or {}) do if l.kind == "project" and not l.present then p.missing = l.path end end
	end
	return p
end

local function clear(st)
	st.tool_page, st.chosen_harness = 1, true
	st.kind, st.harness, st.tool_search, st.show, st.menu, st.filter, st.page, st.track = "all", "", "", "All", nil, "All", 1, ""
end

local function select_item(st, a)
	st.selected, st.detail, st.compare, st.ws = a.id, true, false, a.ws
	st.trace, st.more, st.menu, st.project_search, st.page, st.where = nil, nil, nil, "", 1, false
	st.pending, st.confirm = nil, nil
end

return ui.component{
	id = "deckhand.agent_setup",
	state = {schema = 1, defaults = {harness = "", show = "All", filter = "All", track = ""},
		retain = {"selected", "detail", "editing", "serial", "prompt", "limit", "kind", "tool_search", "harness", "chosen_harness", "show", "new", "draft", "target", "path", "submitted"}},
	select = select_view, render = body, compact = body,
	intents = {
		["iso-notes"] = function(st) st.iso_notes = not st.iso_notes end,
		clear = clear, select = select_item,
		search = function(st, a) st[a.key], st.page = a.value or "", 1 end,
		kind = function(st, a) st.kind, st.menu, st.tool_search, st.selected = a.kind, nil, "", nil end,
		menu = function(st, a) st.menu = st.menu ~= a.id and a.id or nil end,
		show = function(st, a) st.show, st.menu, st.selected = a.name, nil, nil end,
		harness = function(st, a) st.harness, st.menu, st.chosen_harness = a.id, nil, true end,
		row = function(st, a) st.selected, st.trace = st.selected ~= a.id and a.id or nil, nil end,
		-- a mod's waiting version: its details on the Mods page (Settings closes), where it is approved
		mod_review = function(st, a)
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			deck.actions.dispatch(deck.act("set_left_tab", {tab = "mods", keep_layout = true}))
			deck.actions.dispatch(deck.act("set_page_detail", {page = "mods", id = a.id}))
		end,
		back = function(st) st.detail, st.where, st.trace, st.more = false, nil, nil, nil end,
		where = function(st) st.where = not st.where end,
		trace = function(st, a) st.trace = st.trace ~= a.id and a.id or nil end,
		more = function(st, a) st.more = st.more ~= a.id and a.id or nil end,
		compare = function(st, a) clear(st); st.compare, st.ws, st.detail = not a.close, nil, false end,
		every = function(st) st.every, st.tool_page = not st.every, 1 end,
		page = function(st, a) if a.tools then st.tool_page = a.page else st.page = a.page end end,
		track = function(st, a) st.track, st.menu = a.id, nil end,
		filter = function(st, a) st.filter, st.page = a.name, 1 end,
		workspace = function(st, a) st.ws, st.workspace = a.id, a.label end,
		unpin = function(st) st.ws, st.workspace = nil, nil end,
		check = function(st, a)
			if st.pending ~= a.id then st.pending, st.picks = a.id, {} end
			st.picks[a.ws] = a.on
		end,
		confirm = function(st, a) st.confirm, st.current = a.id, a.current end,
		cancel = function(st) st.pending, st.picks = nil, nil end,
		apply = function(st, a)
			st.pending, st.picks, st.add, st.confirm = nil, nil, nil, nil
			deck.actions.dispatch(batch(a.changes))
		end,
		adding = function(st) st.add, st.add_search, st.add_kind = not st.add and {} or nil, "", "all" end,
		["add-kind"] = function(st, a) st.add_kind = a.id end,
		add = function(st, a) st.add[a.id] = not st.add[a.id] end,
		new = function(st, a) st.new, st.menu, st.draft, st.target, st.path, st.submitted = a.kind, nil, {}, a.id, a.path, nil end,
		target = function(st, a) st.target, st.path, st.menu = a.id, a.path, nil end,
		input = function(st, a) st.draft[a.key] = a.value or "" end,
		create = function(st, a)
			st.submitted = {command = a.command, seq = a.seq, copy = a.args.from}
			if a.args.from then
				st.serial, st.editing, st.new = (st.serial or 0) + 1, nil, nil
				st.prompt = "prompt:" .. st.serial
			end
			deck.actions.dispatch(deck.act(a.command, a.args))
		end,
		file = function(st, a)
			st.menu = nil
			if a.create then deck.actions.dispatch(deck.act("create_file", {path = a.path})) end
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			deck.actions.dispatch(deck.act("open_file", {path = a.path}))
		end,
		source = function(st, a)
			st.editing, st.limit, st.new = a.path, a.limit, nil
			st.prompt, st.submitted = nil, nil
			if a.kind == "prompts" then
				st.serial = (st.serial or 0) + 1
				-- View can issue the same copy command as the detail panel.
				if a.view then st.submitted = {command = "prompt_create", seq = a.seq, copy = a.view} end
				st.prompt = (a.view and "view:" or "prompt:") .. st.serial
				deck.actions.dispatch(deck.act("open_file", {path = a.path, background = true}))
			else deck.actions.dispatch(deck.act(a.kind == "skills" and "skill_list" or "subagent_profiles_get", {edit_path = a.path})) end
		end,
	},
}
