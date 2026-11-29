package core

// Shared MAC'd provenance & content-hash ledger (#191 item 6 / #192 Step 4).
//
// Used by both Lua mods (#191) and the Atlas learning loop (#192: memory, skills, prompts).
// Stored at <data_dir>/ledger.json and authenticated with the session holder's 256-bit HMAC
// key via macfile_write / macfile_read (kind = "ledger"). When running without a holder (unit
// tests or in-process core without keep_sessions), an ephemeral per-run 32-byte in-memory key
// is generated via crypto.rand_bytes and never written to disk.
//
// Security properties:
// - Fail closed on missing/bad MAC, wrong kind, symlinks, FIFOs, oversized or deep JSON.
//   A rejected/tampered ledger.json is NEVER silently treated as empty or overwritten:
//   ledger_record refuses, ledger_check fails closed, and ledger_list reports rejected=true.
// - Domain-separated, length-prefixed SHA-256 for single files vs directories.
// - Single-FD O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC + openat/fdopendir directory traversal with
//   depth, entry, and total-byte caps; every descendant regular file is checked against
//   settings_credential, show_secret, and credential_fd; symlinks and special files are refused.
// - Single-FD atomic hash + immutable 0600 backup snapshots in <data_dir>/ledger-backups/
//   (archive-never-delete). Directory backups store actual restorable file bytes up to 4 MiB;
//   larger trees record undoable=false honestly.
// - Enforces macfile_max before committing ledger.json and rolls back in-memory state on save
//   failure.
// - Out-of-band edit detection (ledger_check) deduplicates repeated OOB events via last_oob_hash
//   and reconciles status back to active if the exact original content is restored.

import "base:runtime"
import "core:crypto"
import "core:crypto/hash"
import "core:encoding/hex"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:time"
import jg "../jsonguard"

LEDGER_KIND :: "ledger"
LEDGER_FILE :: "ledger.json"
LEDGER_BACKUPS_DIR :: "ledger-backups"
LEDGER_VERSION :: 1
LEDGER_MAX_DEPTH :: 8

LEDGER_FILE_DOMAIN :: "deckhand-ledger-file-v1\x00"
LEDGER_DIR_DOMAIN :: "deckhand-ledger-dir-v1\x00"
LEDGER_DIRBAK_MAGIC :: "deckhand-dirbak-v1\x00"

LEDGER_MAX_ENTRIES :: 2048
LEDGER_MAX_CHANGES :: 500
LEDGER_ID_MAX :: 256
LEDGER_WHO_MAX :: 128
LEDGER_WHY_MAX :: 512
LEDGER_ENTRY_DIFF_MAX :: 256   // brief summary stored on Ledger_Entry
LEDGER_CHANGE_DIFF_MAX :: 1024 // 1 KiB full redacted summary stored on Ledger_Change
LEDGER_FILE_MAX :: 16 * 1024 * 1024 // 16 MiB per hashed file
LEDGER_TREE_MAX_DEPTH :: 16
LEDGER_TREE_MAX_ENTRIES :: 2048     // total visited entries (files + directories)
LEDGER_TREE_MAX_BYTES :: 32 * 1024 * 1024 // 32 MiB total hashed bytes per tree
LEDGER_BACKUP_MAX :: 4 * 1024 * 1024      // 4 MiB max backup snapshot size

Ledger_Kind :: enum u8 {
	Mod,
	Skill,
	Memory,
	Prompt,
}

LEDGER_KIND_NAMES := [Ledger_Kind]string {
	.Mod    = "mod",
	.Skill  = "skill",
	.Memory = "memory",
	.Prompt = "prompt",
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
	diff_summary:       string, // brief redacted summary (capped at LEDGER_ENTRY_DIFF_MAX)
	prev_hash:          string,
	prev_snapshot_path: string,
	snapshot_path:      string, // current version's restorable backup under <data_dir>/ledger-backups/
	last_oob_hash:      string, // deduplicates repeated ledger_check OOB events
	ts:                 i64,
	change_id:          u64,
}

Ledger_Change :: struct {
	change_id:    u64,
	entry_id:     string,
	kind:         Ledger_Kind,
	action:       Ledger_Action,
	who:          string,
	why:          string,
	diff_summary: string, // full redacted summary (capped at LEDGER_CHANGE_DIFF_MAX)
	ts:           i64,
	undoable:     bool,
}

Ledger_Data :: struct {
	next_change_id: u64,
	entries:        [dynamic]Ledger_Entry,
	changes:        [dynamic]Ledger_Change,
}

