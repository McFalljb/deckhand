package core

import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import jg "../jsonguard"

@(private = "file")
cba_parse_data :: proc(t: ^testing.T, r: Result) -> json.Object {
	testing.expect(t, r.ok, r.error)
	v, perr := jg.parse_string(r.data, allocator = context.temp_allocator)
	testing.expect(t, perr == nil, "valid JSON result data")
	if o, ok := v.(json.Object); ok do return o
	return nil
}

@(private = "file")
cba_str :: proc(o: json.Object, k: string) -> string {
	if s, ok := o[k].(json.String); ok do return string(s)
	return ""
}

@(private = "file")
cba_bool :: proc(o: json.Object, k: string) -> bool {
	if b, ok := o[k].(json.Boolean); ok do return bool(b)
	return false
}

@(private = "file")
cba_int :: proc(o: json.Object, k: string) -> int {
	if v, ok := o[k].(json.Integer); ok do return int(v)
	if v, ok := o[k].(json.Float); ok do return int(v)
	return 0
}

@(test)
test_customization_symlink_dedup_cleanup_and_restore :: proc(t: ^testing.T) {
	env := ir_env_begin(t, "cust_sym_dedup")
	defer ir_env_end(&env)

	fake_home := fmt.tprintf("%s/home", env.root)
	_ = os.make_directory_all(fmt.tprintf("%s/.pi/agent/skills", fake_home))
	_ = os.make_directory_all(fmt.tprintf("%s/.agents/skills/tdd", fake_home))
	_ = os.make_directory_all(fmt.tprintf("%s/.claude", fake_home))
	_ = os.make_directory_all(fmt.tprintf("%s/.gemini/antigravity/skills", fake_home))

	prev_home := customization_home_override
	customization_home_override = fake_home
	defer customization_home_override = prev_home

	// 1. Native instructions: real ~/.pi/agent/AGENTS.md + symlinks in ~/.claude/CLAUDE.md and ~/.gemini/AGENTS.md.
	pi_agents := fmt.tprintf("%s/.pi/agent/AGENTS.md", fake_home)
	claude_md := fmt.tprintf("%s/.claude/CLAUDE.md", fake_home)
	gem_agents := fmt.tprintf("%s/.gemini/AGENTS.md", fake_home)
	_ = os.write_entire_file(pi_agents, transmute([]u8)string("# Shared rules\n- Keep tests fast.\n"))
	testing.expect(t, posix.symlink(strings.clone_to_cstring(pi_agents, context.temp_allocator), strings.clone_to_cstring(claude_md, context.temp_allocator)) == .OK, "claude symlink")
	testing.expect(t, posix.symlink(strings.clone_to_cstring(pi_agents, context.temp_allocator), strings.clone_to_cstring(gem_agents, context.temp_allocator)) == .OK, "gemini symlink")

	ui := Caller{kind = .UI}
	ig := run_command(Instructions_Get{}, ui)
	testing.expect(t, ig.ok, ig.error)
	ig_obj := cba_parse_data(t, ig)
	hs_obj := ig_obj["harnesses"].(json.Object)
	pi_nat := hs_obj["pi"].(json.Object)["native_files"].(json.Array)
	cl_nat := hs_obj["claude"].(json.Object)["native_files"].(json.Array)
	agy_nat := ig_obj["agy"].(json.Object)["native_files"].(json.Array)

	testing.expect_value(t, len(pi_nat), 1)
	testing.expect_value(t, len(cl_nat), 0)
	testing.expect_value(t, len(agy_nat), 0)
	pi_nf := pi_nat[0].(json.Object)
	testing.expect_value(t, cba_str(pi_nf, "source_path"), pi_agents)
	testing.expect(t, cba_bool(pi_nf, "can_archive"), "canonical path must be archivable")
	lp_arr := pi_nf["linked_paths"].(json.Array)
	testing.expect_value(t, len(lp_arr), 2)

	// Adopt with archive_source=true, cleanup_symlinks=true.
	dry_i := run_command(Instructions_Adopt{source_path = pi_agents, target = "global"}, ui)
	testing.expect(t, dry_i.ok, dry_i.error)
	dry_i_obj := cba_parse_data(t, dry_i)

	exec_i := run_command(Instructions_Adopt{
		source_path      = pi_agents,
		target           = "global",
		archive_source   = true,
		cleanup_symlinks = true,
		expected_digest  = cba_str(dry_i_obj, "digest"),
	}, ui)
	testing.expect(t, exec_i.ok, exec_i.error)
	exec_i_obj := cba_parse_data(t, exec_i)
	adopt_i_id := cba_str(exec_i_obj, "adopt_id")
	testing.expect(t, adopt_i_id != "", "adopt_id returned")
	testing.expect(t, !os.exists(pi_agents), "canonical AGENTS.md archived")
	testing.expect(t, !memory_is_symlink_path(claude_md), "writable claude symlink unlinked")
	testing.expect(t, memory_is_symlink_path(gem_agents), "read-only ~/.gemini symlink must NEVER be touched")
	kept_i := exec_i_obj["kept_symlinks"].(json.Array)
	testing.expect_value(t, len(kept_i), 1)

	// Restore should bring back AGENTS.md AND recreate ~/.claude/CLAUDE.md symlink.
	rest_i := run_command(Adoption_Restore{id = adopt_i_id}, ui)
	testing.expect(t, rest_i.ok, rest_i.error)
	testing.expect(t, os.exists(pi_agents), "canonical AGENTS.md restored")
	testing.expect(t, memory_is_symlink_path(claude_md), "claude symlink recreated on restore")
	testing.expect_value(t, fs_real(claude_md), fs_real(pi_agents))

	// 2. Native skills: symlink in ~/.pi/agent/skills/tdd (scanned FIRST) -> canonical ~/.agents/skills/tdd,
	// plus read-only symlink in ~/.gemini/antigravity/skills/tdd.
	agents_tdd := fmt.tprintf("%s/.agents/skills/tdd", fake_home)
	pi_tdd := fmt.tprintf("%s/.pi/agent/skills/tdd", fake_home)
	gem_tdd := fmt.tprintf("%s/.gemini/antigravity/skills/tdd", fake_home)
	_ = os.write_entire_file(
		fmt.tprintf("%s/SKILL.md", agents_tdd),
		transmute([]u8)string("---\nname: tdd\ndescription: Test driven workflow\n---\n\n1. Write failing test.\n"),
	)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(agents_tdd, context.temp_allocator), strings.clone_to_cstring(pi_tdd, context.temp_allocator)) == .OK, "pi skill symlink")
	testing.expect(t, posix.symlink(strings.clone_to_cstring(agents_tdd, context.temp_allocator), strings.clone_to_cstring(gem_tdd, context.temp_allocator)) == .OK, "gem skill symlink")

	inv := run_command(Skills_Inventory{}, ui)
	testing.expect(t, inv.ok, inv.error)
	inv_obj := cba_parse_data(t, inv)
	nat_sk := inv_obj["native_skills"].(json.Array)
	testing.expect_value(t, len(nat_sk), 1)
	sk0 := nat_sk[0].(json.Object)
	testing.expect_value(t, cba_str(sk0, "source_path"), agents_tdd)
	testing.expect(t, cba_bool(sk0, "can_archive"), "canonical ~/.agents/skills/tdd must be preferred and archivable")
	testing.expect(t, cba_bool(sk0, "also_codex"), "also_codex preserved on canonical ~/.agents/skills item")
	testing.expect_value(t, len(sk0["linked_paths"].(json.Array)), 2)

	// Adopt skill with archive_source=true, cleanup_symlinks=true.
	dry_s := run_command(Skill_Adopt{source_path = agents_tdd}, ui)
	testing.expect(t, dry_s.ok, dry_s.error)
	dry_s_obj := cba_parse_data(t, dry_s)
	exec_s := run_command(Skill_Adopt{
		source_path      = agents_tdd,
		archive_source   = true,
		cleanup_symlinks = true,
		expected_digest  = cba_str(dry_s_obj, "digest"),
	}, ui)
	testing.expect(t, exec_s.ok, exec_s.error)
	exec_s_obj := cba_parse_data(t, exec_s)
	adopt_s_id := cba_str(exec_s_obj, "adopt_id")
	testing.expect(t, !os.exists(agents_tdd), "canonical skill dir archived")
	testing.expect(t, !memory_is_symlink_path(pi_tdd), "pi symlink unlinked")
	testing.expect(t, memory_is_symlink_path(gem_tdd), "agy ~/.gemini skill symlink untouched")

	// Restore recreates skill dir and pi symlink.
	rest_s := run_command(Adoption_Restore{id = adopt_s_id}, ui)
	testing.expect(t, rest_s.ok, rest_s.error)
	testing.expect(t, os.is_dir(agents_tdd), "canonical skill dir restored")
	testing.expect(t, memory_is_symlink_path(pi_tdd), "pi skill symlink recreated on restore")
}

