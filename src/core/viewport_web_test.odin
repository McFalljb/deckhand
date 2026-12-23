package core

// What a browser's device may read and do through the attached link (docs/PROTOCOL.md §5a), beside
// viewport_test.odin (each device's own viewport) and view_stream_test.odin (what its stream holds):
// the Mac's own questions, paths and settings stay the Mac's; files go by the handles its view gave
// it, never outside the checkout on its screen; the clipboard answers to its own viewer.

import "core:fmt"
import "core:os"
import "core:strconv"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import cw "../corewire"

@(private = "file")
vwt_send :: proc(end: cw.Mem_End, command: string) -> (error: string) {
	assert(cw.mem_send(end, cw.JSON_CHANNEL, .Data, transmute([]u8)fmt.tprintf(`{{"v":1,"type":"command","id":"w","now":true,"command":%s}}`, command)) == .None)
	window_link_pump()
	error = "no result"
	for {
		f, err := cw.mem_recv(end, context.temp_allocator)
		if err != .None do return
		if json_path(string(f.payload), "type") == "result" do error = json_path(string(f.payload), "result.ok") == "true" ? "" : json_path(string(f.payload), "result.error")
	}
}

@(private = "file")
vwt_clipboard :: proc(end: cw.Mem_End) -> (text: string) {
	for {
		f, err := cw.mem_recv(end, context.temp_allocator)
		if err != .None do return
		if json_path(string(f.payload), "request.op") == "clipboard_set" do text = json_path(string(f.payload), "request.text")
	}
}

@(test)
web_parity_authority :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	web := Caller{kind = .UI, web = true}
	state.live.machine = "Studio"
	hub, _ := ui_view_json(&state, "status", {hub = true})
	settings, _ := ui_view_json(&state, "settings", {hub = true})
	testing.expect(t, strings.contains(hub, `"host_name":"Studio"`) && strings.contains(settings, `"can_manage_tools":false`), "native hub identifies the Mac that can edit tools")
	for enabled in ([]bool{false, true}) {
		state.settings.atlas_learns = enabled
		status, _ := ui_view_json(&state, "status", {web = true})
		for cmd in ([]string{"memory_write", "skill_write"}) do testing.expect(t, strings.contains(status, fmt.tprintf(`"%s":%v`, cmd, enabled)), cmd)
	}
	state.settings.dial_atlas_skills = .Strict
	status, _ := ui_view_json(&state, "status", {web = true})
	skill := run_command(Skill_Write{op = "add", name = "review"}, web)
	testing.expect_value(t, skill.error, "strict mode requires user approval for skill writes")
	testing.expect(t, strings.contains(status, `"skill_write":false`) && strings.contains(status, `"memory_write":true`), "Strict Skills affects only skill writes")
	for id in ([]string{"reveal_in_finder", "reveal"}) {
		testing.expectf(t, !web_may_run(id, command_spec(id).who), "%s cannot open Finder from a browser", id)
	}
	root := fs_real(tk_dir(t, "dock-web"))
	append(&state.dry_docks, Dry_Dock{id = "beacon", name = "Beacon", root_dir = root})
	append(&state.files.recent_folders, "/only/on/mac")
	for id in ([]string{"missing", ui_web_root_id("/only/on/mac"), "beacon"}) {
		cmd, err := parse_command(fmt.tprintf(`{{"type":"add_project","folder_id":"%s"}}`, id), context.temp_allocator)
		if !testing.expectf(t, err == "", "folder_id parses: %s", err) do continue
		r := run_command(cmd, web)
		testing.expect_value(t, r.ok, id == "beacon")
		testing.expect_value(t, len(state.projects), id == "beacon" ? 1 : 0)
		if r.ok do testing.expect_value(t, find_project(r.created_id).cwd, root)
	}
}

