package core

import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

// The workspace is the Mac's even if a browser was the last writer when we quit.
@(test)
viewport_persist :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	persist_init(tk_dir(t, "viewport"))
	state.layout.left_tab = .Jobs
	state.focus_widget = "fleet"
	state.sidebar.filter = strings.clone("mac")
	state.files.filter = strings.clone("mac")
	append(&state.layout.panels, strings.clone("one"))
	fr := Files_Root{root = strings.clone("/p")}
	append(&fr.dirs, strings.clone("src"))
	append(&state.files.expanded, fr)
	fds: [2]posix.FD
	assert(posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK)
	defer posix.close(fds[1])
	assert(core_attach_window_sock(fds[0], nil, {}, web = true, web_device = "device"))
	defer core_detach_window()
	browser := Caller{kind = .UI, web = true, web_device = web_device_key("device")}
	testing.expect_value(t, state.layout.left_tab, Left_Tab.Jobs)
	testing.expect(t, state.focus_widget == "" && state.files.filter == "" && state.sidebar.filter == "")
	testing.expect(t, run_command(Set_Left_Tab{tab = .Files}, browser).ok)
	testing.expect_value(t, state.layout.left_tab, Left_Tab.Files)
	state.files.expanded[0].dirs[0] = strings.clone("other")
	persist_save()
	data, err := os.read_entire_file(persist.path, context.temp_allocator)
	testing.expect(t, err == nil && json_path(string(data), "layout.left_tab") == "jobs" && strings.contains(string(data), `"src"`), "only the Mac's viewport on disk")
	assert(run_command(Set_Files_Filter{text = "app"}, browser).ok)
	assert(run_command(Set_Left_Tab{tab = .Project_Settings}, browser).ok)
	testing.expect_value(t, state.files.filter, "app")
	core_detach_window()
	testing.expect_value(t, state.files.filter, "mac")
	testing.expect_value(t, state.layout.left_tab, Left_Tab.Jobs)
	testing.expect_value(t, state.focus_widget, "fleet")
	testing.expect_value(t, state.files.expanded[0].dirs[0], "src")
}

// Warm projection costs, same 500-entry checkout for the selector and its explorer alone.
@(test)
viewport_projection :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	defer files_test_cleanup()
	root := tk_dir(t, "project-view")
	for i in 0 ..< UI_VIEW_FILES_MAX do assert(tk_write(fmt.tprintf("%s/row-%d.txt", root, i)))
	tk_shell_session(root)
	state.layout.left_tab = .Files
	cp := Ui_Control_Plane{explorer = true}
	ui_view_json(&state, "files", {web = true}, &cp)
	viewport_wait_files(t, root)
	for web in ([]bool{false, true}) {
		limit := (FILES_ROWS_MAX - 1) / UI_VIEW_EXPLORER_PAGE_MAX
		args := make(json.Object, context.temp_allocator)
		args["page"] = json.Integer(limit)
		page_no := 0
		testing.expect(t, ui_native_page(args, &page_no, web) == "" && page_no == limit)
		args["page"] = json.Integer(limit + 1)
		testing.expect(t, ui_native_page(args, &page_no, web) != "" && page_no == limit)
		seen := make(map[string]bool, context.temp_allocator)
		for count, page in ([]int{200, 200, 100}) {
			cp.explorer_page = page
			text, _ := ui_view_json(&state, "files", {web = web}, &cp)
			v, _ := json.parse_string(text, parse_integers = true, allocator = context.temp_allocator)
			o := v.(json.Object)
			testing.expect_value(t, int(o["page"].(json.Integer)), page)
			testing.expect_value(t, int(o["pages"].(json.Integer)), 3)
			rows := o["visible"].(json.Array)
			testing.expect_value(t, len(rows), count)
			testing.expect(t, len(o["entries"].(json.Array)) == 0)
			paths := make([]string, len(rows), context.temp_allocator)
			for row, i in rows {
				name := string(row.(json.Object)["name"].(json.String))
				seen[name] = true
				paths[i] = fmt.tprintf("%s/%s", root, name)
			}
			testing.expect(t, files_batch_paths(root, paths, page, web))
			testing.expect(t, !files_batch_paths(root, paths, (page+1)%3, web))
		}
		testing.expect(t, len(seen) == 500 && seen["row-499.txt"], "every file appears once")
	}
	cp.explorer_page = 0
	builds := viewer.files.builds
	for label in ([]string{"files", "explorer", "preview"}) {
		if label == "preview" {
			state.focus_widget = "palette"
			fs_project_files(root)
			viewport_wait_files(t, root)
			local_view, _ := ui_view_json(&state, "files", {}, &cp)
			v, _ := json.parse_string(local_view, allocator = context.temp_allocator)
			testing.expect_value(t, len(v.(json.Object)["entries"].(json.Array)), UI_VIEW_FILES_MAX)
			ui_view_json(&state, "files", {web = true}, &cp)
		}
		start := thread_cpu_now()
		for i in 0 ..< 10 {
			if label != "explorer" {
				ui_view_json(&state, "files", {web = true}, &cp)
			} else {
				b := strings.builder_make(context.temp_allocator)
				uv_explorer(&b, root, 0, web = true)
			}
		}
		perf_expect(t, fmt.tprintf("viewport %s x10", label), thread_cpu_since(start), 50 * time.Millisecond, PERF_GATE_USER)
	}
	testing.expect_value(t, viewer.files.builds, builds)
}