Ledger_Oob_Item :: struct {
	id:            string,
	kind:          Ledger_Kind,
	expected_hash: string,
	actual_hash:   string,
	missing:       bool,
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

// ---- runtime state ----

@(private = "file")
Ledger_Store :: struct {
	mu:            sync.Mutex,
	has_key:       bool,
	ephemeral_key: bool,
	key:           [MACFILE_KEY_LEN]u8,
	dir_override:  string, // tests may override <data_dir>
	loaded:        bool,
	rejected:      bool,   // true when an existing ledger.json failed MAC/shape/parse verification
	reject_reason: string, // heap-owned reason when rejected == true
	data:          Ledger_Data,
}

@(private = "file")
ledger_store: Ledger_Store

// ---- key & lifecycle helpers ----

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
ledger_entry_free :: proc(e: ^Ledger_Entry, allocator := context.allocator) {
	delete(e.id, allocator)
	delete(e.path, allocator)
	delete(e.hash, allocator)
	delete(e.who, allocator)
	delete(e.why, allocator)
	delete(e.diff_summary, allocator)
	delete(e.prev_hash, allocator)
	delete(e.prev_snapshot_path, allocator)
	delete(e.snapshot_path, allocator)
	delete(e.last_oob_hash, allocator)
}

@(private = "file")
ledger_change_free :: proc(c: ^Ledger_Change, allocator := context.allocator) {
	delete(c.entry_id, allocator)
	delete(c.who, allocator)
	delete(c.why, allocator)
	delete(c.diff_summary, allocator)
}

@(private = "file")
ledger_data_free :: proc(d: ^Ledger_Data, allocator := context.allocator) {
	for &e in d.entries do ledger_entry_free(&e, allocator)
	delete(d.entries)
	for &c in d.changes do ledger_change_free(&c, allocator)
	delete(d.changes)
	d^ = {}
}

@(private = "file")
ledger_entry_clone :: proc(e: Ledger_Entry, allocator := context.allocator) -> Ledger_Entry {
	return Ledger_Entry {
		id                 = strings.clone(e.id, allocator),
		kind               = e.kind,
		path               = strings.clone(e.path, allocator),
		hash               = strings.clone(e.hash, allocator),
		status             = e.status,
		who                = strings.clone(e.who, allocator),
		why                = strings.clone(e.why, allocator),
		diff_summary       = strings.clone(e.diff_summary, allocator),
		prev_hash          = strings.clone(e.prev_hash, allocator),
		prev_snapshot_path = strings.clone(e.prev_snapshot_path, allocator),
		snapshot_path      = strings.clone(e.snapshot_path, allocator),
		last_oob_hash      = strings.clone(e.last_oob_hash, allocator),
		ts                 = e.ts,
		change_id          = e.change_id,
	}
}

@(private = "file")
ledger_change_clone :: proc(c: Ledger_Change, allocator := context.allocator) -> Ledger_Change {
	return Ledger_Change {
		change_id    = c.change_id,
		entry_id     = strings.clone(c.entry_id, allocator),
		kind         = c.kind,
		action       = c.action,
		who          = strings.clone(c.who, allocator),
		why          = strings.clone(c.why, allocator),
		diff_summary = strings.clone(c.diff_summary, allocator),
		ts           = c.ts,
		undoable     = c.undoable,
	}
}

@(private = "file")
ledger_data_clone :: proc(d: ^Ledger_Data, allocator := context.allocator) -> Ledger_Data {
	out := Ledger_Data {
		next_change_id = d.next_change_id,
		entries        = make([dynamic]Ledger_Entry, 0, len(d.entries), allocator),
		changes        = make([dynamic]Ledger_Change, 0, len(d.changes), allocator),
	}
	for e in d.entries do append(&out.entries, ledger_entry_clone(e, allocator))
	for c in d.changes do append(&out.changes, ledger_change_clone(c, allocator))
	return out
}

// Resets in-memory ledger state and key (primarily for unit tests).
ledger_reset :: proc(dir_override := "") {
	sync.lock(&ledger_store.mu)
	defer sync.unlock(&ledger_store.mu)
	ledger_data_free(&ledger_store.data, runtime.heap_allocator())
	for &b in ledger_store.key do b = 0
	ledger_store.has_key = false
	ledger_store.ephemeral_key = false
	ledger_store.loaded = false
	ledger_store.rejected = false
	delete(ledger_store.reject_reason, runtime.heap_allocator())
	ledger_store.reject_reason = ""
	delete(ledger_store.dir_override, runtime.heap_allocator())
	ledger_store.dir_override = dir_override != "" ? strings.clone(dir_override, runtime.heap_allocator()) : ""
}

// Sets the 32-byte HMAC key (from the session holder's WELCOME or a test) and loads
// <data_dir>/ledger.json if present. Fails closed on a tampered or malformed file.
ledger_set_key :: proc(key: []u8) -> (loaded: bool, why: string) {
	if len(key) != MACFILE_KEY_LEN do return false, "bad key length"
	sync.lock(&ledger_store.mu)
	defer sync.unlock(&ledger_store.mu)
	copy(ledger_store.key[:], key)
	ledger_store.has_key = true
	ledger_store.ephemeral_key = false
	return ledger_load_locked()
}

@(private = "file")
ledger_ensure_key_locked :: proc() {
	if ledger_store.has_key do return
	crypto.rand_bytes(ledger_store.key[:])
	ledger_store.has_key = true
	ledger_store.ephemeral_key = true
}

// ---- enum & hex helpers ----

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

// ---- domain-separated, length-prefixed hashing & openat single-FD snapshot reading ----

@(private = "file")
ledger_put_u64_le :: proc(dst: ^[8]u8, v: u64) {
	dst[0] = u8(v)
	dst[1] = u8(v >> 8)
	dst[2] = u8(v >> 16)
	dst[3] = u8(v >> 24)
	dst[4] = u8(v >> 32)
	dst[5] = u8(v >> 40)
	dst[6] = u8(v >> 48)
	dst[7] = u8(v >> 56)
}

@(private = "file")
ledger_hash_u64_le :: proc(ctx: ^hash.Context, v: u64) {
	b: [8]u8
	ledger_put_u64_le(&b, v)
	hash.update(ctx, b[:])
}

@(private = "file")
Ledger_Tree_File :: struct {
	rel:   string,
	bytes: []u8,
}

@(private = "file")
Ledger_Path_Snapshot :: struct {
	digest:      string,
	is_dir:      bool,
	total_bytes: i64,
	file_bytes:  []u8,              // populated for regular files
	tree_files:  []Ledger_Tree_File, // sorted, populated for directories
}

@(private = "file")
ledger_read_reg_fd :: proc(fd: posix.FD, st: posix.stat_t, max_bytes: i64, allocator := context.temp_allocator) -> (data: []u8, ok: bool, why: string) {
	if !posix.S_ISREG(st.st_mode) do return nil, false, "not a regular file"
	if st.st_size < 0 || i64(st.st_size) > max_bytes do return nil, false, "file too large"
	if st.st_size == 0 do return nil, true, ""
	buf := make([dynamic]u8, 0, int(st.st_size), allocator)
	chunk: [32 * 1024]u8
	for {
		n := posix.read(fd, raw_data(chunk[:]), len(chunk))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return nil, false, "cannot read file"
		}
		if n == 0 do break
		if i64(len(buf)) + i64(n) > max_bytes do return nil, false, "file grew past limit"
		append(&buf, ..chunk[:n])
	}
	return buf[:], true, ""
}

