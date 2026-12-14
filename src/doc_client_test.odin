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

// ---- replies that never came, re-entrant calls, a restarted core (doc_client.odin) ----

@(private = "file")
dc_hook_ran: bool // the hooked command ran in the core before its reply was lost

@(private = "file")
dc_hook_tab: u64 // the tab a hook drops (a view_drop read while the window waits)

@(private = "file")
dc_hook_calls: int

// A doc_edit's reply that never came (CLIENT_WAIT, a lost link): the core took it or not (dc_hook_ran).
@(private = "file")
dc_edit_pending :: proc(cmd: core.Command, kind: core.Caller_Kind) -> (core.Result, bool) {
	if _, is := cmd.(core.Doc_Edit); !is do return {}, false
	client_call_hook = nil
	if dc_hook_ran do core.run_command(cmd, {kind = kind})
	return {ok = true, pending = true}, true
}

@(private = "file")
dc_save_pending :: proc(cmd: core.Command, kind: core.Caller_Kind) -> (core.Result, bool) {
	if _, is := cmd.(core.Doc_Save); !is do return {}, false
	client_call_hook = nil
	if dc_hook_ran do core.run_command(cmd, {kind = kind})
	return {ok = true, pending = true}, true
}

@(private = "file")
dc_open_pending :: proc(cmd: core.Command, kind: core.Caller_Kind) -> (core.Result, bool) {
	if _, is := cmd.(core.Doc_Open); !is do return {}, false
	client_call_hook = nil
	core.run_command(cmd, {kind = kind}) // the core attached the tab; its reply is late
	return {ok = true, pending = true}, true
}

// A command that runs, and while the window waits for its reply the tab's view_drop is read.
@(private = "file")
dc_drop_on: enum {
	Open,
	Save,
	Edit,
}

@(private = "file")
dc_drop_during :: proc(cmd: core.Command, kind: core.Caller_Kind) -> (core.Result, bool) {
	#partial switch _ in cmd {
	case core.Doc_Open: if dc_drop_on != .Open do return {}, false
	case core.Doc_Save: if dc_drop_on != .Save do return {}, false
	case core.Doc_Edit: if dc_drop_on != .Edit do return {}, false
	case: return {}, false
	}
	client_call_hook = nil
	r := core.run_command(cmd, {kind = kind})
	editor_drop(dc_hook_tab)
	return r, true
}

@(private = "file")
dc_count_opens :: proc(cmd: core.Command, kind: core.Caller_Kind) -> (core.Result, bool) {
	if _, is := cmd.(core.Doc_Open); is do dc_hook_calls += 1
	return {}, false
}

// A doc_edit whose reply never came is not confirmed: the typing stays, the document is opened
// again and the core's text says whether it took the batch: the typing is there once, whether the
// core took it or not, with or without another's batch meanwhile.
@(test)
doc_client_pending_edit_is_never_taken_as_confirmed :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := dc_setup()
	defer dc_done()
	defer client_call_hook = nil
	for took in ([]bool{false, true}) do for others in ([]bool{false, true}) {
		e := dc_open(t, dc_file(dir, fmt.tprintf("p-%v-%v.txt", took, others), "abc\n"))
		if e == nil do return
		w := doc_win_of(e)
		ed_set_cursor(e, 3, false)
		ed_insert(e, "X")
		dc_hook_ran = took
		client_call_hook = dc_edit_pending
		doc_win_flush(w)
		client_call_hook = nil
		testing.expect_value(t, dc_text(e), "abcX\n")
		if !dc_check(t) do return
		if others do testing.expect(t, dc_remote(e, core.doc_find(e.doc).rev, {at = 0, ins = "W"}, DC_WEB).ok)
		doc_win_flush_all()
		want := others ? "WabcX\n" : "abcX\n"
		testing.expectf(t, dc_text(e) == want, "took=%v others=%v: window %q", took, others, dc_text(e))
		testing.expectf(t, dc_core_text(e) == want, "took=%v others=%v: core %q", took, others, dc_core_text(e))
		testing.expect(t, !w.need_resnap && !w.inflight && w.pre < 0)
		if !dc_check(t) do return
		editor_drop(e.tab_id)
	}
	testing.expect_value(t, len(doc_wins), 0)
}

