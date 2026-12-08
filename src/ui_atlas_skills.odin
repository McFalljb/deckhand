package main

// Atlas Skills & Rules tab: unified skills library, scope picker, native skill adoption/trust/remove,
// tracked instruction rules, drift lint, and the Skills & Rules tab layout.

import "base:runtime"
import "core:fmt"
import "core:mem/virtual"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core"
import clay "../build/clay-odin"

ATLAS_SKILL_HARNESS_STRIDE :: ATLAS_HARNESS_COUNT + 1

Atlas_Skill_Filter :: enum u8 {
	All,
	Deckhand,
	Native,
	Atlas_Learned,
	Shadowed,
	Archived,
}

ATLAS_SKILL_FILTER_LABELS := [Atlas_Skill_Filter]string{
	.All           = "All",
	.Deckhand      = "Deckhand",
	.Native        = "Native",
	.Atlas_Learned = "Atlas learned",
	.Shadowed      = "Shadowed",
	.Archived      = "Archived",
}

Atlas_Skill_Adopt_Op :: enum u8 {
	None,
	Single_Preview,
	Single_Confirm,
	Bulk_Preview,
	Bulk_Confirm,
}

Atlas_Skill_Scope_Picker_Mode :: enum u8 {
	None,
	Deckhand_Skill,
	Adopt_Single,
}

Atlas_Skill_Project_Option :: struct {
	canonical:  string, // heap
	name:       string, // heap
	short_path: string, // heap
	selected:   bool,
	focused:    bool,
	open:       bool,
	pinned:     bool,
	newest_ns:  i64,
}

Atlas_Skill_Scope_Picker :: struct {
	mode:             Atlas_Skill_Scope_Picker_Mode,
	skill_name:       string, // heap
	expected_version: int,
	scope_invalid:    bool,
	scope_harnesses:  string, // heap
}

Atlas_Skill_Scope_Req :: struct {
	name:         string, // heap
	label:        string, // heap
	err_fallback: string, // heap
}

// ---- Skills & Rules refresh/apply ----

atlas_skills_refresh :: proc(force := false) {
	atlas_res_refresh(.Skills, force)
}

@(private = "package")
atlas_skills_apply :: proc(r: core.Result) {
	wire: core.Atlas_Wire_Skills_Inventory
	ok, a := atlas_res_decode(.Skills, r, &wire, "skills inventory")
	if !ok do return
	dhs := make([dynamic]core.Atlas_Wire_Deckhand_Skill, len(wire.deckhand_skills), len(wire.deckhand_skills), a)
	copy(dhs[:], wire.deckhand_skills)
	nats := make([dynamic]core.Atlas_Wire_Native_Skill, len(wire.native_skills), len(wire.native_skills), a)
	copy(nats[:], wire.native_skills)
	atlas_page.skills = dhs
	atlas_page.native_skills = nats
}

atlas_skill_matches_scope :: proc(sk: core.Atlas_Wire_Deckhand_Skill) -> bool {
	if !atlas_page.tab_scope_filter.active do return true
	if sk.scope_invalid do return false
	return atlas_tab_scope_matches(
		atlas_join_csv(sk.scope_projects),
		atlas_join_csv(sk.scope_harnesses),
		atlas_join_csv(sk.scope_models),
	)
}

atlas_rules_refresh :: proc(force := false) {
	atlas_res_refresh(.Rules, force)
}

atlas_rules_apply :: proc(r: core.Result) {
	wire: core.Atlas_Wire_Rule_List
	ok, a := atlas_res_decode(.Rules, r, &wire, "tracked rules")
	if !ok do return
	props := make([dynamic]core.Atlas_Wire_Rule_Proposal, len(wire.proposals), len(wire.proposals), a)
	copy(props[:], wire.proposals)
	atlas_page.rule_proposals = props
	atlas_page.tracked_rules = wire.rules
	atlas_page.drift_summary = ""
}

atlas_tracked_rule_matches_scope :: proc(tr: core.Atlas_Wire_Tracked_Rule) -> bool {
	if !atlas_page.tab_scope_filter.active || tr.target_kind != "project" do return true
	proj_dir := tr.target_file != "" ? filepath.dir(tr.target_file) : ""
	return atlas_tab_scope_matches(proj_dir, "", "")
}

atlas_drift_lint_run :: proc() {
	if atlas_op_in_flight(.Drift_Lint) do return
	_ = atlas_op_start(.Drift_Lint, core.Rule_Drift_Lint{})
}

atlas_drift_lint_done :: proc(_: Atlas_Op_Kind, r: core.Result, _, _, _: string, _: u64, _: bool) -> bool {
	wire: core.Atlas_Wire_Drift_Lint
	if atlas_decode_temp(r.data, &wire) {
		msg := wire.warning_count == 0 ? fmt.tprintf("Drift lint clean (%d files scanned)", wire.files_scanned) : fmt.tprintf("Drift lint: %d warning(s) across %d files", wire.warning_count, wire.files_scanned)
		if atlas_page.res[.Rules].arena_init {
			atlas_page.drift_summary = strings.clone(msg, virtual.arena_allocator(&atlas_page.res[.Rules].arena))
		}
		toast_show(msg, err = wire.warning_count > 0)
	}
	return true
}

atlas_rule_decision_done :: proc(kind: Atlas_Op_Kind, _: core.Result, key, _, _: string, _: u64, _: bool) -> bool {
	reject := kind == .Rule_Reject
	for &p in atlas_page.rule_proposals {
		if p.id == key {
			p.status = reject ? "rejected" : "approved"
			break
		}
	}
	toast_show(reject ? fmt.tprintf("Dismissed rule %s", key) : fmt.tprintf("Turned on rule %s", key))
	return true
}

atlas_skill_status_done :: proc(kind: Atlas_Op_Kind, _: core.Result, key, _, _: string, _: u64, _: bool) -> bool {
	#partial switch kind {
	case .Skill_Graduate:  toast_show(fmt.tprintf("Turned on skill %s", key))
	case .Skill_Archive:   toast_show(fmt.tprintf("Archived skill %s", key))
	case .Skill_Unarchive: toast_show(fmt.tprintf("Unarchived skill %s", key))
	}
	return true
}

atlas_skill_remove_fail :: proc(_: Atlas_Op_Kind, _: core.Result, _, _, _: string, _: u64, _: bool) -> bool {
	atlas_skills_refresh(force = true)
	return false
}

atlas_skill_remove_done :: proc(_: Atlas_Op_Kind, _: core.Result, key, arg1, arg2: string, _: u64, is_sym: bool) -> bool {
	if rc, ok := atlas_page.drawer.(Atlas_Drawer_Skill_Remove); ok && rc.kind == arg1 {
		if (arg1 == "deckhand" && rc.name == key) || (arg1 == "native" && rc.source_path == key) {
			atlas_drawer_clear()
		}
	}
	if arg1 == "deckhand" && atlas_page.skill_picker.mode == .Deckhand_Skill && atlas_page.skill_picker.skill_name == key {
		atlas_skill_picker_clear()
	}
	lbl := arg2 != "" ? arg2 : key
	if arg1 == "native" && is_sym {
		toast_show(fmt.tprintf("Removed symlink for %s (restorable in History & Safety)", lbl))
	} else {
		toast_show(fmt.tprintf("Removed skill %s (restorable in History & Safety)", lbl))
	}
	return true
}

atlas_skill_trust_done :: proc(_: Atlas_Op_Kind, _: core.Result, key, _, _: string, _: u64, _: bool) -> bool {
	for &sk in atlas_page.skills {
		if sk.name == key {
			sk.assets.dirty = false
			sk.assets.trusted = true
			break
		}
	}
	toast_show(fmt.tprintf("Synced updated files for %s", key))
	return true
}

// ---- Skill adopt / bulk adopt / trust-all / scope async flows (Client_Async) ----

@(private = "file")
atlas_skill_alt_slug :: proc(slug: string, allocator := context.temp_allocator) -> string {
	suffix := strings.has_suffix(slug, "-imported") ? "-2" : "-imported"
	max_base := 64 - len(suffix)
	base := len(slug) > max_base ? slug[:max_base] : slug
	base = strings.trim_right(base, "-_")
	if base == "" do base = "skill"
	return fmt.aprintf("%s%s", base, suffix, allocator = allocator)
}

atlas_skill_picker_clear :: proc() {
	if picker_is(.Skill_Scope) do picker_close(cancelled = false)
	heap := runtime.heap_allocator()
	p := &atlas_page.skill_picker
	delete(p.skill_name, heap)
	delete(p.scope_harnesses, heap)
	p^ = {}
}

atlas_skill_adopt_op_clear :: proc(abandon := false) {
	client_async_drop(&atlas_page.skill_adopt_async, abandon = abandon)
	atlas_page.skill_adopt_op = .None
	atlas_load_str_set(&atlas_page.skill_adopt_req_source, "")
	atlas_load_str_set(&atlas_page.skill_adopt_req_slug, "")
	atlas_page.skill_adopt_req_count = 0
}

atlas_skill_scope_op_clear :: proc(abandon := false) {
	client_async_drop(&atlas_page.skill_scope_async, abandon = abandon)
	atlas_load_str_set(&atlas_page.skill_scope_req.name, "")
	atlas_load_str_set(&atlas_page.skill_scope_req.label, "")
	atlas_load_str_set(&atlas_page.skill_scope_req.err_fallback, "")
}

atlas_skill_adopt_preview :: proc(source_path: string, target_name := "") {
	if source_path == "" do return
	if atlas_page.skill_adopt_async.active && (atlas_page.skill_adopt_op == .Single_Confirm || atlas_page.skill_adopt_op == .Bulk_Confirm) do return
	if !atlas_drawer_can_replace(Atlas_Drawer_Skill_Adopt) do atlas_drawer_clear()
	atlas_page.skill_adopt_op = .Single_Preview
	atlas_load_str_set(&atlas_page.skill_adopt_req_source, source_path)
	atlas_load_str_set(&atlas_page.skill_adopt_req_slug, "")
	atlas_page.skill_adopt_req_count = 0
	r, ready, err := client_async_start(&atlas_page.skill_adopt_async, core.Skill_Adopt{
		source_path     = source_path,
		name            = target_name,
		archive_source  = false,
		expected_digest = "",
	})
	if err != "" {
		atlas_skill_adopt_op_clear(abandon = false)
		toast_show(err, err = true)
		return
	}
	if ready {
		atlas_skill_adopt_op_clear(abandon = false)
		atlas_skill_adopt_preview_apply(r)
	}
}

