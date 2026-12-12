package core

import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:path/filepath"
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
	testing.expect(t, !memory_is_symlink_path(gem_agents), "writable ~/.gemini symlink unlinked on cleanup_symlinks")
	_, has_kept := exec_i_obj["kept_symlinks"]
	testing.expect(t, !has_kept, "no kept_symlinks when ~/.gemini symlink is cleaned up")

	// Restore should bring back AGENTS.md AND recreate ~/.claude/CLAUDE.md and ~/.gemini/AGENTS.md symlinks.
	rest_i := run_command(Adoption_Restore{id = adopt_i_id}, ui)
	testing.expect(t, rest_i.ok, rest_i.error)
	testing.expect(t, os.exists(pi_agents), "canonical AGENTS.md restored")
	testing.expect(t, memory_is_symlink_path(claude_md), "claude symlink recreated on restore")
	testing.expect_value(t, fs_real(claude_md), fs_real(pi_agents))
	testing.expect(t, memory_is_symlink_path(gem_agents), "gemini symlink recreated on restore")
	testing.expect_value(t, fs_real(gem_agents), fs_real(pi_agents))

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
	testing.expect(t, !memory_is_symlink_path(gem_tdd), "agy ~/.gemini skill symlink unlinked on cleanup_symlinks")

	// Restore recreates skill dir, pi symlink, and ~/.gemini skill symlink.
	rest_s := run_command(Adoption_Restore{id = adopt_s_id}, ui)
	testing.expect(t, rest_s.ok, rest_s.error)
	testing.expect(t, os.is_dir(agents_tdd), "canonical skill dir restored")
	testing.expect(t, memory_is_symlink_path(pi_tdd), "pi skill symlink recreated on restore")
	testing.expect(t, memory_is_symlink_path(gem_tdd), "gemini skill symlink recreated on restore")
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
	testing.expect(t, !os.exists(gamma_dir), "agy gamma archived with full agy parity")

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
	hub := Caller{kind = .UI, hub = true}

	// 1. a hub passes the gate (.Mod and web do not: tests/authority/matrix.golden) and is refused
	// on all 7 customization mutation commands.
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
		testing.expect(t, !run_command(cmd, hub).ok, fmt.tprintf("hub must be refused on %s", command_type(cmd)))
	}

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

	// Verify ledger recorded who == "agent_direct" for Free-dial agent execution.
	ll := cba_parse_data(t, run_command(Ledger_List{}, ui))
	saw_agent_direct := false
	if ents, ok := ll["entries"].(json.Array); ok {
		for e in ents {
			eo := e.(json.Object)
			if cba_str(eo, "id") == "rule:global/pi.md" && cba_str(eo, "who") == "agent_direct" {
				saw_agent_direct = true
			}
		}
	}
	testing.expect(t, saw_agent_direct, "Free-dial agent mutation must record who=agent_direct in ledger")

	// Verify agent adopting a skill outside writable harness dirs gets created_by="agent".
	ext_sk := fmt.tprintf("%s/ext-skill", env.root)
	_ = os.make_directory_all(ext_sk)
	_ = os.write_entire_file(
		fmt.tprintf("%s/SKILL.md", ext_sk),
		transmute([]u8)string("---\nname: ext-skill\ndescription: External skill\n---\n\n1. Do work.\n"),
	)
	ext_dry := cba_parse_data(t, run_command(Skill_Adopt{source_path = ext_sk}, ctl))
	ext_exec := run_command(Skill_Adopt{source_path = ext_sk, expected_digest = cba_str(ext_dry, "digest")}, ctl)
	testing.expect(t, ext_exec.ok, ext_exec.error)
	inv_ext := cba_parse_data(t, run_command(Skills_Inventory{}, ui))
	saw_ext_agent := false
	for el in inv_ext["deckhand_skills"].(json.Array) {
		so := el.(json.Object)
		if cba_str(so, "name") == "ext-skill" {
			testing.expect_value(t, cba_str(so, "created_by"), "agent")
			saw_ext_agent = true
		}
	}
	testing.expect(t, saw_ext_agent, "agent-adopted skill from non-harness path must have created_by=agent")

	// 4. WEB_REFUSED must refuse all 7 customization mutation commands on web_may_run.
	for cmd_name in ([7]string{
		"instructions_set",
		"instructions_adopt",
		"skill_set_scope",
		"skill_trust_assets",
		"skill_adopt",
		"skills_adopt_all",
		"skills_trust_all",
	}) {
		testing.expect(t, !web_may_run(cmd_name, .Own_Session), fmt.tprintf("web_may_run must refuse %s", cmd_name))
	}
}

