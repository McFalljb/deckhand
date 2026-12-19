package core

// Multi-file skill asset scanning, strict provenance trust manifests, atomic staging-dir
// export swaps, symlink-safe recursive cleanup, and deterministic harness launch helpers.
//
// Security invariants:
//   - Sibling assets (templates/, bin/, scripts/, references/, etc.) are ONLY ever exported
//     when their scanned SHA-256 manifest matches the explicitly trusted entry in
//     <data_dir>/skill-asset-manifests.json (for both user-owned and explicitly trusted
//     agent-authored skills; untrusted sibling files are NEVER exported).
//   - Every directory and file open uses O_NOFOLLOW; symlinks and non-regular files are refused.
//   - Credential filenames/directories (.env, *token*, *secret*, *credential*, auth.json,
//     oauth.json, settings_credential, credential_fd) are strictly refused.
//   - Recursive cleanup is strictly bounded inside <data_dir>/harness-skills/ and NEVER
//     follows symlinks.

import "base:runtime"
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

SKILL_ASSETS_MAX_FILES :: 64
SKILL_ASSETS_MAX_BYTES :: 2 * 1024 * 1024
SKILL_ASSETS_MAX_DEPTH :: 6
SKILL_CLEANUP_MAX_DEPTH :: 16
SKILL_CODEX_CATALOG_DEFAULT_UTF16 :: 2000

Skill_Asset_Entry :: struct {
	rel_path:   string,
	abs_path:   string,
	size:       i64,
	executable: bool,
	sha256:     string,
}

Skill_Asset_Scan :: struct {
	files:           [dynamic]Skill_Asset_Entry,
	total_bytes:     i64,
	manifest_sha256: string,
}

Skill_Asset_Manifest :: struct {
	manifest_sha256: string,
	file_count:      int,
	updated_ts:      i64,
}

Skill_Asset_Status :: struct {
	file_count:              int,
	total_bytes:             i64,
	has_assets:              bool,
	trusted:                 bool,
	dirty:                   bool,
	manifest_sha256:         string,
	trusted_manifest_sha256: string,
	err:                     string,
}

// ---- paths & hashing ----

@(private = "package")
skills_asset_manifests_path :: proc(allocator := context.temp_allocator) -> string {
	d := skills_data_base_dir(context.temp_allocator)
	if d == "" do return ""
	return fmt.aprintf("%s/skill-asset-manifests.json", d, allocator = allocator)
}

@(private = "package")
skill_project_hash :: proc(project_root: string, allocator := context.temp_allocator) -> string {
	norm := strings.trim_right(strings.trim_space(project_root), "/")
	if norm == "" do return ""
	ctx: sha2.Context_256
	sha2.init_256(&ctx)
	sha2.update(&ctx, transmute([]u8)norm)
	digest: [32]u8
	sha2.final(&ctx, digest[:])
	// 8 bytes = 16 lowercase hex chars.
	return string(hex.encode(digest[:8], allocator))
}

@(private = "package")
skill_is_proj_hash_dir :: proc(s: string) -> bool {
	if len(s) != 16 do return false
	for i in 0 ..< len(s) {
		c := s[i]
		if !((c >= '0' && c <= '9') || (c >= 'a' && c <= 'f')) do return false
	}
	return true
}

@(private = "file")
skill_is_ignored_metadata_name :: proc(name: string) -> bool {
	if name == ".DS_Store" || name == ".localized" do return true
	if strings.has_prefix(name, "._") do return true
	return false
}

@(private = "file")
skill_asset_is_credential_name :: proc(name: string, is_dir: bool) -> bool {
	low := strings.to_lower(name, context.temp_allocator)
	if is_dir {
		return secret_folder(low)
	}
	if secret_looking_name(low) do return true
	if strings.has_suffix(low, ".kdbx") do return true
	switch low {
	case "auth.json", "oauth.json", "mcp-auth.json", "models-store.json",
	     "credentials.json", ".credentials.json", ".claude.json", "acp_token.json":
		return true
	}
	return false
}

// ---- bounded, symlink-safe directory scanner ----

