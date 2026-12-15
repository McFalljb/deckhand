package core

// The file commands' guards (fs_model.odin): a rename that changes only a name's case, a
// credential's name kept from callers other than the user here, a running tab's folder, the
// Linux core's XDG Trash (trash_xdg.odin), and where the Files tree's new-name row goes.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"

// A clean State with one project in a fresh temp folder (real path).
@(private = "file")
gsetup :: proc(t: ^testing.T, tag: string) -> string {
	tk_state(t)
	dir := strings.clone(tk_dir(t, fmt.tprintf("dhx-%s", tag)))
	append(&state.projects, Project{id = new_id(), cwd = dir, label = "proj"})
	return dir
}

@(private = "file")
gwrite :: proc(path: string) {_ = os.write_entire_file(path, transmute([]u8)string("x"))}

@(private = "file")
listed :: proc(dir, name: string) -> bool {
	entries, _ := os.read_all_directory_by_path(dir, context.temp_allocator)
	for e in entries do if e.name == name do return true
	return false
}

@(test)
fs_rename_case_only :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := gsetup(t, "case")
	UI :: Caller{kind = .UI}
	gwrite(fmt.tprintf("%s/readme.md", dir))
	err := fs_rename(fmt.tprintf("%s/readme.md", dir), fmt.tprintf("%s/README.md", dir), UI)
	testing.expect_value(t, err, "")
	testing.expect(t, listed(dir, "README.md") && !listed(dir, "readme.md"), "the new spelling is on disk")
	// a real collision stays refused: another file whose name differs only in case
	gwrite(fmt.tprintf("%s/b.txt", dir))
	if os.exists(fmt.tprintf("%s/B.TXT", dir)) { 	// a volume that ignores case
		gwrite(fmt.tprintf("%s/other.txt", dir))
		testing.expect_value(t, fs_rename(fmt.tprintf("%s/other.txt", dir), fmt.tprintf("%s/B.TXT", dir), UI), "the new name already exists")
	} else { 	// one that keeps case: B.TXT is a name of its own
		gwrite(fmt.tprintf("%s/B.TXT", dir))
		testing.expect_value(t, fs_rename(fmt.tprintf("%s/b.txt", dir), fmt.tprintf("%s/B.TXT", dir), UI), "the new name already exists")
	}
	testing.expect(t, !fs_case_only_rename(fmt.tprintf("%s/README.md", dir), fmt.tprintf("%s/b.txt", dir)), "another name")
}

// pi's agent folder inside a project (PI_CODING_AGENT_DIR), for the tests below; restored by the
// returned proc's caller.
@(private = "file")
agent_in :: proc(t: ^testing.T, dir: string) -> (agent: string) {
	agent = fmt.tprintf("%s/agent", dir)
	os.make_directory_all(agent)
	tk_env(t, "PI_CODING_AGENT_DIR", agent)
	return
}

@(test)
fs_rename_keeps_credential_names :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := gsetup(t, "cred")
	// a credential by its name only (Claude's account file's backup; no place around it)
	os.make_directory_all(fmt.tprintf("%s/sub", dir))
	bak := fmt.tprintf("%s/sub/.claude.json.backup", dir)
	plain := fmt.tprintf("%s/sub/x.txt", dir)
	gwrite(bak)
	others := []Caller{{kind = .Control}, {kind = .Script}, {kind = .UI, web = true}, {kind = .UI, hub = true}, {kind = .Panel, tab_id = 7, claude = true}}
	for c in others {
		e := fs_rename(bak, plain, c)
		if c.kind == .Panel do testing.expect(t, e != "", "a tab's agent: refused (outside its own folder or by name)")
		else do testing.expect_value(t, e, CREDENTIAL_RENAME_REFUSED)
		testing.expect(t, os.exists(bak) && !os.exists(plain), "not moved")
	}
	// a key by its name (show_secret) too
	key := fmt.tprintf("%s/server.pem", dir)
	gwrite(key)
	testing.expect_value(t, fs_rename(key, fmt.tprintf("%s/k.txt", dir), Caller{kind = .Control}), CREDENTIAL_RENAME_REFUSED)
	// to another credential's name: still hidden, so allowed
	old := fmt.tprintf("%s/sub/.claude.json.old", dir)
	testing.expect_value(t, fs_rename(bak, old, Caller{kind = .Control}), "")
	// the user at this window may
	testing.expect_value(t, fs_rename(old, plain, Caller{kind = .UI}), "")
	testing.expect(t, os.exists(plain), "renamed by the user")
	// the other way round is no secret's business; nor is a project's .env (an ordinary file)
	testing.expect_value(t, fs_rename(plain, fmt.tprintf("%s/sub/y.txt", dir), Caller{kind = .Control}), "")
	env := fmt.tprintf("%s/.env", dir)
	gwrite(env)
	testing.expect_value(t, fs_rename(env, fmt.tprintf("%s/env.txt", dir), Caller{kind = .Control}), "")
	// pi's sign-in in its agent folder: the folder is a credential place (fs_credential_places_one_rule)
	agent := agent_in(t, dir)
	gwrite(fmt.tprintf("%s/auth.json", agent))
	testing.expect_value(t, fs_rename(fmt.tprintf("%s/auth.json", agent), fmt.tprintf("%s/a.txt", dir), Caller{kind = .Control}), CREDENTIAL_PLACE_REFUSED)
}

