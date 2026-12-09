package core

// The Settings polish's core commands (v0.23.1): skill_purge, adoption_purge,
// subagent_profile_archive / subagent_profile_purge (and that no scan reads agents/.archived/),
// projects_forget_missing and Settings.forgotten_projects.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:time"
import jg "../jsonguard"

@(private = "file")
sa_obj :: proc(t: ^testing.T, r: Result, loc := #caller_location) -> json.Object {
	testing.expectf(t, r.ok, "expected ok, got error: %s", r.error, loc = loc)
	v, err := jg.parse_string(r.data, allocator = context.temp_allocator)
	testing.expectf(t, err == nil, "invalid JSON data: %v (%s)", err, r.data, loc = loc)
	o, _ := v.(json.Object)
	return o
}

@(private = "file")
sa_str :: proc(o: json.Object, k: string) -> string {
	if s, ok := o[k].(json.String); ok do return string(s)
	return ""
}

@(private = "file")
sa_int :: proc(o: json.Object, k: string) -> i64 {
	#partial switch n in o[k] {
	case json.Integer: return i64(n)
	case json.Float:   return i64(n)
	}
	return -1
}

@(private = "file")
sa_refused :: proc(t: ^testing.T, r: Result, want: string, loc := #caller_location) {
	testing.expectf(t, !r.ok && strings.contains(r.error, want), "want an error with %q, got ok=%v error=%q", want, r.ok, r.error, loc = loc)
}

// Callers that are not this Mac's user: refused by every new User_Here command.
@(private = "file")
SA_NOT_HERE := [?]Caller{
	{kind = .Panel, tab_id = 7},
	{kind = .Mod, mod_id = "m1", mod_caps = MOD_CAPS_ALL},
	{kind = .UI, web = true},
	{kind = .UI, hub = true},
	{kind = .Control},
}

@(private = "file")
sa_write :: proc(path, text: string) {
	os.make_directory_all(strings.trim_right(path[:strings.last_index_byte(path, '/')], "/"))
	_ = os.write_entire_file(path, transmute([]u8)text)
}

@(private = "file")
sa_symlink :: proc(target, link: string) {
	_ = posix.symlink(strings.clone_to_cstring(target, context.temp_allocator), strings.clone_to_cstring(link, context.temp_allocator))
}

@(private = "file")
sa_dot_purge_left :: proc(dir: string) -> bool {
	entries, _ := os.read_all_directory_by_path(dir, context.temp_allocator)
	for e in entries do if strings.has_prefix(e.name, ".purge-") do return true
	return false
}

@(test)
skill_purge_refusals_and_permanent_delete :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()
	env := ir_env_begin(t, "sk-purge")
	defer ir_env_end(&env)
	ui := Caller{kind = .UI}

	skills := fmt.tprintf("%s/skills", env.notes)
	outside := fmt.tprintf("%s/outside", env.root)
	sa_write(fmt.tprintf("%s/keep.txt", outside), "not the skill's\n")
	// an archived skill with an asset and a symlink out of the skills folder (never followed)
	sa_write(fmt.tprintf("%s/old-sk/SKILL.md", skills), "---\nname: old-sk\ndescription: Old skill\nversion: 3\ncreated_by: user\nstatus: archived\n---\n\n# Old\n")
	sa_write(fmt.tprintf("%s/old-sk/scripts/run.sh", skills), "#!/bin/sh\necho ok\n")
	sa_symlink(outside, fmt.tprintf("%s/old-sk/link-out", skills))
	sa_write(fmt.tprintf("%s/live-sk/SKILL.md", skills), "---\nname: live-sk\ndescription: Live skill\nversion: 1\ncreated_by: user\nstatus: active\n---\n\n# Live\n")
	sa_write(fmt.tprintf("%s/locked-sk/SKILL.md", skills), "---\nname: locked-sk\ndescription: Locked\nversion: 1\ncreated_by: user\nstatus: archived\nlocked: true\n---\n\n# Locked\n")
	// a skill folder that is a symlink to a folder outside
	sa_write(fmt.tprintf("%s/linked/SKILL.md", outside), "---\nname: link-sk\ndescription: Linked\nversion: 1\ncreated_by: user\nstatus: archived\n---\n\n# L\n")
	sa_symlink(fmt.tprintf("%s/linked", outside), fmt.tprintf("%s/link-sk", skills))
	skills_snapshot_reset_for_test()

	for c in SA_NOT_HERE do testing.expectf(t, !run_command(Skill_Purge{name = "old-sk"}, c).ok, "caller %v refused", c)
	r: Result
	r, _ = skill_purge_apply(Skill_Purge{name = "../outside"}, ui)
	sa_refused(t, r, "invalid skill name")
	r, _ = skill_purge_apply(Skill_Purge{name = "no-such"}, ui)
	sa_refused(t, r, "not found")
	r, _ = skill_purge_apply(Skill_Purge{name = "live-sk"}, ui)
	sa_refused(t, r, "not archived")
	r, _ = skill_purge_apply(Skill_Purge{name = "locked-sk"}, ui)
	sa_refused(t, r, "locked")
	r, _ = skill_purge_apply(Skill_Purge{name = "link-sk"}, ui)
	sa_refused(t, r, "symlink")
	r, _ = skill_purge_apply(Skill_Purge{name = "old-sk", expected_version = 2}, ui)
	sa_refused(t, r, "version mismatch")
	testing.expect(t, os.is_dir(fmt.tprintf("%s/live-sk", skills)) && os.is_dir(fmt.tprintf("%s/locked-sk", skills)), "refused skills stay")
	testing.expect(t, os.is_file(fmt.tprintf("%s/linked/SKILL.md", outside)), "a symlinked skill's target stays")

	// a skill archived through skill_write, exported first: its export goes with it
	sa_write(fmt.tprintf("%s/arch-sk/SKILL.md", skills), "---\nname: arch-sk\ndescription: To archive\nversion: 1\ncreated_by: user\nstatus: active\n---\n\n# A\n")
	skills_snapshot_reset_for_test()
	_, _ = skills_sync_harnesses()
	exp_root := skills_harness_export_root(context.temp_allocator)
	testing.expect(t, os.is_file(fmt.tprintf("%s/pi/arch-sk/SKILL.md", exp_root)), "exported while active")
	aw, _ := skill_write_apply(Skill_Write{op = "archive", name = "arch-sk", expected_version = 1}, ui)
	testing.expectf(t, aw.ok, "archive: %s", aw.error)
	testing.expect(t, ledger_has_entry("skill:arch-sk"), "tracked by the ledger")
	o := sa_obj(t, run_command(Skill_Purge{name = "arch-sk", expected_version = 2}, ui))
	testing.expect(t, o["ok"].(json.Boolean) or_else false, "ok in the reply")
	testing.expect_value(t, sa_str(o, "name"), "arch-sk")
	testing.expect(t, !os.exists(fmt.tprintf("%s/arch-sk", skills)), "folder deleted")
	testing.expect(t, !os.exists(fmt.tprintf("%s/pi/arch-sk", exp_root)), "no export")
	testing.expect(t, !ledger_has_entry("skill:arch-sk"), "the ledger entry is gone (not undoable)")
	testing.expect(t, !run_command(Ledger_Undo{id = "skill:arch-sk"}, ui).ok, "nothing to undo")

	// the hand-made archived skill with an asset and an outward symlink
	o = sa_obj(t, run_command(Skill_Purge{name = "old-sk"}, ui))
	testing.expect_value(t, sa_str(o, "name"), "old-sk")
	testing.expect(t, !os.exists(fmt.tprintf("%s/old-sk", skills)), "folder deleted")
	testing.expect(t, os.is_file(fmt.tprintf("%s/keep.txt", outside)), "a symlink's target is never followed")
	testing.expect(t, !sa_dot_purge_left(skills), "no .purge- folder left")
	r, _ = skill_purge_apply(Skill_Purge{name = "old-sk"}, ui)
	sa_refused(t, r, "not found")
}

