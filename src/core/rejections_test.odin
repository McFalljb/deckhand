package core

import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import jg "../jsonguard"

@(private = "file")
rej_test_sig :: proc(kind, text: string) -> string {
	return fmt.tprintf("mem:%s:%s", kind, strings.to_lower(strings.trim_space(text), context.temp_allocator))
}

@(test)
rejections_record_block_list_restore_and_caller_gates :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-rejections-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	data_d := fmt.tprintf("%s/data", root)
	os.make_directory_all(data_d)

	old_home_root := home_root
	defer {
		home_root = old_home_root
	}
	home_root = data_d
	os.make_directory_all(fmt.tprintf("%s/metrics", data_d))
	rpath := rejection_store_path(context.temp_allocator)
	legacy := `{"version":1,"entries":[{"id":"rej_old","target_surface":"case","signature":"old","expires_ts":4102444800},{"id":"expired","target_surface":"case","signature":"expired","expires_ts":1}]}`
	testing.expect(t, os.write_entire_file(rpath, transmute([]u8)legacy) == nil)

	sig := rej_test_sig("lesson", "Always run foo before bar")
	skey := proposal_scope_key("/proj/a", "pi", "qwen3.5")

	b0, e0 := rejection_is_blocked(sig, "customization", skey)
	testing.expect(t, !b0 && e0 == "", "unrecorded signature must not be blocked")

	rec, rok, rerr := rejection_record(sig, "customization", skey, "Always run foo before bar", "not applicable")
	if !testing.expectf(t, rok && rerr == "", "rejection_record failed: %s", rerr) do return
	testing.expect(t, strings.has_prefix(rec.id, "rej_"), rec.id)

	// Verify 0600 permissions on rejected-proposals.json.
	st: posix.stat_t
	testing.expect(t, posix.lstat(strings.clone_to_cstring(rpath, context.temp_allocator), &st) == .OK, "lstat rejected-proposals.json")
	testing.expect_value(t, st.st_mode & {.IRUSR, .IWUSR, .IXUSR, .IRGRP, .IWGRP, .IXGRP, .IROTH, .IWOTH, .IXOTH}, posix.mode_t{.IRUSR, .IWUSR})

	// Exact scope is blocked; different scope is not blocked.
	b1, e1 := rejection_is_blocked(sig, "customization", skey)
	testing.expect(t, b1 && e1 == "", "recorded signature must be blocked")
	b2, e2 := rejection_is_blocked(sig, "customization", proposal_scope_key("/proj/other", "pi", "qwen3.5"))
	testing.expect(t, !b2 && e2 == "", "other scope must not be blocked")
	b3, e3 := rejection_is_blocked(sig, "skill", skey)
	testing.expect(t, !b3 && e3 == "", "other surface must not be blocked")

	// paired web UI may list (who may not: tests/authority/matrix.golden)
	ls_web := run_command(Rejection_List{}, Caller{kind = .UI, web = true})
	testing.expectf(t, ls_web.ok, "paired web UI caller must be allowed rejection_list: %s", ls_web.error)

	// Rejection_List returns the entry.
	ls := run_command(Rejection_List{}, Caller{kind = .UI})
	if !testing.expectf(t, ls.ok, "rejection_list failed: %s", ls.error) do return
	v, jerr := jg.parse_string(ls.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if !testing.expect(t, jerr == nil, "parse rejection_list JSON") do return
	obj := v.(json.Object)
	testing.expect_value(t, int(obj["count"].(json.Integer)), 1)
	testing.expect(t, !strings.contains(ls.data, "rej_old"))

	// Local user restores -> no longer blocked!
	r_ok := run_command(Rejection_Restore{id = rec.id}, Caller{kind = .UI})
	if !testing.expectf(t, r_ok.ok, "rejection_restore failed: %s", r_ok.error) do return
	b4, e4 := rejection_is_blocked(sig, "customization", skey)
	testing.expect(t, !b4 && e4 == "", "restored signature must no longer be blocked")

	contents, read_err := os.read_entire_file(rpath, context.temp_allocator)
	testing.expect(t, read_err == nil && strings.contains(string(contents), "rej_old") && !strings.contains(string(contents), "expired"))

	// P2-A6: Corrupt rejected-proposals.json returns an error so callers fail closed.
	_ = os.write_entire_file(rpath, transmute([]u8)string("{corrupt json"))
	_, e_corrupt := rejection_is_blocked(sig, "customization", skey)
	testing.expect(t, e_corrupt != "", "corrupt rejection store must surface error for fail-closed handling")
}

@(test)
rejections_full_store :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	tk_atlas_use(t, tk_atlas_dirs(t, "dismissals-full"))
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"version":1,"entries":[`)
	for i in 0 ..< REJECTION_STORE_MAX_ENTRIES {
		if i > 0 do strings.write_byte(&b, ',')
		surface := i == 1 ? "policy" : "customization"
		fmt.sbprintf(&b, `{{"id":"old%d","target_surface":%q,"signature":"old%d"}}`, i, surface, i)
	}
	strings.write_string(&b, `]}`)
	testing.expect(t, tk_write(rejection_store_path(), strings.to_string(b)))
	for i in 0 ..< 2 {
		sig := fmt.tprintf("new%d", i)
		_, ok, err := rejection_record(sig, "customization", "", "", "")
		testing.expect(t, ok, err)
		ls := run_command(Rejection_List{}, {kind = .UI})
		testing.expect(t, ls.ok && strings.contains(ls.data, sig) && strings.contains(ls.data, `"count":500`))
		testing.expect_value(t, strings.contains(ls.data, `"id":"old0"`), i == 0)
	}
}
