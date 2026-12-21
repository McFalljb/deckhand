package main

// The Files tab through the command layer: the tree model (lazy listings,
// folders first in natural order, expand/collapse, ignored and dotfiles,
// git codes), virtualisation bounds, preview tabs, and file commands seen
// by the tree (rename, delete with confirmation, outside changes). No
// window: the session is made by hand, as in editor_test.odin.

import "base:runtime"
import "core:fmt"
import "core:encoding/json"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:testing"
import "core:time"
import "core"

// A clean State with one open session in a fresh temp folder that is also a
// project. Returns the folder (real path).
@(private = "file")
fsetup :: proc() -> string {
	context.allocator = runtime.heap_allocator()
	ids := make([dynamic]u64, context.temp_allocator)
	for id, _ in editors do append(&ids, id)
	for id in ids do editor_drop(id)
	context.allocator = tk_window_reset()
	core.files_refresh()
	core.files_state_gen += 1
	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	made := fmt.tprintf("%s/deckhand-files-test-%d", strings.trim_right(tmp, "/"), time.now()._nsec)
	os.make_directory_all(made)
	dir := core.fs_real(made, context.allocator)
	ensure(strings.contains(dir, "/deckhand-files-test-") && os.is_directory(dir), "files tests: no temp folder")
	append(&state.projects, core.Project{id = core.new_id(), cwd = dir, label = "proj"})
	s := core.Open_Session{id = core.new_id(), pi_session_id = strings.clone("f-1"), project_id = state.projects[0].id, cwd = dir}
	append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi", status = .Exited})
	s.active_tab = s.tabs[0].id
	append(&state.open_sessions, s)
	state.current_session = s.id
	core.fs_trash_fn = proc(path: string) -> bool {return os.rename(path, fmt.tprintf("%s.trashed", path)) == nil}
	return dir
}

@(private = "file")
fwrite :: proc(dir, name, text: string) {
	p, _ := filepath.join({dir, name}, context.temp_allocator)
	os.make_directory_all(filepath.dir(p))
	_ = os.write_entire_file(p, transmute([]u8)text)
}

@(test)
files_preview_tabs :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "a.txt", "a\n")
	fwrite(dir, "b.txt", "b\n")
	fwrite(dir, "c.txt", "c\n")
	s := &state.open_sessions[0]
	preview :: proc(s: ^core.Open_Session, i: int) -> bool {return i < len(s.tabs) && s.tabs[i].kind.(core.Editor_Tab).preview}
	// a single click: a preview tab
	ra := core.run_command(core.Open_File{path = "a.txt", preview = true}, {kind = .UI})
	testing.expect(t, ra.ok, ra.error)
	testing.expect_value(t, len(s.tabs), 2)
	testing.expect(t, preview(s, 1))
	testing.expect_value(t, core.json_path(core.state_json(), "open_sessions.0.tabs.1.preview"), "true")
	// the next preview replaces it, in the same place
	rb := core.run_command(core.Open_File{path = "b.txt", preview = true}, {kind = .UI})
	testing.expect_value(t, len(s.tabs), 2)
	testing.expect_value(t, s.tabs[1].title, "b.txt")
	testing.expect_value(t, s.active_tab, rb.created_id)
	testing.expect(t, editor_of(ra.created_id) == nil)
	// a preview of a file already open only focuses it
	testing.expect_value(t, core.run_command(core.Open_File{path = "b.txt", preview = true}, {kind = .UI}).created_id, rb.created_id)
	// editing keeps it (editor_tick turns an edited preview into a tab)
	e := editor_of(rb.created_id)
	ed_insert(e, "x")
	client_test_facts() // the buffer's unsaved change, as the window reports it (client.odin)
	// as a window process with a separate core would: sent to the core, not run on its replica
	runs := core.replica_core_runs
	core.replica_process = true
	editor_keep_edited_previews()
	core.replica_process = false
	testing.expect_value(t, core.replica_core_runs, runs)
	testing.expect(t, preview(s, 1), "not kept on the replica")
	core.inbox_drain()
	testing.expect(t, !preview(s, 1))
	// now a preview opens beside it
	rc := core.run_command(core.Open_File{path = "c.txt", preview = true}, {kind = .UI})
	testing.expect_value(t, len(s.tabs), 3)
	testing.expect(t, preview(s, 2))
	// double-click / Enter (open for good) keeps the preview tab
	testing.expect_value(t, core.run_command(core.Open_File{path = "c.txt"}, {kind = .UI}).created_id, rc.created_id)
	testing.expect(t, !preview(s, 2))
	// keep_tab
	rd := core.run_command(core.Open_File{path = "a.txt", preview = true}, {kind = .UI})
	testing.expect(t, preview(s, 3))
	testing.expect(t, core.run_command(core.Keep_Tab{tab_id = rd.created_id}, {kind = .Script}).ok)
	testing.expect(t, !preview(s, 3))
	testing.expect_value(t, core.run_command(core.Keep_Tab{tab_id = s.tabs[0].id}, {kind = .Script}).error, "no such editor tab")
}

