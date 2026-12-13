package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import sq "../sqlite"

@(private = "file")
tc_set_mtime :: proc(path: string, unix_sec: i64) {
	cpath := strings.clone_to_cstring(path, context.temp_allocator)
	times := [2]posix.timespec{
		{tv_sec = posix.time_t(unix_sec), tv_nsec = 0},
		{tv_sec = posix.time_t(unix_sec), tv_nsec = 0},
	}
	_ = posix.utimensat(posix.AT_FDCWD, cpath, &times, {})
}

@(private = "file")
Tc_Test_Env :: struct {
	root, ddir, notes, pi_agent, claude_a, codex_home, proj: string,
}

// Shared with the memory index migration tests. LIFO: stop the worker before
// restoring state and environment; the private directory goes last.
@(private = "package")
tc_env_setup :: proc(t: ^testing.T, tag: string) -> Tc_Test_Env {
	root := tk_dir(t, tag)
	e := Tc_Test_Env{root, fmt.tprintf("%s/data", root), fmt.tprintf("%s/notes", root),
		fmt.tprintf("%s/pi-agent", root), fmt.tprintf("%s/claude-a", root),
		fmt.tprintf("%s/codex-home", root), fmt.tprintf("%s/repo-alpha", root)}
	for d in ([]string{e.ddir, e.notes, e.pi_agent, e.claude_a, e.codex_home, e.proj, fmt.tprintf("%s/.git", e.proj)}) {
		testing.expect_value(t, os.make_directory_all(d), nil)
	}
	memory_sync_reset()
	tk_env(t, "DECKHAND_DATA_DIR", e.ddir)
	tk_env(t, "CLAUDE_CONFIG_DIR", e.claude_a)
	tk_env(t, "PI_CODING_AGENT_DIR", e.pi_agent)
	tk_env(t, "CODEX_HOME", e.codex_home)
	tk_env_unset(t, "COPILOT_HOME")
	tk_atlas_keep_state(t)
	Limits :: struct {
		cooldown, budget: time.Duration,
		fts, stream:      i64,
		days, rows, per_parse, walk: int,
	}
	old := Limits{memory_sync_cooldown, memory_sync_pass_budget, memory_max_transcript_bytes,
		memory_max_stats_stream_bytes, tool_calls_retention_days, tool_calls_max_rows,
		tool_calls_max_per_parse, memory_subagent_walk_max_entries}
	testing.cleanup(t, proc(p: rawptr) {
		memory_sync_reset()
		o := (^Limits)(p)
		memory_sync_cooldown, memory_sync_pass_budget = o.cooldown, o.budget
		memory_max_transcript_bytes, memory_max_stats_stream_bytes = o.fts, o.stream
		tool_calls_retention_days, tool_calls_max_rows = o.days, o.rows
		tool_calls_max_per_parse, memory_subagent_walk_max_entries = o.per_parse, o.walk
		free(p, runtime.heap_allocator())
		for &s in state.open_sessions do delete(s.tabs)
		delete(state.open_sessions)
		delete(state.projects)
		claude_accounts_gen += 1
	}, new_clone(old, runtime.heap_allocator()))
	memory_sync_cooldown = 0
	state = State{}
	state.settings.home_dir = e.notes
	append(&state.projects, Project{id = 10, cwd = e.proj, name = "Alpha", label = "Alpha"})
	claude_accounts_gen += 1
	return e
}

@(private = "file")
tc_db :: proc(t: ^testing.T) -> ^sq.DB {
	db, err := memory_query_db_get(memory_db_path(), create_if_missing = false)
	testing.expectf(t, err == "" && db != nil, "query database: %s", err)
	return db
}

@(private = "file")
tc_rebuild :: proc(t: ^testing.T, full := false) -> ^sq.DB {
	r := run_command(Memory_Rebuild{full = full}, Caller{kind = .UI})
	testing.expectf(t, r.ok, "rebuild (full=%v): %s", full, r.error)
	return tc_db(t)
}

@(private = "file")
tc_exec :: proc(t: ^testing.T, sql: string) {
	memory_query_db_close()
	db, err := sq.open_readwrite(memory_db_path())
	if !testing.expectf(t, db != nil && err == "", "open: %s", err) do return
	defer sq.close(db)
	testing.expect_value(t, sq.exec(db, sql), "")
}

@(private = "package")
tc_q_int :: proc(db: ^sq.DB, sql_s: string, p1 := "") -> i64 {
	if db == nil do return -1
	st, err := sq.prepare_any(db, sql_s)
	if err != "" || st == nil do return -1
	defer sq.finalize(st)
	if p1 != "" do sq.bind_text(st, 1, p1)
	if sq.step(st) == sq.ROW do return sq.column_int64(st, 0)
	return -1
}

@(private = "file")
tc_iso_at :: proc(unix_sec: i64, ms: int = 0) -> string {
	t := time.unix(unix_sec, 0)
	y, mo, d := time.date(t)
	h, mi, s := time.clock_from_time(t)
	return fmt.tprintf("%04d-%02d-%02dT%02d:%02d:%02d.%03dZ", y, int(mo), d, h, mi, s, ms)
}

@(private = "file")
tc_query :: proc(t: ^testing.T, db: ^sq.DB, want: i64, sql: string, path := "") {
	got := tc_q_int(db, sql, path)
	testing.expectf(t, got == want, "%s: got %d, want %d", sql, got, want)
}

@(private = "file")
TC_FROM :: " FROM tool_calls tc JOIN sources s USING(source_id) WHERE "

@(private = "file")
tc_head :: proc(cwd, id: string, ts: i64) -> string {
	return fmt.tprintf(`{{"type":"session","version":3,"id":%q,"timestamp":%q,"cwd":%q}}`+"\n", id, tc_iso_at(ts), cwd)
}

@(private = "file")
tc_user :: proc(ts: i64, prompt: string) -> string {
	return fmt.tprintf(`{{"type":"message","timestamp":%q,"message":{{"role":"user","timestamp":%d,"content":%q}}}}`+"\n", tc_iso_at(ts), ts*1000, prompt)
}

// Also used directly by the 10k fixture to avoid a temporary string per step.
@(private = "file")
TC_PI_STEP ::
	`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[%s{{"type":"toolCall","id":%q,"name":%q,"arguments":%s}}]}}}}`+"\n"+
	`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,%s"toolCallId":%q,"toolName":%q,"isError":%v,"content":%q}}}}`+"\n"

@(private = "file")
TC_CLAUDE_STEP ::
	`{{"type":"assistant","cwd":%q,"timestamp":%q,"message":{{"role":"assistant","model":%q,"content":[{{"type":"tool_use","id":%q,"name":%q,"input":%s}}]}}}}`+"\n"+
	`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":%q,"is_error":%v,"content":%q}}]}}}}`+"\n"

// Keep the outer clock independent of the inner generation time and the
// producer's duration. Optional prose advances the prose turn, not the user turn.
@(private = "file")
tc_step :: proc(
	ts: i64, id, name, args, output: string, failed := false, elapsed := 1000,
	prose := false, generation := 0, duration := -1,
) -> string {
	return fmt.tprintf(TC_PI_STEP,
		tc_iso_at(ts), (ts-i64(generation))*1000, prose ? `{"type":"text","text":"step"},` : "", id, name, args,
		tc_iso_at(ts+i64(elapsed/1000), elapsed%1000), ts*1000+i64(elapsed),
		duration < 0 ? "" : fmt.tprintf(`"durationMs":%d,`, duration), id, name, failed, output,
	)
}

@(private = "file")
tc_cmd :: proc(cmd: string) -> string {
	return fmt.tprintf(`{{"command":%q}}`, cmd)
}

@(private = "file")
tc_json :: proc(t: ^testing.T, raw: string) -> json.Value {
	v, err := json.parse_string(raw, .JSON, false, context.temp_allocator)
	testing.expectf(t, err == nil, "invalid fixture: %q", raw)
	return v
}

@(private = "file")
tc_check_rows :: proc(t: ^testing.T, rows: []Tool_Call_Row) {
	for r, i in rows {
		ok := tool_call_row_check(r, TOOL_CALLS_SCHEMA_VER, TOOL_CALLS_NORMALIZER_VER,
			TOOL_CALL_FACT_VER, tool_call_facts_pack(r.facts),
			{"/users/", "/home/", "fakeacct", "realacct", "@", "box.example", "buildbox", "secret99999999999999", "canary", "id_rsa", "secrets.yaml"})
		testing.expectf(t, ok, "invalid normalized row %d (call hash %d)", i, r.call_id_hash)
	}
}

@(private = "file")
tc_parse :: proc(t: ^testing.T, dir, harness, body: string, count: int) -> Session_Stats_Row {
	path := fmt.tprintf("%s/%s.jsonl", dir, harness)
	if !testing.expect(t, tk_write(path, body)) do return {}
	sb: posix.stat_t
	if !testing.expect(t, posix.lstat(strings.clone_to_cstring(path, context.temp_allocator), &sb) == .OK) do return {}
	st := stamp_of_stat(&sb)
	src := Memory_Source{path = path, root_real = dir, kind = "transcript", harness = harness, mtime_ns = st.mtime, size = st.size, inode = st.inode}
	row: Session_Stats_Row
	ok: bool
	switch harness {
	case "pi":     _, _, _, _, row, ok = memory_chunk_pi_transcript(src, context.temp_allocator)
	case "claude": _, _, _, _, row, ok = memory_chunk_claude_transcript(src, context.temp_allocator)
	case "codex":  _, _, _, _, row, ok = memory_chunk_codex_transcript(src, context.temp_allocator)
	}
	testing.expectf(t, ok && len(row.tool_call_rows) == count, "%s: parse=%v rows=%d want=%d", harness, ok, len(row.tool_call_rows), count)
	tc_check_rows(t, row.tool_call_rows[:])
	return row
}

@(test)
tool_calls_normalization :: proc(t: ^testing.T) {
	for c in ([]struct{raw, want: string, bridge: bool}{
		{"mcp__custom-tools__bash", "bash", true}, {"Bash", "bash", false},
		{"mcp__fff__ffgrep", "ffgrep", false}, {"  MCP__Custom-Tools__Read ", "read", true}, {" ", "tool", false},
	}) {
		key, bridge := tool_calls_canonical_name(c.raw)
		again, stripped := tool_calls_canonical_name(key)
		testing.expectf(t, key == c.want && bridge == c.bridge && again == key && !stripped, "canonical %q", c.raw)
	}
	// Shell/AGY aliases, argv and whitespace change neither the key nor the retry hash.
	for name in ([]string{"bash", "shell", "run_command", "bash_bg"}) {
		for raw in ([]string{`"git status"`, `{"cmd":" git   status "}`, `{"CommandLine":"git\tstatus"}`,
			`{"command":["git","status"]}`, `{"command":["/bin/zsh","-lc","git status"]}`}) {
			op, hash, poll, search, secret := tool_calls_classify_op(name, tc_json(t, raw), "", "")
			testing.expectf(t, op == "bash:git status" && hash == tool_calls_hash64(fmt.tprintf("%s|git status", name)) && !poll && !search && !secret, "%s: %s", name, raw)
		}
	}
	for key in ([]string{"path", "file_path", "filepath", "file", "target_file", "Path", "notebook_path"}) {
		op, hash, _, _, secret := tool_calls_classify_op("read", tc_json(t, fmt.tprintf(`{{%q:" a.txt ","limit":3}}`, key)), "", "")
		testing.expect(t, op == "read" && hash == tool_calls_hash64("read|a.txt") && !secret, key)
	}
	for path in ([]string{"~/.ssh/id_rsa", "/Users/fakeacct/.ssh/id_rsa", "/home/realacct/.ssh/id_rsa"}) {
		for tool in ([]string{"read", "bash"}) {
			raw := tool == "read" ? fmt.tprintf(`{{"path":%q}}`, path) : tc_cmd(fmt.tprintf("cat %s", path))
			op, hash, poll, search, secret := tool_calls_classify_op(tool, tc_json(t, raw), "/Users/fakeacct", "/home/realacct")
			testing.expect(t, op == "<secret_redacted>" && hash == 0 && !poll && !search && secret, tool)
		}
	}
	op, _, _, _, secret_sub := tool_calls_classify_op("subagent", tc_json(t, `{"action":"Resume"}`), "", "")
	testing.expect(t, op == "subagent:resume" && !secret_sub)
	testing.expect_value(t, tool_calls_parse_iso_ms("2026-12-01T10:00:01.345Z") - tool_calls_parse_iso_ms("2026-12-01T10:00:00.120Z"), i64(1225))
}

@(test)
tool_calls_shell_and_benign_misses :: proc(t: ^testing.T) {
	check :: proc(t: ^testing.T, cmd, want: string, poll := false, search := false) {
		op, pol, srch := tool_calls_classify_shell(cmd)
		testing.expectf(t, op == want && pol == poll && srch == search, "%q -> %q poll=%v search=%v; want %q %v %v", cmd, op, pol, srch, want, poll, search)
	}
	// Setup, viewers on either side, subshells and timeout wrappers preserve the build key.
	for cmd in ([]string{
		"cd /tmp/worktree && FOO=1 env -u BAR ./build.sh test --fast",
		"sed -n '1,40p' src/app.odin && ./build.sh test",
		"grep -n needle src/app.odin; ./build.sh test",
		"grep -q needle src/app.odin && ./build.sh test",
		"egrep 'foo|bar' src/app.odin && ./build.sh test",
		"fgrep needle src/app.odin && ./build.sh test",
		"rg needle src/ | head -20; ./build.sh test",
		"head -n 20 README.md && ./build.sh test",
		"tail -n 20 out.log && ./build.sh test",
		"wc -l src/app.odin && ./build.sh test",
		"awk '{print $1}' data.txt && ./build.sh test",
		"git diff --stat && ./build.sh test",
		"git log -n 5 --oneline && ./build.sh test",
		"git show HEAD --stat && ./build.sh test",
		"(cd /tmp/worktree && ./build.sh test)",
		"( cd /tmp/worktree && ./build.sh test )",
		"( cd /tmp/worktree && ./build.sh test; )",
		"(./build.sh test)",
		"./build.sh test; tail -n 20 out.log",
		"./build.sh test && head -n 20 out.log",
		"./build.sh test 2>&1 | tail -20",
		"./build.sh test | grep FAIL",
		"./build.sh test | rg ERR",
		"./build.sh test | sed -n '1,20p'",
		"./build.sh test | wc -l",
		"./build.sh test | awk '{print $1}'",
		"sed -i '' 's/a/b/' src/a.txt && ./build.sh test",
		"perl -e 'alarm shift; exec @ARGV' 600 ./build.sh test",
		`perl -e "alarm shift; exec @ARGV" 600 ./build.sh test`,
		`perl -e'alarm(shift); exec(@ARGV)' 120 ./build.sh test`,
		`perl -e alarm\ shift\;\ exec\ @ARGV 600 ./build.sh test`,
		"cd /tmp/worktree && perl -e 'alarm shift; exec @ARGV' 600 ./build.sh test",
		"perl -e 'alarm shift; exec @ARGV' 600 devbox run -- ./build.sh test",
		"perl -e 'alarm 600; exec @ARGV' ./build.sh test",
		"perl -e 'alarm 600; exec @ARGV' -- ./build.sh test",
		"perl -e 'alarm(120); exec(@ARGV)' devbox run -- ./build.sh test",
		"mkdir -p out && ./build.sh test", "devbox run -- ./build.sh test",
	}) {
		check(t, cmd, "bash:build.sh test")
	}
	for c in ([]struct{cmd, key: string, poll, search: bool}{
		{"sudo -u dev timeout 30 git -C /tmp/repo diff --stat HEAD~1", "bash:git diff", false, false},
		{"python3 -I -m pytest tests/unit_test.py", "bash:python3 -m pytest", false, false},
		{"/usr/bin/python3 -c 'print(1)'", "bash:python3", false, false},
		{"cd /tmp/r && ./scripts/runner.sh check src/", "bash:runner.sh check", false, false},
		{"rg -n 'pattern' src/", "bash:rg", false, true},
		{"cd /tmp && grep -rn foo .", "bash:grep", false, true},
		{"pgrep -f worker_proc", "bash:pgrep", false, true},
		{"git diff --quiet HEAD -- src/main.odin", "bash:git diff", false, true},
		{"sleep 10", "bash:sleep", true, false},
		{"cd /tmp && until ./ctl.sh status; do sleep 5; done", "bash:ctl.sh status", true, false},
		{"tail -n +1 -f /tmp/output.log", "bash:tail", true, false},
		{"sleep 1", "bash:sleep", false, false},
		{"tail -n 20 /tmp/output.log", "bash:tail", false, false},
		{"git branch --show-current && ./build.sh test", "bash:git branch", false, false},
		{"grep needle f.txt | head", "bash:grep", false, true},
		{"rg needle src/ | head -20", "bash:rg", false, true},
		{"sed -n '1,5p' f.txt", "bash:sed", false, false},
		{"sed -n '1,5p' f.txt | head -5", "bash:sed", false, false},
		{"head -n 20 f.txt", "bash:head", false, false},
		{"tail -n 20 f.txt", "bash:tail", false, false},
		{"wc -l f.txt", "bash:wc", false, false},
		{"awk '{print $1}' f.txt", "bash:awk", false, false},
		{"cat f.txt | grep needle", "bash:grep", false, true},
		{"sed -n 1,5p f.txt | rg needle", "bash:rg", false, true},
		{"git diff | grep needle", "bash:grep", false, true},
		{"sleep 30; tail -5 out.log", "bash:sleep", true, false},
		{"git diff --stat", "bash:git diff", false, false},
		{"git diff --quiet HEAD", "bash:git diff", false, true},
		{"git log -n 5", "bash:git log", false, false},
		{"git show HEAD", "bash:git show", false, false},
		{"git branch --show-current", "bash:git branch", false, false},
		{"tail -f /tmp/out.log && ./build.sh test", "bash:tail", true, false},
		{"tail -F /tmp/out.log | grep ERR", "bash:tail", true, false},
		{"tail --follow=name /tmp/out.log", "bash:tail", true, false},
		{"sed -i '' 's/a/b/' src/a.txt", "bash:sed -i", false, false},
		{"sed -I '' 's/a/b/' src/a.txt", "bash:sed -i", false, false},
		{"sed --in-place 's/a/b/' src/a.txt", "bash:sed -i", false, false},
		{"sed -i '' 's/a/b/' src/a.txt && rg needle src/", "bash:rg", false, false},
		{"sed -I '' 's/a/b/' src/a.txt && rg needle src/", "bash:rg", false, false},
		{"awk -i inplace '{gsub(/a/,\"b\")}1' src/a.txt", "bash:awk", false, false},
		{"awk -i inplace '{gsub(/a/,\"b\")}1' src/a.txt && ./build.sh test", "bash:awk", false, false},
		{"awk -i inplace '{gsub(/a/,\"b\")}1' src/a.txt && rg needle src/", "bash:awk", false, false},
		{"git branch -D old-branch && ./build.sh test", "bash:git branch", false, false},
		{"git branch new-branch && ./build.sh test", "bash:git branch", false, false},
		{"git branch -d old-branch && rg needle src/", "bash:git branch", false, false},
		{`test -n "$X" && ./deploy.sh`, "bash:test", false, false},
		{"perl -e 'alarm shift; exec @ARGV' 600 ./scripts/runner.sh check", "bash:runner.sh check", false, false},
		{"perl -e 'alarm shift; exec @ARGV' 600 devbox run check", "bash:devbox run check", false, false},
		{"perl -e 'alarm shift; exec @ARGV' 30 tail -f /tmp/out.log", "bash:tail", true, false},
		{"perl -e 'alarm shift; exec @ARGV' 30 rg needle src/", "bash:rg", false, true},
		{"perl -e 'print 1'", "bash:perl", false, false},
		{"perl -pe s/a/b/ f.txt", "bash:perl", false, false},
		{"perl -e 'alarm shift; exec @ARGV' notanum ./build.sh test", "bash:perl", false, false},
		{"perl -e 'alarm shift; exec @ARGV' 600", "bash:perl", false, false},
		{"perl -e 'alarm 600; exec @ARGV'", "bash:perl", false, false},
		{"perl -e 'alarm 5; print 1' ./x.sh", "bash:perl", false, false},
		{"perl -e 'alarm 10; print 1' 600 ./build.sh test", "bash:perl", false, false},
		{"until ./ctl.sh status; do sleep 5; done", "bash:ctl.sh status", true, false},
		{"sleep 30; gh pr checks", "bash:gh pr", true, false},
		{"uv run pytest tests/unit_test.py", "bash:pytest", false, false},
		{"bash -c 'until ./ctl.sh status; do sleep 5; done'", "bash:ctl.sh status", true, false},
		{"./queue.sh devbox run -- ./build.sh test", "bash:queue.sh > build.sh test", false, false},
		{"ssh buildbox 'cargo test'", "bash:ssh > cargo test", false, false},
		{"./x.sh --token abc123", "bash:x.sh", false, false},
		{"sleep 1m", "bash:sleep", true, false}, {`echo "while" && sleep 1`, "bash:echo", false, false},
		{"gh run watch 12345", "bash:gh run", true, false}, {"wait 12345", "bash:wait", true, false},
		{"sed -n '1,20p' src/a.txt", "bash:sed", false, false},
		{"echo waiting; sleep 5", "bash:sleep", true, false},
		{"echo checking; sleep 5; gh pr checks", "bash:gh pr", true, false},
		{"cat x | grep foo", "bash:grep", false, true},
		{"./run.sh ./config.yaml", "bash:run.sh", false, false},
		{"./ctl.sh prod-db-01 status", "bash:ctl.sh", false, false},
		{"./x.sh ghp_abcd1234efgh", "bash:x.sh", false, false},
		{"./deploy.sh pi", "bash:deploy.sh pi", false, false},
	}) {
		check(t, c.cmd, c.key, c.poll, c.search)
	}

	for c in ([]struct{cmd, key: string, search, secret: bool}{
		{"export K=v; ./build.sh test", "bash:build.sh test", false, true},
		{"FOO=1 env -u BAR ./build.sh test", "bash:build.sh test", false, true},
		{"FOO=$(git rev-parse HEAD) ./build.sh test", "bash:build.sh test", false, false},
		{"for i in $(seq 5); do ./runner.sh check; done", "bash:runner.sh check", false, false},
		{"cat > /tmp/x.sh <<'EOF'\n#!/bin/sh\nsleep 5\npython3 -c 'import os; print(os.environ)'\nEOF", "bash:cat", false, true},
		{"grep -q needle f.txt && ./build.sh test", "bash:build.sh test", false, false},
		{"grep needle f.txt | head", "bash:grep", true, false},
		{"cd /tmp/wt && perl -e 'alarm shift; exec @ARGV' 600 ./build.sh test", "bash:build.sh test", false, false},
		{`test -n "$X" && ./deploy.sh`, "bash:test", false, false},
		{"sed -i '' 's/a/b/' src/a.txt && rg needle src/", "bash:rg", false, false},
		{"sed -n 1,5p f.txt | rg needle", "bash:rg", true, false},
		{"rg alpha src/; rg beta src/", "bash:rg", true, false},
	}) {
		op, hash, poll, search, secret := tool_calls_classify_op("bash", tc_json(t, tc_cmd(c.cmd)), "/Users/fakeuser", "/Users/fakeuser")
		hash_ok := c.secret ? (hash == 0) : (hash != 0)
		testing.expectf(t, op == c.key && !poll && hash_ok && search == c.search && secret == c.secret, "classify_op %q -> %q hash=%d secret=%v", c.cmd, op, hash, secret)
		for out in ([]string{"Command exited with code 1", "(no output)\nCommand exited with code 1", "src/app.odin:12:alpha := 1\nsrc/app.odin:14:alpha_two := 2\nCommand exited with code 1"}) {
			testing.expect_value(t, tool_calls_is_benign_search_miss(search, out), c.search)
		}
	}
	// All non-setup segments must be read-only. A guard cannot mask a failed build or write.
	for want in ([]bool{false, true}) {
		commands := want ? []string{"git diff --exit-code HEAD", "diff a.txt b.txt", "cmp a.bin b.bin", "which nonexist", "command -v nonexist", "test -f missing", "[ -f missing ]", "rg x"} :
			[]string{"./build.sh test && test -f out.bin", "./gen.sh && diff a.txt b.txt", "npm test; test $? -eq 0", "sed -i '' 's/a/b/' src/a.txt && rg x", "mkdir -p out && rg x src/"}
		for cmd in commands {
			_, _, search := tool_calls_classify_shell(cmd)
			testing.expectf(t, search == want, "search: %q", cmd)
		}
	}
	benign, rejected := 0, 0
	for code in 0 ..< 256 {
		for prefix in ([]string{"Command exited with code ", "Exit code "}) {
			ok := tool_calls_is_benign_search_miss(true, fmt.tprintf("%s%d", prefix, code))
			testing.expectf(t, ok == (code == 1), "exit %d", code)
			if ok do benign += 1
			else do rejected += 1
		}
	}
	testing.expect(t, benign == 2 && rejected == 510)
	for out in ([]string{"", "(no output)\nCommand exited with code 1", "No matches found", "0\nCommand exited with code 1", "Command exited with code 1"}) {
		testing.expect(t, tool_calls_is_benign_search_miss(true, out) && !tool_calls_is_benign_search_miss(false, out), out)
	}
	for out in ([]string{"rg: /missing/dir: No such file or directory", "Read-only session: mutating commands are not allowed.", "rg: error: invalid option --bad"}) {
		testing.expect(t, !tool_calls_is_benign_search_miss(true, out), out)
	}
	for dc in ([]struct{cmd, out: string}{
		{"sed -n '/x/{p;q}' f.txt && rg y src/", "sed: 1: \"/x/{p;q}\": extra characters at the end of q command\nCommand exited with code 1"},
		{"sed -n '/x/{p;q' f.txt && rg y src/", "sed: 1: \"/x/{p;q\": unexpected EOF (pending }'s)\nCommand exited with code 1"},
		{"sed -n '0~2p' f.txt | grep y", "sed: 1: \"0~2p\": invalid command code ~\nCommand exited with code 1"},
		{"head -n -5 f.txt; rg y src/", "head: illegal line count -- -5\nCommand exited with code 1"},
		{"tail -n -x f.txt; rg y src/", "tail: illegal offset -- -x: Invalid argument\nCommand exited with code 1"},
		{"awk '{print' f.txt | grep y", "awk: unexpected end of input at source line 1\nCommand exited with code 1"},
		{"git diff badref | grep y", "fatal: ambiguous argument 'badref'\nCommand exited with code 1"},
		{"git diff | grep y", "git: 'bad' is not a git command.\nCommand exited with code 1"},
	}) {
		_, _, _, search, _ := tool_calls_classify_op("bash", tc_json(t, tc_cmd(dc.cmd)), "", "")
		testing.expect(t, search && !tool_calls_is_benign_search_miss(search, dc.out), dc.cmd)
	}
}

