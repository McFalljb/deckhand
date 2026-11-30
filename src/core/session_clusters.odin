package core

// Deterministic SQL clustering over memory-index.db's session_stats table (Self-Improving Harness v2, Slice 2).
//
// Queries directly observable failure patterns on demand via GROUP BY (harness, project_root, model)
// with zero LLM calls and no intermediate evidence-bundle.json file:
//   - err_streak:       max_err_streak >= 3
//   - identical_retry:  max_identical_call_streak >= 3
//   - interrupts:       interrupts >= 2
//   - repeated_prompts: repeated_prompts >= 2
//
// Command: Session_Clusters (type = "session_clusters", who = .Query, q3 = true — never broadcast).

import "core:crypto/sha2"
import "core:fmt"
import "core:slice"
import "core:strings"
import "core:time"
import sq "../sqlite"

// ---- command ----

Session_Clusters :: struct {
	days:        int `cmd:"omit,nonneg,max=365"`,
	min_support: int `cmd:"omit,nonneg,max=100"`,
}

// ---- constants & types ----

SESSION_CLUSTERS_DEFAULT_DAYS :: 30
SESSION_CLUSTERS_DEFAULT_MIN_SUPPORT :: 2
SESSION_CLUSTERS_MAX_RESULTS :: 50
SESSION_CLUSTERS_SAMPLE_LIMIT :: 5

SESSION_CLUSTER_ERR_STREAK_MIN :: 3
SESSION_CLUSTER_IDENTICAL_RETRY_MIN :: 3
SESSION_CLUSTER_INTERRUPTS_MIN :: 2
SESSION_CLUSTER_REPEATED_PROMPTS_MIN :: 2

Session_Cluster_Sample :: struct {
	title:       string,
	date_ts:     i64,
	source_path: string,
}

Session_Cluster :: struct {
	signature:       string,
	cause:           string, // "err_streak" | "identical_retry" | "interrupts" | "repeated_prompts"
	harness:         string,
	project_root:    string,
	model:           string,
	support_count:   int,
	max_value:       int,
	sample_sessions: [dynamic]Session_Cluster_Sample,
}

@(private = "file")
Session_Cluster_Cause_Spec :: struct {
	cause:     string,
	column:    string,
	threshold: int,
}

@(private = "file")
SESSION_CLUSTER_CAUSES := [4]Session_Cluster_Cause_Spec{
	{cause = "err_streak",       column = "max_err_streak",            threshold = SESSION_CLUSTER_ERR_STREAK_MIN},
	{cause = "identical_retry",  column = "max_identical_call_streak", threshold = SESSION_CLUSTER_IDENTICAL_RETRY_MIN},
	{cause = "interrupts",       column = "interrupts",                threshold = SESSION_CLUSTER_INTERRUPTS_MIN},
	{cause = "repeated_prompts", column = "repeated_prompts",          threshold = SESSION_CLUSTER_REPEATED_PROMPTS_MIN},
}

// Deterministic cluster signature for (cause, harness, project_root, model).
session_cluster_signature :: proc(cause, harness, project_root, model: string, allocator := context.temp_allocator) -> string {
	ctx: sha2.Context_256
	sha2.init_256(&ctx)
	sep := [1]u8{0}
	sha2.update(&ctx, transmute([]u8)cause)
	sha2.update(&ctx, sep[:])
	sha2.update(&ctx, transmute([]u8)harness)
	sha2.update(&ctx, sep[:])
	sha2.update(&ctx, transmute([]u8)project_root)
	sha2.update(&ctx, sep[:])
	sha2.update(&ctx, transmute([]u8)model)
	digest: [32]u8
	sha2.final(&ctx, digest[:])
	hex := "0123456789abcdef"
	buf: [12]u8
	for i in 0 ..< 6 {
		buf[i * 2] = hex[digest[i] >> 4]
		buf[i * 2 + 1] = hex[digest[i] & 0x0f]
	}
	return fmt.aprintf("cl_%s_%s", cause, string(buf[:]), allocator = allocator)
}

