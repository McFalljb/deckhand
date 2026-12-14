package core

// Installed cores (core_versions.odin): current and previous switched by rename, and what is
// collected (nothing current, previous or named by a running process's command line).

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:testing"
import "core:time"

@(test)
core_versions_current_previous_collect :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	vdir := fmt.tprintf("%s/dkcv-%d/core", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	defer remove_tree(vdir[:len(vdir) - len("/core")])
	for k in ([]string{"0.1.7-aaaaaaaaaaaa", "0.1.8-bbbbbbbbbbbb", "dev-cccccccccccc", "5-c0123456789ab", "dev-dddddddddddd"}) {
		testing.expect_value(t, os.make_directory_all(fmt.tprintf("%s/%s", vdir, k)), nil)
	}
	testing.expect_value(t, core_make_current(vdir, "0.1.7-aaaaaaaaaaaa"), "")
	testing.expect_value(t, core_link_read(vdir, CORE_CURRENT), "0.1.7-aaaaaaaaaaaa")
	testing.expect_value(t, core_link_read(vdir, CORE_PREVIOUS), "")
	testing.expect_value(t, core_make_current(vdir, "0.1.8-bbbbbbbbbbbb"), "")
	testing.expect_value(t, core_make_current(vdir, "0.1.8-bbbbbbbbbbbb"), "") // again: previous stays
	testing.expect_value(t, core_link_read(vdir, CORE_CURRENT), "0.1.8-bbbbbbbbbbbb")
	testing.expect_value(t, core_link_read(vdir, CORE_PREVIOUS), "0.1.7-aaaaaaaaaaaa")
	// a holder runs from an old A-style dir; a pi tab has an extension from dev-ccc
	in_use := fmt.tprintf("/x/y\n%s/5-c0123456789ab/Deckhand Core.app/Contents/MacOS/deckhand-core hold --run r\nnode pi -e %s/dev-cccccccccccc/Deckhand Core.app/Contents/Resources/integrations/pi/x.ts\n", vdir, vdir)
	core_collect(vdir, "?") // ps failed: nothing goes
	testing.expect(t, os.is_dir(fmt.tprintf("%s/dev-dddddddddddd", vdir)))
	core_collect(vdir, in_use)
	for k in ([]string{"0.1.7-aaaaaaaaaaaa", "0.1.8-bbbbbbbbbbbb", "dev-cccccccccccc", "5-c0123456789ab"}) {
		testing.expectf(t, os.is_dir(fmt.tprintf("%s/%s", vdir, k)), "%s was collected", k)
	}
	testing.expect(t, !os.is_dir(fmt.tprintf("%s/dev-dddddddddddd", vdir)), "an unused version was kept")
	testing.expect_value(t, core_link_read(vdir, CORE_CURRENT), "0.1.8-bbbbbbbbbbbb") // the links stay
	// a link that is not one path element is not followed
	os.remove(fmt.tprintf("%s/%s", vdir, CORE_PREVIOUS))
	os.symlink("../../etc", fmt.tprintf("%s/%s", vdir, CORE_PREVIOUS))
	testing.expect_value(t, core_link_read(vdir, CORE_PREVIOUS), "")
}