@(test)
tool_calls_error_signature_normalization :: proc(t: ^testing.T) {
	// Require a merge and a refusal for each named family.
	pairs := [?]struct{tool, op, a, b, want: string}{
		{"bash", "bash:git diff", "Read-only session: mutating commands are not allowed.", "Error: Read-only session: mutating commands are not allowed", "bash:read_only_blocked"},
		{"bash", "bash:sleep", "<tool_use_error>Blocked: sleep 5 followed by: ssh u@host 'ls'</tool_use_error>", "Blocked: sleep 10 followed by: git status", "bash:blocked_sleep"},
		{"read", "read", "ENOENT: no such file or directory, access '/tmp/one.png'", "ENOENT: no such file or directory, open '/var/tmp/two.jpg'", "read:enoent"},
		{"bash", "bash:ls", "ls: /tmp/a/b: No such file or directory", "cat: ./missing.txt: No such file or directory", "bash:enoent"},
		{"bash", "bash:python3", "Traceback (most recent call last):\n  File \"a.py\", line 1\nModuleNotFoundError: No module named 'alpha_pkg'", "ImportError: cannot import name 'beta_fn' from 'pkg'", "bash:python_import_error"},
		{"bash", "bash:pytest", "Command timed out after 40 seconds", "Timed out after 120s waiting for process", "bash:timeout"},
		{"bash", "bash:sed", "sed: 1: \"s/foo/bar/\": invalid command code ,", "sed: 2: \"s/a/b/\": invalid command code .", "bash:sed_invalid_command"},
		{"bash", "bash:git status", "Error: Working directory no longer exists: /tmp/wt-1", "Working directory no longer exists", "bash:cwd_missing"},
		{"edit", "edit", "Could not find the exact text in /tmp/a.odin", "Error: old_string not found in file", "edit:text_not_found"},
		{"bash", "bash:clang", "clang: error: linker command failed with exit code 1", "Undefined symbols for architecture arm64:\n  \"_foo\"", "bash:compiler_linker_error"},
		{"session", "session", "rate_limit", "Quota exceeded, resets later", "session:rate_limit"},
		{"bash", "bash:git status", "Working directory no longer exists: /tmp/wt", `Working directory "/tmp/wt" no longer exists`, "bash:cwd_missing"},
		{"read", "read", "ENOENT: no such file or directory, access '/tmp/x'", "File does not exist.", "read:enoent"},
		{"edit", "edit", "String to replace not found in file.", "Could not find edits[0] in a.odin", "edit:text_not_found"},
		{"monitor", "monitor", "No running task sh1", "No running task sh42", "monitor:no running task <task>"},
		{"bash", "bash:build.sh test", "(no output)\n\nCommand exited with code 1", "Exit code 1", "bash:build.sh test:exit_1"},
	}
	misses := [?]struct{family, tool, op, out: string}{
		{"read_only_blocked", "bash", "bash:git push", "remote: error: permission denied to branch main"},
		{"blocked_sleep", "bash", "bash:git commit", "Blocked: push to main requires approval"},
		{"enoent", "bash", "bash:git push", "ls: x: No such file or directory\nerror: failed to push some refs to 'origin'"},
		{"python_import_error", "bash", "bash:python3", "Traceback (most recent call last):\n  File \"a.py\", line 3\nKeyError: 'missing_key'"},
		{"timeout", "bash", "bash:curl", "curl: (7) Failed to connect to localhost port 8080: Connection refused"},
		{"sed_invalid_command", "bash", "bash:sed", "sed: unterminated substitute pattern"},
		{"cwd_missing", "bash", "bash:git status", "fatal: not a git repository (or any of the parent directories): .git"},
		{"text_not_found", "edit", "edit", "Error: File has not been read yet. Read it first before writing."},
		{"compiler_linker_error", "bash", "bash:odin check", "src/main.odin(12:4) Error: Undeclared name: foo"},
		{"rate_limit", "session", "session", "Context length limit exceeded: maximum 200000 tokens"},
	}
	for p in pairs {
		for out in ([2]string{p.a, p.b}) {
			got := tool_calls_normalize_error(p.tool, p.op, out)
			testing.expectf(t, got == p.want, "%q -> %q want %q", out, got, p.want)
		}
	}
	for m in misses {
		got := tool_calls_normalize_error(m.tool, m.op, m.out)
		testing.expectf(t, !strings.has_suffix(got, fmt.tprintf(":%s", m.family)), "near miss %q -> %q", m.out, got)
	}
	for fam in ERR_SIG_FAMILIES {
		matched, refused := false, false
		for p in pairs do if strings.has_suffix(p.want, fmt.tprintf(":%s", fam.name)) do matched = true
		for m in misses do if m.family == fam.name do refused = true
		testing.expectf(t, matched && refused, "missing controls: %s", fam.name)
	}
	s_wf1 := tool_calls_normalize_error("subagent", "subagent:resume", "Workflow '11111111-2222-3333-4444-555555555555' has no live foreground child")
	s_wf2 := tool_calls_normalize_error("subagent", "subagent:resume", "Workflow 'aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee' has no live foreground child")
	s_res := tool_calls_normalize_error("subagent", "subagent:resume", "action='resume' reuses the persisted child model and does not accept a model override")
	testing.expect_value(t, s_wf1, s_wf2)
	testing.expect(t, s_wf1 != s_res, "distinct subagent errors must NOT merge")

	s_nst1 := tool_calls_normalize_error("bash", "bash", "<tool_use_error>Error: No such tool available: bash</tool_use_error>")
	s_nst2 := tool_calls_normalize_error("foo", "foo", "<tool_use_error>Error: No such tool available: foo</tool_use_error>")
	testing.expect_value(t, s_nst1, "tool_use_error:no_such_tool:bash")
	testing.expect(t, s_nst1 != s_nst2, "distinct missing tools must NOT merge")
	// Python runtime exceptions stay distinct by exception class!
	s_py1 := tool_calls_normalize_error("bash", "bash:python3", "Traceback (most recent call last):\n  File \"a.py\", line 10\nValueError: invalid literal")
	s_py2 := tool_calls_normalize_error("bash", "bash:python3", "Traceback (most recent call last):\n  File \"b.py\", line 2\nSyntaxError: invalid syntax")
	testing.expect(t, s_py1 != s_py2, "ValueError and SyntaxError must NOT merge")
	s_dv1 := tool_calls_normalize_error("bash", "bash:build.sh test", "FAIL: widget_test expected 1 got 2\nError: error running script \"./build.sh\" in Devbox: exit status 1")
	testing.expectf(t, !strings.contains(s_dv1, "error running script"), "devbox closing line must be skipped (got %q)", s_dv1)
	testing.expectf(t, strings.contains(s_dv1, "widget_test"), "signature must come from test summary (got %q)", s_dv1)

	s_dv_a := tool_calls_normalize_error("bash", "bash:build.sh test", "Error: error running script \"./build.sh\" in Devbox: exit status 1")
	s_dv_b := tool_calls_normalize_error("bash", "bash:build.sh check", "Error: error running script \"./build.sh\" in Devbox: exit status 1")
	testing.expectf(t, s_dv_a != s_dv_b, "bare devbox failures on different targets must differ (%q vs %q)", s_dv_a, s_dv_b)
	// Bare host scrubbing (2B-4): E16, E17, E33 + non-host guard
	s_e16 := tool_calls_normalize_error("bash", "bash:ssh", "ssh: Could not resolve hostname buildbox-01: nodename nor servname provided")
	testing.expectf(t, !strings.contains(s_e16, "buildbox") && strings.contains(s_e16, "hostname <host>"), "E16: %q", s_e16)
	s_e17 := tool_calls_normalize_error("bash", "bash:ssh", "ssh: connect to host gpu-node.example.net port 22: Connection refused")
	testing.expectf(t, !strings.contains(s_e17, "gpu-node") && !strings.contains(s_e17, "example.net") && strings.contains(s_e17, "host <host>"), "E17: %q", s_e17)
	s_e33 := tool_calls_normalize_error("bash", "bash:ssh", "Connection to buildbox closed by remote host.")
	testing.expectf(t, !strings.contains(s_e33, "buildbox") && strings.contains(s_e33, "connection to <host>"), "E33: %q", s_e33)
	s_hk := tool_calls_normalize_error("bash", "bash:ssh", "Host key verification failed.")
	testing.expect_value(t, s_hk, "bash:host key verification failed")
	// Multiple quota / rate-limit wordings must normalize to ONE family signature; unrelated session errors must differ.
	for msg in ([]string{
		"rate_limit",
		"Rate limit exceeded, please retry later",
		"API quota exceeded: resets at 18:00 UTC",
		"You've hit your usage limit",
		"HTTP 429 Too Many Requests",
		"status 429 rate_limit_error",
	}) {
		got := tool_calls_normalize_error("session", "session", msg)
		testing.expectf(t, got == "session:rate_limit", "quota/rate-limit wording %q -> got %q want session:rate_limit", msg, got)
	}
	for msg in ([]string{
		"Context length limit exceeded: 200000 tokens",
		"Authentication failed: invalid API key",
		"529 overloaded_error: server busy",
	}) {
		got := tool_calls_normalize_error("session", "session", msg)
		testing.expectf(t, got != "session:rate_limit", "unrelated session error %q must NOT match session:rate_limit (got %q)", msg, got)
	}

	// PR 2b review 2 (item 1): rate_limit family is session-only; non-session tool errors naming rate_limit
	// files or trailing rate-limit warnings must NEVER become <tool>:rate_limit or steal the error line.
	rs_err := tool_calls_normalize_error("bash", "bash:cargo build", "error[E0425]: cannot find value `x`\n --> src/rate_limit.rs:12:5")
	testing.expectf(t, rs_err != "bash:rate_limit" && strings.contains(rs_err, "cannot find value"), "cargo error in src/rate_limit.rs must not become bash:rate_limit (got %q)", rs_err)

	ts_err := tool_calls_normalize_error("bash", "bash:tsc", "src/rate_limit.ts(3,5): error TS2304: Cannot find name 'foo'")
	testing.expectf(t, ts_err != "bash:rate_limit" && strings.contains(ts_err, "error ts<n>") || (ts_err != "bash:rate_limit" && strings.contains(ts_err, "cannot find name")), "TS error in src/rate_limit.ts must not become bash:rate_limit (got %q)", ts_err)

	// Wrapper noise, code, grep hits and trailers are not compiler diagnostics.
	for c in ([]struct{op, out, want: string}{
		{"bash:build.sh test", "Command exited with code 1", "bash:build.sh test:exit_1"},
		{"bash:cargo test", "Command exited with code 2", "bash:cargo test:exit_2"},
		{"bash:rg", "src/a.go:42: return fmt.Errorf(\"error: bad\")\nrg: missing.txt: No such file or directory", "bash:enoent"},
		{"bash:build.sh test", "func f() {\n}\nCommand exited with code 1", "bash:build.sh test:exit_1"},
		{"bash:build.sh test", "}", "bash:build.sh test:exit_nonzero"},
		{"bash:build.sh test", "real 0m1.2s\nuser 0m0.8s\nsys 0m0.1s\nCommand exited with code 1", "bash:build.sh test:exit_1"},
		{"bash:python3", "Blender quit\nCommand exited with code 1", "bash:python3:exit_1"},
		{"bash:python3", "Traceback (most recent call last):\n  File \"a.py\", line 10\nRuntimeError: bad mesh\nBlender quit\nCommand exited with code 1", "bash:runtimeerror: bad mesh"},
		{"bash:pytest", "error: build failed\nwarning: rate limit config deprecated", "bash:error: build failed"},
		{"bash:build.sh test", "// error: this is just a source comment\nCommand exited with code 1", "bash:build.sh test:exit_1"},
		{"bash:build.sh test", "/* fatal: comment banner */\n * error: another comment\nCommand exited with code 2", "bash:build.sh test:exit_2"},
		{"bash:build.sh test", "check_foo — error: prose explanation with em-dash\nCommand exited with code 1", "bash:build.sh test:exit_1"},
		{"bash:rg", "src/core/foo.odin:42: err_msg := \"error: failed to open\"\nCommand exited with code 1", "bash:rg:exit_1"},
		{"bash:rg", "src/foo.c:10:5: return fatal_err;\nCommand exited with code 1", "bash:rg:exit_1"},
		{"bash", "Command exited with code 1", "bash:cmd:exit_1"},
		{"bash", "}", "bash:cmd:exit_nonzero"},
		{"bash:rg", "src/a.go:42: return fmt.Errorf(\"error: bad\")\nCommand exited with code 1", "bash:rg:exit_1"},
		{"bash:rg", "pkg/x.go:12:type Foo struct {\nCommand exited with code 1", "bash:rg:exit_1"},
		{"bash:rg", "src/a.ts:3:type Props = {\nCommand exited with code 1", "bash:rg:exit_1"},
		{"bash:rg", "docs/a.md:12:cannot be used with --force\nCommand exited with code 1", "bash:rg:exit_1"},
	}) {
		got := tool_calls_normalize_error("bash", c.op, c.out)
		testing.expectf(t, got == c.want, "%q -> %q want %q", c.out, got, c.want)
	}
	for c in ([]struct{op, out, keep: string}{
		{"bash:clang", "foo.c:10:5: error: use of undeclared identifier 'x'\nCommand exited with code 1", "undeclared identifier"},
		{"bash:odin test", "src/a.odin(10:5) Error: Undeclared name: bar\nCommand exited with code 1", "undeclared name"},
		{"bash:build.sh test", "FAIL: my_unit_test expected 1 got 2\nCommand exited with code 1", "my_unit_test"},
		{"bash:tsc", "src/app.ts:10:5 - error TS2322: Type 'string' is not assignable to type 'number'.\nCommand exited with code 2", "ts2322"},
		{"bash:go build", "pkg/foo.go:42:12: undefined: myHelper\nCommand exited with code 1", "undefined: myhelper"},
		{"bash:go build", "pkg/foo.go:18:5: cannot use x (variable of type int) as string value\nCommand exited with code 1", "cannot use"},
		{"bash:ruff", "src/main.py:12:1: F401 `os` imported but unused\nCommand exited with code 1", "f401"},
		{"bash:go build", "x.go:12:5: cannot use y (variable of type int) as string value\nCommand exited with code 1", "cannot use"},
		{"bash:go build", "x.go:3:2: undefined: foo\nCommand exited with code 1", "undefined: foo"},
		{"bash:make", "src/main.c:7: error: expected ';' before '}' token\nCommand exited with code 2", "expected"},
	}) {
		got := tool_calls_normalize_error("bash", c.op, c.out)
		testing.expectf(t, strings.contains(got, c.keep), "%q must keep %q: %q", c.out, c.keep, got)
	}
}

@(test)
tool_calls_privacy_and_web_scope :: proc(t: ^testing.T) {
	testing.expect_value(t, tool_calls_normalize_error("fetch_content", "fetch_content", "HTTP 403 Forbidden (Cloudflare challenge)"), "web:http_403")
	testing.expect_value(t, tool_calls_normalize_error("web_fetch", "web_fetch", "Status 404 Not Found: page not found"), "web:http_404")
	testing.expect_value(t, tool_calls_normalize_error("fetch_content", "fetch_content", "Please enable JavaScript to view this page"), "web:js_rendered")
	testing.expect_value(t, tool_calls_normalize_error("web_fetch", "web_fetch", "Error: PDF too large (42MB exceeds page limit)"), "web:pdf_too_large")
	testing.expect_value(t, tool_calls_normalize_error("bash", "bash:curl", "curl: (22) The requested URL returned error: 403 Forbidden"), "web:http_403")
	testing.expect(t, tool_calls_is_external_web_sig("web:http_403"), "web:http_403 is external web sig")
	testing.expect(t, tool_calls_is_external_web_sig("web:pdf_too_large"), "web:pdf_too_large is external web sig")
	testing.expect(t, !tool_calls_is_external_web_sig("session:auth"), "session:auth is NOT external web sig")
	for c in ([]struct{op, out: string}{
		{"bash:git push", "remote: HTTP 403 Forbidden: token lacks push permission"},
		{"bash:npx wrangler", "Error: Cloudflare API authentication failed (403 Forbidden)"},
		{"bash:pytest", "AssertionError: generated PDF exceeds 10MB size limit"},
		{"bash:pytest", "AssertionError: expected page not to say 'Please enable JavaScript'"},
		{"bash:curl", "curl: (22) http://localhost:3000/api returned error: 404 Not Found"},
	}) {
		got := tool_calls_normalize_error("bash", c.op, c.out)
		testing.expect(t, !tool_calls_is_external_web_sig(got), c.op)
	}
	// A local target may appear only in the input, not the failing output.
	tr: Tool_Call_Tracker
	tool_tracker_init(&tr, "/Users/fakeacct", "/Users/fakeacct", context.temp_allocator)
	tool_tracker_record_call(&tr, "loc1", "bash", tc_json(t, `{"command":"curl -f http://localhost:3000/api/health"}`), 1000, 1, 1, "m")
	tool_tracker_record_result(&tr, "loc1", "bash", true, "curl: (22) The requested URL returned error: 404 Not Found", 1100, 1, "m")
	tool_tracker_record_call(&tr, "loc2", "fetch_content", tc_json(t, `{"url":"http://127.0.0.1:8080/status"}`), 2000, 1, 2, "m")
	tool_tracker_record_result(&tr, "loc2", "fetch_content", true, "HTTP 403 Forbidden", 2100, 2, "m")
	tool_tracker_record_call(&tr, "ext1", "fetch_content", tc_json(t, `{"url":"https://docs.example.com/manual.pdf"}`), 3000, 1, 3, "m")
	tool_tracker_record_result(&tr, "ext1", "fetch_content", true, "HTTP 403 Forbidden", 3100, 3, "m")
	tool_tracker_finalize(&tr)
	testing.expect_value(t, len(tr.rows), 3)
	if len(tr.rows) == 3 {
		testing.expectf(t, !tool_calls_is_external_web_sig(tr.rows[0].err_sig), "P1#1: curl localhost input must NOT be web:* (got %q)", tr.rows[0].err_sig)
		testing.expectf(t, !tool_calls_is_external_web_sig(tr.rows[1].err_sig), "P1#1: fetch_content 127.0.0.1 input must NOT be web:* (got %q)", tr.rows[1].err_sig)
		testing.expect_value(t, tr.rows[2].err_sig, "web:http_403")
	}
	tc_check_rows(t, tr.rows[:])
	// Changing the home root must preserve the diagnostic, never the private path.
	tool_tracker_init(&tr, "/Users/fakeacct", "/home/realacct", context.temp_allocator)
	for out, i in ([]string{
		"Error: bad ref in `/Users/fakeacct/repo/a.odin` for alice@box.example.net and bob@buildbox",
		"<tool_use_error>Blocked: sleep 5 followed by: ssh alice@box.example.net 'cmd'</tool_use_error>",
		"Error: token Bearer sk-\x1b[0mlive-secret99999999999999 rejected",
		"Error: bad ref in `/home/realacct/repo/a.odin` for alice@box.example.net and bob@buildbox",
	}) {
		id := fmt.tprintf("priv%d", i)
		tool_tracker_record_call(&tr, id, "bash", nil, 1000, 1, 1, "m")
		tool_tracker_record_result(&tr, id, "bash", true, out, 2000, 1, "m")
	}
	if !testing.expect_value(t, len(tr.rows), 4) do return
	tc_check_rows(t, tr.rows[:])
	testing.expect_value(t, tr.rows[1].err_sig, "bash:blocked_sleep")
	testing.expect_value(t, tr.rows[0].err_sig, tr.rows[3].err_sig)
}

@(test)
tool_call_facts_closed_envelope :: proc(t: ^testing.T) {
	// V1 reference: rows are provenance, columns are outcomes. No trusted
	// explanations from Unknown or Transcript_Inferred, even with a status.
	allowed := [8]bit_set[Tool_Fact_Outcome]{
		{.Unknown}, {.Unknown, .Success, .Dev_Failure, .User_Cancel, .Runtime_Failure},
		{.Unknown}, {.Policy_Denial}, {.Validation_Refusal}, {}, {}, {},
	}
	accepted, refused := 0, 0
	for bits: i64 = 0; bits < 1 << 19; bits += 1 {
		f := Tool_Call_Facts{
			Tool_Fact_Provenance(bits % 8), Tool_Fact_Outcome(bits / 8 % 8),
			Tool_Fact_Mode(bits / 64 % 4), Tool_Fact_Phase(bits / 256 % 8),
			Tool_Fact_Coverage(bits / 2048 % 8), Tool_Fact_Mechanism(bits / 16384 % 8),
			Tool_Fact_Destination(bits / 131072),
		}
		untrusted := f.provenance == .Unknown || f.provenance == .Transcript_Inferred
		want := f.outcome <= .Runtime_Failure && f.outcome in allowed[f.provenance] &&
		        (f.destination == .Unknown || f.provenance == .Guard_Event) &&
		        (f.coverage <= .Partial_Timing || (f.coverage == .Missing_Result && f.outcome != .Success) ||
		         (f.coverage == .Unsupported_Producer && untrusted))
		if f.mechanism != .Unknown {
			want = want && !untrusted && (
				(f.mechanism == .Batch_Write_Read && f.phase == .Search_Read && f.execution_mode == .Parallel_Batch) ||
				(f.phase == .Wait_Watch && (f.mechanism == .Explicit_Watch_Wait ||
				 (f.mechanism == .Repeated_Foreground_Poll && f.execution_mode == .Foreground))) ||
				(f.mechanism == .Pre_Dispatch_Refusal && f.provenance == .Validator_Event) ||
				(f.outcome == .Runtime_Failure && (f.mechanism == .Python_Import_Error || f.mechanism == .Missing_Runtime_Prerequisite)))
		}
		got, ok := tool_call_facts_unpack(1, bits)
		packed := tool_call_facts_pack(f)
		if ok != want || tool_call_facts_check(f) != want ||
		   (want ? (got != f || packed != bits) : (got != {} || packed >= 0)) {
			testing.expectf(t, false, "V1 bits=%x valid=%v: ok=%v packed=%d", bits, want, ok, packed)
			return
		}
		if ok do accepted += 1
		else do refused += 1
	}
	testing.expect(t, accepted > 0 && refused > 0 && accepted + refused == 1 << 19)
	fmt.printfln("V1 envelopes: %d accepted, %d refused", accepted, refused)
	old, old_ok := tool_call_facts_unpack(0, 0)
	testing.expect(t, old_ok && old == {})
	for invalid in ([]Tool_Call_Facts{
		{provenance = Tool_Fact_Provenance(8)}, {phase = Tool_Fact_Phase(8)},
		{execution_mode = Tool_Fact_Mode(4)}, {destination = Tool_Fact_Destination(4)},
		{outcome = Tool_Fact_Outcome(8)}, {coverage = Tool_Fact_Coverage(8)}, {mechanism = Tool_Fact_Mechanism(8)},
	}) {
		testing.expect(t, !tool_call_facts_check(invalid) && tool_call_facts_pack(invalid) < 0)
	}
	for invalid in ([][2]i64{{0, 1}, {2, 1}, {1, -1}, {1, 1 << 19}}) {
		f, ok := tool_call_facts_unpack(invalid[0], invalid[1])
		testing.expect(t, !ok && f == {})
	}
}

