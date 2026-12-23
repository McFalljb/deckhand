package core

// The core-owned document service (docs/programmable-ide/W01-ARCHITECTURE.md §6, W07): the core
// holds every open document's text (a Text_Buffer, doc_buffer.odin), its revisions, undo, its
// disk base and conflict state, and its crash-recovery journal (doc_journal.odin). Clients (the
// window, a browser, an agent) hold replicas and send edits as batches of ops against a revision
// they saw; the core is the single sequencer and rebases a batch over what came after its base
// (server-ordered rebase, §6.3). Several attachments share one document per Doc_Key: an IDE tab,
// the Settings inline editor and a second pane edit the same live buffer (§6.4).
//
// Content never goes into State or get_state: State.docs carries rows (Doc_Row); the text goes to
// the client that asks (doc_open's snapshot, doc_compare) and, to the attached link's client when
// it has a view of the document, doc.patch messages (doc_patch_hook, doc_wire.odin). The doc_* commands send no event (their ops and answers
// hold file content: command_sends_no_event).
//
// Ops: {at, del, ins}: replace the bytes [at, at+del) of the document at the batch's base with
// ins. A batch's ops are sorted and do not overlap (ops[i].at + ops[i].del <= ops[i+1].at), all
// offsets on UTF-8 boundaries and never between a "\r\n"'s two bytes. A batch is accepted whole
// or refused whole (doc_edit_apply validates everything before it changes anything).

import "core:crypto/sha2"
import "../fsio"
import jg "../jsonguard"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sys/posix"
import "core:time"
import "core:unicode/utf8"

Doc_Id :: distinct u64

DOC_HISTORY_MAX :: 4096 // batches kept for rebasing; an older base is refused (stale_base)
DOC_BATCH_OPS_MAX :: 1000
DOC_BATCH_BYTES_MAX :: 1 << 20 // inserted bytes per client batch
DOC_COMPARE_MAX :: 4 << 20 // doc_compare's text, at most
DOC_UNDO_MAX :: 1000 // undo groups per document

// Refusals a client acts on (doc_edit's error)
DOC_STALE_BASE :: "stale_base" // re-snap (doc_open) and send the pending ops again as one batch
DOC_CONFLICT :: "conflict: the file changed on disk (doc_compare, then doc_reload, doc_keep or doc_save with overwrite_disk)"
DOC_MISSING :: "the file is gone from disk (doc_save with overwrite_disk \"missing\" recreates it)"
SAVE_REFUSED_CREDENTIAL :: "not saved: a sign-in or state file (Deckhand never writes those)" // as the window's editor_save
SAVE_REFUSED_CODEX :: "not saved: Codex's hooks are read-only here"

// Identity: at most one Doc per key. path is the canonical real path; dev and ino the file's (an
// alias or symlink with the same dev and ino is the same document).
Doc_Key :: struct {
	machine:  u64, // 0 = this Mac
	checkout: u64, // workspace_id.odin's Checkout_Id of the file's checkout (0 = none)
	path:     string,
	dev, ino: u64,
}

Doc_Op :: struct {
	at:  int,
	del: int,
	ins: string,
}

Doc_Client_Kind :: enum u8 {
	Native,
	Web,
	Agent,
	Core,
}

// Who sent a batch: link_serial orders concurrent inserts at one place (the lower first).
Doc_Client :: struct {
	link_serial: u64,
	kind:        Doc_Client_Kind,
	caller:      Caller, // kind, tab_id, hub, web and web_device only
}

Doc_Batch :: struct {
	rev:    u64,
	origin: Doc_Client,
	group:  u64,
	ops:    []Doc_Op, // in the coordinates of the document at rev-1 (owned)
	ts:     i64,
}

Disk_Base :: struct {
	hash:     [32]u8, // sha256
	size:     i64,
	mtime_ns: i64,
	dev, ino: u64,
	missing:  bool,
}

Doc_Conflict :: struct {
	disk:           Disk_Base,
	detected_ts:    i64,
	disk_text_held: bool,
}

Doc_Attach :: struct {
	client:      Doc_Client,
	tab_id:      u64,
	view:        Editor_View,
	interactive: bool,
}

// One batch's inverse: ops in the coordinates of the document at rev (the batch's own rev).
Doc_Undo_Entry :: struct {
	rev: u64,
	inv: []Doc_Op,
}

Doc_Undo_Group :: struct {
	id:      u64,
	origin:  Doc_Client,
	entries: [dynamic]Doc_Undo_Entry,
}

Doc_Recovery :: enum u8 {
	Eligible,
	Excluded_Sensitive,
	Excluded_Size,
	Excluded_Readonly,
	Off_Storage,
}

Doc :: struct {
	id:             Doc_Id,
	key:            Doc_Key,
	buf:            Text_Buffer,
	code:           Doc_Syntax, // browser-only presentation cache, never in State
	rev:            u64,
	saved_rev:      u64,
	saved_is_base:  bool, // the text at saved_rev is base's (false after Keep mine: the disk moved on)
	base:           Disk_Base,
	eol:            string,
	indent_tabs:    bool,
	indent_w:       int,
	readonly:       bool,
	readonly_why:   string,
	history:        [dynamic]Doc_Batch,
	undo, redo:     [dynamic]Doc_Undo_Group,
	saved_group:    u64,
	attachments:    [dynamic]Doc_Attach,
	conflict:       Maybe(Doc_Conflict),
	recovery:       Doc_Recovery,
	journal_rev:    u64, // the last rev in its recovery journal (doc_journal.odin)
	journal_dirty:  bool, // batches since journal_rev wait for the idle flush
	journal_last:   time.Tick, // the last batch (the 500 ms idle)
	journal_synced: time.Tick, // the last fsync
	polled:         time.Tick, // the last disk check (doc_service_tick)
}

// A document as State lists it (State.docs): no content.
Doc_Row :: struct {
	id:        Doc_Id,
	path:      string,
	rev:       u64,
	saved_rev: u64,
	dirty:     bool,
	conflict:  bool,
	readonly:  bool,
	missing:   bool,
	tabs:      []u64,
	recovery:  Doc_Recovery,
	checkout:  u64,
}

// The live documents (core-only: never in State).
@(private = "file")
docs_live: [dynamic]^Doc

// Called after every accepted batch: doc.patch to the attached link (doc_wire.odin; the
// originator of a doc_edit gets its reply as the ack instead of its own patch). Tests swap it.
doc_patch_hook: proc(d: ^Doc, b: ^Doc_Batch) = doc_patch_broadcast

// Protect the signed resources even when the window and core run from
// different versions. Bare builds ship the same pi files beside the binary.
doc_bundled :: proc(path: string) -> bool {
	real := fs_real(path)
	if i := strings.index(real, ".app/Contents/"); i >= 0 {
		name := filepath.base(real[:i])
		if strings.has_prefix(name, "Deckhand") || strings.has_prefix(name, "pi-desk") do return true
	}
	if strings.contains(real, "/prompts/") || strings.contains(real, "/skills/") {
		if pi := pi_integration_dir(); pi != "" && within(real, fs_real(pi)) do return true
	}
	return false
}

// Settings edits a snapshot through the owning skill/profile writer. Don't
// compete with a dirty editor (including a second path to the same file).
@(private = "package")
tool_edit_check :: proc(path, expected_path: string) -> string {
	if path != expected_path do return "Tool location changed. Reopen the file."
	if doc_bundled(path) do return "Bundled with Deckhand · read-only"
	_, st := path_stat(path)
	if d := doc_by_key({path = path, dev = st.dev, ino = st.inode}); d != nil && (doc_dirty(d) || d.conflict != nil || d.readonly) {
		return "Resolve the open editor’s changes before editing this tool."
	}
	return ""
}

doc_find :: proc(id: Doc_Id) -> ^Doc {
	for d in docs_live do if d.id == id do return d
	return nil
}

doc_count :: proc() -> int {return len(docs_live)}

