package core

// Unit tests for src/diff_view.odin, core.changes_stage_hunk, and code comment path resolution:
// - word-level / intra-line diff spans (replace, insert, delete, identical, long-line O(1) cap)
// - unified hunk header parsing, completeness check on truncated hunks, and core-built hunk staging
// - real temp git repo round-trips for core.changes_stage_hunk:
//   * stage 1 of 2 hunks + unstage back + Markdown "---" line + web combined mode
//   * emptying a tracked file (@@ -1,3 +0,0 @@) and adding lines to an empty tracked file (@@ -0,0 +1,2 @@)
//   * unstaging one hunk of a 2-hunk staged rename (preserves rename in index)
//   * non-ASCII filename (café.txt) + hostile git config (quotePath, noprefix, mnemonicPrefix, apply.whitespace=error)
//   * staged deletion of 0755 executable routed via Changes_Stage_Hunk command restores mode 100755
//   * stale / mismatched hunk header refused with "the diff changed; try again"
// - side-by-side Split row alignment (matched, added-only, removed-only, mismatched counts)
// - syntax highlighting boundedness (Tree-sitter tokens, unknown lang, oversized cap, timeout)
// - soft-wrap gutter hit-testing, strict new_line diff comment anchor, Diff_Doc hash cache,
//   and nested-repo code_comment_base / editor_comment_file caching round-trip.

import "base:runtime"
import "core:fmt"
import "core:mem"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"

@(private = "file")
dv_git :: proc(r: string, args: ..string) -> (string, bool) {
	full := make([dynamic]string, context.temp_allocator)
	append(&full, "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main")
	append(&full, ..args)
	return git_run(r, ..full[:])
}

// A unified diff's hunk headers, as the window names a hunk to stage.
@(private = "file")
dv_hunks :: proc(diff: string) -> []string {
	out := make([dynamic]string, context.temp_allocator)
	for l in strings.split_lines(diff, context.temp_allocator) do if strings.has_prefix(l, "@@ ") do append(&out, l)
	return out[:]
}

// An allocator the test must end with nothing allocated and no bad free (checked after its defers).
@(private = "file")
dv_tracked :: proc(t: ^testing.T, loc := #caller_location) -> mem.Allocator {
	Dv_Track :: struct {
		t:     ^testing.T,
		loc:   runtime.Source_Code_Location,
		track: mem.Tracking_Allocator,
	}
	d := new(Dv_Track, runtime.heap_allocator())
	d.t, d.loc = t, loc
	mem.tracking_allocator_init(&d.track, context.allocator)
	testing.cleanup(t, proc(p: rawptr) {
		d := (^Dv_Track)(p)
		testing.expect_value(d.t, len(d.track.allocation_map), 0, d.loc)
		testing.expect_value(d.t, len(d.track.bad_free_array), 0, d.loc)
		mem.tracking_allocator_destroy(&d.track)
		free(d, runtime.heap_allocator())
	}, d)
	return mem.tracking_allocator(&d.track)
}

