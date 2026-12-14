package core

// Shared provenance & content-hash ledger.
//
// Used by both Lua mods and the Atlas learning loop.
// Stored at <data_dir>/ledger.json as plain 0600 atomic JSON (O_CREAT|O_EXCL|O_NOFOLLOW temp
// file + fsync + rename), matching workspace.json.
//
// Threat model:
// - Provides provenance tracking, secret-redacted change history, single-file undo backups,
//   and out-of-band edit detection across core restarts.
// - Like workspace.json, it does not defend against a malicious process running as the same
//   OS user. Unreadable history is preserved in place and blocks writes and activation.
// - All filesystem reads use O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC, fd_real_path verification
//   (closing parent-symlink TOCTOU), openat/fdopendir traversal, streaming 32 KiB stack-buffer
//   SHA-256 (zero payload retention), and credential/secret path + inode checks.
// - Single files archive immutable 0600 backup copies under <data_dir>/ledger-backups/ in the
//   same streaming pass as hashing. Directories are not undoable yet (undoable = false).

import "base:runtime"
import "core:crypto"
import "core:crypto/hash"
import "core:encoding/hex"
import "core:encoding/json"
import "core:fmt"
import "core:mem/virtual"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:time"
import jg "../jsonguard"

LEDGER_FILE :: "ledger.json"
LEDGER_BACKUPS_DIR :: "ledger-backups"
LEDGER_VERSION :: 1
LEDGER_MAX_DEPTH :: 8

LEDGER_FILE_DOMAIN :: "deckhand-ledger-file-v1\x00"
LEDGER_DIR_DOMAIN :: "deckhand-ledger-dir-v1\x00"
LEDGER_POLICY_DOMAIN :: "deckhand-ledger-policy-v1\x00"
// Sentinel 64-hex hash recorded for intentionally removed/reset files whose pre-removal
// backup snapshot is preserved in prev_snapshot_path so ledger_undo can restore them while
// ledger_check treats the absent file as clean (not out-of-band).
LEDGER_REMOVED_HASH :: "0000000000000000000000000000000000000000000000000000000000000000"

LEDGER_MAX_ENTRIES :: 512
LEDGER_MAX_CHANGES :: 500
// linked_change_id of every member of a 3+ file group (see Ledger_Change.group_id): never a real change
// id, so an older build (which follows linked_change_id one hop) refuses to undo a group member alone.
LEDGER_LINK_POISON :: u64(1) << 62
LEDGER_ID_MAX :: 256
LEDGER_PATH_MAX :: 1024
LEDGER_WHO_MAX :: 128
LEDGER_WHY_MAX :: 512
LEDGER_ENTRY_DIFF_MAX :: 256
LEDGER_CHANGE_DIFF_MAX :: 1024
LEDGER_BACKUP_NAME_MAX :: 64

LEDGER_FILE_CAP :: 8 * 1024 * 1024 // 8 MiB hard file cap for ledger.json

// Worst-case JSON size per entry/change after control-char sanitization (escaping at most 2x).
LEDGER_ENTRY_MAX_BYTES :: 2 * (LEDGER_ID_MAX + LEDGER_PATH_MAX + LEDGER_WHO_MAX + LEDGER_WHY_MAX + LEDGER_ENTRY_DIFF_MAX) + 768
LEDGER_CHANGE_MAX_BYTES :: 2 * (LEDGER_ID_MAX + LEDGER_WHO_MAX + LEDGER_WHY_MAX + LEDGER_CHANGE_DIFF_MAX) + 256
#assert(LEDGER_MAX_ENTRIES * LEDGER_ENTRY_MAX_BYTES + LEDGER_MAX_CHANGES * LEDGER_CHANGE_MAX_BYTES + 4096 <= LEDGER_FILE_CAP)

LEDGER_FILE_MAX :: 16 * 1024 * 1024       // 16 MiB per hashed file
LEDGER_TREE_MAX_DEPTH :: 16
LEDGER_TREE_MAX_ENTRIES :: 2048           // total visited entries (files + directories)
LEDGER_TREE_MAX_BYTES :: 32 * 1024 * 1024 // 32 MiB total streamed bytes per tree
LEDGER_BACKUP_MAX :: 4 * 1024 * 1024      // 4 MiB max single-file backup snapshot

Ledger_Kind :: enum u8 {
	Mod,
	Skill,
	Memory,
	Prompt,
	Policy,
}

LEDGER_KIND_NAMES := [Ledger_Kind]string {
	.Mod    = "mod",
	.Skill  = "skill",
	.Memory = "memory",
	.Prompt = "prompt",
	.Policy = "policy",
}

Ledger_Status :: enum u8 {
	Active,
	Pending,
	Reverted,
	Out_Of_Band,
}

LEDGER_STATUS_NAMES := [Ledger_Status]string {
	.Active      = "active",
	.Pending     = "pending",
	.Reverted    = "reverted",
	.Out_Of_Band = "out_of_band",
}

Ledger_Action :: enum u8 {
	Recorded,
	Approved,
	Reverted,
	Out_Of_Band,
	Paused,
}

LEDGER_ACTION_NAMES := [Ledger_Action]string {
	.Recorded    = "recorded",
	.Approved    = "approved",
	.Reverted    = "reverted",
	.Out_Of_Band = "out_of_band",
	.Paused      = "paused",
}

Ledger_Entry :: struct {
	id:                 string,
	kind:               Ledger_Kind,
	path:               string,
	hash:               string, // 64-hex SHA-256
	status:             Ledger_Status,
	who:                string,
	why:                string,
	diff_summary:       string,
	prev_hash:          string,
	prev_snapshot_path: string, // validated relative filename in <data_dir>/ledger-backups/
	snapshot_path:      string, // current version's validated relative filename ("" for dirs)
	last_oob:           string, // 64-hex hash or "missing" or "error" (deduplicates ledger_check)
	pre_oob_status:     Ledger_Status, // status before transitioning to Out_Of_Band (restored when file returns to clean)
	ts:                 i64,
	change_id:          u64,
}

Ledger_Change :: struct {
	change_id:        u64,
	entry_id:         string,
	kind:             Ledger_Kind,
	action:           Ledger_Action,
	who:              string,
	why:              string,
	diff_summary:     string,
	ts:               i64,
	undoable:         bool,
	linked_change_id: u64, // optional companion change_id (e.g. 2-file memory move) restored together on undo; LEDGER_LINK_POISON for a 3+ file group
	bad_link, bad_group: bool, // keep independent malformed evidence through v1 rewrites
	group_id:         u64, // 3+ file group (link_group): the batch's first change_id on every member, all restored together on undo
}

Ledger_Data :: struct {
	admission:      u64, // detached writer draft only, never serialized
	next_change_id: u64,
	entries:        [dynamic]Ledger_Entry,
	changes:        [dynamic]Ledger_Change,
	groups:         [dynamic]Ledger_Group,
	groups_invalid: bool, // keep readable v1 history visible; refuse unsafe writes
}

// ---- commands ----

Ledger_List :: struct {
	kind:  string `cmd:"omit"`,
	limit: int    `cmd:"omit,max=500,nonneg"`,
}

Ledger_Check :: struct {
	id:   string `cmd:"omit"`,
	kind: string `cmd:"omit"`,
}

Ledger_Record :: struct {
	id:           string,
	kind:         Ledger_Kind `cmd:"names=ledger_kind"`,
	path:         string      `cmd:"red=path"`,
	who_actor:    string      `cmd:"omit"`,
	why:          string      `cmd:"omit,red=bytes"`,
	diff_summary: string      `cmd:"omit,red=bytes"`,
}

Ledger_Undo :: struct {
	change_id: u64    `cmd:"omit"`,
	id:        string `cmd:"omit"`,
	since_ts:  i64    `cmd:"omit,nonneg"`,
}

// ---- runtime state (single virtual.Arena) ----

@(private = "file")
Ledger_Store :: struct {
	write_mu:       sync.Mutex, // serializes ledger_record_internal writes (lock order: write_mu -> mu)
	mu:             sync.Mutex,
	admission:      u64, // write_mu generation; plans cannot cross admission intervals
	dir_override:   string, // heap-owned (tests)
	loaded:         bool,
	load_epoch:     u64, // invalidates cached scans across reloads
	reject_reason:  string, // heap-owned, exposed by ledger_list
	arena:          virtual.Arena,
	arena_init:     bool,
	data:           Ledger_Data, // all strings and dynamic arrays live in `arena`
}

@(private = "file")
ledger_store: Ledger_Store

// Moves after every write of ledger.json (any thread): what the UI supervisor reads Atlas's
// lists again on (the Ship's Log), with no list of the commands that record a change.
@(private = "file")
ledger_writes: u64

ledger_generation :: proc() -> u64 {
	return sync.atomic_load(&ledger_writes)
}

// Test hook: if non-nil, called right before ledger_write_atomic writes ledger.json.
@(private)
ledger_write_fail_hook: proc() -> bool

@(private)
ledger_sync_fail_hook: proc() -> bool

// ---- paths & lifecycle ----

@(private = "file")
ledger_data_dir :: proc(allocator := context.temp_allocator) -> string {
	if ledger_store.dir_override != "" do return strings.trim_right(ledger_store.dir_override, "/")
	if home_root != "" do return strings.trim_right(home_root, "/")
	return strings.trim_right(data_dir(allocator), "/")
}

ledger_file_path :: proc(allocator := context.temp_allocator) -> string {
	d := ledger_data_dir(context.temp_allocator)
	if d == "" do return ""
	return fmt.aprintf("%s/%s", d, LEDGER_FILE, allocator = allocator)
}

@(private = "file")
ledger_backups_dir :: proc(allocator := context.temp_allocator) -> string {
	d := ledger_data_dir(context.temp_allocator)
	if d == "" do return ""
	return fmt.aprintf("%s/%s", d, LEDGER_BACKUPS_DIR, allocator = allocator)
}

@(private = "file")
ledger_arena_reset_locked :: proc() -> runtime.Allocator {
	if ledger_store.arena_init do virtual.arena_destroy(&ledger_store.arena)
	_ = virtual.arena_init_growing(&ledger_store.arena)
	ledger_store.arena_init = true
	ledger_store.data = {}
	a := ledger_arena_alloc_locked()
	ledger_store.data.entries = make([dynamic]Ledger_Entry, 0, 0, a)
	ledger_store.data.changes = make([dynamic]Ledger_Change, 0, 0, a)
	return a
}

@(private = "file")
ledger_arena_alloc_locked :: proc() -> runtime.Allocator {
	if !ledger_store.arena_init {
		_ = virtual.arena_init_growing(&ledger_store.arena)
		ledger_store.arena_init = true
	}
	return virtual.arena_allocator(&ledger_store.arena)
}

// Resets in-memory ledger state (primarily for unit tests).
ledger_reset :: proc(dir_override := "") {
	sync.lock(&ledger_store.write_mu)
	defer sync.unlock(&ledger_store.write_mu)
	sync.lock(&ledger_store.mu)
	defer sync.unlock(&ledger_store.mu)
	if ledger_store.arena_init {
		virtual.arena_destroy(&ledger_store.arena)
		ledger_store.arena_init = false
	}
	ledger_store.data = {}
	ledger_store.loaded = false
	delete(ledger_store.reject_reason, runtime.heap_allocator())
	ledger_store.reject_reason = ""
	delete(ledger_store.dir_override, runtime.heap_allocator())
	ledger_store.dir_override = dir_override != "" ? strings.clone(dir_override, runtime.heap_allocator()) : ""
	ledger_write_fail_hook = nil
	ledger_sync_fail_hook = nil
}

// Returns whether `id` is tracked in the ledger, whether its on-disk hash matches the
// recorded hash, and its stored Ledger_Status.
ledger_entry_verify :: proc(id, expected_path: string) -> (tracked: bool, clean: bool, status: Ledger_Status) {
	stored_hash := ""
	stored_path := ""
	sync.lock(&ledger_store.mu)
	ledger_ensure_loaded_locked()
	if ledger_store.data.groups_invalid {
		sync.unlock(&ledger_store.mu)
		return true, false, .Out_Of_Band
	}
	for e in ledger_store.data.entries {
		if e.id == id {
			tracked = true
			status = e.status
			stored_hash = strings.clone(e.hash, context.temp_allocator)
			stored_path = strings.clone(e.path, context.temp_allocator)
			break
		}
	}
	sync.unlock(&ledger_store.mu)
	if !tracked do return false, false, .Active
	path := expected_path != "" ? expected_path : stored_path
	actual, _, hok, _ := ledger_hash_path(path, context.temp_allocator, expect_canon = path)
	clean = hok && actual == stored_hash
	return true, clean, status
}

// ---- enum & validation helpers ----

ledger_kind_parse :: proc(s: string) -> (Ledger_Kind, bool) {
	for name, k in LEDGER_KIND_NAMES do if name == s do return k, true
	return .Mod, false
}

@(private = "file")
ledger_status_parse :: proc(s: string) -> (Ledger_Status, bool) {
	for name, st in LEDGER_STATUS_NAMES do if name == s do return st, true
	return .Active, false
}

@(private = "file")
ledger_action_parse :: proc(s: string) -> (Ledger_Action, bool) {
	for name, a in LEDGER_ACTION_NAMES do if name == s do return a, true
	return .Recorded, false
}

@(private = "file")
ledger_hex64_ok :: proc(s: string) -> bool {
	if len(s) != 64 do return false
	for i in 0 ..< len(s) {
		c := s[i]
		if !((c >= '0' && c <= '9') || (c >= 'a' && c <= 'f')) do return false
	}
	return true
}

// Validates a backup filename stored in ledger.json: empty or strict <hex-and-dash>.bak (no '/', no '..').
ledger_backup_name_ok :: proc(s: string) -> bool {
	if s == "" do return true
	if len(s) > LEDGER_BACKUP_NAME_MAX || !strings.has_suffix(s, ".bak") do return false
	stem := s[:len(s) - 4]
	if len(stem) == 0 do return false
	for i in 0 ..< len(stem) {
		c := stem[i]
		if !((c >= '0' && c <= '9') || (c >= 'a' && c <= 'f') || c == '-') do return false
	}
	return true
}

@(private = "file")
ledger_oob_ok :: proc(s: string) -> bool {
	return s == "" || s == "missing" || s == "error" || ledger_hex64_ok(s)
}

// Redacts secrets/emails, replaces control characters with spaces (so JSON escaping at most
// doubles length), and truncates cleanly at a UTF-8 boundary.
@(private = "file")
ledger_sanitize_text :: proc(s: string, max_bytes: int, allocator := context.temp_allocator) -> string {
	if s == "" do return ""
	red := memory_redact(s, context.temp_allocator)
	b := strings.builder_make(context.temp_allocator)
	for r in red {
		if r < 0x20 || r == 0x7f || r == 0x2028 || r == 0x2029 {
			strings.write_byte(&b, ' ')
		} else {
			strings.write_rune(&b, r)
		}
	}
	cut := cut_utf8(strings.to_string(b), max_bytes)
	return allocator == context.temp_allocator ? cut : strings.clone(cut, allocator)
}

// ---- streaming 32 KiB SHA-256 + fd_real_path + openat directory walk ----

@(private = "file")
ledger_hash_u64_le :: proc(ctx: ^hash.Context, v: u64) {
	b := [8]u8{u8(v), u8(v >> 8), u8(v >> 16), u8(v >> 24), u8(v >> 32), u8(v >> 40), u8(v >> 48), u8(v >> 56)}
	hash.update(ctx, b[:])
}

@(private = "file")
ledger_write_all_fd :: proc(fd: posix.FD, data: []u8) -> bool {
	rest := data
	for len(rest) > 0 {
		n := posix.write(fd, raw_data(rest), uint(len(rest)))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return false
		}
		rest = rest[n:]
	}
	return true
}

// Snapshot of credential file (dev, ino) pairs and real $HOME, taken once per hash/record target
// inside a dedicated virtual.Arena so directory traversal does zero per-file credential scans.
@(private = "file")
Ledger_Cred_Snap :: struct {
	arena:     virtual.Arena,
	ids:       []Cred_Id,
	real_home: string,
}

@(private = "file")
ledger_cred_snap_init :: proc(s: ^Ledger_Cred_Snap) {
	_ = virtual.arena_init_growing(&s.arena)
	sa := virtual.arena_allocator(&s.arena)
	saved := context.temp_allocator
	context.temp_allocator = sa
	defer context.temp_allocator = saved
	s.ids = credential_ids()
	s.real_home = fs_real(os.get_env("HOME", sa))
}

@(private = "file")
ledger_cred_snap_destroy :: proc(s: ^Ledger_Cred_Snap) {
	virtual.arena_destroy(&s.arena)
}

@(private = "file")
ledger_is_cred_inode :: proc(dev, ino: u64, ids: []Cred_Id) -> bool {
	for c in ids do if c.dev == dev && c.inode == ino do return true
	return false
}

@(private = "file")
ledger_path_is_secret :: proc(p: string, cred: ^Ledger_Cred_Snap, scratch: runtime.Allocator) -> bool {
	saved := context.temp_allocator
	context.temp_allocator = scratch
	defer context.temp_allocator = saved
	return settings_credential_name(p) || show_secret(p, cred.real_home)
}

// Opens path with O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC, fstat (reg or dir), verifies
// fd_real_path(fd) against expect_canon (if non-empty, closing parent-symlink TOCTOU), and
// checks credential/secret paths + snapshotted credential inodes.
@(private = "file")
ledger_open_checked :: proc(path: string, cred: ^Ledger_Cred_Snap, expect_canon := "") -> (fd: posix.FD, st: posix.stat_t, real: string, ok: bool, why: string) {
	if path == "" || !strings.has_prefix(path, "/") || strings.index_byte(path, 0) >= 0 || len(path) > LEDGER_PATH_MAX {
		return -1, {}, "", false, "invalid path"
	}
	sa := virtual.arena_allocator(&cred.arena)
	if ledger_path_is_secret(path, cred, sa) {
		return -1, {}, "", false, "credential or secret path refused"
	}
	cpath := strings.clone_to_cstring(path, sa)
	fd = posix.open(cpath, {.NOFOLLOW, .NONBLOCK, .CLOEXEC})
	if fd < 0 {
		e := posix.errno()
		if e == .ENOENT do return -1, {}, "", false, "missing"
		if e == .ELOOP do return -1, {}, "", false, "symlink refused"
		return -1, {}, "", false, fmt.tprintf("cannot open: %s", posix.strerror(e))
	}
	if posix.fstat(fd, &st) != .OK {
		posix.close(fd)
		return -1, {}, "", false, "cannot stat"
	}
	if !posix.S_ISREG(st.st_mode) && !posix.S_ISDIR(st.st_mode) {
		posix.close(fd)
		return -1, {}, "", false, "not a regular file or directory"
	}
	real = fd_real_path(fd)
	if real == "" || len(real) > LEDGER_PATH_MAX {
		posix.close(fd)
		return -1, {}, "", false, "cannot verify canonical path"
	}
	if expect_canon != "" && real != expect_canon {
		posix.close(fd)
		return -1, {}, "", false, "parent symlink or path mismatch refused"
	}
	if ledger_path_is_secret(real, cred, sa) {
		posix.close(fd)
		return -1, {}, "", false, "credential or secret path refused"
	}
	if posix.S_ISREG(st.st_mode) && ledger_is_cred_inode(u64(st.st_dev), u64(st.st_ino), cred.ids) {
		posix.close(fd)
		return -1, {}, "", false, "credential file refused"
	}
	return fd, st, real, true, ""
}

// Streams fd into ctx using a fixed 32 KiB stack buffer, optionally mirroring exact bytes into
// backup_fd in the same pass (zero payload retention in memory).
@(private = "file")
ledger_hash_fd :: proc(fd: posix.FD, ctx: ^hash.Context, max_bytes: i64, backup_fd: posix.FD = -1, backup_max: i64 = 0) -> (total: i64, ok: bool, why: string) {
	buf: [32 * 1024]u8
	for {
		n := posix.read(fd, raw_data(buf[:]), len(buf))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return total, false, "cannot read file"
		}
		if n == 0 do break
		total += i64(n)
		if total > max_bytes do return total, false, "file exceeds size cap"
		hash.update(ctx, buf[:n])
		if backup_fd >= 0 {
			if total > backup_max do return total, false, "file exceeds backup size cap"
			if !ledger_write_all_fd(backup_fd, buf[:n]) do return total, false, "cannot write backup snapshot"
		}
	}
	return total, true, ""
}

