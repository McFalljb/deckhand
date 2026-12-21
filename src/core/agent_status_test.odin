package core

// Agent status for every terminal tab (agent_status.odin): OSC 7501 records
// (replace, clear, nesting, app inheritance, bounds, eviction, ending at a
// prompt or exit), the tab's summary, precedence (bridge > OSC 7501),
// unseen (done while not looking, seen on focus, Mark unread), roll-ups and
// the attention sort, the tooltip line and the snapshot. Same rules as
// core_test.odin: shared global State, one thread; no processes except one
// test that drives a real libghostty-vt terminal (no child).

import "base:runtime"
import "core:c"
import "core:fmt"
import "core:strings"
import "core:testing"
import "core:time"
import "core:unicode/utf8"
import gh "../ghostty"

@(private = "file")
as_rep :: proc(state: Prog_State, id := "", app := "", msg := "", kind := Prog_Kind.None, title := "") -> Prog_Report {
	return {state = state, id = id, app = app, msg = msg, kind = kind, title = title, progress = -1}
}

@(test)
prog_records_replace_clear_nest :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	r: Prog_Records
	defer prog_free(&r)
	prog_apply(&r, as_rep(.Working, app = "deploy", msg = "rolling out"))
	prog_apply(&r, as_rep(.Working, id = "us-east"))
	prog_apply(&r, as_rep(.Blocked, id = "us-east/db", kind = .Permission, msg = "Migrate?"))
	testing.expect_value(t, len(r.list), 3)
	testing.expect(t, r.dirty)
	// the most urgent: the blocked child, its app from the root (nearest ancestor with one)
	s := prog_summary(&r)
	testing.expect_value(t, s.state, Prog_State.Blocked)
	testing.expect_value(t, s.kind, Prog_Kind.Permission)
	testing.expect_value(t, s.app, "deploy")
	testing.expect_value(t, s.id, "us-east/db")
	testing.expect_value(t, s.msg, "Migrate?")
	testing.expect_value(t, s.records, 3)
	// a report replaces its record completely: msg and kind are gone
	prog_apply(&r, as_rep(.Working, id = "us-east/db"))
	s = prog_summary(&r)
	testing.expect_value(t, s.state, Prog_State.Working)
	testing.expect_value(t, s.kind, Prog_Kind.None)
	testing.expect_value(t, len(r.list), 3)
	// ties: the latest
	testing.expect_value(t, s.id, "us-east/db")
	// clear "us-east" takes "us-east/db" too, not "us-eastern"
	prog_apply(&r, as_rep(.Done, id = "us-eastern"))
	prog_apply(&r, {clear = true, id = "us-east"})
	testing.expect_value(t, len(r.list), 2)
	for x in r.list do testing.expect(t, x.id == "" || x.id == "us-eastern", x.id)
	// a kind only goes with blocked; progress out of range is none
	prog_apply(&r, {state = .Working, kind = .Auth, progress = 101})
	testing.expect_value(t, r.list[0].kind, Prog_Kind.None)
	testing.expect_value(t, r.list[0].progress, i8(-1))
	prog_apply(&r, {state = .Working, progress = 40})
	testing.expect_value(t, r.list[0].progress, i8(40))
	// clear with no id: every record
	prog_apply(&r, {clear = true})
	testing.expect_value(t, len(r.list), 0)
	testing.expect_value(t, prog_summary(&r).state, Prog_State.None)
}

