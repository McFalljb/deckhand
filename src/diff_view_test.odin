package main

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
import "core"

@(private = "file")
dv_git :: proc(r: string, args: ..string) -> (string, bool) {
	full := make([dynamic]string, context.temp_allocator)
	append(&full, "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main")
	append(&full, ..args)
	return core.git_run(r, ..full[:])
}

@(private = "file")
dv_temp_repo :: proc(tag: string, a: mem.Allocator) -> (dir, repo: string) {
	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	dir = fmt.aprintf("%s/deckhand-%s-%d", strings.trim_right(tmp, "/"), tag, time.now()._nsec, allocator = a)
	_ = os.make_directory_all(dir)
	repo = core.fs_real(dir, a)
	return
}

@(test)
diff_word_spans_cases :: proc(t: ^testing.T) {
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, context.allocator)
	defer {
		testing.expect_value(t, len(track.allocation_map), 0)
		testing.expect_value(t, len(track.bad_free_array), 0)
		mem.tracking_allocator_destroy(&track)
	}
	a := mem.tracking_allocator(&track)

	// 1. Replace single word
	{
		old_s := "foo bar baz"
		new_s := "foo qux baz"
		os_sp, ns_sp := diff_compute_word_spans(old_s, new_s, a)
		defer delete(os_sp)
		defer delete(ns_sp)
		if testing.expect_value(t, len(os_sp), 1) {
			testing.expect_value(t, old_s[os_sp[0].lo:os_sp[0].hi], "bar")
		}
		if testing.expect_value(t, len(ns_sp), 1) {
			testing.expect_value(t, new_s[ns_sp[0].lo:ns_sp[0].hi], "qux")
		}
	}

	// 2. Pure insertion
	{
		old_s := "return x"
		new_s := "return x + 1"
		os_sp, ns_sp := diff_compute_word_spans(old_s, new_s, a)
		defer delete(os_sp)
		defer delete(ns_sp)
		testing.expect_value(t, len(os_sp), 0)
		if testing.expect_value(t, len(ns_sp), 1) {
			testing.expect_value(t, new_s[ns_sp[0].lo:ns_sp[0].hi], " + 1")
		}
	}

	// 3. Pure deletion
	{
		old_s := "let a = 1; // old"
		new_s := "let a = 1;"
		os_sp, ns_sp := diff_compute_word_spans(old_s, new_s, a)
		defer delete(os_sp)
		defer delete(ns_sp)
		testing.expect_value(t, len(ns_sp), 0)
		if testing.expect_value(t, len(os_sp), 1) {
			testing.expect_value(t, old_s[os_sp[0].lo:os_sp[0].hi], " // old")
		}
	}

	// 4. Identical lines -> no spans
	{
		os_sp, ns_sp := diff_compute_word_spans("same line", "same line", a)
		defer delete(os_sp)
		defer delete(ns_sp)
		testing.expect_value(t, len(os_sp), 0)
		testing.expect_value(t, len(ns_sp), 0)
	}

	// 5. Long-line cap (> DIFF_WORD_MAX_BYTES) -> O(1) skip, empty spans
	{
		long_a := strings.repeat("x", DIFF_WORD_MAX_BYTES + 32, a)
		long_b := strings.repeat("y", DIFF_WORD_MAX_BYTES + 32, a)
		defer delete(long_a, a)
		defer delete(long_b, a)
		os_sp, ns_sp := diff_compute_word_spans(long_a, long_b, a)
		defer delete(os_sp)
		defer delete(ns_sp)
		testing.expect_value(t, len(os_sp), 0)
		testing.expect_value(t, len(ns_sp), 0)
	}
}

