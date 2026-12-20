package core

// Unit tests for local-only `memory_curate` command:
//   - web_may_run refuses paired browsers/remote/hub (who = .User_Here)
//   - lock/unlock preserves src: provenance, text, kind, project and enforces CAS
//   - archive/forget strictly refuse locked entries; archive omits FORGOTTEN.md; forget records it
//   - move preserves id + src:, bumps version, refuses honestly with {code:"capacity", cur, next, cap, over_by}
//     without modifying either file when over Loaded capacity, and bumps memory_sync_gen

import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:testing"
import jg "../jsonguard"

@(private = "file")
mc_test_mu: sync.Mutex

@(private = "file")
mc_test_dir :: proc(name: string) -> string {
	tmp := strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")
	if tmp == "" do tmp = "/tmp"
	d := fmt.tprintf("%s/deckhand-mc-%s-%d", tmp, name, os.get_pid())
	os.remove_all(d)
	os.make_directory_all(d)
	return strings.trim_right(d, "/")
}

@(private = "file")
mc_parse_obj :: proc(t: ^testing.T, data: string) -> (json.Object, bool) {
	v, err := jg.parse(transmute([]u8)data, .JSON, true, context.temp_allocator)
	testing.expectf(t, err == nil, "parse json failed: %v (%s)", err, data)
	if err != nil do return nil, false
	o, ok := v.(json.Object)
	testing.expect(t, ok, "expected json object")
	return o, ok
}

@(private = "file")
mc_str :: proc(o: json.Object, key: string) -> string {
	if s, ok := o[key].(json.String); ok do return string(s)
	return ""
}

@(private = "file")
mc_int :: proc(o: json.Object, key: string) -> int {
	if n, ok := o[key].(json.Integer); ok do return int(n)
	return 0
}

@(private = "file")
mc_bool :: proc(o: json.Object, key: string) -> bool {
	if b, ok := o[key].(json.Boolean); ok do return bool(b)
	return false
}

@(test)
memory_curate_web_and_remote_refused :: proc(t: ^testing.T) {
	// Command table access control: memory_curate is User_Here only; memory_list is User (Web read-only OK).
	testing.expect(t, !web_may_run("memory_curate", .User_Here), "web_may_run must refuse memory_curate")
	testing.expect(t, web_may_run("memory_list", .User), "web_may_run must allow read-only memory_list")

	sync.lock(&mw_test_mu)
	defer sync.unlock(&mw_test_mu)

	root := mc_test_dir("webrefuse")
	defer os.remove_all(root)
	notes := fmt.tprintf("%s/notes", root)
	ddir := fmt.tprintf("%s/data", root)
	os.make_directory_all(notes)
	os.make_directory_all(ddir)

	old_state := state
	old_data_env := os.get_env("DECKHAND_DATA_DIR", context.temp_allocator)
	os.set_env("DECKHAND_DATA_DIR", ddir)
	ledger_reset(ddir)
	defer {
		ledger_reset()
		state = old_state
		if old_data_env != "" do os.set_env("DECKHAND_DATA_DIR", old_data_env)
		else do os.unset_env("DECKHAND_DATA_DIR")
	}

	state = {}
	state.settings.home_dir = notes

	cmd := Memory_Curate{op = "lock", id = "mem_11111111", version = 1}
	web_caller := Caller{kind = .UI, web = true}
	hub_caller := Caller{kind = .UI, hub = true}
	ctl_caller := Caller{kind = .Control}
	script_caller := Caller{kind = .Script}

	for c in ([4]Caller{web_caller, hub_caller, ctl_caller, script_caller}) {
		r := run_command(cmd, c)
		testing.expectf(t, !r.ok, "expected non-local caller (%v) to be refused for memory_curate", c.kind)
	}
}