doc_by_key :: proc(k: Doc_Key) -> ^Doc {
	for d in docs_live {
		if d.key.machine != k.machine do continue
		if d.key.path == k.path do return d
		if k.ino != 0 && d.key.dev == k.dev && d.key.ino == k.ino do return d
	}
	return nil
}

doc_dirty :: proc(d: ^Doc) -> bool {return d.rev != d.saved_rev || !d.saved_is_base}

// The client a caller edits as: always made from the caller (never a serial it names, which could
// be another's): its kind, whether it came from a browser or a hub, and which one. A browser or a
// hub never shares the user's serial.
doc_client_of :: proc(caller: Caller) -> Doc_Client {
	web, hub := caller_from_web(caller), caller_from_hub(caller)
	k: Doc_Client_Kind
	switch {
	case caller.kind == .Internal:  k = .Core
	case caller.kind == .UI && web: k = .Web
	case caller.kind == .UI:        k = .Native
	case:                           k = .Agent
	}
	who := caller.tab_id
	if web do who = caller.web_device
	else if caller.kind == .Mod do who = caller.mod_token_id
	serial := u64(caller.kind) << 56 | (web ? 1 << 55 : 0) | (hub ? 1 << 54 : 0) | (who & (1 << 54 - 1))
	return {link_serial = serial, kind = k, caller = {kind = caller.kind, tab_id = caller.tab_id, hub = hub, web = web, web_device = caller.web_device}}
}

// ---- ops ----

doc_ops_clone :: proc(ops: []Doc_Op, allocator := context.allocator) -> []Doc_Op {
	out := make([]Doc_Op, len(ops), allocator)
	for o, i in ops do out[i] = {at = o.at, del = o.del, ins = strings.clone(o.ins, allocator)}
	return out
}

doc_ops_free :: proc(ops: []Doc_Op, allocator := context.allocator) {
	for o in ops do delete(o.ins, allocator)
	delete(ops, allocator)
}

// What a batch does to the length.
doc_ops_delta :: proc(ops: []Doc_Op) -> int {
	n := 0
	for o in ops do n += len(o.ins) - o.del
	return n
}

// The batch's shape against a document of n bytes: sorted, inside, valid UTF-8 text ("" = fine).
doc_ops_shape :: proc(ops: []Doc_Op, n: int) -> string {
	prev_end := 0
	for o, i in ops {
		if o.at < 0 || o.del < 0 do return fmt.tprintf("op %d: negative offset or length", i)
		if o.del > n || o.at > n - o.del do return fmt.tprintf("op %d: past the end (%d bytes)", i, n) // never o.at + o.del: it can wrap round
		if i > 0 && o.at < prev_end do return fmt.tprintf("op %d: ops must be sorted and must not overlap", i)
		if !utf8.valid_string(o.ins) do return fmt.tprintf("op %d: text is not UTF-8", i)
		prev_end = o.at + o.del
	}
	return ""
}

// The full check against the buffer the ops apply to ("" = fine): shape, then every offset on a
// boundary (never inside a UTF-8 character, never between "\r" and "\n").
doc_ops_validate :: proc(b: ^Text_Buffer, ops: []Doc_Op) -> string {
	if e := doc_ops_shape(ops, tb_len(b)); e != "" do return e
	for o, i in ops {
		if !tb_boundary(b, o.at) || !tb_boundary(b, o.at + o.del) do return fmt.tprintf("op %d: not on a character boundary (UTF-8, or inside \\r\\n)", i)
	}
	return ""
}

// Applies a valid batch (from the last op, so the earlier offsets hold).
doc_ops_apply :: proc(b: ^Text_Buffer, ops: []Doc_Op) {
	#reverse for o in ops do tb_replace(b, o.at, o.del, o.ins)
}

// The batch that undoes ops (valid on b, not applied yet), in the coordinates after them.
doc_ops_invert :: proc(b: ^Text_Buffer, ops: []Doc_Op, allocator := context.allocator) -> []Doc_Op {
	out := make([]Doc_Op, len(ops), allocator)
	shift := 0
	for o, i in ops {
		out[i] = {at = o.at + shift, del = len(o.ins), ins = tb_copy(b, o.at, o.del, allocator)}
		shift += len(o.ins) - o.del
	}
	return out
}

// Where position p of a document goes once ops (a batch on that document) are applied.
// tie_after: at an insert exactly at p, p goes after the inserted text (else before);
// inside_after: p inside a replaced range goes after its new text (else to its start).
doc_pos_map :: proc(p: int, ops: []Doc_Op, tie_after, inside_after: bool) -> int {
	delta := 0
	for o in ops {
		e := o.at + o.del
		if e < p || (o.del > 0 && e == p) {
			delta += len(o.ins) - o.del
			continue
		}
		if o.at > p do break
		if o.at == p {
			if !tie_after do break
			delta += len(o.ins)
			if o.del > 0 do break
			continue
		}
		// o.at < p < e: inside a range the other batch replaced
		return o.at + delta + (inside_after ? len(o.ins) : 0)
	}
	return p + delta
}

// a (a batch on document D) as a batch on D after b (another batch on D). a_after: a's inserts at
// the same place as b's go after them (a's client has the higher serial). The same as merging both
// batches by place (doc_service_test.odin checks it against that model): what either deletes goes,
// every insert stays (a deletion around b's insert is split around it), inserts at one place in
// client order. The ins strings are a's (not copied); the slice is temp.
doc_ops_transform :: proc(a, b: []Doc_Op, a_after: bool) -> []Doc_Op {
	out := make([dynamic]Doc_Op, 0, len(a), context.temp_allocator)
	cuts := make([dynamic]int, context.temp_allocator)
	for o in a {
		first := len(out)
		if o.ins != "" do append(&out, Doc_Op{at = doc_pos_map(o.at, b, a_after, true), ins = o.ins})
		if o.del == 0 do continue
		// [o.at, o.at+o.del) cut at every edge of b's ops inside it: each piece is either all
		// deleted by b already, or none of it, and b's inserts fall between pieces
		e := o.at + o.del
		clear(&cuts)
		append(&cuts, o.at)
		for x in b {
			if x.at > o.at && x.at < e do append(&cuts, x.at)
			if x.at + x.del > o.at && x.at + x.del < e do append(&cuts, x.at + x.del)
		}
		append(&cuts, e)
		for i in 0 ..< len(cuts) - 1 {
			lo, hi := cuts[i], cuts[i + 1]
			if hi <= lo do continue
			gone := false
			for x in b do if x.del > 0 && x.at <= lo && hi <= x.at + x.del {gone = true; break}
			if gone do continue
			s := doc_pos_map(lo, b, true, true)
			t := doc_pos_map(hi, b, false, false)
			if t <= s do continue
			// one op with the previous piece (or a's insert) when they touch
			if len(out) > first && out[len(out) - 1].at + out[len(out) - 1].del == s {
				out[len(out) - 1].del += t - s
			} else {
				append(&out, Doc_Op{at = s, del = t - s})
			}
		}
	}
	return out[:]
}

// The history after base (its first index), or false when it does not reach back that far.
@(private = "file")
doc_history_from :: proc(d: ^Doc, base: u64) -> (int, bool) {
	if base == d.rev do return len(d.history), true
	if base > d.rev || len(d.history) == 0 do return 0, false
	first := d.history[0].rev
	if base + 1 < first do return 0, false
	return int(base + 1 - first), true
}

// The last revision of the client's own batches the history still holds (0: none), and the
// oldest base it reaches (a client's batch on an older base: not known whether it is there).
doc_history_mine :: proc(d: ^Doc, serial: u64) -> (mine, oldest: u64) {
	oldest = len(d.history) > 0 ? d.history[0].rev - 1 : d.rev
	#reverse for b in d.history do if b.origin.link_serial == serial do return b.rev, oldest
	return 0, oldest
}

