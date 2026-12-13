package core

import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"

// ---- 1. Authority denial matrix, Safety Dial (Balanced/Free), trust hash-pinning & Inbox limits ----

@(test)
customization_authority_matrix_and_safety_dial :: proc(t: ^testing.T) {
	fx, alloc := cs_fixture_begin(t, "cba-auth-dial")
	context.allocator = alloc
	cs_with_dial(t, .Atlas_Skills, .Balanced)

	panel := Caller{kind = .Panel, tab_id = 42}
	ctl := Caller{kind = .Control}
	witnesses := struct{ denied_cells, web_denied, previews, tamper_blocked, free_direct, cap_refused, evicted: int }{}

	// 1. Exhaustive denied-caller x 7 customization mutation commands matrix.
	denied_callers := [6]Caller{
		{kind = .UI, hub = true},
		{kind = .UI, web = true},
		{kind = .Mod},
		{kind = .App},
		{kind = .Tab_Host},
		{kind = .None},
	}
	mut_cmds := [7]Command{
		Instructions_Set{target = "global", text = string("- Test\n")},
		Instructions_Adopt{source_path = "/tmp/nonexistent.md", target = "global", expected_digest = "abc"},
		Skill_Set_Scope{name = "demo", harnesses = string("pi")},
		Skill_Trust_Assets{name = "demo"},
		Skill_Adopt{source_path = "/tmp/nonexistent", expected_digest = "abc"},
		Skills_Adopt_All{expected_digest = "abc"},
		Skills_Trust_All{},
	}
	for dc in denied_callers {
		for cmd in mut_cmds {
			if testing.expectf(t, !run_command(cmd, dc).ok, "caller %v must be refused on %s", dc, command_type(cmd)) {
				witnesses.denied_cells += 1
			}
		}
	}
	for cmd_name in ([7]string{"instructions_set", "instructions_adopt", "skill_set_scope", "skill_trust_assets", "skill_adopt", "skills_adopt_all", "skills_trust_all"}) {
		if testing.expectf(t, !web_may_run(cmd_name, .Own_Session), "web_may_run must refuse %s", cmd_name) {
			witnesses.web_denied += 1
		}
	}
	ig0, ok0 := cs_json_obj(t, run_command(Instructions_Get{}, fx.ui))
	if !ok0 do return
	testing.expect(t, !cs_bool(ig0["global"].(json.Object), "exists"), "denied matrix left AGENTS.md absent")

	// 2. Balanced dial: local agent queues proposals with concrete previews & pinned trust hashes; file unwritten until user approves.
	sk_dir := cs_write_skill(fmt.tprintf("%s/pin-skill", skills_store_dir(context.temp_allocator)), "pin-skill", "Pinned asset skill", "version: 1\ncreated_by: user\nstatus: active\n", "\n1. Run bin/tool.sh.\n")
	script_path := fmt.tprintf("%s/bin/tool.sh", sk_dir)
	_ = cs_write_file(script_path, "#!/bin/sh\necho v1\n")
	skills_snapshot_reset_for_test()

	q_glob, ok1 := cs_json_obj(t, run_command(Instructions_Set{target = "global", text = string("- Agent proposed global rule.\n")}, panel))
	q_inst, ok2 := cs_json_obj(t, run_command(Instructions_Set{target = "pi", mode = "append", text = string("- Always run unit tests.\n")}, panel))
	q_scope, ok3 := cs_json_obj(t, run_command(Skill_Set_Scope{name = "pin-skill", harnesses = string("pi,claude")}, panel))
	q_one, ok4 := cs_json_obj(t, run_command(Skill_Trust_Assets{name = "pin-skill"}, panel))
	q_all, ok5 := cs_json_obj(t, run_command(Skills_Trust_All{}, panel))
	if !(ok1 && ok2 && ok3 && ok4 && ok5) do return

	prop_glob := cs_str(q_glob, "proposal_id")
	prop_inst := cs_str(q_inst, "proposal_id")
	prop_scope := cs_str(q_scope, "proposal_id")
	prop_one := cs_str(q_one, "proposal_id")
	prop_all := cs_str(q_all, "proposal_id")
	testing.expect(t, cs_bool(q_glob, "queued") && prop_glob != "" && prop_one != "" && prop_all != "", "proposals queued under Balanced")

	ig_before, _ := cs_json_obj(t, run_command(Instructions_Get{}, fx.ui))
	testing.expect(t, !cs_bool(ig_before["global"].(json.Object), "exists"), "AGENTS.md absent before approval")

	pl, _ := cs_json_obj(t, run_command(Proposal_List{}, fx.ui))
	for item in cs_arr(pl, "proposals") {
		po := item.(json.Object)
		pid := cs_str(po, "id")
		prev := cs_str(po, "preview")
		switch pid {
		case prop_glob:
			testing.expect(t, cs_str(po, "kind") == "customization" && cs_str(po, "custom_cmd_type") == "instructions_set", "global proposal metadata")
		case prop_inst:
			if testing.expect(t, strings.contains(prev, "instructions/pi.md") && strings.contains(prev, "Always run unit tests"), "instructions_set preview") do witnesses.previews += 1
		case prop_scope:
			if testing.expect(t, strings.contains(prev, "pin-skill") && strings.contains(prev, "pi,claude"), "skill_set_scope preview") do witnesses.previews += 1
		case prop_one:
			if testing.expect(t, strings.contains(prev, "pin-skill") && strings.contains(prev, "Pinned manifest SHA-256:"), "skill_trust_assets preview") do witnesses.previews += 1
		case prop_all:
			if testing.expect(t, strings.contains(prev, "pin-skill") && strings.contains(prev, "Pinned batch digest:"), "skills_trust_all preview") do witnesses.previews += 1
		}
	}

	// Local user approves global Instructions_Set -> writes AGENTS.md.
	app_g := run_command(Proposal_Approve{id = prop_glob}, fx.ui)
	testing.expect(t, app_g.ok, app_g.error)
	ig_after, _ := cs_json_obj(t, run_command(Instructions_Get{}, fx.ui))
	g_after := ig_after["global"].(json.Object)
	testing.expect(t, cs_bool(g_after, "exists") && strings.contains(cs_str(g_after, "text"), "Agent proposed global rule."), "approved text written")

	// Post-queue tampering rejects BOTH trust approvals; re-queueing produces distinct signature & approves cleanly.
	_ = cs_write_file(script_path, "#!/bin/sh\necho tampered\n")
	app_one := run_command(Proposal_Approve{id = prop_one}, fx.ui)
	app_all := run_command(Proposal_Approve{id = prop_all}, fx.ui)
	if testing.expect(t, !app_one.ok && strings.contains(app_one.error, "expected_manifest_sha256"), app_one.error) do witnesses.tamper_blocked += 1
	if testing.expect(t, !app_all.ok && strings.contains(app_all.error, "expected_digest"), app_all.error) do witnesses.tamper_blocked += 1
	q_all2, _ := cs_json_obj(t, run_command(Skills_Trust_All{}, panel))
	prop_all2 := cs_str(q_all2, "proposal_id")
	testing.expect(t, prop_all2 != prop_all && run_command(Proposal_Approve{id = prop_all2}, fx.ui).ok, "re-queued trust approves cleanly")

	// 3. Free dial: local agent executes directly (who=agent_direct), and external adopt records created_by=agent.
	_ = run_command(Set_Safety_Dial{area = .Atlas_Skills, level = .Free}, Caller{kind = .Internal})
	free_o, ok6 := cs_json_obj(t, run_command(Instructions_Set{target = "pi", mode = "append", text = string("- Free dial direct.\n")}, ctl))
	if !ok6 do return
	testing.expect(t, !cs_bool(free_o, "queued") && cs_str(free_o, "mode") == "append" && instruction_override_mode("pi") == .Append, "Free dial direct execution")

	ll, _ := cs_json_obj(t, run_command(Ledger_List{}, fx.ui))
	for e in cs_arr(ll, "entries") {
		eo := e.(json.Object)
		if cs_str(eo, "id") == "rule:global/pi.md" && cs_str(eo, "who") == "agent_direct" do witnesses.free_direct += 1
	}

	ext_sk := cs_write_skill(fmt.tprintf("%s/ext-skill", fx.real_root), "ext-skill", "External skill", "", "\n1. Do work.\n")
	if _, ok_ext := cs_adopt_skill_exec(t, Skill_Adopt{source_path = ext_sk}, ctl); !ok_ext do return
	inv_ext, _ := cs_json_obj(t, run_command(Skills_Inventory{}, fx.ui))
	ext_obj, found_ext := cs_find_by_name(cs_arr(inv_ext, "deckhand_skills"), "ext-skill")
	testing.expect(t, found_ext && cs_str(ext_obj, "created_by") == "agent", "external agent adopt sets created_by=agent")

	// 4. Inbox custom_cmd_json 64 KiB cap & pending-proposals.json 2 MiB byte-budget eviction.
	_, _, cap_err := pending_proposals_stage(Pending_Proposal{
		kind            = "customization",
		signature       = "cust_oversized",
		summary         = "Oversized",
		custom_cmd_type = "instructions_set",
		custom_cmd_json = strings.repeat("x", PENDING_PROPOSAL_CUSTOM_CMD_MAX_BYTES + 1, context.temp_allocator),
	})
	if testing.expect(t, cap_err != "", "custom_cmd_json > 64 KiB refused") do witnesses.cap_refused += 1

	chunk := strings.repeat("a", 60 * 1024, context.temp_allocator)
	for i in 0 ..< 42 {
		_, _, serr := pending_proposals_stage(Pending_Proposal{
			kind            = "customization",
			signature       = fmt.tprintf("cust_bulk_%d", i),
			summary         = fmt.tprintf("Bulk %d", i),
			custom_cmd_type = "instructions_set",
			custom_cmd_json = chunk,
		})
		if !testing.expect(t, serr == "", serr) do return
	}
	raw_pp, pp_ex, pp_err := memory_read_text_nofollow(pending_proposals_path(context.temp_allocator), context.temp_allocator)
	pending_proposals_reset_cache_for_test()
	pl_after, _ := cs_json_obj(t, run_command(Proposal_List{}, fx.ui))
	if testing.expect(t, pp_err == "" && pp_ex && len(raw_pp) <= PENDING_PROPOSALS_MAX_BYTES && cs_int(pl_after, "count") < 42, "2 MiB budget eviction") {
		witnesses.evicted += 1
	}

	testing.expect_value(t, witnesses.denied_cells, len(denied_callers) * len(mut_cmds))
	testing.expect_value(t, witnesses.web_denied, 7)
	testing.expect_value(t, witnesses.previews, 4)
	testing.expect_value(t, witnesses.tamper_blocked, 2)
	testing.expect(t, witnesses.free_direct >= 1, "agent_direct ledger entry witnessed")
	testing.expect_value(t, witnesses.cap_refused, 1)
	testing.expect_value(t, witnesses.evicted, 1)
}

