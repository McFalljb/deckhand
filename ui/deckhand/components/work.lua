-- deckhand.work: the work area's chrome (W09 D03/D05; workspace.work, over the panes the root
-- places). The mode switcher Sessions · IDE · Jobs · Tools (each works without a session: IDE is
-- deckhand.ide, Tools deckhand.tools, Jobs whatever extends the workspace.jobs slot, W11's), and in
-- Sessions the current session's tab strip: every tab kind (pi, Claude Code, Codex, Antigravity,
-- Copilot, shell, editor, Markdown, Changes, browser, app, Atlas views) with its harness, a dirty
-- dot, a preview mark (Keep makes it a tab of its own), the permission mode, what needs the user
-- (waiting, question, unread), close and new; split right or down and zoom the focused pane; a
-- browser's pending comments (sent now: comments_send_now), a Markdown tab's preview/source switch.
-- The mode follows the layout's left tab (deck.view.files.left_tab: sessions, files → IDE, jobs),
-- so View › Jobs, File › New job, ⇧⌘E and the menus' checkmarks say what is on screen; a mode tab
-- clicked sets that left tab (set_left_tab); Tools is this component's own (until the left tab
-- moves). Reads deck.view.tabs, .panes, .status and .files' left tab (never .sessions: opening a
-- session re-renders only the session list). Compact (a phone): one row of tabs (agent, shell,
-- changes first) and New.
local KIND = {pi = "pi", shell = "Shell", editor = "Editor", changes = "Changes", markdown = "Markdown",
	browser = "Browser", app = "App", claude = "Claude Code", atlas_view = "Atlas"}
local HARNESS = {pi = "pi", claude = "Claude Code", codex = "Codex", agy = "Antigravity", copilot = "Copilot"}
local MODES = {{id = "sessions", label = "Sessions"}, {id = "ide", label = "IDE"}, {id = "jobs", label = "Jobs"}, {id = "tools", label = "Tools"}}
-- the layout's left tab each mode is, and back (settings, the old tab, shows Sessions)
local TAB_OF = {sessions = "sessions", ide = "files", jobs = "jobs"}
local MODE_OF = {sessions = "sessions", files = "ide", changes = "ide", jobs = "jobs", settings = "sessions"}

-- The mode on screen: Tools while it was picked on this left tab, else the left tab's.
local function mode(p, st)
	if st.mode == "tools" and st.tools_on == p.left_tab then return "tools" end
	return MODE_OF[p.left_tab] or "sessions"
end

-- What a tab is called in the strip: its harness for an agent tab, else its kind.
local function kind_label(t)
	if t.harness ~= nil and t.harness ~= "" then return HARNESS[t.harness] or t.harness end
	return KIND[t.kind] or t.kind
end

