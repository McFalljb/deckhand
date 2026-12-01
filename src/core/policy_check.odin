package core

// SQL "Check Against Past Sessions" & Deterministic Cluster -> Policy Proposals
// (Self-Improving Harness v2, Slices 3 & 4).
//
// Zero-LLM historical trigger-fit check over memory-index.db's `session_stats` table:
// - `policy_check_past_sessions`: instant parameterized SQL for `harness = 'pi'`, matching
//   canonical `project_root` and `scope_model_matches`, with minimum sample floor (>= 20).
// - `policy_suggest_from_clusters`: deterministic GROUP BY over `session_stats` for `pi`
//   `err_streak` and `identical_retry` clusters (support >= 2 in last 30d), checking
//   `rejection_is_blocked` (fail closed) and existing enabled policy coverage, attaching the
//   past-session check, and ALWAYS staging into `pending-proposals.json` (never auto-applied,
//   even in Safety Dial Free mode).

import "core:fmt"
import "core:strings"
import "core:time"
import sq "../sqlite"

// ---- commands ----

Policy_Check :: struct {
	kind:           string,
	threshold:      int    `cmd:"omit,nonneg,max=100"`,
	scope_projects: string `cmd:"omit,red=bytes"`,
	scope_models:   string `cmd:"omit"`,
	days:           int    `cmd:"omit,nonneg,max=365"`,
}

Policy_Suggest :: struct {
	days:        int `cmd:"omit,nonneg,max=365"`,
	min_support: int `cmd:"omit,nonneg,max=100"`,
}

// ---- constants & types ----

POLICY_CHECK_DEFAULT_DAYS :: 30
POLICY_CHECK_MIN_SESSIONS :: 20
POLICY_SUGGEST_MAX_PER_RUN :: 20

Policy_Check_Result :: struct {
	total_sessions: int,
	would_fire:     int,
	clean_sessions: int,
	enough_data:    bool,
	summary_text:   string,
}

Policy_Suggest_Report :: struct {
	checked_clusters: int,
	staged:           int,
	already_pending:  int,
	skipped_rejected: int,
	skipped_covered:  int,
}

// ---- deterministic policy signature ----

proposal_policy_signature :: proc(policy_kind, scope_key: string, allocator := context.temp_allocator) -> string {
	k := strings.to_lower(strings.trim_space(policy_kind), context.temp_allocator)
	h := proposal_hash_hex16({"policy", k, scope_key}, context.temp_allocator)
	return fmt.aprintf("pol_%s", h, allocator = allocator)
}

// ---- SQL "Check Against Past Sessions" ----