@(test)
prog_records_bounds :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	r: Prog_Records
	defer prog_free(&r)
	// at most PROG_RECORDS_MAX: the one updated longest ago goes
	for i in 0 ..< PROG_RECORDS_MAX + 10 do prog_apply(&r, as_rep(.Working, id = fmt.tprintf("job/%d", i)))
	testing.expect_value(t, len(r.list), PROG_RECORDS_MAX)
	has :: proc(r: ^Prog_Records, id: string) -> bool {
		for x in r.list do if x.id == id do return true
		return false
	}
	testing.expect(t, !has(&r, "job/0") && !has(&r, "job/9"), "oldest dropped")
	testing.expect(t, has(&r, "job/10") && has(&r, fmt.tprintf("job/%d", PROG_RECORDS_MAX + 9)))
	// refreshing an old one keeps it
	prog_apply(&r, as_rep(.Done, id = "job/10"))
	prog_apply(&r, as_rep(.Working, id = "new"))
	testing.expect(t, has(&r, "job/10") && !has(&r, "job/11"))
	// untrusted text: cut at a character boundary, one line, no bidi or invisible characters
	long := strings.repeat("é", 1000, context.temp_allocator)
	prog_apply(&r, as_rep(.Blocked, id = strings.repeat("x", 500, context.temp_allocator), app = long, msg = long, title = long))
	last := r.list[len(r.list) - 1]
	testing.expect(t, len(last.id) <= PROG_ID_MAX && len(last.app) <= PROG_APP_MAX && len(last.msg) <= PROG_MSG_MAX && len(last.title) <= PROG_TITLE_MAX)
	testing.expect(t, utf8.valid_string(last.msg) && utf8.valid_string(last.app), "cut at a boundary")
	prog_apply(&r, as_rep(.Blocked, id = "spoof", msg = "ok‮gnp.exe​\nnext"))
	for x in r.list do if x.id == "spoof" do testing.expect_value(t, x.msg, "okgnp.exe next")
}

@(test)
prog_records_end_live :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	r: Prog_Records
	defer prog_free(&r)
	prog_apply(&r, as_rep(.Working))
	prog_apply(&r, as_rep(.Blocked, id = "a"))
	prog_apply(&r, as_rep(.Idle, id = "b"))
	prog_apply(&r, as_rep(.Done, id = "c"))
	prog_apply(&r, as_rep(.Error, id = "d"))
	testing.expect(t, prog_live(&r))
	r.dirty = false
	// a prompt or an exit: working, blocked and idle go; done and error stay until seen
	prog_end_live(&r)
	testing.expect(t, r.dirty)
	testing.expect(t, !prog_live(&r))
	testing.expect_value(t, len(r.list), 2)
	testing.expect_value(t, prog_summary(&r).state, Prog_State.Error)
	prog_reset(&r)
	testing.expect_value(t, len(r.list), 0)
}

// One session with a pi tab (bridge unknown) and a shell tab running a
// program that reports; a second session, current. Window in front.
@(private = "file")
as_reset :: proc() -> (a, b, a_pi, a_sh: u64) {
	context.allocator = runtime.heap_allocator()
	inbox_drain()
	state = State{}
	tk_win.active = true
	platform = {notify = proc(title, body: string) {}}
	win_os = {}
	p := Project{id = new_id(), group = .Projects, cwd = "/tmp/as-proj", label = "as-proj"}
	append(&state.projects, p)
	state.selected_project = p.id
	for name, i in ([]string{"alpha", "beta"}) {
		s := Open_Session{id = new_id(), project_id = p.id, pi_session_id = fmt.aprintf("pi-%s", name), cwd = "/tmp/as-proj", shown_at = i64(10 - i)}
		append(&s.tabs, Tab{id = new_id(), kind = Pi_Tab{}, title = "pi", status = .Running})
		append(&s.tabs, Tab{id = new_id(), kind = Shell_Tab{}, title = "shell 1", status = .Running})
		s.active_tab = s.tabs[0].id
		append(&state.open_sessions, s)
		if i == 0 {
			a, a_pi, a_sh = s.id, s.tabs[0].id, s.tabs[1].id
		} else do b = s.id
	}
	state.current_session = b
	return
}

@(private = "file")
as_done :: proc() {platform, win_os = {}, {}}

// What pump_all would send after the terminal's records changed.
@(private = "file")
as_report :: proc(tab: u64, reps: ..Prog_Report) {
	r: Prog_Records
	defer prog_free(&r)
	for x in reps do prog_apply(&r, x)
	run_command(Program_Status{tab_id = tab, summary = prog_summary(&r)})
}

