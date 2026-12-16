package core

// Reads in another checkout of a known project (fs_read.odin): list_dir and find_files reach a
// worktree the last scan listed, for the callers that may read the project; never a
// sibling folder, a worktree of a repository no project is in, a crafted .git file, or one not
// listed yet; .git stays out; writes there stay refused; a symlinked path resolves as for a root.

import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strconv"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

@(private)
rd_git :: proc(dir: string, args: ..string) -> bool {
	full := make([dynamic]string, context.temp_allocator)
	append(&full, "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main")
	append(&full, ..args)
	_, ok := git_run(dir, ..full[:])
	return ok
}

@(private)
rd_scan :: proc(dir: string) -> bool {
	if r := wt_repo_for(dir); r != nil {
		r.started = {}
		r.ok = false
	}
	r := wt_repo_for(dir)
	if r == nil do return false
	for _ in 0 ..< 1000 {
		inbox_drain()
		if !r.loading && r.loaded do return true
		time.sleep(10 * time.Millisecond)
	}
	return false
}

@(test)
fs_read_in_a_listed_checkout :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	tmp := strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")
	if tmp == "" do tmp = "/tmp"
	made := fmt.tprintf("%s/dh-read-%d", tmp, time.now()._nsec)
	os.make_directory_all(made)
	base := fs_real(made, context.allocator)
	defer os.remove_all(base)
	old_home := strings.clone(os.get_env("HOME", context.temp_allocator), context.temp_allocator)
	os.make_directory_all(fmt.tprintf("%s/home", base))
	os.set_env("HOME", fmt.tprintf("%s/home", base))
	os.set_env("GIT_CONFIG_NOSYSTEM", "1")
	defer {os.set_env("HOME", old_home); os.unset_env("GIT_CONFIG_NOSYSTEM")}

	proj := fmt.tprintf("%s/proj", base)
	wt := fmt.tprintf("%s/proj-wt", base) // a sibling worktree: no session, not files_set_root
	late := fmt.tprintf("%s/proj-late", base)
	plain := fmt.tprintf("%s/plain", base)
	other := fmt.tprintf("%s/other", base)
	other_wt := fmt.tprintf("%s/other-wt", base)
	fake := fmt.tprintf("%s/fake", base)
	os.make_directory_all(proj)
	if !rd_git(proj, "init", "-q") do return // no git here
	tk_write(fmt.tprintf("%s/a.txt", proj), "a\n")
	tk_write(fmt.tprintf("%s/src/main.odin", proj), "m\n")
	rd_git(proj, "add", ".")
	rd_git(proj, "commit", "-qm", "init")
	rd_git(proj, "worktree", "add", "-q", "-b", "feature", wt)
	rd_git(proj, "branch", "parked")
	tk_write(fmt.tprintf("%s/plain.txt", plain), "p\n")
	os.make_directory_all(other)
	rd_git(other, "init", "-q")
	tk_write(fmt.tprintf("%s/o.txt", other), "o\n")
	rd_git(other, "add", ".")
	rd_git(other, "commit", "-qm", "init")
	rd_git(other, "worktree", "add", "-q", "-b", "ow", other_wt)
	// a folder whose .git file claims the worktree's gitdir
	tk_write(fmt.tprintf("%s/.git", fake), fmt.tprintf("gitdir: %s/.git/worktrees/proj-wt\n", proj))
	tk_write(fmt.tprintf("%s/f.txt", fake), "f\n")
	alias := fmt.tprintf("%s/alias", base) // a link to the worktree
	posix.symlink(strings.clone_to_cstring(wt, context.temp_allocator), strings.clone_to_cstring(alias, context.temp_allocator))

	append(&state.projects, Project{id = new_id(), group = .Projects, cwd = strings.clone(proj), label = "proj"})
	append(&state.projects, Project{id = new_id(), group = .Projects, cwd = strings.clone(plain), label = "plain"})
	s := Open_Session{id = new_id(), pi_session_id = strings.clone("r-1"), project_id = state.projects[0].id, cwd = strings.clone(proj)}
	append(&s.tabs, Tab{id = new_id(), kind = Pi_Tab{}, title = "pi", status = .Exited})
	own_tab := s.tabs[0].id
	append(&state.open_sessions, s)
	s2 := Open_Session{id = new_id(), pi_session_id = strings.clone("r-2"), project_id = state.projects[1].id, cwd = strings.clone(plain)}
	append(&s2.tabs, Tab{id = new_id(), kind = Pi_Tab{}, title = "pi", status = .Exited})
	plain_tab := s2.tabs[0].id
	append(&state.open_sessions, s2)
	state.current_session = s.id

	user := Caller{kind = .UI}
	web := Caller{kind = .UI, web = true}
	ls :: proc(path: string, by: Caller) -> Result {return run_command(List_Dir{path = path}, by)}

	// before git listed it: refused (the scan starts)
	testing.expect_value(t, ls(wt, web).error, FS_NOT_IN_PROJECT)
	if !testing.expect(t, rd_scan(proj), "scanned") do return
	// Only a listed checkout of the current repository can round-trip a browser handle.
	viewer.explorer_hash = ui_view_hash(proj)
	web_files, _ := ui_view_json(&state, "files", {web = true}, &Ui_Control_Plane{worktrees = wt_repo_for(proj)})
	testing.expect(t, strings.contains(web_files, ui_web_root_id(wt)) && !strings.contains(web_files, base), "worktree menu with no host paths")
	testing.expect(t, strings.contains(web_files, `"worktree_switchable":true`) && strings.contains(web_files, `"name":"parked"`) && !strings.contains(web_files, `"name":"feature"`))
	for action in ([]string{"worktree_session", "files_set_root", "worktree_cleanup", "changes_open", "new_shell_tab", "new_claude_session"}) {
		key := action == "new_shell_tab" || action == "new_claude_session" ? "cwd" : "path"
		if key == "cwd" do testing.expect(t, ui_web_file_args(action, {}), "unchanged when no checkout is requested")
		for path in ([]string{wt, ui_web_root_id(other_wt), ui_web_root_id(fake), ui_web_root_id(wt)}) {
			args := make(json.Object, context.temp_allocator)
			args[key] = json.String(path)
			ok := ui_web_file_args(action, args)
			testing.expectf(t, ok == (path == ui_web_root_id(wt)) && (!ok || args[key].(json.String) == json.String(wt)), "%s: only a listed handle", action)
		}
	}
	args := make(json.Object, context.temp_allocator)
	args["path"] = json.String(wt)
	testing.expect_value(t, ui_worktree_copy_text(proj, args, web = false), wt)
	args["branch"] = json.String("feature")
	testing.expect_value(t, ui_worktree_copy_text(proj, args, web = false), "feature")
	args["path"] = json.String(fake)
	testing.expect_value(t, ui_worktree_copy_text(proj, args, web = false), "")
	// the read check answers from the last scan: a file changed in a checkout (the counts stale)
	// starts no scan, however often the page polls
	if repo := wt_repo_for(proj, counts = false); repo != nil {
		runs := repo.runs
		repo.files_changed = true
		for _ in 0 ..< 5 do testing.expect(t, ls(wt, web).ok, "listed")
		testing.expect_value(t, repo.runs, runs)
		repo.files_changed = false
	}

	// a listed worktree of a known project: listed, read, searched, by the user and a paired browser
	fs_project_files_cached(wt)
	viewport_wait_files(t, wt)
	for by in ([]Caller{user, web}) {
		r := ls(wt, by)
		testing.expect(t, r.ok && strings.contains(r.data, `"a.txt"`), r.error)
		testing.expect(t, ls(fmt.tprintf("%s/src", wt), by).ok, "a folder in it")
		f := run_command(Find_Files{root = wt, query = "main"}, by)
		testing.expect(t, f.ok && strings.contains(f.data, `"src/main.odin"`), f.error)
		testing.expect_value(t, json_path(f.data, "root"), wt)
	}
	// a script or control (list_dir is anyone's): as in the project
	for by in ([]Caller{{kind = .Script}, {kind = .Control}}) do testing.expect(t, ls(wt, by).ok && run_command(Find_Files{root = wt, query = "a"}, by).ok, "anyone's read")
	// a pi tab's bridge sends none of these; the check itself: no checkout reads at all, not even
	// its own project's (it keeps what fs_check gives it)
	_, _, pe := fs_check_read(wt, {kind = .Panel, tab_id = own_tab}, allow_root = true)
	testing.expect_value(t, pe, FS_NOT_IN_PROJECT)
	_, _, pe = fs_check_read(wt, {kind = .Panel, tab_id = plain_tab}, allow_root = true)
	testing.expect_value(t, pe, FS_NOT_IN_PROJECT)
	_, _, pe = fs_check_read(proj, {kind = .Panel, tab_id = own_tab}, allow_root = true)
	testing.expect_value(t, pe, "")
	// whoever is refused for the project is refused here too
	for by in ([]Caller{{}, {kind = .App}, {kind = .Tab_Host}, {kind = .Panel, tab_id = own_tab}}) {
		testing.expect(t, !ls(proj, by).ok && !ls(wt, by).ok, "not this caller")
	}

	// never .git in it
	testing.expect_value(t, ls(fmt.tprintf("%s/.git", wt), web).error, "not inside .git")
	testing.expect_value(t, run_command(Find_Files{root = fmt.tprintf("%s/src", wt), query = "main"}, web).error, "root must be a project folder")

	// a sibling folder, a worktree of a repository no project is in, a crafted .git file: no
	testing.expect_value(t, ls(fmt.tprintf("%s/..", plain), web).error, FS_NOT_IN_PROJECT)
	testing.expect_value(t, ls(base, web).error, FS_NOT_IN_PROJECT)
	testing.expect(t, rd_scan(other) || true)
	testing.expect_value(t, ls(other_wt, web).error, FS_NOT_IN_PROJECT)
	testing.expect(t, !run_command(Find_Files{root = other_wt, query = "o"}, web).ok, "an unknown repository's worktree")
	testing.expect_value(t, ls(fake, web).error, FS_NOT_IN_PROJECT)
	// Only a paired browser gets document access to a listed sibling. The
	// final component is a file here, so a link there must be checked too.
	file := fmt.tprintf("%s/a.txt", wt)
	for by in ([]Caller{{kind = .Control}, {kind = .Script}, {kind = .Panel, tab_id = own_tab}}) do testing.expect(t, !run_command(Doc_Open{path = file}, by).ok)
	outside := fmt.tprintf("%s/outside.txt", base)
	assert(tk_write(outside, "outside"))
	link := fmt.tprintf("%s/link", wt)
	assert(posix.symlink(strings.clone_to_cstring(outside, context.temp_allocator), strings.clone_to_cstring(link, context.temp_allocator)) == .OK)
	// A local editor may already have the document: its ID confers no access.
	refuse_doc :: proc(t: ^testing.T, path: string, web: Caller) {
		local := run_command(Doc_Open{path = path}, {kind = .UI})
		if !testing.expect(t, local.ok, local.error) do return
		id, ok := strconv.parse_u64(json_path(local.data, "doc_id"))
		assert(ok && id != 0)
		testing.expect(t, !run_command(Doc_Open{path = path}, web).ok, path)
		testing.expect(t, !run_command(Doc_Edit{doc_id = id, ops = []string{`{"at":0,"del":0,"ins":"x"}`}}, web).ok, path)
		testing.expect(t, !run_command(Doc_Save{doc_id = id}, web).ok, path)
	}
	for path in ([]string{outside, fmt.tprintf("%s/../outside.txt", wt), link, fmt.tprintf("%s/o.txt", other_wt), fmt.tprintf("%s/f.txt", fake)}) do refuse_doc(t, path, web)
	// made after the last scan: not until it is listed
	rd_git(proj, "worktree", "add", "-q", "-b", "late", late)
	testing.expect_value(t, ls(late, web).error, FS_NOT_IN_PROJECT)
	refuse_doc(t, fmt.tprintf("%s/a.txt", late), web)
	rd_scan(proj)
	testing.expect(t, ls(late, web).ok, "listed now")
	testing.expect(t, run_command(Doc_Open{path = fmt.tprintf("%s/a.txt", late)}, web).ok, "listed now")

	// a symlinked path resolves as for a root: the worktree's real path
	r := ls(alias, web)
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, json_path(r.data, "path"), wt)

	// writes there: refused for everyone (reads only), nothing made or changed
	a := fmt.tprintf("%s/a.txt", wt)
	refused :: proc(r: Result) -> bool {return !r.ok && r.error != "" && r.error != "needs_confirmation"}
	for by in ([]Caller{user, web}) {
		testing.expect(t, refused(run_command(Create_File{path = fmt.tprintf("%s/new.txt", wt)}, by)), "create_file")
		testing.expect(t, refused(run_command(Create_Dir{path = fmt.tprintf("%s/newdir", wt)}, by)), "create_dir")
		testing.expect(t, refused(run_command(Rename_Path{from = a, to = fmt.tprintf("%s/b.txt", wt)}, by)), "rename_path")
		testing.expect(t, refused(run_command(Delete_Path{path = a}, by)), "delete_path")
		testing.expect(t, refused(run_command(Fs_Copy{from = fmt.tprintf("%s/a.txt", proj), to = fmt.tprintf("%s/c.txt", wt)}, by)), "copy into it")
	}
	// copying out of it into the project: a browser never (the user here may copy in from anywhere:
	// fs_copy_outside_source, a Finder drop's rule, not this one)
	testing.expect(t, refused(run_command(Fs_Copy{from = a, to = fmt.tprintf("%s/c.txt", proj)}, web)), "copy out of it")
	testing.expect(t, !os.exists(fmt.tprintf("%s/new.txt", wt)) && !os.exists(fmt.tprintf("%s/c.txt", wt)) && !os.exists(fmt.tprintf("%s/c.txt", proj)), "nothing made")
	data, _ := os.read_entire_file(a, context.temp_allocator)
	testing.expect_value(t, string(data), "a\n")
}

