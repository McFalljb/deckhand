package core

// Copilot CLI transcript indexing (memory_index.odin memory_walk_copilot, memory_parsers.odin
// memory_chunk_copilot_transcript) and copilot scoping in memory_search / memory_open.
// Temp dirs only; never starts a real copilot. Every test sets context.allocator to the heap and
// keeps saved env values on the heap so single-threaded runs (ODIN_TEST_THREADS=1) stay clean.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import jg "../jsonguard"

@(private = "file")
cpm_dir :: proc(name: string) -> string {
	d := fmt.tprintf("%s/deckhand-cpm-%s-%d", os.get_env("TMPDIR", context.temp_allocator), name, os.get_pid())
	os.remove_all(d)
	os.make_directory_all(d)
	r := fs_real(d)
	return strings.trim_right(r != "" ? r : d, "/")
}

@(private = "file")
cpm_write :: proc(path, content: string) -> bool {
	i := strings.last_index_byte(path, '/')
	if i > 0 do os.make_directory_all(path[:i])
	return os.write_entire_file(path, transmute([]u8)content) == nil
}

@(private = "file")
cpm_parse :: proc(t: ^testing.T, data: string) -> (json.Object, bool) {
	v, err := jg.parse(transmute([]u8)data, .JSON, false, context.temp_allocator)
	testing.expectf(t, err == nil, "parse json failed: %v (%s)", err, data)
	if err != nil do return nil, false
	o, ok := v.(json.Object)
	return o, ok
}

@(private = "file")
cpm_total :: proc(t: ^testing.T, r: Result) -> int {
	testing.expectf(t, r.ok, "search failed: %s", r.error)
	if !r.ok do return -1
	o, ok := cpm_parse(t, r.data)
	if !ok do return -1
	return int(o["total"].(json.Float))
}

// Saved environment variables (heap-allocated), restored on cpm_env_restore.
@(private = "file")
Cpm_Env :: struct {
	name: string,
	val:  string,
	had:  bool,
}

@(private = "file")
cpm_env_set :: proc(saved: ^[dynamic]Cpm_Env, name, val: string) {
	heap := runtime.heap_allocator()
	old, had := os.lookup_env(name, heap)
	append(saved, Cpm_Env{name = name, val = old, had = had})
	os.set_env(name, val)
}

@(private = "file")
cpm_env_restore :: proc(saved: ^[dynamic]Cpm_Env) {
	heap := runtime.heap_allocator()
	#reverse for e in saved^ {
		if e.had do os.set_env(e.name, e.val)
		else do os.unset_env(e.name)
		delete(e.val, heap)
	}
	delete(saved^)
}

@(private = "file")
cpm_event :: proc(typ, ts, data: string) -> string {
	return strings.concatenate({`{"type":"`, typ, `","id":"e","timestamp":"`, ts, `","parentId":null,"data":`, data, "}\n"}, context.temp_allocator)
}

@(private = "file")
cpm_q :: proc(s: string) -> string {
	b := strings.builder_make(context.temp_allocator)
	json_quote(&b, s)
	return strings.to_string(b)
}

