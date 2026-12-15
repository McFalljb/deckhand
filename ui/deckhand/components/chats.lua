-- The Chats folder is a real project id for launch/resume, but never for select_project.
local PAGE = 60
local search_serial = 0
local SORTS = {recent = "Recent activity", name = "Name", created = "Created", attention = "Needs you first"}

local function priority(x)
	if x.waiting or x.question or x.error then return 3 end
	if x.unseen then return 2 end
	return x.working and 1 or 0
end
local NAMES = {pi = "pi", claude = "Claude Code", codex = "Codex", agy = "Antigravity", copilot = "Copilot"}

-- Only the local Chats folder supplies a launch target. No project selection,
-- worktree, template or per-session flags carry over from Start work.
local function launch(p, st, compact, inline)
	local id = st.harness or p.default
	local choices, accounts = {}, {}
	for _, key in ipairs({"pi", "claude", "codex", "agy", "copilot"}) do
		local h = p.harness[key]
		if h and h.installed then
			id = id or key
			choices[#choices + 1] = ui.button{key = "harness:" .. key, label = NAMES[key], h = 30, selected = key == id,
				bg = key == id and "sel" or "rail", fg = key == id and "hi" or "muted", on_press = ui.intent("harness", {id = key})}
		end
	end
	local h, account = p.harness[id], nil
	for _, name in ipairs(h and h.accounts or {}) do
		if name == (st.account or st.last and st.last.harness == id and st.last.account) then account = name end
	end
	for i, a in ipairs(h and h.accounts or {}) do
		accounts[i] = ui.button{key = "account:" .. i, label = a, selected = a == (account or h.chosen), on_press = ui.intent("account", {name = a})}
	end
	local go
	if p.available and h and h.installed then
		go = id == "pi" and deck.act("new_chat", {project_id = p.id}) or
			deck.act("new_claude_session", {project_id = p.id, harness = id, account = account})
	end
	local close = ui.intent("run")
	local body = ui.column{key = "chat_launch", gap = 14, pad = compact and 12 or 20,
		ui.row{key = "head", gap = 8,
			ui.icon{key = "icon", name = "chat", fg = "hi"},
			ui.text{key = "title", "New chat", weight = "semibold", w = "grow", role = "heading"},
			ui.button{key = "close", icon = "close", tone = "muted", on_press = close}},
		ui.text{key = "purpose", "Ask questions, research or plan outside a project.", wrap = true},
		ui.column{key = "folder", gap = 6, pad = 12, bg = "rail", radius = "radius.md",
			ui.text{key = "path", p.available and p.path or "Chats folder unavailable", clip = true, tone = p.available and "secondary" or "waiting"},
			ui.text{key = "instructions", "Chats has its own AGENTS.md. Its starter instructions ask agents to stay read-only by default.", wrap = true, tone = "muted"}},
		#choices > 0 and ui.row{key = "harnesses", gap = 4, wrap = true, table.unpack(choices)} or ui.text{key = "missing", "No chat agent installed", tone = "waiting"},
		#accounts > 1 and ui.row{key = "accounts", gap = 4, wrap = true, table.unpack(accounts)} or false,
		ui.button{key = "start", label = "Start chat", h = 32, bg = "hi", fg = "text_on_accent", weight = "semibold",
			disabled = not go, on_press = go and ui.intent("run", {act = go}) or nil}}
	if inline then return body end
	return ui.dialog{key = "chat_dialog", modal = true, w = compact and "grow" or 530, on_toggle = close, body}
end