// Swap a memory link the way the socket attach/detach paths do. No network or process.
@(private)
viewport_test_device :: proc(device: string) {
	l := window_link_for_test()
	delete(l.web_device)
	l.web, l.web_device = device != "", strings.clone(device)
	viewport_switch(web_device_key(device))
}

// All 15^4 traces, comparing the observable fields with a tiny per-device twin.
@(test)
viewport_histories :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	_, attached := core_attach_window(proc() {})
	assert(attached)
	defer core_detach_window()
	names := [3]string{"", "A", "B"}
	stale, restored := 0, 0
	for trace in 0 ..< 15*15*15*15 {
		viewport_test_device("")
		for name in names[1:] do viewport_drop(web_device_key(name))
		state.layout = {}
		twin: [3]struct {seen: bool, files, right: bool}
		twin[0].seen = true
		live, seq := 0, trace
		for step in 0 ..< 4 {
			who, op := seq%3, seq/3%5
			seq /= 15
			caller := Caller{kind = .UI, web = who != 0, web_device = web_device_key(names[who])}
			switch op {
			case 0:
				if !twin[who].seen do twin[who] = twin[0]
				else if who != live do restored += 1
				live = who
				viewport_test_device(names[live])
			case 1:
				if who == live {
					live = 0
					viewport_test_device("")
				}
			case 2:
				if who == live do twin[who].files = true
				run_command(Set_Left_Tab{tab = .Files}, caller)
			case 3:
				if who == live do twin[who].right = true
				run_command(Set_Layout{right_open = true}, caller)
			case 4:
				if who != live {
					stale += 1
					run_command(Set_Layout{right_open = !twin[live].right}, caller)
				}
			}
			viewport_check()
			if !testing.expectf(t, (state.layout.left_tab == .Files) == twin[live].files && state.layout.right_open == twin[live].right, "trace %d step %d viewer %d", trace, step, live) do return
		}
	}
	testing.expect(t, stale > 0 && restored > 0)
}

