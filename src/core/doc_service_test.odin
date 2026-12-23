package core

// The core-owned document service (doc_service.odin, doc_journal.odin, workspace_id.odin):
//
// - rebasing: every pair of batches (one and two ops) from two clients on a small document,
//   either arrival order, against a reference model that merges both by place (what either deletes
//   goes, every insert stays, inserts at one place in client order); then two clients typing 3
//   batches each through the real sequencer (doc_edit_apply) with string replicas, every server
//   order of the 6, converging to the server's text;
// - several attachments (IDE tab, Settings inline editor, a symlink alias, a second pane) share one
//   live document; a window detached with unsaved text and attached again finds it as it was;
// - crash recovery: unsaved text survives in the journal, a torn record is ignored, a diverged
//   original is compared and never written by recovery, old orphans go;
// - credentials and secrets are never journaled, and a save to a credential is refused;
// - a save against another program at each of its steps: nothing that one wrote is lost;
// - workspace and checkout ids, working sets (mismatch, promotion), and a job's owner changed
//   without its run target or run_dir.

import "base:runtime"
import "core:fmt"
import "core:mem/virtual"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "../fsio"

// ---- the reference model ----

// Both batches (on base) merged by place: a gap's inserts in client order (first's, then
// second's, each in op order), then the base byte there unless either batch deleted it.
@(private = "file")
merge_model :: proc(base: string, first, second: []Doc_Op) -> string {
	gone := make([]bool, len(base), context.temp_allocator)
	for ops in ([2][]Doc_Op{first, second}) do for o in ops do for k in o.at ..< o.at + o.del do gone[k] = true
	b := strings.builder_make(context.temp_allocator)
	for g in 0 ..= len(base) {
		for ops in ([2][]Doc_Op{first, second}) do for o in ops do if o.at == g do strings.write_string(&b, o.ins)
		if g < len(base) && !gone[g] do strings.write_byte(&b, base[g])
	}
	return strings.to_string(b)
}

// ops applied to a string (a replica: not the piece table), from the last.
@(private = "file")
str_apply :: proc(s: string, ops: []Doc_Op) -> string {
	out := s
	#reverse for o in ops do out = strings.concatenate({out[:o.at], o.ins, out[o.at + o.del:]}, context.temp_allocator)
	return out
}

// The server's way: first applied, then second moved over it, on a piece table.
@(private = "file")
serve_pair :: proc(base: string, first, second: []Doc_Op, second_after: bool) -> (text: string, err: string) {
	buf: Text_Buffer
	tb_init(&buf, slice.clone(transmute([]u8)base))
	defer tb_destroy(&buf)
	if e := doc_ops_validate(&buf, first); e != "" do return "", e
	doc_ops_apply(&buf, first)
	moved := doc_ops_transform(second, first, second_after)
	if e := doc_ops_validate(&buf, moved); e != "" do return "", e
	doc_ops_apply(&buf, moved)
	return tb_text(&buf, context.temp_allocator), ""
}

// Every batch of one or two ops on a document of n bytes: inserts at each place, deletes and
// replaces of each range; a second op only after the first (sorted, not overlapping).
@(private = "file")
all_batches :: proc(n: int, tag: string) -> [][]Doc_Op {
	singles := make([dynamic]Doc_Op)
	for g in 0 ..= n do append(&singles, Doc_Op{at = g, ins = tag})
	for s in 0 ..< n do for e in s + 1 ..= n {
		append(&singles, Doc_Op{at = s, del = e - s})
		append(&singles, Doc_Op{at = s, del = e - s, ins = tag})
	}
	out := make([dynamic][]Doc_Op)
	for o in singles {
		one := make([]Doc_Op, 1)
		one[0] = o
		append(&out, one)
	}
	lower := strings.to_lower(tag)
	for x in singles do for y in singles {
		if y.at < x.at + x.del || (y.at == x.at && x.del == 0 && y.del == 0) do continue
		two := make([]Doc_Op, 2)
		two[0] = x
		two[1] = y
		if two[1].ins != "" do two[1].ins = lower
		append(&out, two)
	}
	return out[:]
}

@(test)
doc_rebase_pairs_match_merge_model :: proc(t: ^testing.T) {
	BASE :: "abcd"
	arena: virtual.Arena
	_ = virtual.arena_init_growing(&arena)
	defer virtual.arena_destroy(&arena)
	context.allocator = virtual.arena_allocator(&arena) // the batches; each case's work is temp
	as := all_batches(len(BASE), "X")
	bs := all_batches(len(BASE), "Y")
	cases, split, tied, overlap := 0, 0, 0, 0 // sometimes: the hard branches ran
	for a in as do for b in bs {
		free_all(context.temp_allocator)
		// a's client has the lower serial: its inserts go first at a shared place
		want := merge_model(BASE, a, b)
		got1, e1 := serve_pair(BASE, a, b, true) // a reached the core first
		got2, e2 := serve_pair(BASE, b, a, false) // b did
		if e1 != "" || e2 != "" || got1 != want || got2 != want {
			testing.expectf(t, false, "a %v b %v: want %q, a first %q (%s), b first %q (%s)", a, b, want, got1, e1, got2, e2)
			return
		}
		cases += 1
		if len(doc_ops_transform(a, b, false)) > len(a) do split += 1
		for x in a do for y in b {
			if x.at == y.at && x.ins != "" && y.ins != "" do tied += 1
			if x.at < y.at + y.del && y.at < x.at + x.del do overlap += 1
		}
	}
	testing.expect(t, cases > 20_000, fmt.tprint(cases))
	testing.expectf(t, split > 0 && tied > 0 && overlap > 0, "split %d tied %d overlap %d", split, tied, overlap)
}

// ---- two clients through the sequencer ----

@(private = "file")
Sim_Client :: struct {
	serial:    u64,
	text:      string,
	confirmed: u64,
	pending:   []Doc_Op, // sent, not acknowledged, moved over what came since (has_pending)
	has_pending: bool,
	sent_base: u64, // the message in flight: as it was sent
	sent_ops:  []Doc_Op,
	queue:     [dynamic][]Doc_Op, // typed since, not sent
}

@(private = "file")
sim_send :: proc(c: ^Sim_Client, ops: []Doc_Op) {
	c.pending, c.has_pending = ops, true
	c.sent_base, c.sent_ops = c.confirmed, ops
}

// A document with text and no file (the sequencer's tests).
@(private = "file")
doc_mem :: proc(text: string) -> ^Doc {
	d := new(Doc)
	d.id = 1
	tb_init(&d.buf, slice.clone(transmute([]u8)text))
	d.base.hash = doc_hash_bytes(transmute([]u8)text)
	d.saved_is_base = true
	d.recovery = .Excluded_Readonly // no journal
	return d
}

// A UTF-8 boundary at or below k.
@(private = "file")
char_at :: proc(s: string, k: int) -> int {
	k := clamp(k, 0, len(s))
	for k > 0 && k < len(s) && s[k] & 0xC0 == 0x80 do k -= 1
	return k
}

// The kind-th edit a client types on its text.
@(private = "file")
typed :: proc(s: string, kind: int, ins: string) -> []Doc_Op {
	ops := make([]Doc_Op, 1, context.temp_allocator)
	mid := char_at(s, len(s) / 2)
	switch kind {
	case 0: ops[0] = {at = 0, ins = ins}
	case 1: ops[0] = {at = mid, ins = ins}
	case 2:
		lo := char_at(s, mid - 1)
		hi := char_at(s, mid + 2)
		if hi <= lo do ops[0] = {at = len(s), ins = ins}
		else do ops[0] = {at = lo, del = hi - lo}
	case 3:
		hi := mid < len(s) ? char_at(s, mid + 1) : mid
		if hi == mid && mid < len(s) do hi = mid + 1
		for hi < len(s) && s[hi] & 0xC0 == 0x80 do hi += 1
		ops[0] = {at = mid, del = hi - mid, ins = ins}
	}
	return ops
}

