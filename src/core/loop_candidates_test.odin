package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:testing"
import "core:thread"
import "core:time"
import jg "../jsonguard"
import sq "../sqlite"

// A made-up index around one cutoff, with a case for each ranking rule and each place today's
// detectors differ from replay.py (v4-ranked design §1.3).

@(private = "file")
LC_CUTOFF :: "2026-12-01T00:00:00-05:00"
@(private = "file")
LC_C :: i64(1_796_101_200_000) // LC_CUTOFF in ms
@(private = "file")
LC_OFF :: i64(-5 * 3_600_000)
@(private = "file")
LC_DAY :: LOOP_DAY_MS

@(private = "file")
Lc_Fix :: struct {
	db:   ^sq.DB,
	ins:  ^sq.Stmt,
	strs: map[string]i64,
}

@(private = "file")
lc_dir :: proc(tag: string) -> string {
	tmp_raw, _ := os.temp_dir(context.temp_allocator)
	d := fmt.tprintf("%s/dh-loop-%s-%d", strings.trim_right(tmp_raw, "/"), tag, time.now()._nsec)
	os.make_directory_all(d)
	if real := fs_real(d); real != "" do d = strings.trim_right(real, "/")
	return strings.clone(d, runtime.heap_allocator())
}

@(private = "file")
lc_open :: proc(t: ^testing.T, path: string) -> (f: Lc_Fix, ok: bool) {
	db, err := memory_open_db(path)
	if !testing.expectf(t, err == "" && db != nil, "memory_open_db: %s", err) do return
	ins, perr := sq.prepare_any(db, `INSERT INTO tool_calls(source_id, ts_ms, call_id_hash, is_bridge_id, tool_id, op_id,
		is_error, is_benign_err, err_sig_id, duration_ms, dur_reliable, is_polling) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)`)
	if !testing.expectf(t, perr == "", "prepare: %s", perr) do return
	return Lc_Fix{db = db, ins = ins, strs = make(map[string]i64, 64, context.temp_allocator)}, true
}

@(private = "file")
lc_close :: proc(f: ^Lc_Fix) {
	sq.finalize(f.ins)
	sq.close(f.db) // the last connection: the WAL is checkpointed, so an immutable reader sees every row
}

@(private = "file")
lc_str :: proc(f: ^Lc_Fix, s: string) -> i64 {
	if s == "" do return 0
	if id, ok := f.strs[s]; ok do return id
	st, _ := sq.prepare_any(f.db, "INSERT OR IGNORE INTO tool_strings(val) VALUES (?1)")
	sq.bind_text(st, 1, s)
	sq.step(st)
	sq.finalize(st)
	sel, _ := sq.prepare(f.db, "SELECT id FROM tool_strings WHERE val = ?1")
	defer sq.finalize(sel)
	sq.bind_text(sel, 1, s)
	sq.step(sel)
	id := sq.column_int64(sel, 0)
	f.strs[strings.clone(s, context.temp_allocator)] = id
	return id
}

@(private = "file")
lc_source :: proc(f: ^Lc_Fix, sid: i64, session, parent: string, harness := "pi", account := "") {
	st, _ := sq.prepare_any(f.db, `INSERT INTO sources(path, source_id, kind, harness, account_id, account_label, project_path,
		canonical_project, project_root, session_id, parent_session_id, is_subagent, tool_calls_ver, title, mtime_ns, size, updated_at)
		VALUES (?1, ?2, 'transcript', ?3, ?4, '', '/p', '/p', '/p', ?5, ?6, ?7, 1, 't', 1, 1, 1)`)
	defer sq.finalize(st)
	sq.bind_text(st, 1, fmt.tprintf("/t/%d.jsonl", sid))
	sq.bind_int64(st, 2, sid)
	sq.bind_text(st, 3, harness)
	sq.bind_text(st, 4, account)
	sq.bind_text(st, 5, session)
	sq.bind_text(st, 6, parent)
	sq.bind_int64(st, 7, parent != "" ? 1 : 0)
	sq.step(st)
}

@(private = "file")
Lc_Call :: struct {
	tool:     string,
	op:       string,
	err:      string,
	is_error: bool, // implied by err != "" unless benign
	benign:   bool, // a benign miss: is_error = 0, as the index stores it
	polling:  bool,
	dur:      i64, // 0: no reliable duration
	bridge:   i64, // call_id_hash of a bridge row; 0: not one
}