@(test)
viewport_departed_commands :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	_, attached := core_attach_window(proc() {})
	assert(attached)
	defer core_detach_window()
	tk_shell_session(tk_dir(t, "departed"))
	state.layout.left_tab = .Jobs
	viewport_test_device("phone")
	phone := Caller{kind = .UI, web = true, web_device = viewport_live}
	inbox_submit(Show_No_Session{}, phone)
	inbox_submit(Focus_Session{session = 10}, phone)
	viewport_test_device("")
	inbox_drain()
	testing.expect_value(t, state.layout.left_tab, Left_Tab.Jobs)
	inbox_submit(Focus_Take{widget = "palette"}, {kind = .Internal})
	viewport_test_device("phone")
	inbox_drain()
	testing.expect_value(t, state.focus_widget, "")
	state.focus_widget = "fleet"
	viewport_test_device("")
	inbox_submit(Focus_Release{widget = "fleet"}, {kind = .Internal})
	viewport_test_device("phone")
	inbox_drain()
	testing.expect_value(t, state.focus_widget, "fleet")
}

@(test)
viewport_eviction :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	_, attached := core_attach_window(proc() {})
	assert(attached)
	defer core_detach_window()
	state.layout.left_tab = .Jobs
	for i in 0 ..< VIEWPORT_MAX {
		viewport_test_device(fmt.tprintf("device-%d", i))
		state.layout.left_tab = .Files
	}
	viewport_test_device("device-0") // protect the oldest by using it again
	viewport_test_device("overflow")
	testing.expect_value(t, len(viewports), VIEWPORT_MAX)
	viewport_test_device("device-0")
	testing.expect_value(t, state.layout.left_tab, Left_Tab.Files)
	viewport_test_device("device-1")
	testing.expect_value(t, state.layout.left_tab, Left_Tab.Jobs)
	viewport_test_device("")
	testing.expect_value(t, state.layout.left_tab, Left_Tab.Jobs)
	viewport_test_device("overflow")
	tk_reset()
	testing.expect(t, len(viewports) == 0 && viewport_live == 0 && viewer == &mac_runtime, "test reset drops every device")
}

// Session/IDE remember separate return tabs per viewer, not per position in
// open_sessions. A switch must not change the shared session or project.
@(test)
viewport_session_tabs :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	_, attached := core_attach_window(proc() {})
	assert(attached)
	defer core_detach_window()
	tk_shell_session(tk_dir(t, "tabs"))
	state.layout.left_tab = .Project_Settings
	state.open_sessions[0].session_tab, state.open_sessions[0].editor_tab = 11, 12
	viewport_test_device("A")
	testing.expect_value(t, state.layout.left_tab, Left_Tab.Project_Settings)
	testing.expect_value(t, state.open_sessions[0].session_tab, 11)
	testing.expect_value(t, state.open_sessions[0].editor_tab, 12)
	state.open_sessions[0].session_tab, state.open_sessions[0].editor_tab = 13, 14
	state.layout.left_tab = .Files
	viewport_test_device("B")
	testing.expect_value(t, state.open_sessions[0].session_tab, 11)
	testing.expect_value(t, state.open_sessions[0].editor_tab, 12)
	viewport_test_device("A")
	testing.expect_value(t, state.layout.left_tab, Left_Tab.Files)
	testing.expect_value(t, state.open_sessions[0].session_tab, 13)
	testing.expect_value(t, state.open_sessions[0].editor_tab, 14)
	viewport_test_device("")
	testing.expect_value(t, state.layout.left_tab, Left_Tab.Project_Settings)
	testing.expect_value(t, state.open_sessions[0].session_tab, 11)
	testing.expect_value(t, state.open_sessions[0].editor_tab, 12)
	testing.expect_value(t, state.current_session, 10)
	testing.expect_value(t, state.selected_project, 1)
}

