-- The fields inside Jobs' modal. job_create writes a complete note. Advanced
-- options belong to that note; Edit opens it without losing existing steps,
-- access settings, comments or run history to a partial view projection.
return ui.component{
	id = "deckhand.job_sheet",
	state = {schema = 1, defaults = {name = "", schedule = "", prompt = "", folder = "", owner = 0, special = "none", filter = ""}},
	select = function(v)
		return {workspaces = (v.jobs or {}).workspaces or {}, web = (v.client or {}).platform == "web"}
	end,
	render = function(p, st, ctx)
		local owners = {}
		for _, o in ipairs({{"none", "Standalone"}, {"atlas", "Atlas"}, {"chats", "Chats"}}) do
			owners[#owners + 1] = ui.button{key = "for:" .. o[1], label = o[2], selected = st.special == o[1], h = 27,
				on_press = ui.intent("owner", {special = o[1]})}
		end
		for _, w in ipairs(p.workspaces) do
			if w.label:lower():find(st.filter:lower(), 1, true) then
				owners[#owners + 1] = ui.button{key = "for:" .. w.id, label = w.label, selected = st.owner == w.id, h = 27,
					on_press = ui.intent("owner", {id = w.id})}
			end
		end
		local args = {name = st.name, schedule = st.schedule ~= "" and st.schedule or "manual", prompt = st.prompt}
		if st.owner ~= 0 then args.project_id = st.owner else args.for_project = st.special end
		if not p.web and st.folder ~= "" then args.folder = st.folder end
		local function field(key, hint)
			return ui.field{key = key, value = st[key], placeholder = hint, bg = "bg_field", h = 32, on_change = ui.intent("field", {field = key})}
		end
		local ready = st.name:find("%S") ~= nil and st.prompt:find("%S") ~= nil
		return ui.scroll{key = "body", w = "grow", max_h = ctx.profile == "compact" and 360 or 490,
			ui.column{key = "form", w = "100%", gap = 7, pad = {4, 12},
				ui.text{key = "what", "Name and schedule", weight = "medium"},
				field("name", "Job name"), field("schedule", "Manual by default · every 30m · 15 8 * * *"),
				ui.text{key = "instructions", "Prompt", weight = "medium"}, field("prompt", "What should pi do?"),
				ui.text{key = "owner_title", "Belongs to", weight = "medium"},
				#p.workspaces > 8 and field("filter", "Find a project or Dry Dock") or false,
				ui.row{key = "owners", gap = 4, wrap = true, table.unpack(owners)},
				not p.web and ui.text{key = "where", "Runs in", weight = "medium"} or false,
				not p.web and field("folder", "Folder · defaults to the owner's folder") or false,
				ui.text{key = "harness", "Runs pi with read access. Limits: Settings › Atlas & Memory.", tone = "muted", wrap = true},
				ui.text{key = "advanced", "Edit the note for model, cost, timeout, turns, hours, script or handoff.", tone = "muted", wrap = true},
				ui.row{key = "actions", gap = 6, wrap = true,
					ui.button{key = "create", label = "Create", icon = "plus", bg = "hi", fg = "text_on_accent", disabled = not ready,
						on_press = ready and deck.act("job_create", args) or nil}},
			},
		}
	end,
	intents = {
		field = function(st, a) st[a.field] = a.value or "" end,
		owner = function(st, a) st.owner, st.special = a.id or 0, a.special or "" end,
	},
}