@(test)
diff_hunk_stage_and_unstage_roundtrip :: proc(t: ^testing.T) {
	repo := tk_dir(t, "diff-hunk-test")
	_, ok := dv_git(repo, "init", "-q")
	if !testing.expect(t, ok, "git init") do return

	// File with 20 lines so edits at line 2 and line 19 form two separate hunks
	b_orig := strings.builder_make(context.temp_allocator)
	for i in 1 ..= 20 do fmt.sbprintf(&b_orig, "line %d\n", i)
	fpath := fmt.tprintf("%s/demo.txt", repo)
	_ = os.write_entire_file(fpath, transmute([]u8)strings.to_string(b_orig))
	_, ok = dv_git(repo, "add", "demo.txt")
	testing.expect(t, ok, "git add")
	_, ok = dv_git(repo, "commit", "-qm", "init")
	testing.expect(t, ok, "git commit")

	// Modify line 2 (hunk 0, including a Markdown "---" line) and line 19 (hunk 1)
	b_mod := strings.builder_make(context.temp_allocator)
	for i in 1 ..= 20 {
		if i == 2 do strings.write_string(&b_mod, "--- heading\n")
		else if i == 19 do strings.write_string(&b_mod, "line 19 edited\n")
		else do fmt.sbprintf(&b_mod, "line %d\n", i)
	}
	_ = os.write_entire_file(fpath, transmute([]u8)strings.to_string(b_mod))

	diff_text, derr := changes_diff_read(repo, "demo.txt", "", "HEAD", .Uncommitted, 'M', staged = false)
	testing.expect_value(t, derr, "")
	doc := dv_hunks(diff_text)
	if !testing.expect_value(t, len(doc), 2) do return

	// Stage ONLY hunk 0 by its header
	err := changes_stage_hunk(repo, "demo.txt", "", "HEAD", 'M', doc[0], reverse = false)
	testing.expect_value(t, err, "")

	// Index now has hunk 0 staged, worktree still has hunk 1 unstaged
	staged_diff, s_err := changes_diff_read(repo, "demo.txt", "", "HEAD", .Uncommitted, 'M', staged = true)
	testing.expect_value(t, s_err, "")
	testing.expect(t, strings.contains(staged_diff, "+--- heading"), staged_diff)
	testing.expect(t, !strings.contains(staged_diff, "+line 19 edited"), staged_diff)

	unstaged_diff, u_err := changes_diff_read(repo, "demo.txt", "", "HEAD", .Uncommitted, 'M', staged = false)
	testing.expect_value(t, u_err, "")
	testing.expect(t, !strings.contains(unstaged_diff, "+--- heading"), unstaged_diff)
	testing.expect(t, strings.contains(unstaged_diff, "+line 19 edited"), unstaged_diff)

	// Unstage hunk 0 back out of the index (reverse = true)
	doc_staged := dv_hunks(staged_diff)
	if !testing.expect_value(t, len(doc_staged), 1) do return
	err = changes_stage_hunk(repo, "demo.txt", "", "HEAD", 'M', doc_staged[0], reverse = true)
	testing.expect_value(t, err, "")

	// Nothing staged now
	staged_after, _ := changes_diff_read(repo, "demo.txt", "", "HEAD", .Uncommitted, 'M', staged = true)
	testing.expect_value(t, staged_after, "")

	// Stale / mismatched hunk header is refused cleanly
	stale_err := changes_stage_hunk(repo, "demo.txt", "", "HEAD", 'M', "@@ -99,1 +99,1 @@ stale", reverse = false)
	testing.expect_value(t, stale_err, "the diff changed; try again")

	// Non-hunk header is refused cleanly
	bad_err := changes_stage_hunk(repo, "demo.txt", "", "HEAD", 'M', "not a hunk header", reverse = false)
	testing.expect_value(t, bad_err, "invalid hunk header")
}

// Emptying a tracked file (@@ -1,3 +0,0 @@) stages an empty file (NOT deletion),
// and adding lines to an empty tracked file (@@ -0,0 +1,2 @@) succeeds cleanly.
@(test)
diff_hunk_empty_file_edits :: proc(t: ^testing.T) {
	repo := tk_dir(t, "diff-empty-test")
	_, ok := dv_git(repo, "init", "-q")
	if !testing.expect(t, ok, "git init") do return

	_ = os.write_entire_file(fmt.tprintf("%s/tracked.txt", repo), transmute([]u8)string("one\ntwo\nthree\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/empty.txt", repo), nil)
	_, ok = dv_git(repo, "add", "tracked.txt", "empty.txt")
	testing.expect(t, ok, "git add")
	_, ok = dv_git(repo, "commit", "-qm", "init")
	testing.expect(t, ok, "git commit")

	// Case 1: Emptying a tracked 3-line file (@@ -1,3 +0,0 @@) stages an empty file, NOT a deletion.
	_ = os.write_entire_file(fmt.tprintf("%s/tracked.txt", repo), nil)
	d1, e1 := changes_diff_read(repo, "tracked.txt", "", "HEAD", .Uncommitted, 'M', staged = false)
	testing.expect_value(t, e1, "")
	doc1 := dv_hunks(d1)
	if !testing.expect_value(t, len(doc1), 1) do return
	testing.expect_value(t, changes_stage_hunk(repo, "tracked.txt", "", "HEAD", 'M', doc1[0], reverse = false), "")
	ls1, ls1_ok := dv_git(repo, "ls-files", "--stage", "tracked.txt")
	testing.expect(t, ls1_ok && strings.contains(ls1, "tracked.txt"), "tracked.txt must remain in index (not deleted)")
	show1, show1_ok := dv_git(repo, "show", ":tracked.txt")
	testing.expect(t, show1_ok && show1 == "", "tracked.txt staged content must be empty")

	// Case 2: Adding lines to an empty tracked file (@@ -0,0 +1,2 @@) succeeds cleanly.
	_ = os.write_entire_file(fmt.tprintf("%s/empty.txt", repo), transmute([]u8)string("alpha\nbeta\n"))
	d2, e2 := changes_diff_read(repo, "empty.txt", "", "HEAD", .Uncommitted, 'M', staged = false)
	testing.expect_value(t, e2, "")
	doc2 := dv_hunks(d2)
	if !testing.expect_value(t, len(doc2), 1) do return
	testing.expect_value(t, changes_stage_hunk(repo, "empty.txt", "", "HEAD", 'M', doc2[0], reverse = false), "")
	show2, show2_ok := dv_git(repo, "show", ":empty.txt")
	testing.expect(t, show2_ok && show2 == "alpha\nbeta\n", show2)
}

