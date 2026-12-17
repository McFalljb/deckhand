-- deckhand.mod_detail: one mod's details, the one view.page_detail names (set_page_detail and
-- mod_open open it; the Mods page places it beside its cards, or in their place when narrow). What
-- Settings › Safety › Mods once listed per mod, in one place: status, who made it, what it may do
-- and what it asks for (exec in amber, with its warning), what a click on its card does, its
-- errors, uses and actions, and Enable (this Mac only: the approved version, never a waiting one),
-- Disable, Revert and Reload. A waiting version is approved only under "Waiting for your approval",
-- beside what it asks for (Approve sends its hash: the review).
local k = ui.kit

local STATUS = {
	loaded = {"On", "done"},
	disabled = {"Off", "muted"},
	pending_approval = {"Needs approval", "waiting"},
	disabled_blame = {"Quarantined", "error"},
	out_of_band = {"Changed outside Deckhand", "error"},
	error = {"Error", "error"},
}

local function has(list, x)
	for _, v in ipairs(list or {}) do if v == x then return true end end
	return false
end

local function badges(key, list, ink)
	local out = {key = key, gap = 6, wrap = true, align = "center"}
	for _, c in ipairs(list) do out[#out + 1] = ui.badge{key = "cap:" .. c, c, fg = c == "exec" and "waiting" or ink} end
	return ui.row(out)
end

local function section(key, label, ...)
	local kids = {key = key, w = "grow", gap = 6, role = "group", label = label,
		ui.text{key = "label", label, size = "caption", fg = "text_secondary", weight = "medium"}}
	for i = 1, select("#", ...) do
		local c = select(i, ...)
		if c then kids[#kids + 1] = c end
	end
	return ui.column(kids)
end

-- Enable (held, at this Mac: the approved version's hash), Disable, Revert (an earlier version
-- only), Reload.
local function toolbar(p, m, held)
	local kids = {key = "actions", label = "Actions for " .. ((m.name or "") ~= "" and m.name or m.id), gap = 6}
	if held and (m.approved_hash or "") ~= "" then
		kids[#kids + 1] = k.button{key = "enable", label = "Enable", intent = "primary", dense = true, disabled = not p.mac,
			on_press = p.mac and deck.act("mod_approve", {id = m.id, hash = m.approved_hash}) or nil}
	end
	if not held then kids[#kids + 1] = k.button{key = "disable", label = "Disable", dense = true, on_press = deck.act("mod_disable", {id = m.id})} end
	kids[#kids + 1] = k.button{key = "revert", label = m.has_previous and "Revert" or "Revert · no earlier version", dense = true, disabled = not m.has_previous,
		on_press = m.has_previous and deck.act("mod_revert", {id = m.id}) or nil}
	kids[#kids + 1] = k.button{key = "reload", label = "Reload", dense = true, disabled = not p.mac, on_press = p.mac and deck.act("mod_reload", {id = m.id}) or nil}
	return k.toolbar(kids)
end

local function view(p, compact)
	if p.id == "" then return ui.column{key = "mod_detail", hidden = true} end
	local close = k.icon_button{key = "close", label = "Close details", icon = "close", dense = true,
		on_press = deck.act("set_page_detail", {page = "mods", id = ""})}
	local m = p.mod
	if not m then
		return ui.column{key = "mod_detail", grow = 1, gap = 12, pad = 16,
			ui.row{key = "header", gap = 8, align = "center", ui.text{key = "name", p.id, size = "title", weight = "medium", w = "grow"}, close},
			k.feedback{key = "gone", label = "This mod is not installed any more."}}
	end
	local name = (m.name or "") ~= "" and m.name or m.id
	local word, tone = table.unpack(STATUS[m.status] or STATUS.error)
	if p.paused and p.enabled and (m.status == "loaded" or m.status == "disabled" and m.hold == "none") then word, tone = "Paused", "waiting" end
	local held = m.hold == "disabled" or m.hold == "blamed"
	-- a version waits: mod_list's hash is its, not the approved one's
	local waiting = (m.hash or "") ~= "" and m.hash ~= (m.approved_hash or "")
	local caps = m.caps or {}
	local by = {}
	if (m.version or "") ~= "" then by[#by + 1] = "v" .. m.version end
	by[#by + 1] = m.created_by == "agent" and "Made by an agent" or "Made by you"
	by[#by + 1] = m.id
	local acts = {key = "list", gap = 2}
	for i, a in ipairs(m.actions or {}) do acts[#acts + 1] = ui.text{key = "action:" .. i, a.title ~= "" and a.title or a.id, wrap = true} end
	local remote = not p.mac and ((m.open or ""):match("^url:") or (m.open or ""):match("^service:"))
	local uses = (m.use_count or 0) == 1 and "1 use" or (m.use_count or 0) .. " uses"
	return ui.column{key = "mod_detail", grow = 1, gap = 0, role = "region", label = name .. " details",
		-- a phone keeps the top right corner free for the browser's own button (web app.css .device-btn)
		ui.row{key = "header", w = "grow", gap = 10, align = "center", pad = compact and {10, 56, 10, 12} or {14, 16},
			ui.icon{key = "glyph", name = (m.icon or "") ~= "" and m.icon or "file_package", fg = "question"},
			ui.column{key = "title", w = "grow", gap = 2,
				ui.text{key = "name", name, size = "title", weight = "medium", role = "heading", wrap = true},
				ui.text{key = "by", table.concat(by, " · "), size = "caption", fg = "text_secondary", wrap = true}},
			ui.badge{key = "status", word, tone = tone}, close},
		ui.separator{key = "line"},
		ui.scroll{key = "body", grow = 1, ui.column{key = "content", w = "grow", gap = 16, pad = compact and 12 or 16,
			(m.description or "") ~= "" and ui.text{key = "description", m.description, wrap = true} or false,
			(m.claim or "") ~= "" and ui.text{key = "claim", "Says it " .. m.claim, fg = "text_secondary", wrap = true} or false,
			toolbar(p, m, held),
			not p.mac and ui.text{key = "here", "Approve, turn on and reload at your Mac · " .. p.host, size = "caption", fg = "text_secondary", wrap = true} or false,
			section("click", "Its card", ui.row{key = "row", w = "grow", gap = 8, align = "center",
				ui.text{key = "does", (m.open_label or "Opens its details") .. (remote and " · at your Mac" or ""), w = "grow", wrap = true},
				not remote and (m.open or "details") ~= "details" and k.button{key = "open", label = "Open", dense = true, on_press = deck.act("mod_open", {mod_id = m.id})} or false}),
			-- the approved version's
			section("may", "What it may do", #caps > 0 and badges("caps", caps, "text_secondary") or ui.text{key = "none", "Nothing yet: not approved", fg = "text_secondary"},
				has(caps, "exec") and ui.text{key = "warning", "Can run any command on this Mac", fg = "waiting", wrap = true} or false),
			-- the waiting version's: what it asks for, and approving it (the review)
			waiting and section("asks", "Waiting for your approval",
				ui.text{key = "requests", #(m.pending_caps or {}) > 0 and "Requests: " .. table.concat(m.pending_caps, ", ") or "Requests nothing", fg = "waiting", wrap = true},
				has(m.pending_caps, "exec") and ui.text{key = "warning", "Can run any command on this Mac once approved", fg = "waiting", wrap = true} or false,
				k.button{key = "approve", label = "Approve this version", intent = "primary", dense = true, disabled = not p.mac,
					on_press = p.mac and deck.act("mod_approve", {id = m.id, hash = m.hash}) or nil}) or false,
			((m.errors or 0) > 0 or (m.last_error or "") ~= "") and section("errors", "Errors",
				m.status == "disabled_blame" and ui.text{key = "blamed", "3 errors in a row: quarantined", fg = "error", wrap = true} or false,
				(m.errors or 0) > 0 and ui.text{key = "count", m.errors .. (m.errors == 1 and " error in a row" or " errors in a row"), fg = "text_secondary"} or false,
				(m.last_error or "") ~= "" and ui.text{key = "last", m.last_error, fg = "error", wrap = true, code = true} or false) or false,
			section("used", "Activity", ui.text{key = "uses", uses .. ((m.last_used or "") ~= "" and " · last used " .. (m.last_used == "now" and "just now" or m.last_used) or " · not used yet"), fg = "text_secondary", tabular = true}),
			#acts > 0 and section("actions", "Its palette actions", ui.column(acts)) or false}}}
end

return ui.component{
	id = "deckhand.mod_detail",
	select = function(v)
		local nav = v.navigation or {}
		local d = nav.page_detail or {}
		local id = d.page == "mods" and (d.id or "") or ""
		local mods = ((v.atlas or {}).mods) or {}
		local mod
		for _, m in ipairs(mods.items or {}) do if m.id == id then mod = m end end
		local client = v.client or {}
		return {id = id, mod = mod, paused = mods.paused == true, enabled = mods.enabled ~= false, mac = (client.caps or {}).local_window == true,
			host = (v.status or {}).host_name or "Deckhand host"}
	end,
	render = function(p) return view(p, false) end,
	compact = function(p) return view(p, true) end,
}
