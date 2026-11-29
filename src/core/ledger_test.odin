package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:mem"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import jg "../jsonguard"

@(private = "file")
lt_tmp_dir :: proc(tag: string) -> string {
	base := strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")
	if base == "" do base = "/tmp"
	d := fmt.tprintf("%s/dh-ledger-%s-%d-%d", base, tag, posix.getpid(), time.now()._nsec)
	_ = os.make_directory_all(d, {.Read_User, .Write_User, .Execute_User})
	buf: [posix.PATH_MAX]u8
	r := posix.realpath(strings.clone_to_cstring(d, context.temp_allocator), raw_data(buf[:]))
	return r != nil ? strings.clone(string(r), context.temp_allocator) : d
}

@(private = "file")
lt_write_file :: proc(path, content: string) -> bool {
	return os.write_entire_file(path, transmute([]u8)content) == nil
}

@(private = "file")
lt_reset_state :: proc() {
	context.allocator = runtime.heap_allocator()
	inbox_drain()
	state = State{}
	core_detach_window()
}

@(test)
ledger_persists_across_restart_and_recovers_corrupt_file :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("restart")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()

	target := fmt.tprintf("%s/note.md", dir)
	testing.expect(t, lt_write_file(target, "hello ledger v1\n"), "write target")

	e1, ok1, err1 := ledger_record_internal("memory:note.md", .Memory, target, "atlas", "initial note", "added note", allocator = context.temp_allocator)
	testing.expectf(t, ok1, "record v1: %s", err1)
	testing.expect_value(t, len(e1.hash), 64)
	testing.expect_value(t, e1.status, Ledger_Status.Active)
	testing.expect_value(t, e1.prev_hash, "")
	testing.expect(t, e1.snapshot_path != "" && ledger_backup_name_ok(e1.snapshot_path), "relative backup filename")
	testing.expect(t, !strings.contains(e1.snapshot_path, "/"), "backup name is relative")

	// ledger.json and backup file both have 0600 permissions
	lpath := fmt.tprintf("%s/%s", dir, LEDGER_FILE)
	lst_st: posix.stat_t
	testing.expect(t, posix.lstat(strings.clone_to_cstring(lpath, context.temp_allocator), &lst_st) == .OK, "ledger.json exists")
	testing.expect_value(t, lst_st.st_mode & (posix.S_IRWXG | posix.S_IRWXO), posix.mode_t{})

	bak_full := fmt.tprintf("%s/%s/%s", dir, LEDGER_BACKUPS_DIR, e1.snapshot_path)
	bst: posix.stat_t
	testing.expect(t, posix.lstat(strings.clone_to_cstring(bak_full, context.temp_allocator), &bst) == .OK, "backup exists")
	testing.expect(t, posix.S_ISREG(bst.st_mode), "backup is regular file")
	testing.expect_value(t, bst.st_mode & (posix.S_IRWXG | posix.S_IRWXO), posix.mode_t{})

	// Update target -> prev_hash & prev_snapshot_path chain preserved, old backup kept
	testing.expect(t, lt_write_file(target, "hello ledger v2\n"), "write target v2")
	e2, ok2, err2 := ledger_record_internal("memory:note.md", .Memory, target, "user", "updated", "v1 -> v2", allocator = context.temp_allocator)
	testing.expectf(t, ok2, "record v2: %s", err2)
	testing.expect(t, e2.hash != e1.hash, "hash updated")
	testing.expect_value(t, e2.prev_hash, e1.hash)
	testing.expect_value(t, e2.prev_snapshot_path, e1.snapshot_path)
	testing.expect(t, os.exists(bak_full), "old backup preserved")

	// Simulate core restart (reset in-memory store with NO key needed) -> ledger reloads cleanly!
	ledger_reset(dir)
	r := run_command(Ledger_List{}, {kind = .UI})
	testing.expect(t, r.ok, "ledger_list after restart")
	testing.expect(t, strings.contains(r.data, `"rejected":false`), r.data)
	testing.expect(t, strings.contains(r.data, e2.hash), "reloaded hash present")
	testing.expect(t, strings.contains(r.data, `"undoable":true`), "v2 change marked undoable")
	testing.expect(t, strings.contains(r.data, `"prev_snapshot_path"`), "local UI sees prev_snapshot_path")

	// Non-local caller (.Control) does not receive internal prev_snapshot_path
	rc := run_command(Ledger_List{}, {kind = .Control})
	testing.expect(t, rc.ok, "control may call ledger_list")
	testing.expect(t, !strings.contains(rc.data, `"prev_snapshot_path"`), "control does not see prev_snapshot_path")

	// Corrupt ledger.json -> moved aside to ledger.json.bad-*, surfaced in ledger_list, recording continues!
	testing.expect(t, lt_write_file(lpath, "{not valid json!!!"), "corrupt ledger.json")
	ledger_reset(dir)
	r_rec := run_command(Ledger_List{}, {kind = .UI})
	testing.expect(t, r_rec.ok, "ledger_list succeeds after corrupt recovery")
	testing.expect(t, strings.contains(r_rec.data, `"recovered_from":"ledger.json.bad-`), r_rec.data)
	testing.expect(t, strings.contains(r_rec.data, `"reject_reason":"invalid JSON"`), r_rec.data)

	// Recording and checking continue cleanly after move_aside recovery
	rec_after := run_command(Ledger_Record{id = "memory:fresh", kind = .Memory, path = target}, {kind = .UI})
	testing.expectf(t, rec_after.ok, "ledger_record works after recovery: %s", rec_after.error)
	chk_after := run_command(Ledger_Check{}, {kind = .Control})
	testing.expectf(t, chk_after.ok && strings.contains(chk_after.data, `"ok":true`), "ledger_check works after recovery: %s", chk_after.data)

	// Symlinked ledger.json -> moved aside cleanly on load without following symlink; refused on write
	real_target := fmt.tprintf("%s/real.json", dir)
	testing.expect(t, lt_write_file(real_target, "keep me intact"), "write real target")
	os.remove(lpath)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(real_target, context.temp_allocator), strings.clone_to_cstring(lpath, context.temp_allocator)) == .OK, "create symlink")
	ledger_reset(dir)
	r_sym := run_command(Ledger_List{}, {kind = .UI})
	testing.expect(t, r_sym.ok && strings.contains(r_sym.data, `"reject_reason":"symlink refused"`), r_sym.data)
	real_after, _ := os.read_entire_file(real_target, context.temp_allocator)
	testing.expect_value(t, string(real_after), "keep me intact")
}