// The versions the core's pi tabs load the integration from stay (keep); while a pi tab whose folder
// is not known runs (adopted from an older core), nothing goes; current and previous always stay.
@(test)
core_collect_keeps_pi_tab_versions :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	vdir := fmt.tprintf("%s/dkck-%d/core", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	defer remove_tree(vdir[:len(vdir) - len("/core")])
	tab, unused, prev, cur := "0.1.0-aaaaaaaaaaaa", "0.0.9-dddddddddddd", "0.2.0-bbbbbbbbbbbb", "0.3.0-cccccccccccc"
	for k in ([]string{tab, unused, prev, cur}) do testing.expect_value(t, os.make_directory_all(fmt.tprintf("%s/%s", vdir, k)), nil)
	testing.expect_value(t, core_make_current(vdir, prev), "")
	testing.expect_value(t, core_make_current(vdir, cur), "")
	b, ok := core_key_build(tab)
	testing.expect(t, ok && b == 0xaaaaaaaaaaaa, "the build of a key")
	core_collect(vdir, "", {b}, unknown = true) // a pi tab from an older core: nothing goes
	for k in ([]string{tab, unused, prev, cur}) do testing.expectf(t, os.is_dir(fmt.tprintf("%s/%s", vdir, k)), "%s was collected with an unknown tab", k)
	core_collect(vdir, "", {b})
	for k in ([]string{tab, prev, cur}) do testing.expectf(t, os.is_dir(fmt.tprintf("%s/%s", vdir, k)), "%s was collected", k)
	testing.expect(t, !os.is_dir(fmt.tprintf("%s/%s", vdir, unused)), "an unused version was kept")
	core_collect(vdir, "") // the tab closed: its version goes
	testing.expect(t, !os.is_dir(fmt.tprintf("%s/%s", vdir, tab)), "a version no tab uses was kept")
	for k in ([]string{prev, cur}) do testing.expectf(t, os.is_dir(fmt.tprintf("%s/%s", vdir, k)), "%s was collected", k)
	// not keys: no build
	for k in ([]string{"dev", "0.1.0-AAAAAAAAAAAA", "0.1.0-aaaaaaaaaaa", "x-000000000000", CORE_CURRENT}) {
		_, kok := core_key_build(k)
		testing.expectf(t, !kok, "%s has no build", k)
	}
}

// After the flip's move (data_dir_move: …/pi-desk renamed to …/Deckhand, a link back), a process
// started before it names its install dir by the old path: kept. A pi-desk that is a folder of
// its own (not the move's link) is another data dir: what it names never keeps a version here.
@(test)
core_collect_through_old_link :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	home := fmt.tprintf("/tmp/dkcl-%d", time.now()._nsec % 1_000_000_000)
	defer remove_tree(home)
	new, old := data_dir_names(home)
	vdir := fmt.tprintf("%s/core", new)
	cur, running := "0.3.0-cccccccccccc", "0.1.0-aaaaaaaaaaaa"
	for k in ([]string{cur, running}) do testing.expect_value(t, os.make_directory_all(fmt.tprintf("%s/%s", vdir, k)), nil)
	testing.expect_value(t, core_make_current(vdir, cur), "")
	in_use := fmt.tprintf("%s/core/%s/Deckhand Core.app/Contents/MacOS/deckhand-core hold --run r\n", old, running)
	// old is a folder of its own: not this data dir's name
	testing.expect_value(t, os.make_directory_all(old), nil)
	testing.expect_value(t, data_dir_old_link(new), "")
	os.remove(old)
	when ODIN_OS == .Darwin {
		testing.expect(t, os.symlink(new, old) == nil, "the move's link")
		testing.expect_value(t, data_dir_old_link(new), old)
		testing.expect_value(t, data_dir_old_link(old), "") // only the new name has an old one
		core_collect(vdir, in_use)
		testing.expect(t, os.is_dir(fmt.tprintf("%s/%s", vdir, running)), "a version a pre-move process runs from (named by the old path) was collected")
		os.remove(old)
	}
	core_collect(vdir, in_use) // no link: the old path is not this data dir's
	testing.expect(t, !os.is_dir(fmt.tprintf("%s/%s", vdir, running)), "another data dir's command line kept a version")
	testing.expect(t, os.is_dir(fmt.tprintf("%s/%s", vdir, cur)), "current was collected")
}

