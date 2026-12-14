package core

// The documents' crash-recovery journal (docs/programmable-ide/W01-ARCHITECTURE.md §6.6): a dirty
// document's text survives a crash of the window or the core. One file per document in
// <data_dir>/recovery/ (0700; files 0600, opened O_NOFOLLOW|O_CLOEXEC), separate from
// workspace.json, named <file id>-<its own id>.djr (doc_journal_id, then a time and a counter of
// this run): a journal is never written over, so the same file opened again after a crash gets a
// journal of its own and the crash's stays as it was until it is restored or discarded:
//
//   {"v":1,"path":…,"dev":…,"ino":…,"base_sha256":…,"base_size":…,"created":…}
//   {"snap":"<text>","rev":R,"crc":C}
//   {"rev":R,"ops":[[at,del,"ins"],…],"crc":C}
//   …
//
// C is the CRC-32 of the record's line before `,"crc":`. A torn last record (a bad CRC) is
// ignored, and so is everything after it. A journal starts with a snapshot of the whole text, so
// recovering never needs the original file (which may have changed since). It is compacted to one
// snapshot past JOURNAL_RECORDS_MAX records or JOURNAL_COMPACT_BYTES.
//
// Written after JOURNAL_IDLE without a batch, synced at most every JOURNAL_SYNC_EVERY; flushed and
// synced at once on a core handover, at quit and when the last attachment goes. Never journaled:
// a credential or other sensitive file (doc_journal_sensitive), a read-only document, one over
// JOURNAL_DOC_MAX; nothing past JOURNAL_TOTAL_MAX in all (orphaned journals no one can recover any
// more are evicted first, oldest first, never one listed in State.docs_recoverable; then the
// document is Off_Storage and editing goes on). Deleted when the document is saved, closed with
// discard, or recovered or discarded (doc_recover). An orphaned journal is kept JOURNAL_RETENTION.
//
// At start the journals are listed in State.docs_recoverable (doc_journal_scan): Restore when the
// file on disk is still the journal's base; when it changed (diverged: checked again at restore,
// on the disk and on the live document's base), restoring opens the document dirty with a
// conflict, so saving needs an explicit Overwrite: the original is never written by recovery. A recovered mod override (a ui/ Lua file) opens dirty and is not loaded
// until the user saves it.

import "core:encoding/json"
import "core:fmt"
import "core:hash"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strconv"
import "core:strings"
import "core:sys/posix"
import "core:time"
import jg "../jsonguard"

JOURNAL_DOC_MAX :: 8 << 20
JOURNAL_TOTAL_MAX :: 64 << 20
JOURNAL_RECORDS_MAX :: 512
JOURNAL_COMPACT_BYTES :: 1 << 20
JOURNAL_IDLE :: 500 * time.Millisecond
JOURNAL_SYNC_EVERY :: 2 * time.Second
JOURNAL_RETENTION :: 14 * 24 * 3600 // seconds
JOURNAL_EXT :: ".djr"

// A journal found at start (State.docs_recoverable).
Doc_Recoverable :: struct {
	journal_id:   string,
	path:         string,
	rev:          u64,
	created:      i64, // Unix seconds
	bytes:        i64, // the recovered text's size
	diverged:     bool, // the file on disk is not the journal's base any more: Compare, never written
	missing:      bool, // the file is gone
	mod_override: bool, // a mod's ui/ Lua file: opens dirty, not loaded until saved
}

@(private = "file")
Journal_Meta :: struct {
	name:    string, // its file (owned)
	records: int,
	bytes:   int,
	synced:  bool,
}

@(private = "file")
journal_meta: map[Doc_Id]Journal_Meta

@(private = "file")
journal_total: i64 // bytes of every journal file, as last listed plus what was written since

@(private = "file")
journal_seq: u64 // this run's journals, counted (their names)

doc_journal_dir :: proc() -> string {
	d := data_dir(context.temp_allocator)
	return d != "" ? strings.concatenate({d, "/recovery"}, context.temp_allocator) : ""
}

