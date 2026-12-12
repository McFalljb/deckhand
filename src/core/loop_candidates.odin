package core

// The ranked candidate list (loop v4 step 2): what keeps coming back across sessions, ranked by
// estimated time lost × the share of days it came back on. One rule set, the one in
// scripts/loop-eval/replay.py rank(), whose rules are frozen there (a change is listed with its
// score before and after); loop_candidates_test runs both on one made-up index in CI and wants the
// same candidates in the same order with the same numbers (`replay.py compare`).
//
// - loop_rank is pure over any index handle: the live index on the sync worker, any file offline
//   (`deckhand-core-serve rank --db PATH --cutoff ISO`, what the eval calls). The eval runs
//   unscoped; the live pass adds the default account scope, the only difference between them.
// - The worker pass (loop_candidates_refresh_from_worker, on memory_sync_worker after a sync pass,
//   when the index generation changed, at most once every 15 minutes) opens its own read-only
//   handle, swaps the finished list into memory under loop_candidates_mu and writes
//   <data_dir>/metrics/loop-candidates.json (this pass is its only writer). The core thread reads
//   the list from memory (loop_candidates_latest): it never opens the index for it and never waits
//   on a pass (the lock is held only to swap or copy a finished list).
// - COUNTED (row counts and sums of recorded values) and ESTIMATED (waste_s and what derives from
//   it: the score too) are two structs, so a reader cannot mix them.
// - Where today's detectors (atlas_problems.odin) differ from replay.py, this file follows
//   replay.py: an even count's median is the mean of the two middle values; the root session is
//   parent_session_id else session_id; a polling or error row whose op or signature has no string
//   is dropped; the normal-work exclusions are replay.py's three patterns, written out by hand.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:mem/virtual"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:time"
import jg "../jsonguard"
import sq "../sqlite"

// ---- ranking rules (replay.py's, frozen) ----

LOOP_WINDOW_DAYS :: 14 // candidates come from the 14 days before the cutoff
LOOP_BASELINE_DAYS :: 28 // a slow op's own baseline: the 28 days before that window
LOOP_RECENT_DAYS :: 3 // still happening in the last 3 days: chronicity × LOOP_RECENT_BONUS
LOOP_RECENT_BONUS :: 1.25
LOOP_MIN_ROOT_SESSIONS :: 2 // one session's loop is that session's problem
LOOP_RATE_MIN_CALLS :: 3 // no rate over fewer calls of the tools a candidate hit on
LOOP_SLOW_MIN_CUR :: 3
LOOP_SLOW_MIN_BASE :: 5
LOOP_SLOW_RATIO :: 1.5
LOOP_SLOW_MIN_DELTA_MS :: 10_000
LOOP_DEFAULT_STEP_S :: 30.0 // seconds per model step when session_stats has no durations
LOOP_DAY_MS :: i64(86_400_000)

// ---- what this file adds (not ranking rules) ----

LOOP_BREAKAGE_MIN_ROOTS :: 10 // a signature first seen in the last 24 h that already spans 10 root sessions
LOOP_KEEP :: 50 // candidates kept in memory and in the state file
LOOP_TOP :: 5
LOOP_STATE_VERSION :: 1
LOOP_STATE_FILE :: "loop-candidates.json"
LOOP_STATE_MAX_BYTES :: 1024 * 1024 // a state file larger than this is not read back
LOOP_REFRESH_INTERVAL :: 15 * time.Minute

Loop_Class :: enum u8 {Err, Poll, Slow} // in this order, as replay.py sorts the names
LOOP_CLASS_NAMES := [Loop_Class]string{.Err = "err", .Poll = "poll", .Slow = "slow"}
// today's detector of the same group key, so a candidate's id is that detector's problem id
LOOP_CLASS_DETECTOR := [Loop_Class]string{.Err = "recurring_failure", .Poll = "polling_loop", .Slow = "slow_step"}

// A row count or a sum of recorded values; nothing else.
Loop_Counted :: struct {
	hits:            int,
	root_sessions:   int,
	days:            int, // distinct local days with a hit
	last_ts:         i64, // ms
	opportunities:   i64, // err, poll: calls of the tools the candidate hit on, same window
	rate_per_1k:     Maybe(f64), // hits × 1000 ÷ opportunities; none under LOOP_RATE_MIN_CALLS
	measured_ms:     Maybe(i64), // poll: the hits' reliable durations; slow: the hits' durations
	p50_ms:          Maybe(f64), // slow: the window's median
	baseline_p50_ms: Maybe(f64), // slow: the baseline's median
	sessions:        []string, // up to 3 root sessions, the most hits first
}

// waste_s and everything derived from it.
Loop_Estimated :: struct {
	waste_s: f64, // rounded to 0.1 s, as replay.py prints it
	basis:   string,
	step_s:  Maybe(f64), // err, poll: the mean step used, so a reader can redo the sum
}

Loop_Candidate :: struct {
	id:         string, // prob_<tag>_<12hex>: today's detector id for the same key
	class:      Loop_Class,
	key:        string,
	title:      string, // the key, sanitised (untrusted telemetry)
	rank:       int,
	score:      f64, // estimated: round(waste × chronicity, 1)
	chronicity: f64, // round(days ÷ 14 × the recent bonus, 3)
	counted:    Loop_Counted,
	estimated:  Loop_Estimated,
	breakage:   bool,
}

@(private = "file")
Loop_Row :: struct {
	ts, src, tool, dur: i64,
	rel:                bool,
}

@(private = "file")
Loop_Group :: struct {
	id:   i64,
	rows: [dynamic]Loop_Row,
}

// replay.py's round(x, n): the decimal correctly rounded from x's exact value, ties to even.
loop_round :: proc(x: f64, n: int) -> f64 {
	buf: [64]byte
	s := strconv.write_float(buf[:], x, 'f', n, 64)
	if len(s) > 0 && s[0] == '+' do s = s[1:]
	v, _ := strconv.parse_f64(s)
	return v
}

