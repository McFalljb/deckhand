package core

// Unified Skills Inventory, Read-Only Native Skill Discovery, Single-Click Scope/Trust
// Mutations, and Reversible Multi-File Skill Adoption.

import "base:runtime"
import "core:crypto/sha2"
import "core:encoding/hex"
import "core:fmt"
import "core:mem/virtual"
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
	expected_path:       string        `cmd:"omit,red=bytes"`,
	expected_hash:       string        `cmd:"omit,red=bytes"`,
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

@(private = "file")
customization_skill_harness_ok :: proc(h: string) -> bool {
	switch h {
	case "pi", "claude", "codex", "agy", "copilot":
		return true
	}
	return false
}

@(private = "file")
customization_skill_status_ok :: proc(s: string) -> bool {
	switch s {
	case "draft", "active", "stale", "archived":
		return true
	}
	return false
}

// Pure read-only structural invariant over discovered native skills.
// Verifies valid harness/account enums, clean non-escaping non-credential/non-profile paths,
// flag consistency (symlink/archive/read-only/copilot), sorted unique asset paths, distinct
// linked_paths, and unique canonical realpaths when deduplicated.
@(private = "package")
customization_native_skills_check :: proc(items: []Native_Skill_Item, deduplicated := true) -> bool {
	seen_src := make(map[string]bool, len(items), context.temp_allocator)
	seen_real := make(map[string]bool, len(items), context.temp_allocator)
	for ns in items {
		if ns.name == "" || !customization_skill_harness_ok(ns.harness) || ns.account == "" do return false
		if ns.source_path == "" || !strings.has_prefix(ns.source_path, "/") || strings.index_byte(ns.source_path, 0) >= 0 || customization_path_has_dotdot(ns.source_path) {
			return false
		}
		if customization_is_agy_profile_path(ns.source_path) || settings_credential_name(ns.source_path) || settings_credential(ns.source_path) {
			return false
		}
		if ns.is_symlink && !ns.has_symlink_ancestor do return false
		if ns.can_archive && (ns.read_only || ns.is_symlink || ns.has_symlink_ancestor) do return false
		if ns.harness == "copilot" && (!ns.read_only || ns.can_archive) do return false
		if ns.file_count < 0 || ns.file_count != len(ns.asset_files) do return false
		for af, j in ns.asset_files {
			if af == "" || strings.has_prefix(af, "/") || strings.index_byte(af, 0) >= 0 || customization_path_has_dotdot(af) {
				return false
			}
			if j > 0 && ns.asset_files[j - 1] >= af do return false
		}
		seen_lp := make(map[string]bool, len(ns.linked_paths), context.temp_allocator)
		for lp in ns.linked_paths {
			if lp == "" || lp == ns.source_path || !strings.has_prefix(lp, "/") || strings.index_byte(lp, 0) >= 0 || customization_path_has_dotdot(lp) {
				return false
			}
			if seen_lp[lp] do return false
			seen_lp[lp] = true
		}
		if deduplicated {
			if seen_src[ns.source_path] do return false
			seen_src[ns.source_path] = true
			rp := strings.trim_right(fs_real(ns.source_path), "/")
			if rp == "" do rp = ns.source_path
			if seen_real[rp] do return false
			seen_real[rp] = true
		}
	}
	return true
}

@(private = "file")
customization_native_allowed_for_session :: proc(ns: Native_Skill_Item, harness, via_harness: string) -> bool {
	switch harness {
	case "pi":
		return ns.harness == "pi" || (via_harness == "agy" && ns.harness == "agy")
	case "claude":
		return ns.harness == "claude"
	case "codex":
		return ns.harness == "codex" || (ns.harness == "pi" && ns.also_codex)
	case "agy":
		return ns.harness == "agy" || (ns.harness == "pi" && ns.also_codex)
	case "copilot":
		return ns.harness == "copilot" || (ns.harness == "pi" && ns.also_codex)
	}
	return false
}

// Pure read-only structural invariant over skills_inventory state before JSON marshaling.
// Validates Deckhand records (strictly sorted unique slugs, valid status/provenance/scope/paths),
// raw and deduplicated native skills (conservation of sources & linked_paths), and session-scope
// isolation when sess_scope.scoped is true.
@(private = "package")
skills_inventory_check :: proc(
	visible_records: []Skill_Record,
	raw_natives: []Native_Skill_Item,
	natives: []Native_Skill_Item,
	sess_scope: Skill_Session_Scope,
) -> bool {
	if !customization_native_skills_check(raw_natives, deduplicated = false) do return false
	if !customization_native_skills_check(natives, deduplicated = true) do return false
	if len(natives) > len(raw_natives) do return false

	raw_paths := make(map[string]bool, len(raw_natives), context.temp_allocator)
	for ns in raw_natives {
		raw_paths[ns.source_path] = true
	}
	for ns in natives {
		if !raw_paths[ns.source_path] do return false
		for lp in ns.linked_paths {
			if !raw_paths[lp] do return false
		}
	}

	if sess_scope.scoped {
		if sess_scope.harness != "" && !customization_skill_harness_ok(sess_scope.harness) do return false
		if sess_scope.via_harness != "" && sess_scope.via_harness != "agy" do return false
		if sess_scope.harness == "" && (len(raw_natives) != 0 || len(natives) != 0) do return false
		for ns in raw_natives {
			if !customization_native_allowed_for_session(ns, sess_scope.harness, sess_scope.via_harness) do return false
		}
		for ns in natives {
			if !customization_native_allowed_for_session(ns, sess_scope.harness, sess_scope.via_harness) do return false
		}
	}

	for rec, i in visible_records {
		if !skill_name_ok(rec.meta.name) do return false
		if i > 0 && visible_records[i - 1].meta.name >= rec.meta.name do return false
		if rec.meta.version < 1 || rec.meta.usage_count < 0 || rec.meta.last_used_ts < 0 do return false
		if rec.meta.created_by != "user" && rec.meta.created_by != "agent" do return false
		if !customization_skill_status_ok(rec.meta.status) || !customization_skill_status_ok(rec.effective_status) do return false
		if rec.always_listed != (rec.effective_status == "active") do return false
		if rec.abs_path == "" || !strings.has_prefix(rec.abs_path, "/") || customization_path_has_dotdot(rec.abs_path) || !strings.has_suffix(rec.abs_path, "/SKILL.md") {
			return false
		}
		if !rec.meta.scope.invalid {
			for sh in rec.meta.scope.harnesses {
				if !customization_skill_harness_ok(sh) do return false
			}
		}
		if sess_scope.scoped {
			if !skill_receivable_by_session(rec, sess_scope.project_root, sess_scope.harness, sess_scope.model, sess_scope.via_harness) {
				return false
			}
		}
	}
	return true
}

