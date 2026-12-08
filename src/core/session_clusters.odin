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
// Security & privacy invariants:
// - Enforces memory_resolve_search_scope account + project isolation (matching memory_search).
// - Never emits raw transcript filesystem paths on the wire (opaque hash-based session_id only).
// - Command: Session_Clusters (type = "session_clusters", who = .Query, q3 = true — never broadcast).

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
	title:      string,
	date_ts:    i64,
	session_id: string, // opaque hash of source_path; never raw filesystem path
	agent_role: string, // subagent role when sample is a subagent run; "" for parent sessions
}

Session_Cluster :: struct {
	signature:       string,
	cause:           string, // "err_streak" | "identical_retry" | "interrupts" | "repeated_prompts"
	harness:         string,
	project_root:    string,
	model:           string,
	agent_role:      string, // "" for parent sessions, normalized role (e.g. "deckhand.worker") for subagents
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

// Opaque hash-based session identifier for sample_sessions (delegates to shared memory_session_id).
@(private = "package")
session_cluster_opaque_id :: proc(source_path: string, allocator := context.temp_allocator) -> string {
	return memory_session_id(source_path, allocator)
}

// Deterministic cluster signature for (cause, harness, project_root, model[, agent_role]).
session_cluster_signature :: proc(cause, harness, project_root, model: string, allocator := context.temp_allocator, agent_role := "") -> string {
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
	if agent_role != "" {
		sha2.update(&ctx, sep[:])
		sha2.update(&ctx, transmute([]u8)agent_role)
	}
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

// Builds the WHERE clause fragment enforcing Memory_Scope (account_id + optional project_root).
// Parameter indices start at base_param:
//   base_param+0: allow_pi (0 or 1)
//   base_param+1: claude_account
//   base_param+2: codex_account
//   base_param+3: project_filter (only bound when project_filter != "")
@(private = "file")
session_clusters_scope_where :: proc(sc: Memory_Scope, project_filter: string, base_param: int) -> string {
	b := strings.builder_make(context.temp_allocator)
	if !sc.all_accounts {
		fmt.sbprintf(
			&b,
			" AND ((harness = 'pi' AND account_id = '' AND ?%d = 1) OR (harness = 'claude' AND account_id = ?%d) OR (harness = 'codex' AND account_id = ?%d))",
			base_param, base_param + 1, base_param + 2,
		)
	}
	if project_filter != "" {
		fmt.sbprintf(&b, " AND project_root = ?%d", base_param + 3)
	}
	return strings.to_string(b)
}

@(private = "file")
session_clusters_bind_scope :: proc(st: ^sq.Stmt, sc: Memory_Scope, project_filter: string, base_param: int) {
	if !sc.all_accounts {
		sq.bind_int64(st, i32(base_param), sc.allow_pi ? 1 : 0)
		sq.bind_text(st, base_param + 1, sc.claude_account)
		sq.bind_text(st, base_param + 2, sc.codex_account)
	}
	if project_filter != "" {
		sq.bind_text(st, base_param + 3, project_filter)
	}
}

// Runs deterministic GROUP BY clustering over session_stats on an open memory-index.db.
@(private = "package")
session_clusters_query :: proc(
	db: ^sq.DB,
	days: int,
	min_support: int,
	sc: Memory_Scope,
	now_unix: i64 = 0,
	allocator := context.temp_allocator,
) -> (clusters: [dynamic]Session_Cluster, err: string) {
	clusters = make([dynamic]Session_Cluster, allocator)
	if db == nil do return clusters, "memory index database is unavailable"

	d := days > 0 ? min(days, 365) : SESSION_CLUSTERS_DEFAULT_DAYS
	ms := min_support > 0 ? min(min_support, 100) : SESSION_CLUSTERS_DEFAULT_MIN_SUPPORT
	now := now_unix > 0 ? now_unix : time.time_to_unix(time.now())
	cutoff := now - i64(d) * 86400

	project_filter := ""
	if sc.project_path != "" {
		project_filter = scope_canonical_repo_root(sc.project_path, context.temp_allocator)
	}
	scope_clause := session_clusters_scope_where(sc, project_filter, 4)

	for spec in SESSION_CLUSTER_CAUSES {
		sql_str := fmt.tprintf(
			"SELECT harness, project_root, model, " +
			"CASE WHEN is_subagent = 1 THEN COALESCE(NULLIF(agent_role, ''), 'subagent') ELSE '' END AS eff_role, " +
			"COUNT(*) AS cnt, MAX(%s) AS max_v " +
			"FROM session_stats " +
			"WHERE date_ts >= ?1 AND %s >= ?2%s " +
			"GROUP BY harness, project_root, model, eff_role " +
			"HAVING cnt >= ?3 " +
			"ORDER BY cnt DESC, max_v DESC " +
			"LIMIT %d",
			spec.column, spec.column, scope_clause, SESSION_CLUSTERS_MAX_RESULTS,
		)

		st, perr := sq.prepare(db, sql_str)
		if perr != "" || st == nil do return clusters, perr
		sq.bind_int64(st, 1, cutoff)
		sq.bind_int64(st, 2, i64(spec.threshold))
		sq.bind_int64(st, 3, i64(ms))
		session_clusters_bind_scope(st, sc, project_filter, 4)

		for sq.step(st) == sq.ROW {
			harness := strings.clone(sq.column_text(st, 0), allocator)
			proj_root := strings.clone(sq.column_text(st, 1), allocator)
			model := strings.clone(sq.column_text(st, 2), allocator)
			agent_role := strings.clone(sq.column_text(st, 3), allocator)
			cnt := int(sq.column_int64(st, 4))
			max_v := int(sq.column_int64(st, 5))

			cl := Session_Cluster{
				signature       = session_cluster_signature(spec.cause, harness, proj_root, model, allocator, agent_role),
				cause           = spec.cause,
				harness         = harness,
				project_root    = proj_root,
				model           = model,
				agent_role      = agent_role,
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
		if a.model != b.model do return a.model < b.model
		return a.agent_role < b.agent_role
	})
	if len(clusters) > SESSION_CLUSTERS_MAX_RESULTS {
		resize(&clusters, SESSION_CLUSTERS_MAX_RESULTS)
	}

	// Attach up to SESSION_CLUSTERS_SAMPLE_LIMIT most recent sample sessions per cluster
	// in a SINGLE window-function query (eliminating the N+1 sample loop; opaque session_id
	// hashes only — never raw transcript paths).
	if len(clusters) > 0 {
		cluster_idx := make(map[string]int, len(clusters), context.temp_allocator)
		needed_causes: [4]bool
		for cl, i in clusters {
			key := fmt.tprintf("%s\x00%s\x00%s\x00%s\x00%s", cl.cause, cl.harness, cl.project_root, cl.model, cl.agent_role)
			cluster_idx[key] = i
			for spec, si in SESSION_CLUSTER_CAUSES {
				if spec.cause == cl.cause {
					needed_causes[si] = true
					break
				}
			}
		}

		sample_scope_clause := session_clusters_scope_where(sc, project_filter, 2)
		sb := strings.builder_make(context.temp_allocator)
		strings.write_string(&sb, "WITH ranked AS (")
		branch_n := 0
		for spec, si in SESSION_CLUSTER_CAUSES {
			if !needed_causes[si] do continue
			if branch_n > 0 do strings.write_string(&sb, " UNION ALL ")
			fmt.sbprintf(
				&sb,
				"SELECT '%s' AS cause, harness, project_root, model, "+
				"CASE WHEN is_subagent = 1 THEN COALESCE(NULLIF(agent_role, ''), 'subagent') ELSE '' END AS agent_role, "+
				"title, date_ts, source_path, "+
				"ROW_NUMBER() OVER (PARTITION BY harness, project_root, model, "+
				"CASE WHEN is_subagent = 1 THEN COALESCE(NULLIF(agent_role, ''), 'subagent') ELSE '' END "+
				"ORDER BY date_ts DESC) AS rn "+
				"FROM session_stats "+
				"WHERE date_ts >= ?1 AND %s >= %d%s",
				spec.cause, spec.column, spec.threshold, sample_scope_clause,
			)
			branch_n += 1
		}
		fmt.sbprintf(
			&sb,
			") SELECT cause, harness, project_root, model, agent_role, title, date_ts, source_path "+
			"FROM ranked WHERE rn <= %d ORDER BY cause, harness, project_root, model, agent_role, rn ASC",
			SESSION_CLUSTERS_SAMPLE_LIMIT,
		)

		if branch_n > 0 {
			sst, sperr := sq.prepare(db, strings.to_string(sb))
			if sperr == "" && sst != nil {
				defer sq.finalize(sst)
				sq.bind_int64(sst, 1, cutoff)
				session_clusters_bind_scope(sst, sc, project_filter, 2)
				for sq.step(sst) == sq.ROW {
					ar := sq.column_text(sst, 4)
					key := fmt.tprintf(
						"%s\x00%s\x00%s\x00%s\x00%s",
						sq.column_text(sst, 0),
						sq.column_text(sst, 1),
						sq.column_text(sst, 2),
						sq.column_text(sst, 3),
						ar,
					)
					if idx, ok := cluster_idx[key]; ok {
						if len(clusters[idx].sample_sessions) < SESSION_CLUSTERS_SAMPLE_LIMIT {
							append(&clusters[idx].sample_sessions, Session_Cluster_Sample{
								title      = strings.clone(sq.column_text(sst, 5), allocator),
								date_ts    = sq.column_int64(sst, 6),
								session_id = memory_session_id(sq.column_text(sst, 7), allocator),
								agent_role = strings.clone(ar, allocator),
							})
						}
					}
				}
			}
		}
	}

	return clusters, ""
}

// ---- command handler ----

session_clusters_apply :: proc(c: Session_Clusters, caller: Caller) -> (Result, bool) {
	days := c.days > 0 ? min(c.days, 365) : SESSION_CLUSTERS_DEFAULT_DAYS
	min_support := c.min_support > 0 ? min(c.min_support, 100) : SESSION_CLUSTERS_DEFAULT_MIN_SUPPORT

	sc, serr := memory_resolve_search_scope(caller, Memory_Search{})
	if serr != "" do return fail(serr), false

	db_path := memory_db_path(context.temp_allocator)
	db, oerr := memory_query_db_get(db_path)
	if oerr != "" do return fail(oerr), false

	clusters, qerr := session_clusters_query(db, days, min_support, sc, 0, context.temp_allocator)
	if qerr != "" && memory_query_db_invalidate_on_err(db) {
		if db2, e2 := memory_query_db_get(db_path); e2 == "" {
			db = db2
			clusters, qerr = session_clusters_query(db, days, min_support, sc, 0, context.temp_allocator)
		}
	}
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
		if cl.agent_role != "" {
			strings.write_string(&b, `,"agent_role":`); json_quote(&b, cl.agent_role)
		}
		fmt.sbprintf(&b, `,"support_count":%d,"max_value":%d,"sample_sessions":[`, cl.support_count, cl.max_value)
		for ss, j in cl.sample_sessions {
			if j > 0 do strings.write_byte(&b, ',')
			strings.write_string(&b, `{"title":`); json_quote(&b, ss.title)
			fmt.sbprintf(&b, `,"date_ts":%d,"session_id":`, ss.date_ts)
			json_quote(&b, ss.session_id)
			if ss.agent_role != "" {
				strings.write_string(&b, `,"agent_role":`); json_quote(&b, ss.agent_role)
			}
			strings.write_byte(&b, '}')
		}
		strings.write_string(&b, `]}`)
	}
	strings.write_string(&b, `]}`)
	return {ok = true, data = strings.to_string(b)}, false
}
