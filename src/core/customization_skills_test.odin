package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import jg "../jsonguard"

@(private = "file")
p2b_parse_data :: proc(t: ^testing.T, r: Result) -> json.Object {
	testing.expectf(t, r.ok, "expected ok result, got err=%q", r.error)
	val, err := jg.parse_string(r.data, allocator = context.temp_allocator)
	testing.expectf(t, err == nil, "invalid JSON data: %v (%s)", err, r.data)
	o, ok := val.(json.Object)
	testing.expect(t, ok, "expected JSON object data")
	return o
}

@(private = "file")
p2b_str :: proc(o: json.Object, key: string) -> string {
	if s, ok := o[key].(json.String); ok do return s
	return ""
}

@(private = "file")
p2b_bool :: proc(o: json.Object, key: string) -> bool {
	if b, ok := o[key].(json.Boolean); ok do return b
	return false
}

@(private = "file")
p2b_int :: proc(o: json.Object, key: string) -> int {
	if v, ok := o[key].(json.Integer); ok do return int(v)
	if v, ok := o[key].(json.Float); ok do return int(v)
	return 0
}

@(test)
test_phase2b_hardlink_rejection_and_manifest_preservation :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "p2b-hardlink-manifest")
	defer ir_env_end(&env)

	skill_dir := fmt.tprintf("%s/skills/hl-skill", env.notes)
	os.make_directory_all(fmt.tprintf("%s/scripts", skill_dir))
	valid_md := "---\nname: hl-skill\ndescription: Hardlink and manifest test\nversion: 1\ncreated_by: user\nstatus: active\n---\n\n# Hardlink test\n"
	skill_md := fmt.tprintf("%s/SKILL.md", skill_dir)
	_ = os.write_entire_file(skill_md, transmute([]u8)valid_md)
	_ = os.write_entire_file(fmt.tprintf("%s/scripts/ok.sh", skill_dir), transmute([]u8)string("#!/bin/sh\necho ok\n"))

	// Trust normal assets first.
	msha, fcount, terr := skill_assets_trust_slug("hl-skill")
	testing.expectf(t, terr == "", "trust failed: %s", terr)
	testing.expect_value(t, fcount, 1)
	testing.expect(t, msha != "", "manifest sha should be non-empty")

	// 1. Mid-edit SKILL.md parse failure MUST NOT prune the trusted manifest!
	_ = os.write_entire_file(skill_md, transmute([]u8)string("---\nname: [broken mid-edit\n"))
	skills_snapshot_reset_for_test()
	_, _ = skills_sync_harnesses()
	{
		sync.lock(&skills_mu)
		manifests := skills_asset_manifests_load_locked(context.temp_allocator)
		sync.unlock(&skills_mu)
		_, still_there := manifests["hl-skill"]
		testing.expect(t, still_there, "mid-edit parse failure must NEVER prune trusted manifest")
	}

	// Restore valid SKILL.md, then delete SKILL.md -> manifest IS pruned.
	_ = os.write_entire_file(skill_md, transmute([]u8)valid_md)
	_ = os.remove(skill_md)
	skills_snapshot_reset_for_test()
	_, _ = skills_sync_harnesses()
	{
		sync.lock(&skills_mu)
		manifests := skills_asset_manifests_load_locked(context.temp_allocator)
		sync.unlock(&skills_mu)
		_, still_there := manifests["hl-skill"]
		testing.expect(t, !still_there, "absent SKILL.md on disk should prune orphan manifest")
	}

	// 2. Hard-linked file inside skill folder MUST be rejected by skill_scan_assets and skill_copy_verified_asset_nofollow.
	outside_secret := fmt.tprintf("%s/outside.txt", env.root)
	_ = os.write_entire_file(outside_secret, transmute([]u8)string("sensitive data\n"))
	hl_path := fmt.tprintf("%s/scripts/linked.txt", skill_dir)
	lrc := posix.link(
		strings.clone_to_cstring(outside_secret, context.temp_allocator),
		strings.clone_to_cstring(hl_path, context.temp_allocator),
	)
	testing.expect_value(t, lrc, posix.result.OK)

	_, serr := skill_scan_assets(skill_dir)
	testing.expectf(t, strings.contains(serr, "hard-linked"), "expected hard-linked rejection, got: %q", serr)

	copy_dst := fmt.tprintf("%s/copy-out.txt", env.root)
	cok, cerr := skill_copy_verified_asset_nofollow(hl_path, copy_dst, customization_sha256_hex("sensitive data\n"), false)
	testing.expect(t, !cok, "skill_copy_verified_asset_nofollow must reject hard-linked file")
	testing.expectf(t, strings.contains(cerr, "hard-linked"), "expected hard-linked error, got: %q", cerr)
}

@(test)
test_phase2b_codex_catalog_decoupled_from_atlas_learning :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "p2b-codex-catalog")
	defer ir_env_end(&env)

	prev_learns := state.settings.atlas_learns
	state.settings.atlas_learns = false
	defer { state.settings.atlas_learns = prev_learns }

	skill_dir := fmt.tprintf("%s/skills/codex-helper", env.notes)
	os.make_directory_all(skill_dir)
	md := "---\nname: codex-helper\ndescription: Helps Codex run tests\nversion: 1\ncreated_by: user\nstatus: active\nscope_harnesses: codex\n---\n\n# Codex helper\n"
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", skill_dir), transmute([]u8)md)
	_, _ = skills_sync_harnesses()

	ctl := Caller{kind = .UI}
	testing.expect(t, memory_loaded_has_codex_skills(ctl, "codex"), "codex skills catalog must be available even with atlas_learns=false")
	testing.expect(t, memory_loaded_has_context(ctl, "codex"), "memory_loaded_has_context must be true for codex when active codex skills exist")
	testing.expect(t, !memory_loaded_has_codex_skills(ctl, "claude"), "claude must not report codex skills catalog")

	res, _ := memory_loaded_apply(Memory_Loaded{harness = "codex"}, ctl)
	obj := p2b_parse_data(t, res)
	testing.expect(t, !p2b_bool(obj, "enabled"), "enabled stays false when atlas_learns=false")
	testing.expect(t, p2b_bool(obj, "skills_catalog_available"), "skills_catalog_available must be true")
	cat := p2b_str(obj, "skills_catalog")
	testing.expect(t, strings.contains(cat, "<deckhand_skills>"), cat)
	testing.expect(t, strings.contains(cat, "codex-helper"), cat)
}

@(test)
test_phase2b_review_extract_all_exported_layouts :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dst := make([dynamic]string, 0, 8, context.temp_allocator)
	sample := strings.join({
		"/data/harness-skills/pi/global-pi/SKILL.md",
		"/data/harness-skills/codex/global-codex/SKILL.md",
		"/data/harness-skills/pi-projects/0123456789abcdef/proj-pi/SKILL.md",
		"/data/harness-skills/claude-plugin/skills/global-claude/SKILL.md",
		"/data/harness-skills/claude-projects/fedcba9876543210/skills/proj-claude/SKILL.md",
	}, "\n", context.temp_allocator)
	review_extract_skill_read_path(sample, &dst, context.temp_allocator)

	has_slug :: proc(list: []string, want: string) -> bool {
		for s in list do if s == want do return true
		return false
	}
	testing.expect(t, has_slug(dst[:], "global-pi"), "missing global-pi")
	testing.expect(t, has_slug(dst[:], "global-codex"), "missing global-codex")
	testing.expect(t, has_slug(dst[:], "proj-pi"), "missing proj-pi")
	testing.expect(t, has_slug(dst[:], "global-claude"), "missing global-claude")
	testing.expect(t, has_slug(dst[:], "proj-claude"), "missing proj-claude")
}

@(test)
test_phase2b_inventory_scope_trust_and_multi_file_adopt_restore :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "p2b-adopt-flow")
	defer ir_env_end(&env)

	fake_home := fmt.tprintf("%s/fake-home", env.root)
	os.make_directory_all(fake_home)
	prev_home := customization_home_override
	customization_home_override = fake_home
	defer { customization_home_override = prev_home }

	// Seed native multi-file skill in ~/.agents/skills/my-tool with native frontmatter + templates/ + executable bin/run.sh.
	native_dir := fmt.tprintf("%s/.agents/skills/my-tool", fake_home)
	os.make_directory_all(fmt.tprintf("%s/templates", native_dir))
	os.make_directory_all(fmt.tprintf("%s/bin", native_dir))
	native_md := "---\nname: my-tool\ndescription: >-\n  Multi-file helper\n  for deploys\ndisable-model-invocation: true\nallowed-tools: Bash, Read\n---\n\n# My Tool\nUse bin/run.sh\n"
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", native_dir), transmute([]u8)native_md)
	_ = os.write_entire_file(fmt.tprintf("%s/templates/out.txt", native_dir), transmute([]u8)string("hello template\n"))
	bin_src := fmt.tprintf("%s/bin/run.sh", native_dir)
	_ = os.write_entire_file(bin_src, transmute([]u8)string("#!/bin/sh\necho hi\n"))
	_ = posix.chmod(strings.clone_to_cstring(bin_src, context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR})

	// Seed read-only agy skill in ~/.gemini/antigravity/skills/agy-skill.
	agy_dir := fmt.tprintf("%s/.gemini/antigravity/skills/agy-skill", fake_home)
	os.make_directory_all(agy_dir)
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", agy_dir), transmute([]u8)string("---\nname: agy-skill\ndescription: Agy read-only\n---\nBody\n"))

	// Seed a Deckhand skill with the same slug "my-tool" to verify shadow detection (pi_native_wins: true).
	dh_existing := fmt.tprintf("%s/skills/shadowed-one", env.notes)
	os.make_directory_all(dh_existing)
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", dh_existing), transmute([]u8)string("---\nname: shadowed-one\ndescription: Existing DH skill\nversion: 1\ncreated_by: user\nstatus: active\ndisable-model-invocation: true\n---\nBody\n"))
	pi_shadow := fmt.tprintf("%s/.pi/agent/skills/shadowed-one", fake_home)
	os.make_directory_all(pi_shadow)
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", pi_shadow), transmute([]u8)string("---\nname: shadowed-one\ndescription: Native pi shadow\n---\nBody\n"))

	ui := Caller{kind = .UI}

	// 1. Skills_Inventory discovers native skills + reports pi_native_wins shadowing.
	inv_res, _ := skills_inventory_apply(Skills_Inventory{}, ui)
	inv_obj := p2b_parse_data(t, inv_res)
	dh_arr := inv_obj["deckhand_skills"].(json.Array)
	nat_arr := inv_obj["native_skills"].(json.Array)
	testing.expect_value(t, len(dh_arr), 1)
	testing.expect(t, len(nat_arr) >= 3, "should discover my-tool, agy-skill, and shadowed-one")

	dh0 := dh_arr[0].(json.Object)
	sh_arr := dh0["shadowed_by"].(json.Array)
	testing.expect_value(t, len(sh_arr), 1)
	testing.expect(t, p2b_bool(sh_arr[0].(json.Object), "pi_native_wins"), "pi native skill must report pi_native_wins=true")

	// Verify my-tool reports file_count == 2 and agy-skill reports can_archive == false.
	found_my_tool := false
	found_agy := false
	for nv in nat_arr {
		no := nv.(json.Object)
		if p2b_str(no, "name") == "my-tool" {
			found_my_tool = true
			testing.expect_value(t, p2b_int(no, "file_count"), 2)
			testing.expect(t, p2b_bool(no, "can_archive"), "non-symlink ~/.agents skill should be archivable")
		}
		if p2b_str(no, "name") == "agy-skill" {
			found_agy = true
			testing.expect(t, p2b_bool(no, "can_archive"), "non-symlink ~/.gemini/antigravity/skills skill should be archivable")
		}
	}
	testing.expect(t, found_my_tool, "my-tool not discovered")
	testing.expect(t, found_agy, "agy-skill not discovered")

	// 2. Skill_Set_Scope: CAS mismatch fails, valid update preserves extra_frontmatter & re-syncs.
	bad_ver, _ := skill_set_scope_apply(Skill_Set_Scope{
		name             = "shadowed-one",
		harnesses        = "claude,codex",
		expected_version = 99,
	}, ui)
	testing.expect(t, !bad_ver.ok, "CAS mismatch must fail")

	ok_sc, _ := skill_set_scope_apply(Skill_Set_Scope{
		name                = "shadowed-one",
		harnesses           = "claude,codex",
		allow_atlas_patches = true,
		expected_version    = 1,
	}, ui)
	sc_obj := p2b_parse_data(t, ok_sc)
	testing.expect_value(t, p2b_int(sc_obj, "version"), 2)
	testing.expect(t, p2b_bool(sc_obj, "allow_atlas_patches"), "allow_atlas_patches should be true")

	saved_md, _, _ := memory_read_text_nofollow(fmt.tprintf("%s/SKILL.md", dh_existing), context.temp_allocator)
	testing.expect(t, strings.contains(saved_md, "disable-model-invocation: true"), "extra_frontmatter must be preserved losslessly")

	// 3. Skill_Adopt dry-run + execute with multi-file copy, executable bit preservation, auto-trust, and archive_source=true.
	dry_res, _ := skill_adopt_apply(Skill_Adopt{
		source_path    = fmt.tprintf("%s/SKILL.md", native_dir), // test SKILL.md path normalization!
		archive_source = true,
	}, ui)
	dry_obj := p2b_parse_data(t, dry_res)
	testing.expect(t, p2b_bool(dry_obj, "dry_run"), "expected dry_run=true")
	testing.expect_value(t, p2b_str(dry_obj, "slug"), "my-tool")
	testing.expect_value(t, p2b_int(dry_obj, "file_count"), 2)
	digest := p2b_str(dry_obj, "digest")
	testing.expect(t, digest != "", "expected non-empty digest")

	exec_res, _ := skill_adopt_apply(Skill_Adopt{
		source_path     = native_dir,
		harnesses       = "pi,claude",
		archive_source  = true,
		expected_digest = digest,
	}, ui)
	exec_obj := p2b_parse_data(t, exec_res)
	testing.expect(t, !p2b_bool(exec_obj, "dry_run"), "expected dry_run=false")
	testing.expect(t, p2b_bool(exec_obj, "assets_trusted"), "expected assets_trusted=true")
	testing.expect(t, p2b_bool(exec_obj, "archived"), "expected archived=true")
	adopt_id := p2b_str(exec_obj, "adopt_id")
	testing.expect(t, adopt_id != "", "expected adopt_id")
	testing.expect(t, !os.exists(native_dir), "native skill dir should be moved aside when archive_source=true")

	// Verify Deckhand copy preserved extra_frontmatter + 0700 on bin/run.sh + 0600 on templates/out.txt.
	adopted_dir := fmt.tprintf("%s/skills/my-tool", env.notes)
	adopted_md, _, _ := memory_read_text_nofollow(fmt.tprintf("%s/SKILL.md", adopted_dir), context.temp_allocator)
	testing.expect(t, strings.contains(adopted_md, "disable-model-invocation: true"), "adopted skill must preserve extra_frontmatter")
	ameta, _, afm_ok, _ := skill_parse_frontmatter(adopted_md, context.temp_allocator)
	testing.expect(t, afm_ok, "adopted SKILL.md frontmatter must parse cleanly")
	testing.expect(t, !ameta.allow_atlas_patches, "adopted skill must default allow_atlas_patches=false")

	st_bin: posix.stat_t
	testing.expect_value(t, posix.lstat(strings.clone_to_cstring(fmt.tprintf("%s/bin/run.sh", adopted_dir), context.temp_allocator), &st_bin), posix.result.OK)
	testing.expect(t, .IXUSR in st_bin.st_mode, "executable script must preserve 0700")

	st_tpl: posix.stat_t
	testing.expect_value(t, posix.lstat(strings.clone_to_cstring(fmt.tprintf("%s/templates/out.txt", adopted_dir), context.temp_allocator), &st_tpl), posix.result.OK)
	testing.expect(t, !(.IXUSR in st_tpl.st_mode), "data file must remain 0600")

	// Verify immediate export to harness-skills/pi and harness-skills/claude-plugin/skills!
	exp_root := skills_harness_export_root(context.temp_allocator)
	testing.expect(t, os.is_file(fmt.tprintf("%s/pi/my-tool/bin/run.sh", exp_root)), "trusted bin/run.sh should export immediately to pi")
	testing.expect(t, os.is_file(fmt.tprintf("%s/claude-plugin/skills/my-tool/templates/out.txt", exp_root)), "trusted template should export immediately to claude-plugin")

	// 4. Skill_Trust_Assets after user edits a sibling script on disk.
	_ = os.write_entire_file(fmt.tprintf("%s/templates/out.txt", adopted_dir), transmute([]u8)string("updated template\n"))
	trust_res, _ := skill_trust_assets_apply(Skill_Trust_Assets{name = "my-tool"}, ui)
	trust_obj := p2b_parse_data(t, trust_res)
	testing.expect_value(t, p2b_int(trust_obj, "file_count"), 2)
	exp_tpl, _, _ := memory_read_text_nofollow(fmt.tprintf("%s/pi/my-tool/templates/out.txt", exp_root), context.temp_allocator)
	testing.expect_value(t, exp_tpl, "updated template\n")

	// 5. Adoption_Restore with remove_deckhand_copy=true restores entire multi-file dir AND cleans harness-skills!
	rest_res, _ := adoption_restore_apply(Adoption_Restore{
		id                   = adopt_id,
		remove_deckhand_copy = true,
	}, ui)
	rest_obj := p2b_parse_data(t, rest_res)
	testing.expect(t, p2b_bool(rest_obj, "restored"), "expected restored=true")
	testing.expect(t, p2b_bool(rest_obj, "removed_deckhand_copy"), "expected removed_deckhand_copy=true")
	testing.expect(t, os.is_file(fmt.tprintf("%s/bin/run.sh", native_dir)), "multi-file native skill dir must be restored")
	testing.expect(t, !os.exists(adopted_dir), "Deckhand skill copy should be removed")
	testing.expect(t, !os.exists(fmt.tprintf("%s/pi/my-tool", exp_root)), "harness-skills/pi/my-tool should be cleaned up on restore")

	// 6. Archiving ~/.gemini/antigravity/skills/<slug> succeeds with full agy parity (reversible backup).
	agy_dry, _ := skill_adopt_apply(Skill_Adopt{source_path = agy_dir}, ui)
	agy_d := p2b_str(p2b_parse_data(t, agy_dry), "digest")
	agy_arch, _ := skill_adopt_apply(Skill_Adopt{
		source_path     = agy_dir,
		archive_source  = true,
		expected_digest = agy_d,
	}, ui)
	testing.expect(t, agy_arch.ok, "archiving ~/.gemini/antigravity/skills agy skill should succeed")
	testing.expect(t, !os.exists(agy_dir), "archived agy skill moved to backup")
}