@(private = "file")
atlas_skill_adopt_preview_apply :: proc(r: core.Result) {
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Could not preview skill adoption", err = true)
		return
	}
	if r.pending || r.data == "" {
		toast_show("Could not preview skill adoption — background core reply did not finish", err = true)
		return
	}
	wire: core.Atlas_Wire_Skill_Adopt_Preview
	if !atlas_decode_temp(r.data, &wire) {
		toast_show("Could not parse skill adoption preview", err = true)
		return
	}
	if !atlas_drawer_can_replace(Atlas_Drawer_Skill_Adopt) do return
	prev_projects := ""
	if sa, ok := atlas_page.drawer.(Atlas_Drawer_Skill_Adopt); ok && sa.source_path == wire.source_path && sa.projects != "" {
		prev_projects = strings.clone(sa.projects, context.temp_allocator)
	}
	heap := runtime.heap_allocator()
	atlas_drawer_set(Atlas_Drawer_Skill_Adopt{
		source_path          = strings.clone(wire.source_path, heap),
		slug                 = strings.clone(wire.slug, heap),
		description          = strings.clone(wire.description, heap),
		harness              = strings.clone(wire.harness, heap),
		account              = strings.clone(wire.account, heap),
		digest               = strings.clone(wire.digest, heap),
		asset_files          = strings.clone(atlas_join_csv(wire.asset_files), heap),
		projects             = prev_projects != "" ? strings.clone(prev_projects, heap) : "",
		file_count           = wire.file_count,
		conflict             = wire.conflict,
		has_symlink_ancestor = wire.has_symlink_ancestor,
		can_archive          = wire.can_archive,
		archive_source       = wire.can_archive,
	})
	app.redraw = true
}

atlas_skill_adopt_confirm :: proc() {
	sa, active := atlas_page.drawer.(Atlas_Drawer_Skill_Adopt)
	if !active || atlas_page.skill_adopt_async.active do return
	arch := sa.can_archive && sa.archive_source
	slug := strings.clone(sa.slug, context.temp_allocator)
	atlas_page.skill_adopt_op = .Single_Confirm
	if atlas_page.skill_picker.mode == .Adopt_Single {
		atlas_skill_picker_clear()
	}
	atlas_load_str_set(&atlas_page.skill_adopt_req_source, "")
	atlas_load_str_set(&atlas_page.skill_adopt_req_slug, slug)
	atlas_page.skill_adopt_req_count = 0
	r, ready, err := client_async_start(&atlas_page.skill_adopt_async, core.Skill_Adopt{
		source_path      = sa.source_path,
		name             = sa.slug,
		projects         = sa.projects,
		archive_source   = arch,
		cleanup_symlinks = arch,
		expected_digest  = sa.digest,
	})
	if err != "" {
		atlas_skill_adopt_op_clear(abandon = false)
		toast_show(err, err = true)
		return
	}
	if ready {
		atlas_skill_adopt_op_clear(abandon = false)
		atlas_skill_adopt_confirm_apply(r, slug)
	}
}

@(private = "file")
atlas_skill_adopt_confirm_apply :: proc(r: core.Result, slug: string) {
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Could not adopt skill", err = true)
		return
	}
	if r.pending {
		toast_show("Could not adopt skill — background core reply did not finish", err = true)
		return
	}
	toast_show(fmt.tprintf("Adopted skill %s into Deckhand", slug))
	atlas_drawer_clear_if(Atlas_Drawer_Skill_Adopt)
	atlas_res_invalidate({.Skills, .Adoptions})
	atlas_refresh_all()
}

atlas_skills_adopt_all_preview :: proc() {
	if atlas_page.skill_adopt_async.active {
		if atlas_page.skill_adopt_op == .Bulk_Preview || atlas_page.skill_adopt_op == .Single_Confirm || atlas_page.skill_adopt_op == .Bulk_Confirm {
			return
		}
	}
	if !atlas_drawer_can_replace(Atlas_Drawer_Skills_Adopt_All) do atlas_drawer_clear()
	atlas_page.skill_adopt_op = .Bulk_Preview
	atlas_load_str_set(&atlas_page.skill_adopt_req_source, "")
	atlas_load_str_set(&atlas_page.skill_adopt_req_slug, "")
	atlas_page.skill_adopt_req_count = 0
	r, ready, err := client_async_start(&atlas_page.skill_adopt_async, core.Skills_Adopt_All{
		archive_source   = false,
		cleanup_symlinks = false,
		expected_digest  = "",
	})
	if err != "" {
		atlas_skill_adopt_op_clear(abandon = false)
		toast_show(err, err = true)
		return
	}
	if ready {
		atlas_skill_adopt_op_clear(abandon = false)
		atlas_skills_adopt_all_preview_apply(r)
	}
}

@(private = "file")
atlas_skills_adopt_all_preview_apply :: proc(r: core.Result) {
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Could not preview bulk skill adoption", err = true)
		return
	}
	if r.pending || r.data == "" {
		toast_show("Could not preview bulk skill adoption — background core reply did not finish", err = true)
		return
	}
	wire: core.Atlas_Wire_Skills_Adopt_All_Preview
	if !atlas_decode_temp(r.data, &wire) {
		toast_show("Could not parse bulk adoption preview", err = true)
		return
	}
	if wire.count <= 0 {
		toast_show("No adoptable native skills found")
		return
	}
	if !atlas_drawer_can_replace(Atlas_Drawer_Skills_Adopt_All) do return
	atlas_drawer_set(Atlas_Drawer_Skills_Adopt_All{
		count          = wire.count,
		skipped_count  = len(wire.skipped),
		digest         = strings.clone(wire.digest, runtime.heap_allocator()),
		archive_source = true,
	})
	app.redraw = true
}

atlas_skills_adopt_all_confirm :: proc() {
	ba, active := atlas_page.drawer.(Atlas_Drawer_Skills_Adopt_All)
	if !active || atlas_page.skill_adopt_async.active do return
	expected_count := ba.count
	atlas_page.skill_adopt_op = .Bulk_Confirm
	atlas_load_str_set(&atlas_page.skill_adopt_req_source, "")
	atlas_load_str_set(&atlas_page.skill_adopt_req_slug, "")
	atlas_page.skill_adopt_req_count = expected_count
	r, ready, err := client_async_start(&atlas_page.skill_adopt_async, core.Skills_Adopt_All{
		archive_source   = ba.archive_source,
		cleanup_symlinks = ba.archive_source,
		expected_digest  = ba.digest,
	})
	if err != "" {
		atlas_skill_adopt_op_clear(abandon = false)
		toast_show(err, err = true)
		return
	}
	if ready {
		atlas_skill_adopt_op_clear(abandon = false)
		atlas_skills_adopt_all_confirm_apply(r, expected_count)
	}
}

@(private = "file")
atlas_skills_adopt_all_confirm_apply :: proc(r: core.Result, expected_count: int) {
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Could not bulk adopt skills", err = true)
		return
	}
	if r.pending {
		toast_show("Could not bulk adopt skills — background core reply did not finish", err = true)
		return
	}
	adopted_n := expected_count
	failed_n := 0
	wire: core.Atlas_Wire_Skills_Adopt_All_Result
	if atlas_decode_temp(r.data, &wire) {
		adopted_n = wire.adopted_count
		failed_n = len(wire.failed)
	}
	if failed_n > 0 {
		if adopted_n > 0 {
			toast_show(fmt.tprintf("Adopted %d native skill(s), %d failed", adopted_n, failed_n), err = true)
		} else {
			toast_show(fmt.tprintf("Failed to adopt %d native skill(s)", failed_n), err = true)
		}
	} else {
		toast_show(fmt.tprintf("Adopted %d native skill(s) into Deckhand", adopted_n))
	}
	atlas_drawer_clear_if(Atlas_Drawer_Skills_Adopt_All)
	atlas_res_invalidate({.Skills, .Adoptions})
	atlas_refresh_all()
}

atlas_skill_adopt_poll :: proc() -> bool {
	status, r := client_async_poll(&atlas_page.skill_adopt_async, ATLAS_ACTION_TIMEOUT)
	if status == .Idle || status == .Pending do return false
	op := atlas_page.skill_adopt_op
	slug := strings.clone(atlas_page.skill_adopt_req_slug, context.temp_allocator)
	expected_count := atlas_page.skill_adopt_req_count
	atlas_skill_adopt_op_clear(abandon = false)
	#partial switch status {
	case .Done:
		switch op {
		case .Single_Preview: atlas_skill_adopt_preview_apply(r)
		case .Single_Confirm: atlas_skill_adopt_confirm_apply(r, slug)
		case .Bulk_Preview:   atlas_skills_adopt_all_preview_apply(r)
		case .Bulk_Confirm:   atlas_skills_adopt_all_confirm_apply(r, expected_count)
		case .None:
		}
	case .Lost:
		toast_show(LOST_NOTE, err = true)
	case .Timed_Out:
		if op == .Single_Confirm || op == .Bulk_Confirm {
			atlas_drawer_clear_if(Atlas_Drawer_Skill_Adopt)
			atlas_drawer_clear_if(Atlas_Drawer_Skills_Adopt_All)
			toast_show("Still running in the background — refreshing")
			atlas_refresh_all()
		} else {
			toast_show("Timed out loading preview", err = true)
		}
	}
	return true
}

atlas_skills_trust_all_run :: proc() {
	if atlas_page.skills_trust_all_async.active do return
	r, ready, err := client_async_start(&atlas_page.skills_trust_all_async, core.Skills_Trust_All{})
	if err != "" {
		toast_show(err, err = true)
		return
	}
	if ready do atlas_skills_trust_all_apply(r)
}

@(private = "file")
atlas_skills_trust_all_apply :: proc(r: core.Result) {
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Could not sync skill files", err = true)
		return
	}
	if r.pending {
		toast_show("Could not sync skill files — background core reply did not finish", err = true)
		return
	}
	wire: core.Atlas_Wire_Skills_Trust_All
	parsed := atlas_decode_temp(r.data, &wire)
	failed_n := len(wire.failed)
	if failed_n > 0 {
		if wire.trusted_count > 0 {
			toast_show(fmt.tprintf("Synced %d skill(s), %d failed", wire.trusted_count, failed_n), err = true)
		} else {
			toast_show(fmt.tprintf("Failed to sync %d skill(s)", failed_n), err = true)
		}
	} else if parsed && wire.trusted_count == 0 {
		toast_show("All skill files are already synced")
	} else if parsed {
		toast_show(fmt.tprintf("Synced updated files for %d skill(s)", wire.trusted_count))
	} else {
		toast_show("Synced updated skill files")
	}
	atlas_res_invalidate({.Skills}, refresh = true)
}

atlas_skills_trust_all_poll :: proc() -> bool {
	status, r := client_async_poll(&atlas_page.skills_trust_all_async, ATLAS_ACTION_TIMEOUT)
	if status == .Idle || status == .Pending do return false
	#partial switch status {
	case .Done:
		atlas_skills_trust_all_apply(r)
	case .Lost:
		toast_show(LOST_NOTE, err = true)
	case .Timed_Out:
		toast_show("Still running in the background — refreshing")
		atlas_refresh_all()
	}
	return true
}

// ---- Skill scope & floating project picker ----

@(private = "file")
atlas_skill_has_harness :: proc(scope_harnesses: []string, h: string) -> bool {
	for tok in scope_harnesses {
		if strings.trim_space(tok) == h do return true
	}
	return false
}

