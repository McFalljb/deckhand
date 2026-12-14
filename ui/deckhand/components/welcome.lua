-- deckhand.welcome: onboarding and the empty desk (W09 D13; placed by the root when no session
-- shows). Lists the harnesses found installed (never launching one to find out), says which are
-- missing, and starts with one that is ready: a project's new session (pi: new_chat; the
-- others: new_claude_session with their harness), Setup (the first-run sheet), Atlas, or the
-- Bridge to open a folder. Reads deck.view.settings (.harnesses) and deck.view.workspaces.
local NAMES = {pi = "pi", claude = "Claude Code", codex = "Codex", agy = "Antigravity", copilot = "Copilot"}

local function view(p, compact)
	local ready, missing = {}, {}
	for _, h in ipairs(p.harnesses) do
		if h.installed then ready[#ready + 1] = h else missing[#missing + 1] = NAMES[h.id] or h.name end
	end
	local project = p.projects[1]
	local starts = {}
	for _, h in ipairs(ready) do
		local act
		if project ~= nil then
			act = h.id == "pi" and deck.act("new_chat", {project_id = project.id})
				or deck.act("new_claude_session", {project_id = project.id, harness = h.id})
		end
		starts[#starts + 1] = ui.button{key = "start:" .. h.id, label = "Start " .. (NAMES[h.id] or h.name),
			desc = project and ("in " .. ((project.name ~= "" and project.name) or project.label)) or "open a folder first",
			disabled = act == nil, on_press = act}
	end
	return ui.column{key = "welcome", grow = 1, gap = 8, pad = compact and 12 or 24, align = "center", justify = "center", role = "region",
		ui.text{key = "title", "No session open", weight = "semibold", role = "heading"},
		#ready > 0 and ui.row{key = "starts", gap = 6, wrap = true, table.unpack(starts)}
			or ui.text{key = "none_ready", "No coding agent is installed yet: Setup explains what to install", tone = "muted", wrap = true},
		#missing > 0 and ui.text{key = "missing", "Not installed: " .. table.concat(missing, ", "), tone = "muted", wrap = true} or false,
		ui.row{key = "more", gap = 6,
			ui.button{key = "setup", label = "Setup", on_press = deck.act("setup_sheet", {open = true})},
			ui.button{key = "atlas", label = "Atlas", on_press = deck.act("set_home", {open = true})},
		},
	}
end

return ui.component{
	id = "deckhand.welcome",
	select = function(v)
		local se, ws = v.settings or {}, v.workspaces or {}
		local projects = {}
		for _, pr in ipairs(ws.items or {}) do if not pr.missing and (pr.machine or 0) == 0 then projects[#projects + 1] = pr end end
		return {harnesses = se.harnesses or {}, projects = projects}
	end,
	render = function(p) return view(p, false) end,
	compact = function(p) return view(p, true) end,
}