// An install holds <vdir>/.install.lock from before its version's folder is made until current
// points at it: a collection that finds the lock taken removes nothing (it would take the new
// folder for an unused one), and the next collection does its work.
@(test)
core_collect_skips_while_installing :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	vdir := fmt.tprintf("%s/dkci-%d/core", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	defer remove_tree(vdir[:len(vdir) - len("/core")])
	cur, fresh := "0.3.0-cccccccccccc", "0.4.0-dddddddddddd"
	testing.expect_value(t, os.make_directory_all(fmt.tprintf("%s/%s", vdir, cur)), nil)
	testing.expect_value(t, core_make_current(vdir, cur), "")
	nobody :: proc() -> string {return ""}
	install := core_install_lock(vdir, wait = true)
	testing.expect(t, install >= 0, "the install's lock")
	testing.expect_value(t, os.make_directory_all(fmt.tprintf("%s/%s", vdir, fresh)), nil) // made, not current yet
	testing.expect(t, !core_collect_locked(vdir, nil, nobody), "a collection during an install")
	testing.expect(t, os.is_dir(fmt.tprintf("%s/%s", vdir, fresh)), "a collection removed an install under way")
	core_install_unlock(install)
	testing.expect(t, core_collect_locked(vdir, nil, nobody), "a collection after it")
	testing.expect(t, !os.is_dir(fmt.tprintf("%s/%s", vdir, fresh)), "an unused version was kept") // never made current: unused
	testing.expect(t, os.is_dir(fmt.tprintf("%s/%s", vdir, cur)), "current was collected")
	testing.expect(t, os.is_file(fmt.tprintf("%s/%s", vdir, CORE_INSTALL_LOCK)), "the lock file stays (never a version)")
}

// Only a core run from an installed version's folder collects (core_collect_after_adopt).
@(test)
core_collect_only_installed :: proc(t: ^testing.T) {
	v := "/d/core"
	testing.expect(t, core_runs_installed("/d/core/0.3.0-cccccccccccc/Deckhand Core.app/Contents/MacOS/deckhand-core-serve", v), "macOS")
	testing.expect(t, core_runs_installed("/d/core/dev-cccccccccccc/deckhand-core-serve", v), "Linux, a development version")
	for exe in ([]string{
		"", "/Applications/Deckhand.app/Contents/Helpers/Deckhand Core.app/Contents/MacOS/deckhand-core-serve", // a bare or app-bundled build
		"/d/core/deckhand-core-serve", "/d/core/current/deckhand-core-serve", "/d/core/notakey/deckhand-core-serve",
		"/d/core2/0.3.0-cccccccccccc/deckhand-core-serve", "/d/core/0.3.0-cccccccccccc",
	}) {
		testing.expectf(t, !core_runs_installed(exe, v), "not installed: %q", exe)
	}
	testing.expect(t, !core_runs_installed("/d/core/0.3.0-cccccccccccc/x", ""), "no data dir")
}

