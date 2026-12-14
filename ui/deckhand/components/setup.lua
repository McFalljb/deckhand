-- deckhand.setup: Set up Deckhand (the first run, and Deckhand › Set up Deckhand…; focus "setup",
-- placed by ui/deckhand/root.lua as a dialog). The agents found on this Mac (installed or not:
-- looked for, never run), and the main folder (sessions/, jobs/, memory/, atlas/ and chats/ live
-- there): the one set, else the one found in pi's AGENTS.md or Claude Code's CLAUDE.md, else
-- typed. Finish (or Enter in the field) sets it and closes (setup_done: the window's own,
-- set_home_dir with the sheet's close: it opens by itself no more); Skip and Esc close it too
-- (setup_sheet{open = false}). Reads deck.view.window.setup (the window's, while it is open: a
-- browser never sets up this Mac) and .client.

local function N(ctor, props, ...)
	for i = 1, select("#", ...) do
		local c = select(i, ...)
		if c then props[#props + 1] = c end
	end
	return ctor(props)
end

local function folder(p, st)
	if st.typed then return st.path end
	if p.home ~= "" then return p.home end
	return p.suggested
end

local function view(p, st)
	local rows = {}
	for _, h in ipairs(p.harnesses) do
		rows[#rows + 1] = ui.row{key = "harness:" .. h.id, gap = 6, align = "center",
			ui.text{key = "name", h.name, weight = "medium"},
			ui.badge{key = "state", h.installed and "Installed" or "Not installed", tone = h.installed and "done" or "muted"},
		}
	end
	if #rows == 0 then rows[1] = ui.text{key = "none", "Looking for your agents…", tone = "muted"} end
	local path = folder(p, st)
	return N(ui.column, {key = "setup", gap = 8, pad = 8, role = "region", label = "Set up Deckhand"},
		ui.text{key = "intro", "Deckhand runs pi, Claude Code, Codex, Antigravity and Copilot in tabs beside your shells.", wrap = true},
		ui.text{key = "agents_title", "Agents on this Mac", weight = "semibold"},
		ui.column{key = "agents", gap = 2, role = "list", table.unpack(rows)},
		ui.text{key = "folder_title", "Main folder", weight = "semibold"},
		ui.text{key = "folder_hint", "sessions/, jobs/, memory/, atlas/ and chats/ live here (made if missing)", tone = "muted", wrap = true},
		ui.field{key = "folder", value = path, placeholder = "~/Notes", on_change = ui.intent("path"), on_submit = ui.intent("finish", {found = path})},
		(not st.typed and p.home == "" and p.why ~= "") and ui.text{key = "found", "Found: " .. p.why, tone = "secondary", wrap = true},
		p.web and ui.text{key = "web", "Set up Deckhand at the Mac it runs on", tone = "muted"},
		ui.row{key = "buttons", gap = 6,
			-- (its args stay the same while the user types: a click right after typing is never stale)
			ui.button{key = "finish", label = "Finish", disabled = p.web or path == "",
				on_press = ui.intent("finish", {found = p.home ~= "" and p.home or p.suggested})},
			ui.button{key = "skip", label = "Skip", on_press = deck.act("setup_sheet", {open = false})},
		})
end

return ui.component{
	id = "deckhand.setup",
	state = {schema = 1, defaults = {path = "", typed = false}},
	select = function(v)
		local s = (v.window or {}).setup or {}
		return {harnesses = s.harnesses or {}, home = s.home_dir or "", suggested = s.suggested or "", why = s.why or "",
			web = (v.client or {}).platform == "web"}
	end,
	render = function(p, st) return view(p, st) end,
	compact = function(p, st) return view(p, st) end,
	intents = {
		path = function(st, a) st.path, st.typed = a.value or "", true end,
		-- Enter in the field (its text) or Finish (the text the field last gave): the main folder set,
		-- the sheet closed
		finish = function(st, a)
			if a.value ~= nil then st.path, st.typed = a.value, true end
			local path = st.typed and st.path or (a.found or "")
			if path == "" then return end
			deck.actions.dispatch({action = "setup_done", args = {path = path}, kind = "native"})
		end,
	},
}