// Keep_Tab for edited previews, per tab (#116): two at once are each sent once, not every frame;
// one still a preview after KEEP_RESEND (the send was lost: a separate core was down) is sent
// again; a kept one is forgotten, so a later preview with its id would be sent at once.
@(test)
files_keep_previews_per_tab :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	keep_previews_due({}, time.tick_now()) // nothing remembered from another test
	ids :: proc(a: []u64) -> string {return fmt.tprint(a)}
	t0 := time.tick_now()
	testing.expect_value(t, ids(keep_previews_due({7, 9}, t0)), "[7, 9]")
	for i in 1 ..< 5 do testing.expect_value(t, ids(keep_previews_due({7, 9}, time.tick_add(t0, time.Duration(i) * 100 * time.Millisecond))), "[]")
	// 9 was kept; 7's send was lost: past KEEP_RESEND, 7 again
	testing.expect_value(t, ids(keep_previews_due({7}, time.tick_add(t0, KEEP_RESEND))), "[7]")
	testing.expect_value(t, ids(keep_previews_due({7}, time.tick_add(t0, KEEP_RESEND + 100 * time.Millisecond))), "[]")
	testing.expect_value(t, ids(keep_previews_due({7, 9}, time.tick_add(t0, KEEP_RESEND + 200 * time.Millisecond))), "[9]")
	keep_previews_due({}, t0)
}

@(private = "file")
copied_text: string

