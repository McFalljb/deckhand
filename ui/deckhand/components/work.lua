-- deckhand.work: the work area's chrome (W09 D03/D05; workspace.work, over its active
-- canvas). The project tabs Session · IDE · Jobs · Tools · Settings (each works without a session: IDE is
-- deckhand.ide, Tools deckhand.tools, Jobs whatever extends the workspace.jobs slot, W11's), and in
-- Sessions the current session's tab strip: every tab kind (pi, Claude Code, Codex, Antigravity,
-- Copilot, shell, editor, Markdown, Changes, browser, app, Atlas views) with its harness, a dirty
-- dot, a preview mark (Keep makes it a tab of its own), the permission mode, what needs the user
-- (waiting, question, unread), close and new; split right or down and zoom the focused pane; a
-- browser's pending comments (sent now: comments_send_now), a Markdown tab's preview/source switch.
-- The mode follows the layout's left tab (deck.view.files.left_tab: sessions, files → IDE, jobs),
-- so View › Jobs, File › New job, ⇧⌘E and the menus' checkmarks say what is on screen; a mode tab
-- clicked sets that left tab (set_left_tab); Tools is also a layout tab. Reads deck.view.tabs, .panes, .status and .files' left tab (never .sessions: opening a
-- session re-renders only the session list). Compact (a phone): one row of tabs (agent, shell,
-- changes first) and New.
-- W15: a tab's right-click (a long press) opens its menu, never closes it by itself: Split right,
-- Split down (split_pane, taking the tab along when its pane has others), Move to next pane
-- or a neighbouring pane (move_tab), Keep open (a preview), Close tab (close_tab) or Close session
-- (close_session, the session’s unpinned main tab). The focused tab's tools add Restart
-- for an exited pi or Claude tab (pi_restart, claude_restart), Reload or Restart to update while
-- a file it reads changed or a newer pi or claude is on disk (pi_reload, pi_restart_updated,
-- claude_restart_changed), Continue elsewhere… for this Mac's pi conversation (pi_handoff, to a
-- machine that takes it) and its pending comments to edit or delete (comment_edit,
-- comment_delete). New tab also opens Codex, Antigravity and Copilot (new_claude_tab's harness)
-- and an app tab by declared name or typed command (app_declared, new_app_tab).
local KIND = {pi = "pi", shell = "Shell", editor = "Editor", changes = "Changes", markdown = "Markdown",
	browser = "Browser", app = "App", claude = "Claude Code", atlas_view = "Atlas"}
local HARNESS = {pi = "pi", claude = "Claude Code", codex = "Codex", agy = "Antigravity", copilot = "Copilot"}
local MODES = {{id = "sessions", label = "Session"}, {id = "ide", label = "IDE"}, {id = "jobs", label = "Jobs"}, {id = "tools", label = "Tools"}, {id = "settings", label = "Settings"}}
-- the layout's left tab each mode is, and back (settings, the old tab, shows Sessions)
local TAB_OF = {sessions = "sessions", ide = "files", jobs = "jobs", tools = "tools", settings = "project_settings"}
local MODE_OF = {sessions = "sessions", files = "ide", jobs = "jobs", tools = "tools", project_settings = "settings", settings = "sessions"}

-- What a tab is called in the strip: its harness for an agent tab, else its kind.
local function kind_label(t)
	if t.harness ~= nil and t.harness ~= "" then return HARNESS[t.harness] or t.harness end
	return KIND[t.kind] or t.kind
end

local function marks(t)
	local m = {}
	if t.dirty then m[#m + 1] = "●" end
	if t.waiting then m[#m + 1] = "Waiting" elseif t.question then m[#m + 1] = "Question" elseif t.unseen then m[#m + 1] = t.agent == "working" and "Unread" or "Finished · Unread"
	elseif t.done then m[#m + 1] = "Finished" end
	if t.agent == "working" then m[#m + 1] = "Working" elseif t.agent == "error" then m[#m + 1] = "Error" end
	if t.status == "exited" then m[#m + 1] = "Exited" end
	if t.preview then m[#m + 1] = "Preview" end
	if t.permission_mode ~= nil and t.permission_mode ~= "" then m[#m + 1] = t.permission_mode end
	if (t.comments or 0) > 0 then m[#m + 1] = t.comments .. " comments" end
	return table.concat(m, " · ")
end

local ICON = {pi = "harness_pi", agy = "harness_agy", copilot = "harness_copilot", shell = "file_shell", claude = "harness_claude", codex = "harness_codex",
	browser = "eye", changes = "file_doc", editor = "file_code", markdown = "file_doc", app = "deck"}
local function tab(t, p, compact, shortcut, index)
	local d = marks(t)
	local tip = p.tips["tab:" .. t.id] or ((t.model or "") ~= "" and kind_label(t) .. " · model " .. t.model)
	return ui.tab{key = "tab:" .. t.id, shortcut = shortcut, label = t.title ~= "" and t.title or kind_label(t),
		desc = d ~= "" and (kind_label(t) .. " · " .. d) or kind_label(t),
		active = t.id == p.active, icon = ICON[t.harness] or ICON[t.kind], max_w = 190, clip = true, h = compact and 30 or 38,
		fg = t.id == p.active and "hi" or "muted", weight = t.id == p.active and "medium" or nil,
		tone = (t.waiting or t.question) and "waiting" or t.agent == "error" and "error" or (t.done or t.unseen) and "done" or nil,
		(t.waiting or t.question or t.unseen or t.done) and ui.icon{key = "state", name = (t.waiting or t.question) and "mark_question" or t.unseen and "mark_idle" or "check", tone = (t.waiting or t.question) and "waiting" or "done"} or false,
		on_press = deck.act("focus_tab", {tab_id = t.id}),
		on_context = ui.intent("tab_menu", {tab = t.id}),
		on_drag = ui.intent("source", {kind = "tab", id = t.id, pane = t.pane, index = index, pinned = t.pinned or t.id == p.main_tab}),
		on_drop = ui.intent("insert_tab", {accept_drag = true, pane = t.pane, index = index}),
		tip and ui.tooltip{key = "tip", tip} or false,
		not compact and (t.kind == "pi" or t.pinned and t.kind == "claude") and ui.badge{key = "primary", "Primary", tone = "muted"} or false}
end

-- A tab's menu's commands (tab_do: the menu closes, then this goes).
local DIRECTIONS = {left = "left", right = "right", up = "above", down = "below"}
local TAB_OPS = {
	zoom = function() return deck.act("zoom_pane", {}) end,
	restart = function(a) return deck.act("restart_session", {session = a.session, tab_id = a.tab}) end,
	split_right = function(a) return deck.act("split_pane", {direction = "right", tab_id = a.move and a.tab or nil}) end,
	split_down = function(a) return deck.act("split_pane", {direction = "down", tab_id = a.move and a.tab or nil}) end,
	move = function(a) return deck.act("move_tab", {tab_id = a.tab, pane = a.pane}) end,
	keep = function(a) return deck.act("keep_tab", {tab_id = a.tab}) end,
	close = function(a) return deck.act("close_tab", {tab_id = a.tab}) end,
	close_session = function(a) return deck.act("close_session", {session = a.session}) end,
}

-- The main tab can only close with its session, regardless of harness.
local function can_close_tab(t, p)
	return not t.pinned and t.id ~= p.main_tab
end

-- The right-clicked tab's menu (st.menu_tab).
local function tab_menu(p, st)
	if st.menu_tab == 0 then return false end
	local t
	for _, x in ipairs(p.tabs) do if x.id == st.menu_tab then t = x end end
	if t == nil then return false end
	-- its pane's other tabs (a split takes it along only then) and the pane after its own
	local others = 0
	for _, x in ipairs(p.tabs) do if x.pane == t.pane and x.id ~= t.id then others = others + 1 end end
	-- The clicked tab need not be in the focused pane. Use the core's layout neighbours.
	local pane, next_pane = {}, 0
	for i, x in ipairs(p.leaves) do
		if x.id == t.pane then
			pane = x
			if #p.leaves > 1 then next_pane = p.leaves[i % #p.leaves + 1].id end
		end
	end
	local items = {
		ui.menu_item{key = "split_right", label = "Split right", on_press = ui.intent("tab_do", {op = "split_right", tab = t.id, move = others > 0})},
		ui.menu_item{key = "split_down", label = "Split down", on_press = ui.intent("tab_do", {op = "split_down", tab = t.id, move = others > 0})},
		ui.menu_item{key = "move", label = "Move to next pane", disabled = next_pane == 0,
			on_press = next_pane ~= 0 and ui.intent("tab_do", {op = "move", tab = t.id, pane = next_pane}) or nil},
	}
	for _, dir in ipairs({"left", "right", "up", "down"}) do
		if pane[dir] then items[#items + 1] = ui.menu_item{key = "move_" .. dir, label = "Move tab to the pane " .. DIRECTIONS[dir],
			on_press = ui.intent("tab_do", {op = "move", tab = t.id, pane = pane[dir]})} end
	end
	if t.preview then items[#items + 1] = ui.menu_item{key = "keep", label = "Keep open", on_press = ui.intent("tab_do", {op = "keep", tab = t.id})} end
	if can_close_tab(t, p) then
		items[#items + 1] = ui.menu_item{key = "close", label = "Close tab", on_press = ui.intent("tab_do", {op = "close", tab = t.id})}
	elseif t.id == p.main_tab and not t.pinned and not p.session_home then
		items[#items + 1] = ui.menu_item{key = "close_session", label = "Close session", on_press = ui.intent("tab_do", {op = "close_session", session = p.session})}
	end
	if t.kind == "pi" or t.kind == "claude" then
		items[#items + 1] = ui.menu_item{key = "restart", label = "Restart session", icon = "refresh",
			on_press = ui.intent("tab_do", {op = "restart", session = p.session, tab = t.id})}
	end
	return ui.menu{key = "tab_menu", on_toggle = ui.intent("dismiss"), w = 224, label = t.title ~= "" and t.title or kind_label(t), table.unpack(items)}
end



-- The focused tab's own tools: Restart an exited agent, Reload, Continue elsewhere, Keep a
-- preview, Markdown source, browser comments (send, edit, delete), close.
local function tab_tools(t, p, st, compact)
	if t == nil then return false end
	local kids = {}
	-- Restart for an exited agent tab: pi's, or a Claude-record tab's (Claude Code, Codex, Antigravity, Copilot)
	if t.status == "exited" and t.kind == "pi" then
		kids[#kids + 1] = ui.button{key = "restart", label = "Restart", on_press = deck.act("pi_restart", {tab_id = t.id})}
	elseif t.status == "exited" and t.kind == "claude" then
		kids[#kids + 1] = ui.button{key = "restart", label = "Restart", on_press = deck.act("claude_restart", {tab_id = t.id}),
			t.harness == "agy" and ui.tooltip{key = "tip", "Start Antigravity again in this tab (a new conversation: Deckhand does not know its conversation yet)"} or false}
		if t.pick_model then
			kids[#kids + 1] = ui.button{key = "restart_model", label = "Restart with model…",
				on_press = deck.act("claude_restart", {tab_id = t.id, pick_model = true}),
				ui.tooltip{key = "tip", "Start Claude Code again, resuming its conversation, then pick another model (/model)"}}
		end
	end
	if t.reload == "changed" and t.kind == "pi" then
		kids[#kids + 1] = ui.button{key = "reload", label = "Reload", desc = "A file pi reads changed", on_press = deck.act("pi_reload", {tab_id = t.id})}
	elseif t.reload == "update" and t.kind == "pi" then
		kids[#kids + 1] = ui.button{key = "reload", label = "Restart to update pi", on_press = deck.act("pi_restart_updated", {})}
	elseif t.reload == "changed" and t.kind == "claude" and (p.web or t.harness ~= "claude") then
		kids[#kids + 1] = ui.button{key = "reload", label = "Reload", desc = "A file it reads at start changed",
			on_press = deck.act("claude_restart_changed", {harness = (t.harness == "codex" or t.harness == "copilot") and t.harness or nil})}
	elseif t.reload == "update" and t.kind == "claude" and p.web then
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
		kids[#kids + 1] = ui.toggle{key = "comment_list", label = "Edit comments", on = p.comments_open,
			on_toggle = ui.intent("comments", {open = not p.comments_open, serial = p.edit_serial})}
	end
	if compact and can_close_tab(t, p) then
		kids[#kids + 1] = ui.button{key = "close", icon = "close", w = 28, clip = true, label = "Close tab", on_press = deck.act("close_tab", {tab_id = t.id})}
	end
	if #kids == 0 then return false end
	return ui.row{key = "tab_tools", gap = 4, table.unpack(kids)}
end

-- Continue this conversation on another machine: one row per machine and project that takes it.
local function handoff_menu(t, st)
	if t == nil or not st.handoff_open or t.kind ~= "pi" or #(t.handoff or {}) == 0 then return false end
	local rows = {}
	for i, h in ipairs(t.handoff) do
		rows[#rows + 1] = ui.menu_item{key = "to:" .. h.to_project_id, label = "Continue on " .. h.label,
			on_press = ui.intent("continue", {project_id = h.project_id, pi_session_id = h.pi_session_id,
				to_project_id = h.to_project_id, run = h.run, folder = h.folder})}
	end
	return ui.menu{key = "handoff_menu", on_toggle = ui.intent("dismiss"), w = 264, label = "Continue this conversation on", table.unpack(rows)}
end

-- Every close, including ⌘W, asks the core first. Only the requested tab can answer;
-- the core still checks delivery and any separate close confirmation.
local function comments_ask(t, compact)
	local cancel = deck.act("comments_ask_cancel", {})
	return ui.dialog{key = "comments_ask:" .. t.id, modal = true, title = "Unsent comments", w = compact and 338 or 460, on_toggle = cancel,
		ui.text{key = "tab", "Close “" .. (t.title ~= "" and t.title or kind_label(t)) .. "”?", clip = true},
		ui.text{key = "message", "Send this tab’s pending comments before closing, or drop them?", wrap = true},
		ui.row{key = "choices", gap = 8, wrap = true,
			ui.button{key = "cancel", label = "Cancel", on_press = cancel},
			ui.button{key = "drop", label = "Drop and close", on_press = deck.act("close_tab", {tab_id = t.id, comments = "drop"})},
			ui.button{key = "send", label = "Send and close", on_press = deck.act("close_tab", {tab_id = t.id, comments = "send"})}}}
end

-- The focused tab's pending comments: each its text, Edit (a field, then Save: comment_edit) and Delete.
local function comment_list(t, p, st)
	if t == nil or not p.comments_open or #(t.comment_list or {}) == 0 then return false end
	local rows = {}
	for _, c in ipairs(t.comment_list) do
		if not c.redacted and (p.marker or st.editing) == c.id then
			local text = p.marker and c.text or st.edit_text
			local save = ui.intent("edit_save", {id = c.id, text = p.marker and c.text, serial = p.edit_serial})
			local cancel = ui.intent("edit", {serial = p.edit_serial})
			rows[#rows + 1] = ui.row{key = "comment:" .. c.id, gap = 4, align = "center",
				ui.field{key = "text", value = text, grow = 1, on_change = ui.intent("edit", {id = c.id, serial = p.edit_serial}), on_submit = save, on_toggle = cancel},
				ui.button{key = "save", label = "Save", on_press = save},
				ui.button{key = "cancel", label = "Cancel", on_press = cancel},
			}
		else
			rows[#rows + 1] = ui.row{key = "comment:" .. c.id, gap = 4, align = "center",
				ui.text{key = "text", c.text, grow = 1, wrap = true, tone = c.resolved and "muted" or nil},
				-- a browser's text has its paths shortened: saving it would clobber them, so Delete only
				not c.redacted and ui.button{key = "edit", label = "Edit", on_press = ui.intent("edit", {id = c.id, text = c.text, serial = p.edit_serial})},
				ui.button{key = "delete", label = "Delete", on_press = deck.act("comment_delete", {comment_id = c.id})},
			}
		end
	end
	return ui.column{key = "comment_list_rows", gap = 2, role = "list", label = "Pending comments", table.unpack(rows)}
end

local function alerts(t, p, st)
	local rows = {}
	local closed = p.closed_page
	if t and t.kind == "browser" and closed then
		rows[#rows + 1] = ui.row{key = "closed_page", gap = 6, align = "center",
			ui.text{key = "message", closed, grow = 1},
			ui.button{key = "page_reload", label = "Reload", icon = "refresh", on_press = deck.act("browser_reload", {tab_id = t.id})}}
	end
	for _, key in ipairs({"claude_reload", "claude_update"}) do
		local bar, update = p[key], key == "claude_update"
		if bar then
			local args = {update = update}
			local details = {}
			if st.details == key then
				details[1] = ui.text{key = "note", "Each tab resumes its conversation. Background work stops.", wrap = true, tone = "muted"}
				for i, path in ipairs(bar.files or {}) do details[i + 1] = ui.text{key = "file:" .. i, path, clip = true} end
			end
			rows[#rows + 1] = ui.column{key = key, gap = 4,
				ui.row{key = "bar", gap = 6, align = "center", wrap = true,
					ui.text{key = "message", bar.message, grow = 1, wrap = true},
					ui.button{key = "details", label = "Details", on_press = ui.intent("details", {key = key})},
					ui.button{key = "later", label = "Later", on_press = deck.act("claude_reload_later", args)},
					bar.can and ui.button{key = "restart", label = "Restart", on_press = deck.act("claude_restart_changed", args),
						ui.tooltip{key = "tip", "Restart the idle Claude tabs (each resumes its conversation; background work stops); busy ones once idle"}} or false},
				table.unpack(details)}
		end
	end
	if t and t.exit_message then rows[#rows + 1] = ui.text{key = "exit", t.exit_message, tone = "waiting", wrap = true} end
	if t and t.kind == "claude" and p.comments > 0 then
		rows[#rows + 1] = ui.row{key = "comments", align = "center", gap = 6,
			ui.text{key = "pending", p.comments .. (p.comments == 1 and " pending comment" or " pending comments"), grow = 1},
			ui.button{key = "send", label = "Send now", on_press = deck.act("comments_send_now", {session = p.session})}}
	end
	local held = t and t.held_texts or {}
	if (held.count or 0) > 0 then
		local who = (held.who or "") ~= "" and held.who or "Atlas"
		rows[#rows + 1] = ui.row{key = "held", gap = 6, align = "center", wrap = true,
			ui.text{key = "waiting", held.message or held.count .. (held.count == 1 and " message" or " messages") .. " from " .. who .. " waiting…",
				desc = held.preview, grow = 1, wrap = true, tone = "waiting"},
			ui.button{key = "send_now", label = "Send now", bg = "sel", fg = "hi", on_press = deck.act("claude_held", {tab_id = t.id, op = "send"})},
			ui.button{key = "drop", label = "Drop", on_press = deck.act("claude_held", {tab_id = t.id, op = "drop"})}}
	end
	for i, warning in ipairs(t and t.harness_warnings or {}) do
		rows[#rows + 1] = ui.text{key = "warning:" .. i, warning, tone = "waiting", wrap = true}
		if not p.web and t.kind == "claude" and (t.machine or 0) == 0 then
			local copy = (t.update_command or "") ~= ""
			rows[#rows + 1] = ui.row{key = "status_actions", gap = 6,
				copy and ui.button{key = "copy", label = "Copy update command", on_press = ui.intent("warning", {action = "claude_status_copy", tab_id = t.id}),
					ui.tooltip{key = "tip", "Copy “" .. t.update_command .. "” to paste into a shell tab"}} or false,
				t.hooks_silent and ui.button{key = "settings", label = "Show settings", on_press = ui.intent("warning", {action = "claude_status_settings", tab_id = t.id}),
					ui.tooltip{key = "tip", "Show Claude Code's settings files (Settings → Harnesses)"}} or false,
				ui.button{key = "dismiss", label = "Dismiss", on_press = ui.intent("warning", {action = "claude_status_dismiss", tab_id = t.id})}}
		end
	end
	return #rows > 0 and ui.column{key = "alerts", role = "alert", gap = 4, pad = {5, 12}, bg = "pop", table.unpack(rows)} or false
end

-- Both New tab and Quick switch ask the core for declarations. Only a fresh
-- private reply for this session opens the chooser, never one left at reload.
local app_floor
local function app_form(p, st, compact)
	local seq = p.app_seq
	if not (seq and seq > (st.app_closed or 0)) and not (p.command_only and st.app_session == p.session) then return false end
	local text = st.app_edit == seq and st.app_command or ""
	local query = text:match("^%s*(.-)%s*$")
	local close = ui.intent("app_close", {seq = seq})
	local run = query ~= "" and ui.intent("app_close", {seq = seq, session = p.session, command = query}) or nil
	local rows, seen, first, filter = {}, {}, nil, query:lower()
	-- The core resolves the first entry of a given name. Its argv and cwd are
	-- a preview only: never pass either back, even when opening by keyboard.
	for i, app in ipairs(p.apps or {}) do
		if not seen[app.name] and app.name:lower():find(filter, 1, true) then
			seen[app.name] = true
			local pick = ui.intent("app_close", {seq = seq, session = p.session, name = app.name})
			first = first or pick
			local detail = table.concat(app.argv, " ") .. (app.cwd and "  ·  " .. app.cwd or "")
			rows[#rows + 1] = ui.menu_item{key = "app:" .. i, w = "grow", h = 38, gap = 8, pad = {0, 10},
				selected = pick == first, bg = pick == first and "sel" or "pop", on_press = pick,
				ui.icon{key = "icon", name = "deck", fg = "hi"},
				ui.text{key = "name", app.name, weight = "medium", max_w = compact and 125 or 210, clip = true},
				ui.text{key = "detail", detail, tone = "muted", w = "grow", clip = true}}
			if #rows == 60 then break end
		end
	end
	return ui.dialog{key = "app_form", title = "New app tab", modal = true, w = compact and 338 or 530, on_toggle = close,
		ui.focus_group{key = "body", nav = "vertical", gap = 10, pad = 12,
			ui.field{key = "app_command", value = text, h = 38, bg = "bg_field", border = "hi", icon = "search",
				placeholder = p.command_only and "Command to run" or "Filter project apps or type a command",
				-- Enter chooses the highlighted declaration. Running the filter as a shell command is explicit.
				on_change = ui.intent("app_command", {seq = seq}), on_submit = first},
			#rows > 0 and ui.scroll{key = "apps", role = "menu", max_h = compact and 240 or 340, gap = 1, table.unpack(rows)}
				or not p.command_only and ui.text{key = "empty", #(p.apps or {}) == 0 and "No apps declared in .deckhand/apps.json" or "No matching project apps", tone = "muted", wrap = true} or false,
			run and ui.button{key = "app_open", icon = "play", label = "Run command  ·  " .. query, h = 34,
				w = "grow", clip = true, border = "line", on_press = run} or false,
			ui.separator{key = "line"},
			ui.row{key = "footer", gap = 8, align = "center",
				ui.text{key = "project", p.project .. "  /  " .. p.title, tone = "muted", w = "grow", clip = true},
				ui.button{key = "app_cancel", label = "Cancel", on_press = close}}}}
end

local function strip(p, st, compact)
	local tabs, focused, number, counts = {}, nil, 0, {}
	for _, t in ipairs(p.tabs) do
		local shortcut
		if not compact and number < 9 and (p.focused_pane == 0 or t.pane == p.focused_pane) then
			number = number + 1
			shortcut = "cmd+" .. number
		end
		-- The strip lists all panes, but move_tab counts only the destination pane.
		local pane = t.pane or 0
		tabs[#tabs + 1] = tab(t, p, compact, shortcut, counts[pane] or 0)
		counts[pane] = (counts[pane] or 0) + 1
		if not compact and t.kind == "pi" then
			tabs[#tabs + 1] = ui.separator{key = "after:" .. t.id}
		elseif not compact and can_close_tab(t, p) then
			tabs[#tabs + 1] = ui.button{key = "close:" .. t.id, icon = "close", tone = "muted",
				clip = true, w = 22, h = 24, pad = {0, 4}, on_press = deck.act("close_tab", {tab_id = t.id})}
		end
		if t.id == p.active then focused = t end
	end
	if p.session == 0 then
		return ui.text{key = "strip_empty", "No session: start one from the Bridge", pad = {8, 14}, tone = "muted"}
	end
	-- A badge opens its own tab's editor until the first edit, cancel or list toggle.
	local r = p.request
	p.edit_serial = r.serial or 0
	if r.id == "comment_edit" and r.tab == p.active and p.edit_serial > (st.edit_serial or 0) then p.marker = r.target end
	p.comments_open = p.marker ~= nil or st.comments_open
	local new = {}
	for _, k in ipairs({"shell", "claude", "codex", "agy", "copilot", "browser", not p.chat and "changes" or nil}) do
		new[#new + 1] = ui.menu_item{key = "new:" .. k, label = HARNESS[k] or KIND[k], icon = ICON[k],
			on_press = ui.intent("new_tab", {kind = k, session = p.session}),
			k == "changes" and p.change_count and ui.tooltip{key = "tip", "Changes in this checkout: " .. p.change_count .. (p.change_count == 1 and " file" or " files")} or false}
	end
	if p.can_app then
		new[#new + 1] = ui.menu_item{key = "new:app", label = "New app tab…", icon = "deck",
			on_press = ui.intent("app_form", {session = p.session, command_only = p.command_only})}
	end
	if p.project_id ~= 0 then
		new[#new + 1] = ui.menu_item{key = "new:pi", label = "New pi session", icon = ICON.pi,
			on_press = ui.intent("new_tab", {kind = "pi", project = p.project_id})}
	end
	for _, k in ipairs({"editor", "markdown"}) do
		new[#new + 1] = ui.menu_item{key = "new:" .. k, label = KIND[k], icon = ICON[k],
			on_press = ui.intent("new_tab", {kind = k, session = p.session, root = p.web and p.root or nil}), disabled = p.web and not p.root}
	end
	local open_file = st.file_kind ~= "" and st.file_session == p.session and ui.row{key = "open_file", gap = 6, pad = 6,
		ui.field{key = "path", grow = 1, value = st.path, placeholder = KIND[st.file_kind] .. (p.web and " · path relative to this checkout" or " · path relative to this session"),
			on_change = ui.intent("path"), on_submit = st.path ~= "" and ui.intent("open_file") or nil},
		ui.button{key = "open", label = "Open", disabled = st.path == "", on_press = ui.intent("open_file")},
		ui.button{key = "close", label = "Cancel", on_press = ui.intent("dismiss")},
	} or false
	if compact then
		return ui.column{key = "strip", gap = 4,
			ui.tabs{key = "tabs", table.unpack(tabs)},
			ui.row{key = "tab_actions", gap = 4,
				ui.button{key = "new", label = st.new_open and "Close" or "New tab", on_press = ui.intent("new_menu")},
				tab_tools(focused, p, st, compact),
			},
			st.new_open and ui.menu{key = "new_menu", on_toggle = ui.intent("dismiss"), table.unpack(new)} or false,
			alerts(focused, p, st), open_file,
			tab_menu(p, st),
			handoff_menu(focused, st),
			comment_list(focused, p, st),
		}
	end
	return ui.column{key = "strip",
		ui.row{key = "tab_row", h = 38, pad = {0, 10}, gap = 6, bg = "bg",
			ui.scroll{key = "tab_scroll", grow = 1, axis = "x", ui.tabs{key = "tabs", table.unpack(tabs)}},
			tab_tools(focused, p, st, compact),
			ui.button{key = "new", icon = "plus", h = 28, fg = st.new_open and "hi" or "muted", on_press = ui.intent("new_menu", {count = not p.web and not p.chat})},
			ui.button{key = "context", label = "Context", icon = "file_package", h = 26, fg = "hi", border = "line",
				bg = "pop", on_press = deck.act("set_layout", {right_open = not p.right})},
		},
		st.new_open and ui.menu{key = "new_menu", w = 192, on_toggle = ui.intent("dismiss"), table.unpack(new)} or false,
		tab_menu(p, st),
		handoff_menu(focused, st),
		ui.separator{key = "tab_line"},
		alerts(focused, p, st), open_file,
		comment_list(focused, p, st),
	}
end

local function mode(p, m)
	if m == "sessions" and p.workspace then
		return p.back and deck.act("focus_session", {session = p.back}) or deck.act("show_no_session", {})
	end
	return ui.intent("mode", {mode = m, left_tab = p.left_tab})
end

local function address(p, st, cur)
	local sessions = cur == "sessions"
	local monogram = p.project:match("^%a%a?")
	local name = p.dock or p.project
	local title = ({ide = "Editor", jobs = "Jobs", tools = "Tools", settings = "Settings"})[cur] or p.title
	return ui.row{key = "address", h = 44, pad = {0, 10, 0, 16}, gap = 8, bg = p.dock and "dock_bg" or "rail", align = "center",
		p.clearance and ui.spacer{key = "lights", w = 72} or false,
		p.chat and ui.icon{key = "chat", name = "chat", fg = "hi"} or
			p.dock and ui.icon{key = "dock", name = "anchor", fg = "dock_accent"} or
			monogram and ui.badge{key = "monogram", monogram:upper(), fg = "hi", bg = "sel"} or false,
		p.chat and ui.text{key = "chat_name", "Chats", tone = "secondary"} or
		ui.button{key = "project_name", label = name, fg = p.dock and "dock_accent" or "text_secondary", pad = {0, 2}, weight = "medium", max_w = 150, clip = true,
			on_press = deck.act("set_focus", {widget = "picker"})},
		title ~= "" and ui.text{key = "slash", "/", tone = "muted"} or false,
		ui.text{key = "session_title", title, weight = "semibold", w = "grow", clip = true},
		ui.text{key = "machine", p.machine, max_w = 110, tone = "muted", clip = true},
		not p.chat and p.checkout and ui.button{key = "checkout", label = p.checkout, icon = "branch", h = 24, max_w = 130, clip = true, bg = "pop", tone = "muted",
			on_press = ui.intent("checkouts"), ui.tooltip{key = "tip", "Worktrees"}} or false,
		sessions and p.session ~= 0 and ui.button{key = "pane_actions", icon = "more", h = 28, pad = {0, 5},
			fg = (st.panes or p.zoomed ~= 0) and "hi" or "muted", on_press = ui.intent("panes"), ui.tooltip{key = "tip", "Split or zoom pane"}} or false,
		not sessions and ui.button{key = "back", label = "←  " .. (p.back and "Back to session" or p.workspace and "Bridge" or p.session == 0 and "Sessions" or p.title),
			h = 29, max_w = 175, clip = true, border = "line", on_press = mode(p, "sessions")} or false,
		ui.button{key = "inspector", icon = "sidebar_right", h = 29, pad = {0, 7}, fg = p.right and "hi" or "muted", bg = p.right and "pop" or nil,
			on_press = deck.act("set_layout", {right_open = not p.right}), ui.tooltip{key = "tip", "Toggle Inspector"}},
	}
end

local function tree_badge(w)
	local marks = {}
	if w.missing then marks[#marks + 1] = "missing" end
	if w.prunable then marks[#marks + 1] = "prunable" end
	if (w.ahead or 0) > 0 then marks[#marks + 1] = "↑" .. w.ahead end
	if (w.behind or 0) > 0 then marks[#marks + 1] = "↓" .. w.behind end
	if (w.dirty or 0) > 0 then marks[#marks + 1] = w.dirty .. " changed" end
	if w.merged then marks[#marks + 1] = "✓ merged" end
	if w.locked then marks[#marks + 1] = "locked" end
	if w.age then marks[#marks + 1] = w.age end
	return #marks > 0 and ui.badge{key = "state", table.concat(marks, "  "),
		tone = (w.missing or w.prunable) and "error" or (w.dirty or 0) > 0 and "waiting" or w.merged and "done" or "muted"} or false
end

local function copy_tree(path, branch)
	return ui.intent("checkout_do", {act = {kind = "native", action = "worktree_copy", args = {path = path, branch = branch}}})
end

local function checkout_actions(rows, p, st, w)
	local function item(key, label, act, icon)
		rows[#rows + 1] = ui.menu_item{key = key, label = label, icon = icon, w = "grow", clip = true, disabled = not act,
			on_press = act and ui.intent("checkout_do", {act = act}) or nil}
	end
	if not w.missing and not w.bare then
		if p.session ~= 0 then
			item("terminal", "Open terminal here", p.allowed.new_shell_tab and deck.act("new_shell_tab", {session = p.session, cwd = w.path}), "file_shell")
			item("changes", "Show changes", p.allowed.changes_open and deck.act("changes_open", {session = p.session, path = w.path}), "file_doc")
		end
		if p.project_id ~= 0 and #p.harnesses > 0 then
			rows[#rows + 1] = ui.menu_item{key = "session", label = "New session here", icon = "plus", on_press = ui.intent("checkout_session")}
			if st.checkout_session then
				for _, id in ipairs(p.harnesses) do
					local act = id == "pi" and deck.act("worktree_session", {project_id = p.project_id, path = w.path}) or
						deck.act("new_claude_session", {project_id = p.project_id, cwd = w.path, harness = id})
					item("harness:" .. id, HARNESS[id], act, ICON[id])
				end
			end
		end
		local reveal = p.allowed.reveal_in_finder
		item("reveal", reveal and "Reveal in Finder" or "Reveal in Finder · at your Mac · " .. p.host,
			reveal and deck.act("reveal_in_finder", {path = w.path}), "reveal")
	end
	rows[#rows + 1] = ui.menu_item{key = "copy_path", label = "Copy path", on_press = copy_tree(w.path)}
	if (w.branch or "") ~= "" then rows[#rows + 1] = ui.menu_item{key = "copy_branch", label = "Copy branch name", on_press = copy_tree(w.path, w.branch)} end
end

local function worktrees(p, st, compact)
	local rows, filter = {}, (st.tree_filter or ""):lower()
	for i, w in ipairs(p.trees) do
		local label = (w.branch or "") ~= "" and w.branch or w.bare and "Bare repository" or "Detached HEAD"
		local kind = w.main and "main checkout" or "worktree"
		if (label .. " " .. kind .. " " .. w.path):lower():find(filter, 1, true) then
			local switch = p.switchable and not w.missing and not w.bare and p.allowed.files_set_root
			local more = ui.intent("checkout_actions", {path = w.path})
			rows[#rows + 1] = ui.row{key = "tree:" .. i, h = 28, gap = 4, align = "center",
				ui.menu_item{key = "switch:" .. i, label = (w.current and "✓ " or "") .. label .. " · " .. (p.web and kind or w.path),
					w = "grow", clip = true, disabled = not switch, on_press = switch and ui.intent("switch", {path = w.path}) or nil,
					on_context = more, ui.tooltip{key = "tip", kind .. " · " .. w.path}}, tree_badge(w),
				ui.button{key = "actions:" .. i, icon = "more", label = "Actions", on_press = more}}
			if st.tree_path == w.path then checkout_actions(rows, p, st, w) end
			-- The core rechecks eligibility on a worker and asks in its protected confirmation bar.
			if w.cleanable and p.allowed.worktree_cleanup then
				local busy = w.cleanup == "checking" or w.cleanup == "removing"
				local action = w.cleanup == "checking" and "Checking…" or (w.cleanup == "removing" and "Removing…" or "Clean up…")
				rows[#rows + 1] = ui.menu_item{key = "cleanup:" .. i, label = action .. " · " .. label, tone = busy and "muted" or "error",
					w = "grow", clip = true, disabled = busy, on_press = not busy and ui.intent("cleanup", {path = w.path, seq = p.seq, web_result = p.confirm_host and "worktree_cleanup" or nil}) or nil,
					ui.tooltip{key = "tip", w.cleanup_error or ("Check " .. w.path .. " and review removal")}}
			end
		end
	end
	local heading = false
	for i, b in ipairs(p.branches) do
		local detail = (b.subject or "") ~= "" and b.subject or "branch (no worktree)"
		if (b.name .. " " .. detail):lower():find(filter, 1, true) then
			if not heading then
				heading = true
				rows[#rows + 1] = ui.text{key = "branches", "Branches without a worktree" .. p.comparison, h = 28, weight = "medium", clip = true}
			end
			rows[#rows + 1] = ui.row{key = "branch_row:" .. i, h = 28, gap = 4, align = "center",
				ui.text{key = "name", b.name .. " · " .. detail, w = "grow", clip = true, ui.tooltip{key = "tip", b.name .. ": " .. detail}},
				tree_badge(b), ui.button{key = "branch:" .. i, label = "Copy branch name", on_press = copy_tree(nil, b.name)}}
		end
	end
	if #rows == 0 then
		rows[1] = filter ~= "" and ui.text{key = "empty", "No matching worktrees or branches", tone = "muted"} or
			ui.menu_item{key = "files", label = "Open checkout in Files", on_press = ui.intent("switch", {})}
	end
	return ui.menu{key = "checkout_menu", label = "Worktrees", w = compact and 338 or 490, on_toggle = ui.intent("dismiss"),
		ui.field{key = "filter", h = 28, value = st.tree_filter or "", placeholder = "Filter worktrees & branches…", on_change = ui.intent("tree_filter")},
		not p.switchable and ui.text{key = "reason", "Only projects at the repo’s top folder can switch", h = 28, tone = "muted", clip = true} or false,
		table.unpack(rows)}
end

local function view(p, st, compact)
	local modes = {}
	local cur = MODE_OF[p.left_tab] or "sessions"
	local holder = p.lost and not p.web and ui.row{key = "holder", role = "alert", pad = {5, 12}, bg = "pop", gap = 8, align = "center", wrap = true,
		ui.text{key = "lost", "Session holder disconnected", tone = "waiting", grow = 1},
		ui.button{key = "recover", label = "Restart session holder", icon = "refresh", on_press = deck.act("holder_recover", {})}} or false
	if p.home and cur == "sessions" then return ui.column{key = "work", holder} end
	local icons = {sessions = "file_shell", ide = "file_code", jobs = "clock", tools = "deck", settings = "sliders"}
	for _, m in ipairs(MODES) do
		local n = p.counts[m.id]
		modes[#modes + 1] = ui.tab{key = "mode:" .. m.id, label = m.label .. (not compact and n and ("  " .. n) or ""),
			icon = not compact and icons[m.id] or nil, active = cur == m.id, h = compact and 31 or 29, pad = {0, compact and 5 or 8},
			fg = cur == m.id and "hi" or "muted", bg = cur == m.id and "sel" or nil,
			on_press = mode(p, m.id),
			on_drop = m.id == "sessions" and cur == "ide" and p.insert and ui.intent("insert_paths", {accept_drag = true, tab_id = p.active}) or nil}
	end
	return ui.column{key = "work", bg = "rail",
		not compact and address(p, st, cur) or ui.row{key = "context", pad = {4, 9}, gap = 6,
			ui.text{key = "project", p.project, w = "grow", weight = "medium", clip = true},
			not p.chat and p.checkout and ui.button{key = "checkout", label = p.checkout, icon = "branch", max_w = 144, clip = true, on_press = ui.intent("checkouts")} or
			ui.text{key = "location", p.machine, tone = "muted", max_w = 144, clip = true}}, holder,
		st.panes and cur == "sessions" and p.session ~= 0 and ui.menu{key = "pane_menu", w = 196, on_toggle = ui.intent("dismiss"),
			ui.menu_item{key = "split_right", label = "Split right", desc = "⌘D", on_press = ui.intent("tab_do", {op = "split_right"})},
			ui.menu_item{key = "split_down", label = "Split down", desc = "⇧⌘D", on_press = ui.intent("tab_do", {op = "split_down"})},
			ui.menu_item{key = "zoom", label = p.zoomed ~= 0 and "Unzoom" or "Zoom", desc = "⇧⌘↩",
				disabled = p.panes < 2 and p.zoomed == 0, on_press = ui.intent("tab_do", {op = "zoom"})}} or false,
		st.checkouts and not p.chat and worktrees(p, st, compact) or false,
		p.confirm_host and st.cleanup_seq and p.seq <= st.cleanup_seq and ui.text{key = "confirm_cleanup", "Confirm at your Mac · " .. p.confirm_host, tone = "muted"} or false,
		p.cleanup_error and st.cleanup_seq and p.seq > st.cleanup_seq and ui.row{key = "cleanup_failure", gap = 6, pad = {4, 12}, role = "alert",
			ui.text{key = "error", "Could not clean up: " .. p.cleanup_error, grow = 1, wrap = true, tone = "error"},
			ui.button{key = "dismiss", label = "Dismiss", on_press = ui.intent("dismiss_cleanup")}} or false,
		ui.tabs{key = "modes", label = "Project tabs", pad = compact and 3 or {4, 12, 7, 12}, gap = compact and 1 or 4, bg = "rail", table.unpack(modes)},
		ui.separator{key = "mode_line"},
		cur == "sessions" and strip(p, st, compact) or false,
		p.can_app and app_form(p, st, compact) or false,
		(cur == "sessions" or cur == "ide") and p.changes and ui.use("deckhand.changes", {key = "changes"}) or false,
		p.ask and comments_ask(p.ask, compact) or false,
	}
end

return ui.component{
	id = "deckhand.work",
	slot = "workspace.work",
	order = 10, -- under a Dry Dock's header
	state = {schema = 1, defaults = {new_open = false, menu_tab = 0, handoff_open = false,
		comments_open = false, editing = 0, edit_text = "", app_command = "", checkouts = false,
		file_kind = "", path = "", file_session = 0}},
	select = function(v)
		local st, tv, pv, fv = v.status or {}, v.tabs or {}, v.panes or {}, v.files or {}
		local cur = st.current_session or 0
		local reply = (v.window or {}).last_result or {}
		local apps = reply.command == "app_declared" and reply.ok and reply.data
		local seq = reply.seq or 0
		if not app_floor or not apps or apps.session ~= cur then app_floor = seq end
		local active = st.active_tab or 0
		local leaves, zoomed, focused_pane = {}, 0, 0
		for _, s in ipairs(pv.sessions or {}) do
			if s.session == cur then
				active = s.active or active
				zoomed, focused_pane = s.zoomed or 0, s.focused or 0
				leaves = {table.unpack(s.panes or {})}
				table.sort(leaves, function(a, b) return (a.slot or 0) < (b.slot or 0) end)
			end
		end
		local tabs, changes, lost, ask, insert = {}, false, st.holder_lost, nil, false
		for _, t in ipairs(tv.items or {}) do
			if t.session == cur then
				if t.set ~= "ide" and t.kind ~= "editor" and t.kind ~= "markdown" and t.kind ~= "changes" then tabs[#tabs + 1] = t end
				if t.comments_ask then ask = t end
				if t.id == st.active_tab then changes = t.kind == "changes" end
				if t.id == active then
					lost = lost or t.holder_lost
					insert = (t.kind == "shell" or t.kind == "pi" or t.kind == "claude") and t.status == "running" and (t.machine or 0) == 0
				end
			end
		end
		local ws, project = v.workspaces or {}, "Deckhand"
		local target = st.session_project or ws.selected
		local machine, host = st.machine or 0, "This Mac"
		local dock, checkout, chat, project_id = nil, nil, false, 0
		for _, x in ipairs(ws.items or {}) do
			if x.id == target then
				machine = x.machine or machine
				checkout = (x.branch or "") ~= "" and x.branch or nil
				chat = x.group == "chats"
				project = chat and "Chats" or (x.name or "") ~= "" and x.name or x.label or project
				if not chat and not x.missing then project_id = x.id end
				break
			end
		end
		for _, m in ipairs(ws.machines or {}) do if m.no == machine then host = m.name end end
		for _, d in ipairs(ws.docks or {}) do if d.project == project_id and (d.project or 0) ~= 0 then dock = d.name end end
		for _, w in ipairs(fv.worktrees or {}) do
			if w.current then checkout = (w.branch or "") ~= "" and w.branch or "Detached HEAD" end
		end
		local web = (v.client or {}).platform == "web"
		local allowed, harnesses = {}, {}
		for _, id in ipairs({"new_shell_tab", "changes_open", "reveal_in_finder", "worktree_session", "new_claude_session", "files_set_root", "worktree_cleanup"}) do
			local can = (st.allowed or {})[id]
			allowed[id] = can == true or (not web and can == nil)
		end
		for _, h in ipairs((v.settings or {}).harnesses or {}) do
			local cmd = h.id == "pi" and "worktree_session" or "new_claude_session"
			if h.installed and HARNESS[h.id] and allowed[cmd] then harnesses[#harnesses + 1] = h.id end
		end
		local window = v.window or {}
		local result = window.last_result or {}
		return {session = cur, active = active, tabs = tabs, panes = #leaves, zoomed = zoomed,
			main_tab = tv.main_tab, session_home = tv.home, insert = insert,
			request = window.request or {}, tips = window.status_tips or {}, closed_page = (window.closed_pages or {})[tostring(st.active_tab)],
			comments = tv.pending_comments or 0, ask = ask, claude_reload = tv.claude_reload, claude_update = tv.claude_update,
			seq = result.seq or 0, cleanup_error = result.command == "worktree_cleanup" and not result.ok and result.error ~= "needs_confirmation" and result.error,
			project = st.workspace or project, workspace = st.workspace, back = st.back_session, machine = host, chat = chat, right = st.right_open ~= false,
			can_app = cur ~= 0 and (st.machine or 0) == 0 and not tv.files_only,
			-- Web and edited copies can't read private declaration replies. Offer the command form there.
			command_only = v.window == nil or web,
			app_seq = seq > app_floor and seq or nil, apps = seq > app_floor and apps.apps or nil,
			title = (tv.session_title or "") ~= "" and tv.session_title or (cur == 0 and "" or "Untitled session"),
			root = (fv.root or ""):match("^@%x+$"), changes = changes, lost = lost, home = st.home_open or st.focus_widget == "atlas", dock = dock, web = web,
			branches = fv.worktree_branches or {}, switchable = fv.worktree_switchable ~= false, harnesses = harnesses,
			comparison = (fv.worktree_default_branch or "") ~= "" and " · vs " .. fv.worktree_default_branch or "",
			allowed = allowed, host = st.host_name or ws.host or "Deckhand host", confirm_host = st.host_name, project_id = project_id, trees = fv.worktrees or {}, change_count = (fv.changes or {}).count,
			checkout = checkout or fv.branch or ((#(fv.worktrees or {}) > 0 or fv.worktree_switchable == false) and "Checkouts"), clearance = st.left_open == false and (v.client or {}).platform == "macos",
			counts = {sessions = tv.project_sessions, jobs = tv.project_jobs, tools = tv.project_tools},
			leaves = leaves, focused_pane = focused_pane, left_tab = st.left_tab or fv.left_tab or "sessions"}
	end,
	render = function(p, st, ctx) return view(p, st, false) end,
	compact = function(p, st, ctx) return view(p, st, true) end,
	intents = {
		insert_tab = function(_, a)
			local src = a.payload
			if not src or src.kind ~= "tab" or not a.pane then return end
			local index = a.index + (a.zone == "right" and 1 or 0)
			if a.pane == src.pane then
				if src.index < index then index = index - 1 end
				if src.pinned or src.index == index then return end
			end
			deck.actions.dispatch(deck.act("move_tab", {tab_id = src.id, pane = a.pane, index = index}))
		end,
		insert_paths = function(_, a)
			local src = a.payload
			if not src or src.kind ~= "file" then return end
			deck.actions.dispatch{kind = "native", action = "explorer_insert", args = {paths = src.handles or {src.handle}, tab_id = a.tab_id}}
		end,
		details = function(st, a) st.details = st.details ~= a.key and a.key or nil end,
		warning = function(st, a) deck.actions.dispatch({kind = "native", action = a.action, args = {tab_id = a.tab_id}}) end,
		mode = function(st, a)
			st.checkouts, st.panes = false, false
			st.new_open, st.menu_tab, st.handoff_open = false, 0, false
			if TAB_OF[a.mode] then
				-- the layout's left tab: what the menus check and View › Jobs shows (the mode follows it);
				-- a navigator hidden with ⌘B stays hidden (keep_layout)
				if TAB_OF[a.mode] ~= a.left_tab then deck.actions.dispatch(deck.act("set_left_tab", {tab = TAB_OF[a.mode], keep_layout = true})) end
			end
		end,
		new_menu = function(st, a)
			st.new_open, st.menu_tab, st.handoff_open = not st.new_open, 0, false
			if st.new_open and a.count then deck.actions.dispatch({kind = "native", action = "changes_count", args = {}}) end
		end,
		new_tab = function(st, a)
			st.new_open = false
			local k, session = a.kind, a.session
			if k == "pi" then deck.actions.dispatch(deck.act("new_chat", {project_id = a.project}))
			elseif k == "editor" or k == "markdown" then st.file_kind, st.path, st.file_session, st.file_root = k, "", session, a.root
			elseif k == "shell" then deck.actions.dispatch(deck.act("new_shell_tab", {session = session}))
			elseif k == "browser" then deck.actions.dispatch(deck.act("browser_open", {session = session, url = "about:blank"}))
			elseif k == "changes" then deck.actions.dispatch(deck.act("changes_open", {session = session}))
			elseif HARNESS[k] then deck.actions.dispatch(deck.act("new_claude_tab", {session = session, harness = k ~= "claude" and k or nil})) end
		end,
		-- a tab's menu: right-click opens it (again: closed); a row runs and closes it
		tab_menu = function(st, a) st.new_open, st.handoff_open = false, false; st.menu_tab = (st.menu_tab == a.tab) and 0 or (a.tab or 0) end,
		tab_do = function(st, a)
			st.menu_tab, st.panes = 0, false
			local op = TAB_OPS[a.op]
			if op then deck.actions.dispatch(op(a)) end
		end,
		dismiss = function(st) st.panes = false; st.new_open, st.menu_tab, st.handoff_open, st.checkouts, st.file_kind = false, 0, false, false, "" end,
		path = function(st, a) st.path = a.value or "" end,
		open_file = function(st)
			local args = {session = st.file_session, path = st.file_root and st.file_root .. "/" .. st.path or st.path}
			deck.actions.dispatch(st.file_kind == "markdown" and deck.act("markdown_open", args) or deck.act("open_file", args))
			st.file_kind = ""
		end,
		panes = function(st) st.panes, st.checkouts = not st.panes, false end,
		checkouts = function(st)
			st.checkouts, st.panes, st.tree_filter, st.tree_path = not st.checkouts, false, "", nil
		end,
		tree_filter = function(st, a) st.tree_filter, st.tree_path = a.value or "", nil end,
		checkout_actions = function(st, a) st.tree_path, st.checkout_session = st.tree_path ~= a.path and a.path or nil, false end,
		checkout_session = function(st) st.checkout_session = not st.checkout_session end,
		checkout_do = function(st, a) st.checkouts = false; deck.actions.dispatch(a.act) end,
		dismiss_cleanup = function(st) st.cleanup_seq = nil end,
		cleanup = function(st, a)
			st.checkouts, st.cleanup_seq = false, a.seq
			deck.actions.dispatch(deck.act("worktree_cleanup", {path = a.path}))
		end,
		switch = function(st, a)
			st.checkouts = false
			deck.actions.dispatch(deck.act("set_left_tab", {tab = "files", keep_layout = true}))
			if a.path then deck.actions.dispatch(deck.act("files_set_root", a)) end
		end,
		handoff = function(st) st.new_open, st.menu_tab, st.handoff_open = false, 0, not st.handoff_open end,
		continue = function(st, a)
			st.handoff_open = false
			deck.actions.dispatch(deck.act("pi_handoff", a))
		end,
		comments = function(st, a) st.comments_open, st.edit_serial, st.editing = a.open, a.serial, 0 end,
		edit = function(st, a)
			st.comments_open, st.edit_serial = true, a.serial
			st.editing, st.edit_text = a.id or 0, a.value or a.text or ""
		end,
		edit_save = function(st, a)
			local text = a.value or (st.editing == a.id and st.edit_text) or a.text
			deck.actions.dispatch(deck.act("comment_edit", {comment_id = a.id, text = text}))
			st.comments_open, st.edit_serial, st.editing = true, a.serial, 0
		end,
		app_form = function(st, a)
			st.new_open, st.app_command = false, ""
			if a.command_only then st.app_session = a.session
			else deck.actions.dispatch(deck.act("app_declared", {session = a.session})) end
		end,
		app_command = function(st, a) st.app_edit, st.app_command = a.seq, a.value or "" end,
		app_close = function(st, a)
			st.app_closed, st.app_session, st.app_command = a.seq, nil, ""
			if a.session then deck.actions.dispatch(deck.act("new_app_tab", {session = a.session, name = a.name, command = a.command})) end
		end,
	},
}
