package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:mem"
import "core:os"
import "core:strings"
import "core:sync"
import "core:thread"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core:mem/virtual"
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

	// Unavailable authority is not first use. Preserve evidence and retry at the next operation.
	good := lt_read(lpath)
	for bad in ([2]string{"{not valid json!!!", `{"v":99}`}) {
		testing.expect(t, lt_write_file(lpath, bad))
		ledger_reset(dir)
		rejected := run_command(Ledger_List{}, {kind = .UI})
		testing.expect(t, rejected.ok && strings.contains(rejected.data, `"rejected":true`) && strings.contains(rejected.data, `"reject_reason"`))
		rec := run_command(Ledger_Record{id = "memory:fresh", kind = .Memory, path = target}, {kind = .UI})
		check := run_command(Ledger_Check{}, {kind = .Control})
		tracked, clean, _ := ledger_entry_verify("memory:note.md", target)
		testing.expect(t, !rec.ok && !check.ok && tracked && !clean && lt_read(lpath) == bad)
		testing.expect(t, lt_write_file(lpath, good))
		retry := run_command(Ledger_List{}, {kind = .UI})
		testing.expect(t, retry.ok && strings.contains(retry.data, `"undoable":true`) && !strings.contains(retry.data, `"reject_reason"`))
	}

	real_target := fmt.tprintf("%s/real.json", dir)
	testing.expect(t, lt_write_file(real_target, "keep me intact"), "write real target")
	os.remove(lpath)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(real_target, context.temp_allocator), strings.clone_to_cstring(lpath, context.temp_allocator)) == .OK, "create symlink")
	ledger_reset(dir)
	r_sym := run_command(Ledger_List{}, {kind = .UI})
	testing.expect(t, r_sym.ok && strings.contains(r_sym.data, `"reject_reason":"symlink refused"`), r_sym.data)
	testing.expect(t, memory_is_symlink_path(lpath))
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
	_, ok_fail, save_err := ledger_record_internal("memory:fail", .Memory, f, "user", "should fail", "", allocator = context.temp_allocator)
	ledger_write_fail_hook = nil
	testing.expect(t, !ok_fail && strings.contains(save_err, "injected write failure"), "save error survives the record scratch arena")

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
ledger_oob_restore_preserves_pending_and_bumps_change_id :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("oob-pending")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()

	f := fmt.tprintf("%s/pending.md", dir)
	orig := "# pending proposal\n"
	testing.expect(t, lt_write_file(f, orig))

	e1, ok1, err1 := ledger_record_internal("skill:pending", .Skill, f, "atlas", "proposed skill", "", status = .Pending, allocator = context.temp_allocator)
	testing.expectf(t, ok1, "record pending: %s", err1)
	testing.expect_value(t, e1.status, Ledger_Status.Pending)

	// Modify out of band -> status becomes out_of_band
	testing.expect(t, lt_write_file(f, "# external edit\n"))
	chk_oob := run_command(Ledger_Check{id = "skill:pending"}, {kind = .Control})
	testing.expectf(t, chk_oob.ok && strings.contains(chk_oob.data, `"ok":false`), chk_oob.data)

	// Reload from disk while OOB to verify pre_oob_status persists across restarts
	ledger_reset(dir)
	lst_oob := run_command(Ledger_List{kind = "skill"}, {kind = .UI})
	testing.expect(t, lst_oob.ok, "ledger_list while OOB")
	vo, perr := jg.parse_string(lst_oob.data, .JSON, true, context.temp_allocator)
	testing.expect(t, perr == nil, "parse OOB list")
	entries_oob := vo.(json.Object)["entries"].(json.Array)
	testing.expect_value(t, len(entries_oob), 1)
	entry_oob := entries_oob[0].(json.Object)
	testing.expect_value(t, string(entry_oob["status"].(json.String)), "out_of_band")
	cid_oob := u64(entry_oob["change_id"].(json.Integer))

	// Restore exact original content -> status restores to "pending" (not "active") AND change_id bumps!
	testing.expect(t, lt_write_file(f, orig))
	chk_restored := run_command(Ledger_Check{id = "skill:pending"}, {kind = .Control})
	testing.expectf(t, chk_restored.ok && strings.contains(chk_restored.data, `"ok":true`), chk_restored.data)

	lst_restored := run_command(Ledger_List{kind = "skill"}, {kind = .UI})
	testing.expect(t, lst_restored.ok, "ledger_list after restore")
	vr, perr2 := jg.parse_string(lst_restored.data, .JSON, true, context.temp_allocator)
	testing.expect(t, perr2 == nil, "parse restored list")
	entries_res := vr.(json.Object)["entries"].(json.Array)
	testing.expect_value(t, len(entries_res), 1)
	entry_res := entries_res[0].(json.Object)
	testing.expect_value(t, string(entry_res["status"].(json.String)), "pending")
	cid_res := u64(entry_res["change_id"].(json.Integer))
	testing.expectf(t, cid_res > cid_oob, "expected change_id to bump on restore: before=%d after=%d", cid_oob, cid_res)
}

@(test)
ledger_record_unlinks_dropped_backups_and_file_to_dir_not_undoable :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("gc-backups")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()

	f := fmt.tprintf("%s/item.md", dir)
	testing.expect(t, lt_write_file(f, "v1\n"))
	e1, ok1, err1 := ledger_record_internal("mod:item", .Mod, f, "user", "v1", "", allocator = context.temp_allocator)
	testing.expectf(t, ok1, "v1: %s", err1)
	bak1 := fmt.tprintf("%s/%s/%s", dir, LEDGER_BACKUPS_DIR, e1.snapshot_path)
	testing.expect(t, os.exists(bak1), "bak1 exists after v1")

	testing.expect(t, lt_write_file(f, "v2\n"))
	e2, ok2, err2 := ledger_record_internal("mod:item", .Mod, f, "user", "v2", "", allocator = context.temp_allocator)
	testing.expectf(t, ok2, "v2: %s", err2)
	bak2 := fmt.tprintf("%s/%s/%s", dir, LEDGER_BACKUPS_DIR, e2.snapshot_path)
	testing.expect(t, os.exists(bak1), "bak1 still referenced as prev_snapshot after v2")
	testing.expect(t, os.exists(bak2), "bak2 exists after v2")

	testing.expect(t, lt_write_file(f, "v3\n"))
	e3, ok3, err3 := ledger_record_internal("mod:item", .Mod, f, "user", "v3", "", allocator = context.temp_allocator)
	testing.expectf(t, ok3, "v3: %s", err3)
	bak3 := fmt.tprintf("%s/%s/%s", dir, LEDGER_BACKUPS_DIR, e3.snapshot_path)
	testing.expect(t, !os.exists(bak1), "dropped bak1 must be unlinked after v3")
	testing.expect(t, os.exists(bak2), "bak2 still referenced as prev_snapshot after v3")
	testing.expect(t, os.exists(bak3), "bak3 exists after v3")

	// Switching the same ID from a file to a directory must emit undoable: false and clear prev_snapshot_path
	d := fmt.tprintf("%s/item_dir", dir)
	_ = os.make_directory_all(d, {.Read_User, .Write_User, .Execute_User})
	testing.expect(t, lt_write_file(fmt.tprintf("%s/init.lua", d), "return {}\n"))
	ed, okd, errd := ledger_record_internal("mod:item", .Mod, d, "user", "switch to dir", "", allocator = context.temp_allocator)
	testing.expectf(t, okd, "dir switch: %s", errd)
	testing.expect_value(t, ed.snapshot_path, "")
	testing.expect_value(t, ed.prev_snapshot_path, "")
	testing.expect(t, !os.exists(bak2), "old prev backup unlinked after dir switch")
	testing.expect(t, !os.exists(bak3), "old current backup unlinked after dir switch")

	lst := run_command(Ledger_List{kind = "mod", limit = 1}, {kind = .UI})
	testing.expect(t, lst.ok, "ledger_list after dir switch")
	v, perr := jg.parse_string(lst.data, .JSON, true, context.temp_allocator)
	testing.expect(t, perr == nil, "parse list")
	changes := v.(json.Object)["changes"].(json.Array)
	testing.expect_value(t, len(changes), 1)
	testing.expect_value(t, bool(changes[0].(json.Object)["undoable"].(json.Boolean)), false)
}

@(test)
ledger_dir_hash_temp_allocator_bounded :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("dir-mem")
	defer os.remove_all(dir)

	target := fmt.tprintf("%s/many", dir)
	_ = os.make_directory_all(target, {.Read_User, .Write_User, .Execute_User})
	for i in 0 ..< 100 {
		testing.expect(t, lt_write_file(fmt.tprintf("%s/file_%03d.txt", target, i), "small file content\n"))
	}

	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, runtime.heap_allocator())
	defer mem.tracking_allocator_destroy(&track)
	saved_temp := context.temp_allocator
	context.temp_allocator = mem.tracking_allocator(&track)
	_, is_dir, ok_h, why_h := ledger_hash_path(target, context.temp_allocator, expect_canon = target)
	context.temp_allocator = saved_temp
	testing.expectf(t, ok_h && is_dir, "hash 100-file dir: %s", why_h)
	testing.expectf(t, track.peak_memory_allocated < 64 * 1024, "directory hash allocated too much temp memory: %d bytes", track.peak_memory_allocated)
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

	// control may list and check (who may not: tests/authority/matrix.golden)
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

@(test)
ledger_undo_single_and_since_ts_and_safety :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	lt_reset_state()
	defer lt_reset_state()
	dir := lt_tmp_dir("undo")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()

	// 1. Single-file undo by change_id restores exact v1 bytes, sets status=reverted, appends reverted change
	f1 := fmt.tprintf("%s/note1.md", dir)
	testing.expect(t, lt_write_file(f1, "version one\n"), "write f1 v1")
	e1_v1, ok1, err1 := ledger_record_internal("memory:note1", .Memory, f1, "atlas", "create", "v1", allocator = context.temp_allocator)
	testing.expectf(t, ok1, "record f1 v1: %s", err1)
	testing.expect(t, lt_write_file(f1, "version two\n"), "write f1 v2")
	e1_v2, ok2, err2 := ledger_record_internal("memory:note1", .Memory, f1, "atlas", "edit", "v1 -> v2", allocator = context.temp_allocator)
	testing.expectf(t, ok2, "record f1 v2: %s", err2)


	// Missing arguments refused
	r_empty := run_command(Ledger_Undo{}, {kind = .UI})
	testing.expect(t, !r_empty.ok, "empty ledger_undo must fail")

	// Paired web UI (.UI with web = true) is allowed to trigger one-click undo
	web_caller := Caller{kind = .UI, web = true}
	r_undo := run_command(Ledger_Undo{change_id = e1_v2.change_id}, web_caller)
	testing.expectf(t, r_undo.ok, "web UI ledger_undo: %s", r_undo.error)
	testing.expect(t, strings.contains(r_undo.data, `"undone":1`), r_undo.data)
	testing.expect(t, strings.contains(r_undo.data, `"memory:note1"`), r_undo.data)

	restored_bytes, rerr := os.read_entire_file(f1, context.temp_allocator)
	testing.expect(t, rerr == nil, "read restored f1")
	testing.expect_value(t, string(restored_bytes), "version one\n")

	// Ledger check is clean after undo, and ledger_list shows status=reverted & reverted change
	r_chk := run_command(Ledger_Check{id = "memory:note1"}, {kind = .UI})
	testing.expect(t, r_chk.ok && strings.contains(r_chk.data, `"ok":true`), r_chk.data)
	r_list := run_command(Ledger_List{}, {kind = .UI})
	testing.expect(t, r_list.ok && strings.contains(r_list.data, `"status":"reverted"`), r_list.data)
	testing.expect(t, strings.contains(r_list.data, `"action":"reverted"`), r_list.data)
	testing.expect_value(t, e1_v1.hash != "", true)

	// 2. Non-undoable directory refusal
	sdir := fmt.tprintf("%s/skill-dir", dir)
	_ = os.make_directory_all(sdir, {.Read_User, .Write_User, .Execute_User})
	testing.expect(t, lt_write_file(fmt.tprintf("%s/SKILL.md", sdir), "# Skill\n"), "write skill file")
	ed, dok, derr := ledger_record_internal("skill:demo", .Skill, sdir, "atlas", "add skill", "dir", allocator = context.temp_allocator)
	testing.expectf(t, dok, "record dir: %s", derr)
	r_dir_undo := run_command(Ledger_Undo{change_id = ed.change_id}, {kind = .UI})
	testing.expect(t, !r_dir_undo.ok, "directory undo must be refused")

	// 3. Symlink refusal on restore target
	f2 := fmt.tprintf("%s/note2.md", dir)
	testing.expect(t, lt_write_file(f2, "f2 v1\n"), "write f2 v1")
	_, ok3, _ := ledger_record_internal("memory:note2", .Memory, f2, "atlas", "v1", "v1", allocator = context.temp_allocator)
	testing.expect(t, ok3, "record f2 v1")
	testing.expect(t, lt_write_file(f2, "f2 v2\n"), "write f2 v2")
	e2_v2, ok4, _ := ledger_record_internal("memory:note2", .Memory, f2, "atlas", "v2", "v2", allocator = context.temp_allocator)
	testing.expect(t, ok4, "record f2 v2")

	// Replace f2 with a symlink -> restore must refuse without clobbering symlink target
	decoy := fmt.tprintf("%s/decoy.txt", dir)
	testing.expect(t, lt_write_file(decoy, "do not touch\n"), "write decoy")
	os.remove(f2)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(decoy, context.temp_allocator), strings.clone_to_cstring(f2, context.temp_allocator)) == .OK, "create symlink")
	r_sym := run_command(Ledger_Undo{change_id = e2_v2.change_id}, {kind = .UI})
	testing.expect(t, !r_sym.ok, "symlink target must be refused on undo")
	decoy_after, _ := os.read_entire_file(decoy, context.temp_allocator)
	testing.expect_value(t, string(decoy_after), "do not touch\n")

	// 3b. Credential target refusal even if a ledger.json entry points to a secret file
	env_dir := lt_tmp_dir("undo-cred")
	defer os.remove_all(env_dir)
	env_path := fmt.tprintf("%s/.envrc", env_dir)
	testing.expect(t, lt_write_file(env_path, "SECRET=keep\n"), "write .envrc")
	_ = os.make_directory_all(fmt.tprintf("%s/%s", env_dir, LEDGER_BACKUPS_DIR), {.Read_User, .Write_User, .Execute_User})
	testing.expect(t, lt_write_file(fmt.tprintf("%s/%s/1-aabbcc.bak", env_dir, LEDGER_BACKUPS_DIR), "overwritten\n"), "write bak")
	tampered := fmt.tprintf(`{{"v":1,"next_change_id":1,"entries":[{{"id":"memory:secret-env","kind":"memory","path":"%s","hash":"%s","status":"active","who":"atlas","why":"","diff_summary":"","prev_hash":"","prev_snapshot_path":"1-aabbcc.bak","snapshot_path":"1-aabbcc.bak","ts":1,"change_id":1}}],"changes":[]}}`, env_path, e1_v1.hash)
	testing.expect(t, lt_write_file(fmt.tprintf("%s/%s", env_dir, LEDGER_FILE), tampered), "write tampered ledger")
	ledger_reset(env_dir)
	r_cred := run_command(Ledger_Undo{id = "memory:secret-env"}, {kind = .UI})
	testing.expect(t, !r_cred.ok, "credential target must be refused on undo")
	env_after, _ := os.read_entire_file(env_path, context.temp_allocator)
	testing.expect_value(t, string(env_after), "SECRET=keep\n")
	ledger_reset(dir)

	// 4. Undo since_ts restores multiple undoable files in reverse chronological order and skips symlinked f2
	f3 := fmt.tprintf("%s/note3.md", dir)
	f4 := fmt.tprintf("%s/note4.md", dir)
	testing.expect(t, lt_write_file(f3, "f3 v1\n"), "write f3 v1")
	testing.expect(t, lt_write_file(f4, "f4 v1\n"), "write f4 v1")
	_, _, _ = ledger_record_internal("memory:note3", .Memory, f3, "atlas", "v1", "v1", allocator = context.temp_allocator)
	_, _, _ = ledger_record_internal("memory:note4", .Memory, f4, "atlas", "v1", "v1", allocator = context.temp_allocator)
	since := time.now()._nsec / 1_000_000_000 - 1
	testing.expect(t, lt_write_file(f3, "f3 v2\n"), "write f3 v2")
	testing.expect(t, lt_write_file(f4, "f4 v2\n"), "write f4 v2")
	_, _, _ = ledger_record_internal("memory:note3", .Memory, f3, "atlas", "v2", "v2", allocator = context.temp_allocator)
	_, _, _ = ledger_record_internal("memory:note4", .Memory, f4, "atlas", "v2", "v2", allocator = context.temp_allocator)

	r_since := run_command(Ledger_Undo{since_ts = since}, {kind = .UI})
	testing.expectf(t, r_since.ok, "undo since_ts: %s", r_since.error)
	testing.expect(t, strings.contains(r_since.data, `"undone":2`), r_since.data)
	// Reverse chronological order: note4 was recorded after note3
	idx4 := strings.index(r_since.data, `"memory:note4"`)
	idx3 := strings.index(r_since.data, `"memory:note3"`)
	testing.expect(t, idx4 > 0 && idx3 > idx4, r_since.data)
	testing.expect(t, strings.contains(r_since.data, `"skipped":["memory:note2"]`), r_since.data)
	b3, _ := os.read_entire_file(f3, context.temp_allocator)
	b4, _ := os.read_entire_file(f4, context.temp_allocator)
	testing.expect_value(t, string(b3), "f3 v1\n")
	testing.expect_value(t, string(b4), "f4 v1\n")
}