@(test)
copilot_memory_index_search_open_and_scoping :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root := cpm_dir("index")
	defer os.remove_all(root)

	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	claude_a := fmt.tprintf("%s/claude-a", root)
	pi_agent := fmt.tprintf("%s/pi-agent", root)
	codex_home := fmt.tprintf("%s/codex-home", root)
	cp_home := fmt.tprintf("%s/copilot-home", root)
	outside := fmt.tprintf("%s/outside", root)
	proj1 := fmt.tprintf("%s/proj-alpha", root)
	proj2 := fmt.tprintf("%s/proj-beta", root)
	for d in ([]string{ddir, notes, claude_a, pi_agent, codex_home, cp_home, outside, proj1, proj2}) do os.make_directory_all(d)

	old_state := state
	old_cooldown := memory_sync_cooldown
	memory_sync_cooldown = 0
	memory_sync_reset()
	saved := make([dynamic]Cpm_Env, runtime.heap_allocator())
	cpm_env_set(&saved, "DECKHAND_DATA_DIR", ddir)
	cpm_env_set(&saved, "CLAUDE_CONFIG_DIR", claude_a)
	cpm_env_set(&saved, "PI_CODING_AGENT_DIR", pi_agent)
	cpm_env_set(&saved, "CODEX_HOME", codex_home)
	cpm_env_set(&saved, "COPILOT_HOME", cp_home)
	defer {
		memory_sync_cooldown = old_cooldown
		memory_sync_reset()
		cpm_env_restore(&saved)
		state = old_state
		claude_accounts_gen += 1
	}

	state = State{}
	state.settings.home_dir = notes
	append(&state.projects, Project{id = 10, cwd = proj1, name = "Alpha", label = "Alpha"})
	append(&state.projects, Project{id = 20, cwd = proj2, name = "Beta", label = "Beta"})
	sess1 := Open_Session{id = 100, project_id = 10, cwd = proj1}
	append(&sess1.tabs, Tab{id = 301, title = "Copilot", kind = Claude_Tab{harness = .Copilot}})
	append(&state.open_sessions, sess1)
	claude_accounts_gen += 1
	defer {
		for &osess in state.open_sessions do delete(osess.tabs)
		delete(state.open_sessions)
		delete(state.projects)
	}

	ss := fmt.tprintf("%s/session-state", cp_home)
	sid1 :: "11111111-1111-4111-8111-111111111111"
	sid2 :: "22222222-2222-4222-8222-222222222222"

	// Session 1 (Alpha, cwd from session.start): prose, a subagent reply, tools, junk lines, secrets.
	s1 := strings.concatenate({
		cpm_event("session.start", "2026-12-01T10:00:00.000Z", strings.concatenate({`{"sessionId":"`, sid1, `","version":1,"producer":"copilot-agent","copilotVersion":"1.0.120","startTime":"2026-12-01T10:00:00.000Z","selectedModel":"gpt-5","context":{"cwd":`, cpm_q(proj1), `}}`}, context.temp_allocator)),
		`{"type":"user.message","data":{"content":"truncated line with copilot_truncated_canary_5150`, "\n",
		"not json at all copilot_garbage_canary_7731\n",
		`["an","array","copilot_array_canary_4410"]`, "\n",
		cpm_event("hook.future_event", "2026-12-01T10:00:00.500Z", `{"content":"copilot_unknown_event_canary_9904"}`),
		`{"type":"user.message","data":"copilot_bad_data_canary_3381"}`, "\n",
		`{"type":"user.message","data":{"content":42}}`, "\n",
		cpm_event("user.message", "2026-12-01T10:00:01.000Z", `{"content":"Please fix copilot_aurora_kernel for dana@copilot.example with ghp_abcdefghijklmnopqrstuvwxyz0123456789AB","attachments":[]}`),
		cpm_event("assistant.message", "2026-12-01T10:00:02.000Z", `{"messageId":"m1","content":"Looking at copilot_aurora_kernel now","toolRequests":[{"toolCallId":"t1","name":"bash","arguments":{"command":"go test ./..."}}]}`),
		cpm_event("assistant.message", "2026-12-01T10:00:02.500Z", `{"messageId":"m2","content":"copilot_subagent_canary_2207","parentToolCallId":"task-1"}`),
		cpm_event("tool.execution_start", "2026-12-01T10:00:03.000Z", `{"toolCallId":"t1","toolName":"bash","arguments":{"command":"go test ./... -run copilot_tooltest_marker","description":"run tests"}}`),
		cpm_event("tool.execution_complete", "2026-12-01T10:00:04.000Z", `{"toolCallId":"t1","success":false,"error":{"message":"FAIL copilot_tool_failure_marker token sk-ant-abcdefghijklmnopqrstuvwx"}}`),
		cpm_event("tool.execution_start", "2026-12-01T10:00:05.000Z", `{"toolCallId":"t2","toolName":"view","arguments":{"path":"/repo/copilot_view_canary_6620.go"}}`),
		cpm_event("tool.execution_complete", "2026-12-01T10:00:06.000Z", `{"toolCallId":"t2","success":false,"result":{"content":"copilot_view_canary_6620 contents"}}`),
		cpm_event("user.message", "2026-12-01T10:00:07.000Z", `{"content":"Third turn follow-up on copilot_aurora_kernel"}`),
	}, context.temp_allocator)
	testing.expect(t, cpm_write(fmt.tprintf("%s/%s/events.jsonl", ss, sid1), s1))

	// Session 2 (Beta): no cwd in session.start, so the cwd comes from workspace.yaml.
	testing.expect(t, cpm_write(fmt.tprintf("%s/%s/workspace.yaml", ss, sid2), fmt.tprintf("id: %s\ncwd: %s\nsummary: beta work\n", sid2, proj2)))
	testing.expect(t, cpm_write(fmt.tprintf("%s/%s/events.jsonl", ss, sid2), strings.concatenate({
		cpm_event("session.start", "2026-12-01T11:00:00.000Z", `{"sessionId":"22222222-2222-4222-8222-222222222222","version":1}`),
		cpm_event("user.message", "2026-12-01T11:00:01.000Z", `{"content":"Beta copilot_equinox_relay question"}`),
	}, context.temp_allocator)))

	// Session 3: a symlinked session folder pointing outside session-state (never followed).
	testing.expect(t, cpm_write(fmt.tprintf("%s/evil/events.jsonl", outside), cpm_event("user.message", "2026-12-01T12:00:00.000Z", `{"content":"copilot_symlink_dir_canary_8123"}`)))
	testing.expect(t, os.symlink(fmt.tprintf("%s/evil", outside), fmt.tprintf("%s/33333333-3333-4333-8333-333333333333", ss)) == nil)
	// Session 4: events.jsonl itself a symlink (never followed).
	testing.expect(t, cpm_write(fmt.tprintf("%s/evil-events.jsonl", outside), cpm_event("user.message", "2026-12-01T12:00:00.000Z", `{"content":"copilot_symlink_file_canary_8124"}`)))
	os.make_directory_all(fmt.tprintf("%s/44444444-4444-4444-8444-444444444444", ss))
	testing.expect(t, os.symlink(fmt.tprintf("%s/evil-events.jsonl", outside), fmt.tprintf("%s/44444444-4444-4444-8444-444444444444/events.jsonl", ss)) == nil)

	ui := Caller{kind = .UI}
	ctl := Caller{kind = .Control}
	panel := Caller{kind = .Panel, tab_id = 301}

	rb := run_command(Memory_Rebuild{full = true}, ui)
	testing.expectf(t, rb.ok, "rebuild failed: %s", rb.error)

	// Junk, unknown, subagent and symlinked content is never indexed; the rest of the file is.
	for canary in ([]string{"copilot_truncated_canary_5150", "copilot_garbage_canary_7731", "copilot_array_canary_4410", "copilot_unknown_event_canary_9904", "copilot_bad_data_canary_3381", "copilot_subagent_canary_2207", "copilot_symlink_dir_canary_8123", "copilot_symlink_file_canary_8124", "copilot_view_canary_6620"}) {
		testing.expectf(t, cpm_total(t, run_command(Memory_Search{query = canary, all_accounts = true}, ui)) == 0, "%s must not be indexed", canary)
	}

	// The Copilot tab's panel (Alpha) finds session 1's three prose turns, redacted, harness=copilot.
	r1 := run_command(Memory_Search{query = "copilot_aurora_kernel", harness = "copilot"}, panel)
	testing.expectf(t, r1.ok, "panel copilot search failed: %s", r1.error)
	testing.expect(t, !strings.contains(r1.data, "dana@copilot.example"), "email must be redacted")
	testing.expect(t, !strings.contains(r1.data, "ghp_abcdefghijklmnopqrstuvwxyz0123456789AB"), "GitHub token must be redacted")
	testing.expect(t, !strings.contains(r1.data, "events.jsonl"), "raw session-state path must never leak")
	turn2_id := ""
	if o, ok := cpm_parse(t, r1.data); ok {
		hits := o["hits"].(json.Array)
		// Three prose turns, plus the tool row whose session title names the query (own project tab).
		testing.expectf(t, len(hits) == 4, "hits: %s", r1.data)
		prose := 0
		for h in hits {
			ho := h.(json.Object)
			testing.expect_value(t, string(ho["harness"].(json.String)), "copilot")
			testing.expect_value(t, string(ho["account"].(json.String)), "Default")
			testing.expect_value(t, string(ho["project"].(json.String)), "Alpha")
			if string(ho["role"].(json.String)) == "tool" do continue
			prose += 1
			if int(ho["line_or_turn_start"].(json.Float)) == 2 do turn2_id = string(ho["id"].(json.String))
		}
		testing.expect_value(t, prose, 3)
	}
	testing.expect(t, strings.has_prefix(turn2_id, "mem_"), "assistant turn 2 indexed")

	// memory_open on turn 2 with context: turns 1..3, still redacted.
	ro := run_command(Memory_Open{id = turn2_id, before = 1, after = 1}, panel)
	testing.expectf(t, ro.ok, "copilot open failed: %s", ro.error)
	testing.expect(t, !strings.contains(ro.data, "dana@copilot.example"), "open must stay redacted")
	if o, ok := cpm_parse(t, ro.data); ok {
		testing.expect_value(t, string(o["harness"].(json.String)), "copilot")
		testing.expect_value(t, int(o["line_or_turn_start"].(json.Float)), 1)
		testing.expect_value(t, int(o["line_or_turn_end"].(json.Float)), 3)
	}

	// Harness filters: copilot rows are not codex rows.
	testing.expect_value(t, cpm_total(t, run_command(Memory_Search{query = "copilot_aurora_kernel", harness = "codex"}, ui)), 0)
	testing.expect_value(t, cpm_total(t, run_command(Memory_Search{query = "copilot_aurora_kernel", harness = "copilot", role = "user"}, ui)), 2)

	// Tool rows: the failing test command is in tool_fts (local user), with its secret redacted.
	rt := run_command(Memory_Search{query = "copilot_tool_failure_marker", role = "tool", harness = "copilot"}, ui)
	testing.expectf(t, rt.ok, "tool search failed: %s", rt.error)
	testing.expect(t, !strings.contains(rt.data, "sk-ant-abcdefghijklmnopqrstuvwx"), "tool error secret must be redacted")
	if o, ok := cpm_parse(t, rt.data); ok do testing.expect_value(t, int(o["total"].(json.Float)), 1)

	// Project scoping: the Alpha panel never sees Beta; Control (default account) does.
	testing.expect_value(t, cpm_total(t, run_command(Memory_Search{query = "copilot_equinox_relay"}, panel)), 0)
	testing.expect_value(t, cpm_total(t, run_command(Memory_Search{query = "copilot_equinox_relay"}, ctl)), 1)
	rbeta := run_command(Memory_Search{query = "copilot_equinox_relay", harness = "copilot", project_id = 20}, ui)
	testing.expect_value(t, cpm_total(t, rbeta), 1)
	beta_id := ""
	if o, ok := cpm_parse(t, rbeta.data); ok {
		hits := o["hits"].(json.Array)
		if len(hits) == 1 do beta_id = string(hits[0].(json.Object)["id"].(json.String))
	}
	r_open_beta := run_command(Memory_Open{id = beta_id}, panel)
	testing.expect(t, !r_open_beta.ok, "Alpha panel must not open a Beta Copilot chunk")
	testing.expect_value(t, r_open_beta.error, "not found or out of scope")

	// Account scoping: Copilot has one home; its label works, another name fails closed.
	testing.expect_value(t, cpm_total(t, run_command(Memory_Search{query = "copilot_equinox_relay", harness = "copilot", account = "Default"}, ctl)), 1)
	r_bad := run_command(Memory_Search{query = "copilot_equinox_relay", harness = "copilot", account = "Work"}, ui)
	testing.expect(t, !r_bad.ok, "an unknown Copilot account must fail")
	r_bad_h := run_command(Memory_Search{query = "x", harness = "gemini"}, ui)
	testing.expect(t, !r_bad_h.ok && strings.contains(r_bad_h.error, "copilot"), r_bad_h.error)

	// The indexer reads session-state, but the credential guard still denies it everywhere else.
	ev1 := fmt.tprintf("%s/%s/events.jsonl", ss, sid1)
	testing.expect(t, copilot_credential(ev1), "events.jsonl stays denied to editor/Files/uploads/agents")
	testing.expect(t, settings_credential(ev1), "settings_credential denies events.jsonl")
	testing.expect(t, copilot_credential(fmt.tprintf("%s/%s/workspace.yaml", ss, sid2)), "workspace.yaml stays denied")
	testing.expect(t, copilot_credential(ss), "session-state itself stays denied")

	// memory_sessions{harness = "copilot"}: the Alpha panel lists only session 1; Control lists both.
	sessions_of :: proc(t: ^testing.T, r: Result) -> (ids: [dynamic]string) {
		ids = make([dynamic]string, context.temp_allocator)
		testing.expectf(t, r.ok, "memory_sessions failed: %s", r.error)
		if !r.ok do return
		o, ok := cpm_parse(t, r.data)
		if !ok do return
		for sv in o["sessions"].(json.Array) {
			so := sv.(json.Object)
			testing.expect_value(t, string(so["harness"].(json.String)), "copilot")
			append(&ids, string(so["session_id"].(json.String)))
		}
		return
	}
	panel_ids := sessions_of(t, run_command(Memory_Sessions{harness = "copilot"}, panel))
	testing.expectf(t, len(panel_ids) == 1, "panel copilot sessions: %v", panel_ids)
	ctl_ids := sessions_of(t, run_command(Memory_Sessions{harness = "copilot"}, ctl))
	testing.expectf(t, len(ctl_ids) == 2, "control copilot sessions: %v", ctl_ids)
	testing.expect_value(t, len(sessions_of(t, run_command(Memory_Sessions{harness = "copilot", account = "Default"}, ctl))), 2)
	testing.expect(t, !run_command(Memory_Sessions{harness = "gemini"}, ui).ok, "unknown harness fails")
	s1_sid := len(panel_ids) == 1 ? panel_ids[0] : ""

	// memory_read_session, SQLite fast path (chunks_complete, stamp matches, no tools).
	rr := run_command(Memory_Read_Session{session_id = s1_sid, from_turn = 1, to_turn = 3}, panel)
	testing.expectf(t, rr.ok, "copilot read_session (fast path) failed: %s", rr.error)
	testing.expect(t, strings.contains(rr.data, "[Turn 1]") && strings.contains(rr.data, "[Turn 3]"), rr.data)
	testing.expect(t, strings.contains(rr.data, "Third turn follow-up"), rr.data)
	testing.expect(t, !strings.contains(rr.data, "dana@copilot.example"), "fast path stays redacted")
	testing.expect(t, !strings.contains(rr.data, "copilot_subagent_canary_2207"), "fast path never shows a subagent reply")

	// Disk-streaming fallback with include_tools (the session's own project tab): same turn
	// numbering as the index, tool notes attached and redacted, no subagent reply.
	rt2 := run_command(Memory_Read_Session{session_id = s1_sid, from_turn = 1, to_turn = 3, include_tools = true}, panel)
	testing.expectf(t, rt2.ok, "copilot read_session (include_tools) failed: %s", rt2.error)
	testing.expect(t, strings.contains(rt2.data, "[Turn 1]") && strings.contains(rt2.data, "[Turn 2]") && strings.contains(rt2.data, "[Turn 3]"), rt2.data)
	testing.expect(t, strings.contains(rt2.data, "Third turn follow-up"), rt2.data)
	testing.expect(t, strings.contains(rt2.data, "[tool_call: bash]") && strings.contains(rt2.data, "copilot_tooltest_marker"), rt2.data)
	testing.expect(t, strings.contains(rt2.data, "[tool_result: error]") && strings.contains(rt2.data, "copilot_tool_failure_marker"), rt2.data)
	testing.expect(t, !strings.contains(rt2.data, "sk-ant-abcdefghijklmnopqrstuvwx"), "tool notes stay redacted")
	testing.expect(t, !strings.contains(rt2.data, "dana@copilot.example"), "fallback prose stays redacted")
	testing.expect(t, !strings.contains(rt2.data, "copilot_subagent_canary_2207"), "fallback never shows a subagent reply")
	testing.expect(t, !strings.contains(rt2.data, "copilot_truncated_canary_5150"), "fallback skips malformed lines")

	// Disk-streaming fallback on a stale stamp (the file grew since indexing): the new turn reads.
	testing.expect(t, cpm_write(ev1, strings.concatenate({s1, cpm_event("assistant.message", "2026-12-01T10:00:08.000Z", `{"content":"copilot_stale_turn_four_marker"}`)}, context.temp_allocator)))
	rs := run_command(Memory_Read_Session{session_id = s1_sid, from_turn = 3, to_turn = 4}, panel)
	testing.expectf(t, rs.ok, "copilot read_session (stale stamp) failed: %s", rs.error)
	testing.expect(t, strings.contains(rs.data, "[Turn 4]") && strings.contains(rs.data, "copilot_stale_turn_four_marker"), rs.data)
	testing.expect(t, strings.contains(rs.data, "Third turn follow-up"), rs.data)
}

