package core

// SQL "Check Against Past Sessions", Deterministic Cluster -> Policy Proposals &
// Prose -> Guardrail Escalation (Self-Improving Harness v2 Slices 3 & 4 + Atlas Phase 2.2).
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

import "core:fmt"
import "core:strings"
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
POLICY_PROSE_ESCALATION_SCAN_LIMIT   :: 200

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
		"WHERE account_id = ?1 AND date_ts >= ?2 " +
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

// Matches a trusted, non-superseded Loaded memory prose directive against our fixed
// Deckhand-vetted command_guard rules (zero LLM, zero arbitrary rules).
@(private = "package")
policy_prose_match_command_guard_rule :: proc(text: string) -> string {
	low := strings.to_lower(strings.trim_space(text), context.temp_allocator)
	if low == "" do return ""

	// 1. prefer_rg_over_grep
	if policy_prose_has_word(low, "grep") &&
	   !strings.contains(low, "grep over rg") &&
	   !strings.contains(low, "grep instead of rg") &&
	   !strings.contains(low, "prefer grep") &&
	   !strings.contains(low, "use grep instead") {
		has_rg := policy_prose_has_word(low, "rg") || policy_prose_has_word(low, "ripgrep")
		has_cue := strings.contains(low, "prefer") ||
			strings.contains(low, "instead of") ||
			strings.contains(low, "over grep") ||
			strings.contains(low, "use rg") ||
			strings.contains(low, "use ripgrep") ||
			strings.contains(low, "not grep") ||
			strings.contains(low, "avoid") ||
			strings.contains(low, "never")
		if (has_rg && has_cue) ||
		   strings.contains(low, "never use grep") ||
		   strings.contains(low, "do not use grep") ||
		   strings.contains(low, "don't use grep") ||
		   strings.contains(low, "avoid grep") {
			return POLICY_RULE_PREFER_RG
		}
	}

	// 2. prefer_fd_over_find
	if policy_prose_has_word(low, "find") &&
	   !strings.contains(low, "find over fd") &&
	   !strings.contains(low, "find instead of fd") &&
	   !strings.contains(low, "prefer find") &&
	   !strings.contains(low, "use find instead") {
		has_fd := policy_prose_has_word(low, "fd") || strings.contains(low, "rg --files")
		has_cue := strings.contains(low, "prefer") ||
			strings.contains(low, "instead of") ||
			strings.contains(low, "over find") ||
			strings.contains(low, "use fd") ||
			strings.contains(low, "not find") ||
			strings.contains(low, "avoid") ||
			strings.contains(low, "never")
		if (has_fd && has_cue) ||
		   strings.contains(low, "never use find") ||
		   strings.contains(low, "do not use find") ||
		   strings.contains(low, "don't use find") ||
		   strings.contains(low, "avoid find") {
			return POLICY_RULE_PREFER_FD
		}
	}

	// 3. require_tests_before_push
	if (policy_prose_has_word(low, "test") || policy_prose_has_word(low, "tests") || strings.contains(low, "test suite")) &&
	   (policy_prose_has_word(low, "push") || policy_prose_has_word(low, "pushing")) &&
	   (strings.contains(low, "before push") ||
		strings.contains(low, "before git push") ||
		strings.contains(low, "before pushing") ||
		strings.contains(low, "prior to push") ||
		strings.contains(low, "run tests before")) {
		return POLICY_RULE_TESTS_BEFORE_PUSH
	}

	return ""
}

@(private = "file")
policy_strip_shell_line_prefix :: proc(line: string) -> string {
	t := strings.trim_space(line)
	if strings.has_prefix(t, "$ ") || strings.has_prefix(t, "% ") {
		return strings.trim_space(t[2:])
	}
	low := strings.to_lower(t, context.temp_allocator)
	for pfx in ([]string{"bash:", "shell:", "command:", "cmd:", "[bash]", "[tool:bash]", "[tool: bash]", "tool: bash"}) {
		if strings.has_prefix(low, pfx) {
			return strings.trim_space(t[len(pfx):])
		}
	}
	return t
}

