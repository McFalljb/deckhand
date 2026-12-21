package main

// The Changes tab through the command layer (changes.odin): a temp
// repository with a fake HOME (never the user's git config or repos), on a
// branch one commit ahead of main, with every kind of uncommitted change.
// The scan (grouping, counts, staged state, the branch's commits), diff
// reading (headers dropped, untracked files, the line cap, the new file's
// line at a hunk), credential and binary files never read, caller rules,
// stage and unstage, discard's confirmations (two for a file git does not
// have), and commit running the user's hooks while reads never do.

import "base:runtime"
import "core:c"
import "core:fmt"
import "core:os"
import "core:sys/posix"
import "core:strings"
import "core:testing"
import "core:time"
import "core"

when ODIN_OS == .Darwin {
	foreign import ch_sys "system:System"
	@(default_calling_convention = "c")
	foreign ch_sys {
		@(link_name = "clonefile")
		ch_darwin_clonefile :: proc(src, dst: cstring, flags: u32) -> c.int ---
	}
}

@(private = "file")
ch_tmpl_repo: string

@(private = "file")
ch_clone_dir :: proc(src, dst: string) -> bool {
	when ODIN_OS == .Darwin {
		if ch_darwin_clonefile(strings.clone_to_cstring(src, context.temp_allocator), strings.clone_to_cstring(dst, context.temp_allocator), 0) == 0 do return true
		_, ok := core.run_bounded("", {"/bin/cp", "-pR", src, dst}, core.GIT_TIMEOUT)
		return ok
	} else {
		_, ok := core.run_bounded("", {"cp", "-a", src, dst}, core.GIT_TIMEOUT)
		return ok
	}
}

@(private = "file")
ch_ensure_template :: proc(tmp: string) -> bool {
	if ch_tmpl_repo != "" && os.is_dir(ch_tmpl_repo) do return true
	tdir := fmt.tprintf("%s/deckhand-changes-tmpl-%d-%d", strings.trim_right(tmp, "/"), posix.getpid(), time.now()._nsec)
	os.make_directory_all(tdir)
	r := fmt.aprintf("%s/proj", tdir)
	os.make_directory_all(r)
	if !git_ok(r, "init", "-q") do return false
	put(fmt.tprintf("%s/a.txt", r), "one\ntwo\nthree\n")
	put(fmt.tprintf("%s/b.txt", r), "b\n")
	put(fmt.tprintf("%s/gone.txt", r), "gone\n")
	put(fmt.tprintf("%s/old.txt", r), "rename me\nkeep these lines\nso git sees a rename\n")
	put(fmt.tprintf("%s/bin.dat", r), "\x00\x01\x02binary")
	git_ok(r, "add", ".")
	git_ok(r, "commit", "-qm", "init")
	git_ok(r, "branch", "-M", "main")
	// the branch: one commit ahead of main
	git_ok(r, "checkout", "-q", "-b", "feature")
	put(fmt.tprintf("%s/f.txt", r), "feature\n")
	put(fmt.tprintf("%s/a.txt", r), "one\ntwo\nthree\nfour\n")
	git_ok(r, "add", ".")
	git_ok(r, "commit", "-qm", "feature work")
	// uncommitted: modified, staged, deleted, renamed, added, untracked, a credential, binary, a long file
	put(fmt.tprintf("%s/a.txt", r), "one\nTWO\nthree\nfour\n")
	put(fmt.tprintf("%s/b.txt", r), "b changed\n")
	git_ok(r, "add", "b.txt")
	os.remove(fmt.tprintf("%s/gone.txt", r))
	git_ok(r, "mv", "old.txt", "new.txt")
	put(fmt.tprintf("%s/added.txt", r), "added\n")
	git_ok(r, "add", "added.txt")
	put(fmt.tprintf("%s/untracked.txt", r), "u1\nu2\n")
	put(fmt.tprintf("%s/.env", r), "TOKEN=not-a-real-secret-value\n")
	put(fmt.tprintf("%s/bin.dat", r), "\x00\x01\x02binary changed")
	big := strings.builder_make(context.temp_allocator)
	for i in 0 ..< 12000 do fmt.sbprintf(&big, "line %d\n", i)
	put(fmt.tprintf("%s/big.txt", r), strings.to_string(big))
	ch_tmpl_repo = r
	return true
}

@(private = "file")
Ch_Fixture :: struct {
	root, repo, trash: string,
	old_home:          string,
	old_shell:         string,
	had_shell:         bool,
	tab:               u64,
}

