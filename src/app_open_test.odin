package main

// A session's own agents (a pi tab's bridge, a Claude tab's CLI: caller panel) open, restart and
// close app tabs in their own session only, by the name the project declares in
// .deckhand/apps.json; never another session's, never an argv of their own, never in front of the
// user. Home (control) keeps what it had: argv, any session it names, the tab in front.
// The apps here never start (a program that is not there): what is checked is who may open what
// and where; the live side is tests/scripts/app-open.sh and the claude scene.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core"

@(private = "file")
AO_MISSING :: "/nonexistent/deckhand-test-app" // posix_spawnp fails: no process, no GPU

// Two sessions in real folders (a declares "fake" and "other", b declares "fake") and Home.
@(private = "file")
ao_reset :: proc(t: ^testing.T) -> (a, b, home: u64, dir: string) {
	context.allocator = runtime.heap_allocator()
	core.inbox_drain()
	state^ = core.State{}
	core.platform, win_os = {}, {}
	frames_ok = -1 // no frame server in unit tests
	dir = fmt.aprintf("build/test-data/app-open-%d", os.get_pid())
	for name in ([]string{"alpha", "beta"}) {
		cwd, _ := filepath.join({dir, name}, context.allocator)
		os.make_directory_all(strings.concatenate({cwd, "/.deckhand"}, context.temp_allocator))
		apps := name == "alpha" ? fmt.tprintf(`{{"apps":[{{"name":"fake","argv":[%q,"--x"]}},{{"name":"other","argv":[%q]}}]}}`, AO_MISSING, AO_MISSING) : fmt.tprintf(`{{"apps":[{{"name":"fake","argv":[%q]}}]}}`, AO_MISSING)
		_ = os.write_entire_file(strings.concatenate({cwd, "/.deckhand/apps.json"}, context.temp_allocator), transmute([]u8)apps)
		s := core.Open_Session{id = core.new_id(), pi_session_id = fmt.aprintf("pi-%s", name), cwd = core.fs_real(cwd)}
		append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi", status = .Running, agent = .Idle})
		s.active_tab = s.tabs[0].id
		append(&state.open_sessions, s)
	}
	h := core.Open_Session{id = core.new_id(), home = true}
	append(&h.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "Home", status = .Running})
	h.active_tab = h.tabs[0].id
	append(&state.open_sessions, h)
	state.home = h.id
	state.current_session = state.open_sessions[1].id // the user looks at b
	return state.open_sessions[0].id, state.open_sessions[1].id, h.id, dir
}

@(private = "file")
ao_done :: proc(dir: string) {
	// Close removes the tab from this array. Walk backwards so no view survives into the next test.
	for s in state.open_sessions {
		#reverse for tab in s.tabs do if _, is := tab.kind.(core.App_Tab); is do core.run_command(core.Close_Tab{tab_id = tab.id}, {kind = .Internal})
	}
	os.remove_all(dir)
}

@(private = "file")
ao_first :: proc(session: u64) -> u64 {return core.find_session(session).tabs[0].id}

// Restart and close: a session's agents on their own session's app tabs only.
@(test)
app_restart_close_own_session :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	a, b, _, dir := ao_reset(t)
	defer ao_done(dir)
	pi := core.Caller{kind = .Panel, tab_id = ao_first(a)}
	mine := core.run_command(core.New_App_Tab{name = "fake"}, pi).created_id
	theirs := core.run_command(core.New_App_Tab{session = b, name = "fake"}, {kind = .UI}).created_id
	testing.expect(t, mine != 0 && theirs != 0, "both opened")
	// another session's: refused, still there
	r := core.run_command(core.App_Restart{tab_id = theirs}, pi)
	testing.expectf(t, !r.ok && strings.contains(r.error, "own session"), "restart of another session's: %s", r.error)
	r = core.run_command(core.App_Close{tab_id = theirs}, pi)
	testing.expectf(t, !r.ok && strings.contains(r.error, "own session"), "close of another session's: %s", r.error)
	_, tab, _ := core.find_tab(theirs)
	testing.expect(t, tab != nil, "another session's app tab stays")
	// not an app tab (its own pi tab, a shell): refused
	r = core.run_command(core.App_Close{tab_id = ao_first(a)}, pi)
	testing.expectf(t, !r.ok && strings.contains(r.error, "app tab"), "a pi tab is not an app tab: %s", r.error)
	// its own: restart goes through (the program is not there: it could not start), close closes
	r = core.run_command(core.App_Restart{tab_id = mine}, pi)
	testing.expectf(t, r.error == "could not start the app", "restart reached the app: %s", r.error)
	// The core's previous connection can still appear in the first snapshot
	// after a window replacement. A stopped tab cannot accept a call.
	{
		fc: Tk_Fake_Client
		tk_fake_client(t, &fc)
		defer tk_fake_client_done(&fc)
		_, stopped, _ := core.find_tab(mine)
		stopped.live.app_connected = true
		call, _ := app_apply(core.App_Call{tab_id = mine, method = "tab.describe"}, pi, 1)
		testing.expect(t, !call.ok && !call.pending && strings.contains(call.data, "tab_gone"), "reject a stopped app immediately")
	}
	r = core.run_command(core.App_Close{tab_id = mine}, pi)
	testing.expectf(t, r.ok, "close its own: %s", r.error)
	_, tab, _ = core.find_tab(mine)
	testing.expect(t, tab == nil, "closed")
	// the user's close rule holds for agents too: "always" asks the user
	mine = core.run_command(core.New_App_Tab{name = "fake"}, pi).created_id
	_, tab, _ = core.find_tab(mine)
	tab.status = .Running
	state.settings.confirm_close[core.tab_kind_id(tab.kind)] = .Always
	r = core.run_command(core.App_Close{tab_id = mine}, pi)
	testing.expectf(t, !r.ok && r.error == "needs_confirmation" && r.confirm_by_user, "asks the user: %v", r)
	_, tab, _ = core.find_tab(mine)
	testing.expect(t, tab != nil, "still open until the user confirms")
}