@(private = "file")
lc_call :: proc(f: ^Lc_Fix, src, ts: i64, c: Lc_Call) {
	st := f.ins
	sq.reset(st)
	sq.bind_int64(st, 1, src)
	sq.bind_int64(st, 2, ts)
	sq.bind_int64(st, 3, c.bridge)
	sq.bind_int64(st, 4, c.bridge != 0 ? 1 : 0)
	sq.bind_int64(st, 5, lc_str(f, c.tool != "" ? c.tool : "bash"))
	sq.bind_int64(st, 6, lc_str(f, c.op))
	sq.bind_int64(st, 7, c.is_error || (c.err != "" && !c.benign) ? 1 : 0)
	sq.bind_int64(st, 8, c.benign ? 1 : 0)
	sq.bind_int64(st, 9, lc_str(f, c.err))
	sq.bind_int64(st, 10, c.dur > 0 ? c.dur : -1)
	sq.bind_int64(st, 11, c.dur > 0 ? 1 : 0)
	sq.bind_int64(st, 12, c.polling ? 1 : 0)
	sq.step(st)
}

@(private = "file")
lc_stats :: proc(f: ^Lc_Fix, path: string, date_ts, dur, calls: i64) {
	st, _ := sq.prepare_any(f.db, "INSERT INTO session_stats(source_path, date_ts, duration_ms, tool_calls) VALUES (?1, ?2, ?3, ?4)")
	defer sq.finalize(st)
	sq.bind_text(st, 1, path)
	sq.bind_int64(st, 2, date_ts)
	sq.bind_int64(st, 3, dur)
	sq.bind_int64(st, 4, calls)
	sq.step(st)
}