@(private = "file")
atlas_skill_scope_start :: proc(cmd: core.Skill_Set_Scope, name, label, err_fallback: string) {
	if atlas_page.skill_scope_async.active do return
	name_t := strings.clone(name, context.temp_allocator)
	lbl_t := strings.clone(label, context.temp_allocator)
	err_t := strings.clone(err_fallback, context.temp_allocator)
	atlas_load_str_set(&atlas_page.skill_scope_req.name, name_t)
	atlas_load_str_set(&atlas_page.skill_scope_req.label, lbl_t)
	atlas_load_str_set(&atlas_page.skill_scope_req.err_fallback, err_t)
	r, ready, err := client_async_start(&atlas_page.skill_scope_async, cmd)
	if err != "" {
		atlas_skill_scope_op_clear(abandon = false)
		toast_show(err, err = true)
		return
	}
	if ready {
		atlas_skill_scope_op_clear(abandon = false)
		atlas_skill_scope_apply(r, name_t, lbl_t, err_t)
	}
}

atlas_skill_scope_apply :: proc(r: core.Result, name, label, err_fallback: string) {
	if !r.ok {
		toast_show(r.error != "" ? r.error : err_fallback, err = true)
	} else if r.pending {
		toast_show(fmt.tprintf("%s — background core reply did not finish", err_fallback), err = true)
	} else {
		toast_show(fmt.tprintf("%s → %s", name, label))
		atlas_load_mark_mutated(&atlas_page.res[.Skills].load)
	}
	atlas_skills_refresh()
}

// Note: does NOT clobber an open Adopt picker!
atlas_skill_scope_poll :: proc() -> bool {
	status, r := client_async_poll(&atlas_page.skill_scope_async, ATLAS_ACTION_TIMEOUT)
	if status == .Idle || status == .Pending do return false
	name := strings.clone(atlas_page.skill_scope_req.name, context.temp_allocator)
	lbl := strings.clone(atlas_page.skill_scope_req.label, context.temp_allocator)
	err_fb := strings.clone(atlas_page.skill_scope_req.err_fallback, context.temp_allocator)
	atlas_skill_scope_op_clear(abandon = false)
	#partial switch status {
	case .Done:
		atlas_skill_scope_apply(r, name, lbl, err_fb)
	case .Lost:
		toast_show(LOST_NOTE, err = true)
	case .Timed_Out:
		toast_show("Timed out waiting for Deckhand's background core", err = true)
	}
	return true
}

atlas_skill_toggle_harness :: proc(sk: core.Atlas_Wire_Deckhand_Skill, code: int) {
	if atlas_page.skill_scope_async.active do return
	next_h := ""
	if code == 0 {
		next_h = ""
	} else if code >= 1 && code <= ATLAS_HARNESS_COUNT {
		target := ATLAS_HARNESS_KEYS[code - 1]
		if len(sk.scope_harnesses) == 0 {
			next_h = target
		} else {
			sel: [ATLAS_HARNESS_COUNT]bool
			for nm, i in ATLAS_HARNESS_KEYS {
				sel[i] = atlas_skill_has_harness(sk.scope_harnesses, nm)
			}
			sel[code - 1] = !sel[code - 1]
			cnt := 0
			for b in sel do if b do cnt += 1
			if cnt == 0 || cnt == ATLAS_HARNESS_COUNT {
				next_h = ""
			} else {
				sb := strings.builder_make(context.temp_allocator)
				for nm, i in ATLAS_HARNESS_KEYS {
					if !sel[i] do continue
					if strings.builder_len(sb) > 0 do strings.write_byte(&sb, ',')
					strings.write_string(&sb, nm)
				}
				next_h = strings.to_string(sb)
			}
		}
	}
	lbl := next_h == "" ? "All harnesses" : next_h
	atlas_skill_scope_start(core.Skill_Set_Scope{
		name             = sk.name,
		harnesses        = next_h,
		expected_version = sk.version,
	}, sk.name, lbl, "Could not update skill harnesses")
}

atlas_skill_canonical_project :: proc(raw: string, allocator := context.temp_allocator) -> string {
	t := strings.trim_space(raw)
	if t == "" do return ""
	canon := core.scope_canonical_project(t, allocator)
	if canon != "" do return canon
	cleaned, _ := filepath.clean(t, context.temp_allocator)
	trimmed := strings.trim_right(cleaned, "/")
	if trimmed == "" || trimmed == "." do return ""
	return allocator == context.temp_allocator ? trimmed : strings.clone(trimmed, allocator)
}

atlas_skill_scope_pill_label :: proc(sk: core.Atlas_Wire_Deckhand_Skill, allocator := context.temp_allocator) -> string {
	if sk.scope_invalid {
		return strings.clone("Scope: Invalid — Fix ▾", allocator)
	}
	bases := make([dynamic]string, 0, len(sk.scope_projects), context.temp_allocator)
	for tok in sk.scope_projects {
		t := strings.trim_space(tok)
		if t == "" do continue
		b := filepath.base(t)
		if b == "" || b == "/" || b == "." do b = t
		append(&bases, b)
	}
	switch len(bases) {
	case 0: return strings.clone("Scope: Global ▾", allocator)
	case 1: return fmt.aprintf("Scope: %s ▾", bases[0], allocator = allocator)
	case 2: return fmt.aprintf("Scope: %s, %s ▾", bases[0], bases[1], allocator = allocator)
	case:   return fmt.aprintf("Scope: %d projects ▾", len(bases), allocator = allocator)
	}
}

atlas_skill_picker_has_selected :: proc(selected: []string, canon: string) -> bool {
	if canon == "" do return false
	for s in selected do if s == canon do return true
	return false
}

atlas_skill_picker_selected_csv :: proc(selected: []string, allocator := context.temp_allocator) -> string {
	return atlas_join_csv(selected, ",", allocator)
}

atlas_skill_picker_collect_all :: proc(selected: []string, focused_proj: string, allocator := context.temp_allocator) -> [dynamic]Atlas_Skill_Project_Option {
	out := make([dynamic]Atlas_Skill_Project_Option, 0, max(16, len(selected) + 16), allocator)
	idx_by_canon := make(map[string]int, max(16, len(state.projects) + len(selected)), context.temp_allocator)
	focused := atlas_skill_canonical_project(focused_proj, context.temp_allocator)

	open_set := make(map[string]bool, max(4, len(state.open_sessions)), context.temp_allocator)
	for s in state.open_sessions {
		if s.home || s.machine != 0 do continue
		if s.cwd != "" {
			if c := atlas_skill_canonical_project(s.cwd, context.temp_allocator); c != "" do open_set[c] = true
		}
		if s.project_id != 0 {
			if sp := core.find_project(s.project_id); sp != nil && sp.machine == 0 && sp.cwd != "" {
				if c := atlas_skill_canonical_project(sp.cwd, context.temp_allocator); c != "" do open_set[c] = true
			}
		}
	}

	pinned_set := make(map[string]bool, max(4, len(state.sidebar.pinned_projects)), context.temp_allocator)
	for pp in state.sidebar.pinned_projects {
		if c := atlas_skill_canonical_project(pp, context.temp_allocator); c != "" do pinned_set[c] = true
	}

	for raw in selected {
		c := atlas_skill_canonical_project(raw, context.temp_allocator)
		if c == "" || (c in idx_by_canon) do continue
		nm := filepath.base(c)
		if nm == "" || nm == "/" || nm == "." do nm = c
		idx_by_canon[c] = len(out)
		append(&out, Atlas_Skill_Project_Option{
			canonical  = strings.clone(c, allocator),
			name       = strings.clone(nm, allocator),
			short_path = strings.clone(core.path_tilde(c), allocator),
			selected   = true,
			focused    = focused != "" && c == focused,
			open       = open_set[c],
			pinned     = pinned_set[c],
		})
	}

	for p in state.projects {
		if p.machine != 0 || p.group != .Projects || p.temp || p.cwd == "" do continue
		c := atlas_skill_canonical_project(p.cwd, context.temp_allocator)
		if c == "" do continue
		nm := core.project_name(p)
		if nm == "" {
			nm = filepath.base(c)
			if nm == "" || nm == "/" || nm == "." do nm = c
		}
		is_focused := focused != "" && c == focused
		is_open := open_set[c]
		is_pinned := pinned_set[c] || core.project_pinned(p) >= 0
		newest_ns := p.newest._nsec
		if idx, exists := idx_by_canon[c]; exists {
			opt := &out[idx]
			if nm != "" && opt.name != nm {
				delete(opt.name, allocator)
				opt.name = strings.clone(nm, allocator)
			}
			opt.focused = opt.focused || is_focused
			opt.open = opt.open || is_open
			opt.pinned = opt.pinned || is_pinned
			if newest_ns > opt.newest_ns do opt.newest_ns = newest_ns
		} else {
			idx_by_canon[c] = len(out)
			append(&out, Atlas_Skill_Project_Option{
				canonical  = strings.clone(c, allocator),
				name       = strings.clone(nm, allocator),
				short_path = strings.clone(core.path_tilde(c), allocator),
				selected   = false,
				focused    = is_focused,
				open       = is_open,
				pinned     = is_pinned,
				newest_ns  = newest_ns,
			})
		}
	}

	if focused != "" && !(focused in idx_by_canon) {
		nm := filepath.base(focused)
		if nm == "" || nm == "/" || nm == "." do nm = focused
		append(&out, Atlas_Skill_Project_Option{
			canonical  = strings.clone(focused, allocator),
			name       = strings.clone(nm, allocator),
			short_path = strings.clone(core.path_tilde(focused), allocator),
			selected   = false,
			focused    = true,
			open       = open_set[focused],
			pinned     = pinned_set[focused],
		})
	}
	return out
}

atlas_skill_picker_filter_and_cap :: proc(
	all_opts: []Atlas_Skill_Project_Option,
	selected: []string,
	filter_q: string,
	max_rows := 0,
	allocator := context.temp_allocator,
) -> (visible: []Atlas_Skill_Project_Option, total_matches: int) {
	q := strings.trim_space(filter_q)
	matches := make([dynamic]Atlas_Skill_Project_Option, 0, min(len(all_opts), 64), allocator)
	for opt in all_opts {
		if q != "" && !atlas_search_matches(q, opt.name, opt.short_path, opt.canonical) do continue
		item := opt
		item.selected = atlas_skill_picker_has_selected(selected, item.canonical)
		append(&matches, item)
	}
	total_matches = len(matches)
	if total_matches == 0 do return nil, 0

	slice.sort_by(matches[:], proc(a, b: Atlas_Skill_Project_Option) -> bool {
		if a.selected != b.selected do return a.selected
		tier :: proc(o: Atlas_Skill_Project_Option) -> int {
			if o.focused do return 0
			if o.open do return 1
			if o.pinned do return 2
			return 3
		}
		ta, tb := tier(a), tier(b)
		if ta != tb do return ta < tb
		if a.newest_ns != b.newest_ns do return a.newest_ns > b.newest_ns
		la := strings.to_lower(a.name, context.temp_allocator)
		lb := strings.to_lower(b.name, context.temp_allocator)
		if la != lb do return la < lb
		return a.canonical < b.canonical
	})

	cap_n := max_rows > 0 ? min(len(matches), max_rows) : len(matches)
	return matches[:cap_n], total_matches
}

@(private = "file")
atlas_skill_picker_canonicalize_slice :: proc(items: []string, allocator := context.temp_allocator) -> []string {
	out := make([dynamic]string, 0, len(items), allocator)
	for tok in items {
		c := atlas_skill_canonical_project(tok, context.temp_allocator)
		if c == "" || atlas_skill_picker_has_selected(out[:], c) do continue
		append(&out, strings.clone(c, allocator))
	}
	return out[:]
}

