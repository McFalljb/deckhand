package core

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

@(private = "file")
mm_tmp_dir :: proc(tag: string) -> string {
	base := strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")
	if base == "" do base = "/tmp"
	dir := fmt.tprintf("%s/dh-mm-%s-%d-%d", base, tag, posix.getpid(), time.now()._nsec % 1_000_000_000)
	_ = os.make_directory_all(dir, {.Read_User, .Write_User, .Execute_User})
	return dir
}

@(private = "file")
mm_setup :: proc(tag: string) -> string {
	dir := mm_tmp_dir(tag)
	ledger_reset(dir)
	mod_host_reset(dir, no_spawn = true)
	harness_overlays_reset(dir)
	state.settings.mods_enabled = true
	state.settings.mods_paused = false
	state.settings.mods_resumed_ts = 0
	state.settings.dial_mods = .Balanced
	return dir
}

@(private = "file")
mm_teardown :: proc() {
	mod_host_reset()
	harness_overlays_reset()
	state.settings.mods_paused = false
	state.settings.mods_resumed_ts = 0
	for &n in state.notices.items do notice_free(&n)
	delete(state.notices.items)
	state.notices = {}
}

@(test)
mod_metrics_manifest_claim_metric_and_mod_list :: proc(t: ^testing.T) {
	dir := mm_setup("manifest")
	defer mm_teardown()

	// 1. Valid claim, metric, and baseline_metric parse & sanitize cleanly.
	toml_ok := `
id = "focus_helper"
version = "1.0.0"
api = 1
created_by = "agent"
claim = "Cuts wait time\tin half"
metric = "commands.open_session"
baseline_metric = 12.5
capabilities = ["display", "read_state"]
`
	m, ok, err := mod_manifest_parse(toml_ok, expected_id = "focus_helper", allocator = context.temp_allocator)
	testing.expectf(t, ok, "manifest with claim/metric/baseline_metric must parse: %s", err)
	testing.expect_value(t, m.claim, "Cuts wait time in half")
	testing.expect_value(t, m.metric, "commands.open_session")
	testing.expect_value(t, m.baseline_metric, 12.5)

	// 2. Over-length claim (>240) and metric (>96) are rejected; negative baseline_metric rejected.
	long_claim := fmt.tprintf("id = \"x\"\nversion = \"1\"\napi = 1\nclaim = \"%s\"\n", strings.repeat("a", 241, context.temp_allocator))
	_, ok_lc, _ := mod_manifest_parse(long_claim, allocator = context.temp_allocator)
	testing.expect(t, !ok_lc, "claim > 240 bytes must be rejected")

	long_metric := fmt.tprintf("id = \"x\"\nversion = \"1\"\napi = 1\nmetric = \"%s\"\n", strings.repeat("m", 97, context.temp_allocator))
	_, ok_lm, _ := mod_manifest_parse(long_metric, allocator = context.temp_allocator)
	testing.expect(t, !ok_lm, "metric > 96 bytes must be rejected")

	neg_base := "id = \"x\"\nversion = \"1\"\napi = 1\nbaseline_metric = -1\n"
	_, ok_nb, _ := mod_manifest_parse(neg_base, allocator = context.temp_allocator)
	testing.expect(t, !ok_nb, "negative baseline_metric must be rejected")

	// 3. Propose mod, record usage via mod.action and .Mod command, verify mod_list output & persistence.
	_ = os.write_entire_file(
		fmt.tprintf("%s/commands.log", dir),
		transmute([]u8)string(`{"type":"open_session"}\n{"type":"open_session"}\n{"type":"open_session"}\n`),
	)
	rp := run_command(Mod_Propose{
		id            = "focus_helper",
		manifest_toml = toml_ok,
		init_lua      = "return 1",
		why           = "test metrics",
	}, {kind = .Control})
	testing.expectf(t, rp.ok, "propose must succeed: %s", rp.error)

	// Trigger mod.action + a .Mod command; housekeeping commands (Mod_Register_Action, Mod_Report_Error) must NOT bump use_count or last_used_ts.
	ra := run_command(Mod_Action{mod_id = "focus_helper", action_id = "run"}, {kind = .UI})
	testing.expect(t, ra.ok)
	rc := run_command(Get_State{}, {kind = .Mod, mod_id = "focus_helper", mod_caps = {.Display, .Read_State}})
	testing.expect(t, rc.ok)
	rreg := run_command(Mod_Register_Action{action_id = "act1", title = "Act"}, {kind = .Mod, mod_id = "focus_helper", mod_caps = {.Display}})
	testing.expect(t, rreg.ok)
	rok := run_command(Mod_Report_Error{kind = "ok", error = ""}, {kind = .Mod, mod_id = "focus_helper", mod_caps = {.Display}})
	testing.expect(t, rok.ok)

	rl := run_command(Mod_List{}, {kind = .UI})
	testing.expect(t, rl.ok)
	testing.expect(t, strings.contains(rl.data, `"claim":"Cuts wait time in half"`), rl.data)
	testing.expect(t, strings.contains(rl.data, `"metric":"commands.open_session"`), rl.data)
	testing.expect(t, strings.contains(rl.data, `"use_count":2`), rl.data)
	testing.expect(t, strings.contains(rl.data, `"baseline_metric":12.5000`), rl.data)
	testing.expect(t, strings.contains(rl.data, `"current_metric":3.0000`), rl.data)

	// Flush debounced metrics and reload from disk into fresh mod_host state: metrics must persist in mod-state.json!
	mod_host_flush_metrics()
	mod_host_reset(dir, no_spawn = true)
	mod_host_on_startup()
	rec, has := mod_host.mods["focus_helper"]
	testing.expect(t, has)
	if has {
		testing.expect_value(t, rec.use_count, 2)
		testing.expect_value(t, rec.baseline_metric, 12.5)
	}
}