// Walks a verified directory fd via fdopendir + readdir + openat(O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC).
// Takes ownership of dir_fd (closes it via closedir on all paths).
@(private = "file")
ledger_walk_dir_fd :: proc(
	dir_fd: posix.FD,
	dir_path: string,
	rel_prefix: string,
	depth: int,
	visited_entries: ^int,
	total_bytes: ^i64,
	out: ^[dynamic]Ledger_Tree_File,
	allocator := context.temp_allocator,
) -> (ok: bool, why: string) {
	if depth > LEDGER_TREE_MAX_DEPTH {
		posix.close(dir_fd)
		return false, "directory nested too deeply"
	}
	d := posix.fdopendir(dir_fd)
	if d == nil {
		posix.close(dir_fd)
		return false, "cannot open directory stream"
	}
	defer posix.closedir(d)

	names := make([dynamic]string, context.temp_allocator)
	for {
		e := posix.readdir(d)
		if e == nil do break
		name := string(cstring(raw_data(e.d_name[:])))
		if name == "." || name == ".." || name == ".git" do continue
		append(&names, strings.clone(name, context.temp_allocator))
	}

	for name in names {
		visited_entries^ += 1
		if visited_entries^ > LEDGER_TREE_MAX_ENTRIES {
			return false, "too many entries in directory"
		}
		child_full := fmt.tprintf("%s/%s", strings.trim_right(dir_path, "/"), name)
		child_rel := rel_prefix == "" ? strings.clone(name, allocator) : fmt.aprintf("%s/%s", rel_prefix, name, allocator = allocator)
		cname := strings.clone_to_cstring(name, context.temp_allocator)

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
		if posix.S_ISDIR(cst.st_mode) {
			if settings_credential(child_full) || show_secret(child_full) {
				posix.close(cfd)
				return false, "credential or secret path refused"
			}
			// ledger_walk_dir_fd takes ownership of cfd and closes it
			if wok, wwhy := ledger_walk_dir_fd(cfd, child_full, child_rel, depth + 1, visited_entries, total_bytes, out, allocator); !wok {
				return false, wwhy
			}
		} else if posix.S_ISREG(cst.st_mode) {
			if settings_credential(child_full) || show_secret(child_full) || credential_fd(cfd, u64(cst.st_dev), u64(cst.st_ino)) {
				posix.close(cfd)
				return false, "credential or secret file refused"
			}
			rem := LEDGER_TREE_MAX_BYTES - total_bytes^
			if rem < 0 do rem = 0
			cap_n := min(i64(LEDGER_FILE_MAX), rem)
			if i64(cst.st_size) > cap_n {
				posix.close(cfd)
				return false, i64(cst.st_size) > LEDGER_FILE_MAX ? "file too large" : "directory exceeds total size cap"
			}
			bytes, rok, rwhy := ledger_read_reg_fd(cfd, cst, cap_n, allocator)
			posix.close(cfd)
			if !rok do return false, rwhy
			total_bytes^ += i64(len(bytes))
			append(out, Ledger_Tree_File{rel = child_rel, bytes = bytes})
		} else {
			posix.close(cfd)
			return false, "non-regular file refused"
		}
	}
	return true, ""
}