// ---- 2. Symlink dedup, scan order, multi-hop chains, pi_native_wins shadow & dotfiles parent ----

@(test)
customization_symlink_dedup_multihop_and_dotfiles_matrix :: proc(t: ^testing.T) {
	fx, alloc := cs_fixture_begin(t, "cba-sym-matrix")
	context.allocator = alloc
	witnesses := struct{ inst_dedup, skill_dedup, order_pref, multihop_shadow, dotfiles_kept: int }{}

	// 1. Native instructions dedup: real ~/.pi/agent/AGENTS.md + claude & gemini symlinks -> adopt+cleanup -> restore.
	pi_agents := fmt.tprintf("%s/.pi/agent/AGENTS.md", fx.fake_home)
	claude_md := fmt.tprintf("%s/.claude/CLAUDE.md", fx.fake_home)
	gem_agents := fmt.tprintf("%s/.gemini/AGENTS.md", fx.fake_home)
	_ = cs_write_file(pi_agents, "# Shared rules\n- Keep tests fast.\n")
	if !cs_symlink(t, pi_agents, claude_md) || !cs_symlink(t, pi_agents, gem_agents) do return

	ig, ok1 := cs_json_obj(t, run_command(Instructions_Get{}, fx.ui))
	if !ok1 do return
	hs := ig["harnesses"].(json.Object)
	pi_nat := cs_arr(hs["pi"].(json.Object), "native_files")
	testing.expect(t, len(pi_nat) == 1 && len(cs_arr(hs["claude"].(json.Object), "native_files")) == 0 && len(cs_arr(ig["agy"].(json.Object), "native_files")) == 0, "inst dedup under pi")
	pi_nf := pi_nat[0].(json.Object)
	testing.expect(t, cs_str(pi_nf, "source_path") == pi_agents && cs_bool(pi_nf, "can_archive") && len(cs_arr(pi_nf, "linked_paths")) == 2, "pi canonical & 2 links")

	exec_i, ok_ei := cs_adopt_inst_exec(t, Instructions_Adopt{source_path = pi_agents, target = "global", archive_source = true, cleanup_symlinks = true}, fx.ui)
	if !ok_ei do return
	_, has_kept := exec_i["kept_symlinks"]
	testing.expect(t, !os.exists(pi_agents) && !memory_is_symlink_path(claude_md) && !memory_is_symlink_path(gem_agents) && !has_kept, "canonical + symlinks cleaned")
	testing.expect(t, run_command(Adoption_Restore{id = cs_str(exec_i, "adopt_id")}, fx.ui).ok, "restore instructions")
	if testing.expect(t, os.exists(pi_agents) && fs_real(claude_md) == fs_real(pi_agents) && fs_real(gem_agents) == fs_real(pi_agents), "inst + links restored") do witnesses.inst_dedup += 1

	// 2. Native skills dedup: ~/.pi/agent/skills/tdd (scanned first) -> canonical ~/.agents/skills/tdd + agy symlink.
	agents_tdd := cs_write_skill(fmt.tprintf("%s/.agents/skills/tdd", fx.fake_home), "tdd", "TDD workflow", "", "\n1. Write failing test.\n")
	pi_tdd := fmt.tprintf("%s/.pi/agent/skills/tdd", fx.fake_home)
	gem_tdd := fmt.tprintf("%s/.gemini/antigravity/skills/tdd", fx.fake_home)
	if !cs_symlink(t, agents_tdd, pi_tdd) || !cs_symlink(t, agents_tdd, gem_tdd) do return

	inv, _ := cs_json_obj(t, run_command(Skills_Inventory{}, fx.ui))
	nat_sk := cs_arr(inv, "native_skills")
	sk0 := nat_sk[0].(json.Object)
	testing.expect(t, len(nat_sk) == 1 && cs_str(sk0, "source_path") == agents_tdd && cs_bool(sk0, "can_archive") && cs_bool(sk0, "also_codex") && len(cs_arr(sk0, "linked_paths")) == 2, "canonical agents skill preferred")
	exec_s, ok_es := cs_adopt_skill_exec(t, Skill_Adopt{source_path = agents_tdd, archive_source = true, cleanup_symlinks = true}, fx.ui)
	if !ok_es do return
	testing.expect(t, !os.exists(agents_tdd) && !memory_is_symlink_path(pi_tdd) && !memory_is_symlink_path(gem_tdd), "skill + links cleaned")
	testing.expect(t, run_command(Adoption_Restore{id = cs_str(exec_s, "adopt_id")}, fx.ui).ok, "restore skill")
	if testing.expect(t, os.is_dir(agents_tdd) && memory_is_symlink_path(pi_tdd) && memory_is_symlink_path(gem_tdd), "skill + links restored") do witnesses.skill_dedup += 1

	// Clean Phase 1/2 fixtures before Phase 3/4/5 edge cases.
	for p in ([5]string{pi_agents, claude_md, gem_agents, pi_tdd, gem_tdd}) do _ = posix.unlink(strings.clone_to_cstring(p, context.temp_allocator))
	_ = adoption_remove_recursive_nofollow(agents_tdd)

	// 3. Instruction symlink-before-real order: ~/.pi/agent/AGENTS.md -> real ~/.claude/CLAUDE.md prefers claude.
	_ = cs_write_file(claude_md, "# Claude canonical\n- Rule 1.\n")
	if !cs_symlink(t, claude_md, pi_agents) do return
	ig2, _ := cs_json_obj(t, run_command(Instructions_Get{}, fx.ui))
	hs2 := ig2["harnesses"].(json.Object)
	cl_arr := cs_arr(hs2["claude"].(json.Object), "native_files")
	if testing.expect(t, len(cs_arr(hs2["pi"].(json.Object), "native_files")) == 0 && len(cl_arr) == 1 && cs_str(cl_arr[0].(json.Object), "source_path") == claude_md && cs_bool(cl_arr[0].(json.Object), "can_archive") && len(cs_arr(cl_arr[0].(json.Object), "linked_paths")) == 1, "real claude preferred over pi symlink") {
		witnesses.order_pref += 1
	}

	// 4. Multi-hop skill symlink chain (codex -> pi -> claude real dir) + pi_native_wins shadow preserved after dedup.
	claude_chain := cs_write_skill(fmt.tprintf("%s/.claude/skills/chain", fx.fake_home), "chain", "Multi-hop chain", "", "\n1. Step.\n")
	pi_chain := fmt.tprintf("%s/.pi/agent/skills/chain", fx.fake_home)
	codex_chain := fmt.tprintf("%s/.codex/skills/chain", fx.fake_home)
	if !cs_symlink(t, claude_chain, pi_chain) || !cs_symlink(t, pi_chain, codex_chain) do return

	dh_chain := cs_write_skill(fmt.tprintf("%s/chain", skills_store_dir(context.temp_allocator)), "chain", "DH chain", "version: 1\ncreated_by: user\nstatus: active\n")
	skills_snapshot_reset_for_test()
	inv2, _ := cs_json_obj(t, run_command(Skills_Inventory{}, fx.ui))
	nat2 := cs_arr(inv2, "native_skills")
	testing.expect(t, len(nat2) == 1 && cs_str(nat2[0].(json.Object), "source_path") == claude_chain && len(cs_arr(nat2[0].(json.Object), "linked_paths")) == 2, "multi-hop deduped to claude")
	if dh_c, found := cs_find_by_name(cs_arr(inv2, "deckhand_skills"), "chain"); found {
		for sh in cs_arr(dh_c, "shadowed_by") {
			sho := sh.(json.Object)
			if cs_str(sho, "harness") == "pi" && cs_bool(sho, "pi_native_wins") do witnesses.multihop_shadow += 1
		}
	}

	_ = adoption_remove_recursive_nofollow(dh_chain)
	skills_snapshot_reset_for_test()
	exec_c, ok_ec := cs_adopt_skill_exec(t, Skill_Adopt{source_path = claude_chain, archive_source = true, cleanup_symlinks = true}, fx.ui)
	if !ok_ec do return
	testing.expect(t, !os.exists(claude_chain) && !memory_is_symlink_path(pi_chain) && !memory_is_symlink_path(codex_chain), "multi-hop unlinked")
	testing.expect(t, run_command(Adoption_Restore{id = cs_str(exec_c, "adopt_id")}, fx.ui).ok && os.is_dir(claude_chain) && memory_is_symlink_path(pi_chain) && memory_is_symlink_path(codex_chain), "multi-hop restored")

	// 5. Symlinked dotfiles parent (~/.codex -> dotfiles/codex_dot): symlink inside preserved & reported in kept_symlinks.
	_ = posix.unlink(strings.clone_to_cstring(codex_chain, context.temp_allocator))
	_ = adoption_remove_recursive_nofollow(fmt.tprintf("%s/.codex", fx.fake_home))
	codex_dot := fmt.tprintf("%s/dotfiles/codex_dot", fx.real_root)
	os.make_directory_all(codex_dot)
	if !cs_symlink(t, codex_dot, fmt.tprintf("%s/.codex", fx.fake_home)) do return
	codex_agents := fmt.tprintf("%s/.codex/AGENTS.md", fx.fake_home)
	if !cs_symlink(t, claude_md, codex_agents) do return

	exec_d, ok_ed := cs_adopt_inst_exec(t, Instructions_Adopt{source_path = claude_md, target = "global", archive_source = true, cleanup_symlinks = true}, fx.ui)
	if !ok_ed do return
	if testing.expect(t, !memory_is_symlink_path(pi_agents) && memory_is_symlink_path(codex_agents) && len(cs_arr(exec_d, "kept_symlinks")) >= 1, "dotfiles parent symlink preserved") {
		witnesses.dotfiles_kept += 1
	}

	testing.expect_value(t, witnesses.inst_dedup, 1)
	testing.expect_value(t, witnesses.skill_dedup, 1)
	testing.expect_value(t, witnesses.order_pref, 1)
	testing.expect(t, witnesses.multihop_shadow >= 1, "pi_native_wins shadow preserved after dedup")
	testing.expect_value(t, witnesses.dotfiles_kept, 1)
}

