-- Only the bundled, local window receives these one-file replies. Keep the
-- draft in transient component state, never in a selector or persisted state.
local function editor(p, st, ctx)
	local seq = p.seq or 0
	local read = p.command == "skill_list" or p.command == "subagent_profiles_get"
	local file = read and p.ok and (p.data or {}).edit or nil
	local draft = st.draft
	if read and st.seq ~= seq then draft = nil end
	local saving = draft and st.saving and seq == st.saving + 1 and p.command == (draft.role and "subagent_profile_set" or "skill_write")
	local saved = saving and p.ok and p.data and
		((draft.role and p.command == "subagent_profile_set" and p.data.path == draft.path) or
		 (draft.name and p.command == "skill_write" and p.data.name == draft.name and p.data.version == draft.version + 1))
	if seq <= (st.closed or 0) or saved or not (file or (read and not p.ok) or saving) then
		return ui.spacer{key = "idle", h = 0}
	end
	local x = draft or file or {}
	local text, description = x.text or "", x.description or ""
	local dirty = draft ~= nil
	local _, breaks = text:gsub("\n", "")
	local close = ui.intent("cancel", {seq = seq, dirty = dirty})
	-- Leave room for the action's escaped metadata under the UI string cap.
	local long = #text > 16384 or (x.name and (#text + #description > 15000 or
		#((text .. description):gsub('[%c"\\]', 'xx')) + #(x.path or "") > 15500))
	local ready = dirty and text:find("%S") and (not x.name or description:find("%S"))
	local confirm = st.confirm == seq
	local function change(field)
		return ui.intent("change", {seq = seq, field = field, role = x.role, scope = x.scope, project_cwd = x.project_cwd,
			name = x.name, version = x.version, path = x.path, hash = x.hash,
			description = field == "text" and description or nil, text = field == "description" and text or nil})
	end
	local compact, preview = ctx.profile == "compact", st.preview == seq
	local name = x.name or x.role or "Tool"
	local filename = x.name and "SKILL.md" or name .. ".md"
	return ui.dialog{key = "tool-editor", label = "Edit tool", modal = true, w = compact and "grow" or 1120,
		grow = 1, max_h = 754, gap = 1, pad = 1, bg = "pop", on_toggle = close,
		ui.row{key = "head", h = 49, pad = {0, 16}, align = "center", gap = 8,
			ui.button{key = "back", label = "‹ Back", fg = "hi", on_press = close},
			ui.text{key = "title", (x.role and "Crew" or "Skills") .. " / " .. name, weight = "semibold", w = "grow", clip = true},
			dirty and ui.badge{key = "dirty", "Unsaved", tone = "waiting"} or false,
			x.path and not long and ui.button{key = "preview", label = preview and "Edit" or "Preview", border = "line", on_press = ui.intent("preview", {seq = seq})} or false},
		ui.separator{key = "top"},
		ui.row{key = "body", grow = 1, align = "stretch",
			not compact and ui.column{key = "context", w = 228, h = "grow", pad = 16, gap = 13, bg = "bg_sidebar",
				ui.text{key = "label", "EDITING IN PLACE", tone = "muted", weight = "medium"},
				ui.row{key = "file", pad = 9, gap = 6, radius = "radius.md", bg = "sel", ui.icon{key = "icon", name = "file_doc"},
					ui.text{key = "filename", filename, clip = true, w = "grow"}},
				ui.text{key = "path", x.path or "", fg = "hi", w = 196, wrap = true},
				ui.text{key = "scope", x.scope == "project" and "This profile belongs to this project." or "Saving changes the shared definition for every workspace that uses it.", tone = "muted", wrap = true}} or false,
			ui.scroll{key = "fields", grow = 1, h = "grow", pad = 16, gap = 10,
				compact and ui.text{key = "path", x.path or "", fg = "hi", wrap = true} or false,
				not p.ok and ui.text{key = "error", p.error or "Could not edit this tool", tone = "error", wrap = true} or false,
				long and ui.text{key = "limit", dirty and "This draft exceeds the field size limit. You can still save it here." or "This file is too large for Settings. Open it in the full editor.", tone = "waiting", wrap = true} or false,
				x.name and not long and not preview and ui.field{key = "tool-description", value = description, placeholder = "Description", wrap = true,
					bg = "bg_field", on_change = change("description")} or false,
				x.path and not long and (preview and ui.markdown{key = "markdown", src = text} or ui.field{key = "tool-source", value = text, placeholder = "Markdown", wrap = true, h = #text < 600 and breaks < 12 and 460 or nil,
					bg = "bg_field", on_change = change("text")}) or false}},
		ui.separator{key = "bottom"},
		ui.row{key = "actions", pad = {8, 16}, align = "center", gap = 7, wrap = true,
			not compact and ui.text{key = "format", "Markdown · UTF-8  /  " .. (breaks + 1) .. " lines", tone = "muted"} or false,
			confirm and ui.text{key = "question", "Discard unsaved changes?", tone = "waiting"} or false,
			ui.spacer{key = "gap", grow = 1},
			ui.button{key = "tool-cancel", label = confirm and "Keep editing" or "Cancel", on_press = confirm and ui.intent("keep") or close},
			confirm and ui.button{key = "tool-discard", label = "Discard", on_press = ui.intent("cancel", {seq = seq, discard = true})}
				or long and not dirty and ui.button{key = "open", label = "Open in editor →", on_press = ui.intent("open", {seq = seq, path = x.path})}
				or x.path and ui.button{key = "tool-save", label = "Save", bg = "hi", fg = "text_on_accent",
					disabled = not ready,
					on_press = ui.intent("save", {seq = seq})} or false}}
end

return ui.component{
	id = "deckhand.tool_editor",
	state = {schema = 1, defaults = {}},
	select = function(v) return (v.client or {}).platform == "macos" and (v.window or {}).last_result or {} end,
	render = editor,
	intents = {
		change = function(st, a)
			local x = {name = a.name, version = a.version, role = a.role, scope = a.scope, project_cwd = a.project_cwd,
				path = a.path, hash = a.hash, description = a.description, text = a.text}
			x[a.field] = a.value or ""
			st.draft, st.seq, st.confirm = x, a.seq, nil
		end,
		save = function(st, a)
			local x = st.draft
			if not x or not x.text:find("%S") or (x.name and not x.description:find("%S")) then return end
			st.saving = a.seq
			local args = {expected_hash = x.hash, expected_path = x.path}
			if x.role then
				args.role, args.scope, args.project_cwd, args.text = x.role, x.scope, x.project_cwd, x.text
				deck.actions.dispatch(deck.act("subagent_profile_set", args))
			else
				args.op, args.name, args.expected_version = "update", x.name, x.version
				args.description, args.body = x.description, x.text
				deck.actions.dispatch(deck.act("skill_write", args))
			end
		end,
		cancel = function(st, a)
			if not a.discard and (a.dirty or (st.draft and st.seq == a.seq)) then st.confirm = a.seq; return end
			st.closed, st.draft, st.confirm, st.saving = a.seq, nil, nil, nil
		end,
		keep = function(st) st.confirm = nil end,
		preview = function(st, a) st.preview = st.preview ~= a.seq and a.seq or nil end,
		open = function(st, a)
			st.closed = a.seq
			deck.actions.dispatch(deck.act("set_focus", {widget = ""}))
			deck.actions.dispatch(deck.act("set_left_tab", {tab = "sessions"}))
			deck.actions.dispatch(deck.act("open_file", {path = a.path}))
		end,
	},
}
