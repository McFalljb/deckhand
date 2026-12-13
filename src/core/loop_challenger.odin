package core

// Preregistered offline comparator only (scripts/loop-eval/replay.py: challenger).
// No error signatures, transcript text, answer keys, session cost estimates or live ranks.
// One group per friction class, with controls from the union of its observed operation
// strata (tool fallback in a separate namespace). One episode per root/local day, even
// across children and retries. Require 3 episodes, 2 roots and 2 days. Order by episodes,
// then measured supporting duration, then closed class name. Duration is not waste.

import "core:fmt"
import "core:slice"
import "core:strings"
import sq "../sqlite"

@(private = "file")
Challenger_Stratum :: struct {op, tool: i64}

@(private = "file")
Challenger_Group :: struct {
	keys:     map[Challenger_Stratum]bool,
	episodes: map[struct {root: string, day: i64}]bool,
	roots:    map[string]bool,
	days:     map[i64]bool,
	calls, missing: int,
	duration: i64,
}

// Mutually exclusive: an explicit typed cause takes precedence. A structural
// observation needs no inferred outcome (V1 generic errors have none). Only an
// explicit, non-friction success can be clean, including an intentional watch.
@(private = "package")
challenger_class :: proc(f: Tool_Call_Facts) -> string {
	if f.provenance != .Trusted_Tool_Event && f.provenance != .Guard_Event && f.provenance != .Validator_Event do return ""
	if f.coverage == .Missing_Result do return ""
	#partial switch f.outcome {
	case .User_Cancel, .Dev_Failure: return ""
	case .Policy_Denial:            return "policy_denial"
	case .Validation_Refusal:       return "validation_refusal"
	case .Runtime_Failure:          return "runtime_failure"
	}
	#partial switch f.mechanism {
	case .Batch_Write_Read:         return "batch_write_read"
	case .Repeated_Foreground_Poll: return "repeated_foreground_poll"
	}
	return f.outcome == .Success ? "clean" : ""
}