@(test)
ledger_undo_review_regressions :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	lt_reset_state()
	defer lt_reset_state()
	dir := lt_tmp_dir("undo-reg")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()

	// 1. v1 -> v2 -> v3 leaves only #3 undoable; older change_ids #1 and #2 are refused.
	f1 := fmt.tprintf("%s/multi.md", dir)
	testing.expect(t, lt_write_file(f1, "v1\n"), "write v1")
	e1, ok1, _ := ledger_record_internal("memory:multi", .Memory, f1, "atlas", "v1", "v1", allocator = context.temp_allocator)
	testing.expect(t, ok1, "record v1")
	testing.expect(t, lt_write_file(f1, "v2\n"), "write v2")
	e2, ok2, _ := ledger_record_internal("memory:multi", .Memory, f1, "atlas", "v2", "v2", allocator = context.temp_allocator)
	testing.expect(t, ok2, "record v2")
	testing.expect(t, lt_write_file(f1, "v3\n"), "write v3")
	e3, ok3, _ := ledger_record_internal("memory:multi", .Memory, f1, "atlas", "v3", "v3", allocator = context.temp_allocator)
	testing.expect(t, ok3, "record v3")

	r_list := run_command(Ledger_List{}, {kind = .UI})
	testing.expect(t, r_list.ok, "ledger_list ok")
	// Verify only change #3 is undoable
	{
		v, jerr := json.parse_string(r_list.data, .JSON, true, context.temp_allocator)
		testing.expect(t, jerr == nil, "parse ledger_list json")
		changes := v.(json.Object)["changes"].(json.Array)
		for item in changes {
			o := item.(json.Object)
			if string(o["entry_id"].(json.String)) != "memory:multi" do continue
			cid := u64(o["change_id"].(json.Integer))
			undoable := bool(o["undoable"].(json.Boolean))
			if cid == e3.change_id {
				testing.expect(t, undoable, "latest change #3 should be undoable")
			} else {
				testing.expectf(t, !undoable, "older change #%d must not be undoable", cid)
			}
		}
	}
	r_old1 := run_command(Ledger_Undo{change_id = e1.change_id}, {kind = .UI})
	testing.expect(t, !r_old1.ok && strings.contains(r_old1.error, "not the latest undoable"), r_old1.error)
	r_old2 := run_command(Ledger_Undo{change_id = e2.change_id}, {kind = .UI})
	testing.expect(t, !r_old2.ok && strings.contains(r_old2.error, "not the latest undoable"), r_old2.error)
	b_still_v3, _ := os.read_entire_file(f1, context.temp_allocator)
	testing.expect_value(t, string(b_still_v3), "v3\n")

	// 2. OOB edit -> ledger_check -> manual revert on disk -> ledger_check reconciles back to .Active;
	// old OOB change is marked undoable=false and refused by ledger_undo.
	testing.expect(t, lt_write_file(f1, "oob-edit\n"), "write oob")
	r_chk_oob := run_command(Ledger_Check{id = "memory:multi"}, {kind = .UI})
	testing.expect(t, r_chk_oob.ok && strings.contains(r_chk_oob.data, `"ok":false`), r_chk_oob.data)
	oob_cid: u64
	{
		r_l2 := run_command(Ledger_List{}, {kind = .UI})
		v, _ := json.parse_string(r_l2.data, .JSON, true, context.temp_allocator)
		for item in v.(json.Object)["entries"].(json.Array) {
			o := item.(json.Object)
			if string(o["id"].(json.String)) == "memory:multi" {
				oob_cid = u64(o["change_id"].(json.Integer))
			}
		}
	}
	testing.expect(t, oob_cid > e3.change_id, "oob bumped change_id")

	// Restore v3 manually on disk, then ledger_check reconciles back to .Active
	testing.expect(t, lt_write_file(f1, "v3\n"), "restore v3 on disk")
	r_chk_clean := run_command(Ledger_Check{id = "memory:multi"}, {kind = .UI})
	testing.expect(t, r_chk_clean.ok && strings.contains(r_chk_clean.data, `"ok":true`), r_chk_clean.data)
	{
		r_l3 := run_command(Ledger_List{}, {kind = .UI})
		v, _ := json.parse_string(r_l3.data, .JSON, true, context.temp_allocator)
		for item in v.(json.Object)["changes"].(json.Array) {
			o := item.(json.Object)
			if u64(o["change_id"].(json.Integer)) == oob_cid {
				testing.expect(t, !bool(o["undoable"].(json.Boolean)), "reconciled OOB change must be undoable=false")
			}
		}
	}
	r_oob_stale := run_command(Ledger_Undo{change_id = oob_cid}, {kind = .UI})
	testing.expect(t, !r_oob_stale.ok && strings.contains(r_oob_stale.error, "not the latest undoable"), r_oob_stale.error)

	// 3. v1 -> v2 -> OOB edit -> ledger_check; ledger_undo{id} restores v2 (not v1) and unlinks bak1.
	f2 := fmt.tprintf("%s/oob_id.md", dir)
	testing.expect(t, lt_write_file(f2, "oob-v1\n"), "write f2 v1")
	e2_v1, ok_21, _ := ledger_record_internal("memory:oob_id", .Memory, f2, "atlas", "v1", "v1", allocator = context.temp_allocator)
	testing.expect(t, ok_21, "record f2 v1")
	testing.expect(t, lt_write_file(f2, "oob-v2\n"), "write f2 v2")
	e2_v2, ok_22, _ := ledger_record_internal("memory:oob_id", .Memory, f2, "atlas", "v2", "v2", allocator = context.temp_allocator)
	testing.expect(t, ok_22, "record f2 v2")
	bak1_path := fmt.tprintf("%s/%s/%s", dir, LEDGER_BACKUPS_DIR, e2_v1.snapshot_path)
	bak2_path := fmt.tprintf("%s/%s/%s", dir, LEDGER_BACKUPS_DIR, e2_v2.snapshot_path)
	testing.expect(t, os.exists(bak1_path), "bak1 exists before oob undo")
	testing.expect(t, os.exists(bak2_path), "bak2 exists before oob undo")

	testing.expect(t, lt_write_file(f2, "oob-dirty\n"), "write f2 oob")
	r_chk2 := run_command(Ledger_Check{id = "memory:oob_id"}, {kind = .UI})
	testing.expect(t, r_chk2.ok && strings.contains(r_chk2.data, `"ok":false`), r_chk2.data)

	r_undo_id := run_command(Ledger_Undo{id = "memory:oob_id"}, {kind = .UI})
	testing.expectf(t, r_undo_id.ok, "undo OOB by id: %s", r_undo_id.error)
	b_f2, _ := os.read_entire_file(f2, context.temp_allocator)
	testing.expect_value(t, string(b_f2), "oob-v2\n")
	testing.expect(t, !os.exists(bak1_path), "bak1 must be unlinked after OOB undo (no leak)")
	testing.expect(t, os.exists(bak2_path), "bak2 remains as active snapshot")

	// 4. Corrupted/truncated backup file fails hash check BEFORE renameat and leaves live file untouched.
	f3 := fmt.tprintf("%s/corrupt_bak.md", dir)
	testing.expect(t, lt_write_file(f3, "good-v1\n"), "write f3 v1")
	e3_v1, ok_31, _ := ledger_record_internal("memory:corrupt_bak", .Memory, f3, "atlas", "v1", "v1", allocator = context.temp_allocator)
	testing.expect(t, ok_31, "record f3 v1")
	testing.expect(t, lt_write_file(f3, "live-v2\n"), "write f3 v2")
	e3_v2, ok_32, _ := ledger_record_internal("memory:corrupt_bak", .Memory, f3, "atlas", "v2", "v2", allocator = context.temp_allocator)
	testing.expect(t, ok_32, "record f3 v2")

	corrupt_bak := fmt.tprintf("%s/%s/%s", dir, LEDGER_BACKUPS_DIR, e3_v1.snapshot_path)
	testing.expect(t, lt_write_file(corrupt_bak, "corrupted"), "corrupt backup on disk")
	r_corrupt := run_command(Ledger_Undo{change_id = e3_v2.change_id}, {kind = .UI})
	testing.expect(t, !r_corrupt.ok && strings.contains(r_corrupt.error, "hash mismatch"), r_corrupt.error)
	b_f3, _ := os.read_entire_file(f3, context.temp_allocator)
	testing.expect_value(t, string(b_f3), "live-v2\n")
}

@(test)
set_home_close_clears_atlas_focus :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	lt_reset_state()
	defer lt_reset_state()

	state.home_open = true
	state.focus_widget = "atlas_memory_search"
	r := run_command(Set_Home{open = false}, {kind = .UI})
	testing.expect(t, r.ok, "Set_Home{open=false} succeeds")
	testing.expect_value(t, state.home_open, false)
	testing.expect_value(t, state.focus_widget, "")
}

@(test)
ledger_record_batch_atomicity_and_cleanup :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root := lt_tmp_dir("batch")
	defer os.remove_all(root)
	ddir := fmt.tprintf("%s/data", root)
	os.make_directory_all(ddir)

	ledger_reset(ddir)
	defer ledger_reset()

	f1 := fmt.tprintf("%s/f1.md", root)
	f2 := fmt.tprintf("%s/f2.md", root)
	missing := fmt.tprintf("%s/missing.md", root)
	_ = os.write_entire_file(f1, transmute([]u8)string("file 1 v1\n"))
	_ = os.write_entire_file(f2, transmute([]u8)string("file 2 v1\n"))

	count_baks :: proc(ddir: string) -> int {
		bdir := fmt.tprintf("%s/ledger-backups", ddir)
		entries, err := os.read_all_directory_by_path(bdir, context.temp_allocator)
		if err != nil do return 0
		n := 0
		for e in entries do if strings.has_suffix(e.name, ".bak") do n += 1
		return n
	}

	// 1. Duplicate id in batch rejected up front with zero disk side effects.
	dup_items := [2]Ledger_Record_Item{
		{id = "memory:dup.md", kind = .Memory, path = f1, who = "atlas", why = "test", diff_summary = "a"},
		{id = "memory:dup.md", kind = .Memory, path = f2, who = "atlas", why = "test", diff_summary = "b"},
	}
	_, dup_ok, dup_err := ledger_record_batch_internal(dup_items[:])
	testing.expect(t, !dup_ok && strings.contains(dup_err, "duplicate"), "duplicate id in batch must fail")
	testing.expect_value(t, count_baks(ddir), 0)

	// 2. Phase 1 error on 2nd item cleans up .bak created for 1st item and leaves ledger untouched.
	p1_items := [2]Ledger_Record_Item{
		{id = "memory:f1.md", kind = .Memory, path = f1, who = "atlas", why = "test", diff_summary = "a"},
		{id = "memory:missing.md", kind = .Memory, path = missing, who = "atlas", why = "test", diff_summary = "b"},
	}
	_, p1_ok, _ := ledger_record_batch_internal(p1_items[:])
	testing.expect(t, !p1_ok, "phase 1 missing file must fail")
	testing.expect_value(t, count_baks(ddir), 0)
	testing.expect(t, !ledger_has_entry("memory:f1.md"), "phase 1 failure must not record item 1")

	// 3. Happy path batch commits both files atomically.
	ok_items := [2]Ledger_Record_Item{
		{id = "memory:f1.md", kind = .Memory, path = f1, who = "atlas", why = "batch v1", diff_summary = "v1"},
		{id = "memory:f2.md", kind = .Memory, path = f2, who = "atlas", why = "batch v1", diff_summary = "v1"},
	}
	ents, ok1, err1 := ledger_record_batch_internal(ok_items[:])
	testing.expectf(t, ok1 && len(ents) == 2, "batch commit failed: %s", err1)
	testing.expect_value(t, count_baks(ddir), 2)
	testing.expect(t, ents[0].change_id > 0 && ents[1].change_id == ents[0].change_id + 1, "monotonic change ids")

	// 4. Phase 2 failure (ledger_write_fail_hook) restores prior state and unlinks all newly created .bak files.
	_ = os.write_entire_file(f1, transmute([]u8)string("file 1 v2\n"))
	_ = os.write_entire_file(f2, transmute([]u8)string("file 2 v2\n"))
	ledger_write_fail_hook = proc() -> bool { return true }
	_, p2_ok, _ := ledger_record_batch_internal(ok_items[:])
	ledger_write_fail_hook = nil
	testing.expect(t, !p2_ok, "phase 2 write failure must fail")
	testing.expect_value(t, count_baks(ddir), 2) // only the original 2 backups remain

	// Restore files to v1 and verify ledger_check is completely clean.
	_ = os.write_entire_file(f1, transmute([]u8)string("file 1 v1\n"))
	_ = os.write_entire_file(f2, transmute([]u8)string("file 2 v1\n"))
	r_chk := run_command(Ledger_Check{kind = "memory"}, {kind = .UI})
	testing.expectf(t, r_chk.ok && strings.contains(r_chk.data, `"out_of_band":[]`), "ledger_check must be clean: %s", r_chk.data)
}

