package main

// The window's editor tabs as views of the core's documents (src/core/doc_service.odin,
// docs/programmable-ide/W01-ARCHITECTURE.md §6; the wire: src/core/doc_wire.odin). Each file
// the window shows is one Doc_Win, shared by every editor tab of that file: the text of all of
// them is always the same. Typing changes the tab's own buffer at once (no wait on the core), and
// the same edit goes to the document's other tabs; what the core has not got yet is one range of
// the text at the confirmed revision (pre, suf: the bytes before and after it are the same), sent
// as one doc_edit at the frame's end (doc_win_flush_all: client_after_tick, client_before_event)
// on the last revision the window has. Another client's batch comes as doc.patch: it is moved
// over that unsent range (and a batch in flight, over core.sock) with the core's own rule (the
// lower link_serial's insert first at one place, doc_ops_transform) and goes into every tab, the
// carets moving with the text. A revision gap, a patch that does not fit or a refused base
// (stale_base) open the document again (doc_open) at the next flush, the unsent edits put back on
// its text; the patch reader itself never sends a command (it may run inside the core's).
//
// Saving, reloading and Keep mine are the core's (doc_save, doc_reload, doc_keep); the editor's
// undo stays the tab's own (its steps go to the core as edits). Closing a tab drops its view
// (doc_close; the last one with discard: the user confirmed losing what is unsaved). A window
// that goes (closes, crashes, detaches) leaves its views in the core: the document stays with
// its unsaved text and recovery journal, and the tab that opens it again (or the window that
// comes back: doc_win_relink_all) gets that text.

import "base:runtime"
import "core:strconv"
import "core:strings"
import "core"

Doc_Win :: struct {
	id:          core.Doc_Id,
	serial:      u64, // the window's link_serial (doc_open's): the order of its inserts against another's
	rev:         u64, // the last revision the window has (snapshot, patch or its own ack)
	saved_rev:   u64,
	core_dirty:  bool, // the core's dirty, as last heard
	conf:        Text_Buffer, // the text at rev
	views:       [dynamic]u64, // editor tabs (views[0]'s history says dirty: editor_dirty)
	pre, suf:    int, // the unsent range (pre -1: none): [pre, base_len - suf) of the base is the views' [pre, len - suf)
	base_len:    int, // the length of that base: conf, and the batch in flight on it
	inflight:    bool, // a doc_edit is out (over core.sock patches may come before its reply)
	sent:        [dynamic]core.Doc_Op, // that batch, on conf (owned ins)
	need_resnap: bool, // lost the thread: doc_open again before anything is sent
	applying:    bool, // putting another's batch into the views: not the window's typing
	refused:     string, // the core refused the last batch (nothing goes until the next edit)
	counts:      struct {
		sent, acks, patches, resnaps: int,
	},
}

doc_wins: map[core.Doc_Id]^Doc_Win

doc_win_of :: proc(e: ^Editor) -> ^Doc_Win {
	if e == nil || e.doc == 0 do return nil
	return doc_wins[e.doc] or_else nil
}

// The document's first view (whose history says dirty for all of them), when e is one of several.
doc_win_primary :: proc(e: ^Editor) -> ^Editor {
	w := doc_win_of(e)
	if w == nil || len(w.views) < 2 do return nil
	return editor_of(w.views[0])
}

@(private = "file")
view0 :: proc(w: ^Doc_Win) -> ^Editor {return len(w.views) > 0 ? editor_of(w.views[0]) : nil}

@(private = "file")
top_id :: proc(e: ^Editor) -> u64 {return len(e.undo) > 0 ? e.undo[len(e.undo) - 1].id : 0}

// ---- views ----

