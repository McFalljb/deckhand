-- deckhand.tools: the Tool Library (D08). One catalog of Skills, Subagents, Prompts, Extensions,
-- Mods, MCP servers and Instructions (deck.view.tools.catalog: every definition resolved by
-- tool_catalog.odin's resolver), seen two ways:
--   Library (global): each tool's global default, its owner, origin and version; Lock is the
--     definition's own (workspaces and templates cannot change a locked tool).
--   Project tools: what resolves in the focused project, for its harness: Add (on here), Remove
--     (off here), Inherit (back to the global default), with the resolution's source (missing,
--     unsupported, external, restricted, lock, workspace, template, global) and the running tab's
--     state (confirmed_loaded, pending_reload, restart_required, externally_managed, unavailable).
-- Filter by kind and by harness (the capability matrix says which harness can turn a kind on).
-- Claude Code's own MCP servers say Claude manages them, and a pi extension's switch is
-- set_pi_extension (Settings' switch), not a catalog default; from a browser (web) that switch is
-- off with "At your Mac" (set_pi_extension is User_Here), as in Settings.
-- Every change is one ledger change: Undo takes the last one back (ledger_undo). Compare shows
-- every workspace side by side; Trace shows how one tool resolved, step by step.

local kit = ui.kit
local function N(ctor, props, ...)
	for i = 1, select("#", ...) do
		local c = select(i, ...)
		if c then props[#props + 1] = c end
	end
	return ctor(props)
end

local KINDS = {"skills", "subagents", "prompts", "extensions", "mods", "mcp"}
local KIND_NAMES = {skills = "Skills", subagents = "Crew", prompts = "Prompts", extensions = "Extensions",
	mods = "Mods", mcp = "MCP servers", instructions = "Instructions"}
local KIND_ICONS = {skills = "file_agent", subagents = "chat", prompts = "file_doc", extensions = "file_package",
	mods = "sliders", mcp = "deck", instructions = "file"}
local RUNTIME_TONES = {
	confirmed_loaded = "done", pending_reload = "waiting", restart_required = "waiting",
	externally_managed = "secondary", unavailable = "muted", configured = "muted", unknown = "muted",
}
local RUNTIME_NAMES = {
	confirmed_loaded = "Loaded", pending_reload = "Reload pending", restart_required = "Restart required",
	externally_managed = "Managed by the harness", unavailable = "Unavailable", configured = "Configured", unknown = "Not verified",
}

-- can this harness turn this kind on or off (the capability matrix)
local function can_toggle(caps, harness, kind)
	if harness == "" then return true end
	for _, r in ipairs(caps) do
		if r.harness == harness and r.kind == kind then
			for _, op in ipairs(r.ops or {}) do
				if op == "local_activate" or op == "session_select" then return true end
			end
			return false
		end
	end
	return false
end

local function act(project, id, mode)
	return deck.act("catalog_set_activation", {project_id = project, tool_id = id, mode = mode})
end

-- Native tools Deckhand does not switch through the catalog (catalog_sources.odin): Claude Code's
-- own MCP servers (Claude manages them: no toggle), and pi's optional extensions (their switch is
-- set_pi_extension, showing their real state, Settings' value)
local function native_global(p, t, r)
	if string.sub(t.id, 1, 11) == "mcp:claude:" then
		return ui.badge{key = "external", "Managed by Claude Code", tone = "secondary"}
	end
	if string.sub(t.id, 1, 10) == "extension:" then
		local on = p.exts[t.name]
		if on == nil then on = r.on == true end
		-- set_pi_extension is this Mac's user's only (User_Here): off from a browser, saying so
		return N(ui.row, {key = "controls", gap = 8, wrap = true, justify = "end", align = "center"},
			ui.toggle{key = "default", label = "On for new pi tabs", on = on, disabled = p.web,
				on_toggle = deck.act("set_pi_extension", {name = t.name, on = not on})},
			p.web and ui.text{key = "here", "At your Mac · " .. p.host, tone = "secondary", wrap = true})
	end
	return nil
end

local function controls(p, t)
	local r = t.global
	if not r or r.source == "external" or r.source == "missing" or r.source == "unsupported" then return nil end
	local native = native_global(p, t, r)
	if native then return native end
	return ui.row{key = "controls", gap = 8, wrap = true, justify = "end",
		ui.toggle{key = "default", label = "On by default", on = r.on, disabled = not p.manage, on_toggle = act(0, t.id, r.on and "off" or "on")},
		ui.badge{key = "lock", t.locked and "Locked" or "Not locked", tone = t.locked and "secondary" or "muted"},
	}
end

-- the trace drawer: one tool's steps in the global view and here, and its outcome in every workspace
local function trace(p, st)
	local t
	for _, x in ipairs(p.items) do if x.id == st.trace then t = x end end
	if not t then return nil end
	local function steps(key, title, r)
		if not r then return nil end
		local kids = {}
		for i, s in ipairs(r.steps or {}) do
			kids[#kids + 1] = ui.row{key = "step:" .. i, gap = 8, wrap = true,
				ui.text{key = "step", s.step, weight = "medium"},
				ui.text{key = "outcome", s.outcome, tone = "secondary", wrap = true},
			}
		end
		return ui.column{key = key, gap = 2,
			ui.text{key = "title", title .. ": " .. (r.on and "on" or "off") .. " (" .. r.source .. ")", weight = "semibold"},
			table.unpack(kids),
		}
	end
	local cells = {}
	for _, row in ipairs(p.compare.rows or {}) do
		if row.id == t.id then
			for j, c in ipairs(row.cells or {}) do
				local w = (p.compare.workspaces or {})[j] or {}
				cells[#cells + 1] = ui.row{key = "in:" .. j, gap = 8, wrap = true,
					ui.text{key = "where", w.label or "", lines = 1},
					ui.badge{key = "on", c.on and "on" or "off", tone = c.on and "accent" or "muted"},
					ui.text{key = "source", c.source, tone = "secondary"},
				}
			end
		end
	end
	return N(ui.column, {key = "trace", gap = 8, pad = 12, bg = "bg_sidebar", border = "border", radius = "radius.md", role = "complementary", label = "Trace " .. t.name},
		ui.row{key = "head", gap = 8, align = "center", wrap = true,
			ui.text{key = "title", "Trace: " .. t.name, weight = "semibold"},
			ui.spacer{key = "gap", grow = 1},
			kit.button{key = "close", dense = true, pad = {0, 8}, label = "Close", on_press = ui.intent("trace", {id = ""})},
		},
		steps("global", "Global", t.global),
		steps("here", "Here", t.here),
		#cells > 0 and ui.column{key = "workspaces", gap = 2, table.unpack(cells)})
end

-- every workspace side by side: one row per tool, one cell per workspace
local function compare(p)
	local ws = p.compare.workspaces or {}
	local head = {ui.text{key = "tool", "Tool", weight = "semibold", w = 180}, ui.text{key = "global", "Global", weight = "semibold", w = 70}}
	for j, w in ipairs(ws) do head[#head + 1] = ui.text{key = "ws:" .. j, w.label or "", weight = "semibold", w = 90, lines = 1} end
	local rows = {ui.row{key = "head", gap = 4, table.unpack(head)}}
	for _, r in ipairs(p.compare.rows or {}) do
		local cells = {
			ui.text{key = "tool", r.id, w = 180, lines = 1},
			ui.badge{key = "global", r.global_on and "on" or "off", tone = r.global_on and "accent" or "muted", w = 70},
		}
		for j, c in ipairs(r.cells or {}) do
			cells[#cells + 1] = ui.badge{key = "ws:" .. j, c.on and "on" or "off", tone = c.on ~= r.global_on and "waiting" or "muted", w = 90}
		end
		rows[#rows + 1] = ui.row{key = "row:" .. r.id, gap = 4, selected = r.differs, table.unpack(cells)}
	end
	return ui.scroll{key = "compare", axis = "x", role = "region", label = "Compare workspaces",
		ui.column{key = "matrix", gap = 2, table.unpack(rows)},
	}
end

local function chip(key, label, active, action)
	return kit.button{key = key, label = label, selected = active, dense = true, intent = "quiet", on_press = action}
end

local FILTERS = {"Available", "Project only", "Global", "Overrides", "Disabled", "Needs review"}
local function search(st, overview)
	return ui.row{key = "search", gap = 8, min_h = 32, w = "grow", min_w = 144, pad = {0, 8}, align = "center", bg = "bg_field", border = "border", radius = "radius.md",
		ui.icon{key = "icon", name = "search", fg = "text_secondary"},
		ui.field{key = "tool_search", label = overview and "Find a workspace" or "Find a tool", value = overview and st.workspace_query or st.query, placeholder = overview and "Find a workspace…" or "Filter name, file, agent or scope",
			bg = "bg_field", border = "bg_field", w = "grow", on_change = ui.intent("search", {overview = overview})}}
end

local WORKSPACE_PAGE = 40
local MATRIX = {"skills", "mcp", "subagents", "prompts", "extensions", "mods"}
local function overview(p, st, compact)
	local tabs, choices, rows, spaces, hosts, seen, columns = {}, {}, {}, {}, {}, {}, {}
	local focus = p.project and p.project.id
	local selected, traced
	for _, m in ipairs(p.machines) do hosts[m.no] = m.name end
	for _, k in ipairs({"All", "Projects", "Dry Docks", "Overrides"}) do
		tabs[#tabs + 1] = chip("filter:" .. k, k, st.filter == k, ui.intent("filter", {name = k}))
	end
	local function choice(id, name)
		choices[#choices + 1] = kit.menu_item{key = "choice:" .. id, label = name, selected = st.tracked == id, on_press = ui.intent("track", {id = id})}
	end
	choice("", "All tools · counts")
	for _, t in ipairs(p.items) do if not t["local"] and t.global and t.kind ~= "instructions" then
		choice(t.id, t.name)
		if t.id == st.tracked then traced = t end
	end end
	for j, x in ipairs(p.compare.workspaces or {}) do if (x.project or 0) > 0 then columns[x.project] = j end end
	local by_id = {}
	for _, row in ipairs(p.compare.rows or {}) do by_id[row.id] = row.cells end
	-- Never reuse the current session's here-resolution for a different project.
	-- Unconfigured workspaces have only the library defaults until a rule is saved.
	local function resolution(w, t)
		if w.id == focus and t.here then return t.here end
		local cell = (by_id[t.id] or {})[w.column]
		if cell then return cell end
		if not t["local"] then return t.global end
	end
	local function count(w)
		for _, t in ipairs(p.items) do if t.kind ~= "instructions" and t.global then
			local r = resolution(w, t)
			if r and r.on then
				w.counts[t.kind] = (w.counts[t.kind] or 0) + 1
				w.active = w.active + 1
				if r.source == "global" then w.inherited = w.inherited + 1 end
			end
			if r and r.source == "workspace" then w.overrides = w.overrides + 1 end
		end end
		w.trace = traced and resolution(w, traced)
	end
	local function add(key, id, label, path, machine, dock, column)
		if id > 0 then
			if seen[id] then return end
			seen[id] = true
		end
		local host = hosts[machine] or (machine == 0 and "This Mac" or "Remote")
		local kind = dock and "Dry Dock" or "Project"
		if st.filter == "Projects" and dock or st.filter == "Dry Docks" and not dock then return end
		if not (label .. " " .. host .. " " .. kind):lower():find(st.workspace_query:lower(), 1, true) then return end
		local w = {key = key, id = id, label = label, path = path, host = host, dock = dock, kind = kind, machine = machine,
			column = column or columns[id], counts = {}, active = 0, inherited = 0, overrides = 0}
		if st.filter == "Overrides" then
			if id ~= focus and not w.column then return end
			count(w)
			if traced and (not w.trace or w.trace.source ~= "workspace") or w.overrides == 0 then return end
		end
		spaces[#spaces + 1] = w
		if key == st.workspace or (not st.workspace and id == focus) then selected = w end
	end
	for _, d in ipairs(p.docks) do add("dock:" .. d.id, d.project or 0, d.name, d.root, 0, true) end
	for _, pr in ipairs(p.projects) do add("project:" .. pr.id, pr.id, pr.label or pr.name or "", pr.cwd, pr.machine or 0) end
	if focus then add("project:" .. focus, focus, p.project.label, p.project.workspace, 0) end
	for j, x in ipairs(p.compare.workspaces or {}) do add("workspace:" .. j, x.project or 0, x.label or "", x.key, 0, false, j) end
	selected = selected or spaces[1]
	local show = selected and not st.hidden and (not compact or st.inspected)
	-- Use the same widths and alignment for headings and values. Compact
	-- rows keep the full counts in prose rather than shrinking six columns.
	local grid = not traced and not compact and not p.small
	local function columns_for(w)
		local cells = {}
		for i, kind in ipairs(MATRIX) do
			local label = kind == "mcp" and "MCP" or KIND_NAMES[kind]
			cells[i] = ui.text{key = kind, w and tostring(w.counts[kind] or "–") or label,
				tabular = w ~= nil, w = kind == "extensions" and 86 or kind == "prompts" and 70 or 52, justify = "center", tone = "secondary"}
		end
		return ui.row{key = "columns", gap = 4, table.unpack(cells)}
	end
	local function matrix_row(w)
		local counts = {}
		for _, kind in ipairs(MATRIX) do
			if not grid and w.counts[kind] then counts[#counts + 1] = KIND_NAMES[kind] .. " " .. w.counts[kind] end
		end
		local state = traced and (not w.trace and "Unavailable" or w.trace.on and "On" or "Off") or w.active .. " enabled"
		local source = traced and (w.trace and w.trace.source or "Not reported") or table.concat(counts, " · ")
		local host = (w.dock and w.kind or w.host) .. (not w.column and w.id ~= focus and " · Defaults" or "")
		return ui.button{key = w.key, label = w.label, hide_label = true, w = "grow", min_h = 48, gap = 8, pad = 8,
			radius = "radius.md", selected = selected == w, on_press = ui.intent("workspace", {key = w.key}),
			ui.icon{key = "icon", name = w.dock and "anchor" or "folder", fg = w.dock and "dock_accent" or "text_secondary"},
			ui.column{key = "workspace", gap = 4, w = "grow",
				ui.row{key = "title", gap = 8, align = "center",
					ui.text{key = "name", w.label, weight = "medium", elide = "end", w = "grow"}, ui.text{key = "state", state}},
				ui.text{key = "host", host .. (source ~= "" and " · " .. source or ""), tone = "secondary", wrap = true}},
			grid and columns_for(w) or false}
	end
	-- Search and filter the full registry, but resolve counts and construct
	-- cells only for the current page and the inspected workspace.
	local pages = math.ceil(#spaces / WORKSPACE_PAGE)
	local page = math.min(st.workspace_page or 1, pages)
	local first = math.max(0, page - 1) * WORKSPACE_PAGE + 1
	if selected and st.filter ~= "Overrides" then count(selected) end
	for i = first, math.min(first + WORKSPACE_PAGE - 1, #spaces) do
		local w = spaces[i]
		if st.filter ~= "Overrides" and w ~= selected then count(w) end
		rows[#rows + 1] = matrix_row(w)
	end
	local function turn(key, title, target)
		return kit.button{key = "projects-" .. key, label = title, dense = true, disabled = target < 1 or target > pages or target == page,
			on_press = ui.intent("workspace_page", {page = target})}
	end
	local toggle = ui.intent("inspector", {hide = show or false})
	local function inspector(w)
		local managing = st.manage == w.key
		local active = {}
		local editable = w.id > 0 and w.machine == 0 and p.manage
		for _, t in ipairs(p.items) do if t.kind ~= "instructions" and t.global then
			local r = resolution(w, t)
			if r and (r.on or managing) and (not managing or not st.only or st.only == t.id) then
				local can = editable and not t.locked and r.source ~= "missing" and r.source ~= "unsupported" and r.source ~= "external" and r.source ~= "restricted"
				local controls = {}
				if can and managing then
					for _, label in ipairs({"Inherit", "On", "Off"}) do
						local chosen = (r.source == "workspace" and (r.on and "On" or "Off") or "Inherit") == label
						controls[#controls + 1] = kit.button{key = label:lower(), label = label, dense = true, w = "grow", bg = chosen and "sel" or "bg_field",
							on_press = act(w.id, t.id, label:lower())}
					end
				end
				active[#active + 1] = N(ui.column, {key = "active:" .. t.id, gap = 4},
					ui.row{key = "tool", align = "center", gap = 8, min_h = 40,
						on_press = ui.intent("manage", {key = w.key, id = t.id}),
						ui.icon{key = "icon", name = KIND_ICONS[t.kind] or "deck", fg = "accent"},
						ui.text{key = "name", t.name, w = "grow", clip = true}, ui.text{key = "source", r.source or "", tone = "secondary"}},
					#controls > 0 and ui.row{key = "modes", gap = 2, table.unpack(controls)})
			end
		end end
		local label = w.active .. " enabled tools"
		local summary = w.inherited .. " inherited · " .. w.overrides .. " overrides"
		if traced then
			label = traced.name
			summary = "Default: " .. (traced.global.on and "On" or "Off") .. " · " .. (w.trace and w.trace.source or "Unavailable") .. (w.trace and (w.trace.on and " · On" or " · Off") or "")
		end
		return ui.column{key = "inspector", bg = "bg_sidebar", w = compact and "grow" or p.settings and 258 or 318, h = "grow",
			ui.row{key = "head", h = 46, pad = {0, 12}, align = "center", ui.text{key = "title", "Workspace details", weight = "semibold", w = "grow"},
				kit.icon_button{key = "hide", label = "Hide workspace details", icon = "sidebar_right", on_press = toggle}},
			ui.separator{key = "line"},
			N(ui.scroll, {key = "contents", grow = 1, pad = 16, gap = 12},
				ui.text{key = "kind", (w.kind .. " · " .. w.host):upper(), tone = "secondary"},
				ui.text{key = "name", w.label, role = "heading", weight = "semibold", wrap = true},
				w.path and ui.text{key = "path", w.path, w = "grow", elide = "middle", tone = "secondary"},
				kit.card{key = "card", w = "grow",
					ui.text{key = "total", label, weight = "semibold", wrap = true}, ui.text{key = "summary", summary, tone = "secondary", wrap = true}},
				w.id > 0 and w.machine == 0 and kit.button{key = "manage", w = "100%", disabled = not editable, label = not managing and "Manage tools →" or st.only and "All tools" or "Done", intent = "primary",
					on_press = ui.intent("manage", {key = (not managing or st.only) and w.key or nil})},
				not editable and ui.text{key = "readonly", w.machine ~= 0 and "Manage tools at your Mac · " .. w.host or not p.manage and "Manage at your Mac · " .. p.host or "Open this workspace to manage its tools", tone = "secondary", wrap = true},
				p.undo.area == "tools" and (p.undo.change_id or 0) > 0 and kit.button{key = "undo", label = "Undo", on_press = deck.act("ledger_undo", {change_id = p.undo.change_id})},
				ui.text{key = "caption", managing and "Workspace tools" or "Enabled in this workspace", tone = "secondary"},
				ui.column{key = "active", gap = 4, table.unpack(active)})}
	end
	local back = p.project and p.project.label or "Sessions"
	if p.session ~= "" then back = back .. " · " .. p.session end
	local main = N(ui.column, {key = "overview", w = "grow", h = "grow", bg = "bg_app"},
		kit.toolbar{key = "head", label = "Workspace navigation", wrap = false, pad = {0, 12}, min_h = 48, bg = "bg_sidebar",
			ui.icon{key = "icon", name = "sliders", fg = "accent"}, kit.title{key = "title", label = "All workspace tools", w = "grow", min_w = 144},
			kit.button{key = "library", label = p.inventory and "← Back" or "‹ Tool library", intent = "quiet", ui.tooltip{key = "tip", back},
				on_press = p.inventory and deck.act("set_left_tab", {tab = "sessions", keep_layout = true}) or ui.intent("overview")},
			selected and not show and kit.icon_button{key = "inspect", label = "Toggle workspace details", icon = "sidebar_right", on_press = toggle} or false},
		ui.row{key = "tabs", gap = 4, pad = {4, 12}, wrap = true, table.unpack(tabs)}, ui.separator{key = "line"},
		N(ui.column, {key = "body", grow = 1, pad = compact and 8 or 16, gap = 8},
			ui.text{key = "hint", "Compare enabled tools or choose a tool to trace overrides.", tone = "secondary", wrap = true},
			kit.toolbar{key = "find", label = "Find and trace", search(st, true), kit.button{key = "choose", icon = "chevron_down", label = traced and traced.name or "All tools · counts", clip = true, max_w = 160, on_press = ui.intent("track")}},
			st.choosing and ui.scroll{key = "choices", max_h = 160, kit.menu{key = "options", label = "Trace tool", on_toggle = ui.intent("track"), table.unpack(choices)}},
			pages > 1 and ui.row{key = "workspace-pages", align = "center", gap = 4, wrap = true,
				ui.text{key = "page", page .. " / " .. pages, tone = "secondary", w = "grow"},
				turn("first", "First", 1), turn("previous", "Previous", page - 1), turn("next", "Next", page + 1), turn("last", "Last", pages)},
			ui.scroll{key = "matrix", grow = 1, gap = 8,
				ui.row{key = "labels", w = "grow", gap = 8, pad = {0, 8}, align = "center",
					ui.text{key = "label", "Workspaces", weight = "semibold", w = "grow"},
					ui.text{key = "count", tostring(#spaces), tone = "secondary"}, grid and columns_for() or false},
				#rows == 0 and kit.feedback{key = "empty", label = "No matching workspaces", kind = "no_matches", action = kit.button{key = "clear", label = "Clear filters", on_press = ui.intent("clear")}} or false,
				ui.column{key = "workspaces", w = "grow", gap = 4, table.unpack(rows)}}))
	if compact and show then return inspector(selected) end
	return N(ui.row, {key = "inventory-body", grow = 1}, main, show and ui.separator{key = "divider"}, show and inspector(selected))
end

local function filters(p, st, compact)
	local kinds = {chip("kind:all", "All", st.kind == "all", ui.intent("kind", {kind = "all"}))}
	for _, k in ipairs(KINDS) do kinds[#kinds + 1] = chip("kind:" .. k, KIND_NAMES[k], st.kind == k, ui.intent("kind", {kind = k})) end
	local scopes, hs = {}, {chip("harness:all", "Any harness", st.harness == "", ui.intent("harness", {id = ""}))}
	for _, a in ipairs(p.adapters) do hs[#hs + 1] = chip("harness:" .. a.id, a.name, st.harness == a.id, ui.intent("harness", {id = a.id})) end
	for i, k in ipairs(FILTERS) do scopes[#scopes + 1] = kit.menu_item{key = "filter:" .. i, label = k, selected = st.show == k, on_press = ui.intent("show", {name = k})} end
	return ui.column{key = "filters", gap = 8,
		kit.toolbar{key = "query", label = "Search and filter tools", search(st, false),
			kit.button{key = "show", label = "Filters · " .. st.show .. (st.harness ~= "" and " · " .. st.harness or ""), icon = st.open and "chevron_down" or "chevron_right", on_press = ui.intent("show")}},
		st.open and kit.toolbar{key = "harnesses", label = "Harness", table.unpack(hs)} or false,
		st.open and ui.scroll{key = "status_choices", max_h = 160, kit.menu{key = "scopes", label = "Tool status", on_toggle = ui.intent("show"), table.unpack(scopes)}} or false,
		compact and ui.row{key = "kinds", gap = 4, label = "Tool kind", wrap = true, table.unpack(kinds)} or
			ui.scroll{key = "categories", axis = "x", min_h = 32, ui.row{key = "kinds", gap = 4, label = "Tool kind", table.unpack(kinds)}}}
end

local function matches(p, st, t, project)
	if st.kind ~= "all" and t.kind ~= st.kind or not can_toggle(p.caps, st.harness, t.kind) then return false end
	local r = t.here or t.global or {}
	local f = st.show
	if f == "Project only" and not t["local"] or f == "Global" and t["local"] then return false end
	if f == "Overrides" and r.source ~= "workspace" then return false end
	if f == "Disabled" and r.on then return false end
	if f == "Needs review" and r.source ~= "restricted" and r.runtime ~= "unavailable" and not p.review[t.name] then return false end
	if f == "Available" and project and not r.on and r.workspace == "inherit" and not st.all then return false end
	local x = p.defs[t.id] or {}
	local text = table.concat({t.name, t.id, t.owner or "", t.origin or "", r.source or "", t["local"] and "project" or "global",
		x.path or "", x.description or "", x.harness or "", KIND_NAMES[t.kind] or ""}, " "):lower()
	return text:find(st.query:lower(), 1, true) ~= nil
end

local function master(p, st, t, project, active)
	local r = (project or p.settings) and t.here or t.global or {}
	local pick = ui.intent("select", {id = t.id})
	return kit.list_row{key = "tool:" .. t.id, pad = 8, radius = "radius.md", selected = active, bg = active and "sel" or nil, on_press = pick, align = "start",
		leading = ui.icon{key = "icon", name = KIND_ICONS[t.kind] or "deck", fg = "text_secondary"},
		content = N(ui.column, {key = "copy", w = "grow", gap = 4},
			kit.list_row{key = "head", content = ui.text{key = "name", t.name, weight = "medium", elide = "end", w = "grow"},
				trailing = t.locked and ui.badge{key = "locked", "Locked", tone = "secondary"} or not r.on and t.global and ui.text{key = "indicator", "Off", tone = "secondary"} or false},
			ui.text{key = "scope", (KIND_NAMES[t.kind] or t.kind) .. " · " .. (t["local"] and "Project" or "Global"), tone = "secondary", wrap = true},
			project and ui.row{key = "status", gap = 8, wrap = true,
				ui.text{key = "source", r.source or "Not reported", tone = "secondary"},
				ui.text{key = "runtime", RUNTIME_NAMES[r.runtime] or r.runtime or "Not verified", tone = RUNTIME_TONES[r.runtime] or "secondary", wrap = true}},
			not project and not p.settings and controls(p, t))}
end

local function detail(p, st, t, compact)
	if not t then
		local filtered = st.query ~= "" or st.kind ~= "all" or st.show ~= "Available" or st.harness ~= ""
		return kit.feedback{key = "empty", kind = filtered and "no_matches" or "empty", label = filtered and "No matching tools" or "No tools yet",
			action = filtered and kit.button{key = "clear", label = "Clear filters", on_press = ui.intent("clear")} or nil}
	end
	local g, r = t.global or {}, t.here or t.global or {}
	local source = t.origin or ""
	local shared = t.id == "instruction:shared"
	local x = p.defs[t.id] or {}
	local path = x.path
	if shared then path = p.shared.path end
	local edit = path and path:sub(1, 1) == "/" and p.local_user
	-- A tab's basename cannot identify a document. Only the instruction projection
	-- or an editor with this exact path can supply an inline buffer.
	local file = shared and p.shared or nil
	if edit and st.edit == path and file and (file.doc or 0) > 0 then
		return ui.column{key = "detail", grow = 1, gap = 8, pad = 12,
			ui.row{key = "bar", gap = 8, align = "center",
				ui.text{key = "name", t.name, w = "grow", weight = "semibold"},
				ui.badge{key = "dirty", file.dirty and "Unsaved" or "Saved", tone = file.dirty and "waiting" or "done"},
				kit.button{key = "save", label = "Save ⌘S", disabled = not file.dirty, on_press = deck.act("doc_save", {doc_id = file.doc})},
				kit.button{key = "done", label = "Done", on_press = ui.intent("edit")}},
			ui.surface{key = "editor", kind = "editor", view = "doc:" .. file.doc, grow = 1, min_h = 140}}
	end
	local modes = {}
	if p.project and t.here and not t.locked and r.source ~= "external" and r.source ~= "missing" and r.source ~= "unsupported" then
		for _, label in ipairs({"Inherit", "On", "Off"}) do
			local mode = label:lower()
			local active = (r.workspace or "inherit") == mode
			modes[#modes + 1] = kit.button{key = mode, label = label, w = "grow", dense = true, disabled = not p.manage, selected = active, bg = active and "sel" or "bg_field",
				on_press = act(p.project.id, t.id, mode)}
		end
	end
	local function pair(key, label, value)
		return kit.key_value{key = key, label = label, value = value, stacked = compact}
	end
	local desc = (r.reason or "") ~= "" and r.reason or (r.next_action or "")
	if (x.description or "") ~= "" then desc = x.description end
	if desc == "" then desc = (KIND_NAMES[t.kind] or t.kind) .. " · " .. (RUNTIME_NAMES[r.runtime] or r.source or "") end
	local crew = t.kind == "subagents"
	local skill = t.kind == "skills" and x.source == "deckhand"
	local host = x.scope_invalid and "Scope unreadable" or (x.harness or "") ~= "" and x.harness or t.kind == "skills" and "All agents" or t.owner or ""
	local role = (x.role or "") ~= "" and x.role or x.id
	local reset = crew and edit and x.builtin and x.customized and (x.hash or "") ~= ""
	local resetting = reset and st.reset == path and st.reset_hash == x.hash
	local profile
	if crew and role then
		local harnesses = table.concat(x.harnesses or {}, ", ")
		local projects = table.concat(x.projects or {}, ", ")
		if projects == "" then projects = x.scope == "project" and (x.project_cwd or "This project") or "All projects" end
		local model = (x.model or "") ~= "" and x.model or "Inherit"
		local thinking = (x.thinking or "") ~= "" and x.thinking or "Inherit"
		profile = N(ui.column, {key = "host", w = "100%", gap = 8},
			ui.text{key = "role", "Role: " .. role .. ((x.mode or "") ~= "" and "  ·  Mode: " .. x.mode or ""), wrap = true},
			ui.text{key = "model-info", "Model: " .. model .. (p.local_user and "  ·  Thinking: " .. thinking or ""), wrap = true},
			p.local_user and ui.text{key = "sharing-harnesses", "Harnesses: " .. (harnesses ~= "" and harnesses or "All harnesses"), wrap = true},
			p.local_user and ui.text{key = "sharing-projects", "Projects: " .. projects, wrap = true},
			p.local_user and x.lines and x.estimated_tokens and ui.text{key = "size", x.lines .. " lines  ·  ~" .. x.estimated_tokens .. " tokens", tone = "secondary"})
	end
	local can_global = p.settings and t.global and not t["local"] and g.source ~= "missing" and g.source ~= "unsupported" and g.source ~= "external" and not native_global(p, t, g)
	local verb = g.on and "Disable globally" or "Enable globally"
	local confirm = p.manage and can_global and st.confirm == t.id and st.default == g.on
	local actions = N(ui.row, {key = "actions", gap = 8, wrap = true},
		edit and kit.button{key = "edit", label = crew and "Edit prompt & sharing" or skill and "Edit skill & sharing" or "Edit here →",  intent = "primary",
			on_press = shared and ui.intent("edit", {path = path, open = (file.doc or 0) == 0}) or ui.intent("source", {path = path, kind = t.kind})},
		reset and kit.button{key = "reset", label = resetting and "Confirm reset" or "Reset to default…",
			on_press = resetting and ui.intent("reset", {args = {role = role, scope = x.scope, project_cwd = x.project_cwd, reset = true, expected_hash = x.hash, expected_path = path}})
				or ui.intent("reset", {path = path, hash = x.hash})},
		resetting and kit.button{key = "cancel", label = "Cancel", on_press = ui.intent("reset")},
		can_global and kit.button{key = "default", label = verb .. "…", disabled = not p.manage,  border = "border", bg = "pop",
			on_press = ui.intent("confirm", {id = t.id, current = g.on})},
		t.global and kit.button{key = "trace", label = "Trace", on_press = ui.intent("trace", {id = t.id})})
	return N(ui.scroll, {key = "detail", w = compact and "grow" or "60%", h = "grow", gap = 12, pad = 16, bg = "bg_panel"},
		ui.row{key = "head", gap = 8, align = "center",
			ui.row{key = "glyph", w = 30,  align = "center", justify = "center", radius = "radius.md", bg = "bg_elevated",
				ui.icon{key = "icon", name = KIND_ICONS[t.kind] or "deck", fg = "text_secondary"}},
			ui.text{key = "kind", (KIND_NAMES[t.kind] or t.kind):upper(), tone = "secondary", w = "grow"},
			ui.text{key = "state", crew and not t.global and "Profile" or (r.on or not t.global) and "Enabled" or "Disabled", tone = (r.on or not t.global) and "done" or "muted"}},
		ui.text{key = "name", t.name, role = "heading", weight = "semibold", wrap = true},
		crew and actions,
		resetting and ui.text{key = "impact", "Replace the custom prompt and settings with the built-in defaults?", tone = "waiting", wrap = true},
		not p.manage and ui.text{key = "here", "Edit at your Mac · " .. p.host, tone = "secondary", wrap = true},
		crew and role and p.local_user and not edit and ui.text{key = "missing", "Set a main folder to edit this profile.", tone = "waiting", wrap = true},
		ui.text{key = "description", desc, w = "100%", tone = "secondary", wrap = true},
		N(kit.card, {key = "scope-card", w = "100%"},
			pair("defined", "Defined in", t["local"] and "Project" or "Global"), profile or not crew and pair("host", "Host", host),
			skill and p.local_user and ui.text{key = "sharing-projects", "Projects: " .. (x.scope_invalid and "Scope unreadable" or #(x.projects or {}) > 0 and table.concat(x.projects, ", ") or "All projects"), wrap = true},
			ui.text{key = "file-label", crew and "Source" or "Source file", tone = "secondary"},
			ui.text{key = "file", (path or "") ~= "" and path:gsub("^/Users/[^/]+/", "~/") or x.builtin and "Built-in" or (source ~= "" and source or t.id), w = "100%", fg = "accent", wrap = true},
			t.global and not t["local"] and pair("global-default", "Global default", g.on and "On" or "Off"),
			p.project and t.here and ui.text{key = "project", "Project · " .. p.project.label .. " · " .. (r.source or ""), tone = "secondary", wrap = true},
			#modes > 0 and ui.row{key = "activation", pad = 3, bg = "bg_field", radius = "radius.md", table.unpack(modes)}),
		edit and t.kind == "skills" and x.version and ui.row{key = "protection", gap = 4, align = "center",
			ui.text{key = "label", "Global · Protect from Atlas edits", w = "grow", wrap = true},
			kit.button{key = "lock", label = t.locked and "Locked" or "Unlocked", intent = "secondary",
				on_press = deck.act("skill_write", {op = "update", name = x.name, expected_version = x.version, locked = not t.locked, unlock = t.locked == true})}},
		edit and crew and ui.row{key = "profile-model", gap = 8, align = "center",
			ui.field{key = "model", value = st.model_path == path and st.model or x.model or "", w = "grow", placeholder = "Model · Inherit", bg = "bg_field",
				on_change = ui.intent("model", {path = path, hash = x.hash})},
			kit.button{key = "model-save", label = "Save model", disabled = st.model_path ~= path,
				on_press = deck.act("subagent_profile_set", {role = role, scope = x.scope, project_cwd = x.project_cwd, expected_path = path,
					expected_hash = st.model_hash, model = st.model or ""})}},
		not can_global and (p.settings or st.scope == "project" and p.project) and controls(p, t),
		not crew and actions,
		confirm and kit.dialog{key = "global-confirm", label = verb .. "?", w = 450, on_toggle = ui.intent("confirm"),
			ui.text{key = "impact", "Change the default for " .. t.name .. " in all workspaces, including new ones. Explicit overrides stay as they are.", wrap = true},
			kit.toolbar{key = "confirm-actions", label = "Change default", justify = "end", kit.button{key = "cancel", label = "Cancel", on_press = ui.intent("confirm")},
				kit.button{key = "apply", label = verb, intent = "primary", on_press = ui.intent("confirm", {apply = t.id, current = g.on})}}},
		st.trace == t.id and trace(p, st))
end

local function body(p, st, compact)
	if p.inventory or st.overview then return overview(p, st, compact) end
	local project = not p.settings and st.scope == "project" and p.project and p.project.id or nil
	local items, rows, selected = {}, {}, nil
	for _, t in ipairs(p.items) do if matches(p, st, t, project) then
		items[#items + 1] = t
		if t.id == st.selected then selected = t end
	end end
	selected = selected or items[1]
	for _, t in ipairs(items) do rows[#rows + 1] = master(p, st, t, project, t == selected) end
	local undo = p.undo.area == "tools" and (p.undo.change_id or 0) > 0
	local grid = compact and ui.column or ui.row
	local page = N(compact and ui.scroll or ui.column, {key = "tools", gap = 8, pad = p.settings and 0 or compact and 8 or 16, grow = 1, role = "region", label = "Tool library"},
		N(kit.toolbar, {key = "head", label = "Tool actions", min_h = 48},
			ui.column{key = "heading", w = "grow", min_w = 120, gap = 4,
				kit.title{key = "title", label = project and "Project tools" or "Tool library"},
				ui.text{key = "subtitle", project and p.project.label or "Shared settings · Global", tone = "secondary", wrap = true}},
			undo and kit.button{key = "undo", label = "Undo", on_press = deck.act("ledger_undo", {change_id = p.undo.change_id})},
			kit.button{key = "inventory", label = "All workspace tools", on_press = ui.intent("overview")},
			kit.button{key = "new", disabled = not p.local_user, icon = "plus", label = st.new and "Cancel" or "New…", on_press = ui.intent("new", {crew = st.kind == "subagents"})}),
		not p.settings and N(kit.toolbar, {key = "scope", label = "Library scope"},
			p.project and chip("project", "Workspace", project ~= nil, ui.intent("scope", {scope = "project"})),
			chip("global", "Library", not project, ui.intent("scope", {scope = "global"})),
			project and kit.button{key = "all", label = st.all and "Enabled only" or "Add from library…", on_press = ui.intent("all")},
			not compact and kit.button{key = "compare", label = st.compare and "Hide comparison" or "Compare workspaces", on_press = ui.intent("compare")}),
		(p.error or "") ~= "" and kit.feedback{key = "error", label = "Couldn’t load tools", detail = p.error, kind = "error"},
		filters(p, st, compact), st.compare and not compact and compare(p),
		-- Keep four touch rows for the list and six for the detail, even in landscape.
		grid{key = "asset-grid", grow = 1, min_h = compact and 10 * 44 or nil, border = "border", radius = "radius.md", bg = "bg_sidebar",
			ui.scroll{key = "list", w = not compact and "40%" or nil, h = compact and "40%" or "grow", gap = 2, pad = 8, role = "list",
				ui.text{key = "count", #rows .. " results", tone = "secondary", pad = 8}, table.unpack(rows)},
			ui.separator{key = "divider"},
			st.new and ui.scroll{key = "new-form", grow = 1, pad = 12, gap = 8,
				ui.row{key = "create-kind", gap = 4,
					chip("create-skill", "New skill", not st.crew, ui.intent("create", {crew = false})),
					chip("create-agent", "New profile", st.crew, ui.intent("create", {crew = true}))},
				ui.use(st.crew and "deckhand.settings_crew" or "deckhand.settings_skills", {key = "create"})}
				or detail(p, st, selected, compact)},
		not st.new and p.local_user and st.editing and (not p.edit_path or p.edit_path == st.editing) and ui.use("deckhand.tool_editor", {key = "editor:" .. st.editing:gsub("%%", "%%25"):gsub("/", "%%2F")}))
	if compact then return ui.column{key = "page", grow = 1, page} end
	return page
end

return ui.component{
	id = "deckhand.tools",
	state = {schema = 1, defaults = {scope = "project", query = "", kind = "all", harness = "", trace = "", compare = false, all = false,
		show = "Available", filter = "All", workspace_query = "", tracked = ""}, persist = {"scope", "kind"}, retain = {"query", "harness", "filter", "all", "trace", "selected", "editing", "show", "new", "crew", "overview", "workspace"}},
	select = function(v)
		local t, s = v.tools or {}, v.settings or {}
		local c, exts, defs, review, items, seen = t.catalog or {}, {}, {}, {}, {}, {}
		local fw = (v.status or {}).focus_widget
		local settings = fw == "settings" or fw == "settings_tools"
		local project = type(t.project) == "table" and t.project or nil
		local local_user = v.client.caps.local_window == true
		for _, r in ipairs(s.items or {}) do
			if (r.ext or "") ~= "" and type(r.value) == "boolean" then exts[r.ext] = r.value end
		end
		for _, x in ipairs(s.skills or {}) do if x.source == "deckhand" and x.status ~= "archived" then
			review[x.name] = not x.trusted
			defs["skill:" .. x.name] = x
		end end
		for _, x in ipairs(c.items or {}) do items[#items + 1], seen[x.id] = x, true end
		-- The native catalog lists built-in roles only. Include the user's actual
		-- profiles without inventing catalog activation switches for those rows.
		for _, x in ipairs(s.subagent_profiles or {}) do
			local scoped = x.scope == "project"
			if not x.archived and (not scoped or (project and x.project_cwd == project.workspace)) then
				local id = (scoped and "profile:project:" or "subagent:") .. x.id
				defs[id] = x
				if settings and not seen[id] then items[#items + 1] = {id = id, name = x.name, kind = "subagents", ["local"] = scoped} end
			end
		end
		local reply = local_user and (v.window or {}).last_result or {}
		return {items = items, error = c.error, caps = t.caps or {}, adapters = t.adapters or {}, defs = defs, review = review,
			compare = t.compare or {}, undo = t.undo or {}, exts = exts, docks = (v.workspaces or {}).docks or {}, projects = (v.workspaces or {}).items or {},
			project = project, shared = (t.instructions or {}).shared or {}, local_user = local_user, edit_path = ((reply.data or {}).edit or {}).path,
			small = v.client.width_class ~= "wide", web = not local_user, manage = s.can_manage_tools == true, host = (v.status or {}).host_name or "Deckhand host", settings = settings, inventory = (v.status or {}).left_tab == "inventory" and not settings,
			machines = (v.workspaces or {}).machines or {}, session = (v.tabs or {}).session_title or ""}
	end,
	render = function(p, st, ctx)
		-- Opening Settings over the inventory must not replace the underlying canvas.
		if ctx.placement == "inventory" then p.inventory, p.settings = true, false end
		return body(p, st, ctx.profile == "compact")
	end,
	intents = {
		clear = function(st)
			st.kind, st.harness, st.query, st.show, st.open = "all", "", "", "Available", false
			st.workspace_query, st.workspace_page, st.filter = "", 1, "All"
		end,
		search = function(st, a) if a.overview then st.workspace_query, st.workspace_page = a.value or "", 1 else st.query = a.value or "" end end,
		scope = function(st, a) st.scope = a.scope end,
		kind = function(st, a) st.kind, st.query, st.new = a.kind, "", false end,
		harness = function(st, a) st.harness = a.id end,
		trace = function(st, a) st.trace, st.selected = a.id or "", a.id end,
		select = function(st, a) st.selected, st.trace, st.new, st.edit = a.id, "", false, nil end,
		compare = function(st) st.compare = not st.compare end,
		all = function(st) st.all = not st.all end,
		show = function(st, a) st.show, st.open = a.name or st.show, not st.open end,
		overview = function(st) st.overview = not st.overview end,
		filter = function(st, a) st.filter, st.workspace_page = a.name, 1 end,
		workspace_page = function(st, a) st.workspace_page = a.page end,
		workspace = function(st, a) st.workspace, st.hidden, st.inspected, st.manage, st.only = a.key, false, true, nil, nil end,
		inspector = function(st, a) st.hidden, st.inspected = a.hide, not a.hide end,
		manage = function(st, a) st.manage, st.only = a.key, a.id end,
		track = function(st, a) st.choosing, st.tracked, st.workspace_page = not st.choosing, a.id or st.tracked, 1 end,
		new = function(st, a) st.new, st.crew = not st.new, a.crew end,
		create = function(st, a) st.crew = a.crew end,
		source = function(st, a)
			st.editing = a.path
			deck.actions.dispatch(deck.act(a.kind == "skills" and "skill_list" or "subagent_profiles_get", {edit_path = a.path}))
		end,
		reset = function(st, a)
			st.reset, st.reset_hash = a.path, a.hash
			if a.args then
				if st.model_path == a.args.expected_path then st.model_path = nil end
				deck.actions.dispatch(deck.act("subagent_profile_set", a.args))
			end
		end,
		model = function(st, a) st.model_path, st.model_hash, st.model = a.path, a.hash, a.value or "" end,
		confirm = function(st, a)
			st.confirm, st.default = a.id, a.current
			if a.apply then deck.actions.dispatch(act(0, a.apply, a.current and "off" or "on")) end
		end,
		edit = function(st, a)
			st.edit = a.path
			if a.open then deck.actions.dispatch(deck.act("open_file", {path = a.path, background = true})) end
		end,
	},
}
