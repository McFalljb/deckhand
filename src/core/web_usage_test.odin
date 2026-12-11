package core

// What a browser's Usage page, its Jobs tab's limits and run history, its job sheet's Advanced
// section and its Settings › Harnesses & Accounts read (web/src/app/UsagePage.tsx, Jobs.tsx,
// JobSheet.tsx, Settings.tsx): the state stream's `usage` and `settings` sections as a browser's
// link gets them, the gate's answers for their commands, the form's Advanced settings written
// into a note and read back, and Antigravity's status rows in webset. Same rules as
// core_test.odin: shared global State, one thread, no processes.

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
// answers for what the browser's Usage page and Jobs tab send: Refresh usage, the limits, a job's
// runs and the job sheet are a browser's; the settings that are this Mac's user's only stay so.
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

	allowed := []Command{Refresh_Usage{}, Set_Job_Limits{}, Job_Runs{job = "x"}, Job_List{}, Job_Run_Now{job = "x"}, Job_Stop{}, Jobs_Pause{}, Jobs_Resume{}, Job_Draft{op = "open"}, Job_Save{text = "x"}, Job_Set_Enabled{job = "x"}, Job_Mark_Read{}, Web_Settings{open = true}}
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

// The job sheet's Advanced settings (web_jobs.odin): read from a note into the form, written
// into it only when sent and only when they differ, refused in the parser's own words.
@(test)
web_job_draft_advanced :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	inbox_drain()
	state = State{}
	defer state = State{}
	data :: proc(r: Result) -> json.Object {
		v, _ := json.parse_string(r.data, allocator = context.temp_allocator)
		return wu_obj(v)
	}
	base := Job_Draft{op = "write", id = "abc123", date = "2026-11-16", name = "Triage", prompt = "Look at the PRs.", preset = "manual", for_project = "none", folder = "~/code/app"}

	// not sent (an older page): the note is the form's alone, enabled: true as a new note is
	d := data(job_draft_apply(base))
	plain := wu_str(d, "text")
	testing.expect_value(t, wu_str(d, "err"), "")
	testing.expect(t, strings.contains(plain, "enabled: true") && strings.contains(plain, `folder: ~/code/app`) && !strings.contains(plain, "touches:") && !strings.contains(plain, "worktree:") && !strings.contains(plain, "## Script"), plain)
	// sent as the note already says: byte for byte the same note
	same := base
	same.enabled, same.touches, same.worktree, same.check = "true", "", "", ""
	testing.expect_value(t, wu_str(data(job_draft_apply(same)), "text"), plain)

	// all four: enabled off (a job that exists: a new one is created enabled, below), a touches
	// list (a path with a colon quoted), worktree: false, a check
	adv := base
	adv.base, adv.id, adv.date, adv.path = plain, "", "", "/notes/jobs/triage.md"
	adv.enabled, adv.touches, adv.worktree, adv.check = "false", " src/ , docs/a:b.md,, ", "false", "git status --porcelain | grep ."
	d = data(job_draft_apply(adv))
	text := wu_str(d, "text")
	testing.expect_value(t, wu_str(d, "err"), "")
	testing.expect(t, strings.contains(text, "enabled: false") && !strings.contains(text, "enabled: true"), text)
	testing.expect(t, strings.contains(text, `touches: [src/, "docs/a:b.md"]`) && strings.contains(text, "worktree: false"), text)
	testing.expect(t, strings.contains(text, "## Script\n```sh\ngit status --porcelain | grep .\n```\n\n## Recent runs"), text)
	testing.expect(t, strings.index(text, "## Prompt") < strings.index(text, "## Script"), "the script goes after the prompt")
	// the parser's warnings about the note as written come with it (a list; what it holds is
	// job_parse's: jobs_note.odin)
	_, has_warns := d["warnings"].(json.Array)
	testing.expect(t, has_warns, "warnings")
	def := job_parse(text, "/new.md", context.temp_allocator)
	testing.expect(t, def.err == "" && !def.enabled && len(def.touches) == 2 && def.touches[1] == "docs/a:b.md" && def.script == "git status --porcelain | grep .", "the parser reads what was written")

	// read back into the form (Edit as note → Back to form, and open)
	f := wu_obj(data(job_draft_apply({op = "read", text = text, path = adv.path}))["form"])
	testing.expect(t, wu_str(f, "enabled") == "false" && wu_str(f, "touches") == "src/, docs/a:b.md" && wu_str(f, "worktree") == "false" && wu_str(f, "check") == "git status --porcelain | grep ." && wu_str(f, "folder") == "~/code/app", "the form's Advanced settings")

	// an edit: unchanged ones keep their lines (a comment stays); a cleared one's line goes
	noted, _ := strings.replace(text, "worktree: false", "worktree: false # keep me", 1, context.temp_allocator)
	edit := adv
	edit.base, edit.id, edit.date = noted, "", ""
	testing.expect_value(t, wu_str(data(job_draft_apply(edit)), "text"), noted)
	edit.enabled, edit.touches, edit.worktree, edit.check = "true", "", "", ""
	d = data(job_draft_apply(edit))
	cleared := wu_str(d, "text")
	testing.expect_value(t, wu_str(d, "err"), "")
	testing.expect(t, strings.contains(cleared, "enabled: true") && !strings.contains(cleared, "touches:") && !strings.contains(cleared, "worktree:") && !strings.contains(cleared, "## Script") && !strings.contains(cleared, "```"), cleared)
	testing.expect(t, strings.contains(cleared, "## Prompt\nLook at the PRs.") && strings.contains(cleared, "## Recent runs"), "the rest of the note stays")
	// a check replaced in place
	edit.base = text
	edit.enabled, edit.touches, edit.worktree, edit.check = nil, nil, nil, "make test"
	d = data(job_draft_apply(edit))
	swapped := wu_str(d, "text")
	testing.expect(t, strings.contains(swapped, "## Script\n```sh\nmake test\n```\n\n## Recent runs") && !strings.contains(swapped, "grep") && strings.count(swapped, "## Script") == 1, swapped)
	testing.expect(t, strings.contains(swapped, "enabled: false") && strings.contains(swapped, "worktree: false") && strings.contains(swapped, "touches: [src/"), "the ones not sent stay as the note has them")

	// what Create or Save would refuse, in the parser's and the form's own words; the preview
	// still shows a note
	wt := base
	wt.worktree = "true"
	d = data(job_draft_apply(wt))
	testing.expect_value(t, wu_str(d, "err"), "worktree: true is not supported yet (a later Deckhand step)")
	testing.expect(t, strings.contains(wu_str(d, "text"), "worktree: true"), "the preview shows it")
	bad := base
	bad.worktree = "maybe"
	testing.expect_value(t, wu_str(data(job_draft_apply(bad)), "err"), "Worktree: true or false")
	bad = adv
	bad.enabled = "yes"
	testing.expect_value(t, wu_str(data(job_draft_apply(bad)), "err"), "Enabled: true or false")
	bad = base
	bad.touches = "a]b"
	testing.expect_value(t, wu_str(data(job_draft_apply(bad)), "err"), "Touches: a path cannot hold ] or a line break")
	bad = base
	bad.check = "echo hi\n## Recent runs"
	d = data(job_draft_apply(bad))
	testing.expect_value(t, wu_str(d, "err"), "Script: it cannot hold a ``` line or a ## Prompt, ## Script, ## Check, ## Handoff or ## Recent runs heading")
	testing.expect(t, !strings.contains(wu_str(d, "text"), "## Script"), "a script that is not right is not written")
	bad.check = "```\nrm -rf /\n```"
	testing.expect(t, strings.has_prefix(wu_str(data(job_draft_apply(bad)), "err"), "Script: "), "a fence in a script")

	// a path holding a comma (PR 6's quote-aware touches): sent quoted, written as one item, read
	// back into the form the same way, and left alone when sent again unchanged
	comma := adv
	comma.base, comma.touches = text, `"src/foo,bar", docs/`
	ctext := wu_str(data(job_draft_apply(comma)), "text")
	cd := job_parse(ctext, "/new.md", context.temp_allocator)
	testing.expect(t, cd.err == "" && len(cd.touches) == 2 && cd.touches[0] == "src/foo,bar" && cd.touches[1] == "docs/", ctext)
	cf := wu_obj(data(job_draft_apply({op = "read", text = ctext, path = adv.path}))["form"])
	testing.expect_value(t, wu_str(cf, "touches"), `"src/foo,bar", docs/`)
	comma.base = ctext
	testing.expect_value(t, wu_str(data(job_draft_apply(comma)), "text"), ctext)
	// a path holding a quote: sent doubled inside quotes, written and read back as the one path,
	// the same note when sent again
	quote := adv
	quote.base, quote.touches = text, `"src/say ""hi"".md", docs/`
	qtext := wu_str(data(job_draft_apply(quote)), "text")
	qd := job_parse(qtext, "/new.md", context.temp_allocator)
	testing.expect(t, qd.err == "" && len(qd.touches) == 2 && qd.touches[0] == `src/say "hi".md` && qd.touches[1] == "docs/", qtext)
	qf := wu_obj(data(job_draft_apply({op = "read", text = qtext, path = adv.path}))["form"])
	testing.expect_value(t, wu_str(qf, "touches"), `"src/say ""hi"".md", docs/`)
	quote.base = qtext
	testing.expect_value(t, wu_str(data(job_draft_apply(quote)), "text"), qtext)

	// CRLF notes keep their line endings
	crlf, _ := strings.replace_all(plain, "\n", "\r\n", context.temp_allocator)
	edit = base
	edit.base, edit.id, edit.date = crlf, "", ""
	edit.touches, edit.check = "src/", "true"
	out := wu_str(data(job_draft_apply(edit)), "text")
	testing.expect(t, strings.contains(out, "touches: [src/]\r\n") && strings.contains(out, "## Script\r\n```sh\r\ntrue\r\n```\r\n"), "CRLF kept")
	stripped, _ := strings.replace_all(out, "\r\n", "", context.temp_allocator)
	testing.expect(t, !strings.contains(stripped, "\n") && !strings.contains(stripped, "\r"), "no bare line feed or carriage return")

	// the wire: the four are optional, and never in the redacted log
	cmd, perr := parse_command(`{"type":"job_draft","op":"write","name":"x","enabled":"false","touches":"SECRET-PATH","worktree":"false","check":"SECRET-CMD"}`, context.temp_allocator)
	jd, is := cmd.(Job_Draft)
	if testing.expect(t, perr == "" && is, perr) {
		en, _ := jd.enabled.?
		ck, has_ck := jd.check.?
		testing.expect(t, en == "false" && has_ck && ck == "SECRET-CMD", "parsed")
		red := command_json(cmd, redact = true)
		testing.expect(t, !strings.contains(red, "SECRET-PATH") && !strings.contains(red, "SECRET-CMD"), red)
	}
	cmd, perr = parse_command(`{"type":"job_draft","op":"write"}`, context.temp_allocator)
	jd, _ = cmd.(Job_Draft)
	_, has_en := jd.enabled.?
	_, has_touches := jd.touches.?
	testing.expect(t, perr == "" && !has_en && !has_touches, "not sent: unset")
}