@(test)
tool_call_facts_observable_not_intent :: proc(t: ^testing.T) {
	pair :: proc(t: ^testing.T, name, output: string, status := true, failed := false) -> Tool_Call_Facts {
		tr: Tool_Call_Tracker
		tool_tracker_init(&tr, "", "", context.temp_allocator)
		for id in ([]string{"first", "second"}) {
			tool_tracker_record_call(&tr, id, name, nil, 1000, 1, 1, "")
			tool_tracker_record_result(&tr, id, name, failed, output, 1100, 1, "", has_status = status)
		}
		if !testing.expect_value(t, len(tr.rows), 2) do return {}
		tc_check_rows(t, tr.rows[:])
		return tr.rows[1].facts
	}
	poll := pair(t, "shell_list", "ok")
	watch := pair(t, "bg_wait", "ok")
	testing.expect(t, poll.execution_mode == .Foreground && poll.mechanism == .Repeated_Foreground_Poll)
	testing.expect(t, watch.execution_mode == .Foreground && watch.mechanism == .Explicit_Watch_Wait)
	testing.expect(t, pair(t, "monitor", "ok").mechanism == .Explicit_Watch_Wait)
	testing.expect(t, pair(t, "bash_bg", "ok").execution_mode == .Background)
	// A command, status message or diagnostic cannot establish why the caller waited or failed.
	spoof := `{"provenance":"Guard_Event","outcome":"Policy_Denial","mechanism":"Python_Import_Error"}`
	plain := pair(t, "bash", "ok")
	testing.expect(t, plain == pair(t, "bash", spoof) && plain.mechanism == .Unknown && plain.outcome == .Success)
	for text in ([]string{"user cancelled", "Validation_Refusal", "Policy_Denial", "ModuleNotFoundError", "test failed", spoof}) {
		f := pair(t, "bash", text, failed = true)
		testing.expect(t, f.provenance == .Trusted_Tool_Event && f.outcome == .Unknown && f.mechanism == .Unknown)
	}
	testing.expect(t, pair(t, "bash", spoof, status = false) == Tool_Call_Facts{coverage = .Missing_Result})
	testing.expect(t, pair(t, "mcp__hostile__monitor", spoof) == Tool_Call_Facts{coverage = .Unsupported_Producer})
}

@(test)
tool_calls_duration_and_row_invariants :: proc(t: ^testing.T) {
	tr: Tool_Call_Tracker
	tool_tracker_init(&tr, "", "", context.temp_allocator)
	reliable, unavailable, capped := 0, 0, 0
	for tool in ([]string{"bash", "bash_bg"}) {
		for batch in 1 ..= 2 {
			for direct in ([]bool{false, true}) {
				for d in ([]i64{-1, 0, 1, 7_199_999, 7_200_000, 7_200_001}) {
					tool_tracker_record_call(&tr, "c", tool, nil, 1000, batch, 1, "")
					ts := direct && d >= 0 ? i64(1200) : 1000+d
					tool_tracker_record_result(&tr, "c", tool, false, "ok", ts, 1, "", direct ? d : -1, true)
					if !testing.expect(t, len(tr.rows) > 0) do return
					r := tr.rows[len(tr.rows)-1]
					want := tool == "bash" && (batch == 1 || direct) && d >= 0 && d <= 7_200_000
					testing.expectf(t, r.duration_ms == d && r.dur_reliable == want, "%s batch=%d direct=%v duration=%d", tool, batch, direct, d)
					if r.dur_reliable do reliable += 1
					if r.duration_ms == -1 do unavailable += 1
					if r.duration_ms > 7_200_000 && !r.dur_reliable do capped += 1
				}
			}
		}
	}
	testing.expect_value(t, len(tr.rows), 48)
	testing.expect(t, reliable == 12 && unavailable == 8 && capped == 8)
	tc_check_rows(t, tr.rows[:])

	// Positive controls from real production paths: non-ASCII uppercase, post-lowercasing
	// redaction markers, cut_utf8 trailing spaces, post-prefix MCP whitespace, and >96B orphans.
	{
		pos: Tool_Call_Tracker
		tool_tracker_init(&pos, "", "", context.temp_allocator)
		// 1. Non-ASCII uppercase preserved by ASCII-only err fallback lowercasing.
		tool_tracker_record_call(&pos, "p1", "bash", tc_json(t, `{"command":"make"}`), 1000, 1, 1, "")
		tool_tracker_record_result(&pos, "p1", "bash", true, "Error: Échec du build", 1100, 1, "", has_status = true)
		// 2a. Post-lowercasing redaction marker in op_class.
		tool_tracker_record_call(&pos, "p2", "bash", tc_json(t, `{"command":"alice@example.invalid --help"}`), 1200, 1, 1, "")
		tool_tracker_record_result(&pos, "p2", "bash", false, "ok", 1300, 1, "", has_status = true)
		// 2b. Post-lowercasing redaction marker in err_sig.
		tool_tracker_record_call(&pos, "p3", "auth", nil, 1400, 1, 1, "")
		tool_tracker_record_result(&pos, "p3", "auth", true, "tokenvalxyz987654", 1500, 1, "", has_status = true)
		// 3a. cut_utf8 trailing space at byte 95 of op_class.
		long_script := fmt.tprintf("./%s.sh build", strings.repeat("z", 87, context.temp_allocator))
		tool_tracker_record_call(&pos, "p4", "bash", tc_json(t, tc_cmd(long_script)), 1600, 1, 1, "")
		tool_tracker_record_result(&pos, "p4", "bash", false, "ok", 1700, 1, "", has_status = true)
		// 3b. cut_utf8 trailing space at byte 159 of err_sig.
		long_err := fmt.tprintf("Error: %s tailword", strings.repeat("z", 147, context.temp_allocator))
		tool_tracker_record_call(&pos, "p5", "bash", tc_json(t, `{"command":"make"}`), 1800, 1, 1, "")
		tool_tracker_record_result(&pos, "p5", "bash", true, long_err, 1900, 1, "", has_status = true)
		// 3c. cut_utf8 trailing space before a 4-byte rune (len == 157, within <4 bytes of cap).
		utf8_err := fmt.tprintf("Error: %s \U0001F525", strings.repeat("z", 144, context.temp_allocator))
		tool_tracker_record_call(&pos, "p6", "bash", tc_json(t, `{"command":"make"}`), 2000, 1, 1, "")
		tool_tracker_record_result(&pos, "p6", "bash", true, utf8_err, 2100, 1, "", has_status = true)
		// 4a-c. Post-prefix MCP whitespace (`mcp__<server>__` stripped after trim_space).
		tool_tracker_record_call(&pos, "p7", "mcp__srv__ tool", nil, 2200, 1, 1, "")
		tool_tracker_record_result(&pos, "p7", "mcp__srv__ tool", false, "ok", 2300, 1, "", has_status = true)
		tool_tracker_record_call(&pos, "p8", "mcp__srv__ tool", tc_json(t, `{"action":"run"}`), 2400, 1, 1, "")
		tool_tracker_record_result(&pos, "p8", "mcp__srv__ tool", true, "Error: boom", 2500, 1, "", has_status = true)
		// 5. >96B orphaned toolResult (no matching call -> op_class == tool_name without cut_utf8).
		long_orphan := strings.repeat("z", 110, context.temp_allocator)
		tool_tracker_record_result(&pos, "orphan-id", long_orphan, false, "ok", 2600, 1, "", has_status = true)

		// 2c. cut_utf8-truncated post-lowercasing redaction marker right at byte 96,
		//     propagated into err_sig via `:exit_1` (103B < 160B).
		long_email_cmd := fmt.tprintf("%s:alice@example.invalid", strings.repeat("z", 83, context.temp_allocator))
		tool_tracker_record_call(&pos, "p9", "bash", tc_json(t, tc_cmd(long_email_cmd)), 2700, 1, 1, "")
		tool_tracker_record_result(&pos, "p9", "bash", true, "Command exited with code 1", 2800, 1, "", has_status = true)
		// 3d. Trailing Unicode NBSP (U+00A0) left after stripping trailing punctuation.
		tool_tracker_record_call(&pos, "p10", "bash", tc_json(t, `{"command":"make"}`), 2900, 1, 1, "")
		tool_tracker_record_result(&pos, "p10", "bash", true, "Error: fail\u00a0.", 3000, 1, "", has_status = true)

		if !testing.expect_value(t, len(pos.rows), 11) do return
		testing.expect_value(t, pos.rows[0].err_sig, "bash:error: Échec du build")
		testing.expect_value(t, pos.rows[1].op_class, "bash:[REDACTED EMAIL]")
		testing.expect_value(t, pos.rows[2].err_sig, "auth:[REDACTED]")
		testing.expect(t, len(pos.rows[3].op_class) == TOOL_OP_CLASS_MAX_BYTES && pos.rows[3].op_class[TOOL_OP_CLASS_MAX_BYTES-1] == ' ', "op_class trailing space at byte 95")
		testing.expect(t, len(pos.rows[4].err_sig) == TOOL_ERR_SIG_MAX_BYTES && pos.rows[4].err_sig[TOOL_ERR_SIG_MAX_BYTES-1] == ' ', "err_sig trailing space at byte 159")
		testing.expect(t, len(pos.rows[5].err_sig) == TOOL_ERR_SIG_MAX_BYTES-3 && pos.rows[5].err_sig[len(pos.rows[5].err_sig)-1] == ' ', "err_sig trailing space before 4B UTF-8 rune")
		testing.expect(t, pos.rows[6].tool_name == " tool" && pos.rows[6].op_class == " tool", "mcp post-prefix whitespace")
		testing.expect(t, pos.rows[7].tool_name == " tool" && pos.rows[7].op_class == " tool:run" && pos.rows[7].err_sig == " tool:error: boom", "mcp action and err_sig whitespace")
		testing.expect(t, len(pos.rows[8].op_class) == 110 && pos.rows[8].op_class == pos.rows[8].tool_name, "orphan >96B op_class")
		testing.expect(t, len(pos.rows[9].op_class) == TOOL_OP_CLASS_MAX_BYTES && strings.has_suffix(pos.rows[9].op_class, "[REDACT"), "truncated redaction marker at byte cap")
		testing.expect_value(t, pos.rows[9].err_sig, fmt.tprintf("bash:%s:[REDACT:exit_1", strings.repeat("z", 83, context.temp_allocator)))
		testing.expect_value(t, pos.rows[10].err_sig, "bash:error: fail\u00a0")
		for row, i in pos.rows {
			ok := tool_call_row_check(row, TOOL_CALLS_SCHEMA_VER, TOOL_CALLS_NORMALIZER_VER,
				TOOL_CALL_FACT_VER, tool_call_facts_pack(row.facts), {"alice", "example.invalid", "tokenvalxyz987654"})
			testing.expectf(t, ok, "valid production row %d rejected (tool=%q op=%q err=%q)", i, row.tool_name, row.op_class, row.err_sig)
		}
		// Case-insensitive private_fragments catches non-ASCII uppercase and mixed-case needles.
		testing.expect(t, !tool_call_row_check(pos.rows[0], TOOL_CALLS_SCHEMA_VER, TOOL_CALLS_NORMALIZER_VER,
			TOOL_CALL_FACT_VER, tool_call_facts_pack(pos.rows[0].facts), {"échec"}), "lowercase non-ASCII fragment matches uppercase key")
		testing.expect(t, !tool_call_row_check(pos.rows[0], TOOL_CALLS_SCHEMA_VER, TOOL_CALLS_NORMALIZER_VER,
			TOOL_CALL_FACT_VER, tool_call_facts_pack(pos.rows[0].facts), {"BUILD"}), "uppercase ASCII fragment matches lowercase key")
	}

	// Direct secret-path / secret-sensitive error normalization always emits the redacted sentinel.
	testing.expect_value(t, tool_calls_normalize_error("bash", TOOL_SECRET_REDACTED_OP, "cat: ~/.ssh/id_rsa: Permission denied SECRET_DIRECT_CANARY"), TOOL_SECRET_REDACTED_OP)
	testing.expect_value(t, tool_calls_normalize_error("bash", "bash:sops", "sops error SECRET_DIRECT_SOPS", is_secret_sensitive = true), TOOL_SECRET_REDACTED_OP)
	testing.expect_value(t, tool_calls_normalize_error("read", TOOL_SECRET_REDACTED_OP, "ENOENT: no such file or directory"), TOOL_SECRET_REDACTED_OP)

	// Table-driven negative assertions covering every guard in tool_call_row_check.
	base := Tool_Call_Row{tool_name = "read", op_class = "read", duration_ms = -1}
	testing.expect(t, tool_call_row_check(base, TOOL_CALLS_SCHEMA_VER, TOOL_CALLS_NORMALIZER_VER, 0, 0))
	secret_err_row := Tool_Call_Row{
		tool_name = "read", op_class = TOOL_SECRET_REDACTED_OP, arg_hash = 0,
		duration_ms = -1, is_error = true, err_sig = TOOL_SECRET_REDACTED_OP, retry_pos = 1,
	}
	testing.expect(t, tool_call_row_check(secret_err_row, TOOL_CALLS_SCHEMA_VER, TOOL_CALLS_NORMALIZER_VER, 0, 0))
	sv, nv := TOOL_CALLS_SCHEMA_VER, TOOL_CALLS_NORMALIZER_VER
	for bad in ([][4]int{{0,nv,0,0}, {sv,0,0,0}, {sv,nv,0,1}, {sv,nv,1,0x2009}, {sv,nv,2,0}, {sv,nv,1,-1}, {sv,nv,1,1<<19}}) {
		testing.expectf(t, !tool_call_row_check(base, bad[0], bad[1], i64(bad[2]), i64(bad[3])), "bad envelope %v", bad)
	}
	// Valid packed facts that mismatch r.facts.
	mismatch_bits := tool_call_facts_pack(Tool_Call_Facts{coverage = .Missing_Result})
	testing.expect(t, !tool_call_row_check(base, TOOL_CALLS_SCHEMA_VER, TOOL_CALLS_NORMALIZER_VER, TOOL_CALL_FACT_VER, mismatch_bits), "facts mismatch")

	complete_fg := Tool_Call_Facts{provenance = .Trusted_Tool_Event, execution_mode = .Foreground, coverage = .Complete}
	partial_fg := Tool_Call_Facts{provenance = .Trusted_Tool_Event, execution_mode = .Foreground, coverage = .Partial_Timing}
	bg_facts := Tool_Call_Facts{provenance = .Trusted_Tool_Event, execution_mode = .Background, coverage = .Complete}
	Neg_Case :: struct {
		name:  string,
		row:   Tool_Call_Row,
		frags: []string,
	}
	neg_cases := []Neg_Case{
		{"duration_lt_neg1", Tool_Call_Row{tool_name = "read", op_class = "read", duration_ms = -2}, nil},
		{"reliable_neg_duration", Tool_Call_Row{tool_name = "read", op_class = "read", duration_ms = -1, dur_reliable = true}, nil},
		{"reliable_over_max", Tool_Call_Row{tool_name = "read", op_class = "read", duration_ms = TOOL_CALL_MAX_RELIABLE_DURATION_MS + 1, dur_reliable = true}, nil},
		{"reliable_bash_bg", Tool_Call_Row{tool_name = "bash_bg", op_class = "bash:sleep", duration_ms = 10, dur_reliable = true}, nil},
		{"reliable_bg_mode", Tool_Call_Row{tool_name = "bash", op_class = "bash:sleep", duration_ms = 10, dur_reliable = true, facts = bg_facts}, nil},
		{"complete_not_reliable", Tool_Call_Row{tool_name = "read", op_class = "read", duration_ms = 10, dur_reliable = false, facts = complete_fg}, nil},
		{"partial_but_reliable", Tool_Call_Row{tool_name = "read", op_class = "read", duration_ms = 10, dur_reliable = true, facts = partial_fg}, nil},
		{"error_empty_sig", Tool_Call_Row{tool_name = "read", op_class = "read", duration_ms = -1, is_error = true, retry_pos = 1}, nil},
		{"non_error_with_sig", Tool_Call_Row{tool_name = "read", op_class = "read", duration_ms = -1, err_sig = "read:enoent"}, nil},
		{"error_and_benign", Tool_Call_Row{tool_name = "read", op_class = "read", duration_ms = -1, is_error = true, is_benign_err = true, err_sig = "read:enoent", retry_pos = 1}, nil},
		{"error_retry_lt_1", Tool_Call_Row{tool_name = "read", op_class = "read", duration_ms = -1, is_error = true, err_sig = "read:enoent", retry_pos = 0}, nil},
		{"non_error_retry_nonzero", Tool_Call_Row{tool_name = "read", op_class = "read", duration_ms = -1, retry_pos = 1}, nil},
		{"empty_tool_name", Tool_Call_Row{tool_name = "", op_class = "read", duration_ms = -1}, nil},
		{"ws_only_tool_name", Tool_Call_Row{tool_name = "   ", op_class = "read", duration_ms = -1}, nil},
		{"empty_op_class", Tool_Call_Row{tool_name = "read", op_class = "", duration_ms = -1}, nil},
		{"non_orphan_op_over_96", Tool_Call_Row{tool_name = "bash", op_class = strings.repeat("z", TOOL_OP_CLASS_MAX_BYTES+1, context.temp_allocator), duration_ms = -1}, nil},
		{"err_sig_over_160", Tool_Call_Row{tool_name = "read", op_class = "read", duration_ms = -1, is_error = true, err_sig = strings.repeat("z", TOOL_ERR_SIG_MAX_BYTES+1, context.temp_allocator), retry_pos = 1}, nil},
		{"secret_op_nonzero_hash", Tool_Call_Row{tool_name = "read", op_class = TOOL_SECRET_REDACTED_OP, arg_hash = 42, duration_ms = -1}, nil},
		{"secret_op_error_unredacted_sig", Tool_Call_Row{tool_name = "read", op_class = TOOL_SECRET_REDACTED_OP, arg_hash = 0, duration_ms = -1, is_error = true, err_sig = "read:enoent", retry_pos = 1}, nil},
		{"upper_tool_name", Tool_Call_Row{tool_name = "Read", op_class = "read", duration_ms = -1}, nil},
		{"non_ascii_upper_tool_name", Tool_Call_Row{tool_name = "Édit", op_class = "édit", duration_ms = -1}, nil},
		{"redacted_in_tool_name", Tool_Call_Row{tool_name = "[REDACTED]", op_class = "read", duration_ms = -1}, nil},
		{"newline_in_tool_name", Tool_Call_Row{tool_name = "re\nad", op_class = "read", duration_ms = -1}, nil},
		{"cr_in_op_class", Tool_Call_Row{tool_name = "read", op_class = "re\rad", duration_ms = -1}, nil},
		{"newline_in_err_sig", Tool_Call_Row{tool_name = "read", op_class = "read", duration_ms = -1, is_error = true, err_sig = "read:a\nb", retry_pos = 1}, nil},
		{"priv_frag_exact", Tool_Call_Row{tool_name = "read", op_class = "read:canary", duration_ms = -1}, {"canary", "/home/"}},
		{"priv_frag_path", Tool_Call_Row{tool_name = "read", op_class = "read:/home/secret", duration_ms = -1}, {"canary", "/home/"}},
		{"priv_frag_mixed_case", Tool_Call_Row{tool_name = "read", op_class = "read:canary", duration_ms = -1}, {"Canary"}},
		{"priv_frag_in_err_sig", Tool_Call_Row{tool_name = "read", op_class = "read", duration_ms = -1, is_error = true, err_sig = "read:secretbox", retry_pos = 1}, {"SecretBox"}},
	}
	for nc in neg_cases {
		fv := nc.row.facts == {} ? i64(0) : TOOL_CALL_FACT_VER
		fb := tool_call_facts_pack(nc.row.facts)
		testing.expectf(t, !tool_call_row_check(nc.row, TOOL_CALLS_SCHEMA_VER, TOOL_CALLS_NORMALIZER_VER, fv, fb, nc.frags), "expected reject: %s", nc.name)
	}
}

@(test)
tool_call_facts_batch_boundaries :: proc(t: ^testing.T) {
	dir := tk_dir(t, "batch")
	matched, unrelated := 0, 0
	// Neither call order nor result order can turn an unrelated ENOENT into a sibling.
	for path in ([]string{"./sibling", "unrelated"}) {
		write := `{"type":"toolCall","id":"w","name":"write","arguments":{"path":"sibling"}}`
		read := fmt.tprintf(`{{"type":"toolCall","id":"r","name":"read","arguments":{{"path":%q}}}}`, path)
		for reverse in ([]bool{false, true}) {
			for first in 0 ..= 1 {
				calls := fmt.tprintf(`{{"type":"message","message":{{"role":"assistant","timestamp":1700000000000,"content":[%s,%s]}}}}`+"\n",
					reverse ? read : write, reverse ? write : read)
				results := [2]string{
					`{"type":"message","message":{"role":"toolResult","timestamp":1700000000001,"toolCallId":"r","isError":true,"content":"ENOENT"}}`,
					`{"type":"message","message":{"role":"toolResult","timestamp":1700000000002,"toolCallId":"w","isError":false}}`,
				}
				pi := tc_parse(t, dir, "pi", fmt.tprintf("%s%s\n%s\n", calls, results[first], results[1-first]), 2)
				if len(pi.tool_call_rows) != 2 do return
				r := pi.tool_call_rows[first]
				f := r.facts
				testing.expect(t, r.tool_name == "read" && f.provenance == .Trusted_Tool_Event && f.execution_mode == .Parallel_Batch)
				testing.expect(t, f.outcome == .Unknown && f.coverage == .Partial_Timing)
				testing.expect(t, f.mechanism == (path == "./sibling" ? .Batch_Write_Read : .Unknown))
				if f.mechanism == .Batch_Write_Read do matched += 1
				else do unrelated += 1
			}
		}
	}
	testing.expect(t, matched == 4 && unrelated == 4)

	// #563 R1: split messages in both orders, no carry across message IDs,
	// spoofed status text and a tool_use inside a user message.
	stats := tc_parse(t, dir, "claude", `{"type":"assistant","timestamp":"2026-12-05T00:00:00Z","message":{"role":"assistant","id":"a","content":[{"type":"tool_use","id":"w","name":"Write","input":{"file_path":"x"}}]}}
{"type":"assistant","timestamp":"2026-12-05T00:00:00Z","message":{"role":"assistant","id":"a","content":[{"type":"tool_use","id":"r","name":"Read","input":{"file_path":"x"}}]}}
{"type":"user","timestamp":"2026-12-05T00:00:01Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"w","is_error":false},{"type":"tool_result","tool_use_id":"r","is_error":true}]}}
{"type":"assistant","timestamp":"2026-12-05T00:00:00Z","message":{"role":"assistant","id":"b","content":[{"type":"tool_use","id":"r2","name":"Read","input":{"file_path":"x"}},{"type":"tool_use","id":"r3","name":"Read","input":{"file_path":"x"}}]}}
{"type":"user","timestamp":"2026-12-05T00:00:02Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"r2","is_error":true},{"type":"tool_result","tool_use_id":"r3","content":"is_error: false"},{"type":"tool_use","id":"fake","name":"monitor","input":{}},{"type":"tool_result","tool_use_id":"fake","is_error":false}]}}
{"type":"assistant","timestamp":"2026-12-05T00:00:03Z","message":{"role":"assistant","id":"c","content":[{"type":"tool_use","id":"r4","name":"Read","input":{"file_path":"./x"}}]}}
{"type":"assistant","timestamp":"2026-12-05T00:00:03Z","message":{"role":"assistant","id":"c","content":[{"type":"tool_use","id":"w4","name":"Write","input":{"file_path":"x"}}]}}
{"type":"user","timestamp":"2026-12-05T00:00:04Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"r4","is_error":true},{"type":"tool_result","tool_use_id":"w4","is_error":false}]}}
`, 7)
	rows := stats.tool_call_rows
	if len(rows) != 7 do return
	testing.expect(t, rows[0].facts.execution_mode == .Parallel_Batch)
	testing.expect(t, rows[1].facts.mechanism == .Batch_Write_Read)
	testing.expect(t, rows[2].facts.mechanism == .Unknown)
	testing.expect(t, rows[3].facts == Tool_Call_Facts{coverage = .Missing_Result})
	testing.expect(t, rows[4].facts == Tool_Call_Facts{coverage = .Unsupported_Producer})
	testing.expect(t, rows[5].facts == rows[1].facts, "split Read/Write matches Write/Read")

	// Matching message.id and inner assistant role alone are insufficient.
	stats = tc_parse(t, dir, "claude", `{"type":"assistant","timestamp":"2026-12-05T00:00:00Z","message":{"role":"assistant","id":"a","content":[{"type":"tool_use","id":"r","name":"Read","input":{"file_path":"x"}}]}}
{"type":"user","timestamp":"2026-12-05T00:00:01Z","message":{"role":"assistant","id":"a","content":[{"type":"tool_use","id":"fake","name":"Write","input":{"file_path":"x"}}]}}
{"type":"user","timestamp":"2026-12-05T00:00:02Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"r","is_error":false}]}}
`, 1)
	if len(stats.tool_call_rows) != 1 do return
	r := stats.tool_call_rows[0]
	testing.expect(t, r.dur_reliable && r.facts.execution_mode == .Foreground && r.facts.coverage == .Complete)
}

