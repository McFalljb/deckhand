-- Git Fetch All Projects (display + read_state + exec)
-- Registers palette action "Git fetch all projects". On invocation, runs
-- `git fetch --all --prune` in every local repository project through deck.exec (at most 4 at
-- once; Deckhand queues the rest) and fills a panel as each one ends.

local MAX_PROJECTS = 32
local FETCH_TIMEOUT_S = 300
local PANEL_ID = "git_fetch_all"

local rows = {} -- list of { name = string, status = string }
local running = 0

local function first_line(s)
	s = tostring(s or "")
	local line = s:match("[^\r\n]*[^\r\n%s][^\r\n]*") or ""
	if #line > 120 then line = line:sub(1, 117) .. "..." end
	return line
end

local function publish()
	local out = {}
	for i, r in ipairs(rows) do
		if i > 64 then break end
		out[#out + 1] = { r.name, r.status }
	end
	local title = running > 0 and ("Git fetch: " .. running .. " running") or "Git fetch: done"
	pcall(deck.panel.set, {
		session_id = 0,
		panel_id = PANEL_ID,
		kind = "table",
		title = title,
		columns = { "Project", "Result" },
		rows = out,
	})
end

-- The result of one fetch, from its mod.exec.done event.
local function outcome(ev)
	if ev.cancelled then return "cancelled" end
	if ev.timed_out then return "timed out" end
	if ev.error and ev.error ~= "" then return "not run: " .. first_line(ev.error) end
	if ev.code == 0 then return "fetched" end
	local why = first_line(ev.stderr)
	if why == "" then why = "exit " .. tostring(ev.code) end
	return "failed: " .. why
end

deck.action({
	id = "git_fetch_all",
	title = "Git fetch all projects",
	subtitle = "git fetch in every project's repository; results in a panel",
	handler = function()
		if running > 0 then
			deck.log("git-fetch-all: still fetching (" .. running .. " left)")
			return
		end
		local st = deck.call("get_state")
		local projects = (st and st.data and st.data.projects) or {}
		rows = {}
		for _, p in ipairs(projects) do
			if #rows >= MAX_PROJECTS then break end
			local dir = p.cwd
			if p.repo and not p.missing and not p.machine and type(dir) == "string" and dir:sub(1, 1) == "/" then
				local name = (p.name ~= nil and p.name ~= "") and p.name or (p.label ~= nil and p.label ~= "" and p.label or dir)
				local row = { name = name, status = "fetching..." }
				rows[#rows + 1] = row
				local ok, err = pcall(deck.exec, {
					argv = { "git", "-C", dir, "fetch", "--all", "--prune" },
					timeout_s = FETCH_TIMEOUT_S,
				}, function(ev)
					running = running - 1
					row.status = outcome(ev)
					publish()
				end)
				if ok then
					running = running + 1
				else
					row.status = "not run: " .. first_line(err)
				end
			end
		end
		if #rows == 0 then
			rows[1] = { name = "(no repositories)", status = "Add a project with a git repository first." }
		end
		publish()
	end,
})