@(test)
adoption_purge_validates_ids_and_deletes :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()
	env := ir_env_begin(t, "adopt-purge")
	defer ir_env_end(&env)
	ui := Caller{kind = .UI}

	sa_write(fmt.tprintf("%s/skills/rm-me/SKILL.md", env.notes), "---\nname: rm-me\ndescription: Removable\nversion: 1\ncreated_by: user\nstatus: active\n---\n\n# R\n")
	skills_snapshot_reset_for_test()
	rm := sa_obj(t, run_command(Skill_Remove{kind = "deckhand", name = "rm-me"}, ui))
	id := sa_str(rm, "backup_id")
	broot := adoption_backups_root(context.temp_allocator)
	testing.expect(t, id != "" && os.is_dir(fmt.tprintf("%s/%s", broot, id)), "a backup to purge")
	// a symlink out of the backup's payload: never followed
	outside := fmt.tprintf("%s/outside", env.root)
	sa_write(fmt.tprintf("%s/keep.txt", outside), "keep\n")
	sa_symlink(outside, fmt.tprintf("%s/%s/payload/rm-me/link-out", broot, id))
	// a backup entry that is a symlink to a folder outside
	sa_symlink(outside, fmt.tprintf("%s/rm_linked1", broot))

	for c in SA_NOT_HERE do testing.expectf(t, !run_command(Adoption_Purge{id = id}, c).ok, "caller %v refused", c)
	r: Result
	for bad in ([]string{"", "..", "../x", "a/b", ".purge-x", "abc", "x\x00yz", strings.repeat("a", 65, context.temp_allocator)}) {
		r, _ = adoption_purge_apply(Adoption_Purge{id = bad}, ui)
		sa_refused(t, r, "invalid adoption id")
	}
	r, _ = adoption_purge_apply(Adoption_Purge{id = "rm_nosuch1"}, ui)
	sa_refused(t, r, "not found")
	r, _ = adoption_purge_apply(Adoption_Purge{id = "rm_linked1"}, ui)
	sa_refused(t, r, "symlink")
	testing.expect(t, os.is_file(fmt.tprintf("%s/keep.txt", outside)), "a symlinked entry's target stays")

	o := sa_obj(t, run_command(Adoption_Purge{id = id}, ui))
	testing.expect_value(t, sa_str(o, "id"), id)
	testing.expect(t, o["ok"].(json.Boolean) or_else false, "ok in the reply")
	testing.expect(t, !os.exists(fmt.tprintf("%s/%s", broot, id)), "the backup is gone")
	testing.expect(t, os.is_file(fmt.tprintf("%s/keep.txt", outside)), "a payload symlink's target stays")
	testing.expect(t, !sa_dot_purge_left(broot), "no .purge- folder left")
	al := run_command(Adoption_List{}, ui)
	testing.expect(t, al.ok && !strings.contains(al.data, id), "adoption_list no longer lists it")
	r, _ = adoption_purge_apply(Adoption_Purge{id = id}, ui)
	sa_refused(t, r, "not found")
}

@(private = "file")
sa_list_has :: proc(o: json.Object, key, role: string) -> (json.Object, bool) {
	arr, _ := o[key].(json.Array)
	for item in arr {
		po, _ := item.(json.Object)
		if sa_str(po, "role") == role do return po, true
	}
	return nil, false
}