@(test)
test_customization_symlinks_multihop_order_and_dotfiles_parent :: proc(t: ^testing.T) {
	env := ir_env_begin(t, "cust_sym_edge")
	defer ir_env_end(&env)

	fake_home := fmt.tprintf("%s/home", env.root)
	dotfiles := fmt.tprintf("%s/dotfiles", env.root)
	_ = os.make_directory_all(fmt.tprintf("%s/.pi/agent/skills", fake_home))
	_ = os.make_directory_all(fmt.tprintf("%s/.claude/skills/chain", fake_home))
	_ = os.make_directory_all(fmt.tprintf("%s/.codex/skills", fake_home))
	_ = os.make_directory_all(fmt.tprintf("%s/codex_dot", dotfiles))

	prev_home := customization_home_override
	customization_home_override = fake_home
	defer customization_home_override = prev_home

	ui := Caller{kind = .UI}

	// 1. Instruction symlink-before-real scan order:
	// ~/.pi/agent/AGENTS.md (scanned first) -> ~/.claude/CLAUDE.md (real file).
	claude_md := fmt.tprintf("%s/.claude/CLAUDE.md", fake_home)
	pi_md := fmt.tprintf("%s/.pi/agent/AGENTS.md", fake_home)
	_ = os.write_entire_file(claude_md, transmute([]u8)string("# Claude canonical\n- Rule 1.\n"))
	testing.expect(t, posix.symlink(strings.clone_to_cstring(claude_md, context.temp_allocator), strings.clone_to_cstring(pi_md, context.temp_allocator)) == .OK, "pi->claude symlink")

	ig := cba_parse_data(t, run_command(Instructions_Get{}, ui))
	hs := ig["harnesses"].(json.Object)
	testing.expect_value(t, len(hs["pi"].(json.Object)["native_files"].(json.Array)), 0)
	cl_arr := hs["claude"].(json.Object)["native_files"].(json.Array)
	testing.expect_value(t, len(cl_arr), 1)
	cl_nf := cl_arr[0].(json.Object)
	testing.expect_value(t, cba_str(cl_nf, "source_path"), claude_md)
	testing.expect(t, cba_bool(cl_nf, "can_archive"), "real claude file must be preferred over earlier-scanned pi symlink")
	testing.expect_value(t, len(cl_nf["linked_paths"].(json.Array)), 1)

	// 2. Multi-hop skill symlink chain:
	// ~/.codex/skills/chain -> ~/.pi/agent/skills/chain -> ~/.claude/skills/chain (real dir).
	claude_chain := fmt.tprintf("%s/.claude/skills/chain", fake_home)
	pi_chain := fmt.tprintf("%s/.pi/agent/skills/chain", fake_home)
	codex_chain := fmt.tprintf("%s/.codex/skills/chain", fake_home)
	_ = os.write_entire_file(
		fmt.tprintf("%s/SKILL.md", claude_chain),
		transmute([]u8)string("---\nname: chain\ndescription: Multi-hop chain skill\n---\n\n1. Step.\n"),
	)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(claude_chain, context.temp_allocator), strings.clone_to_cstring(pi_chain, context.temp_allocator)) == .OK, "pi->claude chain")
	testing.expect(t, posix.symlink(strings.clone_to_cstring(pi_chain, context.temp_allocator), strings.clone_to_cstring(codex_chain, context.temp_allocator)) == .OK, "codex->pi chain")

	// Also add an active Deckhand skill named "chain" briefly to verify cross-harness pi_native_wins after dedup!
	sdir := skills_store_dir(context.temp_allocator)
	dh_chain := fmt.tprintf("%s/chain", sdir)
	_ = os.make_directory_all(dh_chain)
	_ = os.write_entire_file(
		fmt.tprintf("%s/SKILL.md", dh_chain),
		transmute([]u8)string("---\nname: chain\ndescription: Deckhand chain\nversion: 1\ncreated_by: user\nstatus: active\n---\n\n1. Deckhand step.\n"),
	)
	{
		sync.lock(&skills_mu)
		skills_snapshot_invalidate_locked()
		sync.unlock(&skills_mu)
	}

	inv := cba_parse_data(t, run_command(Skills_Inventory{}, ui))
	nat_arr := inv["native_skills"].(json.Array)
	testing.expect_value(t, len(nat_arr), 1)
	testing.expect_value(t, cba_str(nat_arr[0].(json.Object), "source_path"), claude_chain)
	testing.expect_value(t, len(nat_arr[0].(json.Object)["linked_paths"].(json.Array)), 2)

	// Verify shadowed_by preserves pi_native_wins=true even though native_skills deduplicated to claude!
	saw_pi_win := false
	for el in inv["deckhand_skills"].(json.Array) {
		so := el.(json.Object)
		if cba_str(so, "name") == "chain" {
			for sh in so["shadowed_by"].(json.Array) {
				sho := sh.(json.Object)
				if cba_str(sho, "harness") == "pi" && cba_bool(sho, "pi_native_wins") {
					saw_pi_win = true
				}
			}
		}
	}
	testing.expect(t, saw_pi_win, "shadowed_by must preserve pi_native_wins=true after native_skills dedup")

	// Remove Deckhand chain so we can adopt and test multi-hop cleanup + restore.
	_ = adoption_remove_recursive_nofollow(dh_chain)
	{
		sync.lock(&skills_mu)
		skills_snapshot_invalidate_locked()
		sync.unlock(&skills_mu)
	}

	dry_c := cba_parse_data(t, run_command(Skill_Adopt{source_path = claude_chain}, ui))
	exec_c := cba_parse_data(t, run_command(Skill_Adopt{
		source_path      = claude_chain,
		archive_source   = true,
		cleanup_symlinks = true,
		expected_digest  = cba_str(dry_c, "digest"),
	}, ui))
	testing.expect(t, !os.exists(claude_chain), "canonical chain archived")
	testing.expect(t, !memory_is_symlink_path(pi_chain), "pi hop unlinked")
	testing.expect(t, !memory_is_symlink_path(codex_chain), "codex hop unlinked")
	rest_c := run_command(Adoption_Restore{id = cba_str(exec_c, "adopt_id")}, ui)
	testing.expect(t, rest_c.ok, rest_c.error)
	testing.expect(t, os.is_dir(claude_chain), "canonical chain restored")
	testing.expect(t, memory_is_symlink_path(pi_chain), "pi hop recreated")
	testing.expect(t, memory_is_symlink_path(codex_chain), "codex hop recreated")

	// 3. Symlinked-parent preservation: ~/.codex -> dotfiles/codex_dot, with ~/.codex/AGENTS.md -> ~/.claude/CLAUDE.md.
	_ = posix.unlink(strings.clone_to_cstring(codex_chain, context.temp_allocator))
	_ = adoption_remove_recursive_nofollow(fmt.tprintf("%s/.codex", fake_home))
	codex_sym_parent := fmt.tprintf("%s/.codex", fake_home)
	codex_dot_dir := fmt.tprintf("%s/codex_dot", dotfiles)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(codex_dot_dir, context.temp_allocator), strings.clone_to_cstring(codex_sym_parent, context.temp_allocator)) == .OK, "codex parent symlink")
	codex_agents := fmt.tprintf("%s/.codex/AGENTS.md", fake_home)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(claude_md, context.temp_allocator), strings.clone_to_cstring(codex_agents, context.temp_allocator)) == .OK, "codex AGENTS.md symlink inside symlinked parent")

	dry_i := cba_parse_data(t, run_command(Instructions_Adopt{source_path = claude_md, target = "global"}, ui))
	exec_i := cba_parse_data(t, run_command(Instructions_Adopt{
		source_path      = claude_md,
		target           = "global",
		archive_source   = true,
		cleanup_symlinks = true,
		expected_digest  = cba_str(dry_i, "digest"),
	}, ui))
	testing.expect(t, !memory_is_symlink_path(pi_md), "normal pi symlink unlinked")
	testing.expect(t, memory_is_symlink_path(codex_agents), "symlink inside symlinked dotfiles parent must be preserved")
	kept_arr := exec_i["kept_symlinks"].(json.Array)
	testing.expect(t, len(kept_arr) >= 1, "symlink inside symlinked parent reported in kept_symlinks")
}