@(test)
status_unseen_and_bell :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator() // State and `terms` outlive the test
	a, b, _, a_sh := as_reset()
	defer as_done()
	_, sh, _ := find_tab(a_sh)
	// working, then blocked: the row waits; the bell has it (not on screen)
	as_report(a_sh, as_rep(.Working, app = "claude-code"))
	testing.expect_value(t, session_status("pi-alpha"), Row_Status.Running)
	as_report(a_sh, as_rep(.Blocked, app = "claude-code", kind = .Permission, msg = "Edit main.odin?"))
	testing.expect_value(t, session_status("pi-alpha"), Row_Status.Waiting)
	testing.expect_value(t, len(state.notices.items), 1)
	testing.expect_value(t, state.notices.items[0].kind, Notice_Kind.Waiting)
	testing.expect_value(t, state.notices.items[0].tab_id, a_sh)
	// done in the background: unseen, a Finished entry
	as_report(a_sh, as_rep(.Done, app = "claude-code"))
	testing.expect(t, sh.unseen)
	testing.expect_value(t, tab_status_view(sh^).dot, Row_Status.Unseen)
	testing.expect_value(t, session_status("pi-alpha"), Row_Status.Unseen)
	// looking at the session shows its pi tab: the shell stays unseen
	run_command(Focus_Session{session = a}, {kind = .UI})
	testing.expect(t, sh.unseen)
	// its tab: seen
	run_command(Focus_Tab{tab_id = a_sh}, {kind = .UI})
	testing.expect(t, !sh.unseen)
	testing.expect_value(t, session_status("pi-alpha"), Row_Status.None)
	// on screen when it finishes: never unseen
	as_report(a_sh, as_rep(.Working))
	as_report(a_sh, as_rep(.Idle))
	testing.expect(t, !sh.unseen)
	// the window behind: unseen; coming to the front (status_wants_seen) reads it
	tk_win.active = false
	as_report(a_sh, as_rep(.Working))
	as_report(a_sh, as_rep(.Idle))
	testing.expect(t, sh.unseen)
	run_command(Focus_Session{session = a}, {kind = .UI}) // the window is still behind: not seen
	testing.expect(t, sh.unseen)
	tk_win.active = true
	testing.expect_value(t, len(status_wants_seen()), 1)
	testing.expect_value(t, status_wants_seen()[0], a_sh)
	run_command(Set_Unread{tab_id = a_sh, unread = false}, {kind = .Internal})
	testing.expect(t, !sh.unseen)
	testing.expect_value(t, len(status_wants_seen()), 0)
	// working again clears a Mark unread
	run_command(Focus_Session{session = b}, {kind = .UI})
	run_command(Set_Unread{tab_id = a_sh, unread = true}, {kind = .UI})
	testing.expect(t, sh.unseen)
	as_report(a_sh, as_rep(.Working))
	testing.expect(t, !sh.unseen)
	// an error: red, an entry
	n := len(state.notices.items)
	as_report(a_sh, as_rep(.Error, msg = "boom"))
	testing.expect_value(t, session_status("pi-alpha"), Row_Status.Error)
	testing.expect_value(t, len(state.notices.items) >= n, true)
	testing.expect_value(t, state.notices.items[len(state.notices.items) - 1].kind, Notice_Kind.Error)
	// a cleared record: no status
	run_command(Program_Status{tab_id = a_sh})
	testing.expect_value(t, tab_status_view(sh^).source, Status_Source.None)
}

