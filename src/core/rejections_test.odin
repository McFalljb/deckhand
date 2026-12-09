package core

import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import jg "../jsonguard"

@(test)
rejections_record_block_list_restore_and_caller_gates :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-rejections-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	data_d := fmt.tprintf("%s/data", root)
	os.make_directory_all(data_d)

	old_home_root := home_root
	defer {
		home_root = old_home_root
	}
	home_root = data_d

	sig := proposal_memory_signature("lesson", "Always run foo before bar")
	skey := proposal_scope_key("/proj/a", "pi", "qwen3.5")

	b0, e0 := rejection_is_blocked(sig, "memory", skey)
	testing.expect(t, !b0 && e0 == "", "unrecorded signature must not be blocked")

	rec, rok, rerr := rejection_record(sig, "memory", skey, "Always run foo before bar", "not applicable")
	if !testing.expectf(t, rok && rerr == "", "rejection_record failed: %s", rerr) do return
	testing.expect(t, strings.has_prefix(rec.id, "rej_"), rec.id)

	// Verify 0600 permissions on rejected-proposals.json.
	rpath := rejection_store_path(context.temp_allocator)
	st: posix.stat_t
	testing.expect(t, posix.lstat(strings.clone_to_cstring(rpath, context.temp_allocator), &st) == .OK, "lstat rejected-proposals.json")
	testing.expect_value(t, st.st_mode & {.IRUSR, .IWUSR, .IXUSR, .IRGRP, .IWGRP, .IXGRP, .IROTH, .IWOTH, .IXOTH}, posix.mode_t{.IRUSR, .IWUSR})

	// Exact scope is blocked; different scope is not blocked.
	b1, e1 := rejection_is_blocked(sig, "memory", skey)
	testing.expect(t, b1 && e1 == "", "recorded signature must be blocked")
	b2, e2 := rejection_is_blocked(sig, "memory", proposal_scope_key("/proj/other", "pi", "qwen3.5"))
	testing.expect(t, !b2 && e2 == "", "other scope must not be blocked")
	b3, e3 := rejection_is_blocked(sig, "skill", skey)
	testing.expect(t, !b3 && e3 == "", "other surface must not be blocked")

	// P1-A1: Panel callers are refused Rejection_List (who = .User); UI & paired web UI succeed.
	ls_panel := run_command(Rejection_List{}, Caller{kind = .Panel, tab_id = 1})
	testing.expect(t, !ls_panel.ok, "panel caller must be refused rejection_list")
	ls_web := run_command(Rejection_List{}, Caller{kind = .UI, web = true})
	testing.expectf(t, ls_web.ok, "paired web UI caller must be allowed rejection_list: %s", ls_web.error)

	// Rejection_List returns the entry.
	ls := run_command(Rejection_List{}, Caller{kind = .UI})
	if !testing.expectf(t, ls.ok, "rejection_list failed: %s", ls.error) do return
	v, jerr := jg.parse_string(ls.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if !testing.expect(t, jerr == nil, "parse rejection_list JSON") do return
	obj := v.(json.Object)
	testing.expect_value(t, int(obj["count"].(json.Integer)), 1)

	// Non-local / Panel callers are refused Rejection_Restore.
	r_panel := run_command(Rejection_Restore{id = rec.id}, Caller{kind = .Panel, tab_id = 1})
	testing.expect(t, !r_panel.ok, "panel caller must be refused rejection_restore")
	r_web := run_command(Rejection_Restore{id = rec.id}, Caller{kind = .UI, web = true})
	testing.expect(t, !r_web.ok, "web caller must be refused rejection_restore")

	// Local user restores -> no longer blocked!
	r_ok := run_command(Rejection_Restore{id = rec.id}, Caller{kind = .UI})
	if !testing.expectf(t, r_ok.ok, "rejection_restore failed: %s", r_ok.error) do return
	b4, e4 := rejection_is_blocked(sig, "memory", skey)
	testing.expect(t, !b4 && e4 == "", "restored signature must no longer be blocked")

	// P2-A6: Corrupt rejected-proposals.json returns an error so callers fail closed.
	_ = os.write_entire_file(rpath, transmute([]u8)string("{corrupt json"))
	_, e_corrupt := rejection_is_blocked(sig, "memory", skey)
	testing.expect(t, e_corrupt != "", "corrupt rejection store must surface error for fail-closed handling")
}

