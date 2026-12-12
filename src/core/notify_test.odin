package core

// The bell (notify.odin) by hand: what its transcript (tests/cmd/notify.cmd) cannot show. The
// bound on entries (200 of them), refused settings changing nothing, a job's summary kept from
// control (a golden line could be written over a leak), an older core's switch, a default choice
// on the wire and the defaults saving no bell (an empty object has no lines to diff). Same rules
// as core_test.odin: shared global State, one thread.

import "base:runtime"
import "core:fmt"
import "core:strings"
import "core:testing"
import "core:time"

@(private = "file")
N_UI :: Caller{kind = .UI}

@(private = "file")
n_reset :: proc(t: ^testing.T) {
	context.allocator = tk_reset()
	testing.cleanup(t, proc(_: rawptr) {notice_test_now = {}}, nil)
	notice_test_now = time.now()
}

// Control's list holds a job's entry but not its summary or run folder; the user's holds its
// summary.
@(test)
bell_control_list_redacts_jobs :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	n_reset(t)
	testing.expect(t, run_command(Notify_Post{job = {job_id = "j1", title = "Nightly", status = .Needs_You, summary = "secret-ish detail", run_dir = "/tmp/run"}}).ok)
	c := run_command(Notifications_List{}, Caller{kind = .Control})
	testing.expectf(t, c.ok && strings.contains(c.data, "Nightly") && !strings.contains(c.data, "secret-ish") && !strings.contains(c.data, "/tmp/run"), "control: %s", c.data)
	u := run_command(Notifications_List{}, N_UI)
	testing.expectf(t, strings.contains(u.data, "secret-ish detail"), "the user: %s", u.data)
}

@(test)
bell_bounds :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	n_reset(t)
	for i in 0 ..< NOTICES_MAX + 50 {
		r := run_command(Notify_Post{job = {job_id = fmt.tprintf("job-%d", i), title = strings.repeat("x", 500, context.temp_allocator), status = .Finished}})
		testing.expect(t, r.ok, r.error)
	}
	testing.expect_value(t, len(state.notices.items), NOTICES_MAX)
	testing.expect_value(t, state.notices.items[0].job_id, "job-50") // the oldest went
	testing.expect_value(t, len(state.notices.items[0].title), NOTICE_TEXT_MAX)
	// the list: 20 by default, a limit, at most all
	r := run_command(Notifications_List{}, N_UI)
	testing.expect_value(t, json_path(r.data, "notifications.#"), "20")
	testing.expect_value(t, json_path(r.data, "notifications.0.job_id"), fmt.tprintf("job-%d", NOTICES_MAX + 49))
	r = run_command(Notifications_List{limit = 3}, N_UI)
	testing.expect_value(t, json_path(r.data, "notifications.#"), "3")
	r = run_command(Notifications_List{limit = 100_000}, N_UI)
	testing.expect_value(t, json_path(r.data, "notifications.#"), fmt.tprint(NOTICES_MAX))
	// clear
	run_command(Notifications_Clear{}, N_UI)
	testing.expect_value(t, len(state.notices.items), 0)
}

// This Mac's user sets the sounds; nobody else's attempt changes them.
@(test)
bell_sound_settings_user_only :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	n_reset(t)
	// refused for the others (the cells: set_notifications), with real values: nothing changed
	for c in ([]Caller{{kind = .Control}, {kind = .Script}, {kind = .Panel, tab_id = 1}, {kind = .UI, hub = true}, {kind = .Control, hub = true}}) {
		run_command(Set_Bell{sound = #partial [Bell_Group]Maybe(Bell_Sound){.Finished = .Hero}, macos = #partial [Bell_Group]Maybe(Os_When){.Finished = .Always}}, c)
	}
	testing.expect_value(t, state.settings.bell_sound, [Bell_Group]Bell_Sound{})
	testing.expect_value(t, state.settings.bell_os, [Bell_Group]Os_When{})
	testing.expect(t, run_command(Set_Bell{sound = #partial [Bell_Group]Maybe(Bell_Sound){.Finished = .Hero}}, N_UI).ok, "the user's")
	testing.expect_value(t, bell_sound_of(state.settings, .Finished), Bell_Sound.Hero)
}

// An older core's one switch off (Settings.bell_os_off): every group's macOS is never.
@(test)
bell_older_core_switch :: proc(t: ^testing.T) {
	st: Settings
	st.bell_os_off = true
	for g in Bell_Group do testing.expect_value(t, bell_os_when(st, g), Os_When.Never)
}

// The defaults save no bell; set_notifications' choices, "default" too, are written back as they
// were read (the command log, a hub forwarding it).
@(test)
bell_defaults_and_wire :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	n_reset(t)
	testing.expect(t, !strings.contains(workspace_json(), `"bell"`), "defaults: nothing saved")
	cmd, err := parse_command(`{"type":"set_notifications","macos":{"jobs":"never","finished":"default"},"sound":{"waiting":"none"}}`)
	testing.expect_value(t, err, "")
	sb, _ := cmd.(Set_Bell)
	testing.expect(t, sb.macos[.Jobs] == Os_When.Never && sb.macos[.Finished] == Os_When.Default && sb.macos[.Waiting] == nil, "macos parsed")
	testing.expect(t, sb.sound[.Waiting] == Bell_Sound.None && sb.sound[.Jobs] == nil, "sound parsed")
	again, aerr := parse_command(command_json(sb))
	testing.expect_value(t, aerr, "")
	testing.expect_value(t, again.(Set_Bell), sb)
}
