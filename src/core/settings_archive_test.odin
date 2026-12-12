package core

// The Settings polish's permanent deletes (v0.23.1): what a transcript cannot set up. The rest is
// tests/cmd/settings_archive.cmd (skill_purge, adoption_purge), settings_archive_profiles.cmd
// (subagent_profile_archive / subagent_profile_purge) and projects_forget.cmd
// (projects_forget_missing, Settings.forgotten_projects; the in-memory added time a rescan carries
// is the test below).

import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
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
sa_dot_purge_left :: proc(dir: string) -> bool {
	entries, _ := os.read_all_directory_by_path(dir, context.temp_allocator)
	for e in entries do if strings.has_prefix(e.name, ".purge-") do return true
	return false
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

// Delete permanently leaves a ledger snapshot another entry still refers to (the transcripts show
// a purge's own snapshots going).
@(test)
purge_keeps_a_shared_ledger_snapshot :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	defer free_all(context.temp_allocator)
	env := ir_env_begin(t, "purge-snaps")
	defer ir_env_end(&env)
	ui := Caller{kind = .UI}
	backups := fmt.tprintf("%s/ledger-backups", env.data_root)

	tk_write(fmt.tprintf("%s/skills/keep-sk/SKILL.md", env.notes), "---\nname: keep-sk\ndescription: Keep\nversion: 1\ncreated_by: user\nstatus: active\n---\n\n# K\n")
	skills_snapshot_reset_for_test()
	aw, _ := skill_write_apply(Skill_Write{op = "archive", name = "keep-sk", expected_version = 1}, ui)
	testing.expectf(t, aw.ok, "archive: %s", aw.error)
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
}

// A purge removes a tree of any depth, sweeps .purge-* left by an earlier one, and says so when
// files stay behind.
@(test)
purge_removes_deep_trees_and_leftovers :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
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
	tk_write(fmt.tprintf("%s/deep-sk/SKILL.md", skills), "---\nname: deep-sk\ndescription: Deep\nversion: 1\ncreated_by: user\nstatus: archived\n---\n\n# D\n")
	tk_write(fmt.tprintf("%s/leaf.txt", deep(fmt.tprintf("%s/deep-sk", skills), 24)), "deep\n")
	// left by an earlier purge (a crash between the rename and the delete), deep too
	tk_write(fmt.tprintf("%s/leaf.txt", deep(fmt.tprintf("%s/.purge-skold", skills), 20)), "old\n")
	skills_snapshot_reset_for_test()
	o := sa_obj(t, run_command(Skill_Purge{name = "deep-sk"}, ui))
	testing.expect_value(t, sa_str(o, "name"), "deep-sk")
	testing.expect(t, !os.exists(fmt.tprintf("%s/deep-sk", skills)), "deep skill deleted")
	testing.expect(t, !sa_dot_purge_left(skills), "no .purge- folder left, the old one included")

	// adoption backups: a deep payload and an old leftover
	tk_write(fmt.tprintf("%s/skills/rm-deep/SKILL.md", env.notes), "---\nname: rm-deep\ndescription: Removable\nversion: 1\ncreated_by: user\nstatus: active\n---\n\n# R\n")
	skills_snapshot_reset_for_test()
	rm := sa_obj(t, run_command(Skill_Remove{kind = "deckhand", name = "rm-deep"}, ui))
	id := sa_str(rm, "backup_id")
	broot := adoption_backups_root(context.temp_allocator)
	tk_write(fmt.tprintf("%s/leaf.txt", deep(fmt.tprintf("%s/%s/payload/rm-deep", broot, id), 22)), "deep\n")
	tk_write(fmt.tprintf("%s/leaf.txt", deep(fmt.tprintf("%s/.purge-rm_old0001", broot), 18)), "old\n")
	o = sa_obj(t, run_command(Adoption_Purge{id = id}, ui))
	testing.expect_value(t, sa_str(o, "id"), id)
	testing.expect(t, !os.exists(fmt.tprintf("%s/%s", broot, id)), "deep backup deleted")
	testing.expect(t, !sa_dot_purge_left(broot), "no .purge- folder left in adoption-backups")

	// a read-only folder in the skill (a package cache's 0555, or 0500) is made writable and emptied
	tk_write(fmt.tprintf("%s/ro-sk/SKILL.md", skills), "---\nname: ro-sk\ndescription: Read-only parts\nversion: 1\ncreated_by: user\nstatus: archived\n---\n\n# R\n")
	Ro_Case :: struct {
		name: string,
		mode: posix.mode_t,
	}
	ro_cases := [2]Ro_Case{{"r555", {.IRUSR, .IXUSR, .IRGRP, .IXGRP, .IROTH, .IXOTH}}, {"r500", {.IRUSR, .IXUSR}}}
	for c in ro_cases {
		outer := fmt.tprintf("%s/ro-sk/%s", skills, c.name)
		inner := fmt.tprintf("%s/inner", outer)
		tk_write(fmt.tprintf("%s/f.txt", inner), "x\n")
		posix.chmod(strings.clone_to_cstring(inner, context.temp_allocator), c.mode)
		posix.chmod(strings.clone_to_cstring(outer, context.temp_allocator), c.mode)
	}
	skills_snapshot_reset_for_test()
	_ = sa_obj(t, run_command(Skill_Purge{name = "ro-sk"}, ui))
	testing.expect(t, !os.exists(fmt.tprintf("%s/ro-sk", skills)), "read-only parts: the skill is gone")
	testing.expect(t, !sa_dot_purge_left(skills), "read-only parts: nothing left behind")

	// files that cannot be removed (another user's, an immutable one: refused here through the
	// test hook): the reply says the skill is deleted and what stayed
	tk_write(fmt.tprintf("%s/stuck-sk/SKILL.md", skills), "---\nname: stuck-sk\ndescription: Stuck\nversion: 1\ncreated_by: user\nstatus: archived\n---\n\n# S\n")
	tk_write(fmt.tprintf("%s/stuck-sk/ro/keep-me.txt", skills), "x\n")
	purge_test_refuse = "/keep-me.txt"
	skills_snapshot_reset_for_test()
	r := run_command(Skill_Purge{name = "stuck-sk"}, ui)
	purge_test_refuse = ""
	testing.expectf(t, !r.ok && strings.contains(r.error, "was deleted") && strings.contains(r.error, ".purge-"), "honest about what stayed: ok=%v %q", r.ok, r.error)
	testing.expect(t, !os.exists(fmt.tprintf("%s/stuck-sk", skills)), "out of the list")
	testing.expect(t, sa_dot_purge_left(skills), "what could not be removed stays in a .purge- folder")
	// the next purge sweeps it
	tk_write(fmt.tprintf("%s/next-sk/SKILL.md", skills), "---\nname: next-sk\ndescription: Next\nversion: 1\ncreated_by: user\nstatus: archived\n---\n\n# N\n")
	skills_snapshot_reset_for_test()
	_ = sa_obj(t, run_command(Skill_Purge{name = "next-sk"}, ui))
	testing.expect(t, !sa_dot_purge_left(skills), "swept at the next purge")
}