@(test)
memory_curate_lock_unlock_preserves_provenance_and_cas :: proc(t: ^testing.T) {
	sync.lock(&mw_test_mu)
	defer sync.unlock(&mw_test_mu)

	root := mc_test_dir("lock")
	defer os.remove_all(root)
	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	os.make_directory_all(ddir)
	os.make_directory_all(notes)

	old_state := state
	old_cooldown := memory_sync_cooldown
	old_data_env := os.get_env("DECKHAND_DATA_DIR", context.temp_allocator)
	os.set_env("DECKHAND_DATA_DIR", ddir)
	memory_sync_cooldown = 0
	memory_sync_reset()
	memory_snapshot_reset_for_test()
	ledger_reset(ddir)
	defer {
		memory_snapshot_reset_for_test()
		memory_sync_reset()
		ledger_reset()
		memory_sync_cooldown = old_cooldown
		state = old_state
		if old_data_env != "" do os.set_env("DECKHAND_DATA_DIR", old_data_env)
		else do os.unset_env("DECKHAND_DATA_DIR")
	}

	state = {}
	state.settings.home_dir = notes
	state.settings.atlas_learns = true
	state.settings.dial_atlas_memory = .Balanced

	ui := Caller{kind = .UI}
	ctl := Caller{kind = .Control}

	// Agent adds an entry with src:agent, kind:lesson, project:deckhand.
	r_add := run_command(Memory_Write{
		op      = "add",
		target  = "recall",
		kind    = "lesson",
		source  = "agent",
		project = "deckhand",
		text    = "Always verify Odin memory tracking on snapshot caches",
	}, ctl)
	testing.expectf(t, r_add.ok, "agent add failed: %s", r_add.error)
	oa, _ := mc_parse_obj(t, r_add.data)
	id := mc_str(oa, "id")
	testing.expect(t, memory_id_ok(id))

	// Lock via memory_curate: flips ONLY locked, bumps version 1 -> 2, preserves src:agent!
	r_lock := run_command(Memory_Curate{op = "lock", id = id, version = 1}, ui)
	testing.expectf(t, r_lock.ok, "lock failed: %s", r_lock.error)
	ol, _ := mc_parse_obj(t, r_lock.data)
	testing.expect_value(t, mc_int(ol, "version"), 2)
	testing.expect_value(t, mc_bool(ol, "locked"), true)

	// Verify file preserves exact src:agent, kind:lesson, project:deckhand, text!
	raw_bytes, rerr := os.read_entire_file(fmt.tprintf("%s/memory/recall/lesson.md", notes), context.temp_allocator)
	testing.expect(t, rerr == nil)
	raw_str := string(raw_bytes)
	testing.expect(t, strings.contains(raw_str, "src:agent"), fmt.tprintf("lock must preserve src:agent, got: %s", raw_str))
	testing.expect(t, strings.contains(raw_str, "kind:lesson"), raw_str)
	testing.expect(t, strings.contains(raw_str, "project:deckhand"), raw_str)
	testing.expect(t, strings.contains(raw_str, "locked"), raw_str)
	testing.expect(t, strings.contains(raw_str, "Always verify Odin memory tracking on snapshot caches"), raw_str)

	// CAS version mismatch fails cleanly.
	r_stale := run_command(Memory_Curate{op = "unlock", id = id, version = 1}, ui)
	testing.expect(t, !r_stale.ok && strings.contains(r_stale.error, "version conflict"), r_stale.error)

	// Archive and forget strictly refuse locked entries.
	r_arch_locked := run_command(Memory_Curate{op = "archive", id = id, version = 2}, ui)
	testing.expect(t, !r_arch_locked.ok && strings.contains(r_arch_locked.error, "locked"), r_arch_locked.error)
	r_fgt_locked := run_command(Memory_Curate{op = "forget", id = id, version = 2}, ui)
	testing.expect(t, !r_fgt_locked.ok && strings.contains(r_fgt_locked.error, "locked"), r_fgt_locked.error)

	// Unlock preserves src:agent and bumps version 2 -> 3.
	r_unlock := run_command(Memory_Curate{op = "unlock", id = id, version = 2}, ui)
	testing.expectf(t, r_unlock.ok, "unlock failed: %s", r_unlock.error)
	ou, _ := mc_parse_obj(t, r_unlock.data)
	testing.expect_value(t, mc_int(ou, "version"), 3)
	testing.expect_value(t, mc_bool(ou, "locked"), false)

	raw_bytes2, _ := os.read_entire_file(fmt.tprintf("%s/memory/recall/lesson.md", notes), context.temp_allocator)
	raw_str2 := string(raw_bytes2)
	testing.expect(t, strings.contains(raw_str2, "src:agent") && !strings.contains(raw_str2, " locked"), raw_str2)
}

