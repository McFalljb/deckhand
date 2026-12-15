-- deckhand.setup: Set up Deckhand (the first run, and Deckhand › Set up Deckhand…; focus "setup",
-- placed by ui/deckhand/root.lua as a dialog). The agents found on this Mac (installed or not:
-- looked for, never run), and the main folder (sessions/, jobs/, memory/, atlas/ and chats/ live
-- there): the one set, else the one found in pi's AGENTS.md or Claude Code's CLAUDE.md, else
-- typed. Finish (or Enter in the field) sets it and closes (setup_done: the window's own,
-- set_home_dir with the sheet's close: it opens by itself no more); Skip and Esc close it too
-- (setup_sheet{open = false}). Reads deck.view.window.setup (the window's, while it is open: a
-- browser never sets up this Mac) and .client.

local function folder(p, st)
	if st.typed then return st.path end
	if p.home ~= "" then return p.home end
	return p.suggested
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

local function view(p, st, compact)
	local busy = p.run.status == "running"
	local path = folder(p, st)
	local ready = not p.web and not busy and path ~= ""
	local options = {}
	for _, candidate in ipairs(p.folders) do
		if candidate ~= path then
			options[#options + 1] = ui.menu_item{key = "path:" .. #options, label = candidate, icon = "folder", h = 28, clip = true,
				on_press = ui.intent("path", {value = candidate})}
		end
	end
	return ui.column{key = "setup", w = compact and "grow" or 504, gap = 11, role = "region", label = "Set up Deckhand",
		ui.text{key = "intro", "Choose where Deckhand keeps your work and check which agents are ready.", tone = "muted", wrap = true},
		-- Layout-only containers leave folder and found directly addressable by their original paths.
		ui.column{key = "", gap = 7, pad = 12, bg = "rail", border = "line", radius = "radius.md",
			ui.row{key = "", gap = 6,
				ui.text{key = "folder_title", "Main folder", weight = "semibold", w = "grow"},
				#options > 0 and ui.button{key = "pick", label = st.picking and "Cancel" or "Pick…", icon = "folder_open", h = 28, fg = "hi",
					bg = "pop", radius = "radius.md", disabled = p.web, on_press = ui.intent("pick")} or false,
			},
			ui.text{key = "folder_hint", "Deckhand creates folders for sessions, jobs, memory, Atlas and chats here.", tone = "muted", wrap = true},
			ui.field{key = "folder", value = path, placeholder = "~/Notes", bg = "bg_field", w = "grow", h = 32, disabled = p.web or busy,
				on_change = ui.intent("path"), on_submit = ui.intent("finish", {found = path})},
			st.picking and #options > 0 and ui.scroll{key = "choices", max_h = 112, ui.menu{key = "paths", table.unpack(options)}} or false,
			(not st.typed and p.home == "" and p.why ~= "") and ui.text{key = "found", "Found: " .. p.why, tone = "secondary", wrap = true} or false,
		},
		p.web and ui.text{key = "web", "Set up Deckhand at the Mac it runs on", tone = "muted"} or ui.column{key = "checklist", gap = 6,
			ui.row{key = "heading", align = "center",
				ui.text{key = "agents_title", "Agents on this Mac", weight = "semibold", w = "grow"},
				ui.button{key = "refresh", label = "Check again", h = 26, fg = "hi", disabled = busy, on_press = {kind = "native", action = "setup_refresh"}}},
			ui.text{key = "hint", "Expand an agent to review its checks. Copy commands to run in your terminal.", tone = "muted", wrap = true},
			p.run.status and ui.text{key = "run", p.run.item .. " · " .. p.run.status .. (p.run.exit and " · " .. p.run.exit or ""),
				tone = p.run.status == "failed" and "error" or busy and "waiting" or "done", live = "polite", wrap = true} or false,
			ui.scroll{key = "agents", max_h = compact and 196 or 244, pad = 6, bg = "rail", border = "line", radius = "radius.md", role = "list",
				table.unpack(checklist(p, st, busy))}},
		ui.row{key = "buttons", gap = 6,
			ui.button{key = "skip", label = "Skip", tone = "secondary", h = 29, disabled = busy, on_press = deck.act("setup_sheet", {open = false})},
			ui.spacer{key = "gap", w = "grow"},
			-- A click right after typing uses the field's latest draft, not a stale render.
			ui.button{key = "finish", label = "Finish", disabled = not ready, h = 32, weight = "semibold", pad = {0, 15},
				bg = ready and "hi" or "rail", fg = ready and "text_on_accent" or "muted", radius = "radius.md",
				on_press = ui.intent("finish", {found = p.home ~= "" and p.home or p.suggested})},
		},
	}
end

return ui.component{
	id = "deckhand.setup",
	state = {schema = 1, defaults = {path = "", typed = false}},
	select = function(v)
		local web = (v.client or {}).platform ~= "macos"
		local s = not web and (v.window or {}).setup or {}
		local folders = choices(s, (v.workspaces or {}).items or {})
		return {folders = folders, agents = s.agents or {}, run = s.run or {}, home = s.home_dir or "", suggested = s.suggested or "", why = s.why or "", web = web}
	end,
	render = function(p, st) return view(p, st) end,
	compact = function(p, st) return view(p, st, true) end,
	intents = {
		expand = function(st, a) st.expanded = st.expanded ~= a.id and a.id or nil end,
		pick = function(st) st.picking = not st.picking end,
		path = function(st, a) st.path, st.typed, st.picking = a.value or "", true, false end,
		-- Enter in the field (its text) or Finish (the text the field last gave): the main folder set,
		-- the sheet closed
		finish = function(st, a)
			if a.value ~= nil then st.path, st.typed = a.value, true end
			local path = st.typed and st.path or (a.found or "")
			if path == "" then return end
			deck.actions.dispatch({action = "setup_done", args = {path = path}, kind = "native"})
		end,
	},
}