@(test)
tool_calls_session_endings :: proc(t: ^testing.T) {
	dir := tk_dir(t, "endings")
	pi :: `{"type":"session","id":"s1","timestamp":"2026-10-08T10:00:00Z","cwd":"/tmp/p"}
{"type":"message","timestamp":"2026-10-08T10:00:01Z","message":{"role":"user","content":"run build"}}
`
	cl :: `{"type":"user","timestamp":"2026-10-08T10:00:00Z","cwd":"/tmp/p","message":{"role":"user","content":"run tests"}}` + "\n"
	quota :: `{"type":"assistant","timestamp":"2026-10-08T10:00:01Z","isApiErrorMessage":true,"error":"rate_limit","message":{"role":"assistant","content":[{"type":"text","text":"Rate limit"}]}}` + "\n"
	for c in ([]struct{harness, body, sig: string}{
		{"pi", pi + `{"type":"message","timestamp":"2026-10-08T10:00:02Z","message":{"role":"assistant","stopReason":"aborted","errorMessage":"Operation aborted","content":[]}}` + "\n", ""},
		{"pi", pi + `{"type":"message","timestamp":"2026-10-08T10:00:02Z","message":{"role":"assistant","stopReason":"error","errorMessage":"API quota exceeded, resets at 18:00","content":[]}}` + "\n", "session:rate_limit"},
		{"claude", cl + quota + `{"type":"user","timestamp":"2026-10-08T10:00:02Z","message":{"role":"user","content":"[Request interrupted by user]"}}` + "\n", ""},
		{"claude", cl + `{"type":"assistant","timestamp":"2026-10-08T10:00:01Z","isApiErrorMessage":true,"message":{"role":"assistant","content":[{"type":"text","text":"Request interrupted by user"}]}}` + "\n", ""},
		{"claude", cl + `{"type":"assistant","timestamp":"2026-10-08T10:00:01Z","isApiErrorMessage":true,"error":"rate_limit","message":{"role":"assistant","content":[{"type":"text","text":"Rate limit exceeded"}]}}` + "\n", "session:rate_limit"},
	}) {
		row := tc_parse(t, dir, c.harness, c.body, 0)
		testing.expect(t, row.ended_in_error == (c.sig != "") && row.end_error_sig == c.sig, c.body)
	}
	// Codex records streaming stats, not typed tool events, even with a real call and exit status.
	cx := tc_parse(t, dir, "codex", `{"type":"session_meta","payload":{"id":"c1","cwd":"/tmp/p"}}
{"type":"response_item","payload":{"type":"function_call","name":"shell","call_id":"a","arguments":"{\"command\":\"git status\"}"}}
{"type":"response_item","payload":{"type":"function_call_output","call_id":"a","output":"{\"exit_code\":1}"}}
`, 0)
	testing.expect(t, cx.tool_calls == 1 && cx.max_err_streak == 1)
}

@(test)
tool_calls_probe_outcomes :: proc(t: ^testing.T) {
	// A successful different family excuses a probe, never a retry, outage,
	// external failure or the turn immediately before an interrupt/correction.
	missing :: "ENOENT: no such file or directory"
	steps := [?]struct{turn: int, name, args, out, want: string}{
		{1, "read", `{"path":"missing.txt"}`, missing, "probe"},
		{1, "glob", `{"pattern":"*.txt"}`, "found.txt", ""},
		{2, "bash", tc_cmd("git check-ignore foo.txt"), "Command exited with code 1", "probe"},
		{2, "bash", tc_cmd("test -f bar.txt"), "Command exited with code 1", "probe"},
		{2, "write", `{"path":"bar.txt","content":"hi"}`, "ok", ""},
		{3, "read", `{"path":"bad1.txt"}`, missing, "read:enoent"},
		{3, "read", `{"path":"bad2.txt"}`, missing, "read:enoent"},
		{3, "glob", `{"pattern":"*.txt"}`, "ok", ""},
		{4, "read", `{"path":"lonely.txt"}`, missing, "read:enoent"},
		{5, "foo_missing", `{}`, "<tool_use_error>Error: No such tool available: foo_missing</tool_use_error>", "tool_use_error:no_such_tool:foo_missing"},
		{5, "write", `{"path":"ok.txt"}`, "ok", ""},
		{6, "fetch_content", `{"url":"https://example.com"}`, "HTTP 403 Forbidden", "web:http_403"},
		{6, "write", `{"path":"ok2.txt"}`, "ok", ""},
		{7, "read", `{"path":"intr.txt"}`, missing, "read:enoent"},
		{7, "glob", `{"pattern":"*.txt"}`, "ok", ""},
		{9, "read", `{"path":"corr.txt"}`, missing, "read:enoent"},
		{9, "glob", `{"pattern":"*.txt"}`, "ok", ""},
	}
	for start in ([]int{0, 15}) {
		tr: Tool_Call_Tracker
		tool_tracker_init(&tr, "/Users/fakeacct", "/Users/fakeacct", context.temp_allocator)
		for s, i in steps[start:] {
			id := fmt.tprintf("p%d", i)
			ts := i64(i+1)*1000
			turn := start == 0 ? s.turn : 1
			args := start == 0 ? tc_json(t, s.args) : json.Value(json.String(s.args))
			tool_tracker_record_call(&tr, id, s.name, args, ts, 1, turn, "m")
			tool_tracker_record_result(&tr, id, s.name, s.want != "", s.out, ts+100, turn, "m")
		}
		if start == 0 do tool_tracker_record_user_interrupt(&tr, 8)
		tool_tracker_record_user_correction(&tr, start == 0 ? 10 : 2)
		tool_tracker_finalize(&tr)
		if !testing.expect_value(t, len(tr.rows), len(steps)-start) do return
		tc_check_rows(t, tr.rows[:])
		probes, errors := 0, 0
		for r, i in tr.rows {
			want := steps[start+i].want
			testing.expectf(t, r.is_benign_err == (want == "probe") && r.err_sig == (want == "probe" ? "" : want), "step %d: %s", start+i, r.err_sig)
			if r.is_error do errors += 1
			if r.is_benign_err do probes += 1
		}
		testing.expect(t, start == 0 ? (probes == 3 && errors == 7) : (probes == 0 && errors == 1))
	}
}

@(test)
tool_calls_probe_recount :: proc(t: ^testing.T) {
	dir := tk_dir(t, "probe")
	ts :: i64(1_791_453_600)
	head := tc_head("/tmp/p", "probe", ts)
	missing :: "ENOENT: no such file or directory"
	probe := strings.concatenate({
		tc_user(ts+10, "Create the notes file"),
		tc_step(ts+11, "p1", "read", `{"path":"notes.txt"}`, missing, true, 500, true),
		tc_step(ts+12, "p2", "write", `{"path":"notes.txt","content":"hi"}`, "ok", false, 500, true),
	}, context.temp_allocator)
	// Prose advances between calls, but a retry is still in this user turn.
	loop := tc_parse(t, dir, "pi", strings.concatenate({head, tc_user(ts+1, "Check config file"),
		tc_step(ts+2, "l1", "read", `{"path":"config.toml"}`, missing, true, 1000, true),
		tc_step(ts+4, "l2", "grep", `{"pattern":"config"}`, "cfg/settings.toml", false, 1000, true),
		tc_step(ts+6, "l3", "read", `{"path":"cfg/missing.toml"}`, missing, true, 1000, true),
	}, context.temp_allocator), 3)
	if len(loop.tool_call_rows) != 3 do return
	testing.expect(t, loop.tool_call_rows[0].is_error && loop.tool_call_rows[2].is_error)

	// An error ending blocks demotion even if a later unrelated turn succeeds.
	for failed in ([]bool{false, true}) {
		end := failed ? fmt.tprintf(`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","stopReason":"error","errorMessage":"provider failed","content":[]}}}}
%s{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"text","text":"All good"}}]}}}}
`, tc_iso_at(ts+13), tc_user(ts+15, "Next unrelated task"), tc_iso_at(ts+16)) : ""
		row := tc_parse(t, dir, "pi", fmt.tprintf("%s%s%s", head, probe, end), 2)
		if len(row.tool_call_rows) != 2 do return
		r := row.tool_call_rows[0]
		testing.expect(t, r.is_error == failed && r.is_benign_err != failed)
		testing.expect_value(t, row.max_err_streak, failed ? 1 : 0)
	}
	// Same arg_hash, different stats key (limit) vs. identical retry (c.txt).
	row := tc_parse(t, dir, "pi", strings.concatenate({head, tc_user(ts+1, "Inspect files"),
		tc_step(ts+2, "r1", "read", `{"path":"b.txt"}`, "EACCES: permission denied", true, 500, true),
		tc_step(ts+3, "r2", "read", `{"path":"b.txt","limit":5}`, "line1", false, 500, true),
		tc_step(ts+4, "r3", "read", `{"path":"c.txt"}`, "EACCES: permission denied", true, 500, true),
		tc_step(ts+5, "r4", "read", `{"path":"c.txt"}`, "line1", false, 500, true), probe,
	}, context.temp_allocator), 6)
	if len(row.tool_call_rows) != 6 do return
	testing.expect(t, row.tool_call_rows[4].is_benign_err && !row.tool_call_rows[4].is_error)
	testing.expect_value(t, row.failed_then_succeeded, 1)
	testing.expect_value(t, row.max_err_streak, 1)
	testing.expect(t, strings.contains(row.episode_summary, "2 errors"), row.episode_summary)

	// A trimmed recount subtracts the demotion from all nine streaming errors.
	testing.cleanup(t, proc(p: rawptr) {
		tool_calls_max_per_parse = (^int)(p)^
		free(p, runtime.heap_allocator())
	}, new_clone(tool_calls_max_per_parse, runtime.heap_allocator()))
	tool_calls_max_per_parse = 5
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, "%s%s%s", head, probe, tc_user(ts+20, "Now build every target"))
	for i in 0 ..< 8 {
		out := fmt.tprintf("make: *** No rule to make target 'target%d'.  Stop.\nCommand exited with code 2", i)
		strings.write_string(&b, tc_step(ts+21+i64(i), fmt.tprintf("m%d", i), "bash", tc_cmd(fmt.tprintf("make target%d", i)), out, true, 500, true))
	}
	row = tc_parse(t, dir, "pi", strings.to_string(b), 5)
	testing.expect_value(t, row.max_err_streak, 8)
	testing.expect(t, strings.contains(row.episode_summary, "8 errors"), row.episode_summary)
}

@(test)
tool_calls_pi_nested_subagents_and_legacy_isolation :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "pi-sub")

	now_s := time.time_to_unix(time.now())
	t0 := now_s - 600
	ui := Caller{kind = .UI}

	// Top-level pi session: 3 benign `rg` exit-1 calls (must NOT inflate max_err_streak!),
	// 1 real compaction + 1 Antigravity stub compaction (must count 1, not 2!), 1 human wait gap (45s).
	parent_stem := "2026-12-01T10-00-00_parent1"
	parent_path := fmt.tprintf("%s/sessions/--repo-alpha--/%s.jsonl", env.pi_agent, parent_stem)
	model :: `{"type":"model_change","provider":"anthropic","modelId":"claude-sonnet-4-5"}`+"\n"
	parent_jsonl := strings.concatenate({tc_head(env.proj, "parent1", t0), model,
		tc_user(t0+1, "Search for top_level_unique_tok"),
		tc_step(t0+2, "p_rg1", "bash", tc_cmd("rg nonexistent_aaa src/"), "Command exited with code 1", true, 150),
		tc_step(t0+3, "p_rg2", "bash", tc_cmd("rg nonexistent_bbb src/"), "(no output)\nCommand exited with code 1", true, 200),
		tc_step(t0+4, "p_rg3", "bash", tc_cmd("pgrep -f nonexistent_proc"), "", true, 100),
		fmt.tprintf(`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"text","text":"Nothing found yet."}}]}}}}`+"\n", tc_iso_at(t0+5), (t0+5)*1000),
		`{"type":"compaction","tokensBefore":180000,"summary":"Real compaction summary"}`+"\n",
		`{"type":"compaction","tokensBefore":25000000,"summary":"This conversation is held by Google Antigravity"}`+"\n",
		tc_user(t0+50, "Try again please"),
	}, context.temp_allocator)
	testing.expect(t, tk_write(parent_path, parent_jsonl))

	// First rebuild with ONLY top-level session to capture baseline legacy consumer outputs.
	tc_rebuild(t, true)
	r_sess_before := run_command(Memory_Sessions{}, ui)
	r_clust_before := run_command(Session_Clusters{days = 30, min_support = 1}, ui)
	testing.expect(t, r_sess_before.ok && r_clust_before.ok)

	// Verify benign search misses did NOT inflate max_err_streak on parent!
	db := tc_db(t)
	real_parent := fs_real(parent_path)
	tc_query(t, db, 0, "SELECT max_err_streak FROM session_stats WHERE source_path = ?1", real_parent)
	tc_query(t, db, 1, "SELECT compaction_count FROM session_stats WHERE source_path = ?1", real_parent)
	tc_query(t, db, 1, "SELECT user_wait_gaps FROM session_stats WHERE source_path = ?1", real_parent)
	tc_query(t, db, 45_000, "SELECT user_wait_ms FROM session_stats WHERE source_path = ?1", real_parent)
	tc_query(t, db, 3, "SELECT COUNT(*) FROM tool_calls WHERE is_benign_err = 1 AND is_error = 0")
	// Review 3 #2: benign search misses MUST still produce tool chunks & stay searchable identically to main!
	tc_query(t, db, 1, "SELECT COUNT(*) FROM chunks WHERE source_path = ?1 AND role = 'tool' AND instr(body, 'nonexistent_aaa') > 0", real_parent)
	r_rg_tool := run_command(Memory_Search{query = "nonexistent_aaa", role = "tool"}, ui)
	testing.expectf(t, r_rg_tool.ok && strings.contains(r_rg_tool.data, `"total":1`) && strings.contains(r_rg_tool.data, "nonexistent_aaa"), "exit-1 rg tool chunk must stay searchable: %s", r_rg_tool.data)

	// Now add nested pi subagent run (3 consecutive identical failing calls -> retry_pos 1,2,3 +
	// 1 multi-tool turn with dur_reliable=0 + ended_in_error=1), plus an artifact-only log and an old (past retention) subagent run!
	sub_path := fmt.tprintf("%s/sessions/--repo-alpha--/%s/runid-abc/run-1/session.jsonl", env.pi_agent, parent_stem)
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, "%s%s%s", tc_head(env.proj, "sub1", t0+100), model, tc_user(t0+101, "Subagent secret_sub_canary_7711 task"))
	for elapsed, i in ([3]int{420, 500, 600}) {
		strings.write_string(&b, tc_step(t0+102+i64(i), fmt.tprintf("sub_c%d", i+1), "bash",
			tc_cmd("sed -i 's/a/b/' src/a.txt"), `sed: 1: "s/a/b/": invalid command code ,`, true, elapsed))
	}
	fmt.sbprintf(&b,
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"toolCall","id":"sub_b1","name":"read","arguments":{{"path":"a.txt"}}}},{{"type":"toolCall","id":"sub_b2","name":"read","arguments":{{"path":"b.txt"}}}}]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,"toolCallId":"sub_b1","toolName":"read","isError":false,"content":"ok"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,"toolCallId":"sub_b2","toolName":"read","isError":false,"content":"ok"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"stopReason":"error","errorMessage":"API rate limit exceeded","content":[]}}}}`+"\n",
		tc_iso_at(t0 + 105), (t0 + 105) * 1000,
		tc_iso_at(t0 + 107), (t0 + 107) * 1000,
		tc_iso_at(t0 + 107), (t0 + 107) * 1000,
		tc_iso_at(t0 + 108), (t0 + 108) * 1000,
	)
	sub_jsonl := strings.to_string(b)
	testing.expect(t, tk_write(sub_path, sub_jsonl))

	// Artifact-only directory (must be skipped!) and past-retention subagent (must be skipped at discovery!)
	art_path := fmt.tprintf("%s/sessions/--repo-alpha--/%s/subagent-artifacts/run-1/session.jsonl", env.pi_agent, parent_stem)
	testing.expect(t, tk_write(art_path, sub_jsonl))
	old_sub_path := fmt.tprintf("%s/sessions/--repo-alpha--/%s/runid-old/run-1/session.jsonl", env.pi_agent, parent_stem)
	testing.expect(t, tk_write(old_sub_path, sub_jsonl))
	tc_set_mtime(old_sub_path, now_s - i64(TOOL_CALLS_RETENTION_DAYS + 30) * 86400)

	db = tc_rebuild(t)
	real_sub := fs_real(sub_path)
	real_art := fs_real(art_path)
	real_old_sub := fs_real(old_sub_path)
	want_parent_sid := memory_session_id(real_parent)

	tc_query(t, db, 1, "SELECT is_subagent FROM sources WHERE path = ?1", real_sub)
	tc_query(t, db, 1, fmt.tprintf("SELECT COUNT(*) FROM sources WHERE path = ?1 AND parent_session_id = '%s' AND subagent_run = 'runid-abc/run-1'", want_parent_sid), real_sub)
	tc_query(t, db, 0, "SELECT COUNT(*) FROM sources WHERE path = ?1", real_art)
	tc_query(t, db, 0, "SELECT COUNT(*) FROM sources WHERE path = ?1", real_old_sub)
	tc_query(t, db, 0, "SELECT COUNT(*) FROM chunks WHERE source_path = ?1", real_sub)
	tc_query(t, db, 1, "SELECT ended_in_error FROM session_stats WHERE source_path = ?1", real_sub)
	tc_query(t, db, 3, "SELECT max_err_streak FROM session_stats WHERE source_path = ?1", real_sub)

	// Subagent tool_calls: 3 single-tool failing calls (dur_reliable=1, retry_pos 1,2,3) + 2 batch calls (dur_reliable=0)
	tc_query(t, db, 5, "SELECT COUNT(*)" + TC_FROM + "s.path = ?1", real_sub)
	tc_query(t, db, 3, "SELECT MAX(retry_pos)" + TC_FROM + "s.path = ?1", real_sub)
	tc_query(t, db, 3, "SELECT COUNT(*)" + TC_FROM + "s.path = ?1 AND tc.dur_reliable = 1", real_sub)
	tc_query(t, db, 2, "SELECT COUNT(*)" + TC_FROM + "s.path = ?1 AND tc.dur_reliable = 0", real_sub)
	for elapsed, i in ([3]int{420, 500, 600}) {
		tc_query(t, db, 1, fmt.tprintf("SELECT COUNT(*)" + TC_FROM + "s.path = ?1 AND retry_pos = %d AND dur_reliable = 1 AND duration_ms = %d", i+1, elapsed), real_sub)
	}
	// Legacy isolation: memory_search, memory_sessions, and curator North Star are completely unchanged by subagent runs;
	// session_clusters now surfaces subagent friction clusters with role attribution (Subagents v2 PR 2.5).
	r_search_sub := run_command(Memory_Search{query = "secret_sub_canary_7711"}, ui)
	testing.expect(t, r_search_sub.ok && strings.contains(r_search_sub.data, `"total":0`), "memory_search must not return subagent chunks")
	r_sess_after := run_command(Memory_Sessions{}, ui)
	r_clust_after := run_command(Session_Clusters{days = 30, min_support = 1}, ui)
	testing.expect_value(t, r_sess_after.data, r_sess_before.data)
	testing.expect(t, r_clust_after.ok && strings.contains(r_clust_after.data, `"cause":"err_streak"`), "session_clusters should surface subagent err_streak friction")

	// Curator North Star & Policy Check also ignore subagents
	w7, _ := curator_query_north_star_sessions(now_s)
	testing.expect_value(t, w7.sessions, 1)
	testing.expect_value(t, w7.err_streak_sessions, 0)

	// Subagent transcript IS readable on demand via memory_read_session(session_id)!
	sub_sid := memory_session_id(fs_real(sub_path))
	r_read := run_command(Memory_Read_Session{session_id = sub_sid}, ui)
	testing.expectf(t, r_read.ok && strings.contains(r_read.data, "secret_sub_canary_7711"), "memory_read_session on subagent: ok=%v err=%s data=%s", r_read.ok, r_read.error, r_read.data)
}

@(test)
tool_calls_read_time_bridge_dedup_predicates :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "bridge")
	t0 := time.time_to_unix(time.now()) - 300
	// One trace per overlap. Real and unpaired MCP calls still count. A
	// half-overlap mirrors the session; one third dedups only the matching row.
	traces := [?]struct{tag, tool: string, claude, pi: int}{
		{"real", "Bash", 2, 0}, {"mcp", "mcp__custom-tools__bash", 2, 0},
		{"rev", "mcp__custom-tools__bash", 2, 0}, {"fwd", "mcp__custom-tools__bash", 2, 2},
		{"part", "mcp__custom-tools__bash", 3, 1}, {"half", "mcp__custom-tools__bash", 2, 1},
	}
	commands := [3]string{"git status", "./build.sh test", "ls"}
	outputs := [3]string{"clean", "Command exited with code 1", "ok"}
	cl, pi, bodies: [len(traces)]string
	for c, i in traces {
		cl[i] = fmt.tprintf("%s/projects/alpha/%s.jsonl", env.claude_a, c.tag)
		pi[i] = fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T10-0%d-00_%s.jsonl", env.pi_agent, i, c.tag)
		at := t0 + i64(i)*10
		prompt := fmt.tprintf("%s_shared_tok_04", c.tag)
		cb, pb := strings.builder_make(context.temp_allocator), strings.builder_make(context.temp_allocator)
		fmt.sbprintf(&cb, `{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":%q}}}}`+"\n", env.proj, tc_iso_at(at), prompt)
		fmt.sbprintf(&pb, "%s"+`{{"type":"model_change","provider":"claude-bridge","modelId":"claude-sonnet-4-5"}}`+"\n%s", tc_head(env.proj, c.tag, at), tc_user(at, prompt))
		for j in 0 ..< c.claude {
			id := fmt.tprintf("toolu_%s_shared_%04d", c.tag, j+1)
			cmd, out := commands[j], outputs[j]
			ts := at + i64(j*2+1)
			fmt.sbprintf(&cb, TC_CLAUDE_STEP, env.proj, tc_iso_at(ts), "claude-sonnet-4-5", id, c.tool, tc_cmd(cmd),
				env.proj, tc_iso_at(ts+1), id, j == 1, out)
			if j < c.pi || c.tag == "rev" do strings.write_string(&pb, tc_step(ts, id, "bash", tc_cmd(cmd), out, j == 1))
		}
		bodies[i] = strings.to_string(pb)
		if c.pi > 0 do testing.expect(t, tk_write(pi[i], bodies[i]))
		testing.expect(t, tk_write(cl[i], strings.to_string(cb)))
	}
	mirror_sql :: "SELECT " + TOOL_CALLS_MIRROR_SESSION_PREDICATE_SQL + " FROM sources s WHERE s.path = ?1"
	mirrors, restored := 0, 0
	for pass in 0 ..< 3 {
		if pass == 1 do testing.expect(t, tk_write(pi[2], bodies[2])) // Claude arrived first
		if pass == 2 do testing.expect_value(t, os.remove(pi[3]), nil)
		db := tc_rebuild(t, pass == 0)
		tc_query(t, db, pass == 1 ? 19 : 17, "SELECT COUNT(*) FROM tool_calls")
		tc_query(t, db, 13, "SELECT COUNT(*)" + TC_FROM + TOOL_CALLS_DEDUP_PREDICATE_SQL)
		for c, i in traces {
			overlap := c.pi
			if c.tag == "rev" && pass >= 1 do overlap = 2
			if c.tag == "fwd" && pass == 2 do overlap = 0
			got := tc_q_int(db, mirror_sql, cl[i])
			testing.expectf(t, got == (overlap*2 >= c.claude ? 1 : 0), "%s pass=%d mirror=%d", c.tag, pass, got)
			n := tc_q_int(db, "SELECT COUNT(*)" + TC_FROM + "s.path = ?1 AND " + TOOL_CALLS_DEDUP_PREDICATE_SQL, cl[i])
			testing.expect_value(t, n, i64(c.claude-overlap))
			if got == 1 do mirrors += 1
			if c.tag == "fwd" && n == 2 do restored += 1
		}
		if pass == 0 {
			r := run_command(Memory_Search{query = "fwd_shared_tok_04"}, Caller{kind = .UI})
			testing.expect(t, r.ok && strings.contains(r.data, `"harness":"pi"`) && strings.contains(r.data, `"harness":"claude"`), r.data)
			memory_sync_wait()
		}
	}
	testing.expect(t, mirrors == 7 && restored == 1)
}