// Makes the editor (its file just read) a view of the file's core document. The text becomes the
// document's: an unsaved one's (a window that went, a tab closed and opened again) or, for a
// second view, the first's. keep_local: the editor's text stays and goes to the document (its file
// moved under it). False: not a document (the core refused it: the editor works on its own).
doc_win_attach :: proc(e: ^Editor, keep_local := false) -> bool {
	if e.view != .File || e.refused != "" || e.image_tab || e.doc != 0 || e.tab_id == 0 do return false
	context.allocator = runtime.heap_allocator()
	doc_win_flush_all() // another view's typing reaches the core first: the snapshot holds it
	r := client_call(core.Doc_Open{path = e.path, tab_id = e.tab_id, attach = true, interactive = true})
	if !r.ok do return false
	d, ok := core.doc_open_reply_parse(r.data)
	if !ok do return false
	id := core.Doc_Id(d.doc_id)
	w := doc_wins[id] or_else nil
	if w == nil {
		w = new(Doc_Win)
		w.id, w.serial, w.rev, w.saved_rev, w.core_dirty = id, d.link_serial, d.rev, d.saved_rev, d.dirty
		tb_init(&w.conf, transmute([]u8)strings.clone(d.text))
		w.base_len = len(d.text)
		w.pre = -1
		if doc_wins == nil do doc_wins = make(map[core.Doc_Id]^Doc_Win)
		doc_wins[id] = w
	} else if w.rev != d.rev do w.need_resnap = true
	first := view0(w)
	append(&w.views, e.tab_id)
	e.doc = id
	local := tb_text(&e.buf, context.temp_allocator)
	if keep_local {
		// the document takes the editor's text, as unsent typing
		if u := doc_win_diff(d.text, local); len(u) > 0 && first == nil {
			w.pre, w.suf = u[0].at, len(d.text) - u[0].at - u[0].del
		}
		return true
	}
	want := first != nil ? tb_text(&first.buf, context.temp_allocator) : d.text
	if ops := doc_win_diff(local, want); len(ops) > 0 {
		w.applying = true
		ed_apply_remote(e, ops)
		w.applying = false
	}
	// dirty as the document is: an unsaved one's text stays unsaved here (until saved)
	if first != nil ? editor_dirty(first) : d.dirty do e.saved_group = max(u64)
	else do e.saved_group = top_id(e)
	return true
}

// The editor goes. close: its tab closed: its typing goes first, then its view (doc_close; the
// last one with discard, when asked: the user confirmed the tab's close). Without close (the
// window frees it, or a test resets) the core keeps the view: the document stays as it is.
doc_win_view_gone :: proc(e: ^Editor, close: bool, discard := false) {
	w := doc_win_of(e)
	if w == nil {
		e.doc = 0
		return
	}
	context.allocator = runtime.heap_allocator()
	if close do doc_win_flush(w)
	for id, i in w.views do if id == e.tab_id {ordered_remove(&w.views, i); break}
	e.doc = 0
	last := len(w.views) == 0
	if close do client_call(core.Doc_Close{doc_id = u64(w.id), tab_id = e.tab_id, discard = discard && last})
	if !last do return
	delete_key(&doc_wins, w.id)
	doc_win_free(w)
}

@(private = "file")
doc_win_free :: proc(w: ^Doc_Win) {
	tb_destroy(&w.conf)
	for o in w.sent do delete(o.ins)
	delete(w.sent)
	delete(w.views)
	delete(w.refused)
	free(w)
}

// The window came back to its core (or to another one): every document is opened again before
// anything more is sent (what it missed meanwhile).
doc_win_relink_all :: proc() {
	for _, w in doc_wins do w.need_resnap = true
}

// ---- the window's typing ----

// An edit of e's text (apply_raw: [lo, hi) of the text before it is now text): unsent, and the
// same edit in the document's other views.
doc_win_local_edit :: proc(e: ^Editor, lo, hi: int, text: string) {
	w := doc_win_of(e)
	if w == nil || w.applying do return
	context.allocator = runtime.heap_allocator()
	n := tb_len(&e.buf)
	before := n - len(text) + (hi - lo)
	if w.pre < 0 {
		w.pre, w.suf = lo, before - hi
	} else {
		w.pre = min(w.pre, lo)
		w.suf = min(w.suf, before - hi)
	}
	// whole characters and line ends in both texts (never half a "\r\n" for the core)
	if !w.inflight {
		for w.pre > 0 && (!core.tb_boundary(&w.conf, w.pre) || !core.tb_boundary(&e.buf, w.pre)) do w.pre -= 1
		for w.suf > 0 && (!core.tb_boundary(&w.conf, w.base_len - w.suf) || !core.tb_boundary(&e.buf, n - w.suf)) do w.suf -= 1
	}
	if w.refused != "" {
		delete(w.refused)
		w.refused = ""
	}
	if len(w.views) < 2 do return
	op := [1]core.Doc_Op{{at = lo, del = hi - lo, ins = text}}
	w.applying = true
	defer w.applying = false
	for id in w.views do if id != e.tab_id {
		if v := editor_of(id); v != nil do ed_apply_remote(v, op[:])
	}
}

// Every document's unsent typing to the core (the frame's end, before an event, before a save).
doc_win_flush_all :: proc() {
	ids := make([dynamic]core.Doc_Id, 0, len(doc_wins), context.temp_allocator)
	for id in doc_wins do append(&ids, id)
	for id in ids do if w := doc_wins[id] or_else nil; w != nil do doc_win_flush(w)
}