// A pi tab's model from its bridge's pi.status (a newer bridge): on the tab, in its tooltip and the
// snapshot; an older bridge (no model) or a lost connection shows none; only short words go.
@(test)
status_bridge_pi_model :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	_, _, a_pi, _ := as_reset()
	defer as_done()
	_, pt, _ := find_tab(a_pi)
	me := Caller{kind = .Panel, tab_id = a_pi}
	run_command(Pi_Status_Update{tab_id = a_pi, agent = .Idle}, me) // an older bridge
	testing.expect_value(t, claude_tab_tip(pt^), "")
	c, err := parse_command(`{"type":"pi.status","agent":"idle","waiting":false,"model":"claude-sonnet-9","provider":"anthropic","thinking":"high"}`, context.temp_allocator)
	testing.expect_value(t, err, "")
	st := c.(Pi_Status_Update)
	st.tab_id = a_pi
	testing.expect(t, run_command(st, me).ok)
	testing.expect_value(t, pt.kind.(Pi_Tab).model, "anthropic/claude-sonnet-9")
	testing.expect_value(t, claude_tab_tip(pt^), "pi · model anthropic/claude-sonnet-9 · thinking high")
	snap := run_command(Get_State{}, {kind = .UI}).data
	testing.expect(t, strings.contains(snap, `"model":"anthropic/claude-sonnet-9"`), "in the snapshot")
	// an id that already names its provider is not doubled; no thinking level: none said
	run_command(Pi_Status_Update{tab_id = a_pi, agent = .Idle, model = "openai/gpt-9", provider = "openai"}, me)
	testing.expect_value(t, claude_tab_tip(pt^), "pi · model openai/gpt-9")
	// not a model name: none
	run_command(Pi_Status_Update{tab_id = a_pi, agent = .Idle, model = "x\x1b[31m y", provider = "p"}, me)
	testing.expect_value(t, claude_tab_tip(pt^), "")
	// the connection gone (Deckhand's own unknown): none until it reports again
	run_command(Pi_Status_Update{tab_id = a_pi, agent = .Idle, model = "m1"}, me)
	testing.expect_value(t, claude_tab_tip(pt^), "pi · model m1")
	run_command(Pi_Status_Update{tab_id = a_pi, agent = .Unknown}, {kind = .Internal})
	testing.expect_value(t, claude_tab_tip(pt^), "")
}

// pi.status's model, provider and thinking level are cleaned where they enter (parse_command): a
// value that is not a model word is dropped there, so the state, the events and the log all see
// the same cleaned value, never the raw one.
@(test)
status_bridge_pi_model_entry :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	c, err := parse_command(`{"type":"pi.status","agent":"idle","waiting":false,"model":"evil\u202e\u001b[31m","provider":"p\u2028q","thinking":"high\nlow"}`, context.temp_allocator)
	testing.expect_value(t, err, "")
	st := c.(Pi_Status_Update)
	testing.expect(t, st.model == "" && st.provider == "" && st.thinking == "", fmt.tprint("dropped at entry:", st.model, st.provider, st.thinking))
	for redact in ([]bool{false, true}) {
		j := command_json(c, redact)
		testing.expect(t, !strings.contains(j, "evil") && !strings.contains(j, "u202e") && !strings.contains(j, "\u2028") && !strings.contains(j, "high"), j)
	}
	ok, _ := parse_command(`{"type":"pi.status","agent":"idle","waiting":false,"model":"claude-sonnet-9","provider":"anthropic","thinking":"high"}`, context.temp_allocator)
	j := command_json(ok, true)
	testing.expect(t, strings.contains(j, `"model":"claude-sonnet-9"`) && strings.contains(j, `"provider":"anthropic"`) && strings.contains(j, `"thinking":"high"`), j)
	long, _ := parse_command(fmt.tprintf(`{{"type":"pi.status","agent":"idle","waiting":false,"model":"%s"}}`, strings.repeat("m", 4096, context.temp_allocator)), context.temp_allocator)
	testing.expect_value(t, long.(Pi_Status_Update).model, "")
}

