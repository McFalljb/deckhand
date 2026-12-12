package core

// Atlas Phase 3.1a: Repo `AGENTS.md` diff proposals (`agents_md_propose`).
//
// Security & architectural invariants:
//   - Strict `.User_Here` (local user only) authority; refused to `.Panel`, `.Mod`, `.Control`,
//     `.Script`, and remote `.UI` (hub/web).
//   - Default mode (`apply = false`) is strictly read-only dry-run: returns a minimal unified
//     diff preview and `preview_digest = sha256(prev_raw || 0 || next_raw)` with ZERO disk writes,
//     and NEVER auto-commits or auto-pushes.
//   - Pins canonicalized, symlink-checked `project_root` via a single `dir_fd` for all reads,
//     exclusive baseline creation, atomic writes, and inode-checked rollback `unlinkat` (handles
//     APFS case-insensitive `agents.md` cleanly while refusing symlinks and parent-dir symlink
//     swaps; preview reads hard-linked `CLAUDE.md`/`AGENTS.md`, while `apply = true` refuses
//     hard-linked `AGENTS.md` with `st_nlink > 1` so atomic `renameat` never breaks links).
//   - Collects ONLY durable, `src:user_approved`, unlocked, non-superseded project-scoped
//     conventions from Deckhand Loaded (`MEMORY.md`) and Recall (`recall/lesson.md`,
//     `recall/fact.md`) whose `[scope: projects=...]` matches `project_root` without `harnesses=`
//     or `models=` qualifiers (excluding personal `USER.md` preferences, untrusted sources, and any
//     line failing `memory_scan_write_text_opts`), strips inline `[scope: ...]` and `^mem_...`
//     metadata, and deduplicates against existing `AGENTS.md` / `CLAUDE.md` lines using token
//     Jaccard >= 0.65.
//   - When `apply = true` is explicitly passed by the local user, requires `expected_digest != ""`
//     matching the freshly computed `preview_digest` before touching disk or the ledger, and
//     refuses hard-linked `AGENTS.md` (`st_nlink > 1`). Creates a brand-new `AGENTS.md` baseline
//     exclusively with `O_CREAT|O_EXCL|O_NOFOLLOW` on `dir_fd` (recording its `(st_dev, st_ino)`
//     so rollback `unlinkat` never deletes a concurrently replaced file), re-verifies `AGENTS.md`
//     immediately before `renameat`, preserves CRLF line endings when present, writes atomically,
//     and records a shared ledger entry (kind = `.Prompt`) with a
//     pre-write baseline snapshot so `Ledger_Undo` restores existing files to their prior contents
//     or reverts newly created files to an empty baseline.

import "core:crypto"
import "core:crypto/sha2"
import "core:encoding/hex"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"

// ---- command ----

Agents_Md_Propose :: struct {
	project_root:    string `cmd:"red=bytes"`,
	apply:           bool   `cmd:"omit"`,
	max_items:       int    `cmd:"omit,nonneg,max=50"`,
	expected_digest: string `cmd:"omit"`,
}

// ---- constants & state ----

AGENTS_MD_MAX_BYTES :: 256 * 1024
AGENTS_MD_DEFAULT_MAX_ITEMS :: 10
AGENTS_MD_MAX_ITEMS :: 50
AGENTS_MD_DEDUP_JACCARD :: 0.65
AGENTS_MD_ITEM_MIN_BYTES :: 8
AGENTS_MD_ITEM_MAX_BYTES :: 400
AGENTS_MD_HEADING :: "## Learned Conventions"

@(private = "file")
agents_md_mu: sync.Mutex

// ---- safe pinned-dirfd O_NOFOLLOW file I/O ----