@(test)
diff_split_row_alignment :: proc(t: ^testing.T) {
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, context.allocator)
	defer {
		testing.expect_value(t, len(track.allocation_map), 0)
		testing.expect_value(t, len(track.bad_free_array), 0)
		mem.tracking_allocator_destroy(&track)
	}
	a := mem.tracking_allocator(&track)

	raw := strings.concatenate({
		"@@ -1,6 +1,8 @@\n",
		" ctx1\n",
		"-rem1\n",
		"-rem2\n",
		"+add1\n",
		"+add2\n",
		"+add3\n",
		"+add4\n",
		" ctx2\n",
		"+solo_add\n",
		"-solo_rem\n",
	}, a)
	defer delete(raw, a)

	doc := diff_parse(raw, "notes.txt", -1, a)
	defer diff_doc_destroy(&doc)

	// Expected split rows:
	// 0: hunk header (is_hunk = true)
	// 1: ctx1 <-> ctx1
	// 2: rem1 <-> add1
	// 3: rem2 <-> add2
	// 4: -1   <-> add3  (filler on left)
	// 5: -1   <-> add4  (filler on left)
	// 6: ctx2 <-> ctx2
	// 7: -1   <-> solo_add
	// 8: solo_rem <-> -1
	if !testing.expect_value(t, len(doc.split_rows), 9) do return
	testing.expect(t, doc.split_rows[0].is_hunk, "row 0 is hunk header")
	testing.expect(t, doc.split_rows[1].left_line == doc.split_rows[1].right_line && doc.lines[doc.split_rows[1].left_line].code == "ctx1", "context on both sides")
	testing.expect_value(t, doc.lines[doc.split_rows[2].left_line].code, "rem1")
	testing.expect_value(t, doc.lines[doc.split_rows[2].right_line].code, "add1")
	testing.expect_value(t, doc.lines[doc.split_rows[3].left_line].code, "rem2")
	testing.expect_value(t, doc.lines[doc.split_rows[3].right_line].code, "add2")
	testing.expect_value(t, doc.split_rows[4].left_line, -1)
	testing.expect_value(t, doc.lines[doc.split_rows[4].right_line].code, "add3")
	testing.expect_value(t, doc.split_rows[5].left_line, -1)
	testing.expect_value(t, doc.lines[doc.split_rows[5].right_line].code, "add4")
	testing.expect_value(t, doc.lines[doc.split_rows[6].left_line].code, "ctx2")
	testing.expect_value(t, doc.lines[doc.split_rows[6].right_line].code, "ctx2")
	testing.expect_value(t, doc.split_rows[7].left_line, -1)
	testing.expect_value(t, doc.lines[doc.split_rows[7].right_line].code, "solo_add")
	testing.expect_value(t, doc.lines[doc.split_rows[8].left_line].code, "solo_rem")
	testing.expect_value(t, doc.split_rows[8].right_line, -1)
}