@(private = "file")
loop_floor_div :: proc(a, b: i64) -> i64 {
	q := a / b
	if a % b != 0 && (a < 0) != (b < 0) do q -= 1
	return q
}

// replay.py NORMAL_WORK: normal work, never a candidate (benign no-match exits never reach here:
// the index stores them with is_error = 0).
loop_normal_work :: proc(sig: string) -> bool {
	// (?:^|[:> ])(?:rg|grep|egrep|fgrep|git grep):exit_1$ — grep and rg exit 1 when no line matched
	for name in ([]string{"rg", "grep", "egrep", "fgrep", "git grep"}) {
		tail := fmt.tprintf("%s:exit_1", name)
		if !strings.has_suffix(sig, tail) do continue
		at := len(sig) - len(tail)
		if at == 0 || strings.index_byte(":> ", sig[at - 1]) >= 0 do return true
	}
	// a test runner reporting failing tests; the user declining the call
	for part in ([]string{
		"finished <n> tests in", "finished <n> test in", "tests: <n> failed", "<n> tests failed", "<n> test failed",
		"all tests failed", "the test failed",
		"user doesn't want to proceed", "tool use was rejected", "user rejected",
	}) {
		if strings.contains(sig, part) do return true
	}
	return false
}

@(private = "file")
loop_step_err :: proc(db: ^sq.DB, what: string) -> string {
	return fmt.tprintf("loop candidates: %s: %s", what, string(sq.errmsg(db)))
}

// " AND <dedup>[ AND <scope>]" on `tool_calls tc JOIN sources s`; text binds from ?3. Unscoped: the
// read-time bridge dedup alone (replay.py). Scoped: a Claude bridge twin is dropped only when its pi
// twin is in the same scope, as atlas_problems does.
@(private = "file")
loop_where :: proc(scope: Maybe(Memory_Scope), binds: ^[dynamic]string) -> string {
	sc, scoped := scope.?
	if !scoped do return " AND " + TOOL_CALLS_DEDUP_PREDICATE_SQL
	sb := strings.builder_make(context.temp_allocator)
	proj := memory_append_sources_scope_where(&sb, binds, sc)
	if sc.allow_pi {
		if proj > 0 {
			fmt.sbprintf(&sb, ` AND NOT (s.harness = 'claude' AND tc.is_bridge_id = 1 AND EXISTS (
				SELECT 1 FROM tool_calls p JOIN sources ps ON ps.source_id = p.source_id
				WHERE p.is_bridge_id = 1 AND p.call_id_hash = tc.call_id_hash AND ps.harness = 'pi'
				  AND (ps.canonical_project = ?%d OR (ps.canonical_project = '' AND ps.project_path = ?%d))))`, proj, proj)
		} else {
			strings.write_string(&sb, " AND " + TOOL_CALLS_DEDUP_PREDICATE_SQL)
		}
	}
	return strings.to_string(sb)
}

@(private = "file")
loop_prepare :: proc(db: ^sq.DB, sql: string, lo, hi: i64, binds: []string) -> (st: ^sq.Stmt, err: string) {
	st, err = sq.prepare(db, sql)
	if err != "" do return nil, fmt.tprintf("loop candidates: %s", err)
	sq.bind_int64(st, 1, lo)
	sq.bind_int64(st, 2, hi)
	for b, i in binds[2:] do sq.bind_text(st, i + 3, b)
	return st, ""
}

// tool_strings.val by id, or ok = false when the id has none (replay.py's inner join drops the row)
@(private = "file")
loop_string :: proc(st: ^sq.Stmt, id: i64, allocator: runtime.Allocator) -> (val: string, ok: bool) {
	sq.reset(st)
	sq.bind_int64(st, 1, id)
	if sq.step(st) != sq.ROW do return "", false
	return sq.column_text(st, 0, allocator), true
}

@(private = "file")
loop_group :: proc(groups: ^map[i64]Loop_Group, id: i64, row: Loop_Row) {
	_, g, inserted, _ := map_entry(groups, id)
	if inserted do g^ = {id = id, rows = make([dynamic]Loop_Row, context.temp_allocator)}
	append(&g.rows, row)
}

// groups in id order, so a pass is the same whatever order the rows came in
@(private = "file")
loop_groups_sorted :: proc(groups: map[i64]Loop_Group) -> []Loop_Group {
	out := make([]Loop_Group, len(groups), context.temp_allocator)
	i := 0
	for _, g in groups {
		out[i] = g
		i += 1
	}
	slice.sort_by(out, proc(a, b: Loop_Group) -> bool {return a.id < b.id})
	return out
}

@(private = "file")
Loop_Ctx :: struct {
	c, lo, off: i64,
	roots:      map[i64]string, // source_id -> root session
	alloc:      runtime.Allocator,
	out:        [dynamic]Loop_Candidate,
}

// replay.py add(): nil when the rows span fewer than LOOP_MIN_ROOT_SESSIONS root sessions.
@(private = "file")
loop_add :: proc(ctx: ^Loop_Ctx, class: Loop_Class, key: string, rows: []Loop_Row, waste_s: f64) -> ^Loop_Candidate {
	by_root := make(map[string]int, 16, context.temp_allocator)
	days := make(map[i64]struct{}, 16, context.temp_allocator)
	last := i64(min(i64))
	for r in rows {
		by_root[ctx.roots[r.src]] += 1
		days[loop_floor_div(r.ts + ctx.off, LOOP_DAY_MS)] = {}
		last = max(last, r.ts)
	}
	if len(by_root) < LOOP_MIN_ROOT_SESSIONS do return nil
	chron := f64(len(days)) / LOOP_WINDOW_DAYS * (last >= ctx.c - LOOP_RECENT_DAYS * LOOP_DAY_MS ? LOOP_RECENT_BONUS : 1.0)
	Root_N :: struct {root: string, n: int}
	ranked := make([dynamic]Root_N, 0, len(by_root), context.temp_allocator)
	for root, n in by_root do append(&ranked, Root_N{root, n})
	slice.sort_by(ranked[:], proc(a, b: Root_N) -> bool {return a.n != b.n ? a.n > b.n : a.root < b.root})
	sessions := make([]string, min(3, len(ranked)), ctx.alloc)
	for &s, i in sessions do s = strings.clone(ranked[i].root, ctx.alloc)
	append(&ctx.out, Loop_Candidate{
		id = atlas_problem_id(LOOP_CLASS_DETECTOR[class], key, ctx.alloc),
		class = class,
		key = strings.clone(key, ctx.alloc),
		title = atlas_problem_sanitize_text(key, allocator = ctx.alloc),
		score = loop_round(waste_s * chron, 1),
		chronicity = loop_round(chron, 3),
		counted = {hits = len(rows), root_sessions = len(by_root), days = len(days), last_ts = last, sessions = sessions},
		estimated = {waste_s = loop_round(waste_s, 1)},
	})
	return &ctx.out[len(ctx.out) - 1]
}