// A rescan lists a forgotten project whose folder is back with its added time (in memory only: not
// saved, so a restore cannot show it; the sidebar orders projects by it): the scan's own row gets it,
// and a hand-added one the scan does not find comes back with it.
@(test)
projects_drop_forgotten_keeps_added :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	root := tk_dir(t, "forget-added")
	hand, named := fmt.aprintf("%s/hand", root), fmt.aprintf("%s/named", root)
	os.make_directory_all(hand)
	os.make_directory_all(named)
	t0, t1 := time.from_nanoseconds(1_700_000_000_000_000_000), time.from_nanoseconds(1_700_000_100_000_000_000)
	append(&state.settings.forgotten_projects, Forgotten_Project{cwd = strings.clone(hand), name = strings.clone("Mine"), by_hand = true, added = t0})
	append(&state.settings.forgotten_projects, Forgotten_Project{cwd = strings.clone(named), added = t1})
	scan: [dynamic]Project
	append(&scan, Project{id = 900, cwd = named, label = "named"}) // the scan found it again (its sessions)
	projects_drop_forgotten(&scan)
	testing.expect_value(t, len(state.settings.forgotten_projects), 0)
	testing.expect_value(t, len(scan), 2)
	for p in scan {
		if p.cwd == hand do testing.expect(t, p.added == t0 && p.by_hand && p.name == "Mine", "the hand-added one: its added time")
		if p.cwd == named do testing.expect(t, p.added == t1, "the scan's row: its added time")
	}
}

