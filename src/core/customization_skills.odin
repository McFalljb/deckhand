package core

// Unified Skills Inventory, Read-Only Native Skill Discovery, Single-Click Scope/Trust
// Mutations, and Reversible Multi-File Skill Adoption.

import "base:runtime"
import "core:crypto/sha2"
import "core:encoding/hex"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:time"

// ---- commands ----

Skills_Inventory :: struct {
	project_id: u64 `cmd:"omit"`,
}

Skill_Set_Scope :: struct {
	name:                string        `cmd:"red=bytes"`,
	harnesses:           Maybe(string) `cmd:"red=bytes"`, // "" = All, or comma-separated "pi,claude,codex"
	projects:            Maybe(string) `cmd:"red=bytes"`, // "" = Global, or comma-separated project paths
	allow_atlas_patches: Maybe(bool),
	expected_version:    int           `cmd:"omit,nonneg"`,
}

Skill_Trust_Assets :: struct {
	name:                     string `cmd:"red=bytes"`,
	expected_manifest_sha256: string `cmd:"omit,red=bytes"`,
}

Skill_Adopt :: struct {
	source_path:      string `cmd:"red=path"`,
	name:             string `cmd:"omit,red=bytes"`,
	harnesses:        string `cmd:"omit,red=bytes"`,
	projects:         string `cmd:"omit,red=bytes"`,
	archive_source:   bool   `cmd:"omit"`,
	expected_digest:  string `cmd:"omit,red=bytes"`, // "" = dry-run preview; non-empty = execute
	cleanup_symlinks: bool   `cmd:"omit"`,
}

Skills_Adopt_All :: struct {
	archive_source:   bool   `cmd:"omit"`,
	cleanup_symlinks: bool   `cmd:"omit"`,
	expected_digest:  string `cmd:"omit,red=bytes"`, // "" = dry-run preview; non-empty = execute
	harnesses:        string `cmd:"omit,red=bytes"`,
	exclude_slugs:    string `cmd:"omit,red=bytes"`,
}

Skills_Trust_All :: struct {
	expected_digest: string `cmd:"omit,red=bytes"`,
}

Skill_Remove :: struct {
	kind:             string `cmd:"red=bytes"`,      // "deckhand" | "native"
	name:             string `cmd:"omit,red=bytes"`, // for kind="deckhand"
	source_path:      string `cmd:"omit,red=path"`,  // for kind="native"
	expected_version: int    `cmd:"omit,nonneg"`,    // for kind="deckhand" (optional CAS; >0 enforces)
	cleanup_symlinks: bool   `cmd:"omit"`,           // for kind="native"
}

// Permanently deletes an archived, unlocked Deckhand skill's folder (Settings › Skills › Archived ›
// Delete permanently). Local user only; not undoable.
Skill_Purge :: struct {
	name:             string `cmd:"red=bytes"`,
	expected_version: int    `cmd:"omit,nonneg"`, // optional CAS; >0 enforces
}

// ---- constants & data structures ----

NATIVE_SKILL_DIR_MAX :: 256

Native_Skill_Item :: struct {
	name:                 string,
	description:          string,
	harness:              string, // "pi" | "claude" | "codex" | "agy"
	also_codex:           bool,   // true for ~/.agents/skills/* (shared by pi and codex)
	account:              string,
	source_path:          string, // canonical skill directory path
	is_symlink:           bool,
	has_symlink_ancestor: bool,
	can_archive:          bool,
	read_only:            bool,
	file_count:           int,
	asset_files:          [dynamic]string,
	linked_paths:         [dynamic]string,
	has_writable_link:    bool,
}

// ---- read-only native skill discovery ----

@(private = "file")
native_skill_first_desc_line :: proc(body: string, allocator := context.temp_allocator) -> string {
	for raw in strings.split_lines(body, context.temp_allocator) {
		t := strings.trim_space(raw)
		if t == "" || strings.has_prefix(t, "#") || strings.has_prefix(t, "---") do continue
		return strings.clone(cut_utf8(one_line(t, context.temp_allocator), 200), allocator)
	}
	return ""
}

@(private = "file")
native_skill_scan_dir :: proc(
	out: ^[dynamic]Native_Skill_Item,
	seen: ^map[string]bool,
	skills_root: string,
	harness: string,
	also_codex: bool,
	account: string,
	read_only: bool,
	allocator := context.temp_allocator,
) {
	if skills_root == "" do return
	clean_root, _ := filepath.clean(skills_root, context.temp_allocator)
	if clean_root == "" || !strings.has_prefix(clean_root, "/") do return
	if customization_is_agy_profile_path(clean_root) || settings_credential_name(clean_root) || settings_credential(clean_root) {
		return
	}
	if real_root := fs_real(clean_root); real_root != "" && customization_is_agy_profile_path(real_root) {
		return
	}
	if !os.is_dir(clean_root) do return

	entries, derr := os.read_all_directory_by_path(clean_root, context.temp_allocator)
	if derr != nil do return

	names := make([dynamic]string, 0, min(len(entries), NATIVE_SKILL_DIR_MAX), context.temp_allocator)
	for e in entries {
		if len(names) >= NATIVE_SKILL_DIR_MAX do break
		if e.name == "" || e.name == "." || e.name == ".." do continue
		if e.name == ".DS_Store" || e.name == ".localized" || strings.has_prefix(e.name, "._") do continue
		append(&names, e.name)
	}
	slice.sort(names[:])

	for nm in names {
		sdir := fmt.tprintf("%s/%s", strings.trim_right(clean_root, "/"), nm)
		key := fmt.tprintf("%s\x00%s", sdir, account)
		if seen^[key] do continue

		if customization_is_agy_profile_path(sdir) || settings_credential_name(sdir) || settings_credential(sdir) {
			continue
		}
		if !os.is_dir(sdir) do continue

		skill_md := fmt.tprintf("%s/SKILL.md", sdir)
		is_sym := memory_is_symlink_path(sdir) || memory_is_symlink_path(skill_md)
		has_sym_anc := path_has_symlink_ancestor(sdir, stop_at_home = true) || path_has_symlink_ancestor(skill_md, stop_at_home = true)
		any_sym := is_sym || has_sym_anc

		raw_md, exists, is_reg, rerr := customization_read_native_bounded(
			skill_md,
			CUSTOMIZATION_INSTRUCTION_MAX_BYTES,
			nofollow = !any_sym,
			allocator = context.temp_allocator,
		)
		if !exists || !is_reg || rerr != "" do continue

		seen^[key] = true

		slug := ""
		desc := ""
		meta, body, fm_ok, _ := skill_parse_frontmatter(raw_md, context.temp_allocator)
		if fm_ok {
			if skill_name_ok(meta.name) {
				slug = meta.name
			}
			desc = strings.trim_space(meta.description)
			if desc == "" {
				desc = native_skill_first_desc_line(body, context.temp_allocator)
			}
		} else {
			desc = native_skill_first_desc_line(raw_md, context.temp_allocator)
		}
		if slug == "" {
			low_nm := strings.to_lower(nm, context.temp_allocator)
			slug = skill_name_ok(low_nm) ? low_nm : nm
		}

		// Scan bounded sibling assets (templates/, bin/, scripts/, etc.) safely.
		asset_files := make([dynamic]string, 0, 4, allocator)
		scan_dir := sdir
		if is_sym {
			real_s := strings.trim_right(fs_real(sdir), "/")
			if real_s != "" && !customization_is_agy_profile_path(real_s) && !settings_credential_name(real_s) && !settings_credential(real_s) {
				scan_dir = real_s
			} else {
				scan_dir = ""
			}
		}
		if scan_dir != "" {
			if scan, serr := skill_scan_assets(scan_dir, context.temp_allocator); serr == "" {
				for af in scan.files {
					append(&asset_files, strings.clone(af.rel_path, allocator))
				}
			}
		}

		can_arch := !read_only && !any_sym
		append(out, Native_Skill_Item{
			name                 = strings.clone(slug, allocator),
			description          = strings.clone(desc, allocator),
			harness              = strings.clone(harness, allocator),
			also_codex           = also_codex,
			account              = strings.clone(account, allocator),
			source_path          = strings.clone(sdir, allocator),
			is_symlink           = is_sym,
			has_symlink_ancestor = has_sym_anc || is_sym,
			can_archive          = can_arch,
			read_only            = read_only,
			file_count           = len(asset_files),
			asset_files          = asset_files,
		})
	}
}

