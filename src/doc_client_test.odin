package main

// The window's editor tabs as views of the core's documents (doc_client.odin), through the real
// commands and the real link (the unit tests' host link: the window's frames as in the app):
//
// - the window and another client (a paired browser, the core itself) editing one file
//   concurrently converge to the core's text, over every small pair of edits and both arrival
//   orders, with the core's tie-break at one place (the lower link_serial first);
// - two editor tabs of one file are one document: typing shows in both at once, and they share
//   dirty, saved and Keep mine;
// - a window that went with unsaved typing finds it again (a new tab of the file, or the window
//   coming back: a re-snap), not a byte lost;
// - the core's undo of the window's own batch comes back to it as a patch.
// doc_win_check (the views' invariants) runs after every step.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:testing"
import "core:time"
import "core"

@(private = "file")
dc_setup :: proc() -> string {
	context.allocator = runtime.heap_allocator()
	for _ in 0 ..< 500 {
		core.inbox_drain()
		busy := false
		for _, e in editors do if e.git.loading do busy = true
		if !busy do break
		time.sleep(10 * time.Millisecond)
	}
	next_id := state.next_id
	ids := make([dynamic]u64, context.temp_allocator)
	for id, _ in editors do append(&ids, id)
	for id in ids do editor_drop(id)
	context.allocator = tk_window_reset()
	state.next_id = next_id
	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	made := fmt.tprintf("%s/deckhand-docwin-test-%d", strings.trim_right(tmp, "/"), time.now()._nsec)
	os.make_directory_all(made)
	dir := core.fs_real(made, context.allocator)
	append(&state.projects, core.Project{id = core.new_id(), cwd = dir, label = "proj"})
	s := core.Open_Session{id = core.new_id(), pi_session_id = strings.clone("s-1"), project_id = state.projects[0].id, cwd = dir}
	append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi", status = .Exited})
	s.active_tab = s.tabs[0].id
	append(&state.open_sessions, s)
	state.current_session = s.id
	return dir
}

@(private = "file")
dc_done :: proc() {
	context.allocator = runtime.heap_allocator()
	ids := make([dynamic]u64, context.temp_allocator)
	for id, _ in editors do append(&ids, id)
	for id in ids do editor_drop(id)
	core.tk_reset()
}

@(private = "file")
dc_file :: proc(dir, name, text: string) -> string {
	p, _ := filepath.join({dir, name}, context.temp_allocator)
	_ = os.write_entire_file(p, transmute([]u8)text)
	return p
}

@(private = "file")
dc_open :: proc(t: ^testing.T, path: string, loc := #caller_location) -> ^Editor {
	r := core.run_command(core.Open_File{path = path}, {kind = .Script})
	testing.expectf(t, r.ok, "open %s: %s", path, r.error, loc = loc)
	e := editor_of(r.created_id)
	testing.expect(t, e != nil && e.doc != 0, "a view of the core's document", loc = loc)
	return e
}

@(private = "file")
dc_text :: proc(e: ^Editor) -> string {return tb_text(&e.buf, context.temp_allocator)}

@(private = "file")
dc_core_text :: proc(e: ^Editor) -> string {
	d := core.doc_find(e.doc)
	if d == nil do return "<no document>"
	return tb_text(&d.buf, context.temp_allocator)
}

@(private = "file")
dc_check :: proc(t: ^testing.T, loc := #caller_location) -> bool {
	err := doc_win_check()
	return testing.expectf(t, err == "", "doc_win_check: %s", err, loc = loc)
}

// Another client's batch on the document at base (the core rebases it).
@(private = "file")
dc_remote :: proc(e: ^Editor, base: u64, op: core.Doc_Op, who: core.Caller) -> core.Result {
	return core.run_command(core.Doc_Edit{doc_id = u64(e.doc), base_rev = base, ops = {core.doc_op_json(op)}}, who)
}

DC_WEB :: core.Caller{kind = .UI, web = true, web_device = 41}
DC_CORE :: core.Caller{kind = .Internal}

