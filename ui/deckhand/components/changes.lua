-- Drafts and confirmations belong to the selected checkout; a path can have two statuses.
local function file_row(tab, f, staged, confirming)
	local args = {tab_id = tab, path = f.path, status = f.status}
	local key = tab .. ":" .. f.status .. ":" .. f.path
	local delta = f.binary and "Binary" or ((f.additions or -1) >= 0 and (f.deletions or -1) >= 0 and ("+" .. f.additions .. " / −" .. f.deletions) or "")
	return ui.column{key = key, gap = 4,
		ui.row{key = "file", align = "center", gap = 6, wrap = true,
			ui.badge{key = "status", f.status == "untracked" and "?" or f.status, tone = f.status == "D" and "error" or "accent"},
			ui.text{key = "path", f.path, grow = 1, wrap = true},
			ui.text{key = "delta", delta, tone = "secondary"},
			staged and ui.button{key = "unstage", label = "Unstage", h = 26, on_press = deck.act("changes_unstage", args)}
				or ui.button{key = "stage", label = "Stage", h = 26, fg = "hi", on_press = deck.act("changes_stage", args)},
			ui.button{key = "discard", label = "Discard…", h = 26, tone = "error", on_press = ui.intent("discard", {key = key})},
		},
		confirming == key and ui.row{key = "confirm", wrap = true, gap = 6, bg = "pop", pad = 6, align = "center",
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
	state = {schema = 1, defaults = {staged = false, confirming = "", messages = {}}},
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
		local rows, staged, unstaged = {}, 0, 0
		for _, f in ipairs(c.files or {}) do
			if tab ~= 0 and f.scope ~= "committed" then
				if f.staged then staged = staged + 1 end
				if f.unstaged then unstaged = unstaged + 1 end
				if (st.staged and f.staged) or (not st.staged and f.unstaged) then
					rows[#rows + 1] = file_row(tab, f, st.staged, st.confirming)
				end
			end
		end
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
					ui.tab{key = "unstaged", label = "Unstaged · " .. unstaged, active = not st.staged, on_press = ui.intent("filter", {staged = false})},
					ui.tab{key = "staged", label = "Staged · " .. staged, active = st.staged, on_press = ui.intent("filter", {staged = true})}},
			},
			(#repos > 1 or tab == 0) and #repos > 0 and ui.scroll{key = "repos", axis = "x", gap = 4, h = 28, table.unpack(repos)} or false,
			tab == 0 and p.session ~= 0 and ui.button{key = "open", label = "Open checkout changes", on_press = deck.act("changes_open", {session = p.session, path = p.root})} or false,
			(c.error or "") ~= "" and ui.text{key = "error", c.error, wrap = true, tone = "error"} or false,
			c.loading and ui.text{key = "loading", "Checking changes…", tone = "muted"} or false,
			#rows > 0 and ui.scroll{key = "files", gap = 5, max_h = compact and 140 or 186, table.unpack(rows)}
				or ui.text{key = "empty", tab == 0 and "Select a checkout" or "No files in this group", tone = "muted"},
			replied and not p.reply.ok and ui.text{key = "commit_error", p.reply.error, wrap = true, tone = "error"} or false,
			tab ~= 0 and ui.row{key = "commit_bar", gap = 6,
				ui.field{key = "message", value = message, grow = 1, bg = "bg_field", placeholder = "Commit message", on_change = ui.intent("message", {tab = tab})},
				ui.button{key = "commit", label = "Commit", bg = "hi", fg = "text_on_accent", disabled = not ready,
					on_press = ready and ui.intent("commit", {tab = tab, message = message, seq = p.seq, web = p.web}) or nil},
			} or false,
		}
	end,
	intents = {
		filter = function(st, a) st.staged, st.confirming = a.staged, "" end,
		message = function(st, a)
			if st.commit_tab == a.tab then st.commit_tab = nil end
			st.messages[tostring(a.tab)] = a.value or ""
		end,
		commit = function(st, a)
			-- Render is read-only. Retire the previous successful draft before
			-- tracking a submission for a different checkout.
			if st.commit_tab and reply.seq > st.seq and reply.ok then st.messages[tostring(st.commit_tab)] = nil end
			if a.web then st.messages[tostring(a.tab)] = nil
			else st.commit_tab, st.seq = a.tab, a.seq end
			deck.actions.dispatch(deck.act("changes_commit", {tab_id = a.tab, message = a.message}))
		end,
		discard = function(st, a) st.confirming = a.key or "" end,
		confirm = function(st, a)
			st.confirming = ""
			deck.actions.dispatch(deck.act("changes_discard", a))
		end,
	},
}
