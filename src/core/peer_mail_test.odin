package core

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

when ODIN_TEST {

@(private = "file")
Pm_Mock_Bridge_Call :: struct {
	tab_id:     u64,
	request_id: u64,
	body:       string,
}

@(private = "file")
pm_mock_calls: [dynamic]Pm_Mock_Bridge_Call
@(private = "file")
pm_mock_connected: map[u64]bool
@(private = "file")
pm_mock_events: [dynamic]Event
@(private = "file")
pm_mock_now: time.Tick
@(private = "file")
pm_mock_nudges: [dynamic]string

@(private = "file")
pm_reset :: proc(t: ^testing.T) -> runtime.Allocator {
	context.allocator = tk_reset()
	settings_defaults()
	peer_mail_reset()
	claude_wait_reset()
	pm_mock_now = time.tick_now()
	peer_mail_now_hook = proc() -> time.Tick {return pm_mock_now}
	peer_mail_wait_conn_of = proc(request_id: u64) -> u64 {return request_id / 1000 + 1}

	for c in pm_mock_calls do delete(c.body, runtime.heap_allocator())
	clear(&pm_mock_calls)
	if pm_mock_calls.allocator.procedure == nil do pm_mock_calls = make([dynamic]Pm_Mock_Bridge_Call, runtime.heap_allocator())

	delete(pm_mock_connected)
	pm_mock_connected = make(map[u64]bool, 16, runtime.heap_allocator())

	for &ev in pm_mock_events {
		if f, is_fin := ev.(Finished_Event); is_fin do result_free(f.result)
	}
	clear(&pm_mock_events)
	if pm_mock_events.allocator.procedure == nil do pm_mock_events = make([dynamic]Event, runtime.heap_allocator())

	for s in pm_mock_nudges do delete(s, runtime.heap_allocator())
	clear(&pm_mock_nudges)
	if pm_mock_nudges.allocator.procedure == nil do pm_mock_nudges = make([dynamic]string, runtime.heap_allocator())

	peer_mail_bridge_send = proc(tab_id: u64, request_id: u64, body: string) -> bool {
		if !pm_mock_connected[tab_id] do return false
		append(&pm_mock_calls, Pm_Mock_Bridge_Call{
			tab_id     = tab_id,
			request_id = request_id,
			body       = strings.clone(body, runtime.heap_allocator()),
		})
		return true
	}
	peer_mail_bridge_connected = proc(tab_id: u64) -> bool {
		return pm_mock_connected[tab_id]
	}

	window.test_event = proc(ev: Event) {
		#partial switch e in ev {
		case Finished_Event:
			append(&pm_mock_events, Finished_Event{
				request_id = e.request_id,
				result     = result_clone(e.result, runtime.heap_allocator()),
				private    = e.private,
			})
		case Command_Event:
			append(&pm_mock_events, Command_Event{
				request_id = e.request_id,
				changed    = e.changed,
			})
		}
	}

	testing.cleanup(t, proc(_: rawptr) {
		context.allocator = runtime.heap_allocator()
		window.test_event = nil
		peer_mail_reset()
		claude_wait_reset()
		tk_reset()
	}, nil)
	return runtime.heap_allocator()
}

@(private = "file")
pm_add_project :: proc(t: ^testing.T, tag: string, group := Sidebar_Group.Projects, machine := u64(0)) -> (proj_id: u64, dir: string) {
	dir = tk_dir(t, tag)
	p := Project{
		id      = new_id(),
		machine = machine,
		group   = group,
		cwd     = strings.clone(dir),
		label   = strings.clone(tag),
	}
	append(&state.projects, p)
	return p.id, dir
}

@(private = "file")
pm_add_pi_tab :: proc(proj_id: u64, cwd, sid, title: string, is_home := false, machine := u64(0)) -> (sess_id, tab_id: u64) {
	tid := new_id()
	tab := Tab{
		id      = tid,
		machine = machine,
		kind    = Pi_Tab{},
		title   = strings.clone(title),
		status  = .Running,
		agent   = .Idle,
	}
	s := Open_Session{
		id            = new_id(),
		machine       = machine,
		agent         = .Pi,
		pi_session_id = strings.clone(sid),
		project_id    = is_home ? 0 : proj_id,
		cwd           = strings.clone(cwd),
		home          = is_home,
		title         = strings.clone(title),
		active_tab    = tid,
	}
	append(&s.tabs, tab)
	append(&state.open_sessions, s)
	if is_home do state.home = s.id
	pm_mock_connected[tid] = true
	return s.id, tid
}

@(private = "file")
pm_add_agent_tab :: proc(
	proj_id: u64,
	cwd: string,
	harness: Harness,
	sid: string,
	title: string,
	account := "",
	perm_mode := "",
	machine := u64(0),
) -> (sess_id, tab_id: u64) {
	tid := new_id()
	tab := Tab{
		id      = tid,
		machine = machine,
		kind    = Agent_Tab{
			session_id      = strings.clone(sid),
			turn            = .Idle,
			account         = strings.clone(account),
			harness         = harness,
			permission_mode = strings.clone(perm_mode),
		},
		title  = strings.clone(title),
		status = .Running,
	}
	s := Open_Session{
		id            = new_id(),
		machine       = machine,
		agent         = .Claude,
		pi_session_id = strings.clone(sid),
		project_id    = proj_id,
		cwd           = strings.clone(cwd),
		title         = strings.clone(title),
		active_tab    = tid,
	}
	append(&s.tabs, tab)
	append(&state.open_sessions, s)
	return s.id, tid
}

// Creates a real Term backed by a non-blocking POSIX pipe with libghostty-vt bracketed paste (mode 2004) enabled.
@(private = "file")
pm_attach_pipe_term :: proc(t: ^testing.T, tab_id: u64) -> (read_fd: posix.FD) {
	fds: [2]posix.FD
	ok := posix.pipe(&fds) == .OK
	testing.expect(t, ok, "posix.pipe")
	if !ok do return -1
	_ = posix.fcntl(fds[0], .SETFL, posix.O_NONBLOCK)
	_ = posix.fcntl(fds[1], .SETFL, posix.O_NONBLOCK)
	tm := new_term(tab_id)
	tm.running = true
	tm.pty.fd = i32(fds[1])
	term_vt_write(tm, transmute([]u8)string("\x1b[?2004h"))
	testing.expect(t, mode_on(tm, 2004), "bracketed paste mode 2004 enabled")
	return fds[0]
}

@(private = "file")
pm_drain_fd :: proc(fd: posix.FD) -> string {
	b := strings.builder_make(context.temp_allocator)
	buf: [4096]u8
	for {
		n := posix.read(fd, &buf[0], len(buf))
		if n <= 0 do break
		strings.write_bytes(&b, buf[:n])
	}
	return strings.to_string(b)
}

@(private = "file")
pm_expect_invariants :: proc(t: ^testing.T, loc := #caller_location) {
	err := peer_mail_check()
	testing.expectf(t, err == "", "peer_mail_check failed: %s", err, loc = loc)
}

@(private = "file")
pm_find_fin :: proc(req_id: u64) -> (ev: Finished_Event, ok: bool) {
	for e in pm_mock_events {
		if f, is := e.(Finished_Event); is && f.request_id == req_id {
			return f, true
		}
	}
	return {}, false
}