// The unsent range as one doc_edit on rev (a re-snap first when the window lost the thread).
doc_win_flush :: proc(w: ^Doc_Win) {
	context.allocator = runtime.heap_allocator()
	if w.need_resnap && !doc_win_resnap(w) do return
	if w.inflight || w.pre < 0 || w.refused != "" do return
	v := view0(w)
	if v == nil do return
	n := tb_len(&v.buf)
	op := core.Doc_Op{at = w.pre, del = w.base_len - w.pre - w.suf, ins = tb_copy(&v.buf, w.pre, n - w.suf - w.pre, context.temp_allocator)}
	w.pre = -1
	if op.del == 0 && op.ins == "" do return
	append(&w.sent, core.Doc_Op{at = op.at, del = op.del, ins = strings.clone(op.ins)})
	w.inflight = true
	w.counts.sent += 1
	id := w.id
	r := client_call(core.Doc_Edit{doc_id = u64(w.id), base_rev = w.rev, ops = {core.doc_op_json(op)}})
	if doc_wins[id] != w do return // gone meanwhile (never in process)
	w.inflight = false
	defer {
		for o in w.sent do delete(o.ins)
		clear(&w.sent)
		w.base_len = tb_len(&w.conf)
	}
	if r.ok {
		// the batch as it is now (moved over the patches that came before its reply)
		core.doc_ops_apply(&w.conf, w.sent[:])
		rev, _ := strconv.parse_u64(core.json_path(r.data, "rev"))
		if rev == w.rev + 1 {
			w.rev = rev
			w.counts.acks += 1
		} else do w.need_resnap = true // others' batches came between, not here: open again
		w.core_dirty = true
		return
	}
	// not taken: its range is unsent again
	if len(w.sent) > 0 {
		last := w.sent[len(w.sent) - 1]
		w.pre, w.suf = w.sent[0].at, tb_len(&w.conf) - last.at - last.del
	}
	if r.error == core.DOC_STALE_BASE {
		w.need_resnap = true
		return
	}
	w.refused = strings.clone(r.error != "" ? r.error : "the edit was not taken")
	for tid in w.views do if e := editor_of(tid); e != nil {
		delete(e.notice)
		e.notice = strings.clone(w.refused)
	}
	app.redraw = true
}

// Opens the document again (the same file and tab) and puts the unsent edits back on its text:
// moved over what the others did since (one range each), or, a document of another core (the
// window reconnected to a new one), the views' text whole.
@(private = "file")
doc_win_resnap :: proc(w: ^Doc_Win) -> bool {
	v := view0(w)
	if v == nil do return false
	r := client_call(core.Doc_Open{path = v.path, tab_id = v.tab_id, attach = true, interactive = true})
	if !r.ok do return false
	d, ok := core.doc_open_reply_parse(r.data)
	if !ok do return false
	local := tb_text(&v.buf, context.temp_allocator)
	mine: []core.Doc_Op
	if id := core.Doc_Id(d.doc_id); id != w.id {
		if other := doc_wins[id] or_else nil; other != nil && other != w do return false // never two of one document
		delete_key(&doc_wins, w.id)
		w.id = id
		doc_wins[id] = w
		for tid in w.views do if e := editor_of(tid); e != nil {
			e.doc = id
			if tid != v.tab_id do client_call(core.Doc_Open{path = e.path, tab_id = tid, attach = true})
		}
		mine = doc_win_diff(d.text, local)
	} else {
		conf := tb_text(&w.conf, context.temp_allocator)
		mine = core.doc_ops_transform(doc_win_diff(conf, local), doc_win_diff(conf, d.text), true)
	}
	if core.doc_ops_shape(mine, len(d.text)) != "" do mine = nil // never: both ranges are on the text
	b := strings.builder_make(context.temp_allocator)
	at := 0
	for o in mine {
		strings.write_string(&b, d.text[at:o.at])
		strings.write_string(&b, o.ins)
		at = o.at + o.del
	}
	strings.write_string(&b, d.text[at:])
	next := strings.to_string(b)
	if ops := doc_win_diff(local, next); len(ops) > 0 {
		w.applying = true
		for tid in w.views do if e := editor_of(tid); e != nil do ed_apply_remote(e, ops)
		w.applying = false
	}
	tb_destroy(&w.conf)
	tb_init(&w.conf, transmute([]u8)strings.clone(d.text))
	w.rev, w.saved_rev, w.core_dirty, w.serial = d.rev, d.saved_rev, d.dirty, d.link_serial
	w.base_len = len(d.text)
	w.pre = -1
	if u := doc_win_diff(d.text, next); len(u) > 0 do w.pre, w.suf = u[0].at, len(d.text) - u[0].at - u[0].del
	w.need_resnap = false
	w.counts.resnaps += 1
	return true
}