@(test)
doc_two_clients_three_batches_converge :: proc(t: ^testing.T) {
	BASE :: "abcd"
	runs, rebased, skipped := 0, 0, 0
	for order in 0 ..< 1 << 6 {
		if card(transmute(bit_set[0 ..< 8; u8])u8(order)) != 3 do continue // A's 3 and B's 3, in this server order
		for kinds in 0 ..< 3 * 3 * 3 * 3 * 3 * 3 {
			free_all(context.temp_allocator)
			d := doc_mem(BASE)
			defer doc_free(d)
			cl := [2]Sim_Client{{serial = 1, text = BASE}, {serial = 2, text = BASE}}
			defer for &c in cl do delete(c.queue)
			// each types its 3 batches before seeing anything (B's text has a 2-byte character)
			k := kinds
			for &c, ci in cl {
				for i in 0 ..< 3 {
					ins := ci == 0 ? fmt.tprintf("A%d", i) : fmt.tprintf("é%d", i)
					ops := typed(c.text, 1 + k % 3, ins) // at the middle: an insert, a delete, a replace
					k /= 3
					c.text = str_apply(c.text, ops)
					if !c.has_pending do sim_send(&c, ops)
					else do append(&c.queue, ops)
				}
			}
			// the core takes their batches in this order; each answer reaches both at once
			for step in 0 ..< 6 {
				who := (order >> uint(step)) & 1
				c := &cl[who]
				if !c.has_pending {
					if len(c.queue) == 0 do continue // all it typed was skipped
					testing.expect(t, false, "nothing in flight")
					return
				}
				rev, rb, err := doc_edit_apply(d, {link_serial = c.serial, kind = .Native}, c.sent_base, c.sent_ops)
				if err != "" {
					testing.expectf(t, false, "order %b kinds %d: %s", order, kinds, err)
					return
				}
				if rb do rebased += 1
				patch := d.history[len(d.history) - 1].ops
				// the other client: its own batches moved over the patch, the patch over them
				o := &cl[1 - who]
				r := patch
				for l in 0 ..= len(o.queue) {
					if l == 0 && !o.has_pending do continue
					ls := l == 0 ? o.pending : o.queue[l - 1]
					l_after := o.serial > c.serial
					l2 := doc_ops_transform(ls, r, l_after)
					r = doc_ops_transform(r, ls, !l_after)
					if l == 0 do o.pending = l2
					else do o.queue[l - 1] = l2
				}
				o.text = str_apply(o.text, r)
				o.confirmed = rev
				// the sender: acknowledged, its next batch goes
				c.confirmed = rev
				c.pending, c.has_pending = nil, false
				for len(c.queue) > 0 {
					next := pop_front(&c.queue)
					if len(next) == 0 {
						skipped += 1 // the other's edits deleted all it did: nothing to send
						continue
					}
					sim_send(c, next)
					break
				}
			}
			server := tb_text(&d.buf, context.temp_allocator)
			for c in cl {
				if c.text != server || c.has_pending {
					testing.expectf(t, false, "order %b kinds %d: client %d has %q, the core %q", order, kinds, c.serial, c.text, server)
					return
				}
			}
			runs += 1
		}
	}
	testing.expect_value(t, runs, 20 * 729)
	testing.expectf(t, rebased > 0 && skipped > 0, "rebased %d, skipped %d", rebased, skipped)
}

@(test)
doc_edit_refuses_whole :: proc(t: ^testing.T) {
	d := doc_mem("añb\r\nc")
	defer doc_free(d)
	c := Doc_Client{link_serial = 1}
	bad := [][]Doc_Op {
		{{at = 2, ins = "x"}}, // inside ñ
		{{at = 5, ins = "x"}}, // between \r and \n
		{{at = 3, del = 1}, {at = 0, ins = "x"}}, // not sorted
		{{at = 0, del = 2}, {at = 1, del = 1}}, // overlapping
		{{at = 99, del = 1}},
		{{at = 0, ins = "\xff"}}, // not UTF-8
		{},
	}
	for ops in bad {
		_, _, err := doc_edit_apply(d, c, 0, ops)
		testing.expectf(t, err != "", "accepted %v", ops)
		testing.expect_value(t, d.rev, 0)
		testing.expect_value(t, tb_text(&d.buf, context.temp_allocator), "añb\r\nc")
	}
	// a valid batch with an invalid op is refused whole
	_, _, err := doc_edit_apply(d, c, 0, {{at = 0, ins = "ok"}, {at = 2, ins = "x"}})
	testing.expect(t, err != "")
	testing.expect_value(t, tb_text(&d.buf, context.temp_allocator), "añb\r\nc")
	// stale base: past the history
	for i in 0 ..< DOC_HISTORY_MAX + 2 do _, _, _ = doc_edit_apply(d, c, d.rev, {{at = 0, ins = "z"}})
	_, _, err = doc_edit_apply(d, c, 0, {{at = 0, ins = "q"}})
	testing.expect_value(t, err, DOC_STALE_BASE)
	testing.expect_value(t, len(d.history), DOC_HISTORY_MAX)
	d.readonly = true
	_, _, err = doc_edit_apply(d, c, d.rev, {{at = 0, ins = "q"}})
	testing.expect(t, strings.has_prefix(err, "read-only"), err)
}

@(test)
doc_undo_keeps_the_other_clients_edits :: proc(t: ^testing.T) {
	d := doc_mem("hello world")
	defer doc_free(d)
	a := Doc_Client{link_serial = 1}
	b := Doc_Client{link_serial = 2}
	_, _, _ = doc_edit_apply(d, a, 0, {{at = 5, ins = ","}}, 7)
	_, _, _ = doc_edit_apply(d, a, 1, {{at = 12, ins = "!"}}, 7) // the same group
	_, _, _ = doc_edit_apply(d, b, 1, {{at = 0, del = 1, ins = "J"}}) // B's, concurrent with A's second
	testing.expect_value(t, tb_text(&d.buf, context.temp_allocator), "Jello, world!")
	_, err := doc_undo_apply(d, a)
	testing.expect_value(t, err, "")
	testing.expect_value(t, tb_text(&d.buf, context.temp_allocator), "Jello world") // both of A's, B's stays
	_, err = doc_undo_apply(d, a)
	testing.expect_value(t, err, "nothing to undo")
	_, err = doc_undo_apply(d, a, redo = true)
	testing.expect_value(t, err, "")
	testing.expect_value(t, tb_text(&d.buf, context.temp_allocator), "Jello, world!")
	_, err = doc_undo_apply(d, b)
	testing.expect_value(t, tb_text(&d.buf, context.temp_allocator), "hello, world!")
}

// ---- through the commands, on files ----

// A temp folder, a data dir and a pi agent dir in it; State reset (its allocator: the heap, as the
// core's; the caller sets it, context.allocator = a).
@(private = "file")
doc_env :: proc(t: ^testing.T) -> (dir: string, a: runtime.Allocator) {
	a = tk_state(t)
	context.allocator = a
	testing.cleanup(t, proc(_: rawptr) {
		doc_service_reset()
		working_sets_reset()
		workspace_ids_reset()
	}, nil)
	dir = tk_dir(t, "doc")
	tk_env(t, "DECKHAND_DATA_DIR", strings.concatenate({dir, "/data"}, context.temp_allocator))
	tk_env(t, "PI_CODING_AGENT_DIR", strings.concatenate({dir, "/agent"}, context.temp_allocator))
	workspace_ids_reset()
	return
}

@(private = "file")
DOC_UI :: Caller{kind = .UI}

@(private = "file")
opened :: proc(t: ^testing.T, c: Doc_Open, caller := DOC_UI) -> (id: u64, text: string) {
	r := run_command(c, caller)
	testing.expectf(t, r.ok, "doc_open %v: %s", c, r.error)
	x := json_obj(r.data)
	return u64(json_int(x, "doc_id")), jstr(x, "text")
}

@(private = "file")
json_obj :: proc(s: string) -> map[string]string {
	out := make(map[string]string, context.temp_allocator)
	for k in ([]string{"doc_id", "rev", "text", "disk", "closed", "dirty", "saved_rev", "diverged"}) {
		i := strings.index(s, fmt.tprintf(`"%s":`, k))
		if i < 0 do continue
		rest := s[i + len(k) + 3:]
		if strings.has_prefix(rest, `"`) {
			// a JSON string: unquote with the parser
			v, ok := json_unquote_prefix(rest)
			if ok do out[k] = v
		} else {
			e := strings.index_any(rest, ",}")
			out[k] = rest[:e]
		}
	}
	return out
}

@(private = "file")
json_unquote_prefix :: proc(s: string) -> (string, bool) {
	esc := false
	for i in 1 ..< len(s) {
		if esc {esc = false; continue}
		if s[i] == '\\' {esc = true; continue}
		if s[i] == '"' {
			v, ok := json_unquote(s[:i + 1])
			return v, ok
		}
	}
	return "", false
}

@(private = "file")
json_unquote :: proc(q: string) -> (string, bool) {
	b := strings.builder_make(context.temp_allocator)
	s := q[1:len(q) - 1]
	for i := 0; i < len(s); i += 1 {
		if s[i] != '\\' {strings.write_byte(&b, s[i]); continue}
		i += 1
		switch s[i] {
		case 'n': strings.write_byte(&b, '\n')
		case 't': strings.write_byte(&b, '\t')
		case 'r': strings.write_byte(&b, '\r')
		case 'u':
			v := 0
			for c in s[i + 1:i + 5] {
				v *= 16
				switch c {
				case '0' ..= '9': v += int(c - '0')
				case 'a' ..= 'f': v += int(c - 'a' + 10)
				case 'A' ..= 'F': v += int(c - 'A' + 10)
				}
			}
			strings.write_rune(&b, rune(v))
			i += 4
		case: strings.write_byte(&b, s[i])
		}
	}
	return strings.to_string(b), true
}

@(private = "file")
json_int :: proc(m: map[string]string, k: string) -> int {
	n := 0
	for c in m[k] do if c >= '0' && c <= '9' do n = n * 10 + int(c - '0')
	return n
}

@(private = "file")
jstr :: proc(m: map[string]string, k: string) -> string {return m[k]}

@(private = "file")
edit :: proc(id, base: u64, op: string, caller := DOC_UI) -> Result {
	ops := []string{op}
	return run_command(Doc_Edit{doc_id = id, base_rev = base, ops = ops}, caller)
}

@(private = "file")
row_of :: proc(id: u64) -> ^Doc_Row {
	for &r in state.docs do if u64(r.id) == id do return &r
	return nil
}