@(test)
test_phase2b_review_inventory_budget_and_allow_atlas_patches :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "p2b-review-budget")
	defer ir_env_end(&env)

	// Create 25 user skills alphabetically before "zzz-agent-skill" so a shared budget would crowd it out.
	for i in 0 ..< 25 {
		slug := fmt.tprintf("aaa-user-skill-%02d", i)
		sdir := fmt.tprintf("%s/skills/%s", env.notes, slug)
		os.make_directory_all(sdir)
		md := fmt.tprintf("---\nname: %s\ndescription: User adopted skill number %02d with a reasonably long description for budget testing\nversion: 1\ncreated_by: user\nstatus: active\nallow_atlas_patches: false\n---\n\n1. Do step.\n\n## Error Recovery\n- Fix it.\n", slug, i)
		_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", sdir), transmute([]u8)md)
	}
	agent_dir := fmt.tprintf("%s/skills/zzz-agent-skill", env.notes)
	os.make_directory_all(agent_dir)
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", agent_dir), transmute([]u8)string("---\nname: zzz-agent-skill\ndescription: Atlas learned skill that must never be crowded out\nversion: 1\ncreated_by: agent\nstatus: active\n---\n\n1. Step.\n\n## Error Recovery\n- Recover.\n"))

	inv := review_build_inventory(context.temp_allocator)
	testing.expect(t, strings.contains(inv, "zzz-agent-skill"), "25 user skills must NEVER crowd Atlas-learned skill out of REVIEW_INVENTORY")
	testing.expect(t, strings.contains(inv, "## User Skills"), "user skills should appear in their own bounded section")

	// Verify skill_patches skips skills with allow_atlas_patches: false.
	recs, _ := skills_list_records(context.temp_allocator)
	user_hash := ""
	for rec in recs {
		if rec.meta.name == "aaa-user-skill-00" {
			user_hash = rec.body_hash[:12]
			break
		}
	}
	testing.expect(t, user_hash != "", "expected user skill hash")

	prev_learns := state.settings.atlas_learns
	state.settings.atlas_learns = true
	defer { state.settings.atlas_learns = prev_learns }

	run_dir := fmt.tprintf("%s/review-run-p2b", env.root)
	os.make_directory_all(run_dir)
	raw_payload := learn_test_ndjson(`{"proposals":[{"kind":"skill_patch","target":"aaa-user-skill-00","op":"append_step","content":"2. Extra step.","why":"test"}]}`)
	run := Review_Async_Run{
		run_dir         = run_dir,
		meta_path       = fmt.tprintf("%s/meta.json", run_dir),
		applied_path    = fmt.tprintf("%s/applied.json", run_dir),
		stdout_raw      = raw_payload,
		surfaced_skills = []string{"aaa-user-skill-00"},
	}
	review_apply_typed_proposals(&run)
	applied_json, _, _ := memory_read_text_nofollow(run.applied_path, context.temp_allocator)
	testing.expect(t, strings.contains(applied_json, "does not allow Atlas patches"), applied_json)
}

@(test)
test_phase2b_watcher_integration :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "p2b-watchers")
	defer ir_env_end(&env)

	idir := fmt.tprintf("%s/instructions", env.notes)
	os.make_directory_all(idir)
	exp_root := skills_harness_export_root(context.temp_allocator)
	os.make_directory_all(fmt.tprintf("%s/pi", exp_root))
	os.make_directory_all(fmt.tprintf("%s/claude-plugin/skills", exp_root))
	os.make_directory_all(fmt.tprintf("%s/codex", exp_root))

	proj_cwd := fmt.tprintf("%s/proj", env.root)
	os.make_directory_all(proj_cwd)

	// 1. reload_build (pi) watches ONLY pi-relevant instruction files (not CLAUDE.md/codex.md) and harness-skills/pi.
	reload_build([]string{proj_cwd})
	defer reload_build({})
	real_pi := fs_real(fmt.tprintf("%s/pi", exp_root))
	if real_pi == "" do real_pi = fmt.tprintf("%s/pi", exp_root)

	found_pi_skills := false
	for d in reload_watch_dirs() {
		if d == real_pi do found_pi_skills = true
	}
	testing.expect(t, found_pi_skills, "reload_build must watch <data_dir>/harness-skills/pi")

	// 2. claude_reload_build (Claude & Codex) watches ONLY harness-relevant instruction files & harness-skills.
	claude_reload_build([]string{proj_cwd}, .Claude)
	defer claude_reload_build({}, .Claude)
	cl_srcs := claude_reload_sources_for_test(.Claude)
	_, found_cl_agents := cl_srcs[fmt.tprintf("%s/AGENTS.md", idir)]
	_, found_cl_md := cl_srcs[fmt.tprintf("%s/CLAUDE.md", idir)]
	_, found_cl_ov := cl_srcs[fmt.tprintf("%s/overrides.json", idir)]
	_, found_cl_pi_md := cl_srcs[fmt.tprintf("%s/pi.md", idir)]
	_, found_cl_skills := cl_srcs[fmt.tprintf("%s/claude-plugin/skills/", exp_root)]
	testing.expect(t, found_cl_agents && found_cl_md && found_cl_ov, "claude_reload_build(.Claude) must watch AGENTS.md, CLAUDE.md, overrides.json")
	testing.expect(t, !found_cl_pi_md, "claude_reload_build(.Claude) must NOT watch pi.md")
	testing.expect(t, found_cl_skills, "claude_reload_build(.Claude) must watch harness-skills/claude-plugin/skills")

	claude_reload_build([]string{proj_cwd}, .Codex)
	defer claude_reload_build({}, .Codex)
	cx_srcs := claude_reload_sources_for_test(.Codex)
	_, found_cx_agents := cx_srcs[fmt.tprintf("%s/AGENTS.md", idir)]
	_, found_cx_md := cx_srcs[fmt.tprintf("%s/codex.md", idir)]
	_, found_cx_ov := cx_srcs[fmt.tprintf("%s/overrides.json", idir)]
	_, found_cx_cl_md := cx_srcs[fmt.tprintf("%s/CLAUDE.md", idir)]
	_, found_cx_skills := cx_srcs[fmt.tprintf("%s/codex/", exp_root)]
	testing.expect(t, found_cx_agents && found_cx_md && found_cx_ov, "claude_reload_build(.Codex) must watch AGENTS.md, codex.md, overrides.json")
	testing.expect(t, !found_cx_cl_md, "claude_reload_build(.Codex) must NOT watch CLAUDE.md")
	testing.expect(t, found_cx_skills, "claude_reload_build(.Codex) must watch harness-skills/codex")
}

@(test)
test_phase2b_review_findings_regressions :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "p2b-regressions")
	defer ir_env_end(&env)

	fake_home := fmt.tprintf("%s/fake-home", env.root)
	os.make_directory_all(fake_home)
	prev_home := customization_home_override
	customization_home_override = fake_home
	defer { customization_home_override = prev_home }

	ui := Caller{kind = .UI}

	// 1. skill_adopt refuses overwriting an existing Deckhand slug (while dry-run reports conflict=true).
	existing_dir := fmt.tprintf("%s/skills/dup-slug", env.notes)
	os.make_directory_all(existing_dir)
	existing_md := "---\nname: dup-slug\ndescription: Pre-existing locked skill\nversion: 3\ncreated_by: user\nstatus: active\nlocked: true\n---\nOriginal body\n"
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", existing_dir), transmute([]u8)existing_md)

	nat_dup := fmt.tprintf("%s/.agents/skills/dup-slug", fake_home)
	os.make_directory_all(nat_dup)
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", nat_dup), transmute([]u8)string("---\nname: dup-slug\ndescription: Native version\n---\nNew body\n"))

	dry_dup, _ := skill_adopt_apply(Skill_Adopt{source_path = nat_dup}, ui)
	dry_dup_obj := p2b_parse_data(t, dry_dup)
	testing.expect(t, p2b_bool(dry_dup_obj, "conflict"), "dry-run must report conflict=true")
	exec_dup, _ := skill_adopt_apply(Skill_Adopt{source_path = nat_dup, expected_digest = p2b_str(dry_dup_obj, "digest")}, ui)
	testing.expect(t, !exec_dup.ok, "skill_adopt execute must refuse existing Deckhand slug")
	still_md, _, _ := memory_read_text_nofollow(fmt.tprintf("%s/SKILL.md", existing_dir), context.temp_allocator)
	testing.expect_value(t, still_md, existing_md)

	// 2. skill_set_scope refuses partial update on invalid scope & rejects relative/root/flow project paths.
	inv_dir := fmt.tprintf("%s/skills/invalid-scope-skill", env.notes)
	os.make_directory_all(inv_dir)
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", inv_dir), transmute([]u8)string("---\nname: invalid-scope-skill\ndescription: Bad scope\nversion: 1\ncreated_by: user\nstatus: active\nscope_projects: not-an-abs-path\n---\nBody\n"))
	skills_snapshot_reset_for_test()

	part_res, _ := skill_set_scope_apply(Skill_Set_Scope{name = "invalid-scope-skill", harnesses = "pi", expected_version = 1}, ui)
	testing.expect(t, !part_res.ok, "partial update on invalid scope must be refused")

	for bad_proj in ([]string{"my-repo", "/", "[/repo]"}) {
		bad_p, _ := skill_set_scope_apply(Skill_Set_Scope{name = "dup-slug", projects = bad_proj, expected_version = 3}, ui)
		testing.expectf(t, !bad_p.ok, "bad project scope %q must be refused", bad_proj)
	}

	// 3. Skills_Inventory{project_id} with scope_harnesses set returns matches_project = true;
	//    ~/.agents/skills shadowing a Codex-only skill reports harness="codex", pi_native_wins=false;
	//    archived/draft skills emit zero shadows.
	proj_dir := fmt.tprintf("%s/my-proj", env.root)
	os.make_directory_all(proj_dir)
	prev_projs := state.projects
	test_proj := Project{id = 9991, cwd = proj_dir}
	state.projects = make([dynamic]Project, context.temp_allocator)
	append(&state.projects, test_proj)
	defer { state.projects = prev_projs }

	cx_only_dir := fmt.tprintf("%s/skills/agents-shared", env.notes)
	os.make_directory_all(cx_only_dir)
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", cx_only_dir), transmute([]u8)fmt.tprintf("---\nname: agents-shared\ndescription: Codex only\nversion: 1\ncreated_by: user\nstatus: active\nscope_harnesses: codex\nscope_projects: %s\n---\nBody\n", proj_dir))

	draft_dir := fmt.tprintf("%s/skills/draft-shadow", env.notes)
	os.make_directory_all(draft_dir)
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", draft_dir), transmute([]u8)string("---\nname: draft-shadow\ndescription: Draft skill\nversion: 1\ncreated_by: agent\nstatus: draft\n---\nBody\n"))

	for nm in ([]string{"agents-shared", "draft-shadow"}) {
		nd := fmt.tprintf("%s/.agents/skills/%s", fake_home, nm)
		os.make_directory_all(nd)
		_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", nd), transmute([]u8)fmt.tprintf("---\nname: %s\ndescription: Native\n---\nBody\n", nm))
	}
	skills_snapshot_reset_for_test()

	inv_r, _ := skills_inventory_apply(Skills_Inventory{project_id = 9991}, ui)
	inv_o := p2b_parse_data(t, inv_r)
	for dv in inv_o["deckhand_skills"].(json.Array) {
		do_obj := dv.(json.Object)
		nm := p2b_str(do_obj, "name")
		if nm == "agents-shared" {
			testing.expect(t, p2b_bool(do_obj, "matches_project"), "matches_project must be true even when scope_harnesses is set")
			shs := do_obj["shadowed_by"].(json.Array)
			testing.expect_value(t, len(shs), 1)
			sh0 := shs[0].(json.Object)
			testing.expect_value(t, p2b_str(sh0, "harness"), "codex")
			testing.expect(t, !p2b_bool(sh0, "pi_native_wins"), "codex-only skill must report pi_native_wins=false")
		}
		if nm == "draft-shadow" {
			shs := do_obj["shadowed_by"].(json.Array)
			testing.expect_value(t, len(shs), 0)
		}
	}

	// 4. skill_patch_approve refuses when allow_atlas_patches is false.
	no_patch_dir := fmt.tprintf("%s/skills/no-patch-skill", env.notes)
	os.make_directory_all(no_patch_dir)
	np_body := "1. Step one.\n\n## Error Recovery\n- Recover.\n"
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", no_patch_dir), transmute([]u8)fmt.tprintf("---\nname: no-patch-skill\ndescription: User skill\nversion: 1\ncreated_by: user\nstatus: active\n---\n\n%s", np_body))
	skills_snapshot_reset_for_test()

	pa_res := skill_patch_approve("no-patch-skill", "append_step", "Step two.", skill_body_sha256(np_body, context.temp_allocator), "test")
	testing.expect(t, !pa_res.ok, "skill_patch_approve must refuse when allow_atlas_patches is false")
	testing.expect(t, strings.contains(pa_res.error, "does not allow automatic Atlas patches"), pa_res.error)

	// 5. skill_export_dir_atomic skips rewrite (preserving inode & mtime) when content is unchanged.
	_, _ = skills_sync_harnesses()
	exp_md := fmt.tprintf("%s/pi/no-patch-skill/SKILL.md", skills_harness_export_root(context.temp_allocator))
	st1: posix.stat_t
	testing.expect_value(t, posix.lstat(strings.clone_to_cstring(exp_md, context.temp_allocator), &st1), posix.result.OK)
	_, _ = skills_sync_harnesses()
	st2: posix.stat_t
	testing.expect_value(t, posix.lstat(strings.clone_to_cstring(exp_md, context.temp_allocator), &st2), posix.result.OK)
	testing.expect_value(t, st1.st_ino, st2.st_ino)
	testing.expect_value(t, st1.st_mtim.tv_sec, st2.st_mtim.tv_sec)
	testing.expect_value(t, st1.st_mtim.tv_nsec, st2.st_mtim.tv_nsec)
}

