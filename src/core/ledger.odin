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
// - Whole-tree and single-file hashing uses O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC + fstat S_ISREG
//   (or S_ISDIR for directories) with depth, entry, and file-size caps; any symlink or special
//   file inside a hashed tree is refused.
// - Refuses credential/secret paths and inodes; redacts secrets/emails in why and diff_summary.
// - Archive-never-delete backup snapshots in <data_dir>/ledger-backups/ (0700 dir, 0600 files,
//   O_EXCL | O_NOFOLLOW | O_CLOEXEC) so one-click Undo can restore prior versions cleanly.
// - Out-of-band edit detection (ledger_check) re-hashes tracked paths on disk and flags
//   mismatches or missing files without silently trusting external edits.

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

LEDGER_MAX_ENTRIES :: 2048
LEDGER_MAX_CHANGES :: 500
LEDGER_ID_MAX :: 256
LEDGER_WHO_MAX :: 128
LEDGER_WHY_MAX :: 512
LEDGER_DIFF_MAX :: 4096
LEDGER_FILE_MAX :: 16 * 1024 * 1024 // 16 MiB per hashed file
LEDGER_TREE_MAX_DEPTH :: 16
LEDGER_TREE_MAX_FILES :: 2048
LEDGER_BACKUP_MAX :: 4 * 1024 * 1024 // 4 MiB per backup snapshot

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
	diff_summary:       string,
	prev_hash:          string,
	prev_snapshot_path: string,
	snapshot_path:      string, // current version's backup under <data_dir>/ledger-backups/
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
	diff_summary: string,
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
ledger_entry_free :: proc(e: ^Ledger_Entry) {
	delete(e.id)
	delete(e.path)
	delete(e.hash)
	delete(e.who)
	delete(e.why)
	delete(e.diff_summary)
	delete(e.prev_hash)
	delete(e.prev_snapshot_path)
	delete(e.snapshot_path)
}

@(private = "file")
ledger_change_free :: proc(c: ^Ledger_Change) {
	delete(c.entry_id)
	delete(c.who)
	delete(c.why)
	delete(c.diff_summary)
}