// Only a project (or session) folder that is its repository's top gets its sibling checkouts: a
// project in a subfolder of a repository (a monorepo's package; a folder under a HOME that is a
// dotfiles repository) gets none, so the repository's top and the rest of it stay unreadable; a
// checkout at or above HOME never; a checkout in a credential place only for the user here.
@(test)
fs_read_only_from_a_repository_top :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	tmp := strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")
	if tmp == "" do tmp = "/tmp"
	made := fmt.tprintf("%s/dh-read2-%d", tmp, time.now()._nsec)
	os.make_directory_all(made)
	base := fs_real(made, context.allocator)
	defer os.remove_all(base)
	old_home := strings.clone(os.get_env("HOME", context.temp_allocator), context.temp_allocator)
	home := fmt.tprintf("%s/home", base)
	os.make_directory_all(home)
	os.set_env("HOME", home)
	os.set_env("GIT_CONFIG_NOSYSTEM", "1")
	defer {os.set_env("HOME", old_home); os.unset_env("GIT_CONFIG_NOSYSTEM")}
	web := Caller{kind = .UI, web = true}
	user := Caller{kind = .UI}
	ls :: proc(path: string, by: Caller) -> Result {return run_command(List_Dir{path = path}, by)}
	// a file's read check (fs_check_read: the rule list_dir and find_files read by)
	rf :: proc(path: string, by: Caller) -> Result {_, _, e := fs_check_read(path, by); return {ok = e == "", error = e}}

	// a monorepo: the project is a package folder, with a sibling worktree of the repository
	mono := fmt.tprintf("%s/mono", base)
	mono_wt := fmt.tprintf("%s/mono-wt", base)
	tk_write(fmt.tprintf("%s/pkg/a/a.txt", mono), "a\n")
	tk_write(fmt.tprintf("%s/pkg/b/secret.txt", mono), "b\n")
	if !rd_git(mono, "init", "-q") do return // no git here
	rd_git(mono, "add", ".")
	rd_git(mono, "commit", "-qm", "init")
	rd_git(mono, "worktree", "add", "-q", "-b", "mw", mono_wt)
	pkg := fmt.tprintf("%s/pkg/a", mono)
	append(&state.projects, Project{id = new_id(), group = .Projects, cwd = strings.clone(pkg), label = "a"})
	testing.expect(t, rd_scan(pkg), "scanned")
	testing.expect(t, ls(pkg, web).ok, "the project itself")
	for by in ([]Caller{user, web, {kind = .Script}}) {
		testing.expect_value(t, ls(mono, by).error, FS_NOT_IN_PROJECT)
		testing.expect_value(t, ls(fmt.tprintf("%s/pkg/b", mono), by).error, FS_NOT_IN_PROJECT)
		testing.expect(t, !run_command(Find_Files{root = mono, query = "secret"}, by).ok, "find_files at the repository's top")
		testing.expect_value(t, ls(mono_wt, by).error, FS_NOT_IN_PROJECT)
	}
	testing.expect(t, !rf(fmt.tprintf("%s/pkg/b/secret.txt", mono), web).ok, "another package's file")
	testing.expect(t, !rf(fmt.tprintf("%s/pkg/a/a.txt", mono_wt), web).ok, "the worktree's copy of the package")

	// HOME is a dotfiles repository; the project is a plain folder under it
	tk_write(fmt.tprintf("%s/.zsh_history", home), "history\n")
	tk_write(fmt.tprintf("%s/code/foo/f.txt", home), "f\n")
	rd_git(home, "init", "-q")
	rd_git(home, "add", ".zsh_history")
	rd_git(home, "commit", "-qm", "dotfiles")
	foo := fmt.tprintf("%s/code/foo", home)
	append(&state.projects, Project{id = new_id(), group = .Projects, cwd = strings.clone(foo), label = "foo"})
	rd_scan(foo)
	testing.expect(t, ls(foo, web).ok, "the project itself")
	testing.expect_value(t, ls(home, web).error, FS_NOT_IN_PROJECT)
	testing.expect(t, !rf(fmt.tprintf("%s/.zsh_history", home), web).ok, "HOME's files")
	testing.expect(t, !run_command(Find_Files{root = home, query = "zsh"}, web).ok, "find_files in HOME")
	// ... and a project that is a worktree of that repository (its own top): HOME is still never one
	dots := fmt.tprintf("%s/dots-wt", base)
	rd_git(home, "worktree", "add", "-q", "-b", "dw", dots)
	append(&state.projects, Project{id = new_id(), group = .Projects, cwd = strings.clone(dots), label = "dots"})
	testing.expect(t, rd_scan(dots), "scanned")
	testing.expect_value(t, ls(home, web).error, FS_NOT_IN_PROJECT)
	testing.expect(t, !rf(fmt.tprintf("%s/.zsh_history", home), web).ok, "HOME's files")

	// a normal project at its repository's top: its sibling worktree reads; one in a credential place
	// (a folder holding .credentials.json) only for the user here
	proj := fmt.tprintf("%s/proj", base)
	wt := fmt.tprintf("%s/proj-wt", base)
	cw := fmt.tprintf("%s/proj-cred", base)
	tk_write(fmt.tprintf("%s/a.txt", proj), "a\n")
	rd_git(proj, "init", "-q")
	rd_git(proj, "add", ".")
	rd_git(proj, "commit", "-qm", "init")
	rd_git(proj, "worktree", "add", "-q", "-b", "w1", wt)
	rd_git(proj, "worktree", "add", "-q", "-b", "w2", cw)
	tk_write(fmt.tprintf("%s/.credentials.json", cw), "{}\n")
	append(&state.projects, Project{id = new_id(), group = .Projects, cwd = strings.clone(proj), label = "proj"})
	testing.expect(t, rd_scan(proj), "scanned")
	for by in ([]Caller{user, web, {kind = .Script}, {kind = .Control}}) do testing.expect(t, ls(wt, by).ok, "a sibling worktree")
	testing.expect(t, rf(fmt.tprintf("%s/a.txt", wt), web).ok, "its file")
	testing.expect(t, ls(cw, user).ok, "the user here: a credential place reads as in a project")
	for by in ([]Caller{web, {kind = .Script}, {kind = .Control}}) do testing.expect_value(t, ls(cw, by).error, FS_NOT_IN_PROJECT)
	testing.expect(t, !rf(fmt.tprintf("%s/a.txt", cw), web).ok, "a credential place: not for a browser")
	// a pi tab's bridge: nothing beyond what it has today
	_, _, pe := fs_check_read(wt, {kind = .Panel, tab_id = 1}, allow_root = true)
	testing.expect_value(t, pe, FS_NOT_IN_PROJECT)
	// HOME unset: where HOME is cannot be told, so no checkout reads at all
	os.unset_env("HOME")
	testing.expect_value(t, ls(wt, web).error, FS_NOT_IN_PROJECT)
	testing.expect_value(t, ls(wt, user).error, FS_NOT_IN_PROJECT)
	os.set_env("HOME", home)
	testing.expect(t, ls(wt, web).ok, "HOME back")
}