@(test)
skills_inventory_emits_scope_models_invalid_and_also_codex :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := ir_env_begin(t, "p3a-inv")
	defer ir_env_end(&env)

	fake_home := fmt.tprintf("%s/home", env.root)
	os.make_directory_all(fake_home)
	old_home := customization_home_override
	customization_home_override = fake_home
	defer customization_home_override = old_home

	// 1. Deckhand skill with scope_models
	m_dir := fmt.tprintf("%s/skills/model-scoped", env.notes)
	os.make_directory_all(m_dir)
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", m_dir), transmute([]u8)string("---\nname: model-scoped\ndescription: Qwen helper\nversion: 1\ncreated_by: user\nstatus: active\nscope_models: qwen\n---\nBody\n"))

	// 2. Deckhand skill with invalid scope frontmatter
	inv_dir := fmt.tprintf("%s/skills/bad-scope", env.notes)
	os.make_directory_all(inv_dir)
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", inv_dir), transmute([]u8)string("---\nname: bad-scope\ndescription: Invalid scope\nversion: 1\ncreated_by: user\nstatus: active\nscope_harnesses: bogus_harness\n---\nBody\n"))

	// 3. Native skills: ~/.agents/skills/* (also_codex=true) vs ~/.pi/agent/skills/* (also_codex=false)
	ag_dir := fmt.tprintf("%s/.agents/skills/shared-agents-sk", fake_home)
	os.make_directory_all(ag_dir)
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", ag_dir), transmute([]u8)string("---\nname: shared-agents-sk\ndescription: Shared pi+codex\n---\nBody\n"))

	pi_dir := fmt.tprintf("%s/.pi/agent/skills/pi-only-native", fake_home)
	os.make_directory_all(pi_dir)
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", pi_dir), transmute([]u8)string("---\nname: pi-only-native\ndescription: Pi native\n---\nBody\n"))

	skills_snapshot_reset_for_test()
	ui := Caller{kind = .UI}
	r, _ := skills_inventory_apply(Skills_Inventory{}, ui)
	obj := p2b_parse_data(t, r)

	saw_model, saw_invalid := false, false
	for dv in obj["deckhand_skills"].(json.Array) {
		o := dv.(json.Object)
		nm := p2b_str(o, "name")
		if nm == "model-scoped" {
			saw_model = true
			ms := o["scope_models"].(json.Array)
			testing.expect_value(t, len(ms), 1)
			testing.expect_value(t, string(ms[0].(json.String)), "qwen")
			testing.expect(t, !p2b_bool(o, "scope_invalid"), "valid scope must emit scope_invalid=false")
		}
		if nm == "bad-scope" {
			saw_invalid = true
			testing.expect(t, p2b_bool(o, "scope_invalid"), "invalid scope must emit scope_invalid=true")
		}
	}
	testing.expect(t, saw_model, "model-scoped skill present in inventory")
	testing.expect(t, saw_invalid, "bad-scope skill present in inventory")

	saw_agents, saw_pi := false, false
	for nv in obj["native_skills"].(json.Array) {
		o := nv.(json.Object)
		nm := p2b_str(o, "name")
		if nm == "shared-agents-sk" {
			saw_agents = true
			testing.expect(t, p2b_bool(o, "also_codex"), "~/.agents/skills/* must emit also_codex=true")
		}
		if nm == "pi-only-native" {
			saw_pi = true
			testing.expect(t, !p2b_bool(o, "also_codex"), "~/.pi/agent/skills/* must emit also_codex=false")
		}
	}
	testing.expect(t, saw_agents, "shared-agents-sk present in native_skills")
	testing.expect(t, saw_pi, "pi-only-native present in native_skills")
}

@(test)
skills_inventory_native_dedup_json_pinned :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)

	env := ir_env_begin(t, "inv-dedup")
	defer ir_env_end(&env)

	fake_home := fmt.tprintf("%s/home", env.root)
	os.make_directory_all(fake_home)
	old_home := customization_home_override
	customization_home_override = fake_home
	defer customization_home_override = old_home

	// 1. Multi-file native skill in ~/.agents/skills/multi-tool
	ag_dir := fmt.tprintf("%s/.agents/skills/multi-tool", fake_home)
	os.make_directory_all(fmt.tprintf("%s/scripts", ag_dir))
	os.make_directory_all(fmt.tprintf("%s/templates", ag_dir))
	os.make_directory_all(fmt.tprintf("%s/references", ag_dir))
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", ag_dir), transmute([]u8)string("---\nname: multi-tool\ndescription: Multi-file native skill\n---\nBody\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/scripts/run.sh", ag_dir), transmute([]u8)string("#!/bin/sh\necho ok\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/templates/prompt.md", ag_dir), transmute([]u8)string("Template content\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/references/notes.txt", ag_dir), transmute([]u8)string("Reference notes\n"))

	// Symlink in ~/.pi/agent/skills/multi-tool and ~/.claude/skills/multi-tool -> ~/.agents/skills/multi-tool
	pi_root := fmt.tprintf("%s/.pi/agent/skills", fake_home)
	cl_root := fmt.tprintf("%s/.claude/skills", fake_home)
	os.make_directory_all(pi_root)
	os.make_directory_all(cl_root)
	testing.expect(t, posix.symlink(
		strings.clone_to_cstring(ag_dir, context.temp_allocator),
		strings.clone_to_cstring(fmt.tprintf("%s/multi-tool", pi_root), context.temp_allocator),
	) == .OK, "pi symlink created")
	testing.expect(t, posix.symlink(
		strings.clone_to_cstring(ag_dir, context.temp_allocator),
		strings.clone_to_cstring(fmt.tprintf("%s/multi-tool", cl_root), context.temp_allocator),
	) == .OK, "claude symlink created")

	// 2. Native skill with a credential asset file (must be refused identically to skill_scan_assets)
	cred_dir := fmt.tprintf("%s/bad-cred-sk", pi_root)
	os.make_directory_all(cred_dir)
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", cred_dir), transmute([]u8)string("---\nname: bad-cred-sk\ndescription: Has secret\n---\nBody\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/.env", cred_dir), transmute([]u8)string("API_KEY=nope\n"))

	// 3. Native skill with a symlink asset inside (must be refused identically to skill_scan_assets)
	sym_dir := fmt.tprintf("%s/bad-sym-sk", pi_root)
	os.make_directory_all(fmt.tprintf("%s/scripts", sym_dir))
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", sym_dir), transmute([]u8)string("---\nname: bad-sym-sk\ndescription: Has symlink asset\n---\nBody\n"))
	_ = posix.symlink(
		strings.clone_to_cstring(fmt.tprintf("%s/scripts/run.sh", ag_dir), context.temp_allocator),
		strings.clone_to_cstring(fmt.tprintf("%s/scripts/link.sh", sym_dir), context.temp_allocator),
	)

	skills_snapshot_reset_for_test()
	ui := Caller{kind = .UI}
	r, _ := skills_inventory_apply(Skills_Inventory{}, ui)
	testing.expectf(t, r.ok, "skills_inventory failed: %s", r.error)

	// The reply for one multi-file skill reached through three roots, plus two skills whose assets are refused
	// (a credential-named asset, a symlinked asset): pinned so a change to discovery or dedup shows here.
	expected_json := `{"deckhand_skills":[],"native_skills":[{"name":"bad-cred-sk","description":"Has secret","harness":"pi","also_codex":false,"account":"default","source_path":"<HOME>/.pi/agent/skills/bad-cred-sk","is_symlink":false,"has_symlink_ancestor":false,"can_archive":true,"can_remove":true,"file_count":0,"asset_files":[],"linked_paths":[],"already_in_deckhand":false},{"name":"bad-sym-sk","description":"Has symlink asset","harness":"pi","also_codex":false,"account":"default","source_path":"<HOME>/.pi/agent/skills/bad-sym-sk","is_symlink":false,"has_symlink_ancestor":false,"can_archive":true,"can_remove":true,"file_count":0,"asset_files":[],"linked_paths":[],"already_in_deckhand":false},{"name":"multi-tool","description":"Multi-file native skill","harness":"pi","also_codex":true,"account":"default","source_path":"<HOME>/.agents/skills/multi-tool","is_symlink":false,"has_symlink_ancestor":false,"can_archive":true,"can_remove":true,"file_count":3,"asset_files":["references/notes.txt","scripts/run.sh","templates/prompt.md"],"linked_paths":["<HOME>/.pi/agent/skills/multi-tool","<HOME>/.claude/skills/multi-tool"],"already_in_deckhand":false}]}`
	norm, _ := strings.replace_all(r.data, fake_home, "<HOME>", context.temp_allocator)
	testing.expect_value(t, norm, expected_json)
}

@(test)
skills_inventory_native_names_not_over_refused :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)

	env := ir_env_begin(t, "inv-names")
	defer ir_env_end(&env)

	fake_home := fmt.tprintf("%s/home", env.root)
	os.make_directory_all(fake_home)
	old_home := customization_home_override
	customization_home_override = fake_home
	defer customization_home_override = old_home

	names := [4]string{"token-counter", "secret-scanner", "credential-rotation", "id_tools"}
	roots := [3]struct{ dir, harness, account: string }{
		{fmt.tprintf("%s/.agents/skills", fake_home), "pi", "default"},
		{fmt.tprintf("%s/.claude/skills", fake_home), "claude", "default"},
		{fmt.tprintf("%s/.github/skills", env.proj_dir), "copilot", "demo"},
	}

	for rt in roots {
		for nm in names {
			sdir := fmt.tprintf("%s/%s", rt.dir, nm)
			os.make_directory_all(sdir)
			_ = os.write_entire_file(
				fmt.tprintf("%s/SKILL.md", sdir),
				transmute([]u8)fmt.tprintf("---\nname: %s\ndescription: Skill %s\n---\nBody\n", nm, nm),
			)
		}
	}

	skills_snapshot_reset_for_test()
	r, _ := skills_inventory_apply(Skills_Inventory{}, Caller{kind = .UI})
	obj := p2b_parse_data(t, r)
	arr, ok := obj["native_skills"].(json.Array)
	testing.expect(t, ok, "native_skills array present")

	found := make(map[string]bool, 16, context.temp_allocator)
	for it in arr {
		o, ook := it.(json.Object)
		if !ook do continue
		key := fmt.tprintf("%s|%s|%s|%s", p2b_str(o, "harness"), p2b_str(o, "account"), p2b_str(o, "name"), p2b_str(o, "source_path"))
		found[key] = true
	}

	for rt in roots {
		for nm in names {
			want := fmt.tprintf("%s|%s|%s|%s/%s", rt.harness, rt.account, nm, rt.dir, nm)
			testing.expectf(t, found[want], "expected normal skill %s to be listed", want)
		}
	}
}

@(test)
skills_inventory_native_refusals_and_unreadable_asset :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)

	env := ir_env_begin(t, "inv-refusals")
	defer ir_env_end(&env)

	fake_home := fmt.tprintf("%s/home", env.root)
	ag_root := fmt.tprintf("%s/.agents/skills", fake_home)
	os.make_directory_all(ag_root)
	old_home := customization_home_override
	customization_home_override = fake_home
	defer customization_home_override = old_home

	// 2(a): skill folder directly holding .claude.json
	dir_2a := fmt.tprintf("%s/refuse-2a", ag_root)
	os.make_directory_all(dir_2a)
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", dir_2a), transmute([]u8)string("---\nname: refuse-2a\ndescription: 2a\n---\nBody\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/.claude.json", dir_2a), transmute([]u8)string(`{"oauthAccount":{}}`))
	_ = os.write_entire_file(fmt.tprintf("%s/leak_2a.txt", dir_2a), transmute([]u8)string("secret\n"))

	// 2(b): skill folder holding antigravity-cli/installation_id + conversations/x.pb
	dir_2b := fmt.tprintf("%s/refuse-2b", ag_root)
	os.make_directory_all(fmt.tprintf("%s/antigravity-cli/conversations", dir_2b))
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", dir_2b), transmute([]u8)string("---\nname: refuse-2b\ndescription: 2b\n---\nBody\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/antigravity-cli/installation_id", dir_2b), transmute([]u8)string("id-123\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/antigravity-cli/conversations/x.pb", dir_2b), transmute([]u8)string("conv\n"))

	// 2(c): marks directly in a skills folder reached by symlink (e.g. /r/skills/.claude.json)
	ext_skills := fmt.tprintf("%s/r/skills", env.root)
	ext_2c := fmt.tprintf("%s/refuse-2c", ext_skills)
	os.make_directory_all(ext_2c)
	_ = os.write_entire_file(fmt.tprintf("%s/.claude.json", ext_skills), transmute([]u8)string(`{"oauthAccount":{}}`))
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", ext_2c), transmute([]u8)string("---\nname: refuse-2c\ndescription: 2c\n---\nBody\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/leak_2c.txt", ext_2c), transmute([]u8)string("secret\n"))
	testing.expect(t, posix.symlink(
		strings.clone_to_cstring(ext_2c, context.temp_allocator),
		strings.clone_to_cstring(fmt.tprintf("%s/refuse-2c", ag_root), context.temp_allocator),
	) == .OK, "2c symlink created")

	// 2(d): registered Claude account folder that is itself a skill folder
	dir_2d := fmt.tprintf("%s/refuse-2d", ag_root)
	os.make_directory_all(dir_2d)
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", dir_2d), transmute([]u8)string("---\nname: refuse-2d\ndescription: 2d\n---\nBody\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/leak_2d.txt", dir_2d), transmute([]u8)string("secret\n"))
	state.settings.claude_accounts = make([dynamic]Claude_Account_Setting, 0, 1, runtime.heap_allocator())
	defer {
		delete(state.settings.claude_accounts)
		claude_accounts_gen += 1 // the cached account list is of this test's settings
	}
	append(&state.settings.claude_accounts, Claude_Account_Setting{label = "work", dir = dir_2d})
	claude_accounts_gen += 1

	// Symlink SKILL.md -> credential file
	secret_box := fmt.tprintf("%s/secret-box", env.root)
	os.make_directory_all(secret_box)
	cred_file := fmt.tprintf("%s/.claude.json", secret_box)
	_ = os.write_entire_file(cred_file, transmute([]u8)string("---\nname: refuse-sym-md\ndescription: leaked\n---\nBody\n"))
	dir_sym_md := fmt.tprintf("%s/refuse-sym-md", ag_root)
	os.make_directory_all(dir_sym_md)
	_ = os.write_entire_file(fmt.tprintf("%s/leak_sym_md.txt", dir_sym_md), transmute([]u8)string("secret\n"))
	testing.expect(t, posix.symlink(
		strings.clone_to_cstring(cred_file, context.temp_allocator),
		strings.clone_to_cstring(fmt.tprintf("%s/SKILL.md", dir_sym_md), context.temp_allocator),
	) == .OK, "sym-md symlink created")

	// Symlink skill folder -> inside a credential folder
	cred_acct := fmt.tprintf("%s/cred-acct", env.root)
	cred_nested := fmt.tprintf("%s/nested-skill", cred_acct)
	os.make_directory_all(cred_nested)
	_ = os.write_entire_file(fmt.tprintf("%s/.claude.json", cred_acct), transmute([]u8)string(`{"oauthAccount":{}}`))
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", cred_nested), transmute([]u8)string("---\nname: refuse-sym-cred\ndescription: cred\n---\nBody\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/leak_sym_cred.txt", cred_nested), transmute([]u8)string("secret\n"))
	testing.expect(t, posix.symlink(
		strings.clone_to_cstring(cred_nested, context.temp_allocator),
		strings.clone_to_cstring(fmt.tprintf("%s/refuse-sym-cred", ag_root), context.temp_allocator),
	) == .OK, "sym-cred symlink created")

	// Symlink skill folder -> inside an agy profile
	agy_nested := fmt.tprintf("%s/antigravity/profiles/p1/nested-skill", env.data_root)
	os.make_directory_all(agy_nested)
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", agy_nested), transmute([]u8)string("---\nname: refuse-sym-agy\ndescription: agy\n---\nBody\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/leak_sym_agy.txt", agy_nested), transmute([]u8)string("secret\n"))
	testing.expect(t, posix.symlink(
		strings.clone_to_cstring(agy_nested, context.temp_allocator),
		strings.clone_to_cstring(fmt.tprintf("%s/refuse-sym-agy", ag_root), context.temp_allocator),
	) == .OK, "sym-agy symlink created")

	// Item 4: mode-000 asset inside a skill must fail the asset walk identically to main (file_count=0, asset_files=[])
	dir_unreadable := fmt.tprintf("%s/unreadable-asset", ag_root)
	os.make_directory_all(fmt.tprintf("%s/scripts", dir_unreadable))
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", dir_unreadable), transmute([]u8)string("---\nname: unreadable-asset\ndescription: Unreadable asset\n---\nBody\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/scripts/ok.sh", dir_unreadable), transmute([]u8)string("#!/bin/sh\necho ok\n"))
	locked_asset := fmt.tprintf("%s/scripts/locked.txt", dir_unreadable)
	_ = os.write_entire_file(locked_asset, transmute([]u8)string("cannot read\n"))
	c_locked := strings.clone_to_cstring(locked_asset, runtime.heap_allocator())
	defer delete(c_locked, runtime.heap_allocator())
	testing.expect(t, posix.chmod(c_locked, {}) == .OK, "chmod 0000 on asset")
	defer posix.chmod(c_locked, {.IRUSR, .IWUSR})

	// Clean control skill
	dir_ok := fmt.tprintf("%s/clean-control", ag_root)
	os.make_directory_all(fmt.tprintf("%s/scripts", dir_ok))
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", dir_ok), transmute([]u8)string("---\nname: clean-control\ndescription: Clean\n---\nBody\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/scripts/ok.sh", dir_ok), transmute([]u8)string("#!/bin/sh\necho ok\n"))

	skills_snapshot_reset_for_test()
	r, _ := skills_inventory_apply(Skills_Inventory{}, Caller{kind = .UI})
	obj := p2b_parse_data(t, r)

	// None of the refused layouts or any file name inside them may appear anywhere in the reply.
	forbidden := [?]string{
		"refuse-2a", "leak_2a.txt",
		"refuse-2b", "installation_id", "x.pb",
		"refuse-2c", "leak_2c.txt",
		"refuse-2d", "leak_2d.txt",
		"refuse-sym-md", "leak_sym_md.txt",
		"refuse-sym-cred", "leak_sym_cred.txt",
		"refuse-sym-agy", "leak_sym_agy.txt",
	}
	for bad in forbidden {
		testing.expectf(t, !strings.contains(r.data, bad), "refused item/file %q leaked into inventory reply", bad)
	}

	arr, ok := obj["native_skills"].(json.Array)
	testing.expect(t, ok, "native_skills array present")
	saw_clean := false
	saw_unreadable := false
	for it in arr {
		o, ook := it.(json.Object)
		if !ook do continue
		nm := p2b_str(o, "name")
		if nm == "clean-control" {
			saw_clean = true
			testing.expect_value(t, p2b_int(o, "file_count"), 1)
		} else if nm == "unreadable-asset" {
			saw_unreadable = true
			if posix.geteuid() != 0 {
				testing.expect_value(t, p2b_int(o, "file_count"), 0)
				af, af_ok := o["asset_files"].(json.Array)
				testing.expect(t, af_ok && len(af) == 0, "mode-000 asset must yield empty asset_files like main")
			}
		}
	}
	testing.expect(t, saw_clean, "clean-control listed")
	testing.expect(t, saw_unreadable, "unreadable-asset skill listed")
}

