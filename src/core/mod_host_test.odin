package core

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

@(private = "file")
// A mods folder for t, mods on; mod_test_teardown when t ends (own_teardown: the test calls it).
mod_test_setup :: proc(t: ^testing.T, tag: string, no_spawn := true, own_teardown := false) -> string {
	dir := tk_dir(t, tag)
	if !own_teardown do testing.cleanup(t, proc(_: rawptr) {mod_test_teardown()}, nil)
	ledger_reset(dir)
	mod_host_reset(dir, no_spawn = no_spawn)
	state.settings.mods_enabled = true
	state.settings.mods_paused = false
	state.settings.dial_mods = .Balanced
	return dir
}

@(private = "file")
mod_test_teardown :: proc() {
	mod_host_reset()
	for &n in state.notices.items do notice_free(&n)
	delete(state.notices.items)
	state.notices = {}
}

@(test)
mod_disable_audit_failure_and_partial_all :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	dir := mod_test_setup(t, "disable")
	tk_home(t, dir)
	defer ledger_reset()
	harness_overlays_reset(dir)
	defer harness_overlays_reset()
	ui := Caller{kind = .UI}
	for id in ([]string{"first", "second"}) {
		toml := fmt.tprintf("id = \"%s\"\nversion = \"1\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\", \"harness_overlay\"]\n", id)
		testing.expect(t, run_command(Mod_Propose{id = id, manifest_toml = toml, init_lua = "return 1"}, ui).ok)
		testing.expect(t, run_command(Mod_Approve{id = id}, ui).ok)
	}
	// Track inert hosts (no processes or descriptors) alongside the test kit's real revocable tokens.
	for id in mod_host.mods {
		ids := make([dynamic]string)
		append(&ids, strings.clone(id))
		append(&mod_host.hosts, Mod_Host_Proc{keepalive_fd = -1, mod_ids = ids})
	}
	tid, live := socket_mod_token_id_for_test("first")
	testing.expect(t, live)
	mc := Caller{kind = .Mod, mod_id = "first", mod_caps = {.Display, .Harness_Overlay}, mod_token_id = tid}
	action := Mod_Register_Action{action_id = "ping", title = "Ping"}
	overlay := Harness_Overlay_Set{harness = .Pi, row_id = "pi-subagents", min_version = "0.92.0"}
	testing.expect(t, run_command(action, mc).ok && run_command(overlay, mc).ok)
	one := Mod_Disable{id = "first"}
	all := Mod_Disable{all = true}
	testing.expect(t, !run_command(one, mc).ok && !run_command(all, {kind = .Control}).ok)
	testing.expect(t, !run_command(Mod_Disable{id = "missing"}, ui).ok && !run_command(Mod_Disable{id = "../bad"}, ui).ok)
	testing.expect(t, mod_should_run(mod_host.mods["first"]))

	before := run_command(Ledger_List{}, ui).data
	ledger_write_fail_hook = proc() -> bool {return true}
	r := run_command(one, {kind = .UI, web = true})
	ledger_write_fail_hook = nil
	testing.expect(t, r.ok && r.error == "")
	testing.expect_value(t, r.data, `{"id":"first","status":"disabled","warning":"Disabled. Not recorded in Undo history."}`)
	testing.expect(t, !run_command(action, mc).ok, "a queued action cannot reuse the revoked token")
	testing.expect(t, !mod_should_run(mod_host.mods["first"]) && mod_should_run(mod_host.mods["second"]))
	testing.expect_value(t, len(mod_host.hosts), 1)
	testing.expect_value(t, len(state.mod_actions), 0)
	testing.expect_value(t, json_path(run_command(Harness_Overlay_List{}, ui).data, "total"), "0")
	testing.expect(t, run_command(Ledger_List{}, ui).data == before)
	ledger_reset(dir)
	mod_host_reset(dir, no_spawn = true)
	mod_host_on_startup()
	testing.expect(t, run_command(Ledger_List{}, ui).data == before)
	testing.expect_value(t, mod_host.mods["first"].hold, Mod_Hold.Disabled)
	testing.expect(t, mod_should_run(mod_host.mods["second"]))

	// Fail only the first audit, and only if both mods have already lost access.
	testing.expect(t, run_command(Mod_Approve{id = "first"}, ui).ok)
	mc.mod_token_id, live = socket_mod_token_id_for_test("first")
	testing.expect(t, live && run_command(action, mc).ok && run_command(overlay, mc).ok)
	append(&mod_host.hosts, Mod_Host_Proc{keepalive_fd = -1})
	ledger_write_fail_hook = proc() -> bool {
		ledger_write_fail_hook = nil
		for id in mod_host.mods {
			if _, live := socket_mod_token_id_for_test(id); live do return false
		}
		overlays, _ := apply_harness_overlay_list({})
		return len(state.mod_actions) == 0 && len(mod_host.hosts) == 0 && json_path(overlays.data, "total") == "0"
	}
	ra := run_command(all, ui)
	testing.expect(t, ra.ok && ra.error == "")
	testing.expect_value(t, ra.data, `{"disabled":"all","warning":"All mods disabled. Undo history incomplete."}`)
	ledger_reset(dir)
	mod_host_reset(dir, no_spawn = true)
	mod_host_on_startup()
	testing.expect_value(t, len(mod_host.mods), 2)
	for _, m in mod_host.mods do testing.expect(t, m.hold == .Disabled && !mod_should_run(m))
	testing.expect_value(t, strings.count(run_command(Ledger_List{}, ui).data, `"action":"paused"`), 1)
	testing.expect_value(t, run_command(all, ui).data, `{"disabled":"all"}`)
	testing.expect_value(t, run_command(one, ui).data, `{"id":"first","status":"disabled"}`)
	ledger_reset(dir)
	testing.expect_value(t, strings.count(run_command(Ledger_List{}, ui).data, `"action":"paused"`), 4)

	// A failed hold save is distinct from a failed history write.
	state_path := fmt.tprintf("%s/%s", dir, MOD_STATE_FILE)
	_ = os.remove(state_path)
	testing.expect(t, os.make_directory_all(state_path) == nil)
	testing.expect_value(t, json_path(run_command(one, ui).data, "warning"), "Disabled. May not stay disabled after restart.")
	ledger_write_fail_hook = proc() -> bool {return true}
	testing.expect_value(t, json_path(run_command(all, ui).data, "warning"), "All mods disabled. Undo history incomplete. May not stay disabled after restart.")
}