// A row resolves in the displayed tree, not against the session's active file.
// Undo must use the actual completed path and never re-stamp an edited copy.
@(test)
explorer_row_actions :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	defer toast_clear()
	state.layout.left_tab = .Files
	core.session_panes_init(core.cur())
	fwrite(dir, "folder/a.txt", "a")
	assert(core.run_command(core.Files_Expand{path = "folder", expanded = true}, {kind = .Script}).ok)
	file := fmt.tprintf("%s/folder/a.txt", dir)
	testing.expect(t, core.files_batch_paths(dir, {file}, 0) && !core.files_batch_paths(dir, {file, file}, 0), "one visible row, never repeated")
	b: UI_Host_Bridge
	old := ui_bridge_live
	ui_bridge_live = &b
	defer ui_bridge_live = old
	ok := ui_bridge_init(&b, {ui_dir = #directory + "/../ui", run = proc(cmd: core.Command) -> core.Result {
		#partial switch x in cmd {
		case core.Send_Text:
			assert(x.generated && x.tab_id == core.session_work_tab(core.cur()).id)
			return core.fail(x.text) // intercept before the terminal
		case core.New_Shell_Tab:
			assert(x.cwd == fmt.tprintf("%s/folder", core.cur().cwd) && x.session == state.current_session)
			return core.fail("shell intercepted")
		case core.Open_File: return core.run_command(core.Show_File{path = x.path}, {kind = .UI})
		}
		return core.run_command(cmd, {kind = .UI})
	}})
	if !testing.expect(t, ok) do return
	defer ui_bridge_destroy(&b)
	args := make(json.Object, context.temp_allocator)
	args["path"] = json.String(file)
	{
		args := make(json.Object, context.temp_allocator)
		tab := core.session_work_tab(core.cur())
		before := tab^
		defer tab^ = before
		paths := make(json.Array, context.temp_allocator)
		append(&paths, json.String(file), json.String(filepath.dir(file)))
		args["paths"] = paths
		args["tab_id"] = json.Integer(tab.id)
		testing.expect(t, ui_bridge_native(&b, "explorer_insert", args) != "", "no exited prompt")
		tab.status, tab.has_term = .Running, true
		testing.expect_value(t, ui_bridge_native(&b, "explorer_insert", args), fmt.tprintf("'%s' '%s/folder' ", file, dir))
		args["relative"] = json.Boolean(true)
		for kind in ([]core.Tab_Kind{core.Pi_Tab{}, core.Agent_Tab{}, core.Agent_Tab{harness = .Codex}, core.Shell_Tab{}}) {
			tab.kind = kind
			_, shell := kind.(core.Shell_Tab)
			testing.expect_value(t, ui_bridge_native(&b, "explorer_insert", args), shell ? "'folder/a.txt' 'folder' " : "folder/a.txt folder ")
		}
		args["tab_id"] = json.Integer(0)
		testing.expect_value(t, ui_bridge_native(&b, "explorer_insert", args), "Focus a local terminal or agent again")
	}
	testing.expect_value(t, ui_bridge_native(&b, "explorer_open_terminal", args), "shell intercepted")
	// A checkout override must not open a terminal in the owning session.
	session := core.cur()
	old_cwd := session.cwd
	session.cwd = filepath.dir(dir)
	core.files_checkout_set(session.cwd, dir)
	testing.expect(t, ui_bridge_native(&b, "explorer_open_terminal", args) != "shell intercepted", "sibling checkout cannot launch a terminal")
	core.files_checkout_drop(0)
	session.cwd = old_cwd
	fwrite(dir, "first.txt", "first")
	assert(core.run_command(core.Show_File{path = "first.txt"}, {kind = .UI}).ok)
	testing.expect_value(t, ui_bridge_native(&b, "explorer_open_side", args), "")
	testing.expect(t, len(core.cur().ide.panes) == 2 && len(core.cur().panes) == 1 && len(core.cur().tabs) == 3, "show the file on the right")
	state.layout.left_tab = .Files
	for &tab in core.cur().tabs do if et, is := &tab.kind.(core.Editor_Tab); is do et.preview = true
	view, _ := core.ui_view_json(state, "files", {}, &core.Ui_Control_Plane{explorer = true})
	testing.expect(t, core.json_path(view, "visible.1.preview_tab") == fmt.tprintf("%d", core.cur().active_tab) && core.json_path(view, "visible.0.preview_tab") == "<missing>", "only the matching preview has a handle")
	name := fmt.tprintf("%s/new", dir)
	to := fmt.tprintf("%s/renamed", dir)
	for cmd in ([]core.Command{core.Create_Dir{path = name}, core.Rename_Path{from = name, to = to}}) {
		ok, why := ui_bridge_dispatch(&b, {route = .Command, kind = .Core, trust = .Bundled, event = .Press, action_id = core.command_type(cmd), args = core.command_wire_json(cmd)})
		testing.expect(t, ok, why)
	}
	if !testing.expect_value(t, len(b.explorer_undo.ops), 2) do return
	testing.expect(t, b.explorer_undo.ops[0].kind == .Create && b.explorer_undo.ops[1].kind == .Move)
	args["serial"] = json.Integer(b.explorer_undo.ops[1].serial)
	testing.expect_value(t, ui_bridge_native(&b, "explorer_undo", args), "")
	testing.expect(t, os.is_dir(name) && !os.exists(to))
	fwrite(dir, "new/changed", "kept")
	args["serial"] = json.Integer(b.explorer_undo.ops[0].serial)
	testing.expect(t, ui_bridge_native(&b, "explorer_undo", args) != "" && os.is_dir(name), "never remove a non-empty new directory")
	// One drag is one undo record, even when it moves several rows.
	fwrite(dir, "one", "one")
	fwrite(dir, "two", "two")
	core.files_refresh()
	paths := make(json.Array, context.temp_allocator)
	for name in ([]string{"one", "two"}) do append(&paths, json.String(fmt.tprintf("%s/%s", dir, name)))
	args["paths"] = paths
	args["dir"] = json.String(fmt.tprintf("%s/folder", dir))
	testing.expect_value(t, ui_bridge_native(&b, "explorer_move", args), "")
	if !testing.expect(t, len(b.explorer_undo.ops) == 1 && len(b.explorer_undo.ops[0].items) == 2) do return
	for path in paths do testing.expect(t, !os.exists(string(path.(json.String))))
	args["serial"] = json.Integer(b.explorer_undo.ops[0].serial)
	testing.expect_value(t, ui_bridge_native(&b, "explorer_undo", args), "")
	for path in paths do testing.expect(t, os.exists(string(path.(json.String))))
	// Two Finder sources with the same name: the first is uniquely named by
	// the worker. Only its own Finished event can advance the copy queue.
	args["dir"] = json.String(dir)
	clear(&paths)
	append(&paths, json.String("/outside/a"), json.String("/else/a"))
	args["paths"] = paths
	testing.expect_value(t, ui_bridge_native(&b, "explorer_import", args), "")
	if !testing.expect_value(t, len(b.copies.items), 2) do return
	for it in b.copies.items do testing.expect(t, it.unique && it.to == fmt.tprintf("%s/a", dir))
	b.copies.request = 31
	fwrite(dir, "a copy", "first")
	result := core.Result{ok = true, data = fmt.tprintf(`{{"path":"%s/a copy"}}`, dir)}
	ui_bridge_finished(core.Finished_Event{request_id = 30, result = result})
	testing.expect(t, b.copies.done == 0 && len(b.explorer_undo.ops) == 0)
	ui_bridge_finished(core.Finished_Event{request_id = 31, result = result})
	fwrite(dir, "a copy", "user edited this")
	b.copies.request = 32
	ui_bridge_finished(core.Finished_Event{request_id = 32, result = core.fail("refused")})
	if !testing.expect_value(t, len(b.explorer_undo.ops), 1) do return
	u := b.explorer_undo.ops[0]
	testing.expect(t, u.kind == .Copy && len(u.items) == 1 && u.items[0].path == fmt.tprintf("%s/a copy", dir))
	testing.expect(t, core.files_undo_check(u, dir) != "", "an edit before the second result protects the first copy")
}