@(private = "file")
loop_median :: proc(xs: []i64) -> f64 {
	if len(xs) == 0 do return 0
	slice.sort(xs)
	n := len(xs)
	if n % 2 == 1 do return f64(xs[n / 2])
	return (f64(xs[n / 2 - 1]) + f64(xs[n / 2])) / 2
}

// The ranked candidates over the LOOP_WINDOW_DAYS before cutoff_ms (local days at tz_off_ms), all of
// them, best first; calls: every call in the window (scope and dedup applied). Read-only, in one
// deferred transaction; candidates and their strings in allocator, scratch in the temp allocator.
// scope nil: every source (the eval); else that scope (the live list).
loop_rank :: proc(db: ^sq.DB, cutoff_ms, tz_off_ms: i64, scope: Maybe(Memory_Scope) = nil, allocator := context.allocator) -> (cands: []Loop_Candidate, calls: i64, err: string) {
	ctx := Loop_Ctx{c = cutoff_ms, lo = cutoff_ms - LOOP_WINDOW_DAYS * LOOP_DAY_MS, off = tz_off_ms, alloc = allocator}
	ctx.out = make([dynamic]Loop_Candidate, allocator)
	if berr := sq.exec(db, "BEGIN DEFERRED"); berr != "" do return nil, 0, fmt.tprintf("loop candidates: %s", berr)
	defer sq.rollback(db)

	// S0: the mean step over session_stats in the window
	step_s := LOOP_DEFAULT_STEP_S
	{
		st, perr := sq.prepare(db, `SELECT SUM(duration_ms), SUM(tool_calls) FROM session_stats
			WHERE date_ts >= ?1 AND date_ts < ?2 AND duration_ms > 0 AND tool_calls > 0`)
		if perr != "" do return nil, 0, fmt.tprintf("loop candidates: %s", perr)
		defer sq.finalize(st)
		sq.bind_int64(st, 1, loop_floor_div(ctx.lo, 1000))
		sq.bind_int64(st, 2, loop_floor_div(ctx.c, 1000))
		if sq.step(st) != sq.ROW do return nil, 0, loop_step_err(db, "step cost")
		if n := sq.column_int64(st, 1); n != 0 do step_s = f64(sq.column_int64(st, 0)) / 1000 / f64(n)
	}

	ctx.roots = make(map[i64]string, 1024, context.temp_allocator)
	{
		st, perr := sq.prepare(db, "SELECT source_id, CASE WHEN parent_session_id != '' THEN parent_session_id ELSE session_id END FROM sources")
		if perr != "" do return nil, 0, fmt.tprintf("loop candidates: %s", perr)
		defer sq.finalize(st)
		rc: i32
		for rc = sq.step(st); rc == sq.ROW; rc = sq.step(st) do ctx.roots[sq.column_int64(st, 0)] = sq.column_text(st, 1)
		if rc != sq.DONE do return nil, 0, loop_step_err(db, "sources")
	}

	binds := make([dynamic]string, 0, 8, context.temp_allocator)
	append(&binds, "", "")
	cond := loop_where(scope, &binds)
	FROM :: "FROM tool_calls tc JOIN sources s ON s.source_id = tc.source_id WHERE tc.ts_ms >= ?1 AND tc.ts_ms < ?2"

	strs, serr := sq.prepare(db, "SELECT val FROM tool_strings WHERE id = ?1")
	if serr != "" do return nil, 0, fmt.tprintf("loop candidates: %s", serr)
	defer sq.finalize(strs)

	// S4: opportunities, calls per tool in the window
	opp := make(map[i64]i64, 64, context.temp_allocator)
	{
		st, perr := loop_prepare(db, fmt.tprintf("SELECT tc.tool_id, COUNT(*) %s%s GROUP BY tc.tool_id", FROM, cond), ctx.lo, ctx.c, binds[:])
		if perr != "" do return nil, 0, perr
		defer sq.finalize(st)
		rc: i32
		for rc = sq.step(st); rc == sq.ROW; rc = sq.step(st) {
			opp[sq.column_int64(st, 0)] = sq.column_int64(st, 1)
			calls += sq.column_int64(st, 1)
		}
		if rc != sq.DONE do return nil, 0, loop_step_err(db, "opportunities")
	}

	// S1, S2: errors by signature, polling by op; each hit costs one mean step
	for class in ([]Loop_Class{.Err, .Poll}) {
		groups := make(map[i64]Loop_Group, 256, context.temp_allocator)
		col, flag := class == .Err ? "tc.err_sig_id" : "tc.op_id", class == .Err ? "tc.is_error" : "tc.is_polling"
		sql := fmt.tprintf("SELECT tc.ts_ms, tc.source_id, %s, tc.tool_id, tc.duration_ms, tc.dur_reliable %s AND %s = 1%s", col, FROM, flag, cond)
		st, perr := loop_prepare(db, sql, ctx.lo, ctx.c, binds[:])
		if perr != "" do return nil, 0, perr
		rc: i32
		for rc = sq.step(st); rc == sq.ROW; rc = sq.step(st) {
			loop_group(&groups, sq.column_int64(st, 2), Loop_Row{
				ts = sq.column_int64(st, 0), src = sq.column_int64(st, 1), tool = sq.column_int64(st, 3),
				dur = sq.column_int64(st, 4), rel = sq.column_int64(st, 5) == 1,
			})
		}
		sq.finalize(st)
		if rc != sq.DONE do return nil, 0, loop_step_err(db, LOOP_CLASS_NAMES[class])
		for g in loop_groups_sorted(groups) {
			key, ok := loop_string(strs, g.id, context.temp_allocator)
			if !ok || (class == .Err && loop_normal_work(key)) do continue
			x := loop_add(&ctx, class, key, g.rows[:], f64(len(g.rows)) * step_s)
			if x == nil do continue
			x.estimated.basis = "hits × mean step"
			x.estimated.step_s = step_s
			tools := make(map[i64]struct{}, 4, context.temp_allocator)
			measured: i64 = 0
			first := i64(max(i64))
			for r in g.rows {
				tools[r.tool] = {}
				if r.rel do measured += r.dur
				first = min(first, r.ts)
			}
			for tl in tools do x.counted.opportunities += opp[tl]
			if x.counted.opportunities >= LOOP_RATE_MIN_CALLS {
				x.counted.rate_per_1k = f64(i64(x.counted.hits) * 1000) / f64(x.counted.opportunities)
			}
			if class == .Poll do x.counted.measured_ms = measured
			if class == .Err && x.counted.root_sessions >= LOOP_BREAKAGE_MIN_ROOTS && first >= ctx.c - LOOP_DAY_MS {
				seen, berr := loop_seen_before(db, g.id, ctx.c - LOOP_DAY_MS)
				if berr != "" do return nil, 0, berr
				x.breakage = !seen
			}
		}
	}

	// S3: slow, reliable non-polling shell calls over the baseline and the window
	shell := strings.builder_make(context.temp_allocator)
	for t, i in TOOL_CALLS_SHELL_TOOLS {
		fmt.sbprintf(&shell, "%s'%s'", i > 0 ? "," : "", t) // plain words
	}
	durs := make(map[i64]Loop_Group, 256, context.temp_allocator)
	{
		sql := fmt.tprintf(`SELECT tc.ts_ms, tc.source_id, tc.op_id, tc.duration_ms %s AND tc.dur_reliable = 1 AND tc.is_polling = 0
			AND tc.tool_id IN (SELECT id FROM tool_strings WHERE val IN (%s))%s`, FROM, strings.to_string(shell), cond)
		st, perr := loop_prepare(db, sql, ctx.lo - LOOP_BASELINE_DAYS * LOOP_DAY_MS, ctx.c, binds[:])
		if perr != "" do return nil, 0, perr
		rc: i32
		for rc = sq.step(st); rc == sq.ROW; rc = sq.step(st) {
			loop_group(&durs, sq.column_int64(st, 2), Loop_Row{ts = sq.column_int64(st, 0), src = sq.column_int64(st, 1), dur = sq.column_int64(st, 3)})
		}
		sq.finalize(st)
		if rc != sq.DONE do return nil, 0, loop_step_err(db, "slow")
	}
	for g in loop_groups_sorted(durs) {
		before := make([dynamic]i64, 0, len(g.rows), context.temp_allocator)
		cur := make([dynamic]Loop_Row, 0, len(g.rows), context.temp_allocator)
		for r in g.rows {
			if r.ts < ctx.lo do append(&before, r.dur)
			else do append(&cur, r)
		}
		cur_d := make([]i64, len(cur), context.temp_allocator)
		for r, i in cur do cur_d[i] = r.dur
		b50, c50 := loop_median(before[:]), loop_median(cur_d)
		if len(before) < LOOP_SLOW_MIN_BASE || len(cur) < LOOP_SLOW_MIN_CUR || c50 < LOOP_SLOW_RATIO * b50 || c50 - b50 < LOOP_SLOW_MIN_DELTA_MS do continue
		key, ok := loop_string(strs, g.id, context.temp_allocator)
		if !ok do continue
		excess := make([dynamic]Loop_Row, 0, len(cur), context.temp_allocator)
		waste, measured := 0.0, i64(0)
		for r in cur {
			waste += max(0, f64(r.dur) - b50) // each term a multiple of 0.5: the sum is exact in any order
			if f64(r.dur) > b50 {
				append(&excess, r)
				measured += r.dur
			}
		}
		x := loop_add(&ctx, .Slow, key, excess[:], waste / 1000)
		if x == nil do continue
		x.estimated.basis = "time over its own 28-day median"
		x.counted.measured_ms = measured
		x.counted.p50_ms = c50
		x.counted.baseline_p50_ms = b50
	}

	slice.sort_by(ctx.out[:], proc(a, b: Loop_Candidate) -> bool {
		if a.score != b.score do return a.score > b.score
		if a.class != b.class do return a.class < b.class
		return a.key < b.key
	})
	for &x, i in ctx.out do x.rank = i + 1
	return ctx.out[:], calls, ""
}

