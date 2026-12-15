-- Settings: the registry owns setting identities, wire values and permissions.
-- Sections organize those rows alongside the library and document editors.
-- Only top-level pages appear on the rail. Subpages share their parent's scope
-- and selection, and are searchable even when the parent isn't open.
local k = ui.kit
local PAGES = {
	{id = "appearance", name = "Appearance", group = "WORKSPACE", icon = "eye", words = "general look themes dark light setup"},
	{id = "inspector", name = "Inspector", icon = "sidebar_right", words = "panels layout width"},
	{id = "notifications", name = "Notifications", icon = "bell", words = "sound dock"},
	{id = "browser", name = "Sessions & files", icon = "folder", words = "browser apps folders configuration files project settings.json"},
	{id = "harnesses", name = "Harnesses", group = "CODING", icon = "file_shell", words = "pi claude codex antigravity copilot accounts", scope = "Global"},
	{id = "instructions", name = "Instructions", icon = "file_doc", words = "agents.md shared rules preview", scope = "Global"},
	{id = "tools", name = "Tool library", icon = "deck", words = "skills crew prompts extensions mods mcp profiles clone archive trust verify adopt", scope = "Global"},
	{id = "atlas", name = "Atlas", group = "ATLAS & AUTOMATION", icon = "file_agent", words = "memory models", scope = "Global"},
	{id = "jobs", name = "Job defaults", icon = "clock", words = "jobs automation limits"},
	{id = "machines", name = "Machines", group = "SYSTEM", icon = "file_shell", words = "remote ssh hub"},
	{id = "safety", name = "Safety", icon = "mark_permission", words = "policies guardrails dials prompts"},

	{id = "keyboard", parent = "appearance", name = "Keyboard & Menus", words = "keys shortcuts"},
	{id = "updates", parent = "appearance", name = "Updates", words = "version signature"},
	{id = "edit_ui", parent = "appearance", name = "Edit UI", words = "components override mods lua reload"},
	{id = "templates", parent = "harnesses", name = "Templates"},
	{id = "overlays", parent = "harnesses", name = "Harness overlays", words = "pins versions install commands"},
	{id = "learning", parent = "atlas", name = "Identity, models & memory", words = "retention"},
	{id = "web", parent = "machines", name = "Web & Phone", words = "browser pair push devices"},
	{id = "confirmations", parent = "safety", name = "Confirmations", words = "caller rules close tabs prompts"},
	{id = "agent_access", parent = "safety", name = "Agent Access", words = "grants delegation revoke"},
	{id = "mods", parent = "safety", name = "Mods", words = "pause resume reload"},
}
local PURPOSE = {
	appearance = "Choose a theme, text size and motion for your workspace.",
	inspector = "Choose how much space the Inspector uses beside your work.",
	notifications = "Choose which events reach the bell, the Dock and macOS.",
	browser = "Manage running sessions, local folders and browser tabs.",
	harnesses = "Manage accounts and defaults for new agent tabs.",
	atlas = "Choose the model for Atlas and when to use shared memory.",
	jobs = "Control scheduled starts and set limits for future runs.",
	machines = "Connect to remote machines or manage access to this Mac.",
	safety = "Choose when agents and mods need your approval.",
	keyboard = "Find commands and their keyboard shortcuts.",
	updates = "Review this installation and check for a newer release.",
	learning = "Set the agent’s name and how it can search past conversations.",
	web = "Pair browsers with this Mac and review their access.",
	confirmations = "Choose when commands and closing tabs require confirmation.",
	mods = "Review requested permissions and manage installed mods.",
}
local PAGE = {}
for _, page in ipairs(PAGES) do PAGE[page.id] = page end
local PLACE_BY_ID = {
	update_checks = "updates", shortcuts = "keyboard", control_token = "safety",
	dial_mods = "safety", dial_atlas_memory = "safety", dial_atlas_skills = "safety", confirm_policy = "confirmations", confirm_close = "confirmations",
	web_access = "web", web_listen = "web", web_pair = "web", web_devices = "web",
	agent_name = "learning", memory_cross_project = "learning", memory_fts_retention_days = "learning",
}
local PLACE_BY_SECTION = {
	appearance = "appearance", sessions = "browser", notifications = "notifications", agents = "harnesses",
	atlas = "atlas", jobs = "jobs", mods = "mods", machines = "machines",
}

-- The native editor stops being dirty as soon as Lua echoes its value. Keep
-- protecting visible edits until the saved value catches up or the user reverts.
local function draft(p, st, id, value)
	local saved = tostring(value or "")
	local text = st.draft[id] or saved
	if text ~= saved then p.dirty = true end
	return text
end

local function input(p, st, id, value, placeholder, submit)
	return k.field{key = "input:" .. id, label = placeholder, value = draft(p, st, id, value),
		on_submit = submit, on_change = ui.intent("input", {id = id})}
end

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
	return PLACE_BY_ID[item.id] or PLACE_BY_SECTION[item.section] or "appearance"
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