// Where pi tabs get the integration from (pi_integration_link_of): through core/current when the
// running core is the version current points at, else its own folder (previous: Use previous
// core), and any other folder (a bare or development build) or the test-mode one as it is.
@(test)
pi_integration_follows_current :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root := fmt.tprintf("%s/dkpl-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	defer remove_tree(root)
	vdir := fmt.tprintf("%s/core", root)
	cur, prev := "0.3.0-cccccccccccc", "0.2.0-bbbbbbbbbbbb"
	rel := "Deckhand Core.app/Contents/Resources/integrations/pi"
	for k in ([]string{cur, prev}) do testing.expect_value(t, os.make_directory_all(fmt.tprintf("%s/%s/%s", vdir, k, rel)), nil)
	testing.expect_value(t, os.make_directory_all(fmt.tprintf("%s/%s/pi", vdir, cur)), nil) // Linux: beside the binary
	testing.expect_value(t, core_make_current(vdir, prev), "")
	testing.expect_value(t, core_make_current(vdir, cur), "")
	bc, _ := core_key_build(cur)
	bp, _ := core_key_build(prev)
	in_cur := fmt.tprintf("%s/%s/%s", vdir, cur, rel)
	linked := fmt.tprintf("%s/%s/%s", vdir, CORE_CURRENT, rel)
	out, origin, build := pi_integration_link_of(in_cur)
	testing.expect_value(t, out, linked)
	testing.expect_value(t, origin, Pi_Origin.Link)
	testing.expect_value(t, build, bc)
	out, origin, build = pi_integration_link_of(fmt.tprintf("%s/%s/pi", vdir, cur))
	testing.expect_value(t, out, fmt.tprintf("%s/%s/pi", vdir, CORE_CURRENT))
	testing.expect_value(t, origin, Pi_Origin.Link)
	out, origin, build = pi_integration_link_of(linked) // already through it
	testing.expect_value(t, out, linked)
	testing.expect_value(t, origin, Pi_Origin.Link)
	testing.expect_value(t, build, bc)
	// previous (Use previous core): its own folder
	in_prev := fmt.tprintf("%s/%s/%s", vdir, prev, rel)
	out, origin, build = pi_integration_link_of(in_prev)
	testing.expect_value(t, out, in_prev)
	testing.expect_value(t, origin, Pi_Origin.Version)
	testing.expect_value(t, build, bp)
	// a bare or development build, and a folder under core/ that is no install
	for d in ([]string{fmt.tprintf("%s/build/pi", root), fmt.tprintf("%s/notakey/%s", vdir, rel), "/"}) {
		out, origin, build = pi_integration_link_of(d)
		testing.expect_value(t, out, d)
		testing.expect_value(t, origin, Pi_Origin.Other)
		testing.expect_value(t, build, u64(0))
	}
	// the test-mode folder (DECKHAND_PI_INTEGRATION) as it is
	out, origin, _ = pi_integration_given(in_cur, in_cur)
	testing.expect_value(t, out, in_cur)
	testing.expect_value(t, origin, Pi_Origin.Other)
	out, origin, _ = pi_integration_given(in_cur, "/elsewhere/pi")
	testing.expect_value(t, out, linked)
	// a pi start's -e and Atlas's --skill go through the link
	_ = os.write_entire_file(fmt.tprintf("%s/extensions.json", in_cur), transmute([]u8)string(`{"extensions":[{"name":"desk","required":true,"does":"d"}]}`))
	os.make_directory_all(fmt.tprintf("%s/extensions/desk", in_cur))
	os.make_directory_all(fmt.tprintf("%s/skills/%s", in_cur, PI_ATLAS_SKILL))
	_ = os.write_entire_file(fmt.tprintf("%s/skills/%s/SKILL.md", in_cur, PI_ATLAS_SKILL), transmute([]u8)string("---\nname: deckhand-desk\n---\n"))
	saved_ov, saved_v := pi_integration_override, state.reload.pi_version
	defer {
		pi_integration_override = saved_ov
		state.reload.pi_version = saved_v
		pi_integration_forget()
	}
	pi_integration_override = in_cur
	state.reload.pi_version = "1.8.0"
	pi_integration_forget()
	args := pi_integration_args()
	testing.expect(t, len(args) == 2 && args[0] == "-e" && args[1] == fmt.tprintf("%s/extensions/desk", linked), "-e through core/current")
	atlas := pi_integration_atlas_args()
	testing.expect(t, len(atlas) == 2 && atlas[1] == fmt.tprintf("%s/skills/%s", linked, PI_ATLAS_SKILL), "--skill through core/current")
	tab: Tab
	pi_reload_record_start(&tab, pi_launch_now())
	testing.expect_value(t, tab.reload.origin, Pi_Origin.Link)
	testing.expect_value(t, tab.reload.build, bc)
	testing.expect(t, tab.reload.integration != 0, "its content stamp")
	testing.expect(t, tab.reload.names != 0 && tab.reload.names == pi_integration_names(), "its -e list")
	// one start reads the folder once: what it passes and records come from that read, even if
	// current moves meanwhile (here: a launch made before current pointed elsewhere)
	l := pi_launch_now()
	testing.expect_value(t, core_make_current(vdir, prev), "")
	args = pi_integration_args_for(l)
	testing.expect(t, len(args) == 2 && args[1] == fmt.tprintf("%s/extensions/desk", linked), "-e from the launch read")
	atlas = pi_integration_atlas_args_for(l)
	testing.expect(t, len(atlas) == 2 && atlas[1] == fmt.tprintf("%s/skills/%s", linked, PI_ATLAS_SKILL), "--skill from the launch read")
	pi_reload_record_start(&tab, l)
	testing.expect_value(t, tab.reload.origin, Pi_Origin.Link)
	testing.expect_value(t, pi_launch_now().origin, Pi_Origin.Version) // a new read sees the change
	// a job's desk -e and --skill go through the same folder
	desk := pi_job_desk_args()
	testing.expect(t, len(desk) == 4 && desk[1] == fmt.tprintf("%s/extensions/desk", in_cur) && desk[3] == fmt.tprintf("%s/skills/%s", in_cur, PI_ATLAS_SKILL), "a job's desk: one folder")
}