// ---- 3. Bulk adopt (duplicate_slug, duplicate_identical, excluded, symlink copy-only, harnesses) & bulk trust matrix ----

@(test)
skills_adopt_all_and_trust_all_matrix :: proc(t: ^testing.T) {
	fx, alloc := cs_fixture_begin(t, "cba-bulk-matrix")
	context.allocator = alloc

	// Seed native skills covering every bulk-adopt classification.
	alpha_dir := cs_write_skill(fmt.tprintf("%s/.agents/skills/alpha", fx.fake_home), "alpha", "Alpha skill", "", "\n1. Run alpha.\n")
	if !testing.expect(t, cs_write_file(fmt.tprintf("%s/bin/run.sh", alpha_dir), "#!/bin/sh\necho ok\n", executable = true)) do return
	_ = cs_write_skill(fmt.tprintf("%s/.claude/skills/alpha", fx.fake_home), "alpha", "Conflicting alpha", "", "\n1. Different.\n")
	beta_dir := cs_write_skill(fmt.tprintf("%s/.codex/skills/beta", fx.fake_home), "beta", "Beta skill", "", "\n1. Run beta.\n")
	gamma_dir := cs_write_skill(fmt.tprintf("%s/.gemini/antigravity/skills/gamma", fx.fake_home), "gamma", "Agy gamma", "", "\n1. Run gamma.\n")
	_ = cs_write_skill(fmt.tprintf("%s/.claude/skills/excl", fx.fake_home), "excl", "Excluded", "", "\n1. Skip.\n")

	same_md := "---\nname: same\ndescription: Identical skill\n---\n\n1. Identical step.\n"
	pi_same := fmt.tprintf("%s/.pi/agent/skills/same", fx.fake_home)
	_ = cs_write_file(fmt.tprintf("%s/SKILL.md", pi_same), same_md)
	_ = cs_write_file(fmt.tprintf("%s/.claude/skills/same/SKILL.md", fx.fake_home), same_md)

	ext_dir := cs_write_skill(fmt.tprintf("%s/ext_symlink_target", fx.real_root), "linked-ext", "External linked", "", "\n1. Linked.\n")
	co_sym := fmt.tprintf("%s/.codex/skills/linked-ext", fx.fake_home)
	if !cs_symlink(t, ext_dir, co_sym) do return

	// 1. Dry-run preview reports count=5 (alpha, beta, gamma, linked-ext, same) and all 3 skip reasons.
	dry, ok1 := cs_json_obj(t, run_command(Skills_Adopt_All{exclude_slugs = "excl", harnesses = "pi,claude"}, fx.ui))
	if !ok1 do return
	digest := cs_str(dry, "digest")
	testing.expect(t, cs_bool(dry, "dry_run") && cs_int(dry, "count") == 5 && digest != "", "bulk dry-run count=5")
	skips := make(map[string]int, 4, context.temp_allocator)
	for el in cs_arr(dry, "skipped") do skips[cs_str(el.(json.Object), "reason")] += 1
	testing.expect(t, skips["duplicate_slug"] == 1 && skips["duplicate_identical"] == 1 && skips["excluded"] == 1, "all 3 skip reasons witnessed")

	// Digest mismatch refused.
	testing.expect(t, !run_command(Skills_Adopt_All{expected_digest = "deadbeef", exclude_slugs = "excl"}, fx.ui).ok, "digest mismatch refused")

	// Execute bulk adopt: real dirs archived (including agy gamma), external symlink kept copy-only, harnesses scope applied.
	exec, ok2 := cs_json_obj(t, run_command(Skills_Adopt_All{archive_source = true, cleanup_symlinks = true, harnesses = "pi,claude", expected_digest = digest, exclude_slugs = "excl"}, fx.ui))
	if !ok2 do return
	testing.expect(t, cs_int(exec, "adopted_count") == 5 && len(cs_arr(exec, "failed")) == 0, "all 5 adopted cleanly")
	testing.expect(t, !os.exists(alpha_dir) && !os.exists(beta_dir) && !os.exists(gamma_dir) && !os.exists(pi_same), "real native skills archived")
	testing.expect(t, memory_is_symlink_path(co_sym), "external symlink stayed copy-only")

	inv1, _ := cs_json_obj(t, run_command(Skills_Inventory{}, fx.ui))
	same_obj, found_same := cs_find_by_name(cs_arr(inv1, "deckhand_skills"), "same")
	testing.expect(t, found_same && len(cs_arr(same_obj, "scope_harnesses")) == 2, "harnesses scope applied")

	// 2. Skills_Trust_All matrix: modified adopted (alpha), untrusted agent (atlas-helper), archived dirty (arch-sk),
	//    clean trusted (clean-sk), malformed frontmatter (bad-fm), and valid dirty (dirty-sk).
	sdir := skills_store_dir(context.temp_allocator)
	_ = cs_write_file(fmt.tprintf("%s/alpha/bin/run.sh", sdir), "#!/bin/sh\necho updated\n")

	agent_sk := cs_write_skill(fmt.tprintf("%s/atlas-helper", sdir), "atlas-helper", "Agent helper", "version: 1\ncreated_by: agent\nstatus: active\n", "\n1. Run helper.\n\n## Error Recovery\n- Check.\n")
	_ = cs_write_file(fmt.tprintf("%s/scripts/check.sh", agent_sk), "#!/bin/sh\necho hi\n")
	arch_sk := cs_write_skill(fmt.tprintf("%s/arch-sk", sdir), "arch-sk", "Archived", "version: 1\ncreated_by: user\nstatus: archived\n")
	_ = cs_write_file(fmt.tprintf("%s/bin/a.sh", arch_sk), "#!/bin/sh\necho a\n")
	clean_sk := cs_write_skill(fmt.tprintf("%s/clean-sk", sdir), "clean-sk", "Clean", "version: 1\ncreated_by: user\nstatus: active\n")
	_ = cs_write_file(fmt.tprintf("%s/bin/c.sh", clean_sk), "#!/bin/sh\necho c\n")
	_, _, terr := skill_assets_trust_slug("clean-sk")
	testing.expect(t, terr == "", terr)
	_ = cs_write_file(fmt.tprintf("%s/bad-fm/SKILL.md", sdir), "not valid frontmatter at all\n")
	_ = cs_write_file(fmt.tprintf("%s/bad-fm/bin/b.sh", sdir), "#!/bin/sh\necho b\n")
	dirty_sk := cs_write_skill(fmt.tprintf("%s/dirty-sk", sdir), "dirty-sk", "Dirty", "version: 1\ncreated_by: user\nstatus: active\n")
	_ = cs_write_file(fmt.tprintf("%s/bin/d.sh", dirty_sk), "#!/bin/sh\necho d\n")

	skills_snapshot_reset_for_test()
	st_before := skill_assets_status("atlas-helper", agent_sk, "agent", context.temp_allocator)
	testing.expect(t, st_before.has_assets && !st_before.trusted && st_before.dirty, "agent skill dirty & untrusted")
	{
		sync.lock(&skills_mu)
		_, _ = skills_sync_harnesses_locked()
		sync.unlock(&skills_mu)
	}
	export_check := fmt.tprintf("%s/harness-skills/pi/atlas-helper/scripts/check.sh", skills_data_base_dir(context.temp_allocator))
	testing.expect(t, !os.exists(export_check), "untrusted agent sibling NEVER exported")

	inv2, _ := cs_json_obj(t, run_command(Skills_Inventory{}, fx.ui))
	arch_obj, found_arch := cs_find_by_name(cs_arr(inv2, "deckhand_skills"), "arch-sk")
	testing.expect(t, found_arch && !cs_bool(arch_obj["assets"].(json.Object), "dirty") && !cs_bool(arch_obj["assets"].(json.Object), "trusted"), "archived skill reports dirty=false, trusted=false")

	ta, ok3 := cs_json_obj(t, run_command(Skills_Trust_All{}, fx.ui))
	if !ok3 do return
	tr_names := cs_names(cs_arr(ta, "trusted"))
	testing.expect_value(t, cs_int(ta, "trusted_count"), 3)
	for want in ([3]string{"alpha", "atlas-helper", "dirty-sk"}) {
		testing.expectf(t, cs_has(tr_names[:], want), "Skills_Trust_All missed %s", want)
	}
	testing.expect(t, os.exists(export_check), "trusted agent sibling exported")
}

