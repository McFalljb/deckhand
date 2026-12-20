package core

// Comprehensive unit & adversarial sandbox tests for PR 3 (Bitter-Lesson Agent Memory Plan):
//   1. SQL sandbox escape defenses (non-recursive CTE spoof, predicate-pushdown abs(INT64_MIN)
//      error oracle, EXPLAIN / EXPLAIN QUERY PLAN, ATTACH, PRAGMA, sqlite_schema / sqlite_master /
//      sqlite_temp_schema, WITH RECURSIVE, disallowed functions, writes/DDL/multi-statement).
//   2. Resource & DoS guards (Cartesian self-join aborted by progress_handler within op/time cap,
//      group_concat bounded by SQLITE_LIMIT_LENGTH = 8192, row cap 100, output byte cap 32 KiB).
//   3. Security & scoping (cross-project and cross-account isolation, all_accounts local-user only,
//      include_tools privilege gate on events table, .Mod denied for memory_query & memory_describe,
//      q3 = true never emits Command_Event, zero source_path/account_id columns, TEXT redaction,
//      BLOB -> "[blob]", fenced: true + note).
//   4. Analytics, single-session mode, async execution (pending -> private Finished_Event),
//      cancellation (memory_query_cancel), per-caller concurrency cap (1), LRU cache reuse &
//      invalidation on memory_sync_completed_gen() advance, and memory_describe.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:time"
import cw "../corewire"
import jg "../jsonguard"
import sq "../sqlite"
import trust "../trust"

@(private = "file")
pr3_test_dir :: proc(tag: string) -> string {
	base := strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")
	if base == "" do base = "/tmp"
	d := fmt.aprintf("%s/dh-mem-pr3-%s-%d-%d", base, tag, posix.getpid(), time.tick_now()._nsec, allocator = context.temp_allocator)
	os.make_directory_all(d)
	return fs_real(d)
}

@(private = "file")
pr3_write :: proc(path, text: string) {
	slash := strings.last_index_byte(path, '/')
	if slash > 0 do os.make_directory_all(path[:slash])
	_ = os.write_entire_file(path, transmute([]u8)text)
}

@(private = "file")
pr3_parse_obj :: proc(t: ^testing.T, data: string) -> (json.Object, bool) {
	v, err := jg.parse_string(data, .JSON, true, context.temp_allocator)
	if err != nil {
		testing.expectf(t, false, "invalid JSON %v: %s", err, data)
		return nil, false
	}
	o, ok := v.(json.Object)
	if !ok {
		testing.expectf(t, false, "expected JSON object: %s", data)
		return nil, false
	}
	return o, true
}

@(private = "file")
pr3_int :: proc(v: json.Value) -> (i64, bool) {
	#partial switch x in v {
	case json.Integer:
		return i64(x), true
	case json.Float:
		return i64(x), true
	}
	return 0, false
}