// A link_group batch of 3+ files stores group_id (first change id) on every member and a poison
// linked_change_id older builds can never follow; undo by any member restores all of them. With
// group_id stripped (an older build rewrote the ledger) every member refuses. A 2-file group stays a
// plain mutual pair on disk.
@(test)
ledger_group_undo_poison_id_and_pair_format :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	lt_reset_state()
	defer lt_reset_state()
	root := lt_tmp_dir("group")
	defer os.remove_all(root)
	ddir := fmt.tprintf("%s/data", root)
	os.make_directory_all(ddir)
	ledger_reset(ddir)
	defer ledger_reset()
	ui := Caller{kind = .UI}
	ledger_json := fmt.tprintf("%s/%s", ddir, LEDGER_FILE)
	read :: proc(p: string) -> string {
		b, err := os.read_entire_file(p, context.temp_allocator)
		return err == nil ? string(b) : ""
	}

	paths: [3]string
	for i in 0 ..< 3 {
		paths[i] = fmt.tprintf("%s/g%d.md", root, i)
		lt_write_file(paths[i], fmt.tprintf("g%d v1\n", i))
		_, ok, err := ledger_record_internal(fmt.tprintf("memory:g%d", i), .Memory, paths[i], "atlas", "v1", "v1", allocator = context.temp_allocator)
		testing.expectf(t, ok, "record v1: %s", err)
	}
	record_group :: proc(paths: []string, ver: string) -> ([]Ledger_Entry, bool, string) {
		items := make([]Ledger_Record_Item, len(paths), context.temp_allocator)
		for p, i in paths {
			lt_write_file(p, fmt.tprintf("g%d %s\n", i, ver))
			items[i] = {id = fmt.tprintf("memory:g%d", i), kind = .Memory, path = p, who = "atlas", why = "group", diff_summary = ver, link_group = true}
		}
		return ledger_record_batch_internal(items)
	}

	// 1. Serialisation: poison link and group_id on all three members.
	ents, ok, err := record_group(paths[:], "v2")
	if !testing.expectf(t, ok && len(ents) == 3, "group batch: %s", err) do return
	raw := read(ledger_json)
	testing.expect_value(t, strings.count(raw, fmt.tprintf(`"linked_change_id":%d`, LEDGER_LINK_POISON)), 3)
	testing.expect_value(t, strings.count(raw, fmt.tprintf(`"group_id":%d`, ents[0].change_id)), 3)

	// 2. Undo by a non-primary member restores every file.
	ur := run_command(Ledger_Undo{change_id = ents[1].change_id}, ui)
	testing.expectf(t, ur.ok, "undo by member 2: %s", ur.error)
	testing.expect(t, strings.contains(ur.data, `"undone":3`), ur.data)
	for p, i in paths do testing.expect_value(t, read(p), fmt.tprintf("g%d v1\n", i))

	// 3. A 2-file link_group batch is a plain mutual pair (no group_id, no poison).
	pp := [2]string{fmt.tprintf("%s/p0.md", root), fmt.tprintf("%s/p1.md", root)}
	pitems: [2]Ledger_Record_Item
	for p, i in pp {
		lt_write_file(p, "pair v1\n")
		pitems[i] = {id = fmt.tprintf("memory:p%d", i), kind = .Memory, path = p, who = "atlas", why = "pair", diff_summary = "v1", link_group = true}
	}
	pents, pok, perr := ledger_record_batch_internal(pitems[:])
	if !testing.expectf(t, pok && len(pents) == 2, "pair batch: %s", perr) do return
	raw = read(ledger_json)
	testing.expect(t, strings.contains(raw, fmt.tprintf(`"undoable":false,"linked_change_id":%d}`, pents[1].change_id)), raw)
	testing.expect(t, strings.contains(raw, fmt.tprintf(`"undoable":false,"linked_change_id":%d}`, pents[0].change_id)), raw)
	testing.expect_value(t, strings.count(raw, `"group_id"`), 3)

	// 4. An older build rewrote the ledger and dropped group_id: every member refuses, since too.
	ents2, ok2, err2 := record_group(paths[:], "v3")
	if !testing.expectf(t, ok2 && len(ents2) == 3, "group batch 2: %s", err2) do return
	raw = read(ledger_json)
	stripped, _ := strings.replace_all(raw, fmt.tprintf(`,"group_id":%d`, ents2[0].change_id), "", context.temp_allocator)
	testing.expect(t, stripped != raw, "group_id present before stripping")
	testing.expect(t, lt_write_file(ledger_json, stripped), "write stripped ledger")
	ledger_reset(ddir)
	for e in ents2 {
		r := run_command(Ledger_Undo{change_id = e.change_id}, ui)
		testing.expectf(t, !r.ok, "undo of change %d without group_id must refuse", e.change_id)
	}
	_ = run_command(Ledger_Undo{since_ts = 1}, ui)
	for p, i in paths do testing.expect_value(t, read(p), fmt.tprintf("g%d v3\n", i))

	// 5. Every member's target is checked (path shape, secret path) before the first file is restored.
	ents3, ok3, err3 := record_group(paths[:], "v4")
	if !testing.expectf(t, ok3 && len(ents3) == 3, "group batch 3: %s", err3) do return
	raw = read(ledger_json)
	secret, _ := strings.replace_all(raw, `/g2.md"`, `/g2.pem"`, context.temp_allocator)
	testing.expect(t, secret != raw, "member path present")
	testing.expect(t, lt_write_file(ledger_json, secret), "write ledger")
	ledger_reset(ddir)
	r5 := run_command(Ledger_Undo{change_id = ents3[0].change_id}, ui)
	testing.expect(t, !r5.ok && strings.contains(r5.error, "secret"), r5.error)
	for p, i in paths do testing.expect_value(t, read(p), fmt.tprintf("g%d v4\n", i))
}

// Undo since (bulk rollback, ledger_undo since_ts) is this Mac's user's only: a paired browser or a
// hub is refused and nothing is restored; the local window's runs; one change's Undo stays a
// browser's (ledger_undo_single_and_since_ts_and_safety).
@(test)
ledger_undo_since_is_local_only :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	lt_reset_state()
	defer lt_reset_state()
	dir := lt_tmp_dir("undo-since-local")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()

	f := fmt.tprintf("%s/note.md", dir)
	testing.expect(t, lt_write_file(f, "one\n"), "write v1")
	_, ok1, _ := ledger_record_internal("memory:since", .Memory, f, "atlas", "create", "v1", allocator = context.temp_allocator)
	testing.expect(t, lt_write_file(f, "two\n"), "write v2")
	_, ok2, _ := ledger_record_internal("memory:since", .Memory, f, "atlas", "edit", "v2", allocator = context.temp_allocator)
	testing.expect(t, ok1 && ok2, "recorded")

	for c in ([]Caller{{kind = .UI, web = true}, {kind = .UI, hub = true}}) {
		r := run_command(Ledger_Undo{since_ts = 1}, c)
		testing.expect(t, !r.ok, "a browser's or hub's Undo since is refused")
		testing.expect_value(t, r.error, "Undo since is done at your Mac")
		now, _ := os.read_entire_file(f, context.temp_allocator)
		testing.expect_value(t, string(now), "two\n") // nothing restored
	}

	r := run_command(Ledger_Undo{since_ts = 1}, {kind = .UI})
	testing.expectf(t, r.ok, "the local window's Undo since: %s", r.error)
	now, _ := os.read_entire_file(f, context.temp_allocator)
	testing.expect_value(t, string(now), "one\n")
}

@(private = "file")
lt_group :: proc(t: ^testing.T, dir, tag: string, count: int) -> []Ledger_Entry {
	items := make([]Ledger_Record_Item, count, context.temp_allocator)
	for &item, i in items {
		id := fmt.tprintf("%s-%d", tag, i)
		item = {id = id, kind = .Prompt, path = fmt.tprintf("%s/%s", dir, id), link_group = true}
		testing.expect(t, lt_write_file(item.path, "before"))
	}
	_, ok, err := ledger_record_batch_internal(items)
	testing.expect(t, ok, err)
	for item in items do testing.expect(t, lt_write_file(item.path, "after"))
	entries, saved, why := ledger_record_batch_internal(items)
	testing.expect(t, saved, why)
	return entries
}

@(private = "file")
lt_fail_at: int

@(private = "file")
lt_fail_write :: proc() -> bool {
	lt_fail_at -= 1
	return lt_fail_at == 0
}

@(private = "file")
lt_read :: proc(path: string) -> string {
	b, _ := os.read_entire_file(path, context.temp_allocator)
	return string(b)
}

@(test)
ledger_interrupted_pair_retries_original_handle :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("retry")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	pair := lt_group(t, dir, "pair", 2)
	lt_fail_at = 2
	ledger_write_fail_hook = lt_fail_write
	cmd := Ledger_Undo{change_id = pair[0].change_id}
	r, _ := apply_ledger_undo(cmd, {kind = .UI})
	testing.expect(t, !r.ok)
	ledger_reset(dir)
	for e in pair {
		testing.expect_value(t, lt_read(e.path), "before")
		for name in ([2]string{e.prev_snapshot_path, e.snapshot_path}) {
			testing.expect(t, os.exists(fmt.tprintf("%s/%s/%s", dir, LEDGER_BACKUPS_DIR, name)), "both snapshots retained")
		}
	}
	retry, _ := apply_ledger_undo(cmd, {kind = .UI})
	testing.expect(t, retry.ok && strings.contains(retry.data, `"undone":2`), retry.error)
}

@(test)
ledger_undo_refuses_unreadable_counter_before_restore :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("counter")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	pair := lt_group(t, dir, "pair", 2)
	path := ledger_file_path()
	body, _ := strings.replace_all(lt_read(path), `"next_change_id":4`, `"next_change_id":9223372036854775806`, context.temp_allocator)
	testing.expect(t, lt_write_file(path, body))
	ledger_reset(dir)
	r, _ := apply_ledger_undo({since_ts = 1}, {kind = .UI})
	testing.expect(t, !r.ok && strings.contains(r.error, "capacity"), r.error)
	for e in pair do testing.expect_value(t, lt_read(e.path), "after")
	testing.expect(t, lt_read(path) == body, "readable ledger unchanged")
}

@(private = "file")
lt_v1 :: proc(body: string) -> string {
	at := strings.index(body, `,"undo_v1":`)
	return at < 0 ? body : fmt.tprintf("%s}", body[:at])
}

@(private = "file")
lt_edit_at_marker: string

@(private = "file")
lt_edit_during_undo :: proc() -> bool {
	if lt_fail_write() do _ = lt_write_file(lt_edit_at_marker, "intervening")
	return false
}

@(test)
ledger_bulk_stops_at_partial_group_and_rechecks_restored_members :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("partial")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	last := lt_group(t, dir, "oldest", 1)[0]
	middle := lt_group(t, dir, "middle", 3)
	first := lt_group(t, dir, "newest", 1)[0]
	// All three are genuine legacy groups. Intervene after planning, during
	// the second group's marker. Two of its three files will be restored.
	path := ledger_file_path()
	testing.expect(t, lt_write_file(path, lt_v1(lt_read(path))))
	ledger_reset(dir)
	lt_edit_at_marker, lt_fail_at = middle[2].path, 4
	defer lt_edit_at_marker = ""
	ledger_write_fail_hook = lt_edit_during_undo
	r, _ := apply_ledger_undo({since_ts = 1}, {kind = .UI})
	testing.expect(t, !r.ok && strings.contains(r.error, "completed groups: 1"), r.error)
	testing.expect_value(t, lt_read(first.path), "before")
	testing.expect_value(t, lt_read(last.path), "after")
	testing.expect_value(t, lt_read(middle[0].path), "before")
	testing.expect_value(t, lt_read(middle[1].path), "before")
	testing.expect_value(t, lt_read(middle[2].path), "intervening")
	ledger_reset(dir)
	_, _ = apply_ledger_check({id = middle[0].id})
	_, ok, _ := ledger_record_internal(middle[0].id, .Prompt, middle[0].path, "user", "", "")
	testing.expect(t, !ok, "an interrupted member is reserved")
	testing.expect(t, lt_write_file(middle[0].path, "newer"))
	testing.expect(t, lt_write_file(middle[2].path, "after"))
	ledger_reset(dir)
	retry, _ := apply_ledger_undo({change_id = middle[1].change_id}, {kind = .UI})
	testing.expect(t, !retry.ok)
	testing.expect_value(t, lt_read(middle[0].path), "newer")
	testing.expect_value(t, lt_read(middle[2].path), "after")
	for e in middle {
		for name in ([2]string{e.prev_snapshot_path, e.snapshot_path}) {
			testing.expect(t, os.exists(fmt.tprintf("%s/%s/%s", dir, LEDGER_BACKUPS_DIR, name)))
		}
	}
	testing.expect(t, lt_write_file(middle[0].path, "before"))
	ledger_reset(dir)
	again, _ := apply_ledger_undo({since_ts = 1}, {kind = .UI})
	testing.expect(t, again.ok && strings.contains(again.data, `"undone":4`) && !strings.contains(again.data, first.id), again.error)
	for e in middle do testing.expect_value(t, lt_read(e.path), "before")
	testing.expect_value(t, lt_read(last.path), "before")
}

@(test)
ledger_bulk_failure_at_each_publication_boundary :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	for n in 1 ..= 9 {
		dir := lt_tmp_dir("boundary")
		defer os.remove_all(dir)
		ledger_reset(dir)
		defer ledger_reset()
		groups: [3][]Ledger_Entry
		#reverse for &g, i in groups do g = lt_group(t, dir, fmt.tprintf("batch%d", i), i + 1)
		lt_fail_at = n
		ledger_write_fail_hook = lt_fail_write
		r, _ := apply_ledger_undo({since_ts = 1}, {kind = .UI})
		testing.expect(t, !r.ok && lt_fail_at == 0, "first failed publication stops the batch")
		ledger_reset(dir)
		for g, i in groups {
			for e in g do testing.expect_value(t, lt_read(e.path), i < (n + 1) / 3 ? "before" : "after")
			if i < (n - 1) / 3 {
				repeat, _ := apply_ledger_undo({id = g[0].id}, {kind = .UI})
				testing.expect(t, !repeat.ok, "completed group was consumed")
			}
		}
		g := groups[(n - 1) / 3]
		retry, _ := apply_ledger_undo({change_id = g[len(g) - 1].change_id}, {kind = .UI})
		testing.expect(t, retry.ok, retry.error)
		for e in g do testing.expect_value(t, lt_read(e.path), "before")
	}
}

@(test)
ledger_interrupted_downgrade_and_damaged_history :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("downgrade")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	pair := lt_group(t, dir, "move", 2)
	path := ledger_file_path()
	legacy := lt_v1(lt_read(path))
	broken, _ := strings.replace_all(legacy, `,"linked_change_id":3`, "", context.temp_allocator)
	testing.expect(t, broken != legacy && lt_write_file(path, broken))
	ledger_reset(dir)
	for e in pair {
		r, _ := apply_ledger_undo({change_id = e.change_id}, {kind = .UI})
		testing.expect(t, !r.ok, "nonreciprocal pair")
	}
	_, _ = apply_ledger_undo({since_ts = 1}, {kind = .UI})
	for e in pair do testing.expect_value(t, lt_read(e.path), "after")
	testing.expect(t, lt_write_file(path, legacy))
	ledger_reset(dir)
	lt_fail_at = 2
	ledger_write_fail_hook = lt_fail_write
	r, _ := apply_ledger_undo({id = pair[0].id}, {kind = .UI})
	testing.expect(t, !r.ok && lt_fail_at == 0)
	body := lt_read(path)
	stripped := lt_v1(body)
	for e in pair {
		testing.expect(t, !strings.contains(stripped, e.prev_snapshot_path) && !strings.contains(stripped, e.snapshot_path), "no legacy overwrite handles")
	}
	damaged, _ := strings.replace_all(body, pair[0].snapshot_path, "bad.bak", context.temp_allocator)
	for variant in ([2]string{damaged, stripped}) {
		testing.expect(t, variant != body && lt_write_file(path, variant))
		testing.expect(t, lt_write_file(pair[0].path, "intervening"))
		ledger_reset(dir)
		_, _ = apply_ledger_check({})
		for cmd in ([3]Ledger_Undo{{id = pair[0].id}, {change_id = pair[1].change_id}, {since_ts = 1}}) {
			u, _ := apply_ledger_undo(cmd, {kind = .UI})
			testing.expect(t, !u.ok || strings.contains(u.data, `"undone":0`))
		}
		testing.expect_value(t, lt_read(pair[0].path), "intervening")
	}
}

@(test)
ledger_removal_cannot_overwrite_a_recreation :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("removed")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	path := fmt.tprintf("%s/custom", dir)
	testing.expect(t, lt_write_file(path, "original"))
	cid, ok, err := ledger_record_undoable_removal_internal("custom", .Prompt, path, "user", "reset", "")
	testing.expect(t, ok && !os.exists(path), err)
	lt_edit_at_marker, lt_fail_at = path, 1
	defer lt_edit_at_marker = ""
	ledger_write_fail_hook = lt_edit_during_undo
	r, _ := apply_ledger_undo({change_id = cid}, {kind = .UI})
	testing.expect(t, !r.ok)
	ledger_reset(dir)
	_, _ = apply_ledger_undo({since_ts = 1}, {kind = .UI})
	testing.expect_value(t, lt_read(path), "intervening")
	os.remove(path)
	u, _ := apply_ledger_undo({id = "custom"}, {kind = .UI})
	testing.expect(t, u.ok, u.error)
	testing.expect_value(t, lt_read(path), "original")
}

