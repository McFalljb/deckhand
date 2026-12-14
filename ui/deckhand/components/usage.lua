-- deckhand.usage: the Usage dashboard (W09; placed by the Bridge's Usage). Every coding-agent
-- account across harnesses (pi, Claude Code, Codex, Antigravity, Copilot): its plan, status, each
-- limit window's share with its length and reset, credits, a reached limit; Refresh reads them
-- all now (refresh_usage: the user's own; each read starts a process). Never an account's
-- folder or hash (deck.view.usage leaves them out). Reads deck.view.usage only.
local SOURCE = {pi = "pi", claude = "Claude Code", codex = "Codex", antigravity = "Antigravity", copilot = "Copilot"}

local function window_name(w)
	if w.name ~= "" then return w.name end
	local m = w.window_mins or 0
	if m >= 1440 then return (m // 1440) .. "-day limit" end
	if m > 0 then return (m // 60) .. "-hour limit" end
	return "Limit"
end

local function account(i, u, compact)
	local bars = {}
	for j, w in ipairs(u.bars or {}) do
		bars[#bars + 1] = ui.row{key = "bar:" .. j, gap = 6,
			ui.text{key = "name", window_name(w), grow = 1, lines = 1},
			ui.badge{key = "used", w.known and (w.used .. "%") or "not said", tone = (w.known and w.used >= 90) and "error" or "secondary"},
		}
	end
	return ui.column{key = "account:" .. i, gap = 2, pad = 6, bg = "bg_panel", radius = "radius.sm",
		ui.row{key = "head", gap = 6, align = "center",
			ui.text{key = "who", (SOURCE[u.source] or u.source) .. " · " .. u.label, weight = "medium", grow = 1, lines = 1},
			u.plan ~= "" and ui.badge{key = "plan", u.plan, tone = "secondary"} or false,
			u.limit_hit and ui.badge{key = "limit", "limit reached", tone = "error"} or false,
			u.failed and ui.badge{key = "failed", "read failed", tone = "error"} or false,
			u.reading and ui.badge{key = "reading", "reading…", tone = "running"} or false,
		},
		(not compact) and ui.column{key = "bars", gap = 2, table.unpack(bars)} or false,
		(u.credits or "") ~= "" and ui.text{key = "credits", "Credits: " .. u.credits, tone = "muted"} or false,
	}
end

local function view(p, compact)
	local rows = {}
	for i, u in ipairs(p.items) do rows[#rows + 1] = account(i, u, compact) end
	return ui.column{key = "usage", gap = 6, pad = 8, bg = "bg_elevated", border = "line", radius = "radius.md", role = "region",
		ui.row{key = "header", gap = 6, align = "center",
			ui.text{key = "title", "Usage", weight = "semibold", role = "heading"},
			ui.spacer{key = "gap", grow = 1},
			ui.button{key = "refresh", label = "Refresh", on_press = deck.act("refresh_usage")},
		},
		#rows > 0 and ui.column{key = "accounts", gap = 4, table.unpack(rows)} or ui.text{key = "empty", "No account read yet", tone = "muted"},
	}
end

return ui.component{
	id = "deckhand.usage",
	select = function(v) return {items = (v.usage or {}).items or {}} end,
	render = function(p) return view(p, false) end,
	compact = function(p) return view(p, true) end,
}
