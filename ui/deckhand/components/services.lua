-- deckhand.services: the Services page (left tab "services", the Bridge's Services; docs/GUIDE.md
-- "Services"; docs/plans/mods-and-services.md §4.9). This Mac's services as cards: name, status
-- in words and colour, health, ports, since when it runs or how often it restarted, its last exit
-- and why it is where it is (the core's note); Start, Stop, Restart, Open, Logs and ⋯ (Edit,
-- Delete). Saving (New service…, Edit, Review…) and Delete are the user's at this Mac only
-- (service_save and service_delete are User_Here: a browser shows "at your Mac"). A service's log
-- opens beside the cards, or in their place on a narrow window or a phone; which one is the
-- core's (set_page_detail{page = "services"}, view.page_detail), and while it shows, the window
-- (ui_bridge_tail_tick) or the core for a browser (ui_supervisor_tail_tick) reads the log's next
-- bytes once a second (service_logs{id, since}): the replies come in their own view,
-- deck.view.service_log (never window.last_result, so they cannot replace another command's
-- answer), and the drawer appends them here. Every button is a core command. Reads
-- deck.view.services.
local k = ui.kit

-- Each status: its word, its tone (POLISH-V2.md Colour) and its glyph (kit.status_icon), in the
-- order the page lists them (failed first, stopped last: §4.9). services_page_test sweeps this.
local STATUS = {
	failed = {"Failed", "error", "error", 1},
	away = {"Away", "waiting", "offline", 2},
	unhealthy = {"Unhealthy", "error", "error", 3},
	waiting = {"Waiting", "waiting", "waiting", 4},
	backoff = {"Backoff", "waiting", "waiting", 4},
	starting = {"Starting", "running", "working", 5},
	running = {"Running", "done", "success", 5},
	stopping = {"Stopping", "running", "working", 5},
	stopped = {"Stopped", "muted", "stopped", 6},
}
local HEALTH = {ok = "health ok", failing = "health failing", unknown = "checking health"}
local KEEP = "Services need Keep sessions running"

-- What a card offers, from one place (services_page_test sweeps it against its own table):
-- start: stopped, failed or backing off; stop: anything due or running; restart: running ones;
-- open: a running one with an open URL, at this Mac. Start and Restart are off (with why) while
-- Keep sessions running is off or the file changed; none of them for a caller who may not.
local function offers(p, s)
	local st = s.status
	local o = {
		start = st == "stopped" or st == "failed" or st == "backoff",
		stop = st == "waiting" or st == "backoff" or st == "starting" or st == "running" or st == "unhealthy",
		restart = st == "starting" or st == "running" or st == "unhealthy",
		open = st == "running" and (s.open or "") ~= "",
	}
	if not p.may_run then o.start, o.stop, o.restart = false, false, false end
	o.why = not p.keep and KEEP or s.changed and "changed: review" or nil
	return o
end

local function name_of(s) return (s.name or "") ~= "" and s.name or s.id end