// A save whose reply never came is not a save: the tab stays dirty (closing it asks), and the
// next save writes it.
@(test)
doc_client_pending_save_stays_dirty :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := dc_setup()
	defer dc_done()
	defer client_call_hook = nil
	for took in ([]bool{false, true}) {
		path := dc_file(dir, fmt.tprintf("s-%v.txt", took), "saved\n")
		e := dc_open(t, path)
		if e == nil do return
		ed_insert(e, "new ")
		doc_win_flush_all()
		dc_hook_ran = took
		client_call_hook = dc_save_pending
		err := editor_save(e)
		client_call_hook = nil
		testing.expectf(t, err != "", "took=%v: a pending save is not saved", took)
		testing.expect(t, editor_dirty(e), "still dirty: closing the tab asks")
		testing.expect_value(t, editor_save(e), "")
		testing.expect(t, !editor_dirty(e))
		data, _ := os.read_entire_file(path, context.temp_allocator)
		testing.expect_value(t, string(data), "new saved\n")
		dc_check(t)
		editor_drop(e.tab_id)
	}
}

// A doc_open whose reply never came (the core attached the tab): the editor is attached again
// shortly, the typing it took meanwhile kept.
@(test)
doc_client_pending_attach_attaches_again :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := dc_setup()
	defer dc_done()
	defer client_call_hook = nil
	path := dc_file(dir, "a.txt", "file\n")
	client_call_hook = dc_open_pending
	e := editor_new(core.new_id(), path)
	client_call_hook = nil
	if !testing.expect(t, e != nil) do return
	testing.expect_value(t, e.doc, core.Doc_Id(0))
	ed_insert(e, "typed ")
	time.sleep(150 * time.Millisecond) // the retry's wait
	doc_win_flush_all()
	testing.expect(t, e.doc != 0, "attached again")
	testing.expect_value(t, dc_text(e), "typed file\n")
	testing.expect_value(t, dc_core_text(e), "typed file\n")
	dc_check(t)
}

// Over DOC_BATCH_BYTES_MAX inserted at once (a paste of 1.6 MiB): sent in parts of whole characters
// that never split a "\r\n" (nor leave a "\r" before the text's "\n"), and saved.
@(test)
doc_client_large_paste_goes_in_parts :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := dc_setup()
	defer dc_done()
	path := dc_file(dir, "big.txt", "head\nend\r\n")
	e := dc_open(t, path)
	if e == nil do return
	b := strings.builder_make(context.temp_allocator)
	for _ in 0 ..< 512 * 1024 - 1 do strings.write_byte(&b, 'a')
	strings.write_byte(&b, '\r') // the first part's last byte: the document's "\n" follows it
	for strings.builder_len(b) < 1600 * 1024 do strings.write_string(&b, "ab\r\n😀é")
	big := strings.to_string(b)
	ed_replace(e, 4, 4, big)
	doc_win_flush_all()
	w := doc_win_of(e)
	testing.expect_value(t, w.refused, "")
	testing.expect(t, dc_core_text(e) == dc_text(e), "the core has every part")
	testing.expect(t, w.counts.sent >= 4, "in parts")
	testing.expect_value(t, editor_save(e), "")
	data, _ := os.read_entire_file(path, context.temp_allocator)
	testing.expect(t, string(data) == dc_text(e) && len(data) == len(big) + 10, "saved whole")
	testing.expect(t, !editor_dirty(e))
	dc_check(t)
}