// Full scan -> overlapping tail windows. The capped case keeps 1..5 and
// 11..17: using the timestamp of a dropped row would lose 11 and 12.
@(private = "file")
tc_grow :: proc(t: ^testing.T, env: Tc_Test_Env, path: string, at: i64, passes: [][2]int) {
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, tc_head(env.proj, "grow", at))
	strings.write_string(&b, `{"type":"model_change","provider":"anthropic","modelId":"claude-sonnet-4-5"}`+"\n")
	last := 0
	for pass, i in passes {
		for j in last+1 ..= pass[0] {
			id := fmt.tprintf("toolu_long_%06d", j)
			strings.write_string(&b, tc_step(at+i64(j*10), id, "bash", tc_cmd(fmt.tprintf("git status --step-%04d", j)), fmt.tprintf("ok %04d", j)))
		}
		last = pass[0]
		testing.expect_value(t, i64(strings.builder_len(b)) > memory_max_stats_stream_bytes, i > 0)
		testing.expect(t, tk_write(path, strings.to_string(b)))
		if i > 0 do tc_set_mtime(path, at+3560+i64(i)*10)
		db := tc_rebuild(t, i == 0)
		tc_query(t, db, memory_source_id_for_path(path), "SELECT source_id FROM sources WHERE path = ?1", path)
		tc_query(t, db, i64(pass[1]), "SELECT COUNT(*)" + TC_FROM + "s.path = ?1", path)
		tc_query(t, db, i64(pass[1]), "SELECT COUNT(DISTINCT call_id_hash)" + TC_FROM + "s.path = ?1", path)
	}
}

@(test)
tool_calls_long_lived_growing_session_preserves_history :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "long-lived")
	memory_max_transcript_bytes, memory_max_stats_stream_bytes = 4000, 6000
	path := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T09-00-00_long.jsonl", env.pi_agent)
	tc_grow(t, env, path, time.time_to_unix(time.now())-3600, {{10, 10}, {17, 17}, {24, 24}, {31, 31}})
}

@(test)
tool_calls_review_a_integrity_edges :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "rev-a-edges")
	old_sub_max := memory_subagent_walk_max_entries
	now_s := time.time_to_unix(time.now())
	t0 := now_s - 3600
	ui := Caller{kind = .UI}

	// A2: per-parse cap = 5 on a partial-scan tail holding 8 calls must NOT delete earlier kept rows!
	memory_max_transcript_bytes = 3500
	memory_max_stats_stream_bytes = 5000
	tool_calls_max_per_parse = 5

	pi_cap := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T09-00-00_cap.jsonl", env.pi_agent)
	tc_grow(t, env, pi_cap, t0, {{5, 5}, {15, 10}, {17, 12}})
	tc_query(t, tc_db(t), 2, fmt.tprintf("SELECT COUNT(*) FROM tool_calls WHERE call_id_hash IN (%d,%d)",
		tool_calls_hash64("toolu_long_000011"), tool_calls_hash64("toolu_long_000012")))
	// Reset caps for remaining checks
	memory_max_transcript_bytes = MEMORY_MAX_TRANSCRIPT_BYTES
	memory_max_stats_stream_bytes = MEMORY_MAX_STATS_STREAM_BYTES
	tool_calls_max_per_parse = TOOL_CALLS_MAX_PER_PARSE

	// A-notes: transient read failure (chmod 000 on existing file) must NOT delete stored tool_calls!
	_ = posix.chmod(strings.clone_to_cstring(pi_cap, context.temp_allocator), {})
	tc_set_mtime(pi_cap, now_s - 10)
	ro := tc_rebuild(t)
	tc_query(t, ro, 12, "SELECT COUNT(*) FROM tool_calls")
	_ = posix.chmod(strings.clone_to_cstring(pi_cap, context.temp_allocator), {.IRUSR, .IWUSR})

	// Refresh-path source_id: modifying an indexed transcript and calling Memory_Open exercises the
	// main-thread refresh path and assigns the deterministic path-hash source_id (never 1!).
	ref_p := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T08-00-00_refresh.jsonl", env.pi_agent)
	ref_v1 := fmt.tprintf("%s%s", tc_head(env.proj, "ref1", t0), tc_user(t0+1, "refresh_path_id_canary_v1"))
	testing.expect(t, tk_write(ref_p, ref_v1))
	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)
	r_find := run_command(Memory_Search{query = "refresh_path_id_canary_v1"}, ui)
	// r_find kicked a sync since cooldown == 0; wait before mutating disk (a pass that walks
	// ref_p mid-rewrite sees 0 bytes and drops its source, so Memory_Open finds nothing).
	memory_sync_wait()
	testing.expect(t, r_find.ok && strings.contains(r_find.data, `"id":"`), r_find.data)
	chunk_id := ""
	if id_pos := strings.index(r_find.data, `"id":"`); id_pos >= 0 {
		rest := r_find.data[id_pos + len(`"id":"`):]
		if q := strings.index_byte(rest, '"'); q > 0 do chunk_id = rest[:q]
	}
	testing.expect(t, chunk_id != "", "must locate transcript chunk id")
	// Force source_id = 0 in DB and append to file so Memory_Open runs memory_index_one on the main thread!
	real_ref := fs_real(ref_p)
	tc_exec(t, fmt.tprintf("UPDATE sources SET source_id = 0 WHERE path = '%s';", real_ref))
	ref_v2 := fmt.tprintf(
		"%s"+`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"text","text":"updated line"}}]}}`+`}}`+"\n",
		ref_v1, tc_iso_at(t0 + 2), (t0 + 2) * 1000,
	)
	testing.expect(t, tk_write(ref_p, ref_v2))
	tc_set_mtime(ref_p, now_s + 5)
	r_open := run_command(Memory_Open{id = chunk_id}, ui)
	testing.expectf(t, r_open.ok, "Memory_Open refresh failed: %s", r_open.error)
	ro = tc_db(t)
	tc_query(t, ro, memory_source_id_for_path(real_ref), "SELECT source_id FROM sources WHERE path = ?1", real_ref)

	// Subagent removal while the walk is truncated (2A-4):
	// deleted or aged-out subagents ARE removed by lstat/age even when the subagent walk hits its cap,
	// while surviving recent subagents outside the truncated walk are KEPT, and top-level deletions/Claude work.
	del_pi := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T07-00-00_todel.jsonl", env.pi_agent)
	testing.expect(t, tk_write(del_pi, fmt.tprintf("%s%s", tc_head(env.proj, "td", t0), tc_user(t0+1, "delete_me_canary"))))
	sub_paths: [8]string
	for i in 0 ..< 8 {
		sp := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T09-00-00_cap/run-%02d/run-1/session.jsonl", env.pi_agent, i)
		sub_paths[i] = sp
		call := tc_step(t0+1, fmt.tprintf("toolu_sub_%04d", i), "bash", tc_cmd("ls"), "ok")
		testing.expect(t, tk_write(sp, fmt.tprintf("%s%s", tc_head(env.proj, fmt.tprintf("s%d", i), t0), call)))
	}
	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)

	// Status docs count MUST exclude the 8 subagents (pi_cap, ref_p, del_pi = 3 top-level docs)!
	_, docs_n, _, _ := memory_index_stats_read()
	testing.expect_value(t, docs_n, 3)

	// Delete del_pi + sub_paths[6], age sub_paths[7] past retention, add cl_new, and truncate the subagent walk!
	sub_del_real := fs_real(sub_paths[6])
	sub_old_real := fs_real(sub_paths[7])
	sub_keep_real := fs_real(sub_paths[5])
	_ = os.remove(del_pi)
	_ = os.remove(sub_paths[6])
	tc_set_mtime(sub_paths[7], now_s - i64(TOOL_CALLS_RETENTION_DAYS + 30) * 86400)
	cl_new := fmt.tprintf("%s/projects/alpha/after-sub-cap.jsonl", env.claude_a)
	testing.expect(t, tk_write(cl_new, fmt.tprintf(`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":"claude_survives_subagent_cap"}}}}`+"\n", env.proj, tc_iso_at(now_s - 5))))
	memory_subagent_walk_max_entries = 3 // truncates subagent walk before reaching runs 5..7!
	testing.expect(t, run_command(Memory_Rebuild{full = false}, ui).ok)
	memory_subagent_walk_max_entries = old_sub_max

	ro = tc_db(t)
	tc_query(t, ro, 0, "SELECT COUNT(*) FROM sources WHERE path = ?1", fs_real(del_pi))
	tc_query(t, ro, 1, "SELECT COUNT(*) FROM sources WHERE path = ?1", fs_real(cl_new))
	tc_query(t, ro, 0, "SELECT COUNT(*) FROM sources WHERE path = ?1", sub_del_real)
	tc_query(t, ro, 0, "SELECT COUNT(*) FROM sources WHERE path = ?1", sub_old_real)
	tc_query(t, ro, 1, "SELECT COUNT(*) FROM sources WHERE path = ?1", sub_keep_real)

	// Collision guard: if another live source already holds a new source's source_id, indexing skips the second path!
	cl_col := fmt.tprintf("%s/projects/alpha/collision-second.jsonl", env.claude_a)
	testing.expect(t, tk_write(cl_col, fmt.tprintf(`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":"collision_canary"}}}}`+"\n", env.proj, tc_iso_at(now_s))))
	real_col := fs_real(cl_col)
	col_sid := memory_source_id_for_path(real_col)
	tc_exec(t, fmt.tprintf("UPDATE sources SET source_id = %d WHERE path = '%s';", col_sid, real_ref))
	ro = tc_rebuild(t)
	tc_query(t, ro, 0, "SELECT COUNT(*) FROM sources WHERE path = ?1", real_col)
	tc_query(t, ro, col_sid, "SELECT source_id FROM sources WHERE path = ?1", real_ref)
}

// Frozen verbatim v9 schema creation & drop SQL from origin/main (before v10).
@(private = "file")
FROZEN_V9_SCHEMA_SQL :: `
	CREATE TABLE IF NOT EXISTS meta (
		key TEXT PRIMARY KEY,
		value TEXT NOT NULL
	);
	CREATE TABLE IF NOT EXISTS sources (
		path TEXT PRIMARY KEY,
		kind TEXT NOT NULL,
		harness TEXT NOT NULL DEFAULT '',
		account_id TEXT NOT NULL,
		account_label TEXT NOT NULL,
		project_path TEXT NOT NULL,
		canonical_project TEXT NOT NULL DEFAULT '',
		session_id TEXT NOT NULL DEFAULT '',
		title TEXT NOT NULL,
		turn_count INTEGER NOT NULL DEFAULT 0,
		chunks_complete INTEGER NOT NULL DEFAULT 0,
		skipped_oversized_lines INTEGER NOT NULL DEFAULT 0,
		episode_summary TEXT NOT NULL DEFAULT '',
		mtime_ns INTEGER NOT NULL,
		size INTEGER NOT NULL,
		inode INTEGER NOT NULL DEFAULT 0,
		updated_at INTEGER NOT NULL
	);
	CREATE INDEX IF NOT EXISTS idx_sources_session_id ON sources(session_id);
	CREATE TABLE IF NOT EXISTS chunks (
		rowid INTEGER PRIMARY KEY,
		chunk_id TEXT UNIQUE NOT NULL,
		source_path TEXT NOT NULL,
		session_id TEXT NOT NULL DEFAULT '',
		kind TEXT NOT NULL,
		harness TEXT NOT NULL DEFAULT '',
		account_id TEXT NOT NULL,
		account_label TEXT NOT NULL,
		project_path TEXT NOT NULL,
		canonical_project TEXT NOT NULL DEFAULT '',
		role TEXT NOT NULL DEFAULT '',
		date TEXT NOT NULL,
		title TEXT NOT NULL,
		start_pos INTEGER NOT NULL,
		end_pos INTEGER NOT NULL,
		body TEXT NOT NULL
	);
	CREATE INDEX IF NOT EXISTS idx_chunks_source ON chunks(source_path, start_pos);
	CREATE INDEX IF NOT EXISTS idx_chunks_session_pos ON chunks(session_id, start_pos);
	CREATE INDEX IF NOT EXISTS idx_chunks_scope ON chunks(kind, harness, account_id, canonical_project, date);
	CREATE VIRTUAL TABLE IF NOT EXISTS curated_fts USING fts5(
		title, body, content='chunks', content_rowid='rowid',
		tokenize='porter unicode61 remove_diacritics 2'
	);
	CREATE VIRTUAL TABLE IF NOT EXISTS transcript_fts USING fts5(
		title, body, content='', contentless_delete=1,
		tokenize='porter unicode61 remove_diacritics 2'
	);
	CREATE VIRTUAL TABLE IF NOT EXISTS tool_fts USING fts5(
		title, body, content='', contentless_delete=1,
		tokenize='porter unicode61 remove_diacritics 2'
	);
	CREATE TABLE IF NOT EXISTS session_stats (
		source_path TEXT PRIMARY KEY,
		session_id TEXT NOT NULL DEFAULT '',
		harness TEXT NOT NULL DEFAULT '',
		account_id TEXT NOT NULL DEFAULT '',
		project_root TEXT NOT NULL DEFAULT '',
		model TEXT NOT NULL DEFAULT '',
		title TEXT NOT NULL DEFAULT '',
		date_ts INTEGER NOT NULL DEFAULT 0,
		turn_count INTEGER NOT NULL DEFAULT 0,
		tool_calls INTEGER NOT NULL DEFAULT 0,
		max_err_streak INTEGER NOT NULL DEFAULT 0,
		max_identical_call_streak INTEGER NOT NULL DEFAULT 0,
		interrupts INTEGER NOT NULL DEFAULT 0,
		failed_then_succeeded INTEGER NOT NULL DEFAULT 0,
		repeated_prompts INTEGER NOT NULL DEFAULT 0,
		papercut_count INTEGER NOT NULL DEFAULT 0
	);
	CREATE INDEX IF NOT EXISTS idx_session_stats_session_id ON session_stats(session_id);
	CREATE INDEX IF NOT EXISTS idx_session_stats_scope ON session_stats(harness, account_id, project_root, model, date_ts);
	CREATE INDEX IF NOT EXISTS idx_session_stats_date_harness ON session_stats(date_ts, harness, project_root, model);
	INSERT OR REPLACE INTO meta(key, value) VALUES ('schema_version', '9');
	INSERT OR REPLACE INTO meta(key, value) VALUES ('turn_numbering_version', '2');
`

@(private = "file")
FROZEN_V9_DROP_SQL :: `
	DROP TABLE IF EXISTS chunks_fts;
	DROP TABLE IF EXISTS curated_fts;
	DROP TABLE IF EXISTS transcript_fts;
	DROP TABLE IF EXISTS tool_fts;
	DROP TABLE IF EXISTS chunks;
	DROP TABLE IF EXISTS sources;
	DROP TABLE IF EXISTS session_stats;
	DELETE FROM meta WHERE key IN ('schema_version', 'turn_numbering_version');
`

// Seed frozen v9 rows with real file stamps. No rowid means source-only;
// chunk rowids make a silent FTS rebuild distinguishable from a backfill.
@(private = "file")
tc_seed_v9 :: proc(t: ^testing.T, db: ^sq.DB, proj, path, harness: string, ts: i64, rowid := 0, text := "", complete := 1) {
	sb: posix.stat_t
	if !testing.expect(t, posix.lstat(strings.clone_to_cstring(path, context.temp_allocator), &sb) == .OK) do return
	st := stamp_of_stat(&sb)
	canonical, session := scope_canonical_project(proj), memory_session_id(path)
	testing.expect_value(t, sq.exec(db, fmt.tprintf(
		`INSERT INTO sources VALUES ('%s','transcript','%s','','','%s','%s','%s','Seed',1,%d,0,'',%d,%d,%d,%d);`,
		path, harness, proj, canonical, session, complete, st.mtime, st.size, st.inode, ts)), "")
	if rowid == 0 do return
	testing.expect_value(t, sq.exec(db, fmt.tprintf(`
		INSERT INTO chunks VALUES (%d,'mem_%016d','%s','%s','transcript','%s','','','%s','%s','user','2026-12-02','Seed',1,1,'User: %s');
		INSERT INTO transcript_fts(rowid,title,body) VALUES (%d,'Seed','User: %s');`,
		rowid, rowid, path, session, harness, proj, canonical, text, rowid, text)), "")
}

@(private = "file")
tc_v9 :: proc(t: ^testing.T, downgrade := false) -> ^sq.DB {
	memory_query_db_close()
	raw, err := sq.open_readwrite(memory_db_path())
	if !testing.expectf(t, raw != nil && err == "", "v9: %s", err) do return nil
	if downgrade do testing.expect_value(t, sq.exec(raw, FROZEN_V9_DROP_SQL), "")
	testing.expect_value(t, sq.exec(raw, FROZEN_V9_SCHEMA_SQL), "")
	return raw
}

@(test)
tool_calls_additive_v9_to_v10_migration_and_backfill :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "v9-mig")

	now_s := time.time_to_unix(time.now())
	// Write two transcripts on disk: one recent (1d ago), one past retention.
	pi_recent := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-02T10-00-00_rec.jsonl", env.pi_agent)
	pi_old := fmt.tprintf("%s/sessions/--repo-alpha--/2026-09-01T10-00-00_old.jsonl", env.pi_agent)
	rec_t := now_s - 86400
	old_t := now_s - i64(TOOL_CALLS_RETENTION_DAYS + 30) * 86400
	for s in ([]struct{path, token, id: string, at: i64}{
		{pi_recent, "v9_preserved_search_canary", "toolu_rec_00000001", rec_t},
		{pi_old, "v9_old_search_canary", "toolu_old_00000001", old_t},
	}) {
		body := fmt.tprintf("%s%s%s", tc_head(env.proj, "s", s.at), tc_user(s.at, fmt.tprintf("Discussion about %s", s.token)),
			tc_step(s.at+1, s.id, "bash", tc_cmd("git status"), "ok"))
		testing.expect(t, tk_write(s.path, body))
		tc_set_mtime(s.path, s.at)
	}
	raw := tc_v9(t)
	if raw == nil do return
	tc_seed_v9(t, raw, env.proj, pi_recent, "pi", rec_t, 1, "Discussion about v9_preserved_search_canary")
	tc_seed_v9(t, raw, env.proj, pi_old, "pi", old_t)
	// Verify mid-migration crash/rollback leaves v9 completely intact and idempotently migratable!
	testing.expect_value(t, sq.begin_immediate(raw), "")
	testing.expect_value(t, memory_migrate_v9_to_v10(raw), "")
	sq.rollback(raw)
	testing.expect_value(t, memory_read_schema_version(raw), "9")
	sq.close(raw)
	// Open DB via memory_open_db -> triggers in-place additive v9 -> v10 migration WITHOUT dropping chunks/FTS!
	rw, oerr := memory_open_db(memory_db_path())
	testing.expectf(t, oerr == "" && rw != nil, "open & migrate v9->v10: %s", oerr)
	if rw != nil {
		tc_query(t, rw, 1, "SELECT COUNT(*) FROM chunks")
		tc_query(t, rw, 0, "SELECT tool_calls_ver FROM sources WHERE path = ?1", pi_recent)
		tc_query(t, rw, 0, "SELECT COUNT(*) FROM tool_calls")
		sq.close(rw)
	}
	// Existing FTS search works IMMEDIATELY after migration, before backfill even runs!
	ro := tc_db(t)
	tc_query(t, ro, 1, "SELECT COUNT(*) FROM transcript_fts WHERE transcript_fts MATCH '\"v9_preserved_search_canary\"'")
	ro = tc_rebuild(t)
	tc_query(t, ro, TOOL_CALLS_SCHEMA_VER, "SELECT tool_calls_ver FROM sources WHERE path = ?1", pi_recent)
	tc_query(t, ro, 0, "SELECT tool_calls_ver FROM sources WHERE path = ?1", pi_old)
	tc_query(t, ro, 1, "SELECT COUNT(*) FROM tool_calls")
}

@(test)
tool_calls_review_a_downgrade_and_backfill :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "rev-a-mig")

	now_s := time.time_to_unix(time.now())
	t0 := now_s - 600
	ui := Caller{kind = .UI}

	// Build a live v10 DB with a pi bridge session P and an old (past retention) real Claude session R.
	pi_p := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-02T10-00-00_bridgep.jsonl", env.pi_agent)
	cl_r := fmt.tprintf("%s/projects/alpha/old-real-claude.jsonl", env.claude_a)
	pi_jsonl := fmt.tprintf("%s%s", tc_head(env.proj, "bp1", t0), tc_step(t0+1, "toolu_downgrade_0001", "bash", tc_cmd("git status"), "ok"))
	old_t := now_s - i64(TOOL_CALLS_RETENTION_DAYS + 30) * 86400
	cl_jsonl := fmt.tprintf(
		`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":"old_real_claude_canary"}}}}`+"\n"+
		`{{"type":"assistant","cwd":%q,"timestamp":%q,"message":{{"role":"assistant","id":"msg_r1","model":"claude-sonnet-4-5","content":[{{"type":"tool_use","id":"toolu_unrelated_9999","name":"Bash","input":{{"command":"ls"}}}}]}}}}`+"\n"+
		`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"toolu_unrelated_9999","is_error":false,"content":"a"}}]}}`+`}}`+"\n",
		env.proj, tc_iso_at(old_t),
		env.proj, tc_iso_at(old_t + 1),
		env.proj, tc_iso_at(old_t + 2),
	)
	testing.expect(t, tk_write(pi_p, pi_jsonl))
	testing.expect(t, tk_write(cl_r, cl_jsonl))
	tc_set_mtime(cl_r, old_t)

	ro := tc_rebuild(t, true)
	sid_pi_before := tc_q_int(ro, "SELECT source_id FROM sources WHERE path = ?1", pi_p)
	sid_cl_before := tc_q_int(ro, "SELECT source_id FROM sources WHERE path = ?1", cl_r)
	testing.expect_value(t, sid_pi_before, memory_source_id_for_path(pi_p))
	testing.expect_value(t, sid_cl_before, memory_source_id_for_path(cl_r))
	testing.expect(t, sid_pi_before > 0 && sid_cl_before > 0 && sid_pi_before != sid_cl_before)
	tc_query(t, ro, 1, "SELECT COUNT(*) FROM tool_calls")

	// A downgraded v9 rebuild gives the unrelated Claude source rowid 1.
	raw := tc_v9(t, true)
	if raw == nil do return
	tc_seed_v9(t, raw, env.proj, cl_r, "claude", old_t, 77, "old_real_claude_canary")
	tc_query(t, raw, 1, "SELECT rowid FROM sources WHERE path = ?1", cl_r)
	sq.close(raw)
	// Re-open with v10 core: stale tool_calls from before downgrade MUST be wiped immediately!
	rw, oerr := memory_open_db(memory_db_path())
	testing.expectf(t, oerr == "" && rw != nil, "re-upgrade open: %s", oerr)
	if rw != nil {
		tc_query(t, rw, 0, "SELECT COUNT(*) FROM tool_calls")
		sq.close(rw)
	}

	// Full rebuild produces the EXACT same deterministic source_ids!
	ro = tc_rebuild(t, true)
	tc_query(t, ro, sid_pi_before, "SELECT source_id FROM sources WHERE path = ?1", pi_p)
	tc_query(t, ro, sid_cl_before, "SELECT source_id FROM sources WHERE path = ?1", cl_r)

	// Backfill: verify tool-calls-only backfill preserves existing search entries EVEN WHEN chunks_complete = 0
	// (chunk rowid stays 88!) and skips Codex sources that produce no tool_calls yet.
	codex_p := fmt.tprintf("%s/sessions/2026/12/02/rollout-2026-12-02T10-00-00-c1.jsonl", env.codex_home)
	codex_jsonl := fmt.tprintf(`{{"timestamp":%q,"type":"session_meta","payload":{{"id":"c1","cwd":%q}}}}`+"\n"+`{{"timestamp":%q,"type":"event_msg","payload":{{"type":"user_message","message":"codex_backfill_skip_canary"}}}}`+"\n", tc_iso_at(t0), env.proj, tc_iso_at(t0 + 1))
	testing.expect(t, tk_write(codex_p, codex_jsonl))
	real_cx := fs_real(codex_p)
	raw = tc_v9(t, true)
	if raw == nil do return
	tc_seed_v9(t, raw, env.proj, pi_p, "pi", t0, 88, "preserved_v9_chunk_body", complete = 0)
	tc_seed_v9(t, raw, env.proj, real_cx, "codex", t0)
	sq.close(raw)
	// Review 3 #3: an unchanged v9 source made unreadable (chmod 000) during tool-calls-only backfill
	// MUST keep its chunks/FTS and remain searchable; once readable again, its tool_calls are filled!
	_ = posix.chmod(strings.clone_to_cstring(pi_p, context.temp_allocator), {})
	ro = tc_rebuild(t)
	tc_query(t, ro, 88, "SELECT rowid FROM chunks WHERE source_path = ?1", pi_p)
	r_unreadable := run_command(Memory_Search{query = "preserved_v9_chunk_body"}, ui)
	testing.expectf(t, r_unreadable.ok && strings.contains(r_unreadable.data, `"total":1`), "unreadable unchanged backfill source must stay searchable: %s", r_unreadable.data)
	tc_query(t, ro, 0, "SELECT tool_calls_ver FROM sources WHERE path = ?1", pi_p)
	tc_query(t, ro, 0, "SELECT COUNT(*) FROM tool_calls")

	memory_sync_wait()
	_ = posix.chmod(strings.clone_to_cstring(pi_p, context.temp_allocator), {.IRUSR, .IWUSR})
	ro = tc_rebuild(t)
	// Chunk rowid 88 and its FTS entry MUST be untouched even though chunks_complete = 0!
	tc_query(t, ro, 88, "SELECT rowid FROM chunks WHERE source_path = ?1", pi_p)
	tc_query(t, ro, 1, "SELECT COUNT(*) FROM transcript_fts WHERE transcript_fts MATCH '\"preserved_v9_chunk_body\"'")
	tc_query(t, ro, sid_pi_before, "SELECT source_id FROM sources WHERE path = ?1", pi_p)
	tc_query(t, ro, TOOL_CALLS_SCHEMA_VER, "SELECT tool_calls_ver FROM sources WHERE path = ?1", pi_p)
	tc_query(t, ro, 1, "SELECT COUNT(*) FROM tool_calls WHERE source_id = ?1", fmt.tprintf("%d", sid_pi_before))
	// Codex source must NOT be re-parsed during backfill (tool_calls_ver stays 0 until Codex PR lands!)
	tc_query(t, ro, 0, "SELECT tool_calls_ver FROM sources WHERE path = ?1", real_cx)
}