@(private = "file")
customization_dedup_native_skills :: proc(
	raw: []Native_Skill_Item,
	allocator := context.temp_allocator,
) -> [dynamic]Native_Skill_Item {
	out := make([dynamic]Native_Skill_Item, 0, len(raw), allocator)
	real_to_idx := make(map[string]int, len(raw), context.temp_allocator)

	add_linked :: proc(dst: ^Native_Skill_Item, path: string, read_only: bool, alloc := context.temp_allocator) {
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

	for ns in raw {
		rp := strings.trim_right(fs_real(ns.source_path), "/")
		if rp == "" do rp = ns.source_path
		if idx, found := real_to_idx[rp]; found {
			ex := &out[idx]
			ex.also_codex = ex.also_codex || ns.also_codex
			prefer_new := false
			if ex.has_symlink_ancestor && !ns.has_symlink_ancestor {
				prefer_new = true
			} else if ex.has_symlink_ancestor == ns.has_symlink_ancestor && ex.read_only && !ns.read_only {
				prefer_new = true
			}
			if prefer_new {
				old_path := ex.source_path
				old_ro := ex.read_only
				ex.name = ns.name
				ex.description = ns.description
				ex.harness = ns.harness
				ex.account = ns.account
				ex.source_path = ns.source_path
				ex.is_symlink = ns.is_symlink
				ex.has_symlink_ancestor = ns.has_symlink_ancestor
				ex.can_archive = ns.can_archive
				ex.read_only = ns.read_only
				ex.file_count = ns.file_count
				ex.asset_files = ns.asset_files
				add_linked(ex, old_path, old_ro, allocator)
			} else {
				add_linked(ex, ns.source_path, ns.read_only, allocator)
			}
		} else {
			item := ns
			item.linked_paths = make([dynamic]string, 0, 0, allocator)
			real_to_idx[rp] = len(out)
			append(&out, item)
		}
	}
	return out
}

@(private = "package")
customization_discover_native_skills_raw :: proc(allocator := context.temp_allocator, only_project_for_path := "") -> [dynamic]Native_Skill_Item {
	raw := make([dynamic]Native_Skill_Item, 0, 16, allocator)
	seen := make(map[string]bool, 32, context.temp_allocator)
	home := customization_home_dir(context.temp_allocator)

	// 1. pi: <pi_agent_dir>/skills/<slug>/SKILL.md + ~/.agents/skills/<slug>/SKILL.md (shared with codex)
	pdir := customization_home_override != "" ? fmt.tprintf("%s/.pi/agent", home) : strings.trim_right(pi_agent_dir(), "/")
	if pdir != "" {
		native_skill_scan_dir(&raw, &seen, fmt.tprintf("%s/skills", pdir), "pi", false, "default", false, allocator)
	}
	if home != "" {
		native_skill_scan_dir(&raw, &seen, fmt.tprintf("%s/.agents/skills", home), "pi", true, "default", false, allocator)
	}

	// 2. claude: per-account <claude_dir>/skills/<slug>/SKILL.md
	if customization_home_override != "" {
		native_skill_scan_dir(&raw, &seen, fmt.tprintf("%s/.claude/skills", home), "claude", false, "default", false, allocator)
	} else {
		for acc in claude_accounts(.Claude) {
			if acc.dir == "" do continue
			label := acc.label != "" ? acc.label : "default"
			native_skill_scan_dir(&raw, &seen, fmt.tprintf("%s/skills", strings.trim_right(acc.dir, "/")), "claude", false, label, false, allocator)
		}
	}

	// 3. codex: per-account <codex_dir>/skills/<slug>/SKILL.md (shared ~/.agents/skills already scanned above with also_codex=true)
	if customization_home_override != "" {
		native_skill_scan_dir(&raw, &seen, fmt.tprintf("%s/.codex/skills", home), "codex", false, "default", false, allocator)
	} else {
		for acc in claude_accounts(.Codex) {
			if acc.dir == "" do continue
			label := acc.label != "" ? acc.label : "default"
			native_skill_scan_dir(&raw, &seen, fmt.tprintf("%s/skills", strings.trim_right(acc.dir, "/")), "codex", false, label, false, allocator)
		}
	}

	// 4. agy: ~/.gemini/antigravity/skills/<slug>/SKILL.md
	// NEVER reads <data_dir>/antigravity/profiles/!
	if home != "" {
		native_skill_scan_dir(&raw, &seen, fmt.tprintf("%s/.gemini/antigravity/skills", home), "agy", false, "default", false, allocator)
	}

	// 5. copilot: read-only discovery of $COPILOT_HOME/skills/<slug>/SKILL.md and
	//    registered projects' .github/skills & .copilot/skills (NEVER writes to ~/.copilot/).
	cdir := customization_home_override != "" ? fmt.tprintf("%s/.copilot", home) : strings.trim_right(copilot_home(), "/")
	if cdir != "" {
		native_skill_scan_dir(&raw, &seen, fmt.tprintf("%s/skills", cdir), "copilot", false, "default", true, allocator)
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
		native_skill_scan_dir(&raw, &seen, fmt.tprintf("%s/.github/skills", pr), "copilot", false, plabel, true, allocator)
		native_skill_scan_dir(&raw, &seen, fmt.tprintf("%s/.copilot/skills", pr), "copilot", false, plabel, true, allocator)
	}

	return raw
}

@(private = "file")
customization_discover_native_skills_for_session :: proc(
	harness: string,
	via_harness: string,
	session: ^Open_Session,
	tab_id: u64,
	allocator := context.temp_allocator,
) -> [dynamic]Native_Skill_Item {
	raw := make([dynamic]Native_Skill_Item, 0, 16, allocator)
	if harness == "" do return raw
	seen := make(map[string]bool, 16, context.temp_allocator)
	home := customization_home_dir(context.temp_allocator)

	scan_tab_account :: proc(
		raw: ^[dynamic]Native_Skill_Item,
		seen: ^map[string]bool,
		home: string,
		tab_id: u64,
		h: Harness,
		h_word: string,
		default_rel: string,
		alloc: runtime.Allocator,
	) {
		if customization_home_override != "" {
			tab_acct := ""
			if tab_id != 0 {
				if _, tab, _ := find_tab(tab_id); tab != nil {
					if ct, is_cl := tab.kind.(Claude_Tab); is_cl && claude_kind_harness(ct.harness) == h && ct.account != "" {
						tab_acct = strings.trim_right(ct.account, "/")
					}
				}
			}
			if tab_acct != "" {
				native_skill_scan_dir(raw, seen, fmt.tprintf("%s/skills", tab_acct), h_word, false, filepath.base(tab_acct), false, alloc)
			} else if home != "" {
				native_skill_scan_dir(raw, seen, fmt.tprintf("%s/%s/skills", home, default_rel), h_word, false, "default", false, alloc)
			}
			return
		}
		acct_dir := strings.trim_right(memory_tab_account_dir(tab_id, h), "/")
		if acct_dir == "" do return
		label := "default"
		for acc in claude_accounts(h) {
			if strings.trim_right(acc.dir, "/") == acct_dir {
				if acc.label != "" do label = acc.label
				break
			}
		}
		native_skill_scan_dir(raw, seen, fmt.tprintf("%s/skills", acct_dir), h_word, false, label, false, alloc)
	}

	switch harness {
	case "pi":
		pdir := customization_home_override != "" ? fmt.tprintf("%s/.pi/agent", home) : strings.trim_right(pi_agent_dir(), "/")
		if pdir != "" {
			native_skill_scan_dir(&raw, &seen, fmt.tprintf("%s/skills", pdir), "pi", false, "default", false, allocator)
		}
		if home != "" {
			native_skill_scan_dir(&raw, &seen, fmt.tprintf("%s/.agents/skills", home), "pi", true, "default", false, allocator)
			if via_harness == "agy" {
				// pi tab on antigravity/* runs through agy's profile (never reads <data_dir>/antigravity/profiles/).
				native_skill_scan_dir(&raw, &seen, fmt.tprintf("%s/.gemini/antigravity/skills", home), "agy", false, "default", false, allocator)
			}
		}
	case "claude":
		scan_tab_account(&raw, &seen, home, tab_id, .Claude, "claude", ".claude", allocator)
	case "codex":
		if home != "" {
			native_skill_scan_dir(&raw, &seen, fmt.tprintf("%s/.agents/skills", home), "pi", true, "default", false, allocator)
		}
		scan_tab_account(&raw, &seen, home, tab_id, .Codex, "codex", ".codex", allocator)
	case "agy":
		if home != "" {
			native_skill_scan_dir(&raw, &seen, fmt.tprintf("%s/.agents/skills", home), "pi", true, "default", false, allocator)
			native_skill_scan_dir(&raw, &seen, fmt.tprintf("%s/.gemini/antigravity/skills", home), "agy", false, "default", false, allocator)
		}
	case "copilot":
		if home != "" {
			native_skill_scan_dir(&raw, &seen, fmt.tprintf("%s/.agents/skills", home), "pi", true, "default", false, allocator)
		}
		cdir := customization_home_override != "" ? fmt.tprintf("%s/.copilot", home) : strings.trim_right(copilot_home(), "/")
		if cdir != "" {
			native_skill_scan_dir(&raw, &seen, fmt.tprintf("%s/skills", cdir), "copilot", false, "default", true, allocator)
		}
		proj_dir := ""
		proj_label := ""
		if session != nil && session.machine == 0 {
			if session.cwd != "" {
				proj_dir = session.cwd
			}
			if session.project_id != 0 {
				if p := find_project(session.project_id); p != nil {
					if p.machine != 0 {
						proj_dir = ""
					} else {
						if proj_dir == "" do proj_dir = p.cwd
						proj_label = p.name
					}
				}
			}
		}
		if proj_dir != "" && !show_slow_path(proj_dir) {
			pr := strings.trim_right(proj_dir, "/")
			if proj_label == "" do proj_label = filepath.base(pr)
			native_skill_scan_dir(&raw, &seen, fmt.tprintf("%s/.github/skills", pr), "copilot", false, proj_label, true, allocator)
			native_skill_scan_dir(&raw, &seen, fmt.tprintf("%s/.copilot/skills", pr), "copilot", false, proj_label, true, allocator)
		}
	}
	return raw
}

@(private = "package")
customization_discover_native_skills :: proc(allocator := context.temp_allocator, only_project_for_path := "") -> [dynamic]Native_Skill_Item {
	raw := customization_discover_native_skills_raw(context.temp_allocator, only_project_for_path = only_project_for_path)
	return customization_dedup_native_skills(raw[:], allocator)
}

// ---- scope overlap helpers ----

@(private = "file")
skill_scope_matches_harness :: proc(sc: Artifact_Scope, harness: string) -> bool {
	if len(sc.harnesses) == 0 do return true
	for h in sc.harnesses {
		if h == harness do return true
	}
	return false
}

@(private = "file")
skill_parse_harnesses_csv :: proc(raw: string, allocator := context.temp_allocator) -> (out: []string, err: string) {
	trimmed := strings.trim_space(raw)
	if trimmed == "" || trimmed == "*" do return nil, ""
	items, ok, perr := scope_parse_axis_csv("scope_harnesses", trimmed, allocator)
	if !ok do return nil, perr
	return items, ""
}

@(private = "file")
skill_parse_projects_csv :: proc(raw: string, allocator := context.temp_allocator) -> (out: []string, err: string) {
	trimmed := strings.trim_space(raw)
	if trimmed == "" || trimmed == "*" do return nil, ""
	items, ok, perr := scope_parse_axis_csv("scope_projects", trimmed, allocator)
	if !ok do return nil, perr
	for it in items {
		clean_it := strings.trim_right(strings.trim_space(it), "/")
		if clean_it == "" || clean_it == "~" {
			return nil, fmt.tprintf("scope_projects path %q must name a specific project directory (not root)", it)
		}
	}
	return items, ""
}

// ---- command handlers ----

skills_inventory_apply :: proc(c: Skills_Inventory, caller: Caller) -> (Result, bool) {
	sess_scope, sc_err := skills_resolve_caller_scope(
		caller,
		c.project_id,
		"project tabs can only inspect skills for their own project",
		context.temp_allocator,
	)
	if sc_err != "" do return fail(sc_err), false

	records, rerr := skills_list_records(context.temp_allocator)
	if rerr != "" do return fail(rerr), false

	manifests: map[string]Skill_Asset_Manifest
	{
		sync.lock(&skills_mu)
		defer sync.unlock(&skills_mu)
		manifests = skills_asset_manifests_load_locked(context.temp_allocator)
	}

	visible_records: []Skill_Record
	raw_natives: [dynamic]Native_Skill_Item
	if sess_scope.scoped {
		filtered := make([dynamic]Skill_Record, 0, len(records), context.temp_allocator)
		for rec in records {
			if skill_receivable_by_session(rec, sess_scope.project_root, sess_scope.harness, sess_scope.model, sess_scope.via_harness) {
				append(&filtered, rec)
			}
		}
		visible_records = filtered[:]
		raw_natives = customization_discover_native_skills_for_session(
			sess_scope.harness,
			sess_scope.via_harness,
			sess_scope.session,
			caller.tab_id,
			context.temp_allocator,
		)
	} else {
		visible_records = records[:]
		raw_natives = customization_discover_native_skills_raw(context.temp_allocator)
	}
	natives := customization_dedup_native_skills(raw_natives[:], context.temp_allocator)

	// Index visible non-archived Deckhand skill slugs for `already_in_deckhand`
	// (scoped callers only see slugs already visible to their session).
	dh_slugs := make(map[string]bool, len(visible_records), context.temp_allocator)
	for rec in visible_records {
		if rec.effective_status != "archived" && rec.meta.status != "archived" {
			dh_slugs[rec.meta.name] = true
		}
	}

	proj_cwd := ""
	if sess_scope.scoped {
		proj_cwd = sess_scope.project_root
	} else if c.project_id != 0 {
		if p := find_project(c.project_id); p != nil {
			proj_cwd = skills_canonical_cwd(p.cwd, context.temp_allocator)
		}
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_byte(&b, '{')
	if sess_scope.scoped {
		strings.write_string(&b, `"scope":"session","project":`); json_quote(&b, sess_scope.project_root)
		strings.write_string(&b, `,"harness":`); json_quote(&b, sess_scope.harness)
		if sess_scope.via_harness != "" {
			strings.write_string(&b, `,"via":`); json_quote(&b, sess_scope.via_harness)
		}
		strings.write_byte(&b, ',')
	}
	strings.write_string(&b, `"deckhand_skills":[`)

	for rec, idx in visible_records {
		if idx > 0 do strings.write_byte(&b, ',')
		skill_dir := filepath.dir(rec.abs_path)
		ast := skill_assets_status_locked(rec.meta.name, skill_dir, rec.meta.created_by, manifests, context.temp_allocator)
		if rec.effective_status == "archived" || rec.meta.status == "archived" {
			ast.dirty = false
			ast.trusted = false
		}

		strings.write_string(&b, `{"name":`); json_quote(&b, rec.meta.name)
		strings.write_string(&b, `,"description":`); json_quote(&b, rec.meta.description)
		strings.write_string(&b, `,"status":`); json_quote(&b, rec.effective_status)
		strings.write_string(&b, `,"created_by":`); json_quote(&b, rec.meta.created_by)
		fmt.sbprintf(&b, `,"version":%d,"usage_count":%d,"last_used_ts":%d,"locked":%s,"pinned":%s,"allow_atlas_patches":%s,"evidence":`,
			rec.meta.version,
			rec.meta.usage_count,
			rec.meta.last_used_ts,
			rec.meta.locked ? "true" : "false",
			rec.meta.pinned ? "true" : "false",
			rec.meta.allow_atlas_patches ? "true" : "false")
		json_quote(&b, memory_redact(rec.meta.evidence, context.temp_allocator))
		if proj_cwd != "" {
			proj_only := rec.meta.scope
			proj_only.harnesses = nil
			proj_only.models = nil
			matches := scope_matches(proj_only, proj_cwd, "", "")
			fmt.sbprintf(&b, `,"matches_project":%s`, matches ? "true" : "false")
		}
		strings.write_string(&b, `,"scope_harnesses":[`)
		for sh, si in rec.meta.scope.harnesses {
			if si > 0 do strings.write_byte(&b, ',')
			json_quote(&b, sh)
		}
		strings.write_byte(&b, ']')
		skill_write_scope_projects_json(&b, rec.meta.scope.projects, sess_scope)
		strings.write_string(&b, `,"scope_models":[`)
		for sm, si in rec.meta.scope.models {
			if si > 0 do strings.write_byte(&b, ',')
			json_quote(&b, sm)
		}
		fmt.sbprintf(&b, `],"scope_invalid":%s,"path":`, rec.meta.scope.invalid ? "true" : "false")
		json_quote(&b, rec.abs_path)
		fmt.sbprintf(&b, `,"assets":{{"file_count":%d,"total_bytes":%d,"has_assets":%s,"trusted":%s,"dirty":%s}},"shadowed_by":[`,
			ast.file_count,
			ast.total_bytes,
			ast.has_assets ? "true" : "false",
			ast.trusted ? "true" : "false",
			ast.dirty ? "true" : "false")

		scount := 0
		if sess_scope.scoped {
			if rec.effective_status == "active" && !rec.meta.scope.invalid {
				emit_scoped_shadow :: proc(b: ^strings.Builder, scount: ^int, h: string, ns: Native_Skill_Item) {
					if scount^ > 0 do strings.write_byte(b, ',')
					strings.write_string(b, `{"harness":`); json_quote(b, h)
					strings.write_string(b, `,"account":`); json_quote(b, ns.account)
					strings.write_string(b, `,"source_path":`); json_quote(b, ns.source_path)
					fmt.sbprintf(b, `,"pi_native_wins":%s}}`, h == "pi" ? "true" : "false")
					scount^ += 1
				}
				for ns in raw_natives {
					if ns.name != rec.meta.name do continue
					overlaps_primary := false
					switch sess_scope.harness {
					case "pi":      overlaps_primary = ns.harness == "pi" && skill_scope_matches_harness(rec.meta.scope, "pi")
					case "claude":  overlaps_primary = ns.harness == "claude" && skill_scope_matches_harness(rec.meta.scope, "claude")
					case "codex":   overlaps_primary = (ns.harness == "codex" || ns.also_codex) && skill_scope_matches_harness(rec.meta.scope, "codex")
					case "agy":     overlaps_primary = (ns.harness == "agy" || ns.also_codex) && skill_scope_matches_harness(rec.meta.scope, "agy")
					case "copilot": overlaps_primary = (ns.harness == "copilot" || ns.also_codex) && skill_scope_matches_harness(rec.meta.scope, "copilot")
					}
					if overlaps_primary {
						emit_scoped_shadow(&b, &scount, sess_scope.harness, ns)
					}
					if sess_scope.via_harness == "agy" && (ns.harness == "agy" || ns.also_codex) && skill_scope_matches_harness(rec.meta.scope, "agy") {
						emit_scoped_shadow(&b, &scount, "agy", ns)
					}
				}
			}
		} else if rec.meta.status == "active" && !rec.meta.scope.invalid {
			for ns in raw_natives {
				if ns.name != rec.meta.name do continue
				overlaps_pi := (ns.harness == "pi") && skill_scope_matches_harness(rec.meta.scope, "pi")
				overlaps_claude := (ns.harness == "claude") && skill_scope_matches_harness(rec.meta.scope, "claude")
				overlaps_codex := (ns.harness == "codex" || ns.also_codex) && skill_scope_matches_harness(rec.meta.scope, "codex")
				overlaps_agy := (ns.harness == "agy" || ns.also_codex) && skill_scope_matches_harness(rec.meta.scope, "agy")
				overlaps_copilot := (ns.harness == "copilot" || ns.also_codex) && skill_scope_matches_harness(rec.meta.scope, "copilot")
				if ns.also_codex {
					if overlaps_pi {
						if scount > 0 do strings.write_byte(&b, ',')
						strings.write_string(&b, `{"harness":"pi","account":`); json_quote(&b, ns.account)
						strings.write_string(&b, `,"source_path":`); json_quote(&b, ns.source_path)
						strings.write_string(&b, `,"pi_native_wins":true}`)
						scount += 1
					}
					if overlaps_codex {
						if scount > 0 do strings.write_byte(&b, ',')
						strings.write_string(&b, `{"harness":"codex","account":`); json_quote(&b, ns.account)
						strings.write_string(&b, `,"source_path":`); json_quote(&b, ns.source_path)
						strings.write_string(&b, `,"pi_native_wins":false}`)
						scount += 1
					}
					if overlaps_agy {
						if scount > 0 do strings.write_byte(&b, ',')
						strings.write_string(&b, `{"harness":"agy","account":`); json_quote(&b, ns.account)
						strings.write_string(&b, `,"source_path":`); json_quote(&b, ns.source_path)
						strings.write_string(&b, `,"pi_native_wins":false}`)
						scount += 1
					}
					if overlaps_copilot {
						if scount > 0 do strings.write_byte(&b, ',')
						strings.write_string(&b, `{"harness":"copilot","account":`); json_quote(&b, ns.account)
						strings.write_string(&b, `,"source_path":`); json_quote(&b, ns.source_path)
						strings.write_string(&b, `,"pi_native_wins":false}`)
						scount += 1
					}
					continue
				}
				if !overlaps_pi && !overlaps_claude && !overlaps_codex && !overlaps_agy && !overlaps_copilot do continue
				if scount > 0 do strings.write_byte(&b, ',')
				strings.write_string(&b, `{"harness":`); json_quote(&b, ns.harness)
				strings.write_string(&b, `,"account":`); json_quote(&b, ns.account)
				strings.write_string(&b, `,"source_path":`); json_quote(&b, ns.source_path)
				fmt.sbprintf(&b, `,"pi_native_wins":%s}}`, overlaps_pi ? "true" : "false")
				scount += 1
			}
		}
		strings.write_string(&b, `]}`)
	}

	strings.write_string(&b, `],"native_skills":[`)
	for ns, idx in natives {
		if idx > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"name":`); json_quote(&b, ns.name)
		strings.write_string(&b, `,"description":`); json_quote(&b, ns.description)
		strings.write_string(&b, `,"harness":`); json_quote(&b, ns.harness)
		fmt.sbprintf(&b, `,"also_codex":%s`, ns.also_codex ? "true" : "false")
		strings.write_string(&b, `,"account":`); json_quote(&b, ns.account)
		strings.write_string(&b, `,"source_path":`); json_quote(&b, ns.source_path)
		can_rm := native_skill_can_remove(ns)
		fmt.sbprintf(&b, `,"is_symlink":%s,"has_symlink_ancestor":%s,"can_archive":%s,"can_remove":%s,"file_count":%d,"asset_files":[`,
			ns.is_symlink ? "true" : "false",
			ns.has_symlink_ancestor ? "true" : "false",
			ns.can_archive ? "true" : "false",
			can_rm ? "true" : "false",
			ns.file_count)
		for af, ai in ns.asset_files {
			if ai > 0 do strings.write_byte(&b, ',')
			json_quote(&b, af)
		}
		strings.write_string(&b, `],"linked_paths":[`)
		for lp, li in ns.linked_paths {
			if li > 0 do strings.write_byte(&b, ',')
			json_quote(&b, lp)
		}
		fmt.sbprintf(&b, `],"already_in_deckhand":%s}}`, dh_slugs[ns.name] ? "true" : "false")
	}
	strings.write_string(&b, `]}`)
	return {ok = true, data = strings.to_string(b)}, false
}

@(private = "file")
native_skill_can_remove :: proc(ns: Native_Skill_Item) -> bool {
	if ns.read_only || ns.harness == "copilot" || copilot_path_in_home(ns.source_path) {
		return false
	}
	if !customization_is_writable_harness_path(ns.source_path) {
		return false
	}
	parent := filepath.dir(ns.source_path)
	if path_has_symlink_ancestor(parent, stop_at_home = true) {
		return false
	}
	return ns.can_archive || memory_is_symlink_path(ns.source_path)
}

skill_remove_apply :: proc(c: Skill_Remove, caller: Caller) -> (Result, bool) {
	if !memory_is_local_user(caller) {
		return fail("only the local user can remove skills"), false
	}
	kind := strings.to_lower(strings.trim_space(c.kind), context.temp_allocator)
	switch kind {
	case "deckhand":
		return skill_remove_deckhand(c)
	case "native":
		return skill_remove_native(c)
	case:
		return fail("kind must be deckhand or native"), false
	}
}

@(private = "file")
skill_remove_deckhand :: proc(c: Skill_Remove) -> (Result, bool) {
	name := strings.trim_space(c.name)
	if !skill_name_ok(name) {
		return fail("invalid skill name (must match [a-z0-9][a-z0-9_-]{0,63})"), false
	}

	raw_dir := skills_store_dir(context.temp_allocator)
	if raw_dir == "" do return fail("skills directory is not configured"), false

	backups_root := adoption_backups_root(context.temp_allocator)
	if backups_root == "" do return fail("data directory is not available for reversible backup"), false

	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)

	real_sdir, derr := memory_ensure_dir_nofollow(raw_dir)
	if derr != "" do return fail(derr), false

	skill_dir := fmt.tprintf("%s/%s", real_sdir, name)
	if memory_is_symlink_path(skill_dir) do return fail("refused symlink in skills directory"), false
	if !os.is_dir(skill_dir) do return fail(fmt.tprintf("skill %q not found", name)), false

	skill_md := fmt.tprintf("%s/SKILL.md", skill_dir)
	if memory_is_symlink_path(skill_md) do return fail("refused symlink for SKILL.md"), false
	prev_raw, prev_exists, rerr := memory_read_text_nofollow(skill_md, context.temp_allocator)
	if rerr != "" do return fail(rerr), false
	if prev_exists {
		if meta, _, fm_ok, _ := skill_parse_frontmatter(prev_raw, context.temp_allocator); fm_ok {
			if meta.locked {
				return fail("skill is locked; unlock it before removing"), false
			}
			if c.expected_version > 0 && meta.version != c.expected_version {
				return fail(fmt.tprintf("version mismatch for skill %q (expected v%d, current is v%d)", name, c.expected_version, meta.version)), false
			}
		} else {
			if skill_raw_frontmatter_is_locked(prev_raw) {
				return fail("skill is locked; unlock it before removing"), false
			}
			if c.expected_version > 0 {
				return fail("cannot verify expected_version on skill with invalid frontmatter"), false
			}
		}
	} else if c.expected_version > 0 {
		return fail(fmt.tprintf("skill %q has no SKILL.md", name)), false
	}

	backup_id := rule_gen_id("rm", context.temp_allocator)
	backup_entry_dir: string
	{
		d, err := ledger_begin_admission()
		defer ledger_end_admission()
		if err != "" do return fail(err), false
		drop, why := ledger_plan_drop(&d, fmt.tprintf("skill:%s", name), .Skill, skill_dir, "user removed skill", fmt.tprintf("removed skills/%s (backup %s)", name, backup_id))
		if why != "" do return fail(why), false
		real_broot, berr := memory_ensure_dir_nofollow(backups_root)
		if berr != "" do return fail(berr), false

		backup_entry_dir = fmt.tprintf("%s/%s", real_broot, backup_id)
		payload_dir := fmt.tprintf("%s/payload", backup_entry_dir)
		if _, perr := memory_ensure_dir_nofollow(payload_dir); perr != "" {
			return fail(perr), false
		}
		backup_dst := fmt.tprintf("%s/%s", payload_dir, name)
		if merr := adoption_move_path(skill_dir, backup_dst); merr != "" {
			_ = adoption_remove_recursive_nofollow(backup_entry_dir)
			return fail(merr), false
		}

		now := time.now()._nsec / 1_000_000_000
		manifest := Adoption_Manifest{
			id          = backup_id,
			kind        = "skill_removed",
			harness     = "deckhand",
			account     = "default",
			source_path = skill_dir,
			dest_path   = "",
			archived    = true,
			backup_rel  = fmt.tprintf("payload/%s", name),
			ts          = now,
			restored    = false,
			restored_ts = 0,
		}
		mb := strings.builder_make(context.temp_allocator)
		adoption_write_manifest_json(&mb, manifest)
		strings.write_byte(&mb, '\n')
		mpath := fmt.tprintf("%s/manifest.json", backup_entry_dir)
		if mok, merr2 := memory_write_atomic(backup_entry_dir, mpath, strings.to_string(mb)); !mok {
			_ = adoption_move_path(backup_dst, skill_dir)
			_ = adoption_remove_recursive_nofollow(backup_entry_dir)
			return fail(merr2), false
		}

		if why := ledger_publish_drop(drop); why != "" {
			if !os.exists(skill_dir) && !memory_is_symlink_path(skill_dir) && adoption_move_path(backup_dst, skill_dir) == "" do _ = adoption_remove_recursive_nofollow(backup_entry_dir)
			return fail(why), false
		}
	}

	// Preserve asset trust manifest entry in backup dir before pruning from live store.
	manifests := skills_asset_manifests_load_locked(context.temp_allocator)
	if saved_m, has_m := manifests[name]; has_m {
		one_m := make(map[string]Skill_Asset_Manifest, 1, context.temp_allocator)
		one_m[name] = saved_m
		_, _ = memory_write_atomic(backup_entry_dir, fmt.tprintf("%s/asset-manifest.json", backup_entry_dir), skills_asset_manifests_format_json(one_m, context.temp_allocator))
		delete_key(&manifests, name)
		_, _ = skills_asset_manifests_save_locked(manifests)
	}

	// Preserve skill usage/graduation stats in backup dir and purge live entry so a future op=add
	// under the same slug can never inherit stale graduation state.
	stats := skills_stats_load_locked(context.temp_allocator)
	if saved_st, has_st := stats[name]; has_st {
		one_st := make(map[string]Skill_Stat, 1, context.temp_allocator)
		one_st[name] = saved_st
		_, _ = memory_write_atomic(backup_entry_dir, fmt.tprintf("%s/skill-stats.json", backup_entry_dir), skills_stats_format_json(one_st, context.temp_allocator))
		delete_key(&stats, name)
		_, _ = skills_stats_save_locked(stats)
	}

	skills_snapshot_invalidate_locked()
	memory_sync_trigger()
	_, _ = skills_sync_harnesses_locked()

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"kind":"deckhand","name":`); json_quote(&b, name)
	strings.write_string(&b, `,"source_path":`); json_quote(&b, skill_dir)
	strings.write_string(&b, `,"backup_id":`); json_quote(&b, backup_id)
	strings.write_string(&b, `,"archived":true,"was_symlink":false}`)
	return {ok = true, data = strings.to_string(b)}, false
}

