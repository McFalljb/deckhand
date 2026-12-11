package core

// What a browser's link gets of usage and jobs: the state stream's `usage` and `settings`
// sections, the gate's answers for the usage and job commands, and show_file for a browser's
// caller. Same rules as core_test.odin: shared global State, one thread, no processes.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"

@(private = "file")
wu_obj :: proc(v: json.Value) -> json.Object {o, _ := v.(json.Object); return o}

@(private = "file")
wu_str :: proc(o: json.Object, k: string) -> string {s, _ := o[k].(json.String); return string(s)}

@(private = "file")
wu_num :: proc(o: json.Object, k: string) -> f64 {
	#partial switch n in o[k] {
	case json.Float:   return f64(n)
	case json.Integer: return f64(n)
	}
	return -1
}

@(private = "file")
wu_section :: proc(name: string) -> json.Object {
	for x in state_sections(&state) do if x[0] == name {
		v, err := json.parse_string(x[1], allocator = context.temp_allocator)
		if err != nil do return nil
		return wu_obj(v)
	}
	return nil
}

// The Usage page's data on a browser's stream: the `usage` section carries every account's plan
// windows and its local Today / 7d / 30d totals with their per-model rows, and the parent vs
// subagents split with its per-role rows; the account's hash never leaves the core.
@(test)
web_usage_section_for_a_browser :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	inbox_drain()
	saved := state
	defer state = saved
	state = State{}
	when TEST_HOOKS { // a browser's link stands in through a test hook (a release-hooks build has none)
		web := Window_Link{web = true}
		old := window_link_swap_for_test(&web)
		defer window_link_swap_for_test(old)
		testing.expect(t, window_link_web(), "a browser's link")
	}
	windows := []Usage_Window{{used_percent = 82, window_mins = 300, resets_at = 2000}, {name = "opus", used_percent = 12, window_mins = 10080, resets_at = 9000}}
	models := []Usage_Model_Totals{{model = "gpt-x", week = {turns = 3, input = 100, output = 20, cost = 0.5}}}
	state.usage = []Usage_Account {
		{key = "claude:/h/.claude", source = .Claude, home = "/h/.claude", label = "Work", plan = "max", status = .Ok, windows = windows, credits = "none", limit_hit = true, read_at = 1000, account_hash = "HASH-NEVER-SENT", via = .Status_Line, reading = true},
		{key = "pi:openai", source = .Pi, label = "OpenAI", provider = "openai", status = .Ok, today = {turns = 1, input = 10, output = 5, cache_read = 7, cache_write = 2, cost = 0.25}, week = {turns = 3, input = 100, output = 20, cost = 0.5}, month = {turns = 9, input = 900, output = 90, cost = 1.5}, models = models},
		{key = "antigravity:antigravity", source = .Antigravity, label = "Antigravity", provider = "antigravity", status = .Ok, month = {turns = 2, input = 40}},
	}
	roles := []Usage_Subagent_Role{{role = "reviewer", runs = 4, today_runs = 1, week_runs = 2, week = {turns = 6, input = 60, cost = 0.1}, month = {turns = 8, input = 80, cost = 0.2}, avg_duration_ms = 65000}}
	state.usage_subagents = {parent_week = {turns = 10, input = 500, cost = 0.9}, subagent_week = {turns = 6, input = 60, cost = 0.1}, subagent_month = {turns = 8, input = 80, cost = 0.2}, subagent_runs = 4, roles = roles}
	defer {
		state.usage = nil
		state.usage_subagents = {}
	}

	u := wu_section("usage")
	if !testing.expect(t, u != nil, "a browser's stream has the usage section") do return
	rows, _ := u["usage"].(json.Array)
	if !testing.expect_value(t, len(rows), 3) do return
	c, p, a := wu_obj(rows[0]), wu_obj(rows[1]), wu_obj(rows[2])
	// a plan account: what the Plan limits card draws
	testing.expect(t, wu_str(c, "source") == "claude" && wu_str(c, "label") == "Work" && wu_str(c, "plan") == "max" && wu_str(c, "status") == "ok" && wu_str(c, "via") == "status_line", "the account")
	lh, _ := c["limit_hit"].(json.Boolean)
	rd, _ := c["reading"].(json.Boolean)
	testing.expect(t, bool(lh) && bool(rd) && wu_num(c, "read_at") == 1000 && wu_str(c, "credits") == "none", "its flags and age")
	ws, _ := c["windows"].(json.Array)
	if testing.expect_value(t, len(ws), 2) {
		w0, w1 := wu_obj(ws[0]), wu_obj(ws[1])
		testing.expect(t, wu_str(w0, "name") == "" && wu_num(w0, "used_percent") == 82 && wu_num(w0, "window_mins") == 300 && wu_num(w0, "resets_at") == 2000, "the main window: percent, length, reset")
		testing.expect(t, wu_str(w1, "name") == "opus" && wu_num(w1, "window_mins") == 10080, "a model's window")
	}
	_, hashed := c["account_hash"]
	testing.expect(t, !hashed, "the account's hash stays in the core")
	for x in state_sections(&state) do testing.expectf(t, !strings.contains(x[1], "HASH-NEVER-SENT"), "%s carries the account's hash", x[0])
	// a local provider: Today / 7d / 30d (turns, the four token counts, cost) and its models
	testing.expect(t, wu_str(p, "source") == "pi" && wu_str(p, "provider") == "openai", "pi's provider")
	td, wk, mo := wu_obj(p["today"]), wu_obj(p["week"]), wu_obj(p["month"])
	testing.expect(t, wu_num(td, "turns") == 1 && wu_num(td, "input") == 10 && wu_num(td, "output") == 5 && wu_num(td, "cache_read") == 7 && wu_num(td, "cache_write") == 2 && wu_num(td, "cost") == 0.25, "today")
	testing.expect(t, wu_num(wk, "turns") == 3 && wu_num(wk, "cost") == 0.5 && wu_num(mo, "turns") == 9 && wu_num(mo, "cost") == 1.5, "7d and 30d")
	ms, _ := p["models"].(json.Array)
	if testing.expect_value(t, len(ms), 1) do testing.expect(t, wu_str(wu_obj(ms[0]), "model") == "gpt-x" && wu_num(wu_obj(wu_obj(ms[0])["week"]), "turns") == 3, "a model's row")
	testing.expect(t, wu_str(a, "source") == "antigravity" && wu_num(wu_obj(a["month"]), "turns") == 2, "Antigravity's row")
	// parent vs subagents, by role
	sub := wu_obj(u["usage_subagents"])
	testing.expect(t, wu_num(wu_obj(sub["parent_week"]), "cost") == 0.9 && wu_num(wu_obj(sub["subagent_week"]), "cost") == 0.1 && wu_num(wu_obj(sub["subagent_month"]), "turns") == 8 && wu_num(sub, "subagent_runs") == 4, "the split")
	rs, _ := sub["roles"].(json.Array)
	if testing.expect_value(t, len(rs), 1) {
		r := wu_obj(rs[0])
		testing.expect(t, wu_str(r, "role") == "reviewer" && wu_num(r, "runs") == 4 && wu_num(r, "today_runs") == 1 && wu_num(r, "week_runs") == 2 && wu_num(r, "avg_duration_ms") == 65000 && wu_num(wu_obj(r["week"]), "turns") == 6, "a role's runs, totals and average")
	}
}

