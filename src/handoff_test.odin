package main

// "New session on <machine>…" (ui_handoff.odin, core/handoff.odin): a local project's matches on
// the machines online now, by exact folder name; the rows in the project's, session's and open
// row's menus; choosing one does what that project's "+ New session" does, with only its packed
// id; a hostile remote name is drawn cleaned and can't match through its control characters.

import "base:runtime"
import "core:strings"
import "core:testing"
import "core"

@(private = "file")
Fixture :: struct {
	r3, r4, r5: core.State,
	m3, m4, m5: core.Machine_Mirror,
}

@(private = "file")
NUC_CHECKS := [2]core.Machine_Check{{id = "pi", state = .Ok}, {id = "claude", state = .Ok}}

@(private = "file")
remote_project :: proc(r: ^core.State, id: u64, cwd: string) {
	append(&r.projects, core.Project{id = id, group = .Projects, cwd = strings.clone(cwd), label = strings.clone(cwd)})
}

// This Mac's project 1 (".../code/api"), its Chats; nuc (3, online) with api once and one
// unrelated; box (4, online) with api twice, an "API" and a hostile "a\x1bpi"; old (5, offline)
// with api.
@(private = "file")
setup :: proc(f: ^Fixture) {
	state^ = core.State{}
	state.settings.remote_machines = true
	state.layout.left_open, state.layout.left_width, state.layout.left_tab = true, 400, .Sessions
	append(&state.projects, core.Project{id = 1, group = .Projects, cwd = strings.clone("/Users/me/code/api"), label = strings.clone("code/api")})
	append(&state.projects, core.Project{id = 2, group = .Chats, cwd = strings.clone("/Users/me/chats/api"), label = strings.clone("api")})
	state.selected_project = 1
	state.machines = make([]core.Machine_View, 3)
	state.machines[0] = {no = 3, name = "nuc", target = "me@nuc", status = .Online, core_run = "r-nuc-1", checklist = NUC_CHECKS[:]}
	state.machines[1] = {no = 4, name = "box", target = "me@box", status = .Online, core_run = "r-box-1"}
	state.machines[2] = {no = 5, name = "old", target = "old", status = .Offline}
	remote_project(&f.r3, 7, "/home/me/src/api")
	remote_project(&f.r3, 8, "/home/me/src/web")
	remote_project(&f.r4, 7, "/home/me/work/api")
	remote_project(&f.r4, 8, "/srv/api")
	remote_project(&f.r4, 9, "/home/me/API")
	remote_project(&f.r4, 10, "/home/me/a\x1bpi‮")
	remote_project(&f.r5, 7, "/home/me/api")
	core.mirror_merge(3, &f.r3, &f.m3)
	core.mirror_merge(4, &f.r4, &f.m4)
	core.mirror_merge(5, &f.r5, &f.m5)
}

@(private = "file")
teardown :: proc(f: ^Fixture) {
	core.inbox_drain()
	if menu.open do menu_close()
	for no in ([]u64{3, 4, 5}) do core.mirror_unmerge(no)
	core.mirror_free(&f.m3)
	core.mirror_free(&f.m4)
	core.mirror_free(&f.m5)
	core.replica_free(&f.r3, runtime.heap_allocator())
	core.replica_free(&f.r4, runtime.heap_allocator())
	core.replica_free(&f.r5, runtime.heap_allocator())
	toast_clear()
	state^ = core.State{}
}

@(private = "file")
pid :: proc(no, id: u64) -> u64 {
	p, _ := core.id_pack(no, id)
	return p
}

@(private = "file")
labels :: proc(items: []core.Menu_Item) -> string {
	b := strings.builder_make(context.temp_allocator)
	for it, i in items {
		if i > 0 do strings.write_byte(&b, '|')
		strings.write_string(&b, it.sep ? "-" : it.label)
	}
	return strings.to_string(b)
}

@(private = "file")
handoff_rows :: proc() -> string {
	b := strings.builder_make(context.temp_allocator)
	for it in menu_items() do if strings.has_prefix(it.label, "New session on ") {
		if strings.builder_len(b) > 0 do strings.write_byte(&b, '|')
		strings.write_string(&b, it.label)
	}
	return strings.to_string(b)
}