// 512 entries and 498 changes. Enough room for one revert, not the pair
// that follows it. Include escaped punctuation inside strings so a byte or
// delimiter approximation is not equivalent to the reader's shape guard.
@(test)
ledger_legacy_shape_budget_admits_all_or_none :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("shape")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	pair := lt_group(t, dir, "linked", 2)
	first := lt_group(t, dir, "single", 1)[0]
	path := ledger_file_path()
	legacy := lt_v1(lt_read(path))
	at := strings.index(legacy, `],"changes":[`)
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"v":1,"next_change_id":1010,"entries":[`)
	strings.write_string(&b, legacy[strings.index(legacy, `[{`) + 1:at])
	for i in 0 ..< 509 {
		fmt.sbprintf(&b, `,{{"id":"pad%d","kind":"prompt","path":"/unused%d","hash":"%s","status":"out_of_band","who":"user","why":"\":,","diff_summary":"","prev_hash":"","prev_snapshot_path":"","snapshot_path":"a.bak","last_oob":"missing","pre_oob_status":"pending","ts":0,"change_id":%d}}`, i, i, first.hash, 500 + i)
	}
	strings.write_string(&b, legacy[at:len(legacy)-2])
	for i in 0 ..< 492 {
		fmt.sbprintf(&b, `,{{"change_id":%d,"entry_id":"pad%d","kind":"prompt","action":"recorded","who":"user","why":"","diff_summary":"","ts":0,"undoable":false`, 500 + i, i)
		if i < 84 do fmt.sbprintf(&b, `,"linked_change_id":%d`, 500 + (i ~ 1))
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, "]}")
	body := strings.to_string(b)
	testing.expect(t, json_shape_ok(body, 24_493) && !json_shape_ok(body, 24_492), "exact old-reader boundary fixture")
	testing.expect(t, lt_write_file(path, body))
	ledger_reset(dir)
	for cmd in ([2]Ledger_Undo{{since_ts = 1}, {change_id = pair[0].change_id}}) {
		r, _ := apply_ledger_undo(cmd, {kind = .UI})
		testing.expect(t, !r.ok && strings.contains(r.error, "capacity"), r.error)
		testing.expect(t, lt_read(path) == body, "no prefix published")
		for e in pair do testing.expect_value(t, lt_read(e.path), "after")
		testing.expect_value(t, lt_read(first.path), "after")
	}
	u, _ := apply_ledger_undo({id = first.id}, {kind = .UI})
	testing.expect(t, u.ok, u.error)
	full := lt_read(path)
	testing.expect(t, json_shape_ok(full, 24_511) && !json_shape_ok(full, 24_510))
	ledger_reset(dir)
	_, saved, err := ledger_record_internal(first.id, .Prompt, first.path, "user", "", "")
	testing.expect(t, !saved && strings.contains(err, "capacity"), err)
	testing.expect(t, lt_read(path) == full, "ordinary publication cannot evict old-readable history")
	ledger_reset(dir)
	testing.expect(t, ledger_has_entry(first.id) && ledger_has_entry(pair[1].id))
}

@(test)
ledger_rolloff_preserves_proven_pair_after_later_stop :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("rolloff")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	pair := lt_group(t, dir, "legacy", 2)
	first := lt_group(t, dir, "first", 3)
	path := ledger_file_path()
	legacy := lt_v1(lt_read(path))
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, legacy[:len(legacy)-2])
	for i in 11 ..= 500 do fmt.sbprintf(&b, `,{{"change_id":%d,"entry_id":"other","kind":"prompt","action":"recorded","who":"user","why":"","diff_summary":"","ts":0,"undoable":false}}`, i)
	strings.write_string(&b, "]}")
	body, _ := strings.replace_all(strings.to_string(b), `"next_change_id":10`, `"next_change_id":500`, context.temp_allocator)
	// The early group would fit and evict the legacy pair's first row,
	// but admitting the following completion exhausts the signed counter.
	full, _ := strings.replace_all(body, `"next_change_id":500`, `"next_change_id":9223372036854775804`, context.temp_allocator)
	testing.expect(t, lt_write_file(path, full))
	ledger_reset(dir)
	refused, _ := apply_ledger_undo({since_ts = 1}, {kind = .UI})
	testing.expect(t, !refused.ok && strings.contains(refused.error, "capacity") && lt_read(path) == full)
	for e in first do testing.expect_value(t, lt_read(e.path), "after")
	for e in pair do testing.expect_value(t, lt_read(e.path), "after")
	testing.expect(t, lt_write_file(path, body))
	ledger_reset(dir)
	lt_fail_at = 4
	ledger_write_fail_hook = lt_fail_write
	r, _ := apply_ledger_undo({since_ts = 1}, {kind = .UI})
	testing.expect(t, !r.ok && lt_fail_at == 0, r.error)
	for e in first do testing.expect_value(t, lt_read(e.path), "before")
	for e in pair do testing.expect_value(t, lt_read(e.path), "after")
	ledger_reset(dir)
	d, loaded, why := ledger_parse(lt_read(path), context.temp_allocator)
	testing.expect(t, loaded && len(d.changes) == 500 && d.changes[0].change_id == 4, why)
	retry, _ := apply_ledger_undo({change_id = pair[0].change_id}, {kind = .UI})
	testing.expect(t, retry.ok, retry.error)
	for e in pair do testing.expect_value(t, lt_read(e.path), "before")
}

@(test)
ledger_directory_sync_failure_keeps_group_recoverable :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	for n in 1 ..= 2 {
		dir := lt_tmp_dir("sync")
		defer os.remove_all(dir)
		ledger_reset(dir)
		defer ledger_reset()
		pair := lt_group(t, dir, "sync", 2)
		lt_fail_at = n
		ledger_sync_fail_hook = lt_fail_write
		r, _ := apply_ledger_undo({id = pair[1].id}, {kind = .UI})
		testing.expect(t, !r.ok && strings.contains(r.error, "sync"), r.error)
		for e in pair do testing.expect_value(t, lt_read(e.path), n == 1 ? "after" : "before")
		ledger_reset(dir)
		retry, _ := apply_ledger_undo({change_id = pair[0].change_id}, {kind = .UI})
		testing.expect(t, retry.ok, retry.error)
	}
}

@(private = "file")
lt_skill_committing: sync.Sema

@(test)
ledger_skill_writer_lock_order :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("lock-order")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	path := fmt.tprintf("%s/skill.md", dir)
	for text in ([2]string{"before", "after"}) {
		testing.expect(t, lt_write_file(path, text))
		_, ok, err := ledger_record_internal("skill:order", .Skill, path, "user", "", "")
		testing.expect(t, ok, err)
	}
	// The domain writer may enter the ledger while Undo is waiting on
	// skills_mu. The writer's publication precedes the whole Undo.
	sync.lock(&skills_mu)
	undone := false
	th := thread.create_and_start_with_data(&undone, proc(p: rawptr) {
		sync.sema_post(&lt_skill_committing)
		r, _ := apply_ledger_undo({id = "skill:order"}, {kind = .UI})
		(^bool)(p)^ = r.ok
	})
	sync.sema_wait(&lt_skill_committing)
	testing.expect(t, lt_write_file(path, "writer"))
	_, saved, why := ledger_record_internal("skill:order", .Skill, path, "user", "", "")
	sync.unlock(&skills_mu)
	thread.join(th)
	thread.destroy(th)
	testing.expect(t, undone && saved && lt_read(path) == "after", why)
}

@(test)
ledger_ambiguous_legacy_refusal_is_local :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("legacy")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	unknown := lt_group(t, dir, "old", 1)[0]
	single := lt_group(t, dir, "single", 1)[0]
	pair := lt_group(t, dir, "pair", 2)
	oob := lt_group(t, dir, "repair", 1)[0]
	testing.expect(t, lt_write_file(oob.path, "manual"))
	_, _ = apply_ledger_check({id = oob.id})
	path := ledger_file_path()
	legacy := lt_v1(lt_read(path))
	// The first entry still has both snapshots, but no surviving proof
	// that its old change was independent rather than half a move.
	start := strings.index(legacy, `"changes":[`) + len(`"changes":[`)
	third := strings.index(legacy, `{"change_id":3,"entry_id":`)
	if !testing.expect(t, third > start) do return
	body := strings.concatenate({legacy[:start], legacy[third:]}, context.temp_allocator)
	testing.expect(t, lt_write_file(path, body))
	ledger_reset(dir)
	for cmd in ([2]Ledger_Undo{{id = unknown.id}, {change_id = unknown.change_id}}) {
		r, _ := apply_ledger_undo(cmd, {kind = .UI})
		testing.expect(t, !r.ok && strings.contains(r.error, "membership") && lt_read(path) == body, r.error)
	}
	u, _ := apply_ledger_undo({since_ts = 1}, {kind = .UI})
	testing.expect(t, u.ok && strings.contains(u.data, `"undone":4`) && strings.contains(u.data, `"skipped":["old-0"]`), u.data)
	testing.expect_value(t, lt_read(single.path), "before")
	for e in pair do testing.expect_value(t, lt_read(e.path), "before")
	testing.expect_value(t, lt_read(oob.path), "after")
	testing.expect_value(t, lt_read(unknown.path), "after")
	testing.expect_value(t, lt_read(fmt.tprintf("%s/%s/%s", dir, LEDGER_BACKUPS_DIR, unknown.prev_snapshot_path)), "before")
}

@(test)
ledger_public_conflicts_preserve_independent_groups :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	for missing in ([2]bool{false, true}) {
		dir := lt_tmp_dir("conflict")
		defer os.remove_all(dir)
		ledger_reset(dir)
		defer ledger_reset()
		pair := lt_group(t, dir, "bad", 2)
		safe := lt_group(t, dir, "safe", 1)[0]
		path := ledger_file_path()
		body := lt_read(path)
		changed, _ := strings.replace(body, pair[0].prev_snapshot_path, "bad.bak", 1, context.temp_allocator)
		if missing {
			start := strings.index(body, `{"id":"bad-0"`)
			end := strings.index(body, `{"id":"bad-1"`)
			changed = strings.concatenate({body[:start], body[end:]}, context.temp_allocator)
		}
		testing.expect(t, changed != body && lt_write_file(path, changed))
		ledger_reset(dir)
		r, _ := apply_ledger_undo({id = pair[1].id}, {kind = .UI})
		testing.expect(t, !r.ok && lt_read(path) == changed)
		u, _ := apply_ledger_undo({change_id = safe.change_id}, {kind = .UI})
		testing.expect(t, u.ok, u.error)
		ledger_reset(dir)
		_, saved, why := ledger_record_internal(safe.id, .Prompt, safe.path, "user", "", "")
		testing.expect(t, saved, why)
		ledger_reset(dir)
		for e in pair {
			testing.expect_value(t, lt_read(e.path), "after")
			testing.expect(t, strings.contains(lt_read(path), e.prev_snapshot_path))
			testing.expect_value(t, lt_read(fmt.tprintf("%s/%s/%s", dir, LEDGER_BACKUPS_DIR, e.prev_snapshot_path)), "before")
		}
	}
}

@(test)
ledger_unverifiable_register_preserves_exact_history :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("checksum")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	pair := lt_group(t, dir, "pair", 2)
	other := lt_group(t, dir, "other", 1)[0]
	path := ledger_file_path()
	damaged, _ := strings.replace_all(lt_read(path), `"undo_v1":"`, `"undo_v1":"!`, context.temp_allocator)
	testing.expect(t, lt_write_file(path, damaged))
	ledger_reset(dir)
	list, _ := apply_ledger_list({}, {kind = .UI})
	testing.expect(t, list.ok && strings.contains(list.data, pair[0].id) && !strings.contains(list.data, "undo_v1"))
	u, _ := apply_ledger_undo({id = other.id}, {kind = .UI})
	testing.expect(t, !u.ok && strings.contains(u.error, "manual recovery"), u.error)
	_, saved, _ := ledger_record_internal("new", .Prompt, other.path, "user", "", "")
	testing.expect(t, !saved)
	_, removed, _ := ledger_record_undoable_removal_internal(other.id, .Prompt, other.path, "user", "", "")
	testing.expect(t, !removed && lt_read(path) == damaged)
	testing.expect_value(t, lt_read(other.path), "after")
	for e in pair do testing.expect_value(t, lt_read(e.path), "after")
}

@(test)
ledger_failed_removal_rollback_preserves_edit_and_backup :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("rollback")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	path := fmt.tprintf("%s/file", dir)
	testing.expect(t, lt_write_file(path, "original"))
	lt_edit_at_marker = path
	defer lt_edit_at_marker = ""
	lt_fail_at = 2
	ledger_write_fail_hook = proc() -> bool {
		if lt_fail_write() do return true
		return !lt_write_file(lt_edit_at_marker, "intervening")
	}
	_, removed, _ := ledger_record_undoable_removal_internal("file", .Prompt, path, "user", "", "")
	testing.expect(t, !removed && lt_fail_at == 0)
	ledger_reset(dir)
	d, loaded, why := ledger_parse(lt_read(ledger_file_path()), context.temp_allocator)
	if !testing.expect(t, loaded && len(d.entries) == 1, why) do return
	e := d.entries[0]
	u, _ := apply_ledger_undo({id = e.id}, {kind = .UI})
	testing.expect(t, !u.ok)
	_, _ = apply_ledger_check({})
	_, _ = apply_ledger_undo({since_ts = 1}, {kind = .UI})
	testing.expect_value(t, lt_read(path), "intervening")
	testing.expect_value(t, lt_read(fmt.tprintf("%s/%s/%s", dir, LEDGER_BACKUPS_DIR, e.prev_snapshot_path)), "original")
}

@(private = "file")
lt_skill_writes: int

@(test)
ledger_skill_admits_baseline_and_final_before_writes :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("skill-capacity")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	path := ledger_file_path()
	file := fmt.tprintf("%s/SKILL.md", dir)
	testing.expect(t, lt_write_file(file, "before"))

	// One entry slot, enough v1 shape for the baseline but not the edit.
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"v":1,"next_change_id":511,"entries":[`)
	for i in 1 ..= 511 {
		if i > 1 do strings.write_byte(&b, ',')
		fmt.sbprintf(&b, `{{"id":"pad%d","kind":"prompt","path":"/unused%d","hash":"%s","status":"out_of_band","who":"user","why":"","diff_summary":"","prev_hash":"","prev_snapshot_path":"","snapshot_path":"a.bak","last_oob":"missing","pre_oob_status":"pending","ts":0,"change_id":%d}}`, i, i, LEDGER_REMOVED_HASH, i)
	}
	strings.write_string(&b, `],"changes":[`)
	for i in 1 ..= 498 {
		if i > 1 do strings.write_byte(&b, ',')
		fmt.sbprintf(&b, `{{"change_id":%d,"entry_id":"pad%d","kind":"prompt","action":"recorded","who":"user","why":"","diff_summary":"","ts":0,"undoable":false`, i, i)
		if i <= 80 do fmt.sbprintf(&b, `,"linked_change_id":%d`, 1 + ((i - 1) ~ 1))
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, "]}")
	body := strings.to_string(b)
	testing.expect(t, json_shape_ok(body, 24_459) && !json_shape_ok(body, 24_458))
	testing.expect(t, lt_write_file(path, body))
	lt_skill_writes = 0
	memory_write_set_fail_hook(proc(_: string) -> bool {
		lt_skill_writes += 1
		return false
	})
	defer memory_write_set_fail_hook(nil)
	cid, err := skill_commit_ledger_and_sync(dir, file, "example", "after", "before", true, "atlas", "edit", "summary", false, patch = .Skill_Patch)
	testing.expect(t, cid == 0 && strings.contains(err, "capacity"), err)
	testing.expect_value(t, lt_skill_writes, 0)
	testing.expect_value(t, lt_read(file), "before")
	testing.expect(t, lt_read(path) == body, "no baseline was published")
	testing.expect(t, !os.is_dir(fmt.tprintf("%s/%s", dir, LEDGER_BACKUPS_DIR)))
	ledger_reset(dir)
	testing.expect(t, ledger_has_entry("pad511") && !ledger_has_entry("skill:example"))

	// Repeated rejected skill transitions in a sweep must not retain
	// even one detached history in the outer temporary allocator.
	{
		track: mem.Tracking_Allocator
		mem.tracking_allocator_init(&track, runtime.heap_allocator())
		defer mem.tracking_allocator_destroy(&track)
		context.temp_allocator = mem.tracking_allocator(&track)
		for _ in 0 ..< 10 {
			_, reject := skill_commit_ledger_and_sync(dir, file, "example", "after", "before", true, "atlas", "edit", "summary", false)
			testing.expect(t, strings.contains(reject, "capacity"))
		}
		testing.expect(t, track.peak_memory_allocated < i64(len(body)))
	}

	// A caller cannot publish a prefix after rejecting the later save.
	{
		d, why := ledger_begin_admission()
		defer ledger_end_admission()
		testing.expect(t, why == "", why)
		items := []Ledger_Record_Item{{id = "skill:example", kind = .Skill, path = file}}
		base, err := ledger_plan_batch(&d, items, []string{"before"})
		testing.expect(t, err == "", err)
		_, err = ledger_plan_batch(&d, items, []string{"after"})
		testing.expect(t, strings.contains(err, "capacity"), err)
		testing.expect(t, ledger_publish_batch(base) != "" && lt_read(path) == body)
	}

	// A baseline alone really does fit; it survives a fresh load.
	_, saved, why := ledger_record_internal("skill:example", .Skill, file, "baseline", "initial pre-write snapshot", "baseline")
	testing.expect(t, saved, why)
	ledger_reset(dir)
	testing.expect(t, ledger_has_entry("skill:example"))
}

@(test)
ledger_planned_linked_identities_survive_cold_load :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("plan-linked")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	path := ledger_file_path()
	bdir := fmt.tprintf("%s/%s", dir, LEDGER_BACKUPS_DIR)
	items := []Ledger_Record_Item{
		{id = "left", path = fmt.tprintf("%s/a", dir), kind = .Prompt, who = "baseline"},
		{id = "right", path = fmt.tprintf("%s/b", dir), kind = .Prompt, who = "baseline"},
	}
	before := []string{"original", ""}
	after := []string{"left edit", "right edit"}
	testing.expect(t, lt_write_file(items[0].path, before[0]))
	planned: Ledger_Record_Plan
	identity: string
	{
		d, why := ledger_begin_admission()
		defer ledger_end_admission()
		testing.expect(t, why == "", why)
		base, err := ledger_plan_batch(&d, items, before)
		testing.expect(t, err == "", err)
		for &item in items {
			item.who = "curator"
			item.link_pair = true
		}
		planned, err = ledger_plan_batch(&d, items, after)
		testing.expect(t, err == "", err)
		if err != "" do return
		testing.expect_value(t, len(d.groups), 1)
		identity = d.groups[0].identity
		for e, i in planned.entries {
			testing.expect(t, e.change_id > 0 && e.ts > 0 && e.snapshot_path != "" && e.path == items[i].path)
			testing.expect_value(t, e.prev_snapshot_path, base.entries[i].snapshot_path)
		}
		testing.expect(t, !os.exists(path) && !os.is_dir(bdir) && !os.exists(items[1].path))
		testing.expect(t, lt_write_file(items[1].path, ""))
		testing.expect_value(t, ledger_publish_batch(base), "")
		for item, i in items do testing.expect(t, lt_write_file(item.path, after[i]))
		testing.expect_value(t, ledger_publish_batch(planned), "")
	}
	ledger_reset(dir)
	{
		cold, err := ledger_begin_admission()
		defer ledger_end_admission()
		testing.expect(t, err == "", err)
		testing.expect_value(t, len(cold.groups), 1)
		testing.expect_value(t, cold.groups[0].identity, identity)
		for e, i in planned.entries {
			testing.expect(t, cold.entries[i] == e)
			testing.expect_value(t, cold.changes[2+i].linked_change_id, planned.entries[1-i].change_id)
			testing.expect_value(t, lt_read(fmt.tprintf("%s/%s", bdir, e.snapshot_path)), after[i])
		}
	}
	r, _ := apply_ledger_undo({change_id = planned.entries[1].change_id}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	for item, i in items do testing.expect_value(t, lt_read(item.path), before[i])
}

@(test)
ledger_skill_rejected_change_preserves_history_and_unsafe_rollback_backup :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("skill-fail")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	file := fmt.tprintf("%s/SKILL.md", dir)
	testing.expect(t, lt_write_file(file, "before"))
	lt_fail_at = 1
	ledger_write_fail_hook = lt_fail_write
	cid, err := skill_commit_ledger_and_sync(dir, file, "example", "after", "before", true, "atlas", "edit", "summary", false, patch = .Skill_Patch)
	testing.expect(t, cid == 0 && strings.contains(err, "injected"), err)
	testing.expect_value(t, lt_read(file), "before")
	ledger_reset(dir)
	testing.expect(t, !ledger_has_entry("skill:example") && !os.exists(ledger_file_path()))
	bdir := fmt.tprintf("%s/%s", dir, LEDGER_BACKUPS_DIR)
	files, _ := os.read_all_directory_by_path(bdir, context.temp_allocator)
	testing.expect_value(t, len(files), 0)

	// If the target changes after our write, even a failed save cannot
	// authorize restoring stale inputs over the intervening edit.
	ledger_write_fail_hook = proc() -> bool {
		_ = lt_write_file(lt_edit_at_marker, "intervening")
		return true
	}
	lt_edit_at_marker = file
	defer lt_edit_at_marker = ""
	_, err = skill_commit_ledger_and_sync(dir, file, "example", "after", "before", true, "atlas", "edit", "summary", false)
	testing.expect(t, err != "")
	testing.expect_value(t, lt_read(file), "intervening")
	files, _ = os.read_all_directory_by_path(bdir, context.temp_allocator)
	retained := false
	for f in files do if lt_read(fmt.tprintf("%s/%s", bdir, f.name)) == "before" do retained = true
	testing.expect(t, retained, "keep the original bytes if rollback is unsafe")
}

@(test)
ledger_plan_refuses_stale_or_unverified_publication :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("stale-plan")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	file := fmt.tprintf("%s/a", dir)
	items := []Ledger_Record_Item{{id = "a", path = file, kind = .Prompt}}
	testing.expect(t, lt_write_file(file, "original"))
	plan: Ledger_Record_Plan
	{
		d, why := ledger_begin_admission()
		defer ledger_end_admission()
		testing.expect(t, why == "", why)
		plan, why = ledger_plan_batch(&d, items, []string{"original"})
		testing.expect(t, why == "", why)
	}
	{
		d, why := ledger_begin_admission()
		defer ledger_end_admission()
		testing.expect(t, why == "", why)
		// Even with the same next_change_id, dropping writer exclusion
		// invalidates the entire decision.
		testing.expect(t, ledger_publish_batch(plan) != "")
		plan, why = ledger_plan_batch(&d, items, []string{"new"})
		testing.expect(t, why == "", why)
		testing.expect(t, ledger_publish_batch(plan) != "", "wrong post-write hash")
	}
	testing.expect(t, !os.exists(ledger_file_path()))
	files, _ := os.read_all_directory_by_path(fmt.tprintf("%s/%s", dir, LEDGER_BACKUPS_DIR), context.temp_allocator)
	testing.expect_value(t, len(files), 0)
}

@(test)
ledger_legacy_run_requires_end_boundary :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	for missing in ([2]bool{true, false}) {
		dir := lt_tmp_dir("prefix")
		defer os.remove_all(dir)
		ledger_reset(dir)
		defer ledger_reset()
		members := lt_group(t, dir, "move", 4)
		independent := lt_group(t, dir, "other", 1)[0]
		path := ledger_file_path()
		body := lt_v1(lt_read(path))
		start := strings.index(body, `{"change_id":8,"entry_id":`)
		end := strings.index(body, `{"change_id":9,"entry_id":`)
		if !testing.expect(t, start > 0 && end > start) do return
		tail, _ := strings.replace_all(body[start:end], `"group_id":5`, `"group_id":null`, context.temp_allocator)
		if missing do tail = ""
		testing.expect(t, lt_write_file(path, strings.concatenate({body[:start], tail, body[end:]}, context.temp_allocator)))
		ledger_reset(dir)
		r, _ := apply_ledger_undo({id = members[0].id}, {kind = .UI})
		testing.expect(t, !r.ok, "missing or malformed fourth member is not a triple")
		u, _ := apply_ledger_undo({since_ts = 1}, {kind = .UI})
		testing.expect(t, u.ok && strings.contains(u.data, `"undone":1`), u.error)
		for e in members do testing.expect_value(t, lt_read(e.path), "after")
		testing.expect_value(t, lt_read(independent.path), "before")
	}
}

@(test)
ledger_conflict_survives_accuser_eviction :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("negative")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	pair := lt_group(t, dir, "move", 2)
	path := ledger_file_path()
	legacy := lt_v1(lt_read(path))
	broken, _ := strings.replace_all(legacy, `,"linked_change_id":3`, "", context.temp_allocator)
	// A malformed group_id must not erase the surviving incoming link.
	broken, _ = strings.replace_all(broken, `"linked_change_id":4`, `"linked_change_id":4,"group_id":null`, context.temp_allocator)
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, broken[:len(broken)-2])
	for i in 5 ..= 500 do fmt.sbprintf(&b, `,{{"change_id":%d,"entry_id":"other","kind":"prompt","action":"recorded","who":"user","why":"","diff_summary":"","ts":0,"undoable":false}}`, i)
	strings.write_string(&b, "]}")
	body, _ := strings.replace_all(strings.to_string(b), `"next_change_id":4`, `"next_change_id":500`, context.temp_allocator)
	testing.expect(t, lt_write_file(path, body))
	ledger_reset(dir)
	other := fmt.tprintf("%s/other", dir)
	testing.expect(t, lt_write_file(other, "other"))
	for i in 0 ..< 5 {
		r, _ := apply_ledger_undo({id = pair[1].id}, {kind = .UI})
		testing.expectf(t, !r.ok, "one-way pair refused after %d evictions", i)
		_, ok, err := ledger_record_internal("other", .Prompt, other, "user", "", "")
		testing.expect(t, ok, err)
		ledger_reset(dir)
	}
	for e in pair do testing.expect_value(t, lt_read(e.path), "after")
	testing.expect(t, lt_write_file(pair[1].path, "fresh"))
	_, ok, why := ledger_record_internal(pair[1].id, .Prompt, pair[1].path, "user", "", "")
	testing.expect(t, ok, why)
	ledger_reset(dir)
	u, _ := apply_ledger_undo({id = pair[1].id}, {kind = .UI})
	testing.expect(t, u.ok && lt_read(pair[1].path) == "after", "denial expires on genuine supersession")
}

@(private = "file")
lt_sync_count: int

@(test)
ledger_held_receipt_is_not_installable :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("held")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	pair := lt_group(t, dir, "move", 2)
	lt_sync_count, lt_fail_at = 0, 3
	ledger_sync_fail_hook = proc() -> bool {lt_sync_count += 1; return lt_sync_count == 2}
	ledger_write_fail_hook = lt_fail_write
	r, _ := apply_ledger_undo({id = pair[0].id}, {kind = .UI})
	testing.expect(t, !r.ok && lt_fail_at == 1, "no compensating overwrite")
	ledger_reset(dir)
	_, recorded, _ := ledger_record_internal("alias", .Prompt, pair[1].path, "user", "", "")
	testing.expect(t, !recorded, "destination alias refused while held")
	testing.expect(t, lt_write_file(pair[0].path, "after"))
	u, _ := apply_ledger_undo({id = pair[0].id}, {kind = .UI})
	testing.expect(t, !u.ok && lt_read(pair[0].path) == "after", "a terminal decision never reinstalls")
	testing.expect(t, lt_write_file(pair[0].path, "before"))
	ledger_reset(dir)
	retry, _ := apply_ledger_undo({change_id = pair[1].change_id}, {kind = .UI})
	testing.expect(t, retry.ok, retry.error)
	testing.expect_value(t, strings.count(lt_read(ledger_file_path()), `"action":"reverted"`), 2)
}

@(test)
ledger_file_operation_compatibility :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("files")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	for kind in ([2]Ledger_Kind{.Policy, .Mod}) {
		id := kind == .Mod ? "mod:overlay:test" : "custom-policy"
		path := fmt.tprintf("%s/%s", dir, id)
		testing.expect(t, lt_write_file(path, "before"))
		_, ok, _ := ledger_record_internal(id, kind, path, "user", "", "")
		testing.expect(t, ok && lt_write_file(path, "after"))
		_, saved, err := ledger_record_internal(id, kind, path, "user", "", "", kind == .Mod ? .Reverted : .Active, kind == .Mod ? .Reverted : .Recorded)
		testing.expect(t, saved, err)
		ledger_reset(dir)
		r, _ := apply_ledger_undo({id = id}, {kind = .UI})
		testing.expect(t, r.ok && lt_read(path) == "before", r.error)
	}
}

@(test)
ledger_unconfirmed_skill_is_not_active :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	env := ir_env_begin(t, "hold")
	defer ir_env_end(&env)
	path := fmt.tprintf("%s/skills/held/SKILL.md", env.notes)
	for status in ([2]string{"active", "archived"}) {
		tk_write(path, fmt.tprintf("---\nname: held\ndescription: test\nversion: 1\nstatus: %s\ncreated_by: user\n---\n\n%s", status, "# Test"))
		_, ok, why := ledger_record_internal("skill:held", .Skill, path, "user", "", "")
		testing.expect(t, ok, why)
	}
	lt_fail_at = 2
	ledger_write_fail_hook = lt_fail_write
	r, _ := apply_ledger_undo({id = "skill:held"}, {kind = .UI})
	testing.expect(t, !r.ok && lt_fail_at == 0)
	skills_snapshot_reset_for_test()
	recs, err := skills_list_records(context.temp_allocator)
	testing.expect(t, err == "", err)
	for rec in recs do testing.expect(t, rec.meta.name != "held" || rec.effective_status != "active", "an interrupted skill cannot be exported")
}