// The Jobs tab's limits on a browser's stream (settings.job_limits: all ten), and the gate's
// answers for the usage and job commands: Refresh usage, the limits, a job's runs and saving a
// job are a browser's; the settings that are this Mac's user's only stay so.
@(test)
web_job_limits_and_gate_for_a_browser :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	inbox_drain()
	saved := state
	defer state = saved
	state = State{}
	when TEST_HOOKS {
		web := Window_Link{web = true}
		old := window_link_swap_for_test(&web)
		defer window_link_swap_for_test(old)
	}
	browser := Caller{kind = .UI, web = true}
	r := run_command(Set_Job_Limits{max_cost = 0.5, timeout = 600, max_turns = 40, day = 1, week = 5, month = 20, concurrency = 2, loop_calls = 10, stall = 1200, fail_pause = 5}, browser)
	testing.expect(t, r.ok, r.error)
	st := wu_obj(wu_section("settings")["settings"])
	l := wu_obj(st["job_limits"])
	if !testing.expect(t, l != nil, "settings.job_limits on a browser's stream") do return
	want := [?]struct {
		key: string,
		v:   f64,
	}{{"max_cost", 0.5}, {"timeout", 600}, {"max_turns", 40}, {"day", 1}, {"week", 5}, {"month", 20}, {"concurrency", 2}, {"loop_calls", 10}, {"stall", 1200}, {"fail_pause", 5}}
	testing.expect_value(t, len(l), len(want))
	for w in want do testing.expectf(t, wu_num(l, w.key) == w.v, "%s: %v, want %v", w.key, wu_num(l, w.key), w.v)
	_, paused := st["jobs_paused"].(json.Boolean)
	testing.expect(t, paused, "jobs_paused (Run now's disabled state)")
	// 0 turns a limit off; a safety stop never goes below its floor; a negative amount is refused
	r = run_command(Set_Job_Limits{day = 0, stall = 0, loop_calls = 0, fail_pause = 0}, browser)
	testing.expect(t, r.ok, r.error)
	jl := state.settings.job_limits
	testing.expect(t, jl.day == 0 && jl.stall == 1 && jl.loop_calls == 2 && jl.fail_pause == 1, "off, and the safety stops' floors")
	testing.expect_value(t, run_command(Set_Job_Limits{week = -1}, browser).error, "amounts must be 0 (off) or more")
	testing.expect_value(t, state.settings.job_limits.week, 5)

	allowed := []Command{Refresh_Usage{}, Set_Job_Limits{}, Job_Runs{job = "x"}, Job_List{}, Job_Run_Now{job = "x"}, Job_Stop{}, Jobs_Pause{}, Jobs_Resume{}, Job_Save{text = "x"}, Job_Set_Enabled{job = "x"}, Job_Mark_Read{}}
	for cmd in allowed do testing.expectf(t, caller_may(browser, cmd), "%s: a browser's", command_type(cmd))
	testing.expect(t, web_may_run("refresh_usage", command_spec("refresh_usage").who) && web_may_run("set_job_limits", command_spec("set_job_limits").who) && web_may_run("job_runs", command_spec("job_runs").who), "the gate's own answer")
	testing.expect(t, !caller_may(browser, Set_Claude_Usage{}), "set_claude_usage stays this Mac's user's")
	// Refresh usage and the limits are the user's: never an agent's or a tab's
	for cmd in ([]Command{Refresh_Usage{}, Set_Job_Limits{}}) {
		testing.expectf(t, !caller_may({kind = .Control}, cmd) && !caller_may({kind = .Panel, tab_id = 1}, cmd), "%s: not an agent's", command_type(cmd))
	}
	// a job's runs: the command's own answer for a browser (no such job here)
	testing.expect_value(t, run_command(Job_Runs{job = "nope"}, browser).error, "no such job")
}