// Every pair (the window's typing, another's batch on the same revision) over a small text, both
// orders of arrival, a browser (a higher serial than the window's) and the core (a lower one):
// the window's text is the core's after each, and at one place the lower serial's insert is first.
@(test)
doc_client_concurrent_edits_converge :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := dc_setup()
	defer dc_done()
	path := dc_file(dir, "c.txt", "abcd")
	BASE :: "abcd"
	mine := []core.Doc_Op{{at = 0, ins = "N"}, {at = 2, ins = "N"}, {at = 4, ins = "N"}, {at = 1, del = 2}, {at = 1, del = 2, ins = "NN"}}
	theirs := []core.Doc_Op{{at = 0, ins = "W"}, {at = 2, ins = "W"}, {at = 4, ins = "W"}, {at = 2, del = 2}, {at = 0, del = 3, ins = "WW"}}
	cases, ties, patched := 0, 0, 0
	for who in ([]core.Caller{DC_WEB, DC_CORE}) {
		for m in mine do for o in theirs do for remote_first in ([]bool{true, false}) {
			e := editor_new(core.new_id(), path) // a fresh tab's view each time (the last one's closed)
			if !testing.expect(t, e.doc != 0) || !dc_check(t) do return
			w := doc_win_of(e)
			base := w.rev
			before := w.counts.patches
			// the window types (unsent), the other sends on the same revision
			ed_set_cursor(e, m.at, false)
			ed_set_cursor(e, m.at + m.del, true)
			ed_insert(e, m.ins, .Other)
			if !dc_check(t) do return
			if remote_first {
				testing.expect(t, dc_remote(e, base, o, who).ok)
				if !dc_check(t) do return
				doc_win_flush(w)
			} else {
				doc_win_flush(w)
				testing.expect(t, dc_remote(e, base, o, who).ok) // rebased over the window's batch
			}
			if !dc_check(t) do return
			patched += w.counts.patches - before
			got, want := dc_text(e), dc_core_text(e)
			testing.expectf(t, got == want, "%v %v %v first=%v: window %q core %q", who.kind, m, o, remote_first, got, want)
			if m.at == o.at && m.del == 0 && o.del == 0 {
				// one place: the lower serial's insert first (the browser's is higher, the core's lower)
				first := who.kind == .Internal ? "W" : "N"
				testing.expectf(t, strings.has_prefix(got[m.at:], first), "tie %v at %d: %q", who.kind, m.at, got)
				ties += 1
			}
			cases += 1
			editor_drop(e.tab_id)
			_ = os.write_entire_file(path, transmute([]u8)string(BASE))
		}
	}
	testing.expect_value(t, cases, 2 * len(mine) * len(theirs) * 2)
	testing.expect_value(t, ties, 2 * 3 * 2)
	testing.expectf(t, patched == cases, "every other batch came as a patch (%d of %d)", patched, cases)
	testing.expect_value(t, len(doc_wins), 0)
}

// Two tabs of one file: one document, the same text at once, the same dirty and saved state; a
// browser's batch reaches both; Keep mine and a save of one are the other's too.
@(test)
doc_client_two_views_share_one_document :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := dc_setup()
	defer dc_done()
	path := dc_file(dir, "two.txt", "one\ntwo\n")
	a := dc_open(t, path)
	if a == nil do return
	b := editor_new(core.new_id(), path)
	defer editor_drop(b.tab_id)
	testing.expect(t, b.doc == a.doc, "the same document")
	testing.expect_value(t, len(doc_win_of(a).views), 2)
	ed_set_cursor(a, 3, false)
	ed_insert(a, "!")
	testing.expect_value(t, dc_text(b), "one!\ntwo\n")
	testing.expect(t, editor_dirty(a) && editor_dirty(b), "both dirty")
	dc_check(t)
	// b's caret stays on its text
	ed_set_cursor(b, 6, false)
	ed_insert(b, "T")
	testing.expect_value(t, dc_text(a), "one!\ntTwo\n")
	doc_win_flush_all()
	testing.expect_value(t, dc_core_text(a), "one!\ntTwo\n")
	// a browser's batch: both views, carets moved
	w := doc_win_of(a)
	testing.expect(t, dc_remote(a, w.rev, {at = 0, ins = ">> "}, DC_WEB).ok)
	testing.expect_value(t, dc_text(a), ">> one!\ntTwo\n")
	testing.expect_value(t, dc_text(b), ">> one!\ntTwo\n")
	testing.expect_value(t, b.cursor, 10)
	dc_check(t)
	// saving one saves both
	testing.expect_value(t, editor_save(b), "")
	testing.expect(t, !editor_dirty(a) && !editor_dirty(b), "both clean")
	data, _ := os.read_entire_file(path, context.temp_allocator)
	testing.expect_value(t, string(data), ">> one!\ntTwo\n")
	// changed on disk while dirty: Keep mine in one is the other's too; the save writes over
	ed_insert(a, "x")
	time.sleep(5 * time.Millisecond)
	_ = os.write_entire_file(path, transmute([]u8)string("theirs\n"))
	editor_check_disk(a)
	editor_check_disk(b)
	testing.expect(t, a.disk_changed && b.disk_changed, "both see the change")
	editor_keep_mine(a)
	testing.expect(t, !a.disk_changed && !b.disk_changed, "kept in both")
	testing.expect_value(t, editor_save(a), "")
	data, _ = os.read_entire_file(path, context.temp_allocator)
	testing.expect_value(t, string(data), dc_text(b))
	testing.expect(t, !editor_dirty(b))
	dc_check(t)
	// closing one tab keeps the other's document
	editor_drop(a.tab_id)
	testing.expect(t, doc_win_of(b) != nil && core.doc_find(b.doc) != nil)
	testing.expect_value(t, len(doc_win_of(b).views), 1)
	dc_check(t)
}