@(test)
ledger_policy_preserves_other_edit :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("policies")
	defer os.remove_all(dir)
	prev := home_root
	home_root = dir
	defer home_root = prev
	ledger_reset(dir)
	defer ledger_reset()
	for id in ([2]string{"a", "b"}) {
		_, err := policy_set_internal(id, POLICY_KIND_ERROR_STREAK, true, 3, 3, "", "pi", "", id, "user")
		testing.expect(t, err == "", err)
	}
	memory_write_set_fail_hook(proc(path: string) -> bool {
		if path == runtime_policies_path() {
			raw, _ := strings.replace_all(lt_read(path), `"why":"b"`, `"why":"intervening"`, context.temp_allocator)
			_ = lt_write_file(path, raw)
		}
		return false
	})
	defer memory_write_set_fail_hook(nil)
	r, _ := apply_ledger_undo({id = "policy:a"}, {kind = .UI})
	testing.expect(t, !r.ok && strings.contains(lt_read(runtime_policies_path()), "intervening"), "do not overwrite a changed policy store")
}

@(test)
ledger_policy_capacity_prevents_bulk_prefix :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("policy-full")
	defer os.remove_all(dir)
	prev := home_root
	home_root = dir
	defer home_root = prev
	ledger_reset(dir)
	defer ledger_reset()
	_, err := policy_set_internal("original", POLICY_KIND_ERROR_STREAK, true, 3, 3, "", "pi", "", "", "user")
	testing.expect(t, err == "", err)
	path := runtime_policies_path()
	body := lt_read(path)
	row := body[strings.index(body, "[")+1:strings.last_index(body, "]")]
	rows := make([]string, RUNTIME_POLICIES_MAX, context.temp_allocator)
	for &s, i in rows do s, _ = strings.replace_all(row, `"original"`, fmt.tprintf(`"other%d"`, i), context.temp_allocator)
	full := fmt.tprintf(`{{"version":1,"policies":[%s]}}`, strings.join(rows, ",", context.temp_allocator))
	testing.expect(t, lt_write_file(path, full))
	_, _ = apply_ledger_check({id = "policy:original"})
	first := lt_group(t, dir, "independent", 1)[0]
	prior := lt_read(ledger_file_path())
	r, _ := apply_ledger_undo({since_ts = 1}, {kind = .UI})
	testing.expect(t, !r.ok && strings.contains(r.error, "capacity"), r.error)
	testing.expect(t, lt_read(path) == full && lt_read(first.path) == "after" && lt_read(ledger_file_path()) == prior)
}

@(test)
ledger_removal_requires_durable_backup :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("remove-sync")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	path := fmt.tprintf("%s/custom", dir)
	testing.expect(t, lt_write_file(path, "before"))
	for n in 1 ..= 3 {
		lt_fail_at = n
		ledger_sync_fail_hook = lt_fail_write
		_, ok, _ := ledger_record_undoable_removal_internal("remove", .Prompt, path, "user", "", "")
		testing.expect(t, !ok && lt_fail_at == 0)
		ledger_reset(dir)
		if n < 3 do testing.expect_value(t, lt_read(path), "before")
		else do testing.expect(t, !os.exists(path))
		if n > 1 {
			d, loaded, _ := ledger_parse(lt_read(ledger_file_path()), context.temp_allocator)
			if !testing.expect(t, loaded && len(d.entries) == 1) do return
			testing.expect_value(t, lt_read(fmt.tprintf("%s/%s/%s", dir, LEDGER_BACKUPS_DIR, d.entries[0].prev_snapshot_path)), "before")
		}
	}
}

