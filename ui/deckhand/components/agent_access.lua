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
local STATE_TONES = {active = "done", paused = "waiting", suspended_breaker = "error", expired = "muted", revoked = "muted"}
local DURATION_NAMES = {once = "Once", session = "This session", until_revoked = "Until revoked"}
local HARNESS_NAMES = {pi = "pi", claude = "Claude Code", codex = "Codex", agy = "Antigravity", copilot = "Copilot"}

-- The sandbox has no OS clock. Convert Unix seconds to a UTC civil date using
-- March-based years, so leap day falls at the end of each 400-year cycle.
local function when(ts)
	if (ts or 0) == 0 then return "Never" end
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
local function capabilities(g)
	local chips = {}
	for _, a in ipairs(g.actions or {}) do
		chips[#chips + 1] = ui.badge{key = "cap:" .. a, ACTION_NAMES[a] or a, tone = ELEVATED[a] and "waiting" or "secondary"}
	end
	return ui.row{key = "what", gap = 5, align = "center", wrap = true,
		ui.text{key = "label", "May change", tone = "secondary"}, table.unpack(chips)}
end

local function history(p, g)
	local kids = {}
	for _, grp in ipairs(p.groups) do
		if grp.grant == g.id then
			local tg = grp.target or {}
			kids[#kids + 1] = ui.row{key = "group:" .. grp.id, gap = 6, align = "center", wrap = true,
				ui.text{key = "what", grp.commits .. " save" .. (grp.commits == 1 and "" or "s") .. " to " .. tg.kind .. " " .. (tg.label or ""), wrap = true},
				ui.badge{key = "state", grp.state, tone = grp.state == "open" and "running" or "muted"},
				ui.spacer{key = "gap", grow = 1},
				ui.button{key = "undo", h = 27, pad = {0, 8}, fg = "hi", bg = "selected", label = "Undo group", on_press = deck.act("grant_undo_group", {group = grp.id})},
			}
		end
	end
	if #kids == 0 then return nil end
	return ui.column{key = "history", gap = 5, pad = {8, 10}, bg = "rail", radius = "radius.md", role = "list", label = "History",
		ui.text{key = "title", "Grant history", weight = "semibold", tone = "secondary"}, table.unpack(kids)}
end

local function grant_card(p, st, g)
	local narrowing = st.narrow == g.id
	local live = g.state ~= "expired"
	local narrow
	if narrowing then
		local kids = {}
		for _, a in ipairs(g.actions or {}) do
			local keep = {}
			for _, b in ipairs(g.actions) do if b ~= a then keep[#keep + 1] = b end end
			kids[#kids + 1] = ui.button{key = "drop:" .. a, h = 27, pad = {0, 8}, label = "Drop " .. (ACTION_NAMES[a] or a), disabled = #keep == 0,
				on_press = deck.act("grant_narrow", {id = g.id, actions = keep})}
		end
		narrow = ui.row{key = "narrow", gap = 4, wrap = true, table.unpack(kids)}
	end
	return N(ui.column, {key = "grant:" .. g.id, gap = 8, pad = {10, 12}, bg = "pop", border = "line", radius = "radius.md", role = "group",
		label = (HARNESS_NAMES[g.harness] or g.harness) .. " · " .. g.profile},
		N(ui.row, {key = "who", gap = 6, align = "center", wrap = true},
			ui.text{key = "agent", (HARNESS_NAMES[g.harness] or g.harness) .. " · " .. g.profile, weight = "semibold"},
			ui.badge{key = "state", STATE_NAMES[g.state] or g.state, tone = STATE_TONES[g.state] or "muted", live = "polite"},
			ui.badge{key = "duration", DURATION_NAMES[g.duration] or g.duration, tone = "secondary"}),
		g.state == "suspended_breaker" and ui.text{key = "breaker",
			"Suspended: too many of this agent's changes were undone. Only this access stopped.", tone = "error", wrap = true, role = "alert"},
		capabilities(g),
		ui.row{key = "scope", wrap = true, gap = 6,
			ui.badge{key = "target", #(g.targets or {}) == 1 and g.targets[1].kind or "Multiple targets", tone = "accent"},
			ui.text{key = "where", "Where: " .. targets(g), tone = "secondary", wrap = true}},
		ui.text{key = "used", "Last use: " .. when(g.last_used_ts), tone = "muted"},
		(g.ended or "") ~= "" and ui.text{key = "ended", g.ended, tone = "muted", wrap = true},
		N(ui.row, {key = "actions", gap = 4, justify = "end", wrap = true},
			live and g.state == "active" and ui.button{key = "pause", h = 27, pad = {0, 8}, label = "Pause", on_press = deck.act("grant_pause", {id = g.id})},
			live and (g.state == "paused" or g.state == "suspended_breaker") and ui.button{key = "resume", h = 27, pad = {0, 8}, label = "Resume", fg = "hi", bg = "sel", on_press = deck.act("grant_resume", {id = g.id})},
			live and #(g.actions or {}) > 1 and ui.button{key = "narrow", h = 27, pad = {0, 8}, label = narrowing and "Done" or "Narrow…", on_press = ui.intent("narrow", {id = g.id})},
			ui.button{key = "revoke", h = 27, pad = {0, 8}, label = "Revoke", tone = "error", on_press = deck.act("grant_revoke", {id = g.id})}),
		narrow,
		history(p, g))
end

-- a new grant: one agent profile, the chosen actions, one project, until revoked
local function create(p, st)
	local chosen = {}
	local kids = {}
	for _, a in ipairs(ACTIONS) do
		local on = st.pick[a] == true
		if on then chosen[#chosen + 1] = a end
		kids[#kids + 1] = ui.toggle{key = "action:" .. a, label = ACTION_NAMES[a], on = on, on_toggle = ui.intent("pick", {action = a})}
	end
	local hs = {}
	for _, h in ipairs({"pi", "claude", "codex", "agy", "copilot"}) do
		hs[#hs + 1] = ui.tab{key = "h:" .. h, h = 27, pad = {0, 8}, label = HARNESS_NAMES[h], active = st.harness == h, bg = st.harness == h and "sel" or nil, on_press = ui.intent("harness", {id = h})}
	end
	local target = p.project and ("project:" .. p.project.id) or nil
	return N(ui.column, {key = "create", gap = 8, pad = {10, 12}, bg = "pop", border = "line", radius = "radius.md", role = "group", label = "New grant"},
		ui.text{key = "title", "Let an agent change things here without asking", weight = "semibold", wrap = true},
		ui.row{key = "harness", label = "Harness", role = "tablist", nav = "horizontal", gap = 3, wrap = true, table.unpack(hs)},
		ui.row{key = "actions", gap = 10, wrap = true, table.unpack(kids)},
		ui.text{key = "where", target and ("Where: " .. (p.project.label ~= "" and p.project.label or "this project")) or "Open a project first: a grant names its targets", tone = "muted", wrap = true},
		ui.row{key = "buttons", gap = 4, wrap = true, justify = "end",
			ui.button{key = "grant", h = 27, pad = {0, 8}, label = "Grant until revoked", bg = "sel", fg = "hi", disabled = #chosen == 0 or not target,
				on_press = deck.act("grant_create", {harness = st.harness, profile = "default", actions = chosen,
					targets = {target}, duration = "until_revoked", created_from = "ui_action"})},
			ui.button{key = "cancel", h = 27, pad = {0, 8}, label = "Cancel", on_press = ui.intent("create")},
		})
end

local function body(p, st, compact)
	local cards = {}
	for _, g in ipairs(p.grants) do cards[#cards + 1] = grant_card(p, st, g) end
	return N(ui.column, {key = "agent_access", gap = 8, grow = 1, role = "region", label = "Agent access"},
		N(ui.row, {key = "head", gap = 6, align = "center", wrap = true},
			ui.text{key = "title", "Agent access", weight = "semibold"},
			ui.badge{key = "count", #p.grants .. " grant" .. (#p.grants == 1 and "" or "s"), tone = "muted"},
			ui.spacer{key = "gap", grow = 1},
			not st.creating and ui.button{key = "new", h = 27, pad = {0, 8}, label = "New grant…", icon = "plus", bg = "sel", fg = "hi", on_press = ui.intent("create")}),
		(p.error or "") ~= "" and ui.text{key = "error", p.error, tone = "error", wrap = true, role = "alert"},
		#p.propose_only > 0 and ui.text{key = "propose", "Agents only propose in: " .. table.concat(p.propose_only, ", "), tone = "secondary", wrap = true},
		p.web and ui.text{key = "web", "From a browser, only one paired in the last minutes may create or widen a grant.", tone = "muted", wrap = true},
		st.creating and create(p, st),
		#cards == 0 and ui.text{key = "empty", "No agent has standing access. Agents ask, or propose.", tone = "muted", wrap = true},
		table.unpack(cards))
end

return ui.component{
	id = "deckhand.agent_access",
	state = {schema = 1, defaults = {creating = false, narrow = 0, harness = "pi", pick = {}}},
	select = function(v)
		local a = (v.agents or {}).access or {}
		local t = v.tools or {}
		return {
			grants = a.grants or {}, groups = a.groups or {}, propose_only = a.propose_only or {}, error = a.error,
			web = (v.client or {}).platform == "web", project = type(t.project) == "table" and t.project or nil,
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
