package core

// Atlas Phase 3.2: Learned Model/Harness Routing Telemetry.
//
// Privacy-safe, read-only SQLite aggregation over `session_stats` in `memory-index.db`:
//   - Aggregates ONLY numeric stats (`max_err_streak`, `max_identical_call_streak`,
//     `interrupts`, `tool_calls`) grouped by `(project_root, harness, model)`.
//   - NEVER reads, stores, or emits prompt text or raw file paths (recommendations emit
//     only the sanitized project basename).
//   - Enforces a minimum sample floor (`min_sessions`, default 10) per `(project, harness, model)`
//     cell and a minimum `0.12` bad-session rate spread between best and worst qualifying cells
//     before emitting a recommendation.
//   - Bounded SQL result set (`ROUTING_CELL_SCAN_LIMIT`) and bounded recommendations
//     (`ROUTING_MAX_RECOMMENDATIONS = 8`).

import "core:fmt"
import "core:math"
import "core:os"
import "core:slice"
import "core:strings"
import "core:sync"
import "core:time"
import sq "../sqlite"

ROUTING_DEFAULT_WINDOW_DAYS :: 60
ROUTING_DEFAULT_MIN_SESSIONS :: 10
ROUTING_MIN_BAD_RATE_SPREAD :: 0.12
ROUTING_MIN_Z_SCORE :: 1.96
ROUTING_MAX_RECOMMENDATIONS :: 8
ROUTING_CELL_SCAN_LIMIT :: 2048

ROUTING_ERR_STREAK_THRESHOLD :: 3
ROUTING_RETRY_STREAK_THRESHOLD :: 2
ROUTING_INTERRUPT_THRESHOLD :: 2

Routing_Cell :: struct {
	project_root:        string, // internal grouping key only; never emitted raw in reports/JSON
	project_name:        string, // sanitized basename only
	harness:             string,
	model:               string,
	sessions:            int,
	err_streak_sessions: int,
	retry_sessions:      int,
	interrupt_sessions:  int,
	bad_sessions:        int,
	total_tool_calls:    int,
	err_streak_rate:     f64,
	retry_rate:          f64,
	interrupt_rate:      f64,
	bad_rate:            f64,
	avg_tool_calls:      f64,
}

Routing_Recommendation :: struct {
	project_name:    string,
	best_harness:    string,
	best_model:      string,
	best_sessions:   int,
	best_bad_rate:   f64,
	worst_harness:   string,
	worst_model:     string,
	worst_sessions:  int,
	worst_bad_rate:  f64,
	bad_rate_spread: f64,
	z_score:         f64,
	summary:         string,
}

Routing_Insights :: struct {
	window_days:      int,
	min_sessions:     int,
	qualifying_cells: int,
	cells:            [dynamic]Routing_Cell,
	recommendations:  [dynamic]Routing_Recommendation,
}

@(private = "file")
routing_query_mu: sync.Mutex

@(private = "file")
routing_query_count: int

@(private = "package")
routing_query_count_for_test :: proc() -> int {
	sync.lock(&routing_query_mu)
	defer sync.unlock(&routing_query_mu)
	return routing_query_count
}

@(private = "package")
routing_query_count_reset_for_test :: proc() {
	sync.lock(&routing_query_mu)
	defer sync.unlock(&routing_query_mu)
	routing_query_count = 0
}

@(private = "file")
routing_clean_label :: proc(s: string, allocator := context.temp_allocator) -> string {
	t := strings.trim_space(s)
	if t == "" do return ""
	b := strings.builder_make(0, len(t), allocator)
	for i in 0 ..< len(t) {
		c := t[i]
		if c >= 0x20 && c != 0x7f {
			strings.write_byte(&b, c)
		}
	}
	return strings.trim_space(strings.to_string(b))
}