@(test)
doc_attachments_share_one_buffer :: proc(t: ^testing.T) {
	dir, a := doc_env(t)
	context.allocator = a
	f := strings.concatenate({dir, "/notes.md"}, context.temp_allocator)
	tk_write(f, "# Notes\n")
	alias := strings.concatenate({dir, "/alias.md"}, context.temp_allocator)
	posix.symlink(strings.clone_to_cstring(f, context.temp_allocator), strings.clone_to_cstring(alias, context.temp_allocator))
	// the IDE tab (the window's client), interactive
	ide, text := opened(t, {path = f, attach = true, interactive = true, tab_id = 101})
	testing.expect_value(t, text, "# Notes\n")
	testing.expect(t, edit(ide, 0, `{"at":8,"del":0,"ins":"one\n"}`).ok)
	// the Settings inline editor and a second pane: the same document, its live text
	set, stext := opened(t, {path = alias, attach = true, tab_id = 202})
	testing.expect_value(t, set, ide)
	testing.expect_value(t, stext, "# Notes\none\n")
	pane, _ := opened(t, {path = f, attach = true, interactive = true, tab_id = 303})
	testing.expect_value(t, pane, ide)
	d := doc_find(Doc_Id(ide))
	n := 0
	for a in d.attachments do if a.interactive do n += 1
	testing.expect_value(t, n, 1) // the second pane took over typing for the window
	// a browser (another client, in a project: doc_path_for) types at the same time, from an
	// older revision: rebased
	append(&state.projects, Project{id = 1, group = .Projects, cwd = strings.clone(dir)})
	web := Caller{kind = .UI, web = true, web_device = 9}
	_, _ = opened(t, {path = f, attach = true, interactive = true}, web)
	r := edit(ide, 0, `{"at":0,"del":1,"ins":"##"}`, web)
	testing.expectf(t, r.ok && strings.contains(r.data, `"rebased":true`), "%v", r)
	testing.expect_value(t, tb_text(&d.buf, context.temp_allocator), "## Notes\none\n")
	row := row_of(ide)
	testing.expect(t, row != nil && row.dirty && len(row.tabs) == 3, fmt.tprint(row))
	testing.expect_value(t, doc_count(), 1)
	// the window goes away with the text unsaved (its attachments close), then comes back
	testing.expect(t, run_command(Doc_Close{doc_id = ide}, DOC_UI).ok)
	testing.expect(t, run_command(Doc_Close{doc_id = ide}, web).ok)
	testing.expect_value(t, doc_count(), 1) // unsaved: kept, never dropped
	again, atext := opened(t, {path = f, attach = true, interactive = true, tab_id = 101})
	testing.expect_value(t, again, ide)
	testing.expect_value(t, atext, "## Notes\none\n")
	testing.expect(t, row_of(ide).dirty)
	// saved, then a clean close closes it
	sr := run_command(Doc_Save{doc_id = ide}, DOC_UI)
	testing.expectf(t, sr.ok, "%v", sr)
	data, _ := os.read_entire_file_from_path(f, context.temp_allocator)
	testing.expect_value(t, string(data), "## Notes\none\n")
	testing.expect(t, !row_of(ide).dirty)
	testing.expect(t, run_command(Doc_Close{doc_id = ide}, DOC_UI).ok)
	testing.expect_value(t, doc_count(), 0)
	testing.expect_value(t, len(state.docs), 0)
}

@(test)
doc_external_edits_and_conflicts :: proc(t: ^testing.T) {
	dir, a := doc_env(t)
	context.allocator = a
	f := strings.concatenate({dir, "/a.txt"}, context.temp_allocator)
	tk_write(f, "one\n")
	id, _ := opened(t, {path = f, attach = true})
	d := doc_find(Doc_Id(id))
	// clean: the disk's change comes in as a core batch
	time.sleep(2 * time.Millisecond)
	tk_write(f, "one\ntwo\n")
	testing.expect(t, doc_poll_disk(d))
	testing.expect_value(t, tb_text(&d.buf, context.temp_allocator), "one\ntwo\n")
	testing.expect(t, !doc_dirty(d))
	// dirty: a conflict; save refused until Overwrite names the disk's hash
	testing.expect(t, edit(id, d.rev, `{"at":0,"del":0,"ins":"mine "}`).ok)
	time.sleep(2 * time.Millisecond)
	tk_write(f, "theirs\n")
	testing.expect(t, doc_poll_disk(d))
	doc_rows_sync()
	testing.expect(t, row_of(id).conflict)
	r := run_command(Doc_Save{doc_id = id}, DOC_UI)
	testing.expect_value(t, r.error, DOC_CONFLICT)
	data, _ := os.read_entire_file_from_path(f, context.temp_allocator)
	testing.expect_value(t, string(data), "theirs\n") // never written
	cr := run_command(Doc_Compare{doc_id = id, against = "disk"}, DOC_UI)
	testing.expect_value(t, json_obj(cr.data)["text"], "theirs\n")
	r = run_command(Doc_Save{doc_id = id, overwrite_disk = strings.repeat("0", 64, context.temp_allocator)}, DOC_UI)
	testing.expect_value(t, r.error, DOC_CONFLICT)
	r = run_command(Doc_Save{doc_id = id, overwrite_disk = doc_hash_hex(doc_hash_bytes(transmute([]u8)string("theirs\n")))}, DOC_UI)
	testing.expectf(t, r.ok, "%v", r)
	data, _ = os.read_entire_file_from_path(f, context.temp_allocator)
	testing.expect_value(t, string(data), "mine one\ntwo\n")
	// Keep mine: the conflict goes, the text stays unsaved
	time.sleep(2 * time.Millisecond)
	testing.expect(t, edit(id, d.rev, `{"at":0,"del":0,"ins":"x"}`).ok)
	tk_write(f, "other\n")
	doc_poll_disk(d)
	testing.expect(t, run_command(Doc_Keep{doc_id = id}, DOC_UI).ok)
	testing.expect(t, d.conflict == nil && doc_dirty(d))
	testing.expect(t, run_command(Doc_Save{doc_id = id}, DOC_UI).ok) // the disk is its base now
	// reload asks while dirty, then takes the disk's text
	testing.expect(t, edit(id, d.rev, `{"at":0,"del":0,"ins":"y"}`).ok)
	rr := run_command(Doc_Reload{doc_id = id}, DOC_UI)
	testing.expect_value(t, rr.error, "needs_confirmation")
	rr = run_command(Doc_Reload{doc_id = id, confirm = rr.confirm_token}, DOC_UI)
	testing.expectf(t, rr.ok, "%v", rr)
	testing.expect_value(t, tb_text(&d.buf, context.temp_allocator), "xmine one\ntwo\n")
	// deleted: missing; saving recreates it only when asked
	os.remove(f)
	testing.expect(t, doc_poll_disk(d))
	testing.expect(t, edit(id, d.rev, `{"at":0,"del":0,"ins":"z"}`).ok)
	testing.expect_value(t, run_command(Doc_Save{doc_id = id}, DOC_UI).error, DOC_MISSING)
	testing.expect(t, run_command(Doc_Save{doc_id = id, overwrite_disk = "missing"}, DOC_UI).ok)
	testing.expect(t, os.exists(f))
}

// What another program does to a file while it is saved (save_race).
@(private = "file")
Other_Act :: enum {
	Nothing,
	Write, // in place
	Save, // a new file renamed over it
	Delete,
	Link, // a link to another file in its place
	Folder,
	Same_Size, // in place, as long as what was there, with its modification time put back
	Mode, // the text stays, its permissions narrow
	Staged, // a rewrite of every file in the folder, the save's temporary one with them
	Staged_In_Place, // the same by a program that writes into the files there are
}

// The file of a save_race case, as the other program sees it.
@(private = "file")
Save_Race :: struct {
	path: string,
	acts: [2]Other_Act,
	at:   [2]Doc_Save_Step,
	next: int,
	back: bool, // the save swapped, and swapped back
	private: bool, // the program narrowed the file's permissions
	live: [dynamic]string, // the other program's texts that it did not itself replace or delete
}
@(private = "file")
save_race: Save_Race

// The text a program finds at path ("": none), through a link or in a folder.
@(private = "file")
race_text :: proc(path: string) -> string {
	data, err := os.read_entire_file_from_path(os.is_dir(path) ? fmt.tprintf("%s/in", path) : path, context.temp_allocator)
	return err == nil ? string(data) : ""
}