@(private = "file")
sa_collect_has :: proc(harness, project_cwd, slug: string) -> bool {
	for e in subagent_collect_for_harness(harness, project_cwd) do if e.slug == slug do return true
	return false
}

@(test)
subagent_profile_archive_restore_purge_and_scans :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	env := ir_env_begin(t, "subprof-archive")
	defer ir_env_end(&env)
	old_cust_home := customization_home_override
	fake_home := fmt.tprintf("%s/home", env.root)
	_ = os.make_directory_all(fake_home)
	customization_home_override = fake_home
	defer customization_home_override = old_cust_home
	ui := Caller{kind = .UI}

	g := sa_obj(t, run_command(Subagent_Profile_Create{slug = "api-reviewer", template = "security-auditor"}, ui))
	g_path := sa_str(g, "path")
	g_raw, _ := os.read_entire_file(g_path, context.temp_allocator)
	agents := g_path[:strings.last_index_byte(g_path, '/')]
	g_arch := fmt.tprintf("%s/.archived/api-reviewer.md", agents)
	p := sa_obj(t, run_command(Subagent_Profile_Create{slug = "proj-bot", template = "test-writer", scope = "project", project_cwd = env.proj_dir}, ui))
	p_path := sa_str(p, "path")
	p_arch := fmt.tprintf("%s/.archived/proj-bot.md", p_path[:strings.last_index_byte(p_path, '/')])
	// a native Claude agent of the same name: shadowed by the active Deckhand profile
	sa_write(fmt.tprintf("%s/.claude/agents/api-reviewer.md", fake_home), "---\nname: api-reviewer\ndescription: Native\n---\n\nNative body.\n")
	before := sa_obj(t, run_command(Subagent_Profiles_Get{}, ui))
	cf, _ := before["custom_files"].(json.Array)
	testing.expect(t, len(cf) == 1 && (cf[0].(json.Object)["already_in_deckhand"].(json.Boolean) or_else false), "the native agent is in Deckhand while the profile is active")
	testing.expect(t, sa_collect_has("claude", "", "api-reviewer") && sa_collect_has("pi", env.proj_dir, "proj-bot"), "both exported while active")

	// refusals
	for c in SA_NOT_HERE {
		testing.expectf(t, !run_command(Subagent_Profile_Archive{role = "api-reviewer", archived = true}, c).ok, "caller %v refused archive", c)
		testing.expectf(t, !run_command(Subagent_Profile_Purge{role = "api-reviewer"}, c).ok, "caller %v refused purge", c)
	}
	r: Result
	r, _ = subagent_profile_archive_apply(Subagent_Profile_Archive{role = "reviewer", archived = true}, ui)
	sa_refused(t, r, "Reset to default")
	r, _ = subagent_profile_purge_apply(Subagent_Profile_Purge{role = "worker"}, ui)
	sa_refused(t, r, "Reset to default")
	r, _ = subagent_profile_archive_apply(Subagent_Profile_Archive{role = "../x", archived = true}, ui)
	sa_refused(t, r, "valid custom profile slug")
	r, _ = subagent_profile_archive_apply(Subagent_Profile_Archive{role = "no-such", archived = true}, ui)
	sa_refused(t, r, "not found")
	r, _ = subagent_profile_archive_apply(Subagent_Profile_Archive{role = "api-reviewer", archived = true, expected_hash = "wronghash"}, ui)
	sa_refused(t, r, "expected_hash mismatch")
	r, _ = subagent_profile_archive_apply(Subagent_Profile_Archive{role = "api-reviewer", archived = false}, ui)
	sa_refused(t, r, "no archived subagent profile")
	r, _ = subagent_profile_purge_apply(Subagent_Profile_Purge{role = "api-reviewer"}, ui)
	sa_refused(t, r, "no archived subagent profile")
	r, _ = subagent_profile_archive_apply(Subagent_Profile_Archive{role = "proj-bot", scope = "project", project_cwd = "/nonexistent/unregistered", archived = true}, ui)
	sa_refused(t, r, "registered local project")
	testing.expect(t, os.is_file(g_path), "refusals leave the profile")

	// archive both (CAS with the right hash for the global one)
	o := sa_obj(t, run_command(Subagent_Profile_Archive{role = "api-reviewer", archived = true, expected_hash = customization_sha256_hex(string(g_raw), context.temp_allocator)}, ui))
	testing.expect_value(t, sa_str(o, "role"), "api-reviewer")
	testing.expect(t, o["ok"].(json.Boolean) or_else false, "ok in the reply")
	o = sa_obj(t, run_command(Subagent_Profile_Archive{role = "proj-bot", scope = "project", project_cwd = env.proj_dir, archived = true}, ui))
	testing.expect_value(t, sa_str(o, "role"), "proj-bot")
	testing.expect(t, !os.exists(g_path) && os.is_file(g_arch), "global moved to .archived/")
	testing.expect(t, !os.exists(p_path) && os.is_file(p_arch), "project moved to .archived/")
	arch_raw, _ := os.read_entire_file(g_arch, context.temp_allocator)
	testing.expect_value(t, string(arch_raw), string(g_raw))

	// no scan reads .archived/: get, exports (pi, claude, codex), the native shadow check, drift lint
	after := sa_obj(t, run_command(Subagent_Profiles_Get{}, ui))
	_, in_g := sa_list_has(after, "profiles", "api-reviewer")
	_, in_p := sa_list_has(after, "profiles", "proj-bot")
	testing.expect(t, !in_g && !in_p, "archived profiles are not in profiles")
	ag, ok_ag := sa_list_has(after, "archived", "api-reviewer")
	ap, ok_ap := sa_list_has(after, "archived", "proj-bot")
	if testing.expect(t, ok_ag && ok_ap, "both in archived") {
		testing.expect_value(t, sa_str(ag, "scope_kind"), "global")
		testing.expect_value(t, sa_str(ap, "scope_kind"), "project")
		testing.expect(t, strings.contains(sa_str(ag, "path"), "/.archived/api-reviewer.md") && strings.contains(sa_str(ap, "path"), "/.archived/proj-bot.md"), "their archived paths")
		testing.expect(t, sa_int(ag, "archived_ts") > 0 && sa_int(ap, "archived_ts") > 0, "archived_ts")
		testing.expect_value(t, sa_str(ag, "hash"), customization_sha256_hex(string(g_raw), context.temp_allocator))
		testing.expect(t, sa_str(ag, "description") != "" && sa_str(ag, "mode") != "" && sa_str(ag, "text") != "", "the same element shape")
	}
	cf, _ = after["custom_files"].(json.Array)
	testing.expect(t, len(cf) == 1 && !(cf[0].(json.Object)["already_in_deckhand"].(json.Boolean) or_else true), "an archived profile does not count as in Deckhand")
	for h in ([]string{"pi", "claude", "codex"}) {
		testing.expectf(t, !sa_collect_has(h, "", "api-reviewer") && !sa_collect_has(h, env.proj_dir, "proj-bot"), "%s export skips .archived/", h)
	}
	lint := run_command(Rule_Drift_Lint{}, ui)
	testing.expect(t, lint.ok && !strings.contains(lint.data, ".archived"), "drift lint skips .archived/")

	// a second archive of the same slug collides with the archived copy
	_ = run_command(Subagent_Profile_Create{slug = "api-reviewer"}, ui)
	r, _ = subagent_profile_archive_apply(Subagent_Profile_Archive{role = "api-reviewer", archived = true}, ui)
	sa_refused(t, r, "already exists")
	// and the archived copy cannot come back over the active one
	r, _ = subagent_profile_archive_apply(Subagent_Profile_Archive{role = "api-reviewer", archived = false}, ui)
	sa_refused(t, r, "An active profile named")
	both := sa_obj(t, run_command(Subagent_Profiles_Get{}, ui))
	_, act := sa_list_has(both, "profiles", "api-reviewer")
	_, arc := sa_list_has(both, "archived", "api-reviewer")
	testing.expect(t, act && arc, "get lists both copies")
	_ = run_command(Subagent_Profile_Delete{role = "api-reviewer"}, ui)

	// restore the global one (CAS on the archived copy)
	r, _ = subagent_profile_archive_apply(Subagent_Profile_Archive{role = "api-reviewer", archived = false, expected_hash = "wronghash"}, ui)
	sa_refused(t, r, "expected_hash mismatch")
	o = sa_obj(t, run_command(Subagent_Profile_Archive{role = "api-reviewer", archived = false}, ui))
	testing.expect_value(t, sa_str(o, "role"), "api-reviewer")
	restored, _ := os.read_entire_file(g_path, context.temp_allocator)
	testing.expect_value(t, string(restored), string(g_raw))
	testing.expect(t, !os.exists(g_arch), "archived copy removed")
	testing.expect(t, sa_collect_has("claude", "", "api-reviewer"), "exported again")
	chk := run_command(Ledger_Check{id = "rule:agents/api-reviewer.md"}, ui)
	testing.expectf(t, chk.ok && strings.contains(chk.data, `"out_of_band":[]`), "ledger tracks the restored file: %s", chk.data)

	// purge the project one: gone for good, not undoable
	o = sa_obj(t, run_command(Subagent_Profile_Purge{role = "proj-bot", scope = "project", project_cwd = env.proj_dir}, ui))
	testing.expect_value(t, sa_str(o, "role"), "proj-bot")
	testing.expect(t, !os.exists(p_arch) && !os.exists(p_path), "purged")
	testing.expect(t, !run_command(Ledger_Undo{id = fmt.tprintf("rule:project:42/agents/proj-bot.md")}, ui).ok, "a purge is not undoable")
	testing.expect(t, !os.exists(p_path), "still gone")
}

