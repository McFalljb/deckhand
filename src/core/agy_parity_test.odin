package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:testing"
import "core:time"
import jg "../jsonguard"

// Verifies tokens_load round-trip (save, load, adopt) for Held_Kind.Agy.
@(test)
test_tokens_load_agy_round_trip :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)

	tmp := fmt.tprintf("%s/dh-agy-tok-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec)
	_ = os.make_directory_all(tmp)
	defer os.remove_all(tmp)

	tpath := fmt.tprintf("%s/tokens.json", tmp)
	key: [MACFILE_KEY_LEN]u8
	for i in 0 ..< MACFILE_KEY_LEN do key[i] = u8(0x30 + i)

	// 1. Enable persistence, bind an .Agy held terminal, flush tokens.json.
	loaded0, why0 := socket_tokens_enable(tpath, key[:])
	defer socket_tokens_disable(true)
	testing.expect(t, !loaded0 && why0 == "missing", "fresh tokens.json is missing")

	socket_tokens_bind(901, 77, Held_Start{kind = .Agy})
	testing.expect(t, os.is_file(tpath), "tokens.json written")

	// 2. Simulate core restart: disable (without deleting file) and reload tokens.json.
	socket_tokens_disable(false)
	loaded1, why1 := socket_tokens_enable(tpath, key[:])
	testing.expectf(t, loaded1, "tokens_load must accept kind=agy (got why=%q)", why1)

	st, found := socket_tokens_start_of(77)
	testing.expect(t, found, "held terminal 77 loaded")
	testing.expect_value(t, st.kind, Held_Kind.Agy)

	// 3. Adopt terminal 77 into a new tab id and confirm it stays .Agy.
	_ = socket_tokens_adopt(77, 902)
	st2, found2 := socket_tokens_start_of(77)
	testing.expect(t, found2, "adopted terminal 77 tracked")
	testing.expect_value(t, st2.kind, Held_Kind.Agy)
}