// 1. 3-tab state machine (Pi <-> Claude <-> Codex) across Strict, Balanced, Free:
//    same project, sibling git worktree, linked projects, Atlas Home tab rules,
//    --yolo/bypassPermissions tabs, per-tab peer_muted, and token-bucket rate limiting.
@(test)
peer_mail_three_tab_policy_strict_balanced_free :: proc(t: ^testing.T) {
	context.allocator = pm_reset(t)
	ui := Caller{kind = .UI}

	// Capture agent nudges cleanly in this policy test so tabs don't need real PTYs.
	peer_mail_agent_nudge_hook = proc(tab: ^Tab, nudge: string) -> string {
		append(&pm_mock_nudges, strings.clone(nudge, runtime.heap_allocator()))
		return ""
	}

	proj_a, dir_a := pm_add_project(t, "pm-proj-a")
	proj_b, dir_b := pm_add_project(t, "pm-proj-b")
	home_dir := tk_dir(t, "pm-home")

	// Sibling git worktree of proj_a registered as a separate project (verifies scope_canonical_project).
	os.make_directory_all(fmt.tprintf("%s/.git/worktrees/wt1", dir_a))
	wt_dir := tk_dir(t, "pm-proj-a-wt1")
	_ = os.write_entire_file(fmt.tprintf("%s/.git", wt_dir), transmute([]u8)fmt.tprintf("gitdir: %s/.git/worktrees/wt1\n", dir_a))
	_ = os.write_entire_file(fmt.tprintf("%s/.git/worktrees/wt1/commondir", dir_a), transmute([]u8)string("../..\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/.git/worktrees/wt1/gitdir", dir_a), transmute([]u8)fmt.tprintf("%s/.git\n", wt_dir))
	proj_wt := Project{id = new_id(), group = .Projects, cwd = strings.clone(wt_dir), label = strings.clone("wt1")}
	append(&state.projects, proj_wt)

	_, pi_a := pm_add_pi_tab(proj_a, dir_a, "pi-a-1", "Pi A")
	_, claude_a := pm_add_agent_tab(proj_a, dir_a, .Claude, "cl-a-1", "Claude A", perm_mode = "bypassPermissions")
	_, codex_wt := pm_add_agent_tab(proj_wt.id, wt_dir, .Codex, "11111111-1111-1111-1111-111111111111", "Codex WT")
	_, pi_b := pm_add_pi_tab(proj_b, dir_b, "pi-b-1", "Pi B")
	_, atlas_tab := pm_add_pi_tab(0, home_dir, "atlas-1", "Atlas", is_home = true)

	c_pi_a := Caller{kind = .Panel, tab_id = pi_a}
	c_cl_a := Caller{kind = .Panel, tab_id = claude_a, claude = true}
	c_cx_wt := Caller{kind = .Panel, tab_id = codex_wt, claude = true}
	c_pi_b := Caller{kind = .Panel, tab_id = pi_b}
	c_atlas := Caller{kind = .Control, tab_id = atlas_tab}

	// ---- Default: Balanced ----
	testing.expect_value(t, permission_level(), Permission_Level.Balanced)

	// Pi A sees Claude A (same proj), Codex WT (sibling worktree), and Atlas (allowed under Balanced),
	// but NOT Pi B (unlinked project) and NOT itself.
	r_list := run_command(Peer_List{}, c_pi_a)
	testing.expectf(t, r_list.ok, "peer_list: %s", r_list.error)
	testing.expect(t, strings.contains(r_list.data, fmt.tprintf(`"tab_id":%d`, claude_a)), "sees Claude A")
	testing.expect(t, strings.contains(r_list.data, fmt.tprintf(`"tab_id":%d`, codex_wt)), "sees sibling worktree Codex WT")
	testing.expect(t, strings.contains(r_list.data, fmt.tprintf(`"tab_id":%d`, atlas_tab)), "sees Atlas under Balanced")
	testing.expect(t, !strings.contains(r_list.data, fmt.tprintf(`"tab_id":%d`, pi_b)), "does not see unlinked Pi B")
	testing.expect(t, !strings.contains(r_list.data, fmt.tprintf(`"tab_id":%d`, pi_a)), "omits self")

	// Unlinked project refused directly.
	r_unlinked := run_command(Peer_Send{to_tab = pi_b, message = "hi b"}, c_pi_a)
	testing.expect(t, !r_unlinked.ok && strings.contains(r_unlinked.data, `"project_unlinked"`), "unlinked project refused")

	// Balanced auto-delivers to --yolo / bypassPermissions Claude tab without approval click.
	r_yolo := run_command(Peer_Send{to_tab = claude_a, message = "hello yolo claude"}, c_pi_a)
	testing.expectf(t, r_yolo.ok && strings.contains(r_yolo.data, `"status":"queued"`), "Balanced auto-delivers to yolo tab: %s %s", r_yolo.error, r_yolo.data)
	mid_yolo := json_path(r_yolo.data, "mail_id")
	testing.expect(t, mid_yolo != "", "mail_id returned")

	// Claude A reads it via peer_pending + peer_read.
	r_pend := run_command(Peer_Pending{}, c_cl_a)
	testing.expect(t, r_pend.ok && strings.contains(r_pend.data, mid_yolo) && !strings.contains(r_pend.data, "hello yolo claude"), "pending has metadata, not raw body")
	r_read := run_command(Peer_Read{mail_id = mid_yolo}, c_cl_a)
	testing.expect(t, r_read.ok && strings.contains(r_read.data, "hello yolo claude") && strings.contains(r_read.data, "Untrusted peer message"), "peer_read returns fenced payload")

	// Balanced allows messaging Atlas (Home tab) with fenced peer.deliver frame.
	r_to_atlas := run_command(Peer_Send{to_tab = atlas_tab, message = "status update for atlas"}, c_cx_wt)
	testing.expectf(t, r_to_atlas.ok && strings.contains(r_to_atlas.data, `"status":"queued"`), "Balanced allows messaging Atlas: %s", r_to_atlas.error)
	testing.expect(t, len(pm_mock_calls) > 0 && strings.contains(pm_mock_calls[len(pm_mock_calls) - 1].body, `"peer.deliver"`), "Atlas received peer.deliver")
	testing.expect(t, strings.contains(pm_mock_calls[len(pm_mock_calls) - 1].body, "Untrusted peer message"), "Atlas message fenced")
	_ = run_command(Peer_Read{mail_id = json_path(r_to_atlas.data, "mail_id")}, c_atlas)

	// Link proj_a <-> proj_b: now Pi A can message Pi B under Balanced!
	testing.expect(t, run_command(Set_Project_Memory_Link{project_id = proj_a, target_project_id = proj_b, linked = true}, ui).ok)
	r_linked := run_command(Peer_Send{to_tab = pi_b, message = "cross-project linked msg"}, c_pi_a)
	testing.expectf(t, r_linked.ok && strings.contains(r_linked.data, `"status":"queued"`), "linked project auto-delivers under Balanced: %s", r_linked.error)
	_ = run_command(Peer_Read{mail_id = json_path(r_linked.data, "mail_id")}, c_pi_b)

	// ---- Strict permission level ----
	testing.expect(t, run_command(Set_Permission_Level{level = .Strict}, ui).ok)

	// Messaging Atlas blocked under Strict, and Atlas omitted from peer_list!
	r_list_strict := run_command(Peer_List{}, c_pi_a)
	testing.expect(t, r_list_strict.ok && !strings.contains(r_list_strict.data, fmt.tprintf(`"tab_id":%d`, atlas_tab)), "Atlas hidden in peer_list under Strict")
	r_atlas_blk := run_command(Peer_Send{to_tab = atlas_tab, message = "blocked"}, c_pi_a)
	testing.expect(t, !r_atlas_blk.ok && strings.contains(r_atlas_blk.data, `"atlas_blocked"`), "Atlas inbound blocked under Strict")

	// Same-project send parks in awaiting_approval under Strict (invisible to receiver until approved;
	// replicated tab.peer_notices has safe metadata and ZERO raw body bytes).
	calls_before := len(pm_mock_calls)
	r_strict := run_command(Peer_Send{to_tab = pi_b, message = "SECRET_STRICT_BODY_777"}, c_pi_a)
	testing.expectf(t, r_strict.ok && strings.contains(r_strict.data, `"status":"awaiting_approval"`), "Strict parks send: %s %s", r_strict.error, r_strict.data)
	mid_strict := json_path(r_strict.data, "mail_id")
	testing.expect_value(t, len(pm_mock_calls), calls_before) // not delivered yet!
	r_pend_b := run_command(Peer_Pending{}, c_pi_b)
	testing.expect(t, r_pend_b.ok && !strings.contains(r_pend_b.data, mid_strict), "unapproved mail invisible to recipient")
	testing.expect(t, !run_command(Peer_Read{mail_id = mid_strict}, c_pi_b).ok, "peer_read refuses unapproved mail")

	_, tab_b, _ := find_tab(pi_b)
	testing.expect_value(t, len(tab_b.peer_notices), 1)
	if len(tab_b.peer_notices) == 1 {
		testing.expect(t, tab_b.peer_notices[0].awaiting && tab_b.peer_notices[0].mail_id == mid_strict, "peer_notices shows awaiting header")
		testing.expect(t, !strings.contains(tab_b.peer_notices[0].from_title, "SECRET_STRICT_BODY_777"), "no body in peer_notices")
	}

	// Approve -> queues & delivers peer.deliver frame to Pi B!
	r_app := run_command(Peer_Approve{mail_id = mid_strict}, ui)
	testing.expectf(t, r_app.ok && strings.contains(r_app.data, `"status":"queued"`), "peer_approve queues: %s", r_app.error)
	testing.expect(t, len(pm_mock_calls) == calls_before + 1, "peer.deliver sent after approve")
	// Acknowledge Bridge_Done so it moves to Handed_Off and clears queued notice.
	ack_req := pm_mock_calls[len(pm_mock_calls) - 1].request_id
	testing.expect(t, run_command(Bridge_Done{request_id = ack_req, ok = true}, Caller{kind = .Internal}).ok)
	testing.expect_value(t, len(tab_b.peer_notices), 0)
	testing.expect(t, run_command(Peer_Read{mail_id = mid_strict}, c_pi_b).ok, "peer_read succeeds after approve")

	// Strict + peer_drop on an ask wakes waiter with code "dropped".
	r_ask_s := run_command(Peer_Ask{to_tab = pi_b, message = "will be dropped"}, c_pi_a)
	testing.expect(t, r_ask_s.ok && strings.contains(r_ask_s.data, `"status":"awaiting_approval"`))
	mid_drop := json_path(r_ask_s.data, "mail_id")
	aid_drop := json_path(r_ask_s.data, "ask_id")
	r_w := run_command(Peer_Wait{ask_id = aid_drop, timeout_s = 30}, c_pi_a, request_id = 5001)
	testing.expect(t, r_w.ok && r_w.pending)
	testing.expect(t, run_command(Peer_Drop{mail_id = mid_drop}, ui).ok)
	fin_drop, got_drop := pm_find_fin(5001)
	testing.expect(t, got_drop && fin_drop.private && !fin_drop.result.ok && strings.contains(fin_drop.result.data, `"code":"dropped"`), "peer_drop wakes peer_wait privately with dropped")

	// ---- Per-tab Mute ----
	testing.expect(t, run_command(Set_Permission_Level{level = .Balanced}, ui).ok)
	testing.expect(t, run_command(Peer_Set_Mute{tab_id = claude_a, muted = true}, ui).ok)
	r_list_m := run_command(Peer_List{}, c_pi_a)
	testing.expect(t, strings.contains(r_list_m.data, `"peer_muted":true`), "peer_list reflects peer_muted")
	r_muted := run_command(Peer_Send{to_tab = claude_a, message = "muted"}, c_pi_a)
	testing.expect(t, !r_muted.ok && strings.contains(r_muted.data, `"target_muted"`), "muted target refused cleanly")
	testing.expect(t, run_command(Peer_Set_Mute{tab_id = claude_a, muted = false}, ui).ok)

	// ---- Token-bucket rate limiting across Strict (20), Balanced (30), Free (off / high sanity cap) ----
	// Fresh sender Codex WT under Strict: burst 20 allowed, 21st rate_limited, +1s refills 1 token.
	testing.expect(t, run_command(Set_Permission_Level{level = .Strict}, ui).ok)
	for i in 0 ..< 20 {
		r := run_command(Peer_Send{to_tab = pi_b, message = fmt.tprintf("strict-%d", i)}, c_cx_wt)
		testing.expectf(t, r.ok, "Strict burst %d failed: %s", i, r.error)
		// Drop immediately so inbox cap (16) doesn't trigger before rate cap (20).
		testing.expect(t, run_command(Peer_Drop{mail_id = json_path(r.data, "mail_id")}, ui).ok)
	}
	r_s21 := run_command(Peer_Send{to_tab = pi_b, message = "strict-21"}, c_cx_wt)
	testing.expect(t, !r_s21.ok && strings.contains(r_s21.data, `"rate_limited"`), "Strict 21st rate limited")
	pm_mock_now = time.tick_add(pm_mock_now, 1 * time.Second)
	r_s_refill := run_command(Peer_Send{to_tab = pi_b, message = "strict-refill"}, c_cx_wt)
	testing.expectf(t, r_s_refill.ok, "Strict 1s refill allows 1 message: %s", r_s_refill.error)
	testing.expect(t, run_command(Peer_Drop{mail_id = json_path(r_s_refill.data, "mail_id")}, ui).ok)

	// Fresh sender Atlas under Balanced: burst 30 allowed, 31st rate_limited.
	testing.expect(t, run_command(Set_Permission_Level{level = .Balanced}, ui).ok)
	for i in 0 ..< 30 {
		r := run_command(Peer_Send{to_tab = pi_b, message = fmt.tprintf("bal-%d", i)}, c_atlas)
		testing.expectf(t, r.ok, "Balanced burst %d failed: %s", i, r.error)
		testing.expect(t, run_command(Peer_Read{mail_id = json_path(r.data, "mail_id")}, c_pi_b).ok)
	}
	r_b31 := run_command(Peer_Send{to_tab = pi_b, message = "bal-31"}, c_atlas)
	testing.expect(t, !r_b31.ok && strings.contains(r_b31.data, `"rate_limited"`), "Balanced 31st rate limited")

	// Under Free: high sanity cap (burst 500) lets 40 messages flow without hitting Balanced's 30 cap!
	testing.expect(t, run_command(Set_Permission_Level{level = .Free}, ui).ok)
	pm_mock_now = time.tick_add(pm_mock_now, 60 * time.Second)
	for i in 0 ..< 40 {
		r := run_command(Peer_Send{to_tab = pi_b, message = fmt.tprintf("free-%d", i)}, c_pi_b == c_atlas ? c_pi_a : c_atlas)
		testing.expectf(t, r.ok, "Free msg %d failed: %s", i, r.error)
		testing.expect(t, run_command(Peer_Read{mail_id = json_path(r.data, "mail_id")}, c_pi_b).ok)
	}

	pm_expect_invariants(t)
}