// ops (a batch on the document at base) moved over everything accepted since (temp).
doc_rebase :: proc(d: ^Doc, origin: Doc_Client, base: u64, ops: []Doc_Op) -> (out: []Doc_Op, ok: bool) {
	from := doc_history_from(d, base) or_return
	out = ops
	for i in from ..< len(d.history) {
		h := &d.history[i]
		out = doc_ops_transform(out, h.ops, origin.link_serial >= h.origin.link_serial)
	}
	return out, true
}

Doc_Edit_Kind :: enum u8 {
	Edit,
	Undo,
	Redo,
	Core, // reload: the disk's text (its own undo group, origin Core)
}

// One batch from a client: rebased when base_rev is behind, validated, applied whole. rev: the
// document's new revision.
doc_edit_apply :: proc(d: ^Doc, origin: Doc_Client, base_rev: u64, ops_in: []Doc_Op, group: u64 = 0, kind := Doc_Edit_Kind.Edit) -> (rev: u64, rebased: bool, err: string) {
	if d.readonly && kind != .Core do return d.rev, false, fmt.tprintf("read-only: %s", d.readonly_why != "" ? d.readonly_why : "not editable")
	if kind == .Edit {
		if len(ops_in) == 0 do return d.rev, false, "no ops"
		if len(ops_in) > DOC_BATCH_OPS_MAX do return d.rev, false, fmt.tprintf("too many ops (at most %d)", DOC_BATCH_OPS_MAX)
		n := 0
		for o in ops_in do n += len(o.ins)
		if n > DOC_BATCH_BYTES_MAX do return d.rev, false, "batch too large (at most 1 MiB of text)"
	}
	if base_rev > d.rev do return d.rev, false, "base_rev is ahead of the document"
	ops := ops_in
	if base_rev != d.rev {
		// the shape against the document as it was at base, then moved over what came since
		from, ok := doc_history_from(d, base_rev)
		if !ok do return d.rev, false, DOC_STALE_BASE
		n := tb_len(&d.buf)
		for i in from ..< len(d.history) do n -= doc_ops_delta(d.history[i].ops)
		if e := doc_ops_shape(ops, n); e != "" do return d.rev, false, e
		ops, _ = doc_rebase(d, origin, base_rev, ops)
		rebased = true
	}
	if e := doc_ops_validate(&d.buf, ops); e != "" do return d.rev, false, e
	inv := doc_ops_invert(&d.buf, ops)
	doc_ops_apply(&d.buf, ops)
	d.rev += 1
	b := Doc_Batch{rev = d.rev, origin = origin, group = group, ops = doc_ops_clone(ops), ts = time.now()._nsec}
	append(&d.history, b)
	if len(d.history) > DOC_HISTORY_MAX {
		doc_ops_free(d.history[0].ops)
		ordered_remove(&d.history, 0)
	}
	// undo: an edit joins its client's last group when it names the same group, and clears its
	// redo; an undo's inverse is a redo group; a redo's an undo group again
	entry := Doc_Undo_Entry{rev = d.rev, inv = inv}
	switch kind {
	case .Edit, .Core:
		doc_groups_drop_origin(&d.redo, origin.link_serial)
		top := doc_group_last(d.undo[:], origin.link_serial)
		if kind == .Edit && group != 0 && top != nil && top.id == group && top == &d.undo[len(d.undo) - 1] {
			append(&top.entries, entry)
		} else {
			doc_group_push(&d.undo, origin, group != 0 ? group : u64(d.rev) | 1 << 63, entry)
		}
	case .Undo, .Redo:
		// group: the one this undo's (redo's) first batch started (doc_undo_apply), joined in place
		stack := kind == .Undo ? &d.redo : &d.undo
		if top := len(stack) > 0 ? &stack[len(stack) - 1] : nil; group != 0 && top != nil && top.id == group && top.origin.link_serial == origin.link_serial {
			append(&top.entries, entry)
		} else {
			doc_group_push(stack, origin, u64(d.rev) | 1 << 63, entry)
		}
	}
	d.journal_dirty = d.recovery == .Eligible
	d.journal_last = time.tick_now()
	if doc_patch_hook != nil do doc_patch_hook(d, &d.history[len(d.history) - 1])
	return d.rev, rebased, ""
}

@(private = "file")
doc_group_push :: proc(stack: ^[dynamic]Doc_Undo_Group, origin: Doc_Client, id: u64, e: Doc_Undo_Entry) {
	g := Doc_Undo_Group{id = id, origin = origin}
	append(&g.entries, e)
	append(stack, g)
	if len(stack) > DOC_UNDO_MAX {
		doc_group_free(&stack[0])
		ordered_remove(stack, 0)
	}
}

@(private = "file")
doc_group_free :: proc(g: ^Doc_Undo_Group) {
	for e in g.entries do doc_ops_free(e.inv)
	delete(g.entries)
}

@(private = "file")
doc_group_last :: proc(stack: []Doc_Undo_Group, serial: u64) -> ^Doc_Undo_Group {
	#reverse for &g in stack do if g.origin.link_serial == serial do return &g
	return nil
}

@(private = "file")
doc_groups_drop_origin :: proc(stack: ^[dynamic]Doc_Undo_Group, serial: u64) {
	for i := len(stack) - 1; i >= 0; i -= 1 {
		if stack[i].origin.link_serial != serial do continue
		doc_group_free(&stack[i])
		ordered_remove(stack, i)
	}
}

// Undoes (redo: redoes) the client's latest group: each of its batches inverted and moved over
// everything since (another client's edits stay), as one new batch each. Refused whole: every
// batch is moved and checked (on a copy of the text) before the text or the stacks change.
doc_undo_apply :: proc(d: ^Doc, origin: Doc_Client, redo := false) -> (rev: u64, err: string) {
	if d.readonly do return d.rev, fmt.tprintf("read-only: %s", d.readonly_why != "" ? d.readonly_why : "not editable")
	stack := redo ? &d.redo : &d.undo
	idx := -1
	for i := len(stack) - 1; i >= 0; i -= 1 do if stack[i].origin.link_serial == origin.link_serial {idx = i; break}
	if idx < 0 do return d.rev, redo ? "nothing to redo" : "nothing to undo"
	g := stack[idx]
	// every entry must still rebase: refused whole otherwise
	for e in g.entries do if _, ok := doc_history_from(d, e.rev); !ok do return d.rev, "too old to undo (edited too much since)"
	// the batches as they will apply, each moved over the history and the ones planned before it
	// (as doc_edit_apply's rebase will see them: the same origin, so after), checked on a copy
	scratch: Text_Buffer
	tb_init(&scratch, transmute([]u8)tb_text(&d.buf))
	defer tb_destroy(&scratch)
	plan := make([dynamic][]Doc_Op, 0, len(g.entries), context.temp_allocator)
	#reverse for e in g.entries {
		ops, _ := doc_rebase(d, origin, e.rev, e.inv)
		for p in plan do ops = doc_ops_transform(ops, p, true)
		if len(ops) == 0 do continue
		if verr := doc_ops_validate(&scratch, ops); verr != "" do return d.rev, fmt.tprintf("cannot %s: %s", redo ? "redo" : "undo", verr)
		doc_ops_apply(&scratch, ops)
		append(&plan, ops)
	}
	ordered_remove(stack, idx)
	defer doc_group_free(&g)
	// the inverses land on the other stack as one group, as this one was
	other := redo ? &d.undo : &d.redo
	// the first pushes it, the rest join it: a full stack evicts one group, never part of this one
	join: u64
	for ops in plan {
		if _, _, aerr := doc_edit_apply(d, origin, d.rev, ops, join, redo ? .Redo : .Undo); aerr != "" do return d.rev, aerr // never: checked above on the same text
		if join == 0 do join = other[len(other) - 1].id
	}
	return d.rev, ""
}

// ---- disk ----

doc_hash_bytes :: proc(data: []u8) -> (h: [32]u8) {
	ctx: sha2.Context_256
	sha2.init_256(&ctx)
	sha2.update(&ctx, data)
	sha2.final(&ctx, h[:])
	return
}

