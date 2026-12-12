package core

// Unified Instructions Core, Read-Only Native Discovery, Ancestor Symlink Safety,
// and Dedicated Reversible Adoption Backup & Restore.
//
// Canonical storage layout:
//   - <notes_root>/instructions/AGENTS.md       (Deckhand Global)
//   - <notes_root>/instructions/overrides.json  ({ "pi": "inherit"|"append"|"replace", "claude": ..., "codex": ... })
//   - <notes_root>/instructions/pi.md           (optional pi override)
//   - <notes_root>/instructions/CLAUDE.md       (optional Claude Code override — canonical uppercase)
//   - <notes_root>/instructions/codex.md        (optional Codex override)
//   - <data_dir>/adoption-backups/<adopt-id>/
//       manifest.json
//       payload/<basename>                      (original file or directory)

import "core:crypto/sha2"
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

// ---- commands ----

Instructions_Get :: struct {}

Instructions_Set :: struct {
	target:        string        `cmd:"red=bytes"`,      // "global" | "pi" | "claude" | "codex"
	mode:          string        `cmd:"omit,red=bytes"`, // "", "inherit" | "append" | "replace"
	text:          Maybe(string) `cmd:"red=bytes"`,      // full markdown content when editing file
	expected_hash: string        `cmd:"omit,red=bytes"`, // optional CAS SHA-256 hex of current file
}

Instructions_Adopt :: struct {
	source_path:      string `cmd:"red=path"`,
	target:           string `cmd:"red=bytes"`,      // "global" | "pi" | "claude" | "codex"
	mode:             string `cmd:"omit,red=bytes"`, // optional mode for harness target
	archive_source:   bool   `cmd:"omit"`,
	expected_digest:  string `cmd:"omit,red=bytes"`, // "" = dry-run preview; non-empty = execute
	cleanup_symlinks: bool   `cmd:"omit"`,
}

Adoption_List :: struct {}

Adoption_Restore :: struct {
	id:                   string `cmd:"red=bytes"`,
	remove_deckhand_copy: bool   `cmd:"omit"`,
	force_overwrite:      bool   `cmd:"omit"`,
}

// Permanently deletes one backup folder, <data_dir>/adoption-backups/<id>/ (Settings › Skills ›
// Archived › Delete permanently for a removed native skill). Local user only; not undoable.
Adoption_Purge :: struct {
	id: string `cmd:"red=bytes"`,
}

// ---- constants & test hooks ----

CUSTOMIZATION_INSTRUCTION_MAX_BYTES :: 256 * 1024
CUSTOMIZATION_HOOK_WARN_BYTES :: 6000
CUSTOMIZATION_PI_WARN_BYTES :: 16384
ADOPTION_MAX_LIST :: 200
ADOPTION_DIR_MAX_FILES :: 256

// Test override for $HOME (empty in production).
@(private = "package")
customization_home_override: string

// ---- data structures ----

Native_Instruction_File :: struct {
	harness:              string,
	account:              string,
	source_path:          string,
	filename:             string,
	bytes:                int,
	digest:               string,
	has_symlink_ancestor: bool,
	can_archive:          bool,
	read_only:            bool,
	linked_paths:         [dynamic]string,
	has_writable_link:    bool,
}

Adoption_Removed_Symlink :: struct {
	link_path: string,
	target:    string,
}

Adoption_Manifest :: struct {
	id:               string,
	kind:             string, // "instruction" | "skill" | "subagent"
	harness:          string,
	account:          string,
	source_path:      string,
	dest_path:        string,
	archived:         bool,
	backup_rel:       string,
	ts:               i64,
	restored:         bool,
	restored_ts:      i64,
	removed_symlinks: []Adoption_Removed_Symlink,
}

// ---- path, hash, & security helpers ----

@(private = "package")
customization_home_dir :: proc(allocator := context.temp_allocator) -> string {
	if customization_home_override != "" {
		return strings.clone(strings.trim_right(customization_home_override, "/"), allocator)
	}
	return strings.clone(strings.trim_right(os.get_env("HOME", context.temp_allocator), "/"), allocator)
}

@(private = "package")
customization_sha256_hex :: proc(data: string, allocator := context.temp_allocator) -> string {
	ctx: sha2.Context_256
	sha2.init_256(&ctx)
	sha2.update(&ctx, transmute([]u8)data)
	digest: [sha2.DIGEST_SIZE_256]u8
	sha2.final(&ctx, digest[:])
	return strings.clone(string(hex.encode(digest[:], context.temp_allocator)), allocator)
}

// Checks EVERY path component from $HOME (when stop_at_home is true and path is under $HOME)
// or from "/" down to `path` via lstat. Returns true if ANY component is a symlink.
// Fail-closed: returns true for empty or non-absolute paths.
@(private = "package")
path_has_symlink_ancestor :: proc(path: string, stop_at_home := true) -> bool {
	if path == "" || !strings.has_prefix(path, "/") || strings.index_byte(path, 0) >= 0 {
		return true
	}
	clean, _ := filepath.clean(path, context.temp_allocator)
	if !strings.has_prefix(clean, "/") do return true

	start_prefix := ""
	if stop_at_home {
		home := customization_home_dir(context.temp_allocator)
		if home != "" {
			if clean == home || strings.has_prefix(clean, fmt.tprintf("%s/", home)) {
				start_prefix = home
			} else if real_home := strings.trim_right(fs_real(home), "/"); real_home != "" &&
				(clean == real_home || strings.has_prefix(clean, fmt.tprintf("%s/", real_home))) {
				start_prefix = real_home
			}
		}
	}

	check_lstat :: proc(p: string) -> bool {
		sb: posix.stat_t
		cp := strings.clone_to_cstring(p, context.temp_allocator)
		return posix.lstat(cp, &sb) == .OK && posix.S_ISLNK(sb.st_mode)
	}

	if start_prefix != "" {
		if check_lstat(start_prefix) do return true
		if clean == start_prefix do return false
		rest := clean[len(start_prefix):]
		if strings.has_prefix(rest, "/") do rest = rest[1:]
		if rest == "" do return false
		cur := start_prefix
		for part in strings.split(rest, "/", context.temp_allocator) {
			if part == "" || part == "." do continue
			cur = fmt.tprintf("%s/%s", cur, part)
			if check_lstat(cur) do return true
		}
		return false
	}

	// Path outside $HOME (or stop_at_home == false): walk from "/".
	rest := strings.trim_left(clean, "/")
	if rest == "" do return false
	cur := ""
	for part in strings.split(rest, "/", context.temp_allocator) {
		if part == "" || part == "." do continue
		cur = fmt.tprintf("%s/%s", cur, part)
		if check_lstat(cur) do return true
	}
	return false
}

// Explicit guard: NEVER read or write inside <data_dir>/antigravity/profiles/.
@(private = "package")
customization_is_agy_profile_path :: proc(path: string) -> bool {
	if path == "" do return false
	dd := strings.trim_right(data_dir(context.temp_allocator), "/")
	if dd == "" do return false
	clean, _ := filepath.clean(path, context.temp_allocator)
	real := fs_real(clean)
	for base in ([2]string{dd, strings.trim_right(fs_real(dd), "/")}) {
		if base == "" do continue
		prof := fmt.tprintf("%s/antigravity/profiles", base)
		if clean == prof || strings.has_prefix(clean, fmt.tprintf("%s/", prof)) do return true
		if real != "" && (real == prof || strings.has_prefix(real, fmt.tprintf("%s/", prof))) do return true
	}
	return false
}

// Returns true iff `path` is strictly inside a known writable native harness directory
// (pi, ~/.agents, claude, codex, ~/.gemini) and NEVER inside antigravity/profiles/,
// credentials, or Deckhand-owned directories.
@(private = "package")
customization_is_writable_harness_path :: proc(path: string) -> bool {
	if path == "" || !strings.has_prefix(path, "/") || strings.index_byte(path, 0) >= 0 || customization_path_has_dotdot(path) {
		return false
	}
	if customization_is_agy_profile_path(path) || customization_is_deckhand_owned_path(path) {
		return false
	}
	if settings_credential_name(path) || settings_credential(path) {
		return false
	}
	clean, _ := filepath.clean(path, context.temp_allocator)
	under_dir :: proc(p, root: string) -> bool {
		if p == "" || root == "" do return false
		r := strings.trim_right(root, "/")
		if r == "" do return false
		return strings.has_prefix(p, fmt.tprintf("%s/", r))
	}

	home := customization_home_dir(context.temp_allocator)
	roots := make([dynamic]string, 0, 8, context.temp_allocator)
	pdir := customization_home_override != "" ? fmt.tprintf("%s/.pi/agent", home) : strings.trim_right(pi_agent_dir(), "/")
	if pdir != "" do append(&roots, pdir)
	if home != "" {
		append(&roots, fmt.tprintf("%s/.agents", home))
		append(&roots, fmt.tprintf("%s/.gemini", home))
	}
	if customization_home_override != "" {
		append(&roots, fmt.tprintf("%s/.claude", home))
		append(&roots, fmt.tprintf("%s/.codex", home))
	} else {
		for acc in claude_accounts(.Claude) {
			if acc.dir != "" do append(&roots, strings.trim_right(acc.dir, "/"))
		}
		for acc in claude_accounts(.Codex) {
			if acc.dir != "" do append(&roots, strings.trim_right(acc.dir, "/"))
		}
	}

	for root in roots {
		if under_dir(clean, root) do return true
		if rr := strings.trim_right(fs_real(root), "/"); rr != "" && under_dir(clean, rr) {
			return true
		}
	}
	return false
}

// Inspects candidate alias symlink paths for `archived_real_path` (BEFORE the source is moved).
// Splits them into verified removable symlinks (inside writable native harness dirs) and
// kept_symlinks (e.g. read-only agy ~/.gemini/* symlinks that must never be modified).
@(private = "package")
customization_prepare_alias_symlinks :: proc(
	archived_real_path: string,
	candidate_links: []string,
	allocator := context.temp_allocator,
) -> (removable: [dynamic]Adoption_Removed_Symlink, kept: [dynamic]string) {
	removable = make([dynamic]Adoption_Removed_Symlink, 0, len(candidate_links), allocator)
	kept = make([dynamic]string, 0, 2, allocator)
	real_target := strings.trim_right(archived_real_path, "/")
	if real_target == "" do return

	for lp in candidate_links {
		clean_lp, _ := filepath.clean(lp, context.temp_allocator)
		if clean_lp == "" do continue
		if customization_is_agy_profile_path(clean_lp) {
			append(&kept, strings.clone(clean_lp, allocator))
			continue
		}
		if !customization_is_writable_harness_path(clean_lp) {
			append(&kept, strings.clone(clean_lp, allocator))
			continue
		}
		if path_has_symlink_ancestor(filepath.dir(clean_lp), stop_at_home = true) {
			append(&kept, strings.clone(clean_lp, allocator))
			continue
		}
		sb: posix.stat_t
		clp := strings.clone_to_cstring(clean_lp, context.temp_allocator)
		if posix.lstat(clp, &sb) != .OK || !posix.S_ISLNK(sb.st_mode) {
			continue
		}
		if strings.trim_right(fs_real(clean_lp), "/") != real_target {
			continue
		}
		buf: [4096]u8
		n := posix.readlink(clp, raw_data(buf[:]), len(buf))
		if n <= 0 || int(n) >= len(buf) do continue
		raw_target := string(buf[:n])
		append(&removable, Adoption_Removed_Symlink{
			link_path = strings.clone(clean_lp, allocator),
			target    = strings.clone(raw_target, allocator),
		})
	}
	return
}