@(test)
status_bridge_precedence :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator() // State and `terms` outlive the test
	a, _, a_pi, a_sh := as_reset()
	defer as_done()
	_, pt, _ := find_tab(a_pi)
	// no bridge: a pi tab's own OSC 7501 counts
	as_report(a_pi, as_rep(.Working, app = "pi"))
	v := tab_status_view(pt^)
	testing.expect_value(t, v.source, Status_Source.Osc7501)
	testing.expect_value(t, v.dot, Row_Status.Running)
	// the bridge reports: it wins
	run_command(Pi_Status_Update{tab_id = a_pi, agent = .Idle}, {kind = .Panel, tab_id = a_pi})
	v = tab_status_view(pt^)
	testing.expect_value(t, v.source, Status_Source.Bridge)
	testing.expect_value(t, v.dot, Row_Status.None)
	testing.expect(t, v.at != {}, "when the bridge reported")
	// and its OSC 7501 transitions make no entries
	n := len(state.notices.items)
	as_report(a_pi, as_rep(.Blocked))
	testing.expect_value(t, len(state.notices.items), n)
	testing.expect_value(t, tab_status_view(pt^).dot, Row_Status.None)
	// the bridge's run ending in the background: unseen (the bell's Finished too)
	run_command(Pi_Status_Update{tab_id = a_pi, agent = .Working}, {kind = .Panel, tab_id = a_pi})
	run_command(Pi_Status_Update{tab_id = a_pi, agent = .Idle}, {kind = .Panel, tab_id = a_pi})
	testing.expect(t, pt.unseen)
	testing.expect_value(t, tab_status_view(pt^).dot, Row_Status.Unseen)
	// a waiting shell outranks an unseen pi tab in the row
	as_report(a_sh, as_rep(.Blocked))
	st, from := session_row_status(find_session(a))
	testing.expect_value(t, st, Row_Status.Waiting)
	testing.expect_value(t, from.id, a_sh)
	// the tooltip names the tab that gave the row its dot, and the source
	line := session_explain(find_session(a))
	testing.expectf(t, strings.has_prefix(line, "shell 1: program: waiting for you · OSC 7501"), "%q", line)
	testing.expectf(t, strings.has_prefix(status_explain(pt^), "pi: finished, not seen yet · pi bridge"), "%q", status_explain(pt^))
	_, sh, _ := find_tab(a_sh)
	sh.title = "x"
	run_command(Program_Status{tab_id = a_sh})
	testing.expect_value(t, status_explain(sh^), "")
}

@(test)
status_snapshot :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator() // State and `terms` outlive the test
	_, _, a_pi, a_sh := as_reset()
	defer as_done()
	as_report(a_sh, as_rep(.Blocked, app = "claude-code", kind = .Question, msg = "Which \"file\"?"))
	js := state_json()
	testing.expect(t, strings.contains(js, `"agent_status":"waiting"`), "session roll-up")
	testing.expect(t, strings.contains(js, `"agent_status":{"dot":"waiting","source":"osc7501","unseen":false,"at":`), "tab")
	testing.expect(t, strings.contains(js, `"osc7501":{"state":"blocked","kind":"question","app":"claude-code","message":"Which \"file\"?","records":1,"at":`), js)
	_ = a_pi
	// the event names the state, never the message
	ev := command_json(Program_Status{tab_id = a_sh, summary = {state = .Blocked, msg = "secret-ish"}}, true)
	testing.expect(t, !strings.contains(ev, "secret-ish"), ev)
	testing.expect(t, strings.contains(ev, `"state":"blocked"`), ev)
}

// A real libghostty-vt terminal (no child): the support query is answered,
// reports land in the Term's records, a prompt (OSC 133 A) ends them, and
// status_pump hands the tab its summary.
@(private = "file")
As_Reply :: struct {
	buf: [dynamic]u8,
}
@(private = "file")
as_reply: As_Reply

