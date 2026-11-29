package core

import "base:runtime"
import "core:crypto"
import "core:encoding/json"
import "core:fmt"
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
ledger_mac_roundtrip_and_tamper_detection :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("mac")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()

	key: [MACFILE_KEY_LEN]u8
	crypto.rand_bytes(key[:])
	_, _ = ledger_set_key(key[:])

	target := fmt.tprintf("%s/note.md", dir)
	testing.expect(t, lt_write_file(target, "hello ledger v1\n"), "write target")

	e1, ok1, err1 := ledger_record_internal("memory:note.md", .Memory, target, "atlas", "initial note", "added note", allocator = context.temp_allocator)
	testing.expectf(t, ok1, "record v1: %s", err1)
	testing.expect_value(t, len(e1.hash), 64)
	testing.expect_value(t, e1.status, Ledger_Status.Active)
	testing.expect_value(t, e1.prev_hash, "")
	testing.expect(t, e1.snapshot_path != "", "v1 snapshot created")

	// Backup file has 0600 permissions
	bst: posix.stat_t
	testing.expect(t, posix.lstat(strings.clone_to_cstring(e1.snapshot_path, context.temp_allocator), &bst) == .OK, "backup exists")
	testing.expect(t, posix.S_ISREG(bst.st_mode), "backup is regular file")
	testing.expect_value(t, bst.st_mode & (posix.S_IRWXG | posix.S_IRWXO), posix.mode_t{})

	// Update target -> prev_hash & prev_snapshot_path chain preserved, old backup kept (archive-never-delete)
	testing.expect(t, lt_write_file(target, "hello ledger v2\n"), "write target v2")
	e2, ok2, err2 := ledger_record_internal("memory:note.md", .Memory, target, "user", "updated", "v1 -> v2", allocator = context.temp_allocator)
	testing.expectf(t, ok2, "record v2: %s", err2)
	testing.expect(t, e2.hash != e1.hash, "hash updated")
	testing.expect_value(t, e2.prev_hash, e1.hash)
	testing.expect_value(t, e2.prev_snapshot_path, e1.snapshot_path)
	testing.expect(t, os.exists(e1.snapshot_path), "old backup preserved")
	testing.expect(t, os.exists(e2.snapshot_path), "new backup created")

	// Reload with same key -> succeeds
	ledger_reset(dir)
	loaded, why := ledger_set_key(key[:])
	testing.expectf(t, loaded, "reload with same key: %s", why)

	r := run_command(Ledger_List{}, {kind = .UI})
	testing.expect(t, r.ok, "ledger_list after reload")
	testing.expect(t, strings.contains(r.data, `"rejected":false`), "not rejected")
	testing.expect(t, strings.contains(r.data, e2.hash), "reloaded hash present")
	testing.expect(t, strings.contains(r.data, `"undoable":true`), "v2 change marked undoable")
	testing.expect(t, strings.contains(r.data, `"prev_snapshot_path"`), "local UI sees prev_snapshot_path")

	// Non-local caller (.Control) does not receive internal prev_snapshot_path
	rc := run_command(Ledger_List{}, {kind = .Control})
	testing.expect(t, rc.ok, "control may call ledger_list")
	testing.expect(t, !strings.contains(rc.data, `"prev_snapshot_path"`), "control does not see prev_snapshot_path")

	// Wrong key -> rejected (fail closed)
	wrong_key := key
	wrong_key[0] ~= 0xFF
	ledger_reset(dir)
	loaded, why = ledger_set_key(wrong_key[:])
	testing.expect(t, !loaded, "wrong key rejected")
	testing.expect_value(t, why, "bad MAC")

	// Tamper 1 byte of ledger.json -> fail closed: ledger_check errors, ledger_list reports rejected=true,
	// AND ledger_record REFUSES to overwrite the tampered file on disk!
	lpath := fmt.tprintf("%s/%s", dir, LEDGER_FILE)
	raw, rerr := os.read_entire_file(lpath, context.temp_allocator)
	testing.expect(t, rerr == nil, "read ledger.json")
	tampered, _ := strings.replace(string(raw), "updated", "hacked!", 1, context.temp_allocator)
	testing.expect(t, lt_write_file(lpath, tampered), "write tampered")
	ledger_reset(dir)
	loaded, why = ledger_set_key(key[:])
	testing.expect(t, !loaded, "tampered body rejected")
	testing.expect_value(t, why, "bad MAC")

	chk_rej := run_command(Ledger_Check{}, {kind = .Control})
	testing.expect(t, !chk_rej.ok, "ledger_check fails closed on rejected ledger")
	testing.expect(t, strings.contains(chk_rej.error, "ledger rejected"), chk_rej.error)

	lst_rej := run_command(Ledger_List{}, {kind = .UI})
	testing.expect(t, lst_rej.ok, "ledger_list reports rejected state")
	testing.expect(t, strings.contains(lst_rej.data, `"rejected":true`), lst_rej.data)
	testing.expect(t, strings.contains(lst_rej.data, `"reject_reason":"bad MAC"`), lst_rej.data)

	rec_rej := run_command(Ledger_Record{id = "memory:overwrite", kind = .Memory, path = target}, {kind = .UI})
	testing.expect(t, !rec_rej.ok, "ledger_record refuses to overwrite rejected ledger")
	testing.expect(t, strings.contains(rec_rej.error, "refusing to overwrite"), rec_rej.error)
	after_raw, _ := os.read_entire_file(lpath, context.temp_allocator)
	testing.expect_value(t, string(after_raw), tampered)

	// Swapped kind ("tokens" instead of "ledger") -> rejected
	tok_ok, _ := macfile_write(lpath, "tokens", `{"v":1,"next_change_id":0,"entries":[],"changes":[]}`, key[:])
	testing.expect(t, tok_ok, "write tokens-kind macfile")
	ledger_reset(dir)
	loaded, why = ledger_set_key(key[:])
	testing.expect(t, !loaded, "wrong kind rejected")
	testing.expect(t, strings.contains(why, "tokens"), why)

	// Symlinked ledger.json -> refused on both read and write
	real_target := fmt.tprintf("%s/real.json", dir)
	testing.expect(t, lt_write_file(real_target, "dummy"), "write real target")
	os.remove(lpath)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(real_target, context.temp_allocator), strings.clone_to_cstring(lpath, context.temp_allocator)) == .OK, "create symlink")
	ledger_reset(dir)
	loaded, _ = ledger_set_key(key[:])
	testing.expect(t, !loaded, "symlinked ledger.json refused on read")
	_, ok_sym, _ := ledger_record_internal("memory:sym", .Memory, target, "user", "test", "", allocator = context.temp_allocator)
	testing.expect(t, !ok_sym, "symlinked ledger.json refused on write")
	os.remove(lpath)

	// FIFO at ledger.json -> refused (never blocks)
	testing.expect(t, posix.mkfifo(strings.clone_to_cstring(lpath, context.temp_allocator), {.IRUSR, .IWUSR}) == .OK, "create fifo")
	ledger_reset(dir)
	loaded, _ = ledger_set_key(key[:])
	testing.expect(t, !loaded, "FIFO ledger.json refused on read")
	_, ok_fifo, _ := ledger_record_internal("memory:fifo", .Memory, target, "user", "test", "", allocator = context.temp_allocator)
	testing.expect(t, !ok_fifo, "FIFO ledger.json refused on write")
}

