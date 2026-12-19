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

import "core:crypto"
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

	check_lstat :: memory_is_symlink_path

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
		buf: [4096]u8
		n := posix.readlink(clp, raw_data(buf[:]), len(buf))
		if n <= 0 || int(n) >= len(buf) || string(buf[:n]) != rs.target do continue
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

	// the credential checks run before a byte is read: on the open file here, on the snapshot's
	// thread there (and again below on what it saw)
	r: Fsnap_Read
	if fsnap_reading {
		r = fsnap_read(path, nofollow, max_bytes, allocator)
	} else {
		r = fsnap_read_disk(path, nofollow, max_bytes, live = true, allocator = allocator)
	}
	if r.errno != .NONE {
		if r.errno == .ENOENT do return "", false, false, ""
		if r.errno == .ELOOP do return "", true, false, "refused symlink"
		return "", false, false, fmt.tprintf("cannot open file: %s", posix.strerror(r.errno))
	}
	if !r.stat_ok do return "", true, false, "cannot stat file"
	if !r.regular do return "", true, false, "path is not a regular file"
	if r.refused != "" do return "", true, true, r.refused
	if fsnap_reading {
		if credential_open(r.real, r.stamp.dev, r.stamp.inode) do return "", true, true, "credential path refused"
		if r.real != "" && customization_is_agy_profile_path(r.real) do return "", true, true, "antigravity profile paths are refused"
	}
	if r.stamp.size < 0 || r.stamp.size > i64(max_bytes) {
		return "", true, true, fmt.tprintf("file exceeds %d-byte limit", max_bytes)
	}
	if r.stamp.size == 0 do return "", true, true, ""
	if !r.read_ok do return "", true, true, "cannot read file"
	return r.text, true, true, ""
}

// ---- checked secondary writes ----

// A secondary file must be derived from the same image we validate and
// can conditionally restore. Never reread an unrelated replacement as input.
@(private = "package")
Adoption_Update :: struct {
	original, installed: Ledger_Target,
	before, after:       string,
}

@(private = "package")
adoption_prepare_update :: proc(d: ^Ledger_Data, path: string) -> (u: Adoption_Update, err: string) {
	if why := adoption_preflight(d, path); why != "" do return {}, why
	canonical := fs_real_resolve(path)
	if !os.is_dir(filepath.dir(canonical)) {
		u.original = {path = canonical, digest = "missing"}
		return
	}
	u.original, err = ledger_capture_target(canonical)
	if err != "" do return {}, err
	if u.original.digest == "missing" do return
	u.before, _, err = memory_read_text_nofollow(canonical)
	if err != "" || ledger_payload_hash(LEDGER_FILE_DOMAIN, u.before, context.temp_allocator) != u.original.digest do return {}, "secondary file changed"
	return
}

@(private = "package")
adoption_write_update :: proc(u: ^Adoption_Update) -> string {
	if u.original.path == "" || u.after == "" do return ""
	if u.original.parent.st_ino == 0 {
		if _, why := memory_ensure_dir_nofollow(filepath.dir(u.original.path)); why != "" do return why
		t, why := ledger_capture_target(u.original.path)
		if why != "" || t.digest != "missing" do return "secondary destination appeared"
		u.original = t
	}
	why: string
	u.installed, why = ledger_install(u.original, u.after)
	return why
}

@(private = "package")
adoption_cancel_update :: proc(u: Adoption_Update, why: string) -> string {
	if u.installed.path != "" && ledger_rollback(u.installed, u.original, u.before) != "" do return fmt.tprintf("%s; cannot restore %s", why, u.original.path)
	return why
}

@(private = "file")
instruction_prepare_override :: proc(d: ^Ledger_Data, target: string, mode: Instruction_Override_Mode) -> (Adoption_Update, string) {
	path := fmt.tprintf("%s/overrides.json", rule_instructions_dir())
	u, err := adoption_prepare_update(d, path)
	if err != "" do return {}, err
	valid := false
	merged := instruction_read_overrides_map(input = &u.before, valid = &valid)
	if u.original.digest != "missing" && !valid do return {}, "invalid instruction overrides"
	merged[target] = mode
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

	u.after = strings.to_string(b)
	return u, ""
}