doc_hash_buffer :: proc(b: ^Text_Buffer) -> (h: [32]u8) {
	ctx: sha2.Context_256
	sha2.init_256(&ctx)
	at := 0
	for at < tb_len(b) {
		c := tb_chunk(b, at)
		sha2.update(&ctx, c)
		at += len(c)
	}
	sha2.final(&ctx, h[:])
	return
}

doc_hash_hex :: proc(h: [32]u8, allocator := context.temp_allocator) -> string {
	b := strings.builder_make(0, 64, allocator)
	for x in h do fmt.sbprintf(&b, "%02x", x)
	return strings.to_string(b)
}

// Reads a file as the editor would show it (regular, at most EDITOR_MAX_BYTES, not binary, never
// a credential by any name or inode), with its base. refused: why not (data nil).
doc_disk_read :: proc(path: string, allocator := context.allocator) -> (data: []u8, base: Disk_Base, refused: string) {
	if settings_credential(path) do return nil, {}, CREDENTIALS_NOT_OPENED
	kind, pre := path_stat(path)
	switch kind {
	case .Missing: return nil, {missing = true}, "Cannot open: no such file"
	case .Dir:     return nil, {}, "This is a folder"
	case .Other:   return nil, {}, "Not a regular file (a pipe, device or socket): not opened"
	case .File:
	}
	if pre.size > EDITOR_MAX_BYTES do return nil, {}, "Too large to open"
	r := fsio_read(path, {
		max_bytes    = EDITOR_MAX_BYTES,
		nofollow     = false,
		check_growth = true,
		procfs       = true,
		live_cred    = true,
		use_fsnap    = false,
	}, allocator)
	#partial switch r.err {
	case .None:
	case .Refused:
		return nil, {}, CREDENTIALS_NOT_OPENED
	case .Too_Large:
		return nil, {}, "Too large to open"
	case .Not_Regular:
		return nil, {}, "Not a regular file (a pipe, device or socket): not opened"
	case .Changed:
		return nil, {}, "Cannot read the file" // never a short file: it would be saved over the real one
	case:
		if !r.stat_ok && r.errno != .NONE {
			return nil, {}, fmt.tprintf("Cannot read: %s", string(posix.strerror(r.errno)))
		}
		return nil, {}, "Cannot read the file"
	}
	if looks_binary(r.bytes) {
		delete(r.bytes, allocator)
		return nil, {}, "Binary file: not shown"
	}
	return r.bytes, {hash = doc_hash_bytes(r.bytes), size = i64(len(r.bytes)), mtime_ns = r.stamp.mtime, dev = r.stamp.dev, ino = r.stamp.inode}, ""
}

// The file's base now without reading it when its stamp is base's (same size, time, dev, ino).
@(private = "file")
doc_disk_now :: proc(d: ^Doc) -> (now: Disk_Base, text: []u8, read_ok: bool) {
	kind, st := path_stat(d.key.path)
	if kind == .Missing do return {missing = true}, nil, true
	if kind == .File && st.size == d.base.size && st.mtime == d.base.mtime_ns && st.dev == d.base.dev && st.inode == d.base.ino && !d.base.missing do return d.base, nil, true
	data, base, refused := doc_disk_read(d.key.path)
	if refused != "" do return {}, nil, false
	return base, data, true
}

// ---- opening ----

// The document for a path (opened from disk when no live one has its key), and the caller's
// attachment to it when attach. ok false: refused says why.
doc_open_path :: proc(path: string, client: Doc_Client, tab_id: u64 = 0, attach := false, interactive := false, view := Editor_View.File) -> (d: ^Doc, refused: string) {
	real := fs_real(path)
	if real == "" do real = path
	kind, st := path_stat(real)
	key := Doc_Key{path = real, dev = st.dev, ino = st.inode}
	if kind == .Missing {
		// a live document's file deleted: the document still is (its text, unsaved; a save with
		// overwrite_disk "missing" makes the file again)
		key.dev, key.ino = 0, 0
		d = doc_by_key(key)
		if d == nil do return nil, "Cannot open: no such file"
	} else do d = doc_by_key(key)
	if d == nil {
		data, base, why := doc_disk_read(real)
		if why != "" do return nil, why
		d = new(Doc)
		d.id = Doc_Id(new_id())
		for doc_find(d.id) != nil do d.id = Doc_Id(new_id()) // never a live one's (ids restart with a fresh State)
		_, co := workspace_ids_for(real)
		d.key = {path = strings.clone(real), dev = base.dev, ino = base.ino, checkout = u64(co)}
		tb_init(&d.buf, data)
		d.base = base
		d.saved_is_base = true
		doc_detect_format(d)
		if doc_bundled(real) do doc_set_readonly(d, "Bundled with Deckhand · read-only")
		else if codex_view_only(real) do doc_set_readonly(d, "Codex's hooks are read-only here")
		else if g := agent_guide_path(); g != "" && (g == real || g == path) do doc_set_readonly(d, "Atlas's copy of the guide (rewritten at start)")
		d.recovery = doc_recovery_class(real, len(data), d.readonly)
		append(&docs_live, d)
	}
	if attach {
		// a tab shows one document: the client's view of that tab on another one goes (its file
		// changed under the tab)
		if tab_id != 0 {
			others := make([dynamic]^Doc, context.temp_allocator)
			for x in docs_live do if x != d do for a in x.attachments do if a.client.link_serial == client.link_serial && a.tab_id == tab_id {append(&others, x); break}
			for x in others do doc_detach(x, client, tab_id, false)
		}
		doc_attach(d, client, tab_id, interactive, view)
	}
	return d, ""
}

@(private = "file")
doc_set_readonly :: proc(d: ^Doc, why: string) {
	d.readonly = true
	delete(d.readonly_why)
	d.readonly_why = strings.clone(why)
}

@(private = "file")
doc_detect_format :: proc(d: ^Doc) {
	d.eol, d.indent_w = "\n", 4
	nl := tb_find(&d.buf, "\n", 0, nil)
	if nl > 0 && tb_byte(&d.buf, nl - 1) == '\r' do d.eol = "\r\n"
	tabs, spaces := 0, 0
	for line in 0 ..< min(tb_line_count(&d.buf), 200) {
		c := tb_byte(&d.buf, tb_line_start(&d.buf, line))
		if c == '\t' do tabs += 1
		else if c == ' ' do spaces += 1
	}
	d.indent_tabs = tabs > spaces
}

// A new attachment, or the caller's existing one for that tab; at most one interactive per client
// (a newer interactive one takes it over).
doc_attach :: proc(d: ^Doc, client: Doc_Client, tab_id: u64, interactive: bool, view := Editor_View.File) {
	if interactive && client.kind == .Web do doc_syntax_reset(d)
	if interactive do for &a in d.attachments do if a.client.link_serial == client.link_serial do a.interactive = false
	for &a in d.attachments {
		if a.client.link_serial == client.link_serial && a.tab_id == tab_id {
			a.interactive = interactive
			a.view = view
			return
		}
	}
	append(&d.attachments, Doc_Attach{client = client, tab_id = tab_id, view = view, interactive = interactive})
}

// Drops the client's attachment for tab_id (every one of the client's when tab_id is 0). The last
// one gone: a clean document closes; a dirty one stays (journaled, listed) unless discard.
doc_detach :: proc(d: ^Doc, client: Doc_Client, tab_id: u64, discard: bool) -> (closed: bool) {
	for i := len(d.attachments) - 1; i >= 0; i -= 1 {
		a := d.attachments[i]
		if a.client.link_serial == client.link_serial && (tab_id == 0 || a.tab_id == tab_id) do ordered_remove(&d.attachments, i)
	}
	if client.kind == .Web && !doc_syntax_attached(d, client.link_serial) do doc_syntax_reset(d)
	if len(d.attachments) > 0 do return false
	if doc_dirty(d) && !discard {
		doc_journal_flush(d, true)
		return false
	}
	doc_journal_drop(d)
	doc_free(d)
	return true
}

