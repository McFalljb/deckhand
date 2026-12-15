local METHODS = {clone = "Clone", worktree = "Worktree", copy = "Copy", symlink = "Symlink"}
local COLOR = {clone = "hi", worktree = "purple", copy = "green", symlink = "warm"}
local function trim(s) return ((s or ""):gsub("^%s+", ""):gsub("%s+$", "")) end
local function git(method) return method == "clone" or method == "worktree" end

local function matches(q, text)
	local hay = text:lower()
	for w in q:lower():gmatch("%S+") do if not hay:find(w, 1, true) then return false end end
	return true
end

-- Same inexpensive branch-name rules as dry_dock_branch_ok; no Git probe.
local function bad_branch(b)
	return #b > 200 or b:find("^[-/]") or b:find("[/.]$") or b:find("%.lock$") or b:find("%.%.")
		or b:find("@{") or b:find("[%s%c~^:?*%[\\]")
end

local function check(st, preview)
	local errors, seen, links, worktrees = {}, {}, 0, 0
	local name, hint = trim(st.name), ""
	if #name > 120 then hint = "Shorten the dock name to 120 bytes or less."
	elseif name == "" or name:find("[<>/\\]") then hint = "Enter a dock name without slashes or angle brackets."
	elseif #st.rows == 0 then hint = "Choose at least one folder." end
	for i, r in ipairs(st.rows) do
		local a = trim(r.alias)
		local key = a:lower()
		if #a > 64 then errors[i] = "Shorten the alias to 64 characters or less."
		elseif a == "" or a:find("[^%w%._%-]") then errors[i] = "Use letters, digits, . - _ with no spaces."
		elseif a:find("%.%.") or a:find("^[%.%-]") then errors[i] = "Don't start an alias with . or - or use .. in it."
		elseif seen[key] then errors[i] = "Duplicate alias (same as row " .. seen[key] .. ")"
		elseif not preview and trim(r.source):sub(1, 1) ~= "/" then errors[i] = "Enter the full folder path, starting with /."
		elseif git(r.method) and bad_branch(trim(r.branch)) then errors[i] = "Use a Git branch name without spaces, such as feature/checkout." end
		if errors[i] and hint == "" then hint = errors[i] end
		seen[key] = seen[key] or i
		if r.method == "symlink" then links = links + 1 end
		if r.method == "worktree" then worktrees = worktrees + 1 end
	end
	return hint, errors, links, worktrees
end