@(test)
copilot_memory_notes_walk_credential_guard :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root := cpm_dir("cred")
	defer os.remove_all(root)
	ddir := fmt.tprintf("%s/data", root)
	cp_home := fmt.tprintf("%s/Copilot-Home", root)
	os.make_directory_all(ddir)
	for d in ([]string{"session-state/88888888-8888-4888-8888-888888888888", "mcp-secrets", "mcp-oauth-config", "skills/a", "instructions", "logs"}) {
		os.make_directory_all(fmt.tprintf("%s/%s", cp_home, d))
	}

	saved := make([dynamic]Cpm_Env, runtime.heap_allocator())
	cpm_env_set(&saved, "DECKHAND_DATA_DIR", ddir)
	cpm_env_set(&saved, "COPILOT_HOME", cp_home)
	defer cpm_env_restore(&saved)

	job := memory_sync_job_make(false)
	defer memory_sync_job_free(job)

	blocked := []string{
		"session-state/88888888-8888-4888-8888-888888888888/plan.md",
		"session-state/88888888-8888-4888-8888-888888888888/notes.txt",
		"session-state/88888888-8888-4888-8888-888888888888/events.jsonl",
		"mcp-secrets/note.txt",
		"mcp-oauth-config/github.md",
		"logs/session.md",
		"config.json",
		"README.md",
		"SESSION-STATE/88888888-8888-4888-8888-888888888888/plan.md", // APFS is case-insensitive
	}
	for rel in blocked {
		p := fmt.tprintf("%s/%s", cp_home, rel)
		testing.expectf(t, memory_is_credential_path_pure(p, job), "%s must be refused to the notes walk", rel)
		// Lowercased too (job dirs are lowercased for APFS parity).
		testing.expectf(t, memory_is_credential_path_pure(strings.to_lower(p, context.temp_allocator), job), "%s (lowercase) must be refused", rel)
	}
	allowed := []string{
		"copilot-instructions.md",
		"skills/a/SKILL.md",
		"instructions/style.md",
	}
	for rel in allowed {
		p := fmt.tprintf("%s/%s", cp_home, rel)
		testing.expectf(t, !memory_is_credential_path_pure(p, job), "%s is Copilot user config, allowed", rel)
	}
}

