package core

// Shared Atlas runner (Self-Improving Harness v3, PR 4): the single execution slot every Atlas
// LLM run uses (on-demand Investigate, explicit /learn `review_run`, budgeted auto-investigate,
// legacy `synthesis_run`), its spawn + NDJSON harvest, provider isolation (pure text-in,
// JSON-out pi with at most one providing extension and no skills / context files / prompt
// templates / themes), daily token budget reservation, and Immediate Harness Health.
//
// Threading: the run's digest/evidence build, budget reservation and pi spawn happen on the
// run's worker thread; harvest (parse + stage) happens on the core thread from review_idle_tick.

import "base:runtime"
import "core:c"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:thread"
import "core:time"
import jg "../jsonguard"

// ---- daily token budget (<data_dir>/metrics/review-budget.json, 0600, rolling 24h) ----

SYNTH_BUDGET_SHARE_PCT :: 30

@(private = "file")
Review_Budget_Entry :: struct {
	ts:         i64,
	tokens:     int,
	session_id: string,
	kind:       string, // "" / "review" | "synthesis" | "investigate"
}

@(private = "package")
review_budget_mu: sync.Mutex

@(private = "package")
review_budget_dir_override: string

review_budget_path :: proc(allocator := context.temp_allocator) -> string {
	base := review_budget_dir_override
	if base == "" {
		if home_root != "" {
			base = strings.trim_right(home_root, "/")
		} else {
			base = strings.trim_right(data_dir(context.temp_allocator), "/")
		}
	}
	if base == "" do return ""
	return fmt.aprintf("%s/metrics/review-budget.json", strings.trim_right(base, "/"), allocator = allocator)
}

@(private = "file")
review_budget_load :: proc(path: string, now_unix: i64, allocator := context.temp_allocator) -> (out: [dynamic]Review_Budget_Entry, err: string) {
	out = make([dynamic]Review_Budget_Entry, allocator)
	if path == "" do return out, "budget path unavailable"
	raw, exists, rerr := memory_read_text_nofollow(path, context.temp_allocator)
	if rerr != "" do return out, rerr
	if !exists do return out, ""
	if len(raw) > REVIEW_BUDGET_FILE_MAX do return out, "review budget file exceeds max size"
	if strings.trim_space(raw) == "" do return out, "review budget file is empty or corrupt"

	v, perr := jg.parse_string(raw, .JSON, false, context.temp_allocator)
	if perr != nil do return out, "review budget file is corrupt JSON"
	root, rok := v.(json.Object)
	if !rok do return out, "review budget file root must be a JSON object"
	arr, aok := root["entries"].(json.Array)
	if !aok do return out, "review budget file missing entries array"

	cutoff := now_unix - 86400
	for item in arr {
		if len(out) >= REVIEW_BUDGET_MAX_RECORDS do break
		o, ok := item.(json.Object)
		if !ok do continue
		ts: i64 = 0
		#partial switch tv in o["ts"] {
		case json.Integer: ts = i64(tv)
		case json.Float:   ts = i64(tv)
		}
		toks := 0
		#partial switch kv in o["tokens"] {
		case json.Integer: toks = int(kv)
		case json.Float:   toks = int(kv)
		}
		if ts < cutoff || toks <= 0 do continue
		sid, _ := o["session_id"].(json.String)
		kind, _ := o["kind"].(json.String)
		append(&out, Review_Budget_Entry{
			ts         = ts,
			tokens     = toks,
			session_id = strings.clone(string(sid), allocator),
			kind       = strings.clone(string(kind), allocator),
		})
	}
	return out, ""
}

