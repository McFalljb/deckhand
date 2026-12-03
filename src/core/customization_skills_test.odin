package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:time"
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
	raw_payload := fmt.tprintf(
		`{{"lessons":[],"skills":[],"skill_patches":[{{"name":"aaa-user-skill-00","op":"append_step","text":"2. Extra step.","base_version":1,"base_hash_prefix":%q,"why":"test"}}]}}`,
		user_hash,
	)
	run := Review_Async_Run{
		run_dir         = run_dir,
		meta_path       = fmt.tprintf("%s/meta.json", run_dir),
		applied_path    = fmt.tprintf("%s/applied.json", run_dir),
		stdout_raw      = raw_payload,
		surfaced_skills = []string{"aaa-user-skill-00"},
	}
	review_apply_run_proposals(&run)
	applied_json, _, _ := memory_read_text_nofollow(run.applied_path, context.temp_allocator)
	testing.expect(t, strings.contains(applied_json, "does not allow automatic Atlas patches"), applied_json)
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
skills_inventory_native_dedup_byte_identical_no_hash :: proc(t: ^testing.T) {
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
	hashes_before := skill_asset_hash_count_for_test()
	walks_before := skill_asset_walk_count_for_test()
	ui := Caller{kind = .UI}
	r, _ := skills_inventory_apply(Skills_Inventory{}, ui)
	hashes_delta := skill_asset_hash_count_for_test() - hashes_before
	walks_delta := skill_asset_walk_count_for_test() - walks_before
	testing.expectf(t, r.ok, "skills_inventory failed: %s", r.error)

	// Byte-identical JSON captured from unmodified code before this optimization.
	expected_json := `{"deckhand_skills":[],"native_skills":[{"name":"bad-cred-sk","description":"Has secret","harness":"pi","also_codex":false,"account":"default","source_path":"<HOME>/.pi/agent/skills/bad-cred-sk","is_symlink":false,"has_symlink_ancestor":false,"can_archive":true,"file_count":0,"asset_files":[],"linked_paths":[],"already_in_deckhand":false},{"name":"bad-sym-sk","description":"Has symlink asset","harness":"pi","also_codex":false,"account":"default","source_path":"<HOME>/.pi/agent/skills/bad-sym-sk","is_symlink":false,"has_symlink_ancestor":false,"can_archive":true,"file_count":0,"asset_files":[],"linked_paths":[],"already_in_deckhand":false},{"name":"multi-tool","description":"Multi-file native skill","harness":"pi","also_codex":true,"account":"default","source_path":"<HOME>/.agents/skills/multi-tool","is_symlink":false,"has_symlink_ancestor":false,"can_archive":true,"file_count":3,"asset_files":["references/notes.txt","scripts/run.sh","templates/prompt.md"],"linked_paths":["<HOME>/.pi/agent/skills/multi-tool","<HOME>/.claude/skills/multi-tool"],"already_in_deckhand":false}]}`
	norm, _ := strings.replace_all(r.data, fake_home, "<HOME>", context.temp_allocator)
	testing.expect_value(t, norm, expected_json)

	// Native inventory must never invoke asset hashing and must walk each real skill directory once
	// (3 unique real skill dirs: bad-cred-sk, bad-sym-sk, multi-tool; multi-tool reached via 3 roots).
	testing.expect_value(t, hashes_delta, 0)
	testing.expect_value(t, walks_delta, 3)

	// Verify skill_scan_assets still hashes when called for trust/adopt decisions.
	scan, serr := skill_scan_assets(ag_dir, context.temp_allocator)
	testing.expect_value(t, serr, "")
	testing.expect_value(t, len(scan.files), 3)
	testing.expect(t, scan.manifest_sha256 != "", "skill_scan_assets still computes manifest_sha256")
	testing.expect(t, skill_asset_hash_count_for_test() > hashes_before, "skill_scan_assets invokes hashing")
}