// An archive undone through the ledger: the active profile is back and the archived copy stays.
// Restore refuses (an active profile exists), get lists both, and the archived copy can be purged.
@(test)
subagent_profile_archive_undo_leaves_both_copies :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	env := ir_env_begin(t, "subprof-archive-undo")
	defer ir_env_end(&env)
	ui := Caller{kind = .UI}

	g := sa_obj(t, run_command(Subagent_Profile_Create{slug = "doc-bot", template = "docs-writer"}, ui))
	g_path := sa_str(g, "path")
	g_raw, _ := os.read_entire_file(g_path, context.temp_allocator)
	g_arch := fmt.tprintf("%s/.archived/doc-bot.md", g_path[:strings.last_index_byte(g_path, '/')])
	_ = sa_obj(t, run_command(Subagent_Profile_Archive{role = "doc-bot", archived = true}, ui))
	testing.expect(t, !os.exists(g_path), "archived")

	undo := run_command(Ledger_Undo{id = "rule:agents/doc-bot.md"}, ui)
	testing.expectf(t, undo.ok, "Undo brings the active profile back: %s", undo.error)
	back, _ := os.read_entire_file(g_path, context.temp_allocator)
	testing.expect_value(t, string(back), string(g_raw))
	testing.expect(t, os.is_file(g_arch), "the archived copy stays")

	r, _ := subagent_profile_archive_apply(Subagent_Profile_Archive{role = "doc-bot", archived = false}, ui)
	sa_refused(t, r, "An active profile named \"doc-bot\" exists: delete or rename it, or delete the archived copy permanently")
	both := sa_obj(t, run_command(Subagent_Profiles_Get{}, ui))
	_, act := sa_list_has(both, "profiles", "doc-bot")
	_, arc := sa_list_has(both, "archived", "doc-bot")
	testing.expect(t, act && arc, "get lists both without error")

	_ = sa_obj(t, run_command(Subagent_Profile_Purge{role = "doc-bot"}, ui))
	testing.expect(t, !os.exists(g_arch) && os.is_file(g_path), "purge deletes only the archived copy")
	chk := run_command(Ledger_Check{id = "rule:agents/doc-bot.md"}, ui)
	testing.expectf(t, chk.ok && strings.contains(chk.data, `"out_of_band":[]`), "the active file stays tracked: %s", chk.data)
}

