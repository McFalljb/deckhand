package core

import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import jg "../jsonguard"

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

	sig := proposal_memory_signature("lesson", "Always run foo before bar")
	skey := proposal_scope_key("/proj/a", "pi", "qwen3.5")

	b0, e0 := rejection_is_blocked(sig, "memory", skey)
	testing.expect(t, !b0 && e0 == "", "unrecorded signature must not be blocked")

	rec, rok, rerr := rejection_record(sig, "memory", skey, "Always run foo before bar", "not applicable")
	if !testing.expectf(t, rok && rerr == "", "rejection_record failed: %s", rerr) do return
	testing.expect(t, strings.has_prefix(rec.id, "rej_"), rec.id)

	// Verify 0600 permissions on rejected-proposals.json.
	rpath := rejection_store_path(context.temp_allocator)
	st: posix.stat_t
	testing.expect(t, posix.lstat(strings.clone_to_cstring(rpath, context.temp_allocator), &st) == .OK, "lstat rejected-proposals.json")
	testing.expect_value(t, st.st_mode & {.IRUSR, .IWUSR, .IXUSR, .IRGRP, .IWGRP, .IXGRP, .IROTH, .IWOTH, .IXOTH}, posix.mode_t{.IRUSR, .IWUSR})

	// Exact scope is blocked; different scope is not blocked.
	b1, e1 := rejection_is_blocked(sig, "memory", skey)
	testing.expect(t, b1 && e1 == "", "recorded signature must be blocked")
	b2, e2 := rejection_is_blocked(sig, "memory", proposal_scope_key("/proj/other", "pi", "qwen3.5"))
	testing.expect(t, !b2 && e2 == "", "other scope must not be blocked")
	b3, e3 := rejection_is_blocked(sig, "skill", skey)
	testing.expect(t, !b3 && e3 == "", "other surface must not be blocked")

	// P1-A1: Panel callers are refused Rejection_List (who = .User); UI & paired web UI succeed.
	ls_panel := run_command(Rejection_List{}, Caller{kind = .Panel, tab_id = 1})
	testing.expect(t, !ls_panel.ok, "panel caller must be refused rejection_list")
	ls_web := run_command(Rejection_List{}, Caller{kind = .UI, web = true})
	testing.expectf(t, ls_web.ok, "paired web UI caller must be allowed rejection_list: %s", ls_web.error)

	// Rejection_List returns the entry.
	ls := run_command(Rejection_List{}, Caller{kind = .UI})
	if !testing.expectf(t, ls.ok, "rejection_list failed: %s", ls.error) do return
	v, jerr := jg.parse_string(ls.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if !testing.expect(t, jerr == nil, "parse rejection_list JSON") do return
	obj := v.(json.Object)
	testing.expect_value(t, int(obj["count"].(json.Integer)), 1)

	// Non-local / Panel callers are refused Rejection_Restore.
	r_panel := run_command(Rejection_Restore{id = rec.id}, Caller{kind = .Panel, tab_id = 1})
	testing.expect(t, !r_panel.ok, "panel caller must be refused rejection_restore")
	r_web := run_command(Rejection_Restore{id = rec.id}, Caller{kind = .UI, web = true})
	testing.expect(t, !r_web.ok, "web caller must be refused rejection_restore")

	// Local user restores -> no longer blocked!
	r_ok := run_command(Rejection_Restore{id = rec.id}, Caller{kind = .UI})
	if !testing.expectf(t, r_ok.ok, "rejection_restore failed: %s", r_ok.error) do return
	b4, e4 := rejection_is_blocked(sig, "memory", skey)
	testing.expect(t, !b4 && e4 == "", "restored signature must no longer be blocked")

	// P2-A6: Corrupt rejected-proposals.json returns an error so callers fail closed.
	_ = os.write_entire_file(rpath, transmute([]u8)string("{corrupt json"))
	_, e_corrupt := rejection_is_blocked(sig, "memory", skey)
	testing.expect(t, e_corrupt != "", "corrupt rejection store must surface error for fail-closed handling")
}