// Whether an error signature has a row before ts (any scope): breakage wants a signature that is new.
@(private = "file")
loop_seen_before :: proc(db: ^sq.DB, sig_id, ts: i64) -> (seen: bool, err: string) {
	st, perr := sq.prepare(db, "SELECT 1 FROM tool_calls WHERE is_error = 1 AND err_sig_id = ?1 AND ts_ms < ?2 LIMIT 1")
	if perr != "" do return false, fmt.tprintf("loop candidates: %s", perr)
	defer sq.finalize(st)
	sq.bind_int64(st, 1, sig_id)
	sq.bind_int64(st, 2, ts)
	switch sq.step(st) {
	case sq.ROW:  return true, ""
	case sq.DONE: return false, ""
	}
	return false, loop_step_err(db, "breakage")
}

// ---- JSON ----

@(private = "file")
loop_json_f64 :: proc(b: ^strings.Builder, v: Maybe(f64)) {
	if x, ok := v.?; ok do fmt.sbprintf(b, "%v", x)
	else do strings.write_string(b, "null")
}

@(private = "file")
loop_json_strings :: proc(b: ^strings.Builder, xs: []string) {
	strings.write_byte(b, '[')
	for s, i in xs {
		if i > 0 do strings.write_byte(b, ',')
		json_quote(b, s)
	}
	strings.write_byte(b, ']')
}