// A parked standalone folder must not turn into a handle for the last selected
// project. The wire still carries documents in a registered project below it.
@(test)
viewport_local_workspace :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	_, attached := core_attach_window(proc() {})
	assert(attached)
	defer core_detach_window()
	root := tk_dir(t, "local-workspace")
	project := fmt.tprintf("%s/registered", root)
	assert(os.make_directory(project) == nil)
	tk_shell_session(project)
	state.current_session = 0
	state.files.standalone, state.files.back_session = true, 10
	append(&state.files.recent_folders, strings.clone(root))
	for path, i in ([]string{fmt.tprintf("%s/private.txt", root), fmt.tprintf("%s/project.txt", project)}) {
		append(&state.docs, Doc_Row{id = Doc_Id(i+1), path = path})
		append(&state.docs_recoverable, Doc_Recoverable{path = path})
	}
	viewport_test_device("phone")
	testing.expect(t, !state.files.standalone && state.files.back_session == 0 && len(state.files.recent_folders) == 0)
	testing.expect_value(t, ui_web_files_root(), "")
	status, _ := ui_view_json(&state, "status", {web = true})
	testing.expect_value(t, json_path(status, "workspace_at_mac"), "true")
	for section in state_sections(&state) do if section[0] == "docs" {
		testing.expect(t, !strings.contains(section[1], "private.txt") && strings.count(section[1], "project.txt") == 2)
	}
	docs, _ := ui_view_json(&state, "docs", {web = true})
	testing.expect(t, !strings.contains(docs, "private.txt") && strings.contains(docs, "project.txt") && json_path(docs, "recoverable") == "1")
	viewport_test_device("")
	testing.expect_value(t, files_workspace(&state), root)
	testing.expect_value(t, state.files.back_session, 10)
	for cmd in ([]Command{Select_Project{project_id = 1}, Focus_Session{session = 10}, Show_No_Session{}}) {
		state.current_session = 0
		state.files.standalone = true
		viewport_test_device("phone")
		state.layout.left_tab = .Files
		r := run_command(cmd, {kind = .UI, web = true, web_device = viewport_live})
		testing.expectf(t, r.ok && !viewport_mac_files().standalone, "%s leaves the Mac workspace: %s", command_type(cmd), r.error)
		testing.expect_value(t, ui_web_files_root(), project)
		viewport_test_device("")
	}
	state.files.standalone = true
	// Registration while the Mac is parked must reconcile the Mac's MRU,
	// not the browser's Files state, including missing descendants.
	remember_workspace(fmt.tprintf("%s/offline", root), missing = true)
	remember_workspace(root)
	viewport_test_device("phone")
	r := run_command(Add_Project{cwd = root}, {kind = .Internal})
	testing.expect(t, r.ok, r.error)
	testing.expect(t, !state.files.standalone && len(state.files.recent_folders) == 0 && state.files.back_session == 0)
	viewport_test_device("")
	testing.expect(t, !state.files.standalone && len(state.files.recent_folders) == 0 && len(state.files.missing_folders) == 0)
	testing.expect_value(t, state.files.back_session, 10)
}

