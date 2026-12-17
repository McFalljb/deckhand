-- Recent IDE roots are local to the Mac. Paired views may have labels but
-- never a usable path. The core checks the caller again for every command.
local k = ui.kit

local function menu(folder, path)
	local function item(action, label, disabled)
		local args = action == "add_project" and {cwd = path} or {path = path}
		return k.menu_item{key = action, label = label, disabled = disabled,
			on_press = not disabled and ui.intent("run", {act = deck.act(action, args)}) or nil}
	end
	return k.menu{key = "folder_menu", label = folder.label, w = 224, on_toggle = ui.intent("menu"),
		item("add_project", "Add as project", folder.missing),
		item("forget_workspace", "Remove from recents"),
		item("reveal_in_finder", "Reveal in Finder", folder.missing)}
end

return ui.component{
	id = "deckhand.folders",
	state = {schema = 1, defaults = {folded = false}, persist = {"folded"}},
	select = function(v)
		local ws = v.workspaces or {}
		return {recent = ws.recent_folders or {}, can_open = v.client.caps.local_window and ws.open_folder == true, host = ws.host or "Deckhand host"}
	end,
	render = function(p, st)
		if #p.recent == 0 then return ui.row{key = "empty", hidden = true} end
		local rows = {}
		if not st.folded then for _, folder in ipairs(p.recent) do
			local path = p.can_open and folder.path
			local parent = path and path:match("^(.+)/[^/]+$") or "/"
			local detail = not path and "Open at your Mac · " .. p.host or folder.missing and "Missing" or parent
			local more = path and ui.intent("menu", {id = folder.id}) or nil
			rows[#rows + 1] = ui.row{key = "folder:" .. folder.id, align = "center",
				k.list_row{key = "folder_open", icon = "folder", label = folder.label, secondary = detail,
					title_elide = "end", secondary_elide = path and "middle" or "end", disabled = not path,
					on_press = path and deck.act("open_workspace", {path = path}) or nil, on_context = more},
				more and k.icon_button{key = "folder_more", icon = "more", dense = true, label = "Actions for " .. folder.label, on_press = more} or false,
				path and st.menu == folder.id and menu(folder, path) or false}
		end end
		return ui.column{key = "folders", w = "100%", gap = 1,
			k.button{key = "folders_fold", intent = "quiet", justify = "start", dense = true, pad = {0, 8}, w = "100%",
				icon = st.folded and "chevron_right" or "chevron_down", label = "Folders", hide_label = true, tone = "muted", on_press = ui.intent("fold"),
				ui.text{key = "label", "Folders", w = "grow", size = "caption", fg = "text_secondary"},
				ui.text{key = "count", tostring(#p.recent), size = "caption", fg = "text_secondary", tabular = true}},
			table.unpack(rows)}
	end,
	intents = {
		fold = function(st) st.folded, st.menu = not st.folded, nil end,
		menu = function(st, a) st.menu = st.menu ~= a.id and a.id or nil end,
		run = function(st, a) st.menu = nil; deck.actions.dispatch(a.act) end,
	},
}
