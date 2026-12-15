package core

// One attached viewer: State owns its live viewport. The other viewports are parked
// here, not replicated or persisted. Only on first use do we copy the Mac's lists.
import "base:runtime"
import "core:strings"

Viewer_Runtime :: struct {
	files: Files_View,
	search: Ui_Search,
	changes: Changes_View,
	undo: Files_Undo_Stack,
	copies: Web_Copies,
	explorer_hash: u64,
	explorer_page: int,
	preview: struct {
		revision, watch, cache: u64,
		credentials: [32]u8, // fingerprint, not a copy of credential locations
		safe: [UI_VIEW_FILES_MAX]bool,
	},
}

// The arena allocator in Files_View points back at its arena; keep the address stable.
mac_runtime: Viewer_Runtime
viewer := &mac_runtime

Viewport :: struct {
	rt: ^Viewer_Runtime,
	layout: Layout,
	files: Files_State,
	focus: string,
	view: Sidebar_View,
	folded: [Sidebar_Fold]bool,
	expanded: [dynamic]string,
	filter: string,
	running, waiting, pinned: bool,
	used: u64,
	tabs: map[u64][2]u64, // parked only: session id -> Session/IDE return tabs
}

VIEWPORT_MAX :: 32
viewports: map[u64]Viewport
viewport_live, viewport_clock: u64

viewport_current :: proc() -> Viewport {
	s := &state.sidebar
	// Checkouts grant file-command roots. They belong to the shared project,
	// never to a parked viewport.
	files := state.files
	files.checkouts = nil
	return {rt = viewer, layout = state.layout, files = files, focus = state.focus_widget,
	        view = s.view, folded = s.folded, expanded = s.expanded, filter = s.filter,
	        running = s.only_running, waiting = s.only_waiting, pinned = s.only_pinned, used = viewport_clock}
}

viewport_mac :: proc() -> Viewport {
	if viewport_live == 0 do return viewport_current()
	return viewports[0]
}

// Registration can come from any device. Local folder history always
// belongs to the Mac, including when its viewport is parked.
viewport_mac_files :: proc() -> ^Files_State {
	if viewport_live == 0 do return &state.files
	mac := &viewports[0]
	return &mac.files
}

@(private = "file")
viewport_first :: proc(mac: Viewport) -> Viewport {
	copy_list :: proc(xs: [dynamic]string) -> (out: [dynamic]string) {
		for x in xs do append(&out, strings.clone(x))
		return
	}
	v := Viewport{rt = new(Viewer_Runtime), layout = mac.layout, view = mac.view, folded = mac.folded, expanded = copy_list(mac.expanded)}
	v.layout.panels, v.layout.collapsed = copy_list(mac.layout.panels), copy_list(mac.layout.collapsed)
	for id, tabs in mac.tabs do v.tabs[id] = tabs
	// Recent and missing folders, standalone and back_session are never cloned to a browser.
	v.files.hide_ignored = mac.files.hide_ignored
	for f in mac.files.expanded do append(&v.files.expanded, Files_Root{strings.clone(f.root), copy_list(f.dirs)})
	return v
}

viewport_drop :: proc(key: u64) {
	if key == 0 || key not_in viewports do return
	context.allocator = runtime.heap_allocator()
	_, v := delete_key(&viewports, key)
	free_list :: proc(xs: [dynamic]string) {
		for x in xs do delete(x)
		delete(xs)
	}
	free_list(v.layout.panels)
	free_list(v.layout.collapsed)
	free_list(v.expanded)
	delete(v.filter)
	delete(v.files.filter)
	for f in v.files.expanded {
		delete(f.root)
		free_list(f.dirs)
	}
	delete(v.files.expanded)
	delete(v.tabs)
	files_view_free(&v.rt.files)
	ui_search_free(&v.rt.search)
	web_changes_clear(&v.rt.changes)
	files_undo_clear(&v.rt.undo, "")
	delete(v.rt.undo.ops)
	ui_web_copies_clear(&v.rt.copies)
	free(v.rt)
}