// The folder, made 0700 when missing; "" when it cannot be used (not a real folder of ours).
@(private = "file")
journal_dir_ready :: proc() -> string {
	dir := doc_journal_dir()
	if dir == "" do return ""
	c := strings.clone_to_cstring(dir, context.temp_allocator)
	sb: posix.stat_t
	if posix.lstat(c, &sb) != .OK {
		parent := filepath.dir(dir)
		if !os.is_dir(parent) do if os.make_directory_all(parent) != nil do return ""
		if posix.mkdir(c, {.IRUSR, .IWUSR, .IXUSR}) != .OK do return ""
		if posix.lstat(c, &sb) != .OK do return ""
	}
	if !posix.S_ISDIR(sb.st_mode) || sb.st_uid != posix.getuid() do return "" // a link or another's: never
	if u32(transmute(posix._mode_t)sb.st_mode) & 0o777 != 0o700 do posix.chmod(c, {.IRUSR, .IWUSR, .IXUSR})
	return dir
}

// A file's id, the start of its journals' names: the first 16 hex digits of sha256(path ‖ dev ‖ ino).
doc_journal_id :: proc(path: string, dev, ino: u64) -> string {
	s := fmt.tprintf("%s\x00%d\x00%d", path, dev, ino)
	return doc_hash_hex(doc_hash_bytes(transmute([]u8)s))[:16]
}

// Whether a file's text must never be written to the journal.
doc_journal_sensitive :: proc(path: string) -> bool {
	if settings_credential(path) || show_secret(path) do return true
	base := strings.to_lower(filepath.base(path), context.temp_allocator)
	if base == ".env" || strings.has_prefix(base, ".env.") do return true
	if strings.has_prefix(base, "id_") do return true
	if strings.contains(base, ".keychain") do return true
	if p := agy_profiles_root(); p != "" && within(path, p) do return true
	// Deckhand's own files that hold tokens (control tokens, web pairings, push keys, sign-ins)
	if d := data_dir(context.temp_allocator); d != "" && within(path, d) {
		for w in ([]string{"token", "secret", "credential", "auth", "pair", "push", "vapid", "key"}) do if strings.contains(base, w) do return true
		if within(path, strings.concatenate({d, "/recovery"}, context.temp_allocator)) do return true
	}
	return false
}

doc_recovery_class :: proc(path: string, size: int, readonly: bool) -> Doc_Recovery {
	if readonly do return .Excluded_Readonly
	if doc_journal_sensitive(path) do return .Excluded_Sensitive
	if size > JOURNAL_DOC_MAX do return .Excluded_Size
	return .Eligible
}

// A mod's UI override (a Lua file under a ui/ folder).
@(private = "file")
journal_mod_override :: proc(path: string) -> bool {
	return strings.has_suffix(path, ".lua") && strings.contains(path, "/ui/")
}

// ---- writing ----

@(private = "file")
journal_record :: proc(b: ^strings.Builder, body: string) {
	crc := hash.crc32(transmute([]u8)body)
	strings.write_string(b, body)
	fmt.sbprintf(b, `,"crc":%d}}`, crc)
	strings.write_byte(b, '\n')
}

@(private = "file")
journal_ops_record :: proc(b: ^strings.Builder, batch: Doc_Batch) {
	r := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&r, `{{"rev":%d,"ops":[`, batch.rev)
	for o, i in batch.ops {
		if i > 0 do strings.write_byte(&r, ',')
		fmt.sbprintf(&r, "[%d,%d,", o.at, o.del)
		json_quote(&r, o.ins)
		strings.write_byte(&r, ']')
	}
	strings.write_byte(&r, ']')
	journal_record(b, strings.to_string(r))
}