@(test)
test_skills_adopt_all_and_trust_all :: proc(t: ^testing.T) {
	env := ir_env_begin(t, "cust_bulk_adopt")
	defer ir_env_end(&env)

	fake_home := fmt.tprintf("%s/home", env.root)
	alpha_dir := fmt.tprintf("%s/.agents/skills/alpha", fake_home)
	alpha_dup_dir := fmt.tprintf("%s/.claude/skills/alpha", fake_home)
	beta_dir := fmt.tprintf("%s/.codex/skills/beta", fake_home)
	gamma_dir := fmt.tprintf("%s/.gemini/antigravity/skills/gamma", fake_home)
	excl_dir := fmt.tprintf("%s/.claude/skills/excl", fake_home)

	_ = os.make_directory_all(fmt.tprintf("%s/bin", alpha_dir))
	_ = os.make_directory_all(alpha_dup_dir)
	_ = os.make_directory_all(beta_dir)
	_ = os.make_directory_all(gamma_dir)
	_ = os.make_directory_all(excl_dir)

	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", alpha_dir), transmute([]u8)string("---\nname: alpha\ndescription: Alpha skill\n---\n\n1. Run alpha.\n"))
	alpha_bin := fmt.tprintf("%s/bin/run.sh", alpha_dir)
	_ = os.write_entire_file(alpha_bin, transmute([]u8)string("#!/bin/sh\necho ok\n"))
	_ = posix.chmod(strings.clone_to_cstring(alpha_bin, context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR})

	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", alpha_dup_dir), transmute([]u8)string("---\nname: alpha\ndescription: Duplicate claude alpha\n---\n\n1. Different.\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", beta_dir), transmute([]u8)string("---\nname: beta\ndescription: Beta skill\n---\n\n1. Run beta.\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", gamma_dir), transmute([]u8)string("---\nname: gamma\ndescription: Read-only agy skill\n---\n\n1. Run gamma.\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", excl_dir), transmute([]u8)string("---\nname: excl\ndescription: Excluded skill\n---\n\n1. Skip me.\n"))

	prev_home := customization_home_override
	customization_home_override = fake_home
	defer customization_home_override = prev_home

	ui := Caller{kind = .UI}

	// 1. Dry-run preview
	dry := run_command(Skills_Adopt_All{exclude_slugs = "excl"}, ui)
	testing.expect(t, dry.ok, dry.error)
	dry_obj := cba_parse_data(t, dry)
	testing.expect(t, cba_bool(dry_obj, "dry_run"), "dry_run=true")
	testing.expect_value(t, cba_int(dry_obj, "count"), 3)
	batch_digest := cba_str(dry_obj, "digest")
	testing.expect(t, batch_digest != "", "batch digest computed")

	// Verify duplicate_slug and excluded are reported in skipped[]
	sk_arr := dry_obj["skipped"].(json.Array)
	saw_dup := false
	saw_excl := false
	for el in sk_arr {
		so := el.(json.Object)
		if cba_str(so, "reason") == "duplicate_slug" do saw_dup = true
		if cba_str(so, "reason") == "excluded" do saw_excl = true
	}
	testing.expect(t, saw_dup, "duplicate_slug must be reported in skipped[]")
	testing.expect(t, saw_excl, "excluded must be reported in skipped[]")

	// 2. Digest mismatch fails
	bad := run_command(Skills_Adopt_All{expected_digest = "deadbeef", exclude_slugs = "excl"}, ui)
	testing.expect(t, !bad.ok, "mismatched batch digest must fail")

	// 3. Execute bulk adopt with archive_source=true (gamma must stay copy-only and succeed!)
	exec := run_command(Skills_Adopt_All{
		archive_source   = true,
		cleanup_symlinks = true,
		expected_digest  = batch_digest,
		exclude_slugs    = "excl",
	}, ui)
	testing.expect(t, exec.ok, exec.error)
	exec_obj := cba_parse_data(t, exec)
	testing.expect_value(t, cba_int(exec_obj, "adopted_count"), 3)
	testing.expect_value(t, len(exec_obj["failed"].(json.Array)), 0)
	testing.expect(t, !os.exists(alpha_dir), "alpha archived")
	testing.expect(t, !os.exists(beta_dir), "beta archived")
	testing.expect(t, os.exists(gamma_dir), "agy gamma must remain untouched (copy-only)")

	// 4. Modify alpha's sibling asset AND create an agent-authored skill with an untrusted sibling file,
	// then run Skills_Trust_All to trust both atomically.
	sdir := skills_store_dir(context.temp_allocator)
	_ = os.write_entire_file(fmt.tprintf("%s/alpha/bin/run.sh", sdir), transmute([]u8)string("#!/bin/sh\necho updated\n"))
	agent_sk := fmt.tprintf("%s/atlas-helper", sdir)
	_ = os.make_directory_all(fmt.tprintf("%s/scripts", agent_sk))
	_ = os.write_entire_file(
		fmt.tprintf("%s/SKILL.md", agent_sk),
		transmute([]u8)string("---\nname: atlas-helper\ndescription: Agent skill with helper script\nversion: 1\ncreated_by: agent\nstatus: active\n---\n\n1. Run helper.\n\n## Error Recovery\n- Check output.\n"),
	)
	_ = os.write_entire_file(fmt.tprintf("%s/scripts/check.sh", agent_sk), transmute([]u8)string("#!/bin/sh\necho hi\n"))

	// Before trust: atlas-helper must report dirty=true, trusted=false and NOT export check.sh.
	st_before := skill_assets_status("atlas-helper", agent_sk, "agent", context.temp_allocator)
	testing.expect(t, st_before.has_assets, "agent skill has assets")
	testing.expect(t, !st_before.trusted, "agent skill assets untrusted before explicit trust")
	testing.expect(t, st_before.dirty, "agent skill assets must report dirty=true")
	{
		sync.lock(&skills_mu)
		_, _ = skills_sync_harnesses_locked()
		sync.unlock(&skills_mu)
	}
	export_check := fmt.tprintf("%s/harness-skills/pi/atlas-helper/scripts/check.sh", skills_data_base_dir(context.temp_allocator))
	testing.expect(t, !os.exists(export_check), "untrusted agent skill sibling file must NEVER be exported")

	// Run Skills_Trust_All -> trusts both alpha and atlas-helper and exports check.sh!
	trust_all := run_command(Skills_Trust_All{}, ui)
	testing.expect(t, trust_all.ok, trust_all.error)
	ta_obj := cba_parse_data(t, trust_all)
	testing.expect_value(t, cba_int(ta_obj, "trusted_count"), 2)
	testing.expect(t, os.exists(export_check), "explicitly trusted agent skill sibling file must be exported")
}

