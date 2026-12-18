-- Keep the same targets below the session viewport in either height class.
local k = ui.kit
-- A mod needs you when it waits for your approval, changed outside Deckhand, was quarantined or
-- has an error, or a version of it waits (mod_list's hash is not the approved one's): deckhand.mods'
-- "Needs you" filter, the same.
local NEEDS = {pending_approval = true, out_of_band = true, disabled_blame = true, error = true}
-- Services: how many run, and a red dot while any has failed (a crash loop, a refused start:
-- deckhand.services lists those first); docs/plans/mods-and-services.md §4.9.
return ui.component{
	id = "deckhand.navigation", slot = "workspace.navigator", order = 2,
	select = function(v)
		local mods, need = 0, 0
		local list = (v.atlas or {}).mods
		for _, m in ipairs(list and not list.loading and list.items or {}) do -- loading: no count yet
			mods = mods + 1
			if NEEDS[m.status] or (m.hash or "") ~= "" and m.hash ~= (m.approved_hash or "") then need = need + 1 end
		end
		local running, failed = 0, 0
		for _, s in ipairs((v.services or {}).items or {}) do
			if s.status == "running" then running = running + 1 elseif s.status == "failed" then failed = failed + 1 end
		end
		return {strip = v.client.height_class == "short", jobs = (v.tabs or {}).job_count, tab = (v.desk or v.navigation or v.status or {}).left_tab,
			mods = mods, need = need, running = running, failed = failed}
	end,
	render = function(p, st)
		-- The button's fg inks its glyph in the area's colour (POLISH-V2.md Colour); the label keeps the text colour.
		-- say: the button's name for a screen reader beside a column's own label (a strip shows desc)
		local function nav(key, icon, label, desc, action, selected, ink, extra, say)
			return k.button{strip = p.strip, intent = "quiet", dense = true, justify = "start", clip = true, key = key, icon = icon, label = not p.strip and say or label, desc = p.strip and desc or nil,
				w = "grow", selected = selected, on_press = action, fg = ink, hide_label = not p.strip or nil,
				not p.strip and ui.text{key = "label", label, fg = "text", clip = true, elide = "end"} or false,
				not p.strip and desc and ui.text{key = "count", desc, size = "caption", fg = "text_secondary", tabular = true} or false,
				not p.strip and extra or false}
		end
		-- Mods: how many, and a dot in the waiting colour while any needs you; in words too, for a
		-- screen reader (the button's name) and in a short window (its desc: not the colour alone).
		local need = p.need > 0 and (p.need == 1 and "1 mod needs you" or p.need .. " mods need you")
		local count = p.mods > 0 and tostring(p.mods) or nil
		local dot = need and ui.row{key = "attention", role = "status", label = need,
			ui.icon{key = "glyph", name = k.status_icon("waiting"), fg = "waiting"}} or nil
		-- Services: the number running; a red dot (and its words) while any has failed
		local function services_nav(p, nav)
			local failed = p.failed > 0 and (p.failed == 1 and "1 service failed" or p.failed .. " services failed")
			local running = p.running > 0 and tostring(p.running) or nil
			local mark = failed and ui.row{key = "attention", role = "status", label = failed,
				ui.icon{key = "glyph", name = k.status_icon("error"), fg = "error"}} or nil
			return nav("services", "refresh", "Services", p.strip and failed and (running and running .. " · " or "") .. failed or running,
				deck.act("set_left_tab", {tab = "services", keep_layout = true}), p.tab == "services", failed and p.strip and "error" or "green", mark,
				failed and "Services, " .. failed or nil)
		end
		return (p.strip and ui.row or ui.column){key = "actions", pad = p.strip and {0, 2, 2, 2} or {0, 8, 8, 8}, role = "navigation",
			p.strip and ui.use("deckhand.dry_dock_reopen", {key = "pinned_docks", w = "14%"}) or false,
			ui.slot("picker.library", {key = "library_links", w = p.strip and "43%" or nil}),
			nav("jobs", "clock", "All jobs", (p.jobs or 0) > 0 and tostring(p.jobs) or nil, deck.act("set_left_tab", {tab = "all_jobs", keep_layout = true}), p.tab == "all_jobs", "warm"),
			nav("mods", "file_package", "Mods", p.strip and need and count .. " · " .. need or count, deck.act("set_left_tab", {tab = "mods", keep_layout = true}), p.tab == "mods",
				need and p.strip and "waiting" or "question", dot, need and "Mods, " .. need or nil),
			services_nav(p, nav),
			nav("usage", "info", "Usage", nil, deck.act("set_focus", {widget = "usage"}), nil, "running"),
			not p.strip and ui.separator{key = "settings_line"} or false,
			nav("settings", "sliders", "Settings", "⌘,", deck.act("set_focus", {widget = "settings"}), nil, "offline")}
	end,
	compact = function() return ui.row{key = "actions", hidden = true} end,
}