@(private = "file")
customization_bulk_adopt_plan_check :: proc(
	selected: []Bulk_Adopt_Plan_Item,
	excluded: map[string]bool,
	dh_slugs: map[string]bool,
) -> bool {
	seen_slugs := make(map[string]bool, len(selected), context.temp_allocator)
	for it, i in selected {
		if !skill_name_ok(it.slug) || seen_slugs[it.slug] do return false
		seen_slugs[it.slug] = true
		if excluded[it.slug] || dh_slugs[it.slug] do return false
		if it.digest == "" || it.real_s == "" || !strings.has_prefix(it.real_s, "/") || customization_path_has_dotdot(it.real_s) {
			return false
		}
		if customization_is_agy_profile_path(it.ns.source_path) || customization_is_deckhand_owned_path(it.ns.source_path) {
			return false
		}
		if customization_is_agy_profile_path(it.real_s) || settings_credential_name(it.real_s) || settings_credential(it.real_s) || customization_is_deckhand_owned_path(it.real_s) {
			return false
		}
		if it.can_archive && (!it.ns.can_archive || it.ns.read_only || it.ns.is_symlink || it.ns.has_symlink_ancestor) {
			return false
		}
		if i > 0 {
			prev := selected[i - 1]
			if prev.slug > it.slug || (prev.slug == it.slug && prev.ns.source_path > it.ns.source_path) {
				return false
			}
		}
	}
	return true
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
	if customization_is_agy_profile_path(clean_root) || settings_credential_name(clean_root) {
		return
	}
	if path_kind(clean_root) != .Dir do return
	if settings_credential(clean_root) do return
	if real_root := fs_real(clean_root); real_root != "" && customization_is_agy_profile_path(real_root) {
		return
	}

	entries, ok := fsnap_list(clean_root)
	if !ok do return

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

		if customization_is_agy_profile_path(sdir) || settings_credential_name(sdir) {
			continue
		}
		if path_kind(sdir) != .Dir do continue
		if settings_credential(sdir) do continue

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
					if ct, is_cl := tab.kind.(Agent_Tab); is_cl && agent_tab_harness(ct.harness) == h && ct.account != "" {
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
	out := customization_dedup_native_skills(raw[:], allocator)
	when ODIN_TEST {
		assert(customization_native_skills_check(out[:], deduplicated = true), "customization_native_skills_check failed")
	}
	return out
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

@(private = "file")
skills_inventory_collect_raw :: proc(c: Skills_Inventory, caller: Caller, allocator := context.temp_allocator) -> (out: Atlas_Wire_Skills_Inventory, has_project: bool, err: string) {
	sess_scope, sc_err := skills_resolve_caller_scope(
		caller,
		c.project_id,
		"project tabs can only inspect skills for their own project",
		allocator,
	)
	if sc_err != "" do return {}, false, sc_err

	records, rerr := skills_list_records(allocator)
	if rerr != "" do return {}, false, rerr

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
			allocator,
		)
	} else {
		visible_records = records[:]
		raw_natives = customization_discover_native_skills_raw(allocator)
	}
	natives := customization_dedup_native_skills(raw_natives[:], allocator)
	when ODIN_TEST {
		if !skills_inventory_check(visible_records, raw_natives[:], natives[:], sess_scope) {
			return {}, false, "invalid skills inventory"
		}
	}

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
	has_project = proj_cwd != ""

	if sess_scope.scoped {
		out.scope = "session"
		out.project = sess_scope.project_root
		out.harness = sess_scope.harness
		out.via = sess_scope.via_harness
	}

	actual_canon := ""
	if sess_scope.scoped {
		actual_canon = scope_canonical_repo_root(sess_scope.project_root, context.temp_allocator)
	}

	if len(visible_records) > 0 {
		dh_list := make([]Atlas_Wire_Deckhand_Skill, len(visible_records), allocator)
		for rec, idx in visible_records {
			skill_dir := filepath.dir(rec.abs_path)
			ast := skill_assets_status_locked(rec.meta.name, skill_dir, rec.meta.created_by, manifests, context.temp_allocator)
			if rec.effective_status == "archived" || rec.meta.status == "archived" {
				ast.dirty = false
				ast.trusted = false
			}

			matches_project := false
			if proj_cwd != "" {
				proj_only := rec.meta.scope
				proj_only.harnesses = nil
				proj_only.models = nil
				matches_project = scope_matches(proj_only, proj_cwd, "", "")
			}

			scope_projects: []string
			scope_projects_other := 0
			if !sess_scope.scoped {
				scope_projects = rec.meta.scope.projects
			} else if len(rec.meta.scope.projects) > 0 {
				kept := make([dynamic]string, 0, len(rec.meta.scope.projects), allocator)
				for sp in rec.meta.scope.projects {
					if scope_project_entry_matches(sp, actual_canon) {
						append(&kept, sp)
					} else {
						scope_projects_other += 1
					}
				}
				scope_projects = kept[:]
			}

			shadows := make([dynamic]Atlas_Wire_Skill_Shadow, 0, 0, allocator)
			if sess_scope.scoped {
				if rec.effective_status == "active" && !rec.meta.scope.invalid {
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
							append(&shadows, Atlas_Wire_Skill_Shadow{
								harness        = sess_scope.harness,
								account        = ns.account,
								source_path    = ns.source_path,
								pi_native_wins = sess_scope.harness == "pi",
							})
						}
						if sess_scope.via_harness == "agy" && (ns.harness == "agy" || ns.also_codex) && skill_scope_matches_harness(rec.meta.scope, "agy") {
							append(&shadows, Atlas_Wire_Skill_Shadow{
								harness        = "agy",
								account        = ns.account,
								source_path    = ns.source_path,
								pi_native_wins = false,
							})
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
							append(&shadows, Atlas_Wire_Skill_Shadow{harness = "pi", account = ns.account, source_path = ns.source_path, pi_native_wins = true})
						}
						if overlaps_codex {
							append(&shadows, Atlas_Wire_Skill_Shadow{harness = "codex", account = ns.account, source_path = ns.source_path, pi_native_wins = false})
						}
						if overlaps_agy {
							append(&shadows, Atlas_Wire_Skill_Shadow{harness = "agy", account = ns.account, source_path = ns.source_path, pi_native_wins = false})
						}
						if overlaps_copilot {
							append(&shadows, Atlas_Wire_Skill_Shadow{harness = "copilot", account = ns.account, source_path = ns.source_path, pi_native_wins = false})
						}
						continue
					}
					if !overlaps_pi && !overlaps_claude && !overlaps_codex && !overlaps_agy && !overlaps_copilot do continue
					append(&shadows, Atlas_Wire_Skill_Shadow{
						harness        = ns.harness,
						account        = ns.account,
						source_path    = ns.source_path,
						pi_native_wins = overlaps_pi,
					})
				}
			}

			dh_list[idx] = {
				name                 = rec.meta.name,
				description          = rec.meta.description,
				status               = rec.effective_status,
				created_by           = rec.meta.created_by,
				version              = rec.meta.version,
				usage_count          = rec.meta.usage_count,
				last_used_ts         = rec.meta.last_used_ts,
				locked               = rec.meta.locked,
				pinned               = rec.meta.pinned,
				allow_atlas_patches  = rec.meta.allow_atlas_patches,
				evidence             = memory_redact(rec.meta.evidence, allocator),
				matches_project      = matches_project,
				scope_harnesses      = rec.meta.scope.harnesses,
				scope_projects       = scope_projects,
				scope_projects_other = scope_projects_other,
				scope_models         = rec.meta.scope.models,
				scope_invalid        = rec.meta.scope.invalid,
				path                 = rec.abs_path,
				assets               = {
					file_count  = ast.file_count,
					total_bytes = ast.total_bytes,
					has_assets  = ast.has_assets,
					trusted     = ast.trusted,
					dirty       = ast.dirty,
				},
				shadowed_by          = shadows[:],
			}
		}
		out.deckhand_skills = dh_list
	}

	if len(natives) > 0 {
		ns_list := make([]Atlas_Wire_Native_Skill, len(natives), allocator)
		for ns, idx in natives {
			ns_list[idx] = {
				name                 = ns.name,
				description          = ns.description,
				harness              = ns.harness,
				also_codex           = ns.also_codex,
				account              = ns.account,
				source_path          = ns.source_path,
				is_symlink           = ns.is_symlink,
				has_symlink_ancestor = ns.has_symlink_ancestor,
				can_archive          = ns.can_archive,
				can_remove           = native_skill_can_remove(ns),
				file_count           = ns.file_count,
				asset_files          = ns.asset_files[:],
				linked_paths         = ns.linked_paths[:],
				already_in_deckhand  = dh_slugs[ns.name],
			}
		}
		out.native_skills = ns_list
	}

	return out, has_project, ""
}