@(test)
web_session_clipboard :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	end, attached := core_attach_window(proc() {})
	if !testing.expect(t, attached) do return
	defer core_detach_window()
	root := tk_dir(t, "web-clipboard")
	tk_shell_session(root)
	path := fmt.tprintf("%s/session.jsonl", root)
	assert(tk_write(path, fmt.tprintf(`{{"type":"session","id":"s10","cwd":"%s","timestamp":"/Users/test/private/stamp"}}`, root)))
	append(&state.sessions, Session{id = "s10", path = path, title = "Review api_key=fixture-credential"})
	info := Session_Info{project_id = 1, pi_session_id = "s10"}
	plain := run_command(info, {kind = .Control})
	text := json_path(plain.data, "text")
	testing.expect(t, plain.ok && json_path(plain.data, "file") == path && json_path(plain.data, "cwd") == root)
	testing.expect(t, strings.contains(text, path) && strings.contains(text, "/Users/test/private/stamp"))
	testing.expect(t, strings.contains(text, "Review") && !strings.contains(plain.data, "fixture-credential"), "credentials stay out of the session facts")
	info.to = "clipboard"
	cmds := []Command{Copy_Path{project_id = 1}, Copy_Path{project_id = 1, pi_session_id = "s10"}, info}
	want := []string{root, path, text}
	for by in ([]Caller{{kind = .Control}, {kind = .Script}, {kind = .UI, hub = true}}) {
		for cmd, i in cmds {
			viewport_test_device("")
			before := run_command(cmd, by)
			testing.expect(t, before.ok && before.data == (i == 2 ? plain.data : ""))
			testing.expect_value(t, vwt_clipboard(end), want[i])
			viewport_test_device("A")
			after := run_command(cmd, by)
			testing.expectf(t, after.ok && after.data == before.data, "%v: unchanged %s", by.kind, command_type(cmd))
			testing.expect_value(t, vwt_clipboard(end), want[i])
		}
	}
	browser := Caller{kind = .UI, web = true, web_device = viewport_live}
	for cmd, i in cmds {
		r := run_command(cmd, browser)
		testing.expectf(t, r.ok && r.data == (i == 2 ? plain.data : ""), "browser %s: %s", command_type(cmd), r.error)
		testing.expect_value(t, vwt_clipboard(end), want[i])
	}
	// A running Atlas fixture with a pipe for input; never start a process.
	home := Open_Session{id = 20, home = true, active_tab = 21, missing = true}
	append(&home.tabs, Tab{id = 21, kind = Pi_Tab{}, status = .Running, agent = .Idle})
	session_panes_init(&home)
	append(&state.open_sessions, home)
	state.home = home.id
	term := new(Term)
	assert(term_init(term, 80, 24))
	terms[21] = term
	defer drop_term(21)
	fds: [2]posix.FD
	assert(posix.pipe(&fds) == .OK)
	defer posix.close(fds[0])
	term.pty.fd, term.running = i32(fds[1]), true
	term_vt_write(term, transmute([]u8)string("\x1b[?2004h"))
	to_agent := Session_Info{project_id = 1, pi_session_id = "s10", to = "agent"}
	r := run_command(to_agent, browser)
	term.pty.fd, term.running = -1, false
	posix.close(fds[1])
	buf: [4096]u8
	n := posix.read(fds[0], &buf[0], len(buf))
	testing.expect(t, r.ok && r.data == plain.data && n > 0 && strings.contains(string(buf[:n]), path), "Atlas and the caller get the same paths")
	home_tab().waiting = true
	r = run_command(to_agent, browser)
	testing.expect(t, !r.ok && r.data == plain.data, "a failed paste still returns the session facts")
	testing.expect_value(t, vwt_clipboard(end), fmt.tprintf("%s\n", text))
	// A pending paste can outlive the Mac link that started it.
	viewport_test_device("")
	home_tab().waiting, home_tab().agent = false, .Unknown
	started := agent_started
	defer agent_started = started
	agent_started = time.tick_now()
	testing.expect(t, run_command(to_agent, {kind = .UI}).ok)
	viewport_test_device("A")
	agent_pending_drop(21)
	testing.expect_value(t, vwt_clipboard(end), fmt.tprintf("%s\n", text))
	for device in ([]string{"B", ""}) {
		viewport_test_device(device)
		for cmd in ([]Command{Copy_Path{project_id = 1}, Session_Info{project_id = 1, pi_session_id = "s10", to = "clipboard"}}) {
			testing.expect(t, !run_command(cmd, browser).ok, "a queued copy cannot target another viewer")
		}
	}
}

