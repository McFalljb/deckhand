package core

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"

@(private = "file")
// mm_teardown when t ends.
mm_setup :: proc(t: ^testing.T, tag: string) -> string {
	dir := tk_dir(t, tag)
	testing.cleanup(t, proc(_: rawptr) {mm_teardown()}, nil)
	ledger_reset(dir)
	mod_host_reset(dir, no_spawn = true)
	harness_overlays_reset(dir)
	state.settings.mods_enabled = true
	state.settings.mods_paused = false
	state.settings.mods_resumed_ts = 0
	state.settings.permission_level = .Balanced
	state.settings.dial_mods = .Balanced
	mod_active_agent_cap_override = -1
	return dir
}

@(private = "file")
mm_teardown :: proc() {
	mod_host_reset()
	harness_overlays_reset()
	mod_active_agent_cap_override = -1
	state.settings.permission_level = .Balanced
	state.settings.dial_mods = .Balanced
	state.settings.mods_paused = false
	state.settings.mods_resumed_ts = 0
	for &n in state.notices.items do notice_free(&n)
	delete(state.notices.items)
	state.notices = {}
}

// A 129th approved agent mod found at startup (written by hand into mod-state.json, which no
// command can do under Balanced/Strict) is held disabled with its approval kept, not wiped;
// under Free, the active agent mod cap is lifted. The rest of the mods'
// metrics are tests/cmd/mod_metrics.cmd, mod_limits.cmd and mod_curator.cmd.
@(test)
mod_metrics_startup_over_cap_preserves_approval :: proc(t: ^testing.T) {
	dir2 := mm_setup(t, "overcap_startup")
	for i in 0 ..< MOD_MAX_ACTIVE_AGENT_MODS {
		id := fmt.tprintf("cap_m_%03d", i)
		toml := fmt.tprintf("id = %q\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", id)
		testing.expect(t, run_command(Mod_Propose{id = id, manifest_toml = toml, init_lua = "return 1"}, {kind = .Control}).ok)
	}
	// Under Balanced, a 129th active agent mod is refused by the cap.
	extra_id := fmt.tprintf("cap_m_%03d", MOD_MAX_ACTIVE_AGENT_MODS)
	extra_toml := fmt.tprintf("id = %q\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", extra_id)
	r_over := run_command(Mod_Propose{id = extra_id, manifest_toml = extra_toml, init_lua = "return 1"}, {kind = .Control})
	testing.expect(t, !r_over.ok && strings.contains(r_over.error, "128"), r_over.error)

	// Manually write a 129th approved mod on disk and add its approved_hash to mod-state.json.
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

	// Fresh startup loads all 129: 128 active + 1 held disabled WITH has_approved preserved!
	mod_host_reset(dir2, no_spawn = true)
	mod_host_on_startup()
	testing.expect_value(t, mod_active_agent_count(), MOD_MAX_ACTIVE_AGENT_MODS)
	held_count := 0
	for _, r in mod_host.mods {
		testing.expect(t, r.has_approved, "every persisted approved mod must keep has_approved on startup over-cap")
		if r.hold == .Disabled do held_count += 1
	}
	testing.expect_value(t, held_count, 1)

	// Under Free, the active agent mod cap is lifted: proposing/approving past 128 succeeds.
	testing.expect(t, run_command(Set_Permission_Level{level = .Free}, {kind = .UI}).ok)
	free_id := fmt.tprintf("cap_m_%03d", MOD_MAX_ACTIVE_AGENT_MODS + 1)
	free_toml := fmt.tprintf("id = %q\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", free_id)
	r_free := run_command(Mod_Propose{id = free_id, manifest_toml = free_toml, init_lua = "return 1"}, {kind = .Control})
	testing.expectf(t, r_free.ok, "Free lifts active agent mod cap: %s", r_free.error)
	testing.expect_value(t, mod_active_agent_count(), MOD_MAX_ACTIVE_AGENT_MODS + 1)
	testing.expect_value(t, mod_host_state_check(), "")

	// Leaving Free reconciles over-cap active agent mods immediately (preserving approvals).
	testing.expect(t, run_command(Set_Permission_Level{level = .Balanced}, {kind = .UI}).ok)
	testing.expect_value(t, mod_host_state_check(), "")
	testing.expect_value(t, mod_active_agent_count(), MOD_MAX_ACTIVE_AGENT_MODS)
	held_after := 0
	for _, r in mod_host.mods {
		testing.expect(t, r.has_approved, "downgrade over-cap must keep has_approved")
		if r.hold == .Disabled do held_after += 1
	}
	testing.expect_value(t, held_after, 2)
}

// Leaving .Free via either set_permission_level or set_safety_dial (to .Balanced or .Strict)
// must reconcile over-cap active agent-made mods immediately so mod_host_state_check() stays
// valid and approvals are preserved on disk.
@(test)
mod_metrics_leave_free_reconciles_over_cap :: proc(t: ^testing.T) {
	Case :: struct {
		name:     string,
		downgrade: Command,
		want_lvl: Permission_Level,
	}
	cases := []Case{
		{"set_permission_level -> balanced", Set_Permission_Level{level = .Balanced}, .Balanced},
		{"set_permission_level -> strict", Set_Permission_Level{level = .Strict}, .Strict},
		{"set_safety_dial(mods) -> balanced", Set_Safety_Dial{area = .Mods, level = .Balanced}, .Balanced},
		{"set_safety_dial(atlas_skills) -> strict", Set_Safety_Dial{area = .Atlas_Skills, level = .Strict}, .Strict},
	}

	for tc, idx in cases {
		dir := mm_setup(t, fmt.tprintf("leave_free_%d", idx))
		mod_active_agent_cap_override = 2

		testing.expect(t, run_command(Set_Permission_Level{level = .Free}, {kind = .UI}).ok)
		for i in 0 ..< 4 {
			id := fmt.tprintf("lf_%d_%02d", idx, i)
			toml := fmt.tprintf("id = %q\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", id)
			r := run_command(Mod_Propose{id = id, manifest_toml = toml, init_lua = "return 1"}, {kind = .Control})
			testing.expectf(t, r.ok, "%s propose %s: %s", tc.name, id, r.error)
		}
		testing.expect_value(t, mod_active_agent_count(), 4)
		testing.expect_value(t, mod_host_state_check(), "")

		r_down := run_command(tc.downgrade, {kind = .UI})
		testing.expectf(t, r_down.ok, "%s downgrade: %s", tc.name, r_down.error)
		testing.expect_value(t, permission_level(), tc.want_lvl)
		testing.expect_value(t, mod_host_state_check(), "")
		testing.expect_value(t, mod_active_agent_count(), 2)

		held := 0
		for _, r in mod_host.mods {
			testing.expectf(t, r.has_approved, "%s: %s must preserve approval", tc.name, r.id)
			if r.hold == .Disabled {
				testing.expect_value(t, r.host_mode, Mod_Host_Mode.None)
				held += 1
			}
		}
		testing.expect_value(t, held, 2)

		// Persisted holds survive a fresh startup reload with approvals intact.
		mod_host_reset(dir, no_spawn = true)
		mod_host_on_startup()
		testing.expect_value(t, mod_host_state_check(), "")
		testing.expect_value(t, mod_active_agent_count(), 2)
		held_reloaded := 0
		for _, r in mod_host.mods {
			testing.expectf(t, r.has_approved, "%s reload: %s must preserve approval", tc.name, r.id)
			if r.hold == .Disabled do held_reloaded += 1
		}
		testing.expect_value(t, held_reloaded, 2)
	}
}