@(private = "file")
git_ok :: proc(dir: string, args: ..string) -> bool {
	full := make([dynamic]string, context.temp_allocator)
	append(&full, "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main")
	append(&full, ..args)
	_, ok := core.git_run(dir, ..full[:])
	return ok
}

@(private = "file")
put :: proc(path, text: string) {_ = os.write_entire_file(path, transmute([]u8)text)}

@(private = "file")
fixture_trash: string
@(private = "file")
saved_trash_fn: proc(path: string) -> bool

@(private = "file")
ch_setup :: proc() -> (f: Ch_Fixture, ok: bool) {
	context.allocator = tk_window_reset()
	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	made := fmt.tprintf("%s/deckhand-changes-test-%d", strings.trim_right(tmp, "/"), time.now()._nsec)
	os.make_directory_all(made)
	f.root = core.fs_real(made, context.allocator)
	ensure(strings.contains(f.root, "/deckhand-changes-test-") && os.is_directory(f.root), "changes tests: no temp folder")
	f.old_home = strings.clone(os.get_env("HOME", context.temp_allocator))
	old_shell, had_shell := os.lookup_env("SHELL", context.temp_allocator)
	f.old_shell, f.had_shell = strings.clone(old_shell), had_shell
	os.set_env("SHELL", "/bin/sh")
	os.make_directory_all(fmt.tprintf("%s/home", f.root))
	os.set_env("HOME", fmt.tprintf("%s/home", f.root))
	os.set_env("GIT_CONFIG_NOSYSTEM", "1")
	f.trash = fmt.aprintf("%s/trash", f.root)
	os.make_directory_all(f.trash)
	fixture_trash = f.trash
	saved_trash_fn = core.fs_trash_fn
	core.fs_trash_fn = proc(path: string) -> bool {
		return os.rename(path, fmt.tprintf("%s/%d-%s", fixture_trash, time.now()._nsec, strings.trim_prefix(path[strings.last_index_byte(path, '/') + 1:], "."))) == nil
	}
	f.repo = fmt.aprintf("%s/proj", f.root)
	if !ch_ensure_template(tmp) || !ch_clone_dir(ch_tmpl_repo, f.repo) do return f, false
	append(&state.projects, core.Project{id = core.new_id(), cwd = strings.clone(f.repo), label = "proj"})
	s := core.Open_Session{id = core.new_id(), pi_session_id = strings.clone("c-1"), project_id = state.projects[0].id, cwd = strings.clone(f.repo)}
	append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi", status = .Exited})
	s.active_tab = s.tabs[0].id
	append(&state.open_sessions, s)
	state.current_session = s.id
	return f, true
}

@(private = "file")
ch_teardown :: proc(f: Ch_Fixture) {
	for &s in state.open_sessions do for tab in s.tabs do core.drop_term(tab.id)
	for r in core.changes_repos {
		for r.loading {
			core.inbox_drain()
			time.sleep(5 * time.Millisecond)
		}
	}
	clear(&core.changes_repos) // (leaked per test: small)
	os.set_env("HOME", f.old_home)
	if f.had_shell do os.set_env("SHELL", f.old_shell)
	else do os.unset_env("SHELL")
	os.unset_env("GIT_CONFIG_NOSYSTEM")
	core.fs_trash_fn = saved_trash_fn
	os.remove_all(f.root)
}

// Lets the workers run until the checkout's scan and the tab's diff and
// action are done.
@(private = "file")
settle :: proc(f: Ch_Fixture) -> ^core.Changes_Repo {
	r := core.changes_repo(f.repo)
	for _ in 0 ..< 1000 {
		core.changes_ask(r)
		core.changes_tick()
		core.inbox_drain()
		v := core.changes_view(f.tab)
		if r.loaded && !r.loading && !r.stale && (v == nil || (!v.diff_loading && v.busy == "")) do break
		time.sleep(5 * time.Millisecond)
	}
	return r
}

@(private = "file")
open_tab :: proc(t: ^testing.T, f: ^Ch_Fixture) -> ^core.Changes_View {
	res := core.run_command(core.Changes_Open{}, {kind = .UI})
	testing.expect(t, res.ok, res.error)
	f.tab = res.created_id
	settle(f^)
	return core.changes_view(f.tab)
}

@(private = "file")
find :: proc(r: ^core.Changes_Repo, path: string, scope := core.Change_Scope.Uncommitted) -> core.Change_File {
	if f := core.changes_find(r, path, scope); f != nil do return f^
	return {}
}