viewport_switch :: proc(key: u64) {
	if viewport_live == key do return
	context.allocator = runtime.heap_allocator()
	viewport_clock += 1
	parked := viewport_current()
	for &s in state.open_sessions do if s.session_tab != 0 || s.editor_tab != 0 {
		parked.tabs[s.id] = {s.session_tab, s.editor_tab}
	}
	viewports[viewport_live] = parked
	if key not_in viewports {
		if len(viewports) > VIEWPORT_MAX {
			oldest := u64(0)
			for k, v in viewports do if k != 0 && (oldest == 0 || v.used < viewports[oldest].used) do oldest = k
			viewport_drop(oldest)
		}
		viewports[key] = viewport_first(viewports[0])
	}
	_, v := delete_key(&viewports, key)
	viewport_live, viewer = key, v.rt
	v.files.checkouts = state.files.checkouts
	state.layout, state.files, state.focus_widget = v.layout, v.files, v.focus
	for &session in state.open_sessions {
		tabs := v.tabs[session.id]
		session.session_tab, session.editor_tab = tabs[0], tabs[1]
		if session.id == state.current_session do mirror_sync(&session)
	}
	delete(v.tabs)
	s := &state.sidebar
	s.view, s.folded, s.expanded, s.filter = v.view, v.folded, v.expanded, v.filter
	s.only_running, s.only_waiting, s.only_pinned = v.running, v.waiting, v.pinned
	// Recheck saved modal focus without reopening it or firing its entry actions.
	if v.focus != "" && !run_command(Set_Focus{v.focus}).ok do state.focus_widget = ""
	state.version += 1
	files_state_gen += 1
	assert(viewport_live not_in viewports && len(viewports) <= VIEWPORT_MAX)
}

viewport_stale :: proc(cmd: Command, c: Caller) -> bool {
	if c.web_device == viewport_live do return false
	// Only the native window submits these internal keyboard commands.
	if c.kind == .Internal {
		#partial switch _ in cmd {
		case Focus_Take, Focus_Release: return true
		}
	}
	if c.kind != .UI do return false
	#partial switch _ in cmd {
	case Copy_Path, Session_Info: return c.web
	case Next_Needing_You, Show_No_Session, Focus_Session, Focus_Tab, Open_Workspace, Forget_Workspace, Open_File, Markdown_Open, Show_File, Changes_Open,
	     Split_Pane, Focus_Pane, Zoom_Pane, Equalize_Panes, Set_Focus, Set_Layout, Set_Panel, Set_Panel_Collapsed, Set_Left_Tab, Set_Files_Filter,
	     Set_Files_Hide_Ignored, Files_Set_Root, Files_Expand, Files_Collapse_All, Files_Reveal,
	     Set_Sidebar_View, Set_Sidebar_Folded, Set_Row_Expanded, Set_Filter: return true
	}
	return false
}

viewport_check :: proc() {
	assert(viewport_live == web_device_key(window_link_web_device()))
	assert(viewport_live not_in viewports && len(viewports) <= VIEWPORT_MAX)
	if len(viewports) == 0 do return
	check :: proc(seen: ^map[rawptr]bool, v: Viewport) {
		one :: proc(seen: ^map[rawptr]bool, p: rawptr) {
			if p == nil do return
			assert(p not_in seen^)
			seen^[p] = true
		}
		one(seen, v.rt)
		one(seen, raw_data(v.layout.panels))
		one(seen, raw_data(v.layout.collapsed))
		one(seen, raw_data(v.expanded))
		one(seen, raw_data(v.files.recent_folders))
		one(seen, raw_data(v.files.missing_folders))
		one(seen, raw_data(v.files.expanded))
		assert(len(v.files.checkouts) == 0)
		for f in v.files.expanded do one(seen, raw_data(f.dirs))
	}
	seen := make(map[rawptr]bool, context.temp_allocator)
	check(&seen, viewport_current())
	for _, v in viewports do check(&seen, v)
}