// The product's shape: COUNTED and ESTIMATED apart. wire (the loop_candidates command): no raw
// key, the title inside the memory fence; sessions: the root session handles (never for a hub,
// the browser or a mod).
loop_candidate_json :: proc(b: ^strings.Builder, x: Loop_Candidate, wire := false, sessions := true) {
	strings.write_string(b, `{"id":`)
	json_quote(b, x.id)
	fmt.sbprintf(b, `,"class":"%s"`, LOOP_CLASS_NAMES[x.class])
	if !wire {
		strings.write_string(b, `,"key":`)
		json_quote(b, x.key)
	}
	strings.write_string(b, `,"title":`)
	json_quote(b, wire ? memory_fence(x.title) : x.title)
	fmt.sbprintf(b, `,"rank":%d,"score":%v,"chronicity":%v`, x.rank, x.score, x.chronicity)
	k := x.counted
	fmt.sbprintf(b, `,"counted":{{"hits":%d,"root_sessions":%d,"days":%d,"last_ts":%d,"opportunities":%d,"rate_per_1k":`, k.hits, k.root_sessions, k.days, k.last_ts, k.opportunities)
	loop_json_f64(b, k.rate_per_1k)
	strings.write_string(b, `,"measured_ms":`)
	if m, ok := k.measured_ms.?; ok do fmt.sbprintf(b, "%d", m)
	else do strings.write_string(b, "null")
	strings.write_string(b, `,"p50_ms":`)
	loop_json_f64(b, k.p50_ms)
	strings.write_string(b, `,"baseline_p50_ms":`)
	loop_json_f64(b, k.baseline_p50_ms)
	if sessions {
		strings.write_string(b, `,"sessions":`)
		loop_json_strings(b, k.sessions)
	}
	fmt.sbprintf(b, `}},"estimated":{{"waste_s":%v,"basis":`, x.estimated.waste_s)
	json_quote(b, x.estimated.basis)
	strings.write_string(b, `,"step_s":`)
	loop_json_f64(b, x.estimated.step_s)
	fmt.sbprintf(b, `}},"breakage":%v}}`, x.breakage)
}

// `replay.py rank --json`'s shape, for `replay.py compare` (plus id and rate_per_1k, which compare
// checks against replay.py's placebo rate). last: Python's isoformat of the UTC time.
loop_rank_replay_json :: proc(cutoff: string, cands: []Loop_Candidate, allocator := context.temp_allocator) -> string {
	b := strings.builder_make(allocator)
	strings.write_string(&b, `{"cutoff":`)
	json_quote(&b, cutoff)
	strings.write_string(&b, `,"manifest_sha256":null,"candidates":[`)
	for x, i in cands {
		if i > 0 do strings.write_byte(&b, ',')
		k := x.counted
		fmt.sbprintf(&b, "\n" + `{{"class":"%s","key":`, LOOP_CLASS_NAMES[x.class])
		json_quote(&b, x.key)
		fmt.sbprintf(&b, `,"count":%d,"root_sessions":%d,"days":%d,"last":`, k.hits, k.root_sessions, k.days)
		json_quote(&b, loop_iso_utc(k.last_ts))
		fmt.sbprintf(&b, `,"waste_s":%v,"chronicity":%v,"score":%v,"sessions":`, x.estimated.waste_s, x.chronicity, x.score)
		loop_json_strings(&b, k.sessions)
		if x.class == .Slow {
			fmt.sbprintf(&b, `,"baseline_p50_s":%v,"p50_s":%v`, loop_round(k.baseline_p50_ms.? / 1000, 1), loop_round(k.p50_ms.? / 1000, 1))
		}
		fmt.sbprintf(&b, `,"rank":%d,"id":"%s","rate_per_1k":`, x.rank, x.id)
		loop_json_f64(&b, k.rate_per_1k)
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, "]}\n")
	return strings.to_string(b)
}

// datetime.fromtimestamp(ms / 1000, timezone.utc).isoformat()
@(private = "file")
loop_iso_utc :: proc(ms: i64) -> string {
	t := time.unix(loop_floor_div(ms, 1000), (ms - loop_floor_div(ms, 1000) * 1000) * 1_000_000)
	y, mon, d := time.date(t)
	h, mi, s := time.clock(t)
	frac := ms - loop_floor_div(ms, 1000) * 1000
	if frac == 0 do return fmt.tprintf("%04d-%02d-%02dT%02d:%02d:%02d+00:00", y, int(mon), d, h, mi, s)
	return fmt.tprintf("%04d-%02d-%02dT%02d:%02d:%02d.%03d000+00:00", y, int(mon), d, h, mi, s, frac)
}

// `deckhand-core-serve rank --db PATH --cutoff ISO [--top N]`: loop_rank, unscoped, on any index
// file opened read-only and immutable; replay.py rank --json's shape. cutoff: an ISO time with
// seconds and a UTC offset (its offset sets the local days, as in replay.py).
loop_rank_offline :: proc(db_path, cutoff: string, top: int) -> (out: string, err: string) {
	t, off_min, consumed := time.iso8601_to_time_and_offset(cutoff)
	if consumed == 0 || consumed != len(cutoff) do return "", "--cutoff wants an ISO time with seconds and a UTC offset, e.g. 2026-12-01T00:00:00-05:00"
	abs, _ := filepath.abs(db_path, context.temp_allocator)
	if !os.is_file(abs) do return "", fmt.tprintf("no database at %s", db_path)
	db, oerr := sq.open_readonly(abs)
	if oerr != "" do return "", fmt.tprintf("cannot open %s: %s", db_path, oerr)
	defer sq.close(db)
	// t is the wall time read as UTC: the instant is t less the offset
	cands, _, rerr := loop_rank(db, time.time_to_unix_nano(t) / 1_000_000 - i64(off_min) * 60_000, i64(off_min) * 60_000, nil, context.temp_allocator)
	if rerr != "" do return "", rerr
	if top > 0 && len(cands) > top do cands = cands[:top]
	return loop_rank_replay_json(cutoff, cands), ""
}

