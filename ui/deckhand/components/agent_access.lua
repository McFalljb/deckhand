-- deckhand.agent_access: Settings › Agent Access (D16). Each grant says Who (the harness and its
-- profile: never a process, never an account digest), What (the actions it allows), Where (its
-- targets), Until when (once, this session, until revoked), its State (Active, Paused, Suspended:
-- the undo-rate breaker stopped only this grant) and its Last use. Pause, Resume, Narrow (to a
-- subset of its actions) and Revoke act on one grant; each history group of an agent's saves
-- under a grant undoes at once (grant_undo_group), and a target changed since the agent's last
-- save is compared, never overwritten. Create a grant here (the local UI, or a browser paired in
-- the last minutes: the core decides); an agent never makes one.
--
-- Reads deck.view.agents.access and deck.view.client only.

local kit = ui.kit
local function N(ctor, props, ...)
	for i = 1, select("#", ...) do
		local c = select(i, ...)
		if c then props[#props + 1] = c end
	end
	return ctor(props)
end

local ACTIONS = {"ui_layout", "theme", "keybinding", "mod_source", "mod_reload", "skill", "subagent", "prompt", "instruction", "tool_setting"}
local ACTION_NAMES = {
	ui_layout = "Layout", theme = "Theme", keybinding = "Keys", mod_source = "Mod source", mod_reload = "Mod reload",
	skill = "Skills", subagent = "Subagents", prompt = "Prompts", instruction = "Instructions", tool_setting = "Tool settings",
}
local STATE_NAMES = {active = "Active", paused = "Paused", suspended_breaker = "Suspended", expired = "Expired", revoked = "Revoked"}
local DURATION_NAMES = {once = "Once", session = "This session", until_revoked = "Until revoked"}
local HARNESS_NAMES = {pi = "pi", claude = "Claude Code", codex = "Codex", agy = "Antigravity", copilot = "Copilot"}

-- The sandbox has no OS clock. Convert Unix seconds to a UTC civil date using
-- March-based years, so leap day falls at the end of each 400-year cycle.
local function when(ts)
	if (ts or 0) == 0 then return "Never" end
	if ts < 86400 then return "Not reported" end
	local days = ts // 86400 + 719468
	local era, day = days // 146097, days % 146097
	local y = (day - day // 1460 + day // 36524 - day // 146096) // 365
	day = day - (365 * y + y // 4 - y // 100)
	local m = (5 * day + 2) // 153
	return string.format("%04d-%02d-%02d · %02d:%02d UTC", era * 400 + y + (m >= 10 and 1 or 0),
		(m + 2) % 12 + 1, day - (153 * m + 2) // 5 + 1, ts // 3600 % 24, ts // 60 % 60)
end

local function targets(g)
	local out = {}
	for _, t in ipairs(g.targets or {}) do out[#out + 1] = t.kind .. " " .. (t.label ~= "" and t.label or t.id) end
	return #out > 0 and table.concat(out, ", ") or "nothing"
end

local ELEVATED = {mod_source = true, mod_reload = true, instruction = true, tool_setting = true}
local STATE_ICONS = {active = "mark_done", paused = "mark_waiting", suspended_breaker = "mark_error", expired = "mark_exited", revoked = "mark_exited"}
local STATE_FG = {active = "done", paused = "waiting", suspended_breaker = "error"}
-- each harness's brand colour (POLISH-V2.md "Colour"); pi's and Claude's logos draw their own
local BRAND = {pi = "running", claude = "warm", codex = "green", agy = "question", copilot = "purple"}

local function capabilities(g)
	local chips = {}
	for _, a in ipairs(g.actions or {}) do
		chips[#chips + 1] = ui.badge{key = "cap:" .. a, ACTION_NAMES[a] or a, tone = ELEVATED[a] and "waiting" or "secondary"}
	end
	return ui.row{key = "what", gap = 4, align = "center", wrap = true,
		ui.text{key = "label", "May change", fg = "text_secondary", size = "caption"}, table.unpack(chips)}
end

-- An agent's saves under this grant, one undoable group per row, in a recessed box under the grant.
local function history(p, g)
	local kids = {}
	for _, grp in ipairs(p.groups) do
		if grp.grant == g.id then
			local tg = grp.target or {}
			if #kids > 0 then kids[#kids + 1] = ui.separator{key = "line:" .. grp.id} end
			kids[#kids + 1] = ui.row{key = "group:" .. grp.id, w = "grow", gap = 8, align = "center", wrap = true, min_h = 36, pad = {4, 0},
				ui.text{key = "what", grp.commits .. " save" .. (grp.commits == 1 and "" or "s") .. " to " .. tg.kind .. " " .. (tg.label or ""), w = "grow", wrap = true},
				ui.badge{key = "state", grp.state, tone = grp.state == "open" and "running" or "muted"},
				kit.button{key = "undo", label = "Undo group", dense = true, on_press = deck.act("grant_undo_group", {group = grp.id})},
			}
		end
	end
	if #kids == 0 then return nil end
	return ui.column{key = "history", w = "grow", gap = 0, pad = {6, 12}, bg = "bg_field", border = "border", radius = "radius.md", role = "list", label = "History",
		ui.text{key = "title", "Grant history", size = "caption", fg = "text_secondary"}, table.unpack(kids)}
end

-- One grant: who and its state on the first line, what it may change and where under it, then its
-- actions, left-aligned under the grant they act on.
local function grant_row(p, st, g, compact)
	local narrowing = st.narrow == g.id
	local live = g.state ~= "expired"
	local who = (HARNESS_NAMES[g.harness] or g.harness) .. " · " .. g.profile
	local narrow
	if narrowing then
		local kids = {}
		for _, a in ipairs(g.actions or {}) do
			local keep = {}
			for _, b in ipairs(g.actions) do if b ~= a then keep[#keep + 1] = b end end
			kids[#kids + 1] = kit.button{key = "drop:" .. a, label = "Drop " .. (ACTION_NAMES[a] or a), dense = true, disabled = #keep == 0,
				on_press = deck.act("grant_narrow", {id = g.id, actions = keep})}
		end
		narrow = ui.row{key = "narrow", gap = 6, wrap = true, align = "center",
			ui.text{key = "hint", "Take away:", fg = "text_secondary"}, table.unpack(kids)}
	end
	local fg = STATE_FG[g.state] or "text_secondary"
	-- the details sit under the name, indented past the icon
	return ui.column{key = "grant:" .. g.id, w = "grow", gap = 8, pad = compact and {10, 8} or {12, 16}, role = "group", label = who,
		N(ui.row, {key = "who", w = "grow", gap = 8, align = "center", wrap = true},
			ui.icon{key = "icon", name = "harness_" .. g.harness, fg = BRAND[g.harness] or "text_secondary", w = 20, h = 20},
			ui.text{key = "agent", who, weight = "medium", w = "grow", min_w = 120, wrap = true},
			ui.row{key = "status", gap = 4, align = "center",
				ui.icon{key = "glyph", name = STATE_ICONS[g.state] or "info", fg = fg},
				ui.text{key = "state", STATE_NAMES[g.state] or g.state, fg = fg, live = "polite"}},
			ui.text{key = "duration", "· " .. (DURATION_NAMES[g.duration] or g.duration), fg = "text_secondary"}),
		N(ui.column, {key = "body", w = "grow", gap = 8, pad = {0, 0, 0, compact and 0 or 28}},
			-- what a suspension stops, and what it leaves working
			g.state == "suspended_breaker" and ui.column{key = "breaker", w = "grow", gap = 2, pad = {8, 10}, bg = "error/10", radius = "radius.md", role = "alert", live = "polite",
				ui.text{key = "message", "Only this grant is suspended", fg = "error", weight = "medium", w = "grow", wrap = true},
				ui.text{key = "detail", "Too many of this agent’s changes were undone. Its other grants and your own edits still work; Resume access to let it change these again.", fg = "text_secondary", size = "caption", w = "grow", wrap = true}},
			capabilities(g),
			ui.text{key = "where", "Where: " .. targets(g), fg = "text_secondary", size = "caption", w = "grow", wrap = true},
			ui.text{key = "used", "Last use: " .. when(g.last_used_ts), fg = "text_secondary", size = "caption"},
			(g.ended or "") ~= "" and ui.text{key = "ended", g.ended, fg = "text_secondary", size = "caption", w = "grow", wrap = true},
			N(kit.toolbar, {key = "actions", label = "Manage access for " .. g.profile, gap = 6},
				live and g.state == "active" and kit.button{key = "pause", label = "Pause access", dense = true, on_press = deck.act("grant_pause", {id = g.id})},
				live and (g.state == "paused" or g.state == "suspended_breaker") and kit.button{key = "resume", label = "Resume access", dense = true, on_press = deck.act("grant_resume", {id = g.id})},
				live and #(g.actions or {}) > 1 and kit.button{key = "narrow", label = narrowing and "Done" or "Narrow…", dense = true, selected = narrowing, on_press = ui.intent("narrow", {id = g.id})},
				kit.button{key = "revoke", label = "Revoke access", intent = "danger", dense = true, on_press = deck.act("grant_revoke", {id = g.id})}),
			narrow,
			history(p, g))}
end

-- a new grant: one agent profile, the chosen actions, one project, until revoked
local function create(p, st, compact)
	local chosen = {}
	local kids = {}
	for _, a in ipairs(ACTIONS) do
		local on = st.pick[a] == true
		if on then chosen[#chosen + 1] = a end
		kids[#kids + 1] = ui.toggle{key = "action:" .. a, label = ACTION_NAMES[a], on = on, on_toggle = ui.intent("pick", {action = a})}
	end
	local hs = {}
	for _, h in ipairs({"pi", "claude", "codex", "agy", "copilot"}) do hs[#hs + 1] = {h, HARNESS_NAMES[h], "h:" .. h} end
	local target = p.project and ("project:" .. p.project.id) or nil
	local pad = compact and {10, 8} or nil
	return kit.group{key = "create", label = "New grant", desc = "Let an agent change things here without asking.",
		kit.setting{key = "harness", label = "Agent", pad = pad,
			control = kit.segmented{key = "harnesses", label = "Harness", value = st.harness, options = hs, wrap = true, action = function(h) return ui.intent("harness", {id = h}) end}},
		ui.column{key = "may", w = "grow", gap = 8, pad = pad or {10, 16},
			ui.text{key = "label", "May change"},
			ui.row{key = "actions", gap = 12, wrap = true, table.unpack(kids)}},
		kit.setting{key = "where", label = "Where", pad = pad,
			desc = target and (p.project.label ~= "" and p.project.label or "This project") or "Open a project first: a grant names its targets",
			control = ui.text{key = "until", "Until revoked", fg = "text_secondary"}},
		footer = kit.toolbar{key = "buttons", label = "New grant actions", justify = "end", w = "grow",
			kit.button{key = "cancel", label = "Cancel", on_press = ui.intent("create")},
			kit.button{key = "grant", label = "Grant until revoked", intent = "primary", disabled = #chosen == 0 or not target,
				on_press = deck.act("grant_create", {harness = st.harness, profile = "default", actions = chosen,
					targets = {target}, duration = "until_revoked", created_from = "ui_action"})}}}
end

local function body(p, st, compact)
	local rows = {}
	for _, g in ipairs(p.grants) do rows[#rows + 1] = grant_row(p, st, g, compact) end
	local notes = (#p.propose_only > 0 or p.web) and N(ui.column, {key = "notes", w = "grow", gap = 2},
		#p.propose_only > 0 and ui.text{key = "propose", "Agents only propose in: " .. table.concat(p.propose_only, ", "), fg = "text_secondary", size = "caption", wrap = true},
		p.web and ui.text{key = "web", "Only a recently paired browser can create or widen a grant.", fg = "text_secondary", size = "caption", wrap = true})
	return N(ui.column, {key = "agent_access", w = "grow", gap = 24, grow = 1, role = "region", label = "Agent access"},
		N(ui.column, {key = "intro", w = "grow", gap = 6},
			N(ui.row, {key = "head", w = "grow", gap = 12, align = "center", wrap = true},
				ui.text{key = "purpose", "Agents with a grant change these things here without asking you first.", fg = "text_secondary", w = "grow", min_w = 200, wrap = true},
				not st.creating and kit.button{key = "new", label = "New grant…", icon = "plus", on_press = ui.intent("create")}),
			notes),
		(p.error or "") ~= "" and kit.feedback{key = "error", kind = "error", label = "Couldn’t load agent access", detail = p.error},
		st.creating and create(p, st, compact),
		#rows > 0 and kit.group{key = "grants", label = "Grants", count = #rows, table.unpack(rows)},
		#rows == 0 and (p.error or "") == "" and kit.empty{key = "empty", label = "No agent has standing access", icon = "mark_permission",
			desc = "Agents must ask before making changes."})
end

return ui.component{
	id = "deckhand.agent_access",
	state = {schema = 1, defaults = {creating = false, narrow = 0, harness = "pi", pick = {}}},
	select = function(v)
		local a = (v.agents or {}).access or {}
		local t = v.tools or {}
		local local_window = v.client.caps.local_window == true
		return {
			grants = a.grants or {}, groups = a.groups or {}, propose_only = a.propose_only or {}, error = a.error,
			web = not local_window, project = type(t.project) == "table" and t.project or nil,
		}
	end,
	render = function(p, st, ctx) return body(p, st, false) end,
	compact = function(p, st, ctx) return body(p, st, true) end,
	intents = {
		create = function(st) st.creating = not st.creating end,
		harness = function(st, a) st.harness = a.id end,
		pick = function(st, a)
			local pick = {}
			for k, v in pairs(st.pick) do pick[k] = v end
			pick[a.action] = not pick[a.action]
			st.pick = pick
		end,
		narrow = function(st, a) st.narrow = st.narrow == a.id and 0 or a.id end,
	},
}