// A view_drop read while the window waits for a document command's reply (the nested frame
// loop): the editor and the document it freed are never used after, nothing leaks.
@(test)
doc_client_view_drop_while_waiting :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := dc_setup()
	defer dc_done()
	defer client_call_hook = nil
	path := dc_file(dir, "re.txt", "text\n")
	// during the attach's doc_open
	dc_hook_tab = core.new_id()
	dc_drop_on = .Open
	client_call_hook = dc_drop_during
	e := editor_new(dc_hook_tab, path)
	client_call_hook = nil
	testing.expect(t, e == nil, "the tab went: no editor")
	testing.expect(t, editor_of(dc_hook_tab) == nil)
	testing.expect_value(t, len(doc_wins), 0)
	// during a save's doc_save
	e = dc_open(t, path)
	if e == nil do return
	ed_insert(e, "x")
	doc_win_flush_all()
	dc_hook_tab = e.tab_id
	dc_drop_on = .Save
	client_call_hook = dc_drop_during
	err := editor_save(e)
	client_call_hook = nil
	testing.expect(t, err != "", "the tab went: not reported saved")
	testing.expect(t, editor_of(dc_hook_tab) == nil)
	testing.expect_value(t, len(doc_wins), 0)
	// during the closing tab's own last doc_edit (a new tab: the core still has the last one's record)
	e = editor_new(core.new_id(), path)
	if !testing.expect(t, e != nil && e.doc != 0) do return
	ed_insert(e, "y")
	dc_hook_tab = e.tab_id
	dc_drop_on = .Edit
	client_call_hook = dc_drop_during
	editor_drop(e.tab_id)
	client_call_hook = nil
	testing.expect(t, editor_of(dc_hook_tab) == nil)
	testing.expect_value(t, len(doc_wins), 0)
	dc_check(t)
}

// The core restarts (its documents gone, their ids given out again): the window's views keep
// their whole text, acknowledged but unsaved edits too, even when the new core gives the file the
// old id, or another view's old id; one flush settles every document.
@(test)
doc_client_core_restart_keeps_the_unsaved_text :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := dc_setup()
	defer dc_done()
	epoch := client.core_epoch
	defer client.core_epoch = epoch
	pa, pb := dc_file(dir, "ra.txt", "alpha\n"), dc_file(dir, "rb.txt", "beta\n")
	a, b := dc_open(t, pa), dc_open(t, pb)
	if a == nil || b == nil do return
	ida, idb := a.doc, b.doc
	ed_insert(a, "A1 ")
	ed_insert(b, "B1 ")
	doc_win_flush_all() // acknowledged: the old core's unsaved text
	ed_insert(a, "A2 ") // unsent
	ta, tb := dc_text(a), dc_text(b)
	// a restart that gives a's file a's old id
	core.doc_service_reset()
	client.core_epoch += 1
	state.next_id = u64(ida) - 1
	doc_win_relink_all()
	doc_win_flush(doc_win_of(a))
	testing.expect_value(t, a.doc, ida)
	doc_win_flush_all()
	testing.expect_value(t, dc_text(a), ta)
	testing.expect_value(t, dc_text(b), tb)
	testing.expect_value(t, dc_core_text(a), ta)
	testing.expect_value(t, dc_core_text(b), tb)
	if !dc_check(t) do return
	// another restart that gives b's file a's old id first
	ida = a.doc
	core.doc_service_reset()
	client.core_epoch += 1
	state.next_id = u64(ida) - 1
	doc_win_relink_all()
	doc_win_flush(doc_win_of(b))
	testing.expect_value(t, b.doc, ida)
	doc_win_flush_all()
	wa, wb := doc_win_of(a), doc_win_of(b)
	testing.expect(t, wa != nil && wb != nil && !wa.need_resnap && !wb.need_resnap, "both opened again in one flush")
	testing.expect_value(t, dc_text(a), ta)
	testing.expect_value(t, dc_core_text(a), ta)
	testing.expect_value(t, dc_core_text(b), tb)
	_ = idb
	dc_check(t)
}

// A dirty document whose file was deleted opens again (the core's live one, by its path) and is
// saved by making the file again.
@(test)
doc_client_deleted_file_resnaps_and_saves :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := dc_setup()
	defer dc_done()
	path := dc_file(dir, "gone.txt", "keep\n")
	e := dc_open(t, path)
	if e == nil do return
	ed_insert(e, "mine ")
	doc_win_flush_all()
	os.remove(path)
	w := doc_win_of(e)
	w.need_resnap = true
	doc_win_flush_all()
	testing.expect(t, !w.need_resnap, "opened again")
	testing.expect_value(t, editor_save(e), "")
	data, _ := os.read_entire_file(path, context.temp_allocator)
	testing.expect_value(t, string(data), "mine keep\n")
	dc_check(t)
}