@(test)
ledger_domain_separation_and_tree_hash_safety :: proc(t: ^testing.T) {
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

	// Two directories with identical files created in opposite order + different .git contents
	d1 := fmt.tprintf("%s/mod1", dir)
	d2 := fmt.tprintf("%s/mod2", dir)
	_ = os.make_directory_all(fmt.tprintf("%s/sub", d1), {.Read_User, .Write_User, .Execute_User})
	_ = os.make_directory_all(fmt.tprintf("%s/.git", d1), {.Read_User, .Write_User, .Execute_User})
	_ = os.make_directory_all(fmt.tprintf("%s/sub", d2), {.Read_User, .Write_User, .Execute_User})
	_ = os.make_directory_all(fmt.tprintf("%s/.git", d2), {.Read_User, .Write_User, .Execute_User})

	testing.expect(t, lt_write_file(fmt.tprintf("%s/a.lua", d1), "return 1\n"))
	testing.expect(t, lt_write_file(fmt.tprintf("%s/sub/b.lua", d1), "return 2\n"))
	testing.expect(t, lt_write_file(fmt.tprintf("%s/.git/HEAD", d1), "ref: refs/heads/main\n"))

	testing.expect(t, lt_write_file(fmt.tprintf("%s/sub/b.lua", d2), "return 2\n"))
	testing.expect(t, lt_write_file(fmt.tprintf("%s/a.lua", d2), "return 1\n"))
	testing.expect(t, lt_write_file(fmt.tprintf("%s/.git/HEAD", d2), "ref: refs/heads/other\n"))

	h1, is_dir1, ok1, why1 := ledger_hash_path(d1, context.temp_allocator)
	h2, is_dir2, ok2, why2 := ledger_hash_path(d2, context.temp_allocator)
	testing.expectf(t, ok1 && is_dir1, "hash d1: %s", why1)
	testing.expectf(t, ok2 && is_dir2, "hash d2: %s", why2)
	testing.expect_value(t, h1, h2)

	// Recording a directory stores an actual restorable binary backup bundle (.dirbak)
	ledger_reset(dir)
	defer ledger_reset()
	ed, okd_rec, errd := ledger_record_internal("mod:demo", .Mod, d1, "user", "install mod", "", allocator = context.temp_allocator)
	testing.expectf(t, okd_rec, "record dir: %s", errd)
	testing.expect(t, strings.has_suffix(ed.snapshot_path, ".dirbak"), ed.snapshot_path)
	bak_bytes, berr := os.read_entire_file(ed.snapshot_path, context.temp_allocator)
	testing.expect(t, berr == nil && strings.has_prefix(string(bak_bytes), LEDGER_DIRBAK_MAGIC), "dirbak magic present")
	testing.expect(t, strings.contains(string(bak_bytes), "return 2\n"), "dirbak contains nested file bytes")

	// Single-byte change in nested file changes tree hash
	testing.expect(t, lt_write_file(fmt.tprintf("%s/sub/b.lua", d2), "return 3\n"))
	h3, _, ok3, _ := ledger_hash_path(d2, context.temp_allocator)
	testing.expect(t, ok3, "hash d2 after edit")
	testing.expect(t, h3 != h1, "single-byte change detected in nested file")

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
}