@(test)
mod_metrics_max_20_active_agent_mods_cap :: proc(t: ^testing.T) {
	_ = mm_setup("cap20")
	defer mm_teardown()

	// Create 20 active agent-authored display-only mods (auto-accepted under Balanced).
	for i in 0 ..< MOD_MAX_ACTIVE_AGENT_MODS {
		id := fmt.tprintf("agent_mod_%02d", i)
		toml := fmt.tprintf("id = %q\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", id)
		res := run_command(Mod_Propose{id = id, manifest_toml = toml, init_lua = "return 1"}, {kind = .Control})
		testing.expectf(t, res.ok, "mod %d should be accepted: %s", i, res.error)
	}
	testing.expect_value(t, mod_active_agent_count(), 20)

	// 21st new active agent-authored mod must be refused!
	toml21 := "id = \"agent_mod_21\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n"
	res21 := run_command(Mod_Propose{id = "agent_mod_21", manifest_toml = toml21, init_lua = "return 1"}, {kind = .Control})
	testing.expect(t, !res21.ok, "21st active agent mod must be refused")
	testing.expect(t, strings.contains(res21.error, "active agent-made mod limit reached (20)"), res21.error)

	// Updating an ALREADY active agent mod must still be allowed!
	toml_upd := "id = \"agent_mod_00\"\nversion = \"1.0.1\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n"
	res_upd := run_command(Mod_Propose{id = "agent_mod_00", manifest_toml = toml_upd, init_lua = "return 2"}, {kind = .Control})
	testing.expectf(t, res_upd.ok, "updating existing active agent mod must succeed: %s", res_upd.error)

	// User-authored mods are NOT counted against or blocked by the 20-mod agent cap!
	toml_user := "id = \"user_mod_extra\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n"
	res_user := run_command(Mod_Propose{id = "user_mod_extra", manifest_toml = toml_user, init_lua = "return 1"}, {kind = .UI})
	testing.expectf(t, res_user.ok, "user-authored mod must not be blocked by 20-mod agent cap: %s", res_user.error)

	// Pending elevated agent mod can be proposed under Balanced, then approving it must be refused while at 20.
	toml_elev := "id = \"agent_elev\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"send_text\"]\n"
	res_elev := run_command(Mod_Propose{id = "agent_elev", manifest_toml = toml_elev, init_lua = "return 1"}, {kind = .Control})
	testing.expectf(t, res_elev.ok, "pending elevated proposal should park: %s", res_elev.error)
	res_app_blocked := run_command(Mod_Approve{id = "agent_elev"}, {kind = .UI})
	testing.expect(t, !res_app_blocked.ok, "approving 21st active agent mod must be refused")
	testing.expect(t, strings.contains(res_app_blocked.error, "active agent-made mod limit reached (20)"), res_app_blocked.error)

	// Disabling one active agent mod frees a slot so approval succeeds.
	testing.expect(t, run_command(Mod_Disable{id = "agent_mod_01"}, {kind = .UI}).ok)
	res_app_ok := run_command(Mod_Approve{id = "agent_elev"}, {kind = .UI})
	testing.expectf(t, res_app_ok.ok, "approving after disabling one slot must succeed: %s", res_app_ok.error)
}