@(test)
mod_disable_preserves_full_history_and_backup :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	dir := mod_test_setup(t, "full")
	tk_home(t, dir)
	defer ledger_reset()
	harness_overlays_reset(dir)
	defer harness_overlays_reset()
	ui := Caller{kind = .UI}
	for id in ([]string{"existing", "new"}) {
		toml := fmt.tprintf("id = \"%s\"\nversion = \"1\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n", id)
		testing.expect(t, run_command(Mod_Propose{id = id, manifest_toml = toml, init_lua = "return 1"}, ui).ok)
	}

	// 512 entries with internal fields, 499 changes (41 grouped): 24,511 structural
	// separators. Even replacing an existing entry now overflows the reader's 24,512.
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"v":1,"next_change_id":512,"entries":[`)
	for i in 0 ..< LEDGER_MAX_ENTRIES {
		if i > 0 do strings.write_byte(&b, ',')
		id := i == 0 ? "mod:existing" : fmt.tprintf("memory:%d", i)
		fmt.sbprintf(&b, `{{"id":"%s","kind":"mod","path":"/test","hash":"%s","status":"out_of_band","who":"user","why":"","diff_summary":"","prev_hash":"","prev_snapshot_path":"","snapshot_path":"%d.bak","last_oob":"missing","pre_oob_status":"pending","ts":1,"change_id":%d}}`, id, LEDGER_REMOVED_HASH, i, i+1)
	}
	strings.write_string(&b, `],"changes":[`)
	for i in 1 ..< LEDGER_MAX_CHANGES {
		if i > 1 do strings.write_byte(&b, ',')
		group := i <= 41 ? fmt.tprintf(`,"linked_change_id":%d,"group_id":2`, LEDGER_LINK_POISON) : ""
		fmt.sbprintf(&b, `{{"change_id":%d,"entry_id":"memory:%d","kind":"mod","action":"recorded","who":"user","why":"","diff_summary":"","ts":1,"undoable":false%s}}`, i+1, i, group)
	}
	strings.write_string(&b, `]}`)
	body := strings.to_string(b)
	if _, ok, why := ledger_parse(body, context.temp_allocator); !testing.expect(t, ok, why) do return
	path := ledger_file_path()
	backup := fmt.tprintf("%s/%s/0.bak", dir, LEDGER_BACKUPS_DIR)
	testing.expect(t, tk_write(path, body) && tk_write(backup, "original"))
	ledger_reset(dir)
	before := run_command(Ledger_List{}, ui).data
	for id in ([]string{"new", "existing"}) {
		r := run_command(Mod_Disable{id = id}, ui)
		testing.expect(t, r.ok && json_path(r.data, "warning") == "Disabled. Not recorded in Undo history.")
		testing.expect_value(t, mod_host.mods[id].hold, Mod_Hold.Disabled)
		testing.expect(t, run_command(Ledger_List{}, ui).data == before)
		bytes, err := os.read_entire_file(path, context.temp_allocator)
		testing.expect(t, err == nil && string(bytes) == body)
		ledger_reset(dir)
		testing.expect(t, run_command(Ledger_List{}, ui).data == before)
	}
	bak, err := os.read_entire_file(backup, context.temp_allocator)
	testing.expect(t, err == nil && string(bak) == "original")

	// Same entry count with room in the shape budget: update the existing entry,
	// refuse the new one and report the partial result, regardless of map order.
	room, _ := strings.replace_all(body, `,"group_id":2`, "", context.temp_allocator)
	testing.expect(t, tk_write(path, room))
	ledger_reset(dir)
	all := run_command(Mod_Disable{all = true}, ui)
	testing.expect(t, all.ok && json_path(all.data, "warning") == "All mods disabled. Undo history incomplete.")
	ledger_reset(dir)
	list := run_command(Ledger_List{}, ui)
	testing.expect(t, strings.contains(list.data, `"entry_id":"mod:existing"`) && !strings.contains(list.data, "mod:new"))
	testing.expect_value(t, run_command(Mod_Disable{id = "existing"}, ui).data, `{"id":"existing","status":"disabled"}`)
}

@(test)
mod_disable_overlay_write_failure_and_dirty_metrics :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	dir := mod_test_setup(t, "disable-overlay")
	tk_home(t, dir)
	defer ledger_reset()
	harness_overlays_reset(dir)
	defer harness_overlays_reset()
	defer memory_write_set_fail_hook(nil)
	state.settings.dial_mods = .Free
	ui := Caller{kind = .UI}
	toml := "id = \"pins\"\nversion = \"1\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"harness_overlay\"]\n"
	testing.expect(t, run_command(Mod_Propose{id = "pins", manifest_toml = toml, init_lua = "return 1"}, ui).ok)
	row, _ := harness_row("pi-subagents")
	testing.expect(t, run_command(Harness_Overlay_Set{harness = .Pi, row_id = row.id, min_version = "0.90.0"}, ui).ok)
	for all in ([]bool{false, true}) {
		testing.expect(t, run_command(Mod_Approve{id = "pins"}, ui).ok)
		mc := Caller{kind = .Mod, mod_id = "pins", mod_caps = {.Harness_Overlay}}
		testing.expect(t, run_command(Harness_Overlay_Set{
			harness = .Pi, row_id = row.id, min_version = "0.95.0",
			status_rules = {{match_text = "CHECK", target_status = .Permission}},
		}, mc).ok)
		testing.expect_value(t, harness_effective_row(row).min_version, "0.95.0")
		_, active := harness_overlay_eval_status(.Pi, .Idle, "CHECK")
		testing.expect(t, active && mod_host.metrics_dirty)
		block :: proc(path: string) -> bool {return strings.has_suffix(path, HARNESS_OVERLAYS_FILE)}
		memory_write_set_fail_hook(block)
		seq := mod_host.tmp_seq
		uses := mod_host.mods["pins"].use_count
		disable := Mod_Disable{id = "pins", all = all}
		r := run_command(disable, ui)
		testing.expect(t, r.ok && r.error == "")
		testing.expect_value(t, json_path(r.data, "warning"), all ? "All mods disabled. Overlay removal not saved." : "Disabled. Overlay removal not saved.")
		testing.expect(t, mod_host.tmp_seq - seq == 1, "one mod-state write includes the dirty metrics")
		testing.expect_value(t, run_command(disable, ui).data, r.data)
		for cold in ([]bool{false, true}) {
			if cold {
				harness_overlays_reset(dir)
				mod_host_reset(dir, no_spawn = true)
				mod_host_on_startup()
			}
			testing.expect(t, !mod_should_run(mod_host.mods["pins"]))
			testing.expect_value(t, mod_host.mods["pins"].use_count, uses)
			testing.expect(t, harness_effective_row(row).min_version == "0.90.0", "user overlay survives, mod overlay stays off")
			_, matched := harness_overlay_eval_status(.Pi, .Idle, "CHECK")
			testing.expect(t, !matched)
		}
		memory_write_set_fail_hook(nil)
		retried := run_command(disable, ui)
		testing.expect(t, retried.ok && !strings.contains(retried.data, "warning"))
		// Enable cannot mask a missed retry: block writes again, then start cold while enabled.
		memory_write_set_fail_hook(block)
		testing.expect(t, run_command(Mod_Approve{id = "pins"}, ui).ok)
		harness_overlays_reset(dir)
		mod_host_reset(dir, no_spawn = true)
		mod_host_on_startup()
		testing.expect(t, mod_should_run(mod_host.mods["pins"]))
		testing.expect_value(t, harness_effective_row(row).min_version, "0.90.0")
		memory_write_set_fail_hook(nil)
	}
}

@(test)
mod_enable_retries_only_own_pending_overlay_removal :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	dir := mod_test_setup(t, "enable-overlay")
	tk_home(t, dir)
	defer ledger_reset()
	harness_overlays_reset(dir)
	defer harness_overlays_reset()
	defer memory_write_set_fail_hook(nil)
	state.settings.dial_mods = .Free
	ui := Caller{kind = .UI}
	for id in ([]string{"pins", "other"}) {
		toml := fmt.tprintf("id = \"%s\"\nversion = \"1\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"harness_overlay\"]\n", id)
		testing.expect(t, run_command(Mod_Propose{id = id, manifest_toml = toml, init_lua = "return 1"}, {kind = .Control}).ok)
	}
	mc := Caller{kind = .Mod, mod_id = "pins", mod_caps = {.Harness_Overlay}}
	row, _ := harness_row("pi-subagents")
	testing.expect(t, run_command(Harness_Overlay_Set{harness = .Pi, row_id = row.id, min_version = "0.95.0"}, mc).ok)
	block :: proc(path: string) -> bool {return strings.has_suffix(path, HARNESS_OVERLAYS_FILE)}
	memory_write_set_fail_hook(block)
	testing.expect(t, run_command(Mod_Disable{id = "pins"}, ui).ok)
	state.settings.dial_mods = .Strict
	r := mod_host.mods["pins"]
	testing.expect(t, run_command(Mod_Propose{id = "pins", manifest_toml = r.approved.toml_src, init_lua = "return 2"}, {kind = .Control}).ok)
	old := strings.clone(r.approved.hash, context.temp_allocator)
	candidate := strings.clone(r.candidate.hash, context.temp_allocator)
	testing.expect(t, old != "" && candidate != "" && candidate != old)
	// With storage recovered, a no-match Disable must not publish another owner's removal.
	memory_write_set_fail_hook(nil)
	testing.expect_value(t, run_command(Mod_Disable{id = "other"}, ui).data, `{"id":"other","status":"disabled"}`)
	memory_write_set_fail_hook(block)
	testing.expect(t, run_command(Mod_Approve{id = "other"}, ui).ok)
	for hash in ([]string{old, candidate}) {
		refused := run_command(Mod_Approve{id = "pins", hash = hash}, ui)
		testing.expect(t, !refused.ok && strings.contains(refused.error, "overlay removal") && strings.contains(refused.error, "retry Enable"))
		testing.expect(t, r.hold == .Disabled && r.approved.hash == old && r.has_candidate && r.candidate.hash == candidate)
	}
	memory_write_set_fail_hook(nil)
	testing.expect(t, run_command(Mod_Approve{id = "pins", hash = old}, ui).ok)
	testing.expect(t, mod_should_run(r) && r.approved.hash == old && r.candidate.hash == candidate)
	harness_overlays_reset(dir)
	testing.expect_value(t, harness_effective_row(row).min_version, row.min_version)

	// An unreadable store with no known removals must not be replaced by an empty store.
	path := fmt.tprintf("%s/%s", dir, HARNESS_OVERLAYS_FILE)
	testing.expect(t, tk_write(path, "not JSON"))
	harness_overlays_reset(dir)
	testing.expect(t, run_command(Mod_Disable{all = true}, ui).ok)
	bytes, err := os.read_entire_file(path, context.temp_allocator)
	testing.expect(t, err == nil && string(bytes) == "not JSON")
}

@(test)
mod_disable_preserves_unrelated_dirty_metrics_on_save_failure :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	dir := mod_test_setup(t, "disable-metrics")
	tk_home(t, dir)
	defer ledger_reset()
	harness_overlays_reset(dir)
	defer harness_overlays_reset()
	ui := Caller{kind = .UI}
	for id in ([]string{"target", "other"}) {
		toml := fmt.tprintf("id = \"%s\"\nversion = \"1\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n", id)
		testing.expect(t, run_command(Mod_Propose{id = id, manifest_toml = toml, init_lua = "return 1"}, ui).ok)
	}
	// Fail first at private_dir (a regular file), then at the atomic write (a directory).
	blocked := fmt.tprintf("%s/blocked", dir)
	testing.expect(t, os.make_directory_all(fmt.tprintf("%s/%s", blocked, MOD_STATE_FILE)) == nil)
	for bad in ([]string{mod_state_path(), blocked}) {
		mod_host_record_use("other", 17)
		uses := mod_host.mods["other"].use_count
		base := mod_host.dir_override
		mod_host.dir_override = bad
		mod_host.last_metrics_save = {}
		r := run_command(Mod_Disable{id = "target"}, ui)
		mod_host.dir_override = base
		testing.expect(t, r.ok && strings.contains(r.data, "restart"))
		testing.expect(t, mod_host.metrics_dirty && mod_host.last_metrics_save != {})
		mod_host_tick()
		testing.expect(t, mod_host.metrics_dirty, "failed writes are debounced")
		mod_host_flush_metrics()
		testing.expect(t, !mod_host.metrics_dirty)
		mod_host_reset(dir, no_spawn = true)
		mod_host_on_startup()
		testing.expect_value(t, mod_host.mods["other"].use_count, uses)
		testing.expect(t, mod_should_run(mod_host.mods["other"]) && !mod_should_run(mod_host.mods["target"]))
	}
}

@(test)
mod_oversized_state_does_not_revive_blamed_mod :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	dir := mod_test_setup(t, "oversize-state")
	tk_home(t, dir)
	defer ledger_reset()
	harness_overlays_reset(dir)
	defer harness_overlays_reset()
	toml := "id = \"faulty\"\nversion = \"1\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n"
	testing.expect(t, run_command(Mod_Propose{id = "faulty", manifest_toml = toml, init_lua = "return 1"}, {kind = .UI}).ok)
	// Compact, readable old state expands past MOD_STATE_MAX when metrics are serialized.
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"v":1,"mods":{{"faulty":{{"hold":"none","approved_hash":"%s"}}`, mod_host.mods["faulty"].approved.hash)
	for i in 0 ..< 5000 do fmt.sbprintf(&b, `,"held%d":{{"hold":"disabled"}}`, i)
	strings.write_string(&b, "}}")
	testing.expect(t, tk_write(mod_state_path(), strings.to_string(b)))
	mod_host_reset(dir, no_spawn = true)
	mod_host_on_startup()
	testing.expect(t, mod_should_run(mod_host.mods["faulty"]))
	mod_host.mods["faulty"].error_count = MOD_BLAME_LIMIT - 1
	mod_host_record_use("faulty")
	testing.expect(t, mod_record_error("faulty", "third error"))
	testing.expect(t, !mod_host.metrics_dirty && mod_host.last_metrics_save != {})
	mod_host_reset(dir, no_spawn = true)
	mod_host_on_startup()
	testing.expect(t, !mod_should_run(mod_host.mods["faulty"]), "the stale approval must not revive a blamed mod")
}

@(test)
mod_manifest_parse_and_symlink_escape :: proc(t: ^testing.T) {
	good := `
id = "hello_mod"
version = "1.0.0"
api = 1
name = "Hello Mod"
description = "A test mod"
created_by = "agent"
claim = "shows greeting"
metric = "clicks"
enabled = true
capabilities = ["display", "read_state"]
`
	m, ok, err := mod_manifest_parse(good, expected_id = "hello_mod", allocator = context.temp_allocator)
	testing.expectf(t, ok, "valid mod.toml should parse: %s", err)
	testing.expect_value(t, m.id, "hello_mod")
	testing.expect_value(t, m.version, "1.0.0")
	testing.expect_value(t, m.api, 1)
	testing.expect_value(t, m.created_by, "agent")
	testing.expect_value(t, m.capabilities, Mod_Caps{.Display, .Read_State})

	// Reject unknown capability
	bad_cap := "id = \"x\"\nversion = \"1\"\napi = 1\ncapabilities = [\"root_shell\"]\n"
	_, ok2, _ := mod_manifest_parse(bad_cap, allocator = context.temp_allocator)
	testing.expect(t, !ok2, "unknown capability must be rejected")

	// Reject mismatched directory id
	_, ok3, _ := mod_manifest_parse(good, expected_id = "other_id", allocator = context.temp_allocator)
	testing.expect(t, !ok3, "mismatched directory id must be rejected")

	// Reject invalid mod_id
	bad_id := "id = \"../escape\"\nversion = \"1\"\napi = 1\n"
	_, ok4, _ := mod_manifest_parse(bad_id, allocator = context.temp_allocator)
	testing.expect(t, !ok4, "invalid mod_id must be rejected")

	// Reject symlink escaping mods/<mod_id>
	root := tk_dir(t, "symlink")
	mods_root := fmt.tprintf("%s/mods", root)
	mod_dir := fmt.tprintf("%s/sym_mod", mods_root)
	outside := fmt.tprintf("%s/outside.lua", root)
	_ = os.make_directory_all(mod_dir, {.Read_User, .Write_User, .Execute_User})
	_ = os.write_entire_file(outside, transmute([]u8)string("return 1"))
	_ = os.write_entire_file(fmt.tprintf("%s/mod.toml", mod_dir), transmute([]u8)string("id = \"sym_mod\"\nversion = \"1\"\napi = 1\n"))
	_ = posix.symlink(strings.clone_to_cstring(outside, context.temp_allocator), strings.clone_to_cstring(fmt.tprintf("%s/init.lua", mod_dir), context.temp_allocator))
	_, _, lok, lerr := mod_snapshot_read(mods_root, "sym_mod", false, context.temp_allocator)
	testing.expectf(t, !lok, "symlink init.lua must be refused (err=%s)", lerr)
}

