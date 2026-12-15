package core

// A Files session (files_session.odin) on the window's state stream: this window reads its agent;
// an older window (or an older hub reading this machine's stream) reads an agent name it does not
// know as the zero value, Pi: a pi session whose first tab is a file tab. Nothing it calls for a
// session's main tab may assume a pi tab is there (no crash, no tab mistaken for pi's).

import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"

@(test)
files_session_agent_on_the_wire :: proc(t: ^testing.T) {
	// this window: "files" reads as Files
	r: State
	now := `{"type":"state.full","version":1,"state":{"sessions":{"open_sessions":[{"id":10,"agent":"files","project_id":3,"cwd":"/p"}]},"tabs:10":[{"id":11,"kind":{"editor_tab":{"path":"/p/a.txt"}},"status":"running"}]}}`
	testing.expect_value(t, replica_apply(&r, now, context.temp_allocator), "")
	testing.expect_value(t, len(r.open_sessions), 1)
	testing.expect_value(t, r.open_sessions[0].agent, Session_Agent.Files)

	// an older window: an agent it does not know (as "files" is to it) is Pi, the session kept whole
	old: State
	newer := `{"type":"state.full","version":1,"state":{"sessions":{"open_sessions":[{"id":10,"agent":"files_of_a_newer_core","project_id":3,"cwd":"/p"}]},"tabs:10":[{"id":11,"kind":{"editor_tab":{"path":"/p/a.txt"}},"status":"running"}]}}`
	testing.expect_value(t, replica_apply(&old, newer, context.temp_allocator), "")
	testing.expect_value(t, len(old.open_sessions), 1)
	s := &old.open_sessions[0]
	testing.expect_value(t, s.agent, Session_Agent.Pi)
	testing.expect_value(t, len(s.tabs), 1)
	_, is_editor := s.tabs[0].kind.(Editor_Tab)
	testing.expect(t, is_editor)
	// what reads a session's main tab: no pi tab, no Claude tab, nothing to restart
	testing.expect(t, session_pi_tab(s) == nil)
	testing.expect(t, comments_claude_main(s) == nil)
	testing.expect_value(t, open_session_harness(s), Harness.Pi)
	// an enum number past the values (a newer core's, written as a number) reads as Pi too
	num: State
	n := `{"type":"state.full","version":1,"state":{"sessions":{"open_sessions":[{"id":10,"agent":9,"cwd":"/p"}]},"tabs:10":[]}}`
	testing.expect_value(t, replica_apply(&num, n, context.temp_allocator), "")
	testing.expect_value(t, num.open_sessions[0].agent, Session_Agent.Pi)
}

// A session with no folder (cwd "") holds no file: within(path, "") would hold every one.
@(test)
files_session_no_folder_holds_nothing :: proc(t: ^testing.T) {
	s := Open_Session{id = 1, project_id = 0, cwd = ""}
	testing.expect(t, !session_holds_file(&s, "/etc/hosts"))
	s.cwd = "/etc"
	testing.expect(t, session_holds_file(&s, "/etc/hosts"))
}