// ---- 4. Targeted single-item discovery skips unrelated & prefix-similar projects ----

@(test)
customization_single_item_targeted_project_discovery :: proc(t: ^testing.T) {
	fx, alloc := cs_fixture_begin(t, "cba-single-proj")
	context.allocator = alloc

	pi_agents := fmt.tprintf("%s/.pi/agent/AGENTS.md", fx.fake_home)
	claude_md := fmt.tprintf("%s/.claude/CLAUDE.md", fx.fake_home)
	gem_agents := fmt.tprintf("%s/.gemini/AGENTS.md", fx.fake_home)
	_ = cs_write_file(pi_agents, "# Home rules\n- Keep builds fast.\n")
	if !cs_symlink(t, pi_agents, claude_md) || !cs_symlink(t, pi_agents, gem_agents) do return

	agents_tdd := cs_write_skill(fmt.tprintf("%s/.agents/skills/tdd", fx.fake_home), "tdd", "TDD", "", "\n1. Write failing test.\n")
	pi_tdd := fmt.tprintf("%s/.pi/agent/skills/tdd", fx.fake_home)
	if !cs_symlink(t, agents_tdd, pi_tdd) do return

	match_proj := fmt.tprintf("%s/proj-match", fx.real_root)
	other_proj := fmt.tprintf("%s/proj-match-other", fx.real_root) // shares prefix to test path boundary
	match_cop_inst := fmt.tprintf("%s/.github/copilot-instructions.md", match_proj)
	other_cop_inst := fmt.tprintf("%s/.github/copilot-instructions.md", other_proj)
	_ = cs_write_file(match_cop_inst, "# Match repo copilot instructions\n")
	_ = cs_write_file(other_cop_inst, "# Other repo copilot instructions\n")
	match_cop_sk := cs_write_skill(fmt.tprintf("%s/.github/skills/repo-skill", match_proj), "repo-skill", "Repo copilot skill")
	other_cop_sk := cs_write_skill(fmt.tprintf("%s/.github/skills/other-skill", other_proj), "other-skill", "Other repo skill")

	clear(&state.projects)
	append(&state.projects, Project{id = 1, name = "MatchProj", cwd = match_proj}, Project{id = 2, name = "OtherProj", cwd = other_proj})
	for i in 0 ..< 60 {
		append(&state.projects, Project{id = u64(10 + i), name = fmt.tprintf("Unrelated%d", i), cwd = fmt.tprintf("%s/unrelated-%d", fx.real_root, i)})
	}

	// Targeted home discovery skips all 62 projects while preserving home aliases.
	home_insts := customization_discover_native_instructions(context.temp_allocator, only_project_for_path = pi_agents)
	saw_pi := false
	for nf in home_insts {
		if nf.source_path == pi_agents { saw_pi = true; testing.expect_value(t, len(nf.linked_paths), 2) }
		testing.expect(t, nf.source_path != match_cop_inst && nf.source_path != other_cop_inst, "home inst skips projects")
	}
	testing.expect(t, saw_pi, "home pi AGENTS.md found")

	proj_insts := customization_discover_native_instructions(context.temp_allocator, only_project_for_path = match_cop_inst)
	saw_mi := false
	for nf in proj_insts {
		if nf.source_path == match_cop_inst {
			saw_mi = nf.harness == "copilot" && nf.account == "MatchProj" && nf.read_only && !nf.can_archive
		}
		testing.expect(t, nf.source_path != other_cop_inst, "prefix-similar project skipped")
	}
	testing.expect(t, saw_mi, "matching project copilot instructions found")

	home_skills := customization_discover_native_skills(context.temp_allocator, only_project_for_path = agents_tdd)
	saw_tdd := false
	for ns in home_skills {
		if ns.source_path == agents_tdd { saw_tdd = true; testing.expect_value(t, len(ns.linked_paths), 1) }
		testing.expect(t, ns.source_path != match_cop_sk && ns.source_path != other_cop_sk, "home skill skips projects")
	}
	testing.expect(t, saw_tdd, "home tdd skill found")

	proj_skills := customization_discover_native_skills(context.temp_allocator, only_project_for_path = match_cop_sk)
	saw_ms := false
	for ns in proj_skills {
		if ns.source_path == match_cop_sk {
			saw_ms = ns.harness == "copilot" && ns.account == "MatchProj" && ns.read_only && !ns.can_archive
		}
		testing.expect(t, ns.source_path != other_cop_sk, "prefix-similar project skill skipped")
	}
	testing.expect(t, saw_ms, "matching project copilot skill found")

	// End-to-end single-item adopt: home archived + aliases cleaned; project Copilot read_only & archive refused.
	exec_hi, ok_hi := cs_adopt_inst_exec(t, Instructions_Adopt{source_path = pi_agents, target = "global", archive_source = true, cleanup_symlinks = true}, fx.ui)
	if !ok_hi do return
	testing.expect(t, cs_bool(exec_hi, "archived") && !memory_is_symlink_path(claude_md) && !memory_is_symlink_path(gem_agents), "home inst adopted")

	dry_ci, _ := cs_json_obj(t, run_command(Instructions_Adopt{source_path = match_cop_inst, target = "copilot"}, fx.ui))
	testing.expect(t, cs_str(dry_ci, "harness") == "copilot" && cs_str(dry_ci, "account") == "MatchProj" && !cs_bool(dry_ci, "can_archive"), "project copilot inst read_only")
	testing.expect(t, !run_command(Instructions_Adopt{source_path = match_cop_inst, target = "copilot", archive_source = true, expected_digest = cs_str(dry_ci, "digest")}, fx.ui).ok, "archive project copilot inst refused")

	exec_hs, ok_hs := cs_adopt_skill_exec(t, Skill_Adopt{source_path = agents_tdd, archive_source = true, cleanup_symlinks = true}, fx.ui)
	if !ok_hs do return
	testing.expect(t, cs_bool(exec_hs, "archived") && !memory_is_symlink_path(pi_tdd), "home skill adopted")

	dry_cs, _ := cs_json_obj(t, run_command(Skill_Adopt{source_path = match_cop_sk}, fx.ui))
	testing.expect(t, cs_str(dry_cs, "harness") == "copilot" && cs_str(dry_cs, "account") == "MatchProj" && !cs_bool(dry_cs, "can_archive"), "project copilot skill read_only")
	testing.expect(t, !run_command(Skill_Adopt{source_path = match_cop_sk, archive_source = true, expected_digest = cs_str(dry_cs, "digest")}, fx.ui).ok, "archive project copilot skill refused")

	// Full discovery still scans both projects.
	found_mi, found_oi, found_ms, found_os := false, false, false, false
	for nf in customization_discover_native_instructions(context.temp_allocator) {
		if nf.source_path == match_cop_inst do found_mi = true
		if nf.source_path == other_cop_inst do found_oi = true
	}
	for ns in customization_discover_native_skills(context.temp_allocator) {
		if ns.source_path == match_cop_sk do found_ms = true
		if ns.source_path == other_cop_sk do found_os = true
	}
	testing.expect(t, found_mi && found_oi && found_ms && found_os, "full discovery scans both projects")
}