@(test)
fs_guard_running_tab_folder :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := gsetup(t, "busy")
	saved := fs_trash_fn
	defer fs_trash_fn = saved
	fs_trash_fn = proc(path: string) -> bool {return os.rename(path, fmt.tprintf("%s.trashed", path)) == nil}
	wt := fmt.tprintf("%s/wt", dir)
	os.make_directory_all(fmt.tprintf("%s/inner", wt))
	os.make_directory_all(fmt.tprintf("%s/free", dir))
	s := Open_Session{id = new_id(), project_id = state.projects[0].id, cwd = strings.clone(dir)}
	append(&s.tabs, Tab{id = new_id(), kind = Pi_Tab{}, title = "pi", status = .Exited})
	append(&s.tabs, Tab{id = new_id(), kind = Shell_Tab{}, title = "build shell", status = .Running, cwd = strings.clone(fmt.tprintf("%s/inner", wt))})
	append(&state.open_sessions, s)
	UI :: Caller{kind = .UI}
	e := fs_rename(wt, fmt.tprintf("%s/wt2", dir), UI)
	testing.expect(t, strings.contains(e, "build shell") && strings.contains(e, "running"), e)
	testing.expect(t, os.is_dir(wt), "not renamed")
	e = fs_delete(wt, UI)
	testing.expect(t, strings.contains(e, "build shell"), e)
	testing.expect(t, os.is_dir(wt), "not deleted")
	// anyone else is not told which tab (nor its session)
	e = fs_rename(wt, fmt.tprintf("%s/wt2", dir), Caller{kind = .Control})
	testing.expect_value(t, e, FS_IN_USE)
	// another spelling of the folder on a volume that ignores case is the same folder
	if os.exists(fmt.tprintf("%s/WT", dir)) {
		e = fs_rename(fmt.tprintf("%s/WT", dir), fmt.tprintf("%s/wt3", dir), UI)
		testing.expect(t, strings.contains(e, "build shell"), e)
	}
	// a folder no running tab is in: fine; nor does an exited tab hold one
	testing.expect_value(t, fs_rename(fmt.tprintf("%s/free", dir), fmt.tprintf("%s/free2", dir), UI), "")
	state.open_sessions[0].tabs[1].status = .Exited
	testing.expect_value(t, fs_delete(wt, UI), "")
}