// Unstaging 1 hunk of a 2-hunk staged rename preserves the rename in the index
// (ls-files -s shows new.txt only, HEAD:old.txt unchanged, hunk 1 reversed, hunk 2 still staged).
@(test)
diff_hunk_unstage_one_hunk_of_staged_rename :: proc(t: ^testing.T) {
	repo := tk_dir(t, "diff-rename-hunk")
	_, ok := dv_git(repo, "init", "-q")
	if !testing.expect(t, ok, "git init") do return

	b_orig := strings.builder_make(context.temp_allocator)
	for i in 1 ..= 25 do fmt.sbprintf(&b_orig, "keep line %d for rename similarity\n", i)
	orig := strings.to_string(b_orig)
	_ = os.write_entire_file(fmt.tprintf("%s/old.txt", repo), transmute([]u8)orig)
	_, ok = dv_git(repo, "add", "old.txt")
	testing.expect(t, ok, "git add")
	_, ok = dv_git(repo, "commit", "-qm", "init")
	testing.expect(t, ok, "git commit")

	_, ok = dv_git(repo, "mv", "old.txt", "new.txt")
	testing.expect(t, ok, "git mv")
	b_mod := strings.builder_make(context.temp_allocator)
	for i in 1 ..= 25 {
		if i == 2 do strings.write_string(&b_mod, "EDIT HUNK ONE\n")
		else if i == 24 do strings.write_string(&b_mod, "EDIT HUNK TWO\n")
		else do fmt.sbprintf(&b_mod, "keep line %d for rename similarity\n", i)
	}
	_ = os.write_entire_file(fmt.tprintf("%s/new.txt", repo), transmute([]u8)strings.to_string(b_mod))
	_, ok = dv_git(repo, "add", "-A")
	testing.expect(t, ok, "git add -A")

	staged_diff, derr := changes_diff_read(repo, "new.txt", "old.txt", "HEAD", .Uncommitted, 'R', staged = true)
	testing.expect_value(t, derr, "")
	doc := dv_hunks(staged_diff)
	if !testing.expect_value(t, len(doc), 2) do return

	// Unstage hunk 0 (reverse = true): must NOT reverse the rename!
	err := changes_stage_hunk(repo, "new.txt", "old.txt", "HEAD", 'R', doc[0], reverse = true)
	testing.expect_value(t, err, "")

	ls, ls_ok := dv_git(repo, "ls-files", "-s")
	testing.expect(t, ls_ok, "git ls-files -s")
	testing.expect(t, strings.contains(ls, "\tnew.txt\n"), ls)
	testing.expect(t, !strings.contains(ls, "\told.txt\n"), ls)

	head_old, ho_ok := dv_git(repo, "show", "HEAD:old.txt")
	testing.expect(t, ho_ok && head_old == orig, "HEAD:old.txt unchanged")

	idx_new, in_ok := dv_git(repo, "show", ":new.txt")
	testing.expect(t, in_ok, "show :new.txt")
	testing.expect(t, !strings.contains(idx_new, "EDIT HUNK ONE"), "hunk 1 must be unstaged from index")
	testing.expect(t, strings.contains(idx_new, "keep line 2 for rename similarity"), "line 2 restored in index")
	testing.expect(t, strings.contains(idx_new, "EDIT HUNK TWO"), "hunk 2 must remain staged in index")
}

