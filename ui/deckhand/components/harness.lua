-- The project list on a harness and the harness list in Project settings are
-- transposes of the same core view. Never derive precedence from tab history.
local k = ui.kit
local NAMES = {pi = "pi", claude = "Claude Code", codex = "Codex", agy = "Antigravity", copilot = "Copilot"}
local LEVELS = {
	pi = {"off", "minimal", "low", "medium", "high", "xhigh"}, claude = {"low", "medium", "high", "max"},
	codex = {"minimal", "low", "medium", "high", "xhigh"}, agy = {"low", "medium", "high"}, copilot = {"low", "medium", "high", "xhigh"},
}
local SOURCE = {project = "This project", global = "Global default", last_used = "Last used", harness = "Harness"}
local function has_accounts(id) return id == "claude" or id == "codex" or id == "agy" end
local EFFORT = {codex = "Reasoning effort", agy = "Effort", copilot = "Effort"}

local function undo_button(p, project)
	local undo = p.settings.undo or {}
	if undo.area ~= "harnesses" or (undo.change_id or 0) <= 0 or undo.project_id ~= project then return nil end
	return k.button{key = "undo-harness", label = "Undo", intent = "quiet", disabled = p.web,
		on_press = not p.web and deck.act("ledger_undo", {change_id = undo.change_id}) or nil}
end

local function save(p, id, project, field, value)
	if p.web then return nil end
	local command, args
	if project then
		command = "set_project_harness"
		args = {project_id = project.project_id, harness = id, field = field, value = value}
	else
		command = "set_harness_model"
		local current = p.defaults[id] or {}
		args = {harness = id, model = current.model or "", thinking = current.thinking or ""}
		args[field] = value
	end
	if p.allowed[command] == false then return nil end
	return ui.intent("save", {command = command, args = args, field = field, seq = p.seq})
end