@(test)
memory_curate_archive_vs_forget :: proc(t: ^testing.T) {
	sync.lock(&mw_test_mu)
	defer sync.unlock(&mw_test_mu)

	root := mc_test_dir("archforget")
	defer os.remove_all(root)
	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	os.make_directory_all(ddir)
	os.make_directory_all(notes)

	old_state := state
	old_cooldown := memory_sync_cooldown
	old_data_env := os.get_env("DECKHAND_DATA_DIR", context.temp_allocator)
	os.set_env("DECKHAND_DATA_DIR", ddir)
	memory_sync_cooldown = 0
	memory_sync_reset()
	memory_snapshot_reset_for_test()
	ledger_reset(ddir)
	defer {
		memory_snapshot_reset_for_test()
		memory_sync_reset()
		ledger_reset()
		memory_sync_cooldown = old_cooldown
		state = old_state
		if old_data_env != "" do os.set_env("DECKHAND_DATA_DIR", old_data_env)
		else do os.unset_env("DECKHAND_DATA_DIR")
	}

	state = {}
	state.settings.home_dir = notes
	state.settings.atlas_learns = true

	ui := Caller{kind = .UI}

	r1 := run_command(Remember{text = "Archive-only entry without forgetting", target = "user"}, ui)
	testing.expect(t, r1.ok)
	o1, _ := mc_parse_obj(t, r1.data)
	id1 := mc_str(o1, "id")

	r2 := run_command(Remember{text = "Forget-forever entry blocked later", target = "user"}, ui)
	testing.expect(t, r2.ok)
	o2, _ := mc_parse_obj(t, r2.data)
	id2 := mc_str(o2, "id")

	// Archive: moves to ARCHIVE.md, does NOT create/touch FORGOTTEN.md.
	ra := run_command(Memory_Curate{op = "archive", id = id1, version = 1}, ui)
	testing.expectf(t, ra.ok, "archive failed: %s", ra.error)
	oa, _ := mc_parse_obj(t, ra.data)
	testing.expect_value(t, mc_bool(oa, "archived"), true)
	testing.expect_value(t, mc_bool(oa, "forgotten"), false)
	testing.expect(t, !os.exists(fmt.tprintf("%s/memory/FORGOTTEN.md", notes)), "archive must NOT write FORGOTTEN.md")

	// Forget: moves to ARCHIVE.md AND writes FORGOTTEN.md.
	rf := run_command(Memory_Curate{op = "forget", id = id2, version = 1}, ui)
	testing.expectf(t, rf.ok, "forget failed: %s", rf.error)
	of, _ := mc_parse_obj(t, rf.data)
	testing.expect_value(t, mc_bool(of, "archived"), true)
	testing.expect_value(t, mc_bool(of, "forgotten"), true)
	testing.expect(t, os.exists(fmt.tprintf("%s/memory/FORGOTTEN.md", notes)), "forget must write FORGOTTEN.md")

	// Subsequent re-add of forgotten text is refused.
	r_readd := run_command(Remember{text = "Forget-forever entry blocked later", target = "user"}, ui)
	testing.expect(t, !r_readd.ok && strings.contains(r_readd.error, "FORGOTTEN.md"), r_readd.error)
}