// Depth-first streaming directory hash using openat + fdopendir + per-directory virtual.Arena.
// Takes ownership of dir_fd (closes it via closedir on all paths).
@(private = "file")
ledger_hash_dir :: proc(
	dir_fd: posix.FD,
	dir_path: string,
	rel_prefix: string,
	depth: int,
	ctx: ^hash.Context,
	cred: ^Ledger_Cred_Snap,
	visited: ^int,
	total_bytes: ^i64,
	replacements: map[string]string = nil,
) -> (ok: bool, why: string) {
	if depth > LEDGER_TREE_MAX_DEPTH {
		posix.close(dir_fd)
		return false, "directory nested too deeply"
	}
	d := dir_fd < 0 ? nil : posix.fdopendir(dir_fd)
	if d == nil && dir_fd >= 0 {
		posix.close(dir_fd)
		return false, "cannot open directory stream"
	}
	defer if d != nil do posix.closedir(d)

	dir_arena: virtual.Arena
	if virtual.arena_init_growing(&dir_arena) != nil do return false, "out of memory"
	defer virtual.arena_destroy(&dir_arena)
	da := virtual.arena_allocator(&dir_arena)

	names := make([dynamic]string, da)
	for d != nil {
		posix.set_errno(nil)
		e := posix.readdir(d)
		if e == nil {
			if posix.errno() != nil do return false, "readdir failed"
			break
		}
		name := string(cstring(raw_data(e.d_name[:])))
		if name == "." || name == ".." do continue
		visited^ += 1
		if visited^ > LEDGER_TREE_MAX_ENTRIES do return false, "too many entries in directory"
		append(&names, strings.clone(name, da))
	}
	for name in replacements {
		if slice.contains(names[:], name) do continue
		visited^ += 1
		if visited^ > LEDGER_TREE_MAX_ENTRIES do return false, "too many entries in directory"
		append(&names, name)
	}
	slice.sort(names[:])

	for name in names {
		child_full := fmt.aprintf("%s/%s", strings.trim_right(dir_path, "/"), name, allocator = da)
		child_rel := rel_prefix == "" ? name : fmt.aprintf("%s/%s", rel_prefix, name, allocator = da)
		if body, replacing := replacements[name]; replacing {
			if len(body) > LEDGER_FILE_MAX || i64(len(body)) + total_bytes^ > LEDGER_TREE_MAX_BYTES do return false, "directory exceeds size cap"
			if ledger_path_is_secret(child_full, cred, da) do return false, "credential or secret path refused"
			hdr := [2]u8{'f', '-'} // ledger_install creates 0600 files
			hash.update(ctx, hdr[:])
			ledger_hash_u64_le(ctx, u64(len(child_rel)))
			hash.update(ctx, transmute([]u8)child_rel)
			ledger_hash_u64_le(ctx, u64(len(body)))
			hash.update(ctx, transmute([]u8)body)
			total_bytes^ += i64(len(body))
			continue
		}
		cname := strings.clone_to_cstring(name, da)

		cfd := posix.openat(dir_fd, cname, {.NOFOLLOW, .NONBLOCK, .CLOEXEC})
		if cfd < 0 {
			err := posix.errno()
			if err == .ELOOP do return false, "symlink refused"
			return false, fmt.tprintf("cannot open entry: %s", posix.strerror(err))
		}
		cst: posix.stat_t
		if posix.fstat(cfd, &cst) != .OK {
			posix.close(cfd)
			return false, "cannot stat entry"
		}
		if ledger_path_is_secret(child_full, cred, da) {
			posix.close(cfd)
			return false, "credential or secret path refused"
		}
		exec_byte: u8 = (.IXUSR in cst.st_mode) ? 'x' : '-'

		if posix.S_ISDIR(cst.st_mode) {
			hdr := [2]u8{'d', exec_byte}
			hash.update(ctx, hdr[:])
			ledger_hash_u64_le(ctx, u64(len(child_rel)))
			hash.update(ctx, transmute([]u8)child_rel)
			if wok, wwhy := ledger_hash_dir(cfd, child_full, child_rel, depth + 1, ctx, cred, visited, total_bytes); !wok {
				return false, wwhy
			}
		} else if posix.S_ISREG(cst.st_mode) {
			if ledger_is_cred_inode(u64(cst.st_dev), u64(cst.st_ino), cred.ids) {
				posix.close(cfd)
				return false, "credential file refused"
			}
			rem := LEDGER_TREE_MAX_BYTES - total_bytes^
			if rem < 0 do rem = 0
			cap_n := min(i64(LEDGER_FILE_MAX), rem)
			if cst.st_size < 0 || i64(cst.st_size) > cap_n {
				posix.close(cfd)
				return false, i64(cst.st_size) > LEDGER_FILE_MAX ? "file too large" : "directory exceeds total size cap"
			}
			hdr := [2]u8{'f', exec_byte}
			hash.update(ctx, hdr[:])
			ledger_hash_u64_le(ctx, u64(len(child_rel)))
			hash.update(ctx, transmute([]u8)child_rel)
			ledger_hash_u64_le(ctx, u64(cst.st_size))
			streamed, hok, hwhy := ledger_hash_fd(cfd, ctx, cap_n)
			posix.close(cfd)
			if !hok do return false, hwhy
			if streamed != i64(cst.st_size) do return false, "file changed while hashing"
			total_bytes^ += streamed
		} else {
			posix.close(cfd)
			return false, "non-regular file refused"
		}
	}
	return true, ""
}

// Opens and hashes a file or directory using streaming 32 KiB stack buffers.
// When expect_canon != "", refuses if fd_real_path(fd) != expect_canon (parent symlink swap).
ledger_hash_path :: proc(path: string, allocator := context.temp_allocator, expect_canon := "", backup_fd: posix.FD = -1, snapshot := false, replacements: map[string]string = nil) -> (digest: string, is_dir: bool, ok: bool, why: string) {
	cred: Ledger_Cred_Snap
	ledger_cred_snap_init(&cred)
	defer ledger_cred_snap_destroy(&cred)

	fd, st, real, ook, owhy := ledger_open_checked(path, &cred, expect_canon = expect_canon)
	if !ook {
		if owhy != "missing" || len(replacements) == 0 do return "", false, false, owhy
		real = expect_canon
	}

	ctx: hash.Context
	hash.init(&ctx, .SHA256)

	if posix.S_ISREG(st.st_mode) {
		defer posix.close(fd)
		if st.st_size < 0 || i64(st.st_size) > LEDGER_FILE_MAX do return "", false, false, "file too large"
		if len(replacements) != 0 do return "", false, false, "expected a mod directory"
		if (snapshot || backup_fd >= 0) && st.st_size > LEDGER_BACKUP_MAX do return "", false, false, "file exceeds backup snapshot size cap"
		hash.update(&ctx, transmute([]u8)string(LEDGER_FILE_DOMAIN))
		ledger_hash_u64_le(&ctx, u64(st.st_size))
		streamed, hok, hwhy := ledger_hash_fd(fd, &ctx, LEDGER_FILE_MAX, backup_fd, LEDGER_BACKUP_MAX)
		if !hok do return "", false, false, hwhy
		if streamed != i64(st.st_size) do return "", false, false, "file changed while hashing"
		sum: [32]u8
		hash.final(&ctx, sum[:])
		return strings.clone(string(hex.encode(sum[:], context.temp_allocator)), allocator), false, true, ""
	}

	// Directory: ledger_hash_dir takes ownership of fd
	hash.update(&ctx, transmute([]u8)string(LEDGER_DIR_DOMAIN))
	visited := 0
	total_bytes: i64 = 0
	if dok, dwhy := ledger_hash_dir(fd, real, "", 0, &ctx, &cred, &visited, &total_bytes, replacements); !dok {
		return "", true, false, dwhy
	}
	sum: [32]u8
	hash.final(&ctx, sum[:])
	return strings.clone(string(hex.encode(sum[:], context.temp_allocator)), allocator), true, true, ""
}

// ---- single-file backup via openat ----

@(private = "file")
ledger_open_backups_dir :: proc() -> (bdfd: posix.FD, ok: bool, why: string) {
	dir := ledger_backups_dir(context.temp_allocator)
	if dir == "" do return -1, false, "no data dir"
	parent := filepath.dir(dir)
	if parent != "" && !os.is_dir(parent) {
		_ = os.make_directory_all(parent, {.Read_User, .Write_User, .Execute_User})
	}
	cdir := strings.clone_to_cstring(dir, context.temp_allocator)
	posix.mkdir(cdir, posix.S_IRWXU)
	bdfd = posix.open(cdir, {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if bdfd < 0 do return -1, false, "cannot open ledger-backups"
	st: posix.stat_t
	if posix.fstat(bdfd, &st) != .OK || !posix.S_ISDIR(st.st_mode) || st.st_uid != posix.getuid() {
		posix.close(bdfd)
		return -1, false, "ledger-backups is not a directory of ours"
	}
	if st.st_mode & (posix.S_IRWXG | posix.S_IRWXO) != {} {
		_ = posix.fchmod(bdfd, posix.S_IRWXU)
	}
	return bdfd, true, ""
}

// ---- plain 0600 atomic ledger.json I/O ----

@(private = "file")
ledger_write_atomic :: proc(path, body: string) -> (ok: bool, why: string) {
	if ledger_write_fail_hook != nil && ledger_write_fail_hook() {
		return false, "injected write failure"
	}
	if len(body) > LEDGER_FILE_CAP do return false, "ledger exceeds size cap"
	dir := filepath.dir(path)
	if dir != "" && !os.is_dir(dir) {
		if err := os.make_directory_all(dir, {.Read_User, .Write_User, .Execute_User}); err != nil {
			return false, "cannot create data dir"
		}
	}
	cpath := strings.clone_to_cstring(path, context.temp_allocator)
	st: posix.stat_t
	if posix.lstat(cpath, &st) == .OK && !posix.S_ISREG(st.st_mode) {
		return false, "not a regular file (symlink or special file)"
	}
	rnd: [8]u8
	crypto.rand_bytes(rnd[:])
	tmp := fmt.tprintf("%s.tmp-%s", path, string(hex.encode(rnd[:], context.temp_allocator)))
	ctmp := strings.clone_to_cstring(tmp, context.temp_allocator)
	fd := posix.open(ctmp, {.WRONLY, .CREAT, .EXCL, .NOFOLLOW, .CLOEXEC}, {.IRUSR, .IWUSR})
	if fd < 0 do return false, fmt.tprintf("cannot create temp file: %s", posix.strerror(posix.errno()))
	good := ledger_write_all_fd(fd, transmute([]u8)body) && posix.fsync(fd) == .OK
	posix.close(fd)
	if good do good = posix.rename(ctmp, cpath) == 0
	if !good {
		err_s := fmt.tprintf("cannot write ledger: %s", posix.strerror(posix.errno()))
		posix.unlink(ctmp)
		return false, err_s
	}
	sync.atomic_add(&ledger_writes, 1)
	return true, ""
}

@(private = "file")
ledger_read_file :: proc(path: string, allocator := context.temp_allocator) -> (body: string, ok: bool, why: string) {
	fd := posix.open(strings.clone_to_cstring(path, context.temp_allocator), {.NOFOLLOW, .NONBLOCK, .CLOEXEC})
	if fd < 0 {
		e := posix.errno()
		if e == .ENOENT do return "", false, "missing"
		if e == .ELOOP do return "", false, "symlink refused"
		return "", false, fmt.tprintf("cannot open: %s", posix.strerror(e))
	}
	defer posix.close(fd)
	st: posix.stat_t
	if posix.fstat(fd, &st) != .OK || !posix.S_ISREG(st.st_mode) do return "", false, "not a regular file"
	if st.st_size < 0 || i64(st.st_size) > LEDGER_FILE_CAP do return "", false, "too large"
	data := make([]u8, int(st.st_size) + 1, allocator)
	got := 0
	for got < len(data) {
		n := posix.read(fd, &data[got], uint(len(data)) - uint(got))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return "", false, "cannot read"
		}
		if n == 0 do break
		got += int(n)
	}
	if got != int(st.st_size) do return "", false, "changed while read"
	return string(data[:got]), true, ""
}

// Identity covers the complete original entries (including the randomly generated
// snapshot names), operation and action in recording order. Neither a reusable
// change number, a display label nor a timestamp is an application identity.
Ledger_Operation :: enum u8 {Replace, Removal, Repair, Skill_Patch, Policy, Skill_Patch_Carry}

Ledger_Member :: struct {
	entry:  Ledger_Entry,
	op:     Ledger_Operation,
	action: Ledger_Action,
}

Ledger_Phase :: enum {Available, Denied, Restoring, Held, Released}

Ledger_Group :: struct {
	identity:  string,
	members:   []Ledger_Member,
	phase:     Ledger_Phase,
	actor:     string, // Held only: exact decision, not another install request
	completed: i64,
	blocked:   bool, // derived: envelope intact, but the v1 entry evidence conflicts
}

@(private = "file")
ledger_group_identity :: proc(members: []Ledger_Member, a := context.temp_allocator) -> string {
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, "deckhand-undo-v1:")
	for m in members {
		fmt.sbprintf(&b, "%d:%d:", int(m.op), int(m.action))
		write_ledger_entry(&b, m.entry, true, true)
	}
	sum := token_hash(strings.to_string(b))
	return string(hex.encode(sum[:], a))
}

@(private = "file")
ledger_group_for :: proc(d: ^Ledger_Data, cid: u64) -> ^Ledger_Group {
	for &g in d.groups do for m in g.members do if m.entry.change_id == cid do return &g
	return nil
}

@(private = "file")
ledger_entry_for :: proc(d: ^Ledger_Data, cid: u64) -> ^Ledger_Entry {
	for &e in d.entries do if e.change_id == cid do return &e
	return nil
}

@(private = "file")
ledger_add_group :: proc(d: ^Ledger_Data, members: []Ledger_Member, a: runtime.Allocator) {
	if d.groups == nil do d.groups = make([dynamic]Ledger_Group, a)
	append(&d.groups, Ledger_Group{identity = ledger_group_identity(members, a), members = slice.clone(members, a)})
}

// v1 readers ignore this one private string. Reuse the immutable fields of
// the entry, but bind them to the seal above. The register checksum also
// covers the phase and detects a lost group. Only bounded decimals, hex
// and validated backup names occur here, so separators cannot be data.
@(private = "file")
ledger_write_groups :: proc(b: ^strings.Builder, groups: []Ledger_Group) {
	if len(groups) == 0 do return
	rows := strings.builder_make(context.temp_allocator)
	for g, i in groups {
		if i > 0 do strings.write_byte(&rows, ';')
		strings.write_string(&rows, g.identity)
		switch g.phase {
		case .Available: strings.write_byte(&rows, 'A')
		case .Denied:    strings.write_byte(&rows, 'D')
		case .Restoring: strings.write_byte(&rows, 'R')
		case .Held:      fmt.sbprintf(&rows, "%c%d", g.actor == "user" ? 'H' : 'W', g.completed)
		case .Released:  unreachable()
		}
		for m in g.members {
			e := m.entry
			fmt.sbprintf(&rows, ",%d:%d:%d:%s:%s", e.change_id, int(m.op), int(m.action), e.prev_snapshot_path, e.snapshot_path)
		}
	}
	text := strings.to_string(rows)
	sum := token_hash(text)
	fmt.sbprintf(b, `,"undo_v1":"%s%s"`, string(hex.encode(sum[:], context.temp_allocator)), text)
}

@(private = "file")
ledger_read_groups :: proc(d: ^Ledger_Data, raw: string, a: runtime.Allocator) -> bool {
	if len(raw) < 64 || len(raw) > 384 * LEDGER_MAX_ENTRIES do return false
	text := raw[64:]
	sum := token_hash(text)
	if string(hex.encode(sum[:], context.temp_allocator)) != raw[:64] do return false
	seen := make(map[u64]bool, context.temp_allocator)
	d.groups = make([dynamic]Ledger_Group, a)
	for row in strings.split(text, ";", context.temp_allocator) {
		sep := strings.index_byte(row, ',')
		if sep < 65 || !ledger_hex64_ok(row[:64]) do return false
		fields := strings.split(row[sep+1:], ",", context.temp_allocator)
		if len(fields) == 0 || len(fields) + len(seen) > LEDGER_MAX_ENTRIES do return false
		g := Ledger_Group{identity = strings.clone(row[:64], a), members = make([]Ledger_Member, len(fields), a)}
		switch row[64] {
		case 'A': g.phase = .Available
		case 'D': g.phase = .Denied
		case 'R': g.phase = .Restoring
		case 'H', 'W':
			stamp, ok := strconv.parse_i64(row[65:sep])
			if !ok || stamp <= 0 do return false
			g.phase, g.completed = .Held, stamp
			g.actor = row[64] == 'H' ? "user" : "user (web)"
		case: return false
		}
		if g.phase != .Held && sep != 65 do return false
		for f, i in fields {
			p := strings.split(f, ":", context.temp_allocator)
			if len(p) != 5 || !ledger_backup_name_ok(p[3]) || !ledger_backup_name_ok(p[4]) do return false
			cid, cok := strconv.parse_u64(p[0])
			op, ook := strconv.parse_u64(p[1])
			act, aok := strconv.parse_u64(p[2])
			if !cok || cid == 0 || seen[cid] || !ook || op > u64(max(Ledger_Operation)) || !aok || act > u64(max(Ledger_Action)) do return false
			seen[cid] = true
			// A valid envelope preserves even an orphaned member. Never
			// regenerate its original identity from conflicting public data.
			m := &g.members[i]
			m.op, m.action = Ledger_Operation(op), Ledger_Action(act)
			if e := ledger_entry_for(d, cid); e != nil {
				m.entry = e^
				if g.phase == .Restoring || g.phase == .Held {
					if e.prev_snapshot_path != "" || e.snapshot_path != "" do g.blocked = true
				} else if e.prev_snapshot_path != p[3] || e.snapshot_path != p[4] do g.blocked = true
			} else {
				g.blocked = true
				m.entry.change_id = cid
				if ch := ledger_change_for(d, cid); ch != nil do m.entry.id = ch.entry_id
			}
			m.entry.prev_snapshot_path = strings.clone(p[3], a)
			m.entry.snapshot_path = strings.clone(p[4], a)
		}
		if g.phase == .Denied do g.blocked = false // negative evidence, not a reservation
		else if !g.blocked && ledger_group_identity(g.members) != g.identity do g.blocked = true
		append(&d.groups, g)
	}
	return true
}

// Pure read-only structural invariant over a parsed or live Ledger_Data.
// Never mutates state or touches disk; returns "" when structurally sound.
@(private = "package")
ledger_data_check :: proc(d: ^Ledger_Data) -> string {
	if d == nil do return "nil ledger data"
	if len(d.entries) > LEDGER_MAX_ENTRIES do return "too many ledger entries"
	if len(d.changes) > LEDGER_MAX_CHANGES do return "too many ledger changes"
	if d.next_change_id > u64(max(i64)) do return "next_change_id exceeds signed limit"

	scratch: virtual.Arena
	_ = virtual.arena_init_growing(&scratch)
	defer virtual.arena_destroy(&scratch)
	sa := virtual.arena_allocator(&scratch)
	saved_temp := context.temp_allocator
	context.temp_allocator = sa
	defer context.temp_allocator = saved_temp

	seen_entries := make(map[string]bool, len(d.entries), sa)
	for e in d.entries {
		if e.id == "" || len(e.id) > LEDGER_ID_MAX do return "invalid entry id"
		if seen_entries[e.id] do return "duplicate entry id"
		seen_entries[e.id] = true
		if len(e.path) > LEDGER_PATH_MAX || len(e.who) > LEDGER_WHO_MAX || len(e.why) > LEDGER_WHY_MAX || len(e.diff_summary) > LEDGER_ENTRY_DIFF_MAX {
			return "entry field exceeds cap"
		}
		if !ledger_hex64_ok(e.hash) do return "invalid entry hash"
		if e.prev_hash != "" && !ledger_hex64_ok(e.prev_hash) do return "invalid entry prev_hash"
		if !ledger_backup_name_ok(e.prev_snapshot_path) || !ledger_backup_name_ok(e.snapshot_path) do return "invalid entry backup name"
		if !ledger_oob_ok(e.last_oob) do return "invalid entry last_oob"
		if e.pre_oob_status == .Out_Of_Band do return "invalid entry pre_oob_status"
		if e.change_id > d.next_change_id do return "entry change_id exceeds next_change_id"
	}

	for c in d.changes {
		if c.entry_id == "" || len(c.entry_id) > LEDGER_ID_MAX do return "invalid change entry_id"
		if len(c.who) > LEDGER_WHO_MAX || len(c.why) > LEDGER_WHY_MAX || len(c.diff_summary) > LEDGER_CHANGE_DIFF_MAX {
			return "change field exceeds cap"
		}
		if c.change_id > d.next_change_id do return "change change_id exceeds next_change_id"
	}

	if d.groups_invalid do return ""

	seen_group_ids := make(map[string]bool, len(d.groups), sa)
	seen_group_cids := make(map[u64]bool, len(d.entries), sa)
	total_members := 0
	for g in d.groups {
		if g.phase == .Released do return "released group retained in ledger"
		if !ledger_hex64_ok(g.identity) do return "invalid group identity"
		if seen_group_ids[g.identity] do return "duplicate group identity"
		seen_group_ids[g.identity] = true
		if len(g.members) == 0 do return "empty undo group"
		total_members += len(g.members)
		if total_members > LEDGER_MAX_ENTRIES do return "too many group members"
		if g.phase == .Held && (g.completed <= 0 || (g.actor != "user" && g.actor != "user (web)")) {
			return "invalid held group receipt"
		}
		if g.phase == .Denied && g.blocked do return "denied group marked blocked"
		for m in g.members {
			cid := m.entry.change_id
			if cid == 0 || seen_group_cids[cid] do return "invalid or duplicate group member change_id"
			seen_group_cids[cid] = true
			if !ledger_backup_name_ok(m.entry.prev_snapshot_path) || !ledger_backup_name_ok(m.entry.snapshot_path) {
				return "invalid group member backup name"
			}
			if !g.blocked && g.phase != .Denied {
				e := ledger_entry_for(d, cid)
				if e == nil || e.id != m.entry.id do return "group member missing matching entry"
				if g.phase == .Restoring || g.phase == .Held {
					if e.prev_snapshot_path != "" || e.snapshot_path != "" do return "in-flight group retains public snapshot handle"
				} else if e.prev_snapshot_path != m.entry.prev_snapshot_path || e.snapshot_path != m.entry.snapshot_path {
					return "available group snapshot mismatch"
				}
			}
		}
		if !g.blocked && g.phase != .Denied && ledger_group_identity(g.members) != g.identity {
			return "group identity mismatch"
		}
	}
	return ""
}