// ---- loop_candidates: the command ----

// The ranked list. The default scope (this Mac's default accounts and pi, every project) is the
// worker's finished list, read from memory on the core thread. Any other scope (a project tab,
// project_id, account, all_accounts) ranks on the atlas_problems worker pool: pending, then
// finished; when the pool is busy it fails at once (`too many concurrent atlas_problems requests`,
// or one already in flight for this caller), as atlas_problems does. request_id 0 runs it on the
// calling thread (tests).
Loop_Candidates :: struct {
	top:          int    `cmd:"omit,nonneg,max=50"`,
	class:        string `cmd:"omit"`, // "", "err", "poll", "slow"
	project_id:   u64    `cmd:"omit"`,
	account:      string `cmd:"omit"`,
	all_accounts: bool   `cmd:"omit"`,
}

LOOP_CANDIDATES_DEFAULT_TOP :: 20

loop_caller_may_candidates :: proc(caller: Caller, c: Loop_Candidates) -> bool {
	return memory_caller_may_scoped_query(caller, c.project_id, c.account, c.all_accounts)
}

// Root session handles go to this machine's own callers only: never to a hub, the browser or a mod.
@(private = "file")
loop_caller_may_see_sessions :: proc(caller: Caller) -> bool {
	return !caller.hub && !caller_from_web(caller) && !(caller.kind == .UI && window_link_hub()) && caller.kind != .Mod
}