// For a browser's caller open_file is the window's (a browser hosts no editor views: no_window);
// show_file opens the file's tab in the session, in front, for a browser's caller too.
@(test)
web_open_in_editor_is_show_file :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	inbox_drain()
	saved := state
	defer state = saved
	state = State{}
	dir := fmt.aprintf("%s/dh-webopen-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	os.make_directory_all(fmt.tprintf("%s/src", dir))
	defer os.remove_all(dir)
	file := fmt.aprintf("%s/src/first.ts", dir)
	_ = os.write_entire_file(file, transmute([]u8)string("one\ntwo\nthree\n"))
	append(&state.projects, Project{id = new_id(), group = .Projects, cwd = strings.clone(dir), label = strings.clone("app")})
	s := Open_Session{id = new_id(), pi_session_id = strings.clone("p-1"), project_id = state.projects[0].id, cwd = strings.clone(dir)}
	append(&s.tabs, Tab{id = new_id(), kind = Pi_Tab{}, title = strings.clone("pi"), status = .Exited})
	s.active_tab = s.tabs[0].id
	session_panes_init(&s)
	append(&state.open_sessions, s)
	state.current_session = s.id
	sid := s.id
	when TEST_HOOKS { // a browser's link stands in through a test hook
		web := Window_Link{web = true}
		old := window_link_swap_for_test(&web)
		defer window_link_swap_for_test(old)
		testing.expect(t, window_link_web() && !tab_host_up(), "a browser's link hosts no tabs")
	}
	browser := Caller{kind = .UI, web = true}
	// open_file: the window's own; a browser gets no_window and no tab
	r := run_command(Open_File{path = file, session = sid, line = 2}, browser)
	testing.expect_value(t, r.error, NO_WINDOW_ERROR)
	testing.expect(t, strings.contains(r.data, `"no_window"`), r.data)
	testing.expect_value(t, len(find_session(sid).tabs), 1)
	// show_file, with the session and the line the Changes tab sends: the file's editor tab, in front
	testing.expect(t, caller_may(browser, Show_File{path = file, session = sid, line = 2}), "show_file is a browser's")
	r = run_command(Show_File{path = file, session = sid, line = 2}, browser)
	if !testing.expect(t, r.ok, r.error) do return
	fs := find_session(sid)
	if !testing.expect_value(t, len(fs.tabs), 2) do return
	et, is := fs.tabs[1].kind.(Editor_Tab)
	testing.expect(t, is && et.path == file && fs.tabs[1].id == r.created_id, "the file's editor tab")
	testing.expect(t, fs.active_tab == r.created_id && state.current_session == sid, "in front, in its session")
	testing.expect(t, strings.contains(r.data, `"kind":"editor"`) && strings.contains(r.data, `"already_open":false`), r.data)
	// again: the same tab, not a second one
	r = run_command(Show_File{path = file, session = sid, line = 3}, browser)
	testing.expect(t, r.ok && strings.contains(r.data, `"already_open":true`), r.data)
	testing.expect_value(t, len(find_session(sid).tabs), 2)
}

