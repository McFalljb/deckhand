-- New Session in Worktree (display + read_state + focus + run_process)
-- Registers palette action "New session in worktree". On invocation, lists git worktrees
-- for the selected project, opens deck.ui.pick, and launches a session in the chosen worktree.

local MAX_PICK_ITEMS = 64
local MAX_LABEL_BYTES = 200

local function truncate_utf8(s, max_bytes)
	if #s <= max_bytes then return s end
	local n = max_bytes
	-- Back up past any UTF-8 continuation bytes (10xxxxxx) and incomplete lead byte
	while n > 0 do
		local b = string.byte(s, n)
		if b < 0x80 then
			return string.sub(s, 1, n)
		elseif b >= 0xC0 then
			-- Lead byte at n; only keep if its full sequence fits in max_bytes
			local seq_len = (b >= 0xF0 and 4) or (b >= 0xE0 and 3) or 2
			if n + seq_len - 1 <= max_bytes then
				return string.sub(s, 1, n + seq_len - 1)
			end
			return string.sub(s, 1, n - 1)
		end
		n = n - 1
	end
	return ""
end

deck.action({
	id = "new_worktree_session",
	title = "New session in worktree",
	subtitle = "Pick a git worktree and start a session there",
	handler = function()
		local st, err = deck.call("get_state")
		if not st or not st.ok or not st.data then
			deck.log("worktree-session: get_state failed: " .. tostring(err))
			return
		end
		local project_id = st.data.selected_project or 0
		if project_id == 0 then
			deck.bar.set({
				session_id = 0,
				bar_id = "wt_status",
				text = "Select a project first to open a worktree session.",
				tone = "waiting",
			})
			return
		end

		local proj_path = ""
		if st.data.projects then
			for _, p in ipairs(st.data.projects) do
				if p.id == project_id then
					proj_path = p.cwd or ""
					break
				end
			end
		end

		local wt_res = deck.call("list_worktrees", { path = proj_path })
		if wt_res and wt_res.ok and wt_res.data and wt_res.data.loading == true then
			deck.bar.set({
				session_id = 0,
				bar_id = "wt_status",
				text = "Loading worktrees — try again in a moment",
				tone = "normal",
			})
			return
		end
		if not wt_res or not wt_res.ok or not wt_res.data or not wt_res.data.worktrees then
			deck.bar.set({
				session_id = 0,
				bar_id = "wt_status",
				text = "No git worktrees available for this project.",
				tone = "waiting",
			})
			return
		end

		local items = {}
		local path_by_label = {}
		for _, wt in ipairs(wt_res.data.worktrees) do
			if #items >= MAX_PICK_ITEMS then break end
			if wt.path and not wt.missing then
				local raw_label = wt.branch and (wt.branch .. " — " .. wt.path) or wt.path
				local label = truncate_utf8(raw_label, MAX_LABEL_BYTES)
				if label ~= "" and not path_by_label[label] then
					items[#items + 1] = label
					path_by_label[label] = wt.path
				end
			end
		end
		if #items == 0 then
			deck.bar.set({
				session_id = 0,
				bar_id = "wt_status",
				text = "No active worktrees found.",
				tone = "normal",
			})
			return
		end

		local chosen, reason = deck.ui.pick("Pick a worktree for a new session", items)
		if not chosen then
			deck.log("worktree-session: picker closed: " .. tostring(reason))
			return
		end

		local chosen_path = path_by_label[chosen] or chosen
		local opened = deck.call("worktree_session", {
			project_id = project_id,
			path = chosen_path,
		})
		if opened and opened.ok and opened.created_id and opened.created_id ~= 0 then
			deck.call("focus_session", { session = opened.created_id })
			deck.bar.remove("wt_status", 0)
		end
	end,
})