@(test)
changes_scan_groups_and_counts :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f, ok := ch_setup()
	defer ch_teardown(f)
	if !ok do return
	v := open_tab(t, &f)
	r := core.changes_repo(f.repo)
	if !testing.expect(t, v != nil && r != nil && r.loaded, "scanned") do return
	testing.expect_value(t, r.branch, "feature")
	testing.expect_value(t, r.default_branch, "main")
	testing.expect_value(t, r.ahead, 1)
	a := find(r, "a.txt")
	testing.expect(t, a.status == 'M' && a.staged == .None && a.unstaged && a.added == 1 && a.removed == 1, fmt.tprint(a))
	b := find(r, "b.txt")
	testing.expect(t, b.status == 'M' && b.staged == .All && !b.unstaged, fmt.tprint(b))
	testing.expect_value(t, find(r, "gone.txt").status, u8('D'))
	n := find(r, "new.txt")
	testing.expect(t, n.status == 'R' && n.old_path == "old.txt" && n.staged == .All, fmt.tprint(n))
	ad := find(r, "added.txt")
	testing.expect(t, ad.status == 'A' && !ad.in_head, fmt.tprint(ad))
	u := find(r, "untracked.txt")
	testing.expect(t, u.status == '?' && u.added == 2 && u.unstaged, fmt.tprint(u))
	testing.expect(t, find(r, ".env").credential, "a .env file is a credential")
	testing.expect(t, find(r, "bin.dat").binary, "binary")
	// the branch's own commit, against main
	testing.expect_value(t, find(r, "f.txt", .Committed).status, u8('A'))
	testing.expect_value(t, find(r, "a.txt", .Committed).added, 1)
	// grouped: uncommitted first, by status M A D R ?, then committed
	order := make([dynamic]string, context.temp_allocator)
	for x in r.files do append(&order, fmt.tprintf("%v:%c:%s", x.scope, x.status, x.path))
	want := []string{"Uncommitted:M:a.txt", "Uncommitted:M:b.txt", "Uncommitted:M:bin.dat", "Uncommitted:A:added.txt", "Uncommitted:D:gone.txt", "Uncommitted:R:new.txt", "Uncommitted:?:.env", "Uncommitted:?:big.txt", "Uncommitted:?:untracked.txt", "Committed:M:a.txt", "Committed:A:f.txt"}
	testing.expect_value(t, strings.join(order[:], " "), strings.join(want, " "))
	rows := core.changes_rows(r)
	heads := make([dynamic]string, context.temp_allocator)
	for row in rows do if row.head != "" do append(&heads, row.head)
	testing.expect_value(t, strings.join(heads[:], " | "), "Uncommitted · 9 | Modified · 3 | Added · 1 | Deleted · 1 | Renamed · 1 | Untracked · 3 | On feature, not on main · 1 commit | Modified · 1 | Added · 1")
	testing.expect_value(t, core.changes_count(r), 10) // a.txt once
	// the first file is selected and its diff shown, without git's headers
	testing.expect_value(t, v.sel_path, "a.txt")
	e := editor_of(f.tab)
	text := tb_text(&e.buf, context.temp_allocator)
	testing.expect(t, strings.has_prefix(text, "@@ ") && strings.contains(text, "-two\n+TWO\n") && !strings.contains(text, "diff --git"), text)
	// the state lists the tab with its checkout
	testing.expect(t, strings.contains(core.state_json(), `"kind":"changes"`), "kind in the state")
}

@(private = "file")
flushes: int