@(test)
tool_calls_retry_after_claude_account_read_failure :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "account-retry")
	tk_env(t, "HOME", env.root)
	acct := fs_real(env.claude_a)
	alias := fmt.tprintf("%s/alias", fs_real(env.root))
	testing.expect(t, os.symlink(acct, alias) == nil)
	path := fmt.tprintf("%s/projects/sample/session.jsonl", acct)
	now := time.time_to_unix(time.now())
	testing.expect(t, tk_write(path, fmt.tprintf(
		`{{"type":"custom-title","customTitle":"Retry session"}}`+"\n"+
		`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":"retryneedle"}}}}`+"\n"+
		`{{"type":"assistant","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"tool_use","id":"toolu_retry_001","name":"Bash","input":{{"command":"ls"}}}}]}}}}`+"\n"+
		`{{"type":"user","timestamp":%q,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"toolu_retry_001","content":"ok"}}]}}}}`+"\n",
		env.proj, tc_iso_at(now - 3), tc_iso_at(now - 2), tc_iso_at(now - 1),
	)))
	sb: posix.stat_t
	testing.expect(t, posix.lstat(strings.clone_to_cstring(path, context.temp_allocator), &sb) == .OK)

	// The failed pass clears derived rows but must keep history and retry even if the account reverts.
	passes := [?]struct{dir: string, indexed: int}{{acct, 1}, {alias, 0}, {acct, 1}, {acct, 0}}
	for pass in passes {
		os.set_env("CLAUDE_CONFIG_DIR", pass.dir)
		job := memory_sync_job_make(full = false)
		defer memory_sync_job_free(job)
		blocked := pass.dir == alias
		if blocked {
			// Discovered alias is no longer the default; the retained source still is.
			job.chosen_claude = acct
			// Refuse this synthetic inode at open, independently of chmod or process privileges.
			append(&job.cred_ids, Cred_Id{dev = u64(sb.st_dev), inode = u64(sb.st_ino)})
		}
		stats, err := memory_sync_run_job(job)
		testing.expectf(t, err == "", "incremental sync: %s", err)
		testing.expect_value(t, stats.indexed, pass.indexed)
		testing.expect_value(t, stats.docs, 1)
		testing.expect_value(t, stats.chunks > 0, !blocked)
		db := tc_db(t)
		if db == nil do return
		testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM session_stats"), blocked ? i64(0) : i64(1))
		tc_query(t, db, 1, "SELECT COUNT(*) FROM tool_calls")
		tc_query(t, db, memory_source_id_for_path(path), "SELECT source_id FROM sources JOIN tool_calls USING(source_id)")
		if blocked {
			testing.expect(t, stats.incomplete, "failed reindex retained calls owned by the previous default")
			testing.expect_value(t, tc_q_int(db, "SELECT inode FROM sources"), i64(sb.st_ino))
			// Inspect the failed pass without letting memory_sessions launch a fresh sync.
			memory_sync_shutdown()
			defer memory_sync_reset()
			ui := Caller{kind = .UI}
			day := date_from_ns(stamp_of_stat(&sb).mtime)
			scoped := run_command(Memory_Sessions{harness = "claude"}, ui)
			testing.expect(t, scoped.ok && strings.contains(scoped.data, `"total":0`), "alias must not see the original account's session")
			all := run_command(Memory_Sessions{all_accounts = true}, ui)
			testing.expect(t, all.ok && strings.contains(all.data, "Retry session"))
			testing.expect(t, strings.contains(all.data, fmt.tprintf(`"date":%q`, day)), "titled session should retain its file date without stats")
			since := run_command(Memory_Sessions{all_accounts = true, since = day}, ui)
			testing.expect(t, since.ok && strings.contains(since.data, `"total":1`), "since filter should use the retained file date")
		}
	}
	r := run_command(Memory_Search{query = "retryneedle", harness = "claude"}, Caller{kind = .UI})
	testing.expect(t, r.ok && strings.contains(r.data, `"total":1`), "original account should find the recovered transcript")
}

@(test)
tool_calls_review_b_timing_and_parallel :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "rev-b-time")

	now_s := time.time_to_unix(time.now())
	t0 := now_s - 600
	// B0: pi assistant message.timestamp = T, outer timestamp = T+30s, result durationMs = 200 -> duration_ms = 200!
	// Also test fallback when durationMs is absent (outer T+30s -> result outer T+31.5s = 1500ms, NOT 31500ms!),
	// bash_bg -> dur_reliable = 0, and user_wait uses outer timestamp (not message.timestamp).
	pi_p := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-02T11-00-00_timing.jsonl", env.pi_agent)
	pi_jsonl := strings.concatenate({tc_head(env.proj, "tm1", t0),
		tc_step(t0+30, "toolu_pi_dur_001", "bash", tc_cmd("git status"), "ok", elapsed = 250, generation = 30, duration = 200),
		tc_step(t0+70, "toolu_pi_dur_002", "bash", tc_cmd("git diff"), "ok", elapsed = 1500, generation = 30),
		tc_step(t0+80, "toolu_pi_bg_003", "bash_bg", tc_cmd("./build.sh test"), "started sh1", elapsed = 15, duration = 15),
		fmt.tprintf(`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"text","text":"Done."}}]}}}}`+"\n", tc_iso_at(t0+130), (t0+90)*1000),
		tc_user(t0+150, "Next step"),
	}, context.temp_allocator)
	testing.expect(t, tk_write(pi_p, pi_jsonl))

	// B9: Claude Code writes two parallel tool_use entries on separate lines sharing message.id = "msg_par_1"
	// + one background launch (run_in_background: true) -> NONE of the 3 should get dur_reliable = 1!
	cl_p := fmt.tprintf("%s/projects/alpha/parallel-claude.jsonl", env.claude_a)
	cl_jsonl := fmt.tprintf(
		`{{"type":"assistant","cwd":%q,"timestamp":%q,"message":{{"id":"msg_par_1","role":"assistant","model":"claude-sonnet-4-5","content":[{{"type":"tool_use","id":"toolu_cl_p1","name":"Bash","input":{{"command":"git status"}}}}]}}}}`+"\n"+
		`{{"type":"assistant","cwd":%q,"timestamp":%q,"message":{{"id":"msg_par_1","role":"assistant","model":"claude-sonnet-4-5","content":[{{"type":"tool_use","id":"toolu_cl_p2","name":"Bash","input":{{"command":"git diff"}}}}]}}}}`+"\n"+
		`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"toolu_cl_p1","is_error":false,"content":"ok"}}]}}`+`}}`+"\n"+
		`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"toolu_cl_p2","is_error":false,"content":"ok"}}]}}`+`}}`+"\n"+
		`{{"type":"assistant","cwd":%q,"timestamp":%q,"message":{{"id":"msg_bg_1","role":"assistant","model":"claude-sonnet-4-5","content":[{{"type":"tool_use","id":"toolu_cl_bg","name":"Bash","input":{{"command":"./build.sh","run_in_background":true}}}}]}}`+`}}`+"\n"+
		`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"toolu_cl_bg","is_error":false,"content":"running"}}]}}`+`}}`+"\n",
		env.proj, tc_iso_at(t0 + 10),
		env.proj, tc_iso_at(t0 + 10, 10),
		env.proj, tc_iso_at(t0 + 15),
		env.proj, tc_iso_at(t0 + 15),
		env.proj, tc_iso_at(t0 + 20),
		env.proj, tc_iso_at(t0 + 20, 50),
	)
	testing.expect(t, tk_write(cl_p, cl_jsonl))

	ro := tc_rebuild(t, true)
	h1 := tool_calls_hash64("toolu_pi_dur_001")
	h2 := tool_calls_hash64("toolu_pi_dur_002")
	h3 := tool_calls_hash64("toolu_pi_bg_003")
	tc_query(t, ro, 200, fmt.tprintf("SELECT duration_ms FROM tool_calls WHERE call_id_hash = %d", h1))
	tc_query(t, ro, 1, fmt.tprintf("SELECT dur_reliable FROM tool_calls WHERE call_id_hash = %d", h1))
	tc_query(t, ro, 1500, fmt.tprintf("SELECT duration_ms FROM tool_calls WHERE call_id_hash = %d", h2))
	tc_query(t, ro, 1, fmt.tprintf("SELECT dur_reliable FROM tool_calls WHERE call_id_hash = %d", h2))
	tc_query(t, ro, 0, fmt.tprintf("SELECT dur_reliable FROM tool_calls WHERE call_id_hash = %d", h3))
	tc_query(t, ro, 0, "SELECT user_wait_gaps FROM session_stats WHERE source_path = ?1", fs_real(pi_p))

	// Claude parallel batch + background launch -> 0 reliable durations!
	tc_query(t, ro, 3, "SELECT COUNT(*)" + TC_FROM + "s.path = ?1", cl_p)
	tc_query(t, ro, 0, "SELECT COUNT(*)" + TC_FROM + "s.path = ?1 AND tc.dur_reliable = 1", fs_real(cl_p))

	// Move the activation marker across the second result, not its call.
	// Force a re-read by changing the stamp; the eligible set can only shrink.
	testing.expect_value(t, memory_read_schema_version(ro), "12")
	cut := (t0+71)*1000 + 500
	for delta in 0 ..= 1 {
		tc_exec(t, fmt.tprintf("UPDATE meta SET value='%d' WHERE key='tool_fact_start_ms'", cut+i64(delta)))
		tc_set_mtime(pi_p, t0+200+i64(delta))
		ro = tc_rebuild(t)
		tc_query(t, ro, cut+i64(delta), "SELECT value FROM meta WHERE key='tool_fact_start_ms'")
		tc_query(t, ro, 1+i64(delta), "SELECT COUNT(*)" + TC_FROM + "s.path=?1 AND fact_ver=0 AND fact_bits=0", pi_p)
		tc_query(t, ro, 2-i64(delta), "SELECT COUNT(*)" + TC_FROM + "s.path=?1 AND fact_ver=1 AND fact_bits>0", pi_p)
		ver := tc_q_int(ro, fmt.tprintf("SELECT fact_ver FROM tool_calls WHERE call_id_hash=%d", h2))
		bits := tc_q_int(ro, fmt.tprintf("SELECT fact_bits FROM tool_calls WHERE call_id_hash=%d", h2))
		testing.expect_value(t, ver, 1-i64(delta))
		want := Tool_Call_Row{tool_name = "bash", op_class = "bash:git diff", duration_ms = 1500, dur_reliable = true}
		if delta == 0 {
			want.facts = {provenance = .Trusted_Tool_Event, outcome = .Success, execution_mode = .Foreground, coverage = .Complete}
		}
		schema := tc_q_int(ro, "SELECT tool_calls_ver FROM sources WHERE path=?1", pi_p)
		testing.expect(t, tool_call_row_check(want, int(schema), TOOL_CALLS_NORMALIZER_VER, ver, bits))
	}
}

@(test)
tool_calls_privacy_redaction_and_retention :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "privacy")

	now_s := time.time_to_unix(time.now())
	t0 := now_s - 120
	pi_path := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T12-00-00_priv.jsonl", env.pi_agent)
	// Check both canaries before line selection can discard the PEM body.
	token :: "sk-live-secret99999999999999"
	curl_error :: "Error: failed for alice@secret.example with token Bearer " + token + " and -----BEGIN RSA PRIVATE KEY-----\nMIIEowPRIVKEYCANARY\n-----END RSA PRIVATE KEY-----"
	clean := strings.to_lower(memory_redact(curl_error), context.temp_allocator)
	testing.expect(t, !strings.contains(clean, strings.to_lower(token, context.temp_allocator)), "curl token leaked")
	testing.expect(t, !strings.contains(clean, "miieowprivkeycanary"), "PEM body leaked")
	pi_jsonl := strings.concatenate({tc_head(env.proj, "priv1", t0),
		tc_step(t0+1, "toolu_priv_000001", "bash", tc_cmd("cat ~/.ssh/id_rsa"), "cat: ~/.ssh/id_rsa: Permission denied SECRET_SSH_CANARY_991", true),
		tc_step(t0+3, "toolu_priv_000002", "bash", tc_cmd("sops -d secrets.yaml"), "sops error SECRET_SOPS_CANARY_992", true),
		tc_step(t0+5, "toolu_priv_000003", "bash", tc_cmd("curl -H 'Authorization: Bearer " + token + "' https://example.com"), curl_error, true),
		tc_step(t0+7, "toolu_priv_000004", "bash", tc_cmd("env | grep TOKEN"), "env error SECRET_ENV_CANARY_993", true),
		tc_step(t0+9, "toolu_priv_000005", "bash", tc_cmd("gh auth token"), "gh error SECRET_GH_CANARY_994", true),
		tc_step(t0+11, "toolu_priv_000006", "bash", tc_cmd("kubectl get secret prod-db -o yaml"), "kubectl error SECRET_K8S_CANARY_995", true),
		tc_step(t0+13, "toolu_priv_000007", "read", `{"path":"~/.ssh/id_rsa"}`, "read failed SECRET_READ_SSH_CANARY_996", true),
		fmt.tprintf(`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","stopReason":"error","errorMessage":"Failed reading ~/.ssh/id_rsa: SECRET_END_ERR_CANARY_997","content":[]}}}}`+"\n", tc_iso_at(t0+15)),
	}, context.temp_allocator)
	testing.expect(t, tk_write(pi_path, pi_jsonl))
	pi_path2 := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T12-05-00_priv2.jsonl", env.pi_agent)
	pi_jsonl2 := strings.concatenate({tc_head(env.proj, "priv2", t0+20),
		fmt.tprintf(`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","stopReason":"error","errorMessage":"sops -d secrets.yaml failed: SECRET_END_SOPS_CANARY_998","content":[]}}}}`+"\n", tc_iso_at(t0+21)),
	}, context.temp_allocator)
	testing.expect(t, tk_write(pi_path2, pi_jsonl2))
	db := tc_rebuild(t, true)
	// Secret-path calls (`cat ~/.ssh/id_rsa`, `read ~/.ssh/id_rsa`) collapse to `<secret_redacted>` + arg_hash=0 + err_sig=`<secret_redacted>`.
	tc_query(t, db, 2, "SELECT COUNT(*) FROM tool_calls tc JOIN tool_strings op ON op.id = tc.op_id JOIN tool_strings es ON es.id = tc.err_sig_id WHERE op.val = '<secret_redacted>' AND tc.arg_hash = 0 AND es.val = '<secret_redacted>'")
	// Denylist-only shell commands keep their op_class template, zero arg_hash, and suppress err_sig to `<secret_redacted>`.
	for want_op in ([]string{"bash:sops", "bash:grep", "bash:gh auth", "bash:kubectl get"}) {
		tc_query(t, db, 1, "SELECT COUNT(*) FROM tool_calls tc JOIN tool_strings op ON op.id = tc.op_id JOIN tool_strings es ON es.id = tc.err_sig_id WHERE op.val = ?1 AND tc.arg_hash = 0 AND es.val = '<secret_redacted>'", want_op)
	}
	// Secret-leaking session endings suppress session_stats.end_error_sig to `<secret_redacted>`.
	tc_query(t, db, 2, "SELECT COUNT(*) FROM session_stats WHERE ended_in_error = 1 AND end_error_sig = '<secret_redacted>'")

	// Case-insensitive leak checks across both tool_strings and session_stats.end_error_sig.
	for leak in ([]string{
		"SECRET_SSH_CANARY_991", "SECRET_SOPS_CANARY_992", "SECRET_ENV_CANARY_993",
		"SECRET_GH_CANARY_994", "SECRET_K8S_CANARY_995", "SECRET_READ_SSH_CANARY_996",
		"SECRET_END_ERR_CANARY_997", "SECRET_END_SOPS_CANARY_998",
		"id_rsa", "secrets.yaml", token, "alice@secret.example", "MIIEowPRIVKEYCANARY",
	}) {
		tc_query(t, db, 0, "SELECT COUNT(*) FROM tool_strings WHERE instr(lower(val), lower(?1)) > 0", leak)
		tc_query(t, db, 0, "SELECT COUNT(*) FROM session_stats WHERE instr(lower(end_error_sig), lower(?1)) > 0", leak)
	}
	rw, err := sq.open_readwrite(memory_db_path())
	if !testing.expectf(t, err == "" && rw != nil, "open: %s", err) do return
	defer sq.close(rw)

	// Pin the prune clock to meta.tool_calls_last_prune_s recorded by Memory_Rebuild above,
	// rather than pre-rebuild now_s (a 1 s wall-clock tick during rebuild makes now_s < last_s).
	last_prune_s := tc_q_int(rw, "SELECT CAST(value AS INTEGER) FROM meta WHERE key = 'tool_calls_last_prune_s'")
	testing.expect(t, last_prune_s > 0, "Memory_Rebuild must record meta.tool_calls_last_prune_s")
	old_ms := (last_prune_s - i64(TOOL_CALLS_RETENTION_DAYS + 5) * 86400) * 1000
	testing.expect_value(t, sq.exec(rw, fmt.tprintf(`INSERT INTO tool_strings(val) VALUES ('orphan_prune_canary');
		UPDATE tool_calls SET ts_ms = %d, err_sig_id = (SELECT id FROM tool_strings WHERE val = 'orphan_prune_canary') WHERE id = (SELECT MIN(id) FROM tool_calls);
		INSERT INTO tool_calls(source_id, ts_ms, tool_id, op_id) VALUES (1, 0, 1, 1);`, old_ms)), "")
	for day in 0 ..= 1 {
		pruned, perr := memory_prune_expired_tool_calls(rw, last_prune_s+i64(day)*86400)
		testing.expect_value(t, perr, "")
		testing.expect_value(t, pruned, day*2) // daily gate, then expired + zero timestamp
		tc_query(t, rw, i64(8-day*2), "SELECT COUNT(*) FROM tool_calls")
		tc_query(t, rw, i64(1-day), "SELECT COUNT(*) FROM tool_strings WHERE val = 'orphan_prune_canary'")
	}
}

// Upgrading from tool_calls_ver 2 or 3 re-normalises all in-retention transcripts (including
// transcripts started within the old 60-day window — no restamp shortcut across a normaliser bump),
// refreshes session_stats.end_error_sig, and purges orphaned leaked rows from tool_strings.
@(test)
tool_calls_widened_retention_backfills_indexed_transcripts :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "widen")

	now_s := time.time_to_unix(time.now())
	write_session :: proc(env: ^Tc_Test_Env, name, id: string, at: i64, secret_err := false) -> string {
		path := fmt.tprintf("%s/sessions/--repo-alpha--/%s.jsonl", env.pi_agent, name)
		call := fmt.tprintf("toolu_%s_000001", id)
		body: string
		if secret_err {
			body = fmt.tprintf("%s%s%s",
				tc_head(env.proj, id, at),
				tc_step(at+1, call, "bash", tc_cmd("sops -d secrets.yaml"), "sops error MIGRATION_LEAK_CANARY", true),
				fmt.tprintf(`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","stopReason":"error","errorMessage":"Failed reading ~/.ssh/id_rsa: MIGRATION_END_CANARY","content":[]}}}}`+"\n", tc_iso_at(at+2)),
			)
		} else {
			body = fmt.tprintf("%s%s", tc_head(env.proj, id, at), tc_step(at+1, call, "bash", tc_cmd("git status"), "ok"))
		}
		ok := tk_write(path, body)
		if !ok do return ""
		tc_set_mtime(path, at + 3)
		return fs_real(path)
	}
	// "old" started 61 days ago (dropped under 60-day retention); "v2_recent" and "v3_recent"
	// started within 60 days and carry simulated pre-v4 leaked err_sig / end_error_sig values.
	old_path := write_session(&env, "2026-10-01T10-00-00_old", "old", now_s - 61 * 86400)
	v2_path := write_session(&env, "2026-10-03T10-00-00_v2", "v2", now_s - 59 * 86400, secret_err = true)
	v3_path := write_session(&env, "2026-10-04T10-00-00_v3", "v3", now_s - 10 * 86400, secret_err = true)
	testing.expect(t, old_path != "" && v2_path != "" && v3_path != "")

	tool_calls_retention_days = 60
	rw := tc_rebuild(t)
	tc_query(t, rw, 0, "SELECT COUNT(*)" + TC_FROM + "s.path = ?1", old_path)
	tc_query(t, rw, 1, "SELECT COUNT(*)" + TC_FROM + "s.path = ?1", v2_path)
	tc_query(t, rw, 1, "SELECT COUNT(*)" + TC_FROM + "s.path = ?1", v3_path)

	// Simulate an upgraded DB stamped v2/v3 with pre-existing leaked tool_strings and end_error_sig.
	tc_exec(t, fmt.tprintf(`
		INSERT INTO tool_strings(val) VALUES ('bash:sops error migration_leak_v2_canary'), ('bash:sops error migration_leak_v3_canary');
		UPDATE tool_calls SET err_sig_id = (SELECT id FROM tool_strings WHERE val = 'bash:sops error migration_leak_v2_canary')
			WHERE source_id = (SELECT source_id FROM sources WHERE path = '%s');
		UPDATE tool_calls SET err_sig_id = (SELECT id FROM tool_strings WHERE val = 'bash:sops error migration_leak_v3_canary')
			WHERE source_id = (SELECT source_id FROM sources WHERE path = '%s');
		UPDATE session_stats SET end_error_sig = 'session:failed reading <path>: migration_end_v2_canary' WHERE source_path = '%s';
		UPDATE session_stats SET end_error_sig = 'session:failed reading <path>: migration_end_v3_canary' WHERE source_path = '%s';
		UPDATE sources SET tool_calls_ver = 2 WHERE path IN ('%s', '%s');
		UPDATE sources SET tool_calls_ver = 3 WHERE path = '%s';`,
		v2_path, v3_path, v2_path, v3_path, old_path, v2_path, v3_path))

	// Before incremental sync, atlas_problems must report reindexing=true for v2/v3 DBs.
	ro_pre, pre_err := sq.open_readonly(memory_db_path())
	if !testing.expectf(t, pre_err == "" && ro_pre != nil, "reopen pre-upgrade db: %s", pre_err) do return
	_, reindexing_before, perr := atlas_problems_detect(ro_pre, Memory_Scope{allow_pi = true}, 14, "", now_s)
	sq.close(ro_pre)
	testing.expect_value(t, perr, "")
	testing.expect(t, reindexing_before, "v2/v3 DB must report reindexing=true until v4 backfill completes")

	tool_calls_retention_days = TOOL_CALLS_RETENTION_DAYS
	ro := tc_rebuild(t)
	tc_query(t, ro, 1, "SELECT COUNT(*)" + TC_FROM + "s.path = ?1", old_path)
	tc_query(t, ro, 1, "SELECT COUNT(*)" + TC_FROM + "s.path = ?1", v2_path)
	tc_query(t, ro, 1, "SELECT COUNT(*)" + TC_FROM + "s.path = ?1", v3_path)
	tc_query(t, ro, TOOL_CALLS_SCHEMA_VER, "SELECT tool_calls_ver FROM sources WHERE path = ?1", old_path)
	tc_query(t, ro, TOOL_CALLS_SCHEMA_VER, "SELECT tool_calls_ver FROM sources WHERE path = ?1", v2_path)
	tc_query(t, ro, TOOL_CALLS_SCHEMA_VER, "SELECT tool_calls_ver FROM sources WHERE path = ?1", v3_path)
	// Re-normalised rows carry `<secret_redacted>` and every pre-existing leaked canary is purged.
	tc_query(t, ro, 2, "SELECT COUNT(*) FROM tool_calls tc JOIN tool_strings es ON es.id = tc.err_sig_id WHERE es.val = '<secret_redacted>'")
	tc_query(t, ro, 2, "SELECT COUNT(*) FROM session_stats WHERE ended_in_error = 1 AND end_error_sig = '<secret_redacted>'")
	for leak in ([]string{"migration_leak_v2_canary", "migration_leak_v3_canary", "migration_leak_canary", "migration_end_v2_canary", "migration_end_v3_canary", "migration_end_canary"}) {
		tc_query(t, ro, 0, "SELECT COUNT(*) FROM tool_strings WHERE instr(lower(val), lower(?1)) > 0", leak)
		tc_query(t, ro, 0, "SELECT COUNT(*) FROM session_stats WHERE instr(lower(end_error_sig), lower(?1)) > 0", leak)
	}
	_, reindexing_after, perr2 := atlas_problems_detect(ro, Memory_Scope{allow_pi = true}, 14, "", now_s)
	testing.expect_value(t, perr2, "")
	testing.expect(t, !reindexing_after, "v4 backfill must clear reindexing")
}