// What an adopted pi tab needs after an update (pi_adopt_needs): one through core/current takes
// changed content with /reload; one on a version's own folder, or of unknown folder, a restart once
// that is not what a pi tab started now gets, even with the same content.
@(test)
pi_adopt_reload_or_restart :: proc(t: ^testing.T) {
	old, new_ :: u64(0xaaaaaaaaaaaa), u64(0xbbbbbbbbbbbb)
	same, changed :: u64(11), u64(22) // the content stamps: the new core's is `same`
	Case :: struct {
		saved:          Held_Start,
		now:            Pi_Origin,
		reload, stale:  bool,
		what:           string,
	}
	cases := []Case{
		{{kind = .Pi, origin = .Link, build = old, integration = changed}, .Link, true, false, "link, content changed: reload"},
		{{kind = .Pi, origin = .Link, build = old, integration = same}, .Link, false, false, "link, content the same: nothing"},
		{{kind = .Pi, origin = .Link, build = old, integration = changed}, .Version, false, true, "link, this core not current's: restart"},
		{{kind = .Pi, origin = .Link, build = new_, integration = same}, .Version, false, true, "link, this core not current's, same content (Use previous core): restart"},
		{{kind = .Pi, origin = .Link, build = old, integration = same}, .Other, false, true, "link, a development build now: restart"},
		{{kind = .Pi, origin = .Link, build = old, integration = changed, names = 7}, .Link, false, true, "link, another -e list: restart, not reload"},
		{{kind = .Pi, origin = .Link, build = old, integration = changed, names = 9}, .Link, true, false, "link, the same -e list, content changed: reload"},
		{{kind = .Pi, origin = .Version, build = old, integration = same}, .Link, false, true, "an older version's folder, same content: restart"},
		{{kind = .Pi, origin = .Version, build = old, integration = changed}, .Link, false, true, "an older version's folder, changed: restart"},
		{{kind = .Pi, origin = .Version, build = new_, integration = same}, .Version, false, false, "this version's own folder (previous): nothing"},
		{{kind = .Pi, origin = .Version, build = old, integration = same}, .Version, false, true, "another version's folder: restart"},
		{{kind = .Pi, integration = same}, .Link, false, true, "no record of its folder (an older core's): restart"},
		{{kind = .Pi, integration = same}, .Other, false, false, "no record, a development build now: as before"},
		{{kind = .Pi, integration = changed}, .Other, false, true, "no record, changed content: restart as before"},
		{{kind = .Pi, origin = .Other, integration = same}, .Link, false, false, "a development build's tab, same content: nothing"},
	}
	for c in cases {
		r, s := pi_adopt_needs(c.saved, c.now, new_, same, 9) // 9: the -e list a start passes now
		testing.expectf(t, r == c.reload && s == c.stale, "%s: reload %v stale %v", c.what, r, s)
	}
}