// Pure read-only structural check over the live loaded ledger store (no disk I/O).
@(private = "package")
ledger_store_check :: proc() -> string {
	sync.lock(&ledger_store.mu)
	defer sync.unlock(&ledger_store.mu)
	if !ledger_store.loaded do return ""
	if ledger_store.data.groups_invalid {
		if ledger_store.reject_reason == "" do return "invalid ledger missing reject_reason"
		return ""
	}
	if ledger_store.reject_reason != "" do return "valid ledger has stale reject_reason"
	return ledger_data_check(&ledger_store.data)
}

LEDGER_RECOVERY_ERROR :: "invalid Undo recovery record; preserve ledger and backups for manual recovery"

// Comparison key only. Canonicalize an existing leaf, but never follow
// a symlink leaf. Missing destinations still reserve their spelling on APFS.
@(private = "file")
ledger_destination :: proc(path: string) -> string {
	if path == "" do return ""
	clean, _ := filepath.clean(path, context.temp_allocator)
	if clean == "/" do return clean
	key := ""
	if !memory_is_symlink_path(clean) do key = fs_real(clean)
	if key == "" do key = fmt.tprintf("%s/%s", strings.trim_right(fs_real_resolve(filepath.dir(clean)), "/"), filepath.base(clean))
	when ODIN_OS == .Darwin do return strings.to_lower(key, context.temp_allocator)
	else do return key
}

@(private = "file")
ledger_conflicts :: proc(id, path: string, policy: bool, other: Ledger_Entry, destinations: ^map[string]string = nil) -> bool {
	if id != "" && id == other.id do return true
	if path == "" || other.path == "" || (policy && ledger_is_policy(other)) do return false
	reserved := ""
	if destinations != nil do reserved = destinations^[other.path]
	if reserved == "" {
		reserved = ledger_destination(other.path)
		if destinations != nil do destinations^[other.path] = reserved
	}
	return path == "/" || reserved == "/" || within(path, reserved) || within(reserved, path)
}

@(private = "package")
ledger_write_refusal :: proc(d: ^Ledger_Data, id: string, path := "", policy := false, owner := "") -> string {
	if d.groups_invalid do return LEDGER_RECOVERY_ERROR
	destination := ""
	for g in d.groups {
		if !g.blocked && g.phase != .Restoring && g.phase != .Held do continue
		if !g.blocked && owner != "" && g.identity == owner do continue
		if destination == "" do destination = ledger_destination(path)
		for m in g.members {
			if !ledger_conflicts(id, destination, policy, m.entry) do continue
			return g.blocked ? LEDGER_RECOVERY_ERROR : "finish interrupted Undo before changing this entry"
		}
	}
	return ""
}

// Destination eligibility is transient. Never persist it as membership evidence.
@(private = "file")
ledger_undo_refusal :: proc(d: ^Ledger_Data, g: Ledger_Group, destinations: ^map[string]string) -> string {
	for m in g.members {
		e := m.entry
		policy := ledger_is_policy(e)
		path := ledger_destination(e.path)
		if err := ledger_write_refusal(d, e.id, e.path, policy, g.identity); err != "" do return err
		if g.phase == .Held || g.phase == .Restoring do continue
		for other in d.entries {
			if other.id == e.id do continue
			if ledger_conflicts(e.id, path, policy, other, destinations) do return "cannot undo: conflicting destination"
		}
	}
	return ""
}

@(private = "file")
ledger_is_policy :: proc(e: Ledger_Entry) -> bool {
	return e.kind == .Policy && strings.has_prefix(e.id, "policy:") && policy_id_valid(e.id[len("policy:"):]) && ledger_destination(e.path) == ledger_destination(runtime_policies_path())
}

// Read-side check under the domain lock. A mutating producer must also
// check its admitted draft under writer exclusion before the first write.
@(private = "package")
ledger_reserved :: proc(id: string, path := "", policy := false) -> bool {
	sync.lock(&ledger_store.mu)
	defer sync.unlock(&ledger_store.mu)
	ledger_ensure_loaded_locked()
	return ledger_write_refusal(&ledger_store.data, id, path, policy) != ""
}

// A cold launch may precede the first harness sync. Return only detached
// slugs: removal and directory traversal must run outside the ledger lock.
@(private = "package")
ledger_held_skills :: proc() -> (slugs: [dynamic]string, ok: bool) {
	sync.lock(&ledger_store.mu)
	defer sync.unlock(&ledger_store.mu)
	ledger_ensure_loaded_locked()
	if ledger_store.data.groups_invalid do return nil, false
	slugs = make([dynamic]string, context.temp_allocator)
	for g in ledger_store.data.groups {
		if !g.blocked && g.phase != .Restoring && g.phase != .Held do continue
		for m in g.members {
			slug := skill_managed_slug(m.entry.path)
			if slug == "" && g.blocked && strings.has_prefix(m.entry.id, "skill:") do slug = strings.trim_prefix(m.entry.id, "skill:")
			if skill_name_ok(slug) do append(&slugs, strings.clone(slug, context.temp_allocator))
		}
	}
	return slugs, true
}

// Emergency overlay cleanup requires writer exclusion and a reservation
// check, not capacity for another audit. Enable already owns an admission.
@(private = "package")
ledger_install_overlay_removal :: proc(target: Ledger_Target, body: string, admitted: ^Ledger_Data) -> bool {
	if admitted == nil do sync.lock(&ledger_store.write_mu)
	defer if admitted == nil do sync.unlock(&ledger_store.write_mu)
	if admitted != nil {
		if ledger_write_refusal(admitted, "", target.path) != "" do return false
	} else if ledger_reserved("", target.path) do return false
	_, err := ledger_install(target, body)
	return err == ""
}

// Superseding one available member retires that entire Undo, not just a
// suffix. An interrupted operation instead reserves every member until done.
@(private = "file")
ledger_supersede :: proc(d: ^Ledger_Data) -> bool {
	if d.groups_invalid do return false
	#reverse for g, i in d.groups {
		if g.blocked do continue // retain the original evidence, including missing entries
		// A denial belongs to a disputed handle, not whichever claimant
		// happens to be first. Retire it only after the last claimant moves.
		if g.phase == .Denied {
			kept := 0
			for m in g.members {
				if e := ledger_entry_for(d, m.entry.change_id); e != nil {
					g.members[kept] = m
					g.members[kept].entry = e^
					kept += 1
				} else {
					for &ch in d.changes do if ch.change_id == m.entry.change_id do ch.undoable = false
				}
			}
			if kept == 0 do ordered_remove(&d.groups, i)
			else do d.groups[i].members = g.members[:kept]
			continue
		}
		stale := false
		for m in g.members {
			e := ledger_entry_for(d, m.entry.change_id)
			if e == nil || e.id != m.entry.id do stale = true
		}
		if !stale do continue
		if g.phase == .Restoring || g.phase == .Held do return false
		for m in g.members do for &ch in d.changes do if ch.change_id == m.entry.change_id do ch.undoable = false
		ordered_remove(&d.groups, i)
	}
	return true
}

@(private = "file")
ledger_referenced :: proc(d: ^Ledger_Data, name: string) -> bool {
	for e in d.entries do if e.snapshot_path == name || e.prev_snapshot_path == name do return true
	for g in d.groups do for m in g.members do if m.entry.snapshot_path == name || m.entry.prev_snapshot_path == name do return true
	return false
}

// ---- serialization & parsing ----

@(private = "file")
write_ledger_entry :: proc(b: ^strings.Builder, e: Ledger_Entry, include_internal: bool, include_prev_snapshot: bool) {
	strings.write_byte(b, '{')
	strings.write_string(b, `"id":`); json_quote(b, e.id)
	strings.write_string(b, `,"kind":`); json_quote(b, LEDGER_KIND_NAMES[e.kind])
	strings.write_string(b, `,"path":`); json_quote(b, e.path)
	strings.write_string(b, `,"hash":`); json_quote(b, e.hash)
	strings.write_string(b, `,"status":`); json_quote(b, LEDGER_STATUS_NAMES[e.status])
	strings.write_string(b, `,"who":`); json_quote(b, e.who)
	strings.write_string(b, `,"why":`); json_quote(b, e.why)
	strings.write_string(b, `,"diff_summary":`); json_quote(b, e.diff_summary)
	strings.write_string(b, `,"prev_hash":`); json_quote(b, e.prev_hash)
	if include_prev_snapshot {
		strings.write_string(b, `,"prev_snapshot_path":`); json_quote(b, e.prev_snapshot_path)
	}
	if include_internal && e.snapshot_path != "" {
		strings.write_string(b, `,"snapshot_path":`); json_quote(b, e.snapshot_path)
	}
	if include_internal && e.last_oob != "" {
		strings.write_string(b, `,"last_oob":`); json_quote(b, e.last_oob)
	}
	if include_internal && e.status == .Out_Of_Band && e.pre_oob_status != .Active {
		strings.write_string(b, `,"pre_oob_status":`); json_quote(b, LEDGER_STATUS_NAMES[e.pre_oob_status])
	}
	strings.write_string(b, `,"ts":`); strings.write_i64(b, e.ts)
	strings.write_string(b, `,"change_id":`); strings.write_u64(b, e.change_id)
	strings.write_byte(b, '}')
}

@(private = "file")
write_ledger_change :: proc(b: ^strings.Builder, c: Ledger_Change) {
	strings.write_byte(b, '{')
	strings.write_string(b, `"change_id":`); strings.write_u64(b, c.change_id)
	strings.write_string(b, `,"entry_id":`); json_quote(b, c.entry_id)
	strings.write_string(b, `,"kind":`); json_quote(b, LEDGER_KIND_NAMES[c.kind])
	strings.write_string(b, `,"action":`); json_quote(b, LEDGER_ACTION_NAMES[c.action])
	strings.write_string(b, `,"who":`); json_quote(b, c.who)
	strings.write_string(b, `,"why":`); json_quote(b, c.why)
	strings.write_string(b, `,"diff_summary":`); json_quote(b, c.diff_summary)
	strings.write_string(b, `,"ts":`); strings.write_i64(b, c.ts)
	strings.write_string(b, `,"undoable":`); strings.write_string(b, c.undoable ? "true" : "false")
	if c.linked_change_id > 0 || c.bad_link {
		strings.write_string(b, `,"linked_change_id":`); strings.write_u64(b, c.linked_change_id)
	}
	if c.group_id > 0 || c.bad_group {
		strings.write_string(b, `,"group_id":`); strings.write_u64(b, c.group_id)
	}
	strings.write_byte(b, '}')
}

@(private = "package")
ledger_serialize :: proc(d: ^Ledger_Data, allocator := context.temp_allocator) -> string {
	b := strings.builder_make(allocator)
	fmt.sbprintf(&b, `{{"v":%d,"next_change_id":%d,"entries":[`, LEDGER_VERSION, d.next_change_id)
	for e, i in d.entries {
		if i > 0 do strings.write_byte(&b, ',')
		write_ledger_entry(&b, e, include_internal = true, include_prev_snapshot = true)
	}
	strings.write_string(&b, `],"changes":[`)
	for c, i in d.changes {
		if i > 0 do strings.write_byte(&b, ',')
		write_ledger_change(&b, c)
	}
	strings.write_byte(&b, ']')
	ledger_write_groups(&b, d.groups[:])
	strings.write_byte(&b, '}')
	return strings.to_string(b)
}

// Parses and validates a ledger.json body into `allocator` (typically a virtual.Arena).
// Fails closed on any shape, depth, type, enum, duplicate-id, backup-name, or hash error.
ledger_parse :: proc(body: string, allocator := context.allocator) -> (out: Ledger_Data, ok: bool, why: string) {
	if len(body) > LEDGER_FILE_CAP || !json_shape_ok(body, 32 * LEDGER_MAX_ENTRIES + 16 * LEDGER_MAX_CHANGES + 128) {
		return {}, false, "too large or too deep"
	}
	v, jerr := jg.parse_string(body, .JSON, true, context.temp_allocator, max_depth = LEDGER_MAX_DEPTH)
	if jerr != nil do return {}, false, "invalid JSON"
	root, is_obj := v.(json.Object)
	if !is_obj do return {}, false, "not an object"

	ver, vok := root["v"].(json.Integer)
	if !vok || ver != LEDGER_VERSION do return {}, false, "unknown version"
	ncid, nok := root["next_change_id"].(json.Integer)
	if !nok || ncid < 0 do return {}, false, "bad next_change_id"

	entries_val, eok := root["entries"].(json.Array)
	if !eok || len(entries_val) > LEDGER_MAX_ENTRIES do return {}, false, "bad entries"
	changes_val, cok := root["changes"].(json.Array)
	if !cok || len(changes_val) > LEDGER_MAX_CHANGES do return {}, false, "bad changes"

	entries := make([dynamic]Ledger_Entry, 0, len(entries_val), allocator)
	changes := make([dynamic]Ledger_Change, 0, len(changes_val), allocator)

	seen := make(map[string]bool, len(entries_val), context.temp_allocator)
	for item in entries_val {
		o, ook := item.(json.Object)
		if !ook do return {}, false, "bad entry"
		id, id_ok := o["id"].(json.String)
		kstr, k_ok := o["kind"].(json.String)
		path, p_ok := o["path"].(json.String)
		hstr, h_ok := o["hash"].(json.String)
		sstr, s_ok := o["status"].(json.String)
		who, w_ok := o["who"].(json.String)
		why_s, why_ok := o["why"].(json.String)
		diff_s, diff_ok := o["diff_summary"].(json.String)
		phstr, ph_ok := o["prev_hash"].(json.String)
		psp, psp_ok := o["prev_snapshot_path"].(json.String)
		ts, ts_ok := o["ts"].(json.Integer)
		cid, cid_ok := o["change_id"].(json.Integer)
		if !id_ok || !k_ok || !p_ok || !h_ok || !s_ok || !w_ok || !why_ok || !diff_ok || !ph_ok || !psp_ok || !ts_ok || !cid_ok {
			return {}, false, "missing or wrong entry field"
		}
		if id == "" || len(id) > LEDGER_ID_MAX || seen[string(id)] do return {}, false, "bad or duplicate entry id"
		if len(path) > LEDGER_PATH_MAX || len(who) > LEDGER_WHO_MAX || len(why_s) > LEDGER_WHY_MAX || len(diff_s) > LEDGER_ENTRY_DIFF_MAX {
			return {}, false, "entry field exceeds cap"
		}
		seen[string(id)] = true
		kind, kok := ledger_kind_parse(string(kstr))
		status, stok := ledger_status_parse(string(sstr))
		if !kok || !stok do return {}, false, "bad entry kind or status"
		if !ledger_hex64_ok(string(hstr)) do return {}, false, "bad entry hash"
		if phstr != "" && !ledger_hex64_ok(string(phstr)) do return {}, false, "bad prev_hash"
		if !ledger_backup_name_ok(string(psp)) do return {}, false, "bad prev_snapshot_path"
		if cid < 0 do return {}, false, "bad change_id"
		snap_s := ""
		if sv, has_s := o["snapshot_path"]; has_s {
			ss, ss_ok := sv.(json.String)
			if !ss_ok || !ledger_backup_name_ok(string(ss)) do return {}, false, "bad snapshot_path"
			snap_s = string(ss)
		}
		oob_s := ""
		if ov, has_o := o["last_oob"]; has_o {
			os_, os_ok := ov.(json.String)
			if !os_ok || !ledger_oob_ok(string(os_)) do return {}, false, "bad last_oob"
			oob_s = string(os_)
		}
		pre_oob := Ledger_Status.Active
		if pv, has_p := o["pre_oob_status"]; has_p {
			ps, ps_ok := pv.(json.String)
			pst, pst_ok := ledger_status_parse(string(ps))
			if !ps_ok || !pst_ok || pst == .Out_Of_Band do return {}, false, "bad pre_oob_status"
			pre_oob = pst
		}
		append(&entries, Ledger_Entry {
			id                 = strings.clone(string(id), allocator),
			kind               = kind,
			path               = strings.clone(string(path), allocator),
			hash               = strings.clone(string(hstr), allocator),
			status             = status,
			who                = strings.clone(string(who), allocator),
			why                = strings.clone(string(why_s), allocator),
			diff_summary       = strings.clone(string(diff_s), allocator),
			prev_hash          = strings.clone(string(phstr), allocator),
			prev_snapshot_path = strings.clone(string(psp), allocator),
			snapshot_path      = strings.clone(snap_s, allocator),
			last_oob           = strings.clone(oob_s, allocator),
			pre_oob_status     = pre_oob,
			ts                 = i64(ts),
			change_id          = u64(cid),
		})
	}

	for item in changes_val {
		o, ook := item.(json.Object)
		if !ook do return {}, false, "bad change"
		cid, cid_ok := o["change_id"].(json.Integer)
		eid, eid_ok := o["entry_id"].(json.String)
		kstr, k_ok := o["kind"].(json.String)
		astr, a_ok := o["action"].(json.String)
		who, w_ok := o["who"].(json.String)
		why_s, why_ok := o["why"].(json.String)
		diff_s, diff_ok := o["diff_summary"].(json.String)
		ts, ts_ok := o["ts"].(json.Integer)
		undo, u_ok := o["undoable"].(json.Boolean)
		if !cid_ok || !eid_ok || !k_ok || !a_ok || !w_ok || !why_ok || !diff_ok || !ts_ok || !u_ok {
			return {}, false, "missing or wrong change field"
		}
		if cid < 0 || eid == "" || len(eid) > LEDGER_ID_MAX || len(who) > LEDGER_WHO_MAX || len(why_s) > LEDGER_WHY_MAX || len(diff_s) > LEDGER_CHANGE_DIFF_MAX {
			return {}, false, "bad change field"
		}
		kind, kok := ledger_kind_parse(string(kstr))
		action, aok := ledger_action_parse(string(astr))
		if !kok || !aok do return {}, false, "bad change kind or action"
		linked_cid: u64 = 0
		bad_link := false
		if val, has := o["linked_change_id"]; has {
			lcid, lok := val.(json.Integer)
			if lok && lcid > 0 do linked_cid = u64(lcid)
			else do bad_link = true
		}
		group_id: u64 = 0
		bad_group := false
		if val, has := o["group_id"]; has {
			gid, gok := val.(json.Integer)
			if gok && gid > 0 do group_id = u64(gid)
			else do bad_group = true
		}
		append(&changes, Ledger_Change {
			change_id        = u64(cid),
			entry_id         = strings.clone(string(eid), allocator),
			kind             = kind,
			action           = action,
			who              = strings.clone(string(who), allocator),
			why              = strings.clone(string(why_s), allocator),
			diff_summary     = strings.clone(string(diff_s), allocator),
			ts               = i64(ts),
			undoable         = bool(undo),
			linked_change_id = linked_cid,
			group_id         = group_id,
			bad_link         = bad_link,
			bad_group        = bad_group,
		})
	}

	out = Ledger_Data{next_change_id = u64(ncid), entries = entries, changes = changes}
	if val, has := root["undo_v1"]; has {
		raw, typed := val.(json.String)
		out.groups_invalid = !typed || !ledger_read_groups(&out, string(raw), allocator)
	}
	return out, true, ""
}