@(test)
copilot_memory_parser_tolerates_malformed_and_oversized_lines :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root := cpm_dir("parse")
	defer os.remove_all(root)
	ss := fmt.tprintf("%s/session-state", root)
	sdir := fmt.tprintf("%s/55555555-5555-4555-8555-555555555555", ss)
	os.make_directory_all(sdir)

	// An oversized line (beyond the per-line cap) between two good turns, a line of NULs, deep
	// nesting, wrong-typed fields and a file that ends mid-line.
	big := strings.repeat("A", 70 * 1024, context.temp_allocator)
	deep := strings.concatenate({strings.repeat(`{"a":`, 200, context.temp_allocator), "1", strings.repeat("}", 200, context.temp_allocator)}, context.temp_allocator)
	body := strings.concatenate({
		cpm_event("user.message", "2026-12-02T09:00:00.000Z", `{"content":"first copilot_parse_turn_one"}`),
		cpm_event("user.message", "2026-12-02T09:00:01.000Z", strings.concatenate({`{"content":"`, big, `"}`}, context.temp_allocator)),
		"\x00\x00\x00\n",
		deep, "\n",
		`{"type":42,"data":{"content":"x"}}`, "\n",
		cpm_event("tool.execution_complete", "2026-12-02T09:00:02.000Z", `{"toolCallId":7,"success":"nope","result":[1,2]}`),
		cpm_event("tool.execution_start", "2026-12-02T09:00:02.500Z", `{"toolCallId":"z","toolName":{"x":1},"arguments":"not an object"}`),
		cpm_event("skill.invoked", "2026-12-02T09:00:02.700Z", `{"name":["not","a","string"]}`),
		cpm_event("assistant.message", "2026-12-02T09:00:03.000Z", `{"content":"second copilot_parse_turn_two"}`),
		`{"type":"assistant.message","data":{"content":"cut off copilot_parse_cut`,
	}, context.temp_allocator)
	path := fmt.tprintf("%s/events.jsonl", sdir)
	testing.expect(t, cpm_write(path, body))

	src := Memory_Source{path = path, root_real = ss, kind = "transcript", harness = "copilot", mtime_ns = 1}
	chunks, title, proj, _, stats, ok := memory_chunk_copilot_transcript(src, context.temp_allocator)
	testing.expect(t, ok, "a malformed file still reads")
	testing.expect_value(t, title, "first copilot_parse_turn_one")
	testing.expect_value(t, proj, "")
	testing.expect_value(t, stats.harness, "copilot")
	testing.expect_value(t, stats.turn_count, 2)
	joined := strings.builder_make(context.temp_allocator)
	for ch in chunks do strings.write_string(&joined, ch.body)
	js := strings.to_string(joined)
	testing.expect(t, strings.contains(js, "copilot_parse_turn_one"), js)
	testing.expect(t, strings.contains(js, "copilot_parse_turn_two"), js)
	testing.expect(t, !strings.contains(js, "copilot_parse_cut"), "a truncated last line is skipped")

	// A file with nothing usable reads cleanly with no chunks; a missing file fails the read.
	junk := fmt.tprintf("%s/66666666-6666-4666-8666-666666666666/events.jsonl", ss)
	testing.expect(t, cpm_write(junk, "garbage\n{\n[]\n"))
	c2, t2, _, _, _, ok2 := memory_chunk_copilot_transcript(Memory_Source{path = junk, root_real = ss, kind = "transcript", harness = "copilot"}, context.temp_allocator)
	testing.expect(t, ok2, "junk-only file reads")
	testing.expect_value(t, len(c2), 0)
	testing.expect_value(t, t2, "Copilot session")
	_, _, _, _, _, ok3 := memory_chunk_copilot_transcript(Memory_Source{path = fmt.tprintf("%s/missing/events.jsonl", ss), root_real = ss, kind = "transcript", harness = "copilot"}, context.temp_allocator)
	testing.expect(t, !ok3, "a missing file does not read")

	// workspace.yaml cwd: quoted values work; a relative cwd or a symlinked workspace.yaml is ignored.
	wdir := fmt.tprintf("%s/77777777-7777-4777-8777-777777777777", ss)
	wpath := fmt.tprintf("%s/events.jsonl", wdir)
	testing.expect(t, cpm_write(wpath, cpm_event("user.message", "2026-12-02T10:00:00.000Z", `{"content":"ws turn"}`)))
	testing.expect(t, cpm_write(fmt.tprintf("%s/workspace.yaml", wdir), fmt.tprintf("id: x\ncwd: \"%s\"\n", root)))
	_, _, p1, _, _, _ := memory_chunk_copilot_transcript(Memory_Source{path = wpath, root_real = ss, kind = "transcript", harness = "copilot"}, context.temp_allocator)
	testing.expect_value(t, p1, root)
	testing.expect(t, cpm_write(fmt.tprintf("%s/workspace.yaml", wdir), "cwd: relative/dir\n"))
	_, _, p2, _, _, _ := memory_chunk_copilot_transcript(Memory_Source{path = wpath, root_real = ss, kind = "transcript", harness = "copilot"}, context.temp_allocator)
	testing.expect_value(t, p2, "")
	os.remove(fmt.tprintf("%s/workspace.yaml", wdir))
	testing.expect(t, cpm_write(fmt.tprintf("%s/outside.yaml", root), fmt.tprintf("cwd: %s\n", root)))
	testing.expect(t, os.symlink(fmt.tprintf("%s/outside.yaml", root), fmt.tprintf("%s/workspace.yaml", wdir)) == nil)
	_, _, p3, _, _, _ := memory_chunk_copilot_transcript(Memory_Source{path = wpath, root_real = ss, kind = "transcript", harness = "copilot"}, context.temp_allocator)
	testing.expect_value(t, p3, "")
}