@(private = "file")
atlas_skill_picker_parse_csv :: proc(csv: string, allocator := context.temp_allocator) -> []string {
	out := make([dynamic]string, 0, 4, allocator)
	s := strings.trim_space(csv)
	for tok in strings.split_iterator(&s, ",") {
		c := atlas_skill_canonical_project(tok, context.temp_allocator)
		if c == "" || atlas_skill_picker_has_selected(out[:], c) do continue
		append(&out, strings.clone(c, allocator))
	}
	return out[:]
}

@(private = "file")
atlas_skill_picker_sync_presets :: proc() {
	cnt := picker_checked_count()
	is_global := cnt == 0
	focused := atlas_skill_canonical_project(atlas_focused_project_root(context.temp_allocator), context.temp_allocator)
	is_only_f := false
	if cnt == 1 && focused != "" {
		for opt in picker.options {
			if opt.checked && opt.id == focused {
				is_only_f = true
				break
			}
		}
	}
	for &pr in picker.presets {
		if pr.id == "global" do pr.active = is_global
		else if pr.id == "only_focused" do pr.active = is_only_f
	}
}

@(private = "file")
atlas_skill_picker_open_floating :: proc(initial_selected: []string, for_adopt: bool, anchor: [4]f32) {
	th := theme()
	focused_proj := atlas_skill_canonical_project(atlas_focused_project_root(context.temp_allocator), context.temp_allocator)
	all_opts := atlas_skill_picker_collect_all(initial_selected, focused_proj, context.temp_allocator)
	sorted, _ := atlas_skill_picker_filter_and_cap(all_opts[:], initial_selected, "", 0, context.temp_allocator)
	opts := make([dynamic]Picker_Option, 0, len(sorted), context.temp_allocator)
	for opt in sorted {
		badge := ""
		bcol := core.Rgba{}
		if opt.focused {
			badge = "focused"
			bcol = th.accent
		} else if opt.open {
			badge = "open"
			bcol = th.done
		} else if opt.pinned {
			badge = "pinned"
			bcol = th.text_muted
		}
		append(&opts, Picker_Option{
			id           = opt.canonical,
			label        = opt.name,
			detail       = opt.short_path,
			badge        = badge,
			badge_col    = bcol,
			search_extra = opt.canonical,
			checked      = opt.selected,
		})
	}
	presets := make([dynamic]Picker_Preset, 0, 3, context.temp_allocator)
	append(&presets, Picker_Preset{id = "global", label = "Global (all)", active = len(initial_selected) == 0})
	if focused_proj != "" {
		is_only_f := len(initial_selected) == 1 && initial_selected[0] == focused_proj
		append(&presets, Picker_Preset{id = "only_focused", label = fmt.tprintf("Only %s", filepath.base(focused_proj)), active = is_only_f})
	}
	append(&presets, Picker_Preset{id = "all", label = "All"})

	on_toggle :: proc(_: string, _: bool, _: rawptr) {atlas_skill_picker_sync_presets()}
	on_preset :: proc(pid: string, _: rawptr) {
		switch pid {
		case "global", "clear":
			for &opt in picker.options do opt.checked = false
		case "only_focused":
			focused := atlas_skill_canonical_project(atlas_focused_project_root(context.temp_allocator), context.temp_allocator)
			if focused != "" {
				for &opt in picker.options do opt.checked = (opt.id == focused)
			}
		case "all":
		}
		atlas_skill_picker_sync_presets()
	}
	on_apply :: proc(selected_ids: []string, _: rawptr) {
		switch atlas_page.skill_picker.mode {
		case .Adopt_Single:
			if sa, ok := &atlas_page.drawer.(Atlas_Drawer_Skill_Adopt); ok && !(atlas_page.skill_adopt_async.active && atlas_page.skill_adopt_op == .Single_Confirm) {
				csv := atlas_skill_picker_selected_csv(selected_ids, context.temp_allocator)
				heap := runtime.heap_allocator()
				delete(sa.projects, heap)
				sa.projects = csv != "" ? strings.clone(csv, heap) : ""
				app.redraw = true
			}
		case .Deckhand_Skill:
			atlas_skill_picker_apply_deckhand(selected_ids)
		case .None:
		}
	}
	on_close :: proc(_: rawptr) {atlas_skill_picker_clear()}

	picker_open_with({
		mode            = .Multi,
		kind            = .Skill_Scope,
		cb              = {on_toggle = on_toggle, on_preset = on_preset, on_apply = on_apply, on_close = on_close},
		anchor          = anchor,
		searchable      = true,
		empty_means_all = true,
		empty_all_label = "All projects (Global)",
		placeholder     = "Filter projects by name or path…",
		empty_text      = len(all_opts) == 0 ? "No local projects found yet." : "No matching projects.",
		apply_label     = for_adopt ? "Done" : "Apply",
		min_w           = 320,
		max_w           = 460,
		presets         = presets[:],
	}, opts[:])
}

atlas_skill_picker_open_for_skill :: proc(sk: core.Atlas_Wire_Deckhand_Skill, anchor: [4]f32 = {}) {
	heap := runtime.heap_allocator()
	if atlas_page.skill_scope_async.active do return
	if atlas_page.skill_picker.mode == .Deckhand_Skill && atlas_page.skill_picker.skill_name == sk.name {
		atlas_skill_picker_clear()
		app.redraw = true
		return
	}
	sname := strings.clone(sk.name, context.temp_allocator)
	initial := atlas_skill_picker_canonicalize_slice(sk.scope_projects, context.temp_allocator)
	shar := atlas_join_csv(sk.scope_harnesses)
	sver := sk.version
	sinv := sk.scope_invalid
	atlas_skill_picker_clear()
	p := &atlas_page.skill_picker
	p.mode = .Deckhand_Skill
	p.skill_name = strings.clone(sname, heap)
	p.expected_version = sver
	p.scope_invalid = sinv
	p.scope_harnesses = shar != "" ? strings.clone(shar, heap) : ""
	atlas_skill_picker_open_floating(initial, false, anchor)
	app.redraw = true
}

atlas_skill_picker_open_for_adopt :: proc(anchor: [4]f32 = {}) {
	sa, active := atlas_page.drawer.(Atlas_Drawer_Skill_Adopt)
	if !active do return
	if atlas_page.skill_adopt_async.active && atlas_page.skill_adopt_op == .Single_Confirm do return
	if atlas_page.skill_picker.mode == .Adopt_Single {
		atlas_skill_picker_clear()
		app.redraw = true
		return
	}
	cur_proj := strings.clone(sa.projects, context.temp_allocator)
	atlas_skill_picker_clear()
	atlas_page.skill_picker.mode = .Adopt_Single
	initial := atlas_skill_picker_parse_csv(cur_proj, context.temp_allocator)
	atlas_skill_picker_open_floating(initial, true, anchor)
	app.redraw = true
}

atlas_skill_picker_apply_deckhand :: proc(selected_ids: []string) {
	p := &atlas_page.skill_picker
	if p.mode != .Deckhand_Skill || atlas_page.skill_scope_async.active do return
	if p.skill_name == "" {
		atlas_skill_picker_clear()
		app.redraw = true
		return
	}
	csv := atlas_skill_picker_selected_csv(selected_ids, context.temp_allocator)
	sname := strings.clone(p.skill_name, context.temp_allocator)
	shar := strings.clone(p.scope_harnesses, context.temp_allocator)
	expected_ver := p.expected_version
	scope_invalid := p.scope_invalid
	lbl := "Global (all projects)"
	if len(selected_ids) == 1 {
		lbl = fmt.tprintf("Only: %s", filepath.base(selected_ids[0]))
	} else if len(selected_ids) == 2 {
		lbl = fmt.tprintf("Only: %s, %s", filepath.base(selected_ids[0]), filepath.base(selected_ids[1]))
	} else if len(selected_ids) >= 3 {
		lbl = fmt.tprintf("Only: %d projects", len(selected_ids))
	}
	cmd := core.Skill_Set_Scope{
		name             = sname,
		projects         = csv,
		expected_version = expected_ver,
	}
	if scope_invalid do cmd.harnesses = shar
	atlas_skill_picker_clear()
	app.redraw = true
	atlas_skill_scope_start(cmd, sname, lbl, "Could not update skill scope")
}

atlas_archived_skills_count :: proc(q: string) -> int {
	n := 0
	for sk in atlas_page.skills {
		if sk.status != "archived" do continue
		if !atlas_skill_matches_scope(sk) do continue
		if !atlas_search_matches(q, sk.name, sk.description, sk.status, sk.created_by, atlas_join_csv(sk.scope_projects), atlas_join_csv(sk.scope_harnesses), atlas_join_csv(sk.scope_models)) do continue
		n += 1
	}
	return n
}

// ---- Skill remove confirm drawer ----

@(private = "file")
atlas_skill_remove_start_deckhand :: proc(sk: core.Atlas_Wire_Deckhand_Skill) {
	if sk.locked || atlas_skill_mutating(sk.name) do return
	if rc, ok := atlas_page.drawer.(Atlas_Drawer_Skill_Remove); ok && rc.kind == "deckhand" && rc.name == sk.name {
		atlas_drawer_clear()
		app.redraw = true
		return
	}
	heap := runtime.heap_allocator()
	sname := strings.clone(sk.name, context.temp_allocator)
	spath := strings.clone(sk.path, context.temp_allocator)
	ver := sk.version
	atlas_drawer_set(Atlas_Drawer_Skill_Remove{
		kind             = strings.clone("deckhand", heap),
		name             = strings.clone(sname, heap),
		source_path      = strings.clone(spath, heap),
		expected_version = ver,
	})
	app.redraw = true
}

@(private = "file")
atlas_skill_remove_start_native :: proc(ns: core.Atlas_Wire_Native_Skill) {
	if !ns.can_remove || atlas_row_mutating(.Skill_Remove, ns.source_path) do return
	if rc, ok := atlas_page.drawer.(Atlas_Drawer_Skill_Remove); ok && rc.kind == "native" && rc.source_path == ns.source_path {
		atlas_drawer_clear()
		app.redraw = true
		return
	}
	heap := runtime.heap_allocator()
	sname := strings.clone(ns.name, context.temp_allocator)
	spath := strings.clone(ns.source_path, context.temp_allocator)
	is_sym := ns.is_symlink
	has_links := len(ns.linked_paths) > 0
	atlas_drawer_set(Atlas_Drawer_Skill_Remove{
		kind             = strings.clone("native", heap),
		name             = strings.clone(sname, heap),
		source_path      = strings.clone(spath, heap),
		is_symlink       = is_sym,
		has_linked_paths = has_links,
		cleanup_symlinks = has_links,
	})
	app.redraw = true
}