@(private = "file")
race_act :: proc(act: Other_Act, n: int) {
	r := &save_race
	if act == .Nothing || (act == .Write || act == .Same_Size || act == .Mode) && os.is_dir(r.path) do return
	was := race_text(r.path)
	cpath := strings.clone_to_cstring(r.path, context.temp_allocator)
	if act == .Mode {
		if posix.chmod(cpath, {.IRUSR, .IWUSR}) == .OK do r.private = true
		return
	}
	if act == .Staged {
		ents, _ := os.read_all_directory_by_path(filepath.dir(r.path), context.temp_allocator)
		for e in ents do if strings.contains(e.name, ".deckhand-") {
			staged := race_text(e.fullpath)
			for x, i in r.live do if x == staged {unordered_remove(&r.live, i); break}
			other := fmt.tprintf("another program's temporary %d\n", n)
			tk_write(fmt.tprintf("%s.new", e.fullpath), other)
			os.rename(fmt.tprintf("%s.new", e.fullpath), e.fullpath)
			append(&r.live, other)
		}
		return
	}
	if act == .Staged_In_Place { // (the save's own file still, which it may take away)
		ents, _ := os.read_all_directory_by_path(filepath.dir(r.path), context.temp_allocator)
		for e in ents do if strings.contains(e.name, ".deckhand-") {
			staged := race_text(e.fullpath)
			for x, i in r.live do if x == staged {unordered_remove(&r.live, i); break}
			_ = os.write_entire_file(e.fullpath, transmute([]u8)fmt.tprintf("rewritten %d\n", n))
		}
		return
	}
	if act == .Same_Size {
		sb: posix.stat_t
		if was == "" || posix.stat(cpath, &sb) != .OK do return
		time.sleep(5 * time.Millisecond) // past the tick of the clock that files get their times from
		same := strings.repeat(n == 1 ? "1" : "2", len(was), context.temp_allocator)
		for x, i in r.live do if x == was {unordered_remove(&r.live, i); break}
		_ = os.write_entire_file(r.path, transmute([]u8)same)
		times := [2]posix.timespec{sb.st_atim, r.at[n - 1] == .Written ? {} : sb.st_mtim} // (or to the epoch: a time like any other)
		posix.utimensat(posix.AT_FDCWD, cpath, &times, {})
		append(&r.live, same)
		return
	}
	for x, i in r.live do if x == was {unordered_remove(&r.live, i); break}
	text := fmt.tprintf("another program's %d\n", n)
	aside := fmt.tprintf("%s.aside%d", r.path, n)
	if os.is_dir(r.path) do os.remove_all(r.path)
	else if act != .Write && act != .Save do os.remove(r.path)
	#partial switch act {
	case .Write: _ = os.write_entire_file(r.path, transmute([]u8)text)
	case .Save, .Link:
		tk_write(aside, text)
		if act == .Save do os.rename(aside, r.path)
		else do posix.symlink(strings.clone_to_cstring(aside, context.temp_allocator), strings.clone_to_cstring(r.path, context.temp_allocator))
	case .Folder: tk_write(fmt.tprintf("%s/in", r.path), text)
	}
	if act != .Write do r.private = false
	if act != .Delete do append(&r.live, text)
}

// Another program at every step of a save, once or twice: nothing it wrote is lost, a file it
// deleted is not made again, and what the save says is so. On a disk that swaps (macOS) and one that
// cannot, and for a file that was gone and is made again. (Not here: a write through a handle opened before
// the save, which no save by rename can see.)
@(test)
doc_save_never_loses_another_programs_text :: proc(t: ^testing.T) {
	OURS :: "mine base\n"
	dir, a := doc_env(t)
	context.allocator = a
	doc_save_step_hook = proc(step: Doc_Save_Step) {
		r := &save_race
		if step == .Back do r.back = true
		for r.next < 2 && r.at[r.next] == step {
			r.next += 1
			race_act(r.acts[r.next - 1], r.next)
		}
	}
	defer {
		doc_save_step_hook = nil
		doc_save_swap, doc_save_exclusive = swap_paths, fsio.rename_exclusive_at
		delete(save_race.live)
		save_race = {}
	}
	saved, conflicts, missing, kept, put_back := 0, 0, 0, 0, 0
	SWAPS :: ODIN_OS == .Darwin // swap_paths
	for mode in (SWAPS ? []string{"swap", "no swap", "gone", "gone, no exclusive"} : []string{"no swap", "gone", "gone, no exclusive"}) do for act1 in Other_Act do for act2 in Other_Act do for at1 in Doc_Save_Step do for at2 in Doc_Save_Step {
		if at2 < at1 || act1 == .Nothing && (act2 != .Nothing || at1 != .Looked || at2 != .Looked) || act2 == .Nothing && at2 != at1 do continue
		if mode != "swap" && at2 > .Again do continue // those steps are a swap's
		// the last three acts beside none and a new file only (enough, and a tenth of the time)
		if max(act1, act2) > .Folder && !(min(act1, act2) == .Nothing || min(act1, act2) == .Save) do continue
		// put back its times after the last look: not seen (a swap changes the ctime, the one sign of it)
		if mode == "swap" && (act1 == .Same_Size && at1 >= .Again || act2 == .Same_Size && at2 >= .Again) do continue
		// nor is a write into the save's file between the last look and the swap or rename
		if act1 == .Staged_In_Place && at1 >= .Again || act2 == .Staged_In_Place && at2 >= .Again do continue
		free_all(context.temp_allocator)
		doc_save_swap = mode == "swap" ? swap_paths : proc(a, b: string) -> bool {return false}
		gone := strings.has_prefix(mode, "gone")
		doc_save_exclusive = mode == "gone, no exclusive" ? proc(dir: posix.FD, from, to: cstring, destination: posix.FD = -1) -> Trash_Rename {return .Failed} : fsio.rename_exclusive_at
		home := fmt.tprintf("%s/race", dir)
		os.remove_all(home)
		clear(&save_race.live)
		save_race = {path = fmt.tprintf("%s/f.txt", home), acts = {act1, act2}, at = {at1, at2}, live = save_race.live}
		f := save_race.path
		tk_write(f, "base\n")
		posix.chmod(strings.clone_to_cstring(f, context.temp_allocator), {.IRUSR, .IWUSR, .IRGRP, .IROTH}) // whatever the umask: Mode narrows it
		d, why := doc_open_path(f, {link_serial = 1})
		testing.expect_value(t, why, "")
		_, _, _ = doc_edit_apply(d, {link_serial = 1}, 0, {{at = 0, ins = "mine "}})
		if gone do os.remove(f)
		err := doc_save_apply(d, 0, gone ? "missing" : "")
		wrong := ""
		// a save refused early never comes to the later steps
		act1, act2 := save_race.next > 0 ? act1 : .Nothing, save_race.next > 1 ? act2 : .Nothing
		// the other program's texts: at the path, behind its link, in the file the save names, or where
		// it rewrote the save's own temporary file
		side, staged := "", ""
		ents, _ := os.read_all_directory_by_path(home, context.temp_allocator)
		for e in ents do if strings.contains(e.name, ".deckhand-") {
			if strings.contains(err, e.name) do side = race_text(e.fullpath)
			else if strings.has_prefix(race_text(e.fullpath), "another program's temporary") do staged = race_text(e.fullpath)
			else do wrong = fmt.tprintf("left %s behind", e.name)
		}
		now := race_text(f)
		for x in save_race.live do if x != now && x != side && x != staged do wrong = fmt.tprintf("lost %q", x)
		if side != "" do kept += 1
		if save_race.back do put_back += 1
		late := act2 != .Nothing && at2 > .Again || act1 != .Nothing && at1 > .Again // after ours was in place
		if err == "" {
			saved += 1
			if doc_dirty(d) || d.base.hash != doc_hash_bytes(transmute([]u8)string(OURS)) do wrong = "said saved, and is not"
			if !late && now != OURS do wrong = "said saved, and another text is there"
		} else {
			if err == DOC_CONFLICT {
				conflicts += 1
				if d.conflict == nil do wrong = "a conflict the document does not have"
			}
			if err == DOC_MISSING do missing += 1
			if !doc_dirty(d) || tb_text(&d.buf, context.temp_allocator) != OURS do wrong = "refused, and the text is not kept unsaved"
			if now == OURS do wrong = "refused, and ours is there"
			if act1 == .Nothing do wrong = "refused for nothing"
			// pressed again: what is there by now is known, and no other text goes for it
			if wrong == "" && now != "" && now != "base\n" {
				again := doc_save_apply(d, 0, gone ? "missing" : "")
				if again == "" || race_text(f) != now do wrong = fmt.tprintf("Save pressed again (%q) wrote over %q", again, now)
			}
		}
		if _, st := path_stat(f); save_race.private && st.mode != 0o600 do wrong = fmt.tprintf("narrowed permissions became %o", st.mode)
		last := act2 != .Nothing ? act2 : act1
		if last == .Delete && !gone && os.exists(f) do wrong = "a deleted file made again"
		if last == .Delete && act2 == .Nothing && !late && !gone && err != DOC_MISSING do wrong = "a deleted file not said"
		if wrong != "" {
			testing.expectf(t, false, "%s: %v at %v, %v at %v: %s (%q; the file %q)", mode, act1, at1, act2, at2, wrong, err, now)
			return
		}
		doc_detach(d, {link_serial = 1}, 0, true)
	}
	testing.expectf(t, saved > 0 && conflicts > 0 && missing > 0 && (kept > 0 && put_back > 0) == SWAPS, "saved %d conflicts %d missing %d kept %d put back %d", saved, conflicts, missing, kept, put_back)
}

@(private = "file")
journal_files :: proc() -> []string {
	out := make([dynamic]string, context.temp_allocator)
	entries, _ := os.read_all_directory_by_path(doc_journal_dir(), context.temp_allocator)
	for e in entries do if strings.has_suffix(e.name, JOURNAL_EXT) do append(&out, e.fullpath)
	return out[:]
}