@(test)
projects_forget_missing_skips_and_comes_back :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()
	env := ir_env_begin(t, "forget-missing")
	defer ir_env_end(&env)
	defer {
		for f in state.settings.forgotten_projects do forgotten_project_free(f)
		delete(state.settings.forgotten_projects)
		delete(state.sidebar.pinned_projects)
		delete(state.open_sessions)
	}
	ui := Caller{kind = .UI}

	gone := []string{fmt.tprintf("%s/gone-a", env.root), fmt.tprintf("%s/gone-b", env.root), fmt.tprintf("%s/gone-pinned", env.root), fmt.tprintf("%s/gone-open", env.root)}
	for cwd, i in gone do append(&state.projects, Project{id = u64(100 + i), cwd = cwd, missing = true})
	append(&state.projects, Project{id = 200, cwd = gone[0], missing = true, machine = 3}) // another machine's
	append(&state.sidebar.pinned_projects, gone[2])
	state.open_sessions = make([dynamic]Open_Session, 0, 1, runtime.heap_allocator())
	append(&state.open_sessions, Open_Session{id = 1, project_id = 103})
	state.selected_project = 100

	// not a user's caller: refused (a pi tab, a mod); a paired browser may
	testing.expect(t, !run_command(Projects_Forget_Missing{}, Caller{kind = .Panel, tab_id = 7}).ok, "a pi tab is refused")
	testing.expect(t, !run_command(Projects_Forget_Missing{}, Caller{kind = .Mod, mod_id = "m1", mod_caps = MOD_CAPS_ALL}).ok, "a mod is refused")

	// only the named cwds
	o := sa_obj(t, run_command(Projects_Forget_Missing{cwds = []string{gone[1], env.proj_dir}}, ui))
	testing.expect_value(t, sa_int(o, "removed"), 1)
	testing.expect(t, project_by_cwd(gone[1]) == nil && project_by_cwd(gone[0]) != nil, "only gone-b left")
	testing.expect(t, project_by_cwd(env.proj_dir) != nil, "a project whose folder exists stays")

	// all: not pinned, not open, not another machine's, not one whose folder exists
	o = sa_obj(t, run_command(Projects_Forget_Missing{}, Caller{kind = .UI, web = true}))
	testing.expect_value(t, sa_int(o, "removed"), 1)
	testing.expect(t, project_by_cwd(gone[0]) == nil, "gone-a left")
	testing.expect(t, project_by_cwd(gone[2]) != nil && project_by_cwd(gone[3]) != nil, "pinned and open stay")
	testing.expect(t, find_project(200) != nil, "another machine's project stays")
	testing.expect(t, find_project(state.selected_project) != nil, "a listed project is selected")
	testing.expect_value(t, len(state.settings.forgotten_projects), 2)
	o = sa_obj(t, run_command(Projects_Forget_Missing{}, ui))
	testing.expect_value(t, sa_int(o, "removed"), 0)

	// saved with the workspace
	testing.expect(t, strings.contains(workspace_json(), `"forgotten_projects"`), "saved")

	// a rescan leaves them out while missing; a folder that is back is listed again and forgotten no more
	scan := make([dynamic]Project, 0, 4, context.temp_allocator)
	append(&scan, Project{id = 300, cwd = gone[0], missing = true}, Project{id = 301, cwd = gone[1], missing = true}, Project{id = 302, cwd = env.proj_dir})
	os.make_directory_all(gone[1])
	projects_drop_forgotten(&scan)
	testing.expect_value(t, len(scan), 2)
	testing.expect(t, scan[0].cwd == gone[1] && scan[1].cwd == env.proj_dir, "gone-b is back, gone-a is not")
	testing.expect_value(t, len(state.settings.forgotten_projects), 1)
	testing.expect_value(t, state.settings.forgotten_projects[0].cwd, gone[0])
	os.make_directory_all(gone[0])
	projects_drop_forgotten(&scan)
	testing.expect_value(t, len(state.settings.forgotten_projects), 0)
	testing.expect(t, os.is_dir(gone[0]) && os.is_dir(gone[1]), "nothing on disk is deleted")
}