// Single-FD atomic read + domain-separated, length-prefixed SHA-256 of a regular file or directory.
// Refuses symlinks, FIFOs, devices, sockets, credential/secret paths/inodes, and oversized/deep trees.
@(private = "file")
ledger_read_path_snapshot :: proc(path: string, check_credentials: bool, allocator := context.temp_allocator) -> (snap: Ledger_Path_Snapshot, ok: bool, why: string) {
	if path == "" || strings.index_byte(path, 0) >= 0 do return {}, false, "invalid path"
	if check_credentials && (settings_credential(path) || show_secret(path)) {
		return {}, false, "credential or secret path refused"
	}
	cpath := strings.clone_to_cstring(path, context.temp_allocator)
	fd := posix.open(cpath, {.NOFOLLOW, .NONBLOCK, .CLOEXEC})
	if fd < 0 {
		e := posix.errno()
		if e == .ENOENT do return {}, false, "missing"
		if e == .ELOOP do return {}, false, "symlink refused"
		return {}, false, fmt.tprintf("cannot open: %s", posix.strerror(e))
	}
	st: posix.stat_t
	if posix.fstat(fd, &st) != .OK {
		posix.close(fd)
		return {}, false, "cannot stat"
	}

	ctx: hash.Context
	hash.init(&ctx, .SHA256)

	if posix.S_ISREG(st.st_mode) {
		defer posix.close(fd)
		if check_credentials && credential_fd(fd, u64(st.st_dev), u64(st.st_ino)) {
			return {}, false, "credential file refused"
		}
		bytes, rok, rwhy := ledger_read_reg_fd(fd, st, LEDGER_FILE_MAX, allocator)
		if !rok do return {}, false, rwhy
		hash.update(&ctx, transmute([]u8)string(LEDGER_FILE_DOMAIN))
		ledger_hash_u64_le(&ctx, u64(len(bytes)))
		if len(bytes) > 0 do hash.update(&ctx, bytes)
		sum: [32]u8
		hash.final(&ctx, sum[:])
		return Ledger_Path_Snapshot {
			digest      = strings.clone(string(hex.encode(sum[:], context.temp_allocator)), allocator),
			is_dir      = false,
			total_bytes = i64(len(bytes)),
			file_bytes  = bytes,
		}, true, ""
	}

	if posix.S_ISDIR(st.st_mode) {
		files := make([dynamic]Ledger_Tree_File, allocator)
		visited := 0
		total: i64 = 0
		// ledger_walk_dir_fd takes ownership of fd and closes it
		if wok, wwhy := ledger_walk_dir_fd(fd, path, "", 0, &visited, &total, &files, allocator); !wok {
			return {}, false, wwhy
		}
		slice.sort_by(files[:], proc(a, b: Ledger_Tree_File) -> bool {
			return a.rel < b.rel
		})
		hash.update(&ctx, transmute([]u8)string(LEDGER_DIR_DOMAIN))
		ledger_hash_u64_le(&ctx, u64(len(files)))
		for item in files {
			ledger_hash_u64_le(&ctx, u64(len(item.rel)))
			hash.update(&ctx, transmute([]u8)item.rel)
			ledger_hash_u64_le(&ctx, u64(len(item.bytes)))
			if len(item.bytes) > 0 do hash.update(&ctx, item.bytes)
		}
		sum: [32]u8
		hash.final(&ctx, sum[:])
		return Ledger_Path_Snapshot {
			digest      = strings.clone(string(hex.encode(sum[:], context.temp_allocator)), allocator),
			is_dir      = true,
			total_bytes = total,
			tree_files  = files[:],
		}, true, ""
	}

	posix.close(fd)
	return {}, false, "not a regular file or directory"
}

// Computes the domain-separated, length-prefixed 64-hex SHA-256 of a regular file or directory.
ledger_hash_path :: proc(path: string, allocator := context.temp_allocator) -> (digest: string, is_dir: bool, ok: bool, why: string) {
	snap, sok, swhy := ledger_read_path_snapshot(path, check_credentials = true, allocator = context.temp_allocator)
	if !sok do return "", false, false, swhy
	return strings.clone(snap.digest, allocator), snap.is_dir, true, ""
}

// ---- path validation ----

@(private = "file")
ledger_path_canonical :: proc(path: string) -> (canonical: string, ok: bool, why: string) {
	if path == "" || !strings.has_prefix(path, "/") || strings.index_byte(path, 0) >= 0 {
		return "", false, "path must be an absolute path"
	}
	cleaned, _ := filepath.clean(path, context.temp_allocator)
	if settings_credential(cleaned) || show_secret(cleaned) {
		return "", false, "credential or secret path refused"
	}
	cpath := strings.clone_to_cstring(cleaned, context.temp_allocator)
	st: posix.stat_t
	if posix.lstat(cpath, &st) != .OK {
		if posix.errno() == .ENOENT do return "", false, "path does not exist"
		return "", false, "cannot stat path"
	}
	if posix.S_ISLNK(st.st_mode) do return "", false, "symlink refused"
	if !posix.S_ISREG(st.st_mode) && !posix.S_ISDIR(st.st_mode) do return "", false, "not a regular file or directory"

	canon := real_path(cleaned)
	if canon == "" do canon = cleaned
	if settings_credential(canon) || show_secret(canon) {
		return "", false, "credential or secret path refused"
	}
	return canon, true, ""
}

// ---- backup snapshots (archive-never-delete, single-FD bytes) ----