@(private = "file")
policy_extract_json_command_match :: proc(rule, line: string) -> bool {
	rest := line
	for {
		idx := strings.index(rest, `"command"`)
		if idx < 0 do return false
		rest = rest[idx + len(`"command"`):]
		t := strings.trim_left(rest, " \t")
		if !strings.has_prefix(t, ":") do continue
		t = strings.trim_left(t[1:], " \t")
		if !strings.has_prefix(t, `"`) do continue
		t = t[1:]
		b := strings.builder_make(context.temp_allocator)
		i := 0
		for i < len(t) {
			c := t[i]
			if c == '\\' && i + 1 < len(t) {
				next := t[i + 1]
				switch next {
				case 'n': strings.write_byte(&b, '\n')
				case 't': strings.write_byte(&b, '\t')
				case '"', '\\', '/': strings.write_byte(&b, next)
				case: strings.write_byte(&b, next)
				}
				i += 2
				continue
			}
			if c == '"' do break
			strings.write_byte(&b, c)
			i += 1
		}
		if policy_match_command_guard(rule, strings.to_string(b)) do return true
	}
}

// Verifies that a transcript chunk body contains an actual shell/Bash invocation matching
// `rule` (via direct/prefixed command lines, inline backtick spans, or JSON `"command"` fields),
// preventing false positives when prose merely discusses the rule.
@(private = "package")
policy_transcript_body_matches_rule :: proc(rule, body: string) -> bool {
	if !policy_rule_valid(rule) || strings.trim_space(body) == "" do return false
	it := body
	for raw_line in strings.split_lines_iterator(&it) {
		t := strings.trim_space(raw_line)
		if t == "" do continue
		cand := policy_strip_shell_line_prefix(t)
		if policy_match_command_guard(rule, cand) do return true

		// Check inline backtick command spans (`grep -rn foo src/`).
		if strings.index_byte(t, '`') >= 0 {
			scan := t
			for {
				open := strings.index_byte(scan, '`')
				if open < 0 || open + 1 >= len(scan) do break
				after := scan[open + 1:]
				close := strings.index_byte(after, '`')
				if close < 0 do break
				span := strings.trim_space(after[:close])
				if span != "" && policy_match_command_guard(rule, policy_strip_shell_line_prefix(span)) {
					return true
				}
				scan = after[close + 1:]
			}
		}

		// Check embedded JSON `"command": "..."` tool-call payloads.
		if strings.contains(t, `"command"`) && policy_extract_json_command_match(rule, t) {
			return true
		}
	}
	return false
}