@(private = "file")
journal_snapshot :: proc(d: ^Doc) -> string {
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"v":1,"path":`)
	json_quote(&b, d.key.path)
	fmt.sbprintf(&b, `,"dev":%d,"ino":%d,"base_sha256":"%s","base_size":%d,"created":%d}}`, d.key.dev, d.key.ino, doc_hash_hex(d.base.hash), d.base.size, time.now()._nsec / 1e9)
	strings.write_byte(&b, '\n')
	r := strings.builder_make(context.temp_allocator)
	strings.write_string(&r, `{"snap":`)
	json_quote(&r, tb_text(&d.buf, context.temp_allocator))
	fmt.sbprintf(&r, `,"rev":%d`, d.rev)
	journal_record(&b, strings.to_string(r))
	return strings.to_string(b)
}

// Writes text to the file (create: a new file through a temporary one and a rename, so a reader
// never sees half a snapshot; else appended). sync: fsync before returning.
@(private = "file")
journal_write :: proc(path, text: string, create, sync: bool) -> bool {
	target := path
	if create do target = fmt.tprintf("%s.tmp-%d", path, os.get_pid())
	ct := strings.clone_to_cstring(target, context.temp_allocator)
	if create do posix.unlink(ct)
	flags: posix.O_Flags = create ? {.WRONLY, .CREAT, .EXCL, .NOFOLLOW, .CLOEXEC} : {.WRONLY, .APPEND, .NOFOLLOW, .CLOEXEC}
	fd := posix.open(ct, flags, {.IRUSR, .IWUSR})
	if fd < 0 do return false
	ok := true
	rest := transmute([]u8)text
	for len(rest) > 0 {
		n := posix.write(fd, raw_data(rest), len(rest))
		if n < 0 && posix.errno() == .EINTR do continue
		if n <= 0 {
			ok = false
			break
		}
		rest = rest[n:]
	}
	if ok && (sync || create) do ok = posix.fsync(fd) == .OK
	posix.close(fd)
	if create {
		if ok do ok = posix.rename(ct, strings.clone_to_cstring(path, context.temp_allocator)) == 0
		if !ok do posix.unlink(ct)
	}
	return ok
}

// Writes what the document did since its journal's last record: after JOURNAL_IDLE (now: force).
doc_journal_flush :: proc(d: ^Doc, force: bool) {
	if d.recovery != .Eligible {
		d.journal_dirty = false
		return
	}
	if tb_len(&d.buf) > JOURNAL_DOC_MAX {
		d.recovery = .Excluded_Size
		d.journal_dirty = false
		doc_journal_drop(d)
		return
	}
	meta, has := &journal_meta[d.id]
	if !d.journal_dirty {
		// nothing new; a force syncs what was appended unsynced
		if force && has && !meta.synced {
			journal_write(meta.name, "", false, true)
			meta.synced = true
		}
		return
	}
	now := time.tick_now()
	if !force && time.tick_diff(d.journal_last, now) < JOURNAL_IDLE do return
	if !doc_dirty(d) {
		d.journal_dirty = false
		return
	}
	dir := journal_dir_ready()
	if dir == "" {
		doc_journal_off_storage(d)
		return
	}
	sync := force || d.journal_synced == {} || time.tick_diff(d.journal_synced, now) >= JOURNAL_SYNC_EVERY
	from, reaches := 0, false
	if has && d.journal_rev > 0 && len(d.history) > 0 && d.journal_rev + 1 >= d.history[0].rev {
		from, reaches = int(d.journal_rev + 1 - d.history[0].rev), true
	}
	compact := !has || !reaches || meta.records >= JOURNAL_RECORDS_MAX || meta.bytes >= JOURNAL_COMPACT_BYTES
	text: string
	if compact {
		text = journal_snapshot(d)
	} else {
		b := strings.builder_make(context.temp_allocator)
		for i in from ..< len(d.history) do journal_ops_record(&b, d.history[i])
		text = strings.to_string(b)
	}
	old := has ? i64(meta.bytes) : 0
	grow := compact ? i64(len(text)) - old : i64(len(text))
	if journal_total + grow > JOURNAL_TOTAL_MAX do journal_evict(journal_total + grow - JOURNAL_TOTAL_MAX)
	if journal_total + grow > JOURNAL_TOTAL_MAX {
		doc_journal_off_storage(d)
		return
	}
	if !has do journal_seq += 1
	name := has ? meta.name : fmt.aprintf("%s/%s-%x-%d%s", dir, doc_journal_id(d.key.path, d.key.dev, d.key.ino), time.now()._nsec, journal_seq, JOURNAL_EXT)
	if !journal_write(name, text, compact, sync) {
		if !has do delete(name)
		doc_journal_off_storage(d)
		return
	}
	journal_total += grow
	if !has {
		journal_meta[d.id] = {name = name}
		meta = &journal_meta[d.id]
	}
	if compact {
		meta.records, meta.bytes = 1, len(text)
	} else {
		meta.records += len(d.history) - from
		meta.bytes += len(text)
	}
	meta.synced = sync
	if sync do d.journal_synced = now
	d.journal_rev = d.rev
	d.journal_dirty = false
}

@(private = "file")
doc_journal_off_storage :: proc(d: ^Doc) {
	if d.recovery != .Off_Storage do log_ln("Deckhand: no room for the recovery copy of", d.key.path, "(editing goes on; save to keep it)")
	doc_journal_drop(d)
	d.recovery = .Off_Storage
	d.journal_dirty = false
}

// Deletes the document's journal (saved, discarded).
doc_journal_drop :: proc(d: ^Doc) {
	if meta, has := journal_meta[d.id]; has {
		posix.unlink(strings.clone_to_cstring(meta.name, context.temp_allocator))
		journal_total = max(0, journal_total - i64(meta.bytes))
		delete(meta.name)
		delete_key(&journal_meta, d.id)
	}
	d.journal_rev = 0
	d.journal_dirty = false
}

// The journals' bookkeeping forgotten, their files left (doc_service_reset: as after a crash).
doc_journal_forget :: proc() {
	for _, m in journal_meta do delete(m.name)
	clear(&journal_meta)
	journal_total = 0
}

// Orphaned journals (no live document, not listed to recover) deleted, oldest first, until need
// bytes are free.
@(private = "file")
journal_evict :: proc(need: i64) {
	dir := doc_journal_dir()
	if dir == "" do return
	entries, err := os.read_all_directory_by_path(dir, context.temp_allocator)
	if err != nil do return
	live := make(map[string]bool, context.temp_allocator)
	for _, m in journal_meta do live[filepath.base(m.name)] = true
	for r in state.docs_recoverable do live[strings.concatenate({r.journal_id, JOURNAL_EXT}, context.temp_allocator)] = true
	slice.sort_by(entries, proc(a, b: os.File_Info) -> bool {return time.diff(a.modification_time, b.modification_time) > 0})
	freed: i64
	for e in entries {
		if freed >= need do break
		if !strings.has_suffix(e.name, JOURNAL_EXT) || live[e.name] do continue
		if posix.unlink(strings.clone_to_cstring(e.fullpath, context.temp_allocator)) == .OK {
			freed += e.size
			journal_total = max(0, journal_total - e.size)
		}
	}
}

// ---- reading ----

@(private = "file")
Journal_Header :: struct {
	v:           int,
	path:        string,
	dev:         u64,
	ino:         u64,
	base_sha256: string,
	base_size:   i64,
	created:     i64,
}

// A journal's header and the text it recovers (temp). ok false: not a journal (no header).
doc_journal_read :: proc(file: string) -> (hdr: Journal_Header, text: string, rev: u64, ok: bool) {
	fd := posix.open(strings.clone_to_cstring(file, context.temp_allocator), {.NOFOLLOW, .CLOEXEC, .NONBLOCK})
	if fd < 0 do return
	sb: posix.stat_t
	if posix.fstat(fd, &sb) != .OK || !posix.S_ISREG(sb.st_mode) || i64(sb.st_size) > 4 * JOURNAL_TOTAL_MAX {
		posix.close(fd)
		return
	}
	data := make([]u8, int(sb.st_size), context.temp_allocator)
	got := 0
	for got < len(data) {
		rem := len(data) - got
		n := posix.read(fd, &data[got], uint(rem))
		if n < 0 && posix.errno() == .EINTR do continue
		if n <= 0 do break
		got += n
	}
	posix.close(fd)
	lines := strings.split_lines(string(data[:got]), context.temp_allocator)
	if len(lines) == 0 || jg.unmarshal_string(lines[0], &hdr, .JSON, context.temp_allocator) != nil || hdr.v != 1 || hdr.path == "" do return
	buf: Text_Buffer
	tb_init(&buf, nil)
	defer tb_destroy(&buf)
	for line in lines[1:] {
		i := strings.last_index(line, `,"crc":`)
		if i < 0 || !strings.has_suffix(line, "}") do break
		crc, cok := strconv.parse_u64(line[i + len(`,"crc":`):len(line) - 1])
		body := line[:i]
		if !cok || u32(crc) != hash.crc32(transmute([]u8)body) do break // torn: this one and what follows are ignored
		v, perr := jg.parse_string(strings.concatenate({body, "}"}, context.temp_allocator), .JSON, true, context.temp_allocator)
		if perr != nil do break
		o, is := v.(json.Object)
		if !is do break
		r, _ := o["rev"].(json.Integer)
		if s, snap := o["snap"].(json.String); snap {
			tb_destroy(&buf)
			tb_init(&buf, slice.clone(transmute([]u8)string(s)))
		} else {
			arr, _ := o["ops"].(json.Array)
			ops := make([]Doc_Op, len(arr), context.temp_allocator)
			for x, k in arr {
				t, _ := x.(json.Array)
				if len(t) != 3 do return hdr, "", 0, false
				at, _ := t[0].(json.Integer)
				del, _ := t[1].(json.Integer)
				ins, _ := t[2].(json.String)
				ops[k] = {at = int(at), del = int(del), ins = string(ins)}
			}
			if doc_ops_validate(&buf, ops) != "" do break
			doc_ops_apply(&buf, ops)
		}
		rev = u64(r)
		ok = true
	}
	if !ok do return
	return hdr, tb_text(&buf, context.temp_allocator), rev, true
}

// The recovered text of a document's recovery copy (temp): its own journal, else the newest one
// of its file found at start (State.docs_recoverable).
doc_journal_text_of_doc :: proc(d: ^Doc) -> (string, bool) {
	if meta, has := journal_meta[d.id]; has {
		_, text, _, ok := doc_journal_read(meta.name)
		return text, ok
	}
	dir := doc_journal_dir()
	if dir == "" do return "", false
	best := -1
	for r, i in state.docs_recoverable do if r.path == d.key.path && (best < 0 || r.created >= state.docs_recoverable[best].created) do best = i
	if best < 0 do return "", false
	_, text, _, ok := doc_journal_read(strings.concatenate({dir, "/", state.docs_recoverable[best].journal_id, JOURNAL_EXT}, context.temp_allocator))
	return text, ok
}

// Whether the file at path is not the journal's base now (read now, never as listed at start);
// missing: it is gone.
@(private = "file")
journal_diverged :: proc(hdr: Journal_Header, path: string) -> (diverged, missing: bool) {
	if kind, _ := path_stat(path); kind == .Missing do return true, true
	_, base, refused := doc_disk_read(path, context.temp_allocator)
	return refused != "" || doc_hash_hex(base.hash) != hdr.base_sha256, false
}

doc_recoverable_clear :: proc() {
	for r in state.docs_recoverable {
		delete(r.journal_id)
		delete(r.path)
	}
	clear(&state.docs_recoverable)
}

// Lists the journals in State.docs_recoverable (at start, before any document opens): deletes
// unreadable ones and orphans past JOURNAL_RETENTION; skips live documents' own.
doc_journal_scan :: proc() {
	doc_recoverable_clear()
	journal_total = 0
	dir := doc_journal_dir()
	if dir == "" || !os.is_dir(dir) do return
	entries, err := os.read_all_directory_by_path(dir, context.temp_allocator)
	if err != nil do return
	live := make(map[string]bool, context.temp_allocator)
	for _, m in journal_meta do live[filepath.base(m.name)] = true
	now := time.now()._nsec / 1e9
	for e in entries {
		if !strings.has_suffix(e.name, JOURNAL_EXT) do continue
		journal_total += e.size
		if live[e.name] do continue
		hdr, text, rev, ok := doc_journal_read(e.fullpath)
		mtime := time.to_unix_seconds(e.modification_time)
		if !ok || (now - max(hdr.created, mtime) > JOURNAL_RETENTION) {
			if posix.unlink(strings.clone_to_cstring(e.fullpath, context.temp_allocator)) == .OK do journal_total -= e.size
			continue
		}
		row := Doc_Recoverable{journal_id = strings.clone(strings.trim_suffix(e.name, JOURNAL_EXT)), path = strings.clone(hdr.path), rev = rev, created = hdr.created, bytes = i64(len(text)), mod_override = journal_mod_override(hdr.path)}
		row.diverged, row.missing = journal_diverged(hdr, hdr.path)
		if row.missing do row.diverged = false
		append(&state.docs_recoverable, row)
	}
}

// doc_recover: restore (the document opens with the journal's text, dirty; an original that is not
// the journal's base now, on disk or as the live document's base, gets a conflict, never written),
// discard (the journal goes) or compare (the journal's text and the disk's). Only within the
// caller's reach (doc_path_for), as doc_open.
doc_recover_apply :: proc(c: Doc_Recover, caller: Caller) -> (r: Result, changed: bool) {
	idx := -1
	for x, i in state.docs_recoverable do if x.journal_id == c.journal_id {idx = i; break}
	if idx < 0 do return fail("no such recovery copy"), false
	row := state.docs_recoverable[idx]
	if _, perr := doc_path_for(row.path, caller); perr != "" do return fail(perr), false
	file := strings.concatenate({doc_journal_dir(), "/", row.journal_id, JOURNAL_EXT}, context.temp_allocator)
	remove :: proc(idx: int, file: string) {
		posix.unlink(strings.clone_to_cstring(file, context.temp_allocator))
		x := state.docs_recoverable[idx]
		delete(x.journal_id)
		delete(x.path)
		ordered_remove(&state.docs_recoverable, idx)
	}
	switch c.action {
	case "discard":
		remove(idx, file)
		return {ok = true}, true
	case "compare":
		hdr, text, _, ok := doc_journal_read(file)
		if !ok do return fail("the recovery copy cannot be read"), false
		diverged, missing := journal_diverged(hdr, row.path)
		if missing do diverged = false
		disk := ""
		if data, _, refused := doc_disk_read(row.path, context.temp_allocator); refused == "" do disk = string(data)
		b := strings.builder_make()
		strings.write_string(&b, `{"text":`)
		json_quote(&b, text[:min(len(text), DOC_COMPARE_MAX)])
		strings.write_string(&b, `,"disk":`)
		json_quote(&b, disk[:min(len(disk), DOC_COMPARE_MAX)])
		fmt.sbprintf(&b, `,"diverged":%v,"missing":%v}}`, diverged, missing)
		return {ok = true, data = strings.to_string(b)}, false
	case "restore":
		hdr, text, _, ok := doc_journal_read(file)
		if !ok do return fail("the recovery copy cannot be read"), false
		diverged, missing := journal_diverged(hdr, row.path)
		if missing do return fail("the file is gone: compare, and save its text elsewhere"), false
		d, why := doc_open_path(row.path, doc_client_of(caller))
		if why != "" do return fail(why), false
		if doc_dirty(d) do return fail("the file is open with unsaved changes: compare first"), true
		// the disk now, and the base the document stands on (open already: maybe older or newer)
		diverged = diverged || doc_hash_hex(d.base.hash) != hdr.base_sha256
		disk := d.base
		if _, now, refused := doc_disk_read(row.path, context.temp_allocator); refused == "" do disk = now
		if rok, rerr := doc_replace_text(d, text, {kind = .Core, caller = {kind = .Internal}}); !rok do return fail(fmt.tprintf("not restored (the recovery copy is kept): %s", rerr)), true
		// the disk moved on since the journal's base: saving needs an explicit Overwrite
		if diverged do d.conflict = Doc_Conflict{disk = disk, detected_ts = time.now()._nsec}
		// its own journal first (a new file), then the crash's goes
		d.journal_dirty = d.recovery == .Eligible && doc_dirty(d)
		doc_journal_flush(d, true)
		remove(idx, file)
		doc_rows_sync()
		return {ok = true, data = fmt.aprintf(`{{"doc_id":%d,"rev":%d,"diverged":%v,"mod_override":%v}}`, d.id, d.rev, diverged, row.mod_override)}, true
	}
	return fail("action: restore, discard or compare"), false
}