@(test)
ledger_domain_separation_dir_hashing_and_parent_symlink :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("tree")
	defer os.remove_all(dir)

	// Domain separation: empty dir hash != empty file hash
	empty_file := fmt.tprintf("%s/empty.txt", dir)
	empty_dir := fmt.tprintf("%s/empty_dir", dir)
	testing.expect(t, lt_write_file(empty_file, ""))
	_ = os.make_directory_all(empty_dir, {.Read_User, .Write_User, .Execute_User})
	hf, is_df, okf, _ := ledger_hash_path(empty_file, context.temp_allocator)
	hd, is_dd, okd, _ := ledger_hash_path(empty_dir, context.temp_allocator)
	testing.expect(t, okf && !is_df && okd && is_dd, "hashed empty file and empty dir")
	testing.expect(t, hf != hd, "empty file hash must differ from empty dir hash")

	// Length-prefix disambiguation: dir{a:"", b:""} != dir{a:"\x00b\x00"}
	amb1 := fmt.tprintf("%s/amb1", dir)
	amb2 := fmt.tprintf("%s/amb2", dir)
	_ = os.make_directory_all(amb1, {.Read_User, .Write_User, .Execute_User})
	_ = os.make_directory_all(amb2, {.Read_User, .Write_User, .Execute_User})
	testing.expect(t, lt_write_file(fmt.tprintf("%s/a", amb1), ""))
	testing.expect(t, lt_write_file(fmt.tprintf("%s/b", amb1), ""))
	testing.expect(t, os.write_entire_file(fmt.tprintf("%s/a", amb2), []u8{0, 'b', 0}) == nil)
	ha1, _, oka1, _ := ledger_hash_path(amb1, context.temp_allocator)
	ha2, _, oka2, _ := ledger_hash_path(amb2, context.temp_allocator)
	testing.expect(t, oka1 && oka2, "hashed both ambiguity test dirs")
	testing.expect(t, ha1 != ha2, "length-prefixed tree hashes must not collide")

	// Empty directory add/remove AND chmod +x alter the directory digest!
	d1 := fmt.tprintf("%s/mod1", dir)
	_ = os.make_directory_all(fmt.tprintf("%s/sub", d1), {.Read_User, .Write_User, .Execute_User})
	f_lua := fmt.tprintf("%s/sub/b.lua", d1)
	testing.expect(t, lt_write_file(f_lua, "return 2\n"))
	h_base, _, ok_base, _ := ledger_hash_path(d1, context.temp_allocator)
	testing.expect(t, ok_base, "hash base dir")

	// Add empty subdir -> hash changes
	empty_sub := fmt.tprintf("%s/empty_sub", d1)
	_ = os.make_directory_all(empty_sub, {.Read_User, .Write_User, .Execute_User})
	h_with_empty, _, ok_empty, _ := ledger_hash_path(d1, context.temp_allocator)
	testing.expect(t, ok_empty && h_with_empty != h_base, "adding empty subdir changes directory hash")
	os.remove(empty_sub)
	h_removed, _, _, _ := ledger_hash_path(d1, context.temp_allocator)
	testing.expect_value(t, h_removed, h_base)

	// chmod +x -> hash changes
	testing.expect(t, posix.chmod(strings.clone_to_cstring(f_lua, context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR}) == .OK)
	h_exec, _, ok_exec, _ := ledger_hash_path(d1, context.temp_allocator)
	testing.expect(t, ok_exec && h_exec != h_base, "chmod +x changes directory hash")
	_ = posix.chmod(strings.clone_to_cstring(f_lua, context.temp_allocator), {.IRUSR, .IWUSR})

	// Directories are recorded with undoable = false and empty snapshot_path (honest: not undoable yet)
	ledger_reset(dir)
	defer ledger_reset()
	ed, okd_rec, errd := ledger_record_internal("mod:demo", .Mod, d1, "user", "install mod", "", allocator = context.temp_allocator)
	testing.expectf(t, okd_rec, "record dir: %s", errd)
	testing.expect_value(t, ed.snapshot_path, "")
	testing.expect_value(t, ed.prev_snapshot_path, "")

	// Descendant credential file inside directory -> refused!
	cred_dir := fmt.tprintf("%s/mod_cred", dir)
	_ = os.make_directory_all(fmt.tprintf("%s/sub", cred_dir), {.Read_User, .Write_User, .Execute_User})
	testing.expect(t, lt_write_file(fmt.tprintf("%s/sub/.envrc", cred_dir), "export SECRET=1\n"))
	_, _, ok_cred, why_cred := ledger_hash_path(cred_dir, context.temp_allocator)
	testing.expect(t, !ok_cred, "directory containing .envrc refused")
	testing.expect(t, strings.contains(why_cred, "credential") || strings.contains(why_cred, "secret"), why_cred)

	// Symlink inside tree -> refused
	outside := fmt.tprintf("%s/outside.txt", dir)
	testing.expect(t, lt_write_file(outside, "secret"))
	sym := fmt.tprintf("%s/sub/link.lua", d1)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(outside, context.temp_allocator), strings.clone_to_cstring(sym, context.temp_allocator)) == .OK)
	_, _, ok_sym, why_sym := ledger_hash_path(d1, context.temp_allocator)
	testing.expect(t, !ok_sym, "symlink inside tree refused")
	testing.expect(t, strings.contains(why_sym, "symlink"), why_sym)
	os.remove(sym)

	// FIFO inside tree -> refused (non-blocking)
	fifo := fmt.tprintf("%s/sub/pipe", d1)
	testing.expect(t, posix.mkfifo(strings.clone_to_cstring(fifo, context.temp_allocator), {.IRUSR, .IWUSR}) == .OK)
	_, _, ok_fifo, why_fifo := ledger_hash_path(d1, context.temp_allocator)
	testing.expect(t, !ok_fifo, "FIFO inside tree refused")
	testing.expect(t, strings.contains(why_fifo, "non-regular"), why_fifo)
	os.remove(fifo)

	// Parent-directory symlink swap is refused by fd_real_path!
	parent_real := fmt.tprintf("%s/parent_real", dir)
	parent_evil := fmt.tprintf("%s/parent_evil", dir)
	_ = os.make_directory_all(parent_real, {.Read_User, .Write_User, .Execute_User})
	_ = os.make_directory_all(parent_evil, {.Read_User, .Write_User, .Execute_User})
	tracked_file := fmt.tprintf("%s/tracked.md", parent_real)
	evil_file := fmt.tprintf("%s/tracked.md", parent_evil)
	testing.expect(t, lt_write_file(tracked_file, "authentic\n"))
	testing.expect(t, lt_write_file(evil_file, "authentic\n")) // even identical content!

	_, ok_tr, err_tr := ledger_record_internal("memory:parent_swap", .Memory, tracked_file, "user", "track", "", allocator = context.temp_allocator)
	testing.expectf(t, ok_tr, "record tracked_file: %s", err_tr)

	// Swap parent_real -> symlink to parent_evil
	os.remove_all(parent_real)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(parent_evil, context.temp_allocator), strings.clone_to_cstring(parent_real, context.temp_allocator)) == .OK)
	chk_swap := run_command(Ledger_Check{id = "memory:parent_swap"}, {kind = .Control})
	testing.expectf(t, chk_swap.ok, "ledger_check runs: %s", chk_swap.error)
	testing.expect(t, strings.contains(chk_swap.data, `"ok":false`), "parent symlink swap caught as OOB/unsafe!")
}