@(test)
fs_trash_xdg_home_trash :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	scratch := fmt.tprintf("%s/dhx-xdg-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec)
	os.make_directory_all(fmt.tprintf("%s/data", scratch))
	os.make_directory_all(fmt.tprintf("%s/work", scratch))
	defer os.remove_all(scratch)
	scratch = fs_real(scratch)
	old := os.get_env("XDG_DATA_HOME", context.temp_allocator)
	os.set_env("XDG_DATA_HOME", fmt.tprintf("%s/data", scratch))
	defer {if old != "" do os.set_env("XDG_DATA_HOME", old); else do os.unset_env("XDG_DATA_HOME")}
	testing.expect_value(t, trash_xdg_dir(), fmt.tprintf("%s/data/Trash", scratch))
	f := fmt.tprintf("%s/work/a b%%.txt", scratch)
	gwrite(f)
	testing.expect_value(t, trash_xdg(f), "")
	testing.expect(t, !os.exists(f), "moved")
	testing.expect(t, os.exists(fmt.tprintf("%s/data/Trash/files/a b%%.txt", scratch)), "in files/")
	data, ok := os.read_entire_file(fmt.tprintf("%s/data/Trash/info/a b%%.txt.trashinfo", scratch), context.temp_allocator)
	testing.expect(t, ok == nil, "its info file")
	text := string(data)
	testing.expect(t, strings.has_prefix(text, "[Trash Info]\nPath="), text)
	testing.expect(t, strings.contains(text, "/work/a%20b%25.txt\n"), text)
	testing.expect(t, strings.contains(text, "\nDeletionDate=2"), text)
	// the same name again: a name of its own; a folder too
	gwrite(f)
	testing.expect_value(t, trash_xdg(f), "")
	testing.expect(t, os.exists(fmt.tprintf("%s/data/Trash/files/a b%%.txt.2", scratch)), "a unique name")
	testing.expect(t, os.exists(fmt.tprintf("%s/data/Trash/info/a b%%.txt.2.trashinfo", scratch)), "and its info")
	d := fmt.tprintf("%s/work/dir", scratch)
	os.make_directory_all(fmt.tprintf("%s/sub", d))
	testing.expect_value(t, trash_xdg(d), "")
	testing.expect(t, os.is_dir(fmt.tprintf("%s/data/Trash/files/dir/sub", scratch)), "a folder")
	testing.expect_value(t, trash_xdg(fmt.tprintf("%s/work/gone", scratch)), "no such file or folder")
	// fs_delete says why the platform's Trash refused (another disk), and deletes nothing
	dir := gsetup(t, "xdgdel")
	saved := fs_trash_fn
	defer fs_trash_fn = saved
	fs_trash_fn = proc(path: string) -> bool {fs_trash_why = TRASH_OTHER_DISK; return false}
	g := fmt.tprintf("%s/keep.txt", dir)
	gwrite(g)
	testing.expect_value(t, fs_delete(g, Caller{kind = .UI}), TRASH_OTHER_DISK)
	testing.expect(t, os.exists(g), "still there")
	fs_trash_fn = proc(path: string) -> bool {return false}
	testing.expect_value(t, fs_delete(g, Caller{kind = .UI}), "could not move it to the Trash")
}

@(test)
files_new_row_place :: proc(t: ^testing.T) {
	rows := []Files_Row{
		{path = "/p/a", name = "a", kind = .Dir, expanded = true},
		{path = "/p/a/b", name = "b", depth = 1, kind = .Dir},
		{path = "/p/a/f.txt", name = "f.txt", depth = 1, kind = .File},
		{path = "/p/z.txt", name = "z.txt", kind = .File},
	}
	i, d := files_new_row_at(rows, "/p", "/p")
	testing.expect(t, i == 0 && d == 0, "the root: the first row")
	i, d = files_new_row_at(rows, "/p", "/p/a")
	testing.expect(t, i == 1 && d == 1, "an open folder: its first child")
	i, d = files_new_row_at(rows, "/p", "/p/a/b")
	testing.expect(t, i == 2 && d == 2, "a closed folder: below its row, one deeper")
	i, _ = files_new_row_at(rows, "/p", "/p/a/c")
	testing.expect_value(t, i, -1)
	i, _ = files_new_row_at(rows, "/p", "/p/z.txt")
	testing.expect_value(t, i, -1)
	i, d = files_new_row_at(nil, "/p", "/p")
	testing.expect(t, i == 0 && d == 0, "an empty tree")
}