@(test)
test_customization_trust_hash_pin_and_inbox_previews_and_limits :: proc(t: ^testing.T) {
	env := ir_env_begin(t, "cust_pin_inbox")
	defer ir_env_end(&env)

	prev_dial := safety_dial_of(.Atlas_Skills)
	defer {
		_ = run_command(Set_Safety_Dial{area = .Atlas_Skills, level = prev_dial}, Caller{kind = .Internal})
	}
	_ = run_command(Set_Safety_Dial{area = .Atlas_Skills, level = .Balanced}, Caller{kind = .Internal})

	ui := Caller{kind = .UI}
	panel := Caller{kind = .Panel, tab_id = 7}

	// Create a Deckhand skill with an untrusted sibling script.
	sdir := skills_store_dir(context.temp_allocator)
	sk_dir := fmt.tprintf("%s/pin-skill", sdir)
	_ = os.make_directory_all(fmt.tprintf("%s/bin", sk_dir))
	_ = os.write_entire_file(
		fmt.tprintf("%s/SKILL.md", sk_dir),
		transmute([]u8)string("---\nname: pin-skill\ndescription: Pinned asset skill\nversion: 1\ncreated_by: user\nstatus: active\n---\n\n1. Run bin/tool.sh.\n"),
	)
	script_path := fmt.tprintf("%s/bin/tool.sh", sk_dir)
	_ = os.write_entire_file(script_path, transmute([]u8)string("#!/bin/sh\necho v1\n"))
	{
		sync.lock(&skills_mu)
		skills_snapshot_invalidate_locked()
		sync.unlock(&skills_mu)
	}

	// 1. Agent queues Skill_Trust_Assets and Skills_Trust_All under Balanced.
	q_one := cba_parse_data(t, run_command(Skill_Trust_Assets{name = "pin-skill"}, panel))
	q_all := cba_parse_data(t, run_command(Skills_Trust_All{}, panel))
	prop_one := cba_str(q_one, "proposal_id")
	prop_all := cba_str(q_all, "proposal_id")
	testing.expect(t, prop_one != "" && prop_all != "", "both trust proposals queued")

	// Also queue Instructions_Set and Skill_Set_Scope to verify concrete previews.
	q_inst := cba_parse_data(t, run_command(Instructions_Set{target = "pi", mode = "append", text = string("- Always run unit tests.\n")}, panel))
	q_scope := cba_parse_data(t, run_command(Skill_Set_Scope{name = "pin-skill", harnesses = string("pi,claude")}, panel))
	prop_inst := cba_str(q_inst, "proposal_id")
	prop_scope := cba_str(q_scope, "proposal_id")

	// Verify Proposal_List produces concrete previews for each queued customization.
	pl := cba_parse_data(t, run_command(Proposal_List{}, ui))
	saw_inst_prev := false
	saw_scope_prev := false
	saw_one_prev := false
	saw_all_prev := false
	for item in pl["proposals"].(json.Array) {
		po := item.(json.Object)
		pid := cba_str(po, "id")
		prev := cba_str(po, "preview")
		if pid == prop_inst {
			testing.expect(t, strings.contains(prev, "instructions/pi.md") && strings.contains(prev, "Always run unit tests"), "instructions_set concrete preview")
			saw_inst_prev = true
		} else if pid == prop_scope {
			testing.expect(t, strings.contains(prev, "pin-skill") && strings.contains(prev, "pi,claude"), "skill_set_scope concrete preview")
			saw_scope_prev = true
		} else if pid == prop_one {
			testing.expect(t, strings.contains(prev, "pin-skill") && strings.contains(prev, "Pinned manifest SHA-256:"), "skill_trust_assets concrete preview with hash")
			saw_one_prev = true
		} else if pid == prop_all {
			testing.expect(t, strings.contains(prev, "pin-skill") && strings.contains(prev, "Pinned batch digest:"), "skills_trust_all concrete preview with digest")
			saw_all_prev = true
		}
	}
	testing.expect(t, saw_inst_prev && saw_scope_prev && saw_one_prev && saw_all_prev, "all concrete previews verified")

	// 2. Tamper with bin/tool.sh after queueing -> approving EITHER trust proposal MUST fail!
	_ = os.write_entire_file(script_path, transmute([]u8)string("#!/bin/sh\necho tampered\n"))
	app_one := run_command(Proposal_Approve{id = prop_one}, ui)
	testing.expect(t, !app_one.ok, "Skill_Trust_Assets approval must fail after post-queue tampering")
	testing.expect(t, strings.contains(app_one.error, "expected_manifest_sha256"), app_one.error)

	app_all := run_command(Proposal_Approve{id = prop_all}, ui)
	testing.expect(t, !app_all.ok, "Skills_Trust_All approval must fail after post-queue tampering")
	testing.expect(t, strings.contains(app_all.error, "expected_digest"), app_all.error)

	// 3. Re-queue Skills_Trust_All on tampered state, then approve cleanly -> succeeds!
	q_all2 := cba_parse_data(t, run_command(Skills_Trust_All{}, panel))
	prop_all2 := cba_str(q_all2, "proposal_id")
	testing.expect(t, prop_all2 != prop_all, "new digest must produce a distinct proposal signature")
	app_all2 := run_command(Proposal_Approve{id = prop_all2}, ui)
	testing.expect(t, app_all2.ok, app_all2.error)

	// 4. Cap custom_cmd_json at 64 KiB.
	big_payload := strings.repeat("x", PENDING_PROPOSAL_CUSTOM_CMD_MAX_BYTES + 1, context.temp_allocator)
	_, _, cap_err := pending_proposals_stage(Pending_Proposal{
		kind            = "customization",
		signature       = "cust_oversized",
		summary         = "Oversized",
		custom_cmd_type = "instructions_set",
		custom_cmd_json = big_payload,
	})
	testing.expect(t, cap_err != "", "custom_cmd_json > 64 KiB must be refused")

	// 5. Byte-budget eviction in pending-proposals.json (2 MiB cap):
	// Stage ~40 proposals of ~60 KiB each (~2.4 MiB total) -> oldest evicted, file stays <= 2 MiB and reloads cleanly!
	chunk := strings.repeat("a", 60 * 1024, context.temp_allocator)
	for i in 0 ..< 42 {
		_, _, serr := pending_proposals_stage(Pending_Proposal{
			kind            = "customization",
			signature       = fmt.tprintf("cust_bulk_%d", i),
			summary         = fmt.tprintf("Bulk %d", i),
			custom_cmd_type = "instructions_set",
			custom_cmd_json = chunk,
		})
		testing.expect(t, serr == "", serr)
	}
	pp_path := pending_proposals_path(context.temp_allocator)
	raw_pp, pp_ex, pp_err := memory_read_text_nofollow(pp_path, context.temp_allocator)
	testing.expect(t, pp_err == "" && pp_ex, "pending-proposals.json readable")
	testing.expect(t, len(raw_pp) <= PENDING_PROPOSALS_MAX_BYTES, "pending-proposals.json must never exceed 2 MiB")
	pending_proposals_reset_cache_for_test()
	pl_after := run_command(Proposal_List{}, ui)
	testing.expect(t, pl_after.ok, pl_after.error)
	pl_after_obj := cba_parse_data(t, pl_after)
	testing.expect(t, cba_int(pl_after_obj, "count") < 42, "oldest proposals must be evicted to stay within byte budget")
}