// Receipts require positive proof from disk, never the writer cache. Parse once
// per Inbox list, and again under admission when the user confirms a receipt.
@(private = "package")
ledger_patch_disk :: proc() -> Ledger_Data {
	body, ok, _ := ledger_read_file(ledger_file_path())
	if !ok do return {}
	d, valid, _ := ledger_parse(body, context.temp_allocator)
	if !valid || d.groups_invalid do return {}
	return d
}

// Use the same classifier and sealed identity (including both random snapshot
// names and the graduation operation) before execution and after cold reload.
// Legacy inference and an evicted or contradictory change row are not proof.
@(private = "package")
ledger_patch_identity :: proc(d: ^Ledger_Data, cid: u64) -> (Ledger_Entry, string) {
	e := ledger_entry_for(d, cid)
	ch := ledger_change_for(d, cid)
	if e == nil || ch == nil || e.kind != .Skill || ledger_group_for(d, cid) == nil do return {}, ""
	g, err := ledger_undo_group(d, e^)
	if err != "" || g.phase != .Available || len(g.members) != 1 do return {}, ""
	if g.members[0].op != .Skill_Patch && g.members[0].op != .Skill_Patch_Carry do return {}, ""
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, g.identity)
	write_ledger_change(&b, ch^)
	sum := token_hash(strings.to_string(b))
	return e^, string(hex.encode(sum[:], context.temp_allocator))
}

// ---- persistence (locked) ----

@(private = "file")
ledger_load_locked :: proc() {
	path := ledger_file_path()
	a := ledger_arena_reset_locked()
	ledger_store.loaded = true
	ledger_store.load_epoch += 1
	delete(ledger_store.reject_reason, runtime.heap_allocator())
	ledger_store.reject_reason = ""
	body, ok, why := ledger_read_file(path)
	if path == "" do why = "data directory unavailable"
	if !ok && why == "missing" do return
	if ok {
		parsed, valid, reason := ledger_parse(body, a)
		if valid {
			ledger_store.data = parsed
			if !parsed.groups_invalid do return
			why = LEDGER_RECOVERY_ERROR
		} else do why = reason
	}
	ledger_store.data.groups_invalid = true
	ledger_store.reject_reason = strings.clone(why, runtime.heap_allocator())
}

@(private = "file")
ledger_ensure_loaded_locked :: proc() {
	if !ledger_store.loaded || ledger_store.data.groups_invalid do ledger_load_locked()
}

// Retry once at the boundary of a scan, not once per skill or policy.
@(private = "package")
ledger_authority :: proc() -> (generation: u64, ok: bool) {
	sync.lock(&ledger_store.mu)
	defer sync.unlock(&ledger_store.mu)
	ledger_ensure_loaded_locked()
	return ledger_store.load_epoch, !ledger_store.data.groups_invalid
}

// Pair even a failed begin with end. Always acquire any producer locks
// before this one. Do not call a lock-taking writer inside this interval.
@(private = "package")
ledger_begin_admission :: proc(capacity: ^bool = nil) -> (Ledger_Data, string) {
	sync.lock(&ledger_store.write_mu)
	sync.lock(&ledger_store.mu)
	defer sync.unlock(&ledger_store.mu)
	ledger_ensure_loaded_locked()
	if ledger_store.data.groups_invalid do return {}, LEDGER_RECOVERY_ERROR
	// Only the detached rows belong to the caller. Large JSON parse
	// scratch must not accumulate across repeated producer admissions.
	owner := context.temp_allocator
	arena: virtual.Arena
	_ = virtual.arena_init_growing(&arena)
	defer virtual.arena_destroy(&arena)
	context.temp_allocator = virtual.arena_allocator(&arena)
	d, err := ledger_publication(ledger_serialize(&ledger_store.data), owner, capacity)
	if err != "" do return {}, strings.clone(err, owner)
	ledger_store.admission += 1
	d.admission = ledger_store.admission
	return d, ""
}

@(private = "package")
ledger_end_admission :: proc() {
	ledger_store.admission += 1
	sync.unlock(&ledger_store.write_mu)
}

// The admission contract for multi-publication writers: hold write_mu from
// snapshot through execution, apply the same deltas to a private Ledger_Data
// and admit EVERY resulting publication before making any target changes.
// Use the actual v1 parser, including shape, depth and signed integer limits.
@(private = "package")
ledger_admit :: proc(d: ^Ledger_Data, capacity: ^bool = nil) -> string {
	arena: virtual.Arena
	_ = virtual.arena_init_growing(&arena)
	defer virtual.arena_destroy(&arena)
	context.temp_allocator = virtual.arena_allocator(&arena)
	if !ledger_supersede(d) do return "invalid or interrupted Undo recovery record"
	_, err := ledger_publication(ledger_serialize(d), context.temp_allocator, capacity)
	return err
}

// Validate the exact bytes with the startup reader before replacing readable history.
// Path and body live outside the store arena; either failure reloads the prior disk state.
@(private = "file")
ledger_publication :: proc(body: string, a: runtime.Allocator, capacity: ^bool = nil) -> (Ledger_Data, string) {
	parsed, ok, _ := ledger_parse(body, a)
	if !ok {
		if capacity != nil do capacity^ = true
		return {}, "ledger capacity exceeded"
	}
	if parsed.groups_invalid do return {}, "invalid Undo recovery record"
	for e in parsed.entries do if e.change_id > parsed.next_change_id do return {}, "inconsistent ledger counter"
	for c in parsed.changes do if c.change_id > parsed.next_change_id do return {}, "inconsistent ledger counter"
	// Any intervening publication must leave room to materialize every
	// outstanding decision. Project actual history eviction and seals too.
	for g in parsed.groups {
		if g.blocked || (g.phase != .Held && g.phase != .Restoring) do continue
		future, _, _ := ledger_parse(body, context.temp_allocator)
		for pending in parsed.groups {
			if pending.blocked || (pending.phase != .Held && pending.phase != .Restoring) do continue
			if future.next_change_id > u64(max(i64)) - u64(len(pending.members)) {
				if capacity != nil do capacity^ = true
				return {}, "ledger capacity exceeded"
			}
			final := pending
			if pending.phase == .Restoring do final.completed, final.actor = time.time_to_unix(time.now()), "user (web)"
			ledger_transition(&future, final, .Released, context.temp_allocator)
			// Do not retain a parsed history for each pending decision.
			arena: virtual.Arena
			_ = virtual.arena_init_growing(&arena)
			defer virtual.arena_destroy(&arena)
			{
				context.temp_allocator = virtual.arena_allocator(&arena)
				projected, fits, _ := ledger_parse(ledger_serialize(&future), context.temp_allocator)
				if !fits || projected.groups_invalid {
					if capacity != nil do capacity^ = true
					return {}, "ledger capacity exceeded"
				}
			}
		}
		break
	}
	return parsed, ""
}

@(private = "file")
ledger_sync_directory_fd :: proc(fd: posix.FD) -> bool {
	if ledger_sync_fail_hook != nil && ledger_sync_fail_hook() do return false
	return posix.fsync(fd) == .OK
}

