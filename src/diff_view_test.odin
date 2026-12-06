package main

// Unit tests for src/diff_view.odin and core.changes_stage_hunk:
// - word-level / intra-line diff spans (replace, insert, delete, identical, long-line O(1) cap)
// - unified hunk header parsing & minimal single-hunk patch reconstruction
// - real temp git repo round-trip for core.changes_stage_hunk (stage 1 of 2 hunks, unstage back,
//   Markdown "---" inside hunk body, and path-traversal / multi-file patch rejection)
// - side-by-side Split row alignment (matched, added-only, removed-only, mismatched counts)
// - syntax highlighting boundedness (Tree-sitter tokens, unknown lang, oversized cap, timeout)
// All memory-tracked with mem.Tracking_Allocator for 0 leaks.

import "core:fmt"
import "core:mem"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import "core"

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

	// Set up an isolated temporary git repository
	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	dir := fmt.aprintf("%s/deckhand-diff-hunk-test-%d", strings.trim_right(tmp, "/"), time.now()._nsec, allocator = a)
	defer {
		_ = os.remove_all(dir)
		delete(dir, a)
	}
	_ = os.make_directory_all(dir)
	repo := core.fs_real(dir, a)
	defer delete(repo, a)

	git_do :: proc(r: string, args: ..string) -> (string, bool) {
		full := make([dynamic]string, context.temp_allocator)
		append(&full, "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main")
		append(&full, ..args)
		return core.git_run(r, ..full[:])
	}
	_, ok := git_do(repo, "init", "-q")
	if !testing.expect(t, ok, "git init") do return

	// File with 20 lines so edits at line 2 and line 19 form two separate hunks
	b_orig := strings.builder_make(context.temp_allocator)
	for i in 1 ..= 20 do fmt.sbprintf(&b_orig, "line %d\n", i)
	orig := strings.to_string(b_orig)
	fpath := fmt.tprintf("%s/demo.txt", repo)
	_ = os.write_entire_file(fpath, transmute([]u8)orig)
	_, ok = git_do(repo, "add", "demo.txt")
	testing.expect(t, ok, "git add")
	_, ok = git_do(repo, "commit", "-qm", "init")
	testing.expect(t, ok, "git commit")

	// Modify line 2 (hunk 0) and line 19 (hunk 1), plus include "---" line to test patch validation safety
	b_mod := strings.builder_make(context.temp_allocator)
	for i in 1 ..= 20 {
		if i == 2 do strings.write_string(&b_mod, "--- heading\n")
		else if i == 19 do strings.write_string(&b_mod, "line 19 edited\n")
		else do fmt.sbprintf(&b_mod, "line %d\n", i)
	}
	_ = os.write_entire_file(fpath, transmute([]u8)strings.to_string(b_mod))

	diff_text, diff_hdr, derr := core.changes_diff_read(repo, "demo.txt", "", "HEAD", .Uncommitted, 'M', staged = false)
	testing.expect_value(t, derr, "")
	testing.expect(t, strings.contains(diff_hdr, "--- a/demo.txt"), diff_hdr)
	doc := diff_parse(diff_text, "demo.txt", -1, a)
	defer diff_doc_destroy(&doc)
	if !testing.expect_value(t, len(doc.hunks), 2) do return
	testing.expect(t, doc.hunks[0].complete && doc.hunks[1].complete, "full hunks are marked complete")

	// Stage ONLY hunk 0
	hk0 := doc.hunks[0]
	patch0 := diff_build_hunk_patch("demo.txt", "", doc.raw[hk0.raw_start:hk0.raw_end], diff_hdr, a)
	defer delete(patch0, a)
	testing.expect(t, core.changes_patch_path_ok(patch0, "demo.txt", ""), "patch0 is structurally valid")
	err := core.changes_stage_hunk(repo, patch0, reverse = false)
	testing.expect_value(t, err, "")

	// Index now has hunk 0 staged, worktree still has hunk 1 unstaged
	staged_diff, staged_hdr, s_err := core.changes_diff_read(repo, "demo.txt", "", "HEAD", .Uncommitted, 'M', staged = true)
	testing.expect_value(t, s_err, "")
	testing.expect(t, strings.contains(staged_diff, "+--- heading"), staged_diff)
	testing.expect(t, !strings.contains(staged_diff, "+line 19 edited"), staged_diff)

	unstaged_diff, _, u_err := core.changes_diff_read(repo, "demo.txt", "", "HEAD", .Uncommitted, 'M', staged = false)
	testing.expect_value(t, u_err, "")
	testing.expect(t, !strings.contains(unstaged_diff, "+--- heading"), unstaged_diff)
	testing.expect(t, strings.contains(unstaged_diff, "+line 19 edited"), unstaged_diff)

	// Web combined mode on a partly-staged file returns BOTH hunks (worktree vs HEAD)
	combined_diff, _, c_err := core.changes_diff_read(repo, "demo.txt", "", "HEAD", .Uncommitted, 'M', staged = false, combined = true)
	testing.expect_value(t, c_err, "")
	testing.expect(t, strings.contains(combined_diff, "+--- heading"), combined_diff)
	testing.expect(t, strings.contains(combined_diff, "+line 19 edited"), combined_diff)

	// Unstage hunk 0 back out of the index (reverse = true)
	doc_staged := diff_parse(staged_diff, "demo.txt", -1, a)
	defer diff_doc_destroy(&doc_staged)
	if !testing.expect_value(t, len(doc_staged.hunks), 1) do return
	hk_rev := doc_staged.hunks[0]
	patch_rev := diff_build_hunk_patch("demo.txt", "", doc_staged.raw[hk_rev.raw_start:hk_rev.raw_end], staged_hdr, a)
	defer delete(patch_rev, a)
	err = core.changes_stage_hunk(repo, patch_rev, reverse = true)
	testing.expect_value(t, err, "")

	// Nothing staged now
	staged_after, _, _ := core.changes_diff_read(repo, "demo.txt", "", "HEAD", .Uncommitted, 'M', staged = true)
	testing.expect_value(t, staged_after, "")

	// Path-traversal and multi-file injection patches are refused cleanly
	bad_traversal := "--- a/../escape.txt\n+++ b/../escape.txt\n@@ -1 +1 @@\n-a\n+b\n"
	testing.expect(t, !core.changes_patch_path_ok(bad_traversal, "", ""), "rejects .. traversal")
	testing.expect(t, core.changes_stage_hunk(repo, bad_traversal, false) != "", "stage_hunk rejects traversal")

	bad_multi := "--- a/demo.txt\n+++ b/demo.txt\n@@ -1 +1 @@\n-line 1\n+x\ndiff --git a/other.txt b/other.txt\n--- a/other.txt\n+++ b/other.txt\n@@ -1 +1 @@\n-a\n+b\n"
	testing.expect(t, !core.changes_patch_path_ok(bad_multi, "demo.txt", ""), "rejects injected second file header")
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

