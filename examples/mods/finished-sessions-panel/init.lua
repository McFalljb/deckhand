-- Finished Sessions Panel (display + read_state + focus)
-- Tracks sessions that emitted turn.finished since last focused, publishes a global
-- buttons mod panel listing them, and focuses the clicked session on mod.action.

local finished = {} -- list of { session_id = number, label = string }
local action_to_session = {} -- action_id -> session_id

local function rebuild_panel()
	action_to_session = {}
	if #finished == 0 then
		pcall(deck.panel.remove, "finished_sessions", 0)
		return
	end
	local buttons = {}
	for i, item in ipairs(finished) do
		if i > 16 then break end
		local aid = "jump_" .. tostring(item.session_id)
		action_to_session[aid] = item.session_id
		buttons[#buttons + 1] = {
			action_id = aid,
			label = item.label,
			tone = "accent",
		}
	end
	pcall(deck.panel.set, {
		session_id = 0,
		panel_id = "finished_sessions",
		kind = "buttons",
		title = "Finished Sessions",
		buttons = buttons,
	})
end

local function remove_session(sid)
	local removed = false
	for i = #finished, 1, -1 do
		if finished[i].session_id == sid then
			table.remove(finished, i)
			removed = true
		end
	end
	return removed
end

local function resolve_session_title(sid)
	local ok, st = pcall(deck.call, "get_state")
	if ok and st and st.ok and st.data and st.data.open_sessions then
		for _, s in ipairs(st.data.open_sessions) do
			if s.id == sid and s.title and s.title ~= "" then
				return s.title
			end
		end
	end
	return "Session #" .. tostring(sid)
end

deck.on("turn.finished", function(ev)
	local sid = ev.session_id or 0
	if sid == 0 then return end
	remove_session(sid)
	local label = resolve_session_title(sid)
	table.insert(finished, 1, { session_id = sid, label = label })
	rebuild_panel()
end)

deck.on("session.focused", function(ev)
	local sid = ev.session_id or 0
	if sid ~= 0 and remove_session(sid) then
		rebuild_panel()
	end
end)

deck.on("session.closed", function(ev)
	local sid = ev.session_id or 0
	if sid ~= 0 and remove_session(sid) then
		rebuild_panel()
	end
end)

deck.on("mod.action", function(ev)
	if ev.panel_id ~= "finished_sessions" then return end
	local sid = action_to_session[ev.action_id]
	if not sid then return end
	pcall(deck.call, "focus_session", { session = sid })
	remove_session(sid)
	rebuild_panel()
end)