@(private = "package")
ledger_sync_dir :: proc(path: string) -> bool {
	fd := posix.open(strings.clone_to_cstring(filepath.dir(path), context.temp_allocator), {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if fd < 0 do return false
	defer posix.close(fd)
	return ledger_sync_directory_fd(fd)
}

// Only Rejected permits rollback/discard of staged snapshots. Visible with
// an error means rename succeeded but directory durability is uncertain.
Ledger_Publication :: enum {Rejected, Visible, Durable}

@(private = "file")
ledger_commit_locked :: proc(durable := false) -> (outcome: Ledger_Publication, why: string) {
	defer if why != "" do ledger_load_locked()
	path := ledger_file_path()
	if path == "" do return .Rejected, "no data dir"
	if !ledger_supersede(&ledger_store.data) do return .Rejected, "invalid or interrupted Undo recovery record"
	body := ledger_serialize(&ledger_store.data, context.temp_allocator)
	a := ledger_arena_reset_locked()
	parsed, err := ledger_publication(body, a)
	if err != "" do return .Rejected, err
	if wok, wwhy := ledger_write_atomic(path, body); !wok do return .Rejected, wwhy
	ledger_store.data = parsed
	if !durable do return .Visible, ""
	if !ledger_sync_dir(path) do return .Visible, "cannot sync ledger directory"
	return .Durable, ""
}

// The rows share immutable strings, but supersession can compact a
// denial's member slice in place. Keep that evidence independent too.
@(private = "file")
ledger_snapshot_state :: proc(d: ^Ledger_Data, a: runtime.Allocator) -> Ledger_Data {
	before := Ledger_Data{
		next_change_id = d.next_change_id,
		groups_invalid = d.groups_invalid,
		entries = make([dynamic]Ledger_Entry, len(d.entries), a),
		changes = make([dynamic]Ledger_Change, len(d.changes), a),
		groups = make([dynamic]Ledger_Group, len(d.groups), a),
	}
	copy(before.entries[:], d.entries[:])
	copy(before.changes[:], d.changes[:])
	copy(before.groups[:], d.groups[:])
	for &g in before.groups do g.members = slice.clone(g.members, a)
	return before
}

// Compare the actual membership proofs on either side of one mutation.
// Probe without applying any seals: one entry's decision must not become
// evidence for the next. Destination and backup eligibility are transient.
@(private = "file")
ledger_seal_delta :: proc(before, after: ^Ledger_Data, a: runtime.Allocator) {
	if !ledger_supersede(after) do return
	scratch: virtual.Arena
	_ = virtual.arena_init_growing(&scratch)
	defer virtual.arena_destroy(&scratch)
	context.temp_allocator = virtual.arena_allocator(&scratch)
	untouched := make(map[string]u64, context.temp_allocator)
	for e in before.entries do untouched[e.id] = e.change_id
	handled := make(map[u64]bool, context.temp_allocator)
	deny := make([dynamic]Ledger_Entry, context.temp_allocator)
	seal := make([dynamic][]Ledger_Member, context.temp_allocator)
	retire := make(map[u64]bool, context.temp_allocator)
	for e in after.entries {
		cid := e.change_id
		if cid == 0 || untouched[e.id] != cid || handled[cid] do continue
		if (e.status == .Out_Of_Band ? e.snapshot_path : e.prev_snapshot_path) == "" do continue
		known := ledger_group_for(after, cid)
		if known != nil && (known.phase != .Available || known.blocked) do continue
		prior, prior_err := ledger_undo_group(before, e)
		current, current_err := ledger_undo_group(after, e)
		if prior_err != "" {
			if current_err == "" do append(&deny, e)
			handled[cid] = true
			continue
		}
		for m in prior.members do handled[m.entry.change_id] = true
		if known != nil || (current_err == "" && prior.identity == current.identity) do continue
		intact := true
		for m in prior.members {
			other := ledger_entry_for(after, m.entry.change_id)
			if other == nil || other.id != m.entry.id {
				intact = false
				break
			}
		}
		if intact {
			append(&seal, prior.members)
		} else {
			// A genuine replacement retires the entire original move.
			for m in prior.members do retire[m.entry.change_id] = true
		}
	}
	for e in deny {
		if known := ledger_group_for(after, e.change_id); known != nil {
			known.phase = .Denied
		} else {
			ledger_add_group(after, []Ledger_Member{{entry = e}}, a)
			after.groups[len(after.groups)-1].phase = .Denied
		}
	}
	for members in seal do ledger_add_group(after, members, a)
	for &ch in after.changes do if retire[ch.change_id] do ch.undoable = false
}

@(private = "file")
ledger_append_change :: proc(d: ^Ledger_Data, c: Ledger_Change, a: runtime.Allocator) {
	append(&d.changes, Ledger_Change {
		change_id        = c.change_id,
		entry_id         = strings.clone(c.entry_id, a),
		kind             = c.kind,
		action           = c.action,
		who              = strings.clone(c.who, a),
		why              = strings.clone(c.why, a),
		diff_summary     = strings.clone(c.diff_summary, a),
		ts               = c.ts,
		undoable         = c.undoable,
		linked_change_id = c.linked_change_id,
		group_id         = c.group_id,
	})
	if len(d.changes) > LEDGER_MAX_CHANGES {
		remove_range(&d.changes, 0, len(d.changes) - LEDGER_MAX_CHANGES)
	}
}

// ---- core internal API (used by ledger_record command & Wave 3 writers) ----

Ledger_Record_Item :: struct {
	id:           string,
	kind:         Ledger_Kind,
	path:         string,
	who:          string,
	why:          string,
	diff_summary: string,
	status:       Ledger_Status, // default .Active
	action:       Ledger_Action, // default .Recorded
	skill_patch:  Ledger_Operation, // explicit operation, never inferred from display text
	link_pair:    bool,          // when 2 items in a batch both set link_pair, mutually link their change_ids for paired undo
	link_group:   bool,          // when every item (>= 2) sets link_group, one undo restores them all: 2 items are stored exactly like link_pair; 3+ get group_id = the first change_id and linked_change_id = LEDGER_LINK_POISON
}

// One publication, valid only in its creating admission interval. Entries
// are in input order and include the exact handles, hashes and snapshot
// names a producer can persist before its first target write.
@(private = "package")
Ledger_Record_Plan :: struct {
	op:        Ledger_Operation,
	admission: u64,
	entries:   []Ledger_Entry,
	items:     []Ledger_Record_Item,
	reused:    []Ledger_Target, // verified, previously published snapshots
	dropped:   [dynamic]string,
}

// Apply the same frozen rows to the detached preview and, after checking
// the files, to the store immediately before its parse-before-write commit.
@(private = "file")
ledger_apply_batch :: proc(d: ^Ledger_Data, plan: Ledger_Record_Plan, a: runtime.Allocator) {
	if len(plan.entries) == 0 do return
	scratch: virtual.Arena
	_ = virtual.arena_init_growing(&scratch)
	defer virtual.arena_destroy(&scratch)
	before := ledger_snapshot_state(d, virtual.arena_allocator(&scratch))
	linked := len(plan.items) >= 2
	for item in plan.items do if !item.link_group do linked = false
	if len(plan.items) == 2 && plan.items[0].link_pair && plan.items[1].link_pair do linked = true
	members := make([dynamic]Ledger_Member, context.temp_allocator)
	for e, i in plan.entries {
		item := plan.items[i]
		d.next_change_id = e.change_id
		replaced := false
		for &old in d.entries {
			if old.id != e.id do continue
			old = e
			replaced = true
			for &ch in d.changes do if ch.entry_id == e.id do ch.undoable = false
			break
		}
		if !replaced do append(&d.entries, e)
		if e.prev_snapshot_path != "" {
			m := Ledger_Member{e, item.skill_patch != .Replace ? item.skill_patch : plan.op, item.action}
			if linked do append(&members, m)
			else do ledger_add_group(d, []Ledger_Member{m}, a)
		}
		linked_cid, group_id: u64
		if linked && len(plan.entries) == 2 {
			linked_cid = plan.entries[1-i].change_id
		} else if linked {
			linked_cid = LEDGER_LINK_POISON
			group_id = plan.entries[0].change_id
		}
		ledger_append_change(d, Ledger_Change {
			change_id        = e.change_id,
			entry_id         = e.id,
			kind             = e.kind,
			action           = item.action,
			who              = e.who,
			why              = e.why,
			diff_summary     = item.diff_summary,
			ts               = e.ts,
			undoable         = e.prev_snapshot_path != "",
			linked_change_id = linked_cid,
			group_id         = group_id,
		}, a)
	}
	if len(members) == len(plan.entries) do ledger_add_group(d, members[:], a)
	ledger_seal_delta(&before, d, a)
}

// Plan each publication on the same detached data in order. Supply the
// exact post-write bytes (including empty baselines); nil audits existing
// files or directories. Any error discards the entire draft, not a suffix.
@(private = "package")
ledger_plan_batch :: proc(d: ^Ledger_Data, items: []Ledger_Record_Item, contents: []string, capacity: ^bool = nil) -> (Ledger_Record_Plan, string) {
	return ledger_plan_records(d, items, contents, capacity, nil)
}

@(private = "package")
ledger_plan_records :: proc(d: ^Ledger_Data, items: []Ledger_Record_Item, contents: []string, capacity: ^bool, directory_files: map[string]string, edits: []Ledger_File_Edit = nil, logical := false) -> (plan: Ledger_Record_Plan, err: string) {
	if d.admission == 0 || d.admission != ledger_store.admission do return {}, "expired ledger admission"
	defer if err != "" do ledger_store.admission += 1 // a rejected suffix invalidates its prefix
	if contents != nil && len(contents) != len(items) do return {}, "missing ledger file contents"
	if len(items) == 0 do return {}, ""
	for item, i in items {
		if item.id == "" || len(item.id) > LEDGER_ID_MAX do return {}, "invalid ledger id"
		if item.path == "" || !strings.has_prefix(item.path, "/") || strings.index_byte(item.path, 0) >= 0 || len(item.path) > LEDGER_PATH_MAX {
			return {}, "path must be an absolute path"
		}
		for j in 0 ..< i do if items[j].id == item.id do return {}, "duplicate ledger id in batch"
	}

	a := context.temp_allocator
	plan = Ledger_Record_Plan{
		admission = d.admission,
		entries   = make([]Ledger_Entry, len(items), a),
		items     = slice.clone(items, a),
		dropped   = make([dynamic]string, a),
	}
	if edits != nil do plan.reused = make([]Ledger_Target, len(items), a)
	cred: Ledger_Cred_Snap
	if contents != nil do ledger_cred_snap_init(&cred)
	defer if contents != nil do ledger_cred_snap_destroy(&cred)
	now := time.now()._nsec / 1_000_000_000
	for &item, i in plan.items {
		item.path, _ = filepath.clean(item.path, a)
		canon := fs_real_resolve(item.path)
		if canon == "" || len(canon) > LEDGER_PATH_MAX do return {}, "cannot verify canonical path"
		if item.kind == .Policy && strings.has_prefix(item.id, "policy:") && ledger_destination(canon) == ledger_destination(runtime_policies_path()) do return {}, "use the logical policy writer"
		if why := ledger_write_refusal(d, item.id, canon); why != "" do return {}, why
		digest := ""
		is_dir := false
		if contents == nil {
			ok: bool
			why: string
			digest, is_dir, ok, why = ledger_hash_path(item.path, expect_canon = canon, snapshot = true, replacements = directory_files)
			if !ok do return {}, why
		} else {
			if len(contents[i]) > LEDGER_BACKUP_MAX {
				if capacity != nil do capacity^ = true
				return {}, "file exceeds backup snapshot size cap"
			}
			fd, st, _, ok, why := ledger_open_checked(item.path, &cred, expect_canon = canon)
			if ok {
				posix.close(fd)
				if edits != nil && !edits[i].exists do return {}, "destination already exists"
				if !posix.S_ISREG(st.st_mode) do return {}, "not a regular file"
			} else if why != "missing" do return {}, why
			else if ledger_path_is_secret(canon, &cred, a) do return {}, "credential or secret path refused"
			digest = ledger_payload_hash(LEDGER_FILE_DOMAIN, contents[i], a)
		}
		e := &plan.entries[i]
		e^ = Ledger_Entry{
			id           = strings.clone(item.id, a),
			kind         = item.kind,
			path         = canon,
			hash         = digest,
			status       = item.status,
			who          = item.who != "" ? ledger_sanitize_text(item.who, LEDGER_WHO_MAX) : "user",
			why          = ledger_sanitize_text(item.why, LEDGER_WHY_MAX),
			diff_summary = ledger_sanitize_text(item.diff_summary, LEDGER_ENTRY_DIFF_MAX),
			ts           = now,
			change_id    = d.next_change_id + u64(i) + 1,
		}
		item.diff_summary = ledger_sanitize_text(item.diff_summary, LEDGER_CHANGE_DIFF_MAX)
		if !is_dir && !logical do e.snapshot_path = ledger_snapshot_name(now)
		if edits != nil && (edits[i].exists || edits[i].seed_empty) {
			e.prev_hash = ledger_payload_hash(LEDGER_FILE_DOMAIN, edits[i].before, a)
			e.prev_snapshot_path = ledger_snapshot_name(now)
		}
		for old in d.entries {
			if old.id != e.id do continue
			if old.prev_snapshot_path != "" do append(&plan.dropped, old.prev_snapshot_path)
			if edits == nil && !logical {
				e.prev_hash = old.hash
				if !is_dir do e.prev_snapshot_path = old.snapshot_path
			} else if edits != nil && edits[i].exists && old.kind == e.kind && old.path == canon && old.hash == e.prev_hash && old.snapshot_path != "" {
				// A matching id is insufficient. Only reuse an intact, readable
				// snapshot of the exact bytes this producer is about to change.
				path := fmt.tprintf("%s/%s", fs_real_resolve(ledger_backups_dir()), old.snapshot_path)
				if t, why := ledger_capture_target(path); why == "" && t.digest == e.prev_hash && t.file.st_nlink == 1 {
					e.prev_snapshot_path = old.snapshot_path
					plan.reused[i] = t
				}
			}
			if old.snapshot_path != "" && old.snapshot_path != e.prev_snapshot_path do append(&plan.dropped, old.snapshot_path)
			break
		}
	}
	ledger_apply_batch(d, plan, a)
	if !logical {
		if why := ledger_admit(d, capacity); why != "" do return {}, why
	}
	return plan, ""
}

// Publish only in planning order under uninterrupted write_mu exclusion.
// Stream the checked target into its reserved snapshot and require the
// planned identity, never substitute a different file or a different hash.
@(private = "package")
ledger_publish_batch :: proc(plan: Ledger_Record_Plan, uncertain: ^bool = nil) -> (err: string) {
	if len(plan.entries) == 0 do return ""
	if plan.admission == 0 || plan.admission != ledger_store.admission do return "expired ledger admission"
	defer if err != "" do ledger_store.admission += 1
	bdfd: posix.FD = -1
	defer if bdfd >= 0 do posix.close(bdfd)
	created := make([dynamic]Ledger_Target, context.temp_allocator)
	defer if err != "" && (uncertain == nil || !uncertain^) do for t in created {
		name := strings.clone_to_cstring(t.path, context.temp_allocator)
		if ledger_same_file(bdfd, name, t.file) do posix.unlinkat(bdfd, name, {})
	}
	for e, i in plan.entries {
		bak: posix.FD = -1
		if e.snapshot_path != "" {
			if bdfd < 0 {
				ok: bool
				why: string
				bdfd, ok, why = ledger_open_backups_dir()
				if !ok do return fmt.tprintf("cannot open ledger-backups: %s", why)
			}
			name := strings.clone_to_cstring(e.snapshot_path, context.temp_allocator)
			bak = posix.openat(bdfd, name, {.WRONLY, .CREAT, .EXCL, .NOFOLLOW, .CLOEXEC}, {.IRUSR, .IWUSR})
			if bak < 0 do return "cannot create backup snapshot"
		}
		digest, is_dir, ok, why := ledger_hash_path(plan.items[i].path, expect_canon = e.path, backup_fd = bak)
		if bak >= 0 {
			synced := ok && posix.fsync(bak) == .OK
			st: posix.stat_t
			verified := posix.fstat(bak, &st) == .OK && ledger_same_file(bdfd, strings.clone_to_cstring(e.snapshot_path, context.temp_allocator), st)
			posix.close(bak)
			if !verified do return "backup snapshot changed"
			append(&created, Ledger_Target{path = e.snapshot_path, file = st})
			if ok && !synced do return "cannot sync backup snapshot"
		}
		if !ok do return why
		if is_dir != (e.snapshot_path == "") || digest != e.hash do return "ledger target changed after planning"
	}

	if uncertain != nil && bdfd >= 0 && posix.fsync(bdfd) != .OK do return "cannot sync backup directory"
	outcome, why := ledger_commit_prepared(plan, durable = uncertain != nil)
	if outcome == .Rejected do return fmt.tprintf("cannot save ledger: %s", why)
	if uncertain != nil && outcome != .Durable {
		uncertain^ = true
		return fmt.tprintf("cannot confirm ledger: %s", why)
	}
	ledger_drop_unused(plan.dropped[:])
	return ""
}

@(private = "file")
ledger_commit_prepared :: proc(plan: Ledger_Record_Plan, durable := false, baseline: Ledger_Record_Plan = {}) -> (Ledger_Publication, string) {
	sync.lock(&ledger_store.mu)
	defer sync.unlock(&ledger_store.mu)
	if plan.admission != ledger_store.admission || ledger_store.data.next_change_id + 1 + u64(len(baseline.entries)) != plan.entries[0].change_id do return .Rejected, "ledger publication out of order"
	owner := context.temp_allocator
	arena: virtual.Arena
	_ = virtual.arena_init_growing(&arena)
	defer virtual.arena_destroy(&arena)
	context.temp_allocator = virtual.arena_allocator(&arena)
	if len(baseline.entries) > 0 do ledger_apply_batch(&ledger_store.data, baseline, ledger_arena_alloc_locked())
	ledger_apply_batch(&ledger_store.data, plan, ledger_arena_alloc_locked())
	outcome, why := ledger_commit_locked(durable)
	return outcome, strings.clone(why, owner)
}

// Under writer exclusion, after confirmed publication only.
@(private = "file")
ledger_drop_unused :: proc(names: []string) {
	if len(names) == 0 do return
	bdfd, ok, _ := ledger_open_backups_dir()
	if !ok do return
	defer posix.close(bdfd)
	for name in names {
		if name == "" || !ledger_backup_name_ok(name) || ledger_referenced(&ledger_store.data, name) do continue
		posix.unlinkat(bdfd, strings.clone_to_cstring(name, context.temp_allocator), {})
	}
}

// Producer inputs and plans live in the admission owner's temporary arena.
// All publications must be planned before executing any member. In a mixed
// batch the previous bytes may be the output of an earlier planned edit.
@(private = "package")
Ledger_File_Edit :: struct {
	item:         Ledger_Record_Item,
	root:         string,
	before:       string,
	after:        string,
	exists:       bool,
	baseline_why: string,
	seed_empty:   bool,
	force_baseline: bool, // AGENTS.md records untracked and out-of-band input
}

@(private = "package")
Ledger_File_Plan :: struct {
	edits:          []Ledger_File_Edit,
	baseline, edit: Ledger_Record_Plan,
}

@(private = "package")
ledger_plan_files :: proc(d: ^Ledger_Data, edits: []Ledger_File_Edit, capacity: ^bool = nil) -> (plan: Ledger_File_Plan, err: string) {
	defer if err != "" && ledger_store.admission == d.admission do ledger_store.admission += 1
	plan.edits = slice.clone(edits, context.temp_allocator)
	items := make([]Ledger_Record_Item, len(edits), context.temp_allocator)
	contents := make([]string, len(edits), context.temp_allocator)
	bases := make([dynamic]Ledger_Record_Item, context.temp_allocator)
	previous := make([dynamic]string, context.temp_allocator)
	for f, i in edits {
		if len(f.after) > MEMORY_WRITE_FILE_MAX || len(f.before) > MEMORY_WRITE_FILE_MAX {
			if capacity != nil do capacity^ = true
			return {}, "file exceeds reader size cap"
		}
		path := f.item.path
		parent := filepath.dir(path)
		if f.root == "" || memory_path_has_dotdot(path) || strings.contains_any(filepath.base(path), "/\\") ||
		   memory_is_symlink_path(f.root) || memory_is_symlink_path(parent) || !within(fs_real_resolve(parent), fs_real_resolve(f.root)) {
			return {}, "refused write outside producer directory"
		}
		items[i], contents[i] = f.item, f.after
		if f.baseline_why == "" || (!f.exists && !f.seed_empty) || (!f.force_baseline && ledger_data_has_entry(d, f.item.id)) do continue
		append(&bases, Ledger_Record_Item{id = f.item.id, kind = f.item.kind, path = path, who = "baseline", why = f.baseline_why, diff_summary = "baseline"})
		append(&previous, f.before)
	}
	// Allocate the historical baseline handles, but never publish this intermediate image.
	plan.baseline, err = ledger_plan_records(d, bases[:], previous[:], capacity, nil, logical = true)
	if err != "" do return {}, err
	plan.edit, err = ledger_plan_records(d, items, contents, capacity, nil, edits)
	return
}

// No target (even an empty seed) is installed until every required
// snapshot is written and verified. Keep the inode as well as its digest:
// a later occupant of a reserved name is not ours to remove.
@(private = "package")
Ledger_File_Stage :: struct {
	fd:      posix.FD,
	created: [dynamic]Ledger_Target,
	retain:  bool,
}

@(private = "package")
ledger_end_files :: proc(stage: ^Ledger_File_Stage) {
	if stage.fd < 0 do return
	defer posix.close(stage.fd)
	if stage.retain do return
	for t in stage.created {
		if ledger_matches_target(stage.fd, t) do posix.unlinkat(stage.fd, strings.clone_to_cstring(filepath.base(t.path), context.temp_allocator), {})
	}
}

@(private = "package")
ledger_stage_files :: proc(plan: Ledger_File_Plan, stage: ^Ledger_File_Stage) -> string {
	stage.fd = -1
	first := len(plan.baseline.entries) > 0 ? plan.baseline : plan.edit
	if plan.edit.admission == 0 || plan.edit.admission != ledger_store.admission do return "expired ledger admission"
	if first.entries[0].change_id != ledger_store.data.next_change_id + 1 do return "ledger publication out of order"
	fd, ok, why := ledger_open_backups_dir()
	if !ok do return why
	stage.fd = fd
	stage.created = make([dynamic]Ledger_Target, context.temp_allocator)
	dir := fd_real_path(fd)
	if dir == "" do return "cannot verify backup directory"
	for e, i in plan.edit.entries {
		for name, j in ([2]string{e.prev_snapshot_path, e.snapshot_path}) {
			if name == "" do continue
			if j == 0 && plan.edit.reused[i].path != "" {
				if !ledger_matches_target(fd, plan.edit.reused[i]) do return "previous snapshot changed"
				continue
			}
			body := j == 0 ? plan.edits[i].before : plan.edits[i].after
			digest := j == 0 ? e.prev_hash : e.hash
			cname := strings.clone_to_cstring(name, context.temp_allocator)
			bak := posix.openat(fd, cname, {.RDWR, .CREAT, .EXCL, .NOFOLLOW, .CLOEXEC}, {.IRUSR, .IWUSR})
			if bak < 0 do return "cannot create backup snapshot"
			defer posix.close(bak)
			saved := ledger_write_all_fd(bak, transmute([]u8)body) && posix.fsync(bak) == .OK
			st: posix.stat_t
			if posix.fstat(bak, &st) != .OK || !ledger_same_file(fd, cname, st) || st.st_nlink != 1 do return "backup snapshot changed"
			if !saved {
				posix.unlinkat(fd, cname, {})
				return "cannot save backup snapshot"
			}
			t, err := ledger_capture_target(fmt.tprintf("%s/%s", dir, name))
			if err != "" || t.digest != digest || t.file.st_dev != st.st_dev || t.file.st_ino != st.st_ino do return "cannot verify backup snapshot"
			append(&stage.created, t)
		}
	}
	if posix.fsync(fd) != .OK do return "cannot sync backup snapshots"
	return ""
}

@(private = "package")
ledger_publish_files :: proc(plan: Ledger_File_Plan, stage: ^Ledger_File_Stage) -> string {
	for t in plan.edit.reused do if t.path != "" && !ledger_matches_target(stage.fd, t) do return "previous snapshot changed"
	for t in stage.created do if !ledger_matches_target(stage.fd, t) do return "backup snapshot changed"
	outcome, why := ledger_commit_prepared(plan.edit, baseline = plan.baseline)
	if outcome == .Rejected do return fmt.tprintf("cannot save ledger: %s", why)
	stage.retain = true
	ledger_drop_unused(plan.baseline.dropped[:])
	ledger_drop_unused(plan.edit.dropped[:])
	return ""
}

@(private = "package")
ledger_execute_files :: proc(plan: Ledger_File_Plan) -> (failure: string) {
	defer if failure != "" && ledger_store.admission == plan.edit.admission do ledger_store.admission += 1
	if plan.edit.admission == 0 || plan.edit.admission != ledger_store.admission do return "expired ledger admission"
	first := len(plan.baseline.entries) > 0 ? plan.baseline : plan.edit
	if first.entries[0].change_id != ledger_store.data.next_change_id + 1 do return "ledger publication out of order"
	original := make([]Ledger_Target, len(plan.edits), context.temp_allocator)
	installed := make([]Ledger_Target, len(plan.edits), context.temp_allocator)
	for f, i in plan.edits {
		path := plan.edit.entries[i].path
		if fs_real_resolve(f.item.path) != path || memory_is_symlink_path(f.item.path) do return "target path changed"
		parent, err := memory_ensure_dir_nofollow(filepath.dir(f.item.path))
		if err != "" do return err
		if parent != filepath.dir(path) || !within(parent, fs_real_resolve(f.root)) do return "producer directory changed"
		original[i], err = ledger_capture_target(path)
		if err != "" do return err
		want := f.exists ? ledger_payload_hash(LEDGER_FILE_DOMAIN, f.before, context.temp_allocator) : "missing"
		if original[i].digest != want do return "file changed before write"
	}
	stage: Ledger_File_Stage
	why := ledger_stage_files(plan, &stage)
	defer ledger_end_files(&stage)
	if why != "" do return why
	for f, i in plan.edits {
		installed[i], why = ledger_install(original[i], f.after)
		if why != "" do break
	}
	if why == "" {
		for t in installed {
			why = ledger_confirm_target(t)
			if why != "" do break
		}
	}
	if why == "" do why = ledger_publish_files(plan, &stage)
	if why == "" do return ""
	#reverse for target, i in installed {
		if target.path == "" do continue
		if ledger_rollback(target, original[i], plan.edits[i].before) != "" do stage.retain = true
	}
	if stage.retain do return fmt.tprintf("%s; partial write: cannot safely restore original files, backups retained", why)
	return why
}

// Release the detached draft after each ordinary write, even inside a sweep.
@(private = "package")
ledger_commit_files :: proc(edits: []Ledger_File_Edit, primary := 0) -> (u64, string) {
	caller := context.temp_allocator
	arena: virtual.Arena
	_ = virtual.arena_init_growing(&arena)
	defer virtual.arena_destroy(&arena)
	context.temp_allocator = virtual.arena_allocator(&arena)
	d, err := ledger_begin_admission()
	defer ledger_end_admission()
	if err != "" do return 0, strings.clone(err, caller)
	plan, why := ledger_plan_files(&d, edits)
	if why == "" do why = ledger_execute_files(plan)
	if why != "" do return 0, strings.clone(why, caller)
	return plan.edit.entries[primary].change_id, ""
}

ledger_record_batch_internal :: proc(
	items: []Ledger_Record_Item,
	allocator := context.temp_allocator,
) -> (entries: []Ledger_Entry, ok: bool, err: string) {
	if len(items) == 0 do return nil, true, ""
	// Startup audits can issue many records in one call. Release the
	// detached history and parse scratch after each, keeping only results.
	caller_temp := context.temp_allocator
	arena: virtual.Arena
	_ = virtual.arena_init_growing(&arena)
	defer virtual.arena_destroy(&arena)
	context.temp_allocator = virtual.arena_allocator(&arena)
	d, begin_err := ledger_begin_admission()
	defer ledger_end_admission()
	if begin_err != "" do return nil, false, strings.clone(begin_err, caller_temp)
	plan, plan_err := ledger_plan_batch(&d, items, nil)
	if plan_err != "" do return nil, false, strings.clone(plan_err, caller_temp)
	if why := ledger_publish_batch(plan); why != "" do return nil, false, strings.clone(why, caller_temp)
	out := slice.clone(plan.entries, allocator)
	for &e in out {
		e.id = strings.clone(e.id, allocator)
		e.path = strings.clone(e.path, allocator)
		e.hash = strings.clone(e.hash, allocator)
		e.who = strings.clone(e.who, allocator)
		e.why = strings.clone(e.why, allocator)
		e.diff_summary = strings.clone(e.diff_summary, allocator)
		e.prev_hash = strings.clone(e.prev_hash, allocator)
		e.prev_snapshot_path = strings.clone(e.prev_snapshot_path, allocator)
		e.snapshot_path = strings.clone(e.snapshot_path, allocator)
	}
	return out, true, ""
}

ledger_record_internal :: proc(
	id: string,
	kind: Ledger_Kind,
	path: string,
	who: string,
	why: string,
	diff_summary: string,
	status: Ledger_Status = .Active,
	action: Ledger_Action = .Recorded,
	allocator := context.temp_allocator,
) -> (entry: Ledger_Entry, ok: bool, err: string) {
	batch := [1]Ledger_Record_Item{{
		id           = id,
		kind         = kind,
		path         = path,
		who          = who,
		why          = why,
		diff_summary = diff_summary,
		status       = status,
		action       = action,
	}}
	entries, bok, berr := ledger_record_batch_internal(batch[:], allocator)
	if !bok || len(entries) == 0 do return {}, false, berr
	res := entries[0]
	if allocator != context.temp_allocator {
		delete(entries, allocator)
	}
	return res, true, ""
}

@(private = "package")
ledger_policy_hash :: proc(payload: string, allocator := context.temp_allocator) -> string {
	return ledger_payload_hash(LEDGER_POLICY_DOMAIN, payload, allocator)
}

@(private = "package")
ledger_payload_hash :: proc(domain, payload: string, allocator: runtime.Allocator) -> string {
	ctx: hash.Context
	hash.init(&ctx, .SHA256)
	hash.update(&ctx, transmute([]u8)domain)
	ledger_hash_u64_le(&ctx, u64(len(payload)))
	hash.update(&ctx, transmute([]u8)payload)
	sum: [32]u8
	hash.final(&ctx, sum[:])
	return strings.clone(string(hex.encode(sum[:], context.temp_allocator)), allocator)
}

@(private = "file")
ledger_snapshot_name :: proc(now: i64) -> string {
	rnd: [6]u8
	crypto.rand_bytes(rnd[:])
	return fmt.tprintf("%d-%s.bak", now, string(hex.encode(rnd[:], context.temp_allocator)))
}

@(private = "file")
ledger_read_policy_backup :: proc(bdfd: posix.FD, backup_name, expected_hash: string, cred: ^Ledger_Cred_Snap, allocator := context.temp_allocator) -> (payload: string, digest: string, ok: bool, err: string) {
	if !ledger_backup_name_ok(backup_name) do return "", "", false, "invalid backup snapshot name"
	cname := strings.clone_to_cstring(backup_name, context.temp_allocator)
	bak_fd := posix.openat(bdfd, cname, {.NOFOLLOW, .NONBLOCK, .CLOEXEC})
	if bak_fd < 0 {
		return "", "", false, fmt.tprintf("cannot open backup snapshot: %s", posix.strerror(posix.errno()))
	}
	defer posix.close(bak_fd)

	bst: posix.stat_t
	if posix.fstat(bak_fd, &bst) != .OK || !posix.S_ISREG(bst.st_mode) || ledger_is_cred_inode(u64(bst.st_dev), u64(bst.st_ino), cred.ids) {
		return "", "", false, "backup snapshot is not a regular file"
	}
	if bst.st_size < 0 || i64(bst.st_size) > LEDGER_BACKUP_MAX {
		return "", "", false, "backup snapshot exceeds size cap"
	}

	buf := make([]u8, int(bst.st_size), context.temp_allocator)
	got := 0
	for got < len(buf) {
		n := posix.read(bak_fd, &buf[got], uint(len(buf)) - uint(got))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return "", "", false, "cannot read backup snapshot"
		}
		if n == 0 do break
		got += int(n)
	}
	text := string(buf[:got])
	actual := ledger_policy_hash(text, context.temp_allocator)
	if expected_hash != "" && actual != expected_hash {
		return "", "", false, "policy backup snapshot hash mismatch"
	}
	return strings.clone(text, allocator), strings.clone(actual, allocator), true, ""
}

// Policy and removal snapshots capture an independently checked pre-image,
// not the ledger's previous entry. Freeze both names before touching disk.
@(private = "file")
ledger_plan_snapshot :: proc(d: ^Ledger_Data, item: Ledger_Record_Item, op: Ledger_Operation, before, after: string) -> (Ledger_Record_Plan, string) {
	if item.id == "" || len(item.id) > LEDGER_ID_MAX do return {}, "invalid ledger id"
	if why := ledger_write_refusal(d, item.id, fs_real_resolve(item.path), op == .Policy); why != "" do return {}, why
	now := time.time_to_unix(time.now())
	e := Ledger_Entry{
		id = item.id, kind = item.kind, path = item.path, status = item.status,
		who = ledger_sanitize_text(item.who, LEDGER_WHO_MAX), why = ledger_sanitize_text(item.why, LEDGER_WHY_MAX),
		diff_summary = ledger_sanitize_text(item.diff_summary, LEDGER_ENTRY_DIFF_MAX),
		hash = after, prev_hash = before, prev_snapshot_path = ledger_snapshot_name(now),
		change_id = d.next_change_id + 1, ts = now,
	}
	if op == .Policy do e.snapshot_path = ledger_snapshot_name(now)
	plan := Ledger_Record_Plan{
		admission = d.admission,
		op        = op,
		entries   = slice.clone([]Ledger_Entry{e}, context.temp_allocator),
		items     = slice.clone([]Ledger_Record_Item{item}, context.temp_allocator),
		dropped   = make([dynamic]string, context.temp_allocator),
	}
	plan.items[0].diff_summary = ledger_sanitize_text(item.diff_summary, LEDGER_CHANGE_DIFF_MAX)
	for old in d.entries do if old.id == e.id {
		if old.prev_snapshot_path != "" do append(&plan.dropped, old.prev_snapshot_path)
		if old.snapshot_path != "" do append(&plan.dropped, old.snapshot_path)
	}
	ledger_apply_batch(d, plan, context.temp_allocator)
	if err := ledger_admit(d); err != "" do return {}, err
	return plan, ""
}