@(private = "file")
ledger_backups_dir_ready :: proc() -> (dir: string, ok: bool, why: string) {
	dir = ledger_backups_dir(context.temp_allocator)
	if dir == "" do return "", false, "no data dir"
	parent := filepath.dir(dir)
	if parent != "" && !os.is_dir(parent) {
		_ = os.make_directory_all(parent, {.Read_User, .Write_User, .Execute_User})
	}
	cdir := strings.clone_to_cstring(dir, context.temp_allocator)
	posix.mkdir(cdir, posix.S_IRWXU)
	st: posix.stat_t
	if posix.lstat(cdir, &st) != .OK do return "", false, "cannot create ledger-backups"
	if !posix.S_ISDIR(st.st_mode) || st.st_uid != posix.getuid() do return "", false, "ledger-backups is not a directory of ours"
	if st.st_mode & (posix.S_IRWXG | posix.S_IRWXO) != {} {
		if posix.chmod(cdir, posix.S_IRWXU) != .OK do return "", false, "cannot chmod ledger-backups"
	}
	return dir, true, ""
}

@(private = "file")
ledger_write_backup_bytes :: proc(dst_path: string, data: []u8) -> bool {
	cdst := strings.clone_to_cstring(dst_path, context.temp_allocator)
	fd := posix.open(cdst, {.WRONLY, .CREAT, .EXCL, .NOFOLLOW, .CLOEXEC}, {.IRUSR, .IWUSR})
	if fd < 0 do return false
	rest := data
	for len(rest) > 0 {
		n := posix.write(fd, raw_data(rest), uint(len(rest)))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			posix.close(fd)
			posix.unlink(cdst)
			return false
		}
		rest = rest[n:]
	}
	ok := posix.fsync(fd) == .OK
	posix.close(fd)
	if !ok do posix.unlink(cdst)
	return ok
}

// Writes an immutable 0600 restorable backup snapshot directly from the already-read bytes of
// `snap` (no reopen TOCTOU).
// - For single files: fails if over LEDGER_BACKUP_MAX or on write error.
// - For directories: writes a restorable binary bundle if total_bytes <= LEDGER_BACKUP_MAX;
//   if over LEDGER_BACKUP_MAX, returns ("", true, "") so the entry is recorded with undoable=false.
@(private = "file")
ledger_save_backup_from_snapshot :: proc(snap: ^Ledger_Path_Snapshot, change_id: u64, allocator := context.temp_allocator) -> (dst: string, ok: bool, why: string) {
	bdir, bok, bwhy := ledger_backups_dir_ready()
	if !bok do return "", false, bwhy
	prefix := len(snap.digest) >= 12 ? snap.digest[:12] : snap.digest
	rnd: [4]u8
	crypto.rand_bytes(rnd[:])
	nonce := string(hex.encode(rnd[:], context.temp_allocator))

	if !snap.is_dir {
		if snap.total_bytes > LEDGER_BACKUP_MAX {
			return "", false, "file exceeds backup snapshot size cap"
		}
		out_path := fmt.tprintf("%s/%d-%s-%s.bak", bdir, change_id, prefix, nonce)
		if !ledger_write_backup_bytes(out_path, snap.file_bytes) {
			return "", false, "cannot write backup snapshot"
		}
		return strings.clone(out_path, allocator), true, ""
	}

	// Directory: capture actual file contents into a restorable binary bundle if within LEDGER_BACKUP_MAX.
	if snap.total_bytes > LEDGER_BACKUP_MAX {
		return "", true, "" // honestly un-undoable (no fake snapshot path)
	}
	buf := make([dynamic]u8, 0, int(snap.total_bytes) + 256, context.temp_allocator)
	append(&buf, ..transmute([]u8)string(LEDGER_DIRBAK_MAGIC))
	n_le: [8]u8
	ledger_put_u64_le(&n_le, u64(len(snap.tree_files)))
	append(&buf, ..n_le[:])
	for item in snap.tree_files {
		rlen_le: [8]u8
		ledger_put_u64_le(&rlen_le, u64(len(item.rel)))
		append(&buf, ..rlen_le[:])
		append(&buf, ..transmute([]u8)item.rel)
		blen_le: [8]u8
		ledger_put_u64_le(&blen_le, u64(len(item.bytes)))
		append(&buf, ..blen_le[:])
		if len(item.bytes) > 0 do append(&buf, ..item.bytes)
		if i64(len(buf)) > LEDGER_BACKUP_MAX + 64 * 1024 {
			return "", true, "" // overhead pushed bundle over cap: honestly un-undoable
		}
	}
	out_path := fmt.tprintf("%s/%d-%s-%s.dirbak", bdir, change_id, prefix, nonce)
	if !ledger_write_backup_bytes(out_path, buf[:]) {
		return "", false, "cannot write directory backup bundle"
	}
	return strings.clone(out_path, allocator), true, ""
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
	if include_internal && e.last_oob_hash != "" {
		strings.write_string(b, `,"last_oob_hash":`); json_quote(b, e.last_oob_hash)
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
	strings.write_byte(b, '}')
}

@(private = "file")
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
	strings.write_string(&b, "]}")
	return strings.to_string(b)
}

