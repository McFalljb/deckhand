-- The shared Start work / Projects library. Selecting a project refreshes the
-- core's transcript list. Never resume by path or launch into a filtered-out row.
local NAMES = {pi = "pi", claude = "Claude Code", codex = "Codex", agy = "Antigravity", copilot = "Copilot"}
local ORDER = {"pi", "claude", "codex", "agy", "copilot"}
local PAGE = 60
local k = ui.kit

-- Harness brand colours (POLISH-V2.md Colour): the chosen harness's segment, name and glyph, in
-- its colour (pi's and Claude's logos always keep their own).
local BRAND = {pi = "running", claude = "warm", codex = "green", agy = "question", copilot = "purple"}
local function branded(segments, value)
	for _, b in ipairs(segments) do
		if BRAND[value] and type(b) == "table" and b.key == "harness:" .. value then b.fg = BRAND[value] end
	end
	return segments
end
-- The host copies the defaults when the dialog mounts. While it is closed,
-- the last window request is the baseline for the next opening, even after reload.
local defaults = {scope = "All", filter = "", flags = "", consumed = 0}

-- The wire takes argv, not a command string. Match core.flags_split: quotes and
-- escapes only, no expansion. Defaults are already added by the core at launch.
local function words(line)
	local args, word, quote, i = {}, nil, nil, 1
	while i <= #line do
		local c = line:sub(i, i)
		if not quote and c:match("%s") then
			if word then args[#args + 1], word = word, nil end
		elseif quote == c then quote = nil
		elseif not quote and (c == "'" or c == '"') then quote, word = c, word or ""
		else
			if c == "\\" and quote ~= "'" and (not quote or line:sub(i + 1, i + 1):match('[$`"\\]')) then
				i = i + 1
				if i > #line then return nil end
				c = line:sub(i, i)
			end
			word = (word or "") .. c
		end
		i = i + 1
	end
	if quote then return nil end
	if word then args[#args + 1] = word end
	return args
end

-- The destination reads as one heading: the project and its machine, then its folder.
local function destination(pr, compact)
	return ui.column{key = "project", w = "grow", gap = 2,
		ui.row{key = "copy", gap = 8, align = "center", wrap = true,
			ui.text{key = "name", pr.name, size = "title", weight = "medium", role = "heading"},
			-- a clip: a long host name (no spaces to wrap at) shortens instead of widening the dialog
			ui.column{key = "host_clip", clip = true, w = "grow", ui.text{key = "host", "on " .. pr.host:gsub("^on ", ""), fg = "text_secondary", w = "100%", elide = "end"}}},
		pr.path ~= "" and ui.column{key = "path_clip", clip = not compact, w = "grow",
			ui.text{key = "path", pr.path, w = "100%", fg = "text_secondary", elide = "middle", clip = not compact, wrap = compact}} or false}
end

local function finish(act, options)
	local args = options or {}
	args.act = act
	return ui.intent("run", args)
end

local function matches(query, text)
	for word in query:gmatch("%S+") do if not text:find(word, 1, true) then return false end end
	return true
end

-- Filter before paging. Only rows on this page can supply the detail or Enter target.
local function page(count, index, section)
	local pages = math.max(1, math.ceil(count / PAGE))
	local at = math.min(index or 1, pages)
	local controls = pages > 1 and ui.row{key = section .. "_pages", gap = 8, align = "center",
		k.button{key = section .. "_prev", label = "Previous", dense = true, disabled = at == 1,
			on_press = at > 1 and ui.intent(section .. "_page", {index = at - 1}) or nil},
		ui.text{key = "page", at .. " / " .. pages, fg = "text_secondary", w = "grow"},
		k.button{key = section .. "_next", label = "Next", dense = true, disabled = at == pages,
			on_press = at < pages and ui.intent(section .. "_page", {index = at + 1}) or nil}} or false
	return (at - 1) * PAGE + 1, math.min(count, at * PAGE), controls
end

local function project_list(p, st, compact)
	local list, rows, pills = {}, {}, {}
	local selected, chosen, selected_page = st.project or p.initial or p.selected, nil, nil
	local query = st.filter:lower()
	for _, x in ipairs(p.projects) do
		if (st.scope == "All" or st.scope == "Pinned" and x.pinned or st.scope == "Remote" and x.remote)
			and matches(query, x.search) then
			list[#list + 1] = x
			if x.id == selected then selected_page = math.ceil(#list / PAGE) end
		end
	end
	local lo, hi, controls = page(#list, st.project_page or selected_page, "project")
	for i = lo, hi do
		local x = list[i]
		if not x.missing and (not chosen or x.id == selected) then chosen = x end
	end
	for i = lo, hi do
		local x = list[i]
		local active = chosen == x
		local menu = not x.remote and ui.intent("menu", {project = x.id}) or nil
		rows[#rows + 1] = ui.row{key = "row:" .. x.id, w = "grow", align = "center", gap = 4,
			k.list_row{key = "project:" .. x.id, copy_clip = not compact, title_elide = "end", label = x.remote and x.name .. " " .. x.host or p.duplicates[x.name] and x.name .. " · " .. x.host or x.name, selected = active,
				secondary = x.path ~= "" and x.path or x.branch, secondary_elide = "middle",
				status = x.missing and k.status{key = "missing", state = "error", label = "Missing"} or nil,
				on_context = menu, disabled = x.missing, on_press = not x.missing and ui.intent("project", {id = x.id}) or nil},
			menu and k.icon_button{key = "more:" .. x.id, icon = "more", label = "More actions for " .. x.name, on_press = menu} or false,
			k.button{key = "pin:" .. x.id, intent = "quiet", label = (x.pinned and "Unpin " or "Pin ") .. x.name,
				hide_label = true, selected = x.pinned, on_press = deck.act("set_pinned", {project_id = x.id, pinned = not x.pinned}),
				ui.text{key = "star", x.pinned and "★" or "☆"}, ui.tooltip{key = "tip", (x.pinned and "Unpin " or "Pin ") .. x.name}}}
	end
	if #rows == 0 then
		rows[1] = k.feedback{key = "no_projects", label = p.has_projects and "No matching projects" or "Project sessions need a folder",
			action = p.has_projects and k.button{key = "clear", label = "Clear filters", on_press = ui.intent("clear")} or nil}
	end
	rows[#rows + 1] = k.list_row{key = "folder", label = "+ Add project…", on_press = deck.act("set_focus", {widget = "picker:add_project"})}
	pills[1] = k.segmented{key = "scope", label = "Show projects", value = st.scope, dense = true,
		options = {{"All", "All", "All"}, {"Pinned", "Pinned", "Pinned"}, {"Remote", "Remote", "Remote"}},
		action = function(v) return ui.intent("scope", {id = v}) end}
	pills[2], pills[3] = ui.spacer{key = "gap", w = "grow"}, ui.text{key = "count", tostring(#list), fg = "text_secondary", tabular = true}
	pills[4] = k.button{key = "history", label = "History", intent = "quiet", dense = true, selected = st.history, on_press = ui.intent("history")}
	local sort = k.icon_button{key = "sort", icon = "sort", dense = true, label = "Sort projects: " .. (p.project_sort or "recent"), on_press = ui.intent("menu", {sort = true})}
	if not compact then pills[5] = sort end
	local filter = ui.field{key = "filter", w = "grow", label = "Find a project", focus_order = 1, icon = "search", value = st.filter, placeholder = "Project, branch or machine", min_h = 32, bg = "bg_field", border = "line_strong",
		on_change = ui.intent("filter"), on_submit = chosen and ui.intent("project", {id = chosen.id}) or nil}
	return chosen, ui.focus_group{key = "projects", nav = "vertical", w = compact and "grow" or "40%", h = compact and "fit" or "grow", pad = compact and 4 or 12, gap = 8, bg = "bg_sidebar",
		compact and ui.row{key = "search", gap = 4, filter, sort} or filter, k.toolbar{key = "filters", label = "Filter projects", table.unpack(pills)}, controls,
		ui.scroll{key = "list", grow = not compact and 1 or nil, max_h = compact and 168 or nil, gap = 4, table.unpack(rows)},
		p.browsing and k.toolbar{key = "footer", label = "Library",
			k.button{key = "chats", label = "Chats", icon = "chat", intent = "quiet", on_press = deck.act("set_focus", {widget = "picker:chats"})},
			p.can_forget_missing and k.button{key = "forget", label = "Forget missing", intent = "quiet", on_press = deck.act("projects_forget_missing")} or false} or false}, filter
end

local function launch(p, st, pr, n, compact)
	local requested = (p.request.direct or (p.request.serial or 0) > st.consumed) and p.request.id or ""
	local tab = st.tab or requested:match("^new_(%a+)_tab_flags$")
	local harnesses = pr.remote and (pr.harnesses or {pi = {installed = true}}) or p.harness
	if pr.remote and not next(harnesses) then harnesses = {pi = {installed = true}} end
	local id = tab or st.harness or p.default or "pi"
	if pr.remote and not tab and not harnesses[id] then
		for _, key in ipairs(ORDER) do if harnesses[key] then id = key; break end end
	end
	local h, tabs, accounts, presets = harnesses[id], {}, {}, {}
	local account, preset
	local remembered = st.last and st.last.harness == id and st.last or {}
	-- Display the projected choice without turning it into an explicit account:
	-- the core must still resolve it (or refuse a missing project account).
	local effective, defaults
	for _, project in ipairs(h and h.projects or {}) do
		if project.project_id == pr.id then effective, defaults = project.account, project; break end
	end
	for _, name in ipairs(h and h.accounts or {}) do
		if name == (st.account or not effective and remembered.account) then account = name end
	end
	for _, key in ipairs(ORDER) do
		if harnesses[key] and harnesses[key].installed then
			tabs[#tabs + 1] = {key, NAMES[key], "harness:" .. key, icon = "harness_" .. key, disabled = tab ~= nil and key ~= tab}
		end
	end
	-- Options are positions: menu keys stay short (option:N) for any account or template name.
	local shown, picked
	for i, a in ipairs(h and h.accounts or {}) do
		accounts[i] = {i, a}
		if (account or effective or h.chosen) == a then shown = i end
	end
	for _, template in ipairs(p.templates) do
		if not tab and not pr.remote and template.harness == id then
			if p.templates_allowed and st.preset_project == pr.id and template.id == st.preset then preset, picked = template.id, #presets + 1 end
			presets[#presets + 1] = {#presets + 1, template.name, id = template.id}
		end
	end
	local creating = st.creating or (p.create and st.creating == nil) or requested ~= ""
	local flags = st.flags_open or requested ~= ""
	local argv = words(flags and st.flags or "")
	-- The remote core can create a pi session (and shell tabs) even without pi here.
	local missing = h and not h.installed or not h and (p.known or pr.remote)
	local enabled = argv and not pr.missing and not missing and (not tab or st.tab ~= nil or p.session > 0)
	local args = {project_id = pr.id, launch_revision = not tab and pr.revision or nil}
	if tab and not st.tab and pr.id == p.session_project then args.project_id, args.session = nil, p.session end
	if id ~= "pi" then args.harness, args.account = id, account end
	if argv and #argv > 0 then args.args = argv end
	local go = tab and deck.act("new_claude_tab", args) or id == "pi" and deck.act("new_chat", args) or deck.act("new_claude_session", args)
	local direct = #tabs == 1 and #accounts <= 1 and not creating
	local start = enabled and finish(go, {project = pr.id, embedded = p.embedded, select = not tab and pr.id ~= p.selected and pr.id or nil}) or nil
	if not creating then
		local function mode(key, title, to, icon)
			return k.button{key = key, label = title, icon = icon, intent = "quiet", dense = true, fg = "text_secondary", on_press = finish(
				deck.act("set_left_tab", {tab = to, keep_layout = true}), {select = pr.id})}
		end
		return ui.column{key = "launch", w = "grow", gap = 8, pad = {0, 0, 8, 0},
			ui.row{key = "branch", gap = 6, align = "center", ui.icon{key = "icon", name = "branch", fg = "text_secondary"},
				ui.text{key = "name", pr.branch, w = "grow", clip = true, fg = "text_secondary"}, ui.text{key = "count", n .. " open", fg = "text_secondary", tabular = true}},
			k.toolbar{key = "modes", label = "Project actions", gap = 4,
				mode("ide", "IDE", "files", "file_code"), mode("jobs", "Jobs · " .. (p.jobs[pr.id] or 0), "jobs", "clock"), mode("tools", "Tools", "tools", "deck"),
				ui.spacer{key = "space", w = "grow"},
				direct and k.button{key = "options", label = "Options…", intent = "quiet", dense = true, on_press = ui.intent("create")} or false,
				k.button{key = "create", label = "New session", icon = "plus", intent = "primary", dense = true, on_press = direct and start or ui.intent("create")}}}
	end
	p.enter, p.creating = start, true
	local cancel = (requested ~= "" or p.create and not p.embedded) and deck.act("set_focus", {widget = ""}) or ui.intent("create", {cancel = true})
	local verb = tab and "New " .. NAMES[id] .. " tab" or "Start " .. NAMES[id] .. " in " .. pr.name
	if not tab and (pr.remote or p.duplicates[pr.name]) then verb = verb .. " · " .. pr.host:gsub("^on ", "") end
	local function select(key, label, which, value, options, pick)
		return k.select{key = key, label = label, value = value, options = options, open = st.open == which, toggle = not (which == "preset" and not p.templates_allowed) and ui.intent("open", {id = which}) or nil,
			action = pick, menu_w = 260, min_w = compact and 140 or 180, max_w = 280, disabled = which == "preset" and not p.templates_allowed or nil,
			placeholder = which == "preset" and "Choose a template" or nil}
	end
	local function fact(key, label, value, source)
		return (value or "") ~= "" and k.setting{key = key, label = label, desc = (source or "") ~= "" and "From " .. source .. " settings" or nil,
			control = ui.text{key = "value", value, fg = "text_secondary"}} or false
	end
	-- One card for this launch. Project setup is a separate, persistent change below it.
	return ui.column{key = "launch", w = "grow", h = "grow",
		ui.scroll{key = "options", grow = 1, pad = compact and 4 or {16, 20}, gap = 16,
			p.compact_list or false, destination(pr, compact),
			k.group{key = "launch_form",
				#tabs > 0 and k.setting{key = "agent", label = "Harness", control = branded(k.segmented{key = "harnesses", label = "Harness", value = id, wrap = true, options = tabs,
					action = function(v) return ui.intent("harness", {id = v}) end}, id)} or false,
				#accounts > 0 and k.setting{key = "account", label = "Account", control = select("accounts", "Account", "account", shown, accounts,
					function(i) return ui.intent("account", {name = h.accounts[i]}) end)} or false,
				defaults and fact("model", "Model", defaults.model, defaults.model_source) or false,
				defaults and fact("thinking", "Thinking", defaults.thinking, defaults.thinking_source) or false},
			-- Direct children of the scroll: scenes address options/missing and options/flags_toggle.
			missing and k.feedback{key = "missing", kind = "unavailable", label = NAMES[id] .. " is not installed", detail = (#tabs == 0 and "Install a harness on " or "Choose an installed harness on ") .. pr.host:gsub("^on ", "") .. "."} or false,
			requested == "" and k.button{key = "flags_toggle", label = "Extra flags", intent = "quiet", justify = "start", fg = "text_secondary",
				icon = flags and "chevron_down" or "chevron_right", on_press = ui.intent("flags_toggle")} or false,
			flags and k.field{key = "flags", label = requested ~= "" and "Extra flags" or "Arguments", value = st.flags, help = "For this launch only. Saved defaults still apply.",
				error = not argv and "Finish the quote or escape before starting." or nil, on_change = ui.intent("flags"), on_submit = start} or false,
			#presets > 0 and k.group{key = "setup", label = "Project setup", desc = "Changes " .. pr.name .. " for every future session, not only this launch.",
				k.setting{key = "template", label = "Setup template",
					extra = not p.templates_allowed and ui.text{key = "host", "Change project tools" .. p.note:gsub("^ · ", " "), size = "caption", fg = "text_secondary", wrap = true} or nil,
					-- Option 0 clears the choice, so Apply is off again.
					control = select("presets", "Setup template", "preset", picked, {{0, "No template"}, table.unpack(presets)},
						function(i) return ui.intent("preset", {id = i > 0 and presets[i].id or "", project = pr.id}) end)},
				ui.row{key = "apply", w = "grow", pad = {8, 16}, justify = "end",
					k.button{key = "apply_setup", label = "Apply setup to project", dense = true, disabled = not preset,
						on_press = preset and deck.act("setup_template_apply", {template_id = preset, project_id = pr.id, mode = "pinned"}) or nil}}} or false},
		ui.separator{key = "footer_line"},
		k.toolbar{key = "actions", label = "Launch", justify = "end", wrap = false, pad = compact and {8, 0} or {12, 20},
			k.button{key = "cancel", label = "Cancel", intent = "quiet", on_press = cancel},
			k.button{key = "start", label = verb, intent = "primary", w = compact and "grow" or "fit", max_w = 360, disabled = not enabled, on_press = start,
				hide_label = compact, clip = not compact, compact and ui.text{key = "verb", verb, weight = "semibold", tone = "on_accent", wrap = true} or false}}}
end

local function detail(p, st, pr, compact)
	if not pr then return p.has_projects and k.feedback{key = "empty", label = "Choose an available project", detail = "Try a different search or filter."} or false end
	local rows, n, first = {}, 0, nil
	local function heading(key, title)
		rows[#rows + 1] = ui.text{key = key, title, size = "caption", weight = "medium", fg = "text_secondary", pad = {8, 8, 0, 8}}
	end
	local function copy(x)
		local harness = x.harness or x.agent or "pi"
		return (x.title or "") ~= "" and x.title or "Untitled session", NAMES[harness] or harness
	end
	local function session(x, open)
		local title, harness = copy(x)
		if pr.all then harness = (p.names[x.project or x.project_id] or "Project") .. " · " .. harness end
		local status = x.error and "error" or x.waiting and "waiting" or x.working and "working" or x.question and "question"
		local act = open and deck.act("focus_session", {session = x.id, reopen = true}) or deck.act("open_session", {project_id = x.project_id, pi_session_id = x.resume_id or x.id})
		local opts = not open and x.indexed and x.harness == "codex" and x.project_id ~= p.chat_id and {select = x.project_id} or nil
		if not x.gone then first = first or finish(act, opts) end
		local menu = not pr.all and not pr.remote and not x.gone and (not open or (x.pi_session_id or "") ~= "") and ui.intent("menu", {project = pr.id, session = x.id, open = open}) or nil
		local key = (open and "open:" or "resume:") .. x.id
		local agent = x.harness or x.agent or "pi"
		local icon = x.project == p.chat_id and "chat" or NAMES[agent] and "harness_" .. agent or "file_shell"
		local item = k.list_row{key = key, label = title, icon = open and icon or "clock", secondary = harness .. (open and " · Open" or x.gone and " · Missing" or " · Resume"),
			status = open and status and k.status{key = "status", state = status} or nil, on_context = menu, disabled = x.gone, on_press = not x.gone and finish(act, opts) or nil}
		-- An open session's glyph in its harness's colour (Chats: violet); the title keeps the text colour.
		local ink = open and (icon == "chat" and "purple" or BRAND[agent])
		if ink then item.fg, item[1][1].fg = ink, "text" end
		rows[#rows + 1] = ui.row{key = "row:" .. key, w = "grow", gap = 4, item,
			menu and k.icon_button{key = "more", icon = "more", label = "More actions for " .. title, on_press = menu} or false}
	end
	local items, query = {}, (st.session_filter or ""):lower()
	local function add(x)
		if query ~= "" then
			local title, harness = copy(x)
			if not matches(query, (title .. " " .. harness .. " " .. (p.names[x.project or x.project_id] or "")):lower()) then return end
		end
		items[#items + 1] = x
	end
	for _, x in ipairs(p.open) do
		if not x.home and (pr.all or x.project == pr.id) then n = n + 1; add(x) end
	end
	local options = not pr.all and launch(p, st, pr, n, compact)
	if p.creating then return options end
	local opened = #items
	local recent = {}
	for _, x in ipairs(p.history) do if (pr.all or x.project_id == pr.id) and (not x.hidden or p.show_hidden) then recent[#recent + 1] = x end end
	table.sort(recent, function(a, b)
		if (a.pinned == true) ~= (b.pinned == true) then return a.pinned == true end
		if a.pin_index and b.pin_index then return a.pin_index < b.pin_index end
		if p.sort == "name" then return (a.title or ""):lower() < (b.title or ""):lower() end
		if p.sort == "created" and a.created ~= b.created then return (a.created or "") > (b.created or "") end
		return (a.updated_ts or 0) > (b.updated_ts or 0)
	end)
	for _, x in ipairs(recent) do add(x) end
	local lo, hi, controls = page(#items, st.session_page, "session")
	if lo <= opened then heading("open_now", "Open now") end
	for i = lo, math.min(hi, opened) do session(items[i], true) end
	if hi > opened or hi == #items then heading("recent", "Recent sessions") end
	for i = math.max(lo, opened + 1), hi do session(items[i], false) end
	if not pr.all and pr.id ~= p.selected then
		rows[#rows + 1] = k.button{key = "load_recent", label = "Load recent sessions", on_press = ui.intent("project", {id = pr.id})}
	elseif #items == opened and hi == #items then
		rows[#rows + 1] = ui.text{key = "empty_history", query ~= "" and "No matching recent sessions" or "No recent sessions", fg = "text_secondary"}
	end
	if pr.all then
		return ui.focus_group{key = "history_list", nav = "vertical", grow = 1, w = "grow", pad = 12, gap = 8,
			ui.field{key = "history_filter", icon = "search", value = st.session_filter or "", placeholder = "All sessions and chats · title, project or harness",
				min_h = 32, w = "grow", bg = "bg_field", border = "line_strong", on_change = ui.intent("session_filter"), on_submit = first},
			controls, ui.scroll{key = "history_rows", grow = 1, gap = 4, table.unpack(rows)}}
	end
	return ui.scroll{key = "detail", grow = 1, w = "grow", pad = 16, gap = 8,
		destination(pr, compact), options,
		(#items > PAGE or query ~= "") and ui.field{key = "session_filter", icon = "search", value = st.session_filter or "", placeholder = "Find a session",
			min_h = 32, w = "grow", bg = "bg_field", border = "line_strong", on_change = ui.intent("session_filter"), on_submit = first} or false,
		controls, table.unpack(rows)}
end

-- The menu targets the row under the pointer, not the project that happens to be selected.
local function context_menu(p, st, m)
	m = m or st.menu
	if not m then return false end
	local items = {}
	local function item(key, label, act, opts)
		local args = opts or {}
		args.act = act
		local blocked = act and p.allowed[act.action] == false
		items[#items + 1] = k.menu_item{key = key, label = blocked and label .. p.note or label, disabled = blocked, on_press = not blocked and ui.intent("choose", args) or nil}
	end
	local pid = m.project
	local function moves(x, sid)
		if not x.pinned or not x.pin_index then return end
		for _, dir in ipairs({-1, 1}) do
			local at = x.pin_index + dir
			if at >= 0 and at < x.pin_count then
				item(dir < 0 and "move_up" or "move_down", dir < 0 and "Move up" or "Move down",
					deck.act("set_pinned", {project_id = not sid and pid or nil, pi_session_id = sid, pinned = true, index = at}))
			end
		end
	end
	local function matches_on_machines(pr, sid)
		for i, target in ipairs(pr.targets or {}) do if not target.continue_only then
			local remote = target.project_id
			if remote > 0 then
				item("remote:" .. remote, target.label, deck.act("select_project", {project_id = remote}), {create = remote, remote = target, source = pid})
			else
				items[#items + 1] = k.menu_item{key = "more:" .. i, label = target.label, disabled = true}
			end
		end end
		if not sid then return end
		for i, target in ipairs(pr.targets or {}) do
			if target.can_continue then
				item("continue:" .. target.project_id, target.label:gsub("^New session", "Continue this conversation"), deck.act("pi_handoff", {
					project_id = pid, pi_session_id = sid, to_project_id = target.project_id, run = target.run, folder = target.folder}), {close = true})
			elseif target.continue_only then
				items[#items + 1] = k.menu_item{key = "continue_more:" .. i, label = target.label, disabled = true}
			end
		end
	end
	if m.sort then
		for _, by in ipairs({"recent", "name", "created", "attention"}) do
			item(by, ({recent = "Recent activity", name = "Name", created = "Created", attention = "Needs you first"})[by],
				deck.act("set_sort", {section = "projects", by = by}))
		end
		item("show_hidden", p.show_hidden and "Hide hidden" or "Show hidden", deck.act("set_filter", {show_hidden = not p.show_hidden}))
		return k.menu{key = "project_sort", label = "Sort projects", w = 200, on_toggle = ui.intent("menu"), table.unpack(items)}
	elseif not m.session then
		local pr
		for _, x in ipairs(p.projects) do if x.id == pid then pr = x end end
		if not pr or pr.remote then return false end
		item("pin", pr.pinned and "Unpin" or "Pin", deck.act("set_pinned", {project_id = pid, pinned = not pr.pinned}))
		moves(pr)
		item("new", "New session", deck.act("select_project", {project_id = pid}), {create = pid})
		item("flags", "New session with flags…", deck.act("select_project", {project_id = pid}), {create = pid, flags = true})
		matches_on_machines(pr)
		for _, id in ipairs(ORDER) do
			local h = p.harness[id]
			if id ~= "pi" and h and h.installed then
				local label = "New " .. (id == "claude" and "Claude" or NAMES[id]) .. " tab"
				local accounts = h.accounts or {}
				if #accounts > 1 then
					for i, account in ipairs(accounts) do
						item("new:" .. id .. ":" .. i, label .. " · " .. account,
							deck.act("new_claude_tab", {project_id = pid, harness = id, account = account}), {close = true})
					end
				else
					item("new:" .. id, label, deck.act("new_claude_tab", {project_id = pid, harness = id}), {close = true})
				end
				item("flags:" .. id, label .. " with flags…", nil, {create = pid, flags = true, tab = id})
			end
		end
		item("job", "New job for this project…", nil, {job = pid})
		item("rename", "Rename…", nil, {rename = {project = pid, title = pr.name}})
		for _, by in ipairs({"recent", "name", "created", "attention"}) do
			item("sort:" .. by, "Sessions by " .. (by == "recent" and "recent activity" or by), deck.act("set_sort", {section = "sessions", by = by}))
		end
		item("reveal", "Reveal in Finder", deck.act("reveal", {project_id = pid}))
		item("copy_path", "Copy path", deck.act("copy_path", {project_id = pid}))
		item("hide", pr.hidden and "Show" or "Hide", deck.act("set_hidden", {project_id = pid, hidden = not pr.hidden}))
	else
		local x
		for _, s in ipairs(m.open and p.open or p.history) do if s.id == m.session and (s.project or s.project_id) == pid then x = s end end
		if not x then return false end
		local sid = m.open and x.pi_session_id or not m.open and (x.resume_id or x.id)
		if not sid or sid == "" then return false end
		local args = {project_id = pid, pi_session_id = sid}
		item("pin", x.pinned and "Unpin" or "Pin", deck.act("set_pinned", {pi_session_id = sid, pinned = not x.pinned}))
		moves(x, sid)
		if x.record or m.open and (x.agent == "claude" or x.pi_rename) then
			item("rename", "Rename…", nil, {rename = {sid = sid, title = x.title, pi = x.pi_rename}})
		end
		for _, pr in ipairs(p.projects) do if pr.id == pid then
			matches_on_machines(pr, (x.harness or x.agent or "pi") == "pi" and sid or nil)
		end end
		if p.allowed.session_info ~= false and (x.record or m.open or (x.harness or "pi") == "pi") then
			item("info", "Session info", deck.act("session_info", args), {info = {sid = sid, project = pid, seq = p.reply.seq or 0}})
			if x.transcript or (x.harness or x.agent or "pi") == "pi" then
				item("reveal", "Reveal in Finder", deck.act("reveal", args))
				item("copy_path", "Copy path", deck.act("copy_path", args))
			end
			item("copy_info", "Copy session info", deck.act("session_info", {project_id = pid, pi_session_id = sid, to = "clipboard"}))
			item("send", "Send to " .. p.agent, deck.act("session_info", {project_id = pid, pi_session_id = sid, to = "agent"}), {close = true})
		end
		item("hide", x.hidden and "Show" or "Hide", deck.act("set_hidden", {pi_session_id = sid, hidden = not x.hidden}))
	end
	return k.menu{label = m.session and "Session actions" or "Project actions", key = m.session and "session_menu" or "project_menu", w = 292, on_toggle = ui.intent("menu"), table.unpack(items)}
end

local function view(p, st, ctx, header, job)
	local compact = ctx.profile == "compact"
	if st.remote then
		-- A packed id can be reused after a reconnect. Never start work in a
		-- different project (or the first remaining row) after choosing a match.
		local valid = false
		for _, pr in ipairs(p.projects) do if pr.id == st.source then
			for _, target in ipairs(pr.targets or {}) do
				if not target.continue_only and target.project_id == st.remote.project_id and target.run == st.remote.run and target.folder == st.remote.folder then valid = true end
			end
		end end
		if not valid then return ui.row{key = "unavailable", gap = 8, pad = 12,
			ui.text{key = "message", "Machine or project changed. Choose the project again.", wrap = true},
			k.button{key = "cancel", label = "Cancel", on_press = ui.intent("create", {cancel = true})}} end
	end
	if header then
		p.embedded = true
		if st.renaming then
			return ui.column{key = "inline", k.dialog{key = "rename_form", label = "Rename project", w = 420, on_toggle = ui.intent("choose"),
				k.field{key = "rename_name", label = "Project name", value = st.renaming.title, on_change = ui.intent("rename_text"), on_submit = ui.intent("save")},
				footer = k.toolbar{key = "actions", label = "Rename project", justify = "end",
					k.button{key = "cancel", label = "Cancel", intent = "quiet", on_press = ui.intent("choose")},
					k.button{key = "rename_save", label = "Save", intent = "primary", on_press = ui.intent("save", {value = st.renaming.title})}}}}
		end
		if st.creating then
			for _, pr in ipairs(p.projects) do if pr.id == st.project then
				return k.dialog{key = "start", label = st.tab and "New tab" or "New session", w = 530, h = "grow", max_h = 540, on_toggle = ui.intent("create", {cancel = true}),
					launch(p, st, pr, 0, compact)}
			end end
		end
		return ui.column{key = "header", context_menu(p, st, {project = header})}
	end
	-- Adding a tab to an existing chat targets the session, never a new project session.
	local tab = (p.request.direct or (p.request.serial or 0) > st.consumed) and (p.request.id or ""):match("^new_%a+_tab_flags$")
	if tab and p.chat_tab then return launch(p, st, p.chat_tab, 0, compact) end
	p.create = ctx.placement == "new_session"
	local pr, list, filter = project_list(p, st, compact)
	p.compact_list = compact and list
	local content = detail(p, st, st.history and {all = true, name = "History", path = ""} or pr, compact)
	if p.creating then filter.on_submit = p.enter end
	if st.renaming then
		content = ui.column{key = "rename", w = "grow", pad = 16, gap = 12,
			k.field{key = "name", label = st.renaming.sid and "Session name" or "Project name", value = st.renaming.title,
				on_change = ui.intent("rename_text"), on_submit = ui.intent("save")},
			k.toolbar{key = "actions", label = "Rename", justify = "end",
				k.button{key = "cancel", label = "Cancel", intent = "quiet", on_press = ui.intent("choose")},
				k.button{key = "save", label = "Save", intent = "primary", on_press = ui.intent("save", {value = st.renaming.title})}}}
	elseif st.info then
		local info, data = st.info, p.reply.data
		local received = p.reply.command == "session_info" and p.reply.seq > info.seq and data and data.id == info.sid
		local function send(to) return ui.intent("choose", {act = deck.act("session_info", {project_id = info.project, pi_session_id = info.sid, to = to}), close = to == "agent"}) end
		content = ui.scroll{key = "session_info", grow = 1, pad = 16, gap = 12,
			ui.text{key = "facts", received and data.text or p.reply.error or "Loading…", wrap = true},
			received and k.button{key = "copy_info", label = "Copy session info", on_press = send("clipboard")} or false,
			received and k.button{key = "send", label = "Send to " .. p.agent, on_press = send("agent")} or false,
			k.button{key = "back", label = "Back", on_press = ui.intent("choose")}}
	end
	if compact and p.creating and not st.renaming and not st.info then
		-- Keep dismissal and Start outside the phone's single vertical scroll area.
		return ui.column{key = "body", h = "grow", content, context_menu(p, st), job}
	end
	return (compact and ui.scroll or ui.row){key = "body", h = "grow", list, ui.separator{key = "divide"}, content, context_menu(p, st), job}
end

local job_serial = 0
local function reset_pages(st)
	st.project_page, st.session_page, st.session_filter = nil, nil, nil
end

return ui.component{
	id = "deckhand.picker",
	state = {schema = 1, defaults = defaults, persist = {"last"},
		retain = {"scope", "filter", "project", "project_page", "session_filter", "session_page", "creating", "consumed",
			"harness", "account", "preset", "preset_project", "flags_open", "flags"}},
	-- Keep the view lazy until the placement and its state are known. A
	-- dismissed Bridge menu leaves only an inert node, with no subscriptions.
	select = function(v) return v end,
	render = function(v, st, ctx)
		local launch_id, revision = ctx.placement:match("^remote:(%d+):([%w%-]+):")
		if launch_id and st.creating == false then return ui.row{key = "closed", hidden = true} end
		local header = tonumber(launch_id or ctx.placement:match("^project:(%d+):"))
		local job = st.job and ui.use("deckhand.job_sheet", {key = "for:" .. st.job .. ":" .. st.seq}) or false
		if header then
			if job then return ui.column{key = "job", job} end
			if st.dismissed and not st.creating and not st.renaming then return ui.row{key = "closed", hidden = true} end
		end
		local status = not header and v.status or {}
		local reply = (v.window or {}).last_result or {}
		local r = not header and (v.window or {}).request or {}
		if status.focus_widget == "picker" and status.focus_target then r = {id = status.focus_target, direct = true} end
		local request = r.id == "new_session_flags" or (r.id or ""):match("^new_%a+_tab_flags$")
		if status.focus_widget ~= "picker" and request then defaults.consumed = r.serial or 0 end
		if ctx.placement == "idle" then return ui.row{key = "closed", hidden = true} end
		local ws, ss = v.workspaces or {}, not header and v.sessions or {}
		local requested = request and (r.direct or (r.serial or 0) > st.consumed)
		local creating = not header and not st.history and (st.creating or (ctx.placement == "new_session" and st.creating == nil) or requested)
		local library = not header and not creating and v.library or {}
		local p = {projects = {}, names = {}, duplicates = {}, browsing = ctx.placement == "picker" and not st.creating and not requested, seq = reply.seq or 0, jobs = {}, harness = {}, selected = ws.selected, session_project = status.session_project,
			request = request and r or {}, session = status.current_session or ss.current or 0,
			templates = (st.creating or request or ctx.placement == "new_session") and ((v.tools or {}).templates or {}).items or {},
			open = ss.open or {}, history = {}, project_sort = ws.sort, sort = ss.sort, show_hidden = ss.show_hidden,
			templates_allowed = (v.settings or {}).can_manage_tools == true, allowed = ws.allowed or {},
			note = " · at your Mac · " .. (status.host_name or ws.host or "Deckhand host"), agent = ss.agent_name or "Atlas", reply = reply.command == "session_info" and reply or {}}
		local machines, branches, names = {}, library.branches or {}, {}
		local active_branches = {}
		for _, w in ipairs(not header and (v.files or {}).worktrees or {}) do if w.path then active_branches[w.path] = w.branch end end
		p.known = (v.settings or {}).harnesses ~= nil
		for _, h in ipairs((v.settings or {}).harnesses or {}) do p.harness[h.id] = h end
		local last = (st.last or {}).harness or (v.settings or {}).last_harness
		if p.harness[last] and p.harness[last].installed then p.default = last
		else for _, id in ipairs(ORDER) do if p.harness[id] and p.harness[id].installed then p.default = id; break end end end
		local remote_harnesses = {}
		for _, m in ipairs(ws.machines or {}) do
			machines[m.no] = m.name
			if m.harnesses then
				local installed = {}
				for id, ok in pairs(m.harnesses) do if ok then installed[id] = {installed = true} end end
				remote_harnesses[m.no] = installed
			end
		end
		for _, j in ipairs(not header and not creating and not st.history and (v.jobs or {}).items or {}) do if j.owner_project then p.jobs[j.owner_project] = (p.jobs[j.owner_project] or 0) + 1 end end
		p.can_forget_missing = ws.can_forget_missing
		local current = status.session_project
		if ctx.placement == "new_session" and (current or 0) == 0 then
			for _, x in ipairs(p.open) do if x.id == ss.current and not x.home then current = x.project end end
		end
		for i, x in ipairs(ws.items or {}) do
			local name = (x.name or "") ~= "" and x.name or x.label or "Project"
			local remote = (x.machine or 0) ~= 0
			local host = remote and "on " .. (machines[x.machine] or "Remote") or ws.host or "This Mac"
			local branch = x.branch or active_branches[x.cwd] or branches[tostring(x.id)] or (x.repo and "Repository" or "Folder")
			p.names[x.id] = (x.group == "chats" and "Chats" or name) .. " · " .. host
			if x.group == "chats" then
				if not remote then p.chat_id = x.id end
				if x.id == p.session_project then p.chat_tab = {id = x.id, name = "Chats", host = host, path = x.cwd or "", missing = x.missing} end
			else
				if ctx.placement == "new_session" and not x.missing and (x.id == ws.selected or not p.initial and x.id == current) then p.initial = x.id end
				p.has_projects = true
				if names[name] then p.duplicates[name] = true end
				names[name] = true
			end
			-- A hidden project with open sessions still has a Bridge menu (Show).
			local listed = k.project_listed(x, p.show_hidden)
			if x.group ~= "chats" and (header == x.id or listed or ctx.placement == "new_session" and x.id == ws.selected) then
				-- Older selectors have no core order: keep their selected, pinned, then listed order.
				local rank = x.rank or (#ws.items + i)
				if not ws.sort and not x.rank then rank = x.id == ws.selected and 0 or x.pinned and i or rank end
				p.projects[#p.projects + 1] = {id = x.id, rank = rank, name = k.project_name(x), path = x.cwd or "", host = host, branch = branch, remote = remote, harnesses = remote_harnesses[x.machine], missing = x.missing, revision = x.launch_revision,
					pinned = x.pinned == true, pin_index = x.pin_index, pin_count = x.pin_count, targets = x.targets, hidden = x.hidden, search = table.concat({name, x.cwd or "", host, branch}, " "):lower()}
			end
		end
		if launch_id then
			p.embedded, p.create = true, true
			local cancel = ui.intent("create", {cancel = true})
			for _, pr in ipairs(p.projects) do if pr.id == header and pr.revision == revision then
				return k.dialog{key = "remote_start", label = "New session", w = 530, h = "grow", max_h = 540,
					on_toggle = cancel, launch(p, st, pr, 0, ctx.profile == "compact")}
			end end
			return k.dialog{key = "unavailable", label = "Machine or project changed", w = 390, on_toggle = cancel,
				ui.text{key = "message", "Choose the project again.", wrap = true}, k.button{key = "cancel", label = "Cancel", on_press = cancel}}
		end
		if not creating then
			local seen = {}
			for _, x in ipairs(p.open) do if x.pi_session_id then seen[x.pi_session_id] = true end end
			for _, list in ipairs({ss.history or {}, st.history and ss.chat_history or {}, library.history or {}}) do
				for _, x in ipairs(list) do
					if not seen[x.id] and (st.history or x.project_id ~= p.chat_id) then
						seen[x.id] = true
						p.history[#p.history + 1] = x
					end
				end
			end
		end
		table.sort(p.projects, function(a, b) return a.rank < b.rank end)
		return view(p, st, ctx, header, job)
	end,
	intents = {
		menu = function(st, a)
			st.menu, st.job, st.dismissed = (a.sort or a.project) and a or nil, nil, true
		end,
		rename_text = function(st, a) st.renaming.title = a.value or "" end,
		choose = function(st, a)
			st.menu, st.renaming, st.info, st.dismissed = nil, a.rename, a.info, true
			if a.job then job_serial = job_serial + 1 end
			st.job, st.seq = a.job, job_serial
			if a.create then
				reset_pages(st)
				st.project, st.creating, st.flags_open = a.create, true, a.flags == true
				st.tab, st.account, st.flags, st.open = a.tab, nil, "", nil
				st.remote, st.source = a.remote, a.source
				if a.remote then st.scope, st.filter, st.harness = "All", "", "pi" end
			end
			if a.close then deck.actions.dispatch(deck.act("set_focus", {widget = ""})) end
			if a.act then deck.actions.dispatch(a.act) end
		end,
		save = function(st, a)
			local r = st.renaming
			st.renaming = nil
			deck.actions.dispatch(r.pi and deck.act("pi_rename", {pi_session_id = r.sid, name = a.value or ""})
				or r.sid and deck.act("claude_rename", {claude_session_id = r.sid, title = a.value or ""})
				or deck.act("rename_project", {project_id = r.project, name = a.value or ""}))
		end,
		create = function(st, a) st.creating, st.flags_open, st.tab, st.remote, st.open = not a.cancel, false, nil, nil, nil end,
		clear = function(st) st.filter, st.scope = "", "All"; reset_pages(st) end,
		filter = function(st, a) st.filter = a.value or ""; reset_pages(st) end,
		scope = function(st, a) st.scope = a.id; reset_pages(st) end,
		project_page = function(st, a) reset_pages(st); st.project_page = a.index end,
		history = function(st) st.history = not st.history; reset_pages(st) end,
		session_filter = function(st, a) st.session_filter, st.session_page = a.value or "", nil end,
		session_page = function(st, a) st.session_page = a.index end,
		project = function(st, a)
			st.history = false
			reset_pages(st)
			st.project, st.info, st.renaming, st.tab, st.remote, st.open = a.id, nil, nil, nil, nil, nil
			deck.actions.dispatch(deck.act("select_project", {project_id = a.id}))
		end,
		harness = function(st, a) st.harness, st.account, st.preset, st.flags, st.open = a.id, nil, nil, "", nil end,
		account = function(st, a) st.account, st.open = a.name, nil end,
		preset = function(st, a) st.preset, st.preset_project, st.open = a.id, a.project, nil end,
		open = function(st, a) st.open = st.open ~= a.id and a.id or nil end,
		flags_toggle = function(st) st.flags_open = not st.flags_open end,
		flags = function(st, a) st.flags = a.value or "" end,
		run = function(st, a)
			if a.act and (a.act.action == "new_chat" or a.act.action == "new_claude_session") then
				st.last = {harness = a.act.args.harness or "pi", account = a.act.args.account, project = a.project}
			end
			if a.embedded then st.creating, st.tab, st.remote = false, nil, nil end
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			if a.select then deck.actions.dispatch(deck.act("select_project", {project_id = a.select})) end
			if a.act then deck.actions.dispatch(a.act) end
		end,
	},
}