@(private = "file")
skill_scan_assets_walk :: proc(
	real_root: string,
	cur_dir: string,
	rel_prefix: string,
	depth: int,
	scan: ^Skill_Asset_Scan,
	allocator: runtime.Allocator,
) -> string {
	if depth > SKILL_ASSETS_MAX_DEPTH {
		return fmt.tprintf("skill assets exceed maximum directory depth (%d)", SKILL_ASSETS_MAX_DEPTH)
	}

	cdir := strings.clone_to_cstring(cur_dir, context.temp_allocator)
	dir_fd := posix.open(fio_c(cdir), {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if dir_fd < 0 {
		e := posix.errno()
		if e == .ELOOP do return "refused symlink directory in skill assets"
		return fmt.tprintf("cannot open skill directory: %s", posix.strerror(e))
	}
	dp := posix.fdopendir(dir_fd)
	if dp == nil {
		posix.close(dir_fd)
		return "cannot read skill directory"
	}
	defer posix.closedir(dp)

	names := make([dynamic]string, 0, 16, context.temp_allocator)
	for {
		ent := posix.readdir(dp)
		if ent == nil do break
		nm := strings.clone_from_cstring(cstring(&ent.d_name[0]), context.temp_allocator)
		if nm == "." || nm == ".." do continue
		if depth == 0 && strings.equal_fold(nm, "SKILL.md") do continue
		if skill_is_ignored_metadata_name(nm) do continue
		append(&names, nm)
	}
	slice.sort(names[:])

	for nm in names {
		full := fmt.tprintf("%s/%s", cur_dir, nm)
		rel := rel_prefix == "" ? nm : fmt.tprintf("%s/%s", rel_prefix, nm)

		cfull := strings.clone_to_cstring(full, context.temp_allocator)
		st: posix.stat_t
		if posix.lstat(fio_c(cfull), &st) != .OK {
			return fmt.tprintf("cannot stat skill asset %s", rel)
		}
		if posix.S_ISLNK(st.st_mode) {
			return fmt.tprintf("refused symlink in skill assets: %s", rel)
		}
		if posix.S_ISDIR(st.st_mode) {
			if skill_asset_is_credential_name(nm, is_dir = true) {
				return fmt.tprintf("refused credential directory in skill assets: %s", rel)
			}
			if werr := skill_scan_assets_walk(real_root, full, rel, depth + 1, scan, allocator); werr != "" {
				return werr
			}
			continue
		}
		if !posix.S_ISREG(st.st_mode) {
			return fmt.tprintf("refused non-regular file in skill assets: %s", rel)
		}
		if st.st_nlink > 1 {
			return fmt.tprintf("refused hard-linked file in skill assets: %s", rel)
		}
		if skill_asset_is_credential_name(nm, is_dir = false) {
			return fmt.tprintf("refused credential filename in skill assets: %s", rel)
		}

		if len(scan.files) >= SKILL_ASSETS_MAX_FILES {
			return fmt.tprintf("skill assets exceed maximum file count (%d)", SKILL_ASSETS_MAX_FILES)
		}

		fd := posix.open(fio_c(cfull), {.NOFOLLOW, .NONBLOCK, .CLOEXEC})
		if fd < 0 {
			e := posix.errno()
			if e == .ELOOP do return fmt.tprintf("refused symlink in skill assets: %s", rel)
			return fmt.tprintf("cannot open skill asset %s: %s", rel, posix.strerror(e))
		}
		fst: posix.stat_t
		if posix.fstat(fd, &fst) != .OK || !posix.S_ISREG(fst.st_mode) {
			posix.close(fd)
			return fmt.tprintf("refused non-regular file in skill assets: %s", rel)
		}
		if fst.st_nlink > 1 {
			posix.close(fd)
			return fmt.tprintf("refused hard-linked file in skill assets: %s", rel)
		}
		if fst.st_size < 0 || scan.total_bytes + i64(fst.st_size) > SKILL_ASSETS_MAX_BYTES {
			posix.close(fd)
			return fmt.tprintf("skill assets exceed maximum total size (%d bytes)", SKILL_ASSETS_MAX_BYTES)
		}

		ctx: sha2.Context_256
		sha2.init_256(&ctx)
		buf: [16384]u8
		file_bytes: i64 = 0
		read_err := ""
		for {
			n := posix.read(fd, &buf[0], len(buf))
			if n < 0 {
				if posix.errno() == .EINTR do continue
				read_err = fmt.tprintf("cannot read skill asset %s", rel)
				break
			}
			if n == 0 do break
			file_bytes += i64(n)
			if scan.total_bytes + file_bytes > SKILL_ASSETS_MAX_BYTES {
				read_err = fmt.tprintf("skill assets exceed maximum total size (%d bytes)", SKILL_ASSETS_MAX_BYTES)
				break
			}
			sha2.update(&ctx, buf[:n])
		}
		posix.close(fd)
		if read_err != "" do return read_err

		digest: [32]u8
		sha2.final(&ctx, digest[:])
		hex_digest := string(hex.encode(digest[:], allocator))
		exec := (.IXUSR in fst.st_mode) || (.IXGRP in fst.st_mode) || (.IXOTH in fst.st_mode)

		scan.total_bytes += file_bytes
		append(&scan.files, Skill_Asset_Entry{
			rel_path   = strings.clone(rel, allocator),
			abs_path   = strings.clone(full, allocator),
			size       = file_bytes,
			executable = exec,
			sha256     = hex_digest,
		})
	}
	return ""
}

// skill_scan_assets_walk's checks on the file snapshot (a gather: fsnap.odin), in its order and words,
// the bytes hashed from the snapshot's read (a credential's never in it: refused).
@(private = "file")
skill_scan_assets_snap :: proc(real_root, cur_dir, rel_prefix: string, depth: int, scan: ^Skill_Asset_Scan, allocator: runtime.Allocator) -> string {
	if depth > SKILL_ASSETS_MAX_DEPTH {
		return fmt.tprintf("skill assets exceed maximum directory depth (%d)", SKILL_ASSETS_MAX_DEPTH)
	}
	ents, ok := fsnap_list(cur_dir)
	if !ok do return "cannot read skill directory"
	names := make([dynamic]string, 0, 16, context.temp_allocator)
	for e in ents {
		if depth == 0 && strings.equal_fold(e.name, "SKILL.md") do continue
		if skill_is_ignored_metadata_name(e.name) do continue
		append(&names, e.name)
	}
	slice.sort(names[:])
	for nm in names {
		full := fmt.tprintf("%s/%s", cur_dir, nm)
		rel := rel_prefix == "" ? nm : fmt.tprintf("%s/%s", rel_prefix, nm)
		kind, link, _ := path_lstat(full)
		if kind == .Missing do return fmt.tprintf("cannot stat skill asset %s", rel)
		if link do return fmt.tprintf("refused symlink in skill assets: %s", rel)
		if kind == .Dir {
			if skill_asset_is_credential_name(nm, is_dir = true) do return fmt.tprintf("refused credential directory in skill assets: %s", rel)
			if werr := skill_scan_assets_snap(real_root, full, rel, depth + 1, scan, allocator); werr != "" do return werr
			continue
		}
		if kind != .File do return fmt.tprintf("refused non-regular file in skill assets: %s", rel)
		// (the walk checks the link count here, from lstat: below, from the read's fstat)
		if skill_asset_is_credential_name(nm, is_dir = false) do return fmt.tprintf("refused credential filename in skill assets: %s", rel)
		if len(scan.files) >= SKILL_ASSETS_MAX_FILES do return fmt.tprintf("skill assets exceed maximum file count (%d)", SKILL_ASSETS_MAX_FILES)
		r := path_read(full, true, SKILL_ASSETS_MAX_BYTES)
		if r.errno == .ELOOP do return fmt.tprintf("refused symlink in skill assets: %s", rel)
		if r.errno != .NONE do return fmt.tprintf("cannot open skill asset %s: %s", rel, posix.strerror(r.errno))
		if !r.stat_ok || !r.regular do return fmt.tprintf("refused non-regular file in skill assets: %s", rel)
		if r.links > 1 do return fmt.tprintf("refused hard-linked file in skill assets: %s", rel)
		if r.stamp.size < 0 || scan.total_bytes + r.stamp.size > SKILL_ASSETS_MAX_BYTES {
			return fmt.tprintf("skill assets exceed maximum total size (%d bytes)", SKILL_ASSETS_MAX_BYTES)
		}
		if r.refused != "" do return fmt.tprintf("refused credential in skill assets: %s", rel)
		if !r.read_ok do return fmt.tprintf("cannot read skill asset %s", rel)
		digest: [32]u8
		ctx: sha2.Context_256
		sha2.init_256(&ctx)
		sha2.update(&ctx, transmute([]u8)r.text)
		sha2.final(&ctx, digest[:])
		scan.total_bytes += i64(len(r.text))
		append(&scan.files, Skill_Asset_Entry{
			rel_path   = strings.clone(rel, allocator),
			abs_path   = strings.clone(full, allocator),
			size       = i64(len(r.text)),
			executable = r.stamp.mode & 0o111 != 0,
			sha256     = string(hex.encode(digest[:], allocator)),
		})
	}
	return ""
}

@(private = "package")
skill_scan_assets :: proc(skill_dir: string, allocator := context.temp_allocator) -> (scan: Skill_Asset_Scan, err: string) {
	scan.files = make([dynamic]Skill_Asset_Entry, 0, 8, allocator)
	if skill_dir == "" do return scan, "skill directory is empty"
	if memory_is_symlink_path(skill_dir) do return scan, "refused symlink skill directory"
	if path_kind(skill_dir) != .Dir do return scan, "skill directory does not exist"
	real_root := strings.trim_right(fs_real(skill_dir), "/")
	if real_root == "" do return scan, "cannot resolve skill directory"

	walk := fsnap_reading ? skill_scan_assets_snap : skill_scan_assets_walk // a gather: the file snapshot's
	if werr := walk(real_root, real_root, "", 0, &scan, allocator); werr != "" {
		return scan, werr
	}

	slice.sort_by(scan.files[:], proc(a, b: Skill_Asset_Entry) -> bool {
		return a.rel_path < b.rel_path
	})

	if len(scan.files) > 0 {
		mctx: sha2.Context_256
		sha2.init_256(&mctx)
		for f in scan.files {
			line := fmt.tprintf("%s\x00%s\x00%s\n", f.rel_path, f.executable ? "1" : "0", f.sha256)
			sha2.update(&mctx, transmute([]u8)line)
		}
		mdigest: [32]u8
		sha2.final(&mctx, mdigest[:])
		scan.manifest_sha256 = string(hex.encode(mdigest[:], allocator))
	}
	return scan, ""
}

// ---- trusted asset manifest store (<data_dir>/skill-asset-manifests.json) ----

@(private = "package")
skills_asset_manifests_load_locked :: proc(allocator := context.temp_allocator, path_override := "", read_error: ^bool = nil) -> map[string]Skill_Asset_Manifest {
	out := make(map[string]Skill_Asset_Manifest, 16, allocator)
	p := path_override != "" ? path_override : skills_asset_manifests_path(context.temp_allocator)
	if p == "" do return out
	raw, exists, rerr := memory_read_text_nofollow(p, context.temp_allocator)
	if rerr == "" && !exists do return out
	if read_error != nil do read_error^ = true
	if rerr != "" || strings.trim_space(raw) == "" do return out
	val, perr := jg.parse_string(raw, allocator = context.temp_allocator)
	if perr != nil do return out
	root, ok := val.(json.Object)
	if !ok do return out
	if read_error != nil do read_error^ = false
	for k, v in root {
		if !skill_name_ok(k) do continue
		o, is_obj := v.(json.Object)
		if !is_obj do continue
		m: Skill_Asset_Manifest
		if ms, mok := o["manifest_sha256"].(json.String); mok {
			m.manifest_sha256 = strings.clone(string(ms), allocator)
		}
		if fc, fok := o["file_count"].(json.Integer); fok && fc >= 0 {
			m.file_count = int(fc)
		} else if fcf, ffok := o["file_count"].(json.Float); ffok && fcf >= 0 {
			m.file_count = int(fcf)
		}
		if ts, tok := o["updated_ts"].(json.Integer); tok && ts >= 0 {
			m.updated_ts = i64(ts)
		} else if tsf, tfok := o["updated_ts"].(json.Float); tfok && tsf >= 0 {
			m.updated_ts = i64(tsf)
		}
		if m.manifest_sha256 != "" && m.file_count > 0 {
			out[strings.clone(k, allocator)] = m
		}
	}
	return out
}

@(private = "package")
skills_asset_manifests_format_json :: proc(manifests: map[string]Skill_Asset_Manifest, allocator := context.temp_allocator) -> string {
	keys := make([dynamic]string, 0, len(manifests), context.temp_allocator)
	for k in manifests do append(&keys, k)
	slice.sort(keys[:])

	b := strings.builder_make(allocator)
	strings.write_byte(&b, '{')
	for k, i in keys {
		if i > 0 do strings.write_byte(&b, ',')
		m := manifests[k]
		json_quote(&b, k)
		strings.write_string(&b, `:{"manifest_sha256":`)
		json_quote(&b, m.manifest_sha256)
		fmt.sbprintf(&b, `,"file_count":%d,"updated_ts":%d}}`, m.file_count, m.updated_ts)
	}
	strings.write_string(&b, "}\n")
	return strings.to_string(b)
}

@(private = "package")
skills_asset_manifests_save_locked :: proc(manifests: map[string]Skill_Asset_Manifest) -> (ok: bool, err: string) {
	base := skills_data_base_dir(context.temp_allocator)
	if base == "" do return false, "data directory is not available"
	p := skills_asset_manifests_path(context.temp_allocator)
	return memory_write_atomic(base, p, skills_asset_manifests_format_json(manifests, context.temp_allocator))
}

// Records the current sibling assets of a user-owned skill as trusted in
// <data_dir>/skill-asset-manifests.json and re-syncs harness exports.
// Refuses agent-authored skills and any skill directory containing symlinks or credentials.
@(private = "package")
skill_assets_trust_slug :: proc(slug: string, allocator := context.temp_allocator, expected_manifest_sha256 := "") -> (manifest_sha256: string, file_count: int, err: string) {
	if !skill_name_ok(slug) do return "", 0, "invalid skill name"

	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)

	raw_dir := skills_store_dir(context.temp_allocator)
	if raw_dir == "" do return "", 0, "skills directory is not configured"
	sdir, derr := memory_ensure_dir_nofollow(raw_dir)
	if derr != "" do return "", 0, derr

	skill_dir := fmt.tprintf("%s/%s", sdir, slug)
	if memory_is_symlink_path(skill_dir) do return "", 0, "refused symlink skill directory"
	skill_md := fmt.tprintf("%s/SKILL.md", skill_dir)
	if ledger_reserved(fmt.tprintf("skill:%s", slug), skill_md) do return "", 0, "skill Undo is pending"
	raw_md, exists, rerr := memory_read_text_nofollow(skill_md, context.temp_allocator)
	if rerr != "" do return "", 0, rerr
	if !exists do return "", 0, fmt.tprintf("skill %q not found", slug)

	meta, _, fm_ok, fm_err := skill_parse_frontmatter(raw_md, context.temp_allocator)
	if !fm_ok do return "", 0, fm_err
	if meta.created_by != "user" && meta.created_by != "agent" {
		return "", 0, "skill has unsupported created_by provenance"
	}

	scan, serr := skill_scan_assets(skill_dir, context.temp_allocator)
	if serr != "" do return "", 0, serr
	if expected_manifest_sha256 != "" && scan.manifest_sha256 != expected_manifest_sha256 {
		return "", 0, "skill assets changed since trust request (expected_manifest_sha256 mismatch)"
	}

	manifests := skills_asset_manifests_load_locked(context.temp_allocator)
	if len(scan.files) == 0 {
		delete_key(&manifests, slug)
	} else {
		manifests[slug] = Skill_Asset_Manifest{
			manifest_sha256 = scan.manifest_sha256,
			file_count      = len(scan.files),
			updated_ts      = time.time_to_unix(time.now()),
		}
	}
	if sok, swerr := skills_asset_manifests_save_locked(manifests); !sok {
		return "", 0, swerr
	}
	if _, sync_err := skills_sync_harnesses_locked(); sync_err != "" {
		return "", 0, sync_err
	}
	return strings.clone(scan.manifest_sha256, allocator), len(scan.files), ""
}

@(private = "package")
skill_assets_status_locked :: proc(
	slug, skill_dir, created_by: string,
	manifests: map[string]Skill_Asset_Manifest,
	allocator := context.temp_allocator,
) -> Skill_Asset_Status {
	st: Skill_Asset_Status
	if skill_dir == "" || path_kind(skill_dir) != .Dir do return st

	scan, serr := skill_scan_assets(skill_dir, context.temp_allocator)
	if serr != "" {
		st.err = strings.clone(serr, allocator)
		return st
	}
	st.file_count = len(scan.files)
	st.total_bytes = scan.total_bytes
	st.has_assets = len(scan.files) > 0
	st.manifest_sha256 = strings.clone(scan.manifest_sha256, allocator)

	if created_by != "user" && created_by != "agent" {
		st.trusted = false
		st.dirty = false
		return st
	}

	if m, has := manifests[slug]; has {
		st.trusted_manifest_sha256 = strings.clone(m.manifest_sha256, allocator)
		if st.has_assets && m.manifest_sha256 == scan.manifest_sha256 && m.file_count == len(scan.files) {
			st.trusted = true
			st.dirty = false
		} else if st.has_assets {
			st.trusted = false
			st.dirty = true
		}
	} else if st.has_assets {
		st.trusted = false
		st.dirty = true
	}
	return st
}

// Reports sibling asset counts, trust state, and whether disk assets differ from the
// trusted manifest in <data_dir>/skill-asset-manifests.json.
@(private = "package")
skill_assets_status :: proc(slug, skill_dir, created_by: string, allocator := context.temp_allocator) -> Skill_Asset_Status {
	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)
	manifests := skills_asset_manifests_load_locked(context.temp_allocator)
	return skill_assets_status_locked(slug, skill_dir, created_by, manifests, allocator)
}