@(test)
diff_hunk_stage_and_unstage_roundtrip :: proc(t: ^testing.T) {
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, context.allocator)
	defer {
		testing.expect_value(t, len(track.allocation_map), 0)
		testing.expect_value(t, len(track.bad_free_array), 0)
		mem.tracking_allocator_destroy(&track)
	}
	a := mem.tracking_allocator(&track)

	dir, repo := dv_temp_repo("diff-hunk-test", a)
	defer {
		_ = os.remove_all(dir)
		delete(dir, a)
		delete(repo, a)
	}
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

	diff_text, derr := core.changes_diff_read(repo, "demo.txt", "", "HEAD", .Uncommitted, 'M', staged = false)
	testing.expect_value(t, derr, "")
	doc := diff_parse(diff_text, "demo.txt", -1, a)
	defer diff_doc_destroy(&doc)
	if !testing.expect_value(t, len(doc.hunks), 2) do return
	testing.expect(t, doc.hunks[0].complete && doc.hunks[1].complete, "full hunks are marked complete")

	// Stage ONLY hunk 0 by its header
	err := core.changes_stage_hunk(repo, "demo.txt", "", "HEAD", 'M', doc.hunks[0].header, reverse = false)
	testing.expect_value(t, err, "")

	// Index now has hunk 0 staged, worktree still has hunk 1 unstaged
	staged_diff, s_err := core.changes_diff_read(repo, "demo.txt", "", "HEAD", .Uncommitted, 'M', staged = true)
	testing.expect_value(t, s_err, "")
	testing.expect(t, strings.contains(staged_diff, "+--- heading"), staged_diff)
	testing.expect(t, !strings.contains(staged_diff, "+line 19 edited"), staged_diff)

	unstaged_diff, u_err := core.changes_diff_read(repo, "demo.txt", "", "HEAD", .Uncommitted, 'M', staged = false)
	testing.expect_value(t, u_err, "")
	testing.expect(t, !strings.contains(unstaged_diff, "+--- heading"), unstaged_diff)
	testing.expect(t, strings.contains(unstaged_diff, "+line 19 edited"), unstaged_diff)

	// Web combined mode on a partly-staged file returns BOTH hunks (worktree vs HEAD)
	combined_diff, c_err := core.changes_diff_read(repo, "demo.txt", "", "HEAD", .Uncommitted, 'M', staged = false, combined = true)
	testing.expect_value(t, c_err, "")
	testing.expect(t, strings.contains(combined_diff, "+--- heading"), combined_diff)
	testing.expect(t, strings.contains(combined_diff, "+line 19 edited"), combined_diff)

	// Unstage hunk 0 back out of the index (reverse = true)
	doc_staged := diff_parse(staged_diff, "demo.txt", -1, a)
	defer diff_doc_destroy(&doc_staged)
	if !testing.expect_value(t, len(doc_staged.hunks), 1) do return
	err = core.changes_stage_hunk(repo, "demo.txt", "", "HEAD", 'M', doc_staged.hunks[0].header, reverse = true)
	testing.expect_value(t, err, "")

	// Nothing staged now
	staged_after, _ := core.changes_diff_read(repo, "demo.txt", "", "HEAD", .Uncommitted, 'M', staged = true)
	testing.expect_value(t, staged_after, "")

	// Stale / mismatched hunk header is refused cleanly
	stale_err := core.changes_stage_hunk(repo, "demo.txt", "", "HEAD", 'M', "@@ -99,1 +99,1 @@ stale", reverse = false)
	testing.expect_value(t, stale_err, "the diff changed; try again")

	// Non-hunk header is refused cleanly
	bad_err := core.changes_stage_hunk(repo, "demo.txt", "", "HEAD", 'M', "not a hunk header", reverse = false)
	testing.expect_value(t, bad_err, "invalid hunk header")
}

@(test)
diff_syntax_highlight_bounded :: proc(t: ^testing.T) {
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, context.allocator)
	defer {
		testing.expect_value(t, len(track.allocation_map), 0)
		testing.expect_value(t, len(track.bad_free_array), 0)
		mem.tracking_allocator_destroy(&track)
	}
	a := mem.tracking_allocator(&track)

	odin_diff := "@@ -1,3 +1,3 @@\n package main\n-foo :: proc() -> int { return 1 }\n+foo :: proc() -> int { return 42 }\n"

	// 1. Known language (.odin): produces non-plain syntax tokens on context/removed/added lines
	{
		doc := diff_parse(odin_diff, "src/example.odin", DIFF_SYNTAX_BUDGET, a)
		defer diff_doc_destroy(&doc)
		testing.expect(t, doc.syntax_ok, "odin diff highlighted")
		testing.expect_value(t, doc.lang_name, "odin")
		has_kw, has_num := false, false
		for tok in doc.tokens {
			if tok == .Keyword do has_kw = true
			if tok == .Number do has_num = true
		}
		testing.expect(t, has_kw, "expected Keyword token in Odin diff")
		testing.expect(t, has_num, "expected Number token in Odin diff")
	}

	// 2. Unknown extension: falls back cleanly to plain text
	{
		doc := diff_parse(odin_diff, "README.unknownext", DIFF_SYNTAX_BUDGET, a)
		defer diff_doc_destroy(&doc)
		testing.expect(t, !doc.syntax_ok, "unknown ext stays plain")
		testing.expect_value(t, len(doc.tokens), 0)
	}

	// 3. Negative budget skips syntax highlighting cleanly
	{
		doc := diff_parse(odin_diff, "src/example.odin", -1, a)
		defer diff_doc_destroy(&doc)
		testing.expect(t, !doc.syntax_ok, "disabled budget stays plain")
		testing.expect_value(t, len(doc.tokens), 0)
	}

	// 4. Oversized input (> SYNTAX_MAX_BYTES) skips cleanly in O(1) without calling Tree-sitter
	{
		lang := language_for_path("src/example.odin")
		big := make([]u8, SYNTAX_MAX_BYTES + 16, a)
		defer delete(big, a)
		for &b in big do b = 'a'
		toks, ok := syntax_highlight_string(lang, string(big), DIFF_SYNTAX_BUDGET, a)
		testing.expect(t, !ok && toks == nil, "oversized string skipped")
	}
}