// {computed_at, window_days, calls, ready, updating, scoped, error?, top5_changed_at, fenced, note,
// candidates}: ready = a ranking has finished (else candidates is empty); updating = the index is
// syncing (the list, if any, is from computed_at).
@(private = "file")
loop_candidates_marshal :: proc(v: Loop_Candidates_View, class: string, top: int, sessions, updating, scoped: bool) -> string {
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"computed_at":%d,"window_days":%d,"calls":%d,"ready":%v,"updating":%v,"scoped":%v`, v.computed_at_ms, LOOP_WINDOW_DAYS, v.calls, v.ready, updating, scoped)
	if v.error != "" {
		strings.write_string(&b, `,"error":`)
		json_quote(&b, v.error)
	}
	fmt.sbprintf(&b, `,"top5_changed_at":%d,"fenced":true,"note":`, v.top5_changed_at_ms)
	json_quote(&b, ATLAS_PROBLEMS_DATA_NOTE)
	strings.write_string(&b, `,"candidates":[`)
	n := 0
	for x in v.candidates {
		if n >= top do break
		if class != "" && LOOP_CLASS_NAMES[x.class] != class do continue
		if n > 0 do strings.write_byte(&b, ',')
		loop_candidate_json(&b, x, wire = true, sessions = sessions)
		n += 1
	}
	strings.write_string(&b, "]}")
	return strings.to_string(b)
}

@(private = "file")
Loop_Job :: struct {
	db_path:             string, // heap
	scope:               Memory_Scope, // heap strings
	class:               string, // heap
	cutoff_ms, tz_off_ms: i64,
	top:                 int,
	sessions, updating:  bool,
}

@(private = "file")
loop_job_free :: proc(ctx: rawptr) {
	job := (^Loop_Job)(ctx)
	heap := runtime.heap_allocator()
	delete(job.db_path, heap)
	delete(job.scope.project_path, heap)
	delete(job.scope.claude_account, heap)
	delete(job.scope.codex_account, heap)
	delete(job.scope.copilot_account, heap)
	delete(job.class, heap)
	free(job, heap)
}

@(private = "file")
loop_run_job :: proc(ctx: rawptr, cancelled: ^bool, allocator: runtime.Allocator) -> (data: string, err: string) {
	job := (^Loop_Job)(ctx)
	scratch: virtual.Arena
	_ = virtual.arena_init_growing(&scratch)
	defer virtual.arena_destroy(&scratch)
	prev_temp := context.temp_allocator
	context.temp_allocator = virtual.arena_allocator(&scratch)
	defer context.temp_allocator = prev_temp

	v := Loop_Candidates_View{computed_at_ms = job.cutoff_ms}
	db, status, oerr := atlas_prob_open_ro_db(job.db_path)
	if status == .Invalid do return "", strings.clone(oerr != "" ? oerr : "failed to open memory index database", allocator)
	if status == .Ready {
		defer sq.close(db)
		if cancelled != nil do sq.progress_handler(db, 10_000, atlas_prob_cancel_progress_cb, rawptr(cancelled))
		cands, calls, rerr := loop_rank(db, job.cutoff_ms, job.tz_off_ms, job.scope, context.temp_allocator)
		if cancelled != nil && sync.atomic_load(cancelled) do return "", strings.clone("cancelled", allocator)
		if rerr != "" do return "", strings.clone(rerr, allocator)
		v.ready, v.candidates, v.calls = true, cands, calls
	}
	return strings.clone(loop_candidates_marshal(v, job.class, job.top, job.sessions, job.updating || status != .Ready, true), allocator), ""
}

loop_candidates_apply :: proc(c: Loop_Candidates, caller: Caller, request_id: u64 = 0) -> (r: Result, changed: bool) {
	t0 := time.tick_now()
	class := strings.trim_space(c.class)
	if class != "" && class != "err" && class != "poll" && class != "slow" do return fail("class must be err, poll or slow"), false
	sc, serr := memory_resolve_search_scope(caller, Memory_Search{project_id = c.project_id, account = c.account, all_accounts = c.all_accounts})
	if serr != "" do return fail(serr), false
	db_path := memory_db_path(context.temp_allocator)
	if db_path == "" do return fail("data directory is not available"), false
	top := c.top > 0 ? min(c.top, LOOP_KEEP) : LOOP_CANDIDATES_DEFAULT_TOP
	updating := memory_sync_kick_if_needed(db_path)
	sessions := loop_caller_may_see_sessions(caller)

	// No project, account or all_accounts asked, and not a project tab: the default scope the worker
	// ranks (default accounts and pi), from memory. As atlas_problems' state, an Atlas caller's own
	// default (every account) is narrowed to it; all_accounts ranks every account on the pool.
	if !sc.is_project_tab && sc.project_path == "" && c.account == "" && !c.all_accounts {
		return {ok = true, data = loop_candidates_marshal(loop_candidates_latest(), class, top, sessions, updating, false)}, false
	}

	now_s := time.time_to_unix(time.now())
	when ODIN_TEST {
		if override := sync.atomic_load(&atlas_problems_test_now_s); override > 0 do now_s = override
	}
	heap := runtime.heap_allocator()
	job := new(Loop_Job, heap)
	job^ = Loop_Job{
		db_path = strings.clone(db_path, heap),
		scope = Memory_Scope{
			is_project_tab  = sc.is_project_tab,
			project_path    = strings.clone(sc.project_path, heap),
			claude_account  = strings.clone(sc.claude_account, heap),
			codex_account   = strings.clone(sc.codex_account, heap),
			copilot_account = strings.clone(sc.copilot_account, heap),
			allow_pi        = sc.allow_pi,
			all_accounts    = sc.all_accounts,
		},
		class = strings.clone(class, heap),
		cutoff_ms = now_s * 1000,
		tz_off_ms = atlas_prob_local_tz_offset_s(now_s) * 1000,
		top = top,
		sessions = sessions,
		updating = updating,
	}
	return async_job_pool_submit(&atlas_problems_pool, request_id, caller, t0, rawptr(job), loop_run_job, loop_job_free), false
}

// ---- the live list: the worker pass and the core thread's read ----

Loop_Candidates_View :: struct {
	ready:              bool, // a pass has finished since the core started
	computed_at_ms:     i64,
	calls:              i64,
	candidates:         []Loop_Candidate,
	top5_changed_at_ms: i64,
	error:              string, // the last pass's error; the list (if any) is the one before it
}

@(private = "file")
Loop_List :: struct {
	arena:              virtual.Arena,
	computed_at_ms:     i64,
	calls:              i64,
	candidates:         []Loop_Candidate,
	top5:               []string,
	top5_changed_at_ms: i64,
}

@(private = "package")
loop_candidates_mu: sync.Mutex
@(private = "file")
loop_list: ^Loop_List // under loop_candidates_mu
@(private = "file")
loop_error: string // heap, under loop_candidates_mu
@(private = "file")
loop_last_gen: u64 // the worker's throttle, under loop_candidates_mu
@(private = "file")
loop_last_tick: time.Tick
@(private = "file")
loop_has_run: bool
@(private = "package")
loop_refresh_interval: time.Duration = LOOP_REFRESH_INTERVAL

// tests: a pass waits here (after it opened the index, before it ranks) while loop_test_hold is set
@(private = "package")
loop_test_hold: bool
@(private = "package")
loop_test_entered, loop_test_release: sync.Sema

// The finished list, copied into allocator. The core thread's read: memory only; it takes the lock
// a pass holds only to swap a finished list in.
loop_candidates_latest :: proc(allocator := context.temp_allocator) -> (v: Loop_Candidates_View) {
	sync.lock(&loop_candidates_mu)
	defer sync.unlock(&loop_candidates_mu)
	v.error = strings.clone(loop_error, allocator)
	if loop_list == nil do return v
	v.ready = true
	v.computed_at_ms, v.calls, v.top5_changed_at_ms = loop_list.computed_at_ms, loop_list.calls, loop_list.top5_changed_at_ms
	v.candidates = make([]Loop_Candidate, len(loop_list.candidates), allocator)
	for x, i in loop_list.candidates {
		y := x
		y.id, y.key, y.title = strings.clone(x.id, allocator), strings.clone(x.key, allocator), strings.clone(x.title, allocator)
		y.estimated.basis = strings.clone(x.estimated.basis, allocator)
		y.counted.sessions = make([]string, len(x.counted.sessions), allocator)
		for s, j in x.counted.sessions do y.counted.sessions[j] = strings.clone(s, allocator)
		v.candidates[i] = y
	}
	return v
}

// On memory_sync_worker after a successful sync pass (memory_index.odin): a pass when the index
// generation changed and LOOP_REFRESH_INTERVAL has passed since the last one.
@(private = "package")
loop_candidates_refresh_from_worker :: proc(snap: Atlas_Problems_Refresh_Snap, completed_gen: u64, cancel: ^bool) {
	if snap.skip || snap.db_path == "" || completed_gen == 0 do return
	sync.lock(&loop_candidates_mu)
	due := completed_gen != loop_last_gen && (!loop_has_run || time.tick_since(loop_last_tick) >= loop_refresh_interval)
	if due {
		loop_last_gen, loop_last_tick, loop_has_run = completed_gen, time.tick_now(), true
	}
	sync.unlock(&loop_candidates_mu)
	if !due do return
	metrics := snap.state_path != "" ? filepath.dir(snap.state_path) : ""
	_ = loop_candidates_pass(snap.db_path, metrics, snap.now_s * 1000, snap.tz_off_s * 1000, snap.scope, cancel)
}

@(private = "file")
loop_set_error :: proc(err: string) {
	sync.lock(&loop_candidates_mu)
	delete(loop_error, runtime.heap_allocator())
	loop_error = strings.clone(err, runtime.heap_allocator())
	sync.unlock(&loop_candidates_mu)
}

// One pass: rank on its own read-only handle, then swap the list in and write the state file.
// Returns the error it recorded ("" also when there is no index yet or the pass was cancelled).
@(private = "package")
loop_candidates_pass :: proc(db_path, metrics_dir: string, cutoff_ms, tz_off_ms: i64, scope: Memory_Scope, cancel: ^bool = nil) -> string {
	db, status, oerr := atlas_prob_open_ro_db(db_path)
	if status == .Missing || status == .Old_Schema do return ""
	if status != .Ready || db == nil {
		loop_set_error(oerr)
		return oerr
	}
	defer sq.close(db)
	if cancel != nil {
		if sync.atomic_load(cancel) do return ""
		sq.progress_handler(db, 10_000, atlas_prob_cancel_progress_cb, rawptr(cancel))
	}
	when ODIN_TEST {
		if sync.atomic_load(&loop_test_hold) {
			sync.sema_post(&loop_test_entered)
			sync.sema_wait(&loop_test_release)
		}
	}
	heap := runtime.heap_allocator()
	list := new(Loop_List, heap)
	if virtual.arena_init_growing(&list.arena) != nil {
		free(list, heap)
		loop_set_error("out of memory")
		return "out of memory"
	}
	alloc := virtual.arena_allocator(&list.arena)
	cands, calls, rerr := loop_rank(db, cutoff_ms, tz_off_ms, scope, alloc)
	if rerr != "" || (cancel != nil && sync.atomic_load(cancel)) {
		virtual.arena_destroy(&list.arena)
		free(list, heap)
		if cancel != nil && sync.atomic_load(cancel) do return ""
		loop_set_error(rerr)
		return rerr
	}
	list.computed_at_ms = time.time_to_unix_nano(time.now()) / 1_000_000
	list.calls = calls
	list.candidates = cands[:min(len(cands), LOOP_KEEP)]
	list.top5 = make([]string, min(len(cands), LOOP_TOP), alloc)
	for &id, i in list.top5 do id = cands[i].id

	// top5_changed_at: when the set of the top five ids last changed (step 3 starts from it)
	path := metrics_dir != "" ? fmt.tprintf("%s/%s", metrics_dir, LOOP_STATE_FILE) : ""
	sync.lock(&loop_candidates_mu)
	prev_top5, prev_at, have_prev := []string{}, i64(0), loop_list != nil
	if have_prev do prev_top5, prev_at = slice.clone(loop_list.top5, context.temp_allocator), loop_list.top5_changed_at_ms
	sync.unlock(&loop_candidates_mu)
	if !have_prev do prev_top5, prev_at, have_prev = loop_state_top5(path)
	same := have_prev && len(prev_top5) == len(list.top5)
	for id in list.top5 {
		if !slice.contains(prev_top5, id) do same = false
	}
	list.top5_changed_at_ms = same ? prev_at : list.computed_at_ms

	werr := ""
	if path != "" {
		real_dir, derr := memory_ensure_dir_nofollow(metrics_dir)
		if derr != "" do werr = derr
		else if ok, e := memory_write_atomic(real_dir, fmt.tprintf("%s/%s", real_dir, LOOP_STATE_FILE), loop_state_json(list)); !ok do werr = e
	}

	sync.lock(&loop_candidates_mu)
	old := loop_list
	loop_list = list
	delete(loop_error, heap)
	loop_error = strings.clone(werr, heap)
	sync.unlock(&loop_candidates_mu)
	if old != nil {
		virtual.arena_destroy(&old.arena)
		free(old, heap)
	}
	return werr
}

@(private = "file")
loop_state_json :: proc(l: ^Loop_List) -> string {
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"version":%d,"computed_at":%d,"window_days":%d,"calls":%d,"top5":`, LOOP_STATE_VERSION, l.computed_at_ms, LOOP_WINDOW_DAYS, l.calls)
	loop_json_strings(&b, l.top5)
	fmt.sbprintf(&b, `,"top5_changed_at":%d,"candidates":[`, l.top5_changed_at_ms)
	for x, i in l.candidates {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_byte(&b, '\n')
		loop_candidate_json(&b, x)
	}
	strings.write_string(&b, "]}\n")
	return strings.to_string(b)
}