@(test)
copilot_memory_skill_invoked_attribution_dedup :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root := cpm_dir("skills")
	defer os.remove_all(root)
	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	ss := fmt.tprintf("%s/copilot/session-state", root)
	native := fmt.tprintf("%s/copilot/skills/cp-never-used/SKILL.md", root)
	for d in ([]string{ddir, notes, ss}) do os.make_directory_all(d)
	testing.expect(t, cpm_write(native, "---\nname: cp-never-used\ndescription: native\n---\nnative\n"))

	// Mirrors sk_env_begin/sk_env_end: every data dir lives inside root, the memory sync worker
	// a Skill_Write kicks is joined and the ledger store dropped BEFORE root is removed (this
	// defer runs before the os.remove_all above), and the real user data dir is never touched.
	prev_state := state
	prev_home := home_root
	prev_cooldown := memory_sync_cooldown
	saved := make([dynamic]Cpm_Env, runtime.heap_allocator())
	cpm_env_set(&saved, "DECKHAND_DATA_DIR", ddir)
	cpm_env_set(&saved, "CLAUDE_CONFIG_DIR", fmt.tprintf("%s/claude", root))
	cpm_env_set(&saved, "PI_CODING_AGENT_DIR", fmt.tprintf("%s/pi-agent", root))
	cpm_env_set(&saved, "CODEX_HOME", fmt.tprintf("%s/codex-home", root))
	// Not <root>/copilot: the direct parser calls below read its session-state without the
	// indexer's credential snapshot, which copilot_credential would (rightly) refuse.
	cpm_env_set(&saved, "COPILOT_HOME", fmt.tprintf("%s/copilot-home", root))
	memory_sync_cooldown = 0
	memory_sync_reset()
	ledger_reset(ddir)
	skills_snapshot_reset_for_test()
	defer {
		memory_sync_reset()
		ledger_reset()
		memory_sync_cooldown = prev_cooldown
		cpm_env_restore(&saved)
		state = prev_state
		home_root = prev_home
		skills_snapshot_reset_for_test()
	}
	home_root = ddir
	state = {}
	state.settings.home_dir = notes
	state.settings.atlas_learns = true
	state.settings.learning_paused = false
	state.settings.dial_atlas_skills = .Balanced

	skill_body := "1. Run `./build.sh test` and verify exit 0.\n2. Run `git status` and check clean tree.\n\n## Error Recovery\n- Build failure: inspect compiler output and fix errors.\n"
	rsw := run_command(Skill_Write{op = "add", name = "cp-deploy-check", description = "Verify deploy", body = skill_body}, Caller{kind = .Control})
	testing.expectf(t, rsw.ok, "add cp-deploy-check: %s", rsw.error)
	rsw2 := run_command(Skill_Write{op = "add", name = "cp-never-used", description = "Never used", body = skill_body}, Caller{kind = .Control})
	testing.expectf(t, rsw2.ok, "add cp-never-used: %s", rsw2.error)
	managed_md := fmt.tprintf("%s/skills/cp-deploy-check/SKILL.md", notes)

	lookup :: proc(name: string) -> int {
		recs, _ := skills_list_records(context.temp_allocator)
		for rec in recs do if rec.meta.name == name do return rec.meta.usage_count
		return -1
	}

	write_session :: proc(ss, sid, body: string) -> Memory_Source {
		p := fmt.tprintf("%s/%s/events.jsonl", ss, sid)
		cpm_write(p, body)
		return Memory_Source{path = p, root_real = ss, kind = "transcript", harness = "copilot"}
	}

	sid1 :: "aaaaaaaa-0000-4000-8000-000000000001"
	src1 := write_session(ss, sid1, strings.concatenate({
		cpm_event("session.start", "2026-12-02T10:00:00.000Z", `{"sessionId":"aaaaaaaa-0000-4000-8000-000000000001"}`),
		// The managed skill, twice in one session: one use.
		cpm_event("skill.invoked", "2026-12-02T10:00:01.000Z", strings.concatenate({`{"name":"cp-deploy-check","path":`, cpm_q(managed_md), `,"content":"..."}`}, context.temp_allocator)),
		cpm_event("skill.invoked", "2026-12-02T10:00:02.000Z", strings.concatenate({`{"name":"cp-deploy-check","path":`, cpm_q(managed_md), `}`}, context.temp_allocator)),
		// A native Copilot skill sharing the name of a managed one: never counted.
		cpm_event("skill.invoked", "2026-12-02T10:00:03.000Z", strings.concatenate({`{"name":"cp-never-used","path":`, cpm_q(native), `}`}, context.temp_allocator)),
		// A traversal out of the managed folder: never counted.
		cpm_event("skill.invoked", "2026-12-02T10:00:04.000Z", strings.concatenate({`{"name":"cp-never-used","path":`, cpm_q(fmt.tprintf("%s/skills/../../copilot/skills/cp-never-used/SKILL.md", notes)), `}`}, context.temp_allocator)),
		// Unknown or invalid names: never counted.
		cpm_event("skill.invoked", "2026-12-02T10:00:05.000Z", `{"name":"phantom-copilot-skill","path":"/nope/phantom-copilot-skill/SKILL.md"}`),
		cpm_event("skill.invoked", "2026-12-02T10:00:06.000Z", `{"name":"../../etc/passwd","path":"/etc/passwd"}`),
	}, context.temp_allocator))

	for _ in 0 ..< 3 { 	// re-indexing the same session never double-counts
		_, _, _, _, _, ok := memory_chunk_copilot_transcript(src1, context.temp_allocator)
		testing.expect(t, ok, "parse copilot skill session")
	}
	testing.expect_value(t, lookup("cp-deploy-check"), 1)
	testing.expect_value(t, lookup("cp-never-used"), 0)

	// A second session counts again.
	src2 := write_session(ss, "aaaaaaaa-0000-4000-8000-000000000002", strings.concatenate({
		cpm_event("session.start", "2026-12-02T11:00:00.000Z", `{"sessionId":"aaaaaaaa-0000-4000-8000-000000000002"}`),
		cpm_event("skill.invoked", "2026-12-02T11:00:01.000Z", strings.concatenate({`{"name":"cp-deploy-check","path":`, cpm_q(managed_md), `}`}, context.temp_allocator)),
	}, context.temp_allocator))
	_, _, _, _, _, ok2 := memory_chunk_copilot_transcript(src2, context.temp_allocator)
	testing.expect(t, ok2)
	testing.expect_value(t, lookup("cp-deploy-check"), 2)

	raw_log, lerr := os.read_entire_file(skills_usage_log_path(context.temp_allocator), context.temp_allocator)
	testing.expectf(t, lerr == nil, "read skill-usage.jsonl: %v", lerr)
	log_s := string(raw_log)
	testing.expect(t, strings.contains(log_s, `"harness":"copilot"`), log_s)
	testing.expect(t, !strings.contains(log_s, `"harness":"codex"`), log_s)
	testing.expect(t, !strings.contains(log_s, "cp-never-used"), log_s)
	testing.expect(t, !strings.contains(log_s, "phantom-copilot-skill"), log_s)

	// Copilot seen keys are prefixed so they never collide with a Codex session of the same id.
	seen, serr := os.read_entire_file(fmt.tprintf("%s/codex-skill-seen.txt", skills_metrics_dir(context.temp_allocator)), context.temp_allocator)
	testing.expect(t, serr == nil, "seen table written")
	testing.expect(t, strings.contains(string(seen), "copilot:aaaaaaaa-0000-4000-8000-000000000001\tcp-deploy-check"), string(seen))

	// Atlas learning off: nothing is recorded.
	state.settings.atlas_learns = false
	src3 := write_session(ss, "aaaaaaaa-0000-4000-8000-000000000003", cpm_event("skill.invoked", "2026-12-02T12:00:00.000Z", strings.concatenate({`{"name":"cp-deploy-check","path":`, cpm_q(managed_md), `}`}, context.temp_allocator)))
	_, _, _, _, _, ok3 := memory_chunk_copilot_transcript(src3, context.temp_allocator)
	testing.expect(t, ok3)
	state.settings.atlas_learns = true
	testing.expect_value(t, lookup("cp-deploy-check"), 2)

	// skill.invoked path validation fails closed. cp-never-used is managed but must stay at 0:
	//   - path missing, empty, null or not a string;
	//   - a path under the managed skills folder that is a symlink escaping it;
	//   - a managed SKILL.md path whose slug does not match the invoked name;
	//   - a managed path that is not <slug>/SKILL.md (an asset beside it, a nested folder).
	never_md := fmt.tprintf("%s/skills/cp-never-used/SKILL.md", notes)
	// A harness-skills export of cp-never-used whose SKILL.md is a symlink to the native skill,
	// and a whole exported skill folder symlinked to the native one: the raw paths look managed,
	// the real paths are not.
	exp_root := skills_harness_export_root(context.temp_allocator)
	testing.expect(t, strings.has_prefix(exp_root, root), exp_root)
	esc_file_dir := fmt.tprintf("%s/copilot-x/cp-never-used", exp_root)
	os.make_directory_all(esc_file_dir)
	testing.expect(t, os.symlink(native, fmt.tprintf("%s/SKILL.md", esc_file_dir)) == nil)
	os.make_directory_all(fmt.tprintf("%s/copilot-y", exp_root))
	esc_link := fmt.tprintf("%s/copilot-y/cp-never-used", exp_root)
	testing.expect(t, os.symlink(fmt.tprintf("%s/copilot/skills/cp-never-used", root), esc_link) == nil)
	// <notes>/skills/ext is a symlink to the native skill folder, so ext/.. is the native skills
	// folder on disk even though the path lexically collapses to the managed SKILL.md.
	dotdot_link := fmt.tprintf("%s/skills/ext", notes)
	testing.expect(t, os.symlink(fmt.tprintf("%s/copilot/skills/cp-never-used", root), dotdot_link) == nil)
	defer os.remove(dotdot_link)
	// "~/" paths resolve against HOME (here root), never the working directory.
	cpm_env_set(&saved, "HOME", root)
	home_esc := fmt.tprintf("~/%s/SKILL.md", esc_link[len(root) + 1:])
	bad_events := []string{
		strings.concatenate({`{"name":"cp-never-used","path":`, cpm_q(fmt.tprintf("%s/skills/ext/../cp-never-used/SKILL.md", notes)), `}`}, context.temp_allocator),
		strings.concatenate({`{"name":"cp-never-used","path":`, cpm_q(home_esc), `}`}, context.temp_allocator),
		`{"name":"cp-never-used"}`,
		`{"name":"cp-never-used","path":""}`,
		`{"name":"cp-never-used","path":null}`,
		`{"name":"cp-never-used","path":42}`,
		`{"name":"cp-never-used","path":{"p":"x"}}`,
		strings.concatenate({`{"name":"cp-never-used","path":`, cpm_q(fmt.tprintf("%s/SKILL.md", esc_link)), `}`}, context.temp_allocator),
		strings.concatenate({`{"name":"cp-never-used","path":`, cpm_q(fmt.tprintf("%s/SKILL.md", esc_file_dir)), `}`}, context.temp_allocator),
		strings.concatenate({`{"name":"cp-never-used","path":`, cpm_q(managed_md), `}`}, context.temp_allocator),
		strings.concatenate({`{"name":"cp-never-used","path":`, cpm_q(fmt.tprintf("%s/skills/cp-never-used/assets/SKILL.md", notes)), `}`}, context.temp_allocator),
		strings.concatenate({`{"name":"cp-never-used","path":`, cpm_q(fmt.tprintf("%s/skills/cp-never-used/README.md", notes)), `}`}, context.temp_allocator),
	}
	for ev, i in bad_events {
		sid := fmt.tprintf("bbbbbbbb-0000-4000-8000-%012d", i)
		src := write_session(ss, sid, strings.concatenate({
			cpm_event("session.start", "2026-12-02T13:00:00.000Z", strings.concatenate({`{"sessionId":"`, sid, `"}`}, context.temp_allocator)),
			cpm_event("skill.invoked", "2026-12-02T13:00:01.000Z", ev),
		}, context.temp_allocator))
		_, _, _, _, _, okb := memory_chunk_copilot_transcript(src, context.temp_allocator)
		testing.expect(t, okb)
		testing.expectf(t, lookup("cp-never-used") == 0, "skill.invoked %s must not count", ev)
	}
	testing.expect_value(t, lookup("cp-deploy-check"), 2)

	// A "~/" path to the real managed SKILL.md counts.
	sid_home :: "bbbbbbbb-0000-4000-8000-888888888888"
	src_home := write_session(ss, sid_home, strings.concatenate({
		cpm_event("session.start", "2026-12-02T14:00:00.000Z", `{"sessionId":"bbbbbbbb-0000-4000-8000-888888888888"}`),
		cpm_event("skill.invoked", "2026-12-02T14:00:01.000Z", `{"name":"cp-never-used","path":"~/notes/skills/cp-never-used/SKILL.md"}`),
	}, context.temp_allocator))
	_, _, _, _, _, okh := memory_chunk_copilot_transcript(src_home, context.temp_allocator)
	testing.expect(t, okh)
	testing.expect_value(t, lookup("cp-never-used"), 1)

	// Control: the same managed skill's own SKILL.md path counts.
	sid_ok :: "bbbbbbbb-0000-4000-8000-999999999999"
	src_ok := write_session(ss, sid_ok, strings.concatenate({
		cpm_event("session.start", "2026-12-02T14:00:00.000Z", `{"sessionId":"bbbbbbbb-0000-4000-8000-999999999999"}`),
		cpm_event("skill.invoked", "2026-12-02T14:00:01.000Z", strings.concatenate({`{"name":"cp-never-used","path":`, cpm_q(never_md), `}`}, context.temp_allocator)),
	}, context.temp_allocator))
	_, _, _, _, _, okc := memory_chunk_copilot_transcript(src_ok, context.temp_allocator)
	testing.expect(t, okc)
	testing.expect_value(t, lookup("cp-never-used"), 2)

	// Project-scoped Copilot plugin export (<harness-skills>/copilot-projects/<hash>/skills/<slug>/SKILL.md) counts.
	proj_exp_md := fmt.tprintf("%s/copilot-projects/deadbeef0123/skills/cp-never-used/SKILL.md", exp_root)
	cpm_write(proj_exp_md, "# Exported project skill\n")
	sid_proj :: "bbbbbbbb-0000-4000-8000-aaaaaaaaaaaa"
	src_proj := write_session(ss, sid_proj, strings.concatenate({
		cpm_event("session.start", "2026-12-02T15:00:00.000Z", `{"sessionId":"bbbbbbbb-0000-4000-8000-aaaaaaaaaaaa"}`),
		cpm_event("skill.invoked", "2026-12-02T15:00:01.000Z", strings.concatenate({`{"name":"cp-never-used","path":`, cpm_q(proj_exp_md), `}`}, context.temp_allocator)),
	}, context.temp_allocator))
	_, _, _, _, _, okp := memory_chunk_copilot_transcript(src_proj, context.temp_allocator)
	testing.expect(t, okp)
	testing.expect_value(t, lookup("cp-never-used"), 3)
}