// Regression 1 & 2: Emptying a tracked file (@@ -1,3 +0,0 @@) stages an empty file (NOT deletion),
// and adding lines to an empty tracked file (@@ -0,0 +1,2 @@) succeeds cleanly.
@(test)
diff_hunk_empty_file_edits :: proc(t: ^testing.T) {
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, context.allocator)
	defer {
		testing.expect_value(t, len(track.allocation_map), 0)
		testing.expect_value(t, len(track.bad_free_array), 0)
		mem.tracking_allocator_destroy(&track)
	}
	a := mem.tracking_allocator(&track)

	dir, repo := dv_temp_repo("diff-empty-test", a)
	defer {
		_ = os.remove_all(dir)
		delete(dir, a)
		delete(repo, a)
	}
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
	d1, e1 := core.changes_diff_read(repo, "tracked.txt", "", "HEAD", .Uncommitted, 'M', staged = false)
	testing.expect_value(t, e1, "")
	doc1 := diff_parse(d1, "tracked.txt", -1, a)
	defer diff_doc_destroy(&doc1)
	if !testing.expect_value(t, len(doc1.hunks), 1) do return
	testing.expect_value(t, core.changes_stage_hunk(repo, "tracked.txt", "", "HEAD", 'M', doc1.hunks[0].header, reverse = false), "")
	ls1, ls1_ok := dv_git(repo, "ls-files", "--stage", "tracked.txt")
	testing.expect(t, ls1_ok && strings.contains(ls1, "tracked.txt"), "tracked.txt must remain in index (not deleted)")
	show1, show1_ok := dv_git(repo, "show", ":tracked.txt")
	testing.expect(t, show1_ok && show1 == "", "tracked.txt staged content must be empty")

	// Case 2: Adding lines to an empty tracked file (@@ -0,0 +1,2 @@) succeeds cleanly.
	_ = os.write_entire_file(fmt.tprintf("%s/empty.txt", repo), transmute([]u8)string("alpha\nbeta\n"))
	d2, e2 := core.changes_diff_read(repo, "empty.txt", "", "HEAD", .Uncommitted, 'M', staged = false)
	testing.expect_value(t, e2, "")
	doc2 := diff_parse(d2, "empty.txt", -1, a)
	defer diff_doc_destroy(&doc2)
	if !testing.expect_value(t, len(doc2.hunks), 1) do return
	testing.expect_value(t, core.changes_stage_hunk(repo, "empty.txt", "", "HEAD", 'M', doc2.hunks[0].header, reverse = false), "")
	show2, show2_ok := dv_git(repo, "show", ":empty.txt")
	testing.expect(t, show2_ok && show2 == "alpha\nbeta\n", show2)
}

// Regression 3: Unstaging 1 hunk of a 2-hunk staged rename preserves the rename in the index
// (ls-files -s shows new.txt only, HEAD:old.txt unchanged, hunk 1 reversed, hunk 2 still staged).
@(test)
diff_hunk_unstage_one_hunk_of_staged_rename :: proc(t: ^testing.T) {
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, context.allocator)
	defer {
		testing.expect_value(t, len(track.allocation_map), 0)
		testing.expect_value(t, len(track.bad_free_array), 0)
		mem.tracking_allocator_destroy(&track)
	}
	a := mem.tracking_allocator(&track)

	dir, repo := dv_temp_repo("diff-rename-hunk", a)
	defer {
		_ = os.remove_all(dir)
		delete(dir, a)
		delete(repo, a)
	}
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

	staged_diff, derr := core.changes_diff_read(repo, "new.txt", "old.txt", "HEAD", .Uncommitted, 'R', staged = true)
	testing.expect_value(t, derr, "")
	doc := diff_parse(staged_diff, "new.txt", -1, a)
	defer diff_doc_destroy(&doc)
	if !testing.expect_value(t, len(doc.hunks), 2) do return

	// Unstage hunk 0 (reverse = true): must NOT reverse the rename!
	err := core.changes_stage_hunk(repo, "new.txt", "old.txt", "HEAD", 'R', doc.hunks[0].header, reverse = true)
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