@(test)
ledger_oob_dedup_no_uaf_reconcile_and_streaming_memory :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("oob")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()

	f1 := fmt.tprintf("%s/skill.md", dir)
	f2 := fmt.tprintf("%s/prompt.md", dir)
	orig1 := "# skill v1\n"
	testing.expect(t, lt_write_file(f1, orig1))
	testing.expect(t, lt_write_file(f2, "# prompt v1\n"))

	// Secret redaction in why/diff_summary
	rec1 := run_command(Ledger_Record {
		id           = "skill:demo",
		kind         = .Skill,
		path         = f1,
		who_actor    = "user",
		why          = "contact alice@example.com with sk-ant-api03-1234567890abcdef1234567890abcdef",
		diff_summary = "+ token=ghp_123456789012345678901234567890123456",
	}, {kind = .UI})
	testing.expectf(t, rec1.ok, "record skill: %s", rec1.error)
	testing.expect(t, !strings.contains(rec1.data, "alice@example.com"), "email redacted")
	testing.expect(t, !strings.contains(rec1.data, "sk-ant-api03-"), "anthropic key redacted")
	testing.expect(t, !strings.contains(rec1.data, "ghp_1234567890"), "github token redacted")

	rec2 := run_command(Ledger_Record{id = "prompt:review", kind = .Prompt, path = f2}, {kind = .UI})
	testing.expectf(t, rec2.ok, "record prompt: %s", rec2.error)

	// Modify f1 and delete f2 out of band
	testing.expect(t, lt_write_file(f1, "# skill tampered externally\n"))
	os.remove(f2)

	// Run ledger_check 5x -> every call returns valid JSON with exact IDs/hashes (zero UAF) and only 1 OOB change per item!
	for i in 0 ..< 5 {
		chk := run_command(Ledger_Check{}, {kind = .Control})
		testing.expectf(t, chk.ok, "oob check %d: %s", i, chk.error)
		v, perr := jg.parse_string(chk.data, .JSON, true, context.temp_allocator)
		testing.expectf(t, perr == nil, "parse check %d", i)
		root := v.(json.Object)
		testing.expect_value(t, bool(root["ok"].(json.Boolean)), false)
		oobs := root["out_of_band"].(json.Array)
		testing.expect_value(t, len(oobs), 2)
		for item in oobs {
			id := string(item.(json.Object)["id"].(json.String))
			testing.expect(t, id == "skill:demo" || id == "prompt:review", id)
		}
	}

	lst := run_command(Ledger_List{limit = 50}, {kind = .UI})
	testing.expect(t, lst.ok, "ledger_list after 5x check")
	v, perr := jg.parse_string(lst.data, .JSON, true, context.temp_allocator)
	testing.expect(t, perr == nil, "parse ledger_list")
	changes := v.(json.Object)["changes"].(json.Array)
	oob_count := 0
	for ch in changes {
		if string(ch.(json.Object)["action"].(json.String)) == "out_of_band" do oob_count += 1
	}
	testing.expect_value(t, oob_count, 2)

	// Restore f1 to exact original contents -> ledger_check reconciles status back to "active"
	testing.expect(t, lt_write_file(f1, orig1))
	chk_rec := run_command(Ledger_Check{id = "skill:demo"}, {kind = .Control})
	testing.expectf(t, chk_rec.ok && strings.contains(chk_rec.data, `"ok":true`), chk_rec.data)
	lst2 := run_command(Ledger_List{kind = "skill"}, {kind = .UI})
	testing.expect(t, lst2.ok && strings.contains(lst2.data, `"status":"active"`), lst2.data)

	// Streaming check over a 2 MiB file keeps temp-allocator usage tiny (<< 256 KiB)!
	big := fmt.tprintf("%s/big.bin", dir)
	payload := make([]u8, 2 * 1024 * 1024, context.allocator)
	defer delete(payload)
	for &b, idx in payload do b = u8(idx % 251)
	testing.expect(t, os.write_entire_file(big, payload) == nil, "write 2 MiB file")
	_, ok_big, err_big := ledger_record_internal("memory:big", .Memory, big, "user", "big file", "", allocator = context.temp_allocator)
	testing.expectf(t, ok_big, "record 2 MiB file: %s", err_big)

	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, runtime.heap_allocator())
	defer mem.tracking_allocator_destroy(&track)
	saved_temp := context.temp_allocator
	context.temp_allocator = mem.tracking_allocator(&track)
	_, _, ok_h, why_h := ledger_hash_path(big, context.temp_allocator, expect_canon = big)
	context.temp_allocator = saved_temp
	testing.expectf(t, ok_h, "hash 2 MiB file: %s", why_h)
	testing.expectf(t, track.peak_memory_allocated < 256 * 1024, "streaming hash allocated too much temp memory: %d bytes", track.peak_memory_allocated)
}

