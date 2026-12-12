package core

// The bell's area of the command transcripts (notify.odin; transcript_test.odin, TR_AREAS).
// `fixture bell_clock` starts the bell's clock at TN_EPOCH (far from today, so its stamps and the
// list's ISO times are written as they are, the same every run), moved on by `set later`; a script
// without it keeps the machine's. `fixture notify_meta` writes an OS
// notification with what it carries for its buttons; the bell's other ways in (a failed action of
// the user's, another machine's entry, a quit) are pokes; `show channels` is where each kind goes.

import "core:fmt"
import "core:strconv"
import "core:strings"
import "core:testing"
import "core:time"

TN_EPOCH :: time.Time{_nsec = 1_577_836_800_000_000_000} // 2020-01-01T00:00:00Z

tr_area_notify :: proc() -> Tr_Area {
	return {
		tables = {fixtures = TN_FIXTURES[:], sets = TN_SETS[:], shows = TN_SHOWS[:]},
		begin = proc(_: ^Tr) {tn = {now = notice_test_now, rich = platform.notify_rich, front = platform.notify_front, quitting = app_quitting}},
		stop = proc(_: ^Tr) {
			notice_test_now, platform.notify_rich, platform.notify_front, app_quitting = tn.now, tn.rich, tn.front, tn.quitting
			tn = {}
		},
	}
}

// What the area's fixtures and pokes change, as it was before the script; clock: the bell's clock
// is the fixture's.
@(private = "file")
tn: struct {
	now:      time.Time,
	rich:     type_of(platform.notify_rich),
	front:    type_of(platform.notify_front),
	quitting: bool,
	clock:    bool,
}

@(private = "file")
TN_FIXTURES := [?]Tr_Verb {
	// bell_clock: the bell's clock starts at TN_EPOCH (set later moves it)
	{"bell_clock", "", 0, proc(_: ^Tr, _: []string, _: map[string]string) {
		notice_test_now = TN_EPOCH
		tn.clock = true
	}},
	// notify_meta: an OS notification is written with its metadata (platform.notify_rich)
	{"notify_meta", "", 0, proc(_: ^Tr, _: []string, _: map[string]string) {
		platform.notify_rich = proc(title, body: string, m: Notify_Meta) {
			fmt.sbprintf(&tr_cur.out, "  ! notify %q %q kind=%s session=%d tab=%d item=%q rev=%d job=%q front=%v\n", title, body, m.kind, m.session_id, m.tab_id, m.action_item_id, m.action_item_rev, m.job_id, m.front)
		}
	}},
	// notify_front: one asked to show while Deckhand is in front is written as such
	{"notify_front", "", 0, proc(_: ^Tr, _: []string, _: map[string]string) {
		platform.notify_front = proc(title, body: string) {fmt.sbprintf(&tr_cur.out, "  ! notify_front %q %q\n", title, body)}
	}},
}

@(private = "file")
TN_SETS := [?]Tr_Verb {
	// later 11s | 500ms: the bell's clock moves on
	{"later", "", 1, proc(tr: ^Tr, args: []string, _: map[string]string) {
		d, ok := tn_duration(args[0] if len(args) == 1 else "")
		if !tn.clock do tr_fail(tr, "set later: after fixture bell_clock")
		else if !ok do tr_fail(tr, "set later DURATION (11s, 500ms)")
		else do notice_test_now = time.time_add(notice_test_now, d)
	}},
	// fresh_settings: the settings as a core starts (before workspace_restore reads a file)
	{"fresh_settings", "", 0, proc(tr: ^Tr, _: []string, _: map[string]string) {
		state.settings = {}
		settings_defaults()
		tr.poked = true
	}},
	// quitting on | off: Deckhand is quitting (app_quitting)
	{"quitting", "", 1, proc(tr: ^Tr, args: []string, _: map[string]string) {
		if len(args) != 1 || (args[0] != "on" && args[0] != "off") do tr_fail(tr, "set quitting on|off")
		else do app_quitting = args[0] == "on"
	}},
	// failed WHAT TEXT: what Deckhand could not do for the user (notify_failed)
	{"failed", "", 2, proc(tr: ^Tr, args: []string, _: map[string]string) {
		if len(args) != 2 do tr_fail(tr, "set failed WHAT TEXT")
		else do notify_failed(args[0], args[1])
	}},
	// job ID STATUS [title=T summary=S run_dir=D]: a job's run ended (Notify_Post from Deckhand, as
	// notify_job_finished posts it: not on the wire); its reply written
	{"job", "title summary run_dir", 2, proc(tr: ^Tr, args: []string, kv: map[string]string) {
		j := Job_Finished{title = kv["title"] or_else "Job", summary = kv["summary"], run_dir = kv["run_dir"]}
		if len(args) != 2 || !tr_enum(&j.status, args[1]) {
			tr_fail(tr, "set job ID STATUS")
			return
		}
		j.job_id = args[0]
		tr.req += 1
		fmt.sbprintf(&tr.out, "  [internal] %s\n", result_json(run_command(Notify_Post{job = j}, {kind = .Internal}, tr.req)))
	}},
	// exited TAB: the tab's process exited (Tab_Exited, Deckhand's: not on the wire); its reply written
	{"exited", "", 1, proc(tr: ^Tr, args: []string, _: map[string]string) {
		if len(args) != 1 {
			tr_fail(tr, "set exited TAB")
			return
		}
		tr.req += 1
		fmt.sbprintf(&tr.out, "  [internal] %s\n", result_json(run_command(Tab_Exited{tab_id = tr_u64(args[0])}, {kind = .Internal}, tr.req)))
	}},
	// remote KIND title=T: another machine's entry (machine 7, nuc), as its mirror posts it
	{"remote", "title", 1, proc(tr: ^Tr, args: []string, kv: map[string]string) {
		n := Notice{machine = 7, title = strings.clone(tr_need(kv, "title")), place = strings.clone("nuc")}
		if len(args) != 1 || !tr_enum(&n.kind, args[0]) do tr_fail(tr, "set remote KIND title=T")
		else do notify_remote(n)
	}},
}