// Runs deterministic GROUP BY clustering over session_stats on an open memory-index.db.
@(private = "package")
session_clusters_query :: proc(
	db: ^sq.DB,
	days: int,
	min_support: int,
	project_filter := "",
	now_unix: i64 = 0,
	allocator := context.temp_allocator,
) -> (clusters: [dynamic]Session_Cluster, err: string) {
	clusters = make([dynamic]Session_Cluster, allocator)
	if db == nil do return clusters, "memory index database is unavailable"

	d := days > 0 ? min(days, 365) : SESSION_CLUSTERS_DEFAULT_DAYS
	ms := min_support > 0 ? min(min_support, 100) : SESSION_CLUSTERS_DEFAULT_MIN_SUPPORT
	now := now_unix > 0 ? now_unix : time.time_to_unix(time.now())
	cutoff := now - i64(d) * 86400

	for spec in SESSION_CLUSTER_CAUSES {
		sql_str: string
		if project_filter != "" {
			sql_str = fmt.tprintf(
				"SELECT harness, project_root, model, COUNT(*) AS cnt, MAX(%s) AS max_v " +
				"FROM session_stats " +
				"WHERE date_ts >= ?1 AND %s >= ?2 AND project_root = ?4 " +
				"GROUP BY harness, project_root, model " +
				"HAVING cnt >= ?3 " +
				"ORDER BY cnt DESC, max_v DESC " +
				"LIMIT %d",
				spec.column, spec.column, SESSION_CLUSTERS_MAX_RESULTS,
			)
		} else {
			sql_str = fmt.tprintf(
				"SELECT harness, project_root, model, COUNT(*) AS cnt, MAX(%s) AS max_v " +
				"FROM session_stats " +
				"WHERE date_ts >= ?1 AND %s >= ?2 " +
				"GROUP BY harness, project_root, model " +
				"HAVING cnt >= ?3 " +
				"ORDER BY cnt DESC, max_v DESC " +
				"LIMIT %d",
				spec.column, spec.column, SESSION_CLUSTERS_MAX_RESULTS,
			)
		}

		st, perr := sq.prepare(db, sql_str)
		if perr != "" || st == nil do return clusters, perr
		sq.bind_int64(st, 1, cutoff)
		sq.bind_int64(st, 2, i64(spec.threshold))
		sq.bind_int64(st, 3, i64(ms))
		if project_filter != "" {
			sq.bind_text(st, 4, project_filter)
		}

		for sq.step(st) == sq.ROW {
			harness := strings.clone(sq.column_text(st, 0), allocator)
			proj_root := strings.clone(sq.column_text(st, 1), allocator)
			model := strings.clone(sq.column_text(st, 2), allocator)
			cnt := int(sq.column_int64(st, 3))
			max_v := int(sq.column_int64(st, 4))

			cl := Session_Cluster{
				signature       = session_cluster_signature(spec.cause, harness, proj_root, model, allocator),
				cause           = spec.cause,
				harness         = harness,
				project_root    = proj_root,
				model           = model,
				support_count   = cnt,
				max_value       = max_v,
				sample_sessions = make([dynamic]Session_Cluster_Sample, 0, SESSION_CLUSTERS_SAMPLE_LIMIT, allocator),
			}
			append(&clusters, cl)
		}
		sq.finalize(st)
	}

	// Deterministic ranking across all causes.
	slice.sort_by(clusters[:], proc(a, b: Session_Cluster) -> bool {
		if a.support_count != b.support_count do return a.support_count > b.support_count
		if a.max_value != b.max_value do return a.max_value > b.max_value
		if a.cause != b.cause do return a.cause < b.cause
		if a.harness != b.harness do return a.harness < b.harness
		if a.project_root != b.project_root do return a.project_root < b.project_root
		return a.model < b.model
	})
	if len(clusters) > SESSION_CLUSTERS_MAX_RESULTS {
		resize(&clusters, SESSION_CLUSTERS_MAX_RESULTS)
	}

	// Attach up to SESSION_CLUSTERS_SAMPLE_LIMIT most recent sample sessions per cluster.
	for &cl in clusters {
		col := ""
		thresh := 0
		for spec in SESSION_CLUSTER_CAUSES {
			if spec.cause == cl.cause {
				col = spec.column
				thresh = spec.threshold
				break
			}
		}
		if col == "" do continue

		sample_sql := fmt.tprintf(
			"SELECT title, date_ts, source_path " +
			"FROM session_stats " +
			"WHERE date_ts >= ?1 AND %s >= ?2 AND harness = ?3 AND project_root = ?4 AND model = ?5 " +
			"ORDER BY date_ts DESC " +
			"LIMIT %d",
			col, SESSION_CLUSTERS_SAMPLE_LIMIT,
		)
		sst, sperr := sq.prepare(db, sample_sql)
		if sperr != "" || sst == nil do continue
		sq.bind_int64(sst, 1, cutoff)
		sq.bind_int64(sst, 2, i64(thresh))
		sq.bind_text(sst, 3, cl.harness)
		sq.bind_text(sst, 4, cl.project_root)
		sq.bind_text(sst, 5, cl.model)
		for sq.step(sst) == sq.ROW {
			append(&cl.sample_sessions, Session_Cluster_Sample{
				title       = strings.clone(sq.column_text(sst, 0), allocator),
				date_ts     = sq.column_int64(sst, 1),
				source_path = strings.clone(sq.column_text(sst, 2), allocator),
			})
		}
		sq.finalize(sst)
	}

	return clusters, ""
}