// The Mac owns cleanup even when the checking worker finishes on a web link.
// Test the protected bar's state.full/state.delta bytes as well as the selectors.
@(test)
web_mac_confirmations :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	_, attached := core_attach_window(proc() {})
	assert(attached)
	defer core_detach_window()
	viewport_test_device("A")
	web := Caller{kind = .UI, web = true, web_device = viewport_live}
	@(static) finished: Result
	finished = {}
	old := window.test_event
	defer window.test_event = old
	window.test_event = proc(ev: Event) {
		if f, ok := ev.(Finished_Event); ok && f.request_id == 77 do finished = f.result
	}
	path := "/Users/test/only-mac/review"
	checked := Worktree_Cleanup_Done{path = path, branch = "only-mac", request_id = 77}
	worktrees_apply(checked, {kind = .Internal}, 0)
	if !testing.expect(t, len(state.pending_confirmations) == 1) do return
	p := state.pending_confirmations[0]
	testing.expect(t, finished.error == "needs_confirmation" && finished.confirm_token == "")
	testing.expect(t, strings.contains(finished.confirm_summary, fmt.tprintf("Confirm at your Mac · %s", machine_here_name())) && strings.contains(finished.confirm_summary, p.summary), "cleanup still explains the question")
	r, _ := worktrees_apply(Worktree_Cleanup{path = path, confirm = p.token}, web, 0)
	testing.expect_value(t, r.error, "confirm worktree cleanup at your Mac")
	state.settings.harness_flags[.Pi] = "--model FLAG-private --api-key CREDENTIAL-private"
	append(&state.pending_confirmations,
	       Pending_Confirmation{command = Machine_Remove{no = 4}, id = 41, token = "machine-fixture", summary = "only-mac-machine"},
	       Pending_Confirmation{command = Dry_Dock_Remove_Resource{dock_id = "host-only-dock"}, key = strings.clone("host-only-key"), id = 42, token = "dock-fixture", summary = "only-mac-dock"})
	state.focus_widget = "palette"
	for hub in ([]bool{false, true}) {
		l := window_link_for_test()
		if hub do viewport_test_device("")
		l.hub = hub
		// A repeated check must reuse the parked prompt without reusing its last viewer’s answer.
		worktrees_apply(checked, {kind = .Internal}, 0)
		testing.expect_value(t, finished.confirm_token, hub ? p.token : "")
		sent: State_Sent
		defer state_sent_free(&sent)
		full := state_full_json(&state, &sent)
		append(&state.pending_confirmations, Pending_Confirmation{command = Close_Tab{tab_id = 7}, id = 43, token = "ordinary-fixture", summary = "visible-close"})
		state.settings.harness_flags[.Pi] = fmt.tprintf("--model FLAG-private-%v --api-key CREDENTIAL-private", hub)
		state.settings.jobs_paused = !state.settings.jobs_paused
		delta, changed := state_delta_json(&state, &sent)
		testing.expect(t, changed && strings.contains(delta, "visible-close") && strings.contains(delta, "ordinary-fixture"), "ordinary prompts still arrive")
		for wire in ([]string{full, delta}) do for secret in ([]string{"machine-fixture", "dock-fixture", "host-only-dock", "host-only-key", "CREDENTIAL-private", "FLAG-private"}) {
			testing.expectf(t, !strings.contains(wire, secret), "linked frame withheld %s (hub=%v)", secret, hub)
		}
		attention, _ := ui_view_json(&state, "attention", {web = !hub, hub = hub})
		if hub {
			replica: State
			testing.expect_value(t, replica_apply(&replica, full, context.temp_allocator), "")
			if testing.expect_value(t, len(replica.pending_confirmations), 3) {
				for prompt, i in replica.pending_confirmations {
					original := state.pending_confirmations[i]
					testing.expect(t, prompt.token == "" && prompt.command == nil && prompt.key == "", "read-only on the hub")
					for part in ([]string{fmt.tprintf("Confirm at your Mac · %s", machine_here_name()), command_type(original.command)}) do testing.expect(t, strings.contains(prompt.summary, part), "the hub sees what to confirm and where")
					testing.expect_value(t, strings.contains(prompt.summary, original.summary), original.id == 41 || original.id == p.id) // keep the machine & cleanup question, never the dock's source details
				}
			}
			testing.expect(t, strings.contains(attention, "only-mac") && !strings.contains(attention, p.token), "hub Attention sees summaries, never tokens")
			for token in ([]string{p.token, "machine-fixture", "dock-fixture"}) do testing.expect(t, !run_command(Cancel_Confirmation{token = token}, {kind = .UI, hub = true}).ok, "hub cannot cancel a local-only prompt")
		} else {
			testing.expect(t, strings.contains(attention, `"confirmations":[{"id":43,`) && strings.contains(attention, "visible-close"), "Attention starts at the first visible prompt")
			for wire in ([]string{full, delta, attention}) do testing.expect(t, !strings.contains(wire, "only-mac") && !strings.contains(wire, p.token) && !strings.contains(wire, "worktree_cleanup"), "no Mac confirmation on web")
			palette, _ := ui_view_json(&state, "actions", {web = true})
			testing.expect(t, strings.contains(palette, `"type":"cancel_confirmation","id":43`), "cancel targets first visible prompt")
			for c in ([]Cancel_Confirmation{{id = p.id}, {token = p.token}, {id = 41}, {id = 42}}) do testing.expect(t, !run_command(c, web).ok, "Mac prompt cannot be cancelled from web")
		}
		pop(&state.pending_confirmations)
		l.hub = false
	}
	viewport_test_device("")
	local := state_full_json(&state)
	for value in ([]string{p.token, path, "machine-fixture", "dock-fixture", "host-only-dock", "host-only-key", "CREDENTIAL-private", "FLAG-private"}) {
		testing.expect(t, strings.contains(local, value), "the local window still has its confirmations and settings")
	}
	testing.expect(t, !run_command(Cancel_Confirmation{token = p.token}, {kind = .UI, hub = true}).ok, "a hub cannot cancel local .User_Control cleanup")
	testing.expect(t, run_command(Cancel_Confirmation{token = p.token}, {kind = .UI}).ok, "the local user can cancel cleanup by token")
}