@(test)
purge_profile_refuses_before_deleting_archive :: proc(t: ^testing.T) {
	read :: proc(path: string) -> string {
		b, _ := os.read_entire_file(path, context.temp_allocator)
		return string(b)
	}
	context.allocator = tk_atlas_lock(t)
	env := ir_env_begin(t, "profile-admission")
	defer ir_env_end(&env)
	active := fmt.tprintf("%s/instructions/agents/example.md", env.notes)
	archive := fmt.tprintf("%s/instructions/agents/.archived/example.md", env.notes)
	testing.expect(t, tk_write(active, "original"))
	cmd := Subagent_Profile_Archive{role = "example", archived = true}
	ledger_sync_fail_hook = proc() -> bool {return true}
	refused := run_command(cmd, {kind = .UI})
	ledger_sync_fail_hook = nil
	testing.expect(t, !refused.ok && read(active) == "original" && !os.exists(fmt.tprintf("%s/instructions/agents/.archived", env.notes)), refused.error)
	r := run_command(cmd, {kind = .UI})
	if !testing.expect(t, r.ok, r.error) do return
	body, _ := strings.replace(read(ledger_file_path()), `"next_change_id":1`, `"next_change_id":9223372036854775807`, 1, context.temp_allocator)
	testing.expect(t, tk_write(ledger_file_path(), body))
	ledger_reset(env.data_root)
	purged := run_command(Subagent_Profile_Purge{role = "example"}, {kind = .UI})
	testing.expect(t, !purged.ok && read(ledger_file_path()) == body)
	testing.expect_value(t, read(archive), "original")
}

@(private = "file")
sa_occupied: string

@(test)
archive_manifest_failure_and_rejected_restore_preserve_payload :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	env := ir_env_begin(t, "archive-retry")
	defer ir_env_end(&env)
	ui := Caller{kind = .UI}
	file := fmt.tprintf("%s/skills/example/SKILL.md", env.notes)
	text := "---\nname: example\ndescription: Example\nversion: 1\ncreated_by: user\nstatus: active\n---\n\n# Original\n"
	testing.expect(t, tk_write(file, text))
	removed := run_command(Skill_Remove{kind = "deckhand", name = "example"}, ui)
	if !testing.expect(t, removed.ok, removed.error) do return
	id := json_path(removed.data, "backup_id")
	payload := fmt.tprintf("%s/%s/payload/example/SKILL.md", adoption_backups_root(), id)
	testing.expect(t, tk_write(file, "replacement"))
	ledger_write_fail_hook = proc() -> bool {return true}
	r := run_command(Adoption_Restore{id = id, force_overwrite = true}, ui)
	ledger_write_fail_hook = nil
	b, _ := os.read_entire_file(file, context.temp_allocator)
	testing.expect(t, !r.ok && os.exists(payload) && string(b) == "replacement")
	testing.expect(t, tk_write(file, text))
	sa_occupied = file
	defer sa_occupied = ""
	memory_write_set_fail_hook(proc(path: string) -> bool {
		if !strings.has_suffix(path, "/manifest.json") do return false
		_ = tk_write(sa_occupied, "new occupant")
		return true
	})
	defer memory_write_set_fail_hook(nil)
	r = run_command(Skill_Remove{kind = "deckhand", name = "example"}, ui)
	testing.expect(t, !r.ok && strings.contains(r.error, "payload"), r.error)
	b, _ = os.read_entire_file(file, context.temp_allocator)
	testing.expect_value(t, string(b), "new occupant")
	entries, _ := os.read_all_directory_by_path(adoption_backups_root(), context.temp_allocator)
	kept := false
	for e in entries {
		if e.name == id do continue
		p := fmt.tprintf("%s/%s/payload/example/SKILL.md", adoption_backups_root(), e.name)
		bytes, _ := os.read_entire_file(p, context.temp_allocator)
		if string(bytes) == text do kept = true
	}
	testing.expect(t, kept, "original payload must survive an occupied reverse destination")
}