@(test)
test_bulk_adopt_identical_harnesses_and_trust_all_edge_cases :: proc(t: ^testing.T) {
	env := ir_env_begin(t, "cust_bulk_edge")
	defer ir_env_end(&env)

	fake_home := fmt.tprintf("%s/home", env.root)
	ext_dir := fmt.tprintf("%s/ext_symlink_target", env.root)
	pi_same := fmt.tprintf("%s/.pi/agent/skills/same", fake_home)
	cl_same := fmt.tprintf("%s/.claude/skills/same", fake_home)
	co_sym := fmt.tprintf("%s/.codex/skills/linked-ext", fake_home)
	_ = os.make_directory_all(pi_same)
	_ = os.make_directory_all(cl_same)
	_ = os.make_directory_all(fmt.tprintf("%s/.codex/skills", fake_home))
	_ = os.make_directory_all(ext_dir)

	same_md := "---\nname: same\ndescription: Identical skill\n---\n\n1. Identical step.\n"
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", pi_same), transmute([]u8)same_md)
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", cl_same), transmute([]u8)same_md)
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", ext_dir), transmute([]u8)string("---\nname: linked-ext\ndescription: External linked skill\n---\n\n1. Linked.\n"))
	testing.expect(t, posix.symlink(strings.clone_to_cstring(ext_dir, context.temp_allocator), strings.clone_to_cstring(co_sym, context.temp_allocator)) == .OK, "symlink to external dir")

	prev_home := customization_home_override
	customization_home_override = fake_home
	defer customization_home_override = prev_home

	ui := Caller{kind = .UI}

	// 1. Skills_Adopt_All reports duplicate_identical, applies harnesses="pi,claude", and adopts symlinked skill copy-only.
	dry := cba_parse_data(t, run_command(Skills_Adopt_All{harnesses = "pi,claude"}, ui))
	testing.expect_value(t, cba_int(dry, "count"), 2)
	saw_dup_ident := false
	for el in dry["skipped"].(json.Array) {
		if cba_str(el.(json.Object), "reason") == "duplicate_identical" {
			saw_dup_ident = true
		}
	}
	testing.expect(t, saw_dup_ident, "identical duplicate must report duplicate_identical")

	exec := cba_parse_data(t, run_command(Skills_Adopt_All{
		archive_source   = true,
		cleanup_symlinks = true,
		harnesses        = "pi,claude",
		expected_digest  = cba_str(dry, "digest"),
	}, ui))
	testing.expect_value(t, cba_int(exec, "adopted_count"), 2)
	testing.expect(t, !os.exists(pi_same), "real skill archived")
	testing.expect(t, memory_is_symlink_path(co_sym), "symlinked skill must stay copy-only and not be archived")

	inv1 := cba_parse_data(t, run_command(Skills_Inventory{}, ui))
	saw_scoped := false
	for el in inv1["deckhand_skills"].(json.Array) {
		so := el.(json.Object)
		if cba_str(so, "name") == "same" {
			sh := so["scope_harnesses"].(json.Array)
			testing.expect_value(t, len(sh), 2)
			saw_scoped = true
		}
	}
	testing.expect(t, saw_scoped, "harnesses scope applied to bulk-adopted skill")

	// 2. Skills_Trust_All with archived + clean + malformed-frontmatter + valid dirty skills.
	sdir := skills_store_dir(context.temp_allocator)

	// Archived skill with dirty asset
	arch_dir := fmt.tprintf("%s/arch-sk", sdir)
	_ = os.make_directory_all(fmt.tprintf("%s/bin", arch_dir))
	_ = os.write_entire_file(
		fmt.tprintf("%s/SKILL.md", arch_dir),
		transmute([]u8)string("---\nname: arch-sk\ndescription: Archived\nversion: 1\ncreated_by: user\nstatus: archived\n---\n\n1. Archived.\n"),
	)
	_ = os.write_entire_file(fmt.tprintf("%s/bin/a.sh", arch_dir), transmute([]u8)string("#!/bin/sh\necho a\n"))

	// Clean already-trusted skill
	clean_dir := fmt.tprintf("%s/clean-sk", sdir)
	_ = os.make_directory_all(fmt.tprintf("%s/bin", clean_dir))
	_ = os.write_entire_file(
		fmt.tprintf("%s/SKILL.md", clean_dir),
		transmute([]u8)string("---\nname: clean-sk\ndescription: Clean\nversion: 1\ncreated_by: user\nstatus: active\n---\n\n1. Clean.\n"),
	)
	_ = os.write_entire_file(fmt.tprintf("%s/bin/c.sh", clean_dir), transmute([]u8)string("#!/bin/sh\necho c\n"))
	_, _, terr := skill_assets_trust_slug("clean-sk")
	testing.expect(t, terr == "", terr)

	// Malformed frontmatter skill
	bad_dir := fmt.tprintf("%s/bad-fm", sdir)
	_ = os.make_directory_all(fmt.tprintf("%s/bin", bad_dir))
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", bad_dir), transmute([]u8)string("not valid frontmatter at all\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/bin/b.sh", bad_dir), transmute([]u8)string("#!/bin/sh\necho b\n"))

	// Valid dirty skill
	dirty_dir := fmt.tprintf("%s/dirty-sk", sdir)
	_ = os.make_directory_all(fmt.tprintf("%s/bin", dirty_dir))
	_ = os.write_entire_file(
		fmt.tprintf("%s/SKILL.md", dirty_dir),
		transmute([]u8)string("---\nname: dirty-sk\ndescription: Dirty\nversion: 1\ncreated_by: user\nstatus: active\n---\n\n1. Dirty.\n"),
	)
	_ = os.write_entire_file(fmt.tprintf("%s/bin/d.sh", dirty_dir), transmute([]u8)string("#!/bin/sh\necho d\n"))

	{
		sync.lock(&skills_mu)
		skills_snapshot_invalidate_locked()
		sync.unlock(&skills_mu)
	}

	// Verify archived skill reports assets.dirty == false in Skills_Inventory.
	inv2 := cba_parse_data(t, run_command(Skills_Inventory{}, ui))
	saw_arch := false
	for el in inv2["deckhand_skills"].(json.Array) {
		so := el.(json.Object)
		if cba_str(so, "name") == "arch-sk" {
			ast := so["assets"].(json.Object)
			testing.expect(t, !cba_bool(ast, "dirty"), "archived skill must report assets.dirty=false")
			testing.expect(t, !cba_bool(ast, "trusted"), "archived skill must report assets.trusted=false")
			saw_arch = true
		}
	}
	testing.expect(t, saw_arch, "archived skill present in inventory")

	// Skills_Trust_All must trust ONLY dirty-sk (skipping arch-sk, clean-sk, bad-fm).
	ta := cba_parse_data(t, run_command(Skills_Trust_All{}, ui))
	testing.expect_value(t, cba_int(ta, "trusted_count"), 1)
	tr_arr := ta["trusted"].(json.Array)
	testing.expect_value(t, cba_str(tr_arr[0].(json.Object), "name"), "dirty-sk")
}

