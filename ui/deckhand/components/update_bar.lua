-- deckhand.update_bar: Deckhand's own update bar (W15; placed by the root over the work area, on
-- the Mac and in a browser). While a newer release is offered (and not put off with Later), is
-- downloading or is ready: what it is and its buttons, each a core command of the user's:
-- Update (update_download: download and check it; nothing is installed), Later (update_later:
-- hidden until the next offer), Skip (update_skip: never offered again), and once it is ready
-- Restart to update (update_install: the core asks first while work would stop). A failed
-- download says why and offers Update again. Nothing to say: an empty hidden row.
-- Reads only deck.view.settings.updates (the root never reads settings: opening a session or a
-- notification re-renders neither this nor the root).
local k = ui.kit
local function view(p, compact)
	local u = p.u
	local ready, pending, failed = u.phase == "ready", u.phase == "downloading", u.phase == "failed"
	if not pending and (u.dismissed or not (ready or u.offered)) then return ui.row{key = "update_bar", hidden = true} end
	local version = "Deckhand " .. (u.latest or "")
	local message = pending and ("Downloading " .. version .. "…") or ready and (version .. " is ready")
		or failed and "Update failed" or (version .. " is available")
	local detail = failed and u.message or ready and (u.can_install == false and u.cannot or u.effects)
	return ui.column{key = "update_bar", gap = 4, bg = "bg_sidebar", role = "status", pad = compact and 8 or {4, 12, 4, p.clearance and 84 or 12},
		k.banner{key = "update", label = "Deckhand update",
			ui.icon{key = "icon", name = failed and k.status_icon("error") or "refresh", tone = failed and "error" or "secondary"},
			ui.text{key = "what", message, w = "grow", weight = "medium", tone = failed and "error" or nil, live = "polite", wrap = true},
			not pending and not ready and k.button{key = "skip", label = "Skip this version", intent = "quiet", dense = true, on_press = deck.act("update_skip", {})} or false,
			not pending and k.button{key = "later", label = "Later", intent = "quiet", dense = true, on_press = deck.act("update_later", {})} or false,
			ready and k.button{key = "install", label = "Restart to update", disabled = u.can_install == false, on_press = deck.act("update_install", {})} or false,
			not ready and not pending and k.button{key = "download", label = failed and "Retry update" or "Update", on_press = deck.act("update_download", {})} or false},
		detail and detail ~= "" and ui.text{key = "effects", detail, tone = "secondary", wrap = true} or false,
		ui.separator{key = "line"}}
end

return ui.component{
	id = "deckhand.update_bar",
	select = function(v) return {u = (v.settings or {}).updates or {},
		clearance = (v.desk or v.status or {}).left_open == false and v.client.caps.local_window} end,
	render = function(p) return view(p, false) end,
	compact = function(p) return view(p, true) end,
}