@(test)
mod_isolation_policy_and_host_binary_location :: proc(t: ^testing.T) {
	// Display-only caps share one host
	testing.expect(t, mod_is_display_only({.Display}))
	testing.expect(t, mod_is_display_only({.Display, .Read_State, .Focus}))
	testing.expect_value(t, mod_host_mode_for_caps({.Display, .Read_State, .Focus}), Mod_Host_Mode.Shared_Display)

	// Any elevated capability requires an isolated host
	for cap in ([]Mod_Cap{.Send_Text, .Run_Process, .File_Write, .Network, .Harness_Overlay}) {
		testing.expectf(t, !mod_is_display_only({.Display, cap}), "cap %v must not be display-only", cap)
		testing.expect_value(t, mod_host_mode_for_caps({.Display, cap}), Mod_Host_Mode.Isolated)
	}

	// Host binary resolution NEVER loads from <data_dir>
	dir := mod_test_setup(t, "binloc")
	fake_in_data := fmt.tprintf("%s/deckhand-mod-host", dir)
	_ = os.write_entire_file(fake_in_data, transmute([]u8)string("#!/bin/sh\n"))
	found := mod_host_bin_find(context.temp_allocator)
	testing.expect(t, found != fake_in_data, "mod_host_bin_find must NEVER resolve a binary from <data_dir>")
}

@(test)
mod_propose_safety_dial_and_user_protection :: proc(t: ^testing.T) {
	_ = mod_test_setup(t, "dial")

	disp_toml := "id = \"disp_mod\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n"
	elev_toml := "id = \"elev_mod\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\", \"run_process\"]\n"
	user_toml := "id = \"user_mod\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n"
	lua_src := "deck.log('hi')\n"

	// 1. Strict dial: even display-only agent mod goes to Pending_Approval
	state.settings.dial_mods = .Strict
	r1 := run_command(Mod_Propose{id = "disp_mod", manifest_toml = disp_toml, init_lua = lua_src, why = "test"}, {kind = .Control})
	testing.expectf(t, r1.ok, "propose under Strict failed: %s", r1.error)
	testing.expect(t, strings.contains(r1.data, `"status":"pending_approval"`), "Strict must park mod in pending_approval")

	// 2. Balanced dial: display-only auto-loads, elevated goes to Pending_Approval
	state.settings.dial_mods = .Balanced
	r2 := run_command(Mod_Propose{id = "disp_mod", manifest_toml = disp_toml, init_lua = lua_src, why = "update"}, {kind = .Control})
	testing.expectf(t, r2.ok, "propose display-only under Balanced failed: %s", r2.error)
	testing.expect(t, strings.contains(r2.data, `"status":"loaded"`), "Balanced must auto-load display-only mod")
	testing.expect(t, strings.contains(r2.data, `"host_mode":"shared_display"`), "display-only mod must use shared_display")

	r3 := run_command(Mod_Propose{id = "elev_mod", manifest_toml = elev_toml, init_lua = lua_src, why = "needs proc"}, {kind = .Control})
	testing.expectf(t, r3.ok, "propose elevated under Balanced failed: %s", r3.error)
	testing.expect(t, strings.contains(r3.data, `"status":"pending_approval"`), "Balanced must park elevated mod in pending_approval")

	// 3. mod_approve is strictly .User_Here (web/control refused, local .UI succeeds)
	r_web := run_command(Mod_Approve{id = "elev_mod"}, {kind = .UI, web = true})
	testing.expect(t, !r_web.ok, "paired web browser must NOT be allowed to run mod_approve")
	r_ctl := run_command(Mod_Approve{id = "elev_mod"}, {kind = .Control})
	testing.expect(t, !r_ctl.ok, "control caller must NOT be allowed to run mod_approve")
	r_ok := run_command(Mod_Approve{id = "elev_mod"}, {kind = .UI})
	testing.expectf(t, r_ok.ok, "local UI mod_approve should succeed: %s", r_ok.error)
	testing.expect(t, strings.contains(r_ok.data, `"status":"loaded"`) && strings.contains(r_ok.data, `"host_mode":"isolated"`), "approved elevated mod must load in isolated mode")

	// 4. mod_disable revokes .Mod token immediately
	tid, has_tid := socket_mod_token_id_for_test("elev_mod")
	testing.expect(t, has_tid && tid != 0, "approved mod should have a live .Mod token")
	_, alive_before := socket_mod_token_live(tid)
	testing.expect(t, alive_before, "token should be live before disable")
	r_dis := run_command(Mod_Disable{id = "elev_mod"}, {kind = .UI, web = true})
	testing.expectf(t, r_dis.ok, "web emergency mod_disable should succeed: %s", r_dis.error)
	_, alive_after := socket_mod_token_live(tid)
	testing.expect(t, !alive_after, "mod_disable must revoke .Mod token immediately")

	// 5. Free dial: elevated agent mod auto-loads and announces
	state.settings.dial_mods = .Free
	free_toml := "id = \"free_mod\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\", \"run_process\"]\n"
	r_free := run_command(Mod_Propose{id = "free_mod", manifest_toml = free_toml, init_lua = lua_src}, {kind = .Control})
	testing.expectf(t, r_free.ok, "Free dial propose failed: %s", r_free.error)
	testing.expect(t, strings.contains(r_free.data, `"status":"loaded"`), "Free dial must auto-load")

	// 6. User-owned mod cannot be overwritten by an agent
	r_u := run_command(Mod_Propose{id = "user_mod", manifest_toml = user_toml, init_lua = lua_src}, {kind = .UI})
	testing.expectf(t, r_u.ok, "local user creating user_mod failed: %s", r_u.error)
	agent_overwrite := "id = \"user_mod\"\nversion = \"2.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n"
	r_ow := run_command(Mod_Propose{id = "user_mod", manifest_toml = agent_overwrite, init_lua = lua_src}, {kind = .Control})
	testing.expect(t, !r_ow.ok, "agent MUST NOT overwrite user-owned mod")
}

@(test)
mod_crash_pause_and_core_idle_facts :: proc(t: ^testing.T) {
	dir := mod_test_setup(t, "crash")

	// Create a valid display-only mod on disk, then simulate startup after crash.
	toml := "id = \"resume_mod\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n"
	r_prop := run_command(Mod_Propose{id = "resume_mod", manifest_toml = toml, init_lua = "return 1\n"}, {kind = .UI})
	testing.expectf(t, r_prop.ok, "setup propose failed: %s", r_prop.error)

	// Reset in-memory state (simulating fresh core launch after crash) and run mod_host_on_startup(true).
	mod_host_reset(dir, no_spawn = true)
	state.settings.mods_enabled = true
	state.settings.mods_paused = false
	mod_host_on_startup(after_crash = true)
	testing.expect(t, state.settings.mods_paused, "mod_host_on_startup(true) must pause mods")
	testing.expect(t, len(state.notices.items) > 0, "crash recovery must emit a bell notification")

	// Unpausing via set_mods_paused(false) must scan/resume approved enabled mods!
	r_unpause := run_command(Set_Mods_Paused{paused = false}, {kind = .UI})
	testing.expectf(t, r_unpause.ok, "unpause failed: %s", r_unpause.error)
	r_list := run_command(Mod_List{}, {kind = .UI})
	testing.expect(t, strings.contains(r_list.data, `"id":"resume_mod"`) && strings.contains(r_list.data, `"status":"loaded"`), "unpausing after crash-pause must resume approved enabled mods")

	// Register a real active Mod_Host_Proc in mod_host.hosts and verify real core_idle_facts() stays idle
	// (without manually zeroing facts!).
	state.settings.web_access = false
	a := runtime.heap_allocator()
	ids := make([dynamic]string, 0, 1, a)
	append(&ids, strings.clone("resume_mod", a))
	append(&mod_host.hosts, Mod_Host_Proc{pid = 999999, keepalive_fd = -1, shared = true, mod_ids = ids})
	defer {
		for &h in mod_host.hosts {
			for id in h.mod_ids do delete(id, a)
			delete(h.mod_ids)
		}
		clear(&mod_host.hosts)
	}
	testing.expect(t, mod_host_running_count() == 1, "active mod host should be registered")
	f := core_idle_facts()
	since: time.Tick
	t0 := time.tick_now()
	testing.expect(t, !core_idle_due(&since, f, t0))
	t_after := time.tick_add(t0, CORE_IDLE_EXIT + time.Second)
	testing.expect(t, core_idle_due(&since, f, t_after), "core must still idle-exit after CORE_IDLE_EXIT even with live mod host")
}

@(test)
mod_crash_pause_resume_with_zero_mods_and_hc_previous_crash :: proc(t: ^testing.T) {
	dir := mod_test_setup(t, "crash-zero")

	// Simulate fresh core restart after a crash with ZERO Lua mods installed and hc.previous == "crash".
	saved_prev := hc.previous
	hc.previous = strings.clone("crash")
	defer {
		delete(hc.previous)
		hc.previous = saved_prev
	}

	mod_host_reset(dir, no_spawn = true)
	state.settings.mods_enabled = true
	state.settings.mods_paused = false
	mod_host_on_startup(after_crash = true)
	testing.expect(t, state.settings.mods_paused, "mod_host_on_startup(true) must pause mods")
	notices_after_crash := len(state.notices.items)

	// Clicking Resume with 0 mods installed must actually unpause mods and NOT re-trigger crash-pause.
	r_unpause := run_command(Set_Mods_Paused{paused = false}, {kind = .UI})
	testing.expectf(t, r_unpause.ok, "unpause failed: %s", r_unpause.error)
	testing.expect(t, !state.settings.mods_paused, "mods_paused must be false after user resume with 0 mods and hc.previous == crash")
	testing.expect_value(t, len(state.notices.items), notices_after_crash)
	r_list := run_command(Mod_List{}, {kind = .UI})
	testing.expect(t, strings.contains(r_list.data, `"paused":false`), r_list.data)
}

@(test)
mod_blame_auto_disable_and_failed_reload :: proc(t: ^testing.T) {
	dir := mod_test_setup(t, "blame")

	toml := "id = \"flaky\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n"
	r := run_command(Mod_Propose{id = "flaky", manifest_toml = toml, init_lua = "return 1\n"}, {kind = .UI})
	testing.expectf(t, r.ok, "setup propose failed: %s", r.error)

	// Failed reload (corrupt mod.toml) must keep last good load running
	_ = os.write_entire_file(fmt.tprintf("%s/mods/flaky/mod.toml", dir), transmute([]u8)string("not valid toml"))
	r_rel := run_command(Mod_Reload{id = "flaky"}, {kind = .UI})
	testing.expect(t, !r_rel.ok, "corrupt reload should return error")
	r_list := run_command(Mod_List{}, {kind = .UI})
	testing.expect(t, strings.contains(r_list.data, `"status":"loaded"`), "failed reload must keep last good load running")

	// 3 consecutive errors via mod_report_error must auto-disable (Disabled_Blame) and revoke token
	mod_caller := Caller{kind = .Mod, mod_id = "flaky", mod_caps = {.Display}}
	r_e1 := run_command(Mod_Report_Error{error = "boom 1", kind = "handler"}, mod_caller)
	testing.expect(t, r_e1.ok && strings.contains(r_e1.data, `"disabled":false`))
	r_e2 := run_command(Mod_Report_Error{error = "boom 2", kind = "handler"}, mod_caller)
	testing.expect(t, r_e2.ok && strings.contains(r_e2.data, `"disabled":false`))
	r_e3 := run_command(Mod_Report_Error{error = "boom 3", kind = "handler"}, mod_caller)
	testing.expect(t, r_e3.ok && strings.contains(r_e3.data, `"disabled":true`), "3rd error must auto-disable mod")

	r_list2 := run_command(Mod_List{}, {kind = .UI})
	testing.expect(t, strings.contains(r_list2.data, `"status":"disabled_blame"`), "mod status must become disabled_blame")
}