@(test)
rejections_any_scope_paraphrase_and_forgotten_suppression :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-rej-any-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	data_d := fmt.tprintf("%s/data", root)
	notes_d := fmt.tprintf("%s/notes", root)
	os.make_directory_all(data_d)
	os.make_directory_all(fmt.tprintf("%s/memory", notes_d))

	old_home_root := home_root
	old_home_dir := state.settings.home_dir
	defer {
		home_root = old_home_root
		state.settings.home_dir = old_home_dir
	}
	home_root = data_d
	state.settings.home_dir = notes_d

	// 1. Record rejection at a specific project scope on "memory".
	sig := proposal_memory_signature("lesson", "Always run odin test before pushing commits")
	proj_scope := proposal_scope_key("/proj/alpha", "pi", "claude-sonnet-4")
	_, rok, rerr := rejection_record(sig, "memory", proj_scope, "Always run odin test before pushing commits", "redundant")
	if !testing.expectf(t, rok && rerr == "", "rejection_record: %s", rerr) do return

	// Exact signature is blocked across scopes for the SAME surface, but NOT across surfaces.
	b_exact, _, e_exact := rejection_is_blocked_any_scope(sig, "memory", "unrelated text")
	testing.expect(t, b_exact && e_exact == "", "exact signature must be blocked across scopes on same surface")
	b_diff_surf, _, e_diff_surf := rejection_is_blocked_any_scope(sig, "skill", "Always run odin test before pushing commits")
	testing.expect(t, !b_diff_surf && e_diff_surf == "", "dismissed memory must NOT block a skill proposal")

	// Same-polarity paraphrase with >= 3 shared body tokens and Jaccard >= 0.50 is blocked across scopes.
	other_sig := proposal_memory_signature("fact", "Always run odin test before pushing")
	b_para, _, e_para := rejection_is_blocked_any_scope(other_sig, "memory", "Always run odin test before pushing")
	testing.expect(t, b_para && e_para == "", "same-polarity paraphrased rejected proposal must be blocked")

	// Unrelated proposal is NOT blocked.
	unrel_sig := proposal_memory_signature("preference", "Prefer tabs over spaces in Makefiles")
	b_unrel, _, e_unrel := rejection_is_blocked_any_scope(unrel_sig, "memory", "Prefer tabs over spaces in Makefiles")
	testing.expect(t, !b_unrel && e_unrel == "", "unrelated proposal must not be blocked")

	// P1 #2: Opposite polarity must NOT be blocked ("Always squash..." vs "Never squash...").
	sq_sig := proposal_memory_signature("lesson", "Always squash commits before merging")
	_, rok2, _ := rejection_record(sq_sig, "memory", proj_scope, "Always squash commits before merging", "prefer merge commits")
	testing.expect(t, rok2, "record squash rejection")
	b_opp_sq, _, e_opp_sq := rejection_is_blocked_any_scope(
		proposal_memory_signature("lesson", "Never squash commits before merging"),
		"memory",
		"Never squash commits before merging",
	)
	testing.expect(t, !b_opp_sq && e_opp_sq == "", "dismissing Always squash must NOT block Never squash")

	// P1 #2: Short overlap (< 3 shared tokens / low Jaccard) must NOT be blocked.
	pr_sig := proposal_memory_signature("lesson", "Run ./build.sh test before opening a pull request")
	_, rok3, _ := rejection_record(pr_sig, "memory", proj_scope, "Run ./build.sh test before opening a pull request", "noise")
	testing.expect(t, rok3, "record build.sh rejection")
	b_short, _, e_short := rejection_is_blocked_any_scope(
		proposal_memory_signature("lesson", "Run npm test in web/"),
		"memory",
		"Run npm test in web/",
	)
	testing.expect(t, !b_short && e_short == "", "dismissing Run ./build.sh test must NOT block Run npm test in web/")

	// 2. FORGOTTEN.md:
	//    - Same-polarity paraphrase IS blocked for memory (not for skills).
	//    - Opposite polarity ("Always auto-format...") is NOT blocked by "Never auto-format...".
	_ = os.write_entire_file(
		fmt.tprintf("%s/memory/FORGOTTEN.md", notes_d),
		transmute([]u8)string("# Forgotten\n- Never auto-format generated SQL migration files (2026-11-30 ^mem_deadbeef)\n"),
	)
	f_sig := proposal_memory_signature("lesson", "Never auto-format generated SQL migration files in repo")
	b_forg, reason_forg, e_forg := rejection_is_blocked_any_scope(f_sig, "memory", "Never auto-format generated SQL migration files in repo")
	testing.expectf(t, b_forg && e_forg == "" && strings.contains(reason_forg, "FORGOTTEN.md"), "FORGOTTEN.md must suppress same-polarity paraphrase (got blocked=%v reason=%q err=%q)", b_forg, reason_forg, e_forg)

	b_forg_opp, _, e_forg_opp := rejection_is_blocked_any_scope(
		proposal_memory_signature("lesson", "Always auto-format generated SQL migration files"),
		"memory",
		"Always auto-format generated SQL migration files",
	)
	testing.expect(t, !b_forg_opp && e_forg_opp == "", "FORGOTTEN.md Never auto-format must NOT block Always auto-format")

	b_forg_skill, _, e_forg_skill := rejection_is_blocked_any_scope(f_sig, "skill", "Never auto-format generated SQL migration files in repo")
	testing.expect(t, !b_forg_skill && e_forg_skill == "", "FORGOTTEN.md must NOT block skill proposals")
}

