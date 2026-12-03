package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:testing"
import jg "../jsonguard"

// Verifies Copilot ("copilot") PR 2 parity across scope, Atlas instructions (copilot.md,
// overrides.json, read-only native $COPILOT_HOME & .github/ discovery, copy-only adoption),
// native skill discovery + ~/.agents/skills/ shadow overlap, copilot-plugin & copilot-projects
// skill export + repeated --plugin-dir launch args, skill_record_use, and review extraction.
@(test)
test_copilot_pr2_customization_and_skills_parity :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	defer free_all(context.temp_allocator)

	// 1. Scope normalization accepts "copilot".
	testing.expect_value(t, scope_normalize_harness("copilot"), "copilot")
	testing.expect_value(t, scope_normalize_harness("  COPILOT "), "copilot")

	env := ir_env_begin(t, "copilot-pr2")
	defer ir_env_end(&env)

	prev_home_override := customization_home_override
	fake_home := fmt.tprintf("%s/fake-home", env.root)
	_ = os.make_directory_all(fake_home)
	customization_home_override = fake_home
	defer customization_home_override = prev_home_override

	// Register a fake project to verify project-scoped .github/ discovery.
	proj_dir := fmt.tprintf("%s/demo-proj", env.root)
	_ = os.make_directory_all(fmt.tprintf("%s/.github/instructions/sub", proj_dir))
	_ = os.make_directory_all(fmt.tprintf("%s/.github/skills/proj-cop-sk", proj_dir))
	_ = os.write_entire_file(fmt.tprintf("%s/.github/copilot-instructions.md", proj_dir), transmute([]u8)string("# Repo Copilot Instructions\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/.github/instructions/sub/go.instructions.md", proj_dir), transmute([]u8)string("# Go rules\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/.github/skills/proj-cop-sk/SKILL.md", proj_dir), transmute([]u8)string("---\nname: proj-cop-sk\ndescription: Repo copilot skill\n---\nBody\n"))

	prev_projects := state.projects
	test_projects := make([dynamic]Project, 0, 1, runtime.heap_allocator())
	append(&test_projects, Project{id = 999, name = "demo-proj", cwd = proj_dir})
	state.projects = test_projects
	defer {
		state.projects = prev_projects
		delete(test_projects)
	}

	// Create native ~/.copilot/ instructions & skills + ~/.agents/skills/ shadow skill.
	cop_home := fmt.tprintf("%s/.copilot", fake_home)
	_ = os.make_directory_all(fmt.tprintf("%s/instructions/nested", cop_home))
	_ = os.make_directory_all(fmt.tprintf("%s/skills/cop-native-sk", cop_home))
	_ = os.make_directory_all(fmt.tprintf("%s/.agents/skills/shared-shadow", fake_home))
	native_inst := fmt.tprintf("%s/copilot-instructions.md", cop_home)
	nested_inst := fmt.tprintf("%s/instructions/nested/ts.instructions.md", cop_home)
	_ = os.write_entire_file(native_inst, transmute([]u8)string("- Native Copilot global rule.\n"))
	_ = os.write_entire_file(nested_inst, transmute([]u8)string("- Native nested TS rule.\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/skills/cop-native-sk/SKILL.md", cop_home), transmute([]u8)string("---\nname: cop-native-sk\ndescription: Native copilot skill\n---\nNative body\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/.agents/skills/shared-shadow/SKILL.md", fake_home), transmute([]u8)string("---\nname: shared-shadow\ndescription: Shared agents skill\n---\nShared body\n"))

	ui := Caller{kind = .UI}

	// 2. Instructions_Set & Instructions_Get for "copilot" (append & replace).
	r_g := run_command(Instructions_Set{target = "global", text = "- Global rule.\n"}, ui)
	testing.expect(t, r_g.ok, r_g.error)
	r_c := run_command(Instructions_Set{target = "copilot", mode = "append", text = "- Copilot specific rule.\n"}, ui)
	testing.expect(t, r_c.ok, r_c.error)

	r_get := run_command(Instructions_Get{}, ui)
	testing.expect(t, r_get.ok, r_get.error)
	v_get, jerr := jg.parse_string(r_get.data, allocator = context.temp_allocator)
	testing.expect(t, jerr == nil, "Instructions_Get JSON parses")
	hs := v_get.(json.Object)["harnesses"].(json.Object)
	cop_h := hs["copilot"].(json.Object)
	testing.expect_value(t, string(cop_h["mode"].(json.String)), "append")
	eff := string(cop_h["effective_text"].(json.String))
	testing.expect(t, strings.contains(eff, "Global rule.") && strings.contains(eff, "Copilot specific rule."), eff)

	// Verify read-only discovery of all 4 native Copilot instruction files.
	nfs := cop_h["native_files"].(json.Array)
	testing.expectf(t, len(nfs) == 4, "expected 4 native Copilot instruction files, got %d", len(nfs))
	for nf in nfs {
		nfo := nf.(json.Object)
		testing.expect(t, nfo["read_only"].(json.Boolean) == true, "Copilot native instruction must be read_only")
		testing.expect(t, nfo["can_archive"].(json.Boolean) == false, "Copilot native instruction must not be archivable")
	}

	// 3. Copy-only adoption succeeds; archive_source=true is refused (never writes to ~/.copilot/).
	r_prev := run_command(Instructions_Adopt{source_path = native_inst, target = "copilot"}, ui)
	testing.expect(t, r_prev.ok, r_prev.error)
	v_prev, _ := jg.parse_string(r_prev.data, allocator = context.temp_allocator)
	digest := string(v_prev.(json.Object)["digest"].(json.String))
	testing.expect(t, v_prev.(json.Object)["can_archive"].(json.Boolean) == false, "dry-run reports can_archive=false")

	r_arch := run_command(Instructions_Adopt{source_path = native_inst, target = "copilot", expected_digest = digest, archive_source = true}, ui)
	testing.expect(t, !r_arch.ok && strings.contains(r_arch.error, "read-only"), r_arch.error)
	testing.expect(t, os.is_file(native_inst), "native Copilot file must remain untouched")

	r_copy := run_command(Instructions_Adopt{source_path = native_inst, target = "copilot", mode = "replace", expected_digest = digest, archive_source = false}, ui)
	testing.expect(t, r_copy.ok, r_copy.error)
	testing.expect(t, os.is_file(native_inst), "native Copilot file remains untouched after copy adoption")

	// 4. Skills export (global copilot-plugin + project copilot-projects/<hash>), launch dirs,
	//    repeated --plugin-dir in copilot_args, shadow overlap, and skill_record_use.
	r_sk1 := run_command(Skill_Write{
		op              = "add",
		name            = "shared-shadow",
		description     = "Deckhand global copilot skill",
		body            = "Follow Copilot skill steps.",
		scope_harnesses = "copilot",
	}, ui)
	testing.expect(t, r_sk1.ok, r_sk1.error)

	r_sk2 := run_command(Skill_Write{
		op              = "add",
		name            = "proj-only-cop",
		description     = "Project-scoped copilot skill",
		body            = "Follow project Copilot steps.",
		scope_harnesses = "copilot",
		scope_projects  = proj_dir,
	}, ui)
	testing.expect(t, r_sk2.ok, r_sk2.error)

	exp_root := skills_harness_export_root(context.temp_allocator)
	g_manifest := fmt.tprintf("%s/copilot-plugin/plugin.json", exp_root)
	g_skill := fmt.tprintf("%s/copilot-plugin/skills/shared-shadow/SKILL.md", exp_root)
	testing.expect(t, os.is_file(g_manifest), "copilot-plugin/plugin.json exported")
	testing.expect(t, os.is_file(g_skill), "copilot-plugin/skills/shared-shadow/SKILL.md exported")

	launch_dirs := skills_launch_dirs_for("copilot", proj_dir, context.temp_allocator)
	testing.expectf(t, len(launch_dirs) == 2, "expected global + project copilot plugin dirs, got %d: %v", len(launch_dirs), launch_dirs)

	args, awhy := copilot_args("/usr/local/bin/deckhand-cli", "/tmp/base-plugin", "01a1d0d6-5353-7ff3-9308-ff91070ad530", {"--model", "gpt-5"}, launch_dirs)
	testing.expect_value(t, awhy, "")
	plugin_count := 0
	for a in args {
		if a == "--plugin-dir" do plugin_count += 1
	}
	testing.expect_value(t, plugin_count, 3)

	// Control-char / relative extra plugin dir refused.
	_, bad_ep1 := copilot_args("/usr/local/bin/deckhand-cli", "/tmp/base-plugin", "01a1d0d6-5353-7ff3-9308-ff91070ad530", nil, {"relative/dir"})
	testing.expect(t, bad_ep1 != "", "relative extra plugin dir refused")
	_, bad_ep2 := copilot_args("/usr/local/bin/deckhand-cli", "/tmp/base-plugin", "01a1d0d6-5353-7ff3-9308-ff91070ad530", nil, {"/tmp/bad\ndir"})
	testing.expect(t, bad_ep2 != "", "control-char extra plugin dir refused")

	// Inventory reports native Copilot skills (read-only) and ~/.agents/skills/ shadow overlap for copilot.
	r_inv := run_command(Skills_Inventory{}, ui)
	testing.expect(t, r_inv.ok, r_inv.error)
	testing.expect(t, strings.contains(r_inv.data, `"cop-native-sk"`), "discovers ~/.copilot/skills/cop-native-sk")
	testing.expect(t, strings.contains(r_inv.data, `"proj-cop-sk"`), "discovers .github/skills/proj-cop-sk")
	testing.expect(t, strings.contains(r_inv.data, `"harness":"copilot"`), "reports ~/.agents/skills/ shadow overlap for copilot")

	// Skill_Record_Use accepts harness="copilot".
	r_use := run_command(Skill_Record_Use{name = "shared-shadow", trigger = "agent", harness = "copilot"}, ui)
	testing.expect(t, r_use.ok, r_use.error)

	// 5. Review skill-read extraction & existing-lines collection for Copilot.
	extracted := make([dynamic]string, 0, 4, context.temp_allocator)
	review_extract_skill_read_path(
		"read /data/harness-skills/copilot-plugin/skills/shared-shadow/SKILL.md and /data/harness-skills/copilot-projects/0123456789abcdef/skills/proj-only-cop/SKILL.md",
		&extracted,
		context.temp_allocator,
	)
	testing.expect_value(t, len(extracted), 2)
}