// The paired user changes only this viewport's ignored filter and search. Content search uses the
// same file checks and never projects the absolute root or hidden data.
@(test)
viewport_search :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	_, attached := core_attach_window(proc() {})
	assert(attached)
	defer core_detach_window()
	root := tk_dir(t, "web-search")
	tk_shell_session(root)
	assert(tk_write(fmt.tprintf("%s/src/app.txt", root), "one\nneedle here"))
	assert(tk_write(fmt.tprintf("%s/private.pem", root), "needle private"))
	viewport_test_device("A")
	state.layout.left_tab = .Files
	viewer.explorer_hash = ui_view_hash(root)
	browser := Caller{kind = .UI, web = true, web_device = viewport_live}
	testing.expect(t, run_command(Set_Files_Hide_Ignored{hide = true}, browser).ok && state.files.hide_ignored && !viewport_mac().files.hide_ignored)
	testing.expect(t, run_command(Set_Files_Filter{text = "app"}, browser).ok)
	fs_project_files_cached(root)
	viewport_wait_files(t, root)
	view, _ := ui_view_json(&state, "files", {web = true}, &Ui_Control_Plane{explorer = true})
	testing.expect(t, strings.contains(view, "src/app.txt") && !strings.contains(view, root))
	testing.expect(t, run_command(Set_Focus{widget = "project_search"}, browser).ok)
	r := run_command(Search_Project{text = "needle"}, browser)
	testing.expect(t, r.ok, r.error)
	for _ in 0 ..< 4 do ui_search_step(&viewer.search, root, web = true)
	view, _ = ui_view_json(&state, "files", {web = true})
	testing.expect(t, strings.contains(view, "needle here") && !strings.contains(view, "private") && !strings.contains(view, root), view)
	viewport_test_device("B")
	testing.expect(t, state.focus_widget == "" && state.files.filter == "" && !state.files.hide_ignored && len(viewer.search.hits) == 0)
}

