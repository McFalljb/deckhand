-- Action items retain their inline quick replies. The full dialog uses the
-- same draft per tab, question and revision, but never submits on selection.
local function question(a, q, st, p, compact)
	local key = a.tab .. ":" .. q.id
	local id = key .. ":" .. (q.rev or 0)
	local draft, picked = st.drafts[id] or "", st.picked[id] or {}
	local multi, free = q.mode == "multi", q.free_text or q.mode == "open"
	local off = p.web or q.status ~= "open"
	local replied = st.seq and p.reply.seq > st.seq
	local open = not off and st.open == key and not (replied and p.reply.ok)
	local fallback = (q.fallback or ""):find("%S") and q.fallback or q.default_plan
	local quick, choices, selected = {}, {}, {}
	for i, o in ipairs(q.options or {}) do
		local on = picked[tostring(i)] == true
		if on then selected[#selected + 1] = i - 1 end
		local pick = ui.intent("pick", {id = id, index = tostring(i), multi = multi})
		if multi then
			quick[i] = ui.toggle{key = "opt:" .. i, label = o.label, desc = o.description, on = on, disabled = off, on_toggle = not off and pick or nil}
		else
			quick[i] = ui.button{key = "opt:" .. i, label = o.label, desc = o.description, disabled = off or q.mode == "open", h = 25,
				on_press = not off and deck.act("action_item_answer", {tab_id = a.tab, item_id = q.id, selected = {i - 1}, rev = q.rev}) or nil}
		end
		if open then
			local mark = multi and (on and "☑" or "☐") or (on and "◉" or "○")
			choices[i] = ui.button{key = "choice:" .. i, label = mark .. "   " .. o.label, desc = o.description,
				selected = on, bg = on and "sel" or "rail", fg = on and "hi" or "fg", h = 32, on_press = pick}
		end
	end
	local text = free and draft:find("%S") and draft or nil
	local ready = not off and (#selected > 0 or text ~= nil)
	local args = {tab_id = a.tab, item_id = q.id, rev = q.rev, selected = #selected > 0 and selected or nil, text = text}
	local submit = ready and (not st.seq or replied) and ui.intent("submit", {args = args, seq = p.seq}) or nil
	local change = not off and ui.intent("draft", {id = id}) or nil
	local close = ui.intent("open", {})
	return ui.column{key = "q:" .. key, gap = 6, pad = 10, bg = "pop", border = "warm", radius = "radius.md",
		ui.text{key = "title", q.title, weight = "medium", wrap = true},
		ui.row{key = "head", gap = 4, align = "center",
			ui.text{key = "source", p.web and "At your Mac" or a.harness, grow = 1, tone = "muted"},
			ui.button{key = "answer", label = "Answer →", h = 25, fg = "warm", border = "warm", disabled = off,
				on_press = not off and ui.intent("open", {id = key}) or nil}},
		#quick > 0 and ui.row{key = "options", gap = 4, wrap = true, table.unpack(quick)} or false,
		free and ui.field{key = "draft", value = draft, placeholder = "Quick reply", disabled = off, on_change = change} or false,
		(multi or free) and ui.button{key = "send", label = multi and "Submit" or "Send reply", h = 24, disabled = not ready,
			on_press = ready and deck.act("action_item_answer", args) or nil} or false,
		q.status ~= "open" and ui.text{key = "pending", "Answered: the agent has not taken it yet", tone = "muted"} or false,
		open and ui.dialog{key = "answer_dialog", title = "Action item", modal = true, w = compact and 338 or 530, on_toggle = close,
			ui.scroll{key = "body", max_h = compact and 380 or 520, pad = 16, gap = 10,
				ui.text{key = "agent", a.harness .. "  /  " .. p.title, tone = "secondary"},
				ui.text{key = "title", q.title, weight = "semibold", role = "heading", wrap = true},
				(q.context or "") ~= "" and ui.markdown{key = "context", src = q.context} or false,
				#choices > 0 and ui.column{key = "options", gap = 6, table.unpack(choices)} or false,
				free and ui.field{key = "response", value = draft, bg = "bg_field", placeholder = "Or write a response…", on_change = change, on_submit = submit} or false,
				(fallback or ""):find("%S") and ui.text{key = "fallback", "Without an answer: " .. fallback, tone = "muted", wrap = true} or false,
				replied and ui.text{key = "error", p.reply.error, tone = "error", wrap = true} or false},
			ui.row{key = "footer", gap = 8, pad = 10,
				ui.spacer{key = "space", grow = 1}, ui.button{key = "cancel", label = "Cancel", on_press = close},
				ui.button{key = "submit", label = "Submit", bg = "hi", fg = "text_on_accent", disabled = not submit, on_press = submit}},
		} or false,
	}
end

-- Keep the matching reply even after another command takes the window slot.
local reply = {seq = 0}
return ui.component{
	id = "deckhand.answer",
	state = {schema = 1, defaults = {open = "", drafts = {}, picked = {}}},
	select = function(v)
		local result = (v.window or {}).last_result or {}
		if result.command == "action_item_answer" and (result.seq or 0) > reply.seq then
			reply = {seq = result.seq, ok = result.ok, error = result.error}
		end
		return {session = (v.status or {}).current_session, title = (v.tabs or {}).session_title or "Session",
			seq = result.seq or reply.seq, reply = reply,
			agents = (v.agents or {}).items or {}, web = (v.client or {}).platform == "web"}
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
		open = function(st, a) st.open, st.seq = a.id or "", nil end,
		draft = function(st, a) st.drafts[a.id] = a.value or "" end,
		pick = function(st, a)
			local previous = st.picked[a.id] or {}
			local selected = a.multi and previous or {}
			selected[a.index] = not previous[a.index] or nil
			st.picked[a.id] = selected
		end,
		submit = function(st, a)
			st.seq = a.seq
			deck.actions.dispatch(deck.act("action_item_answer", a.args))
		end,
	},
}