@(test)
status_terminal_end_to_end :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator() // State and `terms` outlive the test
	_, _, _, a_sh := as_reset()
	defer as_done()
	app_context = context // the callbacks run in it
	term := new(Term)
	defer {
		term_free(term)
		free(term)
	}
	testing.expect(t, term_init(term, 40, 4))
	status_fg = proc(p: ^Pty) -> i32 {return 5000} // a program (not the shell) in the foreground
	defer status_fg = pty_foreground_pgrp
	clear(&as_reply.buf)
	capture :: proc "c" (gt: gh.Terminal, ud: rawptr, data: [^]u8, n: c.size_t) {
		context = runtime.default_context()
		append(&as_reply.buf, ..data[:n])
	}
	gh.terminal_set(term.gt, .Write_Pty, rawptr(capture)) // no pty here
	w :: proc(term: ^Term, s: string) {gh.terminal_vt_write(term.gt, raw_data(s), len(s))}
	w(term, "\x1b]7501;?\x1b\\")
	testing.expectf(t, strings.has_prefix(string(as_reply.buf[:]), "\x1b]7501;?:states="), "reply %q", string(as_reply.buf[:]))
	w(term, "\x1b]7501;state=working:app=claude-code\x07")
	w(term, "\x1b]7501;state=blocked:id=sub/1:kind=auth:msg=VG9rZW4/\x07") // "Token?"
	w(term, "\x1b]7501;state=bogus\x07") // dropped by libghostty-vt
	testing.expect_value(t, len(term.prog.list), 2)
	term.running = true
	status_pump(a_sh, term)
	_, sh, _ := find_tab(a_sh)
	testing.expect_value(t, sh.prog.state, Prog_State.Blocked)
	testing.expect_value(t, sh.prog.kind, Prog_Kind.Auth)
	testing.expect_value(t, sh.prog.app, "claude-code") // inherited from the root
	testing.expect_value(t, sh.prog.msg, "Token?")
	testing.expect_value(t, sh.prog.records, 2)
	// nothing new: no command
	v := state.version
	status_pump(a_sh, term)
	testing.expect_value(t, state.version, v)
	// a new shell prompt ends working and blocked
	w(term, "\x1b]133;A\x07")
	status_pump(a_sh, term)
	testing.expect_value(t, sh.prog.state, Prog_State.None)
	// done survives the program's exit
	w(term, "\x1b]7501;state=working\x07")
	w(term, "\x1b]7501;state=done:id=x\x07")
	term.running = false
	status_pump(a_sh, term)
	testing.expect_value(t, sh.prog.state, Prog_State.Done)
	testing.expect_value(t, sh.prog.records, 1)
	// RIS clears everything
	w(term, "\x1bc")
	status_pump(a_sh, term)
	testing.expect_value(t, sh.prog.state, Prog_State.None)
	// an oversized message is cut (libghostty-vt decodes; we bound)
	big := strings.repeat("QUFB", 2000, context.temp_allocator) // "AAA" x 2000
	w(term, fmt.tprintf("\x1b]7501;state=error:msg=%s\x07", big))
	term.running = true
	status_pump(a_sh, term)
	testing.expect(t, len(sh.prog.msg) <= PROG_MSG_MAX, "message bounded")
	prog_summary_free(&sh.prog)
	_ = time.Second
}

@(private = "file")
as_fg: i32
@(private = "file")
as_fake_fg :: proc(p: ^Pty) -> i32 {return as_fg}

// A terminal (no child) for tab_id with a fake shell pid; stubs the
// foreground lookup. Returns the term (in `terms`) and a cleanup.
@(private = "file")
as_term :: proc(t: ^testing.T, tab_id: u64, pid: i32) -> ^Term {
	app_context = context
	term := new(Term)
	testing.expect(t, term_init(term, 40, 4))
	gh.terminal_set(term.gt, .Write_Pty, nil) // no pty: no replies
	term.running = true
	term.pty.pid = pid
	terms[tab_id] = term
	status_fg = as_fake_fg
	as_exe = "/bin/bash" // macOS's /bin/sh runs as bash
	status_exe = proc(p: ^Pty) -> string {return as_exe}
	return term
}

@(private = "file")
as_term_done :: proc() {
	for _, x in terms {
		x.pty.pid = 0
		term_free(x)
		free(x)
	}
	clear(&terms)
	status_fg = pty_foreground_pgrp
	status_exe = pty_child_exe
}