@(test)
ledger_failed_save_cleans_up_orphan_backup_and_worst_case_budget :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("orphan")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()

	f := fmt.tprintf("%s/note.md", dir)
	testing.expect(t, lt_write_file(f, "some content\n"))

	// Inject ledger.json write failure -> backup file must be unlinked (zero orphans) and memory rolled back!
	ledger_write_fail_hook = proc() -> bool {return true}
	_, ok_fail, _ := ledger_record_internal("memory:fail", .Memory, f, "user", "should fail", "", allocator = context.temp_allocator)
	ledger_write_fail_hook = nil
	testing.expect(t, !ok_fail, "record fails when write fails")

	bdir := fmt.tprintf("%s/%s", dir, LEDGER_BACKUPS_DIR)
	bfiles, _ := os.read_all_directory_by_path(bdir, context.temp_allocator)
	testing.expect_value(t, len(bfiles), 0)

	lst := run_command(Ledger_List{}, {kind = .UI})
	testing.expect(t, lst.ok && !strings.contains(lst.data, "memory:fail"), "failed record not in memory")

	// Worst-case-sized entry + change (max why, max diff_summary with quotes/control chars) round-trips cleanly within LEDGER_FILE_CAP
	max_why := strings.repeat(`"x\n`, LEDGER_WHY_MAX / 4, context.temp_allocator)
	max_diff := strings.repeat(`"y\t`, LEDGER_CHANGE_DIFF_MAX / 4, context.temp_allocator)
	_, ok_max, err_max := ledger_record_internal("memory:max", .Memory, f, "user", max_why, max_diff, allocator = context.temp_allocator)
	testing.expectf(t, ok_max, "worst-case record: %s", err_max)
	ledger_reset(dir)
	lst2 := run_command(Ledger_List{}, {kind = .UI})
	testing.expect(t, lst2.ok && strings.contains(lst2.data, "memory:max"), "worst-case record reloads cleanly")
}

