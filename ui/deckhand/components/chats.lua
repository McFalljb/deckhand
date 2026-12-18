-- The Chats folder is a real project id for launch/resume, but never for select_project.
local k = ui.kit
local PAGE = 60
local search_serial = 0
local SORTS = {recent = "Recent activity", name = "Name", created = "Created", attention = "Needs you first"}

local function priority(x)
	if x.waiting or x.question or x.error then return 3 end
	if x.unseen then return 2 end
	return x.working and 1 or 0
end
local NAMES = {pi = "pi", claude = "Claude Code", codex = "Codex", agy = "Antigravity", copilot = "Copilot"}

-- Harness brand colours (POLISH-V2.md Colour): the chosen harness's segment, name and glyph, in
-- its colour (pi's and Claude's logos always keep their own).
local BRAND = {pi = "running", claude = "warm", codex = "green", agy = "question", copilot = "purple"}
local function branded(segments, value)
	for _, b in ipairs(segments) do
		if BRAND[value] and type(b) == "table" and b.key == "harness:" .. value then b.fg = BRAND[value] end
	end
	return segments
end

-- Only the local Chats folder supplies a launch target. No project selection,
-- worktree, template or per-session flags carry over from Start work.
local function launch(p, st, compact)
	local id = st.harness or p.default
	local choices, accounts = {}, {}
	for _, key in ipairs({"pi", "claude", "codex", "agy", "copilot"}) do
		local h = p.harness[key]
		if h and h.installed then
			id = id or key
			choices[#choices + 1] = {key, NAMES[key], "harness:" .. key, icon = "harness_" .. key}
		end
	end
	local h, account, shown = p.harness[id], nil, nil
	for _, name in ipairs(h and h.accounts or {}) do
		if name == (st.account or st.last and st.last.harness == id and st.last.account) then account = name end
	end
	-- Options are positions: menu keys stay short (option:N) for any account name.
	for i, a in ipairs(h and h.accounts or {}) do
		accounts[i] = {i, a}
		if a == (account or h.chosen) then shown = i end
	end
	local go
	if p.available and h and h.installed then
		go = id == "pi" and deck.act("new_chat", {project_id = p.id}) or
			deck.act("new_claude_session", {project_id = p.id, harness = id, account = account})
	end
	local close = ui.intent("run")
	local body = ui.column{key = "chat_launch", gap = 0, w = "grow",
		ui.scroll{key = "choices", max_h = 380, gap = 16, pad = {4, 0, 16, 0},
			p.available and ui.column{key = "folder", w = "grow", gap = 2,
				ui.row{key = "copy", gap = 8, align = "center", wrap = true,
					ui.icon{key = "glyph", name = "chat", fg = "purple"}, -- the Chats area's colour (POLISH-V2.md Colour)
					ui.text{key = "label", "Chats", size = "title", weight = "medium", role = "heading"},
					-- a clip: a long host name (no spaces to wrap at) shortens instead of widening the dialog
					ui.column{key = "host_clip", clip = true, w = "grow", ui.text{key = "host", p.host, fg = "text_secondary", w = "100%", elide = "end"}}},
				ui.text{key = "value", p.path, fg = "text_secondary", elide = "middle", clip = not compact, wrap = compact, w = "grow"}}
				or k.feedback{key = "unavailable", kind = "unavailable", label = "Chats folder unavailable", detail = "Check the Chats folder in Settings on " .. p.host .. "."},
			k.group{key = "form",
				#choices > 0 and k.setting{key = "agent", label = "Harness", control = branded(k.segmented{key = "harnesses", label = "Harness", value = id, wrap = true, options = choices,
					action = function(v) return ui.intent("harness", {id = v}) end}, id)} or false,
				#accounts > 0 and k.setting{key = "account", label = "Account", control = k.select{key = "accounts", label = "Account", value = shown, options = accounts,
					open = st.open == "account", toggle = ui.intent("open", {id = "account"}), menu_w = 260, min_w = compact and 140 or 220, max_w = 280,
					action = function(i) return ui.intent("account", {name = h.accounts[i]}) end}} or false},
			#choices == 0 and k.feedback{key = "missing", kind = "unavailable", label = "No chat agent installed", detail = "Install a harness on " .. p.host .. "."} or false,
			ui.row{key = "note", gap = 6, align = "start",
				ui.icon{key = "glyph", name = "info", fg = "text_secondary"},
				ui.text{key = "instructions", "Outside your projects. The Chats folder’s AGENTS.md asks agents to stay read-only by default.", wrap = true, w = "grow", fg = "text_secondary"}}},
		ui.separator{key = "line"},
		k.toolbar{key = "actions", label = "Launch chat", justify = "end", wrap = false, pad = {12, 0, 0, 0},
			k.button{key = "cancel", label = "Cancel", intent = "quiet", on_press = close},
			k.button{key = "start", label = id and "Start " .. NAMES[id] .. " chat" or "Start chat", intent = "primary",
				disabled = not go, on_press = go and ui.intent("run", {act = go}) or nil}}}
	return k.dialog{key = "chat_dialog", label = "New chat", w = compact and "grow" or 530, on_toggle = close, body}
