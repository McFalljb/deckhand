-- deckhand.edit_ui: Edit UI, the Component Explorer (W13; docs/UI-API.md). Every registered
-- component with the provider standing for it (bundled, the user's override, a mod's
-- replacement), its slots and extensions and a status badge (Bundled, Modified, Added, Conflict,
-- Error); a filter by component id or provider; the Conflict Chooser when two or more providers
-- replace one component (pick the winner or Restore default: deck.ui.choose, an intent); and
-- the failed files with their exact error, file and line, and the bundled fallback in use (if any).
-- It reads deck.ui.inspect() (the bundled VM's read-only snapshot) and deck.view.client.
-- Open source and Edit a copy work on this Mac's files: from a browser (web) they are off with
-- "At your Mac", and the snapshot carries no local path there (nor on a phone).

local function N(ctor, props, ...)
	for i = 1, select("#", ...) do
		local c = select(i, ...)
		if c then props[#props + 1] = c end
	end
	return ctor(props)
end

local STATUS_NAMES = {bundled = "Bundled", modified = "Modified", added = "Added", conflict = "Conflict", error = "Error"}
local STATUS_TONES = {bundled = "muted", modified = "accent", added = "secondary", conflict = "waiting", error = "error"}
local FILTERS = {"all", "modified", "conflict", "error"}
local FILTER_NAMES = {all = "All", modified = "Modified", conflict = "Conflicts", error = "Errors"}
local AT_MAC = "At your Mac"

local function native(id, args)
	return {action = id, args = args, kind = "native"}
end

-- a local-disk action: off (with the hint) from a browser or without a path
local function disk_button(p, key, label, path, action)
	local off = p.web or not path or path == ""
	return N(ui.row, {key = key, gap = 4, align = "center"},
		ui.button{key = "go", label = label, disabled = off, on_press = action},
		p.web and ui.text{key = "hint", AT_MAC, tone = "muted"})
end

local function matches(c, q)
	if q == "" then return true end
	q = string.lower(q)
	return string.find(string.lower(c.id), q, 1, true) ~= nil or string.find(string.lower(c.provider), q, 1, true) ~= nil
end

local function shown(c, st)
	if not matches(c, st.query) then return false end
	if st.filter == "all" then return true end
	if st.filter == "modified" then return c.status == "modified" or c.status == "added" end
	return c.status == st.filter
end

local function component_row(p, c, compact)
	local exts = {}
	for _, e in ipairs(c.extensions or {}) do exts[#exts + 1] = e.slot .. (e.provider ~= "" and (" · " .. e.provider) or "") end
	local modified = c.status == "modified" or c.status == "conflict" or c.status == "error" or c.restored
	return N(ui.column, {key = "comp:" .. c.id, gap = 2, pad = {4, 8}, role = "listitem", label = c.id},
		N(ui.row, {key = "head", gap = 6, align = "center", wrap = true},
			ui.text{key = "id", c.id, weight = "medium"},
			ui.badge{key = "status", STATUS_NAMES[c.status] or c.status, tone = STATUS_TONES[c.status] or "muted"},
			ui.badge{key = "provider", c.provider, tone = c.trust == "bundled" and "muted" or "accent"},
			not compact and (c.name or "") ~= "" and ui.text{key = "file", c.name, tone = "muted"}),
		#exts > 0 and ui.text{key = "slots", "In " .. table.concat(exts, ", "), tone = "secondary", wrap = true},
		(c.last_error or "") ~= "" and ui.text{key = "error", c.last_error, tone = "error", wrap = true},
		N(ui.row, {key = "actions", gap = 4, wrap = true},
			disk_button(p, "open", "Open source", c.path, deck.act("open_file", {path = c.path or ""})),
			-- (not for a component calling what only bundled code may: its copy would not load)
			c.trust == "bundled" and c.copyable and not c.overridden and disk_button(p, "copy", "Edit a copy", c.override_path,
				native("ui_edit_copy", {component = c.id})),
			modified and c.has_bundled and ui.button{key = "restore", label = "Restore default", on_press = ui.intent("restore", {component = c.id})},
			c.winner ~= "" and ui.button{key = "unpin", label = "Clear choice", on_press = ui.intent("choose", {component = c.id, provider = ""})}))
end

local function chooser(p)
	if #p.conflicts == 0 then return nil end
	local rows = {}
	for _, c in ipairs(p.conflicts) do
		local picks = {}
		for i, cand in ipairs(c.candidates or {}) do
			picks[#picks + 1] = ui.button{key = "pick:" .. i, label = "Use " .. cand.provider, selected = c.winner == cand.provider,
				on_press = ui.intent("choose", {component = c.component, provider = cand.provider})}
		end
		if c.has_bundled then
			picks[#picks + 1] = ui.button{key = "default", label = "Restore default", selected = c.winner == "deckhand",
				on_press = ui.intent("restore", {component = c.component})}
		end
		rows[#rows + 1] = ui.column{key = "conflict:" .. c.component, gap = 4, role = "group", label = "Conflict " .. c.component,
			ui.text{key = "what", c.component .. ": " .. #(c.candidates or {}) .. " replacements",
				weight = "medium"},
			ui.text{key = "state", c.winner ~= "" and ("Using " .. c.winner) or "None applies until you choose", tone = c.winner ~= "" and "secondary" or "waiting", wrap = true},
			ui.row{key = "picks", gap = 4, wrap = true, table.unpack(picks)},
		}
	end
	return ui.column{key = "conflicts", gap = 6, pad = 8, bg = "bg_panel", radius = "radius.md", role = "region", label = "Conflicts",
		ui.text{key = "title", "Conflicts", weight = "semibold"},
		table.unpack(rows),
	}
end

local function failures(p)
	local rows = {}
	for i, b in ipairs(p.broken) do
		rows[#rows + 1] = ui.column{key = "broken:" .. i, gap = 2, role = "listitem", label = b.name,
			ui.row{key = "head", gap = 6, align = "center", wrap = true,
				ui.badge{key = "level", "Not loaded", tone = "error"},
				ui.text{key = "file", b.name .. (b.line > 0 and (":" .. b.line) or ""), weight = "medium"},
				ui.badge{key = "provider", b.provider, tone = "muted"},
			},
			ui.text{key = "error", b.text, tone = "error", wrap = true},
			ui.text{key = "fallback", (b.fallback == "bundled" and ("Using the bundled " .. b.component .. " meanwhile") or "Not shown meanwhile") .. "; your file is unchanged", tone = "secondary", wrap = true},
			disk_button(p, "open", "Open source", b.path, deck.act("open_file", {path = b.path or "", line = b.line})),
		}
	end
	local n = 0
	for i, d in ipairs(p.diagnostics) do
		if d.level ~= "info" and n < 12 then
			n = n + 1
			rows[#rows + 1] = ui.column{key = "diag:" .. i, gap = 2, role = "listitem", label = d.text,
				N(ui.row, {key = "head", gap = 6, align = "center", wrap = true},
					ui.badge{key = "level", d.level == "error" and "Error" or "Warning", tone = d.level == "error" and "error" or "waiting"},
					(d.name or "") ~= "" and ui.text{key = "file", d.name .. (d.line > 0 and (":" .. d.line) or ""), weight = "medium"},
					d.component ~= "" and ui.badge{key = "component", d.component, tone = "muted"}),
				ui.text{key = "text", d.text, tone = "secondary", wrap = true},
				(d.name or "") ~= "" and disk_button(p, "open", "Open source", d.path, deck.act("open_file", {path = d.path or "", line = d.line})),
			}
		end
	end
	if #rows == 0 then return nil end
	return ui.column{key = "failures", gap = 6, pad = 8, bg = "bg_panel", radius = "radius.md", role = "region", label = "Problems",
		ui.text{key = "title", "Problems", weight = "semibold"},
		table.unpack(rows),
	}
end

local function body(p, st, compact)
	local filters = {}
	for _, f in ipairs(FILTERS) do
		filters[#filters + 1] = ui.tab{key = "filter:" .. f, label = FILTER_NAMES[f], active = st.filter == f, on_press = ui.intent("filter", {filter = f})}
	end
	local rows = {}
	for _, c in ipairs(p.components) do
		if shown(c, st) then rows[#rows + 1] = component_row(p, c, compact) end
	end
	return N(ui.column, {key = "edit_ui", gap = 8, grow = 1, pad = compact and 6 or 8, role = "region", label = "Edit UI"},
		N(ui.row, {key = "head", gap = 6, align = "center", wrap = true},
			ui.text{key = "title", "Edit UI", weight = "semibold"},
			ui.badge{key = "theme", p.active_theme, tone = "muted"},
			ui.spacer{key = "gap", grow = 1},
			disk_button(p, "reload", "Reload UI", p.web and "" or "here", native("ui_reload", {}))),
		p.safe_mode and N(ui.row, {key = "safe", gap = 6, align = "center", pad = 6, bg = "bg_elevated", radius = "radius.sm", role = "alert", wrap = true},
			ui.text{key = "text", "Safe mode: your and your mods' UI code is off until it is fixed", tone = "waiting", wrap = true},
			disk_button(p, "leave", "Leave safe mode", p.web and "" or "here", native("ui_safe_mode_off", {}))),
		ui.field{key = "search", value = st.query, placeholder = "Filter by component or provider", grow = 1, on_change = ui.intent("search")},
		ui.scroll{key = "filters", axis = "x", ui.tabs{key = "list", label = "Show", table.unpack(filters)}},
		chooser(p),
		failures(p),
		ui.column{key = "components", gap = 2, role = "list", label = "Components", table.unpack(rows)},
		#rows == 0 and ui.text{key = "empty", "No components match", tone = "muted"})
end

return ui.component{
	id = "deckhand.edit_ui",
	api = 1,
	state = {schema = 1, defaults = {query = "", filter = "all"}, persist = {"filter"}},
	select = function(v)
		local s = deck.ui.inspect() or {}
		local c = v.client or {}
		return {
			components = s.components or {}, conflicts = s.conflicts or {}, diagnostics = s.diagnostics or {},
			broken = s.broken or {}, themes = s.themes or {}, active_theme = s.active_theme or "",
			safe_mode = s.safe_mode == true, web = c.platform == "web",
		}
	end,
	render = function(p, st, ctx) return body(p, st, false) end,
	compact = function(p, st, ctx) return body(p, st, true) end,
	intents = {
		search = function(st, a) st.query = a.value or "" end,
		filter = function(st, a) st.filter = a.filter or "all" end,
		choose = function(st, a) deck.ui.choose(a.component, a.provider or "") end,
		restore = function(st, a) deck.ui.choose(a.component, "deckhand") end,
	},
}
