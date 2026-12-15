-- Drafts and confirmations belong to the selected checkout; a path can have two statuses.
local function entry(tab, f)
	return {tab_id = tab, path = f.path, status = f.status, scope = f.scope or "uncommitted"}
end

local function select_file(tab, f, staged)
	if not f then return nil end
	local args = entry(tab, f)
	if f.staged and (staged or not f.unstaged) then args.staged = true end
	return ui.intent("select", args)
end

local function file_row(tab, f, staged, confirming, web)
	local args = {tab_id = tab, path = f.path, status = f.status}
	local committed = f.scope == "committed"
	local key = tab .. ":" .. f.status .. ":" .. f.path
	local delta = f.binary and "Binary" or ((f.additions or -1) >= 0 and (f.deletions or -1) >= 0 and ("+" .. f.additions .. " / −" .. f.deletions) or "")
	return ui.column{key = key, gap = 4,
		ui.row{key = "file", align = "center", gap = 6, wrap = true,
			ui.badge{key = "status", f.status == "untracked" and "?" or f.status, tone = f.status == "D" and "error" or "accent"},
			ui.button{key = "path", label = f.path, grow = 1, h = 26, clip = true, selected = not web and f.selected, bg = not web and f.selected and "sel" or nil,
				disabled = web, on_press = not web and select_file(tab, f, staged) or nil},
			ui.text{key = "delta", delta, tone = "secondary"},
			not committed and (staged and ui.button{key = "unstage", label = "Unstage", h = 26, on_press = deck.act("changes_unstage", args)}
				or ui.button{key = "stage", label = "Stage", h = 26, fg = "hi", on_press = deck.act("changes_stage", args),
					ui.tooltip{key = "tip", "Stage this file (git add)"}}) or false,
			not committed and ui.button{key = "discard", label = "Discard…", h = 26, tone = "error", on_press = ui.intent("discard", {key = key})} or false,
		},
		not committed and confirming == key and ui.row{key = "confirm", wrap = true, gap = 6, bg = "pop", pad = 6, align = "center",
			ui.text{key = "warning", "Discard all changes to " .. f.path .. "?", wrap = true, grow = 1},
			ui.button{key = "cancel", label = "Keep", on_press = ui.intent("discard", {})},
			ui.button{key = "confirm_discard", label = "Discard", tone = "error", on_press = ui.intent("confirm", args)},
		} or false,
	}
end