@(private = "file")
routing_project_basename :: proc(project_root: string, allocator := context.temp_allocator) -> string {
	trimmed := strings.trim_right(strings.trim_space(project_root), "/")
	if trimmed == "" do return ""
	base := trimmed
	if sl := strings.last_index_byte(trimmed, '/'); sl >= 0 && sl + 1 < len(trimmed) {
		base = trimmed[sl + 1:]
	}
	return routing_clean_label(base, allocator)
}

// Formats "<parent>/<basename>" to disambiguate colliding project basenames without
// exposing full local filesystem paths.
@(private = "file")
routing_project_parent_basename :: proc(project_root: string, allocator := context.temp_allocator) -> string {
	trimmed := strings.trim_right(strings.trim_space(project_root), "/")
	if trimmed == "" do return ""
	sl := strings.last_index_byte(trimmed, '/')
	if sl < 0 || sl + 1 >= len(trimmed) {
		return routing_clean_label(trimmed, allocator)
	}
	base := routing_clean_label(trimmed[sl + 1:], context.temp_allocator)
	parent_path := strings.trim_right(trimmed[:sl], "/")
	if parent_path == "" {
		return strings.clone(base, allocator)
	}
	parent := parent_path
	if psl := strings.last_index_byte(parent_path, '/'); psl >= 0 && psl + 1 < len(parent_path) {
		parent = parent_path[psl + 1:]
	}
	clean_parent := routing_clean_label(parent, context.temp_allocator)
	if clean_parent == "" {
		return strings.clone(base, allocator)
	}
	return fmt.aprintf("%s/%s", clean_parent, base, allocator = allocator)
}

@(private = "file")
routing_cell_is_better :: proc(a, b: Routing_Cell) -> bool {
	if math.abs(a.bad_rate - b.bad_rate) > 1e-9 do return a.bad_rate < b.bad_rate
	if a.sessions != b.sessions do return a.sessions > b.sessions
	if a.harness != b.harness do return a.harness < b.harness
	return a.model < b.model
}

@(private = "file")
routing_cell_is_worse :: proc(a, b: Routing_Cell) -> bool {
	if math.abs(a.bad_rate - b.bad_rate) > 1e-9 do return a.bad_rate > b.bad_rate
	if a.sessions != b.sessions do return a.sessions > b.sessions
	if a.harness != b.harness do return a.harness < b.harness
	return a.model < b.model
}