@(private = "file")
as_w :: proc(term: ^Term, s: string) {gh.terminal_vt_write(term.gt, raw_data(s), len(s))}

// MUST-FIX 1: a report read after its program already exited (`cat log`):
// the shell owns the foreground, so nothing runs that could be blocked.
@(test)
status_report_after_program_exit :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator() // State and `terms` outlive the test
	_, _, a_pi, a_sh := as_reset()
	defer as_done()
	defer as_term_done()
	sh_term := as_term(t, a_sh, 4242)
	as_fg = 4242 // the shell itself is in the foreground
	as_w(sh_term, "\x1b]7501;state=blocked:kind=permission:app=spoof\x07")
	status_pump(a_sh, sh_term)
	_, sh, _ := find_tab(a_sh)
	testing.expect_value(t, tab_status_view(sh^).dot, Row_Status.None)
	// unknown foreground (0): same
	as_fg = 0
	as_w(sh_term, "\x1b]7501;state=working\x07")
	status_pump(a_sh, sh_term)
	testing.expect_value(t, tab_status_view(sh^).dot, Row_Status.None)
	// a program in the foreground keeps its report
	as_fg = 5000
	as_w(sh_term, "\x1b]7501;state=working\x07")
	status_pump(a_sh, sh_term)
	testing.expect_value(t, tab_status_view(sh^).dot, Row_Status.Running)
	// a pi tab's own process may report (its pid is pi's, not a shell's)
	pi_term := as_term(t, a_pi, 7777)
	as_fg = 7777
	as_w(pi_term, "\x1b]7501;state=working\x07")
	status_pump(a_pi, pi_term)
	_, pt, _ := find_tab(a_pi)
	testing.expect_value(t, tab_status_view(pt^).dot, Row_Status.Running)
}

// SHOULD-FIX 2: done/error go once the program left and the tab was seen.
@(test)
status_error_goes_after_exit_and_seen :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator() // State and `terms` outlive the test
	_, _, _, a_sh := as_reset()
	defer as_done()
	defer as_term_done()
	term := as_term(t, a_sh, 4242)
	as_fg = 5000
	as_w(term, "\x1b]7501;state=working\x07")
	status_pump(a_sh, term)
	as_w(term, "\x1b]7501;state=error\x07")
	status_pump(a_sh, term)
	_, sh, _ := find_tab(a_sh)
	testing.expect_value(t, tab_status_view(sh^).dot, Row_Status.Error)
	// the program exits (the shell is back): still red, nobody saw it
	as_fg = 4242
	term.prog.checked = {}
	status_pump(a_sh, term)
	testing.expect_value(t, tab_status_view(sh^).dot, Row_Status.Error)
	// the user looks at it: gone
	run_command(Focus_Tab{tab_id = a_sh}, {kind = .UI})
	status_pump(a_sh, term)
	testing.expect_value(t, tab_status_view(sh^).dot, Row_Status.None)
	testing.expect_value(t, tab_status_view(sh^).source, Status_Source.None)
}

// SHOULD-FIX 3: the Running chip keeps a session whose pi works, though
// another of its tabs is unseen (stronger by rank).
@(test)
status_quick_filter_sees_working :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator() // State and `terms` outlive the test
	a, _, a_pi, a_sh := as_reset()
	defer as_done()
	run_command(Pi_Status_Update{tab_id = a_pi, agent = .Working}, {kind = .Panel, tab_id = a_pi})
	run_command(Set_Unread{tab_id = a_sh, unread = true}, {kind = .UI})
	st, _ := session_row_status(find_session(a))
	testing.expect_value(t, st, Row_Status.Unseen)
	state.sidebar.only_running = true
	defer state.sidebar.only_running = false
	found := false
	for r in sidebar_sessions(.Sessions) do if r.session.id == "pi-alpha" do found = true
	testing.expect(t, found, "sessions list keeps it")
	found = false
	for s in sidebar_open() do if s.pi_session_id == "pi-alpha" do found = true
	testing.expect(t, found, "Open group keeps it")
}