-- Settings › Machines: each machine's Connect (machine_connect: connect now, or Take back), Log in
-- (machine_login, when its ssh wants a password), Open page (machine_open_page: a port of its own
-- 127.0.0.1 in a browser tab here) and Remove (machine_remove: the core asks first). Connect is available to paired browsers.
local function machines(p, st)
	if p.machines.enabled == false then
		return ui.text{key = "off", "Machines over SSH is off. Turn it on to add or connect to a machine. Your list is kept.", wrap = true, tone = "secondary"}
	end
	local kids, allowed = {}, p.allowed
	local host_note = false
	-- digits only: tonumber would take "0x1F90", "1e3", "3000.5", "-1" and " 3000 "
	local port = (st.port or ""):match("^%d+$") and tonumber(st.port) or nil
	for _, m in ipairs(p.machines.items or {}) do
		local online = m.status == "online"
		local paging = st.page_for == m.no and allowed.machine_open_page ~= false
		if paging and st.port ~= "" then p.dirty = true end
		local action = m.action or (m.update == "button" and "Update") or (m.status == "needs_login" and "Log in…")
		local install = action == "Install…" or action == "Update" or action == "Retry" or action == "Cancel"
		local restricted = p.web or allowed.machine_rename == false or allowed.machine_remove == false or allowed.machine_open_page == false
			or install and allowed.machine_install == false or action == "Log in…" and allowed.machine_login == false
			or action == "Keep running…" and allowed.machine_linger == false
		host_note = host_note or restricted
		local key = "machine:" .. m.no
		local editing = st.edit == key and not p.web and allowed.machine_rename ~= false
		kids[#kids + 1] = N(ui.column, {key = key, gap = 8, pad = {8, 0}},
			N(ui.row, {key = "head", gap = 8, align = "center", wrap = true},
				ui.text{key = "name", m.name, weight = "medium", wrap = true},
				k.status{key = "status", label = m.label or m.status, state = online and "success" or m.status == "offline" and "offline" or "unknown"},
				(m.version or "") ~= "" and ui.text{key = "version", m.version, tone = "secondary"},
				ui.spacer{key = "gap", grow = 1},
				k.button{key = "connect", label = action == "Try again" and action or m.status == "taken" and "Take back" or (online and "Reconnect" or "Connect"), disabled = p.allowed.machine_connect == false,
					on_press = deck.act("machine_connect", {no = m.no})},
				install and k.button{key = "update", label = action, disabled = p.web or allowed.machine_install == false,
					on_press = deck.act("machine_install", {no = m.no, cancel = action == "Cancel" or nil}),
					action == "Update" and ui.tooltip{key = "tip", "Install this Mac's version there; its sessions keep running"} or false},
				action == "Log in…" and k.button{key = "login", label = action, disabled = p.web or allowed.machine_login == false,
					on_press = deck.act("machine_login", {no = m.no})},
				action == "Keep running…" and k.button{key = "linger", label = action, disabled = p.web or allowed.machine_linger == false,
					on_press = deck.act("machine_linger", {no = m.no})},
				k.button{key = "page", label = paging and "Cancel" or "Open page…", disabled = p.web or allowed.machine_open_page == false or not online,
					on_press = ui.intent("page", {no = m.no})},
				k.button{key = "rename", label = "Rename…", intent = "quiet", disabled = p.web or allowed.machine_rename == false, on_press = ui.intent("edit", {id = key})},
				k.button{key = "remove", label = "Remove…", intent = "danger", disabled = p.web or allowed.machine_remove == false, on_press = deck.act("machine_remove", {no = m.no})}),
			m.why and ui.text{key = "why", m.why, wrap = true, tone = "secondary"},
			editing and ui.column{key = "rename_row", gap = 8,
				input(p, st, key, m.name, "Machine name"),
				k.toolbar{key = "actions", label = "Rename machine", justify = "end",
					k.button{key = "cancel", label = "Cancel", on_press = ui.intent("edit")},
					k.button{key = "save", label = "Save", intent = "primary", disabled = not (st.draft[key] or ""):find("%S"),
						on_press = ui.intent("edit", {action = deck.act("machine_rename", {no = m.no, name = st.draft[key] or m.name})})}}},
			paging and ui.row{key = "page_form", gap = 8, align = "center",
				k.field{key = "port", value = st.port, label = "Port on " .. m.name, error = st.port ~= "" and (not port or port < 1 or port > 65535) and "Enter a port from 1 to 65535." or nil, on_change = ui.intent("port")},
				k.button{key = "open", label = "Open", disabled = not port or port < 1 or port > 65535,
					on_press = port and deck.act("machine_open_page", {no = m.no, port = port}) or nil},
			})
	end
	if #kids == 0 then kids[1] = k.feedback{key = "none", kind = "empty", label = "No machines yet", detail = "Add an SSH alias or host below."} end
	if host_note then kids[#kids + 1] = k.feedback{key = "machine_note", kind = "mac", label = "Manage machines", host = p.host, detail = "Changes use local SSH settings. You can still connect here."} end
	return ui.column{key = "machine-list", gap = 8, role = "group", label = "Machines", table.unpack(kids)}
end

local function web(p)
	local w = p.web_access
	local kids = {}
	if #(w.devices or {}) == 0 then kids[1] = k.feedback{key = "empty", kind = "empty", label = "No paired browsers"} end
	for _, d in ipairs(w.devices or {}) do
		kids[#kids + 1] = N(ui.row, {key = "device:" .. d.id, wrap = true, gap = 8, align = "center"},
			ui.text{key = "name", d.name ~= "" and d.name or d.id, weight = "medium", wrap = true},
			d.linked and ui.badge{key = "linked", "Connected", tone = "done"},
			k.button{key = "revoke", label = "Revoke", intent = "danger", disabled = p.web, on_press = deck.act("web_revoke", {id = d.id})})
	end
	return ui.column{key = "web-status", gap = 4, pad = 8, bg = "bg_panel", radius = "radius.md", role = "group", label = "Web access",
		N(ui.row, {key = "state", gap = 8},
			ui.badge{key = "listening", w.listening and "Listening" or "Not listening", tone = w.listening and "done" or "muted"},
			w.failed and ui.badge{key = "failed", "Could not listen", tone = "error"},
			w.pairing and ui.badge{key = "pairing", "Pairing code open", tone = "waiting"}),
		ui.text{key = "push", "Open This browser to manage push notifications on each device.", tone = "secondary", wrap = true},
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
	local u = p.updates
	local _, s = p.mods()
	local phase = u.phase or "Not checked"
	local offer = u.offered and phase ~= "downloading" and phase ~= "ready"
	return N(k.card, {key = "update-status", role = "group", label = "Updates"},
		N(ui.column, {key = "version", gap = 8},
			ui.text{key = "current", "Deckhand " .. ((u.current or "") ~= "" and u.current or "development build"), weight = "medium"},
			(u.latest or "") ~= "" and k.key_value{key = "latest", label = "Latest", value = u.latest, stacked = p.compact},
			k.key_value{key = "signed", label = "Signature", value = u.signed and "Signed release" or "No signature seen", stacked = p.compact},
			k.key_value{key = "phase", label = "Status", value = (offer and phase ~= "failed") and "Update available" or (PHASE[phase] or phase), stacked = p.compact}),
		(phase == "failed" and (u.message or "") ~= "") and ui.text{key = "message", u.message, tone = "error", wrap = true, live = "polite"},
		(u.cannot or "") ~= "" and ui.text{key = "cannot", u.cannot, tone = "secondary", wrap = true},
		N(k.toolbar, {key = "update_actions", label = "Update actions"},
			k.button{key = "check", label = phase == "checking" and "Checking…" or "Check for updates", disabled = phase == "checking" or phase == "downloading",
				on_press = deck.act("update_check", {})},
			offer and k.button{key = "download", label = "Download update", on_press = deck.act("update_download", {})},
			offer and k.button{key = "later", label = "Later", on_press = deck.act("update_later", {})},
			offer and k.button{key = "skip", label = "Skip this version", on_press = deck.act("update_skip", {})},
			(phase == "ready" and u.can_install) and k.button{key = "install", label = "Restart to update", on_press = deck.act("update_install", {})}),
		s.mods_paused and ui.badge{key = "paused", "Paused by you", tone = "waiting"})
end

-- Keyboard & Menus: the menu bar on the Mac; command-backed shortcuts on web.
local function shortcuts(p)
	local out = {}
	for i, m in ipairs(p.menus) do
		if #(m.items or {}) > 0 then
			local rows = {}
			for j, it in ipairs(m.items) do
				rows[#rows + 1] = ui.row{key = "key:" .. j, gap = 8,
					ui.text{key = "title", it.title, grow = 1, wrap = true},
					ui.badge{key = "keys", it.keys, tone = "secondary"}}
			end
			out[#out + 1] = k.card{key = "menu:" .. i, role = "group", label = m.title,
				not p.web and k.section{key = "title", label = m.title} or false, table.unpack(rows)}
		end
	end
	return out
end

local function local_only(p)
	return ui.text{key = "here", p.web and "Edit at your Mac · " .. p.host or "Only you, at this Mac", tone = "secondary", wrap = true}
end

local function save_field(p, st, id, label, value, cmd, arg, args)
	local text = draft(p, st, id, value)
	local invalid = id == "pi_path" and text ~= "" and not text:match("^/")
	args = args or {}
	args[arg] = text
	return ui.column{key = "control:" .. id, gap = 4,
		ui.row{key = "editor", gap = 8, align = "center",
			ui.field{key = "input:" .. id, label = label, value = text, min_h = 32, w = "grow", bg = "bg_field", border = invalid and "error" or "line_strong", on_change = ui.intent("input", {id = id})},
			k.button{key = "save:" .. id, label = "Save", disabled = invalid or text == (value or ""), on_press = deck.act(cmd, args)}},
		invalid and ui.text{key = "error", "Enter an absolute path or leave blank to use the default.", tone = "error", wrap = true} or false}
end

local function title(value)
	return (tostring(value):gsub("^%l", string.upper):gsub("_", " "))
end

local MOD_STATES = {
	loaded = {"Active", "done"}, pending_approval = {"Pending approval", "waiting"}, disabled = {"Disabled", "muted"},
	disabled_blame = {"Quarantined", "error"}, out_of_band = {"Changed outside Deckhand", "error"}, error = {"Error", "error"},
}
local function mods(p, st)
	local check = p.check
	local can_check, can_restart = p.allowed.mod_check, p.allowed.restart_without_mods
	local list, safety = p.mods()
	local paused, rows = safety.mods_paused, {}
	for _, m in ipairs(list.items or {}) do
		local held = m.status == "disabled" or m.status == "disabled_blame"
		local status = MOD_STATES[m.status] or {title(m.status), "muted"}
		rows[#rows + 1] = N(k.card, {key = "mod:" .. m.id},
			k.list_row{key = "head",
				content = ui.text{key = "name", (m.name or "") ~= "" and m.name or m.id, weight = "semibold", wrap = true, w = "grow"},
				trailing = ui.row{key = "badges", gap = 8,
					(m.version or "") ~= "" and ui.badge{key = "version", "v" .. m.version, tone = "secondary"} or false,
					ui.badge{key = "status", status[1], tone = status[2]}}},
			#(m.pending_caps or {}) > 0 and ui.text{key = "caps", "Requests: " .. table.concat(m.pending_caps, ", "), tone = "waiting", wrap = true},
			(m.last_error or "") ~= "" and ui.text{key = "error", m.last_error, tone = "error", wrap = true},
			N(ui.row, {key = "actions", gap = 8, wrap = true},
				(m.status == "pending_approval" or held) and k.button{key = "approve", label = held and "Enable" or "Approve", disabled = p.web, bg = "sel",
					on_press = deck.act("mod_approve", {id = m.id, hash = m.hash})},
				m.status ~= "disabled" and k.button{key = "disable", label = "Disable", on_press = deck.act("mod_disable", {id = m.id})},
				k.button{key = "revert", label = "Revert", on_press = deck.act("mod_revert", {id = m.id})},
				k.button{key = "reload", label = "Reload", disabled = p.web, on_press = deck.act("mod_reload", {id = m.id})}))
	end
	return N(ui.column, {key = "mods", gap = 12, role = "group", label = "Mods"},
		ui.row{key = "head", gap = 8, align = "center", wrap = true,
			ui.text{key = "title", "Installed mods", weight = "semibold", w = "grow"},
			k.button{key = "pause_mods", label = paused and "Resume mods" or "Pause mods", disabled = p.web and paused,
				on_press = deck.act("set_mods_paused", {paused = not paused})},
			k.button{key = "reload_all", label = "Reload all mods", disabled = p.web, on_press = deck.act("mod_reload", {})}},
		ui.row{key = "maintenance", gap = 8, wrap = true,
			k.button{key = "mod-check", label = "Check mods", disabled = not can_check, on_press = can_check and deck.act("mod_check", {}) or nil},
			k.button{key = "restart-mods", label = st.restart and "Cancel" or "Restart without mods…", disabled = not can_restart, on_press = can_restart and ui.intent("restart") or nil}},
		(not can_check or not can_restart) and local_only(p),
		can_restart and st.restart and ui.row{key = "restart", gap = 8, wrap = true,
			ui.text{key = "warning", "Stop all mod hosts now? Mods stay paused until you resume them.", w = "grow", wrap = true},
			k.button{key = "confirm-restart", label = "Restart without mods", on_press = ui.intent("restart", {confirm = true})}},
		check and ui.text{key = "check-result", check.ok and ((check.data.checked or 0) .. " checked · " .. #(check.data.out_of_band or {}) .. " changed outside Deckhand") or check.error, tone = "secondary", wrap = true},
		(list.error or "") ~= "" and ui.text{key = "error", list.error, tone = "error", wrap = true},
		#rows == 0 and (list.error or "") == "" and k.feedback{key = "empty", kind = "empty", label = "No mods installed"}, table.unpack(rows))
end

local function segments(id, values, current, action, disabled)
	local kids = {}
	for _, v in ipairs(values or {}) do
		local label = type(v) == "number" and (v == 0 and "Unlimited" or v .. " days") or title(v)
		kids[#kids + 1] = k.button{key = id .. ":" .. v, label = label, pad = {0, 8}, disabled = disabled,
			selected = current == v, intent = "quiet", on_press = action(v)}
	end
	return ui.row{key = "choices:" .. id, gap = 4, wrap = true, table.unpack(kids)}
end

local function rules(p, close)
	local rows = {}
	local key = close and "close_confirm" or "confirm_policy"
	for _, item in ipairs(p.settings[key] or {}) do
		local id = close and item.tab_kind or item.caller .. ":" .. item.class
		rows[#rows + 1] = ui.row{key = id, gap = 8, wrap = true, align = "center",
			ui.text{key = "label", close and title(id) or title(item.caller) .. " · " .. title(item.class), w = "grow", wrap = true},
			segments(id, p.choices[key], item.rule or item.mode, function(v)
				if close then return deck.act("set_close_confirm", {tab_kind = item.tab_kind, rule = v}) end
				return deck.act("set_confirm_policy", {caller = item.caller, class = item.class, mode = v})
			end, p.web and not close),
		}
	end
	if #rows == 0 then return k.feedback{key = key, kind = "unavailable", label = "No confirmation rules reported"} end
	return ui.column{key = key, gap = 8, table.unpack(rows)}
end

local function notifications(p)
	if #(p.settings.notifications or {}) == 0 then return k.feedback{key = "grid", kind = "unavailable", label = "No notification events reported"} end
	local rows = {not p.compact and ui.row{key = "head", gap = 4,
		ui.text{key = "kind", "Activity", w = "grow"}, ui.text{key = "bell", "Bell", w = 48},
		ui.text{key = "os", "OS", w = "30%", justify = "center"}, ui.text{key = "sound", "Sound", w = "24%", justify = "center"}} or false}
	for _, row in ipairs(p.settings.notifications or {}) do
		local function cycle(key, arg, width)
			local options = p.choices[key] or {}
			local next_value = options[1]
			for i, v in ipairs(options) do if v == row[key] then next_value = options[i + 1] or options[1] end end
			return k.button{key = key .. ":" .. row.kind, label = (p.compact and (key == "os" and "macOS: " or "Sound: ") or "") .. title(row[key]),
				w = width, icon = "chevron_down", disabled = p.web or not next_value,
				on_press = deck.act("set_notifications", {[arg] = {[row.kind] = next_value}})}
		end
		local label = ui.text{key = "kind", title(row.kind), w = "grow", wrap = true}
		local bell = ui.toggle{key = "bell:" .. row.kind, label = title(row.kind) .. " bell", clip = true, w = 48, disabled = p.web,
			on = row.bell, on_toggle = deck.act("set_notifications", {[row.kind] = not row.bell})}
		if p.compact then
			rows[#rows + 1] = ui.column{key = row.kind, gap = 4,
				ui.row{key = "activity", align = "center", label, bell},
				k.toolbar{key = "choices", label = title(row.kind), cycle("os", "macos"), cycle("sound", "sound")}}
		else
			rows[#rows + 1] = ui.row{key = row.kind, gap = 4, align = "center", label, bell, cycle("os", "macos", "30%"), cycle("sound", "sound", "24%")}
		end
	end
	return ui.column{key = "grid", gap = 8, table.unpack(rows)}
end

-- Claude and Codex share commands; Antigravity takes a stable profile name, never a harness.
local function account_args(harness, account, label)
	return {harness = harness ~= "agy" and harness or nil, account = account, label = label}
end

-- The command may return before the label changes (or reset to the same name).
-- A result belongs to this form only if it follows this submission.
local function account_form(st, reply)
	local form = st.account
	if not form then return {} end
	if not form.command then return form end
	if (reply.seq or 0) <= form.seq then return form, nil, true end
	if reply.command == form.command and not reply.ok then return form, reply.error end
	return {}
end

local function accounts(p, st, harness, name)
	local rows, agy = {}, harness == "agy"
	local add_cmd = agy and "add_antigravity_account" or "add_claude_account"
	local default_cmd = agy and "set_antigravity_account_default" or "set_claude_account_default"
	local add = not p.web and p.allowed[add_cmd] ~= false
	local default = not p.web and p.allowed[default_cmd] ~= false
	local list = p.settings[harness .. "_accounts"] or {}
	local form, err, busy = account_form(st, p.reply)
	local cancel = ui.intent("account")
	local function submit(cmd, args)
		return ui.intent("save_account", {command = cmd, args = args, seq = p.reply.seq or 0})
	end
	local function actions(key, label, save)
		return k.toolbar{key = key, label = label, justify = "end",
			k.button{key = "cancel", label = "Cancel", intent = "quiet", on_press = cancel}, save}
	end
	local adding = form.id == harness
	local actions_below = p.compact and not add
	local scan = (agy or harness == "claude" and #list > 1) and k.button{key = "scan:" .. harness, label = "Scan again", intent = "quiet", on_press = deck.act("rescan")} or false
	local add_controls = k.toolbar{key = "add-actions", label = "Add accounts",
		k.button{key = "pick:" .. harness, label = "Add folder…", icon = "folder_open", disabled = not add, on_press = add and native(harness .. "_account_add") or nil},
		k.button{key = "manual:" .. harness, label = "Add account…", disabled = not add, on_press = ui.intent("account", {id = harness, mode = "add"})},
		agy and k.button{key = "profile", label = "Create profile…", disabled = not add, on_press = ui.intent("account", {id = harness, mode = "profile"})} or false}
	rows[1] = k.toolbar{key = "new", label = "Accounts", w = "grow",
		ui.text{key = "title", name .. " accounts", wrap = true, weight = "semibold", w = "grow", min_w = 120},
		scan, not actions_below and add_controls or false}
	if not add or not default or p.allowed.reveal_in_finder == false then
		rows[#rows + 1] = k.feedback{key = "here", kind = "mac", host = p.host, label = "Add folders, reveal accounts or set defaults", detail = not p.compact and "These actions use local folders and sign-in settings." or nil}
	end
	if adding and add then
		local profile = form.mode == "profile"
		local value = profile and (form.profile or "") or form.dir or ""
		if value ~= "" or (form.label or "") ~= "" then p.dirty = true end
		local args = account_args(harness, nil, form.label)
		if profile then args.name = value else args.dir = value end
		local save = submit(add_cmd, args)
		rows[#rows + 1] = ui.column{key = "add-form", gap = 8,
			k.field{key = "input:" .. (profile and "agy_profile" or harness .. "_dir"), label = profile and "New profile ID" or "Account folder", value = value,
				help = profile and "Use lowercase letters, digits and hyphens." or "Enter an absolute path. Adding a folder does not sign you in.", error = err,
				on_change = ui.intent("account_input", {field = profile and "profile" or "dir"})},
			not profile and k.field{key = "input:" .. harness .. "_label", label = "Optional name", value = form.label or "", on_change = ui.intent("account_input", {field = "label"})} or false,
			actions(profile and "new:agy" or "add:" .. harness, "New account", k.button{key = profile and "create" or "add", label = busy and "Adding…" or profile and "Create profile" or "Add account",
				intent = "primary", loading = busy, disabled = not value:find("%S"), on_press = save})}
	end
	if #list == 0 then rows[#rows + 1] = k.feedback{key = "empty", kind = "empty", label = p.web and "No accounts visible here" or "No accounts found"} end
	for _, a in ipairs(list) do
		local reveal = not p.web and not a.missing and p.allowed.reveal_in_finder ~= false
		local id = harness .. ":" .. a.id
		local mode = form.id == id and form.mode
		local details = {}
		if (a.method or "") ~= "" then details[1] = a.method end
		if a.models then details[#details + 1] = a.models .. (a.models == 1 and " model" or " models") end
		if a.missing then details[#details + 1] = "Folder missing" end
		local menu = ui.intent("account", {id = id, mode = "menu"})
		local extra
		if mode == "menu" then
			extra = k.menu{key = "menu", label = "Actions for " .. a.name, on_toggle = cancel,
				k.menu_item{key = "rename:" .. id, label = "Rename", on_press = ui.intent("account", {id = id, mode = "rename", label = a.name})},
				k.menu_item{key = "default:" .. (harness == "claude" and a.id or id), label = "Make default", disabled = a.is_default or not default,
					on_press = ui.intent("account", {action = deck.act(default_cmd, account_args(harness, a.id))})},
				k.menu_item{key = "reveal:" .. id, label = "Reveal in Finder", disabled = not reveal,
					on_press = reveal and ui.intent("account", {action = native("account_reveal", {harness = harness, account = a.id})}) or nil},
				a.can_remove and k.menu_item{key = "remove:" .. id, label = "Remove…", intent = "danger", on_press = ui.intent("account", {id = id, mode = "remove"})} or false}
		elseif mode == "rename" then
			if form.label ~= a.name then p.dirty = true end
			local save = submit(agy and "rename_antigravity_account" or "rename_claude_account", account_args(harness, a.id, form.label))
			extra = ui.column{key = "rename", gap = 8,
				k.field{key = "input:account:" .. id, label = "Account name", value = form.label, error = err, help = "Leave blank to use the folder name.",
					on_change = ui.intent("account_input", {field = "label"}), on_submit = not busy and save or nil},
				actions("actions", "Rename " .. a.name, k.button{key = "save:" .. id, label = busy and "Saving…" or "Save", loading = busy, intent = "primary", on_press = save})}
		elseif mode == "remove" and a.can_remove then
			extra = ui.column{key = "confirm", gap = 8,
				ui.text{key = "prompt", "Remove “" .. a.name .. "” from Deckhand? The folder stays in place.", wrap = true},
				actions("actions", "Remove account", k.button{key = "confirm:" .. id, label = "Remove", intent = "danger",
					on_press = ui.intent("account", {action = deck.act(agy and "remove_antigravity_account" or "remove_claude_account", account_args(harness, a.id))})})}
		end
		rows[#rows + 1] = ui.separator{key = "line:" .. id}
		rows[#rows + 1] = ui.column{key = "account:" .. id, gap = 8,
			ui.row{key = "head", gap = 8, align = "center", on_context = menu,
				ui.column{key = "title", gap = 4, w = "grow",
					ui.text{key = "name", a.name, weight = "medium", wrap = true},
					#details > 0 and ui.text{key = "detail", table.concat(details, " · "), tone = "secondary", wrap = true} or false},
				a.is_default and k.status{key = "badge:" .. id, state = "success", label = "Default"} or false,
				k.icon_button{key = "more:" .. id, label = "More actions for " .. a.name, icon = "more", on_press = menu}}, extra or false}
	end
	if actions_below then rows[#rows + 1] = add_controls end
	return ui.column{key = "accounts", gap = 8, table.unpack(rows)}
end

local function integrations(p, harness, mcp)
	local rows = {}
	for i, x in ipairs((mcp and p.settings.mcp_servers or p.settings.plugins) or {}) do
		if x.harness == harness then
			local state = mcp and (x.transport or "") or (x.enabled and "Enabled" or "Disabled")
			rows[#rows + 1] = ui.row{key = "item:" .. i, gap = 8, wrap = true,
				ui.text{key = "name", x.name, weight = "medium"}, ui.text{key = "account", x.account or "", tone = "secondary"},
				state ~= "" and ui.badge{key = "state", state, tone = "secondary"} or false}
		end
	end
	if #rows == 0 then return k.feedback{key = "none", kind = "empty", label = mcp and "No MCP servers configured" or "No plugins configured"} end
	return ui.column{key = "integrations", gap = 8, table.unpack(rows)}
end

local function model(p, st, r)
	local command = "set_agent_model"
	local current = r.value or ""
	local empty = "Default"
	local open = st.model == r.id
	local rows = {}
	if open then
		local function option(key, id)
			return k.menu_item{key = key, label = id == "" and empty or id, selected = current == id,
				on_press = ui.intent("model", {command = command, model = id})}
		end
		rows[1] = option("default", "")
		for i, m in ipairs(p.choices.models or {}) do rows[#rows + 1] = option("model:" .. i, m.id) end
	end
	local picker = k.button{key = "control:" .. r.id, label = (current ~= "" and current or empty), icon = "chevron_down",
		on_press = ui.intent("model", {id = r.id})}
	return ui.column{key = "model", gap = 4, picker,
		open and ui.scroll{key = "choices", max_h = 180, k.menu{key = "models", label = "Models", table.unpack(rows)}} or false}
end

local function pairing(p)
	if p.web then return local_only(p) end
	local reply = p.result
	local data = reply.command == "web_pair" and reply.ok and reply.data or {}
	local remaining = p.now and data["until"] and data["until"] - p.now or data.expires_in or 0
	local expiry = data["until"] and string.format(" · %02d:%02d UTC", data["until"] // 3600 % 24, data["until"] // 60 % 60) or ""
	return ui.column{key = "pairing", gap = 8,
		k.button{key = "control:web_pair", label = "Pair a browser", bg = "sel", fg = "accent",
			disabled = not p.web_access.listening, on_press = deck.act("web_pair", {})},
		data.code and remaining > 0 and ui.column{key = "code", bg = "sel", radius = "radius.md", pad = 12, gap = 8,
			ui.text{key = "title", "ONE-TIME PAIRING CODE", tone = "secondary"},
			ui.text{key = "pair-code", tostring(data.code), weight = "bold", fg = "accent"},
			ui.text{key = "address", data.address or "", wrap = true},
			ui.text{key = "expiry", (p.now and "Expires in " or "Valid for ") .. remaining .. " seconds" .. expiry, tone = "secondary"}} or false,
		reply.command == "web_pair" and not reply.ok and ui.text{key = "error", reply.error or "Pairing failed", tone = "error", wrap = true} or false}
end

local LIMITS = {{"max_cost", "Per run ($)"}, {"timeout", "Timeout (seconds)"}, {"max_turns", "Turns"}, {"day", "Daily ($)"},
	{"week", "Weekly ($)"}, {"month", "Monthly ($)"}, {"concurrency", "Concurrent runs"}, {"loop_calls", "Loop calls"},
	{"stall", "Stall (seconds)"}, {"fail_pause", "Pause after failures"}}
local function limits(p, st)
	local rows, changes, invalid = {}, {}, false
	for _, spec in ipairs(LIMITS) do
		local id, label = spec[1], spec[2]
		local saved = (p.settings.job_limits or {})[id]
		local value = draft(p, st, id, saved)
		local number = tonumber(value)
		local money = id == "max_cost" or id == "day" or id == "week" or id == "month"
		local err
		if st.draft[id] and number ~= saved then
			local minimum = id == "loop_calls" and 2 or (id == "stall" or id == "fail_pause") and 1 or 0
			if not number or number < minimum or number == math.huge or not money and number % 1 ~= 0 then
				err = (money and "Enter an amount of " or "Enter a whole number of ") .. minimum .. " or more."
			elseif not money and number > ((id == "timeout" or id == "stall") and 1099511627776 or 1073741824) then err = "This limit is too high."
			else changes[id] = number end
			invalid = invalid or err ~= nil
		end
		rows[#rows + 1] = ui.column{key = id, gap = 4,
			ui.row{key = "row", gap = 8, align = "center",
				ui.text{key = "label", label, w = "grow", wrap = true},
				ui.field{key = "input:" .. id, label = label, value = value, w = "40%", min_h = 32, bg = "bg_field", border = err and "error" or "line_strong", on_change = ui.intent("input", {id = id})}},
			err and ui.text{key = "error", err, role = "alert", tone = "error", wrap = true} or false}
	end
	rows[#rows + 1] = k.toolbar{key = "actions", label = "Limits", justify = "end",
		k.button{key = "cancel", label = "Cancel", intent = "quiet", on_press = ui.intent("limits")},
		k.button{key = "save-limits", label = "Save limits", intent = "primary", disabled = invalid or not next(changes), on_press = ui.intent("limits", {changes = changes})}}
	return ui.column{key = "limits", gap = 8, table.unpack(rows)}
end

local ACTION_LABELS = {control_token = "Copy", main_folder = "Choose folder…", chats_dir = "Choose folder…", rescan = "Rescan",
	refresh_shell_env = "Refresh", reload_all_pi = "Reload", restart_all_claude = "Restart", jobs = "Show jobs"}

local WEB_ACTIONS = {rescan = "rescan", refresh_shell_env = "refresh_shell_env", reload_all_pi = "pi_reload_all",
	restart_all_claude = "claude_restart_changed", jobs = "set_left_tab"}

local function setting_label(r)
	if r.id == "jobs_paused" then return "Pause all schedules" end
	if r.id == "appearance" then return "Color mode" end
	return (r.label:gsub("…$", ""))
end

local function control(p, st, r)
	local id, cmd = r.id, r.command
	local locked = p.web and r.this_mac_only
	if cmd == "set_remote_machines" or cmd == "set_machines_reachable" then locked = p.web or p.allowed[cmd] == false end
	if cmd == "set_atlas_learns" or cmd == "set_prompt_recall" or cmd == "set_memory_cross_project" then
		locked = not p.allowed[cmd] or (id == "prompt_recall_enabled" and not p.memory)
	end
	local key = "control:" .. id
	local harness = id:match("^(%w+)_")
	if r.kind == "switch" then
		local on, two = r.value == true, SWITCH_COMMANDS[cmd]
		local act = two and deck.act(on and two.off or two.on, {}) or deck.act(cmd, SWITCH_ARGS[cmd] and SWITCH_ARGS[cmd](r, not on) or {on = not on})
		return ui.toggle{key = key, label = setting_label(r), clip = true, w = 44, on = on, disabled = locked, on_toggle = act}
	elseif r.kind == "choice" then
		local kids = {}
		for i, c in ipairs(r.choices or {}) do
			local value = c.action:match("^[^_]+_(.+)$")
			kids[#kids + 1] = k.button{key = id == "look" and "look:" .. value or "choice:" .. i, label = c.name, pad = {4, 8}, selected = r.value == value,
				intent = "quiet", disabled = locked, on_press = deck.act(cmd, {[CHOICE_ARG[cmd]] = value})}
		end
		return ui.row{key = key, gap = 4, wrap = true, table.unpack(kids)}
	elseif r.kind == "stepper" then
		local v = tonumber(r.value) or 0
		return ui.row{key = key, gap = 8, align = "center",
			k.button{key = "less", label = "−", disabled = locked or v == 0, on_press = deck.act(cmd, {pt = v <= TERM_MIN and 0 or math.min(v - 1, TERM_MAX)})},
			ui.text{key = "value", v == 0 and "Default" or (v .. " pt")},
			k.button{key = "more", label = "+", disabled = locked or v >= TERM_MAX, on_press = deck.act(cmd, {pt = v < TERM_MIN and TERM_MIN or math.min(v + 1, TERM_MAX)})}}
	elseif cmd == "set_harness_flags" then
		if p.web or not p.flags then return local_only(p) end
		return save_field(p, st, id, "Default flags", p.flags[harness], cmd, "flags", {harness = harness})
	elseif cmd == "set_safety_dial" then
		local current = p.safety[id] or r.value
		local choices = segments(id, p.choices.safety or {"strict", "balanced", "free"}, current,
			function(v) return deck.act(cmd, {area = id:sub(6), level = v}) end, p.web)
		if not p.web and current then return choices end
		return ui.column{key = key, gap = 4, ui.text{key = "current", "Current: " .. (current and title(current) or "Not reported")}, choices}
	elseif id == "confirm_policy" or id == "confirm_close" then
		if p.web and id == "confirm_policy" then return local_only(p) end
		return rules(p, id == "confirm_close")
	elseif id == "notify_grid" then return notifications(p)
	elseif id == "agent_name" then return save_field(p, st, id, "Atlas", p.settings.agent_name, cmd, "name")
	elseif id == "atlas_model" then return model(p, st, r)
	elseif id == "memory_fts_retention_days" then
		return segments(id, p.choices.memory_fts_retention, p.settings.memory_fts_retention, function(v) return deck.act(cmd, {days = v}) end, p.web)
	elseif id == "job_limits" then
		if st.limits then return limits(p, st) end
		return k.button{key = key, label = "Edit limits…", on_press = ui.intent("limits", {open = true})}
	elseif id == "pi_path" or id == "web_listen" then
		if p.web then return local_only(p) end
		return save_field(p, st, id, r.label, p.settings[id], cmd, id == "pi_path" and "path" or "address")
	elseif id == "web_pair" then return pairing(p)
	elseif id == "web_devices" then return web(p)
	elseif id == "machine_add" then
		if p.machines.enabled == false then return nil end
		if p.web or p.allowed.machine_add == false then return ui.text{key = "here", "Add at your Mac · " .. p.host, tone = "secondary", wrap = true} end
		if st.highlight ~= id and not st.adding then return k.button{key = "add-machine", label = "Add machine…", on_press = ui.intent("adding")} end
		local submit = ui.intent("add_machine", {back = p.target == "machine_add"})
		return ui.column{key = "machine-form", gap = 8, input(p, st, "machine_name", "", "Machine name"),
			input(p, st, "target", "", "user@host or SSH alias", submit),
			st.machine_error and ui.text{key = "machine_error", st.machine_error, role = "alert", tone = "error", wrap = true} or false,
			k.toolbar{key = "actions", label = "Add machine", justify = "end",
				st.highlight ~= id and k.button{key = "cancel", label = "Cancel", on_press = ui.intent("adding")} or false,
				k.button{key = key, label = "Add machine", intent = "primary", disabled = not (st.draft.target or ""):find("%S"), on_press = submit}}}
	elseif id == "machines" then return machines(p, st)
	elseif id:match("_accounts$") then return accounts(p, st, harness, r.card or title(harness))
	elseif id:match("_plugins$") then return integrations(p, harness, false)
	elseif id == "claude_mcp" then return integrations(p, harness, true)
	elseif r.kind == "status" then
		for _, h in ipairs(p.settings.harnesses or {}) do if h.id == harness then
			local item, extras
			for _, a in ipairs(p.agents) do
				if a.id == harness then item = a elseif a.harness == harness then extras = true end
			end
			local installed, version, update = h.installed, h.version, h.update_available
			if item then
				installed, version = item.state ~= "missing", item.version
				update = item.state == "too_old" or (installed and item.offer ~= nil)
			end
			local state = installed and ((version or "") ~= "" and version or "Installed") or "Not installed"
			if item and item.state == "unchecked" then state = "Not checked" end
			return N(ui.row, {key = key, gap = 8, wrap = true, align = "center"},
				ui.badge{key = "state", state, tone = installed and not update and (not item or item.state == "ok") and "done" or "waiting"},
				h.signed_out and ui.badge{key = "auth", "Signed out", tone = "error"},
				(h.plan or "") ~= "" and ui.badge{key = "plan", h.plan, tone = "secondary"},
				update and ui.badge{key = "available", "Update available", tone = "waiting"},
				extras and k.button{key = "checks:" .. harness, label = "Checks", icon = st.checks == harness and "chevron_down" or "chevron_right",
					on_press = ui.intent("checks", {id = harness})},
				p.web and (not installed or update) and k.button{key = "host-install", disabled = true, label = "Install at your Mac · " .. p.host},
				h.id == "agy" and item and item.offer and k.button{key = "install", label = installed and "Update" or "Install",
					on_press = deck.act("install_agy", {})})
		end end
	elseif id == "setup" then return k.button{key = key, label = "Set up…", bg = "sel", on_press = p.web and ui.intent("setup_preview") or native("setup")}
	elseif id == "shortcuts" and #p.menus > 0 then return k.button{key = key, label = st.hide_keys and "Show shortcuts" or "Hide shortcuts", on_press = ui.intent("keys")}
	elseif id == "main_folder" and not p.web then
		local main = p.folders[1]
		return N(ui.row, {key = "actions", gap = 8, wrap = true},
			main and main.reveal and k.button{key = "reveal:main", label = "Reveal", on_press = deck.act("reveal_in_finder", {path = main.path})},
			k.button{key = key, label = (r.value or "") == "" and "Set up…" or "Change…",
				on_press = native((r.value or "") == "" and "setup" or r.action)})
	elseif id == "subfolders" then return k.button{key = "open_subfolders", label = st.folders and "Hide" or "Show folders",
		disabled = p.web or #p.folders == 0, on_press = ui.intent("folders")}
	elseif ACTION_LABELS[id] and (r.action or "") ~= "" then
		local act = native(r.action, {setting = id})
		if p.web and WEB_ACTIONS[id] then
			act = id == "jobs" and ui.intent("show_jobs") or deck.act(WEB_ACTIONS[id], id == "restart_all_claude" and {all = true} or nil)
		end
		return k.button{key = key, label = ACTION_LABELS[id], disabled = p.web and not WEB_ACTIONS[id], on_press = act,
			id == "reload_all_pi" and ui.tooltip{key = "tip", "Reload every idle pi tab now (/reload); busy ones once idle"} or
			id == "restart_all_claude" and ui.tooltip{key = "tip", "Restart every idle Claude tab now (each resumes its conversation; background work stops); busy ones once idle"} or false}
	end
end

local function scope(p, sid)
	if p.project ~= "" then
		if sid == "instructions" then return "Global + " .. p.project end
	end
	return PAGE[PAGE[sid].parent or sid].scope or "This Mac"
end

local function row(p, st, r, search)
	local sid = place(r)
	local inline = r.kind == "switch" or r.kind == "stepper" or r.kind == "status" or ACTION_LABELS[r.id] or r.id == "setup" or r.id == "subfolders" or r.id == "atlas_model"
	if p.compact and r.kind ~= "switch" then inline = false end
	local highlighted = st.highlight == r.id and not r.id:match("_accounts$")
	local jump = search and ui.intent("section", {id = sid, highlight = r.id, direct = p.start ~= nil, inventory = p.inventory}) or nil
	local head = N(ui.column, {key = "head", gap = 4, w = (inline or search) and "grow" or nil, on_press = jump},
		N(ui.row, {key = "title", gap = 8, wrap = true},
			ui.text{key = "label", setting_label(r), wrap = true},
			(r.badge or "") ~= "" and ui.badge{key = "applies", r.badge, tone = "secondary"},
			(r.this_mac_only or p.web and (ACTION_LABELS[r.id] or r.id == "setup" or r.id == "subfolders")) and not WEB_ACTIONS[r.id] and (search or p.web) and local_only(p)),
		r.id == "prompt_recall_enabled" and not p.memory and ui.text{key = "recall-hint", "Turn on Agent memory to use prompt recall.", tone = "waiting", wrap = true},
		search and ui.text{key = "where", PAGE[sid].name .. " · " .. scope(p, sid), fg = "accent"},
		(r.hint or "") ~= "" and ui.text{key = "hint", r.hint, tone = "secondary", wrap = true},
		not search and ACTION_LABELS[r.id] and type(r.value) == "string" and r.value ~= "" and ui.text{key = "value", r.value, tone = "secondary", wrap = true})
	local c = (not search or r.kind == "switch") and control(p, st, r)
	if not search and (r.id:match("_accounts$") or r.id == "shortcuts" and #p.menus > 0) then head = nil end
	return N((inline or search) and ui.row or ui.column, {key = "setting:" .. r.id, gap = 8, pad = {12, 0}, min_h = 48,
		align = (inline or search) and "center" or nil, bg = highlighted and "sel" or nil, radius = "radius.md", role = "listitem", label = r.label},
		head, c, search and k.icon_button{key = "jump:" .. r.id, label = "Open " .. setting_label(r), icon = "chevron_right", on_press = jump})
end

local function subfolder(p, f)
	local previous = f.id == "previous"
	local name = previous and "Old main folder" or title(f.id)
	local detail = previous and "Nothing moved" or (f.custom and "Custom" or "Default")
	return N(p.compact and ui.column or ui.row, {key = "path:" .. f.id, gap = 8, pad = {12, 0}, align = not p.compact and "center" or nil},
		ui.column{key = "head", gap = 4, w = "grow", clip = true,
			ui.row{key = "title", gap = 8, ui.text{key = "name", name, weight = "semibold"}, ui.badge{key = "status", detail, tone = "secondary"}},
			ui.text{key = "path", f.path ~= "" and f.path or "No main folder", tone = "secondary", elide = "middle"}},
		N(ui.row, {key = "actions", gap = 8, wrap = true},
			f.reveal and k.button{key = "reveal:" .. f.id, label = "Reveal", on_press = deck.act("reveal_in_finder", {path = f.path})},
			f.custom and k.button{key = "reset:" .. f.id, label = "Reset", on_press = deck.act("set_folder", {kind = f.id, path = ""})},
			not previous and k.button{key = "folder:" .. f.id, label = "Change…",
				on_press = ui.intent("folders", {folder = f.id})}))
end

-- A page of metadata from an explicit local request. Typing only filters the
-- current page; Search files asks the native Settings index for deeper matches.
local function config_files(p, query)
	if p.web then return nil, 0 end
	local reply, searching = p.config, query ~= ""
	local data = reply.ok and reply.data or {}
	if data.session ~= p.session or (not searching and data.query ~= "") then data = {} end
	local exact = data.query == query
	local folder = exact and data.folder ~= "" and data.folder or nil
	local page = data.page or 0
	local function request(n)
		return native("settings_files", {query = query, page = n, op = folder and "folder" or nil, path = folder, session = data.session})
	end
	local kids = {N(ui.row, {key = "header", align = "center", gap = 8, wrap = true},
		ui.text{key = "title", "Configuration files", weight = "semibold", w = "grow"},
		folder and k.button{key = "all", label = "‹ Back", fg = "accent", on_press = native("settings_files", {query = query})},
		k.button{key = searching and "config-search" or "config-list",
			label = exact and "Refresh" or searching and "Search files" or "Browse files", on_press = request(0)})}
	if reply.ok == false then
		kids[#kids + 1] = ui.text{key = "error", reply.error, tone = "error", wrap = true, live = "polite"}
	elseif data.needs_session then
		kids[#kids + 1] = ui.text{key = "hint", "Open a session on this Mac to edit configuration files.", tone = "secondary", wrap = true}
	elseif not searching or folder then
		kids[#kids + 1] = ui.text{key = "hint", folder or "Open a project or harness file in this session’s editor. Missing files are created only when you choose Create.", tone = "secondary", wrap = true}
	end
	local groups, count, words = {}, 0, split(query)
	for i, file in ipairs(data.items or {}) do
		if exact or matches(words, file.group, file.label, file.path, file.detail or "") then
			local group = groups[file.group]
			if not group then
				group = {key = "group:" .. i, gap = 0, pad = {0, 12}, bg = "bg_panel", border = "border", radius = "radius.md", role = "group", label = file.group}
				groups[file.group] = group
				kids[#kids + 1] = ui.text{key = "heading:" .. i, file.group:upper(), tone = "secondary", weight = "medium", pad = {12, 0, 2, 0}}
				kids[#kids + 1] = group
			else group[#group + 1] = ui.separator{key = "line:" .. i} end
			local browse, create = file.op == "folder", file.op == "create"
			group[#group + 1] = ui.row{key = "file:" .. i, gap = 8, pad = {12, 0}, min_h = 64, align = "center",
				ui.icon{key = "icon", name = browse and "folder" or "file_doc", fg = "accent"},
				N(ui.column, {key = "head", gap = 4, w = "grow"},
					ui.text{key = "name", file.label, weight = "semibold", wrap = true},
					ui.text{key = "path", file.display_path or file.path, tone = "secondary", wrap = true},
					(file.detail or "") ~= "" and ui.text{key = "detail", file.detail, tone = "secondary", wrap = true}),
				k.button{key = "config-" .. file.op, label = browse and "Browse ›" or create and "Create" or "Open →", bg = create and "sel" or "pop", border = "border",
					disabled = not browse and data.needs_session, on_press = native("settings_files", {op = file.op, path = file.path, session = data.session, query = query})}}
			count = count + 1
		end
	end
	for i, kid in ipairs(kids) do if kid.role == "group" then kids[i] = ui.column(kid) end end
	if exact and count == 0 then
		kids[#kids + 1] = ui.text{key = "empty", searching and "No matching configuration files." or "No configuration files here.", tone = "secondary"}
	elseif exact and (page > 0 or data.more) then
		kids[#kids + 1] = N(ui.row, {key = "pages", align = "center", gap = 8},
			ui.text{key = "total", data.total .. " files and folders", w = "grow", tone = "secondary"},
			page > 0 and k.button{key = "previous", label = "Previous", on_press = request(page - 1)},
			data.more and k.button{key = "next", label = "Next", on_press = request(page + 1)})
	end
	return ui.column{key = "config-files", gap = 8, table.unpack(kids)}, count
end

local function cards(p, st, sid)
	local order, by = {}, {}
	for _, r in ipairs(p.items) do if place(r) == sid then
		local c = sid == "atlas" and "" or r.command == "set_safety_dial" and "Policies · Safety dials" or r.card or ""
		if sid == "harnesses" and r.id:match("_accounts$") then c = (r.card or r.label) .. " accounts" end
		if not by[c] then by[c] = {}; order[#order + 1] = c end
		local list = by[c]
		if r.id == st.highlight then
			table.insert(list, 1, r)
			for i, name in ipairs(order) do if name == c then table.remove(order, i); break end end
			table.insert(order, 1, c)
		else list[#list + 1] = r end
	end end
	if sid == "harnesses" and not st.highlight then
		-- Keep registry order within each group, but do not bury accounts below extensions.
		local sorted = {}
		for _, name in ipairs(order) do if name:match(" accounts$") then sorted[#sorted + 1] = name end end
		for _, name in ipairs(order) do if not name:match(" accounts$") then sorted[#sorted + 1] = name end end
		order = sorted
	end
	local out = {}
	for _, c in ipairs(order) do
		local kids = {}
		for _, r in ipairs(by[c]) do
			if #kids > 0 then kids[#kids + 1] = ui.separator{key = "line:" .. r.id} end
			kids[#kids + 1] = row(p, st, r, false)
			if r.kind == "status" then
				local harness = r.id:match("^(%w+)_status$")
				for _, a in ipairs(p.agents) do if a.harness == harness then
					if a.kind == "harness" then
						if a.detail ~= "Not installed" and a.detail ~= a.version then
							kids[#kids + 1] = ui.text{key = "detail:" .. a.id, a.detail, tone = a.detail:match("^Failed:") and "error" or "muted", wrap = true, pad = {0, 0, 10, 0}}
						end
					elseif st.checks == harness then
						kids[#kids + 1] = ui.row{key = "check:" .. a.id, gap = 8, pad = {4, 8}, wrap = true,
							ui.text{key = "name", a.name, weight = "medium", w = "grow", wrap = true},
							ui.text{key = "detail", a.detail, tone = (a.state == "ok" or a.state == "built_in") and "done" or "muted", wrap = true}}
					end
				end end
			end
			if r.id == "subfolders" and st.folders then
				for _, f in ipairs(p.folders) do if f.id ~= "main" and (f.id ~= "previous" or f.reveal) then
					kids[#kids + 1] = ui.separator{key = "line:" .. f.id}
					kids[#kids + 1] = subfolder(p, f)
				end end
			end
		end
		if c == "Codex" then
			kids[#kids + 1] = ui.text{key = "mcp", "MCP servers", weight = "semibold"}
			kids[#kids + 1] = integrations(p, "codex", true)
		end
		out[#out + 1] = N(k.card, {key = "card:" .. c, w = "100%", gap = 0, pad = {0, 12}, role = "group",
			label = c ~= "" and c or PAGE[sid].name}, c ~= "" and not c:match(" accounts$") and sid ~= "keyboard" and ui.text{key = "title", c, pad = {12, 0, 0, 0}, weight = "semibold", wrap = true}, table.unpack(kids))
	end
	return out
end

local COMPONENT = {overlays = "settings_overlays", tools = "agent_setup", instructions = "instructions", templates = "templates", agent_access = "agent_access",
	edit_ui = "edit_ui"}
local function section(p, sid, st)
	local out = {}
	if PURPOSE[sid] and not (sid == "harnesses" and st.highlight and st.highlight:match("_accounts$")) then out[1] = ui.text{key = "purpose", PURPOSE[sid], tone = "secondary", wrap = true} end
	if COMPONENT[sid] then
		local key = sid == "tools" and (p.alias or (p.compare and "inventory")) or sid
		out[#out + 1] = ui.use("deckhand." .. COMPONENT[sid], {key = key, grow = 1})
		return out
	end
	local links = {}
	for _, page in ipairs(PAGES) do if page.parent == sid then
		links[#links + 1] = k.button{key = "sub:" .. page.id, label = page.name, intent = "quiet", icon = "chevron_right", on_press = ui.intent("section", {id = page.id, direct = p.start ~= nil, inventory = p.inventory})}
	end end
	if sid == "harnesses" then
		out[#out + 1] = not st.highlight and N(ui.row, {key = "harness-summary", gap = 8, wrap = true, align = "center"},
			ui.text{key = "title", "pi, Claude Code, Codex, Antigravity and Copilot", tone = "secondary", wrap = true, w = "grow"},
			(not p.web or not p.compact) and k.button{key = "checklist", label = "Setup checklist…", on_press = p.web and ui.intent("setup_preview") or deck.act("setup_sheet", {open = true})})
		if not p.compact then
			links[#links + 1] = k.button{key = "compare", label = "Compare defaults", intent = "quiet", icon = st.compare and "chevron_down" or "chevron_right", on_press = ui.intent("compare")}
		end
	elseif sid == "updates" then out[#out + 1] = updates(p)
	elseif sid == "mods" and not st.highlight then out[#out + 1] = mods(p, st)
	elseif sid == "atlas" then
		if not p.web and p.session ~= 0 then
			out[#out + 1] = ui.row{key = "prompt", align = "center", gap = 8, pad = 12, bg = "bg_panel", border = "border", radius = "radius.md",
				ui.text{key = "file", "ATLAS.md", weight = "medium", w = "grow"},
				k.button{key = "edit", label = "Edit prompt", on_press = ui.intent("edit_prompt")}}
		end
	elseif sid == "inspector" then
		out[#out + 1] = ui.column{key = "layout", pad = 12, gap = 8, bg = "bg_panel", border = "border", radius = "radius.md",
			ui.toggle{key = "show", label = "Show Inspector", on = p.inspector, on_toggle = deck.act("set_layout", {right_open = not p.inspector})},
			ui.text{key = "width", "Width (px)", tone = "secondary"},
			segments("width", {"240", "284", "320", "400", "480"}, tostring(p.width), function(v) return deck.act("set_layout", {right_width = tonumber(v)}) end),
			k.button{key = "reset", label = "Reset Inspector layout", on_press = deck.act("set_layout", {right_open = true, right_width = 284})}}
	end
	local navigation = #links > 0 and k.toolbar{key = "related", label = "Related settings", table.unpack(links)}
	if navigation and sid ~= "atlas" and not st.highlight then out[#out + 1] = navigation end
	if sid == "harnesses" and not p.compact and st.compare then out[#out + 1] = ui.use("deckhand.project_settings", {key = "matrix"}) end
	for _, c in ipairs(cards(p, st, sid)) do out[#out + 1] = c end
	if navigation and (sid == "atlas" or st.highlight) then out[#out + 1] = navigation end
	if sid == "keyboard" and not st.hide_keys then for _, c in ipairs(shortcuts(p)) do out[#out + 1] = c end
	elseif sid == "browser" then
		out[#out + 1] = config_files(p, "")
		out[#out + 1] = ui.column{key = "apps", gap = 8, pad = 12, bg = "bg_panel", radius = "radius.md",
			ui.text{key = "label", "Browser & apps", weight = "semibold"},
			ui.row{key = "browser", gap = 8, input(p, st, "url", "", "Web address"),
				k.button{key = "open", label = "Open browser tab", on_press = deck.act("browser_open", {url = (st.draft.url or "") ~= "" and st.draft.url or "about:blank"})}},
			ui.row{key = "app", gap = 8, input(p, st, "app", "", "Declared app name"),
				k.button{key = "open", label = "Open app tab", disabled = (st.draft.app or "") == "", on_press = deck.act("new_app_tab", {name = st.draft.app})}}}
	elseif sid == "harnesses" then
		out[#out + 1] = k.button{key = "library", label = "Manage skills, extensions and agents →", fg = "accent", on_press = ui.intent("section", {id = "tools"})}
	elseif sid == "mods" and st.highlight then out[#out + 1] = mods(p, st)
	elseif sid == "machines" and #p.items == 0 then out[#out + 1] = machines(p, st) end
	return out
end

local function results(p, st)
	local words, secs, rows = split(st.query), {}, {}
	for _, s in ipairs(PAGES) do if matches(words, s.name, s.id, s.words or "") then
		secs[#secs + 1] = k.button{key = "goto:" .. s.id, label = s.name, icon = s.icon, on_press = ui.intent("section", {id = s.id, direct = p.start ~= nil, inventory = p.inventory, preview = s.id == "instructions" and p.preview or nil})}
	end end
	for _, r in ipairs(p.items) do
		if matches(words, r.label, setting_label(r), r.hint or "", r.keywords or "", r.card or "", PAGE[place(r)].name) then rows[#rows + 1] = row(p, st, r, true) end
	end
	local files, count = config_files(p, st.query)
	return N(ui.column, {key = "results", gap = 8, role = "region", label = "Search results"},
		ui.text{key = "count", #rows .. " of " .. p.count .. " settings", tone = "secondary", live = "polite"},
		#secs > 0 and ui.row{key = "sections", gap = 4, wrap = true, table.unpack(secs)},
		ui.column{key = "rows", gap = 2, role = "list", table.unpack(rows)},
		(#rows == 0 and #secs == 0 and count == 0) and k.feedback{key = "none", kind = "no_matches", label = "No matching settings", detail = "Try “theme”, “model” or “prompt”.", action = k.button{key = "clear", label = "Clear search", on_press = ui.intent("search")}}, files)
end

local function search(st)
	return ui.row{key = "header", gap = 8, pad = {0, 8}, min_h = 32, align = "center", bg = "bg_field", border = "line_strong", radius = "radius.md",
		ui.icon{key = "icon", name = "search", fg = "text_secondary"},
		ui.field{key = "search", bg = "bg_field", border = "bg_field", value = st.query, placeholder = "Search settings", w = "grow", on_change = ui.intent("search")}}
end

local function dialog(p, st, ctx)
	local compact = ctx.profile == "compact"
	if p.compare then p.start = "tools" end
	-- Shared focus is still the Mac's. A browser can inspect Setup without
	-- opening or dismissing the Mac user's in-progress choices.
	if p.web and st.setup_preview then
		local close = ui.intent("setup_preview")
		return k.dialog{key = "setup_preview", label = "Set up Deckhand", modal = true, on_toggle = close,
			ui.use("deckhand.setup", {key = "preview"}),
			ui.row{key = "buttons", k.button{key = "skip", label = "Back to Settings", on_press = close}}}
	end
	if p.target and (p.direct or not st.picked) then
		local copy = {}
		for k, v in pairs(st) do copy[k] = v end
		copy.highlight, st = p.target, copy
		for _, r in ipairs(p.items) do if r.id == p.target then p.start = place(r); break end end
	end
	local legacy = ({skills = "skills", crew = "subagents"})[p.start or st.section]
	if legacy then p.alias = "tools:" .. legacy end
	local sec = legacy and "tools" or p.start or (PAGE[st.section] and st.section or "instructions")
	local parent = PAGE[sec].parent
	local searching, rail = st.query:find("%S") ~= nil, {}
	local list = compact and not st.picked and not p.start and not searching
	if not compact or list then
		for _, s in ipairs(PAGES) do if not s.parent then
			if s.group then rail[#rail + 1] = ui.text{key = "group:" .. s.id, s.group, pad = {12, 8, 4, 8}, weight = "medium", tone = "secondary"} end
			local active = not searching and (parent or sec) == s.id
			rail[#rail + 1] = ui.tab{key = "section:" .. s.id, icon = s.icon, w = "grow", min_h = compact and 44 or 32, pad = {4, 8}, radius = "radius.md",
				label = s.name, active = active, bg = active and "sel" or nil, fg = "text",
				on_press = ui.intent("section", {id = s.id, direct = p.start ~= nil, inventory = p.inventory, preview = s.id == "instructions" and p.preview or nil}),
				s.id == "harnesses" and ui.tooltip{key = "tip", "Harnesses & Accounts"} or false}
		end end
	end
	p.dirty = false
	local body = list and rail or (searching and {results(p, st)} or section(p, sec, st))
	local close = ui.intent("close", {inventory = p.inventory, compare = p.compare})
	local editing = not searching and sec == "harnesses" and account_form(st, p.reply).id
	local back = ui.intent("back", {compact = compact, parent = parent, direct = p.start ~= nil, inventory = p.inventory, compare = p.compare})
	if editing then back = ui.intent("account")
	elseif not searching and st.edit then back = ui.intent("edit")
	elseif not searching and st.limits then back = ui.intent("limits")
	elseif not searching and st.model then back = ui.intent("model") end
	local library = sec == "tools" and not searching and not list
	local content = library and ui.column or ui.scroll
	return ui.dialog{key = "settings", label = "Settings", modal = true, gap = 1, pad = 1, w = compact and "grow" or (library and 1120 or 960),
		max_h = not compact and (library and 754 or 740) or nil,
		grow = 1, bg = "bg_overlay", radius = "radius.xl", role = "dialog", on_toggle = back,
		dismiss = not p.dirty and not (p.adopting == sec and not list and not searching),
		ui.row{key = "header", gap = 8, align = "center", pad = {8, 16}, min_h = 48,
			(searching or (not list and (parent or compact))) and k.button{key = "back", label = searching and "‹ Back" or (parent and "‹ " .. PAGE[parent].name or "‹ Settings"), fg = "accent", on_press = back} or false,
			k.title{key = "breadcrumb", label = list and "Settings" or ((compact and "" or "Settings / ") .. (searching and "Search" or PAGE[sec].name)), w = "grow"},
			ui.badge{key = "scope-tag", searching and "All scopes" or scope(p, sec), fg = "accent", max_w = compact and 96 or 320, clip = true}},
		ui.separator{key = "top"},
		compact and (list or searching) and ui.column{key = "nav", search(st)} or false,
		ui.row{key = "body", grow = 1, gap = 0, align = "stretch",
			not compact and ui.column{key = "nav", w = 228, pad = 12, gap = 2, bg = "bg_sidebar",
				search(st), ui.scroll{key = "rail", grow = 1, gap = 2, role = "tablist", label = "Settings sections", table.unpack(rail)}} or false,
			not compact and ui.separator{key = "rail_line"} or false,
			content{key = "content", grow = 1, pad = compact and 12 or 16, gap = 12, role = "main", label = PAGE[sec].name, table.unpack(body)}},
		ui.separator{key = "bottom"},
		ui.row{key = "footer", pad = {8, 16}, align = "center", gap = 8,
			ui.text{key = "origin", "Return to " .. p.origin, tone = "secondary", w = "grow", clip = true},
			k.button{key = "done", label = "Done", on_press = close}}}
end

local function close_settings(st, a)
	st.picked, st.query, st.draft, st.account, st.folders = false, "", {}, nil, false
	if a.inventory then deck.actions.dispatch(deck.act("set_left_tab", {tab = "sessions", keep_layout = true})) end
	if not a.compare then deck.actions.dispatch(deck.act("set_focus", {widget = ""})) end
end

return ui.component{
	id = "deckhand.settings",
	state = {schema = 1, defaults = {section = "instructions", query = "", picked = false, folders = false, page_for = 0, port = "", draft = {}}, persist = {"section"}, retain = {"query", "picked", "highlight", "draft", "account", "edit", "adding", "limits", "compare"}},
	select = function(v)
		local s, t, status = v.settings or {}, v.tools or {}, v.status or {}
		-- Only Mods and Updates need to subscribe to the Atlas view.
		local function mod_state()
			local atlas = v.atlas or {}
			return atlas.mods or {}, atlas.safety or s.safety or {}
		end
		local client = v.client or {}
		local local_window = (client.caps or {}).local_window
		if local_window == nil then local_window = client.platform == "macos" end
		local remote = not local_window
		local window = v.window or {}
		local w = not remote and window or {}
		local project = (t.project or {}).label or ""
		local origin = project ~= "" and project or "workspace"
		for _, x in ipairs((v.sessions or {}).open or {}) do
			if x.id == status.current_session and (x.title or "") ~= "" then origin = origin .. " / " .. x.title end
		end
		for _, x in ipairs((v.tabs or {}).items or {}) do
			if x.id == status.active_tab and (x.title or "") ~= "" then origin = origin .. " / " .. x.title end
		end
		local start = ({shortcuts = "keyboard", settings_tools = "tools", settings_crew = "crew", settings_mods = "mods", settings_instructions = "instructions"})[status.focus_widget]
		local request = (w.request or {}).id or ""
		local target = request == "claude_status_settings" and "claude_status" or request:match("^settings:([%w_]+)$")
		if status.focus_widget == "settings" and status.focus_target then target = status.focus_target end
		if target == "project_files" then start = "browser" end
		if target == "machine_add" or target == "machines" then
			start = "machines"
			if (s.machines or {}).enabled == false then target = "remote_machines" end
		end
		local menus = w.menus or {}
		if remote then
			local keys = {{title = "Quick switch", keys = "⌘K"}, {title = "Open numbered result", keys = "⌘1–⌘9"}}
			for _, a in ipairs((v.actions or {}).items or {}) do
				if a.shortcut and not a.reason then keys[#keys + 1] = {title = a.title, keys = a.shortcut} end
			end
			menus = {{title = "Keyboard shortcuts", items = keys}}
		end
		if target == "skills" or target == "crew" or target == "edit_ui" then start = target end
		local inventory = status.left_tab == "inventory"
		return {inventory = inventory, compare = inventory and ((status.focus_widget or "") == "" or status.focus_widget == "atlas"),
			preview = (status.allowed or {}).instruction_plan ~= false and ((t.project or {}).id or 0), start = start, target = target, direct = status.focus_target ~= nil, host = status.host_name or "Deckhand host", allowed = status.allowed or {},
			memory = (s.safety or {}).atlas_learns, project = project, origin = origin, compact = (v.client or {}).profile == "compact", folders = w.folders or {},
			agents = (w.setup or {}).agents or {}, session = status.current_session, config = w.last_result and w.last_result.command == "settings_files" and w.last_result or {},
			check = w.last_result and w.last_result.command == "mod_check" and w.last_result,
			adopting = w.last_result and (w.last_result.data or {}).dry_run and ({skill_adopt = "tools", skills_adopt_all = "tools", instructions_adopt = "instructions"})[w.last_result.command],
			settings = s, items = s.items or {}, count = s.count or #(s.items or {}), choices = s.choices or {},
			machines = s.machines or {}, web_access = s.web or {}, safety = s.safety or {}, mods = mod_state, updates = s.updates or {},
			web = remote, reply = window.last_result or {}, menus = menus, flags = w.default_flags, result = w.last_result and w.last_result.command == "web_pair" and w.last_result or {}, now = w.now,
			inspector = status.right_open == true, width = status.right_width or 284}
	end,
	render = dialog, compact = dialog,
	intents = {
		restart = function(st, a)
			st.restart = not st.restart
			if a.confirm then deck.actions.dispatch(deck.act("restart_without_mods", {})) end
		end,
		setup_preview = function(st) st.setup_preview = not st.setup_preview end,
		show_jobs = function()
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			deck.actions.dispatch(deck.act("set_left_tab", {tab = "jobs"}))
		end,
		edit_prompt = function()
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			deck.actions.dispatch(native("agent_prompt"))
		end,
		checks = function(st, a) st.checks = st.checks ~= a.id and a.id or nil end,
		keys = function(st) st.hide_keys = not st.hide_keys end,
		folders = function(st, a)
			st.folders = not st.folders
			if a.folder then deck.actions.dispatch(native("folder_change", {folder = a.folder})) end
		end,
		compare = function(st) st.compare = not st.compare end,
		adding = function(st) st.adding, st.machine_error = not st.adding, nil end,
		edit = function(st, a)
			if st.edit then st.draft[st.edit] = nil end
			st.edit = a.id
			if a.action then deck.actions.dispatch(a.action) end
		end,
		limits = function(st, a)
			st.limits = a.open
			if a.changes then deck.actions.dispatch(deck.act("set_job_limits", a.changes)) end
			if not a.open then for _, spec in ipairs(LIMITS) do st.draft[spec[1]] = nil end end
		end,
		account = function(st, a)
			st.account = a.id and a or nil
			if a.action then deck.actions.dispatch(a.action) end
		end,
		account_input = function(st, a)
			if not st.account then return end
			st.account[a.field], st.account.command = a.value or "", nil
		end,
		save_account = function(st, a)
			if not st.account then return end
			local form = st.account
			if form.mode == "rename" then
				form.label = a.value or form.label
				a.args.label = form.label
			end
			form.command, form.seq = a.command, a.seq
			deck.actions.dispatch(deck.act(a.command, a.args))
		end,
		section = function(st, a)
			st.account, st.restart, st.edit, st.limits, st.compare, st.adding = nil, nil, nil, nil, nil, nil
			st.section, st.query, st.picked, st.highlight, st.model, st.folders = a.id, "", true, a.highlight, nil, false
			-- A local link without an explicit direct flag also leaves a qualified focus.
			if a.direct ~= false then deck.actions.dispatch(deck.act("set_focus", {widget = "settings"})) end
			if a.inventory then deck.actions.dispatch(deck.act("set_left_tab", {tab = "sessions", keep_layout = true})) end
			if a.preview then deck.actions.dispatch(deck.act("instruction_plan", {project_id = a.preview})) end
		end,
		add_machine = function(st, a)
			local target = a.value or st.draft.target or ""
			if not target:find("%S") then return end
			st.draft.target, st.machine_back, st.machine_error = target, a.back, nil
			deck.actions.dispatch(deck.act("machine_add", {target = target, name = st.draft.machine_name}))
		end,
		machine_result = function(st, a)
			if not a.ok then st.machine_error = a.error; return end
			st.draft.target, st.draft.machine_name = nil, nil
			if st.machine_back then deck.actions.dispatch(deck.act("set_focus", {widget = ""})) end
			st.machine_back, st.adding = nil, nil
		end,
		input = function(st, a) st.draft[a.id] = a.value or "" end,
		search = function(st, a) st.query, st.highlight = a.value or "", nil end,
		page = function(st, a)
			if st.page_for == a.no then st.page_for = 0 else st.page_for, st.port = a.no or 0, "" end
		end,
		port = function(st, a) st.port = a.value or "" end,
		model = function(st, a)
			if a.command then
				if st.model then st.draft[st.model] = nil end
				deck.actions.dispatch(deck.act(a.command, {model = a.model}))
			end
			if st.model == a.id then st.model = nil else st.model = a.id end
		end,
		close = close_settings,
		back = function(st, a)
			if st.query ~= "" then st.query = ""
			elseif a.inventory then close_settings(st, a)
			elseif a.parent or (a.compact and (st.picked or a.direct)) then
				st.picked, st.section, st.highlight, st.model = a.parent ~= nil, a.parent or st.section, nil, nil
				if a.direct then deck.actions.dispatch(deck.act("set_focus", {widget = "settings"})) end
			else deck.actions.dispatch(deck.act("set_focus", {widget = ""})) end
		end,
	},
}