// The fixture. Source ids: 1 sess_a, 2 sess_b (pi), 3 sess_c (claude, acct1), 4 sub_a1 (a subagent
// of sess_a), 5 sess_d (claude, another account), 100.. twelve brk_ sessions.
@(private = "file")
lc_fixture :: proc(f: ^Lc_Fix) {
	sq.exec(f.db, "BEGIN")
	lc_source(f, 1, "sess_a", "")
	lc_source(f, 2, "sess_b", "")
	lc_source(f, 3, "sess_c", "", "claude", "acct1")
	lc_source(f, 4, "sub_a1", "sess_a")
	lc_source(f, 5, "sess_d", "", "claude", "other")
	for i in 0 ..< 12 do lc_source(f, 100 + i64(i), fmt.tprintf("brk_%02d", i), "")
	// a mean step of 0.25 s (750 ms over 3 calls): waste of 5 hits is 1.25, a tie round() takes to even
	lc_stats(f, "/t/s1", LC_C / 1000 - 86400, 500, 1)
	lc_stats(f, "/t/s2", LC_C / 1000 - 2 * 86400, 250, 2)
	lc_stats(f, "/t/s3", LC_C / 1000 - 20 * 86400, 99_000, 1) // before the window
	lc_stats(f, "/t/s4", LC_C / 1000 - 86400, 99_000, 0) // no calls

	d := proc(n: i64) -> i64 {return LC_C - n * LC_DAY}
	imp := Lc_Call{err = "bash:python_import_error"}
	for n in ([]i64{2, 3, 5, 7}) {
		lc_call(f, 1, d(n), imp)
		lc_call(f, 2, d(n) + 1000, imp)
	}
	lc_call(f, 4, d(2) + 5, imp) // the subagent counts as sess_a
	lc_call(f, 3, d(9), imp)
	lc_call(f, 5, d(9), imp) // another account: only unscoped
	lc_call(f, 1, LC_C + 3_600_000, imp) // after the cutoff
	lc_call(f, 1, LC_C - 15 * LC_DAY, imp) // before the window

	// equal scores: by class, then by key
	for n in ([]i64{5, 6, 8, 9}) {
		for key in ([]string{"bash:tie_b", "bash:tie_a"}) {
			lc_call(f, 1, d(n), {err = key})
			lc_call(f, 2, d(n), {err = key})
		}
		lc_call(f, 1, d(n), {op = "bash:tie_poll", polling = true})
		lc_call(f, 2, d(n), {op = "bash:tie_poll", polling = true})
	}

	lc_call(f, 1, d(4), {err = "bash:sub_only"}) // one root session: no candidate
	lc_call(f, 4, d(4), {err = "bash:sub_only"})

	// normal work (never), and what only looks like it (stays)
	for key in ([]string{"bash:rg:exit_1", "bash:cat x > grep:exit_1", "bash:git grep:exit_1", "egrep:exit_1",
		"bash:finished <n> tests in <n>ms", "bash:<n> test failed", "bash:the user rejected it", "bash:xgrep:exit_1", "bash:python3:exit_1"}) {
		lc_call(f, 1, d(6), {err = key})
		lc_call(f, 2, d(6), {err = key})
	}
	lc_call(f, 1, d(6), {is_error = true}) // an error with no signature
	lc_call(f, 2, d(6), {is_error = true})
	lc_call(f, 1, d(6), {err = "bash:benign", benign = true})
	lc_call(f, 2, d(6), {err = "bash:benign", benign = true})

	// a Claude row mirroring a pi call is dropped; one with no pi twin stays
	lc_call(f, 1, d(3), {err = "bash:mirrored", bridge = 777})
	lc_call(f, 3, d(3), {err = "bash:mirrored", bridge = 777})
	lc_call(f, 2, d(3), {err = "bash:unmirrored", bridge = 888})
	lc_call(f, 3, d(3), {err = "bash:unmirrored", bridge = 889})

	// local days: 03:00 and 06:00 UTC on one UTC day are 22:00 and 01:00 on two local days
	lc_call(f, 1, d(4) - 2 * 3_600_000, {err = "bash:midnight"})
	lc_call(f, 2, d(4) + 1 * 3_600_000, {err = "bash:midnight"})

	// a rate over 2 calls of the tool is no rate
	lc_call(f, 1, d(2), {tool = "rare_tool", op = "rare_tool", err = "rare_tool:boom"})
	lc_call(f, 2, d(2), {tool = "rare_tool", op = "rare_tool", err = "rare_tool:boom"})

	// polling: measured over reliable durations; a polling row with no op is dropped
	lc_call(f, 1, d(1), {op = "bash:sleep", polling = true, dur = 20_000})
	lc_call(f, 3, d(2), {op = "bash:sleep", polling = true})
	lc_call(f, 1, d(1), {polling = true})
	lc_call(f, 2, d(1), {polling = true})

	// slow: medians of even counts are means (10000.5 then 40000.5); a run under the baseline is no hit
	for n, i in ([]i64{16, 20, 24, 28, 32, 36}) {
		lc_call(f, 1 + i64(i % 2), d(n), {op = "bash:build", dur = 10_000 + i64(i % 2)})
		lc_call(f, 1 + i64(i % 2), d(n), {tool = "ask_user", op = "ask_user", dur = 10_000}) // not a shell tool
		lc_call(f, 1, d(n), {op = "bash:fast", dur = 30_000})
		lc_call(f, 1, d(n), {op = "bash:tiny", dur = 1_000})
		if i < 4 do lc_call(f, 1, d(n), {op = "bash:thin", dur = 10_000}) // 4 baseline runs: too few
	}
	for row in ([]struct {src, n, dur: i64}{{1, 1, 40_000}, {2, 2, 40_001}, {1, 3, 9_000}, {2, 4, 41_000}}) {
		lc_call(f, row.src, d(row.n), {op = "bash:build", dur = row.dur})
		lc_call(f, row.src, d(row.n), {tool = "ask_user", op = "ask_user", dur = 60_000})
		lc_call(f, row.src, d(row.n), {op = "bash:fast", dur = 40_000}) // 1.33×: not slow
		lc_call(f, row.src, d(row.n), {op = "bash:tiny", dur = 5_000}) // 4 s more: not slow
		lc_call(f, row.src, d(row.n), {op = "bash:thin", dur = 60_000})
		lc_call(f, row.src, d(row.n), {op = "bash:build", polling = true, dur = 90_000, tool = "bash_bg"}) // polling: not slow
		lc_call(f, row.src, d(row.n), {op = "bash:build"}) // no reliable duration
	}

	// breakage: twelve root sessions in the last 24 h, never seen before; the same seen 30 days ago is not
	for i in 0 ..< 12 {
		lc_call(f, 100 + i64(i), LC_C - 3_600_000 - i64(i) * 60_000, {err = "bash:new_break"})
		lc_call(f, 100 + i64(i), LC_C - 3_600_000 - i64(i) * 60_000, {err = "bash:old_break"})
	}
	lc_call(f, 100, LC_C - 30 * LC_DAY, {err = "bash:old_break"})
	sq.exec(f.db, "COMMIT")
}

@(private = "file")
lc_find :: proc(cs: []Loop_Candidate, class: Loop_Class, key: string) -> (Loop_Candidate, bool) {
	for x in cs do if x.class == class && x.key == key do return x, true
	return {}, false
}