// memory_loaded recent_sessions: a Copilot claude_history record (id = the session-state <uuid>)
// gets the sess_... handle of its indexed <COPILOT_HOME>/session-state/<uuid>/events.jsonl, for
// local and non-local callers alike (the transcript base name is always events.jsonl).
@(test)
copilot_memory_loaded_recent_session_handle :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root := cpm_dir("loaded")
	defer os.remove_all(root)

	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	cp_home := fmt.tprintf("%s/copilot-home", root)
	proj := fmt.tprintf("%s/proj", root)
	for d in ([]string{ddir, notes, cp_home, proj}) do os.make_directory_all(d)

	old_state := state
	old_cooldown := memory_sync_cooldown
	memory_sync_cooldown = 0
	memory_sync_reset()
	saved := make([dynamic]Cpm_Env, runtime.heap_allocator())
	cpm_env_set(&saved, "DECKHAND_DATA_DIR", ddir)
	cpm_env_set(&saved, "CLAUDE_CONFIG_DIR", fmt.tprintf("%s/claude", root))
	cpm_env_set(&saved, "PI_CODING_AGENT_DIR", fmt.tprintf("%s/pi-agent", root))
	cpm_env_set(&saved, "CODEX_HOME", fmt.tprintf("%s/codex-home", root))
	cpm_env_set(&saved, "COPILOT_HOME", cp_home)
	ledger_reset(ddir)
	defer {
		memory_sync_reset()
		ledger_reset()
		memory_sync_cooldown = old_cooldown
		cpm_env_restore(&saved)
		state = old_state
		claude_accounts_gen += 1
	}

	sid :: "55555555-5555-4555-8555-555555555555"
	state = State{}
	state.settings.home_dir = notes
	state.settings.atlas_learns = true
	append(&state.projects, Project{id = 10, cwd = proj, name = "Proj", label = "Proj"})
	sess := Open_Session{id = 100, project_id = 10, cwd = proj}
	append(&sess.tabs, Tab{id = 401, title = "Copilot", kind = Claude_Tab{harness = .Copilot}})
	append(&state.open_sessions, sess)
	append(&state.claude_history, Claude_Record{id = sid, harness = .Copilot, project = proj, cwd = proj, title = "Copilot recent work", used = 1796000000})
	claude_accounts_gen += 1
	defer {
		for &osess in state.open_sessions do delete(osess.tabs)
		delete(state.open_sessions)
		delete(state.projects)
		delete(state.claude_history)
	}

	ev := fmt.tprintf("%s/session-state/%s/events.jsonl", cp_home, sid)
	testing.expect(t, cpm_write(ev, strings.concatenate({
		cpm_event("session.start", "2026-12-02T10:00:00.000Z", strings.concatenate({`{"sessionId":"`, sid, `","context":{"cwd":`, cpm_q(proj), `}}`}, context.temp_allocator)),
		cpm_event("user.message", "2026-12-02T10:00:01.000Z", `{"content":"Copilot recent work"}`),
	}, context.temp_allocator)))
	rb := run_command(Memory_Rebuild{full = true}, Caller{kind = .UI})
	testing.expectf(t, rb.ok, "rebuild failed: %s", rb.error)
	handle := memory_session_id(ev)
	testing.expect(t, strings.has_prefix(handle, "sess_"), handle)

	callers := []Caller{{kind = .UI}, {kind = .Control}, {kind = .Panel, tab_id = 401}}
	for c in callers {
		r := run_command(Memory_Loaded{}, c)
		testing.expectf(t, r.ok, "memory_loaded (%v) failed: %s", c.kind, r.error)
		o, ok := cpm_parse(t, r.data)
		if !ok do continue
		found := false
		for sv in o["recent_sessions"].(json.Array) {
			so := sv.(json.Object)
			if string(so["id"].(json.String)) != sid do continue
			found = true
			testing.expect_value(t, string(so["harness"].(json.String)), "copilot")
			got, _ := so["session_id"].(json.String)
			testing.expectf(t, string(got) == handle, "%v: copilot recent session handle = %q, want %q (%s)", c.kind, string(got), handle, r.data)
		}
		testing.expectf(t, found, "%v: copilot recent session missing: %s", c.kind, r.data)
	}
}