@(test)
ledger_parse_rejects_bad_backup_names_and_temp_allocator :: proc(t: ^testing.T) {
	bad_partial := `{"v":1,"next_change_id":1,"entries":[{"id":"mod:ok","kind":"mod","path":"/tmp/a","hash":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","status":"active","who":"user","why":"ok","diff_summary":"","prev_hash":"","prev_snapshot_path":"","ts":1,"change_id":1},{"id":"mod:bad","kind":"bogus"}],"changes":[]}`
	_, ok1, _ := ledger_parse(bad_partial, context.temp_allocator)
	testing.expect(t, !ok1, "malformed second entry refused cleanly")

	bad_bak := `{"v":1,"next_change_id":1,"entries":[{"id":"mod:ok","kind":"mod","path":"/tmp/a","hash":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","status":"active","who":"user","why":"ok","diff_summary":"","prev_hash":"","prev_snapshot_path":"../etc/passwd","ts":1,"change_id":1}],"changes":[]}`
	_, ok2, _ := ledger_parse(bad_bak, context.temp_allocator)
	testing.expect(t, !ok2, "traversal prev_snapshot_path refused")
}

@(test)
safety_dial_and_switches_caller_security :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	lt_reset_state()
	defer lt_reset_state()

	testing.expect_value(t, state.settings.dial_mods, Safety_Dial.Balanced)
	testing.expect_value(t, state.settings.dial_atlas_memory, Safety_Dial.Balanced)
	testing.expect_value(t, state.settings.dial_atlas_skills, Safety_Dial.Balanced)
	testing.expect_value(t, state.settings.atlas_learns, false)
	testing.expect_value(t, state.settings.mods_enabled, false)
	testing.expect_value(t, state.settings.learning_paused, false)
	testing.expect_value(t, state.settings.mods_paused, false)

	not :: "not allowed for this caller"

	user_here_cmds := []Command {
		Set_Safety_Dial{area = .Mods, level = .Free},
		Set_Safety_Dial{area = .Atlas_Memory, level = .Strict},
		Set_Safety_Dial{area = .Atlas_Skills, level = .Free},
		Set_Atlas_Learns{on = true},
		Set_Mods_Enabled{on = true},
		Ledger_Record{id = "mod:x", kind = .Mod, path = "/tmp/nonexistent"},
	}
	refused_callers := []Caller {
		{kind = .None},
		{kind = .Control},
		{kind = .Control, hub = true},
		{kind = .Panel, tab_id = 1},
		{kind = .Panel, tab_id = 1, claude = true},
		{kind = .Script},
		{kind = .App},
		{kind = .UI, hub = true},
		{kind = .UI, web = true},
	}
	for cmd in user_here_cmds {
		for c in refused_callers {
			r := run_command(cmd, c)
			testing.expectf(t, r.error == not, "%s should be refused for %v, got %q", command_type(cmd), c, r.error)
		}
	}

	pause_cmds := []Command {
		Set_Learning_Paused{paused = true},
		Set_Mods_Paused{paused = true},
	}
	non_user_callers := []Caller {
		{kind = .None},
		{kind = .Control},
		{kind = .Panel, tab_id = 1},
		{kind = .Panel, tab_id = 1, claude = true},
		{kind = .Script},
		{kind = .App},
	}
	for cmd in pause_cmds {
		for c in non_user_callers {
			r := run_command(cmd, c)
			testing.expectf(t, r.error == not, "%s should be refused for %v, got %q", command_type(cmd), c, r.error)
		}
	}

	// Paired phone (web = true) and hub UI CAN pause (paused = true), CANNOT resume (paused = false)
	testing.expect(t, run_command(Set_Learning_Paused{paused = true}, {kind = .UI, web = true}).ok, "web may pause learning")
	testing.expect(t, state.settings.learning_paused, "learning_paused set by web")
	testing.expect(t, run_command(Set_Mods_Paused{paused = true}, {kind = .UI, web = true}).ok, "web may pause mods")
	testing.expect(t, state.settings.mods_paused, "mods_paused set by web")

	testing.expect(t, !run_command(Set_Learning_Paused{paused = false}, {kind = .UI, web = true}).ok, "web cannot resume learning")
	testing.expect(t, !run_command(Set_Learning_Paused{paused = false}, {kind = .UI, hub = true}).ok, "hub cannot resume learning")
	testing.expect(t, !run_command(Set_Mods_Paused{paused = false}, {kind = .UI, web = true}).ok, "web cannot resume mods")
	testing.expect(t, !run_command(Set_Mods_Paused{paused = false}, {kind = .UI, hub = true}).ok, "hub cannot resume mods")
	testing.expect(t, state.settings.learning_paused && state.settings.mods_paused, "still paused after remote resume attempts")

	// Local UI CAN resume learning and change dials/switches
	testing.expect(t, run_command(Set_Learning_Paused{paused = false}, {kind = .UI}).ok, "local UI may resume learning")
	testing.expect(t, !state.settings.learning_paused, "learning_paused cleared locally")

	testing.expect(t, run_command(Set_Safety_Dial{area = .Mods, level = .Strict}, {kind = .UI}).ok)
	testing.expect(t, run_command(Set_Safety_Dial{area = .Atlas_Memory, level = .Free}, {kind = .UI}).ok)
	testing.expect(t, run_command(Set_Safety_Dial{area = .Atlas_Skills, level = .Strict}, {kind = .UI}).ok)
	testing.expect(t, run_command(Set_Atlas_Learns{on = true}, {kind = .UI}).ok)
	testing.expect(t, run_command(Set_Mods_Enabled{on = true}, {kind = .UI}).ok)

	testing.expect_value(t, safety_dial_of(.Mods), Safety_Dial.Strict)
	testing.expect_value(t, safety_dial_of(.Atlas_Memory), Safety_Dial.Free)
	testing.expect_value(t, safety_dial_of(.Atlas_Skills), Safety_Dial.Strict)
	testing.expect(t, atlas_learning_active(), "atlas learning active when on and not paused")
	testing.expect(t, !mods_active(), "mods inactive while mods_paused is true")

	// Panel cannot call ledger_list or ledger_check (.Anyone), Control can
	testing.expect_value(t, run_command(Ledger_List{}, {kind = .Panel, tab_id = 1}).error, not)
	testing.expect_value(t, run_command(Ledger_Check{}, {kind = .Panel, tab_id = 1}).error, not)
	testing.expect(t, run_command(Ledger_List{}, {kind = .Control}).ok)
	testing.expect(t, run_command(Ledger_Check{}, {kind = .Control}).ok)
}