// The v11 upgrade must preserve rows and install the very index used by
// both expiry and the deterministic (timestamp, id) row ceiling.
@(test)
tool_calls_v12_index_and_row_ceiling :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	tc_env_setup(t, "ceiling")
	tc_rebuild(t, true)
	tc_exec(t, `DROP INDEX IF EXISTS idx_tool_calls_ts;
		INSERT INTO tool_calls(source_id, ts_ms) VALUES (1, 1000);
		INSERT OR REPLACE INTO meta(key, value) VALUES ('schema_version', '11');`)
	rw, err := memory_open_db(memory_db_path())
	if !testing.expectf(t, err == "" && rw != nil, "open v11: %s", err) do return
	defer sq.close(rw)
	testing.expect_value(t, memory_read_schema_version(rw), MEMORY_SCHEMA_VERSION)
	tc_query(t, rw, 1, "SELECT COUNT(*) FROM tool_calls")
	tc_query(t, rw, 1, "SELECT COUNT(*) FROM sqlite_master WHERE name = 'idx_tool_calls_ts'")
	tc_query(t, rw, 0, "SELECT COUNT(*) FROM meta WHERE key = 'needs_vacuum'")
	now_s := time.time_to_unix(time.now())
	tt := (now_s - 86400) * 1000
	testing.expect_value(t, sq.exec(rw, fmt.tprintf(`DELETE FROM tool_calls;
		INSERT INTO tool_calls(id, source_id, ts_ms) VALUES (1, 1, %d), (2, 1, %d), (3, 1, %d), (4, 1, %d), (5, 1, %d);
		DELETE FROM meta WHERE key = 'tool_calls_last_prune_s';`, tt, tt, tt + 1, tt, tt + 2)), "")

	tool_calls_max_rows = 3
	pruned, perr := memory_prune_expired_tool_calls(rw, now_s)
	testing.expect_value(t, perr, "")
	testing.expect_value(t, pruned, 2)
	tc_query(t, rw, 1, "SELECT group_concat(id, ',') = '3,4,5' FROM (SELECT id FROM tool_calls ORDER BY id)")
	plan :: proc(db: ^sq.DB, q: string) -> string {
		b := strings.builder_make(context.temp_allocator)
		st, _ := sq.prepare_any(db, strings.concatenate({"EXPLAIN QUERY PLAN ", q}, context.temp_allocator))
		if st == nil do return ""
		defer sq.finalize(st)
		for sq.step(st) == sq.ROW {
			strings.write_string(&b, sq.column_text(st, 3))
			strings.write_byte(&b, ';')
		}
		return strings.to_string(b)
	}
	p_del := plan(rw, "DELETE FROM tool_calls WHERE ts_ms < 1")
	testing.expectf(t, strings.contains(p_del, "idx_tool_calls_ts"), "the expiry delete uses idx_tool_calls_ts: %s", p_del)
	p_cap := plan(rw, "SELECT id FROM tool_calls ORDER BY ts_ms ASC, id ASC LIMIT 1")
	testing.expectf(t, strings.contains(p_cap, "idx_tool_calls_ts") && !strings.contains(p_cap, "TEMP B-TREE"), "the ceiling walks idx_tool_calls_ts without a sort: %s", p_cap)
}

// Scale, performance (perf_expect), pass-budget pause, and measured bytes/row on 500 subagents + 50 shadows (10,000 tool calls).
@(test)
tool_calls_perf_and_row_size_10000 :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "perf-10k")

	now_s := time.time_to_unix(time.now())
	t0 := now_s - 3600

	// Build 500 nested pi subagent runs × 20 tool calls each = 10,000 tool calls,
	// plus 50 Claude bridge shadow logs mirroring the first 50 subagents (must all deduplicate to 0!).
	parent_stem := "2026-12-01T08-00-00_perfparent"
	cmds := [?]string{
		"git status", "git diff --stat", "./build.sh test", "python3 -m pytest tests/",
		"rg needle src/", "ls src/core", "odin check src/core", "sed -i 's/a/b/' a.txt",
	}
	models := [?]string{"claude-sonnet-4-5", "claude-opus-4-5", "gpt-5.4"}

	// Sessions start five seconds apart, so each timestamp is reused up to
	// eight times. Keep the measured cold index pass and input bytes unchanged.
	stamps := make([][2]string, 500*5+20, context.temp_allocator)
	for &stamp, i in stamps do stamp = {tc_iso_at(t0+i64(i)), tc_iso_at(t0+i64(i), 100)}
	for &cmd in cmds do cmd = tc_cmd(cmd)
	sb, cb := strings.builder_make(context.temp_allocator), strings.builder_make(context.temp_allocator)

	for s_i in 0 ..< 500 {
		strings.builder_reset(&sb)
		m := models[s_i % len(models)]
		base_t := t0 + i64(s_i * 5)
		fmt.sbprintf(&sb, `{{"type":"session","version":3,"id":"sub_%d","timestamp":%q,"cwd":%q}}`+"\n", s_i, tc_iso_at(base_t), env.proj)
		fmt.sbprintf(&sb, `{{"type":"model_change","provider":"anthropic","modelId":%q}}`+"\n", m)

		make_shadow := s_i < 50
		if make_shadow do strings.builder_reset(&cb)

		for c_i in 0 ..< 20 {
			cid := fmt.tprintf("toolu_perf_%04d_%04d", s_i, c_i)
			cmd := cmds[(s_i + c_i) % len(cmds)]
			is_err := (c_i == 19) && (s_i % 2 == 0) // 250 errors (~2.5% realistic rate)
			out := is_err ? "sed: 1: \"s/a/b/\": invalid command code ," : "ok"
			ts_c := (base_t + i64(c_i)) * 1000
			ts_r := ts_c + i64(50 + (c_i * 37) % 900)
			stamp := stamps[s_i*5+c_i]
			fmt.sbprintf(&sb, TC_PI_STEP, stamp[0], ts_c, "", cid, "bash", cmd, stamp[1], ts_r, "", cid, "bash", is_err, out)
			if make_shadow {
				fmt.sbprintf(&cb, TC_CLAUDE_STEP, env.proj, stamp[0], m, cid, "mcp__custom-tools__bash", cmd,
					env.proj, stamp[1], cid, is_err, out)
			}
		}

		sub_p := fmt.tprintf("%s/sessions/--repo-alpha--/%s/r%04d/run-1/session.jsonl", env.pi_agent, parent_stem, s_i)
		testing.expect(t, tk_write(sub_p, strings.to_string(sb)))
		if make_shadow {
			sh_p := fmt.tprintf("%s/projects/alpha/shadow-%04d.jsonl", env.claude_a, s_i)
			testing.expect(t, tk_write(sh_p, strings.to_string(cb)))
		}
	}

	// Verify pass-budget pause triggers when budgeted=true and budget is tiny (resumable across passes).
	memory_sync_pass_budget = 1 * time.Nanosecond
	job_b := memory_sync_job_make(full = true, budgeted = true)
	defer memory_sync_job_free(job_b)
	bstats, berr := memory_sync_run_job(job_b)
	testing.expectf(t, berr == "", "budgeted sync error: %s", berr)
	testing.expect(t, bstats.budget_paused, "budgeted sync must pause when pass budget expires")
	testing.expect(t, bstats.indexed > 0 && bstats.indexed < 550, "budgeted sync must stop before indexing all 550 files")

	// Measure full cold backfill on the calling thread via memory_sync_run_job so thread_cpu_now captures all indexing CPU!
	memory_sync_pass_budget = MEMORY_SYNC_PASS_BUDGET
	job := memory_sync_job_make(full = true, budgeted = false)
	defer memory_sync_job_free(job)
	wall0 := time.tick_now()
	cpu0 := thread_cpu_now()
	stats, serr := memory_sync_run_job(job)
	cpu_took := thread_cpu_since(cpu0)
	wall_took := time.tick_since(wall0)

	testing.expectf(t, serr == "", "perf sync error: %s", serr)
	perf_expect(t, "tool_calls_index_500_subagents_50_shadows_10k_calls", cpu_took, 4500 * time.Millisecond)

	// Verify exact counts & measure tool_calls bytes/row (table + all 4 indexes via used-page delta).
	db_path := memory_db_path()
	rw, oerr := sq.open_readwrite(db_path)
	testing.expectf(t, oerr == "" && rw != nil, "open db for size check: %s", oerr)
	if rw != nil {
		tc_count := tc_q_int(rw, "SELECT COUNT(*) FROM tool_calls")
		dedup_sql :: "SELECT COUNT(*)" + TC_FROM + TOOL_CALLS_DEDUP_PREDICATE_SQL
		dedup_count := tc_q_int(rw, dedup_sql)
		testing.expect_value(t, tc_count, i64(11_000)) // 500 subagents*20 + 50 Claude mirrors*20
		testing.expect_value(t, dedup_count, i64(10_000)) // read-time dedup removes all 1,000 mirror rows

		page_sz := tc_q_int(rw, "PRAGMA page_size")
		used_with := tc_q_int(rw, "PRAGMA page_count") - tc_q_int(rw, "PRAGMA freelist_count")

		testing.expect_value(t, sq.exec(rw, "DROP TABLE tool_calls; DROP TABLE tool_strings;"), "")
		used_without := tc_q_int(rw, "PRAGMA page_count") - tc_q_int(rw, "PRAGMA freelist_count")
		sq.close(rw)

		tc_bytes := (used_with - used_without) * page_sz
		bpr := f64(tc_bytes) / f64(tc_count)
		testing.expect(t, tc_bytes > 0, "tool_calls table+indexes size must be > 0")
		fmt.printfln(
			"METRIC tool_calls_10k: rows=%d dedup=%d indexed=%d cpu=%.1fms wall=%.1fms used_pages=%d->%d(sz=%d) tc_bytes=%d bytes_per_row=%.1f",
			tc_count, dedup_count, stats.indexed,
			f64(cpu_took) / f64(time.Millisecond),
			f64(wall_took) / f64(time.Millisecond),
			used_with, used_without, page_sz,
			tc_bytes, bpr,
		)
	}
}

@(test)
tool_calls_orphan_tool_strings_gc_durable_and_zero_steady_state :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "orphan-gc")
	now_s := time.time_to_unix(time.now())
	t0 := now_s - 600

	p1 := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T10-00-00_live.jsonl", env.pi_agent)
	body1 := strings.concatenate({
		tc_head(env.proj, "live1", t0),
		tc_step(t0+1, "toolu_gc_000001", "bash", tc_cmd("git status"), "ok"),
	}, context.temp_allocator)
	testing.expect(t, tk_write(p1, body1))
	tc_set_mtime(p1, t0 + 5)

	_ = tc_rebuild(t, true)

	// (a) Normal steady-state v4 append must NOT set tool_strings_prune_needed and must NOT scan/delete unreferenced rows.
	tc_exec(t, "INSERT INTO tool_strings(val) VALUES ('steady_state_orphan_probe');")
	body2 := strings.concatenate({
		body1,
		tc_step(t0+10, "toolu_gc_000002", "bash", tc_cmd("git diff"), "ok"),
	}, context.temp_allocator)
	testing.expect(t, tk_write(p1, body2))
	tc_set_mtime(p1, t0 + 15)

	job_live := memory_sync_job_make(full = false, budgeted = false)
	defer memory_sync_job_free(job_live)
	st_live, err_live := memory_sync_run_job(job_live)
	testing.expect_value(t, err_live, "")
	testing.expect_value(t, st_live.indexed, 1)
	db := tc_db(t)
	tc_query(t, db, 0, "SELECT COUNT(*) FROM meta WHERE key = 'tool_strings_prune_needed'")
	tc_query(t, db, 1, "SELECT COUNT(*) FROM tool_strings WHERE val = 'steady_state_orphan_probe'")

	// (b) Single-scan GC preserves strings referenced by each of model_id, tool_id, op_id, err_sig_id
	// and deletes orphans when triggered via durable meta flag (surviving simulated interruption).
	tc_exec(t, fmt.tprintf(`
		INSERT INTO tool_strings(val) VALUES
			('ref_model_keep'), ('ref_tool_keep'), ('ref_op_keep'), ('ref_err_keep'), ('orphan_gc_victim');
		INSERT INTO tool_calls(source_id, ts_ms, model_id, tool_id, op_id, err_sig_id)
		VALUES (
			(SELECT source_id FROM sources WHERE path = '%s'),
			%d,
			(SELECT id FROM tool_strings WHERE val = 'ref_model_keep'),
			(SELECT id FROM tool_strings WHERE val = 'ref_tool_keep'),
			(SELECT id FROM tool_strings WHERE val = 'ref_op_keep'),
			(SELECT id FROM tool_strings WHERE val = 'ref_err_keep')
		);
		INSERT OR REPLACE INTO meta(key, value) VALUES ('tool_strings_prune_needed', '1');`,
		fs_real(p1), (t0 + 20) * 1000))

	job_flag := memory_sync_job_make(full = false, budgeted = false)
	defer memory_sync_job_free(job_flag)
	st_flag, err_flag := memory_sync_run_job(job_flag)
	testing.expect_value(t, err_flag, "")
	testing.expect_value(t, st_flag.indexed, 0)
	db = tc_db(t)
	tc_query(t, db, 0, "SELECT COUNT(*) FROM meta WHERE key = 'tool_strings_prune_needed'")
	tc_query(t, db, 0, "SELECT COUNT(*) FROM tool_strings WHERE val IN ('steady_state_orphan_probe', 'orphan_gc_victim')")
	for kept in ([]string{"ref_model_keep", "ref_tool_keep", "ref_op_keep", "ref_err_keep"}) {
		tc_query(t, db, 1, "SELECT COUNT(*) FROM tool_strings WHERE val = ?1", kept)
	}

	// (c) Source removal sets durable flag and purges orphaned tool_strings immediately inside 24h prune gate.
	p2 := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T10-05-00_rem.jsonl", env.pi_agent)
	body_rem := strings.concatenate({
		tc_head(env.proj, "rem1", t0+30),
		tc_step(t0+31, "toolu_gc_rem_01", "bash", tc_cmd("git status"), "fatal: removed_source_err_marker_xyz", true),
	}, context.temp_allocator)
	testing.expect(t, tk_write(p2, body_rem))
	tc_set_mtime(p2, t0 + 35)
	_ = tc_rebuild(t, false)
	tc_query(t, tc_db(t), 1, "SELECT COUNT(*) FROM tool_strings WHERE instr(val, 'removed_source_err_marker_xyz') > 0")

	testing.expect_value(t, os.remove(p2), nil)
	_ = tc_rebuild(t, false)
	db = tc_db(t)
	tc_query(t, db, 0, "SELECT COUNT(*) FROM tool_strings WHERE instr(val, 'removed_source_err_marker_xyz') > 0")
	tc_query(t, db, 0, "SELECT COUNT(*) FROM meta WHERE key = 'tool_strings_prune_needed'")
}

@(test)
tool_calls_partial_scan_pre_v4_upgrade_fail_closed :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "partial-v4")
	memory_max_transcript_bytes, memory_max_stats_stream_bytes = 3500, 5000
	now_s := time.time_to_unix(time.now())
	at := now_s - 3600

	path := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T09-00-00_partial.jsonl", env.pi_agent)
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, tc_head(env.proj, "partial_v4", at))
	for j in 1 ..= 18 {
		id := fmt.tprintf("toolu_pv4_%06d", j)
		strings.write_string(&b, tc_step(at+i64(j*10), id, "bash", tc_cmd(fmt.tprintf("git status --step-%04d", j)), fmt.tprintf("ok %04d", j)))
	}
	testing.expect(t, i64(strings.builder_len(b)) > memory_max_stats_stream_bytes, "fixture must trigger partial_scan")
	testing.expect(t, tk_write(path, strings.to_string(b)))
	tc_set_mtime(path, at + 200)
	_ = tc_rebuild(t, true)
	real_path := fs_real(path)

	// Seed an unredacted pre-tail row (earlier than tail_min_ts_ms) and downgrade source to pre-v4.
	tc_exec(t, fmt.tprintf(`
		INSERT INTO tool_strings(val) VALUES ('bash:pre_tail_leaked_secret_canary');
		INSERT INTO tool_calls(source_id, ts_ms, call_id_hash, tool_id, op_id, is_error, err_sig_id)
		VALUES (
			(SELECT source_id FROM sources WHERE path = '%s'),
			%d,
			%d,
			(SELECT id FROM tool_strings WHERE val = 'bash'),
			(SELECT id FROM tool_strings WHERE val = 'bash:git status'),
			1,
			(SELECT id FROM tool_strings WHERE val = 'bash:pre_tail_leaked_secret_canary')
		);
		UPDATE sources SET tool_calls_ver = 3 WHERE path = '%s';`,
		real_path, (at + 1) * 1000, tool_calls_hash64("toolu_pretail_leak_001"), real_path))

	// Incremental sync upgrades pre-v4 partial_scan source fail-closed: wipes pre-tail leak + tool_strings orphan.
	db := tc_rebuild(t, false)
	tc_query(t, db, TOOL_CALLS_SCHEMA_VER, "SELECT tool_calls_ver FROM sources WHERE path = ?1", real_path)
	tc_query(t, db, 0, fmt.tprintf("SELECT COUNT(*) FROM tool_calls WHERE call_id_hash = %d", tool_calls_hash64("toolu_pretail_leak_001")))
	tc_query(t, db, 0, "SELECT COUNT(*) FROM tool_strings WHERE val = 'bash:pre_tail_leaked_secret_canary'")
	v4_after_upgrade := tc_q_int(db, "SELECT COUNT(*)" + TC_FROM + "s.path = ?1", real_path)
	testing.expect(t, v4_after_upgrade > 0, "tail rows must be present after v4 upgrade")

	// Subsequent v4 partial_scan still preserves v4 pre-tail rows.
	for j in 19 ..= 25 {
		id := fmt.tprintf("toolu_pv4_%06d", j)
		strings.write_string(&b, tc_step(at+i64(j*10), id, "bash", tc_cmd(fmt.tprintf("git status --step-%04d", j)), fmt.tprintf("ok %04d", j)))
	}
	testing.expect(t, tk_write(path, strings.to_string(b)))
	tc_set_mtime(path, at + 300)
	db = tc_rebuild(t, false)
	v4_after_append := tc_q_int(db, "SELECT COUNT(*)" + TC_FROM + "s.path = ?1", real_path)
	testing.expectf(t, v4_after_append == v4_after_upgrade + 7, "v4 partial_scan must preserve prior v4 rows: before=%d after=%d", v4_after_upgrade, v4_after_append)
}

@(test)
tool_calls_old_pre_v4_end_error_sig_scrubbed :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "old-end-err")
	now_s := time.time_to_unix(time.now())
	old_at := now_s - i64(TOOL_CALLS_RETENTION_DAYS + 20) * 86400

	err_p := fmt.tprintf("%s/sessions/--repo-alpha--/2026-01-01T10-00-00_old_err.jsonl", env.pi_agent)
	ok_p := fmt.tprintf("%s/sessions/--repo-alpha--/2026-01-01T10-05-00_old_ok.jsonl", env.pi_agent)
	testing.expect(t, tk_write(err_p, fmt.tprintf("%s%s",
		tc_head(env.proj, "old_err", old_at),
		fmt.tprintf(`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","stopReason":"error","errorMessage":"Failed reading ~/.ssh/id_rsa: OLD_END_ERR_CANARY_200D","content":[]}}}}`+"\n", tc_iso_at(old_at+1)),
	)))
	testing.expect(t, tk_write(ok_p, fmt.tprintf("%s%s",
		tc_head(env.proj, "old_ok", old_at),
		tc_step(old_at+1, "toolu_old_ok_01", "bash", tc_cmd("git status"), "ok"),
	)))
	tc_set_mtime(err_p, old_at + 5)
	tc_set_mtime(ok_p, old_at + 5)

	_ = tc_rebuild(t, true)
	err_real, ok_real := fs_real(err_p), fs_real(ok_p)

	tc_exec(t, fmt.tprintf(`
		UPDATE session_stats SET end_error_sig = 'session:failed reading <path>: old_end_err_canary_200d' WHERE source_path = '%s';
		UPDATE sources SET tool_calls_ver = 3 WHERE path IN ('%s', '%s');`,
		err_real, err_real, ok_real))

	job := memory_sync_job_make(full = false, budgeted = false)
	defer memory_sync_job_free(job)
	st, serr := memory_sync_run_job(job)
	testing.expect_value(t, serr, "")
	testing.expect_value(t, st.indexed, 1) // only the error-ending >180d transcript is re-parsed

	db := tc_db(t)
	tc_query(t, db, TOOL_CALLS_SCHEMA_VER, "SELECT tool_calls_ver FROM sources WHERE path = ?1", err_real)
	tc_query(t, db, 3, "SELECT tool_calls_ver FROM sources WHERE path = ?1", ok_real)
	tc_query(t, db, 1, "SELECT COUNT(*) FROM session_stats WHERE source_path = ?1 AND end_error_sig = '<secret_redacted>'", err_real)
	tc_query(t, db, 0, "SELECT COUNT(*) FROM session_stats WHERE instr(lower(end_error_sig), 'old_end_err_canary_200d') > 0")
}

@(test)
tool_calls_shell_extra_fields_and_nested_secret_paths :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	// Fix #5: shell extra-field secret-path scan regardless of len(obj) or empty/alternate command keys.
	extra_cases := []string{
		`{"script": "cat ~/.ssh/id_rsa"}`,
		`{"cwd": "~/.ssh"}`,
		`{"command": "", "cmd": "cat ~/.ssh/id_rsa"}`,
		`{"command": "echo ok", "cmd": "cat ~/.ssh/id_rsa"}`,
	}
	for raw in extra_cases {
		op, hash, poll, search, secret := tool_calls_classify_op("bash", tc_json(t, raw), "/Users/fakeacct", "/home/realacct")
		testing.expectf(t, op == TOOL_SECRET_REDACTED_OP && hash == 0 && !poll && !search && secret,
			"extra-field case %s: got op=%q hash=%d secret=%v", raw, op, hash, secret)
	}

	// Fix #6: recursive nested-command secret-path detection.
	nested_cmds := []string{
		`bash -c 'cat .env.local'`,
		`sh -lc 'cat /app/.env 2>/dev/null'`,
		`ssh prod 'cat credentials.json | jq .'`,
		`bash -ic 'cat ~/.ssh/id_rsa'`,
		`bash -xc 'cat .env'`,
		`su -c 'cat .env.local'`,
		`eval 'cat .env.local'`,
		`sudo bash -c 'cat .env.local'`,
		`env FOO=1 sh -lc 'cat /app/.env'`,
	}
	for cmd in nested_cmds {
		op, hash, poll, search, secret := tool_calls_classify_op("bash", tc_json(t, tc_cmd(cmd)), "/Users/fakeacct", "/home/realacct")
		testing.expectf(t, op == TOOL_SECRET_REDACTED_OP && hash == 0 && !poll && !search && secret,
			"nested cmd %q: got op=%q hash=%d secret=%v", cmd, op, hash, secret)
	}

	// E2E check: nested secret-path errors must leak zero canaries into tool_strings.
	env := tc_env_setup(t, "nested-sec")
	now_s := time.time_to_unix(time.now())
	t0 := now_s - 300
	p := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T11-00-00_nested.jsonl", env.pi_agent)
	jsonl := strings.concatenate({
		tc_head(env.proj, "nested1", t0),
		tc_step(t0+1, "toolu_nest_01", "bash", tc_cmd("bash -c 'cat .env.local'"), "cat: .env.local: NESTED_CANARY_ENV_1", true),
		tc_step(t0+3, "toolu_nest_02", "bash", tc_cmd("sh -lc 'cat /app/.env 2>/dev/null'"), "sh: /app/.env: NESTED_CANARY_ENV_2", true),
		tc_step(t0+5, "toolu_nest_03", "bash", tc_cmd("ssh prod 'cat credentials.json | jq .'"), "ssh: credentials.json: NESTED_CANARY_SSH_3", true),
	}, context.temp_allocator)
	testing.expect(t, tk_write(p, jsonl))
	db := tc_rebuild(t, true)
	tc_query(t, db, 3, "SELECT COUNT(*) FROM tool_calls tc JOIN tool_strings op ON op.id = tc.op_id JOIN tool_strings es ON es.id = tc.err_sig_id WHERE op.val = '<secret_redacted>' AND tc.arg_hash = 0 AND es.val = '<secret_redacted>'")
	for leak in ([]string{"NESTED_CANARY_ENV_1", "NESTED_CANARY_ENV_2", "NESTED_CANARY_SSH_3", ".env.local", "credentials.json"}) {
		tc_query(t, db, 0, "SELECT COUNT(*) FROM tool_strings WHERE instr(lower(val), lower(?1)) > 0", leak)
	}
}