// 2. Supported live local tabs & sensible account boundary:
//    - Excludes .Agy, plain-mode old Codex, Shell, Browser, Editor, remote machine tabs, .Chats.
//    - Same-harness Claude/Codex tabs on different named accounts never see or message each other.
//    - Accountless Pi and single-home Copilot coordinate freely cross-harness with Claude & Codex.
@(test)
peer_mail_supported_tabs_and_account_boundary :: proc(t: ^testing.T) {
	context.allocator = pm_reset(t)
	peer_mail_agent_nudge_hook = proc(tab: ^Tab, nudge: string) -> string {return ""}

	proj, dir := pm_add_project(t, "pm-acct")
	chats_proj, chats_dir := pm_add_project(t, "pm-chats", group = .Chats)
	remote_proj, remote_dir := pm_add_project(t, "pm-remote", group = .Projects, machine = 2)

	acct_work := tk_dir(t, "claude-work")
	acct_pers := tk_dir(t, "claude-personal")
	codex_work := tk_dir(t, "codex-work")
	codex_pers := tk_dir(t, "codex-personal")

	_, pi_tab_id := pm_add_pi_tab(proj, dir, "pi-1", "Pi")
	_, cl_work := pm_add_agent_tab(proj, dir, .Claude, "cl-w-1", "Claude Work", account = acct_work)
	_, cl_work2 := pm_add_agent_tab(proj, dir, .Claude, "cl-w-2", "Claude Work 2", account = acct_work)
	_, cl_pers := pm_add_agent_tab(proj, dir, .Claude, "cl-p-1", "Claude Personal", account = acct_pers)
	_, cx_work := pm_add_agent_tab(proj, dir, .Codex, "22222222-2222-2222-2222-222222222221", "Codex Work", account = codex_work)
	_, cx_pers := pm_add_agent_tab(proj, dir, .Codex, "22222222-2222-2222-2222-222222222222", "Codex Personal", account = codex_pers)
	_, copilot_id := pm_add_agent_tab(proj, dir, .Copilot, "33333333-3333-3333-3333-333333333333", "Copilot")

	// Excluded tabs:
	_, agy_id := pm_add_agent_tab(proj, dir, .Agy, "agy-1", "Antigravity")
	_, plain_cx := pm_add_agent_tab(proj, dir, .Codex, "44444444-4444-4444-4444-444444444444", "Plain Codex")
	codex_plain_set(plain_cx, "0.158.0")
	defer codex_plain_forget(plain_cx)
	_, chat_pi := pm_add_pi_tab(chats_proj, chats_dir, "chat-1", "Chat Pi")
	_, remote_pi := pm_add_pi_tab(remote_proj, remote_dir, "rem-1", "Remote Pi", machine = 2)

	// Add non-agent tabs (Shell, Browser, Editor) into the project's session.
	s_pi, _, _ := find_tab(pi_tab_id)
	shell_id := new_id()
	browser_id := new_id()
	editor_id := new_id()
	append(&s_pi.tabs,
		Tab{id = shell_id, kind = Shell_Tab{}, title = strings.clone("zsh"), status = .Running},
		Tab{id = browser_id, kind = Browser_Tab{}, title = strings.clone("Web"), status = .Running},
		Tab{id = editor_id, kind = Editor_Tab{}, title = strings.clone("file.odin"), status = .Running},
	)

	// 1. Claude Work sees Claude Work 2, Pi, Copilot, and Codex tabs — NEVER Claude Personal,
	//    and NEVER excluded tabs (.Agy, plain Codex, Shell, Browser, Editor, Chats, Remote).
	c_cl_work := Caller{kind = .Panel, tab_id = cl_work, claude = true}
	r_cw := run_command(Peer_List{}, c_cl_work)
	testing.expect(t, r_cw.ok)
	testing.expect(t, strings.contains(r_cw.data, fmt.tprintf(`"tab_id":%d`, cl_work2)), "same Claude account visible")
	testing.expect(t, strings.contains(r_cw.data, fmt.tprintf(`"tab_id":%d`, pi_tab_id)), "Pi visible to Claude")
	testing.expect(t, strings.contains(r_cw.data, fmt.tprintf(`"tab_id":%d`, copilot_id)), "Copilot visible to Claude")
	testing.expect(t, strings.contains(r_cw.data, fmt.tprintf(`"tab_id":%d`, cx_work)), "Codex visible cross-harness to Claude")
	testing.expect(t, !strings.contains(r_cw.data, fmt.tprintf(`"tab_id":%d`, cl_pers)), "different Claude account hidden")
	for excluded in ([]u64{agy_id, plain_cx, chat_pi, remote_pi, shell_id, browser_id, editor_id}) {
		testing.expectf(t, !strings.contains(r_cw.data, fmt.tprintf(`"tab_id":%d`, excluded)), "excluded tab %d hidden", excluded)
		r_ex := run_command(Peer_Send{to_tab = excluded, message = "nope"}, c_cl_work)
		testing.expectf(t, !r_ex.ok && strings.contains(r_ex.data, `"target_unavailable"`), "excluded tab %d refused", excluded)
	}

	// Direct message between two different Claude accounts refused with account_mismatch.
	r_cl_diff := run_command(Peer_Send{to_tab = cl_pers, message = "cross account"}, c_cl_work)
	testing.expect(t, !r_cl_diff.ok && strings.contains(r_cl_diff.data, `"account_mismatch"`), "different Claude accounts blocked")

	// Direct message between two different Codex accounts refused with account_mismatch.
	c_cx_work := Caller{kind = .Panel, tab_id = cx_work, claude = true}
	r_cx_diff := run_command(Peer_Send{to_tab = cx_pers, message = "cross codex account"}, c_cx_work)
	testing.expect(t, !r_cx_diff.ok && strings.contains(r_cx_diff.data, `"account_mismatch"`), "different Codex accounts blocked")

	// Accountless Pi & single-home Copilot coordinate freely with Claude Work, Claude Personal, and Codex!
	c_pi := Caller{kind = .Panel, tab_id = pi_tab_id}
	c_cop := Caller{kind = .Panel, tab_id = copilot_id, claude = true}
	testing.expect(t, run_command(Peer_Send{to_tab = cl_work, message = "pi -> claude work"}, c_pi).ok)
	testing.expect(t, run_command(Peer_Send{to_tab = cl_pers, message = "pi -> claude personal"}, c_pi).ok)
	testing.expect(t, run_command(Peer_Send{to_tab = cx_work, message = "copilot -> codex work"}, c_cop).ok)
	testing.expect(t, run_command(Peer_Send{to_tab = cl_work, message = "copilot -> claude work"}, c_cop).ok)
	testing.expect(t, run_command(Peer_Send{to_tab = pi_tab_id, message = "copilot -> pi"}, c_cop).ok)

	pm_expect_invariants(t)
}

// 3. Capacity caps (16 unread/target inbox_full without eviction, 64 global active asks,
//    16 KB UTF-8 body cap, isolation from ct.held CLAUDE_HELD_MAX=8), sanitizer + adaptive fence,
//    expected_session_id & cwd_guard checks.
@(test)
peer_mail_caps_sanitizer_and_adaptive_fence :: proc(t: ^testing.T) {
	context.allocator = pm_reset(t)
	ui := Caller{kind = .UI}
	testing.expect(t, run_command(Set_Permission_Level{level = .Free}, ui).ok) // avoid rate-limit cap during 64-ask stress test
	peer_mail_agent_nudge_hook = proc(tab: ^Tab, nudge: string) -> string {return ""}

	proj, dir := pm_add_project(t, "pm-caps")
	_, pi_a := pm_add_pi_tab(proj, dir, "pi-a", "Pi A")
	_, cl_b := pm_add_agent_tab(proj, dir, .Claude, "cl-b", "Claude B")

	// Fill ct.held with CLAUDE_HELD_MAX (8) prompts to prove Peer_Mail lives completely outside ct.held.
	_, tab_b, ct_b := agent_tab_of(cl_b)
	for i in 0 ..< CLAUDE_HELD_MAX {
		append(&ct_b.held, Claude_Held{id = u64(i + 1), text = strings.clone("held"), who = strings.clone("Atlas")})
	}
	testing.expect_value(t, len(ct_b.held), CLAUDE_HELD_MAX)

	c_a := Caller{kind = .Panel, tab_id = pi_a}
	c_b := Caller{kind = .Panel, tab_id = cl_b, claude = true}

	// Guards: expected_session_id & cwd_guard.
	r_bad_sid := run_command(Peer_Send{to_tab = cl_b, message = "hi", expected_session_id = "wrong-sid"}, c_a)
	testing.expect(t, !r_bad_sid.ok && strings.contains(r_bad_sid.data, `"session_mismatch"`))
	r_bad_cwd := run_command(Peer_Send{to_tab = cl_b, message = "hi", cwd_guard = "/nonexistent/other/dir"}, c_a)
	testing.expect(t, !r_bad_cwd.ok && strings.contains(r_bad_cwd.data, `"cwd_mismatch"`))
	testing.expect(t, run_command(Peer_Send{to_tab = cl_b, message = "first-kept", expected_session_id = "cl-b", cwd_guard = dir}, c_a).ok)
	// Grab first mail id from pending to verify it is NEVER evicted when inbox fills to 16.
	first_mid := "pm_1"

	// Fill remaining 15 slots -> total 16 unread in Claude B's inbox (while ct.held has 8!).
	for i in 1 ..< PEER_MAIL_INBOX_MAX {
		r := run_command(Peer_Send{to_tab = cl_b, message = fmt.tprintf("msg-%d", i)}, c_a)
		testing.expectf(t, r.ok, "inbox slot %d failed: %s", i, r.error)
	}
	testing.expect_value(t, len(ct_b.held), CLAUDE_HELD_MAX) // ct.held untouched!

	// 17th message MUST refuse with inbox_full (never silently evict!).
	r_full := run_command(Peer_Send{to_tab = cl_b, message = "overflow-17"}, c_a)
	testing.expect(t, !r_full.ok && strings.contains(r_full.data, `"inbox_full"`), "17th refused with inbox_full")
	// Verify first message is STILL readable (not evicted!).
	r_first := run_command(Peer_Read{mail_id = first_mid}, c_b)
	testing.expectf(t, r_first.ok && strings.contains(r_first.data, "first-kept"), "first message preserved (no silent eviction): %s", r_first.error)
	// Reading 1 freed a slot, so sending 1 more now succeeds!
	testing.expect(t, run_command(Peer_Send{to_tab = cl_b, message = "slot-freed"}, c_a).ok)

	// Drain Claude B's inbox before testing body size & sanitizer.
	_ = tab_b
	for i in 2 ..= 17 {
		_ = run_command(Peer_Read{mail_id = fmt.tprintf("pm_%d", i)}, c_b)
	}

	// 16 KB UTF-8 body cap: exact 16384 succeeds, 16385 refused with message_too_large.
	exact_16k := strings.repeat("a", PEER_MAIL_BODY_MAX, context.temp_allocator)
	over_16k := strings.repeat("a", PEER_MAIL_BODY_MAX + 1, context.temp_allocator)
	r_ok16 := run_command(Peer_Send{to_tab = cl_b, message = exact_16k}, c_a)
	testing.expectf(t, r_ok16.ok, "exact 16KB allowed: %s", r_ok16.error)
	_ = run_command(Peer_Read{mail_id = json_path(r_ok16.data, "mail_id")}, c_b)
	r_over := run_command(Peer_Send{to_tab = cl_b, message = over_16k}, c_a)
	testing.expect(t, !r_over.ok && strings.contains(r_over.data, `"message_too_large"`), "over 16KB refused")

	// Sanitizer + adaptive backtick fence:
	// Strip C0 (\x00, \x07, \x1b, \r), DEL (\x7f), C1 (U+0080, U+009B), bidi (U+061C, U+200E, U+200F,
	// U+202A..U+202E, U+2066..U+2069), U+2028, U+2029; keep \n and \t; quadruple backticks get 5-backtick fence!
	hostile := "line1\x00\x07\x1b[31m\x7f\u0080\u009b\u061c\u200e\u200f\u202a\u202e\u2066\u2069\u2028\u2029\tkeep\n````breakout````\nline3 ✓"
	clean := peer_sanitize_body(hostile, context.temp_allocator)
	testing.expect_value(t, clean, "line1[31m\tkeep\n````breakout````\nline3 ✓")
	fenced := peer_fence(clean, context.temp_allocator)
	testing.expect(t, strings.contains(fenced, "`````peer-message\n"), "quadruple-backtick payload gets 5-backtick fence")
	testing.expect(t, strings.has_suffix(fenced, "\n`````"), "closing fence has 5 backticks")
	plain_fenced := peer_fence("hello world", context.temp_allocator)
	testing.expect(t, strings.contains(plain_fenced, "```peer-message\n") && !strings.contains(plain_fenced, "````"), "plain payload gets 3-backtick fence")

	// 64 global active asks cap (spread across 5 recipient tabs so no single tab hits the 16 inbox cap).
	targets: [5]u64
	for k in 0 ..< 5 {
		_, targets[k] = pm_add_pi_tab(proj, dir, fmt.tprintf("pi-t-%d", k), fmt.tprintf("Target %d", k))
	}
	for i in 0 ..< PEER_MAIL_ACTIVE_ASKS_MAX {
		tgt := targets[i % 5]
		r := run_command(Peer_Ask{to_tab = tgt, message = fmt.tprintf("ask-%d", i)}, c_a)
		testing.expectf(t, r.ok, "active ask %d failed: %s", i, r.error)
	}
	r_ask65 := run_command(Peer_Ask{to_tab = targets[0], message = "ask-65"}, c_a)
	testing.expect(t, !r_ask65.ok && strings.contains(r_ask65.data, `"too_many_asks"`), "65th global active ask refused")

	pm_expect_invariants(t)
}

