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
-- W15: a tab's right-click (a long press) opens its menu, never closes it by itself: Split right,
-- Split down (split_pane, taking the tab along when its pane has others), Move to next pane
-- (move_tab), Keep open (a preview) and Close tab (close_tab). The focused tab's tools add Restart
-- for an exited pi or Claude tab (pi_restart, claude_restart), Reload or Restart to update while
-- a file it reads changed or a newer pi or claude is on disk (pi_reload, pi_restart_updated,
-- claude_restart_changed), Continue elsewhere… for this Mac's pi conversation (pi_handoff, to a
-- machine that takes it) and its pending comments to edit or delete (comment_edit,
-- comment_delete). New tab also opens Codex, Antigravity and Copilot (new_claude_tab's harness)
-- and an app tab from a command (new_app_tab).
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
		on_context = ui.intent("tab_menu", {tab = t.id})}
end

-- A tab's menu's commands (tab_do: the menu closes, then this goes).
local TAB_OPS = {
	split_right = function(a) return deck.act("split_pane", {direction = "right", tab_id = a.move and a.tab or nil}) end,
	split_down = function(a) return deck.act("split_pane", {direction = "down", tab_id = a.move and a.tab or nil}) end,
	move = function(a) return deck.act("move_tab", {tab_id = a.tab, pane = a.pane}) end,
	keep = function(a) return deck.act("keep_tab", {tab_id = a.tab}) end,
	close = function(a) return deck.act("close_tab", {tab_id = a.tab}) end,
}

-- The right-clicked tab's menu (st.menu_tab).
local function tab_menu(p, st)
	if st.menu_tab == 0 then return false end
	local t
	for _, x in ipairs(p.tabs) do if x.id == st.menu_tab then t = x end end
	if t == nil then return false end
	-- its pane's other tabs (a split takes it along only then) and the pane after its own
	local others = 0
	for _, x in ipairs(p.tabs) do if x.pane == t.pane and x.id ~= t.id then others = others + 1 end end
	local next_pane = 0
	for i, id in ipairs(p.pane_ids) do
		if id == t.pane and #p.pane_ids > 1 then next_pane = p.pane_ids[i % #p.pane_ids + 1] end
	end
	local closeable = not t.pinned and t.kind ~= "pi"
	return ui.menu{key = "tab_menu", label = t.title ~= "" and t.title or kind_label(t),
		ui.menu_item{key = "split_right", label = "Split right", on_press = ui.intent("tab_do", {op = "split_right", tab = t.id, move = others > 0})},
		ui.menu_item{key = "split_down", label = "Split down", on_press = ui.intent("tab_do", {op = "split_down", tab = t.id, move = others > 0})},
		ui.menu_item{key = "move", label = "Move to next pane", disabled = next_pane == 0,
			on_press = next_pane ~= 0 and ui.intent("tab_do", {op = "move", tab = t.id, pane = next_pane}) or nil},
		t.preview and ui.menu_item{key = "keep", label = "Keep open", on_press = ui.intent("tab_do", {op = "keep", tab = t.id})} or false,
		closeable and ui.menu_item{key = "close", label = "Close tab", on_press = ui.intent("tab_do", {op = "close", tab = t.id})} or false,
		ui.menu_item{key = "cancel", label = "Cancel", on_press = ui.intent("tab_menu", {tab = t.id})},
	}
end