loop_challenger_json :: proc(db: ^sq.DB, cutoff_ms, tz_off_ms: i64, scope: Maybe(Memory_Scope) = nil) -> (out, err: string) {
	if err = sq.exec(db, "BEGIN DEFERRED"); err != "" do return
	defer sq.rollback(db)
	context.allocator = context.temp_allocator
	cols, cerr := sq.prepare(db, "SELECT count(*) FROM pragma_table_info('tool_calls') WHERE name IN ('fact_ver', 'fact_bits')")
	if cerr != "" do return "", cerr
	defer sq.finalize(cols)
	if sq.step(cols) != sq.ROW do return "", strings.clone(string(sq.errmsg(db)), context.temp_allocator)
	missing := sq.column_int64(cols, 0) != 2

	// Shadow sources in both the scan and the bridge predicate: an out-of-scope
	// pi twin must not suppress an in-scope Claude call.
	binds := make([dynamic]string)
	append(&binds, "", "")
	sb := strings.builder_make(context.temp_allocator)
	if sc, scoped := scope.?; scoped do memory_append_sources_scope_where(&sb, &binds, sc)
	prefix := fmt.tprintf("WITH sources AS (SELECT s.* FROM main.sources s WHERE 1%s) ", strings.to_string(sb))
	prepare := proc(db: ^sq.DB, sql: string, cutoff: i64, binds: []string) -> (^sq.Stmt, string) {
		st, err := sq.prepare(db, sql)
		if err != "" do return nil, err
		sq.bind_int64(st, 1, cutoff - LOOP_WINDOW_DAYS * LOOP_DAY_MS)
		sq.bind_int64(st, 2, cutoff)
		for b, i in binds[2:] do sq.bind_text(st, i + 3, b)
		return st, ""
	}
	from := `FROM tool_calls tc JOIN sources s ON s.source_id = tc.source_id
		WHERE tc.ts_ms >= ?1 AND tc.ts_ms < ?2 AND ` + TOOL_CALLS_DEDUP_PREDICATE_SQL
	// Count history only if the scoped, deduplicated window is knowable. Older
	// schemas may predate even the source join; never substitute an unscoped count.
	if missing {
		count := `"unknown"`
		st, err := prepare(db, fmt.tprintf("%sSELECT COUNT(*) %s", prefix, from), cutoff_ms, binds[:])
		if err == "" {
			defer sq.finalize(st)
			if sq.step(st) != sq.ROW do return "", strings.clone(string(sq.errmsg(db)), context.temp_allocator)
			count = fmt.tprintf("%d", sq.column_int64(st, 0))
		} else if !strings.contains(err, "no such column:") && !strings.contains(err, "no such table:") {
			return "", err
		}
		return fmt.tprintf(`{{"evidence_status":"unknown","missing_fact_schema":true,"unknown_or_untrusted":%s,"ranked":[],"blind_packets":[]}}`, count), ""
	}
	// Include stats-only transcripts. Check orphans against the full source
	// table: valid out-of-scope calls do not make this scope incomplete.
	coverage_sql := fmt.tprintf(`%sSELECT EXISTS (SELECT 1 FROM sources s WHERE s.kind = 'transcript'
		AND (s.harness NOT IN ('pi','claude') OR s.tool_calls_ver < %d) AND (
		EXISTS (SELECT 1 FROM tool_calls t WHERE t.source_id = s.source_id AND t.ts_ms >= ?1 AND t.ts_ms < ?2)
		OR EXISTS (SELECT 1 FROM session_stats st WHERE st.source_path = s.path
		AND st.date_ts * 1000 >= ?1 AND st.date_ts * 1000 < ?2)))
		OR EXISTS (SELECT 1 FROM tool_calls tc WHERE tc.ts_ms >= ?1 AND tc.ts_ms < ?2
		AND NOT EXISTS (SELECT 1 FROM main.sources ms WHERE ms.source_id = tc.source_id))`, prefix, TOOL_CALLS_SCHEMA_VER)
	cov, coverr := prepare(db, coverage_sql, cutoff_ms, binds[:])
	if coverr != "" do return "", coverr
	defer sq.finalize(cov)
	if sq.step(cov) != sq.ROW do return "", strings.clone(string(sq.errmsg(db)), context.temp_allocator)
	incomplete := sq.column_int64(cov, 0) != 0
	sql := fmt.tprintf(`%sSELECT tc.fact_ver, tc.fact_bits, tc.op_id, tc.tool_id,
		CASE WHEN s.parent_session_id != '' THEN s.parent_session_id ELSE s.session_id END,
		tc.ts_ms, tc.dur_reliable, tc.duration_ms %s`, prefix, from)
	st, perr := prepare(db, sql, cutoff_ms, binds[:])
	if perr != "" do return "", perr
	defer sq.finalize(st)
	groups := make(map[string]^Challenger_Group)
	strata := make(map[Challenger_Stratum]struct {unknown, clean: int})
	op_tools := make(map[i64]map[i64]bool)
	total, unknown := 0, 0
	partial := incomplete
	rc: i32
	for rc = sq.step(st); rc == sq.ROW; rc = sq.step(st) {
		total += 1
		key := Challenger_Stratum{op = sq.column_int64(st, 2)}
		tool := sq.column_int64(st, 3)
		if key.op == 0 do key.tool = tool
		if key.op > 0 && tool != 0 {
			tools := op_tools[key.op]
			tools[tool] = true
			op_tools[key.op] = tools
		}
		root := sq.column_text(st, 4)
		f: Tool_Call_Facts
		name := ""
		if key != {} && root != "" && sq.column_type(st, 0) == sq.INTEGER && sq.column_type(st, 1) == sq.INTEGER &&
		   sq.column_int64(st, 0) == TOOL_CALL_FACT_VER {
			ok: bool
			f, ok = tool_call_facts_unpack(TOOL_CALL_FACT_VER, sq.column_int64(st, 1))
			if ok do name = challenger_class(f)
		}
		if name == "" || name == "clean" {
			counts := strata[key]
			if name == "" {
				unknown += 1
				counts.unknown += 1
			} else {
				counts.clean += 1
			}
			strata[key] = counts
			continue
		}
		g := groups[name]
		if g == nil {
			g = new(Challenger_Group)
			groups[name] = g
		}
		local := sq.column_int64(st, 5) + tz_off_ms
		day := (local - local %% LOOP_DAY_MS) / LOOP_DAY_MS
		g.keys[key], g.roots[root], g.days[day] = true, true, true
		g.episodes[{root, day}] = true
		g.calls += 1
		measured := f.coverage == .Complete && sq.column_int64(st, 6) == 1 && sq.column_type(st, 7) == sq.INTEGER
		duration := sq.column_int64(st, 7)
		if measured && duration >= 0 && duration <= TOOL_CALL_MAX_RELIABLE_DURATION_MS {
			g.duration += duration
		} else {
			g.missing += 1
			partial = true
		}
	}
	if rc != sq.DONE do return "", strings.clone(string(sq.errmsg(db)), context.temp_allocator)

	Packet :: struct {name, raw: string, episodes: int, duration: i64}
	packets := make([dynamic]Packet)
	for name, g in groups {
		assert(len(g.roots) <= len(g.episodes) && len(g.days) <= len(g.episodes))
		assert(len(g.episodes) <= g.calls && g.missing <= g.calls)
		if len(g.episodes) < 3 || len(g.roots) < 2 || len(g.days) < 2 do continue
		// Missing-op unknowns on any tool sharing an operation (even via a
		// clean control) can taint coverage. Count each fallback only once.
		unseen, clean := strata[{}].unknown, 0
		tools := make(map[i64]bool)
		for key in g.keys {
			unseen += strata[key].unknown
			clean += strata[key].clean
			if shared, ok := op_tools[key.op]; ok {
				for tool in shared do tools[tool] = true
			}
		}
		for tool in tools {
			fallback := Challenger_Stratum{tool = tool}
			if !g.keys[fallback] do unseen += strata[fallback].unknown
		}
		counts_known := !incomplete && unseen == 0
		raw := fmt.tprintf(`{{"mechanism":"%s","supporting_calls":%d,"supporting_episodes":%d,"distinct_roots":%d,"distinct_days":%d,"counterexamples":%s,"unknown_observations":%d,"reliable_duration_ms":%d,"missing_timing":%d,"evidence_status":"%s","avoidability":"unknown"}}`,
			name, g.calls, len(g.episodes), len(g.roots), len(g.days), counts_known ? fmt.tprintf("%d", clean) : `"unknown"`,
			unseen, g.duration, g.missing, counts_known && g.missing == 0 ? "observed" : "partial")
		append(&packets, Packet{name, raw, len(g.episodes), g.duration})
	}
	slice.sort_by(packets[:], proc(a, b: Packet) -> bool {
		if a.episodes != b.episodes do return a.episodes > b.episodes
		if a.duration != b.duration do return a.duration > b.duration
		return a.name < b.name
	})
	encoded := make([]string, len(packets))
	for p, i in packets do encoded[i] = p.raw
	ranked := strings.join(encoded, ",", context.temp_allocator)
	slice.sort(encoded)
	status := total == unknown ? "unknown" : (partial || unknown > 0 ? "partial" : "observed")
	return fmt.tprintf(`{{"evidence_status":"%s","missing_fact_schema":false,"unknown_or_untrusted":%d,"ranked":[%s],"blind_packets":[%s]}}`,
		status, unknown, ranked, strings.join(encoded, ",", context.temp_allocator)), ""
}
