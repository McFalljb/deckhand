package core

// SQL "Check Against Past Sessions", Deterministic Cluster -> Policy Proposals &
// Prose -> Guardrail Escalation.
//
// Zero-LLM historical trigger-fit check over memory-index.db's `session_stats` & `transcript_fts`:
// - `policy_check_past_sessions`: instant parameterized SQL supporting cross-harness filtering
//   (defaults to `harness = 'pi'` when `scope_harnesses` is empty for backward compatibility),
//   matching canonical `project_root` and `scope_model_matches`, with minimum sample floor (>= 20).
// - `policy_suggest_from_clusters`: deterministic GROUP BY over `session_stats` for `pi`
//   `err_streak` and `identical_retry` clusters (support >= 2 in last 30d), plus
//   `policy_suggest_prose_escalations` scanning Loaded memory (`USER.md`, `MEMORY.md`) for
//   vetted prose rules violated in >= 3 recent sessions over 14d, checking `rejection_is_blocked`
//   (fail closed) and existing policy coverage, and ALWAYS staging into `pending-proposals.json`
//   (never auto-applied, even in Safety Dial Free mode).

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:strings"
import "core:sys/posix"
import "core:time"
import sq "../sqlite"

// ---- commands ----

Policy_Check :: struct {
	kind:            string,
	threshold:       int    `cmd:"omit,nonneg,max=100"`,
	scope_projects:  string `cmd:"omit,red=bytes"`,
	scope_models:    string `cmd:"omit"`,
	days:            int    `cmd:"omit,nonneg,max=365"`,
	scope_harnesses: string `cmd:"omit"`,
}

Policy_Suggest :: struct {
	days:        int `cmd:"omit,nonneg,max=365"`,
	min_support: int `cmd:"omit,nonneg,max=100"`,
}

// ---- constants & types ----

