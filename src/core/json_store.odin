package core

// Deckhand's own small JSON files (machines.json, web-devices.json, update.json, ...) as typed
// structs: json.marshal of the struct out, jg.unmarshal back in (fields by name or `json:` tag,
// unknown keys skipped). A list whose entries may go bad one at a time is read as []json.Value and
// each entry decoded with json_store_entry, so one bad entry is skipped rather than the file; the
// caller says so with json_store_skipped (an entry dropped on purpose is not "skipped").
//
// Written through a 0600 temp file beside the file (O_EXCL, O_NOFOLLOW), fsync'd and renamed over
// it: a crash leaves the old file or the new one. A file that is there but could not be read is
// never overwritten: the first save after moves it to <name>.unreadable-<unix seconds>. One with
// entries skipped is copied there first (its good entries are in use). A crashed save's temp file
// is removed at the next load (each store loads once, before it saves).

import "base:runtime"
import "core:crypto"
import "core:encoding/hex"
import "core:encoding/json"
import "core:fmt"
import "core:mem/virtual"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:time"
import jg "../jsonguard"

Json_Load :: enum u8 {
	Ok,
	Missing, // no file: the store starts empty
	Unreadable, // there but not readable as the struct: empty, and kept (above)
}

@(private = "package")
Json_Read_Error :: enum u8 {None, IO, Too_Large}

@(private = "file")
Json_Aside :: enum u8 {
	Copy, // entries skipped: copied aside at the next save
	Move, // unreadable: moved aside at the next save
}

@(private = "file")
store: struct {
	mu:    sync.Mutex,
	aside: map[string]Json_Aside, // paths (heap)
}

// Reads path into v: a regular file (nofollow: never one through a link) of at most max_bytes,
// holding a JSON object. Fields absent from the file keep the values v had; on .Unreadable v is
// back to those. Strings in allocator. A caller supplying read_error refuses writes itself
// on I/O or size errors. Only a file read in full but not decoded is then marked for moving.
// sweep = false: a reader that is not the file's writer leaves its stale temp files alone.
json_store_load :: proc(path: string, v: ^$T, max_bytes: int, nofollow := false, allocator := context.allocator, read_error: ^Json_Read_Error = nil, sweep := true) -> Json_Load {
	if sweep do json_store_sweep(path)
	text, got, too_large := json_store_read(path, max_bytes, nofollow)
	if read_error != nil {
		read_error^ = .None
		if got == .Unreadable {
			read_error^ = too_large ? .Too_Large : .IO
			return .Unreadable
		}
	}
	if got == .Ok {
		before := v^
		if json_store_decode(text, v, allocator) do return .Ok
		v^ = before
		got = .Unreadable
	}
	if got == .Unreadable do json_store_mark(path, .Move)
	return got
}

// An entry of path could not be read, or held a corrupt value: the next save keeps a copy of the
// file as it is. "" (text not from a file): nothing.
json_store_skipped :: proc(path: string) {json_store_mark(path, .Copy)}

// path parsed but cannot be used (a key that is no key): the next save moves it aside.
json_store_unusable :: proc(path: string) {json_store_mark(path, .Move)}

// Removes <path>.tmp-<16 hex> (json_store_write's names) left by a save that never finished: only
// ones over JSON_STORE_TEMP_STALE old, as another process (the window, the core) may be saving now.
JSON_STORE_TEMP_STALE :: 60 * time.Second

@(private = "file")
json_store_sweep :: proc(path: string) {
	if path == "" do return
	dir, base := filepath.split(path)
	f, err := os.open(fio(dir))
	if err != nil do return
	defer os.close(f)
	infos, _ := os.read_dir(f, -1, context.temp_allocator)
	prefix := strings.concatenate({base, ".tmp-"}, context.temp_allocator)
	next: for fi in infos {
		if !strings.has_prefix(fi.name, prefix) || len(fi.name) != len(prefix) + 16 do continue
		for c in transmute([]u8)fi.name[len(prefix):] do if !(c >= '0' && c <= '9' || c >= 'a' && c <= 'f') do continue next
		if time.since(fi.modification_time) <= JSON_STORE_TEMP_STALE do continue
		posix.unlink(fio_c(strings.clone_to_cstring(fi.fullpath, context.temp_allocator)))
	}
}

@(private = "file")
json_store_mark :: proc(path: string, kind: Json_Aside) {
	if path == "" do return
	sync.guard(&store.mu)
	if store.aside == nil do store.aside = make(map[string]Json_Aside, runtime.heap_allocator())
	old, had := store.aside[path]
	if had && old >= kind do return
	if kind == .Move do log_ln("Deckhand: could not read", path, "(kept: moved aside at the next save)")
	else do log_ln("Deckhand: skipped entries of", path, "that could not be read (kept: copied aside at the next save)")
	if !had do store.aside[strings.clone(path, runtime.heap_allocator())] = kind
	else do store.aside[path] = kind
}