// Settings › Harnesses & Accounts in a browser: Antigravity's status rows are sent with pi's, Claude
// Code's, Codex's and Copilot's (each harness's rows under its own status, read-only: Install…
// and Update… open the window's sheet, at the Mac).
@(test)
web_settings_agy_status :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	inbox_drain()
	state = State{}
	core_detach_window()
	defer {
		state = State{}
		core_detach_window()
	}
	v, err := json.parse_string(web_settings_json(), allocator = context.temp_allocator)
	testing.expect_value(t, err, json.Error.None)
	rows, _ := wu_obj(v)["settings"].(json.Array)
	by := make(map[string]json.Object, context.temp_allocator)
	for r in rows do by[wu_str(wu_obj(r), "id")] = wu_obj(r)
	agy, has := by["agy_status"]
	if !testing.expect(t, has, "agy_status sent") do return
	may, _ := agy["web"].(json.Boolean)
	testing.expect(t, wu_str(agy, "kind") == "status" && wu_str(agy, "section") == "agents" && wu_str(agy, "card") == "Antigravity" && !bool(may), "a status of Harnesses & Accounts, changed at the Mac")
	items, _ := agy["items"].(json.Array)
	if !testing.expect(t, len(items) > 0, "Antigravity's rows are sent") do return
	// the checklist's rows of the Antigravity harness, each once, under no other status
	want := make([dynamic]string, context.temp_allocator)
	for r in settings_file_rows() do if r.group == "agents" && setting_for_row(r.path) == setting_by_id("agy_status") do append(&want, strings.trim_space(r.label))
	testing.expect_value(t, len(items), len(want))
	first := wu_obj(items[0])
	testing.expect_value(t, wu_str(first, "label"), "Antigravity tabs")
	testing.expect(t, wu_str(first, "detail") != "", "its version, or why it is not there")
	for it, i in items {
		o := wu_obj(it)
		if i < len(want) do testing.expect_value(t, wu_str(o, "label"), want[i])
		acts, _ := o["acts"].(json.Array)
		testing.expectf(t, len(acts) == 0, "%s: no action from a browser", wu_str(o, "label"))
	}
	total := 0
	for id in ([]string{"pi_status", "claude_status", "codex_status", "agy_status", "copilot_status"}) {
		s, sent := by[id]
		testing.expectf(t, sent, "%s sent", id)
		its, _ := s["items"].(json.Array)
		total += len(its)
		if id != "agy_status" do for it in its do testing.expectf(t, wu_str(wu_obj(it), "label") != "Antigravity tabs", "%s holds Antigravity's row", id)
	}
	n := 0
	for r in settings_file_rows() do if r.group == "agents" do n += 1
	testing.expect_value(t, total, n) // every Harnesses & Accounts row reaches the page, under one status
}