// Regression 4: Non-ASCII filename (café.txt) + hostile git config (core.quotePath=true,
// diff.noprefix=true, diff.mnemonicPrefix=true, apply.whitespace=error) + trailing whitespace.
@(test)
diff_hunk_non_ascii_and_hostile_git_config :: proc(t: ^testing.T) {
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, context.allocator)
	defer {
		testing.expect_value(t, len(track.allocation_map), 0)
		testing.expect_value(t, len(track.bad_free_array), 0)
		mem.tracking_allocator_destroy(&track)
	}
	a := mem.tracking_allocator(&track)

	dir, repo := dv_temp_repo("diff-hostile-cfg", a)
	defer {
		_ = os.remove_all(dir)
		delete(dir, a)
		delete(repo, a)
	}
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
	d_un, e1 := core.changes_diff_read(repo, name, "", "HEAD", .Uncommitted, 'M', staged = false)
	testing.expect_value(t, e1, "")
	doc1 := diff_parse(d_un, name, -1, a)
	defer diff_doc_destroy(&doc1)
	if !testing.expect_value(t, len(doc1.hunks), 1) do return

	// Forward stage hunk
	err := core.changes_stage_hunk(repo, name, "", "HEAD", 'M', doc1.hunks[0].header, reverse = false)
	testing.expect_value(t, err, "")
	idx_after_stage, ok1 := dv_git(repo, "show", fmt.tprintf(":%s", name))
	testing.expect(t, ok1 && idx_after_stage == "bonjour   \nmonde\n", idx_after_stage)

	// Reverse unstage hunk
	d_st, e2 := core.changes_diff_read(repo, name, "", "HEAD", .Uncommitted, 'M', staged = true)
	testing.expect_value(t, e2, "")
	doc2 := diff_parse(d_st, name, -1, a)
	defer diff_doc_destroy(&doc2)
	if !testing.expect_value(t, len(doc2.hunks), 1) do return
	err = core.changes_stage_hunk(repo, name, "", "HEAD", 'M', doc2.hunks[0].header, reverse = true)
	testing.expect_value(t, err, "")
	idx_after_unstage, ok2 := dv_git(repo, "show", fmt.tprintf(":%s", name))
	testing.expect(t, ok2 && idx_after_unstage == "bonjour\nmonde\n", idx_after_unstage)
}