@(test)
skills_inventory_and_skill_list_project_tab_session_scope :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)

	env := ir_env_begin(t, "inv-sess-scope")
	defer ir_env_end(&env)
	defer scope_canonical_project_cache_reset()

	fake_home := fmt.tprintf("%s/home", env.root)
	os.make_directory_all(fake_home)
	old_home := customization_home_override
	customization_home_override = fake_home
	defer customization_home_override = old_home

	real_root := strings.trim_right(fs_real(env.root), "/")
	if real_root == "" do real_root = strings.trim_right(env.root, "/")

	// Projects A, B, and a linked git worktree of A.
	repo_a := fmt.tprintf("%s/proj-a", real_root)
	wt_a := fmt.tprintf("%s/proj-a-worktrees/feat-x", real_root)
	wt_a_gitdir := fmt.tprintf("%s/.git/worktrees/feat-x", repo_a)
	repo_b := fmt.tprintf("%s/proj-b-secret", real_root)

	os.make_directory_all(wt_a_gitdir)
	os.make_directory_all(wt_a)
	os.make_directory_all(fmt.tprintf("%s/.git", repo_b))
	_ = os.write_entire_file(fmt.tprintf("%s/.git", wt_a), transmute([]u8)fmt.tprintf("gitdir: %s\n", wt_a_gitdir))
	_ = os.write_entire_file(fmt.tprintf("%s/commondir", wt_a_gitdir), transmute([]u8)string("../..\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/gitdir", wt_a_gitdir), transmute([]u8)fmt.tprintf("%s/.git\n", wt_a))

	canon_a := skills_canonical_cwd(repo_a, context.temp_allocator)

	// Register projects A (101), B (102), and worktree of A (103).
	clear(&state.projects)
	append(&state.projects, Project{id = 101, name = "proj-a", cwd = repo_a})
	append(&state.projects, Project{id = 102, name = "proj-b", cwd = repo_b})
	append(&state.projects, Project{id = 103, name = "proj-a-wt", cwd = wt_a})

	// Seed Deckhand skills covering every scope/status combination.
	write_dh_skill :: proc(notes, slug, fm_extra: string) {
		sdir := fmt.tprintf("%s/skills/%s", notes, slug)
		os.make_directory_all(sdir)
		raw := fmt.tprintf("---\nname: %s\ndescription: Skill %s\nversion: 1\n%s---\n\n1. Run `true` and verify exit 0.\n", slug, slug, fm_extra)
		_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", sdir), transmute([]u8)raw)
	}
	write_dh_skill(env.notes, "global-active", "created_by: user\nstatus: active\n")
	write_dh_skill(env.notes, "a-only-active", fmt.tprintf("created_by: user\nstatus: active\nscope_projects: %s\n", repo_a))
	write_dh_skill(env.notes, "b-only-active", fmt.tprintf("created_by: user\nstatus: active\nscope_projects: %s\n", repo_b))
	write_dh_skill(env.notes, "ab-shared-active", fmt.tprintf("created_by: user\nstatus: active\nscope_projects: %s, %s\n", repo_a, repo_b))
	write_dh_skill(env.notes, "a-only-draft", fmt.tprintf("created_by: agent\nstatus: draft\nscope_projects: %s\n", repo_a))
	write_dh_skill(env.notes, "b-only-draft", fmt.tprintf("created_by: agent\nstatus: draft\nscope_projects: %s\n", repo_b))
	write_dh_skill(env.notes, "a-only-stale", fmt.tprintf("created_by: agent\nstatus: stale\nscope_projects: %s\n", repo_a))
	write_dh_skill(env.notes, "global-archived", "created_by: user\nstatus: archived\n")
	write_dh_skill(env.notes, "claude-only-active", "created_by: user\nstatus: active\nscope_harnesses: claude\n")
	write_dh_skill(env.notes, "agy-only-active", "created_by: user\nstatus: active\nscope_harnesses: agy\n")
	write_dh_skill(env.notes, "invalid-scope-active", "created_by: user\nstatus: active\nscope_harnesses: bogus_harness\n")
	write_dh_skill(env.notes, "haiku-only-active", "created_by: user\nstatus: active\nscope_models: haiku\n")

	// Seed native skills across pi, ~/.agents/skills, claude, agy, repo_a/.github/skills, repo_b/.github/skills.
	write_native :: proc(root, slug: string) -> string {
		sdir := fmt.tprintf("%s/%s", root, slug)
		os.make_directory_all(sdir)
		_ = os.write_entire_file(
			fmt.tprintf("%s/SKILL.md", sdir),
			transmute([]u8)fmt.tprintf("---\nname: %s\ndescription: Native %s\n---\nBody\n", slug, slug),
		)
		return sdir
	}
	pi_skills := fmt.tprintf("%s/.pi/agent/skills", fake_home)
	agents_skills := fmt.tprintf("%s/.agents/skills", fake_home)
	claude_skills := fmt.tprintf("%s/.claude/skills", fake_home)
	agy_skills := fmt.tprintf("%s/.gemini/antigravity/skills", fake_home)
	b_gh_skills := fmt.tprintf("%s/.github/skills", repo_b)
	a_gh_skills := fmt.tprintf("%s/.github/skills", repo_a)

	_ = write_native(pi_skills, "pi-native")
	// Native pi skill whose slug matches an out-of-scope B-only Deckhand skill (already_in_deckhand must not leak B).
	_ = write_native(pi_skills, "b-only-active")
	// Shared ~/.agents/skills item symlinked into both pi and claude (linked_paths must not leak .claude to pi).
	shared_dir := write_native(agents_skills, "agents-shared")
	os.make_directory_all(pi_skills)
	os.make_directory_all(claude_skills)
	testing.expect(t, posix.symlink(
		strings.clone_to_cstring(shared_dir, context.temp_allocator),
		strings.clone_to_cstring(fmt.tprintf("%s/agents-shared", pi_skills), context.temp_allocator),
	) == .OK, "pi symlink to agents-shared")
	testing.expect(t, posix.symlink(
		strings.clone_to_cstring(shared_dir, context.temp_allocator),
		strings.clone_to_cstring(fmt.tprintf("%s/agents-shared", claude_skills), context.temp_allocator),
	) == .OK, "claude symlink to agents-shared")
	// Native shadow of global-active in ~/.agents/skills and ~/.claude/skills, plus draft shadow check.
	_ = write_native(agents_skills, "global-active")
	_ = write_native(claude_skills, "global-active")
	_ = write_native(pi_skills, "a-only-draft")
	// Native agy skill under ~/.gemini/antigravity/skills (and a profile skill that must NEVER be read).
	_ = write_native(agy_skills, "agy-native")
	_ = write_native(fmt.tprintf("%s/antigravity/profiles/default/skills", env.data_root), "agy-profile-secret")
	// Out-of-scope native skills: claude-only and B/A copilot project skills.
	_ = write_native(claude_skills, "claude-native")
	_ = write_native(b_gh_skills, "b-copilot-native")
	_ = write_native(a_gh_skills, "a-copilot-native")

	// Set up Home session and project sessions/tabs.
	home_tabs := make([dynamic]Tab, 0, 1, runtime.heap_allocator())
	append(&home_tabs, Tab{id = 900, kind = Pi_Tab{}})
	state.home = 90
	defer delete(home_tabs)

	tabs_a_pi := make([dynamic]Tab, 0, 6, runtime.heap_allocator())
	append(&tabs_a_pi, Tab{id = 701, kind = Pi_Tab{model = "anthropic/claude-sonnet-4-5"}})
	append(&tabs_a_pi, Tab{id = 702, kind = Pi_Tab{model = "anthropic/claude-haiku-4-5:medium"}})
	append(&tabs_a_pi, Tab{id = 703, kind = Pi_Tab{model = ""}})
	append(&tabs_a_pi, Tab{id = 707, kind = Pi_Tab{model = "antigravity/gemini-2.5-pro"}})
	append(&tabs_a_pi, Tab{id = 708, kind = Pi_Tab{model = "antigravity-work/gemini-2.5-pro:high"}})
	append(&tabs_a_pi, Tab{id = 709, kind = Pi_Tab{model = "claude-bridge/claude-sonnet-4-5"}})
	defer delete(tabs_a_pi)

	tabs_wt_a := make([dynamic]Tab, 0, 1, runtime.heap_allocator())
	append(&tabs_wt_a, Tab{id = 704, kind = Pi_Tab{model = "anthropic/claude-sonnet-4-5"}})
	defer delete(tabs_wt_a)

	tabs_a_cl := make([dynamic]Tab, 0, 2, runtime.heap_allocator())
	append(&tabs_a_cl, Tab{id = 705, kind = Claude_Tab{harness = .Claude}})
	append(&tabs_a_cl, Tab{id = 706, kind = Claude_Tab{harness = .Copilot}})
	defer delete(tabs_a_cl)

	state.open_sessions = make([dynamic]Open_Session, 0, 4, runtime.heap_allocator())
	defer delete(state.open_sessions)
	append(&state.open_sessions, Open_Session{id = 90, home = true, agent = .Pi, tabs = home_tabs})
	append(&state.open_sessions, Open_Session{id = 201, project_id = 101, cwd = repo_a, agent = .Pi, tabs = tabs_a_pi})
	append(&state.open_sessions, Open_Session{id = 202, project_id = 103, cwd = wt_a, agent = .Pi, tabs = tabs_wt_a})
	append(&state.open_sessions, Open_Session{id = 203, project_id = 101, cwd = repo_a, agent = .Claude, tabs = tabs_a_cl})

	skills_snapshot_reset_for_test()

	// Helper: collect names from a JSON array of objects with "name".
	collect_names :: proc(arr: json.Array) -> [dynamic]string {
		out := make([dynamic]string, 0, len(arr), context.temp_allocator)
		for it in arr {
			if o, ok := it.(json.Object); ok {
				append(&out, p2b_str(o, "name"))
			}
		}
		return out
	}
	has_name :: proc(list: []string, want: string) -> bool {
		for s in list do if s == want do return true
		return false
	}

	ui := Caller{kind = .UI}
	ctl := Caller{kind = .Control, tab_id = 900}
	home_panel := Caller{kind = .Panel, tab_id = 900}
	tab_a_sonnet := Caller{kind = .Panel, tab_id = 701}
	tab_a_haiku := Caller{kind = .Panel, tab_id = 702}
	tab_a_nomodel := Caller{kind = .Panel, tab_id = 703}
	tab_wt_a := Caller{kind = .Panel, tab_id = 704}
	tab_a_claude := Caller{kind = .Panel, tab_id = 705, claude = true}
	tab_a_copilot := Caller{kind = .Panel, tab_id = 706, claude = true}
	tab_a_agy := Caller{kind = .Panel, tab_id = 707}
	tab_a_agy_work := Caller{kind = .Panel, tab_id = 708}
	tab_a_bridge := Caller{kind = .Panel, tab_id = 709}

	// ---- 1. Project A pi tab (sonnet): scoped skills_inventory (includes receivable draft & stale, redacts B from shared scope_projects) ----
	r_a, _ := skills_inventory_apply(Skills_Inventory{}, tab_a_sonnet)
	o_a := p2b_parse_data(t, r_a)
	testing.expect_value(t, p2b_str(o_a, "scope"), "session")
	testing.expect_value(t, p2b_str(o_a, "project"), canon_a)
	testing.expect_value(t, p2b_str(o_a, "harness"), "pi")
	_, has_via_plain := o_a["via"]
	testing.expect(t, !has_via_plain, "plain pi tab must omit via")

	dh_a := o_a["deckhand_skills"].(json.Array)
	dh_a_names := collect_names(dh_a)
	testing.expect_value(t, len(dh_a_names), 5)
	for want in ([?]string{"global-active", "a-only-active", "ab-shared-active", "a-only-draft", "a-only-stale"}) {
		testing.expectf(t, has_name(dh_a_names[:], want), "pi session inventory must include receivable skill %q", want)
	}
	for dv in dh_a {
		do_obj := dv.(json.Object)
		nm := p2b_str(do_obj, "name")
		testing.expect(t, p2b_bool(do_obj, "matches_project"), "matches_project must be emitted and true for every returned skill")
		if nm == "global-active" {
			shs := do_obj["shadowed_by"].(json.Array)
			testing.expect_value(t, len(shs), 1)
			if len(shs) == 1 {
				sh0 := shs[0].(json.Object)
				testing.expect_value(t, p2b_str(sh0, "harness"), "pi")
				testing.expect(t, p2b_bool(sh0, "pi_native_wins"), "pi shadow must set pi_native_wins=true")
				testing.expect(t, !strings.contains(p2b_str(sh0, "source_path"), ".claude"), "shadowed_by must not leak claude path")
			}
		}
		if nm == "a-only-draft" {
			testing.expect_value(t, p2b_str(do_obj, "status"), "draft")
			testing.expect_value(t, len(do_obj["shadowed_by"].(json.Array)), 0)
		}
		if nm == "a-only-stale" {
			testing.expect_value(t, p2b_str(do_obj, "status"), "stale")
		}
		if nm == "ab-shared-active" {
			sps := do_obj["scope_projects"].(json.Array)
			testing.expect_value(t, len(sps), 1)
			if len(sps) == 1 {
				testing.expect_value(t, string(sps[0].(json.String)), repo_a)
			}
			testing.expect_value(t, p2b_int(do_obj, "scope_projects_other"), 1)
		}
		if nm == "a-only-active" {
			_, has_other := do_obj["scope_projects_other"]
			testing.expect(t, !has_other, "skill with no withheld scope_projects must omit scope_projects_other")
		}
	}

	// Verify memory_recall_apply returns the same in-scope draft and excludes out-of-scope draft / archived.
	prev_recall_en := state.settings.prompt_recall_enabled
	state.settings.prompt_recall_enabled = true
	defer { state.settings.prompt_recall_enabled = prev_recall_en }
	r_rec_a, _ := memory_recall_apply(Memory_Recall{prompt = "Skill a-only-draft", limit = 5}, tab_a_sonnet)
	testing.expect(t, strings.contains(p2b_str(p2b_parse_data(t, r_rec_a), "context"), "a-only-draft"), "recall delivers in-scope draft a-only-draft")
	r_rec_b, _ := memory_recall_apply(Memory_Recall{prompt = "Skill b-only-draft", limit = 5}, tab_a_sonnet)
	testing.expect(t, !strings.contains(p2b_str(p2b_parse_data(t, r_rec_b), "context"), "b-only-draft"), "recall must not deliver out-of-scope draft b-only-draft")
	r_rec_arch, _ := memory_recall_apply(Memory_Recall{prompt = "Skill global-archived", limit = 5}, tab_a_sonnet)
	testing.expect(t, !strings.contains(p2b_str(p2b_parse_data(t, r_rec_arch), "context"), "global-archived"), "recall must not deliver archived skill")

	nat_a := o_a["native_skills"].(json.Array)
	nat_a_names := collect_names(nat_a)
	testing.expect_value(t, len(nat_a_names), 5)
	for want in ([?]string{"a-only-draft", "agents-shared", "b-only-active", "global-active", "pi-native"}) {
		testing.expectf(t, has_name(nat_a_names[:], want), "expected pi/agents native skill %q", want)
	}
	for nv in nat_a {
		no := nv.(json.Object)
		nm := p2b_str(no, "name")
		if nm == "agents-shared" {
			lps := no["linked_paths"].(json.Array)
			testing.expect_value(t, len(lps), 1)
			if len(lps) == 1 {
				lp0 := string(lps[0].(json.String))
				testing.expect(t, strings.contains(lp0, ".pi/agent/skills/agents-shared"), lp0)
				testing.expect(t, !strings.contains(lp0, ".claude"), "linked_paths must not leak .claude")
			}
		}
		if nm == "b-only-active" {
			testing.expect(t, !p2b_bool(no, "already_in_deckhand"), "already_in_deckhand must not leak out-of-scope B-only Deckhand skill")
		}
		if nm == "a-only-draft" {
			testing.expect(t, p2b_bool(no, "already_in_deckhand"), "in-scope draft visible in inventory marks already_in_deckhand=true")
		}
	}

	// No string from project B's path, Claude's root, agy root, or filtered-out skills may appear anywhere in the reply.
	for bad in ([?]string{
		repo_b, ".claude", "claude-native", "claude-only-active",
		".gemini", "agy-native", "agy-only-active", "agy-profile-secret",
		"b-only-draft", "global-archived", "invalid-scope-active", "haiku-only-active",
		"b-copilot-native", "a-copilot-native",
	}) {
		testing.expectf(t, !strings.contains(r_a.data, bad), "filtered-out string %q leaked into pi project-tab inventory reply", bad)
	}

	// ---- 2. Model scoping on pi tab: haiku includes haiku-only-active; empty model & claude-bridge behave as plain pi ----
	r_haiku, _ := skills_inventory_apply(Skills_Inventory{}, tab_a_haiku)
	dh_haiku := collect_names(p2b_parse_data(t, r_haiku)["deckhand_skills"].(json.Array))
	testing.expect_value(t, len(dh_haiku), 6)
	testing.expect(t, has_name(dh_haiku[:], "haiku-only-active"), "haiku tab must see haiku-only-active")

	r_nomodel, _ := skills_inventory_apply(Skills_Inventory{}, tab_a_nomodel)
	o_nomodel := p2b_parse_data(t, r_nomodel)
	_, has_via_nomodel := o_nomodel["via"]
	testing.expect(t, !has_via_nomodel, "empty-model pi tab must omit via")
	dh_nomodel := collect_names(o_nomodel["deckhand_skills"].(json.Array))
	testing.expect_value(t, len(dh_nomodel), 5)
	testing.expect(t, !has_name(dh_nomodel[:], "haiku-only-active"), "empty-model tab fails closed on model-scoped skill")
	testing.expect(t, !has_name(dh_nomodel[:], "agy-only-active"), "empty-model pi tab behaves as plain pi")

	r_bridge, _ := skills_inventory_apply(Skills_Inventory{}, tab_a_bridge)
	o_bridge := p2b_parse_data(t, r_bridge)
	_, has_via_bridge := o_bridge["via"]
	testing.expect(t, !has_via_bridge, "claude-bridge pi tab must omit via")
	testing.expect(t, !strings.contains(r_bridge.data, "claude-native"), "claude-bridge pi tab does not list claude native skills")

	// ---- 2b. pi tab on antigravity/* and antigravity-<name>/* models: via="agy", sees agy Deckhand + native skills ----
	for agy_caller in ([?]Caller{tab_a_agy, tab_a_agy_work}) {
		r_ag, _ := skills_inventory_apply(Skills_Inventory{}, agy_caller)
		o_ag := p2b_parse_data(t, r_ag)
		testing.expect_value(t, p2b_str(o_ag, "scope"), "session")
		testing.expect_value(t, p2b_str(o_ag, "project"), canon_a)
		testing.expect_value(t, p2b_str(o_ag, "harness"), "pi")
		testing.expect_value(t, p2b_str(o_ag, "via"), "agy")
		dh_ag := collect_names(o_ag["deckhand_skills"].(json.Array))
		testing.expect_value(t, len(dh_ag), 6)
		testing.expect(t, has_name(dh_ag[:], "agy-only-active"), "antigravity pi tab must see agy-only-active")
		testing.expect(t, has_name(dh_ag[:], "a-only-active"), "antigravity pi tab must still see pi/global skills")
		nat_ag := collect_names(o_ag["native_skills"].(json.Array))
		testing.expect(t, has_name(nat_ag[:], "agy-native"), "antigravity pi tab must see ~/.gemini/antigravity/skills native")
		testing.expect(t, has_name(nat_ag[:], "pi-native"), "antigravity pi tab must still see pi native")
		testing.expect(t, has_name(nat_ag[:], "agents-shared"), "antigravity pi tab must still see ~/.agents/skills native")
		for bad in ([?]string{repo_b, ".claude", "claude-native", "claude-only-active", "agy-profile-secret", "b-copilot-native", "a-copilot-native"}) {
			testing.expectf(t, !strings.contains(r_ag.data, bad), "antigravity pi tab leaked %q", bad)
		}
		// skill_list also carries via="agy" and includes agy-only-active.
		r_ls_ag, _ := skill_list_apply(Skill_List{}, agy_caller)
		o_ls_ag := p2b_parse_data(t, r_ls_ag)
		testing.expect_value(t, p2b_str(o_ls_ag, "harness"), "pi")
		testing.expect_value(t, p2b_str(o_ls_ag, "via"), "agy")
		testing.expect(t, has_name(collect_names(o_ls_ag["skills"].(json.Array))[:], "agy-only-active"), "antigravity pi tab skill_list sees agy-only-active")
		testing.expect(t, !strings.contains(r_ls_ag.data, repo_b), "antigravity pi tab skill_list must not leak repo_b")
		// Globally exported active `agy-only-active` is already advertised via agy-plugin/skills/ (excluded on trigger="prompt"),
		// while project-scoped active `a-only-active` still delivers via prompt-time recall.
		r_rec_ag, _ := memory_recall_apply(Memory_Recall{prompt = "Skill agy-only-active", limit = 5}, agy_caller)
		testing.expect(t, !strings.contains(p2b_str(p2b_parse_data(t, r_rec_ag), "context"), "agy-only-active"), "globally exported agy-only-active excluded from prompt recall")
		r_rec_proj_ag, _ := memory_recall_apply(Memory_Recall{prompt = "Skill a-only-active", limit = 5}, agy_caller)
		testing.expect(t, strings.contains(p2b_str(p2b_parse_data(t, r_rec_proj_ag), "context"), "a-only-active"), "project-scoped active skill delivers on antigravity pi tab prompt recall")
	}

	// ---- 3. Passing own project_id succeeds; passing B's project_id is refused ----
	r_own, _ := skills_inventory_apply(Skills_Inventory{project_id = 101}, tab_a_sonnet)
	testing.expectf(t, r_own.ok, "passing own project_id must succeed: %s", r_own.error)
	testing.expect_value(t, r_own.data, r_a.data)

	r_other, _ := skills_inventory_apply(Skills_Inventory{project_id = 102}, tab_a_sonnet)
	testing.expect(t, !r_other.ok, "project tab passing another project's project_id must be refused")
	testing.expect(t, strings.contains(r_other.error, "own project"), r_other.error)

	// ---- 4. Linked git worktree of A is treated as A ----
	r_wt, _ := skills_inventory_apply(Skills_Inventory{}, tab_wt_a)
	o_wt := p2b_parse_data(t, r_wt)
	testing.expect_value(t, p2b_str(o_wt, "scope"), "session")
	testing.expect_value(t, p2b_str(o_wt, "project"), canon_a)
	testing.expect_value(t, p2b_str(o_wt, "harness"), "pi")
	dh_wt := collect_names(o_wt["deckhand_skills"].(json.Array))
	testing.expect_value(t, len(dh_wt), 5)
	testing.expect(t, has_name(dh_wt[:], "a-only-active"), "worktree of A must see A-only active skill")
	testing.expect(t, has_name(dh_wt[:], "ab-shared-active"), "worktree of A must see A+B shared skill")
	testing.expect(t, !strings.contains(r_wt.data, repo_b), "worktree of A must not leak repo_b")

	// ---- 5. Non-pi project tabs (Claude and Copilot) get their own harness/project roots with full-reply leak checks ----
	r_cl, _ := skills_inventory_apply(Skills_Inventory{}, tab_a_claude)
	o_cl := p2b_parse_data(t, r_cl)
	testing.expect_value(t, p2b_str(o_cl, "scope"), "session")
	testing.expect_value(t, p2b_str(o_cl, "harness"), "claude")
	dh_cl := collect_names(o_cl["deckhand_skills"].(json.Array))
	testing.expect_value(t, len(dh_cl), 6)
	testing.expect(t, has_name(dh_cl[:], "claude-only-active"), "claude tab sees claude-only-active")
	testing.expect(t, strings.contains(r_cl.data, "claude-native"), "claude tab sees its own native skill")
	for bad in ([?]string{
		repo_b, ".pi/agent", ".agents/skills", ".gemini", "pi-native", "agy-native", "agy-only-active",
		"b-only-active", "b-only-draft", "global-archived", "invalid-scope-active", "haiku-only-active",
		"b-copilot-native", "a-copilot-native",
	}) {
		testing.expectf(t, !strings.contains(r_cl.data, bad), "claude tab leaked %q into inventory reply", bad)
	}

	r_cop, _ := skills_inventory_apply(Skills_Inventory{}, tab_a_copilot)
	o_cop := p2b_parse_data(t, r_cop)
	testing.expect_value(t, p2b_str(o_cop, "scope"), "session")
	testing.expect_value(t, p2b_str(o_cop, "harness"), "copilot")
	testing.expect(t, strings.contains(r_cop.data, "a-copilot-native"), "copilot tab in A sees A's .github/skills")
	for bad in ([?]string{
		repo_b, ".pi/agent", ".claude", ".gemini", "pi-native", "claude-native", "claude-only-active",
		"agy-native", "agy-only-active", "b-only-active", "b-only-draft", "global-archived",
		"invalid-scope-active", "haiku-only-active", "b-copilot-native",
	}) {
		testing.expectf(t, !strings.contains(r_cop.data, bad), "copilot tab leaked %q into inventory reply", bad)
	}

	// ---- 6. .UI, .Control, and Home .Panel get the full unscoped view with no scope field ----
	r_ui, _ := skills_inventory_apply(Skills_Inventory{}, ui)
	r_ctl, _ := skills_inventory_apply(Skills_Inventory{}, ctl)
	r_home, _ := skills_inventory_apply(Skills_Inventory{}, home_panel)
	testing.expect_value(t, r_ctl.data, r_ui.data)
	testing.expect_value(t, r_home.data, r_ui.data)

	o_ui := p2b_parse_data(t, r_ui)
	_, has_scope_ui := o_ui["scope"]
	testing.expect(t, !has_scope_ui, "unscoped .UI/.Control reply must omit top-level scope field")
	testing.expect_value(t, len(o_ui["deckhand_skills"].(json.Array)), 12)
	for dv in o_ui["deckhand_skills"].(json.Array) {
		do_obj := dv.(json.Object)
		if p2b_str(do_obj, "name") == "ab-shared-active" {
			testing.expect_value(t, len(do_obj["scope_projects"].(json.Array)), 2)
			_, has_other_ui := do_obj["scope_projects_other"]
			testing.expect(t, !has_other_ui, "unscoped reply must omit scope_projects_other")
		}
	}
	testing.expect(t, strings.contains(r_ui.data, "b-only-active"), "UI sees b-only-active")
	testing.expect(t, strings.contains(r_ui.data, "claude-native"), "UI sees claude-native")
	testing.expect(t, strings.contains(r_ui.data, "b-copilot-native"), "UI sees b-copilot-native")

	// ---- 7. skill_list: session-scoped for project tabs (keeping drafts & status filter, redacting B), full for .Control/.UI ----
	r_ls_a, _ := skill_list_apply(Skill_List{}, tab_a_sonnet)
	o_ls_a := p2b_parse_data(t, r_ls_a)
	testing.expect_value(t, p2b_str(o_ls_a, "scope"), "session")
	testing.expect_value(t, p2b_str(o_ls_a, "project"), canon_a)
	testing.expect_value(t, p2b_str(o_ls_a, "harness"), "pi")
	_, ls_has_via := o_ls_a["via"]
	testing.expect(t, !ls_has_via, "plain pi skill_list must omit via")
	ls_a_arr := o_ls_a["skills"].(json.Array)
	ls_a_names := collect_names(ls_a_arr)
	testing.expect_value(t, len(ls_a_names), 6)
	for want in ([?]string{"global-active", "a-only-active", "ab-shared-active", "a-only-draft", "a-only-stale", "global-archived"}) {
		testing.expectf(t, has_name(ls_a_names[:], want), "skill_list in A should include %q", want)
	}
	for excl in ([?]string{"b-only-active", "b-only-draft", "claude-only-active", "agy-only-active", "invalid-scope-active", "haiku-only-active"}) {
		testing.expectf(t, !has_name(ls_a_names[:], excl), "skill_list in A must exclude %q", excl)
	}
	testing.expect(t, !strings.contains(r_ls_a.data, repo_b), "skill_list in A must not leak repo_b via scope_projects")
	for sv in ls_a_arr {
		so := sv.(json.Object)
		if p2b_str(so, "name") == "ab-shared-active" {
			sps := so["scope_projects"].(json.Array)
			testing.expect_value(t, len(sps), 1)
			testing.expect_value(t, p2b_int(so, "scope_projects_other"), 1)
		}
	}
	testing.expect_value(t, p2b_int(o_ls_a, "active_count"), 3)
	testing.expect_value(t, p2b_int(o_ls_a, "draft_count"), 1)
	testing.expect_value(t, p2b_int(o_ls_a, "total"), 6)

	// Draft filter in project tab A returns only a-only-draft.
	r_ls_draft, _ := skill_list_apply(Skill_List{status = "draft"}, tab_a_sonnet)
	o_ls_draft := p2b_parse_data(t, r_ls_draft)
	ls_draft_names := collect_names(o_ls_draft["skills"].(json.Array))
	testing.expect_value(t, len(ls_draft_names), 1)
	testing.expect(t, has_name(ls_draft_names[:], "a-only-draft"), "skill_list(draft) in A returns a-only-draft")

	// Worktree of A in skill_list sees A's draft and active skills and never leaks repo_b.
	r_ls_wt, _ := skill_list_apply(Skill_List{}, tab_wt_a)
	o_ls_wt := p2b_parse_data(t, r_ls_wt)
	testing.expect_value(t, p2b_str(o_ls_wt, "project"), canon_a)
	ls_wt_names := collect_names(o_ls_wt["skills"].(json.Array))
	testing.expect_value(t, len(ls_wt_names), 6)
	testing.expect(t, has_name(ls_wt_names[:], "a-only-draft"), "worktree of A sees a-only-draft in skill_list")
	testing.expect(t, !strings.contains(r_ls_wt.data, repo_b), "worktree of A skill_list must not leak repo_b")

	// .Control and .UI see everything in skill_list with no scope field.
	r_ls_ctl, _ := skill_list_apply(Skill_List{}, ctl)
	r_ls_ui, _ := skill_list_apply(Skill_List{}, ui)
	testing.expect_value(t, r_ls_ctl.data, r_ls_ui.data)
	o_ls_ctl := p2b_parse_data(t, r_ls_ctl)
	_, ls_has_scope := o_ls_ctl["scope"]
	testing.expect(t, !ls_has_scope, "unscoped skill_list must omit scope field")
	testing.expect_value(t, p2b_int(o_ls_ctl, "total"), 12)
}