@(test)
doc_crash_recovery_and_diverged_compare :: proc(t: ^testing.T) {
	dir, a := doc_env(t)
	context.allocator = a
	f1 := strings.concatenate({dir, "/same.txt"}, context.temp_allocator)
	f2 := strings.concatenate({dir, "/moved_on.txt"}, context.temp_allocator)
	tk_write(f1, "alpha\n")
	tk_write(f2, "beta\n")
	id1, _ := opened(t, {path = f1, attach = true})
	id2, _ := opened(t, {path = f2, attach = true})
	testing.expect(t, edit(id1, 0, `{"at":5,"del":0,"ins":" one"}`).ok)
	testing.expect(t, edit(id1, 1, `{"at":0,"del":0,"ins":"> "}`).ok)
	testing.expect(t, edit(id2, 0, `{"at":0,"del":4,"ins":"BETA"}`).ok)
	doc_journal_flush_all()
	files := journal_files()
	testing.expect_value(t, len(files), 2)
	// private: the folder 0700, each file 0600
	sb: posix.stat_t
	posix.stat(strings.clone_to_cstring(doc_journal_dir(), context.temp_allocator), &sb)
	testing.expect_value(t, u32(transmute(posix._mode_t)sb.st_mode) & 0o777, 0o700)
	for p in files {
		posix.stat(strings.clone_to_cstring(p, context.temp_allocator), &sb)
		testing.expect_value(t, u32(transmute(posix._mode_t)sb.st_mode) & 0o777, 0o600)
	}
	// more typing reaches the journal as records; a torn last one is ignored
	testing.expect(t, edit(id1, 2, `{"at":0,"del":0,"ins":"!"}`).ok)
	doc_journal_flush_all()
	// a journal's name starts with its file's id
	j1 := ""
	fid := doc_journal_id(fs_real(f1), doc_find(Doc_Id(id1)).key.dev, doc_find(Doc_Id(id1)).key.ino)
	for p in journal_files() do if strings.has_prefix(filepath.base(p), fid) do j1 = p
	testing.expect(t, j1 != "")
	fh, _ := os.open(j1, {.Write, .Append})
	os.write_string(fh, `{"rev":9,"ops":[[0,0,"torn"]],"crc":1}` + "\n")
	os.close(fh)
	// the crash: the core goes, its journals stay; then f2 changes on disk
	doc_service_reset()
	tk_write(f2, "beta changed elsewhere\n")
	doc_journal_scan()
	testing.expect_value(t, len(state.docs_recoverable), 2)
	r1, r2: Doc_Recoverable
	for r in state.docs_recoverable {
		if strings.has_suffix(r.path, "same.txt") do r1 = r
		else do r2 = r
	}
	testing.expect(t, !r1.diverged && r2.diverged, fmt.tprint(r1, r2))
	testing.expect_value(t, r1.rev, 3)
	// compare the diverged one: the journal's text against the disk's
	cr := run_command(Doc_Recover{journal_id = r2.journal_id, action = "compare"}, DOC_UI)
	cm := json_obj(cr.data)
	testing.expect_value(t, cm["text"], "BETA\n")
	testing.expect_value(t, cm["disk"], "beta changed elsewhere\n")
	// restore both: unsaved again; the diverged original is never written by it
	rr := run_command(Doc_Recover{journal_id = r1.journal_id, action = "restore"}, DOC_UI)
	testing.expectf(t, rr.ok, "%v", rr)
	n1 := u64(json_int(json_obj(rr.data), "doc_id"))
	d1 := doc_find(Doc_Id(n1))
	testing.expect_value(t, tb_text(&d1.buf, context.temp_allocator), "!> alpha one\n")
	testing.expect(t, doc_dirty(d1) && d1.conflict == nil)
	rr = run_command(Doc_Recover{journal_id = r2.journal_id, action = "restore"}, DOC_UI)
	testing.expectf(t, rr.ok, "%v", rr)
	d2 := doc_find(Doc_Id(u64(json_int(json_obj(rr.data), "doc_id"))))
	testing.expect_value(t, tb_text(&d2.buf, context.temp_allocator), "BETA\n")
	testing.expect(t, d2.conflict != nil)
	testing.expect_value(t, run_command(Doc_Save{doc_id = u64(d2.id)}, DOC_UI).error, DOC_CONFLICT)
	data, _ := os.read_entire_file_from_path(f2, context.temp_allocator)
	testing.expect_value(t, string(data), "beta changed elsewhere\n")
	testing.expect_value(t, len(state.docs_recoverable), 0)
	// saving the first: its journal goes
	testing.expect(t, run_command(Doc_Save{doc_id = n1}, DOC_UI).ok)
	data, _ = os.read_entire_file_from_path(f1, context.temp_allocator)
	testing.expect_value(t, string(data), "!> alpha one\n")
	testing.expect_value(t, len(journal_files()), 1) // the second's, still unsaved
	// an orphan past the retention goes at the next scan
	doc_service_reset()
	old := journal_files()[0]
	past := posix.timeval{tv_sec = posix.time_t(time.now()._nsec / 1e9 - JOURNAL_RETENTION - 3600)}
	times := [2]posix.timeval{past, past}
	posix.utimes(strings.clone_to_cstring(old, context.temp_allocator), &times)
	// its header's created too
	text, _ := os.read_entire_file_from_path(old, context.temp_allocator)
	i := strings.index(string(text), `"created":`)
	j := i + strings.index(string(text)[i:], "}")
	aged := strings.concatenate({string(text)[:i], `"created":1`, string(text)[j:]}, context.temp_allocator)
	_ = os.write_entire_file(old, transmute([]u8)aged)
	posix.utimes(strings.clone_to_cstring(old, context.temp_allocator), &times)
	doc_journal_scan()
	testing.expect_value(t, len(state.docs_recoverable), 0)
	testing.expect_value(t, len(journal_files()), 0)
}

@(test)
doc_credentials_never_journaled_nor_written :: proc(t: ^testing.T) {
	dir, a := doc_env(t)
	context.allocator = a
	env := strings.concatenate({dir, "/proj/.env"}, context.temp_allocator)
	pem := strings.concatenate({dir, "/proj/server.pem"}, context.temp_allocator)
	tk_write(env, "TOKEN=1\n")
	tk_write(pem, "-----BEGIN-----\n")
	for p in ([]string{env, pem}) {
		id, _ := opened(t, {path = p, attach = true})
		d := doc_find(Doc_Id(id))
		testing.expect_value(t, d.recovery, Doc_Recovery.Excluded_Sensitive)
		testing.expect(t, edit(id, 0, `{"at":0,"del":0,"ins":"#"}`).ok)
		testing.expect_value(t, row_of(id).recovery, Doc_Recovery.Excluded_Sensitive)
	}
	doc_journal_flush_all()
	testing.expect_value(t, len(journal_files()), 0)
	// a sign-in file is never opened
	auth := strings.concatenate({dir, "/agent/auth.json"}, context.temp_allocator)
	tk_write(auth, `{"token":"secret"}`)
	r := run_command(Doc_Open{path = auth}, DOC_UI)
	testing.expect_value(t, r.error, CREDENTIALS_NOT_OPENED)
	// and never written, even when a document's path leads to one now
	f := strings.concatenate({dir, "/proj/plain.txt"}, context.temp_allocator)
	tk_write(f, "plain\n")
	id, _ := opened(t, {path = f, attach = true})
	testing.expect(t, edit(id, 0, `{"at":0,"del":0,"ins":"x"}`).ok)
	os.remove(f)
	posix.symlink(strings.clone_to_cstring(auth, context.temp_allocator), strings.clone_to_cstring(f, context.temp_allocator))
	sr := run_command(Doc_Save{doc_id = id, overwrite_disk = "missing"}, DOC_UI)
	testing.expect_value(t, sr.error, SAVE_REFUSED_CREDENTIAL)
	data, _ := os.read_entire_file_from_path(auth, context.temp_allocator)
	testing.expect_value(t, string(data), `{"token":"secret"}`)
	testing.expect(t, row_of(id).dirty) // kept, never dropped
	// files of Deckhand's own that hold tokens are not journaled either
	testing.expect(t, doc_journal_sensitive(strings.concatenate({dir, "/data/web-pairings.json"}, context.temp_allocator)))
	testing.expect(t, !doc_journal_sensitive(strings.concatenate({dir, "/proj/main.odin"}, context.temp_allocator)))
}

// ---- refusals that keep the text and the disk safe ----

// A file whose new text cannot go into the buffer (not UTF-8) is never taken as clean: the
// document gets a conflict, so a later save cannot write over the disk's change unseen.
@(test)
doc_disk_text_not_applied_is_never_clean :: proc(t: ^testing.T) {
	dir, a := doc_env(t)
	context.allocator = a
	f := strings.concatenate({dir, "/latin1.txt"}, context.temp_allocator)
	pad := strings.repeat("x", 200, context.temp_allocator)
	tk_write(f, strings.concatenate({"caf\xE9\n", pad}, context.temp_allocator))
	id, _ := opened(t, {path = f, attach = true})
	d := doc_find(Doc_Id(id))
	before := tb_text(&d.buf, context.temp_allocator)
	time.sleep(2 * time.Millisecond)
	theirs := strings.concatenate({"caf\xE8\n", pad}, context.temp_allocator)
	tk_write(f, theirs)
	doc_poll_disk(d)
	doc_rows_sync()
	testing.expect_value(t, tb_text(&d.buf, context.temp_allocator), before)
	testing.expect(t, d.conflict != nil, "the disk's text was not taken: a conflict")
	testing.expect_value(t, run_command(Doc_Save{doc_id = id}, DOC_UI).error, DOC_CONFLICT)
	data, _ := os.read_entire_file_from_path(f, context.temp_allocator)
	testing.expect_value(t, string(data), theirs)
	// reload cannot take it either: it says so and keeps the text and the conflict
	rev := d.rev
	rr := run_command(Doc_Reload{doc_id = id}, DOC_UI)
	testing.expect(t, !rr.ok && rr.error != "", fmt.tprint(rr))
	testing.expect_value(t, d.rev, rev)
	testing.expect(t, d.conflict != nil)
}

