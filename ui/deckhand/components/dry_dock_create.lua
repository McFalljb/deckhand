local METHODS = {clone = "Clone", worktree = "Worktree", copy = "Copy", symlink = "Symlink"}
local k = ui.kit
local function local_window(v)
	local client = v.client or {}
	if (client.caps or {}).local_window ~= nil then return client.caps.local_window end
	return client.platform ~= "web"
end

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
	return ui.badge{key = "method", METHODS[r.method], icon = git(r.method) and "branch" or "folder", fg = "text_secondary"}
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
	local controls = pages > 1 and ui.row{key = key .. "_pages", gap = 8,
		k.button{key = key .. "_prev", label = "Previous", disabled = at == 1,
			on_press = at > 1 and ui.intent("page", {key = key, dock = dock, index = at - 1}) or nil},
		ui.text{key = "page", at .. " / " .. pages, fg = "text_secondary", w = "grow"},
		k.button{key = key .. "_next", label = "Next", disabled = at == pages,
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
		items[#items + 1] = ui.text{key = "dock_title", d.name, role = "heading", weight = "semibold", wrap = true}
		if note ~= "" then items[#items + 1] = ui.text{key = "note", note, fg = "text_secondary", wrap = true} end
		items[#items + 1] = k.button{key = "resume", label = template and "Use template" or "Open session",
			icon = not template and "chat" or nil,
			w = "grow", disabled = not action, on_press = action}
		items[#items + 1] = k.section{key = "folders_label", label = "Folders"}
		local expanded = st.resources == d.id and not template
		for _, r in ipairs(d.resources or {}) do
			items[#items + 1] = k.card{key = "folder:" .. r.alias,
				ui.row{key = "summary", gap = 8,
					ui.text{key = "alias", r.alias .. "/", weight = "semibold", w = "grow", clip = true}, method_tag(r)},
				(r.source or "") ~= "" and ui.text{key = "path", r.source, fg = "text_secondary", wrap = true} or false,
				(r.branch or "") ~= "" and ui.text{key = "branch", r.branch, fg = "text_secondary", wrap = true} or false,
				r.live_write and ui.text{key = "warning", r.live_write_warning or (r.method == "worktree" and "Commits, branches and stashes made here are in the source repository." or "Edits affect the original."), fg = "text", wrap = true} or false,
				expanded and r.mount and ui.text{key = "mount", r.mount, wrap = true} or false,
				expanded and k.button{key = "remove", label = r.method == "symlink" and "Unlink" or "Remove", intent = "danger",
					disabled = p.web, on_press = not p.web and deck.act("dry_dock_remove_resource", {dock_id = d.id, alias = r.alias}) or nil} or false}
		end
		if not template then
			local more = st.more == d.id
			local tools = active_tools(p.view.tools or {}, d.project)
			local open_tools = open_action(p, d, "tools")
			items[#items + 1] = ui.column{key = "options", gap = 4,
				k.button{key = "resources", icon = "folder", label = "Resources", desc = tostring(#d.resources), w = "grow", selected = expanded, on_press = ui.intent("resources", {id = d.id})},
				k.button{key = "tools", icon = "file_package", label = "Tools", w = "grow", desc = tools .. " enabled",
					disabled = not open_tools, on_press = open_tools},
				p.web and ui.text{key = "local_only", p.local_note, fg = "text_secondary", wrap = true} or false,
				k.button{key = "more", label = "More options", icon = more and "chevron_down" or "chevron_right", tone = "secondary", on_press = ui.intent("more", {id = d.id})},
				more and ui.column{key = "extras", gap = 4,
					k.button{key = "duplicate", label = "Duplicate setup…", disabled = p.web,
						on_press = not p.web and ui.intent("new", {name = d.name .. " copy", dock = d.id}) or nil},
					k.button{key = "save_template", label = "Save as template", disabled = p.web or #d.resources == 0,
						on_press = not p.web and #d.resources > 0 and ui.intent("save", {dock = d.id, name = d.name, description = p.notes[d.recipe] or ""}) or nil},
					k.button{key = "reveal", label = "Reveal in Finder", disabled = not p.can_reveal or not d.root,
						on_press = p.can_reveal and d.root and deck.act("reveal_in_finder", {path = d.root}) or nil},
					k.button{key = "manifest", label = "View manifest", on_press = ui.intent("manifest", {id = d.id})}} or false}
			if st.manifest == d.id then
				local lines = {d.name, d.root or "", "ID: " .. d.id, "Template: " .. ((d.recipe or "") ~= "" and d.recipe or "None")}
				for _, r in ipairs(d.resources) do
					lines[#lines + 1] = r.alias .. "/ · " .. r.method .. " · " .. (r.source or "") .. ((r.branch or "") ~= "" and " · " .. r.branch or "")
				end
				local details = {}
				for i, text in ipairs(lines) do details[i] = ui.text{key = "line:" .. i, text, wrap = true} end
				items[#items + 1] = k.dialog{key = "manifest_dialog", label = "Dry Dock manifest", w = compact and "grow" or 530, on_toggle = ui.intent("manifest"),
					ui.scroll{key = "details", max_h = 400, table.unpack(details)}}
			end
		end
	else items[1] = ui.text{key = "empty", template and "Select a template." or "Select a dock.", fg = "text_secondary"} end
	return ui.column{key = "dock_inspector", bg = "bg_sidebar", role = "complementary", w = compact and "grow" or 318, h = compact and "fit" or "grow",
		ui.row{key = "header", min_h = 48, pad = {0, 12},
			ui.text{key = "title", template and "Template" or "Dry Dock", weight = "semibold", w = "grow"},
			k.icon_button{key = "hide", label = "Hide Dry Dock Inspector", icon = "sidebar_right", on_press = deck.act("set_layout", {right_open = false})}},
		ui.separator{key = "line"},
		ui.scroll{key = "detail:" .. (d and d.id or ""), grow = not compact and 1 or nil, max_h = compact and 320 or nil,
			ui.column{key = "contents", gap = 12, pad = 16, table.unpack(items)}}}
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
		local rows = {}
		local first, last, nav = page(#entry.sessions, st.session_dock == d.id and st.session_page or 1, "session", 3, d.id)
		for j = first, last do
			local x = entry.sessions[j]
			local title = trim(x.title) ~= "" and x.title or "Untitled session"
			rows[#rows + 1] = k.button{key = (x.project_id and "recent:" or "open:") .. x.id, label = "Resume " .. title, intent = "quiet", hide_label = true, w = "grow",
				on_press = open_action(p, d, nil, x),
				ui.text{key = "title", title, w = "grow", clip = true},
				ui.text{key = "status", agent(x) .. (x.project_id and " · Recent" or " · Open"), fg = "text_secondary"},
				ui.text{key = "resume", "Resume", fg = "dock_accent"}}
		end
		if not template and (d.project or 0) > 0 and d.project ~= p.selected then
			rows[#rows + 1] = k.button{key = "load_recent", label = "Load recent sessions", tone = "secondary",
				on_press = deck.act("select_project", {project_id = d.project})}
		end
		-- One row of the list card: the selected dock is tinted in the Dry Docks teal; its
		-- sessions sit under its name.
		cards[#cards + 1] = ui.column{key = "card:" .. key, pad = {4, 8}, gap = 2, radius = "radius.md",
			bg = active and "dock_sel" or nil, border = active and "dock_line" or nil,
			ui.row{key = "head", gap = 8, min_h = 48, align = "center",
				k.button{key = "pick:" .. d.id, label = d.name, hide_label = true, intent = "quiet", w = "grow", selected = active, selected_bg = "dock_sel",
					on_press = ui.intent("pick", {id = d.id, show = not p.right}),
					ui.icon{key = "icon", name = template and "deck" or "anchor", fg = template and "text" or "dock_accent"},
					ui.column{key = "summary", w = "grow", gap = 2,
						ui.text{key = "dock_title", d.name, weight = "medium", clip = true},
						ui.text{key = "folders_summary", entry.subtitle, fg = "text_secondary", clip = true}}},
				k.button{key = key, label = template and "Use →" or "Open →", disabled = not action, on_press = action}},
			#rows > 0 and ui.column{key = "sessions", gap = 0, pad = {0, 0, 4, 24}, nav, table.unpack(rows)} or false}
		if compact and active and details then cards[#cards + 1] = details end
	end
	local function tab(key, text, count, on)
		return ui.tab{key = key, label = text, min_h = 32, pad = {0, 8}, active = on, fg = on and "text" or "text_secondary",
			on_press = ui.intent("recipes", {templates = key == "recipes"}), ui.badge{key = "count", tostring(count), fg = "text_secondary"}}
	end
	local intro = "One session, multiple folders. Choose folders from different places and decide how each connects."
	return ui.row{key = "dry_docks", grow = 1, bg = "bg_app", align = "start",
		ui.column{key = "yard", w = "grow", h = "grow",
			ui.row{key = "stripe", w = "grow", h = 2, bg = "dock_accent"},
			ui.row{key = "header", min_h = 48, gap = 8, align = "center", pad = {0, 12, 0, p.clearance and 48 or 16}, bg = "dock_bg",
				ui.icon{key = "anchor", name = "anchor", fg = "dock_accent"}, ui.text{key = "title", "Dry Docks", weight = "medium"},
				ui.spacer{key = "space", w = "grow"},
				k.button{key = "back_session", label = "←  " .. p.back, intent = "quiet", clip = true, max_w = compact and 144 or 320, on_press = mode("sessions")},
				not details and k.icon_button{key = "sidebar", icon = "sidebar_right", label = "Toggle Dry Dock Inspector",
					on_press = deck.act("set_layout", {right_open = true})} or false},
			ui.separator{key = "line"},
			-- A contained page: one centred column, as in Jobs and Settings, however wide the window.
			ui.scroll{key = "items", grow = 1, ui.column{key = "frame", w = "grow", align = "center", pad = compact and 12 or {28, 32, 32, 32},
				ui.column{key = "body", w = "grow", max_w = 760, gap = compact and 12 or 16,
					ui.row{key = "banner", w = "grow", gap = 16, align = "center", pad = compact and 12 or {16, 20},
						bg = "dock_bg", border = "dock_line", radius = "radius.lg",
						ui.column{key = "copy", w = "grow", gap = 8,
						ui.row{key = "head", w = "grow", gap = 8, align = "center", min_h = 32,
							ui.text{key = "title", "Dry Docks", size = "heading", weight = "semibold", role = "heading", w = "grow", wrap = true},
						ui.row{key = "actions", gap = 8, wrap = true,
							not (compact and p.web) and k.button{key = "example", label = "Try an example",
								on_press = ui.intent("new", {name = "Storefront refresh", resources = p.example, example = true})} or false,
							k.button{key = "new", label = "Create Dry Dock", icon = "plus", intent = "primary", on_press = ui.intent("new")}}},
						ui.text{key = "desc", intro, fg = "text_secondary", wrap = true},
						p.web and ui.text{key = "host", compact and p.local_note or "Opens a preview here · create and edit at your Mac · " .. p.host, fg = "text_secondary", wrap = true} or false},
						not compact and ui.icon{key = "art", name = "anchor", w = 40, h = 40, fg = "dock_accent"} or false},
					ui.column{key = "tabs", w = "grow", gap = 0,
						ui.tabs{key = "sections", tab("docks", "Docks", #p.docks, not template), tab("recipes", "Templates", #p.recipes, template)},
						ui.separator{key = "line"}},
					ui.field{key = "query", label = "Search Dry Docks", icon = "search", value = st.query, min_h = 32, bg = "bg_field", placeholder = "Find a dock, folder or agent", on_change = ui.intent("query")},
					p.loading and k.feedback{key = "loading", label = "Loading recent sessions…", kind = "loading"} or false,
					#cards > 0 and k.group{key = "cards", table.unpack(cards)} or k.empty{key = "empty", icon = "anchor", pad = {24, 16},
						label = st.query ~= "" and "No matching docks or templates" or (template and "No templates yet" or "No Dry Docks yet"),
						action = st.query ~= "" and k.button{key = "clear", label = "Clear search", on_press = ui.intent("query", {value = ""})} or nil},
					controls,
					compact and not picked and details or false}}}},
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
			k.list_row{key = "add_project", label = name, icon = pr.repo == false and "folder" or "branch",
				secondary = p.web and "Host project" or path, secondary_elide = "middle", meta = pr.missing and "Missing" or opened and "Open" or nil,
				status = ui.icon{key = "state", name = index and "check" or "plus", fg = index and "dock_accent" or "text_secondary"},
				selected = index ~= nil, disabled = disabled, on_press = not disabled and action or nil}}
	end
	local add = not p.web and not full and trim(st.source):sub(1, 1) == "/" and trim(st.alias) ~= "" and ui.intent("add_row") or nil
	return ui.column{key = "sources", gap = 12, w = compact and "grow" or "40%", pad = 16,
		k.segmented{key = "modes", label = "Folder sources", value = folders and "folders" or "projects",
			options = {{"projects", "Projects", "projects"}, {"folders", "Folders", "folders"}},
			action = function(v) return ui.intent("folders", {on = v == "folders"}) end},
		folders and p.web and k.feedback{key = "host_path", kind = "mac", label = "Choose folder paths", host = p.host, detail = "Dry Docks use folders on the host."}
		or folders and ui.column{key = "custom", gap = 8,
			k.field{key = "folder_source", label = "Folder path", value = st.source, placeholder = "/path/to/folder", on_change = ui.intent("source"), on_submit = add},
			k.field{key = "folder_alias", label = "Folder alias", value = st.alias, on_change = ui.intent("alias"), on_submit = add},
			k.field{key = "folder_branch", label = "Branch (optional)", value = st.branch, on_change = ui.intent("branch"), on_submit = add},
			k.button{key = "add_row", label = "Add folder", icon = "plus", disabled = not add, on_press = add}}
		or ui.column{key = "pick", gap = 8,
			ui.field{key = "search", label = "Find a folder", icon = "search", value = st.search, min_h = 32, bg = "bg_field", border = "line_strong", placeholder = "Find a folder…", on_change = ui.intent("search")},
			ui.text{key = "host", p.web and "Preview · " .. p.local_note or p.host .. " · Open projects first", size = "caption", fg = "text_secondary", wrap = true}, controls,
			#projects > 0 and ui.column{key = "list", gap = 4, table.unpack(projects)} or k.feedback{key = "empty", label = st.search ~= "" and "No matching projects" or "No available projects",
				action = st.search ~= "" and k.button{key = "clear", label = "Clear search", on_press = ui.intent("search", {value = ""})} or nil}}}

end

local EXPLAIN = {
	clone = "A separate Git repository with committed files and history.",
	worktree = "A separate checkout. Branches, commits and stashes share the original Git repository.",
	copy = "A snapshot of the folder without Git history or sign-in files.",
	symlink = "A live link to the original files, not a copy.",
}

local function mount(i, r, err, advance)
	local picks = {}
	for _, m in ipairs({"clone", "worktree", "copy", "symlink"}) do picks[#picks + 1] = {m, METHODS[m], "method:" .. m} end
	local live = (r.method == "worktree" or r.method == "symlink") and (r.method == "symlink" and "Edits affect the original." or "Shares Git data.")
	return ui.column{key = "row:" .. i, role = "group", label = "Folder " .. i, w = "grow", gap = 10, pad = {12, 16},
		ui.row{key = "fields", gap = 8, align = "end",
			k.field{key = "alias", label = "Folder alias", value = r.alias, on_change = ui.intent("alias", {row = i}), on_submit = advance},
			k.icon_button{key = "remove", label = "Remove folder", icon = "close", on_press = ui.intent("remove_row", {row = i})}},
		r.edit_source and k.field{key = "source", label = "Folder path", value = r.source, placeholder = "/path/to/" .. r.alias,
			on_change = ui.intent("source", {row = i}), on_submit = advance} or ui.text{key = "source", r.source, fg = "text_secondary", elide = "middle", clip = true, w = "grow"},
		k.segmented{key = "methods", label = "Folder connection", value = r.method, wrap = true, options = picks,
			action = function(m) return ui.intent("method", {row = i, method = m}) end},
		ui.text{key = "explain", EXPLAIN[r.method], size = "caption", fg = "text_secondary", wrap = true},
		git(r.method) and k.field{key = "branch", label = "Branch (optional)", value = r.branch, on_change = ui.intent("branch", {row = i}), on_submit = advance} or false,
		live and ui.row{key = "live", gap = 6, align = "center", role = "status",
			ui.icon{key = "glyph", name = "alert", fg = "text_secondary"}, ui.text{key = "text", live, wrap = true, w = "grow"}} or false,
		err and ui.text{key = "error", err, tone = "error", role = "alert", wrap = true} or false}
end

local function setup(p, st, compact)
	local hint, errors, links, worktrees = check(st, p.web)
	local advance = hint == "" and ui.intent("review") or nil
	local rows = {}
	for i, r in ipairs(st.rows) do rows[i] = mount(i, r, errors[i], advance) end
	local split = compact and ui.column or ui.row
	local function input(key, label, value, placeholder, change, order)
		return ui.field{key = key, label = label, w = compact and "grow" or 320, min_h = 32, bg = "bg_field", border = "line_strong", radius = "radius.md",
			value = value, placeholder = placeholder, focus_order = order, on_change = change, on_submit = advance}
	end
	return ui.column{key = "setup", w = "grow", h = "grow",
		ui.scroll{key = "body", grow = 1, max_h = 440, gap = 0,
			ui.column{key = "form", w = "grow", pad = {12, 24, 16, 24},
				k.group{key = "details",
					k.setting{key = "dock_name", label = "Dock name", pad = {6, 16}, min_h = 48, control = input("name", "Dock name", st.name, "e.g. Checkout redesign", ui.intent("name"), 1)},
					k.setting{key = "dock_note", label = "Template note", desc = "Optional. Saved only with a template.", pad = {6, 16},
						control = input("note", "Template note", st.note, "Describe this setup", ui.intent("note"))}}},
			ui.separator{key = "form_line"},
			split{key = "split", align = "start", gap = 0,
				sources(p, st, compact),
				not compact and ui.separator{key = "split_line"} or false,
				ui.column{key = "inside", pad = 16, gap = 12, w = "grow",
					k.group{key = "header", label = "Selected folders", count = #rows, table.unpack(rows)},
					#rows == 0 and k.feedback{key = "empty", label = "Choose projects or folders", detail = "Give each folder a name and choose how it connects. Pick an agent in New session after opening the project."} or false,
					links + worktrees > 0 and ui.row{key = "live_warning", gap = 6, align = "center", role = "status",
						ui.icon{key = "glyph", name = "alert", fg = "text_secondary"},
						ui.text{key = "text", links > 0 and (links .. " live link" .. (links == 1 and "" or "s") .. " · Changes reach the original.") or "Worktrees share live Git data.", wrap = true, w = "grow"}}
						or ui.row{key = "isolated", gap = 6, align = "center",
							ui.icon{key = "glyph", name = "info", fg = "text_secondary"},
							ui.text{key = "text", "Not a sandbox. Folder selection does not restrict agent access.", size = "caption", fg = "text_secondary", wrap = true, w = "grow"}}}}},
		ui.separator{key = "footer_line"},
		k.toolbar{key = "actions", label = "Folder setup", pad = {12, 24}, justify = "end", wrap = false,
			ui.text{key = "hint", hint, w = "grow", fg = "text_secondary", wrap = true, live = "polite"},
			k.button{key = "cancel", label = "Cancel", intent = "quiet", on_press = ui.intent("cancel", {direct = p.direct})},
			k.button{key = "review", label = "Review setup", intent = "primary", disabled = hint ~= "", on_press = advance}}}
end

local function review(p, st)
	local hint, _, links, worktrees = check(st, p.web)
	local rows = {}
	for i, r in ipairs(st.rows) do
		rows[i] = ui.row{key = "mount:" .. i, w = "grow", gap = 12, align = "center", pad = {10, 16}, wrap = true,
			ui.text{key = "alias", trim(r.alias) .. "/", weight = "medium"},
			ui.text{key = "source", trim(r.source) .. (trim(r.branch) ~= "" and " · " .. trim(r.branch) or ""), grow = 1, fg = "text_secondary", elide = "middle", clip = true},
			method_tag(r)}
	end
	local ok = hint == "" and not p.web and (links + worktrees == 0 or st.ack)
	local warning = links == 0 and "I understand that worktrees share the original repository’s Git data."
		or worktrees == 0 and "I understand that linked folders edit the original files."
		or "I understand that links edit original files and worktrees share Git data."
	return ui.column{key = "summary", w = "grow", h = "grow",
		ui.scroll{key = "tree", grow = 1, max_h = 440, gap = 16, pad = {16, 24},
			ui.text{key = "agent", p.web and "Preview only · " .. p.local_note or p.host .. " · Choose your agent in New session after opening the project.", fg = "text_secondary", wrap = true},
			k.group{key = "root", label = trim(st.name) .. "/", count = #rows,
				action = k.button{key = "save_recipe", label = "Save as template", intent = "quiet", dense = true, disabled = p.web, on_press = not p.web and ui.intent("save") or nil},
				table.unpack(rows)},
			links + worktrees > 0 and ui.toggle{key = "ack", label = warning, on = st.ack, on_toggle = ui.intent("ack")} or false},
		ui.separator{key = "line"},
		k.toolbar{key = "actions", label = "Review setup", justify = "end", wrap = false, pad = {12, 24},
			k.button{key = "back", label = "Back", intent = "quiet", icon = "chevron_left", on_press = ui.intent("back")},
			ui.spacer{key = "space", grow = 1},
			k.button{key = "close", label = "Cancel", intent = "quiet", on_press = ui.intent("cancel", {direct = p.direct})},
			k.button{key = "create", label = "Create & open project", intent = "primary", disabled = not ok,
				on_press = ok and ui.intent("create", {direct = p.direct}) or nil}}}
end

local function wizard(p, st, compact)
	if compact and p.web then
		return ui.column{key = "handoff", pad = 16, gap = 8,
			k.feedback{key = "host", kind = "mac", label = "Create a Dry Dock", host = p.host,
				detail = "Use the desktop app to choose folders for one session. You can open and resume sessions here."},
			k.button{key = "close", label = "Done", on_press = ui.intent("cancel", {direct = p.direct})}}
	end
	return ui.column{key = "dry_dock_wizard", role = "group", label = "Create Dry Dock", w = "grow", bg = "bg_overlay",
		k.dialog_header{key = "head", pad = {8, 16, 0, 24}, label = st.review and "Review Dry Dock" or "Create Dry Dock",
			close = ui.intent("cancel", {direct = p.direct}),
			trailing = ui.text{key = "step", st.review and "Step 2 of 2" or "Step 1 of 2", fg = "text_secondary"}},
		ui.text{key = "purpose", "Start one session with folders from several places.", pad = {0, 24, 12, 24}, fg = "text_secondary", wrap = true},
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
		local web = not local_window(v)
		local host = (ws.host or "") ~= "" and ws.host or "Deckhand host"
		local p = {view = v, web = web, clearance = not web and status.left_open == false, add_dock = (status.allowed or {}).add_project == true,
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
			if k.project_listed(pr, ss.show_hidden) and (pr.machine or 0) == 0 and (web or (pr.cwd or "") ~= "") then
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
			st.creating and ui.dialog{key = "dialog", dismiss = compact and p.web, w = compact and "grow" or st.review and 710 or 920, pad = 1, gap = 1, modal = true,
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
			if a.session then deck.actions.dispatch(deck.act("focus_session", {session = a.session, reopen = true}))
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