local function view(p, st, ctx)
	local compact = ctx.profile == "compact"
	if ctx.placement == "chat_button" then
		-- Browsers have no native New chat action. Keep this dialog local to the button.
		return ui.column{key = "entry",
			ui.button{key = "new_chat", label = "New chat", icon = "chat", h = 32, bg = "hi", fg = "text_on_accent", on_press = ui.intent("create")},
			st.create and launch(p, st, compact) or false}
	end
	if st.create or ctx.placement == "new_chat" or ctx.placement == "chat_controls" then
		return launch(p, st, compact, ctx.placement == "chat_controls")
	end
	local items, rows, query, first = {}, {}, st.query:lower(), nil
	local function run(act) return ui.intent("run", {act = act}) end
	local function copy(x)
		local harness = x.harness or x.agent or "pi"
		return (x.title or "") ~= "" and x.title or "Untitled chat", NAMES[harness] or harness
	end
	local handles, hits, filters, available, seen = {}, {}, {}, {}, {}
	for _, x in ipairs(p.index) do if x.project_id == p.id then handles[x.id] = x.memory_id end end
	if st.serial and p.reply.ok and p.reply.command == "search_chats" and (p.reply.data or {}).serial == st.serial then
		for _, hit in ipairs((p.reply.data or {}).hits or {}) do if hit.session_id then hits[hit.session_id] = true end end
	end
	local function add(x)
		local sid = x.pi_session_id or x.id
		if x.indexed and seen[sid] then return end
		seen[sid] = true
		local harness = x.harness or x.agent or "pi"
		available[harness] = true
		if st.filter and st.filter ~= harness or x.hidden and not p.show_hidden then return end
		if query ~= "" and not hits[x.memory_id or handles[x.pi_session_id or x.id]] then
			local title, harness = copy(x)
			local text = (title .. " " .. harness):lower()
			for word in query:gmatch("%S+") do if not text:find(word, 1, true) then return end end
		end
		items[#items + 1] = x
	end
	for _, x in ipairs(p.open) do if p.id and not x.home and x.project == p.id then add(x) end end
	local opened = #items
	for _, x in ipairs(p.history) do if p.id and x.project_id == p.id then add(x) end end
	for _, x in ipairs(p.index) do if x.indexed and p.id and x.project_id == p.id then add(x) end end
	-- Pins keep their manual order. The selected order applies within each
	-- group (open, previous); sort before paging and keep ties stable.
	local order = {}
	for i, x in ipairs(items) do order[x] = i end
	table.sort(items, function(a, b)
		local open = order[a] <= opened
		if open ~= (order[b] <= opened) then return open end
		if a.pin_index ~= b.pin_index then return (a.pin_index or math.huge) < (b.pin_index or math.huge) end
		if p.sort == "name" then
			local x, y = copy(a):lower(), copy(b):lower()
			if x ~= y then return x < y end
		elseif p.sort == "created" then
			if open then return a.id > b.id end
			if a.created ~= b.created then return (a.created or "") > (b.created or "") end
		else
			if p.sort == "attention" and priority(a) ~= priority(b) then return priority(a) > priority(b) end
			local x, y = a.shown_at or a.updated_ts or 0, b.shown_at or b.updated_ts or 0
			if x ~= y then return x > y end
		end
		return order[a] < order[b]
	end)
	local function chip(id, label)
		local active = st.filter == id
		filters[#filters+1] = ui.button{key = "filter:" .. (id or "all"), label = label, selected = active, focus_order = -1, bg = active and "sel" or nil,
			fg = active and "hi" or "muted", h = 26, pad = {0, 6}, on_press = ui.intent("filter", {id = id})}
	end
	chip(nil, "All")
	for _, id in ipairs({"pi", "claude", "codex", "agy", "copilot"}) do if available[id] then chip(id, NAMES[id]) end end
	local sorts = {}
	for i, by in ipairs({"recent", "name", "created", "attention"}) do
		sorts[i] = ui.menu_item{key = by, label = SORTS[by], selected = p.sort == by, icon = p.sort == by and "check" or nil,
			on_press = ui.intent("sort", {by = by})}
	end
	sorts[#sorts+1] = ui.menu_item{key = "show_hidden", label = p.show_hidden and "Hide hidden" or "Show hidden",
		on_press = ui.intent("hidden", {show = not p.show_hidden})}
	local menu
	local pages = math.max(1, math.ceil(#items / PAGE))
	local page = math.min(st.page or 1, pages)
	for i = (page - 1) * PAGE + 1, math.min(#items, page * PAGE) do
		local x, open = items[i], i <= opened
		local title, harness = copy(x)
		local act = open and deck.act("focus_session", {session = x.id}) or
			deck.act("open_session", {project_id = x.project_id, pi_session_id = x.resume_id or x.id})
		if not x.gone then first = first or act end
		local status = open and ((x.waiting or x.question) and "Needs you" or x.working and "Working" or "Ready") or "Previous conversation"
		local sid = open and x.pi_session_id or not open and (x.resume_id or x.id)
		local more = ui.intent("menu", {id = x.id})
		if st.menu == x.id then
			local rename = x.record or open and (x.pi_rename or x.agent == "claude")
			menu = ui.menu{key = "chat_menu", on_toggle = ui.intent("menu"), w = 190,
				sid and sid ~= "" and rename and ui.menu_item{key = "rename", label = "Rename…", on_press = ui.intent("rename", {sid = sid, title = title, pi = x.pi_rename})} or false,
				sid and sid ~= "" and ui.menu_item{key = "hide", label = x.hidden and "Show" or "Hide", on_press = ui.intent("menu", {act = deck.act("set_hidden", {pi_session_id = sid, hidden = not x.hidden})})} or false,
				open and ui.menu_item{key = "close", label = "Close chat", on_press = ui.intent("menu", {act = deck.act("close_session", {session = x.id})})} or false}
		end
		rows[#rows + 1] = ui.row{key = "row:" .. x.id, gap = 4, align = "center",
			ui.button{key = (open and "open:" or "resume:") .. x.id, h = 56, w = "grow", icon = "clock",
				on_context = more, disabled = x.gone, on_press = not x.gone and run(act) or nil, fg = open and "green" or "muted",
				ui.column{key = "copy", gap = 3, w = "grow",
					ui.text{key = "name", title, fg = "fg", clip = true},
					ui.text{key = "info", harness .. " · " .. status, tone = "muted", clip = true}},
				ui.text{key = "action", open and "Open" or x.gone and "Missing" or "Resume", fg = open and "hi" or "muted"}},
			ui.button{key = "more:" .. x.id, label = "…", focus_order = -1, h = 34, pad = {0, 6}, on_press = more}}
	end
	return ui.dialog{key = "chats", w = compact and "grow" or 530, gap = 1, pad = 1, modal = true, on_toggle = ui.intent("run"),
		ui.row{key = "head", gap = 8, pad = {0, 16}, h = 48,
			ui.text{key = "title", "Chats", weight = "semibold", w = "grow", role = "heading"},
			ui.button{key = "sort", icon = "sort", label = SORTS[p.sort], tone = "muted", on_press = ui.intent("sort")},
			ui.button{key = "close", icon = "close", tone = "muted", on_press = ui.intent("run")}},
		st.sorting and ui.menu{key = "chat_sort", w = 200, on_toggle = ui.intent("sort"), table.unpack(sorts)} or false,
		menu or false,
		ui.separator{key = "line"},
		st.rename and ui.column{key = "rename_chat", gap = 8, pad = 14,
			ui.field{key = "chat_name", value = st.rename.title, w = "grow", on_submit = ui.intent("save")},
			ui.button{key = "cancel", label = "Cancel", on_press = ui.intent("rename")}} or
		ui.focus_group{key = "body", nav = "vertical", pad = compact and 12 or 22, gap = 14,
			ui.text{key = "subtitle", "Conversations outside your projects, with their own instructions in the Chats folder.", wrap = true, tone = "muted"},
			ui.field{key = "query", value = st.query, icon = "search", placeholder = "Search titles and indexed messages", h = 33, bg = "bg_field", border = "line", on_change = ui.intent("query", {project = p.id}), on_submit = first and run(first) or nil},
			ui.row{key = "filters", gap = 3, wrap = true, table.unpack(filters)},
			pages > 1 and ui.row{key = "pages", gap = 6, align = "center",
				ui.button{key = "prev", label = "Previous", h = 25, disabled = page == 1, on_press = page > 1 and ui.intent("page", {index = page - 1}) or nil},
				ui.text{key = "page", page .. " / " .. pages, tone = "muted", w = "grow"},
				ui.button{key = "next", label = "Next", h = 25, disabled = page == pages, on_press = page < pages and ui.intent("page", {index = page + 1}) or nil}} or false,
			#rows > 0 and ui.scroll{key = "list", max_h = (compact and 320 or 620) - (pages > 1 and 39 or 0), gap = 5, table.unpack(rows)} or ui.text{key = "empty", "No matching chats.", tone = "muted"}},
		ui.separator{key = "footer_line"},
		ui.row{key = "footer", h = 48, pad = {0, 14}, ui.text{key = "folder", p.path, clip = true, w = "grow", tone = "muted"},
			ui.button{key = "new_chat", label = "New chat", h = 30, bg = "hi", fg = "text_on_accent", weight = "semibold",
				disabled = not p.available, on_press = p.available and ui.intent("create") or nil}}}
end

return ui.component{
	id = "deckhand.chats",
	state = {schema = 1, defaults = {query = ""}, persist = {"last", "serial"}},
	select = function(v) return v end,
	render = function(v, st, ctx)
		if ctx.placement == "chat_button" and not st.create then return view({}, st, ctx) end
		local creating = st.create or ctx.placement == "new_chat" or ctx.placement == "chat_controls"
		local ss = not creating and v.sessions or {}
		local history = ss.chat_history or {}
		local id, path, available = nil, "Chats", false
		for _, x in ipairs((v.workspaces or {}).items or {}) do
			if x.group == "chats" and (x.machine or 0) == 0 then
				id, path, available = x.id, x.cwd or path, not x.missing and (x.id or 0) > 0
				break
			end
		end
		path = path:gsub("^/Users/[^/]+/", "~/")
		if #path > 48 then path = path:gsub("^~/.+(/[^/]+/[^/]+)$", "~/…%1") end
		local settings, harness = creating and v.settings or {}, {}
		for _, h in ipairs(settings.harnesses or {}) do harness[h.id] = h end
		local last = (st.last or {}).harness or settings.last_harness
		return view({history = history, index = not creating and (v.library or {}).history or {}, reply = not creating and (v.window or {}).last_result or {},
			show_hidden = st.show_hidden, sort = ss.chat_sort or "recent", open = ss.open or {}, id = id, path = path, available = available,
			harness = harness, default = harness[last] and harness[last].installed and last or nil}, st, ctx)
	end,
	intents = {
		sort = function(st, a)
			st.sorting = not st.sorting
			if a.by then
				st.page = nil
				deck.actions.dispatch(deck.act("set_sort", {section = "chats", by = a.by}))
			end
		end,
		create = function(st) st.create = true end,
		harness = function(st, a) st.harness, st.account = a.id, nil end,
		account = function(st, a) st.account = a.name end,
		filter = function(st, a) st.filter, st.page, st.menu = a.id, nil, nil end,
		menu = function(st, a)
			st.menu = a.id
			if a.act then deck.actions.dispatch(a.act) end
		end,
		hidden = function(st, a)
			st.sorting, st.show_hidden, st.page = false, a.show, nil
		end,
		rename = function(st, a) st.menu, st.rename = nil, a.sid and a or nil end,
		save = function(st, a)
			local r = st.rename
			st.rename = nil
			deck.actions.dispatch(r.pi and deck.act("pi_rename", {pi_session_id = r.sid, name = a.value or ""}) or
				deck.act("claude_rename", {claude_session_id = r.sid, title = a.value or ""}))
		end,
		query = function(st, a)
			-- The VM counter resets on reload, but outstanding replies survive it.
			search_serial = math.max(search_serial, st.serial or 0) + 1
			st.query, st.page, st.serial, st.menu = a.value or "", nil, search_serial, nil
			-- Both hosts debounce this effect. Clearing also cancels a pending read.
			if a.project then deck.actions.dispatch(deck.act("search_chats", {query = st.query, project_id = a.project, serial = st.serial})) end
		end,
		page = function(st, a) st.page = a.index end,
		run = function(st, a)
			if a.act and (a.act.action == "new_chat" or a.act.action == "new_claude_session") then
				st.last = {harness = a.act.args.harness or "pi", account = a.act.args.account}
			end
			st.create, st.harness, st.account, st.show_hidden = nil, nil, nil, nil
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			if a.act then deck.actions.dispatch(a.act) end
		end,
	},
}