// P1-1 regression: authentic git headers prevent empty-file deletion, empty-file add failures,
// and executable mode (100755) loss when unstaging deletions.
@(test)
diff_hunk_empty_and_exec_mode_roundtrip :: proc(t: ^testing.T) {
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, context.allocator)
	defer {
		testing.expect_value(t, len(track.allocation_map), 0)
		testing.expect_value(t, len(track.bad_free_array), 0)
		mem.tracking_allocator_destroy(&track)
	}
	a := mem.tracking_allocator(&track)

	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	dir := fmt.aprintf("%s/deckhand-diff-p1-test-%d", strings.trim_right(tmp, "/"), time.now()._nsec, allocator = a)
	defer {
		_ = os.remove_all(dir)
		delete(dir, a)
	}
	_ = os.make_directory_all(dir)
	repo := core.fs_real(dir, a)
	defer delete(repo, a)

	git_do :: proc(r: string, args: ..string) -> (string, bool) {
		full := make([dynamic]string, context.temp_allocator)
		append(&full, "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main")
		append(&full, ..args)
		return core.git_run(r, ..full[:])
	}
	_, ok := git_do(repo, "init", "-q")
	if !testing.expect(t, ok, "git init") do return

	_ = os.write_entire_file(fmt.tprintf("%s/tracked.txt", repo), transmute([]u8)string("one\ntwo\nthree\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/empty.txt", repo), nil)
	run_sh := fmt.tprintf("%s/run.sh", repo)
	_ = os.write_entire_file(run_sh, transmute([]u8)string("#!/bin/sh\necho hi\n"))
	_ = os.chmod(run_sh, {.Read_User, .Write_User, .Execute_User, .Read_Group, .Execute_Group, .Read_Other, .Execute_Other})
	_, ok = git_do(repo, "add", "tracked.txt", "empty.txt", "run.sh")
	testing.expect(t, ok, "git add")
	_, ok = git_do(repo, "commit", "-qm", "init")
	testing.expect(t, ok, "git commit")

	// Case 1: Emptying a tracked 3-line file (@@ -1,3 +0,0 @@) stages an empty file, NOT a deletion.
	_ = os.write_entire_file(fmt.tprintf("%s/tracked.txt", repo), nil)
	d1, h1, e1 := core.changes_diff_read(repo, "tracked.txt", "", "HEAD", .Uncommitted, 'M', staged = false)
	testing.expect_value(t, e1, "")
	testing.expect(t, !strings.contains(h1, "deleted file mode"), h1)
	p1 := diff_build_hunk_patch("tracked.txt", "", d1, h1, a)
	defer delete(p1, a)
	testing.expect_value(t, core.changes_stage_hunk(repo, p1, reverse = false), "")
	ls1, ls1_ok := git_do(repo, "ls-files", "--stage", "tracked.txt")
	testing.expect(t, ls1_ok && strings.contains(ls1, "tracked.txt"), "tracked.txt must remain in index (not deleted)")
	show1, show1_ok := git_do(repo, "show", ":tracked.txt")
	testing.expect(t, show1_ok && show1 == "", "tracked.txt staged content must be empty")
	// Also verify fallback without header never guesses deleted/new file mode
	p1_no_hdr := diff_build_hunk_patch("tracked.txt", "", d1, "", a)
	defer delete(p1_no_hdr, a)
	testing.expect(t, !strings.contains(p1_no_hdr, "deleted file mode"), p1_no_hdr)

	// Case 2: Adding lines to an empty tracked file (@@ -0,0 +1,2 @@) succeeds cleanly.
	_ = os.write_entire_file(fmt.tprintf("%s/empty.txt", repo), transmute([]u8)string("alpha\nbeta\n"))
	d2, h2, e2 := core.changes_diff_read(repo, "empty.txt", "", "HEAD", .Uncommitted, 'M', staged = false)
	testing.expect_value(t, e2, "")
	testing.expect(t, !strings.contains(h2, "new file mode"), h2)
	p2 := diff_build_hunk_patch("empty.txt", "", d2, h2, a)
	defer delete(p2, a)
	testing.expect_value(t, core.changes_stage_hunk(repo, p2, reverse = false), "")
	show2, show2_ok := git_do(repo, "show", ":empty.txt")
	testing.expect(t, show2_ok && show2 == "alpha\nbeta\n", show2)

	// Case 3: Deleting & staging a 0755 executable file, then unstaging its hunk preserves mode 100755.
	_, ok = git_do(repo, "rm", "-q", "run.sh")
	testing.expect(t, ok, "git rm run.sh")
	d3, h3, e3 := core.changes_diff_read(repo, "run.sh", "", "HEAD", .Uncommitted, 'D', staged = true)
	testing.expect_value(t, e3, "")
	testing.expect(t, strings.contains(h3, "deleted file mode 100755"), h3)
	p3 := diff_build_hunk_patch("run.sh", "", d3, h3, a)
	defer delete(p3, a)
	testing.expect_value(t, core.changes_stage_hunk(repo, p3, reverse = true), "")
	ls3, ls3_ok := git_do(repo, "ls-files", "--stage", "run.sh")
	testing.expect(t, ls3_ok && strings.has_prefix(ls3, "100755 "), ls3)
}

