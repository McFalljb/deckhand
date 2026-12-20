-- deckhand.work: the work area's chrome (W09 D03/D05; workspace.work, over its active
-- canvas). The project tabs Session · IDE · Jobs · Tools · Settings (each works without a session: IDE is
-- deckhand.ide, Tools deckhand.agent_setup, Jobs whatever extends the workspace.jobs slot, W11's), and in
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
local kit = ui.kit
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

local ICON = {pi = "harness_pi", agy = "harness_agy", copilot = "harness_copilot", shell = "file_shell", claude = "harness_claude", codex = "harness_codex",
	browser = "eye", changes = "file_doc", editor = "file_code", markdown = "file_doc", app = "deck"}
local function peer_mute_control(t, p)
	if not t or not t.peer_supported then return nil end
	if not p.web then
		return ui.toggle{key = "peer_mute", label = t.peer_muted and "Muted" or "Mute peers",
			desc = t.peer_muted and "Unmute peer messages" or "Mute peer messages",
			on = t.peer_muted == true,
			on_toggle = deck.act("peer_set_mute", {tab_id = t.id, muted = not t.peer_muted}),
			ui.tooltip{key = "tip", t.peer_muted and "Unmute peer messages for this tab" or "Mute incoming peer messages for this tab"}}
	elseif t.peer_muted then
		return ui.badge{key = "peer_muted_status", "Muted · Manage on Mac", tone = "muted"}
	end
	return nil
end

-- The focused tab's own tools: Restart an exited agent, Reload, Continue elsewhere, Keep a
-- preview, Markdown source, browser comments (send, edit, delete), close.
local function tab_tools(t, p, st, compact)
	if t == nil then return false end
	local kids = {}
	-- Restart for an exited agent tab: pi's, or a Claude-record tab's (Claude Code, Codex, Antigravity, Copilot)
	if t.status == "exited" and t.kind == "pi" then
		kids[#kids + 1] = kit.button{key = "restart", label = "Restart", on_press = deck.act("pi_restart", {tab_id = t.id}),
			ui.tooltip{key = "tip", "Start pi again in this tab, on the same session"}}
		if t.pick_model then
			kids[#kids + 1] = kit.button{key = "restart_model", label = "Restart with model…",
				on_press = deck.act("pi_restart", {tab_id = t.id, pick_model = true}),
				ui.tooltip{key = "tip", "Start pi again on the same session, then pick another model in pi's selector"}}
		end
	elseif t.status == "exited" and t.kind == "claude" then
		kids[#kids + 1] = kit.button{key = "restart", label = "Restart", on_press = deck.act("claude_restart", {tab_id = t.id}),
			t.harness == "agy" and ui.tooltip{key = "tip", "Start Antigravity again in this tab (a new conversation: Deckhand does not know its conversation yet)"} or false}
		if t.pick_model then
			kids[#kids + 1] = ui.button{key = "restart_model", label = "Restart with model…",
				on_press = deck.act("claude_restart", {tab_id = t.id, pick_model = true}),
				ui.tooltip{key = "tip", "Start Claude Code again, resuming its conversation, then pick another model (/model)"}}
		end
	end
	if t.reload == "changed" and t.kind == "pi" then
		kids[#kids + 1] = kit.button{key = "reload", label = "Reload", desc = "A file pi reads changed", on_press = deck.act("pi_reload", {tab_id = t.id})}
	elseif t.reload == "update" and t.kind == "pi" and not p.pi_update then
		kids[#kids + 1] = kit.button{key = "reload", label = "Restart to update pi", on_press = deck.act("pi_restart_updated", {})}
	elseif t.reload == "changed" and t.kind == "claude" and (p.web or t.harness ~= "claude") then
		kids[#kids + 1] = kit.button{key = "reload", label = "Reload", desc = "A file it reads at start changed",
			on_press = deck.act("claude_restart_changed", {harness = (t.harness == "codex" or t.harness == "copilot") and t.harness or nil})}
	elseif t.reload == "update" and t.kind == "claude" and p.web then
		kids[#kids + 1] = kit.button{key = "reload", label = "Restart to update Claude Code", on_press = deck.act("claude_restart_changed", {update = true})}
	end
	if t.kind == "pi" and #(t.handoff or {}) > 0 then
		kids[#kids + 1] = kit.button{key = "handoff", label = st.handoff_open and "Cancel" or "Continue elsewhere…", on_press = ui.intent("handoff")}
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
	local pm = peer_mute_control(t, p)
	if pm then kids[#kids + 1] = pm end
	if compact and not t.pinned and t.id ~= p.main_tab then
		kids[#kids + 1] = kit.icon_button{key = "close", icon = "close", label = "Close tab…", on_press = deck.act("close_tab", {tab_id = t.id})}
	end
	if #kids == 0 then return false end
	return kit.toolbar{key = "tab_tools", label = "Tab actions", table.unpack(kids)}
end

-- Continue this conversation on another machine: one row per machine and project that takes it.
local function handoff_menu(t, st)
	if t == nil or not st.handoff_open or t.kind ~= "pi" or #(t.handoff or {}) == 0 then return false end
	local rows = {}
	for i, h in ipairs(t.handoff) do
		rows[#rows + 1] = h.to_project_id == 0 and kit.menu_item{key = "more:" .. i, label = h.label, disabled = true} or
			kit.menu_item{key = "to:" .. h.to_project_id, label = "Continue on " .. h.label,
			on_press = ui.intent("continue", {project_id = h.project_id, pi_session_id = h.pi_session_id,
				to_project_id = h.to_project_id, run = h.run, folder = h.folder})}
	end
	return kit.menu{key = "handoff_menu", on_toggle = ui.intent("dismiss"), w = 264, label = "Continue this conversation on", table.unpack(rows)}
end

-- Every close, including ⌘W, asks the core first. Only the requested tab can answer;
-- the core still checks delivery and any separate close confirmation.
local function comments_ask(t, compact)
	local cancel = deck.act("comments_ask_cancel", {})
	return kit.dialog{key = "comments_ask:" .. t.id, label = "Unsent comments", w = compact and 338 or 460, on_toggle = cancel,
		ui.text{key = "tab", "Close “" .. (t.title ~= "" and t.title or kind_label(t)) .. "”?", clip = true},
		ui.text{key = "message", "Send this tab’s pending comments before closing, or drop them?", wrap = true},
		kit.toolbar{key = "choices", label = "Close tab", justify = "end",
			kit.button{key = "cancel", label = "Cancel", on_press = cancel},
			kit.button{key = "drop", label = "Drop and close", intent = "danger", on_press = deck.act("close_tab", {tab_id = t.id, comments = "drop"})},
			kit.button{key = "send", label = "Send and close", on_press = deck.act("close_tab", {tab_id = t.id, comments = "send"})}}}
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
				kit.button{key = "cancel", label = "Cancel", on_press = cancel},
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
	for _, key in ipairs({"pi_update", "pi_reload"}) do
		local bar, restart = p[key], key == "pi_update"
		if bar then
			local open, lines = st.details == key, {}
			if open then
				for i, line in ipairs(bar.details or {}) do
					lines[i] = ui.text{key = "line:" .. i, line, w = "grow", elide = "middle"}
				end
				if #lines == 0 then lines[1] = ui.text{key = "empty", "No pi tab is running"} end
			end
			rows[#rows + 1] = ui.column{key = key, gap = 4,
				kit.toolbar{key = "bar", label = restart and "Restart pi tabs" or "Reload pi tabs",
					ui.text{key = "message", bar.message, grow = 1, wrap = true},
					kit.button{key = "details", label = open and "Hide details" or "Details", intent = "quiet", on_press = ui.intent("details", {key = key}),
						ui.tooltip{key = "tip", open and "Hide the list" or restart and "Which pi tabs run an older pi" or "Which files changed, and what each pi tab does"}},
					kit.button{key = "later", label = "Later", intent = "quiet", on_press = deck.act("pi_reload_later", {restart = restart}),
						ui.tooltip{key = "tip", restart and "Hide this until the next pi update (stops waiting restarts)" or "Hide this until the next change (stops waiting reloads)"}},
					bar.can and kit.button{key = restart and "restart" or "reload", label = restart and "Restart" or "Reload",
						on_press = restart and deck.act("pi_restart_updated", {}) or deck.act("pi_reload_all", {only_changed = true}),
						ui.tooltip{key = "tip", restart and "Restart the idle pi tabs on the new pi (same session); busy ones once idle" or "Reload the idle pi tabs now (/reload; sessions stay); busy ones once idle"}} or false},
				open and ui.scroll{key = "list", max_h = 150, gap = 4, table.unpack(lines)} or false}
		end
	end
	for _, key in ipairs({"claude_reload", "claude_update"}) do
		local bar, update = p[key], key == "claude_update"
		if bar then
			local args = {update = update}
			local details = {}
			if st.details == key then
				details[1] = ui.text{key = "note", "Each tab resumes its conversation. Background work stops.", wrap = true, tone = "muted"}
				for i, path in ipairs(bar.files or {}) do details[i + 1] = ui.text{key = "file:" .. i, path, w = "grow", elide = "middle"} end
			end
			rows[#rows + 1] = ui.column{key = key, gap = 4,
				ui.row{key = "bar", gap = 6, align = "center", wrap = true,
					ui.text{key = "message", bar.message, grow = 1, wrap = true},
					ui.button{key = "details", label = "Details", on_press = ui.intent("details", {key = key})},
					ui.button{key = "later", label = "Later", on_press = deck.act("claude_reload_later", args)},
					bar.can and kit.button{key = "restart", label = "Restart", on_press = deck.act("claude_restart_changed", args),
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

-- Per-item peer messaging notice bar (completely separate from claude_held): delegates to
-- deckhand.peer_notices so desktop, Atlas Home, and compact sessions share one implementation.
local function peer_notices_bar(t)
	if not t or #(t.peer_notices or {}) == 0 then return false end
	return ui.use("deckhand.peer_notices", {key = "peer_bar"})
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
				ui.text{key = "detail", detail, tone = "muted", w = "grow", elide = "middle"}}
			if #rows == 60 then break end
		end
	end
	return kit.dialog{key = "app_form", label = "New app tab", w = compact and 338 or 530, on_toggle = close,
		ui.focus_group{key = "body", nav = "vertical", gap = 8,
			kit.field{key = "app_command", label = p.command_only and "Command" or "Project app or command", value = text, icon = "search",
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
				kit.button{key = "app_cancel", label = "Cancel", on_press = close}}}}
end

-- A badge opens its own tab's editor until the first edit, cancel or list toggle.
local function comment_state(p, st)
	local r = p.request
	p.edit_serial = r.serial or 0
	if r.id == "comment_edit" and r.tab == p.active and p.edit_serial > (st.edit_serial or 0) then p.marker = r.target end
	p.comments_open = p.marker ~= nil or st.comments_open
end

local function strip(p, st, compact)
	local focused = p.focused
	if p.session == 0 then return false end
	comment_state(p, st)
	local new = {}
	for _, k in ipairs({"shell", "claude", "codex", "agy", "copilot", "browser", not p.chat and "changes" or nil}) do
		new[#new + 1] = kit.menu_item{key = "new:" .. k, label = HARNESS[k] or KIND[k], icon = ICON[k],
			on_press = ui.intent("new_tab", {kind = k, session = p.session}),
			k == "shell" and ui.tooltip{key = "tip", "New shell tab ⌘T"} or
			k == "changes" and p.change_count and ui.tooltip{key = "tip", "Changes in this checkout: " .. p.change_count .. (p.change_count == 1 and " file" or " files")} or false}
	end
	if p.can_app then
		new[#new + 1] = kit.menu_item{key = "new:app", label = "New app tab…", icon = "deck",
			on_press = ui.intent("app_form", {session = p.session, command_only = p.command_only})}
	end
	if p.project_id ~= 0 then
		new[#new + 1] = kit.menu_item{key = "new:pi", label = "New pi session", icon = ICON.pi,
			on_press = ui.intent("new_tab", {kind = "pi", project = p.project_id})}
	end
	for _, k in ipairs({"editor", "markdown"}) do
		new[#new + 1] = kit.menu_item{key = "new:" .. k, label = KIND[k], icon = ICON[k],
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
			ui.use("deckhand.tab_strip", {key = "session_strip"}),
			kit.toolbar{key = "tab_actions", label = "Session tabs", min_h = 44,
				kit.button{key = "new", label = st.new_open and "Close" or "New tab", icon = "plus", on_press = ui.intent("new_menu")},
				tab_tools(focused, p, st, compact),
			},
			st.new_open and kit.menu{key = "new_menu", label = "New tab", on_toggle = ui.intent("dismiss"), table.unpack(new)} or false,
			alerts(focused, p, st), peer_notices_bar(focused), open_file,
			handoff_menu(focused, st),
			comment_list(focused, p, st),
		}
	end
	-- Adding a comment must not push the destination agent tab out of reach.
	local comments = focused and ((focused.comments or 0) > 0 or #(focused.comment_list or {}) > 0)
	local tools = tab_tools(focused, p, st, compact)
	return ui.column{key = "strip",
		ui.row{key = "tab_row", min_h = 36, pad = {0, 8}, gap = 4, bg = "bg_app", align = "center",
			ui.use("deckhand.tab_strip", {key = "session_strip", grow = 1}),
			not comments and tools or false,
			kit.icon_button{key = "new", label = "New tab", icon = "plus", dense = true, fg = "text_secondary", selected = st.new_open, on_press = ui.intent("new_menu", {count = not p.web and not p.chat})},
		},
		st.new_open and kit.menu{key = "new_menu", label = "New tab", w = 192, on_toggle = ui.intent("dismiss"), table.unpack(new)} or false,
		handoff_menu(focused, st),
		ui.separator{key = "tab_line"},
		comments and tools and ui.row{key = "comment_actions", pad = {4, 8}, tools} or false,
		alerts(focused, p, st), peer_notices_bar(focused), open_file,
		comment_list(focused, p, st),
	}
end

local function mode(p, m)
	if m == "sessions" and p.workspace then
		return p.back and deck.act("focus_session", {session = p.back}) or deck.act("show_no_session", {})
	end
	return ui.intent("mode", {mode = m, left_tab = p.left_tab})
end

-- One calm header row: project / title and its machine or pane context, the project modes, then
-- quiet icons (Inspect UI, pane actions, Back, Show Inspector).
local function address(p, st, cur, modes)
	local sessions = cur == "sessions"
	local name = p.dock or p.project
	local title = ({ide = "Editor", jobs = "Jobs", tools = "Tools", settings = "Settings"})[cur] or p.title
	return ui.row{key = "address", min_h = 44, pad = {0, 8, 0, 12}, gap = 4, bg = p.dock and "dock_bg" or "bg_app", align = "center",
		p.clearance and ui.spacer{key = "lights", w = 32} or false,
		p.chat and ui.icon{key = "chat", name = "chat", fg = "text_secondary"} or
			p.dock and ui.icon{key = "dock", name = "anchor", fg = "dock_accent"} or false,
		kit.button{key = "project_name", label = name, intent = "quiet", dense = true, fg = p.dock and "dock_accent" or "text_secondary", pad = {4, 6}, max_w = 160, clip = true,
			on_press = deck.act("set_focus", {widget = "picker"}), ui.tooltip{key = "tip", name}},
		title ~= "" and ui.text{key = "slash", "/", fg = "text_secondary"} or false,
		ui.row{key = "title_space", w = "grow", min_w = 64, gap = 8, align = "center", clip = true, pad = {0, 0, 0, 4},
			ui.text{key = "session_title", title, weight = "medium", elide = "end", clip = true},
			ui.use("deckhand.location", {key = "context"})},
		modes or false,
		kit.icon_button{key = "inspect_ui", label = "Inspect UI · point at an element or region", icon = "compose", dense = true, fg = "text_secondary",
			on_press = ui.intent("inspect_ui", {web = p.web})},
		sessions and p.session ~= 0 and kit.icon_button{key = "pane_actions", icon = "more", dense = true, label = "Split or zoom pane",
			selected = st.panes, fg = (st.panes or p.zoomed ~= 0) and "text" or "text_secondary", on_press = ui.intent("panes")} or false,
		not sessions and kit.button{key = "back", label = "←  " .. (p.back and "Back to session" or p.workspace and "Bridge" or p.session == 0 and "Sessions" or p.title),
			intent = "quiet", dense = true, max_w = 175, clip = true, fg = "text_secondary", on_press = mode(p, "sessions")} or false,
		p.inspector_closed and (not sessions or p.session ~= 0 or p.has_sessions) and kit.icon_button{
			key = "show_inspector", icon = "sidebar_right", label = "Show Inspector", dense = true, fg = "text_secondary",
			on_press = p.overlay_rails and deck.act("set_focus", {widget = "inspector"}) or deck.act("set_layout", {right_open = true})} or false,
	}
end

-- The project modes as one segmented control (kit.segmented's look). Every segment keeps its
-- action, Session keeps its drop target in the IDE, and a count shows in quiet text.
local function mode_buttons(p, cur, compact)
	local modes = {}
	for _, m in ipairs(MODES) do
		local n = p.counts[m.id]
		local on = cur == m.id
		local count = not compact and n and n > 0 and n or nil
		modes[#modes + 1] = ui.button{key = "mode:" .. m.id, label = m.label .. (count and ("  " .. count) or ""), hide_label = true, selected = on,
			bg = on and "bg_overlay" or nil, border = on and "border" or nil, fg = on and "text" or "text_secondary",
			radius = "radius.sm", min_h = compact and 40 or 24, pad = {2, 10}, gap = 6, justify = "center",
			on_press = mode(p, m.id),
			on_drop = m.id == "sessions" and cur == "ide" and p.insert and ui.intent("insert_paths", {accept_drag = true, tab_id = p.active}) or nil,
			ui.text{key = "mode_label", m.label, weight = on and "medium" or nil},
			count and ui.text{key = "count", tostring(count), size = "caption", fg = "text_secondary", tabular = true} or false}
	end
	return modes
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
			rows[#rows + 1] = kit.menu_item{key = "session", label = "New session here", icon = "plus", on_press = ui.intent("checkout_session")}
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
	rows[#rows + 1] = kit.menu_item{key = "copy_path", label = "Copy path", on_press = copy_tree(w.path)}
	if (w.branch or "") ~= "" then rows[#rows + 1] = kit.menu_item{key = "copy_branch", label = "Copy branch name", on_press = copy_tree(w.path, w.branch)} end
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
				kit.menu_item{key = "switch:" .. i, label = (w.current and "✓ " or "") .. label .. " · " .. (p.web and kind or w.path),
					w = "grow", clip = true, disabled = not switch, on_press = switch and ui.intent("switch", {path = w.path}) or nil,
					on_context = more, ui.tooltip{key = "tip", kind .. " · " .. w.path}}, tree_badge(w),
				ui.button{key = "actions:" .. i, icon = "more", label = "Actions", on_press = more}}
			if st.tree_path == w.path then checkout_actions(rows, p, st, w) end
			-- The core rechecks eligibility on a worker and asks in its protected confirmation bar.
			if w.cleanable and p.allowed.worktree_cleanup then
				local busy = w.cleanup == "checking" or w.cleanup == "removing"
				local action = w.cleanup == "checking" and "Checking…" or (w.cleanup == "removing" and "Removing…" or "Clean up…")
				rows[#rows + 1] = kit.menu_item{key = "cleanup:" .. i, label = action .. " · " .. label, tone = busy and "muted" or "error",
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
			kit.menu_item{key = "files", label = "Open checkout in Files", on_press = ui.intent("switch", {})}
	end
	return kit.menu{key = "checkout_menu", label = "Worktrees", w = compact and 338 or 490, on_toggle = ui.intent("dismiss"),
		ui.field{key = "filter", h = 28, value = st.tree_filter or "", placeholder = "Filter worktrees & branches…", on_change = ui.intent("tree_filter")},
		not p.switchable and ui.text{key = "reason", "Only projects at the repo’s top folder can switch", h = 28, tone = "muted", clip = true} or false,
		table.unpack(rows)}
end

local function view(p, st, compact, placement)
	if placement == "ide_checkout" then
		if p.chat or not p.checkout then return ui.row{key = "none", hidden = true} end
		return ui.column{key = "worktrees",
			kit.button{key = "picker", label = "Worktrees · " .. p.checkout, hide_label = true, icon = "branch", dense = true,
				border = "line_strong", selected = st.checkouts, on_press = ui.intent("checkouts"),
				ui.text{key = "branch", p.checkout, elide = "middle", max_w = compact and 90 or 180},
				ui.icon{key = "more", name = "chevron_down", tone = "secondary"},
				ui.tooltip{key = "tip", "Worktrees and branches of this repository"}},
			st.checkouts and worktrees(p, st, compact) or false,
			p.confirm_host and st.cleanup_seq and p.seq <= st.cleanup_seq and ui.text{key = "confirm_cleanup", "Confirm at your Mac · " .. p.confirm_host, tone = "muted"} or false,
			p.cleanup_error and st.cleanup_seq and p.seq > st.cleanup_seq and ui.row{key = "cleanup_failure", gap = 6, role = "alert",
				ui.text{key = "error", "Could not clean up: " .. p.cleanup_error, grow = 1, wrap = true, tone = "error"},
				ui.button{key = "dismiss", label = "Dismiss", on_press = ui.intent("dismiss_cleanup")}} or false}
	end
	local cur = MODE_OF[p.left_tab] or "sessions"
	-- changes_open reveals the IDE. Keep the same placement (including Atlas)
	-- while that session's file list and selected diff arrive.
	local sheets = compact and p.web and (cur == "sessions" or cur == "ide") and p.session ~= 0 and not p.files_only and ui.use("deckhand.compact_sheets", {key = "sheets:" .. p.session}) or false
	local holder = p.lost and not p.web and ui.row{key = "holder", role = "alert", pad = {5, 12}, bg = "pop", gap = 8, align = "center", wrap = true,
		ui.text{key = "lost", "Session holder disconnected", tone = "waiting", grow = 1},
		ui.button{key = "recover", label = "Restart session holder", icon = "refresh", on_press = deck.act("holder_recover", {})}} or false
	if p.home and cur == "sessions" then
		-- Atlas's page lists the tabs opened in it (atlas.lua); the one in front keeps its own tools
		-- here, without the session's bars, and a close with unsent comments still asks.
		-- Pinned peer-supported tabs (Atlas Home's primary Pi tab) still expose their peer Mute toggle.
		local active_home = p.home_open and p.focused or nil
		local t = active_home and not active_home.pinned and active_home or nil
		if t then comment_state(p, st) end
		local tools = t and tab_tools(t, p, st, compact) or false
		if not tools and active_home then
			local pm = peer_mute_control(active_home, p)
			if pm then tools = kit.toolbar{key = "tab_tools", label = "Tab actions", pm} end
		end
		return ui.column{key = "work", holder, sheets and ui.row{key = "context", sheets} or false,
			tools,
			t and alerts(t, {closed_page = p.closed_page, comments = p.comments, session = p.session, web = p.web}, st) or false,
			peer_notices_bar(active_home),
			t and comment_list(t, p, st) or false,
			t and p.changes and ui.use("deckhand.changes", {key = "changes"}) or false,
			p.ask and comments_ask(p.ask, compact) or false}
	end
	local inline = not compact and not p.overlay_rails
	local modes = mode_buttons(p, cur, compact)
	local navigation = compact and ui.tabs{key = "modes", role = "toolbar", label = "Project modes", min_h = 48, pad = {0, 8}, gap = 4, table.unpack(modes)}
		or ui.scroll{key = "mode_scroll", axis = "x", h = "fit", pad = inline and 0 or {4, 8},
			ui.row{key = "modes", role = "toolbar", label = "Project modes", nav = "horizontal", w = "fit", gap = 2, pad = 2, align = "center",
				bg = "bg_field", border = "border", radius = "radius.md", table.unpack(modes)}}
	return ui.column{key = "work", bg = "bg_app",
		not compact and address(p, st, cur, inline and navigation) or ui.row{key = "context", pad = {4, 9}, gap = 6,
			ui.text{key = "project", p.project, w = "grow", weight = "medium", clip = true},
			ui.text{key = "location", p.machine, tone = "muted", max_w = 144, clip = true}, sheets}, holder,
		st.panes and cur == "sessions" and p.session ~= 0 and kit.menu{key = "pane_menu", label = "Pane actions", w = 196, on_toggle = ui.intent("dismiss"),
			kit.menu_item{key = "split_right", label = "Split right", desc = "⌘D", on_press = ui.intent("tab_do", {op = "split_right"})},
			kit.menu_item{key = "split_down", label = "Split down", desc = "⇧⌘D", on_press = ui.intent("tab_do", {op = "split_down"})},
			kit.menu_item{key = "zoom", label = p.zoomed ~= 0 and "Unzoom" or "Zoom", desc = "⇧⌘↩",
				disabled = p.panes < 2 and p.zoomed == 0, on_press = ui.intent("tab_do", {op = "zoom"})}} or false,
		not inline and navigation or false,
		ui.separator{key = "mode_line"},
		cur == "sessions" and strip(p, st, compact) or false,
		p.can_app and app_form(p, st, compact) or false,
		cur == "sessions" and p.changes and ui.use("deckhand.changes", {key = "changes"}) or false,
		p.ask and comments_ask(p.ask, compact) or false,
	}
end

return ui.component{
	id = "deckhand.work",
	slot = "workspace.work",
	order = 10, -- under a Dry Dock's header
	state = {schema = 1, defaults = {new_open = false, handoff_open = false,
		comments_open = false, editing = 0, edit_text = "", app_command = "", checkouts = false,
		file_kind = "", path = "", file_session = 0}},
	select = function(v)
		local st, tv, pv, fv = v.desk or v.status or {}, v.tabs or {}, v.panes or {}, v.files or {}
		local cur = st.current_session or 0
		local reply = (v.window or {}).last_result or {}
		local apps = reply.command == "app_declared" and reply.ok and reply.data
		local seq = reply.seq or 0
		if not app_floor or not apps or apps.session ~= cur then app_floor = seq end
		local active = st.active_tab or 0
		local count, zoomed = 0, 0
		for _, s in ipairs(pv.sessions or {}) do
			if s.session == cur then
				active = s.active or active
				zoomed, count = s.zoomed or 0, #(s.panes or {})
			end
		end
		local focused, changes, lost, ask, insert = nil, false, st.holder_lost, nil, false
		for _, t in ipairs(tv.items or {}) do
			if t.session == cur then
				if t.comments_ask then ask = t end
				if t.id == st.active_tab then changes = t.kind == "changes" end
				if t.id == active then
					focused = t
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
		local web = not v.client.caps.local_window
		-- Same breakpoint as root.lua: reveal the sheet without changing the saved rail.
		local overlay_rails = v.client.profile ~= "compact" and (v.client.width_class or "wide") ~= "wide"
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
		return {session = cur, files_only = tv.files_only, active = active, focused = focused, panes = count, zoomed = zoomed,
			main_tab = tv.main_tab, insert = insert,
			request = window.request or {}, closed_page = (window.closed_pages or {})[tostring(st.active_tab)],
			comments = tv.pending_comments or 0, ask = ask, claude_reload = tv.claude_reload, claude_update = tv.claude_update,
			pi_reload = tv.pi_reload, pi_update = tv.pi_update,
			seq = result.seq or 0, cleanup_error = result.command == "worktree_cleanup" and not result.ok and result.error ~= "needs_confirmation" and result.error,
			project = st.workspace or project, workspace = st.workspace, back = st.back_session, machine = host, chat = chat,
			overlay_rails = overlay_rails, has_sessions = (st.session_count or 0) > 0,
			inspector_closed = st.focus_widget ~= "inspector" and (overlay_rails or st.right_open == false),
			can_app = cur ~= 0 and (st.machine or 0) == 0 and not tv.files_only,
			-- Web and edited copies can't read private declaration replies. Offer the command form there.
			command_only = v.window == nil or web,
			app_seq = seq > app_floor and seq or nil, apps = seq > app_floor and apps.apps or nil,
			title = (tv.session_title or "") ~= "" and tv.session_title or (cur == 0 and "" or "Untitled session"),
			root = (fv.root or ""):match("^@%x+$"), changes = changes, lost = lost, home = st.home_open or st.atlas_focus or st.focus_widget == "atlas", home_open = st.home_open == true, dock = dock, web = web,
			branches = fv.worktree_branches or {}, switchable = fv.worktree_switchable ~= false, harnesses = harnesses,
			comparison = (fv.worktree_default_branch or "") ~= "" and " · vs " .. fv.worktree_default_branch or "",
			allowed = allowed, host = st.host_name or ws.host or "Deckhand host", confirm_host = st.host_name, project_id = project_id, trees = fv.worktrees or {}, change_count = (fv.changes or {}).count,
			checkout = checkout or fv.branch or ((#(fv.worktrees or {}) > 0 or fv.worktree_switchable == false) and "Checkouts"), clearance = st.left_open == false and not web,
			counts = {sessions = tv.project_sessions, jobs = tv.project_jobs, tools = tv.project_tools},
			left_tab = st.left_tab or fv.left_tab or "sessions"}
	end,
	render = function(p, st, ctx) return view(p, st, false, ctx.placement) end,
	compact = function(p, st, ctx) return view(p, st, true, ctx.placement) end,
	intents = {
		inspect_ui = function(_, a)
			if not a.web then deck.actions.dispatch{kind = "native", action = "inspect_ui"} end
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
			st.new_open, st.handoff_open = false, false
			if TAB_OF[a.mode] then
				-- the layout's left tab: what the menus check and View › Jobs shows (the mode follows it);
				-- a navigator hidden with ⌘B stays hidden (keep_layout)
				if TAB_OF[a.mode] ~= a.left_tab then deck.actions.dispatch(deck.act("set_left_tab", {tab = TAB_OF[a.mode], keep_layout = true})) end
			end
		end,
		new_menu = function(st, a)
			st.new_open, st.handoff_open = not st.new_open, false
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
		tab_do = function(st, a)
			st.panes = false
			if a.op == "zoom" then deck.actions.dispatch(deck.act("zoom_pane", {}))
			else deck.actions.dispatch(deck.act("split_pane", {direction = a.op == "split_right" and "right" or "down"})) end
		end,
		dismiss = function(st) st.panes = false; st.new_open, st.handoff_open, st.checkouts, st.file_kind = false, false, false, "" end,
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
		handoff = function(st) st.new_open, st.handoff_open = false, not st.handoff_open end,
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