// SHOULD-FIX 4: the same report again is not a new event.
@(test)
status_same_report_one_event :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator() // State and `terms` outlive the test
	_, _, _, a_sh := as_reset()
	defer as_done()
	defer as_term_done()
	term := as_term(t, a_sh, 4242)
	as_fg = 5000
	n := status_events
	as_w(term, "\x1b]7501;state=working:msg=SGk=\x07")
	status_pump(a_sh, term)
	v := state.version
	as_w(term, "\x1b]7501;state=working:msg=SGk=\x07")
	status_pump(a_sh, term)
	as_w(term, "\x1b]7501;state=working:msg=SGk=\x07")
	status_pump(a_sh, term)
	testing.expect_value(t, status_events - n, 1)
	testing.expect_value(t, state.version, v)
	// a different message is
	as_w(term, "\x1b]7501;state=working:msg=SG8=\x07")
	status_pump(a_sh, term)
	testing.expect_value(t, status_events - n, 2)
}

// POLISH 6: only terminal tabs are marked unread.
@(test)
status_unread_terminal_tabs_only :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator() // State and `terms` outlive the test
	a, _, a_pi, _ := as_reset()
	defer as_done()
	s := find_session(a)
	ed := Tab{id = new_id(), kind = Editor_Tab{path = "/tmp/x.txt"}, title = "x.txt", status = .Running}
	append(&s.tabs, ed)
	s.active_tab = ed.id
	testing.expect(t, !run_command(Set_Unread{tab_id = ed.id, unread = true}, {kind = .UI}).ok, "an editor tab")
	testing.expect(t, run_command(Set_Unread{pi_session_id = "pi-alpha", unread = true}, {kind = .UI}).ok)
	_, et, _ := find_tab(ed.id)
	_, pt, _ := find_tab(a_pi)
	testing.expect(t, !et.unseen && pt.unseen, "its pi tab instead")
}

// After the dead-tab merge: a dead pi tab shows exited (its Restart bar says
// so), not the unseen dot it had; its live OSC 7501 records went at exit.
@(test)
status_dead_pi_tab_shows_exited :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator() // State and `terms` outlive the test
	a, _, a_pi, _ := as_reset()
	defer as_done()
	_, pt, _ := find_tab(a_pi)
	pt.unseen = true
	testing.expect_value(t, tab_status_view(pt^).dot, Row_Status.Unseen)
	pt.status = .Exited
	testing.expect_value(t, tab_status_view(pt^).dot, Row_Status.Exited)
	st, _ := session_row_status(find_session(a))
	testing.expect_value(t, st, Row_Status.Exited)
}

// `exec` into an agent keeps the shell's pid (its own process
// group): while the pid no longer runs the shell, its reports stand.
@(private = "file")
as_exe: string
@(test)
status_exec_into_agent :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator() // State and `terms` outlive the test
	_, _, _, a_sh := as_reset()
	defer as_done()
	defer as_term_done()
	term := as_term(t, a_sh, 4242)
	as_fg = 4242 // the tab's own pid holds the foreground
	as_exe = "/opt/agent/bin/claude" // exec'd
	as_w(term, "\x1b]7501;state=working\x07")
	status_pump(a_sh, term)
	_, sh, _ := find_tab(a_sh)
	testing.expect_value(t, tab_status_view(sh^).dot, Row_Status.Running)
	// still the shell (a report read after its program exited): dropped
	as_exe = "/bin/zsh"
	as_w(term, "\x1b]7501;state=blocked\x07")
	status_pump(a_sh, term)
	testing.expect_value(t, tab_status_view(sh^).dot, Row_Status.None)
	testing.expect(t, is_shell_exe("/bin/sh") && is_shell_exe("/opt/homebrew/bin/fish") && !is_shell_exe("/usr/local/bin/node") && !is_shell_exe("") && !is_shell_exe("/usr/bin/claude"))
}