end

local function view(p, st, ctx)
	local compact = ctx.profile == "compact"
	if st.create or ctx.placement == "new_chat" then return launch(p, st, compact) end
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
	local function chip(id, label) filters[#filters+1] = {id or "all", label, "filter:" .. (id or "all")} end
	chip(nil, "All")
	for _, id in ipairs({"pi", "claude", "codex", "agy", "copilot"}) do if available[id] then chip(id, NAMES[id]) end end
	local sorts = {}
	for i, by in ipairs({"recent", "name", "created", "attention"}) do
		sorts[i] = k.menu_item{key = by, label = SORTS[by], selected = p.sort == by, icon = p.sort == by and "check" or nil,
			on_press = ui.intent("sort", {by = by})}
	end
	sorts[#sorts+1] = k.menu_item{key = "show_hidden", label = p.show_hidden and "Hide hidden" or "Show hidden",
		on_press = ui.intent("hidden", {show = not p.show_hidden})}
	local menu
	local pages = math.max(1, math.ceil(#items / PAGE))
	local page = math.min(st.page or 1, pages)
	for i = (page - 1) * PAGE + 1, math.min(#items, page * PAGE) do
		local x, open = items[i], i <= opened
		local title, harness = copy(x)
		local act = open and deck.act("focus_session", {session = x.id, reopen = true}) or
			deck.act("open_session", {project_id = x.project_id, pi_session_id = x.resume_id or x.id})
		if not x.gone then first = first or act end
		local status = x.error and "error" or x.waiting and "waiting" or x.working and "working" or x.question and "question"
		local sid = open and x.pi_session_id or not open and (x.resume_id or x.id)
		local more = ui.intent("menu", {id = x.id})
		if st.menu == x.id then
			local rename = x.record or open and (x.pi_rename or x.agent == "claude")
			menu = k.menu{key = "chat_menu", label = "Actions for " .. title, on_toggle = ui.intent("menu"), w = 190,
				sid and sid ~= "" and rename and k.menu_item{key = "rename", label = "Rename…", on_press = ui.intent("rename", {sid = sid, title = title, pi = x.pi_rename})} or false,
				sid and sid ~= "" and k.menu_item{key = "hide", label = x.hidden and "Show" or "Hide", on_press = ui.intent("menu", {act = deck.act("set_hidden", {pi_session_id = sid, hidden = not x.hidden})})} or false,
				open and k.menu_item{key = "close", label = "Close chat", on_press = ui.intent("menu", {act = deck.act("close_session", {session = x.id})})} or false}
		end
		local item = k.list_row{key = (open and "open:" or "resume:") .. x.id, label = title, icon = open and "chat" or "clock",
			secondary = harness .. (open and " · Open" or x.gone and " · Missing" or " · Resume"),
			status = open and status and k.status{key = "status", state = status} or nil,
			on_context = more, disabled = x.gone, on_press = not x.gone and run(act) or nil}
		-- an open chat's glyph in the Chats violet; the title keeps the text colour
		if open then item.fg, item[1][1].fg = "purple", "text" end
		rows[#rows + 1] = ui.row{key = "row:" .. x.id, w = "grow", gap = 4, align = "center", item,
			k.icon_button{key = "more:" .. x.id, label = "More actions for " .. title, icon = "more", on_press = more}}
	end
	local filtered = query ~= "" or st.filter
	local close = st.rename and ui.intent("rename") or ui.intent("run")
	return k.dialog{key = "chats", label = "Chats", w = compact and "grow" or 530, on_toggle = close,
		st.sorting and k.menu{key = "chat_sort", label = "Sort chats", w = 200, on_toggle = ui.intent("sort"), table.unpack(sorts)} or false,
		menu or false,
		st.rename and k.field{key = "chat_name", label = "Chat name", value = st.rename.title, on_change = ui.intent("name"), on_submit = ui.intent("save")} or
		ui.focus_group{key = "body", nav = "vertical", gap = 8,
			ui.row{key = "search", gap = 8,
				ui.field{key = "query", label = "Search chats", w = "grow", value = st.query, icon = "search", placeholder = "Search titles and indexed messages", min_h = 32, bg = "bg_field", border = "line_strong", on_change = ui.intent("query", {project = p.id}), on_submit = first and run(first) or nil},
				k.icon_button{key = "sort", icon = "sort", label = "Sort chats: " .. SORTS[p.sort], on_press = ui.intent("sort")}},
			(#filters > 2 or st.filter) and k.segmented{key = "filters", label = "Filter chats by harness", value = st.filter or "all", dense = true, wrap = true, options = filters,
				action = function(v) return ui.intent("filter", {id = v ~= "all" and v or nil}) end} or false,
			pages > 1 and k.toolbar{key = "pages", label = "Chat pages",
				k.button{key = "prev", label = "Previous", disabled = page == 1, on_press = page > 1 and ui.intent("page", {index = page - 1}) or nil},
				ui.text{key = "page", page .. " / " .. pages, fg = "text_secondary", tabular = true, w = "grow"},
				k.button{key = "next", label = "Next", disabled = page == pages, on_press = page < pages and ui.intent("page", {index = page + 1}) or nil}} or false,
			p.available and ui.text{key = "folder", p.path, elide = "middle", clip = not compact, wrap = compact, fg = "text_secondary"} or
				k.feedback{key = "missing", kind = "unavailable", label = "Chats folder unavailable", detail = "Check the Chats folder on " .. p.host .. "."},
			#rows > 0 and ui.scroll{key = "list", max_h = compact and 320 or 360, gap = 4, table.unpack(rows)}
				or filtered and k.empty{key = "empty", icon = "search", label = "No matching chats", pad = {24, 16}, action = k.button{key = "clear", label = "Clear filters", on_press = ui.intent("query", {clear = true, project = p.id})}}
				or p.available and k.empty{key = "empty", icon = "chat", label = "No chats yet", desc = "Start a conversation outside your projects.", pad = {24, 16}} or false},
		ui.separator{key = "footer_line"},
		footer = k.toolbar{key = "footer", label = "Chat actions", justify = "end",
			k.button{key = "cancel", label = "Cancel", intent = "quiet", on_press = close},
			st.rename and k.button{key = "save", label = "Save", intent = "primary", on_press = ui.intent("save", {value = st.rename.title})} or
				k.button{key = "new_chat", label = "New chat", icon = "plus", intent = "primary", disabled = not p.available, on_press = p.available and ui.intent("create") or nil}}}
end

return ui.component{
	id = "deckhand.chats",
	state = {schema = 1, defaults = {query = ""}, persist = {"last", "serial"}, retain = {"query", "harness", "account", "create", "filter", "page", "rename"}},
	select = function(v) return v end,
	render = function(v, st, ctx)
		local creating = st.create or ctx.placement == "new_chat"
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
		local settings, harness = creating and v.settings or {}, {}
		for _, h in ipairs(settings.harnesses or {}) do harness[h.id] = h end
		local last = (st.last or {}).harness or settings.last_harness
		return view({host = (v.workspaces or {}).host or "This Mac", history = history, index = not creating and (v.library or {}).history or {}, reply = not creating and (v.window or {}).last_result or {},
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
		create = function(st) st.create, st.open = true, nil end,
		harness = function(st, a) st.harness, st.account, st.open = a.id, nil, nil end,
		account = function(st, a) st.account, st.open = a.name, nil end,
		open = function(st, a) st.open = st.open ~= a.id and a.id or nil end,
		filter = function(st, a) st.filter, st.page, st.menu = a.id, nil, nil end,
		menu = function(st, a)
			st.menu = a.id
			if a.act then deck.actions.dispatch(a.act) end
		end,
		hidden = function(st, a)
			st.sorting, st.show_hidden, st.page = false, a.show, nil
		end,
		name = function(st, a) st.rename.title = a.value or "" end,
		rename = function(st, a) st.menu, st.rename = nil, a.sid and a or nil end,
		save = function(st, a)
			local r = st.rename
			st.rename = nil
			deck.actions.dispatch(r.pi and deck.act("pi_rename", {pi_session_id = r.sid, name = a.value or ""}) or
				deck.act("claude_rename", {claude_session_id = r.sid, title = a.value or ""}))
		end,
		query = function(st, a)
			if a.clear then st.filter = nil end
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
			st.open = nil
			st.create, st.harness, st.account, st.show_hidden = nil, nil, nil, nil
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			if a.act then deck.actions.dispatch(a.act) end
		end,
	},
}