@(test)
memory_curate_move_and_honest_capacity_refusal :: proc(t: ^testing.T) {
	sync.lock(&mw_test_mu)
	defer sync.unlock(&mw_test_mu)

	root := mc_test_dir("move")
	defer os.remove_all(root)
	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	os.make_directory_all(ddir)
	os.make_directory_all(fmt.tprintf("%s/memory/recall", notes))

	old_state := state
	old_cooldown := memory_sync_cooldown
	old_data_env := os.get_env("DECKHAND_DATA_DIR", context.temp_allocator)
	os.set_env("DECKHAND_DATA_DIR", ddir)
	memory_sync_cooldown = 0
	memory_sync_reset()
	memory_snapshot_reset_for_test()
	ledger_reset(ddir)
	defer {
		memory_snapshot_reset_for_test()
		memory_sync_reset()
		ledger_reset()
		memory_sync_cooldown = old_cooldown
		state = old_state
		if old_data_env != "" do os.set_env("DECKHAND_DATA_DIR", old_data_env)
		else do os.unset_env("DECKHAND_DATA_DIR")
	}

	state = {}
	state.settings.home_dir = notes
	state.settings.atlas_learns = true
	state.settings.dial_atlas_memory = .Balanced

	ui := Caller{kind = .UI}
	ctl := Caller{kind = .Control}

	// 1. Add agent entry in Recall, warm snapshot, then move to Loaded (user).
	r_add := run_command(Memory_Write{
		op      = "add",
		target  = "recall",
		kind    = "preference",
		source  = "agent",
		project = "deckhand",
		text    = "Prefer explicit capacity math over silent rerouting",
	}, ctl)
	testing.expectf(t, r_add.ok, "add failed: %s", r_add.error)
	oa, _ := mc_parse_obj(t, r_add.data)
	id := mc_str(oa, "id")

	// Warm snapshot
	_ = run_command(Memory_List{}, ui)
	reads_before := memory_snapshot_disk_reads_for_test()
	gen_before := state.memory_sync_gen

	r_mv := run_command(Memory_Curate{op = "move", id = id, version = 1, to = "user"}, ui)
	testing.expectf(t, r_mv.ok, "move to user failed: %s", r_mv.error)
	om, _ := mc_parse_obj(t, r_mv.data)
	testing.expect_value(t, mc_str(om, "id"), id)
	testing.expect_value(t, mc_int(om, "version"), 2)
	testing.expect_value(t, mc_str(om, "tier"), "loaded")
	testing.expect_value(t, mc_str(om, "target"), "user")
	testing.expect_value(t, mc_str(om, "file"), "memory/USER.md")
	testing.expect(t, state.memory_sync_gen > gen_before, "move must bump memory_sync_gen")

	// Snapshot write-through: memory_list sees moved entry immediately with 0 extra disk reads, and src:agent preserved!
	r_list := run_command(Memory_List{tier = "loaded"}, ui)
	testing.expect(t, r_list.ok)
	testing.expect_value(t, memory_snapshot_disk_reads_for_test(), reads_before)
	testing.expect(t, strings.contains(r_list.data, id) && strings.contains(r_list.data, `"source":"agent"`), r_list.data)

	// 2. Fill USER.md close to 1,500-char cap and verify honest capacity refusal leaves BOTH files untouched!
	user_path := fmt.tprintf("%s/memory/USER.md", notes)
	testing.expect(t, run_command(Memory_Curate{op = "move", id = id, version = 2, to = "recall"}, ui).ok)
	mem_path := fmt.tprintf("%s/memory/recall/preference.md", notes)
	filler := strings.repeat("x", 1460, context.temp_allocator)
	user_before := fmt.tprintf("- [kind:preference v:1 src:user] %s <!-- ^mem_aaaa1111 -->\n", filler)
	_ = os.write_entire_file(user_path, transmute([]u8)user_before)
	mem_before_bytes, _ := os.read_entire_file(mem_path, context.temp_allocator)
	mem_before := string(mem_before_bytes)

	r_cap := run_command(Memory_Curate{op = "move", id = id, version = 3, to = "user"}, ui)
	testing.expect(t, !r_cap.ok, "over-capacity move to USER.md must fail honestly")
	ocap, ok_cap := mc_parse_obj(t, r_cap.data)
	testing.expect(t, ok_cap)
	testing.expect_value(t, mc_str(ocap, "code"), "capacity")
	testing.expect_value(t, mc_int(ocap, "cap"), MEMORY_USER_CAP)
	testing.expect(t, mc_int(ocap, "next") > MEMORY_USER_CAP)
	testing.expect_value(t, mc_int(ocap, "over_by"), mc_int(ocap, "next") - MEMORY_USER_CAP)

	// Verify BOTH files are byte-for-byte unchanged!
	user_after_bytes, _ := os.read_entire_file(user_path, context.temp_allocator)
	mem_after_bytes, _ := os.read_entire_file(mem_path, context.temp_allocator)
	testing.expect_value(t, string(user_after_bytes), user_before)
	testing.expect_value(t, string(mem_after_bytes), mem_before)
}