// A phone starting on a shell transitions into Files before the diff exists.
// The compact sheet must stay mounted for exactly this view change.
@(test)
viewport_changes_open :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	end, attached := core_attach_window(proc() {})
	assert(attached)
	defer core_detach_window()
	root := fs_real(tk_dir(t, "compact-changes"))
	assert(rd_git(root, "init", "-q"))
	tk_shell_session(root)
	viewport_test_device("phone")
	if !testing.expect_value(t, vwt_send(end, `{"type":"changes_open","session":10}`), "") do return
	testing.expect_value(t, state.current_session, u64(10))
	testing.expect(t, state.layout.left_tab == .Files)
	tab := active_tab()
	if !testing.expect(t, tab != nil && tab_kind_name(tab.kind) == "changes") do return
	files, _ := ui_view_json(&state, "files", {web = true}, &Ui_Control_Plane{changes = changes_repo(root)})
	testing.expect(t, strings.contains(files, fmt.tprintf(`"selected":%d`, tab.id)))
}

// One device's selection and diff are its own; a credential, a binary and an absolute path never
// reach it; the preview is bounded and says so; the file opens editable, in the checkout or in a
// listed sibling, whose review moves no write root.
@(test)
viewport_changes :: proc(t: ^testing.T) {check_viewport_changes(t, false)}

@(test)
viewport_changes_sibling :: proc(t: ^testing.T) {check_viewport_changes(t, true)}

@(private = "file")
check_viewport_changes :: proc(t: ^testing.T, sibling: bool) {
	context.allocator = tk_detached(t)
	end, attached := core_attach_window(proc() {})
	assert(attached)
	defer core_detach_window()
	base := tk_dir(t, "changes-view")
	project := fmt.tprintf("%s/project", base)
	root := project
	assert(tk_write(fmt.tprintf("%s/a", project)) && rd_git(project, "init", "-q"))
	tk_shell_session(project)
	if sibling {
		root = fmt.tprintf("%s/sibling", base)
		assert(rd_git(project, "add", ".") && rd_git(project, "commit", "-qm", "init"))
		assert(rd_git(project, "worktree", "add", "-q", "-b", "feature", root))
		assert(rd_scan(project))
	}
	assert(tk_write(fmt.tprintf("%s/new.txt", root), strings.concatenate({"new line\n", strings.repeat("a", VIEW_DIFF_MAX, context.temp_allocator)}, context.temp_allocator)))
	state.open_sessions[0].tabs[0].kind = Changes_Tab{root = root}
	r := changes_repo(root)
	if !testing.expect(t, r != nil) do return
	append(&r.files, Change_File{path = strings.clone("new.txt"), status = '?', unstaged = true},
	       Change_File{path = strings.clone("private.pem"), status = '?', credential = true},
	       Change_File{path = strings.clone("image"), status = '?', binary = true})
	viewport_test_device("A")
	viewer.explorer_hash = ui_view_hash(project)
	testing.expect_value(t, ui_web_files_root(), project)
	pick :: proc(end: cw.Mem_End, path: string) -> string {
		return vwt_send(end, fmt.tprintf(`{{"type":"changes_select","tab_id":11,"scope":"uncommitted","status":"untracked","path":"%s"}}`, path))
	}
	testing.expect(t, pick(end, "private.pem") != "" && pick(end, "image") != "")
	if !testing.expect_value(t, pick(end, "new.txt"), "") do return
	view :: proc(r: ^Changes_Repo) -> string {
		s, _ := ui_view_json(&state, "files", {web = true}, &Ui_Control_Plane{changes = r})
		return s
	}
	viewport_test_device("B")
	for _ in 0 ..< 1000 {
		inbox_drain()
		if !viewports[web_device_key("A")].rt.changes.diff_loading do break
		time.sleep(time.Millisecond)
	}
	testing.expect(t, !strings.contains(view(r), "new line") && !strings.contains(view(r), `"selected":true`), "another device's selection is its own")
	viewport_test_device("A")
	s := view(r)
	testing.expect(t, strings.contains(s, "+new line") && strings.contains(s, `"selected":true`) && !strings.contains(s, root) && !strings.contains(s, "private.pem"), "the selected diff, no path")
	testing.expect(t, len(s) < VIEW_DIFF_MAX + 4096 && strings.contains(s, DIFF_TRUNCATED), "bounded preview")
	web := Caller{kind = .UI, web = true, web_device = viewport_live}
	shown := run_command(Show_File{path = fmt.tprintf("%s/new.txt", root)}, web)
	if !testing.expect(t, shown.ok, shown.error) do return
	testing.expect_value(t, len(state.open_sessions[0].tabs), 2)
	loaded := run_command(Doc_Open{tab_id = active_tab().id, attach = true, interactive = true}, web)
	if !testing.expectf(t, loaded.ok && strings.has_prefix(json_path(loaded.data, "text"), "new line\n"), "opened editor loads its file: %s", loaded.error) do return
	id, ok := strconv.parse_u64(json_path(loaded.data, "doc_id"))
	assert(ok && id != 0)
	rev, _ := strconv.parse_u64(json_path(loaded.data, "rev"))
	edited := run_command(Doc_Edit{doc_id = id, base_rev = rev, ops = []string{`{"at":0,"del":3,"ins":"edited"}`}}, web)
	testing.expect(t, edited.ok, edited.error)
	saved := run_command(Doc_Save{doc_id = id}, web)
	testing.expect(t, saved.ok, saved.error)
	text, _ := os.read_entire_file(fmt.tprintf("%s/new.txt", root), context.temp_allocator)
	testing.expect(t, strings.has_prefix(string(text), "edited line\n"))
	if sibling do testing.expect(t, !run_command(Create_File{path = fmt.tprintf("%s/another.txt", root)}, web).ok)
	testing.expect_value(t, ui_web_files_root(), project)

}