// ---- command handler ----

session_clusters_apply :: proc(c: Session_Clusters, caller: Caller) -> (Result, bool) {
	days := c.days > 0 ? min(c.days, 365) : SESSION_CLUSTERS_DEFAULT_DAYS
	min_support := c.min_support > 0 ? min(c.min_support, 100) : SESSION_CLUSTERS_DEFAULT_MIN_SUPPORT

	project_filter := ""
	if s, is_proj := memory_caller_project_session(caller); is_proj {
		if s == nil do return fail("project session unavailable"), false
		project_filter = scope_canonical_project(s.cwd, context.temp_allocator)
	}

	db_path := memory_db_path(context.temp_allocator)
	db, oerr := memory_open_db(db_path)
	if oerr != "" do return fail(oerr), false
	defer sq.close(db)

	clusters, qerr := session_clusters_query(db, days, min_support, project_filter, 0, context.temp_allocator)
	if qerr != "" do return fail(qerr), false

	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"days":%d,"min_support":%d,"clusters":[`, days, min_support)
	for cl, i in clusters {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"signature":`); json_quote(&b, cl.signature)
		strings.write_string(&b, `,"cause":`); json_quote(&b, cl.cause)
		strings.write_string(&b, `,"harness":`); json_quote(&b, cl.harness)
		strings.write_string(&b, `,"project_root":`); json_quote(&b, cl.project_root)
		strings.write_string(&b, `,"model":`); json_quote(&b, cl.model)
		fmt.sbprintf(&b, `,"support_count":%d,"max_value":%d,"sample_sessions":[`, cl.support_count, cl.max_value)
		for ss, j in cl.sample_sessions {
			if j > 0 do strings.write_byte(&b, ',')
			strings.write_string(&b, `{"title":`); json_quote(&b, ss.title)
			fmt.sbprintf(&b, `,"date_ts":%d,"source_path":`, ss.date_ts)
			json_quote(&b, ss.source_path)
			strings.write_byte(&b, '}')
		}
		strings.write_string(&b, `]}`)
	}
	strings.write_string(&b, `]}`)
	return {ok = true, data = strings.to_string(b)}, false
}