@(private = "package")
ledger_commit_policy :: proc(d: ^Ledger_Data, target: Ledger_Target, original, body, policy_id, before, after, who, why, summary: string) -> string {
	item := Ledger_Record_Item{id = fmt.tprintf("policy:%s", policy_id), kind = .Policy, path = runtime_policies_path(), who = who, why = why, diff_summary = summary}
	plan, err := ledger_plan_snapshot(d, item, .Policy, ledger_policy_hash(before), ledger_policy_hash(after))
	if err != "" do return err
	e := plan.entries[0]
	bdfd, ok, reason := ledger_open_backups_dir()
	if !ok do return reason
	defer posix.close(bdfd)
	keep := false
	created := make([dynamic]cstring, context.temp_allocator)
	defer if !keep do for name in created do posix.unlinkat(bdfd, name, {})
	for snapshot, i in ([2]string{before, after}) {
		name := strings.clone_to_cstring(i == 0 ? e.prev_snapshot_path : e.snapshot_path, context.temp_allocator)
		fd := posix.openat(bdfd, name, {.WRONLY, .CREAT, .EXCL, .NOFOLLOW, .CLOEXEC}, {.IRUSR, .IWUSR})
		if fd < 0 do return "cannot create policy snapshot"
		append(&created, name)
		saved := ledger_write_all_fd(fd, transmute([]u8)snapshot) && posix.fsync(fd) == .OK
		posix.close(fd)
		if !saved do return "cannot save policy snapshot"
	}
	if posix.fsync(bdfd) != .OK do return "cannot sync policy backups"
	installed, install_err := ledger_install(target, body)
	if install_err == "" {
		outcome, save_err := ledger_commit_prepared(plan)
		keep = outcome != .Rejected
		if keep {
			ledger_drop_unused(plan.dropped[:])
			return save_err
		}
		install_err = fmt.tprintf("failed to record policy in ledger: %s", save_err)
	}
	if installed.path != "" && ledger_rollback(installed, target, original) != "" {
		keep = true
		return fmt.tprintf("%s; policy rollback unsafe, backups retained", install_err)
	}
	return install_err
}

// Returns true if the ledger already tracks an entry with this id.
@(private = "package")
ledger_has_entry :: proc(id: string) -> bool {
	if id == "" do return false
	sync.lock(&ledger_store.mu)
	defer sync.unlock(&ledger_store.mu)
	ledger_ensure_loaded_locked()
	return ledger_data_has_entry(&ledger_store.data, id)
}

@(private = "package")
ledger_data_has_entry :: proc(d: ^Ledger_Data, id: string) -> bool {
	for e in d.entries {
		if e.id == id do return true
	}
	return false
}

// A permanent removal drops only the current entry (optionally only a
// specific archived version). Keep snapshots until publication succeeds.
@(private = "package")
Ledger_Drop :: struct {
	admission: u64,
	change:    Ledger_Change,
	snapshots: [2]string,
}

@(private = "file")
ledger_apply_drop :: proc(d: ^Ledger_Data, change: Ledger_Change, a: runtime.Allocator) {
	scratch: virtual.Arena
	_ = virtual.arena_init_growing(&scratch)
	defer virtual.arena_destroy(&scratch)
	before := ledger_snapshot_state(d, virtual.arena_allocator(&scratch))
	for e, i in d.entries do if e.id == change.entry_id {
		ordered_remove(&d.entries, i)
		break
	}
	d.next_change_id = change.change_id
	ledger_append_change(d, change, a)
	ledger_seal_delta(&before, d, a)
}

@(private = "package")
ledger_plan_drop :: proc(d: ^Ledger_Data, id: string, kind: Ledger_Kind, path, why, summary: string, purge := false, only_if_why := "") -> (plan: Ledger_Drop, err: string) {
	if reason := ledger_write_refusal(d, id, fs_real_resolve(path)); reason != "" do return {}, reason
	for e in d.entries {
		if e.id != id do continue
		if only_if_why != "" {
			if e.hash != LEDGER_REMOVED_HASH || e.why != only_if_why do return {}, ""
			if c := ledger_change_for(d, e.change_id); c != nil && c.why != only_if_why do return {}, ""
		}
		plan.admission = d.admission
		if purge do plan.snapshots = {e.snapshot_path, e.prev_snapshot_path}
		plan.change = Ledger_Change{
			change_id = d.next_change_id + 1, entry_id = id, kind = kind, action = .Reverted, who = "user_direct",
			why = ledger_sanitize_text(why, LEDGER_WHY_MAX), diff_summary = ledger_sanitize_text(summary, LEDGER_CHANGE_DIFF_MAX),
			ts = time.time_to_unix(time.now()),
		}
		ledger_apply_drop(d, plan.change, context.temp_allocator)
		err = ledger_admit(d)
		if err != "" do ledger_store.admission += 1
		break
	}
	return
}

@(private = "package")
ledger_publish_drop :: proc(plan: Ledger_Drop, uncertain: ^bool) -> string {
	if plan.change.change_id == 0 do return ""
	{
		sync.lock(&ledger_store.mu)
		defer sync.unlock(&ledger_store.mu)
		if plan.admission != ledger_store.admission || ledger_store.data.next_change_id + 1 != plan.change.change_id do return "expired removal admission"
		ledger_apply_drop(&ledger_store.data, plan.change, ledger_arena_alloc_locked())
		outcome, why := ledger_commit_locked(durable = true)
		if outcome == .Rejected do return fmt.tprintf("cannot save ledger: %s", why)
		if outcome != .Durable {
			uncertain^ = true
			return fmt.tprintf("cannot confirm removal ledger: %s", why)
		}
	}
	snaps := plan.snapshots
	if snaps != {} do ledger_drop_unused(snaps[:])
	return ""
}

// The removal save must be durable before unlink. On an unconfirmed
// rename, retain the backup and leave the source untouched.
@(private = "package")
ledger_record_undoable_removal_internal :: proc(
	id: string, kind: Ledger_Kind, path, who, why, diff_summary: string,
	archive_path := "", archive_body := "", expected_hash := "",
) -> (cid: u64, ok: bool, err: string) {
	d, begin_err := ledger_begin_admission()
	defer ledger_end_admission()
	if begin_err != "" do return 0, false, begin_err
	if !strings.has_prefix(path, "/") || memory_is_symlink_path(path) do return 0, false, "invalid removal target"
	canon := fs_real_resolve(path)
	original, target_err := ledger_capture_target(canon)
	if target_err != "" do return 0, false, target_err
	if original.digest == "missing" do return 0, false, "missing"
	if expected_hash != "" && original.digest != expected_hash do return 0, false, "profile changed before removal"
	if original.file.st_size > LEDGER_BACKUP_MAX do return 0, false, "file exceeds backup snapshot size cap"
	pfd := ledger_pin_parent(original)
	if pfd < 0 do return 0, false, "removal target directory changed"
	defer posix.close(pfd)
	prior := ledger_serialize(&d)
	item := Ledger_Record_Item{id = id, kind = kind, path = canon, who = who != "" ? who : "user_direct", why = why, diff_summary = diff_summary, status = .Reverted}
	plan, reason := ledger_plan_snapshot(&d, item, .Removal, original.digest, LEDGER_REMOVED_HASH)
	if reason != "" do return 0, false, reason
	e := plan.entries[0]
	if archive_path != "" {
		if ledger_payload_hash(LEDGER_FILE_DOMAIN, archive_body, context.temp_allocator) != original.digest do return 0, false, "archive input changed"
		if reason := ledger_write_refusal(&d, "", fs_real_resolve(archive_path)); reason != "" do return 0, false, reason
	}
	bdfd, opened, open_err := ledger_open_backups_dir()
	if !opened do return 0, false, open_err
	defer posix.close(bdfd)
	name := strings.clone_to_cstring(e.prev_snapshot_path, context.temp_allocator)
	bak := posix.openat(bdfd, name, {.WRONLY, .CREAT, .EXCL, .NOFOLLOW, .CLOEXEC}, {.IRUSR, .IWUSR})
	if bak < 0 do return 0, false, "cannot create backup snapshot"
	keep := false
	defer if !keep do posix.unlinkat(bdfd, name, {})
	digest, _, hashed, _ := ledger_hash_path(path, expect_canon = canon, backup_fd = bak)
	synced := hashed && digest == original.digest && posix.fsync(bak) == .OK
	posix.close(bak)
	if !synced || !ledger_sync_directory_fd(bdfd) do return 0, false, "cannot sync backup snapshot"
	if !ledger_matches_target(pfd, original) do return 0, false, "profile changed before removal"
	archive, copy: Ledger_Target
	if archive_path != "" {
		parent, perr := memory_ensure_dir_nofollow(filepath.dir(archive_path))
		if perr != "" do return 0, false, perr
		archive, reason = ledger_capture_target(fmt.tprintf("%s/%s", parent, filepath.base(archive_path)))
		if reason != "" || archive.digest != "missing" do return 0, false, "archive destination unavailable"
		copy, reason = ledger_install(archive, archive_body)
	}
	defer if !ok && copy.path != "" {
		if !ledger_matches_target(pfd, original) || ledger_rollback(copy, archive, "") != "" do err = fmt.tprintf("%s; check archive at %s", err, copy.path)
	}
	if reason != "" do return 0, false, reason
	outcome, save_err := ledger_commit_prepared(plan, durable = true)
	keep = outcome != .Rejected
	if outcome == .Rejected do return 0, false, fmt.tprintf("cannot save ledger: %s", save_err)
	if outcome != .Durable do return 0, false, fmt.tprintf("not removed; cannot confirm ledger: %s", save_err)
	if !ledger_matches_target(pfd, original) || (copy.path != "" && ledger_confirm_target(copy) != "") {
		err = "file changed during reset"
	} else if posix.unlinkat(pfd, strings.clone_to_cstring(filepath.base(canon), context.temp_allocator), {}) != .OK {
		err = "cannot remove file"
	} else if !ledger_sync_directory_fd(pfd) {
		return e.change_id, false, "file removed; directory durability uncertain, backup retained"
	}
	if err != "" {
		sync.lock(&ledger_store.mu)
		defer sync.unlock(&ledger_store.mu)
		lpath := ledger_file_path()
		if rolled_back, _ := ledger_write_atomic(lpath, prior); rolled_back && ledger_sync_dir(lpath) do keep = false
		ledger_load_locked()
		return 0, false, err
	}
	ledger_drop_unused(plan.dropped[:])
	return e.change_id, true, ""
}

// Counts recorded ledger changes of `kind` within the last `window_secs` seconds.
// When `exclude_user` is true, excludes changes whose `who` is "user", "user_direct", "baseline", or "curator".
@(private = "package")
ledger_count_recent_changes :: proc(kind: Ledger_Kind, window_secs: i64, exclude_user := true) -> int {
	now := time.now()._nsec / 1_000_000_000
	cutoff := now - window_secs
	sync.lock(&ledger_store.mu)
	defer sync.unlock(&ledger_store.mu)
	ledger_ensure_loaded_locked()
	n := 0
	for ch in ledger_store.data.changes {
		if ch.kind != kind || ch.action != .Recorded || ch.ts < cutoff do continue
		if exclude_user && (ch.who == "user" || ch.who == "user_direct" || ch.who == "baseline" || ch.who == "curator") do continue
		if kind == .Memory && (ch.entry_id == "memory:ARCHIVE.md" || ch.entry_id == "memory:FORGOTTEN.md" || strings.has_prefix(ch.diff_summary, "aux:")) do continue
		n += 1
	}
	return n
}

// Counts agent-authored papercut reports recorded within `window_secs` (default 24h)
// to enforce the daily agent papercut cap.
@(private = "package")
papercut_count_recent_agent :: proc(window_secs: i64 = 86400) -> int {
	now := time.now()._nsec / 1_000_000_000
	cutoff := now - window_secs
	sync.lock(&ledger_store.mu)
	defer sync.unlock(&ledger_store.mu)
	ledger_ensure_loaded_locked()
	n := 0
	for ch in ledger_store.data.changes {
		if ch.kind != .Memory || ch.action != .Recorded || ch.ts < cutoff do continue
		if ch.who == "user" || ch.who == "user_direct" || ch.who == "baseline" do continue
		if !strings.has_prefix(ch.entry_id, "memory:papercuts/") do continue
		n += 1
	}
	return n
}

// Returns the latest recorded change timestamp in the ledger (0 if empty).
@(private = "package")
ledger_latest_change_ts :: proc() -> i64 {
	sync.lock(&ledger_store.mu)
	defer sync.unlock(&ledger_store.mu)
	ledger_ensure_loaded_locked()
	latest: i64 = 0
	for ch in ledger_store.data.changes {
		if ch.ts > latest do latest = ch.ts
	}
	return latest
}

// Counts agent-authored .Memory, .Skill, and .Policy changes and reverts since `since_ts`
// for the Atlas review circuit breaker (>30% weekly undo rate auto-pauses learning).
// Excludes memory:papercuts/, aux:, ARCHIVE.md, FORGOTTEN.md, user edits, and baselines.
// Counts a .Reverted change ONLY when it reverts an in-window agent-authored .Recorded change
// (at most once per agent change; never counting undos of user edits, baselines, OOB, or older changes).
@(private = "package")
ledger_recent_agent_undo_stats :: proc(since_ts: i64) -> (total_agent_changes, reverted_changes: int) {
	sync.lock(&ledger_store.mu)
	defer sync.unlock(&ledger_store.mu)
	ledger_ensure_loaded_locked()

	is_excluded :: proc(ch: Ledger_Change, since_ts: i64) -> bool {
		if ch.kind != .Memory && ch.kind != .Skill && ch.kind != .Policy do return true
		if ch.ts < since_ts do return true
		if ch.kind == .Memory && (ch.entry_id == "memory:ARCHIVE.md" ||
			ch.entry_id == "memory:FORGOTTEN.md" ||
			strings.has_prefix(ch.entry_id, "memory:papercuts/") ||
			strings.has_prefix(ch.diff_summary, "aux:")) {
			return true
		}
		return false
	}

	agent_change_ids := make(map[u64]bool, 32, context.temp_allocator)
	agent_entry_remaining := make(map[string]int, 16, context.temp_allocator)
	counted_reverted_ids := make(map[u64]bool, 16, context.temp_allocator)

	for ch in ledger_store.data.changes {
		if is_excluded(ch, since_ts) do continue
		if ch.action != .Recorded do continue
		if ch.who == "user" || ch.who == "user_direct" || ch.who == "baseline" do continue
		if strings.has_prefix(ch.who, "grant:") do continue // its grant's own breaker (delegation.odin), never a global pause
		total_agent_changes += 1
		agent_change_ids[ch.change_id] = true
		agent_entry_remaining[ch.entry_id] += 1
	}

	for ch in ledger_store.data.changes {
		if is_excluded(ch, since_ts) do continue
		if ch.action != .Reverted do continue
		if strings.has_prefix(ch.why, "reverted change #") {
			if target_cid, ok := strconv.parse_u64(ch.why[len("reverted change #"):]); ok {
				if agent_change_ids[target_cid] && !counted_reverted_ids[target_cid] {
					counted_reverted_ids[target_cid] = true
					reverted_changes += 1
					if agent_entry_remaining[ch.entry_id] > 0 {
						agent_entry_remaining[ch.entry_id] -= 1
					}
				}
				continue
			}
		}
		if agent_entry_remaining[ch.entry_id] > 0 {
			agent_entry_remaining[ch.entry_id] -= 1
			reverted_changes += 1
		}
	}
	return
}

// Counts agent-authored .Mod changes and matched reverts since `since_ts`
// for the mod undo circuit breaker (>30% weekly undo rate with >=5 changes auto-pauses mods).
@(private = "package")
ledger_recent_agent_mod_undo_stats :: proc(since_ts: i64) -> (total_agent_changes, reverted_changes: int) {
	sync.lock(&ledger_store.mu)
	defer sync.unlock(&ledger_store.mu)
	ledger_ensure_loaded_locked()

	agent_change_ids := make(map[u64]bool, 32, context.temp_allocator)
	agent_entry_remaining := make(map[string]int, 16, context.temp_allocator)
	counted_reverted_ids := make(map[u64]bool, 16, context.temp_allocator)

	for ch in ledger_store.data.changes {
		if ch.kind != .Mod || ch.ts < since_ts do continue
		if ch.action != .Recorded do continue
		if ch.who == "user" || ch.who == "user_direct" || ch.who == "baseline" do continue
		if strings.has_prefix(ch.who, "grant:") do continue // its grant's own breaker (delegation.odin), never a global pause
		total_agent_changes += 1
		agent_change_ids[ch.change_id] = true
		agent_entry_remaining[ch.entry_id] += 1
	}

	for ch in ledger_store.data.changes {
		if ch.kind != .Mod || ch.ts < since_ts do continue
		if ch.action != .Reverted do continue
		if strings.has_prefix(ch.why, "reverted change #") {
			if target_cid, ok := strconv.parse_u64(ch.why[len("reverted change #"):]); ok {
				if agent_change_ids[target_cid] && !counted_reverted_ids[target_cid] {
					counted_reverted_ids[target_cid] = true
					reverted_changes += 1
					if agent_entry_remaining[ch.entry_id] > 0 {
						agent_entry_remaining[ch.entry_id] -= 1
					}
				}
				continue
			}
		}
		if agent_entry_remaining[ch.entry_id] > 0 {
			agent_entry_remaining[ch.entry_id] -= 1
			reverted_changes += 1
		}
	}
	return
}

Ledger_Kind_Weekly_Stat :: struct {
	total:     int,
	reverted:  int,
	undo_rate: f64,
}

// Aggregates recorded changes and matched reverts over [since_ts, +inf) broken down by Ledger_Kind,
// excluding baselines, aux:, ARCHIVE.md, FORGOTTEN.md, and papercuts.
@(private = "package")
ledger_weekly_kind_stats :: proc(since_ts: i64) -> (stats: [Ledger_Kind]Ledger_Kind_Weekly_Stat) {
	sync.lock(&ledger_store.mu)
	defer sync.unlock(&ledger_store.mu)
	ledger_ensure_loaded_locked()

	is_excluded :: proc(ch: Ledger_Change, since_ts: i64) -> bool {
		if ch.ts < since_ts do return true
		if ch.who == "baseline" do return true
		if strings.has_prefix(ch.diff_summary, "aux:") do return true
		if ch.kind == .Memory && (ch.entry_id == "memory:ARCHIVE.md" ||
			ch.entry_id == "memory:FORGOTTEN.md" ||
			strings.has_prefix(ch.entry_id, "memory:papercuts/")) {
			return true
		}
		return false
	}

	recorded_ids := make(map[u64]Ledger_Kind, 32, context.temp_allocator)
	entry_remaining := make(map[string]int, 16, context.temp_allocator)
	counted_reverted := make(map[u64]bool, 16, context.temp_allocator)

	for ch in ledger_store.data.changes {
		if is_excluded(ch, since_ts) do continue
		if ch.action != .Recorded do continue
		if ch.who == "user_direct" do continue
		stats[ch.kind].total += 1
		recorded_ids[ch.change_id] = ch.kind
		entry_remaining[ch.entry_id] += 1
	}

	for ch in ledger_store.data.changes {
		if is_excluded(ch, since_ts) do continue
		if ch.action != .Reverted do continue
		if strings.has_prefix(ch.why, "reverted change #") {
			if target_cid, ok := strconv.parse_u64(ch.why[len("reverted change #"):]); ok {
				if kind, found := recorded_ids[target_cid]; found && !counted_reverted[target_cid] {
					counted_reverted[target_cid] = true
					stats[kind].reverted += 1
					if entry_remaining[ch.entry_id] > 0 {
						entry_remaining[ch.entry_id] -= 1
					}
				}
				continue
			}
		}
		if entry_remaining[ch.entry_id] > 0 {
			entry_remaining[ch.entry_id] -= 1
			stats[ch.kind].reverted += 1
		}
	}

	for k in Ledger_Kind {
		if stats[k].total > 0 {
			stats[k].undo_rate = f64(stats[k].reverted) / f64(stats[k].total)
		}
	}
	return stats
}