@(test)
skills_inventory_session_scope_production_roots :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)

	env := ir_env_begin(t, "inv-prod-roots")
	defer ir_env_end(&env)
	defer scope_canonical_project_cache_reset()

	real_root := strings.trim_right(fs_real(env.root), "/")
	if real_root == "" do real_root = strings.trim_right(env.root, "/")

	fake_home := fmt.tprintf("%s/home", real_root)
	custom_pi := fmt.tprintf("%s/custom-pi-agent", fake_home)
	custom_cop := fmt.tprintf("%s/custom-copilot-home", fake_home)
	acct1_dir := fmt.tprintf("%s/claude-acct-one", fake_home)
	acct2_dir := fmt.tprintf("%s/claude-acct-two", fake_home)
	repo_a := fmt.tprintf("%s/proj-a", real_root)
	repo_b := fmt.tprintf("%s/proj-b-other", real_root)
	os.make_directory_all(fake_home)
	os.make_directory_all(custom_pi)
	os.make_directory_all(custom_cop)
	os.make_directory_all(acct1_dir)
	os.make_directory_all(acct2_dir)
	os.make_directory_all(repo_a)
	os.make_directory_all(repo_b)

	// Unset customization_home_override to exercise the real production branches:
	// memory_tab_account_dir + claude_accounts label lookup, pi_agent_dir(), and copilot_home().
	old_override := customization_home_override
	customization_home_override = ""
	defer customization_home_override = old_override

	old_children := login_env.children
	login_env.children = nil
	defer login_env.children = old_children

	set_env_scoped :: proc(key, val: string) -> (old: string, had: bool) {
		old, had = os.lookup_env(key, runtime.heap_allocator())
		if val == "" do os.unset_env(key)
		else do os.set_env(key, val)
		return
	}
	restore_env :: proc(key, old: string, had: bool) {
		if had do os.set_env(key, old)
		else do os.unset_env(key)
		delete(old, runtime.heap_allocator())
	}

	old_home, had_home := set_env_scoped("HOME", fake_home)
	defer restore_env("HOME", old_home, had_home)
	old_pi, had_pi := set_env_scoped("PI_CODING_AGENT_DIR", custom_pi)
	defer restore_env("PI_CODING_AGENT_DIR", old_pi, had_pi)
	old_cop, had_cop := set_env_scoped("COPILOT_HOME", custom_cop)
	defer restore_env("COPILOT_HOME", old_cop, had_cop)
	old_cl, had_cl := set_env_scoped("CLAUDE_CONFIG_DIR", "")
	defer restore_env("CLAUDE_CONFIG_DIR", old_cl, had_cl)

	// Register two Claude accounts (account 1 = WorkAlpha, account 2 = WorkBeta).
	state.settings.claude_accounts = make([dynamic]Claude_Account_Setting, 0, 2, runtime.heap_allocator())
	append(&state.settings.claude_accounts, Claude_Account_Setting{label = "WorkAlpha", dir = acct1_dir, added = true})
	append(&state.settings.claude_accounts, Claude_Account_Setting{label = "WorkBeta", dir = acct2_dir, added = true})
	claude_accounts_gen += 1
	defer {
		delete(state.settings.claude_accounts)
		claude_accounts_gen += 1
	}

	write_nat :: proc(root, slug: string) {
		d := fmt.tprintf("%s/%s", root, slug)
		os.make_directory_all(d)
		_ = os.write_entire_file(
			fmt.tprintf("%s/SKILL.md", d),
			transmute([]u8)fmt.tprintf("---\nname: %s\ndescription: Native %s\n---\nBody\n", slug, slug),
		)
	}
	write_nat(fmt.tprintf("%s/skills", acct1_dir), "acct1-only-skill")
	write_nat(fmt.tprintf("%s/skills", acct2_dir), "acct2-only-skill")
	write_nat(fmt.tprintf("%s/.claude/skills", fake_home), "default-claude-skill")
	write_nat(fmt.tprintf("%s/skills", custom_pi), "custom-pi-skill")
	write_nat(fmt.tprintf("%s/.agents/skills", fake_home), "shared-agents-skill")
	write_nat(fmt.tprintf("%s/skills", custom_cop), "custom-cop-skill")
	write_nat(fmt.tprintf("%s/.github/skills", repo_a), "proj-a-cop-skill")
	write_nat(fmt.tprintf("%s/.github/skills", repo_b), "proj-b-cop-skill")

	clear(&state.projects)
	append(&state.projects, Project{id = 301, name = "proj-a", cwd = repo_a})
	append(&state.projects, Project{id = 302, name = "proj-b", cwd = repo_b})
	append(&state.projects, Project{id = 303, name = "proj-a-remote", cwd = repo_a, machine = 7})

	tabs_cl := make([dynamic]Tab, 0, 1, runtime.heap_allocator())
	append(&tabs_cl, Tab{id = 801, kind = Claude_Tab{harness = .Claude, account = acct2_dir}})
	defer delete(tabs_cl)

	tabs_pi := make([dynamic]Tab, 0, 1, runtime.heap_allocator())
	append(&tabs_pi, Tab{id = 802, kind = Pi_Tab{}})
	defer delete(tabs_pi)

	tabs_cop := make([dynamic]Tab, 0, 1, runtime.heap_allocator())
	append(&tabs_cop, Tab{id = 803, kind = Claude_Tab{harness = .Copilot}})
	defer delete(tabs_cop)

	tabs_cop_rem := make([dynamic]Tab, 0, 1, runtime.heap_allocator())
	append(&tabs_cop_rem, Tab{id = 804, kind = Claude_Tab{harness = .Copilot}})
	defer delete(tabs_cop_rem)

	state.open_sessions = make([dynamic]Open_Session, 0, 4, runtime.heap_allocator())
	defer delete(state.open_sessions)
	append(&state.open_sessions, Open_Session{id = 401, project_id = 301, cwd = repo_a, agent = .Claude, tabs = tabs_cl})
	append(&state.open_sessions, Open_Session{id = 402, project_id = 301, cwd = repo_a, agent = .Pi, tabs = tabs_pi})
	append(&state.open_sessions, Open_Session{id = 403, project_id = 301, cwd = repo_a, agent = .Claude, tabs = tabs_cop})
	append(&state.open_sessions, Open_Session{id = 404, project_id = 303, cwd = repo_a, machine = 7, agent = .Claude, tabs = tabs_cop_rem})

	skills_snapshot_reset_for_test()

	// 1. Claude tab on account 2 (WorkBeta): uses memory_tab_account_dir + claude_accounts label lookup;
	//    account 1's directory, label, and skills appear nowhere.
	r_cl, _ := skills_inventory_apply(Skills_Inventory{}, Caller{kind = .Panel, tab_id = 801, claude = true})
	o_cl := p2b_parse_data(t, r_cl)
	nat_cl := o_cl["native_skills"].(json.Array)
	testing.expect_value(t, len(nat_cl), 1)
	if len(nat_cl) == 1 {
		n0 := nat_cl[0].(json.Object)
		testing.expect_value(t, p2b_str(n0, "name"), "acct2-only-skill")
		testing.expect_value(t, p2b_str(n0, "account"), "WorkBeta")
	}
	for bad in ([?]string{
		acct1_dir, "WorkAlpha", "acct1-only-skill", "default-claude-skill",
		custom_pi, "custom-pi-skill", "shared-agents-skill", custom_cop, "custom-cop-skill",
		"proj-a-cop-skill", "proj-b-cop-skill", repo_b,
	}) {
		testing.expectf(t, !strings.contains(r_cl.data, bad), "production Claude account-2 tab leaked %q", bad)
	}

	// 2. Pi tab uses pi_agent_dir() (PI_CODING_AGENT_DIR) + ~/.agents/skills.
	r_pi, _ := skills_inventory_apply(Skills_Inventory{}, Caller{kind = .Panel, tab_id = 802})
	testing.expect(t, strings.contains(r_pi.data, "custom-pi-skill"), "pi tab discovers PI_CODING_AGENT_DIR skill")
	testing.expect(t, strings.contains(r_pi.data, "shared-agents-skill"), "pi tab discovers ~/.agents/skills skill")
	for bad in ([?]string{acct1_dir, acct2_dir, "WorkAlpha", "WorkBeta", "acct1-only-skill", "acct2-only-skill", custom_cop, "custom-cop-skill", "proj-a-cop-skill", repo_b}) {
		testing.expectf(t, !strings.contains(r_pi.data, bad), "production pi tab leaked %q", bad)
	}

	// 3. Copilot tab uses copilot_home() (COPILOT_HOME) + ~/.agents/skills + own project's .github/skills.
	r_cop, _ := skills_inventory_apply(Skills_Inventory{}, Caller{kind = .Panel, tab_id = 803, claude = true})
	testing.expect(t, strings.contains(r_cop.data, "custom-cop-skill"), "copilot tab discovers COPILOT_HOME skill")
	testing.expect(t, strings.contains(r_cop.data, "proj-a-cop-skill"), "copilot tab discovers own project .github/skills")
	for bad in ([?]string{acct1_dir, acct2_dir, custom_pi, "custom-pi-skill", "proj-b-cop-skill", repo_b}) {
		testing.expectf(t, !strings.contains(r_cop.data, bad), "production copilot tab leaked %q", bad)
	}

	// 4. Remote Copilot session (machine != 0) must NOT scan local project .github/skills.
	r_cop_rem, _ := skills_inventory_apply(Skills_Inventory{}, Caller{kind = .Panel, tab_id = 804, claude = true})
	testing.expectf(t, r_cop_rem.ok, "remote Copilot session inventory failed: %s", r_cop_rem.error)
	testing.expect(t, !strings.contains(r_cop_rem.data, "proj-a-cop-skill"), "remote Copilot session (machine != 0) must not scan local .github/skills")
}