doc_free :: proc(d: ^Doc) {
	doc_syntax_reset(d)
	for x, i in docs_live do if x == d {ordered_remove(&docs_live, i); break}
	tb_destroy(&d.buf)
	for b in d.history do doc_ops_free(b.ops)
	delete(d.history)
	for &g in d.undo do doc_group_free(&g)
	for &g in d.redo do doc_group_free(&g)
	delete(d.undo)
	delete(d.redo)
	delete(d.attachments)
	delete(d.key.path)
	delete(d.readonly_why)
	free(d)
}

// Every document closed (tests; the core's end).
doc_service_reset :: proc() {
	doc_syntax_tick(nil, shutdown = true)
	for len(docs_live) > 0 do doc_free(docs_live[len(docs_live) - 1])
	delete(docs_live)
	docs_live = nil
	doc_journal_forget()
	doc_rows_sync()
	doc_recoverable_clear()
}

// Every document's journal written and synced now (a core handover, quit).
doc_journal_flush_all :: proc() {
	for d in docs_live do doc_journal_flush(d, true)
}

// ---- save, reload, keep, conflicts ----

// What a path holds, as lstat says: what a save found there, or the file it wrote.
@(private = "file")
Save_File :: struct {
	kind: Path_Kind,
	link: bool,
	st:   Disk_Stamp,
	ctim: posix.timespec, // no program can put it back
	hash: [32]u8, // its text's
}

@(private = "file")
save_look :: proc(path: string) -> (f: Save_File) {
	sb: posix.stat_t
	if posix.lstat(fsio.note_io_c(strings.clone_to_cstring(path, context.temp_allocator)), &sb) != .OK do return
	return {kind = fsio.kind_of_stat(&sb), link = posix.S_ISLNK(sb.st_mode), st = stamp_of_stat(&sb), ctim = sb.st_ctim}
}

// Whether path still holds f: untouched since, or a file with the same text and permissions.
// swapped: f may have been swapped since, which changes the ctime.
@(private = "file")
save_holds :: proc(path: string, f: Save_File, swapped := false) -> bool {
	now := save_look(path)
	if now.kind == .Missing do return false
	if now.kind == f.kind && now.link == f.link && now.st == f.st && (swapped || now.ctim == f.ctim) do return true
	if now.kind != .File || now.st.mode != f.st.mode do return false
	data, base, refused := doc_disk_read(path)
	defer delete(data)
	return refused == "" && base.hash == f.hash
}

// Whether path names the very file f (f held open: its inode is no other file's).
@(private = "file")
save_is :: proc(path: string, f: Save_File) -> bool {
	now := save_look(path)
	return now.kind != .Missing && now.st.dev == f.st.dev && now.st.inode == f.st.inode
}

// Whether tmp is the file this save wrote, with what it wrote in it.
@(private = "file")
save_ready :: proc(tmp: string, ours: Save_File) -> bool {return save_is(tmp, ours) && save_holds(tmp, ours)}

// Where a save stands when another program can act (tests: doc_save_step_hook).
Doc_Save_Step :: enum u8 {
	Looked, // what is there is what the document stands on; nothing written yet
	Syncing, // ours is written beside it, and goes to the disk
	Written,
	Again, // looked again, right before the swap or rename
	Swapped, // ours is in place, what was there is beside it
	Other, // what was there is another program's: about to go back
	Back, // swapped back
}
doc_save_step_hook: proc(step: Doc_Save_Step)

@(private = "file")
save_step :: proc(step: Doc_Save_Step) {
	when ODIN_TEST do if doc_save_step_hook != nil do doc_save_step_hook(step)
}

// Tests: a disk that cannot swap, or cannot rename without replacing.
doc_save_swap: proc(a, b: string) -> bool = swap_paths
doc_save_exclusive : proc(dir: posix.FD, from, to: cstring, destination: posix.FD = -1) -> Trash_Rename = fsio.rename_exclusive_at

// Puts ours (at tmp) at target, where was is (missing: nothing is), and never over anything else:
// the two swap names, and what comes out is looked at; if another program saved there since the
// last look, it goes back. Where the disk cannot swap (some network disks, Linux): a look, then a
// rename, and what is written between those two is lost. On every disk so is what a program writes
// through a handle it opened before the save, after the last look: it has the old file open.
// kept: tmp holds a version of another program's, or what was there while another file than ours is in
// its place now; else tmp is ours, gone, was (looked at last), or not ours to touch.
@(private = "file")
save_commit :: proc(tmp, target: string, was, ours: Save_File, missing: bool) -> (done, kept: bool) {
	ctmp, ctarget := strings.clone_to_cstring(tmp, context.temp_allocator), strings.clone_to_cstring(target, context.temp_allocator)
	save_step(.Written)
	if !save_ready(tmp, ours) do return false, false
	if missing {
		#partial switch doc_save_exclusive(posix.AT_FDCWD, ctmp, ctarget) {
		case .Ok:     return true, false
		case .Exists: return false, false
		}
		if kind, _, _ := path_lstat(target); kind != .Missing do return false, false // a disk without an exclusive rename
		return posix.rename(ctmp, ctarget) == 0, false
	}
	if !save_holds(target, was) do return false, false
	save_step(.Again)
	if !doc_save_swap(tmp, target) {
		if !save_holds(target, was) || !save_ready(tmp, ours) do return false, false
		return posix.rename(ctmp, ctarget) == 0, false
	}
	save_step(.Swapped)
	if !save_is(target, ours) && save_look(target).kind != .Missing do return false, true // another program's took its place, before the swap or after it
	if save_holds(tmp, was, swapped = true) do return true, false
	save_step(.Other)
	if !doc_save_swap(tmp, target) do return false, true // ours is gone from there already
	save_step(.Back)
	mine := ours
	if save_is(tmp, ours) do mine.st.mode = save_look(tmp).st.mode
	if save_holds(tmp, mine, swapped = true) {
		// permissions another program narrowed while ours was there are for the file that is back
		if back := save_look(target); mine.st.mode != ours.st.mode && back.kind == .File && !back.link {
			posix.fchmodat(posix.AT_FDCWD, ctarget, transmute(posix.mode_t)posix._mode_t(back.st.mode & mine.st.mode), {.SYMLINK_NOFOLLOW})
		}
		return false, false
	}
	doc_save_swap(tmp, target) // saved over ours meanwhile: the newest stays in place
	return false, true
}

// Whether a save may go ahead over what is on disk now ("" = yes): it is the document's base, or the
// version overwrite_disk names.
@(private = "file")
save_refusal :: proc(d: ^Doc, overwrite_disk: string) -> (now: Disk_Base, err: string) {
	text: []u8
	ok: bool
	now, text, ok = doc_disk_now(d)
	delete(text)
	if !ok do return now, "not saved: the file on disk cannot be read now"
	if now.missing {
		if overwrite_disk != "missing" do return now, DOC_MISSING
	} else if now.hash != d.base.hash || d.conflict != nil {
		if overwrite_disk != doc_hash_hex(now.hash) {
			if d.conflict == nil do d.conflict = Doc_Conflict{disk = now, detected_ts = time.now()._nsec}
			return now, DOC_CONFLICT
		}
	}
	return now, ""
}

