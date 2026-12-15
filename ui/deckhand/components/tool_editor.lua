-- A Settings page, not a project tab. Prompt bodies come from the local
-- one-file reply only. Drafts and save receipts never go into persisted state.
local HARNESSES = {{"pi", "pi"}, {"claude", "Claude"}, {"codex", "Codex"}, {"agy", "Antigravity"}, {"copilot", "Copilot"}}
local LISTS = {projects = true, skills = true, tools = true, exclude_tools = true, mcp_servers = true, fallback_models = true}

local function lines(s)
	local items = {}
	for line in s:gmatch("[^\r\n]+") do
		local v = line:match("^%s*(.-)%s*$")
		if v ~= "" then items[#items + 1] = v end
	end
	-- The VM encodes {} as an object. The profile writer drops blank list entries.
	return #items > 0 and items or {""}
end

local function editor(p, st, ctx)
	local r = p.reply
	local seq = r.seq or 0
	local read = r.command == "skill_list" or r.command == "subagent_profiles_get"
	local data = r.data or {}
	local submitted = st.submitted
	local result = submitted and seq == st.saving + 1 and r.command == (submitted.role and "subagent_profile_set" or "skill_write")
	local saved = result and r.ok and ((submitted.role and data.path == submitted.path) or
		(submitted.name and data.name == submitted.name and data.version == submitted.version + 1))
	local x = read and r.ok and data.edit or result and submitted or nil
	if seq <= (st.closed or 0) or not (x or (read and not r.ok)) or (result and r.ok and not saved) then
		return ui.spacer{key = "idle", h = 0}
	end
	x = x or {}
	local changes = st.seq == seq and st.changes or {}
	local function get(k)
		if changes[k] ~= nil then return changes[k] end
		if x.patch and x.patch[k] ~= nil then return x.patch[k] end
		return x[k]
	end
	local compact = ctx.profile == "compact"
	local crew = x.role ~= nil
	local text, description = get("text") or "", get("description") or ""
	local dirty = (result and not r.ok) or st.seq == seq
	local confirm = st.confirm == seq
	local tab = st.page_seq == seq and st.page or "prompt"
	local preview = st.preview == seq
	local _, breaks = text:gsub("\n", "")
	local name = crew and x.role .. ".md" or "SKILL.md"
	local section = ctx.placement == "crew-editor" and "Crew" or ctx.placement == "skill-editor" and "Skills" or "Tool library"
	local scope = x.scope == "project" and "Project" or "Global"
	local path = (x.path or ""):gsub("^/Users/[^/]+/", "~/")
	local long = #text + #(x.frontmatter or "") > 16384 or (x.name and (#text + #description > 15000 or
		#((text .. description):gsub('[%c"\\]', 'xx')) + #path > 15500))
	local function leave(close) return ui.intent("leave", {seq = seq, dirty = dirty, close = close}) end
	local function change(k) return ui.intent("change", {seq = seq, field = k}) end
	local function page(id, title)
		return ui.button{key = id, label = title, h = 30, pad = {0, 9}, selected = tab == id, bg = tab == id and "sel" or nil,
			on_press = ui.intent("page", {seq = seq, page = id})}
	end
	local function field(k, label, hint, multi)
		local value = get(k) or ""
		if type(value) == "table" then value = table.concat(value, "\n") end
		return ui.column{key = "row:" .. k, gap = 6,
			ui.text{key = "label", label, weight = "medium"},
			ui.field{key = k, value = value, placeholder = hint, w = "grow", min_h = multi and 58 or 33, wrap = multi,
				bg = "bg_field", border = "line", on_change = change(k)}}
	end
	local body
	if not x.path then
		body = ui.text{key = "missing", "No file was opened.", tone = "muted"}
	elseif long and not dirty then
		body = ui.column{key = "limit", gap = 10, pad = 16,
			ui.text{key = "note", "This file is too large for Settings.", tone = "waiting"},
			ui.button{key = "open", label = "Open in editor →", on_press = ui.intent("open", {seq = seq, path = x.path})}}
	elseif crew and tab == "sharing" then
		local chosen, chips = {}, {}
		for _, h in ipairs(get("harnesses") or {}) do if h ~= "" then chosen[h] = true end end
		for i, entry in ipairs(HARNESSES) do
			local h = entry[1]
			chips[i] = ui.button{key = "share:" .. h, label = entry[2], selected = chosen[h] == true, h = 30, pad = {0, 10},
				bg = chosen[h] and "sel" or "pop", border = "line", on_press = ui.intent("share", {seq = seq, id = h, selected = chosen})}
		end
		body = ui.scroll{key = "sharing-panel", grow = 1, gap = 14, pad = 20,
			ui.text{key = "title", "Share with", role = "heading", weight = "semibold"},
			ui.row{key = "harnesses", wrap = true, gap = 6,
				ui.button{key = "all", label = "All harnesses", h = 30, pad = {0, 10}, bg = not next(chosen) and "sel" or "pop", border = "line",
					on_press = ui.intent("share", {seq = seq, selected = {}})}, table.unpack(chips)},
			ui.text{key = "defined", x.scope == "project" and "Project profile · " .. x.project_cwd or "Global profile · Available in all projects unless restricted below.", wrap = true, tone = "secondary"},
			field("projects", "Projects · one absolute folder path per line", "No additional project restrictions", true),
			ui.text{key = "hint", "Both filters apply. Standalone Antigravity only receives unrestricted global profiles. Workspace activation is separate.", wrap = true, tone = "muted"}}
	elseif crew and tab == "profile" then
		body = ui.scroll{key = "profile-panel", grow = 1, pad = 20, gap = 14,
			field("description", "Description", "When to use this subagent", true),
			field("model", "Model", "Inherit"), field("thinking", "Thinking", "Inherit"),
			field("mode", "Mode", "writer or read-only"),
			ui.toggle{key = "cross_provider", label = "Prefer a different provider", on = get("cross_provider") == true, on_toggle = change("cross_provider")},
			ui.text{key = "hint", "Enter one item per line.", tone = "muted"},
			field("fallback_models", "Fallback models", "No overrides", true), field("skills", "Skills", "Skill slugs", true),
			field("tools", "Tools", "Allowed tools", true), field("exclude_tools", "Excluded tools", "Excluded tools", true),
			field("mcp_servers", "MCP servers", "Server names", true)}
	else
		body = ui.scroll{key = "fields", grow = 1, w = "grow", bg = "bg_field", gap = 6,
			not crew and not preview and ui.field{key = "tool-description", value = description, placeholder = "Description", wrap = true,
				bg = "bg_field", pad = {10, 16}, on_change = change("description")} or false,
			preview and ui.markdown{key = "markdown", src = text, pad = 16} or ui.field{key = "tool-source", code = true, value = text, placeholder = crew and "Subagent prompt" or "Markdown",
				w = "grow", wrap = true, min_h = compact and 265 or 460, pad = {17, 8}, bg = "bg_field", on_change = change("text")}}
	end
	local ready = dirty and text:find("%S") and (crew or description:find("%S")) and not long
	local save = ready and ui.intent("save", {seq = seq, file = read and x or nil, hash = saved and data.hash or x.hash, version = saved and data.version or x.version}) or nil
	local function save_button(key)
		return ui.button{key = key, save_key = true, label = compact and "Save" or "Save  ⌘S", h = 30, pad = {0, 10}, bg = ready and "hi" or "sel",
			fg = ready and "text_on_accent" or "muted", disabled = not ready, on_press = save}
	end
	return ui.dialog{key = "settings-editor", label = "Settings editor", modal = true, replace_parent = true, w = compact and "grow" or 1200,
		grow = 1, max_h = 754, gap = 1, pad = 1, bg = "pop", on_toggle = leave(false),
		ui.row{key = "head", h = 49, pad = {0, 16}, align = "center", gap = 9,
			ui.button{key = "tool-cancel", label = "‹ Settings", fg = "hi", on_press = leave(false)},
			ui.text{key = "title", section .. " / " .. name, weight = "semibold", w = "grow", clip = true},
			ui.badge{key = "scope", scope, fg = "hi"},
			ui.button{key = "close", icon = "close", on_press = leave(true)}},
		ui.separator{key = "top"},
		ui.row{key = "body", grow = 1, align = "stretch",
			not compact and ui.scroll{key = "context", w = 258, h = "grow", pad = 12, gap = 14, bg = "rail",
				ui.text{key = "label", "EDITING IN PLACE", tone = "muted", weight = "medium", pad = {12, 8, 0, 8}},
				ui.button{key = "file", label = name, icon = "file_doc", w = "grow", h = 32, pad = {0, 8}, bg = "sel", on_press = ui.intent("page", {seq = seq, page = "prompt"})},
				ui.text{key = "path", path, tone = "secondary", w = 216, wrap = true, pad = {0, 8}},
				ui.text{key = "impact", x.scope == "project" and "This profile belongs to this project." or "Changes apply to every workspace using this definition.", tone = "muted", w = 216, wrap = true, pad = {0, 8}},
				ui.button{key = "back", label = "← Back to " .. section, fg = "hi", on_press = leave(false)}} or false,
			not compact and ui.separator{key = "split"} or false,
			ui.column{key = "editor", grow = 1, h = "grow", bg = "bg_field", gap = 1,
				ui.row{key = "bar", h = 48, align = "center", gap = 8, pad = {0, 14}, bg = "bg_panel",
					ui.text{key = "file-title", name, clip = true, weight = "semibold", w = "grow"},
					ui.text{key = "dirty", dirty and "● Unsaved" or saved and "Saved" or "", tone = dirty and "waiting" or "done"},
					tab == "prompt" and not long and x.path and ui.button{key = "preview", label = preview and "Source" or "Preview", h = 30, border = "line", on_press = ui.intent("preview", {seq = seq})} or false,
					save_button("tool-save")},
				crew and ui.row{key = "tabs", gap = 5, pad = {4, 12}, wrap = true, page("prompt", "Prompt"), page("profile", "Profile"), page("sharing", "Sharing")} or false,
				compact and ui.text{key = "path", path, clip = true, fg = "hi"} or false,
				not r.ok and ui.text{key = "error", r.error or "Could not edit this file", tone = "error", wrap = true, pad = 10} or false,
				long and dirty and ui.text{key = "limit", "Shorten this draft to save it here.", tone = "waiting"} or false,
				body,
				ui.row{key = "status", pad = {7, 16}, bg = "bg_panel", ui.text{key = "lines", (breaks + 1) .. " lines", w = "grow", tone = "muted"},
					ui.text{key = "format", "Markdown · UTF-8", tone = "muted"}}}},
		ui.separator{key = "bottom"},
		ui.row{key = "footer", h = 48, pad = {0, 16}, align = "center", ui.text{key = "origin", "Return to " .. p.origin, w = "grow", clip = true, tone = "muted"},
			ui.button{key = "done", label = "Done", border = "line", pad = {0, 12}, on_press = leave(true)}},
		confirm and ui.dialog{key = "confirm", modal = true, w = 440, gap = 12, pad = 18, on_toggle = ui.intent("keep"),
			ui.text{key = "question", "Save changes before leaving?", weight = "semibold"}, ui.text{key = "file", name, tone = "muted"},
			ui.row{key = "actions", gap = 7, ui.button{key = "tool-discard", label = "Discard", on_press = ui.intent("leave", {seq = seq, close = st.close})},
				ui.spacer{key = "gap", grow = 1}, ui.button{key = "keep", label = "Keep editing", border = "line", on_press = ui.intent("keep")}, save_button("save")}} or false}
end

local function update(st, seq, key, value)
	if st.seq ~= seq then st.changes = {} end
	st.seq, st.changes[key], st.confirm = seq, value, nil
end

return ui.component{
	id = "deckhand.tool_editor",
	state = {schema = 2, defaults = {}},
	select = function(v)
		local local_user = (v.client or {}).platform == "macos"
		local status, tabs = v.status or {}, v.tabs or {}
		local origin = ((v.tools or {}).project or {}).label or "workspace"
		if (tabs.session_title or "") ~= "" then origin = origin .. " / " .. tabs.session_title end
		for _, tab in ipairs(tabs.items or {}) do
			if tab.id == status.active_tab and (tab.title or "") ~= "" then origin = origin .. " / " .. tab.title end
		end
		return {reply = local_user and (v.window or {}).last_result or {}, origin = origin}
	end,
	render = editor,
	intents = {
		page = function(st, a) st.page_seq, st.page, st.preview = a.seq, a.page, nil end,
		change = function(st, a) update(st, a.seq, a.field, a.value == nil and "" or a.value) end,
		share = function(st, a)
			if a.id then a.selected[a.id] = not a.selected[a.id] end
			local list = {}
			for _, h in ipairs(HARNESSES) do if a.selected[h[1]] then list[#list + 1] = h[1] end end
			update(st, a.seq, "harnesses", #list > 0 and list or {""})
		end,
		save = function(st, a)
			-- A subsequent save owns the same snapshot. Don't serialize the read-only
			-- render proxy back into an action: its underlying Lua table is empty.
			local x = a.file or st.submitted
			if not x or not x.path or not (x.role or x.name) or not a.hash then return end
			x.hash, x.version = a.hash, a.version
			local args = {expected_hash = x.hash, expected_path = x.path}
			x.patch = x.patch or {}
			if st.seq == a.seq then for k, v in pairs(st.changes) do
				if k == "text" or (x.name and k == "description") then x[k] = v
				else x.patch[k] = LISTS[k] and lines(v) or v end
			end end
			if not x.text:find("%S") or (x.name and not x.description:find("%S")) then return end
			st.saving, st.submitted, st.confirm = a.seq, x, nil
			if x.role then
				args.role, args.scope, args.project_cwd = x.role, x.scope, x.project_cwd
				args.text = (x.frontmatter or "") .. x.text
				for k, v in pairs(x.patch) do args[k] = v end
				deck.actions.dispatch(deck.act("subagent_profile_set", args))
			else
				args.op, args.name, args.expected_version = "update", x.name, x.version
				args.description, args.body = x.description, x.text
				deck.actions.dispatch(deck.act("skill_write", args))
			end
		end,
		leave = function(st, a)
			if a.dirty then st.confirm, st.close = a.seq, a.close; return end
			st.closed, st.submitted, st.confirm, st.saving, st.changes = a.seq, nil, nil, nil, nil
			if a.close then deck.actions.dispatch(deck.act("set_focus", {widget = ""})) end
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
