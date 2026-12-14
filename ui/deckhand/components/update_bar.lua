-- deckhand.update_bar: Deckhand's own update bar (W15; placed by the root over the work area, on
-- the Mac and in a browser). While a newer release is offered (and not put off with Later), is
-- downloading or is ready: what it is and its buttons, each a core command of the user's:
-- Update (update_download: download and check it; nothing is installed), Later (update_later:
-- hidden until the next offer), Skip (update_skip: never offered again), and once it is ready
-- Restart to update (update_install: the core asks first while work would stop). A failed
-- download says why and offers Update again. Nothing to say: an empty hidden row.
-- Reads only deck.view.settings.updates (the root never reads settings: opening a session or a
-- notification re-renders neither this nor the root).
local function view(p, compact)
	local u = p.u
	local phase = u.phase or "none"
	local kids = {}
	if phase == "ready" and not u.dismissed then
		kids[#kids + 1] = ui.text{key = "what", "Deckhand " .. (u.latest or "") .. " is ready", weight = "medium", live = "polite"}
		if (u.effects or "") ~= "" then kids[#kids + 1] = ui.text{key = "effects", u.effects, tone = "muted", wrap = true} end
		kids[#kids + 1] = ui.spacer{key = "gap", grow = 1}
		kids[#kids + 1] = ui.button{key = "install", label = "Restart to update", disabled = u.can_install == false,
			on_press = deck.act("update_install", {})}
		kids[#kids + 1] = ui.button{key = "later", label = "Later", on_press = deck.act("update_later", {})}
	elseif phase == "downloading" then
		kids[#kids + 1] = ui.text{key = "what", "Downloading Deckhand " .. (u.latest or "") .. "…", weight = "medium", live = "polite"}
	elseif u.offered and not u.dismissed then
		local failed = phase == "failed"
		kids[#kids + 1] = ui.text{key = "what", (failed and "Update failed: " or "Deckhand ") ..
			(failed and ((u.message or "") ~= "" and u.message or "try again") or ((u.latest or "") .. " is available")),
			weight = "medium", tone = failed and "error" or nil, live = "polite", wrap = true}
		kids[#kids + 1] = ui.spacer{key = "gap", grow = 1}
		kids[#kids + 1] = ui.button{key = "download", label = "Update", on_press = deck.act("update_download", {})}
		kids[#kids + 1] = ui.button{key = "later", label = "Later", on_press = deck.act("update_later", {})}
		kids[#kids + 1] = ui.button{key = "skip", label = "Skip", on_press = deck.act("update_skip", {})}
	end
	if #kids == 0 then return ui.row{key = "update_bar", hidden = true} end
	return ui.row{key = "update_bar", gap = 6, align = "center", wrap = true, pad = compact and 4 or {4, 8, 4, p.clearance and 82 or 8}, bg = "bg_elevated",
		border = "line", role = "status", table.unpack(kids)}
end

return ui.component{
	id = "deckhand.update_bar",
	select = function(v) return {u = (v.settings or {}).updates or {},
		clearance = (v.status or {}).left_open == false and (v.client or {}).platform == "macos"} end,
	render = function(p) return view(p, false) end,
	compact = function(p) return view(p, true) end,
}