// Regression 5: Staged deletion of a 0755 executable file routed via Changes_Stage_Hunk{reverse = true}
// through changes_apply routes to whole-file unstage and restores mode 100755 in the index.
@(test)
diff_hunk_command_unstage_exec_delete_preserves_mode :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	for _, tm in core.terms {
		core.term_free(tm)
		free(tm)
	}
	clear(&core.terms)
	core.inbox_drain()
	state^ = core.State{layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT}}
	core.platform = {quit = proc() {}}
	win_os = {set_clipboard = proc(s: string) {}}

	dir, repo := dv_temp_repo("diff-exec-cmd", context.allocator)
	defer {
		for &s in state.open_sessions do for tab in s.tabs do core.drop_term(tab.id)
		for r in core.changes_repos {
			for r.loading {
				core.inbox_drain()
				time.sleep(5 * time.Millisecond)
			}
		}
		clear(&core.changes_repos)
		_ = os.remove_all(dir)
		delete(dir)
		delete(repo)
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

	append(&state.projects, core.Project{id = core.new_id(), cwd = strings.clone(repo), label = "exec-proj"})
	s := core.Open_Session{id = core.new_id(), pi_session_id = strings.clone("dh-exec-1"), project_id = state.projects[0].id, cwd = strings.clone(repo)}
	append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi", status = .Exited})
	s.active_tab = s.tabs[0].id
	append(&state.open_sessions, s)
	state.current_session = s.id

	settle_tab :: proc(repo: string, tab_id: u64) {
		r := core.changes_repo(repo)
		for _ in 0 ..< 1000 {
			core.changes_ask(r)
			core.changes_tick()
			core.inbox_drain()
			v := core.changes_view(tab_id)
			if r != nil && r.loaded && !r.loading && !r.stale && (v == nil || (!v.diff_loading && v.busy == "")) do break
			time.sleep(5 * time.Millisecond)
		}
	}

	open_res := core.run_command(core.Changes_Open{}, {kind = .UI})
	if !testing.expect(t, open_res.ok, open_res.error) do return
	tab_id := open_res.created_id
	settle_tab(repo, tab_id)
	v := core.changes_view(tab_id)
	if !testing.expect(t, v != nil, "opened Changes tab") do return

	d, derr := core.changes_diff_read(repo, "run.sh", "", "HEAD", .Uncommitted, 'D', staged = true)
	testing.expect_value(t, derr, "")
	doc := diff_parse(d, "run.sh", -1)
	defer diff_doc_destroy(&doc)
	if !testing.expect_value(t, len(doc.hunks), 1) do return

	res := core.run_command(core.Changes_Stage_Hunk{tab_id = v.tab_id, path = "run.sh", status = "D", hunk = doc.hunks[0].header, reverse = true}, {kind = .UI})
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
		core.changes_refresh(core.changes_repo(repo))
		settle_tab(repo, tab_id)
		tc_diff, tc_derr := core.changes_diff_read(repo, "linkme", "", "HEAD", .Uncommitted, 'M', staged = false)
		testing.expect_value(t, tc_derr, "")
		tc_doc := diff_parse(tc_diff, "linkme", -1)
		defer diff_doc_destroy(&tc_doc)
		if testing.expect(t, len(tc_doc.hunks) >= 1, "symlink diff has hunk") {
			tc_res := core.run_command(core.Changes_Stage_Hunk{tab_id = v.tab_id, path = "linkme", status = "M", hunk = tc_doc.hunks[0].header, reverse = false}, {kind = .UI})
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

	core.changes_refresh(core.changes_repo(repo))
	settle_tab(repo, tab_id)
	md_diff, md_derr := core.changes_diff_read(repo, "md.txt", "", "HEAD", .Uncommitted, 'D', staged = true)
	testing.expect_value(t, md_derr, "")
	md_doc := diff_parse(md_diff, "md.txt", -1)
	defer diff_doc_destroy(&md_doc)
	if testing.expect_value(t, len(md_doc.hunks), 2) {
		md_res := core.run_command(core.Changes_Stage_Hunk{tab_id = v.tab_id, path = "md.txt", status = "D", hunk = md_doc.hunks[0].header, reverse = true}, {kind = .UI})
		testing.expect(t, md_res.ok && md_res.pending, md_res.error)
		settle_tab(repo, tab_id)
		staged_after, _ := core.changes_diff_read(repo, "md.txt", "", "HEAD", .Uncommitted, 'D', staged = true)
		testing.expect(t, !strings.contains(staged_after, "STAGED_ONE"), "hunk 1 must be unstaged")
		testing.expect(t, strings.contains(staged_after, "STAGED_TWO"), "hunk 2 must remain staged")
	}
}

// Regression 7: Truncated hunks are marked complete == false (Stage/Unstage hunk button hidden).
@(test)
diff_truncated_hunk_incomplete :: proc(t: ^testing.T) {
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, context.allocator)
	defer {
		testing.expect_value(t, len(track.allocation_map), 0)
		testing.expect_value(t, len(track.bad_free_array), 0)
		mem.tracking_allocator_destroy(&track)
	}
	a := mem.tracking_allocator(&track)

	trunc := "@@ -1,5 +1,5 @@\n line 1\n-line 2\n"
	doc := diff_parse(trunc, "big.txt", -1, a)
	defer diff_doc_destroy(&doc)
	if testing.expect_value(t, len(doc.hunks), 1) {
		testing.expect(t, !doc.hunks[0].complete, "truncated hunk must have complete == false")
	}
}