@(test)
rejections_any_scope_paraphrase_and_forgotten_suppression :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-rej-any-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	data_d := fmt.tprintf("%s/data", root)
	notes_d := fmt.tprintf("%s/notes", root)
	os.make_directory_all(data_d)
	os.make_directory_all(fmt.tprintf("%s/memory", notes_d))

	old_home_root := home_root
	old_home_dir := state.settings.home_dir
	defer {
		home_root = old_home_root
		state.settings.home_dir = old_home_dir
	}
	home_root = data_d
	state.settings.home_dir = notes_d

	// 1. Record rejection at a specific project scope on "memory".
	sig := proposal_memory_signature("lesson", "Always run odin test before pushing commits")
	proj_scope := proposal_scope_key("/proj/alpha", "pi", "claude-sonnet-4")
	_, rok, rerr := rejection_record(sig, "memory", proj_scope, "Always run odin test before pushing commits", "redundant")
	if !testing.expectf(t, rok && rerr == "", "rejection_record: %s", rerr) do return

	// Exact signature is blocked across scopes for the SAME surface, but NOT across surfaces.
	b_exact, _, e_exact := rejection_is_blocked_any_scope(sig, "memory", "unrelated text")
	testing.expect(t, b_exact && e_exact == "", "exact signature must be blocked across scopes on same surface")
	b_diff_surf, _, e_diff_surf := rejection_is_blocked_any_scope(sig, "skill", "Always run odin test before pushing commits")
	testing.expect(t, !b_diff_surf && e_diff_surf == "", "dismissed memory must NOT block a skill proposal")

	// Same-polarity paraphrase with >= 3 shared body tokens and Jaccard >= 0.50 is blocked across scopes.
	other_sig := proposal_memory_signature("fact", "Always run odin test before pushing")
	b_para, _, e_para := rejection_is_blocked_any_scope(other_sig, "memory", "Always run odin test before pushing")
	testing.expect(t, b_para && e_para == "", "same-polarity paraphrased rejected proposal must be blocked")

	// Unrelated proposal is NOT blocked.
	unrel_sig := proposal_memory_signature("preference", "Prefer tabs over spaces in Makefiles")
	b_unrel, _, e_unrel := rejection_is_blocked_any_scope(unrel_sig, "memory", "Prefer tabs over spaces in Makefiles")
	testing.expect(t, !b_unrel && e_unrel == "", "unrelated proposal must not be blocked")

	// P1 #2: Opposite polarity must NOT be blocked ("Always squash..." vs "Never squash...").
	sq_sig := proposal_memory_signature("lesson", "Always squash commits before merging")
	_, rok2, _ := rejection_record(sq_sig, "memory", proj_scope, "Always squash commits before merging", "prefer merge commits")
	testing.expect(t, rok2, "record squash rejection")
	b_opp_sq, _, e_opp_sq := rejection_is_blocked_any_scope(
		proposal_memory_signature("lesson", "Never squash commits before merging"),
		"memory",
		"Never squash commits before merging",
	)
	testing.expect(t, !b_opp_sq && e_opp_sq == "", "dismissing Always squash must NOT block Never squash")

	// P1 #2: Short overlap (< 3 shared tokens / low Jaccard) must NOT be blocked.
	pr_sig := proposal_memory_signature("lesson", "Run ./build.sh test before opening a pull request")
	_, rok3, _ := rejection_record(pr_sig, "memory", proj_scope, "Run ./build.sh test before opening a pull request", "noise")
	testing.expect(t, rok3, "record build.sh rejection")
	b_short, _, e_short := rejection_is_blocked_any_scope(
		proposal_memory_signature("lesson", "Run npm test in web/"),
		"memory",
		"Run npm test in web/",
	)
	testing.expect(t, !b_short && e_short == "", "dismissing Run ./build.sh test must NOT block Run npm test in web/")

	// 2. FORGOTTEN.md:
	//    - Same-polarity paraphrase IS blocked for memory (not for skills).
	//    - Opposite polarity ("Always auto-format...") is NOT blocked by "Never auto-format...".
	_ = os.write_entire_file(
		fmt.tprintf("%s/memory/FORGOTTEN.md", notes_d),
		transmute([]u8)string("# Forgotten\n- Never auto-format generated SQL migration files (2026-11-30 ^mem_deadbeef)\n"),
	)
	f_sig := proposal_memory_signature("lesson", "Never auto-format generated SQL migration files in repo")
	b_forg, reason_forg, e_forg := rejection_is_blocked_any_scope(f_sig, "memory", "Never auto-format generated SQL migration files in repo")
	testing.expectf(t, b_forg && e_forg == "" && strings.contains(reason_forg, "FORGOTTEN.md"), "FORGOTTEN.md must suppress same-polarity paraphrase (got blocked=%v reason=%q err=%q)", b_forg, reason_forg, e_forg)

	b_forg_opp, _, e_forg_opp := rejection_is_blocked_any_scope(
		proposal_memory_signature("lesson", "Always auto-format generated SQL migration files"),
		"memory",
		"Always auto-format generated SQL migration files",
	)
	testing.expect(t, !b_forg_opp && e_forg_opp == "", "FORGOTTEN.md Never auto-format must NOT block Always auto-format")

	b_forg_skill, _, e_forg_skill := rejection_is_blocked_any_scope(f_sig, "skill", "Never auto-format generated SQL migration files in repo")
	testing.expect(t, !b_forg_skill && e_forg_skill == "", "FORGOTTEN.md must NOT block skill proposals")
}
