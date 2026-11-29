-- Blocked Permission Bell (display + read_state)
-- Watches tab.status_changed and core.tick; when a tab stays blocked on a permission,
-- question, or auth prompt for >= 300s (5 minutes), posts a bell notice (notify_post)
-- and displays a hint bar (bar.set). Clears the hint bar when the tab resumes or exits.

local DEFAULT_THRESHOLD_SECS = 300
local blocked_since = {} -- tab_id -> { since = number, alerted = bool, session_id = number, reason = string }

local function is_blocked_status(to)
	return to == "waiting" or to == "permission" or to == "question" or to == "auth"
end

local function clear_tab(tab_id, session_id)
	local rec = blocked_since[tab_id]
	if rec then
		if rec.alerted then
			pcall(deck.bar.remove, "blocked_" .. tostring(tab_id), rec.session_id or session_id or 0)
		end
		blocked_since[tab_id] = nil
	end
end

local function check_tab(tab_id, rec, now)
	if not rec or rec.alerted or not now or now <= 0 or not rec.since or rec.since <= 0 then
		return
	end
	local elapsed = now - rec.since
	if elapsed < DEFAULT_THRESHOLD_SECS then
		return
	end
	rec.alerted = true
	local mins = math.max(1, math.floor(elapsed / 60))
	local why = (rec.reason and rec.reason ~= "") and rec.reason or "permission"
	local msg = string.format("Tab %d blocked (%s) for %dm", tab_id, why, mins)
	pcall(deck.bar.set, {
		session_id = rec.session_id or 0,
		bar_id = "blocked_" .. tostring(tab_id),
		text = msg,
		tone = "waiting",
	})
	-- Guard with pcall so benign 5s rate limits never raise Lua errors or trigger blame.
	pcall(deck.call, "notify_post", {
		title = "Permission prompt waiting",
		summary = msg,
		kind = "waiting",
		session_id = rec.session_id or 0,
	})
end

deck.on("tab.status_changed", function(ev)
	local tab_id = ev.tab_id or 0
	if tab_id == 0 then return end
	local session_id = ev.session_id or 0

	if not is_blocked_status(ev.to) then
		clear_tab(tab_id, session_id)
		return
	end

	local now = ev.ts_unix or 0
	local rec = blocked_since[tab_id]
	if not rec then
		rec = { since = now, alerted = false, session_id = session_id, reason = ev.reason or "" }
		blocked_since[tab_id] = rec
	else
		if session_id ~= 0 then rec.session_id = session_id end
		if ev.reason and ev.reason ~= "" then rec.reason = ev.reason end
		if rec.since == 0 and now > 0 then rec.since = now end
	end

	check_tab(tab_id, rec, now)
end)

deck.on("core.tick", function(ev)
	local now = ev.ts_unix or 0
	if now <= 0 then return end
	for tab_id, rec in pairs(blocked_since) do
		check_tab(tab_id, rec, now)
	end
end)

deck.on("tab.exited", function(ev)
	local tab_id = ev.tab_id or 0
	if tab_id ~= 0 then
		clear_tab(tab_id, ev.session_id or 0)
	end
end)