// Regression (Finding 1): both single Skill_Adopt{archive_source = true} AND bulk
// Skills_Adopt_All{archive_source = true} must NEVER move/delete read-only Copilot skills out of
// $COPILOT_HOME/skills/ or <project>/.github/skills/.
@(test)
test_copilot_pr2_bulk_and_single_skill_adopt_read_only :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	defer free_all(context.temp_allocator)

	env := ir_env_begin(t, "copilot-bulk-ro")
	defer ir_env_end(&env)

	real_root := fs_real(env.root)
	if real_root == "" do real_root = env.root

	prev_home_override := customization_home_override
	fake_home := fmt.tprintf("%s/fake-home", real_root)
	_ = os.make_directory_all(fake_home)
	customization_home_override = fake_home
	defer customization_home_override = prev_home_override

	cop_skill_dir := fmt.tprintf("%s/.copilot/skills/cop-home-sk", fake_home)
	cop_skill_md := fmt.tprintf("%s/SKILL.md", cop_skill_dir)
	_ = os.make_directory_all(cop_skill_dir)
	_ = os.write_entire_file(cop_skill_md, transmute([]u8)string("---\nname: cop-home-sk\ndescription: Home Copilot skill\n---\nHome body\n"))

	proj_dir := fmt.tprintf("%s/repo-proj", real_root)
	proj_skill_dir := fmt.tprintf("%s/.github/skills/cop-proj-sk", proj_dir)
	proj_skill_md := fmt.tprintf("%s/SKILL.md", proj_skill_dir)
	_ = os.make_directory_all(proj_skill_dir)
	_ = os.write_entire_file(proj_skill_md, transmute([]u8)string("---\nname: cop-proj-sk\ndescription: Project Copilot skill\n---\nProject body\n"))

	prev_projects := state.projects
	test_projects := make([dynamic]Project, 0, 1, runtime.heap_allocator())
	append(&test_projects, Project{id = 998, name = "repo-proj", cwd = proj_dir})
	state.projects = test_projects
	defer {
		state.projects = prev_projects
		delete(test_projects)
	}

	ui := Caller{kind = .UI}

	// 1. Single Skill_Adopt{archive_source = true} on $COPILOT_HOME/skills/* is refused.
	r_prev := run_command(Skill_Adopt{source_path = cop_skill_dir}, ui)
	testing.expect(t, r_prev.ok, r_prev.error)
	v_prev, jerr1 := jg.parse_string(r_prev.data, allocator = context.temp_allocator)
	testing.expect(t, jerr1 == nil, "Skill_Adopt preview JSON parses")
	testing.expect(t, v_prev.(json.Object)["can_archive"].(json.Boolean) == false, "single preview reports can_archive=false")
	single_digest := string(v_prev.(json.Object)["digest"].(json.String))

	r_arch := run_command(Skill_Adopt{source_path = cop_skill_dir, expected_digest = single_digest, archive_source = true}, ui)
	testing.expect(t, !r_arch.ok && strings.contains(r_arch.error, "read-only"), r_arch.error)
	testing.expect(t, os.is_file(cop_skill_md), "$COPILOT_HOME/skills/cop-home-sk/SKILL.md must remain intact")

	// 2. Bulk Skills_Adopt_All{archive_source = true} adopts copy-only with "archived":false and
	//    leaves both $COPILOT_HOME/skills/* and <proj>/.github/skills/* intact on disk.
	r_bprev := run_command(Skills_Adopt_All{archive_source = true}, ui)
	testing.expect(t, r_bprev.ok, r_bprev.error)
	v_bprev, jerr2 := jg.parse_string(r_bprev.data, allocator = context.temp_allocator)
	testing.expect(t, jerr2 == nil, "Skills_Adopt_All preview JSON parses")
	batch_digest := string(v_bprev.(json.Object)["digest"].(json.String))
	items := v_bprev.(json.Object)["items"].(json.Array)
	testing.expectf(t, len(items) == 2, "expected 2 copilot skills in bulk preview, got %d", len(items))
	for item in items {
		testing.expect(t, item.(json.Object)["can_archive"].(json.Boolean) == false, "bulk preview item must report can_archive=false")
	}

	r_bulk := run_command(Skills_Adopt_All{archive_source = true, expected_digest = batch_digest}, ui)
	testing.expect(t, r_bulk.ok, r_bulk.error)
	v_bulk, jerr3 := jg.parse_string(r_bulk.data, allocator = context.temp_allocator)
	testing.expect(t, jerr3 == nil, "Skills_Adopt_All execute JSON parses")
	adopted := v_bulk.(json.Object)["adopted"].(json.Array)
	testing.expectf(t, len(adopted) == 2, "expected 2 adopted skills, got %d", len(adopted))
	for a in adopted {
		testing.expect(t, a.(json.Object)["archived"].(json.Boolean) == false, "bulk adopt must report archived=false for read-only Copilot skills")
	}
	testing.expect(t, os.is_file(cop_skill_md), "$COPILOT_HOME/skills/cop-home-sk/SKILL.md intact after bulk adopt")
	testing.expect(t, os.is_file(proj_skill_md), "<proj>/.github/skills/cop-proj-sk/SKILL.md intact after bulk adopt")
}