// Writes the document to its file (atomically: a temporary file beside it, synced, the file's
// permissions, put in its place). Refused while the file changed on disk since its base, up to the
// moment it is replaced (save_commit), unless overwrite_disk is the disk's sha256 now (an explicit
// Overwrite after Compare), or "missing" for a file that is gone. A refused save keeps the text
// (dirty, journaled).
doc_save_apply :: proc(d: ^Doc, rev: u64, overwrite_disk: string) -> (err: string) {
	if rev != 0 && rev != d.rev do return fmt.tprintf("rev %d is not the document's (%d)", rev, d.rev)
	if d.readonly do return fmt.tprintf("not saved: %s", d.readonly_why)
	if doc_bundled(d.key.path) do return "not saved: Bundled with Deckhand · read-only"
	if settings_credential(d.key.path) do return SAVE_REFUSED_CREDENTIAL
	if codex_view_only(d.key.path) do return SAVE_REFUSED_CODEX
	// a JSON settings file pi reads: only what pi can read (as the window's save_file)
	if kind := settings_json_kind(d.key.path); kind != .None {
		if jerr := json_check(tb_text(&d.buf, context.temp_allocator), comments = kind == .Comments); jerr != "" do return fmt.tprintf("not saved: invalid JSON at %s", jerr)
	}
	target := d.key.path
	was := save_look(target) // before it is read: a change since shows
	now: Disk_Base
	if now, err = save_refusal(d, overwrite_disk); err != "" do return
	was.hash = now.hash
	save_step(.Looked)
	mode := u32(0o644)
	if k, st := path_stat(target); k == .File {
		mode = st.mode
		if posix.access(strings.clone_to_cstring(target, context.temp_allocator), {.W_OK}) != .OK do return fmt.tprintf("%s is read-only (no write permission): not saved", filepath.base(target))
	}
	dir, base := filepath.split(target)
	tmp := fmt.tprintf("%s/.%s.deckhand-%d.tmp", dir, base, time.now()._nsec) // (split leaves dir without its slash)
	fd := posix.open(strings.clone_to_cstring(tmp, context.temp_allocator), {.WRONLY, .CREAT, .EXCL, .NOFOLLOW, .CLOEXEC}, {.IRUSR, .IWUSR})
	if fd < 0 do return fmt.tprintf("cannot write %s: %s", dir, string(posix.strerror(posix.errno())))
	wrote := true
	at := 0
	for at < tb_len(&d.buf) && wrote {
		c := tb_chunk(&d.buf, at)
		for len(c) > 0 {
			n := posix.write(fd, raw_data(c), len(c))
			if n <= 0 {
				if n < 0 && posix.errno() == .EINTR do continue
				wrote = false
				break
			}
			at += n
			c = c[n:]
		}
	}
	wrote = wrote && posix.fchmod(fd, transmute(posix.mode_t)posix._mode_t(mode)) == .OK // the file's permissions (the umask may narrow a new one)
	sb: posix.stat_t
	wrote = posix.fstat(fd, &sb) == .OK && wrote // before the sync, which takes long: what is written into it since shows
	save_step(.Syncing)
	wrote = wrote && posix.fsync(fd) == .OK
	defer posix.close(fd)
	st := stamp_of_stat(&sb)
	ours := Save_File{kind = .File, st = st, ctim = sb.st_ctim, hash = doc_hash_buffer(&d.buf)}
	done, kept := false, false
	if wrote do done, kept = save_commit(tmp, target, was, ours, now.missing)
	if done || !kept && save_is(tmp, ours) do posix.unlink(strings.clone_to_cstring(tmp, context.temp_allocator))
	if !done {
		if wrote {
			// what is there may be another text under the stamp of the base: it is read, now and when Save is
			// pressed again
			d.base.size = -1
			now, err = save_refusal(d, overwrite_disk)
			if err == "" && !now.missing && now.hash == d.base.hash do d.base = now
		}
		if kept do return fmt.tprintf("not saved: the file changed while it was being saved; another version of it is now %s", tmp)
		return err != "" ? err : fmt.tprintf("could not save %s", target)
	}
	d.base = {hash = ours.hash, size = st.size, mtime_ns = st.mtime, dev = st.dev, ino = st.inode}
	d.key.dev, d.key.ino = st.dev, st.inode
	d.saved_rev = d.rev
	d.saved_is_base = true
	d.saved_group = len(d.undo) > 0 ? d.undo[len(d.undo) - 1].id : 0
	d.conflict = nil
	doc_journal_drop(d)
	return ""
}

// Replaces the text with the file on disk (a core batch: one undo step; the clients' cursors move
// with it), clean again. Only the changed middle is replaced. Refused (the text, its base and its
// journal as they were) when the disk's text cannot go into the document.
doc_reload_apply :: proc(d: ^Doc) -> (err: string) {
	data, base, refused := doc_disk_read(d.key.path, context.temp_allocator)
	if refused != "" do return refused
	if ok, rerr := doc_replace_text(d, string(data), {link_serial = 0, kind = .Core, caller = {kind = .Internal}}, from_disk = true); !ok do return fmt.tprintf("not reloaded: %s", rerr)
	d.base = base
	d.key.dev, d.key.ino = base.dev, base.ino
	d.saved_rev = d.rev
	d.saved_is_base = true
	d.conflict = nil
	doc_journal_drop(d)
	return ""
}

// The whole text becomes text, as one core batch replacing the part that differs. ok false: the
// batch was refused (err; e.g. text not UTF-8), the document unchanged: the caller must not take
// it as the disk's text. from_disk: text is the file's (a reload, a clean document following its
// file): the batch's doc.patch says the document is saved at its revision, so a view does not
// take it as unsaved core text (the caller sets saved_rev and the base after).
doc_replace_text :: proc(d: ^Doc, text: string, origin: Doc_Client, from_disk := false) -> (ok: bool, err: string) {
	n := tb_len(&d.buf)
	pre := 0
	for pre < n && pre < len(text) && tb_byte(&d.buf, pre) == text[pre] do pre += 1
	suf := 0
	for suf < n - pre && suf < len(text) - pre && tb_byte(&d.buf, n - 1 - suf) == text[len(text) - 1 - suf] do suf += 1
	// whole characters, and never half of a "\r\n"
	for pre > 0 && !(tb_boundary(&d.buf, pre) && utf8.rune_start(pre < len(text) ? text[pre] : 0)) do pre -= 1
	for suf > 0 && !tb_boundary(&d.buf, n - suf) do suf -= 1
	if pre == n && suf == 0 && len(text) == n do return true, ""
	ops := [1]Doc_Op{{at = pre, del = n - pre - suf, ins = text[pre:len(text) - suf]}}
	if ops[0].del == 0 && ops[0].ins == "" do return true, ""
	saved_rev, saved_is_base := d.saved_rev, d.saved_is_base
	if from_disk do d.saved_rev, d.saved_is_base = d.rev + 1, true // the batch's revision is the file's
	_, _, err = doc_edit_apply(d, origin, d.rev, ops[:], 0, .Core)
	if err != "" do d.saved_rev, d.saved_is_base = saved_rev, saved_is_base
	return err == "", err
}

// "Keep mine": the conflict goes, the disk's version becomes the base (the text stays, dirty).
doc_keep_apply :: proc(d: ^Doc) -> string {
	c, has := d.conflict.?
	if !has do return "no conflict"
	d.base = c.disk
	d.saved_is_base = false
	d.conflict = nil
	return ""
}

// The disk checked (doc_service_tick, every EDITOR_POLL, and a watcher's event): a clean document
// takes the disk's text, a dirty one gets a conflict. True: the document changed.
doc_poll_disk :: proc(d: ^Doc) -> bool {
	now, data, ok := doc_disk_now(d)
	defer delete(data)
	if !ok do return false
	if now.missing {
		if d.base.missing do return false
		d.base.missing = true
		return true
	}
	if now.hash == d.base.hash && !d.base.missing {
		d.base.size, d.base.mtime_ns, d.base.dev, d.base.ino = now.size, now.mtime_ns, now.dev, now.ino // touched, or our own save
		return false
	}
	if !doc_dirty(d) && d.conflict == nil {
		if ok, _ := doc_replace_text(d, string(data), {kind = .Core, caller = {kind = .Internal}}, from_disk = true); !ok {
			// the disk's text cannot go in (not UTF-8): a conflict, never clean on the old text
			d.conflict = Doc_Conflict{disk = now, detected_ts = time.now()._nsec}
			return true
		}
		d.base = now
		d.saved_rev = d.rev
		d.saved_is_base = true
		return true
	}
	if c, has := d.conflict.?; has && c.disk.hash == now.hash do return false
	d.conflict = Doc_Conflict{disk = now, detected_ts = time.now()._nsec}
	d.base.missing = false
	return true
}