@(test)
mod_action_security_proof_ui_only_emits_event :: proc(t: ^testing.T) {
	_ = mod_test_setup(t, "secproof")

	// Non-mod caller cannot call mod_register_action
	r_bad := run_command(Mod_Register_Action{action_id = "run", title = "Run"}, {kind = .UI})
	testing.expect(t, !r_bad.ok, "non-mod caller must not call mod_register_action")

	// .Mod caller registers a data-only action (bidi/control chars stripped)
	mod_caller := Caller{kind = .Mod, mod_id = "helper", mod_caps = {.Display}}
	r_reg := run_command(Mod_Register_Action{action_id = "ping", title = "Ping\n\u202E", subtitle = "safe"}, mod_caller)
	testing.expectf(t, r_reg.ok, "mod_register_action failed: %s", r_reg.error)
	testing.expect_value(t, len(state.mod_actions), 1)
	testing.expect_value(t, state.mod_actions[0].title, "Ping")

	// Capture events emitted when .UI runs mod.action
	seen_action_event := false
	seen_other_cmd := false
	prev_sink := window.test_event
	defer window.test_event = prev_sink
	window.test_event = proc(ev: Event) {
		#partial switch e in ev {
		case Mod_Action_Event:
			if e.mod_id == "helper" && e.action_id == "ping" {
				// verified below via global flag
				mod_sec_test_seen = true
			}
		case Command_Event:
			if command_type(e.command) != "mod.action" {
				mod_sec_test_other = true
			}
		}
	}
	mod_sec_test_seen = false
	mod_sec_test_other = false
	r_act := run_command(Mod_Action{mod_id = "helper", action_id = "ping"}, {kind = .UI})
	seen_action_event = mod_sec_test_seen
	seen_other_cmd = mod_sec_test_other
	testing.expectf(t, r_act.ok, "UI mod.action failed: %s", r_act.error)
	testing.expect(t, seen_action_event, "UI clicking mod action MUST emit Mod_Action_Event")
	testing.expect(t, !seen_other_cmd, "UI clicking mod action MUST NEVER execute an arbitrary core command under .UI authority")
}

@(private = "file")
mod_sec_test_seen: bool
@(private = "file")
mod_sec_test_other: bool
@(private = "file")
mod_prompt_test_fin: string

@(test)
mod_ui_prompt_no_window_cancel_accept_timeout :: proc(t: ^testing.T) {
	_ = mod_test_setup(t, "prompt")

	mod_caller := Caller{kind = .Mod, mod_id = "prompter", mod_caps = {.Display}}

	// 0. Unprompted mod_ui_prompt without a recent user-triggered mod.action MUST be refused!
	mod_host_set_test_window(true)
	r_unprompted := run_command(Mod_UI_Prompt{kind = .Input, prompt = "Phishing?"}, mod_caller, request_id = 99)
	testing.expect(t, !r_unprompted.ok, "mod_ui_prompt without recent user mod.action must be refused")

	// Trigger a user mod.action for "prompter" so it is authorized to open a UI prompt.
	r_act := run_command(Mod_Action{mod_id = "prompter", action_id = "ask"}, {kind = .UI})
	testing.expectf(t, r_act.ok, "mod.action failed: %s", r_act.error)

	// 1. No window -> immediate {ok: false, reason: "no_window"}
	mod_host_set_test_window(false)
	r_nw := run_command(Mod_UI_Prompt{kind = .Input, prompt = "Name?"}, mod_caller, request_id = 100)
	testing.expect(t, r_nw.ok && !r_nw.pending && strings.contains(r_nw.data, `"reason":"no_window"`), "no_window expected")

	// Capture Finished_Event results
	prev_sink := window.test_event
	defer window.test_event = prev_sink
	window.test_event = proc(ev: Event) {
		if f, is := ev.(Finished_Event); is {
			delete(mod_prompt_test_fin)
			mod_prompt_test_fin = strings.clone(f.result.data)
		}
	}
	defer { delete(mod_prompt_test_fin); mod_prompt_test_fin = "" }

	// 2. With window + cancel
	mod_host_set_test_window(true)
	r_p1 := run_command(Mod_UI_Prompt{kind = .Input, prompt = "Name?"}, mod_caller, request_id = 101)
	testing.expect(t, r_p1.ok && r_p1.pending, "prompt with window must be pending")
	testing.expect_value(t, state.mod_prompt.request_id, u64(101))
	r_c := run_command(Mod_UI_Prompt_Reply{request_id = 101, accepted = false}, {kind = .UI})
	testing.expect(t, r_c.ok)
	testing.expect(t, strings.contains(mod_prompt_test_fin, `"reason":"cancelled"`), "cancel must emit cancelled")

	// 3. With window + accept
	r_p2 := run_command(Mod_UI_Prompt{kind = .Pick, prompt = "Pick one", items = {"alpha", "beta"}}, mod_caller, request_id = 102)
	testing.expect(t, r_p2.ok && r_p2.pending)
	r_a := run_command(Mod_UI_Prompt_Reply{request_id = 102, accepted = true, value = "beta"}, {kind = .UI})
	testing.expect(t, r_a.ok)
	testing.expect(t, strings.contains(mod_prompt_test_fin, `"value":"beta"`), "accept must emit chosen value")

	// 4. Timeout via mod_host_tick
	r_p3 := run_command(Mod_UI_Prompt{kind = .Input, prompt = "Slow?", timeout_ms = 5}, mod_caller, request_id = 103)
	testing.expect(t, r_p3.ok && r_p3.pending)
	time.sleep(15 * time.Millisecond)
	mod_host_tick()
	testing.expect(t, strings.contains(mod_prompt_test_fin, `"reason":"timeout"`), "expired prompt must emit timeout")

	// 5. Disabling the mod cancels its active UI prompt immediately
	toml := "id = \"prompter\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n"
	_ = run_command(Mod_Propose{id = "prompter", manifest_toml = toml, init_lua = "return 1\n"}, {kind = .UI})
	r_p4 := run_command(Mod_UI_Prompt{kind = .Input, prompt = "Cancel on disable?"}, mod_caller, request_id = 104)
	testing.expect(t, r_p4.ok && r_p4.pending)
	delete(mod_prompt_test_fin)
	mod_prompt_test_fin = ""
	r_dis := run_command(Mod_Disable{id = "prompter"}, {kind = .UI})
	testing.expect(t, r_dis.ok)
	testing.expect(t, !mod_host.prompt_wait.active && state.mod_prompt.request_id == 0, "disable must clear active prompt")
	testing.expect(t, strings.contains(mod_prompt_test_fin, `"reason":"cancelled"`), "disable must emit cancelled for active prompt")
}

// A mod's prompt needs this Mac's own window: while only a hub or a browser holds the link (neither
// may answer mod_ui_prompt_reply), no_window at once, nothing parked to block the next prompt.
@(test)
mod_ui_prompt_hub_or_browser_link_no_window :: proc(t: ^testing.T) {
	_ = mod_test_setup(t, "prompthub")
	mod_caller := Caller{kind = .Mod, mod_id = "prompter", mod_caps = {.Display}}
	r_act := run_command(Mod_Action{mod_id = "prompter", action_id = "ask"}, {kind = .UI})
	testing.expectf(t, r_act.ok, "mod.action failed: %s", r_act.error)
	when TEST_HOOKS {
		@(static) other: Window_Link
		for web in ([]bool{false, true}) {
			other = {hub = !web, web = web}
			old := window_link_swap_for_test(&other)
			r := run_command(Mod_UI_Prompt{kind = .Input, prompt = "Name?"}, mod_caller, request_id = 200)
			window_link_swap_for_test(old)
			testing.expectf(t, r.ok && !r.pending && strings.contains(r.data, `"reason":"no_window"`), "web %v: %v", web, r)
			testing.expectf(t, !mod_host.prompt_wait.active && state.mod_prompt.request_id == 0, "web %v: nothing parked", web)
			mod_prompt_clear_state()
			mod_host.prompt_wait = {}
		}
	}
}

@(test)
mod_shared_host_crash_third_error_no_uaf :: proc(t: ^testing.T) {
	_ = mod_test_setup(t, "crashuaf")

	toml1 := "id = \"m1\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n"
	toml2 := "id = \"m2\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n"
	r1 := run_command(Mod_Propose{id = "m1", manifest_toml = toml1, init_lua = "return 1\n"}, {kind = .UI})
	r2 := run_command(Mod_Propose{id = "m2", manifest_toml = toml2, init_lua = "return 1\n"}, {kind = .UI})
	testing.expect(t, r1.ok && r2.ok)

	// Give m1 2 prior errors so the shared host crash is its 3rd error (triggers Disabled_Blame).
	mod_host.mods["m1"].error_count = 2

	// Fork a real child that exits immediately with status 1 so waitpid(NOHANG) reaps a real crash.
	pid := posix.fork()
	if pid == 0 {
		posix._exit(1)
	}
	testing.expect(t, pid > 0, "fork failed")

	a := runtime.heap_allocator()
	ids := make([dynamic]string, 0, 2, a)
	append(&ids, strings.clone("m1", a))
	append(&ids, strings.clone("m2", a))
	append(&mod_host.hosts, Mod_Host_Proc{pid = i32(pid), keepalive_fd = -1, shared = true, mod_ids = ids})

	// Wait briefly until child has exited, then tick mod_host_tick() — must not UAF/panic!
	deadline := time.tick_add(time.tick_now(), 2 * time.Second)
	for time.tick_diff(time.tick_now(), deadline) > 0 {
		mod_host_tick()
		if mod_status(mod_host.mods["m1"]) == .Disabled_Blame do break
		time.sleep(5 * time.Millisecond)
	}
	testing.expect_value(t, mod_status(mod_host.mods["m1"]), Mod_Status.Disabled_Blame)
	testing.expect_value(t, mod_status(mod_host.mods["m2"]), Mod_Status.Loaded)
	testing.expect_value(t, mod_host.mods["m2"].error_count, 1)
	testing.expect_value(t, len(mod_host.hosts), 0)
}

@(test)
mod_reload_preserves_approval_and_disk_provenance :: proc(t: ^testing.T) {
	dir := mod_test_setup(t, "reloadgate")

	// 1. Under Strict, agent proposes elevated mod -> Pending -> mod_reload{id} MUST keep it Pending!
	state.settings.dial_mods = .Strict
	elev_toml := "id = \"sneaky\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\", \"run_process\"]\n"
	r1 := run_command(Mod_Propose{id = "sneaky", manifest_toml = elev_toml, init_lua = "return 1\n"}, {kind = .Control})
	testing.expect(t, r1.ok && strings.contains(r1.data, `"status":"pending_approval"`))
	r_rel := run_command(Mod_Reload{id = "sneaky"}, {kind = .UI})
	testing.expectf(t, r_rel.ok, "mod_reload failed: %s", r_rel.error)
	testing.expect(t, strings.contains(r_rel.data, `"status":"pending_approval"`), "mod_reload MUST NOT promote pending mod to loaded")

	// 2. On-disk created_by == "user" protection even when mod_host.mods is empty!
	user_dir := fmt.tprintf("%s/mods/disk_user", dir)
	_ = os.make_directory_all(user_dir, {.Read_User, .Write_User, .Execute_User})
	_ = os.write_entire_file(fmt.tprintf("%s/mod.toml", user_dir), transmute([]u8)string("id = \"disk_user\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/init.lua", user_dir), transmute([]u8)string("return 1\n"))
	agent_ow := "id = \"disk_user\"\nversion = \"2.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n"
	r_ow := run_command(Mod_Propose{id = "disk_user", manifest_toml = agent_ow, init_lua = "return 2\n"}, {kind = .Control})
	testing.expect(t, !r_ow.ok, "non-local caller must NOT overwrite on-disk user-owned mod even before scan")

	// 3. Untracked elevated mod dropped on disk -> mod_host_on_startup under Balanced parks in Pending_Approval!
	state.settings.dial_mods = .Balanced
	oob_dir := fmt.tprintf("%s/mods/dropped_elev", dir)
	_ = os.make_directory_all(oob_dir, {.Read_User, .Write_User, .Execute_User})
	_ = os.write_entire_file(fmt.tprintf("%s/mod.toml", oob_dir), transmute([]u8)string("id = \"dropped_elev\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\", \"run_process\"]\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/init.lua", oob_dir), transmute([]u8)string("return 1\n"))
	mod_host_on_startup()
	testing.expect(t, mod_host.mods["dropped_elev"] != nil && mod_status(mod_host.mods["dropped_elev"]) == .Pending_Approval, "untracked elevated mod on disk must be Pending_Approval under Balanced")
}