// Regression (Findings 2 & 5): custom $COPILOT_HOME without "/.copilot/" is still protected as
// read-only for Instructions_Adopt & Skill_Adopt (including mixed-case spelling on APFS), while
// unrelated *.instructions.md files outside $COPILOT_HOME and .github/instructions/ are not
// misclassified as Copilot.
@(test)
test_copilot_pr2_custom_copilot_home_read_only_and_classification :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	defer free_all(context.temp_allocator)

	env := ir_env_begin(t, "copilot-custom-home")
	defer ir_env_end(&env)

	real_root := fs_real(env.root)
	if real_root == "" do real_root = env.root

	prev_home_override := customization_home_override
	customization_home_override = ""
	defer customization_home_override = prev_home_override

	old_ch, had_ch := os.lookup_env("COPILOT_HOME", runtime.heap_allocator())
	custom_cop := fmt.tprintf("%s/custom-cop", real_root)
	os.set_env("COPILOT_HOME", custom_cop)
	defer {
		if had_ch do os.set_env("COPILOT_HOME", old_ch)
		else do os.unset_env("COPILOT_HOME")
		delete(old_ch)
	}

	_ = os.make_directory_all(fmt.tprintf("%s/agents", custom_cop))
	_ = os.make_directory_all(fmt.tprintf("%s/instructions", custom_cop))
	_ = os.make_directory_all(fmt.tprintf("%s/skills/foo", custom_cop))
	agent_md := fmt.tprintf("%s/agents/x.agent.md", custom_cop)
	inst_md := fmt.tprintf("%s/instructions/go.md", custom_cop)
	skill_dir := fmt.tprintf("%s/skills/foo", custom_cop)
	skill_md := fmt.tprintf("%s/SKILL.md", skill_dir)
	_ = os.write_entire_file(agent_md, transmute([]u8)string("# Custom agent\n"))
	_ = os.write_entire_file(inst_md, transmute([]u8)string("# Go rules\n"))
	_ = os.write_entire_file(skill_md, transmute([]u8)string("---\nname: foo\ndescription: Custom home skill\n---\nFoo body\n"))

	ui := Caller{kind = .UI}

	// 1. Instructions_Adopt{archive_source = true} on agents/x.agent.md and instructions/go.md refused.
	for src in ([]string{agent_md, inst_md}) {
		rp := run_command(Instructions_Adopt{source_path = src, target = "copilot"}, ui)
		testing.expect(t, rp.ok, rp.error)
		vp, _ := jg.parse_string(rp.data, allocator = context.temp_allocator)
		testing.expect(t, vp.(json.Object)["can_archive"].(json.Boolean) == false, "custom $COPILOT_HOME file must report can_archive=false")
		d := string(vp.(json.Object)["digest"].(json.String))

		ra := run_command(Instructions_Adopt{source_path = src, target = "copilot", expected_digest = d, archive_source = true}, ui)
		testing.expect(t, !ra.ok && strings.contains(ra.error, "read-only"), ra.error)
		testing.expect(t, os.is_file(src), "custom $COPILOT_HOME file must remain untouched on disk")
	}

	// 2. Skill_Adopt{archive_source = true} on skills/foo and mixed-case spelling refused.
	mixed_skill_dir := fmt.tprintf("%s/CUSTOM-COP/SKILLS/foo", real_root)
	testing.expect(t, copilot_path_in_home(mixed_skill_dir), "copilot_path_in_home matches mixed-case custom $COPILOT_HOME")

	skill_cases := make([dynamic]string, 0, 2, context.temp_allocator)
	append(&skill_cases, skill_dir)
	if os.is_dir(mixed_skill_dir) {
		append(&skill_cases, mixed_skill_dir)
	}
	for sdir in skill_cases {
		rp := run_command(Skill_Adopt{source_path = sdir}, ui)
		testing.expect(t, rp.ok, rp.error)
		vp, _ := jg.parse_string(rp.data, allocator = context.temp_allocator)
		testing.expect(t, vp.(json.Object)["can_archive"].(json.Boolean) == false, "custom $COPILOT_HOME skill must report can_archive=false")
		d := string(vp.(json.Object)["digest"].(json.String))

		ra := run_command(Skill_Adopt{source_path = sdir, expected_digest = d, archive_source = true}, ui)
		testing.expect(t, !ra.ok && strings.contains(ra.error, "read-only"), ra.error)
		testing.expect(t, os.is_file(skill_md), "custom $COPILOT_HOME skill must remain untouched on disk")
	}

	// 3. Finding 5: unrelated *.instructions.md outside $COPILOT_HOME and .github/instructions/
	//    is classified as "custom", not "copilot".
	unrelated_dir := fmt.tprintf("%s/user-notes", real_root)
	unrelated_md := fmt.tprintf("%s/team.instructions.md", unrelated_dir)
	_ = os.make_directory_all(unrelated_dir)
	_ = os.write_entire_file(unrelated_md, transmute([]u8)string("# Team notes\n"))
	r_unrel := run_command(Instructions_Adopt{source_path = unrelated_md, target = "global"}, ui)
	testing.expect(t, r_unrel.ok, r_unrel.error)
	if !r_unrel.ok do return
	v_unrel, jerr_u := jg.parse_string(r_unrel.data, allocator = context.temp_allocator)
	testing.expect(t, jerr_u == nil, "unrelated adopt preview JSON parses")
	if jerr_u != nil do return
	testing.expect_value(t, string(v_unrel.(json.Object)["harness"].(json.String)), "custom")
}