@(private = "package")
policy_check_past_sessions_db :: proc(
	db: ^sq.DB,
	kind: string,
	raw_threshold: int,
	scope_projects: string,
	scope_models: string,
	days: int = POLICY_CHECK_DEFAULT_DAYS,
	account_id: string = "",
	now_unix: i64 = 0,
	allocator := context.temp_allocator,
) -> (res: Policy_Check_Result, err: string) {
	if db == nil do return {}, "memory index database is unavailable"
	k := strings.trim_space(kind)
	thresh, terr := policy_validate_threshold(k, raw_threshold)
	if terr != "" do return {}, terr

	sc, serr := scope_parse_csv_fields(scope_projects, "pi", scope_models, context.temp_allocator)
	if serr != "" || sc.invalid {
		return {}, serr != "" ? serr : "invalid policy scope"
	}

	d := days > 0 ? min(days, 365) : POLICY_CHECK_DEFAULT_DAYS
	now := now_unix > 0 ? now_unix : time.time_to_unix(time.now())
	cutoff := now - i64(d) * 86400

	// Pre-canonicalize scope_projects ONCE before iterating rows so we perform ZERO
	// realpath/lstat syscalls per SQL row (session_stats.project_root is already canonical).
	canon_projects := make([]string, len(sc.projects), context.temp_allocator)
	for p, i in sc.projects {
		cp := scope_canonical_project(p, context.temp_allocator)
		if cp != "/" do cp = strings.trim_right(cp, "/")
		canon_projects[i] = cp
	}

	col := k == POLICY_KIND_ERROR_STREAK ? "max_err_streak" : "max_identical_call_streak"
	sql_str := fmt.tprintf(
		"SELECT project_root, model, COUNT(*), SUM(CASE WHEN %s >= ?3 THEN 1 ELSE 0 END) " +
		"FROM session_stats " +
		"WHERE harness = 'pi' AND account_id = ?1 AND date_ts >= ?2 " +
		"GROUP BY project_root, model",
		col,
	)

	st, perr := sq.prepare(db, sql_str)
	if perr != "" || st == nil do return {}, perr != "" ? perr : "failed to query session_stats"
	defer sq.finalize(st)

	sq.bind_text(st, 1, strings.trim_space(account_id))
	sq.bind_int64(st, 2, cutoff)
	sq.bind_int64(st, 3, i64(thresh))

	for sq.step(st) == sq.ROW {
		row_proj := strings.trim_space(sq.column_text(st, 0))
		if row_proj != "/" do row_proj = strings.trim_right(row_proj, "/")
		row_model := sq.column_text(st, 1)
		grp_total := int(sq.column_int64(st, 2))
		grp_fire := int(sq.column_int64(st, 3))

		if len(canon_projects) > 0 {
			if row_proj == "" do continue
			proj_matched := false
			for cp in canon_projects {
				if cp != "" && (row_proj == cp || (cp != "/" && len(row_proj) > len(cp) && strings.has_prefix(row_proj, cp) && row_proj[len(cp)] == '/')) {
					proj_matched = true
					break
				}
			}
			if !proj_matched do continue
		}

		if len(sc.models) > 0 {
			if strings.trim_space(row_model) == "" do continue
			model_matched := false
			for m in sc.models {
				if scope_model_matches(m, row_model) {
					model_matched = true
					break
				}
			}
			if !model_matched do continue
		}

		res.total_sessions += grp_total
		res.would_fire += grp_fire
	}
	res.clean_sessions = res.total_sessions - res.would_fire
	res.enough_data = res.total_sessions >= POLICY_CHECK_MIN_SESSIONS

	streak_noun := k == POLICY_KIND_ERROR_STREAK ? "failing tool calls" : "identical tool calls"
	if res.enough_data {
		res.summary_text = fmt.aprintf(
			"Found %d of %d recent matching pi sessions with %d+ consecutive %s.",
			res.would_fire, res.total_sessions, thresh, streak_noun,
			allocator = allocator,
		)
	} else {
		res.summary_text = fmt.aprintf(
			"Not enough recent matching pi sessions to check yet (only %d in the last %d days).",
			res.total_sessions, d,
			allocator = allocator,
		)
	}
	return res, ""
}

policy_check_past_sessions :: proc(
	kind: string,
	threshold: int,
	scope_projects: string,
	scope_models: string,
	days: int = POLICY_CHECK_DEFAULT_DAYS,
	account_id: string = "",
	now_unix: i64 = 0,
	allocator := context.temp_allocator,
) -> (res: Policy_Check_Result, err: string) {
	db_path := memory_db_path(context.temp_allocator)
	db, oerr := memory_query_db_get(db_path)
	if oerr != "" do return {}, oerr
	res, err = policy_check_past_sessions_db(db, kind, threshold, scope_projects, scope_models, days, account_id, now_unix, allocator)
	if err != "" && memory_query_db_invalidate_on_err(db) {
		if db2, e2 := memory_query_db_get(db_path); e2 == "" {
			res, err = policy_check_past_sessions_db(db2, kind, threshold, scope_projects, scope_models, days, account_id, now_unix, allocator)
		}
	}
	return res, err
}

// ---- deterministic cluster -> policy proposal staging (ZERO LLM) ----

@(private = "file")
Policy_Suggest_Spec :: struct {
	policy_kind: string,
	column:      string,
	min_streak:  int,
	max_bound:   int,
	title:       string,
	desc_verb:   string,
}

