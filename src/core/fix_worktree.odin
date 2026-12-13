package core

// Safe opt-in local isolated worktree preparation for Atlas Fix Sessions (#506 / #23).
//
// Invariants:
//   - Default Open Fix Session (isolate = false) never calls into this module's mutating path.
//   - Offline only: allowlisted Git environment, zero fetch, protocol.allow=never,
//     core.hooksPath=/dev/null, core.fsmonitor=false, submodule.recurse=false, empty template dir.
//   - Fail-closed prechecks before preview approval AND again on the worker before any mutation:
//     real non-symlink parent/destination, no path/case/NFC collision, no branch/ref/D-F/case or
//     symbolic/unborn peer HEAD collision, no filter.* config, no core.attributesfile, no
//     .gitattributes / .git/info/attributes filter=, and no submodules.
//   - Durable 0600 atomic intent record (<data>/fix-worktrees.json, file + dir fsync) written
//     BEFORE any filesystem or Git mutation. Interrupted/failed records transition to "failed"
//     without EVER auto-deleting partial files or calling `git worktree repair` or hand-editing .git.
//   - Exclusive 0700 leaf mkdir at final sibling destination witnessed by (dev, ino), detached
//     locked no-checkout worktree add, backlink/HEAD/lock/common-dir verification, atomic
//     `git update-ref --stdin --no-deref` branch create + symref attach, filter-free non-forced
//     `read-tree` + `checkout-index -a -u`, clean/HEAD/(dev, ino) verification right before pi launch.

import "base:runtime"
import "core:c"
import "core:crypto"
import "core:crypto/sha2"
import "core:encoding/hex"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:thread"
import "core:time"

FIX_WORKTREES_VERSION :: 1
FIX_WORKTREES_FILE :: "fix-worktrees.json"
FIX_WORKTREES_MAX_BYTES :: 1024 * 1024
FIX_WORKTREES_MAX_RECORDS :: 256
FIX_WORKTREE_GIT_TIMEOUT :: 30 * time.Second
FIX_WORKTREE_PREVIEW_TIMEOUT :: 10 * time.Second

when ODIN_OS == .Darwin {
	@(private = "file")
	FIX_WT_F_FULLFSYNC :: 51
}

Fix_Worktree_Record :: struct {
	case_id:         string `json:"case_id"`,
	repo_common_dir: string `json:"repo_common_dir"`,
	base_sha:        string `json:"base_sha"`,
	branch:          string `json:"branch"`,
	destination:     string `json:"destination"`,
	state:           string `json:"state"`, // "preparing" | "ready" | "failed"
	error:           string `json:"error"`,
	created_at:      i64    `json:"created_at"`,
	updated_at:      i64    `json:"updated_at"`,
}

Fix_Worktree_Store :: struct {
	version: int                   `json:"version"`,
	records: []Fix_Worktree_Record `json:"records"`,
}

Fix_Worktree_Plan :: struct {
	ready:           bool,
	reason:          string,
	repo_common_dir: string,
	repo_dev:        u64,
	repo_ino:        u64,
	main_dir:        string,
	parent_dir:      string,
	wt_parent_dir:   string,
	wt_parent_name:  string,
	base_branch:     string,
	base_sha:        string,
	slug:            string,
	branch:          string,
	destination:     string,
	prior_state:     string,
	prior_error:     string,
}

// ---- durable 0600 atomic intent store ----

@(private = "file")
fix_wt_store_mu: sync.Mutex

fix_worktrees_data_dir :: proc(allocator := context.temp_allocator) -> string {
	if home_root != "" do return strings.trim_right(home_root, "/")
	return strings.trim_right(data_dir(allocator), "/")
}

fix_worktrees_path :: proc(allocator := context.temp_allocator) -> string {
	d := fix_worktrees_data_dir(context.temp_allocator)
	if d == "" do return ""
	return fmt.aprintf("%s/%s", d, FIX_WORKTREES_FILE, allocator = allocator)
}

@(private = "file")
fix_wt_sha_ok :: proc(s: string) -> bool {
	if len(s) != 40 && len(s) != 64 do return false
	for b in transmute([]u8)s {
		if !((b >= '0' && b <= '9') || (b >= 'a' && b <= 'f')) do return false
	}
	return true
}

// Pure read-only structural invariant over Fix_Worktree_Store (Rule 1).
fix_worktree_store_check :: proc(s: Fix_Worktree_Store) -> bool {
	if s.version != FIX_WORKTREES_VERSION do return false
	if len(s.records) > FIX_WORKTREES_MAX_RECORDS do return false
	seen_dest := make(map[string]bool, len(s.records), context.temp_allocator)
	seen_prep_case := make(map[string]bool, 4, context.temp_allocator)
	for r in s.records {
		if r.case_id == "" do return false
		if r.repo_common_dir == "" || !filepath.is_abs(r.repo_common_dir) do return false
		if !fix_wt_sha_ok(r.base_sha) do return false
		if !strings.has_prefix(r.branch, "fix/fix-") do return false
		if r.destination == "" || !filepath.is_abs(r.destination) do return false
		if seen_dest[r.destination] do return false
		seen_dest[r.destination] = true
		switch r.state {
		case "preparing":
			if r.error != "" do return false
			if seen_prep_case[r.case_id] do return false
			seen_prep_case[r.case_id] = true
		case "ready":
			if r.error != "" do return false
		case "failed":
			if r.error == "" do return false
		case:
			return false
		}
		if r.created_at <= 0 || r.updated_at < r.created_at do return false
	}
	return true
}

@(private = "file")
fix_wt_fsync_fd :: proc(fd: posix.FD) -> bool {
	if fd < 0 do return false
	when ODIN_OS == .Darwin {
		if fcntl(c.int(fd), FIX_WT_F_FULLFSYNC) == 0 do return true
	}
	return posix.fsync(fd) == .OK
}

@(private = "file")
fix_wt_fsync_dir :: proc(dir: string) -> bool {
	if dir == "" do return false
	fd := posix.open(strings.clone_to_cstring(dir, context.temp_allocator), {.DIRECTORY, .CLOEXEC})
	if fd < 0 do return false
	defer posix.close(fd)
	return fix_wt_fsync_fd(fd)
}

// Durable 0600 atomic write: O_EXCL|O_NOFOLLOW temp + write + F_FULLFSYNC/fsync + rename + dir fsync.
@(private = "file")
fix_wt_store_save_locked :: proc(path: string, s: Fix_Worktree_Store) -> string {
	if path == "" do return "data directory is unavailable"
	if !fix_worktree_store_check(s) {
		return "refusing to write inconsistent fix-worktrees.json state"
	}
	text := json_store_encode(s)
	if text == "" do return "could not encode fix-worktrees.json"
	dir := filepath.dir(path)
	if !os.is_dir(dir) {
		if err := os.make_directory_all(dir, {.Read_User, .Write_User, .Execute_User}); err != nil {
			return fmt.tprintf("cannot create data directory: %v", err)
		}
	}
	rnd: [8]u8
	crypto.rand_bytes(rnd[:])
	tmp := fmt.tprintf("%s.tmp-%s", path, string(hex.encode(rnd[:], context.temp_allocator)))
	ctmp := strings.clone_to_cstring(tmp, context.temp_allocator)
	fd := posix.open(ctmp, {.WRONLY, .CREAT, .EXCL, .NOFOLLOW, .CLOEXEC}, {.IRUSR, .IWUSR})
	if fd < 0 do return fmt.tprintf("cannot create intent temp file %s", tmp)
	ok := true
	for rest := transmute([]u8)text; ok && len(rest) > 0; {
		n := posix.write(fd, raw_data(rest), uint(len(rest)))
		if n < 0 && posix.errno() == .EINTR do continue
		if n <= 0 do ok = false
		else do rest = rest[n:]
	}
	ok = ok && fix_wt_fsync_fd(fd)
	posix.close(fd)
	if !ok || posix.rename(ctmp, strings.clone_to_cstring(path, context.temp_allocator)) != 0 {
		posix.unlink(ctmp)
		return fmt.tprintf("cannot write %s", path)
	}
	if !fix_wt_fsync_dir(dir) {
		return fmt.tprintf("cannot fsync directory for %s", path)
	}
	return ""
}

@(private = "file")
fix_wt_store_load_locked :: proc(path: string, allocator := context.temp_allocator) -> (s: Fix_Worktree_Store, err: string) {
	s.version = FIX_WORKTREES_VERSION
	if path == "" do return s, "data directory is unavailable"
	rerr: Json_Read_Error
	status := json_store_load(path, &s, FIX_WORKTREES_MAX_BYTES, nofollow = true, allocator = allocator, read_error = &rerr)
	switch status {
	case .Missing:
		s = {version = FIX_WORKTREES_VERSION}
		return s, ""
	case .Unreadable:
		return {}, "fix-worktrees.json is unreadable or corrupt; inspect it before creating isolated worktrees"
	case .Ok:
		if s.version != FIX_WORKTREES_VERSION || !fix_worktree_store_check(s) {
			return {}, "fix-worktrees.json failed integrity check; inspect it before creating isolated worktrees"
		}
		return s, ""
	}
	return {}, "fix-worktrees.json could not be read"
}

// Loads the intent store for tests and diagnostics (temp allocator by default).
fix_worktree_store_read :: proc(allocator := context.temp_allocator) -> (s: Fix_Worktree_Store, err: string) {
	sync.lock(&fix_wt_store_mu)
	defer sync.unlock(&fix_wt_store_mu)
	return fix_wt_store_load_locked(fix_worktrees_path(context.temp_allocator), allocator)
}