// ---- 5..11. #574 atomic admission, capacity, late-failure, held-override, copy-staging & race pins ----

@(private = "file")
adopt_fail_path: string
@(private = "file")
adopt_fail_count: int

@(test)
adoption_bulk_capacity_refuses_both_commands_before_archive :: proc(t: ^testing.T) {
	fx, alloc := cs_fixture_begin(t, "cba-capacity")
	context.allocator = alloc
	for name in ([2]string{"alpha", "beta"}) {
		testing.expect(t, tk_write(fmt.tprintf("%s/.agents/skills/%s/SKILL.md", fx.fake_home, name), "# Native skill\n"))
		testing.expect(t, tk_write(fmt.tprintf("%s/.claude/agents/%s.md", fx.fake_home, name), "Native assistant.\n"))
	}
	full := `{"v":1,"next_change_id":9223372036854775806,"entries":[],"changes":[]}`
	testing.expect(t, tk_write(ledger_file_path(), full))
	ledger_reset(fx.ir.data_root)
	dry, ok := cs_json_obj(t, run_command(Skills_Adopt_All{}, fx.ui))
	if !ok do return
	testing.expect_value(t, cs_int(dry, "count"), 2)
	r := run_command(Skills_Adopt_All{archive_source = true, expected_digest = cs_str(dry, "digest")}, fx.ui)
	testing.expect(t, !r.ok && strings.contains(r.error, "capacity"), r.error)
	body, _ := os.read_entire_file(ledger_file_path(), context.temp_allocator)
	testing.expect(t, string(body) == full)
	r = run_command(Subagents_Adopt_All{archive_native = true}, fx.ui)
	testing.expect(t, !r.ok && strings.contains(r.error, "capacity"), r.error)
	for name in ([2]string{"alpha", "beta"}) {
		testing.expect(t, os.exists(fmt.tprintf("%s/.agents/skills/%s/SKILL.md", fx.fake_home, name)))
		testing.expect(t, os.exists(fmt.tprintf("%s/.claude/agents/%s.md", fx.fake_home, name)))
		testing.expect(t, !os.exists(fmt.tprintf("%s/skills/%s", fx.ir.notes, name)))
		testing.expect(t, !os.exists(fmt.tprintf("%s/instructions/agents/%s.md", fx.ir.notes, name)))
	}
	testing.expect(t, !os.exists(adoption_backups_root()) && !os.exists(fmt.tprintf("%s/ledger-backups", fx.ir.data_root)))
}