// Returns the latest recorded ledger timestamp (unix seconds) for each ^mem_... entry ID
// mentioned in non-baseline memory change summaries (excluding ARCHIVE.md / FORGOTTEN.md).
@(private = "package")
ledger_memory_entry_last_ts :: proc(allocator := context.temp_allocator) -> map[string]i64 {
	out := make(map[string]i64, 32, allocator)
	sync.lock(&ledger_store.mu)
	defer sync.unlock(&ledger_store.mu)
	ledger_ensure_loaded_locked()

	for ch in ledger_store.data.changes {
		if ch.kind != .Memory || ch.action != .Recorded || ch.who == "baseline" do continue
		if ch.entry_id == "memory:ARCHIVE.md" || ch.entry_id == "memory:FORGOTTEN.md" do continue
		rest := ch.diff_summary
		for {
			idx := strings.index(rest, "^mem_")
			if idx < 0 do break
			start := idx + 1 // points at "mem_"
			end := start + 4
			for end < len(rest) {
				c := rest[end]
				if (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f') {
					end += 1
				} else {
					break
				}
			}
			cand := rest[start:end]
			if memory_id_ok(cand) {
				if prev, has := out[cand]; has {
					if ch.ts > prev do out[cand] = ch.ts
				} else {
					out[strings.clone(cand, allocator)] = ch.ts
				}
			}
			if end >= len(rest) do break
			rest = rest[end:]
		}
	}
	return out
}

@(private = "package")
ledger_set_change_ts_for_test :: proc(diff_substr: string, ts: i64) {
	sync.lock(&ledger_store.mu)
	defer sync.unlock(&ledger_store.mu)
	ledger_ensure_loaded_locked()
	for &ch in ledger_store.data.changes {
		if strings.contains(ch.diff_summary, diff_substr) {
			ch.ts = ts
		}
	}
	_, _ = ledger_commit_locked()
}

// ---- command handlers ----

apply_ledger_list :: proc(c: Ledger_List, caller: Caller) -> (Result, bool) {
	filter_kind: Maybe(Ledger_Kind)
	if c.kind != "" {
		k, ok := ledger_kind_parse(c.kind)
		if !ok do return fail("unknown ledger kind (expected mod, skill, memory, prompt, or policy)"), false
		filter_kind = k
	}
	limit := c.limit > 0 ? min(c.limit, LEDGER_MAX_CHANGES) : 50
	is_local := caller.kind == .Internal || (caller.kind == .UI && !caller_from_hub(caller) && !caller_from_web(caller))
	return {ok = true, data = ledger_list_json(filter_kind, limit, entries = true, prev_snapshot = is_local)}, false
}

// Ledger_List's answer without its entries (so no entry and no prev_snapshot is encoded): the
// newest changes only, for a reader that shows only them (deck.view's Ship's Log,
// ui_control_plane.odin), whatever the ledger's size.
ledger_changes_list :: proc(limit: int) -> Result {
	return {ok = true, data = ledger_list_json(nil, limit > 0 ? min(limit, LEDGER_MAX_CHANGES) : 50, entries = false, prev_snapshot = false)}
}

@(private = "file")
ledger_list_json :: proc(filter_kind: Maybe(Ledger_Kind), limit: int, entries, prev_snapshot: bool) -> string {
	sync.lock(&ledger_store.mu)
	defer sync.unlock(&ledger_store.mu)
	ledger_ensure_loaded_locked()

	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"rejected":%v`, ledger_store.data.groups_invalid)
	if ledger_store.reject_reason != "" {
		strings.write_string(&b, `,"reject_reason":`)
		json_quote(&b, ledger_store.reject_reason)
	}
	strings.write_string(&b, `,"entries":[`)
	n_entries := 0
	if entries do for e in ledger_store.data.entries {
		if fk, has := filter_kind.?; has && e.kind != fk do continue
		if n_entries > 0 do strings.write_byte(&b, ',')
		n_entries += 1
		write_ledger_entry(&b, e, include_internal = false, include_prev_snapshot = prev_snapshot)
	}
	strings.write_string(&b, `],"changes":[`)
	n_changes := 0
	#reverse for ch in ledger_store.data.changes {
		if fk, has := filter_kind.?; has && ch.kind != fk do continue
		if n_changes >= limit do break
		if n_changes > 0 do strings.write_byte(&b, ',')
		n_changes += 1
		write_ledger_change(&b, ch)
	}
	strings.write_string(&b, "]}")
	return strings.to_string(b)
}

// Three-phase ledger_check:
// (a) lock -> snapshot matching entries into temp_allocator
// (b) unlocked -> stream-hash each target on disk with fd_real_path verification
// (c) lock -> re-find by id (skip if concurrently changed), update/persist, respond strictly from temp copies
apply_ledger_check :: proc(c: Ledger_Check) -> (Result, bool) {
	filter_kind: Maybe(Ledger_Kind)
	if c.kind != "" {
		k, ok := ledger_kind_parse(c.kind)
		if !ok do return fail("unknown ledger kind (expected mod, skill, memory, prompt, or policy)"), false
		filter_kind = k
	}

	Check_Snap :: struct {
		id:        string,
		kind:      Ledger_Kind,
		path:      string,
		hash:      string,
		status:    Ledger_Status,
		last_oob:  string,
		change_id: u64,
		has_snap:  bool,
		reserved:  bool,
	}
	Check_Res :: struct {
		snap:        Check_Snap,
		clean:       bool,
		missing:     bool,
		actual_hash: string,
		obs_code:    string,
		why_msg:     string,
	}

	sync.lock(&runtime_policies_mu)
	defer sync.unlock(&runtime_policies_mu)
	// A check spanning a failed publication and rollback would observe a
	// transient write with an unchanged change_id and record a false OOB.
	sync.lock(&ledger_store.write_mu)
	defer sync.unlock(&ledger_store.write_mu)

	// Phase (a): snapshot matching entries under lock
	snaps := make([dynamic]Check_Snap, context.temp_allocator)
	sync.lock(&ledger_store.mu)
	ledger_ensure_loaded_locked()
	if ledger_store.data.groups_invalid {
		sync.unlock(&ledger_store.mu)
		return fail(LEDGER_RECOVERY_ERROR), false
	}
	for e in ledger_store.data.entries {
		if c.id != "" && e.id != c.id do continue
		if fk, has := filter_kind.?; has && e.kind != fk do continue
		append(&snaps, Check_Snap {
			id        = strings.clone(e.id, context.temp_allocator),
			kind      = e.kind,
			path      = strings.clone(e.path, context.temp_allocator),
			hash      = strings.clone(e.hash, context.temp_allocator),
			status    = e.status,
			last_oob  = strings.clone(e.last_oob, context.temp_allocator),
			change_id = e.change_id,
			has_snap  = e.snapshot_path != "",
			reserved  = ledger_write_refusal(&ledger_store.data, e.id, e.path, ledger_is_policy(e)) != "",
		})
	}
	sync.unlock(&ledger_store.mu)

	// Phase (b): stream-hash outside lock
	results := make([dynamic]Check_Res, 0, len(snaps), context.temp_allocator)
	clean_count := 0
	oob_count := 0
	for s in snaps {
		actual := ""
		hok := false
		hwhy := ""
		if ledger_is_policy({kind = s.kind, id = s.id, path = s.path}) {
			pid := s.id[len("policy:"):]
			snap_json, perr := runtime_policy_current_snapshot_json_locked(pid, context.temp_allocator)
			if perr == "" {
				actual = ledger_policy_hash(snap_json, context.temp_allocator)
				hok = true
			} else {
				hwhy = perr
			}
		} else {
			actual, _, hok, hwhy = ledger_hash_path(s.path, context.temp_allocator, expect_canon = s.path)
		}
		if s.hash == LEDGER_REMOVED_HASH && !hok && hwhy == "missing" {
			clean_count += 1
			append(&results, Check_Res{snap = s, clean = true, actual_hash = ""})
		} else if hok && actual == s.hash {
			clean_count += 1
			append(&results, Check_Res{snap = s, clean = true, actual_hash = actual})
		} else {
			missing := !hok && hwhy == "missing"
			obs := missing ? "missing" : (hok ? actual : "error")
			why_msg := missing ? "tracked file missing on disk" : (!hok ? fmt.tprintf("unreadable or unsafe on disk: %s", hwhy) : "file modified out of band")
			oob_count += 1
			append(&results, Check_Res {
				snap        = s,
				clean       = false,
				missing     = missing,
				actual_hash = hok ? actual : "",
				obs_code    = obs,
				why_msg     = why_msg,
			})
		}
	}

	// Phase (c): reconcile under the writer lock.
	now := time.now()._nsec / 1_000_000_000
	sync.lock(&ledger_store.mu)
	a := ledger_arena_alloc_locked()
	dirty := false
	scratch: virtual.Arena
	before: Ledger_Data
	defer if dirty do virtual.arena_destroy(&scratch)
	for res in results {
		idx := -1
		for e, i in ledger_store.data.entries {
			if e.id == res.snap.id {
				idx = i
				break
			}
		}
		if idx < 0 do continue
		e := &ledger_store.data.entries[idx]
		if e.change_id != res.snap.change_id do continue // concurrently modified
		if res.snap.reserved do continue

		if res.clean && e.status != .Out_Of_Band do continue
		if !res.clean && e.status == .Out_Of_Band && e.last_oob == res.obs_code do continue
		if !dirty {
			_ = virtual.arena_init_growing(&scratch)
			before = ledger_snapshot_state(&ledger_store.data, virtual.arena_allocator(&scratch))
			dirty = true
		}
		ledger_store.data.next_change_id += 1
		cid := ledger_store.data.next_change_id
		e.change_id = cid
		e.ts = now
		for &ch in ledger_store.data.changes {
			if ch.entry_id == e.id do ch.undoable = false
		}
		if res.clean {
			e.status = e.pre_oob_status == .Out_Of_Band ? .Active : e.pre_oob_status
			e.pre_oob_status = .Active
			e.last_oob = ""
			continue
		}
		if e.status != .Out_Of_Band do e.pre_oob_status = e.status
		e.status = .Out_Of_Band
		e.last_oob = strings.clone(res.obs_code, a)
		ledger_append_change(&ledger_store.data, Ledger_Change {
			change_id    = cid,
			entry_id     = res.snap.id,
			kind         = res.snap.kind,
			action       = .Out_Of_Band,
			who          = "out-of-band",
			why          = ledger_sanitize_text(res.why_msg, LEDGER_WHY_MAX, context.temp_allocator),
			diff_summary = "",
			ts           = now,
			undoable     = res.snap.has_snap,
		}, a)
		if res.snap.has_snap && res.obs_code != "error" {
			ledger_add_group(&ledger_store.data, []Ledger_Member{{e^, .Repair, .Out_Of_Band}}, a)
		}
	}
	save_ok := true
	save_why := ""
	if dirty {
		ledger_seal_delta(&before, &ledger_store.data, a)
		_, save_why = ledger_commit_locked()
		save_ok = save_why == ""
	}
	sync.unlock(&ledger_store.mu)

	if !save_ok {
		return fail(fmt.tprintf("cannot save ledger: %s", save_why)), false
	}

	// Build response strictly from Phase (a)/(b) temp copies (zero references into ledger_store.arena)
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"ok":%v,"checked":%d,"clean":%d,"out_of_band":[`, oob_count == 0, len(results), clean_count)
	n_oob := 0
	for res in results {
		if res.clean do continue
		if n_oob > 0 do strings.write_byte(&b, ',')
		n_oob += 1
		strings.write_string(&b, `{"id":`); json_quote(&b, res.snap.id)
		strings.write_string(&b, `,"kind":`); json_quote(&b, LEDGER_KIND_NAMES[res.snap.kind])
		strings.write_string(&b, `,"expected_hash":`); json_quote(&b, res.snap.hash)
		strings.write_string(&b, `,"actual_hash":`); json_quote(&b, res.actual_hash)
		fmt.sbprintf(&b, `,"missing":%v}}`, res.missing)
	}
	strings.write_string(&b, "]}")
	return {ok = true, data = strings.to_string(b)}, false
}

