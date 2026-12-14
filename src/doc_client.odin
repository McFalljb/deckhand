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
import "core:time"
import "core"

// A doc_edit's text at most (DOC_BATCH_BYTES_MAX is the core's limit): a larger unsent range goes
// in parts, one batch after another, each part whole characters and never half a "\r\n".
DOC_PART_MAX :: 512 << 10

// A document command's reply that never came (CLIENT_WAIT, the link lost) is not known to have
// done anything: an edit is checked at the re-snap (doc_open's mine_rev), a save is not a save, an
// attach is tried again. A re-snap or attach that fails waits before the next try (doubling).
DOC_RETRY_FIRST :: 100 * time.Millisecond
DOC_RETRY_MAX :: 5 * time.Second

Doc_Win :: struct {
	id:          core.Doc_Id,
	gen:         u64, // this Doc_Win's own number (never reused): found again after a call (doc_win_by_gen)
	epoch:       u64, // the core whose revision conf is (client.core_epoch: a restarted core's ids are its own)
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
	unsure:      [dynamic]core.Doc_Op, // a batch on conf whose reply never came: the re-snap asks whether the core took it (owned ins)
	need_resnap: bool, // lost the thread: doc_open again before anything is sent
	resnapping:  bool, // a re-snap's doc_open is out: a nested one waits (need_resnap stays) until it is back
	resnap_fails: int, // re-snaps that failed in a row (the next waits: resnap_at)
	resnap_at:   time.Tick,
	resnap_why:  string, // why the last one failed (a save says it)
	applying:    bool, // putting another's batch into the views: not the window's typing
	refused:     string, // the core refused the last batch (nothing goes until the next edit)
	counts:      struct {
		sent, acks, patches, resnaps: int,
	},
}

doc_wins: map[core.Doc_Id]^Doc_Win

@(private = "file")
doc_win_gens: u64
@(private = "file")
doc_win_parked: u64 // ids for documents of a core that went (high bit set: never one of a core's)

// Tabs whose doc_open's reply never came, attached again at a flush (their value: keep_local).
@(private = "file")
doc_attach_retry: map[u64]bool
@(private = "file")
doc_attach_fails: int
@(private = "file")
doc_attach_at: time.Tick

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

// After a call to the core: its wait may run the window's frames (a view_drop, a view_moved), which
// can free or re-key the document, so it is found again by its gen (nil: gone).
@(private = "file")
doc_win_by_gen :: proc(gen: u64) -> ^Doc_Win {
	for _, w in doc_wins do if w.gen == gen do return w
	return nil
}

// ...and the editor of tab, still one of w's views (nil: gone, or moved to another document).
@(private = "file")
view_again :: proc(w: ^Doc_Win, tab: u64) -> ^Editor {
	if w == nil do return nil
	for t in w.views do if t == tab {
		e := editor_of(tab)
		return e != nil && e.doc == w.id ? e : nil
	}
	return nil
}

@(private = "file")
retry_wait :: proc(fails: int) -> time.Duration {return min(DOC_RETRY_FIRST << uint(min(fails - 1, 16)), DOC_RETRY_MAX)}

// ---- views ----