@(test)
mod_metrics_curator_report_and_30d_archival :: proc(t: ^testing.T) {
	dir := mm_setup("curator")
	defer mm_teardown()

	// Isolate home_root and state.settings.home_dir so curator-state.json and notes_root stay inside tmp dir
	// (preventing PI_KIT_NOTES_DIR env fallback from writing curator-latest.md into a real notes folder).
	prev_home := home_root
	home_root = dir
	defer home_root = prev_home
	prev_home_dir := state.settings.home_dir
	state.settings.home_dir = dir
	defer state.settings.home_dir = prev_home_dir

	now := time.now()._nsec / 1_000_000_000
	old_ts := now - 35 * 86400

	// Propose one stale agent mod, one active recent agent mod, and one old user mod.
	t_stale := "id = \"stale_agent\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\nclaim = \"old helper\"\nmetric = \"errors\"\nbaseline_metric = 5\ncapabilities = [\"display\"]\n"
	t_fresh := "id = \"fresh_agent\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\nclaim = \"active helper\"\ncapabilities = [\"display\"]\n"
	t_user := "id = \"old_user\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n"
	testing.expect(t, run_command(Mod_Propose{id = "stale_agent", manifest_toml = t_stale, init_lua = "return 1"}, {kind = .Control}).ok)
	testing.expect(t, run_command(Mod_Propose{id = "fresh_agent", manifest_toml = t_fresh, init_lua = "return 1"}, {kind = .Control}).ok)
	testing.expect(t, run_command(Mod_Propose{id = "old_user", manifest_toml = t_user, init_lua = "return 1"}, {kind = .UI}).ok)

	// Backdate stale_agent and old_user to 35 days ago; fresh_agent used today.
	mod_host.mods["stale_agent"].first_seen_ts = old_ts
	mod_host.mods["stale_agent"].last_used_ts = 0
	mod_host.mods["old_user"].first_seen_ts = old_ts
	mod_host.mods["old_user"].last_used_ts = 0
	mod_host_record_use("fresh_agent", 42, false, now)

	// 1. First curator run with apply_archival=true MUST be report-only (first-run safety guard).
	rep1, err1 := curator_build_report(apply_archival = true, now_ts = now, allocator = context.temp_allocator)
	testing.expect_value(t, err1, "")
	testing.expect(t, rep1.first_run_report_only, "first curator run must be report-only")
	testing.expect_value(t, rep1.mod_archive_candidates, 1)
	testing.expect_value(t, rep1.mods_archived_count, 0)
	testing.expect(t, !mod_host.mods["stale_agent"].archived, "first run must not archive stale_agent")
	testing.expect_value(t, mod_host.mods["stale_agent"].first_seen_ts, old_ts)

	// 2. Second curator run with apply_archival=true archives ONLY stale_agent, keeps files on disk, never archives old_user.
	rep2, err2 := curator_build_report(apply_archival = true, now_ts = now, allocator = context.temp_allocator)
	testing.expect_value(t, err2, "")
	testing.expect(t, !rep2.first_run_report_only)
	testing.expect_value(t, rep2.mod_archive_candidates, 1)
	testing.expect_value(t, rep2.mods_archived_count, 1)
	testing.expect(t, mod_host.mods["stale_agent"].archived, "stale_agent must be archived")
	testing.expect_value(t, mod_host.mods["stale_agent"].hold, Mod_Hold.Disabled)
	testing.expect(t, !mod_host.mods["old_user"].archived, "user-authored mod must NEVER be auto-archived")
	testing.expect(t, !mod_host.mods["fresh_agent"].archived, "recently used agent mod must not be archived")

	// Files on disk MUST remain intact (never deleted!).
	testing.expect(t, os.is_file(fmt.tprintf("%s/mods/stale_agent/mod.toml", dir)), "archived mod.toml must remain on disk")
	testing.expect(t, os.is_file(fmt.tprintf("%s/mods/stale_agent/init.lua", dir)), "archived init.lua must remain on disk")

	// Curator report JSON & markdown include mods_summary and Mods & Usage section.
	testing.expect(t, strings.contains(rep2.report_md, "## Mods & Usage"), rep2.report_md)
	testing.expect(t, strings.contains(rep2.report_md, "stale_agent"), rep2.report_md)
	rcmd := run_command(Curator_Report{apply_archival = false}, {kind = .UI})
	testing.expect(t, rcmd.ok)
	testing.expect(t, strings.contains(rcmd.data, `"mods_summary":{`), rcmd.data)
	testing.expect(t, strings.contains(rcmd.data, `"claim":"old helper"`), rcmd.data)

	// Verify curator-latest.md is written strictly inside the temp dir (never leaking to PI_KIT_NOTES_DIR).
	latest_path, latest_ok, latest_err := curator_write_latest_report(context.temp_allocator)
	testing.expect_value(t, latest_err, "")
	testing.expect(t, latest_ok, "curator_write_latest_report must succeed inside temp dir")
	dir_real := fs_real(dir)
	if dir_real == "" do dir_real = dir
	testing.expect(t, strings.has_prefix(latest_path, dir_real) && strings.has_suffix(latest_path, "/memory/curator-latest.md"), latest_path)
	testing.expect(t, os.is_file(fmt.tprintf("%s/memory/curator-latest.md", dir)), "curator-latest.md must exist inside temp dir")
}

