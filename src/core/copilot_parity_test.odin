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