// Unlinks previously verified alias symlinks via lstat+unlink and returns the actually removed list.
@(private = "package")
customization_unlink_alias_symlinks :: proc(
	planned: []Adoption_Removed_Symlink,
	allocator := context.temp_allocator,
) -> [dynamic]Adoption_Removed_Symlink {
	removed := make([dynamic]Adoption_Removed_Symlink, 0, len(planned), allocator)
	for rs in planned {
		clean_lp, _ := filepath.clean(rs.link_path, context.temp_allocator)
		if !customization_is_writable_harness_path(clean_lp) do continue
		if path_has_symlink_ancestor(filepath.dir(clean_lp), stop_at_home = true) do continue
		clp := strings.clone_to_cstring(clean_lp, context.temp_allocator)
		sb: posix.stat_t
		if posix.lstat(clp, &sb) != .OK || !posix.S_ISLNK(sb.st_mode) do continue
		if posix.unlink(clp) == .OK {
			append(&removed, Adoption_Removed_Symlink{
				link_path = strings.clone(clean_lp, allocator),
				target    = strings.clone(rs.target, allocator),
			})
		}
	}
	return removed
}

// Recreates removed symlinks safely without clobbering existing files/dirs.
@(private = "package")
customization_recreate_alias_symlinks :: proc(removed: []Adoption_Removed_Symlink, force_overwrite: bool) -> int {
	restored := 0
	for rs in removed {
		if rs.link_path == "" || rs.target == "" do continue
		if !strings.has_prefix(rs.link_path, "/") || customization_path_has_dotdot(rs.link_path) do continue
		if !customization_is_writable_harness_path(rs.link_path) do continue
		if customization_is_agy_profile_path(rs.link_path) || customization_is_deckhand_owned_path(rs.link_path) do continue
		if settings_credential_name(rs.link_path) || settings_credential(rs.link_path) do continue

		parent := filepath.dir(rs.link_path)
		if path_has_symlink_ancestor(parent, stop_at_home = true) do continue

		clp := strings.clone_to_cstring(rs.link_path, context.temp_allocator)
		sb: posix.stat_t
		if posix.lstat(clp, &sb) == .OK {
			if !force_overwrite do continue
			// Even with force_overwrite, only replace an existing symlink, never clobber a real file/dir.
			if !posix.S_ISLNK(sb.st_mode) do continue
			if posix.unlink(clp) != .OK do continue
		}
		if _, perr := memory_ensure_dir_nofollow(parent); perr != "" do continue
		ctgt := strings.clone_to_cstring(rs.target, context.temp_allocator)
		if posix.symlink(ctgt, clp) == .OK {
			restored += 1
		}
	}
	return restored
}

// ---- Safety-dial-governed agent access control ----

@(private = "package")
customization_ledger_who :: proc(caller: Caller) -> string {
	return memory_is_local_user(caller) ? "user_direct" : "agent_direct"
}

@(private = "package")
customization_caller_may_mutate :: proc(caller: Caller) -> bool {
	if caller.kind == .Mod || caller.kind == .App || caller.kind == .Tab_Host || caller.kind == .None {
		return false
	}
	if caller_from_hub(caller) || caller_from_web(caller) {
		return false
	}
	return true
}