// P2-1 regression: soft-wrap gutter hit-testing uses row_breaks() word-wrap at spaces.
@(test)
editor_gutter_soft_wrap_word_break :: proc(t: ^testing.T) {
	ed := Editor {
		wrap = true,
		area = Layout_Metrics{y = 0, h = 200, lh = 20, cols = 10},
	}
	tb_init(&ed.buf, transmute([]u8)strings.clone("aaaaaa bbbbbbbbbbbbb\nsecond line\n"))
	defer {
		tb_destroy(&ed.buf)
		delete(ed.scratch_draw)
		delete(ed.breaks)
	}
	// Line 0 wraps at the space after "aaaaaa " into 3 rows: "aaaaaa ", "bbbbbbbbbb", "bbb"
	testing.expect_value(t, editor_gutter_line_at_y(&ed, 5), 0)
	testing.expect_value(t, editor_gutter_line_at_y(&ed, 25), 0)
	testing.expect_value(t, editor_gutter_line_at_y(&ed, 45), 0)
	testing.expect_value(t, editor_gutter_line_at_y(&ed, 65), 1)
}

// P2-2 regression: diff comment anchor strictly uses dl.new_line > 0 (never old_line on Removed).
@(test)
diff_comment_anchor_strictly_new_line :: proc(t: ^testing.T) {
	raw := "@@ -10,3 +20,3 @@\n ctx_before\n-removed_line\n+added_line\n ctx_after\n"
	doc := diff_parse(raw, "a.odin", -1)
	defer diff_doc_destroy(&doc)
	if !testing.expect_value(t, len(doc.lines), 5) do return
	testing.expect_value(t, diff_comment_anchor_line(doc.lines[0]), 0) // hunk header
	testing.expect_value(t, diff_comment_anchor_line(doc.lines[1]), 20) // context (old=10, new=20)
	testing.expect_value(t, diff_comment_anchor_line(doc.lines[2]), 0) // removed (old=11, new=0 -> no anchor)
	testing.expect_value(t, diff_comment_anchor_line(doc.lines[3]), 21) // added (new=21)
	testing.expect_value(t, diff_comment_anchor_line(doc.lines[4]), 22) // context (old=12, new=22)
}

// P2-7 regression: diff_doc_ensure skips rebuilding when e.gen bumped on unchanged diff text.
@(test)
diff_doc_ensure_skips_unchanged_rebuild :: proc(t: ^testing.T) {
	tab_id := u64(999_123)
	defer {
		diff_view_drop(tab_id)
		delete(diff_docs)
		diff_docs = nil
	}

	ed := Editor{tab_id = tab_id, path = strings.clone("demo.odin"), gen = 1}
	tb_init(&ed.buf, transmute([]u8)strings.clone("@@ -1,1 +1,1 @@\n-a\n+b\n"))
	defer {
		tb_destroy(&ed.buf)
		delete(ed.path)
	}

	doc1 := diff_doc_ensure(tab_id, &ed)
	raw_ptr1 := raw_data(doc1.raw)
	ed.gen = 2 // simulated no-op file-watcher refresh with identical text
	doc2 := diff_doc_ensure(tab_id, &ed)
	testing.expect(t, doc1 == doc2 && raw_data(doc2.raw) == raw_ptr1, "unchanged text must reuse parsed Diff_Doc")
	testing.expect_value(t, doc2.gen, u64(2))

	// Actual content change rebuilds the doc
	tb_destroy(&ed.buf)
	tb_init(&ed.buf, transmute([]u8)strings.clone("@@ -1,1 +1,1 @@\n-a\n+c\n"))
	ed.gen = 3
	doc3 := diff_doc_ensure(tab_id, &ed)
	testing.expect(t, strings.contains(doc3.raw, "+c"), "changed text must rebuild Diff_Doc")
}

