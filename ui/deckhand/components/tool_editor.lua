-- A Settings page, not a project tab. Prompt bodies come from the local
-- one-file reply only. Drafts and save receipts never go into persisted state.
local kit = ui.kit
local PROJECT_PAGE = 40
local HARNESSES = {{"pi", "pi"}, {"claude", "Claude"}, {"codex", "Codex"}, {"agy", "Antigravity"}, {"copilot", "Copilot"}}
local LISTS = {skills = true, tools = true, exclude_tools = true, mcp_servers = true, fallback_models = true}

local function lines(s)
	local items = {}
	for line in s:gmatch("[^\r\n]+") do
		local v = line:match("^%s*(.-)%s*$")
		if v ~= "" then items[#items + 1] = v end
	end
	-- The VM encodes {} as an object. The profile writer drops blank list entries.
	return #items > 0 and items or {""}
end

-- Only an explicit All preset produces {""} (the profile writer drops blank
-- entries, and the skill command takes CSV). An empty selection cannot save.
local function sharing(p, st, x, seq, harnesses, projects, roots)
	local function chip(key, label, selected, action)
		return kit.button{key = key, label = label, selected = selected, on_press = action}
	end
	local function choose(field, items, id)
		return ui.intent("share", {seq = seq, field = field, items = items, id = id})
	end
	local chosen, chips = {}, {}
	for _, id in ipairs(harnesses) do chosen[id] = true end
	for i, entry in ipairs(HARNESSES) do
		local id = entry[1]
		chips[i] = chip("share:" .. id, entry[2], chosen[id] == true, choose("harnesses", harnesses, id))
	end
	local picker
	if x.scope == "project" then
		picker = ui.column{key = "defined", gap = 6,
			ui.text{key = "project", "Only this project · " .. x.project_cwd, weight = "medium", wrap = true},
			ui.text{key = "note", "A project profile cannot be shared outside its folder.", tone = "secondary", wrap = true},
			projects[1] ~= "" and ui.text{key = "filters", "Additional filter: " .. table.concat(projects, ", "), wrap = true} or false}
	else
		local query = st.search_seq == seq and st.search or ""
		local all = projects[1] == ""
		local by_path, rows, seen, focused = {}, {}, {}, nil
		local hits, checked = {}, {}
		local needle = query:lower()
		for _, item in ipairs(p.projects) do
			local root = roots[item.cwd] or item.cwd
			if not by_path[root] or root == item.cwd then by_path[root] = item end
			if item.id == p.focused then focused = root end
		end
		local function match(path, index)
			if path == "" or seen[path] then return end
			seen[path] = true
			if needle ~= "" then
				local item = by_path[path]
				local label = item and item.label or "Missing or no longer registered"
				local haystack, pos = (label .. " " .. path):lower(), 1
				for c in needle:gmatch("%S") do
					local hit = haystack:find(c, pos, true)
					if not hit then return end
					pos = hit + 1
				end
			end
			hits[#hits + 1], checked[path] = path, index
		end
		-- Filter all paths, keeping even moved selections pinned. Only allocate
		-- nodes for one page, and send one path (not the list) on each press.
		if not all then
			for i, path in ipairs(projects) do match(roots[path] or path, i) end
			for _, item in ipairs(p.projects) do match(roots[item.cwd] or item.cwd) end
		end
		local pages = math.ceil(#hits / PROJECT_PAGE)
		local page = math.min(st.search_seq == seq and st.project_page or 1, pages)
		local first = math.max(0, page - 1) * PROJECT_PAGE + 1
		local function turn(key, title, target)
			return ui.button{key = "projects-" .. key, label = title, h = 26, disabled = target < 1 or target > pages or target == page,
				on_press = ui.intent("project_page", {seq = seq, page = target})}
		end
		for i = first, math.min(first + PROJECT_PAGE - 1, #hits) do
			local path = hits[i]
			local item, index = by_path[path], checked[path]
			local label = item and item.label or "Missing or no longer registered"
			local selected = index ~= nil
			rows[#rows + 1] = ui.row{key = item and "project:" .. item.id or "unavailable:" .. index,
				align = "center", gap = 10, pad = {8, 10}, radius = "radius.md", bg = selected and "sel" or "bg_panel",
				selected = selected, on_press = choose("projects", nil, projects[index] or path),
				ui.text{key = "check", selected and "✓" or "", w = 20, h = 20, pad = {0, 4}, border = "line", bg = selected and "hi" or "bg_field", fg = "text_on_accent"},
				ui.column{key = "location", w = "grow", gap = 3,
					ui.text{key = "label", label, weight = "medium", tone = not item and "waiting" or nil, clip = true},
					ui.text{key = "path", (path:gsub("^/Users/[^/]+/", "~/")), tone = "secondary", wrap = true}}}
		end
		picker = ui.column{key = "picker", gap = 10,
			ui.row{key = "presets", gap = 6, wrap = true,
				chip("all-projects", "All projects", all, choose("projects", {""})),
				chip("selected-projects", "Selected projects" .. (all and "" or " · " .. #projects), not all, all and choose("projects", {}) or nil),
				focused and chip("only", "Only " .. by_path[focused].label, false, choose("projects", {focused})) or false},
			not all and ui.text{key = "worktrees", "This limit includes the selected repositories and all their linked worktrees.", tone = "secondary", wrap = true} or false,
			not all and ui.field{key = "project-search", value = query, placeholder = "Search projects by name or folder", w = "grow", h = 34,
				bg = "bg_panel", border = "line", on_change = ui.intent("search", {seq = seq})} or false,
			pages > 1 and ui.row{key = "pages", align = "center", gap = 5, wrap = true,
				ui.text{key = "page", page .. " / " .. pages .. "  ·  " .. #hits .. " projects", tone = "secondary", w = "grow"},
				turn("first", "First", 1), turn("previous", "Previous", page - 1), turn("next", "Next", page + 1), turn("last", "Last", pages)} or false,
			not all and (#rows > 0 and ui.column{key = "projects", gap = 3, table.unpack(rows)} or
				ui.text{key = "empty", query == "" and "No registered local projects" or "No matching projects", tone = "secondary"}) or false}
	end
	return ui.scroll{key = "sharing-panel", grow = 1, gap = 12, pad = 16,
		ui.text{key = "limit", "Written in the file; travels with it. Projects outside this limit can’t turn it on.", tone = "secondary", wrap = true},
		ui.text{key = "title", "Harnesses", weight = "semibold"},
		ui.row{key = "harnesses", wrap = true, gap = 6,
			chip("all", "All harnesses", harnesses[1] == "", choose("harnesses", {""})), table.unpack(chips)},
		ui.text{key = "hint", x.role and "Standalone Antigravity only receives unrestricted global profiles. Project switches are separate."
			or "Both filters apply. Project switches are separate.", wrap = true, tone = "secondary"},
		ui.separator{key = "divider"},
		ui.text{key = "projects-title", "Projects", weight = "semibold"}, picker}
end

-- One local read, never serialized into an action or persisted. A failed read
-- can only show the last successful body of that same path, never another file.
local last_read
local function editor(p, st, ctx)
	local r = p.reply
	local mode, prompt = ctx.placement:match("^(%a+):%d+:(%%2F.+)$")
	if prompt then
		if st.done then return ui.spacer{key = "idle", h = 0} end
		local path = prompt:gsub("%%2F", "/"):gsub("%%25", "%%")
		local readonly, source = mode == "view", nil
		local copy = r.command == "prompt_create" and r.ok and r.data
		local doc, dirty = copy and copy.path == path and copy.doc_id or 0, false
		-- The selected project may change while the file is opening. Only
		-- bind the document projected for this exact source, never its name.
		for _, t in ipairs(p.tools) do if t.kind == "prompts" and t.origin == path then
			if readonly then source = {from = t.id, name = t.name, harness = t.id:match("^prompt:([^:]+):"), scope = "global"} end
			if (t.doc or 0) ~= 0 then doc, dirty = t.doc, t.dirty end
		end end
		local back = ui.intent("prompt-back")
		return kit.dialog{key = "prompt", label = readonly and "View prompt" or "Edit prompt", replace_parent = true, dismiss = false, w = ctx.profile == "compact" and "grow" or 960, grow = 1, max_h = 700, on_toggle = back,
			kit.toolbar{key = "header", label = "Prompt file", wrap = false,
				kit.button{key = "tool-cancel", label = "‹ Tool library", on_press = back},
				ui.column{key = "location", w = "grow", clip = true,
					ui.text{key = "file", path:gsub("^/Users/[^/]+/", "~/"), w = "100%", elide = "middle"}},
				readonly and ui.text{key = "bundled", "Bundled with Deckhand · read-only", tone = "secondary"} or false,
				readonly and kit.button{key = "copy-prompt", label = "Make an editable copy", disabled = not source, on_press = source and ui.intent("copy-prompt", source) or nil} or
				kit.button{key = "prompt-save", label = "Save", save_key = true, intent = "primary", disabled = not dirty or doc == 0,
					on_press = {kind = "native", action = "instructions_finish", args = {path = path, doc_id = doc, discard = false, close = false}}}},
			not readonly and dirty and ui.text{key = "dirty", "Unsaved changes stay open in the editor.", tone = "waiting", wrap = true} or false,
			(r.command == "open_file" or r.command == "instructions_finish") and r.ok == false and ui.text{key = "error", r.error, tone = "error", wrap = true} or false,
			doc ~= 0 and ui.surface{key = "prompt-editor", kind = "editor", view = "doc:" .. doc, grow = 1} or ui.text{key = "opening", "Waiting for this prompt…", tone = "secondary"}}
	end
	local seq = r.seq or 0
	local read = r.command == "skill_list" or r.command == "subagent_profiles_get"
	local data = r.data or {}
	local submitted = st.submitted
	local pending = submitted and seq == st.saving
	local result = submitted and seq == st.saving + 1 and r.command == st.operation
	local saved = result and r.ok and ((submitted.role and data.path == submitted.path) or
		(submitted.name and data.name == submitted.name and data.version == submitted.version + 1))
	local x = read and r.ok and data.edit or (result or pending) and submitted or nil
	if seq <= (st.closed or 0) or not (x or (read and not r.ok)) or (result and r.ok and not saved) then
		return ui.spacer{key = "idle", h = 0}
	end
	local placement = ctx.placement or ""
	local section = placement:match("^crew%-editor") and "Crew" or placement:match("^skill%-editor") and "Skills" or "Tool library"
	if read and not r.ok then
		-- ctx.placement is the last slash-delimited key segment. Decode only
		-- that segment, never a literal path from a successful host reply.
		local path = placement:match("^[%a%-]+:(%%2F.+)$")
		local target = path and path:gsub("%%2F", "/"):gsub("%%25", "%%") or (data.edit or {}).path
		local previous = last_read and last_read.path == target and last_read.command == r.command and last_read
		local leave = ui.intent("leave", {seq = seq})
		return kit.dialog{key = "settings-editor", label = section, replace_parent = true, w = ctx.profile == "compact" and "grow" or 576,
			on_toggle = leave,
			kit.feedback{key = "failed", kind = "error", label = r.command == "skill_list" and "Couldn’t open skill" or "Couldn’t open Crew profile",
				detail = r.error or "The host couldn’t read this file.",
				action = target and target ~= "" and kit.button{key = "retry", label = "Retry", on_press = deck.act(r.command, {edit_path = target})} or nil},
			target and ui.text{key = "path", target, tone = "secondary", wrap = true} or false,
			previous and ui.column{key = "previous", gap = 8,
				ui.text{key = "label", "Last successful read · Read only", tone = "secondary"},
				ui.field{key = "tool-source", value = previous.text, code = true, wrap = true, disabled = true, min_h = 160, max_h = 320, bg = "bg_field"}} or false,
			footer = kit.toolbar{key = "footer", label = "Navigation", kit.button{key = "tool-cancel", label = "Back to " .. section, on_press = leave},
				kit.button{key = "done", label = "Done", on_press = ui.intent("leave", {seq = seq, close = true})}}}
	end
	local changes = st.seq == seq and st.changes or {}
	local function get(k)
		if changes[k] ~= nil then return changes[k] end
		if x.patch and x.patch[k] ~= nil then return x.patch[k] end
		return x[k]
	end
	local compact = ctx.profile == "compact"
	local crew = x.role ~= nil
	local text, description = get("text") or "", get("description") or ""
	local dirty = (result and not r.ok) or st.seq == seq
	local confirm = st.confirm == seq
	local tab = (st.page_seq == seq or result and st.page_seq == st.saving) and st.page or placement:match("^limit:") and "sharing" or "prompt"
	local function axis(k)
		-- Intent arguments serialize raw tables, not render's read-only state proxies.
		local applied = saved and data["scope_" .. k]
		if applied and not changes[k] then return #applied > 0 and applied or {""} end
		if changes[k] or (x.patch and x.patch[k]) then return {table.unpack(get(k))} end
		if x.scope_invalid or (not crew and not x[k]) then return {} end
		return x[k] and #x[k] > 0 and {table.unpack(x[k])} or {""}
	end
	local roots = x.project_roots or data.project_roots or {}
	local harnesses, projects = axis("harnesses"), axis("projects")
	local incomplete = (crew or tab == "sharing") and (#harnesses == 0 or #projects == 0)
	local unsupported
	if (crew or tab == "sharing") and x.scope ~= "project" then
		-- Writers trim project entries; skill scope is CSV. Never silently
		-- turn a selected folder into a different grant.
		for _, path in ipairs(projects) do
			if path:find("%s$") then unsupported = "Project paths cannot end in whitespace. Remove that project to save."
			elseif not crew and path:find(",", 1, true) then unsupported = "Skill scope cannot contain a comma in a folder name. Remove that project to save." end
		end
	end
	-- Skill content and scope have distinct CAS commands. Keep the current
	-- draft in place until saved, including after a refused write.
	local pinned = not crew and dirty
	local preview = st.preview == seq
	local _, breaks = text:gsub("\n", "")
	local name = crew and x.role .. ".md" or "SKILL.md"
	local scope = x.scope == "project" and "Project" or "Global"
	local path = (x.path or ""):gsub("^/Users/[^/]+/", "~/")
	local long = #text + #(x.frontmatter or "") > 16384 or (x.name and (#text + #description > 15000 or
		#((text .. description):gsub('[%c"\\]', 'xx')) + #path > 15500))
	-- The 16 KiB per-action limit applies to the initial file snapshot, not
	-- to the registry. Roots are display data, refreshed in local receipts.
	local file
	if read and x.path then
		file = {}
		local bytes = 0
		for k, v in pairs(x) do
			if k ~= "project_roots" then
				file[k] = v
				if type(v) == "table" then
					for _, value in ipairs(v) do bytes = bytes + #(value:gsub('[%c"\\]', 'xx')) + 3 end
				elseif type(v) == "string" then bytes = bytes + #(v:gsub('[%c"\\]', 'xx')) end
			end
		end
		long = long or bytes > 15500
	end
	local function leave(close) return ui.intent("leave", {seq = seq, dirty = dirty, close = close}) end
	local function change(k) return ui.intent("change", {seq = seq, field = k}) end
	local function page(id, title)
		return kit.button{key = id, label = title, disabled = pinned and tab ~= id, intent = "quiet", selected = tab == id,
			on_press = (not pinned or tab == id) and ui.intent("page", {seq = seq, page = id,
				projects = read and id == "sharing" and tab ~= id and not long and not changes.projects and projects or nil}) or nil}
	end
	local function field(k, label, hint, multi)
		local value = get(k) or ""
		if type(value) == "table" then value = table.concat(value, "\n") end
		return kit.field{key = k, label = label, value = value, placeholder = hint, min_h = multi and 56 or 32, wrap = multi, on_change = change(k)}
	end
	local body
	if pending then
		body = ui.text{key = "saving", "Saving…", tone = "secondary", pad = 16, grow = 1}
	elseif not x.path then
		body = ui.text{key = "missing", "No file was opened.", tone = "secondary"}
	elseif long and not dirty then
		body = ui.column{key = "limit", gap = 10, pad = 16,
			ui.text{key = "note", "This file is too large for Settings.", tone = "waiting"},
			ui.button{key = "open", label = "Open in editor →", on_press = ui.intent("open", {seq = seq, path = x.path})}}
	elseif tab == "sharing" then
		body = sharing(p, st, x, seq, harnesses, projects, roots)
	elseif crew and tab == "profile" then
		body = ui.scroll{key = "profile-panel", grow = 1, pad = 16, gap = 12,
			field("description", "Description", "When to use this subagent", true),
			field("model", "Model", "Harness default"), field("thinking", "Thinking", "Harness default"),
			field("mode", "Mode", "writer or read-only"),
			ui.toggle{key = "cross_provider", label = "Prefer a different provider", on = get("cross_provider") == true, on_toggle = change("cross_provider")},
			ui.text{key = "hint", "Enter one item per line.", tone = "secondary"},
			field("fallback_models", "Fallback models", "No overrides", true), field("skills", "Skills", "Skill slugs", true),
			field("tools", "Tools", "Allowed tools", true), field("exclude_tools", "Excluded tools", "Excluded tools", true),
			field("mcp_servers", "MCP servers", "Server names", true)}
	else
		body = ui.scroll{key = "fields", grow = 1, w = "grow", bg = "bg_field", gap = 6,
			not crew and not preview and ui.field{key = "tool-description", value = description, placeholder = "Description", wrap = true,
				bg = "bg_field", pad = {10, 16}, on_change = change("description")} or false,
			preview and ui.markdown{key = "markdown", src = text, pad = 16} or ui.field{key = "tool-source", code = true, value = text, placeholder = crew and "Subagent prompt" or "Markdown",
				w = "grow", wrap = true, min_h = compact and 265 or 460, pad = {16, 8}, bg = "bg_field", on_change = change("text")}}
	end
	local scope_save = not crew and tab == "sharing"
	local ready = dirty and not pending and not incomplete and not unsupported and not long and (scope_save or text:find("%S") and (crew or description:find("%S")))
	local save = ready and ui.intent("save", {seq = seq, file = file, page = tab, scope_save = scope_save,
		repaired = saved and r.command == "skill_set_scope", hash = saved and data.hash or x.hash, version = saved and data.version or x.version}) or nil
	local function save_button(key)
		return kit.button{key = key, save_key = true, label = compact and "Save" or "Save  ⌘S", intent = "primary", disabled = not ready, on_press = save}
	end
	return kit.dialog{key = "settings-editor", dismiss = false, label = "Settings editor", modal = true, replace_parent = true, w = compact and "grow" or 1200,
		grow = 1, max_h = 754, gap = 1, pad = 1, bg = "bg_overlay", on_toggle = leave(false),
		header = kit.dialog_header{key = "head", label = name, pad = {4, 16}, close = leave(false),
			leading = kit.button{key = "tool-cancel", label = "← Back to " .. section, intent = "quiet", on_press = leave(false)},
			trailing = ui.row{key = "actions", gap = 8, align = "center",
				ui.badge{key = "scope", scope}, kit.button{key = "done", label = "Done", on_press = leave(true)}}},
		ui.separator{key = "top"},
		ui.row{key = "body", grow = 1, align = "stretch",
			not compact and ui.scroll{key = "context", w = 258, h = "grow", pad = 12, gap = 12, bg = "bg_sidebar",
				kit.section{key = "label", label = "Source file"},
				ui.text{key = "path", path, tone = "secondary", w = 216, wrap = true, pad = {0, 8}},
				ui.text{key = "impact", x.scope == "project" and "This profile belongs to this project." or "Changes apply to every workspace using this definition.", tone = "secondary", w = 216, wrap = true, pad = {0, 8}},
				kit.key_value{key = "origin", label = "Return to", stacked = true, value = p.origin}} or false,
			not compact and ui.separator{key = "split"} or false,
			ui.column{key = "editor", grow = 1, h = "grow", bg = "bg_field", gap = 1,
				kit.toolbar{key = "bar", label = "File actions", min_h = 48, pad = {0, 12}, bg = "bg_panel",
					ui.spacer{key = "space", grow = 1},
					ui.text{key = "dirty", dirty and "● Unsaved" or saved and "Saved" or "", tone = dirty and "waiting" or "done"},
					tab == "prompt" and not long and x.path and kit.button{key = "preview", label = preview and "Source" or "Preview", on_press = ui.intent("preview", {seq = seq})} or false,
					save_button("tool-save")},
				x.path and ui.row{key = "tabs", gap = 5, pad = {4, 12}, wrap = true, align = "center", page("prompt", crew and "Prompt" or "Skill"),
					crew and page("profile", "Profile") or false, page("sharing", "Limit"),
					pinned and not incomplete and ui.text{key = "pinned", "Save before switching tabs.", tone = "secondary"} or false} or false,
				unsupported and ui.text{key = "unsupported", unsupported, tone = "waiting", wrap = true, pad = {4, 12}} or false,
				incomplete and ui.text{key = "incomplete", "Choose a harness and project or explicitly select All.", tone = "waiting", wrap = true, pad = {4, 12}} or false,
				scope_save and x.scope_invalid and not saved and ui.text{key = "invalid", "Scope unreadable. Choose both filters again. Saving replaces all scope rules, including model filters.", wrap = true, tone = "waiting", pad = {4, 12}} or false,
				compact and ui.text{key = "path", path, elide = "middle", tone = "secondary"} or false,
				not r.ok and ui.text{key = "error", r.error or "Could not edit this file", tone = "error", wrap = true, pad = 10} or false,
				long and dirty and ui.text{key = "limit", "Shorten this draft to save it here.", tone = "waiting"} or false,
				body,
				ui.row{key = "status", pad = {7, 16}, bg = "bg_panel", ui.text{key = "lines", (breaks + 1) .. " lines", w = "grow", tone = "secondary"},
					ui.text{key = "format", "Markdown · UTF-8", tone = "secondary"}}}},
		confirm and ui.dialog{key = "confirm", modal = true, w = 440, gap = 12, pad = 18, on_toggle = ui.intent("keep"),
			ui.text{key = "question", "Save changes before leaving?", weight = "semibold"}, ui.text{key = "file", name, tone = "secondary"},
			kit.toolbar{key = "actions", label = "Unsaved changes", kit.button{key = "tool-discard", label = "Discard", intent = "danger", on_press = ui.intent("leave", {seq = seq, close = st.close})},
				ui.spacer{key = "gap", grow = 1}, kit.button{key = "keep", label = "Keep editing", on_press = ui.intent("keep")}, save_button("save")}} or false}
end

local function update(st, seq, key, value)
	if st.seq ~= seq then st.changes = {} end
	st.seq, st.changes[key], st.confirm = seq, value, nil
end

return ui.component{
	id = "deckhand.tool_editor",
	state = {schema = 2, defaults = {}, retain = {"done", "closed", "seq", "changes", "page_seq", "page", "submitted", "saving", "operation", "preview", "search_seq", "search"}},
	select = function(v)
		local local_user = v.client.caps.local_window == true
		local reply = local_user and (v.window or {}).last_result or {}
		local file = (reply.data or {}).edit
		if not local_user then last_read = nil
		elseif reply.ok and file and file.path and (reply.command == "skill_list" or reply.command == "subagent_profiles_get") then
			last_read = {command = reply.command, path = file.path, text = file.text or "", seq = reply.seq, projects = file.projects}
		end
		local status, tabs = v.status or {}, v.tabs or {}
		local origin = ((v.tools or {}).project or {}).label or "workspace"
		if (tabs.session_title or "") ~= "" then origin = origin .. " / " .. tabs.session_title end
		for _, tab in ipairs(tabs.items or {}) do
			if tab.id == status.active_tab and (tab.title or "") ~= "" then origin = origin .. " / " .. tab.title end
		end
		local workspaces, projects = v.workspaces or {}, {}
		for _, x in ipairs(workspaces.items or {}) do
			if local_user and x.machine == 0 and x.group ~= "chats" and not x.missing and (x.cwd or ""):sub(1, 1) == "/" then
				projects[#projects + 1] = x
			end
		end
		return {reply = reply, origin = origin, tools = local_user and ((v.tools or {}).catalog or {}).items or {},
			projects = projects, focused = workspaces.selected}
	end,
	render = editor,
	intents = {
		["prompt-back"] = function(st) st.done = true end,
		["copy-prompt"] = function(st, a)
			st.done = true
			deck.actions.dispatch(deck.act("prompt_create", a))
		end,
		page = function(st, a)
			st.page_seq, st.page, st.preview = a.seq, a.page, nil
			if a.projects then st.base_seq, st.base_projects = a.seq, a.projects end
		end,
		change = function(st, a) update(st, a.seq, a.field, a.value == nil and "" or a.value) end,
		search = function(st, a) st.search_seq, st.search, st.project_page = a.seq, a.value or "", 1 end,
		project_page = function(st, a)
			if st.search_seq ~= a.seq then st.search = "" end
			st.search_seq, st.project_page = a.seq, a.page
		end,
		share = function(st, a)
			local list = a.items
			if a.id then
				local current = a.items
				if a.field == "projects" then
					current = st.seq == a.seq and st.changes.projects or st.base_seq == a.seq and st.base_projects
					if not current and st.submitted and a.seq == st.saving + 1 then current = st.submitted.patch.projects or st.submitted.projects end
					if not current then return end
				end
				local found = false
				list = {}
				for _, value in ipairs(current) do
					if value == a.id then found = true
					elseif value ~= "" then list[#list + 1] = value end
				end
				if not found then list[#list + 1] = a.id end
			end
			update(st, a.seq, a.field, list)
		end,
		save = function(st, a)
			-- Reuse the owned snapshot on subsequent saves, never the render proxy.
			local x = a.file or st.submitted
			if not x or not x.path or not (x.role or x.name) or (a.hash or "") == "" then return end
			if x.name and (a.version or 0) <= 0 then return end
			if a.repaired then x.scope_invalid = false end
			x.hash, x.version = a.hash, a.version
			local args = {expected_hash = x.hash, expected_path = x.path}
			x.patch = x.patch or {}
			if st.seq == a.seq then for k, v in pairs(st.changes) do
				if k == "text" or (x.name and k == "description") then x[k] = v
				else x.patch[k] = LISTS[k] and lines(v) or v end
			end end
			if not a.scope_save and (not x.text:find("%S") or (x.name and not x.description:find("%S"))) then return end
			for _, k in ipairs({"harnesses", "projects"}) do if x.patch[k] and #x.patch[k] == 0 then return end end
			st.saving, st.submitted, st.confirm = a.seq, x, nil
			st.page_seq, st.page = a.seq, a.page
			st.operation = x.role and "subagent_profile_set" or a.scope_save and "skill_set_scope" or "skill_write"
			if x.role then
				args.role, args.scope, args.project_cwd = x.role, x.scope, x.project_cwd
				args.text = (x.frontmatter or "") .. x.text
				for k, v in pairs(x.patch) do args[k] = v end
			elseif a.scope_save then
				args.name, args.expected_version = x.name, x.version
				for k, v in pairs(x.patch) do args[k] = table.concat(v, ",") end
			else
				args.op, args.name, args.expected_version = "update", x.name, x.version
				args.description, args.body = x.description, x.text
			end
			deck.actions.dispatch(deck.act(st.operation, args))
		end,
		leave = function(st, a)
			if a.dirty then st.confirm, st.close = a.seq, a.close; return end
			st.closed, st.submitted, st.confirm, st.saving, st.changes = a.seq, nil, nil, nil, nil
			st.base_seq, st.base_projects = nil, nil
			if a.close then deck.actions.dispatch(deck.act("set_focus", {widget = ""})) end
		end,
		keep = function(st) st.confirm = nil end,
		preview = function(st, a) st.preview = st.preview ~= a.seq and a.seq or nil end,
		open = function(st, a)
			st.closed = a.seq
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			deck.actions.dispatch(deck.act("set_left_tab", {tab = "sessions"}))
			deck.actions.dispatch(deck.act("open_file", {path = a.path}))
		end,
	},
}