// ---- the others' batches ----

// A doc.patch from the core: into every view of the document, moved over what the window has not
// sent (and its batch in flight). Never sends anything (it may run inside a core command): what
// does not fit waits for a re-snap at the next flush.
doc_win_on_patch :: proc(text: string) {
	m, ok := core.doc_patch_parse(text)
	if !ok do return
	w := doc_wins[core.Doc_Id(m.doc_id)] or_else nil
	if w == nil || w.need_resnap || m.rev <= w.rev do return
	context.allocator = runtime.heap_allocator()
	if m.rev != w.rev + 1 || m.resnap || core.doc_ops_validate(&w.conf, m.ops) != "" {
		w.need_resnap = true
		return
	}
	w.counts.patches += 1
	// the core's order: of two batches the later goes after at one place when its serial is not
	// lower (doc_rebase); ours are later than this one, so this one goes after only when higher
	p_after := !(w.serial >= m.origin_serial)
	p1 := m.ops
	if w.inflight {
		p1 = core.doc_ops_transform(m.ops, w.sent[:], p_after)
		s2 := core.doc_ops_transform(w.sent[:], m.ops, !p_after)
		next := make([dynamic]core.Doc_Op, 0, len(s2))
		for o in s2 do append(&next, core.Doc_Op{at = o.at, del = o.del, ins = strings.clone(o.ins)})
		for o in w.sent do delete(o.ins)
		delete(w.sent)
		w.sent = next
	}
	core.doc_ops_apply(&w.conf, m.ops)
	w.rev, w.saved_rev, w.core_dirty = m.rev, m.saved_rev, m.dirty
	p2 := p1
	v := view0(w)
	if w.pre >= 0 && v != nil {
		n := tb_len(&v.buf)
		u := [1]core.Doc_Op{{at = w.pre, del = w.base_len - w.pre - w.suf, ins = tb_copy(&v.buf, w.pre, n - w.suf - w.pre, context.temp_allocator)}}
		p2 = core.doc_ops_transform(p1, u[:], p_after)
		u2 := core.doc_ops_transform(u[:], p1, !p_after)
		w.base_len += core.doc_ops_delta(p1)
		if len(u2) == 0 do w.pre = -1
		else do w.pre, w.suf = u2[0].at, w.base_len - u2[len(u2) - 1].at - u2[len(u2) - 1].del
	} else do w.base_len += core.doc_ops_delta(p1)
	w.applying = true
	for tid in w.views do if e := editor_of(tid); e != nil do ed_apply_remote(e, p2)
	w.applying = false
	app.redraw = true
}

// ---- save, reload, keep, compare, undo ----

// Saves e's document (every view of it is saved then). Refused as the core refuses; a file
// changed on disk is written over only when the window saw that version (its views' disk hash:
// the user kept theirs over it), and a file gone is made again (as the editor's save did).
doc_win_save :: proc(e: ^Editor) -> string {
	w := doc_win_of(e)
	if w == nil do return "not a document"
	context.allocator = runtime.heap_allocator()
	doc_win_flush(w)
	if w.need_resnap || w.inflight || w.pre >= 0 do return w.refused != "" ? w.refused : "not saved: the edits have not reached the core"
	r := client_call(core.Doc_Save{doc_id = u64(w.id), rev = w.rev})
	if !r.ok {
		over := ""
		if r.error == core.DOC_MISSING do over = "missing"
		else if strings.has_prefix(r.error, "conflict:") {
			data, _, refused := disk_read(e.path, context.temp_allocator)
			if refused == "" && text_hash(data) == e.disk_hash do over = core.doc_hash_hex(core.doc_hash_bytes(data))
		}
		if over == "" do return r.error
		r = client_call(core.Doc_Save{doc_id = u64(w.id), rev = w.rev, overwrite_disk = over})
		if !r.ok do return r.error
	}
	w.saved_rev, w.core_dirty = w.rev, false
	doc_win_mark_clean(w)
	return ""
}

// The file's text replaces the document's (the user chose it: no second ask), then every view
// is clean.
doc_win_reload :: proc(e: ^Editor) -> string {
	w := doc_win_of(e)
	if w == nil do return "not a document"
	context.allocator = runtime.heap_allocator()
	doc_win_flush(w)
	r := client_call(core.Doc_Reload{doc_id = u64(w.id)}, .Internal)
	if !r.ok do return r.error
	doc_win_caught_up(w, r.data)
	if w.need_resnap do return "the reload did not come back"
	doc_win_mark_clean(w)
	return ""
}