// core_handover is a separate core's, to an installed core only (core_handover.odin).
@(test)
core_handover_refusals :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	saved_root, saved_sep := home_root, core_separate
	defer home_root, core_separate = saved_root, saved_sep
	home_root = fmt.tprintf("%s/dkch-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	core_separate = false
	r := run_command(Core_Handover{to = "current"}, {kind = .UI})
	testing.expect(t, !r.ok && strings.contains(r.error, "only a background core"), r.error)
	core_separate = true
	r = run_command(Core_Handover{to = "current"}, {kind = .UI})
	testing.expect(t, !r.ok && strings.contains(r.error, "no current core"), r.error)
	r = run_command(Core_Handover{to = "/bin/sh"}, {kind = .UI})
	testing.expect(t, !r.ok && strings.contains(r.error, "unknown target"), r.error)
	// a browser never hands this core over; another machine only to current (its Update's), never
	// to previous (it sticks: a quiet downgrade) or anything else, by its caller or the link alone
	r = run_command(Core_Handover{to = "current"}, {kind = .UI, web = true})
	testing.expect(t, !r.ok && r.error == "not allowed for this caller", r.error)
	for to in ([]string{"previous", "self"}) {
		r = run_command(Core_Handover{to = to}, {kind = .UI, hub = true})
		testing.expectf(t, !r.ok && r.error == "not allowed for this caller", "%s: %s", to, r.error)
		when TEST_HOOKS {
			@(static) hub_link: Window_Link
			hub_link = {hub = true}
			old := window_link_swap_for_test(&hub_link)
			r = run_command(Core_Handover{to = to}, {kind = .UI})
			window_link_swap_for_test(old)
			testing.expectf(t, !r.ok && r.error == "not allowed for this caller", "%s by the link: %s", to, r.error)
		}
	}
	r = run_command(Core_Handover{to = "current"}, {kind = .UI, hub = true})
	testing.expect(t, !r.ok && strings.contains(r.error, "no current core"), r.error) // past the caller's check
	testing.expect(t, !core_handover_pending())
}

// Use previous core is sticky: the marker holds while current is the build it turned from (a
// reinstall of that build keeps it); making another build current ends it. Nothing else does.
@(test)
core_use_previous_sticks :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	data := fmt.tprintf("%s/dkup-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	defer remove_tree(data)
	vdir := core_versions_dir(data)
	for k in ([]string{"0.1.7-aaaaaaaaaaaa", "0.1.8-bbbbbbbbbbbb", "0.1.9-cccccccccccc"}) {
		serve := fmt.tprintf("%s/%s/%s", vdir, k, core_serve_rel())
		testing.expect_value(t, os.make_directory_all(filepath.dir(serve)), nil)
		_ = os.write_entire_file(serve, transmute([]u8)string("x"))
	}
	testing.expect(t, core_use_previous_set(data) != "", "no current core: nothing to go back from")
	testing.expect_value(t, core_make_current(vdir, "0.1.7-aaaaaaaaaaaa"), "")
	testing.expect(t, core_use_previous_set(data) != "", "no previous core")
	testing.expect_value(t, core_make_current(vdir, "0.1.8-bbbbbbbbbbbb"), "")
	testing.expect_value(t, core_use_previous_serve(data), "")
	testing.expect_value(t, core_use_previous_set(data), "")
	testing.expect(t, strings.contains(core_use_previous_serve(data), "/0.1.7-aaaaaaaaaaaa/"), core_use_previous_serve(data))
	testing.expect_value(t, core_make_current(vdir, "0.1.8-bbbbbbbbbbbb"), "") // the same build again
	testing.expect(t, core_use_previous_serve(data) != "", "a reinstall of the same build ended it")
	testing.expect_value(t, core_make_current(vdir, "0.1.9-cccccccccccc"), "") // an update
	testing.expect_value(t, core_use_previous_serve(data), "")
	testing.expect(t, !os.exists(fmt.tprintf("%s/%s", vdir, CORE_USE_PREVIOUS)))
}
