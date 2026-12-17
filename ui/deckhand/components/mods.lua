-- deckhand.mods: the Mods page (left tab "mods", the Bridge's Mods; docs/GUIDE.md "The Mods page").
-- Every Lua mod as a card: its glyph, name, who made it, its status in Settings' words, its
-- description, what it may do (exec in amber, with its warning), when it was last used, what a
-- click does (in Deckhand's words, from the version you approved: mod_open) and a switch (the
-- Settings rules: Disable anywhere; Enable at this Mac, which runs the version you approved, never
-- a waiting one; a waiting version is reviewed in its details, never approved by the switch). The
-- whole card opens it, but for its switch and ⋯. Its details (deckhand.mod_detail) open beside the cards,
-- or in their place on a narrow window or a phone; which mod's are open is the core's
-- (set_page_detail, view.page_detail). Every button is a core command. Reads deck.view.atlas.mods.
local k = ui.kit

-- mod_status's words (src/core/mod_host.odin); while mods are paused, a mod that would run says so.
local STATUS = {
	loaded = {"On", "done"},
	disabled = {"Off", "muted"},
	pending_approval = {"Needs approval", "waiting"},
	disabled_blame = {"Quarantined", "error"},
	out_of_band = {"Changed outside Deckhand", "error"},
	error = {"Error", "error"},
}
-- What needs you (deckhand.navigation's dot counts the same): these statuses, or a version waiting
-- for your approval (a held mod's says Off or Quarantined, and still waits).
local NEEDS = {pending_approval = true, out_of_band = true, disabled_blame = true, error = true}
local FILTERS = {{"all", "All"}, {"needs", "Needs you"}, {"on", "On"}, {"off", "Off"}}

local function held(m) return m.hold == "disabled" or m.hold == "blamed" end
-- mod_list's hash is a waiting version's while one waits; approved_hash is the approved one's.
local function waiting(m) return (m.hash or "") ~= "" and m.hash ~= (m.approved_hash or "") end
local function needs(m) return NEEDS[m.status] or waiting(m) end

-- Paused: a mod that would run but for the pause (Lua mods off: Off).
local function pill(p, m)
	if p.paused and p.enabled and (m.status == "loaded" or m.status == "disabled" and m.hold == "none") then return "Paused", "waiting" end
	local s = STATUS[m.status] or STATUS.error
	return s[1], s[2]
end

-- The card's control, from one place (the pill agrees: mods_page_test sweeps both):
-- "review": a version waits, or none was approved: its details, where Approve is the review;
-- "on": it runs (On, Changed outside Deckhand): the switch turns it off (Disable);
-- "off": the switch turns it on (Enable: the approved version's hash, never a waiting one's), at
-- this Mac, for a mod you held off; else off, and why not.
local function control(p, m)
	if waiting(m) or (m.approved_hash or "") == "" or m.status == "pending_approval" or m.status == "error" then return "review" end
	if m.status == "loaded" or m.status == "out_of_band" then return "on" end
	if not p.enabled then return "off", "Lua mods are off" end
	if p.paused then return "off", "Mods are paused" end
	if not held(m) and m.status == "disabled" then return "off", "Off in its mod.toml" end
	if not p.mac then return "off", "Turn on at your Mac" end
	return "off"
end

local function has(list, x)
	for _, v in ipairs(list or {}) do if v == x then return true end end
	return false
end

local function name_of(m) return (m.name or "") ~= "" and m.name or m.id end

local function made_by(m)
	local parts = {}
	if (m.version or "") ~= "" then parts[#parts + 1] = "v" .. m.version end
	parts[#parts + 1] = m.created_by == "agent" and "Made by an agent" or "Made by you"
	return table.concat(parts, " · ")
end

-- The switch (control): Disable when on; Enable when held off; Review… when a version waits.
-- act: the page's own wrapper (it keeps the order first: mods_page's "act" intent).
local function switch(p, m, name, act)
	local c, why = control(p, m)
	if c == "review" then
		return k.button{key = "review", label = "Review…", dense = true, fg = "waiting",
			on_press = act(deck.act("set_page_detail", {page = "mods", id = m.id}))}
	end
	local on = c == "on"
	return ui.toggle{key = "toggle", label = (on and "Turn off " or "Turn on ") .. name .. (why and " (" .. why .. ")" or ""), clip = true, w = 44, on = on,
		disabled = why ~= nil, on_toggle = on and act(deck.act("mod_disable", {id = m.id})) or not why and act(deck.act("mod_approve", {id = m.id, hash = m.approved_hash})) or nil}
end

-- What a card's head keeps free on its right for the switch (or Review…) and ⋯ laid over it.
local CONTROL_W, MORE_W, HEAD = 80, 28, 40

local function card(p, st, m, act)
	local name = name_of(m)
	local word, tone = pill(p, m)
	local c, why = control(p, m)
	local wait = waiting(m)
	local caps = {}
	for _, cap in ipairs(m.caps or {}) do
		caps[#caps + 1] = ui.badge{key = "cap:" .. cap, cap, fg = cap == "exec" and "waiting" or "text_secondary"}
	end
	for _, cap in ipairs(m.pending_caps or {}) do
		if not has(m.caps, cap) then caps[#caps + 1] = ui.badge{key = "asks:" .. cap, cap .. " (asks)", fg = "waiting"} end
	end
	local warning = has(m.caps, "exec") and "Can run any command on this Mac" or wait and has(m.pending_caps, "exec") and "Asks to run any command on this Mac" or nil
	-- A click: the core's mod_open (the approved version's target); on the web a page or service
	-- opens at the Mac only, so there the card opens the details.
	local remote = not p.mac and ((m.open or ""):match("^url:") or (m.open or ""):match("^service:"))
	local click = remote and deck.act("set_page_detail", {page = "mods", id = m.id}) or deck.act("mod_open", {mod_id = m.id})
	local label = (m.open_label or "Opens its details") .. (remote and " · at your Mac" or "")
	local open = p.detail == m.id
	local more = st.more == m.id and k.menu{key = "mod_menu", label = "Actions for " .. name, w = 220, on_toggle = ui.intent("more", {id = m.id}),
		k.menu_item{key = "details", label = "Details", on_press = act(deck.act("set_page_detail", {page = "mods", id = m.id}))},
		k.menu_item{key = "reload", label = "Reload", disabled = not p.mac, on_press = p.mac and act(deck.act("mod_reload", {id = m.id})) or nil},
		k.menu_item{key = "revert", label = m.has_previous and "Revert" or "Revert · no earlier version", disabled = not m.has_previous,
			on_press = m.has_previous and act(deck.act("mod_revert", {id = m.id})) or nil},
		not held(m) and k.menu_item{key = "disable", label = "Disable", intent = "danger", on_press = act(deck.act("mod_disable", {id = m.id}))} or false} or false
	local need = needs(m)
	-- The whole card is its click (one button under everything), and the switch and ⋯ lie over its
	-- top right corner, their own: a press on them never opens the mod, and nothing else on the card
	-- is a dead zone. The head keeps that corner free; the status sits under the name (on its own
	-- line when the name and who made it leave no room).
	return ui.column{key = "mod:" .. m.id, w = "grow", radius = "radius.lg", role = "listitem", label = name,
		bg = open and "sel" or "bg_panel", border = m.status == "pending_approval" and "waiting/60" or need and "error/45" or "border",
		ui.stack{key = "card", w = "grow",
			k.button{key = "open", label = name .. ": " .. label, hide_label = true, intent = "quiet", w = "grow", justify = "start", pad = 12, on_press = act(click),
				ui.column{key = "copy", w = "grow", gap = 8,
					ui.row{key = "head", w = "grow", min_h = HEAD, gap = 10, align = "center", pad = {0, CONTROL_W + MORE_W + 8, 0, 0},
						ui.icon{key = "glyph", name = (m.icon or "") ~= "" and m.icon or "file_package", fg = "question"},
						ui.column{key = "title", w = "grow", gap = 2,
							ui.text{key = "name", name, weight = "medium", clip = true, elide = "end"},
							ui.row{key = "meta", w = "grow", gap = 6, align = "center", wrap = true,
								ui.text{key = "by", made_by(m), size = "caption", fg = "text_secondary", clip = true, elide = "end"},
								ui.badge{key = "status", word, tone = tone}}}},
					(m.description or "") ~= "" and ui.text{key = "description", m.description, fg = "text_secondary", wrap = true, max_h = 54, clip = true} or false,
					#caps > 0 and ui.row{key = "caps", gap = 6, wrap = true, align = "center", table.unpack(caps)} or false,
					warning and ui.text{key = "warning", warning, size = "caption", fg = "waiting", wrap = true} or false,
					wait and #(m.pending_caps or {}) > 0 and ui.text{key = "requests", "Requests: " .. table.concat(m.pending_caps, ", "), size = "caption", fg = "waiting", wrap = true} or false,
					(m.last_error or "") ~= "" and ui.text{key = "error", (m.status == "disabled_blame" and "3 errors in a row: quarantined · " or "") .. m.last_error,
						size = "caption", fg = "error", clip = true, elide = "end"} or false,
					-- off for a reason the page does not say already (the bars say off and paused)
					why == "Off in its mod.toml" and ui.text{key = "why", "Off in its mod.toml (enabled = false)", size = "caption", fg = "text_secondary", wrap = true} or false,
					-- what a click does, in Deckhand's words
					ui.text{key = "click", label, size = "caption", fg = "text_secondary", wrap = true},
					ui.text{key = "used", (m.last_used or "") ~= "" and "Used " .. (m.last_used == "now" and "just now" or m.last_used) or "Not used yet", size = "caption", fg = "text_secondary", tabular = true, clip = true, elide = "end"}}},
			-- over the corner: the control in a fixed slot, so ⋯ lines up across the cards
			ui.column{key = "side", w = "grow", align = "end", pad = {12, 12, 0, 0},
				ui.row{key = "control", h = HEAD, gap = 4, align = "center",
					ui.row{key = "slot", w = CONTROL_W, justify = "end", align = "center", switch(p, m, name, act)},
					k.icon_button{key = "more", label = "More actions for " .. name, icon = "more", dense = true, selected = st.more == m.id, on_press = ui.intent("more", {id = m.id})}},
				more}}}
end

-- Needs you first, then by name; once something was done on the page, the order it showed then
-- (st.order) until the page is left: a card never moves under the pointer, whatever changed. A mod
-- that came since goes after those, one that went drops out.
local function ordered(p, st)
	local rank = function(m) return needs(m) and 0 or 1 end
	local pos, n = {}, 0
	for id in (st.order or ""):gmatch("[^\n]+") do n = n + 1; pos[id] = n end
	local q = (st.query or ""):lower()
	local out = {}
	for _, m in ipairs(p.items) do
		local f = st.filter or "all"
		local on = control(p, m) == "on"
		local keep = f == "all" or f == "needs" and needs(m) or f == "on" and not needs(m) and on or f == "off" and not needs(m) and not on
		if keep and q ~= "" then keep = (name_of(m) .. " " .. m.id .. " " .. (m.description or "")):lower():find(q, 1, true) ~= nil end
		if keep then out[#out + 1] = m end
	end
	table.sort(out, function(a, b)
		local pa, pb = pos[a.id] or n + 1, pos[b.id] or n + 1
		if pa ~= pb then return pa < pb end
		local ra, rb = rank(a), rank(b)
		if ra ~= rb then return ra < rb end
		local na, nb = name_of(a):lower(), name_of(b):lower()
		if na ~= nb then return na < nb end
		return a.id < b.id
	end)
	return out
end

local function bar(key, ink, text, action)
	return ui.row{key = key, w = "grow", gap = 10, align = "center", pad = {10, 14}, radius = "radius.lg", role = "status",
		bg = ink .. "/12", border = ink .. "/40",
		ui.icon{key = "glyph", name = k.status_icon(ink == "waiting" and "waiting" or "offline"), fg = ink},
		ui.text{key = "text", text, w = "grow", wrap = true}, action or false}
end

local function body(p, st, compact)
	local cards, on, total = {}, 0, #p.items
	for _, m in ipairs(p.items) do if control(p, m) == "on" then on = on + 1 end end
	local list = ordered(p, st)
	-- every press on the page goes through "act": it keeps this order first (st.order)
	local shown = {}
	for _, m in ipairs(list) do shown[#shown + 1] = m.id end
	local seen = table.concat(shown, "\n")
	local function act(action) return ui.intent("act", {action = action, order = seen}) end
	local drawer = p.detail ~= "" and not compact and not p.narrow
	local full = p.detail ~= "" and (compact or p.narrow)
	-- three across on a wide window, two beside the details there or on a medium one, else one
	local cols = (compact or p.narrow) and 1 or p.wide and (drawer and 2 or 3) or (drawer and 1 or 2)
	local grid = {key = "cards", w = "grow", gap = 12, role = "list", label = "Mods"}
	for i = 1, #list, cols do
		local row = {key = "row:" .. ((i - 1) // cols + 1), w = "grow", gap = 12, align = "stretch"}
		for j = i, i + cols - 1 do
			row[#row + 1] = list[j] and card(p, st, list[j], act) or ui.spacer{key = "pad:" .. j, w = "grow"}
		end
		grid[#grid + 1] = ui.row(row)
	end
	local actions = ui.row{key = "actions", gap = 6, align = "center", wrap = true,
		k.button{key = "check", label = "Check mods", dense = true, disabled = not p.allowed.mod_check, on_press = p.allowed.mod_check and deck.act("mod_check", {}) or nil},
		k.button{key = "reload_all", label = "Reload all", dense = true, disabled = not p.mac, on_press = p.mac and deck.act("mod_reload", {}) or nil},
		k.button{key = "settings", label = "Settings…", dense = true, on_press = deck.act("set_focus", {widget = "settings_mods"})}}
	-- the buttons beside the title on a wide page; under it where they would crowd it (a phone, a
	-- medium window, the details open)
	local below = compact or drawer or not p.wide
	local header = ui.column{key = "page_header", w = "grow", gap = 6,
		-- a phone keeps the top right corner free for the browser's own button (web app.css .device-btn)
		ui.row{key = "head", w = "grow", gap = 8, align = "center", pad = compact and {0, 44, 0, 0} or nil,
			ui.icon{key = "glyph", name = "file_package", fg = "question"}, -- the Mods area's colour (POLISH-V2.md Colour)
			ui.text{key = "title", "Mods", size = "heading", weight = "semibold", role = "heading", w = "grow"},
			not below and actions or false,
			-- a phone: back to the sessions, as All jobs does
			compact and k.button{key = "back", label = "← Back", intent = "quiet", on_press = deck.act("set_left_tab", {tab = "sessions", keep_layout = true})} or false},
		ui.text{key = "summary", p.loading and "Loading…" or total == 0 and "No mods installed" or total .. " installed · " .. on .. " on", fg = "text_secondary", tabular = true},
		below and actions or false,
		not p.mac and ui.text{key = "here", "Approve, turn on and reload at your Mac · " .. p.host, size = "caption", fg = "text_secondary", wrap = true} or false}
	local content
	if p.loading then
		content = k.feedback{key = "loading", kind = "loading", label = "Loading mods…"}
	elseif p.error ~= "" then
		content = ui.column{key = "failed", w = "grow", gap = 8, pad = 16, radius = "radius.lg", bg = "error/10", border = "error/40", role = "alert",
			ui.text{key = "message", "Could not list mods: " .. p.error, fg = "error", wrap = true},
			k.button{key = "retry", label = "Retry", dense = true, disabled = not p.allowed.mod_check, on_press = p.allowed.mod_check and deck.act("mod_check", {}) or nil}}
	elseif total == 0 then
		content = k.empty{key = "empty", icon = "file_package", label = "No mods yet",
			desc = "A mod adds panels, palette actions and its own buttons to Deckhand. Put one in your data folder's mods folder, or ask Atlas to make one.",
			action = k.button{key = "ask_atlas", label = "Ask Atlas to make one", on_press = deck.act("set_focus", {widget = "atlas:chat"})}}
	elseif #list == 0 then
		content = k.feedback{key = "none", kind = "no_matches", label = "No matching mods",
			action = k.button{key = "clear", label = "Clear filter", on_press = ui.intent("clear")}}
	else
		content = ui.column(grid)
	end
	-- from 9 mods; and whenever a search or a filter is on (it hides cards: always said)
	local filtering = (st.query or "") ~= "" or (st.filter or "all") ~= "all"
	local filter = (total >= 9 or filtering) and ui.row{key = "filter", w = "grow", gap = 8, align = "center", wrap = true,
		ui.field{key = "search", label = "Find a mod", icon = "search", value = st.query or "", min_h = 32, w = "grow", min_w = 160, bg = "bg_field",
			placeholder = "Find a mod", on_change = ui.intent("search")},
		k.segmented{key = "show", label = "Show", value = st.filter or "all", options = (function()
			local o = {}
			for _, f in ipairs(FILTERS) do o[#o + 1] = {f[1], f[2], "show:" .. f[1]} end
			return o
		end)(), action = function(v) return ui.intent("filter", {id = v}) end}} or false
	local page = ui.scroll{key = "page", grow = 1, ui.column{key = "frame", w = "grow", align = "center", pad = compact and 12 or {24, 32, 32, 32},
		ui.column{key = "body", w = "grow", max_w = 1100, gap = compact and 12 or 16,
			header,
			p.paused and bar("paused", "waiting", "Mods are paused: none of them runs until you resume them.",
				k.button{key = "resume", label = "Resume", dense = true, disabled = not p.mac, on_press = p.mac and deck.act("set_mods_paused", {paused = false}) or nil}) or false,
			not p.enabled and bar("off", "offline", "Lua mods are off.",
				k.button{key = "turn_on", label = "Turn on…", dense = true, on_press = deck.act("set_focus", {widget = "settings_mods"})}) or false,
			filter, content}}}
	if full then
		return ui.column{key = "mods_page", grow = 1, bg = "bg_app", ui.use("deckhand.mod_detail", {key = "detail", grow = 1})}
	end
	return ui.row{key = "mods_page", grow = 1, bg = "bg_app", align = "stretch",
		ui.column{key = "main", grow = 1, page},
		drawer and ui.separator{key = "divider"} or false,
		drawer and ui.column{key = "drawer", w = 420, bg = "bg_panel", role = "region", label = "Mod details",
			ui.use("deckhand.mod_detail", {key = "detail", grow = 1})} or false}
end

return ui.component{
	id = "deckhand.mods",
	-- order: the cards' order kept for this visit (ids, one per line; "" none yet): never saved
	state = {schema = 1, defaults = {query = "", filter = "all", more = "", order = ""}, retain = {"query", "filter"}},
	select = function(v)
		local atlas = v.atlas
		local mods = atlas and atlas.mods
		local nav = v.navigation or {}
		local client = v.client or {}
		local mac = (client.caps or {}).local_window == true
		return {
			-- a window whose core has not sent its list yet says loading (never an empty list)
			loading = mods == nil or mods.loading == true, error = mods and mods.error or "", items = mods and mods.items or {},
			enabled = not mods or mods.enabled ~= false, paused = mods and mods.paused == true or false,
			detail = (nav.page_detail or {}).page == "mods" and (nav.page_detail.id or "") or "",
			allowed = (v.status or {}).allowed or {}, mac = mac, host = (v.status or {}).host_name or "Deckhand host",
			wide = (client.width_class or "wide") == "wide", narrow = client.width_class == "narrow", compact = client.profile == "compact",
		}
	end,
	render = function(p, st) return body(p, st, false) end,
	compact = function(p, st) return body(p, st, true) end,
	intents = {
		more = function(st, a) st.more = st.more ~= a.id and a.id or "" end,
		-- a press on a card (its click, switch, Review…, a ⋯ item): the order it showed is kept for
		-- the visit, then the command goes
		act = function(st, a)
			if st.order == "" and a.order then st.order = a.order end
			st.more = ""
			deck.actions.dispatch(a.action)
		end,
		search = function(st, a) st.query = a.value or "" end,
		filter = function(st, a) st.filter = a.id end,
		clear = function(st) st.query, st.filter = "", "all" end,
	},
}