@(private = "package")
customization_gate_or_queue :: proc(
	caller: Caller,
	cmd: Command,
	summary: string,
	why: string,
) -> (res: Result, handled: bool) {
	if !customization_caller_may_mutate(caller) {
		return fail("customization mutations are only allowed for the local user or local agent"), true
	}
	if memory_is_local_user(caller) {
		return {}, false
	}
	dial := safety_dial_of(.Atlas_Skills)
	if dial == .Free {
		return {}, false
	}
	cmd_type := command_type(cmd)
	cmd_json := command_wire_json(cmd)
	sig := fmt.tprintf("cust_%s", proposal_hash_hex16({cmd_type, cmd_json}, context.temp_allocator))
	eff_why := strings.trim_space(why)
	if eff_why == "" {
		eff_why = fmt.tprintf("Requested by local agent while Atlas Skills safety dial is %s", SAFETY_DIAL_NAMES[dial])
	}
	prop_id, _, serr := pending_proposals_stage(Pending_Proposal{
		kind            = "customization",
		signature       = sig,
		summary         = summary,
		why             = eff_why,
		custom_cmd_type = cmd_type,
		custom_cmd_json = cmd_json,
	}, context.temp_allocator)
	if serr != "" {
		return fail(serr), true
	}
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"queued":true,"proposal_id":`); json_quote(&b, prop_id)
	strings.write_string(&b, `,"summary":`); json_quote(&b, summary)
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, true
}

@(private = "package")
customization_path_has_dotdot :: proc(path: string) -> bool {
	for seg in strings.split(path, "/", context.temp_allocator) {
		if seg == ".." do return true
	}
	return false
}

// Scans user-authored or adopted instruction content for NUL bytes, size cap, private keys,
// and secret-shaped tokens without blocking normal user prose or line counts.
@(private = "package")
customization_scan_user_text :: proc(text: string) -> string {
	if len(text) > CUSTOMIZATION_INSTRUCTION_MAX_BYTES {
		return fmt.tprintf("instruction text exceeds %d-byte limit", CUSTOMIZATION_INSTRUCTION_MAX_BYTES)
	}
	if strings.index_byte(text, 0) >= 0 {
		return "refused: contains NUL bytes"
	}
	up := strings.to_upper(text, context.temp_allocator)
	if strings.contains(up, "PRIVATE KEY-----") {
		return "refused: contains private key material (never store secrets in instructions)"
	}
	if redact_secrets(text) != text {
		return "refused: contains secret or credential-shaped text (never store secrets in instructions)"
	}
	return ""
}

// Bounded read for native discovery / adoption. Refuses credentials, agy profiles, and non-regular files.
// When nofollow is true, uses O_NOFOLLOW; when false (copy-only discovery/adoption of a dotfiles symlink),
// still verifies credential_fd after open.
@(private = "package")
customization_read_native_bounded :: proc(
	path: string,
	max_bytes: int,
	nofollow: bool,
	allocator := context.temp_allocator,
) -> (text: string, exists: bool, is_regular: bool, err: string) {
	if path == "" || !strings.has_prefix(path, "/") || strings.index_byte(path, 0) >= 0 || customization_path_has_dotdot(path) {
		return "", false, false, "invalid path"
	}
	if customization_is_agy_profile_path(path) {
		return "", false, false, "antigravity profile paths are refused"
	}
	if settings_credential_name(path) || settings_credential(path) {
		return "", false, false, "credential path refused"
	}

	cpath := strings.clone_to_cstring(path, context.temp_allocator)
	flags := posix.O_Flags{.NONBLOCK, .CLOEXEC}
	if nofollow do flags += {.NOFOLLOW}
	fd := posix.open(cpath, flags)
	if fd < 0 {
		e := posix.errno()
		if e == .ENOENT do return "", false, false, ""
		if e == .ELOOP do return "", true, false, "refused symlink"
		return "", false, false, fmt.tprintf("cannot open file: %s", posix.strerror(e))
	}
	defer posix.close(fd)

	st: posix.stat_t
	if posix.fstat(fd, &st) != .OK {
		return "", true, false, "cannot stat file"
	}
	if !posix.S_ISREG(st.st_mode) {
		return "", true, false, "path is not a regular file"
	}
	if credential_fd(fd, u64(st.st_dev), u64(st.st_ino)) {
		return "", true, true, "credential path refused"
	}
	if rp := fd_real_path(fd); rp != "" && customization_is_agy_profile_path(rp) {
		return "", true, true, "antigravity profile paths are refused"
	}
	if st.st_size < 0 || i64(st.st_size) > i64(max_bytes) {
		return "", true, true, fmt.tprintf("file exceeds %d-byte limit", max_bytes)
	}
	if st.st_size == 0 do return "", true, true, ""
	buf := make([]u8, int(st.st_size), allocator)
	got := 0
	for got < len(buf) {
		n := posix.read(fd, &buf[got], uint(len(buf)) - uint(got))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return "", true, true, "cannot read file"
		}
		if n == 0 do break
		got += int(n)
	}
	return string(buf[:got]), true, true, ""
}

// ---- overrides.json write helper ----

@(private = "file")
instruction_write_overrides_locked :: proc(updates: map[string]Instruction_Override_Mode) -> (ok: bool, err: string) {
	idir := rule_instructions_dir(context.temp_allocator)
	if idir == "" do return false, "notes root is not configured"
	real_dir, derr := memory_ensure_dir_nofollow(idir)
	if derr != "" do return false, derr

	opath := fmt.tprintf("%s/overrides.json", real_dir)
	return memory_write_atomic(real_dir, opath, instruction_overrides_body(updates))
}

@(private = "file")
instruction_overrides_body :: proc(updates: map[string]Instruction_Override_Mode) -> string {
	merged := instruction_read_overrides_map(context.temp_allocator)
	for k, v in updates {
		merged[k] = v
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_byte(&b, '{')
	wrote := 0
	for h in ([5]string{"pi", "claude", "codex", "agy", "copilot"}) {
		if m, found := merged[h]; found {
			if wrote > 0 do strings.write_byte(&b, ',')
			json_quote(&b, h)
			strings.write_byte(&b, ':')
			json_quote(&b, INSTRUCTION_OVERRIDE_MODE_NAMES[m])
			wrote += 1
		}
	}
	strings.write_string(&b, "}\n")

	return strings.to_string(b)
}

// ---- read-only native discovery scanner ----

@(private = "file")
customization_probe_native_file :: proc(
	out: ^[dynamic]Native_Instruction_File,
	seen: ^map[string]bool,
	harness, account, source_path: string,
	read_only: bool,
	allocator := context.temp_allocator,
) {
	if source_path == "" do return
	clean, _ := filepath.clean(source_path, context.temp_allocator)
	key := fmt.tprintf("%s\x00%s", clean, account)
	if seen^[key] do return
	seen^[key] = true

	if customization_is_agy_profile_path(clean) || settings_credential_name(clean) || settings_credential(clean) {
		return
	}
	has_sym := path_has_symlink_ancestor(clean, stop_at_home = true)
	text, exists, is_reg, rerr := customization_read_native_bounded(clean, CUSTOMIZATION_INSTRUCTION_MAX_BYTES, nofollow = false, allocator = context.temp_allocator)
	if !exists || rerr != "" || !is_reg do return

	leaf_sym := memory_is_symlink_path(clean)
	can_arch := !read_only && !has_sym && !leaf_sym
	append(out, Native_Instruction_File{
		harness              = strings.clone(harness, allocator),
		account              = strings.clone(account, allocator),
		source_path          = strings.clone(clean, allocator),
		filename             = strings.clone(filepath.base(clean), allocator),
		bytes                = len(text),
		digest               = customization_sha256_hex(text, allocator),
		has_symlink_ancestor = has_sym || leaf_sym,
		can_archive          = can_arch,
		read_only            = read_only,
	})
}

@(private = "file")
customization_dedup_native_instructions :: proc(
	raw: []Native_Instruction_File,
	allocator := context.temp_allocator,
) -> [dynamic]Native_Instruction_File {
	out := make([dynamic]Native_Instruction_File, 0, len(raw), allocator)
	real_to_idx := make(map[string]int, len(raw), context.temp_allocator)

	add_linked :: proc(dst: ^Native_Instruction_File, path: string, read_only: bool, alloc := context.temp_allocator) {
		if path == "" || path == dst.source_path do return
		for lp in dst.linked_paths {
			if lp == path do return
		}
		if dst.linked_paths == nil {
			dst.linked_paths = make([dynamic]string, 0, 2, alloc)
		}
		append(&dst.linked_paths, strings.clone(path, alloc))
		if !read_only do dst.has_writable_link = true
	}

	for nf in raw {
		rp := strings.trim_right(fs_real(nf.source_path), "/")
		if rp == "" do rp = nf.source_path
		if idx, found := real_to_idx[rp]; found {
			ex := &out[idx]
			prefer_new := false
			if ex.has_symlink_ancestor && !nf.has_symlink_ancestor {
				prefer_new = true
			} else if ex.has_symlink_ancestor == nf.has_symlink_ancestor && ex.read_only && !nf.read_only {
				prefer_new = true
			}
			if prefer_new {
				old_path := ex.source_path
				old_ro := ex.read_only
				ex.harness = nf.harness
				ex.account = nf.account
				ex.source_path = nf.source_path
				ex.filename = nf.filename
				ex.bytes = nf.bytes
				ex.digest = nf.digest
				ex.has_symlink_ancestor = nf.has_symlink_ancestor
				ex.can_archive = nf.can_archive
				ex.read_only = nf.read_only
				add_linked(ex, old_path, old_ro, allocator)
			} else {
				add_linked(ex, nf.source_path, nf.read_only, allocator)
			}
		} else {
			item := nf
			item.linked_paths = make([dynamic]string, 0, 0, allocator)
			real_to_idx[rp] = len(out)
			append(&out, item)
		}
	}
	return out
}

@(private = "file")
customization_scan_copilot_instructions_dir :: proc(
	out: ^[dynamic]Native_Instruction_File,
	seen: ^map[string]bool,
	dir, account: string,
	depth: int,
	remaining: ^int,
	allocator := context.temp_allocator,
) {
	if dir == "" || depth > 4 || remaining^ <= 0 || !os.is_dir(dir) do return
	ents, err := os.read_all_directory_by_path(dir, context.temp_allocator)
	if err != nil do return
	slice.sort_by(ents, proc(a, b: os.File_Info) -> bool {
		return a.name < b.name
	})
	for e in ents {
		if remaining^ <= 0 do break
		if e.name == "" || e.name == "." || e.name == ".." do continue
		full := fmt.tprintf("%s/%s", strings.trim_right(dir, "/"), e.name)
		if e.type == .Directory {
			customization_scan_copilot_instructions_dir(out, seen, full, account, depth + 1, remaining, allocator)
		} else if strings.has_suffix(strings.to_lower(e.name, context.temp_allocator), ".instructions.md") {
			remaining^ -= 1
			customization_probe_native_file(out, seen, "copilot", account, full, true, allocator)
		}
	}
}

@(private = "package")
customization_project_matches_target :: proc(project_cwd, target_clean, target_real: string) -> bool {
	if target_clean == "" && target_real == "" do return false
	under :: proc(cand, root: string) -> bool {
		if cand == "" || root == "" do return false
		if cand == root do return true
		return len(cand) > len(root) && strings.has_prefix(cand, root) && cand[len(root)] == '/'
	}
	strip_private :: proc(p: string) -> string {
		when ODIN_OS == .Darwin {
			if strings.has_prefix(p, "/private/var/") || p == "/private/var" ||
			   strings.has_prefix(p, "/private/tmp/") || p == "/private/tmp" ||
			   strings.has_prefix(p, "/private/etc/") || p == "/private/etc" {
				return p[len("/private"):]
			}
		}
		return p
	}
	pr := strings.trim_right(project_cwd, "/")
	if strings.contains(pr, "//") || strings.contains(pr, "/.") {
		c, _ := filepath.clean(pr, context.temp_allocator)
		pr = strings.trim_right(c, "/")
	}
	if pr == "" do return false
	pr_norm := strip_private(pr)
	if under(target_clean, pr) || under(strip_private(target_clean), pr_norm) do return true
	if target_real != "" && (under(target_real, pr) || under(strip_private(target_real), pr_norm)) do return true
	return false
}

@(private = "package")
customization_discover_native_instructions :: proc(allocator := context.temp_allocator, only_project_for_path := "") -> [dynamic]Native_Instruction_File {
	raw := make([dynamic]Native_Instruction_File, 0, 8, context.temp_allocator)
	seen := make(map[string]bool, 16, context.temp_allocator)
	home := customization_home_dir(context.temp_allocator)

	// 1. pi: <pi_agent_dir>/AGENTS.md
	pdir := customization_home_override != "" ? fmt.tprintf("%s/.pi/agent", home) : strings.trim_right(pi_agent_dir(), "/")
	if pdir != "" {
		customization_probe_native_file(&raw, &seen, "pi", "default", fmt.tprintf("%s/AGENTS.md", pdir), false, allocator)
	}

	// 2. claude: per-account <claude_dir>/CLAUDE.md
	if customization_home_override != "" {
		customization_probe_native_file(&raw, &seen, "claude", "default", fmt.tprintf("%s/.claude/CLAUDE.md", home), false, allocator)
	} else {
		for acc in claude_accounts(.Claude) {
			if acc.dir == "" do continue
			label := acc.label != "" ? acc.label : "default"
			customization_probe_native_file(&raw, &seen, "claude", label, fmt.tprintf("%s/CLAUDE.md", strings.trim_right(acc.dir, "/")), false, allocator)
		}
	}

	// 3. codex: per-account <codex_dir>/AGENTS.md and AGENTS.override.md
	if customization_home_override != "" {
		customization_probe_native_file(&raw, &seen, "codex", "default", fmt.tprintf("%s/.codex/AGENTS.md", home), false, allocator)
		customization_probe_native_file(&raw, &seen, "codex", "default", fmt.tprintf("%s/.codex/AGENTS.override.md", home), false, allocator)
	} else {
		for acc in claude_accounts(.Codex) {
			if acc.dir == "" do continue
			label := acc.label != "" ? acc.label : "default"
			d := strings.trim_right(acc.dir, "/")
			customization_probe_native_file(&raw, &seen, "codex", label, fmt.tprintf("%s/AGENTS.md", d), false, allocator)
			customization_probe_native_file(&raw, &seen, "codex", label, fmt.tprintf("%s/AGENTS.override.md", d), false, allocator)
		}
	}

	// 4. agy: ~/.gemini/AGENTS.md and ~/.gemini/GEMINI.md (NEVER <data_dir>/antigravity/profiles/)
	if home != "" {
		customization_probe_native_file(&raw, &seen, "agy", "default", fmt.tprintf("%s/.gemini/AGENTS.md", home), false, allocator)
		customization_probe_native_file(&raw, &seen, "agy", "default", fmt.tprintf("%s/.gemini/GEMINI.md", home), false, allocator)
	}

	// 5. copilot: read-only discovery of $COPILOT_HOME/copilot-instructions.md,
	//    $COPILOT_HOME/instructions/**/*.instructions.md, and registered projects'
	//    .github/copilot-instructions.md & .github/instructions/**/*.instructions.md.
	//    NEVER writes to ~/.copilot/ or $COPILOT_HOME/.
	cdir := customization_home_override != "" ? fmt.tprintf("%s/.copilot", home) : strings.trim_right(copilot_home(), "/")
	if cdir != "" {
		customization_probe_native_file(&raw, &seen, "copilot", "default", fmt.tprintf("%s/copilot-instructions.md", cdir), true, allocator)
		rem := 64
		customization_scan_copilot_instructions_dir(&raw, &seen, fmt.tprintf("%s/instructions", cdir), "default", 0, &rem, allocator)
	}
	target_clean := ""
	target_real := ""
	if only_project_for_path != "" {
		tc, _ := filepath.clean(only_project_for_path, context.temp_allocator)
		target_clean = strings.trim_right(tc, "/")
		target_real = strings.trim_right(fs_real(target_clean), "/")
	}
	for p in state.projects {
		if p.machine != 0 || p.cwd == "" do continue
		pr := strings.trim_right(p.cwd, "/")
		if only_project_for_path != "" && !customization_project_matches_target(pr, target_clean, target_real) do continue
		if show_slow_path(p.cwd) do continue
		plabel := p.name != "" ? p.name : filepath.base(pr)
		customization_probe_native_file(&raw, &seen, "copilot", plabel, fmt.tprintf("%s/.github/copilot-instructions.md", pr), true, allocator)
		rem := 64
		customization_scan_copilot_instructions_dir(&raw, &seen, fmt.tprintf("%s/.github/instructions", pr), plabel, 0, &rem, allocator)
	}

	return customization_dedup_native_instructions(raw[:], allocator)
}

// ---- adoption backup & restore helpers ----

@(private = "package")
adoption_backups_root :: proc(allocator := context.temp_allocator) -> string {
	dd := strings.trim_right(data_dir(context.temp_allocator), "/")
	if dd == "" do return ""
	return fmt.aprintf("%s/adoption-backups", dd, allocator = allocator)
}

@(private = "file")
adoption_id_ok :: proc(id: string) -> bool {
	if len(id) < 4 || len(id) > 64 do return false
	for i in 0 ..< len(id) {
		c := id[i]
		ok := (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_' || c == '-'
		if !ok do return false
	}
	return true
}

@(private = "package")
adoption_write_manifest_json :: proc(b: ^strings.Builder, m: Adoption_Manifest) {
	strings.write_string(b, `{"id":`); json_quote(b, m.id)
	strings.write_string(b, `,"kind":`); json_quote(b, m.kind)
	strings.write_string(b, `,"harness":`); json_quote(b, m.harness)
	strings.write_string(b, `,"account":`); json_quote(b, m.account)
	strings.write_string(b, `,"source_path":`); json_quote(b, m.source_path)
	strings.write_string(b, `,"dest_path":`); json_quote(b, m.dest_path)
	fmt.sbprintf(b, `,"archived":%s`, m.archived ? "true" : "false")
	strings.write_string(b, `,"backup_rel":`); json_quote(b, m.backup_rel)
	fmt.sbprintf(b, `,"ts":%d,"restored":%s,"restored_ts":%d`, m.ts, m.restored ? "true" : "false", m.restored_ts)
	if len(m.removed_symlinks) > 0 {
		strings.write_string(b, `,"removed_symlinks":[`)
		for rs, i in m.removed_symlinks {
			if i > 0 do strings.write_byte(b, ',')
			strings.write_string(b, `{"link_path":`); json_quote(b, rs.link_path)
			strings.write_string(b, `,"target":`); json_quote(b, rs.target)
			strings.write_byte(b, '}')
		}
		strings.write_byte(b, ']')
	}
	strings.write_byte(b, '}')
}

@(private = "file")
adoption_parse_manifest :: proc(raw: string, allocator := context.temp_allocator) -> (m: Adoption_Manifest, ok: bool) {
	val, perr := jg.parse_string(raw, allocator = context.temp_allocator)
	if perr != nil do return {}, false
	o, is_obj := val.(json.Object)
	if !is_obj do return {}, false
	get_s :: proc(o: json.Object, k: string, a := context.temp_allocator) -> string {
		if s, sok := o[k].(json.String); sok do return strings.clone(s, a)
		return ""
	}
	get_b :: proc(o: json.Object, k: string) -> bool {
		if v, vok := o[k].(json.Boolean); vok do return v
		return false
	}
	get_i :: proc(o: json.Object, k: string) -> i64 {
		if v, vok := o[k].(json.Integer); vok do return i64(v)
		if v, vok := o[k].(json.Float); vok do return i64(v)
		return 0
	}
	m.id = get_s(o, "id", a = allocator)
	if !adoption_id_ok(m.id) do return {}, false
	m.kind = get_s(o, "kind", a = allocator)
	m.harness = get_s(o, "harness", a = allocator)
	m.account = get_s(o, "account", a = allocator)
	m.source_path = get_s(o, "source_path", a = allocator)
	m.dest_path = get_s(o, "dest_path", a = allocator)
	m.archived = get_b(o, "archived")
	m.backup_rel = get_s(o, "backup_rel", a = allocator)
	m.ts = get_i(o, "ts")
	m.restored = get_b(o, "restored")
	m.restored_ts = get_i(o, "restored_ts")
	if arr, aok := o["removed_symlinks"].(json.Array); aok && len(arr) > 0 {
		rs_list := make([dynamic]Adoption_Removed_Symlink, 0, len(arr), allocator)
		for it in arr {
			ro, rok := it.(json.Object)
			if !rok do continue
			lp := get_s(ro, "link_path", a = allocator)
			tg := get_s(ro, "target", a = allocator)
			if lp != "" && tg != "" {
				append(&rs_list, Adoption_Removed_Symlink{link_path = lp, target = tg})
			}
		}
		m.removed_symlinks = rs_list[:]
	}
	return m, true
}

@(private = "package")
adoption_remove_recursive_nofollow :: proc(path: string, depth := 0) -> string {
	if depth > 8 do return "directory nesting too deep"
	sb: posix.stat_t
	cp := strings.clone_to_cstring(path, context.temp_allocator)
	if posix.lstat(cp, &sb) != .OK {
		if posix.errno() == .ENOENT do return ""
		return "cannot stat path for removal"
	}
	if posix.S_ISLNK(sb.st_mode) do return "refused symlink during removal"
	if !posix.S_ISDIR(sb.st_mode) {
		if posix.unlink(cp) != .OK do return "cannot unlink file"
		return ""
	}
	entries, derr := os.read_all_directory_by_path(path, context.temp_allocator)
	if derr != nil do return "cannot read directory for removal"
	if len(entries) > ADOPTION_DIR_MAX_FILES do return "directory exceeds entry limit"
	for e in entries {
		if e.name == "." || e.name == ".." do continue
		child := fmt.tprintf("%s/%s", strings.trim_right(path, "/"), e.name)
		if rerr := adoption_remove_recursive_nofollow(child, depth + 1); rerr != "" do return rerr
	}
	if posix.rmdir(cp) != .OK do return "cannot remove directory"
	return ""
}

// Moves a regular file or directory from src to dst.
// Tries atomic rename first; on EXDEV, performs a verified copy + unlink (with rollback on error).
@(private = "package")
adoption_move_path :: proc(src, dst: string) -> string {
	csrc := strings.clone_to_cstring(src, context.temp_allocator)
	cdst := strings.clone_to_cstring(dst, context.temp_allocator)
	if posix.rename(csrc, cdst) == 0 {
		return ""
	}
	if posix.errno() != .EXDEV {
		return fmt.tprintf("cannot move path: %s", posix.strerror(posix.errno()))
	}

	// Cross-device fallback for regular files.
	st: posix.stat_t
	if posix.lstat(csrc, &st) != .OK || posix.S_ISLNK(st.st_mode) {
		return "cannot cross-device move symlink or missing path"
	}
	if posix.S_ISREG(st.st_mode) {
		raw, exists, rerr := memory_read_text_nofollow(src, context.temp_allocator)
		if rerr != "" || !exists do return rerr != "" ? rerr : "source file disappeared"
		dst_dir := filepath.dir(dst)
		if wok, werr := memory_write_atomic(dst_dir, dst, raw); !wok {
			return werr
		}
		// Verify digest before unlinking source.
		copied, cexists, cerr := memory_read_text_nofollow(dst, context.temp_allocator)
		if cerr != "" || !cexists || customization_sha256_hex(copied) != customization_sha256_hex(raw) {
			_ = posix.unlink(cdst)
			return "cross-device copy verification failed"
		}
		if posix.unlink(csrc) != .OK {
			_ = posix.unlink(cdst)
			return "cannot unlink source after cross-device copy"
		}
		return ""
	}
	return "cross-device directory move not supported"
}

@(private = "file")
customization_write_native_file_json :: proc(b: ^strings.Builder, nf: Native_Instruction_File) {
	strings.write_string(b, `{"harness":`); json_quote(b, nf.harness)
	strings.write_string(b, `,"account":`); json_quote(b, nf.account)
	strings.write_string(b, `,"source_path":`); json_quote(b, nf.source_path)
	strings.write_string(b, `,"filename":`); json_quote(b, nf.filename)
	fmt.sbprintf(b, `,"bytes":%d,"digest":`, nf.bytes)
	json_quote(b, nf.digest)
	fmt.sbprintf(b, `,"has_symlink_ancestor":%s,"can_archive":%s,"read_only":%s,"linked_paths":[`,
		nf.has_symlink_ancestor ? "true" : "false",
		nf.can_archive ? "true" : "false",
		nf.read_only ? "true" : "false")
	for lp, i in nf.linked_paths {
		if i > 0 do strings.write_byte(b, ',')
		json_quote(b, lp)
	}
	strings.write_string(b, `]}`)
}

@(private = "file")
customization_target_to_file :: proc(target: string) -> (norm_target, fname: string, ok: bool) {
	t := strings.to_lower(strings.trim_space(target), context.temp_allocator)
	switch t {
	case "global":
		return "global", "AGENTS.md", true
	case "pi":
		return "pi", "pi.md", true
	case "claude":
		return "claude", "CLAUDE.md", true
	case "codex":
		return "codex", "codex.md", true
	case "agy":
		return "agy", "agy.md", true
	case "copilot":
		return "copilot", "copilot.md", true
	}
	return "", "", false
}

@(private = "file")
customization_classify_source :: proc(source_path: string, natives: []Native_Instruction_File) -> (harness, account: string) {
	clean, _ := filepath.clean(source_path, context.temp_allocator)
	for nf in natives {
		if nf.source_path == clean {
			return nf.harness, nf.account
		}
	}
	low := strings.to_lower(clean, context.temp_allocator)
	if strings.contains(low, "/.pi/") do return "pi", "default"
	if strings.contains(low, "/.claude") do return "claude", "default"
	if strings.contains(low, "/.codex") do return "codex", "default"
	if strings.contains(low, "/.gemini/") do return "agy", "default"
	if strings.contains(low, "/.copilot/") || strings.has_suffix(low, "/copilot-instructions.md") || (strings.has_suffix(low, ".instructions.md") && (copilot_path_in_home(clean) || strings.contains(low, "/.github/instructions/"))) do return "copilot", "default"
	return "custom", "default"
}

// ---- command handlers ----

instructions_get_apply :: proc(c: Instructions_Get, caller: Caller) -> (Result, bool) {
	idir := rule_instructions_dir(context.temp_allocator)
	global_path := idir != "" ? fmt.tprintf("%s/AGENTS.md", idir) : ""
	global_raw := ""
	global_exists := false
	if global_path != "" && !memory_is_symlink_path(idir) {
		raw, ex, rerr := memory_read_text_nofollow(global_path, context.temp_allocator)
		if rerr == "" && ex {
			global_raw = raw
			global_exists = true
		}
	}
	global_lines := len(rule_split_lines(global_raw, context.temp_allocator))
	global_hash := global_exists ? customization_sha256_hex(global_raw, context.temp_allocator) : ""

	natives := customization_discover_native_instructions(context.temp_allocator)

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"global":{"path":`); json_quote(&b, global_path)
	fmt.sbprintf(&b, `,"exists":%s,"text":`, global_exists ? "true" : "false")
	json_quote(&b, global_raw)
	fmt.sbprintf(&b, `,"bytes":%d,"lines":%d,"hash":`, len(global_raw), global_lines)
	json_quote(&b, global_hash)
	fmt.sbprintf(&b, `,"estimated_tokens":%d}},"harnesses":{{`, (len(global_raw) + 3) / 4)

	for h, hi in ([5]string{"pi", "claude", "codex", "agy", "copilot"}) {
		if hi > 0 do strings.write_byte(&b, ',')
		json_quote(&b, h)
		strings.write_string(&b, `:{`)

		mode := instruction_override_mode(h)
		fname := instruction_harness_filename(h)
		opath := idir != "" ? fmt.tprintf("%s/%s", idir, fname) : ""
		oraw := ""
		oexists := false
		if opath != "" && !memory_is_symlink_path(idir) {
			raw, ex, rerr := memory_read_text_nofollow(opath, context.temp_allocator)
			if rerr == "" && ex {
				oraw = raw
				oexists = true
			}
		}
		ohash := oexists ? customization_sha256_hex(oraw, context.temp_allocator) : ""

		_, eff_fmt, eff_trunc := rule_load_managed_instructions(h, context.temp_allocator)
		eff_bytes := len(eff_fmt)
		warn_cap := h == "pi" ? CUSTOMIZATION_PI_WARN_BYTES : CUSTOMIZATION_HOOK_WARN_BYTES
		hook_warn := eff_trunc || eff_bytes > warn_cap

		native_nonempty := false
		for nf in natives {
			if nf.harness == h && nf.bytes > 0 {
				native_nonempty = true
				break
			}
		}
		dup_warn := eff_bytes > 0 && native_nonempty

		strings.write_string(&b, `"mode":`); json_quote(&b, INSTRUCTION_OVERRIDE_MODE_NAMES[mode])
		strings.write_string(&b, `,"override_path":`); json_quote(&b, opath)
		fmt.sbprintf(&b, `,"override_exists":%s,"override_text":`, oexists ? "true" : "false")
		json_quote(&b, oraw)
		strings.write_string(&b, `,"override_hash":`); json_quote(&b, ohash)
		strings.write_string(&b, `,"effective_text":`); json_quote(&b, eff_fmt)
		fmt.sbprintf(&b, `,"effective_bytes":%d,"estimated_tokens":%d,"truncated":%s,"hook_cap_warning":%s,"duplicate_warning":%s,"native_files":[`,
			eff_bytes, (eff_bytes + 3) / 4,
			eff_trunc ? "true" : "false",
			hook_warn ? "true" : "false",
			dup_warn ? "true" : "false")
		nc := 0
		for nf in natives {
			if nf.harness != h do continue
			if nc > 0 do strings.write_byte(&b, ',')
			customization_write_native_file_json(&b, nf)
			nc += 1
		}
		strings.write_string(&b, `]}`)
	}

	strings.write_string(&b, `},"agy":{"read_only":false,"note":"","native_files":[`)
	ac := 0
	for nf in natives {
		if nf.harness != "agy" do continue
		if ac > 0 do strings.write_byte(&b, ',')
		customization_write_native_file_json(&b, nf)
		ac += 1
	}
	strings.write_string(&b, `]}}`)
	return {ok = true, data = strings.to_string(b)}, false
}

instructions_set_apply :: proc(c: Instructions_Set, caller: Caller) -> (Result, bool) {
	if !customization_caller_may_mutate(caller) {
		return fail("only the local user or local agent can modify Deckhand instructions"), false
	}
	target, fname, tok := customization_target_to_file(c.target)
	if !tok {
		return fail("target must be global, pi, claude, codex, agy, or copilot"), false
	}

	mode_str := strings.trim_space(c.mode)
	new_mode: Instruction_Override_Mode
	has_mode := false
	if mode_str != "" {
		if target == "global" {
			return fail("mode is only valid for harness targets (pi, claude, codex, agy, copilot)"), false
		}
		mok: bool
		new_mode, mok = instruction_parse_mode(mode_str)
		if !mok {
			return fail("mode must be inherit, append, or replace"), false
		}
		has_mode = true
	}

	new_text, has_text := c.text.?
	if !has_text && !has_mode {
		return fail("at least one of mode or text is required"), false
	}
	if has_text {
		if serr := customization_scan_user_text(new_text); serr != "" {
			return fail(serr), false
		}
	}

	if !memory_is_local_user(caller) {
		qsum := has_mode && has_text ? fmt.tprintf("Update %s instructions (%s, %d bytes)", target, mode_str, len(new_text)) : (has_mode ? fmt.tprintf("Set %s instructions mode to %s", target, mode_str) : fmt.tprintf("Update %s instructions (%d bytes)", target, len(new_text)))
		if qres, handled := customization_gate_or_queue(caller, c, qsum, ""); handled {
			return qres, false
		}
	}

	idir_raw := rule_instructions_dir(context.temp_allocator)
	if idir_raw == "" do return fail("notes root is not configured"), false
	if memory_is_symlink_path(idir_raw) do return fail("instructions directory is a symlink"), false

	sync.lock(&rules_mu)
	defer sync.unlock(&rules_mu)

	real_dir, derr := memory_ensure_dir_nofollow(idir_raw)
	if derr != "" do return fail(derr), false

	abs_path := fmt.tprintf("%s/%s", real_dir, fname)
	if memory_is_symlink_path(abs_path) do return fail("target instruction file is a symlink"), false
	if settings_credential_name(abs_path) do return fail("credential path refused"), false

	prev_raw, prev_exists, rerr := memory_read_text_nofollow(abs_path, context.temp_allocator)
	if rerr != "" do return fail(rerr), false

	if c.expected_hash != "" {
		cur_hash := prev_exists ? customization_sha256_hex(prev_raw, context.temp_allocator) : ""
		if cur_hash != c.expected_hash {
			return fail("instruction file changed on disk (expected_hash mismatch)"), false
		}
	}

	change_id: u64 = 0
	final_raw := prev_raw
	final_exists := prev_exists
	if has_text {
		rel_key := fmt.tprintf("global/%s", fname)
		who := customization_ledger_who(caller)
		summary := fmt.tprintf("%s edited %s (%d bytes)", who == "user_direct" ? "user" : "agent", rel_key, len(new_text))
		why_txt := who == "user_direct" ? "user edited instruction" : "agent edited instruction"
		cid, cerr := rule_commit_file_and_ledger(real_dir, abs_path, rel_key, new_text, prev_raw, prev_exists, who, why_txt, summary)
		if cerr != "" do return fail(cerr), false
		change_id = cid
		final_raw = new_text
		final_exists = true
	}

	if has_mode {
		updates := make(map[string]Instruction_Override_Mode, 2, context.temp_allocator)
		updates[target] = new_mode
		if wok, werr := instruction_write_overrides_locked(updates); !wok {
			return fail(werr), false
		}
	}

	eff_mode := target == "global" ? "" : INSTRUCTION_OVERRIDE_MODE_NAMES[instruction_override_mode(target)]
	final_hash := final_exists ? customization_sha256_hex(final_raw, context.temp_allocator) : ""

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"target":`); json_quote(&b, target)
	strings.write_string(&b, `,"file":`); json_quote(&b, fname)
	strings.write_string(&b, `,"path":`); json_quote(&b, abs_path)
	strings.write_string(&b, `,"mode":`); json_quote(&b, eff_mode)
	strings.write_string(&b, `,"hash":`); json_quote(&b, final_hash)
	fmt.sbprintf(&b, `,"bytes":%d,"change_id":%d}}`, len(final_raw), change_id)
	return {ok = true, data = strings.to_string(b)}, false
}

// Returns true if `path` (or its canonical realpath) lies inside Deckhand's own
// <notes_root> or <data_dir>, preventing instructions_adopt from moving/adopting
// Deckhand's own managed files or backups.
@(private = "package")
customization_is_deckhand_owned_path :: proc(path: string) -> bool {
	under :: proc(cand, root: string) -> bool {
		if cand == "" || root == "" do return false
		c := strings.trim_right(cand, "/")
		r := strings.trim_right(root, "/")
		if c == "" || r == "" do return false
		if c == r do return true
		return strings.has_prefix(c, fmt.tprintf("%s/", r))
	}
	clean, _ := filepath.clean(path, context.temp_allocator)
	real_p := fs_real(clean)

	roots := [3]string{
		memory_notes_root_dir(context.temp_allocator),
		data_dir(context.temp_allocator),
		home_root,
	}
	for root in roots {
		if root == "" do continue
		if under(clean, root) || (real_p != "" && under(real_p, root)) do return true
		if rr := fs_real(root); rr != "" {
			if under(clean, rr) || (real_p != "" && under(real_p, rr)) do return true
		}
	}
	return false
}

instructions_adopt_apply :: proc(c: Instructions_Adopt, caller: Caller) -> (Result, bool) {
	if !customization_caller_may_mutate(caller) {
		return fail("only the local user or local agent can adopt native instructions"), false
	}
	target, fname, tok := customization_target_to_file(c.target)
	if !tok {
		return fail("target must be global, pi, claude, codex, agy, or copilot"), false
	}

	mode_str := strings.trim_space(c.mode)
	new_mode: Instruction_Override_Mode
	has_mode := false
	if mode_str != "" {
		if target == "global" {
			return fail("mode is only valid for harness targets (pi, claude, codex, agy, copilot)"), false
		}
		mok: bool
		new_mode, mok = instruction_parse_mode(mode_str)
		if !mok {
			return fail("mode must be inherit, append, or replace"), false
		}
		has_mode = true
	}

	src_raw_path := strings.trim_space(c.source_path)
	if src_raw_path == "" || !strings.has_prefix(src_raw_path, "/") || strings.index_byte(src_raw_path, 0) >= 0 || customization_path_has_dotdot(src_raw_path) {
		return fail("source_path must be a clean absolute path"), false
	}
	src_path, _ := filepath.clean(src_raw_path, context.temp_allocator)
	if customization_is_agy_profile_path(src_path) {
		return fail("antigravity profile paths are refused"), false
	}
	if settings_credential_name(src_path) || settings_credential(src_path) {
		return fail("credential path refused"), false
	}
	if customization_is_deckhand_owned_path(src_path) {
		return fail("cannot adopt a file inside Deckhand's own notes or data directory"), false
	}

	has_sym_anc := path_has_symlink_ancestor(src_path, stop_at_home = true)
	leaf_sym := memory_is_symlink_path(src_path)
	any_sym := has_sym_anc || leaf_sym

	src_text, src_exists, src_is_reg, rerr := customization_read_native_bounded(src_path, CUSTOMIZATION_INSTRUCTION_MAX_BYTES, nofollow = false, allocator = context.temp_allocator)
	if rerr != "" do return fail(rerr), false
	if !src_exists do return fail("source_path does not exist"), false
	if !src_is_reg do return fail("source_path must be a regular file"), false

	if serr := customization_scan_user_text(src_text); serr != "" {
		return fail(serr), false
	}
	digest := customization_sha256_hex(src_text, context.temp_allocator)

	natives := customization_discover_native_instructions(context.temp_allocator, only_project_for_path = src_path)
	harness_lbl, account_lbl := customization_classify_source(src_path, natives[:])
	src_read_only := harness_lbl == "copilot" || copilot_path_in_home(src_path)
	for nf in natives {
		if nf.source_path == src_path && nf.read_only {
			src_read_only = true
			break
		}
	}
	can_archive := !any_sym && !src_read_only

	idir_raw := rule_instructions_dir(context.temp_allocator)
	if idir_raw == "" do return fail("notes root is not configured"), false
	if memory_is_symlink_path(idir_raw) do return fail("instructions directory is a symlink"), false
	dest_preview := fmt.tprintf("%s/%s", idir_raw, fname)

	// Dry-run preview when expected_digest == "".
	if strings.trim_space(c.expected_digest) == "" {
		prev_raw, prev_exists, _ := memory_read_text_nofollow(dest_preview, context.temp_allocator)
		conflict := prev_exists && strings.trim_space(prev_raw) != ""
		b := strings.builder_make(context.temp_allocator)
		strings.write_string(&b, `{"dry_run":true,"source_path":`); json_quote(&b, src_path)
		strings.write_string(&b, `,"target":`); json_quote(&b, target)
		strings.write_string(&b, `,"dest_path":`); json_quote(&b, dest_preview)
		strings.write_string(&b, `,"harness":`); json_quote(&b, harness_lbl)
		strings.write_string(&b, `,"account":`); json_quote(&b, account_lbl)
		strings.write_string(&b, `,"digest":`); json_quote(&b, digest)
		fmt.sbprintf(&b, `,"bytes":%d,"conflict":%s,"has_symlink_ancestor":%s,"can_archive":%s}}`,
			len(src_text),
			conflict ? "true" : "false",
			any_sym ? "true" : "false",
			can_archive ? "true" : "false")
		return {ok = true, data = strings.to_string(b)}, false
	}

	// Execute adoption.
	if strings.trim_space(c.expected_digest) != digest {
		return fail("source file changed since preview (expected_digest mismatch)"), false
	}
	if c.archive_source {
		if src_read_only {
			return fail("cannot archive read-only native instruction file; copy-only adoption is allowed"), false
		}
		if any_sym {
			return fail("cannot archive source inside a symlinked path; copy-only adoption is allowed"), false
		}
		// Re-verify source with O_NOFOLLOW before archiving.
		_, ex2, reg2, err2 := customization_read_native_bounded(src_path, CUSTOMIZATION_INSTRUCTION_MAX_BYTES, nofollow = true, allocator = context.temp_allocator)
		if err2 != "" || !ex2 || !reg2 {
			return fail("source_path is not a regular non-symlink file"), false
		}
	}

	if !memory_is_local_user(caller) {
		qsum := fmt.tprintf("Adopt native %s (%s) into Deckhand %s%s", filepath.base(src_path), harness_lbl, target, c.archive_source ? " (archive native copy)" : "")
		if qres, handled := customization_gate_or_queue(caller, c, qsum, ""); handled {
			return qres, false
		}
	}

	sync.lock(&rules_mu)
	defer sync.unlock(&rules_mu)

	real_dir, derr := memory_ensure_dir_nofollow(idir_raw)
	if derr != "" do return fail(derr), false

	dest_path := fmt.tprintf("%s/%s", real_dir, fname)
	if memory_is_symlink_path(dest_path) do return fail("target instruction file is a symlink"), false
	if settings_credential_name(dest_path) do return fail("credential path refused"), false

	prev_raw, prev_exists, perr := memory_read_text_nofollow(dest_path, context.temp_allocator)
	if perr != "" do return fail(perr), false

	// Collect alias symlinks BEFORE moving src_path so realpath resolution succeeds.
	real_src := strings.trim_right(fs_real(src_path), "/")
	planned_symlinks: [dynamic]Adoption_Removed_Symlink
	kept_symlinks: [dynamic]string
	if c.archive_source && c.cleanup_symlinks && real_src != "" {
		cand_links := make([dynamic]string, 0, 4, context.temp_allocator)
		for nf in natives {
			nf_real := strings.trim_right(fs_real(nf.source_path), "/")
			if nf.source_path == src_path || (nf_real != "" && nf_real == real_src) {
				if nf.source_path != src_path {
					append(&cand_links, nf.source_path)
				}
				for lp in nf.linked_paths {
					append(&cand_links, lp)
				}
			}
		}
		planned_symlinks, kept_symlinks = customization_prepare_alias_symlinks(real_src, cand_links[:], context.temp_allocator)
	}

	draft, begin_err := ledger_begin_admission()
	admitting := true
	defer if admitting do ledger_end_admission()
	if begin_err != "" do return fail(begin_err), false
	if c.archive_source {
		if why := ledger_write_refusal(&draft, "", real_src); why != "" do return fail(why), false
	}
	rel_key := fmt.tprintf("global/%s", fname)
	summary := fmt.tprintf("adopted %s into %s", filepath.base(src_path), rel_key)
	plan, plan_err := ledger_plan_files(&draft, []Ledger_File_Edit{{
		root = real_dir, before = prev_raw, after = src_text, exists = prev_exists,
		baseline_why = "initial pre-write instruction snapshot",
		item = {id = fmt.tprintf("rule:%s", rel_key), kind = .Prompt, path = dest_path,
		        who = customization_ledger_who(caller), why = fmt.tprintf("adopted from %s", src_path), diff_summary = summary},
	}})
	if plan_err != "" do return fail(plan_err), false

	// When archiving, move source into backup + write manifest BEFORE committing the
	// Deckhand copy / overrides.json, so a failed archive never leaves partial state,
	// and a failed Deckhand commit cleanly rolls back the archive.
	adopt_id := ""
	archived := false
	backup_entry_dir := ""
	backup_dst := ""
	removed_symlinks: [dynamic]Adoption_Removed_Symlink
	if c.archive_source {
		backups_root := adoption_backups_root(context.temp_allocator)
		if backups_root == "" {
			return fail("data directory is not available for adoption backup"), false
		}
		real_broot, berr := memory_ensure_dir_nofollow(backups_root)
		if berr != "" do return fail(berr), false

		adopt_id = rule_gen_id("adopt", context.temp_allocator)
		backup_entry_dir = fmt.tprintf("%s/%s", real_broot, adopt_id)
		payload_dir := fmt.tprintf("%s/payload", backup_entry_dir)
		if _, perr2 := memory_ensure_dir_nofollow(payload_dir); perr2 != "" {
			return fail(perr2), false
		}
		base := filepath.base(src_path)
		backup_dst = fmt.tprintf("%s/%s", payload_dir, base)
		if merr := adoption_move_path(src_path, backup_dst); merr != "" {
			_ = adoption_remove_recursive_nofollow(backup_entry_dir)
			return fail(merr), false
		}
		if c.cleanup_symlinks && len(planned_symlinks) > 0 {
			removed_symlinks = customization_unlink_alias_symlinks(planned_symlinks[:], context.temp_allocator)
		}
		now := time.now()._nsec / 1_000_000_000
		manifest := Adoption_Manifest{
			id               = adopt_id,
			kind             = "instruction",
			harness          = harness_lbl,
			account          = account_lbl,
			source_path      = src_path,
			dest_path        = dest_path,
			archived         = true,
			backup_rel       = fmt.tprintf("payload/%s", base),
			ts               = now,
			restored         = false,
			restored_ts      = 0,
			removed_symlinks = removed_symlinks[:],
		}
		mb := strings.builder_make(context.temp_allocator)
		adoption_write_manifest_json(&mb, manifest)
		strings.write_byte(&mb, '\n')
		mpath := fmt.tprintf("%s/manifest.json", backup_entry_dir)
		if mok, merr2 := memory_write_atomic(backup_entry_dir, mpath, strings.to_string(mb)); !mok {
			_ = adoption_move_path(backup_dst, src_path)
			_ = customization_recreate_alias_symlinks(removed_symlinks[:], false)
			_ = adoption_remove_recursive_nofollow(backup_entry_dir)
			return fail(merr2), false
		}
		archived = true
	}

	// Stage the optional override only after admission. A failed edit can
	// roll back this exact installation, never a later external save.
	override, installed: Ledger_Target
	old_mode, cerr: string
	if has_mode {
		path := fmt.tprintf("%s/overrides.json", real_dir)
		override, cerr = ledger_capture_target(path)
		if cerr == "" do old_mode, _, cerr = memory_read_text_nofollow(path)
		if cerr == "" {
			updates := make(map[string]Instruction_Override_Mode, 2, context.temp_allocator)
			updates[target] = new_mode
			installed, cerr = ledger_install(override, instruction_overrides_body(updates))
		}
	}
	if cerr == "" do cerr = ledger_execute_files(plan)
	if cerr != "" {
		if installed.path != "" && ledger_rollback(installed, override, old_mode) != "" do cerr = fmt.tprintf("%s; cannot restore override", cerr)
		if archived && !os.exists(src_path) && !memory_is_symlink_path(src_path) && adoption_move_path(backup_dst, src_path) == "" {
			_ = customization_recreate_alias_symlinks(removed_symlinks[:], false)
			_ = adoption_remove_recursive_nofollow(backup_entry_dir)
		}
		return fail(cerr), false
	}
	ledger_end_admission()
	admitting = false
	memory_sync_trigger()
	cid := plan.edit.entries[0].change_id

	eff_mode := target == "global" ? "" : INSTRUCTION_OVERRIDE_MODE_NAMES[instruction_override_mode(target)]
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"dry_run":false,"adopt_id":`); json_quote(&b, adopt_id)
	strings.write_string(&b, `,"source_path":`); json_quote(&b, src_path)
	strings.write_string(&b, `,"dest_path":`); json_quote(&b, dest_path)
	strings.write_string(&b, `,"target":`); json_quote(&b, target)
	strings.write_string(&b, `,"mode":`); json_quote(&b, eff_mode)
	strings.write_string(&b, `,"digest":`); json_quote(&b, digest)
	fmt.sbprintf(&b, `,"archived":%s,"change_id":%d`, archived ? "true" : "false", cid)
	if len(removed_symlinks) > 0 {
		strings.write_string(&b, `,"removed_symlinks":[`)
		for rs, i in removed_symlinks {
			if i > 0 do strings.write_byte(&b, ',')
			json_quote(&b, rs.link_path)
		}
		strings.write_byte(&b, ']')
	}
	if len(kept_symlinks) > 0 {
		strings.write_string(&b, `,"kept_symlinks":[`)
		for kp, i in kept_symlinks {
			if i > 0 do strings.write_byte(&b, ',')
			json_quote(&b, kp)
		}
		strings.write_byte(&b, ']')
	}
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, false
}