// Remove missing projects keeps what it needs to list a project again: a hand-added one with no
// sessions comes back too, and a project the scan finds again keeps its name, by_hand and added.
// Saved with the workspace (and an older file's plain cwds read without trouble).
@(test)
projects_forget_missing_comes_back_whole :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()
	env := ir_env_begin(t, "forget-whole")
	defer ir_env_end(&env)
	ui := Caller{kind = .UI}

	hand := fmt.tprintf("%s/gone-hand", env.root) // added by hand, no sessions
	named := fmt.tprintf("%s/gone-named", env.root) // has sessions (the scan finds it again), renamed
	t0 := time.now()
	append(&state.projects, Project{id = 500, cwd = hand, label = "gone-hand", name = "Mine", by_hand = true, added = t0, missing = true})
	append(&state.projects, Project{id = 501, cwd = named, label = "gone-named", name = "Named", dir = "/nonexistent/sessions", missing = true})
	append(&state.sidebar.hidden_projects, strings.clone(hand))
	state.selected_project = 42

	o := sa_obj(t, run_command(Projects_Forget_Missing{}, ui))
	testing.expect_value(t, sa_int(o, "removed"), 2)
	testing.expect(t, project_by_cwd(hand) == nil && project_by_cwd(named) == nil, "both left the list")
	saved := strings.clone(workspace_json())
	testing.expectf(t, strings.contains(saved, `"name":"Mine"`) && strings.contains(saved, `"name":"Named"`), "the rows are saved: %s", saved)

	// both folders are back: the scan finds the named one (a new row), not the hand-added one
	os.make_directory_all(hand)
	os.make_directory_all(named)
	scan := make([dynamic]Project, 0, 4, context.temp_allocator)
	append(&scan, Project{id = 900, cwd = named, label = "gone-named", dir = "/nonexistent/sessions"}, Project{id = 901, cwd = env.proj_dir})
	projects_drop_forgotten(&scan)
	testing.expect_value(t, len(state.settings.forgotten_projects), 0)
	h, n: ^Project
	for &p in scan {
		if p.cwd == hand do h = &p
		if p.cwd == named do n = &p
	}
	if testing.expect(t, h != nil, "the hand-added project is listed again") {
		testing.expect_value(t, h.name, "Mine")
		testing.expect(t, h.by_hand, "still added by hand")
		testing.expect(t, h.added == t0, "its added time")
		testing.expect(t, h.group == .Projects && h.machine == 0 && !h.missing, "a local project that is there")
		testing.expect(t, project_hidden(h^), "still hidden (keyed by cwd)")
	}
	if testing.expect(t, n != nil, "the scanned project is listed") {
		testing.expect_value(t, n.name, "Named")
		testing.expect(t, !n.by_hand, "not added by hand")
	}

	// after a restart: the saved rows come back the same way
	state.settings.forgotten_projects = {}
	testing.expect_value(t, workspace_restore(saved), "")
	hp := project_by_cwd(hand)
	if testing.expect(t, hp != nil, "restored from the saved workspace") {
		testing.expect_value(t, hp.name, "Mine")
		testing.expect(t, hp.by_hand, "added by hand after a restart")
	}
	np := project_by_cwd(named)
	testing.expect(t, np != nil && np.name == "Named", "the renamed one too")
	testing.expect_value(t, len(state.settings.forgotten_projects), 0)

	// an older file's forgotten_projects (plain cwds) does not lose the other settings
	old := fmt.tprintf(`{{"v":%d,"settings":{{"tidy_projects":false,"forgotten_projects":["%s/still-gone",7,{{"cwd":5}}]}},"projects":[]}}`, WORKSPACE_VERSION, env.root)
	testing.expect_value(t, workspace_restore(old), "")
	testing.expect(t, state.settings.tidy_off, "the other settings load")
	testing.expect_value(t, len(state.settings.forgotten_projects), 1)
}

// Adding a forgotten project by hand clears its forgotten mark: the next scan keeps it.
@(test)
projects_add_clears_forgotten :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()
	env := ir_env_begin(t, "forget-add")
	defer ir_env_end(&env)
	ui := Caller{kind = .UI}

	gone := fmt.tprintf("%s/gone-x", env.root)
	append(&state.projects, Project{id = 600, cwd = gone, label = "gone-x", missing = true})
	state.selected_project = 42
	o := sa_obj(t, run_command(Projects_Forget_Missing{}, ui))
	testing.expect_value(t, sa_int(o, "removed"), 1)
	testing.expect_value(t, len(state.settings.forgotten_projects), 1)

	a := run_command(Add_Project{cwd = gone}, ui)
	testing.expectf(t, a.ok, "add: %s", a.error)
	testing.expect_value(t, len(state.settings.forgotten_projects), 0)
	projects_drop_forgotten(&state.projects)
	testing.expect(t, project_by_cwd(gone) != nil, "the next scan keeps it")
}

// The ledger as saved (ledger.json; the store itself is ledger.odin's).
@(private = "file")
sa_ledger_data :: proc() -> Ledger_Data {
	body, _ := os.read_entire_file(ledger_file_path(), context.temp_allocator)
	d, _, _ := ledger_parse(string(body), context.temp_allocator)
	return d
}

@(private = "file")
sa_ledger_snaps :: proc(id: string) -> (snap, prev: string) {
	for e in sa_ledger_data().entries do if e.id == id do return e.snapshot_path, e.prev_snapshot_path
	return "", ""
}