@(test)
mod_metrics_undo_circuit_breaker_and_resume_watermark :: proc(t: ^testing.T) {
	dir := mm_setup("breaker")
	defer mm_teardown()

	// Record 5 agent mod proposals (v1 -> v2 updates) and revert 1 (20%): must NOT trip.
	for i in 0 ..< 5 {
		id := fmt.tprintf("cb_mod_%d", i)
		toml := fmt.tprintf("id = %q\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", id)
		testing.expect(t, run_command(Mod_Propose{id = id, manifest_toml = toml, init_lua = "return 1"}, {kind = .Control}).ok)
	}
	testing.expect(t, run_command(Mod_Revert{id = "cb_mod_0"}, {kind = .UI}).ok)
	cb20 := mod_check_circuit_breaker(apply_pause = true)
	testing.expect(t, !cb20.tripped, "20% mod undo rate (1/5) must not trip circuit breaker")
	testing.expect(t, !state.settings.mods_paused)

	// Revert a 2nd agent mod (2/5 = 40% > 30%): MUST trip, auto-pause mods, and emit warning notice!
	testing.expect(t, run_command(Mod_Revert{id = "cb_mod_1"}, {kind = .UI}).ok)
	testing.expect(t, state.settings.mods_paused, "40% mod undo rate must auto-pause mods")
	testing.expect(t, len(state.notices.items) > 0, "circuit breaker must emit warning notice")

	// Local user resumes mods via Set_Mods_Paused{paused = false} -> sets mods_resumed_ts watermark.
	r_res := run_command(Set_Mods_Paused{paused = false}, {kind = .UI})
	testing.expect(t, r_res.ok)
	testing.expect(t, !state.settings.mods_paused)
	testing.expect(t, state.settings.mods_resumed_ts > 0, "mods_resumed_ts watermark must be set on resume")

	// Circuit breaker must NOT immediately re-trip on old pre-resume history!
	cb_after := mod_check_circuit_breaker(apply_pause = true)
	testing.expect(t, !cb_after.tripped, "circuit breaker must not re-trip on history before mods_resumed_ts")
	testing.expect(t, !state.settings.mods_paused)

	// Same edge case as learning: if breaker is tripped while mods_paused is still false,
	// Set_Mods_Paused{paused = false} must still advance mods_resumed_ts and clear the breaker.
	state.settings.mods_resumed_ts = 0
	state.settings.mods_paused = false
	testing.expect(t, mod_check_circuit_breaker(apply_pause = false).tripped, "breaker should be tripped with mods_resumed_ts=0")
	r_res2, ch_res2 := apply_set_mods_paused(Set_Mods_Paused{paused = false}, {kind = .UI})
	testing.expect(t, r_res2.ok && ch_res2, "Set_Mods_Paused(false) must clear tripped mod breaker even when mods_paused==false")
	testing.expect(t, !mod_check_circuit_breaker(apply_pause = false).tripped, "mod breaker must be cleared after resume")
	_ = dir
}