adoption_list_apply :: proc(c: Adoption_List, caller: Caller) -> (Result, bool) {
	broot := adoption_backups_root(context.temp_allocator)
	manifests := make([dynamic]Adoption_Manifest, 0, 8, context.temp_allocator)
	if broot != "" && os.is_dir(broot) && !memory_is_symlink_path(broot) {
		if entries, derr := os.read_all_directory_by_path(broot, context.temp_allocator); derr == nil {
			for e in entries {
				if len(manifests) >= ADOPTION_MAX_LIST do break
				if !adoption_id_ok(e.name) do continue
				edir := fmt.tprintf("%s/%s", broot, e.name)
				if memory_is_symlink_path(edir) || !os.is_dir(edir) do continue
				mpath := fmt.tprintf("%s/manifest.json", edir)
				raw, exists, rerr := memory_read_text_nofollow(mpath, context.temp_allocator)
				if rerr != "" || !exists do continue
				if m, mok := adoption_parse_manifest(raw, context.temp_allocator); mok {
					append(&manifests, m)
				}
			}
		}
	}
	slice.sort_by(manifests[:], proc(a, b: Adoption_Manifest) -> bool {
		if a.ts != b.ts do return a.ts > b.ts
		return a.id > b.id
	})

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"adoptions":[`)
	for m, i in manifests {
		if i > 0 do strings.write_byte(&b, ',')
		adoption_write_manifest_json(&b, m)
	}
	strings.write_string(&b, `]}`)
	return {ok = true, data = strings.to_string(b)}, false
}

adoption_purge_apply :: proc(c: Adoption_Purge, caller: Caller) -> (Result, bool) {
	if !memory_is_local_user(caller) {
		return fail("only the local user can permanently delete an adoption backup"), false
	}
	id := strings.trim_space(c.id)
	if !adoption_id_ok(id) {
		return fail("invalid adoption id"), false
	}
	broot := adoption_backups_root(context.temp_allocator)
	if broot == "" || memory_is_symlink_path(broot) {
		return fail("adoption backups directory is not available"), false
	}
	real_broot := strings.trim_right(fs_real(broot), "/")
	if real_broot == "" || !os.is_dir(real_broot) do return fail("adoption backup not found"), false
	entry_dir := fmt.tprintf("%s/%s", real_broot, id)
	if memory_is_symlink_path(entry_dir) do return fail("refused symlink in adoption backups"), false
	if !os.is_dir(entry_dir) do return fail("adoption backup not found"), false
	if strings.trim_right(fs_real(entry_dir), "/") != entry_dir do return fail("adoption backup is outside the backups directory"), false

	d, err := ledger_begin_admission()
	defer ledger_end_admission()
	if err != "" do return fail(err), false
	if why := ledger_write_refusal(&d, "", entry_dir); why != "" do return fail(why), false

	// Out of adoption_list in one rename (a dot name is never an id), then removed without
	// following symlinks out of the backups folder.
	trash := fmt.tprintf("%s/.purge-%s", real_broot, id)
	purge_sweep_leftovers(real_broot) // an earlier purge's leftovers (this id's too)
	if merr := adoption_move_path(entry_dir, trash); merr != "" do return fail(merr), false
	purge_remove_tree_nofollow(real_broot, trash)
	if os.exists(trash) || memory_is_symlink_path(trash) {
		return fail(fmt.tprintf("adoption backup %s was deleted and is out of the list, but some of its files could not be removed: %s (the next permanent delete tries again)", id, trash)), false
	}
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"ok":true,"id":`); json_quote(&b, id)
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, false
}