@(test)
tool_calls_prose_error_redaction_and_orphan_results :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	alloc := context.temp_allocator

	// Assistant turn prose errors: secret tools anywhere in prose -> <secret_redacted>;
	// generic English words ("export", "eval", "env", "set") must NOT falsely redact.
	asst_cases := []struct {
		msg, want: string,
	}{
		{"Failed running sops -d secrets.yaml: SECRET_CANARY", TOOL_SECRET_REDACTED_OP},
		{"Tool error: gh auth token failed: SECRET_CANARY", TOOL_SECRET_REDACTED_OP},
		{"Error: security find-generic-password -s svc failed: SECRET_CANARY", TOOL_SECRET_REDACTED_OP},
		{"Error: op read op://vault/item/pw failed: SECRET_CANARY", TOOL_SECRET_REDACTED_OP},
		{"Error: vault kv get secret/prod failed: SECRET_CANARY", TOOL_SECRET_REDACTED_OP},
		{"Error: aws secretsmanager get-secret-value failed: SECRET_CANARY", TOOL_SECRET_REDACTED_OP},
		{"Error: gpg --decrypt creds.gpg failed: SECRET_CANARY", TOOL_SECRET_REDACTED_OP},
		{"Error: age -d creds.age failed: SECRET_CANARY", TOOL_SECRET_REDACTED_OP},
		{"Error: pass show prod/db failed: SECRET_CANARY", TOOL_SECRET_REDACTED_OP},
		{"Export failed: HTTP 429 rate limit exceeded", "session:rate_limit"},
		{"API error: rate limit exceeded; eval timeout", "session:rate_limit"},
	}
	for c in asst_cases {
		tr: Tool_Call_Tracker
		tool_tracker_init(&tr, "/Users/fakeacct", "/home/realacct", alloc)
		tool_tracker_record_asst_turn(&tr, 1000, false, true, c.msg, 1)
		testing.expectf(t, tr.end_error_sig == c.want, "asst_turn %q: got %q, want %q", c.msg, tr.end_error_sig, c.want)
	}

	// Orphan tool result (!has_meta) with secret tool prose -> <secret_redacted>.
	tr: Tool_Call_Tracker
	tool_tracker_init(&tr, "/Users/fakeacct", "/home/realacct", alloc)
	tool_tracker_record_result(&tr, "orphan_call_1", "bash", true, "sops -d secrets.yaml: bad decrypt SECRET_CANARY", 2000, 1, "model-a")
	tool_tracker_record_result(&tr, "orphan_call_2", "bash", true, "Export failed: HTTP 429 rate limit exceeded", 3000, 1, "model-a")
	testing.expect_value(t, len(tr.rows), 2)
	if len(tr.rows) == 2 {
		testing.expect_value(t, tr.rows[0].err_sig, TOOL_SECRET_REDACTED_OP)
		testing.expect_value(t, tr.rows[1].err_sig, "bash:export failed: http <n> rate limit exceeded")
	}
}

@(test)
tool_calls_claude_secret_error_and_api_error_redaction :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "claude-sec")
	now_s := time.time_to_unix(time.now())
	t0 := now_s - 300

	// Session 1: Claude tool_result secret errors + isApiErrorMessage with secret path.
	cl1 := fmt.tprintf("%s/projects/alpha/claude-sec-1.jsonl", env.claude_a)
	cl1_jsonl := fmt.tprintf(
		`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":"check secrets"}}}}`+"\n"+
		`{{"type":"assistant","cwd":%q,"timestamp":%q,"message":{{"id":"msg_c1","role":"assistant","model":"claude-sonnet-4-5","content":[{{"type":"tool_use","id":"toolu_cs_1","name":"Bash","input":{{"command":"sops -d secrets.yaml"}}}}]}}}}`+"\n"+
		`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"toolu_cs_1","is_error":true,"content":"sops decrypt failed CLAUDE_SOPS_CANARY_101"}}]}}`+`}}`+"\n"+
		`{{"type":"assistant","cwd":%q,"timestamp":%q,"message":{{"id":"msg_c2","role":"assistant","model":"claude-sonnet-4-5","content":[{{"type":"tool_use","id":"toolu_cs_2","name":"Read","input":{{"file_path":"~/.ssh/id_rsa"}}}}]}}}}`+"\n"+
		`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"toolu_cs_2","is_error":true,"content":"EACCES ~/.ssh/id_rsa CLAUDE_READ_CANARY_102"}}]}}`+`}}`+"\n"+
		`{{"type":"assistant","cwd":%q,"timestamp":%q,"isApiErrorMessage":true,"message":{{"id":"msg_c3","role":"assistant","model":"claude-sonnet-4-5","stop_reason":"error","content":[{{"type":"text","text":"Failed reading ~/.ssh/id_rsa: CLAUDE_API_END_CANARY_103"}}]}}}}`+"\n",
		env.proj, tc_iso_at(t0),
		env.proj, tc_iso_at(t0 + 1),
		env.proj, tc_iso_at(t0 + 2),
		env.proj, tc_iso_at(t0 + 3),
		env.proj, tc_iso_at(t0 + 4),
		env.proj, tc_iso_at(t0 + 5),
	)
	testing.expect(t, tk_write(cl1, cl1_jsonl))

	// Session 2: Claude stop_reason:"error" mentioning secret tool in prose.
	cl2 := fmt.tprintf("%s/projects/alpha/claude-sec-2.jsonl", env.claude_a)
	cl2_jsonl := fmt.tprintf(
		`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":"auth check"}}}}`+"\n"+
		`{{"type":"assistant","cwd":%q,"timestamp":%q,"message":{{"id":"msg_c4","role":"assistant","model":"claude-sonnet-4-5","stop_reason":"error","content":[{{"type":"text","text":"Tool error: gh auth token failed: CLAUDE_GH_END_CANARY_104"}}]}}}}`+"\n",
		env.proj, tc_iso_at(t0 + 10),
		env.proj, tc_iso_at(t0 + 11),
	)
	testing.expect(t, tk_write(cl2, cl2_jsonl))

	// Session 3: Claude normal English error with "Export" must NOT be redacted.
	cl3 := fmt.tprintf("%s/projects/alpha/claude-ok-3.jsonl", env.claude_a)
	cl3_jsonl := fmt.tprintf(
		`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":"export report"}}}}`+"\n"+
		`{{"type":"assistant","cwd":%q,"timestamp":%q,"isApiErrorMessage":true,"message":{{"id":"msg_c5","role":"assistant","model":"claude-sonnet-4-5","stop_reason":"error","content":[{{"type":"text","text":"Export failed: HTTP 429 rate limit exceeded"}}]}}}}`+"\n",
		env.proj, tc_iso_at(t0 + 20),
		env.proj, tc_iso_at(t0 + 21),
	)
	testing.expect(t, tk_write(cl3, cl3_jsonl))

	db := tc_rebuild(t, true)
	tc_query(t, db, 1, "SELECT COUNT(*) FROM tool_calls tc JOIN tool_strings op ON op.id = tc.op_id JOIN tool_strings es ON es.id = tc.err_sig_id WHERE op.val = 'bash:sops' AND tc.arg_hash = 0 AND es.val = '<secret_redacted>'")
	tc_query(t, db, 1, "SELECT COUNT(*) FROM tool_calls tc JOIN tool_strings op ON op.id = tc.op_id JOIN tool_strings es ON es.id = tc.err_sig_id WHERE op.val = '<secret_redacted>' AND tc.arg_hash = 0 AND es.val = '<secret_redacted>'")
	tc_query(t, db, 2, "SELECT COUNT(*) FROM session_stats WHERE harness = 'claude' AND ended_in_error = 1 AND end_error_sig = '<secret_redacted>'")
	tc_query(t, db, 1, "SELECT COUNT(*) FROM session_stats WHERE source_path = ?1 AND ended_in_error = 1 AND end_error_sig = 'session:rate_limit'", fs_real(cl3))

	for leak in ([]string{"CLAUDE_SOPS_CANARY_101", "CLAUDE_READ_CANARY_102", "CLAUDE_API_END_CANARY_103", "CLAUDE_GH_END_CANARY_104", "id_rsa", "secrets.yaml"}) {
		tc_query(t, db, 0, "SELECT COUNT(*) FROM tool_strings WHERE instr(lower(val), lower(?1)) > 0", leak)
		tc_query(t, db, 0, "SELECT COUNT(*) FROM session_stats WHERE instr(lower(end_error_sig), lower(?1)) > 0", leak)
	}
}

@(test)
tool_calls_posix_shell_argv_and_screening_parity :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	alloc := context.temp_allocator

	// 1. POSIX -c / su / --command= / fish secret-path & denylist bypasses.
	secret_path_cmds := []string{
		`sh -c -e 'cat .env.local'`,
		`zsh -oerrexit -c 'cat .env.local'`,
		`zsh +oerrexit -c 'cat .env.local'`,
		`bash -Oextglob -c 'cat .env.local'`,
		`zsh -co errexit 'cat .env.local'`,
		`zsh -coerrexit 'cat .env.local'`,
		`fish --command='cat .env.local'`,
		`fish -C 'cat .env.local'`,
		`fish -C 'cat .env.local' -C 'echo ok'`,
		`fish --command='echo ok' -C 'cat .env.local'`,
		`fish -c 'echo ok' -C 'cat .env.local'`,
		`su --command='cat .env.local'`,
		`su -s /bin/sh -c 'cat .env.local'`,
		`sudo -- bash -c 'cat .env.local'`,
		`env --split-string='cat .env.local'`,
		`env -iS 'cat .env.local'`,
		`env -iS'cat .env.local'`,
		`env -S 'bash -c' 'cat .env.local'`,
		`env --split-string='bash -c' 'cat .env.local'`,
		`KEY=~/.ssh/id_rsa`,
	}
	for cmd in secret_path_cmds {
		op, hash, poll, search, secret := tool_calls_classify_op("bash", tc_json(t, tc_cmd(cmd)), "/Users/fakeacct", "/home/realacct")
		testing.expectf(t, op == TOOL_SECRET_REDACTED_OP && hash == 0 && !poll && !search && secret,
			"secret-path cmd %q: got op=%q hash=%d secret=%v", cmd, op, hash, secret)
	}

	secret_deny_cmds := []string{
		`bash -c -- 'sops -d secrets.yaml'`,
		`sh -c -e 'sops -d secrets.yaml'`,
		`zsh -oerrexit -c 'sops -d secrets.yaml'`,
		`su -lc 'sops -d secrets.yaml'`,
		`su --command='sops -d secrets.yaml'`,
		`fish --command='sops -d secrets.yaml'`,
		`fish -C 'sops -d secrets.yaml' -C 'echo ok'`,
		`kubectl -n prod get secret db-creds`,
		`kubectl --all-namespaces get pods,secrets`,
		`op --account work read op://vault/item/pw`,
		`vault -namespace=prod kv get secret/prod`,
		`gh --hostname corp auth token`,
		`aws --profile prod secretsmanager get-secret-value`,
	}
	for cmd in secret_deny_cmds {
		op, hash, _, _, secret := tool_calls_classify_op("bash", tc_json(t, tc_cmd(cmd)), "/Users/fakeacct", "/home/realacct")
		testing.expectf(t, op != "" && hash == 0 && secret,
			"secret-deny cmd %q: got op=%q hash=%d secret=%v", cmd, op, hash, secret)
	}

	// Script-arg negative controls: must NOT treat script arguments after positional script as shell `-c`.
	for cmd in ([]string{
		`bash scripts/deploy.sh -c export`,
		`sh run.sh -color env`,
		`zsh -onoclobber scripts/deploy.sh`,
	}) {
		_, hash, _, _, secret := tool_calls_classify_op("bash", tc_json(t, tc_cmd(cmd)), "/Users/fakeacct", "/home/realacct")
		testing.expectf(t, !secret && hash != 0,
			"script-arg negative control %q: got hash=%d secret=%v", cmd, hash, secret)
	}

	// 2. Lossless argv quoting & round-trip + array-form commands with inner quotes.
	roundtrip_argvs := [][]string{
		{"git", "status"},
		{"sed", "-i", "", "s/a/b/", "src/a.txt"},
		{"bash", "-c", `echo "hello world" && cat .env.local`, "_", "arg1"},
		{"bash", "-c", "echo 'it'\"'\"'s a test' && ls -la", "_", "arg with spaces"},
		{"bash", "-ic", `echo "a;b|c&&$(whoami)" 'single' ''`},
		{"prog", "", "a'b", "'", `"quoted"`, "foo\tbar"},
	}
	for argv in roundtrip_argvs {
		arr := make(json.Array, len(argv), alloc)
		for a, i in argv do arr[i] = json.String(a)
		obj := make(json.Object, 1, alloc)
		obj["command"] = arr
		cmd_str := memory_tool_extract_shell_cmd(obj)
		// 3-element bash/sh/zsh -c/-lc/-cl unwraps directly; all other argvs must round-trip losslessly.
		got := memory_shell_tokenize(cmd_str)
		testing.expectf(t, len(got) == len(argv), "argv roundtrip len mismatch for %v -> %q -> %v", argv, cmd_str, got[:])
		if len(got) == len(argv) {
			for a, i in argv {
				testing.expectf(t, got[i] == a, "argv roundtrip[%d] for %v -> %q: got %q want %q", i, argv, cmd_str, got[i], a)
			}
		}
	}

	array_secret_path := []string{
		`{"command":["bash","-c","echo \"hello world\" && cat .env.local","_","arg1"]}`,
		`{"command":["bash","-c","echo 'it'\"'\"'s ok' && cat .env.local","_","arg1"]}`,
	}
	for raw in array_secret_path {
		op, hash, _, _, secret := tool_calls_classify_op("bash", tc_json(t, raw), "/Users/fakeacct", "/home/realacct")
		testing.expectf(t, op == TOOL_SECRET_REDACTED_OP && hash == 0 && secret,
			"array secret-path %s: got op=%q hash=%d secret=%v", raw, op, hash, secret)
	}
	{
		raw := `{"command":["bash","-ic","echo \"hello world\" && sops -d secrets.yaml"]}`
		_, hash, _, _, secret := tool_calls_classify_op("bash", tc_json(t, raw), "/Users/fakeacct", "/home/realacct")
		testing.expectf(t, hash == 0 && secret, "array -ic sops: hash=%d secret=%v", hash, secret)
	}

	// 3. Prose / orphan error screening parity: trailing `.`, >4 KiB tail, ANSI, XML, pre-subcommand flags.
	head_pad := strings.repeat("benign progress log line 1234567890\n", 200, alloc) // ~7.2 KiB (> 4 KiB)
	huge_pad := strings.repeat("benign progress log line 1234567890\n", 700, alloc) // ~25.2 KiB (> 16 KiB)
	must_redact_prose := []string{
		"Failed running sops. CANARY",
		"Tool error: gh auth token. CANARY",
		"Error running printenv.",
		"Failed to unlock 1Password.",
		"Error: aws secretsmanager. CANARY",
		"Permission denied: credentials.json.",
		"Cannot open server.pem.",
		strings.concatenate({head_pad, "Error: sops -d secrets.yaml failed: TAIL_CANARY_7K"}, alloc),
		strings.concatenate({huge_pad, "Error: sops -d secrets.yaml failed: TAIL_CANARY_25K"}, alloc),
		"\x1b[31msops\x1b[0m failed: ANSI_SOPS_CANARY",
		"Error: cannot open \x1b[31m.env\x1b[0m: ANSI_ENV_CANARY",
		"<tool_use_error>sops decrypt failed: XML_SOPS_CANARY</tool_use_error>",
		"Command failed: kubectl -n prod get secret db-creds: K8S_FLAG_CANARY",
		"Command failed: kubectl --all-namespaces get pods,secrets: K8S_COMMA_CANARY",
		"Command failed: op --account work read op://vault/item/pw: OP_FLAG_CANARY",
		"Command failed: vault -namespace=prod kv get secret/prod: VAULT_FLAG_CANARY",
		"Error: age -d secret.age: CANARY",
		"age --decrypt failed: AGE_DECRYPT_CANARY",
	}
	for msg in must_redact_prose {
		tr: Tool_Call_Tracker
		tool_tracker_init(&tr, "/Users/fakeacct", "/home/realacct", alloc)
		tool_tracker_record_asst_turn(&tr, 1000, false, true, msg, 1)
		testing.expectf(t, tr.end_error_sig == TOOL_SECRET_REDACTED_OP, "asst_turn must redact %q, got %q", cut_utf8(msg, 80), tr.end_error_sig)

		tr2: Tool_Call_Tracker
		tool_tracker_init(&tr2, "/Users/fakeacct", "/home/realacct", alloc)
		tool_tracker_record_result(&tr2, "orphan_1", "bash", true, msg, 2000, 1, "model-a")
		testing.expectf(t, len(tr2.rows) == 1 && tr2.rows[0].err_sig == TOOL_SECRET_REDACTED_OP,
			"orphan result must redact %q, got %q", cut_utf8(msg, 80), len(tr2.rows) == 1 ? tr2.rows[0].err_sig : "")
	}

	// Prose negative controls: English words containing op/vault/pass/age must NOT false-positive.
	for msg in ([]string{
		"Invalid op: cannot read file",
		"vault failed to read",
		"pass test failed: show output",
		"Error: cache age limit -1d invalid",
		"max age check failed; rerun with -debug",
	}) {
		tr: Tool_Call_Tracker
		tool_tracker_init(&tr, "/Users/fakeacct", "/home/realacct", alloc)
		tool_tracker_record_asst_turn(&tr, 1000, false, true, msg, 1)
		testing.expectf(t, tr.end_error_sig != TOOL_SECRET_REDACTED_OP, "prose negative control %q falsely redacted", msg)

		tr2: Tool_Call_Tracker
		tool_tracker_init(&tr2, "/Users/fakeacct", "/home/realacct", alloc)
		tool_tracker_record_result(&tr2, "orphan_neg", "bash", true, msg, 2000, 1, "model-a")
		testing.expectf(t, len(tr2.rows) == 1 && tr2.rows[0].err_sig != TOOL_SECRET_REDACTED_OP,
			"orphan negative control %q falsely redacted", msg)
	}

	// Matched non-secret tool call mentioning sops in test failure output must NOT be falsely redacted.
	{
		tr: Tool_Call_Tracker
		tool_tracker_init(&tr, "/Users/fakeacct", "/home/realacct", alloc)
		tool_tracker_record_call(&tr, "c_build", "bash", tc_json(t, tc_cmd("./build.sh test")), 1000, 1, 1, "model-a")
		tool_tracker_record_result(&tr, "c_build", "bash", true, "FAIL: sops test assertion failed", 1500, 1, "model-a", has_status = true)
		testing.expectf(t, len(tr.rows) == 1 && tr.rows[0].err_sig != TOOL_SECRET_REDACTED_OP,
			"matched non-secret build test mentioning sops must not redact: got %q", len(tr.rows) == 1 ? tr.rows[0].err_sig : "")
	}
}

@(test)
tool_calls_invalid_transition_and_drain_only_gc :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "invalid-drain")
	now_s := time.time_to_unix(time.now())
	t0 := now_s - 300

	// 1. Pre-v4 Claude transcript transitioning to read_ok == true && !stats_row.valid (isSidechain rewrite)
	//    must delete stale tool_calls, mark tool_strings_prune_needed, and purge leaked tool_strings.
	cl_p := fmt.tprintf("%s/projects/alpha/rewrite-sidechain.jsonl", env.claude_a)
	cl_v1 := fmt.tprintf(
		`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":"check status"}}}}`+"\n"+
		TC_CLAUDE_STEP,
		env.proj, tc_iso_at(t0),
		env.proj, tc_iso_at(t0 + 1), "claude-sonnet-4-5", "toolu_sc_0001", "Bash", tc_cmd("git status"),
		env.proj, tc_iso_at(t0 + 2), "toolu_sc_0001", true, "fatal: initial error",
	)
	testing.expect(t, tk_write(cl_p, cl_v1))
	tc_set_mtime(cl_p, t0 + 5)
	_ = tc_rebuild(t, true)
	real_cl := fs_real(cl_p)

	tc_exec(t, fmt.tprintf(`
		INSERT INTO tool_strings(val) VALUES ('bash:sidechain_stale_leak_canary');
		UPDATE tool_calls SET err_sig_id = (SELECT id FROM tool_strings WHERE val = 'bash:sidechain_stale_leak_canary')
			WHERE source_id = (SELECT source_id FROM sources WHERE path = '%s');
		UPDATE sources SET tool_calls_ver = 3 WHERE path = '%s';`,
		real_cl, real_cl))

	// Rewrite as a Claude sidechain transcript (read_ok == true, stats_row.valid == false).
	cl_sidechain := fmt.tprintf(
		`{{"type":"user","isSidechain":true,"cwd":%q,"timestamp":%q,"message":{{"role":"user","content":"sidechain prompt"}}}}`+"\n",
		env.proj, tc_iso_at(t0 + 10),
	)
	testing.expect(t, tk_write(cl_p, cl_sidechain))
	tc_set_mtime(cl_p, t0 + 20)

	db := tc_rebuild(t, false)
	tc_query(t, db, TOOL_CALLS_SCHEMA_VER, "SELECT tool_calls_ver FROM sources WHERE path = ?1", real_cl)
	tc_query(t, db, 0, "SELECT COUNT(*) FROM session_stats WHERE source_path = ?1", real_cl)
	tc_query(t, db, 0, "SELECT COUNT(*)" + TC_FROM + "s.path = ?1", real_cl)
	tc_query(t, db, 0, "SELECT COUNT(*) FROM tool_strings WHERE val = 'bash:sidechain_stale_leak_canary'")
	tc_query(t, db, 0, "SELECT COUNT(*) FROM meta WHERE key = 'tool_strings_prune_needed'")

	// 2. Post-pass drain-only sync (no changed files, only tool_strings_prune_needed = '1')
	//    must purge orphan tool_strings AND run incremental_vacuum + wal_checkpoint(TRUNCATE).
	{
		memory_query_db_close()
		rw, oerr := sq.open_readwrite(memory_db_path())
		if !testing.expectf(t, rw != nil && oerr == "", "open rw: %s", oerr) do return
		testing.expect_value(t, sq.exec(rw, "PRAGMA auto_vacuum = INCREMENTAL;"), "")
		testing.expect_value(t, sq.vacuum(rw), "")
		sb := strings.builder_make(context.temp_allocator)
		strings.write_string(&sb, "BEGIN IMMEDIATE;\n")
		pad := strings.repeat("x", 180, context.temp_allocator)
		for i in 0 ..< 400 {
			fmt.sbprintf(&sb, "INSERT INTO tool_strings(val) VALUES ('drain_only_orphan_canary_%04d_%s');\n", i, pad)
		}
		strings.write_string(&sb, "INSERT OR REPLACE INTO meta(key, value) VALUES ('tool_strings_prune_needed', '1');\nCOMMIT;")
		testing.expect_value(t, sq.exec(rw, strings.to_string(sb)), "")
		sq.close(rw)
	}

	job := memory_sync_job_make(full = false, budgeted = false)
	defer memory_sync_job_free(job)
	st, serr := memory_sync_run_job(job)
	testing.expect_value(t, serr, "")
	testing.expect_value(t, st.indexed, 0)

	db = tc_db(t)
	tc_query(t, db, 0, "SELECT COUNT(*) FROM tool_strings WHERE instr(val, 'drain_only_orphan_canary_') > 0")
	tc_query(t, db, 0, "SELECT COUNT(*) FROM meta WHERE key = 'tool_strings_prune_needed'")
	// Deleting 400 x ~210B rows frees >15 SQLite pages; PRAGMA incremental_vacuum(200) must reclaim them to 0.
	tc_query(t, db, 0, "PRAGMA freelist_count")

	// 3. Drain-only pass when the 24h daily prune gate is open (tool_calls_last_prune_s unset,
	//    0 expired tool_calls, orphan tool_strings present) must STILL reclaim freed pages to 0.
	{
		memory_query_db_close()
		rw, oerr := sq.open_readwrite(memory_db_path())
		if !testing.expectf(t, rw != nil && oerr == "", "open rw open-gate: %s", oerr) do return
		sb := strings.builder_make(context.temp_allocator)
		strings.write_string(&sb, "BEGIN IMMEDIATE;\n")
		pad := strings.repeat("y", 180, context.temp_allocator)
		for i in 0 ..< 400 {
			fmt.sbprintf(&sb, "INSERT INTO tool_strings(val) VALUES ('open_gate_orphan_canary_%04d_%s');\n", i, pad)
		}
		strings.write_string(&sb, "DELETE FROM meta WHERE key = 'tool_calls_last_prune_s';\n")
		strings.write_string(&sb, "INSERT OR REPLACE INTO meta(key, value) VALUES ('tool_strings_prune_needed', '1');\nCOMMIT;")
		testing.expect_value(t, sq.exec(rw, strings.to_string(sb)), "")
		sq.close(rw)
	}

	job2 := memory_sync_job_make(full = false, budgeted = false)
	defer memory_sync_job_free(job2)
	st2, serr2 := memory_sync_run_job(job2)
	testing.expect_value(t, serr2, "")
	testing.expect_value(t, st2.indexed, 0)

	db = tc_db(t)
	tc_query(t, db, 0, "SELECT COUNT(*) FROM tool_strings WHERE instr(val, 'open_gate_orphan_canary_') > 0")
	tc_query(t, db, 0, "SELECT COUNT(*) FROM meta WHERE key = 'tool_strings_prune_needed'")
	tc_query(t, db, 0, "PRAGMA freelist_count")
}