@(test)
adoption_bulk_late_failure_preserves_sibling_and_stops :: proc(t: ^testing.T) {
	fx, alloc := cs_fixture_begin(t, "cba-late")
	context.allocator = alloc
	for name in ([3]string{"alpha", "beta", "third"}) {
		testing.expect(t, tk_write(fmt.tprintf("%s/.agents/skills/%s/SKILL.md", fx.fake_home, name), "# Native skill\n"))
	}
	testing.expect(t, tk_write(fmt.tprintf("%s/.agents/skills/beta/a.txt", fx.fake_home), "original"))
	dry, ok := cs_json_obj(t, run_command(Skills_Adopt_All{}, fx.ui))
	if !ok do return
	adopt_fail_path = fmt.tprintf("%s/skills/beta", fx.ir.notes)
	testing.cleanup(t, proc(_: rawptr) { adopt_fail_path = "" }, nil)
	adopt_fail_count = 0
	ledger_write_fail_hook = proc() -> bool {
		adopt_fail_count += 1
		if adopt_fail_count != 2 do return false
		_ = tk_write(fmt.tprintf("%s/added.txt", adopt_fail_path), "external")
		_ = tk_write(fmt.tprintf("%s/a.txt", adopt_fail_path), "edited")
		return true
	}
	r := run_command(Skills_Adopt_All{archive_source = true, expected_digest = cs_str(dry, "digest")}, fx.ui)
	testing.expect(t, r.ok && json_path(r.data, "adopted_count") == "1" && adopt_fail_count == 2, r.error)
	testing.expect(t, os.exists(fmt.tprintf("%s/added.txt", adopt_fail_path)) && os.exists(fmt.tprintf("%s/a.txt", adopt_fail_path)))
	testing.expect(t, os.exists(fmt.tprintf("%s/.agents/skills/beta/SKILL.md", fx.fake_home)) && !os.exists(fmt.tprintf("%s/skills/third", fx.ir.notes)))
}