-- What it does now, in words: ports, since when it runs, restarts, the last exit.
local function facts(s)
	local parts = {}
	if #(s.ports or {}) > 0 then
		local ports = {}
		for _, port in ipairs(s.ports) do ports[#ports + 1] = ":" .. port end
		parts[#parts + 1] = table.concat(ports, " ")
	end
	if HEALTH[s.health] then parts[#parts + 1] = HEALTH[s.health] end
	if (s.since or "") ~= "" then parts[#parts + 1] = "up since " .. s.since end
	local n = s.restarts or 0
	if n > 0 then parts[#parts + 1] = n == 1 and "1 restart" or n .. " restarts" end
	local e = s.last_exit or {}
	if e.known then parts[#parts + 1] = (e.signal or 0) > 0 and "last exit: signal " .. e.signal or "last exit " .. (e.code or 0) end
	return table.concat(parts, " · ")
end

-- ---- what the core answered this window (or browser): kept per service, read in select ----

-- the log drawer's text per service id: {text, next, log, seq}; the replies appended in order (a
-- reset, a reply from another log, or one that does not start where the last ended, starts it
-- again)
local tails = {}
local TAIL_MAX = 64 * 1024
-- service_list{id}'s answer per id: {spec, changed, seq}: what Edit and Review… open
local specs = {}
-- the last service_save's answer: {seq, ok, error, id, note}
local saved = {seq = 0}
-- the last reply read from each channel: window.last_result's and service_log's own sequences
local seen = {result = 0, log = 0}

local function note(reply, channel)
	local seq = reply.seq or 0
	if seq <= seen[channel] then return end
	seen[channel] = seq
	local d = type(reply.data) == "table" and reply.data or {}
	if channel == "log" then
		if reply.command ~= "service_logs" or not reply.ok or not d.id then return end
		local t = tails[d.id]
		local text = d.text or ""
		-- appended only where the last ended, in the same log (another log: rotated since)
		if t and not d.reset and d.from == t.next and (d.log or "") == t.log then text = t.text .. text end
		if #text > TAIL_MAX then
			text = text:sub(#text - TAIL_MAX + 1)
			text = text:match("\n(.*)$") or text -- whole lines
		end
		tails[d.id] = {text = text, next = d.next or 0, log = d.log or "", seq = seq}
	elseif reply.command == "service_list" and reply.ok and type(d.service) == "table" then
		specs[d.service.id] = {spec = d.spec or "", changed = d.changed_spec, seq = seq}
	elseif reply.command == "service_save" then
		saved = {seq = seq, ok = reply.ok == true, error = reply.error or "", id = d.id, note = d.note}
	end
end

-- A new service's starting text: everything but the name commented out (saving it as it is says
-- what is missing; the save is the approval, so nothing runs that you did not write).
local TEMPLATE = [[# A program Deckhand keeps running on this Mac (the guide's Services).
name = ""
# description = "What it serves"
# argv = ["npm", "run", "dev"]    # the program and its arguments, or:
# cmd = "npm run dev"             # a command line, run by your login shell
# cwd = "~/src/app"               # where it runs (default: your home folder)
# ports = [5173]                  # the ports it listens on (1024-65535)
# health = "tcp:5173"             # healthy while something answers there
# open = "http://127.0.0.1:5173/" # what Open shows (one of its ports)
# restart = "on-failure"          # on-failure, always or never
# start = "deckhand"              # deckhand (when Deckhand starts) or manual
]]

-- ---- the page ----

local function bar(key, ink, glyph, text, action)
	return ui.row{key = key, w = "grow", gap = 10, align = "center", pad = {10, 14}, radius = "radius.lg", role = "status",
		bg = ink .. "/12", border = ink .. "/40",
		ui.icon{key = "glyph", name = k.status_icon(glyph), fg = ink},
		ui.text{key = "text", text, w = "grow", wrap = true}, action or false}
end

local function card(p, st, s, act)
	local name = name_of(s)
	local word, tone, glyph = table.unpack(STATUS[s.status] or STATUS.stopped)
	local o = offers(p, s)
	local open = p.detail == s.id
	local buttons = {key = "actions", label = "Actions for " .. name, gap = 6, wrap = true}
	local function add(b) buttons[#buttons + 1] = b end
	if o.open then
		add(k.button{key = "open", label = p.mac and "Open ↗" or "Open · at your Mac", dense = true, disabled = not p.mac,
			on_press = p.mac and act(deck.act("browser_open", {url = s.open}), true) or nil})
	end
	add(k.button{key = "logs", label = "Logs", dense = true, selected = open,
		on_press = act(deck.act("set_page_detail", {page = "services", id = open and "" or s.id}))})
	if o.start then
		add(k.button{key = "start", label = "Start", dense = true, intent = s.status == "failed" and "primary" or nil, disabled = o.why ~= nil,
			on_press = not o.why and act(deck.act("service_start", {id = s.id})) or nil})
	end
	if o.restart then
		add(k.button{key = "restart", label = "Restart", dense = true, disabled = o.why ~= nil,
			on_press = not o.why and act(deck.act("service_restart", {id = s.id})) or nil})
	end
	if o.stop then add(k.button{key = "stop", label = "Stop", dense = true, on_press = act(deck.act("service_stop", {id = s.id}))}) end
	if s.changed then
		add(k.button{key = "review", label = p.may_save and "Review…" or "Review · at your Mac", dense = true, fg = "waiting", disabled = not p.may_save,
			on_press = p.may_save and ui.intent("edit", {id = s.id}) or nil})
	end
	local more = st.more == s.id and k.menu{key = "service_menu", label = "Actions for " .. name, w = 220, on_toggle = ui.intent("more", {id = s.id}),
		k.menu_item{key = "edit", label = p.may_save and "Edit…" or "Edit · at your Mac", disabled = not p.may_save,
			on_press = p.may_save and ui.intent("edit", {id = s.id}) or nil},
		k.menu_item{key = "delete", label = p.may_delete and "Delete…" or "Delete · at your Mac", intent = "danger", disabled = not p.may_delete,
			on_press = p.may_delete and ui.intent("confirm", {id = s.id}) or nil}} or false
	local fact = facts(s)
	-- the key: the id with its "/" as ":" (a key path's "/" separates keys; a slug has neither)
	return ui.column{key = "service:" .. s.id:gsub("/", ":"), w = "grow", gap = 8, pad = 12, radius = "radius.lg", role = "listitem", label = name,
		bg = open and "sel" or "bg_panel", border = (s.status == "failed" or s.status == "unhealthy") and "error/45" or s.changed and "waiting/60" or "border",
		ui.row{key = "head", w = "grow", gap = 10, align = "center",
			ui.icon{key = "glyph", name = k.status_icon(glyph), fg = tone == "muted" and "text_secondary" or tone},
			ui.column{key = "title", w = "grow", gap = 2,
				ui.text{key = "name", name, weight = "medium", clip = true, elide = "end"},
				ui.row{key = "meta", w = "grow", gap = 6, align = "center", wrap = true,
					ui.badge{key = "status", word, tone = tone},
					s.changed and ui.badge{key = "changed", "changed: review", tone = "waiting"} or false,
					s.start == "manual" and ui.text{key = "manual", "starts when you say", size = "caption", fg = "text_secondary"} or false}},
			k.icon_button{key = "more", label = "More actions for " .. name, icon = "more", dense = true, selected = st.more == s.id, on_press = ui.intent("more", {id = s.id})}},
		more,
		(s.description or "") ~= "" and ui.text{key = "description", s.description, fg = "text_secondary", wrap = true, max_h = 54, clip = true} or false,
		fact ~= "" and ui.text{key = "facts", fact, size = "caption", fg = "text_secondary", tabular = true, wrap = true} or false,
		(s.note or "") ~= "" and ui.text{key = "note", s.note, size = "caption", fg = (s.status == "failed" or s.status == "unhealthy") and "error" or "text_secondary", wrap = true} or false,
		s.wildcard and ui.text{key = "wildcard", "Reachable from your network (listens on all addresses)", size = "caption", fg = "waiting", wrap = true} or false,
		o.why and (o.start or o.restart) and ui.text{key = "why", (o.why == KEEP and "Start and Restart: " .. KEEP:lower() or "Start and Restart wait until you review the change"),
			size = "caption", fg = "text_secondary", wrap = true} or false,
		k.toolbar(buttons)}
end

-- Failed first, then away, unhealthy, waiting, running, stopped, by name in each; once something
-- was done on the page, the order it showed then (st.order) until the page is left, as the Mods
-- page keeps it: a card never moves under the pointer.
local function ordered(p, st)
	local pos, n = {}, 0
	for id in (st.order or ""):gmatch("[^\n]+") do n = n + 1; pos[id] = n end
	local out = {}
	for _, s in ipairs(p.items) do out[#out + 1] = s end
	table.sort(out, function(a, b)
		local pa, pb = pos[a.id] or n + 1, pos[b.id] or n + 1
		if pa ~= pb then return pa < pb end
		local ra, rb = (STATUS[a.status] or STATUS.stopped)[4], (STATUS[b.status] or STATUS.stopped)[4]
		if ra ~= rb then return ra < rb end
		local na, nb = name_of(a):lower(), name_of(b):lower()
		if na ~= nb then return na < nb end
		return a.id < b.id
	end)
	return out
end

local function find(p, id)
	for _, s in ipairs(p.items) do if s.id == id then return s end end
end

-- The log drawer: the end of the log, newest at the bottom, in the monospace face; Copy.
local function drawer(p, compact)
	local s = find(p, p.detail)
	local close = k.icon_button{key = "close", label = "Close log", icon = "close", dense = true,
		on_press = deck.act("set_page_detail", {page = "services", id = ""})}
	local word, tone = table.unpack(STATUS[(s or {}).status] or STATUS.stopped)
	local tail = p.tail
	local body
	if not s then
		body = k.feedback{key = "gone", label = "This service is not there any more."}
	elseif not tail then
		body = k.feedback{key = "loading", kind = "loading", label = "Reading its log…"}
	elseif tail.text == "" then
		body = k.feedback{key = "empty", label = "Nothing in its log yet."}
	else
		-- the end of the text at the bottom: what overflows goes off the top (the log follows)
		body = ui.column{key = "tail", w = "grow", grow = 1, justify = "end", clip = true, pad = {8, 12}, bg = "bg_field", radius = "radius.md",
			ui.text{key = "text", tail.text, code = true, wrap = true, size = "caption", w = "grow"}}
	end
	return ui.column{key = "service_log", grow = 1, gap = 0, role = "region", label = (s and name_of(s) or p.detail) .. " log",
		ui.row{key = "header", w = "grow", gap = 10, align = "center", pad = compact and {10, 56, 10, 12} or {14, 16},
			ui.column{key = "title", w = "grow", gap = 2,
				ui.text{key = "name", s and name_of(s) or p.detail, size = "title", weight = "medium", role = "heading", clip = true, elide = "end"},
				ui.text{key = "what", "Log · follows while open", size = "caption", fg = "text_secondary"}},
			s and ui.badge{key = "status", word, tone = tone} or false, close},
		ui.separator{key = "line"},
		ui.row{key = "tools", w = "grow", gap = 6, pad = {8, 16}, align = "center",
			k.button{key = "copy", label = "Copy", dense = true, disabled = not s,
				on_press = s and {kind = "native", action = "service_logs_copy", args = {id = s.id}} or nil},
			ui.spacer{key = "gap", grow = 1},
			tail and ui.text{key = "size", (tail.text and #tail.text or 0) >= TAIL_MAX and "the last 64 KiB" or "", size = "caption", fg = "text_secondary"} or false},
		ui.column{key = "body", w = "grow", grow = 1, pad = {0, 16, 16, 16}, body}}
end

-- The editor (New service…, Edit…, Review…): service.toml's text, saved by service_save (the
-- save is the approval). Open until its save comes back ok; its error stays under the text.
local function editor(p, st, compact)
	local e = st.edit
	local saved = p.saved
	if not e or (saved.ok and saved.seq > (e.sent or math.huge)) then return false end
	local spec = e.id ~= "" and p.specs[e.id] or nil
	local text = e.draft or (e.id == "" and TEMPLATE) or (spec and (spec.changed or spec.spec)) or nil
	local s = e.id ~= "" and find(p, e.id) or nil
	local failed = saved.seq > (e.sent or math.huge) and not saved.ok and saved.error ~= "" and saved.error or nil
	local cancel = ui.intent("cancel")
	return k.dialog{key = "service_editor", label = e.id == "" and "New service" or "Edit " .. (s and name_of(s) or e.id), w = compact and "grow" or 640, max_h = 720,
		on_toggle = cancel,
		ui.text{key = "help", "Saving at your Mac approves exactly this text: Deckhand runs it as written, and asks again after any change.", fg = "text_secondary", wrap = true},
		s and s.changed and ui.text{key = "changed", "Its service.toml changed outside Deckhand: this is the new text. The approved version keeps running until you save.", fg = "waiting", wrap = true} or false,
		text and ui.field{key = "toml", label = "service.toml", value = text, code = true, wrap = true, min_h = 260, max_h = 440, w = "grow", bg = "bg_field",
			on_change = ui.intent("draft")} or k.feedback{key = "loading", kind = "loading", label = "Reading its service.toml…"},
		failed and ui.text{key = "error", failed, role = "alert", live = "assertive", fg = "error", wrap = true} or false,
		footer = k.toolbar{key = "footer", label = "Save or cancel",
			k.button{key = "cancel", label = "Cancel", on_press = cancel},
			k.button{key = "save", label = "Save", intent = "primary", save_key = true, disabled = not text or not p.may_save,
				on_press = text and p.may_save and ui.intent("save", {id = e.id, toml = text, seq = p.seq}) or nil}}}
end

local function confirm(p, st)
	local s = st.confirm ~= "" and find(p, st.confirm) or nil
	if not s then return false end
	local keep = ui.intent("confirm", {id = ""})
	return k.dialog{key = "delete_confirm", label = "Delete " .. name_of(s) .. "?", w = 440, on_toggle = keep,
		ui.text{key = "what", "It stops, and its service.toml, its logs and its record are removed.", wrap = true},
		footer = k.toolbar{key = "footer", label = "Delete or keep",
			k.button{key = "keep", label = "Keep it", on_press = keep},
			k.button{key = "delete", label = "Delete", intent = "danger",
				on_press = ui.intent("delete", {id = s.id, open = p.detail == s.id})}}}
end

local function body(p, st, compact)
	local list = ordered(p, st)
	local shown = {}
	for _, s in ipairs(list) do shown[#shown + 1] = s.id end
	local order = table.concat(shown, "\n")
	-- every press on a card goes through "act": it keeps this order first (st.order); leave: the
	-- page gives way to the session a page opens in
	local function act(action, leave) return ui.intent("act", {action = action, order = order, leave = leave}) end
	local running = 0
	for _, s in ipairs(p.items) do if s.status == "running" then running = running + 1 end end
	local log = p.detail ~= "" and not compact and not p.narrow
	local full = p.detail ~= "" and (compact or p.narrow)
	local cols = (compact or p.narrow or log) and 1 or 2
	local grid = {key = "cards", w = "grow", gap = 12, role = "list", label = "Services"}
	for i = 1, #list, cols do
		local row = {key = "row:" .. ((i - 1) // cols + 1), w = "grow", gap = 12, align = "stretch"}
		for j = i, i + cols - 1 do
			row[#row + 1] = list[j] and card(p, st, list[j], act) or ui.spacer{key = "pad:" .. j, w = "grow"}
		end
		grid[#grid + 1] = ui.row(row)
	end
	local new = k.button{key = "new", label = p.may_save and "New service…" or "New service · at your Mac", dense = true, disabled = not p.may_save or #p.items >= p.max,
		on_press = p.may_save and #p.items < p.max and ui.intent("edit", {id = ""}) or nil}
	local header = ui.column{key = "page_header", w = "grow", gap = 6,
		-- a phone keeps the top right corner free for the browser's own button (web app.css .device-btn)
		ui.row{key = "head", w = "grow", gap = 8, align = "center", pad = compact and {0, 44, 0, 0} or nil,
			ui.icon{key = "glyph", name = "refresh", fg = "green"}, -- the Services area's colour
			ui.text{key = "title", "Services", size = "heading", weight = "semibold", role = "heading", w = "grow"},
			not compact and #p.items > 0 and new or false,
			compact and k.button{key = "back", label = "← Back", intent = "quiet", on_press = deck.act("set_left_tab", {tab = "sessions", keep_layout = true})} or false},
		ui.text{key = "summary", p.loading and "Loading…" or #p.items == 0 and "No services" or #p.items .. (#p.items == 1 and " service" or " services") .. " · " .. running .. " running",
			fg = "text_secondary", tabular = true},
		compact and #p.items > 0 and new or false,
		not p.may_save and ui.text{key = "here", "Add, edit and delete services at your Mac · " .. p.host, size = "caption", fg = "text_secondary", wrap = true} or false}
	local content
	if p.loading then
		content = k.feedback{key = "loading", kind = "loading", label = "Loading services…"}
	elseif #p.items == 0 then
		content = k.empty{key = "empty", icon = "refresh", label = "No services",
			desc = "A service keeps a program like a local web server running, even after a restart of your Mac: Deckhand starts it, restarts it when it crashes and keeps its log.",
			action = new}
	else
		content = ui.column(grid)
	end
	local saved = p.saved
	local notice = (saved.ok and saved.note and saved.seq > (st.noted or 0)) and saved.note or nil
	local page = ui.scroll{key = "page", grow = 1, ui.column{key = "frame", w = "grow", align = "center", pad = compact and 12 or {24, 32, 32, 32},
		ui.column{key = "body", w = "grow", max_w = 1100, gap = compact and 12 or 16,
			header,
			not p.keep and bar("keep", "waiting", "waiting", KEEP .. " (Settings › Sessions & files): while it is off, none starts.",
				k.button{key = "turn_on", label = "Turn on…", dense = true, on_press = deck.act("set_focus", {widget = "settings:keep_sessions"})}) or false,
			notice and bar("saved", "waiting", "waiting", "Saved. " .. notice, k.button{key = "ok", label = "OK", dense = true, on_press = ui.intent("noted", {seq = saved.seq})}) or false,
			content}}}
	local layers = {editor(p, st, compact) or false, confirm(p, st) or false}
	if full then
		return ui.column{key = "services_page", grow = 1, bg = "bg_app", drawer(p, compact), table.unpack(layers)}
	end
	return ui.row{key = "services_page", grow = 1, bg = "bg_app", align = "stretch",
		ui.column{key = "main", grow = 1, page},
		log and ui.separator{key = "divider"} or false,
		log and ui.column{key = "drawer", w = 480, bg = "bg_panel", role = "region", label = "Service log", drawer(p, compact)} or false,
		table.unpack(layers)}
end

return ui.component{
	id = "deckhand.services",
	-- order: the cards' order kept for this visit (ids, one per line; "" none yet): never saved;
	-- edit: the editor ({id, draft, sent}); confirm: the service Delete asks about
	state = {schema = 1, defaults = {more = "", order = "", confirm = "", noted = 0}},
	select = function(v)
		local sv = v.services
		local nav = v.navigation or {}
		local client = v.client or {}
		local mac = (client.caps or {}).local_window == true
		local reply = (v.window or {}).last_result or {}
		note(reply, "result")
		note(v.service_log or {}, "log")
		local detail = (nav.page_detail or {}).page == "services" and (nav.page_detail.id or "") or ""
		local t = tails[detail]
		local copy = {}
		for id, x in pairs(specs) do copy[id] = {spec = x.spec, changed = x.changed} end
		return {
			loading = sv == nil, items = (sv or {}).items or {}, max = (sv or {}).max or 32, keep = (sv or {}).keep_sessions ~= false,
			may_run = (sv or {}).may_run ~= false, may_save = (sv or {}).may_save == true, may_delete = (sv or {}).may_delete == true,
			mac = mac, host = (v.status or {}).host_name or "Deckhand host", detail = detail, seq = reply.seq or 0,
			tail = t and {text = t.text} or nil, specs = copy, saved = {seq = saved.seq, ok = saved.ok, error = saved.error, note = saved.note},
			wide = (client.width_class or "wide") == "wide", narrow = client.width_class == "narrow", compact = client.profile == "compact",
		}
	end,
	render = function(p, st) return body(p, st, false) end,
	compact = function(p, st) return body(p, st, true) end,
	intents = {
		more = function(st, a) st.more = st.more ~= a.id and a.id or "" end,
		act = function(st, a)
			if st.order == "" and a.order then st.order = a.order end
			st.more = ""
			deck.actions.dispatch(a.action)
			if a.leave then deck.actions.dispatch(deck.act("set_left_tab", {tab = "sessions", keep_layout = true})) end
		end,
		-- Edit…, Review…, New service…: its approved text (or the changed file's) from service_list
		edit = function(st, a)
			st.more = ""
			st.edit = {id = a.id}
			if a.id ~= "" then deck.actions.dispatch(deck.act("service_list", {id = a.id})) end
		end,
		draft = function(st, a) if st.edit then st.edit.draft = a.value or "" end end,
		save = function(st, a)
			if not st.edit then return end
			-- the text as typed (its last change came before this press), else what showed
			local toml = st.edit.draft or a.toml
			st.edit.draft, st.edit.sent = toml, a.seq or 0
			local args = {toml = toml}
			if (a.id or "") ~= "" then args.id = a.id end
			deck.actions.dispatch(deck.act("service_save", args))
		end,
		cancel = function(st) st.edit = nil end,
		confirm = function(st, a) st.more, st.confirm = "", a.id or "" end,
		delete = function(st, a)
			st.confirm = ""
			if a.open then deck.actions.dispatch(deck.act("set_page_detail", {page = "services", id = ""})) end
			deck.actions.dispatch(deck.act("service_delete", {id = a.id}))
		end,
		noted = function(st, a) st.noted = a.seq or 0 end,
	},
}