@(test)
skills_inventory_multi_root_perf :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)

	env := ir_env_begin(t, "inv-perf")
	defer ir_env_end(&env)

	fake_home := fmt.tprintf("%s/home", env.root)
	ag_root := fmt.tprintf("%s/.agents/skills", fake_home)
	pi_root := fmt.tprintf("%s/.pi/agent/skills", fake_home)
	cl_root := fmt.tprintf("%s/.claude/skills", fake_home)
	os.make_directory_all(ag_root)
	os.make_directory_all(pi_root)
	os.make_directory_all(cl_root)

	old_home := customization_home_override
	customization_home_override = fake_home
	defer customization_home_override = old_home

	// 40 multi-file skills in ~/.agents/skills, symlinked from ~/.pi/agent/skills and ~/.claude/skills (120 raw entries).
	payload := strings.repeat("0123456789abcdef\n", 512, context.temp_allocator) // ~8.7 KB per asset
	for i in 0 ..< 40 {
		slug := fmt.tprintf("skill-%02d", i)
		sdir := fmt.tprintf("%s/%s", ag_root, slug)
		os.make_directory_all(fmt.tprintf("%s/scripts", sdir))
		os.make_directory_all(fmt.tprintf("%s/templates", sdir))
		os.make_directory_all(fmt.tprintf("%s/references", sdir))
		_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", sdir), transmute([]u8)fmt.tprintf("---\nname: %s\ndescription: Skill %02d description\n---\nBody for %s\n", slug, i, slug))
		_ = os.write_entire_file(fmt.tprintf("%s/scripts/run.sh", sdir), transmute([]u8)payload)
		_ = os.write_entire_file(fmt.tprintf("%s/templates/a.md", sdir), transmute([]u8)payload)
		_ = os.write_entire_file(fmt.tprintf("%s/templates/b.md", sdir), transmute([]u8)payload)
		_ = os.write_entire_file(fmt.tprintf("%s/references/spec.md", sdir), transmute([]u8)payload)
		_ = posix.symlink(
			strings.clone_to_cstring(sdir, context.temp_allocator),
			strings.clone_to_cstring(fmt.tprintf("%s/%s", pi_root, slug), context.temp_allocator),
		)
		_ = posix.symlink(
			strings.clone_to_cstring(sdir, context.temp_allocator),
			strings.clone_to_cstring(fmt.tprintf("%s/%s", cl_root, slug), context.temp_allocator),
		)
	}

	skills_snapshot_reset_for_test()
	ui := Caller{kind = .UI}
	best_cpu := time.Duration(1 << 62)
	for _ in 0 ..< 5 {
		runtime.DEFAULT_TEMP_ALLOCATOR_TEMP_GUARD()
		hashes_before := skill_asset_hash_count_for_test()
		walks_before := skill_asset_walk_count_for_test()
		t_cpu := thread_cpu_now()
		r, _ := skills_inventory_apply(Skills_Inventory{}, ui)
		d_cpu := thread_cpu_since(t_cpu)
		testing.expectf(t, r.ok && len(r.data) > 0, "skills_inventory failed: %s", r.error)
		testing.expect_value(t, skill_asset_hash_count_for_test() - hashes_before, 0)
		testing.expect_value(t, skill_asset_walk_count_for_test() - walks_before, 40)
		best_cpu = min(best_cpu, d_cpu)
	}
	// Budget sized for unoptimized unit tests with full per-visit credential checks (~406 ms unopt, ~225 ms -o:speed).
	on_ci := os.get_env("CI", context.temp_allocator) != ""
	limit := on_ci ? 800 * time.Millisecond : 500 * time.Millisecond
	perf_expect(t, "skills_inventory_multi_root_perf: 40 multi-file skills across 3 roots, best of 5", best_cpu, limit)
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
	defer delete(state.settings.claude_accounts)
	append(&state.settings.claude_accounts, Claude_Account_Setting{label = "work", dir = dir_2d})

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