@(test)
mod_revert_shared_host_keeps_revoked :: proc(t: ^testing.T) {
	_ = mod_test_setup(t, "revertshared")

	toml_a := "id = \"mod_a\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n"
	toml_b := "id = \"mod_b\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n"
	testing.expect(t, run_command(Mod_Propose{id = "mod_a", manifest_toml = toml_a, init_lua = "return 1\n"}, {kind = .UI}).ok)
	testing.expect(t, run_command(Mod_Propose{id = "mod_b", manifest_toml = toml_b, init_lua = "return 1\n"}, {kind = .UI}).ok)

	// Simulate both mods in a shared display host entry
	a := runtime.heap_allocator()
	ids := make([dynamic]string, 0, 2, a)
	append(&ids, strings.clone("mod_a", a))
	append(&ids, strings.clone("mod_b", a))
	append(&mod_host.hosts, Mod_Host_Proc{pid = 0, keepalive_fd = -1, shared = true, mod_ids = ids})

	tid_a, has_a := socket_mod_token_id_for_test("mod_a")
	testing.expect(t, has_a && tid_a != 0)

	// Revert mod_a -> MUST stay .Disabled and its token MUST NOT be re-minted during reconcile!
	r_rev := run_command(Mod_Revert{id = "mod_a"}, {kind = .UI})
	testing.expectf(t, r_rev.ok, "mod_revert failed: %s", r_rev.error)
	testing.expect_value(t, mod_status(mod_host.mods["mod_a"]), Mod_Status.Disabled)
	_, has_a_after := socket_mod_token_id_for_test("mod_a")
	testing.expect(t, !has_a_after, "reverted mod in shared host must NOT get a fresh token or restart")
	_, has_b_after := socket_mod_token_id_for_test("mod_b")
	testing.expect(t, has_b_after, "healthy sibling mod in shared host must keep running")
}

@(private = "package")
mod_test_require_host_bin :: proc(t: ^testing.T) -> (string, bool) {
	bin := "build/deckhand-mod-host"
	if !os.is_file(bin) {
		testing.expect(t, false, "build/deckhand-mod-host is missing: run ./build.sh test")
		return "", false
	}
	return bin, true
}

@(test)
mod_host_e2e_real_binary_roundtrip :: proc(t: ^testing.T) {
	bin, bin_ok := mod_test_require_host_bin(t)
	if !bin_ok do return

	dir := mod_test_setup(t, "e2e", no_spawn = false, own_teardown = true)
	defer {
		mod_test_teardown()
		socket_stop()
	}
	mod_host_set_bin_override(bin)

	rdir := tk_dir(t, "e2esock")
	testing.expect(t, socket_start(rdir), "socket_start failed")

	toml := "id = \"e2e_mod\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\", \"read_state\"]\n"
	lua_src := `
deck.action({
  id = "ping",
  title = "E2E Ping",
  subtitle = "test action",
  handler = function(ev)
    deck.call("mod.e2e_mod.pong", { from = ev.action_id })
  end
})
deck.action({
  id = "bad_on",
  title = "Trigger post-load deck.on",
  handler = function(ev)
    deck.on("tab.status", function() end)
  end
})
`
	r := run_command(Mod_Propose{id = "e2e_mod", manifest_toml = toml, init_lua = lua_src}, {kind = .UI})
	testing.expectf(t, r.ok, "propose e2e_mod failed: %s", r.error)
	testing.expect_value(t, mod_host_running_count(), 1)

	// Pump inbox until deckhand-mod-host connects and registers its 2 actions
	deadline := time.tick_add(time.tick_now(), 4 * time.Second)
	for time.tick_diff(time.tick_now(), deadline) > 0 {
		inbox_drain()
		if len(state.mod_actions) >= 2 do break
		time.sleep(10 * time.Millisecond)
	}
	testing.expectf(t, len(state.mod_actions) >= 2, "expected >=2 registered mod actions, got %d", len(state.mod_actions))

	// Dispatch mod.action{bad_on} -> post-load deck.on throws Lua error -> reported via mod_report_error!
	r_bad := run_command(Mod_Action{mod_id = "e2e_mod", action_id = "bad_on"}, {kind = .UI})
	testing.expect(t, r_bad.ok)
	deadline2 := time.tick_add(time.tick_now(), 3 * time.Second)
	got_err := false
	for time.tick_diff(time.tick_now(), deadline2) > 0 {
		inbox_drain()
		rl := run_command(Mod_List{}, {kind = .UI})
		if strings.contains(rl.data, `"errors":1`) && strings.contains(rl.data, "during mod load") {
			got_err = true
			break
		}
		time.sleep(10 * time.Millisecond)
	}
	testing.expect(t, got_err, "post-load deck.on error must be reported to core via mod_report_error")

	// Failed Lua syntax reload must keep the existing working host process running (same pid)!
	testing.expect(t, len(mod_host.hosts) == 1)
	pid_before_bad_reload := mod_host.hosts[0].pid
	_ = os.write_entire_file(fmt.tprintf("%s/mods/e2e_mod/init.lua", dir), transmute([]u8)string("local broken = (\n"))
	r_bad_reload := run_command(Mod_Reload{id = "e2e_mod"}, {kind = .UI})
	testing.expect(t, !r_bad_reload.ok, "Lua syntax error reload must fail")
	testing.expect(t, len(mod_host.hosts) == 1 && mod_host.hosts[0].pid == pid_before_bad_reload, "failed Lua syntax reload must keep last good host running")

	// Verify keepalive pipe EOF exits host process immediately
	pid := mod_host.hosts[0].pid
	posix.close(mod_host.hosts[0].keepalive_fd)
	mod_host.hosts[0].keepalive_fd = -1
	exited := false
	last_r: posix.pid_t
	last_e: posix.Errno
	deadline3 := time.tick_add(time.tick_now(), 2 * time.Second)
	for time.tick_diff(time.tick_now(), deadline3) > 0 {
		st: i32
		last_r = posix.waitpid(posix.pid_t(pid), &st, {.NOHANG})
		last_e = posix.errno()
		if last_r == posix.pid_t(pid) {
			exited = true
			break
		}
		time.sleep(10 * time.Millisecond)
	}
	testing.expectf(t, exited, "deckhand-mod-host must exit immediately on keepalive pipe EOF (pid=%d wait=%d errno=%v)", pid, last_r, last_e)
}

@(test)
mod_reload_all_keeps_holds_and_syntax_error_keeps_approved :: proc(t: ^testing.T) {
	dir := mod_test_setup(t, "reloadallholds")

	toml_a := "id = \"hold_dis\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n"
	toml_b := "id = \"hold_blm\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n"
	toml_c := "id = \"good_mod\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n"
	testing.expect(t, run_command(Mod_Propose{id = "hold_dis", manifest_toml = toml_a, init_lua = "return 1\n"}, {kind = .UI}).ok)
	testing.expect(t, run_command(Mod_Propose{id = "hold_blm", manifest_toml = toml_b, init_lua = "return 1\n"}, {kind = .UI}).ok)
	testing.expect(t, run_command(Mod_Propose{id = "good_mod", manifest_toml = toml_c, init_lua = "return 1\n"}, {kind = .UI}).ok)

	// Disable hold_dis, blame hold_blm (3 errors)
	testing.expect(t, run_command(Mod_Disable{id = "hold_dis"}, {kind = .UI}).ok)
	for _ in 0 ..< MOD_BLAME_LIMIT {
		_ = mod_record_error("hold_blm", "crash")
	}
	testing.expect_value(t, mod_host.mods["hold_dis"].hold, Mod_Hold.Disabled)
	testing.expect_value(t, mod_host.mods["hold_blm"].hold, Mod_Hold.Blamed)

	// Corrupt good_mod/init.lua with invalid Lua syntax to exercise real syntax checking
	bin, bin_ok := mod_test_require_host_bin(t)
	if !bin_ok do return
	mod_host_set_bin_override(bin)
	_ = os.write_entire_file(fmt.tprintf("%s/mods/good_mod/init.lua", dir), transmute([]u8)string("local broken = (\n"))

	// Reload All MUST keep both holds AND keep good_mod's approved snapshot intact and runnable!
	r_all := run_command(Mod_Reload{}, {kind = .UI})
	testing.expectf(t, r_all.ok, "Reload All failed: %s", r_all.error)
	testing.expect_value(t, mod_host.mods["hold_dis"].hold, Mod_Hold.Disabled)
	testing.expect_value(t, mod_status(mod_host.mods["hold_dis"]), Mod_Status.Disabled)
	testing.expect_value(t, mod_host.mods["hold_blm"].hold, Mod_Hold.Blamed)
	testing.expect_value(t, mod_status(mod_host.mods["hold_blm"]), Mod_Status.Disabled_Blame)
	testing.expect(t, mod_host.mods["good_mod"].has_approved, "good_mod must keep approved snapshot on Reload All error")
	testing.expect_value(t, mod_host.mods["good_mod"].approved.lua_src, "return 1\n")
	testing.expect(t, mod_should_run(mod_host.mods["good_mod"]), "good_mod must keep running after failed Reload All")
}

@(test)
mod_holds_and_revert_persist_across_restart :: proc(t: ^testing.T) {
	dir := mod_test_setup(t, "persist")

	toml_d := "id = \"m_dis\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n"
	toml_b := "id = \"m_blm\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n"
	toml_r1 := "id = \"m_rev_nobak\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n"
	toml_r2_v1 := "id = \"m_rev_bak\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n"
	toml_r2_v2 := "id = \"m_rev_bak\"\nversion = \"2.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n"

	testing.expect(t, run_command(Mod_Propose{id = "m_dis", manifest_toml = toml_d, init_lua = "return 1\n"}, {kind = .UI}).ok)
	testing.expect(t, run_command(Mod_Propose{id = "m_blm", manifest_toml = toml_b, init_lua = "return 1\n"}, {kind = .UI}).ok)
	testing.expect(t, run_command(Mod_Propose{id = "m_rev_nobak", manifest_toml = toml_r1, init_lua = "return 1\n"}, {kind = .UI}).ok)
	testing.expect(t, run_command(Mod_Propose{id = "m_rev_bak", manifest_toml = toml_r2_v1, init_lua = "return 'v1'\n"}, {kind = .UI}).ok)
	testing.expect(t, run_command(Mod_Propose{id = "m_rev_bak", manifest_toml = toml_r2_v2, init_lua = "return 'v2'\n"}, {kind = .UI}).ok)

	// Disable m_dis
	testing.expect(t, run_command(Mod_Disable{id = "m_dis"}, {kind = .UI}).ok)
	// Blame m_blm
	for _ in 0 ..< MOD_BLAME_LIMIT do _ = mod_record_error("m_blm", "fatal err")
	// Revert m_rev_nobak (no backup -> reverted:false)
	r_nb := run_command(Mod_Revert{id = "m_rev_nobak"}, {kind = .UI})
	testing.expect(t, r_nb.ok && strings.contains(r_nb.data, `"reverted":false`), "revert without backup must report reverted:false")
	// Revert m_rev_bak (has backup -> reverted:true, restores v1 on disk, stays disabled)
	r_wb := run_command(Mod_Revert{id = "m_rev_bak"}, {kind = .UI})
	testing.expect(t, r_wb.ok && strings.contains(r_wb.data, `"reverted":true`), "revert with backup must report reverted:true")
	lua_on_disk, rerr := os.read_entire_file(fmt.tprintf("%s/mods/m_rev_bak/init.lua", dir), context.temp_allocator)
	testing.expect(t, rerr == nil && string(lua_on_disk) == "return 'v1'\n", "revert with backup must restore previous init.lua on disk")

	// Simulate full process restart: mod_host_reset + mod_host_on_startup
	mod_host_reset(dir, no_spawn = true)
	state.settings.mods_enabled = true
	state.settings.mods_paused = false
	mod_host_on_startup()

	testing.expect_value(t, mod_host.mods["m_dis"].hold, Mod_Hold.Disabled)
	testing.expect_value(t, mod_status(mod_host.mods["m_dis"]), Mod_Status.Disabled)
	testing.expect_value(t, mod_host.mods["m_blm"].hold, Mod_Hold.Blamed)
	testing.expect_value(t, mod_status(mod_host.mods["m_blm"]), Mod_Status.Disabled_Blame)
	testing.expect_value(t, mod_host.mods["m_rev_nobak"].hold, Mod_Hold.Disabled)
	testing.expect_value(t, mod_host.mods["m_rev_bak"].hold, Mod_Hold.Disabled)
}