@(private = "package")
skills_inventory_collect :: proc(c: Skills_Inventory, caller: Caller, allocator := context.temp_allocator) -> (out: Atlas_Wire_Skills_Inventory, err: string) {
	out, _, err = skills_inventory_collect_raw(c, caller, allocator)
	return
}

skills_inventory_apply :: proc(c: Skills_Inventory, caller: Caller) -> (Result, bool) {
	out, has_project, err := skills_inventory_collect_raw(c, caller, context.temp_allocator)
	if err != "" do return fail(err), false

	b := strings.builder_make(context.temp_allocator)
	strings.write_byte(&b, '{')
	if out.scope != "" {
		strings.write_string(&b, `"scope":"session","project":`); json_quote(&b, out.project)
		strings.write_string(&b, `,"harness":`); json_quote(&b, out.harness)
		if out.via != "" {
			strings.write_string(&b, `,"via":`); json_quote(&b, out.via)
		}
		strings.write_byte(&b, ',')
	}
	strings.write_string(&b, `"deckhand_skills":[`)

	for s, idx in out.deckhand_skills {
		if idx > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"name":`); json_quote(&b, s.name)
		strings.write_string(&b, `,"description":`); json_quote(&b, s.description)
		strings.write_string(&b, `,"status":`); json_quote(&b, s.status)
		strings.write_string(&b, `,"created_by":`); json_quote(&b, s.created_by)
		fmt.sbprintf(&b, `,"version":%d,"usage_count":%d,"last_used_ts":%d,"locked":%s,"pinned":%s,"allow_atlas_patches":%s,"evidence":`,
			s.version,
			s.usage_count,
			s.last_used_ts,
			s.locked ? "true" : "false",
			s.pinned ? "true" : "false",
			s.allow_atlas_patches ? "true" : "false")
		json_quote(&b, s.evidence)
		if has_project {
			fmt.sbprintf(&b, `,"matches_project":%s`, s.matches_project ? "true" : "false")
		}
		strings.write_string(&b, `,"scope_harnesses":[`)
		for sh, si in s.scope_harnesses {
			if si > 0 do strings.write_byte(&b, ',')
			json_quote(&b, sh)
		}
		strings.write_string(&b, `],"scope_projects":[`)
		for sp, si in s.scope_projects {
			if si > 0 do strings.write_byte(&b, ',')
			json_quote(&b, sp)
		}
		strings.write_byte(&b, ']')
		if s.scope_projects_other > 0 {
			fmt.sbprintf(&b, `,"scope_projects_other":%d`, s.scope_projects_other)
		}
		strings.write_string(&b, `,"scope_models":[`)
		for sm, si in s.scope_models {
			if si > 0 do strings.write_byte(&b, ',')
			json_quote(&b, sm)
		}
		fmt.sbprintf(&b, `],"scope_invalid":%s,"path":`, s.scope_invalid ? "true" : "false")
		json_quote(&b, s.path)
		fmt.sbprintf(&b, `,"assets":{{"file_count":%d,"total_bytes":%d,"has_assets":%s,"trusted":%s,"dirty":%s}},"shadowed_by":[`,
			s.assets.file_count,
			s.assets.total_bytes,
			s.assets.has_assets ? "true" : "false",
			s.assets.trusted ? "true" : "false",
			s.assets.dirty ? "true" : "false")
		for sh, si in s.shadowed_by {
			if si > 0 do strings.write_byte(&b, ',')
			strings.write_string(&b, `{"harness":`); json_quote(&b, sh.harness)
			strings.write_string(&b, `,"account":`); json_quote(&b, sh.account)
			strings.write_string(&b, `,"source_path":`); json_quote(&b, sh.source_path)
			fmt.sbprintf(&b, `,"pi_native_wins":%s}}`, sh.pi_native_wins ? "true" : "false")
		}
		strings.write_string(&b, `]}`)
	}

	strings.write_string(&b, `],"native_skills":[`)
	for ns, idx in out.native_skills {
		if idx > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"name":`); json_quote(&b, ns.name)
		strings.write_string(&b, `,"description":`); json_quote(&b, ns.description)
		strings.write_string(&b, `,"harness":`); json_quote(&b, ns.harness)
		fmt.sbprintf(&b, `,"also_codex":%s`, ns.also_codex ? "true" : "false")
		strings.write_string(&b, `,"account":`); json_quote(&b, ns.account)
		strings.write_string(&b, `,"source_path":`); json_quote(&b, ns.source_path)
		fmt.sbprintf(&b, `,"is_symlink":%s,"has_symlink_ancestor":%s,"can_archive":%s,"can_remove":%s,"file_count":%d,"asset_files":[`,
			ns.is_symlink ? "true" : "false",
			ns.has_symlink_ancestor ? "true" : "false",
			ns.can_archive ? "true" : "false",
			ns.can_remove ? "true" : "false",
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
		fmt.sbprintf(&b, `],"already_in_deckhand":%s}}`, ns.already_in_deckhand ? "true" : "false")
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
	source, source_err := adoption_capture(skill_dir, "SKILL.md")
	if source_err != "" || source.digest != (prev_exists ? ledger_payload_hash(LEDGER_FILE_DOMAIN, prev_raw, context.temp_allocator) : "missing") do return fail("skill changed before removal"), false
	archive: Adoption_Archive
	// Refresh the live tree after releasing writer exclusion, even when
	// publication was uncertain or the original could not be moved back.
	defer if archive.payload.path != archive.payload.origin {
		skills_snapshot_invalidate_locked()
		library_store_invalidate({.Watch_Dirs})
		memory_sync_trigger()
		_, _ = skills_sync_harnesses_locked()
	}
	{
		d, err := ledger_begin_admission()
		defer ledger_end_admission()
		if err != "" do return fail(err), false
		drop, why := ledger_plan_drop(&d, fmt.tprintf("skill:%s", name), .Skill, skill_dir, "user removed skill", fmt.tprintf("removed skills/%s (backup %s)", name, backup_id))
		if why != "" do return fail(why), false
		archive, err = adoption_prepare_archive(&d, source, {id = backup_id, kind = "skill_removed", harness = "deckhand", account = "default", source_path = skill_dir})
		if err != "" do return fail(err), false
		data, derr := skill_archive_data(&d, name, archive.entry)
		if derr != "" do return fail(derr), false
		if why := adoption_execute_archive(&archive); why != "" do return fail(why), false
		uncertain := false
		why = skill_archive_write(&data)
		if why == "" do why = ledger_publish_drop(drop, &uncertain)
		if uncertain do return fail(fmt.tprintf("%s; archived at %s", why, archive.entry)), false
		if why != "" do return fail(adoption_cancel_archive(&archive, skill_archive_cancel(data, why))), false
	}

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

	source, source_err := adoption_capture(skill_dir, "SKILL.md")
	if source_err != "" || source.digest != ledger_payload_hash(LEDGER_FILE_DOMAIN, raw, context.temp_allocator) do return fail("skill changed before purge"), false
	defer if source.path != source.origin {
		skills_snapshot_invalidate_locked()
		library_store_invalidate({.Watch_Dirs})
		memory_sync_trigger()
		_, _ = skills_sync_harnesses_locked()
	}
	id := rule_gen_id("sk")
	stage := fmt.tprintf("%s/.pending-%s", real_sdir, id)
	trash := fmt.tprintf("%s/.purge-%s", real_sdir, id)
	{
		d, err := ledger_begin_admission()
		defer ledger_end_admission()
		if err != "" do return fail(err), false
		drop, why := ledger_plan_drop(&d, fmt.tprintf("skill:%s", name), .Skill, skill_dir, "user permanently deleted archived skill", fmt.tprintf("deleted skills/%s permanently", name), purge = true)
		if why != "" do return fail(why), false
		data, derr := skill_archive_data(&d, name, "")
		if derr != "" do return fail(derr), false
		if why := adoption_move(&source, stage); why != "" do return fail(why), false
		uncertain := false
		why = skill_archive_write(&data)
		if why == "" do why = ledger_publish_drop(drop, &uncertain)
		if uncertain do return fail(fmt.tprintf("%s; retained at %s", why, stage)), false
		if why != "" {
			why = skill_archive_cancel(data, why)
			if err := adoption_move(&source, skill_dir); err != "" do return fail(fmt.tprintf("%s; %s; retained at %s", why, err, stage)), false
			return fail(why), false
		}
		purge_sweep_leftovers(real_sdir)
		if why := adoption_move(&source, trash); why != "" do return fail(fmt.tprintf("removed but cannot confirm cleanup: %s; inspect %s", why, source.path)), false
		purge_remove_tree_nofollow(real_sdir, trash)
	}

	if os.exists(trash) || memory_is_symlink_path(trash) {
		// out of the list, its manifests, stats, exports and ledger entry gone: only files stayed
		return fail(fmt.tprintf("skill %q was deleted and is out of the list, but some of its files could not be removed: %s (the next permanent delete tries again)", name, trash)), false
	}
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"ok":true,"name":`); json_quote(&b, name)
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, false
}

// Files paired with a removed or restored skill. Save the previous trust
// and stats in its archive before replacing either live entry.
@(private = "package")
Skill_Archive_Data :: struct {
	trust, stats, saved_trust, saved_stats: Adoption_Update,
}

@(private = "package")
skill_archive_data :: proc(d: ^Ledger_Data, name, save_dir: string, restore_dir := "", payload := "") -> (data: Skill_Archive_Data, err: string) {
	data.trust, err = adoption_prepare_update(d, skills_asset_manifests_path())
	if err != "" do return {}, err
	data.stats, err = adoption_prepare_update(d, skills_stats_path())
	if err != "" do return {}, err
	bad: bool
	manifests := skills_asset_manifests_load_locked(read_error = &bad)
	if bad do return {}, "cannot read skill trust manifest"
	stats := skills_stats_load_locked(read_error = &bad)
	if bad do return {}, "cannot read skill stats"
	for u in ([2]Adoption_Update{data.trust, data.stats}) {
		if u.original.parent.st_ino != 0 && ledger_confirm_target(u.original) != "" do return {}, "skill metadata changed"
	}
	prior_m, has_m := manifests[name]
	prior_s, has_s := stats[name]
	if has_m && save_dir != "" {
		data.saved_trust, err = adoption_prepare_update(d, fmt.tprintf("%s/asset-manifest.json", save_dir))
		if err != "" do return {}, err
		one := make(map[string]Skill_Asset_Manifest, 1, context.temp_allocator)
		one[name] = prior_m
		data.saved_trust.after = skills_asset_manifests_format_json(one)
	}
	if has_s && save_dir != "" {
		data.saved_stats, err = adoption_prepare_update(d, fmt.tprintf("%s/skill-stats.json", save_dir))
		if err != "" do return {}, err
		one := make(map[string]Skill_Stat, 1, context.temp_allocator)
		one[name] = prior_s
		data.saved_stats.after = skills_stats_format_json(one)
	}
	delete_key(&manifests, name)
	delete_key(&stats, name)
	if restore_dir != "" {
		saved_m := skills_asset_manifests_load_locked(path_override = fmt.tprintf("%s/asset-manifest.json", restore_dir), read_error = &bad)
		if bad do return {}, "cannot read archived skill trust"
		saved_s := skills_stats_load_locked(path_override = fmt.tprintf("%s/skill-stats.json", restore_dir), read_error = &bad)
		if bad do return {}, "cannot read archived skill stats"
		if m, ok := saved_m[name]; ok {
			scan, why := skill_scan_assets(payload, context.temp_allocator)
			if why == "" && len(scan.files) == m.file_count && scan.manifest_sha256 == m.manifest_sha256 {
				manifests[name] = m
				has_m = true
			}
		}
		if st, ok := saved_s[name]; ok {
			stats[name] = st
			has_s = true
		}
	}
	if has_m do data.trust.after = skills_asset_manifests_format_json(manifests)
	if has_s do data.stats.after = skills_stats_format_json(stats)
	return
}

@(private = "package")
skill_archive_write :: proc(data: ^Skill_Archive_Data) -> string {
	for u in ([4]^Adoption_Update{&data.saved_trust, &data.saved_stats, &data.trust, &data.stats}) {
		if err := adoption_write_update(u); err != "" do return err
	}
	return ""
}

@(private = "package")
skill_archive_cancel :: proc(data: Skill_Archive_Data, reason: string) -> string {
	why := adoption_cancel_update(data.stats, reason)
	why = adoption_cancel_update(data.trust, why)
	if why != reason do return why
	return adoption_cancel_update(data.saved_trust, adoption_cancel_update(data.saved_stats, why))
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
	if memory_is_symlink_path(backups_root) do return fail("refused symlink backup directory"), false
	real_broot := fs_real_resolve(backups_root)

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
		mpath := fmt.tprintf("%s/manifest.json", backup_entry_dir)
		update, why := adoption_prepare_update(&draft, mpath)
		if why != "" || os.exists(backup_entry_dir) do return fail("cannot reserve symlink backup"), false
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
		update.after = adoption_manifest_body(manifest)
		if why := adoption_write_update(&update); why != "" do return fail(why), false
		current: posix.stat_t
		if posix.lstat(csrc, &current) != .OK || current.st_ino != st.st_ino || current.st_dev != st.st_dev || !posix.S_ISLNK(current.st_mode) || posix.unlink(csrc) != .OK {
			return fail(adoption_cancel_update(update, "cannot unlink changed symlink")), false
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

	source, source_err := adoption_capture(real_s, "SKILL.md")
	if source_err != "" || source.object.st_dev != st.st_dev || source.object.st_ino != st.st_ino do return fail("native skill changed"), false
	a, why := adoption_prepare_archive(&draft, source, {
		id = backup_id, kind = "native_skill_removed", harness = matched_ns.harness, account = matched_ns.account,
		source_path = src_dir, removed_symlinks = planned_symlinks[:],
	})
	if why != "" do return fail(why), false
	if why := adoption_execute_archive(&a); why != "" do return fail(why), false
	removed_symlinks := a.manifest.removed_symlinks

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

	editing := c.expected_path != "" || c.expected_hash != ""
	if editing && (!memory_is_local_user(caller) || c.expected_path == "" || c.expected_hash == "" || c.expected_version <= 0) {
		return fail("a local editor snapshot is required"), false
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

	if editing {
		if why := tool_edit_check(abs_path, c.expected_path); why != "" do return fail(why), false
		if customization_sha256_hex(prev_raw) != c.expected_hash do return fail("Skill changed on disk. Reopen it before saving."), false
	}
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
	if editing {
		strings.write_string(&b, `,"hash":`); json_quote(&b, customization_sha256_hex(next_raw))
		tool_edit_project_roots(&b)
	}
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

@(private = "file")
customization_refused_skill_marker :: proc(path: string) -> bool {
	return path == "" || customization_is_deckhand_owned_path(path) || customization_is_agy_profile_path(path) || settings_credential_name(path) || settings_credential(path)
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

	if any_sym && customization_refused_skill_marker(fs_real(skill_md_path)) do return fail("refused linked skill source"), false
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

	items := []Bulk_Adopt_Plan_Item{{
		ns = {source_path = src_dir, harness = harness_lbl, account = account_lbl}, slug = slug, desc = desc, body = body,
		extra_frontmatter = parsed_meta.extra_frontmatter, real_s = real_s, asset_scan = asset_scan, digest = digest,
		can_archive = can_archive, links = planned_symlinks[:],
	}}
	if why := skill_adopt_selection(items, sdir_raw, parsed_harnesses, parsed_projects, caller, c.archive_source, false); why != "" do return fail(why), false
	if items[0].failure != "" do return fail(items[0].failure), false
	out := items[0].result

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
	removed_symlinks: []Adoption_Removed_Symlink,
}

// The caller owns skills_mu and one admission across the whole selection.
// Preparation never creates a destination or moves a native source.
@(private = "file")
skill_adopt_prepare :: proc(d: ^Ledger_Data, it: ^Bulk_Adopt_Plan_Item, sdir: string, harnesses, projects: []string, who, created_by: string, archive: bool, links: []Adoption_Removed_Symlink) -> string {
	dir := fmt.tprintf("%s/%s", fs_real_resolve(sdir), it.slug)
	if os.exists(dir) || memory_is_symlink_path(dir) do return fmt.tprintf("skill %q already exists in Deckhand; pass a different name or archive the existing skill first", it.slug)
	if err := adoption_preflight(d, dir); err != "" do return err
	path := fmt.tprintf("%s/SKILL.md", dir)
	if err := adoption_preflight(d, path); err != "" do return err
	for asset in it.asset_scan.files {
		if err := adoption_preflight(d, fmt.tprintf("%s/%s", dir, asset.rel_path)); err != "" do return err
	}
	if len(it.asset_scan.files) > 0 {
		if err := adoption_preflight(d, skills_asset_manifests_path()); err != "" do return err
	}
	if fs_real_resolve(it.ns.source_path) != it.real_s do return "native skill moved since preview"
	why: string
	if archive {
		it.archive, why = adoption_prepare_archive(d, it.source, Adoption_Manifest{
			id = rule_gen_id("adopt"), kind = "skill", harness = it.ns.harness, account = it.ns.account,
			source_path = it.ns.source_path, dest_path = dir, backup_rel = fmt.tprintf("payload/%s", it.slug), removed_symlinks = links,
		})
		if why != "" do return why
	}
	next := skill_format_markdown(Skill_Meta{
		name = it.slug, description = it.desc, version = 1, created_by = created_by, status = "active",
		allow_atlas_patches_set = true, scope = {harnesses = harnesses, projects = projects}, extra_frontmatter = it.extra_frontmatter,
	}, it.body, context.temp_allocator)
	if err := memory_scan_write_text_opts(next, SKILL_BODY_MAX, allow_tabs = true); err != "" do return err
	it.plan, why = ledger_plan_files(d, []Ledger_File_Edit{{
		root = fs_real_resolve(sdir), after = next,
		item = {id = fmt.tprintf("skill:%s", it.slug), kind = .Skill, path = path, who = who,
		        why = fmt.tprintf("adopted skill from %s", it.ns.source_path),
		        diff_summary = fmt.tprintf("adopted skill %s (%d sibling files)", it.slug, len(it.asset_scan.files))},
	}})
	return why
}

@(private = "file")
skill_adopt_verify :: proc(it: ^Bulk_Adopt_Plan_Item) -> bool {
	arena: virtual.Arena
	_ = virtual.arena_init_growing(&arena)
	defer virtual.arena_destroy(&arena)
	context.temp_allocator = virtual.arena_allocator(&arena)
	if !adoption_matches(it.source) || fs_real_resolve(it.ns.source_path) != it.real_s do return false
	marker := fmt.tprintf("%s/SKILL.md", it.real_s)
	if it.linked_marker.path != "" {
		if fs_real_resolve(marker) != it.linked_marker.path || !adoption_matches(it.linked_marker) do return false
		marker = it.linked_marker.path
	}
	raw, exists, regular, err := customization_read_native_bounded(marker, CUSTOMIZATION_INSTRUCTION_MAX_BYTES, nofollow = true)
	if err != "" || !exists || !regular do return false
	scan, why := skill_scan_assets(it.real_s, context.temp_allocator)
	return why == "" && skill_adopt_combined_digest(raw, scan.manifest_sha256) == it.digest
}

@(private = "file")
skill_adopt_execute :: proc(it: ^Bulk_Adopt_Plan_Item, trust: ^Ledger_Target, manifests: ^map[string]Skill_Asset_Manifest) -> (res: Skill_Adopt_Commit_Result, err: string) {
	if !skill_adopt_verify(it) do return {}, "native skill changed since preview"
	entry := it.plan.edit.entries[0]
	dir := filepath.dir(entry.path)
	if _, why := memory_ensure_dir_nofollow(filepath.dir(dir)); why != "" do return {}, why
	if posix.mkdir(strings.clone_to_cstring(dir, context.temp_allocator), posix.S_IRWXU) != .OK do return {}, "cannot create new skill directory"
	root, root_err := adoption_capture(dir)
	if root_err != "" do return {}, root_err
	owned_dirs := make([dynamic]Adoption_Object, context.temp_allocator)
	append(&owned_dirs, root)
	copied := make([]Ledger_Target, len(it.asset_scan.files), context.temp_allocator)
	defer if res.change_id == 0 {
		#reverse for t in copied {
			if t.path != "" && ledger_rollback(t, {path = t.path, parent = t.parent, digest = "missing"}, "") != "" do err = fmt.tprintf("%s; retained changed asset at %s", err, t.path)
		}
		#reverse for created in owned_dirs {
			p := strings.clone_to_cstring(created.path, context.temp_allocator)
			st: posix.stat_t
			if posix.lstat(p, &st) == .OK && st.st_dev == created.object.st_dev && st.st_ino == created.object.st_ino do posix.rmdir(p)
		}
	}
	for asset, i in it.asset_scan.files {
		if ok, why := skill_mkdir_rel_nofollow(dir, filepath.dir(asset.rel_path), &owned_dirs); !ok do return {}, why
		dst := fmt.tprintf("%s/%s", dir, asset.rel_path)
		if ok, why := skill_copy_verified_asset_nofollow(asset.abs_path, dst, asset.sha256, asset.executable, &copied[i]); !ok do return {}, why
	}
	archive := it.archive
	if !skill_adopt_verify(it) do return {}, "native skill changed during copy"
	if why := adoption_execute_archive(&archive); why != "" do return {}, why
	if why := ledger_execute_files(it.plan); why != "" do return {}, adoption_cancel_archive(&archive, why)
	res = Skill_Adopt_Commit_Result{
		adopt_id = it.archive.manifest.id, dest_dir = dir, archived = it.archive.entry != "", change_id = entry.change_id,
		removed_symlinks = archive.manifest.removed_symlinks,
	}
	if len(copied) == 0 do return res, ""
	for t in copied do if ledger_confirm_target(t) != "" do return res, "adopted, but sibling asset changed; trust not saved"
	manifests^[it.slug] = Skill_Asset_Manifest{manifest_sha256 = it.asset_scan.manifest_sha256, file_count = len(copied), updated_ts = time.time_to_unix(time.now())}
	installed, why := ledger_install(trust^, skills_asset_manifests_format_json(manifests^))
	if why != "" do return res, fmt.tprintf("adopted, but trust save failed: %s", why)
	trust^ = installed
	res.assets_trusted = true
	return res, ""
}

@(private = "file")
skill_adopt_selection :: proc(selected: []Bulk_Adopt_Plan_Item, sdir: string, harnesses, projects: []string, caller: Caller, archive, cleanup: bool) -> string {
	if len(selected) == 0 do return ""
	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)
	changed := false
	defer if changed {
		skills_snapshot_invalidate_locked()
		library_store_invalidate({.Watch_Dirs})
		memory_sync_trigger()
		_, _ = skills_sync_harnesses_locked()
	}
	for &it in selected {
		item_archive := archive && it.can_archive
		marker := "SKILL.md"
		path := fmt.tprintf("%s/%s", it.real_s, marker)
		if !it.can_archive && memory_is_symlink_path(path) {
			// Copy only: bind both the directory and the resolved regular
			// file. Never follow the link when moving a native source.
			real := fs_real(path)
			if customization_refused_skill_marker(real) do return "refused linked skill source"
			linked, err := adoption_capture(real)
			if err != "" || !posix.S_ISREG(linked.object.st_mode) do return "invalid linked skill source"
			it.linked_marker = linked
			marker = ""
		}
		source, why := adoption_capture(it.real_s, marker)
		if why != "" do return why
		it.source = source
		if item_archive && cleanup && len(it.ns.linked_paths) > 0 {
			planned, kept := customization_prepare_alias_symlinks(it.real_s, it.ns.linked_paths[:])
			it.links, it.kept = planned[:], kept[:]
		}
	}
	d, begin_err := ledger_begin_admission()
	defer ledger_end_admission()
	if begin_err != "" do return begin_err
	needs_trust := false
	for &it in selected {
		item_archive := archive && it.can_archive
		created_by := !memory_is_local_user(caller) && !customization_is_writable_harness_path(it.ns.source_path) ? "agent" : "user"
		if why := skill_adopt_prepare(&d, &it, sdir, harnesses, projects, customization_ledger_who(caller), created_by, item_archive, it.links); why != "" do return why
		if len(it.asset_scan.files) > 0 do needs_trust = true
	}
	trust: Ledger_Target
	manifests: map[string]Skill_Asset_Manifest
	if needs_trust {
		trust, begin_err = ledger_capture_target(fs_real_resolve(skills_asset_manifests_path()))
		if begin_err != "" do return begin_err
		bad: bool
		manifests = skills_asset_manifests_load_locked(read_error = &bad)
		if bad do return "cannot read skill trust manifest"
		if why := ledger_confirm_target(trust); why != "" do return why
	}
	for &it in selected {
		if !skill_adopt_verify(&it) do return "native skill changed since preview"
	}
	for &it in selected {
		// Copy and snapshot scratch is per item. Only the result's aliases
		// and error escape; IDs and paths already belong to the plan.
		owner := context.temp_allocator
		arena: virtual.Arena
		_ = virtual.arena_init_growing(&arena)
		defer virtual.arena_destroy(&arena)
		context.temp_allocator = virtual.arena_allocator(&arena)
		it.result, it.failure = skill_adopt_execute(&it, &trust, &manifests)
		it.failure = strings.clone(it.failure, owner)
		it.result.dest_dir = strings.clone(it.result.dest_dir, owner)
		it.result.removed_symlinks = slice.clone(it.result.removed_symlinks, owner)
		for &link in it.result.removed_symlinks {
			link.link_path = strings.clone(link.link_path, owner)
			link.target = strings.clone(link.target, owner)
		}
		if it.result.assets_trusted do trust.digest = strings.clone(trust.digest, owner)
		context.temp_allocator = owner
		if it.result.change_id != 0 do changed = true
		if it.failure != "" do break
	}
	return ""
}

// ---- bulk adoption & bulk asset trust ----

@(private = "file")
Bulk_Adopt_Plan_Item :: struct {
	source:            Adoption_Object,
	linked_marker:     Adoption_Object,
	archive:           Adoption_Archive,
	plan:              Ledger_File_Plan,
	links:             []Adoption_Removed_Symlink,
	kept:              []string,
	result:            Skill_Adopt_Commit_Result,
	failure:           string,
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
		if any_sym && customization_refused_skill_marker(fs_real(skill_md_path)) {
			append(&skipped, Bulk_Adopt_Skip{name = slug, source_path = ns.source_path, harness = ns.harness, reason = "refused_realpath"})
			continue
		}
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
	when ODIN_TEST {
		if !customization_bulk_adopt_plan_check(selected[:], excluded, dh_slugs) {
			return fail("invalid bulk adopt plan"), false
		}
	}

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

	if err := skill_adopt_selection(selected[:], sdir_raw, parsed_harnesses, nil, caller, c.archive_source, c.cleanup_symlinks); err != "" do return fail(err), false
	for it in selected {
		out := it.result
		if it.failure != "" do append(&failed, Failed_Entry{slug = it.slug, source_path = it.ns.source_path, error = it.failure})
		if out.change_id == 0 do break
		append(&adopted, Adopted_Entry{
			slug             = it.slug,
			adopt_id         = out.adopt_id,
			source_path      = it.ns.source_path,
			dest_path        = out.dest_dir,
			archived         = out.archived,
			assets_trusted   = out.assets_trusted,
			file_count       = len(it.asset_scan.files),
			removed_symlinks = out.removed_symlinks[:],
			kept_symlinks    = it.kept,
		})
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
