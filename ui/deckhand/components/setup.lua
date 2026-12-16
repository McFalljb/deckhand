-- Local setup. Folder choices are drafts until Finish; account changes use the
-- same explicit actions as Settings. Nothing in the checklist runs an agent.
local k = ui.kit
local picks, opened
local function folder(p, st, key)
	local pick = p.picks[key]
	if pick.seq > (st[key .. "_seq"] or 0) then return pick.path end
	if st[key] ~= nil then return st[key] end
	if key == "chats" then return p.setup.chats or "" end
	return p.home ~= "" and p.home or p.suggested
end

-- The OS home path isn't projected. Trust only Setup's detected suggestion for
-- absolute paths; a workspace alone must be explicitly below ~, never ~ itself.
local function choices(s, projects)
	local paths, blocked = {}, {}
	local function add(path)
		if blocked[path] or path == s.home_dir or path:match("^~/Documents/*$") then return end
		if not path:match("^~?/[^/]") then return end
		for part in path:gmatch("[^/]+") do
			if part == "." or part == ".." then return end
		end
		paths[#paths + 1], blocked[path] = path, true
	end
	for _, pr in ipairs(projects) do
		if (pr.machine or 0) == 0 and pr.cwd and (pr.repo or pr.missing) then blocked[pr.cwd] = true end
	end
	add(s.suggested or "")
	for _, pr in ipairs(projects) do
		if (pr.machine or 0) == 0 and (pr.cwd or ""):match("^~/") then add(pr.cwd) end
	end
	return paths
end

local STATUS = {missing = "Not installed", too_old = "Update needed", not_loaded = "Not loaded",
	needs_harness = "Needs agent", unchecked = "Not checked", built_in = "Built in"}

-- The native checklist owns detection, version comparisons and command planning.
-- The command is read-only. Install and Update can only request a manifest id.
local function item(a, busy)
	local head = a.kind == "harness"
	local command = (a.command or "") ~= "" and (a.action == "install" or a.action == "update")
	local detail = a.detail or ""
	if a.state == "too_old" and a.layout then detail = detail .. " · " .. a.layout end
	return ui.column{key = "item:" .. a.id, gap = 4, pad = {4, 8, 8, 8},
		not head and ui.text{key = "name", a.name, weight = "medium", wrap = true} or false,
		ui.text{key = "detail", detail, tone = (a.state == "ok" or a.state == "built_in") and "done" or "secondary", wrap = true},
		(a.note or a.why) and ui.text{key = "why", a.note or a.why, tone = "secondary", wrap = true} or false,
		a.offer and k.button{key = "install", label = a.offer, fg = "accent", border = "border", disabled = busy,
			on_press = deck.act("install_agy", {})} or false,
		command and ui.column{key = "preview", gap = 4, pad = 8, bg = "bg_field", radius = "radius.md",
			ui.text{key = "command:" .. a.id, a.command, wrap = true},
			k.toolbar{key = "actions", label = a.name, justify = "end",
				k.button{key = "copy:" .. a.id, label = "Copy command", disabled = busy,
					on_press = {kind = "native", action = "setup_copy", args = {item = a.id, preview = a.command}}},
				a.runnable and k.button{key = "run:" .. a.id, label = a.action == "install" and "Install" or "Update", intent = "primary", disabled = busy,
					on_press = {kind = "native", action = "setup_run", args = {item = a.id}},
					ui.tooltip{key = "tip", "Run `" .. a.command .. "` in a terminal here"}} or false}} or false,
	}
end

local function checklist(p, st, busy)
	local rows = {}
	if p.web then
		for _, h in ipairs(p.settings.harnesses or {}) do
			local status = STATUS[h.state] or (h.installed and "Installed" or "Not installed")
			rows[#rows + 1] = ui.text{key = "status:" .. h.id, (h.name or h.id) .. " · " .. status, wrap = true, tone = "secondary"}
		end
		return rows
	end
	for _, h in ipairs(p.agents) do if h.kind == "harness" then
		local open = st.expanded == h.id
		local children = {}
		if open then
			children[1] = item(h, busy)
			local recommended = false
			for _, a in ipairs(p.agents) do if a.harness == h.id and a.kind ~= "harness" then
				if a.kind == "third_party" and not recommended then
					children[#children + 1] = ui.text{key = "recommended", "Recommended", pad = {4, 8}, tone = "secondary", weight = "semibold"}
					recommended = true
				end
				children[#children + 1] = ui.separator{key = "line:" .. a.id}
				children[#children + 1] = item(a, busy)
			end end
		end
		local status = STATUS[h.state] or h.version or "Installed"
		rows[#rows + 1] = ui.column{key = "harness:" .. h.id, bg = open and "bg_panel" or nil, radius = "radius.md",
			ui.row{key = "header", gap = 8, min_h = 32, align = "center", pad = {0, 8},
				ui.icon{key = "icon", name = "harness_" .. h.id, fg = h.state == "ok" and "accent" or "text_secondary"},
				k.button{key = "expand:" .. h.id, label = h.name, intent = "quiet", justify = "start", icon = open and "chevron_down" or "chevron_right", weight = "medium", w = "grow",
					on_press = ui.intent("expand", {id = h.id})},
				ui.badge{key = "state", status, tone = h.state == "ok" and "done" or h.state == "missing" and "muted" or "waiting"}},
			table.unpack(children)}
	end end
	if #rows == 0 then rows[1] = k.feedback{key = "none", kind = "loading", label = "Looking for installed agents…"} end
	return rows
end

local function account_command(harness, account, verb, label)
	local kind = harness == "agy" and "antigravity" or "claude"
	local cmd = verb == "default" and "set_" .. kind .. "_account_default" or verb .. "_" .. kind .. "_account"
	return deck.act(cmd, {account = account, harness = harness ~= "agy" and harness or nil, label = label})
end

local function accounts(p, st)
	local rows = {ui.text{key = "help", p.web and "Manage accounts at your Mac · " .. p.host or "Account changes apply immediately. Adding a folder never signs you in.", tone = "secondary", wrap = true}}
	for _, h in ipairs({{"claude", "Claude Code"}, {"codex", "Codex"}, {"agy", "Antigravity"}}) do
		local harness = h[1]
		local list = p.settings[harness .. "_accounts"] or {}
		rows[#rows + 1] = k.section{key = harness, label = h[2], count = #list,
			action = not p.web and k.button{key = "add:" .. harness, label = "Add folder…", icon = "folder_open",
				on_press = {kind = "native", action = harness .. "_account_add"}} or nil}
		for _, a in ipairs(list) do
			local id = harness .. ":" .. a.id
			local menu = not p.web and ui.intent("menu", {id = id}) or nil
			local cancel = ui.intent("menu")
			rows[#rows + 1] = ui.column{key = "account:" .. id, gap = 8,
				ui.row{key = "head", gap = 8, align = "center", on_context = menu,
					ui.column{key = "title", w = "grow", gap = 4, ui.text{key = "name", a.name, weight = "medium", wrap = true},
						a.method and ui.text{key = "method", a.method, tone = "secondary", wrap = true} or false},
					a.is_default and k.status{key = "badge", state = "success", label = "Default"} or false,
					menu and k.icon_button{key = "more:" .. id, label = "More actions for " .. a.name, icon = "more", on_press = menu} or false},
				menu and st.menu == id and k.menu{key = "actions", label = "Actions for " .. a.name, on_toggle = cancel,
					k.menu_item{key = "rename:" .. id, label = "Rename", on_press = ui.intent("edit", {harness = harness, account = a.id, name = a.name})},
					k.menu_item{key = "default", label = "Make default", disabled = a.is_default, on_press = ui.intent("menu", {action = account_command(harness, a.id, "default")})},
					a.can_remove and k.menu_item{key = "remove", label = "Remove…", intent = "danger", on_press = ui.intent("menu", {remove = id})} or false} or false,
				menu and st.removing == id and a.can_remove and ui.column{key = "remove", gap = 8,
					ui.text{key = "prompt", "Remove “" .. a.name .. "” from Deckhand? The folder stays in place.", wrap = true},
					k.toolbar{key = "actions", label = "Remove account", justify = "end",
						k.button{key = "cancel", label = "Cancel", on_press = cancel},
						k.button{key = "remove", label = "Remove", intent = "danger", on_press = ui.intent("menu", {action = account_command(harness, a.id, "remove")})}}} or false}
		end
	end
	return ui.scroll{key = "profiles", max_min_h = 320, gap = 12, table.unpack(rows)}
end

local function view(p, st, ctx)
	local compact = ctx.profile == "compact"
	local harness = ctx.placement:match("^harness:(%w+)$")
	if harness then
		local rows = {}
		if p.web then
			local update = false
			for _, h in ipairs(p.settings.harnesses or {}) do if h.id == harness then update = h.installed end end
			rows[1] = k.feedback{key = "here", kind = "mac", label = "Manage installation", host = p.host}
			rows[2] = k.toolbar{key = "actions", label = "Installation",
				k.button{key = "copy", label = "Copy command", disabled = true},
				k.button{key = "run", label = update and "Update" or "Install", disabled = true}}
		else
			for _, a in ipairs(p.agents) do if a.harness == harness then
				rows[#rows + 1] = item(a, p.run.status == "running")
			end end
		end
		rows[#rows + 1] = k.button{key = "refresh", label = "Check again", disabled = p.web or p.run.status == "running",
			on_press = not p.web and {kind = "native", action = "setup_refresh"} or nil}
		return ui.column{key = "checklist", gap = 8, table.unpack(rows)}
	end
	if compact and p.web and ctx.placement ~= "preview" then
		return ui.column{key = "setup", pad = 12, gap = 8,
			ui.text{key = "host", "Continue Setup at your Mac · " .. p.host, wrap = true}}
	end
	local edit = st.editing
	if not p.web and edit and (not edit.seq or edit.seq >= p.seq or p.rename_error) then
		local cancel = ui.intent("edit")
		local save = ui.intent("save", {seq = p.seq})
		local saving = edit.seq and edit.seq >= p.seq
		return k.dialog{key = "rename", label = "Rename “" .. edit.name .. "”", replace_parent = true, on_toggle = cancel,
			k.field{key = "input:account:" .. edit.harness .. ":" .. edit.account, label = "Account name", value = st.label,
				error = edit.seq and p.rename_error or nil, on_change = ui.intent("label"), on_submit = not saving and save or nil},
			footer = k.toolbar{key = "actions", label = "Rename account", justify = "end",
				k.button{key = "cancel", label = "Cancel", on_press = cancel},
				k.button{key = "save", label = saving and "Saving…" or "Save", loading = saving, intent = "primary", on_press = save}}}
	end
	local busy = p.run.status == "running"
	local run = p.run.status and ui.text{key = "run", p.run.item .. " · " .. p.run.status .. (p.run.exit and " · " .. p.run.exit or ""),
		tone = p.run.status == "failed" and "error" or busy and "waiting" or "done", live = "polite", wrap = true} or false
	if not p.web and p.run.term_id and (busy or st.terminal == p.run.term_id) then
		return ui.column{key = "checklist", w = compact and "grow" or 504, gap = 12,
			run,
			ui.surface{key = "install-terminal", label = "Install terminal", kind = "terminal", view = "tab:" .. p.run.term_id, mirror = true, h = 244},
			busy and ui.text{key = "held", "Wait for the install to finish or press ⌃C to stop it before closing Setup.", tone = "secondary", wrap = true} or false,
			k.button{key = "close", label = "Close", disabled = busy, on_press = ui.intent("terminal")}}
	end
	-- Finish is one window-only command. Never substitute independent writes.
	local blocked = p.web
	local path, chats = folder(p, st, "main"), folder(p, st, "chats")
	local options_open = p.web or st.options
	local page, tabs = options_open and st.page or "main", {}
	for _, t in ipairs({{"main", "Main"}, {"chats", "Chats"}, {"accounts", "Accounts"}, {"layout", "Layout"}}) do
		tabs[#tabs + 1] = ui.tab{key = t[1], label = t[2], active = page == t[1], min_h = 32, pad = {4, compact and 4 or 12},
			bg = page == t[1] and "sel" or nil, on_press = ui.intent("page", {page = t[1]})}
	end
	local finish = ui.intent("finish", {web = p.web, found = path, chats = chats, main_seq = p.picks.main.seq, chats_seq = p.picks.chats.seq})
	local layout = {ui.text{key = "root", blocked and ("Main folder on " .. p.host) or path, weight = "semibold", wrap = true}}
	for _, kind in ipairs({"sessions", "jobs", "memory", "atlas", "chats"}) do
		local override = kind == "chats" and chats or p.setup[kind] or ""
		layout[#layout + 1] = ui.text{key = kind, "  └  " .. kind .. "/" .. (override ~= "" and "   →   " .. override or ""), wrap = true}
	end
	local ready = not blocked and not busy and path ~= ""
	local options = {}
	for _, candidate in ipairs(p.folders) do
		if candidate ~= path then
			options[#options + 1] = k.menu_item{key = "path:" .. #options, label = candidate, icon = "folder", clip = true,
				on_press = ui.intent("path", {key = "main", seq = p.picks.main.seq, value = candidate})}
		end
	end
	return ui.column{key = "setup", w = compact and "grow" or 504, gap = 12, role = "region", label = "Set up Deckhand",
		ui.row{key = "brand", w = "grow", align = "center", gap = 8,
			ui.icon{key = "icon", name = "deckhand", w = 64, h = 64},
			ui.text{key = "intro", p.web and "Review the agents available on the host." or "Choose a main folder for your work. You can change it later in Settings.", w = "grow", tone = "secondary", wrap = true}},
		options_open and ui.tabs{key = "steps", label = "Setup options", wrap = true, table.unpack(tabs)} or false,
		p.web and ui.text{key = "web", "Choose folders, add accounts and set defaults at your Mac · " .. p.host, wrap = true, tone = "secondary"} or false,
		page == "accounts" and accounts(p, st) or false,
		page == "layout" and ui.column{key = "tree", pad = 12, gap = 8, bg = "bg_sidebar", radius = "radius.md", table.unpack(layout)} or false,
		page == "chats" and ui.column{key = "location", gap = 8, pad = 12, bg = "bg_sidebar", radius = "radius.md",
			ui.text{key = "title", "Chats folder", weight = "semibold"},
			ui.text{key = "hint", "Leave blank to use chats/ in the main folder. Existing conversations stay where they are.", wrap = true, tone = "secondary"},
			ui.field{key = "chats_path", value = chats, placeholder = blocked and ("Chats folder on " .. p.host) or path .. "/chats", bg = "bg_field", h = 32, disabled = busy or blocked,
				on_change = ui.intent("path", {key = "chats", seq = p.picks.chats.seq})},
			ui.row{key = "actions", gap = 8,
				k.button{key = "choose_chats", label = "Choose…", icon = "folder_open", disabled = busy or p.web, on_press = not p.web and {kind = "native", action = "setup_pick_chats"} or nil},
				k.button{key = "reset", label = "Use main folder", disabled = busy or blocked, on_press = ui.intent("path", {key = "chats", seq = p.picks.chats.seq, value = ""})}}} or false,
		page == "main" and not p.web and k.card{key = "",
			ui.row{key = "", gap = 8,
				ui.text{key = "folder_title", "Main folder", weight = "semibold", w = "grow"},
				k.button{key = "choose_main", label = "Choose…", icon = "folder_open", disabled = busy or p.web, on_press = not p.web and {kind = "native", action = "setup_pick_main"} or nil},
				#options > 0 and k.button{key = "pick", label = st.picking and "Cancel" or "Pick…", icon = "folder_open", fg = "accent",
					radius = "radius.md", disabled = p.web, on_press = ui.intent("pick")} or false,
			},
			ui.text{key = "folder_hint", "Deckhand creates folders for sessions, jobs, memory, Atlas and chats here.", tone = "secondary", wrap = true},
			ui.field{key = "folder", label = "Main folder", value = path, placeholder = "~/Notes", bg = "bg_field", border = p.error and "error" or "line_strong", w = "grow", min_h = 32, disabled = busy,
				on_change = ui.intent("path", {key = "main", seq = p.picks.main.seq}), on_submit = not p.web and finish or nil},
			st.picking and #options > 0 and ui.scroll{key = "choices", max_h = 112, k.menu{key = "paths", label = "Suggested folders", table.unpack(options)}} or false,
			(path == p.suggested and p.home == "" and p.why ~= "") and ui.text{key = "found", "Found: " .. p.why, tone = "secondary", wrap = true} or false,
		} or false,
		page == "main" and ui.column{key = "checklist", gap = 8,
			ui.row{key = "heading", align = "center",
				ui.text{key = "agents_title", p.web and "Agents on " .. p.host or "Agents on this Mac", weight = "semibold", w = "grow"},
				not p.web and k.button{key = "refresh", label = "Check again", intent = "quiet", disabled = busy, on_press = {kind = "native", action = "setup_refresh"}} or false},
			not p.web and ui.text{key = "hint", "Optional · Expand an agent to review its checks and setup commands.", tone = "secondary", wrap = true} or false,
			run,
			p.run.term_id and ui.row{key = "", gap = 8,
				k.button{key = "show", label = "Show terminal", on_press = ui.intent("terminal", {id = p.run.term_id})},
				k.button{key = "close", label = "Dismiss output", intent = "quiet", on_press = {kind = "native", action = "setup_close"}}} or false,
			p.web and k.button{key = "host-install", disabled = true, label = "Install at your Mac · " .. p.host} or false,
			ui.scroll{key = "agents", max_h = compact and 196 or 244, pad = 8, bg = "bg_sidebar", border = "border", radius = "radius.md", role = "list",
				table.unpack(checklist(p, st, busy))}} or false,
		p.error and k.feedback{key = "error", kind = "error", label = "Couldn’t save your folders", detail = p.error} or false,
		not p.web and k.toolbar{key = "buttons", label = "Setup actions", w = "grow",
			k.button{key = "options", label = options_open and "Hide options" or "More options", icon = options_open and "chevron_down" or "chevron_right", intent = "quiet", on_press = ui.intent("options")},
			ui.spacer{key = "gap", w = "grow"},
			k.button{key = "skip", label = "Skip", intent = "quiet", disabled = busy, on_press = deck.act("setup_sheet", {open = false})},
			k.button{key = "finish", label = "Finish", disabled = not ready, intent = "primary", on_press = ready and finish or nil}} or false,
	}
end

return ui.component{
	id = "deckhand.setup",
	state = {schema = 2, retain = {"main", "chats", "main_seq", "chats_seq", "page", "options", "expanded", "terminal", "editing", "label"}},
	select = function(v)
		local client = v.client or {}
		local local_window = (client.caps or {}).local_window
		if local_window == nil then local_window = client.platform == "macos" end
		local web = not local_window
		local s = not web and (v.window or {}).setup or {}
		local folders = choices(s, (v.workspaces or {}).items or {})
		local r = (v.window or {}).last_result or {}
		if opened ~= (s.serial or 0) then
			opened, picks = s.serial or 0, {main = {seq = 0}, chats = {seq = 0}}
		end
		if not web and (r.seq or 0) > opened and r.command == "setup_pick" and r.data and picks[r.data.field] then
			picks[r.data.field] = {path = r.data.path, seq = r.seq}
		end
		local status = v.status or {}
		return {setup = s, settings = v.settings or {}, host = status.host_name or "Deckhand host", seq = r.seq or 0,
			rename_error = (r.command == "rename_claude_account" or r.command == "rename_antigravity_account") and not r.ok and r.error or nil,
			picks = picks, error = (r.seq or 0) > opened and r.command == "setup_done" and not r.ok and r.error or nil,
			folders = folders, agents = s.agents or {}, run = s.run or {}, home = s.home_dir or "", suggested = s.suggested or "", why = s.why or "", web = web}
	end,
	render = view, compact = view,
	intents = {
		terminal = function(st, a) st.terminal = a.id end,
		expand = function(st, a) st.expanded = st.expanded ~= a.id and a.id or nil end,
		pick = function(st) st.picking = not st.picking end,
		options = function(st) st.options, st.page = not st.options, "main" end,
		page = function(st, a) st.page, st.menu, st.removing, st.editing = a.page, nil, nil, nil end,
		menu = function(st, a)
			st.menu, st.removing, st.editing = a.id, a.remove, nil
			if a.action then deck.actions.dispatch(a.action) end
		end,
		edit = function(st, a) st.editing, st.label, st.menu = a.name and a or nil, a.name, nil end,
		label = function(st, a) st.label, st.editing.seq = a.value or "", nil end,
		save = function(st, a)
			st.editing.seq, st.label = a.seq, a.value or st.label
			deck.actions.dispatch(account_command(st.editing.harness, st.editing.account, "rename", st.label))
		end,
		path = function(st, a) st[a.key], st[a.key .. "_seq"], st.picking = a.value or "", a.seq, false end,
		finish = function(st, a)
			local path = a.value or ((st.main_seq or 0) >= a.main_seq and st.main) or a.found
			local chats = ((st.chats_seq or 0) >= a.chats_seq and st.chats) or a.chats
			if a.web or path == "" then return end
			deck.actions.dispatch({action = "setup_done", args = {path = path, chats = chats}, kind = "native"})
		end,
	},
}