// ---- symlink-safe recursive cleanup & atomic staging-dir swap ----

@(private = "file")
skill_remove_tree_nofollow_depth :: proc(real_export_root, target_dir: string, depth: int) {
	if depth > SKILL_CLEANUP_MAX_DEPTH do return
	if target_dir == "" || real_export_root == "" do return
	if skills_path_has_dotdot(target_dir) do return

	// Verify parent is strictly inside real_export_root.
	parent := strings.trim_right(filepath.dir(target_dir), "/")
	real_parent := strings.trim_right(fs_real(parent), "/")
	if real_parent == "" do return
	if real_parent != real_export_root && !strings.has_prefix(real_parent, fmt.tprintf("%s/", real_export_root)) {
		return
	}

	ctarget := strings.clone_to_cstring(target_dir, context.temp_allocator)
	st: posix.stat_t
	if posix.lstat(ctarget, &st) != .OK do return
	// NEVER follow or unlink a symlink target's contents.
	if posix.S_ISLNK(st.st_mode) do return
	if !posix.S_ISDIR(st.st_mode) {
		_ = posix.unlink(ctarget)
		return
	}

	dir_fd := posix.open(ctarget, {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if dir_fd < 0 do return
	dp := posix.fdopendir(dir_fd)
	if dp == nil {
		posix.close(dir_fd)
		return
	}
	children := make([dynamic]string, 0, 16, context.temp_allocator)
	for {
		ent := posix.readdir(dp)
		if ent == nil do break
		nm := strings.clone_from_cstring(cstring(&ent.d_name[0]), context.temp_allocator)
		if nm == "." || nm == ".." do continue
		append(&children, nm)
	}
	posix.closedir(dp)

	for nm in children {
		child := fmt.tprintf("%s/%s", target_dir, nm)
		cchild := strings.clone_to_cstring(child, context.temp_allocator)
		cst: posix.stat_t
		if posix.lstat(cchild, &cst) != .OK do continue
		if posix.S_ISLNK(cst.st_mode) {
			// Unlink only the symlink entry itself inside our owned directory, never descend.
			_ = posix.unlink(cchild)
		} else if posix.S_ISDIR(cst.st_mode) {
			skill_remove_tree_nofollow_depth(real_export_root, child, depth + 1)
		} else {
			_ = posix.unlink(cchild)
		}
	}
	_ = posix.rmdir(ctarget)
}

@(private = "package")
skill_remove_tree_nofollow :: proc(real_export_root, target_dir: string) {
	skill_remove_tree_nofollow_depth(real_export_root, target_dir, 0)
}

// Tests only: a path ending in this is left in place, as one that cannot be removed would be.
@(private = "package")
purge_test_refuse: string

// A permanent delete's removal (skill_purge, adoption_purge): target, inside real_root (a folder
// the caller has checked is Deckhand's), and everything in it, at any depth. Iterative (a deep tree
// cannot run out of stack) and never following a symlink: one is unlinked, never descended. A
// read-only folder in it (a package cache's 0555) is made the owner's to empty first. What still
// cannot be removed (another user's file, an immutable one) stays, and so do the folders holding it.
@(private = "package")
purge_remove_tree_nofollow :: proc(real_root, target: string) {
	if target == "" || real_root == "" || skills_path_has_dotdot(target) do return
	real_parent := strings.trim_right(fs_real(strings.trim_right(filepath.dir(target), "/")), "/")
	if real_parent == "" || (real_parent != real_root && !strings.has_prefix(real_parent, fmt.tprintf("%s/", real_root))) do return
	Item :: struct {
		path:   string,
		listed: bool, // its entries are on the stack above it: rmdir when it is on top again
	}
	stack := make([dynamic]Item, 0, 16, context.temp_allocator)
	append(&stack, Item{path = target})
	for len(stack) > 0 {
		top := len(stack) - 1
		path := stack[top].path
		cpath := strings.clone_to_cstring(path, context.temp_allocator)
		if stack[top].listed {
			_ = posix.rmdir(cpath)
			pop(&stack)
			continue
		}
		stack[top].listed = true
		when ODIN_TEST {
			if purge_test_refuse != "" && strings.has_suffix(path, purge_test_refuse) {
				pop(&stack)
				continue
			}
		}
		st: posix.stat_t
		if posix.lstat(cpath, &st) != .OK {
			pop(&stack)
			continue
		}
		if !posix.S_ISDIR(st.st_mode) { 	// a file, or a symlink itself
			_ = posix.unlink(cpath)
			pop(&stack)
			continue
		}
		// a folder of the tree being deleted: the owner may list and empty it (never through a symlink)
		if st.st_mode & posix.S_IRWXU != posix.S_IRWXU do _ = posix.fchmodat(posix.AT_FDCWD, cpath, posix.S_IRWXU, {.SYMLINK_NOFOLLOW})
		dir_fd := posix.open(cpath, {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
		if dir_fd < 0 {
			pop(&stack)
			continue
		}
		dp := posix.fdopendir(dir_fd)
		if dp == nil {
			posix.close(dir_fd)
			pop(&stack)
			continue
		}
		for {
			ent := posix.readdir(dp)
			if ent == nil do break
			nm := string(cstring(&ent.d_name[0]))
			if nm == "." || nm == ".." do continue
			append(&stack, Item{path = fmt.tprintf("%s/%s", path, nm)})
		}
		posix.closedir(dp)
	}
}

// Removes what an earlier permanent delete left in real_root (.purge-*: a crash between its rename
// and its removal, or files it could not remove then).
@(private = "package")
purge_sweep_leftovers :: proc(real_root: string) {
	entries, _ := os.read_all_directory_by_path(real_root, context.temp_allocator)
	for e in entries do if strings.has_prefix(e.name, ".purge-") do purge_remove_tree_nofollow(real_root, fmt.tprintf("%s/%s", real_root, e.name))
}

@(private = "file")
skill_write_file_nofollow_mode :: proc(path: string, data: []u8, mode: posix.mode_t) -> (ok: bool, err: string) {
	cpath := strings.clone_to_cstring(path, context.temp_allocator)
	fd := posix.open(cpath, {.WRONLY, .CREAT, .EXCL, .NOFOLLOW, .CLOEXEC}, mode)
	if fd < 0 {
		return false, fmt.tprintf("cannot create exported file: %s", posix.strerror(posix.errno()))
	}
	rest := data
	write_ok := true
	for len(rest) > 0 {
		n := posix.write(fd, raw_data(rest), uint(len(rest)))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			write_ok = false
			break
		}
		rest = rest[n:]
	}
	if write_ok && posix.fsync(fd) != .OK {
		write_ok = false
	}
	posix.close(fd)
	if !write_ok {
		_ = posix.unlink(cpath)
		return false, "failed writing exported skill file"
	}
	return true, ""
}

@(private = "package")
skill_copy_verified_asset_nofollow :: proc(src_path, dst_path, expected_sha256: string, executable: bool, created: ^Ledger_Target = nil) -> (ok: bool, err: string) {
	csrc := strings.clone_to_cstring(src_path, context.temp_allocator)
	sfd := posix.open(csrc, {.NOFOLLOW, .NONBLOCK, .CLOEXEC})
	if sfd < 0 do return false, "cannot open source skill asset"
	defer posix.close(sfd)

	fst: posix.stat_t
	if posix.fstat(sfd, &fst) != .OK || !posix.S_ISREG(fst.st_mode) {
		return false, "source skill asset is not a regular file"
	}
	if fst.st_nlink > 1 {
		return false, "refused hard-linked file in skill assets"
	}
	if fst.st_size < 0 || i64(fst.st_size) > SKILL_ASSETS_MAX_BYTES {
		return false, "source skill asset exceeds size cap"
	}

	data := make([]u8, int(fst.st_size), context.temp_allocator)
	got := 0
	for got < len(data) {
		n := posix.read(sfd, &data[got], uint(len(data)) - uint(got))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return false, "cannot read source skill asset"
		}
		if n == 0 do break
		got += int(n)
	}
	data = data[:got]

	ctx: sha2.Context_256
	sha2.init_256(&ctx)
	if len(data) > 0 do sha2.update(&ctx, data)
	digest: [32]u8
	sha2.final(&ctx, digest[:])
	actual_hex := string(hex.encode(digest[:], context.temp_allocator))
	if actual_hex != expected_sha256 {
		return false, "skill asset changed during export (digest mismatch)"
	}

	mode: posix.mode_t = executable ? {.IRUSR, .IWUSR, .IXUSR} : {.IRUSR, .IWUSR}
	if created != nil {
		original, why := ledger_capture_target(dst_path)
		if why != "" || original.digest != "missing" do return false, "asset destination changed"
		created^, why = ledger_install(original, string(data), restore_mode = mode)
		return why == "", why
	}
	return skill_write_file_nofollow_mode(dst_path, data, mode)
}

@(private = "package")
skill_mkdir_rel_nofollow :: proc(base_dir, rel_dir: string, owned: ^[dynamic]Adoption_Object = nil) -> (ok: bool, err: string) {
	if rel_dir == "" || rel_dir == "." do return true, ""
	cur := base_dir
	for seg in strings.split(rel_dir, "/", context.temp_allocator) {
		if seg == "" || seg == "." || seg == ".." do return false, "invalid asset relative path"
		cur = fmt.tprintf("%s/%s", cur, seg)
		ccur := strings.clone_to_cstring(cur, context.temp_allocator)
		st: posix.stat_t
		if posix.lstat(ccur, &st) == .OK {
			if posix.S_ISLNK(st.st_mode) || !posix.S_ISDIR(st.st_mode) {
				return false, "refused non-directory in export staging path"
			}
			continue
		}
		if posix.mkdir(ccur, {.IRUSR, .IWUSR, .IXUSR}) != .OK {
			if owned != nil || posix.errno() != .EEXIST {
				return false, fmt.tprintf("cannot create export staging subdir: %s", posix.strerror(posix.errno()))
			}
		} else if owned != nil {
			t, err := adoption_capture(cur)
			if err != "" do return false, err
			append(owned, t)
		}
	}
	return true, ""
}

@(private = "file")
skill_export_dir_matches :: proc(dest_dir, skill_md_content: string, desired_assets: []Skill_Asset_Entry) -> bool {
	dest_md := fmt.tprintf("%s/SKILL.md", dest_dir)
	st: posix.stat_t
	if posix.lstat(strings.clone_to_cstring(dest_md, context.temp_allocator), &st) != .OK {
		return false
	}
	if posix.S_ISLNK(st.st_mode) || !posix.S_ISREG(st.st_mode) || (.IXUSR in st.st_mode) {
		return false
	}
	cur_md, exists, rerr := memory_read_text_nofollow(dest_md, context.temp_allocator)
	if rerr != "" || !exists || cur_md != skill_md_content {
		return false
	}
	cur_scan, serr := skill_scan_assets(dest_dir, context.temp_allocator)
	if serr != "" || len(cur_scan.files) != len(desired_assets) {
		return false
	}
	for i in 0 ..< len(desired_assets) {
		a := cur_scan.files[i]
		b := desired_assets[i]
		if a.rel_path != b.rel_path || a.executable != b.executable || a.sha256 != b.sha256 {
			return false
		}
	}
	return true
}

// Builds `<parent_dir>/<slug>/` into a sibling temp staging directory inside `parent_dir`
// and swaps it atomically into place, recursively removing the replaced directory.
// Copies sibling assets ONLY when `created_by == "user"` and the scanned manifest matches
// `manifests[slug]`. Skips the rewrite cleanly when the existing export dir already matches
// byte-for-byte with the same file set and executable modes (preserving mtimes/inodes).
@(private = "package")
skill_export_dir_atomic :: proc(
	real_export_root: string,
	real_parent_dir: string,
	slug: string,
	skill_md_content: string,
	src_skill_dir: string,
	created_by: string,
	manifests: map[string]Skill_Asset_Manifest,
) -> (ok: bool, err: string) {
	if !skill_name_ok(slug) do return false, "invalid skill slug"
	if real_parent_dir != real_export_root && !strings.has_prefix(real_parent_dir, fmt.tprintf("%s/", real_export_root)) {
		return false, "refused export outside harness-skills root"
	}

	dest_dir := fmt.tprintf("%s/%s", real_parent_dir, slug)
	cdest := strings.clone_to_cstring(dest_dir, context.temp_allocator)
	dst_st: posix.stat_t
	dest_exists := false
	if posix.lstat(cdest, &dst_st) == .OK {
		if posix.S_ISLNK(dst_st.st_mode) {
			return false, "refused symlink at skill export target"
		}
		if !posix.S_ISDIR(dst_st.st_mode) {
			return false, "refused non-directory at skill export target"
		}
		dest_exists = true
	}

	// Determine trusted sibling assets once so we can both short-circuit identical exports
	// and copy verified files during staging without scanning twice.
	desired_assets: []Skill_Asset_Entry
	if (created_by == "user" || created_by == "agent") && src_skill_dir != "" {
		if trusted, has_trusted := manifests[slug]; has_trusted {
			scan, serr := skill_scan_assets(src_skill_dir, context.temp_allocator)
			if serr == "" && len(scan.files) > 0 &&
			   scan.manifest_sha256 == trusted.manifest_sha256 &&
			   len(scan.files) == trusted.file_count {
				desired_assets = scan.files[:]
			}
		}
	}

	if dest_exists && skill_export_dir_matches(dest_dir, skill_md_content, desired_assets) {
		return true, ""
	}

	rnd: [6]u8
	crypto.rand_bytes(rnd[:])
	tag := string(hex.encode(rnd[:], context.temp_allocator))
	stage_dir := fmt.tprintf("%s/.stage-%s-%s", real_parent_dir, slug, tag)
	cstage := strings.clone_to_cstring(stage_dir, context.temp_allocator)
	if posix.mkdir(cstage, {.IRUSR, .IWUSR, .IXUSR}) != .OK {
		return false, fmt.tprintf("cannot create staging dir: %s", posix.strerror(posix.errno()))
	}

	stage_cleanup := true
	defer if stage_cleanup {
		skill_remove_tree_nofollow(real_export_root, stage_dir)
	}

	// 1. Write clean harness-facing SKILL.md (0600, O_NOFOLLOW).
	stage_md := fmt.tprintf("%s/SKILL.md", stage_dir)
	if wok, werr := skill_write_file_nofollow_mode(stage_md, transmute([]u8)skill_md_content, {.IRUSR, .IWUSR}); !wok {
		return false, werr
	}

	// 2. For user-owned skills with a matching trusted manifest, copy verified sibling assets.
	for asset in desired_assets {
		rel_dir := filepath.dir(asset.rel_path)
		if rel_dir != "" && rel_dir != "." {
			if mok, merr := skill_mkdir_rel_nofollow(stage_dir, rel_dir); !mok {
				return false, merr
			}
		}
		dst_asset := fmt.tprintf("%s/%s", stage_dir, asset.rel_path)
		if cok, cerr := skill_copy_verified_asset_nofollow(asset.abs_path, dst_asset, asset.sha256, asset.executable); !cok {
			return false, cerr
		}
	}

	// 3. Swap staging dir into dest_dir atomically.
	if !dest_exists {
		if posix.rename(cstage, cdest) != 0 {
			return false, fmt.tprintf("cannot install exported skill dir: %s", posix.strerror(posix.errno()))
		}
		stage_cleanup = false
		return true, ""
	}

	old_dir := fmt.tprintf("%s/.old-%s-%s", real_parent_dir, slug, tag)
	cold := strings.clone_to_cstring(old_dir, context.temp_allocator)
	if posix.rename(cdest, cold) != 0 {
		return false, fmt.tprintf("cannot rotate previous skill export dir: %s", posix.strerror(posix.errno()))
	}
	if posix.rename(cstage, cdest) != 0 {
		e := posix.strerror(posix.errno())
		_ = posix.rename(cold, cdest)
		return false, fmt.tprintf("cannot swap skill export dir: %s", e)
	}
	stage_cleanup = false
	skill_remove_tree_nofollow(real_export_root, old_dir)
	return true, ""
}

// Cleans up stale skill dirs (and any leftover `.stage-*`/`.old-*` temp dirs) under a
// skills parent dir (e.g. `harness-skills/pi` or `harness-skills/claude-plugin/skills`).
@(private = "package")
skill_cleanup_stale_exports :: proc(real_export_root, real_parent_dir: string, keep: map[string]Skill_Record) {
	cdir := strings.clone_to_cstring(real_parent_dir, context.temp_allocator)
	dir_fd := posix.open(cdir, {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if dir_fd < 0 do return
	dp := posix.fdopendir(dir_fd)
	if dp == nil {
		posix.close(dir_fd)
		return
	}
	entries := make([dynamic]string, 0, 16, context.temp_allocator)
	for {
		ent := posix.readdir(dp)
		if ent == nil do break
		nm := strings.clone_from_cstring(cstring(&ent.d_name[0]), context.temp_allocator)
		if nm == "." || nm == ".." do continue
		append(&entries, nm)
	}
	posix.closedir(dp)

	for nm in entries {
		is_temp := strings.has_prefix(nm, ".stage-") || strings.has_prefix(nm, ".old-")
		if !is_temp && !skill_name_ok(nm) do continue
		if !is_temp && (nm in keep) do continue
		stale_dir := fmt.tprintf("%s/%s", real_parent_dir, nm)
		st: posix.stat_t
		if posix.lstat(strings.clone_to_cstring(stale_dir, context.temp_allocator), &st) != .OK ||
		   posix.S_ISLNK(st.st_mode) || !posix.S_ISDIR(st.st_mode) {
			continue
		}
		skill_remove_tree_nofollow(real_export_root, stale_dir)
	}
}

// Cleans up stale `<proj-hash>` directories under `pi-projects/` or `claude-projects/`.
@(private = "package")
skill_cleanup_stale_project_dirs :: proc(real_export_root, real_proj_parent: string, keep_hashes: map[string]bool) {
	cdir := strings.clone_to_cstring(real_proj_parent, context.temp_allocator)
	dir_fd := posix.open(cdir, {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if dir_fd < 0 do return
	dp := posix.fdopendir(dir_fd)
	if dp == nil {
		posix.close(dir_fd)
		return
	}
	entries := make([dynamic]string, 0, 16, context.temp_allocator)
	for {
		ent := posix.readdir(dp)
		if ent == nil do break
		nm := strings.clone_from_cstring(cstring(&ent.d_name[0]), context.temp_allocator)
		if nm == "." || nm == ".." do continue
		append(&entries, nm)
	}
	posix.closedir(dp)

	for nm in entries {
		if !skill_is_proj_hash_dir(nm) do continue
		if keep_hashes[nm] do continue
		stale_dir := fmt.tprintf("%s/%s", real_proj_parent, nm)
		st: posix.stat_t
		if posix.lstat(strings.clone_to_cstring(stale_dir, context.temp_allocator), &st) != .OK ||
		   posix.S_ISLNK(st.st_mode) || !posix.S_ISDIR(st.st_mode) {
			continue
		}
		skill_remove_tree_nofollow(real_export_root, stale_dir)
	}
}

// Unlike best-effort stale cleanup, Undo needs proof that a previously
// delivered path no longer exists. A symlink, an unreadable parent or a
// failed removal is not absence. All calls run under skills_mu.
@(private = "file")
skill_withdraw_from :: proc(root, dir, slug: string) -> bool {
	path := fmt.tprintf("%s/%s", dir, slug)
	cp := strings.clone_to_cstring(path, context.temp_allocator)
	st: posix.stat_t
	if posix.lstat(cp, &st) != .OK do return posix.errno() == .ENOENT
	if !posix.S_ISDIR(st.st_mode) || fs_real(dir) != dir do return false
	skill_remove_tree_nofollow(root, path)
	return posix.lstat(cp, &st) != .OK && posix.errno() == .ENOENT && ledger_sync_dir(path)
}

@(private = "package")
skill_withdraw_exports_locked :: proc(slug: string) -> bool {
	base := skills_harness_export_root()
	if base == "" || memory_is_symlink_path(base) do return false
	root := fs_real_resolve(base)
	for rel in ([]string{"pi", "pi-explicit", "codex", "claude-plugin/skills", "copilot-plugin/skills", "agy-plugin/skills"}) {
		if !skill_withdraw_from(root, fmt.tprintf("%s/%s", root, rel), slug) do return false
	}
	for harness in ([]string{"pi", "pi-explicit", "claude", "copilot", "agy", "claude-assigned", "copilot-assigned"}) {
		parent := fmt.tprintf("%s/%s-projects", root, harness)
		fd := posix.open(strings.clone_to_cstring(parent, context.temp_allocator), {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
		if fd < 0 {
			if posix.errno() == .ENOENT do continue
			return false
		}
		d := posix.fdopendir(fd)
		if d == nil {
			posix.close(fd)
			return false
		}
		defer posix.closedir(d)
		for {
			posix.set_errno(nil)
			ent := posix.readdir(d)
			if ent == nil {
				if posix.errno() != nil do return false
				break
			}
			hash := string(cstring(&ent.d_name[0]))
			if !skill_is_proj_hash_dir(hash) do continue
			suffix := harness == "pi" || harness == "pi-explicit" ? "" : "/skills"
			if !skill_withdraw_from(root, fmt.tprintf("%s/%s%s", parent, hash, suffix), slug) do return false
		}
	}
	return true
}

@(private = "package")
skills_mount_ready_locked :: proc(root, dir: string, held: []string) -> bool {
	if memory_is_symlink_path(dir) || fs_real_resolve(dir) != dir do return false
	for slug in held do if !skill_withdraw_from(root, dir, slug) do return false
	return true
}

// ---- launch resolution helpers (ready for Phase 2b) ----

@(private = "file")
skills_dir_has_exported_skills :: proc(dir: string) -> bool {
	if dir == "" || memory_is_symlink_path(dir) || !os.is_dir(dir) do return false
	cdir := strings.clone_to_cstring(dir, context.temp_allocator)
	dir_fd := posix.open(cdir, {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if dir_fd < 0 do return false
	dp := posix.fdopendir(dir_fd)
	if dp == nil {
		posix.close(dir_fd)
		return false
	}
	defer posix.closedir(dp)

	for {
		ent := posix.readdir(dp)
		if ent == nil do break
		nm := strings.clone_from_cstring(cstring(&ent.d_name[0]), context.temp_allocator)
		if !skill_name_ok(nm) do continue
		md := fmt.tprintf("%s/%s/SKILL.md", dir, nm)
		st: posix.stat_t
		if posix.lstat(strings.clone_to_cstring(md, context.temp_allocator), &st) == .OK &&
		   !posix.S_ISLNK(st.st_mode) && posix.S_ISREG(st.st_mode) {
			return true
		}
	}
	return false
}

@(private = "file")
skills_claude_plugin_ready :: proc(plugin_dir: string) -> bool {
	if plugin_dir == "" || memory_is_symlink_path(plugin_dir) || !os.is_dir(plugin_dir) do return false
	manifest := fmt.tprintf("%s/.claude-plugin/plugin.json", plugin_dir)
	st: posix.stat_t
	if posix.lstat(strings.clone_to_cstring(manifest, context.temp_allocator), &st) != .OK ||
	   posix.S_ISLNK(st.st_mode) || !posix.S_ISREG(st.st_mode) {
		return false
	}
	return skills_dir_has_exported_skills(fmt.tprintf("%s/skills", plugin_dir))
}

@(private = "package")
skills_canonical_cwd :: proc(cwd: string, allocator := context.temp_allocator) -> string {
	trimmed := strings.trim_right(strings.trim_space(cwd), "/")
	if trimmed == "" do return ""
	canon := scope_canonical_repo_root(trimmed, context.temp_allocator)
	if canon != "" do return strings.clone(strings.trim_right(canon, "/"), allocator)
	real := strings.trim_right(fs_real(trimmed), "/")
	if real != "" do return strings.clone(real, allocator)
	return strings.clone(trimmed, allocator)
}

@(private = "file")
skills_find_project_export_dir :: proc(
	projects_parent: string,
	cwd: string,
	check_fn: proc(string) -> bool,
	allocator: runtime.Allocator,
) -> string {
	if cwd == "" || projects_parent == "" do return ""
	canon := skills_canonical_cwd(cwd, context.temp_allocator)
	if canon == "" do return ""

	// Check canonical repo root first (handles git repos, subdirs inside git repos, and linked worktrees).
	if h := skill_project_hash(canon, context.temp_allocator); h != "" {
		cand := fmt.tprintf("%s/%s", projects_parent, h)
		if check_fn(cand) do return strings.clone(cand, allocator)
	}

	// Fallback for subdirectories of non-git project roots: walk up ancestors (bounded).
	cur := canon
	for _ in 0 ..< 16 {
		parent := strings.trim_right(filepath.dir(cur), "/")
		if parent == "" || parent == cur || parent == "/" do break
		cur = parent
		if h := skill_project_hash(cur, context.temp_allocator); h != "" {
			cand := fmt.tprintf("%s/%s", projects_parent, h)
			if check_fn(cand) do return strings.clone(cand, allocator)
		}
	}
	return ""
}

@(private = "file")
skills_copilot_plugin_ready :: proc(plugin_dir: string) -> bool {
	if plugin_dir == "" || !os.is_dir(plugin_dir) || memory_is_symlink_path(plugin_dir) do return false
	manifest := fmt.tprintf("%s/plugin.json", strings.trim_right(plugin_dir, "/"))
	if !os.is_file(manifest) || memory_is_symlink_path(manifest) do return false
	return skills_dir_has_exported_skills(fmt.tprintf("%s/skills", strings.trim_right(plugin_dir, "/")))
}

// Returns the deterministic harness-skills directories to pass at launch time for a
// given harness ("pi" | "claude" | "codex" | "copilot") and working directory `cwd`.
skills_launch_dirs_for :: proc(harness: string, cwd: string, allocator := context.temp_allocator, profile_dirs: ^[dynamic]string = nil, pi_blocked: ^bool = nil, tools: ^Catalog_Launch = nil, tab_id: u64 = 0) -> (dirs: []string) {
	h := scope_normalize_harness(harness)
	if h == "" do return nil
	exp_root := skills_harness_export_root(context.temp_allocator)
	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)
	held, ready := ledger_held_skills()
	if h == "pi" && !agy_withdraw_pi_plugins_locked(held[:], ready) {
		if pi_blocked != nil do pi_blocked^ = true
		return nil
	}
	if !ready || exp_root == "" || memory_is_symlink_path(exp_root) || (tools != nil && tools.failed) do return nil
	if h == "pi" && profile_dirs != nil && !os.is_dir(fmt.tprintf("%s/pi-explicit", exp_root)) && os.is_dir(skills_store_dir()) {
		// First start after upgrading may precede the background sync.
		_, _ = skills_sync_harnesses_locked()
	}
	real_exp := strings.trim_right(fs_real(exp_root), "/")
	if real_exp == "" do real_exp = fs_real_resolve(exp_root)

	out := make([dynamic]string, 0, 2, allocator)
	pi_project := ""
	switch h {
	case "pi":
		append(&out, fmt.aprintf("%s/pi", real_exp, allocator = allocator))
		pi_project = skills_find_project_export_dir(fmt.tprintf("%s/pi-projects", real_exp), cwd, skills_dir_has_exported_skills, allocator)
		if pi_project != "" do append(&out, pi_project)
	case "claude":
		gdir := fmt.tprintf("%s/claude-plugin", real_exp)
		if skills_claude_plugin_ready(gdir) {
			append(&out, strings.clone(gdir, allocator))
		}
		if pdir := skills_find_project_export_dir(fmt.tprintf("%s/claude-projects", real_exp), cwd, skills_claude_plugin_ready, allocator); pdir != "" {
			append(&out, pdir)
		}
	case "codex":
		gdir := fmt.tprintf("%s/codex", real_exp)
		if skills_dir_has_exported_skills(gdir) {
			append(&out, strings.clone(gdir, allocator))
		}
	case "copilot":
		gdir := fmt.tprintf("%s/copilot-plugin", real_exp)
		if skills_copilot_plugin_ready(gdir) {
			append(&out, strings.clone(gdir, allocator))
		}
		if pdir := skills_find_project_export_dir(fmt.tprintf("%s/copilot-projects", real_exp), cwd, skills_copilot_plugin_ready, allocator); pdir != "" {
			append(&out, pdir)
		}
	}
	#reverse for dir, i in out {
		mount := h == "pi" || h == "codex" ? dir : fmt.tprintf("%s/skills", dir)
		if !skills_mount_ready_locked(real_exp, mount, held[:]) {
			ordered_remove(&out, i)
			continue
		}
		if h == "pi" && profile_dirs != nil do append(profile_dirs, dir)
		if !skills_dir_has_exported_skills(mount) do ordered_remove(&out, i)
	}
	if h == "pi" {
		// A tab outlives graduation and Undo. Grant both checked project
		// directories even when one has not been created yet. Only populated
		// ordinary mounts above ever reach --skill.
		explicit := fmt.tprintf("%s/pi-explicit-projects", real_exp)
		matching := skills_find_project_export_dir(explicit, cwd, skills_dir_has_exported_skills, allocator)
		candidates := make([dynamic]string, context.temp_allocator)
		append(&candidates, fmt.tprintf("%s/pi-explicit", real_exp))
		// Non-git subdirectories may inherit an ancestor's scoped export.
		for hash in ([]string{skill_project_hash(skills_canonical_cwd(cwd)), filepath.base(pi_project), filepath.base(matching)}) {
			if !skill_is_proj_hash_dir(hash) do continue
			append(&candidates, fmt.tprintf("%s/pi-projects/%s", real_exp, hash), fmt.tprintf("%s/%s", explicit, hash))
		}
		for dir in candidates {
			if profile_dirs != nil && slice.contains(profile_dirs^[:], dir) do continue
			if !skills_mount_ready_locked(real_exp, dir, held[:]) do continue
			if profile_dirs != nil do append(profile_dirs, strings.clone(dir, allocator))
		}
	}
	if tools != nil {
		filtered := make([dynamic]string, allocator)
		assignment := Skill_Assignment{harness = h == "claude" ? "claude" : "copilot"}
		for dir, i in out {
			mount := h == "pi" ? dir : fmt.tprintf("%s/skills", dir)
			entries, err := os.read_all_directory_by_path(mount, context.temp_allocator)
			if err != nil do continue
			keep := make([dynamic]string, context.temp_allocator)
			omitted := false
			for e in entries {
				if !skill_name_ok(e.name) || e.type != .Directory do continue
				if catalog_omits(tools, fmt.tprintf("skill:%s", e.name)) {
					omitted = true
				} else do append(&keep, e.name)
			}
			if !omitted {
				append(&filtered, dir)
			} else if len(keep) > 0 {
				slice.sort(keep[:])
				if h == "pi" {
					// pi accepts a checked skill folder as well as a whole root.
					for name in keep do append(&filtered, fmt.aprintf("%s/%s", dir, name, allocator = allocator))
				} else if staged := skills_assigned_plugin_locked(real_exp, dir, h, tools.workspace, keep[:], held[:]); staged != "" {
					assignment.mounts[i] = ui_view_hash(staged)
					append(&filtered, strings.clone(staged, allocator))
				}
			}
		}
		if tab_id != 0 && assignment.mounts != {} do skills_assignment_pin_locked(tab_id, assignment)
		return filtered[:]
	}
	return out[:]
}

@(private = "file")
skills_utf16_len :: proc(s: string) -> int {
	n := 0
	for r in s {
		n += r > 0xFFFF ? 2 : 1
	}
	return n
}

@(private = "file")
skills_sanitize_catalog_text :: proc(s: string, allocator := context.temp_allocator) -> string {
	out, _ := strings.replace_all(s, "</deckhand_skills>", "[tag]", allocator)
	out, _ = strings.replace_all(out, "<deckhand_skills>", "[tag]", allocator)
	return out
}

// Builds a compact, UTF-16-bounded `<deckhand_skills>` catalog for Codex SessionStart,
// covering active global and `cwd`-matching project-scoped Codex skills.
// Prioritization: project-scoped first, then pinned, then higher usage_count, then slug order.
skills_codex_catalog :: proc(cwd: string, max_utf16_chars: int = SKILL_CODEX_CATALOG_DEFAULT_UTF16, allocator := context.temp_allocator, workspace := "") -> string {
	if max_utf16_chars <= 0 do return ""

	records, serr := skills_list_records(context.temp_allocator)
	if serr != "" || len(records) == 0 do return ""

	proj_root := cwd != "" ? skills_canonical_cwd(cwd, context.temp_allocator) : ""
	exp_root := skills_harness_export_root(context.temp_allocator)
	real_exp := exp_root != "" ? strings.trim_right(fs_real(exp_root), "/") : ""
	if real_exp == "" do real_exp = strings.trim_right(exp_root, "/")

	Codex_Cat_Item :: struct {
		name:       string,
		desc:       string,
		path:       string,
		is_project: bool,
		pinned:     bool,
		usage:      int,
	}

	f, _, _, err := catalog_load()
	if err != "" do return ""
	ws := workspace != "" ? workspace : strings.trim_right(cwd, "/")
	items := make([dynamic]Codex_Cat_Item, 0, len(records), context.temp_allocator)
	for rec in records {
		if rec.effective_status != "active" do continue
		if rec.meta.scope.invalid do continue
		if len(rec.meta.scope.models) > 0 do continue
		if !scope_matches(rec.meta.scope, proj_root, "codex", "") do continue
		if !catalog_skill_on(&f, rec.meta, ws, "codex") do continue

		is_proj := len(rec.meta.scope.projects) > 0
		skill_path := rec.abs_path
		if !is_proj && real_exp != "" {
			exp_md := fmt.tprintf("%s/codex/%s/SKILL.md", real_exp, rec.meta.name)
			if os.is_file(exp_md) {
				skill_path = exp_md
			}
		}
		if skill_path == "" do continue

		clean_desc := skills_sanitize_catalog_text(strings.trim_space(one_line(memory_redact(rec.meta.description, context.temp_allocator), context.temp_allocator)), context.temp_allocator)
		desc := cut_utf8(clean_desc, 160)
		clean_path := skills_sanitize_catalog_text(skill_path, context.temp_allocator)
		append(&items, Codex_Cat_Item{
			name       = rec.meta.name,
			desc       = desc,
			path       = clean_path,
			is_project = is_proj,
			pinned     = rec.meta.pinned,
			usage      = rec.meta.usage_count,
		})
	}
	if len(items) == 0 do return ""

	slice.sort_by(items[:], proc(a, b: Codex_Cat_Item) -> bool {
		if a.is_project != b.is_project do return a.is_project
		if a.pinned != b.pinned do return a.pinned
		if a.usage != b.usage do return a.usage > b.usage
		return a.name < b.name
	})

	OPEN_TAG :: "<deckhand_skills>\n"
	CLOSE_TAG :: "</deckhand_skills>"
	overhead := skills_utf16_len(OPEN_TAG) + skills_utf16_len(CLOSE_TAG)
	if max_utf16_chars <= overhead do return ""

	b := strings.builder_make(allocator)
	strings.write_string(&b, OPEN_TAG)
	used := overhead
	included := 0

	for it, idx in items {
		line := it.desc != "" ? fmt.tprintf("- %s: %s (%s)\n", it.name, it.desc, it.path) : fmt.tprintf("- %s (%s)\n", it.name, it.path)
		line_u16 := skills_utf16_len(line)
		rem_after := len(items) - idx - 1

		reserve_u16 := 0
		if rem_after > 0 {
			note_after := fmt.tprintf("- ... (+%d more skills)\n", rem_after)
			reserve_u16 = skills_utf16_len(note_after)
		}

		if used + line_u16 + reserve_u16 <= max_utf16_chars {
			strings.write_string(&b, line)
			used += line_u16
			included += 1
		} else {
			if included > 0 {
				omitted := len(items) - included
				note := fmt.tprintf("- ... (+%d more skills)\n", omitted)
				note_u16 := skills_utf16_len(note)
				if used + note_u16 <= max_utf16_chars {
					strings.write_string(&b, note)
					used += note_u16
				}
			}
			break
		}
	}

	if included == 0 {
		strings.builder_destroy(&b)
		return ""
	}
	strings.write_string(&b, CLOSE_TAG)
	return strings.to_string(b)
}

// Builds a compact, UTF-16-bounded `<deckhand_project_skills>` catalog for Antigravity SessionStart,
// covering active `cwd`-matching project-scoped `agy` skills (global `agy` skills are natively
// discovered by `agy` via `<profile>/config/plugins/deckhand-skills/skills/`).
skills_agy_project_catalog :: proc(cwd: string, max_utf16_chars: int = SKILL_CODEX_CATALOG_DEFAULT_UTF16, allocator := context.temp_allocator) -> string {
	if max_utf16_chars <= 0 || cwd == "" do return ""

	records, serr := skills_list_records(context.temp_allocator)
	if serr != "" || len(records) == 0 do return ""

	proj_root := skills_canonical_cwd(cwd, context.temp_allocator)
	if proj_root == "" do return ""
	phash := skill_project_hash(proj_root, context.temp_allocator)

	exp_root := skills_harness_export_root(context.temp_allocator)
	real_exp := exp_root != "" ? strings.trim_right(fs_real(exp_root), "/") : ""
	if real_exp == "" do real_exp = strings.trim_right(exp_root, "/")

	Agy_Cat_Item :: struct {
		name:   string,
		desc:   string,
		path:   string,
		pinned: bool,
		usage:  int,
	}

	f, _, _, err := catalog_load()
	if err != "" do return ""
	items := make([dynamic]Agy_Cat_Item, 0, len(records), context.temp_allocator)
	for rec in records {
		if rec.effective_status != "active" do continue
		if rec.meta.scope.invalid do continue
		if len(rec.meta.scope.models) > 0 do continue
		if len(rec.meta.scope.projects) == 0 do continue
		if !scope_matches(rec.meta.scope, proj_root, "agy", "") || !catalog_skill_on(&f, rec.meta, "", "agy") do continue

		skill_path := rec.abs_path
		if real_exp != "" && phash != "" {
			exp_md := fmt.tprintf("%s/agy-projects/%s/skills/%s/SKILL.md", real_exp, phash, rec.meta.name)
			if os.is_file(exp_md) {
				skill_path = exp_md
			}
		}
		if skill_path == "" do continue

		clean_desc := skills_sanitize_catalog_text(strings.trim_space(one_line(memory_redact(rec.meta.description, context.temp_allocator), context.temp_allocator)), context.temp_allocator)
		clean_desc, _ = strings.replace_all(clean_desc, "</deckhand_project_skills>", "[tag]", context.temp_allocator)
		clean_desc, _ = strings.replace_all(clean_desc, "<deckhand_project_skills>", "[tag]", context.temp_allocator)
		desc := cut_utf8(clean_desc, 160)
		clean_path := skills_sanitize_catalog_text(skill_path, context.temp_allocator)
		append(&items, Agy_Cat_Item{
			name   = rec.meta.name,
			desc   = desc,
			path   = clean_path,
			pinned = rec.meta.pinned,
			usage  = rec.meta.usage_count,
		})
	}
	if len(items) == 0 do return ""

	slice.sort_by(items[:], proc(a, b: Agy_Cat_Item) -> bool {
		if a.pinned != b.pinned do return a.pinned
		if a.usage != b.usage do return a.usage > b.usage
		return a.name < b.name
	})

	OPEN_TAG :: "<deckhand_project_skills>\n"
	CLOSE_TAG :: "</deckhand_project_skills>"
	overhead := skills_utf16_len(OPEN_TAG) + skills_utf16_len(CLOSE_TAG)
	if max_utf16_chars <= overhead do return ""

	b := strings.builder_make(allocator)
	strings.write_string(&b, OPEN_TAG)
	used := overhead
	included := 0

	for it, idx in items {
		line := it.desc != "" ? fmt.tprintf("- %s: %s (%s)\n", it.name, it.desc, it.path) : fmt.tprintf("- %s (%s)\n", it.name, it.path)
		line_u16 := skills_utf16_len(line)
		rem_after := len(items) - idx - 1

		reserve_u16 := 0
		if rem_after > 0 {
			note_after := fmt.tprintf("- ... (+%d more skills)\n", rem_after)
			reserve_u16 = skills_utf16_len(note_after)
		}

		if used + line_u16 + reserve_u16 <= max_utf16_chars {
			strings.write_string(&b, line)
			used += line_u16
			included += 1
		} else {
			if included > 0 {
				omitted := len(items) - included
				note := fmt.tprintf("- ... (+%d more skills)\n", omitted)
				note_u16 := skills_utf16_len(note)
				if used + note_u16 <= max_utf16_chars {
					strings.write_string(&b, note)
					used += note_u16
				}
			}
			break
		}
	}

	if included == 0 {
		strings.builder_destroy(&b)
		return ""
	}
	strings.write_string(&b, CLOSE_TAG)
	return strings.to_string(b)
}