@(private = "file")
instruction_execute :: proc(d: ^Ledger_Data, edit: Ledger_File_Edit, has_text, has_mode: bool, target: string, mode: Instruction_Override_Mode, archive: ^Adoption_Archive) -> (u64, string) {
	plan: Ledger_File_Plan
	override: Adoption_Update
	why: string
	if has_text {
		primary, err := adoption_prepare_update(d, edit.item.path)
		if err != "" do return 0, err
		if primary.before != edit.before || (primary.original.digest != "missing") != edit.exists do return 0, "instruction destination changed"
		plan, why = ledger_plan_files(d, []Ledger_File_Edit{edit})
		if why != "" do return 0, why
	}
	if has_mode {
		override, why = instruction_prepare_override(d, target, mode)
		if why != "" do return 0, why
	}
	if why := adoption_execute_archive(archive); why != "" do return 0, why
	why = adoption_write_update(&override)
	if why == "" && has_text do why = ledger_execute_files(plan)
	if why != "" do return 0, adoption_cancel_archive(archive, adoption_cancel_update(override, why))
	return has_text ? plan.edit.entries[0].change_id : 0, ""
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

	if customization_is_agy_profile_path(clean) || settings_credential_name(clean) {
		return
	}
	if path_kind(clean) != .File do return
	if settings_credential(clean) do return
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
	if dir == "" || depth > 4 || remaining^ <= 0 || path_kind(dir) != .Dir do return
	ents, ok := fsnap_list(dir)
	if !ok do return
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

// only_project_for_path: only the registered project holding that path ("" = every project).
// include_projects false: the global files only, no registered project's `.github` read at all
// (no focused project: Copilot without a project reads none of them).
@(private = "package")
customization_discover_native_instructions :: proc(allocator := context.temp_allocator, only_project_for_path := "", include_projects := true) -> [dynamic]Native_Instruction_File {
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
	if include_projects do for p in state.projects {
		if p.machine != 0 || p.cwd == "" do continue
		pr := strings.trim_right(p.cwd, "/")
		if only_project_for_path != "" && !customization_project_matches_target(pr, target_clean, target_real) do continue
		if show_slow_path(p.cwd) do continue
		gh_dir := fmt.tprintf("%s/.github", pr)
		if path_kind(gh_dir) != .Dir do continue
		plabel := p.name != "" ? p.name : filepath.base(pr)
		customization_probe_native_file(&raw, &seen, "copilot", plabel, fmt.tprintf("%s/copilot-instructions.md", gh_dir), true, allocator)
		rem := 64
		customization_scan_copilot_instructions_dir(&raw, &seen, fmt.tprintf("%s/instructions", gh_dir), plabel, 0, &rem, allocator)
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

// Identity of the object approved for a move. Directory operations bind
// the directory and the checked marker (not a size-limited directory hash:
// permanent purge also supports deep and read-only asset trees).
@(private = "package")
Adoption_Object :: struct {
	path, marker, digest: string,
	parent, object, file: posix.stat_t,
	origin:               string,
	origin_parent:        posix.stat_t,
	tree_hash:            string,
}

@(private = "package")
adoption_capture :: proc(path: string, marker := "") -> (t: Adoption_Object, err: string) {
	if !filepath.is_abs(path) || memory_is_symlink_path(path) || memory_is_symlink_path(filepath.dir(path)) do return {}, "invalid adoption path"
	t.path = fs_real_resolve(path)
	if posix.lstat(strings.clone_to_cstring(filepath.dir(t.path), context.temp_allocator), &t.parent) != .OK || !posix.S_ISDIR(t.parent.st_mode) do return {}, "cannot verify adoption parent"
	t.origin, t.origin_parent = t.path, t.parent
	if posix.lstat(strings.clone_to_cstring(t.path, context.temp_allocator), &t.object) != .OK do return {}, "adoption source missing"
	t.marker = marker
	file := t.path
	if posix.S_ISDIR(t.object.st_mode) {
		if marker == "" do return t, ""
		file = fmt.tprintf("%s/%s", t.path, marker)
	} else if marker != "" || !posix.S_ISREG(t.object.st_mode) do return {}, "invalid adoption source"
	if posix.lstat(strings.clone_to_cstring(file, context.temp_allocator), &t.file) != .OK {
		if marker != "" && posix.errno() == .ENOENT {
			t.digest = "missing"
			return t, ""
		}
		return {}, "cannot verify adoption input"
	}
	if !posix.S_ISREG(t.file.st_mode) do return {}, "refused non-regular adoption input"
	ok: bool
	t.digest, _, ok, err = ledger_hash_path(file, expect_canon = file)
	if !ok do return {}, err
	return
}

@(private = "package")
adoption_matches :: proc(t: Adoption_Object) -> bool {
	cur, err := adoption_capture(t.path, t.marker)
	if err != "" || cur.path != t.path || cur.digest != t.digest || cur.parent.st_dev != t.parent.st_dev || cur.parent.st_ino != t.parent.st_ino do return false
	if t.tree_hash != "" {
		hash, _, ok, _ := ledger_hash_path(t.path, expect_canon = t.path)
		if !ok || hash != t.tree_hash do return false
	}
	for st, i in ([2]posix.stat_t{cur.object, cur.file}) {
		old := i == 0 ? t.object : t.file
		if st.st_dev != old.st_dev || st.st_ino != old.st_ino || st.st_mode != old.st_mode || st.st_size != old.st_size || st.st_mtim != old.st_mtim do return false
	}
	return true
}

// Recheck both parents and use no-replace in both directions. A failed
// reverse move never grants permission to discard its surviving source.
@(private = "package")
adoption_move :: proc(t: ^Adoption_Object, destination: string) -> string {
	dst := fs_real_resolve(destination)
	if memory_is_symlink_path(destination) || memory_is_symlink_path(filepath.dir(destination)) do return "refused symlink move"
	from := ledger_pin_parent({path = t.path, parent = t.parent})
	if from < 0 do return "adoption source directory changed"
	defer posix.close(from)
	to := posix.open(strings.clone_to_cstring(filepath.dir(dst), context.temp_allocator), {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if to < 0 do return "cannot open move destination"
	defer posix.close(to)
	parent: posix.stat_t
	if posix.fstat(to, &parent) != .OK || fd_real_path(to) != filepath.dir(dst) || !adoption_matches(t^) do return "adoption input changed"
	if dst == t.origin && (parent.st_dev != t.origin_parent.st_dev || parent.st_ino != t.origin_parent.st_ino) do return "original parent changed"
	from_name := strings.clone_to_cstring(filepath.base(t.path), context.temp_allocator)
	to_name := strings.clone_to_cstring(filepath.base(dst), context.temp_allocator)
	// Bind mounts can require a cross-device copy even with equal st_dev.
	#partial switch rename_exclusive_at(from, from_name, to_name, to) {
	case .Ok:
		t.path, t.parent = dst, parent
	case .Other_Disk:
		if !posix.S_ISREG(t.object.st_mode) do return "cross-device directory move not supported"
		raw, exists, err := memory_read_text_nofollow(t.path)
		if err != "" || !exists || ledger_payload_hash(LEDGER_FILE_DOMAIN, raw, context.temp_allocator) != t.digest do return "source changed before cross-device copy"
		absent := Ledger_Target{path = dst, parent = parent, digest = "missing"}
		installed, why := ledger_install(absent, raw, restore_mode = t.object.st_mode)
		if why != "" || !adoption_matches(t^) || posix.unlinkat(from, from_name, {}) != .OK {
			if installed.path != "" && ledger_rollback(installed, absent, "") != "" do return fmt.tprintf("partial copy retained at %s", dst)
			return "cannot safely complete cross-device move"
		}
		t.path, t.parent, t.object, t.file = dst, parent, installed.file, installed.file
	case:
		return "cannot move without overwriting destination"
	}
	if !adoption_matches(t^) do return fmt.tprintf("moved object changed; inspect %s", dst)
	return ""
}

// Check the nearest existing ancestor without creating missing parents.
@(private = "package")
adoption_preflight :: proc(d: ^Ledger_Data, path: string) -> string {
	if !filepath.is_abs(path) || memory_is_symlink_path(path) do return "invalid or symlinked adoption destination"
	if why := ledger_write_refusal(d, "", fs_real_resolve(path)); why != "" do return why
	parent := filepath.dir(path)
	for {
		st: posix.stat_t
		p := strings.clone_to_cstring(parent, context.temp_allocator)
		if posix.lstat(p, &st) == .OK {
			if !posix.S_ISDIR(st.st_mode) || posix.access(p, {.W_OK, .X_OK}) != .OK do return fmt.tprintf("directory is not writable: %s", parent)
			return ""
		}
		if posix.errno() != .ENOENT || parent == "/" do return "cannot verify adoption directory"
		parent = filepath.dir(parent)
	}
}

@(private = "package")
Adoption_Archive :: struct {
	manifest: Adoption_Manifest,
	entry:    string,
	payload:  Adoption_Object,
	original, written: Ledger_Target,
}

@(private = "package")
adoption_prepare_archive :: proc(d: ^Ledger_Data, source: Adoption_Object, m: Adoption_Manifest) -> (a: Adoption_Archive, err: string) {
	if !adoption_matches(source) do return {}, "adoption source changed"
	if why := adoption_preflight(d, source.path); why != "" do return {}, why
	root := adoption_backups_root()
	if root == "" || memory_is_symlink_path(root) do return {}, "invalid backup directory"
	a.entry = fmt.tprintf("%s/%s", fs_real_resolve(root), m.id)
	if why := adoption_preflight(d, fmt.tprintf("%s/manifest.json", a.entry)); why != "" do return {}, why
	if os.exists(a.entry) do return {}, "backup already exists"
	a.payload = source
	a.manifest = m
	a.manifest.archived = true
	a.manifest.ts = time.time_to_unix(time.now())
	if a.manifest.backup_rel == "" do a.manifest.backup_rel = fmt.tprintf("payload/%s", filepath.base(source.path))
	if why := adoption_preflight(d, fmt.tprintf("%s/%s", a.entry, a.manifest.backup_rel)); why != "" do return {}, why
	for link in m.removed_symlinks {
		if why := ledger_write_refusal(d, "", link.link_path); why != "" do return {}, why
	}
	return
}

@(private = "package")
adoption_manifest_body :: proc(m: Adoption_Manifest) -> string {
	b := strings.builder_make(context.temp_allocator)
	adoption_write_manifest_json(&b, m)
	strings.write_byte(&b, '\n')
	return strings.to_string(b)
}

@(private = "package")
adoption_cancel_archive :: proc(a: ^Adoption_Archive, why: string) -> string {
	if a.entry == "" do return why
	if err := adoption_move(&a.payload, a.payload.origin); err != "" do return fmt.tprintf("%s; %s; payload retained at %s", why, err, a.payload.path)
	if customization_recreate_alias_symlinks(a.manifest.removed_symlinks, false) != len(a.manifest.removed_symlinks) do return fmt.tprintf("%s; check removed aliases in %s", why, a.entry)
	if a.written.path != "" && ledger_rollback(a.written, a.original, "") != "" do return fmt.tprintf("%s; check manifest at %s", why, a.entry)
	_ = posix.rmdir(strings.clone_to_cstring(fmt.tprintf("%s/payload", a.entry), context.temp_allocator))
	_ = posix.rmdir(strings.clone_to_cstring(a.entry, context.temp_allocator))
	return why
}

@(private = "package")
adoption_execute_archive :: proc(a: ^Adoption_Archive) -> string {
	if a.entry == "" do return ""
	if _, err := memory_ensure_dir_nofollow(filepath.dir(a.entry)); err != "" do return err
	if posix.mkdir(strings.clone_to_cstring(a.entry, context.temp_allocator), posix.S_IRWXU) != .OK do return "cannot reserve backup directory"
	payload_dir := fmt.tprintf("%s/payload", a.entry)
	if posix.mkdir(strings.clone_to_cstring(payload_dir, context.temp_allocator), posix.S_IRWXU) != .OK do return "cannot create payload directory"
	path := fmt.tprintf("%s/manifest.json", a.entry)
	why: string
	a.original, why = ledger_capture_target(path)
	if why != "" || a.original.digest != "missing" do return "cannot reserve backup manifest"
	if err := adoption_move(&a.payload, fmt.tprintf("%s/%s", a.entry, a.manifest.backup_rel)); err != "" do return err
	removed := customization_unlink_alias_symlinks(a.manifest.removed_symlinks)
	a.manifest.removed_symlinks = removed[:]
	a.written, why = ledger_install(a.original, adoption_manifest_body(a.manifest))
	if why != "" do return adoption_cancel_archive(a, why)
	if !adoption_matches(a.payload) do return fmt.tprintf("archived payload changed; inspect %s", a.payload.path)
	return ""
}

@(private = "file")
adoption_stage :: proc(t: ^Adoption_Object, dir: string) -> string {
	return adoption_move(t, fmt.tprintf("%s/.pending-%s", dir, rule_gen_id("move")))
}

@(private = "file")
adoption_return :: proc(t: ^Adoption_Object, reason: string) -> string {
	if t.path == "" || t.path == t.origin do return reason
	if why := adoption_move(t, t.origin); why != "" do return fmt.tprintf("%s; %s; inspect %s", reason, why, t.path)
	return reason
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

	real_dir := fs_real_resolve(idir_raw)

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

	change_id: u64
	{
		d, err := ledger_begin_admission()
		defer ledger_end_admission()
		if err != "" do return fail(err), false
		rel_key := fmt.tprintf("global/%s", fname)
		who := customization_ledger_who(caller)
		summary := fmt.tprintf("%s edited %s (%d bytes)", who == "user_direct" ? "user" : "agent", rel_key, len(new_text))
		why := who == "user_direct" ? "user edited instruction" : "agent edited instruction"
		archive: Adoption_Archive
		change_id, err = instruction_execute(&d, {
			root = real_dir, before = prev_raw, after = new_text, exists = prev_exists,
			baseline_why = "initial pre-write instruction snapshot",
			item = {id = fmt.tprintf("rule:%s", rel_key), kind = .Prompt, path = abs_path, who = who, why = why, diff_summary = summary},
		}, has_text, has_mode, target, new_mode, &archive)
		if err != "" do return fail(err), false
	}
	if has_text do memory_sync_trigger()
	final_raw := has_text ? new_text : prev_raw
	final_exists := has_text || prev_exists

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

	real_dir := fs_real_resolve(idir_raw)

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

	source, source_err := adoption_capture(real_src)
	if source_err != "" || source.digest != ledger_payload_hash(LEDGER_FILE_DOMAIN, src_text, context.temp_allocator) do return fail("native instruction changed since preview"), false
	archive: Adoption_Archive
	cid: u64
	{
		d, err := ledger_begin_admission()
		defer ledger_end_admission()
		if err != "" do return fail(err), false
		if !adoption_matches(source) do return fail("native instruction changed since preview"), false
		if c.archive_source {
			archive, err = adoption_prepare_archive(&d, source, Adoption_Manifest{
				id = rule_gen_id("adopt"), kind = "instruction", harness = harness_lbl, account = account_lbl,
				source_path = src_path, dest_path = dest_path, removed_symlinks = planned_symlinks[:],
			})
			if err != "" do return fail(err), false
		}
		rel_key := fmt.tprintf("global/%s", fname)
		summary := fmt.tprintf("adopted %s into %s", filepath.base(src_path), rel_key)
		cid, err = instruction_execute(&d, {
			root = real_dir, before = prev_raw, after = src_text, exists = prev_exists,
			baseline_why = "initial pre-write instruction snapshot",
			item = {id = fmt.tprintf("rule:%s", rel_key), kind = .Prompt, path = dest_path,
			        who = customization_ledger_who(caller), why = fmt.tprintf("adopted from %s", src_path), diff_summary = summary},
		}, true, has_mode, target, new_mode, &archive)
		if err != "" do return fail(err), false
	}
	memory_sync_trigger()
	adopt_id, archived, removed_symlinks := archive.manifest.id, archive.manifest.archived, archive.manifest.removed_symlinks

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

@(private = "package")
adoption_list_collect :: proc(allocator := context.temp_allocator) -> (out: Atlas_Wire_Adoption_List) {
	broot := adoption_backups_root(context.temp_allocator)
	manifests := make([dynamic]Adoption_Manifest, 0, 8, context.temp_allocator)
	if broot != "" && path_kind(broot) == .Dir && !memory_is_symlink_path(broot) {
		if entries, ok := fsnap_list(broot); ok {
			for e in entries {
				if len(manifests) >= ADOPTION_MAX_LIST do break
				if !adoption_id_ok(e.name) do continue
				edir := fmt.tprintf("%s/%s", broot, e.name)
				if memory_is_symlink_path(edir) || path_kind(edir) != .Dir do continue
				mpath := fmt.tprintf("%s/manifest.json", edir)
				raw, exists, rerr := memory_read_text_nofollow(mpath, context.temp_allocator)
				if rerr != "" || !exists do continue
				if m, mok := adoption_parse_manifest(raw, allocator); mok {
					append(&manifests, m)
				}
			}
		}
	}
	slice.sort_by(manifests[:], proc(a, b: Adoption_Manifest) -> bool {
		if a.ts != b.ts do return a.ts > b.ts
		return a.id > b.id
	})
	if len(manifests) > 0 {
		list := make([]Atlas_Wire_Adoption, len(manifests), allocator)
		for m, i in manifests {
			rs: []Atlas_Wire_Adoption_Symlink
			if len(m.removed_symlinks) > 0 {
				rs = make([]Atlas_Wire_Adoption_Symlink, len(m.removed_symlinks), allocator)
				for s, si in m.removed_symlinks {
					rs[si] = {link_path = s.link_path, target = s.target}
				}
			}
			list[i] = {
				id               = m.id,
				kind             = m.kind,
				harness          = m.harness,
				account          = m.account,
				source_path      = m.source_path,
				dest_path        = m.dest_path,
				archived         = m.archived,
				backup_rel       = m.backup_rel,
				ts               = m.ts,
				restored         = m.restored,
				restored_ts      = m.restored_ts,
				removed_symlinks = rs,
			}
		}
		out.adoptions = list
	}
	return
}

adoption_list_apply :: proc(c: Adoption_List, caller: Caller) -> (Result, bool) {
	out := adoption_list_collect(context.temp_allocator)
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"adoptions":[`)
	for m, i in out.adoptions {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"id":`); json_quote(&b, m.id)
		strings.write_string(&b, `,"kind":`); json_quote(&b, m.kind)
		strings.write_string(&b, `,"harness":`); json_quote(&b, m.harness)
		strings.write_string(&b, `,"account":`); json_quote(&b, m.account)
		strings.write_string(&b, `,"source_path":`); json_quote(&b, m.source_path)
		strings.write_string(&b, `,"dest_path":`); json_quote(&b, m.dest_path)
		fmt.sbprintf(&b, `,"archived":%s`, m.archived ? "true" : "false")
		strings.write_string(&b, `,"backup_rel":`); json_quote(&b, m.backup_rel)
		fmt.sbprintf(&b, `,"ts":%d,"restored":%s,"restored_ts":%d`, m.ts, m.restored ? "true" : "false", m.restored_ts)
		if len(m.removed_symlinks) > 0 {
			strings.write_string(&b, `,"removed_symlinks":[`)
			for rs, ri in m.removed_symlinks {
				if ri > 0 do strings.write_byte(&b, ',')
				strings.write_string(&b, `{"link_path":`); json_quote(&b, rs.link_path)
				strings.write_string(&b, `,"target":`); json_quote(&b, rs.target)
				strings.write_byte(&b, '}')
			}
			strings.write_byte(&b, ']')
		}
		strings.write_byte(&b, '}')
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

	entry, why := adoption_capture(entry_dir, "manifest.json")
	if why != "" do return fail(why), false
	d, err := ledger_begin_admission()
	defer ledger_end_admission()
	if err != "" do return fail(err), false
	if why := ledger_write_refusal(&d, "", entry_dir); why != "" do return fail(why), false

	// Out of adoption_list in one rename (a dot name is never an id), then removed without
	// following symlinks out of the backups folder.
	trash := fmt.tprintf("%s/.purge-%s", real_broot, id)
	purge_sweep_leftovers(real_broot) // an earlier purge's leftovers (this id's too)
	if merr := adoption_move(&entry, trash); merr != "" do return fail(merr), false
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

	if m.id != id do return fail("adoption id mismatch"), false
	if copy_target.id != "" && (is_deckhand_skill_restore || symlink_only || path_has_symlink_ancestor(copy_target.path, stop_at_home = false)) do return fail("invalid copy removal"), false
	payload, displaced, copy: Adoption_Object
	payload_path := fmt.tprintf("%s/%s", entry_dir, m.backup_rel)
	var_err: string
	if !symlink_only {
		if filepath.dir(m.backup_rel) != "payload" do return fail("invalid backup path"), false
		marker := is_deckhand_skill_restore || m.kind == "skill" || m.kind == "native_skill_removed" ? "SKILL.md" : ""
		payload, var_err = adoption_capture(payload_path, marker)
		if var_err != "" do return fail(var_err), false
		if os.exists(clean_src) || memory_is_symlink_path(clean_src) {
			if !c.force_overwrite do return fail("a file or directory already exists at source_path; pass force_overwrite=true to overwrite"), false
			displaced, var_err = adoption_capture(clean_src, is_deckhand_skill_restore ? "SKILL.md" : "")
			if var_err != "" do return fail(var_err), false
			if is_deckhand_skill_restore {
				text, found, err := memory_read_text_nofollow(fmt.tprintf("%s/SKILL.md", clean_src))
				if err != "" || displaced.digest != (found ? ledger_payload_hash(LEDGER_FILE_DOMAIN, text, context.temp_allocator) : "missing") do return fail("existing skill changed"), false
				meta, _, valid, _ := skill_parse_frontmatter(text, context.temp_allocator)
				if (valid && meta.locked) || (!valid && skill_raw_frontmatter_is_locked(text)) do return fail("existing skill at destination is locked; unlock it before overwriting"), false
			}
		}
	}
	if copy_target.id != "" {
		copy, var_err = adoption_capture(copy_target.path, copy_target.kind == .Skill ? "SKILL.md" : "")
		if var_err != "" do return fail(var_err), false
	}

	// A copy or native replacement will be discarded after completion.
	// Unlike the explicitly authorized deep purge, check siblings too.
	for obj in ([2]^Adoption_Object{&copy, &displaced}) {
		if !posix.S_ISDIR(obj.object.st_mode) || is_deckhand_skill_restore do continue
		hash, _, ok, why := ledger_hash_path(obj.path, expect_canon = obj.path)
		if !ok do return fail(why), false
		obj.tree_hash = hash
	}

	archive: Adoption_Archive
	defer if payload.path != payload.origin || copy.path != copy.origin || archive.payload.path != archive.payload.origin {
		if is_deckhand_skill_restore || copy_target.kind == .Skill {
			skills_snapshot_invalidate_locked()
			memory_sync_trigger()
			_, _ = skills_sync_harnesses_locked()
		} else if copy_target.id != "" {
			memory_sync_trigger()
			if strings.has_prefix(copy_target.id, "rule:agents/") do claude_reload_note_save(copy_target.path)
		}
	}
	d, err := ledger_begin_admission()
	defer ledger_end_admission()
	if err != "" do return fail(err), false
	if why := ledger_write_refusal(&d, "", fs_real_resolve(entry_dir)); why != "" do return fail(why), false
	manifest, merr := adoption_prepare_update(&d, mpath)
	if merr != "" || manifest.before != raw do return fail("adoption manifest changed"), false
	for link in m.removed_symlinks {
		if why := ledger_write_refusal(&d, "", link.link_path); why != "" do return fail(why), false
	}
	m.restored = true
	m.restored_ts = time.time_to_unix(time.now())
	manifest.after = adoption_manifest_body(m)
	restored_symlinks := 0
	removed_copy := false
	if symlink_only {
		csrc := strings.clone_to_cstring(m.source_path, context.temp_allocator)
		sst: posix.stat_t
		if posix.lstat(csrc, &sst) == .OK {
			if !c.force_overwrite do return fail("a file or directory already exists at source_path; pass force_overwrite=true to overwrite"), false
			if !posix.S_ISLNK(sst.st_mode) do return fail("refused to overwrite non-symlink at source_path"), false
		}
		restored_symlinks = customization_recreate_alias_symlinks(m.removed_symlinks, c.force_overwrite)
		if restored_symlinks == 0 do return fail("could not restore removed symlink"), false
		if why := adoption_write_update(&manifest); why != "" do return fail(fmt.tprintf("symlink restored; cannot mark manifest: %s", why)), false
	} else {
		if why := adoption_preflight(&d, clean_src); why != "" do return fail(why), false
		if why := adoption_preflight(&d, payload.path); why != "" do return fail(why), false
		if !adoption_matches(payload) do return fail("backup changed"), false
		if is_deckhand_skill_restore && displaced.path != "" {
			archive, err = adoption_prepare_archive(&d, displaced, {id = rule_gen_id("rm"), kind = "skill_removed", harness = "deckhand", account = "default", source_path = clean_src})
			if err != "" do return fail(err), false
		}
		retrack: Ledger_Record_Plan
		data: Skill_Archive_Data
		if is_deckhand_skill_restore {
			data, err = skill_archive_data(&d, restored_skill_slug, archive.entry, entry_dir, payload.path)
			if err != "" do return fail(err), false
			text, found, why := memory_read_text_nofollow(fmt.tprintf("%s/SKILL.md", payload.path))
			if why != "" || !adoption_matches(payload) do return fail("skill backup changed"), false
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
		override: Adoption_Update
		if copy_target.id != "" {
			if why := adoption_preflight(&d, copy.path); why != "" do return fail(why), false
			if !adoption_matches(copy) do return fail("managed copy changed"), false
			drop, err = ledger_plan_drop(&d, copy_target.id, copy_target.kind, copy_target.path, copy_target.why, copy_target.diff_summary)
			if err != "" do return fail(err), false
			if m.kind == "instruction" {
				h := ""
				switch filepath.base(copy_target.path) {
				case "pi.md":      h = "pi"
				case "CLAUDE.md":  h = "claude"
				case "codex.md":   h = "codex"
				case "agy.md":     h = "agy"
				case "copilot.md": h = "copilot"
				}
				if h != "" {
					override, err = instruction_prepare_override(&d, h, .Inherit)
					if err != "" do return fail(err), false
				}
			} else if copy_target.kind == .Skill {
				data, err = skill_archive_data(&d, filepath.base(copy.path), "")
				if err != "" do return fail(err), false
			}
		}

		// Keep both return paths and the displaced object until history and
		// the completion manifest agree. Never sweep a pending sibling.
		if _, why := memory_ensure_dir_nofollow(src_parent); why != "" do return fail(why), false
		if archive.entry != "" {
			if why := adoption_execute_archive(&archive); why != "" do return fail(why), false
			displaced = {} // the new archive owns this object; never clean it up
		} else if displaced.path != "" {
			// A native config directory can forbid unknown filenames. Keep
			// the displaced object in the private backup until commit instead.
			err = adoption_stage(&displaced, entry_dir)
		}
		if err == "" do err = adoption_move(&payload, clean_src)
		if err == "" && copy.path != "" do err = adoption_stage(&copy, filepath.dir(copy.path))
		if err == "" do err = adoption_write_update(&override)
		if err == "" do err = skill_archive_write(&data)
		uncertain := false
		if err == "" do err = ledger_publish_batch(retrack, &uncertain)
		if err == "" do err = ledger_publish_drop(drop, &uncertain)
		if err != "" && !uncertain {
			err = skill_archive_cancel(data, err)
			err = adoption_cancel_update(override, err)
			err = adoption_return(&copy, err)
			err = adoption_return(&payload, err)
			if archive.entry != "" do err = adoption_cancel_archive(&archive, err)
			else do err = adoption_return(&displaced, err)
			return fail(err), false
		}
		removed_copy = copy.path != ""
		if !uncertain do err = adoption_write_update(&manifest)
		if err != "" {
			return fail(fmt.tprintf("restore at %s; completion uncertain: %s; do not retry; inspect %s %s %s %s", payload.path, err, mpath, archive.entry, displaced.path, copy.path)), false
		}
		restored_symlinks = customization_recreate_alias_symlinks(m.removed_symlinks, c.force_overwrite)
		for staged in ([2]Adoption_Object{copy, displaced}) {
			if staged.path == "" do continue
			if !adoption_matches(staged) || adoption_remove_recursive_nofollow(staged.path) != "" do return fail(fmt.tprintf("restored; cleanup incomplete at %s", staged.path)), false
		}
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"id":`); json_quote(&b, m.id)
	strings.write_string(&b, `,"source_path":`); json_quote(&b, m.source_path)
	strings.write_string(&b, `,"dest_path":`); json_quote(&b, m.dest_path)
	fmt.sbprintf(&b, `,"restored":true,"removed_deckhand_copy":%s,"restored_symlinks":%d}}`, removed_copy ? "true" : "false", restored_symlinks)
	return {ok = true, data = strings.to_string(b)}, false
}

// ---- managed instructions, overrides & shared helpers ----

MEMORY_INSTRUCTIONS_CONTEXT_MAX :: 16384
INSTRUCTION_OVERRIDES_MAX_BYTES :: 16384

Instruction_Override_Mode :: enum u8 {
	Inherit,
	Append,
	Replace,
}

INSTRUCTION_OVERRIDE_MODE_NAMES := [Instruction_Override_Mode]string {
	.Inherit = "inherit",
	.Append  = "append",
	.Replace = "replace",
}

@(private = "package")
rules_mu: sync.Mutex

rule_instructions_dir :: proc(allocator := context.temp_allocator) -> string {
	root := memory_notes_root_dir(context.temp_allocator)
	if root == "" do return ""
	return fmt.aprintf("%s/instructions", root, allocator = allocator)
}

@(private = "package")
instruction_harness_filename :: proc(harness: string) -> string {
	switch strings.to_lower(strings.trim_space(harness), context.temp_allocator) {
	case "pi":
		return "pi.md"
	case "claude":
		return "CLAUDE.md"
	case "codex":
		return "codex.md"
	case "agy":
		return "agy.md"
	case "copilot":
		return "copilot.md"
	}
	return ""
}

@(private = "package")
instruction_parse_mode :: proc(s: string) -> (Instruction_Override_Mode, bool) {
	switch strings.to_lower(strings.trim_space(s), context.temp_allocator) {
	case "inherit":
		return .Inherit, true
	case "append":
		return .Append, true
	case "replace":
		return .Replace, true
	}
	return .Inherit, false
}

// Reads explicit override modes from <notes_root>/instructions/overrides.json (if present and valid).
@(private = "package")
instruction_read_overrides_map :: proc(allocator := context.temp_allocator, input: ^string = nil, valid: ^bool = nil) -> map[string]Instruction_Override_Mode {
	out := make(map[string]Instruction_Override_Mode, 4, allocator)
	raw: string
	if input != nil {
		raw = input^
	} else {
		idir := rule_instructions_dir(context.temp_allocator)
		if idir == "" || memory_is_symlink_path(idir) || path_kind(idir) != .Dir do return out
		opath := fmt.tprintf("%s/overrides.json", idir)
		exists: bool
		err: string
		raw, exists, err = memory_read_text_nofollow(opath, context.temp_allocator)
		if err != "" || !exists do return out
	}
	if len(raw) == 0 || len(raw) > INSTRUCTION_OVERRIDES_MAX_BYTES do return out
	val, perr := jg.parse_string(raw, allocator = context.temp_allocator)
	if perr != nil do return out
	obj, ok := val.(json.Object)
	if !ok do return out
	if valid != nil do valid^ = true
	for h in ([5]string{"pi", "claude", "codex", "agy", "copilot"}) {
		if s, sok := obj[h].(json.String); sok {
			if m, mok := instruction_parse_mode(s); mok {
				out[h] = m
			}
		}
	}
	return out
}

// Effective override mode for harness ("pi", "claude", "codex", "agy", "copilot"):
// - Explicit value in <notes_root>/instructions/overrides.json when present;
// - Otherwise "append" if <notes_root>/instructions/<H>.md exists and is non-empty;
// - Otherwise "inherit".
@(private = "package")
instruction_override_mode :: proc(harness: string) -> Instruction_Override_Mode {
	h := strings.to_lower(strings.trim_space(harness), context.temp_allocator)
	fname := instruction_harness_filename(h)
	if fname == "" do return .Inherit

	ov := instruction_read_overrides_map(context.temp_allocator)
	if m, found := ov[h]; found {
		return m
	}

	idir := rule_instructions_dir(context.temp_allocator)
	if idir != "" && !memory_is_symlink_path(idir) && path_kind(idir) == .Dir {
		fpath := fmt.tprintf("%s/%s", idir, fname)
		text, exists, err := memory_read_text_nofollow(fpath, context.temp_allocator)
		if err == "" && exists && strings.trim_space(text) != "" {
			return .Append
		}
	}
	return .Inherit
}

@(private = "file")
rule_managed_files_for_harness :: proc(harness: string, allocator := context.temp_allocator) -> []string {
	h := strings.to_lower(strings.trim_space(harness), context.temp_allocator)
	fname := instruction_harness_filename(h)
	out := make([dynamic]string, 0, 2, allocator)
	if fname == "" {
		append(&out, "AGENTS.md")
		return out[:]
	}
	switch instruction_override_mode(h) {
	case .Inherit:
		append(&out, "AGENTS.md")
	case .Append:
		append(&out, "AGENTS.md")
		append(&out, fname)
	case .Replace:
		append(&out, fname)
	}
	return out[:]
}

@(private = "package")
rule_truncate_utf8_line :: proc(s: string, max_bytes: int) -> string {
	if len(s) <= max_bytes do return s
	cut := cut_utf8(s, max_bytes)
	if nl := strings.last_index_byte(cut, '\n'); nl > 0 {
		return cut[:nl + 1]
	}
	return cut
}

// Fast check whether any non-empty managed global instruction file exists for the given harness
// under <notes_root>/instructions/ (refusing symlinks, never touching ~/.pi or ~/.claude dotfiles).
@(private = "package")
rule_has_managed_instructions :: proc(harness: string) -> bool {
	idir := rule_instructions_dir(context.temp_allocator)
	if idir == "" || memory_is_symlink_path(idir) || !os.is_dir(idir) do return false
	for fname in rule_managed_files_for_harness(harness) {
		fpath := fmt.tprintf("%s/%s", idir, fname)
		text, exists, err := memory_read_text_nofollow(fpath, context.temp_allocator)
		if err == "" && exists && strings.trim_space(text) != "" {
			return true
		}
	}
	return false
}

// Loads managed global instruction files from <notes_root>/instructions/ for the target harness.
// Refuses symlinks, skips missing or whitespace-only files, redacts any secrets via memory_redact,
// never touches user dotfiles, shares budget fairly across multiple files so neither starves the
// other, and bounds output to MEMORY_INSTRUCTIONS_CONTEXT_MAX bytes cleanly at a newline/UTF-8 boundary.
@(private = "package")
rule_load_managed_instructions :: proc(harness: string, allocator := context.temp_allocator) -> (raw, formatted: string, truncated: bool) {
	idir := rule_instructions_dir(context.temp_allocator)
	if idir == "" || memory_is_symlink_path(idir) || !os.is_dir(idir) do return "", "", false

	Entry :: struct {
		name: string,
		text: string,
	}
	entries := make([dynamic]Entry, 0, 2, context.temp_allocator)
	files := rule_managed_files_for_harness(harness, context.temp_allocator)
	for fname in files {
		fpath := fmt.tprintf("%s/%s", idir, fname)
		text, exists, err := memory_read_text_nofollow(fpath, context.temp_allocator)
		if err != "" || !exists do continue
		if strings.trim_space(text) == "" do continue
		redacted := memory_redact(text, context.temp_allocator)
		if strings.trim_space(redacted) == "" do continue
		append(&entries, Entry{name = fname, text = redacted})
	}
	if len(entries) == 0 do return "", "", false

	header :: "# Deckhand Managed Instructions (user-approved rules)\n"
	overhead := len(header)
	for e in entries do overhead += len("\n## \n") + len(e.name) + 1
	avail := max(0, MEMORY_INSTRUCTIONS_CONTEXT_MAX - overhead)

	total_text := 0
	for e in entries do total_text += len(e.text)
	if total_text > avail {
		truncated = true
		if len(entries) == 2 {
			half := avail / 2
			b0, b1 := len(entries[0].text), len(entries[1].text)
			if b0 <= half {
				b1 = min(b1, avail - b0)
			} else if b1 <= half {
				b0 = min(b0, avail - b1)
			} else {
				b0 = half
				b1 = avail - half
			}
			entries[0].text = rule_truncate_utf8_line(entries[0].text, b0)
			entries[1].text = rule_truncate_utf8_line(entries[1].text, b1)
		} else {
			entries[0].text = rule_truncate_utf8_line(entries[0].text, avail)
		}
	}

	rb := strings.builder_make(context.temp_allocator)
	fb := strings.builder_make(context.temp_allocator)
	strings.write_string(&fb, header)
	for e, idx in entries {
		if idx > 0 do strings.write_byte(&rb, '\n')
		strings.write_string(&rb, e.text)
		if !strings.has_suffix(e.text, "\n") do strings.write_byte(&rb, '\n')

		fmt.sbprintf(&fb, "\n## %s\n", e.name)
		strings.write_string(&fb, e.text)
		if !strings.has_suffix(e.text, "\n") do strings.write_byte(&fb, '\n')
	}

	raw_str := strings.to_string(rb)
	fmt_str := strings.to_string(fb)
	if len(raw_str) > MEMORY_INSTRUCTIONS_CONTEXT_MAX || len(fmt_str) > MEMORY_INSTRUCTIONS_CONTEXT_MAX {
		truncated = true
	}
	raw_out := rule_truncate_utf8_line(raw_str, MEMORY_INSTRUCTIONS_CONTEXT_MAX)
	fmt_out := rule_truncate_utf8_line(fmt_str, MEMORY_INSTRUCTIONS_CONTEXT_MAX)
	if allocator == context.temp_allocator {
		return raw_out, fmt_out, truncated
	}
	return strings.clone(raw_out, allocator), strings.clone(fmt_out, allocator), truncated
}

@(private = "package")
rule_gen_id :: proc(prefix: string, allocator := context.temp_allocator) -> string {
	rnd: [4]u8
	crypto.rand_bytes(rnd[:])
	return fmt.aprintf("%s_%s", prefix, string(hex.encode(rnd[:], context.temp_allocator)), allocator = allocator)
}

@(private = "package")
rule_split_lines :: proc(raw: string, allocator := context.temp_allocator) -> [dynamic]string {
	out := make([dynamic]string, allocator)
	if raw == "" do return out
	trimmed := strings.trim_right(raw, "\r\n")
	if trimmed == "" do return out
	for ln in strings.split_lines(trimmed, context.temp_allocator) {
		append(&out, strings.clone(strings.trim_right(ln, "\r"), allocator))
	}
	return out
}