@(test)
test_customization_single_item_adopt_skips_unrelated_projects :: proc(t: ^testing.T) {
	env := ir_env_begin(t, "cust_single_skip_proj")
	defer ir_env_end(&env)

	fake_home := fmt.tprintf("%s/home", env.root)
	_ = os.make_directory_all(fmt.tprintf("%s/.pi/agent/skills", fake_home))
	_ = os.make_directory_all(fmt.tprintf("%s/.agents/skills/tdd", fake_home))
	_ = os.make_directory_all(fmt.tprintf("%s/.claude", fake_home))
	_ = os.make_directory_all(fmt.tprintf("%s/.gemini", fake_home))

	// Home native instructions + alias symlinks
	pi_agents := fmt.tprintf("%s/.pi/agent/AGENTS.md", fake_home)
	claude_md := fmt.tprintf("%s/.claude/CLAUDE.md", fake_home)
	gem_agents := fmt.tprintf("%s/.gemini/AGENTS.md", fake_home)
	_ = os.write_entire_file(pi_agents, transmute([]u8)string("# Home rules\n- Keep builds fast.\n"))
	testing.expect(t, posix.symlink(strings.clone_to_cstring(pi_agents, context.temp_allocator), strings.clone_to_cstring(claude_md, context.temp_allocator)) == .OK, "claude symlink")
	testing.expect(t, posix.symlink(strings.clone_to_cstring(pi_agents, context.temp_allocator), strings.clone_to_cstring(gem_agents, context.temp_allocator)) == .OK, "gemini symlink")

	// Home native skill + alias symlink
	agents_tdd := fmt.tprintf("%s/.agents/skills/tdd", fake_home)
	pi_tdd := fmt.tprintf("%s/.pi/agent/skills/tdd", fake_home)
	_ = os.write_entire_file(
		fmt.tprintf("%s/SKILL.md", agents_tdd),
		transmute([]u8)string("---\nname: tdd\ndescription: Test driven workflow\n---\n\n1. Write failing test.\n"),
	)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(agents_tdd, context.temp_allocator), strings.clone_to_cstring(pi_tdd, context.temp_allocator)) == .OK, "pi skill symlink")

	// Matching registered project + unrelated registered project (both with Copilot instructions & skills)
	match_proj := fmt.tprintf("%s/proj-match", env.root)
	other_proj := fmt.tprintf("%s/proj-match-other", env.root) // intentionally shares string prefix to test path boundary!
	_ = os.make_directory_all(fmt.tprintf("%s/.github/skills/repo-skill", match_proj))
	_ = os.make_directory_all(fmt.tprintf("%s/.github/skills/other-skill", other_proj))

	match_copilot_inst := fmt.tprintf("%s/.github/copilot-instructions.md", match_proj)
	other_copilot_inst := fmt.tprintf("%s/.github/copilot-instructions.md", other_proj)
	_ = os.write_entire_file(match_copilot_inst, transmute([]u8)string("# Match repo copilot instructions\n"))
	_ = os.write_entire_file(other_copilot_inst, transmute([]u8)string("# Other repo copilot instructions\n"))

	match_copilot_skill := fmt.tprintf("%s/.github/skills/repo-skill", match_proj)
	other_copilot_skill := fmt.tprintf("%s/.github/skills/other-skill", other_proj)
	_ = os.write_entire_file(
		fmt.tprintf("%s/SKILL.md", match_copilot_skill),
		transmute([]u8)string("---\nname: repo-skill\ndescription: Repo copilot skill\n---\n\nUse repo conventions.\n"),
	)
	_ = os.write_entire_file(
		fmt.tprintf("%s/SKILL.md", other_copilot_skill),
		transmute([]u8)string("---\nname: other-skill\ndescription: Other repo skill\n---\n\nOther conventions.\n"),
	)

	prev_home := customization_home_override
	customization_home_override = fake_home
	defer customization_home_override = prev_home

	// Populate state.projects with match_proj, other_proj, and 60 unrelated projects.
	saved_projects := state.projects
	test_projects := make([dynamic]Project, 0, 64, context.temp_allocator)
	append(&test_projects, Project{id = 1, name = "MatchProj", cwd = match_proj})
	append(&test_projects, Project{id = 2, name = "OtherProj", cwd = other_proj})
	for i in 0 ..< 60 {
		append(&test_projects, Project{id = u64(10 + i), name = fmt.tprintf("Unrelated%d", i), cwd = fmt.tprintf("%s/unrelated-%d", env.root, i)})
	}
	state.projects = test_projects
	defer state.projects = saved_projects

	// 1. Targeted native instruction discovery for a home file skips ALL registered projects
	//    while preserving home alias symlinks.
	home_insts := customization_discover_native_instructions(context.temp_allocator, only_project_for_path = pi_agents)
	saw_pi_home := false
	for nf in home_insts {
		if nf.source_path == pi_agents {
			saw_pi_home = true
			testing.expect_value(t, len(nf.linked_paths), 2)
		}
		testing.expect(t, nf.source_path != match_copilot_inst && nf.source_path != other_copilot_inst, "home adopt must skip unrelated projects")
	}
	testing.expect(t, saw_pi_home, "home pi AGENTS.md discovered")

	// 2. Targeted native instruction discovery for match_proj finds ONLY match_proj (not prefix-similar other_proj).
	proj_insts := customization_discover_native_instructions(context.temp_allocator, only_project_for_path = match_copilot_inst)
	saw_match_inst := false
	for nf in proj_insts {
		if nf.source_path == match_copilot_inst {
			saw_match_inst = true
			testing.expect_value(t, nf.harness, "copilot")
			testing.expect_value(t, nf.account, "MatchProj")
			testing.expect(t, nf.read_only, "project copilot instructions are read_only")
			testing.expect(t, !nf.can_archive, "project copilot instructions cannot be archived")
		}
		testing.expect(t, nf.source_path != other_copilot_inst, "prefix-similar unrelated project must be skipped")
	}
	testing.expect(t, saw_match_inst, "matching project copilot instructions discovered")

	// 3. Targeted native skill discovery for a home skill skips ALL projects while preserving alias symlinks.
	home_skills := customization_discover_native_skills(context.temp_allocator, only_project_for_path = agents_tdd)
	saw_home_tdd := false
	for ns in home_skills {
		if ns.source_path == agents_tdd {
			saw_home_tdd = true
			testing.expect_value(t, len(ns.linked_paths), 1)
		}
		testing.expect(t, ns.source_path != match_copilot_skill && ns.source_path != other_copilot_skill, "home skill adopt must skip unrelated projects")
	}
	testing.expect(t, saw_home_tdd, "home tdd skill discovered")

	// 4. Targeted native skill discovery for match_proj finds ONLY match_proj's skill.
	proj_skills := customization_discover_native_skills(context.temp_allocator, only_project_for_path = match_copilot_skill)
	saw_match_skill := false
	for ns in proj_skills {
		if ns.source_path == match_copilot_skill {
			saw_match_skill = true
			testing.expect_value(t, ns.harness, "copilot")
			testing.expect_value(t, ns.account, "MatchProj")
			testing.expect(t, ns.read_only, "project copilot skill is read_only")
			testing.expect(t, !ns.can_archive, "project copilot skill cannot be archived")
		}
		testing.expect(t, ns.source_path != other_copilot_skill, "prefix-similar unrelated project skill must be skipped")
	}
	testing.expect(t, saw_match_skill, "matching project copilot skill discovered")

	// 5. End-to-end single-item Instructions_Adopt & Skill_Adopt classify both home sources (with
	//    alias symlink cleanup) and matching-project Copilot sources (read_only, can_archive=false).
	ui := Caller{kind = .UI}

	// Home instruction adopt preview + execute with alias cleanup
	dry_hi := cba_parse_data(t, run_command(Instructions_Adopt{source_path = pi_agents, target = "global"}, ui))
	testing.expect_value(t, cba_str(dry_hi, "harness"), "pi")
	testing.expect(t, cba_bool(dry_hi, "can_archive"), "home pi AGENTS.md archivable")
	exec_hi := cba_parse_data(t, run_command(Instructions_Adopt{
		source_path      = pi_agents,
		target           = "global",
		archive_source   = true,
		cleanup_symlinks = true,
		expected_digest  = cba_str(dry_hi, "digest"),
	}, ui))
	testing.expect(t, cba_bool(exec_hi, "archived"), "home pi AGENTS.md archived")
	testing.expect(t, !memory_is_symlink_path(claude_md), "claude alias symlink cleaned up")
	testing.expect(t, !memory_is_symlink_path(gem_agents), "gemini alias symlink cleaned up")

	// Project Copilot instruction adopt preview (read_only, can_archive=false)
	dry_ci := cba_parse_data(t, run_command(Instructions_Adopt{source_path = match_copilot_inst, target = "copilot"}, ui))
	testing.expect_value(t, cba_str(dry_ci, "harness"), "copilot")
	testing.expect_value(t, cba_str(dry_ci, "account"), "MatchProj")
	testing.expect(t, !cba_bool(dry_ci, "can_archive"), "project copilot instructions must have can_archive=false")
	refused_ci := run_command(Instructions_Adopt{
		source_path     = match_copilot_inst,
		target          = "copilot",
		archive_source  = true,
		expected_digest = cba_str(dry_ci, "digest"),
	}, ui)
	testing.expect(t, !refused_ci.ok, "archiving project copilot instructions must be refused")

	// Home skill adopt preview + execute with alias cleanup
	dry_hs := cba_parse_data(t, run_command(Skill_Adopt{source_path = agents_tdd}, ui))
	testing.expect_value(t, cba_str(dry_hs, "harness"), "pi")
	testing.expect(t, cba_bool(dry_hs, "can_archive"), "home tdd skill archivable")
	exec_hs := cba_parse_data(t, run_command(Skill_Adopt{
		source_path      = agents_tdd,
		archive_source   = true,
		cleanup_symlinks = true,
		expected_digest  = cba_str(dry_hs, "digest"),
	}, ui))
	testing.expect(t, cba_bool(exec_hs, "archived"), "home tdd skill archived")
	testing.expect(t, !memory_is_symlink_path(pi_tdd), "pi skill alias symlink cleaned up")

	// Project Copilot skill adopt preview (read_only, can_archive=false)
	dry_cs := cba_parse_data(t, run_command(Skill_Adopt{source_path = match_copilot_skill}, ui))
	testing.expect_value(t, cba_str(dry_cs, "harness"), "copilot")
	testing.expect_value(t, cba_str(dry_cs, "account"), "MatchProj")
	testing.expect(t, !cba_bool(dry_cs, "can_archive"), "project copilot skill must have can_archive=false")
	refused_cs := run_command(Skill_Adopt{
		source_path     = match_copilot_skill,
		archive_source  = true,
		expected_digest = cba_str(dry_cs, "digest"),
	}, ui)
	testing.expect(t, !refused_cs.ok, "archiving project copilot skill must be refused")

	// 6. Full discovery (Instructions_Get / Skills_Inventory) still discovers BOTH projects.
	all_insts := customization_discover_native_instructions(context.temp_allocator)
	found_m_i, found_o_i := false, false
	for nf in all_insts {
		if nf.source_path == match_copilot_inst do found_m_i = true
		if nf.source_path == other_copilot_inst do found_o_i = true
	}
	testing.expect(t, found_m_i && found_o_i, "full instruction discovery still scans all projects")

	all_skills := customization_discover_native_skills(context.temp_allocator)
	found_m_s, found_o_s := false, false
	for ns in all_skills {
		if ns.source_path == match_copilot_skill do found_m_s = true
		if ns.source_path == other_copilot_skill do found_o_s = true
	}
	testing.expect(t, found_m_s && found_o_s, "full skill discovery still scans all projects")
}