@(test)
viewport_find_files :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	defer files_test_cleanup()
	agent := tk_dir(t, "agent")
	tk_env(t, "PI_CODING_AGENT_DIR", agent)
	root := tk_dir(t, "find-view")
	tk_shell_session(root)
	needle := fmt.tprintf("%s/deep/needle.txt", root)
	assert(tk_write(needle))
	assert(tk_write(fmt.tprintf("%s/deep/settings.json", root)))
	assert(tk_write(fmt.tprintf("%s/cfg/.credentials.json", root), "{}"))
	assert(tk_write(fmt.tprintf("%s/cfg/settings.json", root), "{}"))
	desc := describe_command_json(command_spec("find_files")^)
	testing.expect_value(t, json_path(desc, "result_schema.properties.data.properties.loading.type"), "boolean")
	testing.expect(t, strings.contains(json_path(desc, "does"), "loading"))
	testing.expect(t, strings.contains(command_spec("set_files_hide_ignored").does, "device"))
	before := fs_stats.list_runs_sync
	find := Find_Files{root = root, query = "needle"}
	for web in ([]bool{true, false}) {
		r := run_command(find, {kind = .UI, web = web})
		testing.expect(t, r.ok && json_path(r.data, "loading") == "true", "UI cold cache is nonblocking")
		testing.expect_value(t, fs_stats.list_runs_sync, before)
	}
	r := run_command(find, {kind = .Script})
	testing.expect(t, r.ok && strings.contains(r.data, "deep/needle.txt"), "scripts get a complete answer")
	for _ in 0 ..< 500 {
		inbox_drain()
		if !fs_list_loading(root) do break
		time.sleep(time.Millisecond)
	}
	state.focus_widget = "palette"
	state.version += 1
	view, _ := ui_view_json(&state, "files", {web = true}, &Ui_Control_Plane{explorer = true})
	testing.expect(t, !strings.contains(view, "cfg/settings.json"), "preview also excludes files inside a protected folder")
	testing.expect(t, strings.contains(view, `"rel":"deep/needle.txt"`) && !strings.contains(view, root), "blank preview includes deep paths without absolute names")
	// A fixture inode can become private without changing the project index.
	alias := fmt.tprintf("%s/auth.json", agent)
	assert(posix.link(strings.clone_to_cstring(needle, context.temp_allocator), strings.clone_to_cstring(alias, context.temp_allocator)) == .OK)
	view, _ = ui_view_json(&state, "files", {web = true})
	testing.expect(t, !strings.contains(view, "needle.txt") && strings.contains(view, "deep/settings.json"), "credential snapshot invalidates only unsafe names")
	assert(os.remove(alias) == nil)
	nested := fmt.tprintf("%s/deep/.credentials.json", root)
	assert(tk_write(nested, "{}"))
	fs_model_changed(nested, u32(0))
	view, _ = ui_view_json(&state, "files", {web = true})
	testing.expect(t, !strings.contains(view, "deep/settings.json"), "watch invalidates a nested folder's cached verdict before the index refresh")
	// A watcher can invalidate the safety of a checkout without a State change.
	marker := fmt.tprintf("%s/.credentials.json", root)
	assert(tk_write(marker, "{}"))
	fs_model_changed(marker, u32(0))
	view, _ = ui_view_json(&state, "files", {web = true})
	testing.expect(t, !strings.contains(view, `"root":`) && !strings.contains(view, "needle.txt"), "new credential place hides handles and names immediately")
}

// Only a worker completion via the inbox may populate the cache. A different
// directory's invalidation must not discard this answer, even during churn.
@(test)
viewport_listing :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	defer files_test_cleanup()
	root := tk_dir(t, "listing")
	tk_shell_session(root)
	assert(tk_write(fmt.tprintf("%s/child/one", root)))
	child := fmt.tprintf("%s/child", root)
	files_dir(child, false)
	d := files_dir(root, false, true)
	files_path_changed(fmt.tprintf("%s/one", child))
	viewport_wait_files(t, root)
	if !testing.expect(t, !d.stale && len(d.entries) == 1, "unrelated watcher event keeps the in-flight root listing") do return
	files_path_changed(root)
	files_dir(root, false, true)
	files_path_changed(fmt.tprintf("%s/two", root))
	viewport_wait_files(t, root)
	testing.expect(t, d.stale, "change in this folder discards in-flight result")
	files_dir(root, false, true)
	files_refresh()
	replacement := files_dir(root, false, true)
	viewport_wait_files(t, root)
	testing.expect(t, replacement.stale, "refresh cannot resurrect a replaced listing")
	files_dir(root, false, true)
	viewport_wait_files(t, root)
	testing.expect(t, !replacement.stale, "retry after refresh")
}

@(private)
viewport_wait_files :: proc(t: ^testing.T, root: string) {
	for _ in 0 ..< 1000 {
		inbox_drain()
		if files_listing == nil && !fs_list_loading(root) do return
		time.sleep(5*time.Millisecond)
	}
	testing.expect(t, false, "directory and file lists arrived")
}

