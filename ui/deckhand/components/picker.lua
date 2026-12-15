-- The shared Start work / Projects library. Selecting a project refreshes the
-- core's transcript list. Never resume by path or launch into a filtered-out row.
local NAMES = {pi = "pi", claude = "Claude Code", codex = "Codex", agy = "Antigravity", copilot = "Copilot"}
local ORDER = {"pi", "claude", "codex", "agy", "copilot"}
local PAGE = 60
local COLORS = {"hi", "purple", "green", "dock_accent", "warm"}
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

local function tile(pr, size)
	-- Take two whole characters, including non-ASCII project names.
	local initials = pr.name:match("^.[\128-\191]*.?[\128-\191]*") or "?"
	return ui.row{key = "tile", w = size, h = size, align = "center", justify = "center", radius = "radius.md", bg = "sel",
		ui.text{key = "initials", initials:upper(), fg = COLORS[(pr.id - 1) % #COLORS + 1], weight = "semibold"}}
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
	local controls = pages > 1 and ui.row{key = section .. "_pages", gap = 6, align = "center",
		ui.button{key = section .. "_prev", label = "Previous", h = 25, disabled = at == 1,
			on_press = at > 1 and ui.intent(section .. "_page", {index = at - 1}) or nil},
		ui.text{key = "page", at .. " / " .. pages, tone = "muted", w = "grow"},
		ui.button{key = section .. "_next", label = "Next", h = 25, disabled = at == pages,
			on_press = at < pages and ui.intent(section .. "_page", {index = at + 1}) or nil}} or false
	return (at - 1) * PAGE + 1, math.min(count, at * PAGE), controls
end

local function project_list(p, st, compact)
	local list, rows, pills = {}, {}, {}
	local selected, chosen, selected_page = st.project or p.selected, nil, nil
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
		rows[#rows + 1] = ui.row{key = "row:" .. x.id, align = "center", bg = active and "sel" or nil, radius = "radius.md",
			ui.button{key = "project:" .. x.id, w = "grow", h = 50, pad = {0, 7}, selected = active, bg = active and "sel" or nil,
				on_context = not x.remote and ui.intent("menu", {project = x.id}) or nil,
				disabled = x.missing, on_press = not x.missing and ui.intent("project", {id = x.id}) or nil,
				tile(x, 28), ui.column{key = "copy", gap = 3, w = "grow",
					ui.text{key = "name", x.name, clip = true},
					ui.text{key = "subtitle", x.missing and "Folder missing" or x.host .. " · " .. x.branch, clip = true, tone = "muted"}}},
			compact and not x.remote and ui.button{key = "more:" .. x.id, label = "…", focus_order = -1, pad = {0, 6},
				on_press = ui.intent("menu", {project = x.id})} or false,
			ui.button{key = "pin:" .. x.id, focus_order = -1, label = x.pinned and "★" or "☆", pad = {0, 6}, fg = x.pinned and "hi" or "muted",
				on_press = deck.act("set_pinned", {project_id = x.id, pinned = not x.pinned})}}
	end
	for i, scope in ipairs({"All", "Pinned", "Remote"}) do
		pills[i] = ui.button{key = scope, label = scope, focus_order = -1, selected = st.scope == scope, h = 25, pad = {0, 6},
			bg = st.scope == scope and "sel" or nil, on_press = ui.intent("scope", {id = scope})}
	end
	pills[4], pills[5] = ui.spacer{key = "gap", w = "grow"}, ui.text{key = "count", tostring(#list), tone = "muted"}
	pills[6] = ui.button{key = "history", label = "History", h = 25, pad = {0, 5}, selected = st.history, focus_order = -1,
		fg = st.history and "hi" or "muted", on_press = ui.intent("history")}
	pills[7] = ui.button{key = "sort", icon = "sort", focus_order = -1, h = 25, pad = {0, 4}, on_press = ui.intent("menu", {sort = true}),
		ui.tooltip{key = "tip", "Sort projects: " .. (p.project_sort or "recent")}}
	local filter = ui.field{key = "filter", icon = "search", value = st.filter, placeholder = "Project, branch or machine", h = 33, bg = "bg_field", border = "line",
		on_change = ui.intent("filter"), on_submit = chosen and ui.intent("project", {id = chosen.id}) or nil}
	return chosen, ui.focus_group{key = "projects", nav = "vertical", w = compact and "grow" or 348, h = compact and 215 or "grow", pad = {14, 12, 0, 12}, gap = 8, bg = "rail",
		filter,
		ui.row{key = "filters", gap = 4, table.unpack(pills)}, controls,
		#rows > 0 and ui.scroll{key = "list", grow = 1, gap = 2, table.unpack(rows)} or ui.text{key = "no_projects", "No matching projects", tone = "muted"}}, filter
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
	for _, name in ipairs(h and h.accounts or {}) do
		if name == (st.account or remembered.account) then account = name end
	end
	for _, key in ipairs(ORDER) do
		if harnesses[key] and harnesses[key].installed then
			local active = key == id
			tabs[#tabs + 1] = ui.tab{key = "harness:" .. key, label = NAMES[key], active = active, h = 27, pad = {0, 6},
				bg = active and "sel" or "rail", fg = active and "hi" or "muted", disabled = tab ~= nil and key ~= tab,
				on_press = ui.intent("harness", {id = key})}
		end
	end
	for i, a in ipairs(h and h.accounts or {}) do
		accounts[i] = ui.button{key = "account:" .. i, label = a, h = 26, selected = (account or h.chosen) == a, on_press = ui.intent("account", {name = a})}
	end
	for _, template in ipairs(p.templates) do
		if not tab and not pr.remote and template.harness == id then
			if p.templates_allowed and template.id == (st.preset_project == pr.id and st.preset or (remembered.project == pr.id and remembered.preset)) then preset = template.id end
			presets[#presets + 1] = ui.button{key = "preset:" .. template.id, label = template.name, selected = preset == template.id, disabled = not p.templates_allowed,
				on_press = ui.intent("preset", {id = template.id, selected = preset == template.id, project = pr.id})}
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
	local start = enabled and finish(go, {project = pr.id, embedded = p.embedded, select = not tab and pr.id ~= p.selected and pr.id or nil,
		preset = creating and preset or nil}) or nil
	if creating then p.enter, p.creating = start, true end
	local function mode(key, title, to, icon)
		return ui.button{key = key, label = title, icon = icon, border = "line", h = 30, pad = {0, 7}, on_press = finish(
			deck.act("set_left_tab", {tab = to, keep_layout = true}), {select = pr.id})}
	end
	return ui.column{key = "launch", gap = 11, pad = 14, border = "line", radius = "radius.lg", bg = "pop",
		pr == p.chat_tab and ui.text{key = "chat", "Add a tab to this chat", weight = "semibold"} or
		ui.row{key = "branch", gap = 6, ui.icon{key = "icon", name = "branch", fg = "hi"},
			ui.text{key = "name", pr.branch, w = "grow", clip = true}, ui.text{key = "count", n .. " open", tone = "muted"}},
		not creating and ui.row{key = "modes", gap = 7, wrap = compact or direct,
			ui.button{key = "create", label = "New session", h = 30, weight = "semibold",
				bg = "hi", fg = "text_on_accent", on_press = direct and start or ui.intent("create")},
			direct and ui.button{key = "options", label = "Options…", h = 30, pad = {0, 5}, on_press = ui.intent("create")} or false,
			mode("ide", "IDE", "files", "file_code"),
			mode("jobs", "Jobs · " .. (p.jobs[pr.id] or 0), "jobs", "clock"),
			mode("tools", "Tools", "tools", "deck")} or false,
		not creating and ui.text{key = "hint", "Sessions, IDE and Jobs share this project. Browsing here leaves your desk unchanged.", tone = "muted", wrap = true} or false,
		creating and ui.row{key = "actions", gap = 6, wrap = compact,
			ui.button{key = "start", label = tab and "New " .. NAMES[id] .. " tab" or "Start in " .. pr.name, h = 30, max_w = 220, clip = true, weight = "semibold",
				bg = enabled and "hi" or "sel", fg = enabled and "text_on_accent" or "muted", disabled = not enabled, on_press = start},
			requested == "" and ui.button{key = "flags_toggle", label = "Flags…", h = 27, fg = "hi", pad = {0, 4}, on_press = ui.intent("flags_toggle")} or false,
			requested == "" and ui.button{key = "cancel", label = "Cancel", h = 27, on_press = ui.intent("create", {cancel = true})} or false} or false,
		creating and (compact and ui.row or ui.tabs){key = "harnesses", label = "Primary terminal", gap = 4, wrap = compact, table.unpack(tabs)} or false,
		creating and missing and ui.text{key = "missing", NAMES[id] .. " is not installed", tone = "waiting"} or false,
		creating and #accounts > 1 and ui.row{key = "accounts", gap = 4, wrap = true, table.unpack(accounts)} or false,
		creating and #presets > 0 and ui.row{key = "presets", gap = 4, wrap = true, ui.text{key = "hint", "Apply setup to project" .. (p.templates_allowed and "" or p.note), tone = "muted"}, table.unpack(presets)} or false,
		flags and ui.field{key = "flags", value = st.flags, placeholder = "Extra flags · saved defaults apply automatically", h = 30, bg = "bg_field",
			on_change = ui.intent("flags"), on_submit = start} or false,
		not argv and ui.text{key = "invalid", "Finish the quote or escape before starting", tone = "waiting"} or false}
end

local function detail(p, st, pr, compact)
	if not pr then return ui.text{key = "empty", "Try a different search or filter.", pad = 18, tone = "muted"} end
	local rows, n, first = {}, 0, nil
	local path = pr.path:gsub("^/Users/[^/]+/", "~/")
	if #path > 56 then path = path:gsub("^.*(/[^/]+/[^/]+/[^/]+)$", "…%1") end
	local function heading(key, title) rows[#rows + 1] = ui.text{key = key, title, pad = {12, 0, 2, 0}, weight = "semibold", tone = "muted"} end
	local function copy(x)
		local harness = x.harness or x.agent or "pi"
		return (x.title or "") ~= "" and x.title or "Untitled session", NAMES[harness] or harness
	end
	local function session(x, open)
		local title, harness = copy(x)
		if pr.all then harness = (p.names[x.project or x.project_id] or "Project") .. " · " .. harness end
		local status = open and ((x.waiting or x.question) and "Needs you" or x.working and "Working" or "Ready") or "Previous conversation"
		local act = open and deck.act("focus_session", {session = x.id}) or deck.act("open_session", {project_id = x.project_id, pi_session_id = x.resume_id or x.id})
		local opts = not open and x.indexed and x.harness == "codex" and x.project_id ~= p.chat_id and {select = x.project_id} or nil
		if not x.gone then first = first or finish(act, opts) end
		rows[#rows + 1] = ui.button{key = (open and "open:" or "resume:") .. x.id, icon = "clock", fg = open and "green" or "muted", h = 50, w = "grow",
			on_context = not pr.all and not pr.remote and not x.gone and ui.intent("menu", {project = pr.id, session = x.id, open = open}) or nil,
			disabled = x.gone, on_press = not x.gone and finish(act, opts) or nil,
			ui.column{key = "copy", w = "grow", gap = 3,
				ui.text{key = "name", title, clip = true, fg = "fg"}, ui.text{key = "subtitle", harness .. " · " .. status, clip = true, tone = "muted"}},
			ui.text{key = "action", open and "Open" or x.gone and "Missing" or "Resume", fg = open and "hi" or "muted"}}
		rows[#rows + 1] = ui.separator{key = "line:" .. #rows}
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
	if lo <= opened then heading("open_now", "OPEN NOW") end
	for i = lo, math.min(hi, opened) do session(items[i], true) end
	if hi > opened or hi == #items then heading("recent", "RECENT SESSIONS") end
	for i = math.max(lo, opened + 1), hi do session(items[i], false) end
	if not pr.all and pr.id ~= p.selected then
		rows[#rows + 1] = ui.button{key = "load_recent", label = "Load recent sessions", fg = "hi", on_press = ui.intent("project", {id = pr.id})}
	elseif #items == opened and hi == #items then
		rows[#rows + 1] = ui.text{key = "empty_history", query ~= "" and "No matching recent sessions" or "No recent sessions", tone = "muted"}
	end
	if pr.all then
		return ui.focus_group{key = "history_list", nav = "vertical", grow = 1, w = "grow", pad = compact and 8 or 18, gap = 8,
			ui.field{key = "history_filter", icon = "search", value = st.session_filter or "", placeholder = "All sessions and chats · title, project or harness",
				h = 33, w = "grow", bg = "bg_field", border = "line", on_change = ui.intent("session_filter"), on_submit = first},
			controls, ui.scroll{key = "history_rows", grow = 1, gap = 5, table.unpack(rows)}}
	end
	return ui.scroll{key = "detail", grow = 1, w = "grow", pad = compact and 8 or 22, gap = 7,
		ui.row{key = "project", gap = 10, h = 48, tile(pr, 40),
			ui.column{key = "copy", gap = 4, w = "grow", ui.text{key = "name", pr.name, weight = "semibold", clip = true},
				ui.text{key = "path", pr.host .. (path ~= "" and " · " .. path or ""), clip = true, tone = "muted"}}},
		launch(p, st, pr, n, compact),
		(#items > PAGE or query ~= "") and ui.field{key = "session_filter", icon = "search", value = st.session_filter or "", placeholder = "Find a session",
			h = 33, w = "grow", bg = "bg_field", border = "line", on_change = ui.intent("session_filter"), on_submit = first} or false,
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
		items[#items + 1] = ui.menu_item{key = key, label = blocked and label .. p.note or label, disabled = blocked, on_press = not blocked and ui.intent("choose", args) or nil}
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
				items[#items + 1] = ui.menu_item{key = "more:" .. i, label = target.label, disabled = true}
			end
		end end
		if not sid then return end
		for i, target in ipairs(pr.targets or {}) do
			if target.can_continue then
				item("continue:" .. target.project_id, target.label:gsub("^New session", "Continue this conversation"), deck.act("pi_handoff", {
					project_id = pid, pi_session_id = sid, to_project_id = target.project_id, run = target.run, folder = target.folder}), {close = true})
			elseif target.continue_only then
				items[#items + 1] = ui.menu_item{key = "continue_more:" .. i, label = target.label, disabled = true}
			end
		end
	end
	if m.sort then
		for _, by in ipairs({"recent", "name", "created", "attention"}) do
			item(by, ({recent = "Recent activity", name = "Name", created = "Created", attention = "Needs you first"})[by],
				deck.act("set_sort", {section = "projects", by = by}))
		end
		item("show_hidden", p.show_hidden and "Hide hidden" or "Show hidden", deck.act("set_filter", {show_hidden = not p.show_hidden}))
		return ui.menu{key = "project_sort", w = 200, on_toggle = ui.intent("menu"), table.unpack(items)}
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
	return ui.menu{key = m.session and "session_menu" or "project_menu", w = 292, on_toggle = ui.intent("menu"), table.unpack(items)}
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
			ui.button{key = "cancel", label = "Cancel", on_press = ui.intent("create", {cancel = true})}} end
	end
	if header then
		p.embedded = true
		if st.renaming then
			return ui.column{key = "inline", ui.row{key = "rename_form", gap = 4,
				ui.field{key = "rename_name", value = st.renaming.title, w = "grow", on_change = ui.intent("rename_text"), on_submit = ui.intent("save")},
				ui.button{key = "rename_save", label = "Save", on_press = ui.intent("save", {value = st.renaming.title})},
				ui.button{key = "cancel", label = "Cancel", on_press = ui.intent("choose")}}}
		end
		if st.creating then
			for _, pr in ipairs(p.projects) do if pr.id == st.project then
				return ui.dialog{key = "start", title = "Start in " .. pr.name, modal = true, w = 480, on_toggle = ui.intent("create", {cancel = true}),
					launch(p, st, pr, 0, compact)}
			end end
		end
		return ui.column{key = "header", context_menu(p, st, {project = header})}
	end
	-- Adding a tab to an existing chat targets the session, never a new project session.
	local tab = (p.request.direct or (p.request.serial or 0) > st.consumed) and (p.request.id or ""):match("^new_%a+_tab_flags$")
	if tab and p.chat_tab then return launch(p, st, p.chat_tab, 0, compact) end
	if not p.has_projects and not st.history then
		return ui.column{key = "empty", pad = 24, gap = 8,
			ui.text{key = "title", "Project sessions need a folder", weight = "semibold"},
			ui.text{key = "hint", "Add a project folder, or start a chat without one.", wrap = true, tone = "muted"},
			ui.button{key = "history", label = "History", on_press = ui.intent("history")}}
	end
	p.create = ctx.placement == "new_session" or ctx.placement == "choose"
	local pr, list, filter = project_list(p, st, compact)
	local content = detail(p, st, st.history and {all = true, name = "History", path = ""} or pr, compact)
	if p.creating then filter.on_submit = p.enter end
	if st.renaming then
		content = ui.column{key = "rename", w = "grow", pad = 16, gap = 10,
			ui.text{key = "title", st.renaming.sid and "Rename session" or "Rename project", weight = "semibold"},
			ui.field{key = "name", placeholder = st.renaming.title, bg = "bg_field", on_submit = ui.intent("save")},
			ui.button{key = "cancel", label = "Cancel", on_press = ui.intent("choose")}}
	elseif st.info then
		local info, data = st.info, p.reply.data
		local received = p.reply.command == "session_info" and p.reply.seq > info.seq and data and data.id == info.sid
		local function send(to) return ui.intent("choose", {act = deck.act("session_info", {project_id = info.project, pi_session_id = info.sid, to = to}), close = to == "agent"}) end
		content = ui.scroll{key = "session_info", grow = 1, pad = 16, gap = 10,
			ui.text{key = "facts", received and data.text or p.reply.error or "Loading…", wrap = true},
			received and ui.button{key = "copy_info", label = "Copy session info", on_press = send("clipboard")} or false,
			received and ui.button{key = "send", label = "Send to " .. p.agent, on_press = send("agent")} or false,
			ui.button{key = "back", label = "Back", on_press = ui.intent("choose")}}
	end
	return (compact and ui.column or ui.row){key = "body", h = compact and 540 or 586, list, ui.separator{key = "divide"}, content, context_menu(p, st), job}
end

local job_serial = 0
local function reset_pages(st)
	st.project_page, st.session_page, st.session_filter = nil, nil, nil
end

return ui.component{
	id = "deckhand.picker",
	state = {schema = 1, defaults = defaults, persist = {"last"},
		retain = {"scope", "filter", "project", "project_page", "session_filter", "session_page", "creating", "consumed",
			"harness", "account", "preset", "flags_open", "flags"}},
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
		local ws, ss = v.workspaces or {}, not header and v.sessions or {}
		local library = not header and v.library or {}
		local p = {projects = {}, names = {}, seq = reply.seq or 0, jobs = {}, harness = {}, selected = ws.selected, session_project = status.session_project,
			request = request and r or {}, session = status.current_session or ss.current or 0,
			templates = (st.creating or request or ctx.placement == "new_session" or ctx.placement == "choose") and ((v.tools or {}).templates or {}).items or {},
			open = ss.open or {}, history = {}, project_sort = ws.sort, sort = ss.sort, show_hidden = ss.show_hidden,
			templates_allowed = (v.settings or {}).can_manage_tools ~= false, allowed = ws.allowed or {},
			note = " · at your Mac · " .. (status.host_name or ws.host or "Deckhand host"), agent = ss.agent_name or "Atlas", reply = reply.command == "session_info" and reply or {}}
		local machines, branches = {}, library.branches or {}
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
		for _, j in ipairs(not header and not st.history and (v.jobs or {}).items or {}) do if j.owner_project then p.jobs[j.owner_project] = (p.jobs[j.owner_project] or 0) + 1 end end
		for i, x in ipairs(ws.items or {}) do
			local name = (x.name or "") ~= "" and x.name or x.label or "Project"
			local remote = (x.machine or 0) ~= 0
			local host = remote and "on " .. (machines[x.machine] or "Remote") or ws.host or "This Mac"
			local branch = x.branch or active_branches[x.cwd] or branches[tostring(x.id)] or (x.repo and "Repository" or "Folder")
			p.names[x.id] = x.group == "chats" and "Chats" or name
			if x.group == "chats" then
				if not remote then p.chat_id = x.id end
				if x.id == p.session_project then p.chat_tab = {id = x.id, missing = x.missing} end
			else
				p.has_projects = true
			end
			-- A hidden project with open sessions still has a Bridge menu (Show).
			local listed = (x.rank and x.rank > 0) or (not x.rank and (not x.hidden or p.show_hidden))
			if x.group ~= "chats" and (header == x.id or listed or ctx.placement == "new_session" and x.id == ws.selected) then
				-- Older selectors have no core order: keep their selected, pinned, then listed order.
				local rank = x.rank or (#ws.items + i)
				if not ws.sort and not x.rank then rank = x.id == ws.selected and 0 or x.pinned and i or rank end
				p.projects[#p.projects + 1] = {id = x.id, rank = rank, name = name, path = x.cwd or "", host = host, branch = branch, remote = remote, harnesses = remote_harnesses[x.machine], missing = x.missing, revision = x.launch_revision,
					pinned = x.pinned == true, pin_index = x.pin_index, pin_count = x.pin_count, targets = x.targets, hidden = x.hidden, search = table.concat({name, x.cwd or "", host, branch}, " "):lower()}
			end
		end
		if launch_id then
			p.embedded, p.create = true, true
			local cancel = ui.intent("create", {cancel = true})
			for _, pr in ipairs(p.projects) do if pr.id == header and pr.revision == revision then
				return ui.dialog{key = "remote_start", title = "Start in " .. pr.name .. " · " .. pr.host, modal = true, w = 480,
					on_toggle = cancel, launch(p, st, pr, 0, ctx.profile == "compact")}
			end end
			return ui.dialog{key = "unavailable", title = "Machine or project changed", modal = true, w = 390, on_toggle = cancel,
				ui.text{key = "message", "Choose the project again.", wrap = true}, ui.button{key = "cancel", label = "Cancel", on_press = cancel}}
		end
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
				st.tab, st.account, st.flags = a.tab, nil, ""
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
		create = function(st, a) st.creating, st.flags_open, st.tab, st.remote = not a.cancel, false, nil, nil end,
		filter = function(st, a) st.filter = a.value or ""; reset_pages(st) end,
		scope = function(st, a) st.scope = a.id; reset_pages(st) end,
		project_page = function(st, a) reset_pages(st); st.project_page = a.index end,
		history = function(st) st.history = not st.history; reset_pages(st) end,
		session_filter = function(st, a) st.session_filter, st.session_page = a.value or "", nil end,
		session_page = function(st, a) st.session_page = a.index end,
		project = function(st, a)
			st.history = false
			reset_pages(st)
			st.project, st.info, st.renaming, st.tab, st.remote = a.id, nil, nil, nil, nil
			deck.actions.dispatch(deck.act("select_project", {project_id = a.id}))
		end,
		harness = function(st, a) st.harness, st.account, st.preset, st.flags = a.id, nil, nil, "" end,
		account = function(st, a) st.account = a.name end,
		preset = function(st, a) st.preset, st.preset_project = a.selected and "" or a.id, a.project end,
		flags_toggle = function(st) st.flags_open = not st.flags_open end,
		flags = function(st, a) st.flags = a.value or "" end,
		run = function(st, a)
			if a.act and (a.act.action == "new_chat" or a.act.action == "new_claude_session") then
				st.last = {harness = a.act.args.harness or "pi", account = a.act.args.account, project = a.project, preset = a.preset}
			end
			if a.embedded then st.creating, st.tab, st.remote = false, nil, nil end
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			if a.select then deck.actions.dispatch(deck.act("select_project", {project_id = a.select})) end
			if a.preset then deck.actions.dispatch(deck.act("setup_template_apply", {template_id = a.preset, project_id = a.project, mode = "pinned"})) end
			if a.act then deck.actions.dispatch(a.act) end
		end,
	},
}