// Keep mine: the core's conflict goes too (it may not have seen the change yet: then the save
// writes over the version the window saw).
doc_win_keep :: proc(e: ^Editor) {
	w := doc_win_of(e)
	if w == nil do return
	client_call(core.Doc_Keep{doc_id = u64(w.id)})
	for tid in w.views do if v := editor_of(tid); v != nil && v != e {
		editor_drop_disk_text(v)
		v.saved_group = max(u64)
	}
}

// The core's undo (redo) of the window's own last group: its batch comes back as a patch.
doc_win_core_undo :: proc(e: ^Editor, redo := false) -> string {
	w := doc_win_of(e)
	if w == nil do return "not a document"
	context.allocator = runtime.heap_allocator()
	doc_win_flush(w)
	r := redo ? client_call(core.Doc_Redo{doc_id = u64(w.id)}) : client_call(core.Doc_Undo{doc_id = u64(w.id)})
	if !r.ok do return r.error
	doc_win_caught_up(w, r.data)
	return ""
}

// After a command of the window's that made a revision (its data's rev): the patch came over the
// link; without one (no link: the window's unit tests) or past a gap, open again now.
@(private = "file")
doc_win_caught_up :: proc(w: ^Doc_Win, data: string) {
	rev, _ := strconv.parse_u64(core.json_path(data, "rev"))
	if rev > w.rev do w.need_resnap = true
	if w.need_resnap do doc_win_resnap(w)
}

// Every view's text is the file's now (saved, reloaded, or the core followed the file first): clean.
doc_win_mark_clean :: proc(w: ^Doc_Win) {
	v := view0(w)
	if v == nil || w.pre >= 0 || w.inflight do return
	h := buffer_hash(&v.buf)
	for tid in w.views do if e := editor_of(tid); e != nil {
		e.disk, _ = disk_stamp(e.path)
		e.disk_hash = h
		e.saved_group = top_id(e)
		e.break_group = true
		e.missing = false
		editor_drop_disk_text(e)
		e.git.stale = true
	}
	app.redraw = true
}

// ---- helpers ----

// One op turning a into b (their common ends kept, never inside a UTF-8 character or a "\r\n" of
// either; temp), or none when they are the same.
doc_win_diff :: proc(a, b: string) -> []core.Doc_Op {
	if a == b do return nil
	edge :: proc(s: string, i: int) -> bool {return i == 0 || i == len(s) || (s[i] & 0xC0 != 0x80 && !(s[i] == '\n' && s[i - 1] == '\r'))}
	p := 0
	for p < len(a) && p < len(b) && a[p] == b[p] do p += 1
	for p > 0 && (!edge(a, p) || !edge(b, p)) do p -= 1
	q := 0
	for q < len(a) - p && q < len(b) - p && a[len(a) - 1 - q] == b[len(b) - 1 - q] do q += 1
	for q > 0 && (!edge(a, len(a) - q) || !edge(b, len(b) - q)) do q -= 1
	out := make([]core.Doc_Op, 1, context.temp_allocator)
	out[0] = {at = p, del = len(a) - q - p, ins = b[p:len(b) - q]}
	return out
}

// The window's documents' invariants ("" = whole; tests, after each step): every view is the
// document's and holds the same text; the unsent range is inside both texts with the same bytes
// around it; with nothing unsent or in flight the views hold the confirmed text.
doc_win_check :: proc() -> string {
	for id, w in doc_wins {
		if w.id != id do return "a document under another id"
		v := view0(w)
		if v == nil do return "a document with no view"
		text := tb_text(&v.buf, context.temp_allocator)
		for tid in w.views {
			e := editor_of(tid)
			if e == nil || e.doc != id do return "a view that is not the document's"
			if !tb_equal(&e.buf, text) do return "two views of one document differ"
		}
		if !w.inflight && w.base_len != tb_len(&w.conf) do return "the base is not the confirmed text"
		conf := tb_text(&w.conf, context.temp_allocator)
		if w.pre < 0 {
			if !w.inflight && !w.need_resnap && conf != text do return "nothing unsent, but the views are not the confirmed text"
			continue
		}
		if w.pre + w.suf > w.base_len || w.pre + w.suf > len(text) do return "the unsent range is outside the text"
		if !w.inflight && (text[:w.pre] != conf[:w.pre] || text[len(text) - w.suf:] != conf[len(conf) - w.suf:]) do return "the text around the unsent range is not the confirmed text's"
	}
	return ""
}