// A keystroke left in a disconnected browser must not dismiss this viewer's
// palette, reveal Sessions behind Files, or change the shared tab selection.
@(test)
viewport_attention_keys :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	_, attached := core_attach_window(proc() {})
	assert(attached)
	defer core_detach_window()
	tk_shell_session(tk_dir(t, "attention"))
	state.open_sessions[0].tabs[0].prog.state = .Blocked
	state.layout.left_tab = .Files
	state.focus_widget = "palette"
	viewport_test_device("A")
	a := Caller{kind = .UI, web = true, web_device = web_device_key("A")}
	testing.expect(t, run_command(Set_Focus{"palette:open_file"}, a).ok)
	viewport_test_device("")
	for cmd in ([]Command{Next_Needing_You{}, Focus_Session{session = 10}, Focus_Tab{tab_id = 11}, Set_Focus{""}}) {
		testing.expect(t, !run_command(cmd, a).ok, command_type(cmd))
		testing.expect_value(t, state.layout.left_tab, Left_Tab.Files)
		testing.expect_value(t, state.focus_widget, "palette")
	}
	viewport_test_device("A")
	testing.expect_value(t, state.focus_widget, "palette:open_file")
	right := state.layout.right_open
	testing.expect(t, run_command(Set_Focus{"inspector"}, a).ok)
	testing.expect(t, !run_command(Set_Focus{"inspector:unknown"}, a).ok)
	testing.expect_value(t, state.focus_widget, "inspector")
	viewport_test_device("")
	testing.expect_value(t, state.focus_widget, "palette")
	testing.expect(t, !run_command(Set_Focus{"inspector"}, Caller{kind = .Control}).ok)
	viewport_test_device("A")
	testing.expect_value(t, state.focus_widget, "inspector")
	testing.expect_value(t, state.layout.right_open, right)
	testing.expect(t, run_command(Set_Focus{""}, a).ok && run_command(Next_Needing_You{}, a).ok)
	testing.expect_value(t, state.layout.left_tab, Left_Tab.Sessions)
	viewport_test_device("")
	testing.expect_value(t, state.layout.left_tab, Left_Tab.Files)
	testing.expect_value(t, state.focus_widget, "palette")
}

// A foreground file belongs to the IDE. A second device can use Session
// without taking that file (or the split containing it) out of the IDE.
@(test)
viewport_ide_panes :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	_, attached := core_attach_window(proc() {})
	assert(attached)
	defer core_detach_window()
	root := tk_dir(t, "ide-panes")
	tk_shell_session(root)
	s := cur()
	session_panes_init(s)
	terminal := s.tabs[0].id
	left := s.focused_pane
	ui := Caller{kind = .UI}
	viewport_test_device("phone")
	phone := Caller{kind = .UI, web = true, web_device = viewport_live}
	ids: [2]u64
	for &id, i in ids {
		path := fmt.tprintf("%s/test%d.txt", root, i)
		assert(tk_write(path, "hello"))
		r := run_command(Show_File{path = path}, phone)
		if !testing.expect(t, r.ok, r.error) do return
		id = r.created_id
	}
	testing.expect_value(t, state.layout.left_tab, Left_Tab.Files)
	testing.expect_value(t, len(pane_strip(s, session_pane(s, left))), 1)
	r := run_command(Split_Pane{tab_id = ids[1], direction = .Right}, phone)
	if !testing.expect(t, r.ok, r.error) do return
	testing.expect(t, !run_command(Move_Tab{tab_id = ids[0], pane = left}, phone).ok)
	before := session_state_json(terminal)
	testing.expect_value(t, json_path(before, "open_sessions.0.active_tab"), fmt.tprintf("%d", terminal))
	testing.expect_value(t, json_path(before, "open_sessions.0.ide.active_tab"), fmt.tprintf("%d", ids[1]))
	viewport_test_device("")
	after := session_state_json(terminal)
	// Both layouts are stable, but on_screen describes the viewer's canvas.
	testing.expect_value(t, json_path(before, "open_sessions.0.tabs.0.on_screen"), "false")
	testing.expect_value(t, json_path(after, "open_sessions.0.tabs.0.on_screen"), "true")
	testing.expect_value(t, json_path(before, "open_sessions.0.tabs.2.on_screen"), "true")
	testing.expect_value(t, json_path(after, "open_sessions.0.tabs.2.on_screen"), "false")
	for path in ([]string{"open_sessions.0.active_tab", "open_sessions.0.focused_pane", "open_sessions.0.ide.active_tab", "open_sessions.0.ide.layout.split", "focus.tab_id"}) {
		testing.expect_value(t, json_path(after, path), json_path(before, path))
	}
	testing.expect_value(t, state.layout.left_tab, Left_Tab.Sessions)
	testing.expect_value(t, session_focused_id(s), terminal)
	testing.expect(t, run_command(Focus_Tab{tab_id = terminal}, ui).ok)
	viewport_test_device("phone")
	testing.expect_value(t, session_focused_id(s), ids[1])
	testing.expect_value(t, session_focused_pane(s).id, r.created_id)
	state.settings.confirm_close[.Editor] = .Never
	for id in ids do testing.expect(t, run_command(Close_Tab{tab_id = id}, phone).ok)
	testing.expect_value(t, session_focused_id(s), 0)
	testing.expect_value(t, state.layout.left_tab, Left_Tab.Files)
	viewport_test_device("")
	testing.expect_value(t, session_focused_id(s), terminal)
	testing.expect_value(t, session_check(s), "")
}