// A credential's name in another case is a credential's name: a case-only rename (auth.json to
// AUTH.JSON) keeps it. The target is judged by its name as typed
// (on a volume that ignores case, AUTH.JSON's real path is still auth.json until the rename).
@(test)
fs_credential_names_ignore_case :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := gsetup(t, "credcase")
	agent := agent_in(t, dir)
	testing.expect(t, settings_credential(fmt.tprintf("%s/AUTH.JSON", agent)), "AUTH.JSON")
	testing.expect(t, settings_credential(fmt.tprintf("%s/Models-Store.Json", agent)), "Models-Store.Json")
	testing.expect(t, settings_credential(fmt.tprintf("%s/x/.CODEX/Auth.json", dir)), ".CODEX/Auth.json")
	testing.expect(t, settings_credential(fmt.tprintf("%s/.CREDENTIALS.JSON", dir)), ".CREDENTIALS.JSON")
	ctl := Caller{kind = .Control}
	// a credential by name only, case-only renamed: still one, never to a plain name
	os.make_directory_all(fmt.tprintf("%s/sub", dir))
	for pair in ([][2]string{{".claude.json.bak", ".CLAUDE.JSON.BAK"}, {".claude.json.old", ".Claude.Json.Old"}}) {
		from, to := fmt.tprintf("%s/sub/%s", dir, pair[0]), fmt.tprintf("%s/sub/%s", dir, pair[1])
		gwrite(from)
		testing.expect_value(t, fs_rename(from, to, ctl), "")
		testing.expect(t, listed(fmt.tprintf("%s/sub", dir), pair[1]), pair[1])
		testing.expect(t, settings_credential(to), pair[1])
		testing.expect_value(t, fs_rename(to, fmt.tprintf("%s/sub/plain.txt", dir), ctl), CREDENTIAL_RENAME_REFUSED)
		os.remove(to)
	}
}

// A project's .env is an ordinary file: listed, opened by `deckhand show`; whoever reaches these
// can run a shell in the project anyway.
@(test)
fs_env_files_are_ordinary :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := gsetup(t, "envok")
	for n in ([]string{".env", ".env.local", ".ENV"}) do testing.expect(t, !settings_credential(fmt.tprintf("%s/%s", dir, n)), n)
	env := fmt.tprintf("%s/.env", dir)
	_ = os.write_entire_file(env, transmute([]u8)string("K=V\n"))
	data, err := fs_list_json(dir, Caller{kind = .UI}, false)
	testing.expect(t, err == "" && strings.contains(data, `"name":".env"`), data)
	testing.expect_value(t, show_file_peek(env), "")
}

// A folder at or above a place whose files are credentials by where they are (pi's agent dir, a
// .codex folder holding auth.json) is renamed only by the user here.
@(test)
fs_rename_keeps_credential_places :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := gsetup(t, "credplace")
	tk_env_keep(t, "PI_CODING_AGENT_DIR")
	os.make_directory_all(fmt.tprintf("%s/tools/agent", dir))
	os.set_env("PI_CODING_AGENT_DIR", fmt.tprintf("%s/tools/agent", dir))
	gwrite(fmt.tprintf("%s/tools/agent/auth.json", dir))
	os.make_directory_all(fmt.tprintf("%s/x/.codex", dir))
	gwrite(fmt.tprintf("%s/x/.codex/auth.json", dir))
	os.make_directory_all(fmt.tprintf("%s/free", dir))
	ctl := Caller{kind = .Control}
	testing.expect_value(t, fs_rename(fmt.tprintf("%s/tools", dir), fmt.tprintf("%s/tools2", dir), ctl), CREDENTIAL_PLACE_REFUSED)
	testing.expect_value(t, fs_rename(fmt.tprintf("%s/tools/agent", dir), fmt.tprintf("%s/tools/a2", dir), ctl), CREDENTIAL_PLACE_REFUSED)
	testing.expect_value(t, fs_rename(fmt.tprintf("%s/x/.codex", dir), fmt.tprintf("%s/x/codex", dir), ctl), CREDENTIAL_PLACE_REFUSED)
	testing.expect_value(t, fs_rename(fmt.tprintf("%s/free", dir), fmt.tprintf("%s/free2", dir), ctl), "")
	testing.expect_value(t, fs_rename(fmt.tprintf("%s/x/.codex", dir), fmt.tprintf("%s/x/codex", dir), Caller{kind = .UI}), "")
}

// .git in any case is .git (a volume that ignores case opens .GIT as .git).
@(test)
fs_check_git_any_case :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := gsetup(t, "gitcase")
	for p in ([]string{".GIT", ".Git/config", "sub/.gIt/HEAD"}) {
		_, _, e := fs_check(fmt.tprintf("%s/%s", dir, p), Caller{kind = .UI})
		testing.expect_value(t, e, "not inside .git")
	}
	_, e := fs_create_dir(fmt.tprintf("%s/.GIT", dir), Caller{kind = .UI})
	testing.expect_value(t, e, "not inside .git")
	_, _, e2 := fs_check(fmt.tprintf("%s/.github/x", dir), Caller{kind = .UI})
	testing.expect_value(t, e2, "")
}