// The web file tree uses an opaque checkout id, never an absolute path. Even a second known project
// is not a valid destination through the current checkout.
@(test)
viewport_project_files :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	defer files_test_cleanup()
	end, attached := core_attach_window(proc() {})
	if !testing.expect(t, attached) do return
	defer core_detach_window()
	window_link_for_test().web = true
	dir := tk_dir(t, "web-files")
	root, other := fmt.tprintf("%s/repo", dir), fmt.tprintf("%s/other", dir)
	testing.expect(t, tk_write(fmt.tprintf("%s/notes.md", root)))
	testing.expect(t, tk_write(fmt.tprintf("%s/other.md", other)))
	testing.expect(t, posix.symlink(strings.clone_to_cstring(other, context.temp_allocator), strings.clone_to_cstring(fmt.tprintf("%s/out", root), context.temp_allocator)) == .OK)
	tk_shell_session(root)
	append(&state.projects, Project{id = 2, cwd = strings.clone(other)})
	state.layout.left_tab = .Files
	state.files.hide_ignored = true
	viewer.explorer_hash = ui_view_hash(fs_real(root))
	view, _ := ui_view_json(&state, "files", {web = true}, &Ui_Control_Plane{explorer = true})
	testing.expect(t, !strings.contains(view, "notes.md"), "cold directory is asynchronous")
	viewport_wait_files(t, root)
	view, _ = ui_view_json(&state, "files", {web = true}, &Ui_Control_Plane{explorer = true})
	alias := json_path(view, "root")
	if !testing.expect(t, alias != "" && strings.contains(view, `"rel":"notes.md"`) && !strings.contains(view, dir), view) do return
	testing.expect(t, alias != fmt.tprintf("@%x", ui_view_hash(fs_real(root))) && alias == ui_web_root_id(fs_real(root)), "opaque, stable handle")
	state.focus_widget = "palette"
	missing, _ := ui_view_json(&state, "tools", {web = true}, &Ui_Control_Plane{has_project = true, workspace = root, project = 1})
	other_tools, _ := ui_view_json(&state, "tools", {web = true}, &Ui_Control_Plane{has_project = true, workspace = other, project = 2})
	missing_settings, _ := ui_view_json(&state, "actions", {web = true})
	for name in ([]string{"AGENTS.md", "CLAUDE.md"}) do testing.expect(t, strings.contains(missing, fmt.tprintf(`"handle":"%s/%s","create":true`, alias, name)), "create missing instructions")
	testing.expect(t, strings.contains(other_tools, "Switch Files to the project checkout") && !strings.contains(other_tools, other), "explain sibling root")
	for name in ([]string{".pi/settings.json", ".claude/settings.json"}) do testing.expect(t, strings.contains(missing_settings, fmt.tprintf(`"reason":"Create %s in Files first`, name)), "explain missing settings")
	for name in ([]string{"AGENTS.md", "CLAUDE.md", ".pi/settings.json", ".claude/settings.json"}) do assert(tk_write(fmt.tprintf("%s/%s", root, name), "{}"))
	tools, _ := ui_view_json(&state, "tools", {web = true}, &Ui_Control_Plane{has_project = true, workspace = root, project = 1})
	palette, _ := ui_view_json(&state, "actions", {web = true})
	for name in ([]string{"AGENTS.md", "CLAUDE.md", ".pi/settings.json", ".claude/settings.json"}) {
		payload := strings.has_suffix(name, ".md") ? tools : palette
		testing.expectf(t, strings.contains(payload, fmt.tprintf("%s/%s", alias, name)) && !strings.contains(payload, root), "handle for %s", name)
	}
	state.focus_widget = ""
	create :: proc(end: cw.Mem_End, path: string) -> string {return vwt_send(end, fmt.tprintf(`{{"type":"create_file","path":"%s"}}`, path))}
	testing.expect(t, tk_write(fmt.tprintf("%s/café.pem", root), "fixture"))
	for suffix in ([]string{"", "../other/bad", "/abs", "out/bad", "private.pem", "a//b", ".GIT/hooks/x", "cafe\u0301.PEM"}) {
		testing.expectf(t, create(end, fmt.tprintf("%s/%s", alias, suffix)) != "", "refused %s", suffix)
	}
	testing.expect(t, create(end, fmt.tprintf("%s/bad", dir)) != "" && !os.exists(fmt.tprintf("%s/bad", dir)), "outside every project")
	testing.expect(t, create(end, fmt.tprintf("%s/notes.md", alias)) != "", "exclusive: an existing file is refused")
	testing.expect_value(t, create(end, fmt.tprintf("%s/good", alias)), "")
	testing.expect(t, os.is_file(fmt.tprintf("%s/good", root)))
	tabs := len(state.open_sessions[0].tabs)
	for left in ([]Left_Tab{.Files, .Sessions}) {
		state.layout.left_tab = left
		testing.expect_value(t, vwt_send(end, fmt.tprintf(`{{"type":"show_file","path":"%s/notes.md"}}`, alias)), "")
		testing.expect_value(t, len(state.open_sessions[0].tabs), tabs + 1)
	}
	// Edit here opens the editable source, not a read-only Markdown preview.
	for name in ([]string{"AGENTS.md", "CLAUDE.md"}) {
		state.focus_widget = "settings_instructions"
		testing.expect_value(t, vwt_send(end, fmt.tprintf(`{{"type":"show_file","path":"%s/%s"}}`, alias, name)), "")
		ed, editable := active_tab().kind.(Editor_Tab)
		testing.expectf(t, editable && ed.path == fmt.tprintf("%s/%s", root, name), "%s editable", name)
	}
	state.focus_widget = ""
	state.layout.left_tab = .Files
	changes := Changes_Repo{root = fs_real(root), files = make([dynamic]Change_File, context.temp_allocator)}
	append(&changes.files, Change_File{path = "private.pem", credential = true}, Change_File{path = "notes.md", staged = .All, status = 'M'})
	change := pane_add_tab(cur(), Tab{id = new_id(), kind = Changes_Tab{root = strings.clone(changes.root)}}).id
	session_show_tab(cur(), change)
	changes_view, _ := ui_view_json(&state, "files", {web = true}, &Ui_Control_Plane{changes = &changes})
	testing.expect(t, strings.contains(changes_view, fmt.tprintf(`"selected":%d`, change)) && strings.contains(changes_view, `"path":"notes.md"`) && !strings.contains(changes_view, root) && !strings.contains(changes_view, "private.pem"), "only relative non-credential changes")
	state.current_session, state.selected_project = 0, 2
	testing.expect(t, create(end, fmt.tprintf("%s/stale", alias)) != "")
	testing.expect(t, !os.exists(fmt.tprintf("%s/stale", other)) && !os.exists(fmt.tprintf("%s/stale", root)))
	testing.expect(t, state.files.hide_ignored, "the browser does not alter the Mac's preference")
}