@(private = "file")
atlas_skill_remove_confirm :: proc() {
	rc, active := atlas_page.drawer.(Atlas_Drawer_Skill_Remove)
	if !active do return
	if rc.kind == "deckhand" {
		if rc.name == "" || atlas_skill_mutating(rc.name) do return
		sname := strings.clone(rc.name, context.temp_allocator)
		_ = atlas_op_start(.Skill_Remove, core.Skill_Remove{
			kind             = "deckhand",
			name             = sname,
			expected_version = rc.expected_version,
		}, key = sname, arg1 = "deckhand", arg2 = sname)
	} else if rc.kind == "native" {
		if rc.source_path == "" || atlas_row_mutating(.Skill_Remove, rc.source_path) do return
		spath := strings.clone(rc.source_path, context.temp_allocator)
		sname := strings.clone(rc.name, context.temp_allocator)
		clean_syms := !rc.is_symlink && rc.has_linked_paths && rc.cleanup_symlinks
		_ = atlas_op_start(.Skill_Remove, core.Skill_Remove{
			kind             = "native",
			source_path      = spath,
			cleanup_symlinks = clean_syms,
		}, key = spath, arg1 = "native", arg2 = sname, bval = rc.is_symlink)
	}
}

// ---- Rule & Skill cards ----

@(private = "file")
atlas_rule_join_lines :: proc(lines: []string, prefix: string, b: ^strings.Builder) {
	for s in lines {
		if strings.builder_len(b^) > 0 do strings.write_string(b, "  ")
		strings.write_string(b, prefix)
		strings.write_string(b, strings.trim_space(s))
	}
}

atlas_rule_proposal_card :: proc(p: core.Atlas_Wire_Rule_Proposal, i: int, w: f32, ns: string) {
	th := theme()
	inner_w := max(px(60), w - px(2 * SP_2))
	mutating := atlas_rule_mutating(p.id)
	cap_n := p.target_kind == "project" ? 200 : 150
	if clay.UI(clay.ID(fmt.tprintf("atlas_%s_rp", ns), u32(i)))(atlas_card_cfg(SP_2, SP_1, border_col = p.safety_loosening ? th.error : with_alpha(th.waiting, 0.75))) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			ui_badge(p.target_kind == "project" ? "Project rule" : "Global rule", th.accent)
			clay.TextDynamic(clip(p.rel_key != "" ? p.rel_key : p.target_file, max(px(60), w - px(220)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
			if p.safety_loosening do ui_badge("safety loosening", th.error)
			spacer()
			clay.TextDynamic(fmt.tprintf("%+d lines (cap %d)", p.line_delta, cap_n), txt_single(th.text_muted, FONT_UI_SMALL))
		}
		clay.TextDynamic(clip(fmt.tprintf("Applies to: %s", p.target_kind == "project" ? (p.rel_key != "" ? p.rel_key : "This project") : "All projects"), inner_w, FONT_UI_SMALL), txt(th.text_secondary, FONT_UI_SMALL))
		sb := strings.builder_make(context.temp_allocator)
		atlas_rule_join_lines(p.add_lines, "+ ", &sb)
		atlas_rule_join_lines(p.remove_lines, "- ", &sb)
		if sum_s := strings.to_string(sb); sum_s != "" {
			atlas_wrap_text(fmt.tprintf("What changes: %s", sum_s), inner_w, th.text, 3)
		}
		rationale := p.why != "" ? p.why : p.evidence
		if rationale != "" {
			atlas_wrap_text(fmt.tprintf("Why: %s", rationale), inner_w, th.text_muted, 4)
		}
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			if mutating {
				atlas_updating_label()
			} else {
				atlas_pill_btn(clay.ID(fmt.tprintf("atlas_%s_rp_ok", ns), u32(i)), "Turn on", {what = .Rule_Approve, idx = i}, active = true)
				atlas_pill_btn(clay.ID(fmt.tprintf("atlas_%s_rp_no", ns), u32(i)), "Reject", {what = .Rule_Reject, idx = i})
			}
		}
	}
}

@(private = "file")
atlas_skill_card :: proc(sk: core.Atlas_Wire_Deckhand_Skill, i: int, w: f32, ns: string) {
	th := theme()
	inner_w := max(px(60), w - px(2 * SP_2))
	mutating := atlas_skill_mutating(sk.name)
	is_draft := sk.status == "draft"
	is_archived := sk.status == "archived"
	is_stale := sk.status == "stale"
	scol := is_draft || is_stale ? th.waiting : (sk.status == "active" ? th.done : th.text_muted)
	origin_lbl := sk.created_by == "user" ? "User" : "Atlas"
	origin_col := sk.created_by == "user" ? th.accent : th.text_muted
	scope_txt := atlas_scope_label(atlas_join_csv(sk.scope_projects), atlas_join_csv(sk.scope_harnesses), atlas_join_csv(sk.scope_models))
	is_dirty := !is_archived && sk.assets.dirty
	picker_open_here := ns == "sr" && !is_archived && atlas_page.skill_picker.mode == .Deckhand_Skill && atlas_page.skill_picker.skill_name == sk.name
	rc, rc_ok := atlas_page.drawer.(Atlas_Drawer_Skill_Remove)
	rm_confirm_here := rc_ok && rc.kind == "deckhand" && rc.name == sk.name
	bcol := (is_draft || len(sk.shadowed_by) > 0 || is_dirty || sk.scope_invalid) ? with_alpha(th.waiting, 0.7) : th.border

	if clay.UI(clay.ID(fmt.tprintf("atlas_%s_sk", ns), u32(i)))(atlas_card_cfg(SP_2, SP_1, border_col = bcol)) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			clay.TextDynamic(clip(sk.name, max(px(60), w - px(260)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
			ui_badge(origin_lbl, origin_col)
			ui_badge(sk.status != "" ? sk.status : "draft", scol)
			if sk.assets.has_assets {
				fc_lbl := sk.assets.file_count == 1 ? "1 file" : fmt.tprintf("%d files", sk.assets.file_count)
				ui_badge(fc_lbl, is_dirty ? th.waiting : th.text_muted)
			}
			spacer()
			clay.TextDynamic(fmt.tprintf("Used %d× · v%d", sk.usage_count, sk.version), txt_single(th.text_muted, FONT_UI_SMALL))
		}
		if sk.description != "" {
			atlas_wrap_text(sk.description, inner_w, th.text_secondary, 2)
		}

		if ns == "sr" && !is_archived {
			all_h := len(sk.scope_harnesses) == 0
			sc_lbl := clip(atlas_skill_scope_pill_label(sk, context.temp_allocator), max(px(80), inner_w * 0.45), FONT_UI_SMALL)
			h_lbls := [6]string{"All", "pi", "Claude", "Codex", "Antigravity", "Copilot"}
			h_keys := [6]string{"", "pi", "claude", "codex", "agy", "copilot"}
			hws := [8]f32{
				text_w("Harnesses:", FONT_UI_SMALL),
				atlas_pill_w(h_lbls[0]), atlas_pill_w(h_lbls[1]), atlas_pill_w(h_lbls[2]),
				atlas_pill_w(h_lbls[3]), atlas_pill_w(h_lbls[4]), atlas_pill_w(h_lbls[5]),
				atlas_pill_w(sc_lbl),
			}
			hrows := ui_flow_rows(hws[:], inner_w, px(SP_1))
			for r in hrows {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					for idx in r[0] ..< r[1] {
						if idx == 0 {
							clay.Text("Harnesses:", txt_single(th.text_muted, FONT_UI_SMALL))
						} else if idx == 7 {
							if len(hrows) == 1 do spacer()
							atlas_pill_btn(clay.ID("atlas_sr_sk_scope", u32(i)), sc_lbl, {what = .Skill_Scope_Toggle, idx = i}, active = picker_open_here, warn = sk.scope_invalid && !picker_open_here)
						} else {
							hi := idx - 1
							act := hi == 0 ? all_h : (!all_h && atlas_skill_has_harness(sk.scope_harnesses, h_keys[hi]))
							atlas_pill_btn(clay.ID("atlas_sr_sk_har", u32(i * ATLAS_SKILL_HARNESS_STRIDE + hi)), h_lbls[hi], {what = .Skill_Harness_Toggle, idx = i, uval = u64(hi)}, active = act)
						}
					}
				}
			}
		} else {
			clay.TextDynamic(clip(fmt.tprintf("Applies to: %s", scope_txt), inner_w, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
		}

		for sh in sk.shadowed_by {
			msg := sh.pi_native_wins ? fmt.tprintf("Shadowed in pi by %s — archive native copy or rename", sh.source_path) : fmt.tprintf("Also exists natively in %s (%s): %s", sh.harness, sh.account, sh.source_path)
			if clay.UI()({
				layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}},
				backgroundColor = cc(with_alpha(th.waiting, 0.14)),
				cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
			}) {
				atlas_wrap_text(msg, max(px(60), inner_w - px(2 * SP_2)), th.waiting, 2)
			}
		}

		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			if is_draft do atlas_pill_btn(clay.ID(fmt.tprintf("atlas_%s_sk_grad", ns), u32(i)), mutating ? "Updating…" : "Turn on", {what = .Skill_Graduate, idx = i}, active = !mutating)
			if is_archived do atlas_pill_btn(clay.ID(fmt.tprintf("atlas_%s_sk_unarch", ns), u32(i)), mutating ? "Updating…" : "Unarchive", {what = .Skill_Unarchive, idx = i}, active = !mutating)
			if ns == "sr" && sk.assets.has_assets && is_dirty {
				atlas_pill_btn(clay.ID("atlas_sr_sk_trust", u32(i)), mutating ? "Updating…" : "Sync updated files", {what = .Skill_Trust_Assets, idx = i}, active = !mutating, warn = !mutating)
			}
			if sk.path != "" do atlas_pill_btn(clay.ID(fmt.tprintf("atlas_%s_sk_open", ns), u32(i)), "Edit SKILL.md", {what = .Skill_Open, idx = i})
			if !is_archived && !sk.locked do atlas_pill_btn(clay.ID(fmt.tprintf("atlas_%s_sk_arch", ns), u32(i)), mutating ? "Updating…" : "Archive", {what = .Skill_Archive, idx = i})
			if !sk.locked do atlas_pill_btn(clay.ID(fmt.tprintf("atlas_%s_sk_rm", ns), u32(i)), "Remove…", {what = .Skill_Remove_Start, idx = i}, active = rm_confirm_here)
		}

		if rm_confirm_here {
			if clay.UI(clay.ID("atlas_sk_rm_confirm"))(atlas_card_cfg(SP_2, SP_1, bg = with_alpha(th.waiting, 0.12), border_col = with_alpha(th.waiting, 0.7))) {
				atlas_wrap_text(fmt.tprintf("Move skills/%s/ to a reversible backup (restorable in History & Safety) and remove its harness exports?", sk.name), max(px(60), inner_w - px(2 * SP_2)), th.text, 3)
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					spacer()
					atlas_pill_btn(clay.ID("atlas_sk_rm_no"), "Cancel", {what = .Skill_Remove_Cancel})
					atlas_pill_btn(clay.ID("atlas_sk_rm_ok"), mutating ? "Removing…" : "Confirm Remove", {what = .Skill_Remove_Confirm}, active = !mutating, warn = !mutating)
				}
			}
		}
	}
}