// A document that cannot be opened again (a restarted core, the file gone) is not asked for every
// frame, its text stays, and a save says why.
@(test)
doc_client_resnap_that_fails_waits :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := dc_setup()
	defer dc_done()
	defer client_call_hook = nil
	epoch := client.core_epoch
	defer client.core_epoch = epoch
	path := dc_file(dir, "lost.txt", "keep\n")
	e := dc_open(t, path)
	if e == nil do return
	ed_insert(e, "mine ")
	doc_win_flush_all()
	core.doc_service_reset()
	client.core_epoch += 1
	os.remove(path)
	doc_win_relink_all()
	dc_hook_calls = 0
	client_call_hook = dc_count_opens
	for _ in 0 ..< 5 do doc_win_flush_all()
	client_call_hook = nil
	testing.expect_value(t, dc_hook_calls, 1)
	err := editor_save(e)
	testing.expectf(t, strings.contains(err, "no such file"), "why: %q", err)
	testing.expect_value(t, dc_text(e), "mine keep\n")
	dc_check(t)
}

// The file changed on disk while the core's document is dirty (another client's edits) though the
// view's own history is clean: never reloaded without asking (the banner).
@(test)
doc_client_disk_change_never_reloads_a_dirty_document :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := dc_setup()
	defer dc_done()
	path := dc_file(dir, "d.txt", "a\n")
	e := dc_open(t, path)
	if e == nil do return
	w := doc_win_of(e)
	testing.expect(t, dc_remote(e, w.rev, {at = 0, ins = "W"}, DC_WEB).ok)
	ed_undo(e) // the view's own history back to clean; the core's document is still dirty
	doc_win_flush_all()
	testing.expect(t, !editor_dirty(e) && w.core_dirty)
	time.sleep(5 * time.Millisecond)
	_ = os.write_entire_file(path, transmute([]u8)string("theirs\n"))
	editor_check_disk(e)
	testing.expect(t, e.disk_changed, "the banner, not a reload")
	testing.expect_value(t, dc_core_text(e), "a\n")
	dc_check(t)
}

// A patch the window never got (a dropped frame): a save of the revision it has is refused, and
// the document is opened again, so the next save works; a save of revision 0 (the core's current)
// writes the core's text: the view takes it then.
@(test)
doc_client_save_after_a_lost_patch_recovers :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := dc_setup()
	defer dc_done()
	path := dc_file(dir, "l.txt", "x\n")
	e := dc_open(t, path)
	if e == nil do return
	w := doc_win_of(e)
	client_host_set(false)
	testing.expect(t, dc_remote(e, w.rev, {at = 0, ins = "W"}, DC_WEB).ok)
	client_host_set(true)
	testing.expect_value(t, editor_save(e), "")
	data, _ := os.read_entire_file(path, context.temp_allocator)
	testing.expect_value(t, string(data), "Wx\n")
	testing.expect_value(t, dc_text(e), "Wx\n")
	testing.expect(t, !editor_dirty(e))
	if !dc_check(t) do return
	ed_insert(e, "y")
	doc_win_flush_all()
	client_host_set(false)
	testing.expect(t, dc_remote(e, w.rev, {at = 0, ins = "V"}, DC_WEB).ok)
	client_host_set(true)
	err := editor_save(e)
	testing.expectf(t, strings.contains(err, "is not the document's"), "refused: %q", err)
	testing.expect(t, w.need_resnap, "opened again at the next flush")
	doc_win_flush_all()
	testing.expect_value(t, editor_save(e), "")
	data, _ = os.read_entire_file(path, context.temp_allocator)
	testing.expect_value(t, string(data), dc_text(e))
	testing.expect(t, strings.has_prefix(dc_text(e), "V"), "the patch it missed")
	dc_check(t)
}