@(test)
memory_curate_lock_capacity_refusal :: proc(t: ^testing.T) {
	sync.lock(&mw_test_mu)
	defer sync.unlock(&mw_test_mu)

	root := mc_test_dir("lockcap")
	defer os.remove_all(root)
	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	os.make_directory_all(ddir)
	os.make_directory_all(fmt.tprintf("%s/memory", notes))

	old_state := state
	old_cooldown := memory_sync_cooldown
	old_data_env := os.get_env("DECKHAND_DATA_DIR", context.temp_allocator)
	os.set_env("DECKHAND_DATA_DIR", ddir)
	memory_sync_cooldown = 0
	memory_sync_reset()
	memory_snapshot_reset_for_test()
	ledger_reset(ddir)
	defer {
		memory_snapshot_reset_for_test()
		memory_sync_reset()
		ledger_reset()
		memory_sync_cooldown = old_cooldown
		state = old_state
		if old_data_env != "" do os.set_env("DECKHAND_DATA_DIR", old_data_env)
		else do os.unset_env("DECKHAND_DATA_DIR")
	}

	state = {}
	state.settings.home_dir = notes
	state.settings.atlas_learns = true

	// Build a single USER.md entry whose total file length is exactly 1,495 chars (5 under 1,500 cap).
	// Locking adds " locked" (+7 chars) -> 1,502 > 1,500, so lock MUST refuse with code:"capacity".
	prefix := "- [kind:preference v:1 src:user] "
	suffix := " <!-- ^mem_bbbb1111 -->\n"
	pad_len := 1495 - len(prefix) - len(suffix)
	user_before := fmt.tprintf("%s%s%s", prefix, strings.repeat("a", pad_len, context.temp_allocator), suffix)
	testing.expect_value(t, len(user_before), 1495)

	user_path := fmt.tprintf("%s/memory/USER.md", notes)
	_ = os.write_entire_file(user_path, transmute([]u8)user_before)

	ui := Caller{kind = .UI}
	r := run_command(Memory_Curate{op = "lock", id = "mem_bbbb1111", version = 1}, ui)
	testing.expect(t, !r.ok, "locking USER.md entry over 1,500-char cap must fail honestly")
	ocap, ok_cap := mc_parse_obj(t, r.data)
	testing.expect(t, ok_cap)
	testing.expect_value(t, mc_str(ocap, "code"), "capacity")
	testing.expect_value(t, mc_int(ocap, "cur"), 1495)
	testing.expect_value(t, mc_int(ocap, "next"), 1502)
	testing.expect_value(t, mc_int(ocap, "cap"), MEMORY_USER_CAP)
	testing.expect_value(t, mc_int(ocap, "over_by"), 2)

	// File must be byte-for-byte unchanged.
	user_after_bytes, _ := os.read_entire_file(user_path, context.temp_allocator)
	testing.expect_value(t, string(user_after_bytes), user_before)
}