@(private = "package")
fix_wt_store_upsert :: proc(rec: Fix_Worktree_Record) -> string {
	sync.lock(&fix_wt_store_mu)
	defer sync.unlock(&fix_wt_store_mu)
	path := fix_worktrees_path(context.temp_allocator)
	s, lerr := fix_wt_store_load_locked(path, context.temp_allocator)
	if lerr != "" do return lerr
	out := make([dynamic]Fix_Worktree_Record, 0, len(s.records) + 1, context.temp_allocator)
	replaced := false
	for r in s.records {
		if r.state == "preparing" && r.destination == rec.destination {
			return "an isolated worktree at this destination is already preparing"
		}
		if rec.state == "preparing" && r.state == "preparing" && r.case_id == rec.case_id {
			return "an isolated worktree for this Case is already preparing"
		}
		if r.destination == rec.destination {
			next := rec
			if r.created_at > 0 && next.created_at > r.created_at && rec.state != "preparing" {
				next.created_at = r.created_at
			}
			if next.updated_at < next.created_at do next.updated_at = next.created_at
			append(&out, next)
			replaced = true
		} else {
			append(&out, r)
		}
	}
	if !replaced {
		if len(out) >= FIX_WORKTREES_MAX_RECORDS {
			// Evict oldest non-preparing record if full.
			evict := -1
			for r, i in out {
				if r.state != "preparing" {
					if evict < 0 || r.updated_at < out[evict].updated_at do evict = i
				}
			}
			if evict >= 0 do ordered_remove(&out, evict)
			else do return "too many preparing worktree records in fix-worktrees.json"
		}
		append(&out, rec)
	}
	s.version = FIX_WORKTREES_VERSION
	s.records = out[:]
	return fix_wt_store_save_locked(path, s)
}

@(private = "package")
fix_wt_store_transition :: proc(destination, next_state, err_msg: string) -> string {
	if next_state != "ready" && next_state != "failed" {
		return "invalid worktree intent transition target state"
	}
	sync.lock(&fix_wt_store_mu)
	defer sync.unlock(&fix_wt_store_mu)
	path := fix_worktrees_path(context.temp_allocator)
	s, lerr := fix_wt_store_load_locked(path, context.temp_allocator)
	if lerr != "" do return lerr
	now := max(time.time_to_unix(time.now()), i64(1))
	found := false
	for &r in s.records {
		if r.destination != destination do continue
		if r.state != "preparing" {
			return "intent record is not in preparing state"
		}
		r.state = next_state
		r.error = next_state == "failed" ? (err_msg != "" ? err_msg : "isolated worktree preparation failed") : ""
		r.updated_at = max(now, r.created_at)
		found = true
		break
	}
	if !found do return "intent record not found for destination"
	return fix_wt_store_save_locked(path, s)
}

// Crash/restart recovery: any record left "preparing" (not owned by an active worker in this
// process) transitions to "failed" with a clear reason. NEVER deletes any files or runs Git.
fix_worktree_recover_stale :: proc() -> (recovered: int, err: string) {
	sync.lock(&fix_wt_store_mu)
	defer sync.unlock(&fix_wt_store_mu)
	path := fix_worktrees_path(context.temp_allocator)
	if path == "" do return 0, ""
	s, lerr := fix_wt_store_load_locked(path, context.temp_allocator)
	if lerr != "" do return 0, lerr
	now := max(time.time_to_unix(time.now()), i64(1))
	for &r in s.records {
		if r.state != "preparing" do continue
		if fix_wt_dest_active_in_process(r.destination) do continue
		r.state = "failed"
		r.error = "interrupted before completion (partial files left untouched for manual inspection)"
		r.updated_at = max(now, r.created_at)
		recovered += 1
	}
	if recovered == 0 do return 0, ""
	if serr := fix_wt_store_save_locked(path, s); serr != "" do return 0, serr
	return recovered, ""
}

// ---- hardened offline Git & filesystem primitives ----

@(private = "file")
fix_wt_make_empty_dir :: proc() -> (dir: string, ok: bool) {
	tmpdir := os.get_env("TMPDIR", context.temp_allocator)
	if tmpdir == "" do tmpdir = "/tmp"
	rnd: [8]u8
	crypto.rand_bytes(rnd[:])
	dir = fmt.tprintf("%s/dh-fix-wt-empty-%d-%s", strings.trim_right(tmpdir, "/"), posix.getpid(), string(hex.encode(rnd[:], context.temp_allocator)))
	if posix.mkdir(strings.clone_to_cstring(dir, context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR}) != .OK do return "", false
	return dir, true
}

@(private = "file")
fix_wt_remove_empty_dir :: proc(dir: string) {
	if dir != "" do _ = posix.rmdir(strings.clone_to_cstring(dir, context.temp_allocator))
}

@(private = "package")
fix_wt_git_env :: proc(empty_dir: string) -> []string {
	path_env := os.get_env("PATH", context.temp_allocator)
	if path_env == "" do path_env = "/usr/bin:/bin"
	tmpdir := os.get_env("TMPDIR", context.temp_allocator)
	if tmpdir == "" do tmpdir = "/tmp"
	env := make([dynamic]string, 0, 15, context.temp_allocator)
	append(&env, fmt.tprintf("PATH=%s", path_env))
	append(&env, fmt.tprintf("HOME=%s", empty_dir))
	append(&env, fmt.tprintf("TMPDIR=%s", tmpdir))
	append(&env, "LC_ALL=C")
	append(&env, "GIT_CONFIG_NOSYSTEM=1")
	append(&env, "GIT_CONFIG_GLOBAL=/dev/null")
	append(&env, "GIT_ATTR_NOSYSTEM=1")
	append(&env, "GIT_TERMINAL_PROMPT=0")
	append(&env, "GIT_ASKPASS=/usr/bin/false")
	append(&env, "GIT_SSH_COMMAND=/usr/bin/false")
	append(&env, "GIT_LFS_SKIP_SMUDGE=1")
	append(&env, "GIT_NO_LAZY_FETCH=1")
	append(&env, "GIT_ALLOW_PROTOCOL=")
	append(&env, "GIT_OPTIONAL_LOCKS=0")
	append(&env, fmt.tprintf("GIT_TEMPLATE_DIR=%s", empty_dir))
	return env[:]
}

// Runs git offline with allowlisted env, no hooks/fsmonitor/protocols/submodules/attributesFile/templates.
@(private = "file")
fix_wt_git_run_impl :: proc(dir, empty_dir: string, timeout: time.Duration, input: string, merge_stderr: bool, args: []string) -> (out: string, code: int, ok: bool) {
	cmd := make([dynamic]string, 0, 26 + len(args), context.temp_allocator)
	append(&cmd,
		"git",
		"-c", "core.hooksPath=/dev/null",
		"-c", "core.fsmonitor=false",
		"-c", "protocol.allow=never",
		"-c", "submodule.recurse=false",
		"-c", "core.attributesFile=/dev/null",
		"-c", "core.sparseCheckout=false",
		"-c", "worktree.useRelativePaths=false",
		"-c", "gc.auto=0",
		"-c", "maintenance.auto=false",
		"-c", fmt.tprintf("init.templateDir=%s", empty_dir),
		"-C", dir,
	)
	append(&cmd, ..args)
	env := fix_wt_git_env(empty_dir)
	o, ccode, ran := run_bounded_exit("", cmd[:], timeout, input = input, env_vars = env, pgroup = true, merge_stderr = merge_stderr)
	return o, ccode, ran && ccode == 0
}

// Structured git command: never merges stderr into stdout so warnings cannot corrupt parsed entries.
@(private = "file")
fix_wt_git_run :: proc(dir, empty_dir: string, timeout: time.Duration, input: string, args: ..string) -> (out: string, code: int, ok: bool) {
	return fix_wt_git_run_impl(dir, empty_dir, timeout, input, false, args)
}

// Mutating git command whose stdout is not parsed: merges stderr for diagnostic error messages.
@(private = "file")
fix_wt_git_run_merged :: proc(dir, empty_dir: string, timeout: time.Duration, input: string, args: ..string) -> (out: string, code: int, ok: bool) {
	return fix_wt_git_run_impl(dir, empty_dir, timeout, input, true, args)
}

// Thread-safe on-disk git repository locator (never reads or mutates wt_where_cache).
@(private = "file")
fix_wt_where_disk :: proc(dir: string) -> (top, common: string, linked: bool) {
	if dir == "" do return "", "", false
	for p := fs_real(dir); p != ""; p = filepath.dir(p) {
		g := fmt.tprintf("%s/.git", p)
		fi, err := os.lstat(g, context.temp_allocator)
		if err == nil {
			if fi.type == .Directory {
				return p, fs_real(g), false
			}
			if fi.type == .Regular {
				text, exists, ok := fix_wt_read_reg_nofollow(g, 4096)
				if !ok || !exists do return "", "", false
				s := strings.trim_space(text)
				if !strings.has_prefix(s, "gitdir:") do return "", "", false
				gd := strings.trim_space(s[len("gitdir:"):])
				if gd == "" do return "", "", false
				if !filepath.is_abs(gd) do gd, _ = filepath.join({p, gd}, context.temp_allocator)
				cd := gd
				if ctext, cexists, cok := fix_wt_read_reg_nofollow(fmt.tprintf("%s/commondir", gd), 4096); cok && cexists {
					c := strings.trim_space(ctext)
					if c != "" {
						cd = c
						if !filepath.is_abs(c) do cd, _ = filepath.join({gd, c}, context.temp_allocator)
						linked = true
					}
				}
				return p, fs_real(cd), linked
			}
			return "", "", false
		}
		if p == "/" do break
	}
	return "", "", false
}