// 4. Non-blocking peer_ask + peer_wait private Finished_Event + peer_reply explicit ask_id binding
//    + stale reply returns code "expired" + peer_cancel + Request_Cancel + atomic O(V) cycle detection.
@(test)
peer_mail_ask_wait_reply_cancel_and_cycles :: proc(t: ^testing.T) {
	context.allocator = pm_reset(t)
	peer_mail_agent_nudge_hook = proc(tab: ^Tab, nudge: string) -> string {return ""}

	proj, dir := pm_add_project(t, "pm-ask")
	_, pi_a := pm_add_pi_tab(proj, dir, "pi-a", "Pi A")
	_, cl_b := pm_add_agent_tab(proj, dir, .Claude, "cl-b", "Claude B")
	_, cx_c := pm_add_agent_tab(proj, dir, .Codex, "55555555-5555-5555-5555-555555555555", "Codex C")

	c_a := Caller{kind = .Panel, tab_id = pi_a}
	c_b := Caller{kind = .Panel, tab_id = cl_b, claude = true}
	c_c := Caller{kind = .Panel, tab_id = cx_c, claude = true}

	// Non-blocking peer_ask returns immediately with ask_id.
	r_ask := run_command(Peer_Ask{to_tab = cl_b, message = "schema?", ttl_s = 60}, c_a)
	testing.expectf(t, r_ask.ok && !r_ask.pending, "peer_ask returns immediately: %s", r_ask.error)
	aid := json_path(r_ask.data, "ask_id")
	testing.expect(t, aid != "" && json_path(r_ask.data, "expires_in_s") == "60", r_ask.data)

	// 2-tab cycle detection: B -> A immediately rejected!
	r_cyc2 := run_command(Peer_Ask{to_tab = pi_a, message = "deadlock?"}, c_b)
	testing.expect(t, !r_cyc2.ok && strings.contains(r_cyc2.data, `"cycle_detected"`), "2-tab A<->B cycle rejected")

	// 3-tab cycle detection: B -> C allowed, then C -> A immediately rejected!
	r_bc := run_command(Peer_Ask{to_tab = cx_c, message = "subquestion?", ttl_s = 120}, c_b)
	testing.expectf(t, r_bc.ok, "B -> C allowed: %s", r_bc.error)
	aid_bc := json_path(r_bc.data, "ask_id")
	r_cyc3 := run_command(Peer_Ask{to_tab = pi_a, message = "3-tab deadlock?"}, c_c)
	testing.expect(t, !r_cyc3.ok && strings.contains(r_cyc3.data, `"cycle_detected"`), "3-tab A->B->C->A cycle rejected")

	// Wrong tab cannot reply to A -> B ask.
	testing.expect(t, !run_command(Peer_Reply{ask_id = aid, message = "spoof"}, c_c).ok, "wrong tab refused peer_reply")

	// Pi A starts peer_wait (long_running = true -> pending).
	r_wait := run_command(Peer_Wait{ask_id = aid, timeout_s = 30}, c_a, request_id = 7001)
	testing.expect(t, r_wait.ok && r_wait.pending, "peer_wait parks")

	// Claude B replies with quadruple backticks to verify adaptive fencing on reply too!
	calls_before := len(pm_mock_calls)
	r_rep := run_command(Peer_Reply{ask_id = aid, message = "````v2````"}, c_b)
	testing.expectf(t, r_rep.ok && strings.contains(r_rep.data, `"status":"answered"`), "peer_reply ok: %s", r_rep.error)

	// Private Finished_Event emitted for request_id 7001 with adaptive-fenced reply!
	fin, got := pm_find_fin(7001)
	testing.expect(t, got && fin.private && fin.result.ok, "peer_wait completed via private Finished_Event")
	testing.expect(t, strings.contains(fin.result.data, `"status":"answered"`) && strings.contains(fin.result.data, "`````peer-message"), fin.result.data)

	// Pi A also received dedicated peer.reply bridge frame with PEER_MAIL_INTERNAL_REQ_BASE (1 << 61),
	// distinct from peer_pi.odin's (1 << 62)!
	testing.expect(t, len(pm_mock_calls) == calls_before + 1, "Pi asker received peer.reply frame")
	if len(pm_mock_calls) > calls_before {
		call := pm_mock_calls[len(pm_mock_calls) - 1]
		testing.expect_value(t, call.tab_id, pi_a)
		testing.expect(t, (call.request_id & (u64(1) << 61)) != 0 && (call.request_id & (u64(1) << 62)) == 0, "disjoint internal req base")
		testing.expect(t, strings.contains(call.body, `"peer.reply"`) && strings.contains(call.body, aid), call.body)
	}

	// Duplicate reply returns already_answered.
	r_dup := run_command(Peer_Reply{ask_id = aid, message = "again"}, c_b)
	testing.expect(t, !r_dup.ok && strings.contains(r_dup.data, `"already_answered"`))

	// Now A -> B is answered, so C -> A no longer forms a cycle and succeeds!
	r_ca := run_command(Peer_Ask{to_tab = pi_a, message = "now acyclic", ttl_s = 120}, c_c)
	testing.expectf(t, r_ca.ok, "C -> A allowed once cycle broken: %s", r_ca.error)
	aid_ca := json_path(r_ca.data, "ask_id")

	// Bounded wait timeout clamp: Codex (non-Pi) requesting 200s clamps to 60s!
	r_wc := run_command(Peer_Wait{ask_id = aid_ca, timeout_s = 200}, c_c, request_id = 7002)
	testing.expect(t, r_wc.ok && r_wc.pending)
	pm_mock_now = time.tick_add(pm_mock_now, 61 * time.Second)
	peer_mail_tick(pm_mock_now)
	fin_wc, got_wc := pm_find_fin(7002)
	testing.expect(t, got_wc && fin_wc.private && !fin_wc.result.ok && strings.contains(fin_wc.result.data, `"code":"timeout"`), "non-Pi peer_wait clamped to 60s")

	// Ask expiry + stale reply returns code "expired"!
	pm_mock_now = time.tick_add(pm_mock_now, 100 * time.Second)
	peer_mail_tick(pm_mock_now)
	r_stale := run_command(Peer_Reply{ask_id = aid_ca, message = "too late"}, c_a)
	testing.expect(t, !r_stale.ok && strings.contains(r_stale.data, `"expired"`), "stale reply after expiry returns code expired")

	// peer_cancel wakes waiter immediately and blocks subsequent reply with code "expired".
	r_ask2 := run_command(Peer_Ask{to_tab = cl_b, message = "cancel me", ttl_s = 300}, c_a)
	testing.expect(t, r_ask2.ok)
	aid2 := json_path(r_ask2.data, "ask_id")
	// Pi waiter requesting 500s clamps to 300s (still waiting at +65s!).
	r_w2 := run_command(Peer_Wait{ask_id = aid2, timeout_s = 500}, c_a, request_id = 7003)
	testing.expect(t, r_w2.ok && r_w2.pending)
	pm_mock_now = time.tick_add(pm_mock_now, 65 * time.Second)
	peer_mail_tick(pm_mock_now)
	_, early := pm_find_fin(7003)
	testing.expect(t, !early, "Pi peer_wait allowed beyond 60s (up to 300s)")
	testing.expect(t, run_command(Peer_Cancel{ask_id = aid2}, c_a).ok)
	fin_can, got_can := pm_find_fin(7003)
	testing.expect(t, got_can && fin_can.private && !fin_can.result.ok && strings.contains(fin_can.result.data, `"code":"cancelled"`), "peer_cancel wakes waiter")
	r_rep_can := run_command(Peer_Reply{ask_id = aid2, message = "after cancel"}, c_b)
	testing.expect(t, !r_rep_can.ok && strings.contains(r_rep_can.data, `"expired"`), "reply to cancelled ask returns code expired")

	// Request_Cancel wakes peer_wait privately.
	r_ask3 := run_command(Peer_Ask{to_tab = cl_b, message = "req cancel", ttl_s = 120}, c_a)
	aid3 := json_path(r_ask3.data, "ask_id")
	testing.expect(t, run_command(Peer_Wait{ask_id = aid3, timeout_s = 30}, c_a, request_id = 7004).pending)
	testing.expect(t, run_command(Request_Cancel{request_id = 7004}, Caller{kind = .Internal}).ok)
	fin_rc, got_rc := pm_find_fin(7004)
	testing.expect(t, got_rc && fin_rc.private && !fin_rc.result.ok && strings.contains(fin_rc.result.data, `"code":"cancelled"`), "Request_Cancel wakes peer_wait")
	_ = aid_bc

	pm_expect_invariants(t)
}