// Text to compare with (temp): the disk's now, or the recovery journal's.
doc_compare_text :: proc(d: ^Doc, against: string) -> (text: string, err: string) {
	switch against {
	case "disk":
		data, _, refused := doc_disk_read(d.key.path, context.temp_allocator)
		if refused != "" do return "", refused
		return string(data[:min(len(data), DOC_COMPARE_MAX)]), ""
	case "recovery":
		t, ok := doc_journal_text_of_doc(d)
		if !ok do return "", "no recovery copy of this file"
		return t[:min(len(t), DOC_COMPARE_MAX)], ""
	case "head":
		return "", "against head: diff_file shows the file against git HEAD"
	}
	return "", "against: disk, head or recovery"
}

// The core's periodic work: attached documents' disk checks (every EDITOR_POLL) and the journal's
// idle flushes. True: a document changed (rows to sync).
doc_service_tick :: proc() -> bool {
	doc_syntax_tick(docs_live[:])
	if len(docs_live) == 0 do return false
	changed := false
	now := time.tick_now()
	for d in docs_live {
		if len(d.attachments) > 0 && (d.polled == {} || time.tick_diff(d.polled, now) >= EDITOR_POLL) {
			d.polled = now
			if doc_poll_disk(d) do changed = true
		}
		doc_journal_flush(d, false)
	}
	if changed do doc_rows_sync()
	return changed
}

// ---- State.docs ----

doc_rows_sync :: proc() {
	for r in state.docs {
		delete(r.path)
		delete(r.tabs)
	}
	clear(&state.docs)
	for d in docs_live {
		tabs := make([dynamic]u64, 0, len(d.attachments))
		for a in d.attachments do if a.tab_id != 0 do append(&tabs, a.tab_id)
		append(&state.docs, Doc_Row{id = d.id, path = strings.clone(d.key.path), rev = d.rev, saved_rev = d.saved_rev, dirty = doc_dirty(d), conflict = d.conflict != nil, readonly = d.readonly, missing = d.base.missing, tabs = tabs[:], recovery = d.recovery, checkout = d.key.checkout})
	}
}

// The service's invariants ("" = whole): O(documents + history), plus a hash of each clean one.
doc_service_check :: proc() -> string {
	tab_doc := make(map[u64]Doc_Id, context.temp_allocator)
	for d, i in docs_live {
		for e in docs_live[i + 1:] {
			if d.key.machine == e.key.machine && (d.key.path == e.key.path || (d.key.ino != 0 && d.key.dev == e.key.dev && d.key.ino == e.key.ino)) do return fmt.tprintf("docs %d and %d share a key (%s)", d.id, e.id, d.key.path)
			if d.id == e.id do return fmt.tprintf("doc id %d twice", d.id)
		}
		if d.saved_rev > d.rev do return fmt.tprintf("doc %d: saved_rev %d past rev %d", d.id, d.saved_rev, d.rev)
		if len(d.history) > DOC_HISTORY_MAX do return fmt.tprintf("doc %d: history over its bound", d.id)
		for b, j in d.history {
			if j > 0 && b.rev != d.history[j - 1].rev + 1 do return fmt.tprintf("doc %d: history revs not contiguous at %d", d.id, b.rev)
		}
		if len(d.history) > 0 && d.history[len(d.history) - 1].rev != d.rev do return fmt.tprintf("doc %d: last batch is not rev %d", d.id, d.rev)
		n := 0
		for p in d.buf.pieces do n += p.len
		if n != tb_len(&d.buf) do return fmt.tprintf("doc %d: pieces hold %d bytes, length says %d", d.id, n, tb_len(&d.buf))
		if d.rev == d.saved_rev && d.saved_is_base && !d.base.missing && doc_hash_buffer(&d.buf) != d.base.hash do return fmt.tprintf("doc %d: clean but its text is not its base's", d.id)
		for a, j in d.attachments {
			for b in d.attachments[j + 1:] {
				if a.interactive && b.interactive && a.client.link_serial == b.client.link_serial do return fmt.tprintf("doc %d: two interactive attachments for client %d", d.id, a.client.link_serial)
				if a.client.link_serial == b.client.link_serial && a.tab_id == b.tab_id do return fmt.tprintf("doc %d: the same attachment twice", d.id)
			}
			if a.tab_id == 0 do continue
			if other, seen := tab_doc[a.tab_id]; seen && other != d.id do return fmt.tprintf("tab %d attached to docs %d and %d", a.tab_id, other, d.id)
			tab_doc[a.tab_id] = d.id
		}
		if d.recovery != .Eligible && d.journal_dirty do return fmt.tprintf("doc %d: journaling while excluded", d.id)
	}
	if len(state.docs) != len(docs_live) do return fmt.tprintf("state.docs has %d rows for %d docs", len(state.docs), len(docs_live))
	for r, i in state.docs {
		d := docs_live[i]
		if r.id != d.id || r.rev != d.rev || r.dirty != doc_dirty(d) || r.conflict != (d.conflict != nil) do return fmt.tprintf("state.docs row %d is not doc %d", i, d.id)
	}
	return ""
}

// ---- commands ----

// doc_open, doc_edit, … (command_table.odin); every answer is the caller's only (no event).
Doc_Open :: struct {
	path:        string `cmd:"omit"`, // absolute, or relative to the caller's folder
	tab_id:      u64 `cmd:"omit"`, // an editor tab: its file (and the attachment's tab)
	attach:      bool `cmd:"omit"`,
	interactive: bool `cmd:"omit"`, // the attachment that types (at most one per client)
}

Doc_Edit :: struct {
	doc_id:   u64,
	base_rev: u64,
	ops:      []string `cmd:"log=len,full,codec=raw_list"`, // [{at, del, ins}]: byte offsets in the document at base_rev
	group:    u64 `cmd:"omit"`, // edits of one group undo together
}

Doc_Save :: struct {
	doc_id:         u64,
	rev:            u64 `cmd:"omit"`, // the revision the caller saves (0 = the current one)
	overwrite_disk: string `cmd:"omit"`, // the disk's sha256 (hex) the caller compared with, or "missing"
	confirm:        string `cmd:"omit,red=token"`,
}

Doc_Reload :: struct {
	doc_id:  u64,
	confirm: string `cmd:"omit,red=token"`,
}

Doc_Keep :: struct {
	doc_id: u64,
}

Doc_Compare :: struct {
	doc_id:  u64,
	against: string, // disk, head or recovery
}

Doc_Undo :: struct {
	doc_id: u64,
}

Doc_Redo :: struct {
	doc_id: u64,
}

Doc_Close :: struct {
	doc_id:  u64,
	tab_id:  u64 `cmd:"omit"`,
	discard: bool `cmd:"omit"`, // a dirty document's text goes (else it stays open, unattached)
}

Doc_Recover :: struct {
	journal_id: string,
	action:     string, // restore, discard or compare
}

// Parses doc_edit's ops (temp; ins strings temp).
doc_ops_parse :: proc(raw: []string) -> (ops: []Doc_Op, err: string) {
	out := make([]Doc_Op, len(raw), context.temp_allocator)
	for s, i in raw {
		x: struct {
			at:  int,
			del: int,
			ins: string,
		}
		if jg.unmarshal_string(s, &x, .JSON, context.temp_allocator) != nil do return nil, fmt.tprintf("op %d: {at, del, ins}", i)
		out[i] = {at = x.at, del = x.del, ins = x.ins}
	}
	return out, ""
}

// A document the caller may act on: its file within the caller's reach (doc_path_for), as when
// it opened it.
@(private = "file")
doc_of :: proc(id: u64, caller: Caller) -> (^Doc, Result) {
	d := doc_find(Doc_Id(id))
	if d == nil do return nil, fail("no such document")
	if _, err := doc_path_for(d.key.path, caller); err != "" do return nil, fail(err)
	return d, {}
}