// The home trash is made with its parents (a fresh host has no ~/.local/share), 0700.
@(test)
fs_trash_xdg_makes_parents :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	scratch := tk_dir(t, "dhx-xdgp")
	old := os.get_env("XDG_DATA_HOME", context.temp_allocator)
	os.set_env("XDG_DATA_HOME", fmt.tprintf("%s/fresh/.local/share", scratch))
	defer {if old != "" do os.set_env("XDG_DATA_HOME", old); else do os.unset_env("XDG_DATA_HOME")}
	f := fmt.tprintf("%s/a.txt", scratch)
	gwrite(f)
	testing.expect_value(t, trash_xdg(f), "")
	testing.expect(t, os.exists(fmt.tprintf("%s/fresh/.local/share/Trash/files/a.txt", scratch)), "moved")
	k, st := path_stat(fmt.tprintf("%s/fresh/.local/share/Trash/files", scratch))
	testing.expect(t, k == .Dir && st.mode & 0o077 == 0, "0700")
}

// One rule for credential places (pi's agent folder, Claude's config folders and any folder
// holding .credentials.json or .claude.json, Codex's homes, a .codex folder holding auth.json):
// for anyone but the user here, a rename whose source or target is at, above or inside one is
// refused, and so is a delete there. A project that is HOME itself keeps working elsewhere.
@(test)
fs_credential_places_one_rule :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	home := gsetup(t, "homeproj") // the project is the (fake) home folder
	tk_env(t, "HOME", home)
	tk_env_unset(t, "PI_CODING_AGENT_DIR")
	for d in ([]string{".pi/agent/sessions", ".claude/projects", ".codex/sessions", "work/prof", "proj"}) do os.make_directory_all(fmt.tprintf("%s/%s", home, d))
	gwrite(fmt.tprintf("%s/.pi/agent/sessions/s.jsonl", home))
	gwrite(fmt.tprintf("%s/.claude/projects/p.jsonl", home))
	gwrite(fmt.tprintf("%s/.codex/sessions/c.jsonl", home))
	gwrite(fmt.tprintf("%s/.codex/auth.json", home))
	gwrite(fmt.tprintf("%s/work/prof/.claude.json", home)) // another Claude profile's folder
	gwrite(fmt.tprintf("%s/work/prof/history.jsonl", home))
	gwrite(fmt.tprintf("%s/.claude.json", home)) // HOME holds one too: HOME is never a place
	gwrite(fmt.tprintf("%s/proj/a.txt", home))
	ctl := Caller{kind = .Control}
	p :: proc(home, rel: string) -> string {return fmt.tprintf("%s/%s", home, rel)}
	// moved out of a place
	testing.expect_value(t, fs_rename(p(home, ".pi/agent/sessions"), p(home, "proj/s"), ctl), CREDENTIAL_PLACE_REFUSED)
	testing.expect_value(t, fs_rename(p(home, ".claude/projects"), p(home, "proj/c"), ctl), CREDENTIAL_PLACE_REFUSED)
	testing.expect_value(t, fs_rename(p(home, ".codex/sessions"), p(home, "proj/x"), ctl), CREDENTIAL_PLACE_REFUSED)
	testing.expect_value(t, fs_rename(p(home, "work/prof/history.jsonl"), p(home, "proj/h.jsonl"), ctl), CREDENTIAL_PLACE_REFUSED)
	// a marker renamed (the folder would stop being Claude's), or trashed
	testing.expect_value(t, fs_rename(p(home, "work/prof/.claude.json"), p(home, "work/prof/.claude.json.bak"), ctl), CREDENTIAL_PLACE_REFUSED)
	testing.expect_value(t, fs_delete(p(home, "work/prof/.claude.json"), ctl), CREDENTIAL_PLACE_REFUSED)
	// a place's folder above it renamed; a file moved in from outside
	testing.expect_value(t, fs_rename(p(home, ".pi"), p(home, "pi2"), ctl), CREDENTIAL_PLACE_REFUSED)
	testing.expect_value(t, fs_rename(p(home, "proj/a.txt"), p(home, ".claude/projects/a.txt"), ctl), CREDENTIAL_PLACE_REFUSED)
	// elsewhere in the HOME project: ordinary
	testing.expect_value(t, fs_rename(p(home, "proj/a.txt"), p(home, "proj/b.txt"), ctl), "")
	testing.expect_value(t, fs_rename(p(home, "proj"), p(home, "proj2"), ctl), "")
	// the user here may
	testing.expect_value(t, fs_rename(p(home, "work/prof/.claude.json"), p(home, "work/prof/.claude.json.bak"), Caller{kind = .UI}), "")
}