// files_set_root follows the same rule (wt_sibling_err) for every caller: a project in a subfolder
// of its repository, or under a HOME that is a repository, never makes the repository's top (or
// HOME) a tree root; a repository-top project's sibling worktree still may; a saved choice that
// breaks the rule is dropped on restore and is never a root meanwhile.
@(test)
files_set_root_only_from_a_repository_top :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	tmp := strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")
	if tmp == "" do tmp = "/tmp"
	made := fmt.tprintf("%s/dh-setroot-%d", tmp, time.now()._nsec)
	os.make_directory_all(made)
	base := fs_real(made, context.allocator)
	defer os.remove_all(base)
	old_home := strings.clone(os.get_env("HOME", context.temp_allocator), context.temp_allocator)
	home := fmt.tprintf("%s/home", base)
	os.make_directory_all(home)
	os.set_env("HOME", home)
	os.set_env("GIT_CONFIG_NOSYSTEM", "1")
	defer {os.set_env("HOME", old_home); os.unset_env("GIT_CONFIG_NOSYSTEM")}
	callers := []Caller{{kind = .UI}, {kind = .Script}, {kind = .UI, web = true}, {kind = .Control}}
	set :: proc(b, p: string, by: Caller) -> Result {return run_command(Files_Set_Root{base = b, path = p}, by)}

	// a monorepo package project
	mono := fmt.tprintf("%s/mono", base)
	mono_wt := fmt.tprintf("%s/mono-wt", base)
	tk_write(fmt.tprintf("%s/pkg/a/a.txt", mono), "a\n")
	if !rd_git(mono, "init", "-q") do return // no git here
	rd_git(mono, "add", ".")
	rd_git(mono, "commit", "-qm", "init")
	rd_git(mono, "worktree", "add", "-q", "-b", "mw", mono_wt)
	pkg := fmt.tprintf("%s/pkg/a", mono)
	append(&state.projects, Project{id = new_id(), group = .Projects, cwd = strings.clone(pkg), label = "a"})
	testing.expect(t, rd_scan(pkg), "scanned")
	state.selected_project = state.projects[0].id
	local, _ := ui_view_json(&state, "files", {}, &Ui_Control_Plane{worktrees = wt_repo_for(pkg)})
	web, _ := ui_view_json(&state, "files", {web = true})
	testing.expect(t, strings.contains(local, `"worktree_switchable":false`) && strings.contains(local, mono_wt))
	testing.expect(t, strings.contains(web, `"worktree_switchable":false`) && !strings.contains(web, ui_web_root_id(mono_wt)))
	for by in callers {
		testing.expect(t, !set(pkg, mono, by).ok, "the repository's top from a package")
		testing.expect(t, !set(pkg, mono_wt, by).ok, "a sibling worktree from a package")
	}
	testing.expect(t, !set(pkg, mono, {kind = .Internal}).ok, "a restore too")
	testing.expect_value(t, len(state.files.checkouts), 0)

	// HOME is a dotfiles repository; a project under it
	tk_write(fmt.tprintf("%s/.zsh_history", home), "h\n")
	tk_write(fmt.tprintf("%s/code/foo/f.txt", home), "f\n")
	rd_git(home, "init", "-q")
	rd_git(home, "add", ".zsh_history")
	rd_git(home, "commit", "-qm", "dotfiles")
	foo := fmt.tprintf("%s/code/foo", home)
	append(&state.projects, Project{id = new_id(), group = .Projects, cwd = strings.clone(foo), label = "foo"})
	rd_scan(foo)
	for by in callers do testing.expect(t, !set(foo, home, by).ok, "HOME from a project under it")
	// a project that is HOME's repository's worktree (its own top): HOME is still never one
	dots := fmt.tprintf("%s/dots-wt", base)
	rd_git(home, "worktree", "add", "-q", "-b", "dw", dots)
	append(&state.projects, Project{id = new_id(), group = .Projects, cwd = strings.clone(dots), label = "dots"})
	testing.expect(t, rd_scan(dots), "scanned")
	for by in callers do testing.expect(t, !set(dots, home, by).ok, "HOME as a checkout")
	testing.expect_value(t, len(state.files.checkouts), 0)

	// a repository-top project and its sibling worktree: as today
	proj := fmt.tprintf("%s/proj", base)
	wt := fmt.tprintf("%s/proj-wt", base)
	tk_write(fmt.tprintf("%s/a.txt", proj), "a\n")
	rd_git(proj, "init", "-q")
	rd_git(proj, "add", ".")
	rd_git(proj, "commit", "-qm", "init")
	rd_git(proj, "worktree", "add", "-q", "-b", "w1", wt)
	append(&state.projects, Project{id = new_id(), group = .Projects, cwd = strings.clone(proj), label = "proj"})
	testing.expect(t, rd_scan(proj), "scanned")
	_, attached := core_attach_window(proc() {})
	assert(attached)
	defer core_detach_window()
	viewport_test_device("phone") // its first view predates the shared choice
	viewport_test_device("")
	r := set(proj, wt, {kind = .Script})
	testing.expect(t, r.ok, r.error)
	testing.expect(t, list_index(fs_roots(), wt) >= 0, "a root")
	viewport_test_device("phone")
	testing.expect(t, list_index(fs_roots(), wt) >= 0, "taking the view cannot revoke a checkout")
	phone := Caller{kind = .UI, web = true, web_device = viewport_live}
	testing.expect(t, set(proj, "", phone).ok)
	testing.expect(t, !strings.contains(workspace_json(), wt), "shared choice saved even while the Mac is parked")
	viewport_test_device("")
	testing.expect(t, list_index(fs_roots(), wt) < 0, "the Mac sees the phone's reset")
	viewport_test_device("phone")
	testing.expect(t, set(proj, wt, phone).ok)
	viewport_test_device("")
	testing.expect(t, list_index(fs_roots(), wt) >= 0 && files_root_for(proj) == wt, "shared checkout survives detach")
	// HOME unset: refused
	os.unset_env("HOME")
	testing.expect(t, !set(proj, wt, {kind = .UI}).ok, "HOME unset")
	os.set_env("HOME", home)

	// saved before this rule: a bad choice is never a root, and a restore drops it
	files_checkout_set(pkg, mono)
	files_checkout_set(foo, home)
	testing.expect(t, list_index(fs_roots(), mono) < 0 && list_index(fs_roots(), home) < 0, "never roots")
	testing.expect(t, !run_command(List_Dir{path = home}, {kind = .Script}).ok, "HOME not listed")
	saved := strings.clone(workspace_json(), context.temp_allocator)
	testing.expect(t, strings.contains(saved, mono), "saved as it was")
	state = State{}
	workspace_restore(saved)
	rd_scan(proj)
	has :: proc(p: string) -> bool {
		for c in state.files.checkouts do if c.path == p do return true
		return false
	}
	testing.expect(t, !has(mono) && !has(home), "dropped on restore")
	testing.expect(t, has(wt), "the good one kept")
}