// Regression 8: Nested repo & submodule code_comment_base round-trip + editor_comment_file caching (0 leaks).
@(test)
code_comment_nested_repo_and_cache_roundtrip :: proc(t: ^testing.T) {
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, context.allocator)
	defer {
		testing.expect_value(t, len(track.allocation_map), 0)
		testing.expect_value(t, len(track.bad_free_array), 0)
		mem.tracking_allocator_destroy(&track)
	}
	a := mem.tracking_allocator(&track)

	dir, root := dv_temp_repo("comment-nested", a)
	defer {
		_ = os.remove_all(dir)
		delete(dir, a)
		delete(root, a)
	}
	outer := fmt.aprintf("%s/outer", root, allocator = a)
	sub := fmt.aprintf("%s/sub", outer, allocator = a)
	x_file := fmt.aprintf("%s/x.c", sub, allocator = a)
	defer {
		delete(outer, a)
		delete(sub, a)
		delete(x_file, a)
	}
	_ = os.make_directory_all(sub)
	_, ok := dv_git(outer, "init", "-q")
	if !testing.expect(t, ok, "git init outer") do return
	_, ok = dv_git(sub, "init", "-q")
	if !testing.expect(t, ok, "git init sub") do return
	_ = os.write_entire_file(x_file, transmute([]u8)string("int x = 1;\n"))

	// Save & restore state.open_sessions cleanly
	saved_sessions := state.open_sessions
	defer {
		state.open_sessions = saved_sessions
	}
	outer_tab_id := u64(700_001)
	sub_tab_id := u64(700_002)
	s_outer := core.Open_Session{id = 700_010, cwd = outer}
	s_outer.tabs = make([dynamic]core.Tab, a)
	append(&s_outer.tabs, core.Tab{id = outer_tab_id, kind = core.Changes_Tab{root = sub}})
	s_sub := core.Open_Session{id = 700_020, cwd = sub}
	s_sub.tabs = make([dynamic]core.Tab, a)
	append(&s_sub.tabs, core.Tab{id = sub_tab_id, kind = core.Changes_Tab{root = sub}})
	sessions := make([dynamic]core.Open_Session, a)
	append(&sessions, s_outer, s_sub)
	defer {
		delete(sessions[0].tabs)
		delete(sessions[1].tabs)
		delete(sessions)
	}
	state.open_sessions = sessions

	// 1. Outer-repo session with nested sub-repo Changes tab: /w/outer + /w/outer/sub/x.c -> "sub/x.c" -> /w/outer/sub/x.c
	rel_outer, ok_outer := code_comment_rel_path(outer_tab_id, x_file)
	testing.expect(t, ok_outer, "outer rel ok")
	testing.expect_value(t, rel_outer, "sub/x.c")
	testing.expect_value(t, code_comment_full_path(&state.open_sessions[0], rel_outer), x_file)

	// 2. Sub-repo session: /w/outer/sub + /w/outer/sub/x.c -> "x.c" -> /w/outer/sub/x.c
	rel_sub, ok_sub := code_comment_rel_path(sub_tab_id, x_file)
	testing.expect(t, ok_sub, "sub rel ok")
	testing.expect_value(t, rel_sub, "x.c")
	testing.expect_value(t, code_comment_full_path(&state.open_sessions[1], rel_sub), x_file)

	// 3. editor_comment_file caches cleanly across frames and invalidates on path/tab change (0 leaks)
	prev_alloc := context.allocator
	context.allocator = a
	defer { context.allocator = prev_alloc }

	ed := new(Editor, a)
	ed.tab_id = outer_tab_id
	ed.path = strings.clone(x_file, a)
	defer editor_free(ed)

	c1, ok1 := editor_comment_file(ed)
	testing.expect(t, ok1, "cache miss 1 ok")
	testing.expect_value(t, c1, "sub/x.c")
	ptr1 := raw_data(ed.comment_file)

	// Second call with same path & tab_id returns cached slice (no reallocation)
	c2, ok2 := editor_comment_file(ed)
	testing.expect(t, ok2 && c2 == "sub/x.c" && raw_data(ed.comment_file) == ptr1, "cached hit reuses allocation")

	// Switching tab_id invalidates cache and recomputes for sub-repo session
	ed.tab_id = sub_tab_id
	c3, ok3 := editor_comment_file(ed)
	testing.expect(t, ok3, "cache invalidation on tab change ok")
	testing.expect_value(t, c3, "x.c")
}