// A tab's file moved onto a path another tab shows: one document, every view the moved tab's text.
@(test)
doc_client_move_onto_an_open_file_keeps_one_text :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := dc_setup()
	defer dc_done()
	pa, pb := dc_file(dir, "ma.txt", "from a\n"), dc_file(dir, "mb.txt", "b's\n")
	a, b := dc_open(t, pa), dc_open(t, pb)
	if a == nil || b == nil do return
	ed_insert(a, "typed ")
	ed_insert(b, "B ")
	testing.expect(t, os.rename(pa, pb) == nil)
	tab_view_moved(a.tab_id, pb)
	testing.expect(t, a.doc != 0 && a.doc == b.doc, "one document")
	testing.expect_value(t, dc_text(a), "typed from a\n")
	testing.expect_value(t, dc_text(b), "typed from a\n")
	if !dc_check(t) do return
	doc_win_flush_all()
	testing.expect_value(t, dc_core_text(b), "typed from a\n")
	dc_check(t)
}

// A patch at the unsent range's edge that makes a "\r\n" there: the range moves onto whole line
// ends, the batch is taken. And typing while a batch is in flight, then a patch before its reply:
// the range is measured on the text with that batch.
@(test)
doc_client_patch_keeps_the_unsent_range_whole :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := dc_setup()
	defer dc_done()
	defer client_call_hook = nil
	e := dc_open(t, dc_file(dir, "cr.txt", "x\ry"))
	if e == nil do return
	w := doc_win_of(e)
	ed_replace(e, 2, 2, "Z")
	testing.expect(t, dc_remote(e, w.rev, {at = 2, del = 1, ins = "\nQ"}, DC_WEB).ok)
	testing.expect_value(t, dc_text(e), "x\rZ\nQ")
	if !dc_check(t) do return
	doc_win_flush_all()
	testing.expect_value(t, w.refused, "")
	testing.expect_value(t, dc_core_text(e), "x\rZ\nQ")
	if !dc_check(t) do return
	// in flight
	e2 := dc_open(t, dc_file(dir, "fl.txt", "abcd"))
	if e2 == nil do return
	dc_hook_tab = e2.tab_id
	ed_replace(e2, 0, 0, "X")
	client_call_hook = proc(cmd: core.Command, kind: core.Caller_Kind) -> (core.Result, bool) {
		if _, is := cmd.(core.Doc_Edit); !is do return {}, false
		client_call_hook = nil
		e := editor_of(dc_hook_tab)
		ed_replace(e, 5, 5, "Y") // typing while the batch is out (a nested editor command)
		dc_remote(e, core.doc_find(e.doc).rev, {at = 2, ins = "W"}, DC_WEB) // a patch before its reply
		return core.run_command(cmd, {kind = kind}), true
	}
	doc_win_flush(doc_win_of(e2))
	client_call_hook = nil
	if !dc_check(t) do return
	doc_win_flush_all()
	testing.expect_value(t, dc_text(e2), "XabWcdY")
	testing.expect_value(t, dc_core_text(e2), "XabWcdY")
	dc_check(t)
}

@(private = "file")
dc_nested_err: string // doc_win_check inside a hook's nested frame