// After a crash, opening and editing the same file (and saving it) leaves the crash's journal as
// it was: still listed, still readable, restorable.
@(test)
doc_reopened_file_keeps_its_crash_journal :: proc(t: ^testing.T) {
	dir, a := doc_env(t)
	context.allocator = a
	f := strings.concatenate({dir, "/f.txt"}, context.temp_allocator)
	tk_write(f, "alpha\n")
	id, _ := opened(t, {path = f, attach = true})
	testing.expect(t, edit(id, 0, `{"at":0,"del":0,"ins":"crash "}`).ok)
	doc_journal_flush_all()
	doc_service_reset()
	doc_journal_scan()
	testing.expect_value(t, len(state.docs_recoverable), 1)
	jid := strings.clone(state.docs_recoverable[0].journal_id, context.temp_allocator)
	// the window brings the tab back and the user types and saves
	id2, _ := opened(t, {path = f, attach = true})
	testing.expect(t, edit(id2, 0, `{"at":0,"del":0,"ins":"new "}`).ok)
	doc_journal_flush_all()
	testing.expect_value(t, len(journal_files()), 2)
	testing.expect(t, run_command(Doc_Save{doc_id = id2}, DOC_UI).ok)
	testing.expect_value(t, len(journal_files()), 1)
	cr := run_command(Doc_Recover{journal_id = jid, action = "compare"}, DOC_UI)
	testing.expectf(t, cr.ok, "%v", cr)
	testing.expect_value(t, json_obj(cr.data)["text"], "crash alpha\n")
	testing.expect_value(t, json_obj(cr.data)["diverged"], "true") // saved since
	rr := run_command(Doc_Recover{journal_id = jid, action = "restore"}, DOC_UI)
	testing.expectf(t, rr.ok, "%v", rr)
	d := doc_find(Doc_Id(id2))
	testing.expect_value(t, tb_text(&d.buf, context.temp_allocator), "crash alpha\n")
	testing.expect(t, d.conflict != nil)
}

// Restore compares the journal's base with the disk at restore time, not as the start's scan saw
// it: a file changed since opens with a conflict, and a plain save never writes over it.
@(test)
doc_restore_checks_the_disk_again :: proc(t: ^testing.T) {
	dir, a := doc_env(t)
	context.allocator = a
	f1 := strings.concatenate({dir, "/closed.txt"}, context.temp_allocator)
	f2 := strings.concatenate({dir, "/open.txt"}, context.temp_allocator)
	tk_write(f1, "one\n")
	tk_write(f2, "two\n")
	for f in ([]string{f1, f2}) {
		id, _ := opened(t, {path = f, attach = true})
		testing.expect(t, edit(id, 0, `{"at":0,"del":0,"ins":"mine "}`).ok)
	}
	doc_journal_flush_all()
	doc_service_reset()
	doc_journal_scan()
	testing.expect_value(t, len(state.docs_recoverable), 2)
	for r in state.docs_recoverable do testing.expect(t, !r.diverged)
	jids: [2]string
	for r in state.docs_recoverable do jids[strings.has_suffix(r.path, "closed.txt") ? 0 : 1] = strings.clone(r.journal_id, context.temp_allocator)
	// after the scan: a git pull changes both; the second is open (clean, on the new text)
	time.sleep(2 * time.Millisecond)
	tk_write(f1, "pulled one\n")
	tk_write(f2, "pulled two\n")
	_, _ = opened(t, {path = f2, attach = true})
	for jid, i in jids {
		f := i == 0 ? f1 : f2
		rr := run_command(Doc_Recover{journal_id = jid, action = "restore"}, DOC_UI)
		testing.expectf(t, rr.ok, "%v", rr)
		testing.expect_value(t, json_obj(rr.data)["diverged"], "true")
		d := doc_find(Doc_Id(u64(json_int(json_obj(rr.data), "doc_id"))))
		testing.expect(t, d.conflict != nil, f)
		testing.expect_value(t, run_command(Doc_Save{doc_id = u64(d.id)}, DOC_UI).error, DOC_CONFLICT)
		data, _ := os.read_entire_file_from_path(f, context.temp_allocator)
		testing.expect_value(t, string(data), i == 0 ? "pulled one\n" : "pulled two\n")
	}
}

// Every doc_* command checks the caller's reach on the document's file, as doc_open does: a
// document the user opened outside every project is not another caller's to read, edit, save,
// undo or discard; and a caller is always its own client (never another's serial).
@(test)
doc_commands_keep_to_the_callers_scope :: proc(t: ^testing.T) {
	dir, a := doc_env(t)
	context.allocator = a
	proj := strings.concatenate({dir, "/proj"}, context.temp_allocator)
	tk_write(strings.concatenate({proj, "/in.txt"}, context.temp_allocator), "in\n")
	append(&state.projects, Project{id = 1, group = .Projects, cwd = strings.clone(proj)})
	outside := strings.concatenate({tk_dir(t, "docout"), "/notes.txt"}, context.temp_allocator)
	tk_write(outside, "private\n")
	id, _ := opened(t, {path = outside, attach = true, tab_id = 7})
	testing.expect(t, edit(id, 0, `{"at":0,"del":0,"ins":"my "}`).ok)
	d := doc_find(Doc_Id(id))
	others := []Caller{{kind = .Control}, {kind = .Script}, {kind = .UI, hub = true}, {kind = .UI, web = true, web_device = 9}}
	for c in others {
		cmds := []Command{
			Doc_Open{path = outside},
			Doc_Compare{doc_id = id, against = "disk"},
			Doc_Edit{doc_id = id, base_rev = d.rev, ops = []string{`{"at":0,"del":0,"ins":"x"}`}},
			Doc_Save{doc_id = id},
			Doc_Reload{doc_id = id},
			Doc_Keep{doc_id = id},
			Doc_Undo{doc_id = id},
			Doc_Redo{doc_id = id},
			Doc_Close{doc_id = id, discard = true},
		}
		for cmd in cmds {
			r := run_command(cmd, c)
			testing.expectf(t, !r.ok, "%v as %v: %v", command_type(cmd), c, r)
		}
		testing.expect(t, doc_find(Doc_Id(id)) == d)
		testing.expect_value(t, tb_text(&d.buf, context.temp_allocator), "my private\n")
		testing.expect(t, doc_dirty(d) && len(d.attachments) == 1)
	}
	// inside the project: a browser has its own client, never the user's
	inside := strings.concatenate({proj, "/in.txt"}, context.temp_allocator)
	iid, _ := opened(t, {path = inside, attach = true, tab_id = 8})
	testing.expect(t, edit(iid, 0, `{"at":0,"del":0,"ins":"u"}`).ok)
	web := Caller{kind = .UI, web = true, web_device = 9}
	hub := Caller{kind = .UI, hub = true}
	testing.expect(t, doc_client_of(web).link_serial != doc_client_of(DOC_UI).link_serial)
	testing.expect(t, doc_client_of(hub).link_serial != doc_client_of(DOC_UI).link_serial)
	testing.expect_value(t, run_command(Doc_Undo{doc_id = iid}, web).error, "nothing to undo")
	testing.expect_value(t, run_command(Doc_Undo{doc_id = iid}, hub).error, "nothing to undo")
	r := run_command(Doc_Close{doc_id = iid, discard = true}, hub)
	testing.expect(t, r.ok && strings.contains(r.data, `"closed":false`), fmt.tprint(r))
	di := doc_find(Doc_Id(iid))
	testing.expect(t, di != nil && len(di.attachments) == 1 && doc_dirty(di))
}

// A caller other than the user at this Mac never reads a secret or a coding agent's sign-in
// place through a document, inside a project or not.
@(test)
doc_secrets_only_for_the_user_here :: proc(t: ^testing.T) {
	dir, a := doc_env(t)
	context.allocator = a
	home := strings.concatenate({dir, "/home"}, context.temp_allocator)
	tk_env(t, "HOME", home)
	append(&state.projects, Project{id = 1, group = .Projects, cwd = strings.clone(dir)})
	secrets := []string{
		strings.concatenate({home, "/.ssh/id_ed25519"}, context.temp_allocator),
		strings.concatenate({home, "/.aws/credentials"}, context.temp_allocator),
		strings.concatenate({dir, "/proj/.netrc"}, context.temp_allocator),
		strings.concatenate({dir, "/proj/.env"}, context.temp_allocator),
		strings.concatenate({dir, "/proj/server.pem"}, context.temp_allocator),
		strings.concatenate({dir, "/agent/notes.md"}, context.temp_allocator), // pi's agent folder: a sign-in place
	}
	for p in secrets do tk_write(p, "SECRET\n")
	for c in ([]Caller{{kind = .UI, hub = true}, {kind = .UI, web = true, web_device = 3}, {kind = .Control}, {kind = .Script}}) {
		for p in secrets {
			r := run_command(Doc_Open{path = p}, c)
			testing.expectf(t, !r.ok && !strings.contains(r.data, "SECRET"), "%s as %v: %v", p, c, r)
		}
	}
	// the user opens one; another caller cannot read it through its document either
	id, _ := opened(t, {path = secrets[3], attach = true})
	r := run_command(Doc_Compare{doc_id = id, against = "disk"}, Caller{kind = .UI, hub = true})
	testing.expect(t, !r.ok && !strings.contains(r.data, "SECRET"), fmt.tprint(r))
	r = run_command(Doc_Compare{doc_id = id, against = "disk"}, DOC_UI)
	testing.expect(t, r.ok && strings.contains(r.data, "SECRET"), fmt.tprint(r))
}

