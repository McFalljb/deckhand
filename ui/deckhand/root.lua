-- The root places each stock slot and exactly one canvas. The work bar never owns panes.
-- The overlays a shortcut or a menu opens by focus (set_focus{widget}: ⌘K the palette, the menus'
-- New Session, Fleet, Usage, the bell, Edit UI, New Dry Dock, and the first run's Set up Deckhand):
-- a modal dialog over the desk; Esc (its toggle) gives the keyboard back to the pane. Settings
-- opens on "settings", and on "shortcuts" at its Keyboard section.
local OVERLAYS = {
	palette = {title = "Quick switch", component = "deckhand.palette"},
	picker = {title = "Start work", component = "deckhand.picker"},
	fleet = {title = "Fleet", component = "deckhand.fleet"},
	usage = {title = "Usage", component = "deckhand.usage"},
	notifications = {title = "Notifications", component = "deckhand.notifications"},
	edit_ui = {title = "Edit UI", component = "deckhand.edit_ui"},
	setup = {title = "Set up Deckhand", component = "deckhand.setup"},
	dry_dock = {title = "New Dry Dock", component = "deckhand.dry_dock_create"},
}

local SURFACE = {shell = "terminal", pi = "terminal", claude = "terminal", editor = "editor", browser = "browser",
	app = "app", markdown = "markdown", changes = "diff"}

local function surface(p, tab, kind_name, focused, i, weight)
	local kind = SURFACE[kind_name ~= "" and kind_name or "shell"]
	local files = p.mac and (kind == "terminal" or kind == "editor" or kind == "markdown")
	local drop = ui.intent("pane_drop", {accept_drag = true, pane = i, accept_files = files or nil,
		tab_id = kind == "terminal" and tab or nil, focused = focused, split_axes = p.split_axes and p.split_axes[tostring(i)]})
	if kind == nil then
		return ui.column{key = "pane:" .. i, on_drop = drop, grow = weight or 1, align = "center", justify = "center",
			ui.text{key = "other", "This tab is drawn by its own view", tone = "muted"}}
	end
	local key = focused and (kind == "terminal" and "terminal" or kind) or ("pane:" .. i)
	if kind == "terminal" and p.offline then
		return ui.column{key = key, grow = weight or 1, align = "center", justify = "center",
			ui.column{key = "notice", w = "grow", max_w = 380,
				ui.kit.feedback{key = "offline", kind = "unavailable", label = "Output unavailable",
					detail = p.offline .. " is offline. Reconnect to see session output."}}}
	end
	-- A Changes tab is not a document comparison. Render this device's selected
	-- unified diff, not the native window's editor surface or another pane's text.
	if kind == "diff" and p.web then
		local f = focused and p.change or nil
		local notice = not f and "Select a changed file" or f.diff_loading and "Loading diff…" or f.diff_notice
		return ui.column{key = key, on_drop = drop, grow = weight or 1, min_w = 200, min_h = 120,
			notice and notice ~= "" and ui.text{key = "notice", notice, tone = "muted", pad = {12, 16}, wrap = true} or false,
			f and (f.diff or "") ~= "" and ui.scroll{key = "diff_scroll", grow = 1,
				ui.diff{key = "selected_diff", view = f.diff, w = "grow"}} or false}
	end
	return ui.surface{key = key, kind = kind, view = "tab:" .. tab, grow = weight or 1, min_w = 200, min_h = 120, on_drop = drop}
end

-- The core's layout tree as nested splits: each split its direction (right: side by side; down:
-- stacked), its set_split id as the ratio key and its children's shares as grow weights.
local function layout(p, n, weight, depth, top)
	if type(n) ~= "table" or depth > 16 then return nil end
	if n.pane ~= nil then
		local pane
		for _, x in ipairs(p.leaves) do if x.id == n.pane then pane = x end end
		if pane == nil or (pane.active or 0) == 0 then return nil end
		return surface(p, pane.active, pane.kind or "", pane.active == p.active, pane.id, weight)
	end
	local share = n.per_100k and n.per_100k / 100000 or (n.per_mille or 500) / 1000
	share = math.min(math.max(share, 0.05), 0.95)
	local a, b = layout(p, n.a, share, depth + 1), layout(p, n.b, 1 - share, depth + 1)
	if a == nil then return layout(p, n.b, weight, depth + 1, top) end -- one side shows nothing: the other takes its place
	if b == nil then return layout(p, n.a, weight, depth + 1, top) end
	-- a divider the hand moved (a drag, its keys, a double-click evening it): the core's set_split,
	-- the ratio as its value (the window sends it as "ratio"), so the layout keeps it and restores it
	return ui.split{key = top and "panes" or ("split:" .. tostring(n.split)), grow = weight, dir = n.dir == "down" and "vertical" or nil,
		ratio_key = "split:" .. tostring(n.split), on_change = deck.act("set_split", {split = n.split}), a, b}