@(private = "file")
POLICY_SUGGEST_SPECS := [2]Policy_Suggest_Spec{
	{
		policy_kind = POLICY_KIND_ERROR_STREAK,
		column      = "max_err_streak",
		min_streak  = SESSION_CLUSTER_ERR_STREAK_MIN,
		max_bound   = POLICY_ERR_STREAK_MAX,
		title       = "Break failing tool-call streaks",
		desc_verb   = "consecutive failing tool calls",
	},
	{
		policy_kind = POLICY_KIND_EXACT_RETRY,
		column      = "max_identical_call_streak",
		min_streak  = SESSION_CLUSTER_IDENTICAL_RETRY_MIN,
		max_bound   = POLICY_EXACT_RETRY_MAX,
		title       = "Break identical retry loops",
		desc_verb   = "identical tool calls in a row",
	},
}

// Queries `session_stats` for recurring pi `err_streak` / `identical_retry` clusters and
// deterministically stages `kind = "policy"` proposals into `pending-proposals.json`.
// NEVER auto-applies policies (even in Safety Dial Free mode).
@(private = "package")
policy_suggest_from_clusters_db :: proc(
	db: ^sq.DB,
	days: int = POLICY_CHECK_DEFAULT_DAYS,
	min_support: int = SESSION_CLUSTERS_DEFAULT_MIN_SUPPORT,
	now_unix: i64 = 0,
) -> (rep: Policy_Suggest_Report, err: string) {
	if db == nil do return {}, "memory index database is unavailable"

	d := days > 0 ? min(days, 365) : POLICY_CHECK_DEFAULT_DAYS
	ms := min_support > 0 ? min(min_support, 100) : SESSION_CLUSTERS_DEFAULT_MIN_SUPPORT
	now := now_unix > 0 ? now_unix : time.time_to_unix(time.now())
	cutoff := now - i64(d) * 86400

	for spec in POLICY_SUGGEST_SPECS {
		sql_str := fmt.tprintf(
			"SELECT project_root, model, COUNT(*) AS cnt, MIN(%s) AS min_v, MAX(%s) AS max_v " +
			"FROM session_stats " +
			"WHERE harness = 'pi' AND account_id = '' AND project_root != '' AND date_ts >= ?1 AND %s >= ?2 " +
			"GROUP BY project_root, model " +
			"HAVING cnt >= ?3 " +
			"ORDER BY cnt DESC, max_v DESC " +
			"LIMIT %d",
			spec.column, spec.column, spec.column, POLICY_SUGGEST_MAX_PER_RUN,
		)

		st, perr := sq.prepare(db, sql_str)
		if perr != "" || st == nil do return rep, perr != "" ? perr : "failed to query session_stats"

		sq.bind_int64(st, 1, cutoff)
		sq.bind_int64(st, 2, i64(spec.min_streak))
		sq.bind_int64(st, 3, i64(ms))

		Cluster_Row :: struct {
			project_root: string,
			model:        string,
			cnt:          int,
			min_v:        int,
			max_v:        int,
		}
		rows := make([dynamic]Cluster_Row, context.temp_allocator)
		for sq.step(st) == sq.ROW {
			append(&rows, Cluster_Row{
				project_root = strings.clone(sq.column_text(st, 0), context.temp_allocator),
				model        = strings.clone(sq.column_text(st, 1), context.temp_allocator),
				cnt          = int(sq.column_int64(st, 2)),
				min_v        = int(sq.column_int64(st, 3)),
				max_v        = int(sq.column_int64(st, 4)),
			})
		}
		sq.finalize(st)

		for row in rows {
			if strings.trim_space(row.project_root) == "" do continue
			rep.checked_clusters += 1

			scope_projects := scope_canonical_project(row.project_root, context.temp_allocator)
			if scope_projects == "" do continue
			scope_models := row.model != "" ? scope_normalize_model(row.model, context.temp_allocator) : ""
			scope_key := proposal_scope_key(scope_projects, "pi", scope_models, context.temp_allocator)
			sig := proposal_policy_signature(spec.policy_kind, scope_key, context.temp_allocator)

			// Code-enforced rejection check (fail closed on error).
			blocked, rerr := rejection_is_blocked(sig, "policy", scope_key)
			if rerr != "" || blocked {
				rep.skipped_rejected += 1
				continue
			}

			// Skip if ANY existing policy (enabled OR disabled) matches this id or covers (kind, scope)
			// so disabling or tuning a policy never re-suggests and overwrites user edits.
			if runtime_policy_covers_scope(spec.policy_kind, scope_projects, scope_models, sig) {
				rep.skipped_covered += 1
				continue
			}

			// Choose clean threshold: min(max(3, min_observed), max_bound).
			thresh := min(max(POLICY_DEFAULT_THRESHOLD, row.min_v), spec.max_bound)

			chk, cerr := policy_check_past_sessions_db(db, spec.policy_kind, thresh, scope_projects, scope_models, d, "", now, context.temp_allocator)
			if cerr != "" do continue

			why := fmt.tprintf(
				"In %d recent pi sessions (last %d days), observed %d to %d %s.",
				row.cnt, d, row.min_v, row.max_v, spec.desc_verb,
			)
			summary := fmt.tprintf(
				"Runtime policy (pi only) · %s (threshold %d)",
				spec.title, thresh,
			)

			_, already, serr := pending_proposals_stage(Pending_Proposal{
				kind                 = "policy",
				signature            = sig,
				scope_key            = scope_key,
				scope_projects       = scope_projects,
				scope_harnesses      = "pi",
				scope_models         = scope_models,
				summary              = summary,
				why                  = why,
				policy_kind          = spec.policy_kind,
				policy_threshold     = thresh,
				check_total_sessions = chk.total_sessions,
				check_would_fire     = chk.would_fire,
				check_enough_data    = chk.enough_data,
				check_summary        = chk.summary_text,
				created_ts           = now,
			}, context.temp_allocator)
			if serr != "" do continue
			if already {
				rep.already_pending += 1
			} else {
				rep.staged += 1
			}
		}
	}

	return rep, ""
}