// The Changes tab's "Open in editor" in a browser is show_file, as its Files tree's: open_file is
// the window's (a browser hosts no editor views: no_window), show_file opens the file's tab in the
// session, in front, for a browser's caller too.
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

// A new job is created enabled, whatever the sheet sent (job_note_save: Create writes
// enabled: true), so the sheet's note for a new job never says otherwise: what job_draft shows is
// what Create writes. A job that exists keeps its own choice, through Save.
@(test)
web_job_draft_new_job_is_created_enabled :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	inbox_drain()
	dir := fmt.aprintf("%s/dh-webjob-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	notes := fmt.aprintf("%s/notes", dir)
	os.make_directory_all(fmt.tprintf("%s/jobs", notes))
	old_root := home_root
	home_root = fmt.aprintf("%s/data", dir)
	os.make_directory_all(home_root)
	jobs_reset()
	saved := state.settings
	state.settings.home_dir = strings.clone(notes)
	defer {
		jobs_reset()
		jobs_rows_free_all()
		state.settings = saved
		home_root = old_root
		os.remove_all(dir)
	}
	data :: proc(r: Result) -> json.Object {
		v, _ := json.parse_string(r.data, allocator = context.temp_allocator)
		return wu_obj(v)
	}
	id, date := job_new_id_date()
	draft := Job_Draft{op = "write", id = id, date = date, name = "Sheet job", prompt = "Look.", preset = "manual", for_project = "none", folder = "~"}

	// a new job, Enabled: Off sent (an older page, or a script): the note still says enabled: true,
	// and Create writes exactly the note the sheet showed
	draft.enabled = "false"
	d := data(job_draft_apply(draft))
	shown := wu_str(d, "text")
	testing.expect_value(t, wu_str(d, "err"), "")
	testing.expect(t, strings.contains(shown, "enabled: true") && !strings.contains(shown, "enabled: false"), shown)
	path, err := job_note_save("", shown)
	if !testing.expect_value(t, err, "") do return
	written, _ := os.read_entire_file(path, context.temp_allocator)
	testing.expect_value(t, string(written), shown)
	testing.expect(t, job_parse(string(written), path, context.temp_allocator).enabled, "created enabled")
	// Edit as note for a new job: enabled: false typed by hand reads back as on, and writes as on
	typed, _ := strings.replace(shown, "enabled: true", "enabled: false", 1, context.temp_allocator)
	f := wu_obj(data(job_draft_apply({op = "read", text = typed}))["form"])
	testing.expect_value(t, wu_str(f, "enabled"), "true")
	back := draft
	back.base, back.id, back.date, back.enabled = typed, "", "", nil
	d = data(job_draft_apply(back))
	testing.expect(t, strings.contains(wu_str(d, "text"), "enabled: true") && !strings.contains(wu_str(d, "text"), "enabled: false"), wu_str(d, "text"))

	// the job exists now: its own Enabled is the user's, through the form and Save
	jobs_scan(true)
	edit := Job_Draft{op = "write", name = "Sheet job", prompt = "Look.", preset = "manual", for_project = "none", folder = "~", base = string(written), path = path, enabled = "false"}
	d = data(job_draft_apply(edit))
	off := wu_str(d, "text")
	testing.expect_value(t, wu_str(d, "err"), "")
	testing.expect(t, strings.contains(off, "enabled: false") && !strings.contains(off, "enabled: true"), off)
	p2, err2 := job_note_save(path, off, job_note_hash(string(written)))
	if !testing.expect_value(t, err2, "") do return
	testing.expect_value(t, p2, path)
	now, _ := os.read_entire_file(path, context.temp_allocator)
	testing.expect_value(t, string(now), off)
	testing.expect(t, !job_parse(string(now), path, context.temp_allocator).enabled, "saved disabled")
	f = wu_obj(data(job_draft_apply({op = "read", text = string(now), path = path}))["form"])
	testing.expect_value(t, wu_str(f, "enabled"), "false")
	// and back on
	edit.base, edit.enabled = string(now), "true"
	on := wu_str(data(job_draft_apply(edit)), "text")
	_, err = job_note_save(path, on, job_note_hash(string(now)))
	testing.expect_value(t, err, "")
	now, _ = os.read_entire_file(path, context.temp_allocator)
	testing.expect(t, job_parse(string(now), path, context.temp_allocator).enabled, "saved enabled again")
}