// A burst must schedule just its final query, not scan on every field change.
@(test)
explorer_filter_burst :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root := fsetup()
	state.layout.left_tab = .Files
	paths := make([]string, 100_000, context.temp_allocator)
	for &path, i in paths do path = fmt.tprintf("src/project/%d/workspace/feature_%d.odin", i%100, i)
	core.fs_model.files[root] = core.File_List{list = paths, revision = 1}
	defer delete_key(&core.fs_model.files, root)
	b := UI_Host_Bridge{}
	b.cfg.run = proc(cmd: core.Command) -> core.Result {return core.run_command(cmd, {kind = .UI})}
	query := "workspace"
	start := time.tick_now()
	for i in 1 ..= len(query) {
		ok, why := ui_bridge_dispatch(&b, {route = .Command, trust = .Bundled, kind = .Core, action_id = "set_files_filter", args = fmt.tprintf(`{{"text":"%s"}}`, query[:i])})
		testing.expect(t, ok, why)
		ui_bridge_filter_tick(&b)
	}
	fmt.printf("100k burst: %.4f ms/key, filter before pause %q\n", time.duration_milliseconds(time.tick_since(start))/f64(len(query)), state.files.filter)
	testing.expect_value(t, state.files.filter, "")
	b.filter_timer.at._nsec -= i64(100 * time.Millisecond)
	ui_bridge_filter_tick(&b)
	testing.expect_value(t, state.files.filter, query)
	v: core.Files_View
	defer core.files_view_free(&v)
	first := time.tick_now()
	testing.expect(t, core.files_filter_step(&v, root, query))
	fmt.printf("100k first ranked slice: %.4f ms plus 100 ms debounce; %d ranked paths\n", time.duration_milliseconds(time.tick_since(first)), len(v.filter.hits))
	testing.expect(t, len(v.filter.hits) > 0 && !v.filter.done && v.filter.next < len(paths))
}