@(test)
instruction_held_override_refuses_before_archive :: proc(t: ^testing.T) {
	fx, alloc := cs_fixture_begin(t, "cba-held-override")
	context.allocator = alloc
	src := fmt.tprintf("%s/.pi/agent/AGENTS.md", fx.fake_home)
	testing.expect(t, tk_write(src, "# Native rules\n"))
	path := fmt.tprintf("%s/instructions/overrides.json", fx.ir.notes)
	for body in ([2]string{`{"pi":"inherit"}`, `{"pi":"append"}`}) {
		testing.expect(t, tk_write(path, body))
		_, ok, err := ledger_record_internal("override", .Prompt, path, "user", "", "")
		if !testing.expect(t, ok, err) do return
	}
	adopt_fail_count = 0
	ledger_write_fail_hook = proc() -> bool { adopt_fail_count += 1; return adopt_fail_count == 3 }
	r := run_command(Ledger_Undo{id = "override"}, fx.ui)
	ledger_write_fail_hook = nil
	if !testing.expect(t, !r.ok && adopt_fail_count == 3, r.error) do return
	c := Instructions_Adopt{source_path = src, target = "pi", archive_source = true, mode = "replace"}
	dry, ok := cs_json_obj(t, run_command(c, fx.ui))
	if !ok do return
	c.expected_digest = cs_str(dry, "digest")
	r = run_command(c, fx.ui)
	testing.expect(t, !r.ok && os.exists(src) && !os.exists(adoption_backups_root()), "refuse before source move")
	testing.expect(t, !run_command(Instructions_Set{target = "pi", mode = "append"}, fx.ui).ok)
	b, _ := os.read_entire_file(path, context.temp_allocator)
	testing.expect_value(t, string(b), `{"pi":"inherit"}`)
}