@(test)
ledger_legacy_rolloff_independent_repairs :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("roll-repair")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	repair := lt_group(t, dir, "repair", 1)[0]
	testing.expect(t, lt_write_file(repair.path, "manual"))
	_, _ = apply_ledger_check({id = repair.id})
	removed := fmt.tprintf("%s/removed", dir)
	testing.expect(t, lt_write_file(removed, "original"))
	cid, ok, err := ledger_record_undoable_removal_internal("removed", .Prompt, removed, "user", "", "")
	testing.expect(t, ok, err)
	path := ledger_file_path()
	legacy := lt_v1(lt_read(path))
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, legacy[:strings.index(legacy, `"changes":[`) + len(`"changes":[`)])
	for i in 5 ..= 504 {
		if i > 5 do strings.write_byte(&b, ',')
		fmt.sbprintf(&b, `{{"change_id":%d,"entry_id":"other","kind":"prompt","action":"recorded","who":"user","why":"","diff_summary":"","ts":0,"undoable":false}}`, i)
	}
	strings.write_string(&b, "]}")
	body, _ := strings.replace_all(strings.to_string(b), `"next_change_id":4`, `"next_change_id":504`, context.temp_allocator)
	testing.expect(t, lt_write_file(path, body))
	ledger_reset(dir)
	r, _ := apply_ledger_undo({change_id = cid}, {kind = .UI})
	testing.expect(t, r.ok && lt_read(removed) == "original", r.error)
	st: posix.stat_t
	testing.expect(t, posix.lstat(strings.clone_to_cstring(removed, context.temp_allocator), &st) == .OK && st.st_nlink == 1)
	ledger_reset(dir)
	u, _ := apply_ledger_undo({since_ts = 1}, {kind = .UI})
	testing.expect(t, u.ok && lt_read(repair.path) == "after", u.error)
}

@(test)
ledger_held_completion_reserves_finalization :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("reserve")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	pair := lt_group(t, dir, "pair", 2)
	path := ledger_file_path()
	body, _ := strings.replace_all(lt_read(path), `"next_change_id":4`, `"next_change_id":9223372036854775805`, context.temp_allocator)
	testing.expect(t, lt_write_file(path, body))
	ledger_reset(dir)
	lt_fail_at = 3
	ledger_write_fail_hook = lt_fail_write
	r, _ := apply_ledger_undo({id = pair[0].id}, {kind = .UI})
	testing.expect(t, !r.ok && strings.contains(r.error, "finalization"), r.error)
	held := lt_read(path)
	ledger_reset(dir)
	other := fmt.tprintf("%s/new", dir)
	testing.expect(t, lt_write_file(other, "extra"))
	_, ok, err := ledger_record_internal("extra", .Prompt, other, "user", "", "")
	testing.expect(t, !ok && strings.contains(err, "capacity") && lt_read(path) == held, err)
	ledger_reset(dir)
	u, _ := apply_ledger_undo({change_id = pair[1].change_id}, {kind = .UI})
	testing.expect(t, u.ok && strings.count(lt_read(path), `"action":"reverted"`) == 2, u.error)
}

@(test)
ledger_checked_install_and_rollback_preserve_edits :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("install")
	defer os.remove_all(dir)
	path := fmt.tprintf("%s/file", dir)
	missing, why := ledger_capture_target(path)
	testing.expect(t, why == "", why)
	testing.expect(t, lt_write_file(path, "racing creation"))
	_, err := ledger_install(missing, "new")
	testing.expect(t, err != "" && lt_read(path) == "racing creation")
	original, _ := ledger_capture_target(path)
	installed, ierr := ledger_install(original, "new")
	testing.expect(t, ierr == "", ierr)
	testing.expect(t, ledger_rollback(installed, original, "racing creation") == "" && lt_read(path) == "racing creation")
	original, _ = ledger_capture_target(path)
	installed, ierr = ledger_install(original, "new")
	testing.expect(t, ierr == "", ierr)
	testing.expect(t, lt_write_file(path, "external"))
	testing.expect(t, ledger_rollback(installed, original, "racing creation") != "" && lt_read(path) == "external")
	os.remove(path)
	installed, ierr = ledger_install(missing, "new")
	testing.expect(t, ierr == "", ierr)
	replacement := fmt.tprintf("%s/other", dir)
	testing.expect(t, lt_write_file(replacement, "new"))
	testing.expect(t, posix.rename(strings.clone_to_cstring(replacement, context.temp_allocator), strings.clone_to_cstring(path, context.temp_allocator)) == 0)
	testing.expect(t, ledger_rollback(installed, missing, "") != "" && lt_read(path) == "new", "equal bytes are not the installed inode")
}

@(test)
ledger_skill_stats_failure_holds_graduation :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	env := ir_env_begin(t, "graduation")
	defer ir_env_end(&env)
	path := fmt.tprintf("%s/skills/rewrite/SKILL.md", env.notes)
	for version in 1 ..= 2 {
		tk_write(path, fmt.tprintf("---\nname: rewrite\ndescription: test\nversion: %d\nstatus: draft\ncreated_by: agent\n---\n\n# Test", version))
		_, ok, why := ledger_record_internal("skill:rewrite", .Skill, path, "user", "", "")
		testing.expect(t, ok, why)
	}
	tk_write(skills_stats_path(), `{"rewrite":{"graduated_version":2,"last_version":2,"usage_count":4}}`)
	memory_write_set_fail_hook(proc(p: string) -> bool {return p == skills_stats_path() || strings.has_suffix(p, "/skill-stats.json")})
	defer memory_write_set_fail_hook(nil)
	r, _ := apply_ledger_undo({id = "skill:rewrite"}, {kind = .UI})
	testing.expect(t, !r.ok && strings.contains(r.error, "reconciliation"), r.error)
	ledger_reset(env.data_root)
	testing.expect(t, ledger_reserved("skill:rewrite") && ledger_reserved("parent", fs_real(fmt.tprintf("%s/skills/rewrite", env.notes))))
	usage, _ := skill_record_use_apply({name = "rewrite", trigger = "user", harness = "pi"}, {kind = .UI})
	testing.expect(t, !usage.ok)
	_, recorded, _ := ledger_record_internal("skill:rewrite", .Skill, path, "user", "", "")
	testing.expect(t, !recorded)
	memory_write_set_fail_hook(nil)
	u, _ := apply_ledger_undo({id = "skill:rewrite"}, {kind = .UI})
	testing.expect(t, u.ok && !ledger_reserved("skill:rewrite"), u.error)
	stats := skills_stats_load_locked()
	testing.expect(t, stats["rewrite"].graduated_version == 0 && stats["rewrite"].usage_count == 4)
}

@(test)
ledger_held_policy_excludes_delivery_not_independent_updates :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("policy-hold")
	defer os.remove_all(dir)
	prev := home_root
	home_root = dir
	defer home_root = prev
	ledger_reset(dir)
	defer ledger_reset()
	for threshold in ([2]int{3, 5}) {
		_, err := policy_set_internal("held", POLICY_KIND_ERROR_STREAK, true, threshold, 3, "", "pi", "", "", "user")
		testing.expect(t, err == "", err)
	}
	lt_fail_at = 3
	ledger_write_fail_hook = lt_fail_write
	r, _ := apply_ledger_undo({id = "policy:held"}, {kind = .UI})
	testing.expect(t, !r.ok && lt_fail_at == 0)
	ledger_reset(dir)
	_, denied := policy_set_internal("held", POLICY_KIND_ERROR_STREAK, true, 4, 3, "", "pi", "", "", "user")
	testing.expect(t, denied != "")
	_, ok, _ := ledger_record_internal("whole", .Prompt, runtime_policies_path(), "user", "", "")
	testing.expect(t, !ok, "cannot alias the held store as a file")
	_, err := policy_set_internal("other", POLICY_KIND_ERROR_STREAK, true, 4, 3, "", "pi", "", "", "user")
	testing.expect(t, err == "", err)
	active, _ := policy_active_apply({}, {kind = .UI})
	testing.expect(t, active.ok && !strings.contains(active.data, `"id":"held"`) && strings.contains(active.data, `"id":"other"`), active.data)
	ledger_reset(dir)
	u, _ := apply_ledger_undo({id = "policy:held"}, {kind = .UI})
	testing.expect(t, u.ok, u.error)
	both, _ := policy_active_apply({}, {kind = .UI})
	testing.expect(t, both.ok && strings.contains(both.data, `"id":"held"`) && strings.contains(both.data, `"id":"other"`), both.data)
}

@(test)
ledger_producer_capacity_before_first_write :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer ledger_reset()
	memory_write_set_fail_hook(proc(_: string) -> bool {lt_skill_writes += 1; return false})
	defer memory_write_set_fail_hook(nil)
	for producer in ([]string{"memory", "rule", "removal"}) {
		dir := lt_tmp_dir(producer)
		defer os.remove_all(dir)
		ledger_reset(dir)
		file := fmt.tprintf("%s/note", dir)
		if producer != "memory" do testing.expect(t, lt_write_file(file, "before"))
		limit := producer == "removal" ? "9223372036854775807" : "9223372036854775806"
		body := fmt.tprintf(`{{"v":1,"next_change_id":%s,"entries":[],"changes":[]}}`, limit)
		testing.expect(t, lt_write_file(ledger_file_path(), body))
		lt_skill_writes = 0
		err: string
		switch producer {
		case "memory":
			b := Memory_File_Batch{mem_dir = dir, caller = {kind = .UI}, seed_empty_baseline = true}
			i, _ := memory_batch_load(&b, "note", file)
			memory_batch_mark_dirty(&b, i, "after", "edit", true)
			_, err = memory_batch_commit(&b, "user", "edit")
		case "rule":
			_, err = rule_commit_file_and_ledger(dir, file, "note", "after", "before", true, "user", "edit", "edit")
		case "removal":
			_, _, err = ledger_record_undoable_removal_internal("note", .Prompt, file, "user", "remove", "")
		}
		testing.expect(t, strings.contains(err, "capacity"), producer)
		testing.expect_value(t, lt_skill_writes, 0)
		testing.expect(t, lt_read(ledger_file_path()) == body, producer)
		testing.expect(t, !os.is_dir(fmt.tprintf("%s/%s", dir, LEDGER_BACKUPS_DIR)), producer)
		testing.expect(t, producer == "memory" ? !os.exists(file) : lt_read(file) == "before", producer)
	}
}

@(test)
ledger_producer_reader_limits_and_baseline_edit :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("producer-limits")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	file := fmt.tprintf("%s/SKILL.md", dir)
	testing.expect(t, lt_write_file(file, strings.repeat("a", 5*1024*1024, context.temp_allocator)))
	_, saved, why := ledger_record_internal("large", .Prompt, file, "user", "", "")
	testing.expect(t, !saved && strings.contains(why, "backup"), why)
	testing.expect(t, !os.is_dir(fmt.tprintf("%s/%s", dir, LEDGER_BACKUPS_DIR)))
	testing.expect(t, lt_write_file(file, "before"))
	lt_fail_at = 2
	ledger_write_fail_hook = lt_fail_write
	_, err := skill_commit_ledger_and_sync(dir, file, "note", strings.repeat("a", MEMORY_WRITE_FILE_MAX+1, context.temp_allocator), "before", true, "user", "edit", "edit", false)
	testing.expect(t, err != "" && lt_fail_at == 2 && !os.exists(ledger_file_path()), "must refuse before baseline")
	testing.expect(t, lt_read(file) == "before")
}

@(test)
ledger_skill_intervening_install_and_memory_rollback :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("intervening")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	lt_edit_at_marker = fmt.tprintf("%s/a", dir)
	defer lt_edit_at_marker = ""
	testing.expect(t, lt_write_file(lt_edit_at_marker, "before"))
	memory_write_set_fail_hook(proc(path: string) -> bool {
		if path == lt_edit_at_marker do _ = lt_write_file(path, "intervening")
		return false
	})
	_, err := skill_commit_ledger_and_sync(dir, lt_edit_at_marker, "note", "after", "before", true, "user", "edit", "edit", false)
	testing.expect(t, err != "" && lt_read(lt_edit_at_marker) == "intervening", "skill changed during staging")
	memory_write_set_fail_hook(nil)
	b := Memory_File_Batch{mem_dir = dir, caller = {kind = .UI}, link_pair = true}
	for name in ([]string{"a", "b"}) {
		file := fmt.tprintf("%s/%s", dir, name)
		testing.expect(t, lt_write_file(file, "before"))
		i, _ := memory_batch_load(&b, name, file)
		memory_batch_mark_dirty(&b, i, "after", "edit", i == 0)
	}
	memory_write_set_fail_hook(proc(path: string) -> bool {
		if !strings.has_suffix(path, "/b") do return false
		_ = lt_write_file(lt_edit_at_marker, "intervening")
		return true
	})
	defer memory_write_set_fail_hook(nil)
	_, err = memory_batch_commit(&b, "user", "edit")
	testing.expect(t, err != "" && lt_read(lt_edit_at_marker) == "intervening", "rollback must preserve intervening edit")
}

@(test)
ledger_ordinary_policy_preserves_other_edit :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("policy-write")
	defer os.remove_all(dir)
	prev := home_root
	home_root = dir
	defer home_root = prev
	ledger_reset(dir)
	defer ledger_reset()
	_, err := policy_set_internal("b", POLICY_KIND_ERROR_STREAK, true, 3, 3, "", "pi", "", "b", "user")
	testing.expect(t, err == "", err)
	body := lt_read(ledger_file_path())
	memory_write_set_fail_hook(proc(path: string) -> bool {
		if path == runtime_policies_path() {
			raw, _ := strings.replace_all(lt_read(path), `"why":"b"`, `"why":"intervening"`, context.temp_allocator)
			_ = lt_write_file(path, raw)
		}
		return false
	})
	defer memory_write_set_fail_hook(nil)
	_, err = policy_set_internal("a", POLICY_KIND_ERROR_STREAK, true, 3, 3, "", "pi", "", "a", "user")
	testing.expect(t, err != "" && lt_read(ledger_file_path()) == body)
	testing.expect(t, strings.contains(lt_read(runtime_policies_path()), "intervening"))
}

@(private = "file")
lt_check_start, lt_check_ready: sync.Sema

@(test)
ledger_check_does_not_observe_failed_memory_install :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("check-barrier")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	b := Memory_File_Batch{mem_dir = dir, caller = {kind = .UI}, link_pair = true}
	for name in ([]string{"left", "right"}) {
		path := fmt.tprintf("%s/%s", dir, name)
		testing.expect(t, lt_write_file(path, "before"))
		i, _ := memory_batch_load(&b, name, path)
		memory_batch_mark_dirty(&b, i, "after", "edit", i == 0)
		_, saved, err := ledger_record_internal(fmt.tprintf("memory:%s", name), .Memory, path, "user", "", "")
		if !testing.expect(t, saved, err) do return
	}
	body := lt_read(ledger_file_path())
	clean := false
	th := thread.create_and_start_with_data(&clean, proc(p: rawptr) {
		sync.sema_wait(&lt_check_start)
		sync.sema_post(&lt_check_ready)
		r, _ := apply_ledger_check({id = "memory:left"})
		(^bool)(p)^ = r.ok && strings.contains(r.data, `"out_of_band":[]`)
	})
	memory_write_set_fail_hook(proc(path: string) -> bool {
		if strings.has_suffix(path, "/right") && lt_read(path) == "before" {
			sync.sema_post(&lt_check_start) // left installed, right staged
			sync.sema_wait(&lt_check_ready)
		}
		return false
	})
	defer memory_write_set_fail_hook(nil)
	lt_fail_at = 1
	ledger_write_fail_hook = lt_fail_write
	_, err := memory_batch_commit(&b, "user", "edit")
	thread.join(th)
	thread.destroy(th)
	testing.expect(t, strings.contains(err, "injected") && clean, err)
	testing.expect(t, lt_read(ledger_file_path()) == body)
	for i in 0 ..< b.count do testing.expect_value(t, lt_read(b.files[i].abs), "before")
}

@(test)
ledger_file_exact_predecessor_and_absent_incarnation :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("predecessor")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	path := fmt.tprintf("%s/note", dir)
	item := Ledger_Record_Item{id = "note", kind = .Prompt, path = path}
	testing.expect(t, lt_write_file(path, "old"))
	_, ok, err := ledger_record_batch_internal([]Ledger_Record_Item{item})
	testing.expect(t, ok, err)
	testing.expect(t, lt_write_file(path, "external"))
	cid, why := ledger_commit_files([]Ledger_File_Edit{{root = dir, item = item, exists = true, before = "external", after = "new", baseline_why = "baseline"}})
	testing.expect(t, cid == 2, why)
	ledger_reset(dir)
	r, _ := apply_ledger_undo({change_id = cid}, {kind = .UI})
	testing.expect(t, r.ok && lt_read(path) == "external", r.error)
	_ = os.remove(path)
	cid, why = ledger_commit_files([]Ledger_File_Edit{{root = dir, item = item, after = "fresh"}})
	testing.expect(t, why == "", why)
	r, _ = apply_ledger_undo({change_id = cid}, {kind = .UI})
	testing.expect(t, !r.ok && lt_read(path) == "fresh", "a new unseeded file cannot inherit an old incarnation")
}

