-- deckhand.peer_notices: shared peer messaging notice bar and compact-header Mute control.
-- Mounted by deckhand.work (desktop, Atlas Home, and non-session work bar) and by deckhand.root
-- in compact sessions (placement "peer_head" inside session_head for the per-tab Mute toggle, and
-- "peer_bar" directly below session_head for per-item Approve/Drop notices). Renders safe headers
-- only (zero untrusted bodies) with Mac-only Approve/Drop/Mute and read-only web indicators.
local kit = ui.kit
local HARNESS = {pi = "pi", claude = "Claude Code", codex = "Codex", agy = "Antigravity", copilot = "Copilot"}

local function format_bytes(n)
	n = tonumber(n) or 0
	if n >= 1024 then return string.format("%.1f KB", n / 1024) end
	return n == 1 and "1 B" or (tostring(n) .. " B")
end

local function mute_control(t, p)
	if not t or not t.peer_supported then
		return ui.row{key = "peer_head_empty", hidden = true}
	end
	if not p.web then
		return ui.row{key = "peer_head", h = 36, align = "center",
			ui.toggle{key = "peer_mute", label = t.peer_muted and "Muted" or "Mute peers",
				desc = t.peer_muted and "Unmute peer messages" or "Mute peer messages",
				on = t.peer_muted == true,
				on_toggle = deck.act("peer_set_mute", {tab_id = t.id, muted = not t.peer_muted}),
				ui.tooltip{key = "tip", t.peer_muted and "Unmute peer messages for this tab" or "Mute incoming peer messages for this tab"}}}
	end
	if t.peer_muted then
		return ui.row{key = "peer_head", h = 36, align = "center",
			ui.badge{key = "peer_muted_status", "Muted · Manage on Mac", tone = "muted"}}
	end
	return ui.row{key = "peer_head_empty", hidden = true}
end

local function notices_bar(t, p)
	local notices = t and t.peer_notices or {}
	if #notices == 0 then return ui.row{key = "peer_notices_empty", hidden = true} end
	local rows = {}
	for _, n in ipairs(notices) do
		local kind_word = (n.ask_id or "") ~= "" and "ask" or "message"
		local harness = HARNESS[n.from_harness] or ((n.from_harness or "") ~= "" and n.from_harness or "agent")
		local title = (n.from_title or "") ~= "" and n.from_title or harness
		local sender = title ~= harness and (title .. " (" .. harness .. ", tab " .. tostring(n.from_tab or 0) .. ")")
			or (harness .. " (tab " .. tostring(n.from_tab or 0) .. ")")
		local status = n.awaiting and "Awaiting approval" or "Queued"
		local summary = "Peer " .. kind_word .. " from " .. sender .. " · " .. format_bytes(n.bytes) .. " · " .. status
		local controls = {}
		if p.web then
			controls[#controls + 1] = ui.badge{key = "peer_manage_mac", "Manage on Mac", tone = "muted"}
		else
			if n.awaiting then
				controls[#controls + 1] = kit.button{key = "peer_approve", label = "Approve", intent = "primary", dense = true,
					disabled = t.peer_muted == true,
					on_press = not t.peer_muted and deck.act("peer_approve", {mail_id = n.mail_id}) or nil,
					t.peer_muted and ui.tooltip{key = "tip", "Unmute this tab before approving"} or false}
			end
			controls[#controls + 1] = kit.button{key = "peer_drop", label = "Drop", intent = "secondary", dense = true,
				on_press = deck.act("peer_drop", {mail_id = n.mail_id})}
		end
		rows[#rows + 1] = ui.row{key = "peer_notice:" .. tostring(n.mail_id), gap = 6, align = "center", wrap = true,
			ui.text{key = "peer_summary", summary, grow = 1, wrap = true, tone = n.awaiting and "waiting" or "default"},
			table.unpack(controls)}
	end
	return ui.column{key = "peer_bar",
		ui.column{key = "peer_notices", role = "alert", gap = 4, pad = {5, 12}, bg = "pop", table.unpack(rows)}}
end

return ui.component{
	id = "deckhand.peer_notices",
	select = function(v)
		local st, tv, pv = v.desk or v.status or {}, v.tabs or {}, v.panes or {}
		local cur = st.current_session or 0
		local active = st.active_tab or 0
		for _, s in ipairs(pv.sessions or {}) do
			if s.session == cur then
				active = s.active or active
				break
			end
		end
		local focused
		for _, t in ipairs(tv.items or {}) do
			if t.session == cur and t.id == active then
				focused = t
				break
			end
		end
		local client = v.client or {}
		return {focused = focused, web = not (client.caps or {}).local_window}
	end,
	render = function(p, _, ctx)
		if ctx and ctx.placement == "peer_head" then return mute_control(p.focused, p) end
		return notices_bar(p.focused, p)
	end,
}