@(test)
purge_rejected_drop_is_not_sweepable_trash :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	env := ir_env_begin(t, "rejected-purge")
	defer ir_env_end(&env)
	root := fmt.tprintf("%s/skills", env.notes)
	sa_occupied = fmt.tprintf("%s/first/SKILL.md", root)
	defer sa_occupied = ""
	body := "---\nname: first\ndescription: Archive\nversion: 1\ncreated_by: user\nstatus: archived\n---\n\n# First\n"
	testing.expect(t, tk_write(sa_occupied, body))
	_, tracked, why := ledger_record_internal("skill:first", .Skill, sa_occupied, "user", "", "")
	testing.expect(t, tracked, why)
	ledger_write_fail_hook = proc() -> bool {
		_ = tk_write(sa_occupied, "new occupant")
		return true
	}
	ui := Caller{kind = .UI}
	r := run_command(Skill_Purge{name = "first"}, ui)
	ledger_write_fail_hook = nil
	testing.expect(t, !r.ok)
	testing.expect(t, tk_write(fmt.tprintf("%s/other/SKILL.md", root), body))
	testing.expect(t, run_command(Skill_Purge{name = "other"}, ui).ok)
	entries, _ := os.read_all_directory_by_path(root, context.temp_allocator)
	kept := false
	for e in entries {
		b, _ := os.read_entire_file(fmt.tprintf("%s/%s/SKILL.md", root, e.name), context.temp_allocator)
		if string(b) == body && strings.contains(r.error, e.name) do kept = true
	}
	testing.expect(t, kept, "report and retain an unconfirmed original across unrelated purges")
}

@(test)
purge_staged_change_and_uncertain_publication_retain_originals :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	env := ir_env_begin(t, "staged-purge")
	defer ir_env_end(&env)
	sa_occupied = fmt.tprintf("%s/skills", env.notes)
	defer sa_occupied = ""
	ui := Caller{kind = .UI}
	for name in ([]string{"edited", "uncertain"}) {
		file := fmt.tprintf("%s/%s/SKILL.md", sa_occupied, name)
		text := fmt.tprintf("---\nname: %s\ndescription: Archive\nversion: 1\ncreated_by: user\nstatus: archived\n---\n\n# Original\n", name)
		testing.expect(t, tk_write(file, text))
		_, tracked, why := ledger_record_internal(fmt.tprintf("skill:%s", name), .Skill, file, "user", "", "")
		testing.expect(t, tracked, why)
		if name == "edited" {
			ledger_write_fail_hook = proc() -> bool {
				entries, _ := os.read_all_directory_by_path(sa_occupied, context.temp_allocator)
				for e in entries {
					if strings.has_prefix(e.name, ".") do _ = tk_write(fmt.tprintf("%s/%s/SKILL.md", sa_occupied, e.name), "locked replacement")
				}
				return false
			}
		} else {
			ledger_sync_fail_hook = proc() -> bool {return true}
		}
		r := run_command(Skill_Purge{name = name, expected_version = 1}, ui)
		ledger_write_fail_hook = nil
		ledger_sync_fail_hook = nil
		testing.expect(t, !r.ok)
		entries, _ := os.read_all_directory_by_path(sa_occupied, context.temp_allocator)
		kept := false
		for e in entries {
			body, _ := os.read_entire_file(fmt.tprintf("%s/%s/SKILL.md", sa_occupied, e.name), context.temp_allocator)
			if string(body) == (name == "edited" ? "locked replacement" : text) && strings.contains(r.error, e.name) do kept = true
		}
		testing.expect(t, kept, r.error)
	}
}

@(test)
skill_uncertain_remove_and_restore_refresh_harness_exports :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	env := ir_env_begin(t, "uncertain-export")
	defer ir_env_end(&env)
	ui := Caller{kind = .UI}
	file := fmt.tprintf("%s/skills/example/SKILL.md", env.notes)
	export := fmt.tprintf("%s/pi/example/SKILL.md", skills_harness_export_root())
	testing.expect(t, tk_write(file, "---\nname: example\ndescription: Example\nversion: 1\ncreated_by: user\nstatus: active\n---\n\n# Example\n"))
	_, tracked, why := ledger_record_internal("skill:example", .Skill, file, "user", "", "")
	if !testing.expect(t, tracked, why) do return
	_, _ = skills_sync_harnesses()
	if !testing.expect(t, os.exists(export)) do return
	ledger_sync_fail_hook = proc() -> bool {return true}
	defer ledger_sync_fail_hook = nil
	r := run_command(Skill_Remove{kind = "deckhand", name = "example"}, ui)
	testing.expect(t, !r.ok && !os.exists(file) && !os.exists(export), r.error)
	entries, _ := os.read_all_directory_by_path(adoption_backups_root(), context.temp_allocator)
	if !testing.expect(t, len(entries) == 1) do return
	r = run_command(Adoption_Restore{id = entries[0].name}, ui)
	testing.expect(t, !r.ok && strings.contains(r.error, "completion uncertain") && os.exists(file) && os.exists(export), r.error)
}
