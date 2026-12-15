-- The launcher and dialog share one state so Create and Cancel both dismiss it.
-- job_create writes a complete note. Advanced
-- options belong to that note; Edit opens it without losing existing steps,
-- access settings, comments or run history to a partial view projection.
-- window.last_result is a single slot. Retain only the job reply so another
-- command cannot hide an error or reopen a successfully submitted draft.
local reply = {seq = 0}
return ui.component{
	id = "deckhand.job_sheet",
	state = {schema = 1, defaults = {name = "", schedule = "", prompt = "", folder = "", filter = ""}},
	select = function(v)
		local result = (v.window or {}).last_result or {}
		if result.command == "job_create" and (result.seq or 0) > reply.seq then
			reply = {seq = result.seq, ok = result.ok, error = result.error}
		end
		return {workspaces = (v.jobs or {}).workspaces or {}, web = (v.client or {}).platform == "web",
			seq = result.seq or reply.seq, reply = reply}
	end,
	render = function(p, st, ctx)
		-- A project menu can mount the form directly. Its owner is the row
		-- that was clicked, not the project currently selected in the library.
		local project, seq = ctx.placement:match("^for:(%d+):(%d+)$")
		local owner = st.owner or tonumber(project) or 0
		local replied = p.reply.seq > (st.seq or tonumber(seq) or p.seq)
		if project and (st.creating == false or (replied and p.reply.ok)) then return ui.row{key = "closed", hidden = true} end
		local new = ui.button{key = "new", h = 30, bg = "hi", fg = "text_on_accent", icon = "plus", label = "New job", on_press = ui.intent("new", {seq = p.seq})}
		if not project and (not st.creating or (replied and p.reply.ok)) then return ui.column{key = "launcher", new} end
		local close = ui.intent("close")
		local compact = ctx.profile == "compact"
		local owners = {}
		for _, o in ipairs({{"none", "Standalone"}, {"atlas", "Atlas"}, {"chats", "Chats"}}) do
			owners[#owners + 1] = ui.button{key = "for:" .. o[1], label = o[2], selected = st.special == o[1], h = 27,
				on_press = ui.intent("owner", {special = o[1]})}
		end
		for _, w in ipairs(p.workspaces) do
			if w.label:lower():find(st.filter:lower(), 1, true) then
				owners[#owners + 1] = ui.button{key = "for:" .. w.id, label = w.label, selected = owner == w.id, h = 27,
					on_press = ui.intent("owner", {id = w.id})}
			end
		end
		local args = {name = st.name, schedule = st.schedule ~= "" and st.schedule or "manual", prompt = st.prompt}
		if owner ~= 0 then args.project_id = owner else args.for_project = st.special end
		if not p.web and st.folder ~= "" then args.folder = st.folder end
		local function field(key, hint)
			return ui.field{key = key, value = st[key], placeholder = hint, bg = "bg_field", h = 32, on_change = ui.intent("field", {field = key})}
		end
		local ready = st.name:find("%S") ~= nil and st.prompt:find("%S") ~= nil
		local create = p.web and ui.intent("create_web", args) or deck.act("job_create", args)
		local body = ui.scroll{key = "body", w = "grow", max_h = compact and 360 or 490,
			ui.column{key = "fields", w = "100%", gap = 7, pad = {4, 12},
				ui.text{key = "what", "Name and schedule", weight = "medium"},
				field("name", "Job name"), field("schedule", "Manual by default · every 30m · 15 8 * * *"),
				ui.text{key = "instructions", "Prompt", weight = "medium"}, field("prompt", "What should pi do?"),
				ui.text{key = "owner_title", "Belongs to", weight = "medium"},
				#p.workspaces > 8 and field("filter", "Find a project or Dry Dock") or false,
				ui.row{key = "owners", gap = 4, wrap = true, table.unpack(owners)},
				not p.web and ui.text{key = "where", "Runs in", weight = "medium"} or false,
				not p.web and field("folder", "Folder · defaults to the owner's folder") or false,
				ui.text{key = "harness", "Runs pi with read access. Limits: Settings › Job defaults.", tone = "muted", wrap = true},
				ui.text{key = "advanced", "Edit the note for model, cost, timeout, turns, hours, script or handoff.", tone = "muted", wrap = true},
				replied and ui.text{key = "error", p.reply.error, tone = "error", wrap = true} or false,
			},
		}
		return ui.column{key = "launcher", not project and new or false,
			ui.dialog{key = "form", label = "New job", modal = true, w = compact and 330 or 540, on_toggle = close,
				ui.text{key = "title", "New job", weight = "semibold", pad = 12}, body,
				ui.row{key = "actions", w = "100%", gap = 6, pad = 12,
					ui.spacer{key = "space", grow = 1},
					ui.button{key = "cancel", label = "Cancel", on_press = close},
					ui.button{key = "create", label = "Create", icon = "plus", bg = "hi", fg = "text_on_accent", disabled = not ready,
						on_press = ready and create or nil}},
			},
		}
	end,
	intents = {
		new = function(st, a)
			st.creating, st.seq = true, a.seq
			st.name, st.schedule, st.prompt, st.folder, st.filter = "", "", "", "", ""
			st.owner, st.special = 0, "none"
		end,
		close = function(st) st.creating = false end,
		create_web = function(st, a)
			st.creating = false
			deck.actions.dispatch(deck.act("job_create", a))
		end,
		field = function(st, a) st[a.field] = a.value or "" end,
		owner = function(st, a) st.owner, st.special = a.id or 0, a.special or "" end,
	},
}