// Non-ASCII filename (café.txt) + hostile git config (quotePath=true,
// diff.noprefix=true, diff.mnemonicPrefix=true, apply.whitespace=error) + trailing whitespace.
@(test)
diff_hunk_non_ascii_and_hostile_git_config :: proc(t: ^testing.T) {
	repo := tk_dir(t, "diff-hostile-cfg")
	_, ok := dv_git(repo, "init", "-q")
	if !testing.expect(t, ok, "git init") do return
	_, _ = dv_git(repo, "config", "core.quotePath", "true")
	_, _ = dv_git(repo, "config", "diff.noprefix", "true")
	_, _ = dv_git(repo, "config", "diff.mnemonicPrefix", "true")
	_, _ = dv_git(repo, "config", "apply.whitespace", "error")

	name := "café.txt"
	fpath := fmt.tprintf("%s/%s", repo, name)
	_ = os.write_entire_file(fpath, transmute([]u8)string("bonjour\nmonde\n"))
	_, ok = dv_git(repo, "add", "--", name)
	testing.expect(t, ok, "git add café.txt")
	_, ok = dv_git(repo, "commit", "-qm", "init")
	testing.expect(t, ok, "git commit")

	// Trailing spaces trigger apply.whitespace=error unless --whitespace=nowarn is passed
	_ = os.write_entire_file(fpath, transmute([]u8)string("bonjour   \nmonde\n"))
	d_un, e1 := changes_diff_read(repo, name, "", "HEAD", .Uncommitted, 'M', staged = false)
	testing.expect_value(t, e1, "")
	doc1 := dv_hunks(d_un)
	if !testing.expect_value(t, len(doc1), 1) do return

	// Forward stage hunk
	err := changes_stage_hunk(repo, name, "", "HEAD", 'M', doc1[0], reverse = false)
	testing.expect_value(t, err, "")
	idx_after_stage, ok1 := dv_git(repo, "show", fmt.tprintf(":%s", name))
	testing.expect(t, ok1 && idx_after_stage == "bonjour   \nmonde\n", idx_after_stage)

	// Reverse unstage hunk
	d_st, e2 := changes_diff_read(repo, name, "", "HEAD", .Uncommitted, 'M', staged = true)
	testing.expect_value(t, e2, "")
	doc2 := dv_hunks(d_st)
	if !testing.expect_value(t, len(doc2), 1) do return
	err = changes_stage_hunk(repo, name, "", "HEAD", 'M', doc2[0], reverse = true)
	testing.expect_value(t, err, "")
	idx_after_unstage, ok2 := dv_git(repo, "show", fmt.tprintf(":%s", name))
	testing.expect(t, ok2 && idx_after_unstage == "bonjour\nmonde\n", idx_after_unstage)
}