@(test)
ledger_out_of_band_dedup_reconcile_and_redaction :: proc(t: ^testing.T) {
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

	// Clean check
	chk1 := run_command(Ledger_Check{}, {kind = .Control})
	testing.expectf(t, chk1.ok, "clean check: %s", chk1.error)
	testing.expect(t, strings.contains(chk1.data, `"ok":true`), chk1.data)

	// Modify f1 and delete f2 out of band
	testing.expect(t, lt_write_file(f1, "# skill tampered externally\n"))
	os.remove(f2)

	// Run ledger_check 5x on unchanged OOB state -> only 1 OOB change entry per item!
	for _ in 0 ..< 5 {
		chk := run_command(Ledger_Check{}, {kind = .Control})
		testing.expectf(t, chk.ok, "oob check: %s", chk.error)
		testing.expect(t, strings.contains(chk.data, `"ok":false`), chk.data)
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
	testing.expect_value(t, oob_count, 2) // exactly 1 for f1, 1 for f2 despite 5 checks!

	// Restore f1 to exact original contents -> ledger_check reconciles status back to "active"!
	testing.expect(t, lt_write_file(f1, orig1))
	chk_rec := run_command(Ledger_Check{id = "skill:demo"}, {kind = .Control})
	testing.expectf(t, chk_rec.ok, "reconcile check: %s", chk_rec.error)
	testing.expect(t, strings.contains(chk_rec.data, `"ok":true`), chk_rec.data)

	lst2 := run_command(Ledger_List{kind = "skill"}, {kind = .UI})
	testing.expect(t, lst2.ok && strings.contains(lst2.data, `"status":"active"`), lst2.data)
}

@(test)
ledger_macfile_max_cap_and_rollback :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := lt_tmp_dir("cap")
	defer os.remove_all(dir)
	ledger_reset(dir)
	defer ledger_reset()

	saved_max := macfile_max
	defer macfile_max = saved_max

	f := fmt.tprintf("%s/cap.md", dir)
	testing.expect(t, lt_write_file(f, "v1\n"))

	// Record several updates with normal cap
	for i in 0 ..< 5 {
		testing.expect(t, lt_write_file(f, fmt.tprintf("v%d\n", i)))
		_, ok, why := ledger_record_internal("memory:cap", .Memory, f, "user", "update", strings.repeat("x", 400, context.temp_allocator), allocator = context.temp_allocator)
		testing.expectf(t, ok, "record %d: %s", i, why)
	}

	// Lower macfile_max so oldest changes must be trimmed to fit, and verify ledger stays readable
	macfile_max = 1200
	testing.expect(t, lt_write_file(f, "v_trim\n"))
	_, ok_trim, why_trim := ledger_record_internal("memory:cap", .Memory, f, "user", "trim", "short", allocator = context.temp_allocator)
	testing.expectf(t, ok_trim, "trimmed save should succeed: %s", why_trim)

	// Lower macfile_max below minimum entry size -> save fails cleanly and rolls back in-memory state
	macfile_max = 64
	f2 := fmt.tprintf("%s/cap2.md", dir)
	testing.expect(t, lt_write_file(f2, "cannot fit\n"))
	_, ok_fail, why_fail := ledger_record_internal("memory:cap2", .Memory, f2, "user", "too small", "", allocator = context.temp_allocator)
	testing.expect(t, !ok_fail, "oversized ledger must fail before macfile_write")
	testing.expect(t, strings.contains(why_fail, "size cap"), why_fail)

	// Restore cap and verify memory:cap2 was rolled back (not present in ledger_list)
	macfile_max = saved_max
	lst := run_command(Ledger_List{}, {kind = .UI})
	testing.expect(t, lst.ok && !strings.contains(lst.data, "memory:cap2"), "failed record rolled back from memory")
	testing.expect(t, strings.contains(lst.data, "memory:cap"), "prior entry intact")
}