@(test)
viewport_files_session_selection :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	root := tk_dir(t, "files-selection")
	append(&state.projects, Project{id = 1, cwd = root})
	s := tr_session(10, "files", "101:editor", "102:editor")
	s.agent, s.project_id = .Files, 1
	for &tab, i in s.tabs do tab.kind = Editor_Tab{path = fmt.tprintf("%s/data%d", root, i)}
	state.current_session = s.id
	ui := Caller{kind = .UI}
	assert(run_command(Focus_Tab{tab_id = 102}, ui).ok)
	assert(run_command(Set_Left_Tab{tab = .Sessions}, ui).ok)
	testing.expect_value(t, s.active_tab, 102)
	testing.expect_value(t, session_focused_id(s), 102)
	testing.expect_value(t, json_path(workspace_json(), "files_sessions.0.active_tab"), "1")
	status, _ := ui_view_json(&state, "status", {})
	testing.expect_value(t, json_path(status, "left_tab"), "files")
}

@(test)
viewport_files_atlas :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	s := tr_session(10, "files", "101:editor")
	s.agent = .Files
	state.current_session = s.id
	ui := Caller{kind = .UI}
	assert(run_command(Set_Left_Tab{tab = .Files}, ui).ok)
	assert(run_command(Set_Focus{"atlas"}, ui).ok)
	testing.expect_value(t, state.layout.left_tab, Left_Tab.Sessions)
	view, _ := ui_view_json(&state, "sessions", {})
	testing.expect_value(t, json_path(view, "global_view"), "true")
	assert(run_command(Set_Focus{""}, ui).ok)
	testing.expect_value(t, state.layout.left_tab, Left_Tab.Files)
	testing.expect_value(t, s.active_tab, 101)
}

@(test)
viewport_browser_on_screen :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	s := tr_session(10, "browser", "101:pi.idle", "102:editor")
	state.current_session = s.id
	pane_add_tab(s, Tab{id = 103, kind = Browser_Tab{}, status = .Running})
	ui := Caller{kind = .UI}
	assert(run_command(Focus_Tab{tab_id = 103}, ui).ok)
	for mode in ([]Left_Tab{.Sessions, .Files, .Sessions}) {
		assert(run_command(Set_Left_Tab{tab = mode}, ui).ok)
		testing.expect_value(t, tab_on_screen(103), mode == .Sessions)
		testing.expect_value(t, json_path(state_json(), "open_sessions.0.tabs.2.on_screen"), tab_on_screen(103) ? "true" : "false")
	}
}