// Delete permanently leaves no copy in ledger-backups: the removed entry's snapshots go, unless
// another entry still refers to them.
@(test)
purge_drops_ledger_snapshots :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	env := ir_env_begin(t, "purge-snaps")
	defer ir_env_end(&env)
	ui := Caller{kind = .UI}
	backups := fmt.tprintf("%s/ledger-backups", env.data_root)

	// a skill archived through skill_write, then purged
	skills := fmt.tprintf("%s/skills", env.notes)
	sa_write(fmt.tprintf("%s/snap-sk/SKILL.md", skills), "---\nname: snap-sk\ndescription: Snap\nversion: 1\ncreated_by: user\nstatus: active\n---\n\n# S\n")
	sa_write(fmt.tprintf("%s/keep-sk/SKILL.md", skills), "---\nname: keep-sk\ndescription: Keep\nversion: 1\ncreated_by: user\nstatus: active\n---\n\n# K\n")
	skills_snapshot_reset_for_test()
	for nm in ([]string{"snap-sk", "keep-sk"}) {
		aw, _ := skill_write_apply(Skill_Write{op = "archive", name = nm, expected_version = 1}, ui)
		testing.expectf(t, aw.ok, "archive %s: %s", nm, aw.error)
	}
	s1, p1 := sa_ledger_snaps("skill:snap-sk")
	testing.expectf(t, s1 != "" || p1 != "", "the archive left snapshots (%q, %q)", s1, p1)
	for x in ([]string{s1, p1}) do if x != "" do testing.expectf(t, os.is_file(fmt.tprintf("%s/%s", backups, x)), "snapshot %s there", x)
	_ = sa_obj(t, run_command(Skill_Purge{name = "snap-sk"}, ui))
	for x in ([]string{s1, p1}) do if x != "" do testing.expectf(t, !os.exists(fmt.tprintf("%s/%s", backups, x)), "snapshot %s gone after the purge", x)

	// another entry refers to the same snapshot: it stays
	s2, p2 := sa_ledger_snaps("skill:keep-sk")
	shared := s2 != "" ? s2 : p2
	{ 	// a second entry with the same snapshot, written into ledger.json and loaded again
		body, _ := os.read_entire_file(ledger_file_path(), context.temp_allocator)
		text := string(body)
		start := strings.index(text, `{"id":"skill:keep-sk"`)
		end := start + strings.index(text[start:], "}") + 1 // an entry holds no nested object
		other, _ := strings.replace(text[start:end], `"id":"skill:keep-sk"`, `"id":"skill:other-ref"`, 1, context.temp_allocator)
		at := strings.index(text, `],"changes":[`)
		testing.expect(t, start >= 0 && at >= end, "the entry in ledger.json")
		_ = os.write_entire_file(ledger_file_path(), transmute([]u8)strings.concatenate({text[:at], ",", other, text[at:]}, context.temp_allocator))
		ledger_reset(env.data_root)
		testing.expect(t, ledger_has_entry("skill:other-ref"), "the second entry loads")
	}
	_ = sa_obj(t, run_command(Skill_Purge{name = "keep-sk"}, ui))
	testing.expect(t, shared != "" && os.is_file(fmt.tprintf("%s/%s", backups, shared)), "a snapshot another entry refers to stays")

	// a subagent profile archived, then purged
	g := sa_obj(t, run_command(Subagent_Profile_Create{slug = "snap-bot", template = "docs-writer"}, ui))
	_ = g
	_ = sa_obj(t, run_command(Subagent_Profile_Archive{role = "snap-bot", archived = true}, ui))
	s3, p3 := sa_ledger_snaps("rule:agents/snap-bot.md")
	testing.expectf(t, p3 != "", "the archive's undo snapshot (%q)", p3)
	testing.expect(t, os.is_file(fmt.tprintf("%s/%s", backups, p3)), "there before the purge")
	_ = sa_obj(t, run_command(Subagent_Profile_Purge{role = "snap-bot"}, ui))
	for x in ([]string{s3, p3}) do if x != "" do testing.expectf(t, !os.exists(fmt.tprintf("%s/%s", backups, x)), "snapshot %s gone after the purge", x)
}

// Archive A, create B, delete B (undoable), purge A: B's undo stays.
@(test)
subagent_purge_keeps_another_undo :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	env := ir_env_begin(t, "subprof-purge-undo")
	defer ir_env_end(&env)
	ui := Caller{kind = .UI}

	a := sa_obj(t, run_command(Subagent_Profile_Create{slug = "dup-bot", template = "docs-writer"}, ui))
	path := sa_str(a, "path")
	_ = sa_obj(t, run_command(Subagent_Profile_Archive{role = "dup-bot", archived = true}, ui))
	_ = sa_obj(t, run_command(Subagent_Profile_Create{slug = "dup-bot", template = "test-writer"}, ui))
	b_raw, _ := os.read_entire_file(path, context.temp_allocator)
	b := strings.clone(string(b_raw), context.temp_allocator)
	d := run_command(Subagent_Profile_Delete{role = "dup-bot"}, ui)
	testing.expectf(t, d.ok, "delete B: %s", d.error)
	testing.expect(t, !os.exists(path), "B deleted")
	_, b_snap := sa_ledger_snaps("rule:agents/dup-bot.md")
	testing.expect(t, b_snap != "", "B's undo snapshot")

	_ = sa_obj(t, run_command(Subagent_Profile_Purge{role = "dup-bot"}, ui))
	testing.expect(t, ledger_has_entry("rule:agents/dup-bot.md"), "B's entry stays")
	testing.expect(t, b_snap != "" && os.is_file(fmt.tprintf("%s/ledger-backups/%s", env.data_root, b_snap)), "B's snapshot stays")
	u := run_command(Ledger_Undo{id = "rule:agents/dup-bot.md"}, ui)
	testing.expectf(t, u.ok, "B's undo still works: %s", u.error)
	back, _ := os.read_entire_file(path, context.temp_allocator)
	testing.expect_value(t, string(back), b)
}