@(private = "file")
ledger_data_free :: proc(d: ^Ledger_Data) {
	for &e in d.entries do ledger_entry_free(&e)
	delete(d.entries)
	for &c in d.changes do ledger_change_free(&c)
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

// Resets in-memory ledger state and key (primarily for unit tests).
ledger_reset :: proc(dir_override := "") {
	sync.lock(&ledger_store.mu)
	defer sync.unlock(&ledger_store.mu)
	ledger_data_free(&ledger_store.data)
	for &b in ledger_store.key do b = 0
	ledger_store.has_key = false
	ledger_store.ephemeral_key = false
	ledger_store.loaded = false
	delete(ledger_store.dir_override)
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

// ---- safe hashing (single file & deterministic whole-tree) ----

@(private = "file")
ledger_hash_reg_fd :: proc(fd: posix.FD, st: posix.stat_t, ctx: ^hash.Context) -> (ok: bool, why: string) {
	if !posix.S_ISREG(st.st_mode) do return false, "not a regular file"
	if st.st_size < 0 || i64(st.st_size) > LEDGER_FILE_MAX do return false, "file too large"
	buf: [32 * 1024]u8
	total: i64 = 0
	for {
		n := posix.read(fd, raw_data(buf[:]), len(buf))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return false, "cannot read file"
		}
		if n == 0 do break
		total += i64(n)
		if total > LEDGER_FILE_MAX do return false, "file grew past limit"
		hash.update(ctx, buf[:n])
	}
	return true, ""
}

@(private = "file")
Ledger_Tree_File :: struct {
	rel:  string,
	full: string,
}

@(private = "file")
ledger_collect_tree :: proc(dir, rel_prefix: string, depth: int, out: ^[dynamic]Ledger_Tree_File) -> (ok: bool, why: string) {
	if depth > LEDGER_TREE_MAX_DEPTH do return false, "directory nested too deeply"
	entries, err := os.read_all_directory_by_path(dir, context.temp_allocator)
	if err != nil do return false, "cannot read directory"
	for e in entries {
		if e.name == "." || e.name == ".." || e.name == ".git" do continue
		child_full := fmt.tprintf("%s/%s", strings.trim_right(dir, "/"), e.name)
		child_rel := rel_prefix == "" ? strings.clone(e.name, context.temp_allocator) : fmt.tprintf("%s/%s", rel_prefix, e.name)
		cchild := strings.clone_to_cstring(child_full, context.temp_allocator)
		st: posix.stat_t
		if posix.lstat(cchild, &st) != .OK do return false, "cannot stat entry"
		if posix.S_ISLNK(st.st_mode) do return false, "symlink refused"
		if posix.S_ISDIR(st.st_mode) {
			// Verify opening directory without following symlinks
			dfd := posix.open(cchild, {.NOFOLLOW, .NONBLOCK, .CLOEXEC})
			if dfd < 0 {
				if posix.errno() == .ELOOP do return false, "symlink refused"
				return false, "cannot open directory"
			}
			dst: posix.stat_t
			dok := posix.fstat(dfd, &dst) == .OK && posix.S_ISDIR(dst.st_mode)
			posix.close(dfd)
			if !dok do return false, "not a directory"
			if cok, cwhy := ledger_collect_tree(child_full, child_rel, depth + 1, out); !cok do return false, cwhy
		} else if posix.S_ISREG(st.st_mode) {
			if len(out) >= LEDGER_TREE_MAX_FILES do return false, "too many files in directory"
			if st.st_size < 0 || i64(st.st_size) > LEDGER_FILE_MAX do return false, "file too large"
			append(out, Ledger_Tree_File{rel = child_rel, full = child_full})
		} else {
			return false, "non-regular file refused"
		}
	}
	return true, ""
}

// Computes the 64-hex SHA-256 of a regular file or deterministic sorted whole-tree SHA-256 of
// a directory. Refuses symlinks, FIFOs, devices, sockets, and oversized/deep trees via
// O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC + fstat S_ISREG / S_ISDIR.
ledger_hash_path :: proc(path: string, allocator := context.temp_allocator) -> (digest: string, is_dir: bool, ok: bool, why: string) {
	if path == "" || strings.index_byte(path, 0) >= 0 do return "", false, false, "invalid path"
	cpath := strings.clone_to_cstring(path, context.temp_allocator)
	fd := posix.open(cpath, {.NOFOLLOW, .NONBLOCK, .CLOEXEC})
	if fd < 0 {
		e := posix.errno()
		if e == .ENOENT do return "", false, false, "missing"
		if e == .ELOOP do return "", false, false, "symlink refused"
		return "", false, false, fmt.tprintf("cannot open: %s", posix.strerror(e))
	}
	st: posix.stat_t
	if posix.fstat(fd, &st) != .OK {
		posix.close(fd)
		return "", false, false, "cannot stat"
	}

	ctx: hash.Context
	hash.init(&ctx, .SHA256)

	if posix.S_ISREG(st.st_mode) {
		defer posix.close(fd)
		if rok, rwhy := ledger_hash_reg_fd(fd, st, &ctx); !rok do return "", false, false, rwhy
		sum: [32]u8
		hash.final(&ctx, sum[:])
		return strings.clone(string(hex.encode(sum[:], context.temp_allocator)), allocator), false, true, ""
	}

	if posix.S_ISDIR(st.st_mode) {
		posix.close(fd)
		files := make([dynamic]Ledger_Tree_File, context.temp_allocator)
		if cok, cwhy := ledger_collect_tree(path, "", 0, &files); !cok do return "", true, false, cwhy
		slice.sort_by(files[:], proc(a, b: Ledger_Tree_File) -> bool {
			return a.rel < b.rel
		})
		for item in files {
			cf := strings.clone_to_cstring(item.full, context.temp_allocator)
			ffd := posix.open(cf, {.NOFOLLOW, .NONBLOCK, .CLOEXEC})
			if ffd < 0 {
				if posix.errno() == .ELOOP do return "", true, false, "symlink refused"
				return "", true, false, "cannot open file"
			}
			fst: posix.stat_t
			if posix.fstat(ffd, &fst) != .OK || !posix.S_ISREG(fst.st_mode) {
				posix.close(ffd)
				return "", true, false, "non-regular file refused"
			}
			hash.update(&ctx, transmute([]u8)item.rel)
			hash.update(&ctx, []u8{0})
			rok, rwhy := ledger_hash_reg_fd(ffd, fst, &ctx)
			posix.close(ffd)
			if !rok do return "", true, false, rwhy
			hash.update(&ctx, []u8{0})
		}
		sum: [32]u8
		hash.final(&ctx, sum[:])
		return strings.clone(string(hex.encode(sum[:], context.temp_allocator)), allocator), true, true, ""
	}

	posix.close(fd)
	return "", false, false, "not a regular file or directory"
}

// ---- path validation & secret protection ----

@(private = "file")
ledger_path_safe :: proc(path: string) -> (canonical: string, ok: bool, why: string) {
	if path == "" || !strings.has_prefix(path, "/") || strings.index_byte(path, 0) >= 0 {
		return "", false, "path must be an absolute path"
	}
	cleaned, _ := filepath.clean(path, context.temp_allocator)
	if settings_credential(cleaned) || show_secret(cleaned) {
		return "", false, "credential or secret path refused"
	}
	// Refuse symlink target itself before resolving
	cpath := strings.clone_to_cstring(cleaned, context.temp_allocator)
	st: posix.stat_t
	if posix.lstat(cpath, &st) != .OK {
		if posix.errno() == .ENOENT do return "", false, "path does not exist"
		return "", false, "cannot stat path"
	}
	if posix.S_ISLNK(st.st_mode) do return "", false, "symlink refused"
	if !posix.S_ISREG(st.st_mode) && !posix.S_ISDIR(st.st_mode) do return "", false, "not a regular file or directory"

	// Canonicalize and re-check against secret paths and credential inodes
	canon := real_path(cleaned)
	if canon == "" do canon = cleaned
	if settings_credential(canon) || show_secret(canon) {
		return "", false, "credential or secret path refused"
	}
	if posix.S_ISREG(st.st_mode) {
		fd := posix.open(cpath, {.NOFOLLOW, .NONBLOCK, .CLOEXEC})
		if fd < 0 do return "", false, "cannot open path"
		fst: posix.stat_t
		is_cred := false
		if posix.fstat(fd, &fst) == .OK {
			is_cred = credential_fd(fd, u64(fst.st_dev), u64(fst.st_ino))
		}
		posix.close(fd)
		if is_cred do return "", false, "credential file refused"
	}
	return canon, true, ""
}

// ---- backup snapshots (archive-never-delete) ----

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

// Saves an immutable 0600 backup snapshot under <data_dir>/ledger-backups/. Never deletes older
// snapshots. Returns "" if the file exceeds LEDGER_BACKUP_MAX or cannot be snapshotted.
@(private = "file")
ledger_save_backup :: proc(path: string, is_dir: bool, digest: string, change_id: u64, allocator := context.temp_allocator) -> string {
	bdir, bok, _ := ledger_backups_dir_ready()
	if !bok do return ""
	prefix := len(digest) >= 12 ? digest[:12] : digest
	rnd: [4]u8
	crypto.rand_bytes(rnd[:])
	nonce := string(hex.encode(rnd[:], context.temp_allocator))

	if !is_dir {
		cpath := strings.clone_to_cstring(path, context.temp_allocator)
		fd := posix.open(cpath, {.NOFOLLOW, .NONBLOCK, .CLOEXEC})
		if fd < 0 do return ""
		defer posix.close(fd)
		st: posix.stat_t
		if posix.fstat(fd, &st) != .OK || !posix.S_ISREG(st.st_mode) || st.st_size < 0 || i64(st.st_size) > LEDGER_BACKUP_MAX {
			return ""
		}
		buf := make([]u8, int(st.st_size), context.temp_allocator)
		got := 0
		for got < len(buf) {
			n := posix.read(fd, &buf[got], uint(len(buf)) - uint(got))
			if n < 0 {
				if posix.errno() == .EINTR do continue
				return ""
			}
			if n == 0 do break
			got += int(n)
		}
		dst := fmt.tprintf("%s/%d-%s-%s.bak", bdir, change_id, prefix, nonce)
		if !ledger_write_backup_bytes(dst, buf[:got]) do return ""
		return strings.clone(dst, allocator)
	}

	// Directory entry: save a bounded JSON manifest of relative paths and tree hash.
	files := make([dynamic]Ledger_Tree_File, context.temp_allocator)
	if cok, _ := ledger_collect_tree(path, "", 0, &files); !cok do return ""
	slice.sort_by(files[:], proc(a, b: Ledger_Tree_File) -> bool {return a.rel < b.rel})
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"tree_hash":`)
	json_quote(&b, digest)
	strings.write_string(&b, `,"files":[`)
	for item, i in files {
		if i > 0 do strings.write_byte(&b, ',')
		json_quote(&b, item.rel)
	}
	strings.write_string(&b, "]}\n")
	raw := transmute([]u8)strings.to_string(b)
	if len(raw) > LEDGER_BACKUP_MAX do return ""
	dst := fmt.tprintf("%s/%d-%s-%s.manifest.json", bdir, change_id, prefix, nonce)
	if !ledger_write_backup_bytes(dst, raw) do return ""
	return strings.clone(dst, allocator)
}

// ---- serialization & parsing ----

@(private = "file")
write_ledger_entry :: proc(b: ^strings.Builder, e: Ledger_Entry, include_internal_snapshot: bool) {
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
	strings.write_string(b, `,"prev_snapshot_path":`); json_quote(b, e.prev_snapshot_path)
	if include_internal_snapshot && e.snapshot_path != "" {
		strings.write_string(b, `,"snapshot_path":`); json_quote(b, e.snapshot_path)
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
		write_ledger_entry(&b, e, include_internal_snapshot = true)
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
		ledger_data_free(&tmp)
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
ledger_load_locked :: proc() -> (ok: bool, why: string) {
	ledger_ensure_key_locked()
	path := ledger_file_path(context.temp_allocator)
	if path == "" {
		ledger_store.loaded = true
		return false, "no data dir"
	}
	body, rok, rwhy := macfile_read(path, LEDGER_KIND, ledger_store.key[:], context.temp_allocator)
	if !rok {
		ledger_data_free(&ledger_store.data)
		ledger_store.loaded = true
		if rwhy != "missing" do log_ln("Deckhand: ledger.json rejected:", rwhy)
		return false, rwhy
	}
	parsed, pok, pwhy := ledger_parse(body, runtime.heap_allocator())
	if !pok {
		ledger_data_free(&ledger_store.data)
		ledger_store.loaded = true
		log_ln("Deckhand: ledger.json rejected:", pwhy)
		return false, pwhy
	}
	ledger_data_free(&ledger_store.data)
	ledger_store.data = parsed
	ledger_store.loaded = true
	return true, ""
}

@(private = "file")
ledger_ensure_loaded_locked :: proc() {
	if !ledger_store.loaded do _, _ = ledger_load_locked()
}

@(private = "file")
ledger_save_locked :: proc() -> (ok: bool, why: string) {
	ledger_ensure_key_locked()
	path := ledger_file_path(context.temp_allocator)
	if path == "" do return false, "no data dir"
	dir := filepath.dir(path)
	if dir != "" && !os.is_dir(dir) {
		if err := os.make_directory_all(dir, {.Read_User, .Write_User, .Execute_User}); err != nil {
			return false, "cannot create data dir"
		}
	}
	body := ledger_serialize(&ledger_store.data, context.temp_allocator)
	return macfile_write(path, LEDGER_KIND, body, ledger_store.key[:])
}

@(private = "file")
ledger_append_change_locked :: proc(c: Ledger_Change) {
	append(&ledger_store.data.changes, ledger_change_clone(c, runtime.heap_allocator()))
	if len(ledger_store.data.changes) > LEDGER_MAX_CHANGES {
		excess := len(ledger_store.data.changes) - LEDGER_MAX_CHANGES
		for i in 0 ..< excess do ledger_change_free(&ledger_store.data.changes[i])
		remove_range(&ledger_store.data.changes, 0, excess)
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
	canon, pok, pwhy := ledger_path_safe(path)
	if !pok do return {}, false, pwhy

	digest, is_dir, hok, hwhy := ledger_hash_path(canon, context.temp_allocator)
	if !hok do return {}, false, hwhy

	actor := who != "" ? cut_utf8(one_line(memory_redact(who, context.temp_allocator), context.temp_allocator), LEDGER_WHO_MAX) : "user"
	why_clean := ledger_sanitize_text(why, LEDGER_WHY_MAX, context.temp_allocator)
	diff_clean := ledger_sanitize_text(diff_summary, LEDGER_DIFF_MAX, context.temp_allocator)
	now := time.now()._nsec / 1_000_000_000

	sync.lock(&ledger_store.mu)
	defer sync.unlock(&ledger_store.mu)
	ledger_ensure_loaded_locked()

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

	ledger_store.data.next_change_id += 1
	cid := ledger_store.data.next_change_id

	prev_hash := ""
	prev_snap := ""
	if existing_idx >= 0 {
		prev_hash = strings.clone(ledger_store.data.entries[existing_idx].hash, context.temp_allocator)
		prev_snap = strings.clone(ledger_store.data.entries[existing_idx].snapshot_path, context.temp_allocator)
	}
	snap_path := ledger_save_backup(canon, is_dir, digest, cid, context.temp_allocator)

	new_entry := Ledger_Entry {
		id                 = strings.clone(id, runtime.heap_allocator()),
		kind               = kind,
		path               = strings.clone(canon, runtime.heap_allocator()),
		hash               = strings.clone(digest, runtime.heap_allocator()),
		status             = status,
		who                = strings.clone(actor, runtime.heap_allocator()),
		why                = strings.clone(why_clean, runtime.heap_allocator()),
		diff_summary       = strings.clone(diff_clean, runtime.heap_allocator()),
		prev_hash          = strings.clone(prev_hash, runtime.heap_allocator()),
		prev_snapshot_path = strings.clone(prev_snap, runtime.heap_allocator()),
		snapshot_path      = strings.clone(snap_path, runtime.heap_allocator()),
		ts                 = now,
		change_id          = cid,
	}

	if existing_idx >= 0 {
		ledger_entry_free(&ledger_store.data.entries[existing_idx])
		ledger_store.data.entries[existing_idx] = new_entry
	} else {
		append(&ledger_store.data.entries, new_entry)
	}

	ledger_append_change_locked(Ledger_Change {
		change_id    = cid,
		entry_id     = id,
		kind         = kind,
		action       = action,
		who          = actor,
		why          = why_clean,
		diff_summary = diff_clean,
		ts           = now,
		undoable     = prev_snap != "",
	})

	if sok, swhy := ledger_save_locked(); !sok {
		return {}, false, fmt.tprintf("cannot save ledger: %s", swhy)
	}

	return ledger_entry_clone(new_entry, allocator), true, ""
}

// ---- command handlers ----

apply_ledger_list :: proc(c: Ledger_List) -> (Result, bool) {
	filter_kind: Maybe(Ledger_Kind)
	if c.kind != "" {
		k, ok := ledger_kind_parse(c.kind)
		if !ok do return fail("unknown ledger kind (expected mod, skill, memory, or prompt)"), false
		filter_kind = k
	}
	limit := c.limit > 0 ? min(c.limit, LEDGER_MAX_CHANGES) : 50

	sync.lock(&ledger_store.mu)
	defer sync.unlock(&ledger_store.mu)
	ledger_ensure_loaded_locked()

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"entries":[`)
	n_entries := 0
	for e in ledger_store.data.entries {
		if fk, has := filter_kind.?; has && e.kind != fk do continue
		if n_entries > 0 do strings.write_byte(&b, ',')
		n_entries += 1
		write_ledger_entry(&b, e, include_internal_snapshot = false)
	}
	strings.write_string(&b, `],"changes":[`)
	// Newest changes first, up to limit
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

	checked := 0
	clean := 0
	oob := make([dynamic]Ledger_Oob_Item, context.temp_allocator)
	dirty := false
	now := time.now()._nsec / 1_000_000_000

	for &e in ledger_store.data.entries {
		if c.id != "" && e.id != c.id do continue
		if fk, has := filter_kind.?; has && e.kind != fk do continue
		checked += 1

		actual, _, hok, hwhy := ledger_hash_path(e.path, context.temp_allocator)
		if hok && actual == e.hash {
			clean += 1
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

		// Flag as out_of_band without overwriting e.hash (never silently trust external edits)
		e.status = .Out_Of_Band
		ledger_store.data.next_change_id += 1
		cid := ledger_store.data.next_change_id
		e.change_id = cid
		e.ts = now
		why_msg := missing ? "tracked file missing on disk" : (!hok ? fmt.tprintf("unreadable or unsafe on disk: %s", hwhy) : "file modified out of band")
		ledger_append_change_locked(Ledger_Change {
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
		if sok, swhy := ledger_save_locked(); !sok {
			log_ln("Deckhand: ledger_check could not save ledger.json:", swhy)
		}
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
	write_ledger_entry(&b, entry, include_internal_snapshot = false)
	fmt.sbprintf(&b, `,"change_id":%d}}`, entry.change_id)
	return {ok = true, data = strings.to_string(b)}, false
}