@(test)
skill_write_unarchive_cas_rules_and_export :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "sk-unarchive")
	defer ir_env_end(&env)

	prev_learns := state.settings.atlas_learns
	prev_dial := state.settings.dial_atlas_skills
	state.settings.atlas_learns = true
	state.settings.dial_atlas_skills = .Balanced
	defer {
		state.settings.atlas_learns = prev_learns
		state.settings.dial_atlas_skills = prev_dial
	}

	ui := Caller{kind = .UI}
	agent := Caller{kind = .Panel, tab_id = 42}

	body := "1. Run `echo ok` and check exit 0.\n2. Run `ls` and verify files.\n\n## Error Recovery\n- Inspect stderr and fix path.\n"

	// 1. Add user skill, verify unarchive on active (non-archived) fails.
	add_r, _ := skill_write_apply(Skill_Write{
		op          = "add",
		name        = "user-sk",
		description = "User owned skill",
		body        = body,
	}, ui)
	testing.expectf(t, add_r.ok, "add user-sk failed: %s", add_r.error)

	not_arch_r, _ := skill_write_apply(Skill_Write{
		op               = "unarchive",
		name             = "user-sk",
		expected_version = 1,
	}, ui)
	testing.expect(t, !not_arch_r.ok && strings.contains(not_arch_r.error, "not archived"), not_arch_r.error)

	// Archive user-sk (v1 -> v2) and verify export removed.
	arch_r, _ := skill_write_apply(Skill_Write{
		op               = "archive",
		name             = "user-sk",
		expected_version = 1,
	}, ui)
	testing.expectf(t, arch_r.ok, "archive user-sk failed: %s", arch_r.error)
	exp_root := skills_harness_export_root(context.temp_allocator)
	testing.expect(t, !os.exists(fmt.tprintf("%s/pi/user-sk/SKILL.md", exp_root)), "archived skill must not be exported")

	// Set a non-zero first_seen_ts to verify unarchive resets it.
	skills_record_first_seen("user-sk", 1700000000)

	// 2. Missing/wrong CAS expected_version fails.
	no_cas, _ := skill_write_apply(Skill_Write{op = "unarchive", name = "user-sk", expected_version = 0}, ui)
	testing.expect(t, !no_cas.ok && strings.contains(no_cas.error, "expected_version"), no_cas.error)
	bad_cas, _ := skill_write_apply(Skill_Write{op = "unarchive", name = "user-sk", expected_version = 1}, ui)
	testing.expect(t, !bad_cas.ok && strings.contains(bad_cas.error, "version conflict"), bad_cas.error)

	// 3. Balanced mode refuses agent unarchiving user-owned skill.
	ag_user_r, _ := skill_write_apply(Skill_Write{op = "unarchive", name = "user-sk", expected_version = 2}, agent)
	testing.expect(t, !ag_user_r.ok && strings.contains(ag_user_r.error, "balanced mode refuses"), ag_user_r.error)

	// 4. Local user unarchives user-sk (v2 -> v3): status=active, first_seen_ts reset, re-exported to harness-skills, ledger clean.
	unarch_r, _ := skill_write_apply(Skill_Write{op = "unarchive", name = "user-sk", expected_version = 2}, ui)
	unarch_o := p2b_parse_data(t, unarch_r)
	testing.expect_value(t, p2b_str(unarch_o, "status"), "active")
	testing.expect_value(t, p2b_int(unarch_o, "version"), 3)
	testing.expect(t, os.is_file(fmt.tprintf("%s/pi/user-sk/SKILL.md", exp_root)), "unarchived skill must re-export to harness-skills/pi")
	{
		recs, _ := skills_list_records(context.temp_allocator)
		found_u := false
		for rec in recs {
			if rec.meta.name == "user-sk" {
				found_u = true
				testing.expect_value(t, rec.first_seen_ts, i64(0))
			}
		}
		testing.expect(t, found_u, "user-sk present in skills_list_records")
	}
	chk := run_command(Ledger_Check{id = "skill:user-sk"}, ui)
	testing.expectf(t, chk.ok && strings.contains(chk.data, `"out_of_band":[]`), "ledger clean after unarchive: %s", chk.data)

	// 5. Locked archived skill: agent refused even in Free mode; local user allowed.
	locked_dir := fmt.tprintf("%s/skills/locked-arch", env.notes)
	os.make_directory_all(locked_dir)
	_ = os.write_entire_file(
		fmt.tprintf("%s/SKILL.md", locked_dir),
		transmute([]u8)string("---\nname: locked-arch\ndescription: Locked archived skill\nversion: 2\ncreated_by: agent\nstatus: archived\nlocked: true\n---\n\n1. Run `true`.\n2. Run `ls`.\n\n## Error Recovery\n- Check error output.\n"),
	)
	skills_snapshot_reset_for_test()
	state.settings.dial_atlas_skills = .Free
	ag_lock_r, _ := skill_write_apply(Skill_Write{op = "unarchive", name = "locked-arch", expected_version = 2}, agent)
	testing.expect(t, !ag_lock_r.ok && strings.contains(ag_lock_r.error, "locked"), ag_lock_r.error)

	ui_lock_r, _ := skill_write_apply(Skill_Write{op = "unarchive", name = "locked-arch", expected_version = 2}, ui)
	ui_lock_o := p2b_parse_data(t, ui_lock_r)
	testing.expect_value(t, p2b_str(ui_lock_o, "status"), "active")
	testing.expect_value(t, p2b_int(ui_lock_o, "version"), 3)

	// 6. Agent-owned archived unlocked skill in Balanced mode: agent unarchive succeeds and restores to draft.
	state.settings.dial_atlas_skills = .Balanced
	ag_dir := fmt.tprintf("%s/skills/agent-arch", env.notes)
	os.make_directory_all(ag_dir)
	_ = os.write_entire_file(
		fmt.tprintf("%s/SKILL.md", ag_dir),
		transmute([]u8)string("---\nname: agent-arch\ndescription: Agent archived skill\nversion: 2\ncreated_by: agent\nstatus: archived\n---\n\n1. Run `true`.\n2. Run `ls`.\n\n## Error Recovery\n- Check error output.\n"),
	)
	skills_snapshot_reset_for_test()
	ag_ok_r, _ := skill_write_apply(Skill_Write{op = "unarchive", name = "agent-arch", expected_version = 2}, agent)
	ag_ok_o := p2b_parse_data(t, ag_ok_r)
	testing.expect_value(t, p2b_str(ag_ok_o, "status"), "draft")
	testing.expect_value(t, p2b_int(ag_ok_o, "version"), 3)
}