// A purge removes a tree of any depth, sweeps .purge-* left by an earlier one, and says so when
// files stay behind.
@(test)
purge_removes_deep_trees_and_leftovers :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	env := ir_env_begin(t, "purge-deep")
	defer ir_env_end(&env)
	ui := Caller{kind = .UI}

	deep :: proc(root: string, levels: int) -> string {
		b := strings.builder_make(context.temp_allocator)
		strings.write_string(&b, root)
		for i in 0 ..< levels do fmt.sbprintf(&b, "/d%d", i)
		return strings.to_string(b)
	}
	skills := fmt.tprintf("%s/skills", env.notes)
	sa_write(fmt.tprintf("%s/deep-sk/SKILL.md", skills), "---\nname: deep-sk\ndescription: Deep\nversion: 1\ncreated_by: user\nstatus: archived\n---\n\n# D\n")
	sa_write(fmt.tprintf("%s/leaf.txt", deep(fmt.tprintf("%s/deep-sk", skills), 24)), "deep\n")
	// left by an earlier purge (a crash between the rename and the delete), deep too
	sa_write(fmt.tprintf("%s/leaf.txt", deep(fmt.tprintf("%s/.purge-skold", skills), 20)), "old\n")
	skills_snapshot_reset_for_test()
	o := sa_obj(t, run_command(Skill_Purge{name = "deep-sk"}, ui))
	testing.expect_value(t, sa_str(o, "name"), "deep-sk")
	testing.expect(t, !os.exists(fmt.tprintf("%s/deep-sk", skills)), "deep skill deleted")
	testing.expect(t, !sa_dot_purge_left(skills), "no .purge- folder left, the old one included")

	// adoption backups: a deep payload and an old leftover
	sa_write(fmt.tprintf("%s/skills/rm-deep/SKILL.md", env.notes), "---\nname: rm-deep\ndescription: Removable\nversion: 1\ncreated_by: user\nstatus: active\n---\n\n# R\n")
	skills_snapshot_reset_for_test()
	rm := sa_obj(t, run_command(Skill_Remove{kind = "deckhand", name = "rm-deep"}, ui))
	id := sa_str(rm, "backup_id")
	broot := adoption_backups_root(context.temp_allocator)
	sa_write(fmt.tprintf("%s/leaf.txt", deep(fmt.tprintf("%s/%s/payload/rm-deep", broot, id), 22)), "deep\n")
	sa_write(fmt.tprintf("%s/leaf.txt", deep(fmt.tprintf("%s/.purge-rm_old0001", broot), 18)), "old\n")
	o = sa_obj(t, run_command(Adoption_Purge{id = id}, ui))
	testing.expect_value(t, sa_str(o, "id"), id)
	testing.expect(t, !os.exists(fmt.tprintf("%s/%s", broot, id)), "deep backup deleted")
	testing.expect(t, !sa_dot_purge_left(broot), "no .purge- folder left in adoption-backups")

	// a read-only folder in the skill (a package cache's 0555, or 0500) is made writable and emptied
	sa_write(fmt.tprintf("%s/ro-sk/SKILL.md", skills), "---\nname: ro-sk\ndescription: Read-only parts\nversion: 1\ncreated_by: user\nstatus: archived\n---\n\n# R\n")
	Ro_Case :: struct {
		name: string,
		mode: posix.mode_t,
	}
	ro_cases := [2]Ro_Case{{"r555", {.IRUSR, .IXUSR, .IRGRP, .IXGRP, .IROTH, .IXOTH}}, {"r500", {.IRUSR, .IXUSR}}}
	for c in ro_cases {
		outer := fmt.tprintf("%s/ro-sk/%s", skills, c.name)
		inner := fmt.tprintf("%s/inner", outer)
		sa_write(fmt.tprintf("%s/f.txt", inner), "x\n")
		posix.chmod(strings.clone_to_cstring(inner, context.temp_allocator), c.mode)
		posix.chmod(strings.clone_to_cstring(outer, context.temp_allocator), c.mode)
	}
	skills_snapshot_reset_for_test()
	_ = sa_obj(t, run_command(Skill_Purge{name = "ro-sk"}, ui))
	testing.expect(t, !os.exists(fmt.tprintf("%s/ro-sk", skills)), "read-only parts: the skill is gone")
	testing.expect(t, !sa_dot_purge_left(skills), "read-only parts: nothing left behind")

	// files that cannot be removed (another user's, an immutable one: refused here through the
	// test hook): the reply says the skill is deleted and what stayed
	sa_write(fmt.tprintf("%s/stuck-sk/SKILL.md", skills), "---\nname: stuck-sk\ndescription: Stuck\nversion: 1\ncreated_by: user\nstatus: archived\n---\n\n# S\n")
	sa_write(fmt.tprintf("%s/stuck-sk/ro/keep-me.txt", skills), "x\n")
	purge_test_refuse = "/keep-me.txt"
	skills_snapshot_reset_for_test()
	r := run_command(Skill_Purge{name = "stuck-sk"}, ui)
	purge_test_refuse = ""
	testing.expectf(t, !r.ok && strings.contains(r.error, "was deleted") && strings.contains(r.error, ".purge-"), "honest about what stayed: ok=%v %q", r.ok, r.error)
	testing.expect(t, !os.exists(fmt.tprintf("%s/stuck-sk", skills)), "out of the list")
	testing.expect(t, sa_dot_purge_left(skills), "what could not be removed stays in a .purge- folder")
	// the next purge sweeps it
	sa_write(fmt.tprintf("%s/next-sk/SKILL.md", skills), "---\nname: next-sk\ndescription: Next\nversion: 1\ncreated_by: user\nstatus: archived\n---\n\n# N\n")
	skills_snapshot_reset_for_test()
	_ = sa_obj(t, run_command(Skill_Purge{name = "next-sk"}, ui))
	testing.expect(t, !sa_dot_purge_left(skills), "swept at the next purge")
}