// Regression (Finding 3): repo-level Copilot watchers use the ancestor repo dir `d` as their
// scope so sibling Copilot tabs in different subdirectories (/repo/pkg-a and /repo/pkg-b) both
// get marked stale when /repo/.github/copilot-instructions.md changes.
@(test)
test_copilot_pr2_reload_repo_scope_sibling_tabs :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)

	prev_state := state
	defer state = prev_state
	claude_reload_watch_reset()
	defer claude_reload_watch_reset()

	repo, derr := os.make_directory_temp("", "dh-cop-repo-scope-", context.temp_allocator)
	testing.expect(t, derr == nil, "temp repo dir")
	defer os.remove_all(repo)

	pkg_a := fmt.tprintf("%s/pkg-a", repo)
	pkg_b := fmt.tprintf("%s/pkg-b", repo)
	_ = os.make_directory_all(fmt.tprintf("%s/.git", repo))
	_ = os.make_directory_all(fmt.tprintf("%s/.github", repo))
	_ = os.make_directory_all(pkg_a)
	_ = os.make_directory_all(pkg_b)

	inst := fmt.tprintf("%s/.github/copilot-instructions.md", repo)
	_ = os.write_entire_file(inst, transmute([]u8)string("v1\n"))

	state = {}
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	sa := Open_Session{id = 810, agent = .Claude, cwd = pkg_a, tabs = make([dynamic]Tab, context.temp_allocator)}
	append(&sa.tabs, Tab{id = 8101, status = .Running, kind = Claude_Tab{harness = .Copilot}})
	sb := Open_Session{id = 820, agent = .Claude, cwd = pkg_b, tabs = make([dynamic]Tab, context.temp_allocator)}
	append(&sb.tabs, Tab{id = 8201, status = .Running, kind = Claude_Tab{harness = .Copilot}})
	append(&state.open_sessions, sa, sb)

	// Baseline poll builds the watcher for both sibling cwds.
	claude_reload_poll_now(.Copilot)
	testing.expect(t, !state.open_sessions[0].tabs[0].reload.stale, "tab A starts clean")
	testing.expect(t, !state.open_sessions[1].tabs[0].reload.stale, "tab B starts clean")

	// Modify repo-root .github/copilot-instructions.md (different size guarantees stamp change).
	_ = os.write_entire_file(inst, transmute([]u8)string("v2 - updated repo copilot instructions\n"))
	claude_reload_poll_now(.Copilot)

	testing.expect(t, state.open_sessions[0].tabs[0].reload.stale, "tab A in /repo/pkg-a must be marked stale")
	testing.expect(t, state.open_sessions[1].tabs[0].reload.stale, "tab B in /repo/pkg-b must be marked stale")
}
