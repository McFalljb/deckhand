-- Action items retain their inline quick replies. The full dialog uses the
-- same draft per tab, question and revision, but never submits on selection.
local k = ui.kit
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
			quick[i] = k.button{key = "opt:" .. i, label = o.label, desc = o.description, disabled = off or q.mode == "open", w = "grow", justify = "start",
				on_press = not off and deck.act("action_item_answer", {tab_id = a.tab, item_id = q.id, selected = {i - 1}, rev = q.rev}) or nil}
		end
		if open then
			local mark = multi and (on and "☑" or "☐") or (on and "◉" or "○")
			choices[i] = k.button{key = "choice:" .. i, label = (i <= 9 and i .. "   " or "") .. mark .. "   " .. o.label, desc = o.description,
				selected = on, w = "grow", justify = "start", min_h = 44, border = on and "accent" or "border", on_press = pick}
		end
	end
	local text = free and draft:find("%S") and draft or nil
	local ready = not off and #draft <= 4096 and (#selected > 0 or text ~= nil)
	local args = {tab_id = a.tab, item_id = q.id, rev = q.rev, selected = #selected > 0 and selected or nil, text = text}
	local submit = ready and (requested or not st.seq or replied) and ui.intent("submit", {args = args, seq = p.seq, id = key, seen = p.request}) or nil
	local change = not off and ui.intent("draft", {id = id}) or nil
	local close = ui.intent("open", {seen = p.request})
	return k.card{key = "q:" .. key, w = "grow", border = "question",
		ui.text{key = "title", q.title, weight = "medium", wrap = true},
		k.toolbar{key = "head", label = "Question actions",
			queued and ui.text{key = "queued", "Queued", tone = "secondary"} or k.button{key = "quick",
				label = p.local_only and "Details" or (ready and "Draft" or "Quick reply"), intent = "quiet",
				icon = inline and "chevron_down" or "chevron_right", on_press = ui.intent("quick", {id = id})},
			k.button{key = "answer", label = queued and "Edit answer…" or "Answer…", disabled = off,
				on_press = not off and ui.intent("open", {id = key, seen = p.request}) or nil}},
		p.local_only and k.feedback{key = "host", kind = "mac", label = queued and "Edit answer" or "Answer", host = p.host,
			detail = "Only the host can send answers to the agent."} or false,
		inline and p.local_only and (q.context or "") ~= "" and ui.markdown{key = "context", src = q.context} or false,
		#quick > 0 and ui.column{key = "options", w = "grow", gap = 4, table.unpack(quick)} or false,
		inline and free and k.field{key = "draft", label = "Quick reply", value = draft, disabled = off, on_change = change} or false,
		inline and (multi or free) and k.button{key = "send", label = multi and "Submit" or "Send reply", disabled = not ready,
			on_press = ready and deck.act("action_item_answer", args) or nil} or false,
		queued and ui.text{key = "pending", "The agent hasn’t received this answer yet.", tone = "secondary", wrap = true} or false,
		open and k.dialog{key = "answer_dialog", label = "Action item" .. (p.project ~= "" and " · " .. p.project or ""),
			w = compact and "grow" or 530, on_toggle = close,
			ui.scroll{key = "body", w = "grow", max_h = compact and 380 or 420, gap = 12,
				ui.text{key = "agent", a.harness .. " · " .. p.title, tone = "secondary", wrap = true},
				ui.text{key = "title", q.title, weight = "semibold", wrap = true},
				(q.context or "") ~= "" and ui.markdown{key = "context", src = q.context} or false,
				#choices > 0 and ui.focus_group{key = "options", nav = "vertical", w = "grow", gap = 8, table.unpack(choices)} or false,
				free and k.field{key = "response", label = "Response", value = draft, wrap = true, h = 72, on_change = change, on_submit = submit,
					error = #draft > 4096 and "Response exceeds 4096 bytes" or nil} or false,
				(fallback or ""):find("%S") and ui.text{key = "fallback", "Without an answer: " .. fallback, tone = "secondary", wrap = true} or false,
				replied and ui.text{key = "error", p.reply.error, tone = "error", wrap = true, role = "alert"} or false,
				ui.text{key = "delivery", a.state == "working" and "Queues for the next turn" or "Sends when idle", tone = "secondary", wrap = true}},
			footer = k.toolbar{key = "footer", label = "Answer actions", justify = "end", w = "grow",
				k.button{key = "cancel", label = "Cancel", on_press = close},
				k.button{key = "submit", label = queued and "Update answer" or "Submit", desc = "⌘↩", intent = submit and "primary" or "quiet", disabled = not submit, on_press = submit}},
		} or false,
	}
end

-- Keep the matching reply even after another command takes the window slot.
local reply = {seq = 0}
return ui.component{
	id = "deckhand.answer",
	state = {schema = 1, defaults = {open = "", drafts = {}, picked = {}}, persist = {"seen"}, retain = {"drafts", "picked", "quick"}},
	select = function(v)
		local result = (v.window or {}).last_result or {}
		if result.command == "action_item_answer" and (result.seq or 0) > reply.seq then
			reply = {seq = result.seq, ok = result.ok, error = result.error}
		end
		local status, project = v.desk or v.status or {}, ""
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
			local_only = not ((status.allowed or {}).action_item_answer or v.client.caps.local_window)}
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