// Parses and validates a MAC-verified ledger.json body. Fails closed on any shape, depth, type,
// enum, duplicate-id, or hash error. Pure (tested directly in json_guard_test.odin and ledger_test.odin).
ledger_parse :: proc(body: string, allocator := context.allocator) -> (out: Ledger_Data, ok: bool, why: string) {
	if !json_shape_ok(body, 32 * LEDGER_MAX_ENTRIES + 16 * LEDGER_MAX_CHANGES + 128) {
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
	cleanup := true
	defer if cleanup {
		tmp := Ledger_Data{entries = entries, changes = changes}
		ledger_data_free(&tmp, allocator)
	}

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
		seen[string(id)] = true
		kind, kok := ledger_kind_parse(string(kstr))
		status, stok := ledger_status_parse(string(sstr))
		if !kok || !stok do return {}, false, "bad entry kind or status"
		if !ledger_hex64_ok(string(hstr)) do return {}, false, "bad entry hash"
		if phstr != "" && !ledger_hex64_ok(string(phstr)) do return {}, false, "bad prev_hash"
		if cid < 0 do return {}, false, "bad change_id"
		snap_s := ""
		if sv, has_s := o["snapshot_path"]; has_s {
			ss, ss_ok := sv.(json.String)
			if !ss_ok do return {}, false, "bad snapshot_path"
			snap_s = string(ss)
		}
		oob_s := ""
		if ov, has_o := o["last_oob_hash"]; has_o {
			os_, os_ok := ov.(json.String)
			if !os_ok do return {}, false, "bad last_oob_hash"
			oob_s = string(os_)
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
			last_oob_hash      = strings.clone(oob_s, allocator),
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
		if cid < 0 || eid == "" || len(eid) > LEDGER_ID_MAX do return {}, false, "bad change id"
		kind, kok := ledger_kind_parse(string(kstr))
		action, aok := ledger_action_parse(string(astr))
		if !kok || !aok do return {}, false, "bad change kind or action"
		append(&changes, Ledger_Change {
			change_id    = u64(cid),
			entry_id     = strings.clone(string(eid), allocator),
			kind         = kind,
			action       = action,
			who          = strings.clone(string(who), allocator),
			why          = strings.clone(string(why_s), allocator),
			diff_summary = strings.clone(string(diff_s), allocator),
			ts           = i64(ts),
			undoable     = bool(undo),
		})
	}

	cleanup = false
	return Ledger_Data{next_change_id = u64(ncid), entries = entries, changes = changes}, true, ""
}

// ---- persistence (locked) ----

@(private = "file")
ledger_set_rejected_locked :: proc(why: string) {
	ledger_store.rejected = true
	delete(ledger_store.reject_reason, runtime.heap_allocator())
	ledger_store.reject_reason = strings.clone(why, runtime.heap_allocator())
}

@(private = "file")
ledger_clear_rejected_locked :: proc() {
	ledger_store.rejected = false
	delete(ledger_store.reject_reason, runtime.heap_allocator())
	ledger_store.reject_reason = ""
}

@(private = "file")
ledger_load_locked :: proc() -> (ok: bool, why: string) {
	ledger_ensure_key_locked()
	path := ledger_file_path(context.temp_allocator)
	if path == "" {
		ledger_store.loaded = true
		ledger_clear_rejected_locked()
		return false, "no data dir"
	}
	body, rok, rwhy := macfile_read(path, LEDGER_KIND, ledger_store.key[:], context.temp_allocator)
	if !rok {
		ledger_data_free(&ledger_store.data, runtime.heap_allocator())
		ledger_store.loaded = true
		if rwhy == "missing" {
			ledger_clear_rejected_locked()
			return false, rwhy
		}
		ledger_set_rejected_locked(rwhy)
		log_ln("Deckhand: ledger.json rejected:", rwhy)
		return false, rwhy
	}
	parsed, pok, pwhy := ledger_parse(body, runtime.heap_allocator())
	if !pok {
		ledger_data_free(&ledger_store.data, runtime.heap_allocator())
		ledger_store.loaded = true
		ledger_set_rejected_locked(pwhy)
		log_ln("Deckhand: ledger.json rejected:", pwhy)
		return false, pwhy
	}
	ledger_data_free(&ledger_store.data, runtime.heap_allocator())
	ledger_store.data = parsed
	ledger_store.loaded = true
	ledger_clear_rejected_locked()
	return true, ""
}

@(private = "file")
ledger_ensure_loaded_locked :: proc() {
	if !ledger_store.loaded do _, _ = ledger_load_locked()
}

// Enforces macfile_max (trimming oldest change-log entries if needed) before writing ledger.json.
// Never commits a file that macfile_read would later reject.
@(private = "file")
ledger_save_data_locked :: proc(d: ^Ledger_Data) -> (ok: bool, why: string) {
	ledger_ensure_key_locked()
	path := ledger_file_path(context.temp_allocator)
	if path == "" do return false, "no data dir"
	dir := filepath.dir(path)
	if dir != "" && !os.is_dir(dir) {
		if err := os.make_directory_all(dir, {.Read_User, .Write_User, .Execute_User}); err != nil {
			return false, "cannot create data dir"
		}
	}
	body := ledger_serialize(d, context.temp_allocator)
	for len(body) > macfile_max && len(d.changes) > 0 {
		ledger_change_free(&d.changes[0], runtime.heap_allocator())
		ordered_remove(&d.changes, 0)
		body = ledger_serialize(d, context.temp_allocator)
	}
	if len(body) > macfile_max {
		return false, "ledger exceeds macfile size cap"
	}
	return macfile_write(path, LEDGER_KIND, body, ledger_store.key[:])
}

@(private = "file")
ledger_append_change :: proc(d: ^Ledger_Data, c: Ledger_Change) {
	append(&d.changes, ledger_change_clone(c, runtime.heap_allocator()))
	if len(d.changes) > LEDGER_MAX_CHANGES {
		excess := len(d.changes) - LEDGER_MAX_CHANGES
		for i in 0 ..< excess do ledger_change_free(&d.changes[i], runtime.heap_allocator())
		remove_range(&d.changes, 0, excess)
	}
}

@(private = "file")
ledger_sanitize_text :: proc(s: string, max_bytes: int, allocator := context.temp_allocator) -> string {
	if s == "" do return ""
	red := memory_redact(s, context.temp_allocator)
	cut := cut_utf8(red, max_bytes)
	return allocator == context.temp_allocator ? cut : strings.clone(cut, allocator)
}

// ---- core internal API (used by ledger_record command & Wave 3 writers) ----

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
	if id == "" || len(id) > LEDGER_ID_MAX do return {}, false, "invalid ledger id"
	canon, pok, pwhy := ledger_path_canonical(path)
	if !pok do return {}, false, pwhy

	// Single-FD atomic read + hash (no reopen TOCTOU)
	snap, sok, swhy := ledger_read_path_snapshot(canon, check_credentials = true, allocator = context.temp_allocator)
	if !sok do return {}, false, swhy

	actor := who != "" ? cut_utf8(one_line(memory_redact(who, context.temp_allocator), context.temp_allocator), LEDGER_WHO_MAX) : "user"
	why_clean := ledger_sanitize_text(why, LEDGER_WHY_MAX, context.temp_allocator)
	entry_diff := ledger_sanitize_text(diff_summary, LEDGER_ENTRY_DIFF_MAX, context.temp_allocator)
	change_diff := ledger_sanitize_text(diff_summary, LEDGER_CHANGE_DIFF_MAX, context.temp_allocator)
	now := time.now()._nsec / 1_000_000_000

	sync.lock(&ledger_store.mu)
	defer sync.unlock(&ledger_store.mu)
	ledger_ensure_loaded_locked()

	if ledger_store.rejected {
		return {}, false, fmt.tprintf("ledger rejected (%s); refusing to overwrite unverified ledger", ledger_store.reject_reason)
	}

	existing_idx := -1
	for e, i in ledger_store.data.entries {
		if e.id == id {
			existing_idx = i
			break
		}
	}
	if existing_idx < 0 && len(ledger_store.data.entries) >= LEDGER_MAX_ENTRIES {
		return {}, false, "ledger entry limit reached"
	}

	cid := ledger_store.data.next_change_id + 1
	snap_path, bok, bwhy := ledger_save_backup_from_snapshot(&snap, cid, context.temp_allocator)
	if !bok {
		return {}, false, fmt.tprintf("cannot save backup snapshot: %s", bwhy)
	}

	// Build candidate state and commit to ledger_store.data ONLY if ledger_save_data_locked succeeds.
	candidate := ledger_data_clone(&ledger_store.data, runtime.heap_allocator())
	candidate.next_change_id = cid

	prev_hash := ""
	prev_snap := ""
	if existing_idx >= 0 {
		prev_hash = strings.clone(candidate.entries[existing_idx].hash, context.temp_allocator)
		prev_snap = strings.clone(candidate.entries[existing_idx].snapshot_path, context.temp_allocator)
	}

	new_entry := Ledger_Entry {
		id                 = strings.clone(id, runtime.heap_allocator()),
		kind               = kind,
		path               = strings.clone(canon, runtime.heap_allocator()),
		hash               = strings.clone(snap.digest, runtime.heap_allocator()),
		status             = status,
		who                = strings.clone(actor, runtime.heap_allocator()),
		why                = strings.clone(why_clean, runtime.heap_allocator()),
		diff_summary       = strings.clone(entry_diff, runtime.heap_allocator()),
		prev_hash          = strings.clone(prev_hash, runtime.heap_allocator()),
		prev_snapshot_path = strings.clone(prev_snap, runtime.heap_allocator()),
		snapshot_path      = strings.clone(snap_path, runtime.heap_allocator()),
		last_oob_hash      = strings.clone("", runtime.heap_allocator()),
		ts                 = now,
		change_id          = cid,
	}

	if existing_idx >= 0 {
		ledger_entry_free(&candidate.entries[existing_idx], runtime.heap_allocator())
		candidate.entries[existing_idx] = new_entry
	} else {
		append(&candidate.entries, new_entry)
	}

	ledger_append_change(&candidate, Ledger_Change {
		change_id    = cid,
		entry_id     = id,
		kind         = kind,
		action       = action,
		who          = actor,
		why          = why_clean,
		diff_summary = change_diff,
		ts           = now,
		undoable     = prev_snap != "",
	})

	if save_ok, save_why := ledger_save_data_locked(&candidate); !save_ok {
		ledger_data_free(&candidate, runtime.heap_allocator())
		return {}, false, fmt.tprintf("cannot save ledger: %s", save_why)
	}

	result_entry := ledger_entry_clone(new_entry, allocator)
	ledger_data_free(&ledger_store.data, runtime.heap_allocator())
	ledger_store.data = candidate
	return result_entry, true, ""
}

