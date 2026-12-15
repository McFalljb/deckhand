-- Drafts and confirmations belong to the selected checkout; a path can have two statuses.
local k = ui.kit
local function entry(tab, f)
	return {tab_id = tab, path = f.path, status = f.status, scope = f.scope or "uncommitted"}
end

local function select_file(tab, f, staged)
	if not f then return nil end
	local args = entry(tab, f)
	if f.staged and (staged or not f.unstaged) then args.staged = true end
	return ui.intent("select", args)
end

local function file_row(tab, f, staged, confirming)
	local args = {tab_id = tab, path = f.path, status = f.status}
	local committed = f.scope == "committed"
	local key = tab .. ":" .. f.status .. ":" .. f.path
	local delta = f.binary and "Binary" or ((f.additions or -1) >= 0 and (f.deletions or -1) >= 0 and ("+" .. f.additions .. " / −" .. f.deletions) or "")
	return ui.column{key = key, gap = 4,
		k.toolbar{key = "file", label = f.path,
			ui.badge{key = "status", f.status == "untracked" and "?" or f.status, tone = f.status == "D" and "error" or "accent"},
			k.button{key = "path", label = f.path, intent = "quiet", justify = "start", dense = true, grow = 1, min_w = 96, hide_label = true,
				selected = f.selected, on_press = select_file(tab, f, staged), ui.text{key = "filename", f.path, w = "grow", elide = "middle"}},
			delta ~= "" and ui.text{key = "delta", delta, tone = "secondary"} or false,
			not committed and (staged and k.button{key = "unstage", label = "Unstage", dense = true, intent = "quiet", on_press = deck.act("changes_unstage", args)}
				or k.button{key = "stage", label = "Stage", dense = true, intent = "quiet", fg = "accent", on_press = deck.act("changes_stage", args),
					ui.tooltip{key = "tip", "Stage this file (git add)"}}) or false,
			not committed and k.button{key = "discard", label = "Discard…", dense = true, intent = "danger", on_press = ui.intent("discard", {key = key})} or false,
		},
		not committed and confirming == key and k.toolbar{key = "confirm", label = "Discard changes", bg = "bg_elevated", pad = 8,
			ui.text{key = "warning", "Discard all changes to " .. f.path .. "?", wrap = true, grow = 1},
			k.button{key = "cancel", label = "Keep", on_press = ui.intent("discard", {})},
			k.button{key = "confirm_discard", label = "Discard", intent = "danger", on_press = ui.intent("confirm", args)},
		} or false,
	}
end