@(test)
handoff_matching :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f: Fixture
	setup(&f)
	defer teardown(&f)

	// exact folder name, online machines only (old's api is not offered), in the machines' order;
	// box has two: each with its folder there; "API" and the hostile one don't match
	got := core.handoff_targets(1)
	testing.expect_value(t, len(got), 3)
	if len(got) == 3 {
		testing.expect_value(t, got[0].label, "New session on nuc in api")
		testing.expect_value(t, got[0].project_id, pid(3, 7))
		testing.expect_value(t, got[1].label, "New session on box in api (~/work/api)")
		testing.expect_value(t, got[1].project_id, pid(4, 7))
		testing.expect_value(t, got[2].label, "New session on box in api (/srv/api)")
		testing.expect_value(t, got[2].project_id, pid(4, 8))
	}
	// Chats, another machine's project, and an unknown id: nothing
	testing.expect_value(t, len(core.handoff_targets(2)), 0)
	testing.expect_value(t, len(core.handoff_targets(pid(3, 7))), 0)
	testing.expect_value(t, len(core.handoff_targets(99)), 0)
	// no project of that name anywhere online: no rows
	state.projects[0].cwd = strings.clone("/Users/me/code/garden")
	testing.expect_value(t, len(core.handoff_targets(1)), 0)
	state.projects[0].cwd = strings.clone("/Users/me/code/api")
	// both online machines offline: none
	state.machines[0].status, state.machines[1].status = .Offline, .Connecting
	testing.expect_value(t, len(core.handoff_targets(1)), 0)
	state.machines[0].status, state.machines[1].status = .Online, .Online
	// Machines over SSH off: none
	state.settings.remote_machines = false
	testing.expect_value(t, len(core.handoff_targets(1)), 0)
	state.settings.remote_machines = true

	// the hostile name: mirrored cleaned (no control or bidi character left), and it does not
	// become "api"; the folder shortened
	hostile := core.find_project(pid(4, 10))
	if testing.expect(t, hostile != nil, "mirrored") {
		for r in hostile.cwd do testing.expectf(t, r >= 0x20 && r != 0x7f && r != 0x202e, "cleaned: %q", hostile.cwd)
		testing.expect(t, core.handoff_name(hostile.cwd) != "api", hostile.cwd)
	}
	testing.expect_value(t, core.handoff_short("/home/me", "me"), "~")
	testing.expect_value(t, core.handoff_short("/Users/me/x/y", "me"), "~/x/y")
	testing.expect_value(t, core.handoff_short("/root/api", "root"), "~/api")
	testing.expect_value(t, core.handoff_short("/opt/api", "me"), "/opt/api")
	// only the home of the user its link logs in as; not known: in full
	testing.expect_value(t, core.handoff_short("/home/alice/api", "me"), "/home/alice/api")
	testing.expect_value(t, core.handoff_short("/home/mex/api", "me"), "/home/mex/api")
	testing.expect_value(t, core.handoff_short("/home/me/api", ""), "/home/me/api")
	testing.expect_value(t, core.handoff_short("/root/api", "me"), "/root/api")
	testing.expect_value(t, core.handoff_name("/"), "")
	testing.expect_value(t, core.handoff_name(""), "")
}

// Several on a machine stay told apart: another user's home in full, a long folder cut in its
// middle (both ends kept).
@(test)
handoff_folders_distinct :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f: Fixture
	setup(&f)
	defer teardown(&f)
	core.mirror_unmerge(4)
	clear(&f.r4.projects)
	long := strings.concatenate({"/srv/", strings.repeat("deep/", 30, context.temp_allocator), "end/api"}, context.temp_allocator)
	remote_project(&f.r4, 20, "/home/me/work/api")
	remote_project(&f.r4, 21, "/home/alice/work/api")
	remote_project(&f.r4, 22, long)
	core.mirror_merge(4, &f.r4, &f.m4)

	got := core.handoff_targets(1)
	testing.expect_value(t, len(got), 4)
	if len(got) != 4 do return
	testing.expect_value(t, got[1].label, "New session on box in api (~/work/api)")
	testing.expect_value(t, got[2].label, "New session on box in api (/home/alice/work/api)")
	l := got[3].label
	testing.expectf(t, strings.has_prefix(l, "New session on box in api (/srv/deep/") && strings.has_suffix(l, "/end/api)") && strings.contains(l, "…") && len(l) < 100, "middle-clipped: %q", l)
	// the link's user not known (an ssh config name): every folder in full
	state.machines[1].target = "box"
	got = core.handoff_targets(1)
	testing.expect_value(t, got[1].label, "New session on box in api (/home/me/work/api)")
}