skill_purge_apply :: proc(c: Skill_Purge, caller: Caller) -> (Result, bool) {
	if !memory_is_local_user(caller) {
		return fail("only the local user can permanently delete skills"), false
	}
	name := strings.trim_space(c.name)
	if !skill_name_ok(name) {
		return fail("invalid skill name (must match [a-z0-9][a-z0-9_-]{0,63})"), false
	}
	raw_dir := skills_store_dir(context.temp_allocator)
	if raw_dir == "" do return fail("skills directory is not configured"), false

	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)

	if memory_is_symlink_path(raw_dir) do return fail("refused symlink skills directory"), false
	real_sdir := strings.trim_right(fs_real(raw_dir), "/")
	if real_sdir == "" || !os.is_dir(real_sdir) do return fail(fmt.tprintf("skill %q not found", name)), false

	skill_dir := fmt.tprintf("%s/%s", real_sdir, name)
	if memory_is_symlink_path(skill_dir) do return fail("refused symlink in skills directory"), false
	if !os.is_dir(skill_dir) do return fail(fmt.tprintf("skill %q not found", name)), false
	skill_md := fmt.tprintf("%s/SKILL.md", skill_dir)
	if memory_is_symlink_path(skill_md) do return fail("refused symlink for SKILL.md"), false
	raw, exists, rerr := memory_read_text_nofollow(skill_md, context.temp_allocator)
	if rerr != "" do return fail(rerr), false
	if !exists do return fail(fmt.tprintf("skill %q has no SKILL.md", name)), false
	meta, _, fm_ok, _ := skill_parse_frontmatter(raw, context.temp_allocator)
	if !fm_ok do return fail("cannot verify the skill's status: its SKILL.md has invalid frontmatter"), false
	if meta.locked do return fail("skill is locked; unlock it before deleting it"), false
	if meta.status != "archived" do return fail(fmt.tprintf("skill %q is not archived; archive it before deleting it permanently", name)), false
	if c.expected_version > 0 && meta.version != c.expected_version {
		return fail(fmt.tprintf("version mismatch for skill %q (expected v%d, current is v%d)", name, c.expected_version, meta.version)), false
	}

	// Out of the list in one rename (a dot name is never a skill), then removed without following
	// symlinks out of the skills folder.
	trash := fmt.tprintf("%s/.purge-%s", real_sdir, rule_gen_id("sk", context.temp_allocator))
	{
		d, err := ledger_begin_admission()
		defer ledger_end_admission()
		if err != "" do return fail(err), false
		drop, why := ledger_plan_drop(&d, fmt.tprintf("skill:%s", name), .Skill, skill_dir, "user permanently deleted archived skill", fmt.tprintf("deleted skills/%s permanently", name), purge = true)
		if why != "" do return fail(why), false
		purge_sweep_leftovers(real_sdir)
		if merr := adoption_move_path(skill_dir, trash); merr != "" do return fail(merr), false
		if why := ledger_publish_drop(drop); why != "" {
			if !os.exists(skill_dir) && !memory_is_symlink_path(skill_dir) do _ = adoption_move_path(trash, skill_dir)
			return fail(why), false
		}
	}
	purge_remove_tree_nofollow(real_sdir, trash)

	manifests := skills_asset_manifests_load_locked(context.temp_allocator)
	if _, has_m := manifests[name]; has_m {
		delete_key(&manifests, name)
		_, _ = skills_asset_manifests_save_locked(manifests)
	}
	stats := skills_stats_load_locked(context.temp_allocator)
	if _, has_st := stats[name]; has_st {
		delete_key(&stats, name)
		_, _ = skills_stats_save_locked(stats)
	}
	skills_snapshot_invalidate_locked()
	memory_sync_trigger()
	_, _ = skills_sync_harnesses_locked()

	if os.exists(trash) || memory_is_symlink_path(trash) {
		// out of the list, its manifests, stats, exports and ledger entry gone: only files stayed
		return fail(fmt.tprintf("skill %q was deleted and is out of the list, but some of its files could not be removed: %s (the next permanent delete tries again)", name, trash)), false
	}
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"ok":true,"name":`); json_quote(&b, name)
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, false
}

@(private = "file")
skill_remove_native :: proc(c: Skill_Remove) -> (Result, bool) {
	raw_src := strings.trim_space(c.source_path)
	if raw_src == "" || !strings.has_prefix(raw_src, "/") || strings.index_byte(raw_src, 0) >= 0 || customization_path_has_dotdot(raw_src) {
		return fail("source_path must be a clean absolute path"), false
	}
	clean_src, _ := filepath.clean(raw_src, context.temp_allocator)
	src_dir := strings.equal_fold(filepath.base(clean_src), "SKILL.md") ? filepath.dir(clean_src) : clean_src
	src_dir = strings.trim_right(src_dir, "/")
	if src_dir == "" || src_dir == "/" {
		return fail("invalid skill source directory"), false
	}

	if customization_is_agy_profile_path(src_dir) {
		return fail("antigravity profile paths are refused"), false
	}
	if settings_credential_name(src_dir) || settings_credential(src_dir) {
		return fail("credential path refused"), false
	}
	if customization_is_deckhand_owned_path(src_dir) {
		return fail("use kind=deckhand to remove a Deckhand skill"), false
	}
	if copilot_path_in_home(src_dir) {
		return fail("cannot remove read-only Copilot native skill"), false
	}
	if !customization_is_writable_harness_path(src_dir) {
		return fail("source_path is not inside a writable native harness skills directory"), false
	}
	src_parent := filepath.dir(src_dir)
	if path_has_symlink_ancestor(src_parent, stop_at_home = true) {
		return fail("cannot remove skill inside a symlinked parent directory"), false
	}

	// Verify src_dir matches a discovered writable native skill (guarantees it is a real
	// <harness>/skills/<entry> containing a valid regular SKILL.md, never an arbitrary folder).
	raw_natives := customization_discover_native_skills_raw(context.temp_allocator, only_project_for_path = src_dir)
	matched := false
	matched_ns: Native_Skill_Item
	for ns in raw_natives {
		if ns.source_path == src_dir {
			matched = true
			matched_ns = ns
			break
		}
	}
	if !matched {
		return fail("native skill not found in any writable harness skills directory"), false
	}
	if matched_ns.read_only || matched_ns.harness == "copilot" {
		return fail("cannot remove read-only native skill"), false
	}

	backups_root := adoption_backups_root(context.temp_allocator)
	if backups_root == "" do return fail("data directory is not available for reversible backup"), false
	real_broot, berr := memory_ensure_dir_nofollow(backups_root)
	if berr != "" do return fail(berr), false

	csrc := strings.clone_to_cstring(src_dir, context.temp_allocator)
	st: posix.stat_t
	if posix.lstat(csrc, &st) != .OK {
		return fail("source skill directory does not exist"), false
	}

	now := time.now()._nsec / 1_000_000_000
	backup_id := rule_gen_id("rm", context.temp_allocator)
	backup_entry_dir := fmt.tprintf("%s/%s", real_broot, backup_id)

	draft, begin_err := ledger_begin_admission()
	defer ledger_end_admission()
	if begin_err != "" do return fail(begin_err), false
	if why := ledger_write_refusal(&draft, "", fs_real_resolve(src_dir)); why != "" do return fail(why), false

	// Direct symlink: unlink ONLY the symlink (never touches the target directory) and record
	// it in manifest.json so History & Safety can recreate the symlink cleanly.
	if posix.S_ISLNK(st.st_mode) {
		buf: [4096]u8
		n := posix.readlink(csrc, raw_data(buf[:]), len(buf))
		if n <= 0 || int(n) >= len(buf) {
			return fail("cannot read symlink target"), false
		}
		raw_target := string(buf[:n])
		if _, berr2 := memory_ensure_dir_nofollow(backup_entry_dir); berr2 != "" {
			return fail(berr2), false
		}
		if posix.unlink(csrc) != .OK {
			_ = adoption_remove_recursive_nofollow(backup_entry_dir)
			return fail(fmt.tprintf("cannot unlink symlink: %s", posix.strerror(posix.errno()))), false
		}
		rem_syms := [1]Adoption_Removed_Symlink{{link_path = src_dir, target = raw_target}}
		manifest := Adoption_Manifest{
			id               = backup_id,
			kind             = "native_skill_removed",
			harness          = matched_ns.harness,
			account          = matched_ns.account,
			source_path      = src_dir,
			dest_path        = "",
			archived         = true,
			backup_rel       = "",
			ts               = now,
			restored         = false,
			restored_ts      = 0,
			removed_symlinks = rem_syms[:],
		}
		mb := strings.builder_make(context.temp_allocator)
		adoption_write_manifest_json(&mb, manifest)
		strings.write_byte(&mb, '\n')
		mpath := fmt.tprintf("%s/manifest.json", backup_entry_dir)
		if mok, merr2 := memory_write_atomic(backup_entry_dir, mpath, strings.to_string(mb)); !mok {
			ctgt := strings.clone_to_cstring(raw_target, context.temp_allocator)
			_ = posix.symlink(ctgt, csrc)
			_ = adoption_remove_recursive_nofollow(backup_entry_dir)
			return fail(merr2), false
		}

		b := strings.builder_make(context.temp_allocator)
		strings.write_string(&b, `{"kind":"native","name":`); json_quote(&b, matched_ns.name)
		strings.write_string(&b, `,"source_path":`); json_quote(&b, src_dir)
		strings.write_string(&b, `,"backup_id":`); json_quote(&b, backup_id)
		strings.write_string(&b, `,"archived":true,"was_symlink":true,"removed_symlinks":[`)
		json_quote(&b, src_dir)
		strings.write_string(&b, `]}`)
		return {ok = true, data = strings.to_string(b)}, false
	}

	if !posix.S_ISDIR(st.st_mode) {
		return fail("source skill path must be a regular directory or symlink"), false
	}

	real_s := strings.trim_right(fs_real(src_dir), "/")
	if real_s == "" {
		return fail("cannot resolve source skill directory"), false
	}
	if customization_is_agy_profile_path(real_s) || settings_credential_name(real_s) || settings_credential(real_s) || customization_is_deckhand_owned_path(real_s) || copilot_path_in_home(real_s) {
		return fail("refused path"), false
	}
	skill_md := fmt.tprintf("%s/SKILL.md", src_dir)
	if memory_is_symlink_path(skill_md) || path_has_symlink_ancestor(skill_md, stop_at_home = true) {
		return fail("cannot remove skill with symlinked SKILL.md"), false
	}

	// Collect verified alias symlinks BEFORE moving src_dir so realpath resolution succeeds.
	planned_symlinks: [dynamic]Adoption_Removed_Symlink
	kept_symlinks: [dynamic]string
	if c.cleanup_symlinks {
		dedup := customization_dedup_native_skills(raw_natives[:], context.temp_allocator)
		cand_links := make([dynamic]string, 0, 4, context.temp_allocator)
		for ns in dedup {
			ns_real := strings.trim_right(fs_real(ns.source_path), "/")
			if ns.source_path == src_dir || (ns_real != "" && ns_real == real_s) {
				if ns.source_path != src_dir {
					append(&cand_links, ns.source_path)
				}
				for lp in ns.linked_paths {
					append(&cand_links, lp)
				}
			}
		}
		planned_symlinks, kept_symlinks = customization_prepare_alias_symlinks(real_s, cand_links[:], context.temp_allocator)
	}

	payload_dir := fmt.tprintf("%s/payload", backup_entry_dir)
	if _, perr := memory_ensure_dir_nofollow(payload_dir); perr != "" {
		return fail(perr), false
	}
	base := filepath.base(src_dir)
	backup_dst := fmt.tprintf("%s/%s", payload_dir, base)
	if merr := adoption_move_path(src_dir, backup_dst); merr != "" {
		_ = adoption_remove_recursive_nofollow(backup_entry_dir)
		return fail(merr), false
	}

	removed_symlinks: [dynamic]Adoption_Removed_Symlink
	if c.cleanup_symlinks && len(planned_symlinks) > 0 {
		removed_symlinks = customization_unlink_alias_symlinks(planned_symlinks[:], context.temp_allocator)
	}

	manifest := Adoption_Manifest{
		id               = backup_id,
		kind             = "native_skill_removed",
		harness          = matched_ns.harness,
		account          = matched_ns.account,
		source_path      = src_dir,
		dest_path        = "",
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
		_ = adoption_move_path(backup_dst, src_dir)
		_ = customization_recreate_alias_symlinks(removed_symlinks[:], false)
		_ = adoption_remove_recursive_nofollow(backup_entry_dir)
		return fail(merr2), false
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"kind":"native","name":`); json_quote(&b, matched_ns.name)
	strings.write_string(&b, `,"source_path":`); json_quote(&b, src_dir)
	strings.write_string(&b, `,"backup_id":`); json_quote(&b, backup_id)
	strings.write_string(&b, `,"archived":true,"was_symlink":false`)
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