// ---- command handlers ----

apply_ledger_list :: proc(c: Ledger_List, caller: Caller) -> (Result, bool) {
	filter_kind: Maybe(Ledger_Kind)
	if c.kind != "" {
		k, ok := ledger_kind_parse(c.kind)
		if !ok do return fail("unknown ledger kind (expected mod, skill, memory, or prompt)"), false
		filter_kind = k
	}
	limit := c.limit > 0 ? min(c.limit, LEDGER_MAX_CHANGES) : 50
	is_local := caller.kind == .Internal || (caller.kind == .UI && !caller_from_hub(caller) && !caller_from_web(caller))

	sync.lock(&ledger_store.mu)
	defer sync.unlock(&ledger_store.mu)
	ledger_ensure_loaded_locked()

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"rejected":`)
	strings.write_string(&b, ledger_store.rejected ? "true" : "false")
	if ledger_store.rejected {
		strings.write_string(&b, `,"reject_reason":`)
		json_quote(&b, ledger_store.reject_reason)
	}
	strings.write_string(&b, `,"entries":[`)
	n_entries := 0
	for e in ledger_store.data.entries {
		if fk, has := filter_kind.?; has && e.kind != fk do continue
		if n_entries > 0 do strings.write_byte(&b, ',')
		n_entries += 1
		write_ledger_entry(&b, e, include_internal = false, include_prev_snapshot = is_local)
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
	return {ok = true, data = strings.to_string(b)}, false
}

apply_ledger_check :: proc(c: Ledger_Check) -> (Result, bool) {
	filter_kind: Maybe(Ledger_Kind)
	if c.kind != "" {
		k, ok := ledger_kind_parse(c.kind)
		if !ok do return fail("unknown ledger kind (expected mod, skill, memory, or prompt)"), false
		filter_kind = k
	}

	sync.lock(&ledger_store.mu)
	defer sync.unlock(&ledger_store.mu)
	ledger_ensure_loaded_locked()

	if ledger_store.rejected {
		return fail(fmt.tprintf("ledger rejected (%s)", ledger_store.reject_reason)), false
	}

	checked := 0
	clean := 0
	oob := make([dynamic]Ledger_Oob_Item, context.temp_allocator)
	dirty := false
	now := time.now()._nsec / 1_000_000_000

	candidate := ledger_data_clone(&ledger_store.data, runtime.heap_allocator())

	for &e in candidate.entries {
		if c.id != "" && e.id != c.id do continue
		if fk, has := filter_kind.?; has && e.kind != fk do continue
		checked += 1

		actual, _, hok, hwhy := ledger_hash_path(e.path, context.temp_allocator)
		if hok && actual == e.hash {
			clean += 1
			// Reconcile previously out-of-band entry if exact original content was restored
			if e.status == .Out_Of_Band {
				e.status = .Active
				delete(e.last_oob_hash, runtime.heap_allocator())
				e.last_oob_hash = strings.clone("", runtime.heap_allocator())
				dirty = true
			}
			continue
		}

		missing := !hok && hwhy == "missing"
		append(&oob, Ledger_Oob_Item {
			id            = e.id,
			kind          = e.kind,
			expected_hash = e.hash,
			actual_hash   = hok ? actual : "",
			missing       = missing,
		})

		obs := missing ? "missing" : (hok ? actual : fmt.tprintf("error:%s", hwhy))
		// Deduplicate repeated ledger_check calls observing the exact same OOB state
		if e.status == .Out_Of_Band && e.last_oob_hash == obs {
			continue
		}

		// Flag as out_of_band without overwriting e.hash (never silently trust external edits)
		e.status = .Out_Of_Band
		delete(e.last_oob_hash, runtime.heap_allocator())
		e.last_oob_hash = strings.clone(obs, runtime.heap_allocator())
		candidate.next_change_id += 1
		cid := candidate.next_change_id
		e.change_id = cid
		e.ts = now
		why_msg := missing ? "tracked file missing on disk" : (!hok ? fmt.tprintf("unreadable or unsafe on disk: %s", hwhy) : "file modified out of band")
		ledger_append_change(&candidate, Ledger_Change {
			change_id    = cid,
			entry_id     = e.id,
			kind         = e.kind,
			action       = .Out_Of_Band,
			who          = "out-of-band",
			why          = why_msg,
			diff_summary = "",
			ts           = now,
			undoable     = e.snapshot_path != "",
		})
		dirty = true
	}

	if dirty {
		if sok, swhy := ledger_save_data_locked(&candidate); !sok {
			ledger_data_free(&candidate, runtime.heap_allocator())
			return fail(fmt.tprintf("cannot save ledger: %s", swhy)), false
		}
		ledger_data_free(&ledger_store.data, runtime.heap_allocator())
		ledger_store.data = candidate
	} else {
		ledger_data_free(&candidate, runtime.heap_allocator())
	}

	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"ok":%v,"checked":%d,"clean":%d,"out_of_band":[`, len(oob) == 0, checked, clean)
	for item, i in oob {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"id":`); json_quote(&b, item.id)
		strings.write_string(&b, `,"kind":`); json_quote(&b, LEDGER_KIND_NAMES[item.kind])
		strings.write_string(&b, `,"expected_hash":`); json_quote(&b, item.expected_hash)
		strings.write_string(&b, `,"actual_hash":`); json_quote(&b, item.actual_hash)
		fmt.sbprintf(&b, `,"missing":%v}}`, item.missing)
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