@(test)
adoption_bulk_capacity_refuses_both_commands_before_archive :: proc(t: ^testing.T) {
	env := ir_env_begin(t, "bulk-boundary")
	defer ir_env_end(&env)
	old := customization_home_override
	customization_home_override = fmt.tprintf("%s/home", env.root)
	defer customization_home_override = old
	ui := Caller{kind = .UI}
	for name in ([]string{"alpha", "beta"}) {
		testing.expect(t, tk_write(fmt.tprintf("%s/.agents/skills/%s/SKILL.md", customization_home_override, name), "# Native skill\n"))
		testing.expect(t, tk_write(fmt.tprintf("%s/.claude/agents/%s.md", customization_home_override, name), "Native assistant.\n"))
	}
	full := `{"v":1,"next_change_id":9223372036854775806,"entries":[],"changes":[]}`
	testing.expect(t, tk_write(ledger_file_path(), full))
	ledger_reset(env.data_root)
	dry := cba_parse_data(t, run_command(Skills_Adopt_All{}, ui))
	testing.expect_value(t, cba_int(dry, "count"), 2)
	r := run_command(Skills_Adopt_All{archive_source = true, expected_digest = cba_str(dry, "digest")}, ui)
	testing.expect(t, !r.ok && strings.contains(r.error, "capacity"), r.error)
	body, _ := os.read_entire_file(ledger_file_path(), context.temp_allocator)
	testing.expect(t, string(body) == full)
	r = run_command(Subagents_Adopt_All{archive_native = true}, ui)
	testing.expect(t, !r.ok && strings.contains(r.error, "capacity"), r.error)
	for name in ([]string{"alpha", "beta"}) {
		testing.expect(t, os.exists(fmt.tprintf("%s/.agents/skills/%s/SKILL.md", customization_home_override, name)))
		testing.expect(t, os.exists(fmt.tprintf("%s/.claude/agents/%s.md", customization_home_override, name)))
		testing.expect(t, !os.exists(fmt.tprintf("%s/skills/%s", env.notes, name)))
		testing.expect(t, !os.exists(fmt.tprintf("%s/instructions/agents/%s.md", env.notes, name)))
	}
	testing.expect(t, !os.exists(adoption_backups_root()) && !os.exists(fmt.tprintf("%s/ledger-backups", env.data_root)))
}