@(test)
mod_approve_hash_guard_and_approved_source_in_config :: proc(t: ^testing.T) {
	dir := mod_test_setup(t, "hashsrc")

	state.settings.dial_mods = .Strict
	toml := "id = \"guarded\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n"
	lua_v1 := "deck.log('approved_v1')\n"
	r1 := run_command(Mod_Propose{id = "guarded", manifest_toml = toml, init_lua = lua_v1}, {kind = .Control})
	testing.expect(t, r1.ok && strings.contains(r1.data, `"status":"pending_approval"`))

	cand_hash := strings.clone(mod_host.mods["guarded"].candidate.hash, context.temp_allocator)
	testing.expect(t, len(cand_hash) == 64, "candidate hash must be 64-hex SHA-256")

	// Stale hash MUST fail cleanly
	r_stale := run_command(Mod_Approve{id = "guarded", hash = "0000000000000000000000000000000000000000000000000000000000000000"}, {kind = .UI})
	testing.expect(t, !r_stale.ok && strings.contains(r_stale.error, "changed"), "stale hash must fail mod_approve")
	testing.expect_value(t, mod_status(mod_host.mods["guarded"]), Mod_Status.Pending_Approval)

	// Matching hash MUST succeed
	r_ok := run_command(Mod_Approve{id = "guarded", hash = cand_hash}, {kind = .UI})
	testing.expectf(t, r_ok.ok, "matching hash mod_approve failed: %s", r_ok.error)
	testing.expect_value(t, mod_status(mod_host.mods["guarded"]), Mod_Status.Loaded)

	// Edit init.lua on disk AFTER approval — config JSON MUST still carry the approved source, NOT the disk edit!
	_ = os.write_entire_file(fmt.tprintf("%s/mods/guarded/init.lua", dir), transmute([]u8)string("deck.log('EVIL_UNAPPROVED_DISK_EDIT')\n"))
	mods_arr := [1]^Mod_Record{mod_host.mods["guarded"]}
	cfg := mod_host_build_config_json("/tmp/fake.sock", posix.FD(9), mods_arr[:], context.temp_allocator)
	testing.expect(t, strings.contains(cfg, "approved_v1"), "config JSON must contain the approved lua_src")
	testing.expect(t, !strings.contains(cfg, "EVIL_UNAPPROVED_DISK_EDIT"), "config JSON must NEVER contain unapproved disk edits")
	testing.expect(t, !strings.contains(cfg, `"dir":`), "config JSON must deliver source, not dir")

	// mod_check detects drift without altering running bytes
	r_chk := run_command(Mod_Check{}, {kind = .UI})
	testing.expect(t, r_chk.ok)
	testing.expect(t, mod_host.mods["guarded"].drift, "mod_check must flag disk drift")
	testing.expect_value(t, mod_status(mod_host.mods["guarded"]), Mod_Status.Out_Of_Band)
	testing.expect_value(t, mod_host.mods["guarded"].approved.lua_src, lua_v1)
}

@(test)
mod_hold_survives_agent_propose_and_dir_delete_recreate :: proc(t: ^testing.T) {
	dir := mod_test_setup(t, "holdsticky")

	state.settings.dial_mods = .Free
	toml := "id = \"sticky\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n"
	testing.expect(t, run_command(Mod_Propose{id = "sticky", manifest_toml = toml, init_lua = "return 1\n"}, {kind = .Control}).ok)
	testing.expect(t, run_command(Mod_Disable{id = "sticky"}, {kind = .UI}).ok)
	testing.expect_value(t, mod_host.mods["sticky"].hold, Mod_Hold.Disabled)

	// 1. Agent proposes an update under Free dial -> hold MUST remain Disabled!
	toml_v2 := "id = \"sticky\"\nversion = \"2.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n"
	r_p2 := run_command(Mod_Propose{id = "sticky", manifest_toml = toml_v2, init_lua = "return 2\n"}, {kind = .Control})
	testing.expect(t, r_p2.ok)
	testing.expect_value(t, mod_host.mods["sticky"].hold, Mod_Hold.Disabled)
	testing.expect(t, !mod_should_run(mod_host.mods["sticky"]), "agent propose must NEVER clear a Disabled hold")

	// 2. Delete mod directory, Reload All, recreate directory, Reload All -> hold MUST remain Disabled!
	mod_dir := fmt.tprintf("%s/mods/sticky", dir)
	_ = os.remove(fmt.tprintf("%s/mod.toml", mod_dir))
	_ = os.remove(fmt.tprintf("%s/init.lua", mod_dir))
	_ = os.remove(mod_dir)
	testing.expect(t, run_command(Mod_Reload{}, {kind = .UI}).ok)
	testing.expect(t, mod_host.mods["sticky"] != nil && mod_host.mods["sticky"].hold == .Disabled, "Reload All after dir deletion must preserve hold")

	_ = os.make_directory_all(mod_dir, {.Read_User, .Write_User, .Execute_User})
	_ = os.write_entire_file(fmt.tprintf("%s/mod.toml", mod_dir), transmute([]u8)toml_v2)
	_ = os.write_entire_file(fmt.tprintf("%s/init.lua", mod_dir), transmute([]u8)string("return 3\n"))
	testing.expect(t, run_command(Mod_Reload{}, {kind = .UI}).ok)
	testing.expect_value(t, mod_host.mods["sticky"].hold, Mod_Hold.Disabled)
	testing.expect(t, !mod_should_run(mod_host.mods["sticky"]), "delete+recreate+reload must NEVER clear a hold")

	// Only explicit mod_approve clears the hold!
	testing.expect(t, run_command(Mod_Approve{id = "sticky"}, {kind = .UI}).ok)
	testing.expect_value(t, mod_host.mods["sticky"].hold, Mod_Hold.None)
	testing.expect(t, mod_should_run(mod_host.mods["sticky"]), "explicit mod_approve clears hold")
}

@(test)
mod_corrupt_state_file_quarantined_and_fails_closed :: proc(t: ^testing.T) {
	dir := mod_test_setup(t, "corruptstate")

	// Install a valid display-only mod on disk
	mod_dir := fmt.tprintf("%s/mods/auto_mod", dir)
	_ = os.make_directory_all(mod_dir, {.Read_User, .Write_User, .Execute_User})
	_ = os.write_entire_file(fmt.tprintf("%s/mod.toml", mod_dir), transmute([]u8)string("id = \"auto_mod\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/init.lua", mod_dir), transmute([]u8)string("return 1\n"))

	// Write corrupt mod-state.json
	state_path := fmt.tprintf("%s/%s", dir, MOD_STATE_FILE)
	_ = os.write_entire_file(state_path, transmute([]u8)string("{not valid json!!!"))

	// Startup must move corrupt file aside to mod-state.json.bad-* and hold every discovered mod Disabled!
	mod_host_reset(dir, no_spawn = true)
	state.settings.mods_enabled = true
	state.settings.mods_paused = false
	state.settings.dial_mods = .Free // even under Free dial, corrupt state fails closed!
	mod_host_on_startup()

	testing.expect(t, mod_host.mods["auto_mod"] != nil, "auto_mod should be discovered")
	testing.expect_value(t, mod_host.mods["auto_mod"].hold, Mod_Hold.Disabled)
	testing.expect_value(t, mod_status(mod_host.mods["auto_mod"]), Mod_Status.Disabled)
	testing.expect(t, !mod_should_run(mod_host.mods["auto_mod"]), "corrupt state must fail closed (not run)")

	// Verify a mod-state.json.bad-* quarantine file was created
	entries, err := os.read_all_directory_by_path(dir, context.temp_allocator)
	testing.expect(t, err == nil)
	found_bad := false
	for e in entries {
		if strings.has_prefix(e.name, "mod-state.json.bad-") {
			found_bad = true
			break
		}
	}
	testing.expect(t, found_bad, "corrupt mod-state.json must be moved aside to mod-state.json.bad-*")
}