// A clean view follows the file through the core: the disk changes, the core reloads the
// document, its batch comes back as a patch, the view clean on the new text.
@(test)
doc_client_clean_view_follows_the_file :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := dc_setup()
	defer dc_done()
	path := dc_file(dir, "f.txt", "a\n")
	e := dc_open(t, path)
	if e == nil do return
	time.sleep(5 * time.Millisecond)
	_ = os.write_entire_file(path, transmute([]u8)string("a\nb\n"))
	editor_check_disk(e)
	testing.expect_value(t, dc_text(e), "a\nb\n")
	testing.expect_value(t, dc_core_text(e), "a\nb\n")
	testing.expect(t, !editor_dirty(e) && !e.disk_changed)
	testing.expect_value(t, doc_win_of(e).counts.patches, 1)
	// dirty: the banner, then Reload takes the file's text
	ed_insert(e, "q")
	time.sleep(5 * time.Millisecond)
	_ = os.write_entire_file(path, transmute([]u8)string("new\n"))
	editor_check_disk(e)
	testing.expect(t, e.disk_changed && editor_dirty(e))
	editor_take_disk(e)
	testing.expect_value(t, dc_text(e), "new\n")
	testing.expect_value(t, dc_core_text(e), "new\n")
	testing.expect(t, !editor_dirty(e) && !e.disk_changed)
	dc_check(t)
}

// The window goes with unsaved typing: the core keeps the document; a new tab of the file, or
// the window's views coming back (a re-snap, with a browser's edit meanwhile), have every byte.
@(test)
doc_client_reopen_finds_the_unsaved_text :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := dc_setup()
	defer dc_done()
	path := dc_file(dir, "r.txt", "saved\n")
	e := dc_open(t, path)
	if e == nil do return
	ed_set_cursor(e, 5, false)
	ed_insert(e, " but not this é\r\n")
	doc_win_flush_all()
	id := e.doc
	typed := dc_text(e)
	// the window goes: its editors freed without closing their views
	tab := e.tab_id
	editor_free(e)
	delete_key(&editors, tab)
	testing.expect_value(t, len(doc_wins), 0)
	d := core.doc_find(id)
	testing.expect(t, d != nil && core.doc_dirty(d), "the core keeps the unsaved document")
	// a tab of the file again: the document's text, unsaved
	e2 := editor_new(core.new_id(), path)
	defer editor_drop(e2.tab_id)
	testing.expect_value(t, e2.doc, id)
	testing.expect_value(t, dc_text(e2), typed)
	testing.expect(t, editor_dirty(e2), "unsaved")
	data, _ := os.read_entire_file(path, context.temp_allocator)
	testing.expect_value(t, string(data), "saved\n")
	// the window away again (its views stay, the link goes): typing it did not send, a browser's batch meanwhile
	ed_set_cursor(e2, 0, false)
	ed_insert(e2, "[mine]")
	w := doc_win_of(e2)
	client_host_set(false)
	testing.expect(t, dc_remote(e2, core.doc_find(id).rev, {at = len(typed), ins = "[web]"}, DC_WEB).ok)
	client_host_set(true)
	testing.expect_value(t, w.counts.patches, 0)
	doc_win_relink_all()
	doc_win_flush_all()
	testing.expect_value(t, dc_text(e2), strings.concatenate({"[mine]", typed, "[web]"}, context.temp_allocator))
	testing.expect_value(t, dc_core_text(e2), dc_text(e2))
	testing.expect_value(t, w.counts.resnaps, 1)
	dc_check(t)
}

// The core's undo of the window's own batch: it comes back as a patch (no other way to the text).
@(test)
doc_client_core_undo_comes_back :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := dc_setup()
	defer dc_done()
	e := dc_open(t, dc_file(dir, "u.txt", "x\n"))
	if e == nil do return
	ed_insert(e, "abc")
	doc_win_flush_all()
	testing.expect_value(t, doc_win_core_undo(e), "")
	testing.expect_value(t, dc_text(e), "x\n")
	testing.expect_value(t, doc_win_of(e).counts.patches, 1)
	testing.expect_value(t, doc_win_of(e).counts.resnaps, 0)
	testing.expect_value(t, doc_win_core_undo(e, redo = true), "")
	testing.expect_value(t, dc_text(e), "abcx\n")
	dc_check(t)
}