skill_set_scope_apply :: proc(c: Skill_Set_Scope, caller: Caller) -> (Result, bool) {
	if !customization_caller_may_mutate(caller) {
		return fail("only the local user or local agent can modify skill scope"), false
	}
	name := strings.trim_space(c.name)
	if !skill_name_ok(name) {
		return fail("invalid skill name (must match [a-z0-9][a-z0-9_-]{0,63})"), false
	}

	h_val, has_h := c.harnesses.?
	p_val, has_p := c.projects.?
	a_val, has_a := c.allow_atlas_patches.?
	if !has_h && !has_p && !has_a {
		return fail("at least one of harnesses, projects, or allow_atlas_patches is required"), false
	}

	new_harnesses: []string
	if has_h {
		herr: string
		new_harnesses, herr = skill_parse_harnesses_csv(h_val, context.temp_allocator)
		if herr != "" do return fail(herr), false
	}
	new_projects: []string
	if has_p {
		perr: string
		new_projects, perr = skill_parse_projects_csv(p_val, context.temp_allocator)
		if perr != "" do return fail(perr), false
	}

	if !memory_is_local_user(caller) {
		qsum := fmt.tprintf("Update scope for skill %s", name)
		if qres, handled := customization_gate_or_queue(caller, c, qsum, ""); handled {
			return qres, false
		}
	}

	raw_dir := skills_store_dir(context.temp_allocator)
	if raw_dir == "" do return fail("skills directory is not configured"), false

	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)

	sdir, derr := memory_ensure_dir_nofollow(raw_dir)
	if derr != "" do return fail(derr), false

	skill_dir := fmt.tprintf("%s/%s", sdir, name)
	if memory_is_symlink_path(skill_dir) do return fail("refused symlink in skills directory"), false
	abs_path := fmt.tprintf("%s/SKILL.md", skill_dir)
	if memory_is_symlink_path(abs_path) do return fail("refused symlink for SKILL.md"), false

	prev_raw, prev_exists, rerr := memory_read_text_nofollow(abs_path, context.temp_allocator)
	if rerr != "" do return fail(rerr), false
	if !prev_exists do return fail(fmt.tprintf("skill %q not found", name)), false

	meta, body, fm_ok, fm_err := skill_parse_frontmatter(prev_raw, context.temp_allocator)
	if !fm_ok do return fail(fm_err), false

	if c.expected_version > 0 && meta.version != c.expected_version {
		return fail(fmt.tprintf("version mismatch for skill %q (expected v%d, current is v%d)", name, c.expected_version, meta.version)), false
	}

	if meta.scope.invalid {
		// Fail closed: never silently clear an invalid scope via partial update.
		if !has_h || !has_p {
			return fail(`existing skill has invalid scope_* frontmatter; update must explicitly provide valid harnesses and projects (or fix all scope axes via skill_write)`), false
		}
		meta.scope = Artifact_Scope{
			harnesses = new_harnesses,
			projects  = new_projects,
			models    = nil,
			invalid   = false,
		}
	} else {
		if has_h {
			meta.scope.harnesses = new_harnesses
		}
		if has_p {
			meta.scope.projects = new_projects
		}
	}
	if has_a {
		meta.allow_atlas_patches = a_val
		meta.allow_atlas_patches_set = true
	}
	meta.version += 1

	next_raw := skill_format_markdown(meta, body, context.temp_allocator)
	who := customization_ledger_who(caller)
	summary := fmt.tprintf("%s updated scope for skill %s (v%d)", who == "user_direct" ? "user" : "agent", name, meta.version)
	why_txt := who == "user_direct" ? "user updated skill scope" : "agent updated skill scope"
	cid, cerr := skill_commit_ledger_and_sync(sdir, abs_path, name, next_raw, prev_raw, true, who, why_txt, summary)
	if cerr != "" do return fail(cerr), false

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"name":`); json_quote(&b, name)
	fmt.sbprintf(&b, `,"version":%d,"allow_atlas_patches":%s,"scope_harnesses":[`, meta.version, meta.allow_atlas_patches ? "true" : "false")
	for sh, si in meta.scope.harnesses {
		if si > 0 do strings.write_byte(&b, ',')
		json_quote(&b, sh)
	}
	strings.write_string(&b, `],"scope_projects":[`)
	for sp, si in meta.scope.projects {
		if si > 0 do strings.write_byte(&b, ',')
		json_quote(&b, sp)
	}
	fmt.sbprintf(&b, `],"change_id":%d}}`, cid)
	return {ok = true, data = strings.to_string(b)}, false
}

skill_trust_assets_apply :: proc(c: Skill_Trust_Assets, caller: Caller) -> (Result, bool) {
	if !customization_caller_may_mutate(caller) {
		return fail("only the local user or local agent can trust skill assets"), false
	}
	name := strings.trim_space(c.name)
	if !skill_name_ok(name) {
		return fail("invalid skill name (must match [a-z0-9][a-z0-9_-]{0,63})"), false
	}
	exp_sha := strings.trim_space(c.expected_manifest_sha256)
	if !memory_is_local_user(caller) {
		// Compute and pin current manifest SHA-256 before queueing so post-queue tampering is refused on approval.
		cur_sha := ""
		fcount := 0
		{
			sync.lock(&skills_mu)
			defer sync.unlock(&skills_mu)
			raw_dir := skills_store_dir(context.temp_allocator)
			if raw_dir == "" do return fail("skills directory is not configured"), false
			sdir, derr := memory_ensure_dir_nofollow(raw_dir)
			if derr != "" do return fail(derr), false
			skill_dir := fmt.tprintf("%s/%s", sdir, name)
			if memory_is_symlink_path(skill_dir) do return fail("refused symlink skill directory"), false
			skill_md := fmt.tprintf("%s/SKILL.md", skill_dir)
			raw_md, exists, rerr := memory_read_text_nofollow(skill_md, context.temp_allocator)
			if rerr != "" do return fail(rerr), false
			if !exists do return fail(fmt.tprintf("skill %q not found", name)), false
			meta, _, fm_ok, fm_err := skill_parse_frontmatter(raw_md, context.temp_allocator)
			if !fm_ok do return fail(fm_err), false
			if meta.created_by != "user" && meta.created_by != "agent" {
				return fail("skill has unsupported created_by provenance"), false
			}
			scan, serr := skill_scan_assets(skill_dir, context.temp_allocator)
			if serr != "" do return fail(serr), false
			cur_sha = scan.manifest_sha256
			fcount = len(scan.files)
		}
		if exp_sha != "" && cur_sha != exp_sha {
			return fail("skill assets changed since trust request (expected_manifest_sha256 mismatch)"), false
		}
		if fcount == 0 && safety_dial_of(.Atlas_Skills) != .Free {
			return fail("skill has no sibling assets to trust"), false
		}
		pinned := c
		pinned.name = name
		pinned.expected_manifest_sha256 = cur_sha
		qsum := fmt.tprintf("Trust sibling assets for skill %s", name)
		if qres, handled := customization_gate_or_queue(caller, pinned, qsum, ""); handled {
			return qres, false
		}
	}
	msha, fcount, err := skill_assets_trust_slug(name, context.temp_allocator, expected_manifest_sha256 = exp_sha)
	if err != "" do return fail(err), false

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"name":`); json_quote(&b, name)
	strings.write_string(&b, `,"manifest_sha256":`); json_quote(&b, msha)
	fmt.sbprintf(&b, `,"file_count":%d}}`, fcount)
	return {ok = true, data = strings.to_string(b)}, false
}