// doc_save keeps the file-write rules: Atlas's files only for the user here, and a pi settings
// file only as JSON pi can read.
@(test)
doc_save_keeps_the_write_rules :: proc(t: ^testing.T) {
	dir, a := doc_env(t)
	context.allocator = a
	tk_home_keep(t)
	home_root = strings.clone(strings.concatenate({dir, "/home"}, context.temp_allocator))
	append(&state.projects, Project{id = 1, group = .Projects, cwd = strings.clone(dir)})
	note := strings.concatenate({dir, "/home/atlas/notes.md"}, context.temp_allocator)
	tk_write(note, "atlas\n")
	id, _ := opened(t, {path = note, attach = true})
	testing.expect(t, edit(id, 0, `{"at":0,"del":0,"ins":"x"}`).ok)
	for c in ([]Caller{{kind = .Control}, {kind = .Script}, {kind = .UI, hub = true}}) {
		r := run_command(Doc_Save{doc_id = id}, c)
		testing.expectf(t, !r.ok && strings.contains(r.error, "only the local user"), "%v: %v", c, r)
	}
	data, _ := os.read_entire_file_from_path(note, context.temp_allocator)
	testing.expect_value(t, string(data), "atlas\n")
	testing.expect(t, run_command(Doc_Save{doc_id = id}, DOC_UI).ok)
	// pi's settings.json: invalid JSON is not saved
	sj := strings.concatenate({dir, "/agent/settings.json"}, context.temp_allocator)
	tk_write(sj, `{"a":1}`)
	sid, _ := opened(t, {path = sj, attach = true})
	testing.expect(t, edit(sid, 0, `{"at":7,"del":0,"ins":","}`).ok)
	r := run_command(Doc_Save{doc_id = sid}, DOC_UI)
	testing.expect(t, !r.ok && strings.has_prefix(r.error, "not saved: invalid JSON"), fmt.tprint(r))
	data, _ = os.read_entire_file_from_path(sj, context.temp_allocator)
	testing.expect_value(t, string(data), `{"a":1}`)
	testing.expect(t, doc_dirty(doc_find(Doc_Id(sid))))
}

// An undo group whose later entry cannot apply is refused whole: nothing undone, the group kept.
@(test)
doc_undo_refused_whole :: proc(t: ^testing.T) {
	d := doc_mem("\rX\n")
	defer doc_free(d)
	c := Doc_Client{link_serial = 1}
	_, _, e1 := doc_edit_apply(d, c, 0, {{at = 1, del = 1}}, 5) // "\r\n": its undo would land inside it
	_, _, e2 := doc_edit_apply(d, c, 1, {{at = 2, ins = "z"}}, 5)
	testing.expect(t, e1 == "" && e2 == "", e1, e2)
	testing.expect_value(t, tb_text(&d.buf, context.temp_allocator), "\r\nz")
	rev := d.rev
	_, err := doc_undo_apply(d, c)
	testing.expect(t, err != "")
	testing.expect_value(t, tb_text(&d.buf, context.temp_allocator), "\r\nz")
	testing.expect_value(t, d.rev, rev)
	testing.expect(t, len(d.undo) == 1 && len(d.undo[0].entries) == 2, fmt.tprint(len(d.undo)))
	testing.expect_value(t, len(d.redo), 0)
}

// A redone group lands on the undo stack as one group, as it was, also when that stack is full
// (DOC_UNDO_MAX: each push evicts the oldest, so its length never grows).
@(test)
doc_redo_regroups_on_a_full_undo_stack :: proc(t: ^testing.T) {
	d := doc_mem("abc")
	defer doc_free(d)
	a := Doc_Client{link_serial = 1}
	b := Doc_Client{link_serial = 2}
	for ins, i in ([]string{"X", "Y", "Z"}) {
		_, _, err := doc_edit_apply(d, a, d.rev, {{at = 3 + i, ins = ins}}, 5)
		testing.expect_value(t, err, "")
	}
	_, err := doc_undo_apply(d, a)
	testing.expect_value(t, err, "")
	testing.expect(t, len(d.redo) == 1 && len(d.redo[0].entries) == 3, fmt.tprint(len(d.redo)))
	for _ in 0 ..< DOC_UNDO_MAX do _, _, _ = doc_edit_apply(d, b, d.rev, {{at = 0, ins = "b"}}) // b's: a's redo stays
	testing.expect_value(t, len(d.undo), DOC_UNDO_MAX)
	before := strings.clone(tb_text(&d.buf, context.temp_allocator), context.temp_allocator)
	_, err = doc_undo_apply(d, a, redo = true)
	testing.expect_value(t, err, "")
	testing.expect(t, strings.has_suffix(tb_text(&d.buf, context.temp_allocator), "abcXYZ"))
	testing.expect(t, len(d.undo) <= DOC_UNDO_MAX, fmt.tprint(len(d.undo)))
	mine := 0
	for g in d.undo do if g.origin.link_serial == a.link_serial do mine += 1
	testing.expect_value(t, mine, 1)
	top := d.undo[len(d.undo) - 1]
	testing.expect_value(t, top.origin.link_serial, a.link_serial)
	testing.expect_value(t, len(top.entries), 3)
	testing.expect_value(t, len(d.redo), 0)
	// one undo takes the whole redone group back
	_, err = doc_undo_apply(d, a)
	testing.expect_value(t, err, "")
	testing.expect_value(t, tb_text(&d.buf, context.temp_allocator), before)
	testing.expect(t, len(d.redo) == 1 && len(d.redo[0].entries) == 3, fmt.tprint(len(d.redo)))
}

// A redone 3-batch group on a full undo stack evicts exactly one (the oldest) group, not one per
// batch: its later batches join the group the first one started, nothing pushed in between.
@(test)
doc_redo_on_a_full_undo_stack_evicts_one_group :: proc(t: ^testing.T) {
	d := doc_mem("abc")
	defer doc_free(d)
	a := Doc_Client{link_serial = 1}
	b := Doc_Client{link_serial = 2}
	for ins, i in ([]string{"X", "Y", "Z"}) {
		_, _, err := doc_edit_apply(d, a, d.rev, {{at = 3 + i, ins = ins}}, 5)
		testing.expect_value(t, err, "")
	}
	_, err := doc_undo_apply(d, a)
	testing.expect_value(t, err, "")
	for _ in 0 ..< DOC_UNDO_MAX do _, _, _ = doc_edit_apply(d, b, d.rev, {{at = 0, ins = "b"}})
	testing.expect_value(t, len(d.undo), DOC_UNDO_MAX)
	second := d.undo[1].id
	_, err = doc_undo_apply(d, a, redo = true)
	testing.expect_value(t, err, "")
	testing.expect_value(t, len(d.undo), DOC_UNDO_MAX)
	bs := 0
	for g in d.undo do if g.origin.link_serial == b.link_serial do bs += 1
	testing.expect_value(t, bs, DOC_UNDO_MAX - 1)
	testing.expect_value(t, d.undo[0].id, second)
	testing.expect_value(t, len(d.undo[len(d.undo) - 1].entries), 3)
}

// An op's end past the largest int is refused, never wrapped round (rebased or not).
@(test)
doc_edit_refuses_an_overflowing_op :: proc(t: ^testing.T) {
	d := doc_mem("hello world")
	defer doc_free(d)
	c := Doc_Client{link_serial = 1}
	_, _, _ = doc_edit_apply(d, c, 0, {{at = 0, ins = "a"}})
	for base in ([]u64{0, 1}) {
		_, _, err := doc_edit_apply(d, Doc_Client{link_serial = 2}, base, {{at = 5, del = max(int) - 2, ins = "x"}})
		testing.expect(t, err != "", "accepted")
		testing.expect_value(t, tb_text(&d.buf, context.temp_allocator), "ahello world")
	}
}

// ---- workspaces, checkouts, working sets, jobs ----

@(private = "file")
git_init :: proc(t: ^testing.T, dir: string) {
	os.make_directory_all(strings.concatenate({dir, "/.git"}, context.temp_allocator))
}

// A linked worktree of repo at dir: a .git file pointing at repo's .git/worktrees/<name>.
@(private = "file")
git_worktree :: proc(t: ^testing.T, repo, dir, name: string) {
	gd := strings.concatenate({repo, "/.git/worktrees/", name}, context.temp_allocator)
	os.make_directory_all(gd)
	tk_write(strings.concatenate({gd, "/commondir"}, context.temp_allocator), "../..\n")
	tk_write(strings.concatenate({dir, "/.git"}, context.temp_allocator), strings.concatenate({"gitdir: ", gd, "\n"}, context.temp_allocator))
}

