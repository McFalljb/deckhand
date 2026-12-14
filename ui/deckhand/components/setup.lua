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

local function view(p, st, compact)
	local rows = {}
	for _, h in ipairs(p.harnesses) do
		rows[#rows + 1] = ui.row{key = "harness:" .. h.id, gap = 9, h = 29,
			ui.icon{key = "icon", name = "harness_" .. h.id, fg = h.installed and "hi" or "muted"},
			ui.text{key = "name", h.name, weight = "medium", w = "grow"},
			h.id == "agy" and not h.installed and not p.web and ui.button{key = "install", label = "Install", h = 26, on_press = deck.act("install_agy", {})} or false,
			ui.badge{key = "state", h.installed and "Installed" or "Not installed", tone = h.installed and "done" or "muted"},
		}
	end
	if #rows == 0 then rows[1] = ui.text{key = "none", "Looking for your agents…", tone = "muted"} end
	local path = folder(p, st)
	local ready = not p.web and path ~= ""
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
			ui.field{key = "folder", value = path, placeholder = "~/Notes", bg = "bg_field", w = "grow", h = 32, disabled = p.web,
				on_change = ui.intent("path"), on_submit = ui.intent("finish", {found = path})},
			st.picking and #options > 0 and ui.scroll{key = "choices", max_h = 112, ui.menu{key = "paths", table.unpack(options)}} or false,
			(not st.typed and p.home == "" and p.why ~= "") and ui.text{key = "found", "Found: " .. p.why, tone = "secondary", wrap = true} or false,
		},
		ui.text{key = "agents_title", "Agents on this Mac", weight = "semibold"},
		ui.column{key = "agents", gap = 2, pad = {7, 12}, bg = "rail", border = "line", radius = "radius.md", role = "list", table.unpack(rows)},
		p.web and ui.text{key = "web", "Set up Deckhand at the Mac it runs on", tone = "muted"} or false,
		ui.row{key = "buttons", gap = 6,
			ui.button{key = "skip", label = "Skip", tone = "secondary", h = 29, on_press = deck.act("setup_sheet", {open = false})},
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
		local s = (v.window or {}).setup or {}
		local folders = choices(s, (v.workspaces or {}).items or {})
		return {folders = folders, harnesses = s.harnesses or {}, home = s.home_dir or "", suggested = s.suggested or "", why = s.why or "",
			web = (v.client or {}).platform == "web"}
	end,
	render = function(p, st) return view(p, st) end,
	compact = function(p, st) return view(p, st, true) end,
	intents = {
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