@(private = "file")
atlas_native_skill_card :: proc(ns: core.Atlas_Wire_Native_Skill, i: int, w: f32) {
	th := theme()
	inner_w := max(px(60), w - px(2 * SP_2))
	mutating := atlas_row_mutating(.Skill_Remove, ns.source_path)
	rc, rc_ok := atlas_page.drawer.(Atlas_Drawer_Skill_Remove)
	rm_confirm_here := rc_ok && rc.kind == "native" && rc.source_path == ns.source_path
	linked_csv := atlas_join_csv(ns.linked_paths)
	if clay.UI(clay.ID("atlas_nsk", u32(i)))(atlas_card_cfg(SP_2, SP_1)) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			clay.TextDynamic(clip(ns.name, max(px(60), w - px(300)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
			ui_badge(fmt.tprintf("Native · %s (%s)", ns.harness, ns.account), th.text_secondary)
			if ns.file_count > 0 do ui_badge(ns.file_count == 1 ? "+1 file" : fmt.tprintf("+%d files", ns.file_count), th.text_muted)
			if ns.has_symlink_ancestor || ns.is_symlink do ui_badge("Symlink", th.waiting)
			if ns.already_in_deckhand do ui_badge("Already in Deckhand", th.accent)
			spacer()
		}
		if ns.description != "" do atlas_wrap_text(ns.description, inner_w, th.text_secondary, 2)
		clay.TextDynamic(clip(ns.source_path, inner_w, FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
		if linked_csv != "" {
			clay.TextDynamic(clip(fmt.tprintf("also symlinked at %s", linked_csv), inner_w, FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
		}
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			atlas_pill_btn(clay.ID("atlas_nsk_open", u32(i)), "Open SKILL.md", {what = .Native_Skill_Open, idx = i})
			prev_this := atlas_page.skill_adopt_async.active && atlas_page.skill_adopt_op == .Single_Preview && atlas_page.skill_adopt_req_source == ns.source_path
			atlas_pill_btn(clay.ID("atlas_nsk_adopt", u32(i)), prev_this ? "Previewing…" : "Adopt…", {what = .Native_Skill_Adopt_Start, idx = i}, active = !ns.already_in_deckhand && !prev_this)
			if ns.can_remove {
				atlas_pill_btn(clay.ID("atlas_nsk_rm", u32(i)), ns.is_symlink ? "Remove link…" : "Remove…", {what = .Native_Skill_Remove_Start, idx = i}, active = rm_confirm_here)
			}
		}

		if rm_confirm_here {
			if clay.UI(clay.ID("atlas_sk_rm_confirm"))(atlas_card_cfg(SP_2, SP_1, bg = with_alpha(th.waiting, 0.12), border_col = with_alpha(th.waiting, 0.7))) {
				body_msg := ns.is_symlink ? fmt.tprintf("Unlink only the symlink %s? The target folder will not be touched, and you can recreate the symlink in History & Safety.", ns.source_path) : fmt.tprintf("Move %s to a reversible backup (restorable in History & Safety)?", ns.source_path)
				atlas_wrap_text(body_msg, max(px(60), inner_w - px(2 * SP_2)), th.text, 3)
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					if !ns.is_symlink && linked_csv != "" {
						sym_lbl := rc.cleanup_symlinks ? "☑ Also unlink alias symlinks" : "☐ Also unlink alias symlinks"
						atlas_pill_btn(clay.ID("atlas_sk_rm_sym"), sym_lbl, {what = .Skill_Remove_Toggle_Symlinks}, active = rc.cleanup_symlinks)
					}
					spacer()
					atlas_pill_btn(clay.ID("atlas_sk_rm_no"), "Cancel", {what = .Skill_Remove_Cancel})
					atlas_pill_btn(clay.ID("atlas_sk_rm_ok"), mutating ? "Removing…" : "Confirm Remove", {what = .Skill_Remove_Confirm}, active = !mutating, warn = !mutating)
				}
			}
		}
	}
}

// ---- Skills & Rules tab layout ----

atlas_tab_skills_rules :: proc(w: f32) {
	th := theme()
	q := strings.trim_space(tf_text(&atlas_page.sr_field))
	sf := &atlas_page.tab_scope_filter
	inner_w := max(px(80), w - px(2 * SP_2))
	focused_proj := atlas_focused_project_root(context.temp_allocator)
	rules_slot := &atlas_page.res[.Rules]
	skills_slot := &atlas_page.res[.Skills]
	pol_slot := &atlas_page.res[.Policies]

	// Single Search bar + Refresh button
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		box_id := clay.ID("atlas_sr_box")
		ui_hit_reg(box_id, Hit_Atlas{what = .Sr_Search_Box})
		ui_text_input({
			box_id      = box_id,
			text_id     = clay.ID("atlas_sr_text"),
			field       = &atlas_page.sr_field,
			placeholder = "Search instructions, skills, rules, and policies…",
			focused     = atlas_input_is(.Sr_Search),
			height      = ROW_H,
			radius      = RADIUS_MD,
			weight      = FONT_UI_SMALL,
		})
		if q != "" do atlas_pill_btn(clay.ID("atlas_sr_clear"), "Clear", {what = .Sr_Search_Clear})
		atlas_pill_btn(clay.ID("atlas_sr_refresh"), "Refresh", {what = .Ledger_Refresh})
	}

	if sf.active {
		if clay.UI(clay.ID("atlas_sr_scope_chip"))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_2), childAlignment = {y = .Center}},
			backgroundColor = cc(with_alpha(th.accent, 0.10)),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			border = {color = cc(with_alpha(th.accent, 0.45)), width = clay.BorderOutside(pu(core.BORDER_W))},
		}) {
			clay.TextDynamic(clip(fmt.tprintf("Applied to: %s", sf.label), max(px(80), w - px(100)), FONT_UI_SMALL), txt(th.text, FONT_UI_SMALL))
			spacer()
			atlas_pill_btn(clay.ID("atlas_sr_scope_clear"), "Clear", {what = .Sr_Scope_Clear})
		}
	}

	// Section 1: Instructions + Subagent Profiles
	atlas_instructions_section(w, q)
	atlas_subagent_profiles_card(inner_w, q, focused_proj)

	// Tracked Atlas Rules & Hygiene
	{
		lint_lbl := atlas_op_in_flight(.Drift_Lint) ? "Linting…" : "Run Drift Lint"
		prune_lbl := atlas_op_in_flight(.Rule_Prune) ? "Checking…" : "Check Pruning"
		show_ld := rules_slot.loaded && atlas_load_show_header(rules_slot.load)
		tws := make([dynamic]f32, 0, 4, context.temp_allocator)
		append(&tws, text_w("Tracked Atlas Rules & Hygiene", WEIGHT_BOLD))
		if show_ld do append(&tws, text_w("Loading…", FONT_UI_SMALL))
		btn_idx := len(tws)
		append(&tws, atlas_pill_w(lint_lbl), atlas_pill_w(prune_lbl))
		trows := ui_flow_rows(tws[:], w, px(SP_2))
		for r in trows {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				for idx in r[0] ..< r[1] {
					if idx == btn_idx && len(trows) == 1 do spacer()
					if idx == 0 {
						clay.Text("Tracked Atlas Rules & Hygiene", txt_single(th.text, WEIGHT_BOLD))
					} else if show_ld && idx == 1 {
						clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
					} else if idx == btn_idx {
						atlas_pill_btn(clay.ID("atlas_rule_lint"), lint_lbl, {what = .Rule_Drift_Lint})
					} else {
						atlas_pill_btn(clay.ID("atlas_rule_prune"), prune_lbl, {what = .Rule_Prune})
					}
				}
			}
		}
	}
	atlas_res_err(.Rules, "tracked rules", inner_w)
	if atlas_page.drift_summary != "" {
		clay.TextDynamic(clip(atlas_page.drift_summary, w, FONT_UI_SMALL), txt(th.accent, FONT_UI_SMALL))
	}

	shown_rules := 0
	for tr, i in atlas_page.tracked_rules {
		if !atlas_tracked_rule_matches_scope(tr) do continue
		sb := strings.builder_make(context.temp_allocator)
		atlas_rule_join_lines(tr.lines, "", &sb)
		summary := strings.to_string(sb)
		if !atlas_search_matches(q, tr.rule_id, tr.target_kind, tr.rel_key, tr.target_file, summary, tr.status) do continue
		shown_rules += 1
		cap_n := tr.target_kind == "project" ? 200 : 150
		scol := tr.status == "active" ? th.done : th.text_muted
		if clay.UI(clay.ID("atlas_trule", u32(i)))(atlas_card_cfg(SP_2, SP_1)) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				ui_badge(tr.target_kind != "" ? tr.target_kind : "global", th.accent)
				clay.TextDynamic(clip(tr.rel_key != "" ? tr.rel_key : tr.target_file, max(px(60), w - px(220)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
				ui_badge(tr.status != "" ? tr.status : "active", scol)
				spacer()
				clay.TextDynamic(fmt.tprintf("%d / %d lines", len(tr.lines), cap_n), txt_single(th.text_muted, FONT_UI_SMALL))
			}
			clay.TextDynamic(clip(fmt.tprintf("Applies to: %s", tr.target_kind == "project" ? (tr.rel_key != "" ? tr.rel_key : "Project") : "All projects"), inner_w, FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
			if summary != "" do atlas_wrap_text(summary, inner_w, th.text_secondary, 2)
			impact_s := "Tracking"
			if tr.baseline_rate > 0 && tr.current_rate < tr.baseline_rate do impact_s = "Fewer retries so far"
			else if tr.baseline_rate > 0 && tr.current_rate >= tr.baseline_rate do impact_s = "No clear change yet"
			clay.TextDynamic(clip(impact_s, inner_w, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
		}
	}
	if shown_rules == 0 {
		if !rules_slot.loaded && rules_slot.load.async.active {
			clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		} else if !rules_slot.loaded && rules_slot.load.err != "" {
		} else {
			atlas_wrap_text(len(atlas_page.tracked_rules) == 0 ? "No tracked Atlas rules yet." : "No instruction rules match this filter.", w, th.text_muted, 3)
		}
	}

	// Section 2: Unified Skills Library
	dh_all_slugs := make(map[string]bool, len(atlas_page.skills), context.temp_allocator)
	for sk in atlas_page.skills {
		sl := strings.to_lower(strings.trim_space(sk.name), context.temp_allocator)
		if sl != "" do dh_all_slugs[sl] = true
	}
	seen_adopt_slugs := make(map[string]bool, len(atlas_page.native_skills), context.temp_allocator)
	adoptable_native_n := 0
	for ns in atlas_page.native_skills {
		if ns.already_in_deckhand do continue
		sl := strings.to_lower(strings.trim_space(ns.name), context.temp_allocator)
		if !core.skill_name_ok(sl) || dh_all_slugs[sl] || seen_adopt_slugs[sl] do continue
		seen_adopt_slugs[sl] = true
		adoptable_native_n += 1
	}
	dirty_assets_n := 0
	for sk in atlas_page.skills {
		if sk.status != "archived" && sk.assets.dirty do dirty_assets_n += 1
	}
	archived_sk_n := atlas_archived_skills_count(q)
	_, bulk_adopt_open := atlas_page.drawer.(Atlas_Drawer_Skills_Adopt_All)
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
		clay.Text("Skills", txt(th.text, WEIGHT_BOLD))
		if skills_slot.loaded && atlas_load_show_header(skills_slot.load) do clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		if adoptable_native_n > 0 {
			bulk_prev := atlas_page.skill_adopt_async.active && atlas_page.skill_adopt_op == .Bulk_Preview
			atlas_pill_btn(clay.ID("atlas_sk_adopt_all"), bulk_prev ? "Previewing…" : fmt.tprintf("Adopt all native (%d)…", adoptable_native_n), {what = .Skills_Adopt_All_Start}, active = bulk_adopt_open && !bulk_prev)
		}
		if dirty_assets_n > 0 {
			syncing_all := atlas_page.skills_trust_all_async.active
			atlas_pill_btn(clay.ID("atlas_sk_trust_all"), syncing_all ? "Syncing…" : fmt.tprintf("Sync all updated files (%d)", dirty_assets_n), {what = .Skills_Trust_All}, active = !syncing_all)
		}
		spacer()
		for flt in Atlas_Skill_Filter {
			flbl := (flt == .Archived && archived_sk_n > 0) ? fmt.tprintf("Archived (%d)", archived_sk_n) : ATLAS_SKILL_FILTER_LABELS[flt]
			atlas_pill_btn(clay.ID("atlas_sk_filter", u32(flt)), flbl, {what = .Skill_Filter, idx = int(flt)}, active = atlas_page.skill_filter == flt)
		}
	}
	atlas_res_err(.Skills, "skills", inner_w)

	if ba, ok := atlas_page.drawer.(Atlas_Drawer_Skills_Adopt_All); ok {
		if clay.UI(clay.ID("atlas_sk_adopt_all_card"))(atlas_card_cfg(SP_2, SP_1, bg = with_alpha(th.accent, 0.08), border_col = with_alpha(th.accent, 0.65))) {
			title := ba.count == 1 ? "Adopt 1 Native Skill into Deckhand" : fmt.tprintf("Adopt %d Native Skills into Deckhand", ba.count)
			clay.TextDynamic(clip(title, inner_w, WEIGHT_BOLD), txt_single(th.text, WEIGHT_BOLD))
			if ba.skipped_count > 0 {
				atlas_wrap_text(fmt.tprintf("%d skipped (already in Deckhand or duplicate slug). Symlinked skills are copied safely without archiving.", ba.skipped_count), inner_w, th.text_secondary, 3)
			} else {
				atlas_wrap_text("Symlinked skills are copied safely without archiving. Archived copies are reversible in History.", inner_w, th.text_secondary, 3)
			}
			arch_lbl := ba.archive_source ? "☑ Archive native copies & clean symlinks" : "☐ Archive native copies & clean symlinks"
			bulk_conf := atlas_page.skill_adopt_async.active && atlas_page.skill_adopt_op == .Bulk_Confirm
			ok_lbl := bulk_conf ? "Adopting…" : "Confirm Adopt All"
			bws := [3]f32{atlas_pill_w(arch_lbl), atlas_pill_w("Cancel"), atlas_pill_w(ok_lbl)}
			brows := ui_flow_rows(bws[:], inner_w, px(SP_2))
			for r in brows {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					for idx in r[0] ..< r[1] {
						if idx == 1 && len(brows) == 1 do spacer()
						switch idx {
						case 0: atlas_pill_btn(clay.ID("atlas_sk_adopt_all_arch"), arch_lbl, {what = .Skills_Adopt_All_Toggle_Archive}, active = ba.archive_source)
						case 1: atlas_pill_btn(clay.ID("atlas_sk_adopt_all_no"), "Cancel", {what = .Skills_Adopt_All_Cancel})
						case 2: atlas_pill_btn(clay.ID("atlas_sk_adopt_all_ok"), ok_lbl, {what = .Skills_Adopt_All_Confirm}, active = !bulk_conf)
						}
					}
				}
			}
		}
	}

	if sa, ok := atlas_page.drawer.(Atlas_Drawer_Skill_Adopt); ok {
		if clay.UI(clay.ID("atlas_sk_adopt_card"))(atlas_card_cfg(SP_2, SP_1, bg = with_alpha(th.accent, 0.08), border_col = with_alpha(th.accent, 0.65))) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				clay.TextDynamic(clip(fmt.tprintf("Adopt Native Skill “%s” into Deckhand", sa.slug), max(px(80), inner_w - px(120)), WEIGHT_BOLD), txt_single(th.text, WEIGHT_BOLD))
				if sa.file_count > 0 do ui_badge(sa.file_count == 1 ? "+1 sibling file" : fmt.tprintf("+%d sibling files", sa.file_count), th.text_secondary)
				spacer()
			}
			clay.TextDynamic(clip(fmt.tprintf("From: %s (%s · %s)", sa.source_path, sa.harness, sa.account), inner_w, FONT_UI_SMALL), txt(th.text_secondary, FONT_UI_SMALL))
			if sa.asset_files != "" {
				clay.TextDynamic(clip(fmt.tprintf("Sibling files: %s", sa.asset_files), inner_w, FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
			}
			if sa.conflict {
				alt := atlas_skill_alt_slug(sa.slug, context.temp_allocator)
				atlas_wrap_text(fmt.tprintf("A Deckhand skill named “%s” already exists at skills/%s/. Adopt under a new name instead:", sa.slug, sa.slug), inner_w, th.waiting, 3)
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					atlas_pill_btn(clay.ID("atlas_sk_adopt_rename"), clip(fmt.tprintf("Adopt as %s", alt), max(px(80), inner_w - atlas_pill_w("Cancel") - px(SP_2)), FONT_UI_SMALL), {what = .Native_Skill_Adopt_Rename}, active = true)
					spacer()
					atlas_pill_btn(clay.ID("atlas_sk_adopt_no"), "Cancel", {what = .Native_Skill_Adopt_Cancel})
				}
			} else {
				adopt_picker_open := atlas_page.skill_picker.mode == .Adopt_Single
				is_sa_global := strings.trim_space(sa.projects) == ""
				is_sa_focused := focused_proj != "" && strings.trim_space(sa.projects) == focused_proj
				is_sa_custom := !is_sa_global && !is_sa_focused
				foc_lbl := focused_proj != "" ? clip(fmt.tprintf("Only %s", filepath.base(focused_proj)), max(px(80), inner_w * 0.35), FONT_UI_SMALL) : ""
				pick_lbl := "Choose projects…"
				if is_sa_custom {
					n_sel := strings.count(sa.projects, ",") + 1
					pick_lbl = n_sel == 1 ? fmt.tprintf("Only %s ▾", filepath.base(sa.projects)) : fmt.tprintf("%d projects ▾", n_sel)
				}
				sws := make([dynamic]f32, 0, 4, context.temp_allocator)
				append(&sws, text_w("Scope:", FONT_UI_SMALL), atlas_pill_w("Global"))
				if focused_proj != "" do append(&sws, atlas_pill_w(foc_lbl))
				append(&sws, atlas_pill_w(pick_lbl))
				for r in ui_flow_rows(sws[:], inner_w, px(SP_1)) {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
						for idx in r[0] ..< r[1] {
							if idx == 0 do clay.Text("Scope:", txt_single(th.text_muted, FONT_UI_SMALL))
							else if idx == 1 do atlas_pill_btn(clay.ID("atlas_sk_adopt_sc_global"), "Global", {what = .Native_Skill_Adopt_Scope_Global}, active = is_sa_global && !adopt_picker_open)
							else if focused_proj != "" && idx == 2 do atlas_pill_btn(clay.ID("atlas_sk_adopt_sc_focused"), foc_lbl, {what = .Native_Skill_Adopt_Scope_Focused}, active = is_sa_focused && !adopt_picker_open)
							else do atlas_pill_btn(clay.ID("atlas_sk_adopt_sc_pick"), pick_lbl, {what = .Native_Skill_Adopt_Scope_Pick}, active = adopt_picker_open || is_sa_custom)
						}
					}
				}
				sk_conf := atlas_page.skill_adopt_async.active && atlas_page.skill_adopt_op == .Single_Confirm
				sk_prev := atlas_page.skill_adopt_async.active && atlas_page.skill_adopt_op == .Single_Preview
				ok_lbl := sk_conf ? "Adopting…" : (sk_prev ? "Previewing…" : "Confirm Adopt")
				if !sa.can_archive {
					why := sa.has_symlink_ancestor ? "Archive disabled: inside a symlinked folder (copy-only)" : "Archive disabled: source is read-only (copy-only)"
					atlas_wrap_text(why, inner_w, th.text_muted, 2)
				}
				arch_lbl := sa.archive_source ? "☑ Archive native copy (recommended)" : "☐ Archive native copy"
				ws := make([dynamic]f32, 0, 3, context.temp_allocator)
				if sa.can_archive do append(&ws, atlas_pill_w(arch_lbl))
				btn_start := len(ws)
				append(&ws, atlas_pill_w("Cancel"), atlas_pill_w(ok_lbl))
				rows := ui_flow_rows(ws[:], inner_w, px(SP_2))
				for r in rows {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
						for idx in r[0] ..< r[1] {
							if idx == btn_start && len(rows) == 1 do spacer()
							if sa.can_archive && idx == 0 do atlas_pill_btn(clay.ID("atlas_sk_adopt_arch"), arch_lbl, {what = .Native_Skill_Adopt_Toggle_Archive}, active = sa.archive_source)
							else if idx == btn_start do atlas_pill_btn(clay.ID("atlas_sk_adopt_no"), "Cancel", {what = .Native_Skill_Adopt_Cancel})
							else do atlas_pill_btn(clay.ID("atlas_sk_adopt_ok"), ok_lbl, {what = .Native_Skill_Adopt_Confirm}, active = !sk_conf && !sk_prev)
						}
					}
				}
			}
		}
	}

	show_deckhand := atlas_page.skill_filter != .Native
	show_native := atlas_page.skill_filter == .All || atlas_page.skill_filter == .Native
	shown_sk := 0
	if show_deckhand {
		for sk, i in atlas_page.skills {
			is_arch := sk.status == "archived"
			if atlas_page.skill_filter == .Archived {
				if !is_arch do continue
			} else if is_arch do continue
			if !atlas_skill_matches_scope(sk) do continue
			if atlas_page.skill_filter == .Atlas_Learned && sk.created_by == "user" do continue
			if atlas_page.skill_filter == .Shadowed && len(sk.shadowed_by) == 0 do continue
			if !atlas_search_matches(q, sk.name, sk.description, sk.status, sk.created_by, atlas_join_csv(sk.scope_projects), atlas_join_csv(sk.scope_harnesses), atlas_join_csv(sk.scope_models)) do continue
			atlas_skill_card(sk, i, w, "sr")
			shown_sk += 1
		}
	}
	if show_native {
		for ns, ni in atlas_page.native_skills {
			if sf.active && sf.harness != "" {
				matches_h := ns.harness == sf.harness || ((sf.harness == "codex" || sf.harness == "agy" || sf.harness == "copilot") && ns.also_codex)
				if !matches_h do continue
			}
			if !atlas_search_matches(q, ns.name, ns.description, ns.harness, ns.account, ns.source_path) do continue
			atlas_native_skill_card(ns, ni, w)
			shown_sk += 1
		}
	}
	if shown_sk == 0 {
		if !skills_slot.loaded && skills_slot.load.async.active {
			clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		} else if !skills_slot.loaded && skills_slot.load.err != "" {
		} else {
			msg := (len(atlas_page.skills) == 0 && len(atlas_page.native_skills) == 0) ? "No Deckhand or native skills found yet." : "No skills match this filter."
			atlas_wrap_text(msg, w, th.text_muted, 3)
		}
	}

	// Section 3: Runtime Policies & Guardrails
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		clay.Text("Runtime Policies & Guardrails", txt(th.text, WEIGHT_BOLD))
		if pol_slot.loaded && atlas_load_show_header(pol_slot.load) do clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		spacer()
		atlas_pill_btn(clay.ID("atlas_sr_suggest"), atlas_op_in_flight(.Policy_Suggest) ? "Checking…" : "Check past sessions for loops", {what = .Policy_Suggest})
	}
	atlas_res_err(.Policies, "policies", inner_w)
	shown_pol := 0
	for p, i in atlas_page.policies {
		if !atlas_policy_matches_scope(p) do continue
		if !atlas_search_matches(q, p.id, p.kind, p.rule, atlas_policy_title(p.kind, p.rule), p.scope_projects, p.scope_harnesses, p.scope_models, p.shadow_summary, p.why) do continue
		atlas_policy_card(p, i, w)
		shown_pol += 1
	}
	if shown_pol == 0 {
		if !pol_slot.loaded && pol_slot.load.async.active {
			clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		} else if !pol_slot.loaded && pol_slot.load.err != "" {
		} else {
			msg := len(atlas_page.policies) == 0 ? "No runtime policies or guardrails active yet. Check past sessions to detect recurring loops or prose-rule violations." : "No runtime policies match this filter."
			clay.TextDynamic(msg, {textColor = cc(th.text_muted), fontId = FONT_UI_SMALL, wrapMode = .Words})
		}
	}
}