// Commands that take several paths: every one is a handle of the checkout on the browser's screen,
// or nothing runs. The files a browser trashed come back by their restore ids.
@(test)
viewport_batch_handles :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	saved := fs_trash_fn
	defer fs_trash_fn = saved
	fs_trash_fn = proc(path: string) -> bool {
		fs_trash_where = fmt.tprintf("%s.in-trash", path)
		return os.rename(path, fs_trash_where) == nil
	}
	defer files_test_cleanup()
	end, attached := core_attach_window(proc() {})
	if !testing.expect(t, attached) do return
	defer core_detach_window()
	defer {for len(state.pending_confirmations) > 0 do pending_confirmation_remove(0)}
	root := fs_real(tk_dir(t, "batch-view"))
	a, b := fmt.tprintf("%s/a", root), fmt.tprintf("%s/b", root)
	assert(tk_write(a) && tk_write(b) && tk_write(fmt.tprintf("%s/to/keep", root)))
	tk_shell_session(root)
	viewport_test_device("A")
	state.layout.left_tab = .Files
	viewer.explorer_hash = ui_view_hash(root)
	h := ui_web_root_id(root)

	stale := "@0123456789abcdef0123456789abcdef"
	for bad in ([]string{fmt.tprintf("%s/../b", h), fmt.tprintf("%s/b", stale), b, h}) {
		// the good path first: a refusal that came after it would have moved it
		testing.expectf(t, vwt_send(end, fmt.tprintf(`{{"type":"delete_path","paths":["%s/a","%s"]}}`, h, bad)) != "", "delete with %s", bad)
		testing.expectf(t, vwt_send(end, fmt.tprintf(`{{"type":"rename_path","from":"%s/a","to":"%s"}}`, h, bad)) != "", "rename to %s", bad)
		testing.expectf(t, vwt_send(end, fmt.tprintf(`{{"type":"fs_copy","from":"%s/a","to":"%s"}}`, h, bad)) != "", "copy to %s", bad)
	}
	testing.expect(t, vwt_send(end, fmt.tprintf(`{{"type":"delete_path","path":"%s/a","paths":["%s/b"]}}`, h, h)) != "", "path or paths, not both")
	testing.expect(t, os.exists(a) && os.exists(b) && len(state.pending_confirmations) == 0, "refused before anything ran")

	testing.expect_value(t, vwt_send(end, fmt.tprintf(`{{"type":"rename_path","from":"%s/a","to":"%s/to/a"}}`, h, h)), "")
	a = fmt.tprintf("%s/to/a", root)
	testing.expect(t, os.exists(a) && !os.exists(fmt.tprintf("%s/a", root)), "both handles resolved")

	del := fmt.tprintf(`{{"type":"delete_path","undoable":true,"paths":["%s/to/a","%s/b"]`, h, h)
	testing.expect_value(t, vwt_send(end, fmt.tprintf("%s}}", del)), "needs_confirmation")
	if !testing.expect_value(t, len(state.pending_confirmations), 1) do return
	asked := state.pending_confirmations[0].command.(Delete_Path)
	testing.expect(t, len(asked.paths) == 2 && asked.paths[0] == a && asked.paths[1] == b, "the question names the files")
	testing.expect_value(t, vwt_send(end, fmt.tprintf(`%s,"confirm":"%s"}}`, del, state.pending_confirmations[0].token)), "")
	if !testing.expect(t, !os.exists(a) && !os.exists(b) && len(fs_trashed) >= 2) do return

	ids := [2]string{}
	for f in fs_trashed do for path, i in ([2]string{a, b}) do if f.path == path do ids[i] = strings.clone(f.id, context.temp_allocator)
	testing.expect_value(t, vwt_send(end, `{"type":"restore_path","id":"no-such-id"}`), FS_RESTORE_UNKNOWN)
	for id in ids do testing.expect_value(t, vwt_send(end, fmt.tprintf(`{{"type":"restore_path","id":"%s"}}`, id)), "")
	testing.expect(t, os.exists(a) && os.exists(b), "both restored")
}
