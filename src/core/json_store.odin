package core

// Deckhand's own small JSON files (machines.json, web-devices.json, update.json, ...) as typed
// structs: json.marshal of the struct out, jg.unmarshal back in (fields by name or `json:` tag,
// unknown keys skipped). A list whose entries may go bad one at a time is read as []json.Value and
// each entry decoded with json_store_entry, so one bad entry is skipped rather than the file.
//
// Written through a 0600 temp file beside the file (O_EXCL, O_NOFOLLOW), fsync'd and renamed over
// it: a crash leaves the old file or the new one. A file that is there but could not be read is
// never overwritten: the first save after moves it to <name>.unreadable-<unix seconds>.

import "base:runtime"
import "core:crypto"
import "core:encoding/hex"
import "core:encoding/json"
import "core:fmt"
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

@(private = "file")
store: struct {
	mu:         sync.Mutex,
	unreadable: map[string]bool, // paths (heap)
}

// Reads path into v: a regular file (nofollow: never one through a link) of at most max_bytes,
// holding a JSON object. Fields absent from the file keep the values v had; on .Unreadable v is
// back to those. Strings in allocator.
json_store_load :: proc(path: string, v: ^$T, max_bytes: int, nofollow := false, allocator := context.allocator) -> Json_Load {
	text, got := json_store_read(path, max_bytes, nofollow)
	if got == .Ok {
		before := v^
		if json_store_decode(text, v, allocator) do return .Ok
		v^ = before
		got = .Unreadable
	}
	if got == .Unreadable {
		log_ln("Deckhand: could not read", path, "(kept: moved aside at the next save)")
		sync.guard(&store.mu)
		if store.unreadable == nil do store.unreadable = make(map[string]bool, runtime.heap_allocator())
		if path not_in store.unreadable do store.unreadable[strings.clone(path, runtime.heap_allocator())] = true
	}
	return got
}

// The file's text (temp allocator).
@(private = "file")
json_store_read :: proc(path: string, max_bytes: int, nofollow: bool) -> (string, Json_Load) {
	if path == "" do return "", .Missing
	flags := posix.O_Flags{.CLOEXEC, .NONBLOCK}
	if nofollow do flags += {.NOFOLLOW}
	fd := posix.open(strings.clone_to_cstring(path, context.temp_allocator), flags)
	if fd < 0 do return "", posix.errno() == .ENOENT ? .Missing : .Unreadable
	defer posix.close(fd)
	st: posix.stat_t
	if posix.fstat(fd, &st) != .OK || !posix.S_ISREG(st.st_mode) || int(st.st_size) > max_bytes do return "", .Unreadable
	buf := make([]u8, max_bytes + 1, context.temp_allocator)
	got := 0
	for got < len(buf) {
		room := len(buf) - got
		n := posix.read(fd, &buf[got], uint(room))
		if n < 0 && posix.errno() == .EINTR do continue
		if n < 0 do return "", .Unreadable
		if n == 0 do break
		got += n
	}
	if got > max_bytes do return "", .Unreadable
	return string(buf[:got]), .Ok
}

// text as a T (strings in allocator); false: not one (v partly written).
json_store_decode :: proc(text: string, v: ^$T, allocator := context.allocator) -> bool {
	return jg.unmarshal_string(text, v, allocator = allocator) == nil
}

// One entry of a list read as []json.Value, as an E; false (logged, e zeroed): not one.
json_store_entry :: proc(path: string, raw: json.Value, e: ^$E, allocator := context.allocator) -> bool {
	text, err := json.marshal(raw, {}, context.temp_allocator)
	if err == nil && json_store_decode(string(text), e, allocator) do return true
	e^ = {}
	log_ln("Deckhand: skipped an entry of", path, "that could not be read")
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
	{
		sync.guard(&store.mu)
		if path in store.unreadable {
			key, _ := delete_key(&store.unreadable, path)
			delete(key, runtime.heap_allocator())
			aside := fmt.tprintf("%s.unreadable-%d", path, time.to_unix_seconds(time.now()))
			if posix.rename(strings.clone_to_cstring(path, context.temp_allocator), strings.clone_to_cstring(aside, context.temp_allocator)) == 0 {
				log_ln("Deckhand: moved the unreadable", path, "to", aside)
			} else if posix.errno() != .ENOENT {
				store.unreadable[strings.clone(path, runtime.heap_allocator())] = true
				return fmt.tprintf("cannot move the unreadable %s aside", path)
			}
		}
	}
	dir := filepath.dir(path)
	if !os.is_dir(dir) do if err := os.make_directory_all(dir, {.Read_User, .Write_User, .Execute_User}); err != nil do return fmt.tprint(err)
	rnd: [8]u8
	crypto.rand_bytes(rnd[:])
	tmp := fmt.tprintf("%s.tmp-%s", path, hex.encode(rnd[:], context.temp_allocator))
	ctmp := strings.clone_to_cstring(tmp, context.temp_allocator)
	fd := posix.open(ctmp, {.WRONLY, .CREAT, .EXCL, .NOFOLLOW, .CLOEXEC}, {.IRUSR, .IWUSR})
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
	if !ok || posix.rename(ctmp, strings.clone_to_cstring(path, context.temp_allocator)) != 0 {
		posix.unlink(ctmp)
		return fmt.tprintf("cannot write %s", path)
	}
	return ""
}