@(test)
doc_workspace_checkouts_and_working_sets :: proc(t: ^testing.T) {
	dir, a := doc_env(t)
	context.allocator = a
	repo := strings.concatenate({dir, "/repo"}, context.temp_allocator)
	wt := strings.concatenate({dir, "/repo-wt"}, context.temp_allocator)
	git_init(t, repo)
	tk_write(strings.concatenate({repo, "/src/a.odin"}, context.temp_allocator), "package a\n")
	tk_write(strings.concatenate({wt, "/src/a.odin"}, context.temp_allocator), "package a // wt\n")
	git_worktree(t, repo, wt, "wt")
	ws1, co1 := workspace_ids_for(strings.concatenate({repo, "/src/a.odin"}, context.temp_allocator))
	ws2, co2 := workspace_ids_for(strings.concatenate({wt, "/src"}, context.temp_allocator))
	testing.expect(t, ws1 != 0 && co1 != 0 && co2 != 0)
	testing.expect_value(t, ws2, ws1) // one repository
	testing.expect(t, co1 != co2) // two checkouts
	// persistent: read back from the file, and kept by a moved folder (its inode)
	workspace_ids_reset()
	ws3, co3 := workspace_ids_for(repo)
	testing.expect_value(t, ws3, ws1)
	testing.expect_value(t, co3, co1)
	moved := strings.concatenate({dir, "/repo-wt-moved"}, context.temp_allocator)
	os.rename(wt, moved)
	_, co4 := workspace_ids_for(moved)
	testing.expect_value(t, co4, co2)
	// working sets: the checkout's, whatever session is current; a subfolder inherits it
	s1 := working_set_for(repo)
	state.current_session = 99
	testing.expect(t, working_set_for(strings.concatenate({repo, "/src"}, context.temp_allocator)) == s1)
	testing.expect_value(t, s1.checkout, co1)
	ida, _ := opened(t, {path = strings.concatenate({repo, "/src/a.odin"}, context.temp_allocator), attach = true})
	idw, _ := opened(t, {path = strings.concatenate({moved, "/src/a.odin"}, context.temp_allocator), attach = true})
	testing.expect_value(t, working_set_add_doc(s1, Doc_Id(ida)), "")
	testing.expect_value(t, working_set_add_doc(s1, Doc_Id(idw)), "checkout mismatch: the file is in another checkout of this repository")
	testing.expect_value(t, len(s1.docs), 1)
	testing.expect_value(t, row_of(ida).checkout, u64(co1))
	// a standalone folder, promoted when it becomes a repository: its documents stay
	loose := strings.concatenate({dir, "/loose"}, context.temp_allocator)
	tk_write(strings.concatenate({loose, "/n.txt"}, context.temp_allocator), "n\n")
	s2 := working_set_for(loose)
	testing.expect(t, s2.standalone && s2.checkout != 0)
	idn, _ := opened(t, {path = strings.concatenate({loose, "/n.txt"}, context.temp_allocator), attach = true})
	testing.expect_value(t, working_set_add_doc(s2, Doc_Id(idn)), "")
	testing.expect_value(t, working_set_add_doc(s2, Doc_Id(ida)), "checkout mismatch: the file is not in this folder")
	testing.expect(t, !working_set_promote(s2)) // no repository yet
	git_init(t, loose)
	testing.expect(t, working_set_promote(s2))
	testing.expect(t, !s2.standalone)
	testing.expect_value(t, len(s2.docs), 1)
	testing.expect_value(t, s2.docs[0], Doc_Id(idn))
	testing.expect_value(t, doc_find(Doc_Id(idn)).key.checkout, u64(s2.checkout))
	testing.expect_value(t, len(working_set_mismatches(s2)), 0)
	testing.expect(t, working_set_for(loose) == s2)
}

@(private = "file")
JOB_NOTE :: `---
type: job
id: 0a1b2c
enabled: true
schedule: manual
folder: ~/work/api
for_project: ~/work/api
access: read
---
# Nightly check

## Prompt
Check the build.
`

@(test)
doc_job_owner_is_not_its_run_target :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	tk_home_keep(t)
	home := os.get_env("HOME", context.temp_allocator)
	web := strings.concatenate({home, "/work/web"}, context.temp_allocator)
	append(&state.projects, Project{id = 1, group = .Projects, cwd = strings.clone(web)})
	before := job_parse(JOB_NOTE, "/n/jobs/nightly.md", context.temp_allocator)
	for value in ([]string{"chats", "none", "~/work/web", ""}) {
		out, err := job_owner_reassign(JOB_NOTE, value)
		testing.expectf(t, err == "", "%s: %s", value, err)
		after := job_parse(out, "/n/jobs/nightly.md", context.temp_allocator)
		testing.expect_value(t, after.err, "")
		testing.expect_value(t, after.folder, before.folder) // the run target stays
		testing.expect_value(t, after.id, before.id) // so does every run's run_dir (job_data_dir)
		testing.expect_value(t, job_data_dir(after.id), job_data_dir(before.id))
		want := value == "~/work/web" ? "~/work/web" : value
		testing.expectf(t, strings.contains(out, fmt.tprintf("for_project: %s", want)) || (value == "" && !strings.contains(out, "for_project:")), "%s:\n%s", value, out)
	}
	_, err := job_owner_reassign(JOB_NOTE, "~/no/such/project")
	testing.expect(t, err != "")
}

// The core's own batch from the file (a reload, a clean document following its file) reaches a
// view as a doc.patch that says the document is saved at that revision: never as unsaved core
// text (a view that took it so would refuse the next change on disk as a conflict). An edit's
// patch says unsaved, as before.
@(test)
doc_patch_from_disk_says_saved :: proc(t: ^testing.T) {
	dir, a := doc_env(t)
	context.allocator = a
	@(static) seen: [dynamic]Doc_Patch_Msg
	clear(&seen)
	saved_hook := doc_patch_hook
	defer doc_patch_hook = saved_hook
	doc_patch_hook = proc(d: ^Doc, b: ^Doc_Batch) {
		m, ok := doc_patch_parse(doc_patch_json(d, b))
		if ok do append(&seen, m)
	}
	f := strings.concatenate({dir, "/f.md"}, context.temp_allocator)
	tk_write(f, "one\n")
	id, _ := opened(t, {path = f, attach = true})
	d := doc_find(Doc_Id(id))
	if !testing.expect(t, d != nil) do return
	// an edit: unsaved
	testing.expect(t, edit(id, d.rev, `{"at":0,"del":0,"ins":"x"}`).ok)
	if testing.expect_value(t, len(seen), 1) do testing.expect(t, seen[0].dirty && seen[0].saved_rev < seen[0].rev, "an edit's patch: unsaved")
	// a reload (confirmed: the edit is unsaved): the file's text, saved at its revision
	rr := run_command(Doc_Reload{doc_id = id}, DOC_UI)
	rr = run_command(Doc_Reload{doc_id = id, confirm = rr.confirm_token}, DOC_UI)
	testing.expectf(t, rr.ok, "%v", rr)
	if testing.expect_value(t, len(seen), 2) do testing.expectf(t, !seen[1].dirty && seen[1].saved_rev == seen[1].rev && seen[1].rev == d.rev, "a reload's patch: saved (%v)", seen[1])
	testing.expect(t, !doc_dirty(d), "clean after the reload")
	// the file changes under a clean document: it follows, and says saved
	time.sleep(2 * time.Millisecond)
	tk_write(f, "two\n")
	testing.expect(t, doc_poll_disk(d), "followed the file")
	if testing.expect_value(t, len(seen), 3) do testing.expectf(t, !seen[2].dirty && seen[2].saved_rev == seen[2].rev && seen[2].rev == d.rev, "a follow's patch: saved (%v)", seen[2])
	testing.expect(t, !doc_dirty(d) && d.saved_rev == d.rev, "clean after following")
	// a refused replacement (not UTF-8) leaves the saved state as it was
	before_saved, before_base := d.saved_rev, d.saved_is_base
	ok, _ := doc_replace_text(d, "\xff\xfe", {kind = .Core, caller = {kind = .Internal}}, from_disk = true)
	testing.expect(t, !ok, "not UTF-8: refused")
	testing.expect(t, d.saved_rev == before_saved && d.saved_is_base == before_base, "refused: the saved state unchanged")
	delete(seen)
	seen = {}
}

// Even a writable bundle, opened through a link or with overwrite, is not
// a user file. An identically named file outside it remains editable.
@(test)
doc_bundle_readonly :: proc(t: ^testing.T) {
	dir, a := doc_env(t)
	context.allocator = a
	source := fmt.tprintf("%s/Deckhand-preview.app/Contents/Resources/pi/prompts/review.md", dir)
	alias := fmt.tprintf("%s/link.md", dir)
	assert(tk_write(source, "original"))
	posix.symlink(strings.clone_to_cstring(source, context.temp_allocator), strings.clone_to_cstring(alias, context.temp_allocator))
	for path in ([]string{alias, source}) {
		id, _ := opened(t, {path = path, attach = true})
		testing.expect(t, !edit(id, 0, `{"at":0,"del":0,"ins":"x"}`).ok)
		r := run_command(Doc_Save{doc_id = id, overwrite_disk = "missing"}, DOC_UI)
		testing.expectf(t, !r.ok && strings.contains(r.error, "read-only"), "%v", r)
	}
	data, _ := os.read_entire_file_from_path(source, context.temp_allocator)
	testing.expect_value(t, string(data), "original")
	// Re-resolve on save too: a parent may become a link after opening.
	staged := fmt.tprintf("%s/staged", dir)
	staged_file := fmt.tprintf("%s/review.md", staged)
	assert(tk_write(staged_file, "original"))
	staged_id, _ := opened(t, {path = staged_file, attach = true})
	testing.expect(t, edit(staged_id, 0, `{"at":0,"del":0,"ins":"x"}`).ok)
	assert(os.rename(staged, fmt.tprintf("%s/old", dir)) == nil)
	posix.symlink(strings.clone_to_cstring(strings.trim_suffix(source, "/review.md"), context.temp_allocator), strings.clone_to_cstring(staged, context.temp_allocator))
	r := run_command(Doc_Save{doc_id = staged_id}, DOC_UI)
	testing.expect(t, !r.ok && strings.contains(r.error, "read-only") && doc_dirty(doc_find(Doc_Id(staged_id))))
	user := fmt.tprintf("%s/prompts/review.md", dir)
	assert(tk_write(user, "original"))
	id, _ := opened(t, {path = user, attach = true})
	testing.expect(t, edit(id, 0, `{"at":0,"del":0,"ins":"x"}`).ok)
	testing.expect(t, run_command(Doc_Save{doc_id = id}, DOC_UI).ok)
}