// Opens and pins canonical `real_root` with O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC and verifies
// `fd_real_path(dir_fd) == real_root` to prevent parent-symlink TOCTOU.
@(private = "package")
agents_md_open_root_dirfd :: proc(real_root: string) -> (dir_fd: posix.FD, err: string) {
	if real_root == "" || !strings.has_prefix(real_root, "/") || strings.index_byte(real_root, 0) >= 0 {
		return -1, "invalid project_root"
	}
	cdir := strings.clone_to_cstring(real_root, context.temp_allocator)
	dir_fd = posix.open(cdir, {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if dir_fd < 0 {
		e := posix.errno()
		if e == .ELOOP do return -1, "refused symlink for project_root"
		return -1, fmt.tprintf("cannot open project_root: %s", posix.strerror(e))
	}
	st: posix.stat_t
	if posix.fstat(dir_fd, &st) != .OK || !posix.S_ISDIR(st.st_mode) {
		posix.close(dir_fd)
		return -1, "project_root is not a directory"
	}
	real_dir := strings.trim_right(fd_real_path(dir_fd), "/")
	if real_dir == "" || real_dir != real_root {
		posix.close(dir_fd)
		return -1, "project_root path verification failed"
	}
	return dir_fd, ""
}

@(private = "package")
Agents_Md_File_Id :: struct {
	valid: bool,
	dev:   posix.dev_t,
	ino:   posix.ino_t,
}

// Reads `filename` relative to an already-verified `dir_fd` using `openat(O_NOFOLLOW)` + `fstat`.
// Refuses symlinks (ELOOP), non-regular files, and files exceeding `max_bytes`, while working
// cleanly on APFS case-insensitive files (e.g. `agents.md`) and returning `nlink` so callers
// can allow preview reads on hard-linked `CLAUDE.md`/`AGENTS.md` while refusing atomic replace.
@(private = "file")
agents_md_read_from_dirfd :: proc(
	dir_fd: posix.FD,
	filename: string,
	max_bytes: int,
	allocator := context.temp_allocator,
) -> (text: string, exists: bool, nlink: u64, err: string) {
	if filename == "" || strings.contains(filename, "/") || strings.index_byte(filename, 0) >= 0 {
		return "", false, 0, "invalid filename"
	}
	cname := strings.clone_to_cstring(filename, context.temp_allocator)
	fd := posix.openat(dir_fd, cname, {.NOFOLLOW, .NONBLOCK, .CLOEXEC})
	if fd < 0 {
		e := posix.errno()
		if e == .ENOENT do return "", false, 0, ""
		if e == .ELOOP do return "", false, 0, fmt.tprintf("refused symlink: %s", filename)
		return "", false, 0, fmt.tprintf("cannot open %s: %s", filename, posix.strerror(e))
	}
	defer posix.close(fd)

	st: posix.stat_t
	if posix.fstat(fd, &st) != .OK || !posix.S_ISREG(st.st_mode) {
		return "", false, 0, fmt.tprintf("%s is not a regular file", filename)
	}
	if st.st_size < 0 || i64(st.st_size) > i64(max_bytes) {
		return "", false, 0, fmt.tprintf("%s exceeds %d-byte limit", filename, max_bytes)
	}
	nlink = u64(st.st_nlink)
	if st.st_size == 0 do return "", true, nlink, ""

	buf := make([]u8, int(st.st_size), allocator)
	got := 0
	for got < len(buf) {
		n := posix.read(fd, &buf[got], uint(len(buf)) - uint(got))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return "", false, 0, fmt.tprintf("cannot read %s", filename)
		}
		if n == 0 do break
		got += int(n)
	}
	return string(buf[:got]), true, nlink, ""
}

// Exclusively creates a brand-new empty `AGENTS.md` baseline inside the pinned `dir_fd` using
// O_CREAT|O_EXCL|O_NOFOLLOW|O_CLOEXEC (mode 0644), recording its `(st_dev, st_ino)` via `fstat`
// before closing so any rollback `unlinkat` can verify identity. Refuses EEXIST cleanly so a
// concurrently created user file or symlink is never overwritten.
@(private = "package")
agents_md_create_empty_baseline_excl :: proc(dir_fd: posix.FD) -> (file_id: Agents_Md_File_Id, ok: bool, err: string) {
	if dir_fd < 0 do return {}, false, "invalid directory descriptor"
	mode: posix.mode_t = {.IRUSR, .IWUSR, .IRGRP, .IROTH}
	fd := posix.openat(dir_fd, "AGENTS.md", {.WRONLY, .CREAT, .EXCL, .NOFOLLOW, .CLOEXEC}, mode)
	if fd < 0 {
		e := posix.errno()
		if e == .EEXIST {
			return {}, false, "AGENTS.md appeared concurrently; preview again"
		}
		if e == .ELOOP {
			return {}, false, "refused symlink for AGENTS.md"
		}
		return {}, false, fmt.tprintf("cannot create AGENTS.md baseline: %s", posix.strerror(e))
	}
	st: posix.stat_t
	if posix.fstat(fd, &st) != .OK {
		e := posix.errno()
		posix.close(fd)
		return {}, false, fmt.tprintf("cannot stat AGENTS.md baseline: %s", posix.strerror(e))
	}
	file_id = Agents_Md_File_Id{valid = true, dev = st.st_dev, ino = st.st_ino}
	_ = posix.fsync(fd)
	posix.close(fd)
	_ = posix.fsync(dir_fd)
	return file_id, true, ""
}

// Unlinks `AGENTS.md` inside pinned `dir_fd` ONLY if `fstatat(AT_SYMLINK_NOFOLLOW)` still
// matches the recorded `(st_dev, st_ino)`, so rollback never deletes a concurrently replaced file.
@(private = "package")
agents_md_unlink_if_same_inode :: proc(dir_fd: posix.FD, expected: Agents_Md_File_Id, body := "") -> bool {
	if dir_fd < 0 || !expected.valid do return false
	st: posix.stat_t
	if posix.fstatat(dir_fd, "AGENTS.md", &st, {.SYMLINK_NOFOLLOW}) != .OK {
		return false
	}
	raw, exists, links, err := agents_md_read_from_dirfd(dir_fd, "AGENTS.md", AGENTS_MD_MAX_BYTES, context.temp_allocator)
	if err != "" || !exists || links != 1 || raw != body || st.st_dev != expected.dev || st.st_ino != expected.ino {
		return false
	}
	return posix.unlinkat(dir_fd, "AGENTS.md", {}) == .OK
}

@(private = "file")
agents_md_write_all_fd :: proc(fd: posix.FD, data: []u8) -> bool {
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

// Atomically writes `AGENTS.md` inside an already-pinned `dir_fd` using O_NOFOLLOW,
// fstatat(AT_SYMLINK_NOFOLLOW), fsync, and renameat. Refuses symlinks, non-regular targets, and
// hard-linked targets (`st_nlink > 1`). When `check_prev` is true (existing file update), re-reads
// `AGENTS.md` via `dir_fd` immediately before `renameat` and refuses if bytes no longer equal
// `expected_prev_raw`. When `baseline_id.valid` is true (brand-new file update), verifies the
// empty baseline inode still matches immediately before `renameat`. Returns `written_id` (the
// `(st_dev, st_ino)` of the newly renamed file) for inode-checked rollback.
@(private = "package")
agents_md_write_atomic_nofollow_dirfd :: proc(
	dir_fd: posix.FD,
	body: string,
	check_prev := false,
	expected_prev_raw := "",
	baseline_id: Agents_Md_File_Id = {},
	rollback_id: Agents_Md_File_Id = {},
) -> (written_id: Agents_Md_File_Id, ok: bool, err: string) {
	if dir_fd < 0 do return {}, false, "invalid directory descriptor"
	if len(body) > AGENTS_MD_MAX_BYTES do return {}, false, "AGENTS.md exceeds 256 KiB limit"

	// Refuse symlink, non-regular, or hard-linked existing AGENTS.md; preserve safe mode bits.
	mode: posix.mode_t = {.IRUSR, .IWUSR, .IRGRP, .IROTH}
	st: posix.stat_t
	if posix.fstatat(dir_fd, "AGENTS.md", &st, {.SYMLINK_NOFOLLOW}) == .OK {
		if !posix.S_ISREG(st.st_mode) {
			return {}, false, "refused symlink or non-regular AGENTS.md"
		}
		if st.st_nlink > 1 {
			return {}, false, "AGENTS.md has multiple hard links; refusing atomic replace to avoid breaking links"
		}
		safe := st.st_mode & ({.IRUSR, .IWUSR, .IRGRP, .IROTH})
		if safe != {} do mode = safe | {.IRUSR, .IWUSR}
	} else if posix.errno() != .ENOENT {
		return {}, false, fmt.tprintf("cannot stat AGENTS.md: %s", posix.strerror(posix.errno()))
	}

	rnd: [8]u8
	crypto.rand_bytes(rnd[:])
	tmp_name := fmt.tprintf(".dh-agents-md-%s.tmp", string(hex.encode(rnd[:], context.temp_allocator)))
	ctmp := strings.clone_to_cstring(tmp_name, context.temp_allocator)
	tmp_fd := posix.openat(dir_fd, ctmp, {.WRONLY, .CREAT, .EXCL, .NOFOLLOW, .CLOEXEC}, mode)
	if tmp_fd < 0 {
		return {}, false, fmt.tprintf("cannot create temp AGENTS.md: %s", posix.strerror(posix.errno()))
	}

	good := agents_md_write_all_fd(tmp_fd, transmute([]u8)body)
	if good do _ = posix.fchmod(tmp_fd, mode)
	if good do good = posix.fsync(tmp_fd) == .OK
	tmp_st: posix.stat_t
	if good {
		if posix.fstat(tmp_fd, &tmp_st) == .OK {
			written_id = Agents_Md_File_Id{valid = true, dev = tmp_st.st_dev, ino = tmp_st.st_ino}
		} else {
			good = false
		}
	}
	posix.close(tmp_fd)
	if !good {
		posix.unlinkat(dir_fd, ctmp, {})
		return {}, false, "cannot write temp AGENTS.md"
	}

	// Re-check target right before renameat (closes symlink swap, hard-link, and concurrent-edit races).
	st2: posix.stat_t
	if posix.fstatat(dir_fd, "AGENTS.md", &st2, {.SYMLINK_NOFOLLOW}) == .OK {
		if !posix.S_ISREG(st2.st_mode) {
			posix.unlinkat(dir_fd, ctmp, {})
			return {}, false, "refused symlink or non-regular AGENTS.md"
		}
		if st2.st_nlink > 1 {
			posix.unlinkat(dir_fd, ctmp, {})
			return {}, false, "AGENTS.md has multiple hard links; refusing atomic replace to avoid breaking links"
		}
		if rollback_id.valid && (rollback_id.dev != st2.st_dev || rollback_id.ino != st2.st_ino) {
			posix.unlinkat(dir_fd, ctmp, {})
			return {}, false, "AGENTS.md replaced before rollback"
		}
		if baseline_id.valid && (st2.st_dev != baseline_id.dev || st2.st_ino != baseline_id.ino || st2.st_size != 0) {
			posix.unlinkat(dir_fd, ctmp, {})
			return {}, false, "AGENTS.md changed concurrently; preview again"
		}
	} else if posix.errno() != .ENOENT {
		posix.unlinkat(dir_fd, ctmp, {})
		return {}, false, "cannot verify AGENTS.md before rename"
	} else if check_prev || baseline_id.valid {
		posix.unlinkat(dir_fd, ctmp, {})
		return {}, false, "AGENTS.md changed concurrently; preview again"
	}

	if check_prev {
		cur_raw, cur_exists, cur_nlink, cur_err := agents_md_read_from_dirfd(dir_fd, "AGENTS.md", AGENTS_MD_MAX_BYTES, context.temp_allocator)
		if cur_err != "" || !cur_exists {
			posix.unlinkat(dir_fd, ctmp, {})
			return {}, false, "AGENTS.md changed concurrently; preview again"
		}
		if cur_nlink > 1 {
			posix.unlinkat(dir_fd, ctmp, {})
			return {}, false, "AGENTS.md has multiple hard links; refusing atomic replace to avoid breaking links"
		}
		if cur_raw != expected_prev_raw {
			posix.unlinkat(dir_fd, ctmp, {})
			return {}, false, "AGENTS.md changed concurrently; preview again"
		}
	}

	if posix.renameat(dir_fd, ctmp, dir_fd, "AGENTS.md") != .OK {
		e := fmt.tprintf("cannot replace AGENTS.md: %s", posix.strerror(posix.errno()))
		posix.unlinkat(dir_fd, ctmp, {})
		return {}, false, e
	}
	_ = posix.fsync(dir_fd)
	return written_id, true, ""
}

// ---- project_root validation ----

@(private = "file")
agents_md_resolve_project_root :: proc(raw_root: string) -> (real_root, canon_repo, err: string) {
	trimmed := strings.trim_right(strings.trim_space(raw_root), "/")
	if trimmed == "" do return "", "", "project_root is required"
	if !strings.has_prefix(trimmed, "/") || strings.index_byte(trimmed, 0) >= 0 {
		return "", "", "project_root must be an absolute path"
	}
	for seg in strings.split(trimmed, "/", context.temp_allocator) {
		if seg == ".." do return "", "", "project_root cannot contain parent traversal (..)"
	}
	if memory_is_symlink_path(trimmed) {
		return "", "", "refused symlink for project_root"
	}
	if !os.is_dir(trimmed) {
		return "", "", "project_root directory does not exist"
	}
	real_root = strings.trim_right(fs_real(trimmed), "/")
	if real_root == "" {
		return "", "", "cannot resolve project_root"
	}
	if settings_credential_name(real_root) {
		return "", "", "credential path refused for project_root"
	}
	if wt_verified(real_root) == "" {
		return "", "", "project_root must be an existing git repository"
	}
	canon_repo = scope_canonical_repo_root(real_root, context.temp_allocator)
	if canon_repo == "" do canon_repo = real_root
	return real_root, canon_repo, ""
}

// ---- convention collection & Jaccard deduplication ----

@(private = "file")
Agents_Md_Tokenized :: struct {
	norm:   string,
	tokens: []string,
}

@(private = "file")
agents_md_tokenize_doc :: proc(raw: string, out: ^[dynamic]Agents_Md_Tokenized) {
	if raw == "" do return
	in_fence := false
	for ln in strings.split_lines(raw, context.temp_allocator) {
		t := strings.trim_space(ln)
		if strings.has_prefix(t, "```") || strings.has_prefix(t, "~~~") {
			in_fence = !in_fence
			continue
		}
		if in_fence || t == "" || strings.has_prefix(t, "#") || strings.has_prefix(t, "<!--") {
			continue
		}
		norm := rule_normalize_line(t, context.temp_allocator)
		if len(norm) < 6 do continue
		toks := rule_tokenize(norm, drop_stop = true, allocator = context.temp_allocator)
		if len(toks) == 0 do continue
		append(out, Agents_Md_Tokenized{norm = norm, tokens = toks})
	}
}

@(private = "file")
agents_md_is_covered :: proc(norm: string, toks: []string, existing: []Agents_Md_Tokenized) -> bool {
	for ex in existing {
		if norm == ex.norm do return true
		_, jac := rule_token_overlap(toks, ex.tokens)
		if jac >= AGENTS_MD_DEDUP_JACCARD do return true
	}
	return false
}

// Strips any stray `^mem_<hex>` block-id references that might appear outside HTML comments.
@(private = "file")
agents_md_strip_mem_refs :: proc(s: string) -> string {
	if !strings.contains(s, "^mem_") do return s
	words := strings.fields(s, context.temp_allocator)
	kept := make([dynamic]string, 0, len(words), context.temp_allocator)
	for w in words {
		clean_w := strings.trim(w, "()[].,;")
		if strings.has_prefix(clean_w, "^mem_") && memory_id_ok(clean_w[1:]) {
			continue
		}
		append(&kept, w)
	}
	return strings.join(kept[:], " ", context.temp_allocator)
}

@(private = "file")
agents_md_scope_matches_repo :: proc(scope: Artifact_Scope, canon_repo: string) -> bool {
	if scope.invalid || len(scope.projects) == 0 || canon_repo == "" do return false
	// Repo AGENTS.md applies to every harness and model, so exclude harness- or model-scoped entries.
	if len(scope.harnesses) > 0 || len(scope.models) > 0 do return false
	for p in scope.projects {
		canon_p := scope_canonical_repo_root(p, context.temp_allocator)
		if canon_p == "" do continue
		if canon_repo == canon_p || (canon_p != "/" && strings.has_prefix(canon_repo, fmt.tprintf("%s/", canon_p))) {
			return true
		}
	}
	return false
}

// Collects ONLY durable, `src:user_approved`, unlocked, non-superseded project-scoped conventions
// from MEMORY.md, recall/lesson.md, and recall/fact.md (NEVER USER.md or recall/preference.md).
@(private = "file")
agents_md_collect_candidates :: proc(
	canon_repo: string,
	existing_docs: []Agents_Md_Tokenized,
	max_items: int,
	allocator := context.temp_allocator,
	out_ids: ^[dynamic]string = nil, // optional: ids of the selected entries (same order as `selected`)
) -> (selected: [dynamic]string, already_covered: int) {
	selected = make([dynamic]string, 0, max_items, allocator)
	mem_dir := memory_store_dir(context.temp_allocator)
	if mem_dir == "" || memory_is_symlink_path(mem_dir) || !os.is_dir(mem_dir) {
		return selected, 0
	}
	md := strings.trim_right(mem_dir, "/")
	recall_dir := fmt.tprintf("%s/recall", md)
	recall_ok := !memory_is_symlink_path(recall_dir) && os.is_dir(recall_dir)

	// Strictly MEMORY.md + recall/lesson.md + recall/fact.md (never USER.md or recall/preference.md).
	sources := [3]string{
		fmt.tprintf("%s/MEMORY.md", md),
		recall_ok ? fmt.tprintf("%s/lesson.md", recall_dir) : "",
		recall_ok ? fmt.tprintf("%s/fact.md", recall_dir) : "",
	}

	accepted_toks := make([dynamic]Agents_Md_Tokenized, 0, max_items, context.temp_allocator)

	for abs in sources {
		if abs == "" do continue
		raw, exists, rerr := memory_read_text_nofollow(abs, context.temp_allocator)
		if rerr != "" || !exists || raw == "" do continue

		for ln in strings.split_lines(raw, context.temp_allocator) {
			t := strings.trim_space(ln)
			if t == "" || strings.has_prefix(t, "#") || strings.has_prefix(t, "<!--") do continue
			if memory_line_is_superseded(t) do continue

			e, ok := memory_parse_entry_line(t)
			if !ok do continue
			if memory_line_is_superseded(e.text) do continue
			// Strict provenance & privacy gates:
			// - ONLY src:user_approved (excludes untrusted job/tool_output/web/pasted and unreviewed agent lines)
			// - Exclude personal preferences & locked entries
			if e.source != "user_approved" || memory_source_is_untrusted(e.source) do continue
			if e.kind == "preference" || e.locked do continue

			// Strict project scope gate: MUST have valid `[scope: projects=...]` matching this repo.
			sc, has_scope := scope_parse_inline_tag(e.text, context.temp_allocator)
			if !has_scope || !agents_md_scope_matches_repo(sc, canon_repo) do continue

			// Strip inline `[scope: ...]` and any stray `^mem_...` metadata.
			stripped := scope_strip_inline_tags(e.text, context.temp_allocator)
			if memory_line_is_superseded(stripped) do continue
			stripped = agents_md_strip_mem_refs(stripped)
			if memory_line_is_superseded(stripped) do continue
			clean := memory_clean_single_line(stripped)
			if len(clean) < AGENTS_MD_ITEM_MIN_BYTES || len(clean) > AGENTS_MD_ITEM_MAX_BYTES do continue

			// Security scan: refuse secrets, credentials, PEM keys, bidi/control Unicode, and prompt injection.
			if scan_err := memory_scan_write_text_opts(clean, AGENTS_MD_ITEM_MAX_BYTES, allow_tabs = false); scan_err != "" {
				continue
			}

			norm := rule_normalize_line(clean, context.temp_allocator)
			if len(norm) < 6 do continue
			toks := rule_tokenize(norm, drop_stop = true, allocator = context.temp_allocator)
			if len(toks) == 0 do continue

			if agents_md_is_covered(norm, toks, existing_docs) {
				already_covered += 1
				continue
			}
			if agents_md_is_covered(norm, toks, accepted_toks[:]) {
				continue
			}

			if len(selected) < max_items {
				append(&selected, strings.clone(clean, allocator))
				if out_ids != nil do append(out_ids, strings.clone(e.id, allocator))
				append(&accepted_toks, Agents_Md_Tokenized{norm = norm, tokens = toks})
			}
		}
	}

	return selected, already_covered
}

// ---- markdown insertion & minimal unified diff ----

@(private = "file")
agents_md_split_lines :: proc(raw: string, allocator := context.temp_allocator) -> [dynamic]string {
	out := make([dynamic]string, allocator)
	if raw == "" do return out
	norm, _ := strings.replace_all(raw, "\r\n", "\n", context.temp_allocator)
	norm = strings.trim_suffix(norm, "\n")
	if norm == "" do return out
	for ln in strings.split(norm, "\n", context.temp_allocator) {
		append(&out, strings.clone(ln, allocator))
	}
	return out
}

@(private = "file")
agents_md_build_update :: proc(
	existing_raw: string,
	items: []string,
	allocator := context.temp_allocator,
) -> (next_raw, unified_diff: string) {
	if len(items) == 0 {
		return existing_raw, ""
	}

	old_lines := agents_md_split_lines(existing_raw, context.temp_allocator)

	// Locate an existing `## Learned Conventions` section (outside code fences).
	in_fence := false
	sec_heading_idx := -1
	sec_last_content_idx := -1
	in_sec := false

	for ln, idx in old_lines {
		t := strings.trim_space(ln)
		if strings.has_prefix(t, "```") || strings.has_prefix(t, "~~~") {
			in_fence = !in_fence
			if in_sec do sec_last_content_idx = idx
			continue
		}
		if !in_fence && strings.has_prefix(t, "#") {
			low_h := strings.to_lower(strings.trim_left(t, "# \t"), context.temp_allocator)
			if sec_heading_idx < 0 && low_h == "learned conventions" {
				sec_heading_idx = idx
				sec_last_content_idx = idx
				in_sec = true
			} else if in_sec {
				in_sec = false
			}
			continue
		}
		if in_sec && t != "" {
			sec_last_content_idx = idx
		}
	}

	inserted := make([dynamic]string, 0, len(items) + 3, context.temp_allocator)
	insert_at := len(old_lines)

	if sec_heading_idx >= 0 {
		insert_at = sec_last_content_idx + 1
		if sec_last_content_idx == sec_heading_idx {
			if insert_at < len(old_lines) && strings.trim_space(old_lines[insert_at]) == "" {
				insert_at += 1
			} else {
				append(&inserted, "")
			}
		}
		for item in items {
			append(&inserted, fmt.tprintf("- %s", item))
		}
	} else {
		insert_at = len(old_lines)
		if len(old_lines) > 0 && strings.trim_space(old_lines[len(old_lines) - 1]) != "" {
			append(&inserted, "")
		}
		append(&inserted, AGENTS_MD_HEADING)
		append(&inserted, "")
		for item in items {
			append(&inserted, fmt.tprintf("- %s", item))
		}
	}

	// Compose next file content, preserving CRLF line endings when existing_raw uses CRLF.
	eol := strings.contains(existing_raw, "\r\n") ? "\r\n" : "\n"
	nb := strings.builder_make(allocator)
	wrote := 0
	for i in 0 ..< insert_at {
		if wrote > 0 do strings.write_string(&nb, eol)
		strings.write_string(&nb, old_lines[i])
		wrote += 1
	}
	for ins in inserted {
		if wrote > 0 do strings.write_string(&nb, eol)
		strings.write_string(&nb, ins)
		wrote += 1
	}
	for i in insert_at ..< len(old_lines) {
		if wrote > 0 do strings.write_string(&nb, eol)
		strings.write_string(&nb, old_lines[i])
		wrote += 1
	}
	if wrote > 0 do strings.write_string(&nb, eol)
	next_raw = strings.to_string(nb)

	// Compose minimal unified diff for this contiguous insertion.
	ctx_start := max(0, insert_at - 3)
	ctx_end := min(len(old_lines), insert_at + 3)
	old_count := ctx_end - ctx_start
	new_count := old_count + len(inserted)
	old_start := old_count == 0 ? 0 : ctx_start + 1
	new_start := new_count == 0 ? 0 : ctx_start + 1

	db := strings.builder_make(allocator)
	strings.write_string(&db, "--- a/AGENTS.md\n+++ b/AGENTS.md\n")
	fmt.sbprintf(&db, "@@ -%d,%d +%d,%d @@\n", old_start, old_count, new_start, new_count)
	for i in ctx_start ..< insert_at {
		strings.write_byte(&db, ' ')
		strings.write_string(&db, old_lines[i])
		strings.write_byte(&db, '\n')
	}
	for ins in inserted {
		strings.write_byte(&db, '+')
		strings.write_string(&db, ins)
		strings.write_byte(&db, '\n')
	}
	for i in insert_at ..< ctx_end {
		strings.write_byte(&db, ' ')
		strings.write_string(&db, old_lines[i])
		strings.write_byte(&db, '\n')
	}
	unified_diff = strings.to_string(db)
	return next_raw, unified_diff
}

@(private = "file")
agents_md_ledger_id :: proc(real_root: string, allocator := context.temp_allocator) -> string {
	ctx: sha2.Context_256
	sha2.init_256(&ctx)
	sha2.update(&ctx, transmute([]u8)real_root)
	digest: [sha2.DIGEST_SIZE_256]u8
	sha2.final(&ctx, digest[:])
	return fmt.aprintf("agents_md:%s", string(hex.encode(digest[:8], context.temp_allocator)), allocator = allocator)
}

// Compare-before-write digest: sha256(prev_raw || 0 || next_raw) as lowercase hex.
@(private = "package")
agents_md_preview_digest :: proc(prev_raw, next_raw: string, allocator := context.temp_allocator) -> string {
	ctx: sha2.Context_256
	sha2.init_256(&ctx)
	if len(prev_raw) > 0 {
		sha2.update(&ctx, transmute([]u8)prev_raw)
	}
	sep := [1]u8{0}
	sha2.update(&ctx, sep[:])
	if len(next_raw) > 0 {
		sha2.update(&ctx, transmute([]u8)next_raw)
	}
	digest: [sha2.DIGEST_SIZE_256]u8
	sha2.final(&ctx, digest[:])
	return strings.to_lower(string(hex.encode(digest[:], context.temp_allocator)), allocator)
}

// ---- shared dry-run plan (zero writes) ----

@(private = "file")
Agents_Md_Plan :: struct {
	prev_raw:        string,
	prev_exists:     bool,
	prev_nlink:      u64,
	selected:        [dynamic]string,
	selected_ids:    [dynamic]string,
	already_covered: int,
	next_raw:        string,
	diff:            string,
	preview_digest:  string,
}

// Reads AGENTS.md / CLAUDE.md through the pinned `dir_fd` and computes the dry-run diff + digest.
// Caller holds agents_md_mu and owns dir_fd.
@(private = "file")
agents_md_plan_locked :: proc(dir_fd: posix.FD, canon_repo: string, limit: int) -> (plan: Agents_Md_Plan, err: string) {
	prev_raw, prev_exists, prev_nlink, aerr := agents_md_read_from_dirfd(dir_fd, "AGENTS.md", AGENTS_MD_MAX_BYTES, context.temp_allocator)
	claude_raw, claude_exists, _, cerr := agents_md_read_from_dirfd(dir_fd, "CLAUDE.md", AGENTS_MD_MAX_BYTES, context.temp_allocator)

	if aerr != "" do return {}, aerr

	existing_docs := make([dynamic]Agents_Md_Tokenized, 0, 64, context.temp_allocator)
	if prev_exists && prev_raw != "" {
		agents_md_tokenize_doc(prev_raw, &existing_docs)
	}
	// Skip symlinked or missing CLAUDE.md silently (repos often symlink CLAUDE.md -> AGENTS.md).
	if cerr == "" && claude_exists && claude_raw != "" {
		agents_md_tokenize_doc(claude_raw, &existing_docs)
	}

	plan.prev_raw = prev_raw
	plan.prev_exists = prev_exists
	plan.prev_nlink = prev_nlink
	plan.selected_ids = make([dynamic]string, 0, limit, context.temp_allocator)
	plan.selected, plan.already_covered = agents_md_collect_candidates(canon_repo, existing_docs[:], limit, context.temp_allocator, &plan.selected_ids)
	plan.next_raw, plan.diff = agents_md_build_update(prev_raw, plan.selected[:], context.temp_allocator)
	plan.preview_digest = agents_md_preview_digest(prev_raw, plan.next_raw, context.temp_allocator)
	return plan, ""
}

// Read-only dry run for the weekly curator sweep on memory_sync_worker (PR 6 Hygiene (c)).
// Same collection, dedup and digest as `agents_md_propose` with apply = false; never writes.
@(private = "package")
agents_md_preview :: proc(project_root: string, max_items := AGENTS_MD_DEFAULT_MAX_ITEMS) -> (real_root: string, added: int, already_covered: int, diff: string, preview_digest: string, err: string, mem_ids: [dynamic]string) {
	root, canon_repo, rerr := agents_md_resolve_project_root(project_root)
	if rerr != "" do return "", 0, 0, "", "", rerr, nil
	if settings_credential_name(fmt.tprintf("%s/AGENTS.md", root)) do return "", 0, 0, "", "", "credential path refused", nil

	sync.lock(&agents_md_mu)
	defer sync.unlock(&agents_md_mu)

	dir_fd, derr := agents_md_open_root_dirfd(root)
	if derr != "" do return "", 0, 0, "", "", derr, nil
	defer posix.close(dir_fd)

	plan, perr := agents_md_plan_locked(dir_fd, canon_repo, max(1, min(max_items, AGENTS_MD_MAX_ITEMS)))
	if perr != "" do return "", 0, 0, "", "", perr, nil
	return root, len(plan.selected), plan.already_covered, plan.diff, plan.preview_digest, "", plan.selected_ids
}

// ---- command handler ----

agents_md_propose_apply :: proc(c: Agents_Md_Propose, caller: Caller) -> (Result, bool) {
	// Defense-in-depth: strict local user only (.User_Here).
	if !memory_is_local_user(caller) {
		return fail("only the local user can propose or apply AGENTS.md updates"), false
	}

	real_root, canon_repo, rerr := agents_md_resolve_project_root(c.project_root)
	if rerr != "" do return fail(rerr), false

	limit := c.max_items > 0 ? min(c.max_items, AGENTS_MD_MAX_ITEMS) : AGENTS_MD_DEFAULT_MAX_ITEMS

	sync.lock(&agents_md_mu)
	defer sync.unlock(&agents_md_mu)

	target_path := fmt.tprintf("%s/AGENTS.md", real_root)
	if settings_credential_name(target_path) {
		return fail("credential path refused"), false
	}

	// Pin canonical project_root dirfd once for both O_NOFOLLOW reads and writes (handles APFS
	// case-insensitive `agents.md` cleanly while refusing symlinks and parent-dir symlink swaps;
	// preview reads hard-linked `CLAUDE.md`/`AGENTS.md`, while apply refuses `st_nlink > 1`).
	dir_fd, derr := agents_md_open_root_dirfd(real_root)
	if derr != "" do return fail(derr), false
	defer posix.close(dir_fd)

	plan, perr := agents_md_plan_locked(dir_fd, canon_repo, limit)
	if perr != "" do return fail(perr), false
	prev_raw, prev_exists, prev_nlink := plan.prev_raw, plan.prev_exists, plan.prev_nlink
	selected, already_covered := plan.selected, plan.already_covered
	next_raw, diff, preview_digest := plan.next_raw, plan.diff, plan.preview_digest

	if c.apply {
		if c.expected_digest == "" || c.expected_digest != preview_digest {
			return fail("preview_digest mismatch — preview again before applying"), false
		}
		if prev_exists && prev_nlink > 1 {
			return fail("AGENTS.md has multiple hard links; refusing atomic replace to avoid breaking links"), false
		}
	}

	applied := false
	undoable := false
	change_id: u64 = 0
	ledger_id := ""

	if c.apply && len(selected) > 0 {
		if len(next_raw) > AGENTS_MD_MAX_BYTES {
			return fail("updated AGENTS.md would exceed 256 KiB limit"), false
		}

		lid := agents_md_ledger_id(real_root, context.temp_allocator)
		baseline_id: Agents_Md_File_Id

		d, begin_err := ledger_begin_admission()
		defer ledger_end_admission()
		if begin_err != "" do return fail(begin_err), false
		tracked, clean, _ := ledger_entry_verify(lid, target_path)
		baseline: Ledger_Record_Plan
		if !prev_exists || !tracked || !clean {
			base_why := prev_exists ? "pre-apply AGENTS.md snapshot" : "initial empty AGENTS.md baseline"
			baseline, begin_err = ledger_plan_batch(&d, []Ledger_Record_Item{{
				id = lid, kind = .Prompt, path = target_path, who = "baseline", why = base_why, diff_summary = "baseline",
			}}, []string{prev_raw})
			if begin_err != "" do return fail(begin_err), false
		}
		edit, plan_err := ledger_plan_batch(&d, []Ledger_Record_Item{{
			id = lid, kind = .Prompt, path = target_path, who = "user", why = "agents_md_propose apply",
			diff_summary = fmt.tprintf("AGENTS.md (+%d learned conventions)", len(selected)),
		}}, []string{next_raw})
		if plan_err != "" do return fail(plan_err), false
		if !prev_exists {
			bid, cok, cerr_excl := agents_md_create_empty_baseline_excl(dir_fd)
			if !cok do return fail(cerr_excl), false
			baseline_id = bid
		}
		if err := ledger_publish_batch(baseline); err != "" {
			if !prev_exists do _ = agents_md_unlink_if_same_inode(dir_fd, baseline_id)
			return fail(err), false
		}

		written_id, wok, werr := agents_md_write_atomic_nofollow_dirfd(
			dir_fd,
			next_raw,
			check_prev = prev_exists,
			expected_prev_raw = prev_raw,
			baseline_id = baseline_id,
		)
		if !wok {
			if !prev_exists {
				_ = agents_md_unlink_if_same_inode(dir_fd, baseline_id)
			}
			return fail(werr), false
		}

		if err := ledger_publish_batch(edit); err != "" {
			rolled_back := false
			if prev_exists {
				_, rolled_back, _ = agents_md_write_atomic_nofollow_dirfd(dir_fd, prev_raw, check_prev = true, expected_prev_raw = next_raw, rollback_id = written_id)
			} else {
				rolled_back = agents_md_unlink_if_same_inode(dir_fd, written_id, next_raw)
			}
			if !rolled_back do return fail(fmt.tprintf("%s; cannot safely restore AGENTS.md", err)), false
			return fail(err), false
		}
		entry := edit.entries[0]
		applied = true
		undoable = entry.prev_snapshot_path != ""
		change_id = entry.change_id
		ledger_id = lid
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"ok":true,"project_root":`)
	json_quote(&b, real_root)
	strings.write_string(&b, `,"target_path":`)
	json_quote(&b, target_path)
	fmt.sbprintf(&b, `,"added_count":%d,"already_covered":%d,"diff":`, len(selected), already_covered)
	json_quote(&b, diff)
	strings.write_string(&b, `,"preview_digest":`)
	json_quote(&b, preview_digest)
	fmt.sbprintf(&b, `,"applied":%v,"undoable":%v,"change_id":%d,"ledger_id":`, applied, undoable, change_id)
	json_quote(&b, ledger_id)
	strings.write_byte(&b, '}')

	return {ok = true, data = strings.to_string(b)}, false
}
