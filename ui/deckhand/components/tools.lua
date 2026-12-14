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
		return N(ui.row, {key = "controls", gap = 6, wrap = true, justify = "end", align = "center"},
			ui.toggle{key = "default", label = "On for new pi tabs", on = on, disabled = p.web,
				on_toggle = deck.act("set_pi_extension", {name = t.name, on = not on})},
			p.web and ui.text{key = "here", "At your Mac", tone = "muted"})
	end
	return nil
end

local function controls(p, t, project)
	local r = project and t.here or t.global
	if not r then return nil end
	if r.source == "external" or r.source == "missing" or r.source == "unsupported" then return nil end
	if not project then
		local n = native_global(p, t, r)
		if n then return n end
	end
	if project then
		if t.locked then return ui.badge{key = "locked", "Locked", tone = "muted"} end
		return N(ui.row, {key = "controls", gap = 6, wrap = true, justify = "end"},
			not r.on and ui.button{key = "add", h = 27, pad = {0, 8}, label = "Enable", bg = "sel", fg = "hi", on_press = act(project, t.id, "on")},
			r.on and ui.button{key = "remove", h = 27, pad = {0, 8}, label = "Disable", bg = "selected", on_press = act(project, t.id, "off")},
			r.workspace ~= "inherit" and ui.button{key = "inherit", h = 27, pad = {0, 8}, label = "Inherit", fg = "muted", on_press = act(project, t.id, "inherit")})
	end
	return ui.row{key = "controls", gap = 6, wrap = true, justify = "end",
		ui.toggle{key = "default", label = "On by default", on = r.on, on_toggle = act(0, t.id, r.on and "off" or "on")},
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
			kids[#kids + 1] = ui.row{key = "step:" .. i, gap = 6, wrap = true,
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
				cells[#cells + 1] = ui.row{key = "in:" .. j, gap = 6, wrap = true,
					ui.text{key = "where", w.label or "", lines = 1},
					ui.badge{key = "on", c.on and "on" or "off", tone = c.on and "accent" or "muted"},
					ui.text{key = "source", c.source, tone = "muted"},
				}
			end
		end
	end
	return N(ui.column, {key = "trace", gap = 8, pad = 12, bg = "rail", border = "line", radius = "radius.md", role = "complementary", label = "Trace " .. t.name},
		ui.row{key = "head", gap = 6, align = "center", wrap = true,
			ui.text{key = "title", "Trace: " .. t.name, weight = "semibold"},
			ui.spacer{key = "gap", grow = 1},
			ui.button{key = "close", h = 27, pad = {0, 8}, label = "Close", on_press = ui.intent("trace", {id = ""})},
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
	return ui.tab{key = key, label = label, active = active, h = 26, pad = {0, 8}, radius = "radius.md",
		bg = active and "sel" or nil, fg = active and "hi" or "muted", on_press = action}
end

local FILTERS = {"Available", "Project only", "Global", "Overrides", "Disabled", "Needs review"}
local function search(st, overview)
	return ui.row{key = "search", gap = 6, h = 32, w = "grow", pad = {0, 7}, align = "center", bg = "bg_field", border = "line", radius = "radius.md",
		ui.icon{key = "icon", name = "search", fg = "muted"},
		ui.field{key = "tool_search", value = overview and st.workspace_query or st.query, placeholder = overview and "Find a workspace…" or "Filter name, file, agent or scope",
			bg = "bg_field", border = "bg_field", w = "grow", on_change = ui.intent("search", {overview = overview})}}
end

local function overview(p, st, compact)
	local tabs, rows, kinds, docks, seen = {}, {}, {}, {}, {}
	for _, d in ipairs(p.docks) do if d.project and d.project > 0 then docks[d.project] = d.name end end
	for _, t in ipairs(p.items) do kinds[t.id] = t.kind end
	for _, k in ipairs({"All", "Projects", "Dry Docks", "Overrides"}) do
		tabs[#tabs + 1] = chip("filter:" .. k, k, st.filter == k, ui.intent("filter", {name = k}))
	end
	local function matrix_row(key, text, dock, counts, project)
		local cells = {ui.text{key = "name", text, weight = "semibold", w = "grow", clip = true}}
		for _, k in ipairs(KINDS) do
			local name = k == "mcp" and "MCP" or KIND_NAMES[k]
			cells[#cells + 1] = ui.text{key = k, counts and tostring(counts[k] or 0) or (compact and name:sub(1, 1) or name),
				w = compact and 23 or (k == "extensions" and 84 or 60), tone = counts and "secondary" or "muted"}
		end
		return ui.row{key = key, pad = {11, 6}, gap = 3, align = "center", bg = not counts and "rail" or (p.project and p.project.id == project and "sel" or nil),
			on_press = project and project > 0 and ui.intent("workspace", {project = project}) or nil,
			ui.icon{key = "icon", name = dock and "branch" or "folder", fg = dock and "dock_accent" or "hi"}, table.unpack(cells)}
	end
	local function add(key, project, label, counts, override, dock)
		local keep = st.filter == "All" or (st.filter == "Projects" and not dock) or (st.filter == "Dry Docks" and dock) or (st.filter == "Overrides" and override)
		if keep and label:lower():find(st.workspace_query:lower(), 1, true) then rows[#rows + 1] = matrix_row(key, label, dock, counts, project) end
	end
	for j, w in ipairs(p.compare.workspaces or {}) do
		local dock, counts, override = docks[w.project], {}, false
		if (w.project or 0) > 0 then seen[w.project] = true end
		for _, row in ipairs(p.compare.rows or {}) do
			local cell, kind = (row.cells or {})[j], kinds[row.id]
			if cell and kind then
				if cell.on then counts[kind] = (counts[kind] or 0) + 1 end
				if cell.source == "workspace" then override = true end
			end
		end
		add("workspace:" .. j, w.project, dock or w.label or "", counts, override, dock)
	end
	-- The comparison projection covers saved catalog workspaces only. A fresh
	-- project still has a real here-resolution; other new projects inherit defaults.
	local here, defaults = {}, {}
	for _, t in ipairs(p.items) do
		if t.here and t.here.on then here[t.kind] = (here[t.kind] or 0) + 1 end
		if not t["local"] and t.global and t.global.on then defaults[t.kind] = (defaults[t.kind] or 0) + 1 end
	end
	if p.project and not seen[p.project.id] then
		local id = p.project.id
		seen[id] = true
		add("project:" .. id, id, docks[id] or p.project.label, here, false, docks[id])
	end
	for _, pr in ipairs(p.projects) do if not seen[pr.id] then
		add("project:" .. pr.id, pr.id, (docks[pr.id] or pr.label or pr.name) .. " · Defaults", defaults, false, docks[pr.id])
	end end
	for _, d in ipairs(p.docks) do if (d.project or 0) == 0 then
		add("dock:" .. d.id, 0, d.name .. " · Defaults", defaults, false, true)
	end end
	return ui.column{key = "overview", gap = 12, grow = 1, pad = 12,
		ui.row{key = "head", align = "center", gap = 6, wrap = true,
			ui.text{key = "title", "All workspace tools", weight = "semibold", w = "grow"},
			ui.button{key = "library", label = "‹ Tool library", on_press = ui.intent("overview")}},
		ui.row{key = "tabs", gap = 4, wrap = true, table.unpack(tabs)},
		ui.column{key = "hero", pad = 18, gap = 8, bg = "sel", radius = "radius.lg", border = "line",
			ui.text{key = "eyebrow", "WORKSPACE INVENTORY", fg = "hi"}, ui.text{key = "question", "What’s active where?", role = "heading", weight = "bold"},
			ui.text{key = "hint", "Compare active tools or select a workspace to manage its overrides.", tone = "secondary", wrap = true}},
		search(st, true), matrix_row("labels", "Workspace · " .. #rows),
		ui.scroll{key = "matrix", grow = 1, gap = 3, #rows == 0 and ui.text{key = "empty", "No matching workspaces", tone = "muted"} or false, table.unpack(rows)}}
end

local function filters(p, st)
	local kinds = {chip("kind:all", "All", st.kind == "all", ui.intent("kind", {kind = "all"}))}
	for _, k in ipairs(KINDS) do kinds[#kinds + 1] = chip("kind:" .. k, KIND_NAMES[k], st.kind == k, ui.intent("kind", {kind = k})) end
	local scopes, hs = {}, {chip("harness:all", "Any harness", st.harness == "", ui.intent("harness", {id = ""}))}
	for _, a in ipairs(p.adapters) do hs[#hs + 1] = chip("harness:" .. a.id, a.name, st.harness == a.id, ui.intent("harness", {id = a.id})) end
	for i, k in ipairs(FILTERS) do scopes[#scopes + 1] = ui.menu_item{key = "filter:" .. i, label = k, selected = st.show == k, on_press = ui.intent("show", {name = k})} end
	return ui.column{key = "filters", gap = 8,
		ui.row{key = "kinds", gap = 3, wrap = true, role = "tablist", table.unpack(kinds)},
		ui.row{key = "query", gap = 7, search(st, false),
			ui.button{key = "show", label = st.show, icon = "chevron_down", bg = "pop", border = "line", h = 32, on_press = ui.intent("show")}},
		st.open and ui.menu{key = "scopes", table.unpack(scopes)} or false,
		(not p.settings or st.open) and ui.row{key = "harnesses", gap = 3, wrap = true, table.unpack(hs)} or false}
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
	local text = table.concat({t.name, t.id, t.owner or "", t.origin or "", r.source or "", t["local"] and "project" or "global"}, " "):lower()
	return text:find(st.query:lower(), 1, true) ~= nil
end

local function master(p, st, t, project, active)
	local r = project and t.here or t.global or {}
	local pick = ui.intent("select", {id = t.id})
	return N(ui.column, {key = "tool:" .. t.id, gap = 4, pad = 8, radius = "radius.md", selected = active, bg = active and "sel" or nil, on_press = pick},
		ui.row{key = "head", gap = 6, align = "center", on_press = pick,
			ui.icon{key = "icon", name = KIND_ICONS[t.kind] or "deck", fg = "hi"},
			ui.column{key = "title", gap = 3, w = "grow",
				ui.text{key = "name", t.name, weight = "semibold", clip = true},
				ui.text{key = "scope", (KIND_NAMES[t.kind] or t.kind) .. " · " .. (t["local"] and "Project" or "Global"), tone = "secondary"}},
			ui.button{key = "select", label = "›", w = 24, on_press = pick}},
		not p.settings and N(ui.row, {key = "status", gap = 4, wrap = true},
			ui.badge{key = "source", r.source or "", tone = "muted"},
			project and ui.badge{key = "runtime", RUNTIME_NAMES[r.runtime] or r.runtime or "", tone = RUNTIME_TONES[r.runtime] or "muted"},
			ui.button{key = "trace", label = "Trace", on_press = ui.intent("trace", {id = t.id})}),
		not p.settings and controls(p, t, project))
end

local function detail(p, st, t)
	if not t then return ui.text{key = "empty", "No tools match", tone = "muted"} end
	local g, r = t.global or {}, t.here or t.global or {}
	local source = t.origin or ""
	local shared = t.id == "instruction:shared"
	local path = t.path or (t.kind == "skills" and p.paths[t.name] or nil)
	if shared then path = p.shared.path end
	local edit = path and path:sub(1, 1) == "/" and not p.web
	-- A tab's basename cannot identify a document. Only the instruction projection
	-- or an editor with this exact path can supply an inline buffer.
	local file = shared and p.shared or p.docs[path]
	if edit and st.edit == path and file and (file.doc or 0) > 0 then
		return ui.column{key = "detail", grow = 1, gap = 8, pad = 10,
			ui.row{key = "bar", gap = 6, align = "center",
				ui.text{key = "name", t.name, w = "grow", weight = "semibold"},
				ui.badge{key = "dirty", file.dirty and "Unsaved" or "Saved", tone = file.dirty and "waiting" or "done"},
				ui.button{key = "save", label = "Save ⌘S", disabled = not file.dirty, on_press = deck.act("doc_save", {doc_id = file.doc})},
				ui.button{key = "done", label = "Done", on_press = ui.intent("edit")}},
			ui.surface{key = "editor", kind = "editor", view = "doc:" .. file.doc, grow = 1, min_h = 140}}
	end
	local modes = {}
	if p.project and t.here and not t.locked and r.source ~= "external" and r.source ~= "missing" and r.source ~= "unsupported" then
		for _, label in ipairs({"Inherit", "On", "Off"}) do
			local mode = label:lower()
			local active = (r.workspace or "inherit") == mode
			modes[#modes + 1] = ui.button{key = mode, label = label, w = "grow", h = 27, selected = active, bg = active and "sel" or "bg_field",
				on_press = act(p.project.id, t.id, mode)}
		end
	end
	local function pair(key, label, value)
		return ui.row{key = key, gap = 6, ui.text{key = "label", label, tone = "muted", w = "grow"}, ui.text{key = "value", value, weight = "medium", wrap = true}}
	end
	local desc = (r.reason or "") ~= "" and r.reason or (r.next_action or "")
	if desc == "" then desc = (KIND_NAMES[t.kind] or t.kind) .. " · " .. (RUNTIME_NAMES[r.runtime] or r.source or "") end
	return N(ui.scroll, {key = "detail", grow = 1, gap = 11, pad = 14, bg = "bg_panel"},
		ui.row{key = "head", gap = 6, align = "center",
			ui.icon{key = "icon", name = KIND_ICONS[t.kind] or "deck", fg = "purple"},
			ui.text{key = "kind", (KIND_NAMES[t.kind] or t.kind):upper(), tone = "muted", w = "grow"},
			ui.badge{key = "state", r.on and "Enabled" or "Disabled", tone = r.on and "done" or "muted"}},
		ui.text{key = "name", t.name, role = "heading", weight = "bold", wrap = true},
		ui.text{key = "description", desc, tone = "secondary", wrap = true},
		N(ui.column, {key = "scope-card", gap = 9, pad = 12, bg = "rail", border = "line", radius = "radius.md"},
			pair("defined", "Defined in", t["local"] and "Project" or "Global"), pair("host", "Host", t.owner or ""),
			ui.text{key = "file-label", "Source file", tone = "muted"}, ui.text{key = "file", path or (source ~= "" and source or t.id), fg = "hi", wrap = true},
			pair("global-default", "Global default", g.on and "On" or "Off"),
			p.project and ui.text{key = "project", "Project · " .. p.project.label .. " · " .. (r.source or ""), tone = "secondary", wrap = true},
			#modes > 0 and ui.row{key = "activation", pad = 3, bg = "bg_field", radius = "radius.md", table.unpack(modes)}),
		controls(p, t),
		N(ui.row, {key = "actions", gap = 5, wrap = true},
			edit and ui.button{key = "edit", label = file and "Edit here →" or "Open in editor →", bg = "hi", fg = "text_on_accent",
				on_press = file and ui.intent("edit", {path = path, open = (file.doc or 0) == 0}) or deck.act("open_file", {path = path})},
			ui.button{key = "trace", label = "Trace", on_press = ui.intent("trace", {id = t.id})}),
		st.trace == t.id and trace(p, st))
end

local function body(p, st, compact)
	if st.overview then return overview(p, st, compact) end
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
	return N(ui.column, {key = "tools", gap = 10, pad = p.settings and 0 or 10, grow = 1, role = "region", label = "Tool library"},
		N(ui.row, {key = "head", gap = 6, align = "center", wrap = compact},
			ui.text{key = "title", "Tool library", role = "heading", weight = "bold", w = "grow"},
			undo and ui.button{key = "undo", label = "Undo", on_press = deck.act("ledger_undo", {change_id = p.undo.change_id})},
			ui.button{key = "inventory", label = "All workspace tools", on_press = ui.intent("overview")},
			not p.web and ui.button{key = "new", icon = "plus", label = st.new and "Cancel" or "New", bg = "pop", border = "line", on_press = ui.intent("new")}),
		not p.settings and N(ui.row, {key = "scope", gap = 5, wrap = true},
			p.project and chip("project", "Workspace", project ~= nil, ui.intent("scope", {scope = "project"})),
			chip("global", "Library", not project, ui.intent("scope", {scope = "global"})),
			project and ui.button{key = "all", label = st.all and "Enabled only" or "Add from library…", on_press = ui.intent("all")},
			not compact and ui.button{key = "compare", label = st.compare and "Hide comparison" or "Compare workspaces", on_press = ui.intent("compare")}),
		(p.error or "") ~= "" and ui.text{key = "error", p.error, tone = "error", wrap = true},
		filters(p, st), st.compare and not compact and compare(p),
		grid{key = "asset-grid", grow = 1, border = "line", radius = "radius.md", bg = "rail",
			ui.scroll{key = "list", w = not compact and "40%" or nil, h = compact and "40%" or "grow", gap = 2, pad = 7, role = "list",
				ui.text{key = "count", #rows .. " RESULTS", tone = "muted", pad = 6}, table.unpack(rows)},
			ui.separator{key = "divider"},
			st.new and ui.scroll{key = "new-form", grow = 1, pad = 10, ui.use(st.kind == "subagents" and "deckhand.settings_crew" or "deckhand.settings_skills", {key = "create"})}
				or detail(p, st, selected)})
end

return ui.component{
	id = "deckhand.tools",
	state = {schema = 1, defaults = {scope = "project", query = "", kind = "all", harness = "", trace = "", compare = false, all = false,
		show = "Available", filter = "All", workspace_query = ""}, persist = {"scope", "kind"}},
	select = function(v)
		local t, s = v.tools or {}, v.settings or {}
		local c, exts, paths, review = t.catalog or {}, {}, {}, {}
		local root, docs = "", {}
		for _, x in ipairs((v.docs or {}).items or {}) do
			if x.path and x.kind == "editor" and (x.doc or 0) > 0 then docs[x.path] = x end
		end
		for _, r in ipairs(s.items or {}) do
			if (r.ext or "") ~= "" and type(r.value) == "boolean" then exts[r.ext] = r.value end
			if r.id == "main_folder" then root = r.value or "" end
		end
		for _, x in ipairs(s.skills or {}) do if x.source == "deckhand" then
			review[x.name] = not x.trusted
			if x.path then paths[x.name] = x.path:sub(1, 1) == "/" and x.path or (root ~= "" and root .. "/" .. x.path or nil) end
		end end
		return {docs = docs, items = c.items or {}, error = c.error, caps = t.caps or {}, adapters = t.adapters or {}, paths = paths, review = review,
			compare = t.compare or {}, undo = t.undo or {}, exts = exts, docks = (v.workspaces or {}).docks or {}, projects = (v.workspaces or {}).items or {},
			project = type(t.project) == "table" and t.project or nil, shared = (t.instructions or {}).shared or {},
			web = (v.client or {}).platform == "web", settings = (v.status or {}).focus_widget == "settings"}
	end,
	render = function(p, st) return body(p, st, false) end,
	compact = function(p, st) return body(p, st, true) end,
	intents = {
		search = function(st, a) if a.overview then st.workspace_query = a.value or "" else st.query = a.value or "" end end,
		scope = function(st, a) st.scope = a.scope end,
		kind = function(st, a) st.kind = a.kind end,
		harness = function(st, a) st.harness = a.id end,
		trace = function(st, a) st.trace, st.selected = a.id or "", a.id end,
		select = function(st, a) st.selected, st.trace, st.new, st.edit = a.id, "", false, nil end,
		compare = function(st) st.compare = not st.compare end,
		all = function(st) st.all = not st.all end,
		show = function(st, a) st.show, st.open = a.name or st.show, not st.open end,
		overview = function(st) st.overview = not st.overview end,
		filter = function(st, a) st.filter = a.name end,
		workspace = function(st, a)
			st.scope, st.overview = "project", false
			deck.actions.dispatch(deck.act("select_project", {project_id = a.project}))
		end,
		new = function(st) st.new = not st.new end,
		edit = function(st, a)
			st.edit = a.path
			if a.open then deck.actions.dispatch(deck.act("open_file", {path = a.path, background = true})) end
		end,
	},
}