// The file's text (temp allocator), load status and whether it exceeded max_bytes.
@(private = "file")
json_store_read :: proc(path: string, max_bytes: int, nofollow: bool) -> (string, Json_Load, bool) {
	if path == "" do return "", .Missing, false
	flags := posix.O_Flags{.CLOEXEC, .NONBLOCK}
	if nofollow do flags += {.NOFOLLOW}
	fd := posix.open(fio_c(strings.clone_to_cstring(path, context.temp_allocator)), flags)
	if fd < 0 do return "", posix.errno() == .ENOENT ? .Missing : .Unreadable, false
	defer posix.close(fd)
	st: posix.stat_t
	if posix.fstat(fd, &st) != .OK || !posix.S_ISREG(st.st_mode) do return "", .Unreadable, false
	if int(st.st_size) > max_bytes do return "", .Unreadable, true
	buf := make([]u8, max_bytes + 1, context.temp_allocator)
	got := 0
	for got < len(buf) {
		room := len(buf) - got
		n := posix.read(fd, &buf[got], uint(room))
		if n < 0 && posix.errno() == .EINTR do continue
		if n < 0 do return "", .Unreadable, false
		if n == 0 do break
		got += n
	}
	if got > max_bytes do return "", .Unreadable, true
	return string(buf[:got]), .Ok, false
}

// text as a T (strings in allocator); false: not one (v partly written).
json_store_decode :: proc(text: string, v: ^$T, allocator := context.allocator) -> bool {
	return jg.unmarshal_string(text, v, allocator = allocator) == nil
}

// One entry of a list read as []json.Value, as an E; false (e zeroed): not one.
json_store_entry :: proc(raw: json.Value, e: ^$E, allocator := context.allocator) -> bool {
	text, err := json.marshal(raw, {}, context.temp_allocator)
	if err == nil && json_store_decode(string(text), e, allocator) do return true
	e^ = {}
	return false
}

// v as the file's text (temp allocator): compact, one line, invalid UTF-8 as U+FFFD.
json_store_encode :: proc(v: $T) -> string {
	out, err := json.marshal(v, {}, context.temp_allocator)
	if err != nil do return ""
	// marshal writes an invalid byte as \xNN, which no JSON reader takes
	b := strings.builder_make(0, len(out) + 1, context.temp_allocator)
	for i := 0; i < len(out); i += 1 {
		if out[i] == '\\' && i + 1 < len(out) {
			if out[i + 1] == 'x' {
				strings.write_string(&b, `\ufffd`)
				i += 3
			} else {
				strings.write_bytes(&b, out[i:i + 2])
				i += 1
			}
			continue
		}
		strings.write_byte(&b, out[i])
	}
	strings.write_byte(&b, '\n')
	return strings.to_string(b)
}

// Writes v to path. "" = written, else why not.
json_store_save :: proc(path: string, v: $T) -> string {
	text := json_store_encode(v)
	if text == "" do return "could not encode it"
	return json_store_write(path, text)
}

// Writes text (json_store_encode's) to path (above). "" = written, else why not.
json_store_write :: proc(path, text: string) -> string {
	if path == "" do return "no path"
	when TEST_HOOKS do assert(!fsnap_reading, "the control plane's gather never writes (fsnap.odin)")
	if fsnap_reading do return "the control plane's gather never writes"
	if why := json_store_set_aside(path); why != "" do return why
	dir := filepath.dir(path)
	if !os.is_dir(fio(dir)) do if err := os.make_directory_all(fio(dir), {.Read_User, .Write_User, .Execute_User}); err != nil do return fmt.tprint(err)
	rnd: [8]u8
	crypto.rand_bytes(rnd[:])
	tmp := fmt.tprintf("%s.tmp-%s", path, hex.encode(rnd[:], context.temp_allocator))
	ctmp := strings.clone_to_cstring(tmp, context.temp_allocator)
	fd := posix.open(fio_c(ctmp), {.WRONLY, .CREAT, .EXCL, .NOFOLLOW, .CLOEXEC}, {.IRUSR, .IWUSR})
	if fd < 0 do return fmt.tprintf("cannot write %s", tmp)
	ok := true
	for rest := transmute([]u8)text; ok && len(rest) > 0; {
		n := posix.write(fd, raw_data(rest), uint(len(rest)))
		if n < 0 && posix.errno() == .EINTR do continue
		if n <= 0 do ok = false
		else do rest = rest[n:]
	}
	ok = ok && posix.fsync(fd) == .OK
	posix.close(fd)
	if !ok || posix.rename(fio_c(ctmp), strings.clone_to_cstring(path, context.temp_allocator)) != 0 {
		posix.unlink(fio_c(ctmp))
		return fmt.tprintf("cannot write %s", path)
	}
	return ""
}