// Another client's batch past a gap, then an agent's show_file and save_file read while the
// window's doc_edit waits: the nested attach and save never re-snap the document under the batch
// in flight; the re-snap runs at the next flush, the typing there once.
@(test)
doc_client_nested_resnap_waits_for_the_batch_in_flight :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := dc_setup()
	defer dc_done()
	defer client_call_hook = nil
	path := dc_file(dir, "nr.txt", "abc\n")
	e := dc_open(t, path)
	if e == nil do return
	w := doc_win_of(e)
	ed_set_cursor(e, 3, false)
	ed_insert(e, "X")
	dc_hook_tab = e.tab_id
	dc_nested_err = ""
	client_call_hook = proc(cmd: core.Command, kind: core.Caller_Kind) -> (core.Result, bool) {
		if _, is := cmd.(core.Doc_Edit); !is do return {}, false
		client_call_hook = nil
		r := core.run_command(cmd, {kind = kind}) // the core takes it (r+1)
		e := editor_of(dc_hook_tab)
		client_host_set(false) // its patch is lost: the next one is a gap
		dc_remote(e, core.doc_find(e.doc).rev, {at = 3, ins = "Q"}, DC_WEB)
		client_host_set(true)
		dc_remote(e, core.doc_find(e.doc).rev, {at = 5, ins = "Z"}, DC_WEB) // r+3: a gap
		path := strings.clone(e.path, context.temp_allocator)
		b := editor_new(core.new_id(), path) // an agent's show_file: attach, flush_all
		if err := doc_win_check(); err != "" && dc_nested_err == "" do dc_nested_err = err
		_ = doc_win_save(e) // an agent's save_file
		if err := doc_win_check(); err != "" && dc_nested_err == "" do dc_nested_err = err
		if b != nil do dc_hook_tab = b.tab_id
		return r, true
	}
	doc_win_flush(w)
	client_call_hook = nil
	testing.expectf(t, dc_nested_err == "", "nested: %s", dc_nested_err)
	if !dc_check(t) do return
	doc_win_flush_all()
	want := "abcQXZ\n"
	testing.expect_value(t, dc_text(e), want)
	testing.expect_value(t, dc_core_text(e), want)
	if b := editor_of(dc_hook_tab); b != nil && b != e do testing.expect_value(t, dc_text(b), want)
	testing.expect(t, !w.need_resnap && !w.inflight && !w.resnapping && w.pre < 0)
	dc_check(t)
}

// A tab's file moved twice (A to B, then B to C) and the second move read while the first one's
// flush waits: the tab stays C's view, never set back to B.
@(test)
doc_client_nested_move_during_view_gone :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := dc_setup()
	defer dc_done()
	defer client_call_hook = nil
	pa, pb := dc_file(dir, "na.txt", "text\n"), dc_file(dir, "nb.txt", "")
	pc := strings.concatenate({dir, "/nc.txt"}, context.temp_allocator)
	os.remove(pb)
	e := dc_open(t, pa)
	if e == nil do return
	ed_insert(e, "typed ")
	testing.expect(t, os.rename(pa, pb) == nil)
	testing.expect(t, os.rename(pb, pc) == nil)
	dc_hook_tab = e.tab_id
	dc_drop_path = pc
	client_call_hook = proc(cmd: core.Command, kind: core.Caller_Kind) -> (core.Result, bool) {
		if _, is := cmd.(core.Doc_Edit); !is do return {}, false
		client_call_hook = nil
		r := core.run_command(cmd, {kind = kind})
		tab_view_moved(dc_hook_tab, dc_drop_path) // the second move, read during the wait
		return r, true
	}
	tab_view_moved(e.tab_id, pb)
	client_call_hook = nil
	if !testing.expect(t, editor_of(dc_hook_tab) == e) do return
	testing.expect_value(t, e.path, pc)
	testing.expect(t, e.doc != 0 && doc_win_of(e) != nil, "still a view of C's document")
	if !dc_check(t) do return
	doc_win_flush_all()
	testing.expect_value(t, dc_text(e), "typed text\n")
	testing.expect_value(t, dc_core_text(e), "typed text\n")
	dc_check(t)
}

@(private = "file")
dc_drop_path: string

// A tab opened while the core's link is lost (its doc_open refused): attached when the core comes
// back, never left on its own.
@(test)
doc_client_attach_during_outage_attaches_on_reconnect :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := dc_setup()
	defer dc_done()
	defer client_call_hook = nil
	path := dc_file(dir, "o.txt", "file\n")
	client_call_hook = proc(cmd: core.Command, kind: core.Caller_Kind) -> (core.Result, bool) {
		if _, is := cmd.(core.Doc_Open); !is do return {}, false
		client_call_hook = nil
		return core.fail(LOST_NOTE), true
	}
	e := editor_new(core.new_id(), path)
	client_call_hook = nil
	if !testing.expect(t, e != nil) do return
	testing.expect_value(t, e.doc, core.Doc_Id(0))
	ed_insert(e, "typed ")
	doc_win_relink_all() // the link back
	doc_win_flush_all()
	testing.expect(t, e.doc != 0, "attached on reconnect")
	testing.expect_value(t, dc_text(e), "typed file\n")
	testing.expect_value(t, dc_core_text(e), "typed file\n")
	dc_check(t)
}