local function resources(rows)
	local out = {}
	for _, r in ipairs(rows) do
		local x = {alias = trim(r.alias), method = r.method, source_path = trim(r.source)}
		if git(r.method) and trim(r.branch) ~= "" then x.branch = trim(r.branch) end
		out[#out + 1] = x
	end
	return out
end

local function mode(tab) return deck.act("set_left_tab", {tab = tab, keep_layout = true}) end
local function method_tag(r)
	return ui.badge{key = "method", METHODS[r.method], icon = git(r.method) and "branch" or "folder", fg = COLOR[r.method], w = 90}
end

local HARNESS = {pi = "pi", claude = "Claude Code", codex = "Codex", agy = "Antigravity", copilot = "Copilot"}
local function agent(s)
	if not s then return "Choose agent" end
	local id = s.harness or s.agent or "pi"
	return HARNESS[id] or id
end

local function page(n, index, key, size, dock)
	local pages = math.max(1, math.ceil(n / size))
	local at = math.min(index or 1, pages)
	local controls = pages > 1 and ui.row{key = key .. "_pages", gap = 6,
		ui.button{key = key .. "_prev", label = "Previous", disabled = at == 1,
			on_press = at > 1 and ui.intent("page", {key = key, dock = dock, index = at - 1}) or nil},
		ui.text{key = "page", at .. " / " .. pages, tone = "muted", w = "grow"},
		ui.button{key = key .. "_next", label = "Next", disabled = at == pages,
			on_press = at < pages and ui.intent("page", {key = key, dock = dock, index = at + 1}) or nil}} or false
	return (at - 1) * size + 1, math.min(n, at * size), controls
end

local function open_action(p, d, tab, session)
	if not d then return nil end
	if not d.project then
		return ui.intent("new", {id = d.id, name = d.name, description = d.description})
	end
	if d.project == 0 and not p.add_dock and (d.root or "") == "" then return nil end
	local s = session or (p.sessions[d.project] or {})[1]
	-- An open session is definitive. Do not guess at the most recent session
	-- or offer New session while the cross-project index is still loading.
	if p.loading and not tab and not session and d.project > 0 and (not s or s.project_id) then return nil end
	return ui.intent("open", {project = d.project, root = d.root, folder_id = p.add_dock and d.id or nil, tab = tab,
		session = s and not s.project_id and s.id or nil, recent = s and s.project_id and (s.resume_id or s.id) or nil})
end

-- Match the Tools inventory: current resolution, workspace override, then library defaults.
local function active_tools(tools, project)
	local compare, column, cells = tools.compare or {}, nil, {}
	for i, w in ipairs(compare.workspaces or {}) do if w.project == project and project > 0 then column = i; break end end
	if column then
		for _, row in ipairs(compare.rows or {}) do cells[row.id] = (row.cells or {})[column] end
	end
	local n = 0
	for _, t in ipairs((tools.catalog or {}).items or {}) do
		local r = (tools.project or {}).id == project and t.here or cells[t.id] or not t["local"] and t.global
		if t.kind ~= "instructions" and r and r.on then n = n + 1 end
	end
	return n
end

local function description(p, d)
	local note = trim(d.description or p.notes[d.recipe])
	if note ~= "" then return note end
	local session = (p.sessions[d.project] or {})[1]
	if session and trim(session.title) ~= "" then return session.title end
	local n = #(d.resources or {})
	return n .. (n == 1 and " folder" or " folders") .. " in one workspace."
end

local function inspector(p, st, d, compact)
	local action = open_action(p, d)
	local template = st.templates
	local items = {}
	if d then
		local note = description(p, d)
		items[#items + 1] = ui.text{key = "dock_title", d.name, role = "heading", weight = "bold", wrap = true}
		if note ~= "" then items[#items + 1] = ui.text{key = "note", note, tone = "secondary", wrap = true} end
		items[#items + 1] = ui.button{key = "resume", label = template and "Use template" or "Open session",
			icon = not template and "file_shell" or nil, bg = ui.tokens.dock_accent or "green", fg = "text_on_accent", weight = "semibold",
			w = "grow", h = 30, disabled = not action, on_press = action}
		items[#items + 1] = ui.text{key = "folders_label", "FOLDERS", tone = "muted", weight = "medium"}
		local expanded = st.resources == d.id and not template
		for _, r in ipairs(d.resources or {}) do
			items[#items + 1] = ui.column{key = "folder:" .. r.alias, gap = 8, pad = {11, 13}, radius = "radius.md", bg = "selected", border = "line",
				ui.row{key = "summary", gap = 6,
					ui.text{key = "alias", r.alias .. "/", weight = "semibold", w = "grow", clip = true}, method_tag(r)},
				(r.source or "") ~= "" and ui.text{key = "path", r.source, tone = "secondary", wrap = true} or false,
				(r.branch or "") ~= "" and ui.text{key = "branch", r.branch, tone = "secondary", wrap = true} or false,
				r.live_write and ui.text{key = "warning", r.live_write_warning or (r.method == "worktree" and "Commits, branches and stashes made here are in the source repository." or "Edits affect the original."), fg = "warm", wrap = true} or false,
				expanded and r.mount and ui.text{key = "mount", r.mount, wrap = true} or false,
				expanded and ui.button{key = "remove", label = r.method == "symlink" and "Unlink" or "Remove", border = "line",
					disabled = p.web, on_press = not p.web and deck.act("dry_dock_remove_resource", {dock_id = d.id, alias = r.alias}) or nil} or false}
		end
		if not template then
			local more = st.more == d.id
			local tools = active_tools(p.view.tools or {}, d.project)
			local open_tools = open_action(p, d, "tools")
			items[#items + 1] = ui.column{key = "options", gap = 4,
				ui.button{key = "resources", icon = "folder", label = "Resources", desc = tostring(#d.resources), w = "grow", selected = expanded, on_press = ui.intent("resources", {id = d.id})},
				ui.button{key = "tools", icon = "file_package", label = "Tools", w = "grow", desc = tools .. " active",
					disabled = not open_tools, on_press = open_tools},
				p.web and ui.text{key = "local_only", p.local_note, tone = "muted", wrap = true} or false,
				ui.button{key = "more", label = "More options", icon = more and "chevron_down" or "chevron_right", tone = "muted", on_press = ui.intent("more", {id = d.id})},
				more and ui.column{key = "extras", gap = 4,
					ui.button{key = "duplicate", label = "Duplicate setup…", disabled = p.web,
						on_press = not p.web and ui.intent("new", {name = d.name .. " copy", dock = d.id}) or nil},
					ui.button{key = "save_template", label = "Save as template", disabled = p.web or #d.resources == 0,
						on_press = not p.web and #d.resources > 0 and ui.intent("save", {dock = d.id, name = d.name, description = p.notes[d.recipe] or ""}) or nil},
					ui.button{key = "reveal", label = "Reveal in Finder", disabled = not p.can_reveal or not d.root,
						on_press = p.can_reveal and d.root and deck.act("reveal_in_finder", {path = d.root}) or nil},
					ui.button{key = "manifest", label = "View manifest", on_press = ui.intent("manifest", {id = d.id})}} or false}
			if st.manifest == d.id then
				local lines = {d.name, d.root or "", "ID: " .. d.id, "Template: " .. ((d.recipe or "") ~= "" and d.recipe or "None")}
				for _, r in ipairs(d.resources) do
					lines[#lines + 1] = r.alias .. "/ · " .. r.method .. " · " .. (r.source or "") .. ((r.branch or "") ~= "" and " · " .. r.branch or "")
				end
				local details = {}
				for i, text in ipairs(lines) do details[i] = ui.text{key = "line:" .. i, text, wrap = true} end
				items[#items + 1] = ui.dialog{key = "manifest_dialog", title = "Dry Dock manifest", modal = true, w = 600, on_toggle = ui.intent("manifest"),
					ui.scroll{key = "details", max_h = 400, table.unpack(details)}, ui.button{key = "done", label = "Close", on_press = ui.intent("manifest")}}
			end
		end
	else items[1] = ui.text{key = "empty", template and "Select a template." or "Select a dock.", tone = "muted"} end
	return ui.column{key = "dock_inspector", bg = "rail", role = "complementary", w = compact and "grow" or 318, h = compact and "fit" or "grow",
		ui.row{key = "header", h = 47, pad = {0, 14},
			ui.text{key = "title", template and "Template" or "Dry Dock", weight = "semibold", w = "grow"},
			ui.button{key = "hide", icon = "sidebar_right", tone = "muted", pad = {0, 3}, on_press = deck.act("set_layout", {right_open = false})}},
		ui.separator{key = "line"},
		ui.scroll{key = "detail:" .. (d and d.id or ""), grow = not compact and 1 or nil, max_h = compact and 320 or nil,
			ui.column{key = "contents", gap = 13, pad = 15, table.unpack(items)}}}
end

local function yard(p, st, compact)
	local cards, list, picked = {}, {}, nil
	local template = st.templates
	for _, d in ipairs(template and p.recipes or p.docks) do
		local sessions = p.sessions[d.project] or {}
		local aliases, terms = {}, {d.name, d.id, description(p, d)}
		for _, x in ipairs(sessions) do terms[#terms + 1] = agent(x) .. " " .. (x.title or "") end
		for _, r in ipairs(d.resources or {}) do
			aliases[#aliases + 1] = r.alias
			terms[#terms + 1] = r.alias .. " " .. r.method .. " " .. (r.source or "")
		end
		if matches(st.query, table.concat(terms, " ")) then
			local folders = #aliases > 0 and table.concat(aliases, " / ") or "No folders"
			list[#list + 1] = {dock = d, subtitle = template and folders or agent(sessions[1]) .. " · " .. folders, sessions = sessions}
		end
	end
	local lo, hi, controls = page(#list, st.dock_page, "dock", compact and 6 or 12)
	for i = lo, hi do
		local d = list[i].dock
		if st.picked == d.id or not st.picked and (d.project or 0) > 0 and d.project == p.selected then picked = d end
	end
	picked = picked or (list[lo] and list[lo].dock)
	local details = p.right and inspector(p, st, picked, compact) or false
	for i = lo, hi do
		local entry, d = list[i], list[i].dock
		local active, action = d == picked, open_action(p, d)
		local key = (template and "recipe:" or "dock:") .. d.id
		local bg = active and (ui.tokens.dock_bg or "rail") or "bg_panel"
		local rows = {}
		local first, last, nav = page(#entry.sessions, st.session_dock == d.id and st.session_page or 1, "session", 3, d.id)
		for j = first, last do
			local x = entry.sessions[j]
			local title = trim(x.title) ~= "" and x.title or "Untitled session"
			rows[#rows + 1] = ui.button{key = (x.project_id and "recent:" or "open:") .. x.id, w = "grow", h = compact and 40 or 32,
				on_press = open_action(p, d, nil, x),
				ui.text{key = "title", title, w = "grow", clip = true},
				ui.text{key = "status", agent(x) .. (x.project_id and " · Recent" or " · Open"), tone = "muted"},
				ui.text{key = "resume", "Resume", fg = "dock_accent"}}
		end
		if not template and (d.project or 0) > 0 and d.project ~= p.selected then
			rows[#rows + 1] = ui.button{key = "load_recent", label = "Load recent sessions", tone = "secondary",
				on_press = deck.act("select_project", {project_id = d.project})}
		end
		cards[#cards + 1] = ui.column{key = "card:" .. key, pad = {2, 11}, radius = "radius.md", bg = bg,
			border = active and (ui.tokens.dock_line or "line") or "line",
			ui.row{key = "head", gap = 8, h = 59,
				ui.button{key = "pick:" .. d.id, w = "grow", h = 59, pad = {0, 2}, selected = active, bg = bg,
					on_press = ui.intent("pick", {id = d.id, show = not p.right}),
					ui.icon{key = "icon", name = template and "deck" or "anchor", fg = template and "hi" or (ui.tokens.dock_accent or "green")},
					ui.column{key = "summary", w = "grow", gap = 5,
						ui.text{key = "dock_title", d.name, weight = "semibold", clip = true},
						ui.text{key = "folders_summary", entry.subtitle, tone = "secondary", clip = true}}},
				ui.button{key = key, label = template and "Use →" or "Open →", h = compact and 40 or 29, pad = {0, 8}, border = "line", disabled = not action, on_press = action}},
			#rows > 0 and ui.column{key = "sessions", ui.separator{key = "line"}, nav, table.unpack(rows)} or false}
		if compact and active and details then cards[#cards + 1] = details end
	end
	local function tab(key, text, count, on)
		return ui.tab{key = key, label = text, h = 38, pad = {0, 9}, active = on, fg = on and "hi" or "muted",
			on_press = ui.intent("recipes", {templates = key == "recipes"}), ui.badge{key = "count", tostring(count), fg = "muted"}}
	end
	return ui.row{key = "dry_docks", grow = 1, bg = "bg", align = "start",
		ui.column{key = "yard", w = "grow", h = "grow",
			ui.row{key = "stripe", h = 2, bg = ui.tokens.dock_accent or "green"},
			ui.row{key = "header", h = 44, gap = 7, pad = {0, 11}, bg = ui.tokens.dock_bg or "rail",
				ui.icon{key = "anchor", name = "anchor", fg = ui.tokens.dock_accent or "green"}, ui.text{key = "title", "Dry Docks", weight = "semibold"},
				ui.spacer{key = "space", w = "grow"},
				ui.button{key = "back_session", label = "←  " .. p.back, clip = true, max_w = compact and 144 or 320, border = "line", h = 29, on_press = mode("sessions")},
				ui.button{key = "sidebar", icon = "sidebar_right", fg = p.right and "hi" or "muted", bg = p.right and "sel" or nil, pad = {0, 7},
					on_press = deck.act("set_layout", {right_open = not p.right})}},
			ui.row{key = "tabs", pad = {0, 10}, bg = "bg_panel", wrap = compact,
				ui.tabs{key = "sections", tab("docks", "Docks", #p.docks, not template), tab("recipes", "Templates", #p.recipes, template)}},
			ui.separator{key = "line"},
			ui.scroll{key = "items", grow = 1, ui.column{key = "body", gap = 13, pad = compact and 10 or {16, 22},
				ui.row{key = "banner", gap = 8, pad = compact and 12 or {14, 18}, min_h = 140, bg = ui.tokens.dock_bg or "rail", border = ui.tokens.dock_line or "line", radius = "radius.lg",
					ui.column{key = "copy", gap = 7, w = "grow",
						ui.text{key = "eyebrow", "DRY DOCK", tone = "muted", weight = "medium"},
						ui.text{key = "headline", "One session, multiple folders.", weight = "bold", role = "heading", wrap = true},
						ui.text{key = "summary", "A Dry Dock brings folders from different places into one workspace for your agent.", tone = "secondary", wrap = true},
						ui.row{key = "actions", gap = 8, wrap = true,
							ui.button{key = "new", label = "Create Dry Dock", icon = "plus", h = 30, weight = "semibold", bg = ui.tokens.dock_accent or "green", fg = "text_on_accent", on_press = ui.intent("new")},
							not (compact and p.web) and ui.button{key = "example", label = "Try an example", border = "line", h = 30,
								on_press = ui.intent("new", {name = "Storefront refresh", resources = p.example, example = true})} or false},
						p.web and ui.text{key = "host", p.local_note, tone = "muted", wrap = true} or false},
					not compact and ui.icon{key = "art", name = "anchor", fg = ui.tokens.dock_accent or "green"} or false},
				ui.field{key = "query", icon = "search", value = st.query, h = 33, bg = "bg_field", placeholder = "Find a dock, folder or agent", on_change = ui.intent("query")},
				p.loading and ui.text{key = "loading", "Loading recent sessions…", tone = "secondary"} or false,
				controls, #cards > 0 and ui.column{key = "cards", gap = 7, table.unpack(cards)} or ui.text{key = "empty", st.query ~= "" and "No matching docks or templates." or (template and "No templates yet" or "No Dry Docks yet"), tone = "muted"},
				compact and not picked and details or false}}},
		not compact and details or false}
end

local function sources(p, st, compact)
	local projects, folders, added = {}, st.folders, {}
	for i, r in ipairs(st.rows) do added[r.source] = i end
	local full = #st.rows >= 32
	local list = {}
	if not folders then for _, pr in ipairs(p.projects) do
		local name = (pr.name or "") ~= "" and pr.name or pr.label or "Project"
		local path = p.web and name or pr.cwd
		if matches(st.search, name .. " " .. path .. (p.open[pr.id] and " open" or "")) then
			list[#list + 1] = {name = name, path = path, project = pr}
		end
	end end
	local lo, hi, controls = page(#list, st.project_page, "project", 12)
	for i = lo, hi do
		local pr, name, path = list[i].project, list[i].name, list[i].path
		local opened, index = p.open[pr.id], added[path]
		local disabled = not index and (full or pr.missing)
		local action = index and ui.intent("remove_row", {row = index}) or ui.intent("add_row", {source = path,
			alias = name:gsub("[^%w%-_%.]", "-"), method = pr.repo == false and "copy" or "clone"})
		projects[#projects + 1] = ui.row{key = "project:" .. pr.id,
			ui.button{key = "add_project", w = "grow", h = 56, pad = {0, 5}, selected = index ~= nil,
				bg = index and (ui.tokens.dock_sel or "sel") or nil, disabled = disabled, on_press = not disabled and action or nil,
				ui.icon{key = "branch", name = pr.repo == false and "folder" or "branch", fg = "muted"},
				ui.column{key = "info", w = "grow", gap = 4,
					ui.row{key = "title", gap = 6,
						ui.text{key = "label", name, weight = "semibold", clip = true},
						opened and ui.badge{key = "open", "Open", fg = "muted", border = "line"} or false},
					ui.text{key = "path", p.web and "Host project" or path, fg = "muted", clip = true}},
				ui.icon{key = "state", name = index and "check" or "plus", fg = index and "green" or "muted"}}}
	end
	local add = not p.web and not full and trim(st.source):sub(1, 1) == "/" and trim(st.alias) ~= "" and ui.intent("add_row") or nil
	local function segment(key, title, on)
		return ui.button{key = key, label = title, h = 25, w = "grow", justify = "center", selected = on,
			bg = on and (ui.tokens.dock_sel or "sel") or nil, fg = on and (ui.tokens.dock_accent or "green") or "muted",
			on_press = ui.intent("folders", {on = key == "folders"})}
	end
	return ui.column{key = "sources", gap = 10, w = compact and "grow" or "40%", h = compact and "fit" or "grow", pad = {15, 14, 0, 14}, bg = "rail",
		ui.row{key = "modes", pad = 3, bg = "bg_field", border = "line", radius = "radius.md",
			segment("projects", "Projects", not folders), segment("folders", "Folders", folders)},
		folders and p.web and ui.text{key = "host_path", "Choose a folder path at your Mac · " .. p.host, tone = "secondary", wrap = true}
		or folders and ui.column{key = "custom", gap = 7,
			ui.field{key = "folder_source", value = st.source, placeholder = "/path/to/folder", bg = "bg_field", on_change = ui.intent("source"), on_submit = add},
			ui.field{key = "folder_alias", value = st.alias, placeholder = "Alias", bg = "bg_field", on_change = ui.intent("alias"), on_submit = add},
			ui.field{key = "folder_branch", value = st.branch, placeholder = "Branch (optional)", bg = "bg_field", on_change = ui.intent("branch"), on_submit = add},
			ui.button{key = "add_row", label = "Add folder", icon = "plus", bg = ui.tokens.dock_sel or "sel", fg = ui.tokens.dock_accent or "green",
				disabled = not add, on_press = add}}
		or ui.column{key = "pick", gap = 10, h = compact and "fit" or "grow",
			ui.field{key = "search", icon = "search", value = st.search, h = 33, bg = "bg_field", placeholder = "Find a folder…", on_change = ui.intent("search")},
			ui.text{key = "host", p.web and "Preview · " .. p.local_note or "This Mac · Open projects first", tone = "secondary", wrap = true}, controls,
			#projects > 0 and ui.scroll{key = "list", grow = not compact and 1 or nil, max_h = compact and 145 or nil, ui.column{key = "items", gap = 3, table.unpack(projects)}}
				or ui.text{key = "empty", "No matching projects", tone = "muted"}}}
end

local EXPLAIN = {
	clone = "A separate Git repository with committed files and history.",
	worktree = "A separate checkout. Branches, commits and stashes share the original Git repository.",
	copy = "A snapshot of the folder without Git history or sign-in files.",
	symlink = "A live link to the original files, not a copy.",
}

local function mount(i, r, err, advance)
	local picks = {}
	for _, m in ipairs({"clone", "worktree", "copy", "symlink"}) do
		picks[#picks + 1] = ui.tab{key = "method:" .. m, label = METHODS[m], selected = r.method == m,
			h = 27, pad = {0, 7}, fg = r.method == m and COLOR[m] or "muted",
			on_press = ui.intent("method", {row = i, method = m})}
	end
	return ui.column{key = "row:" .. i, gap = 6, pad = {11, 13}, bg = "selected", border = "line", radius = "radius.md", role = "group",
		ui.row{key = "fields", gap = 6, align = "center",
			ui.text{key = "slash", "/", fg = (ui.tokens.dock_accent or "green")},
			ui.field{key = "alias", value = r.alias, placeholder = "alias", bg = "bg_field", grow = 1, on_change = ui.intent("alias", {row = i}), on_submit = advance},
			ui.button{key = "remove", icon = "close", on_press = ui.intent("remove_row", {row = i})}},
		r.edit_source and ui.field{key = "source", value = r.source, bg = "bg_field", placeholder = "/path/to/" .. r.alias,
			on_change = ui.intent("source", {row = i}), on_submit = advance} or ui.text{key = "source", r.source, fg = "muted", wrap = true},
		ui.row{key = "methods", gap = 4, wrap = true, role = "toolbar", table.unpack(picks)},
		ui.text{key = "explain", EXPLAIN[r.method], tone = "secondary", wrap = true},
		git(r.method) and ui.field{key = "branch", value = r.branch, placeholder = "Branch (optional)", bg = "bg_field", on_change = ui.intent("branch", {row = i}), on_submit = advance} or false,
		(r.method == "worktree" or r.method == "symlink") and ui.badge{key = "live", r.method == "symlink" and "Edits affect the original." or "Shares Git data.", fg = "warm"} or false,
		err and ui.text{key = "error", err, tone = "error", role = "alert", wrap = true} or false}
end

local function setup(p, st, compact)
	local hint, errors, links, worktrees = check(st, p.web)
	local advance = hint == "" and ui.intent("review") or nil
	local rows = {}
	for i, r in ipairs(st.rows) do rows[i] = mount(i, r, errors[i], advance) end
	local split = compact and ui.column or ui.row
	return ui.column{key = "setup",
		split{key = "form", pad = {14, 19, 18, 19}, gap = 14, bg = "selected",
			ui.column{key = "dock_name", w = "grow", gap = 6,
				ui.text{key = "label", "Dock name", weight = "semibold"},
				ui.field{key = "name", value = st.name, bg = "bg_field", border = ui.tokens.dock_accent or "green", focus_order = 1, h = 37, placeholder = "e.g. Checkout redesign", on_change = ui.intent("name"), on_submit = advance}},
			ui.column{key = "template_note", w = "grow", gap = 6,
				ui.text{key = "label", "Template note · optional", weight = "semibold"},
				ui.field{key = "note", value = st.note, bg = "bg_field", h = 37, placeholder = "Saved only with a template", on_change = ui.intent("note"), on_submit = advance}},
			ui.column{key = "agent", gap = 6, ui.text{key = "label", "Agent", weight = "semibold"},
				ui.row{key = "hint", h = 37, pad = {0, 10}, bg = "bg_field", radius = "radius.md", ui.text{key = "details", "Choose in New session", tone = "secondary"}}}},
		ui.separator{key = "form_line"},
		split{key = "split", h = compact and "fit" or 525, align = compact and "stretch" or "start",
			sources(p, st, compact),
			not compact and ui.column{key = "divider", w = 1, h = "grow", bg = "line"} or false,
			ui.column{key = "inside", pad = {18, 20, 0, 20}, gap = 11, w = "grow", h = compact and "fit" or "grow",
				ui.row{key = "header", gap = 6,
					ui.text{key = "title", "Inside this dock", weight = "bold", w = "grow"},
					ui.text{key = "count", #rows .. " selected", tone = "secondary"}},
				#rows > 0 and ui.scroll{key = "mounts", grow = not compact and 1 or nil, max_h = compact and 240 or nil, ui.column{key = "rows", gap = 9, table.unpack(rows)}}
					or ui.column{key = "empty", pad = {21, 26}, h = compact and "fit" or "grow",
						ui.text{key = "instructions", "Choose one or more projects or folders. Set each folder’s name and connection method here.", tone = "secondary", wrap = true}},
				ui.column{key = "note", gap = 10, pad = {0, 0, 10, 0}, ui.separator{key = "line"},
					links + worktrees > 0 and ui.text{key = "live_warning", links > 0 and (links .. " live link" .. (links == 1 and "" or "s") .. " · Changes reach the original.") or "Worktrees share live Git data.", fg = "warm", wrap = true}
						or ui.text{key = "isolated", "Curated workspace, not a sandbox. Folder selection does not restrict agent access.", tone = "secondary", wrap = true}}}},
		ui.separator{key = "footer_line"},
		ui.row{key = "actions", gap = 8, pad = {10, 18}, wrap = compact,
			ui.text{key = "hint", hint, w = "grow", tone = "secondary", wrap = true},
			ui.button{key = "cancel", label = p.direct and "Cancel" or "Back", tone = "muted", on_press = ui.intent("cancel", {direct = p.direct})},
			ui.button{key = "review", label = "Review setup →", h = 30, weight = "semibold", bg = hint ~= "" and "dock_sel" or ui.tokens.dock_accent or "green", fg = hint ~= "" and "muted" or "text_on_accent", disabled = hint ~= "",
				on_press = advance}}}
end

local function review(p, st)
	local hint, _, links, worktrees = check(st, p.web)
	local rows = {}
	for i, r in ipairs(st.rows) do
		rows[i] = ui.row{key = "mount:" .. i, gap = 8, align = "center", pad = 7, wrap = true,
			ui.text{key = "alias", (i == #st.rows and "└ " or "├ ") .. trim(r.alias) .. "/", weight = "semibold"},
			ui.text{key = "source", trim(r.source) .. (trim(r.branch) ~= "" and " · " .. trim(r.branch) or ""), grow = 1, fg = "muted", wrap = true},
			method_tag(r)}
	end
	local ok = hint == "" and not p.web and (links + worktrees == 0 or st.ack)
	local warning = links == 0 and "I understand that worktrees share the original repository’s Git data."
		or worktrees == 0 and "I understand that linked folders edit the original files."
		or "I understand that links edit original files and worktrees share Git data."
	return ui.column{key = "summary", gap = 14, pad = 18,
		ui.column{key = "banner", gap = 8, pad = 16, bg = (ui.tokens.dock_bg or "rail"), border = (ui.tokens.dock_line or "line"), radius = "radius.md",
			ui.text{key = "name", trim(st.name), weight = "bold", fg = (ui.tokens.dock_accent or "green")},
			ui.text{key = "agent", p.web and "Preview only · " .. p.local_note or "This Mac · Choose your agent in New session after opening the project.", fg = "muted", wrap = true}},
		ui.scroll{key = "tree", max_h = 310, ui.column{key = "paths", gap = 6,
			ui.text{key = "root", trim(st.name) .. "/", weight = "semibold"}, table.unpack(rows)}},
		links + worktrees > 0 and ui.toggle{key = "ack", label = warning, on = st.ack, fg = "warm", on_toggle = ui.intent("ack")} or false,
		ui.row{key = "actions", gap = 6, wrap = true,
			ui.button{key = "save_recipe", label = "Save as template", disabled = p.web, on_press = not p.web and ui.intent("save") or nil},
			ui.spacer{key = "space", grow = 1}, ui.button{key = "back", label = "← Back", on_press = ui.intent("back")},
			ui.button{key = "create", label = "Create & open project", bg = (ui.tokens.dock_accent or "green"), fg = "text_on_accent", disabled = not ok,
				on_press = ok and ui.intent("create", {direct = p.direct}) or nil}}}
end

local function wizard(p, st, compact)
	if compact and p.web then
		return ui.column{key = "handoff", pad = 16, gap = 10,
			ui.text{key = "title", "Create Dry Dock", weight = "semibold"},
			ui.text{key = "host", "Open Deckhand on desktop at your Mac · " .. p.host .. " to choose folders. You can open and resume docks here.", wrap = true},
			ui.button{key = "close", label = "Done", on_press = ui.intent("cancel", {direct = p.direct})}}
	end
	return ui.column{key = "dry_dock_wizard", role = "group", label = "Create Dry Dock", w = "grow", bg = "pop",
		ui.row{key = "head", h = 49, pad = {0, 18},
			ui.column{key = "title", w = "grow", gap = 2,
				ui.text{key = "heading", st.review and "Review Dry Dock" or "Create Dry Dock", role = "heading", weight = "semibold"},
				ui.text{key = "step", st.review and "/ 2 of 2" or "/ 1 of 2", tone = "muted"}},
			ui.button{key = "close", icon = "close", tone = "muted", pad = {0, 3}, on_press = ui.intent("cancel", {direct = p.direct})}},
		ui.separator{key = "head_line"}, st.review and review(p, st) or setup(p, st, compact)}
end

-- Never retain a draft or its live-write acknowledgement when the dialog closes.
local function reset(st)
	st.name, st.note, st.rows, st.recipe, st.review, st.ack = "", "", {}, nil, false, false
	st.alias, st.source, st.branch, st.search, st.folders = "", "", "", "", false
	st.creating, st.project_page = false, nil
end

-- Keep setup paths out of IR actions: 32 long paths can exceed a single
-- action's 16 KiB. Resolve the ID in the last projected list when invoked.
local docks, recipes
local function setup_rows(dock, recipe)
	for _, record in ipairs(dock and docks or recipes) do
		if record.id == (dock or recipe) then return record.resources end
	end
end

local defaults = {templates = false, query = ""}
reset(defaults)

return ui.component{
	id = "deckhand.dry_dock_create",
	state = {schema = 2, defaults = defaults},
	-- Wait for placement and state before subscribing: no tab inventory, and only
	-- the visible dock inspector reads Tools. Session history is already indexed.
	select = function(v)
		local ws = v.workspaces or {}
		docks, recipes = ws.docks or {}, ws.dock_recipes or {}
		return v
	end,
	render = function(v, st, ctx)
		local compact = ctx.profile == "compact"
		local ws, status = v.workspaces or {}, v.status or {}
		local web = (v.client or {}).platform == "web"
		local host = (ws.host or "") ~= "" and ws.host or "Deckhand host"
		local p = {view = v, web = web, add_dock = (status.allowed or {}).add_project == true,
			can_reveal = (status.allowed or {}).reveal_in_finder ~= false, host = host, local_note = "Create and edit at your Mac · " .. host,
			direct = status.focus_widget == "dry_dock" and ctx.placement ~= "yard", right = status.right_open ~= false,
			selected = ws.selected, docks = ws.docks or {}, recipes = ws.dock_recipes or {},
			projects = {}, open = {}, sessions = {}, notes = {}, example = {}}
		if p.direct and (st.review or compact and web) then return wizard(p, st, compact) end
		local ss, names, closed, current = v.sessions or {}, {}, {}, nil
		local seen = {}
		local function add(id, s)
			local list = p.sessions[id]
			if list then list[#list + 1] = s end
		end
		if not p.direct and not st.templates then
			for _, d in ipairs(p.docks) do if (d.project or 0) > 0 then p.sessions[d.project] = {} end end
		end
		for _, s in ipairs(ss.open or {}) do
			if not s.home and (s.project or 0) > 0 then
				if s.id == (ss.current or status.current_session) then current = s end
				p.open[s.project] = true
				if not p.direct and s.agent ~= "files" then
					add(s.project, s)
					if s.pi_session_id then seen[s.pi_session_id] = true end
				end
			end
		end
		for _, pr in ipairs(ws.items or {}) do
			names[pr.id] = (pr.name or "") ~= "" and pr.name or pr.label
			if pr.group ~= "chats" and (pr.machine or 0) == 0 and (web or (pr.cwd or "") ~= "") then
				local list = p.open[pr.id] and p.projects or closed
				list[#list + 1] = pr
			end
		end
		for _, pr in ipairs(closed) do p.projects[#p.projects + 1] = pr end
		if p.direct then return wizard(p, st, compact) end
		if next(p.sessions) then
			local library = v.library or {}
			p.loading = library.loading
			-- Prefer the core listing, including its hidden/gone decisions, to an
			-- older index entry. Resume by harness ID, never by memory handle.
			for _, history in ipairs({ss.history or {}, library.history or {}}) do
				for _, s in ipairs(history) do
					if p.sessions[s.project_id] and not seen[s.id] then
						seen[s.id] = true
						if not s.gone and (not s.hidden or ss.show_hidden) then add(s.project_id, s) end
					end
				end
			end
		end
		for _, d in ipairs(p.docks) do
			local list = p.sessions[d.project]
			if list then table.sort(list, function(a, b)
				if a == b then return false end
				if a == current or b == current then return a == current end
				if (a.project_id == nil) ~= (b.project_id == nil) then return not a.project_id end
				return (a.shown_at or a.updated_ts or 0) > (b.shown_at or b.updated_ts or 0)
			end) end
		end
		for _, r in ipairs(p.recipes) do p.notes[r.id] = r.description end
		p.back = current and names[current.project] or "Sessions"
		if current and (current.title or "") ~= "" then p.back = p.back .. " · " .. current.title end
		for i, alias in ipairs({"app", "docs"}) do
			local pr = p.projects[i]
			p.example[i] = {alias = alias, source = pr and not pr.missing and (web and names[pr.id] or pr.cwd) or "",
				method = i == 1 and (not pr or pr.repo ~= false) and "clone" or "copy"}
		end
		return ui.column{key = "dock_page", grow = 1, w = "grow",
			st.creating and ui.dialog{key = "dialog", w = compact and "grow" or st.review and 710 or 968, pad = 1, gap = 1, modal = true,
				on_toggle = ui.intent("cancel"), wizard(p, st, compact)} or false,
			yard(p, st, compact)}
	end,
	intents = {
		query = function(st, a) st.query, st.more, st.resources, st.dock_page = a.value or "", nil, nil, nil end,
		recipes = function(st, a) st.templates, st.dock_page, st.query, st.picked, st.more, st.resources = a.templates, nil, "", nil, nil, nil end,
		page = function(st, a)
			st[a.key .. "_page"] = a.index
			if a.key == "session" then st.session_dock = a.dock end
		end,
		pick = function(st, a)
			st.picked, st.more, st.resources = a.id, nil, nil
			if a.show then deck.actions.dispatch(deck.act("set_layout", {right_open = true})) end
		end,
		resources = function(st, a) if st.resources == a.id then st.resources = nil else st.resources = a.id end end,
		more = function(st, a) if st.more == a.id then st.more = nil else st.more = a.id end end,
		manifest = function(st, a) st.manifest = a.id end,
		open = function(st, a)
			if a.project > 0 then deck.actions.dispatch(deck.act("select_project", {project_id = a.project}))
			else deck.actions.dispatch(deck.act("add_project", a.folder_id and {folder_id = a.folder_id} or {cwd = a.root})) end
			if a.tab then deck.actions.dispatch(mode(a.tab)); return end
			if a.session then deck.actions.dispatch(deck.act("focus_session", {session = a.session}))
			elseif a.recent then deck.actions.dispatch(deck.act("open_session", {project_id = a.project, pi_session_id = a.recent})) end
			deck.actions.dispatch(mode("sessions"))
			if not a.session and not a.recent then deck.actions.dispatch(deck.act("set_focus", {widget = "picker:new_session"})) end
		end,
		save = function(st, a)
			local rows = st.rows
			if a.dock then rows = setup_rows(a.dock) end
			if not rows or #rows == 0 then return end
			deck.actions.dispatch(deck.act("dry_dock_recipe_save", {name = a.name or trim(st.name),
				description = a.description or trim(st.note), resources = resources(rows)}))
		end,
		new = function(st, a)
			local rows = a.resources or {}
			if a.id or a.dock then rows = setup_rows(a.dock, a.id) end
			if not rows then return end
			reset(st)
			st.creating, st.name, st.recipe, st.note = true, a.name or "", a.id, a.description or ""
			for i, r in ipairs(rows) do
				st.rows[i] = {alias = r.alias, source = r.source or "", method = r.method, branch = r.branch or "",
					edit_source = a.example and (r.source or "") == ""}
			end
		end,
		name = function(st, a) st.name = a.value or "" end,
		note = function(st, a) st.note = a.value or "" end,
		search = function(st, a) st.search, st.project_page = a.value or "", nil end,
		folders = function(st, a) st.folders = a.on end,
		alias = function(st, a) local r = st.rows[a.row] or st; r.alias = a.value or "" end,
		source = function(st, a) local r = st.rows[a.row] or st; r.source = a.value or "" end,
		branch = function(st, a) local r = st.rows[a.row] or st; r.branch = a.value or "" end,
		method = function(st, a)
			local r = st.rows[a.row]
			r.method = a.method
			if not git(a.method) then r.branch = "" end
		end,
		add_row = function(st, a)
			if #st.rows >= 32 then return end
			st.rows[#st.rows + 1] = {alias = a.alias or st.alias, source = a.source or st.source, method = a.method or "clone", branch = a.source and "" or st.branch}
			if not a.source then st.alias, st.source, st.branch = "", "", "" end
		end,
		remove_row = function(st, a) table.remove(st.rows, a.row) end,
		cancel = function(st, a)
			reset(st)
			if a.direct then deck.actions.dispatch(deck.act("set_focus", {widget = ""})) end
		end,
		review = function(st) st.review, st.ack = true, false end,
		back = function(st) st.review, st.ack = false, false end,
		ack = function(st) st.ack = not st.ack end,
		create = function(st, a)
			local hint, _, links, worktrees = check(st)
			if not st.review or hint ~= "" or (links + worktrees > 0 and not st.ack) then return end
			deck.actions.dispatch(deck.act("dry_dock_create", {name = trim(st.name), resources = resources(st.rows), recipe_id = st.recipe, open = true}))
			reset(st)
			if a.direct then deck.actions.dispatch(deck.act("set_focus", {widget = ""})) end
			deck.actions.dispatch(mode("sessions"))
		end,
	},
}