// 5. Lifecycle purges: Pi_Session_Update, Claude_Session_Report (session change, clear, resume),
//    agent_tab_gone, Tab_Exited, and Restart_Session.
@(test)
peer_mail_lifecycle_purges :: proc(t: ^testing.T) {
	context.allocator = pm_reset(t)
	tk_env(t, "DECKHAND_CMD", "sleep 30")
	tk_env(t, "DECKHAND_CLAUDE_CMD", "sleep 30")
	os.set_env("SHELL", "/bin/sh")
	peer_mail_agent_nudge_hook = proc(tab: ^Tab, nudge: string) -> string {return ""}

	proj, dir := pm_add_project(t, "pm-life")
	_, pi_a := pm_add_pi_tab(proj, dir, "pi-a-1", "Pi A")
	_, pi_b := pm_add_pi_tab(proj, dir, "pi-b-1", "Pi B")
	_, cl_c := pm_add_agent_tab(proj, dir, .Claude, "cl-c-1", "Claude C")

	c_a := Caller{kind = .Panel, tab_id = pi_a}
	c_b := Caller{kind = .Panel, tab_id = pi_b}
	c_c := Caller{kind = .Panel, tab_id = cl_c, claude = true}

	// A. Pi_Session_Update with SAME session ID keeps active ask; DIFFERENT session ID purges it.
	r1 := run_command(Peer_Ask{to_tab = pi_b, message = "stay alive"}, c_a)
	aid1 := json_path(r1.data, "ask_id")
	testing.expect(t, run_command(Peer_Wait{ask_id = aid1, timeout_s = 60}, c_a, request_id = 8001).pending)
	testing.expect(t, run_command(Pi_Session_Update{tab_id = pi_b, pi_session_id = "pi-b-1"}, c_b).ok)
	_, woke_same := pm_find_fin(8001)
	testing.expect(t, !woke_same, "same pi_session_id reconnect must NOT purge ask")

	testing.expect(t, run_command(Pi_Session_Update{tab_id = pi_b, pi_session_id = "pi-b-2"}, c_b).ok)
	fin1, got1 := pm_find_fin(8001)
	testing.expect(t, got1 && fin1.private && strings.contains(fin1.result.data, `"code":"target_session_changed"`), "Pi_Session_Update switch purges ask")

	// B. Claude_Session_Report: (1) session ID change, (2) source="clear", (3) source="resume".
	cases := [3]struct {
		sid, source: string,
		req_id:      u64,
	}{
		{"cl-c-2", "startup", 8002},
		{"cl-c-2", "clear", 8003},
		{"cl-c-2", "resume", 8004},
	}
	for tc in cases {
		ra := run_command(Peer_Ask{to_tab = cl_c, message = "for claude"}, c_a)
		testing.expect(t, ra.ok)
		aid := json_path(ra.data, "ask_id")
		testing.expect(t, run_command(Peer_Wait{ask_id = aid, timeout_s = 60}, c_a, request_id = tc.req_id).pending)
		testing.expect(t, run_command(Claude_Session_Report{tab_id = cl_c, session_id = tc.sid, source = tc.source}, c_c).ok)
		fin, got := pm_find_fin(tc.req_id)
		testing.expectf(t, got && fin.private && strings.contains(fin.result.data, `"code":"target_session_changed"`), "Claude_Session_Report (%s/%s) purges ask", tc.sid, tc.source)
	}

	// C. Tab_Exited purges mail and wakes waiter with target_gone.
	ra_ex := run_command(Peer_Ask{to_tab = pi_b, message = "before exit"}, c_a)
	aid_ex := json_path(ra_ex.data, "ask_id")
	testing.expect(t, run_command(Peer_Wait{ask_id = aid_ex, timeout_s = 60}, c_a, request_id = 8005).pending)
	testing.expect(t, run_command(Tab_Exited{tab_id = pi_b, exit = {known = true, code = 0}}, Caller{kind = .Internal}).ok)
	fin_ex, got_ex := pm_find_fin(8005)
	testing.expect(t, got_ex && fin_ex.private && strings.contains(fin_ex.result.data, `"code":"target_gone"`), "Tab_Exited purges ask")

	// D. agent_tab_gone purges mail and wakes waiter with target_gone.
	ra_ag := run_command(Peer_Ask{to_tab = cl_c, message = "before agent_tab_gone"}, c_a)
	aid_ag := json_path(ra_ag.data, "ask_id")
	testing.expect(t, run_command(Peer_Wait{ask_id = aid_ag, timeout_s = 60}, c_a, request_id = 8006).pending)
	_, tab_c, _ := find_tab(cl_c)
	agent_tab_gone(tab_c)
	fin_ag, got_ag := pm_find_fin(8006)
	testing.expect(t, got_ag && fin_ag.private && strings.contains(fin_ag.result.data, `"code":"target_gone"`), "agent_tab_gone purges ask")

	// E. Restart_Session purges mail and wakes waiter with target_gone.
	sess_d, pi_d := pm_add_pi_tab(proj, dir, "pi-d-1", "Pi D")
	s_d := find_session(sess_d)
	// Point session_file at an existing file so Restart_Session doesn't ask for confirmation.
	sf := fmt.tprintf("%s/pi-d-1.jsonl", dir)
	_ = os.write_entire_file(sf, transmute([]u8)string("{}\n"))
	s_d.session_file = strings.clone(sf)
	ra_rs := run_command(Peer_Ask{to_tab = pi_d, message = "before restart"}, c_a)
	aid_rs := json_path(ra_rs.data, "ask_id")
	testing.expect(t, run_command(Peer_Wait{ask_id = aid_rs, timeout_s = 60}, c_a, request_id = 8007).pending)
	r_rs := run_command(Restart_Session{session = sess_d, tab_id = pi_d}, Caller{kind = .Internal})
	testing.expectf(t, r_rs.ok, "Restart_Session: %s", r_rs.error)
	fin_rs, got_rs := pm_find_fin(8007)
	testing.expect(t, got_rs && fin_rs.private && strings.contains(fin_rs.result.data, `"code":"target_gone"`), "Restart_Session purges ask")

	pm_expect_invariants(t)
}

// 6. Agent_Tab delivery hooks:
//    - Fixed ASCII wake-up nudge into real PTY (zero untrusted body bytes in PTY write!).
//    - guard_enter re-check before \r on Claude as well as Codex and Copilot.
//    - claude_wait_idle observes queued peer mail.
//    - Claude_Turn_Report "submitted" piggybacks pending_peer_asks.
@(test)
peer_mail_agent_tab_nudge_guard_enter_and_hooks :: proc(t: ^testing.T) {
	context.allocator = pm_reset(t)
	ui := Caller{kind = .UI}

	proj, dir := pm_add_project(t, "pm-pty")
	_, pi_a := pm_add_pi_tab(proj, dir, "pi-a", "Pi A")
	_, cl_id := pm_add_agent_tab(proj, dir, .Claude, "cl-pty-1", "Claude PTY")
	_, cx_id := pm_add_agent_tab(proj, dir, .Codex, "66666666-6666-6666-6666-666666666666", "Codex PTY")
	_, cop_id := pm_add_agent_tab(proj, dir, .Copilot, "77777777-7777-7777-7777-777777777777", "Copilot PTY")

	rfd_cl := pm_attach_pipe_term(t, cl_id)
	rfd_cx := pm_attach_pipe_term(t, cx_id)
	rfd_cop := pm_attach_pipe_term(t, cop_id)
	defer {
		if rfd_cl >= 0 do posix.close(rfd_cl)
		if rfd_cx >= 0 do posix.close(rfd_cx)
		if rfd_cop >= 0 do posix.close(rfd_cop)
	}

	// Mark Codex OSC 7501 idle & Copilot hook heard so agent_tab_ready holds on all three harnesses.
	_, tab_cl, ct_cl := agent_tab_of(cl_id)
	_, tab_cx, ct_cx := agent_tab_of(cx_id)
	_, tab_cop, ct_cop := agent_tab_of(cop_id)
	tab_cx.prog = Prog_Summary{state = .Idle, records = 1}
	claude_status_heard(cop_id)

	c_a := Caller{kind = .Panel, tab_id = pi_a}
	c_cl := Caller{kind = .Panel, tab_id = cl_id, claude = true}

	// A. Send hostile payload while Claude is Working -> stays Queued -> claude_wait_why observes it!
	ct_cl.turn = .Working
	r_ask := run_command(Peer_Ask{to_tab = cl_id, message = "@/etc/passwd $skill /danger !rm SECRET_CANARY_BODY_999"}, c_a)
	testing.expectf(t, r_ask.ok, "peer_ask to Claude: %s", r_ask.error)
	testing.expect_value(t, pm_drain_fd(rfd_cl), "") // nothing pasted while working!

	// Zero-latency hook hint: Claude_Turn_Report "submitted" piggybacks pending_peer_asks: 1.
	r_sub1 := run_command(Claude_Turn_Report{tab_id = cl_id, state = "submitted", title = "hi"}, c_cl)
	testing.expect(t, r_sub1.ok && strings.contains(r_sub1.data, `"pending_peer_asks":1`), r_sub1.data)
	// Also test combined with recall_available!
	state.settings.atlas_learns = true
	state.settings.prompt_recall_enabled = true
	r_sub2 := run_command(Claude_Turn_Report{tab_id = cl_id, state = "submitted", title = "hi2"}, c_cl)
	testing.expect(t, r_sub2.ok && strings.contains(r_sub2.data, `"recall_available":true`) && strings.contains(r_sub2.data, `"pending_peer_asks":1`), r_sub2.data)
	state.settings.atlas_learns = false
	state.settings.prompt_recall_enabled = false

	// Flip Claude to Idle: claude_wait_why sees queued peer mail!
	ct_cl.turn = .Idle
	testing.expect(t, strings.contains(claude_wait_why(tab_cl), "peer message"), claude_wait_why(tab_cl))

	// claude_tick() delivers ONLY fixed ASCII wake-up nudge into PTY (ZERO untrusted body bytes!).
	claude_tick()
	pasted := pm_drain_fd(rfd_cl)
	testing.expect(t, strings.contains(pasted, "Deckhand peer notice: 1 unread message(s)"), pasted)
	testing.expect(t, strings.contains(pasted, "Call peer_read to view."), pasted)
	testing.expect(t, !strings.contains(pasted, "SECRET_CANARY_BODY_999"), "untrusted body must NEVER enter PTY")
	testing.expect(t, !strings.contains(pasted, "/etc/passwd"), "untrusted @mention must NEVER enter PTY")
	testing.expect_value(t, peer_mail_queued_count(cl_id), 0) // transitioned to Handed_Off

	// B. CRITICAL guard_enter fix: before CLAUDE_ENTER_DELAY elapses, simulate Claude becoming
	//    Blocked (OSC 7501) -> claude_tick() MUST drop \r on Claude!
	tab_cl.prog = Prog_Summary{state = .Blocked, records = 1}
	time.sleep(CLAUDE_ENTER_DELAY + 20 * time.Millisecond)
	claude_tick()
	testing.expect_value(t, pm_drain_fd(rfd_cl), "") // \r DROPPED on Claude when Blocked!

	// Also verify Claude drops \r when ct.turn == .Waiting and when user started typing (claude_note_typed).
	tab_cl.prog = {}
	ct_cl.turn = .Idle
	testing.expect_value(t, claude_paste_message(tab_cl, "Deckhand peer notice: check waiting"), "")
	_ = pm_drain_fd(rfd_cl)
	ct_cl.turn = .Waiting
	time.sleep(CLAUDE_ENTER_DELAY + 20 * time.Millisecond)
	claude_tick()
	testing.expect_value(t, pm_drain_fd(rfd_cl), "") // \r DROPPED on Claude when Waiting!

	ct_cl.turn = .Idle
	testing.expect_value(t, claude_paste_message(tab_cl, "Deckhand peer notice: check typed"), "")
	_ = pm_drain_fd(rfd_cl)
	claude_note_typed(tab_cl)
	time.sleep(CLAUDE_ENTER_DELAY + 20 * time.Millisecond)
	claude_tick()
	testing.expect_value(t, pm_drain_fd(rfd_cl), "") // \r DROPPED on Claude when user typed!

	// Clear typed flag via submitted -> idle, then verify Claude, Codex, and Copilot all:
	// (1) drop \r when OSC 7501 flips Blocked during CLAUDE_ENTER_DELAY, and
	// (2) send \r when still ready after CLAUDE_ENTER_DELAY!
	_ = run_command(Claude_Turn_Report{tab_id = cl_id, state = "submitted"}, c_cl)
	ct_cl.turn = .Idle
	ct_cx.turn = .Idle
	ct_cop.turn = .Idle

	Harness_Case :: struct {
		name: string,
		tab:  ^Tab,
		ct:   ^Agent_Tab,
		rfd:  posix.FD,
		idle: Prog_Summary,
	}
	hcases := [3]Harness_Case{
		{"claude", tab_cl, ct_cl, rfd_cl, {}},
		{"codex", tab_cx, ct_cx, rfd_cx, {state = .Idle, records = 1}},
		{"copilot", tab_cop, ct_cop, rfd_cop, {}},
	}
	for hc in hcases {
		// Blocked before Enter -> dropped!
		hc.tab.prog = hc.idle
		hc.ct.turn = .Idle
		testing.expectf(t, claude_paste_message(hc.tab, "Deckhand peer notice: guard test") == "", "%s paste failed", hc.name)
		_ = pm_drain_fd(hc.rfd)
		hc.tab.prog = Prog_Summary{state = .Blocked, records = 1}
		time.sleep(CLAUDE_ENTER_DELAY + 20 * time.Millisecond)
		claude_tick()
		testing.expectf(t, pm_drain_fd(hc.rfd) == "", "%s must drop Enter when Blocked", hc.name)

		// Still ready -> Enter sent!
		hc.tab.prog = hc.idle
		hc.ct.turn = .Idle
		testing.expectf(t, claude_paste_message(hc.tab, "Deckhand peer notice: ready test") == "", "%s ready paste failed", hc.name)
		_ = pm_drain_fd(hc.rfd)
		time.sleep(CLAUDE_ENTER_DELAY + 20 * time.Millisecond)
		claude_tick()
		testing.expectf(t, pm_drain_fd(hc.rfd) == "\r", "%s must send Enter when still ready", hc.name)
	}

	// Answer the ask so pending_peer_asks drops back to 0 and omitted from submitted reply!
	testing.expect(t, run_command(Peer_Reply{ask_id = json_path(r_ask.data, "ask_id"), message = "done"}, c_cl).ok)
	r_sub0 := run_command(Claude_Turn_Report{tab_id = cl_id, state = "submitted"}, c_cl)
	testing.expect(t, r_sub0.ok && !strings.contains(r_sub0.data, "pending_peer_asks"), "pending_peer_asks omitted when 0")
	// And claude_wait_why is empty once idle and no queued peer mail remains!
	ct_cl.turn = .Idle
	testing.expect_value(t, claude_wait_why(tab_cl), "")
	_ = ui

	pm_expect_invariants(t)
}

