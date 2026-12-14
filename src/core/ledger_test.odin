package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:mem"
import "core:mem/virtual"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:thread"
import "core:time"
import jg "../jsonguard"

// ---- shared LIFO fixtures & structural check helpers ----

@(private = "file")
lt_fail_at, lt_sync_count, lt_skill_writes: int

@(private = "file")
lt_edit_at_marker: string

@(private = "file")
lt_skill_committing, lt_check_start, lt_check_ready: sync.Sema

@(private = "file")
lt_fail_write :: proc() -> bool {
	lt_fail_at -= 1
	return lt_fail_at == 0
}

@(private = "file")
lt_edit_during_undo :: proc() -> bool {
	if lt_fail_write() do _ = tk_write(lt_edit_at_marker, "intervening")
	return false
}

@(private = "file")
lt_read :: proc(path: string) -> string {
	b, err := os.read_entire_file(path, context.temp_allocator)
	return err == nil ? string(b) : ""
}

@(private = "file")
lt_symlink :: proc(t: ^testing.T, target, link: string, loc := #caller_location) {
	testing.expect(t, posix.symlink(strings.clone_to_cstring(target, context.temp_allocator), strings.clone_to_cstring(link, context.temp_allocator)) == .OK, loc = loc)
}

@(private = "file")
lt_reset_hooks :: proc() {
	memory_write_set_fail_hook(nil)
	ledger_write_fail_hook = nil
	ledger_sync_fail_hook = nil
	lt_edit_at_marker = ""
	lt_fail_at = 0
	lt_sync_count = 0
	lt_skill_writes = 0
}

// Composable LIFO fixture: tk_dir runs last (removing temp dir), state/home_root restore
// before that, and hook/memory_sync/ledger resets run first. Safe under testing.fail_now.
@(private = "file")
lt_home :: proc(t: ^testing.T, tag: string, set_home := false, reset_state := false) -> string {
	context.allocator = runtime.heap_allocator()
	dir := tk_dir(t, fmt.tprintf("dh-ledger-%s", tag))
	if set_home do tk_home(t, dir)
	if reset_state {
		testing.cleanup(t, proc(_: rawptr) {
			if a := state.notices.items.allocator; a.procedure != nil {
				context.allocator = a
				for &n in state.notices.items do notice_free(&n)
				delete(state.notices.items)
				state.notices.items = nil
			}
			context.allocator = runtime.heap_allocator()
			inbox_drain()
			state = State{}
			core_detach_window()
		}, nil)
		inbox_drain()
		state = State{}
		core_detach_window()
	} else {
		prev_paused := new_clone(state.settings.learning_paused, runtime.heap_allocator())
		testing.cleanup(t, proc(p: rawptr) {
			if a := state.notices.items.allocator; a.procedure != nil {
				context.allocator = a
				for &n in state.notices.items do notice_free(&n)
				delete(state.notices.items)
				state.notices.items = nil
			}
			state.settings.learning_paused = (^bool)(p)^
			free(p, runtime.heap_allocator())
		}, prev_paused)
	}
	testing.cleanup(t, proc(_: rawptr) {
		context.allocator = runtime.heap_allocator()
		lt_reset_hooks()
		memory_sync_reset()
		ledger_reset()
	}, nil)
	ledger_reset(dir)
	return dir
}

@(private = "file")
lt_sub :: proc(root, name: string, set_home := false) -> string {
	sub := fmt.tprintf("%s/%s", root, name)
	_ = os.make_directory_all(sub, {.Read_User, .Write_User, .Execute_User})
	lt_reset_hooks()
	if set_home do home_root = sub
	ledger_reset(sub)
	return sub
}

@(private = "file")
lt_ir_env :: proc(t: ^testing.T, label: string) -> IR_Env {
	context.allocator = tk_atlas_lock(t)
	env := ir_env_begin(t, label)
	testing.cleanup(t, proc(_: rawptr) {
		context.allocator = runtime.heap_allocator()
		lt_reset_hooks()
		skills_snapshot_reset_for_test()
	}, nil)
	return env
}

// Pure read-only structural check over both live store and readable on-disk ledger.json.
@(private = "file")
lt_check :: proc(t: ^testing.T, loc := #caller_location) {
	testing.expect_value(t, ledger_store_check(), "", loc = loc)
	path := ledger_file_path()
	if path == "" || !os.exists(path) || memory_is_symlink_path(path) do return
	scratch: virtual.Arena
	_ = virtual.arena_init_growing(&scratch)
	defer virtual.arena_destroy(&scratch)
	sa := virtual.arena_allocator(&scratch)
	saved := context.temp_allocator
	context.temp_allocator = sa
	defer context.temp_allocator = saved
	if b, err := os.read_entire_file(path, sa); err == nil {
		if d, valid, _ := ledger_parse(string(b), sa); valid {
			testing.expect_value(t, ledger_data_check(&d), "", loc = loc)
		}
	}
}

@(private = "file")
lt_bak :: proc(dir, name: string) -> string { return fmt.tprintf("%s/%s/%s", dir, LEDGER_BACKUPS_DIR, name) }

@(private = "file")
lt_bak_count :: proc(dir: string) -> int {
	entries, err := os.read_all_directory_by_path(fmt.tprintf("%s/%s", dir, LEDGER_BACKUPS_DIR), context.temp_allocator)
	if err != nil do return 0
	n := 0
	for e in entries do if strings.has_suffix(e.name, ".bak") do n += 1
	return n
}

@(private = "file")
lt_v1 :: proc(body: string) -> string {
	at := strings.index(body, `,"undo_v1":`)
	return at < 0 ? body : fmt.tprintf("%s}", body[:at])
}

@(private = "file")
lt_rec :: proc(
	t: ^testing.T,
	id: string,
	kind: Ledger_Kind,
	path, body: string,
	who := "user",
	why := "",
	diff := "",
	status := Ledger_Status.Active,
	action := Ledger_Action.Recorded,
	loc := #caller_location,
) -> Ledger_Entry {
	testing.expect(t, tk_write(path, body), loc = loc)
	e, ok, err := ledger_record_internal(id, kind, path, who, why, diff, status = status, action = action)
	testing.expectf(t, ok, "record %s: %s", id, err, loc = loc)
	return e
}

@(private = "file")
lt_group :: proc(t: ^testing.T, dir, tag: string, count: int, loc := #caller_location) -> []Ledger_Entry {
	items := make([]Ledger_Record_Item, count, context.temp_allocator)
	for &item, i in items {
		id := fmt.tprintf("%s-%d", tag, i)
		item = {id = id, kind = .Prompt, path = fmt.tprintf("%s/%s", dir, id), link_group = true}
		testing.expect(t, tk_write(item.path, "before"), loc = loc)
	}
	_, ok, err := ledger_record_batch_internal(items)
	testing.expect(t, ok, err, loc = loc)
	for item in items do testing.expect(t, tk_write(item.path, "after"), loc = loc)
	entries, saved, why := ledger_record_batch_internal(items)
	testing.expect(t, saved, why, loc = loc)
	lt_check(t, loc)
	return entries
}

@(private = "file")
lt_parse_disk :: proc(t: ^testing.T, strip_v1 := false, loc := #caller_location) -> (Ledger_Data, bool) {
	body := lt_read(ledger_file_path())
	if strip_v1 do body = lt_v1(body)
	d, ok, why := ledger_parse(body, context.temp_allocator)
	testing.expect(t, ok, why, loc = loc)
	return d, ok
}

@(private = "file")
lt_save_reload :: proc(t: ^testing.T, dir, body: string, loc := #caller_location) {
	testing.expect(t, tk_write(ledger_file_path(), body), loc = loc)
	ledger_reset(dir)
}

@(private = "file")
lt_pad_changes :: proc(d: ^Ledger_Data, target := LEDGER_MAX_CHANGES, entry_id := "gone") {
	for len(d.changes) < target {
		d.next_change_id += 1
		append(&d.changes, Ledger_Change{entry_id = entry_id, change_id = d.next_change_id, kind = .Prompt})
	}
}

@(private = "file")
lt_expect_files :: proc(t: ^testing.T, entries: []Ledger_Entry, want: string, loc := #caller_location) {
	for e in entries do testing.expect_value(t, lt_read(e.path), want, loc = loc)
}

@(private = "file")
lt_expect_baks :: proc(t: ^testing.T, dir: string, entries: []Ledger_Entry, loc := #caller_location) {
	for e in entries {
		for name in ([2]string{e.prev_snapshot_path, e.snapshot_path}) {
			testing.expect(t, os.exists(lt_bak(dir, name)), "both snapshots retained", loc = loc)
		}
	}
}

@(private = "file")
lt_policy_set :: proc(t: ^testing.T, id: string, threshold := 3, why := "", loc := #caller_location) {
	_, err := policy_set_internal(id, POLICY_KIND_ERROR_STREAK, true, threshold, 3, "", "pi", "", why, "user")
	testing.expect(t, err == "", err, loc = loc)
}

@(private = "file")
lt_skill_md :: proc(name, status: string, ver := 1, extra := "") -> string {
	return fmt.tprintf("---\nname: %s\ndescription: test\nversion: %d\nstatus: %s\ncreated_by: user\n%s---\n\n# Test\n", name, ver, status, extra)
}