// Queries `session_stats` in `memory-index.db` (strictly read-only, bounded parameterized SQL)
// and computes qualifying `(project_root, harness, model)` friction rates and deterministic
// top-8 routing recommendations.
routing_query_insights :: proc(
	window_days: int = ROUTING_DEFAULT_WINDOW_DAYS,
	min_sessions: int = ROUTING_DEFAULT_MIN_SESSIONS,
	now_ts: i64 = 0,
	allocator := context.temp_allocator,
) -> (out: Routing_Insights) {
	eff_window := window_days > 0 ? window_days : ROUTING_DEFAULT_WINDOW_DAYS
	eff_min := min_sessions > 0 ? min_sessions : ROUTING_DEFAULT_MIN_SESSIONS
	now := now_ts > 0 ? now_ts : time.now()._nsec / 1_000_000_000

	out.window_days = eff_window
	out.min_sessions = eff_min
	out.cells = make([dynamic]Routing_Cell, 0, 16, allocator)
	out.recommendations = make([dynamic]Routing_Recommendation, 0, ROUTING_MAX_RECOMMENDATIONS, allocator)

	db_path := memory_db_path(context.temp_allocator)
	if db_path == "" || !os.exists(db_path) do return out

	db, oerr := memory_query_db_get(db_path, create_if_missing = false)
	if oerr != "" || db == nil do return out

	sync.lock(&routing_query_mu)
	routing_query_count += 1
	sync.unlock(&routing_query_mu)

	cutoff := now - i64(eff_window) * 86400
	sql_str :: `
		SELECT
			project_root,
			harness,
			model,
			COUNT(*) AS sessions,
			COALESCE(SUM(CASE WHEN max_err_streak >= 3 THEN 1 ELSE 0 END), 0) AS err_streak_sessions,
			COALESCE(SUM(CASE WHEN max_identical_call_streak >= 2 THEN 1 ELSE 0 END), 0) AS retry_sessions,
			COALESCE(SUM(CASE WHEN interrupts >= 2 THEN 1 ELSE 0 END), 0) AS interrupt_sessions,
			COALESCE(SUM(CASE WHEN max_err_streak >= 3 OR interrupts >= 2 THEN 1 ELSE 0 END), 0) AS bad_sessions,
			COALESCE(SUM(tool_calls), 0) AS total_tool_calls
		FROM session_stats
		WHERE date_ts >= ?1
		  AND is_subagent = 0
		  AND project_root != ''
		  AND harness != ''
		  AND model != ''
		  AND model != '<synthetic>'
		GROUP BY project_root, harness, model
		HAVING COUNT(*) >= ?2
		ORDER BY project_root ASC, sessions DESC, harness ASC, model ASC
		LIMIT ?3
	`

	stmt, perr := sq.prepare(db, sql_str)
	if (perr != "" || stmt == nil) && memory_query_db_invalidate_on_err(db) {
		db2, e2 := memory_query_db_get(db_path, create_if_missing = false)
		if e2 == "" && db2 != nil {
			stmt, perr = sq.prepare(db2, sql_str)
		}
	}
	if perr != "" || stmt == nil do return out
	defer sq.finalize(stmt)

	sq.bind_int64(stmt, 1, cutoff)
	sq.bind_int64(stmt, 2, i64(eff_min))
	sq.bind_int64(stmt, 3, ROUTING_CELL_SCAN_LIMIT)

	for sq.step(stmt) == sq.ROW {
		proj_root := strings.trim_space(sq.column_text(stmt, 0, context.temp_allocator))
		harness := routing_clean_label(sq.column_text(stmt, 1, context.temp_allocator), context.temp_allocator)
		model := routing_clean_label(sq.column_text(stmt, 2, context.temp_allocator), context.temp_allocator)
		sessions := int(sq.column_int64(stmt, 3))
		if proj_root == "" || harness == "" || model == "" || model == "<synthetic>" || sessions < eff_min {
			continue
		}
		proj_name := routing_project_basename(proj_root, context.temp_allocator)
		if proj_name == "" do continue

		err_sess := int(sq.column_int64(stmt, 4))
		retry_sess := int(sq.column_int64(stmt, 5))
		intr_sess := int(sq.column_int64(stmt, 6))
		bad_sess := int(sq.column_int64(stmt, 7))
		total_tc := int(sq.column_int64(stmt, 8))
		denom := f64(sessions)

		append(&out.cells, Routing_Cell{
			project_root        = strings.clone(proj_root, allocator),
			project_name        = proj_name,
			harness             = strings.clone(harness, allocator),
			model               = strings.clone(model, allocator),
			sessions            = sessions,
			err_streak_sessions = err_sess,
			retry_sessions      = retry_sess,
			interrupt_sessions  = intr_sess,
			bad_sessions        = bad_sess,
			total_tool_calls    = total_tc,
			err_streak_rate     = f64(err_sess) / denom,
			retry_rate          = f64(retry_sess) / denom,
			interrupt_rate      = f64(intr_sess) / denom,
			bad_rate            = f64(bad_sess) / denom,
			avg_tool_calls      = f64(total_tc) / denom,
		})
	}

	out.qualifying_cells = len(out.cells)
	if out.qualifying_cells == 0 do return out

	// Ensure cells are grouped contiguously by project_root with deterministic order.
	slice.sort_by(out.cells[:], proc(a, b: Routing_Cell) -> bool {
		if a.project_root != b.project_root do return a.project_root < b.project_root
		if a.sessions != b.sessions do return a.sessions > b.sessions
		if a.harness != b.harness do return a.harness < b.harness
		return a.model < b.model
	})

	// Disambiguate colliding basenames across distinct project_roots (e.g. /a/app and /b/app
	// -> "a/app" and "b/app") while keeping unique basenames compact ("<basename>").
	base_counts := make(map[string]int, 16, context.temp_allocator)
	{
		idx := 0
		for idx < len(out.cells) {
			proj := out.cells[idx].project_root
			bn := out.cells[idx].project_name
			base_counts[bn] = base_counts[bn] + 1
			idx += 1
			for idx < len(out.cells) && out.cells[idx].project_root == proj {
				idx += 1
			}
		}
	}
	for &cell in out.cells {
		if base_counts[cell.project_name] > 1 {
			cell.project_name = routing_project_parent_basename(cell.project_root, allocator)
		} else {
			cell.project_name = strings.clone(cell.project_name, allocator)
		}
	}

	if out.qualifying_cells < 2 do return out

	all_recs := make([dynamic]Routing_Recommendation, 0, 16, context.temp_allocator)
	i := 0
	for i < len(out.cells) {
		proj := out.cells[i].project_root
		j := i + 1
		for j < len(out.cells) && out.cells[j].project_root == proj {
			j += 1
		}
		group := out.cells[i:j]
		i = j

		if len(group) < 2 do continue

		best := group[0]
		worst := group[0]
		for k in 1 ..< len(group) {
			c := group[k]
			if routing_cell_is_better(c, best) do best = c
			if routing_cell_is_worse(c, worst) do worst = c
		}

		spread := worst.bad_rate - best.bad_rate
		if spread + 1e-9 < ROUTING_MIN_BAD_RATE_SPREAD do continue

		p_pool := f64(worst.bad_sessions + best.bad_sessions) / f64(worst.sessions + best.sessions)
		se := math.sqrt(p_pool * (1.0 - p_pool) * (1.0 / f64(worst.sessions) + 1.0 / f64(best.sessions)))
		if se <= 0.0 do continue
		z_score := spread / se
		if z_score < ROUTING_MIN_Z_SCORE do continue

		append(&all_recs, Routing_Recommendation{
			project_name    = best.project_name,
			best_harness    = best.harness,
			best_model      = best.model,
			best_sessions   = best.sessions,
			best_bad_rate   = best.bad_rate,
			worst_harness   = worst.harness,
			worst_model     = worst.model,
			worst_sessions  = worst.sessions,
			worst_bad_rate  = worst.bad_rate,
			bad_rate_spread = spread,
			z_score         = z_score,
		})
	}

	slice.sort_by(all_recs[:], proc(a, b: Routing_Recommendation) -> bool {
		if math.abs(a.bad_rate_spread - b.bad_rate_spread) > 1e-9 {
			return a.bad_rate_spread > b.bad_rate_spread
		}
		a_n := a.best_sessions + a.worst_sessions
		b_n := b.best_sessions + b.worst_sessions
		if a_n != b_n do return a_n > b_n
		if a.project_name != b.project_name do return a.project_name < b.project_name
		if a.best_harness != b.best_harness do return a.best_harness < b.best_harness
		if a.best_model != b.best_model do return a.best_model < b.best_model
		if a.worst_harness != b.worst_harness do return a.worst_harness < b.worst_harness
		return a.worst_model < b.worst_model
	})

	limit := min(len(all_recs), ROUTING_MAX_RECOMMENDATIONS)
	for k in 0 ..< limit {
		rec := all_recs[k]
		best_pct := int(math.round(rec.best_bad_rate * 100.0))
		worst_pct := int(math.round(rec.worst_bad_rate * 100.0))
		rec.summary = fmt.aprintf(
			"In %s: %s/%s had %d%% bad-session rate (n=%d) vs %s/%s %d%% (n=%d)",
			rec.project_name,
			rec.best_harness,
			rec.best_model,
			best_pct,
			rec.best_sessions,
			rec.worst_harness,
			rec.worst_model,
			worst_pct,
			rec.worst_sessions,
			allocator = allocator,
		)
		append(&out.recommendations, rec)
	}
	return out
}