// Verifies full Antigravity ("agy") harness parity across scope, instructions, skills export,
// plugin hooks.json format, managed profile symlink safety, skill_record_use, and reload watchers.
@(test)
test_agy_full_harness_parity :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)

	// 1. Scope normalization accepts "agy".
	testing.expect_value(t, scope_normalize_harness("agy"), "agy")
	testing.expect_value(t, scope_normalize_harness("  AGY "), "agy")

	env := ir_env_begin(t, "agy-parity")
	defer ir_env_end(&env)

	prev_home_override := customization_home_override
	fake_home := fmt.tprintf("%s/fake-home", env.root)
	_ = os.make_directory_all(fake_home)
	customization_home_override = fake_home
	defer customization_home_override = prev_home_override

	ui := Caller{kind = .UI}

	// 2. Instructions_Set & Instructions_Get for "agy" (global + agy.md append/replace).
	r_g := run_command(Instructions_Set{target = "global", text = "- Global rule.\n"}, ui)
	testing.expect(t, r_g.ok, r_g.error)
	r_a := run_command(Instructions_Set{target = "agy", mode = "append", text = "- Agy specific rule.\n"}, ui)
	testing.expect(t, r_a.ok, r_a.error)

	r_get := run_command(Instructions_Get{}, ui)
	testing.expect(t, r_get.ok, r_get.error)
	v_get, jerr := jg.parse_string(r_get.data, allocator = context.temp_allocator)
	testing.expect(t, jerr == nil, "Instructions_Get JSON parses")
	hs := v_get.(json.Object)["harnesses"].(json.Object)
	agy_h := hs["agy"].(json.Object)
	testing.expect_value(t, string(agy_h["mode"].(json.String)), "append")
	eff := string(agy_h["effective_text"].(json.String))
	testing.expect(t, strings.contains(eff, "Global rule."), "agy effective_text includes global AGENTS.md")
	testing.expect(t, strings.contains(eff, "Agy specific rule."), "agy effective_text includes agy.md")

	// 3. Even with 0 agy skills, skills_sync_harnesses_locked ALWAYS creates agy-plugin/{plugin.json,hooks.json}.
	{
		sync.lock(&skills_mu)
		_, sync_err := skills_sync_harnesses_locked()
		sync.unlock(&skills_mu)
		testing.expect_value(t, sync_err, "")
	}
	exp_root := skills_harness_export_root(context.temp_allocator)
	pjson_path := fmt.tprintf("%s/agy-plugin/plugin.json", exp_root)
	hjson_path := fmt.tprintf("%s/agy-plugin/hooks.json", exp_root)
	testing.expect(t, os.is_file(pjson_path), "agy-plugin/plugin.json always written")
	testing.expect(t, os.is_file(hjson_path), "agy-plugin/hooks.json always written")

	// Verify hooks.json matches Antigravity's exact schema: SessionStart flat array, PostToolUse grouped matcher/hooks.
	hraw, hok, _ := memory_read_text_nofollow(hjson_path, context.temp_allocator)
	testing.expect(t, hok, "hooks.json readable")
	hv, herr := jg.parse_string(hraw, allocator = context.temp_allocator)
	testing.expect(t, herr == nil, "hooks.json valid JSON")
	dm := hv.(json.Object)["deckhand-memory"].(json.Object)
	ss := dm["SessionStart"].(json.Array)
	testing.expect_value(t, len(ss), 1)
	testing.expect(t, strings.contains(string(ss[0].(json.Object)["command"].(json.String)), "agy-session-start"), "SessionStart hook command")
	ptu := dm["PostToolUse"].(json.Array)
	testing.expect_value(t, len(ptu), 1)
	ptu_group := ptu[0].(json.Object)
	testing.expect_value(t, string(ptu_group["matcher"].(json.String)), "read_file|view_file")
	ptu_hooks := ptu_group["hooks"].(json.Array)
	testing.expect_value(t, len(ptu_hooks), 1)
	testing.expect(t, strings.contains(string(ptu_hooks[0].(json.Object)["command"].(json.String)), "agy-post-tool-use"), "PostToolUse hook command")

	// 4. Active global & project-scoped agy skills export to agy-plugin/skills/ and agy-projects/<hash>/skills/.
	proj_dir := fmt.tprintf("%s/repo-agy", env.root)
	_ = os.make_directory_all(proj_dir)
	real_proj := fs_real(proj_dir)
	phash := skill_project_hash(skills_canonical_cwd(real_proj, context.temp_allocator), context.temp_allocator)

	w1 := run_command(Skill_Write{
		op              = "add",
		name            = "agy-global-skill",
		description     = "Global agy skill",
		body            = "1. Run global agy check.\n",
		scope_harnesses = "agy",
	}, ui)
	testing.expect(t, w1.ok, w1.error)

	w2 := run_command(Skill_Write{
		op              = "add",
		name            = "agy-proj-skill",
		description     = "Project agy skill",
		body            = "1. Run project agy check.\n",
		scope_harnesses = "agy",
		scope_projects  = real_proj,
	}, ui)
	testing.expect(t, w2.ok, w2.error)

	testing.expect(t, os.is_file(fmt.tprintf("%s/agy-plugin/skills/agy-global-skill/SKILL.md", exp_root)), "global agy skill exported")
	testing.expect(t, os.is_file(fmt.tprintf("%s/agy-projects/%s/skills/agy-proj-skill/SKILL.md", exp_root, phash)), "project agy skill exported")

	// skills_agy_project_catalog includes only project-scoped agy skill.
	cat := skills_agy_project_catalog(real_proj, SKILL_CODEX_CATALOG_DEFAULT_UTF16, context.temp_allocator)
	testing.expect(t, strings.contains(cat, "<deckhand_project_skills>"), "project catalog tag")
	testing.expect(t, strings.contains(cat, "agy-proj-skill"), "project catalog contains project skill")
	testing.expect(t, !strings.contains(cat, "agy-global-skill"), "project catalog excludes global plugin skill")

	// 5. Skill_Record_Use accepts harness = "agy".
	ru := run_command(Skill_Record_Use{name = "agy-global-skill", trigger = "agent", harness = "agy"}, ui)
	testing.expect(t, ru.ok, ru.error)

	// 6. agy_sync_profile_plugin_link links ONLY inside managed agy_profiles_root(), NEVER inside ~/.gemini/.
	managed_prof := fmt.tprintf("%s/default", agy_profiles_root())
	_ = os.make_directory_all(managed_prof)
	testing.expect(t, agy_sync_profile_plugin_link(managed_prof), "managed profile symlink created")
	link_p := fmt.tprintf("%s/config/plugins/deckhand-skills", managed_prof)
	testing.expect(t, memory_is_symlink_path(link_p), "deckhand-skills symlink exists")
	testing.expect(t, os.is_file(fmt.tprintf("%s/hooks.json", link_p)), "symlink resolves to agy-plugin")

	user_gemini := fmt.tprintf("%s/.gemini", fake_home)
	_ = os.make_directory_all(user_gemini)
	testing.expect(t, !agy_sync_profile_plugin_link(user_gemini), "MUST refuse ~/.gemini/ user folder")
	testing.expect(t, !os.exists(fmt.tprintf("%s/config/plugins/deckhand-skills", user_gemini)), "no symlink in ~/.gemini/")

	// 7. claude_reload_build(.Agy) watches agy.md, agy-plugin/skills, agy-plugin/hooks.json, and agy-projects/<hash>/skills.
	claude_reload_build([]string{real_proj}, .Agy)
	defer claude_reload_build({}, .Agy)
	agy_srcs := claude_reload_sources_for_test(.Agy)
	idir := rule_instructions_dir(context.temp_allocator)
	_, found_agy_md := agy_srcs[fmt.tprintf("%s/agy.md", idir)]
	_, found_agy_skills := agy_srcs[fmt.tprintf("%s/agy-plugin/skills/", exp_root)]
	_, found_agy_proj := agy_srcs[fmt.tprintf("%s/agy-projects/%s/skills/", exp_root, phash)]
	testing.expect(t, found_agy_md, "claude_reload_build(.Agy) watches instructions/agy.md")
	testing.expect(t, found_agy_skills, "claude_reload_build(.Agy) watches harness-skills/agy-plugin/skills")
	testing.expect(t, found_agy_proj, "claude_reload_build(.Agy) watches harness-skills/agy-projects/<hash>/skills")
}