@(test)
ledger_parse_temp_allocator_error_cleanup :: proc(t: ^testing.T) {
	// Partially valid entry followed by malformed second entry using temp_allocator: must not crash or bad-free
	bad := `{"v":1,"next_change_id":1,"entries":[{"id":"mod:ok","kind":"mod","path":"/tmp/a","hash":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","status":"active","who":"user","why":"ok","diff_summary":"","prev_hash":"","prev_snapshot_path":"","ts":1,"change_id":1},{"id":"mod:bad","kind":"bogus"}],"changes":[]}`
	_, ok, _ := ledger_parse(bad, context.temp_allocator)
	testing.expect(t, !ok, "malformed second entry refused cleanly")
}

@(test)
safety_dial_and_switches_caller_security :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	lt_reset_state()
	defer lt_reset_state()

	// Defaults
	testing.expect_value(t, state.settings.dial_mods, Safety_Dial.Balanced)
	testing.expect_value(t, state.settings.dial_atlas_memory, Safety_Dial.Balanced)
	testing.expect_value(t, state.settings.dial_atlas_skills, Safety_Dial.Balanced)
	testing.expect_value(t, state.settings.atlas_learns, false)
	testing.expect_value(t, state.settings.mods_enabled, false)
	testing.expect_value(t, state.settings.learning_paused, false)
	testing.expect_value(t, state.settings.mods_paused, false)

	not :: "not allowed for this caller"

	// Strictly .User_Here commands: refused for Control, Panel, Claude, Script, App, None, hub UI, AND paired web/phone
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

	// .User pause commands: refused for Control, Panel, Claude, Script, App, None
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

	// Local UI CAN resume learning
	testing.expect(t, run_command(Set_Learning_Paused{paused = false}, {kind = .UI}).ok, "local UI may resume learning")
	testing.expect(t, !state.settings.learning_paused, "learning_paused cleared locally")

	// Local UI can change dials and master switches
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

	// Older workspace JSON without safety dial keys restores cleanly to defaults
	old_ws := `{"v":1,"projects":[],"open_sessions":[],"layout":{"left_width":300,"right_width":320,"left_open":true,"right_open":true,"panels":[],"collapsed":[]},"sidebar":{},"settings":{"confirm":{},"confirm_close":{}}}`
	testing.expect_value(t, workspace_restore(old_ws), "")
	testing.expect_value(t, state.settings.dial_mods, Safety_Dial.Balanced)
	testing.expect_value(t, state.settings.dial_atlas_memory, Safety_Dial.Balanced)
	testing.expect_value(t, state.settings.dial_atlas_skills, Safety_Dial.Balanced)
	testing.expect_value(t, state.settings.atlas_learns, false)
	testing.expect_value(t, state.settings.mods_enabled, false)
	testing.expect_value(t, state.settings.learning_paused, false)
	testing.expect_value(t, state.settings.mods_paused, false)

	// Default values are omitted from workspace_json
	saved_default := workspace_json()
	testing.expect(t, !strings.contains(saved_default, "dial_mods"), "default dial omitted")
	testing.expect(t, !strings.contains(saved_default, "atlas_learns"), "default switch omitted")

	// Non-default values round-trip cleanly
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