@(test)
mod_metrics_debounced_state_save :: proc(t: ^testing.T) {
	dir := mm_setup("debounce")
	defer mm_teardown()

	toml := "id = \"deb_mod\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n"
	testing.expect(t, run_command(Mod_Propose{id = "deb_mod", manifest_toml = toml, init_lua = "return 1"}, {kind = .Control}).ok)

	// Remove mod-state.json written by propose so we can prove mod_host_record_use does NOT write synchronously.
	sp := mod_state_path(context.temp_allocator)
	_ = os.remove(sp)
	testing.expect(t, !os.is_file(sp), "mod-state.json should be removed before test")

	mod_host_record_use("deb_mod", 15, false)
	testing.expect(t, !os.is_file(sp), "mod_host_record_use must debounce instead of writing mod-state.json synchronously")

	// Stopping hosts (shutdown/pause) flushes dirty metrics to mod-state.json.
	mod_host_stop_all()
	testing.expect(t, os.is_file(sp), "mod_host_stop_all must flush dirty metrics to mod-state.json")

	// Reload and confirm persisted use_count == 1.
	mod_host_reset(dir, no_spawn = true)
	mod_host_on_startup()
	rec, has := mod_host.mods["deb_mod"]
	testing.expect(t, has)
	if has {
		testing.expect_value(t, rec.use_count, 1)
	}
}

@(test)
mod_metrics_revert_backup_does_not_dilute_circuit_breaker :: proc(t: ^testing.T) {
	_ = mm_setup("revert_dilute")
	defer mm_teardown()

	// Agent creates 3 mods + updates each once (6 agent changes total, each with a backup).
	for i in 0 ..< 3 {
		id := fmt.tprintf("dil_mod_%d", i)
		toml1 := fmt.tprintf("id = %q\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", id)
		toml2 := fmt.tprintf("id = %q\nversion = \"1.0.1\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", id)
		testing.expect(t, run_command(Mod_Propose{id = id, manifest_toml = toml1, init_lua = "return 1"}, {kind = .Control}).ok)
		testing.expect(t, run_command(Mod_Propose{id = id, manifest_toml = toml2, init_lua = "return 2"}, {kind = .Control}).ok)
	}

	// User reverts 2 backed-up updates: undo rate MUST be 2/6 = 33.3% > 30% (NOT diluted to 2/8 = 25%)!
	testing.expect(t, run_command(Mod_Revert{id = "dil_mod_0"}, {kind = .UI}).ok)
	testing.expect(t, run_command(Mod_Revert{id = "dil_mod_1"}, {kind = .UI}).ok)

	cb := mod_check_circuit_breaker(apply_pause = false)
	testing.expect_value(t, cb.total_agent_changes, 6)
	testing.expect_value(t, cb.reverted_changes, 2)
	testing.expect(t, cb.tripped, "2/6 = 33.3% undo rate must trip circuit breaker")
	testing.expect(t, state.settings.mods_paused, "reverting 2 of 6 backed-up updates must auto-pause mods")
}