@(test)
rejection_case_mutes_tier1_refusal_expiry_spike_autolift_and_isolation :: proc(t: ^testing.T) {
	root := fmt.tprintf("/tmp/dh-rej-case-test-%d-%d", posix.getpid(), time.now()._nsec)
	_ = os.make_directory_all(fmt.tprintf("%s/metrics", root))
	old_home := home_root
	old_state := state
	home_root = root
	state = {}
	defer {
		home_root = old_home
		state = old_state
		_ = os.remove_all(root)
	}

	t0: i64 = 1760000000

	// 1. Strictly refuses severity_tier == 1 (Harness / MCP Breakage).
	_, ok_t1, err_t1 := rejection_mute_case("case_mcp_111111111111", "MCP tool broken", "noisy", 1, 0.50, 30, t0)
	testing.expect(t, !ok_t1 && strings.contains(err_t1, "tier 1"), "tier 1 mute must be refused")

	// 2. Mutes tier 2 Case with baseline_rate = 0.25 and 30d expiry.
	me, ok_m, err_m := rejection_mute_case("case_pc_222222222222", "Always run odin test before pushing commits", "temporary", 2, 0.25, 30, t0)
	testing.expectf(t, ok_m && err_m == "", "mute failed: %s", err_m)
	testing.expect_value(t, me.target_surface, "case")
	testing.expect_value(t, me.expires_ts, t0 + 30 * 86400)
	testing.expect_value(t, me.baseline_rate_at_suppress, 0.25)

	// 3. Case mute must NEVER interfere with proposal fuzzy matching on memory/skill surfaces.
	blk_mem, _, err_bm := rejection_is_blocked_any_scope("mem_unrelated", "memory", "Always run odin test before pushing commits")
	testing.expect(t, !blk_mem && err_bm == "", "case mute must never block memory proposals")
	blk_case_fuzzy, _, err_cf := rejection_is_blocked_any_scope("case_other_999999999999", "case", "Always run odin test before pushing commits")
	testing.expect(t, !blk_case_fuzzy && err_cf == "", "case mute must never fuzzy-match another case_id")

	// 4. rejection_list_apply emits expires_ts and baseline_rate_at_suppress additively.
	ls := run_command(Rejection_List{}, Caller{kind = .UI})
	testing.expectf(t, ls.ok, "rejection_list: %s", ls.error)
	testing.expect(t, strings.contains(ls.data, `"target_surface":"case"`), ls.data)
	testing.expect(t, strings.contains(ls.data, fmt.tprintf(`"expires_ts":%d`, t0 + 30 * 86400)), ls.data)
	testing.expect(t, strings.contains(ls.data, `"baseline_rate_at_suppress":0.250000`), ls.data)

	// 5. Stays muted below 2x spike and before expiry.
	muted1, lifted1, _, _, err1 := rejection_case_is_muted("case_pc_222222222222", 0.49, t0 + 10 * 86400)
	testing.expect(t, muted1 && !lifted1 && err1 == "", "must remain muted below 2x rate spike")

	// 6. Auto-lifts and removes entry on >= 2x rate spike (0.50 >= 2 * 0.25).
	muted2, lifted2, reason2, _, err2 := rejection_case_is_muted("case_pc_222222222222", 0.50, t0 + 11 * 86400)
	testing.expect(t, !muted2 && lifted2 && reason2 == "rate_spike_2x" && err2 == "", "must auto-lift on >= 2x rate spike")
	list_after_spike, _ := rejection_list_muted_cases(t0 + 11 * 86400)
	testing.expect_value(t, len(list_after_spike), 0)

	// 7. Auto-lifts on expiry (now >= expires_ts).
	_, ok_m2, _ := rejection_mute_case("case_pc_333333333333", "Another case", "wait", 3, 0.10, 7, t0)
	testing.expect(t, ok_m2, "mute 2")
	muted3, lifted3, reason3, _, err3 := rejection_case_is_muted("case_pc_333333333333", 0.10, t0 + 7 * 86400)
	testing.expect(t, !muted3 && lifted3 && reason3 == "expired" && err3 == "", "must auto-lift on expiry")

	// 8. 1-click unmute removes mute immediately.
	_, ok_m3, _ := rejection_mute_case("case_pc_444444444444", "Third case", "pause", 4, 0.0, 90, t0)
	testing.expect(t, ok_m3, "mute 3")
	rem, rerr := rejection_unmute_case("case_pc_444444444444")
	testing.expect(t, rem && rerr == "", "unmute must succeed")
	muted4, _, _, _, _ := rejection_case_is_muted("case_pc_444444444444", 0.0, t0 + 100)
	testing.expect(t, !muted4, "must no longer be muted after unmute")
}