local function editor(p, st, id, project)
	local current = project or p.defaults[id] or {}
	local locked = p.web or p.allowed[project and "set_project_harness" or "set_harness_model"] == false
	local own = project and "Use default" or NAMES[id] .. "’s own setting"
	local rows = {}
	local function add(node) rows[#rows + 1] = node end
	local function change(field, value) return save(p, id, project, field, value) end
	local function entry(field, title)
		local inherited = project and current[field .. "_source"] ~= "project"
		local saved = (p.web or inherited) and "" or current[field] or ""
		local rejected = p.refused and st.submitted and st.submitted.field == field and st.submitted.value
		local value = st[field] or rejected or saved
		local changed = saved ~= value
		local cancel = changed and ui.intent("input", {field = field}) or nil
		local menu = field == "model" and id == "pi"
		local key = project and "project-input:" .. field or "value"
		local clear = project and project[field .. "_source"] == "project"
		add((p.compact and ui.column or ui.row){key = "default_" .. field, gap = 8, align = p.compact and "start" or "center",
			ui.text{key = "label", title, w = p.compact and "grow" or 130, tone = "secondary"},
			menu and k.button{key = key, label = p.web and "Set at your Mac" or saved ~= "" and saved or own, w = "grow", justify = "start",
				icon = "chevron_down", disabled = locked, on_press = not locked and ui.intent("pick") or nil} or
			ui.field{key = key, label = title, value = value, placeholder = p.web and "Set at your Mac" or own, w = "grow", min_h = 32,
				bg = "bg_field", border = "line_strong", radius = "radius.md", disabled = locked, dismiss = not changed,
				on_toggle = not p.by_project and cancel or nil, on_change = not locked and ui.intent("input", {field = field}) or nil},
			changed and k.toolbar{key = "actions", label = title,
				k.button{key = "cancel:" .. field, label = "Cancel", intent = "quiet", on_press = cancel},
				k.button{key = "save:" .. field, label = "Save", intent = "primary", disabled = locked, on_press = change(field, value)}} or
			clear and k.button{key = "clear:" .. field, label = "Use default", intent = "quiet", on_press = change(field)} or false})
		if menu and st.picking and not locked then
			local options = {k.menu_item{key = "own", label = own, selected = saved == "", on_press = change(field, "")}}
			for i, m in ipairs(p.models) do
				options[#options + 1] = k.menu_item{key = "model:" .. i, label = m.id, selected = saved == m.id, on_press = change(field, m.id)}
			end
			add(ui.scroll{key = "options", max_h = 190, k.menu{key = "models", label = "Models", on_toggle = ui.intent("pick"), table.unpack(options)}})
		end
	end
	if project and has_accounts(id) then
		local accounts = {k.button{key = "clear:account", label = "Use default", intent = "quiet", dense = true,
			selected = current.account_source ~= "project", on_press = change("account")}}
		for _, a in ipairs(p.settings[id .. "_accounts"] or {}) do
			accounts[#accounts + 1] = k.button{key = "account:" .. a.id, label = a.name, intent = "quiet", dense = true,
				selected = current.account_source == "project" and current.account == a.name, disabled = a.missing, on_press = change("account", a.id)}
		end
		add(k.toolbar{key = "accounts", label = "Account", ui.text{key = "label", "Account", tone = "secondary", w = 130}, table.unpack(accounts)})
	end
	entry("model", "Model")
	local levels = {}
	local thinking = project and project.thinking_source ~= "project" and "" or current.thinking or ""
	for i = 0, #LEVELS[id] do
		local level = LEVELS[id][i] or ""
		levels[#levels + 1] = k.button{key = "thinking:" .. (i == 0 and "default" or level), label = i == 0 and "Default" or level:gsub("^%l", string.upper),
			intent = "quiet", dense = true, selected = not p.web and thinking == level, disabled = locked, on_press = change("thinking", level)}
	end
	add((p.compact and ui.column or ui.row){key = "default_thinking", align = p.compact and "start" or "center", gap = 8,
		ui.text{key = "label", EFFORT[id] or "Thinking", w = p.compact and "grow" or 130, tone = "secondary"},
		ui.row{key = project and "project-levels" or "levels", gap = 2, wrap = true, w = "grow", table.unpack(levels)}})
	if project then
		entry("flags", "Launch options")
		add(ui.text{key = "help", "These options replace the global options. Set model and thinking separately above.", wrap = true, tone = "secondary"})
	end
	return ui.column{key = "editor", gap = 8, table.unpack(rows)}
end

local function project_row(p, st, h, x, by_project)
	local id = h.id
	local name = by_project and NAMES[id] or x.name
	local key = id .. ":" .. x.project_id
	local editing = not p.web and st.edit == key
	local locked = p.web or p.allowed.set_project_harness == false
	local lines, custom = {}, false
	local function fact(field, label, value)
		local source = x[field .. "_source"]
		if source == "project" then custom = true end
		lines[#lines + 1] = ui.row{key = field, gap = 6, align = "center",
			ui.text{key = "label", label, w = p.compact and 86 or 122, tone = "secondary", wrap = true},
			ui.text{key = "value", value, w = "grow", elide = "middle", desc = value},
			ui.text{key = "source", SOURCE[source] or "Not set", tone = "secondary"}}
	end
	if has_accounts(id) then
		local empty = p.web and "Account hidden · set at your Mac" or x.account_source == "project" and "Account unavailable" or "Your shell’s account"
		fact("account", "Account", (x.account or "") ~= "" and x.account or empty)
	end
	local own = NAMES[id] .. "’s own setting"
	fact("model", "Model", p.web and "Private" or (x.model or "") ~= "" and x.model or own)
	fact("thinking", EFFORT[id] or "Thinking", p.web and "Private" or (x.thinking or "") ~= "" and x.thinking or own)
	local n = x.flag_count or 0
	fact("flags", "Launch options", not p.web and (x.flags or "") ~= "" and x.flags or n .. (n == 1 and " option" or " options"))
	return ui.column{key = by_project and "harness:" .. id or "project:" .. x.project_id, gap = 6,
		k.toolbar{key = "head", label = name,
			ui.text{key = "name", name, weight = "semibold", w = "grow", min_w = 90, wrap = true},
			not by_project and undo_button(p, x.project_id) or false,
			custom and k.button{key = "reset:" .. x.project_id, label = "Use default", intent = "quiet", disabled = locked, on_press = save(p, id, x, "all")} or false,
			k.button{key = "change:" .. x.project_id, label = editing and "Done" or "Change", disabled = locked,
				on_press = not locked and ui.intent("edit", {key = not editing and key or nil}) or nil}},
		ui.column{key = "values", gap = 3, table.unpack(lines)},
		editing and editor(p, st, id, x) or false,
		by_project and k.toolbar{key = "links", label = "Global defaults",
			has_accounts(id) and k.button{key = "edit:default_account", label = "Accounts", intent = "quiet", disabled = p.web,
				on_press = not p.web and deck.act("set_focus", {widget = "settings:" .. id .. "_accounts"}) or nil} or false,
			k.button{key = "edit:default_flags", label = "Global defaults", intent = "quiet", disabled = p.web,
				on_press = not p.web and deck.act("set_focus", {widget = "settings:" .. id .. "_default_flags"}) or nil}} or false}
end

-- A refusal from a launch has a bounded retry envelope on this Mac. A bell
-- item has no original command: offer a fresh start in the named project.
local function notice(p, st)
	local item = p.item
	if not item or st.dismissed then return ui.column{key = "closed"} end
	local data = item.data or item
	local account = data.code == "project_account_unavailable"
	local retry = not p.web and not account and data.retry
	if item.id and not p.web and not account then
		retry = {type = data.harness == "pi" and "new_chat" or "new_claude_session", project_id = data.project_id, harness = data.harness}
	end
	local function action(op)
		return ui.intent("notice", {op = op, id = item.id, project = data.project_id, harness = data.harness,
			leave = p.session_project and p.session_project ~= data.project_id, web = p.web, retry = op == "retry" and retry or nil})
	end
	return (item.id and k.card or k.dialog){key = "failure", label = "Couldn’t start this tab", w = (item.id or p.compact) and "grow" or 460,
		on_toggle = not item.id and action("cancel") or nil,
		item.id and ui.text{key = "title", item.title or item.place or NAMES[data.harness], weight = "medium", wrap = true} or false,
		ui.text{key = "reason", role = "alert", wrap = true, account and "This project's account is unavailable. Choose another account or use the default." or "Couldn't read this project's harness settings."},
		p.web and k.feedback{key = "here", kind = "mac", label = "Change project settings", host = p.host} or false,
		k.toolbar{key = "actions", label = "Project settings",
			not item.read and k.button{key = "cancel", label = item.id and "Mark read" or "Cancel", intent = "quiet", on_press = action("cancel")} or false,
			k.button{key = "settings", label = account and "Choose account…" or "Open settings", on_press = action("settings")},
			account and k.button{key = "use-default", label = "Use default", disabled = p.web, on_press = not p.web and action("default") or nil} or false,
			retry and k.button{key = "retry-default", label = "Use default for now", on_press = action("retry")} or false}}
end

local function render(v, st, ctx)
	local client, status = v.client or {}, v.status or {}
	local local_window = (client.caps or {}).local_window
	if local_window == nil then local_window = client.platform == "macos" end
	local p = {compact = ctx.profile == "compact", web = not local_window, host = status.host_name or "Deckhand host", allowed = status.allowed or {}}
	local id = ctx.placement
	p.session_project = (status.current_session or 0) > 0 and (status.session_project or 0) or nil
	if id:match("^launch:") then
		p.item = (v.window or {}).last_result
		return notice(p, st)
	end
	local notice_id = id:match("^notice:(.+)$")
	if notice_id then
		for _, n in ipairs((v.notifications or {}).items or {}) do if tostring(n.id) == notice_id then p.item = n; break end end
		return notice(p, st)
	end
	local w = local_window and v.window or {}
	local reply = w.last_result or {}
	p.refused = st.command == reply.command and st.seq and (reply.seq or 0) > st.seq and not reply.ok
	p.settings, p.defaults, p.seq = v.settings or {}, w.flag_defaults or {}, reply.seq or 0
	p.models = (p.settings.choices or {}).models or {}
	local rows = {}
	local function add(x) rows[#rows + 1] = x end
	if not NAMES[id] and p.settings.project_harnesses_invalid then
		return k.card{key = "recovery", k.feedback{key = "invalid", kind = "error", label = "Project harness settings can't be read",
			action = p.web and k.feedback{key = "reset-here", kind = "mac", host = p.host, label = "Reset project harness settings"} or
				k.button{key = "reset-harnesses", label = "Reset project harness settings", intent = "danger",
					on_press = deck.act("reset_project_harnesses", {})}}}
	end
	if id == "overview-recovery" then
		return k.toolbar{key = "reset", label = "Project harness settings",
			ui.text{key = "label", "Project harness settings reset", w = "grow", wrap = true}, undo_button(p, 0)}
	end
	if NAMES[id] then
		add(editor(p, st, id))
	else
		local project = tonumber(id:match("^project:(%d+)$"))
		p.by_project = project
		local harness = id:match("^projects:(%w+)$")
		add(k.section{key = "heading", label = project and "Harnesses" or "Projects", action = project and undo_button(p, project) or nil})
		add(ui.text{key = "order", "This project takes priority over the global default, then the last account used.", tone = "secondary", wrap = true})
		if p.web then add(k.feedback{key = "here", kind = "mac", label = "Change project settings", host = p.host}) end
		local count = 0
		local start = st.start or 1
		for _, h in ipairs(p.settings.harnesses or {}) do if project or h.id == harness then
			for _, x in ipairs(h.projects or {}) do if not project or x.project_id == project then
				count = count + 1
				if count >= start and count < start + 10 then
					if count > start then add(ui.separator{key = "line:" .. count}) end
					add(project_row(p, st, h, x, project))
				end
			end end
		end end
		if count == 0 then add(ui.text{key = "empty", "No project settings available.", tone = "secondary"}) end
		if start > 1 or count > 10 then
			add(k.toolbar{key = "pages", label = "Projects",
				k.button{key = "previous", label = "Previous", disabled = start == 1, on_press = ui.intent("page", {start = start - 10})},
				k.button{key = "next", label = "Next", disabled = start + 10 > count, on_press = ui.intent("page", {start = start + 10})}})
		end
	end
	if p.refused and reply.error ~= "needs_confirmation" then
		add(k.feedback{key = "error", kind = "error", label = "Couldn’t save changes", detail = reply.error})
	end
	return (NAMES[id] and ui.column or k.card){key = "choices", gap = 10, table.unpack(rows)}
end

return ui.component{
	id = "deckhand.harness",
	state = {schema = 1, defaults = {}, retain = {"edit", "model", "flags"}},
	select = function(v) return v end,
	render = render, compact = render,
	intents = {
		notice = function(st, a)
			st.dismissed = not a.id
			if a.id then deck.actions.dispatch(deck.act("notifications_mark_read", {id = a.id})) end
			if a.op == "settings" then
				if a.leave and a.web then
					deck.actions.dispatch(deck.act("set_focus", {widget = "settings:" .. a.harness .. "_accounts"}))
					return
				end
				deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
				if a.leave then deck.actions.dispatch(deck.act("show_no_session")) end
				deck.actions.dispatch(deck.act("select_project", {project_id = a.project}))
				deck.actions.dispatch(deck.act("set_left_tab", {tab = "project_settings", keep_layout = true}))
			elseif a.op == "default" then
				deck.actions.dispatch(deck.act("set_project_harness", {project_id = a.project, harness = a.harness, field = "account"}))
			elseif a.op == "retry" and not a.web then
				local x = a.retry
				if x.command then
					-- The local reply carries the refused start, including its checkout
					-- and argv. Strip the wire discriminator before dispatch.
					local args, kind = x.command, x.command.type
					if kind ~= "new_chat" and kind ~= "worktree_session" and kind ~= "new_claude_session" and kind ~= "new_claude_tab" then return end
					args.type, args.use_default_for_now = nil, true
					deck.actions.dispatch(deck.act(kind, args))
				elseif x.type == "new_chat" or x.type == "new_claude_session" or x.type == "new_claude_tab" then
					if a.id then deck.actions.dispatch(deck.act("set_focus", {widget = ""})) end
					deck.actions.dispatch(deck.act(x.type, {project_id = x.project_id, session = x.session, harness = x.type ~= "new_chat" and x.harness or nil, use_default_for_now = true}))
				end
			end
		end,
		pick = function(st) st.picking = not st.picking end,
		input = function(st, a) st[a.field], st.command, st.submitted = a.value, nil, nil end,
		edit = function(st, a) st.edit, st.picking, st.model, st.flags, st.submitted, st.command = a.key, nil, nil, nil, nil, nil end,
		page = function(st, a) st.start, st.edit, st.picking, st.model, st.flags, st.submitted, st.command = a.start, nil, nil, nil, nil, nil, nil end,
		save = function(st, a)
			st.command, st.seq, st.picking = a.command, a.seq, nil
			if a.field == "all" then st.edit, st.model, st.flags = nil, nil, nil end
			local value = a.command == "set_project_harness" and a.args.value or a.args[a.field]
			st.submitted = value and {field = a.field, value = value} or nil
			st[a.field] = nil
			deck.actions.dispatch(deck.act(a.command, a.args))
		end,
	},
}