// Moves or copies path aside as json_store_mark asked (once). "" = done or nothing to do.
@(private = "file")
json_store_set_aside :: proc(path: string) -> string {
	sync.guard(&store.mu)
	kind, marked := store.aside[path]
	if !marked do return ""
	cpath := strings.clone_to_cstring(path, context.temp_allocator)
	aside := fmt.tprintf("%s.unreadable-%d", path, time.to_unix_seconds(time.now()))
	for n := 2; os.exists(fio(aside)); n += 1 do aside = fmt.tprintf("%s.unreadable-%d-%d", path, time.to_unix_seconds(time.now()), n) // never over an earlier one
	caside := strings.clone_to_cstring(aside, context.temp_allocator)
	ok := true
	switch kind {
	case .Move:
		ok = posix.rename(fio_c(cpath), caside) == 0 || posix.errno() == .ENOENT
	case .Copy:
		data, err := os.read_entire_file(fio(path), context.temp_allocator)
		if err != nil {
			ok = !os.exists(fio(path))
			break
		}
		fd := posix.open(fio_c(caside), {.WRONLY, .CREAT, .EXCL, .NOFOLLOW, .CLOEXEC}, {.IRUSR, .IWUSR})
		ok = fd >= 0
		for rest := data; ok && len(rest) > 0; {
			n := posix.write(fd, raw_data(rest), uint(len(rest)))
			if n < 0 && posix.errno() == .EINTR do continue
			if n <= 0 do ok = false
			else do rest = rest[n:]
		}
		if fd >= 0 {
			ok = ok && posix.fsync(fd) == .OK
			posix.close(fd)
			if !ok do posix.unlink(fio_c(caside))
		}
	}
	if !ok do return fmt.tprintf("cannot keep a copy of %s before writing it", path)
	if os.exists(fio(aside)) do log_ln("Deckhand: kept", path, "as it was in", aside)
	key, _ := delete_key(&store.aside, path)
	delete(key, runtime.heap_allocator())
	return ""
}

// The cached proposal stores use the memory file guards, not the typed stores' recovery
// policy above. Missing or blank means empty; a bad file returns an error, never a move
// or copy on the next write. Each store holds its own lock and clones its own payload.
@(private = "package")
Proposal_Store_File :: struct {
	path:       string,
	exists:     bool,
	mtime_sec:  i64,
	mtime_nsec: i64,
	size:       i64,
}

@(private = "package")
Proposal_Store_Cache :: struct {
	valid:      bool,
	arena_init: bool,
	arena:      virtual.Arena,
	file:       Proposal_Store_File,
}

@(private = "package")
proposal_store_stat :: proc(path: string) -> (file: Proposal_Store_File, is_symlink: bool) {
	file.path = path
	file.exists, is_symlink, file.mtime_sec, file.mtime_nsec, file.size = file_stat_sig(path)
	return
}

@(private = "package")
proposal_store_cache_reset :: proc(cache: ^Proposal_Store_Cache, file: Proposal_Store_File) -> runtime.Allocator {
	if !cache.arena_init {
		_ = virtual.arena_init_growing(&cache.arena)
		cache.arena_init = true
	} else {
		virtual.arena_free_all(&cache.arena)
	}
	ca := virtual.arena_allocator(&cache.arena)
	cache.file = file
	cache.file.path = strings.clone(file.path, ca)
	return ca
}

@(private = "package")
proposal_store_read :: proc(path: string, $name: string, max_bytes: int) -> (root: json.Object, empty: bool, err: string) {
	raw, exists, rerr := memory_read_text_nofollow(path, context.temp_allocator)
	if rerr != "" do return nil, false, rerr
	if !exists || strings.trim_space(raw) == "" do return nil, true, ""
	if len(raw) > max_bytes do return nil, false, name + " exceeds max size"
	v, perr := jg.parse_string(raw, .JSON, false, context.temp_allocator)
	if perr != nil do return nil, false, name + " is corrupt JSON"
	ok: bool
	root, ok = v.(json.Object)
	if !ok do return nil, false, name + " root must be a JSON object"
	return root, false, ""
}

@(private = "package")
proposal_store_write :: proc(cache: ^Proposal_Store_Cache, real_dir, path, body: string) -> (ok: bool, err: string) {
	dest := fmt.tprintf("%s/%s", real_dir, filepath.base(path))
	ok, err = memory_write_atomic(real_dir, dest, body)
	if !ok do cache.valid = false
	return ok, err
}

// The two proposal stores are oldest first. Prefer removing inert legacy rows,
// then the oldest live rows. Compact the caller's copy to match the saved JSON.
@(private = "package")
proposal_store_fit :: proc(entries: []$T, rows: []string, header: string, max_count, max_bytes: int) -> (body: string, kept: []T) {
	count := len(rows)
	size := len(header) + len("]}\n") + max(0, count - 1)
	for row in rows do size += len(row)
	for retired in ([]bool{true, false}) {
		for e, i in entries {
			if count <= max_count && size <= max_bytes do break
			if (e.retired_json != "") != retired do continue
			size -= len(rows[i]) + 1
			rows[i] = ""
			count -= 1
		}
	}
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, header)
	n := 0
	for row, i in rows {
		if row == "" do continue
		if n > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, row)
		entries[n] = entries[i]
		n += 1
	}
	strings.write_string(&b, "]}\n")
	return strings.to_string(b), entries[:n]
}