-- Keep a hook refusal visible when the next window reply is unrelated.
local reply = {seq = 0}
return ui.component{
	id = "deckhand.changes",
	state = {schema = 1, defaults = {group = "unstaged", confirming = "", messages = {}}},
	select = function(v)
		local f, s = v.files or {}, v.status or {}
		local result = (v.window or {}).last_result or {}
		if result.command == "changes_commit" and (result.seq or 0) > reply.seq then
			reply = {seq = result.seq, ok = result.ok, error = result.error}
		end
		return {changes = f.changes or {}, worktrees = f.worktrees or {}, session = s.current_session or 0,
			web = (v.client or {}).platform == "web", seq = result.seq or reply.seq, reply = reply, root = f.root}
	end,
	render = function(p, st, ctx)
		local c = p.changes
		local tab, repos, opened = c.selected or 0, {}, {}
		for _, r in ipairs(c.repos or {}) do
			opened[r.root] = true
			repos[#repos + 1] = ui.button{key = "repo:" .. r.tab_id, h = 26, label = r.root:match("[^/]+$") or r.root,
				desc = r.root, selected = r.tab_id == tab, on_press = deck.act("focus_tab", {tab_id = r.tab_id})}
		end
		for i, w in ipairs(p.worktrees) do
			if not opened[w.path] and p.session ~= 0 then
				repos[#repos + 1] = ui.button{key = "tree:" .. i, label = w.branch ~= "" and w.branch or w.path, h = 26,
					desc = w.path, on_press = deck.act("changes_open", {session = p.session, path = w.path})}
			end
		end
		local rows, staged, unstaged, committed = {}, 0, 0, 0
		local files, current, previous, following = c.files or {}
		for i, f in ipairs(files) do
			if f.selected then current, previous, following = f, files[i - 1], files[i + 1] end
			local saved = f.scope == "committed"
			if saved then committed = committed + 1
			else
				if f.staged then staged = staged + 1 end
				if f.unstaged then unstaged = unstaged + 1 end
			end
			if tab ~= 0 and (saved and st.group == "committed" or not saved and f[st.group]) then
				rows[#rows + 1] = file_row(tab, f, st.group == "staged", st.confirming, p.web)
			end
		end
		local can_open = current and not current.diff_loading and not current.credential and not current.binary and current.status ~= "D"
		local partial = not p.web and current and current.staged and current.unstaged
		local pending = st.commit_tab and p.reply.seq <= st.seq
		local replied = st.commit_tab == tab and not pending
		local message = st.messages[tostring(tab)] or ""
		if replied and p.reply.ok then message = "" end
		local ready = not pending and staged > 0 and message:find("%S") ~= nil and not c.loading and (c.error or "") == ""
		local compact = ctx.profile == "compact"
		return ui.column{key = "changes", pad = compact and 6 or {8, 14}, gap = 6, bg = "rail",
			ui.row{key = "head", gap = 8, align = "center", wrap = true,
				ui.text{key = "title", "Changes", weight = "semibold"},
				ui.text{key = "branch", c.branch or c.root or "", fg = "hi", grow = 1, clip = true},
				ui.tabs{key = "filters",
					ui.tab{key = "unstaged", label = "Unstaged · " .. unstaged, active = st.group == "unstaged",
						on_press = partial and select_file(tab, current, false) or ui.intent("filter", {group = "unstaged"})},
					ui.tab{key = "staged", label = "Staged · " .. staged, active = st.group == "staged",
						on_press = partial and select_file(tab, current, true) or ui.intent("filter", {group = "staged"})},
					ui.tab{key = "committed", label = "Committed · " .. committed, active = st.group == "committed", on_press = ui.intent("filter", {group = "committed"})}},
			},
			(#repos > 1 or tab == 0) and #repos > 0 and ui.scroll{key = "repos", axis = "x", gap = 4, h = 28, table.unpack(repos)} or false,
			tab == 0 and p.session ~= 0 and ui.button{key = "open", label = "Open checkout changes", on_press = deck.act("changes_open", {session = p.session, path = p.root})} or false,
			p.web and #rows > 0 and ui.text{key = "here", "Use file jumps in the unified diff. Open a hunk at your Mac.", wrap = true, tone = "muted"} or false,
			(c.error or "") ~= "" and ui.text{key = "error", c.error, wrap = true, tone = "error"} or false,
			c.loading and ui.text{key = "loading", "Checking changes…", tone = "muted"} or false,
			#rows > 0 and ui.scroll{key = "files", gap = 5, max_h = compact and 140 or 186, table.unpack(rows)}
				or ui.text{key = "empty", tab == 0 and "Select a checkout" or "No files in this group", tone = "muted"},
			not p.web and current and ui.row{key = "navigation", gap = 6, align = "center",
				ui.button{key = "previous", shortcut = "k", label = "↑", desc = "Previous", h = 26, disabled = not previous, on_press = select_file(tab, previous)},
				ui.button{key = "next", shortcut = "j", label = "↓", desc = "Next", h = 26, disabled = not following, on_press = select_file(tab, following)},
				ui.text{key = "path", current.path, grow = 1, clip = true},
				ui.badge{key = "scope", current.scope == "committed" and "Committed" or current.showing_staged and "Staged" or "Unstaged", tone = "muted"},
				ui.button{key = "open", label = "Open", h = 26, disabled = not can_open,
					on_press = can_open and {kind = "native", action = "changes_open_hunk", args = entry(tab, current)} or nil},
			} or false,
			replied and not p.reply.ok and ui.text{key = "commit_error", p.reply.error, wrap = true, tone = "error"} or false,
			tab ~= 0 and ui.row{key = "commit_bar", gap = 6,
				ui.field{key = "message", value = message, grow = 1, bg = "bg_field", placeholder = "Commit message", on_change = ui.intent("message", {tab = tab})},
				ui.button{key = "commit", label = "Commit", bg = "hi", fg = "text_on_accent", disabled = not ready,
					on_press = ready and ui.intent("commit", {tab = tab, message = message, seq = p.seq, web_result = p.web and "changes_commit" or nil}) or nil},
			} or false,
		}
	end,
	intents = {
		filter = function(st, a) st.group, st.confirming = a.group, "" end,
		select = function(st, a)
			st.group = a.scope == "committed" and "committed" or a.staged and "staged" or "unstaged"
			st.confirming = ""
			deck.actions.dispatch({kind = "native", action = "changes_select", args = a})
		end,
		message = function(st, a)
			if st.commit_tab == a.tab then st.commit_tab = nil end
			st.messages[tostring(a.tab)] = a.value or ""
		end,
		commit = function(st, a)
			-- Render is read-only. Retire the previous successful draft before
			-- tracking a submission for a different checkout.
			if st.commit_tab and reply.seq > st.seq and reply.ok then st.messages[tostring(st.commit_tab)] = nil end
			st.commit_tab, st.seq = a.tab, a.seq
			deck.actions.dispatch(deck.act("changes_commit", {tab_id = a.tab, message = a.message}))
		end,
		discard = function(st, a) st.confirming = a.key or "" end,
		confirm = function(st, a)
			st.confirming = ""
			deck.actions.dispatch(deck.act("changes_discard", a))
		end,
	},
}