@(private = "file")
adopt_fail_path: string
@(private = "file")
adopt_fail_count: int

@(test)
adoption_bulk_late_failure_preserves_sibling_and_stops :: proc(t: ^testing.T) {
	env := ir_env_begin(t, "bulk-late")
	defer ir_env_end(&env)
	old := customization_home_override
	customization_home_override = fmt.tprintf("%s/home", env.root)
	defer customization_home_override = old
	ui := Caller{kind = .UI}
	for name in ([]string{"alpha", "beta", "third"}) {
		testing.expect(t, tk_write(fmt.tprintf("%s/.agents/skills/%s/SKILL.md", customization_home_override, name), "# Native skill\n"))
	}
	testing.expect(t, tk_write(fmt.tprintf("%s/.agents/skills/beta/a.txt", customization_home_override), "original"))
	dry := cba_parse_data(t, run_command(Skills_Adopt_All{}, ui))
	adopt_fail_path = fmt.tprintf("%s/skills/beta", env.notes)
	defer adopt_fail_path = ""
	adopt_fail_count = 0
	ledger_write_fail_hook = proc() -> bool {
		adopt_fail_count += 1
		if adopt_fail_count != 2 do return false
		_ = tk_write(fmt.tprintf("%s/added.txt", adopt_fail_path), "external")
		_ = tk_write(fmt.tprintf("%s/a.txt", adopt_fail_path), "edited")
		return true
	}
	defer ledger_write_fail_hook = nil
	r := run_command(Skills_Adopt_All{archive_source = true, expected_digest = cba_str(dry, "digest")}, ui)
	testing.expect(t, r.ok && json_path(r.data, "adopted_count") == "1", r.error)
	testing.expect_value(t, adopt_fail_count, 2)
	for file in ([]string{"added.txt", "a.txt"}) do testing.expect(t, os.exists(fmt.tprintf("%s/%s", adopt_fail_path, file)))
	testing.expect(t, os.exists(fmt.tprintf("%s/.agents/skills/beta/SKILL.md", customization_home_override)))
	testing.expect(t, !os.exists(fmt.tprintf("%s/skills/third", env.notes)))
}

@(test)
instruction_held_override_refuses_before_archive :: proc(t: ^testing.T) {
	env := ir_env_begin(t, "override-held")
	defer ir_env_end(&env)
	old := customization_home_override
	customization_home_override = fmt.tprintf("%s/home", env.root)
	defer customization_home_override = old
	src := fmt.tprintf("%s/.pi/agent/AGENTS.md", customization_home_override)
	testing.expect(t, tk_write(src, "# Native rules\n"))
	path := fmt.tprintf("%s/instructions/overrides.json", env.notes)
	for body in ([]string{`{"pi":"inherit"}`, `{"pi":"append"}`}) {
		testing.expect(t, tk_write(path, body))
		_, ok, err := ledger_record_internal("override", .Prompt, path, "user", "", "")
		if !testing.expect(t, ok, err) do return
	}
	adopt_fail_count = 0
	ledger_write_fail_hook = proc() -> bool {adopt_fail_count += 1; return adopt_fail_count == 3}
	ui := Caller{kind = .UI}
	r := run_command(Ledger_Undo{id = "override"}, ui)
	ledger_write_fail_hook = nil
	if !testing.expect(t, !r.ok && adopt_fail_count == 3, r.error) do return
	c := Instructions_Adopt{source_path = src, target = "pi", archive_source = true, mode = "replace"}
	c.expected_digest = cba_str(cba_parse_data(t, run_command(c, ui)), "digest")
	r = run_command(c, ui)
	testing.expect(t, !r.ok && os.exists(src) && !os.exists(adoption_backups_root()), "refuse before source move")
	testing.expect(t, !run_command(Instructions_Set{target = "pi", mode = "append"}, ui).ok)
	b, _ := os.read_entire_file(path, context.temp_allocator)
	testing.expect_value(t, string(b), `{"pi":"inherit"}`)
}