@(test)
safety_dial_persist_roundtrip_and_backcompat :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	lt_reset_state()
	defer lt_reset_state()

	old_ws := `{"v":1,"projects":[],"open_sessions":[],"layout":{"left_width":300,"right_width":320,"left_open":true,"right_open":true,"panels":[],"collapsed":[]},"sidebar":{},"settings":{"confirm":{},"confirm_close":{}}}`
	testing.expect_value(t, workspace_restore(old_ws), "")
	testing.expect_value(t, state.settings.dial_mods, Safety_Dial.Balanced)
	testing.expect_value(t, state.settings.dial_atlas_memory, Safety_Dial.Balanced)
	testing.expect_value(t, state.settings.dial_atlas_skills, Safety_Dial.Balanced)
	testing.expect_value(t, state.settings.atlas_learns, false)
	testing.expect_value(t, state.settings.mods_enabled, false)
	testing.expect_value(t, state.settings.learning_paused, false)
	testing.expect_value(t, state.settings.mods_paused, false)

	saved_default := workspace_json()
	testing.expect(t, !strings.contains(saved_default, "dial_mods"), "default dial omitted")
	testing.expect(t, !strings.contains(saved_default, "atlas_learns"), "default switch omitted")

	testing.expect(t, run_command(Set_Safety_Dial{area = .Mods, level = .Strict}, {kind = .UI}).ok)
	testing.expect(t, run_command(Set_Safety_Dial{area = .Atlas_Memory, level = .Free}, {kind = .UI}).ok)
	testing.expect(t, run_command(Set_Safety_Dial{area = .Atlas_Skills, level = .Strict}, {kind = .UI}).ok)
	testing.expect(t, run_command(Set_Atlas_Learns{on = true}, {kind = .UI}).ok)
	testing.expect(t, run_command(Set_Mods_Enabled{on = true}, {kind = .UI}).ok)
	testing.expect(t, run_command(Set_Learning_Paused{paused = true}, {kind = .UI}).ok)
	testing.expect(t, run_command(Set_Mods_Paused{paused = true}, {kind = .UI}).ok)

	saved := strings.clone(workspace_json(), context.temp_allocator)
	lt_reset_state()
	testing.expect_value(t, workspace_restore(saved), "")
	testing.expect_value(t, state.settings.dial_mods, Safety_Dial.Strict)
	testing.expect_value(t, state.settings.dial_atlas_memory, Safety_Dial.Free)
	testing.expect_value(t, state.settings.dial_atlas_skills, Safety_Dial.Strict)
	testing.expect_value(t, state.settings.atlas_learns, true)
	testing.expect_value(t, state.settings.mods_enabled, true)
	testing.expect_value(t, state.settings.learning_paused, true)
	testing.expect_value(t, state.settings.mods_paused, true)
}