POLICY_CHECK_DEFAULT_DAYS            :: 30
POLICY_CHECK_MIN_SESSIONS            :: 20
POLICY_SUGGEST_MAX_PER_RUN           :: 20
POLICY_PROSE_ESCALATION_DAYS         :: 14
POLICY_PROSE_ESCALATION_MIN_SESSIONS :: 3
POLICY_PROSE_ESCALATION_MAX_SESSIONS :: 40
POLICY_PROSE_ESCALATION_SQL_LIMIT    :: 400
POLICY_PROSE_ESCALATION_TAIL_BYTES   :: 256 * 1024
POLICY_PROSE_ESCALATION_MAX_CMDS     :: 512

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
	scope_harnesses: string = "",
) -> (res: Policy_Check_Result, err: string) {
	if db == nil do return {}, "memory index database is unavailable"
	k := strings.trim_space(kind)
	if k == POLICY_KIND_COMMAND_GUARD {
		return {}, "policy_check supports error_streak_redirect and exact_retry_blocker; use shadow mode to evaluate command_guard rules"
	}
	thresh, terr := policy_validate_threshold(k, raw_threshold)
	if terr != "" do return {}, terr

	// Default empty scope_harnesses to "pi" to preserve backward compatibility with existing callers/tests.
	// Explicit "*" / "all" checks across all harnesses; CSV checks the named harnesses.
	raw_h := strings.trim_space(scope_harnesses)
	eff_h := raw_h == "" ? "pi" : raw_h
	sc, serr := scope_parse_csv_fields(scope_projects, eff_h, scope_models, context.temp_allocator)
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
		"SELECT harness, project_root, model, COUNT(*), SUM(CASE WHEN %s >= ?3 THEN 1 ELSE 0 END) " +
		"FROM session_stats " +
		"WHERE account_id = ?1 AND date_ts >= ?2 AND is_subagent = 0 " +
		"GROUP BY harness, project_root, model",
		col,
	)

	st, perr := sq.prepare(db, sql_str)
	if perr != "" || st == nil do return {}, perr != "" ? perr : "failed to query session_stats"
	defer sq.finalize(st)

	sq.bind_text(st, 1, strings.trim_space(account_id))
	sq.bind_int64(st, 2, cutoff)
	sq.bind_int64(st, 3, i64(thresh))

	for sq.step(st) == sq.ROW {
		row_harness := scope_normalize_harness(sq.column_text(st, 0))
		row_proj := strings.trim_space(sq.column_text(st, 1))
		if row_proj != "/" do row_proj = strings.trim_right(row_proj, "/")
		row_model := sq.column_text(st, 2)
		grp_total := int(sq.column_int64(st, 3))
		grp_fire := int(sq.column_int64(st, 4))

		if len(sc.harnesses) > 0 {
			if row_harness == "" do continue
			h_matched := false
			for h in sc.harnesses {
				if h == row_harness {
					h_matched = true
					break
				}
			}
			if !h_matched do continue
		}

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
	harness_label := len(sc.harnesses) == 1 ? fmt.tprintf(" %s", sc.harnesses[0]) : ""
	if res.enough_data {
		res.summary_text = fmt.aprintf(
			"Found %d of %d recent matching%s sessions with %d+ consecutive %s.",
			res.would_fire, res.total_sessions, harness_label, thresh, streak_noun,
			allocator = allocator,
		)
	} else {
		res.summary_text = fmt.aprintf(
			"Not enough recent matching%s sessions to check yet (only %d in the last %d days).",
			harness_label, res.total_sessions, d,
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
	scope_harnesses: string = "",
) -> (res: Policy_Check_Result, err: string) {
	db_path := memory_db_path(context.temp_allocator)
	db, oerr := memory_query_db_get(db_path)
	if oerr != "" do return {}, oerr
	res, err = policy_check_past_sessions_db(db, kind, threshold, scope_projects, scope_models, days, account_id, now_unix, allocator, scope_harnesses)
	if err != "" && memory_query_db_invalidate_on_err(db) {
		if db2, e2 := memory_query_db_get(db_path); e2 == "" {
			res, err = policy_check_past_sessions_db(db2, kind, threshold, scope_projects, scope_models, days, account_id, now_unix, allocator, scope_harnesses)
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
POLICY_SUGGEST_DEFAULT_MIN_SUPPORT :: 2
@(private = "file")
POLICY_SUGGEST_ERR_STREAK_MIN :: 3
@(private = "file")
POLICY_SUGGEST_IDENTICAL_RETRY_MIN :: 3

@(private = "file")
POLICY_SUGGEST_SPECS := [2]Policy_Suggest_Spec{
	{
		policy_kind = POLICY_KIND_ERROR_STREAK,
		column      = "max_err_streak",
		min_streak  = POLICY_SUGGEST_ERR_STREAK_MIN,
		max_bound   = POLICY_ERR_STREAK_MAX,
		title       = "Break failing tool-call streaks",
		desc_verb   = "consecutive failing tool calls",
	},
	{
		policy_kind = POLICY_KIND_EXACT_RETRY,
		column      = "max_identical_call_streak",
		min_streak  = POLICY_SUGGEST_IDENTICAL_RETRY_MIN,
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
	min_support: int = POLICY_SUGGEST_DEFAULT_MIN_SUPPORT,
	now_unix: i64 = 0,
) -> (rep: Policy_Suggest_Report, err: string) {
	if db == nil do return {}, "memory index database is unavailable"

	d := days > 0 ? min(days, 365) : POLICY_CHECK_DEFAULT_DAYS
	ms := min_support > 0 ? min(min_support, 100) : POLICY_SUGGEST_DEFAULT_MIN_SUPPORT
	now := now_unix > 0 ? now_unix : time.time_to_unix(time.now())
	cutoff := now - i64(d) * 86400

	for spec in POLICY_SUGGEST_SPECS {
		sql_str := fmt.tprintf(
			"SELECT project_root, model, COUNT(*) AS cnt, MIN(%s) AS min_v, MAX(%s) AS max_v " +
			"FROM session_stats " +
			"WHERE harness = 'pi' AND account_id = '' AND is_subagent = 0 AND project_root != '' AND date_ts >= ?1 AND %s >= ?2 " +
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

	// Also scan Loaded memory for vetted prose rules violated in >= 3 recent sessions over 14d.
	_, _ = policy_suggest_prose_escalations(db, now, &rep)

	return rep, ""
}

// ---- Prose -> Guardrail Escalation (ZERO LLM) ----

@(private = "file")
policy_prose_is_word_byte :: proc(b: u8) -> bool {
	return (b >= 'a' && b <= 'z') || (b >= 'A' && b <= 'Z') || (b >= '0' && b <= '9') || b == '_'
}

@(private = "file")
policy_prose_has_word :: proc(low, word: string) -> bool {
	if len(word) == 0 || len(word) > len(low) do return false
	off := 0
	for off <= len(low) - len(word) {
		idx := strings.index(low[off:], word)
		if idx < 0 do return false
		pos := off + idx
		end := pos + len(word)
		left_ok := pos == 0 || !policy_prose_is_word_byte(low[pos - 1])
		right_ok := end == len(low) || !policy_prose_is_word_byte(low[end])
		if left_ok && right_ok do return true
		off = pos + 1
	}
	return false
}

@(private = "file")
policy_prose_has_any :: proc(low: string, phrases: []string) -> bool {
	for ph in phrases {
		if strings.contains(low, ph) do return true
	}
	return false
}

// Matches a trusted, non-superseded Loaded memory prose directive against our fixed
// Deckhand-vetted command_guard rules (zero LLM, zero arbitrary rules).
// Enforces directional polarity so negated/reversed rules (e.g. "Never use rg ...; grep is fine")
// are strictly rejected.
@(private = "package")
policy_prose_match_command_guard_rule :: proc(text: string) -> string {
	low := strings.to_lower(strings.trim_space(text), context.temp_allocator)
	if low == "" do return ""

	// 1. prefer_rg_over_grep
	if policy_prose_has_word(low, "grep") {
		anti_rg := policy_prose_has_any(low, {
			"never use rg", "never use ripgrep",
			"do not use rg", "don't use rg", "dont use rg",
			"do not use ripgrep", "don't use ripgrep", "dont use ripgrep",
			"avoid rg", "avoid ripgrep", "avoid using rg", "avoid using ripgrep",
			"stop using rg", "stop using ripgrep",
			"instead of rg", "instead of ripgrep",
			"over rg", "over ripgrep", "rather than rg", "rather than ripgrep",
			"prefer grep", "use grep instead", "use grep over", "use grep for",
			"grep is fine", "grep is ok", "grep is okay", "grep is better",
			"stick with grep", "keep using grep",
		})
		if !anti_rg {
			has_rg := policy_prose_has_word(low, "rg") || policy_prose_has_word(low, "ripgrep")
			explicit_anti_grep := policy_prose_has_any(low, {
				"never use grep", "do not use grep", "don't use grep", "dont use grep",
				"avoid grep", "avoid using grep", "stop using grep",
				"not grep", "instead of grep", "over grep", "rather than grep", "replace grep",
			})
			positive_rg := has_rg && policy_prose_has_any(low, {
				"prefer rg", "prefer ripgrep",
				"use rg", "use ripgrep",
				"always rg", "always use rg", "always use ripgrep",
				"rg over", "ripgrep over", "rg instead", "ripgrep instead",
			})
			if explicit_anti_grep || positive_rg {
				return POLICY_RULE_PREFER_RG
			}
		}
	}

	// 2. prefer_fd_over_find
	if policy_prose_has_word(low, "find") {
		anti_fd := policy_prose_has_any(low, {
			"never use fd", "do not use fd", "don't use fd", "dont use fd",
			"avoid fd", "avoid using fd", "stop using fd",
			"instead of fd", "over fd", "rather than fd",
			"prefer find", "use find instead", "use find over", "use find for",
			"find is fine", "find is ok", "find is okay", "find is better",
			"stick with find", "keep using find",
		})
		if !anti_fd {
			has_fd := policy_prose_has_word(low, "fd") || strings.contains(low, "rg --files")
			explicit_anti_find := policy_prose_has_any(low, {
				"never use find", "do not use find", "don't use find", "dont use find",
				"avoid find", "avoid using find", "stop using find",
				"not find", "instead of find", "over find", "rather than find", "replace find",
			})
			positive_fd := has_fd && policy_prose_has_any(low, {
				"prefer fd", "use fd", "always fd", "always use fd",
				"fd over", "fd instead", "use rg --files", "prefer rg --files",
			})
			if explicit_anti_find || positive_fd {
				return POLICY_RULE_PREFER_FD
			}
		}
	}

	// 3. require_tests_before_push
	if (policy_prose_has_word(low, "test") || policy_prose_has_word(low, "tests") || strings.contains(low, "test suite")) &&
	   (policy_prose_has_word(low, "push") || policy_prose_has_word(low, "pushing")) {
		anti_tests := policy_prose_has_any(low, {
			"no need to run test", "skip test", "skip the test",
			"don't run test", "dont run test", "do not run test", "never run test",
			"without running test", "without test",
		})
		if !anti_tests && policy_prose_has_any(low, {
			"before push", "before git push", "before pushing", "prior to push", "run tests before",
		}) {
			return POLICY_RULE_TESTS_BEFORE_PUSH
		}
	}

	return ""
}

@(private = "file")
policy_is_shell_tool_name :: proc(name: string) -> bool {
	switch strings.to_lower(strings.trim_space(name), context.temp_allocator) {
	case "bash", "exec_command", "shell", "run_command":
		return true
	}
	return false
}

@(private = "file")
policy_extract_cmd_from_obj :: proc(o: json.Object) -> string {
	for key in ([]string{"command", "cmd"}) {
		if s, ok := o[key].(json.String); ok {
			t := strings.trim_space(string(s))
			if t != "" do return t
		}
		if arr, ok := o[key].(json.Array); ok && len(arr) > 0 {
			parts := make([dynamic]string, 0, len(arr), context.temp_allocator)
			for item in arr {
				if ps, pok := item.(json.String); pok {
					append(&parts, string(ps))
				}
			}
			if len(parts) >= 3 {
				sh := parts[0]
				if slash := strings.last_index_byte(sh, '/'); slash >= 0 {
					sh = sh[slash + 1:]
				}
				if (sh == "bash" || sh == "sh" || sh == "zsh") && (parts[1] == "-c" || parts[1] == "-lc") {
					return strings.trim_space(parts[2])
				}
			}
			if len(parts) > 0 {
				return strings.trim_space(strings.join(parts[:], " ", context.temp_allocator))
			}
		}
	}
	return ""
}

@(private = "file")
policy_extract_shell_command_from_val :: proc(v: json.Value) -> string {
	#partial switch x in v {
	case json.Object:
		return policy_extract_cmd_from_obj(x)
	case json.String:
		raw := strings.trim_space(string(x))
		if raw == "" do return ""
		if strings.has_prefix(raw, "{") {
			if obj, ok := memory_parse_jsonl_object(raw, context.temp_allocator); ok {
				return policy_extract_cmd_from_obj(obj)
			}
		}
	}
	return ""
}

// Safely reads up to `max_bytes` tail of a regular non-symlink transcript file (O_NOFOLLOW,
// S_ISREG, credential inode check, optional canonical root containment), dropping any partial
// leading line when truncated.
// Uses `has_cred_snapshot = true` with `credential_ids()` so sign-in files (.credentials.json,
// .claude.json, auth.json, pi sign-ins) are strictly refused while real transcripts under
// ~/.claude/projects/ and ~/.codex/sessions/ remain readable.
@(private = "package")
policy_read_transcript_tail :: proc(path: string, max_bytes: i64, cred_ids: []Cred_Id, expect_root_real := "", allocator := context.temp_allocator) -> (text: string, ok: bool) {
	if strings.trim_space(path) == "" || max_bytes <= 0 do return "", false
	fd, st, open_ok := memory_open_regular_fd(path, check_cred = true, has_cred_snapshot = true, cred_ids = cred_ids, expect_root_real = expect_root_real)
	if !open_ok do return "", false
	defer posix.close(fd)

	if st.size <= 0 do return "", true

	if strings.has_suffix(strings.to_lower(path, context.temp_allocator), ".jsonl.zst") {
		dec, dok := memory_read_codex_zst_fd_bounded(
			fd,
			max_in_bytes  = 2 * 1024 * 1024,
			max_out_bytes = max_bytes,
			allocator     = allocator,
			header_cap    = 1,
			tail_cap      = max_bytes,
			hard_out_cap  = 8 * 1024 * 1024,
		)
		if !dok do return "", false
		return string(dec), true
	}

	seeked := false
	want := st.size
	if st.size > max_bytes {
		if posix.lseek(fd, posix.off_t(st.size - max_bytes), .SET) < 0 {
			return "", false
		}
		seeked = true
		want = max_bytes
	}

	buf := make([dynamic]u8, 0, int(want), allocator)
	chunk: [16 * 1024]u8
	for i64(len(buf)) < max_bytes {
		rem := int(min(i64(len(chunk)), max_bytes - i64(len(buf))))
		n := posix.read(fd, raw_data(chunk[:]), uint(rem))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return "", false
		}
		if n == 0 do break
		append(&buf, ..chunk[:n])
	}

	out := string(buf[:])
	if seeked {
		if nl := strings.index_byte(out, '\n'); nl >= 0 && nl + 1 < len(out) {
			out = out[nl + 1:]
		} else {
			return "", true
		}
	}
	return out, true
}

// Extracts ONLY actual shell/Bash tool-call command inputs (`Bash`, `bash`, `exec_command`,
// `shell`, `run_command`) from Claude Code, pi, or Codex JSONL transcript lines.
// Never inspects user/assistant prose text or tool outputs.
@(private = "package")
policy_extract_transcript_shell_cmds :: proc(tail_text: string, allocator := context.temp_allocator) -> [dynamic]string {
	cmds := make([dynamic]string, 0, 16, allocator)
	it := tail_text
	for raw_line in strings.split_lines_iterator(&it) {
		if len(cmds) >= POLICY_PROSE_ESCALATION_MAX_CMDS do break
		t := strings.trim_space(raw_line)
		if len(t) < 2 || t[0] != '{' do continue
		o, ok := memory_parse_jsonl_object(t, context.temp_allocator)
		if !ok do continue

		typ, _ := o["type"].(json.String)
		switch typ {
		case "assistant":
			// Claude Code transcript: {"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"..."}}]}}
			msg, mok := o["message"].(json.Object)
			if !mok do continue
			arr, aok := msg["content"].(json.Array)
			if !aok do continue
			for part in arr {
				if len(cmds) >= POLICY_PROSE_ESCALATION_MAX_CMDS do break
				po, pok := part.(json.Object)
				if !pok do continue
				pt, _ := po["type"].(json.String)
				if pt != "tool_use" do continue
				tname, _ := po["name"].(json.String)
				if !policy_is_shell_tool_name(string(tname)) do continue
				if cmd := policy_extract_shell_command_from_val(po["input"]); cmd != "" {
					append(&cmds, strings.clone(cmd, allocator))
				}
			}
		case "message":
			// pi transcript: {"type":"message","message":{"role":"assistant","content":[{"type":"toolCall","name":"bash","arguments":{"command":"..."}}]}}
			msg, mok := o["message"].(json.Object)
			if !mok do continue
			role, _ := msg["role"].(json.String)
			if role != "assistant" do continue
			arr, aok := msg["content"].(json.Array)
			if !aok do continue
			for part in arr {
				if len(cmds) >= POLICY_PROSE_ESCALATION_MAX_CMDS do break
				po, pok := part.(json.Object)
				if !pok do continue
				pt, _ := po["type"].(json.String)
				if pt != "toolCall" && pt != "tool_use" do continue
				tname, _ := po["name"].(json.String)
				if !policy_is_shell_tool_name(string(tname)) do continue
				inp := po["arguments"]
				if inp == nil do inp = po["input"]
				if cmd := policy_extract_shell_command_from_val(inp); cmd != "" {
					append(&cmds, strings.clone(cmd, allocator))
				}
			}
		case "response_item":
			// Codex rollout: {"type":"response_item","payload":{"type":"function_call","name":"exec_command","arguments":"{\"cmd\":\"...\"}"}}
			pl, pok := o["payload"].(json.Object)
			if !pok do continue
			pt, _ := pl["type"].(json.String)
			if pt != "function_call" && pt != "custom_tool_call" do continue
			fname, _ := pl["name"].(json.String)
			if !policy_is_shell_tool_name(string(fname)) do continue
			inp := pl["arguments"]
			if inp == nil do inp = pl["input"]
			if cmd := policy_extract_shell_command_from_val(inp); cmd != "" {
				append(&cmds, strings.clone(cmd, allocator))
			}
		}
	}
	return cmds
}

@(private = "file")
policy_rule_title :: proc(rule: string) -> string {
	switch rule {
	case POLICY_RULE_PREFER_RG:
		return "Prefer rg over grep"
	case POLICY_RULE_PREFER_FD:
		return "Prefer fd over find"
	case POLICY_RULE_TESTS_BEFORE_PUSH:
		return "Run tests before git push"
	case POLICY_RULE_NO_FOREGROUND_SLEEP:
		return "No long foreground sleep"
	}
	return rule
}

@(private = "file")
Prose_Rule_Candidate :: struct {
	rule:            string,
	scope_projects:  string,
	scope_harnesses: string,
	scope_models:    string,
	scope_key:       string,
}

@(private = "package")
policy_prose_file_reads_for_test: int

@(private = "file")
Recent_Session_Row :: struct {
	source_path:  string,
	harness:      string,
	account_id:   string,
	project_root: string,
	model:        string,
}

@(private = "file")
Active_Prose_Candidate :: struct {
	cand:            Prose_Rule_Candidate,
	stage_harnesses: string,
	stage_scope_key: string,
	sig:             string,
	scan_sc:         Artifact_Scope,
}

// Scans Loaded memory (`USER.md`, `MEMORY.md` — trusted/user-approved non-superseded lines)
// for vetted prose directives matching built-in `command_guard` rules, short-circuits any
// already-rejected, covered, or pending guardrail BEFORE touching SQL or transcript files,
// inspects up to 40 recent matching sessions from `session_stats` (last 14d, scoped to the
// target harness such as `claude`) by reading up to 256 KiB tail of each transcript JSONL
// safely (O_NOFOLLOW, S_ISREG, zero LLM) for actual shell/Bash tool-call violations, and
// stages 7-day shadow-mode `command_guard` proposals into Inbox (NEVER auto-applied).
@(private = "package")
policy_suggest_prose_escalations :: proc(
	db: ^sq.DB,
	now_unix: i64 = 0,
	rep: ^Policy_Suggest_Report = nil,
) -> (staged_count: int, err: string) {
	if db == nil do return 0, "memory index database is unavailable"

	snap := memory_loaded_snapshot_read(context.temp_allocator)
	if !snap.valid do return 0, ""

	candidates := make([dynamic]Prose_Rule_Candidate, 0, 8, context.temp_allocator)
	seen_cand := make(map[string]bool, 8, context.temp_allocator)

	scan_lines :: proc(lines: []string, candidates: ^[dynamic]Prose_Rule_Candidate, seen_cand: ^map[string]bool) {
		for raw_line in lines {
			t := strings.trim_space(raw_line)
			if t == "" || strings.has_prefix(t, "#") do continue

			body := ""
			if e, ok := memory_parse_entry_line(t); ok {
				// Only trust explicit user or user-approved loaded memory lines.
				if e.source != "user" && e.source != "user_approved" do continue
				if memory_line_is_superseded(e.text) do continue
				body = e.text
			} else if strings.has_prefix(t, "- ") || strings.has_prefix(t, "* ") {
				if memory_line_is_superseded(t) do continue
				body = strings.trim_space(t[2:])
			} else {
				continue
			}

			sc, has_sc := scope_parse_inline_tag(body, context.temp_allocator)
			if has_sc && sc.invalid do continue // fail closed on invalid scope tag
			clean := scope_strip_inline_tags(body, context.temp_allocator)
			rule := policy_prose_match_command_guard_rule(clean)
			if rule == "" do continue

			sp := has_sc ? strings.join(sc.projects, ", ", context.temp_allocator) : ""
			sh := has_sc ? strings.join(sc.harnesses, ", ", context.temp_allocator) : ""
			sm := has_sc ? strings.join(sc.models, ", ", context.temp_allocator) : ""
			sk := proposal_scope_key(sp, sh, sm, context.temp_allocator)
			dedup_key := fmt.tprintf("%s|%s", rule, sk)
			if seen_cand[dedup_key] do continue
			seen_cand[dedup_key] = true
			append(candidates, Prose_Rule_Candidate{
				rule            = rule,
				scope_projects  = sp,
				scope_harnesses = sh,
				scope_models    = sm,
				scope_key       = sk,
			})
		}
	}

	scan_lines(snap.user_lines[:], &candidates, &seen_cand)
	scan_lines(snap.mem_lines[:], &candidates, &seen_cand)
	if len(candidates) == 0 do return 0, ""

	// Short-circuit already-rejected, covered, or pending guardrails BEFORE reading any transcripts!
	pending_snap, _ := pending_proposals_snapshot(context.temp_allocator)
	active := make([dynamic]Active_Prose_Candidate, 0, len(candidates), context.temp_allocator)
	seen_sig := make(map[string]bool, len(candidates), context.temp_allocator)

	for cand in candidates {
		// Default staged command_guard proposals to "claude" when the prose rule has no explicit
		// harness scope (matching Claude Code's PreToolUse deterministic guardrail evaluator).
		stage_harnesses := cand.scope_harnesses != "" ? cand.scope_harnesses : "claude"
		stage_scope_key := proposal_scope_key(cand.scope_projects, stage_harnesses, cand.scope_models, context.temp_allocator)
		sig := proposal_policy_signature(fmt.tprintf("%s:%s", POLICY_KIND_COMMAND_GUARD, cand.rule), stage_scope_key, context.temp_allocator)

		sig_dedup := fmt.tprintf("%s|%s", sig, stage_scope_key)
		if seen_sig[sig_dedup] do continue
		seen_sig[sig_dedup] = true

		// Parse scan scope using `stage_harnesses` so evidence counts match the harness
		// where the staged guardrail will actually run.
		scan_sc, serr := scope_parse_csv_fields(cand.scope_projects, stage_harnesses, cand.scope_models, context.temp_allocator)
		if serr != "" || scan_sc.invalid do continue

		// Respect code-enforced rejection memory (fail closed on error).
		blocked, rerr := rejection_is_blocked(sig, "policy", stage_scope_key)
		if rerr != "" || blocked {
			if rep != nil do rep.skipped_rejected += 1
			continue
		}

		// Skip if any existing command_guard policy (enabled or disabled) already covers this rule + scope.
		if runtime_policy_covers_scope(POLICY_KIND_COMMAND_GUARD, cand.scope_projects, cand.scope_models, sig, stage_harnesses, cand.rule) {
			if rep != nil do rep.skipped_covered += 1
			continue
		}

		// Skip if an identical guardrail proposal is already waiting in Inbox.
		is_pending := false
		for pp in pending_snap {
			if pp.kind == "policy" && pp.signature == sig && pp.scope_key == stage_scope_key {
				is_pending = true
				break
			}
		}
		if is_pending {
			if rep != nil do rep.already_pending += 1
			continue
		}

		append(&active, Active_Prose_Candidate{
			cand            = cand,
			stage_harnesses = stage_harnesses,
			stage_scope_key = stage_scope_key,
			sig             = sig,
			scan_sc         = scan_sc,
		})
	}
	if len(active) == 0 do return 0, ""

	now := now_unix > 0 ? now_unix : time.time_to_unix(time.now())
	cutoff := now - i64(POLICY_PROSE_ESCALATION_DAYS) * 86400

	// Fetch recent 14d sessions ONCE (ordered newest-first, bounded).
	recent := make([dynamic]Recent_Session_Row, 0, POLICY_PROSE_ESCALATION_MAX_SESSIONS, context.temp_allocator)
	sql_str := fmt.tprintf(
		"SELECT source_path, harness, account_id, project_root, model FROM session_stats " +
		"WHERE date_ts >= ?1 AND is_subagent = 0 ORDER BY date_ts DESC LIMIT %d",
		POLICY_PROSE_ESCALATION_SQL_LIMIT,
	)
	if st, perr := sq.prepare(db, sql_str); perr == "" && st != nil {
		sq.bind_int64(st, 1, cutoff)
		for sq.step(st) == sq.ROW {
			src_path := sq.column_text(st, 0)
			if src_path == "" do continue
			append(&recent, Recent_Session_Row{
				source_path  = strings.clone(src_path, context.temp_allocator),
				harness      = strings.clone(scope_normalize_harness(sq.column_text(st, 1)), context.temp_allocator),
				account_id   = strings.clone(sq.column_text(st, 2), context.temp_allocator),
				project_root = strings.clone(sq.column_text(st, 3), context.temp_allocator),
				model        = strings.clone(sq.column_text(st, 4), context.temp_allocator),
			})
		}
		sq.finalize(st)
	}
	if len(recent) == 0 do return 0, ""

	// Cache extracted shell tool-call commands per transcript path so each file is read at most once,
	// and cache canonical transcript roots per (harness, account_id) for root containment checks.
	cred_ids := credential_ids()
	root_by_acct := make(map[string]string, 8, context.temp_allocator)
	cmds_by_path := make(map[string][]string, POLICY_PROSE_ESCALATION_MAX_SESSIONS, context.temp_allocator)

	for item in active {
		cand := item.cand
		scanned := 0
		n_violating := 0
		for row in recent {
			if scanned >= POLICY_PROSE_ESCALATION_MAX_SESSIONS do break
			if !scope_matches(item.scan_sc, row.project_root, row.harness, row.model) do continue
			scanned += 1

			cmds, cached := cmds_by_path[row.source_path]
			if !cached {
				root_key := fmt.tprintf("%s|%s", row.harness, row.account_id)
				expect_root, has_root := root_by_acct[root_key]
				if !has_root {
					expect_root = memory_transcript_root_real(row.harness, row.account_id)
					root_by_acct[root_key] = expect_root
				}
				// Fail closed when an account_id is set but its transcript root cannot be verified
				// (e.g. symlinked or missing projects/sessions directory).
				if row.account_id != "" && expect_root == "" {
					cmds_by_path[row.source_path] = nil
				} else {
					policy_prose_file_reads_for_test += 1
					if tail, ok := policy_read_transcript_tail(row.source_path, POLICY_PROSE_ESCALATION_TAIL_BYTES, cred_ids, expect_root, context.temp_allocator); ok && tail != "" {
						extracted := policy_extract_transcript_shell_cmds(tail, context.temp_allocator)
						cmds = extracted[:]
					}
					cmds_by_path[row.source_path] = cmds
				}
			}

			for cmd in cmds {
				if policy_match_command_guard(cand.rule, cmd) {
					n_violating += 1
					break
				}
			}
		}

		if n_violating < POLICY_PROSE_ESCALATION_MIN_SESSIONS do continue

		if rep != nil do rep.checked_clusters += 1

		// Count total recent sessions in the 14d window matching this scope for check stats.
		total_14d := 0
		if cst, cerr := sq.prepare(db, "SELECT harness, project_root, model, COUNT(*) FROM session_stats WHERE date_ts >= ?1 AND is_subagent = 0 GROUP BY harness, project_root, model"); cerr == "" && cst != nil {
			sq.bind_int64(cst, 1, cutoff)
			for sq.step(cst) == sq.ROW {
				rh := scope_normalize_harness(sq.column_text(cst, 0))
				rp := sq.column_text(cst, 1)
				rm := sq.column_text(cst, 2)
				cnt := int(sq.column_int64(cst, 3))
				if scope_matches(item.scan_sc, rp, rh, rm) {
					total_14d += cnt
				}
			}
			sq.finalize(cst)
		}
		if total_14d < scanned do total_14d = scanned

		why := fmt.tprintf(
			"Loaded prose rule (%s) was violated in %d sessions over 14d; stage 7-day shadow guardrail.",
			cand.rule, n_violating,
		)
		summary := fmt.tprintf(
			"Shadow guardrail (7d) · %s (%s)",
			policy_rule_title(cand.rule), cand.rule,
		)
		chk_sum := fmt.tprintf(
			"Matched %d of %d scanned sessions in the last 14 days; starts in 7-day shadow mode.",
			n_violating, scanned,
		)

		_, already, sterr := pending_proposals_stage(Pending_Proposal{
			kind                 = "policy",
			signature            = item.sig,
			scope_key            = item.stage_scope_key,
			scope_projects       = cand.scope_projects,
			scope_harnesses      = item.stage_harnesses,
			scope_models         = cand.scope_models,
			summary              = summary,
			why                  = why,
			policy_kind          = POLICY_KIND_COMMAND_GUARD,
			policy_rule          = cand.rule,
			policy_threshold     = POLICY_GUARD_DEF_THRESHOLD,
			policy_shadow_mode   = true,
			policy_shadow_days   = POLICY_SHADOW_DEFAULT_DAYS,
			check_total_sessions = total_14d,
			check_would_fire     = n_violating,
			check_enough_data    = total_14d >= POLICY_CHECK_MIN_SESSIONS,
			check_summary        = chk_sum,
			created_ts           = now,
		}, context.temp_allocator)
		if sterr != "" do continue
		if already {
			if rep != nil do rep.already_pending += 1
		} else {
			staged_count += 1
			if rep != nil do rep.staged += 1
		}
	}

	return staged_count, ""
}

policy_suggest_from_clusters :: proc(
	days: int = POLICY_CHECK_DEFAULT_DAYS,
	min_support: int = POLICY_SUGGEST_DEFAULT_MIN_SUPPORT,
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
		kind            = c.kind,
		threshold       = c.threshold,
		scope_projects  = c.scope_projects,
		scope_models    = c.scope_models,
		days            = days,
		account_id      = "",
		allocator       = context.temp_allocator,
		scope_harnesses = c.scope_harnesses,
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
	min_sup := c.min_support > 0 ? min(c.min_support, 100) : POLICY_SUGGEST_DEFAULT_MIN_SUPPORT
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