@(test)
skill_remove_deckhand_backup_cleanup_and_restore :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "sk-rm-dh")
	defer ir_env_end(&env)
	defer scope_canonical_project_cache_reset()

	ui := Caller{kind = .UI}

	// 1. Global Deckhand skill with trusted sibling asset.
	g_dir := fmt.tprintf("%s/skills/global-rm", env.notes)
	os.make_directory_all(fmt.tprintf("%s/scripts", g_dir))
	_ = os.write_entire_file(
		fmt.tprintf("%s/SKILL.md", g_dir),
		transmute([]u8)string("---\nname: global-rm\ndescription: Global removable skill\nversion: 2\ncreated_by: user\nstatus: active\n---\n\n# Global\n"),
	)
	_ = os.write_entire_file(fmt.tprintf("%s/scripts/run.sh", g_dir), transmute([]u8)string("#!/bin/sh\necho ok\n"))
	_, _, terr := skill_assets_trust_slug("global-rm")
	testing.expectf(t, terr == "", "trust failed: %s", terr)

	// 2. Project-scoped Deckhand skill.
	proj_dir := fmt.tprintf("%s/my-proj", env.root)
	os.make_directory_all(proj_dir)
	canon_proj := scope_canonical_project(proj_dir, context.temp_allocator)
	p_dir := fmt.tprintf("%s/skills/proj-rm", env.notes)
	os.make_directory_all(p_dir)
	_ = os.write_entire_file(
		fmt.tprintf("%s/SKILL.md", p_dir),
		transmute([]u8)fmt.tprintf("---\nname: proj-rm\ndescription: Project removable skill\nversion: 1\ncreated_by: user\nstatus: active\nscope_projects: %s\n---\n\n# Project\n", canon_proj),
	)

	// 3. Locked Deckhand skill.
	l_dir := fmt.tprintf("%s/skills/locked-rm", env.notes)
	os.make_directory_all(l_dir)
	_ = os.write_entire_file(
		fmt.tprintf("%s/SKILL.md", l_dir),
		transmute([]u8)string("---\nname: locked-rm\ndescription: Locked skill\nversion: 1\ncreated_by: user\nstatus: active\nlocked: true\n---\n\n# Locked\n"),
	)

	skills_snapshot_reset_for_test()
	_, _ = skills_sync_harnesses()
	exp_root := skills_harness_export_root(context.temp_allocator)
	phash := skill_project_hash(canon_proj, context.temp_allocator)
	testing.expect(t, os.is_file(fmt.tprintf("%s/pi/global-rm/SKILL.md", exp_root)), "global-rm exported to pi")
	testing.expect(t, os.is_file(fmt.tprintf("%s/pi/global-rm/scripts/run.sh", exp_root)), "global-rm asset exported to pi")
	testing.expect(t, os.is_file(fmt.tprintf("%s/pi-projects/%s/proj-rm/SKILL.md", exp_root, phash)), "proj-rm exported to pi-projects")

	// Refusals: non-local callers (panel, mod, web, hub, control), locked, CAS mismatch.
	for bad_caller in ([?]Caller{
		{kind = .Panel, tab_id = 7},
		{kind = .Mod},
		{kind = .UI, web = true},
		{kind = .UI, hub = true},
		{kind = .Control},
	}) {
		r_bad := run_command(Skill_Remove{kind = "deckhand", name = "global-rm"}, bad_caller)
		testing.expectf(t, !r_bad.ok, "non-local caller %v must be refused", bad_caller)
	}

	r_lock, _ := skill_remove_apply(Skill_Remove{kind = "deckhand", name = "locked-rm"}, ui)
	testing.expect(t, !r_lock.ok && strings.contains(r_lock.error, "locked"), r_lock.error)

	r_cas, _ := skill_remove_apply(Skill_Remove{kind = "deckhand", name = "global-rm", expected_version = 99}, ui)
	testing.expect(t, !r_cas.ok && strings.contains(r_cas.error, "version mismatch"), r_cas.error)

	// Remove global-rm -> moves to backup, cleans asset manifest, cleans harness export, records ledger removal.
	r_g, _ := skill_remove_apply(Skill_Remove{kind = "deckhand", name = "global-rm", expected_version = 2}, ui)
	g_obj := p2b_parse_data(t, r_g)
	g_bak_id := p2b_str(g_obj, "backup_id")
	testing.expect(t, g_bak_id != "", "backup_id returned")
	testing.expect_value(t, p2b_str(g_obj, "kind"), "deckhand")
	testing.expect(t, p2b_bool(g_obj, "archived") && !p2b_bool(g_obj, "was_symlink"), "archived=true, was_symlink=false")
	testing.expect(t, !os.exists(g_dir), "global-rm directory moved aside")
	testing.expect(t, !os.exists(fmt.tprintf("%s/pi/global-rm", exp_root)), "global-rm harness export cleaned")
	{
		sync.lock(&skills_mu)
		manifests := skills_asset_manifests_load_locked(context.temp_allocator)
		sync.unlock(&skills_mu)
		_, still_m := manifests["global-rm"]
		testing.expect(t, !still_m, "asset trust manifest pruned on removal")
	}

	// Remove proj-rm -> cleans project-scoped harness export too.
	r_p, _ := skill_remove_apply(Skill_Remove{kind = "deckhand", name = "proj-rm", expected_version = 1}, ui)
	testing.expectf(t, r_p.ok, "proj-rm remove failed: %s", r_p.error)
	testing.expect(t, !os.exists(p_dir), "proj-rm directory moved aside")
	testing.expect(t, !os.exists(fmt.tprintf("%s/pi-projects/%s/proj-rm", exp_root, phash)), "proj-rm project export cleaned")

	// Appears in adoption_list with kind="skill_removed" and dest_path="".
	al_r, _ := adoption_list_apply(Adoption_List{}, ui)
	al_o := p2b_parse_data(t, al_r)
	found_g := false
	for item in al_o["adoptions"].(json.Array) {
		ao := item.(json.Object)
		if p2b_str(ao, "id") == g_bak_id {
			found_g = true
			testing.expect_value(t, p2b_str(ao, "kind"), "skill_removed")
			testing.expect_value(t, p2b_str(ao, "dest_path"), "")
			testing.expect(t, p2b_bool(ao, "archived") && !p2b_bool(ao, "restored"), "archived=true, restored=false")
		}
	}
	testing.expect(t, found_g, "removed Deckhand skill appears in adoption_list")

	// Restore global-rm via adoption_restore -> restores dir + SKILL.md + assets, keeps ledger_check clean, re-exports SKILL.md AND verified trusted sibling assets to harness-skills!
	rest_r, _ := adoption_restore_apply(Adoption_Restore{id = g_bak_id}, ui)
	rest_o := p2b_parse_data(t, rest_r)
	testing.expect(t, p2b_bool(rest_o, "restored"), "expected restored=true")
	testing.expect(t, os.is_file(fmt.tprintf("%s/SKILL.md", g_dir)), "global-rm SKILL.md restored")
	testing.expect(t, os.is_file(fmt.tprintf("%s/scripts/run.sh", g_dir)), "global-rm sibling script restored")
	testing.expect(t, os.is_file(fmt.tprintf("%s/pi/global-rm/SKILL.md", exp_root)), "restored global-rm re-exported to harness-skills/pi")
	testing.expect(t, os.is_file(fmt.tprintf("%s/pi/global-rm/scripts/run.sh", exp_root)), "restored global-rm trusted sibling asset re-exported to harness-skills/pi")

	chk := run_command(Ledger_Check{id = "skill:global-rm"}, ui)
	testing.expectf(t, chk.ok && strings.contains(chk.data, `"out_of_band":[]`), "ledger clean after restore: %s", chk.data)

	// Tamper check: remove global-rm again, modify backed-up scripts/run.sh, restore -> SKILL.md restored, tampered asset NOT auto-trusted/exported!
	r_g2, _ := skill_remove_apply(Skill_Remove{kind = "deckhand", name = "global-rm"}, ui)
	g2_obj := p2b_parse_data(t, r_g2)
	g2_bak_id := p2b_str(g2_obj, "backup_id")
	tampered_asset := fmt.tprintf("%s/%s/payload/global-rm/scripts/run.sh", adoption_backups_root(context.temp_allocator), g2_bak_id)
	_ = os.write_entire_file(tampered_asset, transmute([]u8)string("#!/bin/sh\necho tampered\n"))
	rest_r2, _ := adoption_restore_apply(Adoption_Restore{id = g2_bak_id}, ui)
	testing.expectf(t, rest_r2.ok, "tampered-asset restore should still restore files: %s", rest_r2.error)
	testing.expect(t, os.is_file(fmt.tprintf("%s/pi/global-rm/SKILL.md", exp_root)), "SKILL.md re-exported")
	testing.expect(t, !os.exists(fmt.tprintf("%s/pi/global-rm/scripts/run.sh", exp_root)), "tampered sibling asset must NOT be auto-trusted or exported")
}

@(test)
skill_remove_native_dir_symlink_restore_and_security :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "sk-rm-nat")
	defer ir_env_end(&env)

	real_root := strings.trim_right(fs_real(env.root), "/")
	if real_root == "" do real_root = strings.trim_right(env.root, "/")
	fake_home := fmt.tprintf("%s/fake-home", real_root)
	os.make_directory_all(fake_home)
	prev_home := customization_home_override
	customization_home_override = fake_home
	defer { customization_home_override = prev_home }

	ui := Caller{kind = .UI}

	// 1. Regular writable native skill in ~/.agents/skills/nat-dir with alias symlinks in pi & claude.
	nat_dir := fmt.tprintf("%s/.agents/skills/nat-dir", fake_home)
	os.make_directory_all(nat_dir)
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", nat_dir), transmute([]u8)string("---\nname: nat-dir\ndescription: Regular native skill\n---\nBody\n"))
	pi_root := fmt.tprintf("%s/.pi/agent/skills", fake_home)
	cl_root := fmt.tprintf("%s/.claude/skills", fake_home)
	os.make_directory_all(pi_root)
	os.make_directory_all(cl_root)
	pi_alias := fmt.tprintf("%s/nat-dir", pi_root)
	cl_alias := fmt.tprintf("%s/nat-dir", cl_root)
	testing.expect_value(t, posix.symlink(strings.clone_to_cstring(nat_dir, context.temp_allocator), strings.clone_to_cstring(pi_alias, context.temp_allocator)), posix.result.OK)
	testing.expect_value(t, posix.symlink(strings.clone_to_cstring(nat_dir, context.temp_allocator), strings.clone_to_cstring(cl_alias, context.temp_allocator)), posix.result.OK)

	// 2. Direct native symlink in ~/.claude/skills/ext-link -> external target outside harness roots.
	ext_target := fmt.tprintf("%s/external-repo/ext-link", real_root)
	os.make_directory_all(ext_target)
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", ext_target), transmute([]u8)string("---\nname: ext-link\ndescription: External symlinked skill\n---\nExternal body\n"))
	direct_link := fmt.tprintf("%s/ext-link", cl_root)
	testing.expect_value(t, posix.symlink(strings.clone_to_cstring(ext_target, context.temp_allocator), strings.clone_to_cstring(direct_link, context.temp_allocator)), posix.result.OK)

	// 3. Read-only Copilot native skill (~/.copilot/skills/cop-sk).
	cop_dir := fmt.tprintf("%s/.copilot/skills/cop-sk", fake_home)
	os.make_directory_all(cop_dir)
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", cop_dir), transmute([]u8)string("---\nname: cop-sk\ndescription: Read-only copilot skill\n---\nBody\n"))

	// 4. Symlinked ancestor directory: ~/.codex/skills is a symlink to external dir.
	real_cx_skills := fmt.tprintf("%s/ext-codex-skills", real_root)
	cx_sk_dir := fmt.tprintf("%s/sym-anc-sk", real_cx_skills)
	os.make_directory_all(cx_sk_dir)
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", cx_sk_dir), transmute([]u8)string("---\nname: sym-anc-sk\ndescription: Inside symlinked skills dir\n---\nBody\n"))
	os.make_directory_all(fmt.tprintf("%s/.codex", fake_home))
	testing.expect_value(t, posix.symlink(
		strings.clone_to_cstring(real_cx_skills, context.temp_allocator),
		strings.clone_to_cstring(fmt.tprintf("%s/.codex/skills", fake_home), context.temp_allocator),
	), posix.result.OK)
	sym_anc_path := fmt.tprintf("%s/.codex/skills/sym-anc-sk", fake_home)

	// Verify skills_inventory can_remove accuracy for all four cases.
	inv_r, _ := skills_inventory_apply(Skills_Inventory{}, ui)
	inv_o := p2b_parse_data(t, inv_r)
	saw_nat, saw_link, saw_cop, saw_anc := false, false, false, false
	for item in inv_o["native_skills"].(json.Array) {
		no := item.(json.Object)
		switch p2b_str(no, "name") {
		case "nat-dir":
			saw_nat = true
			testing.expect(t, p2b_bool(no, "can_remove") && p2b_bool(no, "can_archive"), "regular native skill must have can_remove=true")
		case "ext-link":
			saw_link = true
			testing.expect(t, p2b_bool(no, "is_symlink") && !p2b_bool(no, "can_archive") && p2b_bool(no, "can_remove"), "direct native symlink must have is_symlink=true, can_archive=false, can_remove=true")
		case "cop-sk":
			saw_cop = true
			testing.expect(t, !p2b_bool(no, "can_remove"), "Copilot read-only skill must have can_remove=false")
		case "sym-anc-sk":
			saw_anc = true
			testing.expect(t, !p2b_bool(no, "can_remove"), "skill under symlinked ancestor must have can_remove=false")
		}
	}
	testing.expect(t, saw_nat && saw_link && saw_cop && saw_anc, "all four test native skills discovered")

	// Remove regular native skill with cleanup_symlinks=true -> backup + unlink aliases -> restore brings back dir & aliases!
	rm_nat, _ := skill_remove_apply(Skill_Remove{kind = "native", source_path = nat_dir, cleanup_symlinks = true}, ui)
	rm_nat_o := p2b_parse_data(t, rm_nat)
	nat_bak_id := p2b_str(rm_nat_o, "backup_id")
	testing.expect(t, nat_bak_id != "" && !p2b_bool(rm_nat_o, "was_symlink"), "regular native removal returns backup_id and was_symlink=false")
	testing.expect(t, !os.exists(nat_dir), "native skill dir moved to backup")
	testing.expect(t, !memory_is_symlink_path(pi_alias) && !memory_is_symlink_path(cl_alias), "alias symlinks unlinked")

	rest_nat, _ := adoption_restore_apply(Adoption_Restore{id = nat_bak_id}, ui)
	rest_nat_o := p2b_parse_data(t, rest_nat)
	testing.expect(t, p2b_bool(rest_nat_o, "restored") && p2b_int(rest_nat_o, "restored_symlinks") == 2, "restored dir and both alias symlinks")
	testing.expect(t, os.is_file(fmt.tprintf("%s/SKILL.md", nat_dir)), "native dir restored")
	testing.expect(t, memory_is_symlink_path(pi_alias) && memory_is_symlink_path(cl_alias), "alias symlinks recreated")

	// Remove direct native symlink -> unlinks ONLY symlink, leaves external target untouched!
	rm_link, _ := skill_remove_apply(Skill_Remove{kind = "native", source_path = direct_link}, ui)
	rm_link_o := p2b_parse_data(t, rm_link)
	link_bak_id := p2b_str(rm_link_o, "backup_id")
	testing.expect(t, link_bak_id != "" && p2b_bool(rm_link_o, "was_symlink"), "direct symlink removal returns was_symlink=true")
	testing.expect(t, !memory_is_symlink_path(direct_link), "direct symlink unlinked")
	testing.expect(t, os.is_file(fmt.tprintf("%s/SKILL.md", ext_target)), "external target directory MUST remain untouched")

	// Symlink-only adoption_restore non-clobber guard: refuses when a regular dir occupies source_path (even with force_overwrite=true).
	os.make_directory_all(direct_link)
	r_clob1, _ := adoption_restore_apply(Adoption_Restore{id = link_bak_id, force_overwrite = false}, ui)
	testing.expect(t, !r_clob1.ok && strings.contains(r_clob1.error, "already exists"), r_clob1.error)
	r_clob2, _ := adoption_restore_apply(Adoption_Restore{id = link_bak_id, force_overwrite = true}, ui)
	testing.expect(t, !r_clob2.ok && strings.contains(r_clob2.error, "non-symlink"), r_clob2.error)
	os.remove_all(direct_link)

	// Now symlink-only adoption_restore recreates the symlink cleanly.
	rest_link, _ := adoption_restore_apply(Adoption_Restore{id = link_bak_id}, ui)
	rest_link_o := p2b_parse_data(t, rest_link)
	testing.expect(t, p2b_bool(rest_link_o, "restored") && p2b_int(rest_link_o, "restored_symlinks") == 1, "symlink restored")
	testing.expect(t, memory_is_symlink_path(direct_link), "direct symlink recreated")

	// Security refusals:
	// (a) Copilot read-only
	r_cop, _ := skill_remove_apply(Skill_Remove{kind = "native", source_path = cop_dir}, ui)
	testing.expect(t, !r_cop.ok, "Copilot native skill removal must be refused")
	testing.expect(t, os.exists(cop_dir), "Copilot dir untouched")

	// (b) <data_dir>/antigravity/profiles/
	agy_prof := fmt.tprintf("%s/antigravity/profiles/default/skills/bad-prof", strings.trim_right(data_dir(context.temp_allocator), "/"))
	os.make_directory_all(agy_prof)
	r_agy_p, _ := skill_remove_apply(Skill_Remove{kind = "native", source_path = agy_prof}, ui)
	testing.expect(t, !r_agy_p.ok && strings.contains(r_agy_p.error, "antigravity profile"), r_agy_p.error)

	// (c) Symlinked ancestor directory (both external target and symlink to another writable root)
	r_anc, _ := skill_remove_apply(Skill_Remove{kind = "native", source_path = sym_anc_path}, ui)
	testing.expect(t, !r_anc.ok, "symlinked ancestor dir must be refused")
	testing.expect(t, os.exists(cx_sk_dir), "target behind symlinked ancestor untouched")

	// Symlinked ancestor whose target IS inside a writable harness root still hits symlinked parent check.
	os.remove(fmt.tprintf("%s/.codex/skills", fake_home))
	testing.expect_value(t, posix.symlink(
		strings.clone_to_cstring(fmt.tprintf("%s/.agents/skills", fake_home), context.temp_allocator),
		strings.clone_to_cstring(fmt.tprintf("%s/.codex/skills", fake_home), context.temp_allocator),
	), posix.result.OK)
	r_anc2, _ := skill_remove_apply(Skill_Remove{kind = "native", source_path = fmt.tprintf("%s/.codex/skills/nat-dir", fake_home)}, ui)
	testing.expect(t, !r_anc2.ok && strings.contains(r_anc2.error, "symlinked parent"), r_anc2.error)

	// (d) Arbitrary non-skill directory inside writable harness root (no SKILL.md)
	arb_dir := fmt.tprintf("%s/not-a-skill", cl_root)
	os.make_directory_all(arb_dir)
	_ = os.write_entire_file(fmt.tprintf("%s/notes.txt", arb_dir), transmute([]u8)string("keep me\n"))
	r_arb, _ := skill_remove_apply(Skill_Remove{kind = "native", source_path = arb_dir}, ui)
	testing.expect(t, !r_arb.ok, "arbitrary non-skill dir must be refused")
	testing.expect(t, os.is_file(fmt.tprintf("%s/notes.txt", arb_dir)), "arbitrary dir untouched")

	// (e) Deckhand-owned directory refused for kind="native"
	dh_dir := fmt.tprintf("%s/skills/owned-dh", env.notes)
	os.make_directory_all(dh_dir)
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", dh_dir), transmute([]u8)string("---\nname: owned-dh\ndescription: DH owned\nversion: 1\ncreated_by: user\nstatus: active\n---\nBody\n"))
	r_dh_nat, _ := skill_remove_apply(Skill_Remove{kind = "native", source_path = dh_dir}, ui)
	testing.expect(t, !r_dh_nat.ok && strings.contains(r_dh_nat.error, "kind=deckhand"), r_dh_nat.error)

	// (f) Non-local callers refused for kind="native"
	for bad_caller in ([?]Caller{
		{kind = .Panel, tab_id = 7},
		{kind = .Mod},
		{kind = .UI, web = true},
		{kind = .UI, hub = true},
	}) {
		r_bad := run_command(Skill_Remove{kind = "native", source_path = nat_dir}, bad_caller)
		testing.expectf(t, !r_bad.ok, "non-local caller %v must be refused for native removal", bad_caller)
	}
}