// One path, two entries (`git rm --cached` and the file still there: D and
// ??): rows, selection and actions keep them apart, and Discard never puts
// HEAD's version over the file in the work tree.
@(test)
changes_same_path_two_entries :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f, ok := ch_setup()
	defer ch_teardown(f)
	if !ok do return
	git_ok(f.repo, "rm", "--cached", "-q", "a.txt")
	v := open_tab(t, &f)
	if !testing.expect(t, v != nil, "opened") do return
	r := core.changes_repo(f.repo)
	testing.expect_value(t, find_status(r, "a.txt", 'D').status, u8('D'))
	testing.expect_value(t, find_status(r, "a.txt", '?').status, u8('?'))
	// selection is per entry
	core.changes_select(v, "a.txt", .Uncommitted, '?')
	settle(f)
	testing.expect_value(t, v.sel_status, u8('?'))
	text := tb_text(&editor_of(f.tab).buf, context.temp_allocator)
	testing.expect(t, strings.has_prefix(text, "@@ -0,0 +1,4 @@"), text)
	core.changes_select(v, "a.txt", .Uncommitted, 'D')
	settle(f)
	testing.expect_value(t, v.sel_status, u8('D'))
	// a path alone is ambiguous
	amb := core.run_command(core.Changes_Discard{tab_id = f.tab, path = "a.txt"}, {kind = .UI})
	testing.expect(t, !amb.ok && strings.contains(amb.error, "status"), amb.error)
	// restoring the D entry would overwrite the work tree's a.txt: refused, nothing parked
	d := core.run_command(core.Changes_Discard{tab_id = f.tab, path = "a.txt", status = "D"}, {kind = .UI})
	testing.expect(t, !d.ok && strings.contains(d.error, "work tree"), d.error)
	testing.expect(t, len(state.pending_confirmations) == 0, "nothing parked")
	data, _ := os.read_entire_file(fmt.tprintf("%s/a.txt", f.repo), context.temp_allocator)
	testing.expect_value(t, string(data), "one\nTWO\nthree\nfour\n")
	// staging the untracked entry adds the file back: one M entry
	s := core.run_command(core.Changes_Stage{tab_id = f.tab, path = "a.txt", status = "untracked"}, {kind = .UI})
	testing.expect(t, s.ok, s.error)
	settle(f)
	n := 0
	for x in r.files do if x.path == "a.txt" && x.scope == .Uncommitted do n += 1
	testing.expect_value(t, n, 1)
	testing.expect_value(t, find(r, "a.txt").status, u8('M'))
}

@(private = "file")
find_status :: proc(r: ^core.Changes_Repo, path: string, status: u8) -> core.Change_File {
	if f := core.changes_find(r, path, .Uncommitted, status); f != nil do return f^
	return {}
}

// A credentials file renamed to an innocent name is still never shown, in
// both groups; a nested git repository is not discarded.
@(test)
changes_renamed_credential_and_nested_repo :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f, ok := ch_setup()
	defer ch_teardown(f)
	if !ok do return
	r := f.repo
	// committed: .env.prod on main, renamed on the branch
	git_ok(r, "stash", "-q", "-u")
	git_ok(r, "checkout", "-q", "main")
	put(fmt.tprintf("%s/.env.prod", r), "PROD_TOKEN=not-a-real-secret\n")
	git_ok(r, "add", ".env.prod")
	git_ok(r, "commit", "-qm", "prod env")
	git_ok(r, "checkout", "-q", "feature")
	git_ok(r, "merge", "-q", "--no-edit", "main")
	git_ok(r, "mv", ".env.prod", "plain-prod.txt")
	git_ok(r, "commit", "-qm", "rename it")
	git_ok(r, "stash", "pop", "-q")
	// uncommitted: .env committed, then renamed
	git_ok(r, "add", ".env")
	git_ok(r, "commit", "-qm", "env")
	git_ok(r, "mv", ".env", "plain.txt")
	// a nested repository
	os.make_directory_all(fmt.tprintf("%s/sub", r))
	git_ok(fmt.tprintf("%s/sub", r), "init", "-q")
	put(fmt.tprintf("%s/sub/x.txt", r), "x\n")
	v := open_tab(t, &f)
	if !testing.expect(t, v != nil, "opened") do return
	repo := core.changes_repo(r)
	u := find(repo, "plain.txt")
	testing.expect(t, u.status == 'R' && u.old_path == ".env" && u.credential, fmt.tprint(u))
	c := find(repo, "plain-prod.txt", .Committed)
	testing.expect(t, c.status == 'R' && c.old_path == ".env.prod" && c.credential, fmt.tprint(c))
	for p in ([]struct {
			path:  string,
			scope: core.Change_Scope,
		}{{"plain.txt", .Uncommitted}, {"plain-prod.txt", .Committed}}) {
		core.changes_select(v, p.path, p.scope)
		settle(f)
		e := editor_of(f.tab)
		testing.expectf(t, e.refused != "" && v.diff == "", "%s not shown: %q", p.path, e.refused)
	}
	sub := find(repo, "sub/")
	testing.expect_value(t, sub.status, u8('?'))
	d := core.run_command(core.Changes_Discard{tab_id = f.tab, path = "sub/"}, {kind = .UI})
	testing.expect(t, !d.ok && strings.contains(d.error, "nested git repository"), d.error)
	testing.expect(t, os.exists(fmt.tprintf("%s/sub/x.txt", r)), "still there")
}