// ---- Skills & Rules click handler ----

atlas_skills_click :: proc(h: Hit_Atlas) -> bool {
	#partial switch h.what {
	case .Skill_Graduate:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) {
			sk := atlas_page.skills[h.idx]
			if atlas_skill_mutating(sk.name) do break
			sname := strings.clone(sk.name, context.temp_allocator)
			_ = atlas_op_start(.Skill_Graduate, core.Skill_Graduate{name = sname, expected_version = sk.version}, key = sname)
		}
	case .Skill_Open:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) {
			sk := atlas_page.skills[h.idx]
			if sk.path != "" {
				full := sk.path
				if !strings.has_prefix(full, "/") {
					if root := core.memory_notes_root_dir(context.temp_allocator); root != "" {
						full = fmt.tprintf("%s/%s", root, full)
					}
				}
				atlas_open_file_path(full, fmt.tprintf("%s/SKILL.md", sk.name))
			}
		}
	case .Skill_Archive:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) {
			sk := atlas_page.skills[h.idx]
			if atlas_skill_mutating(sk.name) do break
			sname := strings.clone(sk.name, context.temp_allocator)
			_ = atlas_op_start(.Skill_Archive, core.Skill_Write{op = "archive", name = sname, expected_version = sk.version}, key = sname)
		}
	case .Skill_Unarchive:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) {
			sk := atlas_page.skills[h.idx]
			if sk.status != "archived" || atlas_skill_mutating(sk.name) do break
			sname := strings.clone(sk.name, context.temp_allocator)
			_ = atlas_op_start(.Skill_Unarchive, core.Skill_Write{op = "unarchive", name = sname, expected_version = sk.version}, key = sname)
		}
	case .Skill_Remove_Start:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) do atlas_skill_remove_start_deckhand(atlas_page.skills[h.idx])
	case .Native_Skill_Remove_Start:
		if h.idx >= 0 && h.idx < len(atlas_page.native_skills) do atlas_skill_remove_start_native(atlas_page.native_skills[h.idx])
	case .Skill_Remove_Toggle_Symlinks:
		if rc, ok := &atlas_page.drawer.(Atlas_Drawer_Skill_Remove); ok && rc.kind == "native" && !rc.is_symlink && rc.has_linked_paths {
			rc.cleanup_symlinks = !rc.cleanup_symlinks
		}
	case .Skill_Remove_Confirm:
		atlas_skill_remove_confirm()
	case .Skill_Remove_Cancel:
		atlas_drawer_clear_if(Atlas_Drawer_Skill_Remove)
	case .Skill_Filter:
		if h.idx >= 0 && h.idx < len(Atlas_Skill_Filter) do atlas_page.skill_filter = Atlas_Skill_Filter(h.idx)
	case .Skill_Harness_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) do atlas_skill_toggle_harness(atlas_page.skills[h.idx], int(h.uval))
	case .Skill_Scope_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) {
			atlas_skill_picker_open_for_skill(atlas_page.skills[h.idx], anchor_of(clay.ID("atlas_sr_sk_scope", u32(h.idx)), app.pointer))
		}
	case .Skill_Trust_Assets:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) {
			sk := atlas_page.skills[h.idx]
			if !sk.assets.dirty || atlas_skill_mutating(sk.name) do break
			sname := strings.clone(sk.name, context.temp_allocator)
			_ = atlas_op_start(.Skill_Trust_Assets, core.Skill_Trust_Assets{name = sname}, key = sname)
		}
	case .Native_Skill_Open:
		if h.idx >= 0 && h.idx < len(atlas_page.native_skills) {
			ns := atlas_page.native_skills[h.idx]
			if ns.source_path != "" {
				atlas_open_file_path(fmt.tprintf("%s/SKILL.md", strings.trim_right(ns.source_path, "/")), fmt.tprintf("%s/SKILL.md", ns.name))
			}
		}
	case .Native_Skill_Adopt_Start:
		if h.idx >= 0 && h.idx < len(atlas_page.native_skills) do atlas_skill_adopt_preview(atlas_page.native_skills[h.idx].source_path)
	case .Native_Skill_Adopt_Scope_Global:
		if sa, ok := &atlas_page.drawer.(Atlas_Drawer_Skill_Adopt); ok && !(atlas_page.skill_adopt_async.active && atlas_page.skill_adopt_op == .Single_Confirm) {
			delete(sa.projects, runtime.heap_allocator())
			sa.projects = ""
			if atlas_page.skill_picker.mode == .Adopt_Single do atlas_skill_picker_clear()
		}
	case .Native_Skill_Adopt_Scope_Focused:
		if sa, ok := &atlas_page.drawer.(Atlas_Drawer_Skill_Adopt); ok && !(atlas_page.skill_adopt_async.active && atlas_page.skill_adopt_op == .Single_Confirm) {
			if fp := atlas_focused_project_root(context.temp_allocator); fp != "" {
				heap := runtime.heap_allocator()
				delete(sa.projects, heap)
				sa.projects = strings.clone(fp, heap)
				if atlas_page.skill_picker.mode == .Adopt_Single do atlas_skill_picker_clear()
			}
		}
	case .Native_Skill_Adopt_Scope_Pick:
		if _, ok := atlas_page.drawer.(Atlas_Drawer_Skill_Adopt); ok && !(atlas_page.skill_adopt_async.active && atlas_page.skill_adopt_op == .Single_Confirm) {
			atlas_skill_picker_open_for_adopt(anchor_of(clay.ID("atlas_sk_adopt_sc_pick"), app.pointer))
		}
	case .Native_Skill_Adopt_Toggle_Archive:
		if sa, ok := &atlas_page.drawer.(Atlas_Drawer_Skill_Adopt); ok && sa.can_archive && !(atlas_page.skill_adopt_async.active && atlas_page.skill_adopt_op == .Single_Confirm) {
			sa.archive_source = !sa.archive_source
		}
	case .Native_Skill_Adopt_Rename:
		if sa, ok := atlas_page.drawer.(Atlas_Drawer_Skill_Adopt); ok && !(atlas_page.skill_adopt_async.active && (atlas_page.skill_adopt_op == .Single_Confirm || atlas_page.skill_adopt_op == .Bulk_Confirm)) {
			src := strings.clone(sa.source_path, context.temp_allocator)
			alt := atlas_skill_alt_slug(sa.slug, context.temp_allocator)
			atlas_skill_adopt_preview(src, alt)
		}
	case .Native_Skill_Adopt_Confirm:
		atlas_skill_adopt_confirm()
	case .Native_Skill_Adopt_Cancel:
		if atlas_page.skill_adopt_async.active && (atlas_page.skill_adopt_op == .Single_Confirm || atlas_page.skill_adopt_op == .Bulk_Confirm) do break
		if atlas_page.skill_adopt_op == .Single_Preview do atlas_skill_adopt_op_clear(abandon = true)
		atlas_drawer_clear_if(Atlas_Drawer_Skill_Adopt)
	case .Skills_Adopt_All_Start:
		atlas_skills_adopt_all_preview()
	case .Skills_Adopt_All_Toggle_Archive:
		if ba, ok := &atlas_page.drawer.(Atlas_Drawer_Skills_Adopt_All); ok && !(atlas_page.skill_adopt_async.active && atlas_page.skill_adopt_op == .Bulk_Confirm) {
			ba.archive_source = !ba.archive_source
		}
	case .Skills_Adopt_All_Confirm:
		atlas_skills_adopt_all_confirm()
	case .Skills_Adopt_All_Cancel:
		if atlas_page.skill_adopt_async.active && (atlas_page.skill_adopt_op == .Single_Confirm || atlas_page.skill_adopt_op == .Bulk_Confirm) do break
		if atlas_page.skill_adopt_op == .Bulk_Preview do atlas_skill_adopt_op_clear(abandon = true)
		atlas_drawer_clear_if(Atlas_Drawer_Skills_Adopt_All)
	case .Skills_Trust_All:
		atlas_skills_trust_all_run()
	case .Rule_Approve:
		if h.idx >= 0 && h.idx < len(atlas_page.rule_proposals) {
			p := atlas_page.rule_proposals[h.idx]
			if p.status != "pending" || atlas_rule_mutating(p.id) do break
			pid := strings.clone(p.id, context.temp_allocator)
			_ = atlas_op_start(.Rule_Approve, core.Rule_Approve{proposal_id = pid, reject = false}, key = pid)
		}
	case .Rule_Reject:
		if h.idx >= 0 && h.idx < len(atlas_page.rule_proposals) {
			p := atlas_page.rule_proposals[h.idx]
			if p.status != "pending" || atlas_rule_mutating(p.id) do break
			pid := strings.clone(p.id, context.temp_allocator)
			_ = atlas_op_start(.Rule_Reject, core.Rule_Approve{proposal_id = pid, reject = true}, key = pid)
		}
	case .Rule_Drift_Lint:
		atlas_drift_lint_run()
	case .Rule_Prune:
		if atlas_op_in_flight(.Rule_Prune) do break
		_ = atlas_op_start(.Rule_Prune, core.Rule_Prune{min_age_days = 90})
	case:
		return false
	}
	return true
}
