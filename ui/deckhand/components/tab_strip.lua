-- Session has one strip. Each IDE leaf places the same component with its pane id.
local k = ui.kit
local KIND = {pi = "pi", shell = "Shell", editor = "Editor", changes = "Changes", markdown = "Markdown",
	browser = "Browser", app = "App", claude = "Claude Code", atlas_view = "Atlas"}
local HARNESS = {pi = "pi", claude = "Claude Code", codex = "Codex", agy = "Antigravity", copilot = "Copilot"}
-- What a tab is called in the strip: its harness for an agent tab, else its kind.
local function kind_label(t)
	if t.harness ~= nil and t.harness ~= "" then return HARNESS[t.harness] or t.harness end
	return KIND[t.kind] or t.kind
end

local function marks(t)
	local m = {}
	if t.dirty then m[#m + 1] = "●" end
	if t.waiting then m[#m + 1] = "Waiting" elseif t.question then m[#m + 1] = "Question" elseif t.unseen then m[#m + 1] = t.done and "Finished · Unread" or "Unread"
	elseif t.done then m[#m + 1] = "Finished" end
	if t.agent == "working" then m[#m + 1] = "Working" elseif t.agent == "error" then m[#m + 1] = "Error" end
	if t.status == "exited" then m[#m + 1] = "Exited" end
	if t.preview then m[#m + 1] = "Preview" end
	if t.permission_mode ~= nil and t.permission_mode ~= "" then m[#m + 1] = t.permission_mode end
	if t.peer_muted then m[#m + 1] = "Peer messages muted" end
	if (t.comments or 0) > 0 then m[#m + 1] = t.comments .. " comments" end
	return table.concat(m, " · ")
end

local ICON = {pi = "harness_pi", agy = "harness_agy", copilot = "harness_copilot", shell = "file_shell", claude = "harness_claude", codex = "harness_codex",
	browser = "eye", changes = "file_doc", editor = "file_code", markdown = "file_doc", app = "deck"}
-- Unread output is not evidence that a turn has finished.
local function state_mark(t)
	if t.waiting then return "mark_waiting", "waiting" end
	if t.agent == "error" then return "mark_error", "error" end
	if t.question then return "mark_question", "question" end
	if t.unseen then return "bell", t.agent == "working" and "running" or "text_secondary" end
	if t.done then return "check", "done" end
end

local function tab(t, p, compact, shortcut, index)
	local mark, ink = state_mark(t)
	local d = marks(t)
	local origin = (t.opened_by_mod or "") ~= "" and t.opened_by_mod or nil -- the mod's name (ui_view.odin)
	local tip = t.exit_message or p.tips["tab:" .. t.id] or (p.ide and t.title ~= "" and t.title) or ((t.model or "") ~= "" and kind_label(t) .. " · model " .. t.model)
	return ui.tab{key = "tab:" .. t.id, shortcut = shortcut, label = (t.preview and "Preview · " or "") .. (t.title ~= "" and t.title or kind_label(t)) .. (t.dirty and " •" or ""),
		desc = (d ~= "" and (kind_label(t) .. " · " .. d) or kind_label(t)) .. (origin and " · Opened by mod " .. origin or ""),
		active = t.id == p.active, icon = ICON[t.harness] or ICON[t.kind], max_w = 192, clip = true, min_h = compact and 44 or 38,
		-- the active tab: its text and a 2 px underline in the text colour (no accent)
		fg = t.id == p.active and "text" or "text_secondary", weight = t.id == p.active and "medium" or nil,
		mark and ui.icon{key = "state", name = mark, fg = ink} or false,
		-- a mod's card opened it (mod_open.odin): a small mark here, and in its description; the
		-- browser's toolbar says "Opened by mod <name>" itself (browser_nav.odin, host-drawn)
		origin and ui.icon{key = "origin", name = "file_package", fg = "question"} or false,
		on_press = p.reveal and t.kind ~= "changes" and ui.intent("open", {tab = t.id}) or deck.act("focus_tab", {tab_id = t.id}),
		on_context = ui.intent("tab_menu", {tab = t.id}),
		on_drag = ui.intent("source", {kind = "tab", id = t.id, pane = t.pane, index = index, pinned = t.pinned or t.id == p.main_tab}),
		on_drop = ui.intent("insert_tab", {accept_drag = true, pane = t.pane, index = index}),
		tip and ui.tooltip{key = "tip", tip} or false,
		t.peer_muted and ui.badge{key = "peer_muted", "Muted", tone = "muted"} or false,
		not compact and (t.kind == "pi" or t.pinned and t.kind == "claude") and ui.badge{key = "primary", "Primary", tone = "muted"} or false}
end

-- A tab's menu's commands (tab_do: the menu closes, then this goes).
local DIRECTIONS = {left = "left", right = "right", up = "above", down = "below"}
local RESTARTABLE = {pi = true, claude = true, codex = true, agy = true} -- restart_session's agent kinds
local TAB_OPS = {
	restart = function(a) return deck.act("restart_session", {session = a.session, tab_id = a.tab}) end,
	split_right = function(a) return deck.act("split_pane", {direction = "right", pane = a.pane, tab_id = a.move and a.tab or nil}) end,
	split_down = function(a) return deck.act("split_pane", {direction = "down", pane = a.pane, tab_id = a.move and a.tab or nil}) end,
	move = function(a) return deck.act("move_tab", {tab_id = a.tab, pane = a.pane}) end,
	keep = function(a) return deck.act("keep_tab", {tab_id = a.tab}) end,
	peer_mute = function(a) return deck.act("peer_set_mute", {tab_id = a.tab, muted = a.muted}) end,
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
		ui.kit.menu_item{key = "split_right", label = "Split right", disabled = p.ide and others == 0, desc = p.ide and others == 0 and "Open another tab" or nil, on_press = ui.intent("tab_do", {op = "split_right", tab = t.id, pane = p.ide and t.pane or nil, move = others > 0})},
		ui.kit.menu_item{key = "split_down", label = "Split down", disabled = p.ide and others == 0, desc = p.ide and others == 0 and "Open another tab" or nil, on_press = ui.intent("tab_do", {op = "split_down", tab = t.id, pane = p.ide and t.pane or nil, move = others > 0})},
		ui.separator{key = "before_move"},
		ui.kit.menu_item{key = "move", label = "Move to next pane", disabled = next_pane == 0, desc = next_pane == 0 and "Split first" or nil,
			on_press = next_pane ~= 0 and ui.intent("tab_do", {op = "move", tab = t.id, pane = next_pane}) or nil},
	}
	for _, dir in ipairs({"left", "right", "up", "down"}) do
		if pane[dir] then items[#items + 1] = ui.kit.menu_item{key = "move_" .. dir, label = "Move tab to the pane " .. DIRECTIONS[dir],
			on_press = ui.intent("tab_do", {op = "move", tab = t.id, pane = pane[dir]})} end
	end
	if t.preview then items[#items + 1] = ui.kit.menu_item{key = "keep", label = "Keep open", on_press = ui.intent("tab_do", {op = "keep", tab = t.id})} end
	if t.peer_supported then
		items[#items + 1] = ui.kit.menu_item{key = "peer_mute",
			label = t.peer_muted and "Unmute peer messages" or "Mute peer messages",
			disabled = p.web, desc = p.web and "Manage on Mac" or nil,
			on_press = not p.web and ui.intent("tab_do", {op = "peer_mute", tab = t.id, muted = not t.peer_muted}) or nil}
	end
	local restart = RESTARTABLE[t.kind]
	if restart or can_close_tab(t, p) or t.id == p.main_tab and not t.pinned and not p.session_home then
		items[#items + 1] = ui.separator{key = "before_close"}
	end
	if restart then
		items[#items + 1] = ui.kit.menu_item{key = "restart", label = "Restart session", icon = "refresh",
			on_press = ui.intent("tab_do", {op = "restart", session = p.session, tab = t.id})}
	end
	if can_close_tab(t, p) then
		items[#items + 1] = ui.kit.menu_item{key = "close", label = "Close tab", icon = "close", on_press = ui.intent("tab_do", {op = "close", tab = t.id})}
	elseif t.id == p.main_tab and not t.pinned and not p.session_home then
		items[#items + 1] = ui.kit.menu_item{key = "close_session", label = "Close session", intent = "danger", on_press = ui.intent("tab_do", {op = "close_session", session = p.session})}
	end
	return ui.kit.menu{key = "tab_menu", on_toggle = ui.intent("dismiss"), w = 292, label = t.title ~= "" and t.title or kind_label(t), table.unpack(items)}
end

local function strip(p, st, ctx)
	local pane = tonumber(ctx.placement:match("^strip:(%d+)$"))
	local compact = ctx.profile == "compact"
	p.ide = pane ~= nil
	local tree = p.ide and (p.tree.ide or {}) or p.tree
	p.active, p.focused_pane = tree.active or p.active, tree.focused or 0
	p.leaves = {table.unpack(tree.panes or {})}
	table.sort(p.leaves, function(a, b) return (a.slot or 0) < (b.slot or 0) end)
	for _, x in ipairs(p.leaves) do if x.id == pane then p.active = x.active end end
	p.tabs = {}
	if p.ide then
		p.reveal = p.live and not p.web
		for _, d in ipairs(p.docs) do
			local item = p.items[d.tab] or {id = d.tab, kind = d.kind}
			if item.set ~= "session" and (pane == 0 or item.pane == pane) then
				-- The decoded view is shared with the palette and other components.
				local t = {}
				for k, v in pairs(item) do t[k] = v end
				if (t.title or "") == "" then t.title = d.title or d.name or "" end
				t.dirty, t.preview = d.dirty or t.dirty, d.preview or t.preview
				p.tabs[#p.tabs + 1] = t
			end
		end
	else
		p.tabs = p.session_tabs
	end
	local tabs, number, counts = {}, 0, {}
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
		-- The circular arrow from before the Lua UI: restart this agent tab's process fresh on the
		-- same conversation (restart_session asks first while the agent is busy). The user's in a
		-- browser too; the phone's strip has no room for it, like Close (its tab menu restarts).
		if not compact and RESTARTABLE[t.kind] then
			tabs[#tabs + 1] = k.icon_button{key = "restart:" .. t.id, icon = "refresh", dense = true, fg = "text_secondary", focus_order = -1,
				label = "Restart session: " .. ((t.title or "") ~= "" and t.title or kind_label(t)),
				on_press = deck.act("restart_session", {session = p.session, tab_id = t.id})}
		end
		if not compact and t.kind == "pi" then
			tabs[#tabs + 1] = ui.separator{key = "after:" .. t.id}
		elseif not compact and can_close_tab(t, p) then
			tabs[#tabs + 1] = k.icon_button{key = "close:" .. t.id, icon = "close", dense = true, fg = "text_secondary", label = "Close tab: " .. ((t.title or "") ~= "" and t.title or kind_label(t)), on_press = deck.act("close_tab", {tab_id = t.id})}
		end
	end
	local row = ui.tabs{key = "tabs", table.unpack(tabs)}
	return ui.column{key = "bar", grow = not compact and 1 or nil, min_h = compact and 44 or 38,
		compact and row or ui.scroll{key = "tab_scroll", h = 38, axis = "x", row}, tab_menu(p, st)}
end

return ui.component{
	id = "deckhand.tab_strip",
	state = {schema = 1, defaults = {menu_tab = 0}},
	select = function(v)
		local status, tv = v.desk or v.status or {}, v.tabs or {}
		local cur = status.current_session or 0
		local tree, items, session_tabs, docs = {}, {}, {}, {}
		for _, s in ipairs((v.panes or {}).sessions or {}) do if s.session == cur then tree = s end end
		for _, t in ipairs(tv.items or {}) do
			if t.session == cur then
				items[t.id] = t
				if t.set == "session" or not t.set and t.kind ~= "editor" and t.kind ~= "markdown" and t.kind ~= "changes" then session_tabs[#session_tabs + 1] = t end
			end
		end
		for _, d in ipairs((v.docs or {}).items or {}) do if d.session == cur then docs[#docs + 1] = d end end
		return {session = cur, tree = tree, active = status.active_tab, main_tab = tv.main_tab, session_home = tv.home,
			tips = (v.window or {}).status_tips or {}, web = not v.client.caps.local_window, live = (v.files or {}).visible ~= nil,
			items = items, session_tabs = session_tabs, docs = docs}
	end,
	render = strip,
	intents = {
		open = function(_, a)
			deck.actions.dispatch(deck.act("focus_tab", {tab_id = a.tab}))
			deck.actions.dispatch{kind = "native", action = "files_reveal_active", args = {}}
		end,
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
		tab_menu = function(st, a) st.menu_tab = (st.menu_tab == a.tab) and 0 or (a.tab or 0) end,
		tab_do = function(st, a)
			st.menu_tab = 0
			local op = TAB_OPS[a.op]
			if op then deck.actions.dispatch(op(a)) end
		end,
		dismiss = function(st) st.menu_tab = 0 end,
	},
}