// Makes the editor (its file just read) a view of the file's core document. The text becomes the
// document's: an unsaved one's (a window that went, a tab closed and opened again) or, for a
// second view, the first's. keep_local: the editor's text stays and goes to the document (its file
// moved under it), and to its other views. False: not a document (the core refused it: the editor
// works on its own; its reply never came: tried again at a flush; or the editor went meanwhile).
doc_win_attach :: proc(e: ^Editor, keep_local := false) -> bool {
	if e.view != .File || e.refused != "" || e.image_tab || e.doc != 0 || e.tab_id == 0 do return false
	context.allocator = runtime.heap_allocator()
	tab := e.tab_id
	delete_key(&doc_attach_retry, tab)
	doc_win_flush_all() // another view's typing reaches the core first: the snapshot holds it
	if editor_of(tab) != e || e.doc != 0 do return false // the tab went (or was attached) meanwhile
	r := client_call(core.Doc_Open{path = e.path, tab_id = tab, attach = true, interactive = true})
	if editor_of(tab) != e || e.doc != 0 {
		// the tab went meanwhile: the core's view of it goes too (nothing here is used after)
		if d, ok := core.doc_open_reply_parse(r.data); r.ok && !r.pending && ok do client_call(core.Doc_Close{doc_id = d.doc_id, tab_id = tab})
		return false
	}
	if r.pending || (!r.ok && (r.error == LOST_NOTE || client.lost)) {
		// the core may have attached it, or its link is lost: never left on its own, attached again
		// shortly (or when the link is back: doc_win_relink_all)
		if doc_attach_retry == nil do doc_attach_retry = make(map[u64]bool)
		doc_attach_retry[tab] = keep_local
		doc_attach_fails += 1
		doc_attach_at = time.tick_add(time.tick_now(), retry_wait(doc_attach_fails))
		return false
	}
	if !r.ok do return false
	d, ok := core.doc_open_reply_parse(r.data)
	if !ok do return false
	id := core.Doc_Id(d.doc_id)
	w := doc_wins[id] or_else nil
	if w == nil {
		w = new(Doc_Win)
		doc_win_gens += 1
		w.gen, w.epoch = doc_win_gens, client.core_epoch
		w.id, w.serial, w.rev, w.saved_rev, w.core_dirty = id, d.link_serial, d.rev, d.saved_rev, d.dirty
		tb_init(&w.conf, transmute([]u8)strings.clone(d.text))
		w.base_len = len(d.text)
		w.pre = -1
		if doc_wins == nil do doc_wins = make(map[core.Doc_Id]^Doc_Win)
		doc_wins[id] = w
	} else if w.rev != d.rev do w.need_resnap = true
	first := view0(w)
	append(&w.views, tab)
	e.doc = id
	local := tb_text(&e.buf, context.temp_allocator)
	want := first != nil ? tb_text(&first.buf, context.temp_allocator) : d.text
	if keep_local {
		// the document takes the editor's text, as unsent typing; its other views show it at once
		if ops := doc_win_diff(want, local); len(ops) > 0 {
			w.applying = true
			for tid in w.views do if tid != tab {
				if v := editor_of(tid); v != nil do ed_apply_remote(v, ops)
			}
			w.applying = false
			doc_win_unsent(w, e, ops[0].at, ops[0].at + ops[0].del, len(want))
		}
		return true
	}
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

// The tabs whose doc_open's reply never came: attached again (their typing meanwhile kept).
@(private = "file")
doc_win_attach_retry :: proc() {
	if len(doc_attach_retry) == 0 || client.lost || time.tick_diff(time.tick_now(), doc_attach_at) > 0 do return
	tabs := make([dynamic]u64, 0, len(doc_attach_retry), context.temp_allocator)
	for tab in doc_attach_retry do append(&tabs, tab)
	for tab in tabs {
		keep, still := doc_attach_retry[tab]
		if !still do continue
		delete_key(&doc_attach_retry, tab)
		e := editor_of(tab)
		if e == nil || e.doc != 0 do continue
		if doc_win_attach(e, keep || editor_dirty(e)) do doc_attach_fails = 0
	}
}

// The editor goes. close: its tab closed: its typing goes first, then its view (doc_close; the
// last one with discard, when asked: the user confirmed the tab's close). Without close (the
// window frees it, or a test resets) the core keeps the view: the document stays as it is. The
// flush's wait may run a view_drop of this same tab: then that one did it all.
doc_win_view_gone :: proc(e: ^Editor, close: bool, discard := false) {
	tab := e.tab_id
	delete_key(&doc_attach_retry, tab)
	w := doc_win_of(e)
	if w == nil {
		e.doc = 0
		return
	}
	context.allocator = runtime.heap_allocator()
	if close {
		gen, old := w.gen, e.doc
		doc_win_flush(w)
		if editor_of(tab) != e do return // freed meanwhile
		w = doc_win_by_gen(gen)
		if w == nil || view_again(w, tab) != e {
			if e.doc == old do e.doc = 0 // (a nested handler may have attached it to another document)
			return
		}
	}
	for id, i in w.views do if id == tab {ordered_remove(&w.views, i); break}
	e.doc = 0
	last := len(w.views) == 0
	id := w.id
	if last {
		delete_key(&doc_wins, w.id)
		doc_win_free(w)
	}
	if close do client_call(core.Doc_Close{doc_id = u64(id), tab_id = tab, discard = discard && last})
}

@(private = "file")
doc_win_free :: proc(w: ^Doc_Win) {
	tb_destroy(&w.conf)
	ops_clear(&w.sent)
	delete(w.sent)
	ops_clear(&w.unsure)
	delete(w.unsure)
	delete(w.views)
	delete(w.refused)
	delete(w.resnap_why)
	free(w)
}

@(private = "file")
ops_clear :: proc(ops: ^[dynamic]core.Doc_Op) {
	for o in ops do delete(o.ins)
	clear(ops)
}

// The window came back to its core (or to another one): every document is opened again before
// anything more is sent (what it missed meanwhile). Another core (a restart: client.core_epoch)
// gives out its own ids, maybe the old ones again: each document waits under an id no core gives
// until its re-snap, so none is taken for another's.
doc_win_relink_all :: proc() {
	context.allocator = runtime.heap_allocator()
	ws := make([dynamic]^Doc_Win, 0, len(doc_wins), context.temp_allocator)
	for _, w in doc_wins do append(&ws, w)
	doc_attach_fails, doc_attach_at = 0, time.tick_now() // the tabs whose attach waits: at the next flush
	for w in ws {
		w.need_resnap = true
		w.resnap_fails = 0
		if w.epoch == client.core_epoch do continue
		delete_key(&doc_wins, w.id)
		doc_win_parked += 1
		w.id = core.Doc_Id(1 << 63 | doc_win_parked)
		doc_wins[w.id] = w
		for tid in w.views do if e := editor_of(tid); e != nil do e.doc = w.id
	}
}

// ---- the window's typing ----

// An edit of e's text (apply_raw: [lo, hi) of the text before it is now text): unsent, and the
// same edit in the document's other views.
doc_win_local_edit :: proc(e: ^Editor, lo, hi: int, text: string) {
	w := doc_win_of(e)
	if w == nil || w.applying do return
	context.allocator = runtime.heap_allocator()
	if w.refused != "" {
		delete(w.refused)
		w.refused = ""
	}
	if len(w.views) >= 2 {
		op := [1]core.Doc_Op{{at = lo, del = hi - lo, ins = text}}
		w.applying = true
		for id in w.views do if id != e.tab_id {
			if v := editor_of(id); v != nil do ed_apply_remote(v, op[:])
		}
		w.applying = false
	}
	doc_win_unsent(w, e, lo, hi, tb_len(&e.buf) - len(text) + (hi - lo))
}

// [lo, hi) of the views' text (n bytes before the edit; v: a view with the text after it) is
// unsent too: one range with what was, on whole characters and line ends in both texts (never half
// a "\r\n" for the core; with a batch in flight, at its reply: doc_win_snap).
@(private = "file")
doc_win_unsent :: proc(w: ^Doc_Win, v: ^Editor, lo, hi, n: int) {
	if w.pre < 0 do w.pre, w.suf = lo, n - hi
	else do w.pre, w.suf = min(w.pre, lo), min(w.suf, n - hi)
	doc_win_snap(w, v)
}

@(private = "file")
doc_win_snap :: proc(w: ^Doc_Win, v: ^Editor) {
	if w.pre < 0 || w.inflight || v == nil do return
	n := tb_len(&v.buf)
	for w.pre > 0 && (!core.tb_boundary(&w.conf, w.pre) || !core.tb_boundary(&v.buf, w.pre)) do w.pre -= 1
	for w.suf > 0 && (!core.tb_boundary(&w.conf, w.base_len - w.suf) || !core.tb_boundary(&v.buf, n - w.suf)) do w.suf -= 1
}

// Every document's unsent typing to the core (the frame's end, before an event, before a save),
// and the tabs whose attach's reply never came attached again.
doc_win_flush_all :: proc() {
	doc_win_attach_retry()
	gens := make([dynamic]u64, 0, len(doc_wins), context.temp_allocator)
	for _, w in doc_wins do append(&gens, w.gen)
	for gen in gens do if w := doc_win_by_gen(gen); w != nil do doc_win_flush(w)
}

// The unsent range as doc_edits on rev (in parts when large; a re-snap first when the window lost
// the thread). force: a re-snap that failed is tried now (a save), not after its wait.
doc_win_flush :: proc(w: ^Doc_Win, force := false) {
	context.allocator = runtime.heap_allocator()
	gen := w.gen
	for {
		x := doc_win_by_gen(gen)
		if x == nil do return
		if x.need_resnap && !doc_win_resnap(x, force) do return
		x = doc_win_by_gen(gen)
		if x == nil || !doc_win_send(x) do return
	}
}

// One batch of the unsent range (at most DOC_PART_MAX of its text). True: taken, and more to send.
@(private = "file")
doc_win_send :: proc(w: ^Doc_Win) -> bool {
	w := w
	if w.need_resnap || w.resnapping || w.inflight || w.pre < 0 || w.refused != "" do return false
	v := view0(w)
	if v == nil do return false
	n := tb_len(&v.buf)
	at, del, ins := w.pre, w.base_len - w.pre - w.suf, n - w.suf - w.pre
	more := false
	if ins > DOC_PART_MAX {
		// whole characters, never inside a "\r\n", never a "\r" last before the text's "\n" (the
		// next part goes between them)
		next_nl := w.suf > 0 && tb_byte(&v.buf, n - w.suf) == '\n'
		k := DOC_PART_MAX
		for k > 0 && (!core.tb_boundary(&v.buf, at + k) || (next_nl && tb_byte(&v.buf, at + k - 1) == '\r')) do k -= 1
		if k == 0 do for k = DOC_PART_MAX; k > 0 && !core.tb_boundary(&v.buf, at + k); k -= 1 {} // a run of "\r": the core says no
		ins, more = k, true
	}
	op := core.Doc_Op{at = at, del = del, ins = tb_copy(&v.buf, at, ins, context.temp_allocator)}
	// the rest (more): inserted after this part, on the text with it
	w.pre = more ? at + ins : -1
	if op.del == 0 && op.ins == "" do return false
	append(&w.sent, core.Doc_Op{at = op.at, del = op.del, ins = strings.clone(op.ins)})
	w.base_len += len(op.ins) - op.del // the base is conf with the batch in flight
	w.inflight = true
	w.counts.sent += 1
	gen := w.gen
	r := client_call(core.Doc_Edit{doc_id = u64(w.id), base_rev = w.rev, ops = {core.doc_op_json(op)}})
	w = doc_win_by_gen(gen)
	if w == nil do return false // gone meanwhile (its tabs closed)
	w.inflight = false
	if r.ok && !r.pending {
		// the batch as it is now (moved over the patches that came before its reply)
		core.doc_ops_apply(&w.conf, w.sent[:])
		ops_clear(&w.sent)
		w.base_len = tb_len(&w.conf)
		rev, _ := strconv.parse_u64(core.json_path(r.data, "rev"))
		if rev == w.rev + 1 {
			w.rev = rev
			w.counts.acks += 1
		} else do w.need_resnap = true // others' batches came between, not here: open again
		w.core_dirty = true
		doc_win_snap(w, view0(w)) // typing while it was out
		return more
	}
	// not taken, or not known: its range is unsent again (with the typing while it was out)
	if len(w.sent) > 0 {
		first, last := w.sent[0], w.sent[len(w.sent) - 1]
		spre, ssuf := first.at, tb_len(&w.conf) - last.at - last.del
		if w.pre < 0 do w.pre, w.suf = spre, ssuf
		else do w.pre, w.suf = min(w.pre, spre), min(w.suf, ssuf)
	}
	if r.pending {
		// its reply never came: the core may have taken it; the re-snap asks (mine_rev)
		ops_clear(&w.unsure)
		for o in w.sent do append(&w.unsure, o)
		clear(&w.sent)
		w.base_len = tb_len(&w.conf)
		w.need_resnap = true
		return false
	}
	ops_clear(&w.sent)
	w.base_len = tb_len(&w.conf)
	doc_win_snap(w, view0(w))
	if r.error == core.DOC_STALE_BASE {
		w.need_resnap = true
		return false
	}
	w.refused = strings.clone(r.error != "" ? r.error : "the edit was not taken")
	for tid in w.views do if e := editor_of(tid); e != nil {
		delete(e.notice)
		e.notice = strings.clone(w.refused)
	}
	app.redraw = true
	return false
}

// Opens the document again (the same file and tab) and puts the unsent edits back on its text:
// moved over what the others did since (one range each) when it is the same core's same document
// (a batch whose reply never came counted as the core says: mine_rev), else the views' text whole
// (another core: a restart; a batch not known either way). A failure waits before the next try
// (resnap_at; force: now). Never while a batch or another re-snap of it is out (a nested frame in
// their wait): need_resnap stays, the flush after does it.
@(private = "file")
doc_win_resnap :: proc(w: ^Doc_Win, force := false) -> bool {
	w := w
	if w.inflight || w.resnapping do return false
	if !force && w.resnap_fails > 0 && time.tick_diff(time.tick_now(), w.resnap_at) > 0 do return false
	v := view0(w)
	if v == nil do return false
	gen, tab := w.gen, v.tab_id
	w.resnapping = true
	r := client_call(core.Doc_Open{path = v.path, tab_id = tab, attach = true, interactive = true})
	w = doc_win_by_gen(gen)
	if w != nil do w.resnapping = false
	v = view_again(w, tab)
	if v == nil do return false // its views changed meanwhile: the next flush
	d, ok := core.doc_open_reply_parse(r.data)
	id := core.Doc_Id(d.doc_id)
	why := ""
	if r.pending do why = "the core did not answer"
	else if !r.ok do why = r.error != "" ? r.error : "the document did not open"
	else if !ok do why = "the document did not open"
	else if other := doc_wins[id] or_else nil; other != nil && other != w {
		why = "another tab shows this file as another document: close one of them" // never two of one document
	}
	if why != "" {
		w.resnap_fails += 1
		w.resnap_at = time.tick_add(time.tick_now(), retry_wait(w.resnap_fails))
		delete(w.resnap_why)
		w.resnap_why = strings.clone(why)
		return false
	}
	local := tb_text(&v.buf, context.temp_allocator)
	mine: []core.Doc_Op
	known := w.epoch == client.core_epoch && id == w.id // conf is a revision of this very document
	if known {
		base := tb_text(&w.conf, context.temp_allocator)
		if len(w.unsure) > 0 {
			if d.mine_rev > w.rev do base = ops_on(base, w.unsure[:]) // the core took it
			else if d.history_rev > w.rev do known = false // not known: the text whole
		}
		if known do mine = core.doc_ops_transform(doc_win_diff(base, local), doc_win_diff(base, d.text), true)
	}
	moved: [dynamic]u64 // views to attach to a new document id (after: the calls may run frames)
	if id != w.id {
		delete_key(&doc_wins, w.id)
		w.id = id
		doc_wins[id] = w
		moved = make([dynamic]u64, context.temp_allocator)
		for tid in w.views do if e := editor_of(tid); e != nil {
			e.doc = id
			if tid != tab do append(&moved, tid)
		}
	}
	if !known do mine = doc_win_diff(d.text, local)
	if core.doc_ops_shape(mine, len(d.text)) != "" do mine = nil // never: both ranges are on the text
	next := ops_on(d.text, mine)
	if ops := doc_win_diff(local, next); len(ops) > 0 {
		w.applying = true
		for tid in w.views do if e := editor_of(tid); e != nil do ed_apply_remote(e, ops)
		w.applying = false
	}
	tb_destroy(&w.conf)
	tb_init(&w.conf, transmute([]u8)strings.clone(d.text))
	w.rev, w.saved_rev, w.core_dirty, w.serial = d.rev, d.saved_rev, d.dirty, d.link_serial
	w.epoch = client.core_epoch
	w.base_len = len(d.text)
	w.pre = -1
	if u := doc_win_diff(d.text, next); len(u) > 0 {
		w.pre, w.suf = u[0].at, len(d.text) - u[0].at - u[0].del
		doc_win_snap(w, v)
	}
	ops_clear(&w.unsure)
	w.need_resnap = false
	w.resnap_fails = 0
	delete(w.resnap_why)
	w.resnap_why = ""
	w.counts.resnaps += 1
	for tid in moved {
		e := editor_of(tid)
		if e == nil || e.doc != id do continue
		client_call(core.Doc_Open{path = e.path, tab_id = tid, attach = true})
	}
	return true
}

// text with ops (sorted, on it) applied (temp).
@(private = "file")
ops_on :: proc(text: string, ops: []core.Doc_Op) -> string {
	b := strings.builder_make(context.temp_allocator)
	at := 0
	for o in ops {
		strings.write_string(&b, text[at:o.at])
		strings.write_string(&b, o.ins)
		at = o.at + o.del
	}
	strings.write_string(&b, text[at:])
	return strings.to_string(b)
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
	doc_win_snap(w, view0(w)) // a "\r\n" the patch made at the range's edge: whole again
	app.redraw = true
}

// ---- save, reload, keep, compare, undo ----

DOC_TAB_GONE :: "the tab closed meanwhile"
DOC_NO_REPLY :: "the core did not answer in time: not known to be done (try again)"

// Saves e's document (every view of it is saved then). Refused as the core refuses; a file
// changed on disk is written over only when the window saw that version (its views' disk hash:
// the user kept theirs over it), and a file gone is made again (as the editor's save did). A save
// whose reply never came is not a save (the views stay dirty).
doc_win_save :: proc(e: ^Editor) -> string {
	w := doc_win_of(e)
	if w == nil do return "not a document"
	context.allocator = runtime.heap_allocator()
	tab, gen := e.tab_id, w.gen
	path, disk_hash := strings.clone(e.path, context.temp_allocator), e.disk_hash
	doc_win_flush(w, force = true)
	w = doc_win_by_gen(gen)
	if view_again(w, tab) == nil do return DOC_TAB_GONE
	if w.need_resnap || w.resnapping || w.inflight || w.pre >= 0 {
		if w.refused != "" do return w.refused
		if w.need_resnap && w.resnap_why != "" do return strings.concatenate({"not saved: ", w.resnap_why}, context.temp_allocator)
		return "not saved: the edits have not reached the core"
	}
	rev := w.rev
	r := client_call(core.Doc_Save{doc_id = u64(w.id), rev = rev})
	w = doc_win_by_gen(gen)
	if view_again(w, tab) == nil do return DOC_TAB_GONE
	if r.pending do return DOC_NO_REPLY
	if !r.ok {
		if strings.contains(r.error, "is not the document's") {
			w.need_resnap = true // a patch the window never got: open it again (the next save works)
			return r.error
		}
		over := ""
		if r.error == core.DOC_MISSING do over = "missing"
		else if strings.has_prefix(r.error, "conflict:") {
			data, _, refused := disk_read(path, context.temp_allocator)
			if refused == "" && text_hash(data) == disk_hash do over = core.doc_hash_hex(core.doc_hash_bytes(data))
		}
		if over == "" do return r.error
		r = client_call(core.Doc_Save{doc_id = u64(w.id), rev = rev, overwrite_disk = over})
		w = doc_win_by_gen(gen)
		if view_again(w, tab) == nil do return DOC_TAB_GONE
		if r.pending do return DOC_NO_REPLY
		if !r.ok do return r.error
	}
	// rev 0 saves the core's current revision: one the window never got (a lost patch) is opened again
	saved, _ := strconv.parse_u64(core.json_path(r.data, "saved_rev"))
	if saved > w.rev {
		w.need_resnap = true
		doc_win_resnap(w, force = true)
		w = doc_win_by_gen(gen)
		if view_again(w, tab) == nil do return DOC_TAB_GONE
		if w.need_resnap do return ""
	} else do saved = rev
	w.saved_rev, w.core_dirty = saved, w.rev != saved
	if w.rev == saved do doc_win_mark_clean(w) // (a patch meanwhile: what came after is unsaved)
	return ""
}

// The file's text replaces the document's (the user chose it: no second ask), then every view
// is clean.
doc_win_reload :: proc(e: ^Editor) -> string {
	w := doc_win_of(e)
	if w == nil do return "not a document"
	context.allocator = runtime.heap_allocator()
	tab, gen := e.tab_id, w.gen
	doc_win_flush(w, force = true)
	w = doc_win_by_gen(gen)
	if view_again(w, tab) == nil do return DOC_TAB_GONE
	if w.inflight || w.resnapping do return "not yet: the edits have not reached the core" // (a nested frame in their wait)
	r := client_call(core.Doc_Reload{doc_id = u64(w.id)}, .Internal)
	w = doc_win_by_gen(gen)
	if view_again(w, tab) == nil do return DOC_TAB_GONE
	if r.pending {
		w.need_resnap = true // whatever it did: the core's text at the next flush
		return DOC_NO_REPLY
	}
	if !r.ok do return r.error
	w = doc_win_caught_up(gen, r.data)
	if view_again(w, tab) == nil do return DOC_TAB_GONE
	if w.need_resnap do return "the reload did not come back"
	doc_win_mark_clean(w)
	return ""
}

// Keep mine: the core's conflict goes too (it may not have seen the change yet: then the save
// writes over the version the window saw).
doc_win_keep :: proc(e: ^Editor) {
	w := doc_win_of(e)
	if w == nil do return
	tab, gen := e.tab_id, w.gen
	client_call(core.Doc_Keep{doc_id = u64(w.id)})
	w = doc_win_by_gen(gen)
	if w == nil do return
	for tid in w.views do if v := editor_of(tid); v != nil && tid != tab {
		editor_drop_disk_text(v)
		v.saved_group = max(u64)
	}
}

// The core's undo (redo) of the window's own last group: its batch comes back as a patch.
doc_win_core_undo :: proc(e: ^Editor, redo := false) -> string {
	w := doc_win_of(e)
	if w == nil do return "not a document"
	context.allocator = runtime.heap_allocator()
	tab, gen := e.tab_id, w.gen
	doc_win_flush(w, force = true)
	w = doc_win_by_gen(gen)
	if view_again(w, tab) == nil do return DOC_TAB_GONE
	if w.need_resnap do return "not yet: the edits have not reached the core" // (its batch would count as the one not known: mine_rev)
	r := redo ? client_call(core.Doc_Redo{doc_id = u64(w.id)}) : client_call(core.Doc_Undo{doc_id = u64(w.id)})
	w = doc_win_by_gen(gen)
	if w == nil do return DOC_TAB_GONE
	if r.pending {
		w.need_resnap = true
		return DOC_NO_REPLY
	}
	if !r.ok do return r.error
	doc_win_caught_up(gen, r.data)
	return ""
}

// After a command of the window's that made a revision (its data's rev): the patch came over the
// link; without one (no link: the window's unit tests) or past a gap, open again now. The
// document after (nil: gone meanwhile).
@(private = "file")
doc_win_caught_up :: proc(gen: u64, data: string) -> ^Doc_Win {
	w := doc_win_by_gen(gen)
	if w == nil do return nil
	rev, _ := strconv.parse_u64(core.json_path(data, "rev"))
	if rev > w.rev do w.need_resnap = true
	if w.need_resnap do doc_win_resnap(w, force = true)
	return doc_win_by_gen(gen)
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
		if w.base_len != tb_len(&w.conf) + (w.inflight ? core.doc_ops_delta(w.sent[:]) : 0) do return "the base is not the confirmed text (with the batch in flight)"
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
