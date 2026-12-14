-- deckhand.settings: the Settings overlay (D06). A modal dialog above the desk with a rail of
-- fourteen sections, a live search across every registry setting (deck.view.settings.items: all
-- of src/core/settings_registry.odin's SETTINGS, with their exact labels, kinds and values) and
-- the section names, and an Esc that unwinds one layer at a time: the search, then the section,
-- then Settings itself (the keyboard goes back to the pane it came from). Opened on focus
-- "shortcuts" (⌘/, the palette's Shortcuts) it shows the Keyboard section until the user picks
-- another (which makes the focus "settings" again). Keyboard & Menus lists each menu's shortcuts
-- as the menu bar has them (deck.view.window.menus: the window's own).
--
-- The bespoke sections place their own components: Instructions (deckhand.instructions, with
-- the real editor inside Settings as a ui.surface on the shared document), Tools & Templates
-- (deckhand.tools, deckhand.templates), Agent Access (deckhand.agent_access) and Edit UI
-- (deckhand.edit_ui, the Component Explorer). A row only this
-- Mac's user may change says so, and a browser sees it read-only.
--
-- Compact (a phone): a section list, then one section's controls in a vertical scroll; nothing
-- wider than the screen.

local SECTIONS = {
	{id = "general", name = "General", words = "sessions folders safety notifications setup"},
	{id = "appearance", name = "Appearance & Themes", words = "look theme light dark text motion"},
	{id = "harnesses", name = "Harnesses", words = "pi claude codex antigravity copilot accounts"},
	{id = "instructions", name = "Instructions", words = "agents.md shared rules effective preview"},
	{id = "tools", name = "Tools & Templates", words = "skills subagents prompts extensions mods mcp setup template library"},
	{id = "crew", name = "Crew / Subagents", words = "subagents worker reviewer researcher simplifier crew profiles"},
	{id = "agent_access", name = "Agent Access", words = "grants delegation permission agent access revoke"},
	{id = "atlas", name = "Atlas & Memory", words = "atlas memory learning models jobs automation"},
	{id = "browser", name = "Browser & Apps", words = "browser web page app tabs"},
	{id = "machines", name = "Machines & SSH", words = "machines remote ssh hub"},
	{id = "web", name = "Web & Phone / Push", words = "web browser phone pair push devices"},
	{id = "keyboard", name = "Keyboard & Menus", words = "keys shortcuts keyboard menus"},
	{id = "edit_ui", name = "Edit UI", words = "edit ui components override mod theme lua reload safe mode conflict"},
	{id = "updates", name = "Updates & Mods / Safety Dial", words = "update version mods safety dial autonomy signature"},
}

-- Where a registry row sits: its id first, else its registry section.
local PLACE_BY_ID = {
	update_checks = "updates", setup = "general", shortcuts = "keyboard", control_token = "general",
	dial_mods = "updates", dial_atlas_memory = "updates", dial_atlas_skills = "updates",
	web_access = "web", web_listen = "web", web_pair = "web", web_devices = "web",
}
local PLACE_BY_SECTION = {
	appearance = "appearance", sessions = "general", notifications = "general", agents = "harnesses",
	instructions = "instructions", subagents = "crew", skills = "tools", atlas = "atlas",
	policies = "agent_access", jobs = "atlas", mods = "updates", machines = "machines", project = "tools",
}

-- a node whose optional children may be nil (`cond and ui.x{} or nil`): the nils are dropped,
-- so no hole ever cuts a child list short
local function N(ctor, props, ...)
	for i = 1, select("#", ...) do
		local c = select(i, ...)
		if c then props[#props + 1] = c end
	end
	return ctor(props)
end

local function place(item)
	return PLACE_BY_ID[item.id] or PLACE_BY_SECTION[item.section] or "general"
end

local function section_name(id)
	for _, s in ipairs(SECTIONS) do if s.id == id then return s.name end end
	return id
end

-- every word of the query in one of the fields (case-insensitive, plain)
local function matches(words, ...)
	if #words == 0 then return true end
	local hay = string.lower(table.concat({...}, " "))
	for _, w in ipairs(words) do
		if not string.find(hay, w, 1, true) then return false end
	end
	return true
end

local function split(q)
	local out = {}
	for w in string.gmatch(string.lower(q or ""), "%S+") do out[#out + 1] = w end
	return out
end

-- a window action (actions.odin): the window runs it
local function native(id, args)
	return {action = id, args = args, kind = "native"}
end

local SWITCH_ARGS = {
	set_pi_extension = function(r, on) return {name = r.ext, on = on} end,
	set_claude_default_flags = function(r, on)
		return {skip_permissions = on, harness = r.id == "codex_full_access" and "codex" or "claude"}
	end,
	set_claude_usage = function(r, on)
		return r.id == "claude_usage_statusline" and {statusline = on} or {background = on}
	end,
	set_notifications = function(r, on) return {dock = on} end,
}
-- a switch whose on and off are two commands (no `on` argument): the jobs kill switch
local SWITCH_COMMANDS = {jobs_pause = {on = "jobs_pause", off = "jobs_resume"}}
local CHOICE_ARG = {set_appearance = "mode", set_theme = "name", set_text_size = "size"}
-- terminal text: 0 (the look's) or TERM_MIN..TERM_MAX points (set_terminal_text_size)
local TERM_MIN, TERM_MAX = 9, 28

local function control(r, web)
	local locked = web and r.this_mac_only
	local key = "control:" .. r.id
	if r.kind == "switch" then
		local on = r.value == true
		local two = SWITCH_COMMANDS[r.command]
		local act
		if two then
			act = deck.act(on and two.off or two.on, {})
		else
			act = deck.act(r.command, SWITCH_ARGS[r.command] and SWITCH_ARGS[r.command](r, not on) or {on = not on})
		end
		return ui.toggle{key = key, label = r.label, clip = true, on = on, disabled = locked, on_toggle = act}
	elseif r.kind == "choice" then
		local kids = {}
		for i, c in ipairs(r.choices or {}) do
			local name = string.lower(c.name)
			kids[#kids + 1] = ui.button{key = "choice:" .. i, label = c.name, selected = r.value == name, disabled = locked,
				on_press = deck.act(r.command, {[CHOICE_ARG[r.command] or "value"] = name})}
		end
		return ui.row{key = key, gap = 4, wrap = true, table.unpack(kids)}
	elseif r.kind == "stepper" then
		local v = tonumber(r.value) or 0
		local less = v <= TERM_MIN and 0 or math.min(v - 1, TERM_MAX)
		local more = v < TERM_MIN and TERM_MIN or math.min(v + 1, TERM_MAX)
		return ui.row{key = key, gap = 4, align = "center",
			ui.button{key = "less", label = "−", disabled = locked or v == 0, on_press = deck.act(r.command, {pt = less})},
			ui.text{key = "value", v == 0 and "Default" or (tostring(v) .. " pt")},
			ui.button{key = "more", label = "+", disabled = locked or v >= TERM_MAX, on_press = deck.act(r.command, {pt = more})},
		}
	end
	if r.id == "subfolders" then
		return ui.button{key = "open_subfolders", label = "Open…", h = 28, bg = "pop", border = "line",
			disabled = web, on_press = ui.intent("folders")}
	end
	-- button, status, list, grid: the window's own action for the row (actions.odin); a row with
	-- none has no button (never one that does nothing)
	if (r.action or "") == "" then return nil end
	local label = r.read_only and "Show" or "Open…"
	return ui.button{key = key, label = label, h = 28, bg = "pop", border = "line", disabled = locked, on_press = native(r.action, {setting = r.id})}
end

local function row(r, web, show_section)
	local badges = {}
	if r.badge ~= nil and r.badge ~= "" then badges[#badges + 1] = ui.badge{key = "applies", r.badge, tone = "muted"} end
	if r.this_mac_only then badges[#badges + 1] = ui.badge{key = "here", "Only you, at this Mac", tone = "secondary"} end
	if r.read_only then badges[#badges + 1] = ui.badge{key = "ro", "Read-only", tone = "muted"} end
	local value
	if type(r.value) == "string" and r.value ~= "" and r.kind ~= "choice" then
		value = ui.text{key = "value", r.value, tone = "secondary", lines = 1}
	end
	local inline = r.kind ~= "choice" and r.kind ~= "stepper"
	local head = N(ui.column, {key = "head", gap = 4, w = inline and "grow" or nil},
		N(ui.row, {key = "title", gap = 6, wrap = true},
			ui.text{key = "label", (r.label:gsub("…$", "")), weight = "medium"},
			show_section and ui.badge{key = "where", section_name(place(r)), tone = "muted"},
			table.unpack(badges)),
		(r.hint or "") ~= "" and ui.text{key = "hint", r.hint, tone = "muted", wrap = true},
		value)
	return N(inline and ui.row or ui.column, {key = "setting:" .. r.id, gap = inline and 12 or 4,
		pad = {10, 4}, role = "listitem", label = r.label}, head, control(r, web))
end

-- the rows of one section, under their cards, in the registry's order
local function cards(p, sid)
	local order, by = {}, {}
	for _, r in ipairs(p.items) do
		if place(r) == sid then
			local c = r.card ~= "" and r.card or "_"
			if not by[c] then by[c] = {}; order[#order + 1] = c end
			by[c][#by[c] + 1] = r
		end
	end
	local out = {}
	for _, c in ipairs(order) do
		local kids = {}
		for _, r in ipairs(by[c]) do
			if #kids > 0 then kids[#kids + 1] = ui.separator{key = "line:" .. r.id} end
			kids[#kids + 1] = row(r, p.web, false)
		end
		out[#out + 1] = N(ui.column, {key = "card:" .. c, gap = 2, pad = 12, bg = "bg_panel", border = "line", radius = "radius.md", role = "group",
			label = c ~= "_" and c or section_name(sid)},
			c ~= "_" and ui.text{key = "title", c, weight = "semibold"},
			table.unpack(kids))
	end
	return out
end

local function harness_cards(p)
	local out = {}
	for _, h in ipairs(p.harnesses) do
		local state = h.installed and (h.version ~= "" and h.version or "Installed") or "Not installed"
		out[#out + 1] = N(ui.row, {key = "harness:" .. h.id, gap = 6, align = "center", wrap = true, pad = {4, 8}},
			ui.text{key = "name", h.name, weight = "medium"},
			ui.badge{key = "state", state, tone = h.installed and "done" or "waiting"},
			h.signed_out and ui.badge{key = "auth", "Signed out", tone = "error"},
			#(h.accounts or {}) > 0 and ui.badge{key = "accounts", #h.accounts .. " account" .. (#h.accounts == 1 and "" or "s"), tone = "muted"},
			(h.chosen or "") ~= "" and ui.text{key = "chosen", "New tabs: " .. h.chosen, tone = "secondary", lines = 1},
			(h.plan or "") ~= "" and ui.badge{key = "plan", h.plan, tone = "muted"})
	end
	return ui.column{key = "harness-summary", gap = 2, pad = 8, bg = "bg_panel", radius = "radius.md", role = "group", label = "Harnesses",
		ui.text{key = "title", "pi, Claude Code, Codex, Antigravity and Copilot", weight = "semibold"},
		table.unpack(out),
	}
end

local function looks(p)
	local kids = {}
	for _, l in ipairs(p.looks) do
		kids[#kids + 1] = ui.button{key = "look:" .. l.id, label = l.name .. " (dark · light)", selected = l.current,
			disabled = l.action == "", on_press = l.action ~= "" and native(l.action) or nil}
	end
	return ui.column{key = "looks", gap = 4, pad = 8, bg = "bg_panel", radius = "radius.md", role = "group", label = "Looks",
		ui.text{key = "title", "Looks", weight = "semibold"},
		ui.row{key = "list", gap = 4, wrap = true, table.unpack(kids)},
	}
end

-- Settings › Machines: each machine's Connect (machine_connect: connect now, or Take back), Log in
-- (machine_login, when its ssh wants a password), Open page (machine_open_page: a port of its own
-- 127.0.0.1 in a browser tab here) and Remove (machine_remove: the core asks first). This Mac's
-- user's only: a browser sees them disabled.
local function machines(p, st)
	local kids = {}
	-- digits only: tonumber would take "0x1F90", "1e3", "3000.5", "-1" and " 3000 "
	local port = (st.port or ""):match("^%d+$") and tonumber(st.port) or nil
	for _, m in ipairs(p.machines.items or {}) do
		local online = m.status == "online"
		local paging = st.page_for == m.no
		kids[#kids + 1] = N(ui.column, {key = "machine:" .. m.no, gap = 2},
			N(ui.row, {key = "head", gap = 6, align = "center", wrap = true},
				ui.text{key = "name", m.name, weight = "medium"},
				ui.badge{key = "status", m.status, tone = online and "done" or "muted"},
				(m.version or "") ~= "" and ui.text{key = "version", m.version, tone = "muted"},
				ui.spacer{key = "gap", grow = 1},
				ui.button{key = "connect", label = online and "Reconnect" or "Connect", disabled = p.web,
					on_press = deck.act("machine_connect", {no = m.no})},
				m.status == "needs_login" and ui.button{key = "login", label = "Log in", disabled = p.web,
					on_press = deck.act("machine_login", {no = m.no})},
				ui.button{key = "page", label = paging and "Cancel" or "Open page…", disabled = p.web or not online,
					on_press = ui.intent("page", {no = m.no})},
				ui.button{key = "remove", label = "Remove", disabled = p.web, on_press = deck.act("machine_remove", {no = m.no})}),
			paging and ui.row{key = "page_form", gap = 6, align = "center",
				ui.field{key = "port", value = st.port, placeholder = "Port on " .. m.name .. " (e.g. 3000)", grow = 1, on_change = ui.intent("port")},
				ui.button{key = "open", label = "Open", disabled = port == nil,
					on_press = port and deck.act("machine_open_page", {no = m.no, port = port}) or nil},
			})
	end
	if #kids == 0 then kids[1] = ui.text{key = "none", "No machines yet", tone = "muted"} end
	return ui.column{key = "machine-list", gap = 2, pad = 8, bg = "bg_panel", radius = "radius.md", role = "group", label = "Machines", table.unpack(kids)}
end

local function web(p)
	local w = p.web_access
	local kids = {}
	for _, d in ipairs(w.devices or {}) do
		kids[#kids + 1] = N(ui.row, {key = "device:" .. d.id, gap = 6, align = "center"},
			ui.text{key = "name", d.name ~= "" and d.name or d.id, weight = "medium"},
			d.linked and ui.badge{key = "linked", "Connected", tone = "done"},
			ui.button{key = "revoke", label = "Revoke", on_press = deck.act("web_revoke", {id = d.id})})
	end
	return ui.column{key = "web-status", gap = 4, pad = 8, bg = "bg_panel", radius = "radius.md", role = "group", label = "Web access",
		N(ui.row, {key = "state", gap = 6},
			ui.badge{key = "listening", w.listening and "Listening" or "Not listening", tone = w.listening and "done" or "muted"},
			w.failed and ui.badge{key = "failed", "Could not listen", tone = "error"},
			w.pairing and ui.badge{key = "pairing", "Pairing code open", tone = "waiting"}),
		ui.text{key = "push", "Push notifications are turned on per browser, from its bell.", tone = "muted", wrap = true},
		table.unpack(kids),
	}
end

-- Settings › Updates: the version, its phase, and the commands of Deckhand's update bar
-- (deckhand.update_bar): Check for updates (update_check), Download (update_download), Later
-- (update_later), Skip this version (update_skip) and, once it is ready, Restart to update
-- (update_install). All the user's.
local PHASE = {none = "Up to date", checking = "Checking…", downloading = "Downloading…", ready = "Ready to install",
	failed = "Update failed", installed = "Installed"}
local function updates(p)
	local u, s = p.updates, p.safety
	local phase = u.phase or "none"
	local dials = {}
	for _, d in ipairs({{"dial_mods", "Mods"}, {"dial_atlas_memory", "Atlas Memory"}, {"dial_atlas_skills", "Atlas Skills"}}) do
		dials[#dials + 1] = ui.badge{key = d[1], d[2] .. ": " .. (s[d[1]] or "balanced"), tone = "secondary"}
	end
	local offer = u.offered and phase ~= "downloading" and phase ~= "ready"
	return N(ui.column, {key = "update-status", gap = 4, pad = 8, bg = "bg_panel", radius = "radius.md", role = "group", label = "Updates"},
		N(ui.row, {key = "version", gap = 6, wrap = true},
			ui.text{key = "current", "Deckhand " .. ((u.current or "") ~= "" and u.current or "development build"), weight = "medium"},
			(u.latest or "") ~= "" and ui.badge{key = "latest", "Latest " .. u.latest, tone = "accent"},
			ui.badge{key = "signed", u.signed and "Signed release" or "No signature seen", tone = u.signed and "done" or "muted"},
			ui.badge{key = "phase", (offer and phase ~= "failed") and "Update available" or (PHASE[phase] or phase),
				tone = phase == "failed" and "error" or (phase == "ready" and "done" or (phase == "downloading" and "running" or "muted"))}),
		(phase == "failed" and (u.message or "") ~= "") and ui.text{key = "message", u.message, tone = "error", wrap = true, live = "polite"},
		(u.cannot or "") ~= "" and ui.text{key = "cannot", u.cannot, tone = "muted", wrap = true},
		N(ui.row, {key = "update_actions", gap = 4, wrap = true},
			ui.button{key = "check", label = "Check for updates", disabled = phase == "checking" or phase == "downloading",
				on_press = deck.act("update_check", {})},
			offer and ui.button{key = "download", label = "Download update", on_press = deck.act("update_download", {})},
			offer and ui.button{key = "later", label = "Later", on_press = deck.act("update_later", {})},
			offer and ui.button{key = "skip", label = "Skip this version", on_press = deck.act("update_skip", {})},
			(phase == "ready" and u.can_install) and ui.button{key = "install", label = "Restart to update", on_press = deck.act("update_install", {})}),
		ui.row{key = "dials", gap = 4, wrap = true, table.unpack(dials)},
		(s.mods_paused or s.learning_paused) and ui.badge{key = "paused", "Paused by you", tone = "waiting"})
end

local function crew(p)
	local kids = {}
	for _, t in ipairs(p.tools) do
		if t.kind == "subagents" then
			local g = t.global or {}
			kids[#kids + 1] = ui.row{key = "crew:" .. t.id, gap = 6, align = "center",
				ui.text{key = "name", t.name, weight = "medium"},
				ui.badge{key = "source", g.source or "", tone = "muted"},
				ui.toggle{key = "on", label = "On by default", on = g.on == true, disabled = t.locked,
					on_toggle = deck.act("catalog_set_activation", {project_id = 0, tool_id = t.id, mode = g.on and "off" or "on"})},
			}
		end
	end
	if #kids == 0 then kids[1] = ui.text{key = "none", "No subagents in the library", tone = "muted"} end
	return {ui.column{key = "crew-list", gap = 2, pad = 8, bg = "bg_panel", radius = "radius.md", role = "group", label = "Crew", table.unpack(kids)}}
end

local function browser()
	return {ui.column{key = "browser-info", gap = 4, pad = 8, bg = "bg_panel", radius = "radius.md", role = "group", label = "Browser & Apps",
		ui.text{key = "about", "Browser and app tabs open beside terminals; their controls live in each tab.", wrap = true},
		ui.row{key = "actions", gap = 4,
			ui.button{key = "browser", label = "Open a browser tab", on_press = deck.act("browser_open", {})},
		},
	}}
end

-- Keyboard & Menus: each menu's shortcuts, as the menu bar has them (the window's: none on the web)
local function shortcuts(p)
	local out = {}
	for i, m in ipairs(p.menus) do
		if #(m.items or {}) > 0 then
			local rows = {}
			for j, it in ipairs(m.items) do
				rows[#rows + 1] = ui.row{key = "key:" .. j, gap = 8,
					ui.text{key = "title", it.title, grow = 1},
					ui.badge{key = "keys", it.keys, tone = "muted"}}
			end
			out[#out + 1] = ui.column{key = "menu:" .. i, gap = 2, pad = 8, bg = "bg_panel", radius = "radius.md", role = "group", label = m.title,
				ui.text{key = "title", m.title, weight = "semibold"}, table.unpack(rows)}
		end
	end
	return out
end

-- one section's content
local function section(p, sid, st)
	if sid == "instructions" then return {ui.use("deckhand.instructions", {key = "instructions"})} end
	if sid == "tools" then
		return {ui.use("deckhand.tools", {key = "tools"}), ui.use("deckhand.templates", {key = "templates"})}
	end
	if sid == "agent_access" then return {ui.use("deckhand.agent_access", {key = "agent_access"})} end
	if sid == "edit_ui" then return {ui.use("deckhand.edit_ui", {key = "edit_ui"})} end
	if sid == "crew" then return crew(p) end
	if sid == "browser" then return browser() end
	local out = {}
	if sid == "harnesses" then out[#out + 1] = harness_cards(p) end
	if sid == "appearance" then out[#out + 1] = looks(p) end
	if sid == "machines" then out[#out + 1] = machines(p, st) end
	if sid == "web" then out[#out + 1] = web(p) end
	if sid == "updates" then out[#out + 1] = updates(p) end
	for _, c in ipairs(cards(p, sid)) do out[#out + 1] = c end
	if sid == "keyboard" then for _, c in ipairs(shortcuts(p)) do out[#out + 1] = c end end
	return out
end

-- the search: every matching setting (with its section) and every matching section
local function results(p, q)
	local words = split(q)
	local secs, rows = {}, {}
	for _, s in ipairs(SECTIONS) do
		if matches(words, s.name, s.words) then
			secs[#secs + 1] = ui.button{key = "goto:" .. s.id, label = s.name, on_press = ui.intent("section", {id = s.id, shortcuts = p.start ~= nil})}
		end
	end
	local secnames = {}
	for _, s in ipairs(p.sections) do secnames[s.id] = s.name .. " " .. (s.keywords or "") end
	for _, r in ipairs(p.items) do
		if matches(words, r.label, r.hint, r.keywords, r.card, section_name(place(r)), secnames[r.section] or "") then
			rows[#rows + 1] = row(r, p.web, true)
		end
	end
	return N(ui.column, {key = "results", gap = 6, role = "region", label = "Search results"},
		ui.text{key = "count", (#rows) .. " of " .. p.count .. " settings", tone = "muted", live = "polite"},
		#secs > 0 and ui.row{key = "sections", gap = 4, wrap = true, table.unpack(secs)},
		ui.column{key = "rows", gap = 2, role = "list", table.unpack(rows)},
		(#rows == 0 and #secs == 0) and ui.text{key = "none", "Nothing matches", tone = "muted"})
end

local function folders(st)
	if not st.folders then return false end
	local choices = {}
	for _, name in ipairs({"Sessions", "Jobs", "Memory", "Atlas", "Chats"}) do
		local key = name:lower()
		choices[#choices + 1] = ui.menu_item{key = "folder:" .. key, icon = "folder", label = name .. "…",
			on_press = ui.intent("folders", {folder = key})}
	end
	return ui.menu{key = "folder_menu", label = "Change subfolder", w = 190, on_toggle = ui.intent("folders"), table.unpack(choices)}
end

local function header(p, st)
	return ui.row{key = "header", gap = 6, align = "center", pad = {6, 8},
		ui.field{key = "search", bg = "bg_field", h = 33, value = st.query, placeholder = "Search " .. p.count .. " settings", grow = 1, on_change = ui.intent("search")},
		ui.button{key = "esc", label = "Esc", desc = "Back one layer", on_press = ui.intent("back")},
	}
end

return ui.component{
	id = "deckhand.settings",
	state = {schema = 1, defaults = {section = "general", query = "", picked = false, folders = false, page_for = 0, port = ""}, persist = {"section"}},
	select = function(v)
		local s, c, t, w = v.settings or {}, v.client or {}, v.tools or {}, v.window or {}
		local items = s.items or {}
		return {
			start = (v.status or {}).focus_widget == "shortcuts" and "keyboard" or nil,
			items = items, sections = s.sections or {}, count = s.count or #items, looks = s.looks or {},
			harnesses = s.harnesses or {}, machines = s.machines or {}, web_access = s.web or {},
			safety = s.safety or {}, updates = s.updates or {}, web = c.platform == "web",
			tools = (t.catalog or {}).items or {}, menus = w.menus or {},
		}
	end,
	render = function(p, st, ctx)
		local rail = {}
		local sec = p.start or st.section
		for _, s in ipairs(SECTIONS) do
			rail[#rail + 1] = ui.tab{key = "section:" .. s.id, w = "grow", h = 32, label = s.name, active = st.query == "" and sec == s.id,
				bg = st.query == "" and sec == s.id and "sel" or nil,
				on_press = ui.intent("section", {id = s.id, shortcuts = p.start ~= nil})}
		end
		local body = st.query ~= "" and {results(p, st.query)} or section(p, sec, st)
		return ui.dialog{key = "settings", title = "Settings", modal = true, w = 1000, grow = 1, bg = "pop", role = "dialog",
			header(p, st), folders(st),
			ui.row{key = "body", grow = 1, gap = 0, align = "start",
				-- the sections down the side (a column of tabs; ↑ ↓ move along it)
				ui.focus_group{key = "rail", w = 246, h = "grow", pad = 10, dir = "column", nav = "vertical", role = "tablist", label = "Settings sections",
					bg = "bg_sidebar", table.unpack(rail)},
				ui.separator{key = "rail_line"},
				ui.scroll{key = "content", grow = 1, pad = 18, gap = 12, role = "main", label = section_name(sec), table.unpack(body)},
			},
		}
	end,
	compact = function(p, st, ctx)
		local body
		if st.query ~= "" then
			body = {results(p, st.query)}
		elseif not st.picked and not p.start then
			body = {}
			for _, s in ipairs(SECTIONS) do
				body[#body + 1] = ui.button{key = "section:" .. s.id, label = s.name, on_press = ui.intent("section", {id = s.id})}
			end
		else
			local sec = p.start or st.section
			body = section(p, sec, st)
			table.insert(body, 1, ui.text{key = "title", section_name(sec), weight = "semibold", wrap = true})
		end
		return ui.dialog{key = "settings", title = "Settings", modal = true, grow = 1, bg = "bg_elevated",
			header(p, st), folders(st),
			ui.scroll{key = "content", grow = 1, pad = 8, gap = 6, table.unpack(body)},
		}
	end,
	intents = {
		folders = function(st, a)
			st.folders = not st.folders
			if a.folder then deck.actions.dispatch(native("folder_change", {folder = a.folder})) end
		end,
		section = function(st, a)
			st.section, st.query, st.picked = a.id, "", true
			-- opened as Shortcuts: a section picked is ordinary Settings again
			if a.shortcuts then deck.actions.dispatch(deck.act("set_focus", {widget = "settings"})) end
		end,
		search = function(st, a) st.query = a.value or "" end,
		-- a machine's Open page…: its port field (again: closed)
		page = function(st, a)
			if st.page_for == a.no then st.page_for = 0 else st.page_for, st.port = a.no or 0, "" end
		end,
		port = function(st, a) st.port = a.value or "" end,
		-- Esc: the search, then the section (compact: back to the list), then Settings itself
		back = function(st)
			if st.query ~= "" then
				st.query = ""
			elseif st.picked then
				st.picked = false
				if st.section ~= "general" then st.section = "general" end
			else
				deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			end
		end,
	},
}
