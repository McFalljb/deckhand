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

// A 21st approved agent mod found at startup (written by hand into mod-state.json, which no
// command can do) is held disabled with its approval kept, not wiped. The rest of the mods'
// metrics are tests/cmd/mod_metrics.cmd, mod_limits.cmd and mod_undo_rate.cmd.
@(test)
mod_metrics_startup_over_cap_preserves_approval :: proc(t: ^testing.T) {
	dir2 := mm_setup(t, "overcap_startup")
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