// Verifies path is a real non-symlink directory and returns its (dev, ino).
@(private = "file")
fix_wt_dir_stat_nofollow :: proc(path: string) -> (dev, ino: u64, ok: bool) {
	if path == "" || !filepath.is_abs(path) do return 0, 0, false
	fd := posix.open(strings.clone_to_cstring(path, context.temp_allocator), {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if fd < 0 do return 0, 0, false
	defer posix.close(fd)
	st: posix.stat_t
	if posix.fstat(fd, &st) != .OK || !posix.S_ISDIR(st.st_mode) do return 0, 0, false
	if fs_real(path) != path do return 0, 0, false
	return u64(st.st_dev), u64(st.st_ino), true
}

// Reads a bounded regular file without following symlinks.
@(private = "file")
fix_wt_read_reg_nofollow :: proc(path: string, max_bytes: int) -> (text: string, exists: bool, ok: bool) {
	fd := posix.open(strings.clone_to_cstring(path, context.temp_allocator), {.NOFOLLOW, .CLOEXEC, .NONBLOCK})
	if fd < 0 {
		if posix.errno() == .ENOENT do return "", false, true
		return "", true, false
	}
	defer posix.close(fd)
	st: posix.stat_t
	if posix.fstat(fd, &st) != .OK || !posix.S_ISREG(st.st_mode) do return "", true, false
	if int(st.st_size) > max_bytes do return "", true, false
	buf := make([]u8, max_bytes + 1, context.temp_allocator)
	got := 0
	for got < len(buf) {
		rem := len(buf) - got
		n := posix.read(fd, &buf[got], uint(rem))
		if n < 0 && posix.errno() == .EINTR do continue
		if n < 0 do return "", true, false
		if n == 0 do break
		got += int(n)
	}
	if got > max_bytes do return "", true, false
	return string(buf[:got]), true, true
}

// ---- naming & hash binding ----

fix_worktree_slug :: proc(case_id: string, allocator := context.temp_allocator) -> string {
	// Prefer the 12-hex suffix of case_<tag>_<12hex> when valid; otherwise SHA-256 prefix.
	hex12 := ""
	if under := strings.last_index_byte(case_id, '_'); under >= 0 && len(case_id) - (under + 1) == 12 {
		cand := case_id[under + 1:]
		all_hex := true
		for b in transmute([]u8)cand {
			if !((b >= '0' && b <= '9') || (b >= 'a' && b <= 'f')) {
				all_hex = false
				break
			}
		}
		if all_hex do hex12 = cand
	}
	if hex12 == "" {
		ctx: sha2.Context_256
		sha2.init_256(&ctx)
		sha2.update(&ctx, transmute([]u8)case_id)
		d: [32]u8
		sha2.final(&ctx, d[:])
		hex12 = string(hex.encode(d[:6], context.temp_allocator))
	}
	return fmt.aprintf("fix-%s", hex12, allocator = allocator)
}

// Domain-separated SHA-256 covering the full isolate tuple:
// (repo_common_dir, base_sha, branch, destination, case.updated_ts, text).
fix_worktree_prompt_hash :: proc(repo_common_dir, base_sha, branch, destination: string, case_updated_ts: i64, text: string, allocator := context.temp_allocator) -> string {
	ctx: sha2.Context_256
	sha2.init_256(&ctx)
	sep := [1]u8{0}
	parts := [?]string{
		"fix-worktree-v1",
		repo_common_dir,
		base_sha,
		branch,
		destination,
		fmt.tprintf("%d", case_updated_ts),
		text,
	}
	for p, i in parts {
		if i > 0 do sha2.update(&ctx, sep[:])
		sha2.update(&ctx, transmute([]u8)p)
	}
	d: [32]u8
	sha2.final(&ctx, d[:])
	return string(hex.encode(d[:], allocator))
}

// ---- fail-closed prechecks ----

// True if a gitattributes file contains any non-comment line defining `filter=`.
fix_wt_attributes_has_filter :: proc(content: string) -> bool {
	for raw_line in strings.split_lines(content, context.temp_allocator) {
		line := strings.trim_space(raw_line)
		if line == "" || strings.has_prefix(line, "#") do continue
		low := strings.to_lower(line, context.temp_allocator)
		if strings.contains(low, " filter=") || strings.contains(low, "\tfilter=") do return true
		fields := strings.fields(low, context.temp_allocator)
		if len(fields) >= 2 {
			for tok in fields[1:] {
				if strings.has_prefix(tok, "filter=") do return true
			}
		}
	}
	return false
}

@(private = "file")
fix_wt_ref_collides :: proc(existing_ref, target_ref: string) -> bool {
	if existing_ref == "" do return false
	low_e := strings.to_lower(existing_ref, context.temp_allocator)
	low_t := strings.to_lower(target_ref, context.temp_allocator)
	if low_e == low_t do return true
	// D/F conflict: existing ref is an ancestor prefix (e.g. refs/heads/fix) or child of target.
	if strings.has_prefix(low_t, strings.concatenate({low_e, "/"}, context.temp_allocator)) do return true
	if strings.has_prefix(low_e, strings.concatenate({low_t, "/"}, context.temp_allocator)) do return true
	return false
}

@(private = "file")
fix_wt_check_dir_collision :: proc(dir_path, name: string) -> (exists: bool, is_dir: bool, err: string) {
	fd := posix.open(strings.clone_to_cstring(dir_path, context.temp_allocator), {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if fd < 0 do return false, false, "parent directory cannot be opened safely"
	defer posix.close(fd)
	st: posix.stat_t
	if posix.fstat(fd, &st) != .OK || !posix.S_ISDIR(st.st_mode) || fs_real(dir_path) != dir_path {
		return false, false, "parent directory is not a real non-symlink directory"
	}
	// Kernel lookup via fstatat catches exact, APFS case-insensitive, and NFC/NFD aliases.
	est: posix.stat_t
	if posix.fstatat(fd, strings.clone_to_cstring(name, context.temp_allocator), &est, {.SYMLINK_NOFOLLOW}) == .OK {
		return true, posix.S_ISDIR(est.st_mode), ""
	}
	if posix.errno() != .ENOENT {
		return true, false, "cannot verify destination collision status"
	}
	// Explicit directory scan catches case-insensitive collisions even on case-sensitive filesystems.
	infos, rerr := os.read_all_directory_by_path(dir_path, context.temp_allocator)
	if rerr != nil do return false, false, "cannot inspect parent directory entries"
	for fi in infos {
		if strings.equal_fold(fi.name, name) {
			return true, fi.type == .Directory, ""
		}
	}
	return false, false, ""
}

@(private = "file")
fix_wt_check_peer_heads :: proc(repo_common_dir, target_ref: string) -> string {
	check_one :: proc(head_path, target_ref: string) -> string {
		text, exists, ok := fix_wt_read_reg_nofollow(head_path, 4096)
		if !ok do return "cannot safely inspect an existing worktree HEAD (symlink or unreadable)"
		if !exists do return ""
		s := strings.trim_space(text)
		if strings.has_prefix(s, "ref:") {
			tref := strings.trim_space(s[len("ref:"):])
			if tref == "" do return "an existing worktree has a malformed symbolic HEAD"
			if fix_wt_ref_collides(tref, target_ref) {
				return fmt.tprintf("an existing worktree HEAD already targets %s", tref)
			}
		}
		return ""
	}
	// Main checkout HEAD.
	if e := check_one(fmt.tprintf("%s/HEAD", repo_common_dir), target_ref); e != "" do return e
	// Peer linked worktrees under <repo_common_dir>/worktrees/*/HEAD.
	wts_dir := fmt.tprintf("%s/worktrees", repo_common_dir)
	wfd := posix.open(strings.clone_to_cstring(wts_dir, context.temp_allocator), {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if wfd < 0 {
		if posix.errno() == .ENOENT do return ""
		return "cannot safely inspect repository worktrees metadata directory"
	}
	posix.close(wfd)
	infos, rerr := os.read_all_directory_by_path(wts_dir, context.temp_allocator)
	if rerr != nil do return "cannot list repository worktrees metadata directory"
	for fi in infos {
		if fi.type != .Directory do return "unexpected non-directory entry in .git/worktrees"
		if e := check_one(fmt.tprintf("%s/%s/HEAD", wts_dir, fi.name), target_ref); e != "" do return e
	}
	return ""
}

@(private = "file")
fix_wt_default_branch_offline :: proc(main_dir, empty_dir: string) -> (branch, sha, err: string) {
	has_local :: proc(main_dir, empty_dir, name: string) -> (string, bool) {
		if name == "" do return "", false
		out, _, ok := fix_wt_git_run(main_dir, empty_dir, FIX_WORKTREE_PREVIEW_TIMEOUT, "", "rev-parse", "--verify", "--quiet", strings.concatenate({"refs/heads/", name, "^{commit}"}, context.temp_allocator))
		if !ok do return "", false
		s := strings.trim_space(out)
		if !fix_wt_sha_ok(s) do return "", false
		return s, true
	}
	if o, _, ok := fix_wt_git_run(main_dir, empty_dir, FIX_WORKTREE_PREVIEW_TIMEOUT, "", "symbolic-ref", "-q", "--short", "refs/remotes/origin/HEAD"); ok {
		if d := strings.trim_prefix(strings.trim_space(o), "origin/"); d != "" {
			if s, sok := has_local(main_dir, empty_dir, d); sok do return d, s, ""
		}
	}
	for cand in ([]string{"main", "master"}) {
		if s, sok := has_local(main_dir, empty_dir, cand); sok do return cand, s, ""
	}
	if o, _, ok := fix_wt_git_run(main_dir, empty_dir, FIX_WORKTREE_PREVIEW_TIMEOUT, "", "symbolic-ref", "-q", "--short", "HEAD"); ok {
		d := strings.trim_space(o)
		if s, sok := has_local(main_dir, empty_dir, d); sok do return d, s, ""
	}
	return "", "", "could not resolve a local default branch commit offline"
}

// Pure key-refusal policy for local Git configuration before running any other Git command.
@(private = "package")
fix_wt_config_key_refusal :: proc(key: string) -> string {
	low := strings.to_lower(strings.trim_space(key), context.temp_allocator)
	switch {
	case strings.has_prefix(low, "include."), strings.has_prefix(low, "includeif."):
		return "repository uses git include/includeIf configuration; isolated worktree is refused for safety"
	case low == "extensions.worktreeconfig":
		return "repository enables extensions.worktreeConfig; isolated worktree is refused for safety"
	case strings.has_prefix(low, "filter."):
		return "repository defines git filter.* configuration; isolated worktree is refused for safety"
	case low == "core.attributesfile":
		return "repository defines core.attributesfile; isolated worktree is refused for safety"
	case strings.has_prefix(low, "submodule."):
		return "repository configures submodules; isolated worktree is refused for safety"
	case low == "extensions.partialclone", strings.has_prefix(low, "remote.") && strings.has_suffix(low, ".promisor"):
		return "repository uses partial-clone or promisor remotes; isolated worktree is refused offline for safety"
	case low == "protocol.allow", strings.has_prefix(low, "protocol.") && strings.has_suffix(low, ".allow"):
		return "repository overrides git protocol.*.allow configuration; isolated worktree is refused for safety"
	case strings.has_prefix(low, "credential."):
		return "repository defines git credential.* configuration; isolated worktree is refused for safety"
	case low == "core.worktree":
		return "repository defines core.worktree; isolated worktree is refused for safety"
	case low == "core.sparsecheckout", low == "core.sparsecheckoutcone":
		return "repository defines sparse-checkout configuration; isolated worktree is refused for safety"
	}
	return ""
}

// Inspects repo configuration with --no-includes before any other Git command runs:
// skips our hardcoded command-scope -c overrides, fails closed on any non-local scope,
// and refuses indirection / execution / isolation keys in local scope.
@(private = "file")
fix_wt_check_config :: proc(main_dir, empty_dir: string) -> string {
	cfg_out, cfg_code, cfg_ok := fix_wt_git_run(main_dir, empty_dir, FIX_WORKTREE_PREVIEW_TIMEOUT, "", "config", "--show-scope", "--no-includes", "--list", "--null")
	if !cfg_ok && cfg_code != 1 { // exit 1 = empty config (rare but valid)
		return "could not inspect repository git configuration"
	}
	if cfg_ok && cfg_out != "" {
		toks := strings.split(cfg_out, "\x00", context.temp_allocator)
		for i := 0; i + 1 < len(toks); i += 2 {
			scope := strings.trim_space(toks[i])
			rec := toks[i + 1]
			if scope == "command" do continue
			if scope != "local" {
				return fmt.tprintf("repository uses unsupported git config scope %q; isolated worktree is refused for safety", scope)
			}
			if rec == "" do continue
			key := rec
			if nl := strings.index_byte(rec, '\n'); nl >= 0 do key = rec[:nl]
			if refusal := fix_wt_config_key_refusal(key); refusal != "" {
				return refusal
			}
		}
	}
	return ""
}

// Direct on-disk loose ref check for case/NFC/D-F collision under <common>/refs/heads.
// Uses actual on-disk casing (fi.name) so unrelated FIX/other-branch passes on Linux and macOS APFS,
// while FIX file/symlink and FIX/<slug> (any case) are refused on both.
@(private = "file")
fix_wt_check_loose_ref_collision :: proc(common, slug, target_ref: string) -> string {
	refs_heads_dir := fmt.tprintf("%s/refs/heads", common)
	st: posix.stat_t
	if posix.lstat(strings.clone_to_cstring(refs_heads_dir, context.temp_allocator), &st) != .OK {
		if posix.errno() == .ENOENT do return ""
		return "cannot inspect repository refs/heads directory"
	}
	if _, _, rhok := fix_wt_dir_stat_nofollow(refs_heads_dir); !rhok {
		return "repository refs/heads is not a real non-symlink directory"
	}
	infos, rerr := os.read_all_directory_by_path(refs_heads_dir, context.temp_allocator)
	if rerr != nil do return "cannot list repository refs/heads directory"
	for fi in infos {
		if !strings.equal_fold(fi.name, "fix") do continue
		if fi.type != .Directory {
			return fmt.tprintf("ref prefix refs/heads/%s already exists as a file or symlink", fi.name)
		}
		entry_dir := fmt.tprintf("%s/%s", refs_heads_dir, fi.name)
		if _, _, eok := fix_wt_dir_stat_nofollow(entry_dir); !eok {
			return fmt.tprintf("ref prefix refs/heads/%s is not a real directory", fi.name)
		}
		slug_exists, _, slug_err := fix_wt_check_dir_collision(entry_dir, slug)
		if slug_err != "" do return slug_err
		if slug_exists {
			return fmt.tprintf("branch ref %s already exists or collides on disk", target_ref)
		}
	}
	return ""
}

@(private = "file")
fix_wt_check_repo_safety :: proc(main_dir, repo_common_dir, base_sha, empty_dir: string) -> string {
	// 1. Refuse existing .git/modules metadata (submodules).
	mods_dir := fmt.tprintf("%s/modules", repo_common_dir)
	mst: posix.stat_t
	if posix.lstat(strings.clone_to_cstring(mods_dir, context.temp_allocator), &mst) == .OK {
		if !posix.S_ISDIR(mst.st_mode) {
			return "repository has unexpected .git/modules entry; isolated worktree is refused for safety"
		}
		if infos, rerr := os.read_all_directory_by_path(mods_dir, context.temp_allocator); rerr != nil || len(infos) > 0 {
			return "repository contains submodule metadata (.git/modules); isolated worktree is refused for safety"
		}
	}

	// 3. Inspect .git/info/attributes (nofollow).
	info_attr := fmt.tprintf("%s/info/attributes", repo_common_dir)
	atext, aexists, aok := fix_wt_read_reg_nofollow(info_attr, 512 * 1024)
	if !aok do return "cannot safely inspect .git/info/attributes"
	if aexists && fix_wt_attributes_has_filter(atext) {
		return "repository .git/info/attributes defines checkout filters (filter=); isolated worktree is refused for safety"
	}

	// 4. Inspect full tree at base_sha offline: refuse gitlinks (mode 160000), .gitmodules,
	//    and any .gitattributes blob containing filter=.
	tree_out, _, tree_ok := fix_wt_git_run(main_dir, empty_dir, FIX_WORKTREE_PREVIEW_TIMEOUT, "", "ls-tree", "-r", "-z", base_sha)
	if !tree_ok do return "could not inspect base commit tree offline"
	for entry in strings.split(tree_out, "\x00", context.temp_allocator) {
		if entry == "" do continue
		tab := strings.index_byte(entry, '\t')
		if tab < 0 do continue
		meta := entry[:tab]
		path := entry[tab + 1:]
		parts := strings.fields(meta, context.temp_allocator)
		if len(parts) < 3 do continue
		mode, obj_type, oid := parts[0], parts[1], parts[2]
		if mode == "160000" {
			return "repository contains submodules at base commit; isolated worktree is refused for safety"
		}
		base := path
		if sl := strings.last_index_byte(path, '/'); sl >= 0 do base = path[sl + 1:]
		if strings.equal_fold(base, ".gitmodules") {
			return "repository contains .gitmodules at base commit; isolated worktree is refused for safety"
		}
		if strings.equal_fold(base, ".gitattributes") {
			if mode == "120000" {
				return "repository contains symlinked .gitattributes at base commit; isolated worktree is refused for safety"
			}
			if obj_type != "blob" {
				return "repository contains unexpected .gitattributes entry at base commit; isolated worktree is refused for safety"
			}
			blob, _, bok := fix_wt_git_run(main_dir, empty_dir, FIX_WORKTREE_PREVIEW_TIMEOUT, "", "cat-file", "-p", oid)
			if !bok do return "could not read .gitattributes blob at base commit"
			if fix_wt_attributes_has_filter(blob) {
				return "repository .gitattributes at base commit defines checkout filters (filter=); isolated worktree is refused for safety"
			}
		}
	}
	return ""
}

// Read-only offline preview & fail-closed prechecks for a Fix Session isolated worktree.
// Allocates returned strings on context.temp_allocator.
fix_worktree_preview :: proc(case_id, project_cwd: string) -> Fix_Worktree_Plan {
	return fix_worktree_preview_impl(case_id, project_cwd, check_in_process_active = true)
}

@(private = "file")
fix_worktree_preview_impl :: proc(case_id, project_cwd: string, check_in_process_active := true) -> (plan: Fix_Worktree_Plan) {
	if project_cwd == "" {
		plan.reason = "Choose a registered local project first"
		return
	}
	real_cwd := fs_real(project_cwd)
	if _, _, ok := fix_wt_dir_stat_nofollow(real_cwd); !ok {
		plan.reason = "project folder is not a real local directory"
		return
	}
	top_dir, common_raw, _ := fix_wt_where_disk(real_cwd)
	if common_raw == "" || top_dir == "" {
		plan.reason = "project is not a local git repository"
		return
	}
	if wt_verified(top_dir) != common_raw {
		plan.reason = "project git metadata could not be verified"
		return
	}
	common := fs_real(common_raw)
	cdev, cino, cok := fix_wt_dir_stat_nofollow(common)
	if !cok {
		plan.reason = "repository common git dir is not a real non-symlink directory"
		return
	}
	plan.repo_common_dir = common
	plan.repo_dev = cdev
	plan.repo_ino = cino

	if filepath.base(common) != ".git" {
		plan.reason = "isolated worktrees require a non-bare local git repository"
		return
	}
	main_dir := fs_real(filepath.dir(common))
	if _, _, mok := fix_wt_dir_stat_nofollow(main_dir); !mok {
		plan.reason = "repository main checkout is not a real non-symlink directory"
		return
	}
	plan.main_dir = main_dir

	repo_name := filepath.base(main_dir)
	parent_dir := filepath.dir(main_dir)
	if repo_name == "" || repo_name == "." || repo_name == ".." || strings.contains_any(repo_name, "/\x00") || parent_dir == "" || parent_dir == main_dir {
		plan.reason = "could not derive a safe sibling worktree destination for this repository"
		return
	}
	plan.parent_dir = parent_dir
	plan.slug = fix_worktree_slug(case_id, context.temp_allocator)
	plan.branch = fmt.tprintf("fix/%s", plan.slug)
	plan.wt_parent_name = fmt.tprintf("%s-worktrees", repo_name)
	plan.wt_parent_dir = fmt.tprintf("%s/%s", parent_dir == "/" ? "" : parent_dir, plan.wt_parent_name)
	plan.destination = fmt.tprintf("%s/%s", plan.wt_parent_dir, plan.slug)
	if wt_within(plan.wt_parent_dir, main_dir) || wt_within(plan.destination, main_dir) || wt_within(main_dir, plan.destination) || wt_within(plan.destination, common) {
		plan.reason = "derived worktree destination is not strictly outside the main checkout"
		return
	}

	// Read prior intent state from fix-worktrees.json (fail closed if store is corrupt).
	store, serr := fix_worktree_store_read(context.temp_allocator)
	if serr != "" {
		plan.reason = serr
		return
	}
	other_case_preparing := false
	for r in store.records {
		if r.destination == plan.destination {
			plan.prior_state = r.state
			plan.prior_error = r.error
		}
		if r.case_id == case_id && r.state == "preparing" {
			other_case_preparing = true
			if plan.prior_state == "" {
				plan.prior_state = r.state
				plan.prior_error = r.error
			}
		}
	}

	if plan.prior_state == "preparing" || other_case_preparing || (check_in_process_active && fix_wt_case_or_dest_active(case_id, plan.destination)) {
		plan.reason = "an isolated worktree for this Case is already preparing or was interrupted; inspect partial state before retrying"
		return
	}

	empty_dir, eok := fix_wt_make_empty_dir()
	if !eok {
		plan.reason = "could not create temporary isolated git template directory"
		return
	}
	defer fix_wt_remove_empty_dir(empty_dir)

	// Structural Git config closure BEFORE any other Git command (default branch, worktree list, refs, ls-tree).
	if cfg_err := fix_wt_check_config(main_dir, empty_dir); cfg_err != "" {
		plan.reason = cfg_err
		return
	}

	// Offline default branch & exact commit SHA (never fetches).
	base_br, base_sha, berr := fix_wt_default_branch_offline(main_dir, empty_dir)
	if berr != "" {
		plan.reason = berr
		return
	}
	plan.base_branch = base_br
	plan.base_sha = base_sha

	// Parent & destination filesystem verification + collision checks.
	if _, _, pok := fix_wt_dir_stat_nofollow(parent_dir); !pok {
		plan.reason = "repository parent folder is not a real non-symlink directory"
		return
	}
	wtp_exists, wtp_is_dir, wtp_err := fix_wt_check_dir_collision(parent_dir, plan.wt_parent_name)
	if wtp_err != "" {
		plan.reason = wtp_err
		return
	}
	if wtp_exists {
		if !wtp_is_dir {
			plan.reason = fmt.tprintf("worktrees parent %s already exists and is not a directory", plan.wt_parent_dir)
			return
		}
		if _, _, wdok := fix_wt_dir_stat_nofollow(plan.wt_parent_dir); !wdok {
			plan.reason = fmt.tprintf("worktrees parent %s is a symlink or cannot be verified", plan.wt_parent_dir)
			return
		}
		dst_exists, _, dst_err := fix_wt_check_dir_collision(plan.wt_parent_dir, plan.slug)
		if dst_err != "" {
			plan.reason = dst_err
			return
		}
		if dst_exists {
			plan.reason = fmt.tprintf("destination path already exists (or collides): %s", plan.destination)
			return
		}
	}

	// Check existing git worktree registrations for destination collision.
	if wlist, _, wok := fix_wt_git_run(main_dir, empty_dir, FIX_WORKTREE_PREVIEW_TIMEOUT, "", "worktree", "list", "--porcelain", "-z"); wok {
		for rec in strings.split(wlist, "\x00", context.temp_allocator) {
			if !strings.has_prefix(rec, "worktree ") do continue
			wp := rec[len("worktree "):]
			if strings.equal_fold(wp, plan.destination) || strings.equal_fold(fs_real(wp), plan.destination) {
				plan.reason = fmt.tprintf("destination path is already registered as a git worktree: %s", plan.destination)
				return
			}
		}
	} else {
		plan.reason = "could not inspect existing git worktrees"
		return
	}

	// Branch / ref / D-F / case / filesystem alias collision checks.
	target_ref := fmt.tprintf("refs/heads/%s", plan.branch)
	refs_out, _, refs_ok := fix_wt_git_run(main_dir, empty_dir, FIX_WORKTREE_PREVIEW_TIMEOUT, "", "for-each-ref", "--format=%(refname)", "refs/heads")
	if !refs_ok {
		plan.reason = "could not inspect local branches"
		return
	}
	for rline in strings.split_lines(refs_out, context.temp_allocator) {
		r := strings.trim_space(rline)
		if fix_wt_ref_collides(r, target_ref) {
			plan.reason = fmt.tprintf("branch %s already exists or collides with ref %s", plan.branch, r)
			return
		}
	}
	// Direct on-disk loose ref check for case/NFC/D-F collision under refs/heads.
	if lerr := fix_wt_check_loose_ref_collision(common, plan.slug, target_ref); lerr != "" {
		plan.reason = lerr
		return
	}

	// Symbolic / unborn peer HEAD collision check.
	if perr := fix_wt_check_peer_heads(common, target_ref); perr != "" {
		plan.reason = perr
		return
	}

	// Zero repo-controlled execution checks: filter.* config, core.attributesfile, .gitattributes, submodules.
	if serr2 := fix_wt_check_repo_safety(main_dir, common, base_sha, empty_dir); serr2 != "" {
		plan.reason = serr2
		return
	}

	plan.ready = true
	return
}

// ---- worker & async completion ----

@(private = "file")
Fix_Worktree_Active :: struct {
	case_id:     string, // heap
	destination: string, // heap
}

@(private = "file")
Fix_Worktree_Job :: struct {
	request_id:           u64,
	case_id:              string, // heap
	project_id:           u64,
	project_cwd:          string, // heap
	expected_prompt_text: string, // heap (captured on main thread; worker never touches state.projects)
	expected_prompt_hash: string, // heap
	expected_updated_ts:  i64,
	expected_common_dir:  string, // heap
	expected_repo_dev:    u64,
	expected_repo_ino:    u64,
	expected_base_sha:    string, // heap
	expected_branch:      string, // heap
	expected_destination: string, // heap
	caller:               Caller,
}

@(private = "file")
Fix_Worktree_Done :: struct {
	request_id:           u64,
	case_id:              string, // heap
	project_id:           u64,
	expected_prompt_hash: string, // heap
	expected_updated_ts:  i64,
	repo_common_dir:      string, // heap
	repo_dev:             u64,
	repo_ino:             u64,
	base_sha:             string, // heap
	branch:               string, // heap
	destination:          string, // heap
	dest_dev:             u64,
	dest_ino:             u64,
	intent_written:       bool,
	caller:               Caller,
	err:                  string, // heap ("" = worker succeeded)
}

@(private = "file")
fix_wt_mu: sync.Mutex
@(private = "file")
fix_wt_active: [dynamic]Fix_Worktree_Active
@(private = "file")
fix_wt_done_q: [dynamic]Fix_Worktree_Done

@(private = "file")
fix_wt_dest_active_in_process :: proc(dest: string) -> bool {
	sync.lock(&fix_wt_mu)
	defer sync.unlock(&fix_wt_mu)
	for a in fix_wt_active do if a.destination == dest do return true
	return false
}

fix_wt_case_or_dest_active :: proc(case_id, dest: string) -> bool {
	sync.lock(&fix_wt_mu)
	defer sync.unlock(&fix_wt_mu)
	for a in fix_wt_active {
		if (case_id != "" && a.case_id == case_id) || (dest != "" && a.destination == dest) do return true
	}
	return false
}

fix_worktree_active_count :: proc() -> int {
	sync.lock(&fix_wt_mu)
	defer sync.unlock(&fix_wt_mu)
	return len(fix_wt_active)
}

@(private = "file")
fix_wt_active_remove :: proc(case_id, dest: string) {
	heap := runtime.heap_allocator()
	sync.lock(&fix_wt_mu)
	defer sync.unlock(&fix_wt_mu)
	for i := len(fix_wt_active) - 1; i >= 0; i -= 1 {
		if fix_wt_active[i].case_id == case_id && fix_wt_active[i].destination == dest {
			delete(fix_wt_active[i].case_id, heap)
			delete(fix_wt_active[i].destination, heap)
			ordered_remove(&fix_wt_active, i)
			break
		}
	}
}

@(private = "file")
fix_wt_done_free :: proc(d: Fix_Worktree_Done) {
	heap := runtime.heap_allocator()
	delete(d.case_id, heap)
	delete(d.expected_prompt_hash, heap)
	delete(d.repo_common_dir, heap)
	delete(d.base_sha, heap)
	delete(d.branch, heap)
	delete(d.destination, heap)
	delete(d.err, heap)
}

@(private = "file")
fix_wt_job_free :: proc(j: ^Fix_Worktree_Job) {
	heap := runtime.heap_allocator()
	delete(j.case_id, heap)
	delete(j.project_cwd, heap)
	delete(j.expected_prompt_text, heap)
	delete(j.expected_prompt_hash, heap)
	delete(j.expected_common_dir, heap)
	delete(j.expected_base_sha, heap)
	delete(j.expected_branch, heap)
	delete(j.expected_destination, heap)
	free(j, heap)
}

// Exclusive 0700 leaf creation at final sibling destination through opened verified parents,
// returning the witnessed (dest_dev, dest_ino). Never moves or reuses an existing leaf.
@(private = "file")
fix_wt_reserve_leaf :: proc(parent_dir, wt_parent_name, wt_parent_dir, slug, destination: string) -> (dev, ino: u64, err: string) {
	pfd := posix.open(strings.clone_to_cstring(parent_dir, context.temp_allocator), {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if pfd < 0 do return 0, 0, "cannot open repository parent directory safely"
	defer posix.close(pfd)
	pst: posix.stat_t
	if posix.fstat(pfd, &pst) != .OK || !posix.S_ISDIR(pst.st_mode) || fs_real(parent_dir) != parent_dir {
		return 0, 0, "repository parent folder is not a real non-symlink directory"
	}

	c_wtp := strings.clone_to_cstring(wt_parent_name, context.temp_allocator)
	made_wtp := false
	if posix.mkdirat(pfd, c_wtp, {.IRUSR, .IWUSR, .IXUSR}) == .OK {
		made_wtp = true
	} else if posix.errno() != .EEXIST {
		return 0, 0, fmt.tprintf("cannot create worktrees directory %s", wt_parent_dir)
	}
	if made_wtp do _ = fix_wt_fsync_fd(pfd)

	wtp_fd := posix.openat(pfd, c_wtp, {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if wtp_fd < 0 do return 0, 0, fmt.tprintf("cannot open worktrees directory %s safely (symlink or not a directory?)", wt_parent_dir)
	defer posix.close(wtp_fd)
	wtp_st: posix.stat_t
	if posix.fstat(wtp_fd, &wtp_st) != .OK || !posix.S_ISDIR(wtp_st.st_mode) || fs_real(wt_parent_dir) != wt_parent_dir {
		return 0, 0, fmt.tprintf("worktrees directory %s failed verification", wt_parent_dir)
	}

	c_slug := strings.clone_to_cstring(slug, context.temp_allocator)
	if posix.mkdirat(wtp_fd, c_slug, {.IRUSR, .IWUSR, .IXUSR}) != .OK {
		if posix.errno() == .EEXIST do return 0, 0, fmt.tprintf("destination path already exists (or collides): %s", destination)
		return 0, 0, fmt.tprintf("cannot create exclusive worktree folder %s", destination)
	}
	_ = fix_wt_fsync_fd(wtp_fd)

	leaf_fd := posix.openat(wtp_fd, c_slug, {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if leaf_fd < 0 do return 0, 0, fmt.tprintf("cannot open newly created worktree folder %s", destination)
	defer posix.close(leaf_fd)
	lst: posix.stat_t
	if posix.fstat(leaf_fd, &lst) != .OK || !posix.S_ISDIR(lst.st_mode) || fs_real(destination) != destination {
		return 0, 0, fmt.tprintf("newly created worktree folder %s failed identity verification", destination)
	}
	_ = fix_wt_fsync_fd(leaf_fd)
	return u64(lst.st_dev), u64(lst.st_ino), ""
}

// Verifies worktree .git file -> <gd>, <gd>/gitdir -> <dest>/.git, <gd>/commondir -> (repo_dev, repo_ino),
// <gd>/locked exists (regular file), <gd>/HEAD == base_sha, and wt_verified(dest) == repo_common_dir.
@(private = "file")
fix_wt_verify_detached_registration :: proc(destination, repo_common_dir: string, repo_dev, repo_ino, dest_dev, dest_ino: u64, base_sha: string) -> (gd_real, err: string) {
	ddev, dino, dok := fix_wt_dir_stat_nofollow(destination)
	if !dok || ddev != dest_dev || dino != dest_ino {
		return "", "worktree destination identity changed during registration"
	}
	dot_git := fmt.tprintf("%s/.git", destination)
	dg_text, dg_exists, dg_ok := fix_wt_read_reg_nofollow(dot_git, 4096)
	if !dg_ok || !dg_exists do return "", "worktree .git backlink file is missing or not a regular file"
	s := strings.trim_space(dg_text)
	if !strings.has_prefix(s, "gitdir:") do return "", "worktree .git file does not start with gitdir:"
	gd := strings.trim_space(s[len("gitdir:"):])
	if gd == "" || !filepath.is_abs(gd) do return "", "worktree gitdir is not an absolute path"
	if _, _, gdok := fix_wt_dir_stat_nofollow(gd); !gdok do return "", "worktree gitdir is not a real directory"
	wts_root := fmt.tprintf("%s/worktrees", repo_common_dir)
	if !wt_within(gd, wts_root) || gd == wts_root do return "", "worktree gitdir is outside repository worktrees directory"

	back_text, back_exists, back_ok := fix_wt_read_reg_nofollow(fmt.tprintf("%s/gitdir", gd), 4096)
	if !back_ok || !back_exists do return "", "worktree admin gitdir backlink is missing or invalid"
	back := strings.trim_space(back_text)
	if !filepath.is_abs(back) || fs_real(back) != dot_git {
		return "", "worktree admin gitdir backlink does not point to destination/.git"
	}

	cd_text, cd_exists, cd_ok := fix_wt_read_reg_nofollow(fmt.tprintf("%s/commondir", gd), 4096)
	if !cd_ok || !cd_exists do return "", "worktree admin commondir is missing or invalid"
	cd := strings.trim_space(cd_text)
	if cd == "" do return "", "worktree admin commondir is empty"
	if !filepath.is_abs(cd) do cd, _ = filepath.join({gd, cd}, context.temp_allocator)
	cd_real := fs_real(cd)
	cdev, cino, cok := fix_wt_dir_stat_nofollow(cd_real)
	if !cok || cd_real != repo_common_dir || cdev != repo_dev || cino != repo_ino {
		return "", "worktree commondir does not match canonical repository identity"
	}

	_, lock_exists, lock_ok := fix_wt_read_reg_nofollow(fmt.tprintf("%s/locked", gd), 4096)
	if !lock_ok || !lock_exists do return "", "worktree lock file is missing or invalid"

	head_text, head_exists, head_ok := fix_wt_read_reg_nofollow(fmt.tprintf("%s/HEAD", gd), 4096)
	if !head_ok || !head_exists || strings.trim_space(head_text) != base_sha {
		return "", "worktree HEAD does not match exact base commit SHA"
	}

	if wt_verified(destination) != repo_common_dir {
		return "", "worktree failed wt_verified repository ownership check"
	}
	return gd, ""
}

// Background worker: re-derives & verifies preview, writes durable "preparing" intent BEFORE any
// fs/Git mutation, creates exclusive 0700 sibling leaf, runs hardened offline Git sequence, verifies
// clean tree/HEAD/(dev, ino), and posts completion back to the main thread.
@(private = "file")
fix_worktree_worker :: proc(job: ^Fix_Worktree_Job) {
	defer fix_wt_job_free(job)
	defer free_all(context.temp_allocator)

	heap := runtime.heap_allocator()
	done := Fix_Worktree_Done{
		request_id           = job.request_id,
		case_id              = strings.clone(job.case_id, heap),
		project_id           = job.project_id,
		expected_prompt_hash = strings.clone(job.expected_prompt_hash, heap),
		expected_updated_ts  = job.expected_updated_ts,
		repo_common_dir      = strings.clone(job.expected_common_dir, heap),
		repo_dev             = job.expected_repo_dev,
		repo_ino             = job.expected_repo_ino,
		base_sha             = strings.clone(job.expected_base_sha, heap),
		branch               = strings.clone(job.expected_branch, heap),
		destination          = strings.clone(job.expected_destination, heap),
		caller               = job.caller,
	}

	finish :: proc(done: ^Fix_Worktree_Done, err_msg: string) {
		heap := runtime.heap_allocator()
		if err_msg != "" {
			done.err = strings.clone(err_msg, heap)
			if done.intent_written {
				// Transition durable intent to "failed"; NEVER auto-delete partial files!
				_ = fix_wt_store_transition(done.destination, "failed", err_msg)
			}
		}
		sync.lock(&fix_wt_mu)
		if fix_wt_done_q.allocator.procedure == nil do fix_wt_done_q = make([dynamic]Fix_Worktree_Done, 0, 4, heap)
		append(&fix_wt_done_q, done^)
		sync.unlock(&fix_wt_mu)
		if platform.wake != nil do platform.wake()
	}

	// 1. Re-derive isolated worktree plan directly on disk (NEVER accesses main-thread globals
	//    state.projects or wt_where_cache); fail closed on ANY mismatch with the main-thread snapshot.
	iso := fix_worktree_preview_worker(job.case_id, job.project_cwd)
	if !iso.ready {
		finish(&done, iso.reason != "" ? iso.reason : "isolated worktree precheck failed")
		return
	}
	if iso.repo_common_dir != job.expected_common_dir ||
	   iso.repo_dev != job.expected_repo_dev ||
	   iso.repo_ino != job.expected_repo_ino ||
	   iso.base_sha != job.expected_base_sha ||
	   iso.branch != job.expected_branch ||
	   iso.destination != job.expected_destination {
		finish(&done, "repository state or Case changed since preview: preview it again")
		return
	}
	fresh_hash := fix_worktree_prompt_hash(iso.repo_common_dir, iso.base_sha, iso.branch, iso.destination, job.expected_updated_ts, job.expected_prompt_text)
	if fresh_hash != job.expected_prompt_hash {
		finish(&done, "the Fix Session preview changed since confirmation: preview it again")
		return
	}

	// 2. Write durable 0600 atomic intent record ("preparing") BEFORE ANY filesystem or Git mutation.
	now := max(time.time_to_unix(time.now()), i64(1))
	if werr := fix_wt_store_upsert(Fix_Worktree_Record{
		case_id         = job.case_id,
		repo_common_dir = iso.repo_common_dir,
		base_sha        = iso.base_sha,
		branch          = iso.branch,
		destination     = iso.destination,
		state           = "preparing",
		error           = "",
		created_at      = now,
		updated_at      = now,
	}); werr != "" {
		finish(&done, fmt.tprintf("could not record worktree intent: %s", werr))
		return
	}
	done.intent_written = true

	// 3. Exclusive 0700 sibling leaf directory creation, witnessed via (dev, ino).
	dest_dev, dest_ino, rerr := fix_wt_reserve_leaf(iso.parent_dir, iso.wt_parent_name, iso.wt_parent_dir, iso.slug, iso.destination)
	if rerr != "" {
		finish(&done, rerr)
		return
	}
	done.dest_dev = dest_dev
	done.dest_ino = dest_ino

	empty_dir, eok := fix_wt_make_empty_dir()
	if !eok {
		finish(&done, "could not create temporary isolated git template directory")
		return
	}
	defer fix_wt_remove_empty_dir(empty_dir)

	// 4. Register detached locked no-checkout worktree at final destination (no move, no repair).
	//    Uses -c worktree.useRelativePaths=false (in fix_wt_git_run) instead of --no-relative-paths
	//    for compatibility with Apple Git 2.39.5 and Linux Git 2.39/2.43.
	if add_out, _, add_ok := fix_wt_git_run_merged(
		iso.main_dir, empty_dir, FIX_WORKTREE_GIT_TIMEOUT, "",
		"worktree", "add", "--detach", "--lock", "--no-checkout", "--no-guess-remote",
		iso.destination, iso.base_sha,
	); !add_ok {
		finish(&done, fmt.tprintf("git worktree add failed: %s", one_line(strings.trim_space(add_out), context.temp_allocator)))
		return
	}

	// 5. Verify worktree backlinks, HEAD, lock, and common git dir.
	gd, verr := fix_wt_verify_detached_registration(iso.destination, iso.repo_common_dir, iso.repo_dev, iso.repo_ino, dest_dev, dest_ino, iso.base_sha)
	if verr != "" {
		finish(&done, verr)
		return
	}

	// 6. Atomic create-only branch ref via standard Git 2.x update-ref --stdin, then attach
	//    this linked worktree's per-worktree HEAD via symbolic-ref (compatible with Git 2.39+).
	target_ref := fmt.tprintf("refs/heads/%s", iso.branch)
	txn := fmt.tprintf("create %s %s\n", target_ref, iso.base_sha)
	if up_out, _, up_ok := fix_wt_git_run_merged(iso.destination, empty_dir, FIX_WORKTREE_GIT_TIMEOUT, txn, "update-ref", "--stdin", "--no-deref"); !up_ok {
		finish(&done, fmt.tprintf("atomic branch creation refused (collision or race): %s", one_line(strings.trim_space(up_out), context.temp_allocator)))
		return
	}
	if sr_out, _, sr_ok := fix_wt_git_run_merged(iso.destination, empty_dir, FIX_WORKTREE_GIT_TIMEOUT, "", "symbolic-ref", "HEAD", target_ref); !sr_ok {
		finish(&done, fmt.tprintf("could not attach worktree HEAD to created branch: %s", one_line(strings.trim_space(sr_out), context.temp_allocator)))
		return
	}
	// Verify <gd>/HEAD now points to refs/heads/<branch>.
	head_after, head_exists, head_ok := fix_wt_read_reg_nofollow(fmt.tprintf("%s/HEAD", gd), 4096)
	want_sym := fmt.tprintf("ref: %s", target_ref)
	if !head_ok || !head_exists || strings.trim_space(head_after) != want_sym {
		finish(&done, "worktree HEAD did not attach cleanly to the created branch")
		return
	}

	// 7. Filter-free, non-forced checkout: read-tree + checkout-index -a -u (NO -f!).
	if rt_out, _, rt_ok := fix_wt_git_run_merged(iso.destination, empty_dir, FIX_WORKTREE_GIT_TIMEOUT, "", "read-tree", "--no-recurse-submodules", iso.base_sha); !rt_ok {
		finish(&done, fmt.tprintf("git read-tree failed: %s", one_line(strings.trim_space(rt_out), context.temp_allocator)))
		return
	}
	if co_out, _, co_ok := fix_wt_git_run_merged(iso.destination, empty_dir, FIX_WORKTREE_GIT_TIMEOUT, "", "checkout-index", "-a", "-u"); !co_ok {
		finish(&done, fmt.tprintf("git checkout-index refused (existing file or checkout error): %s", one_line(strings.trim_space(co_out), context.temp_allocator)))
		return
	}

	// 8. Final verification: clean tree, exact branch & HEAD == base_sha, worktree list, and (dev, ino).
	st_out, _, st_ok := fix_wt_git_run(iso.destination, empty_dir, FIX_WORKTREE_GIT_TIMEOUT, "", "status", "--porcelain=v1", "-z", "--untracked-files=normal")
	if !st_ok || st_out != "" {
		finish(&done, "isolated worktree working tree is not clean after checkout")
		return
	}
	sym_out, _, sym_ok := fix_wt_git_run(iso.destination, empty_dir, FIX_WORKTREE_GIT_TIMEOUT, "", "symbolic-ref", "-q", "--short", "HEAD")
	if !sym_ok || strings.trim_space(sym_out) != iso.branch {
		finish(&done, "isolated worktree branch verification failed")
		return
	}
	rev_out, _, rev_ok := fix_wt_git_run(iso.destination, empty_dir, FIX_WORKTREE_GIT_TIMEOUT, "", "rev-parse", "--verify", "HEAD^{commit}")
	if !rev_ok || strings.trim_space(rev_out) != iso.base_sha {
		finish(&done, "isolated worktree HEAD does not match exact base commit SHA")
		return
	}
	wlist, _, wl_ok := fix_wt_git_run(iso.main_dir, empty_dir, FIX_WORKTREE_GIT_TIMEOUT, "", "worktree", "list", "--porcelain", "-z")
	if !wl_ok || !fix_wt_worktree_list_has(wlist, iso.destination, iso.base_sha, target_ref) {
		finish(&done, "isolated worktree is not listed at the expected base and branch")
		return
	}
	cdev2, cino2, cok2 := fix_wt_dir_stat_nofollow(iso.repo_common_dir)
	if !cok2 || cdev2 != iso.repo_dev || cino2 != iso.repo_ino {
		finish(&done, "repository identity changed during worktree preparation")
		return
	}
	ddev2, dino2, dok2 := fix_wt_dir_stat_nofollow(iso.destination)
	if !dok2 || ddev2 != dest_dev || dino2 != dest_ino {
		finish(&done, "worktree destination identity changed before handoff")
		return
	}

	finish(&done, "")
}

// Worker-side preview re-check: identical to fix_worktree_preview except it skips the in-process
// active-slot self-check (because this worker owns the active slot!).
@(private = "file")
fix_worktree_preview_worker :: proc(case_id, project_cwd: string) -> Fix_Worktree_Plan {
	// Temporarily run the exact same preview logic without failing on our own active slot:
	// we check store state == "preparing" (which shouldn't exist yet because intent is written
	// AFTER this check!) and skip fix_wt_case_or_dest_active.
	return fix_worktree_preview_impl(case_id, project_cwd, check_in_process_active = false)
}

@(private = "file")
fix_wt_worktree_list_has :: proc(porcelain_z, dest, base_sha, target_ref: string) -> bool {
	cur_path, cur_head, cur_branch := "", "", ""
	matched := false
	flush :: proc(cur_path, cur_head, cur_branch, dest, base_sha, target_ref: string) -> bool {
		return cur_path != "" && fs_real(cur_path) == dest && cur_head == base_sha && cur_branch == target_ref
	}
	for rec in strings.split(porcelain_z, "\x00", context.temp_allocator) {
		if rec == "" {
			if flush(cur_path, cur_head, cur_branch, dest, base_sha, target_ref) do matched = true
			cur_path, cur_head, cur_branch = "", "", ""
			continue
		}
		switch {
		case strings.has_prefix(rec, "worktree "): cur_path = rec[len("worktree "):]
		case strings.has_prefix(rec, "HEAD "):     cur_head = rec[len("HEAD "):]
		case strings.has_prefix(rec, "branch "):   cur_branch = rec[len("branch "):]
		}
	}
	if flush(cur_path, cur_head, cur_branch, dest, base_sha, target_ref) do matched = true
	return matched
}

// Starts the background worker for an already-confirmed isolated Fix Session open.
// Main thread only.
fix_worktree_start :: proc(request_id: u64, plan: Atlas_Fix_Plan, p: Project, iso: Fix_Worktree_Plan, expected_hash: string, caller: Caller) -> (err: string) {
	if fix_wt_case_or_dest_active(plan.case_id, iso.destination) {
		return "an isolated worktree for this Case is already being prepared"
	}
	heap := runtime.heap_allocator()
	sync.lock(&fix_wt_mu)
	if fix_wt_active.allocator.procedure == nil do fix_wt_active = make([dynamic]Fix_Worktree_Active, 0, 4, heap)
	append(&fix_wt_active, Fix_Worktree_Active{
		case_id     = strings.clone(plan.case_id, heap),
		destination = strings.clone(iso.destination, heap),
	})
	sync.unlock(&fix_wt_mu)

	job := new_clone(Fix_Worktree_Job{
		request_id           = request_id,
		case_id              = strings.clone(plan.case_id, heap),
		project_id           = p.id,
		project_cwd          = strings.clone(p.cwd, heap),
		expected_prompt_text = strings.clone(plan.text, heap),
		expected_prompt_hash = strings.clone(expected_hash, heap),
		expected_updated_ts  = plan.updated_ts,
		expected_common_dir  = strings.clone(iso.repo_common_dir, heap),
		expected_repo_dev    = iso.repo_dev,
		expected_repo_ino    = iso.repo_ino,
		expected_base_sha    = strings.clone(iso.base_sha, heap),
		expected_branch      = strings.clone(iso.branch, heap),
		expected_destination = strings.clone(iso.destination, heap),
		caller               = caller,
	}, heap)
	thread.run_with_poly_data(job, fix_worktree_worker)
	return ""
}

// Drains completed isolated worktree worker jobs on the main thread (called from atlas_fix_pending_tick).
// Re-verifies project, Case, and destination (dev, ino) right before launching pi; emits private Finished_Event.
fix_worktree_tick :: proc() {
	batch: [dynamic]Fix_Worktree_Done
	sync.lock(&fix_wt_mu)
	if len(fix_wt_done_q) > 0 {
		batch = fix_wt_done_q
		fix_wt_done_q = {}
	}
	sync.unlock(&fix_wt_mu)
	if len(batch) == 0 do return
	defer delete(batch)

	for d in batch {
		defer fix_wt_done_free(d)
		fix_wt_active_remove(d.case_id, d.destination)
		r := fix_worktree_finish_on_main(d)
		if d.request_id != 0 {
			emit_event(Finished_Event{request_id = d.request_id, result = r, private = true})
		}
	}
}

@(private = "file")
fix_worktree_finish_on_main :: proc(d: Fix_Worktree_Done) -> Result {
	fail_and_record :: proc(d: Fix_Worktree_Done, msg: string) -> Result {
		if d.intent_written && d.err == "" {
			_ = fix_wt_store_transition(d.destination, "failed", msg)
		}
		return fail(msg)
	}
	if d.err != "" {
		return fail(d.err)
	}

	// Re-verify project, repo identity, Case, and exact destination (dev, ino) right before launch!
	p := find_project(d.project_id)
	if p == nil || !atlas_fix_project_ok(p^) {
		return fail_and_record(d, "project is no longer a registered local Deckhand project")
	}
	_, common_now, _ := fix_wt_where_disk(fs_real(p.cwd))
	if common_now == "" || fs_real(common_now) != d.repo_common_dir {
		return fail_and_record(d, "project repository changed before launching pi")
	}
	cdev, cino, cok := fix_wt_dir_stat_nofollow(d.repo_common_dir)
	if !cok || cdev != d.repo_dev || cino != d.repo_ino {
		return fail_and_record(d, "repository common git dir identity changed before launching pi")
	}
	ddev, dino, dok := fix_wt_dir_stat_nofollow(d.destination)
	if !dok || ddev != d.dest_dev || dino != d.dest_ino {
		return fail_and_record(d, "isolated worktree destination identity changed before launching pi")
	}
	if wt_verified(d.destination) != d.repo_common_dir {
		return fail_and_record(d, "isolated worktree ownership verification failed before launching pi")
	}

	plan, perr := atlas_fix_plan(d.case_id)
	if perr != "" {
		return fail_and_record(d, perr)
	}
	if plan.updated_ts != d.expected_updated_ts {
		return fail_and_record(d, "the Case changed while preparing the worktree: preview it again")
	}
	fresh_hash := fix_worktree_prompt_hash(d.repo_common_dir, d.base_sha, d.branch, d.destination, plan.updated_ts, plan.text)
	if fresh_hash != d.expected_prompt_hash {
		return fail_and_record(d, "the Fix Session preview changed while preparing the worktree: preview it again")
	}
	for e in atlas_fix_pending do if e.case_id == plan.case_id {
		return fail_and_record(d, "a Fix Session for this Case is already opening")
	}
	if len(atlas_fix_pending) >= ATLAS_FIX_PENDING_MAX {
		return fail_and_record(d, "too many Fix Sessions are opening: wait for them")
	}

	// Open pi as project p's session running in the verified sibling destination (#529 fail-closed chdir).
	// focus = false so async completion never steals focus if the user switched away; UI focuses only when still viewing this prep.
	pi_sid := new_uuid()
	defer delete(pi_sid)
	extra := d.caller.kind == .UI ? harness_with_defaults(.Pi, nil) : nil
	session_dir := p.dir != "" ? p.dir : pi_store_dir(p.cwd)
	r, _ := open_new_session(p^, pi_sid, "", cwd = d.destination, session_dir = session_dir, extra = extra, focus = false, caller = d.caller, expect_dev = d.dest_dev, expect_ino = d.dest_ino, no_fallback = true)
	if !r.ok {
		return fail_and_record(d, r.error != "" ? r.error : "could not start pi in isolated worktree")
	}
	s := find_session(r.created_id)
	if s == nil || len(s.tabs) == 0 {
		return fail_and_record(d, "the Fix Session did not open in the isolated worktree")
	}
	tab := s.active_tab

	// Mark intent "ready" now that worktree is verified and pi session opened.
	if terr := fix_wt_store_transition(d.destination, "ready", ""); terr != "" {
		log_fln("Deckhand: Fix Session worktree: intent ready transition failed: %s", terr)
	}
	wt_stale(p.cwd)
	state.version += 1
	persist.gen += 1
	window_state_changed()
	tab_term_facts_tick(time.tick_now())

	append(&atlas_fix_pending, Atlas_Fix_Pending{
		tab         = tab,
		case_id     = strings.clone(plan.case_id),
		text        = strings.clone(plan.text),
		pi_sid      = strings.clone(pi_sid),
		expect_dest = strings.clone(d.destination),
		expect_dev  = d.dest_dev,
		expect_ino  = d.dest_ino,
		deadline    = time.tick_add(time.tick_now(), ATLAS_FIX_PENDING_WAIT),
	})

	// Link Case to p.cwd as today (no loosening of atlas_case_get).
	ok, lerr, ev_id, ev_cwd := atlas_cases_set_linked_session(plan.case_id, pi_sid, p.cwd)
	if !ok do log_fln("Deckhand: Fix Session: linked_session_id not recorded: %s", lerr)
	if ev_id != "" {
		pe := &atlas_fix_pending[len(atlas_fix_pending) - 1]
		pe.evicted_id, pe.evicted_cwd = strings.clone(ev_id), strings.clone(ev_cwd)
	}
	if plan.target_kind != "tool" {
		_, _ = atlas_cases_set_target_project_map(plan.target_kind, plan.target_name, p.id, p.cwd)
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"case_id":`); json_quote(&b, plan.case_id)
	fmt.sbprintf(&b, `,"project_id":%d,"session":%d,"tab_id":%d,"pi_session_id":`, p.id, s.id, tab)
	json_quote(&b, pi_sid)
	strings.write_string(&b, `,"prompt_hash":`); json_quote(&b, d.expected_prompt_hash)
	strings.write_string(&b, `,"submits":false,"isolated":true,"worktree_path":`); json_quote(&b, d.destination)
	strings.write_string(&b, `,"branch":`); json_quote(&b, d.branch)
	strings.write_string(&b, `,"base_sha":`); json_quote(&b, d.base_sha)
	strings.write_byte(&b, '}')
	return {ok = true, created_id = s.id, data = strings.to_string(b)}
}

// Wait-free test reset helper (clears any drained state after workers finish).
@(private = "package")
fix_worktree_reset_for_test :: proc() {
	heap := runtime.heap_allocator()
	sync.lock(&fix_wt_mu)
	for a in fix_wt_active {
		delete(a.case_id, heap)
		delete(a.destination, heap)
	}
	clear(&fix_wt_active)
	delete(fix_wt_active)
	fix_wt_active = {}
	for d in fix_wt_done_q do fix_wt_done_free(d)
	clear(&fix_wt_done_q)
	delete(fix_wt_done_q)
	fix_wt_done_q = {}
	sync.unlock(&fix_wt_mu)
}
