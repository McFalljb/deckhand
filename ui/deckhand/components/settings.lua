-- Settings: the registry owns setting identities, wire values and permissions.
-- Sections organize those rows alongside the library and document editors.
-- Only top-level pages appear on the rail. Subpages share their parent's scope
-- and selection, and are searchable even when the parent isn't open.
local k = ui.kit
local HARNESSES = {"pi", "claude", "codex", "agy", "copilot"}
local PAGES = {
	{id = "appearance", name = "Appearance", group = "Workspace", icon = "eye", words = "general look themes dark light setup"},
	{id = "inspector", name = "Inspector", icon = "sidebar_right", words = "panels layout width"},
	{id = "notifications", name = "Notifications", icon = "bell", words = "sound dock"},
	{id = "browser", name = "Sessions & files", icon = "folder", words = "browser apps folders configuration files project settings.json"},
	{id = "harnesses", name = "Harnesses", group = "Coding", icon = "file_shell", words = "pi claude codex antigravity copilot accounts", scope = "Global"},
	{id = "instructions", name = "Instructions", icon = "file_doc", words = "agents.md shared rules preview", scope = "Global"},
	{id = "tools", name = "Tool library", icon = "deck", words = "skills crew prompts extensions mods mcp profiles clone archive trust verify adopt", scope = "Global"},
	{id = "atlas", name = "Atlas", group = "Atlas & automation", icon = "file_agent", words = "memory models", scope = "Global"},
	{id = "jobs", name = "Job defaults", icon = "clock", words = "jobs automation limits"},
	{id = "machines", name = "Machines", group = "System", icon = "file_shell", words = "remote ssh hub"},
	{id = "safety", name = "Safety", icon = "mark_permission", words = "policies guardrails dials prompts permissions strict balanced free"},

	{id = "keyboard", parent = "appearance", name = "Keyboard & Menus", words = "keys shortcuts"},
	{id = "updates", parent = "appearance", name = "Updates", words = "version signature"},
	{id = "edit_ui", parent = "appearance", name = "Edit UI", words = "components override mods lua reload"},
	{id = "pi", parent = "harnesses", name = "pi", icon = "harness_pi"},
	{id = "claude", parent = "harnesses", name = "Claude Code", icon = "harness_claude"},
	{id = "codex", parent = "harnesses", name = "Codex", icon = "harness_codex"},
	{id = "agy", parent = "harnesses", name = "Antigravity", icon = "harness_agy"},
	{id = "copilot", parent = "harnesses", name = "Copilot", icon = "harness_copilot"},
	{id = "templates", parent = "harnesses", name = "Setup templates"},
	{id = "overlays", parent = "harnesses", name = "Install rules", words = "harness overlays pins versions install commands"},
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
	atlas = "Choose the model for Atlas and when to use shared memory.",
	jobs = "Control scheduled starts and set limits for future runs.",
	machines = "Connect to remote machines or manage access to this Mac.",
	safety = "Choose Deckhand’s permission level and when agents or mods need your approval.",
	keyboard = "Find commands and their keyboard shortcuts.",
	updates = "Review this installation and check for a newer release.",
	learning = "Set the agent’s name and how it can search past conversations.",
	web = "Pair browsers with this Mac and review their access.",
	confirmations = "Fine-grained confirmation rules per caller and action class. Switching Permission level resets Atlas defaults.",
	mods = "Review requested permissions and manage installed mods.",
}
local PAGE = {}
for _, page in ipairs(PAGES) do PAGE[page.id] = page end
local PLACE_BY_ID = {
	update_checks = "updates", shortcuts = "keyboard", control_token = "safety",
	permission_level = "safety", confirm_policy = "confirmations", confirm_close = "confirmations",
	web_access = "web", web_listen = "web", web_pair = "web", web_devices = "web",
	agent_name = "learning", memory_fts_retention_days = "learning",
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
	if item.section == "agents" then return item.id:match("^(%w+)_") end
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
				rows[#rows + 1] = ui.row{key = "key:" .. j, w = "grow", gap = 8, pad = {6, 16}, min_h = 36, align = "center",
					ui.text{key = "title", it.title, grow = 1, wrap = true},
					ui.badge{key = "keys", it.keys, tone = "secondary"}}
			end
			rows.key, rows.label = "menu:" .. i, m.title
			out[#out + 1] = k.group(rows)
		end
	end
	return out
end

local function local_only(p)
	return ui.text{key = "here", p.web and "Edit at your Mac · " .. p.host or "Only you, at this Mac", size = "caption", fg = "text_secondary", wrap = true}
end

local function save_field(p, st, id, label, value, cmd, arg, args)
	local text = draft(p, st, id, value)
	local invalid = id == "pi_path" and text ~= "" and not text:match("^/")
	args = args or {}
	args[arg] = text
	return ui.column{key = "control:" .. id, gap = 4, w = p.compact and "grow" or 320,
		ui.row{key = "editor", w = "grow", gap = 8, align = "center",
			ui.field{key = "input:" .. id, label = label, value = text, min_h = 32, w = "grow", bg = "bg_field", border = invalid and "error" or "line_strong", on_change = ui.intent("input", {id = id})},
			k.button{key = "save:" .. id, label = "Save", disabled = invalid or text == (value or ""), on_press = deck.act(cmd, args)}},
		invalid and ui.text{key = "error", "Enter an absolute path or leave blank to use the default.", tone = "error", wrap = true} or false}
end

local function title(value)
	return (tostring(value):gsub("^%l", string.upper):gsub("_", " "))
end

-- Settings › Safety › Mods: the switches that act on every mod (Pause, Reload all, Check, Restart
-- without mods). Each mod has its card and details on the Mods page (deckhand.mods, one source).
local function mods(p, st)
	local check = p.check
	local can_check, can_restart = p.allowed.mod_check, p.allowed.restart_without_mods
	local list, safety = p.mods()
	local paused, total, need = safety.mods_paused, 0, 0
	for _, m in ipairs(list.items or {}) do
		total = total + 1
		if m.needs_you then need = need + 1 end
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
		k.group{key = "page", k.setting{key = "mods_page", label = list.loading and "Loading mods…" or total == 0 and "No mods installed" or total .. (total == 1 and " mod" or " mods") .. (need > 0 and " · " .. need .. (need == 1 and " needs you" or " need you") or ""),
			desc = "Approve, turn on or off and review each mod on the Mods page.",
			control = k.button{key = "open_mods_page", label = "Open Mods page →", on_press = ui.intent("mods_page")}}})
end

local function choice_label(v)
	return type(v) == "number" and (v == 0 and "Unlimited" or v .. " days") or title(v)
end

-- Two to four exclusive choices: a segmented control; each segment keeps its `<id>:<value>` key.
local function segments(id, values, current, action, disabled)
	local options = {}
	for _, v in ipairs(values or {}) do options[#options + 1] = {v, choice_label(v), id .. ":" .. v} end
	return k.segmented{key = "choices:" .. id, label = title(id), value = current, options = options, disabled = disabled, wrap = true, action = action}
end

-- A dropdown (kit.select's look) whose options keep the caller's keys: options {{value, label, key}}.
-- The menu floats while st.choose names it; picking runs the action and closes it. A value no
-- option names still shows as itself. prefix (compact rows without column heads) leads the text.
local function dropdown(st, key, label, value, options, disabled, action, w, prefix)
	local open, current = st.choose == key and not disabled, nil
	local items = {}
	for _, o in ipairs(options) do
		if o[1] == value then current = o[2] end
		if open then
			items[#items + 1] = k.menu_item{key = o[3], label = o[2], icon = o[1] == value and "mark_done" or nil,
				on_press = ui.intent("choose", {action = action(o[1])})}
		end
	end
	if not current and value ~= nil and value ~= "" then current = tostring(value) end
	return ui.column{key = key, gap = 0,
		ui.button{key = "trigger", label = label, hide_label = true, w = w, min_w = w and nil or 160, min_h = 30, pad = {4, 8, 4, 10}, gap = 8, radius = "radius.md",
			bg = "bg_field", border = "line_strong", justify = "start", disabled = disabled, on_press = ui.intent("choose", {id = key}),
			ui.text{key = "value", (prefix or "") .. (current or "Choose…"), w = "grow", clip = true, elide = "end", fg = current and "text" or "text_secondary"},
			ui.icon{key = "chevron", name = "chevron_down", fg = "text_secondary"},
			ui.tooltip{key = "tip", label .. (current and ": " .. current or "")}},
		open and k.menu{key = "options", label = label, on_toggle = ui.intent("choose"), table.unpack(items)} or false}
end

local PERMISSION_DESC = {
	strict = "Default behavior: proposals and 1-click confirmations for workspace/library edits, settings, files, restarts, and deletes. Memory cap 50/day; strict undo breakers.",
	balanced = "Default behavior: direct memory & draft skills, auto-runs reversible library edits; 1-click confirm for settings/links, files, restarts, and deletes. Memory cap 200/day.",
	free = "Default behavior: interactive Atlas auto-runs reversible library/workspace edits (recorded in the ledger for 1-click Undo) and permanent deletions (skill_purge, adoption_purge, subagent_profile_purge, service_delete) without confirmation — permanent deletions cannot be undone. Unlimited daily memory writes, direct active skills, and undo breakers off (live peer concurrency caps remain 16 per owner / 32 global).",
}
local TRUST_ROOT_NOTE = "Even in Free mode, Deckhand never lets agents change permissions, add SSH machines/browsers/accounts, weaken sandbox flags, approve Lua mods, or self-update."
local CALLER_ORDER = {"control", "script", "panel"}
local CALLER_LABEL = {control = "Atlas (Control)", script = "Scripts", panel = "Project tabs (Panel)"}
local CLASS_LABEL = {
	library_write = "Library writes",
	settings_write = "Settings & links",
	fs_write = "Filesystem writes",
	session_restart = "Session restarts",
	delete = "Deletes",
	tab_close = "Close tabs",
	app_quit = "Quit Deckhand",
	open_link = "Open links",
	panel_action = "Panel actions",
}
local PERMISSION_CONFIRM_DEFAULTS = {
	strict = {library_write = "ask", settings_write = "ask", fs_write = "ask", session_restart = "ask", delete = "ask"},
	balanced = {library_write = "auto", settings_write = "ask", fs_write = "ask", session_restart = "ask", delete = "ask"},
	free = {library_write = "auto", settings_write = "auto", fs_write = "auto", session_restart = "auto", delete = "auto"},
}
local PERMISSION_SYNC_SUMMARY = {
	strict = "Synced to Strict · All 5 Atlas classes ask in the confirmation bar",
	balanced = "Synced to Balanced · Library writes auto; settings, files, restarts & deletes ask",
	free = "Synced to Free · Library writes, settings, files, restarts & deletes auto-run",
}

local function dials_are_mixed(safety, current)
	if safety.dials_mixed ~= nil then return safety.dials_mixed == true end
	if not current then return false end
	local m, mem, sk = safety.dial_mods, safety.dial_atlas_memory, safety.dial_atlas_skills
	return (m ~= nil and m ~= current) or (mem ~= nil and mem ~= current) or (sk ~= nil and sk ~= current)
end

local function mixed_dials_text(safety, current)
	local m = title(safety.dial_mods or current or "balanced")
	local mem = title(safety.dial_atlas_memory or current or "balanced")
	local sk = title(safety.dial_atlas_skills or current or "balanced")
	return "Legacy per-area overrides active (Mods: " .. m .. ", Memory: " .. mem .. ", Skills: " .. sk .. ")."
end

local function has_custom_confirm_overrides(p, level)
	if p.safety.confirm_overrides_custom ~= nil then
		return p.safety.confirm_overrides_custom == true
	end
	local lvl = PERMISSION_CONFIRM_DEFAULTS[level] and level or "balanced"
	local defaults = PERMISSION_CONFIRM_DEFAULTS[lvl]
	for _, item in ipairs(p.settings.confirm_policy or {}) do
		local want = item.caller == "control" and defaults[item.class] or "ask"
		if item.mode ~= want then return true end
	end
	return false
end

local function confirm_sync_note(p, level)
	local lvl = PERMISSION_CONFIRM_DEFAULTS[level] and level or "balanced"
	if has_custom_confirm_overrides(p, lvl) then
		return "Custom confirmation overrides active · switching permission level resets Atlas defaults"
	end
	return PERMISSION_SYNC_SUMMARY[lvl]
end

local function rules(p, close)
	local rows = {}
	local key = close and "close_confirm" or "confirm_policy"
	if close then
		for _, item in ipairs(p.settings[key] or {}) do
			local id = item.tab_kind
			rows[#rows + 1] = ui.row{key = id, gap = 8, wrap = true, align = "center",
				ui.text{key = "label", title(id), w = "grow", wrap = true},
				segments(id, p.choices[key], item.rule, function(v)
					return deck.act("set_close_confirm", {tab_kind = item.tab_kind, rule = v})
				end, false),
			}
		end
	else
		local by_caller, order = {}, {}
		for _, c in ipairs(CALLER_ORDER) do order[#order + 1] = c end
		for _, item in ipairs(p.settings[key] or {}) do
			if not by_caller[item.caller] then
				by_caller[item.caller] = {}
				local known = false
				for _, c in ipairs(order) do if c == item.caller then known = true; break end end
				if not known then order[#order + 1] = item.caller end
			end
			local list = by_caller[item.caller]
			list[#list + 1] = item
		end
		for _, caller in ipairs(order) do
			local list = by_caller[caller]
			if list and #list > 0 then
				if #rows > 0 then rows[#rows + 1] = ui.separator{key = "sep:" .. caller} end
				rows[#rows + 1] = ui.text{key = "caller:" .. caller, CALLER_LABEL[caller] or title(caller), size = "caption", weight = "semibold", fg = "text_secondary", wrap = true}
				for _, item in ipairs(list) do
					local id = item.caller .. ":" .. item.class
					rows[#rows + 1] = ui.row{key = id, gap = 8, wrap = true, align = "center",
						ui.text{key = "label", CLASS_LABEL[item.class] or title(item.class), w = "grow", wrap = true},
						segments(id, p.choices[key], item.mode, function(v)
							return deck.act("set_confirm_policy", {caller = item.caller, class = item.class, mode = v})
						end, p.web),
					}
				end
			end
		end
	end
	if #rows == 0 then return k.feedback{key = key, kind = "unavailable", label = "No confirmation rules reported"} end
	return ui.column{key = key, gap = 8, w = "grow", table.unpack(rows)}
end

local function permission_level_control(p, st, r)
	local id = r.id
	local current = p.safety.permission_level or r.value
	local choices = segments(id, p.choices.safety or {"strict", "balanced", "free"}, current,
		function(v) return deck.act("set_permission_level", {level = v}) end, p.web)
	local level_desc = (p.safety.permission_levels or {})[current] or p.safety.permission_summary or PERMISSION_DESC[current or "balanced"]
	local trust_note = p.safety.trust_root_note or TRUST_ROOT_NOTE
	local mixed_dials = dials_are_mixed(p.safety, current)
	local custom_overrides = has_custom_confirm_overrides(p, current)
	local has_rules = not p.web and #(p.settings.confirm_policy or {}) > 0
	return N(ui.column, {key = "permission-level", gap = 10, w = "grow"},
		N(ui.row, {key = "selector", gap = 8, align = "center", wrap = true},
			choices,
			(p.web or not current) and ui.text{key = "current", "Current: " .. (current and title(current) or "Not reported"), fg = "text_secondary"}),
		level_desc and ui.text{key = "summary", level_desc, fg = "text_secondary", wrap = true},
		mixed_dials and N(ui.column, {key = "mixed-dials", gap = 8, pad = {8, 12}, bg = "bg_field", border = "border", radius = "radius.md", w = "grow"},
			ui.text{key = "note", mixed_dials_text(p.safety, current), size = "caption", tone = "waiting", wrap = true},
			(not p.web and current) and ui.row{key = "actions", gap = 8, wrap = true,
				k.button{key = "normalize-dials", label = "Apply " .. title(current) .. " uniformly", dense = true,
					on_press = deck.act("set_permission_level", {level = current})}}),
		custom_overrides and ui.column{key = "confirm-overrides-notice", gap = 4, pad = {8, 12}, bg = "bg_field", border = "border", radius = "radius.md", w = "grow",
			ui.text{key = "note", "Custom confirmation overrides are active — effective rules differ from the preset defaults.", size = "caption", tone = "waiting", wrap = true}},
		ui.column{key = "trust-root", gap = 4, pad = {8, 12}, bg = "bg_field", border = "border", radius = "radius.md", w = "grow",
			ui.text{key = "title", "Always Mac-only (Trust Root)", size = "caption", weight = "semibold", wrap = true},
			ui.text{key = "note", trust_note, size = "caption", fg = "text_secondary", wrap = true}},
		has_rules and ui.column{key = "confirm-disclosure", gap = 8, pad = {8, 0, 0, 0}, w = "grow",
			ui.separator{key = "line"},
			ui.row{key = "head", gap = 8, align = "center", wrap = true, w = "grow",
				ui.column{key = "copy", gap = 2, w = "grow",
					ui.text{key = "label", "Fine-grained confirmation overrides", weight = "medium", wrap = true},
					ui.text{key = "sync", confirm_sync_note(p, current), size = "caption", fg = "text_secondary", wrap = true}},
				k.button{key = "toggle-confirm-overrides", label = st.confirm_overrides and "Hide overrides" or "Customize overrides…",
					intent = "quiet", dense = true, on_press = ui.intent("confirm_overrides")}},
			st.confirm_overrides and rules(p, false) or false})
end

local function notifications(p, st)
	if #(p.settings.notifications or {}) == 0 then return k.feedback{key = "grid", kind = "unavailable", label = "No notification events reported"} end
	local rows = {not p.compact and ui.row{key = "head", gap = 12,
		ui.text{key = "kind", "Activity", w = "grow", size = "caption", fg = "text_secondary"}, ui.text{key = "bell", "Bell", w = 44, size = "caption", fg = "text_secondary"},
		ui.text{key = "os", "macOS", w = 150, size = "caption", fg = "text_secondary"}, ui.text{key = "sound", "Sound", w = 130, size = "caption", fg = "text_secondary"}} or false}
	for _, row in ipairs(p.settings.notifications or {}) do
		local function choose(key, arg, width)
			local options = {}
			for _, v in ipairs(p.choices[key] or {}) do options[#options + 1] = {v, title(v), key .. ":" .. row.kind .. ":" .. v} end
			return dropdown(st, key .. ":" .. row.kind, (key == "os" and "macOS notification for " or "Sound for ") .. title(row.kind), row[key], options,
				p.web or #options == 0, function(v) return deck.act("set_notifications", {[arg] = {[row.kind] = v}}) end, width,
				p.compact and (key == "os" and "macOS: " or "Sound: ") or nil)
		end
		local label = ui.text{key = "kind", title(row.kind), w = "grow", wrap = true}
		local bell = ui.toggle{key = "bell:" .. row.kind, label = title(row.kind) .. " bell", clip = true, w = 44, disabled = p.web,
			on = row.bell, on_toggle = deck.act("set_notifications", {[row.kind] = not row.bell})}
		if p.compact then
			rows[#rows + 1] = ui.column{key = row.kind, gap = 4,
				ui.row{key = "activity", align = "center", label, bell},
				k.toolbar{key = "choices", label = title(row.kind), choose("os", "macos"), choose("sound", "sound")}}
		else
			rows[#rows + 1] = ui.row{key = row.kind, gap = 12, align = "center", min_h = 36, label, bell, choose("os", "macos", 150), choose("sound", "sound", 130)}
		end
	end
	return ui.column{key = "grid", gap = 4, w = "grow", table.unpack(rows)}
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

local SIGN_IN = {no = "No saved sign-in detected", yes = "Saved sign-in", asking = "Checking sign-in…", signed_in = "Signed in", signed_out = "Not signed in", keychain = "Uses the Mac keychain", key = "API key", adc = "Application Default Credentials", unknown = "Sign-in not checked"}

-- Account and launch-option drafts stay with the dialog that handles Esc
-- and guards against dismissal while a field contains unsaved changes.
local function accounts(p, st, harness)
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
	local scan = (agy or harness == "claude" and #list > 1) and k.button{key = "scan:" .. harness, label = "Find accounts again", intent = "quiet", on_press = deck.act("rescan")} or false
	local menu = adding and form.mode == "add-menu"
	rows[1] = k.toolbar{key = "new", label = "Accounts", w = "grow",
		ui.text{key = "title", "Accounts · " .. #list, weight = "semibold"}, ui.spacer{key = "space", w = 8}, scan,
		k.button{key = "add-account", label = "Add account", icon = "chevron_down", disabled = not add,
			on_press = add and ui.intent("account", {id = harness, mode = "add-menu"}) or nil}}
	if menu and add then
		rows[#rows + 1] = k.menu{key = "add-actions", label = "Add account", on_toggle = cancel,
			k.menu_item{key = "pick:" .. harness, label = "Choose a folder…", icon = "folder_open", on_press = ui.intent("account", {action = native(harness .. "_account_add")})},
			k.menu_item{key = "manual:" .. harness, label = "Type a folder path…", on_press = ui.intent("account", {id = harness, mode = "add"})},
			agy and k.menu_item{key = "profile", label = "New profile…", on_press = ui.intent("account", {id = harness, mode = "profile"})} or false}
	end
	if not add or not default or p.allowed.reveal_in_finder == false then
		rows[#rows + 1] = k.feedback{key = "here", kind = "mac", host = p.host, label = "Add folders, reveal accounts or set defaults", detail = not p.compact and "These actions use local folders and sign-in settings." or nil}
	end
	if adding and not menu and add then
		local profile = form.mode == "profile"
		local value = profile and (form.profile or "") or form.dir or ""
		if value ~= "" or (form.label or "") ~= "" then p.dirty = true end
		local args = account_args(harness, nil, form.label)
		if profile then args.name = value else args.dir = value end
		local methods, enterprise, invalid = {}, false, false
		if agy then
			args.method = form.method or "oauth-personal"
			for _, method in ipairs({{"oauth-personal", "Google account"}, {"oauth-business", "Gemini Enterprise"}, {"gemini-api-key", "Gemini API key"}, {"agent-platform", "Agent Platform"}}) do
				methods[#methods + 1] = k.button{key = "method:" .. method[1], label = method[2], intent = "quiet", selected = args.method == method[1],
					on_press = ui.intent("account_input", {field = "method", value = method[1]})}
			end
			enterprise = args.method == "oauth-business"
			if enterprise or args.method == "agent-platform" then
				args.gcp_project, args.gcp_location = form.gcp_project or "", form.gcp_location or ""
				invalid = enterprise and (not args.gcp_project:find("%S") or not args.gcp_location:find("%S"))
			end
			if form.method or form.gcp_project or form.gcp_location then p.dirty = true end
		end
		local save = submit(add_cmd, args)
		rows[#rows + 1] = ui.column{key = "add-form", gap = 8,
			k.field{key = "input:" .. (profile and "agy_profile" or harness .. "_dir"), label = profile and "New profile ID" or "Account folder", value = value,
				help = profile and "Use lowercase letters, digits and hyphens." or "Enter an absolute path. Adding a folder does not sign you in.", error = err,
				on_change = ui.intent("account_input", {field = profile and "profile" or "dir"})},
			not profile and k.field{key = "input:" .. harness .. "_label", label = "Optional name", value = form.label or "", on_change = ui.intent("account_input", {field = "label"})} or false,
			agy and ui.text{key = "method", "Sign-in method", weight = "medium"} or false,
			agy and k.toolbar{key = "methods", label = "Sign-in method", table.unpack(methods)} or false,
			args.gcp_project and k.field{key = "gcp_project", label = "Google Cloud project", value = args.gcp_project, on_change = ui.intent("account_input", {field = "gcp_project"})} or false,
			args.gcp_location and k.field{key = "gcp_location", label = "Google Cloud location", value = args.gcp_location,
				help = not enterprise and "Both fields are optional. Fill in both to use Application Default Credentials." or nil,
				on_change = ui.intent("account_input", {field = "gcp_location"})} or false,
			actions(profile and "new:agy" or "add:" .. harness, "New account", k.button{key = profile and "create" or "add", label = busy and "Adding…" or profile and "Create profile" or "Add account",
				intent = "primary", loading = busy, disabled = invalid or not value:find("%S"), on_press = not invalid and save or nil})}
	end
	if #list == 0 then rows[#rows + 1] = k.feedback{key = "empty", kind = "empty", label = p.web and "No accounts visible here" or "No accounts found"} end
	local expanded = st.all_accounts or #list <= 5
	for i, a in ipairs(list) do if expanded or i <= 3 then
		local reveal = not p.web and not a.missing and p.allowed.reveal_in_finder ~= false
		local id = harness .. ":" .. a.id
		local mode = form.id == id and form.mode
		local details = {}
		if not p.web and (a.method or "") ~= "" then details[1] = a.method end
		if not p.web and a.models then details[#details + 1] = a.models .. (a.models == 1 and " model" or " models") end
		if not agy and a.can_remove == false then details[#details + 1] = "Your shell’s account · can’t be removed" end
		local auth = not p.web and SIGN_IN[a.sign_in]
		if auth then details[#details + 1] = auth end
		if not p.web and a.missing then details[#details + 1] = "Folder missing" end
		for _, x in ipairs((p.harnesses[harness] or {}).projects or {}) do
			if x.project_id == p.project_id and x.account == a.name then
				details[#details + 1] = x.name .. (x.account_source == "last_used" and " used this last" or " uses this account")
			end
		end
		local menu = ui.intent("account", {id = id, mode = "menu"})
		local extra
		local session = (p.session or 0) > 0 and p.session or nil
		local start = not p.web and not a.missing and p.allowed.new_claude_tab ~= false and p.local_target
			and (p.harnesses[harness] or {}).installed and (session or (p.project_id or 0) > 0)
		local launch = start and ui.intent("launch_account", {account = a.id, harness = harness,
			session = session, project_id = not session and p.project_id or nil}) or nil
		local signin = agy and not p.web and ui.intent("account", {id = id, mode = "login"}) or launch
		if mode == "menu" then
			extra = k.menu{key = "menu", label = "Actions for " .. a.name, on_toggle = cancel,
				k.menu_item{key = "rename:" .. id, label = "Rename", on_press = ui.intent("account", {id = id, mode = "rename", label = a.name})},
				k.menu_item{key = "default:" .. (harness == "claude" and a.id or id), label = "Set as default", desc = "Use for new tabs", disabled = a.is_default or not default,
					on_press = ui.intent("account", {action = deck.act(default_cmd, account_args(harness, a.id))})},
				k.menu_item{key = "signin:" .. id, label = "Sign in…", disabled = not signin, on_press = signin},
				k.menu_item{key = "launch:" .. id, label = "Start a tab with this account", disabled = not start, on_press = launch},
				not agy and k.menu_item{key = "files:" .. id, label = "Open its settings files", disabled = p.web or a.missing,
					on_press = not p.web and ui.intent("files", {group = harness, account = a.id}) or nil} or false,
				k.menu_item{key = "reveal:" .. id, label = "Reveal in Finder", disabled = not reveal,
					on_press = reveal and ui.intent("account", {action = native("account_reveal", {harness = harness, account = a.id})}) or nil},
				a.can_remove and k.menu_item{key = "remove:" .. id, label = "Remove…", intent = "danger", on_press = ui.intent("account", {id = id, mode = "remove"})} or false}
		elseif mode == "login" and agy and not p.web then
			extra = k.toolbar{key = "login", label = "Sign in",
				ui.text{key = "how", "In a pi tab: /antigravity login " .. a.id, wrap = true, w = "grow"},
				k.button{key = "copy", label = "Copy", on_press = native("agy_login_copy", {account = a.id})},
				k.button{key = "close", label = "Done", on_press = cancel}}
		elseif mode == "rename" then
			if form.label ~= a.name then p.dirty = true end
			local save = submit(agy and "rename_antigravity_account" or "rename_claude_account", account_args(harness, a.id, form.label))
			extra = ui.column{key = "rename", gap = 8,
				k.field{key = "input:account:" .. id, label = "Account name", value = form.label, error = err, help = "Leave blank to use the folder name.",
					on_change = ui.intent("account_input", {field = "label"}), on_submit = not busy and save or nil},
				actions("actions", "Rename " .. a.name, k.button{key = "save:" .. id, label = busy and "Saving…" or "Save", loading = busy, intent = "primary", on_press = save})}
		elseif mode == "remove" and a.can_remove then
			local uses = {}
			for _, x in ipairs((p.harnesses[harness] or {}).projects or {}) do
				if x.account_source == "project" and x.account == a.name then
					uses[#uses + 1] = k.list_row{key = "uses:" .. x.project_id, content = ui.text{key = "name", x.name, w = "grow", wrap = true},
						trailing = k.button{key = "reset", label = "Use default", disabled = p.web,
							on_press = not p.web and deck.act("set_project_harness", {harness = harness, project_id = x.project_id, field = "account"}) or nil}}
				end
			end
			extra = ui.column{key = "confirm", gap = 8,
				ui.text{key = "prompt", #uses > 0 and "Choose another account or use the default in these projects first:" or
					"Remove “" .. a.name .. "” from Deckhand? The folder stays in place.", wrap = true},
				#uses > 0 and ui.column{key = "projects", gap = 4, table.unpack(uses)} or false,
				actions("actions", "Remove account", k.button{key = "confirm:" .. id, label = "Remove", intent = "danger", disabled = #uses > 0,
					on_press = #uses == 0 and ui.intent("account", {action = deck.act(agy and "remove_antigravity_account" or "remove_claude_account", account_args(harness, a.id))}) or nil})}
		end
		rows[#rows + 1] = ui.separator{key = "line:" .. id}
		rows[#rows + 1] = ui.column{key = "account:" .. id, gap = 8,
			ui.row{key = "head", w = "grow", gap = 8, align = "center", min_h = 44, on_context = menu,
				ui.column{key = "title", gap = 3, w = "grow",
					ui.text{key = "name", a.name, weight = "medium", wrap = true},
					#details > 0 and ui.text{key = "detail", table.concat(details, " · "), tone = "secondary", wrap = true} or false,
					p.compact and a.is_default and ui.badge{key = "badge:" .. id, "Used for new tabs", tone = "secondary"} or false},
				not p.compact and a.is_default and ui.badge{key = "badge:" .. id, "Used for new tabs", tone = "secondary"} or false,
				k.icon_button{key = "more:" .. id, label = "More actions for " .. a.name, icon = "more", on_press = menu}}, extra or false}
	end end
	if #list > 5 then rows[#rows + 1] = k.button{key = "show-all", label = expanded and "Show fewer" or "Show all (" .. (#list - 3) .. " more)", intent = "quiet", on_press = ui.intent("all_accounts")} end
	rows[#rows + 1] = ui.text{key = "hint", tone = "secondary", wrap = true,
		agy and "Profiles are shared with pi’s Antigravity extension." or harness == "codex" and "Sign in on Codex’s screen in its first tab." or "To sign in, open a tab with the account and use /login."}
	return ui.column{key = "accounts", gap = 8, table.unpack(rows)}
end

local function integrations(p, harness, mcp)
	local rows = {}
	for i, x in ipairs((mcp and p.settings.mcp_servers or p.settings.plugins) or {}) do
		if x.harness == harness then
			local state = mcp and (x.transport or "") or (x.enabled and "Enabled" or "Disabled")
			rows[#rows + 1] = ui.row{key = "item:" .. i, gap = 8, wrap = true,
				ui.text{key = "name", x.name, weight = "medium"}, ui.text{key = "account", x.account or "", tone = "secondary"},
				state ~= "" and ui.badge{key = "state", state, tone = "secondary"} or false,
				mcp and k.button{key = "open", label = "Open settings file", intent = "quiet", disabled = p.web or (x.origin or "") == "",
					on_press = not p.web and (x.origin or "") ~= "" and ui.intent("file", {path = x.origin}) or nil} or false}
		end
	end
	if #rows == 0 then return k.feedback{key = "none", kind = "empty", label = mcp and "No MCP servers configured" or "No plugins configured"} end
	return ui.column{key = "integrations", gap = 8, table.unpack(rows)}
end

-- Atlas's model: the shared model list as a dropdown ("Default": the harness's own).
local function model(p, st, r)
	local options = {{"", "Default", "default"}}
	local listed = (r.value or "") == ""
	for i, m in ipairs(p.choices.models or {}) do
		options[#options + 1] = {m.id, m.id, "model:" .. i}
		listed = listed or m.id == r.value
	end
	if not listed then options[#options + 1] = {r.value, r.value, "model:current"} end -- e.g. provider/id:thinking
	return dropdown(st, "control:" .. r.id, "Model", r.value or "", options, false,
		function(id) return deck.act("set_agent_model", {model = id}) end, 240)
end

local function pairing(p)
	if p.web then return local_only(p) end
	local reply = p.result
	local data = reply.command == "web_pair" and reply.ok and reply.data or {}
	local remaining = p.now and data["until"] and data["until"] - p.now or data.expires_in or 0
	local expiry = data["until"] and string.format(" · %02d:%02d UTC", data["until"] // 3600 % 24, data["until"] // 60 % 60) or ""
	return ui.column{key = "pairing", gap = 8,
		k.button{key = "control:web_pair", label = "Pair a browser", intent = "primary",
			disabled = not p.web_access.listening, on_press = deck.act("web_pair", {})},
		data.code and remaining > 0 and k.card{key = "code",
			ui.text{key = "title", "One-time pairing code", weight = "medium"},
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

local LABEL = {claude_skip_permissions = "Skip permission prompts in new tabs", claude_usage_statusline = "Show plan usage in the status line",
	claude_usage_background = "Check plan usage in the background", claude_mcp = "MCP servers · managed by Claude Code",
	claude_plugins = "Plugins · managed by Claude Code", codex_plugins = "Plugins · managed by Codex"}
local function setting_label(r)
	if LABEL[r.id] then return LABEL[r.id] end
	if r.command == "set_harness_flags" then return "Launch options" end
	if r.id == "jobs_paused" then return "Pause all schedules" end
	if r.id == "appearance" then return "Color mode" end
	return (r.label:gsub("…$", ""))
end

local function control(p, st, r)
	local id, cmd = r.id, r.command
	local locked = p.web and r.this_mac_only or r.section == "agents" and (p.web or p.allowed[cmd] == false)
	if cmd == "set_remote_machines" or cmd == "set_machines_reachable" then locked = p.web or p.allowed[cmd] == false end
	if cmd == "set_atlas_learns" or cmd == "set_prompt_recall" then
		locked = not p.allowed[cmd] or (id == "prompt_recall_enabled" and not p.memory)
	end
	local key = "control:" .. id
	local harness = id:match("^(%w+)_")
	if r.kind == "switch" then
		local on, two = r.value == true, SWITCH_COMMANDS[cmd]
		local act = two and deck.act(on and two.off or two.on, {}) or deck.act(cmd, SWITCH_ARGS[cmd] and SWITCH_ARGS[cmd](r, not on) or {on = not on})
		return ui.toggle{key = key, label = setting_label(r), clip = true, w = 44, on = on, disabled = locked, on_toggle = act}
	elseif r.kind == "choice" then
		-- Two to four choices: a segmented control. More (the looks): a dropdown.
		local options = {}
		for i, c in ipairs(r.choices or {}) do
			local value = c.action:match("^[^_]+_(.+)$")
			options[#options + 1] = {value, c.name, id == "look" and "look:" .. value or "choice:" .. i}
		end
		local function pick(v) return deck.act(cmd, {[CHOICE_ARG[cmd]] = v}) end
		if #options <= 4 and id ~= "look" then
			return k.segmented{key = key, label = setting_label(r), value = r.value, options = options, disabled = locked, wrap = true, action = pick}
		end
		return dropdown(st, key, setting_label(r), r.value, options, locked, pick, 200)
	elseif r.kind == "stepper" then
		local v = tonumber(r.value) or 0
		return ui.row{key = key, gap = 8, align = "center",
			k.button{key = "less", label = "−", disabled = locked or v == 0, on_press = deck.act(cmd, {pt = v <= TERM_MIN and 0 or math.min(v - 1, TERM_MAX)})},
			ui.text{key = "value", v == 0 and "Default" or (v .. " pt")},
			k.button{key = "more", label = "+", disabled = locked or v >= TERM_MAX, on_press = deck.act(cmd, {pt = v < TERM_MIN and TERM_MIN or math.min(v + 1, TERM_MAX)})}}
	elseif cmd == "set_harness_flags" then
		local value = (p.flags or {})[harness] or ""
		if not locked and (st.highlight == id or st.edit == id) then
			return save_field(p, st, id, "Launch options", value, cmd, "flags", {harness = harness})
		end
		local count = (p.harnesses[harness] or {}).flag_count or 0
		return ui.row{key = key, gap = 8, align = "center",
			ui.text{key = "value", value ~= "" and value or count .. (count == 1 and " option" or " options"), w = "grow", elide = "middle", fg = "text_secondary"},
			k.button{key = "edit:" .. id, label = "Edit", disabled = locked, on_press = not locked and ui.intent("edit", {id = id}) or nil}}
	elseif cmd == "set_permission_level" then
		return permission_level_control(p, st, r)
	elseif id == "confirm_policy" or id == "confirm_close" then
		if p.web and id == "confirm_policy" then return local_only(p) end
		return rules(p, id == "confirm_close")
	elseif id == "notify_grid" then return notifications(p, st)
	elseif id == "agent_name" then return save_field(p, st, id, "Atlas", p.settings.agent_name, cmd, "name")
	elseif id == "atlas_model" then return model(p, st, r)
	elseif id == "memory_fts_retention_days" then
		local options = {}
		for _, v in ipairs(p.choices.memory_fts_retention or {}) do options[#options + 1] = {v, choice_label(v), id .. ":" .. v} end
		return dropdown(st, "choices:" .. id, "Keep search history", p.settings.memory_fts_retention, options, p.web,
			function(v) return deck.act(cmd, {days = v}) end, 160)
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
	elseif id:match("_plugins$") then return integrations(p, harness, false)
	elseif id == "claude_mcp" then return integrations(p, harness, true)
	elseif id == "setup" then return k.button{key = key, label = "Set up…", on_press = p.web and ui.intent("setup_preview") or native("setup")}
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
		if sid == "instructions" or PAGE[sid].parent == "harnesses" and PAGE[sid].icon then return "Global + " .. p.project end
	end
	return PAGE[PAGE[sid].parent or sid].scope or "This Mac"
end

-- Controls too large to sit beside their label go under it (full width).
local STACKED = {notify_grid = true, permission_level = true, confirm_policy = true, confirm_close = true, machines = true, web_devices = true, web_pair = true,
	claude_mcp = true, claude_plugins = true, codex_plugins = true}
local function stacked(p, st, r)
	if p.compact then return r.kind ~= "switch" end
	if STACKED[r.id] then return true end
	if r.id == "job_limits" then return st.limits end
	if r.id == "machine_add" then return st.adding or st.highlight == r.id end
	return false
end

-- One setting (kit.setting's shape, with the registry's stable keys): the label and at most one
-- line of description on the left, the control on the right, or under them when it is large.
-- The scope as a sentence ("Applies to all projects · showing Harbor"), named once in the header.
local function scope_sentence(p, sid, searching)
	local where = searching and "All scopes" or scope(p, sid)
	-- Only a project name can be long enough to elide; the fixed words never are.
	local function strong(i, text, long) return ui.text{key = "scope:" .. i, text, weight = "medium", clip = long, elide = long and "end" or nil, max_w = long and 220 or nil} end
	local parts
	if searching then parts = {"Searching", strong(1, "every page")}
	elseif where == "This Mac" then parts = {"Applies on", strong(1, "this Mac")}
	elseif where == "Global" then parts = {"Applies to", strong(1, "all projects")}
	else parts = {"Applies to", strong(1, "all projects"), "· showing", strong(2, p.project, true)} end
	return k.scope{key = "scope", label = "Scope: " .. where, parts = parts}
end

local function row(p, st, r, search)
	local sid = place(r)
	local below = not search and stacked(p, st, r)
	local highlighted = st.highlight == r.id
	local jump = search and ui.intent("section", {id = sid, highlight = r.id, shown = p.shown, direct = p.start ~= nil, inventory = p.inventory}) or nil
	local hint = (r.hint or "") ~= "" and (search or r.command ~= "set_harness_flags") and (r.id == "claude_usage_background" and "Starts claude briefly; never sends a prompt." or r.hint) or nil
	local head = N(ui.column, {key = "head", gap = 3, w = "grow", min_w = not below and 200 or nil, on_press = jump},
		N(ui.row, {key = "title", gap = 6, wrap = true, align = "center"},
			ui.text{key = "label", setting_label(r), wrap = true},
			(r.badge or "") ~= "" and ui.badge{key = "applies", r.badge, tone = "secondary"},
			(r.this_mac_only or p.web and (ACTION_LABELS[r.id] or r.id == "setup" or r.id == "subfolders")) and not WEB_ACTIONS[r.id] and (search or p.web and r.section ~= "agents") and local_only(p)),
		r.id == "prompt_recall_enabled" and not p.memory and ui.text{key = "recall-hint", "Turn on Agent memory to use prompt recall.", size = "caption", tone = "waiting", wrap = true},
		search and ui.text{key = "where", PAGE[sid].name .. " · " .. scope(p, sid), size = "caption", fg = "text_secondary"},
		hint and ui.text{key = "hint", hint, size = "caption", fg = "text_secondary", wrap = true},
		not search and ACTION_LABELS[r.id] and type(r.value) == "string" and r.value ~= "" and ui.text{key = "value", r.value, size = "caption", fg = "text_secondary", elide = "middle"})
	local c = (not search or r.kind == "switch") and control(p, st, r)
	if not search and r.id == "shortcuts" and #p.menus > 0 then head = nil end
	return N(below and ui.column or ui.row, {key = "setting:" .. r.id, w = "grow", gap = below and 10 or 16, pad = {10, 16}, min_h = 52,
		align = not below and "center" or nil, wrap = not below and not search or nil, bg = highlighted and "sel" or nil, role = "listitem", label = setting_label(r)},
		head, c, search and k.icon_button{key = "jump:" .. r.id, label = "Open " .. setting_label(r), icon = "chevron_right", on_press = jump})
end

local function subfolder(p, f)
	local previous = f.id == "previous"
	local name = previous and "Old main folder" or title(f.id)
	local detail = previous and "Nothing moved" or (f.custom and "Custom" or "Default")
	return N(p.compact and ui.column or ui.row, {key = "path:" .. f.id, w = "grow", gap = 8, pad = {10, 16, 10, 32}, align = not p.compact and "center" or nil},
		ui.column{key = "head", gap = 3, w = "grow", clip = true,
			ui.row{key = "title", gap = 8, ui.text{key = "name", name}, ui.badge{key = "status", detail, tone = "secondary"}},
			ui.text{key = "path", f.path ~= "" and f.path or "No main folder", size = "caption", fg = "text_secondary", elide = "middle"}},
		N(ui.row, {key = "actions", gap = 8, wrap = true},
			f.reveal and k.button{key = "reveal:" .. f.id, label = "Reveal", on_press = deck.act("reveal_in_finder", {path = f.path})},
			f.custom and k.button{key = "reset:" .. f.id, label = "Reset", on_press = deck.act("set_folder", {kind = f.id, path = ""})},
			not previous and k.button{key = "folder:" .. f.id, label = "Change…",
				on_press = ui.intent("folders", {folder = f.id})}))
end

-- A page of metadata from an explicit local request. Typing only filters the
-- current page; Search files asks the native Settings index for deeper matches.
local function config_files(p, query, filter)
	if p.web then return nil, 0 end
	local reply, searching = p.config, query ~= ""
	local function files(args)
		if filter then args.group, args.account = filter.group, filter.account end
		return native("settings_files", args)
	end
	local data = reply.ok and reply.data or {}
	if data.session ~= p.session or (not searching and data.query ~= "") then data = {} end
	local exact = data.query == query
	local folder = exact and data.folder ~= "" and data.folder or nil
	local page = data.page or 0
	local function request(n)
		return files({query = query, page = n, op = folder and "folder" or nil, path = folder, session = data.session})
	end
	local kids = {N(ui.row, {key = "header", align = "center", gap = 8, wrap = true},
		ui.text{key = "title", "Configuration files", weight = "semibold", w = "grow"},
		folder and k.button{key = "all", label = "‹ Back", fg = "accent", on_press = files({query = query})},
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
				kids[#kids + 1] = ui.text{key = "heading:" .. i, file.group, weight = "semibold", wrap = true, pad = {8, 0, 0, 0}}
				kids[#kids + 1] = group
			else group[#group + 1] = ui.separator{key = "line:" .. i} end
			local browse, create = file.op == "folder", file.op == "create"
			group[#group + 1] = ui.row{key = "file:" .. i, gap = 8, pad = {12, 0}, min_h = 64, align = "center",
				ui.icon{key = "icon", name = browse and "folder" or "file_doc", fg = "accent"},
				N(ui.column, {key = "head", gap = 4, w = "grow"},
					ui.text{key = "name", file.label, weight = "medium", wrap = true},
					ui.text{key = "path", file.display_path or file.path, tone = "secondary", wrap = true},
					(file.detail or "") ~= "" and ui.text{key = "detail", file.detail, tone = "secondary", wrap = true}),
				k.button{key = "config-" .. file.op, label = browse and "Browse ›" or create and "Create" or "Open →",
					disabled = not browse and data.needs_session, on_press = files({op = file.op, path = file.path, session = data.session, query = query})}}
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
		local c = sid == "atlas" and "" or r.command == "set_permission_level" and "Permission level" or r.card or ""
		if not by[c] then by[c] = {}; order[#order + 1] = c end
		local list = by[c]
		if r.id == st.highlight then
			table.insert(list, 1, r)
			for i, name in ipairs(order) do if name == c then table.remove(order, i); break end end
			table.insert(order, 1, c)
		else list[#list + 1] = r end
	end end
	if sid == "safety" and not st.highlight and by["Permission level"] then
		for i, name in ipairs(order) do
			if name == "Permission level" then
				if i > 1 then table.remove(order, i); table.insert(order, 1, "Permission level") end
				break
			end
		end
	end
	local out = {}
	for _, c in ipairs(order) do
		local kids = {key = "card:" .. c, label = c ~= "" and sid ~= "keyboard" and c or nil}
		for _, r in ipairs(by[c]) do
			kids[#kids + 1] = row(p, st, r, false)
			if r.id == "subfolders" and st.folders then
				for _, f in ipairs(p.folders) do if f.id ~= "main" and (f.id ~= "previous" or f.reveal) then
					kids[#kids + 1] = subfolder(p, f)
				end end
			end
		end
		out[#out + 1] = k.group(kids)
	end
	return out
end

local MODES = {inherit = "Nothing extra", append = "Add to shared", replace = "Replace shared"}

-- A row that opens another page: its name, an optional one-line description and a chevron.
local function nav_row(p, key, label, desc, id, harness, pad)
	return ui.button{key = key, label = label, hide_label = true, w = "grow", min_h = desc and 56 or 44, pad = pad or {8, 16}, gap = 12, justify = "start",
		on_press = ui.intent("section", {id = id, shown = p.shown, direct = p.start ~= nil, inventory = p.inventory, filter = harness,
			preview = id == "instructions" and p.preview or nil}),
		ui.column{key = "copy", w = "grow", gap = 3,
			ui.text{key = "name", label, wrap = true},
			desc and ui.text{key = "desc", desc, size = "caption", fg = "text_secondary", wrap = true} or false},
		ui.icon{key = "next", name = "chevron_right", fg = "text_secondary"}}
end
local function link(p, key, label, id, harness)
	return k.button{key = key, label = label, intent = "quiet", icon = "chevron_right",
		on_press = ui.intent("section", {id = id, shown = p.shown, direct = p.start ~= nil, inventory = p.inventory, filter = harness,
			preview = id == "instructions" and p.preview or nil})}
end

local function rules_waiting(p, id)
	local count = 0
	for _, x in ipairs(p.settings.harness_overlays or {}) do
		if x.status == "pending" and (not id or id == x.harness) then count = count + 1 end
	end
	return count
end

local function rules_label(p, id)
	local count = rules_waiting(p, id)
	return "Install rules" .. (count > 0 and " (" .. count .. " waiting)" or "")
end

local function rules_link(p, id)
	return link(p, "sub:overlays", rules_label(p, id), "overlays")
end


-- A harness's install and sign-in state, from Setup's checks when it has them.
local function harness_state(p, id)
	local h, item = p.harnesses[id] or {}, p.checklist[id]
	local state = item and item.state or h.state
	local installed = state ~= "missing" and (item or h.installed)
	local version = item and item.version or h.version or ""
	local label = state == "unchecked" and "Not checked" or not installed and "Not installed" or version ~= "" and "Installed " .. version or "Installed"
	local auth = h.signed_out and "Not signed in"
	for _, a in ipairs(p.settings[id .. "_accounts"] or {}) do
		if not p.web and a.sign_in == "signed_out" then auth = a.name .. ": not signed in"; break end
	end
	local available = p.upgrade[id] and (state == "too_old" and "Update needed" or "Update available")
	return {h = h, item = item, state = state, installed = installed, label = label, auth = auth, available = available}
end

local function summary(p, id)
	local h, accounts, title = p.harnesses[id] or {}, p.settings[id .. "_accounts"] or {}, PAGE[id].name
	local out = {}
	if id == "pi" or id == "copilot" then out[1] = "Signs in inside " .. title
	else
		local n = p.settings[id .. "_accounts"] and #accounts or #(h.accounts or {})
		out[1] = n .. (n == 1 and " account" or " accounts")
		if (h.chosen or "") ~= "" then out[2] = h.chosen .. " for new tabs" end
	end
	local defaults = p.defaults[id] or {}
	if (defaults.model or "") ~= "" then out[#out + 1] = "Model: " .. defaults.model end
	if (defaults.thinking or "") ~= "" then out[#out + 1] = defaults.thinking end
	if MODES[h.instruction_mode] then out[#out + 1] = "Instructions: " .. MODES[h.instruction_mode] end
	if h.global_tools then
		local n = 0
		for _, count in pairs(h.global_tools) do n = n + count end
		out[#out + 1] = n .. (n == 1 and " tool" or " tools")
	end
	return table.concat(out, " · ")
end

-- One entry of the Harnesses list: icon, name, a one-line caption and a mark when it needs
-- attention. Choosing it shows its details beside the list, in place.
local function list_entry(p, id, sid, icon, title, caption, attention)
	local selected = sid == id
	return ui.button{key = "sub:" .. id, label = title, hide_label = true, w = "grow", min_h = 44, pad = {6, 10}, gap = 10, justify = "start",
		selected = selected, bg = selected and "sel" or nil, radius = "radius.md",
		on_press = ui.intent("section", {id = id, shown = p.shown, direct = p.start ~= nil, inventory = p.inventory}),
		ui.icon{key = "icon", name = icon, fg = "text_secondary", w = 16, h = 16},
		ui.column{key = "copy", w = "grow", gap = 1,
			ui.text{key = "name", title, clip = true, elide = "end"},
			ui.text{key = "state", caption, size = "caption", fg = "text_secondary", clip = true, elide = "end"}},
		attention and ui.icon{key = "attention", name = "mark_waiting", fg = "waiting", w = 14, h = 14} or false,
		type(attention) == "string" and ui.tooltip{key = "tip", title .. " · " .. attention} or false}
end

-- The Harnesses list (the master side): each harness with its install state, then Setup
-- templates and Install rules. The selected entry's details fill the rest of the card.
local function master(p, sid, detail)
	local rows = {}
	for _, id in ipairs(HARNESSES) do
		local x = harness_state(p, id)
		rows[#rows + 1] = list_entry(p, id, sid, "harness_" .. id, PAGE[id].name, x.label, x.available or x.auth)
	end
	local waiting = rules_waiting(p)
	return k.master_detail{key = "harness-card", label = "Harnesses", list_w = 212,
		list = ui.column{key = "lists", w = "grow", gap = 0,
			ui.column{key = "harness-list", w = "grow", gap = 2, pad = 6, table.unpack(rows)},
			ui.separator{key = "line:more"},
			ui.column{key = "more", w = "grow", gap = 2, pad = 6,
				list_entry(p, "templates", sid, "file_doc", PAGE.templates.name, "Launch setups"),
				list_entry(p, "overlays", sid, "file_package", PAGE.overlays.name, waiting > 0 and waiting .. " waiting" or "Version pins and installs", waiting > 0)}},
		detail = ui.column{key = "harness-detail", w = "grow", gap = 0, table.unpack(detail)}}
end

local function status(p, id, overview)
	local x, title = harness_state(p, id), PAGE[id].name
	local h, item, installed, state = x.h, x.item, x.installed, x.state
	local controls = ui.row{key = "control:" .. id .. "_status", gap = 8, align = "center", wrap = true,
		ui.text{key = "name", title, size = "title", weight = "medium"},
		k.status{key = "state", state = installed and state ~= "unchecked" and "success" or "unknown", label = x.label},
		x.available and k.status{key = "available", state = "waiting", label = x.available} or false,
		x.auth and k.status{key = "auth", state = "waiting", label = x.auth} or false,
		(h.plan or "") ~= "" and ui.badge{key = "plan", h.plan, tone = "secondary"} or false,
		id == "agy" and item and item.offer and not overview and k.button{key = "install", label = item.offer,
			disabled = p.allowed.install_agy == false, on_press = deck.act("install_agy", {})} or false}
	local offer = overview and id == "agy" and item and item.offer and not installed
	local next_icon = ui.icon{key = "next", name = "chevron_right", fg = "text_secondary"}
	local content = k.list_row{key = overview and "row" or "setting:" .. id .. "_status", label = title, pad = overview and {4, 0} or {16, 16},
		bg = not overview and p.highlight == id .. "_status" and "sel" or nil,
		leading = ui.icon{key = "icon", name = "harness_" .. id, fg = "text_secondary", w = 20, h = 20},
		content = ui.column{key = "copy", gap = 4, w = "grow", controls,
			overview and ui.text{key = "summary", summary(p, id), fg = "text_secondary", wrap = true} or false},
		trailing = not overview and k.icon_button{key = "more", label = "More actions for " .. title, icon = "more", on_press = ui.intent("more")} or
			not offer and next_icon or false}
	if not overview then return content end
	local open = k.button{key = "sub:" .. id, label = title, intent = "quiet", hide_label = true, w = "grow", pad = {6, 4},
		on_press = ui.intent("section", {id = id, shown = p.shown, direct = p.start ~= nil, inventory = p.inventory}), content}
	if offer then
		return ui.row{key = "agy", align = "center", gap = 8, open, k.button{key = "install", label = item.offer,
			disabled = p.allowed.install_agy == false, on_press = deck.act("install_agy", {})}, next_icon}
	end
	return open
end

local function checklist(p)
	return p.web and ui.intent("setup_preview") or deck.act("setup_sheet", {open = true})
end

-- The harness New session lists first (the last one used): the one Harnesses opens to.
local function first_harness(p)
	local id = p.settings.last_harness
	return PAGE[id] and PAGE[id].parent == "harnesses" and PAGE[id].icon and id or "pi"
end

-- Above the Harnesses card: which harness New session lists first, the Setup checklist, and
-- the recovery for unreadable project choices or a reset that can be undone.
local function harness_head(p)
	local undo = p.settings.undo or {}
	local reset = undo.area == "harnesses" and undo.project_id == 0 and (undo.change_id or 0) > 0
	local first = "Listed first in New session: " .. PAGE[first_harness(p)].name .. " (the last one you used)"
	return {
		(p.compact and ui.column or ui.row){key = "harness-summary", gap = 8, align = p.compact and "start" or "center",
			ui.text{key = "title", p.compact and "The coding agents Deckhand starts. " .. first .. "." or first, fg = "text_secondary", wrap = true, w = "grow"},
			k.button{key = "checklist", label = "Setup checklist…", on_press = checklist(p)}},
		(p.settings.project_harnesses_invalid or reset) and ui.use("deckhand.harness", {key = "overview-recovery"}) or false}
end

-- A phone's Harnesses page: the harnesses, then Setup templates and Install rules; each opens
-- its own page. (Wider windows show the list beside the selected entry's details.)
local function overview(p)
	local head = harness_head(p)
	local rows = {}
	for _, id in ipairs(HARNESSES) do
		if #rows > 0 then rows[#rows + 1] = ui.separator{key = "line:" .. id} end
		rows[#rows + 1] = status(p, id, true)
	end
	head[#head + 1] = k.card{key = "overview", gap = 2, pad = {4, 10}, table.unpack(rows)}
	head[#head + 1] = k.card{key = "related", gap = 0, pad = 0, role = "list", label = "Related settings",
		nav_row(p, "sub:templates", PAGE.templates.name, "Ready-made launch setups for each harness.", "templates"),
		ui.separator{key = "line:overlays"},
		nav_row(p, "sub:overlays", rules_label(p), "Version pins and install commands.", "overlays")}
	return head
end

local function harness_page(p, st, id)
	local name, h = PAGE[id].name, p.harnesses[id] or {}
	p.highlight = st.highlight
	if st.files and st.files.group == id and not p.web then
		local files = config_files(p, "", st.files)
		local back_files = k.button{key = "back-files", label = "‹ " .. name, intent = "quiet", on_press = ui.intent("files")}
		if p.compact then return {back_files, files} end
		return {master(p, id, {ui.column{key = "files-pane", w = "grow", gap = 12, pad = {16, 16}, back_files, files}})}
	end
	local header = status(p, id, false)
	local more = st.more and k.menu{key = "more-menu", label = name, on_toggle = ui.intent("more"),
		k.menu_item{key = "checklist", label = "Setup checklist…", on_press = p.web and ui.intent("setup_preview") or ui.intent("more", {action = checklist(p)})},
		id == "pi" and k.menu_item{key = "reload", label = "Reload all pi tabs", on_press = ui.intent("more", {action = deck.act("pi_reload_all", {})})} or false,
		(id == "claude" or id == "codex") and k.menu_item{key = "restart", label = "Restart all " .. name .. " tabs…", on_press = ui.intent("more", {action = deck.act("claude_restart_changed", {harness = id, all = true})})} or false}
	local out = {header, more or false}
	local list = id ~= "pi" and id ~= "copilot"
	local account = list and accounts(p, st, id) or ui.column{key = "accounts", gap = 8,
		k.section{key = "title", label = "Accounts"},
		ui.text{key = "note", id == "pi" and "pi signs in to providers itself: /login in a pi tab." or "Copilot signs in itself, in its first tab.", wrap = true, tone = "secondary"}}
	local account_key = id .. "_accounts"
	local account_card = ui.column{key = list and "setting:" .. account_key or "accounts", w = "grow", gap = 8, pad = {16, 16},
		bg = st.highlight == account_key and "sel" or nil, account}
	local defaults = {k.section{key = "heading", label = "Defaults for new tabs"},
		ui.text{key = "help", "Added before a tab’s own options. Only for tabs you start, never an agent’s.", tone = "secondary", wrap = true},
		p.web and k.feedback{key = "here", kind = "mac", label = "Change defaults", host = p.host} or false,
		ui.use("deckhand.harness", {key = id})}
	local extensions, integrations_rows = {}, {}
	local highlighted
	for _, r in ipairs(p.items) do if place(r) == id and r.kind ~= "status" and r.id ~= account_key then
		local group = r.kind == "list" and integrations_rows or r.ext and r.ext ~= "" and extensions or defaults
		if r.id == st.highlight then highlighted = group end
		local c = row(p, st, r, false)
		if not p.compact then c.pad = {10, 0} end -- the details already inset their sections
		if r.id == st.highlight then table.insert(group, group == defaults and 2 or 1, c) else group[#group + 1] = c end
	end end
	if id == "codex" then
		integrations_rows[#integrations_rows + 1] = ui.column{key = "codex-mcp", gap = 8,
			ui.text{key = "label", "MCP servers · managed by Codex", weight = "medium"}, integrations(p, id, true)}
	end
	if id == "pi" then defaults[#defaults + 1] = link(p, "job-defaults", "pi binary for jobs", "jobs") end
	local tools = {k.section{key = "title", label = "Tools", action = link(p, "library", "Open in Tool library", "tools", id)}}
	if p.web and (id == "claude" or id == "codex") then
		tools[#tools + 1] = k.feedback{key = "here", kind = "mac", host = p.host, label = "Open configuration files"}
	end
	local setups = 0
	for _, x in ipairs(p.templates) do if x.harness == id then setups = setups + 1 end end
	for _, pair in ipairs({{"skills", "Skills"}, {"subagents", "Crew"}, {"prompts", "Prompts"}, {"extensions", "Extensions"}, {"mcp", "MCP servers"}}) do
		local key = pair[1]
		local info, note
		for _, c in ipairs(p.caps) do if c.harness == id and c.kind == key then
			info = ({live = "Applies at once", reload = "Reload to use", restart = "Restart to use"})[c.apply]
			if key == "skills" and (c.note or "") ~= "" then note = c.note end
		end end
		if note then tools[#tools + 1] = ui.text{key = "note", note, wrap = true, tone = "secondary"} end
		if h.global_tools then
			local summary = (h.global_tools[key] or 0) .. " global"
			if h.project_tools then summary = summary .. " · " .. (h.project_tools[key] or 0) .. (p.project ~= "" and " in " .. p.project or " here") end
			tools[#tools + 1] = k.key_value{key = key, label = pair[2], value = summary, stacked = p.compact,
				trailing = info and ui.text{key = "apply", info, tone = "secondary", wrap = true} or nil}
		end
	end
	for _, c in ipairs(integrations_rows) do tools[#tools + 1] = c end
	tools[#tools + 1] = link(p, "sub:templates", "Setups for " .. name .. ": " .. setups, "templates")
	local function panel(key, rows)
		local card = ui.column{key = key, w = "grow", gap = 8, pad = {16, 16}, table.unpack(rows)}
		if highlighted == rows or (key == "tools" and highlighted == integrations_rows) then table.insert(out, 3, card) else out[#out + 1] = card end
	end
	out[#out + 1] = account_card
	panel("defaults", defaults)
	if #extensions > 0 then
		table.insert(extensions, 1, k.section{key = "title", label = "Deckhand’s pi extensions · On for new pi tabs"})
		if p.web then table.insert(extensions, 2, k.feedback{key = "here", kind = "mac", host = p.host, label = "Change extensions"}) end
		panel("extensions", extensions)
	end
	-- The per-project list keeps its own wide rows: under the card on desktop, not in the details.
	-- (While project choices can't be read the list is only their recovery, which heads the page.)
	local projects = (p.compact or not p.settings.project_harnesses_invalid) and ui.use("deckhand.harness", {key = "projects:" .. id}) or false
	if p.compact then out[#out + 1] = projects end
	panel("rules", {k.section{key = "head", label = "Instructions", action = link(p, "open", "Open Instructions", "instructions", id)},
		ui.use("deckhand.instructions", {key = "harness:" .. id})})
	panel("tools", tools)
	panel("install", {k.section{key = "title", label = "Install & updates", action = rules_link(p, id)},
		ui.use("deckhand.setup", {key = "harness:" .. id}), id == "pi" and link(p, "agy", "Antigravity through pi", "agy") or false})
	if id == "pi" or id == "claude" or id == "codex" then
		out[#out + 1] = ui.button{key = "files", label = name .. " configuration files", hide_label = true, w = "grow", min_h = 44, pad = {8, 20}, gap = 12,
			justify = "start", disabled = p.web, on_press = not p.web and ui.intent("files", {group = id}) or nil,
			ui.text{key = "name", name .. " configuration files", w = "grow"}, ui.icon{key = "next", name = "chevron_right", fg = "text_secondary"}}
		if p.web and id == "pi" then out[#out + 1] = k.feedback{key = "files-here", kind = "mac", host = p.host, label = "Open configuration files"} end
	end
	if p.compact then return out end
	-- the details: sections with hairlines between them, beside the harness list
	local detail = {}
	for _, x in ipairs(out) do if x then
		if #detail > 0 and x.key ~= "more-menu" then detail[#detail + 1] = ui.separator{key = "line:" .. tostring(x.key or #detail)} end
		detail[#detail + 1] = x
	end end
	return {master(p, id, detail), projects}
end

local COMPONENT = {overlays = "settings_overlays", tools = "agent_setup", instructions = "instructions", templates = "templates", agent_access = "agent_access",
	edit_ui = "edit_ui"}
local function section(p, sid, st)
	local out = {}
	if sid == "harnesses" then return overview(p) end
	if PAGE[sid].parent == "harnesses" and not p.compact then
		-- One Harnesses page: the list with the selected entry's details beside it.
		out = harness_head(p)
		local body = PAGE[sid].icon and harness_page(p, st, sid) or {master(p, sid, {ui.column{key = sid .. "-pane", w = "grow", gap = 12, pad = {16, 16},
			ui.text{key = "title", PAGE[sid].name, size = "title", weight = "medium"},
			-- (Install rules opens with its own one-line introduction.)
			sid == "templates" and ui.text{key = "purpose", "Ready-made launch setups for each harness.", fg = "text_secondary", wrap = true} or false,
			-- not grow: a growing child of this column may shrink below its content (web flex basis 0)
			-- and run past the card's edge
			ui.use("deckhand." .. COMPONENT[sid], {key = sid})}})}
		for _, c in ipairs(body) do out[#out + 1] = c end
		return out
	end
	if PAGE[sid].parent == "harnesses" and PAGE[sid].icon then return harness_page(p, st, sid) end
	if PURPOSE[sid] then out[1] = ui.text{key = "purpose", PURPOSE[sid], fg = "text_secondary", wrap = true} end
	if COMPONENT[sid] then
		local key = sid == "tools" and (p.alias or (p.compare and "inventory")) or sid
		if st.filter and sid == st.section then
			if sid == "tools" then key = "tools:all:" .. st.filter end
			if sid == "instructions" then key = "instructions:" .. st.filter end
		end
		out[#out + 1] = ui.use("deckhand." .. COMPONENT[sid], {key = key, grow = 1})
		return out
	end
	local links = {}
	for _, page in ipairs(PAGES) do if page.parent == sid then
		links[#links + 1] = nav_row(p, "sub:" .. page.id, page.name, PURPOSE[page.id], page.id)
	end end
	if sid == "updates" then out[#out + 1] = updates(p)
	elseif sid == "mods" and not st.highlight then out[#out + 1] = mods(p, st)
	elseif sid == "atlas" then
		if not p.web and p.session ~= 0 then
			out[#out + 1] = k.group{key = "atlas-prompt", label = "Prompt",
				k.setting{key = "prompt", label = "ATLAS.md", desc = "Atlas's own prompt file.",
					control = k.button{key = "edit", label = "Edit prompt", on_press = ui.intent("edit_prompt")}}}
		end
	elseif sid == "inspector" then
		local widths = {}
		-- the presets, and a width dragged with the splitter in its place among them
		local cur, presets = tostring(math.tointeger(p.width) or p.width), {240, 284, 320, 400, 480}
		if tonumber(cur) then
			local seen = false
			for _, v in ipairs(presets) do seen = seen or v == tonumber(cur) end
			if not seen then presets[#presets + 1] = tonumber(cur); table.sort(presets) end
		end
		for _, n in ipairs(presets) do local v = tostring(n); widths[#widths + 1] = {v, v .. " pt", "width:" .. v} end
		out[#out + 1] = k.group{key = "inspector-layout", label = "Layout",
			k.setting{key = "inspector-show", label = "Show Inspector", desc = "The panel beside your work with session details and tools.",
				control = ui.toggle{key = "show", label = "Show Inspector", on = p.inspector, on_toggle = deck.act("set_layout", {right_open = not p.inspector})}},
			k.setting{key = "inspector-width", label = "Width",
				control = dropdown(st, "choices:width", "Inspector width", cur, widths, false,
					function(v) return deck.act("set_layout", {right_width = tonumber(v)}) end, 140)},
			k.setting{key = "layout", label = "Reset layout", desc = "Show the Inspector at its default width.",
				control = k.button{key = "reset", label = "Reset Inspector layout", on_press = deck.act("set_layout", {right_open = true, right_width = 284})}}}
	end
	local navigation = #links > 0 and k.group{key = "related", label = sid ~= "appearance" and "More" or nil, table.unpack(links)}
	for _, c in ipairs(cards(p, st, sid)) do out[#out + 1] = c end
	if navigation then out[#out + 1] = navigation end
	if sid == "keyboard" and not st.hide_keys then for _, c in ipairs(shortcuts(p)) do out[#out + 1] = c end
	elseif sid == "browser" then
		out[#out + 1] = config_files(p, "")
		out[#out + 1] = k.group{key = "apps", label = "Browser & apps",
			ui.row{key = "browser", w = "grow", gap = 8, pad = {10, 16}, align = "end", input(p, st, "url", "", "Web address"),
				k.button{key = "open", label = "Open browser tab", on_press = deck.act("browser_open", {url = (st.draft.url or "") ~= "" and st.draft.url or "about:blank"})}},
			ui.row{key = "app", w = "grow", gap = 8, pad = {10, 16}, align = "end", input(p, st, "app", "", "Declared app name"),
				k.button{key = "open", label = "Open app tab", disabled = (st.draft.app or "") == "", on_press = deck.act("new_app_tab", {name = st.draft.app})}}}
	elseif sid == "mods" and st.highlight then out[#out + 1] = mods(p, st)
	elseif sid == "machines" and #p.items == 0 then out[#out + 1] = machines(p, st) end
	return out
end

-- kit.group's rows as a list (search results: each row is a listitem).
local function listed(group, label)
	for _, c in pairs(group) do if type(c) == "table" and c.key == "rows" then c.role, c.label = "list", label end end
	return group
end

local function results(p, st)
	local words, secs, rows = split(st.query), {}, {}
	for _, s in ipairs(PAGES) do if matches(words, s.name, s.id, s.words or "") then
		secs[#secs + 1] = k.button{key = "goto:" .. s.id, label = s.name, icon = s.icon, on_press = ui.intent("section", {id = s.id, shown = p.shown, direct = p.start ~= nil, inventory = p.inventory, preview = s.id == "instructions" and p.preview or nil})}
	end end
	for _, r in ipairs(p.items) do
		if matches(words, r.label, setting_label(r), r.hint or "", r.keywords or "", r.card or "", PAGE[place(r)].name) then rows[#rows + 1] = row(p, st, r, true) end
	end
	local files, count = config_files(p, st.query)
	local found = #rows
	rows.key = "matches"
	return N(ui.column, {key = "results", gap = 16, role = "region", label = "Search results"},
		ui.text{key = "count", found .. " of " .. p.count .. " settings", fg = "text_secondary", live = "polite"},
		#secs > 0 and ui.row{key = "sections", gap = 4, wrap = true, table.unpack(secs)},
		found > 0 and listed(k.group(rows), "Matching settings"),
		(found == 0 and #secs == 0 and count == 0) and k.feedback{key = "none", kind = "no_matches", label = "No matching settings", detail = "Try “theme”, “model” or “prompt”.", action = k.button{key = "clear", label = "Clear search", on_press = ui.intent("search")}}, files)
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
	-- Beside the rail, Harnesses is one page: it opens on the entry chosen since Settings opened,
	-- else the harness New session lists first. Choosing another entry changes the details in place.
	if sec == "harnesses" and not compact then sec = PAGE[st.harness] and st.harness or first_harness(p) end
	local parent = PAGE[sec].parent
	local inplace = not compact and parent == "harnesses"
	-- The Harnesses entry on screen, however it got there (a click, a deep link, a saved page):
	-- every section intent carries it, so Harnesses keeps showing it while Settings is open.
	p.shown = inplace and sec or nil
	local searching, rail = st.query:find("%S") ~= nil, {}
	local list = compact and not st.picked and not p.start and not searching
	if not compact or list then
		for _, s in ipairs(PAGES) do if not s.parent then
			if s.group then rail[#rail + 1] = ui.text{key = "group:" .. s.id, s.group, pad = {12, 8, 4, 8}, size = "caption", fg = "text_secondary"} end
			local active = not searching and (parent or sec) == s.id
			rail[#rail + 1] = ui.tab{key = "section:" .. s.id, icon = s.icon, w = "grow", min_h = compact and 44 or 32, pad = {4, 8}, radius = "radius.md",
				label = s.name, active = active, bg = active and "sel" or nil, fg = "text",
				on_press = ui.intent("section", {id = s.id, shown = p.shown, direct = p.start ~= nil, inventory = p.inventory, preview = s.id == "instructions" and p.preview or nil}),
				s.id == "harnesses" and p.updates_count > 0 and ui.badge{key = "updates", p.updates_count .. (p.updates_count == 1 and " update" or " updates"), tone = "waiting"} or false,
				s.id == "harnesses" and ui.tooltip{key = "tip", "Harnesses"} or false}
		end end
	end
	p.dirty = false
	local body = list and rail or (searching and {results(p, st)} or section(p, sec, st))
	local close = ui.intent("close", {inventory = p.inventory, compare = p.compare})
	local editing = not searching and parent == "harnesses" and account_form(st, p.reply).id
	-- A Harnesses entry beside the rail is not a subpage: × and Esc close Settings.
	local back = ui.intent("back", {compact = compact, parent = not inplace and parent or nil, direct = p.start ~= nil, inventory = p.inventory, compare = p.compare})
	local navigate = parent == "harnesses" and not inplace and back
	if st.files then back = ui.intent("files")
	elseif st.more then back = ui.intent("more")
	elseif editing then back = ui.intent("account")
	elseif not searching and st.edit then back = ui.intent("edit")
	elseif not searching and st.limits then back = ui.intent("limits") end
	local library = sec == "tools" and not searching and not list
	local content = library and ui.column or ui.scroll
	-- One reading column: every page child is capped and centred (the harness list and its
	-- details share a wider card; the Tool library keeps its own full-width layout).
	local wide = not searching and inplace
	if not compact and not library then
		local cap = wide and 960 or 760
		for _, c in ipairs(body) do if type(c) == "table" then c.w, c.max_w = c.w or "grow", c.max_w or cap end end
	end
	local crumb = list and "Settings" or searching and "Search" or PAGE[sec].name
	if not compact and not list then crumb = "Settings / " .. (parent and not searching and PAGE[parent].name .. " / " or "") .. crumb end
	local done = k.button{key = "done", label = "Return to " .. p.origin, intent = "quiet", icon = "arrow_left", justify = "start", w = "grow", clip = true,
		fg = "text_secondary", on_press = close}
	if compact then done = k.button{key = "done", label = "Done", intent = "quiet", on_press = close, ui.tooltip{key = "tip", "Return to " .. p.origin}} end
	return ui.dialog{key = "settings", label = "Settings", modal = true, gap = 0, pad = 1, w = "grow", max_w = not compact and (library and 1240 or 1160) or nil,
		max_h = not compact and 880 or nil,
		grow = 1, bg = "bg_overlay", radius = "radius.xl", role = "dialog", on_toggle = back,
		dismiss = not p.dirty and not (p.adopting == sec and not list and not searching),
		ui.row{key = "header", gap = 12, align = "center", pad = {8, 56, 8, 16}, min_h = 48,
			(searching or (not list and (parent and not inplace or compact))) and k.button{key = "back", label = searching and "‹ Back" or (parent and "‹ " .. PAGE[parent].name or "‹ Settings"), intent = "quiet", dense = true, on_press = navigate or back} or false,
			ui.text{key = "breadcrumb", crumb, role = "heading", weight = "medium", w = "grow", clip = true, elide = "end"},
			not compact and not list and scope_sentence(p, sec, searching) or false,
			compact and done or false},
		ui.separator{key = "top"},
		compact and not list and ui.row{key = "scope-line", pad = {8, 12, 0, 12}, scope_sentence(p, sec, searching)} or false,
		compact and (list or searching) and ui.column{key = "nav", pad = {8, 12, 0, 12}, search(st)} or false,
		ui.row{key = "body", grow = 1, gap = 0, align = "stretch",
			not compact and ui.column{key = "nav", w = 208, pad = 12, gap = 2, bg = "bg_sidebar",
				search(st), ui.scroll{key = "rail", grow = 1, gap = 2, role = "tablist", label = "Settings sections", table.unpack(rail)},
				ui.separator{key = "done_line"}, done} or false,
			not compact and ui.separator{key = "rail_line"} or false,
			content{key = "content", grow = 1, pad = compact and 12 or wide and {20, 16} or {24, 32}, gap = 24, align = not compact and not library and "center" or nil,
				role = "main", label = PAGE[sec].name, table.unpack(body)}}}
end

local function close_settings(st, a)
	st.picked, st.query, st.draft, st.account, st.folders, st.harness, st.confirm_overrides = false, "", {}, nil, false, nil, false
	if a.inventory then deck.actions.dispatch(deck.act("set_left_tab", {tab = "sessions", keep_layout = true})) end
	if not a.compare then deck.actions.dispatch(deck.act("set_focus", {widget = ""})) end
end

return ui.component{
	id = "deckhand.settings",
	state = {schema = 1, defaults = {section = "instructions", query = "", picked = false, folders = false, confirm_overrides = false, page_for = 0, port = "", draft = {}}, persist = {"section"}, retain = {"query", "picked", "highlight", "draft", "account", "edit", "adding", "limits", "filter", "all_accounts", "harness", "confirm_overrides"}},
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
		local local_target = (status.machine or 0) == 0 and not (v.tabs or {}).files_only and not status.workspace
		for _, x in ipairs((v.sessions or {}).open or {}) do
			if x.id == status.current_session then
				local_target = local_target and (x.machine or 0) == 0 and not x.missing and not x.home
				if (x.title or "") ~= "" then origin = origin .. " / " .. x.title end
			end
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
		if target == "skills" or target == "crew" or target == "edit_ui" or target == "overlays" or target == "safety" then start = target end
		local inventory = status.left_tab == "inventory"
		local harnesses, checklist, upgrade, updates_count = {}, {}, {}, 0
		for _, item in ipairs((w.setup or {}).agents or {}) do if item.kind == "harness" then checklist[item.id] = item end end
		for _, h in ipairs(s.harnesses or {}) do
			harnesses[h.id] = h
			local item = checklist[h.id] or h
			if h.update_available or item.state == "too_old" or item.action == "update" or (item.offer and item.state ~= "missing") then
				upgrade[h.id], updates_count = true, updates_count + 1
			end
		end
		return {inventory = inventory, compare = inventory and ((status.focus_widget or "") == "" or status.focus_widget == "atlas"),
			preview = (status.allowed or {}).instruction_plan ~= false and ((t.project or {}).id or 0), start = start, target = target, direct = status.focus_target ~= nil, host = status.host_name or "Deckhand host", allowed = status.allowed or {},
			memory = (s.safety or {}).atlas_learns, project = project, project_id = (t.project or {}).id, origin = origin, compact = (v.client or {}).profile == "compact", folders = w.folders or {},
			harnesses = harnesses, checklist = checklist, upgrade = upgrade, updates_count = updates_count, defaults = w.flag_defaults or {}, local_target = local_target,
			caps = t.caps or {}, templates = (t.templates or {}).items or {}, session = status.current_session, config = w.last_result and w.last_result.command == "settings_files" and w.last_result or {},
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
		-- Open Mods page →: Settings closes, the Mods page opens
		mods_page = function()
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			deck.actions.dispatch(deck.act("set_left_tab", {tab = "mods", keep_layout = true}))
		end,
		setup_preview = function(st) st.setup_preview, st.more = not st.setup_preview, false end,
		show_jobs = function()
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			deck.actions.dispatch(deck.act("set_left_tab", {tab = "jobs"}))
		end,
		edit_prompt = function()
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			deck.actions.dispatch(native("agent_prompt"))
		end,
		more = function(st, a)
			st.more = not a.action and not st.more
			if a.action then deck.actions.dispatch(a.action) end
		end,
		all_accounts = function(st) st.all_accounts = not st.all_accounts end,
		launch_account = function(st, a)
			st.account = nil
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			deck.actions.dispatch(deck.act("new_claude_tab", a))
		end,
		file = function(_, a)
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			deck.actions.dispatch(deck.act("open_file", {path = a.path}))
		end,
		files = function(st, a)
			st.files, st.account = a.group and a or nil, nil
			if a.group then deck.actions.dispatch(native("settings_files", a)) end
		end,
		keys = function(st) st.hide_keys = not st.hide_keys end,
		confirm_overrides = function(st) st.confirm_overrides = not st.confirm_overrides end,
		folders = function(st, a)
			st.folders = not st.folders
			if a.folder then deck.actions.dispatch(native("folder_change", {folder = a.folder})) end
		end,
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
			if a.field == "method" and a.value ~= "oauth-business" and a.value ~= "agent-platform" then
				st.account.gcp_project, st.account.gcp_location = nil, nil
			end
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
			st.account, st.restart, st.edit, st.limits, st.adding = nil, nil, nil, nil, nil
			st.all_accounts, st.more, st.filter, st.files = nil, nil, a.filter, nil
			st.section, st.query, st.picked, st.highlight, st.choose, st.folders, st.confirm_overrides = a.id, "", true, a.highlight, nil, false, false
			if PAGE[a.id] and PAGE[a.id].parent == "harnesses" then st.harness = a.id
			elseif PAGE[a.shown] then st.harness = a.shown end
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
		choose = function(st, a)
			st.choose = a.id ~= st.choose and a.id or nil
			if a.action then deck.actions.dispatch(a.action) end
		end,
		close = close_settings,
		back = function(st, a)
			if st.choose then st.choose = nil -- an open dropdown first
			elseif st.query ~= "" then st.query = ""
			elseif a.inventory then close_settings(st, a)
			elseif a.parent or (a.compact and (st.picked or a.direct)) then
				st.account, st.more, st.filter, st.all_accounts, st.files = nil, nil, nil, nil, nil
				st.picked, st.section, st.highlight, st.choose = a.parent ~= nil, a.parent or st.section, nil, nil
				if a.direct then deck.actions.dispatch(deck.act("set_focus", {widget = "settings"})) end
			else
				st.harness = nil
				deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			end
		end,
	},
}