// Resolve the optional Deckhand copy once, before moving the source. The
// same validated path and id drive both admission and removal.
@(private = "file")
adoption_copy_target :: proc(m: Adoption_Manifest) -> Ledger_Record_Item {
	nroot := memory_notes_root_dir(context.temp_allocator)
	if nroot == "" || m.dest_path == "" || memory_is_symlink_path(m.dest_path) || customization_path_has_dotdot(m.dest_path) do return {}
	path, _ := filepath.clean(m.dest_path, context.temp_allocator)
	root := strings.trim_right(fs_real(nroot), "/")
	base := filepath.base(path)
	parent := filepath.dir(path)
	if parent == fmt.tprintf("%s/skills", root) || parent == fmt.tprintf("%s/skills", nroot) {
		if !skill_name_ok(base) do return {}
		return {id = fmt.tprintf("skill:%s", base), kind = .Skill, path = path,
		        why = fmt.tprintf("removed Deckhand skill copy on restore of %s", m.id), diff_summary = fmt.tprintf("removed skills/%s on adoption restore", base)}
	}
	if m.kind != "subagent" {
		if parent != fmt.tprintf("%s/instructions", root) && parent != fmt.tprintf("%s/instructions", nroot) do return {}
		if base != "AGENTS.md" && base != "pi.md" && base != "CLAUDE.md" && base != "codex.md" && base != "agy.md" && base != "copilot.md" do return {}
		return {id = fmt.tprintf("rule:global/%s", base), kind = .Prompt, path = path,
		        why = fmt.tprintf("removed Deckhand copy on restore of %s", m.id), diff_summary = fmt.tprintf("removed global/%s on adoption restore", base)}
	}
	if !strings.has_suffix(base, ".md") || path_has_symlink_ancestor(path, stop_at_home = false) do return {}
	slug := strings.trim_suffix(base, ".md")
	if !subagent_slug_valid(slug) do return {}
	if parent == fmt.tprintf("%s/instructions/agents", root) || parent == fmt.tprintf("%s/instructions/agents", nroot) {
		return {id = fmt.tprintf("rule:agents/%s.md", slug), kind = .Prompt, path = path,
		        why = fmt.tprintf("removed Deckhand subagent copy on restore of %s", m.id), diff_summary = fmt.tprintf("removed agents/%s.md on adoption restore", slug)}
	}
	project := filepath.dir(filepath.dir(parent))
	if id, real, ok := subagent_resolve_registered_project(project, context.temp_allocator); ok && path == fmt.tprintf("%s/.deckhand/agents/%s.md", real, slug) {
		return {id = fmt.tprintf("rule:project:%d/agents/%s.md", id, slug), kind = .Prompt, path = path,
		        why = fmt.tprintf("removed project Deckhand subagent copy on restore of %s", m.id), diff_summary = fmt.tprintf("removed project:%d/agents/%s.md on adoption restore", id, slug)}
	}
	return {}
}