-- Keep a hook refusal visible when the next window reply is unrelated.
local reply = {seq = 0}
return ui.component{
	id = "deckhand.changes",
	state = {schema = 1, defaults = {group = "unstaged", confirming = "", messages = {}}},
	select = function(v)
		local f, s, client = v.files or {}, v.status or {}, v.client or {}
		local result = (v.window or {}).last_result or {}
		if result.command == "changes_commit" and (result.seq or 0) > reply.seq then
			reply = {seq = result.seq, ok = result.ok, error = result.error}
		end
		return {changes = f.changes or {}, worktrees = f.worktrees or {}, session = s.current_session or 0,
			-- Only the web projection supplies a diff and receives web_result replies.
			web = client.platform == "web", host = (v.workspaces or {}).host or "Deckhand host", small = client.width_class ~= "wide",
			seq = result.seq or reply.seq, reply = reply, root = f.root}
	end,
	render = function(p, st, ctx)
		local c = p.changes
		local tab, repos, opened = c.selected or 0, {}, {}
		for _, r in ipairs(c.repos or {}) do
			opened[r.root] = true
			repos[#repos + 1] = ui.button{key = "repo:" .. r.tab_id, min_h = 28, label = r.root:match("[^/]+$") or r.root,
				desc = r.root, selected = r.tab_id == tab, on_press = deck.act("focus_tab", {tab_id = r.tab_id})}
		end
		for i, w in ipairs(p.worktrees) do
			if not opened[w.path] and p.session ~= 0 then
				repos[#repos + 1] = ui.button{key = "tree:" .. i, label = w.branch ~= "" and w.branch or w.path, min_h = 28,
					desc = not p.web and w.path or nil, on_press = deck.act("changes_open", {session = p.session, path = w.path})}
			end
		end
		local rows, staged, unstaged, committed = {}, 0, 0, 0
		local files, current, previous, following = c.files or {}
		local selected_visible = false
		for i, f in ipairs(files) do
			if f.selected then current, previous, following = f, files[i - 1], files[i + 1] end
			local saved = f.scope == "committed"
			if saved then committed = committed + 1
			else
				if f.staged then staged = staged + 1 end
				if f.unstaged then unstaged = unstaged + 1 end
			end
			if tab ~= 0 and (saved and st.group == "committed" or not saved and f[st.group]) then
				if f.selected then selected_visible = true end
				rows[#rows + 1] = file_row(tab, f, st.group == "staged", st.confirming)
			end
		end
		local can_open = current and not c.open_at_mac and not current.diff_loading and not current.credential and not current.binary and current.status ~= "D"
		local partial = current and current.staged and current.unstaged
		local pending = st.commit_tab and p.reply.seq <= st.seq
		local replied = st.commit_tab == tab and not pending
		local message = st.messages[tostring(tab)] or ""
		if replied and p.reply.ok then message = "" end
		local ready = not pending and staged > 0 and message:find("%S") ~= nil and not c.loading and (c.error or "") == ""
		local compact = ctx.profile == "compact"
		return ui.column{key = "changes", pad = {4, 12}, gap = 4, bg = "bg_sidebar",
			k.toolbar{key = "head", label = "Changed files",
				ui.row{key = "checkout", w = "100%", gap = 8, align = "center",
					ui.text{key = "branch", c.branch or c.root or "", tone = "secondary", w = "grow", elide = "middle"},
					c.loading and not (current and current.diff_loading and p.web) and ui.text{key = "loading", #files > 0 and "Refreshing changes…" or "Checking changes…", role = "status", live = "polite", tone = "secondary"} or false},
				ui.tabs{key = "filters", label = "Change group",
					ui.tab{key = "unstaged", label = "Unstaged · " .. unstaged, active = st.group == "unstaged",
						on_press = partial and select_file(tab, current, false) or ui.intent("filter", {group = "unstaged"})},
					ui.tab{key = "staged", label = "Staged · " .. staged, active = st.group == "staged",
						on_press = partial and select_file(tab, current, true) or ui.intent("filter", {group = "staged"})},
					ui.tab{key = "committed", label = "Committed · " .. committed, active = st.group == "committed", on_press = ui.intent("filter", {group = "committed"})}},
			},
			(#repos > 1 or tab == 0) and #repos > 0 and ui.scroll{key = "repos", axis = "x", gap = 4, min_h = compact and 44 or 28, table.unpack(repos)} or false,
			tab == 0 and p.session ~= 0 and ui.button{key = "open", label = "Open checkout changes", on_press = deck.act("changes_open", {session = p.session, path = p.root})} or false,
			(c.error or "") ~= "" and k.feedback{key = "error", kind = "error", label = "Couldn’t check changes", detail = c.error} or false,
			#rows > 0 and ui.scroll{key = "files", gap = 4, max_h = compact and 144 or 184, table.unpack(rows)}
				or not c.loading and (c.error or "") == "" and k.feedback{key = "empty", kind = "empty", label = tab == 0 and "Select a checkout" or "No files in this group"} or false,
			current and k.toolbar{key = "navigation", label = "Selected change",
				k.button{key = "previous", shortcut = "k", label = "Previous", desc = not p.small and "K" or nil, dense = true, intent = "quiet", disabled = not previous, on_press = select_file(tab, previous)},
				k.button{key = "next", shortcut = "j", label = "Next", desc = not p.small and "J" or nil, dense = true, intent = "quiet", disabled = not following, on_press = select_file(tab, following)},
				selected_visible and ui.spacer{key = "space", grow = 1} or ui.text{key = "path", current.path, w = "grow", min_w = 80, elide = "middle"},
				ui.badge{key = "scope", current.scope == "committed" and "Committed" or current.showing_staged and "Staged" or "Unstaged", tone = "muted"},
				k.button{key = "open", label = "Open", dense = true, intent = "quiet", disabled = not can_open,
					on_press = can_open and {kind = "native", action = "changes_open_hunk", args = entry(tab, current)} or nil},
			} or false,
			current and c.open_at_mac and ui.text{key = "open_at_mac", "Open at your Mac · " .. p.host .. " — this file isn’t shared.", tone = "muted", wrap = true} or false,
			replied and not p.reply.ok and ui.text{key = "commit_error", p.reply.error, wrap = true, tone = "error"} or false,
			tab ~= 0 and (staged > 0 or message ~= "" or st.drafting or #files == 0 or replied) and k.toolbar{key = "commit_bar", label = "Commit staged files",
				ui.field{key = "message", label = "Commit message", value = message, grow = 1, min_h = 32, min_w = 120, border = "line_strong", radius = "radius.md", bg = "bg_field", placeholder = "Commit message", on_change = ui.intent("message", {tab = tab})},
				k.button{key = "commit", label = pending and "Committing…" or "Commit", intent = "primary", disabled = not ready,
					on_press = ready and ui.intent("commit", {tab = tab, message = message, seq = p.seq, web_result = p.web and "changes_commit" or nil}) or nil},
			} or tab ~= 0 and k.button{key = "draft", label = "Draft commit message…", intent = "quiet", dense = true, on_press = ui.intent("draft")} or false,
		}
	end,
	intents = {
		draft = function(st) st.drafting = true end,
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