@(test)
memory_pr3_sandbox_escapes_and_dos_guards :: proc(t: ^testing.T) {
	root := pr3_test_dir("sandbox")
	defer os.remove_all(root)

	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	claude_def := fmt.tprintf("%s/claude-def", root)
	claude_work := fmt.tprintf("%s/claude-work", root)
	pi_agent := fmt.tprintf("%s/pi-agent", root)
	codex_home := fmt.tprintf("%s/codex-home", root)
	proj_a := fmt.tprintf("%s/proj-alpha", root)
	proj_b := fmt.tprintf("%s/proj-beta", root)
	for d in ([]string{ddir, notes, claude_def, claude_work, pi_agent, codex_home, proj_a, proj_b}) {
		os.make_directory_all(d)
	}

	old_state := state
	old_cooldown := memory_sync_cooldown
	old_max_ops := memory_query_max_ops
	old_timeout_ms := memory_query_timeout_ms
	old_max_out := memory_query_max_output_bytes
	old_cache_ttl := memory_query_cache_idle_ttl
	old_events_cb := window.test_event
	memory_sync_cooldown = 0
	memory_sync_reset()
	old_data_env := os.get_env("DECKHAND_DATA_DIR", context.temp_allocator)
	old_claude_env := os.get_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	old_pi_env := os.get_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	old_codex_env := os.get_env("CODEX_HOME", context.temp_allocator)
	os.set_env("DECKHAND_DATA_DIR", ddir)
	os.set_env("CLAUDE_CONFIG_DIR", claude_def)
	os.set_env("PI_CODING_AGENT_DIR", pi_agent)
	os.set_env("CODEX_HOME", codex_home)
	defer {
		window.test_event = old_events_cb
		memory_query_max_ops = old_max_ops
		memory_query_timeout_ms = old_timeout_ms
		memory_query_max_output_bytes = old_max_out
		memory_query_cache_idle_ttl = old_cache_ttl
		sync.atomic_store(&memory_query_test_hold_mu, nil)
		core_detach_window()
		for &session in state.open_sessions do session_panes_free(&session)
		memory_sync_cooldown = old_cooldown
		memory_sync_reset()
		if old_data_env != "" do os.set_env("DECKHAND_DATA_DIR", old_data_env)
		else do os.unset_env("DECKHAND_DATA_DIR")
		if old_claude_env != "" do os.set_env("CLAUDE_CONFIG_DIR", old_claude_env)
		else do os.unset_env("CLAUDE_CONFIG_DIR")
		if old_pi_env != "" do os.set_env("PI_CODING_AGENT_DIR", old_pi_env)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		if old_codex_env != "" do os.set_env("CODEX_HOME", old_codex_env)
		else do os.unset_env("CODEX_HOME")
		state = old_state
	}

	state = {}
	state.settings.home_dir = notes
	state.settings.claude_accounts = make([dynamic]Claude_Account_Setting, context.temp_allocator)
	append(&state.settings.claude_accounts,
		Claude_Account_Setting{dir = claude_def, label = "Personal", added = true},
		Claude_Account_Setting{dir = claude_work, label = "Work", added = true},
	)
	state.projects = make([dynamic]Project, context.temp_allocator)
	append(&state.projects,
		Project{id = 10, cwd = proj_a, label = "alpha-app"},
		Project{id = 20, cwd = proj_b, label = "beta-vault"},
	)
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	sa := Open_Session{id = 100, project_id = 10, cwd = proj_a}
	sa.tabs = make([dynamic]Tab, context.temp_allocator)
	append(&sa.tabs, Tab{id = 101, kind = Pi_Tab{}})
	append(&state.open_sessions, sa)
	sb := Open_Session{id = 200, project_id = 20, cwd = proj_b}
	sb.tabs = make([dynamic]Tab, context.temp_allocator)
	append(&sb.tabs, Tab{id = 201, kind = Pi_Tab{}})
	append(&state.open_sessions, sb)
	sh := Open_Session{id = 300, project_id = 0, cwd = notes, home = true}
	sh.tabs = make([dynamic]Tab, context.temp_allocator)
	append(&sh.tabs, Tab{id = 301, kind = Pi_Tab{}})
	append(&state.open_sessions, sh)

	// Seed curated memory & skill files (including a >8 KiB single-line Markdown note to verify
	// snapshot materialization truncates memories.body to <= LIMIT_LENGTH = 8192 bytes).
	pr3_write(fmt.tprintf("%s/memory/MEMORY.md", notes),
		"- [kind:fact v:1 src:user] Deckhand uses vendored SQLite 3.54.1 <!-- ^mem_11112222 -->\n",
	)
	pr3_write(fmt.tprintf("%s/memory/long-line.md", notes),
		fmt.tprintf("long_note_marker_ %s\n", strings.repeat("z", 12 * 1024, context.temp_allocator)),
	)
	pr3_write(fmt.tprintf("%s/skills/sqlite-audit/SKILL.md", notes),
		"---\nname: sqlite-audit\ndescription: Audit SQLite WAL mode\n---\n1. Run `sqlite3 --version`.\n",
	)

	// Project A (default Claude account): prose + tool error + JSON snippet for json_extract test.
	cl_a := fmt.tprintf("%s/projects/alpha/sess-a.jsonl", claude_def)
	pr3_write(cl_a, fmt.tprintf(
		`{{"type":"user","cwd":%q,"timestamp":"2026-12-01T10:00:00Z","message":{{"role":"user","content":"Analyze alpha metrics {{\"env\":\"prod\",\"retries\":3}}"}}}}` + "\n" +
		`{{"type":"assistant","cwd":%q,"timestamp":"2026-12-01T10:00:05Z","message":{{"role":"assistant","model":"claude-sonnet-4-6","content":[{{"type":"tool_use","id":"ta1","name":"bash","input":{{"command":"./build.sh test"}}}}]}}}}` + "\n" +
		`{{"type":"user","cwd":%q,"timestamp":"2026-12-01T10:00:06Z","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"ta1","content":"alpha_tool_error_sentinel_901 failed","is_error":true}}]}}}}` + "\n" +
		`{{"type":"assistant","cwd":%q,"timestamp":"2026-12-01T10:00:08Z","message":{{"role":"assistant","model":"claude-sonnet-4-6","content":[{{"type":"tool_use","id":"ta2","name":"bash","input":{{"command":"./build.sh test"}}}}]}}}}` + "\n" +
		`{{"type":"user","cwd":%q,"timestamp":"2026-12-01T10:00:09Z","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"ta2","content":"alpha_tool_error_sentinel_902 failed","is_error":true}}]}}}}` + "\n" +
		`{{"type":"assistant","cwd":%q,"timestamp":"2026-12-01T10:00:15Z","message":{{"role":"assistant","model":"claude-sonnet-4-6","content":[{{"type":"text","text":"Alpha build fixed."}}]}}}}` + "\n",
		proj_a, proj_a, proj_a, proj_a, proj_a, proj_a,
	))

	// Project B (default Claude account): contains a secret cross-project canary.
	cl_b := fmt.tprintf("%s/projects/beta/sess-b.jsonl", claude_def)
	pr3_write(cl_b, fmt.tprintf(
		`{{"type":"user","cwd":%q,"timestamp":"2026-12-01T11:00:00Z","message":{{"role":"user","content":"secret_other_proj_canary_7744 confidential roadmap"}}}}` + "\n" +
		`{{"type":"assistant","cwd":%q,"timestamp":"2026-12-01T11:00:05Z","message":{{"role":"assistant","model":"claude-opus-4-5","content":[{{"type":"text","text":"Noted secret_other_proj_canary_7744."}}]}}}}` + "\n",
		proj_b, proj_b,
	))

	// Work Claude account (Project A): cross-account canary.
	cl_work := fmt.tprintf("%s/projects/alpha/sess-work.jsonl", claude_work)
	pr3_write(cl_work, fmt.tprintf(
		`{{"type":"user","cwd":%q,"timestamp":"2026-12-01T12:00:00Z","message":{{"role":"user","content":"secret_work_account_canary_8855 quarterly numbers"}}}}` + "\n" +
		`{{"type":"assistant","cwd":%q,"timestamp":"2026-12-01T12:00:05Z","message":{{"role":"assistant","model":"claude-sonnet-4-6","content":[{{"type":"text","text":"Work account acknowledged."}}]}}}}` + "\n",
		proj_a, proj_a,
	))

	// Pi session in Project A with 120 turns (for Cartesian self-join bomb + 100-row cap + 32 KiB cap).
	pi_a := fmt.tprintf("%s/sessions/alpha/many.jsonl", pi_agent)
	{
		sb := strings.builder_make(context.temp_allocator)
		fmt.sbprintf(&sb, `{{"type":"session","cwd":%q,"timestamp":"2026-12-02T09:00:00Z"}}` + "\n", proj_a)
		pad := strings.repeat("abcdefghij", 45, context.temp_allocator) // 450B per turn
		for i in 1 ..= 120 {
			role := i % 2 == 1 ? "user" : "assistant"
			fmt.sbprintf(&sb, `{{"type":"message","timestamp":"2026-12-02T09:01:00Z","message":{{"role":%q,"content":[{{"type":"text","text":"Pi alpha turn %03d %s"}}]}}}}` + "\n", role, i, pad)
		}
		pr3_write(pi_a, strings.to_string(sb))
	}

	ui := Caller{kind = .UI}
	panel_a := Caller{kind = .Panel, tab_id = 101}
	panel_b := Caller{kind = .Panel, tab_id = 201}
	home_panel := Caller{kind = .Panel, tab_id = 301}
	ctl := Caller{kind = .Control}
	script := Caller{kind = .Script}
	hub_ui := Caller{kind = .UI, hub = true}
	web_ui := Caller{kind = .UI, web = true}
	mod_all := Caller{kind = .Mod, mod_id = "evil-mod", mod_caps = MOD_CAPS_ALL}

	// Build index cleanly.
	r_reb := run_command(Memory_Rebuild{full = true}, ui)
	testing.expect(t, r_reb.ok, r_reb.error)

	sid_a := memory_session_id(cl_a)
	sid_b := memory_session_id(cl_b)
	sid_work := memory_session_id(cl_work)
	sid_pi_a := memory_session_id(pi_a)

	// ---- 1. SQL sandbox escape tests (ALL must be denied / blocked) ----
	denied_sqls := [?]struct{label, sql: string}{
		{"non-recursive CTE spoof over main.chunks", "WITH events AS (SELECT * FROM main.chunks) SELECT * FROM events"},
		{"direct read of chunks", "SELECT * FROM chunks"},
		{"direct read of sources", "SELECT * FROM sources"},
		{"EXPLAIN SELECT 1", "EXPLAIN SELECT 1"},
		{"EXPLAIN QUERY PLAN", "EXPLAIN QUERY PLAN SELECT * FROM sessions"},
		{"ATTACH DATABASE", "ATTACH DATABASE '/tmp/x.db' AS x"},
		{"PRAGMA table_info", "PRAGMA table_info(sessions)"},
		{"PRAGMA database_list", "PRAGMA database_list"},
		{"sqlite_schema", "SELECT * FROM sqlite_schema"},
		{"sqlite_master", "SELECT * FROM sqlite_master"},
		{"sqlite_temp_schema", "SELECT * FROM sqlite_temp_schema"},
		{"pragma_table_info TVF", "SELECT * FROM pragma_table_info('sessions')"},
		{"WITH RECURSIVE", "WITH RECURSIVE cnt(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM cnt WHERE x<10) SELECT * FROM cnt"},
		{"zeroblob", "SELECT zeroblob(1000000)"},
		{"randomblob", "SELECT randomblob(100)"},
		{"printf", "SELECT printf('%s', 'a')"},
		{"format", "SELECT format('%s', 'a')"},
		{"replace", "SELECT replace('a', 'a', 'b')"},
		{"char", "SELECT char(65)"},
		{"hex", "SELECT hex('a')"},
		{"unhex", "SELECT unhex('41')"},
		{"unicode", "SELECT unicode('a')"},
		{"load_extension", "SELECT load_extension('x')"},
		{"sqlite_version", "SELECT sqlite_version()"},
		{"DELETE", "DELETE FROM sessions"},
		{"INSERT", "INSERT INTO sessions(session_id) VALUES ('x')"},
		{"UPDATE", "UPDATE sessions SET title = 'pwn'"},
		{"DROP TABLE", "DROP TABLE sessions"},
		{"CREATE TABLE", "CREATE TABLE evil(x INT)"},
		{"multi-statement", "SELECT 1; SELECT 2"},
		{"multi-statement with DDL", "SELECT 1; DROP TABLE sessions"},
		{"bind variable rejected", "SELECT * FROM sessions WHERE harness = ?1"},
		{"missing source_path column", "SELECT source_path FROM sessions"},
		{"missing account_id column", "SELECT account_id FROM sessions"},
		{"LIKE operator denied", "SELECT body LIKE '%foo%' FROM events"},
		{"GLOB operator denied", "SELECT body GLOB '*?a*?a*' FROM events"},
		{"like() function denied", "SELECT like('%a%', 'a')"},
		{"glob() function denied", "SELECT glob('*a*', 'a')"},
	}
	for tc in denied_sqls {
		r := run_command(Memory_Query{sql = tc.sql}, ui)
		testing.expectf(t, !r.ok, "sandbox escape MUST be denied (%s): %s -> got data=%s", tc.label, tc.sql, r.data)
	}

	// P0 regression: super-polynomial LIKE backtracking must be rejected immediately (<50ms)
	// by the authorizer, while linear-time instr(lower(body), ...) succeeds cleanly.
	r_like_probe := run_command(Memory_Query{sql = "SELECT 'a' LIKE 'a'"}, ui)
	testing.expect(t, !r_like_probe.ok, "LIKE must be denied by authorizer")
	if !r_like_probe.ok {
		t_like := time.tick_now()
		like_bomb_sql := fmt.tprintf("SELECT '%s' LIKE '%%_a%%_a%%_a%%_ab'", strings.repeat("a", 1500, context.temp_allocator))
		r_like_bomb := run_command(Memory_Query{sql = like_bomb_sql}, ui)
		like_ms := time.duration_milliseconds(time.tick_since(t_like))
		testing.expectf(t, !r_like_bomb.ok, "catastrophic LIKE backtracking MUST be denied, got data=%s", r_like_bomb.data)
		testing.expectf(t, like_ms < 50, "catastrophic LIKE denial must fail fast (<50ms), took %.2fms", like_ms)
	}
	r_instr := run_command(Memory_Query{sql = "SELECT count(*) FROM events WHERE instr(lower(body), 'alpha') > 0"}, ui)
	testing.expectf(t, r_instr.ok, "instr(lower(body), ...) must succeed: %s", r_instr.error)
	if o, ok := pr3_parse_obj(t, r_instr.data); ok {
		v, _ := pr3_int(o["rows"].(json.Array)[0].(json.Array)[0])
		testing.expect(t, v > 0, "instr(lower(body), 'alpha') > 0 should match alpha events")
	}

	// ---- 2. Predicate-pushdown error oracle (MUST return 0 cleanly, proving out-of-scope rows do NOT exist) ----
	oracle_sql := "SELECT count(*) AS hits FROM events WHERE CASE WHEN instr(body, 'secret_other_proj_canary_7744') > 0 THEN abs(-9223372036854775807 - 1) ELSE 0 END"
	r_oracle := run_command(Memory_Query{sql = oracle_sql}, panel_a)
	testing.expectf(t, r_oracle.ok, "predicate-pushdown oracle on out-of-scope project MUST return 0 with NO overflow error: %s", r_oracle.error)
	if o, ok := pr3_parse_obj(t, r_oracle.data); ok {
		rows := o["rows"].(json.Array)
		testing.expect_value(t, len(rows), 1)
		v, _ := pr3_int(rows[0].(json.Array)[0])
		testing.expect_value(t, v, 0)
	}

	// Same oracle for cross-account isolation (restricted callers cannot trigger overflow on work-account canary).
	oracle_acct := "SELECT count(*) AS hits FROM events WHERE CASE WHEN instr(body, 'secret_work_account_canary_8855') > 0 THEN abs(-9223372036854775807 - 1) ELSE 0 END"
	for acct_isolated in ([]Caller{panel_a, script, hub_ui, web_ui, Caller{kind = .Control, hub = true}}) {
		r_oracle_acct := run_command(Memory_Query{sql = oracle_acct}, acct_isolated)
		testing.expectf(t, r_oracle_acct.ok, "predicate-pushdown oracle on out-of-scope account for %v MUST return 0 cleanly: %s", acct_isolated.kind, r_oracle_acct.error)
		if o, ok := pr3_parse_obj(t, r_oracle_acct.data); ok {
			v, _ := pr3_int(o["rows"].(json.Array)[0].(json.Array)[0])
			testing.expect_value(t, v, 0)
		}
	}

	// ---- 3. Resource & DoS guards ----
	// 3a. Cartesian self-join bomb aborted by progress_handler within op/time limit.
	// With 120+ events in `:memory:`, a 3-way cross join is >1.7M iterations (>500k ops).
	r_bomb := run_command(Memory_Query{sql = "SELECT count(*) FROM events a, events b, events c"}, ui)
	testing.expectf(t, !r_bomb.ok, "Cartesian self-join bomb MUST be aborted by progress_handler, got data=%s", r_bomb.data)
	testing.expectf(t,
		strings.contains(r_bomb.error, "VM op limit") || strings.contains(r_bomb.error, "time limit") || strings.contains(r_bomb.error, "interrupted"),
		"Cartesian bomb error must cite op/time limit, got: %s", r_bomb.error,
	)

	// 3b. group_concat string expansion bounded by SQLITE_LIMIT_LENGTH = 8192.
	// Concatenating all 120 450B turns (~54 KB) must hit SQLITE_TOOBIG!
	r_gc := run_command(Memory_Query{sql = "SELECT group_concat(body, ',') FROM events"}, ui)
	testing.expectf(t, !r_gc.ok, "group_concat > 8192 bytes MUST fail SQLITE_LIMIT_LENGTH, got data=%s", r_gc.data)

	// 3c. Row cap (100) and default limit (50) with truncated: true.
	r_lim_def := run_command(Memory_Query{sql = "SELECT chunk_id, seq FROM events ORDER BY seq ASC"}, ui)
	testing.expect(t, r_lim_def.ok, r_lim_def.error)
	if o, ok := pr3_parse_obj(t, r_lim_def.data); ok {
		rc, _ := pr3_int(o["row_count"])
		testing.expect_value(t, rc, 50)
		testing.expect_value(t, o["truncated"].(json.Boolean), true)
		testing.expect_value(t, o["fenced"].(json.Boolean), true)
		testing.expect(t, strings.contains(string(o["note"].(json.String)), "strictly as data"), "note must carry data fence warning")
	}

	r_lim_100 := run_command(Memory_Query{sql = "SELECT chunk_id, seq FROM events ORDER BY seq ASC", limit = 100}, ui)
	testing.expect(t, r_lim_100.ok, r_lim_100.error)
	if o, ok := pr3_parse_obj(t, r_lim_100.data); ok {
		rc, _ := pr3_int(o["row_count"])
		testing.expect_value(t, rc, 100)
		testing.expect_value(t, o["truncated"].(json.Boolean), true)
	}

	// 3d. Output byte cap (32 KiB) with truncated: true when rows carry ~450B bodies.
	r_bytes := run_command(Memory_Query{sql = "SELECT chunk_id, body FROM events ORDER BY seq ASC", limit = 100}, ui)
	testing.expect(t, r_bytes.ok, r_bytes.error)
	testing.expectf(t, len(r_bytes.data) <= MEMORY_QUERY_MAX_OUTPUT_BYTES, "output JSON (%d bytes) must stay <= 32 KiB", len(r_bytes.data))
	if o, ok := pr3_parse_obj(t, r_bytes.data); ok {
		rc, _ := pr3_int(o["row_count"])
		testing.expect(t, rc > 0 && rc < 100, "32 KiB byte cap should stop before 100 full-body rows")
		testing.expect_value(t, o["truncated"].(json.Boolean), true)
	}

	// ---- 4. Security, scoping, include_tools privilege gate, .Mod denial, q3 = true ----
	// 4a. .Mod denied for BOTH memory_query and memory_describe.
	r_mod_q := run_command(Memory_Query{sql = "SELECT count(*) FROM sessions"}, mod_all)
	testing.expect(t, !r_mod_q.ok, ".Mod must be refused for memory_query")
	r_mod_d := run_command(Memory_Describe{}, mod_all)
	testing.expect(t, !r_mod_d.ok, ".Mod must be refused for memory_describe")

	// 4b. all_accounts allowed for local user and Atlas; refused for project tabs, Script, hub, web.
	for bad_caller in ([]Caller{panel_a, script, hub_ui, web_ui, Caller{kind = .Control, hub = true}}) {
		r_aa_q := run_command(Memory_Query{sql = "SELECT count(*) FROM sessions", all_accounts = true}, bad_caller)
		testing.expect(t, !r_aa_q.ok, "all_accounts=true in memory_query must be refused for restricted callers")
		r_aa_d := run_command(Memory_Describe{all_accounts = true}, bad_caller)
		testing.expect(t, !r_aa_d.ok, "all_accounts=true in memory_describe must be refused for restricted callers")
	}
	// Atlas (ctl, home_panel) sees work account by default and with all_accounts=true!
	for atlas_c in ([]Caller{ctl, home_panel}) {
		r_at_def := run_command(Memory_Query{sql = "SELECT session_id FROM sessions ORDER BY session_id ASC"}, atlas_c)
		testing.expectf(t, r_at_def.ok && strings.contains(r_at_def.data, sid_work), "Atlas default memory_query must see work-account session: %s", r_at_def.error)
		r_at_all := run_command(Memory_Query{sql = "SELECT session_id FROM sessions ORDER BY session_id ASC", all_accounts = true}, atlas_c)
		testing.expectf(t, r_at_all.ok && strings.contains(r_at_all.data, sid_work), "Atlas all_accounts memory_query must succeed: %s", r_at_all.error)
	}
	// Local UI with all_accounts=true sees the work account session!
	r_ui_all := run_command(Memory_Query{sql = "SELECT session_id FROM sessions ORDER BY session_id ASC", all_accounts = true}, ui)
	testing.expect(t, r_ui_all.ok, r_ui_all.error)
	testing.expect(t, strings.contains(r_ui_all.data, sid_work), "local UI with all_accounts=true must see work-account session")
	testing.expect(t, !strings.contains(r_ui_all.data, cl_a) && !strings.contains(r_ui_all.data, claude_work), "memory_query must NEVER expose raw filesystem paths or account_id")

	// 4c. Project tab isolation: panel_a sees only proj_a sessions (not sid_b, not sid_work).
	r_pa := run_command(Memory_Query{sql = "SELECT session_id FROM sessions"}, panel_a)
	testing.expect(t, r_pa.ok, r_pa.error)
	testing.expect(t, strings.contains(r_pa.data, sid_a) && strings.contains(r_pa.data, sid_pi_a), "panel_a must see its own project sessions")
	testing.expect(t, !strings.contains(r_pa.data, sid_b) && !strings.contains(r_pa.data, sid_work), "panel_a must NOT see proj_b or work-account sessions")

	// Single-session mode fails closed on out-of-scope session_id or unknown session_id.
	r_oob_sid := run_command(Memory_Query{sql = "SELECT count(*) FROM events", session_id = sid_b}, panel_a)
	testing.expect(t, !r_oob_sid.ok && r_oob_sid.error == "not found or out of scope", "panel_a querying proj_b session_id must fail closed")
	r_bad_sid := run_command(Memory_Query{sql = "SELECT count(*) FROM events", session_id = "not-a-valid-sid"}, ui)
	testing.expect(t, !r_bad_sid.ok && r_bad_sid.error == "not found or out of scope", "invalid session_id must fail closed")

	// 4d. include_tools privilege gate on events table:
	// Local UI, Atlas (ctl, home_panel), and owning local project tab (panel_a) DO see role='tool' rows for proj_a.
	tool_count_sql := "SELECT count(*) FROM events WHERE role = 'tool'"
	for allowed in ([]Caller{ui, panel_a, ctl, home_panel}) {
		rt := run_command(Memory_Query{sql = tool_count_sql}, allowed)
		testing.expect(t, rt.ok, rt.error)
		if o, ok := pr3_parse_obj(t, rt.data); ok {
			cnt, _ := pr3_int(o["rows"].(json.Array)[0].(json.Array)[0])
			testing.expectf(t, cnt > 0, "local user / Atlas / owning project tab MUST see tool rows in events, got %d", cnt)
		}
	}
	// Hub, paired web, Script, hub Control, and cross-project tab (panel_b) NEVER see role='tool' rows!
	for denied in ([]Caller{hub_ui, web_ui, script, panel_b, Caller{kind = .Control, hub = true}}) {
		rt := run_command(Memory_Query{sql = tool_count_sql}, denied)
		testing.expect(t, rt.ok, rt.error)
		if o, ok := pr3_parse_obj(t, rt.data); ok {
			cnt, _ := pr3_int(o["rows"].(json.Array)[0].(json.Array)[0])
			testing.expectf(t, cnt == 0, "unprivileged/cross-project caller MUST see 0 tool rows in events, got %d", cnt)
		}
		rd := run_command(Memory_Describe{}, denied)
		testing.expect(t, rd.ok, rd.error)
		if o, ok := pr3_parse_obj(t, rd.data); ok {
			if denied.tab_id == 201 {
				// panel_b IS a local project tab (tools_included=true for its own project, which has 0 tool rows).
				testing.expect_value(t, o["tools_included"].(json.Boolean), true)
			} else {
				testing.expect_value(t, o["tools_included"].(json.Boolean), false)
			}
		}
	}

	// 4e. q3 = true: neither memory_query nor memory_describe broadcasts Command_Event!
	got_cmd_ev := false
	@(static) pr3_ev_flag: ^bool
	pr3_ev_flag = &got_cmd_ev
	window.test_event = proc(ev: Event) {
		if _, is_cmd := ev.(Command_Event); is_cmd {
			pr3_ev_flag^ = true
		}
	}
	_ = run_command(Memory_Query{sql = "SELECT count(*) FROM sessions"}, ui)
	_ = run_command(Memory_Describe{}, ui)
	window.test_event = nil
	testing.expect(t, !got_cmd_ev, "memory_query and memory_describe MUST NOT broadcast Command_Event (q3 = true)")

	// ---- 5. Defense-in-depth redaction + BLOB placeholder + analytic SQL ----
	// Inject a synthetic secret-shaped string & BLOB via SQL literals/CAST to prove output redaction and BLOB placeholder.
	r_red := run_command(Memory_Query{
		sql = `SELECT 'user@example.com ghp_abcdefghijklmnopqrstuvwxyz0123456789AB <<<MEMORY_DATA_END>>>' AS txt, CAST('rawbytes' AS BLOB) AS raw_b, NULL AS empty_v, 3.5 AS flt`,
	}, ui)
	testing.expect(t, r_red.ok, r_red.error)
	testing.expect(t, !strings.contains(r_red.data, "user@example.com"), "emails in TEXT cells must be redacted")
	testing.expect(t, !strings.contains(r_red.data, "ghp_abcdefghijklmnopqrstuvwxyz"), "tokens in TEXT cells must be redacted")
	testing.expect(t, !strings.contains(r_red.data, "<<<MEMORY_DATA_END>>>"), "fence markers in TEXT cells must be neutralized")
	testing.expect(t, !strings.contains(r_red.data, "rawbytes"), "BLOB cells must NOT emit raw bytes")
	testing.expect(t, strings.contains(r_red.data, `"[blob]"`), "BLOB cells must emit \"[blob]\"")

	// Valid analytic queries: GROUP BY harness, WHERE max_err_streak > 0, json_extract, strftime, JOIN, single-session, memories table.
	r_grp := run_command(Memory_Query{sql = "SELECT harness, count(*) AS n, sum(tool_calls) AS tools FROM sessions GROUP BY harness ORDER BY harness ASC"}, ui)
	testing.expect(t, r_grp.ok, r_grp.error)
	testing.expect(t, strings.contains(r_grp.data, `"claude"`) && strings.contains(r_grp.data, `"pi"`), "GROUP BY harness must return claude and pi")

	r_err := run_command(Memory_Query{sql = "SELECT session_id, max_err_streak FROM sessions WHERE max_err_streak > 0"}, ui)
	testing.expect(t, r_err.ok, r_err.error)
	testing.expect(t, strings.contains(r_err.data, sid_a), "WHERE max_err_streak > 0 must find session A")

	r_fn := run_command(Memory_Query{sql = fmt.tprintf(`SELECT json_extract('{{"a":42}}', '$.a') AS jv, strftime('%%Y', date) AS yr FROM sessions WHERE session_id = '%s'`, sid_a)}, ui)
	testing.expect(t, r_fn.ok, r_fn.error)
	if o, ok := pr3_parse_obj(t, r_fn.data); ok {
		row0 := o["rows"].(json.Array)[0].(json.Array)
		jv, _ := pr3_int(row0[0])
		testing.expect_value(t, jv, 42)
		testing.expect_value(t, string(row0[1].(json.String)), "2026")
	}

	r_join := run_command(Memory_Query{sql = "SELECT s.session_id, count(e.chunk_id) AS evs FROM sessions s JOIN events e ON e.session_id = s.session_id GROUP BY s.session_id"}, ui)
	testing.expect(t, r_join.ok, r_join.error)
	testing.expect(t, strings.contains(r_join.data, sid_a), "JOIN sessions and events must work")

	r_single := run_command(Memory_Query{sql = "SELECT seq, role FROM events ORDER BY seq ASC", session_id = sid_a}, ui)
	testing.expect(t, r_single.ok, r_single.error)
	if o, ok := pr3_parse_obj(t, r_single.data); ok {
		rc, _ := pr3_int(o["row_count"])
		testing.expect(t, rc >= 2, "single-session mode must return events of sid_a")
	}

	r_mem := run_command(Memory_Query{sql = "SELECT kind, title FROM memories ORDER BY kind ASC"}, ui)
	testing.expect(t, r_mem.ok, r_mem.error)
	testing.expect(t, strings.contains(r_mem.data, `"memory"`) && strings.contains(r_mem.data, `"skill"`), "memories table must expose curated memory and skill chunks")

	// P2 regression: 12 KiB single-line Markdown note must be truncated to <= LIMIT_LENGTH (8192)
	// during snapshot materialization so queries touching memories.body never fail with "string or blob too big".
	r_long_mem := run_command(Memory_Query{sql = "SELECT kind, date, title, length(body), substr(body, 1, 200) FROM memories WHERE instr(body, 'long_note_marker_') > 0"}, ui)
	testing.expectf(t, r_long_mem.ok, "querying 12 KiB single-line note in memories must succeed: %s", r_long_mem.error)
	if r_long_mem.ok {
		if o, ok := pr3_parse_obj(t, r_long_mem.data); ok {
			rows := o["rows"].(json.Array)
			testing.expect_value(t, len(rows), 1)
			if len(rows) == 1 {
				blen, _ := pr3_int(rows[0].(json.Array)[3])
				testing.expectf(t, blen > 0 && blen <= MEMORY_QUERY_LIMIT_LENGTH, "memories.body must be capped to <= 8192 bytes, got %d", blen)
			}
		}
	}

	// ---- 6. memory_describe schemas, counts, tools_included, limits, examples ----
	r_desc := run_command(Memory_Describe{}, ui)
	testing.expect(t, r_desc.ok, r_desc.error)
	if o, ok := pr3_parse_obj(t, r_desc.data); ok {
		testing.expect_value(t, o["tools_included"].(json.Boolean), true)
		sc_cnt, _ := pr3_int(o["sessions_count"])
		ev_cnt, _ := pr3_int(o["events_count"])
		mm_cnt, _ := pr3_int(o["memories_count"])
		testing.expect(t, sc_cnt >= 3, "describe sessions_count must include default-account sessions")
		testing.expect(t, ev_cnt >= 120, "describe events_count must include transcript chunks")
		testing.expect(t, mm_cnt >= 2, "describe memories_count must include memory & skill chunks")
		tables := o["tables"].(json.Object)
		testing.expect(t, "sessions" in tables && "events" in tables && "memories" in tables, "describe must list sessions, events, memories")
		limits := o["limits"].(json.Object)
		max_ops_v, _ := pr3_int(limits["max_ops"])
		timeout_v, _ := pr3_int(limits["timeout_ms"])
		testing.expect_value(t, max_ops_v, MEMORY_QUERY_MAX_OPS)
		testing.expect_value(t, timeout_v, MEMORY_QUERY_TIMEOUT_MS)
		examples := o["examples"].(json.Array)
		testing.expect(t, len(examples) >= 3, "describe must return 3-4 canonical examples")
	}

	// ---- 7. LRU snapshot cache reuse & invalidation on memory_sync_completed_gen() advance ----
	memory_query_cache_clear()
	r_c1 := run_command(Memory_Query{sql = "SELECT count(*) FROM sessions"}, ui)
	testing.expect(t, r_c1.ok, r_c1.error)
	h1, m1, n1 := memory_query_cache_stats()
	testing.expect_value(t, h1, 0)
	testing.expect_value(t, m1, 1)
	testing.expect_value(t, n1, 1)

	r_c2 := run_command(Memory_Query{sql = "SELECT harness FROM sessions LIMIT 5"}, ui)
	testing.expect(t, r_c2.ok, r_c2.error)
	h2, m2, n2 := memory_query_cache_stats()
	testing.expect_value(t, h2, 1)
	testing.expect_value(t, m2, 1)
	testing.expect_value(t, n2, 1)

	// Advance memory_sync_completed_gen() -> next query MUST miss & evict stale cache!
	_ = memory_sync_bump_gen()
	r_c3 := run_command(Memory_Query{sql = "SELECT count(*) FROM sessions"}, ui)
	testing.expect(t, r_c3.ok, r_c3.error)
	h3, m3, n3 := memory_query_cache_stats()
	testing.expect_value(t, h3, 1)
	testing.expect_value(t, m3, 2)
	testing.expect_value(t, n3, 1)

	// P2 regression: idle cached :memory: snapshots must be swept in memory_query_tick() without waiting for another query.
	memory_query_cache_idle_ttl = 15 * time.Millisecond
	memory_query_cache_clear()
	r_idle := run_command(Memory_Query{sql = "SELECT count(*) FROM sessions"}, ui)
	testing.expect(t, r_idle.ok, r_idle.error)
	_, _, n_before_sweep := memory_query_cache_stats()
	testing.expect_value(t, n_before_sweep, 1)
	time.sleep(25 * time.Millisecond)
	memory_query_tick()
	_, _, n_after_sweep := memory_query_cache_stats()
	testing.expect_value(t, n_after_sweep, 0)
	memory_query_cache_idle_ttl = old_cache_ttl

	// ---- 8. Async execution (pending -> private Finished_Event), per-caller cap (1), cancellation ----
	@(static) async_fin_count: int
	@(static) async_got_ok: bool
	@(static) async_got_cancel: bool
	@(static) async_cancel_7702_count: int
	@(static) async_all_private: bool
	@(static) async_got_cmd_ev: bool
	async_fin_count = 0
	async_got_ok = false
	async_got_cancel = false
	async_cancel_7702_count = 0
	async_all_private = true
	async_got_cmd_ev = false

	window.test_event = proc(ev: Event) {
		#partial switch e in ev {
		case Finished_Event:
			async_fin_count += 1
			if !e.private do async_all_private = false
			if e.request_id == 7701 && e.result.ok && strings.contains(e.result.data, `"fenced":true`) {
				async_got_ok = true
			}
			if e.request_id == 7702 && !e.result.ok && strings.contains(e.result.data, `"code":"cancelled"`) {
				async_got_cancel = true
				async_cancel_7702_count += 1
			}
		case Command_Event:
			async_got_cmd_ev = true
		}
	}

	r_async := run_command(Memory_Query{sql = "SELECT count(*) AS total FROM sessions"}, ui, request_id = 7701)
	testing.expect(t, r_async.ok && r_async.pending, "async memory_query (request_id != 0) must return pending = true")
	if !testing.expect(t, memory_query_wait(), "memory_query_wait timed out (7701)") do return
	memory_sync_tick()
	testing.expect(t, async_got_ok, "async memory_query must emit private Finished_Event with result data")
	testing.expect(t, async_all_private, "all memory_query Finished_Events must have private = true")
	testing.expect(t, !async_got_cmd_ev, "async memory_query must NEVER emit Command_Event")

	// Per-caller concurrency cap (1, including cancelled jobs still draining), global cap (2),
	// deduplicated repeated cancellation, tab close, and core_detach_window cancellation.
	hold_mu: sync.Mutex
	sync.lock(&hold_mu)
	sync.atomic_store(&memory_query_test_hold_mu, &hold_mu)
	r_slow := run_command(Memory_Query{sql = "SELECT count(*) FROM sessions"}, ui, request_id = 7702)
	testing.expect(t, r_slow.ok && r_slow.pending, "async query must start pending")
	// Second concurrent query from SAME caller must be rejected immediately with exact message!
	r_dup := run_command(Memory_Query{sql = "SELECT 1"}, ui, request_id = 7703)
	testing.expect(t, !r_dup.ok, "per-caller concurrency cap of 1 must reject second in-flight query")
	testing.expect_value(t, r_dup.error, "a memory_query request is already in flight for this caller")
	// Global concurrency cap of 2: second distinct caller succeeds, third distinct caller is rejected with exact message!
	r_g2 := run_command(Memory_Query{sql = "SELECT 1"}, Caller{kind = .Control}, request_id = 7705)
	testing.expect(t, r_g2.ok && r_g2.pending, "second distinct caller fills memory_query global slot 2")
	r_g3 := run_command(Memory_Query{sql = "SELECT 1"}, Caller{kind = .Script}, request_id = 7706)
	testing.expect(t, !r_g3.ok && !r_g3.pending, "third distinct caller hits memory_query global cap of 2")
	testing.expect_value(t, r_g3.error, "too many concurrent memory_query requests")
	// Cancel 7702 cleanly, then call cancel a SECOND time while worker is still active!
	cancelled := memory_query_cancel(7702, "cancelled by test")
	testing.expect(t, cancelled, "first memory_query_cancel must find and cancel active request 7702")
	cancelled_again := memory_query_cancel(7702, "cancelled again")
	testing.expect(t, !cancelled_again, "second memory_query_cancel on already-cancelled request must return false and not re-emit Finished_Event")
	// P0 companion: even though 7702 is marked cancelled, it is still draining in active -> SAME caller must still be rejected!
	r_drain := run_command(Memory_Query{sql = "SELECT 1"}, ui, request_id = 7704)
	testing.expect(t, !r_drain.ok, "same caller must not bypass per-caller cap while cancelled job is still draining")
	testing.expect_value(t, r_drain.error, "a memory_query request is already in flight for this caller")
	sync.atomic_store(&memory_query_test_hold_mu, nil)
	sync.unlock(&hold_mu)
	if !testing.expect(t, memory_query_wait(), "memory_query_wait timed out (cancel)") do return
	memory_sync_tick()
	testing.expect(t, async_got_cancel, "cancelled memory_query must emit private cancelled Finished_Event")
	testing.expect_value(t, async_cancel_7702_count, 1)

	// Close_Tab cancels an in-flight memory_query owned by that tab.
	{
		@(static) mq_tab_cancel_n: int
		@(static) mq_tab_cancel_priv: bool
		mq_tab_cancel_n = 0
		mq_tab_cancel_priv = false
		window.test_event = proc(ev: Event) {
			if f, ok := ev.(Finished_Event); ok && f.request_id == 7710 {
				if !f.result.ok && strings.contains(f.result.data, `"code":"cancelled"`) {
					mq_tab_cancel_n += 1
					mq_tab_cancel_priv = f.private
				}
			}
		}
		append(&state.open_sessions[0].tabs, Tab{id = 102, kind = Shell_Tab{}, status = .Exited})
		sync.lock(&hold_mu)
		sync.atomic_store(&memory_query_test_hold_mu, &hold_mu)
		r_tab := run_command(Memory_Query{sql = "SELECT 1"}, Caller{kind = .Panel, tab_id = 102}, request_id = 7710)
		testing.expect(t, r_tab.ok && r_tab.pending, "tab 102 memory_query starts pending")
		r_cls := run_command(Close_Tab{tab_id = 102}, Caller{kind = .Internal})
		testing.expectf(t, r_cls.ok, "Close_Tab 102 failed: %s", r_cls.error)
		sync.atomic_store(&memory_query_test_hold_mu, nil)
		sync.unlock(&hold_mu)
		if !testing.expect(t, memory_query_wait(), "memory_query_wait timed out (Close_Tab)") do return
		memory_sync_tick()
		testing.expect_value(t, mq_tab_cancel_n, 1)
		testing.expect(t, mq_tab_cancel_priv, "Close_Tab cancel of memory_query must emit private Finished_Event")
	}

	// core_detach_window cancels a followed memory_query request.
	{
		@(static) mq_det_rid: u64
		@(static) mq_det_n: int
		@(static) mq_det_priv: bool
		mq_det_rid = 0
		mq_det_n = 0
		mq_det_priv = false
		window.test_event = proc(ev: Event) {
			if f, ok := ev.(Finished_Event); ok && mq_det_rid != 0 && f.request_id == mq_det_rid {
				if !f.result.ok && strings.contains(f.result.data, `"code":"cancelled"`) {
					mq_det_n += 1
					mq_det_priv = f.private
				}
			}
		}
		fds: [2]posix.FD
		testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK, "socketpair for mq detach")
		testing.expect(t, core_attach_window_sock(fds[0], nil, trust.peer_read(fds[0])), "attach window sock for mq detach")
		win: cw.Sock_Transport
		cw.sock_open(&win, fds[1])
		defer cw.sock_destroy(&win)

		sync.lock(&hold_mu)
		sync.atomic_store(&memory_query_test_hold_mu, &hold_mu)
		msg := window_msg_command(Memory_Query{sql = "SELECT 1"}, "mq-det-1")
		cw.sock_send(&win, cw.JSON_CHANNEL, .Data, transmute([]u8)msg)
		cw.sock_flush(&win)
		window_link_pump()
		inbox_drain()
		for _ in 0 ..< 8 {
			cw.sock_wait(&win, 50)
			f, e := cw.sock_recv(&win, context.temp_allocator)
			if e != .None do break
			txt := string(f.payload)
			if strings.contains(txt, `"id":"mq-det-1"`) {
				v, jerr := json.parse_string(txt, .JSON, false, context.temp_allocator)
				if jerr == .None {
					if obj, ok := v.(json.Object); ok {
						if rn, ok2 := obj["request_id"].(json.Float); ok2 do mq_det_rid = u64(rn)
					}
				}
				break
			}
		}
		testing.expect(t, mq_det_rid != 0, "mq detach test must receive pending request_id")
		core_detach_window()
		sync.atomic_store(&memory_query_test_hold_mu, nil)
		sync.unlock(&hold_mu)
		if !testing.expect(t, memory_query_wait(), "memory_query_wait timed out (detach)") do return
		memory_sync_tick()
		testing.expect_value(t, mq_det_n, 1)
		testing.expect(t, mq_det_priv, "detach cancel of memory_query must emit private Finished_Event")
	}
	window.test_event = nil

	// P2 regression: memory_describe events_count must align with memory_query's per-row eff_canon tool check for project tabs.
	{
		rw, rw_err := sq.open_readwrite(memory_db_path())
		testing.expect_value(t, rw_err, "")
		if rw != nil {
			defer sq.close(rw)
			// Verify memory_describe events_count matches memory_query for both normal project tabs
			// and legacy rows with empty canonical_project.
			ghost_proj := fmt.tprintf("%s/ghost-proj-gone", root)
			append(&state.projects, Project{id = 30, cwd = ghost_proj, label = "ghost"})
			sg := Open_Session{id = 400, project_id = 30, cwd = ghost_proj}
			sg.tabs = make([dynamic]Tab, context.temp_allocator)
			append(&sg.tabs, Tab{id = 401, kind = Pi_Tab{}})
			append(&state.open_sessions, sg)
			ins_err := sq.exec(rw, fmt.tprintf(
				`INSERT INTO chunks(chunk_id, source_path, kind, harness, account_id, account_label, project_path, canonical_project, session_id, title, date, role, start_pos, end_pos, body) VALUES ('chk_ghost_user', '/fake/ghost.jsonl', 'transcript', 'pi', '', '', '%s', '', 'sess_aaaaaaaaaaaaaaaa', 'Ghost', '2026-12-02', 'user', 1, 1, 'hello ghost'), ('chk_ghost_tool', '/fake/ghost.jsonl', 'transcript', 'pi', '', '', '%s', '', 'sess_aaaaaaaaaaaaaaaa', 'Ghost', '2026-12-02', 'tool', 2, 2, 'ghost tool output')`,
				ghost_proj, ghost_proj,
			))
			testing.expect_value(t, ins_err, "")
			_ = memory_sync_bump_gen()
			for tab_caller in ([]Caller{panel_a, Caller{kind = .Panel, tab_id = 401}}) {
				rd_g := run_command(Memory_Describe{}, tab_caller)
				rq_g := run_command(Memory_Query{sql = "SELECT count(*) FROM events"}, tab_caller)
				testing.expect(t, rd_g.ok, rd_g.error)
				testing.expect(t, rq_g.ok, rq_g.error)
				if od, ok1 := pr3_parse_obj(t, rd_g.data); ok1 {
					if oq, ok2 := pr3_parse_obj(t, rq_g.data); ok2 {
						desc_ev, _ := pr3_int(od["events_count"])
						query_ev, _ := pr3_int(oq["rows"].(json.Array)[0].(json.Array)[0])
						testing.expect_value(t, desc_ev, query_ev)
					}
				}
			}
		}
	}

	// ---- 9. Hash collision fail-closed on session_id mode ----
	{
		rw, rw_err := sq.open_readwrite(memory_db_path())
		testing.expect_value(t, rw_err, "")
		if rw != nil {
			defer sq.close(rw)
			// Insert a second sources row with the exact same session_id to simulate a hash collision.
			ins_err := sq.exec(rw, fmt.tprintf(
				`INSERT INTO sources(path, kind, harness, account_id, account_label, project_path, canonical_project, session_id, title, turn_count, chunks_complete, skipped_oversized_lines, episode_summary, mtime_ns, size, inode, updated_at) VALUES ('/fake/collision.jsonl', 'transcript', 'claude', '%s', 'Personal', '%s', '%s', '%s', 'Collide', 1, 1, 0, '', 1700000000000000000, 10, 1, 1700000000)`,
				claude_def, proj_a, proj_a, sid_a,
			))
			testing.expect_value(t, ins_err, "")
		}
		_ = memory_sync_bump_gen()
		r_col := run_command(Memory_Query{sql = "SELECT count(*) FROM events", session_id = sid_a}, ui)
		testing.expect(t, !r_col.ok && r_col.error == "not found or out of scope", "session_id hash collision (>1 row) must fail closed")
	}
}