@(test)
ledger_seeded_rejection_never_publishes_a_prefix :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("seeded")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	path := fmt.tprintf("%s/note", dir)
	b := Memory_File_Batch{mem_dir = dir, caller = {kind = .UI}, seed_empty_baseline = true}
	i, _ := memory_batch_load(&b, "note", path)
	memory_batch_mark_dirty(&b, i, "text", "edit", true)
	lt_edit_at_marker = path
	defer lt_edit_at_marker = ""
	ledger_write_fail_hook = proc() -> bool {return lt_read(lt_edit_at_marker) == "text"}
	_, err := memory_batch_commit(&b, "user", "edit")
	testing.expect(t, strings.contains(err, "injected") && !os.exists(path), err)
	ledger_reset(dir)
	testing.expect(t, !os.exists(ledger_file_path()) && !ledger_has_entry("memory:note"))
	r, _ := apply_ledger_check({id = "memory:note"})
	testing.expect(t, r.ok && strings.contains(r.data, `"out_of_band":[]`), r.data)
}

@(test)
ledger_legacy_reused_successor_and_rowless_eviction :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("legacy-proof")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	triple := lt_group(t, dir, "run", 3)
	path := ledger_file_path()
	d, ok, _ := ledger_parse(lt_v1(lt_read(path)), context.temp_allocator)
	testing.expect(t, ok)
	_, clean := ledger_undo_group(&d, triple[0])
	testing.expect_value(t, clean, "")
	// Row 7 could be a missing fourth member followed by a permanent removal reusing 7.
	d.next_change_id = 7
	append(&d.changes, Ledger_Change{entry_id = "gone", change_id = 7, action = .Reverted})
	_, bad := ledger_undo_group(&d, triple[0])
	testing.expect(t, bad != "")
	d.changes[6].action = .Recorded
	_, good := ledger_undo_group(&d, triple[0])
	testing.expect_value(t, good, "")

	removed := fmt.tprintf("%s/removed", dir)
	testing.expect(t, lt_write_file(removed, "original"))
	cid, saved, why := ledger_record_undoable_removal_internal("removed", .Prompt, removed, "user", "", "")
	testing.expect(t, saved, why)
	original := lt_v1(lt_read(path))
	for mode in 0 ..< 3 {
		prior, parsed, _ := ledger_parse(original, context.temp_allocator)
		testing.expect(t, parsed)
		clear(&prior.changes)
		for i in 0 ..< LEDGER_MAX_CHANGES {
			if i == 0 && mode == 2 do continue // first reaches capacity
			row := Ledger_Change{entry_id = "other", change_id = cid + 1 + u64(i), kind = .Prompt}
			if i == 0 && mode == 0 do row.change_id = cid - 1
			if i == 0 && mode == 1 do row.entry_id = "removed"
			append(&prior.changes, row)
		}
		prior.next_change_id = cid + LEDGER_MAX_CHANGES
		testing.expect(t, lt_write_file(path, ledger_serialize(&prior)))
		ledger_reset(dir)
		_, recorded, err := ledger_record_internal("other", .Prompt, triple[0].path, "user", "", "")
		testing.expect(t, recorded, err)
		ledger_reset(dir)
		r, _ := apply_ledger_undo({change_id = cid}, {kind = .UI})
		u, _ := apply_ledger_undo({since_ts = 1}, {kind = .UI})
		testing.expectf(t, !r.ok && u.ok && !os.exists(removed), "rowless denial %d survives restart", mode)
		if os.exists(removed) do os.remove(removed)
	}
}

@(test)
ledger_malformed_policy_store_refuses_rewrite_not_file_undo :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("policy-malformed")
	defer os.remove_all(dir)
	prev := home_root
	home_root = dir
	defer home_root = prev
	ledger_reset(dir)
	defer ledger_reset()
	for id in ([2]string{"target", "unrelated"}) {
		_, err := policy_set_internal(id, POLICY_KIND_ERROR_STREAK, true, 3, 3, "", "pi", "", "", "user")
		testing.expect(t, err == "", err)
	}
	path := runtime_policies_path()
	good := lt_read(path)
	offset := strings.index(good, `"id":"unrelated"`)
	for pair in ([][2]string{
		{`"threshold":3`, `"threshold":"3"`}, {`"threshold":3`, `"threshold":3.1`},
		{`"threshold":3`, `"threshold":0`}, {`"scope_harnesses":"pi"`, `"scope_harnesses":42`},
		{`"shadow_mode":false`, `"shadow_mode":0`}, {`"version":1`, `"version":2`},
		{`"id":"unrelated"`, `"id":"target"`},
	}) {
		start := pair[0] == `"version":1` ? 0 : offset
		tail, _ := strings.replace_all(good[start:], pair[0], pair[1], context.temp_allocator)
		bad := fmt.tprintf("%s%s", good[:start], tail)
		testing.expect(t, bad != good && lt_write_file(path, bad))
		active, _ := policy_active_apply({}, {kind = .UI})
		testing.expect(t, !active.ok || !strings.contains(active.data, "unrelated"))
		_, err := policy_set_internal("new", POLICY_KIND_ERROR_STREAK, true, 3, 3, "", "pi", "", "", "user")
		u, _ := apply_ledger_undo({id = "policy:target"}, {kind = .UI})
		testing.expect(t, err != "" && !u.ok && lt_read(path) == bad)
	}
	independent := lt_group(t, dir, "valid", 1)[0]
	bulk, _ := apply_ledger_undo({since_ts = 1}, {kind = .UI})
	testing.expect(t, bulk.ok && lt_read(independent.path) == "before")
	legacy, _ := strings.replace_all(good, `,"shadow_mode":false,"shadow_until_ts":0`, "", context.temp_allocator)
	testing.expect(t, lt_write_file(path, legacy))
	_, err := policy_set_internal("new", POLICY_KIND_ERROR_STREAK, true, 3, 3, "", "pi", "", "", "user")
	testing.expect(t, err == "" && strings.contains(lt_read(path), `"id":"unrelated"`), err)
}

@(test)
ledger_held_store_alias_blocks_logical_undo :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("store-alias")
	defer os.remove_all(dir)
	prev := home_root
	// Use a parent alias, like /tmp -> /private/tmp, not a symlink leaf.
	alias := fmt.tprintf("%s/alias", dir)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(dir, context.temp_allocator), strings.clone_to_cstring(alias, context.temp_allocator)) == .OK)
	home_root = fmt.tprintf("%s/data", alias)
	defer home_root = prev
	os.make_directory_all(home_root)
	ledger_reset(dir)
	defer ledger_reset()
	path := fmt.tprintf("%s/data/runtime-policies.json", dir)
	_, err := policy_set_internal("one", POLICY_KIND_ERROR_STREAK, true, 3, 3, "", "pi", "", "", "user")
	testing.expect(t, err == "", err)
	original := lt_read(path)
	for bytes in ([2]string{original, fmt.tprintf("%s\n", original)}) {
		testing.expect(t, lt_write_file(path, bytes))
		_, saved, why := ledger_record_internal("whole", .Prompt, path, "user", "", "")
		testing.expect(t, saved, why)
	}
	// Reproduce an interrupted whole-file owner predating the logical alias.
	body := lt_read(ledger_file_path())
	d, ok, _ := ledger_parse(body, context.temp_allocator)
	testing.expect(t, ok)
	for &g in d.groups do if g.members[0].entry.id == "whole" {
		g.phase, g.actor, g.completed = .Held, "user", 1
		for &e in d.entries do if e.id == "whole" do e.snapshot_path, e.prev_snapshot_path = "", ""
	}
	testing.expect(t, lt_write_file(path, original) && lt_write_file(ledger_file_path(), ledger_serialize(&d)))
	ledger_reset(dir)
	u, _ := apply_ledger_undo({id = "policy:one"}, {kind = .UI})
	testing.expect(t, !u.ok && lt_read(path) == original)
	owner, _ := apply_ledger_undo({id = "whole"}, {kind = .UI})
	testing.expect(t, owner.ok, owner.error)
}

@(test)
ledger_held_skill_rechecks_raw_and_cold_exports :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	env := ir_env_begin(t, "cold-skill")
	defer ir_env_end(&env)
	path := fmt.tprintf("%s/skills/recheck/SKILL.md", env.notes)
	raw := "---\nname: recheck\ndescription: example\nversion: 1\nstatus: active\ncreated_by: user\n---\n\n# Test\n"
	for bytes in ([2]string{raw, fmt.tprintf("%supdated", raw)}) {
		tk_write(path, bytes)
		_, ok, why := ledger_record_internal("skill:recheck", .Skill, path, "user", "", "")
		testing.expect(t, ok, why)
	}
	tk_write(fmt.tprintf("%s/skills/sibling/SKILL.md", env.notes), "---\nname: sibling\ndescription: example\nstatus: active\ncreated_by: user\n---\n\n# Test\n")
	_, err := skills_sync_harnesses()
	testing.expect(t, err == "", err)
	root := skills_harness_export_root()
	profile := fmt.tprintf("%s/test", agy_profiles_root())
	os.make_directory_all(profile)
	testing.expect(t, agy_sync_profile_plugin_link(profile))
	// A non-removable export stops the install, even with Restoring durable.
	blocked := fmt.tprintf("%s/pi-explicit/recheck", root)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(env.notes, context.temp_allocator), strings.clone_to_cstring(blocked, context.temp_allocator)) == .OK)
	stop, _ := apply_ledger_undo({id = "skill:recheck"}, {kind = .UI})
	testing.expect(t, !stop.ok && strings.contains(stop.error, "withdraw") && ledger_reserved("skill:recheck"))
	testing.expect_value(t, lt_read(path), fmt.tprintf("%supdated", raw))
	os.remove(blocked)
	lt_fail_at, lt_edit_at_marker = 2, path
	ledger_write_fail_hook = lt_edit_during_undo
	r, _ := apply_ledger_undo({id = "skill:recheck"}, {kind = .UI})
	testing.expect(t, !r.ok && ledger_reserved("skill:recheck"), "editor replacement at Held must not release")
	ledger_reset(env.data_root)
	project := fmt.tprintf("pi-projects/%s", skill_project_hash(skills_canonical_cwd(env.root)))
	mounts := []string{"pi", project, "agy-plugin/skills", "pi-explicit"}
	for mount in mounts do tk_write(fmt.tprintf("%s/%s/recheck/SKILL.md", root, mount), "stale")
	link := fmt.tprintf("%s/config/plugins/deckhand-skills", profile)
	profiles := make([dynamic]string, context.temp_allocator)
	testing.expect(t, len(skills_launch_dirs_for("pi", env.root, context.temp_allocator, &profiles)) == 1)
	testing.expect(t, !os.exists(fmt.tprintf("%s/agy-plugin/skills/recheck/SKILL.md", root)), "Pi must withdraw held ACP skills before standalone agy starts")
	testing.expect(t, !memory_is_symlink_path(link), "Pi unmounts previously linked managed ACP profiles")
	testing.expect(t, agy_sync_profile_plugin_link(profile))
	for mount in mounts do testing.expect(t, !os.exists(fmt.tprintf("%s/%s/recheck/SKILL.md", root, mount)), mount)
	good := lt_read(ledger_file_path())
	manifest := skills_asset_manifests_path()
	trust := `{"missing":{"manifest_sha256":"abc","file_count":1,"updated_ts":1}}`
	tk_write(manifest, trust)
	tk_write(ledger_file_path(), "broken")
	ledger_reset(env.data_root)
	// A stale link behind a symlinked config must stop Pi, not be
	// followed for cleanup. Other managed profiles still lose their links.
	unsafe_profile := fmt.tprintf("%s/unsafe", agy_profiles_root())
	os.make_directory_all(unsafe_profile)
	outside := fmt.tprintf("%s/foreign", env.root)
	os.make_directory_all(fmt.tprintf("%s/plugins", outside))
	foreign_link := fmt.tprintf("%s/plugins/deckhand-skills", outside)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(outside, context.temp_allocator), strings.clone_to_cstring(fmt.tprintf("%s/config", unsafe_profile), context.temp_allocator)) == .OK)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(root, context.temp_allocator), strings.clone_to_cstring(foreign_link, context.temp_allocator)) == .OK)
	launch_blocked := false
	clear(&profiles)
	_ = skills_launch_dirs_for("pi", env.root, context.temp_allocator, &profiles, &launch_blocked)
	testing.expect(t, launch_blocked && memory_is_symlink_path(foreign_link) && !memory_is_symlink_path(link))
	os.remove(fmt.tprintf("%s/config", unsafe_profile))
	launch_blocked = false
	testing.expect(t, len(skills_launch_dirs_for("pi", env.root, context.temp_allocator, &profiles, &launch_blocked)) == 0 && len(profiles) == 0 && !launch_blocked)
	testing.expect(t, !memory_is_symlink_path(link), "Pi must not leave the old ACP mount live without ledger authority")
	testing.expect(t, !agy_sync_profile_plugin_link(profile))
	_, sync_err := skills_sync_harnesses()
	testing.expect(t, sync_err != "" && os.exists(fmt.tprintf("%s/pi/sibling/SKILL.md", root)))
	testing.expect(t, lt_read(manifest) == trust && !memory_is_symlink_path(fmt.tprintf("%s/config/plugins/deckhand-skills", profile)))
	tk_write(ledger_file_path(), good)
	tk_write(path, raw)
	u, _ := apply_ledger_undo({id = "skill:recheck"}, {kind = .UI})
	testing.expect(t, u.ok && os.exists(fmt.tprintf("%s/pi/recheck/SKILL.md", root)), u.error)
}

// Four actions, every length-three trace, real policy writes, restart and
// publication failures. The reference has only a step count per logical key,
// a readability bit and a FIFO head; it does not inspect the private register.
@(test)
ledger_small_scope_recovery :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("small-scope")
	defer os.remove_all(dir)
	prev := home_root
	home_root = dir
	defer home_root = prev
	ledger_reset(dir)
	defer ledger_reset()
	ids := [2]string{"policy:a", "policy:b"}
	for id in ids {
		_, err := policy_set_internal(id[7:], POLICY_KIND_ERROR_STREAK, true, 3, 3, "", "pi", "", "", "user")
		if !testing.expect(t, err == "", err) do return
	}
	alias := fmt.tprintf("%s/alias", dir)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(dir, context.temp_allocator), strings.clone_to_cstring(alias, context.temp_allocator)) == .OK)
	whole := fmt.tprintf("%s/runtime-policies.json", alias)
	path := ledger_file_path()
	store := lt_read(whole)
	d, ok, _ := ledger_parse(lt_v1(lt_read(path)), context.temp_allocator)
	if !testing.expect(t, ok) do return
	for len(d.changes) < LEDGER_MAX_CHANGES {
		d.next_change_id += 1
		append(&d.changes, Ledger_Change{entry_id = "gone", change_id = d.next_change_id, kind = .Prompt})
	}
	seed := ledger_serialize(&d)
	backups := make(map[string]string, context.temp_allocator)
	for e in d.entries {
		for name in ([2]string{e.snapshot_path, e.prev_snapshot_path}) {
			file := fmt.tprintf("%s/%s/%s", dir, LEDGER_BACKUPS_DIR, name)
			backups[file] = lt_read(file)
		}
	}
	Witness :: enum {Restoring, Held, Released, Both, Eviction, Alias, Offline, Recovered}
	sometimes: bit_set[Witness]
	for trace in 0 ..< 64 {
		arena: virtual.Arena
		_ = virtual.arena_init_growing(&arena)
		defer virtual.arena_destroy(&arena)
		context.temp_allocator = virtual.arena_allocator(&arena)
		testing.expect(t, lt_write_file(path, seed) && lt_write_file(whole, store))
		for file, body in backups do testing.expect(t, lt_write_file(file, body))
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
					testing.expect(t, lt_write_file(path, "broken"))
					ledger_reset(dir)
				} else {
					testing.expect(t, lt_write_file(path, saved)) // retry without reset
					saved = ""
					if step[0] + step[1] > 0 do sometimes += {.Recovered}
				}
			}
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