@(private = "file")
skill_classify_native_source :: proc(src_dir: string, natives: []Native_Skill_Item) -> (harness, account: string) {
	clean, _ := filepath.clean(src_dir, context.temp_allocator)
	for ns in natives {
		if ns.source_path == clean {
			return ns.harness, ns.account
		}
	}
	low := strings.to_lower(clean, context.temp_allocator)
	if strings.contains(low, "/.gemini/") do return "agy", "default"
	if strings.contains(low, "/.copilot/") || strings.contains(low, "/.github/skills/") do return "copilot", "default"
	if strings.contains(low, "/.pi/") || strings.contains(low, "/.agents/") do return "pi", "default"
	if strings.contains(low, "/.claude") do return "claude", "default"
	if strings.contains(low, "/.codex") do return "codex", "default"
	return "custom", "default"
}

@(private = "file")
skill_adopt_combined_digest :: proc(skill_md_text, assets_manifest_sha: string, allocator := context.temp_allocator) -> string {
	ctx: sha2.Context_256
	sha2.init_256(&ctx)
	sha2.update(&ctx, transmute([]u8)skill_md_text)
	sep := [1]u8{0}
	sha2.update(&ctx, sep[:])
	if assets_manifest_sha != "" {
		sha2.update(&ctx, transmute([]u8)assets_manifest_sha)
	}
	digest: [sha2.DIGEST_SIZE_256]u8
	sha2.final(&ctx, digest[:])
	return strings.clone(string(hex.encode(digest[:], context.temp_allocator)), allocator)
}