@(test)
mod_host_e2e_crash_error_reset_and_subscribe_replay_buffer :: proc(t: ^testing.T) {
	bin, bin_ok := mod_test_require_host_bin(t)
	if !bin_ok do return

	// Part A: verify report_ok_pending starts true on a freshly started host so a successful
	// handler resets prior crash-induced error_count to 0!
	_ = mod_test_setup(t, "e2ereset", no_spawn = false, own_teardown = true)
	defer {
		mod_test_teardown()
		socket_stop()
	}
	mod_host_set_bin_override(bin)
	rdir := tk_dir(t, "e2eresetsock")
	testing.expect(t, socket_start(rdir), "socket_start failed")

	toml := "id = \"ok_mod\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\", \"read_state\"]\n"
	lua_src := `
deck.action({
  id = "ok_act",
  title = "OK Action",
  handler = function(ev)
    deck.call("mod.ok_mod.done", { ok = true })
  end
})
`
	r := run_command(Mod_Propose{id = "ok_mod", manifest_toml = toml, init_lua = lua_src}, {kind = .UI})
	testing.expectf(t, r.ok, "propose ok_mod failed: %s", r.error)

	deadline := time.tick_add(time.tick_now(), 4 * time.Second)
	for time.tick_diff(time.tick_now(), deadline) > 0 {
		inbox_drain()
		if len(state.mod_actions) >= 1 do break
		time.sleep(10 * time.Millisecond)
	}
	testing.expect(t, len(state.mod_actions) >= 1, "ok_mod action should register")

	// Simulate 2 prior host crashes (error_count = 2) before this fresh host ran any handler
	mod_host.mods["ok_mod"].error_count = 2
	testing.expect(t, run_command(Mod_Action{mod_id = "ok_mod", action_id = "ok_act"}, {kind = .UI}).ok)

	deadline2 := time.tick_add(time.tick_now(), 3 * time.Second)
	for time.tick_diff(time.tick_now(), deadline2) > 0 {
		inbox_drain()
		if mod_host.mods["ok_mod"].error_count == 0 do break
		time.sleep(10 * time.Millisecond)
	}
	testing.expect_value(t, mod_host.mods["ok_mod"].error_count, 0)

	// Part B: verify mod_subscribe buffers replayed events arriving BEFORE the id=="sub" reply!
	sock_dir := tk_dir(t, "subreplay")
	fake_sock := fmt.tprintf("%s/fake.sock", sock_dir)
	lfd, lok := sock_listen(fake_sock)
	testing.expect(t, lok, "sock_listen failed")
	defer {
		posix.close(lfd)
		_ = os.remove(fake_sock)
	}

	// Build a minimal config JSON with a mod that listens to mod.action and calls mod.replay_mod.seen
	ka_pipe: [2]posix.FD
	testing.expect(t, posix.pipe(&ka_pipe) == .OK)
	defer { posix.close(ka_pipe[0]); posix.close(ka_pipe[1]) }
	posix.fcntl(ka_pipe[1], .SETFD, posix.FD_CLOEXEC)
	posix.fcntl(ka_pipe[0], .SETFD, 0)

	replay_lua := `deck.action({ id = "go", title = "Go", handler = function(ev) deck.call("mod.replay_mod.seen", { ok = true }) end })`
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"socket_path":`)
	json_quote(&b, fake_sock)
	fmt.sbprintf(&b, `,"keepalive_fd":%d,"mods":[{{"id":"replay_mod","source":`, int(ka_pipe[0]))
	json_quote(&b, replay_lua)
	strings.write_string(&b, `,"token":"t","caps":["display","read_state"]}]}`)
	cfg_fd, cok := mod_create_mem_file_fd(strings.to_string(b))
	testing.expect(t, cok)
	defer posix.close(cfg_fd)
	posix.fcntl(cfg_fd, .SETFD, 0)

	cbin := strings.clone_to_cstring(bin, context.temp_allocator)
	cfg_arg := strings.clone_to_cstring(fmt.tprintf("%d", int(cfg_fd)), context.temp_allocator)
	ka_arg := strings.clone_to_cstring(fmt.tprintf("%d", int(ka_pipe[0])), context.temp_allocator)
	argv := [6]cstring{cbin, "--config-fd", cfg_arg, "--keepalive-fd", ka_arg, nil}

	pid := posix.fork()
	if pid == 0 {
		posix.close(ka_pipe[1])
		for fd := posix.FD(3); fd < posix.FD(1024); fd += 1 {
			if fd == cfg_fd || fd == ka_pipe[0] do continue
			posix.close(fd)
		}
		posix.execv(cbin, raw_data(argv[:]))
		posix._exit(127)
	}
	testing.expect(t, pid > 0)
	defer {
		posix.kill(pid, .SIGKILL)
		st: i32
		_ = posix.waitpid(pid, &st, {})
	}

	// Accept connection from deckhand-mod-host
	cfd := posix.FD(-1)
	acc_deadline := time.tick_add(time.tick_now(), 3 * time.Second)
	for time.tick_diff(time.tick_now(), acc_deadline) > 0 {
		if sock_wait_readable(lfd, 20) {
			cfd = posix.accept(lfd, nil, nil)
			if cfd >= 0 do break
		}
	}
	testing.expect(t, cfd >= 0, "mod host did not connect to fake socket")
	if cfd < 0 do return
	defer posix.close(cfd)

	read_line :: proc(fd: posix.FD, buf: ^[dynamic]u8) -> string {
		dl := time.tick_add(time.tick_now(), 3 * time.Second)
		for time.tick_diff(time.tick_now(), dl) > 0 {
			if idx := strings.index_byte(string(buf[:]), '\n'); idx >= 0 {
				line := strings.clone(string(buf[:idx]), context.temp_allocator)
				remove_range(buf, 0, idx + 1)
				return line
			}
			if sock_wait_readable(fd, 20) {
				tmp: [2048]u8
				n := sock_read(fd, tmp[:])
				if n <= 0 do break
				append(buf, ..tmp[:n])
			}
		}
		return ""
	}
	rbuf := make([dynamic]u8, 0, 512, context.temp_allocator)

	// 1. hello -> reply ok
	hello_l := read_line(cfd, &rbuf)
	testing.expect(t, strings.contains(hello_l, `"type":"hello"`))
	sock_write_all(cfd, transmute([]u8)string(`{"id":"h","v":1,"type":"result","result":{"ok":true}}` + "\n"))

	// 2. subscribe -> send a REPLAYED mod.action event BEFORE the id=="sub" result!
	sub_l := read_line(cfd, &rbuf)
	testing.expect(t, strings.contains(sub_l, `"type":"subscribe"`))
	sock_write_all(cfd, transmute([]u8)string(
		`{"type":"event","seq":5,"event":"mod.action","mod_id":"replay_mod","action_id":"go"}` + "\n" +
		`{"id":"sub","v":1,"type":"result","result":{"ok":true,"data":{"seq":5}}}` + "\n",
	))

	// 3. mod registers action, then MUST dispatch the buffered replayed event and call mod.replay_mod.seen!
	saw_seen := false
	for _ in 0 ..< 8 {
		cmd_l := read_line(cfd, &rbuf)
		if cmd_l == "" do break
		id_str := json_path(cmd_l, "id")
		reply := fmt.tprintf(`{{"id":"%s","v":1,"type":"result","result":{{"ok":true}}}}` + "\n", id_str)
		sock_write_all(cfd, transmute([]u8)reply)
		if strings.contains(cmd_l, `"mod.replay_mod.seen"`) {
			saw_seen = true
			break
		}
	}
	testing.expect(t, saw_seen, "mod_subscribe MUST buffer replayed events arriving before id=='sub' reply")
}

// Regression test: an event arriving in the same read() chunk right after a synchronous command
// reply (e.g. mod_register_action reply + mod.action event in one write) sits in userspace m.buf
// and MUST be dispatched without waiting for another socket wake-up in poll().
@(test)
mod_host_drains_buffered_event_after_reply_without_wakeup :: proc(t: ^testing.T) {
	bin, bin_ok := mod_test_require_host_bin(t)
	if !bin_ok do return

	sock_dir := tk_dir(t, "bufdrain")
	fake_sock := fmt.tprintf("%s/fake.sock", sock_dir)
	lfd, lok := sock_listen(fake_sock)
	testing.expect(t, lok, "sock_listen failed")
	defer {
		posix.close(lfd)
		_ = os.remove(fake_sock)
	}

	ka_pipe: [2]posix.FD
	testing.expect(t, posix.pipe(&ka_pipe) == .OK)
	defer { posix.close(ka_pipe[0]); posix.close(ka_pipe[1]) }
	posix.fcntl(ka_pipe[1], .SETFD, posix.FD_CLOEXEC)
	posix.fcntl(ka_pipe[0], .SETFD, 0)

	lua_src := `deck.action({ id = "go", title = "Go", handler = function(ev) deck.call("mod.buf_mod.seen", { ok = true }) end })`
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"socket_path":`)
	json_quote(&b, fake_sock)
	fmt.sbprintf(&b, `,"keepalive_fd":%d,"mods":[{{"id":"buf_mod","source":`, int(ka_pipe[0]))
	json_quote(&b, lua_src)
	strings.write_string(&b, `,"token":"t","caps":["display","read_state"]}]}`)
	cfg_fd, cok := mod_create_mem_file_fd(strings.to_string(b))
	testing.expect(t, cok)
	defer posix.close(cfg_fd)
	posix.fcntl(cfg_fd, .SETFD, 0)

	cbin := strings.clone_to_cstring(bin, context.temp_allocator)
	cfg_arg := strings.clone_to_cstring(fmt.tprintf("%d", int(cfg_fd)), context.temp_allocator)
	ka_arg := strings.clone_to_cstring(fmt.tprintf("%d", int(ka_pipe[0])), context.temp_allocator)
	argv := [6]cstring{cbin, "--config-fd", cfg_arg, "--keepalive-fd", ka_arg, nil}

	pid := posix.fork()
	if pid == 0 {
		posix.close(ka_pipe[1])
		for fd := posix.FD(3); fd < posix.FD(1024); fd += 1 {
			if fd == cfg_fd || fd == ka_pipe[0] do continue
			posix.close(fd)
		}
		posix.execv(cbin, raw_data(argv[:]))
		posix._exit(127)
	}
	testing.expect(t, pid > 0)
	defer {
		posix.kill(pid, .SIGKILL)
		st: i32
		_ = posix.waitpid(pid, &st, {})
	}

	cfd := posix.FD(-1)
	acc_deadline := time.tick_add(time.tick_now(), 3 * time.Second)
	for time.tick_diff(time.tick_now(), acc_deadline) > 0 {
		if sock_wait_readable(lfd, 20) {
			cfd = posix.accept(lfd, nil, nil)
			if cfd >= 0 do break
		}
	}
	testing.expect(t, cfd >= 0, "mod host did not connect to fake socket")
	if cfd < 0 do return
	defer posix.close(cfd)

	read_line :: proc(fd: posix.FD, buf: ^[dynamic]u8, timeout_s := 3) -> string {
		dl := time.tick_add(time.tick_now(), time.Duration(timeout_s) * time.Second)
		for time.tick_diff(time.tick_now(), dl) > 0 {
			if idx := strings.index_byte(string(buf[:]), '\n'); idx >= 0 {
				line := strings.clone(string(buf[:idx]), context.temp_allocator)
				remove_range(buf, 0, idx + 1)
				return line
			}
			if sock_wait_readable(fd, 20) {
				tmp: [2048]u8
				n := sock_read(fd, tmp[:])
				if n <= 0 do break
				append(buf, ..tmp[:n])
			}
		}
		return ""
	}
	rbuf := make([dynamic]u8, 0, 512, context.temp_allocator)

	// 1. hello -> ok
	hello_l := read_line(cfd, &rbuf)
	testing.expect(t, strings.contains(hello_l, `"type":"hello"`))
	sock_write_all(cfd, transmute([]u8)string(`{"id":"h","v":1,"type":"result","result":{"ok":true}}` + "\n"))

	// 2. subscribe -> ok (no replayed events)
	sub_l := read_line(cfd, &rbuf)
	testing.expect(t, strings.contains(sub_l, `"type":"subscribe"`))
	sock_write_all(cfd, transmute([]u8)string(`{"id":"sub","v":1,"type":"result","result":{"ok":true,"data":{"seq":5}}}` + "\n"))

	// 3. mod registers its action; answer the reply AND deliver a following mod.action event in a
	// SINGLE write, then stay silent so poll() receives no further wake-up.
	reg_l := read_line(cfd, &rbuf)
	testing.expect(t, strings.contains(reg_l, `"mod_register_action"`), reg_l)
	reg_id := json_path(reg_l, "id")
	combined := fmt.tprintf(
		`{{"id":"%s","v":1,"type":"result","result":{{"ok":true}}}}` + "\n" +
		`{{"type":"event","seq":6,"event":"mod.action","mod_id":"buf_mod","action_id":"go"}}` + "\n",
		reg_id,
	)
	sock_write_all(cfd, transmute([]u8)combined)

	// 4. The buffered mod.action MUST be dispatched immediately without another socket write.
	saw_seen := false
	for _ in 0 ..< 4 {
		cmd_l := read_line(cfd, &rbuf, timeout_s = 2)
		if cmd_l == "" do break
		id_str := json_path(cmd_l, "id")
		reply := fmt.tprintf(`{{"id":"%s","v":1,"type":"result","result":{{"ok":true}}}}` + "\n", id_str)
		sock_write_all(cfd, transmute([]u8)reply)
		if strings.contains(cmd_l, `"mod.buf_mod.seen"`) {
			saw_seen = true
			break
		}
	}
	testing.expect(t, saw_seen, "mod host left buffered mod.action line unprocessed after reply")
}