// N and ms, s, m or h.
@(private = "file")
tn_duration :: proc(s: string) -> (time.Duration, bool) {
	units := [?]struct {name: string, d: time.Duration}{{"ms", time.Millisecond}, {"s", time.Second}, {"m", time.Minute}, {"h", time.Hour}}
	for u in units do if strings.has_suffix(s, u.name) {
		n, ok := strconv.parse_u64(s[:len(s) - len(u.name)], 10)
		return time.Duration(n) * u.d, ok && n > 0
	}
	return 0, false
}

@(private = "file")
TN_SHOWS := [?]Tr_Verb {
	// channels: each kind's bell, macOS banner and sound, behind and in front, as the settings say
	{"channels", "", 0, proc(tr: ^Tr, _: []string, _: map[string]string) {
		for k in Notice_Kind {
			fmt.sbprintf(&tr.out, "  %v:", k)
			for front in ([]bool{false, true}) {
				c := notice_channels(state.settings, k, front)
				fmt.sbprintf(&tr.out, " %s bell=%v os=%v sound=%v", front ? "front" : "behind", c.bell, c.os, c.sound)
			}
			fmt.sbprintf(&tr.out, "\n")
		}
	}},
	// snapshot PATH...: those paths of the snapshot agents and the web read (state_json)
	{"snapshot", "", 16, proc(tr: ^Tr, args: []string, _: map[string]string) {
		for p in args {
			v := json_path(state_json(), p)
			if v == "<missing>" || v == "<invalid json>" do tr_fail(tr, fmt.tprintf("show snapshot: no %s (%s)", p, v))
			else do fmt.sbprintf(&tr.out, "  %s = %s\n", p, v)
		}
	}},
	// seen SESSION: whether the window coming to the front marks something of it read
	{"seen", "", 1, proc(tr: ^Tr, args: []string, _: map[string]string) {
		fmt.sbprintf(&tr.out, "  wants_seen=%v\n", notify_wants_seen(tr_u64(args[0] if len(args) > 0 else "")))
	}},
}

// The bell's clock is the fixture's only (a script without it keeps the machine's), its pokes and
// views refuse what they cannot read, and its stop puts each hook back as it was.
@(test)
cmd_harness_notify :: proc(t: ^testing.T) {
	clock := time.Time{_nsec = 42}
	notice_test_now = clock
	defer notice_test_now = {}
	tr: Tr
	context.allocator = tr_begin(&tr, t)
	untouched := notice_test_now == clock
	tr_run(&tr, {"set later 11s", "fixture bell_clock"})
	start := notice_now()
	tr_run(&tr, {"fixture notify_meta", "set later 11s", "set later soon", "set quitting maybe", "set remote nonsense title=x", "set failed only-one", "set job j1 nonsense", "set exited", "show snapshot notifications.unread nothing.here"})
	moved := time.diff(start, notice_now())
	out := strings.clone(strings.to_string(tr.out), context.temp_allocator)
	tr_stop(&tr)
	testing.expect(t, untouched, "no bell clock before the fixture")
	testing.expect(t, start == TN_EPOCH, "the fixture's clock")
	testing.expect_value(t, moved, 11 * time.Second)
	for l in ([]string{"FAILED: set later: after fixture bell_clock", "FAILED: set later DURATION", "FAILED: set quitting on|off", "FAILED: set remote KIND", "FAILED: set failed WHAT TEXT", "FAILED: set job ID STATUS", "FAILED: set exited TAB", "  notifications.unread = 0\n", "FAILED: show snapshot: no nothing.here"}) {
		testing.expectf(t, strings.contains(out, l), "%q in\n%s", l, out)
	}
	testing.expect_value(t, tr.failures, 8)
	testing.expect(t, notice_test_now == clock && platform.notify_rich == nil && platform.notify_front == nil, "the hooks as they were (the platform as tk_state left it)")
}

@(test)
cmd_notify :: proc(t: ^testing.T) {cmdlog(t, "notify")}