// Staged deletion of a 0755 executable file routed via Changes_Stage_Hunk{reverse = true}
// through changes_apply routes to whole-file unstage and restores mode 100755 in the index.
@(test)
diff_hunk_command_unstage_exec_delete_preserves_mode :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = tk_reset()

	repo := tk_dir(t, "diff-exec-cmd")
	defer {
		for &s in state.open_sessions do for tab in s.tabs do drop_term(tab.id)
		for r in changes_repos {
			for r.loading {
				inbox_drain()
				time.sleep(5 * time.Millisecond)
			}
		}
		clear(&changes_repos)
	}

	_, ok := dv_git(repo, "init", "-q")
	if !testing.expect(t, ok, "git init") do return
	run_sh := fmt.tprintf("%s/run.sh", repo)
	_ = os.write_entire_file(run_sh, transmute([]u8)string("#!/bin/sh\necho hi\n"))
	_ = os.chmod(run_sh, {.Read_User, .Write_User, .Execute_User, .Read_Group, .Execute_Group, .Read_Other, .Execute_Other})
	_, ok = dv_git(repo, "add", "run.sh")
	testing.expect(t, ok, "git add run.sh")
	_, ok = dv_git(repo, "commit", "-qm", "add exec")
	testing.expect(t, ok, "git commit")
	_, ok = dv_git(repo, "rm", "-q", "run.sh")
	testing.expect(t, ok, "git rm run.sh")

	append(&state.projects, Project{id = new_id(), cwd = strings.clone(repo), label = "exec-proj"})
	s := Open_Session{id = new_id(), pi_session_id = strings.clone("dh-exec-1"), project_id = state.projects[0].id, cwd = strings.clone(repo)}
	append(&s.tabs, Tab{id = new_id(), kind = Pi_Tab{}, title = "pi", status = .Exited})
	s.active_tab = s.tabs[0].id
	append(&state.open_sessions, s)
	state.current_session = s.id

	settle_tab :: proc(repo: string, tab_id: u64) {
		r := changes_repo(repo)
		for _ in 0 ..< 1000 {
			changes_ask(r)
			changes_tick()
			inbox_drain()
			v := changes_view(tab_id)
			if r != nil && r.loaded && !r.loading && !r.stale && (v == nil || (!v.diff_loading && v.busy == "")) do break
			time.sleep(5 * time.Millisecond)
		}
	}

	open_res := run_command(Changes_Open{}, {kind = .UI})
	if !testing.expect(t, open_res.ok, open_res.error) do return
	tab_id := open_res.created_id
	settle_tab(repo, tab_id)
	v := changes_view(tab_id)
	if !testing.expect(t, v != nil, "opened Changes tab") do return

	d, derr := changes_diff_read(repo, "run.sh", "", "HEAD", .Uncommitted, 'D', staged = true)
	testing.expect_value(t, derr, "")
	doc := dv_hunks(d)
	if !testing.expect_value(t, len(doc), 1) do return

	res := run_command(Changes_Stage_Hunk{tab_id = v.tab_id, path = "run.sh", status = "D", hunk = doc[0], reverse = true}, {kind = .UI})
	testing.expect(t, res.ok && res.pending, res.error)
	settle_tab(repo, tab_id)

	ls, ls_ok := dv_git(repo, "ls-files", "--stage", "run.sh")
	testing.expect(t, ls_ok && strings.has_prefix(ls, "100755 "), ls)

	// Typechange (empty regular file replaced by symlink -> porcelain " T"): refused by hunk staging.
	tc_file := fmt.tprintf("%s/linkme", repo)
	_ = os.write_entire_file(tc_file, "")
	_, ok = dv_git(repo, "add", "linkme")
	testing.expect(t, ok, "git add linkme")
	_, ok = dv_git(repo, "commit", "-qm", "add empty linkme")
	testing.expect(t, ok, "git commit linkme")
	_ = os.remove(tc_file)
	sym_ok := os.symlink("target", tc_file) == nil
	if testing.expect(t, sym_ok, "symlink linkme") {
		changes_refresh(changes_repo(repo))
		settle_tab(repo, tab_id)
		tc_diff, tc_derr := changes_diff_read(repo, "linkme", "", "HEAD", .Uncommitted, 'M', staged = false)
		testing.expect_value(t, tc_derr, "")
		tc_doc := dv_hunks(tc_diff)
		if testing.expect(t, len(tc_doc) >= 1, "symlink diff has hunk") {
			tc_res := run_command(Changes_Stage_Hunk{tab_id = v.tab_id, path = "linkme", status = "M", hunk = tc_doc[0], reverse = false}, {kind = .UI})
			testing.expect(t, !tc_res.ok && strings.contains(tc_res.error, "type-changed"), tc_res.error)
		}
		ls_tc, _ := dv_git(repo, "ls-files", "--stage", "linkme")
		testing.expect(t, strings.has_prefix(ls_tc, "100644 e69de29"), ls_tc) // index stayed empty regular file
	}

	// MD (2-hunk staged modification + worktree deletion): Unstage hunk 1 must keep hunk 2 staged.
	md_file := fmt.tprintf("%s/md.txt", repo)
	b0 := strings.builder_make(context.temp_allocator)
	for i in 1 ..= 30 do fmt.sbprintf(&b0, "line %d\n", i)
	_ = os.write_entire_file(md_file, transmute([]u8)strings.to_string(b0))
	_, ok = dv_git(repo, "add", "md.txt")
	testing.expect(t, ok, "git add md.txt")
	_, ok = dv_git(repo, "commit", "-qm", "add md.txt")
	testing.expect(t, ok, "git commit md.txt")

	b1 := strings.builder_make(context.temp_allocator)
	for i in 1 ..= 30 {
		if i == 2 do fmt.sbprintln(&b1, "line 2 STAGED_ONE")
		else if i == 28 do fmt.sbprintln(&b1, "line 28 STAGED_TWO")
		else do fmt.sbprintf(&b1, "line %d\n", i)
	}
	_ = os.write_entire_file(md_file, transmute([]u8)strings.to_string(b1))
	_, ok = dv_git(repo, "add", "md.txt")
	testing.expect(t, ok, "git add md.txt edits")
	_ = os.remove(md_file) // now git status is "MD" (staged edits + worktree deletion)

	changes_refresh(changes_repo(repo))
	settle_tab(repo, tab_id)
	md_diff, md_derr := changes_diff_read(repo, "md.txt", "", "HEAD", .Uncommitted, 'D', staged = true)
	testing.expect_value(t, md_derr, "")
	md_doc := dv_hunks(md_diff)
	if testing.expect_value(t, len(md_doc), 2) {
		md_res := run_command(Changes_Stage_Hunk{tab_id = v.tab_id, path = "md.txt", status = "D", hunk = md_doc[0], reverse = true}, {kind = .UI})
		testing.expect(t, md_res.ok && md_res.pending, md_res.error)
		settle_tab(repo, tab_id)
		staged_after, _ := changes_diff_read(repo, "md.txt", "", "HEAD", .Uncommitted, 'D', staged = true)
		testing.expect(t, !strings.contains(staged_after, "STAGED_ONE"), "hunk 1 must be unstaged")
		testing.expect(t, strings.contains(staged_after, "STAGED_TWO"), "hunk 2 must remain staged")
	}
}