@(test)
mod_metrics_startup_over_cap_preserves_approval_and_unarchive_refreshes_clock :: proc(t: ^testing.T) {
	dir := mm_setup("overcap_unarch")
	defer mm_teardown()

	prev_home := home_root
	home_root = dir
	defer home_root = prev_home
	prev_home_dir := state.settings.home_dir
	state.settings.home_dir = dir
	defer state.settings.home_dir = prev_home_dir

	// 1. Un-archiving a stale archived mod via Mod_Approve must refresh last_used_ts so curator does NOT immediately re-archive it.
	now := time.now()._nsec / 1_000_000_000
	old_ts := now - 40 * 86400
	t_arch := "id = \"arch_mod\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n"
	testing.expect(t, run_command(Mod_Propose{id = "arch_mod", manifest_toml = t_arch, init_lua = "return 1"}, {kind = .Control}).ok)
	mod_host.mods["arch_mod"].first_seen_ts = old_ts
	mod_host.mods["arch_mod"].last_used_ts = 0
	// Two curator runs to pass first-run guard and archive arch_mod.
	_, _ = curator_build_report(apply_archival = true, now_ts = now, allocator = context.temp_allocator)
	_, _ = curator_build_report(apply_archival = true, now_ts = now, allocator = context.temp_allocator)
	testing.expect(t, mod_host.mods["arch_mod"].archived, "arch_mod should be archived")

	// Re-enable via Mod_Approve -> archived cleared and last_used_ts refreshed!
	testing.expect(t, run_command(Mod_Approve{id = "arch_mod"}, {kind = .UI}).ok)
	testing.expect(t, !mod_host.mods["arch_mod"].archived)
	testing.expect(t, mod_host.mods["arch_mod"].last_used_ts >= now - 5, "re-enabling archived mod must refresh last_used_ts")

	// Next curator run must NOT re-archive it.
	rep3, _ := curator_build_report(apply_archival = true, now_ts = now, allocator = context.temp_allocator)
	testing.expect_value(t, rep3.mods_archived_count, 0)
	testing.expect(t, !mod_host.mods["arch_mod"].archived)

	// 2. Startup over-cap preserves has_approved and holds disabled instead of wiping approved_hash.
	// Create 20 active agent mods (plus arch_mod is already active -> let's start fresh in a subdir).
	dir2 := mm_setup("overcap_startup")
	for i in 0 ..< MOD_MAX_ACTIVE_AGENT_MODS {
		id := fmt.tprintf("cap_m_%02d", i)
		toml := fmt.tprintf("id = %q\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", id)
		testing.expect(t, run_command(Mod_Propose{id = id, manifest_toml = toml, init_lua = "return 1"}, {kind = .Control}).ok)
	}
	// Manually write a 21st approved mod on disk and add its approved_hash to mod-state.json.
	extra_id := "cap_m_20"
	extra_toml := "id = \"cap_m_20\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n"
	extra_lua := "return 1"
	extra_dir := fmt.tprintf("%s/mods/%s", dir2, extra_id)
	_ = os.make_directory_all(extra_dir, {.Read_User, .Write_User, .Execute_User})
	_ = os.write_entire_file(fmt.tprintf("%s/mod.toml", extra_dir), transmute([]u8)extra_toml)
	_ = os.write_entire_file(fmt.tprintf("%s/init.lua", extra_dir), transmute([]u8)extra_lua)
	extra_hash := mod_snapshot_hash(extra_toml, extra_lua, context.temp_allocator)

	sp := mod_state_path(context.temp_allocator)
	raw_st, rerr := os.read_entire_file(sp, context.temp_allocator)
	testing.expect(t, rerr == nil)
	st_str := string(raw_st)
	patched, replaced := strings.replace(st_str, "}}}\n", fmt.tprintf(`}},%q:{{"approved_hash":%q,"hold":"none","last_error":""}}}}}}`+"\n", extra_id, extra_hash), 1, context.temp_allocator)
	testing.expect(t, replaced, "failed to patch mod-state.json")
	_ = os.write_entire_file(sp, transmute([]u8)patched)

	// Fresh startup loads all 21: 20 active + 1 held disabled WITH has_approved preserved!
	mod_host_reset(dir2, no_spawn = true)
	mod_host_on_startup()
	testing.expect_value(t, mod_active_agent_count(), 20)
	held_count := 0
	for _, r in mod_host.mods {
		testing.expect(t, r.has_approved, "every persisted approved mod must keep has_approved on startup over-cap")
		if r.hold == .Disabled do held_count += 1
	}
	testing.expect_value(t, held_count, 1)
}