// fs_real_memo (settings_file_rows): each path resolves once, to what fs_real gives without it (a
// link, a missing tail under it, a relative path, "/"); a link moved meanwhile keeps the memo's
// answer until it is gone, then fs_real looks again.
@(test)
fs_real_memo_same_answers :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root := fs_real(fmt.tprintf("%s/dh-frm-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec))
	defer os.remove_all(root)
	for d in ([]string{"a", "b"}) do os.make_directory_all(fmt.tprintf("%s/%s", root, d))
	link := fmt.tprintf("%s/l", root)
	testing.expect(t, os.symlink(fmt.tprintf("%s/a", root), link) == nil, "the link")
	paths := []string{link, fmt.tprintf("%s/missing/x", link), "/", "rel/x"}
	want := make([]string, len(paths), context.temp_allocator)
	for p, i in paths do want[i] = fs_real(p)
	testing.expect_value(t, want[0], fmt.tprintf("%s/a", root))
	memo := make(map[string]string, context.temp_allocator)
	fs_real_memo = &memo
	defer fs_real_memo = nil
	for _ in 0 ..< 2 do for p, i in paths do testing.expect_value(t, fs_real(p), want[i])
	os.remove(link)
	testing.expect(t, os.symlink(fmt.tprintf("%s/b", root), link) == nil, "the link again")
	testing.expect_value(t, fs_real(link), want[0])
	fs_real_memo = nil
	testing.expect_value(t, fs_real(link), fmt.tprintf("%s/b", root))
}

// An explicit Settings search reads the project's .pi afresh, never through a link
// to another tree and never including secret-looking files or folders.
@(test)
settings_scan_project_files :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root := gsetup(t, "settings-scan")
	tk_env(t, "HOME", root)
	tk_env_unset(t, "PI_CODING_AGENT_DIR")
	project := fmt.tprintf("%s/project", root)
	pi := fmt.tprintf("%s/.pi", project)
	outside := fmt.tprintf("%s/outside", root)
	os.make_directory_all(project)
	os.make_directory_all(outside)
	gwrite(fmt.tprintf("%s/other.md", outside))
	testing.expect(t, os.symlink(outside, pi) == nil)
	testing.expect_value(t, len(settings_scan_files(nil, project)), 0)
	os.remove(pi)
	os.make_directory_all(fmt.tprintf("%s/secrets", pi))
	for name in ([]string{"notes.md", "secrets/private.txt", "secret.json"}) do gwrite(fmt.tprintf("%s/%s", pi, name))
	testing.expect(t, os.symlink(outside, fmt.tprintf("%s/link", pi)) == nil)
	files := settings_scan_files(nil, project)
	testing.expect(t, len(files) == 1 && files[0] == fmt.tprintf("%s/notes.md", pi))
	gwrite(fmt.tprintf("%s/new.md", pi))
	testing.expect_value(t, len(settings_scan_files(nil, project)), 2)
	entries, err := fs_read_names(pi, 1)
	testing.expect(t, err == nil && len(entries) == 1, "stop partway through a directory at the scan budget")
}

// settings_file_rows gives fs_real its memo for the call only: none is left behind, and a caller's
// own memo is back afterwards with nothing written to it.
@(test)
settings_file_rows_memo_is_the_calls :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator() // settings_file_rows may fill the global checklist (harness_items)
	tk_home(t, tk_dir(t, "sfr-memo"))
	testing.expect(t, fs_real_memo == nil, "no memo before the call")
	_ = settings_file_rows()
	testing.expect(t, fs_real_memo == nil, "no memo left behind")
	outer := make(map[string]string, context.temp_allocator)
	fs_real_memo = &outer
	defer fs_real_memo = nil
	_ = settings_file_rows()
	testing.expect(t, fs_real_memo == &outer, "the caller's memo is back")
	testing.expect_value(t, len(outer), 0)
}
