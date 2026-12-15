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

-- Pure renders have no wall clock. Show the reported reset in UTC (Unix day zero was Thursday).
local DAYS = {"Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"}
local function reset(at)
	local day = DAYS[at // 86400 % 7 + 1]
	return string.format("Reset %s %02d:%02d UTC", day, at // 3600 % 24, at // 60 % 60)
end

local PERIODS = {{"today", "Today"}, {"week", "7d"}, {"month", "30d"}}
local function amount(x)
	return string.format("%d tokens · $%.2f", x and x.tokens or 0, x and x.cost or 0)
end

local function account(i, u, compact, period)
	local bars = {}
	for j, w in ipairs(u.bars or {}) do
		local known = w.known and not w.passed
		local tone = (not known or u.stale) and "muted" or (w.used >= 95 and "error" or (w.used >= 80 and "waiting" or "done"))
		bars[#bars + 1] = ui.column{key = "bar:" .. j, gap = 4, pad = {3, 0},
			ui.row{key = "label", gap = 8, wrap = compact,
				ui.text{key = "name", window_name(w), w = "grow", clip = true},
				(w.resets_at or 0) > 0 and ui.text{key = "reset", reset(w.resets_at), tone = "muted"} or false,
				ui.badge{key = "used", w.passed and "No new data" or known and (w.used .. "%") or "Unknown", tone = tone}},
			not w.passed and ui.row{key = "track", h = 4, bg = "line", radius = "radius.sm",
				known and w.used > 0 and ui.spacer{key = "fill", h = 4, w = math.min(100, w.used) .. "%", bg = tone, radius = "radius.sm"} or false} or false,
		}
	end
	local models = {}
	for j, m in ipairs(u.models or {}) do
		models[j] = ui.row{key = "model:" .. j, gap = 6, wrap = compact,
			ui.text{key = "name", m.model, w = "grow", tone = "muted", clip = true},
			ui.text{key = "amount", amount(m[period])}}
	end
	local status = u.status == "signed_out" and "Signed out" or u.status == "unknown" and not u.reading and "Not read yet"
	if u.status == "no_limits" then
		status = u.no_limits_why == "other" and "No plan limits" or ("No plan limits (" .. (u.no_limits_why or "API key") .. ")")
	end
	local source = u.source == "codex" and "Codex app-server" or ({status_line = "Claude status line", background = "Background check"})[u.via]
	if (u.also_count or 0) > 0 and source then source = source .. " · " .. (u.also_count + 1) .. " homes" end
	local icon = u.source == "antigravity" and "agy" or u.source
	local name = (u.provider or "") ~= "" and u.provider or SOURCE[u.source] or u.source or "Provider"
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
		(status or source or u.age) and ui.row{key = "info", gap = 8, wrap = compact,
			status and ui.text{key = "status", status} or false,
			source and ui.text{key = "source", source, tone = "muted"} or false,
			u.age and ui.text{key = "age", u.age, tone = "muted"} or false} or false,
		u[period] and (not u.month or u.month.turns ~= 0) and ui.text{key = "subtotal", amount(u[period]), fg = "hi"} or false,
		#models > 0 and ui.column{key = "models", gap = 4, table.unpack(models)} or false,
		#bars > 0 and ui.separator{key = "line"} or false,
		#bars > 0 and ui.column{key = "bars", gap = 2, table.unpack(bars)} or false,
		(u.extra_spend or "") ~= "" and ui.text{key = "extra", u.extra_spend, fg = "warm", wrap = true} or false,
		(u.credits or "") ~= "" and u.credits ~= u.extra_spend and ui.text{key = "credits", "Credits: " .. u.credits, tone = "muted", wrap = true} or false,
	}
end

local function view(p, st, compact)
	local rows, cards = {}, {}
	for i, range in ipairs(PERIODS) do
		local key, active = range[1], st.period == range[1]
		cards[i] = ui.button{key = "period:" .. key, w = "grow", pad = 8, selected = active, bg = active and "sel" or "rail",
			on_press = ui.intent("period", {id = key}), ui.column{key = "card", gap = 4,
				ui.text{key = "label", range[2], fg = active and "hi" or "muted", weight = "semibold"},
				ui.text{key = "total", amount(p.totals[key]), wrap = true}}}
	end
	local split, period = p.breakdown, st.period
	if split then
		local parts = {
			ui.text{key = "heading", "Parent vs Subagents", weight = "semibold"},
			ui.text{key = "parent", "Parent · " .. amount(split.parent[period]), wrap = true},
			ui.text{key = "subagents", "Subagents · " .. amount(split.subagents[period]), wrap = true, fg = "hi"}}
		for i, role in ipairs(split.roles) do
			local runs = role[period .. "_runs"]
			if runs > 0 then
				local duration = role.avg_ms > 0 and string.format(" · avg %.1fs", role.avg_ms / 1000) or ""
				parts[#parts + 1] = ui.column{key = "role:" .. i, gap = 2,
					ui.text{key = "name", role.name .. " · " .. runs .. (runs == 1 and " run" or " runs") .. duration, wrap = true},
					ui.text{key = "amount", amount(role[period]), tone = "muted", wrap = true}}
			end
		end
		rows[1] = ui.column{key = "breakdown", gap = 6, pad = 10, bg = "rail", radius = "radius.md", table.unpack(parts)}
	end
	for i, u in ipairs(p.items) do rows[#rows + 1] = account(i, u, compact, st.period) end
	return ui.column{key = "usage", gap = 10, w = compact and "grow" or 498, role = "region",
		ui.row{key = "header", gap = 6,
			ui.text{key = "caption", "Tokens & cost · USD", w = "grow", weight = "semibold"},
			ui.button{key = "refresh", label = "Refresh", icon = "refresh", h = 27, fg = "hi", on_press = deck.act("refresh_usage")},
			p.focused and ui.button{key = "close", label = "Close", h = 27, tone = "muted", on_press = deck.act("set_focus", {widget = ""})} or false,
		},
		(compact and ui.column or ui.row){key = "periods", gap = 6, table.unpack(cards)},
		#rows > 0 and ui.scroll{key = "accounts", max_h = compact and 350 or 436, gap = 8, table.unpack(rows)}
			or ui.text{key = "empty", "No account read yet", tone = "muted", pad = 12},
		#rows > 0 and ui.text{key = "hint", "Usage and reset times as of the last refresh.", tone = "muted"} or false,
	}
end

return ui.component{
	id = "deckhand.usage",
	state = {schema = 1, defaults = {period = "today"}},
	select = function(v)
		local u = v.usage or {}
		return {items = u.items or {}, totals = u.totals or {}, breakdown = u.breakdown, focused = (v.status or {}).focus_widget == "usage"}
	end,
	render = function(p, st) return view(p, st, false) end,
	compact = function(p, st) return view(p, st, true) end,
	intents = {period = function(st, a) st.period = a.id end},
}