skill_adopt_apply :: proc(c: Skill_Adopt, caller: Caller) -> (Result, bool) {
	if !customization_caller_may_mutate(caller) {
		return fail("only the local user or local agent can adopt native skills"), false
	}

	raw_src := strings.trim_space(c.source_path)
	if raw_src == "" || !strings.has_prefix(raw_src, "/") || strings.index_byte(raw_src, 0) >= 0 || customization_path_has_dotdot(raw_src) {
		return fail("source_path must be a clean absolute path"), false
	}
	clean_src, _ := filepath.clean(raw_src, context.temp_allocator)
	// Accept either the skill directory or its SKILL.md path; normalize to skill directory.
	src_dir := strings.equal_fold(filepath.base(clean_src), "SKILL.md") ? filepath.dir(clean_src) : clean_src
	src_dir = strings.trim_right(src_dir, "/")
	if src_dir == "" || src_dir == "/" {
		return fail("invalid skill source directory"), false
	}

	if customization_is_agy_profile_path(src_dir) {
		return fail("antigravity profile paths are refused"), false
	}
	if settings_credential_name(src_dir) || settings_credential(src_dir) {
		return fail("credential path refused"), false
	}
	if customization_is_deckhand_owned_path(src_dir) {
		return fail("cannot adopt a skill inside Deckhand's own notes or data directory"), false
	}
	if !os.is_dir(src_dir) {
		return fail("source skill directory does not exist"), false
	}

	skill_md_path := fmt.tprintf("%s/SKILL.md", src_dir)
	is_sym := memory_is_symlink_path(src_dir) || memory_is_symlink_path(skill_md_path)
	has_sym_anc := path_has_symlink_ancestor(src_dir, stop_at_home = true) || path_has_symlink_ancestor(skill_md_path, stop_at_home = true)
	any_sym := is_sym || has_sym_anc

	src_text, src_exists, src_is_reg, rerr := customization_read_native_bounded(
		skill_md_path,
		CUSTOMIZATION_INSTRUCTION_MAX_BYTES,
		nofollow = !any_sym,
		allocator = context.temp_allocator,
	)
	if rerr != "" do return fail(rerr), false
	if !src_exists do return fail("source skill directory does not contain SKILL.md"), false
	if !src_is_reg do return fail("source SKILL.md must be a regular file"), false

	if serr := customization_scan_user_text(src_text); serr != "" {
		return fail(serr), false
	}

	parsed_meta, parsed_body, fm_ok, _ := skill_parse_frontmatter(src_text, context.temp_allocator)
	slug := strings.trim_space(c.name)
	if slug == "" {
		if fm_ok && skill_name_ok(parsed_meta.name) {
			slug = parsed_meta.name
		} else {
			slug = strings.to_lower(filepath.base(src_dir), context.temp_allocator)
		}
	}
	if !skill_name_ok(slug) {
		return fail("invalid target skill name (must match [a-z0-9][a-z0-9_-]{0,63})"), false
	}

	desc := fm_ok ? strings.trim_space(parsed_meta.description) : ""
	if desc == "" {
		desc = native_skill_first_desc_line(fm_ok ? parsed_body : src_text, context.temp_allocator)
	}
	if desc == "" {
		desc = slug
	}
	body := fm_ok ? parsed_body : src_text

	// Validate description and body with the same write security scan & size caps as skill_write
	// (blocks bidi/invisible/control Unicode, prompt injection, and ensures adopted skills stay editable).
	if serr := memory_scan_write_text_opts(desc, SKILL_DESC_MAX, allow_tabs = false); serr != "" {
		return fail(serr), false
	}
	if serr := memory_scan_write_text_opts(body, SKILL_BODY_MAX, allow_tabs = true); serr != "" {
		return fail(serr), false
	}

	// Always resolve realpath (even when has_sym_anc && !is_sym) and enforce credential,
	// agy profile, and Deckhand-owned directory guards on the resolved target!
	real_s := strings.trim_right(fs_real(src_dir), "/")
	if real_s == "" {
		return fail("cannot resolve source skill directory"), false
	}
	if customization_is_agy_profile_path(real_s) {
		return fail("antigravity profile paths are refused"), false
	}
	if settings_credential_name(real_s) || settings_credential(real_s) {
		return fail("credential path refused"), false
	}
	if customization_is_deckhand_owned_path(real_s) {
		return fail("cannot adopt a skill inside Deckhand's own notes or data directory"), false
	}

	// Scan safe sibling files (templates/, bin/, scripts/, references/, etc.).
	asset_scan, aserr := skill_scan_assets(real_s, context.temp_allocator)
	if aserr != "" {
		return fail(aserr), false
	}

	digest := skill_adopt_combined_digest(src_text, asset_scan.manifest_sha256, context.temp_allocator)

	natives := customization_discover_native_skills(context.temp_allocator, only_project_for_path = src_dir)
	harness_lbl, account_lbl := skill_classify_native_source(src_dir, natives[:])
	src_read_only := harness_lbl == "copilot" || copilot_path_in_home(src_dir) || copilot_path_in_home(real_s)
	for ns in natives {
		if ns.source_path == src_dir && !ns.can_archive && !ns.has_symlink_ancestor && !ns.is_symlink {
			src_read_only = true
			break
		}
	}
	can_archive := !any_sym && !src_read_only

	sdir_raw := skills_store_dir(context.temp_allocator)
	if sdir_raw == "" do return fail("skills directory is not configured"), false
	if memory_is_symlink_path(sdir_raw) do return fail("skills directory is a symlink"), false

	dest_skill_dir_preview := fmt.tprintf("%s/%s", sdir_raw, slug)
	dest_md_preview := fmt.tprintf("%s/SKILL.md", dest_skill_dir_preview)
	_, conflict_md, _ := memory_read_text_nofollow(dest_md_preview, context.temp_allocator)
	conflict := conflict_md || os.exists(dest_skill_dir_preview)

	// Dry-run preview when expected_digest == "".
	if strings.trim_space(c.expected_digest) == "" {
		b := strings.builder_make(context.temp_allocator)
		strings.write_string(&b, `{"dry_run":true,"source_path":`); json_quote(&b, src_dir)
		strings.write_string(&b, `,"slug":`); json_quote(&b, slug)
		strings.write_string(&b, `,"description":`); json_quote(&b, desc)
		strings.write_string(&b, `,"harness":`); json_quote(&b, harness_lbl)
		strings.write_string(&b, `,"account":`); json_quote(&b, account_lbl)
		strings.write_string(&b, `,"digest":`); json_quote(&b, digest)
		fmt.sbprintf(&b, `,"file_count":%d,"asset_files":[`, len(asset_scan.files))
		for af, i in asset_scan.files {
			if i > 0 do strings.write_byte(&b, ',')
			json_quote(&b, af.rel_path)
		}
		fmt.sbprintf(&b, `],"conflict":%s,"has_symlink_ancestor":%s,"can_archive":%s}}`,
			conflict ? "true" : "false",
			any_sym ? "true" : "false",
			can_archive ? "true" : "false")
		return {ok = true, data = strings.to_string(b)}, false
	}

	// Execute adoption.
	if strings.trim_space(c.expected_digest) != digest {
		return fail("source skill changed since preview (expected_digest mismatch)"), false
	}

	parsed_harnesses, herr := skill_parse_harnesses_csv(c.harnesses, context.temp_allocator)
	if herr != "" do return fail(herr), false
	parsed_projects, perr := skill_parse_projects_csv(c.projects, context.temp_allocator)
	if perr != "" do return fail(perr), false

	if c.archive_source {
		if src_read_only {
			return fail("cannot archive read-only native skill; copy-only adoption is allowed"), false
		}
		if any_sym {
			return fail("cannot archive skill inside a symlinked path; copy-only adoption is allowed"), false
		}
		_, ex2, reg2, err2 := customization_read_native_bounded(skill_md_path, CUSTOMIZATION_INSTRUCTION_MAX_BYTES, nofollow = true, allocator = context.temp_allocator)
		if err2 != "" || !ex2 || !reg2 {
			return fail("source SKILL.md is not a regular non-symlink file"), false
		}
	}

	if !memory_is_local_user(caller) {
		qsum := fmt.tprintf("Adopt native skill %s (%s)%s", slug, harness_lbl, c.archive_source ? " (archive native copy)" : "")
		if qres, handled := customization_gate_or_queue(caller, c, qsum, ""); handled {
			return qres, false
		}
	}

	// Collect alias symlinks BEFORE moving src_dir so realpath resolution succeeds.
	planned_symlinks: [dynamic]Adoption_Removed_Symlink
	kept_symlinks: [dynamic]string
	if c.archive_source && c.cleanup_symlinks && real_s != "" {
		cand_links := make([dynamic]string, 0, 4, context.temp_allocator)
		for ns in natives {
			ns_real := strings.trim_right(fs_real(ns.source_path), "/")
			if ns.source_path == src_dir || (ns_real != "" && ns_real == real_s) {
				if ns.source_path != src_dir {
					append(&cand_links, ns.source_path)
				}
				for lp in ns.linked_paths {
					append(&cand_links, lp)
				}
			}
		}
		planned_symlinks, kept_symlinks = customization_prepare_alias_symlinks(real_s, cand_links[:], context.temp_allocator)
	}

	created_by := "user"
	if !memory_is_local_user(caller) && !customization_is_writable_harness_path(src_dir) {
		created_by = "agent"
	}

	out, exec_err := skill_adopt_commit_one(
		sdir_raw,
		src_dir,
		slug,
		desc,
		body,
		parsed_meta.extra_frontmatter,
		parsed_harnesses,
		parsed_projects,
		harness_lbl,
		account_lbl,
		asset_scan,
		c.archive_source,
		c.cleanup_symlinks,
		planned_symlinks[:],
		sync_harnesses = true,
		ledger_who = customization_ledger_who(caller),
		created_by = created_by,
	)
	if exec_err != "" do return fail(exec_err), false

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"dry_run":false,"adopt_id":`); json_quote(&b, out.adopt_id)
	strings.write_string(&b, `,"slug":`); json_quote(&b, slug)
	strings.write_string(&b, `,"source_path":`); json_quote(&b, src_dir)
	strings.write_string(&b, `,"dest_path":`); json_quote(&b, out.dest_dir)
	strings.write_string(&b, `,"digest":`); json_quote(&b, digest)
	fmt.sbprintf(&b, `,"file_count":%d,"assets_trusted":%s,"archived":%s,"change_id":%d`,
		len(asset_scan.files),
		out.assets_trusted ? "true" : "false",
		out.archived ? "true" : "false",
		out.change_id)
	if len(out.removed_symlinks) > 0 {
		strings.write_string(&b, `,"removed_symlinks":[`)
		for rs, i in out.removed_symlinks {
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

@(private = "file")
Skill_Adopt_Commit_Result :: struct {
	adopt_id:         string,
	dest_dir:         string,
	archived:         bool,
	assets_trusted:   bool,
	change_id:        u64,
	removed_symlinks: [dynamic]Adoption_Removed_Symlink,
}

@(private = "file")
skill_adopt_commit_one :: proc(
	sdir_raw: string,
	src_dir: string,
	slug: string,
	desc: string,
	body: string,
	extra_frontmatter: [dynamic]string,
	parsed_harnesses: []string,
	parsed_projects: []string,
	harness_lbl: string,
	account_lbl: string,
	asset_scan: Skill_Asset_Scan,
	archive_source: bool,
	cleanup_symlinks: bool,
	planned_symlinks: []Adoption_Removed_Symlink,
	sync_harnesses: bool,
	ledger_who := "user_direct",
	created_by := "user",
) -> (res: Skill_Adopt_Commit_Result, err: string) {
	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)

	real_sdir, derr := memory_ensure_dir_nofollow(sdir_raw)
	if derr != "" do return res, derr

	dest_skill_dir := fmt.tprintf("%s/%s", real_sdir, slug)
	if memory_is_symlink_path(dest_skill_dir) do return res, "target skill directory is a symlink"
	if os.exists(dest_skill_dir) {
		return res, fmt.tprintf("skill %q already exists in Deckhand; pass a different name or archive the existing skill first", slug)
	}
	dest_md := fmt.tprintf("%s/SKILL.md", dest_skill_dir)

	adopted_meta := Skill_Meta{
		name                    = slug,
		description             = desc,
		version                 = 1,
		created_by              = created_by != "" ? created_by : "user",
		status                  = "active",
		allow_atlas_patches     = false,
		allow_atlas_patches_set = true,
		scope                   = Artifact_Scope{
			harnesses = parsed_harnesses,
			projects  = parsed_projects,
		},
		extra_frontmatter       = extra_frontmatter,
	}
	next_md := skill_format_markdown(adopted_meta, body, context.temp_allocator)
	if serr := memory_scan_write_text_opts(next_md, SKILL_BODY_MAX, allow_tabs = true); serr != "" {
		return res, serr
	}
	draft, begin_err := ledger_begin_admission()
	admitting := true
	defer if admitting do ledger_end_admission()
	if begin_err != "" do return res, begin_err
	if archive_source {
		if why := ledger_write_refusal(&draft, "", fs_real_resolve(src_dir)); why != "" do return res, why
	}
	summary := fmt.tprintf("adopted skill %s (%d sibling files)", slug, len(asset_scan.files))
	plan, plan_err := ledger_plan_files(&draft, []Ledger_File_Edit{{
		root = real_sdir, after = next_md,
		item = {id = fmt.tprintf("skill:%s", slug), kind = .Skill, path = dest_md,
		        who = ledger_who != "" ? ledger_who : "user_direct", why = fmt.tprintf("adopted skill from %s", src_dir), diff_summary = summary},
	}})
	if plan_err != "" do return res, plan_err
	if posix.mkdir(strings.clone_to_cstring(dest_skill_dir, context.temp_allocator), posix.S_IRWXU) != .OK do return res, "cannot create new skill directory"
	real_dest_dir := dest_skill_dir

	// Copy all safe sibling assets first (O_NOFOLLOW, st_nlink == 1, verified SHA-256, 0700 exec / 0600 data).
	for asset in asset_scan.files {
		rel_dir := filepath.dir(asset.rel_path)
		if rel_dir != "" && rel_dir != "." {
			if mok, merr := skill_mkdir_rel_nofollow(real_dest_dir, rel_dir); !mok {
				_ = adoption_remove_recursive_nofollow(real_dest_dir)
				return res, merr
			}
		}
		dst_asset := fmt.tprintf("%s/%s", real_dest_dir, asset.rel_path)
		if cok, cerr := skill_copy_verified_asset_nofollow(asset.abs_path, dst_asset, asset.sha256, asset.executable); !cok {
			_ = adoption_remove_recursive_nofollow(real_dest_dir)
			return res, cerr
		}
	}

	// Archive native skill directory BEFORE final ledger commit if requested (rolling back cleanly on error).
	adopt_id := ""
	archived := false
	backup_entry_dir := ""
	backup_dst := ""
	removed_symlinks: [dynamic]Adoption_Removed_Symlink
	if archive_source {
		backups_root := adoption_backups_root(context.temp_allocator)
		if backups_root == "" {
			_ = adoption_remove_recursive_nofollow(real_dest_dir)
			return res, "data directory is not available for adoption backup"
		}
		real_broot, berr := memory_ensure_dir_nofollow(backups_root)
		if berr != "" {
			_ = adoption_remove_recursive_nofollow(real_dest_dir)
			return res, berr
		}

		adopt_id = rule_gen_id("adopt", context.temp_allocator)
		backup_entry_dir = fmt.tprintf("%s/%s", real_broot, adopt_id)
		payload_dir := fmt.tprintf("%s/payload", backup_entry_dir)
		if _, perr2 := memory_ensure_dir_nofollow(payload_dir); perr2 != "" {
			_ = adoption_remove_recursive_nofollow(real_dest_dir)
			return res, perr2
		}
		backup_dst = fmt.tprintf("%s/%s", payload_dir, slug)
		if merr := adoption_move_path(src_dir, backup_dst); merr != "" {
			_ = adoption_remove_recursive_nofollow(backup_entry_dir)
			_ = adoption_remove_recursive_nofollow(real_dest_dir)
			return res, merr
		}
		if cleanup_symlinks && len(planned_symlinks) > 0 {
			removed_symlinks = customization_unlink_alias_symlinks(planned_symlinks, context.temp_allocator)
		}
		now := time.now()._nsec / 1_000_000_000
		manifest := Adoption_Manifest{
			id               = adopt_id,
			kind             = "skill",
			harness          = harness_lbl,
			account          = account_lbl,
			source_path      = src_dir,
			dest_path        = real_dest_dir,
			archived         = true,
			backup_rel       = fmt.tprintf("payload/%s", slug),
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
			_ = adoption_move_path(backup_dst, src_dir)
			_ = customization_recreate_alias_symlinks(removed_symlinks[:], false)
			_ = adoption_remove_recursive_nofollow(backup_entry_dir)
			_ = adoption_remove_recursive_nofollow(real_dest_dir)
			return res, merr2
		}
		archived = true
	}

	if cerr := ledger_execute_files(plan); cerr != "" {
		if archived && !os.exists(src_dir) && !memory_is_symlink_path(src_dir) && adoption_move_path(backup_dst, src_dir) == "" {
			_ = customization_recreate_alias_symlinks(removed_symlinks[:], false)
			_ = adoption_remove_recursive_nofollow(backup_entry_dir)
		}
		if !os.exists(dest_md) && !memory_is_symlink_path(dest_md) do _ = adoption_remove_recursive_nofollow(real_dest_dir)
		return res, cerr
	}
	ledger_end_admission()
	admitting = false
	cid := plan.edit.entries[0].change_id
	skills_snapshot_invalidate_locked()
	memory_sync_trigger()
	if sync_harnesses do _, _ = skills_sync_harnesses_locked()

	// Save the asset trust manifest ONLY AFTER archive + commit succeed (never leaving an orphan
	// manifest on failure), then re-sync harness-skills if requested.
	assets_trusted := false
	if len(asset_scan.files) > 0 {
		manifests := skills_asset_manifests_load_locked(context.temp_allocator)
		manifests[slug] = Skill_Asset_Manifest{
			manifest_sha256 = asset_scan.manifest_sha256,
			file_count      = len(asset_scan.files),
			updated_ts      = time.time_to_unix(time.now()),
		}
		if sok, swerr := skills_asset_manifests_save_locked(manifests); !sok {
			return res, swerr
		}
		if sync_harnesses {
			_, _ = skills_sync_harnesses_locked()
		}
		assets_trusted = true
	}

	return Skill_Adopt_Commit_Result{
		adopt_id         = adopt_id,
		dest_dir         = real_dest_dir,
		archived         = archived,
		assets_trusted   = assets_trusted,
		change_id        = cid,
		removed_symlinks = removed_symlinks,
	}, ""
}

// ---- bulk adoption & bulk asset trust ----

@(private = "file")
Bulk_Adopt_Plan_Item :: struct {
	ns:                Native_Skill_Item,
	slug:              string,
	desc:              string,
	body:              string,
	extra_frontmatter: [dynamic]string,
	real_s:            string,
	asset_scan:        Skill_Asset_Scan,
	digest:            string,
	can_archive:       bool,
}

@(private = "file")
Bulk_Adopt_Skip :: struct {
	name:        string,
	source_path: string,
	harness:     string,
	reason:      string,
}

skills_adopt_all_apply :: proc(c: Skills_Adopt_All, caller: Caller) -> (Result, bool) {
	if !customization_caller_may_mutate(caller) {
		return fail("only the local user or local agent can bulk adopt native skills"), false
	}

	parsed_harnesses, herr := skill_parse_harnesses_csv(c.harnesses, context.temp_allocator)
	if herr != "" do return fail(herr), false

	excluded := make(map[string]bool, 8, context.temp_allocator)
	if ex_raw := strings.trim_space(c.exclude_slugs); ex_raw != "" {
		for tok in strings.split(ex_raw, ",", context.temp_allocator) {
			t := strings.to_lower(strings.trim_space(tok), context.temp_allocator)
			if t != "" do excluded[t] = true
		}
	}

	records, rerr := skills_list_records(context.temp_allocator)
	if rerr != "" do return fail(rerr), false
	dh_slugs := make(map[string]bool, len(records), context.temp_allocator)
	for rec in records {
		if rec.effective_status != "archived" && rec.meta.status != "archived" {
			dh_slugs[rec.meta.name] = true
		}
	}

	sdir_raw := skills_store_dir(context.temp_allocator)
	if sdir_raw == "" do return fail("skills directory is not configured"), false
	if memory_is_symlink_path(sdir_raw) do return fail("skills directory is a symlink"), false

	natives := customization_discover_native_skills(context.temp_allocator)

	selected := make([dynamic]Bulk_Adopt_Plan_Item, 0, len(natives), context.temp_allocator)
	selected_by_slug := make(map[string]int, len(natives), context.temp_allocator)
	skipped := make([dynamic]Bulk_Adopt_Skip, 0, 8, context.temp_allocator)

	for ns in natives {
		slug := strings.to_lower(strings.trim_space(ns.name), context.temp_allocator)
		if !skill_name_ok(slug) {
			append(&skipped, Bulk_Adopt_Skip{name = ns.name, source_path = ns.source_path, harness = ns.harness, reason = "invalid_slug"})
			continue
		}
		if dh_slugs[slug] || os.exists(fmt.tprintf("%s/%s", sdir_raw, slug)) {
			append(&skipped, Bulk_Adopt_Skip{name = slug, source_path = ns.source_path, harness = ns.harness, reason = "already_in_deckhand"})
			continue
		}
		if excluded[slug] {
			append(&skipped, Bulk_Adopt_Skip{name = slug, source_path = ns.source_path, harness = ns.harness, reason = "excluded"})
			continue
		}
		if customization_is_agy_profile_path(ns.source_path) || customization_is_deckhand_owned_path(ns.source_path) {
			append(&skipped, Bulk_Adopt_Skip{name = slug, source_path = ns.source_path, harness = ns.harness, reason = "refused_path"})
			continue
		}

		skill_md_path := fmt.tprintf("%s/SKILL.md", ns.source_path)
		any_sym := ns.is_symlink || ns.has_symlink_ancestor
		src_text, src_exists, src_is_reg, rderr := customization_read_native_bounded(
			skill_md_path,
			CUSTOMIZATION_INSTRUCTION_MAX_BYTES,
			nofollow = !any_sym,
			allocator = context.temp_allocator,
		)
		if rderr != "" || !src_exists || !src_is_reg {
			append(&skipped, Bulk_Adopt_Skip{name = slug, source_path = ns.source_path, harness = ns.harness, reason = rderr != "" ? rderr : "unreadable"})
			continue
		}
		if serr := customization_scan_user_text(src_text); serr != "" {
			append(&skipped, Bulk_Adopt_Skip{name = slug, source_path = ns.source_path, harness = ns.harness, reason = serr})
			continue
		}
		parsed_meta, parsed_body, fm_ok, _ := skill_parse_frontmatter(src_text, context.temp_allocator)
		desc := fm_ok ? strings.trim_space(parsed_meta.description) : ""
		if desc == "" do desc = native_skill_first_desc_line(fm_ok ? parsed_body : src_text, context.temp_allocator)
		if desc == "" do desc = slug
		body := fm_ok ? parsed_body : src_text
		if serr := memory_scan_write_text_opts(desc, SKILL_DESC_MAX, allow_tabs = false); serr != "" {
			append(&skipped, Bulk_Adopt_Skip{name = slug, source_path = ns.source_path, harness = ns.harness, reason = serr})
			continue
		}
		if serr := memory_scan_write_text_opts(body, SKILL_BODY_MAX, allow_tabs = true); serr != "" {
			append(&skipped, Bulk_Adopt_Skip{name = slug, source_path = ns.source_path, harness = ns.harness, reason = serr})
			continue
		}

		real_s := strings.trim_right(fs_real(ns.source_path), "/")
		if real_s == "" || customization_is_agy_profile_path(real_s) || settings_credential_name(real_s) || settings_credential(real_s) || customization_is_deckhand_owned_path(real_s) {
			append(&skipped, Bulk_Adopt_Skip{name = slug, source_path = ns.source_path, harness = ns.harness, reason = "refused_realpath"})
			continue
		}
		asset_scan, aserr := skill_scan_assets(real_s, context.temp_allocator)
		if aserr != "" {
			append(&skipped, Bulk_Adopt_Skip{name = slug, source_path = ns.source_path, harness = ns.harness, reason = aserr})
			continue
		}
		item_digest := skill_adopt_combined_digest(src_text, asset_scan.manifest_sha256, context.temp_allocator)

		if prev_idx, dup := selected_by_slug[slug]; dup {
			reason := selected[prev_idx].digest == item_digest ? "duplicate_identical" : "duplicate_slug"
			append(&skipped, Bulk_Adopt_Skip{name = slug, source_path = ns.source_path, harness = ns.harness, reason = reason})
			continue
		}

		can_arch := ns.can_archive && !ns.read_only && !any_sym

		selected_by_slug[slug] = len(selected)
		append(&selected, Bulk_Adopt_Plan_Item{
			ns                = ns,
			slug              = slug,
			desc              = desc,
			body              = body,
			extra_frontmatter = parsed_meta.extra_frontmatter,
			real_s            = real_s,
			asset_scan        = asset_scan,
			digest            = item_digest,
			can_archive       = can_arch,
		})
	}

	slice.sort_by(selected[:], proc(a, b: Bulk_Adopt_Plan_Item) -> bool {
		if a.slug != b.slug do return a.slug < b.slug
		return a.ns.source_path < b.ns.source_path
	})

	bctx: sha2.Context_256
	sha2.init_256(&bctx)
	for it in selected {
		line := fmt.tprintf("%s\x00%s\x00%s\n", it.slug, it.ns.source_path, it.digest)
		sha2.update(&bctx, transmute([]u8)line)
	}
	bdigest: [sha2.DIGEST_SIZE_256]u8
	sha2.final(&bctx, bdigest[:])
	batch_digest := string(hex.encode(bdigest[:], context.temp_allocator))

	// Dry-run preview when expected_digest == "".
	if strings.trim_space(c.expected_digest) == "" {
		b := strings.builder_make(context.temp_allocator)
		strings.write_string(&b, `{"dry_run":true,"digest":`); json_quote(&b, batch_digest)
		fmt.sbprintf(&b, `,"count":%d,"items":[`, len(selected))
		for it, i in selected {
			if i > 0 do strings.write_byte(&b, ',')
			strings.write_string(&b, `{"slug":`); json_quote(&b, it.slug)
			strings.write_string(&b, `,"source_path":`); json_quote(&b, it.ns.source_path)
			strings.write_string(&b, `,"harness":`); json_quote(&b, it.ns.harness)
			strings.write_string(&b, `,"account":`); json_quote(&b, it.ns.account)
			strings.write_string(&b, `,"digest":`); json_quote(&b, it.digest)
			fmt.sbprintf(&b, `,"file_count":%d,"can_archive":%s,"linked_paths":[`,
				len(it.asset_scan.files), it.can_archive ? "true" : "false")
			for lp, li in it.ns.linked_paths {
				if li > 0 do strings.write_byte(&b, ',')
				json_quote(&b, lp)
			}
			strings.write_string(&b, `]}`)
		}
		strings.write_string(&b, `],"skipped":[`)
		for sk, i in skipped {
			if i > 0 do strings.write_byte(&b, ',')
			strings.write_string(&b, `{"name":`); json_quote(&b, sk.name)
			strings.write_string(&b, `,"source_path":`); json_quote(&b, sk.source_path)
			strings.write_string(&b, `,"harness":`); json_quote(&b, sk.harness)
			strings.write_string(&b, `,"reason":`); json_quote(&b, sk.reason)
			strings.write_byte(&b, '}')
		}
		strings.write_string(&b, `]}`)
		return {ok = true, data = strings.to_string(b)}, false
	}

	// Execute bulk adoption.
	if strings.trim_space(c.expected_digest) != batch_digest {
		return fail("native skills changed since preview (expected_digest mismatch)"), false
	}

	if !memory_is_local_user(caller) {
		qsum := fmt.tprintf("Bulk adopt %d native skill(s)%s", len(selected), c.archive_source ? " (archive native copies)" : "")
		if qres, handled := customization_gate_or_queue(caller, c, qsum, ""); handled {
			return qres, false
		}
	}

	Adopted_Entry :: struct {
		slug:             string,
		adopt_id:         string,
		source_path:      string,
		dest_path:        string,
		archived:         bool,
		assets_trusted:   bool,
		file_count:       int,
		removed_symlinks: []Adoption_Removed_Symlink,
		kept_symlinks:    []string,
	}
	Failed_Entry :: struct {
		slug:        string,
		source_path: string,
		error:       string,
	}

	adopted := make([dynamic]Adopted_Entry, 0, len(selected), context.temp_allocator)
	failed := make([dynamic]Failed_Entry, 0, 4, context.temp_allocator)

	for it in selected {
		// Copy-only automatically for agy or symlinked items so they never fail the batch.
		item_archive := c.archive_source && it.can_archive
		planned_syms: [dynamic]Adoption_Removed_Symlink
		kept_syms: [dynamic]string
		if item_archive && c.cleanup_symlinks && len(it.ns.linked_paths) > 0 {
			planned_syms, kept_syms = customization_prepare_alias_symlinks(it.real_s, it.ns.linked_paths[:], context.temp_allocator)
		}
		item_created_by := "user"
		if !memory_is_local_user(caller) && !customization_is_writable_harness_path(it.ns.source_path) {
			item_created_by = "agent"
		}
		out, cerr := skill_adopt_commit_one(
			sdir_raw,
			it.ns.source_path,
			it.slug,
			it.desc,
			it.body,
			it.extra_frontmatter,
			parsed_harnesses,
			nil,
			it.ns.harness,
			it.ns.account,
			it.asset_scan,
			item_archive,
			c.cleanup_symlinks,
			planned_syms[:],
			sync_harnesses = false,
			ledger_who = customization_ledger_who(caller),
			created_by = item_created_by,
		)
		if cerr != "" {
			append(&failed, Failed_Entry{slug = it.slug, source_path = it.ns.source_path, error = cerr})
			continue
		}
		append(&adopted, Adopted_Entry{
			slug             = it.slug,
			adopt_id         = out.adopt_id,
			source_path      = it.ns.source_path,
			dest_path        = out.dest_dir,
			archived         = out.archived,
			assets_trusted   = out.assets_trusted,
			file_count       = len(it.asset_scan.files),
			removed_symlinks = out.removed_symlinks[:],
			kept_symlinks    = kept_syms[:],
		})
	}

	if len(adopted) > 0 {
		sync.lock(&skills_mu)
		_, _ = skills_sync_harnesses_locked()
		sync.unlock(&skills_mu)
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"dry_run":false,"digest":`); json_quote(&b, batch_digest)
	fmt.sbprintf(&b, `,"adopted_count":%d,"adopted":[`, len(adopted))
	for ad, i in adopted {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"slug":`); json_quote(&b, ad.slug)
		strings.write_string(&b, `,"adopt_id":`); json_quote(&b, ad.adopt_id)
		strings.write_string(&b, `,"source_path":`); json_quote(&b, ad.source_path)
		strings.write_string(&b, `,"dest_path":`); json_quote(&b, ad.dest_path)
		fmt.sbprintf(&b, `,"archived":%s,"assets_trusted":%s,"file_count":%d`,
			ad.archived ? "true" : "false",
			ad.assets_trusted ? "true" : "false",
			ad.file_count)
		if len(ad.removed_symlinks) > 0 {
			strings.write_string(&b, `,"removed_symlinks":[`)
			for rs, ri in ad.removed_symlinks {
				if ri > 0 do strings.write_byte(&b, ',')
				json_quote(&b, rs.link_path)
			}
			strings.write_byte(&b, ']')
		}
		if len(ad.kept_symlinks) > 0 {
			strings.write_string(&b, `,"kept_symlinks":[`)
			for kp, ki in ad.kept_symlinks {
				if ki > 0 do strings.write_byte(&b, ',')
				json_quote(&b, kp)
			}
			strings.write_byte(&b, ']')
		}
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, `],"skipped":[`)
	for sk, i in skipped {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"name":`); json_quote(&b, sk.name)
		strings.write_string(&b, `,"source_path":`); json_quote(&b, sk.source_path)
		strings.write_string(&b, `,"harness":`); json_quote(&b, sk.harness)
		strings.write_string(&b, `,"reason":`); json_quote(&b, sk.reason)
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, `],"failed":[`)
	for fl, i in failed {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"slug":`); json_quote(&b, fl.slug)
		strings.write_string(&b, `,"source_path":`); json_quote(&b, fl.source_path)
		strings.write_string(&b, `,"error":`); json_quote(&b, fl.error)
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, `]}`)
	return {ok = true, data = strings.to_string(b)}, false
}

@(private = "package")
Skill_Dirty_Asset_Digest_Item :: struct {
	slug:            string,
	manifest_sha256: string,
}

// Computes a deterministic SHA-256 digest over sorted (slug, current_manifest_sha256)
// of all currently dirty non-archived skills. Caller must hold skills_mu.
@(private = "package")
skills_trust_all_compute_digest_locked :: proc(
	records: []Skill_Record,
	manifests: map[string]Skill_Asset_Manifest,
	allocator := context.temp_allocator,
) -> (digest: string, items: [dynamic]Skill_Dirty_Asset_Digest_Item) {
	items = make([dynamic]Skill_Dirty_Asset_Digest_Item, 0, 8, allocator)
	for rec in records {
		if rec.effective_status == "archived" || rec.meta.status == "archived" do continue
		ast := skill_assets_status_locked(rec.meta.name, filepath.dir(rec.abs_path), rec.meta.created_by, manifests, context.temp_allocator)
		if !ast.dirty do continue
		append(&items, Skill_Dirty_Asset_Digest_Item{
			slug            = strings.clone(rec.meta.name, allocator),
			manifest_sha256 = strings.clone(ast.manifest_sha256, allocator),
		})
	}
	slice.sort_by(items[:], proc(a, b: Skill_Dirty_Asset_Digest_Item) -> bool {
		return a.slug < b.slug
	})
	ctx: sha2.Context_256
	sha2.init_256(&ctx)
	for it in items {
		line := fmt.tprintf("%s\x00%s\n", it.slug, it.manifest_sha256)
		sha2.update(&ctx, transmute([]u8)line)
	}
	raw: [sha2.DIGEST_SIZE_256]u8
	sha2.final(&ctx, raw[:])
	return strings.clone(string(hex.encode(raw[:], context.temp_allocator)), allocator), items
}

skills_trust_all_apply :: proc(c: Skills_Trust_All, caller: Caller) -> (Result, bool) {
	if !customization_caller_may_mutate(caller) {
		return fail("only the local user or local agent can trust skill assets"), false
	}

	records, rerr := skills_list_records(context.temp_allocator)
	if rerr != "" do return fail(rerr), false

	exp_digest := strings.trim_space(c.expected_digest)

	// Compute deterministic dirty-asset digest for agent safety-dial gating before taking the lock.
	if !memory_is_local_user(caller) {
		sync.lock(&skills_mu)
		manifests := skills_asset_manifests_load_locked(context.temp_allocator)
		cur_digest, dirty_items := skills_trust_all_compute_digest_locked(records[:], manifests, context.temp_allocator)
		sync.unlock(&skills_mu)
		if exp_digest != "" && cur_digest != exp_digest {
			return fail("dirty skill assets changed since trust request (expected_digest mismatch)"), false
		}
		pinned := c
		pinned.expected_digest = cur_digest
		qsum := fmt.tprintf("Trust sibling assets for %d Deckhand skill(s)", len(dirty_items))
		if qres, handled := customization_gate_or_queue(caller, pinned, qsum, ""); handled {
			return qres, false
		}
	}

	Trusted_Entry :: struct {
		name:            string,
		manifest_sha256: string,
		file_count:      int,
	}
	Failed_Entry :: struct {
		name:  string,
		error: string,
	}

	trusted := make([dynamic]Trusted_Entry, 0, 8, context.temp_allocator)
	failed := make([dynamic]Failed_Entry, 0, 4, context.temp_allocator)

	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)

	manifests := skills_asset_manifests_load_locked(context.temp_allocator)
	if exp_digest != "" {
		cur_digest, _ := skills_trust_all_compute_digest_locked(records[:], manifests, context.temp_allocator)
		if cur_digest != exp_digest {
			return fail("dirty skill assets changed since trust request (expected_digest mismatch)"), false
		}
	}
	changed := false
	now_ts := time.time_to_unix(time.now())

	for rec in records {
		if rec.effective_status == "archived" || rec.meta.status == "archived" do continue
		skill_dir := filepath.dir(rec.abs_path)
		if !os.is_dir(skill_dir) do continue

		scan, serr := skill_scan_assets(skill_dir, context.temp_allocator)
		if serr != "" {
			append(&failed, Failed_Entry{name = rec.meta.name, error = serr})
			continue
		}
		if len(scan.files) == 0 do continue

		if existing, has := manifests[rec.meta.name]; has {
			if existing.manifest_sha256 == scan.manifest_sha256 && existing.file_count == len(scan.files) {
				continue
			}
		}

		manifests[rec.meta.name] = Skill_Asset_Manifest{
			manifest_sha256 = scan.manifest_sha256,
			file_count      = len(scan.files),
			updated_ts      = now_ts,
		}
		changed = true
		append(&trusted, Trusted_Entry{
			name            = rec.meta.name,
			manifest_sha256 = scan.manifest_sha256,
			file_count      = len(scan.files),
		})
	}

	if changed {
		if sok, swerr := skills_asset_manifests_save_locked(manifests); !sok {
			return fail(swerr), false
		}
		if _, sync_err := skills_sync_harnesses_locked(); sync_err != "" {
			return fail(sync_err), false
		}
	}

	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"trusted_count":%d,"trusted":[`, len(trusted))
	for tr, i in trusted {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"name":`); json_quote(&b, tr.name)
		strings.write_string(&b, `,"manifest_sha256":`); json_quote(&b, tr.manifest_sha256)
		fmt.sbprintf(&b, `,"file_count":%d}}`, tr.file_count)
	}
	strings.write_string(&b, `],"failed":[`)
	for fl, i in failed {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"name":`); json_quote(&b, fl.name)
		strings.write_string(&b, `,"error":`); json_quote(&b, fl.error)
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, `]}`)
	return {ok = true, data = strings.to_string(b)}, false
}
