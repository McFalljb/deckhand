-- Local setup. Folder choices are drafts until Finish; account changes use the
-- same explicit actions as Settings. Nothing in the checklist runs an agent.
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
-- Even a runnable plan is only a preview here. Copy checks it again on this Mac.
local function item(a, busy)
	local head = a.kind == "harness"
	local command = (a.command or "") ~= "" and (a.action == "install" or a.action == "update")
	local detail = a.detail or ""
	if a.state == "too_old" and a.layout then detail = detail .. " · " .. a.layout end
	return ui.column{key = "item:" .. a.id, gap = 4, pad = {4, 8, 8, 8},
		not head and ui.text{key = "name", a.name, weight = "medium", wrap = true} or false,
		ui.text{key = "detail", detail, tone = (a.state == "ok" or a.state == "built_in") and "done" or "secondary", wrap = true},
		(a.note or a.why) and ui.text{key = "why", a.note or a.why, tone = "muted", wrap = true} or false,
		a.offer and ui.button{key = "install", label = a.offer, fg = "hi", bg = "pop", border = "line", disabled = busy,
			on_press = deck.act("install_agy", {})} or false,
		command and ui.column{key = "preview", gap = 5, pad = 8, bg = "bg_field", radius = "radius.md",
			ui.row{key = "actions", gap = 6, align = "center",
				ui.text{key = "label", a.action == "install" and "Install command" or "Update command", weight = "medium", w = "grow"},
				ui.button{key = "copy:" .. a.id, label = "Copy", h = 26, bg = "pop", border = "line", disabled = busy,
					on_press = {kind = "native", action = "setup_copy", args = {item = a.id, preview = a.command}}}},
			ui.text{key = "command:" .. a.id, a.command, wrap = true}} or false,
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
					children[#children + 1] = ui.text{key = "recommended", "Recommended", pad = {5, 8}, tone = "muted", weight = "semibold"}
					recommended = true
				end
				children[#children + 1] = ui.separator{key = "line:" .. a.id}
				children[#children + 1] = item(a, busy)
			end end
		end
		local status = STATUS[h.state] or h.version or "Installed"
		rows[#rows + 1] = ui.column{key = "harness:" .. h.id, bg = open and "bg_panel" or nil, radius = "radius.md",
			ui.row{key = "header", gap = 6, h = 34, align = "center", pad = {0, 6},
				ui.icon{key = "icon", name = "harness_" .. h.id, fg = h.state == "ok" and "hi" or "muted"},
				ui.button{key = "expand:" .. h.id, label = h.name, icon = open and "chevron_down" or "chevron_right", weight = "medium", w = "grow",
					on_press = ui.intent("expand", {id = h.id})},
				ui.badge{key = "state", status, tone = h.state == "ok" and "done" or h.state == "missing" and "muted" or "waiting"}},
			table.unpack(children)}
	end end
	if #rows == 0 then rows[1] = ui.text{key = "none", "Looking for your agents…", tone = "muted"} end
	return rows
end

local function accounts(p, st)
	local rows = {ui.text{key = "help", "Account changes apply immediately. Adding a folder never signs you in.", tone = "muted", wrap = true}}
	for _, h in ipairs({{"claude", "Claude Code"}, {"codex", "Codex"}, {"agy", "Antigravity"}}) do
		local harness, agy = h[1], h[1] == "agy"
		local prefix = agy and "antigravity" or "claude"
		local add = "add_" .. prefix .. "_account"
		local choose = "set_" .. prefix .. "_account_default"
		local dir = st.labels[harness] or ""
		if p.web and p.allowed[add] then
			rows[#rows + 1] = ui.field{key = "path:" .. harness, value = dir, placeholder = "Account folder on " .. p.host, on_change = ui.intent("label", {id = harness})}
		end
		rows[#rows + 1] = ui.row{key = harness, align = "center",
			ui.text{key = "name", h[2], weight = "semibold", w = "grow"},
			ui.button{key = "add:" .. harness, label = "Add folder…", icon = "folder_open", fg = "hi",
				disabled = p.web and (not p.allowed[add] or dir == ""),
				on_press = not p.web and {kind = "native", action = harness .. "_account_add"} or
					p.allowed[add] and deck.act(add, {dir = dir, harness = not agy and harness or nil}) or nil}}
		for _, a in ipairs(p.settings[harness .. "_accounts"] or {}) do
			local id = harness .. ":" .. a.id
			local function command(verb, label)
				local kind = agy and "antigravity" or "claude"
				local cmd = verb == "default" and "set_" .. kind .. "_account_default" or verb .. "_" .. kind .. "_account"
				return deck.act(cmd, {account = a.id, harness = not agy and harness or nil, label = label})
			end
			rows[#rows + 1] = ui.column{key = "account:" .. id, gap = 4, pad = 8, bg = "rail", radius = "radius.md",
				ui.row{key = "name", gap = 6, ui.field{key = "label", w = "grow", value = st.labels[id] or a.name, bg = "bg_field", on_change = ui.intent("label", {id = id})},
					ui.button{key = "rename", label = "Rename", disabled = not st.labels[id], on_press = command("rename", st.labels[id] or a.name)}},
				ui.row{key = "actions", gap = 6, wrap = true,
					ui.button{key = "default", label = a.is_default and "Default" or "Make default", disabled = a.is_default or p.web and not p.allowed[choose],
						on_press = (not p.web or p.allowed[choose]) and command("default") or nil},
					a.can_remove and ui.button{key = "remove", label = st.removing == id and "Confirm removal" or "Remove…",
						on_press = st.removing == id and command("remove") or ui.intent("remove", {id = id})} or false}}
		end
	end
	return ui.scroll{key = "profiles", max_h = 340, gap = 10, table.unpack(rows)}
end

local function view(p, st, compact)
	if compact and p.web then
		return ui.column{key = "setup", pad = 12, gap = 8,
			ui.text{key = "host", "Continue Setup on desktop · " .. p.host, wrap = true},
			ui.button{key = "close", label = "Close", on_press = deck.act("set_focus", {widget = ""})}}
	end
	local busy = p.run.status == "running"
	-- Finish is one window-only command. Never substitute independent writes.
	local blocked = p.web
	local path, chats = folder(p, st, "main"), folder(p, st, "chats")
	local page, tabs = st.page or "main", {}
	for _, t in ipairs({{"main", "Main"}, {"chats", "Chats"}, {"accounts", "Accounts"}, {"layout", "Layout"}}) do
		tabs[#tabs + 1] = ui.tab{key = t[1], label = t[2], active = page == t[1], h = 30, pad = {0, compact and 5 or 12},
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
			options[#options + 1] = ui.menu_item{key = "path:" .. #options, label = candidate, icon = "folder", h = 28, clip = true,
				on_press = ui.intent("path", {key = "main", seq = p.picks.main.seq, value = candidate})}
		end
	end
	return ui.column{key = "setup", w = compact and "grow" or 504, gap = 11, role = "region", label = "Set up Deckhand",
		ui.text{key = "intro", "Choose where Deckhand keeps your work and check which agents are ready.", tone = "muted", wrap = true},
		ui.tabs{key = "steps", label = "Setup steps", table.unpack(tabs)},
		p.web and ui.text{key = "web", "Choose folders, add accounts and set defaults at your Mac · " .. p.host, wrap = true, tone = "muted"} or false,
		page == "accounts" and accounts(p, st) or false,
		page == "layout" and ui.column{key = "tree", pad = 12, gap = 9, bg = "rail", radius = "radius.md", table.unpack(layout)} or false,
		page == "chats" and ui.column{key = "location", gap = 9, pad = 12, bg = "rail", radius = "radius.md",
			ui.text{key = "title", "Chats folder", weight = "semibold"},
			ui.text{key = "hint", "Leave blank to use chats/ in the main folder. Existing conversations stay where they are.", wrap = true, tone = "muted"},
			ui.field{key = "chats_path", value = chats, placeholder = blocked and ("Chats folder on " .. p.host) or path .. "/chats", bg = "bg_field", h = 32, disabled = busy or blocked,
				on_change = ui.intent("path", {key = "chats", seq = p.picks.chats.seq})},
			ui.row{key = "actions", gap = 8,
				ui.button{key = "choose_chats", label = "Choose…", icon = "folder_open", disabled = busy or p.web, on_press = not p.web and {kind = "native", action = "setup_pick_chats"} or nil},
				ui.button{key = "reset", label = "Use main folder", disabled = busy or blocked, on_press = ui.intent("path", {key = "chats", seq = p.picks.chats.seq, value = ""})}}} or false,
		page == "main" and ui.column{key = "", gap = 7, pad = 12, bg = "rail", border = "line", radius = "radius.md",
			ui.row{key = "", gap = 6,
				ui.text{key = "folder_title", "Main folder", weight = "semibold", w = "grow"},
				ui.button{key = "choose_main", label = "Choose…", icon = "folder_open", h = 28, disabled = busy or p.web, on_press = not p.web and {kind = "native", action = "setup_pick_main"} or nil},
				#options > 0 and ui.button{key = "pick", label = st.picking and "Cancel" or "Pick…", icon = "folder_open", h = 28, fg = "hi",
					bg = "pop", radius = "radius.md", disabled = p.web, on_press = ui.intent("pick")} or false,
			},
			ui.text{key = "folder_hint", "Deckhand creates folders for sessions, jobs, memory, Atlas and chats here.", tone = "muted", wrap = true},
			ui.field{key = "folder", value = path, placeholder = blocked and ("Main folder on " .. p.host) or "~/Notes", bg = "bg_field", w = "grow", h = 32, disabled = blocked or busy,
				on_change = ui.intent("path", {key = "main", seq = p.picks.main.seq}), on_submit = not p.web and finish or nil},
			st.picking and #options > 0 and ui.scroll{key = "choices", max_h = 112, ui.menu{key = "paths", table.unpack(options)}} or false,
			(path == p.suggested and p.home == "" and p.why ~= "") and ui.text{key = "found", "Found: " .. p.why, tone = "secondary", wrap = true} or false,
		} or false,
		page == "main" and ui.column{key = "checklist", gap = 6,
			ui.row{key = "heading", align = "center",
				ui.text{key = "agents_title", p.web and "Agents on " .. p.host or "Agents on this Mac", weight = "semibold", w = "grow"},
				not p.web and ui.button{key = "refresh", label = "Check again", h = 26, fg = "hi", disabled = busy, on_press = {kind = "native", action = "setup_refresh"}} or false},
			not p.web and ui.text{key = "hint", "Expand an agent to review its checks. Copy commands to run in your terminal.", tone = "muted", wrap = true} or false,
			p.run.status and ui.text{key = "run", p.run.item .. " · " .. p.run.status .. (p.run.exit and " · " .. p.run.exit or ""),
				tone = p.run.status == "failed" and "error" or busy and "waiting" or "done", live = "polite", wrap = true} or false,
			ui.scroll{key = "agents", max_h = compact and 196 or 244, pad = 6, bg = "rail", border = "line", radius = "radius.md", role = "list",
				table.unpack(checklist(p, st, busy))}} or false,
		p.error and ui.text{key = "error", p.error, tone = "error", wrap = true} or false,
		ui.row{key = "buttons", gap = 6,
			ui.button{key = "skip", label = p.web and "Close" or "Skip", tone = "secondary", h = 29, disabled = busy, on_press = p.web and deck.act("set_focus", {widget = ""}) or deck.act("setup_sheet", {open = false})},
			ui.spacer{key = "gap", w = "grow"},
			page ~= "layout" and ui.button{key = "next", label = "Next", on_press = ui.intent("page", {page = page == "main" and "chats" or page == "chats" and "accounts" or "layout"})} or false,
			-- A click right after typing uses the field's latest draft, not a stale render.
			ui.button{key = "finish", label = "Finish", disabled = not ready, h = 32, weight = "semibold", pad = {0, 15},
				bg = ready and "hi" or "rail", fg = ready and "text_on_accent" or "muted", radius = "radius.md",
				on_press = ready and finish or nil},
		},
	}
end

return ui.component{
	id = "deckhand.setup",
	state = {schema = 2, defaults = {labels = {}}},
	select = function(v)
		local web = (v.client or {}).platform ~= "macos"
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
		return {setup = s, settings = v.settings or {}, host = status.host_name or "Deckhand host", allowed = status.allowed or {},
			picks = picks, error = (r.seq or 0) > opened and r.command == "setup_done" and not r.ok and r.error or nil,
			folders = folders, agents = s.agents or {}, run = s.run or {}, home = s.home_dir or "", suggested = s.suggested or "", why = s.why or "", web = web}
	end,
	render = function(p, st) return view(p, st) end,
	compact = function(p, st) return view(p, st, true) end,
	intents = {
		expand = function(st, a) st.expanded = st.expanded ~= a.id and a.id or nil end,
		pick = function(st) st.picking = not st.picking end,
		page = function(st, a) st.page, st.removing = a.page, nil end,
		label = function(st, a) st.labels[a.id] = a.value or "" end,
		remove = function(st, a) st.removing = a.id end,
		path = function(st, a) st[a.key], st[a.key .. "_seq"], st.picking = a.value or "", a.seq, false end,
		finish = function(st, a)
			local path = a.value or ((st.main_seq or 0) >= a.main_seq and st.main) or a.found
			local chats = ((st.chats_seq or 0) >= a.chats_seq and st.chats) or a.chats
			if a.web or path == "" then return end
			deck.actions.dispatch({action = "setup_done", args = {path = path, chats = chats}, kind = "native"})
		end,
	},
}