@(private = "file")
doc_json :: proc(fields: ..any) -> string {
	b := strings.builder_make()
	strings.write_byte(&b, '{')
	for i := 0; i + 1 < len(fields); i += 2 {
		if i > 0 do strings.write_byte(&b, ',')
		json_quote(&b, fields[i].(string))
		strings.write_byte(&b, ':')
		switch v in fields[i + 1] {
		case string: json_quote(&b, v)
		case bool:   strings.write_string(&b, v ? "true" : "false")
		case:        fmt.sbprint(&b, v)
		}
	}
	strings.write_byte(&b, '}')
	return strings.to_string(b)
}

DOC_SECRET_REFUSED :: "a secret or a coding agent's sign-in (by its name or where it is): only you, in Deckhand's window, may open it"

// A path a caller may reach through a document: the user at this Mac's (fs_user_here) anywhere
// (credentials never: doc_disk_read); anyone else's (a paired browser, a hub, a script, a control
// caller, a pi tab) only inside a project (fs_check; a browser also in Atlas's folder to read
// and in verified, listed sibling checkouts via fs_check_read), and
// never a secret by name (show_secret, doc_journal_sensitive: keys, .env, .netrc, *.pem) or a
// coding agent's sign-in place (fs_credential_place), by the path as given or its real path.
doc_path_for :: proc(path: string, caller: Caller) -> (string, string) {
	if caller.kind == .Internal || fs_user_here(caller) do return fs_abs(path, caller), ""
	web := caller.kind == .UI && caller_from_web(caller)
	abs, root, err: string
	if web do abs, root, err = fs_check_read(path, caller)
	else do abs, root, err = fs_check(path, caller, allow_home_read = true)
	if err != "" do return "", err
	real := fs_real(abs)
	for p in ([2]string{abs, real}) do if p != "" && (doc_journal_sensitive(p) || fs_credential_place(p)) do return "", DOC_SECRET_REFUSED
	// Files checks the parent. The editor follows the final component too.
	if web && (!within(real, root) || fs_in_git(real[len(root):])) do return "", FS_NOT_IN_PROJECT
	return web ? real : abs, ""
}

doc_apply :: proc(cmd: Command, caller: Caller) -> (r: Result, changed: bool) {
	// the rows follow, then (tests) every invariant holds after every document command
	defer when ODIN_TEST {
		if e := doc_service_check(); e != "" {
			fmt.eprintln("doc_service_check:", e)
			panic(e)
		}
	}
	defer if changed do doc_rows_sync()
	#partial switch c in cmd {
	case Doc_Open:
		path := c.path
		tab := c.tab_id
		view := Editor_View.File
		if path == "" {
			if tab == 0 do return fail("path or tab_id"), false
			_, t, _ := find_tab(tab)
			if t == nil do return fail("no such tab"), false
			et, is := t.kind.(Editor_Tab)
			if !is do return fail("not an editor tab"), false
			path, view = et.path, et.view
		}
		p, err := doc_path_for(path, caller)
		if err != "" do return fail(err), false
		d, why := doc_open_path(p, doc_client_of(caller), tab, c.attach, c.interactive, view)
		if why != "" do return fail(why), false
		text := tb_text(&d.buf, context.temp_allocator)
		// link_serial: the caller's own (doc_patch's origin_serial order), as a string (a u64)
		// mine_rev, history_rev: whether a batch of the caller's whose reply it never got was taken
		// (doc_history_mine)
		n := doc_client_of(caller).link_serial
		serial := fmt.tprint(n)
		mine, oldest := doc_history_mine(d, n)
		return {ok = true, data = doc_json("doc_id", u64(d.id), "rev", d.rev, "saved_rev", d.saved_rev, "eol", d.eol, "readonly", d.readonly, "dirty", doc_dirty(d), "link_serial", serial, "mine_rev", mine, "history_rev", oldest, "text", text)}, true
	case Doc_Edit:
		d, fr := doc_of(c.doc_id, caller)
		if d == nil do return fr, false
		ops, perr := doc_ops_parse(c.ops)
		if perr != "" do return fail(perr), false
		client := doc_client_of(caller)
		doc_acking = client.link_serial // its own batch: this reply is its ack (doc_wire.odin)
		rev, rebased, err := doc_edit_apply(d, client, c.base_rev, ops, c.group)
		doc_acking = nil
		if err != "" do return fail(err), false
		return {ok = true, data = doc_json("rev", rev, "rebased", rebased)}, true
	case Doc_Save:
		d, fr := doc_of(c.doc_id, caller)
		if d == nil do return fr, false
		// fs_check_write's rules for a caller (doc_of checked its reach)
		if !review_prompt_write_allowed(caller, d.key.path) do return fail("only the local user can modify Atlas review prompts under prompts/"), false
		if !atlas_home_write_allowed(caller, d.key.path) do return fail("only the local user can modify Atlas files under atlas/"), false
		if !job_caller_write_allowed(caller, d.key.path) do return fail(JOB_CALLER_WRITE_REFUSED), false
		ch := false
		if caller.kind == .Control && fs_outside_own(d.key.path, caller) {
			gr, go_on, gch := confirm_gate(Doc_Save{doc_id = c.doc_id, rev = c.rev, overwrite_disk = c.overwrite_disk}, .Fs_Write, caller, c.confirm, fmt.tprintf("save %s?", d.key.path))
			if !go_on do return gr, gch
			ch = gch
		}
		had := d.conflict != nil
		if err := doc_save_apply(d, c.rev, c.overwrite_disk); err != "" do return fail(err), ch || (d.conflict != nil) != had
		library_store_note_path_changed(d.key.path, bump_cp = true)
		settings_after_save(0, d.key.path) // an agent reads it at start: offer a reload
		return {ok = true, data = doc_json("saved_rev", d.saved_rev, "disk", doc_hash_hex(d.base.hash))}, true
	case Doc_Reload:
		d, fr := doc_of(c.doc_id, caller)
		if d == nil do return fr, false
		ch := false
		if doc_dirty(d) {
			gr, go_on, gch := confirm_gate(Doc_Reload{doc_id = c.doc_id}, .Tab_Close, caller, c.confirm, fmt.tprintf("discard the unsaved changes to %s and load it from disk?", filepath.base(d.key.path)))
			if !go_on do return gr, gch
			ch = gch
		}
		if err := doc_reload_apply(d); err != "" do return fail(err), ch
		return {ok = true, data = doc_json("rev", d.rev)}, true
	case Doc_Keep:
		d, fr := doc_of(c.doc_id, caller)
		if d == nil do return fr, false
		if err := doc_keep_apply(d); err != "" do return fail(err), false
		return {ok = true}, true
	case Doc_Compare:
		d, fr := doc_of(c.doc_id, caller)
		if d == nil do return fr, false
		text, err := doc_compare_text(d, c.against)
		if err != "" do return fail(err), false
		return {ok = true, data = doc_json("against", c.against, "text", text)}, false
	case Doc_Undo, Doc_Redo:
		id, redo := u64(0), false
		#partial switch x in cmd {
		case Doc_Undo: id = x.doc_id
		case Doc_Redo: id, redo = x.doc_id, true
		}
		d, fr := doc_of(id, caller)
		if d == nil do return fr, false
		rev, err := doc_undo_apply(d, doc_client_of(caller), redo)
		if err != "" do return fail(err), false
		return {ok = true, data = doc_json("rev", rev)}, true
	case Doc_Close:
		d, fr := doc_of(c.doc_id, caller)
		if d == nil do return fr, false
		closed := doc_detach(d, doc_client_of(caller), c.tab_id, c.discard)
		return {ok = true, data = doc_json("closed", closed)}, true
	case Doc_Recover:
		return doc_recover_apply(c, caller)
	}
	return fail("not a document command"), false
}

