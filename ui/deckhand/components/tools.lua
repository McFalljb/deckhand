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

local KINDS = {"skills", "subagents", "prompts", "extensions", "mods", "mcp", "instructions"}
local KIND_NAMES = {skills = "Skills", subagents = "Subagents", prompts = "Prompts", extensions = "Extensions",
	mods = "Mods", mcp = "MCP", instructions = "Instructions"}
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

local function tool_row(p, st, t, project)
	local r = project and t.here or t.global or {}
	local badges = {}
	for _, a in ipairs(p.adapters) do
		if can_toggle(p.caps, a.id, t.kind) then
			badges[#badges + 1] = ui.badge{key = "supports:" .. a.id, a.name, tone = "secondary"}
		end
	end
	return N(ui.column, {key = "tool:" .. t.id, gap = 6, pad = {10, 12}, bg = "pop", border = "line", radius = "radius.md", role = "listitem", label = t.name},
		N(ui.row, {key = "head", gap = 6, align = "center", wrap = true},
			ui.icon{key = "icon", name = KIND_ICONS[t.kind] or "deck", fg = "purple"},
			ui.text{key = "name", t.name, weight = "semibold", wrap = true},
			ui.badge{key = "kind", KIND_NAMES[t.kind] or t.kind, tone = "muted"},
			(t.owner or "") ~= "" and ui.text{key = "owner", t.owner, tone = "secondary"},
			(t.version or "") ~= "" and ui.text{key = "version", "v" .. t.version, tone = "muted"},
			ui.spacer{key = "gap", grow = 1},
			ui.button{key = "trace", h = 27, pad = {0, 8}, label = "Trace", fg = "hi", selected = st.trace == t.id, on_press = ui.intent("trace", {id = t.id})}),
		N(ui.row, {key = "badges", gap = 5, align = "center", wrap = true},
			ui.badge{key = "source", r.source or "", tone = r.on and "accent" or "muted"},
			project and ui.badge{key = "runtime", RUNTIME_NAMES[r.runtime] or r.runtime, tone = RUNTIME_TONES[r.runtime] or "muted"},
			table.unpack(badges)),
		(r.reason or "") ~= "" and ui.text{key = "reason", r.reason, tone = "muted", wrap = true},
		(r.next_action or "") ~= "" and ui.text{key = "next", r.next_action, tone = "secondary", wrap = true},
		ui.column{key = "actions", align = "end", controls(p, t, project)})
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

local function filters(p, st)
	local kinds = {chip("kind:all", "All", st.kind == "all", ui.intent("kind", {kind = "all"}))}
	for _, k in ipairs(KINDS) do
		kinds[#kinds + 1] = chip("kind:" .. k, KIND_NAMES[k], st.kind == k, ui.intent("kind", {kind = k}))
	end
	local hs = {chip("harness:all", "Any harness", st.harness == "", ui.intent("harness", {id = ""}))}
	for _, a in ipairs(p.adapters) do
		hs[#hs + 1] = chip("harness:" .. a.id, a.name, st.harness == a.id, ui.intent("harness", {id = a.id}))
	end
	return ui.column{key = "filters", gap = 4,
		ui.row{key = "search", gap = 4, pad = {0, 6}, align = "center", bg = "bg_field", border = "line", radius = "radius.md",
			ui.icon{key = "icon", name = "search", fg = "muted"},
			ui.field{key = "tool_search", value = st.query, placeholder = "Filter tools by name or owner", bg = "bg_field", border = "bg_field", w = "grow", on_change = ui.intent("search")},
		},
		ui.column{key = "kinds", ui.row{key = "list", label = "Kind", role = "tablist", nav = "horizontal", gap = 3, wrap = true, table.unpack(kinds)}},
		ui.column{key = "harnesses", ui.row{key = "list", label = "Harness", role = "tablist", nav = "horizontal", gap = 3, wrap = true, table.unpack(hs)}},
	}
end

local function body(p, st, compact)
	local project = st.scope == "project" and p.project and p.project.id or nil
	local rows = {}
	local query = st.query:lower()
	for _, t in ipairs(p.items) do
		local r = project and t.here or t.global
		local keep = (st.kind == "all" or t.kind == st.kind) and can_toggle(p.caps, st.harness, t.kind)
		if keep and query ~= "" then
			keep = (t.name .. " " .. (t.owner or "") .. " " .. t.id):lower():find(query, 1, true) ~= nil
		end
		-- Project tools: what is on here (plus what was turned off here), never the whole library
		if keep and project and r and not r.on and r.workspace == "inherit" and not st.all then keep = false end
		if keep then rows[#rows + 1] = tool_row(p, st, t, project) end
	end
	local undo = p.undo.area == "tools" and (p.undo.change_id or 0) > 0
	return N(ui.column, {key = "tools", gap = 8, pad = compact and 6 or 14, grow = 1, role = "region", label = "Tools"},
		N(ui.row, {key = "head", gap = 6, align = "center", wrap = true},
			ui.tabs{key = "scope", label = "Scope", bg = "bg_field", radius = "radius.md", pad = 2,
				ui.tab{key = "project", label = "Workspace", h = 27, bg = project and "sel" or nil, fg = project and "hi" or "muted",
					active = project ~= nil, disabled = not p.project, on_press = ui.intent("scope", {scope = "project"})},
				chip("global", "Library", not project, ui.intent("scope", {scope = "global"})),
			},
			project and ui.text{key = "workspace", p.project.label, tone = "secondary", wrap = true},
			ui.spacer{key = "gap", grow = 1},
			project and ui.button{key = "all", h = 27, pad = {0, 8}, label = st.all and "Enabled only" or "Add from library…", fg = "hi", on_press = ui.intent("all")},
			undo and ui.button{key = "undo", h = 27, pad = {0, 8}, fg = "hi", bg = "selected", label = "Undo", on_press = deck.act("ledger_undo", {change_id = p.undo.change_id})},
			not compact and ui.button{key = "compare", h = 27, pad = {0, 8}, label = st.compare and "Hide comparison" or "Compare workspaces", on_press = ui.intent("compare")}),
		(p.error or "") ~= "" and ui.text{key = "error", p.error, tone = "error", wrap = true, role = "alert"},
		filters(p, st),
		st.trace ~= "" and trace(p, st),
		st.compare and not compact and compare(p),
		ui.scroll{key = "list", grow = 1, gap = 6, role = "list", table.unpack(rows)},
		#rows == 0 and ui.text{key = "empty", "No tools match", tone = "muted"})
end

return ui.component{
	id = "deckhand.tools",
	state = {schema = 1, defaults = {scope = "project", query = "", kind = "all", harness = "", trace = "", compare = false, all = false}, persist = {"scope", "kind"}},
	select = function(v)
		local t = v.tools or {}
		local c = t.catalog or {}
		local exts = {}
		for _, r in ipairs((v.settings or {}).items or {}) do
			if (r.ext or "") ~= "" and type(r.value) == "boolean" then exts[r.ext] = r.value end
		end
		return {
			items = c.items or {}, error = c.error, caps = t.caps or {}, adapters = t.adapters or {},
			compare = t.compare or {}, undo = t.undo or {}, exts = exts,
			project = type(t.project) == "table" and t.project or nil,
			web = (v.client or {}).platform == "web",
		}
	end,
	render = function(p, st, ctx) return body(p, st, false) end,
	compact = function(p, st, ctx) return body(p, st, true) end,
	intents = {
		search = function(st, a) st.query = a.value or "" end,
		scope = function(st, a) st.scope = a.scope end,
		kind = function(st, a) st.kind = a.kind end,
		harness = function(st, a) st.harness = a.id end,
		trace = function(st, a) st.trace = a.id or "" end,
		compare = function(st) st.compare = not st.compare end,
		all = function(st) st.all = not st.all end,
	},
}