end

local function panes(p, compact)
	if p.active == 0 then
		local component = p.open and "deck" or "welcome"
		return ui.column{key = "no_session", grow = 1, ui.use("deckhand." .. component, {key = component, grow = 1})}
	end
	local list = p.leaves
	if compact or #list < 2 or p.zoomed ~= 0 then
		return surface(p, p.active, p.kind, true, p.focused)
	end
	local tree = p.layout and layout(p, p.layout, 1, 0, true)
	if tree ~= nil then return tree end
	local leaves = {}
	for _, pane in ipairs(list) do
		if pane.active ~= 0 then leaves[#leaves + 1] = surface(p, pane.active, pane.kind or "", pane.active == p.active, pane.id) end
	end
	return ui.split{key = "panes", grow = 1, ratio_key = "session:" .. p.session, table.unpack(leaves)}
end

local function canvas(p, compact)
	if p.left_tab == "docks" then return ui.use("deckhand.dry_dock_create", {key = "yard", grow = 1}) end
	if p.left_tab == "inventory" then return panes(p, compact) end
	if p.left_tab == "all_jobs" then return ui.use("deckhand.jobs", {key = "all_jobs", grow = 1}) end
	if p.left_tab == "mods" then return ui.use("deckhand.mods", {key = "mods", grow = 1}) end
	if p.left_tab == "services" then return ui.use("deckhand.services", {key = "services", grow = 1}) end
	if p.left_tab == "files" or p.left_tab == "changes" then return ui.use("deckhand.ide", {key = "ide", grow = 1}) end
	if p.left_tab == "project_settings" or (p.workspace and (p.left_tab == "jobs" or p.left_tab == "tools")) then
		return ui.use("deckhand.project_settings", {key = "project_settings", grow = 1})
	end
	if p.left_tab == "tools" then return ui.column{key = "tools", grow = 1, ui.use("deckhand.agent_setup", {key = "project:" .. p.project, grow = 1})} end
	if p.left_tab == "jobs" then
		return ui.slot("workspace.jobs", {key = "jobs", grow = 1,
			fallback = ui.text{key = "jobs_empty", "Jobs appear here (Atlas › Jobs keeps running them meanwhile)", tone = "muted"}})
	end
	return p.atlas and ui.use("deckhand.atlas", {key = "atlas", grow = 1}) or panes(p, compact)
end

-- A modal sheet must not trap the core's protected confirmation behind it. On the desk itself only
-- a browser points to its bar (in the page's flow, below the desk): the Mac's window lays the desk
-- out below its own bar (ui.odin), so a card here would only sit under it.
local function approvals(p, modal, session_modal)
	if modal ~= (session_modal or p.settings or p.overlay == "setup" or p.sheet) then return nil end
	if not modal and p.mac then return nil end
	local kids = {}
	for _, c in ipairs(p.confirmations) do
		kids[#kids + 1] = ui.native{key = "approve:" .. c.id, kind = "approval", ref = "confirmation:" .. c.id, label = c.summary}
	end
	if #kids == 0 then return nil end
	local bar = ui.column{key = "approvals", gap = 4, role = "alert", table.unpack(kids)}
	return modal and ui.dialog{key = "approval", title = "Approval needed", modal = true, bar} or bar
end

local function overlay(p, compact)
	local o = OVERLAYS[p.overlay]
	if o == nil or p.overlay == "setup" and not p.setup then return nil end
	if p.overlay == "picker" then
		-- With the Bridge visible, its library links already own this slot.
		if compact or not p.left then return ui.slot("picker.library", {key = "library_links"}) end
		return nil
	end
	if p.overlay == "fleet" then return ui.column{key = "overlay:fleet", ui.use(o.component, {key = p.overlay})} end
	-- closing Set up Deckhand is its Skip (setup_sheet: it opens by itself no more)
	local close = p.overlay == "setup" and deck.act("setup_sheet", {open = false}) or deck.act("set_focus", {widget = ""})
	if p.overlay == "dry_dock" then
		return ui.dialog{key = "overlay:dry_dock", dismiss = compact == true and p.web, w = compact and "grow" or 968, pad = 1, gap = 1, modal = true, on_toggle = close,
			ui.use(o.component, {key = p.overlay})}
	end
	return ui.dialog{key = "overlay:" .. p.overlay, title = o.title, modal = true, dismiss = p.overlay ~= "setup", on_toggle = close,
		ui.use(o.component, {key = p.overlay})}
end

local function N(ctor, props, ...)
	for i = 1, select("#", ...) do
		local c = select(i, ...)
		if c then props[#props + 1] = c end
	end
	return ctor(props)
end

-- Both ratios belong to the window. Only pane splits report changes to core.
local function rails(p)
	-- The outer split always reserves the same share for the navigator. Only
	-- the inner split divides the remaining space with the Inspector.
	-- Preserve Study 06's reference split (260 of 1396 at the default).
	-- Scale both outer weights alike so the first also gives the preferred
	-- maximum in logical points, without changing the Inspector's share.
	local preferred = math.max(200, p.left_width)
	local left_weight = math.max(200, preferred - 40)
	local right_weight = math.max(240, 281.5 + p.right_width - 320)
	local rest = p.left and 1396 - left_weight or 1396
	local outer_rest = rest * preferred / left_weight
	local inspect = not p.global and not p.welcome
	local right = inspect and not p.overlay_rails and (p.right or p.inspect)
	local body = ui.column{key = "work", grow = right and rest - right_weight or outer_rest, h = p.mac and (p.left or right) and "100%" or nil, min_w = 480, bg = "bg_app",
		ui.use("deckhand.update_bar", {key = "update_bar"}),
		ui.use("deckhand.handoff", {key = "handoff"}),
		not p.global and ui.slot("workspace.work", {key = "work.bar"}) or false,
		canvas(p, false),
	}
	if right then
		body = ui.split{key = "rail:right", ratio_key = "rail:right", grow = outer_rest, h = p.mac and p.left and "100%" or nil, min_w = 720, body,
			on_change = p.mac and ui.intent("resize", {side = "right", width = p.right_width}) or nil,
			on_toggle = p.mac and deck.act("set_layout", {right_width = 320}) or nil,
			ui.slot("workspace.inspector", {key = "inspector", grow = right_weight, min_w = 240, bg = "bg_sidebar",
				on_drop = p.mac and ui.intent("rail_drop", {ignore_files = true}) or nil})}
	end
	if not p.left then return body end
	return ui.split{key = "rail:left", ratio_key = "rail:left", grow = 1,
		on_change = p.mac and ui.intent("resize", {side = "left", width = p.left_width}) or nil,
		on_toggle = p.mac and deck.act("set_layout", {left_width = 300}) or nil,
		ui.slot("workspace.navigator", {key = "navigator", grow = preferred, min_w = 200, h = p.mac and "100%" or nil, bg = "bg_sidebar",
			on_drop = p.mac and ui.intent("rail_drop", {accept_files = true, folders_only = true}) or nil,
			fallback = ui.text{"No navigator", tone = "muted"}}), body}
end

-- Keep the compact header's dependencies out of the desktop selector.
local function session_info(v, cur, active)
	local tv, session, tab = v.tabs or {}, {}, {}
	local info = {tabs = {}, count = 0, comments = tv.pending_comments or 0}
	for _, x in ipairs((v.sessions or {}).open or {}) do
		if x.id == cur then session = x
		elseif not x.home and x.attention_tier == "needs_you" then info.waiting = true end
	end
	for _, t in ipairs(tv.items or {}) do
		if t.session == cur then
			info.tabs[#info.tabs + 1] = {id = t.id, title = t.title, kind = t.kind}
			if t.id == active then tab = t end
			if t.kind == "shell" then info.shell = info.shell or t.id end
			if t.kind == "pi" or t.kind == "claude" then info.agent = info.agent or t.id end
		end
	end
	info.count = #info.tabs
	for _, agent in ipairs((v.agents or {}).items or {}) do
		if agent.session == cur then
			for _, panel in ipairs(agent.panels or {}) do
				if panel.id == "subagents" or panel.id == "crew" then
					for _, row in ipairs(panel.rows or {}) do
						-- Detail lines and nested workflow steps belong to the card above them.
						local card = (row.id or "") ~= "" or (row.badge or "") ~= ""
						if card and not row.head and (row.indent or 0) == 0 and row.badge ~= "closed" then info.count = info.count + 1 end
					end
				end
			end
		end
	end
	info.status = session.error and "error" or (session.waiting or session.question or session.attention_tier == "needs_you") and "waiting"
		or session.working and "running" or "done"
	info.title = (session.title or "") ~= "" and session.title or tv.session_title or "Untitled"
	info.model = tab.model or ""
	info.output = (tab.title or "") ~= "" and tab.title or tab.kind or "terminal"
	for _, x in ipairs((v.workspaces or {}).items or {}) do
		if x.id == (v.status.session_project or session.project) then info.project = (x.name or "") ~= "" and x.name or x.label end
	end
	return info
end

local function session_head(p)
	local s = p.info
	local function dot(key, color)
		return ui.row{key = key, w = 8, h = 8, radius = "radius.md", bg = color, label = color}
	end
	local function trigger(key, icon, label, badge)
		return ui.button{key = key, icon = icon, label = label, hide_label = true, w = 38, h = 36, pad = 0,
			on_press = ui.intent("sheet", {name = key, session = p.session}), badge or false}
	end
	return ui.row{key = "session_head", h = 38, bg = "bg_sidebar", border = "border", pad = {0, 4}, gap = 4, align = "center",
		ui.button{key = "back", icon = "chevron_left", label = "Back to sessions", hide_label = true, w = 32, h = 36, pad = 0, fg = "accent",
			on_press = ui.intent("back"), s.waiting and dot("waiting_dot", "waiting") or false},
		dot("status_dot", s.status),
		ui.text{key = "title", p.kind == "shell" and ("Shell · " .. (s.project or s.title)) or s.title, elide = "end", w = "grow"},
		trigger("tabs", "layers", "Tabs · " .. s.count, ui.text{key = "count", tostring(s.count), bg = "accent", fg = "text_on_accent", radius = "radius.md"}),
		trigger("read", "file_doc", "Read"),
		trigger("actions", "more", "Actions", s.comments > 0 and dot("comments_dot", "accent"))}
end

local function session_sheet(p, name)
	local s, kids = p.info, {}
	local close = ui.intent("sheet", {name = "", session = p.session})
	local function focus(id)
		return ui.intent("switch_tab", {tab = id, session = p.session})
	end
	if name == "tabs" then
		kids[1] = ui.row{key = "switch", gap = 6,
			s.agent and ui.button{key = "agent", label = "Agent", on_press = focus(s.agent)} or false,
			ui.button{key = "shell", label = "Shell", on_press = focus(s.shell)}}
		for _, t in ipairs(s.tabs) do
			kids[#kids + 1] = ui.button{key = "tab:" .. t.id, label = (t.title or "") ~= "" and t.title or t.kind,
				selected = t.id == p.active, on_press = focus(t.id)}
		end
	elseif name == "read" then
		kids = {ui.text{key = "title", s.title, wrap = true},
			ui.text{key = "status", s.status .. (s.model ~= "" and " · " .. s.model or ""), tone = "muted", wrap = true},
			ui.text{key = "output", "Close to read the live output in " .. s.output .. ".", wrap = true}}
	else
		if SURFACE[p.kind] == "terminal" then
			local function device(id, label)
				return ui.button{key = id, label = label, on_press = ui.intent("palette_device", {id = id, tab = p.active, doc = 0, line = 0})}
			end
			kids = {ui.row{key = "font", gap = 6, align = "center", ui.text{key = "size", "Font size", w = "grow"},
				device("text_smaller", "A−"), device("text_bigger", "A+")}, device("term_copy", "Copy terminal"),
				device("term_select", "Select text"), device("term_paste", "Paste"), device("term_interrupt", "Interrupt (^C)")}
		end
		kids[#kids + 1] = ui.button{key = "inspect_ui", label = "Inspect UI", on_press = ui.intent("inspect_ui", {web = p.web})}
	end
	return ui.dialog{key = "session_sheet", title = ({tabs = "Tabs", read = "Read", actions = "Actions"})[name], modal = true, dismiss = true, on_toggle = close,
		ui.scroll{key = "items", gap = 6, table.unpack(kids)}, ui.button{key = "close", label = "Close", on_press = close}}
end

return ui.component{
	id = "deckhand.root",
	state = {schema = 1, defaults = {sheet = "", session = 0}},
	select = function(v)
		local st, pv, av = v.status or {}, v.panes or {}, v.attention or {}
		local cur = st.current_session or 0
		local tab = st.left_tab or (v.files or {}).left_tab or "sessions"
		local active = st.active_tab or 0
		local leaves, zoomed, tree, kind, focused, split_axes = {}, 0, nil, "", 0, nil
		for _, x in ipairs(pv.sessions or {}) do
			if x.session == cur then
				if tab == "files" and x.ide then x = x.ide end
				active = x.active or active
				leaves, zoomed, tree, kind = {table.unpack(x.panes or {})}, x.zoomed or 0, x.layout, x.active_kind or ""
				focused = x.focused or (leaves[1] or {}).id or 0
				split_axes = x.split_axes
				table.sort(leaves, function(a, b) return (a.slot or 0) < (b.slot or 0) end)
			end
		end
		local client = v.client or {}
		-- A compact client can have the tab projection before the pane layout.
		if client.profile == "compact" and tab == "sessions" and kind == "" and active ~= 0 then
			for _, t in ipairs((v.tabs or {}).items or {}) do
				if t.session == cur and t.id == active then kind = t.kind or ""; break end
			end
		end
		local web = not (client.caps or {}).local_window
		local overlay_rails = client.profile ~= "compact" and (client.width_class or "wide") ~= "wide"
		local offline
		if not web and (st.machine or 0) ~= 0 then
			for _, m in ipairs((v.workspaces or {}).machines or {}) do
				if m.no == st.machine and m.status == "offline" then offline = m.name; break end
			end
		end
		local change
		if web and kind == "changes" then
			local c = (v.files or {}).changes or {}
			if c.selected == st.active_tab then
				for _, f in ipairs(c.files or {}) do if f.selected then change = f; break end end
			end
		end
		local fw = st.focus_widget or ""
		-- window.request outlives its overlay, including native Escape and Cmd-K.
		-- The inactive component observes it without mounting any dialog controls.
		local window = v.window or {}
		local id = (window.request or {}).id or ""
		local reply = window.last_result or {}
		local code = reply.ok == false and (reply.data or {}).code
		local target = id == "peek_next_needing_you" and "fleet" or
			(id == "new_session_flags" or id:match("^new_%a+_tab_flags$")) and "picker"
		local library = id == "new_chat" or id == "new_session" or id == "projects" or id == "rename_project"
		local open = (st.session_count or 0) > 0
		if cur == 0 and not st.session_count then
			for _, x in ipairs((v.sessions or {}).open or {}) do if not x.home then open = true; break end end
		end
		local global = tab == "docks" or tab == "inventory" or tab == "all_jobs" or tab == "mods" or tab == "services"
		local welcome = tab == "sessions" and cur == 0 and active == 0 and not open and fw ~= "atlas" and not st.home_open
		local settings = tab == "inventory" or fw == "settings" or fw == "settings_tools" or fw == "settings_crew" or fw == "settings_mods" or fw == "settings_instructions" or fw == "shortcuts"
		local atlas = fw == "atlas" or st.home_open == true or kind == "atlas_view"
		local session = client.profile == "compact" and tab == "sessions" and not atlas and kind ~= "changes"
			and cur ~= 0 and active ~= 0 and not global and not welcome
		return {
			info = session and session_info(v, cur, active) or nil,
			setup = not web or window.setup ~= nil,
			launch = (code == "project_account_unavailable" or code == "project_harness_unreadable") and reply.seq or nil,
			overlay_rails = overlay_rails, inspect = fw == "inspector", sheet = overlay_rails and fw == "inspector" and not global and not welcome,
			web = web, offline = offline, change = change, session = cur, focused = focused, split_axes = split_axes, open = open, active = active, leaves = leaves, layout = tree, kind = kind, zoomed = zoomed,
			left_tab = tab, project = st.session_project or 0, workspace = st.workspace ~= nil, global = global,
			atlas = atlas,
			welcome = welcome,
			settings = settings, confirmations = av.confirmations or {},
			-- ⌘B and ⌥⌘B: the navigator and the inspector (shown unless the layout says closed)
			left = st.left_open ~= false, right = st.right_open ~= false,
			mac = not web, left_width = st.left_width or 300, right_width = st.right_width or 320,
			overlay = OVERLAYS[fw] and fw or "", idle = target and target ~= fw and OVERLAYS[target].component
				or library and fw ~= "picker" and "deckhand.projects",
		}
	end,
	intents = {
		back = function(st)
			st.sheet = ""
			deck.actions.dispatch(deck.act("show_no_session", {}))
		end,
		sheet = function(st, a) st.sheet, st.session = st.session == a.session and st.sheet == a.name and "" or a.name, a.session end,
		switch_tab = function(st, a)
			st.sheet = ""
			deck.actions.dispatch(a.tab and deck.act("focus_tab", {tab_id = a.tab}) or deck.act("new_shell_tab", {session = a.session}))
		end,
		palette_device = function(st, a)
			if a.id ~= "text_smaller" and a.id ~= "text_bigger" then st.sheet = "" end
		end,
		inspect_ui = function(st, a)
			st.sheet = ""
			if not a.web then deck.actions.dispatch{kind = "native", action = "inspect_ui"} end
		end,
		rail_drop = function(_, a)
			if a.folders_only then
				for _, path in ipairs(a.folders or {}) do deck.actions.dispatch(deck.act("add_project", {cwd = path})) end
			end
		end,
		pane_drop = function(_, a)
			local src = a.payload
			if src and src.kind == "tab" then
				if a.zone == "center" then
					if src.pane ~= a.pane then deck.actions.dispatch(deck.act("move_tab", {tab_id = src.id, pane = a.pane})) end
				else
					local axis = (a.zone == "left" or a.zone == "right") and "x" or "y"
					if a.split_axes and not (a.split_axes[tostring(src.pane)] or ""):find(axis, 1, true) then return end
					local dir = ({top = "up", bottom = "down"})[a.zone] or a.zone
					deck.actions.dispatch(deck.act("split_pane", {tab_id = src.id, pane = a.pane, direction = dir}))
				end
			elseif a.file then
				deck.actions.dispatch{kind = "native", action = "drop_open", args = {path = a.file, pane = not a.focused and a.pane or nil}}
			elseif a.text then
				deck.actions.dispatch(deck.act("send_text", {tab_id = a.tab_id, text = a.text, generated = true}))
			end
		end,
		resize = function(_, a)
			if not a.delta then return end
			local width = math.floor(a.width + (a.side == "left" and a.delta or -a.delta) + 0.5)
			-- The default rail weights are proportional. At the minimum, save
			-- the actual logical width rather than an offset from the default.
			if a.side == "left" and a.first < 200.5 then width = 200 end
			if a.side == "right" and a.second < 240.5 then width = 240 end
			deck.actions.dispatch(deck.act("set_layout", {[a.side .. "_width"] = width}))
		end,
	},
	render = function(p, st, ctx)
		return N(ui.column, {key = "desk", w = "100%", h = "100%", bg = "bg"},
			-- first in the desk: no node is before it to push, cover or hide it
			approvals(p, false),
			ui.row{key = "shell", grow = 1, bg = "bg", role = "main",
				not p.left and ui.column{key = "slim_rail", w = 48, h = "100%", bg = "bg_sidebar",
					ui.use("deckhand.bridge", {key = "slim", grow = 1})} or false,
				rails(p)},
			not p.left and ui.use("deckhand.bridge", {key = "session_keys"}) or nil,
			ui.slot("workspace.overlay", {key = "overlay"}),
			p.settings and ui.use("deckhand.settings", {key = "settings"}) or nil,
			p.idle and ui.use(p.idle, {key = "idle"}) or nil,
			overlay(p),
			p.sheet and ui.dialog{key = "inspector_sheet", label = "Inspector", placement = "end", modal = true, bg = "bg_overlay",
				on_toggle = deck.act("set_focus", {widget = ""}), ui.slot("workspace.inspector", {key = "inspector", grow = 1})} or nil,
			p.launch and ui.use("deckhand.harness", {key = "launch:" .. p.launch}) or nil,
			approvals(p, true))
	end,
	compact = function(p, st, ctx)
		local home = not p.global and not p.atlas and p.left_tab == "sessions" and (p.session == 0 or p.active == 0 or p.welcome)
		if home then
			return N(ui.column, {key = "desk", w = "100%", h = "100%", bg = "bg"},
				approvals(p, false),
				ui.column{key = "shell", grow = 1, bg = "bg", role = "main",
					ui.use("deckhand.update_bar", {key = "update_bar"}),
					ui.use("deckhand.handoff", {key = "handoff"}),
					ui.use("deckhand.compact_home", {key = "compact_home", grow = 1}),
					ui.slot("workspace.overlay", {key = "overlay"}),
				},
				p.settings and ui.use("deckhand.settings", {key = "settings"}) or nil,
				p.idle and ui.use(p.idle, {key = "idle"}) or nil,
				overlay(p, true),
				p.launch and ui.use("deckhand.harness", {key = "launch:" .. p.launch}) or nil,
				approvals(p, true))
		end
		local session = p.info
		local sheet = session and not p.settings and p.overlay == "" and st.sheet ~= "" and st.session == p.session
		return N(ui.column, {key = "desk", w = "100%", h = "100%", bg = "bg"},
			approvals(p, false, sheet),
			ui.column{key = "shell", grow = 1, bg = "bg", role = "main",
				-- the Mods and Services pages fill a phone (their ← Back returns to the Bridge)
				not session and p.left_tab ~= "mods" and p.left_tab ~= "services" and ui.slot("workspace.navigator", {key = "navigator"}) or false,
				ui.use("deckhand.update_bar", {key = "update_bar"}),
				ui.use("deckhand.handoff", {key = "handoff"}),
				session and session_head(p) or not p.global and ui.slot("workspace.work", {key = "work.bar"}) or false,
				canvas(p, true),
				not session and not p.global and not p.welcome and ui.slot("workspace.inspector", {key = "inspector"}) or false,
				ui.slot("workspace.overlay", {key = "overlay"}),
			},
			p.settings and ui.use("deckhand.settings", {key = "settings"}) or nil,
			p.idle and ui.use(p.idle, {key = "idle"}) or nil,
			overlay(p, true),
			sheet and session_sheet(p, st.sheet) or nil,
			p.launch and ui.use("deckhand.harness", {key = "launch:" .. p.launch}) or nil,
			approvals(p, true, sheet))
	end,
}