local function marks(t)
	local m = {}
	if t.dirty then m[#m + 1] = "●" end
	if t.waiting then m[#m + 1] = "Waiting" elseif t.question then m[#m + 1] = "Question" elseif t.unseen then m[#m + 1] = "Unread" end
	if t.agent == "working" then m[#m + 1] = "Working" elseif t.agent == "error" then m[#m + 1] = "Error" end
	if t.status == "exited" then m[#m + 1] = "Exited" end
	if t.preview then m[#m + 1] = "Preview" end
	if t.permission_mode ~= nil and t.permission_mode ~= "" then m[#m + 1] = t.permission_mode end
	if (t.comments or 0) > 0 then m[#m + 1] = t.comments .. " comments" end
	return table.concat(m, " · ")
end

local function tab(t, p, compact)
	local d = marks(t)
	return ui.tab{key = "tab:" .. t.id, label = t.title ~= "" and t.title or kind_label(t),
		desc = d ~= "" and (kind_label(t) .. " · " .. d) or kind_label(t),
		active = t.id == p.active,
		tone = t.waiting and "waiting" or (t.agent == "error" and "error" or nil),
		on_press = deck.act("focus_tab", {tab_id = t.id}),
		on_context = (not compact and not t.pinned and t.kind ~= "pi") and deck.act("close_tab", {tab_id = t.id}) or nil}
end

-- The focused tab's own tools: Keep a preview, Markdown source, browser comments, close.
local function tab_tools(t, p)
	if t == nil then return false end
	local kids = {}
	if t.preview then kids[#kids + 1] = ui.button{key = "keep", label = "Keep open", on_press = deck.act("keep_tab", {tab_id = t.id})} end
	if t.kind == "markdown" then
		kids[#kids + 1] = ui.toggle{key = "source", label = "Source", on = t.source, on_toggle = deck.act("markdown_view", {tab_id = t.id, source = not t.source})}
	end
	if t.kind == "browser" and (t.comments or 0) > 0 then
		kids[#kids + 1] = ui.button{key = "comments", label = "Send comments · " .. t.comments,
			on_press = deck.act("comments_send_now", {session = p.session, tab_id = t.id})}
	end
	if not t.pinned and t.kind ~= "pi" then
		kids[#kids + 1] = ui.button{key = "close", label = "Close tab", on_press = deck.act("close_tab", {tab_id = t.id})}
	end
	if #kids == 0 then return false end
	return ui.row{key = "tab_tools", gap = 4, table.unpack(kids)}
end

local function strip(p, st, compact)
	local tabs, focused = {}, nil
	for _, t in ipairs(p.tabs) do
		tabs[#tabs + 1] = tab(t, p, compact)
		if t.id == p.active then focused = t end
	end
	if p.session == 0 then
		return ui.text{key = "strip_empty", "No session: start one from the Bridge", tone = "muted"}
	end
	local new = {
		ui.menu_item{key = "new:shell", label = "Shell", on_press = deck.act("new_shell_tab", {session = p.session})},
		ui.menu_item{key = "new:claude", label = "Claude Code", on_press = deck.act("new_claude_tab", {session = p.session})},
		ui.menu_item{key = "new:browser", label = "Browser", on_press = deck.act("browser_open", {session = p.session, url = "about:blank"})},
		ui.menu_item{key = "new:changes", label = "Changes", on_press = deck.act("changes_open", {session = p.session})},
	}
	if compact then
		return ui.column{key = "strip", gap = 4,
			ui.tabs{key = "tabs", table.unpack(tabs)},
			ui.row{key = "tab_actions", gap = 4,
				ui.button{key = "new", label = st.new_open and "Close" or "New tab", on_press = ui.intent("new_menu")},
				tab_tools(focused, p),
			},
			st.new_open and ui.menu{key = "new_menu", table.unpack(new)} or false,
		}
	end
	return ui.column{key = "strip", gap = 4,
		ui.row{key = "tab_row", align = "center", gap = 6,
			ui.tabs{key = "tabs", grow = 1, table.unpack(tabs)},
			ui.button{key = "new", label = "+", on_press = ui.intent("new_menu")},
			ui.button{key = "split_right", label = "Split right", on_press = deck.act("split_pane", {direction = "right"})},
			ui.button{key = "split_down", label = "Split down", on_press = deck.act("split_pane", {direction = "down"})},
			ui.button{key = "zoom", label = p.zoomed ~= 0 and "Unzoom" or "Zoom", disabled = p.panes < 2 and p.zoomed == 0,
				on_press = deck.act("zoom_pane", {})},
		},
		st.new_open and ui.menu{key = "new_menu", table.unpack(new)} or false,
		tab_tools(focused, p),
	}
end

local function body(p, st, compact)
	local m = mode(p, st)
	if m == "ide" then return ui.use("deckhand.ide", {key = "ide"}) end
	if m == "tools" then return ui.use("deckhand.tools", {key = "tools"}) end
	if m == "jobs" then
		return ui.slot("workspace.jobs", {key = "jobs",
			fallback = ui.text{key = "jobs_empty", "Jobs appear here (Atlas › Jobs keeps running them meanwhile)", tone = "muted"}})
	end
	return strip(p, st, compact)
end

local function view(p, st, compact)
	local modes = {}
	local cur = mode(p, st)
	for _, m in ipairs(MODES) do
		modes[#modes + 1] = ui.tab{key = "mode:" .. m.id, label = m.label, active = cur == m.id,
			on_press = ui.intent("mode", {mode = m.id, left_tab = p.left_tab})}
	end
	return ui.column{key = "work", gap = 4, pad = compact and 4 or {6, 8}, bg = "bg_panel", border = "line",
		ui.tabs{key = "modes", label = "Work modes", table.unpack(modes)},
		body(p, st, compact),
	}
end

return ui.component{
	id = "deckhand.work",
	slot = "workspace.work",
	order = 10, -- under a Dry Dock's header
	state = {schema = 1, defaults = {mode = "sessions", tools_on = "", new_open = false}, persist = {"mode", "tools_on"}},
	select = function(v)
		local st, tv, pv, fv = v.status or {}, v.tabs or {}, v.panes or {}, v.files or {}
		local cur = st.current_session or 0
		local tabs = {}
		for _, t in ipairs(tv.items or {}) do if t.session == cur then tabs[#tabs + 1] = t end end
		local panes, zoomed = 0, 0
		for _, s in ipairs(pv.sessions or {}) do
			if s.session == cur then panes, zoomed = #(s.panes or {}), s.zoomed or 0 end
		end
		return {session = cur, active = st.active_tab or 0, tabs = tabs, panes = panes, zoomed = zoomed,
			left_tab = fv.left_tab or "sessions"}
	end,
	render = function(p, st, ctx) return view(p, st, false) end,
	compact = function(p, st, ctx) return view(p, st, true) end,
	intents = {
		mode = function(st, a)
			if a.mode == "tools" then
				st.mode, st.tools_on = "tools", a.left_tab or ""
			elseif TAB_OF[a.mode] then
				st.mode = a.mode
				-- the layout's left tab: what the menus check and View › Jobs shows (the mode follows it);
				-- a navigator hidden with ⌘B stays hidden (keep_layout)
				if TAB_OF[a.mode] ~= a.left_tab then deck.actions.dispatch(deck.act("set_left_tab", {tab = TAB_OF[a.mode], keep_layout = true})) end
			end
		end,
		new_menu = function(st) st.new_open = not st.new_open end,
	},
}