// At most APP_AGENT_MAX app tabs an agent opened run per session, counting those still closing.
@(test)
app_open_capped_per_session :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	a, b, _, dir := ao_reset(t)
	defer ao_done(dir)
	pi := core.Caller{kind = .Panel, tab_id = ao_first(a)}
	FAKE_PID :: posix.pid_t(1_000_000_000) // never a real pid (macOS stops at 99999)
	ids: [dynamic]u64
	defer delete(ids)
	for _ in 0 ..< APP_AGENT_MAX - 1 {
		id := core.run_command(core.New_App_Tab{name = "fake"}, pi).created_id
		testing.expect(t, id != 0, "opened")
		if p := app_of(id); p != nil do p.pid = FAKE_PID // as if running
		append(&ids, id)
	}
	// one closing (its process not gone yet) still counts
	closing := new(App_Proc)
	closing.tab_id, closing.session, closing.by_agent, closing.pid, closing.closing = 999_999, a, true, FAKE_PID, true
	append(&dying, closing)
	r := core.run_command(core.New_App_Tab{name = "fake"}, pi)
	testing.expectf(t, !r.ok && strings.contains(r.error, fmt.tprintf("%d", APP_AGENT_MAX)), "past the cap: %v", r)
	// the user's own opens and other sessions are not counted against it
	r = core.run_command(core.New_App_Tab{session = a, name = "fake"}, {kind = .UI})
	testing.expectf(t, r.ok, "the user's: %s", r.error)
	r = core.run_command(core.New_App_Tab{session = b, name = "fake"}, {kind = .Control})
	testing.expectf(t, r.ok, "another session: %s", r.error)
	// the closing one gone: room again
	pop(&dying)
	free(closing)
	r = core.run_command(core.New_App_Tab{name = "fake"}, pi)
	testing.expectf(t, r.ok, "room again: %s", r.error)
	for id in ids do if p := app_of(id); p != nil do p.pid = 0 // never signalled
}

// A screenshot waiting on a hidden app that exits is answered (the last frame or
// no_frame), never left hanging.
@(test)
app_shot_wait_answered_when_the_app_exits :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	a, _, _, dir := ao_reset(t)
	defer ao_done(dir)
	id := core.run_command(core.New_App_Tab{session = a, name = "fake"}, {kind = .UI}).created_id
	p := app_of(id)
	if !testing.expect(t, p != nil, "an app") do return
	p.pid = posix.pid_t(1_000_000_000) // never a real pid
	append(&p.shot_waits, Shot_Wait{request_id = 77, deadline = time.tick_add(time.tick_now(), time.Hour)})
	core.run_command(core.App_Restart{tab_id = id}, {kind = .UI}) // the old process goes (app_gone)
	testing.expect_value(t, len(p.shot_waits), 0)
	p.pid = 0
}

// Restarting an exited app an agent opened counts against APP_AGENT_MAX too.
@(test)
app_restart_capped :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	a, _, _, dir := ao_reset(t)
	defer ao_done(dir)
	pi := core.Caller{kind = .Panel, tab_id = ao_first(a)}
	FAKE :: posix.pid_t(1_000_000_000)
	ids: [dynamic]u64
	defer delete(ids)
	for _ in 0 ..< APP_AGENT_MAX + 1 do append(&ids, core.run_command(core.New_App_Tab{name = "fake"}, pi).created_id)
	for id in ids[:APP_AGENT_MAX] do if p := app_of(id); p != nil do p.pid = FAKE
	exited := ids[APP_AGENT_MAX] // could not start: pid 0
	r := core.run_command(core.App_Restart{tab_id = exited}, pi)
	testing.expectf(t, !r.ok && strings.contains(r.error, fmt.tprintf("%d", APP_AGENT_MAX)), "restart past the cap: %v", r)
	for id in ids do if p := app_of(id); p != nil do p.pid = 0
}
