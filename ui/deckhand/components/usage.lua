-- deckhand.usage: the Usage dashboard (W09; placed by the Bridge's Usage). Every coding-agent
-- account across harnesses (pi, Claude Code, Codex, Antigravity, Copilot): its plan, status, each
-- limit window's share with its length and reset, credits, a reached limit; Refresh reads them
-- all now (refresh_usage: the user's own; each read starts a process). Never an account's
-- folder or hash (deck.view.usage leaves them out). Reads deck.view.usage only.
local SOURCE = {pi = "pi", claude = "Claude Code", codex = "Codex", antigravity = "Antigravity", copilot = "Copilot"}

local function window_name(w)
	local m = w.window_mins or 0
	local label = "Limit"
	if m == 10080 then label = "Weekly"
	elseif m > 0 and m % 1440 == 0 then label = (m // 1440) .. "d window"
	elseif m > 0 and m % 60 == 0 then label = (m // 60) .. "h window"
	elseif m > 0 then label = m .. "m window" end
	if (w.name or "") == "" then return label end
	return m > 0 and (w.name .. " · " .. label) or w.name
end

-- Pure renders have no wall clock. Anchor the duration to this account's last reading.
local function reset(w, read)
	if (read or 0) == 0 or (w.resets_at or 0) <= read then return nil end
	local mins = (w.resets_at - read + 59) // 60
	if mins >= 1440 then return (mins // 1440) .. "d " .. (mins % 1440 // 60) .. "h" end
	if mins >= 60 then return (mins // 60) .. "h " .. (mins % 60) .. "m" end
	return mins .. "m"
end

local function account(i, u, compact)
	local bars = {}
	for j, w in ipairs(u.bars or {}) do
		local tone = not w.known and "muted" or (w.used >= 90 and "error" or (w.used >= 75 and "waiting" or "done"))
		local duration = reset(w, u.read_at)
		bars[#bars + 1] = ui.row{key = "bar:" .. j, gap = 8, pad = {3, 0},
			ui.text{key = "name", window_name(w), w = "grow", clip = true},
			duration and ui.text{key = "reset", "Resets in " .. duration, tone = "muted"} or false,
			ui.badge{key = "used", w.known and (w.used .. "%") or "Unknown", tone = tone},
		}
	end
	local icon = u.source == "antigravity" and "agy" or u.source
	local name = SOURCE[u.source] or u.source
	if (u.label or "") ~= "" and u.label ~= name then name = name .. " · " .. u.label end
	return ui.column{key = "account:" .. i, gap = 7, pad = compact and 9 or 12, bg = "rail", border = "line", radius = "radius.md",
		ui.row{key = "head", gap = 7, wrap = compact,
			ui.icon{key = "icon", name = SOURCE[u.source] and ("harness_" .. icon) or "file_agent", fg = "hi"},
			ui.text{key = "who", name, weight = "semibold", w = "grow", min_w = 90, clip = true},
			(u.plan or "") ~= "" and ui.badge{key = "plan", u.plan, tone = "secondary"} or false,
			u.limit_hit and ui.badge{key = "limit", "Limit reached", tone = "error"} or false,
			u.failed and ui.badge{key = "failed", "Read failed", tone = "error"} or false,
			u.reading and ui.badge{key = "reading", "Reading…", tone = "running"} or false,
		},
		#bars > 0 and ui.separator{key = "line"} or false,
		#bars > 0 and ui.column{key = "bars", gap = 2, table.unpack(bars)} or false,
		(u.credits or "") ~= "" and ui.text{key = "credits", "Credits: " .. u.credits, tone = "muted", wrap = true} or false,
	}
end

local function view(p, compact)
	local rows = {}
	for i, u in ipairs(p.items) do rows[#rows + 1] = account(i, u, compact) end
	return ui.column{key = "usage", gap = 10, w = compact and "grow" or 498, role = "region",
		ui.row{key = "header", gap = 6,
			ui.text{key = "title", "Account limits", weight = "semibold", role = "heading"},
			ui.spacer{key = "gap", w = "grow"},
			ui.button{key = "refresh", label = "Refresh", icon = "refresh", h = 27, fg = "hi", on_press = deck.act("refresh_usage")},
			-- The Bridge supplies its own Close; only close focus-owned dialogs here.
			p.focused and ui.button{key = "close", label = "Close", h = 27, tone = "muted", on_press = deck.act("set_focus", {widget = ""})} or false,
		},
		#rows > 0 and ui.scroll{key = "accounts", max_h = compact and 350 or 436, gap = 8, table.unpack(rows)}
			or ui.text{key = "empty", "No account read yet", tone = "muted", pad = 12},
		#rows > 0 and ui.text{key = "hint", "Usage and reset times as of the last refresh.", tone = "muted"} or false,
	}
end

return ui.component{
	id = "deckhand.usage",
	select = function(v) return {items = (v.usage or {}).items or {}, focused = (v.status or {}).focus_widget == "usage"} end,
	render = function(p) return view(p, false) end,
	compact = function(p) return view(p, true) end,
}