// Adversarial review regressions: Fix #6 (downgrade-safe default 30d Case mute expiry & expired mute pruning before cap).
@(test)
rejection_case_mute_downgrade_expiry_and_pruning :: proc(t: ^testing.T) {
	root := fmt.tprintf("/tmp/dh-rej-case-downgrade-%d-%d", posix.getpid(), time.now()._nsec)
	_ = os.make_directory_all(fmt.tprintf("%s/metrics", root))
	old_home := home_root
	old_state := state
	home_root = root
	state = {}
	defer {
		home_root = old_home
		state = old_state
		_ = os.remove_all(root)
	}

	t0: i64 = 1760000000

	// 1. Downgrade safety: older core stripped expires_ts from a "case" mute entry ->
	//    MUST default to created_ts + 30*86400 (never permanent!).
	rpath := rejection_store_path(context.temp_allocator)
	downgraded := fmt.tprintf(`{{"version":1,"entries":[{{"id":"rej_down0001","signature":"case_pc_downgrade01","target_surface":"case","scope_key":"","summary":"Old mute","reason":"","created_ts":%d}}]}}` + "\n", t0)
	_ = os.write_entire_file(rpath, transmute([]u8)downgraded)
	// Force fresh load (mtime/size change) and test before & at 30d expiry:
	m_before, _, _, ent_before, e_before := rejection_case_is_muted("case_pc_downgrade01", 0.1, t0 + 29 * 86400)
	testing.expectf(t, m_before && e_before == "", "should still be muted at day 29: %s", e_before)
	testing.expect_value(t, ent_before.expires_ts, t0 + 30 * 86400)

	m_after, lifted, reason, _, e_after := rejection_case_is_muted("case_pc_downgrade01", 0.1, t0 + 30 * 86400)
	testing.expectf(t, !m_after && lifted && reason == "expired" && e_after == "", "downgraded case mute must expire at 30d: lifted=%v reason=%s err=%s", lifted, reason, e_after)

	// 2. Expired case mutes MUST be pruned BEFORE trimming to REJECTION_STORE_MAX_ENTRIES (500),
	//    so dead Case mutes never evict valid user proposal rejections!
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"version":1,"entries":[`)
	// First entry: valid user proposal rejection (oldest slot, would be evicted if dead mutes aren't pruned first!).
	fmt.sbprintf(&b, `{{"id":"rej_valid001","signature":"mem_keep_me","target_surface":"memory","scope_key":"","summary":"Keep valid rejection","reason":"","created_ts":%d}}`, t0)
	// Next 499 entries: expired case mutes (expired long before now).
	for i in 0 ..< 499 {
		fmt.sbprintf(&b, `,{{"id":"rej_exp_%04d","signature":"case_exp_%04d","target_surface":"case","scope_key":"","summary":"Dead mute","reason":"","created_ts":%d,"expires_ts":%d}}`,
			i, i, t0 - 100 * 86400, t0 - 10 * 86400)
	}
	strings.write_string(&b, "]}\n")
	_ = os.write_entire_file(rpath, transmute([]u8)strings.to_string(b))

	// Recording 1 more valid proposal rejection triggers rejection_store_save_locked:
	// expired case mutes must be pruned first so rej_valid001 ("mem_keep_me") survives!
	_, rok, rerr := rejection_record("mem_new_one", "memory", "", "New rejection", "")
	testing.expectf(t, rok && rerr == "", "record new rejection: %s", rerr)
	still_blocked, berr := rejection_is_blocked("mem_keep_me", "memory", "")
	testing.expectf(t, still_blocked && berr == "", "valid user rejection must NOT be evicted by expired case mutes")

	// 3. Fix #9: Tier-1 escalation & read_only mode on rejection_case_is_muted.
	_, ok_t2, err_t2 := rejection_mute_case("case_esc_01", "Escalated case", "later", 2, 0.25, 30, t0)
	testing.expectf(t, ok_t2 && err_t2 == "", "mute case_esc_01: %s", err_t2)
	// read_only=true with severity_tier=1 reports muted=false without deleting entry from store:
	m_ro, lifted_ro, reason_ro, _, err_ro := rejection_case_is_muted("case_esc_01", 0.25, t0 + 100, context.temp_allocator, severity_tier = 1, read_only = true)
	testing.expectf(t, !m_ro && !lifted_ro && reason_ro == "tier1_escalation" && err_ro == "", "ro tier1: %v %v %s %s", m_ro, lifted_ro, reason_ro, err_ro)
	still_present, _ := rejection_list_muted_cases(t0 + 100)
	testing.expect_value(t, len(still_present), 1)
	// read_only=false with severity_tier=1 auto-lifts and removes entry:
	m_rw, lifted_rw, reason_rw, _, err_rw := rejection_case_is_muted("case_esc_01", 0.25, t0 + 100, context.temp_allocator, severity_tier = 1, read_only = false)
	testing.expectf(t, !m_rw && lifted_rw && reason_rw == "tier1_escalation" && err_rw == "", "rw tier1: %v %v %s %s", m_rw, lifted_rw, reason_rw, err_rw)
	after_lift, _ := rejection_list_muted_cases(t0 + 100)
	testing.expect_value(t, len(after_lift), 0)
}