adoption_restore_apply :: proc(c: Adoption_Restore, caller: Caller) -> (Result, bool) {
	if !memory_is_local_user(caller) {
		return fail("only the local user can restore an adopted item"), false
	}
	id := strings.trim_space(c.id)
	if !adoption_id_ok(id) {
		return fail("invalid adoption id"), false
	}

	broot := adoption_backups_root(context.temp_allocator)
	if broot == "" || memory_is_symlink_path(broot) {
		return fail("adoption backups directory is not available"), false
	}
	entry_dir := fmt.tprintf("%s/%s", broot, id)
	if memory_is_symlink_path(entry_dir) || !os.is_dir(entry_dir) {
		return fail("adoption backup not found"), false
	}
	mpath := fmt.tprintf("%s/manifest.json", entry_dir)
	raw, exists, rerr := memory_read_text_nofollow(mpath, context.temp_allocator)
	if rerr != "" || !exists {
		return fail("adoption manifest not found"), false
	}
	m, mok := adoption_parse_manifest(raw, context.temp_allocator)
	if !mok {
		return fail("invalid adoption manifest"), false
	}
	symlink_only := m.backup_rel == "" && len(m.removed_symlinks) > 0
	if !m.archived || (m.backup_rel == "" && !symlink_only) {
		return fail("adoption has no archived payload to restore"), false
	}
	if m.restored {
		return fail("adoption was already restored"), false
	}
	if !symlink_only && (customization_path_has_dotdot(m.backup_rel) || strings.has_prefix(m.backup_rel, "/")) {
		return fail("invalid backup_rel in manifest"), false
	}
	if m.source_path == "" || !strings.has_prefix(m.source_path, "/") || customization_path_has_dotdot(m.source_path) {
		return fail("invalid source_path in manifest"), false
	}
	if customization_is_agy_profile_path(m.source_path) || settings_credential_name(m.source_path) || settings_credential(m.source_path) {
		return fail("refused restore to credential or agy profile path"), false
	}

	src_parent := filepath.dir(m.source_path)
	if path_has_symlink_ancestor(src_parent, stop_at_home = true) {
		return fail("refused restore into a symlinked parent directory"), false
	}

	// Detect restoring a Deckhand skill directory under <notes_root>/skills/<slug> BEFORE
	// occupancy checks so skills_mu protects the entire check -> backup -> move -> resync flow.
	clean_src, _ := filepath.clean(m.source_path, context.temp_allocator)
	clean_src = strings.trim_right(clean_src, "/")
	is_deckhand_skill_restore := false
	restored_skill_slug := ""
	if !symlink_only {
		nroot := memory_notes_root_dir(context.temp_allocator)
		if nroot != "" && !customization_path_has_dotdot(clean_src) {
			real_nroot := strings.trim_right(fs_real(nroot), "/")
			raw_nroot := strings.trim_right(nroot, "/")
			skill_prefix := fmt.tprintf("%s/skills/", real_nroot)
			raw_skill_prefix := fmt.tprintf("%s/skills/", raw_nroot)
			in_skills := (real_nroot != "" && strings.has_prefix(clean_src, skill_prefix)) || strings.has_prefix(clean_src, raw_skill_prefix)
			if in_skills {
				cand_slug := filepath.base(clean_src)
				parent_dir := strings.trim_right(filepath.dir(clean_src), "/")
				parent_matches := (real_nroot != "" && parent_dir == fmt.tprintf("%s/skills", real_nroot)) ||
					parent_dir == fmt.tprintf("%s/skills", raw_nroot)
				if parent_matches && skill_name_ok(cand_slug) {
					is_deckhand_skill_restore = true
					restored_skill_slug = cand_slug
				}
			}
		}
	}

	copy_target: Ledger_Record_Item
	if c.remove_deckhand_copy do copy_target = adoption_copy_target(m)
	if copy_target.id != "" && copy_target.kind == .Prompt {
		sync.lock(&rules_mu)
	}
	defer if copy_target.id != "" && copy_target.kind == .Prompt do sync.unlock(&rules_mu)
	if is_deckhand_skill_restore || copy_target.kind == .Skill do sync.lock(&skills_mu)
	defer if is_deckhand_skill_restore || copy_target.kind == .Skill do sync.unlock(&skills_mu)

	d, begin_err := ledger_begin_admission()
	admitting := true
	defer if admitting do ledger_end_admission()
	if begin_err != "" do return fail(begin_err), false
	for path in ([2]string{entry_dir, clean_src}) {
		if why := ledger_write_refusal(&d, "", fs_real_resolve(path)); why != "" do return fail(why), false
	}
	retrack: Ledger_Record_Plan
	if is_deckhand_skill_restore {
		payload_md := fmt.tprintf("%s/%s/SKILL.md", entry_dir, m.backup_rel)
		text, found, err := memory_read_text_nofollow(payload_md)
		if err != "" do return fail(err), false
		if found {
			retrack, err = ledger_plan_batch(&d, []Ledger_Record_Item{{
				id = fmt.tprintf("skill:%s", restored_skill_slug), kind = .Skill, path = fmt.tprintf("%s/SKILL.md", clean_src),
				who = "user_direct", why = fmt.tprintf("restored removed skill from backup %s", m.id),
				diff_summary = fmt.tprintf("restored skills/%s from backup", restored_skill_slug),
			}}, []string{text})
			if err != "" do return fail(err), false
		}
	}
	drop: Ledger_Drop
	if copy_target.id != "" {
		drop, begin_err = ledger_plan_drop(&d, copy_target.id, copy_target.kind, copy_target.path, copy_target.why, copy_target.diff_summary)
		if begin_err != "" do return fail(begin_err), false
	}

	restored_symlinks := 0
	if symlink_only {
		csrc := strings.clone_to_cstring(m.source_path, context.temp_allocator)
		sst: posix.stat_t
		if posix.lstat(csrc, &sst) == .OK {
			if !c.force_overwrite {
				return fail("a file or directory already exists at source_path; pass force_overwrite=true to overwrite"), false
			}
			if !posix.S_ISLNK(sst.st_mode) {
				return fail("refused to overwrite non-symlink at source_path"), false
			}
		}
		restored_symlinks = customization_recreate_alias_symlinks(m.removed_symlinks, c.force_overwrite)
		if restored_symlinks == 0 {
			return fail("could not restore removed symlink"), false
		}
	} else {
		payload_path := fmt.tprintf("%s/%s", entry_dir, m.backup_rel)
		pst: posix.stat_t
		cpayload := strings.clone_to_cstring(payload_path, context.temp_allocator)
		if posix.lstat(cpayload, &pst) != .OK || posix.S_ISLNK(pst.st_mode) {
			return fail("adoption backup payload is missing or invalid"), false
		}

		// Non-clobber guard: refuse to overwrite an existing file or directory at source_path unless force_overwrite is true.
		// For Deckhand skills, refuse overwriting a locked skill and reversibly back up an unlocked displaced skill
		// instead of permanently deleting it.
		csrc := strings.clone_to_cstring(m.source_path, context.temp_allocator)
		sst: posix.stat_t
		src_occupied := posix.lstat(csrc, &sst) == .OK
		prev_sibling := ""
		displaced_entry_dir := ""
		displaced_dst := ""
		displaced_id := ""
		if src_occupied {
			if !c.force_overwrite {
				return fail("a file or directory already exists at source_path; pass force_overwrite=true to overwrite"), false
			}
			if posix.S_ISLNK(sst.st_mode) {
				return fail("refused to overwrite symlink at source_path"), false
			}
			if is_deckhand_skill_restore {
				occ_md := fmt.tprintf("%s/SKILL.md", clean_src)
				if !memory_is_symlink_path(occ_md) {
					occ_raw, occ_exists, occ_err := memory_read_text_nofollow(occ_md, context.temp_allocator)
					if occ_err != "" {
						return fail(occ_err), false
					}
					if occ_exists {
						if occ_meta, _, fm_ok, _ := skill_parse_frontmatter(occ_raw, context.temp_allocator); fm_ok {
							if occ_meta.locked {
								return fail("existing skill at destination is locked; unlock it before overwriting"), false
							}
						} else if skill_raw_frontmatter_is_locked(occ_raw) {
							return fail("existing skill at destination is locked; unlock it before overwriting"), false
						}
					}
				}
				real_broot, berr := memory_ensure_dir_nofollow(broot)
				if berr != "" {
					return fail(berr), false
				}
				displaced_id = rule_gen_id("rm", context.temp_allocator)
				displaced_entry_dir = fmt.tprintf("%s/%s", real_broot, displaced_id)
				displaced_payload_dir := fmt.tprintf("%s/payload", displaced_entry_dir)
				if _, perr := memory_ensure_dir_nofollow(displaced_payload_dir); perr != "" {
					return fail(perr), false
				}
				displaced_dst = fmt.tprintf("%s/%s", displaced_payload_dir, restored_skill_slug)
				if serr2 := adoption_move_path(m.source_path, displaced_dst); serr2 != "" {
					_ = adoption_remove_recursive_nofollow(displaced_entry_dir)
					return fail(serr2), false
				}
			} else {
				prev_sibling = fmt.tprintf("%s.deckhand-restore-prev-%d", m.source_path, time.now()._nsec)
				if serr2 := adoption_move_path(m.source_path, prev_sibling); serr2 != "" {
					return fail(serr2), false
				}
			}
		}

		if _, perr := memory_ensure_dir_nofollow(src_parent); perr != "" {
			if displaced_dst != "" {
				_ = adoption_move_path(displaced_dst, m.source_path)
				_ = adoption_remove_recursive_nofollow(displaced_entry_dir)
			} else if prev_sibling != "" {
				_ = adoption_move_path(prev_sibling, m.source_path)
			}
			return fail(perr), false
		}
		if merr := adoption_move_path(payload_path, m.source_path); merr != "" {
			if displaced_dst != "" {
				_ = adoption_move_path(displaced_dst, m.source_path)
				_ = adoption_remove_recursive_nofollow(displaced_entry_dir)
			} else if prev_sibling != "" {
				_ = adoption_move_path(prev_sibling, m.source_path)
			}
			return fail(merr), false
		}
		if displaced_dst != "" {
			disp_manifest := Adoption_Manifest{
				id          = displaced_id,
				kind        = "skill_removed",
				harness     = "deckhand",
				account     = "default",
				source_path = clean_src,
				dest_path   = "",
				archived    = true,
				backup_rel  = fmt.tprintf("payload/%s", restored_skill_slug),
				ts          = time.now()._nsec / 1_000_000_000,
				restored    = false,
				restored_ts = 0,
			}
			dmb := strings.builder_make(context.temp_allocator)
			adoption_write_manifest_json(&dmb, disp_manifest)
			strings.write_byte(&dmb, '\n')
			dmpath := fmt.tprintf("%s/manifest.json", displaced_entry_dir)
			if dmok, dmerr := memory_write_atomic(displaced_entry_dir, dmpath, strings.to_string(dmb)); !dmok {
				_ = adoption_move_path(m.source_path, payload_path)
				_ = adoption_move_path(displaced_dst, m.source_path)
				_ = adoption_remove_recursive_nofollow(displaced_entry_dir)
				return fail(dmerr), false
			}
			// Save displaced skill's asset manifest & stats into its backup entry and clear live entries
			// so the restored backup never inherits the displaced skill's trust or graduation state.
			manifests := skills_asset_manifests_load_locked(context.temp_allocator)
			if disp_m, has_dm := manifests[restored_skill_slug]; has_dm {
				one_m := make(map[string]Skill_Asset_Manifest, 1, context.temp_allocator)
				one_m[restored_skill_slug] = disp_m
				_, _ = memory_write_atomic(displaced_entry_dir, fmt.tprintf("%s/asset-manifest.json", displaced_entry_dir), skills_asset_manifests_format_json(one_m, context.temp_allocator))
				delete_key(&manifests, restored_skill_slug)
				_, _ = skills_asset_manifests_save_locked(manifests)
			}
			stats := skills_stats_load_locked(context.temp_allocator)
			if disp_st, has_ds := stats[restored_skill_slug]; has_ds {
				one_st := make(map[string]Skill_Stat, 1, context.temp_allocator)
				one_st[restored_skill_slug] = disp_st
				_, _ = memory_write_atomic(displaced_entry_dir, fmt.tprintf("%s/skill-stats.json", displaced_entry_dir), skills_stats_format_json(one_st, context.temp_allocator))
				delete_key(&stats, restored_skill_slug)
				_, _ = skills_stats_save_locked(stats)
			}
		} else if prev_sibling != "" {
			_ = adoption_remove_recursive_nofollow(prev_sibling)
		}

		if len(m.removed_symlinks) > 0 {
			restored_symlinks = customization_recreate_alias_symlinks(m.removed_symlinks, c.force_overwrite)
		}
	}

	if why := ledger_publish_batch(retrack); why != "" do return fail(fmt.tprintf("restored payload but ledger update failed: %s", why)), false
	removed_copy := false
	if copy_target.id != "" {
		if memory_is_symlink_path(copy_target.path) || path_has_symlink_ancestor(copy_target.path, stop_at_home = false) do return fail("refused changed copy path"), false
		if why := adoption_remove_recursive_nofollow(copy_target.path); why != "" do return fail(fmt.tprintf("restored source but cannot remove copy: %s", why)), false
		if why := ledger_publish_drop(drop); why != "" do return fail(fmt.tprintf("removed copy but ledger update failed: %s", why)), false
		removed_copy = true
	}
	ledger_end_admission()
	admitting = false

	// If we restored a removed Deckhand skill directory under <notes_root>/skills/<slug>,
	// restore verified asset manifest & saved stats, re-track SKILL.md in the ledger, and re-sync harness exports.
	if is_deckhand_skill_restore {
		saved_mpath := fmt.tprintf("%s/asset-manifest.json", entry_dir)
		saved_manifests := skills_asset_manifests_load_locked(context.temp_allocator, path_override = saved_mpath)
		if saved_m, has_sm := saved_manifests[restored_skill_slug]; has_sm {
			// Re-scan & re-hash the restored sibling assets on disk and ONLY trust if hash & file count match.
			scan, serr := skill_scan_assets(clean_src, context.temp_allocator)
			if serr == "" && len(scan.files) == saved_m.file_count && scan.manifest_sha256 == saved_m.manifest_sha256 {
				manifests := skills_asset_manifests_load_locked(context.temp_allocator)
				manifests[restored_skill_slug] = saved_m
				_, _ = skills_asset_manifests_save_locked(manifests)
			}
		}

		saved_spath := fmt.tprintf("%s/skill-stats.json", entry_dir)
		saved_stats := skills_stats_load_locked(context.temp_allocator, path_override = saved_spath)
		stats := skills_stats_load_locked(context.temp_allocator)
		if saved_st, has_st := saved_stats[restored_skill_slug]; has_st {
			stats[restored_skill_slug] = saved_st
			_, _ = skills_stats_save_locked(stats)
		} else if _, has_live := stats[restored_skill_slug]; has_live {
			// Backup has no saved stats: purge any stale live entry (e.g. after manual disk delete)
			// so an older draft backup can never inherit stale graduation state.
			delete_key(&stats, restored_skill_slug)
			_, _ = skills_stats_save_locked(stats)
		}

	}
	if is_deckhand_skill_restore || (removed_copy && copy_target.kind == .Skill) {
		skills_snapshot_invalidate_locked()
		memory_sync_trigger()
		_, _ = skills_sync_harnesses_locked()
	}
	if removed_copy && copy_target.kind == .Prompt {
		if m.kind == "subagent" {
			memory_sync_trigger()
			if strings.has_prefix(copy_target.id, "rule:agents/") do claude_reload_note_save(copy_target.path)
		} else {
			// A removed override must no longer suppress global instructions.
			h := ""
			switch filepath.base(copy_target.path) {
			case "pi.md":      h = "pi"
			case "CLAUDE.md":  h = "claude"
			case "codex.md":   h = "codex"
			case "agy.md":     h = "agy"
			case "copilot.md": h = "copilot"
			}
			if h != "" && instruction_override_mode(h) != .Inherit {
				updates := make(map[string]Instruction_Override_Mode, 1, context.temp_allocator)
				updates[h] = .Inherit
				_, _ = instruction_write_overrides_locked(updates)
			}
		}
	}

	m.restored = true
	m.restored_ts = time.now()._nsec / 1_000_000_000
	mb := strings.builder_make(context.temp_allocator)
	adoption_write_manifest_json(&mb, m)
	strings.write_byte(&mb, '\n')
	if mok2, merr2 := memory_write_atomic(entry_dir, mpath, strings.to_string(mb)); !mok2 {
		return fail(merr2), false
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"id":`); json_quote(&b, m.id)
	strings.write_string(&b, `,"source_path":`); json_quote(&b, m.source_path)
	strings.write_string(&b, `,"dest_path":`); json_quote(&b, m.dest_path)
	fmt.sbprintf(&b, `,"restored":true,"removed_deckhand_copy":%s,"restored_symlinks":%d}}`, removed_copy ? "true" : "false", restored_symlinks)
	return {ok = true, data = strings.to_string(b)}, false
}