// 7. Authority & wire privacy:
//    - Remote hub, web browser, .Mod (even MOD_CAPS_ALL), .Script, job runs strictly refused.
//    - All 11 peer_* commands emit ZERO Command_Events (command_sends_no_event).
//    - message fields tagged red=bytes are redacted in command_json(cmd, redact = true).
@(test)
peer_mail_authority_and_wire_privacy :: proc(t: ^testing.T) {
	context.allocator = pm_reset(t)
	peer_mail_agent_nudge_hook = proc(tab: ^Tab, nudge: string) -> string {return ""}

	proj, dir := pm_add_project(t, "pm-auth")
	_, pi_a := pm_add_pi_tab(proj, dir, "pi-a", "Pi A")
	_, cl_b := pm_add_agent_tab(proj, dir, .Claude, "cl-b", "Claude B")

	// 1. Forbidden callers for agent RPCs: remote hub, web browser, .Mod, .Script, job run, .UI, .App, .Tab_Host, .None.
	jobs_test_push_run(9901)
	defer jobs_test_pop_run()
	bad_agent_callers := []Caller{
		{kind = .UI},
		{kind = .UI, hub = true},
		{kind = .UI, web = true},
		{kind = .Control, hub = true},
		{kind = .Control, job_run = 9901},
		{kind = .Mod, mod_id = "sample", mod_caps = MOD_CAPS_ALL},
		{kind = .Script},
		{kind = .App, tab_id = pi_a},
		{kind = .Tab_Host, tab_id = pi_a},
		{},
	}
	agent_cmds := []Command{
		Peer_List{},
		Peer_Send{to_tab = cl_b, message = "x"},
		Peer_Ask{to_tab = cl_b, message = "x"},
		Peer_Wait{ask_id = "pa_1"},
		Peer_Reply{ask_id = "pa_1", message = "x"},
		Peer_Cancel{ask_id = "pa_1"},
		Peer_Pending{},
		Peer_Read{mail_id = "pm_1"},
	}
	for cmd in agent_cmds {
		for bad in bad_agent_callers {
			r := run_command(cmd, bad)
			testing.expectf(t, !r.ok && r.error == "not allowed for this caller", "%s must refuse %v (got %v)", command_type(cmd), bad, r)
		}
		testing.expectf(t, command_sends_no_event(cmd, false) && command_sends_no_event(cmd, true), "%s must be in command_sends_no_event", command_type(cmd))
	}

	// 2. UI controls (peer_approve, peer_drop, peer_set_mute) strictly .User_Here.
	bad_ui_callers := []Caller{
		{kind = .UI, hub = true},
		{kind = .UI, web = true},
		{kind = .Control},
		{kind = .Control, hub = true},
		{kind = .Panel, tab_id = pi_a},
		{kind = .Panel, tab_id = cl_b, claude = true},
		{kind = .Mod, mod_id = "sample", mod_caps = MOD_CAPS_ALL},
		{kind = .Script},
	}
	ui_cmds := []Command{
		Peer_Approve{mail_id = "pm_1"},
		Peer_Drop{mail_id = "pm_1"},
		Peer_Set_Mute{tab_id = cl_b, muted = true},
	}
	for cmd in ui_cmds {
		for bad in bad_ui_callers {
			r := run_command(cmd, bad)
			testing.expectf(t, !r.ok && r.error == "not allowed for this caller", "%s must refuse %v", command_type(cmd), bad)
		}
		testing.expectf(t, command_sends_no_event(cmd, false) && command_sends_no_event(cmd, true), "%s must be in command_sends_no_event", command_type(cmd))
	}

	// 3. Running real peer_* commands emits ZERO Command_Events.
	clear(&pm_mock_events)
	c_a := Caller{kind = .Panel, tab_id = pi_a}
	c_b := Caller{kind = .Panel, tab_id = cl_b, claude = true}
	r_s := run_command(Peer_Send{to_tab = cl_b, message = "PRIVATE_CANARY_MSG"}, c_a)
	testing.expect(t, r_s.ok)
	_ = run_command(Peer_Read{mail_id = json_path(r_s.data, "mail_id")}, c_b)
	_ = run_command(Peer_Set_Mute{tab_id = cl_b, muted = true}, Caller{kind = .UI})
	for ev in pm_mock_events {
		_, is_cmd_ev := ev.(Command_Event)
		testing.expect(t, !is_cmd_ev, "peer_* commands must NEVER emit public Command_Event")
	}

	// 4. Redaction check on message fields.
	for cmd in ([]Command{
		Peer_Send{to_tab = cl_b, message = "TOP_SECRET_PEER_BODY"},
		Peer_Ask{to_tab = cl_b, message = "TOP_SECRET_PEER_BODY"},
		Peer_Reply{ask_id = "pa_1", message = "TOP_SECRET_PEER_BODY"},
	}) {
		red := command_json(cmd, redact = true)
		testing.expect(t, !strings.contains(red, "TOP_SECRET_PEER_BODY") && strings.contains(red, "<redacted 20 bytes>"), red)
	}

	pm_expect_invariants(t)
}

// 8. Regression (Finding 1): Historical access across session boundaries (including same-ID
//    /clear and /resume) is invalidated via per-tab lifecycle epochs + exact session matching.
@(test)
peer_mail_session_boundary_invalidates_history :: proc(t: ^testing.T) {
	context.allocator = pm_reset(t)
	peer_mail_agent_nudge_hook = proc(tab: ^Tab, nudge: string) -> string {return ""}

	proj, dir := pm_add_project(t, "pm-epoch")
	_, pi_a := pm_add_pi_tab(proj, dir, "pi-a-1", "Pi A")
	_, cl_c := pm_add_agent_tab(proj, dir, .Claude, "cl-c-1", "Claude C")

	c_a := Caller{kind = .Panel, tab_id = pi_a}
	c_c := Caller{kind = .Panel, tab_id = cl_c, claude = true}

	// A. Previously Read Send refused after same-ID /clear on recipient.
	r_s1 := run_command(Peer_Send{to_tab = cl_c, message = "secret before same-id clear"}, c_a)
	testing.expect(t, r_s1.ok)
	mid1 := json_path(r_s1.data, "mail_id")
	testing.expect(t, run_command(Peer_Read{mail_id = mid1}, c_c).ok, "initial peer_read succeeds")

	testing.expect(t, run_command(Claude_Session_Report{tab_id = cl_c, session_id = "cl-c-1", source = "clear"}, c_c).ok)
	r_read_after_same_clear := run_command(Peer_Read{mail_id = mid1}, c_c)
	testing.expectf(t, !r_read_after_same_clear.ok && strings.contains(r_read_after_same_clear.data, `"expired"`),
		"post-same-ID-/clear peer_read must be refused: %v", r_read_after_same_clear)

	// B. Previously Read Send refused after changed-ID /clear and same-ID /resume on recipient.
	r_s2 := run_command(Peer_Send{to_tab = cl_c, message = "secret before changed-id clear"}, c_a)
	testing.expect(t, r_s2.ok)
	mid2 := json_path(r_s2.data, "mail_id")
	testing.expect(t, run_command(Peer_Read{mail_id = mid2}, c_c).ok)
	testing.expect(t, run_command(Claude_Session_Report{tab_id = cl_c, session_id = "cl-c-2", source = "clear"}, c_c).ok)
	r_read_after_diff_clear := run_command(Peer_Read{mail_id = mid2}, c_c)
	testing.expect(t, !r_read_after_diff_clear.ok && strings.contains(r_read_after_diff_clear.data, `"expired"`),
		"post-changed-ID-/clear peer_read must be refused")

	r_s3 := run_command(Peer_Send{to_tab = cl_c, message = "secret before same-id resume"}, c_a)
	testing.expect(t, r_s3.ok)
	mid3 := json_path(r_s3.data, "mail_id")
	testing.expect(t, run_command(Peer_Read{mail_id = mid3}, c_c).ok)
	testing.expect(t, run_command(Claude_Session_Report{tab_id = cl_c, session_id = "cl-c-2", source = "resume"}, c_c).ok)
	r_read_after_resume := run_command(Peer_Read{mail_id = mid3}, c_c)
	testing.expect(t, !r_read_after_resume.ok && strings.contains(r_read_after_resume.data, `"expired"`),
		"post-same-ID-/resume peer_read must be refused")

	// C. Previously Answered Ask refused on sender's peer_wait after same-ID /clear and changed-ID /clear.
	r_a1 := run_command(Peer_Ask{to_tab = pi_a, message = "question 1"}, c_c)
	testing.expect(t, r_a1.ok)
	aid1 := json_path(r_a1.data, "ask_id")
	testing.expect(t, run_command(Peer_Reply{ask_id = aid1, message = "private reply 1"}, c_a).ok)
	// Same-ID /clear on asker Claude C:
	testing.expect(t, run_command(Claude_Session_Report{tab_id = cl_c, session_id = "cl-c-2", source = "clear"}, c_c).ok)
	r_wait_same := run_command(Peer_Wait{ask_id = aid1, timeout_s = 10}, c_c, request_id = 9101)
	testing.expectf(t, !r_wait_same.ok && strings.contains(r_wait_same.data, `"expired"`),
		"post-same-ID-/clear peer_wait on Answered ask must be refused: %v", r_wait_same)

	r_a2 := run_command(Peer_Ask{to_tab = pi_a, message = "question 2"}, c_c)
	testing.expect(t, r_a2.ok)
	aid2 := json_path(r_a2.data, "ask_id")
	testing.expect(t, run_command(Peer_Reply{ask_id = aid2, message = "private reply 2"}, c_a).ok)
	// Changed-ID /clear on asker Claude C:
	testing.expect(t, run_command(Claude_Session_Report{tab_id = cl_c, session_id = "cl-c-3", source = "clear"}, c_c).ok)
	r_wait_diff := run_command(Peer_Wait{ask_id = aid2, timeout_s = 10}, c_c, request_id = 9102)
	testing.expectf(t, !r_wait_diff.ok && strings.contains(r_wait_diff.data, `"expired"`),
		"post-changed-ID-/clear peer_wait on Answered ask must be refused: %v", r_wait_diff)

	// D. Recipient same-ID /clear on Answered Ask also refuses subsequent recipient peer_read.
	r_a3 := run_command(Peer_Ask{to_tab = cl_c, message = "ask to claude"}, c_a)
	testing.expect(t, r_a3.ok)
	mid_a3 := json_path(r_a3.data, "mail_id")
	aid_a3 := json_path(r_a3.data, "ask_id")
	testing.expect(t, run_command(Peer_Reply{ask_id = aid_a3, message = "answer from claude"}, c_c).ok)
	testing.expect(t, run_command(Claude_Session_Report{tab_id = cl_c, session_id = "cl-c-3", source = "clear"}, c_c).ok)
	r_read_ans := run_command(Peer_Read{mail_id = mid_a3}, c_c)
	testing.expect(t, !r_read_ans.ok && strings.contains(r_read_ans.data, `"expired"`),
		"post-/clear recipient peer_read on Answered ask must be refused")

	// E. Strict exact session_id match (no empty-ID wildcard once bound).
	r_s4 := run_command(Peer_Send{to_tab = cl_c, message = "bound to cl-c-3"}, c_a)
	testing.expect(t, r_s4.ok)
	mid4 := json_path(r_s4.data, "mail_id")
	_, _, ct_c := agent_tab_of(cl_c)
	saved_sid := ct_c.session_id
	ct_c.session_id = ""
	r_empty_sid := run_command(Peer_Read{mail_id = mid4}, c_c)
	testing.expect(t, !r_empty_sid.ok && strings.contains(r_empty_sid.data, `"expired"`),
		"empty caller session_id must NOT wildcard-match bound mail")
	r_pend_empty := run_command(Peer_Pending{}, c_c)
	testing.expect(t, r_pend_empty.ok && !strings.contains(r_pend_empty.data, mid4),
		"empty caller session_id must NOT see bound mail in peer_pending")
	ct_c.session_id = saved_sid

	pm_expect_invariants(t)
}