// The last state file's top five and when they changed (the first pass after a start), else ok = false.
@(private = "file")
loop_state_top5 :: proc(path: string) -> (top5: []string, changed_at: i64, ok: bool) {
	if path == "" do return
	raw, exists, rerr := memory_read_text_nofollow(path, context.temp_allocator)
	if !exists || rerr != "" || len(raw) > LOOP_STATE_MAX_BYTES do return
	v, perr := jg.parse_string(raw, .JSON, false, context.temp_allocator)
	if perr != nil do return
	root, rok := v.(json.Object)
	ids, iok := root["top5"].(json.Array)
	if !rok || !iok || loop_json_int(root["version"]) != LOOP_STATE_VERSION do return
	out := make([]string, len(ids), context.temp_allocator)
	for id, i in ids {
		s, sok := id.(json.String)
		if !sok do return
		out[i] = s
	}
	return out, loop_json_int(root["top5_changed_at"]), true
}

@(private = "file")
loop_json_int :: proc(v: json.Value) -> i64 {
	#partial switch x in v {
	case json.Integer: return i64(x)
	case json.Float:   return i64(x)
	}
	return -1
}

@(private = "package")
loop_candidates_test_reset :: proc() {
	sync.lock(&loop_candidates_mu)
	defer sync.unlock(&loop_candidates_mu)
	if loop_list != nil {
		virtual.arena_destroy(&loop_list.arena)
		free(loop_list, runtime.heap_allocator())
		loop_list = nil
	}
	delete(loop_error, runtime.heap_allocator())
	loop_error = ""
	loop_last_gen, loop_has_run = 0, false
	loop_refresh_interval = LOOP_REFRESH_INTERVAL
}