@(private = "file")
review_budget_save :: proc(path: string, entries: []Review_Budget_Entry) -> (ok: bool, err: string) {
	if path == "" do return false, "budget path unavailable"
	dir := filepath.dir(path)
	real_dir, derr := memory_ensure_dir_nofollow(dir)
	if derr != "" do return false, derr

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"version":1,"entries":[`)
	start := len(entries) > REVIEW_BUDGET_MAX_RECORDS ? len(entries) - REVIEW_BUDGET_MAX_RECORDS : 0
	for i in start ..< len(entries) {
		if i > start do strings.write_byte(&b, ',')
		e := entries[i]
		fmt.sbprintf(&b, `{{"ts":%d,"tokens":%d,"session_id":`, e.ts, e.tokens)
		json_quote(&b, e.session_id)
		if e.kind != "" {
			strings.write_string(&b, `,"kind":`)
			json_quote(&b, e.kind)
		}
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, "]}\n")
	return memory_write_atomic(real_dir, fmt.tprintf("%s/%s", real_dir, filepath.base(path)), strings.to_string(b))
}

review_budget_used_24h :: proc() -> (used: int, err: string) {
	sync.lock(&review_budget_mu)
	defer sync.unlock(&review_budget_mu)
	now := time.now()._nsec / 1_000_000_000
	entries, lerr := review_budget_load(review_budget_path(), now, context.temp_allocator)
	if lerr != "" do return 0, lerr
	for e in entries {
		if e.kind == "investigate" do continue
		used += e.tokens
	}
	return used, ""
}

review_budget_sessions_24h :: proc() -> int {
	sync.lock(&review_budget_mu)
	defer sync.unlock(&review_budget_mu)
	now := time.now()._nsec / 1_000_000_000
	entries, lerr := review_budget_load(review_budget_path(), now, context.temp_allocator)
	if lerr != "" do return 0
	seen := make(map[string]struct{}, len(entries), context.temp_allocator)
	for e in entries {
		if e.kind == "investigate" do continue
		sid := strings.trim_space(e.session_id)
		if sid == "" do continue
		seen[sid] = {}
	}
	return len(seen)
}

@(private = "package")
review_budget_record_kind_path :: proc(path: string, tokens: int, session_id, kind: string) -> (ok: bool, err: string) {
	if tokens <= 0 do return true, ""
	sync.lock(&review_budget_mu)
	defer sync.unlock(&review_budget_mu)
	now := time.now()._nsec / 1_000_000_000
	entries, lerr := review_budget_load(path, now, context.temp_allocator)
	if lerr != "" do return false, lerr
	append(&entries, Review_Budget_Entry{
		ts         = now,
		tokens     = tokens,
		session_id = papercut_sanitize_name(session_id),
		kind       = kind,
	})
	return review_budget_save(path, entries[:])
}

review_budget_record :: proc(tokens: int, session_id: string) -> (ok: bool, err: string) {
	if tokens <= 0 do return true, ""
	sync.lock(&review_budget_mu)
	defer sync.unlock(&review_budget_mu)
	now := time.now()._nsec / 1_000_000_000
	path := review_budget_path()
	entries, lerr := review_budget_load(path, now, context.temp_allocator)
	if lerr != "" do return false, lerr
	append(&entries, Review_Budget_Entry{
		ts         = now,
		tokens     = tokens,
		session_id = papercut_sanitize_name(session_id),
	})
	return review_budget_save(path, entries[:])
}

review_budget_has_room :: proc(estimated_tokens: int) -> (ok: bool, used, budget: int, err: string) {
	budget = review_daily_budget()
	used, err = review_budget_used_24h()
	if err != "" do return false, 0, budget, err
	if used >= budget do return false, used, budget, ""
	if estimated_tokens > 0 && used + estimated_tokens > budget do return false, used, budget, ""
	return true, used, budget, ""
}

// Worker-safe atomic budget check + reservation using a snapshotted budget_path and daily_budget.
@(private = "package")
review_budget_try_reserve_path :: proc(path: string, daily_budget, tokens: int, session_id: string) -> (ok: bool, err: string) {
	if tokens <= 0 do return true, ""
	sync.lock(&review_budget_mu)
	defer sync.unlock(&review_budget_mu)
	now := time.now()._nsec / 1_000_000_000
	entries, lerr := review_budget_load(path, now, context.temp_allocator)
	if lerr != "" do return false, lerr
	used := 0
	for e in entries {
		if e.kind == "investigate" do continue
		used += e.tokens
	}
	if used >= daily_budget || used + tokens > daily_budget {
		return false, fmt.tprintf("daily review token budget exhausted (%d/%d tokens used in last 24h)", used, daily_budget)
	}
	append(&entries, Review_Budget_Entry{
		ts         = now,
		tokens     = tokens,
		session_id = papercut_sanitize_name(session_id),
	})
	return review_budget_save(path, entries[:])
}

// Atomically reserves `tokens` ONLY when BOTH `tokens` AND `headroom_tokens` fit inside `daily_budget`.
// Used by the Human_Lessons pass so it never starves the paired Full review pass when only 1 slot remains.
@(private = "package")
review_budget_try_reserve_with_headroom :: proc(
	path: string,
	daily_budget, tokens, headroom_tokens: int,
	session_id, kind: string,
) -> (ok: bool, err: string) {
	if tokens <= 0 do return true, ""
	sync.lock(&review_budget_mu)
	defer sync.unlock(&review_budget_mu)
	now := time.now()._nsec / 1_000_000_000
	entries, lerr := review_budget_load(path, now, context.temp_allocator)
	if lerr != "" do return false, lerr
	used := 0
	for e in entries {
		if e.kind == "investigate" do continue
		used += e.tokens
	}
	if used >= daily_budget || used + tokens + max(0, headroom_tokens) > daily_budget {
		return false, fmt.tprintf("insufficient daily review budget for both passes (%d/%d tokens used in last 24h)", used, daily_budget)
	}
	append(&entries, Review_Budget_Entry{
		ts         = now,
		tokens     = tokens,
		session_id = papercut_sanitize_name(session_id),
		kind       = kind,
	})
	return review_budget_save(path, entries[:])
}

// Daily-budget headroom always left for on-demand runs when an opt-in auto-investigation reserves.
ATLAS_AUTO_INVESTIGATE_HEADROOM_TOKENS :: 25_000
ATLAS_AUTO_INVESTIGATE_PER_DAY :: 1

// Reserves budget for one opt-in background auto-investigation: refuses when one already ran in
// the rolling 24h (kind "auto_investigate"), or when the reservation would not leave
// headroom_tokens of the daily budget for on-demand runs. Atomic under review_budget_mu.
@(private = "package")
review_budget_try_reserve_auto_investigate :: proc(path: string, daily_budget, tokens, headroom_tokens: int, case_id: string) -> (ok: bool, err: string, reserved_ts: i64) {
	sync.lock(&review_budget_mu)
	defer sync.unlock(&review_budget_mu)
	now := time.now()._nsec / 1_000_000_000
	entries, lerr := review_budget_load(path, now, context.temp_allocator)
	if lerr != "" do return false, lerr, 0
	used, autos := 0, 0
	for e in entries {
		if e.kind == "auto_investigate" do autos += 1
		if e.kind == "investigate" do continue
		used += e.tokens
	}
	if autos >= ATLAS_AUTO_INVESTIGATE_PER_DAY do return false, "an auto-investigation already ran in the last 24h", 0
	if daily_budget <= 0 || used + max(tokens, 1) + max(0, headroom_tokens) > daily_budget {
		return false, fmt.tprintf("daily budget would not keep headroom for on-demand runs (%d/%d tokens used in last 24h)", used, daily_budget), 0
	}
	append(&entries, Review_Budget_Entry{ts = now, tokens = max(tokens, 1), session_id = papercut_sanitize_name(case_id), kind = "auto_investigate"})
	sok, serr := review_budget_save(path, entries[:])
	return sok, serr, sok ? now : 0
}

// Removes one reserved entry (matched by ts, session label and kind) that was never spent.
@(private = "package")
review_budget_refund_entry :: proc(path: string, ts: i64, session_id, kind: string) -> (ok: bool, err: string) {
	sync.lock(&review_budget_mu)
	defer sync.unlock(&review_budget_mu)
	entries, lerr := review_budget_load(path, time.now()._nsec / 1_000_000_000, context.temp_allocator)
	if lerr != "" do return false, lerr
	sid := papercut_sanitize_name(session_id)
	for e, i in entries {
		if e.ts == ts && e.kind == kind && e.session_id == sid {
			ordered_remove(&entries, i)
			return review_budget_save(path, entries[:])
		}
	}
	return true, ""
}

// Number of auto-investigations reserved in the rolling 24h.
@(private = "package")
review_budget_auto_investigations_24h :: proc(path: string) -> int {
	sync.lock(&review_budget_mu)
	defer sync.unlock(&review_budget_mu)
	entries, lerr := review_budget_load(path, time.now()._nsec / 1_000_000_000, context.temp_allocator)
	if lerr != "" do return ATLAS_AUTO_INVESTIGATE_PER_DAY // fail closed
	n := 0
	for e in entries do if e.kind == "auto_investigate" do n += 1
	return n
}

// Maximum 24h token budget available to cluster-backed pattern synthesis (<= 30% of daily review budget).
review_budget_synthesis_cap :: proc(daily_budget := 0) -> int {
	b := daily_budget > 0 ? daily_budget : review_daily_budget()
	return (b * SYNTH_BUDGET_SHARE_PCT) / 100
}

// Tokens spent by pattern synthesis in the rolling 24h window.
review_budget_synthesis_used_24h :: proc() -> (used: int, err: string) {
	sync.lock(&review_budget_mu)
	defer sync.unlock(&review_budget_mu)
	now := time.now()._nsec / 1_000_000_000
	entries, lerr := review_budget_load(review_budget_path(), now, context.temp_allocator)
	if lerr != "" do return 0, lerr
	for e in entries {
		if e.kind == "synthesis" do used += e.tokens
	}
	return used, ""
}

// Checks whether synthesis has room under BOTH the 30% synthesis cap and the overall 24h review budget.
review_budget_synthesis_has_room :: proc(estimated_tokens: int) -> (ok: bool, synth_used, synth_cap, total_used, total_budget: int, err: string) {
	total_budget = review_daily_budget()
	synth_cap = review_budget_synthesis_cap(total_budget)
	sync.lock(&review_budget_mu)
	now := time.now()._nsec / 1_000_000_000
	entries, lerr := review_budget_load(review_budget_path(), now, context.temp_allocator)
	sync.unlock(&review_budget_mu)
	if lerr != "" do return false, 0, synth_cap, 0, total_budget, lerr
	for e in entries {
		if e.kind == "investigate" do continue
		total_used += e.tokens
		if e.kind == "synthesis" do synth_used += e.tokens
	}
	if total_used >= total_budget || (estimated_tokens > 0 && total_used + estimated_tokens > total_budget) {
		return false, synth_used, synth_cap, total_used, total_budget, ""
	}
	if synth_used >= synth_cap || (estimated_tokens > 0 && synth_used + estimated_tokens > synth_cap) {
		return false, synth_used, synth_cap, total_used, total_budget, ""
	}
	return true, synth_used, synth_cap, total_used, total_budget, ""
}

// Worker-safe atomic budget check + reservation for pattern synthesis (<= 30% of rolling 24h budget).
@(private = "package")
review_budget_try_reserve_synthesis_path :: proc(path: string, daily_budget, tokens: int, cluster_sig: string) -> (ok: bool, err: string) {
	if tokens <= 0 do return true, ""
	sync.lock(&review_budget_mu)
	defer sync.unlock(&review_budget_mu)
	now := time.now()._nsec / 1_000_000_000
	entries, lerr := review_budget_load(path, now, context.temp_allocator)
	if lerr != "" do return false, lerr
	total_used := 0
	synth_used := 0
	for e in entries {
		if e.kind == "investigate" do continue
		total_used += e.tokens
		if e.kind == "synthesis" do synth_used += e.tokens
	}
	synth_cap := review_budget_synthesis_cap(daily_budget)
	if synth_used >= synth_cap || synth_used + tokens > synth_cap {
		return false, fmt.tprintf("synthesis 24h budget cap exhausted (%d/%d tokens used; 30%% of %d)", synth_used, synth_cap, daily_budget)
	}
	if total_used >= daily_budget || total_used + tokens > daily_budget {
		return false, fmt.tprintf("daily review token budget exhausted (%d/%d tokens used in last 24h)", total_used, daily_budget)
	}
	append(&entries, Review_Budget_Entry{
		ts         = now,
		tokens     = tokens,
		session_id = papercut_sanitize_name(cluster_sig),
		kind       = "synthesis",
	})
	return review_budget_save(path, entries[:])
}

// ---- Immediate Harness Health (structured NDJSON auth + 3-strike outcome circuit breaker) ----

ATLAS_HEALTH_FAILURE_THRESHOLD :: 3

Atlas_Runner_Error_Kind :: enum u8 {
	None,
	Auth,
	Error,
}

Atlas_Runner_Error :: struct {
	kind:    Atlas_Runner_Error_Kind,
	status:  int,
	code:    string,
	message: string,
}

Atlas_Health_Kind :: enum u8 {
	Ok,
	Auth,
	Failures,
}

Atlas_Health_Snapshot :: struct {
	paused:               bool,
	model:                string,
	auth_paused_model:    string,
	kind:                 string, // "ok" | "auth" | "failures" | "provider"
	reason:               string,
	consecutive_failures: int,
	since_ts:             i64, // unix seconds the pause began (0: not paused, or a provider error)
}

@(private = "file")
atlas_health_state: struct {
	mu:                   sync.Mutex,
	auth_paused_model:    string, // heap
	auth_paused_reason:   string, // heap
	kind:                 Atlas_Health_Kind,
	fail_model:           string, // heap
	consecutive_failures: int,
	paused_ts:            i64, // unix seconds auth_paused_model was set
}

@(private = "file")
atlas_str_has_http_auth_status :: proc(lower: string) -> (code: int, ok: bool) {
	is_id_char :: proc(c: u8) -> bool {
		return (c >= '0' && c <= '9') || (c >= 'a' && c <= 'z') || c == '-' || c == '_'
	}
	is_unit_suffix :: proc(s: string) -> bool {
		rest := strings.trim_left_space(s)
		for unit in ([]string{"ms", "msec", "msecs", "sec", "secs", "second", "seconds", "min", "mins", "minute", "minutes", "s", "kb", "mb", "gb", "b", "bytes"}) {
			if strings.has_prefix(rest, unit) {
				end := len(unit)
				if end >= len(rest) || !((rest[end] >= 'a' && rest[end] <= 'z') || (rest[end] >= '0' && rest[end] <= '9')) {
					return true
				}
			}
		}
		return false
	}
	for target, ti in ([2]string{"401", "403"}) {
		rest := lower
		off := 0
		for {
			idx := strings.index(rest, target)
			if idx < 0 do break
			abs := off + idx
			before_ok := abs == 0 || !is_id_char(lower[abs - 1])
			after_i := abs + len(target)
			after_ok := after_i >= len(lower) || !is_id_char(lower[after_i])
			if before_ok && after_ok && !is_unit_suffix(lower[after_i:]) {
				// Require either start-of-string ("401 ...") or explicit HTTP/status/auth context
				// (never generic "error") so unrelated numbers, IDs, or durations never trip.
				if abs == 0 ||
					strings.contains(lower, "http") ||
					strings.contains(lower, "status") ||
					strings.contains(lower, "unauth") ||
					strings.contains(lower, "forbid") ||
					strings.contains(lower, "auth") ||
					strings.contains(lower, "denied") ||
					strings.contains(lower, "token") ||
					strings.contains(lower, "credential") ||
					strings.contains(lower, "api_key") ||
					strings.contains(lower, "api key") ||
					strings.contains(lower, "expired") ||
					strings.contains(lower, "login") {
					return ti == 0 ? 401 : 403, true
				}
			}
			step := idx + len(target)
			rest = rest[step:]
			off += step
		}
	}
	return 0, false
}

@(private = "file")
atlas_ndjson_obj_int :: proc(o: json.Object, key: string) -> (val: int, ok: bool) {
	v, has := o[key]
	if !has do return 0, false
	#partial switch n in v {
	case json.Integer:
		return int(n), true
	case json.Float:
		return int(n), true
	case json.String:
		if parsed, pok := strconv.parse_int(strings.trim_space(string(n))); pok {
			return parsed, true
		}
	}
	return 0, false
}

@(private = "file")
atlas_ndjson_obj_str :: proc(o: json.Object, key: string) -> string {
	if s, ok := o[key].(json.String); ok {
		return strings.trim_space(string(s))
	}
	return ""
}

@(private = "file")
atlas_ndjson_code_is_auth :: proc(raw_code: string) -> bool {
	if raw_code == "" do return false
	c := strings.to_lower(strings.trim_space(raw_code), context.temp_allocator)
	for tok in ([]string{
		"authentication_error",
		"auth_error",
		"invalid_api_key",
		"unauthorized",
		"unauthenticated",
		"forbidden",
		"permission_error",
		"token_expired",
		"expired_token",
		"invalid_token",
		"invalid_grant",
		"oauth_expired",
		"oauth_error",
		"not_logged_in",
		"credentials_expired",
	}) {
		if c == tok || strings.contains(c, tok) do return true
	}
	return c == "401" || c == "403"
}

@(private = "file")
atlas_ndjson_msg_is_auth :: proc(raw_msg: string) -> bool {
	if raw_msg == "" do return false
	m := strings.to_lower(strings.trim_space(raw_msg), context.temp_allocator)
	for tok in ([]string{
		"authentication_error",
		"invalid_api_key",
		"invalid api key",
		"invalid x-api-key",
		"unauthorized",
		"unauthenticated",
		"token_expired",
		"token expired",
		"expired token",
		"invalid_token",
		"invalid token",
		"invalid_grant",
		"not logged in",
		"login required",
		"re-authenticate",
		"reauthenticate",
		"authentication failed",
		"auth failed",
		"auth expired",
		"session expired",
		"credentials expired",
	}) {
		if strings.contains(m, tok) do return true
	}
	if strings.contains(m, "oauth") &&
		(strings.contains(m, "expired") || strings.contains(m, "invalid") || strings.contains(m, "revoked") || strings.contains(m, "refresh") || strings.contains(m, "failed")) {
		return true
	}
	if _, has_http := atlas_str_has_http_auth_status(m); has_http {
		return true
	}
	return false
}

@(private = "file")
atlas_inspect_error_object :: proc(o: json.Object, nested_ok := true) -> (is_auth: bool, status: int, code, msg: string) {
	for sk in ([3]string{"status", "statusCode", "httpStatus"}) {
		if st, ok := atlas_ndjson_obj_int(o, sk); ok && st > 0 {
			status = st
			if st == 401 || st == 403 do is_auth = true
			break
		}
	}
	for ck in ([5]string{"errorCode", "code", "errorType", "reason", "error_code"}) {
		if c := atlas_ndjson_obj_str(o, ck); c != "" {
			if code == "" do code = c
			if atlas_ndjson_code_is_auth(c) do is_auth = true
		}
	}
	if !nested_ok {
		if t := atlas_ndjson_obj_str(o, "type"); t != "" && t != "error" && t != "message_end" {
			if code == "" do code = t
			if atlas_ndjson_code_is_auth(t) do is_auth = true
		}
	}
	for mk in ([4]string{"errorMessage", "message", "error", "detail"}) {
		if s := atlas_ndjson_obj_str(o, mk); s != "" {
			if msg == "" do msg = s
			if atlas_ndjson_msg_is_auth(s) do is_auth = true
		}
	}
	if nested_ok {
		if err_obj, has_nested := o["error"].(json.Object); has_nested {
			na, nst, nc, nm := atlas_inspect_error_object(err_obj, nested_ok = false)
			if na do is_auth = true
			if status == 0 && nst > 0 do status = nst
			if code == "" && nc != "" do code = nc
			if msg == "" && nm != "" do msg = nm
		}
	}
	return
}

// Classifies runner errors strictly from structured NDJSON error events (`type == "error"` and
// `type == "message_end"` with `stopReason == "error"`). Never parses arbitrary stderr text.
@(private = "package")
atlas_classify_ndjson_error :: proc(ndjson: string, allocator := context.temp_allocator) -> (res: Atlas_Runner_Error) {
	if strings.trim_space(ndjson) == "" do return {}
	best: Atlas_Runner_Error
	it := ndjson
	for line in strings.split_lines_iterator(&it) {
		t := strings.trim_space(line)
		if t == "" || t[0] != '{' do continue
		v, perr := jg.parse_string(t, .JSON, false, context.temp_allocator)
		if perr != nil do continue
		o, ok := v.(json.Object)
		if !ok do continue
		ev, _ := o["type"].(json.String)

		is_err_ev := false
		is_auth := false
		st := 0
		code := ""
		msg := ""

		if ev == "error" {
			is_err_ev = true
			is_auth, st, code, msg = atlas_inspect_error_object(o, nested_ok = true)
		} else if ev == "message_end" {
			if m, mok := o["message"].(json.Object); mok {
				stop, _ := m["stopReason"].(json.String)
				if stop == "error" {
					is_err_ev = true
					is_auth, st, code, msg = atlas_inspect_error_object(m, nested_ok = true)
					// Also inspect top-level structured error fields if message omitted them.
					ta, tst, tc, tm := atlas_inspect_error_object(o, nested_ok = true)
					if ta do is_auth = true
					if st == 0 && tst > 0 do st = tst
					if code == "" && tc != "" do code = tc
					if msg == "" && tm != "" do msg = tm
				}
			}
		}
		if !is_err_ev do continue

		cand_kind: Atlas_Runner_Error_Kind = is_auth ? .Auth : .Error
		if best.kind == .None || (best.kind != .Auth && cand_kind == .Auth) || (best.kind == cand_kind && best.message == "" && msg != "") {
			best = Atlas_Runner_Error{
				kind    = cand_kind,
				status  = st,
				code    = code,
				message = msg != "" ? msg : code,
			}
		}
	}
	if best.kind == .None do return {}
	res = Atlas_Runner_Error{
		kind    = best.kind,
		status  = best.status,
		code    = best.code != "" ? strings.clone(best.code, allocator) : "",
		message = best.message != "" ? strings.clone(best.message, allocator) : "",
	}
	return res
}

@(private = "package")
atlas_health_clear :: proc() {
	h := runtime.heap_allocator()
	sync.lock(&atlas_health_state.mu)
	delete(atlas_health_state.auth_paused_model, h)
	delete(atlas_health_state.auth_paused_reason, h)
	delete(atlas_health_state.fail_model, h)
	atlas_health_state.auth_paused_model = ""
	atlas_health_state.auth_paused_reason = ""
	atlas_health_state.fail_model = ""
	atlas_health_state.kind = .Ok
	atlas_health_state.consecutive_failures = 0
	atlas_health_state.paused_ts = 0
	sync.unlock(&atlas_health_state.mu)
}

@(private = "package")
atlas_health_clear_for_model :: proc(model: string) {
	m := strings.trim_space(model)
	if m == "" do return
	h := runtime.heap_allocator()
	sync.lock(&atlas_health_state.mu)
	if atlas_health_state.auth_paused_model == m {
		delete(atlas_health_state.auth_paused_model, h)
		delete(atlas_health_state.auth_paused_reason, h)
		atlas_health_state.auth_paused_model = ""
		atlas_health_state.auth_paused_reason = ""
		atlas_health_state.kind = .Ok
		atlas_health_state.paused_ts = 0
	}
	if atlas_health_state.fail_model == m {
		delete(atlas_health_state.fail_model, h)
		atlas_health_state.fail_model = ""
		atlas_health_state.consecutive_failures = 0
	}
	sync.unlock(&atlas_health_state.mu)
}

@(private = "package")
atlas_health_reset :: proc() {
	atlas_health_clear()
	delete(state.auth_paused_model)
	state.auth_paused_model = ""
	delete(state.review_provider_error)
	state.review_provider_error = ""
}

@(private = "package")
atlas_health_is_paused_for :: proc(model: string) -> bool {
	m := strings.trim_space(model)
	if m == "" do return false
	sync.lock(&atlas_health_state.mu)
	defer sync.unlock(&atlas_health_state.mu)
	return atlas_health_state.auth_paused_model != "" && atlas_health_state.auth_paused_model == m
}

@(private = "package")
atlas_health_snapshot :: proc(allocator := context.temp_allocator) -> (snap: Atlas_Health_Snapshot) {
	active_model := atlas_effective_model()
	if active_model == "" do active_model = investigator_effective_model()
	prov_err := pi_provider_review_error_cached(context.temp_allocator)

	sync.lock(&atlas_health_state.mu)
	apm := atlas_health_state.auth_paused_model != "" ? strings.clone(atlas_health_state.auth_paused_model, allocator) : ""
	apr := atlas_health_state.auth_paused_reason != "" ? strings.clone(atlas_health_state.auth_paused_reason, allocator) : ""
	hk := atlas_health_state.kind
	fm := atlas_health_state.fail_model != "" ? strings.clone(atlas_health_state.fail_model, context.temp_allocator) : ""
	cf := atlas_health_state.consecutive_failures
	pts := atlas_health_state.paused_ts
	sync.unlock(&atlas_health_state.mu)

	if apm != "" {
		snap.since_ts = pts
		snap.paused = true
		snap.model = strings.clone(apm, allocator)
		snap.auth_paused_model = apm
		snap.kind = hk == .Auth ? "auth" : "failures"
		if apr != "" && strings.has_prefix(apr, "Atlas paused (") {
			snap.reason = apr
		} else {
			fallback := apr != "" ? apr : (hk == .Auth ? "auth error" : "repeated failures")
			snap.reason = fmt.aprintf("Atlas paused (%s): %s", apm, fallback, allocator = allocator)
			delete(apr, allocator)
		}
		snap.consecutive_failures = fm == apm ? cf : (hk == .Auth ? max(cf, 1) : max(cf, ATLAS_HEALTH_FAILURE_THRESHOLD))
		return snap
	}
	if prov_err != "" {
		snap.paused = true
		snap.model = active_model != "" ? strings.clone(active_model, allocator) : ""
		snap.auth_paused_model = ""
		snap.kind = "provider"
		snap.reason = strings.clone(prov_err, allocator)
		snap.consecutive_failures = (fm != "" && fm == active_model) ? cf : 0
		return snap
	}
	snap.paused = false
	snap.model = active_model != "" ? strings.clone(active_model, allocator) : ""
	snap.auth_paused_model = ""
	snap.kind = "ok"
	snap.reason = ""
	snap.consecutive_failures = (fm != "" && (fm == active_model || fm == investigator_effective_model())) ? cf : 0
	return snap
}

// Records a runner outcome for Harness Health:
// - User-cancelled ("stopped") and non-executed ("skipped_*") runs are ignored.
// - 1st structured NDJSON auth error -> immediately pauses `model` with kind="auth" + warning notice.
// - 3 consecutive non-cancelled runner failures on the same model -> immediately pauses `model`
//   with kind="failures" + warning notice.
// - Any successful run ("ok" with no structured error) on `model` immediately clears pause & failure count.
@(private = "package")
atlas_health_record_outcome :: proc(model, status, ndjson_stdout, err_msg: string) {
	m := strings.trim_space(model)
	if m == "" do return
	switch status {
	case "stopped", "skipped_empty", "skipped_budget", "skipped_provider", "budget_exhausted", "step1_only":
		return
	}

	nd := atlas_classify_ndjson_error(ndjson_stdout, context.temp_allocator)
	effective_ok := status == "ok" && nd.kind == .None
	h := runtime.heap_allocator()

	if effective_ok {
		atlas_health_clear_for_model(m)
		atlas_live_state_sync()
		return
	}

	raw_detail := nd.message
	if raw_detail == "" do raw_detail = err_msg
	if raw_detail == "" do raw_detail = status
	detail := cut_utf8(memory_clean_single_line(redact_secrets(raw_detail)), 200)
	if detail == "" do detail = "runner failure"

	emit_notice := false
	notice_title := ""
	notice_body := ""

	sync.lock(&atlas_health_state.mu)
	if atlas_health_state.fail_model != m {
		delete(atlas_health_state.fail_model, h)
		atlas_health_state.fail_model = strings.clone(m, h)
		atlas_health_state.consecutive_failures = 1
	} else {
		atlas_health_state.consecutive_failures += 1
	}
	cf := atlas_health_state.consecutive_failures

	if nd.kind == .Auth {
		was_same := atlas_health_state.auth_paused_model == m && atlas_health_state.kind == .Auth
		delete(atlas_health_state.auth_paused_model, h)
		delete(atlas_health_state.auth_paused_reason, h)
		atlas_health_state.auth_paused_model = strings.clone(m, h)
		atlas_health_state.kind = .Auth
		if !was_same do atlas_health_state.paused_ts = time.time_to_unix(time.now())
		reason := fmt.tprintf("Atlas paused (%s): auth error: %s", m, detail)
		atlas_health_state.auth_paused_reason = strings.clone(reason, h)
		if !was_same {
			emit_notice = true
			notice_title = fmt.tprintf("Atlas paused: auth error on %s", m)
			notice_body = fmt.tprintf("%s. Switch model or retry in Atlas.", reason)
		}
	} else if cf >= ATLAS_HEALTH_FAILURE_THRESHOLD {
		was_same := atlas_health_state.auth_paused_model == m && atlas_health_state.kind == .Failures
		delete(atlas_health_state.auth_paused_model, h)
		delete(atlas_health_state.auth_paused_reason, h)
		atlas_health_state.auth_paused_model = strings.clone(m, h)
		atlas_health_state.kind = .Failures
		if !was_same do atlas_health_state.paused_ts = time.time_to_unix(time.now())
		reason := fmt.tprintf("Atlas paused (%s): %d consecutive failures: %s", m, cf, detail)
		atlas_health_state.auth_paused_reason = strings.clone(reason, h)
		if !was_same {
			emit_notice = true
			notice_title = fmt.tprintf("Atlas paused: %d consecutive failures on %s", cf, m)
			notice_body = fmt.tprintf("%s. Switch model or retry in Atlas.", reason)
		}
	}
	sync.unlock(&atlas_health_state.mu)

	if emit_notice {
		notify_atlas_warning("atlas-harness-health", notice_title, notice_body)
	}
	atlas_live_state_sync()
}

// Harness Health banner's Retry (spec §3.3.A): clears the pause and the cached provider error so
// the next background run tries the model again (its first auth error pauses it again at once).
// Starts no run itself. Switch Model is set_atlas_model.
Atlas_Health_Retry :: struct {}

atlas_health_retry_apply :: proc(c: Atlas_Health_Retry, caller: Caller) -> (Result, bool) {
	before := atlas_health_snapshot(context.temp_allocator)
	atlas_health_clear()
	pi_provider_clear_review_error()
	atlas_live_state_sync()
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"retried":true,"was_paused":%v,"model":`, before.paused)
	json_quote(&b, before.model)
	strings.write_string(&b, `,"kind":`)
	json_quote(&b, before.kind)
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, before.paused
}

REVIEW_RUN_TIMEOUT_DEFAULT :: 120 * time.Second
REVIEW_RUN_STDOUT_CAP :: 256 * 1024
REVIEW_RUN_STDERR_CAP :: 64 * 1024

// Overridable in tests for fast timeout verification.
review_run_timeout := REVIEW_RUN_TIMEOUT_DEFAULT

@(private = "package")
Review_Async_Run :: struct {
	kind:             Review_Run_Kind,
	clean_eligible:   bool,
	full_inventory_bytes: int,
	run_dir:          string,
	prompt_path:      string,
	summary_path:     string,
	stderr_path:      string,
	meta_path:        string,
	applied_path:     string,
	session_id:       string,
	harness:          string,
	project:          string,
	project_root:     string,
	session_model:    string,
	model:            string,
	allowed_tools:    string,
	started:          i64,
	estimated_tokens: int,
	pid:              posix.pid_t,
	out_fd:           posix.FD,
	err_fd:           posix.FD,
	th:               ^thread.Thread,
	stop_requested:   bool,   // atomic
	done:             bool,   // atomic: worker finished; core thread must harvest
	// Off-core-thread digest + spawn inputs (heap-owned, snapshotted on core thread):
	needs_digest:       bool,
	use_watermark:      bool,
	require_tool_calls: bool,
	raw_project_cwd:    string,
	transcript_path:  string,
	transcript_real:  string, // canonical transcript path for deterministic sess_<16hex> L2 refs
	prompt_file:      string,
	inventory:        string,
	pi_path:          string,
	budget_path:      string,
	watermarks_path:  string,
	daily_budget:     int,
	digest_env:       Review_Digest_Env,
	provider_env:     Pi_Provider_Env,
	worker_env_vars:  []string,
	// Written by worker before setting done = true; read by core thread on harvest:
	surfaced_skills:   []string, // heap-owned slugs surfaced/used in the session
	scanned_offset:    i64,
	digest_started_ts: i64,
	digest_hash:       string, // heap-owned
	digest_text:       string, // heap-owned (used for deterministic skill command grounding)
	stdout_raw:       string, // heap-owned
	final_status:     string, // static literal ("ok", "skipped_empty", "failed", "timeout", "stopped")
	exit_code:        int,
	finished_ts:      i64,
	timed_out:        bool,
	runner_spawned:   bool,   // true ONLY after posix_spawn succeeds (or a test LLM hook actually executes)
	json_mode:        bool,   // true ONLY when spawned with `--mode json` (NDJSON stdout)
	// Non-nil when this review slot is running cluster-backed pattern synthesis (lowest priority).
	synth_ctx:        ^Synth_Async_Context,
	// Non-nil when this review slot is running a user-requested problem investigation.
	investigate_ctx:  ^Investigate_Async_Context,
	timeout_override: time.Duration, // 0 = use review_run_timeout
	// Shared queue bookkeeping (guarded by review_runner_mu; see atlas_runner_submit):
	priority:         Atlas_Run_Priority,
	queue_key:        string, // heap-owned (kind, target) dedup key
	queue_seq:        u64,    // FIFO order within a priority
	waiters:          [dynamic]u64, // request_ids that get this run's Finished_Event (<= ATLAS_RUNNER_MAX_WAITERS)
	ndjson_oversize_dropped: bool,  // a --mode json stdout line exceeded the NDJSON caps and was dropped
	learn_turn_count: int,          // /learn: turns in the reviewed transcript (citation bound), set by the worker
}

@(private = "package")
review_runner_mu: sync.Mutex
@(private = "package")
review_run_active: bool // atomic
@(private = "file")
review_run_seq: int // atomic
@(private = "package")
review_current_run: ^Review_Async_Run

// Installs the production async Jobs-style launcher for end-of-session review runs.
// Called at production startup in serve.odin and main.odin (NOT in unit tests by default).
review_install_jobs_launcher :: proc() {
	review_launch_hook = review_jobs_launch_spec
	// Cases left "investigating" by a previous core process: their queued/running runs died with it.
	_, _ = atlas_cases_reset_stale_investigations(time.now()._nsec / 1_000_000_000)
}

@(private = "package")
review_runs_base_dir :: proc(allocator := context.temp_allocator) -> string {
	sync.lock(&review_budget_mu)
	base := review_budget_dir_override
	sync.unlock(&review_budget_mu)
	if base == "" {
		if home_root != "" {
			base = strings.trim_right(home_root, "/")
		} else {
			base = strings.trim_right(data_dir(context.temp_allocator), "/")
		}
	}
	if base == "" do return ""
	return fmt.aprintf("%s/jobs/atlas-review/runs", strings.trim_right(base, "/"), allocator = allocator)
}

@(private = "package")
review_async_run_free :: proc(r: ^Review_Async_Run) {
	if r == nil do return
	if r.th != nil {
		thread.join(r.th)
		thread.destroy(r.th)
		r.th = nil
	}
	alloc := runtime.heap_allocator()
	if r.synth_ctx != nil {
		synth_async_context_free(r.synth_ctx)
		r.synth_ctx = nil
	}
	if r.investigate_ctx != nil {
		investigate_async_context_free(r.investigate_ctx)
		r.investigate_ctx = nil
	}
	delete(r.run_dir, alloc)
	delete(r.prompt_path, alloc)
	delete(r.summary_path, alloc)
	delete(r.stderr_path, alloc)
	delete(r.meta_path, alloc)
	delete(r.applied_path, alloc)
	delete(r.session_id, alloc)
	delete(r.harness, alloc)
	delete(r.project, alloc)
	delete(r.project_root, alloc)
	delete(r.session_model, alloc)
	delete(r.model, alloc)
	delete(r.allowed_tools, alloc)
	delete(r.raw_project_cwd, alloc)
	delete(r.transcript_path, alloc)
	delete(r.transcript_real, alloc)
	delete(r.prompt_file, alloc)
	delete(r.inventory, alloc)
	delete(r.pi_path, alloc)
	delete(r.budget_path, alloc)
	delete(r.watermarks_path, alloc)
	review_digest_env_free(&r.digest_env, alloc)
	pi_provider_env_free(&r.provider_env, alloc)
	for ev in r.worker_env_vars do delete(ev, alloc)
	delete(r.worker_env_vars, alloc)
	for sk in r.surfaced_skills do delete(sk, alloc)
	delete(r.surfaced_skills, alloc)
	delete(r.digest_hash, alloc)
	delete(r.digest_text, alloc)
	delete(r.stdout_raw, alloc)
	delete(r.queue_key, alloc)
	delete(r.waiters)
	free(r, alloc)
}

@(private = "package")
review_meta_json :: proc(
	r: ^Review_Async_Run,
	status: string,
	ended: i64,
	exit_code: int,
	timed_out: bool,
	allocator := context.temp_allocator,
) -> string {
	b := strings.builder_make(allocator)
	strings.write_string(&b, `{"v":1,"job":"atlas-review","kind":"full"`)
	strings.write_string(&b, `,"status":`)
	json_quote(&b, status)
	strings.write_string(&b, `,"session_id":`); json_quote(&b, r.session_id)
	strings.write_string(&b, `,"harness":`); json_quote(&b, r.harness)
	strings.write_string(&b, `,"project":`); json_quote(&b, r.project)
	strings.write_string(&b, `,"model":`); json_quote(&b, r.model)
	strings.write_string(&b, `,"allowed_tools":`); json_quote(&b, r.allowed_tools)
	fmt.sbprintf(&b, `,"no_shell":true,"no_network":true,"started":%d,"ended":%d,"exit_code":%d,"timed_out":%v,"estimated_tokens":%d}`,
		r.started, ended, exit_code, timed_out, r.estimated_tokens)
	strings.write_byte(&b, '\n')
	return strings.to_string(b)
}

@(private = "package")
review_kill_tree :: proc(pid: posix.pid_t, sig: posix.Signal) {
	if pid <= 0 do return
	tree := make([dynamic]posix.pid_t, 0, 16, context.temp_allocator)
	proc_tree(pid, &tree)
	posix.kill(-pid, sig)
	for k in tree {
		posix.kill(k, sig)
		posix.kill(-k, sig)
	}
}

@(private = "file")
review_drain_fd :: proc(fd: posix.FD, dst: ^[dynamic]u8, cap_bytes: int) -> (closed: bool) {
	buf: [8192]u8
	for {
		n := posix.read(fd, raw_data(buf[:]), len(buf))
		if n > 0 {
			if len(dst^) < cap_bytes {
				take := min(int(n), cap_bytes - len(dst^))
				append(dst, ..buf[:take])
			}
			continue
		}
		if n == 0 do return true
		err := posix.errno()
		if err == .EINTR do continue
		if err == .EAGAIN || err == .EWOULDBLOCK do return false
		return true
	}
}

@(private = "file")
investigate_flush_ndjson_line :: proc(line_buf, dst: ^[dynamic]u8, dst_cap: int, drop_line, oversize_dropped: ^bool) {
	if !drop_line^ && len(line_buf^) > 0 && investigate_keep_ndjson_line(string(line_buf^[:])) {
		if len(dst^) + len(line_buf^) + 1 <= dst_cap {
			append(dst, ..line_buf^[:]); append(dst, '\n')
		} else {
			oversize_dropped^ = true
		}
	}
	clear(line_buf)
	drop_line^ = false
}

// Streaming NDJSON line filter for investigate runs: drops non-matching lines early from
// their prefix and applies investigate's own per-line / kept-output caps so high-thinking
// assistant message_end lines survive while dropped lines never accumulate.
@(private = "file")
investigate_drain_ndjson_fd :: proc(fd: posix.FD, line_buf, dst: ^[dynamic]u8, line_cap, dst_cap: int, drop_line, oversize_dropped: ^bool) -> (closed: bool) {
	buf: [8192]u8
	for {
		n := posix.read(fd, raw_data(buf[:]), len(buf))
		if n > 0 {
			chunk := buf[:n]
			for len(chunk) > 0 {
				nl := -1
				for b, i in chunk do if b == '\n' { nl = i; break }
				part := nl >= 0 ? chunk[:nl] : chunk
				if !drop_line^ && len(part) > 0 {
					if len(line_buf^) + len(part) > line_cap {
						if !investigate_ndjson_prefix_drop(string(line_buf^[:min(len(line_buf^), 512)])) {
							oversize_dropped^ = true
						}
						clear(line_buf); drop_line^ = true
					} else {
						append(line_buf, ..part)
						if nl < 0 && len(line_buf^) >= 64 && investigate_ndjson_prefix_drop(string(line_buf^[:min(len(line_buf^), 512)])) {
							clear(line_buf); drop_line^ = true
						}
					}
				}
				if nl >= 0 {
					investigate_flush_ndjson_line(line_buf, dst, dst_cap, drop_line, oversize_dropped)
					chunk = chunk[nl + 1:]
				} else {
					break
				}
			}
			continue
		}
		if n == 0 {
			investigate_flush_ndjson_line(line_buf, dst, dst_cap, drop_line, oversize_dropped)
			return true
		}
		err := posix.errno()
		if err == .EINTR do continue
		if err == .EAGAIN || err == .EWOULDBLOCK do return false
		investigate_flush_ndjson_line(line_buf, dst, dst_cap, drop_line, oversize_dropped)
		return true
	}
}

@(private = "package")
review_spawn_pi_process :: proc(
	pi_path, model, run_dir, prompt_path: string,
	env_vars: []string,
	json_mode := false,
	provider_ext := "",
	loc := #caller_location,
) -> (pid: posix.pid_t, out_fd, err_fd: posix.FD, err: string) {
	out_fd = -1
	err_fd = -1

	argv := review_build_pi_argv(pi_path, Review_Job_Spec{model = model}, json_mode = json_mode, provider_ext = provider_ext)
	when ODIN_TEST do test_guard_argv("review_spawn_pi_process", argv[:], loc)
	c_argv := make([]cstring, len(argv) + 1, context.temp_allocator)
	for a, i in argv do c_argv[i] = strings.clone_to_cstring(a, context.temp_allocator)

	c_env := make([]cstring, len(env_vars) + 1, context.temp_allocator)
	for e, i in env_vars do c_env[i] = strings.clone_to_cstring(e, context.temp_allocator)

	in_fd := posix.open(strings.clone_to_cstring(prompt_path, context.temp_allocator), {.NOFOLLOW, .CLOEXEC})
	out_fds: [2]posix.FD
	err_fds: [2]posix.FD
	if in_fd < 0 || posix.pipe(&out_fds) != .OK {
		if in_fd >= 0 do posix.close(in_fd)
		return 0, -1, -1, "could not open pipes for review run"
	}
	if posix.pipe(&err_fds) != .OK {
		posix.close(in_fd)
		posix.close(out_fds[0])
		posix.close(out_fds[1])
		return 0, -1, -1, "could not open stderr pipe for review run"
	}

	posix.fcntl(out_fds[0], .SETFD, i32(posix.FD_CLOEXEC))
	posix.fcntl(out_fds[1], .SETFD, i32(posix.FD_CLOEXEC))
	posix.fcntl(err_fds[0], .SETFD, i32(posix.FD_CLOEXEC))
	posix.fcntl(err_fds[1], .SETFD, i32(posix.FD_CLOEXEC))
	posix.fcntl(out_fds[0], .SETFL, posix.fcntl(out_fds[0], .GETFL) | posix.O_NONBLOCK)
	posix.fcntl(err_fds[0], .SETFL, posix.fcntl(err_fds[0], .GETFL) | posix.O_NONBLOCK)

	attr, fa: [512]u8
	posix_spawnattr_init(&attr)
	defer posix_spawnattr_destroy(&attr)
	posix_spawnattr_setflags(&attr, i16(POSIX_SPAWN_SETPGROUP | POSIX_SPAWN_CLOEXEC_DEFAULT))
	posix_spawnattr_setpgroup(&attr, 0)
	posix_spawn_file_actions_init(&fa)
	defer posix_spawn_file_actions_destroy(&fa)
	posix_spawn_file_actions_adddup2(&fa, i32(in_fd), 0)
	posix_spawn_file_actions_adddup2(&fa, i32(out_fds[1]), 1)
	posix_spawn_file_actions_adddup2(&fa, i32(err_fds[1]), 2)
	posix_spawn_file_actions_addchdir_np(&fa, strings.clone_to_cstring(run_dir, context.temp_allocator))

	spawn_pid: posix.pid_t
	sync.rw_mutex_shared_lock(&fork_lock)
	spawn_err := posix.posix_spawn(&spawn_pid, c_argv[0], &fa, &attr, raw_data(c_argv), raw_data(c_env))
	sync.rw_mutex_shared_unlock(&fork_lock)

	posix.close(in_fd)
	posix.close(out_fds[1])
	posix.close(err_fds[1])
	if spawn_err != .NONE {
		posix.close(out_fds[0])
		posix.close(err_fds[0])
		return 0, -1, -1, "could not start review pi process"
	}
	return spawn_pid, out_fds[0], err_fds[0], ""
}

@(private = "file")
review_run_worker :: proc(r: ^Review_Async_Run) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	defer sync.atomic_store(&r.done, true)

	if r.investigate_ctx != nil {
		if !investigate_worker_prepare(r) {
			return
		}
	} else if r.synth_ctx != nil {
		if !synth_worker_prepare(r) {
			return
		}
	} else if r.needs_digest {
		if !review_worker_prepare(r) {
			return
		}
	}

	stdout_buf := make([dynamic]u8, 0, 4096, runtime.heap_allocator())
	defer delete(stdout_buf)
	line_buf := make([dynamic]u8, 0, r.json_mode ? 4096 : 0, runtime.heap_allocator())
	defer delete(line_buf)
	drop_line := false
	stderr_buf := make([dynamic]u8, 0, 1024, runtime.heap_allocator())
	defer delete(stderr_buf)

	out_open := r.out_fd >= 0
	err_open := r.err_fd >= 0
	started_tick := time.tick_now()
	timed_out := false
	stopped := false
	killed := false
	exit_code := 1

	for out_open || err_open {
		if !killed {
			want_stop := sync.atomic_load(&r.stop_requested)
			run_timeout := r.timeout_override > 0 ? r.timeout_override : review_run_timeout
			over_time := run_timeout > 0 && time.tick_since(started_tick) >= run_timeout
			if want_stop || over_time {
				stopped = want_stop
				timed_out = over_time && !want_stop
				killed = true
				review_kill_tree(r.pid, .SIGTERM)
				// Short grace period for clean exit before SIGKILL.
				status_tmp: c.int
				reaped_early := false
				for _ in 0 ..< 20 {
					w := posix.waitpid(r.pid, &status_tmp, {.NOHANG})
					if w == r.pid {
						if posix.WIFEXITED(status_tmp) do exit_code = int(posix.WEXITSTATUS(status_tmp))
						else if posix.WIFSIGNALED(status_tmp) do exit_code = 128 + int(posix.WTERMSIG(status_tmp))
						r.pid = 0
						reaped_early = true
						break
					}
					time.sleep(25 * time.Millisecond)
				}
				if !reaped_early {
					review_kill_tree(r.pid, .SIGKILL)
				}
				break
			}
		}

		pfds: [2]posix.pollfd
		nfds: posix.nfds_t = 0
		out_idx := -1
		err_idx := -1
		if out_open {
			out_idx = int(nfds)
			pfds[nfds] = {fd = r.out_fd, events = {.IN}}
			nfds += 1
		}
		if err_open {
			err_idx = int(nfds)
			pfds[nfds] = {fd = r.err_fd, events = {.IN}}
			nfds += 1
		}
		pr := posix.poll(&pfds[0], nfds, 50)
		if pr < 0 {
			if posix.errno() == .EINTR do continue
			break
		}
		if pr == 0 do continue
		if out_idx >= 0 && (.IN in pfds[out_idx].revents || .HUP in pfds[out_idx].revents || .ERR in pfds[out_idx].revents) {
			done_out := r.json_mode ? investigate_drain_ndjson_fd(r.out_fd, &line_buf, &stdout_buf, INVESTIGATE_NDJSON_LINE_CAP, INVESTIGATE_STDOUT_CAP, &drop_line, &r.ndjson_oversize_dropped) : review_drain_fd(r.out_fd, &stdout_buf, REVIEW_RUN_STDOUT_CAP)
			if done_out do out_open = false
		}
		if err_idx >= 0 && (.IN in pfds[err_idx].revents || .HUP in pfds[err_idx].revents || .ERR in pfds[err_idx].revents) {
			if review_drain_fd(r.err_fd, &stderr_buf, REVIEW_RUN_STDERR_CAP) {
				err_open = false
			}
		}
	}

	if r.out_fd >= 0 {
		if out_open {
			if r.json_mode do _ = investigate_drain_ndjson_fd(r.out_fd, &line_buf, &stdout_buf, INVESTIGATE_NDJSON_LINE_CAP, INVESTIGATE_STDOUT_CAP, &drop_line, &r.ndjson_oversize_dropped)
			else do _ = review_drain_fd(r.out_fd, &stdout_buf, REVIEW_RUN_STDOUT_CAP)
		}
		if r.json_mode do investigate_flush_ndjson_line(&line_buf, &stdout_buf, INVESTIGATE_STDOUT_CAP, &drop_line, &r.ndjson_oversize_dropped)
		posix.close(r.out_fd)
		r.out_fd = -1
	}
	if r.err_fd >= 0 {
		if err_open do _ = review_drain_fd(r.err_fd, &stderr_buf, REVIEW_RUN_STDERR_CAP)
		posix.close(r.err_fd)
		r.err_fd = -1
	}

	status: c.int
	if r.pid > 0 {
		for {
			w := posix.waitpid(r.pid, &status, {})
			if w < 0 && posix.errno() == .EINTR do continue
			if w == r.pid {
				if posix.WIFEXITED(status) do exit_code = int(posix.WEXITSTATUS(status))
				else if posix.WIFSIGNALED(status) do exit_code = 128 + int(posix.WTERMSIG(status))
			}
			break
		}
		r.pid = 0
	}

	stdout_str := string(stdout_buf[:])
	summary_text := redact_secrets(stdout_str)
	stderr_text := redact_secrets(string(stderr_buf[:]))
	_, _ = memory_write_atomic(r.run_dir, r.summary_path, summary_text)
	_, _ = memory_write_atomic(r.run_dir, r.stderr_path, stderr_text)

	final_status := "ok"
	switch {
	case stopped:        final_status = "stopped"
	case timed_out:      final_status = "timeout"
	case exit_code != 0: final_status = "failed"
	}
	ended := time.now()._nsec / 1_000_000_000
	if r.investigate_ctx != nil {
		_, _ = memory_write_atomic(r.run_dir, r.meta_path, investigate_meta_json(r.investigate_ctx.has_case ? r.investigate_ctx.case_id : r.investigate_ctx.problem_id, r.model, final_status, ended, exit_code, 0, 0, 0, false, 0, "", 0, 0, stopped ? "investigation cancelled" : ""))
	} else {
		_, _ = memory_write_atomic(r.run_dir, r.meta_path, review_meta_json(r, final_status, ended, exit_code, timed_out, context.temp_allocator))
	}

	r.stdout_raw = strings.clone(stdout_str, runtime.heap_allocator())
	r.final_status = final_status
	r.exit_code = exit_code
	r.finished_ts = ended
	r.timed_out = timed_out
	// Parse + Odin-side dedup off the core thread; harvest then only routes and writes.
	if r.investigate_ctx != nil do investigate_worker_finish(r)
}

// ---- shared priority queue (replaces every "busy" refusal) ----
//
// One run executes at a time (review_current_run). Everything else waits in atlas_runner_queue,
// ordered by (priority, enqueue seq): FIFO within a priority, and a queued user run (on-demand
// Investigate, explicit /learn) always starts before queued background work (auto-investigate,
// legacy synthesis). A running run is never pre-empted. The queue is bounded
// (ATLAS_RUNNER_QUEUE_CAP); when it is full, queued background items are evicted to make room for
// a user run, and only a queue holding nothing but user runs refuses a new one.
//
// Requests are deduplicated by (kind, target) key: a second request for the same Case / session
// joins the existing item (its request_id becomes another waiter) and gets its position; a user
// request for an item queued as background promotes it to the user priority.
//
// All queue mutation (submit, harvest, dequeue, cancel) runs on the core thread under
// review_runner_mu; worker threads only touch their own run. Dequeue just starts a thread:
// every disk read, digest build, budget reservation and spawn happens on that worker.

ATLAS_RUNNER_QUEUE_CAP :: 16
ATLAS_RUNNER_MAX_WAITERS :: 8
ATLAS_RUNNER_QUEUE_FULL_MSG :: "Atlas run queue is full (16 user runs waiting); try again when one finishes"
ATLAS_RUNNER_WAITERS_FULL_MSG :: "too many requests are already waiting for this Atlas run; try again when it finishes"

// Lower value = higher priority.
Atlas_Run_Priority :: enum u8 {
	On_Demand_Investigate = 1,
	Learn                 = 2,
	Auto_Investigate      = 3,
	Synthesis             = 4,
}

@(private = "package")
atlas_run_priority_is_user :: proc(p: Atlas_Run_Priority) -> bool {
	return p == .On_Demand_Investigate || p == .Learn
}

@(private = "package")
atlas_runner_queue: [dynamic]^Review_Async_Run // guarded by review_runner_mu
@(private = "file")
atlas_runner_queue_seq: u64 // guarded by review_runner_mu
// Test hook: called on the core thread (under review_runner_mu) as each run is dequeued and started.
@(private = "package")
atlas_runner_test_on_start: proc(r: ^Review_Async_Run)

@(private = "file")
atlas_runner_queue_ensure_locked :: proc() {
	if atlas_runner_queue == nil {
		atlas_runner_queue = make([dynamic]^Review_Async_Run, 0, ATLAS_RUNNER_QUEUE_CAP, runtime.heap_allocator())
	}
}

@(private = "file")
atlas_runner_sort_queue_locked :: proc() {
	// Insertion sort: bounded (<= 16) and stable on (priority, queue_seq).
	q := atlas_runner_queue[:]
	for i in 1 ..< len(q) {
		cur := q[i]
		j := i - 1
		for j >= 0 && (q[j].priority > cur.priority || (q[j].priority == cur.priority && q[j].queue_seq > cur.queue_seq)) {
			q[j + 1] = q[j]
			j -= 1
		}
		q[j + 1] = cur
	}
}

// Adds request_id as a waiter. Returns false (never drops silently) when the run already has
// ATLAS_RUNNER_MAX_WAITERS waiters, so the caller can refuse the request instead.
@(private = "file")
atlas_runner_add_waiter :: proc(r: ^Review_Async_Run, request_id: u64) -> bool {
	if r == nil do return false
	if request_id == 0 do return true
	for w in r.waiters do if w == request_id do return true
	if len(r.waiters) >= ATLAS_RUNNER_MAX_WAITERS do return false
	if r.waiters == nil do r.waiters = make([dynamic]u64, 0, 2, runtime.heap_allocator())
	append(&r.waiters, request_id)
	return true
}

// Position of the item with `key`: 0 = running now, N >= 1 = N-th in line; found=false if absent.
@(private = "file")
atlas_runner_position_locked :: proc(key: string) -> (position: int, found: bool) {
	if key == "" do return 0, false
	if atlas_runner_is_live_current_locked(key) do return 0, true
	for q, i in atlas_runner_queue do if q.queue_key == key do return i + 1, true
	return 0, false
}

// The running item has `key` and has not been told to stop (a stopping run is never joined,
// reported or cancelled again: a new request for the same key queues a fresh run).
@(private = "file")
atlas_runner_is_live_current_locked :: proc(key: string) -> bool {
	r := review_current_run
	return r != nil && r.queue_key == key && !sync.atomic_load(&r.stop_requested)
}

// Why a queued run must not start now (re-checked on the core thread at dequeue, before any
// digest is built, evidence read or budget reserved). "" = may start.
@(private = "file")
atlas_runner_dequeue_refusal :: proc(r: ^Review_Async_Run) -> string {
	if !atlas_learning_active() do return "Atlas learning is off or paused"
	if r.priority == .Auto_Investigate { // an on-demand join promotes the priority: no auto gates then
		if !state.settings.atlas_auto_investigate do return "auto-investigation was turned off"
		if atlas_health_is_paused_for(r.model) do return "Harness Health is paused for the investigator model"
	} else if r.investigate_ctx == nil && r.synth_ctx == nil && r.needs_digest {
		if state.settings.review_disabled do return "end-of-session review is disabled"
	}
	return ""
}

// Starts the head of the queue when the slot is free. Never blocks: thread creation only.
// Items whose gates no longer hold (learning paused, auto off, health paused) are moved to
// `refused`; the caller finalizes them after releasing review_runner_mu.
@(private = "file")
atlas_runner_start_next_locked :: proc(refused: ^[dynamic]^Review_Async_Run) {
	if review_current_run != nil do return
	r: ^Review_Async_Run
	for len(atlas_runner_queue) > 0 {
		head := atlas_runner_queue[0]
		ordered_remove(&atlas_runner_queue, 0)
		if why := atlas_runner_dequeue_refusal(head); why != "" {
			log_fln("atlas runner: not starting queued run %s: %s", head.queue_key, why)
			append(refused, head)
			continue
		}
		r = head
		break
	}
	if r == nil do return
	review_current_run = r
	sync.atomic_store(&review_run_active, true)
	when ODIN_TEST { if atlas_runner_test_on_start != nil do atlas_runner_test_on_start(r) }
	r.th = thread.create_and_start_with_poly_data(r, review_run_worker)
	if r.th == nil {
		ended := time.now()._nsec / 1_000_000_000
		r.final_status, r.exit_code, r.finished_ts = "failed", -1, ended
		sync.atomic_store(&r.done, true)
	}
}

// Joins an existing queued/running item with the same key (adding request_id as a waiter and
// promoting its priority when the new request outranks it). A stopping run is never joined. An
// on-demand request promotes an auto-investigation to on-demand semantics (no auto budget gate).
// err != "" when the item already has ATLAS_RUNNER_MAX_WAITERS waiters. Core thread only.
@(private = "package")
atlas_runner_join_existing :: proc(key: string, priority: Atlas_Run_Priority, request_id: u64) -> (position: int, joined: bool, err: string) {
	if key == "" do return 0, false, ""
	_ = review_harvest_finished()
	sync.lock(&review_runner_mu)
	defer sync.unlock(&review_runner_mu)
	promote :: proc(r: ^Review_Async_Run, priority: Atlas_Run_Priority) {
		if priority == .On_Demand_Investigate && r.investigate_ctx != nil do sync.atomic_store(&r.investigate_ctx.is_auto, false)
	}
	if atlas_runner_is_live_current_locked(key) {
		if !atlas_runner_add_waiter(review_current_run, request_id) do return 0, false, ATLAS_RUNNER_WAITERS_FULL_MSG
		promote(review_current_run, priority)
		return 0, true, ""
	}
	for q in atlas_runner_queue {
		if q.queue_key != key do continue
		if !atlas_runner_add_waiter(q, request_id) do return 0, false, ATLAS_RUNNER_WAITERS_FULL_MSG
		promote(q, priority)
		if priority < q.priority do q.priority = priority
		atlas_runner_sort_queue_locked()
		pos, _ := atlas_runner_position_locked(key)
		return pos, true, ""
	}
	return 0, false, ""
}

// Whether a run other than `self` with `key` is queued or running (a re-request made while
// `self` was stopping). Core thread only.
@(private = "package")
atlas_runner_key_pending_other :: proc(key: string, self: ^Review_Async_Run) -> bool {
	if key == "" do return false
	sync.lock(&review_runner_mu)
	defer sync.unlock(&review_runner_mu)
	if review_current_run != nil && review_current_run != self && review_current_run.queue_key == key do return true
	for q in atlas_runner_queue do if q != self && q.queue_key == key do return true
	return false
}

// Finalizes runs refused at dequeue (core thread, outside review_runner_mu).
@(private = "file")
atlas_runner_finalize_refused :: proc(refused: []^Review_Async_Run) {
	for q in refused do atlas_runner_finalize_unstarted(q, "refused at dequeue")
}

// Submits a fully prepared (not yet started) run. Takes ownership of `r` in every case: on a
// dedup hit or refusal `r` is finalized/freed here and must not be used by the caller.
// Core thread only. Returns position 0 when the run started immediately.
@(private = "package")
atlas_runner_submit :: proc(r: ^Review_Async_Run, priority: Atlas_Run_Priority, key: string, request_id: u64) -> (position: int, deduped: bool, err: string) {
	if r == nil do return 0, false, "no run to submit"
	if pos, joined, jerr := atlas_runner_join_existing(key, priority, request_id); joined || jerr != "" {
		atlas_runner_finalize_unstarted(r, "deduplicated", emit = false)
		return pos, joined, jerr
	}
	refused := make([dynamic]^Review_Async_Run, 0, 2, context.temp_allocator)

	evicted: ^Review_Async_Run
	sync.lock(&review_runner_mu)
	atlas_runner_queue_ensure_locked()
	if len(atlas_runner_queue) >= ATLAS_RUNNER_QUEUE_CAP {
		victim := -1
		if atlas_run_priority_is_user(priority) {
			// Newest, lowest-priority background item goes first.
			for i := len(atlas_runner_queue) - 1; i >= 0; i -= 1 {
				if !atlas_run_priority_is_user(atlas_runner_queue[i].priority) { victim = i; break }
			}
		}
		if victim < 0 {
			sync.unlock(&review_runner_mu)
			atlas_runner_finalize_unstarted(r, "queue full", emit = false)
			return 0, false, ATLAS_RUNNER_QUEUE_FULL_MSG
		}
		evicted = atlas_runner_queue[victim]
		ordered_remove(&atlas_runner_queue, victim)
	}
	atlas_runner_queue_seq += 1
	r.priority = priority
	r.queue_seq = atlas_runner_queue_seq
	delete(r.queue_key, runtime.heap_allocator())
	r.queue_key = strings.clone(key, runtime.heap_allocator())
	_ = atlas_runner_add_waiter(r, request_id) // a fresh run has no waiters yet
	append(&atlas_runner_queue, r)
	atlas_runner_sort_queue_locked()
	atlas_runner_start_next_locked(&refused)
	if review_current_run == r {
		position = 0
	} else {
		for q, i in atlas_runner_queue do if q == r { position = i + 1; break }
	}
	sync.unlock(&review_runner_mu)
	atlas_runner_finalize_refused(refused[:])

	if evicted != nil {
		log_fln("atlas runner: queue full (%d), evicted queued background run %s", ATLAS_RUNNER_QUEUE_CAP, evicted.queue_key)
		atlas_runner_finalize_unstarted(evicted, "evicted by a user run")
	}
	atlas_live_state_sync()
	return position, false, ""
}

// Number of queued (not running) items and whether a user item is among them.
@(private = "package")
atlas_runner_queue_stats :: proc() -> (queued: int, user_queued: int, running: bool) {
	sync.lock(&review_runner_mu)
	defer sync.unlock(&review_runner_mu)
	for q in atlas_runner_queue do if atlas_run_priority_is_user(q.priority) do user_queued += 1
	return len(atlas_runner_queue), user_queued, review_current_run != nil
}

// Position for `key` (0 = running), for status replies.
@(private = "package")
atlas_runner_position :: proc(key: string) -> (position: int, found: bool) {
	sync.lock(&review_runner_mu)
	defer sync.unlock(&review_runner_mu)
	return atlas_runner_position_locked(key)
}

// Harvests a run that never started (cancelled, evicted, deduplicated, shut down) through the
// same per-kind harvest as a finished run, so its Case status / waiters are cleaned up
// identically. `emit = false` skips the per-kind harvest (dedup/refusal of a fresh run that no
// one waits on and that touched no state).
@(private = "package")
atlas_runner_finalize_unstarted :: proc(r: ^Review_Async_Run, why: string, emit := true) {
	if r == nil do return
	if !emit {
		if r.run_dir != "" {
			_ = os.remove(r.meta_path)
			_ = os.remove(r.prompt_path)
			_ = os.remove(r.run_dir)
		}
		review_async_run_free(r)
		return
	}
	ended := time.now()._nsec / 1_000_000_000
	r.final_status, r.exit_code, r.finished_ts = "stopped", 0, ended
	if r.investigate_ctx == nil && r.run_dir != "" && r.meta_path != "" {
		// /learn and synthesis harvests do not rewrite meta for a run that never started: record
		// the terminal state here so the run directory never keeps saying "running"/"queued".
		_, _ = memory_write_atomic(r.run_dir, r.meta_path, review_meta_json(r, "stopped", ended, 0, false, context.temp_allocator))
	}
	sync.atomic_store(&r.done, true)
	atlas_runner_harvest_one(r)
}

// Per-kind core-thread harvest, waiter Finished_Events, and free. Never touches the queue.
@(private = "file")
atlas_runner_harvest_one :: proc(r: ^Review_Async_Run) {
	if r.th != nil {
		thread.join(r.th)
		thread.destroy(r.th)
		r.th = nil
	}
	res: Result
	has_res := false
	if r.investigate_ctx != nil {
		res = investigate_harvest_run(r)
		has_res = true
	} else if r.synth_ctx != nil {
		synth_harvest_run(r)
	} else {
		review_harvest_run(r)
	}
	if has_res {
		for w in r.waiters do emit_event(Finished_Event{request_id = w, result = res, private = true})
	}
	review_async_run_free(r)
}

// Harvests a finished run on the core thread (joins its worker, applies its output, frees it),
// then starts the next queued run. Fast-paths via a single atomic load when idle.
review_harvest_finished :: proc() -> bool {
	if !sync.atomic_load(&review_run_active) do return false

	sync.lock(&review_runner_mu)
	r := review_current_run
	if r == nil || !sync.atomic_load(&r.done) {
		sync.unlock(&review_runner_mu)
		return false
	}
	review_current_run = nil
	sync.atomic_store(&review_run_active, false)
	sync.unlock(&review_runner_mu)

	atlas_runner_harvest_one(r)

	refused := make([dynamic]^Review_Async_Run, 0, 2, context.temp_allocator)
	sync.lock(&review_runner_mu)
	atlas_runner_start_next_locked(&refused)
	sync.unlock(&review_runner_mu)
	atlas_runner_finalize_refused(refused[:])
	atlas_live_state_sync()
	return true
}

// Cancels the item with `key`: a queued item is removed and finalized as stopped (its waiters get
// a cancelled result); the running item gets stop_requested. Core thread only.
@(private = "package")
atlas_runner_cancel_key :: proc(key: string) -> bool {
	if key == "" do return false
	removed: ^Review_Async_Run
	found := false
	sync.lock(&review_runner_mu)
	if atlas_runner_is_live_current_locked(key) {
		sync.atomic_store(&review_current_run.stop_requested, true)
		found = true
	} else {
		for q, i in atlas_runner_queue {
			if q.queue_key == key {
				removed = q
				ordered_remove(&atlas_runner_queue, i)
				found = true
				break
			}
		}
	}
	sync.unlock(&review_runner_mu)
	if removed != nil do atlas_runner_finalize_unstarted(removed, "cancelled")
	return found
}

// Request_Cancel for a waiter of an Atlas run (atlas_investigate). An explicit cancel by the
// item's last waiter cancels the item itself; a closed connection only drops the waiter (a
// run the user asked for keeps going and still stages its result).
@(private = "package")
atlas_runner_cancel_request :: proc(request_id: u64, closed: bool) -> bool {
	if request_id == 0 do return false
	cancel_key := ""
	found := false
	sync.lock(&review_runner_mu)
	drop :: proc(r: ^Review_Async_Run, id: u64) -> bool {
		for w, i in r.waiters {
			if w == id { ordered_remove(&r.waiters, i); return true }
		}
		return false
	}
	if review_current_run != nil && drop(review_current_run, request_id) {
		found = true
		if !closed && len(review_current_run.waiters) == 0 do cancel_key = strings.clone(review_current_run.queue_key, context.temp_allocator)
	} else {
		for q in atlas_runner_queue {
			if drop(q, request_id) {
				found = true
				if !closed && len(q.waiters) == 0 do cancel_key = strings.clone(q.queue_key, context.temp_allocator)
				break
			}
		}
	}
	sync.unlock(&review_runner_mu)
	if !found do return false
	// Every explicitly cancelled request gets its own Finished_Event (it left the waiter list, so
	// the run's own harvest will not answer it); a closed connection needs no reply.
	if !closed do emit_event(Finished_Event{request_id = request_id, result = fail("investigation cancelled"), private = true})
	if cancel_key != "" do _ = atlas_runner_cancel_key(cancel_key)
	return true
}

// Terminates the in-flight run cleanly (joins its worker without applying unharvested proposals),
// finalizes every queued run as stopped, and clears the legacy pending queue.
review_shutdown :: proc() {
	sync.lock(&review_runner_mu)
	r := review_current_run
	review_current_run = nil
	queued := atlas_runner_queue
	atlas_runner_queue = nil
	sync.unlock(&review_runner_mu)
	if r != nil {
		sync.atomic_store(&r.stop_requested, true)
		if r.th != nil {
			thread.join(r.th)
			thread.destroy(r.th)
			r.th = nil
		}
		if r.investigate_ctx != nil {
			res := investigate_harvest_run(r)
			for w in r.waiters do emit_event(Finished_Event{request_id = w, result = res, private = true})
		}
		review_async_run_free(r)
	}
	for q in queued do atlas_runner_finalize_unstarted(q, "shutdown")
	delete(queued)
	sync.atomic_store(&review_run_active, false)
	review_pending_clear()
}

// Learning turned off or paused (by the user or the circuit breaker): stops the running Atlas
// run and cancels every queued one. Every kind (/learn, investigations, synthesis) sends
// transcript excerpts to a model, so none may start afterwards. Core thread only.
@(private = "package")
atlas_runner_stop_learning_runs :: proc() {
	atlas_runner_cancel_where(proc(r: ^Review_Async_Run) -> bool { return true }, stop_running = true)
}

// Cancels every queued item matching `pred` (finalized as stopped, waiters answered) and, when
// stop_running, asks a matching running item to stop. Core thread only.
@(private = "package")
atlas_runner_cancel_where :: proc(pred: proc(r: ^Review_Async_Run) -> bool, stop_running := false) {
	removed := make([dynamic]^Review_Async_Run, 0, 4, context.temp_allocator)
	sync.lock(&review_runner_mu)
	if stop_running && review_current_run != nil && pred(review_current_run) {
		sync.atomic_store(&review_current_run.stop_requested, true)
	}
	for i := 0; i < len(atlas_runner_queue); {
		if pred(atlas_runner_queue[i]) {
			append(&removed, atlas_runner_queue[i])
			ordered_remove(&atlas_runner_queue, i)
		} else {
			i += 1
		}
	}
	sync.unlock(&review_runner_mu)
	for q in removed do atlas_runner_finalize_unstarted(q, "cancelled")
	if len(removed) > 0 do atlas_live_state_sync()
}

// Returns whether an Atlas run is currently executing (for unit tests and status).
@(private = "package")
review_is_running :: proc() -> bool {
	return sync.atomic_load(&review_run_active)
}

// Returns true if the shared execution slot is currently running pattern synthesis.
review_is_synthesis_running :: proc() -> bool {
	if !sync.atomic_load(&review_run_active) do return false
	sync.lock(&review_runner_mu)
	defer sync.unlock(&review_runner_mu)
	return review_current_run != nil && review_current_run.synth_ctx != nil
}

// Queues lowest-priority legacy pattern synthesis (dedup key "synthesis").
@(private = "package")
review_slot_launch_synthesis :: proc(r: ^Review_Async_Run) -> (position: int, err: string) {
	pos, _, serr := atlas_runner_submit(r, .Synthesis, "synthesis", 0)
	return pos, serr
}

// Installs an inert placeholder as the running run so tests can exercise queue ordering
// deterministically (no thread, no pi). Returns nil if a run is already executing.
@(private = "package")
atlas_runner_occupy_for_test :: proc(key := "test:occupant", priority := Atlas_Run_Priority.Learn) -> ^Review_Async_Run {
	r := new(Review_Async_Run, runtime.heap_allocator())
	r.out_fd, r.err_fd = -1, -1
	r.priority = priority
	r.queue_key = strings.clone(key, runtime.heap_allocator())
	sync.lock(&review_runner_mu)
	defer sync.unlock(&review_runner_mu)
	if review_current_run != nil {
		review_async_run_free(r)
		return nil
	}
	review_current_run = r
	sync.atomic_store(&review_run_active, true)
	return r
}

// Marks a placeholder from atlas_runner_occupy_for_test finished; the next core-thread harvest
// frees it and starts the next queued run.
@(private = "package")
atlas_runner_release_for_test :: proc(r: ^Review_Async_Run) {
	if r == nil do return
	r.final_status = "stopped"
	sync.atomic_store(&r.done, true)
}

// Snapshot of queued keys in run order (tests / diagnostics).
@(private = "package")
atlas_runner_queue_keys_for_test :: proc(allocator := context.temp_allocator) -> []string {
	sync.lock(&review_runner_mu)
	defer sync.unlock(&review_runner_mu)
	out := make([]string, len(atlas_runner_queue), allocator)
	for q, i in atlas_runner_queue do out[i] = strings.clone(q.queue_key, allocator)
	return out
}

// Waits for the active worker thread to finish WITHOUT harvesting (so tests can verify
// that review_idle_tick() performs core-thread harvesting).
@(private = "package")
review_wait_worker_done_for_test :: proc(timeout := 5 * time.Second) -> bool {
	start := time.tick_now()
	for {
		sync.lock(&review_runner_mu)
		r := review_current_run
		done := r == nil || sync.atomic_load(&r.done)
		sync.unlock(&review_runner_mu)
		if done do return true
		if time.tick_since(start) >= timeout do return false
		time.sleep(10 * time.Millisecond)
	}
}

// Waits for any active review run to complete, harvests proposals on the core thread,
// and reaps its thread (for unit tests).
@(private = "package")
review_wait_for_idle :: proc(timeout := 5 * time.Second) -> bool {
	start := time.tick_now()
	for sync.atomic_load(&review_run_active) {
		_ = review_harvest_finished()
		if !sync.atomic_load(&review_run_active) do break
		if time.tick_since(start) >= timeout do return false
		time.sleep(10 * time.Millisecond)
	}
	return !sync.atomic_load(&review_run_active)
}

// Preflight checks for the built-in review runner (runs before charging token budget).
@(private = "package")
review_launch_preflight :: proc() -> string {
	if review_effective_model() == "" {
		return REVIEW_NO_MODEL_MSG
	}
	if ODIN_TEST && state.settings.pi_path == "" {
		return JOBS_NEED_PI
	}
	if job_pi_path() == "" {
		return JOBS_NEED_PI
	}
	if pi_readonly_too_old() {
		return PI_READONLY_JOB_TOO_OLD
	}
	if review_runs_base_dir(context.temp_allocator) == "" {
		return "review runs directory unavailable"
	}
	return ""
}

// Builds pure text-in, JSON-out pi CLI arguments for Atlas runs (reviews, synthesis, investigations).
// All three pass --no-tools --no-mcp --exclude-tools mcp__* --no-extensions --no-skills
// --no-context-files --no-prompt-templates --no-themes plus at most one -e <provider_ext>.
@(private = "package")
review_build_pi_argv :: proc(pi: string, spec: Review_Job_Spec, json_mode := false, provider_ext := "") -> []string {
	argv := make([dynamic]string, context.temp_allocator)
	if json_mode {
		append(&argv, pi, "--no-session", "--mode", "json")
	} else {
		append(&argv, pi, "--no-session", "--print")
	}
	append(&argv, "--no-tools", "--no-mcp", "--exclude-tools", "mcp__*", "--no-extensions", "--no-skills", "--no-context-files", "--no-prompt-templates", "--no-themes")
	if provider_ext != "" {
		append(&argv, "-e", provider_ext)
	}
	if spec.model != "" {
		append(&argv, "--model", spec.model)
	}
	return argv[:]
}

// Snapshots all core-thread inputs in < 1 ms and launches review_run_worker to build the
// digest, check skip-if-empty, reserve budget, and spawn pi entirely off the core thread.
@(private = "package")
review_jobs_launch_async :: proc(
	session_id, harness, project_cwd, transcript_path, prompt_file: string,
	daily_budget: int,
	use_watermark := false,
	require_tool_calls := false,
	kind: Review_Run_Kind = .Full,
	clean_eligible := false,
) -> (ok: bool, position: int, err: string) {
	// Dedup by session target: a second /learn for the same transcript joins the queued/running run.
	queue_key := fmt.tprintf("learn:%s", transcript_path != "" ? transcript_path : session_id)
	if pos, joined, _ := atlas_runner_join_existing(queue_key, .Learn, 0); joined {
		return true, pos, ""
	}

	if perr := review_launch_preflight(); perr != "" {
		return false, 0, perr
	}
	pi := job_pi_path()
	runs_base := review_runs_base_dir(context.temp_allocator)
	budget_path := review_budget_path(context.temp_allocator)

	now := time.now()._nsec / 1_000_000_000
	utc := time.unix(now, 0)
	y, mo, d := time.date(utc)
	h, mi, s := time.clock(utc)
	seq := sync.atomic_add(&review_run_seq, 1) + 1
	stamp := fmt.tprintf("%04d%02d%02dT%02d%02d%02dZ-%d", y, int(mo), d, h, mi, s, seq)
	run_dir_raw := fmt.tprintf("%s/%s", runs_base, stamp)
	run_dir, derr := memory_ensure_dir_nofollow(run_dir_raw)
	if derr != "" {
		return false, 0, fmt.tprintf("cannot create review run directory: %s", derr)
	}

	alloc := runtime.heap_allocator()
	r := new(Review_Async_Run, alloc)
	r.kind = kind
	r.clean_eligible = clean_eligible
	r.run_dir = strings.clone(run_dir, alloc)
	r.prompt_path = fmt.aprintf("%s/prompt.md", run_dir, allocator = alloc)
	r.summary_path = fmt.aprintf("%s/summary.md", run_dir, allocator = alloc)
	r.stderr_path = fmt.aprintf("%s/stderr.log", run_dir, allocator = alloc)
	r.meta_path = fmt.aprintf("%s/meta.json", run_dir, allocator = alloc)
	r.applied_path = fmt.aprintf("%s/applied.json", run_dir, allocator = alloc)
	r.session_id = strings.clone(papercut_sanitize_name(session_id), alloc)
	r.harness = strings.clone(harness, alloc)
	r.project = strings.clone(memory_sanitize_tag(project_cwd != "" ? memory_project_label(project_cwd) : ""), alloc)
	if project_cwd != "" && (strings.has_prefix(project_cwd, "/") || strings.has_prefix(project_cwd, "~/")) {
		r.project_root = scope_canonical_repo_root(project_cwd, alloc)
	}
	r.model = strings.clone(review_effective_model(), alloc)
	r.allowed_tools = strings.clone(REVIEW_ALLOWED_TOOLS, alloc)
	r.started = now
	r.out_fd = -1
	r.err_fd = -1

	r.needs_digest = true
	r.use_watermark = use_watermark
	r.require_tool_calls = require_tool_calls
	r.raw_project_cwd = strings.clone(project_cwd, alloc)
	r.transcript_path = strings.clone(transcript_path, alloc)
	r.prompt_file = strings.clone(prompt_file, alloc)
	r.inventory = review_build_inventory(alloc, nil, r.project_root)
	r.pi_path = strings.clone(pi, alloc)
	r.budget_path = strings.clone(budget_path, alloc)
	r.watermarks_path = strings.clone(review_watermarks_path(context.temp_allocator), alloc)
	r.daily_budget = daily_budget
	r.digest_env = review_digest_env_capture(alloc)
	r.digest_env.from_worker = true
	r.provider_env = pi_provider_env_capture(alloc)
	r.worker_env_vars = pi_atlas_stripped_env(env_with_legacy({
		"DECKHAND_JOB=atlas-review",
		"DECKHAND_NO_TOOLS=1",
		fmt.tprintf("DECKHAND_RUN=%s", stamp),
		fmt.tprintf("DECKHAND_RUN_DIR=%s", run_dir),
	}), alloc)

	if wok, werr := memory_write_atomic(r.run_dir, r.meta_path, review_meta_json(r, "running", 0, 0, false, context.temp_allocator)); !wok {
		review_async_run_free(r)
		return false, 0, fmt.tprintf("cannot write review meta.json: %s", werr)
	}

	pos, _, serr := atlas_runner_submit(r, .Learn, queue_key, 0)
	if serr != "" do return false, 0, serr
	return true, pos, ""
}

// Production /learn launcher marker: review_install_jobs_launcher installs it as review_launch_hook,
// and review_dispatch_internal then queues the run on the shared runner (review_jobs_launch_async,
// digest + spawn on the worker thread). It never spawns on the core thread itself.
review_jobs_launch_spec :: proc(spec: Review_Job_Spec) -> (tokens_used: int, ok: bool, err: string) {
	return 0, false, "review runs are queued through review_dispatch_internal on the shared Atlas runner"
}