// P1-2 regression: truncated hunks are marked complete == false and strictly rejected by changes_stage_hunk.
@(test)
diff_truncated_hunk_rejected :: proc(t: ^testing.T) {
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, context.allocator)
	defer {
		testing.expect_value(t, len(track.allocation_map), 0)
		testing.expect_value(t, len(track.bad_free_array), 0)
		mem.tracking_allocator_destroy(&track)
	}
	a := mem.tracking_allocator(&track)

	// Parse check: header declares 5 old & 5 new lines, but diff is cut off after 2 lines
	trunc := "@@ -1,5 +1,5 @@\n line 1\n-line 2\n"
	doc := diff_parse(trunc, "big.txt", -1, a)
	defer diff_doc_destroy(&doc)
	if testing.expect_value(t, len(doc.hunks), 1) {
		testing.expect(t, !doc.hunks[0].complete, "truncated hunk must have complete == false")
	}

	// Real git repo check: changes_stage_hunk rejects truncated patch (no --recount / --unidiff-zero)
	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	dir := fmt.aprintf("%s/deckhand-diff-trunc-test-%d", strings.trim_right(tmp, "/"), time.now()._nsec, allocator = a)
	defer {
		_ = os.remove_all(dir)
		delete(dir, a)
	}
	_ = os.make_directory_all(dir)
	repo := core.fs_real(dir, a)
	defer delete(repo, a)

	git_do :: proc(r: string, args: ..string) -> (string, bool) {
		full := make([dynamic]string, context.temp_allocator)
		append(&full, "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main")
		append(&full, ..args)
		return core.git_run(r, ..full[:])
	}
	_, ok := git_do(repo, "init", "-q")
	if !testing.expect(t, ok, "git init") do return
	_ = os.write_entire_file(fmt.tprintf("%s/big.txt", repo), transmute([]u8)string("line 1\nline 2\nline 3\nline 4\nline 5\n"))
	_, _ = git_do(repo, "add", "big.txt")
	_, _ = git_do(repo, "commit", "-qm", "init")
	_ = os.write_entire_file(fmt.tprintf("%s/big.txt", repo), transmute([]u8)string("line 1\nLINE 2\nline 3\nline 4\nline 5\n"))

	bad_patch := diff_build_hunk_patch("big.txt", "", trunc, "", a)
	defer delete(bad_patch, a)
	testing.expect(t, core.changes_stage_hunk(repo, bad_patch, reverse = false) != "", "git apply must reject truncated hunk")
	staged, _, _ := core.changes_diff_read(repo, "big.txt", "", "HEAD", .Uncommitted, 'M', staged = true)
	testing.expect_value(t, staged, "")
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