policy_suggest_from_clusters :: proc(
	days: int = POLICY_CHECK_DEFAULT_DAYS,
	min_support: int = SESSION_CLUSTERS_DEFAULT_MIN_SUPPORT,
	now_unix: i64 = 0,
) -> (rep: Policy_Suggest_Report, err: string) {
	db_path := memory_db_path(context.temp_allocator)
	db, oerr := memory_query_db_get(db_path)
	if oerr != "" do return {}, oerr
	rep, err = policy_suggest_from_clusters_db(db, days, min_support, now_unix)
	if err != "" && memory_query_db_invalidate_on_err(db) {
		if db2, e2 := memory_query_db_get(db_path); e2 == "" {
			rep, err = policy_suggest_from_clusters_db(db2, days, min_support, now_unix)
		}
	}
	return rep, err
}

// ---- command handlers ----

policy_check_apply :: proc(c: Policy_Check, caller: Caller) -> (Result, bool) {
	days := c.days > 0 ? min(c.days, 365) : POLICY_CHECK_DEFAULT_DAYS
	res, err := policy_check_past_sessions(
		kind           = c.kind,
		threshold      = c.threshold,
		scope_projects = c.scope_projects,
		scope_models   = c.scope_models,
		days           = days,
		account_id     = "",
		allocator      = context.temp_allocator,
	)
	if err != "" do return fail(err), false

	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(
		&b,
		`{{"total_sessions":%d,"would_fire":%d,"clean_sessions":%d,"enough_data":%v,"summary_text":`,
		res.total_sessions, res.would_fire, res.clean_sessions, res.enough_data,
	)
	json_quote(&b, res.summary_text)
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, false
}

policy_suggest_apply :: proc(c: Policy_Suggest, caller: Caller) -> (Result, bool) {
	if !memory_is_local_user(caller) {
		return fail("policy_suggest requires the local user"), false
	}
	days := c.days > 0 ? min(c.days, 365) : POLICY_CHECK_DEFAULT_DAYS
	min_sup := c.min_support > 0 ? min(c.min_support, 100) : SESSION_CLUSTERS_DEFAULT_MIN_SUPPORT
	rep, err := policy_suggest_from_clusters(days, min_sup)
	if err != "" do return fail(err), false

	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(
		&b,
		`{{"checked_clusters":%d,"staged":%d,"already_pending":%d,"skipped_rejected":%d,"skipped_covered":%d}}`,
		rep.checked_clusters, rep.staged, rep.already_pending, rep.skipped_rejected, rep.skipped_covered,
	)
	return {ok = true, data = strings.to_string(b)}, false
}