// 9. Regression (Finding 2):
//    (a) Mail queued before initial Pi_Session_Update waits until bound and emits expected_session_id.
//    (b) Outbox overflow prefers evicting peer.reply and NEVER strands queued Pi deliveries.
@(test)
peer_mail_pi_session_binding_and_outbox_overflow :: proc(t: ^testing.T) {
	context.allocator = pm_reset(t)
	ui := Caller{kind = .UI}
	testing.expect(t, run_command(Set_Permission_Level{level = .Free}, ui).ok)
	peer_mail_agent_nudge_hook = proc(tab: ^Tab, nudge: string) -> string {return ""}

	proj, dir := pm_add_project(t, "pm-pi-outbox")
	_, pi_a := pm_add_pi_tab(proj, dir, "pi-a", "Pi A")
	_, pi_unbound := pm_add_pi_tab(proj, dir, "", "Pi Unbound")

	c_a := Caller{kind = .Panel, tab_id = pi_a}
	c_u := Caller{kind = .Panel, tab_id = pi_unbound}

	// (a) Mail queued before Pi's initial Pi_Session_Update waits until session ID is bound,
	//     then flushes with expected_session_id populated from live m.to_session_id!
	calls_before := len(pm_mock_calls)
	r_pre := run_command(Peer_Send{to_tab = pi_unbound, message = "before session bind"}, c_a)
	testing.expectf(t, r_pre.ok, "send to unbound Pi: %s", r_pre.error)
	testing.expect_value(t, len(pm_mock_calls), calls_before) // must NOT flush without expected_session_id!

	testing.expect(t, run_command(Pi_Session_Update{tab_id = pi_unbound, pi_session_id = "pi-u-bound-1"}, c_u).ok)
	testing.expect_value(t, len(pm_mock_calls), calls_before + 1)
	if len(pm_mock_calls) > calls_before {
		body := pm_mock_calls[len(pm_mock_calls) - 1].body
		testing.expect(t, strings.contains(body, `"peer.deliver"`), body)
		testing.expect(t, strings.contains(body, `"expected_session_id":"pi-u-bound-1"`), body)
		testing.expect(t, run_command(Bridge_Done{request_id = pm_mock_calls[len(pm_mock_calls) - 1].request_id, ok = true}, Caller{kind = .Internal}).ok)
	}
	pm_expect_invariants(t)

	// (b) Outbox overflow on disconnected Pi A: fill outbox with 32 peer.reply frames,
	//     enqueue peer.deliver frames, push additional peer.reply frames to force overflow,
	//     then reconnect and drain via Bridge_Done — every queued peer.deliver MUST arrive!
	responders: [4]u64
	for k in 0 ..< 4 {
		_, responders[k] = pm_add_agent_tab(proj, dir, .Claude, fmt.tprintf("cl-resp-%d", k), fmt.tprintf("Resp %d", k))
	}

	pm_mock_connected[pi_a] = false

	// Enqueue 32 peer.reply frames into pi_a's outbox while disconnected.
	for i in 0 ..< PEER_MAIL_OUTBOX_MAX {
		tgt := responders[i % 4]
		ra := run_command(Peer_Ask{to_tab = tgt, message = fmt.tprintf("q-%d", i)}, c_a)
		testing.expectf(t, ra.ok, "ask %d: %s", i, ra.error)
		aid := json_path(ra.data, "ask_id")
		testing.expect(t, run_command(Peer_Reply{ask_id = aid, message = fmt.tprintf("r-%d", i)}, Caller{kind = .Panel, tab_id = tgt, claude = true}).ok)
	}

	// Now send 4 ordinary Peer_Sends TO pi_a while its outbox is full of peer.reply items.
	deliver_ids: [4]string
	for k in 0 ..< 4 {
		rs := run_command(Peer_Send{to_tab = pi_a, message = fmt.tprintf("must-not-strand-%d", k)}, Caller{kind = .Panel, tab_id = responders[k], claude = true})
		testing.expectf(t, rs.ok, "send to full-outbox pi_a %d: %s", k, rs.error)
		deliver_ids[k] = strings.clone(json_path(rs.data, "mail_id"), context.temp_allocator)
	}

	// Push 10 more peer.reply items to stress overflow eviction with mixed deliver + reply items.
	for i in 0 ..< 10 {
		tgt := responders[i % 4]
		ra := run_command(Peer_Ask{to_tab = tgt, message = fmt.tprintf("q2-%d", i)}, c_a)
		testing.expectf(t, ra.ok, "ask2 %d: %s", i, ra.error)
		aid := json_path(ra.data, "ask_id")
		testing.expect(t, run_command(Peer_Reply{ask_id = aid, message = fmt.tprintf("r2-%d", i)}, Caller{kind = .Panel, tab_id = tgt, claude = true}).ok)
	}
	pm_expect_invariants(t)

	// Reconnect pi_a and drain its entire outbox via Bridge_Done acks.
	delivered := make(map[string]bool, 8, context.temp_allocator)
	calls_start := len(pm_mock_calls)
	pm_mock_connected[pi_a] = true
	peer_mail_on_pi_reconnect(pi_a)
	for step := 0; step < 80; step += 1 {
		if len(pm_mock_calls) <= calls_start {
			peer_mail_tick(pm_mock_now)
			if len(pm_mock_calls) <= calls_start do break
		}
		for calls_start < len(pm_mock_calls) {
			call := pm_mock_calls[calls_start]
			calls_start += 1
			if call.tab_id == pi_a && strings.contains(call.body, `"peer.deliver"`) {
				for id in deliver_ids {
					if strings.contains(call.body, fmt.tprintf(`"mail_id":"%s"`, id)) {
						delivered[id] = true
					}
				}
				testing.expect(t, strings.contains(call.body, `"expected_session_id":"pi-a"`), call.body)
			}
			testing.expect(t, run_command(Bridge_Done{request_id = call.request_id, ok = true}, Caller{kind = .Internal}).ok)
		}
	}
	for id in deliver_ids {
		testing.expectf(t, delivered[id], "queued Pi delivery %s was stranded after outbox overflow!", id)
	}
	testing.expect_value(t, peer_mail_queued_count(pi_a), 0)
	pm_expect_invariants(t)
}

// 10. Regression (Finding 3): Paused-frame wake-up nudge to a ready Agent_Tab schedules
//     claude_wait_timer_wanted() for delayed Enter (\r) WITHOUT calling claude_tick first.
@(test)
peer_mail_paused_frame_nudge_schedules_delayed_enter :: proc(t: ^testing.T) {
	context.allocator = pm_reset(t)

	proj, dir := pm_add_project(t, "pm-paused-enter")
	_, pi_a := pm_add_pi_tab(proj, dir, "pi-a", "Pi A")
	_, cl_id := pm_add_agent_tab(proj, dir, .Claude, "cl-paused-1", "Claude Paused")

	rfd := pm_attach_pipe_term(t, cl_id)
	defer if rfd >= 0 do posix.close(rfd)

	testing.expect(t, !claude_wait_timer_wanted(), "timer idle before send")

	// Ordinary Peer_Send (no active ask, no peer_waiters, len(ct.held) == 0) to idle Claude tab:
	// synchronously pastes wake-up nudge and transitions mail to Handed_Off, leaving ONLY enter_due!
	c_a := Caller{kind = .Panel, tab_id = pi_a}
	r := run_command(Peer_Send{to_tab = cl_id, message = "wake up under paused frames"}, c_a)
	testing.expectf(t, r.ok, "peer_send: %s", r.error)

	pasted := pm_drain_fd(rfd)
	testing.expect(t, strings.contains(pasted, "Deckhand peer notice: 1 unread message(s)"), pasted)
	testing.expect(t, !strings.contains(pasted, "\r"), "Enter must not be sent synchronously")
	testing.expect_value(t, peer_mail_queued_count(cl_id), 0)

	// CRITICAL: WITHOUT manually calling claude_tick(), timer demand MUST be true for enter_due!
	testing.expect(t, claude_wait_timer_wanted(), "claude_wait_timer_wanted must stay true while enter_due is pending")

	// Simulate paused-frame timer firing Claude_Wait_Tick after CLAUDE_ENTER_DELAY:
	time.sleep(CLAUDE_ENTER_DELAY + 20 * time.Millisecond)
	testing.expect(t, run_command(Claude_Wait_Tick{}, Caller{kind = .Internal}).ok)
	testing.expect_value(t, pm_drain_fd(rfd), "\r")
	testing.expect(t, !claude_wait_timer_wanted(), "timer stops once delayed Enter is submitted")

	pm_expect_invariants(t)
}