@(test)
test_customization_agent_authority_and_safety_dial :: proc(t: ^testing.T) {
	env := ir_env_begin(t, "cust_agent_dial")
	defer ir_env_end(&env)

	prev_dial := safety_dial_of(.Atlas_Skills)
	defer {
		_ = run_command(Set_Safety_Dial{area = .Atlas_Skills, level = prev_dial}, Caller{kind = .Internal})
	}

	ui := Caller{kind = .UI}
	panel := Caller{kind = .Panel, tab_id = 42}
	ctl := Caller{kind = .Control}
	mod_all := Caller{kind = .Mod, mod_id = "evil-mod", mod_caps = MOD_CAPS_ALL}
	hub := Caller{kind = .UI, hub = true}
	web := Caller{kind = .UI, web = true}

	// 1. .Mod, hub, and web are ALWAYS refused on all 7 customization mutation commands.
	mut_cmds := [7]Command{
		Instructions_Set{target = "global", text = string("- Test\n")},
		Instructions_Adopt{source_path = "/tmp/nonexistent.md", target = "global", expected_digest = "abc"},
		Skill_Set_Scope{name = "demo", harnesses = string("pi")},
		Skill_Trust_Assets{name = "demo"},
		Skill_Adopt{source_path = "/tmp/nonexistent", expected_digest = "abc"},
		Skills_Adopt_All{expected_digest = "abc"},
		Skills_Trust_All{},
	}
	for cmd in mut_cmds {
		testing.expect(t, !run_command(cmd, mod_all).ok, fmt.tprintf(".Mod must be refused on %s", command_type(cmd)))
		testing.expect(t, !run_command(cmd, hub).ok, fmt.tprintf("hub must be refused on %s", command_type(cmd)))
		testing.expect(t, !run_command(cmd, web).ok, fmt.tprintf("web must be refused on %s", command_type(cmd)))
	}
	testing.expect(t, !run_command(Instructions_Get{}, mod_all).ok, ".Mod refused on Instructions_Get")
	testing.expect(t, !run_command(Skills_Inventory{}, mod_all).ok, ".Mod refused on Skills_Inventory")
	testing.expect(t, !run_command(Adoption_List{}, mod_all).ok, ".Mod refused on Adoption_List")

	// 2. Under Balanced dial: local agent queues a "customization" proposal in Inbox;
	// local user Proposal_Approve executes it with .Internal authority.
	_ = run_command(Set_Safety_Dial{area = .Atlas_Skills, level = .Balanced}, Caller{kind = .Internal})
	q_res := run_command(Instructions_Set{target = "global", text = string("- Agent proposed global rule.\n")}, panel)
	testing.expect(t, q_res.ok, q_res.error)
	q_obj := cba_parse_data(t, q_res)
	testing.expect(t, cba_bool(q_obj, "queued"), "must return queued=true under Balanced")
	prop_id := cba_str(q_obj, "proposal_id")
	testing.expect(t, prop_id != "", "proposal_id returned")

	// Verify file was NOT written yet.
	ig_before := cba_parse_data(t, run_command(Instructions_Get{}, ui))
	testing.expect(t, !cba_bool(ig_before["global"].(json.Object), "exists"), "AGENTS.md must not exist before approval")

	// Verify proposal appears in Proposal_List with kind == "customization".
	pl := cba_parse_data(t, run_command(Proposal_List{}, ui))
	props := pl["proposals"].(json.Array)
	found_prop := false
	for item in props {
		po := item.(json.Object)
		if cba_str(po, "id") == prop_id {
			testing.expect_value(t, cba_str(po, "kind"), "customization")
			testing.expect_value(t, cba_str(po, "custom_cmd_type"), "instructions_set")
			found_prop = true
		}
	}
	testing.expect(t, found_prop, "customization proposal present in Inbox")

	// Approve by local user -> applies Instructions_Set!
	app_res := run_command(Proposal_Approve{id = prop_id}, ui)
	testing.expect(t, app_res.ok, app_res.error)
	ig_after := cba_parse_data(t, run_command(Instructions_Get{}, ui))
	g_after := ig_after["global"].(json.Object)
	testing.expect(t, cba_bool(g_after, "exists"), "AGENTS.md must exist after approval")
	testing.expect(t, strings.contains(cba_str(g_after, "text"), "Agent proposed global rule."), "approved text written")

	// 3. Under Free dial: local agent executes directly without queuing!
	_ = run_command(Set_Safety_Dial{area = .Atlas_Skills, level = .Free}, Caller{kind = .Internal})
	free_res := run_command(Instructions_Set{target = "pi", mode = "append", text = string("- Free dial direct.\n")}, ctl)
	testing.expect(t, free_res.ok, free_res.error)
	free_obj := cba_parse_data(t, free_res)
	testing.expect(t, !cba_bool(free_obj, "queued"), "must execute directly under Free dial")
	testing.expect_value(t, cba_str(free_obj, "mode"), "append")
	testing.expect_value(t, instruction_override_mode("pi"), Instruction_Override_Mode.Append)
}