-- The focused tab's own tools: Restart an exited agent, Reload, Continue elsewhere, Keep a
-- preview, Markdown source, browser comments (send, edit, delete), close.
local function tab_tools(t, p, st)
	if t == nil then return false end
	local kids = {}
	-- Restart for an exited agent tab: pi's, or a Claude-record tab's (Claude Code, Codex, Antigravity, Copilot)
	if t.status == "exited" and t.kind == "pi" then
		kids[#kids + 1] = ui.button{key = "restart", label = "Restart", on_press = deck.act("pi_restart", {tab_id = t.id})}
	elseif t.status == "exited" and t.kind == "claude" then
		kids[#kids + 1] = ui.button{key = "restart", label = "Restart", on_press = deck.act("claude_restart", {tab_id = t.id})}
	end
	if t.reload == "changed" and t.kind == "pi" then
		kids[#kids + 1] = ui.button{key = "reload", label = "Reload", desc = "A file pi reads changed", on_press = deck.act("pi_reload", {tab_id = t.id})}
	elseif t.reload == "update" and t.kind == "pi" then
		kids[#kids + 1] = ui.button{key = "reload", label = "Restart to update pi", on_press = deck.act("pi_restart_updated", {})}
	elseif t.reload == "changed" and t.kind == "claude" then
		kids[#kids + 1] = ui.button{key = "reload", label = "Reload", desc = "A file it reads at start changed",
			on_press = deck.act("claude_restart_changed", {harness = (t.harness == "codex" or t.harness == "copilot") and t.harness or nil})}
	elseif t.reload == "update" and t.kind == "claude" then
		kids[#kids + 1] = ui.button{key = "reload", label = "Restart to update Claude Code", on_press = deck.act("claude_restart_changed", {update = true})}
	end
	if t.kind == "pi" and #(t.handoff or {}) > 0 then
		kids[#kids + 1] = ui.button{key = "handoff", label = st.handoff_open and "Cancel" or "Continue elsewhere…", on_press = ui.intent("handoff")}
	end
	if t.preview then kids[#kids + 1] = ui.button{key = "keep", label = "Keep open", on_press = deck.act("keep_tab", {tab_id = t.id})} end
	if t.kind == "markdown" then
		kids[#kids + 1] = ui.toggle{key = "source", label = "Source", on = t.source, on_toggle = deck.act("markdown_view", {tab_id = t.id, source = not t.source})}
	end
	if t.kind == "browser" and (t.comments or 0) > 0 then
		kids[#kids + 1] = ui.button{key = "comments", label = "Send comments · " .. t.comments,
			on_press = deck.act("comments_send_now", {session = p.session, tab_id = t.id})}
	end
	if #(t.comment_list or {}) > 0 then
		kids[#kids + 1] = ui.toggle{key = "comment_list", label = "Edit comments", on = st.comments_open, on_toggle = ui.intent("comments")}
	end
	if not t.pinned and t.kind ~= "pi" then
		kids[#kids + 1] = ui.button{key = "close", label = "Close tab", on_press = deck.act("close_tab", {tab_id = t.id})}
	end
	if #kids == 0 then return false end
	return ui.row{key = "tab_tools", gap = 4, wrap = true, table.unpack(kids)}
end

-- Continue this conversation on another machine: one row per machine and project that takes it.
local function handoff_menu(t, st)
	if t == nil or not st.handoff_open or t.kind ~= "pi" or #(t.handoff or {}) == 0 then return false end
	local rows = {}
	for i, h in ipairs(t.handoff) do
		rows[#rows + 1] = ui.menu_item{key = "to:" .. h.to_project_id, label = "Continue on " .. h.label,
			on_press = deck.act("pi_handoff", {project_id = h.project_id, pi_session_id = h.pi_session_id,
				to_project_id = h.to_project_id, run = h.run, folder = h.folder})}
	end
	return ui.menu{key = "handoff_menu", label = "Continue this conversation on", table.unpack(rows)}
end

-- The focused tab's pending comments: each its text, Edit (a field, then Save: comment_edit) and Delete.
local function comment_list(t, st)
	if t == nil or not st.comments_open or #(t.comment_list or {}) == 0 then return false end
	local rows = {}
	for _, c in ipairs(t.comment_list) do
		if st.editing == c.id then
			rows[#rows + 1] = ui.row{key = "comment:" .. c.id, gap = 4, align = "center",
				ui.field{key = "text", value = st.edit_text, grow = 1, on_change = ui.intent("edit_text"), on_submit = ui.intent("edit_save")},
				ui.button{key = "save", label = "Save", on_press = ui.intent("edit_save")},
				ui.button{key = "cancel", label = "Cancel", on_press = ui.intent("edit", {id = c.id})},
			}
		else
			rows[#rows + 1] = ui.row{key = "comment:" .. c.id, gap = 4, align = "center",
				ui.text{key = "text", c.text, grow = 1, wrap = true, tone = c.resolved and "muted" or nil},
				-- a browser's text has its paths shortened: saving it would clobber them, so Delete only
				not c.redacted and ui.button{key = "edit", label = "Edit", on_press = ui.intent("edit", {id = c.id, text = c.text})},
				ui.button{key = "delete", label = "Delete", on_press = deck.act("comment_delete", {comment_id = c.id})},
			}
		end
	end
	return ui.column{key = "comment_list_rows", gap = 2, role = "list", label = "Pending comments", table.unpack(rows)}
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
		ui.menu_item{key = "new:codex", label = "Codex", on_press = deck.act("new_claude_tab", {session = p.session, harness = "codex"})},
		ui.menu_item{key = "new:agy", label = "Antigravity", on_press = deck.act("new_claude_tab", {session = p.session, harness = "agy"})},
		ui.menu_item{key = "new:copilot", label = "Copilot", on_press = deck.act("new_claude_tab", {session = p.session, harness = "copilot"})},
		ui.menu_item{key = "new:browser", label = "Browser", on_press = deck.act("browser_open", {session = p.session, url = "about:blank"})},
		ui.menu_item{key = "new:changes", label = "Changes", on_press = deck.act("changes_open", {session = p.session})},
		ui.menu_item{key = "new:app", label = "App tab…", on_press = ui.intent("app_form")},
	}
	-- New app tab…: a command line run in the session's folder (new_app_tab)
	local app = st.app_open and ui.row{key = "app_form", gap = 4, align = "center",
		ui.field{key = "app_command", value = st.app_command, placeholder = "Command to run (e.g. npm run dev)", grow = 1,
			on_change = ui.intent("app_command")},
		ui.button{key = "app_open", label = "Open", disabled = st.app_command == "",
			on_press = st.app_command ~= "" and deck.act("new_app_tab", {session = p.session, command = st.app_command}) or nil},
		ui.button{key = "app_cancel", label = "Cancel", on_press = ui.intent("app_form")},
	} or false
	if compact then
		return ui.column{key = "strip", gap = 4,
			ui.tabs{key = "tabs", table.unpack(tabs)},
			ui.row{key = "tab_actions", gap = 4,
				ui.button{key = "new", label = st.new_open and "Close" or "New tab", on_press = ui.intent("new_menu")},
				tab_tools(focused, p, st),
			},
			st.new_open and ui.menu{key = "new_menu", table.unpack(new)} or false,
			app,
			tab_menu(p, st),
			handoff_menu(focused, st),
			comment_list(focused, st),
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
		app,
		tab_menu(p, st),
		tab_tools(focused, p, st),
		handoff_menu(focused, st),
		comment_list(focused, st),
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
	state = {schema = 1, defaults = {mode = "sessions", tools_on = "", new_open = false, menu_tab = 0, handoff_open = false,
		comments_open = false, editing = 0, edit_text = "", app_open = false, app_command = ""}, persist = {"mode", "tools_on"}},
	select = function(v)
		local st, tv, pv, fv = v.status or {}, v.tabs or {}, v.panes or {}, v.files or {}
		local cur = st.current_session or 0
		local tabs = {}
		for _, t in ipairs(tv.items or {}) do if t.session == cur then tabs[#tabs + 1] = t end end
		local panes, zoomed, pane_ids = 0, 0, {}
		for _, s in ipairs(pv.sessions or {}) do
			if s.session == cur then
				panes, zoomed = #(s.panes or {}), s.zoomed or 0
				local list = {table.unpack(s.panes or {})}
				table.sort(list, function(a, b) return (a.slot or 0) < (b.slot or 0) end)
				for _, x in ipairs(list) do pane_ids[#pane_ids + 1] = x.id end
			end
		end
		return {session = cur, active = st.active_tab or 0, tabs = tabs, panes = panes, zoomed = zoomed,
			pane_ids = pane_ids, left_tab = fv.left_tab or "sessions"}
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
		-- a tab's menu: right-click opens it (again: closed); a row runs and closes it
		tab_menu = function(st, a) st.menu_tab = (st.menu_tab == a.tab) and 0 or (a.tab or 0) end,
		tab_do = function(st, a)
			st.menu_tab = 0
			local op = TAB_OPS[a.op]
			if op then deck.actions.dispatch(op(a)) end
		end,
		handoff = function(st) st.handoff_open = not st.handoff_open end,
		comments = function(st) st.comments_open = not st.comments_open; st.editing = 0 end,
		edit = function(st, a)
			if st.editing == a.id then st.editing = 0 else st.editing, st.edit_text = a.id or 0, a.text or "" end
		end,
		edit_text = function(st, a) st.edit_text = a.value or "" end,
		edit_save = function(st)
			if st.editing ~= 0 then deck.actions.dispatch(deck.act("comment_edit", {comment_id = st.editing, text = st.edit_text})) end
			st.editing = 0
		end,
		app_form = function(st) st.app_open = not st.app_open; st.new_open = false end,
		app_command = function(st, a) st.app_command = a.value or "" end,
	},
}