@(test)
adoption_restore_keeps_copy_until_drop_and_manifest :: proc(t: ^testing.T) {
	env := ir_env_begin(t, "restore-copy")
	defer ir_env_end(&env)
	old := customization_home_override
	customization_home_override = fmt.tprintf("%s/home", env.root)
	defer customization_home_override = old
	ui := Caller{kind = .UI}
	src := fmt.tprintf("%s/.pi/agent/AGENTS.md", customization_home_override)
	testing.expect(t, tk_write(src, "# Native rules\n"))
	adopt := Instructions_Adopt{source_path = src, target = "pi", mode = "replace", archive_source = true}
	adopt.expected_digest = cba_str(cba_parse_data(t, run_command(adopt, ui)), "digest")
	a := cba_parse_data(t, run_command(adopt, ui))
	cmd := Adoption_Restore{id = cba_str(a, "adopt_id"), remove_deckhand_copy = true}
	payload := fmt.tprintf("%s/%s/payload/AGENTS.md", adoption_backups_root(), cmd.id)
	dest := cba_str(a, "dest_path")
	ledger_write_fail_hook = proc() -> bool {return true}
	r := run_command(cmd, ui)
	ledger_write_fail_hook = nil
	testing.expect(t, !r.ok && os.exists(payload) && os.exists(dest) && !os.exists(src), r.error)
	testing.expect_value(t, instruction_override_mode("pi"), Instruction_Override_Mode.Replace)
	memory_write_set_fail_hook(proc(path: string) -> bool {return strings.has_suffix(path, "/manifest.json")})
	r = run_command(cmd, ui)
	memory_write_set_fail_hook(nil)
	testing.expect(t, !r.ok && os.exists(src) && !os.exists(dest) && strings.contains(r.error, "do not retry"), r.error)
	entries, _ := os.read_all_directory_by_path(filepath.dir(dest), context.temp_allocator)
	kept := false
	for e in entries {
		bytes, _ := os.read_entire_file(fmt.tprintf("%s/%s", filepath.dir(dest), e.name), context.temp_allocator)
		if string(bytes) == "# Native rules\n" && strings.contains(r.error, e.name) do kept = true
	}
	testing.expect(t, kept)
}

@(test)
adoption_bulk_trust_failure_reports_committed_prefix :: proc(t: ^testing.T) {
	env := ir_env_begin(t, "trust-prefix")
	defer ir_env_end(&env)
	old := customization_home_override
	customization_home_override = fmt.tprintf("%s/home", env.root)
	defer customization_home_override = old
	ui := Caller{kind = .UI}
	for name in ([]string{"alpha", "beta", "third"}) {
		dir := fmt.tprintf("%s/.agents/skills/%s", customization_home_override, name)
		testing.expect(t, tk_write(fmt.tprintf("%s/SKILL.md", dir), "# Native skill\n"))
		testing.expect(t, tk_write(fmt.tprintf("%s/docs/a.txt", dir), "sample"))
	}
	dry := cba_parse_data(t, run_command(Skills_Adopt_All{}, ui))
	adopt_fail_count = 0
	memory_write_set_fail_hook(proc(path: string) -> bool {
		if !strings.has_suffix(path, "skill-asset-manifests.json") do return false
		adopt_fail_count += 1
		return adopt_fail_count == 2
	})
	defer memory_write_set_fail_hook(nil)
	r := run_command(Skills_Adopt_All{expected_digest = cba_str(dry, "digest")}, ui)
	testing.expect(t, r.ok && json_path(r.data, "adopted_count") == "2" && strings.contains(r.data, "trust save failed"), r.error)
	testing.expect(t, os.exists(fmt.tprintf("%s/skills/beta/SKILL.md", env.notes)))
	testing.expect(t, !os.exists(fmt.tprintf("%s/skills/third", env.notes)))
}

@(test)
adoption_symlinked_marker_is_copy_only_in_single_and_bulk :: proc(t: ^testing.T) {
	env := ir_env_begin(t, "copy-marker")
	defer ir_env_end(&env)
	old := customization_home_override
	customization_home_override = fmt.tprintf("%s/home", env.root)
	defer customization_home_override = old
	root := fmt.tprintf("%s/.agents/skills", customization_home_override)
	linked := fmt.tprintf("%s/linked", root)
	marker := fmt.tprintf("%s/SKILL.md", linked)
	target := fmt.tprintf("%s/native.md", env.root)
	testing.expect(t, tk_write(target, "# Linked guide\n"))
	testing.expect(t, tk_write(fmt.tprintf("%s/guide.txt", linked), "asset"))
	testing.expect(t, posix.symlink(strings.clone_to_cstring(target, context.temp_allocator), strings.clone_to_cstring(marker, context.temp_allocator)) == .OK)
	testing.expect(t, tk_write(fmt.tprintf("%s/normal/SKILL.md", root), "# Normal guide\n"))
	ui := Caller{kind = .UI}
	one := Skill_Adopt{source_path = linked, name = "single"}
	dry := cba_parse_data(t, run_command(one, ui))
	one.expected_digest = cba_str(dry, "digest")
	one.archive_source = true
	testing.expect(t, !run_command(one, ui).ok)
	one.archive_source = false
	r := run_command(one, ui)
	testing.expect(t, r.ok, r.error)
	dry = cba_parse_data(t, run_command(Skills_Adopt_All{}, ui))
	testing.expect_value(t, cba_int(dry, "count"), 2)
	r = run_command(Skills_Adopt_All{archive_source = true, expected_digest = cba_str(dry, "digest")}, ui)
	testing.expect(t, r.ok && json_path(r.data, "adopted_count") == "2", r.error)
	for name in ([]string{"single", "linked"}) {
		b, _ := os.read_entire_file(fmt.tprintf("%s/skills/%s/SKILL.md", env.notes, name), context.temp_allocator)
		testing.expect(t, strings.contains(string(b), "Linked guide"))
	}
	testing.expect(t, memory_is_symlink_path(marker) && os.exists(target) && !os.exists(fmt.tprintf("%s/normal", root)))
}

@(test)
adoption_subagents_destination_appears_before_admission :: proc(t: ^testing.T) {
	env := ir_env_begin(t, "dest-race")
	defer ir_env_end(&env)
	old := customization_home_override
	customization_home_override = fmt.tprintf("%s/home", env.root)
	defer customization_home_override = old
	for name in ([]string{"alpha", "beta"}) {
		testing.expect(t, tk_write(fmt.tprintf("%s/.claude/agents/%s.md", customization_home_override, name), "Native assistant.\n"))
	}
	subagent_test_before_bulk_admission = proc(last: string) {_ = tk_write(last, "new occupant")}
	defer subagent_test_before_bulk_admission = nil
	r := run_command(Subagents_Adopt_All{archive_native = true}, {kind = .UI})
	testing.expect(t, !r.ok && strings.contains(r.error, "destination already exists"), r.error)
	occupied := 0
	for name in ([]string{"alpha", "beta"}) {
		testing.expect(t, os.exists(fmt.tprintf("%s/.claude/agents/%s.md", customization_home_override, name)))
		body, err := os.read_entire_file(fmt.tprintf("%s/instructions/agents/%s.md", env.notes, name), context.temp_allocator)
		if err == nil {
			testing.expect_value(t, string(body), "new occupant")
			occupied += 1
		}
	}
	testing.expect_value(t, occupied, 1)
	testing.expect(t, !os.exists(adoption_backups_root()) && !os.exists(ledger_file_path()))
}