// 11. Regression (Finding 4): peer_muted is enforced on Agent_Tab delivery, Pi outbox
//     delivery/flush, and peer_approve (refused with code "target_muted"); unmuting resumes delivery.
@(test)
peer_mail_mute_enforced_delivery_outbox_and_approve :: proc(t: ^testing.T) {
	context.allocator = pm_reset(t)
	ui := Caller{kind = .UI}

	proj, dir := pm_add_project(t, "pm-mute")
	_, pi_a := pm_add_pi_tab(proj, dir, "pi-a", "Pi A")
	_, pi_b := pm_add_pi_tab(proj, dir, "pi-b", "Pi B")
	_, cl_b := pm_add_agent_tab(proj, dir, .Claude, "cl-b", "Claude B")

	rfd_cl := pm_attach_pipe_term(t, cl_b)
	defer if rfd_cl >= 0 do posix.close(rfd_cl)

	_, tab_cl, ct_cl := agent_tab_of(cl_b)
	c_a := Caller{kind = .Panel, tab_id = pi_a}
	c_b := Caller{kind = .Panel, tab_id = pi_b}

	// A. Agent_Tab: send-while-busy -> mute -> target-becomes-idle (NO nudge!) -> unmute (delivers!).
	ct_cl.turn = .Working
	r_busy := run_command(Peer_Send{to_tab = cl_b, message = "queued while busy"}, c_a)
	testing.expect(t, r_busy.ok)
	testing.expect_value(t, pm_drain_fd(rfd_cl), "")

	testing.expect(t, run_command(Peer_Set_Mute{tab_id = cl_b, muted = true}, ui).ok)
	ct_cl.turn = .Idle
	testing.expect_value(t, claude_wait_why(tab_cl), "") // muted queued mail does not block claude_wait_idle
	claude_tick()
	testing.expect_value(t, pm_drain_fd(rfd_cl), "") // NO nudge while muted!
	testing.expect_value(t, peer_mail_queued_count(cl_b), 1)

	testing.expect(t, run_command(Peer_Set_Mute{tab_id = cl_b, muted = false}, ui).ok)
	nudge_after_unmute := pm_drain_fd(rfd_cl)
	testing.expect(t, strings.contains(nudge_after_unmute, "Deckhand peer notice: 1 unread message(s)"), nudge_after_unmute)
	testing.expect_value(t, peer_mail_queued_count(cl_b), 0)
	// Drain delayed Enter so timer state is clean.
	time.sleep(CLAUDE_ENTER_DELAY + 20 * time.Millisecond)
	claude_tick()
	_ = pm_drain_fd(rfd_cl)

	// B. Pi_Tab: mute drops pending peer.deliver from outbox (keeps peer.reply for own outgoing ask!);
	//    unmute re-enqueues and delivers peer.deliver cleanly.
	pm_mock_connected[pi_b] = false
	r_to_b := run_command(Peer_Send{to_tab = pi_b, message = "deliver while disconnected"}, c_a)
	testing.expect(t, r_to_b.ok)
	r_from_b := run_command(Peer_Ask{to_tab = pi_a, message = "b asks a"}, c_b)
	testing.expect(t, r_from_b.ok)
	aid_b := json_path(r_from_b.data, "ask_id")
	testing.expect(t, run_command(Peer_Reply{ask_id = aid_b, message = "a replies to b"}, c_a).ok)

	testing.expect(t, run_command(Peer_Set_Mute{tab_id = pi_b, muted = true}, ui).ok)
	pm_expect_invariants(t)

	calls_before := len(pm_mock_calls)
	pm_mock_connected[pi_b] = true
	peer_mail_on_pi_reconnect(pi_b)
	peer_mail_tick(pm_mock_now)
	// Only peer.reply should have flushed while pi_b is muted; zero peer.deliver!
	saw_reply := false
	saw_deliver := false
	for i := calls_before; i < len(pm_mock_calls); i += 1 {
		call := pm_mock_calls[i]
		if call.tab_id != pi_b do continue
		if strings.contains(call.body, `"peer.reply"`) do saw_reply = true
		if strings.contains(call.body, `"peer.deliver"`) do saw_deliver = true
		testing.expect(t, run_command(Bridge_Done{request_id = call.request_id, ok = true}, Caller{kind = .Internal}).ok)
	}
	testing.expect(t, saw_reply, "peer.reply for muted tab's own outgoing ask still flushes")
	testing.expect(t, !saw_deliver, "muted Pi tab must NEVER receive peer.deliver")

	// Unmuting pi_b immediately delivers the still-valid queued peer.deliver!
	calls_unmute := len(pm_mock_calls)
	testing.expect(t, run_command(Peer_Set_Mute{tab_id = pi_b, muted = false}, ui).ok)
	testing.expect_value(t, len(pm_mock_calls), calls_unmute + 1)
	if len(pm_mock_calls) > calls_unmute {
		testing.expect(t, strings.contains(pm_mock_calls[calls_unmute].body, `"peer.deliver"`), pm_mock_calls[calls_unmute].body)
		testing.expect(t, run_command(Bridge_Done{request_id = pm_mock_calls[calls_unmute].request_id, ok = true}, Caller{kind = .Internal}).ok)
	}

	// C. Strict awaiting-approval -> mute -> peer_approve refused with code "target_muted" -> unmute -> approves!
	testing.expect(t, run_command(Set_Permission_Level{level = .Strict}, ui).ok)
	r_aw := run_command(Peer_Send{to_tab = pi_b, message = "strict then mute"}, c_a)
	testing.expect(t, r_aw.ok && strings.contains(r_aw.data, `"status":"awaiting_approval"`))
	mid_aw := json_path(r_aw.data, "mail_id")

	testing.expect(t, run_command(Peer_Set_Mute{tab_id = pi_b, muted = true}, ui).ok)
	calls_app := len(pm_mock_calls)
	r_app_muted := run_command(Peer_Approve{mail_id = mid_aw}, ui)
	testing.expectf(t, !r_app_muted.ok && strings.contains(r_app_muted.data, `"target_muted"`),
		"peer_approve on muted target must refuse with target_muted: %v", r_app_muted)
	testing.expect_value(t, len(pm_mock_calls), calls_app)

	testing.expect(t, run_command(Peer_Set_Mute{tab_id = pi_b, muted = false}, ui).ok)
	r_app_ok := run_command(Peer_Approve{mail_id = mid_aw}, ui)
	testing.expectf(t, r_app_ok.ok, "peer_approve succeeds after unmute: %s", r_app_ok.error)
	testing.expect_value(t, len(pm_mock_calls), calls_app + 1)

	pm_expect_invariants(t)
}

// 12. Regression (Finding 5): Sender lifecycle purge (session change or exit) also purges
//     unsent (Awaiting_Approval / Queued) ordinary Sends and syncs recipient notices & Pi outbox.
@(test)
peer_mail_sender_lifecycle_purges_unsent_sends :: proc(t: ^testing.T) {
	context.allocator = pm_reset(t)
	ui := Caller{kind = .UI}
	peer_mail_agent_nudge_hook = proc(tab: ^Tab, nudge: string) -> string {
		append(&pm_mock_nudges, strings.clone(nudge, runtime.heap_allocator()))
		return ""
	}

	proj, dir := pm_add_project(t, "pm-sender-purge")
	_, pi_a := pm_add_pi_tab(proj, dir, "pi-a-1", "Pi A")
	_, cl_b := pm_add_agent_tab(proj, dir, .Claude, "cl-b-1", "Claude B")
	_, pi_c := pm_add_pi_tab(proj, dir, "pi-c-1", "Pi C")

	_, tab_b, ct_b := agent_tab_of(cl_b)
	_, tab_c, _ := find_tab(pi_c)
	c_a := Caller{kind = .Panel, tab_id = pi_a}

	// A. Strict Awaiting_Approval ordinary Send purged when sender switches session.
	testing.expect(t, run_command(Set_Permission_Level{level = .Strict}, ui).ok)
	r_strict := run_command(Peer_Send{to_tab = cl_b, message = "stale strict send"}, c_a)
	testing.expect(t, r_strict.ok)
	mid_strict := json_path(r_strict.data, "mail_id")
	testing.expect_value(t, len(tab_b.peer_notices), 1)

	testing.expect(t, run_command(Pi_Session_Update{tab_id = pi_a, pi_session_id = "pi-a-2"}, c_a).ok)
	testing.expect_value(t, len(tab_b.peer_notices), 0)
	testing.expect(t, !run_command(Peer_Approve{mail_id = mid_strict}, ui).ok, "purged send cannot be approved")

	// B. Balanced Queued ordinary Sends (busy Agent_Tab + disconnected Pi_Tab) purged when sender exits.
	testing.expect(t, run_command(Set_Permission_Level{level = .Balanced}, ui).ok)
	ct_b.turn = .Working
	pm_mock_connected[pi_c] = false

	testing.expect(t, run_command(Peer_Send{to_tab = cl_b, message = "queued send to claude"}, c_a).ok)
	testing.expect(t, run_command(Peer_Send{to_tab = pi_c, message = "queued send to pi"}, c_a).ok)
	testing.expect_value(t, len(tab_b.peer_notices), 1)
	testing.expect_value(t, len(tab_c.peer_notices), 1)

	testing.expect(t, run_command(Tab_Exited{tab_id = pi_a, exit = {known = true, code = 0}}, Caller{kind = .Internal}).ok)
	testing.expect_value(t, len(tab_b.peer_notices), 0)
	testing.expect_value(t, len(tab_c.peer_notices), 0)
	testing.expect_value(t, peer_mail_queued_count(cl_b), 0)
	testing.expect_value(t, peer_mail_queued_count(pi_c), 0)

	// Making Claude idle and reconnecting Pi C must deliver ZERO stale sends!
	nudges_before := len(pm_mock_nudges)
	calls_before := len(pm_mock_calls)
	ct_b.turn = .Idle
	claude_tick()
	pm_mock_connected[pi_c] = true
	peer_mail_on_pi_reconnect(pi_c)
	testing.expect_value(t, len(pm_mock_nudges), nudges_before)
	testing.expect_value(t, len(pm_mock_calls), calls_before)

	pm_expect_invariants(t)
}

// 13. Regression (Finding 6 & Finding 7):
//     - peer_wait 300s bound is reserved for identified native Pi bridge callers (.Panel && !claude);
//       .Control (even targeting Atlas/Pi) clamps to 60s.
//     - O(V + E) cycle detection handles diamond DAGs cleanly without false positives and rejects cycles.
@(test)
peer_mail_wait_timeout_clamped_for_control_vs_panel_pi :: proc(t: ^testing.T) {
	context.allocator = pm_reset(t)
	peer_mail_agent_nudge_hook = proc(tab: ^Tab, nudge: string) -> string {return ""}

	proj, dir := pm_add_project(t, "pm-wait-clamp")
	home_dir := tk_dir(t, "pm-home-clamp")
	_, atlas := pm_add_pi_tab(0, home_dir, "atlas-1", "Atlas", is_home = true)
	_, pi_b := pm_add_pi_tab(proj, dir, "pi-b-1", "Pi B")
	_, pi_c := pm_add_pi_tab(proj, dir, "pi-c-1", "Pi C")
	_, pi_d := pm_add_pi_tab(proj, dir, "pi-d-1", "Pi D")

	c_ctrl_bound := Caller{kind = .Control, tab_id = atlas}
	c_ctrl_unbound := Caller{kind = .Control}
	c_panel_pi := Caller{kind = .Panel, tab_id = atlas}

	r_ask := run_command(Peer_Ask{to_tab = pi_b, message = "long ask", ttl_s = 600}, c_ctrl_bound)
	testing.expectf(t, r_ask.ok, "ask: %s", r_ask.error)
	aid := json_path(r_ask.data, "ask_id")

	// .Control callers targeting Atlas/Pi MUST clamp to 60s even when requesting 300s!
	testing.expect(t, run_command(Peer_Wait{ask_id = aid, timeout_s = 300}, c_ctrl_bound, request_id = 9201).pending)
	testing.expect(t, run_command(Peer_Wait{ask_id = aid, timeout_s = 300}, c_ctrl_unbound, request_id = 9202).pending)
	// Native Pi bridge (.Panel && !claude) gets up to 300s!
	testing.expect(t, run_command(Peer_Wait{ask_id = aid, timeout_s = 300}, c_panel_pi, request_id = 9203).pending)

	pm_mock_now = time.tick_add(pm_mock_now, 61 * time.Second)
	peer_mail_tick(pm_mock_now)
	f1, ok1 := pm_find_fin(9201)
	f2, ok2 := pm_find_fin(9202)
	_, ok3 := pm_find_fin(9203)
	testing.expect(t, ok1 && !f1.result.ok && strings.contains(f1.result.data, `"code":"timeout"`), ".Control bound to Atlas/Pi must clamp to 60s")
	testing.expect(t, ok2 && !f2.result.ok && strings.contains(f2.result.data, `"code":"timeout"`), "unbound .Control resolving to Atlas must clamp to 60s")
	testing.expect(t, !ok3, "native .Panel Pi caller must still be waiting past 60s")

	pm_mock_now = time.tick_add(pm_mock_now, 240 * time.Second)
	peer_mail_tick(pm_mock_now)
	f3, ok3_end := pm_find_fin(9203)
	testing.expect(t, ok3_end && !f3.result.ok && strings.contains(f3.result.data, `"code":"timeout"`), "native .Panel Pi caller times out at 300s")

	// Diamond DAG (atlas -> pi_b, atlas -> pi_c, pi_b -> pi_d, pi_c -> pi_d) is acyclic,
	// while pi_d -> atlas closes a cycle and is rejected!
	c_b := Caller{kind = .Panel, tab_id = pi_b}
	c_c := Caller{kind = .Panel, tab_id = pi_c}
	c_d := Caller{kind = .Panel, tab_id = pi_d}
	testing.expect(t, run_command(Peer_Ask{to_tab = pi_c, message = "a->c", ttl_s = 120}, c_panel_pi).ok)
	testing.expect(t, run_command(Peer_Ask{to_tab = pi_d, message = "b->d", ttl_s = 120}, c_b).ok)
	testing.expect(t, run_command(Peer_Ask{to_tab = pi_d, message = "c->d", ttl_s = 120}, c_c).ok)
	r_cyc := run_command(Peer_Ask{to_tab = atlas, message = "d->a", ttl_s = 120}, c_d)
	testing.expect(t, !r_cyc.ok && strings.contains(r_cyc.data, `"cycle_detected"`), "diamond back-edge cycle rejected")

	pm_expect_invariants(t)
}

} // when ODIN_TEST