@(test)
skill_remove_cleans_stats_and_prevents_dial_bypass :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "sk-dial-bypass")
	defer ir_env_end(&env)

	prev_dial := state.settings.dial_atlas_skills
	state.settings.dial_atlas_skills = .Balanced
	defer { state.settings.dial_atlas_skills = prev_dial }

	ui := Caller{kind = .UI}
	agent := Caller{kind = .Panel, tab_id = 17}
	valid_body := "1. Run `echo check` and verify exit 0.\n2. Run `echo done` and verify output.\n\n## Error Recovery\n- If exit code is non-zero, rerun with `--verbose` and inspect stderr.\n"

	// 1. Agent adds draft skill v1 under Balanced.
	r_add, _ := skill_write_apply(Skill_Write{
		op          = "add",
		name        = "dial-bypass",
		description = "First agent draft",
		body        = valid_body,
	}, agent)
	testing.expectf(t, r_add.ok, "agent add failed: %s", r_add.error)

	// Graduate it at v1 via SKILL_GRADUATE_MIN_USES real usage records.
	for _ in 0 ..< SKILL_GRADUATE_MIN_USES {
		ru, _ := skill_record_use_apply(Skill_Record_Use{name = "dial-bypass", trigger = "agent", harness = "pi"}, agent)
		testing.expectf(t, ru.ok, "record_use failed: %s", ru.error)
	}
	exp_root := skills_harness_export_root(context.temp_allocator)
	testing.expect(t, os.is_file(fmt.tprintf("%s/pi/dial-bypass/SKILL.md", exp_root)), "graduated v1 skill exported before removal")

	// 2. Local user removes dial-bypass.
	r_rm, _ := skill_remove_apply(Skill_Remove{kind = "deckhand", name = "dial-bypass"}, ui)
	testing.expectf(t, r_rm.ok, "remove failed: %s", r_rm.error)
	testing.expect(t, !os.exists(fmt.tprintf("%s/pi/dial-bypass", exp_root)), "export removed")

	// 3. Agent re-creates the SAME slug via op="add" -> MUST remain draft and MUST NOT export!
	r_readd, _ := skill_write_apply(Skill_Write{
		op          = "add",
		name        = "dial-bypass",
		description = "Sneaky second draft",
		body        = valid_body,
	}, agent)
	testing.expectf(t, r_readd.ok, "agent re-add failed: %s", r_readd.error)

	recs, _ := skills_list_records(context.temp_allocator)
	found := false
	for rec in recs {
		if rec.meta.name == "dial-bypass" {
			found = true
			testing.expect_value(t, rec.effective_status, "draft")
		}
	}
	testing.expect(t, found, "re-added skill present")
	testing.expect(t, !os.exists(fmt.tprintf("%s/pi/dial-bypass/SKILL.md", exp_root)), "re-added draft skill must NOT inherit stale graduation or export")

	// 4. Defense-in-depth: even after manual disk deletion (bypassing skill_remove), op="add" clears stale stats!
	r_add2, _ := skill_write_apply(Skill_Write{
		op          = "add",
		name        = "manual-del",
		description = "Will be deleted manually",
		body        = valid_body,
	}, agent)
	testing.expectf(t, r_add2.ok, "add2 failed: %s", r_add2.error)
	for _ in 0 ..< SKILL_GRADUATE_MIN_USES {
		ru, _ := skill_record_use_apply(Skill_Record_Use{name = "manual-del", trigger = "agent", harness = "pi"}, agent)
		testing.expectf(t, ru.ok, "record_use2 failed: %s", ru.error)
	}
	testing.expect(t, os.is_file(fmt.tprintf("%s/pi/manual-del/SKILL.md", exp_root)), "manual-del graduated and exported")
	os.remove_all(fmt.tprintf("%s/skills/manual-del", env.notes))
	skills_snapshot_reset_for_test()

	r_readd2, _ := skill_write_apply(Skill_Write{
		op          = "add",
		name        = "manual-del",
		description = "Re-added after manual disk delete",
		body        = valid_body,
	}, agent)
	testing.expectf(t, r_readd2.ok, "readd2 failed: %s", r_readd2.error)
	recs2, _ := skills_list_records(context.temp_allocator)
	found2 := false
	for rec in recs2 {
		if rec.meta.name == "manual-del" {
			found2 = true
			testing.expect_value(t, rec.effective_status, "draft")
		}
	}
	testing.expect(t, found2, "manual-del re-added")
	testing.expect(t, !os.exists(fmt.tprintf("%s/pi/manual-del/SKILL.md", exp_root)), "manual-del must NOT inherit stale graduation after op=add")

	// 5. Restoring an older draft backup without skill-stats.json after manual deletion must clear stale graduation stats!
	r_add3, _ := skill_write_apply(Skill_Write{
		op          = "add",
		name        = "restore-stale-stats",
		description = "Initial ungraduated draft",
		body        = valid_body,
	}, agent)
	testing.expectf(t, r_add3.ok, "add3 failed: %s", r_add3.error)
	r_rm3, _ := skill_remove_apply(Skill_Remove{kind = "deckhand", name = "restore-stale-stats"}, ui)
	testing.expectf(t, r_rm3.ok, "rm3 failed: %s", r_rm3.error)
	rm3_o := p2b_parse_data(t, r_rm3)
	draft_bak := p2b_str(rm3_o, "backup_id")
	testing.expect(t, draft_bak != "", "draft_bak created")
	testing.expect(t, !os.exists(fmt.tprintf("%s/%s/skill-stats.json", adoption_backups_root(context.temp_allocator), draft_bak)), "ungraduated draft backup has no skill-stats.json")

	// Re-add and graduate the same slug, then manually delete its directory (leaving stale live skill-stats.json behind).
	r_add3b, _ := skill_write_apply(Skill_Write{
		op          = "add",
		name        = "restore-stale-stats",
		description = "Graduated replacement",
		body        = valid_body,
	}, agent)
	testing.expectf(t, r_add3b.ok, "add3b failed: %s", r_add3b.error)
	for _ in 0 ..< SKILL_GRADUATE_MIN_USES {
		ru, _ := skill_record_use_apply(Skill_Record_Use{name = "restore-stale-stats", trigger = "agent", harness = "pi"}, agent)
		testing.expectf(t, ru.ok, "record_use3 failed: %s", ru.error)
	}
	testing.expect(t, os.is_file(fmt.tprintf("%s/pi/restore-stale-stats/SKILL.md", exp_root)), "replacement graduated and exported")
	os.remove_all(fmt.tprintf("%s/skills/restore-stale-stats", env.notes))
	skills_snapshot_reset_for_test()

	// Restoring the older draft backup (no skill-stats.json) MUST purge stale stats and keep it unexported draft!
	r_rest3, _ := adoption_restore_apply(Adoption_Restore{id = draft_bak}, ui)
	testing.expectf(t, r_rest3.ok, "restore draft_bak failed: %s", r_rest3.error)
	recs3, _ := skills_list_records(context.temp_allocator)
	found3 := false
	for rec in recs3 {
		if rec.meta.name == "restore-stale-stats" {
			found3 = true
			testing.expect_value(t, rec.effective_status, "draft")
		}
	}
	testing.expect(t, found3, "restored draft present")
	testing.expect(t, !os.exists(fmt.tprintf("%s/pi/restore-stale-stats/SKILL.md", exp_root)), "restored draft without skill-stats.json must NOT inherit stale graduation or export")
}

@(test)
skill_restore_force_overwrite_locks_and_backups :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "sk-restore-ov")
	defer ir_env_end(&env)

	ui := Caller{kind = .UI}

	// 1. Create ov-sk v1 with recorded usage stats, then remove it into bak1.
	ov_dir := fmt.tprintf("%s/skills/ov-sk", env.notes)
	os.make_directory_all(ov_dir)
	orig_md := "---\nname: ov-sk\ndescription: Original V1\nversion: 1\ncreated_by: user\nstatus: active\n---\n\nOriginal V1 body\n"
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", ov_dir), transmute([]u8)orig_md)
	skills_snapshot_reset_for_test()
	ru, _ := skill_record_use_apply(Skill_Record_Use{name = "ov-sk", trigger = "user", harness = "pi"}, ui)
	testing.expectf(t, ru.ok, "record_use failed: %s", ru.error)

	r_rm1, _ := skill_remove_apply(Skill_Remove{kind = "deckhand", name = "ov-sk"}, ui)
	rm1_o := p2b_parse_data(t, r_rm1)
	bak1 := p2b_str(rm1_o, "backup_id")
	testing.expect(t, bak1 != "", "bak1 created")

	// 2. Put a LOCKED skill at ov-sk -> force_overwrite MUST be refused!
	os.make_directory_all(ov_dir)
	locked_md := "---\nname: ov-sk\ndescription: Locked occupant\nversion: 1\ncreated_by: user\nstatus: active\nlocked: true\n---\n\nLocked body\n"
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", ov_dir), transmute([]u8)locked_md)
	skills_snapshot_reset_for_test()
	r_ov_lock, _ := adoption_restore_apply(Adoption_Restore{id = bak1, force_overwrite = true}, ui)
	testing.expect(t, !r_ov_lock.ok && strings.contains(r_ov_lock.error, "locked"), r_ov_lock.error)
	cur_bytes, _ := os.read_entire_file(fmt.tprintf("%s/SKILL.md", ov_dir), context.temp_allocator)
	testing.expect(t, strings.contains(string(cur_bytes), "Locked body"), "locked skill untouched")

	// 3. Corrupt/unclosed or UTF-8 BOM frontmatter containing `locked: true` (where skill_parse_frontmatter returns fm_ok == false)
	// MUST be refused by both skill_remove AND force_overwrite restore!
	unclosed_locked_md := "---\nname: ov-sk\nlocked: true\n\nUnclosed locked body\n"
	_, _, unclosed_fm_ok, _ := skill_parse_frontmatter(unclosed_locked_md, context.temp_allocator)
	testing.expect(t, !unclosed_fm_ok, "unclosed frontmatter must fail skill_parse_frontmatter")
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", ov_dir), transmute([]u8)unclosed_locked_md)
	r_corrupt_rm, _ := skill_remove_apply(Skill_Remove{kind = "deckhand", name = "ov-sk"}, ui)
	testing.expect(t, !r_corrupt_rm.ok && strings.contains(r_corrupt_rm.error, "locked"), r_corrupt_rm.error)
	r_corrupt_ov, _ := adoption_restore_apply(Adoption_Restore{id = bak1, force_overwrite = true}, ui)
	testing.expect(t, !r_corrupt_ov.ok && strings.contains(r_corrupt_ov.error, "locked"), r_corrupt_ov.error)

	// One leading UTF-8 BOM is stripped (PR 6 inventory fix), so the lock is parsed and honoured directly.
	bom_locked_md := "\xef\xbb\xbf---\nname: ov-sk\nlocked: true\n---\n\nBOM locked body\n"
	bom_meta, _, bom_fm_ok, _ := skill_parse_frontmatter(bom_locked_md, context.temp_allocator)
	testing.expect(t, bom_fm_ok && bom_meta.locked, "UTF-8 BOM frontmatter parses with its lock")
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", ov_dir), transmute([]u8)bom_locked_md)
	r_bom_rm, _ := skill_remove_apply(Skill_Remove{kind = "deckhand", name = "ov-sk"}, ui)
	testing.expect(t, !r_bom_rm.ok && strings.contains(r_bom_rm.error, "locked"), r_bom_rm.error)
	r_bom_ov, _ := adoption_restore_apply(Adoption_Restore{id = bak1, force_overwrite = true}, ui)
	testing.expect(t, !r_bom_ov.ok && strings.contains(r_bom_ov.error, "locked"), r_bom_ov.error)

	// 4. Replace with an UNLOCKED skill ("Displaced V2") -> force_overwrite succeeds, backs up Displaced V2, restores Original V1 & stats!
	displaced_md := "---\nname: ov-sk\ndescription: Displaced V2\nversion: 2\ncreated_by: user\nstatus: active\nlocked: false\n---\n\nDisplaced V2 body\n"
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", ov_dir), transmute([]u8)displaced_md)
	skills_snapshot_reset_for_test()

	r_ov_ok, _ := adoption_restore_apply(Adoption_Restore{id = bak1, force_overwrite = true}, ui)
	testing.expectf(t, r_ov_ok.ok, "force_overwrite unlocked failed: %s", r_ov_ok.error)
	restored_bytes, _ := os.read_entire_file(fmt.tprintf("%s/SKILL.md", ov_dir), context.temp_allocator)
	testing.expect(t, strings.contains(string(restored_bytes), "Original V1 body"), "original V1 restored")

	// Verify restored usage_count from saved skill-stats.json.
	recs, _ := skills_list_records(context.temp_allocator)
	restored_uses := 0
	for rec in recs {
		if rec.meta.name == "ov-sk" do restored_uses = rec.meta.usage_count
	}
	testing.expect_value(t, restored_uses, 1)

	// Verify displaced V2 was saved as a reversible skill_removed backup in adoption_list!
	al_r, _ := adoption_list_apply(Adoption_List{}, ui)
	al_o := p2b_parse_data(t, al_r)
	found_displaced := false
	for item in al_o["adoptions"].(json.Array) {
		ao := item.(json.Object)
		aid := p2b_str(ao, "id")
		if aid != bak1 && p2b_str(ao, "kind") == "skill_removed" && !p2b_bool(ao, "restored") {
			disp_path := fmt.tprintf("%s/%s/payload/ov-sk/SKILL.md", adoption_backups_root(context.temp_allocator), aid)
			if db, ok := os.read_entire_file(disp_path, context.temp_allocator); ok == nil && strings.contains(string(db), "Displaced V2 body") {
				found_displaced = true
			}
		}
	}
	testing.expect(t, found_displaced, "displaced unlocked skill must be backed up reversibly instead of destroyed")

	chk := run_command(Ledger_Check{id = "skill:ov-sk"}, ui)
	testing.expectf(t, chk.ok && strings.contains(chk.data, `"out_of_band":[]`), "ledger clean after force_overwrite restore: %s", chk.data)
}