// Each refusal must identify the actual failure and leave both the selected
// workspace and its MRU untouched, including when no tab host is present.
@(test)
workspace_refusals :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	dir := tk_dir(t, "workspace")
	home, pi, account := fmt.tprintf("%s/home", dir), fmt.tprintf("%s/pi", dir), fmt.tprintf("%s/work", dir)
	tk_env(t, "HOME", home)
	tk_env(t, "PI_CODING_AGENT_DIR", pi)
	tk_env(t, "CODEX_HOME", fmt.tprintf("%s/default", home))
	for path in ([]string{home, pi, account}) do os.make_directory_all(path)
	append(&state.settings.codex_accounts, Claude_Account_Setting{dir = strings.clone(account), label = strings.clone("Work"), added = true})
	loop, file := fmt.tprintf("%s/cycle", home), fmt.tprintf("%s/project/file", home)
	testing.expect(t, os.symlink(loop, loop) == nil && tk_write(file))
	key, env := fmt.tprintf("%s/project/id_rsa", home), fmt.tprintf("%s/project/.env", home)
	local_env, alias := fmt.tprintf("%s.local", env), fmt.tprintf("%s/project/alias", home)
	testing.expect(t, tk_write(key) && tk_write(env) && tk_write(local_env) && os.symlink(local_env, alias) == nil)
	append(&state.projects, Project{id = new_id(), cwd = fmt.tprintf("%s/project", home)})
	before := state_full_json(&state)
	for c in ([][2]string{
		{"/dev/null", "regular file"}, {"relative", "absolute"}, {fmt.tprintf("%s/one\ntwo", home), "absolute"}, {loop, "Cannot resolve"},
		{"/", "below your home"}, {home, "below your home"}, {fmt.tprintf("%s/absent", home), "missing"},
		{fmt.tprintf("%s/project/missing", home), "missing"},
		{key, NO_WINDOW_ERROR}, {env, NO_WINDOW_ERROR}, {local_env, NO_WINDOW_ERROR}, {alias, NO_WINDOW_ERROR},
		{fmt.tprintf("%s/.ssh", home), CREDENTIAL_REFUSED}, {pi, CREDENTIAL_PLACE_REFUSED},
		{account, "Codex account Work"}, {file, NO_WINDOW_ERROR},
	}) {
		r := run_command(Open_Workspace{path = c[0]}, {kind = .UI})
		testing.expectf(t, !r.ok && strings.contains(r.error, c[1]), "%s: expected %s, got %s", c[0], c[1], r.error)
		testing.expectf(t, state_full_json(&state) == before, "%s changed state", c[0])
	}
	// A saved path is not authority, even when it comes with saved tabs.
	for path in ([]string{home, fmt.tprintf("%s/.ssh", home), pi, account}) {
		data := fmt.tprintf(`{{"v":1,"files":{{"recent_folders":[%q],"folder_sessions":[{{"folder":%q,"tabs":[{{"kind":"editor","path":%q}}]}}]}}}}`, path, path, file)
		testing.expect_value(t, workspace_restore(data), "")
		testing.expectf(t, len(state.files.recent_folders) == 0 && len(state.open_sessions) == 0, "restored refused root: %s", path)
	}
}

@(test)
workspace_missing_and_return :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	dir := tk_dir(t, "workspace")
	root := fmt.tprintf("%s/unmounted", dir)
	os.make_directory_all(root)
	me := Caller{kind = .UI}
	testing.expect(t, run_command(Open_Workspace{path = root}, me).ok)
	testing.expect(t, state.files.standalone)
	testing.expect(t, run_command(Set_Left_Tab{tab = .Sessions}, me).ok)
	testing.expect(t, !state.files.standalone && files_workspace(&state) == "")
	saved := strings.clone(workspace_json(), context.temp_allocator)
	testing.expect(t, os.remove(root) == nil)
	for _ in 0 ..< 2 {
		state = {}
		testing.expect_value(t, workspace_restore(saved), "")
		files_workspace_check()
		for web in ([]bool{false, true}) {
			ws, _ := ui_view_json(&state, "workspaces", {web = web})
			testing.expect_value(t, json_path(ws, "recent_folders.0.label"), "unmounted")
			testing.expect_value(t, json_path(ws, "recent_folders.0.missing"), "true")
			testing.expect_value(t, strings.contains(ws, root), !web)
		}
		saved = strings.clone(workspace_json(), context.temp_allocator)
		r := run_command(Open_Workspace{path = root}, me)
		testing.expect(t, !r.ok && strings.contains(r.error, "missing"), r.error)
		testing.expect_value(t, workspace_json(), saved)
	}
	os.make_directory_all(root)
	testing.expect(t, run_command(Open_Workspace{path = root}, me).ok)
	ws, _ := ui_view_json(&state, "workspaces", {})
	testing.expect_value(t, json_path(ws, "recent_folders.#"), "1")
	testing.expect(t, json_path(ws, "recent_folders.0.missing") != "true")
}