apply_ledger_record :: proc(c: Ledger_Record) -> (Result, bool) {
	entry, ok, err := ledger_record_internal(
		c.id,
		c.kind,
		c.path,
		c.who_actor != "" ? c.who_actor : "user",
		c.why,
		c.diff_summary,
		status = .Active,
		action = .Recorded,
		allocator = context.temp_allocator,
	)
	if !ok do return fail(err), false

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"entry":`)
	write_ledger_entry(&b, entry, include_internal = false, include_prev_snapshot = true)
	fmt.sbprintf(&b, `,"change_id":%d}}`, entry.change_id)
	return {ok = true, data = strings.to_string(b)}, false
}

// ---- Undo: one adapter, one group lifecycle for single and bulk ----

@(private = "file")
ledger_change_for :: proc(d: ^Ledger_Data, cid: u64) -> ^Ledger_Change {
	for &ch in d.changes do if ch.change_id == cid do return &ch
	return nil
}

// A v1 run has no count. Its immediate successor must prove that the
// batch ended, not just that a later operation exists somewhere in history.
@(private = "file")
ledger_proven_end :: proc(d: ^Ledger_Data, index: int, next: u64) -> bool {
	if index == len(d.changes) do return next == d.next_change_id + 1
	c := d.changes[index]
	if c.change_id != next || c.bad_group || c.bad_link do return false
	for other, i in d.changes do if i != index && other.change_id == next do return false
	for e in d.entries do if e.change_id == next && (e.id != c.entry_id || e.kind != c.kind) do return false
	if c.linked_change_id == 0 {
		// Permanent v1 removal could reuse the missing tail's number.
		if c.action == .Reverted && !c.undoable && ledger_entry_for(d, next) == nil do return false
		return c.group_id == 0
	}
	if c.linked_change_id != LEDGER_LINK_POISON {
		peer := ledger_change_for(d, next + 1)
		return c.group_id == 0 && c.linked_change_id == next + 1 && peer != nil && peer.linked_change_id == next && peer.group_id == 0
	}
	if c.group_id != next || index + 3 > len(d.changes) do return false
	for i in 0 ..< 3 {
		peer := d.changes[index+i]
		if peer.change_id != next + u64(i) || peer.group_id != next || peer.linked_change_id != LEDGER_LINK_POISON do return false
	}
	return true
}

// One classifier for selection and eviction. An ordinary v1 entry alone
// cannot distinguish a singleton from half a move. Only standalone repair
// and removal operations have independent proof in the entry itself.
@(private = "package")
ledger_undo_group :: proc(d: ^Ledger_Data, seed: Ledger_Entry) -> (Ledger_Group, string) {
	invalid :: "cannot undo: inconsistent or superseded linked change"
	g: Ledger_Group
	if recorded := ledger_group_for(d, seed.change_id); recorded != nil {
		g = recorded^
		if g.phase == .Denied do return {}, "cannot establish Undo membership: conflicting prior history"
		if g.blocked {
			for m in g.members {
				if settings_credential_name(m.entry.path) || show_secret(m.entry.path, "") do return {}, "credential or secret path refused"
			}
			return {}, "Undo identity mismatch; manual recovery required"
		}
	} else {
		ch := ledger_change_for(d, seed.change_id)
		first, count := seed.change_id, 1
		if ch == nil {
			// A removal and a concrete OOB observation are independently
			// identifiable. A pair of ordinary snapshots is not.
			if seed.status != .Out_Of_Band && seed.hash != LEDGER_REMOVED_HASH do return {}, "cannot establish Undo membership: original change unavailable"
		} else if ch.group_id != 0 {
			first, count = ch.group_id, 0
			start := -1
			for c, i in d.changes {
				if c.group_id != first do continue
				if count == 0 do start = i
				if i != start + count || c.change_id != first + u64(count) do return {}, invalid
				count += 1
			}
			if count < 3 || !ledger_proven_end(d, start + count, first + u64(count)) do return {}, invalid
		} else if ch.linked_change_id != 0 {
			first, count = min(seed.change_id, ch.linked_change_id), 2
		}
		g.members = make([]Ledger_Member, count, context.temp_allocator)
		for &m, i in g.members {
			cid := first + u64(i)
			e := ledger_entry_for(d, cid)
			c := ledger_change_for(d, cid)
			if e == nil || (c == nil && ch != nil) || ledger_group_for(d, cid) != nil do return {}, invalid
			// A displaced handle must not launder a known conflict into
			// a fresh legacy Undo for the same entry.
			for group in d.groups {
				if !group.blocked do continue
				for member in group.members do if member.entry.id == e.id do return {}, LEDGER_RECOVERY_ERROR
			}
			op := Ledger_Operation.Replace
			action := c != nil ? c.action : (e.status == .Out_Of_Band ? Ledger_Action.Out_Of_Band : Ledger_Action.Recorded)
			if action == .Out_Of_Band do op = .Repair
			else if e.hash == LEDGER_REMOVED_HASH do op = .Removal
			else if ledger_is_policy(e^) do op = .Policy
			m = {e^, op, action}
		}
		g.identity = ledger_group_identity(g.members)
	}
	first := g.members[0].entry.change_id
	end := first + u64(len(g.members))
	if seed.change_id < first || seed.change_id >= end || first == 0 || end - 1 > d.next_change_id do return {}, invalid
	for ch in d.changes {
		if ch.change_id >= first && ch.change_id < end do continue
		if ch.linked_change_id >= first && ch.linked_change_id < end || ch.group_id >= first && ch.group_id < end do return {}, invalid
	}
	for m, i in g.members {
		e := m.entry
		if e.change_id != first + u64(i) || e.change_id == LEDGER_LINK_POISON do return {}, invalid
		for other in d.entries {
			if other.id == e.id do continue
			if other.change_id == e.change_id do return {}, invalid
		}
		link, group: u64
		if len(g.members) == 2 do link = first + u64(1 - i)
		if len(g.members) >= 3 do link, group = LEDGER_LINK_POISON, first
		found := false
		for ch in d.changes {
			if ch.entry_id == e.id && ch.change_id > e.change_id do return {}, invalid
			if ch.change_id != e.change_id do continue
			if found || ch.bad_link || ch.bad_group || !ch.undoable || ch.entry_id != e.id || ch.kind != e.kind || ch.action != m.action do return {}, invalid
			if ch.linked_change_id != link || ch.group_id != group do return {}, invalid
			found = true
		}
		if !found && (len(d.changes) != LEDGER_MAX_CHANGES || d.changes[0].change_id <= e.change_id) do return {}, invalid
		if m.op == .Repair {
			if len(g.members) != 1 || m.action != .Out_Of_Band || e.status != .Out_Of_Band do return {}, invalid
			if e.snapshot_path == "" || e.hash == LEDGER_REMOVED_HASH do return {}, invalid
			if e.last_oob == e.hash || (e.last_oob != "missing" && !ledger_hex64_ok(e.last_oob)) do return {}, invalid
			continue
		}
		if e.prev_snapshot_path == "" || e.prev_hash == "" || e.prev_hash == LEDGER_REMOVED_HASH || e.last_oob != "" do return {}, invalid
		if m.op == .Removal {
			if len(g.members) != 1 || m.action != .Recorded || ledger_is_policy(e) || e.hash != LEDGER_REMOVED_HASH || e.status != .Reverted || e.snapshot_path != "" do return {}, invalid
		} else {
			if e.hash == LEDGER_REMOVED_HASH || e.snapshot_path == "" || e.snapshot_path == e.prev_snapshot_path do return {}, invalid
			if m.action == .Reverted {
				if e.status != .Reverted || m.op != .Replace || e.kind != .Mod || !strings.has_prefix(e.id, "mod:overlay:") do return {}, invalid
			} else if (m.action != .Recorded && m.action != .Approved) || (e.status != .Active && e.status != .Pending) do return {}, invalid
			if (m.op == .Policy) != ledger_is_policy(e) || ((m.op == .Skill_Patch || m.op == .Skill_Patch_Carry) && e.kind != .Skill) || (len(g.members) > 1 && m.op != .Replace) do return {}, invalid
		}
	}
	return g, ""
}

@(private = "file")
ledger_restore_hash :: proc(fd: posix.FD, st: posix.stat_t, limit: i64, dest: posix.FD = -1) -> (string, string) {
	if !posix.S_ISREG(st.st_mode) || st.st_size < 0 || i64(st.st_size) > limit do return "", "invalid restore file"
	ctx: hash.Context
	hash.init(&ctx, .SHA256)
	hash.update(&ctx, transmute([]u8)string(LEDGER_FILE_DOMAIN))
	ledger_hash_u64_le(&ctx, u64(st.st_size))
	n, ok, why := ledger_hash_fd(fd, &ctx, limit, dest, limit)
	if !ok do return "", why
	if n != i64(st.st_size) do return "", "file changed while reading"
	sum: [32]u8
	hash.final(&ctx, sum[:])
	return string(hex.encode(sum[:], context.temp_allocator)), ""
}

@(private = "file")
ledger_same_file :: proc(pfd: posix.FD, name: cstring, expected: posix.stat_t) -> bool {
	st: posix.stat_t
	return posix.fstatat(pfd, name, &st, {.SYMLINK_NOFOLLOW}) == .OK && posix.S_ISREG(st.st_mode) &&
	       st.st_dev == expected.st_dev && st.st_ino == expected.st_ino && st.st_size == expected.st_size && st.st_mode == expected.st_mode &&
	       st.st_mtim.tv_sec == expected.st_mtim.tv_sec && st.st_mtim.tv_nsec == expected.st_mtim.tv_nsec
}

// A producer captures this before admission, keeps the original bytes and
// uses the returned installed identity for rollback (never just the path).
// Re-open the same directory inode for each operation: plans may contain
// hundreds of members, so do not keep one descriptor per planned file.
@(private = "package")
Ledger_Target :: struct {
	path, digest: string,
	parent, file: posix.stat_t,
}

@(private = "package")
ledger_capture_target :: proc(path: string) -> (Ledger_Target, string) {
	cred: Ledger_Cred_Snap
	ledger_cred_snap_init(&cred)
	defer ledger_cred_snap_destroy(&cred)
	parent, base := filepath.dir(path), filepath.base(path)
	if base == "" || base == "." || base == ".." || strings.index_byte(path, 0) >= 0 do return {}, "invalid target path"
	pfd, pst, _, ok, perr := ledger_open_checked(parent, &cred, parent)
	if !ok do return {}, perr
	defer posix.close(pfd)
	if !posix.S_ISDIR(pst.st_mode) || posix.access(strings.clone_to_cstring(parent, context.temp_allocator), {.W_OK, .X_OK}) != .OK do return {}, "target directory is not writable"
	fd, st, _, opened, why := ledger_open_checked(path, &cred, path)
	t := Ledger_Target{path = path, parent = pst, file = st, digest = "missing"}
	if !opened {
		if why == "missing" do return t, ""
		return {}, why
	}
	defer posix.close(fd)
	t.digest, why = ledger_restore_hash(fd, st, LEDGER_FILE_MAX)
	return t, why
}

@(private = "package")
ledger_pin_parent :: proc(t: Ledger_Target) -> posix.FD {
	parent := filepath.dir(t.path)
	fd := posix.open(strings.clone_to_cstring(parent, context.temp_allocator), {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if fd < 0 do return -1
	st: posix.stat_t
	if posix.fstat(fd, &st) != .OK || st.st_dev != t.parent.st_dev || st.st_ino != t.parent.st_ino || fd_real_path(fd) != parent {
		posix.close(fd)
		return -1
	}
	return fd
}

@(private = "file")
ledger_matches_target :: proc(pfd: posix.FD, t: Ledger_Target) -> bool {
	cur, err := ledger_capture_target(t.path)
	if err != "" || cur.digest != t.digest || cur.parent.st_dev != t.parent.st_dev || cur.parent.st_ino != t.parent.st_ino do return false
	name := strings.clone_to_cstring(filepath.base(t.path), context.temp_allocator)
	if t.digest != "missing" do return ledger_same_file(pfd, name, t.file) && cur.file.st_nlink == t.file.st_nlink
	st: posix.stat_t
	return posix.fstatat(pfd, name, &st, {.SYMLINK_NOFOLLOW}) != .OK && posix.errno() == .ENOENT
}

@(private = "package")
ledger_confirm_target :: proc(t: Ledger_Target) -> string {
	fd := ledger_pin_parent(t)
	if fd < 0 do return "target directory changed"
	defer posix.close(fd)
	if !ledger_matches_target(fd, t) do return "target changed before confirmation"
	if posix.fsync(fd) != .OK do return "cannot sync target directory"
	return ""
}

// A non-empty returned path means the rename happened, even if subsequent
// confirmation failed. Callers may only undo that exact installation.
@(private = "package")
ledger_install :: proc(t: Ledger_Target, body: string, backup: posix.FD = -1, expected := "", restore_mode: posix.mode_t = {}) -> (installed: Ledger_Target, err: string) {
	pfd := ledger_pin_parent(t)
	if pfd < 0 do return {}, "target directory changed"
	defer posix.close(pfd)
	rnd: [16]u8
	crypto.rand_bytes(rnd[:])
	tmp := strings.clone_to_cstring(fmt.tprintf(".dh-write-%s", string(hex.encode(rnd[:], context.temp_allocator))), context.temp_allocator)
	tfd := posix.openat(pfd, tmp, {.RDWR, .CREAT, .EXCL, .NOFOLLOW, .CLOEXEC}, {.IRUSR, .IWUSR})
	if tfd < 0 do return {}, "cannot create staged file"
	defer posix.close(tfd)
	defer if installed.path == "" {
		st: posix.stat_t
		if posix.fstat(tfd, &st) == .OK && ledger_same_file(pfd, tmp, st) do posix.unlinkat(pfd, tmp, {})
	}
	want := expected
	if backup >= 0 {
		bst: posix.stat_t
		if posix.fstat(backup, &bst) != .OK do return {}, "invalid backup snapshot"
		digest, why := ledger_restore_hash(backup, bst, LEDGER_BACKUP_MAX, tfd)
		if why != "" do return {}, why
		if digest != expected do return {}, "backup snapshot hash mismatch"
		mode := (t.file.st_mode & {.IXUSR, .IRGRP, .IROTH}) | {.IRUSR, .IWUSR}
		if posix.fchmod(tfd, mode) != .OK do return {}, "cannot set restored file permissions"
	} else {
		if len(body) > LEDGER_BACKUP_MAX do return {}, "file exceeds backup snapshot size cap"
		want = ledger_payload_hash(LEDGER_FILE_DOMAIN, body, context.temp_allocator)
		if !ledger_write_all_fd(tfd, transmute([]u8)body) do return {}, "cannot write staged file"
		if restore_mode != {} {
			mode := (restore_mode & {.IXUSR, .IRGRP, .IROTH}) | {.IRUSR, .IWUSR}
			if posix.fchmod(tfd, mode) != .OK do return {}, "cannot restore original permissions"
		}
		if hook := memory_write_get_fail_hook(); hook != nil && hook(t.path) do return {}, "injected memory write failure"
	}
	st: posix.stat_t
	if posix.fsync(tfd) != .OK || posix.fstat(tfd, &st) != .OK || st.st_nlink != 1 || posix.lseek(tfd, 0, .SET) < 0 do return {}, "cannot sync staged file"
	staged, check := ledger_restore_hash(tfd, st, LEDGER_BACKUP_MAX)
	if check != "" || staged != want do return {}, "staged bytes changed"
	name := strings.clone_to_cstring(filepath.base(t.path), context.temp_allocator)
	if !ledger_matches_target(pfd, t) || !ledger_same_file(pfd, tmp, st) do return {}, "target or staged file changed"
	if t.digest == "missing" {
		if rename_exclusive_at(pfd, tmp, name) != .Ok do return {}, "cannot install without overwriting"
	} else if posix.renameat(pfd, tmp, pfd, name) != .OK do return {}, "cannot replace target"
	installed = Ledger_Target{path = t.path, digest = want, parent = t.parent, file = st}
	return installed, ledger_confirm_target(installed)
}

@(private = "package")
ledger_rollback :: proc(installed, original: Ledger_Target, previous: string) -> string {
	if installed.path == "" || installed.path != original.path || installed.parent.st_dev != original.parent.st_dev || installed.parent.st_ino != original.parent.st_ino do return "missing installation identity"
	if original.digest != "missing" {
		if ledger_payload_hash(LEDGER_FILE_DOMAIN, previous, context.temp_allocator) != original.digest do return "rollback bytes changed"
		_, err := ledger_install(installed, previous, restore_mode = original.file.st_mode)
		return err
	}
	fd := ledger_pin_parent(installed)
	if fd < 0 do return "rollback directory changed"
	defer posix.close(fd)
	name := strings.clone_to_cstring(filepath.base(installed.path), context.temp_allocator)
	if !ledger_matches_target(fd, installed) || posix.unlinkat(fd, name, {}) != .OK do return "cannot safely remove installed file"
	return ledger_confirm_target(original)
}

// File and policy destinations share checked installation and confirmation.
// No per-file progress bit grants permission after a restart.
@(private = "file")
Ledger_Restore :: struct {
	group:   Ledger_Group,
	targets: []Ledger_Target,
	policy:  string, // whole intended store when this is a per-policy change
}

@(private = "file")
ledger_file_restore :: proc(m: Ledger_Member, phase: Ledger_Phase, bdfd: posix.FD, t: ^Ledger_Target, preview: bool) -> string {
	e := m.entry
	before, after, backup := e.hash, e.prev_hash, e.prev_snapshot_path
	if m.op == .Repair do before, after, backup = e.last_oob, e.hash, e.snapshot_path
	if m.op == .Removal do before = "missing"
	if preview {
		backups := fd_real_path(bdfd)
		parent := filepath.dir(e.path)
		if backups == "" || parent == backups || (filepath.base(e.path) == LEDGER_FILE && parent == filepath.dir(backups)) do return "reserved ledger destination"
		cur, err := ledger_capture_target(e.path)
		if err != "" do return err
		if phase == .Held && cur.digest != after do return "completed target changed; cannot finalize"
		if cur.digest != before && (cur.digest != after || phase == .Available) do return "file changed since recording; refusing to overwrite"
		if before == "missing" && cur.digest == after && cur.file.st_nlink != 1 do return "ambiguous restored file links"
		t^ = cur
	}
	bak := posix.openat(bdfd, strings.clone_to_cstring(backup, context.temp_allocator), {.NOFOLLOW, .NONBLOCK, .CLOEXEC})
	if bak < 0 do return "backup snapshot missing or inaccessible"
	defer posix.close(bak)
	bst: posix.stat_t
	if posix.fstat(bak, &bst) != .OK || ledger_is_cred_inode(u64(bst.st_dev), u64(bst.st_ino), credential_ids()) do return "invalid or credential backup"
	if preview || t.digest == after {
		digest, err := ledger_restore_hash(bak, bst, LEDGER_BACKUP_MAX)
		if err != "" do return err
		if digest != after do return "backup snapshot hash mismatch"
		return ""
	}
	installed, err := ledger_install(t^, "", bak, after)
	if err == "" do t^ = installed
	return err
}

// Apply exactly one publication to either the admission copy or the live
// store. Restoring keeps BOTH references out of every v1 overwrite route.
// Completion consumes no individual member ahead of any other.
@(private = "file")
ledger_transition :: proc(d: ^Ledger_Data, g: Ledger_Group, phase: Ledger_Phase, a: runtime.Allocator) {
	scratch: virtual.Arena
	before: Ledger_Data
	if phase == .Released {
		_ = virtual.arena_init_growing(&scratch)
		before = ledger_snapshot_state(d, virtual.arena_allocator(&scratch))
	}
	defer if phase == .Released do virtual.arena_destroy(&scratch)
	for cur, i in d.groups do if cur.identity == g.identity {
		ordered_remove(&d.groups, i)
		break
	}
	if phase != .Released {
		if d.groups == nil do d.groups = make([dynamic]Ledger_Group, a)
		pending := g
		pending.phase = phase
		append(&d.groups, pending)
	}
	for m in g.members {
		old := m.entry
		e := ledger_entry_for(d, old.change_id)
		if phase != .Released {
			e.snapshot_path, e.prev_snapshot_path = "", ""
			continue
		}
		d.next_change_id += 1
		e.change_id = d.next_change_id
		e.prev_hash = old.hash
		e.hash = m.op == .Repair ? old.hash : old.prev_hash
		e.snapshot_path = m.op == .Repair ? old.snapshot_path : old.prev_snapshot_path
		e.prev_snapshot_path = ""
		e.status, e.pre_oob_status, e.last_oob = .Reverted, .Active, ""
		e.ts = g.completed
		for &ch in d.changes do if ch.entry_id == old.id do ch.undoable = false
		ledger_append_change(d, Ledger_Change{
			change_id    = e.change_id,
			entry_id     = e.id,
			kind         = e.kind,
			action       = .Reverted,
			who          = g.actor,
			why          = fmt.tprintf("reverted change #%d", old.change_id),
			diff_summary = ledger_sanitize_text(fmt.tprintf("restored %s", filepath.base(e.path)), LEDGER_CHANGE_DIFF_MAX),
			ts           = g.completed,
		}, a)
	}
	if phase == .Released do ledger_seal_delta(&before, d, a)
}

@(private = "file")
ledger_publish_transition :: proc(g: Ledger_Group, phase: Ledger_Phase) -> (Ledger_Publication, string) {
	result_allocator := context.temp_allocator
	arena: virtual.Arena
	_ = virtual.arena_init_growing(&arena)
	defer virtual.arena_destroy(&arena)
	context.temp_allocator = virtual.arena_allocator(&arena)
	sync.lock(&ledger_store.mu)
	defer sync.unlock(&ledger_store.mu)
	ledger_transition(&ledger_store.data, g, phase, ledger_arena_alloc_locked())
	outcome, why := ledger_commit_locked(durable = true)
	return outcome, strings.clone(why, result_allocator)
}

// The held receipt is terminal. Even a visible but unsynced receipt may
// only be confirmed and finalized, never used to install files again.
@(private = "file")
ledger_execute_group :: proc(plan: Ledger_Restore, bdfd: posix.FD, store: ^Ledger_Target) -> (released: bool, err: string) {
	g := plan.group
	if g.phase != .Held {
		if posix.fsync(bdfd) != .OK do return false, "cannot sync backups"
		if _, why := ledger_publish_transition(g, .Restoring); why != "" do return false, why
		for m in g.members {
			if slug := skill_managed_slug(m.entry.path); slug != "" && !skill_withdraw_exports_locked(slug) {
				return false, "cannot withdraw managed skill exports; retry Undo"
			}
		}
		for m, i in g.members {
			if ledger_is_policy(m.entry) {
				if plan.policy != "" {
					installed, why := ledger_install(store^, plan.policy)
					if why != "" do return false, why
					store^ = installed
				}
			} else if why := ledger_file_restore(m, g.phase, bdfd, &plan.targets[i], false); why != "" do return false, why
		}
	}
	if ledger_is_policy(g.members[0].entry) do plan.targets[0] = store^
	for target in plan.targets {
		if why := ledger_confirm_target(target); why != "" do return false, why
	}
	if g.phase == .Held {
		if !ledger_sync_dir(ledger_file_path()) do return false, "cannot sync held completion"
	} else if _, why := ledger_publish_transition(g, .Held); why != "" do return false, why

	for m, i in g.members {
		if m.entry.kind != .Skill do continue
		if why := skill_stats_reconcile_after_undo_locked(m, plan.targets[i]); why != "" {
			return false, fmt.tprintf("completion held for skill reconciliation: %s", why)
		}
	}
	for target in plan.targets {
		if why := ledger_confirm_target(target); why != "" do return false, why
	}
	outcome, why := ledger_publish_transition(g, .Released)
	if outcome == .Visible do return true, "completed; release sync uncertain, backups retained"
	if why != "" do return false, fmt.tprintf("completed; finalization deferred: %s", why)
	for m in g.members {
		name := m.op == .Repair ? m.entry.prev_snapshot_path : m.entry.snapshot_path
		if name != "" && !ledger_referenced(&ledger_store.data, name) do posix.unlinkat(bdfd, strings.clone_to_cstring(name, context.temp_allocator), {})
	}
	return true, ""
}

apply_ledger_undo :: proc(c: Ledger_Undo, caller: Caller) -> (Result, bool) {
	single := c.change_id > 0 || c.id != ""
	if !single && c.since_ts <= 0 do return fail("ledger_undo requires change_id, id, or since_ts"), false
	if len(c.id) > LEDGER_ID_MAX do return fail("invalid ledger id"), false
	if !single && caller.kind != .Internal && (caller_from_hub(caller) || caller_from_web(caller)) do return fail("Undo since is done at your Mac"), false

	done := make([dynamic]Ledger_Member, context.temp_allocator)
	skipped := make([dynamic]string, context.temp_allocator)
	defer {
		check_review_cb := false
		for m in done {
			if m.entry.kind == .Memory {
				memory_snapshot_invalidate()
				_ = memory_sync_bump_gen()
			}
			if m.op != .Repair && (m.entry.kind == .Memory || m.entry.kind == .Skill || m.entry.kind == .Policy) {
				check_review_cb = true
			}
		}
		if check_review_cb {
			_ = review_check_circuit_breaker(apply_pause = true)
		}
	}
	// Domain exclusion precedes the ledger writer. Keep skill publication
	// and graduation serialized until the one final harness sync.
	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)
	skills_changed := false
	defer if skills_changed {
		skills_snapshot_invalidate_locked()
		_, _ = skills_sync_harnesses_locked()
	}
	sync.lock(&runtime_policies_mu)
	defer sync.unlock(&runtime_policies_mu)
	// Independent copy: every commit destroys the store's arena.
	d, begin_err := ledger_begin_admission()
	defer ledger_end_admission()
	if begin_err != "" do return fail(begin_err), false
	bdfd, opened, why := ledger_open_backups_dir()
	if !opened do return fail(why), false
	defer posix.close(bdfd)

	selected := make([dynamic]Ledger_Restore, context.temp_allocator)
	seen := make(map[string]bool, context.temp_allocator)
	policies: Runtime_Policy_Preview
	destinations := make(map[string]string, context.temp_allocator)
	candidates := slice.clone(d.entries[:], context.temp_allocator)
	slice.sort_by(candidates, proc(a, b: Ledger_Entry) -> bool {return a.change_id > b.change_id})
	for e in candidates {
		if single {
			if c.change_id != 0 ? e.change_id != c.change_id : e.id != c.id do continue
		} else {
			if seen[e.id] do continue
			ch := ledger_change_for(&d, e.change_id)
			if ch != nil && (!ch.undoable || ch.ts < c.since_ts) do continue
			if ch == nil && (e.ts < c.since_ts || (ledger_group_for(&d, e.change_id) == nil && e.prev_snapshot_path == "" && e.status != .Out_Of_Band)) do continue
		}
		g, err := ledger_undo_group(&d, e)
		if err == "" do err = ledger_undo_refusal(&d, g, &destinations)
		if err != "" {
			if single do return fail(err), false
			append(&skipped, e.id)
			continue
		}
		for m in g.members do seen[m.entry.id] = true
		plan := Ledger_Restore{group = g, targets = make([]Ledger_Target, len(g.members), context.temp_allocator)}
		for m, i in g.members {
			if ledger_is_policy(m.entry) {
				if len(g.members) != 1 do return fail("invalid policy group"), false
				before, after, snap := m.entry.hash, m.entry.prev_hash, m.entry.prev_snapshot_path
				if m.op == .Repair do before, after, snap = m.entry.last_oob, m.entry.hash, m.entry.snapshot_path
				cred: Ledger_Cred_Snap
				ledger_cred_snap_init(&cred)
				defer ledger_cred_snap_destroy(&cred)
				payload, _, ok, why := ledger_read_policy_backup(bdfd, snap, after, &cred)
				if !ok {err = why; break}
				capacity: bool
				plan.policy, capacity, err = runtime_policy_preview_locked(&policies, m.entry.id[len("policy:"):], before, after, payload, g.phase)
				if capacity do return fail(err), false
			} else {
				err = ledger_file_restore(m, g.phase, bdfd, &plan.targets[i], true)
			}
			if err != "" do break
		}
		if err != "" {
			if single do return fail(err), false
			for m in g.members do append(&skipped, m.entry.id)
			continue
		}
		append(&selected, plan)
		if single do break
	}
	if c.change_id == 0 && c.id != "" && len(selected) == 0 && !ledger_data_has_entry(&d, c.id) do return fail("entry not found"), false
	if single && len(selected) == 0 do return fail("change not found or not the latest undoable change for this entry"), false

	actor := caller_from_web(caller) ? "user (web)" : "user"
	now := time.now()._nsec / 1_000_000_000
	for &plan in selected {
		g := &plan.group
		if g.phase != .Held do g.actor, g.completed = actor, now
		if d.next_change_id > u64(max(i64)) - u64(len(g.members)) do return fail("ledger capacity exceeded"), false
		for phase in ([3]Ledger_Phase{.Restoring, .Held, .Released}) {
			if g.phase == .Held && phase != .Released do continue
			ledger_transition(&d, g^, phase, context.temp_allocator)
			if err := ledger_admit(&d); err != "" do return fail(err), false
		}
	}
	for plan, i in selected {
		g := plan.group
		for m in g.members do if skill_managed_slug(m.entry.path) != "" {
			skills_changed = true
			skills_snapshot_invalidate_locked()
		}
		released, err := ledger_execute_group(plan, bdfd, &policies.store)
		prior_files := len(done)
		if released do append(&done, ..g.members)
		if err != "" {
			return fail(fmt.tprintf("Undo stopped: completed groups: %d (%d files) before group #%d: %s", i, prior_files, g.members[0].entry.change_id, err)), false
		}
	}
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"undone":%d,"ids":[`, len(done))
	for m, i in done {
		if i > 0 do strings.write_byte(&b, ',')
		json_quote(&b, m.entry.id)
	}
	strings.write_string(&b, `],"skipped":[`)
	for id, i in skipped {
		if i > 0 do strings.write_byte(&b, ',')
		json_quote(&b, id)
	}
	strings.write_string(&b, "]}")
	return {ok = true, data = strings.to_string(b)}, false
}