@(test)
memory_curate_move_undo_restores_both_files :: proc(t: ^testing.T) {
	sync.lock(&mw_test_mu)
	defer sync.unlock(&mw_test_mu)

	root := mc_test_dir("moveundo")
	defer os.remove_all(root)
	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	os.make_directory_all(ddir)
	os.make_directory_all(fmt.tprintf("%s/memory/recall", notes))

	old_state := state
	old_cooldown := memory_sync_cooldown
	old_data_env := os.get_env("DECKHAND_DATA_DIR", context.temp_allocator)
	os.set_env("DECKHAND_DATA_DIR", ddir)
	memory_sync_cooldown = 0
	memory_sync_reset()
	memory_snapshot_reset_for_test()
	ledger_reset(ddir)
	defer {
		memory_snapshot_reset_for_test()
		memory_sync_reset()
		ledger_reset()
		memory_sync_cooldown = old_cooldown
		state = old_state
		if old_data_env != "" do os.set_env("DECKHAND_DATA_DIR", old_data_env)
		else do os.unset_env("DECKHAND_DATA_DIR")
	}

	state = {}
	state.settings.home_dir = notes
	state.settings.atlas_learns = true

	ui := Caller{kind = .UI}
	ctl := Caller{kind = .Control}

	// Add entry to recall/preference.md, then move to USER.md (brand new destination).
	r_add := run_command(Memory_Write{
		op     = "add",
		target = "recall",
		kind   = "preference",
		source = "agent",
		text   = "Undo of a move must restore both source and destination files",
	}, ctl)
	testing.expectf(t, r_add.ok, "add failed: %s", r_add.error)
	oa, _ := mc_parse_obj(t, r_add.data)
	id := mc_str(oa, "id")

	r_mv := run_command(Memory_Curate{op = "move", id = id, version = 1, to = "user"}, ui)
	testing.expectf(t, r_mv.ok, "move failed: %s", r_mv.error)
	om, _ := mc_parse_obj(t, r_mv.data)
	cid := u64(mc_int(om, "change_id"))
	testing.expect(t, cid > 0, "move must return ledger change_id")

	// Undo the move via ledger_undo{change_id = cid}: MUST restore BOTH USER.md and recall/preference.md!
	ru := run_command(Ledger_Undo{change_id = cid}, ui)
	testing.expectf(t, ru.ok, "ledger_undo move failed: %s", ru.error)
	ou, _ := mc_parse_obj(t, ru.data)
	testing.expect_value(t, mc_int(ou, "undone"), 2)

	mem_bytes, _ := os.read_entire_file(fmt.tprintf("%s/memory/USER.md", notes), context.temp_allocator)
	rec_bytes, _ := os.read_entire_file(fmt.tprintf("%s/memory/recall/preference.md", notes), context.temp_allocator)
	testing.expect(t, !strings.contains(string(mem_bytes), id), fmt.tprintf("entry should be removed from USER.md after undo, got: %s", string(mem_bytes)))
	testing.expect(t, strings.contains(string(rec_bytes), id), fmt.tprintf("entry should be restored to recall/preference.md after undo, got: %s", string(rec_bytes)))

	// memory_list immediately reflects the undone state (back in recall, absent from loaded).
	r_loaded := run_command(Memory_List{tier = "loaded"}, ui)
	testing.expect(t, r_loaded.ok && !strings.contains(r_loaded.data, id), r_loaded.data)
	r_recall := run_command(Memory_List{tier = "recall"}, ui)
	testing.expect(t, r_recall.ok && strings.contains(r_recall.data, id), r_recall.data)

	// Round 2 P1: Move again, then land a subsequent write on recall/preference.md so the linked
	// half of the move is superseded. ledger_undo MUST refuse cleanly and leave the entry intact in USER.md!
	r_mv2 := run_command(Memory_Curate{op = "move", id = id, version = 1, to = "user"}, ui)
	testing.expectf(t, r_mv2.ok, "second move failed: %s", r_mv2.error)
	om2, _ := mc_parse_obj(t, r_mv2.data)
	cid2 := u64(mc_int(om2, "change_id"))
	testing.expect(t, cid2 > 0, "second move must return change_id")

	r_intervening := run_command(Memory_Write{
		op     = "add",
		target = "recall",
		kind   = "preference",
		source = "agent",
		text   = "Intervening write on source file supersedes linked move undo",
	}, ctl)
	testing.expectf(t, r_intervening.ok, "intervening add failed: %s", r_intervening.error)

	ru2 := run_command(Ledger_Undo{change_id = cid2}, ui)
	testing.expect(t, !ru2.ok, "paired undo must refuse when linked file changed after move")
	testing.expect(t, strings.contains(ru2.error, "superseded"), fmt.tprintf("expected superseded error, got: %s", ru2.error))
	mem_after, _ := os.read_entire_file(fmt.tprintf("%s/memory/USER.md", notes), context.temp_allocator)
	testing.expect(t, strings.contains(string(mem_after), id), "entry must remain intact in USER.md when paired undo is refused")

	// Round 2 P2: Unlocking a locked entry in an already over-cap USER.md MUST succeed because it shrinks the file.
	user_path := fmt.tprintf("%s/memory/USER.md", notes)
	pad_txt := strings.repeat("x", 1480, context.temp_allocator)
	overcap_content := fmt.tprintf("- [kind:preference v:1 src:user locked] %s <!-- ^mem_aaaa2222 -->\n", pad_txt)
	_ = os.write_entire_file(user_path, transmute([]u8)overcap_content)
	memory_snapshot_invalidate()
	r_unlock := run_command(Memory_Curate{op = "unlock", id = "mem_aaaa2222", version = 1}, ui)
	testing.expectf(t, r_unlock.ok, "unlock on already over-cap USER.md must succeed, got: %s", r_unlock.error)
}

when TEST_HOOKS {
// A queued remote caller stays remote even if a local window has taken over;
// conversely a remote link attached since enqueue also precludes a local UI.
@(test)
memory_local_user_authority :: proc(t: ^testing.T) {
	l: Window_Link
	old := window_link_swap_for_test(&l)
	defer window_link_swap_for_test(old)
	mutants: [2]int
	for bits in 0 ..< 16 {
		l.hub, l.web = bits & 4 != 0, bits & 8 != 0
		for kind in Caller_Kind {
			c := Caller{kind = kind, hub = bits & 1 != 0, web = bits & 2 != 0}
			want := kind == .Internal || kind == .UI && bits == 0
			got := memory_is_local_user(c)
			testing.expectf(t, got == want, "%v flags %d", kind, bits)
			if kind == .UI && !got {
				if !caller_from_web(c) do mutants[0] += 1 // dropped the hub guard
				if !caller_from_hub(c) do mutants[1] += 1 // dropped the web guard
			}
		}
	}
	testing.expect_value(t, mutants, [2]int{3, 3})
}
} // when TEST_HOOKS
