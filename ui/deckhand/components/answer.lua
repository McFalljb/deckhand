-- Action items retain their inline quick replies. The full dialog uses the
-- same draft per tab, question and revision, but never submits on selection.
local function question(a, q, st, p, compact)
	local key = a.tab .. ":" .. q.id
	local queued = q.status == "answered_pending"
	local revision = key .. ":" .. (q.rev or 0)
	local id = revision .. ":" .. q.status
	local answer = p.answers[revision] or {}
	local draft = st.drafts[id] or answer.text or ""
	local picked = st.picked[id]
	if not picked then
		picked = {}
		for _, index in ipairs(answer.selected or {}) do picked[tostring(index + 1)] = true end
	end
	local multi, free = q.mode == "multi", q.free_text or q.mode == "open"
	local off = p.local_only or (not queued and q.status ~= "open")
	local requested = p.request ~= st.seen and p.first == key
	local replied = not requested and st.seq and p.reply.seq > st.seq
	local open = not off and (requested or (st.open == key and not (replied and p.reply.ok)))
	local fallback = (q.fallback or ""):find("%S") and q.fallback or q.default_plan
	local inline = not queued and st.quick and st.quick[id]
	local quick, choices, selected = {}, {}, {}
	for i, o in ipairs(q.options or {}) do
		local on = picked[tostring(i)] == true
		if on then selected[#selected + 1] = i - 1 end
		local pick = ui.intent("pick", {id = id, index = tostring(i), multi = multi, previous = picked})
		if inline and multi then
			quick[i] = ui.toggle{key = "opt:" .. i, label = o.label, desc = o.description, on = on, disabled = off, on_toggle = not off and pick or nil}
		elseif inline then
			quick[i] = ui.button{key = "opt:" .. i, label = o.label, desc = o.description, disabled = off or q.mode == "open", h = 25,
				on_press = not off and deck.act("action_item_answer", {tab_id = a.tab, item_id = q.id, selected = {i - 1}, rev = q.rev}) or nil}
		end
		if open then
			local mark = multi and (on and "☑" or "☐") or (on and "◉" or "○")
			choices[i] = ui.button{key = "choice:" .. i, label = (i <= 9 and i .. "   " or "") .. mark .. "   " .. o.label, desc = o.description,
				selected = on, bg = on and "sel" or "rail", fg = on and "hi" or "fg", h = 42, pad = {0, 12}, border = on and "hi" or "line", radius = "radius.md", on_press = pick}
		end
	end
	local text = free and draft:find("%S") and draft or nil
	local ready = not off and #draft <= 4096 and (#selected > 0 or text ~= nil)
	local args = {tab_id = a.tab, item_id = q.id, rev = q.rev, selected = #selected > 0 and selected or nil, text = text}
	local submit = ready and (requested or not st.seq or replied) and ui.intent("submit", {args = args, seq = p.seq, id = key, seen = p.request}) or nil
	local change = not off and ui.intent("draft", {id = id}) or nil
	local close = ui.intent("open", {seen = p.request})
	return ui.column{key = "q:" .. key, gap = 5, pad = 10, bg = "pop", border = "line", radius = "radius.md",
		ui.text{key = "title", q.title, weight = "semibold", wrap = true},
		ui.row{key = "head", gap = 4, align = "center",
			queued and ui.text{key = "queued", "Queued", w = "grow", tone = "muted"} or ui.button{key = "quick", label = p.local_only and "At your Mac" or (ready and "Draft saved" or a.waiting and "Needs you" or "Non-blocking"),
				icon = inline and "chevron_down" or "chevron_right", h = 25, pad = {0, 1}, w = "grow", tone = "muted",
				on_press = ui.intent("quick", {id = id}), ui.tooltip{key = "tip", "Quick reply"}},
			ui.button{key = "answer", label = queued and "Edit answer" or "Answer →", h = 25, fg = "warm", border = "line", disabled = off,
				on_press = not off and ui.intent("open", {id = key, seen = p.request}) or nil}},
		p.local_only and ui.text{key = "host", "Answer at your Mac · " .. p.host, wrap = true, tone = "muted"} or false,
		#quick > 0 and ui.row{key = "options", gap = 4, wrap = true, table.unpack(quick)} or false,
		inline and free and ui.field{key = "draft", value = draft, placeholder = "Quick reply", disabled = off, on_change = change} or false,
		inline and (multi or free) and ui.button{key = "send", label = multi and "Submit" or "Send reply", h = 24, disabled = not ready,
			on_press = ready and deck.act("action_item_answer", args) or nil} or false,
		q.status ~= "open" and ui.text{key = "pending", "Answered: the agent has not taken it yet", tone = "muted"} or false,
		open and ui.dialog{key = "answer_dialog", modal = true, w = compact and 338 or 530, pad = 1, gap = 1, on_toggle = close,
			ui.row{key = "header", h = 48, pad = {0, 16},
				ui.text{key = "heading", "Action item" .. (p.project ~= "" and " · " .. p.project or ""), weight = "semibold", w = "grow", clip = true},
				ui.button{key = "close", icon = "close", tone = "muted", on_press = close}},
			ui.separator{key = "line"},
			ui.scroll{key = "body", max_h = compact and 380 or 520, pad = 20, gap = 12,
				ui.text{key = "agent", a.harness .. "  /  " .. p.title, tone = "secondary"},
				ui.text{key = "title", q.title, weight = "bold", role = "heading", wrap = true},
				(q.context or "") ~= "" and ui.markdown{key = "context", src = q.context} or false,
				#choices > 0 and ui.focus_group{key = "options", nav = "vertical", gap = 6, table.unpack(choices)} or false,
				free and ui.field{key = "response", value = draft, wrap = true, h = 72, bg = "bg_field", border = "line", placeholder = "Or write a response…", on_change = change, on_submit = submit} or false,
				(fallback or ""):find("%S") and ui.text{key = "fallback", "Without an answer: " .. fallback, tone = "muted", wrap = true} or false,
				#draft > 4096 and ui.text{key = "limit", "Response exceeds 4096 bytes", tone = "error"} or false,
				replied and ui.text{key = "error", p.reply.error, tone = "error", wrap = true} or false},
			ui.separator{key = "footer_line"},
			ui.row{key = "footer", gap = 8, pad = {8, 12},
				ui.text{key = "delivery", a.state == "working" and "Queues for the next turn" or "Sends when idle", w = "grow", clip = true, tone = "muted"}, ui.button{key = "cancel", label = "Cancel", desc = "Esc · Keep draft", on_press = close},
				ui.button{key = "submit", label = queued and "Update answer" or "Submit", desc = "⌘↩", bg = "hi", fg = "text_on_accent", disabled = not submit, on_press = submit}},
		} or false,
	}
end

-- Keep the matching reply even after another command takes the window slot.
local reply = {seq = 0}
return ui.component{
	id = "deckhand.answer",
	state = {schema = 1, defaults = {open = "", drafts = {}, picked = {}}, persist = {"seen"}},
	select = function(v)
		local result = (v.window or {}).last_result or {}
		if result.command == "action_item_answer" and (result.seq or 0) > reply.seq then
			reply = {seq = result.seq, ok = result.ok, error = result.error}
		end
		local status, project = v.status or {}, ""
		for _, x in ipairs((v.workspaces or {}).items or {}) do
			if x.id == status.session_project then project = (x.name or "") ~= "" and x.name or x.label or "" end
		end
		local r, first = (v.window or {}).request or {}, nil
		if r.id == "answer_action_item" and r.target == status.current_session then
			for _, a in ipairs((v.agents or {}).items or {}) do if a.tab == r.tab then
				for _, q in ipairs(a.action_items or {}) do
					if q.status == "open" then first = a.tab .. ":" .. q.id; break end
				end
			end end
		end
		return {request = ((v.window or {}).boot or "") .. ":" .. (r.serial or 0), first = first, answers = (v.window or {}).queued_answers or {},
			session = status.current_session, project = status.home_open and "Atlas" or project, title = (v.tabs or {}).session_title or "Session",
			seq = result.seq or reply.seq, reply = reply,
			agents = (v.agents or {}).items or {}, host = status.host_name or "Deckhand host",
			local_only = (v.client or {}).platform == "web" and not (status.allowed or {}).action_item_answer}
	end,
	render = function(p, st, ctx)
		local rows = {}
		for _, a in ipairs(p.agents) do
			if a.session == p.session then
				for _, q in ipairs(a.action_items or {}) do rows[#rows + 1] = question(a, q, st, p, ctx.profile == "compact") end
			end
		end
		return ui.column{key = "questions", gap = 7, table.unpack(rows)}
	end,
	intents = {
		quick = function(st, a)
			st.quick = st.quick or {}
			st.quick[a.id] = not st.quick[a.id]
		end,
		open = function(st, a)
			st.open, st.seq, st.seen = a.id or "", nil, a.seen
		end,
		draft = function(st, a) st.drafts[a.id] = a.value or "" end,
		pick = function(st, a)
			local previous = st.picked[a.id] or a.previous or {}
			local selected = a.multi and previous or {}
			selected[a.index] = not previous[a.index] or nil
			st.picked[a.id] = selected
		end,
		submit = function(st, a)
			st.open, st.seq, st.seen = a.id, a.seq, a.seen
			deck.actions.dispatch(deck.act("action_item_answer", a.args))
		end,
	},
}
