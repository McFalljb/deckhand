-- The Chats folder is a real project id for launch/resume, but never for select_project.
local function view(p, st, compact)
	if st.create then return ui.column{key = "overlay", ui.use("deckhand.picker", {key = "new_chat"})} end
	local rows, query, first = {}, st.query:lower(), nil
	local function run(act) return ui.intent("run", {act = act}) end
	local function add(x, open)
		local title = (x.title or "") ~= "" and x.title or "Untitled chat"
		local harness = x.harness or x.agent or "pi"
		harness = ({claude = "Claude", codex = "Codex", agy = "Antigravity", copilot = "Copilot"})[harness] or harness
		local text = (title .. " " .. harness):lower()
		for word in query:gmatch("%S+") do if not text:find(word, 1, true) then return end end
		local act = open and deck.act("focus_session", {session = x.id}) or
			deck.act("open_session", {project_id = x.project_id, pi_session_id = x.resume_id or x.id})
		if not x.gone then first = first or act end
		local status = open and ((x.waiting or x.question) and "Needs you" or x.working and "Working" or "Ready") or "Previous conversation"
		rows[#rows + 1] = ui.button{key = (open and "open:" or "resume:") .. x.id, h = 56, w = "grow", icon = "clock",
			disabled = x.gone, on_press = not x.gone and run(act) or nil, fg = open and "green" or "muted",
			ui.column{key = "copy", gap = 3, w = "grow",
				ui.text{key = "name", title, fg = "fg", clip = true},
				ui.text{key = "info", harness .. " · " .. status, tone = "muted", clip = true}},
			ui.text{key = "action", open and "Open" or x.gone and "Missing" or "Resume", fg = open and "hi" or "muted"}}
	end
	for _, x in ipairs(p.open) do if p.id and not x.home and x.project == p.id then add(x, true) end end
	for _, x in ipairs(p.history) do if p.id and x.project_id == p.id then add(x, false) end end
	return ui.dialog{key = "chats", w = compact and "grow" or 530, gap = 1, pad = 1, modal = true, on_toggle = ui.intent("run"),
		ui.row{key = "head", gap = 8, pad = {0, 16}, h = 48,
			ui.text{key = "title", "Chats", weight = "semibold", w = "grow", role = "heading"},
			ui.button{key = "jobs", label = "Jobs", fg = "hi", on_press = run(deck.act("set_left_tab", {tab = "jobs", keep_layout = true}))},
			ui.button{key = "close", icon = "close", tone = "muted", on_press = ui.intent("run")}},
		ui.separator{key = "line"},
		ui.column{key = "body", pad = compact and 12 or 22, gap = 14,
			ui.text{key = "subtitle", "Real sessions outside a project. New chats use the Chats folder on this Mac.", wrap = true, tone = "muted"},
			ui.field{key = "query", value = st.query, icon = "search", placeholder = "Find a conversation", h = 33, bg = "bg_field", border = "line", on_change = ui.intent("query"), on_submit = first and run(first) or nil},
			#rows > 0 and ui.scroll{key = "list", max_h = compact and 320 or 620, gap = 5, table.unpack(rows)} or ui.text{key = "empty", "No matching chats.", tone = "muted"}},
		ui.separator{key = "footer_line"},
		ui.row{key = "footer", h = 48, pad = {0, 14}, ui.text{key = "folder", p.path, clip = true, w = "grow", tone = "muted"},
			ui.button{key = "new_chat", label = "New chat", h = 30, bg = "hi", fg = "text_on_accent", weight = "semibold",
				disabled = not p.id, on_press = p.id and ui.intent("create") or nil}}}
end

return ui.component{
	id = "deckhand.chats",
	state = {schema = 1, defaults = {query = ""}},
	select = function(v)
		local ss = v.sessions or {}
		local history = ss.chat_history or {}
		local id, path = nil, "Chats"
		for _, x in ipairs((v.workspaces or {}).items or {}) do
			if x.group == "chats" then
				id, path = x.id, x.cwd or path
				break
			end
		end
		path = path:gsub("^/Users/[^/]+/", "~/")
		if #path > 48 then path = path:gsub("^~/.+(/[^/]+/[^/]+)$", "~/…%1") end
		return {history = history, open = ss.open or {}, id = id, path = path}
	end,
	render = function(p, st) return view(p, st, false) end,
	compact = function(p, st) return view(p, st, true) end,
	intents = {
		create = function(st) st.create = true end,
		query = function(st, a) st.query = a.value or "" end,
		run = function(st, a)
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			if a.act then deck.actions.dispatch(a.act) end
		end,
	},
}