@(test)
explorer_filter_enter :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root := fsetup()
	fwrite(root, "domain.txt", "shallow")
	fwrite(root, "src/main", "best")
	assert(core.run_command(core.Set_Left_Tab{tab = .Files}, {kind = .UI}).ok)
	paths := []string{"domain.txt", "src/main"}
	core.fs_model.files[root] = core.File_List{list = paths, revision = 1}
	defer delete_key(&core.fs_model.files, root)
	defer core.quick_open_clear(&core.files_ui.filter)
	b := UI_Host_Bridge{}
	b.cfg.platform = "macos"
	b.cfg.run = proc(cmd: core.Command) -> core.Result {return core.run_command(cmd, {kind = .UI})}
	b.pending = make([dynamic]UI_Bridge_Event)
	defer delete(b.pending)
	defer delete(b.result_json)
	defer core.files_filter_delay(&b.filter_timer)
	old := ui_bridge_live
	ui_bridge_live = &b
	defer ui_bridge_live = old
	ok, why := ui_bridge_dispatch(&b, {route = .Command, trust = .Bundled, kind = .Core, action_id = "set_files_filter", args = `{"text":"main"}`})
	testing.expect(t, ok, why)
	testing.expect_value(t, state.files.filter, "")
	args := make(json.Object, context.temp_allocator)
	args["text"] = json.String("main")
	testing.expect_value(t, ui_bridge_native(&b, "explorer_filter_submit", args), "")
	if !testing.expect_value(t, state.files.filter, "main") do return
	for _ in 0 ..< 3 {
		core.files_filter_step(&core.files_ui, root, state.files.filter)
		ui_bridge_filter_tick(&b)
	}
	testing.expect_value(t, core.active_tab().title, "main")
	testing.expect_value(t, len(core.cur().tabs), 2)
}

@(test)
files_workspace_forget :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root := fsetup()
	state.projects, state.open_sessions, state.current_session = {}, {}, 0
	fwrite(root, "src/a.txt", "a")
	me := core.Caller{kind = .UI}
	assert(core.run_command(core.Open_Workspace{path = root}, me).ok)
	assert(core.run_command(core.Files_Expand{path = fmt.tprintf("%s/src", root), expanded = true}, me).ok)
	r := core.run_command(core.Open_File{path = fmt.tprintf("%s/src/a.txt", root)}, me)
	if !testing.expect(t, r.ok, r.error) do return
	e := editor_of(r.created_id)
	ed_insert(e, "draft")
	cmd, why := core.parse_command(fmt.tprintf(`{{"type":"forget_workspace","path":%q}}`, root), context.temp_allocator)
	if !testing.expect_value(t, why, "") do return
	for caller in ([]core.Caller{{kind = .UI, web = true}, {kind = .UI, hub = true}, {kind = .Control}}) {
		testing.expect(t, !core.run_command(cmd, caller).ok && len(state.files.recent_folders) == 1)
	}
	testing.expect(t, core.run_command(cmd, me).ok)
	testing.expect(t, editor_of(r.created_id) == e && editor_dirty(e) && tb_text(&e.buf, context.temp_allocator) == "drafta")
	saved := strings.clone(core.workspace_json(), context.temp_allocator)
	testing.expect(t, !strings.contains(saved, root))
	state^ = {}
	testing.expect_value(t, core.workspace_restore(saved), "")
	testing.expect(t, len(state.files.recent_folders) == 0 && len(state.files.expanded) == 0)
	testing.expect(t, core.run_command(core.Open_Workspace{path = root}, me).ok && core.cur() == nil)
}