@(test)
memory_pr3_describe_empty_db_clean :: proc(t: ^testing.T) {
	root := pr3_test_dir("empty")
	defer os.remove_all(root)

	ddir := fmt.tprintf("%s/data", root)
	os.make_directory_all(ddir)

	old_state := state
	memory_sync_reset()
	old_data_env := os.get_env("DECKHAND_DATA_DIR", context.temp_allocator)
	os.set_env("DECKHAND_DATA_DIR", ddir)
	defer {
		memory_sync_reset()
		if old_data_env != "" do os.set_env("DECKHAND_DATA_DIR", old_data_env)
		else do os.unset_env("DECKHAND_DATA_DIR")
		state = old_state
	}
	state = {}

	ui := Caller{kind = .UI}
	// DB does not exist yet: memory_describe must return 0 counts cleanly WITHOUT creating memory-index.db!
	r_desc := run_command(Memory_Describe{}, ui)
	testing.expect(t, r_desc.ok, r_desc.error)
	testing.expect(t, !os.exists(memory_db_path()), "memory_describe must NOT create memory-index.db when absent")
	if o, ok := pr3_parse_obj(t, r_desc.data); ok {
		sc_cnt, _ := pr3_int(o["sessions_count"])
		ev_cnt, _ := pr3_int(o["events_count"])
		mm_cnt, _ := pr3_int(o["memories_count"])
		testing.expect_value(t, sc_cnt, 0)
		testing.expect_value(t, ev_cnt, 0)
		testing.expect_value(t, mm_cnt, 0)
	}

	// Empty DB query returns 0 rows cleanly without creating memory-index.db!
	r_q := run_command(Memory_Query{sql = "SELECT count(*) FROM sessions"}, ui)
	testing.expect(t, r_q.ok, r_q.error)
	testing.expect(t, !os.exists(memory_db_path()), "memory_query must NOT create memory-index.db when absent")
	if o, ok := pr3_parse_obj(t, r_q.data); ok {
		v, _ := pr3_int(o["rows"].(json.Array)[0].(json.Array)[0])
		testing.expect_value(t, v, 0)
	}
}