@(private = "file")
lc_python :: proc(args: ..string) -> (code: int, out: string) {
	cmd := make([dynamic]string, context.temp_allocator)
	append(&cmd, "/usr/bin/env", "python3", "-I", fmt.tprintf("%s/scripts/loop-eval/replay.py", strings.trim_suffix(strings.trim_right(#directory, "/"), "/src/core")))
	append(&cmd, ..args)
	st, stdout, stderr, err := os.process_exec(os.Process_Desc{command = cmd[:]}, context.temp_allocator)
	if err != nil do return -1, fmt.tprintf("exec: %v", err)
	return st.exit_code, fmt.tprintf("%s%s", string(stdout), string(stderr))
}

// The product's list equals replay.py's on the same index: same candidates, same order, same
// numbers (and the rate per 1k equals the placebo's), through `replay.py compare`.
@(test)
loop_candidates_parity_with_replay :: proc(t: ^testing.T) {
	dir := lc_dir("parity")
	defer {os.remove_all(dir); delete(dir, runtime.heap_allocator())}
	path := fmt.tprintf("%s/memory-index.db", dir)
	f, ok := lc_open(t, path)
	if !ok do return
	lc_fixture(&f)
	lc_close(&f)

	out, err := loop_rank_offline(path, LC_CUTOFF, 0)
	if !testing.expectf(t, err == "", "rank: %s", err) do return
	file := fmt.tprintf("%s/product.json", dir)
	testing.expect(t, os.write_entire_file(file, transmute([]byte)out) == nil)
	code, res := lc_python("compare", "--db", path, "--cutoff", LC_CUTOFF, "--candidates", file, "--top", "0")
	testing.expectf(t, code == 0 && strings.contains(res, " candidates equal"), "compare exit %d:\n%s\n%s", code, res, out)

	bad, _ := strings.replace(out, `"count":`, `"count":1000`, 1, context.temp_allocator)
	testing.expect(t, os.write_entire_file(file, transmute([]byte)bad) == nil)
	code, res = lc_python("compare", "--db", path, "--cutoff", LC_CUTOFF, "--candidates", file, "--top", "0")
	testing.expectf(t, code == 1 && strings.contains(res, "#1 count"), "a changed count: exit %d\n%s", code, res)

	// what the fixture is for, so the parity above is not over an empty or trivial list
	db, oerr := sq.open_readonly(path)
	if !testing.expectf(t, oerr == "", "open: %s", oerr) do return
	defer sq.close(db)
	cs, calls, rerr := loop_rank(db, LC_C, LC_OFF, nil, context.temp_allocator)
	if !testing.expectf(t, rerr == "", "rank: %s", rerr) do return
	testing.expect(t, calls > 100)
	keys := make([dynamic]string, context.temp_allocator)
	for x in cs do append(&keys, fmt.tprintf("%s %s", LOOP_CLASS_NAMES[x.class], x.key))
	for want in ([]string{"err bash:python_import_error", "err bash:xgrep:exit_1", "err bash:python3:exit_1", "err bash:unmirrored",
		"err bash:midnight", "err rare_tool:boom", "poll bash:sleep", "slow bash:build", "err bash:new_break", "err bash:old_break"}) {
		testing.expectf(t, slice_has(keys[:], want), "missing %s in %v", want, keys[:])
	}
	for gone in ([]string{"err bash:sub_only", "err bash:rg:exit_1", "err bash:cat x > grep:exit_1", "err bash:git grep:exit_1",
		"err egrep:exit_1", "err bash:finished <n> tests in <n>ms", "err bash:<n> test failed", "err bash:the user rejected it",
		"err bash:benign", "err bash:mirrored", "slow ask_user", "slow bash:fast", "slow bash:tiny", "slow bash:thin"}) {
		testing.expectf(t, !slice_has(keys[:], gone), "%s ranked", gone)
	}
	for x in cs do testing.expect(t, x.key != "" && x.counted.root_sessions >= 2)

	imp, _ := lc_find(cs, .Err, "bash:python_import_error")
	testing.expect_value(t, imp.counted.hits, 11)
	testing.expect_value(t, imp.counted.root_sessions, 4)
	testing.expect_value(t, len(imp.counted.sessions), 3)
	testing.expect_value(t, imp.counted.sessions[0], "sess_a")
	testing.expect_value(t, imp.estimated.step_s.?, 0.25)
	testing.expect_value(t, imp.estimated.waste_s, 2.8) // 11 × 0.25 = 2.75: to even
	testing.expect(t, strings.has_prefix(imp.id, "prob_err_") && imp.id == atlas_problem_id("recurring_failure", imp.key))
	mid, _ := lc_find(cs, .Err, "bash:midnight")
	testing.expect_value(t, mid.counted.days, 2)
	rare, _ := lc_find(cs, .Err, "rare_tool:boom")
	_, has_rate := rare.counted.rate_per_1k.?
	testing.expect(t, !has_rate && rare.counted.opportunities == 2)
	_, imp_rate := imp.counted.rate_per_1k.?
	testing.expect(t, imp_rate)
	sleep, _ := lc_find(cs, .Poll, "bash:sleep")
	testing.expect_value(t, sleep.counted.measured_ms.?, 20_000)
	build, _ := lc_find(cs, .Slow, "bash:build")
	testing.expect_value(t, build.counted.baseline_p50_ms.?, 10_000.5)
	testing.expect_value(t, build.counted.p50_ms.?, 40_000.5)
	testing.expect_value(t, build.counted.hits, 3)
	testing.expect_value(t, build.counted.measured_ms.?, 121_001)
	nb, _ := lc_find(cs, .Err, "bash:new_break")
	ob, _ := lc_find(cs, .Err, "bash:old_break")
	testing.expect(t, nb.breakage && !ob.breakage && nb.counted.root_sessions == 12)

	// equal scores: err before poll, then by key
	ta, _ := lc_find(cs, .Err, "bash:tie_a")
	tb, _ := lc_find(cs, .Err, "bash:tie_b")
	tp, _ := lc_find(cs, .Poll, "bash:tie_poll")
	testing.expect(t, ta.score == tb.score && tb.score == tp.score && ta.rank + 1 == tb.rank && tb.rank + 1 == tp.rank)

	// the live list's scope: another account's session is not counted
	sc, _, serr := loop_rank(db, LC_C, LC_OFF, Memory_Scope{claude_account = "acct1", allow_pi = true}, context.temp_allocator)
	testing.expect(t, serr == "")
	simp, _ := lc_find(sc, .Err, "bash:python_import_error")
	testing.expect_value(t, simp.counted.root_sessions, 3)

	_, cerr := loop_rank_offline(path, "2026-12-01T00:00", 0)
	testing.expect(t, cerr != "")
}

@(private = "file")
lc_bool :: proc(o: json.Object, k: string) -> bool {
	b, _ := o[k].(json.Boolean)
	return bool(b)
}

@(private = "file")
slice_has :: proc(xs: []string, s: string) -> bool {
	for x in xs do if x == s do return true
	return false
}

@(private = "file")
Lc_Pass :: struct {
	path, metrics: string,
	err:           string,
}

// The core thread reads the finished list from memory: while a pass holds the index it gets the
// list before it (none at first) at once, and with the index gone it still gets the list.
@(test)
loop_candidates_core_thread_never_opens_or_waits :: proc(t: ^testing.T) {
	loop_candidates_test_reset()
	defer loop_candidates_test_reset()
	dir := lc_dir("core")
	defer {os.remove_all(dir); delete(dir, runtime.heap_allocator())}
	path := fmt.tprintf("%s/memory-index.db", dir)
	f, ok := lc_open(t, path)
	if !ok do return
	lc_fixture(&f)
	lc_close(&f)
	direct: []Loop_Candidate
	{
		db, _ := sq.open_readonly(path)
		direct, _, _ = loop_rank(db, LC_C, LC_OFF, Memory_Scope{all_accounts = true, allow_pi = true}, context.temp_allocator)
		sq.close(db)
	}

	pass := Lc_Pass{path = path, metrics = fmt.tprintf("%s/metrics", dir)}
	run_held :: proc(t: ^testing.T, pass: ^Lc_Pass) -> ^thread.Thread {
		sync.atomic_store(&loop_test_hold, true)
		th := thread.create_and_start_with_data(pass, proc(p: rawptr) {
			pass := (^Lc_Pass)(p)
			pass.err = loop_candidates_pass(pass.path, pass.metrics, LC_C, LC_OFF, Memory_Scope{all_accounts = true, allow_pi = true})
		})
		sync.sema_wait(&loop_test_entered) // the pass has the index open
		return th
	}
	th := run_held(t, &pass)
	t0 := time.tick_now()
	v := loop_candidates_latest()
	testing.expect(t, !v.ready && len(v.candidates) == 0)
	testing.expect(t, time.tick_since(t0) < time.Second)
	sync.atomic_store(&loop_test_hold, false)
	sync.sema_post(&loop_test_release)
	thread.join(th)
	thread.destroy(th)
	testing.expect_value(t, pass.err, "")

	v = loop_candidates_latest()
	testing.expect(t, v.ready && v.error == "" && v.calls > 100)
	if !testing.expect_value(t, len(v.candidates), len(direct)) do return
	for x, i in v.candidates {
		testing.expect(t, x.id == direct[i].id && x.score == direct[i].score && x.rank == i + 1)
	}

	raw, rerr := os.read_entire_file(fmt.tprintf("%s/%s", pass.metrics, LOOP_STATE_FILE), context.temp_allocator)
	testing.expect(t, rerr == nil)
	state, perr := jg.parse_string(string(raw), .JSON, true, context.temp_allocator)
	testing.expect(t, perr == nil)
	root := state.(json.Object)
	testing.expect_value(t, len(root["top5"].(json.Array)), 5)
	testing.expect_value(t, len(root["candidates"].(json.Array)), len(direct))
	first := root["candidates"].(json.Array)[0].(json.Object)
	testing.expect(t, first["counted"].(json.Object)["hits"] != nil && first["estimated"].(json.Object)["waste_s"] != nil)
	testing.expect(t, first["counted"].(json.Object)["waste_s"] == nil && first["estimated"].(json.Object)["hits"] == nil)
	changed_at := v.top5_changed_at_ms

	// a second pass, held: the core thread gets the first list, without waiting
	th = run_held(t, &pass)
	t0 = time.tick_now()
	held := loop_candidates_latest()
	testing.expect(t, held.ready && held.computed_at_ms == v.computed_at_ms && len(held.candidates) == len(direct))
	testing.expect(t, time.tick_since(t0) < time.Second)
	sync.atomic_store(&loop_test_hold, false)
	sync.sema_post(&loop_test_release)
	thread.join(th)
	thread.destroy(th)
	testing.expect_value(t, loop_candidates_latest().top5_changed_at_ms, changed_at) // the same top five

	// the index gone: the core thread still reads the list
	testing.expect(t, os.remove(path) == nil)
	gone := loop_candidates_latest()
	testing.expect(t, gone.ready && len(gone.candidates) == len(direct))
}

// The worker's pass runs when the index generation changed and 15 minutes have passed.
@(test)
loop_candidates_worker_throttle :: proc(t: ^testing.T) {
	loop_candidates_test_reset()
	defer loop_candidates_test_reset()
	dir := lc_dir("throttle")
	defer {os.remove_all(dir); delete(dir, runtime.heap_allocator())}
	path := fmt.tprintf("%s/memory-index.db", dir)
	f, ok := lc_open(t, path)
	if !ok do return
	lc_fixture(&f)
	lc_close(&f)
	snap := Atlas_Problems_Refresh_Snap{
		db_path = path, state_path = fmt.tprintf("%s/metrics/problem-state.json", dir),
		scope = {all_accounts = true, allow_pi = true}, now_s = LC_C / 1000, tz_off_s = LC_OFF / 1000,
	}
	loop_candidates_refresh_from_worker(snap, 0, nil)
	testing.expect(t, !loop_candidates_latest().ready)
	loop_candidates_refresh_from_worker(snap, 1, nil)
	n := len(loop_candidates_latest().candidates)
	testing.expect(t, n > 0)
	testing.expect(t, os.exists(fmt.tprintf("%s/metrics/%s", dir, LOOP_STATE_FILE)))

	f, ok = lc_open(t, path) // a new candidate
	if !ok do return
	lc_call(&f, 1, LC_C - LC_DAY, {err = "bash:later"})
	lc_call(&f, 2, LC_C - LC_DAY, {err = "bash:later"})
	lc_close(&f)
	loop_candidates_refresh_from_worker(snap, 1, nil) // same generation
	testing.expect_value(t, len(loop_candidates_latest().candidates), n)
	loop_candidates_refresh_from_worker(snap, 2, nil) // within 15 minutes
	testing.expect_value(t, len(loop_candidates_latest().candidates), n)
	loop_refresh_interval = 0
	loop_candidates_refresh_from_worker(snap, 3, nil)
	testing.expect_value(t, len(loop_candidates_latest().candidates), n + 1)
	skipped := snap
	skipped.skip = true
	loop_candidates_test_reset()
	loop_candidates_refresh_from_worker(skipped, 4, nil)
	testing.expect(t, !loop_candidates_latest().ready)
}

// The worker pass on a synthetic index of DECKHAND_LOOP_BENCH_ROWS rows (a build define; 0, the
// default, skips it): `odin build src/core -build-mode:test -define:DECKHAND_LOOP_BENCH_ROWS=3000000 ...`
// then `-tests:loop_candidates_bench`. 180 days, 17k calls a day: about 2% errors over 400
// signatures, 1% polling over 20 ops, 25% reliable shell calls over 300 ops, 3,000 sessions.
LOOP_BENCH_ROWS :: #config(DECKHAND_LOOP_BENCH_ROWS, 0)

@(test)
loop_candidates_bench :: proc(t: ^testing.T) {
	when LOOP_BENCH_ROWS > 0 {
		loop_candidates_test_reset()
		defer loop_candidates_test_reset()
		dir := lc_dir("bench")
		defer {os.remove_all(dir); delete(dir, runtime.heap_allocator())}
		path := fmt.tprintf("%s/memory-index.db", dir)
		f, ok := lc_open(t, path)
		if !ok do return
		t0 := time.tick_now()
		sq.exec(f.db, "BEGIN")
		for i in 0 ..< 3000 {
			lc_source(&f, 1 + i64(i), fmt.tprintf("s%04d", i), i % 5 == 4 ? fmt.tprintf("s%04d", i - 1) : "", i % 3 == 0 ? "claude" : "pi")
		}
		for d in 0 ..< 60 do lc_stats(&f, fmt.tprintf("/t/st%d", d), LC_C / 1000 - i64(d) * 86400, 600_000, 40)
		span := 180 * LC_DAY
		rng := u64(0x9E3779B97F4A7C15)
		next :: proc(r: ^u64) -> u64 {
			r^ ~= r^ << 13; r^ ~= r^ >> 7; r^ ~= r^ << 17
			return r^
		}
		for i in 0 ..< LOOP_BENCH_ROWS {
			ts := LC_C - span + i64(i) * span / LOOP_BENCH_ROWS
			src := 1 + i64(next(&rng) % 3000)
			k := next(&rng) % 100
			c: Lc_Call
			switch {
			case k < 2:  c = {err = fmt.tprintf("bash:err_%d", next(&rng) % 400), op = "bash:x"}
			case k < 3:  c = {op = fmt.tprintf("bash:poll_%d", next(&rng) % 20), polling = true, dur = 30_000}
			case k < 28: c = {op = fmt.tprintf("bash:op_%d", next(&rng) % 300), dur = i64(1000 + next(&rng) % 60_000)}
			case:        c = {tool = "read", op = "read"}
			}
			if k % 20 == 0 && src % 3 == 1 do c.bridge = i64(i) // a claude row with a pi twin below
			lc_call(&f, src, ts, c)
			if c.bridge != 0 do lc_call(&f, src + 1, ts, c)
		}
		sq.exec(f.db, "COMMIT")
		lc_close(&f)
		built := time.tick_since(t0)
		for i in 0 ..< 3 {
			t1 := time.tick_now()
			err := loop_candidates_pass(path, fmt.tprintf("%s/metrics", dir), LC_C, LC_OFF, Memory_Scope{all_accounts = true, allow_pi = true})
			v := loop_candidates_latest()
			fmt.printf("loop_candidates_bench: %d rows (built in %v): pass %d took %v, %d candidates over %d calls, err %q\n",
				LOOP_BENCH_ROWS, built, i + 1, time.tick_since(t1), len(v.candidates), v.calls, err)
		}
	}
}

// loop_candidates: the default scope is the worker's list from memory; session handles only for
// this machine's own callers; another scope ranks on the pool (here on the calling thread).
@(test)
loop_candidates_command :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	heap := runtime.heap_allocator()
	loop_candidates_test_reset()
	defer loop_candidates_test_reset()
	dir := lc_dir("cmd")
	defer {os.remove_all(dir); delete(dir, heap)}
	ddir := fmt.tprintf("%s/data", dir)
	acct := fmt.tprintf("%s/claude", dir)
	for d in ([]string{ddir, acct, fmt.tprintf("%s/pi", dir), fmt.tprintf("%s/codex", dir), fmt.tprintf("%s/copilot", dir)}) do os.make_directory_all(d)
	old_state, old_home_root, old_cooldown := state, home_root, memory_sync_cooldown
	envs := []string{"DECKHAND_DATA_DIR", "CLAUDE_CONFIG_DIR", "PI_CODING_AGENT_DIR", "CODEX_HOME", "COPILOT_HOME"}
	old_env := make([]string, len(envs), heap)
	for e, i in envs do old_env[i] = strings.clone(os.get_env(e, context.temp_allocator), heap)
	defer {
		memory_sync_reset()
		memory_sync_cooldown, home_root, state = old_cooldown, old_home_root, old_state
		for e, i in envs {
			if old_env[i] != "" do os.set_env(e, old_env[i])
			else do os.unset_env(e)
			delete(old_env[i], heap)
		}
		delete(old_env, heap)
	}
	memory_sync_reset()
	memory_sync_cooldown = 1 * time.Hour
	os.set_env("DECKHAND_DATA_DIR", ddir)
	os.set_env("CLAUDE_CONFIG_DIR", acct)
	os.set_env("PI_CODING_AGENT_DIR", fmt.tprintf("%s/pi", dir))
	os.set_env("CODEX_HOME", fmt.tprintf("%s/codex", dir))
	os.set_env("COPILOT_HOME", fmt.tprintf("%s/copilot", dir))
	home_root = ddir
	state = State{}
	state.settings.home_dir = fmt.tprintf("%s/notes", dir)

	run :: proc(t: ^testing.T, c: Loop_Candidates, caller: Caller) -> json.Object {
		r, _ := loop_candidates_apply(c, caller, 0)
		if !testing.expectf(t, r.ok, "loop_candidates: %s", r.error) do return {}
		v, err := jg.parse_string(r.data, .JSON, true, context.temp_allocator)
		testing.expectf(t, err == nil, "not JSON: %s", r.data)
		return v.(json.Object)
	}
	local := Caller{kind = .Control}

	// no pass yet: nothing ranked; the read kicks a sync (the index is updating)
	o := run(t, {}, local)
	testing.expect(t, lc_bool(o, "updating"))
	memory_sync_wait() // then no other sync for an hour: one would drop the fixture's sources (no transcripts on disk)
	path := memory_db_path(context.temp_allocator)
	f, ok := lc_open(t, path)
	if !ok do return
	lc_fixture(&f)
	lc_close(&f)
	testing.expectf(t, !lc_bool(o, "ready") && !lc_bool(o, "scoped") && len(o["candidates"].(json.Array)) == 0, "%v", o)
	testing.expect(t, !lc_bool(o, "ready") && !lc_bool(o, "scoped") && len(o["candidates"].(json.Array)) == 0)

	def, _ := memory_resolve_search_scope(Caller{kind = .Internal}, Memory_Search{})
	testing.expect_value(t, loop_candidates_pass(path, fmt.tprintf("%s/metrics", ddir), LC_C, LC_OFF, def), "")
	mem := loop_candidates_latest()
	o = run(t, {}, local)
	cands := o["candidates"].(json.Array)
	testing.expect(t, lc_bool(o, "ready") && lc_bool(o, "fenced") && o["window_days"].(json.Integer) == LOOP_WINDOW_DAYS)
	testing.expect_value(t, len(cands), min(len(mem.candidates), LOOP_CANDIDATES_DEFAULT_TOP))
	first := cands[0].(json.Object)
	testing.expect_value(t, first["id"].(json.String), mem.candidates[0].id)
	testing.expect(t, first["key"] == nil, "the raw key stays in the core")
	testing.expect(t, strings.contains(string(first["title"].(json.String)), MEMORY_FENCE_START))
	_, has_sessions := first["counted"].(json.Object)["sessions"]
	testing.expect(t, has_sessions)

	// never session handles to a hub, the browser or a mod
	for caller in ([]Caller{{kind = .UI, hub = true}, {kind = .UI, web = true}, {kind = .Mod}}) {
		for x in run(t, {}, caller)["candidates"].(json.Array) {
			_, leaked := x.(json.Object)["counted"].(json.Object)["sessions"]
			testing.expectf(t, !leaked, "sessions for %v", caller.kind)
		}
	}

	o = run(t, {class = "slow", top = 1}, local)
	testing.expect_value(t, len(o["candidates"].(json.Array)), 1)
	testing.expect_value(t, o["candidates"].(json.Array)[0].(json.Object)["class"].(json.String), "slow")
	r, _ := loop_candidates_apply({class = "nope"}, local, 0)
	testing.expect(t, !r.ok)

	// all accounts: another scope, ranked on its own handle, counting the other account's session
	sync.atomic_store(&atlas_problems_test_now_s, LC_C / 1000)
	defer sync.atomic_store(&atlas_problems_test_now_s, 0)
	o = run(t, {all_accounts = true, top = 50}, local)
	testing.expect(t, lc_bool(o, "scoped") && lc_bool(o, "ready"))
	imp: json.Object
	for x in o["candidates"].(json.Array) {
		if strings.contains(string(x.(json.Object)["title"].(json.String)), "python_import_error") do imp = x.(json.Object)
	}
	testing.expect_value(t, imp["counted"].(json.Object)["root_sessions"].(json.Integer), 4)
}