@(test)
ledger_explicit_skill_projection_and_identity :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	env := ir_env_begin(t, "profile-only")
	defer ir_env_end(&env)
	root := skills_harness_export_root()
	project := skills_canonical_cwd(env.root)
	for slug in ([]string{"named", "local", "archived", "other"}) {
		status := slug == "archived" ? "archived" : "draft"
		scope := slug == "local" ? fmt.tprintf("scope_projects: %s\n", project) : (slug == "other" ? "scope_harnesses: claude\n" : "")
		tk_write(skill_file_path(slug), fmt.tprintf("---\nname: %s\ndescription: test\nstatus: %s\ncreated_by: agent\n%s---\n\n# Test\n", slug, status, scope))
	}
	tk_write(skill_file_path("broken"), "# No frontmatter")
	profiles := make([dynamic]string, context.temp_allocator)
	child := fmt.tprintf("%s/child", project)
	os.make_directory_all(child)
	auto := skills_launch_dirs_for("pi", child, context.temp_allocator, &profiles)
	testing.expect_value(t, len(auto), 0)
	testing.expect(t, os.exists(fmt.tprintf("%s/pi-explicit/named/SKILL.md", root)))
	for slug in ([]string{"local", "archived", "other", "broken"}) do testing.expect(t, !os.exists(fmt.tprintf("%s/pi-explicit/%s/SKILL.md", root, slug)), slug)
	matching := false
	for dir in profiles do if os.exists(fmt.tprintf("%s/local/SKILL.md", dir)) do matching = true
	testing.expect(t, matching)
	// The same running tab retains both scoped paths across either transition.
	for status in ([2]string{"active", "draft"}) {
		tk_write(skill_file_path("local"), fmt.tprintf("---\nname: local\ndescription: test\nstatus: %s\ncreated_by: agent\nscope_projects: %s\n---\n\n# Test\n", status, project))
		skills_snapshot_reset_for_test()
		_, err := skills_sync_harnesses()
		testing.expect(t, err == "", err)
		matching = false
		for dir in profiles do if os.exists(fmt.tprintf("%s/local/SKILL.md", dir)) do matching = true
		testing.expectf(t, matching, "profile retains %s selection", status)
		testing.expect_value(t, len(skills_launch_dirs_for("pi", project)), status == "active" ? 1 : 0)
	}
	// A generic record cannot change managed stats merely by naming the ID and kind.
	stats := `{"named":{"usage_count":42,"graduated_version":2,"last_version":2}}`
	tk_write(skills_stats_path(), stats)
	file := fmt.tprintf("%s/unrelated.md", env.root)
	for body in ([2]string{"before", "after"}) {
		tk_write(file, body)
		_, saved, why := ledger_record_internal("skill:named", .Skill, file, "user", "", "")
		testing.expect(t, saved, why)
	}
	r, _ := apply_ledger_undo({id = "skill:named"}, {kind = .UI})
	testing.expect(t, r.ok && lt_read(file) == "before" && lt_read(skills_stats_path()) == stats, r.error)
}

@(test)
ledger_destination_alias_reservations :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("alias-reservation")
	defer os.remove_all(dir)
	lower := fmt.tprintf("%s/agents.md", dir)
	upper := fmt.tprintf("%s/AGENTS.md", dir)
	d := Ledger_Data{groups = make([dynamic]Ledger_Group, context.temp_allocator)}
	append(&d.groups, Ledger_Group{phase = .Restoring, members = []Ledger_Member{{entry = {id = "held", path = lower}}}})
	testing.expect(t, ledger_write_refusal(&d, "parent", fmt.tprintf("%s/", dir)) != "")
	testing.expect(t, ledger_write_refusal(&d, "sibling", fmt.tprintf("%s/agents.md.bak", dir)) == "")
	when ODIN_OS == .Darwin {
		testing.expect(t, ledger_write_refusal(&d, "missing", upper) != "")
		testing.expect(t, lt_write_file(lower, "held"))
		d.groups[0].phase = .Held
		d.groups[0].members[0].entry.path = upper
		testing.expect(t, ledger_write_refusal(&d, "existing", lower) != "")
	}
}

@(test)
ledger_duplicate_handles_stay_denied :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	for evict in ([2]bool{false, true}) {
		dir := lt_tmp_dir("duplicate-handles")
		defer os.remove_all(dir)
		ledger_reset(dir)
		defer ledger_reset()
		for id in ([2]string{"a", "b"}) {
			file := fmt.tprintf("%s/%s", dir, id)
			testing.expect(t, lt_write_file(file, "original"))
			_, ok, err := ledger_record_undoable_removal_internal(id, .Prompt, file, "user", "", "")
			testing.expect(t, ok, err)
		}
		path := ledger_file_path()
		d, parsed, _ := ledger_parse(lt_v1(lt_read(path)), context.temp_allocator)
		if !testing.expect(t, parsed) do return
		d.entries[0].change_id = d.entries[1].change_id
		clear(&d.changes)
		if evict do append(&d.changes, Ledger_Change{entry_id = "a", change_id = d.next_change_id, kind = .Prompt, undoable = true})
		for len(d.changes) < LEDGER_MAX_CHANGES {
			d.next_change_id += 1
			append(&d.changes, Ledger_Change{entry_id = "gone", change_id = d.next_change_id, kind = .Prompt})
		}
		testing.expect(t, lt_write_file(path, ledger_serialize(&d)))
		ledger_reset(dir)
		before, _ := apply_ledger_undo({id = "b"}, {kind = .UI})
		testing.expect(t, !before.ok)
		for id in ([]string{"other", "a"}) {
			if !evict && id == "other" do continue
			file := fmt.tprintf("%s/%s", dir, id)
			testing.expect(t, lt_write_file(file, "new"))
			_, saved, why := ledger_record_internal(id, .Prompt, file, "user", "", "")
			testing.expect(t, saved, why)
			ledger_reset(dir)
		}
		after, _ := apply_ledger_undo({id = "b"}, {kind = .UI})
		testing.expectf(t, !after.ok && !os.exists(fmt.tprintf("%s/b", dir)), "supersession cannot erase duplicate-handle denial (evict=%v)", evict)
	}
}

@(test)
ledger_legacy_successor_survives_mutation :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	for duplicate in ([2]bool{false, true}) {
		dir := lt_tmp_dir("successor")
		defer os.remove_all(dir)
		ledger_reset(dir)
		defer ledger_reset()
		x := lt_group(t, dir, "other", 1)[0]
		group := lt_group(t, dir, "legacy", 3)
		if duplicate {
			_, saved, why := ledger_record_internal(x.id, .Prompt, x.path, "user", "", "")
			if !testing.expect(t, saved, why) do return
		} else {
			u, _ := apply_ledger_undo({id = x.id}, {kind = .UI})
			if !testing.expect(t, u.ok, u.error) do return
		}
		path := ledger_file_path()
		d, parsed, _ := ledger_parse(lt_v1(lt_read(path)), context.temp_allocator)
		if !testing.expect(t, parsed) do return
		if duplicate {
			d.changes[0].change_id = d.next_change_id // out-of-order claim on the successor
			for len(d.changes) < LEDGER_MAX_CHANGES {
				d.next_change_id += 1
				append(&d.changes, Ledger_Change{entry_id = "gone", change_id = d.next_change_id, kind = .Prompt})
			}
		}
		_, proof := ledger_undo_group(&d, group[0])
		testing.expect(t, (proof != "") == duplicate)
		testing.expect(t, lt_write_file(path, ledger_serialize(&d)))
		ledger_reset(dir)
		id := duplicate ? "new" : x.id
		file := fmt.tprintf("%s/%s", dir, id)
		testing.expect(t, lt_write_file(file, "later"))
		_, ok, err := ledger_record_internal(id, .Prompt, file, "user", "", "")
		testing.expect(t, ok, err)
		ledger_reset(dir)
		r, _ := apply_ledger_undo({id = group[0].id}, {kind = .UI})
		testing.expectf(t, r.ok != duplicate, "original successor proof must survive mutation (duplicate=%v): %s", duplicate, r.error)
		for e in group do testing.expect_value(t, lt_read(e.path), duplicate ? "after" : "before")
	}
}

@(test)
ledger_policy_root_alias_restart :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("policy-root")
	defer os.remove_all(dir)
	prev := home_root
	defer home_root = prev
	alias := fmt.tprintf("%s/alias", dir)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(dir, context.temp_allocator), strings.clone_to_cstring(alias, context.temp_allocator)) == .OK)
	home_root = fmt.tprintf("%s/data", alias)
	os.make_directory_all(home_root)
	ledger_reset(dir)
	defer ledger_reset()
	for threshold in ([2]int{3, 4}) {
		_, err := policy_set_internal("one", POLICY_KIND_ERROR_STREAK, true, threshold, 3, "", "pi", "", "", "user")
		testing.expect(t, err == "", err)
	}
	home_root = fs_real(home_root)
	ledger_reset(dir)
	before := lt_read(ledger_file_path())
	check, _ := apply_ledger_check({id = "policy:one"})
	testing.expect(t, check.ok && lt_read(ledger_file_path()) == before, "policy-domain check after root alias changed")
	u, _ := apply_ledger_undo({id = "policy:one"}, {kind = .UI})
	testing.expect(t, u.ok && strings.contains(lt_read(runtime_policies_path()), `"threshold":3`), u.error)
}

@(test)
ledger_recall_undo_preserves_editor_bytes :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	env := ir_env_begin(t, "recall-oob")
	defer ir_env_end(&env)
	ui := Caller{kind = .UI}
	first := run_command(Memory_Write{op = "add", target = "recall", kind = "fact", text = "Original editor convention"}, ui)
	if !testing.expect(t, first.ok, first.error) do return
	path := fmt.tprintf("%s/memory/recall/fact.md", env.notes)
	external, _ := strings.replace_all(lt_read(path), "Original editor convention", "Outside editor convention", context.temp_allocator)
	testing.expect(t, strings.contains(external, "Outside editor convention") && lt_write_file(path, external))
	second := run_command(Memory_Write{op = "add", target = "recall", kind = "fact", text = "Another independent note"}, ui)
	if !testing.expect(t, second.ok && lt_read(path) != external, second.error) do return
	u := run_command(Ledger_Undo{id = "memory:recall/fact.md"}, ui)
	testing.expect(t, u.ok && lt_read(path) == external, u.error)
}

@(test)
ledger_skill_verify_waits_for_authority :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	env := ir_env_begin(t, "verify-hold")
	defer ir_env_end(&env)
	_, initialized := git_run(env.proj_dir, "init", "-q")
	if !testing.expect(t, initialized) do return
	path := skill_file_path("pending")
	raw := "---\nname: pending\ndescription: test\nstatus: active\n---\n\n# Check\n"
	for bytes in ([2]string{raw, fmt.tprintf("%schanged", raw)}) {
		tk_write(path, bytes)
		_, ok, why := ledger_record_internal("skill:pending", .Skill, path, "user", "", "")
		testing.expect(t, ok, why)
	}
	cmd := Skill_Verify{name = "pending", project_root = env.proj_dir, confirm_digest = skill_verify_checks_digest(raw, fs_real(env.proj_dir))}
	for phase in ([]Ledger_Phase{.Restoring, .Held, .Released}) {
		lt_fail_at = phase == .Restoring ? 2 : (phase == .Held ? 3 : 0)
		ledger_write_fail_hook = lt_fail_write
		u, _ := apply_ledger_undo({id = "skill:pending"}, {kind = .UI})
		ledger_write_fail_hook = nil
		if !testing.expect(t, u.ok == (phase == .Released) && lt_read(path) == raw, u.error) do return
		ledger_reset(env.data_root)
		for run in ([2]bool{false, true}) {
			cmd.run_checks = run
			r, _ := skill_verify_apply(cmd, {kind = .UI})
			testing.expectf(t, r.ok == (phase == .Released), "phase=%v run=%v: %s", phase, run, r.error)
		}
	}
	tk_write(ledger_file_path(), "invalid")
	ledger_reset(env.data_root)
	for run in ([2]bool{false, true}) {
		cmd.run_checks = run
		r, _ := skill_verify_apply(cmd, {kind = .UI})
		testing.expect(t, !r.ok)
	}
}

@(test)
ledger_clean_check_does_not_seal_history :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("clean-check")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	x := lt_group(t, dir, "other", 1)[0]
	group := lt_group(t, dir, "legacy", 3)
	u, _ := apply_ledger_undo({id = x.id}, {kind = .UI})
	if !testing.expect(t, u.ok, u.error) do return
	path := ledger_file_path()
	legacy := lt_v1(lt_read(path))
	for full in ([2]bool{false, true}) {
		d, parsed, _ := ledger_parse(legacy, context.temp_allocator)
		if !testing.expect(t, parsed) do return
		if full {
			// There is no room for a speculative triple in the private register.
			members := make([]Ledger_Member, LEDGER_MAX_ENTRIES - 2, context.temp_allocator)
			for &m in members {
				d.next_change_id += 1
				m.entry.change_id = d.next_change_id
			}
			d.groups = make([dynamic]Ledger_Group, context.temp_allocator)
			append(&d.groups, Ledger_Group{phase = .Denied, identity = x.hash, members = members})
		} else {
			d.entries[1].change_id = d.entries[2].change_id // contradictory v1 claims
		}
		body := ledger_serialize(&d)
		testing.expect(t, lt_write_file(path, body))
		ledger_reset(dir)
		before, err := ledger_begin_admission()
		ledger_end_admission()
		if !testing.expect(t, err == "", err) do return
		check, _ := apply_ledger_check({id = group[0].id})
		testing.expect(t, check.ok && strings.contains(check.data, `"clean":1`) && lt_read(path) == body)
		// Admission reads the live store, not a cold reload of the unchanged disk file.
		after, why := ledger_begin_admission()
		ledger_end_admission()
		testing.expectf(t, why == "" && ledger_serialize(&after) == ledger_serialize(&before), "clean check changed admission (full=%v): %s", full, why)
	}
}

@(test)
ledger_legacy_tail_survives_drop_and_clean_recovery :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	for drop in ([2]bool{true, false}) {
		dir := lt_tmp_dir("tail")
		defer os.remove_all(dir)
		ledger_reset(dir)
		defer ledger_reset()
		x := lt_group(t, dir, "other", 1)[0]
		if !drop {
			testing.expect(t, lt_write_file(x.path, "external"))
			check, _ := apply_ledger_check({id = x.id})
			testing.expect(t, check.ok && strings.contains(check.data, `"clean":0`))
		}
		group := lt_group(t, dir, "legacy", 3)
		path := ledger_file_path()
		testing.expect(t, lt_write_file(path, lt_v1(lt_read(path))))
		ledger_reset(dir)
		if drop {
			d, err := ledger_begin_admission()
			defer ledger_end_admission()
			if !testing.expect(t, err == "", err) do return
			plan, why := ledger_plan_drop(&d, x.id, x.kind, x.path, "remove", "drop")
			if !testing.expect(t, why == "" && plan.change.change_id != 0, why) do return
			uncertain := false
			testing.expect_value(t, ledger_publish_drop(plan, &uncertain), "")
			testing.expect(t, lt_read(path) == ledger_serialize(&d), "plan and publication agree")
		} else {
			testing.expect(t, lt_write_file(x.path, "after"))
			check, _ := apply_ledger_check({id = x.id})
			testing.expect(t, check.ok && strings.contains(check.data, `"clean":1`))
		}
		ledger_reset(dir)
		u, _ := apply_ledger_undo({id = group[0].id}, {kind = .UI})
		testing.expectf(t, u.ok, "lost high-water proof (drop=%v): %s", drop, u.error)
		for e in group do testing.expect_value(t, lt_read(e.path), "before")
	}
}

@(test)
ledger_legacy_pair_witness_duplicate_eviction :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("peer-witness")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()
	group := lt_group(t, dir, "legacy", 3)
	_ = lt_group(t, dir, "pair", 2)
	path := ledger_file_path()
	d, ok, _ := ledger_parse(lt_v1(lt_read(path)), context.temp_allocator)
	if !testing.expect(t, ok) do return
	// The immediate successor is a pair. An earlier claim on its peer,
	// not on the successor itself, contradicts the end of the triple.
	peer := d.changes[6].linked_change_id
	if !testing.expect(t, peer == d.changes[7].change_id) do return
	d.changes[0] = Ledger_Change{entry_id = "gone", change_id = peer, kind = .Prompt}
	for len(d.changes) < LEDGER_MAX_CHANGES {
		d.next_change_id += 1
		append(&d.changes, Ledger_Change{entry_id = "gone", change_id = d.next_change_id, kind = .Prompt})
	}
	_, proof := ledger_undo_group(&d, group[0])
	testing.expect(t, proof != "")
	testing.expect(t, lt_write_file(path, ledger_serialize(&d)))
	ledger_reset(dir)
	file := fmt.tprintf("%s/new", dir)
	testing.expect(t, lt_write_file(file, "new"))
	_, saved, why := ledger_record_internal("new", .Prompt, file, "user", "", "")
	if !testing.expect(t, saved, why) do return
	ledger_reset(dir)
	for e in group {
		u, _ := apply_ledger_undo({id = e.id}, {kind = .UI})
		testing.expect(t, !u.ok && strings.contains(u.error, "conflicting prior history"), u.error)
		testing.expect_value(t, lt_read(e.path), "after")
	}
}