// Builds a padded legacy v1 ledger JSON to exercise exact 24,512-item shape boundaries.
@(private = "file")
lt_shape_fixture :: proc(
	base_legacy: string,
	next_cid, n_pad_entries, n_pad_changes, n_linked, cid_base: int,
	pad_hash, pad_why: string,
) -> string {
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"v":1,"next_change_id":%d,"entries":[`, next_cid)
	has_base := base_legacy != ""
	at := has_base ? strings.index(base_legacy, `],"changes":[`) : -1
	if has_base do strings.write_string(&b, base_legacy[strings.index(base_legacy, `[{`) + 1:at])
	for i in 0 ..< n_pad_entries {
		if has_base || i > 0 do strings.write_byte(&b, ',')
		idx := has_base ? i : i + 1
		fmt.sbprintf(&b, `{{"id":"pad%d","kind":"prompt","path":"/unused%d","hash":"%s","status":"out_of_band","who":"user","why":"%s","diff_summary":"","prev_hash":"","prev_snapshot_path":"","snapshot_path":"a.bak","last_oob":"missing","pre_oob_status":"pending","ts":0,"change_id":%d}}`, idx, idx, pad_hash, pad_why, cid_base + i)
	}
	if has_base do strings.write_string(&b, base_legacy[at:len(base_legacy) - 2])
	else do strings.write_string(&b, `],"changes":[`)
	for i in 0 ..< n_pad_changes {
		if has_base || i > 0 do strings.write_byte(&b, ',')
		idx := has_base ? i : i + 1
		fmt.sbprintf(&b, `{{"change_id":%d,"entry_id":"pad%d","kind":"prompt","action":"recorded","who":"user","why":"","diff_summary":"","ts":0,"undoable":false`, cid_base + i, idx)
		if i < n_linked do fmt.sbprintf(&b, `,"linked_change_id":%d`, cid_base + (i ~ 1))
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, "]}")
	return strings.to_string(b)
}

// ---- 1. Structural invariant negative matrix & #585 cold singleton proof ----

@(test)
ledger_structural_invariant_and_patch_cold_proof :: proc(t: ^testing.T) {
	dir := lt_home(t, "invariant")
	f := fmt.tprintf("%s/SKILL.md", dir)
	e1 := lt_rec(t, "skill:demo", .Skill, f, "v1\n", why = "v1")
	e2 := lt_rec(t, "skill:demo", .Skill, f, "v2\n", why = "v2")
	lt_check(t)

	Fault :: enum {
		Dup_Entry_Id, Entry_Cid_Exceeds, Change_Cid_Exceeds, Released_Retained,
		Dup_Group_Id, Dup_Member_Cid, Inflight_Public_Handle, Available_Snap_Mismatch,
		Identity_Mismatch, Held_Bad_Actor, Denied_Blocked, Bad_Backup_Name,
	}
	caught: bit_set[Fault]
	for fault in Fault {
		d, ok := lt_parse_disk(t)
		if !ok do return
		testing.expect_value(t, ledger_data_check(&d), "")
		switch fault {
		case .Dup_Entry_Id:            append(&d.entries, d.entries[0])
		case .Entry_Cid_Exceeds:       d.entries[0].change_id = d.next_change_id + 1
		case .Change_Cid_Exceeds:      d.changes[0].change_id = d.next_change_id + 1
		case .Released_Retained:       d.groups[0].phase = .Released
		case .Dup_Group_Id:            append(&d.groups, d.groups[0])
		case .Dup_Member_Cid:          g2 := d.groups[0]; g2.identity = e1.hash; append(&d.groups, g2)
		case .Inflight_Public_Handle:  d.groups[0].phase = .Restoring
		case .Available_Snap_Mismatch: d.entries[0].snapshot_path = "1-deadbeef.bak"
		case .Identity_Mismatch:       d.groups[0].identity = e1.hash
		case .Held_Bad_Actor:          d.groups[0].phase = .Held; d.groups[0].actor = "rogue"; d.groups[0].completed = 10; d.entries[0].snapshot_path, d.entries[0].prev_snapshot_path = "", ""
		case .Denied_Blocked:          d.groups[0].phase = .Denied; d.groups[0].blocked = true
		case .Bad_Backup_Name:         d.entries[0].prev_snapshot_path = "../escape.bak"
		}
		if ledger_data_check(&d) != "" do caught += {fault}
	}
	testing.expect_value(t, caught, bit_set[Fault]{
		.Dup_Entry_Id, .Entry_Cid_Exceeds, .Change_Cid_Exceeds, .Released_Retained,
		.Dup_Group_Id, .Dup_Member_Cid, .Inflight_Public_Handle, .Available_Snap_Mismatch,
		.Identity_Mismatch, .Held_Bad_Actor, .Denied_Blocked, .Bad_Backup_Name,
	})

	// #585 cold singleton proof helpers: ordinary .Replace is not a Skill_Patch proof;
	// explicit .Skill_Patch / .Skill_Patch_Carry singletons prove cold identity, while legacy/corrupt return empty.
	Patch_Hit :: enum {Plain_Refused, Patch_Ok, Carry_Ok, Legacy_Refused, Corrupt_Refused}
	phit: bit_set[Patch_Hit]
	cold := ledger_patch_disk()
	if _, id_plain := ledger_patch_identity(&cold, e2.change_id); id_plain == "" do phit += {.Plain_Refused}
	for op in ([2]Ledger_Operation{.Skill_Patch, .Skill_Patch_Carry}) {
		sub := lt_sub(dir, op == .Skill_Patch ? "patch" : "carry")
		sf := fmt.tprintf("%s/SKILL.md", sub)
		testing.expect(t, tk_write(sf, "before\n"))
		cid, perr := ledger_commit_files([]Ledger_File_Edit{{
			root = sub, exists = true, before = "before\n", after = "after\n",
			baseline_why = "initial pre-write snapshot",
			item = {id = "skill:patchme", kind = .Skill, path = sf, who = "atlas", why = "patch", diff_summary = "summary", skill_patch = op},
		}})
		testing.expect(t, cid > 0 && perr == "" && lt_read(sf) == "after\n", perr)
		lt_check(t)
		disk := ledger_patch_disk()
		if pe, pid := ledger_patch_identity(&disk, cid); pe.id == "skill:patchme" && len(pid) == 64 {
			phit += op == .Skill_Patch ? {.Patch_Ok} : {.Carry_Ok}
		}
		lt_save_reload(t, sub, lt_v1(lt_read(ledger_file_path())))
		legacy := ledger_patch_disk()
		if _, pid_leg := ledger_patch_identity(&legacy, cid); pid_leg == "" do phit += {.Legacy_Refused}
		lt_save_reload(t, sub, "{broken")
		if len(ledger_patch_disk().entries) == 0 do phit += {.Corrupt_Refused}
	}
	testing.expect_value(t, phit, bit_set[Patch_Hit]{.Plain_Refused, .Patch_Ok, .Carry_Ok, .Legacy_Refused, .Corrupt_Refused})
}

// ---- 2. Persistence, corrupt recovery, parser guards & backup GC ----

@(test)
ledger_persistence_recovery_and_backup_gc :: proc(t: ^testing.T) {
	dir := lt_home(t, "persist")
	target := fmt.tprintf("%s/note.md", dir)
	e1 := lt_rec(t, "memory:note.md", .Memory, target, "hello ledger v1\n", who = "atlas", why = "initial note", diff = "added note")
	testing.expect(t, len(e1.hash) == 64 && e1.status == .Active && e1.prev_hash == "" && e1.snapshot_path != "" && ledger_backup_name_ok(e1.snapshot_path) && !strings.contains(e1.snapshot_path, "/"))
	lt_check(t)

	// 0600 permissions on ledger.json and backup file.
	lpath, bak1 := ledger_file_path(), lt_bak(dir, e1.snapshot_path)
	for p in ([2]string{lpath, bak1}) {
		st: posix.stat_t
		testing.expect(t, posix.lstat(strings.clone_to_cstring(p, context.temp_allocator), &st) == .OK && posix.S_ISREG(st.st_mode), p)
		testing.expect_value(t, st.st_mode & (posix.S_IRWXG | posix.S_IRWXO), posix.mode_t{})
	}

	// v1 -> v2 chain preserved; cold reload + local UI vs Control visibility of prev_snapshot_path.
	e2 := lt_rec(t, "memory:note.md", .Memory, target, "hello ledger v2\n", why = "updated", diff = "v1 -> v2")
	bak2 := lt_bak(dir, e2.snapshot_path)
	testing.expect(t, e2.hash != e1.hash && e2.prev_hash == e1.hash && e2.prev_snapshot_path == e1.snapshot_path && os.exists(bak1) && os.exists(bak2))
	ledger_reset(dir)
	r_ui := run_command(Ledger_List{}, {kind = .UI})
	testing.expect(t, r_ui.ok && strings.contains(r_ui.data, `"rejected":false`) && strings.contains(r_ui.data, e2.hash) && strings.contains(r_ui.data, `"undoable":true`) && strings.contains(r_ui.data, `"prev_snapshot_path"`), r_ui.data)
	r_ctl := run_command(Ledger_List{}, {kind = .Control})
	testing.expect(t, r_ctl.ok && !strings.contains(r_ctl.data, `"prev_snapshot_path"`))
	lt_check(t)

	// Corrupt ledger files & symlinked ledger.json preserve evidence, block mutations, and auto-recover.
	good := lt_read(lpath)
	for bad in ([2]string{"{not valid json!!!", `{"v":99}`}) {
		lt_save_reload(t, dir, bad)
		rej := run_command(Ledger_List{}, {kind = .UI})
		testing.expect(t, rej.ok && strings.contains(rej.data, `"rejected":true`) && strings.contains(rej.data, `"reject_reason"`))
		lt_check(t)
		rec := run_command(Ledger_Record{id = "memory:fresh", kind = .Memory, path = target}, {kind = .UI})
		chk := run_command(Ledger_Check{}, {kind = .Control})
		tracked, clean, _ := ledger_entry_verify("memory:note.md", target)
		testing.expect(t, !rec.ok && !chk.ok && tracked && !clean && lt_read(lpath) == bad)
		testing.expect(t, tk_write(lpath, good))
		retry := run_command(Ledger_List{}, {kind = .UI})
		testing.expect(t, retry.ok && strings.contains(retry.data, `"undoable":true`) && !strings.contains(retry.data, `"reject_reason"`))
	}
	real_target := fmt.tprintf("%s/real.json", dir)
	testing.expect(t, tk_write(real_target, "keep me intact"))
	os.remove(lpath)
	lt_symlink(t, real_target, lpath)
	ledger_reset(dir)
	r_sym := run_command(Ledger_List{}, {kind = .UI})
	testing.expect(t, r_sym.ok && strings.contains(r_sym.data, `"reject_reason":"symlink refused"`) && memory_is_symlink_path(lpath) && lt_read(real_target) == "keep me intact")
	lt_check(t)
	os.remove(lpath)
	lt_save_reload(t, dir, good)

	// v3 drops bak1; switching same ID from file to directory clears snapshots, unlinks bak2/bak3, sets undoable=false.
	e3 := lt_rec(t, "memory:note.md", .Memory, target, "hello ledger v3\n", why = "v3")
	bak3 := lt_bak(dir, e3.snapshot_path)
	testing.expect(t, !os.exists(bak1) && os.exists(bak2) && os.exists(bak3))
	d_item := fmt.tprintf("%s/item_dir", dir)
	testing.expect(t, tk_write(fmt.tprintf("%s/init.lua", d_item), "return {}\n"))
	ed, okd, errd := ledger_record_internal("memory:note.md", .Mod, d_item, "user", "switch to dir", "")
	testing.expectf(t, okd && ed.snapshot_path == "" && ed.prev_snapshot_path == "" && !os.exists(bak2) && !os.exists(bak3), "dir switch: %s", errd)
	testing.expect(t, strings.contains(run_command(Ledger_List{kind = "mod", limit = 1}, {kind = .UI}).data, `"undoable":false`))
	lt_check(t)

	// Failed save cleans up orphan backup & rolls back memory; worst-case escaped fields round-trip.
	sub := lt_sub(dir, "orphan")
	of := fmt.tprintf("%s/note.md", sub)
	testing.expect(t, tk_write(of, "some content\n"))
	ledger_write_fail_hook = proc() -> bool { return true }
	_, ok_fail, save_err := ledger_record_internal("memory:fail", .Memory, of, "user", "should fail", "")
	ledger_write_fail_hook = nil
	testing.expect(t, !ok_fail && strings.contains(save_err, "injected write failure") && lt_bak_count(sub) == 0 && !strings.contains(run_command(Ledger_List{}, {kind = .UI}).data, "memory:fail"))
	_ = lt_rec(t, "memory:max", .Memory, of, "some content\n", why = strings.repeat(`"x\n`, LEDGER_WHY_MAX / 4, context.temp_allocator), diff = strings.repeat(`"y\t`, LEDGER_CHANGE_DIFF_MAX / 4, context.temp_allocator))
	ledger_reset(sub)
	testing.expect(t, strings.contains(run_command(Ledger_List{}, {kind = .UI}).data, "memory:max"))
	lt_check(t)

	// Parser negative table: malformed entry, traversal backup names, bad hex & invalid pre_oob_status.
	H := "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
	for raw in ([5]string{
		fmt.tprintf(`{{"v":1,"next_change_id":1,"entries":[{{"id":"mod:ok","kind":"mod","path":"/tmp/a","hash":"%s","status":"active","who":"user","why":"ok","diff_summary":"","prev_hash":"","prev_snapshot_path":"","ts":1,"change_id":1}},{{"id":"mod:bad","kind":"bogus"}}],"changes":[]}}`, H),
		fmt.tprintf(`{{"v":1,"next_change_id":1,"entries":[{{"id":"mod:ok","kind":"mod","path":"/tmp/a","hash":"%s","status":"active","who":"user","why":"ok","diff_summary":"","prev_hash":"","prev_snapshot_path":"../etc/passwd","ts":1,"change_id":1}}],"changes":[]}}`, H),
		fmt.tprintf(`{{"v":1,"next_change_id":1,"entries":[{{"id":"mod:ok","kind":"mod","path":"/tmp/a","hash":"%s","status":"active","who":"user","why":"ok","diff_summary":"","prev_hash":"","prev_snapshot_path":"","snapshot_path":"sub/a.bak","ts":1,"change_id":1}}],"changes":[]}}`, H),
		fmt.tprintf(`{{"v":1,"next_change_id":1,"entries":[{{"id":"mod:ok","kind":"mod","path":"/tmp/a","hash":"not-hex","status":"active","who":"user","why":"ok","diff_summary":"","prev_hash":"","prev_snapshot_path":"","ts":1,"change_id":1}}],"changes":[]}}`, H),
		fmt.tprintf(`{{"v":1,"next_change_id":1,"entries":[{{"id":"mod:ok","kind":"mod","path":"/tmp/a","hash":"%s","status":"out_of_band","who":"user","why":"ok","diff_summary":"","prev_hash":"","prev_snapshot_path":"","pre_oob_status":"out_of_band","ts":1,"change_id":1}}],"changes":[]}}`, H),
	}) {
		_, parsed, _ := ledger_parse(raw, context.temp_allocator)
		testing.expect(t, !parsed, raw)
	}
}

// ---- 3. Hashing domain separation, tree security & streaming/dir memory bounds ----

@(test)
ledger_hashing_domain_security_and_memory_bounds :: proc(t: ^testing.T) {
	dir := lt_home(t, "hash-sec")

	// Domain separation & length-prefix disambiguation.
	empty_file, empty_dir := fmt.tprintf("%s/empty.txt", dir), fmt.tprintf("%s/empty_dir", dir)
	testing.expect(t, tk_write(empty_file, ""))
	_ = os.make_directory_all(empty_dir, {.Read_User, .Write_User, .Execute_User})
	hf, is_df, okf, _ := ledger_hash_path(empty_file)
	hd, is_dd, okd, _ := ledger_hash_path(empty_dir)
	testing.expect(t, okf && !is_df && okd && is_dd && hf != hd)

	amb1, amb2 := fmt.tprintf("%s/amb1", dir), fmt.tprintf("%s/amb2", dir)
	testing.expect(t, tk_write(fmt.tprintf("%s/a", amb1), "") && tk_write(fmt.tprintf("%s/b", amb1), ""))
	_ = os.make_directory_all(amb2, {.Read_User, .Write_User, .Execute_User})
	testing.expect(t, os.write_entire_file(fmt.tprintf("%s/a", amb2), []u8{0, 'b', 0}) == nil)
	ha1, _, oka1, _ := ledger_hash_path(amb1)
	ha2, _, oka2, _ := ledger_hash_path(amb2)
	testing.expect(t, oka1 && oka2 && ha1 != ha2)

	// Empty subdir add/remove & chmod +x alter dir digest; directory records with empty snapshot_path.
	d1 := fmt.tprintf("%s/mod1", dir)
	f_lua := fmt.tprintf("%s/sub/b.lua", d1)
	testing.expect(t, tk_write(f_lua, "return 2\n"))
	h_base, _, ok_base, _ := ledger_hash_path(d1)
	empty_sub := fmt.tprintf("%s/empty_sub", d1)
	_ = os.make_directory_all(empty_sub, {.Read_User, .Write_User, .Execute_User})
	h_empty, _, ok_empty, _ := ledger_hash_path(d1)
	os.remove(empty_sub)
	h_back, _, _, _ := ledger_hash_path(d1)
	testing.expect(t, ok_base && ok_empty && h_empty != h_base && h_back == h_base)

	cf := strings.clone_to_cstring(f_lua, context.temp_allocator)
	testing.expect(t, posix.chmod(cf, {.IRUSR, .IWUSR, .IXUSR}) == .OK)
	h_exec, _, ok_exec, _ := ledger_hash_path(d1)
	testing.expect(t, ok_exec && h_exec != h_base)
	_ = posix.chmod(cf, {.IRUSR, .IWUSR})
	ed, okd_rec, errd := ledger_record_internal("mod:demo", .Mod, d1, "user", "install mod", "")
	testing.expectf(t, okd_rec && ed.snapshot_path == "" && ed.prev_snapshot_path == "", "record dir: %s", errd)

	// Tree refusal matrix: credential descendant, symlink, FIFO, and parent-dir symlink swap.
	cred_dir := fmt.tprintf("%s/mod_cred", dir)
	testing.expect(t, tk_write(fmt.tprintf("%s/sub/.envrc", cred_dir), "export SECRET=1\n"))
	_, _, ok_cred, why_cred := ledger_hash_path(cred_dir)
	testing.expect(t, !ok_cred && (strings.contains(why_cred, "credential") || strings.contains(why_cred, "secret")), why_cred)

	outside, sym := fmt.tprintf("%s/outside.txt", dir), fmt.tprintf("%s/sub/link.lua", d1)
	testing.expect(t, tk_write(outside, "secret"))
	lt_symlink(t, outside, sym)
	_, _, ok_sym, why_sym := ledger_hash_path(d1)
	testing.expect(t, !ok_sym && strings.contains(why_sym, "symlink"), why_sym)
	os.remove(sym)

	fifo := fmt.tprintf("%s/sub/pipe", d1)
	testing.expect(t, posix.mkfifo(strings.clone_to_cstring(fifo, context.temp_allocator), {.IRUSR, .IWUSR}) == .OK)
	_, _, ok_fifo, why_fifo := ledger_hash_path(d1)
	testing.expect(t, !ok_fifo && strings.contains(why_fifo, "non-regular"), why_fifo)
	os.remove(fifo)

	parent_real, parent_evil := fmt.tprintf("%s/parent_real", dir), fmt.tprintf("%s/parent_evil", dir)
	tracked, evil := fmt.tprintf("%s/tracked.md", parent_real), fmt.tprintf("%s/tracked.md", parent_evil)
	testing.expect(t, tk_write(evil, "authentic\n"))
	_ = lt_rec(t, "memory:parent_swap", .Memory, tracked, "authentic\n", why = "track")
	os.remove_all(parent_real)
	lt_symlink(t, parent_evil, parent_real)
	chk_swap := run_command(Ledger_Check{id = "memory:parent_swap"}, {kind = .Control})
	testing.expectf(t, chk_swap.ok && strings.contains(chk_swap.data, `"ok":false`), chk_swap.data)
	lt_check(t)

	// Bounded temp-allocator usage: 2 MiB streaming file (<256 KiB) & 100-file dir (<64 KiB).
	big := fmt.tprintf("%s/big.bin", dir)
	payload := make([]u8, 2 * 1024 * 1024, runtime.heap_allocator())
	defer delete(payload, runtime.heap_allocator())
	for &b, idx in payload do b = u8(idx % 251)
	testing.expect(t, os.write_entire_file(big, payload) == nil)
	many := fmt.tprintf("%s/many", dir)
	for i in 0 ..< 100 do testing.expect(t, tk_write(fmt.tprintf("%s/file_%03d.txt", many, i), "small file content\n"))
	for c in ([2]struct{path: string, expect_dir: bool, cap: i64}{{big, false, 256 * 1024}, {many, true, 64 * 1024}}) {
		track: mem.Tracking_Allocator
		mem.tracking_allocator_init(&track, runtime.heap_allocator())
		defer mem.tracking_allocator_destroy(&track)
		saved := context.temp_allocator
		context.temp_allocator = mem.tracking_allocator(&track)
		_, is_dir, ok_h, why_h := ledger_hash_path(c.path, context.temp_allocator, expect_canon = c.path)
		context.temp_allocator = saved
		testing.expectf(t, ok_h && is_dir == c.expect_dir && track.peak_memory_allocated < c.cap, "%s ok=%v peak=%d (%s)", c.path, ok_h, track.peak_memory_allocated, why_h)
	}
}

// ---- 4. OOB redaction, dedup, zero-UAF check & Active/Pending pre_oob_status restore ----

@(test)
ledger_oob_redaction_dedup_and_reconcile :: proc(t: ^testing.T) {
	dir := lt_home(t, "oob")
	f1, f2 := fmt.tprintf("%s/skill.md", dir), fmt.tprintf("%s/prompt.md", dir)
	testing.expect(t, tk_write(f1, "# skill v1\n") && tk_write(f2, "# prompt v1\n"))

	rec1 := run_command(Ledger_Record{
		id = "skill:demo", kind = .Skill, path = f1, who_actor = "user",
		why = "contact alice@example.com with sk-ant-api03-1234567890abcdef1234567890abcdef",
		diff_summary = "+ token=ghp_123456789012345678901234567890123456",
	}, {kind = .UI})
	testing.expect(t, rec1.ok && !strings.contains(rec1.data, "alice@example.com") && !strings.contains(rec1.data, "sk-ant-api03-") && !strings.contains(rec1.data, "ghp_1234567890"))
	testing.expect(t, run_command(Ledger_Record{id = "prompt:review", kind = .Prompt, path = f2}, {kind = .UI}).ok)

	// Tamper f1 & delete f2 -> 5x ledger_check produces valid JSON (zero UAF) & deduplicates to 2 OOB changes.
	testing.expect(t, tk_write(f1, "# skill tampered externally\n"))
	os.remove(f2)
	for i in 0 ..< 5 {
		chk := run_command(Ledger_Check{}, {kind = .Control})
		v, perr := jg.parse_string(chk.data, .JSON, true, context.temp_allocator)
		testing.expectf(t, chk.ok && perr == nil, "oob check %d: %s", i, chk.error)
		root := v.(json.Object)
		oobs := root["out_of_band"].(json.Array)
		testing.expect(t, !bool(root["ok"].(json.Boolean)) && len(oobs) == 2)
		for item in oobs {
			id := string(item.(json.Object)["id"].(json.String))
			testing.expect(t, id == "skill:demo" || id == "prompt:review", id)
		}
	}
	vl, perr := jg.parse_string(run_command(Ledger_List{limit = 50}, {kind = .UI}).data, .JSON, true, context.temp_allocator)
	testing.expect(t, perr == nil)
	oob_count := 0
	for ch in vl.(json.Object)["changes"].(json.Array) do if string(ch.(json.Object)["action"].(json.String)) == "out_of_band" do oob_count += 1
	testing.expect_value(t, oob_count, 2)
	lt_check(t)

	// Restoring original bytes reconciles exact pre_oob_status (.Active / .Pending) across cold reload & bumps change_id.
	for tc in ([2]struct{tag: string, st: Ledger_Status, name: string}{{"act", .Active, "active"}, {"pend", .Pending, "pending"}}) {
		sub := lt_sub(dir, tc.tag)
		fp := fmt.tprintf("%s/doc.md", sub)
		orig := "# original\n"
		e1 := lt_rec(t, "skill:item", .Skill, fp, orig, who = "atlas", why = "seed", status = tc.st)
		testing.expect(t, e1.status == tc.st && tk_write(fp, "# external\n"))
		testing.expect(t, strings.contains(run_command(Ledger_Check{id = "skill:item"}, {kind = .Control}).data, `"ok":false`))
		ledger_reset(sub)
		vo, _ := jg.parse_string(run_command(Ledger_List{kind = "skill"}, {kind = .UI}).data, .JSON, true, context.temp_allocator)
		eo := vo.(json.Object)["entries"].(json.Array)[0].(json.Object)
		cid_oob := u64(eo["change_id"].(json.Integer))
		testing.expect(t, string(eo["status"].(json.String)) == "out_of_band" && tk_write(fp, orig))
		testing.expect(t, strings.contains(run_command(Ledger_Check{id = "skill:item"}, {kind = .Control}).data, `"ok":true`))
		vr, _ := jg.parse_string(run_command(Ledger_List{kind = "skill"}, {kind = .UI}).data, .JSON, true, context.temp_allocator)
		er := vr.(json.Object)["entries"].(json.Array)[0].(json.Object)
		testing.expect(t, string(er["status"].(json.String)) == tc.name && u64(er["change_id"].(json.Integer)) > cid_oob)
		lt_check(t)
	}
}

// ---- 5. Batch record atomicity & file operation compatibility ----

@(test)
ledger_record_batch_atomicity_and_compat :: proc(t: ^testing.T) {
	dir := lt_home(t, "batch")
	f1, f2, missing := fmt.tprintf("%s/f1.md", dir), fmt.tprintf("%s/f2.md", dir), fmt.tprintf("%s/missing.md", dir)
	testing.expect(t, tk_write(f1, "file 1 v1\n") && tk_write(f2, "file 2 v1\n"))

	_, dup_ok, dup_err := ledger_record_batch_internal([]Ledger_Record_Item{
		{id = "memory:dup.md", kind = .Memory, path = f1, who = "atlas"},
		{id = "memory:dup.md", kind = .Memory, path = f2, who = "atlas"},
	})
	testing.expect(t, !dup_ok && strings.contains(dup_err, "duplicate") && lt_bak_count(dir) == 0)

	_, p1_ok, _ := ledger_record_batch_internal([]Ledger_Record_Item{
		{id = "memory:f1.md", kind = .Memory, path = f1, who = "atlas"},
		{id = "memory:missing.md", kind = .Memory, path = missing, who = "atlas"},
	})
	testing.expect(t, !p1_ok && lt_bak_count(dir) == 0 && !ledger_has_entry("memory:f1.md"))

	ok_items := [2]Ledger_Record_Item{
		{id = "memory:f1.md", kind = .Memory, path = f1, who = "atlas", why = "batch v1", diff_summary = "v1"},
		{id = "memory:f2.md", kind = .Memory, path = f2, who = "atlas", why = "batch v1", diff_summary = "v1"},
	}
	ents, ok1, err1 := ledger_record_batch_internal(ok_items[:])
	testing.expectf(t, ok1 && len(ents) == 2 && ents[0].change_id > 0 && ents[1].change_id == ents[0].change_id + 1 && lt_bak_count(dir) == 2, "batch: %s", err1)
	lt_check(t)

	testing.expect(t, tk_write(f1, "file 1 v2\n") && tk_write(f2, "file 2 v2\n"))
	ledger_write_fail_hook = proc() -> bool { return true }
	_, p2_ok, _ := ledger_record_batch_internal(ok_items[:])
	ledger_write_fail_hook = nil
	testing.expect(t, !p2_ok && lt_bak_count(dir) == 2 && tk_write(f1, "file 1 v1\n") && tk_write(f2, "file 2 v1\n"))
	testing.expect(t, strings.contains(run_command(Ledger_Check{kind = "memory"}, {kind = .UI}).data, `"out_of_band":[]`))

	// Non-store .Policy and .Mod overlay .Reverted file operation compatibility.
	sub := lt_sub(dir, "compat")
	for kind in ([2]Ledger_Kind{.Policy, .Mod}) {
		id := kind == .Mod ? "mod:overlay:test" : "custom-policy"
		p := fmt.tprintf("%s/%s", sub, id)
		_ = lt_rec(t, id, kind, p, "before")
		_ = lt_rec(t, id, kind, p, "after", status = kind == .Mod ? .Reverted : .Active, action = kind == .Mod ? .Reverted : .Recorded)
		ledger_reset(sub)
		r, _ := apply_ledger_undo({id = id}, {kind = .UI})
		testing.expect(t, r.ok && lt_read(p) == "before", r.error)
		lt_check(t)
	}
}

// ---- 6. Safety dials, caller security, workspace persistence & Set_Home focus ----

@(test)
safety_dials_caller_security_and_persistence :: proc(t: ^testing.T) {
	_ = lt_home(t, "safety", reset_state = true)
	old_ws := `{"v":1,"projects":[],"open_sessions":[],"layout":{"left_width":300,"right_width":320,"left_open":true,"right_open":true,"panels":[],"collapsed":[]},"sidebar":{},"settings":{"confirm":{},"confirm_close":{}}}`
	testing.expect_value(t, workspace_restore(old_ws), "")
	testing.expect(t, state.settings.dial_mods == .Balanced && state.settings.dial_atlas_memory == .Balanced && state.settings.dial_atlas_skills == .Balanced)
	testing.expect(t, !state.settings.atlas_learns && !state.settings.mods_enabled && !state.settings.learning_paused && !state.settings.mods_paused)
	saved_default := workspace_json()
	testing.expect(t, !strings.contains(saved_default, "dial_mods") && !strings.contains(saved_default, "atlas_learns"))

	testing.expect(t, run_command(Set_Learning_Paused{paused = true}, {kind = .UI, web = true}).ok && state.settings.learning_paused)
	testing.expect(t, run_command(Set_Mods_Paused{paused = true}, {kind = .UI, web = true}).ok && state.settings.mods_paused)
	for remote in ([2]Caller{{kind = .UI, web = true}, {kind = .UI, hub = true}}) {
		testing.expect(t, !run_command(Set_Learning_Paused{paused = false}, remote).ok && !run_command(Set_Mods_Paused{paused = false}, remote).ok)
	}
	testing.expect(t, state.settings.learning_paused && state.settings.mods_paused)
	testing.expect(t, run_command(Set_Learning_Paused{paused = false}, {kind = .UI}).ok && !state.settings.learning_paused)
	testing.expect(t, run_command(Set_Safety_Dial{area = .Mods, level = .Strict}, {kind = .UI}).ok)
	testing.expect(t, run_command(Set_Safety_Dial{area = .Atlas_Memory, level = .Free}, {kind = .UI}).ok)
	testing.expect(t, run_command(Set_Safety_Dial{area = .Atlas_Skills, level = .Strict}, {kind = .UI}).ok)
	testing.expect(t, run_command(Set_Atlas_Learns{on = true}, {kind = .UI}).ok && run_command(Set_Mods_Enabled{on = true}, {kind = .UI}).ok)
	testing.expect(t, safety_dial_of(.Mods) == .Strict && safety_dial_of(.Atlas_Memory) == .Free && safety_dial_of(.Atlas_Skills) == .Strict && atlas_learning_active() && !mods_active())
	testing.expect(t, run_command(Ledger_List{}, {kind = .Control}).ok && run_command(Ledger_Check{}, {kind = .Control}).ok)

	testing.expect(t, run_command(Set_Learning_Paused{paused = true}, {kind = .UI}).ok)
	saved := strings.clone(workspace_json(), context.temp_allocator)
	state = State{}
	testing.expect_value(t, workspace_restore(saved), "")
	testing.expect(t, state.settings.dial_mods == .Strict && state.settings.dial_atlas_memory == .Free && state.settings.dial_atlas_skills == .Strict && state.settings.atlas_learns && state.settings.mods_enabled && state.settings.learning_paused && state.settings.mods_paused)

	state.home_open = true
	state.focus_widget = "atlas_memory_search"
	testing.expect(t, run_command(Set_Home{open = false}, {kind = .UI}).ok && !state.home_open && state.focus_widget == "")
}

// ---- 7. Single & bulk Undo, OOB repair undo, stale/corrupt/symlink/cred/remote refusals ----

@(test)
ledger_undo_single_bulk_oob_and_refusals :: proc(t: ^testing.T) {
	dir := lt_home(t, "undo-core", reset_state = true)
	ui := Caller{kind = .UI}
	Refusal :: enum {Empty_Cmd, Dir, Symlink, Cred, Stale_Cid, Reconciled_OOB, Corrupt_Bak, Remote_Since}
	hit: bit_set[Refusal]

	// 1. Paired web UI may undo single change; empty command refused.
	f1 := fmt.tprintf("%s/note1.md", dir)
	e1_v1 := lt_rec(t, "memory:note1", .Memory, f1, "version one\n", who = "atlas", why = "create", diff = "v1")
	e1_v2 := lt_rec(t, "memory:note1", .Memory, f1, "version two\n", who = "atlas", why = "edit", diff = "v1 -> v2")
	if !run_command(Ledger_Undo{}, ui).ok do hit += {.Empty_Cmd}
	r_web := run_command(Ledger_Undo{change_id = e1_v2.change_id}, {kind = .UI, web = true})
	testing.expectf(t, r_web.ok && strings.contains(r_web.data, `"undone":1`) && strings.contains(r_web.data, `"memory:note1"`) && lt_read(f1) == "version one\n", r_web.error)
	testing.expect(t, strings.contains(run_command(Ledger_Check{id = "memory:note1"}, ui).data, `"ok":true`))
	r_list := run_command(Ledger_List{}, ui)
	testing.expect(t, r_list.ok && strings.contains(r_list.data, `"status":"reverted"`) && strings.contains(r_list.data, `"action":"reverted"`))
	lt_check(t)

	// 2. Directory undo refused; symlink target refused without clobbering decoy.
	sdir := fmt.tprintf("%s/skill-dir", dir)
	testing.expect(t, tk_write(fmt.tprintf("%s/SKILL.md", sdir), "# Skill\n"))
	ed, dok, _ := ledger_record_internal("skill:demo", .Skill, sdir, "atlas", "add", "dir")
	testing.expect(t, dok)
	if !run_command(Ledger_Undo{change_id = ed.change_id}, ui).ok do hit += {.Dir}

	f2, decoy := fmt.tprintf("%s/note2.md", dir), fmt.tprintf("%s/decoy.txt", dir)
	_ = lt_rec(t, "memory:note2", .Memory, f2, "f2 v1\n", who = "atlas")
	e2_v2 := lt_rec(t, "memory:note2", .Memory, f2, "f2 v2\n", who = "atlas")
	testing.expect(t, tk_write(decoy, "do not touch\n"))
	os.remove(f2)
	lt_symlink(t, decoy, f2)
	if !run_command(Ledger_Undo{change_id = e2_v2.change_id}, ui).ok do hit += {.Symlink}
	testing.expect_value(t, lt_read(decoy), "do not touch\n")

	// 3. since_ts is local-only (refused for web & hub), restores reverse-chronologically, skips symlinked f2.
	f3, f4 := fmt.tprintf("%s/note3.md", dir), fmt.tprintf("%s/note4.md", dir)
	_ = lt_rec(t, "memory:note3", .Memory, f3, "f3 v1\n", who = "atlas")
	_ = lt_rec(t, "memory:note4", .Memory, f4, "f4 v1\n", who = "atlas")
	since := time.now()._nsec / 1_000_000_000 - 1
	_ = lt_rec(t, "memory:note3", .Memory, f3, "f3 v2\n", who = "atlas")
	_ = lt_rec(t, "memory:note4", .Memory, f4, "f4 v2\n", who = "atlas")
	for remote in ([2]Caller{{kind = .UI, web = true}, {kind = .UI, hub = true}}) {
		r_rem := run_command(Ledger_Undo{since_ts = since}, remote)
		testing.expect(t, !r_rem.ok && r_rem.error == "Undo since is done at your Mac" && lt_read(f3) == "f3 v2\n")
		hit += {.Remote_Since}
	}
	r_since := run_command(Ledger_Undo{since_ts = since}, ui)
	idx4, idx3 := strings.index(r_since.data, `"memory:note4"`), strings.index(r_since.data, `"memory:note3"`)
	testing.expectf(t, r_since.ok && strings.contains(r_since.data, `"undone":2`) && strings.contains(r_since.data, `"skipped":["memory:note2"]`) && idx4 > 0 && idx3 > idx4 && lt_read(f3) == "f3 v1\n" && lt_read(f4) == "f4 v1\n", r_since.data)
	lt_check(t)

	// 4. Credential target in tampered ledger.json refused without overwriting .envrc.
	cred_dir := lt_sub(dir, "cred")
	env_path := fmt.tprintf("%s/.envrc", cred_dir)
	testing.expect(t, tk_write(env_path, "SECRET=keep\n") && tk_write(lt_bak(cred_dir, "1-aabbcc.bak"), "overwritten\n"))
	lt_save_reload(t, cred_dir, fmt.tprintf(`{{"v":1,"next_change_id":1,"entries":[{{"id":"memory:secret-env","kind":"memory","path":"%s","hash":"%s","status":"active","who":"atlas","why":"","diff_summary":"","prev_hash":"","prev_snapshot_path":"1-aabbcc.bak","snapshot_path":"1-aabbcc.bak","ts":1,"change_id":1}}],"changes":[]}}`, env_path, e1_v1.hash))
	if !run_command(Ledger_Undo{id = "memory:secret-env"}, ui).ok do hit += {.Cred}
	testing.expect_value(t, lt_read(env_path), "SECRET=keep\n")

	// 5. v1->v2->v3 leaves only #3 undoable; manual OOB reconcile retires OOB change_id;
	// OOB repair restores v2 and unlinks bak1; corrupt backup fails before renameat.
	reg := lt_sub(dir, "reg")
	fm := fmt.tprintf("%s/multi.md", reg)
	es := [3]Ledger_Entry{lt_rec(t, "memory:multi", .Memory, fm, "v1\n", who = "atlas"), lt_rec(t, "memory:multi", .Memory, fm, "v2\n", who = "atlas"), lt_rec(t, "memory:multi", .Memory, fm, "v3\n", who = "atlas")}
	vl, _ := json.parse_string(run_command(Ledger_List{}, ui).data, .JSON, true, context.temp_allocator)
	for item in vl.(json.Object)["changes"].(json.Array) {
		o := item.(json.Object)
		if string(o["entry_id"].(json.String)) == "memory:multi" do testing.expect_value(t, bool(o["undoable"].(json.Boolean)), u64(o["change_id"].(json.Integer)) == es[2].change_id)
	}
	for old_cid in ([2]u64{es[0].change_id, es[1].change_id}) {
		ro := run_command(Ledger_Undo{change_id = old_cid}, ui)
		testing.expect(t, !ro.ok && strings.contains(ro.error, "not the latest undoable"), ro.error)
		hit += {.Stale_Cid}
	}
	testing.expect(t, lt_read(fm) == "v3\n" && tk_write(fm, "oob-edit\n"))
	testing.expect(t, strings.contains(run_command(Ledger_Check{id = "memory:multi"}, ui).data, `"ok":false`))
	oob_cid: u64
	vl2, _ := json.parse_string(run_command(Ledger_List{}, ui).data, .JSON, true, context.temp_allocator)
	for item in vl2.(json.Object)["entries"].(json.Array) {
		if o := item.(json.Object); string(o["id"].(json.String)) == "memory:multi" do oob_cid = u64(o["change_id"].(json.Integer))
	}
	testing.expect(t, oob_cid > es[2].change_id && tk_write(fm, "v3\n") && strings.contains(run_command(Ledger_Check{id = "memory:multi"}, ui).data, `"ok":true`))
	vl3, _ := json.parse_string(run_command(Ledger_List{}, ui).data, .JSON, true, context.temp_allocator)
	found_oob := false
	for item in vl3.(json.Object)["changes"].(json.Array) {
		if o := item.(json.Object); u64(o["change_id"].(json.Integer)) == oob_cid {
			found_oob = true
			testing.expect(t, !bool(o["undoable"].(json.Boolean)), "reconciled OOB change must be undoable=false")
		}
	}
	testing.expect(t, found_oob, "reconciled OOB change row missing from Ledger_List")
	r_oob_stale := run_command(Ledger_Undo{change_id = oob_cid}, ui)
	testing.expect(t, !r_oob_stale.ok && strings.contains(r_oob_stale.error, "not the latest undoable"), r_oob_stale.error)
	hit += {.Reconciled_OOB}

	fo := fmt.tprintf("%s/oob_id.md", reg)
	eo1 := lt_rec(t, "memory:oob_id", .Memory, fo, "oob-v1\n", who = "atlas")
	eo2 := lt_rec(t, "memory:oob_id", .Memory, fo, "oob-v2\n", who = "atlas")
	testing.expect(t, tk_write(fo, "oob-dirty\n") && strings.contains(run_command(Ledger_Check{id = "memory:oob_id"}, ui).data, `"ok":false`))
	testing.expect(t, run_command(Ledger_Undo{id = "memory:oob_id"}, ui).ok && lt_read(fo) == "oob-v2\n" && !os.exists(lt_bak(reg, eo1.snapshot_path)) && os.exists(lt_bak(reg, eo2.snapshot_path)))

	fc := fmt.tprintf("%s/corrupt_bak.md", reg)
	ec1 := lt_rec(t, "memory:corrupt_bak", .Memory, fc, "good-v1\n", who = "atlas")
	ec2 := lt_rec(t, "memory:corrupt_bak", .Memory, fc, "live-v2\n", who = "atlas")
	testing.expect(t, tk_write(lt_bak(reg, ec1.snapshot_path), "corrupted"))
	rc := run_command(Ledger_Undo{change_id = ec2.change_id}, ui)
	testing.expect(t, !rc.ok && strings.contains(rc.error, "hash mismatch") && lt_read(fc) == "live-v2\n", rc.error)
	hit += {.Corrupt_Bak}
	lt_check(t)

	testing.expect_value(t, hit, bit_set[Refusal]{.Empty_Cmd, .Dir, .Symlink, .Cred, .Stale_Cid, .Reconciled_OOB, .Corrupt_Bak, .Remote_Since})
}

// ---- 8. Linked 3+ file group format (poison link + group_id), 2-file pair format & pre-check ----

@(test)
ledger_group_undo_poison_id_and_pair_format :: proc(t: ^testing.T) {
	dir := lt_home(t, "group", reset_state = true)
	ui := Caller{kind = .UI}
	lpath := ledger_file_path()
	paths: [3]string
	for i in 0 ..< 3 {
		paths[i] = fmt.tprintf("%s/g%d.md", dir, i)
		_ = lt_rec(t, fmt.tprintf("memory:g%d", i), .Memory, paths[i], fmt.tprintf("g%d v1\n", i), who = "atlas")
	}
	record_group :: proc(paths: []string, ver: string) -> ([]Ledger_Entry, bool, string) {
		items := make([]Ledger_Record_Item, len(paths), context.temp_allocator)
		for p, i in paths {
			_ = tk_write(p, fmt.tprintf("g%d %s\n", i, ver))
			items[i] = {id = fmt.tprintf("memory:g%d", i), kind = .Memory, path = p, who = "atlas", why = "group", diff_summary = ver, link_group = true}
		}
		return ledger_record_batch_internal(items)
	}

	// 1. 3-file group serializes poison link + group_id on all 3; undo by non-primary restores all.
	ents, ok, err := record_group(paths[:], "v2")
	if !testing.expectf(t, ok && len(ents) == 3, "group: %s", err) do return
	raw := lt_read(lpath)
	testing.expect_value(t, strings.count(raw, fmt.tprintf(`"linked_change_id":%d`, LEDGER_LINK_POISON)), 3)
	testing.expect_value(t, strings.count(raw, fmt.tprintf(`"group_id":%d`, ents[0].change_id)), 3)
	ur := run_command(Ledger_Undo{change_id = ents[1].change_id}, ui)
	testing.expectf(t, ur.ok && strings.contains(ur.data, `"undone":3`), ur.error)
	for p, i in paths do testing.expect_value(t, lt_read(p), fmt.tprintf("g%d v1\n", i))
	lt_check(t)

	// 2. 2-file link_group stays a plain mutual pair (no group_id, no poison).
	pitems: [2]Ledger_Record_Item
	for i in 0 ..< 2 {
		p := fmt.tprintf("%s/p%d.md", dir, i)
		testing.expect(t, tk_write(p, "pair v1\n"))
		pitems[i] = {id = fmt.tprintf("memory:p%d", i), kind = .Memory, path = p, who = "atlas", why = "pair", diff_summary = "v1", link_group = true}
	}
	pents, pok, perr := ledger_record_batch_internal(pitems[:])
	if !testing.expectf(t, pok && len(pents) == 2, "pair: %s", perr) do return
	raw = lt_read(lpath)
	testing.expect(t, strings.contains(raw, fmt.tprintf(`"undoable":false,"linked_change_id":%d}}`, pents[1].change_id)) && strings.contains(raw, fmt.tprintf(`"undoable":false,"linked_change_id":%d}}`, pents[0].change_id)) && strings.count(raw, `"group_id"`) == 3)

	// 3. Stripped group_id (older build rewrite) refuses every member AND since_ts.
	ents2, ok2, err2 := record_group(paths[:], "v3")
	if !testing.expectf(t, ok2 && len(ents2) == 3, "group2: %s", err2) do return
	raw = lt_read(lpath)
	stripped, _ := strings.replace_all(raw, fmt.tprintf(`,"group_id":%d`, ents2[0].change_id), "", context.temp_allocator)
	testing.expect(t, stripped != raw)
	lt_save_reload(t, dir, stripped)
	for e in ents2 do testing.expect(t, !run_command(Ledger_Undo{change_id = e.change_id}, ui).ok)
	_ = run_command(Ledger_Undo{since_ts = 1}, ui)
	for p, i in paths do testing.expect_value(t, lt_read(p), fmt.tprintf("g%d v3\n", i))

	// 4. Secret path on member 3 checked BEFORE first file is restored.
	ents3, ok3, err3 := record_group(paths[:], "v4")
	if !testing.expectf(t, ok3 && len(ents3) == 3, "group3: %s", err3) do return
	raw = lt_read(lpath)
	secret, _ := strings.replace_all(raw, `/g2.md"`, `/g2.pem"`, context.temp_allocator)
	testing.expect(t, secret != raw)
	lt_save_reload(t, dir, secret)
	r5 := run_command(Ledger_Undo{change_id = ents3[0].change_id}, ui)
	testing.expect(t, !r5.ok && strings.contains(r5.error, "secret"), r5.error)
	for p, i in paths do testing.expect_value(t, lt_read(p), fmt.tprintf("g%d v4\n", i))
}

// ---- 9. Bulk Undo stop-on-late-failure & recheck of restored members ----

@(test)
ledger_bulk_stops_at_partial_group_and_rechecks_restored_members :: proc(t: ^testing.T) {
	dir := lt_home(t, "partial")
	last, middle, first := lt_group(t, dir, "oldest", 1)[0], lt_group(t, dir, "middle", 3), lt_group(t, dir, "newest", 1)[0]
	lt_save_reload(t, dir, lt_v1(lt_read(ledger_file_path())))
	lt_edit_at_marker, lt_fail_at = middle[2].path, 4
	ledger_write_fail_hook = lt_edit_during_undo
	r, _ := apply_ledger_undo({since_ts = 1}, {kind = .UI})
	lt_reset_hooks()
	testing.expect(t, !r.ok && strings.contains(r.error, "completed groups: 1") && lt_read(first.path) == "before" && lt_read(last.path) == "after", r.error)
	testing.expect(t, lt_read(middle[0].path) == "before" && lt_read(middle[1].path) == "before" && lt_read(middle[2].path) == "intervening")
	lt_check(t)

	ledger_reset(dir)
	_, _ = apply_ledger_check({id = middle[0].id})
	_, ok, _ := ledger_record_internal(middle[0].id, .Prompt, middle[0].path, "user", "", "")
	testing.expect(t, !ok && tk_write(middle[0].path, "newer") && tk_write(middle[2].path, "after"))
	ledger_reset(dir)
	retry, _ := apply_ledger_undo({change_id = middle[1].change_id}, {kind = .UI})
	testing.expect(t, !retry.ok && lt_read(middle[0].path) == "newer" && lt_read(middle[2].path) == "after")
	lt_expect_baks(t, dir, middle)

	testing.expect(t, tk_write(middle[0].path, "before"))
	ledger_reset(dir)
	again, _ := apply_ledger_undo({since_ts = 1}, {kind = .UI})
	testing.expect(t, again.ok && strings.contains(again.data, `"undone":4`) && !strings.contains(again.data, first.id) && lt_read(last.path) == "before", again.error)
	lt_expect_files(t, middle, "before")
	lt_check(t)
}

// ---- 10. Exhaustive publication-boundary failures across 1/2/3-file groups ----

@(test)
ledger_bulk_failure_at_each_publication_boundary :: proc(t: ^testing.T) {
	root := lt_home(t, "boundary")
	Phase_Hit :: enum {Before_Restoring, Before_Held, Before_Released}
	hits: bit_set[Phase_Hit]
	for n in 1 ..= 9 {
		sub := lt_sub(root, fmt.tprintf("n%d", n))
		groups: [3][]Ledger_Entry
		#reverse for &g, i in groups do g = lt_group(t, sub, fmt.tprintf("batch%d", i), i + 1)
		lt_fail_at = n
		ledger_write_fail_hook = lt_fail_write
		r, _ := apply_ledger_undo({since_ts = 1}, {kind = .UI})
		ledger_write_fail_hook = nil
		testing.expect(t, !r.ok && lt_fail_at == 0)
		ledger_reset(sub)
		lt_check(t)
		for g, i in groups {
			lt_expect_files(t, g, i < (n + 1) / 3 ? "before" : "after")
			if i < (n - 1) / 3 {
				repeat, _ := apply_ledger_undo({id = g[0].id}, {kind = .UI})
				testing.expect(t, !repeat.ok)
			}
		}
		g := groups[(n - 1) / 3]
		lt_expect_baks(t, sub, g)
		hits += {Phase_Hit((n - 1) % 3)}
		retry, _ := apply_ledger_undo({change_id = g[len(g) - 1].change_id}, {kind = .UI})
		testing.expectf(t, retry.ok && strings.contains(retry.data, fmt.tprintf(`"undone":%d`, len(g))), "n=%d: %s", n, retry.error)
		lt_expect_files(t, g, "before")
		lt_check(t)
	}
	testing.expect_value(t, hits, bit_set[Phase_Hit]{.Before_Restoring, .Before_Held, .Before_Released})
}

// ---- 11. Directory sync failures & Held terminal receipt non-installability ----

@(test)
ledger_sync_failure_and_held_terminal_contract :: proc(t: ^testing.T) {
	root := lt_home(t, "sync-held")
	Witness :: enum {Restoring_Sync, Held_Sync, Held_Alias_Refused, Held_Reinstall_Refused, Held_Finalized}
	seen: bit_set[Witness]

	for n in 1 ..= 2 {
		sub := lt_sub(root, fmt.tprintf("sync%d", n))
		pair := lt_group(t, sub, "sync", 2)
		lt_fail_at = n
		ledger_sync_fail_hook = lt_fail_write
		r, _ := apply_ledger_undo({id = pair[1].id}, {kind = .UI})
		ledger_sync_fail_hook = nil
		testing.expect(t, !r.ok && strings.contains(r.error, "sync"), r.error)
		lt_expect_files(t, pair, n == 1 ? "after" : "before")
		ledger_reset(sub)
		lt_check(t)
		retry, _ := apply_ledger_undo({change_id = pair[0].change_id}, {kind = .UI})
		testing.expect(t, retry.ok, retry.error)
		lt_check(t)
		seen += n == 1 ? {.Restoring_Sync} : {.Held_Sync}
	}

	sub := lt_sub(root, "held-term")
	pair := lt_group(t, sub, "move", 2)
	lt_sync_count, lt_fail_at = 0, 3
	ledger_sync_fail_hook = proc() -> bool { lt_sync_count += 1; return lt_sync_count == 2 }
	ledger_write_fail_hook = lt_fail_write
	r, _ := apply_ledger_undo({id = pair[0].id}, {kind = .UI})
	testing.expect(t, !r.ok && lt_fail_at == 1, "no compensating overwrite")
	lt_reset_hooks()
	ledger_reset(sub)
	lt_check(t)
	if _, recorded, _ := ledger_record_internal("alias", .Prompt, pair[1].path, "user", "", ""); !recorded do seen += {.Held_Alias_Refused}
	testing.expect(t, tk_write(pair[0].path, "after"))
	if u, _ := apply_ledger_undo({id = pair[0].id}, {kind = .UI}); !u.ok && lt_read(pair[0].path) == "after" do seen += {.Held_Reinstall_Refused}
	testing.expect(t, tk_write(pair[0].path, "before"))
	ledger_reset(sub)
	if retry, _ := apply_ledger_undo({change_id = pair[1].change_id}, {kind = .UI}); retry.ok && strings.count(lt_read(ledger_file_path()), `"action":"reverted"`) == 2 do seen += {.Held_Finalized}
	lt_check(t)
	testing.expect_value(t, seen, bit_set[Witness]{.Restoring_Sync, .Held_Sync, .Held_Alias_Refused, .Held_Reinstall_Refused, .Held_Finalized})
}

// ---- 12. Damaged register, downgrade retry block & public conflict isolation ----

@(test)
ledger_damaged_register_downgrade_and_conflict_isolation :: proc(t: ^testing.T) {
	root := lt_home(t, "damaged")

	// 1. Interrupted Restoring clears v1 handles; damaged or downgraded ledger never overwrites intervening edit.
	d1 := lt_sub(root, "downgrade")
	pair := lt_group(t, d1, "move", 2)
	lpath := ledger_file_path()
	lt_save_reload(t, d1, lt_v1(lt_read(lpath)))
	lt_fail_at = 2
	ledger_write_fail_hook = lt_fail_write
	r_int, _ := apply_ledger_undo({id = pair[0].id}, {kind = .UI})
	ledger_write_fail_hook = nil
	testing.expect(t, !r_int.ok && lt_fail_at == 0)
	body := lt_read(lpath)
	stripped := lt_v1(body)
	for e in pair do testing.expect(t, !strings.contains(stripped, e.prev_snapshot_path) && !strings.contains(stripped, e.snapshot_path), "no legacy overwrite handles")
	damaged, _ := strings.replace_all(body, pair[0].snapshot_path, "bad.bak", context.temp_allocator)
	for variant in ([2]string{damaged, stripped}) {
		testing.expect(t, variant != body && tk_write(pair[0].path, "intervening"))
		lt_save_reload(t, d1, variant)
		_, _ = apply_ledger_check({})
		for cmd in ([3]Ledger_Undo{{id = pair[0].id}, {change_id = pair[1].change_id}, {since_ts = 1}}) {
			u, _ := apply_ledger_undo(cmd, {kind = .UI})
			testing.expect(t, !u.ok || strings.contains(u.data, `"undone":0`))
		}
		testing.expect_value(t, lt_read(pair[0].path), "intervening")
	}

	// 2. Public conflicts (tampered prev_snapshot_path OR deleted member entry) isolate bad group while independent group works.
	for missing in ([2]bool{false, true}) {
		sub := lt_sub(root, missing ? "conflict-miss" : "conflict-tamper")
		bp, safe := lt_group(t, sub, "bad", 2), lt_group(t, sub, "safe", 1)[0]
		lp := ledger_file_path()
		raw := lt_read(lp)
		changed, _ := strings.replace(raw, bp[0].prev_snapshot_path, "bad.bak", 1, context.temp_allocator)
		if missing {
			start, end := strings.index(raw, `{"id":"bad-0"`), strings.index(raw, `{"id":"bad-1"`)
			changed = strings.concatenate({raw[:start], raw[end:]}, context.temp_allocator)
		}
		testing.expect(t, changed != raw)
		lt_save_reload(t, sub, changed)
		lt_check(t)
		rb, _ := apply_ledger_undo({id = bp[1].id}, {kind = .UI})
		testing.expect(t, !rb.ok && lt_read(lp) == changed, "refused conflict undo must not mutate ledger.json")
		us, _ := apply_ledger_undo({change_id = safe.change_id}, {kind = .UI})
		testing.expect(t, us.ok, us.error)
		ledger_reset(sub)
		_, saved, why := ledger_record_internal(safe.id, .Prompt, safe.path, "user", "", "")
		testing.expect(t, saved, why)
		ledger_reset(sub)
		lt_check(t)
		for e in bp do testing.expect(t, lt_read(e.path) == "after" && strings.contains(lt_read(lp), e.prev_snapshot_path) && lt_read(lt_bak(sub, e.prev_snapshot_path)) == "before")
	}

	// 3. Unverifiable undo_v1 checksum keeps v1 history visible in list while refusing all writes/undos/removals.
	d3 := lt_sub(root, "checksum")
	p3, other := lt_group(t, d3, "pair", 2), lt_group(t, d3, "other", 1)[0]
	lp3 := ledger_file_path()
	bad_ck, _ := strings.replace_all(lt_read(lp3), `"undo_v1":"`, `"undo_v1":"!`, context.temp_allocator)
	lt_save_reload(t, d3, bad_ck)
	list, _ := apply_ledger_list({}, {kind = .UI})
	testing.expect(t, list.ok && strings.contains(list.data, p3[0].id) && !strings.contains(list.data, "undo_v1"))
	lt_check(t)
	u3, _ := apply_ledger_undo({id = other.id}, {kind = .UI})
	_, saved3, _ := ledger_record_internal("new", .Prompt, other.path, "user", "", "")
	_, rem3, _ := ledger_record_undoable_removal_internal(other.id, .Prompt, other.path, "user", "", "")
	testing.expect(t, !u3.ok && strings.contains(u3.error, "manual recovery") && !saved3 && !rem3 && lt_read(lp3) == bad_ck && lt_read(other.path) == "after")
	lt_expect_files(t, p3, "after")
}

// ---- 13. Undoable removal: recreation refusal, failed rollback & directory sync durability ----

@(test)
ledger_removal_durability_rollback_and_recreation_safety :: proc(t: ^testing.T) {
	root := lt_home(t, "removal")

	// 1. Recreated file during Undo marker never overwritten; removing it lets retry restore original.
	d1 := lt_sub(root, "recreate")
	p1 := fmt.tprintf("%s/custom", d1)
	testing.expect(t, tk_write(p1, "original"))
	cid, ok, err := ledger_record_undoable_removal_internal("custom", .Prompt, p1, "user", "reset", "")
	testing.expect(t, ok && !os.exists(p1), err)
	lt_check(t)
	lt_edit_at_marker, lt_fail_at = p1, 1
	ledger_write_fail_hook = lt_edit_during_undo
	r1, _ := apply_ledger_undo({change_id = cid}, {kind = .UI})
	lt_reset_hooks()
	testing.expect(t, !r1.ok)
	ledger_reset(d1)
	_, _ = apply_ledger_undo({since_ts = 1}, {kind = .UI})
	testing.expect_value(t, lt_read(p1), "intervening")
	os.remove(p1)
	u1, _ := apply_ledger_undo({id = "custom"}, {kind = .UI})
	testing.expect(t, u1.ok && lt_read(p1) == "original", u1.error)
	lt_check(t)

	// 2. Failed removal rollback preserves intervening edit and original backup; undo/check never clobber.
	d2 := lt_sub(root, "rollback")
	p2 := fmt.tprintf("%s/file", d2)
	testing.expect(t, tk_write(p2, "original"))
	lt_edit_at_marker, lt_fail_at = p2, 2
	ledger_write_fail_hook = proc() -> bool {
		if lt_fail_write() do return true
		return !tk_write(lt_edit_at_marker, "intervening")
	}
	_, removed, _ := ledger_record_undoable_removal_internal("file", .Prompt, p2, "user", "", "")
	testing.expect(t, !removed && lt_fail_at == 0)
	lt_reset_hooks()
	ledger_reset(d2)
	d, loaded := lt_parse_disk(t)
	if !testing.expect(t, loaded && len(d.entries) == 1) do return
	u2, _ := apply_ledger_undo({id = d.entries[0].id}, {kind = .UI})
	_, _ = apply_ledger_check({})
	_, _ = apply_ledger_undo({since_ts = 1}, {kind = .UI})
	testing.expect(t, !u2.ok && lt_read(p2) == "intervening" && lt_read(lt_bak(d2, d.entries[0].prev_snapshot_path)) == "original")
	lt_check(t)

	// 3. Removal directory sync failures at backup-dir (n=1), ledger-dir (n=2), target-parent (n=3).
	d3 := lt_sub(root, "sync")
	p3 := fmt.tprintf("%s/custom", d3)
	testing.expect(t, tk_write(p3, "before"))
	for n in 1 ..= 3 {
		lt_fail_at = n
		ledger_sync_fail_hook = lt_fail_write
		_, rok, _ := ledger_record_undoable_removal_internal("remove", .Prompt, p3, "user", "", "")
		ledger_sync_fail_hook = nil
		testing.expect(t, !rok && lt_fail_at == 0)
		ledger_reset(d3)
		testing.expect(t, n < 3 ? lt_read(p3) == "before" : !os.exists(p3))
		if n > 1 {
			ds, ok_s := lt_parse_disk(t)
			if !testing.expect(t, ok_s && len(ds.entries) == 1) do return
			testing.expect_value(t, lt_read(lt_bak(d3, ds.entries[0].prev_snapshot_path)), "before")
		}
		lt_check(t)
	}
}

// ---- 14 & 15. Exact 24,512-item legacy JSON serializer shape boundary pins ----

@(test)
ledger_legacy_shape_budget_admits_all_or_none :: proc(t: ^testing.T) {
	dir := lt_home(t, "shape")
	pair, first := lt_group(t, dir, "linked", 2), lt_group(t, dir, "single", 1)[0]
	path := ledger_file_path()
	body := lt_shape_fixture(lt_v1(lt_read(path)), 1010, 509, 492, 84, 500, first.hash, `\":,`)
	testing.expect(t, json_shape_ok(body, 24_493) && !json_shape_ok(body, 24_492), "exact old-reader boundary fixture")
	lt_save_reload(t, dir, body)
	lt_check(t)
	for cmd in ([2]Ledger_Undo{{since_ts = 1}, {change_id = pair[0].change_id}}) {
		r, _ := apply_ledger_undo(cmd, {kind = .UI})
		testing.expect(t, !r.ok && strings.contains(r.error, "capacity") && lt_read(path) == body && lt_read(first.path) == "after", r.error)
		lt_expect_files(t, pair, "after")
	}
	u, _ := apply_ledger_undo({id = first.id}, {kind = .UI})
	full := lt_read(path)
	testing.expect(t, u.ok && json_shape_ok(full, 24_511) && !json_shape_ok(full, 24_510), u.error)
	ledger_reset(dir)
	lt_check(t)
	_, saved, err := ledger_record_internal(first.id, .Prompt, first.path, "user", "", "")
	testing.expect(t, !saved && strings.contains(err, "capacity") && lt_read(path) == full, err)
	ledger_reset(dir)
	testing.expect(t, ledger_has_entry(first.id) && ledger_has_entry(pair[1].id))
}

@(test)
ledger_skill_admits_baseline_and_final_before_writes :: proc(t: ^testing.T) {
	dir := lt_home(t, "skill-capacity")
	path, file := ledger_file_path(), fmt.tprintf("%s/SKILL.md", dir)
	testing.expect(t, tk_write(file, "before"))
	body := lt_shape_fixture("", 511, 511, 498, 80, 1, LEDGER_REMOVED_HASH, "")
	testing.expect(t, json_shape_ok(body, 24_459) && !json_shape_ok(body, 24_458) && tk_write(path, body))
	lt_skill_writes = 0
	memory_write_set_fail_hook(proc(_: string) -> bool { lt_skill_writes += 1; return false })
	cid, err := skill_commit_ledger_and_sync(dir, file, "example", "after", "before", true, "atlas", "edit", "summary", false, patch = .Skill_Patch)
	memory_write_set_fail_hook(nil)
	testing.expect(t, cid == 0 && strings.contains(err, "capacity") && lt_skill_writes == 0 && lt_read(file) == "before" && lt_read(path) == body && !os.is_dir(fmt.tprintf("%s/%s", dir, LEDGER_BACKUPS_DIR)), err)
	ledger_reset(dir)
	testing.expect(t, ledger_has_entry("pad511") && !ledger_has_entry("skill:example"))
	lt_check(t)

	// Repeated rejected skill transitions must not retain detached history in outer temp_allocator.
	{
		track: mem.Tracking_Allocator
		mem.tracking_allocator_init(&track, runtime.heap_allocator())
		defer mem.tracking_allocator_destroy(&track)
		saved := context.temp_allocator
		context.temp_allocator = mem.tracking_allocator(&track)
		defer context.temp_allocator = saved
		for _ in 0 ..< 10 {
			_, reject := skill_commit_ledger_and_sync(dir, file, "example", "after", "before", true, "atlas", "edit", "summary", false)
			testing.expect(t, strings.contains(reject, "capacity"))
		}
		testing.expect(t, track.peak_memory_allocated < i64(len(body)))
	}

	// Rejecting a later batch invalidates publishing its prefix; baseline alone fits & survives cold load.
	{
		d, why := ledger_begin_admission()
		defer ledger_end_admission()
		items := []Ledger_Record_Item{{id = "skill:example", kind = .Skill, path = file}}
		base, perr := ledger_plan_batch(&d, items, []string{"before"})
		_, perr2 := ledger_plan_batch(&d, items, []string{"after"})
		testing.expect(t, why == "" && perr == "" && strings.contains(perr2, "capacity") && ledger_publish_batch(base) != "" && lt_read(path) == body)
	}
	_, saved_ok, why := ledger_record_internal("skill:example", .Skill, file, "baseline", "initial pre-write snapshot", "baseline")
	testing.expect(t, saved_ok, why)
	ledger_reset(dir)
	testing.expect(t, ledger_has_entry("skill:example"))
	lt_check(t)
}

// ---- 16. Counter capacity, held finalization reservation, producer capacity & file size limits ----

@(test)
ledger_capacity_counter_and_size_bounds :: proc(t: ^testing.T) {
	root := lt_home(t, "cap-bounds")

	// 1. Unreadable counter overflow refuses bulk Undo before touching disk.
	d1 := lt_sub(root, "counter")
	p1 := lt_group(t, d1, "pair", 2)
	body1, _ := strings.replace_all(lt_read(ledger_file_path()), `"next_change_id":4`, `"next_change_id":9223372036854775806`, context.temp_allocator)
	lt_save_reload(t, d1, body1)
	r1, _ := apply_ledger_undo({since_ts = 1}, {kind = .UI})
	testing.expect(t, !r1.ok && strings.contains(r1.error, "capacity") && lt_read(ledger_file_path()) == body1, r1.error)
	lt_expect_files(t, p1, "after")

	// 2. Held completion reserves counter headroom for finalization against intervening records.
	d2 := lt_sub(root, "reserve")
	p2 := lt_group(t, d2, "pair", 2)
	body2, _ := strings.replace_all(lt_read(ledger_file_path()), `"next_change_id":4`, `"next_change_id":9223372036854775805`, context.temp_allocator)
	lt_save_reload(t, d2, body2)
	lt_fail_at = 3
	ledger_write_fail_hook = lt_fail_write
	r2, _ := apply_ledger_undo({id = p2[0].id}, {kind = .UI})
	ledger_write_fail_hook = nil
	testing.expect(t, !r2.ok && strings.contains(r2.error, "finalization"), r2.error)
	held := lt_read(ledger_file_path())
	ledger_reset(d2)
	extra := fmt.tprintf("%s/new", d2)
	testing.expect(t, tk_write(extra, "extra"))
	_, ok_ex, err_ex := ledger_record_internal("extra", .Prompt, extra, "user", "", "")
	testing.expect(t, !ok_ex && strings.contains(err_ex, "capacity") && lt_read(ledger_file_path()) == held, err_ex)
	ledger_reset(d2)
	u2, _ := apply_ledger_undo({change_id = p2[1].change_id}, {kind = .UI})
	testing.expect(t, u2.ok && strings.count(lt_read(ledger_file_path()), `"action":"reverted"`) == 2, u2.error)
	lt_check(t)

	// 3. Producer capacity table (memory, rule, removal) refuses before first target write.
	for producer in ([3]string{"memory", "rule", "removal"}) {
		sub := lt_sub(root, producer)
		memory_write_set_fail_hook(proc(_: string) -> bool { lt_skill_writes += 1; return false })
		file := fmt.tprintf("%s/note", sub)
		if producer != "memory" do testing.expect(t, tk_write(file, "before"))
		body := fmt.tprintf(`{{"v":1,"next_change_id":%s,"entries":[],"changes":[]}}`, producer == "removal" ? "9223372036854775807" : "9223372036854775806")
		testing.expect(t, tk_write(ledger_file_path(), body))
		err: string
		switch producer {
		case "memory":
			b := Memory_File_Batch{mem_dir = sub, caller = {kind = .UI}, seed_empty_baseline = true}
			i, _ := memory_batch_load(&b, "note", file)
			memory_batch_mark_dirty(&b, i, "after", "edit", true)
			_, err = memory_batch_commit(&b, "user", "edit")
		case "rule":    _, err = rule_commit_file_and_ledger(sub, file, "note", "after", "before", true, "user", "edit", "edit")
		case "removal": _, _, err = ledger_record_undoable_removal_internal("note", .Prompt, file, "user", "remove", "")
		}
		testing.expect(t, strings.contains(err, "capacity") && lt_skill_writes == 0 && lt_read(ledger_file_path()) == body && !os.is_dir(fmt.tprintf("%s/%s", sub, LEDGER_BACKUPS_DIR)) && (producer == "memory" ? !os.exists(file) : lt_read(file) == "before"), producer)
	}

	// 4. Backup size cap (5 MiB > LEDGER_BACKUP_MAX) & reader limit (MEMORY_WRITE_FILE_MAX+1) refuse before baseline.
	d4 := lt_sub(root, "size-limits")
	sf := fmt.tprintf("%s/SKILL.md", d4)
	testing.expect(t, tk_write(sf, strings.repeat("a", 5 * 1024 * 1024, context.temp_allocator)))
	_, saved4, why4 := ledger_record_internal("large", .Prompt, sf, "user", "", "")
	testing.expect(t, !saved4 && strings.contains(why4, "backup") && !os.is_dir(fmt.tprintf("%s/%s", d4, LEDGER_BACKUPS_DIR)) && tk_write(sf, "before"), why4)
	lt_fail_at = 2
	ledger_write_fail_hook = lt_fail_write
	_, err4 := skill_commit_ledger_and_sync(d4, sf, "note", strings.repeat("a", MEMORY_WRITE_FILE_MAX + 1, context.temp_allocator), "before", true, "user", "edit", "edit", false)
	ledger_write_fail_hook = nil
	testing.expect(t, err4 != "" && lt_fail_at == 2 && !os.exists(ledger_file_path()) && lt_read(sf) == "before")
}

// ---- 17. Pre-write admission plans: cold identity survival & staleness/hash refusal ----

@(test)
ledger_admission_plan_cold_identity_and_staleness :: proc(t: ^testing.T) {
	root := lt_home(t, "admission")
	d1 := lt_sub(root, "linked")
	bdir := fmt.tprintf("%s/%s", d1, LEDGER_BACKUPS_DIR)
	items := []Ledger_Record_Item{
		{id = "left", path = fmt.tprintf("%s/a", d1), kind = .Prompt, who = "baseline"},
		{id = "right", path = fmt.tprintf("%s/b", d1), kind = .Prompt, who = "baseline"},
	}
	before, after := []string{"original", ""}, []string{"left edit", "right edit"}
	testing.expect(t, tk_write(items[0].path, before[0]))
	planned: Ledger_Record_Plan
	identity: string
	{
		d, why := ledger_begin_admission()
		defer ledger_end_admission()
		base, err := ledger_plan_batch(&d, items, before)
		for &item in items do item.who, item.link_pair = "curator", true
		planned, err = ledger_plan_batch(&d, items, after)
		if !testing.expect(t, why == "" && err == "" && len(d.groups) == 1, err) do return
		identity = d.groups[0].identity
		for e, i in planned.entries do testing.expect(t, e.change_id > 0 && e.ts > 0 && e.snapshot_path != "" && e.path == items[i].path && e.prev_snapshot_path == base.entries[i].snapshot_path)
		testing.expect(t, !os.exists(ledger_file_path()) && !os.is_dir(bdir) && !os.exists(items[1].path) && tk_write(items[1].path, "") && ledger_publish_batch(base) == "")
		for item, i in items do testing.expect(t, tk_write(item.path, after[i]))
		testing.expect_value(t, ledger_publish_batch(planned), "")
	}
	ledger_reset(d1)
	{
		cold, err := ledger_begin_admission()
		defer ledger_end_admission()
		testing.expect(t, err == "" && len(cold.groups) == 1 && cold.groups[0].identity == identity, err)
		for e, i in planned.entries do testing.expect(t, cold.entries[i] == e && cold.changes[2 + i].linked_change_id == planned.entries[1 - i].change_id && lt_read(lt_bak(d1, e.snapshot_path)) == after[i])
	}
	r, _ := apply_ledger_undo({change_id = planned.entries[1].change_id}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	for item, i in items do testing.expect_value(t, lt_read(item.path), before[i])
	lt_check(t)

	// Dropping admission invalidates plan even with same next_change_id; wrong post-write hash refuses cleanly.
	d2 := lt_sub(root, "stale")
	file := fmt.tprintf("%s/a", d2)
	sitems := []Ledger_Record_Item{{id = "a", path = file, kind = .Prompt}}
	testing.expect(t, tk_write(file, "original"))
	stale: Ledger_Record_Plan
	{
		d, why := ledger_begin_admission()
		defer ledger_end_admission()
		stale, why = ledger_plan_batch(&d, sitems, []string{"original"})
		testing.expect(t, why == "", why)
	}
	{
		d, why := ledger_begin_admission()
		defer ledger_end_admission()
		bad, perr := ledger_plan_batch(&d, sitems, []string{"new"})
		testing.expect(t, why == "" && ledger_publish_batch(stale) != "" && perr == "" && ledger_publish_batch(bad) != "")
	}
	testing.expect(t, !os.exists(ledger_file_path()) && lt_bak_count(d2) == 0)
}

// ---- 18. Checked install/rollback inode guards, exact predecessor & seeded batch rollback ----

@(test)
ledger_checked_install_rollback_and_incarnation :: proc(t: ^testing.T) {
	root := lt_home(t, "install")

	d1 := lt_sub(root, "inode")
	p1 := fmt.tprintf("%s/file", d1)
	missing, why := ledger_capture_target(p1)
	testing.expect(t, why == "" && tk_write(p1, "racing creation"))
	_, err := ledger_install(missing, "new")
	testing.expect(t, err != "" && lt_read(p1) == "racing creation")
	orig, _ := ledger_capture_target(p1)
	inst, ierr := ledger_install(orig, "new")
	testing.expect(t, ierr == "" && ledger_rollback(inst, orig, "racing creation") == "" && lt_read(p1) == "racing creation")
	orig, _ = ledger_capture_target(p1)
	inst, ierr = ledger_install(orig, "new")
	testing.expect(t, ierr == "" && tk_write(p1, "external") && ledger_rollback(inst, orig, "racing creation") != "" && lt_read(p1) == "external")
	os.remove(p1)
	inst, ierr = ledger_install(missing, "new")
	rep := fmt.tprintf("%s/other", d1)
	testing.expect(t, ierr == "" && tk_write(rep, "new") && posix.rename(strings.clone_to_cstring(rep, context.temp_allocator), strings.clone_to_cstring(p1, context.temp_allocator)) == 0)
	testing.expect(t, ledger_rollback(inst, missing, "") != "" && lt_read(p1) == "new", "equal bytes are not installed inode")

	d2 := lt_sub(root, "pred")
	p2 := fmt.tprintf("%s/note", d2)
	item := Ledger_Record_Item{id = "note", kind = .Prompt, path = p2}
	_ = lt_rec(t, "note", .Prompt, p2, "old")
	testing.expect(t, tk_write(p2, "external"))
	cid, cerr := ledger_commit_files([]Ledger_File_Edit{{root = d2, item = item, exists = true, before = "external", after = "new", baseline_why = "baseline"}})
	testing.expect(t, cid == 2, cerr)
	ledger_reset(d2)
	r, _ := apply_ledger_undo({change_id = cid}, {kind = .UI})
	testing.expect(t, r.ok && lt_read(p2) == "external", r.error)
	_ = os.remove(p2)
	cid, cerr = ledger_commit_files([]Ledger_File_Edit{{root = d2, item = item, after = "fresh"}})
	r, _ = apply_ledger_undo({change_id = cid}, {kind = .UI})
	testing.expect(t, cerr == "" && !r.ok && lt_read(p2) == "fresh")
	lt_check(t)

	d3 := lt_sub(root, "seeded")
	p3 := fmt.tprintf("%s/note", d3)
	b := Memory_File_Batch{mem_dir = d3, caller = {kind = .UI}, seed_empty_baseline = true}
	idx, _ := memory_batch_load(&b, "note", p3)
	memory_batch_mark_dirty(&b, idx, "text", "edit", true)
	lt_edit_at_marker = p3
	ledger_write_fail_hook = proc() -> bool { return lt_read(lt_edit_at_marker) == "text" }
	_, merr := memory_batch_commit(&b, "user", "edit")
	lt_reset_hooks()
	ledger_reset(d3)
	chk, _ := apply_ledger_check({id = "memory:note"})
	testing.expect(t, strings.contains(merr, "injected") && !os.exists(p3) && !os.exists(ledger_file_path()) && !ledger_has_entry("memory:note") && chk.ok && strings.contains(chk.data, `"out_of_band":[]`))
}

// ---- 19. Differential history sealing: rolloff preservation, local ambiguity & rowless proofs ----

@(test)
ledger_legacy_rolloff_sealing_and_independent_proofs :: proc(t: ^testing.T) {
	root := lt_home(t, "rolloff")

	// 1. Counter overflow rejects bulk undo; with room, stop-after-triple seals proven legacy pair across rolloff.
	d1 := lt_sub(root, "pair-seal")
	pair, first := lt_group(t, d1, "legacy", 2), lt_group(t, d1, "first", 3)
	lp1 := ledger_file_path()
	d, ok := lt_parse_disk(t, strip_v1 = true)
	if !ok do return
	lt_pad_changes(&d, LEDGER_MAX_CHANGES, "other")
	body := ledger_serialize(&d)
	full, _ := strings.replace_all(body, `"next_change_id":500`, `"next_change_id":9223372036854775804`, context.temp_allocator)
	lt_save_reload(t, d1, full)
	refused, _ := apply_ledger_undo({since_ts = 1}, {kind = .UI})
	testing.expect(t, !refused.ok && strings.contains(refused.error, "capacity") && lt_read(lp1) == full)
	lt_expect_files(t, first, "after")
	lt_expect_files(t, pair, "after")

	lt_save_reload(t, d1, body)
	lt_fail_at = 4
	ledger_write_fail_hook = lt_fail_write
	r, _ := apply_ledger_undo({since_ts = 1}, {kind = .UI})
	ledger_write_fail_hook = nil
	testing.expect(t, !r.ok && lt_fail_at == 0)
	lt_expect_files(t, first, "before")
	lt_expect_files(t, pair, "after")
	ledger_reset(d1)
	after_d, loaded := lt_parse_disk(t)
	testing.expect(t, loaded && len(after_d.changes) == LEDGER_MAX_CHANGES && after_d.changes[0].change_id == 4)
	lt_check(t)
	retry, _ := apply_ledger_undo({change_id = pair[0].change_id}, {kind = .UI})
	testing.expect(t, retry.ok, retry.error)
	lt_expect_files(t, pair, "before")
	lt_check(t)

	// 2. Evicted ordinary legacy entry refuses locally ("membership") & skipped in bulk while single/pair/OOB undo cleanly.
	d2 := lt_sub(root, "ambig")
	unknown, single, p2, oob := lt_group(t, d2, "old", 1)[0], lt_group(t, d2, "single", 1)[0], lt_group(t, d2, "pair", 2), lt_group(t, d2, "repair", 1)[0]
	testing.expect(t, tk_write(oob.path, "manual"))
	_, _ = apply_ledger_check({id = oob.id})
	legacy2 := lt_v1(lt_read(ledger_file_path()))
	start, third := strings.index(legacy2, `"changes":[`) + len(`"changes":[`), strings.index(legacy2, `{"change_id":3,"entry_id":`)
	if !testing.expect(t, third > start) do return
	trimmed := strings.concatenate({legacy2[:start], legacy2[third:]}, context.temp_allocator)
	lt_save_reload(t, d2, trimmed)
	for cmd in ([2]Ledger_Undo{{id = unknown.id}, {change_id = unknown.change_id}}) {
		ru, _ := apply_ledger_undo(cmd, {kind = .UI})
		testing.expect(t, !ru.ok && strings.contains(ru.error, "membership") && lt_read(ledger_file_path()) == trimmed, ru.error)
	}
	u2, _ := apply_ledger_undo({since_ts = 1}, {kind = .UI})
	testing.expect(t, u2.ok && strings.contains(u2.data, `"undone":4`) && strings.contains(u2.data, `"skipped":["old-0"]`) && lt_read(single.path) == "before" && lt_read(oob.path) == "after" && lt_read(unknown.path) == "after" && lt_read(lt_bak(d2, unknown.prev_snapshot_path)) == "before", u2.data)
	lt_expect_files(t, p2, "before")

	// 3. Rowless legacy OOB repair & undoable removal stay independently provable after 500-row rolloff.
	d3 := lt_sub(root, "independent")
	rep := lt_group(t, d3, "repair", 1)[0]
	testing.expect(t, tk_write(rep.path, "manual"))
	_, _ = apply_ledger_check({id = rep.id})
	rem_path := fmt.tprintf("%s/removed", d3)
	testing.expect(t, tk_write(rem_path, "original"))
	rcid, rok, rerr := ledger_record_undoable_removal_internal("removed", .Prompt, rem_path, "user", "", "")
	testing.expect(t, rok, rerr)
	dr, ok_r := lt_parse_disk(t, strip_v1 = true)
	if !ok_r do return
	clear(&dr.changes)
	lt_pad_changes(&dr, LEDGER_MAX_CHANGES, "other")
	lt_save_reload(t, d3, ledger_serialize(&dr))
	ur, _ := apply_ledger_undo({change_id = rcid}, {kind = .UI})
	st: posix.stat_t
	testing.expect(t, ur.ok && lt_read(rem_path) == "original" && posix.lstat(strings.clone_to_cstring(rem_path, context.temp_allocator), &st) == .OK && st.st_nlink == 1, ur.error)
	ledger_reset(d3)
	u_rep, _ := apply_ledger_undo({since_ts = 1}, {kind = .UI})
	testing.expect(t, u_rep.ok && lt_read(rep.path) == "after", u_rep.error)
	lt_check(t)
}

// ---- 20. Legacy run end-boundary, reused successor, rowless denial, tail & peer-witness proofs ----

@(test)
ledger_legacy_run_successor_and_tail_proofs :: proc(t: ^testing.T) {
	root := lt_home(t, "legacy-proofs")
	Proof :: enum {End_Miss, End_Null, Reused_Rev, Rec_Succ, Rowless_Deny, Succ_Sealed, Succ_Dup, Tail_Drop, Tail_OOB, Peer_Dup}
	hit: bit_set[Proof]

	// 1. Missing or malformed 4th member refuses entire 4-run (never truncated to a triple).
	for missing in ([2]bool{true, false}) {
		sub := lt_sub(root, missing ? "end-miss" : "end-null")
		members, ind := lt_group(t, sub, "move", 4), lt_group(t, sub, "other", 1)[0]
		body := lt_v1(lt_read(ledger_file_path()))
		s, e := strings.index(body, `{"change_id":8,"entry_id":`), strings.index(body, `{"change_id":9,"entry_id":`)
		if !testing.expect(t, s > 0 && e > s) do return
		tail, _ := strings.replace_all(body[s:e], `"group_id":5`, `"group_id":null`, context.temp_allocator)
		if missing do tail = ""
		lt_save_reload(t, sub, strings.concatenate({body[:s], tail, body[e:]}, context.temp_allocator))
		rm, _ := apply_ledger_undo({id = members[0].id}, {kind = .UI})
		u, _ := apply_ledger_undo({since_ts = 1}, {kind = .UI})
		if !rm.ok && u.ok && strings.contains(u.data, `"undone":1`) && lt_read(ind.path) == "before" do hit += missing ? {.End_Miss} : {.End_Null}
		lt_expect_files(t, members, "after")
	}

	// 2. Reused permanent .Reverted successor refuses triple while .Recorded succeeds; 3 rowless denial modes survive restart.
	d2 := lt_sub(root, "reused-succ")
	triple := lt_group(t, d2, "run", 3)
	dt, ok_t := lt_parse_disk(t, strip_v1 = true)
	if !ok_t do return
	_, clean := ledger_undo_group(&dt, triple[0])
	dt.next_change_id = 7
	append(&dt.changes, Ledger_Change{entry_id = "gone", change_id = 7, action = .Reverted})
	if _, bad_s := ledger_undo_group(&dt, triple[0]); clean == "" && bad_s != "" do hit += {.Reused_Rev}
	dt.changes[6].action = .Recorded
	if _, good_s := ledger_undo_group(&dt, triple[0]); good_s == "" do hit += {.Rec_Succ}

	rem := fmt.tprintf("%s/removed", d2)
	testing.expect(t, tk_write(rem, "original"))
	cid, saved, why := ledger_record_undoable_removal_internal("removed", .Prompt, rem, "user", "", "")
	testing.expect(t, saved, why)
	orig_v1 := lt_v1(lt_read(ledger_file_path()))
	for mode in 0 ..< 3 {
		prior, parsed, _ := ledger_parse(orig_v1, context.temp_allocator)
		testing.expect(t, parsed)
		clear(&prior.changes)
		for i in 0 ..< LEDGER_MAX_CHANGES {
			if i == 0 && mode == 2 do continue
			row := Ledger_Change{entry_id = "other", change_id = cid + 1 + u64(i), kind = .Prompt}
			if i == 0 && mode == 0 do row.change_id = cid - 1
			if i == 0 && mode == 1 do row.entry_id = "removed"
			append(&prior.changes, row)
		}
		prior.next_change_id = cid + LEDGER_MAX_CHANGES
		lt_save_reload(t, d2, ledger_serialize(&prior))
		_, rec_ok, rec_err := ledger_record_internal("other", .Prompt, triple[0].path, "user", "", "")
		testing.expect(t, rec_ok, rec_err)
		ledger_reset(d2)
		rm, _ := apply_ledger_undo({change_id = cid}, {kind = .UI})
		ub, _ := apply_ledger_undo({since_ts = 1}, {kind = .UI})
		testing.expectf(t, !rm.ok && ub.ok && !os.exists(rem), "rowless denial %d", mode)
		if !rm.ok && ub.ok && !os.exists(rem) do hit += {.Rowless_Deny}
		if os.exists(rem) do os.remove(rem)
	}

	// 3. Valid vs duplicate successor proof survives subsequent mutation & eviction.
	for duplicate in ([2]bool{false, true}) {
		sub := lt_sub(root, duplicate ? "succ-dup" : "succ-ok")
		x, grp := lt_group(t, sub, "other", 1)[0], lt_group(t, sub, "legacy", 3)
		if duplicate {
			_, sok, serr := ledger_record_internal(x.id, .Prompt, x.path, "user", "", "")
			if !testing.expect(t, sok, serr) do return
		} else {
			ux, _ := apply_ledger_undo({id = x.id}, {kind = .UI})
			if !testing.expect(t, ux.ok, ux.error) do return
		}
		ds, ok_s := lt_parse_disk(t, strip_v1 = true)
		if !ok_s do return
		if duplicate {
			ds.changes[0].change_id = ds.next_change_id
			lt_pad_changes(&ds)
		}
		_, proof := ledger_undo_group(&ds, grp[0])
		testing.expect(t, (proof != "") == duplicate)
		lt_save_reload(t, sub, ledger_serialize(&ds))
		id := duplicate ? "new" : x.id
		_ = lt_rec(t, id, .Prompt, fmt.tprintf("%s/%s", sub, id), "later")
		ledger_reset(sub)
		ru, _ := apply_ledger_undo({id = grp[0].id}, {kind = .UI})
		if ru.ok != duplicate do hit += duplicate ? {.Succ_Dup} : {.Succ_Sealed}
		lt_expect_files(t, grp, duplicate ? "after" : "before")
		lt_check(t)
	}

	// 4. Legacy high-water tail survives ledger_plan_drop/publish_drop AND clean OOB recovery.
	for drop in ([2]bool{true, false}) {
		sub := lt_sub(root, drop ? "tail-drop" : "tail-oob")
		x := lt_group(t, sub, "other", 1)[0]
		if !drop {
			testing.expect(t, tk_write(x.path, "external"))
			chk, _ := apply_ledger_check({id = x.id})
			testing.expect(t, chk.ok && strings.contains(chk.data, `"clean":0`))
		}
		grp := lt_group(t, sub, "legacy", 3)
		lt_save_reload(t, sub, lt_v1(lt_read(ledger_file_path())))
		if drop {
			da, err := ledger_begin_admission()
			plan, perr := ledger_plan_drop(&da, x.id, x.kind, x.path, "remove", "drop")
			uncertain := false
			pub_err := err == "" && perr == "" ? ledger_publish_drop(plan, &uncertain) : "skip"
			same := lt_read(ledger_file_path()) == ledger_serialize(&da)
			ledger_end_admission()
			if !testing.expect(t, err == "" && perr == "" && plan.change.change_id != 0 && pub_err == "" && same, perr) do return
		} else {
			testing.expect(t, tk_write(x.path, "after"))
			chk, _ := apply_ledger_check({id = x.id})
			testing.expect(t, chk.ok && strings.contains(chk.data, `"clean":1`))
		}
		ledger_reset(sub)
		ug, _ := apply_ledger_undo({id = grp[0].id}, {kind = .UI})
		if ug.ok do hit += drop ? {.Tail_Drop} : {.Tail_OOB}
		lt_expect_files(t, grp, "before")
		lt_check(t)
	}

	// 5. Pair-witness duplicate eviction: earlier claim on successor pair's peer stays denied after eviction.
	d5 := lt_sub(root, "peer-witness")
	grp5 := lt_group(t, d5, "legacy", 3)
	_ = lt_group(t, d5, "pair", 2)
	dp, ok_p := lt_parse_disk(t, strip_v1 = true)
	if !ok_p do return
	peer := dp.changes[6].linked_change_id
	if !testing.expect(t, peer == dp.changes[7].change_id) do return
	dp.changes[0] = Ledger_Change{entry_id = "gone", change_id = peer, kind = .Prompt}
	lt_pad_changes(&dp)
	_, p_err := ledger_undo_group(&dp, grp5[0])
	testing.expect(t, p_err != "")
	lt_save_reload(t, d5, ledger_serialize(&dp))
	_ = lt_rec(t, "new", .Prompt, fmt.tprintf("%s/new", d5), "new")
	ledger_reset(d5)
	all_denied := true
	for e in grp5 {
		ug, _ := apply_ledger_undo({id = e.id}, {kind = .UI})
		if ug.ok || !strings.contains(ug.error, "conflicting prior history") || lt_read(e.path) != "after" do all_denied = false
	}
	if all_denied do hit += {.Peer_Dup}
	lt_check(t)

	testing.expect_value(t, hit, bit_set[Proof]{.End_Miss, .End_Null, .Reused_Rev, .Rec_Succ, .Rowless_Deny, .Succ_Sealed, .Succ_Dup, .Tail_Drop, .Tail_OOB, .Peer_Dup})
}

// ---- 21. Legacy denial persistence across eviction/supersession & clean check non-sealing ----

@(test)
ledger_legacy_denial_persistence_and_clean_check :: proc(t: ^testing.T) {
	root := lt_home(t, "denial")

	// 1. Nonreciprocal pair (plain & with malformed group_id) refused; stays denied across 5 evictions; expires on supersession.
	d1 := lt_sub(root, "accuser")
	pair := lt_group(t, d1, "move", 2)
	legacy := lt_v1(lt_read(ledger_file_path()))
	plain_broken, _ := strings.replace_all(legacy, `,"linked_change_id":3`, "", context.temp_allocator)
	lt_save_reload(t, d1, plain_broken)
	for e in pair {
		r, _ := apply_ledger_undo({change_id = e.change_id}, {kind = .UI})
		testing.expect(t, !r.ok, "nonreciprocal pair")
	}
	_, _ = apply_ledger_undo({since_ts = 1}, {kind = .UI})
	lt_expect_files(t, pair, "after")

	broken, _ := strings.replace_all(plain_broken, `"linked_change_id":4`, `"linked_change_id":4,"group_id":null`, context.temp_allocator)
	d, parsed, _ := ledger_parse(broken, context.temp_allocator)
	if !testing.expect(t, parsed) do return
	lt_pad_changes(&d, LEDGER_MAX_CHANGES, "other")
	lt_save_reload(t, d1, ledger_serialize(&d))
	other := fmt.tprintf("%s/other", d1)
	for i in 0 ..< 5 {
		r, _ := apply_ledger_undo({id = pair[1].id}, {kind = .UI})
		testing.expectf(t, !r.ok, "denied after %d evictions", i)
		_ = lt_rec(t, "other", .Prompt, other, "other")
		ledger_reset(d1)
	}
	lt_expect_files(t, pair, "after")
	_ = lt_rec(t, pair[1].id, .Prompt, pair[1].path, "fresh")
	ledger_reset(d1)
	u, _ := apply_ledger_undo({id = pair[1].id}, {kind = .UI})
	testing.expect(t, u.ok && lt_read(pair[1].path) == "after", "denial expires on genuine supersession")
	lt_check(t)

	// 2. Duplicate handles stay denied across non-evicting and evicting supersession of peer.
	for evict in ([2]bool{false, true}) {
		sub := lt_sub(root, evict ? "dup-evict" : "dup-keep")
		for id in ([2]string{"a", "b"}) {
			f := fmt.tprintf("%s/%s", sub, id)
			testing.expect(t, tk_write(f, "original"))
			_, rok, rerr := ledger_record_undoable_removal_internal(id, .Prompt, f, "user", "", "")
			testing.expect(t, rok, rerr)
		}
		dd, ok_d := lt_parse_disk(t, strip_v1 = true)
		if !ok_d do return
		dd.entries[0].change_id = dd.entries[1].change_id
		clear(&dd.changes)
		if evict do append(&dd.changes, Ledger_Change{entry_id = "a", change_id = dd.next_change_id, kind = .Prompt, undoable = true})
		lt_pad_changes(&dd)
		lt_save_reload(t, sub, ledger_serialize(&dd))
		before, _ := apply_ledger_undo({id = "b"}, {kind = .UI})
		testing.expect(t, !before.ok)
		for id in ([2]string{"other", "a"}) {
			if !evict && id == "other" do continue
			_ = lt_rec(t, id, .Prompt, fmt.tprintf("%s/%s", sub, id), "new")
			ledger_reset(sub)
		}
		after, _ := apply_ledger_undo({id = "b"}, {kind = .UI})
		testing.expectf(t, !after.ok && !os.exists(fmt.tprintf("%s/b", sub)), "evict=%v", evict)
		lt_check(t)
	}

	// 3. Clean ledger_check does not mutate disk or live admission state (contradictory claims & full Denied register).
	d3 := lt_sub(root, "clean-check")
	x, grp := lt_group(t, d3, "other", 1)[0], lt_group(t, d3, "legacy", 3)
	ux, _ := apply_ledger_undo({id = x.id}, {kind = .UI})
	if !testing.expect(t, ux.ok, ux.error) do return
	legacy3 := lt_v1(lt_read(ledger_file_path()))
	for full in ([2]bool{false, true}) {
		dc, ok_c, _ := ledger_parse(legacy3, context.temp_allocator)
		if !testing.expect(t, ok_c) do return
		if full {
			members := make([]Ledger_Member, LEDGER_MAX_ENTRIES - 2, context.temp_allocator)
			for &m in members {
				dc.next_change_id += 1
				m.entry.change_id = dc.next_change_id
			}
			dc.groups = make([dynamic]Ledger_Group, context.temp_allocator)
			append(&dc.groups, Ledger_Group{phase = .Denied, identity = x.hash, members = members})
		} else {
			dc.entries[1].change_id = dc.entries[2].change_id
		}
		body := ledger_serialize(&dc)
		lt_save_reload(t, d3, body)
		before_ad, err_b := ledger_begin_admission()
		ledger_end_admission()
		chk, _ := apply_ledger_check({id = grp[0].id})
		after_ad, err_a := ledger_begin_admission()
		ledger_end_admission()
		testing.expectf(t, err_b == "" && err_a == "" && chk.ok && strings.contains(chk.data, `"clean":1`) && lt_read(ledger_file_path()) == body && ledger_serialize(&after_ad) == ledger_serialize(&before_ad), "full=%v", full)
	}
}

// ---- 22. Concurrency: skills_mu -> write_mu lock order & check barrier across failed batch install ----

@(test)
ledger_concurrency_lock_order_and_write_barrier :: proc(t: ^testing.T) {
	root := lt_home(t, "conc")

	// 1. Domain writer commits while Undo waits on skills_mu; writer precedes Undo without deadlock.
	d1 := lt_sub(root, "lock-order")
	sp := fmt.tprintf("%s/skill.md", d1)
	for text in ([2]string{"before", "after"}) do _ = lt_rec(t, "skill:order", .Skill, sp, text)
	sync.lock(&skills_mu)
	undone := false
	th1 := thread.create_and_start_with_data(&undone, proc(p: rawptr) {
		sync.sema_post(&lt_skill_committing)
		r, _ := apply_ledger_undo({id = "skill:order"}, {kind = .UI})
		(^bool)(p)^ = r.ok
	})
	sync.sema_wait(&lt_skill_committing)
	testing.expect(t, tk_write(sp, "writer"))
	_, saved, why := ledger_record_internal("skill:order", .Skill, sp, "user", "", "")
	sync.unlock(&skills_mu)
	thread.join(th1)
	thread.destroy(th1)
	testing.expect(t, undone && saved && lt_read(sp) == "after", why)
	lt_check(t)

	// 2. Concurrent ledger_check blocks across failed 2-file memory batch install+rollback and never sees false OOB.
	d2 := lt_sub(root, "check-barrier")
	b := Memory_File_Batch{mem_dir = d2, caller = {kind = .UI}, link_pair = true}
	for name in ([2]string{"left", "right"}) {
		p := fmt.tprintf("%s/%s", d2, name)
		_ = lt_rec(t, fmt.tprintf("memory:%s", name), .Memory, p, "before")
		i, _ := memory_batch_load(&b, name, p)
		memory_batch_mark_dirty(&b, i, "after", "edit", i == 0)
	}
	body := lt_read(ledger_file_path())
	clean := false
	th2 := thread.create_and_start_with_data(&clean, proc(p: rawptr) {
		sync.sema_wait(&lt_check_start)
		sync.sema_post(&lt_check_ready)
		r, _ := apply_ledger_check({id = "memory:left"})
		(^bool)(p)^ = r.ok && strings.contains(r.data, `"out_of_band":[]`)
	})
	memory_write_set_fail_hook(proc(path: string) -> bool {
		if strings.has_suffix(path, "/right") && lt_read(path) == "before" {
			sync.sema_post(&lt_check_start)
			sync.sema_wait(&lt_check_ready)
		}
		return false
	})
	lt_fail_at = 1
	ledger_write_fail_hook = lt_fail_write
	_, err := memory_batch_commit(&b, "user", "edit")
	lt_reset_hooks()
	thread.join(th2)
	thread.destroy(th2)
	testing.expect(t, strings.contains(err, "injected") && clean && lt_read(ledger_file_path()) == body, err)
	for i in 0 ..< b.count do testing.expect_value(t, lt_read(b.files[i].abs), "before")
	lt_check(t)
}

// ---- 23. Producer intervening edits, unsafe rollback backup retention & recall editor bytes ----

@(test)
ledger_producer_intervening_edits_and_unsafe_rollback :: proc(t: ^testing.T) {
	root := lt_home(t, "intervening")

	// 1. Clean skill save failure rolls back file + removes backups; external edit preserves edit & retains "before" backup.
	d1 := lt_sub(root, "skill-fail")
	sf := fmt.tprintf("%s/SKILL.md", d1)
	testing.expect(t, tk_write(sf, "before"))
	lt_fail_at = 1
	ledger_write_fail_hook = lt_fail_write
	cid, err := skill_commit_ledger_and_sync(d1, sf, "example", "after", "before", true, "atlas", "edit", "summary", false, patch = .Skill_Patch)
	ledger_write_fail_hook = nil
	ledger_reset(d1)
	testing.expect(t, cid == 0 && strings.contains(err, "injected") && lt_read(sf) == "before" && !ledger_has_entry("skill:example") && !os.exists(ledger_file_path()) && lt_bak_count(d1) == 0, err)

	lt_edit_at_marker = sf
	ledger_write_fail_hook = proc() -> bool { _ = tk_write(lt_edit_at_marker, "intervening"); return true }
	_, err = skill_commit_ledger_and_sync(d1, sf, "example", "after", "before", true, "atlas", "edit", "summary", false)
	lt_reset_hooks()
	bdir := fmt.tprintf("%s/%s", d1, LEDGER_BACKUPS_DIR)
	bfiles, _ := os.read_all_directory_by_path(bdir, context.temp_allocator)
	retained := false
	for bf in bfiles do if lt_read(fmt.tprintf("%s/%s", bdir, bf.name)) == "before" do retained = true
	testing.expect(t, err != "" && lt_read(sf) == "intervening" && retained, "retain original backup when rollback is unsafe")

	// 2. Skill intervening edit during staging; memory batch rollback preserves intervening edit on file 1.
	d2 := lt_sub(root, "stage-edit")
	a_path := fmt.tprintf("%s/a", d2)
	lt_edit_at_marker = a_path
	testing.expect(t, tk_write(a_path, "before"))
	memory_write_set_fail_hook(proc(path: string) -> bool { if path == lt_edit_at_marker do _ = tk_write(path, "intervening"); return false })
	_, err = skill_commit_ledger_and_sync(d2, a_path, "note", "after", "before", true, "user", "edit", "edit", false)
	memory_write_set_fail_hook(nil)
	testing.expect(t, err != "" && lt_read(a_path) == "intervening")

	mb := Memory_File_Batch{mem_dir = d2, caller = {kind = .UI}, link_pair = true}
	for name in ([2]string{"a", "b"}) {
		fp := fmt.tprintf("%s/%s", d2, name)
		testing.expect(t, tk_write(fp, "before"))
		i, _ := memory_batch_load(&mb, name, fp)
		memory_batch_mark_dirty(&mb, i, "after", "edit", i == 0)
	}
	memory_write_set_fail_hook(proc(path: string) -> bool {
		if !strings.has_suffix(path, "/b") do return false
		_ = tk_write(lt_edit_at_marker, "intervening")
		return true
	})
	_, err = memory_batch_commit(&mb, "user", "edit")
	lt_reset_hooks()
	testing.expect(t, err != "" && lt_read(a_path) == "intervening")

	// 3. Recall Memory_Write followed by Undo preserves external editor bytes rather than stale baseline.
	env := lt_ir_env(t, "recall-oob")
	defer ir_env_end(&env)
	ui := Caller{kind = .UI}
	first := run_command(Memory_Write{op = "add", target = "recall", kind = "fact", text = "Original editor convention"}, ui)
	if !testing.expect(t, first.ok, first.error) do return
	rpath := fmt.tprintf("%s/memory/recall/fact.md", env.notes)
	external, _ := strings.replace_all(lt_read(rpath), "Original editor convention", "Outside editor convention", context.temp_allocator)
	testing.expect(t, strings.contains(external, "Outside editor convention") && tk_write(rpath, external))
	second := run_command(Memory_Write{op = "add", target = "recall", kind = "fact", text = "Another independent note"}, ui)
	testing.expect(t, second.ok && lt_read(rpath) != external, second.error)
	u := run_command(Ledger_Undo{id = "memory:recall/fact.md"}, ui)
	testing.expect(t, u.ok && lt_read(rpath) == external, u.error)
	lt_check(t)
}

// ---- 24. Policy store: intervening edits, capacity cap & malformed store guards ----

@(test)
ledger_policy_store_safety_capacity_and_malformed_guards :: proc(t: ^testing.T) {
	root := lt_home(t, "policy-sec", set_home = true)

	// 1. Intervening policy store edit preserved during both Undo and ordinary policy_set_internal.
	for mode in ([2]string{"undo", "write"}) {
		_ = lt_sub(root, mode, set_home = true)
		if mode == "undo" do lt_policy_set(t, "a", 3, "a")
		lt_policy_set(t, "b", 3, "b")
		prior_ledger := lt_read(ledger_file_path())
		memory_write_set_fail_hook(proc(path: string) -> bool {
			if path == runtime_policies_path() {
				raw, _ := strings.replace_all(lt_read(path), `"why":"b"`, `"why":"intervening"`, context.temp_allocator)
				_ = tk_write(path, raw)
			}
			return false
		})
		if mode == "undo" {
			r, _ := apply_ledger_undo({id = "policy:a"}, {kind = .UI})
			testing.expect(t, !r.ok)
		} else {
			_, err := policy_set_internal("a", POLICY_KIND_ERROR_STREAK, true, 3, 3, "", "pi", "", "a", "user")
			testing.expect(t, err != "" && lt_read(ledger_file_path()) == prior_ledger)
		}
		memory_write_set_fail_hook(nil)
		testing.expect(t, strings.contains(lt_read(runtime_policies_path()), "intervening"))
	}

	// 2. Full RUNTIME_POLICIES_MAX store blocks bulk Undo prefix before touching independent file.
	d2 := lt_sub(root, "cap", set_home = true)
	lt_policy_set(t, "original")
	pp := runtime_policies_path()
	body := lt_read(pp)
	row := body[strings.index(body, "[") + 1:strings.last_index(body, "]")]
	rows := make([]string, RUNTIME_POLICIES_MAX, context.temp_allocator)
	for &s, i in rows do s, _ = strings.replace_all(row, `"original"`, fmt.tprintf(`"other%d"`, i), context.temp_allocator)
	full := fmt.tprintf(`{{"version":1,"policies":[%s]}}`, strings.join(rows, ",", context.temp_allocator))
	testing.expect(t, tk_write(pp, full))
	_, _ = apply_ledger_check({id = "policy:original"})
	ind := lt_group(t, d2, "independent", 1)[0]
	prior := lt_read(ledger_file_path())
	r_full, _ := apply_ledger_undo({since_ts = 1}, {kind = .UI})
	testing.expect(t, !r_full.ok && strings.contains(r_full.error, "capacity") && lt_read(pp) == full && lt_read(ind.path) == "after" && lt_read(ledger_file_path()) == prior, r_full.error)

	// 3. Malformed policy store table refuses rewrite & policy undo while allowing independent file undo; legacy store accepted.
	d3 := lt_sub(root, "malformed", set_home = true)
	lt_policy_set(t, "target")
	lt_policy_set(t, "unrelated")
	pp3 := runtime_policies_path()
	good := lt_read(pp3)
	offset := strings.index(good, `"id":"unrelated"`)
	for pair in ([7][2]string{
		{`"threshold":3`, `"threshold":"3"`}, {`"threshold":3`, `"threshold":3.1`},
		{`"threshold":3`, `"threshold":0`}, {`"scope_harnesses":"pi"`, `"scope_harnesses":42`},
		{`"shadow_mode":false`, `"shadow_mode":0`}, {`"version":1`, `"version":2`},
		{`"id":"unrelated"`, `"id":"target"`},
	}) {
		start := pair[0] == `"version":1` ? 0 : offset
		tail, _ := strings.replace_all(good[start:], pair[0], pair[1], context.temp_allocator)
		bad := fmt.tprintf("%s%s", good[:start], tail)
		testing.expect(t, bad != good && tk_write(pp3, bad))
		active, _ := policy_active_apply({}, {kind = .UI})
		_, err := policy_set_internal("new", POLICY_KIND_ERROR_STREAK, true, 3, 3, "", "pi", "", "", "user")
		u, _ := apply_ledger_undo({id = "policy:target"}, {kind = .UI})
		testing.expect(t, (!active.ok || !strings.contains(active.data, "unrelated")) && err != "" && !u.ok && lt_read(pp3) == bad)
	}
	valid_f := lt_group(t, d3, "valid", 1)[0]
	bulk, _ := apply_ledger_undo({since_ts = 1}, {kind = .UI})
	legacy_p, _ := strings.replace_all(good, `,"shadow_mode":false,"shadow_until_ts":0`, "", context.temp_allocator)
	testing.expect(t, bulk.ok && lt_read(valid_f.path) == "before" && tk_write(pp3, legacy_p))
	_, err := policy_set_internal("new", POLICY_KIND_ERROR_STREAK, true, 3, 3, "", "pi", "", "", "user")
	testing.expect(t, err == "" && strings.contains(lt_read(pp3), `"id":"unrelated"`), err)
	lt_check(t)
}

// ---- 25. Held policy delivery, whole-file store alias, root alias restart & APFS destination alias ----

@(test)
ledger_policy_hold_delivery_and_alias_isolation :: proc(t: ^testing.T) {
	root := lt_home(t, "policy-alias", set_home = true)

	// 1. Destination alias reservations: parent dir conflicts, sibling does not; Darwin case-insensitive APFS alias.
	lower, upper := fmt.tprintf("%s/agents.md", root), fmt.tprintf("%s/AGENTS.md", root)
	dd := Ledger_Data{groups = make([dynamic]Ledger_Group, context.temp_allocator)}
	append(&dd.groups, Ledger_Group{phase = .Restoring, members = []Ledger_Member{{entry = {id = "held", path = lower}}}})
	testing.expect(t, ledger_write_refusal(&dd, "parent", fmt.tprintf("%s/", root)) != "" && ledger_write_refusal(&dd, "sibling", fmt.tprintf("%s/agents.md.bak", root)) == "")
	when ODIN_OS == .Darwin {
		testing.expect(t, ledger_write_refusal(&dd, "missing", upper) != "" && tk_write(lower, "held"))
		dd.groups[0].phase = .Held
		dd.groups[0].members[0].entry.path = upper
		testing.expect(t, ledger_write_refusal(&dd, "existing", lower) != "")
	}

	// 2. Held policy excludes delivery & blocks whole-file alias while allowing independent policy updates.
	d1 := lt_sub(root, "hold", set_home = true)
	for threshold in ([2]int{3, 5}) do lt_policy_set(t, "held", threshold)
	lt_fail_at = 3
	ledger_write_fail_hook = lt_fail_write
	r, _ := apply_ledger_undo({id = "policy:held"}, {kind = .UI})
	ledger_write_fail_hook = nil
	testing.expect(t, !r.ok && lt_fail_at == 0)
	ledger_reset(d1)
	lt_check(t)
	_, denied := policy_set_internal("held", POLICY_KIND_ERROR_STREAK, true, 4, 3, "", "pi", "", "", "user")
	_, alias_ok, _ := ledger_record_internal("whole", .Prompt, runtime_policies_path(), "user", "", "")
	testing.expect(t, denied != "" && !alias_ok)
	lt_policy_set(t, "other", 4)
	active, _ := policy_active_apply({}, {kind = .UI})
	testing.expect(t, active.ok && !strings.contains(active.data, `"id":"held"`) && strings.contains(active.data, `"id":"other"`), active.data)
	ledger_reset(d1)
	u, _ := apply_ledger_undo({id = "policy:held"}, {kind = .UI})
	both, _ := policy_active_apply({}, {kind = .UI})
	testing.expect(t, u.ok && both.ok && strings.contains(both.data, `"id":"held"`) && strings.contains(both.data, `"id":"other"`), both.data)
	lt_check(t)

	// 3. Parent symlink alias: held whole-file owner blocks logical policy undo; owner completes cleanly.
	d2 := lt_sub(root, "store-alias")
	alias2 := fmt.tprintf("%s/alias", d2)
	lt_symlink(t, d2, alias2)
	home_root = fmt.tprintf("%s/data", alias2)
	_ = os.make_directory_all(home_root)
	pp2 := fmt.tprintf("%s/data/runtime-policies.json", d2)
	lt_policy_set(t, "one")
	orig2 := lt_read(pp2)
	for bytes in ([2]string{orig2, fmt.tprintf("%s\n", orig2)}) do _ = lt_rec(t, "whole", .Prompt, pp2, bytes)
	d_al, ok_al := lt_parse_disk(t)
	if !ok_al do return
	for &g in d_al.groups do if g.members[0].entry.id == "whole" {
		g.phase, g.actor, g.completed = .Held, "user", 1
		for &e in d_al.entries do if e.id == "whole" do e.snapshot_path, e.prev_snapshot_path = "", ""
	}
	testing.expect(t, tk_write(pp2, orig2))
	lt_save_reload(t, d2, ledger_serialize(&d_al))
	lt_check(t)
	u_pol, _ := apply_ledger_undo({id = "policy:one"}, {kind = .UI})
	u_own, _ := apply_ledger_undo({id = "whole"}, {kind = .UI})
	testing.expect(t, !u_pol.ok && lt_read(pp2) == orig2 && u_own.ok, u_own.error)

	// 4. home_root changes from symlink alias to canonical fs_real across restart -> clean policy check & Undo.
	d3 := lt_sub(root, "root-restart")
	alias3 := fmt.tprintf("%s/alias", d3)
	lt_symlink(t, d3, alias3)
	home_root = fmt.tprintf("%s/data", alias3)
	_ = os.make_directory_all(home_root)
	for threshold in ([2]int{3, 4}) do lt_policy_set(t, "one", threshold)
	home_root = fs_real(home_root)
	ledger_reset(d3)
	before3 := lt_read(ledger_file_path())
	chk3, _ := apply_ledger_check({id = "policy:one"})
	testing.expect(t, chk3.ok && lt_read(ledger_file_path()) == before3, "policy-domain check after root alias changed")
	u3, _ := apply_ledger_undo({id = "policy:one"}, {kind = .UI})
	testing.expect(t, u3.ok && strings.contains(lt_read(runtime_policies_path()), `"threshold":3`), u3.error)
	lt_check(t)
}

// ---- 26. Skill authority: unconfirmed hold, stats reconciliation & Skill_Verify gating ----

@(test)
ledger_skill_authority_hold_graduation_and_verify :: proc(t: ^testing.T) {
	env := lt_ir_env(t, "skill-auth")
	defer ir_env_end(&env)

	// 1. Interrupted skill undo is never exported as active.
	p_held := fmt.tprintf("%s/skills/held/SKILL.md", env.notes)
	for status in ([2]string{"active", "archived"}) do _ = lt_rec(t, "skill:held", .Skill, p_held, lt_skill_md("held", status))
	lt_fail_at = 2
	ledger_write_fail_hook = lt_fail_write
	rh, _ := apply_ledger_undo({id = "skill:held"}, {kind = .UI})
	ledger_write_fail_hook = nil
	testing.expect(t, !rh.ok && lt_fail_at == 0)
	skills_snapshot_reset_for_test()
	recs, err := skills_list_records(context.temp_allocator)
	testing.expect(t, err == "", err)
	for rec in recs do testing.expect(t, rec.meta.name != "held" || rec.effective_status != "active")
	lt_check(t)

	// 2. skill-stats.json failure holds graduation, reserves skill & parent dir, blocks use/record until retry reconciles.
	p_grad := fmt.tprintf("%s/skills/rewrite/SKILL.md", env.notes)
	for ver in 1 ..= 2 do _ = lt_rec(t, "skill:rewrite", .Skill, p_grad, lt_skill_md("rewrite", "draft", ver))
	testing.expect(t, tk_write(skills_stats_path(), `{"rewrite":{"graduated_version":2,"last_version":2,"usage_count":4}}`))
	memory_write_set_fail_hook(proc(p: string) -> bool { return p == skills_stats_path() || strings.has_suffix(p, "/skill-stats.json") })
	rg, _ := apply_ledger_undo({id = "skill:rewrite"}, {kind = .UI})
	testing.expect(t, !rg.ok && strings.contains(rg.error, "reconciliation"), rg.error)
	ledger_reset(env.data_root)
	lt_check(t)
	testing.expect(t, ledger_reserved("skill:rewrite") && ledger_reserved("parent", fs_real(fmt.tprintf("%s/skills/rewrite", env.notes))))
	usage, _ := skill_record_use_apply({name = "rewrite", trigger = "user", harness = "pi"}, {kind = .UI})
	_, rec_ok, _ := ledger_record_internal("skill:rewrite", .Skill, p_grad, "user", "", "")
	testing.expect(t, !usage.ok && !rec_ok)
	memory_write_set_fail_hook(nil)
	ug, _ := apply_ledger_undo({id = "skill:rewrite"}, {kind = .UI})
	stats := skills_stats_load_locked()
	testing.expect(t, ug.ok && !ledger_reserved("skill:rewrite") && stats["rewrite"].graduated_version == 0 && stats["rewrite"].usage_count == 4, ug.error)

	// 3. Skill_Verify waits for .Released across Restoring, Held, Released, and rejects corrupt ledger (run_checks=false/true).
	_, initialized := git_run(env.proj_dir, "init", "-q")
	if !testing.expect(t, initialized) do return
	p_ver := skill_file_path("pending")
	raw := lt_skill_md("pending", "active")
	for bytes in ([2]string{raw, fmt.tprintf("%schanged", raw)}) do _ = lt_rec(t, "skill:pending", .Skill, p_ver, bytes)
	cmd := Skill_Verify{name = "pending", project_root = env.proj_dir, confirm_digest = skill_verify_checks_digest(raw, fs_real(env.proj_dir))}
	for phase in ([3]Ledger_Phase{.Restoring, .Held, .Released}) {
		lt_fail_at = phase == .Restoring ? 2 : (phase == .Held ? 3 : 0)
		ledger_write_fail_hook = lt_fail_write
		uv, _ := apply_ledger_undo({id = "skill:pending"}, {kind = .UI})
		ledger_write_fail_hook = nil
		if !testing.expect(t, uv.ok == (phase == .Released) && lt_read(p_ver) == raw, uv.error) do return
		ledger_reset(env.data_root)
		lt_check(t)
		for run in ([2]bool{false, true}) {
			cmd.run_checks = run
			rv, _ := skill_verify_apply(cmd, {kind = .UI})
			testing.expectf(t, rv.ok == (phase == .Released), "phase=%v run=%v: %s", phase, run, rv.error)
		}
	}
	lt_save_reload(t, env.data_root, "invalid")
	for run in ([2]bool{false, true}) {
		cmd.run_checks = run
		rv, _ := skill_verify_apply(cmd, {kind = .UI})
		testing.expect(t, !rv.ok)
	}
}

// ---- 27 & 28. Held skill cold exports, unsafe profile symlink guard & explicit projection ----

@(test)
ledger_held_skill_rechecks_raw_and_cold_exports :: proc(t: ^testing.T) {
	env := lt_ir_env(t, "cold-skill")
	defer ir_env_end(&env)
	path := fmt.tprintf("%s/skills/recheck/SKILL.md", env.notes)
	raw := lt_skill_md("recheck", "active")
	for bytes in ([2]string{raw, fmt.tprintf("%supdated", raw)}) do _ = lt_rec(t, "skill:recheck", .Skill, path, bytes)
	testing.expect(t, tk_write(fmt.tprintf("%s/skills/sibling/SKILL.md", env.notes), lt_skill_md("sibling", "active")))
	_, err := skills_sync_harnesses()
	testing.expect(t, err == "", err)
	root := skills_harness_export_root()
	profile := fmt.tprintf("%s/test", agy_profiles_root())
	_ = os.make_directory_all(profile)
	testing.expect(t, agy_sync_profile_plugin_link(profile))

	blocked := fmt.tprintf("%s/pi-explicit/recheck", root)
	lt_symlink(t, env.notes, blocked)
	stop, _ := apply_ledger_undo({id = "skill:recheck"}, {kind = .UI})
	testing.expect(t, !stop.ok && strings.contains(stop.error, "withdraw") && ledger_reserved("skill:recheck") && lt_read(path) == fmt.tprintf("%supdated", raw))
	os.remove(blocked)

	lt_fail_at, lt_edit_at_marker = 2, path
	ledger_write_fail_hook = lt_edit_during_undo
	r, _ := apply_ledger_undo({id = "skill:recheck"}, {kind = .UI})
	lt_reset_hooks()
	testing.expect(t, !r.ok && ledger_reserved("skill:recheck"))
	ledger_reset(env.data_root)
	lt_check(t)

	proj_mount := fmt.tprintf("pi-projects/%s", skill_project_hash(skills_canonical_cwd(env.root)))
	mounts := [4]string{"pi", proj_mount, "agy-plugin/skills", "pi-explicit"}
	for m in mounts do testing.expect(t, tk_write(fmt.tprintf("%s/%s/recheck/SKILL.md", root, m), "stale"))
	link := fmt.tprintf("%s/config/plugins/deckhand-skills", profile)
	profiles := make([dynamic]string, context.temp_allocator)
	testing.expect(t, len(skills_launch_dirs_for("pi", env.root, context.temp_allocator, &profiles)) == 1)
	testing.expect(t, !os.exists(fmt.tprintf("%s/agy-plugin/skills/recheck/SKILL.md", root)) && !memory_is_symlink_path(link) && agy_sync_profile_plugin_link(profile))
	for m in mounts do testing.expect(t, !os.exists(fmt.tprintf("%s/%s/recheck/SKILL.md", root, m)), m)

	good, manifest := lt_read(ledger_file_path()), skills_asset_manifests_path()
	trust := `{"missing":{"manifest_sha256":"abc","file_count":1,"updated_ts":1}}`
	testing.expect(t, tk_write(manifest, trust))
	lt_save_reload(t, env.data_root, "broken")
	unsafe_profile, outside := fmt.tprintf("%s/unsafe", agy_profiles_root()), fmt.tprintf("%s/foreign", env.root)
	_ = os.make_directory_all(unsafe_profile)
	_ = os.make_directory_all(fmt.tprintf("%s/plugins", outside))
	foreign_link := fmt.tprintf("%s/plugins/deckhand-skills", outside)
	lt_symlink(t, outside, fmt.tprintf("%s/config", unsafe_profile))
	lt_symlink(t, root, foreign_link)
	launch_blocked := false
	clear(&profiles)
	_ = skills_launch_dirs_for("pi", env.root, context.temp_allocator, &profiles, &launch_blocked)
	testing.expect(t, launch_blocked && memory_is_symlink_path(foreign_link) && !memory_is_symlink_path(link))
	os.remove(fmt.tprintf("%s/config", unsafe_profile))
	launch_blocked = false
	testing.expect(t, len(skills_launch_dirs_for("pi", env.root, context.temp_allocator, &profiles, &launch_blocked)) == 0 && len(profiles) == 0 && !launch_blocked && !memory_is_symlink_path(link) && !agy_sync_profile_plugin_link(profile))
	_, sync_err := skills_sync_harnesses()
	testing.expect(t, sync_err != "" && os.exists(fmt.tprintf("%s/pi/sibling/SKILL.md", root)) && lt_read(manifest) == trust && !memory_is_symlink_path(link))
	testing.expect(t, tk_write(ledger_file_path(), good) && tk_write(path, raw))
	u, _ := apply_ledger_undo({id = "skill:recheck"}, {kind = .UI})
	testing.expect(t, u.ok && os.exists(fmt.tprintf("%s/pi/recheck/SKILL.md", root)), u.error)
	lt_check(t)
}

@(test)
ledger_explicit_skill_projection_and_identity :: proc(t: ^testing.T) {
	env := lt_ir_env(t, "profile-only")
	defer ir_env_end(&env)
	root, project := skills_harness_export_root(), skills_canonical_cwd(env.root)
	for slug in ([4]string{"named", "local", "archived", "other"}) {
		status := slug == "archived" ? "archived" : "draft"
		scope := slug == "local" ? fmt.tprintf("scope_projects: %s\n", project) : (slug == "other" ? "scope_harnesses: claude\n" : "")
		testing.expect(t, tk_write(skill_file_path(slug), lt_skill_md(slug, status, extra = scope)))
	}
	testing.expect(t, tk_write(skill_file_path("broken"), "# No frontmatter"))
	profiles := make([dynamic]string, context.temp_allocator)
	child := fmt.tprintf("%s/child", project)
	_ = os.make_directory_all(child)
	testing.expect_value(t, len(skills_launch_dirs_for("pi", child, context.temp_allocator, &profiles)), 0)
	testing.expect(t, os.exists(fmt.tprintf("%s/pi-explicit/named/SKILL.md", root)))
	for slug in ([4]string{"local", "archived", "other", "broken"}) do testing.expect(t, !os.exists(fmt.tprintf("%s/pi-explicit/%s/SKILL.md", root, slug)), slug)
	has_local :: proc(dirs: []string) -> bool {
		for d in dirs do if os.exists(fmt.tprintf("%s/local/SKILL.md", d)) do return true
		return false
	}
	testing.expect(t, has_local(profiles[:]))
	for status in ([2]string{"active", "draft"}) {
		testing.expect(t, tk_write(skill_file_path("local"), lt_skill_md("local", status, extra = fmt.tprintf("scope_projects: %s\n", project))))
		skills_snapshot_reset_for_test()
		_, serr := skills_sync_harnesses()
		testing.expect(t, serr == "" && has_local(profiles[:]), serr)
		testing.expect_value(t, len(skills_launch_dirs_for("pi", project)), status == "active" ? 1 : 0)
	}
	stats := `{"named":{"usage_count":42,"graduated_version":2,"last_version":2}}`
	testing.expect(t, tk_write(skills_stats_path(), stats))
	unrelated := fmt.tprintf("%s/unrelated.md", env.root)
	for body in ([2]string{"before", "after"}) do _ = lt_rec(t, "skill:named", .Skill, unrelated, body)
	ru, _ := apply_ledger_undo({id = "skill:named"}, {kind = .UI})
	testing.expect(t, ru.ok && lt_read(unrelated) == "before" && lt_read(skills_stats_path()) == stats, ru.error)
	lt_check(t)
}

// ---- 29. Exhaustive small-scope recovery model (64 traces x 3 steps + structural invariant) ----

@(test)
ledger_small_scope_recovery :: proc(t: ^testing.T) {
	dir := lt_home(t, "small-scope", set_home = true)
	ids := [2]string{"policy:a", "policy:b"}
	for id in ids do lt_policy_set(t, id[7:])
	alias := fmt.tprintf("%s/alias", dir)
	lt_symlink(t, dir, alias)
	whole, path := fmt.tprintf("%s/runtime-policies.json", alias), ledger_file_path()
	store := lt_read(whole)
	d, ok := lt_parse_disk(t, strip_v1 = true)
	if !ok do return
	lt_pad_changes(&d)
	seed := ledger_serialize(&d)
	backups := make(map[string]string, context.temp_allocator)
	for e in d.entries do for name in ([2]string{e.snapshot_path, e.prev_snapshot_path}) {
		file := lt_bak(dir, name)
		backups[file] = lt_read(file)
	}
	Witness :: enum {Restoring, Held, Released, Both, Eviction, Alias, Offline, Recovered}
	sometimes: bit_set[Witness]
	for trace in 0 ..< 64 {
		arena: virtual.Arena
		_ = virtual.arena_init_growing(&arena)
		defer virtual.arena_destroy(&arena)
		saved_temp := context.temp_allocator
		context.temp_allocator = virtual.arena_allocator(&arena)
		defer context.temp_allocator = saved_temp

		testing.expect(t, tk_write(path, seed) && tk_write(whole, store))
		for file, body in backups do testing.expect(t, tk_write(file, body))
		ledger_reset(dir)
		step: [2]int
		head := u64(1)
		saved := ""
		for depth in 0 ..< 3 {
			action := (trace >> uint(2 * depth)) & 3
			switch action {
			case 0, 1:
				lt_fail_at = step[action] == 0 ? 2 : 3
				ledger_write_fail_hook = lt_fail_write
				r, _ := apply_ledger_undo({id = ids[action]}, {kind = .UI})
				ledger_write_fail_hook = nil
				testing.expectf(t, r.ok == (saved == "" && step[action] == 2), "trace %d depth %d: %s", trace, depth, r.error)
				if saved == "" {
					step[action] += 1
					if step[action] == 3 do head += 1
				}
			case 2:
				_, err := policy_set_internal("a", POLICY_KIND_ERROR_STREAK, true, 4 + depth, 3, "", "pi", "", "", "user")
				allowed := saved == "" && step[0] == 0
				testing.expectf(t, (err == "") == allowed, "trace %d depth %d: %s", trace, depth, err)
				if allowed do head += 1
			case 3:
				if saved == "" {
					saved = lt_read(path)
					lt_save_reload(t, dir, "broken")
				} else {
					testing.expect(t, tk_write(path, saved))
					saved = ""
					if step[0] + step[1] > 0 do sometimes += {.Recovered}
				}
			}
			testing.expect_value(t, ledger_store_check(), "")
			if saved != "" {
				testing.expect(t, ledger_reserved("whole", whole) && lt_read(path) == "broken")
				sometimes += {.Offline}
				continue
			}
			_, ready := ledger_authority()
			testing.expect(t, ready)
			ledger_reset(dir)
			current, valid, _ := ledger_parse(lt_read(path), context.temp_allocator)
			if !testing.expect(t, valid && !current.groups_invalid && current.changes[0].change_id == head) do return
			testing.expect_value(t, ledger_data_check(&current), "")
			pending := 0
			for id, i in ids {
				busy := step[i] == 1 || step[i] == 2
				testing.expect(t, ledger_reserved(id, whole, true) == busy)
				if busy do pending += 1
				g, why := ledger_undo_group(&current, current.entries[i])
				if step[i] == 3 {
					testing.expect(t, why != "")
					sometimes += {.Released}
				} else {
					want := [3]Ledger_Phase{.Available, .Restoring, .Held}
					testing.expectf(t, why == "" && g.phase == want[step[i]], "trace %d depth %d: %s", trace, depth, why)
					if g.phase == .Restoring do sometimes += {.Restoring}
					if g.phase == .Held do sometimes += {.Held}
				}
			}
			blocked := ledger_reserved("whole", whole)
			testing.expect(t, blocked == (pending > 0))
			if blocked do sometimes += {.Alias}
			if pending == 2 do sometimes += {.Both}
			if head > 1 && pending > 0 do sometimes += {.Eviction}
		}
	}
	testing.expect_value(t, sometimes, bit_set[Witness]{.Restoring, .Held, .Released, .Both, .Eviction, .Alias, .Offline, .Recovered})
}

// ledger_changes_list (deck.view's Ship's Log, ui_control_plane.odin) is Ledger_List's answer for
// this Mac's user without its entries: the same changes (newest first, at most limit), and no
// entry, so no prev_snapshot is encoded however large the ledger.
@(test)
ledger_changes_list_skips_the_entries :: proc(t: ^testing.T) {
	root := lt_home(t, "changes-only")
	dir := lt_sub(root, "d")
	_ = lt_group(t, dir, "g", 3)
	full, _ := apply_ledger_list({limit = 2}, {kind = .UI})
	testing.expect(t, full.ok && strings.contains(full.data, `"prev_snapshot_path":`), "a full list carries the entries' snapshots")
	r := ledger_changes_list(2)
	testing.expect(t, r.ok, r.error)
	testing.expectf(t, !strings.contains(r.data, "prev_snapshot") && strings.contains(r.data, `"entries":[]`), "no entry: %s", r.data)
	strip :: proc(s: string) -> string {return s[strings.index(s, `"changes":`):]}
	testing.expect_value(t, strip(r.data), strip(full.data))
	l: Atlas_Wire_Ledger_List
	ok, err := atlas_wire_decode(r.data, &l)
	testing.expectf(t, ok && len(l.changes) == 2 && len(l.entries) == 0, "decodes as Ledger_List's answer: %s", err)
}