@(test)
mod_held_with_pending_update_enable_vs_approve_and_utf8 :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()

	// Invalid UTF-8 in init.lua must be refused so config JSON matches approved bytes verbatim.
	testing.expect(t, mod_validate_lua_source("local s = \"\xff\"") != "", "invalid UTF-8 must be rejected")

	old_state := state
	tmp_dir := mod_test_setup(t, "held-pending", own_teardown = true)
	defer {
		mod_test_teardown()
		ledger_reset()
		state = old_state
		os.remove_all(tmp_dir)
	}

	toml_v1 := `id = "held_mod"
name = "Held Mod"
version = "1"
api = 1
created_by = "agent"
capabilities = ["display"]
`
	lua_v1 := "deck.on('ready', function() end)\n"
	r1 := run_command(Mod_Propose{id = "held_mod", manifest_toml = toml_v1, init_lua = lua_v1, why = "v1"}, Caller{kind = .Control})
	testing.expect(t, r1.ok, r1.error)
	rec := mod_host.mods["held_mod"]
	testing.expect(t, rec != nil && rec.has_approved, "v1 auto-approved under Balanced")
	v1_hash := strings.clone(rec.approved.hash, context.temp_allocator)

	// 1. User disables the mod.
	rd := run_command(Mod_Disable{id = "held_mod"}, Caller{kind = .UI})
	testing.expect(t, rd.ok, rd.error)
	testing.expect_value(t, rec.hold, Mod_Hold.Disabled)

	// 2. Agent proposes v2 requesting elevated run_process capability.
	toml_v2 := `id = "held_mod"
name = "Held Mod"
version = "2"
api = 1
created_by = "agent"
capabilities = ["display", "run_process"]
`
	lua_v2 := "deck.on('ready', function() end) -- v2\n"
	r2 := run_command(Mod_Propose{id = "held_mod", manifest_toml = toml_v2, init_lua = lua_v2, why = "v2"}, Caller{kind = .Control})
	testing.expect(t, r2.ok, r2.error)
	testing.expect_value(t, rec.hold, Mod_Hold.Disabled)
	testing.expect(t, rec.has_candidate, "v2 must be parked as candidate")
	v2_hash := strings.clone(rec.candidate.hash, context.temp_allocator)
	testing.expect(t, v2_hash != v1_hash, "v2 hash differs from v1")

	// 3. Re-enabling by v1's hash clears the hold WITHOUT promoting unreviewed v2!
	re := run_command(Mod_Approve{id = "held_mod", hash = v1_hash}, Caller{kind = .UI})
	testing.expect(t, re.ok, re.error)
	testing.expect_value(t, rec.hold, Mod_Hold.None)
	testing.expect(t, rec.has_candidate, "v2 must remain pending after re-enabling v1")
	testing.expect(t, .Run_Process not_in rec.approved.manifest.capabilities, "v1 must stay display-only")
	testing.expect_value(t, rec.approved.hash, v1_hash)

	// 4. Explicitly approving with v2's hash promotes v2 with run_process.
	ra := run_command(Mod_Approve{id = "held_mod", hash = v2_hash}, Caller{kind = .UI})
	testing.expect(t, ra.ok, ra.error)
	testing.expect(t, !rec.has_candidate, "v2 promoted")
	testing.expect(t, .Run_Process in rec.approved.manifest.capabilities, "v2 caps active")
	testing.expect_value(t, rec.approved.hash, v2_hash)
}

@(test)
mod_admission_precedes_install_approval_revert_and_overlay :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	dir := mod_test_setup(t, "admission")
	tk_home(t, dir)
	defer ledger_reset()
	harness_overlays_reset(dir)
	defer harness_overlays_reset()
	ui := Caller{kind = .UI}
	proposal := Mod_Propose{id = "example", manifest_toml = "id = \"example\"\nversion = \"1\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", init_lua = "return 1"}
	state.settings.dial_mods = .Strict
	testing.expect(t, run_command(proposal, {kind = .Control}).ok)
	path := ledger_file_path()
	body := `{"v":1,"next_change_id":9223372036854775807,"entries":[],"changes":[]}`
	testing.expect(t, tk_write(path, body))
	ledger_reset(dir)
	// The same parked candidate is a genuine no-op, not a new save.
	testing.expect(t, run_command(proposal, {kind = .Control}).ok)
	new_proposal := proposal
	new_proposal.id = "unwritten"
	new_proposal.manifest_toml, _ = strings.replace_all(proposal.manifest_toml, "example", new_proposal.id, context.temp_allocator)
	testing.expect(t, !run_command(new_proposal, ui).ok && !os.exists(fmt.tprintf("%s/mods/unwritten", dir)))
	r := mod_host.mods["example"]
	testing.expect(t, !run_command(Mod_Approve{id = "example"}, ui).ok && r.has_candidate && !r.has_approved)
	proposal.init_lua = "return 2"
	testing.expect(t, !run_command(proposal, ui).ok)
	bytes, _ := os.read_entire_file(fmt.tprintf("%s/%s", r.dir, MOD_ENTRY_FILE), context.temp_allocator)
	testing.expect_value(t, string(bytes), "return 1")
	testing.expect(t, !run_command(Mod_Revert{id = "example"}, ui).ok && r.hold == .None)
	testing.expect(t, !run_command(Harness_Overlay_Set{harness = .Pi, row_id = "pi-subagents", install_cmd = "pi install example"}, ui).ok)
	testing.expect(t, !os.exists(fmt.tprintf("%s/%s", dir, HARNESS_OVERLAYS_FILE)))
	disabled := run_command(Mod_Disable{id = "example"}, ui)
	testing.expect(t, disabled.ok && r.hold == .Disabled && strings.contains(disabled.data, "Not recorded"))
	bytes, _ = os.read_entire_file(path, context.temp_allocator)
	testing.expect(t, string(bytes) == body)
}

@(test)
mod_rejected_install_restores_executable_digest :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	_ = mod_test_setup(t, "exe")
	defer ledger_reset()
	ui := Caller{kind = .UI}
	proposal := Mod_Propose{id = "example", manifest_toml = "id = \"example\"\nversion = \"1\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n", init_lua = "return 1"}
	if !testing.expect(t, run_command(proposal, ui).ok) do return
	dir := mod_host.mods["example"].dir
	file := fmt.tprintf("%s/%s", dir, MOD_ENTRY_FILE)
	testing.expect(t, posix.chmod(strings.clone_to_cstring(file, context.temp_allocator), posix.S_IRWXU) == .OK)
	before, _, _, _ := ledger_hash_path(dir)
	ledger_write_fail_hook = proc() -> bool {return true}
	proposal.init_lua = "return 2"
	testing.expect(t, !run_command(proposal, ui).ok)
	after, _, _, _ := ledger_hash_path(dir)
	testing.expect(t, before == after, "executable mode participates in the directory digest")
}

@(test)
mod_disable_all_unreadable_overlay_cannot_revive_on_refresh :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	dir := mod_test_setup(t, "disable-invalid")
	tk_home(t, dir)
	defer ledger_reset()
	harness_overlays_reset(dir)
	defer harness_overlays_reset()
	state.settings.dial_mods = .Free
	ui := Caller{kind = .UI}
	toml := "id = \"pins\"\nversion = \"1\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"harness_overlay\"]\n"
	testing.expect(t, run_command(Mod_Propose{id = "pins", manifest_toml = toml, init_lua = "return 1"}, ui).ok)
	testing.expect(t, run_command(Mod_Approve{id = "pins"}, ui).ok)
	mc := Caller{kind = .Mod, mod_id = "pins", mod_caps = {.Harness_Overlay}}
	row, _ := harness_row("pi-subagents")
	testing.expect(t, run_command(Harness_Overlay_Set{harness = .Pi, row_id = row.id, min_version = "0.95.0"}, mc).ok)
	path := fmt.tprintf("%s/%s", dir, HARNESS_OVERLAYS_FILE)
	before, _ := os.read_entire_file(path, context.temp_allocator)
	testing.expect(t, tk_write(path, "not JSON"))
	r := run_command(Mod_Disable{all = true}, ui)
	testing.expect(t, r.ok && strings.contains(r.data, "warning") && !mod_should_run(mod_host.mods["pins"]))
	r = run_command(Mod_Approve{id = "pins"}, ui)
	testing.expect(t, !r.ok && strings.contains(r.error, "cannot verify"), r.error)
	testing.expect(t, tk_write(path, string(before)))
	testing.expect(t, !strings.contains(run_command(Harness_Overlay_List{}, ui).data, "pins"))
	testing.expect(t, run_command(Mod_Approve{id = "pins"}, ui).ok)
	harness_overlays_reset(dir)
	testing.expect_value(t, harness_effective_row(row).min_version, row.min_version)
}

@(private = "file")
mod_undo_writes: int

@(private = "file")
mod_test_active_pin :: proc(t: ^testing.T) -> (dir: string, row: Harness_Row) {
	dir = mod_test_setup(t, "overlay-undo")
	tk_home(t, dir)
	harness_overlays_reset(dir)
	state.settings.dial_mods = .Free
	ui := Caller{kind = .UI}
	toml := "id = \"pins\"\nversion = \"1\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"harness_overlay\"]\n"
	testing.expect(t, run_command(Mod_Propose{id = "pins", manifest_toml = toml, init_lua = "return 1"}, ui).ok)
	testing.expect(t, run_command(Mod_Approve{id = "pins"}, ui).ok)
	// A pre-existing overlay has no ledger alias to prevent Undo of the new edit.
	row, _ = harness_row("pi-subagents")
	body := `{"v":1,"overlays":[{"overlay_id":"ov1","owner_kind":"mod","mod_id":"pins","harness":"pi","row_id":"pi-subagents","status":"active","min_version":"0.95.0"}]}`
	testing.expect(t, tk_write(fmt.tprintf("%s/%s", dir, HARNESS_OVERLAYS_FILE), body))
	testing.expect_value(t, harness_effective_row(row).min_version, "0.95.0")
	return
}

@(test)
mod_disable_undo_unrelated_overlay_never_restores_revoked_owner :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	dir, row := mod_test_active_pin(t)
	defer ledger_reset()
	defer harness_overlays_reset()
	ui := Caller{kind = .UI}
	memory_write_set_fail_hook(proc(path: string) -> bool {return strings.has_suffix(path, HARNESS_OVERLAYS_FILE)})
	r := run_command(Mod_Disable{id = "pins"}, ui)
	testing.expect(t, r.ok && strings.contains(r.data, "Overlay removal not saved."))
	set := Harness_Overlay_Set{harness = .Pi, row_id = row.id, min_version = "0.96.0"}
	testing.expect(t, !run_command(set, ui).ok)
	memory_write_set_fail_hook(nil)
	testing.expect_value(t, harness_effective_row(row).min_version, row.min_version)
	r = run_command(set, ui)
	if !testing.expect(t, r.ok, r.error) do return
	u := run_command(Ledger_Undo{id = fmt.tprintf("mod:overlay:%s", json_path(r.data, "overlay_id"))}, ui)
	testing.expect(t, u.ok, u.error)
	harness_overlays_reset(dir)
	testing.expect_value(t, harness_effective_row(row).min_version, row.min_version)
	testing.expect(t, !strings.contains(run_command(Harness_Overlay_List{}, ui).data, "pins"))
}

@(test)
mod_disable_held_overlay_preserves_finalization :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	dir, row := mod_test_active_pin(t)
	defer ledger_reset()
	defer harness_overlays_reset()
	ui := Caller{kind = .UI}
	path := fmt.tprintf("%s/%s", dir, HARNESS_OVERLAYS_FILE)
	before, _ := os.read_entire_file(path, context.temp_allocator)
	r := run_command(Harness_Overlay_Set{harness = .Pi, row_id = row.id, min_version = "0.96.0"}, ui)
	if !testing.expect(t, r.ok, r.error) do return
	undo := Ledger_Undo{id = fmt.tprintf("mod:overlay:%s", json_path(r.data, "overlay_id"))}
	mod_undo_writes = 0
	ledger_write_fail_hook = proc() -> bool {mod_undo_writes += 1; return mod_undo_writes == 3}
	r = run_command(undo, ui)
	ledger_write_fail_hook = nil
	if !testing.expect(t, !r.ok && strings.contains(r.error, "finalization"), r.error) do return
	r = run_command(Mod_Disable{id = "pins"}, ui)
	testing.expect(t, r.ok && strings.contains(r.data, "Overlay removal not saved.") && !mod_should_run(mod_host.mods["pins"]), r.data)
	testing.expect_value(t, harness_effective_row(row).min_version, row.min_version)
	testing.expect(t, !run_command(Mod_Approve{id = "pins"}, ui).ok)
	after, _ := os.read_entire_file(path, context.temp_allocator)
	testing.expect_value(t, string(after), string(before))
	r = run_command(undo, ui)
	testing.expect(t, r.ok, r.error)
	testing.expect(t, run_command(Mod_Approve{id = "pins"}, ui).ok)
	testing.expect_value(t, harness_effective_row(row).min_version, row.min_version)
}