@(private = "file")
policy_rule_fts_query :: proc(rule: string) -> string {
	switch rule {
	case POLICY_RULE_PREFER_RG:
		return "grep OR egrep OR fgrep"
	case POLICY_RULE_PREFER_FD:
		return "find"
	case POLICY_RULE_TESTS_BEFORE_PUSH:
		return "git AND push"
	}
	return ""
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

// Scans Loaded memory (`USER.md`, `MEMORY.md` — trusted/user-approved non-superseded lines)
// for vetted prose directives matching built-in `command_guard` rules, queries recent 14-day
// `transcript_fts` + `session_stats` evidence (bounded SQL, zero LLM) for >= 3 violating
// sessions, and stages 7-day shadow-mode `command_guard` proposals into Inbox (NEVER auto-applied).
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

	now := now_unix > 0 ? now_unix : time.time_to_unix(time.now())
	cutoff := now - i64(POLICY_PROSE_ESCALATION_DAYS) * 86400

	for cand in candidates {
		fts_q := policy_rule_fts_query(cand.rule)
		if fts_q == "" do continue

		rule_sc, serr := scope_parse_csv_fields(cand.scope_projects, cand.scope_harnesses, cand.scope_models, context.temp_allocator)
		if serr != "" || rule_sc.invalid do continue

		sql_str := fmt.tprintf(
			"SELECT c.source_path, s.harness, s.project_root, s.model, c.body " +
			"FROM transcript_fts " +
			"JOIN chunks c ON c.rowid = transcript_fts.rowid " +
			"JOIN session_stats s ON s.source_path = c.source_path " +
			"WHERE transcript_fts MATCH ?1 AND c.kind = 'transcript' AND s.account_id = '' AND s.date_ts >= ?2 " +
			"ORDER BY s.date_ts DESC " +
			"LIMIT %d",
			POLICY_PROSE_ESCALATION_SCAN_LIMIT,
		)
		st, perr := sq.prepare(db, sql_str)
		if perr != "" || st == nil do continue

		sq.bind_text(st, 1, fts_q)
		sq.bind_int64(st, 2, cutoff)

		violating := make(map[string]bool, 16, context.temp_allocator)
		for sq.step(st) == sq.ROW {
			src_path := sq.column_text(st, 0)
			if src_path == "" || violating[src_path] do continue
			row_h := scope_normalize_harness(sq.column_text(st, 1))
			row_proj := sq.column_text(st, 2)
			row_model := sq.column_text(st, 3)
			if !scope_matches(rule_sc, row_proj, row_h, row_model) do continue
			body := sq.column_text(st, 4)
			if policy_transcript_body_matches_rule(cand.rule, body) {
				violating[strings.clone(src_path, context.temp_allocator)] = true
			}
		}
		sq.finalize(st)

		n_violating := len(violating)
		if n_violating < POLICY_PROSE_ESCALATION_MIN_SESSIONS do continue

		if rep != nil do rep.checked_clusters += 1

		sig := proposal_policy_signature(fmt.tprintf("%s:%s", POLICY_KIND_COMMAND_GUARD, cand.rule), cand.scope_key, context.temp_allocator)

		// Respect code-enforced rejection memory (fail closed on error).
		blocked, rerr := rejection_is_blocked(sig, "policy", cand.scope_key)
		if rerr != "" || blocked {
			if rep != nil do rep.skipped_rejected += 1
			continue
		}

		// Skip if any existing command_guard policy (enabled or disabled) already covers this rule + scope.
		if runtime_policy_covers_scope(POLICY_KIND_COMMAND_GUARD, cand.scope_projects, cand.scope_models, sig, cand.scope_harnesses, cand.rule) {
			if rep != nil do rep.skipped_covered += 1
			continue
		}

		// Count total recent sessions in the 14d window matching this scope for check stats.
		total_14d := 0
		if cst, cerr := sq.prepare(db, "SELECT harness, project_root, model, COUNT(*) FROM session_stats WHERE account_id = '' AND date_ts >= ?1 GROUP BY harness, project_root, model"); cerr == "" && cst != nil {
			sq.bind_int64(cst, 1, cutoff)
			for sq.step(cst) == sq.ROW {
				rh := scope_normalize_harness(sq.column_text(cst, 0))
				rp := sq.column_text(cst, 1)
				rm := sq.column_text(cst, 2)
				cnt := int(sq.column_int64(cst, 3))
				if scope_matches(rule_sc, rp, rh, rm) {
					total_14d += cnt
				}
			}
			sq.finalize(cst)
		}
		if total_14d < n_violating do total_14d = n_violating

		why := fmt.tprintf(
			"Loaded prose rule (%s) was violated in %d sessions over 14d; stage 7-day shadow guardrail.",
			cand.rule, n_violating,
		)
		summary := fmt.tprintf(
			"Shadow guardrail (7d) · %s (%s)",
			policy_rule_title(cand.rule), cand.rule,
		)
		chk_sum := fmt.tprintf(
			"Matched %d of %d recent sessions in the last 14 days; starts in 7-day shadow mode.",
			n_violating, total_14d,
		)

		_, already, sterr := pending_proposals_stage(Pending_Proposal{
			kind                 = "policy",
			signature            = sig,
			scope_key            = cand.scope_key,
			scope_projects       = cand.scope_projects,
			scope_harnesses      = cand.scope_harnesses,
			scope_models         = cand.scope_models,
			summary              = summary,
			why                  = why,
			policy_kind          = POLICY_KIND_COMMAND_GUARD,
			policy_threshold     = POLICY_GUARD_DEF_THRESHOLD,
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