@(test)
adoption_restore_keeps_copy_until_drop_and_manifest :: proc(t: ^testing.T) {
	fx, alloc := cs_fixture_begin(t, "cba-restore-copy")
	context.allocator = alloc
	src := fmt.tprintf("%s/.pi/agent/AGENTS.md", fx.fake_home)
	testing.expect(t, tk_write(src, "# Native rules\n"))
	a, ok2 := cs_adopt_inst_exec(t, Instructions_Adopt{source_path = src, target = "pi", mode = "replace", archive_source = true}, fx.ui)
	if !ok2 do return
	cmd := Adoption_Restore{id = cs_str(a, "adopt_id"), remove_deckhand_copy = true}
	payload := fmt.tprintf("%s/%s/payload/AGENTS.md", adoption_backups_root(), cmd.id)
	dest := cs_str(a, "dest_path")

	ledger_write_fail_hook = proc() -> bool { return true }
	r := run_command(cmd, fx.ui)
	ledger_write_fail_hook = nil
	testing.expect(t, !r.ok && os.exists(payload) && os.exists(dest) && !os.exists(src) && instruction_override_mode("pi") == .Replace, r.error)

	memory_write_set_fail_hook(proc(path: string) -> bool { return strings.has_suffix(path, "/manifest.json") })
	r = run_command(cmd, fx.ui)
	memory_write_set_fail_hook(nil)
	testing.expect(t, !r.ok && os.exists(src) && !os.exists(dest) && strings.contains(r.error, "do not retry"), r.error)
	entries, _ := os.read_all_directory_by_path(filepath.dir(dest), context.temp_allocator)
	kept := false
	for e in entries {
		bytes, _ := os.read_entire_file(fmt.tprintf("%s/%s", filepath.dir(dest), e.name), context.temp_allocator)
		if string(bytes) == "# Native rules\n" && strings.contains(r.error, e.name) do kept = true
	}
	testing.expect(t, kept, "staged Deckhand copy retained & named in error")
}

@(test)
adoption_bulk_trust_failure_reports_committed_prefix :: proc(t: ^testing.T) {
	fx, alloc := cs_fixture_begin(t, "cba-trust-prefix")
	context.allocator = alloc
	for name in ([3]string{"alpha", "beta", "third"}) {
		dir := fmt.tprintf("%s/.agents/skills/%s", fx.fake_home, name)
		testing.expect(t, tk_write(fmt.tprintf("%s/SKILL.md", dir), "# Native skill\n"))
		testing.expect(t, tk_write(fmt.tprintf("%s/docs/a.txt", dir), "sample"))
	}
	dry, ok := cs_json_obj(t, run_command(Skills_Adopt_All{}, fx.ui))
	if !ok do return
	adopt_fail_count = 0
	memory_write_set_fail_hook(proc(path: string) -> bool {
		if !strings.has_suffix(path, "skill-asset-manifests.json") do return false
		adopt_fail_count += 1
		return adopt_fail_count == 2
	})
	r := run_command(Skills_Adopt_All{expected_digest = cs_str(dry, "digest")}, fx.ui)
	testing.expect(t, r.ok && json_path(r.data, "adopted_count") == "2" && strings.contains(r.data, "trust save failed"), r.error)
	testing.expect(t, os.exists(fmt.tprintf("%s/skills/beta/SKILL.md", fx.ir.notes)) && !os.exists(fmt.tprintf("%s/skills/third", fx.ir.notes)))
}

@(test)
adoption_symlinked_marker_is_copy_only_in_single_and_bulk :: proc(t: ^testing.T) {
	fx, alloc := cs_fixture_begin(t, "cba-copy-marker")
	context.allocator = alloc
	root := fmt.tprintf("%s/.agents/skills", fx.fake_home)
	linked := fmt.tprintf("%s/linked", root)
	marker := fmt.tprintf("%s/SKILL.md", linked)
	target := fmt.tprintf("%s/native.md", fx.real_root)
	testing.expect(t, tk_write(target, "# Linked guide\n") && tk_write(fmt.tprintf("%s/guide.txt", linked), "asset"))
	if !cs_symlink(t, target, marker) do return
	testing.expect(t, tk_write(fmt.tprintf("%s/normal/SKILL.md", root), "# Normal guide\n"))

	one := Skill_Adopt{source_path = linked, name = "single"}
	dry, ok := cs_json_obj(t, run_command(one, fx.ui))
	if !ok do return
	one.expected_digest = cs_str(dry, "digest")
	one.archive_source = true
	testing.expect(t, !run_command(one, fx.ui).ok, "archive_source refused on symlinked SKILL.md")
	one.archive_source = false
	testing.expect(t, run_command(one, fx.ui).ok, "copy-only single adopt succeeds")

	dry2, ok2 := cs_json_obj(t, run_command(Skills_Adopt_All{}, fx.ui))
	if !ok2 do return
	testing.expect_value(t, cs_int(dry2, "count"), 2)
	r := run_command(Skills_Adopt_All{archive_source = true, expected_digest = cs_str(dry2, "digest")}, fx.ui)
	testing.expect(t, r.ok && json_path(r.data, "adopted_count") == "2", r.error)
	for name in ([2]string{"single", "linked"}) {
		b, _ := os.read_entire_file(fmt.tprintf("%s/skills/%s/SKILL.md", fx.ir.notes, name), context.temp_allocator)
		testing.expect(t, strings.contains(string(b), "Linked guide"))
	}
	testing.expect(t, memory_is_symlink_path(marker) && os.exists(target) && !os.exists(fmt.tprintf("%s/normal", root)))
}

@(test)
adoption_subagents_destination_appears_before_admission :: proc(t: ^testing.T) {
	fx, alloc := cs_fixture_begin(t, "cba-dest-race")
	context.allocator = alloc
	for name in ([2]string{"alpha", "beta"}) {
		testing.expect(t, tk_write(fmt.tprintf("%s/.claude/agents/%s.md", fx.fake_home, name), "Native assistant.\n"))
	}
	subagent_test_before_bulk_admission = proc(last: string) { _ = tk_write(last, "new occupant") }
	r := run_command(Subagents_Adopt_All{archive_native = true}, fx.ui)
	testing.expect(t, !r.ok && strings.contains(r.error, "destination already exists"), r.error)
	occupied := 0
	for name in ([2]string{"alpha", "beta"}) {
		testing.expect(t, os.exists(fmt.tprintf("%s/.claude/agents/%s.md", fx.fake_home, name)))
		if body, err := os.read_entire_file(fmt.tprintf("%s/instructions/agents/%s.md", fx.ir.notes, name), context.temp_allocator); err == nil {
			testing.expect_value(t, string(body), "new occupant")
			occupied += 1
		}
	}
	testing.expect(t, occupied == 1 && !os.exists(adoption_backups_root()) && !os.exists(ledger_file_path()))
}
