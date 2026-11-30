package core

// Pi-First Typed Runtime Policies (Self-Improving Harness v2, Slice 3).
//
// Two unambiguous, deterministic loop-breaker policies (pi tabs only):
//   1. error_streak_redirect (threshold 2..10): triggers after N consecutive failing tool calls.
//   2. exact_retry_blocker   (threshold 2..5):  triggers after N consecutive identical tool calls.
//
// Security & architecture invariants:
// - Fixed, Deckhand-vetted nudge text per policy kind — NEVER user- or LLM-supplied nudge_text.
// - Strictly pi only: harnesses is fixed to ["pi"]; targeting claude or codex is refused.
// - Scoped via Artifact_Scope (projects x harnesses=["pi"] x models), fail-closed on invalid scope.
// - Always requires local user approval (.User_Here) to create/update/enable/disable.
// - Per-policy ledger entries (`policy:<id>`, Ledger_Kind.Policy) with isolated single-policy
//   snapshots so `ledger_undo` reverts ONLY that policy without touching other policies.
// - Persistent store: <data_dir>/runtime-policies.json (0600, O_NOFOLLOW, atomic rename, jsonguard, max 64).
// - Privacy-safe trigger log: <data_dir>/metrics/policy-triggers.jsonl (0600, O_NOFOLLOW, bounded
//   rotation; records only {ts, policy_id, kind, triggers_in_session, auto_paused} — zero prompt/output text).

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:path/filepath"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:time"
import jg "../jsonguard"

// ---- commands ----

Policy_List :: struct {}

Policy_Active :: struct {
	model: string `cmd:"omit"`,
}

Policy_Set :: struct {
	id:                       string,
	kind:                     string,
	enabled:                  bool   `cmd:"omit"`,
	threshold:                int    `cmd:"omit,nonneg,max=100"`,
	max_triggers_per_session: int    `cmd:"omit,nonneg,max=100"`,
	scope_projects:           string `cmd:"omit,red=bytes"`,
	scope_harnesses:          string `cmd:"omit"`,
	scope_models:             string `cmd:"omit"`,
	why:                      string `cmd:"omit,red=bytes"`,
}

Policy_Trigger_Record :: struct {
	policy_id:           string,
	triggers_in_session: int  `cmd:"omit,nonneg,max=100"`,
	auto_paused:         bool `cmd:"omit"`,
}

// ---- constants & types ----

POLICY_KIND_ERROR_STREAK :: "error_streak_redirect"
POLICY_KIND_EXACT_RETRY  :: "exact_retry_blocker"

POLICY_ERR_STREAK_MIN :: 2
POLICY_ERR_STREAK_MAX :: 10
POLICY_EXACT_RETRY_MIN :: 2
POLICY_EXACT_RETRY_MAX :: 5
POLICY_DEFAULT_THRESHOLD :: 3

POLICY_MAX_TRIGGERS_MIN :: 1
POLICY_MAX_TRIGGERS_MAX :: 10
POLICY_DEFAULT_MAX_TRIGGERS :: 3

RUNTIME_POLICIES_MAX :: 64
RUNTIME_POLICIES_MAX_BYTES :: 512 * 1024
POLICY_TRIGGERS_LOG_MAX_BYTES :: 512 * 1024
POLICY_ID_MAX :: 64
POLICY_WHY_MAX :: 240

POLICY_PI_ONLY_ERR :: "runtime policies currently support pi tabs only"

// Fixed, Deckhand-vetted nudge texts — never user- or LLM-supplied.
POLICY_NUDGE_ERROR_STREAK :: "Deckhand runtime policy (error_streak_redirect): The last several tool calls failed in a row. Pause, inspect the actual error output carefully, and try a different approach or ask the user before running another tool call."
POLICY_NUDGE_EXACT_RETRY  :: "Deckhand runtime policy (exact_retry_blocker): The exact same tool call and arguments have been repeated in a row. Stop repeating the identical call, diagnose why it is not working, and take a different step."

POLICY_NOTICE_ERROR_STREAK :: "Deckhand nudged pi (repeated failing tool calls) · Why?"
POLICY_NOTICE_EXACT_RETRY  :: "Deckhand nudged pi (repeated identical tool calls) · Why?"

Runtime_Policy :: struct {
	id:                       string,
	kind:                     string, // POLICY_KIND_ERROR_STREAK | POLICY_KIND_EXACT_RETRY
	enabled:                  bool,
	threshold:                int,
	max_triggers_per_session: int,
	scope_projects:           string, // CSV ("" = all projects)
	scope_harnesses:          string, // ALWAYS "pi"
	scope_models:             string, // CSV ("" = all models)
	why:                      string,
	created_by:               string,
	created_ts:               i64,
	updated_ts:               i64,
}

@(private = "file")
runtime_policies_mu: sync.Mutex

// In-memory per-tab trigger counts (keyed by "<tab_id>:<policy_id>") so core enforces
// max_triggers_per_session independently of the pi extension.
@(private = "file")
policy_tab_trigger_counts: map[string]int

// ---- validation & fixed metadata helpers ----

policy_kind_valid :: proc(kind: string) -> bool {
	return kind == POLICY_KIND_ERROR_STREAK || kind == POLICY_KIND_EXACT_RETRY
}

policy_kind_bounds :: proc(kind: string) -> (lo, hi: int, ok: bool) {
	switch kind {
	case POLICY_KIND_ERROR_STREAK:
		return POLICY_ERR_STREAK_MIN, POLICY_ERR_STREAK_MAX, true
	case POLICY_KIND_EXACT_RETRY:
		return POLICY_EXACT_RETRY_MIN, POLICY_EXACT_RETRY_MAX, true
	}
	return 0, 0, false
}

policy_vetted_nudge_text :: proc(kind: string) -> string {
	switch kind {
	case POLICY_KIND_ERROR_STREAK:
		return POLICY_NUDGE_ERROR_STREAK
	case POLICY_KIND_EXACT_RETRY:
		return POLICY_NUDGE_EXACT_RETRY
	}
	return ""
}

policy_transient_notice_text :: proc(kind: string) -> string {
	switch kind {
	case POLICY_KIND_ERROR_STREAK:
		return POLICY_NOTICE_ERROR_STREAK
	case POLICY_KIND_EXACT_RETRY:
		return POLICY_NOTICE_EXACT_RETRY
	}
	return ""
}

policy_id_valid :: proc(id: string) -> bool {
	if len(id) == 0 || len(id) > POLICY_ID_MAX do return false
	for i in 0 ..< len(id) {
		c := id[i]
		is_alnum := (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9')
		if i == 0 {
			if !is_alnum do return false
		} else {
			if !is_alnum && c != '_' && c != '-' do return false
		}
	}
	return true
}

policy_validate_pi_harness :: proc(raw_harnesses: string) -> (err: string) {
	t := strings.trim_space(raw_harnesses)
	if t == "" do return ""
	low := strings.to_lower(t, context.temp_allocator)
	if low != "pi" {
		return POLICY_PI_ONLY_ERR
	}
	return ""
}

policy_validate_threshold :: proc(kind: string, raw_threshold: int) -> (threshold: int, err: string) {
	lo, hi, ok := policy_kind_bounds(kind)
	if !ok do return 0, "unknown policy kind (expected error_streak_redirect or exact_retry_blocker)"
	if raw_threshold == 0 do return POLICY_DEFAULT_THRESHOLD, ""
	if raw_threshold < lo || raw_threshold > hi {
		return 0, fmt.tprintf("threshold for %s must be between %d and %d", kind, lo, hi)
	}
	return raw_threshold, ""
}

policy_validate_max_triggers :: proc(raw_max: int) -> (max_t: int, err: string) {
	if raw_max == 0 do return POLICY_DEFAULT_MAX_TRIGGERS, ""
	if raw_max < POLICY_MAX_TRIGGERS_MIN || raw_max > POLICY_MAX_TRIGGERS_MAX {
		return 0, fmt.tprintf("max_triggers_per_session must be between %d and %d", POLICY_MAX_TRIGGERS_MIN, POLICY_MAX_TRIGGERS_MAX)
	}
	return raw_max, ""
}

// ---- paths ----

runtime_policies_data_dir :: proc(allocator := context.temp_allocator) -> string {
	if home_root != "" do return strings.trim_right(home_root, "/")
	return strings.trim_right(data_dir(allocator), "/")
}

runtime_policies_path :: proc(allocator := context.temp_allocator) -> string {
	d := runtime_policies_data_dir(context.temp_allocator)
	if d == "" do return ""
	return fmt.aprintf("%s/runtime-policies.json", d, allocator = allocator)
}

policy_triggers_log_path :: proc(allocator := context.temp_allocator) -> string {
	mdir := skills_metrics_dir(context.temp_allocator)
	if mdir == "" do return ""
	return fmt.aprintf("%s/policy-triggers.jsonl", mdir, allocator = allocator)
}

// ---- single-policy JSON serialization (for store & per-policy ledger snapshots) ----

@(private = "file")
runtime_policy_write_json :: proc(b: ^strings.Builder, p: Runtime_Policy, include_nudge := false) {
	strings.write_string(b, `{"id":`); json_quote(b, p.id)
	strings.write_string(b, `,"kind":`); json_quote(b, p.kind)
	fmt.sbprintf(b, `,"enabled":%v,"threshold":%d,"max_triggers_per_session":%d`, p.enabled, p.threshold, p.max_triggers_per_session)
	strings.write_string(b, `,"scope_projects":`); json_quote(b, p.scope_projects)
	strings.write_string(b, `,"scope_harnesses":"pi"`)
	strings.write_string(b, `,"scope_models":`); json_quote(b, p.scope_models)
	strings.write_string(b, `,"why":`); json_quote(b, p.why)
	strings.write_string(b, `,"created_by":`); json_quote(b, p.created_by)
	fmt.sbprintf(b, `,"created_ts":%d,"updated_ts":%d`, p.created_ts, p.updated_ts)
	if include_nudge {
		strings.write_string(b, `,"nudge_text":`); json_quote(b, policy_vetted_nudge_text(p.kind))
	}
	strings.write_byte(b, '}')
}

@(private = "file")
runtime_policy_parse_obj :: proc(o: json.Object, allocator := context.temp_allocator) -> (p: Runtime_Policy, ok: bool) {
	str_of :: proc(o: json.Object, k: string, alloc: runtime.Allocator) -> string {
		if s, sok := o[k].(json.String); sok do return strings.clone(string(s), alloc)
		return ""
	}
	int_of :: proc(o: json.Object, k: string) -> int {
		#partial switch v in o[k] {
		case json.Integer: return int(v)
		case json.Float:   return int(v)
		}
		return 0
	}
	i64_of :: proc(o: json.Object, k: string) -> i64 {
		#partial switch v in o[k] {
		case json.Integer: return i64(v)
		case json.Float:   return i64(v)
		}
		return 0
	}

	id := str_of(o, "id", context.temp_allocator)
	kind := str_of(o, "kind", context.temp_allocator)
	if !policy_id_valid(id) || !policy_kind_valid(kind) do return {}, false

	thresh, terr := policy_validate_threshold(kind, int_of(o, "threshold"))
	if terr != "" do return {}, false
	max_t, merr := policy_validate_max_triggers(int_of(o, "max_triggers_per_session"))
	if merr != "" do return {}, false

	en := false
	if b, bok := o["enabled"].(json.Boolean); bok do en = bool(b)

	// Fail closed: reject non-pi harness or invalid scope stored on disk.
	sh := str_of(o, "scope_harnesses", context.temp_allocator)
	if policy_validate_pi_harness(sh) != "" do return {}, false
	sp := str_of(o, "scope_projects", context.temp_allocator)
	sm := str_of(o, "scope_models", context.temp_allocator)
	if _, serr := scope_parse_csv_fields(sp, "pi", sm, context.temp_allocator); serr != "" {
		return {}, false
	}

	return Runtime_Policy{
		id                       = strings.clone(id, allocator),
		kind                     = strings.clone(kind, allocator),
		enabled                  = en,
		threshold                = thresh,
		max_triggers_per_session = max_t,
		scope_projects           = strings.clone(sp, allocator),
		scope_harnesses          = strings.clone("pi", allocator),
		scope_models             = strings.clone(sm, allocator),
		why                      = str_of(o, "why", allocator),
		created_by               = str_of(o, "created_by", allocator),
		created_ts               = i64_of(o, "created_ts"),
		updated_ts               = i64_of(o, "updated_ts"),
	}, true
}

// ---- store persistence (0600, O_NOFOLLOW, atomic rename, jsonguard) ----

@(private = "file")
runtime_policies_load_locked :: proc(allocator := context.temp_allocator, strict := false) -> (policies: [dynamic]Runtime_Policy, err: string) {
	policies = make([dynamic]Runtime_Policy, allocator)
	path := runtime_policies_path(context.temp_allocator)
	if path == "" do return policies, "data directory unavailable"

	raw, exists, rerr := memory_read_text_nofollow(path, context.temp_allocator)
	if rerr != "" do return policies, rerr
	if !exists || strings.trim_space(raw) == "" do return policies, ""
	if len(raw) > RUNTIME_POLICIES_MAX_BYTES do return policies, "runtime-policies.json exceeds max size"

	v, perr := jg.parse_string(raw, .JSON, false, context.temp_allocator)
	if perr != nil do return policies, "runtime-policies.json is corrupt JSON"
	root, rok := v.(json.Object)
	if !rok do return policies, "runtime-policies.json root must be a JSON object"
	arr, aok := root["policies"].(json.Array)
	if !aok do return policies, "runtime-policies.json missing policies array"

	if strict && len(arr) > RUNTIME_POLICIES_MAX {
		return policies, "runtime-policies.json exceeds max policy count; refusing to overwrite"
	}

	for item in arr {
		if len(policies) >= RUNTIME_POLICIES_MAX do break
		o, ok := item.(json.Object)
		if !ok {
			if strict do return policies, "runtime-policies.json contains an unknown or invalid policy entry; refusing to overwrite"
			continue
		}
		p, pok := runtime_policy_parse_obj(o, allocator)
		if !pok {
			if strict do return policies, "runtime-policies.json contains an unknown or invalid policy entry; refusing to overwrite"
			continue
		}
		append(&policies, p)
	}
	return policies, ""
}

@(private = "file")
runtime_policies_save_locked :: proc(policies: []Runtime_Policy) -> (ok: bool, err: string) {
	path := runtime_policies_path(context.temp_allocator)
	if path == "" do return false, "data directory unavailable"
	dir := filepath.dir(path)
	real_dir, derr := memory_ensure_dir_nofollow(dir)
	if derr != "" do return false, derr

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"version":1,"policies":[`)
	limit := min(len(policies), RUNTIME_POLICIES_MAX)
	for i in 0 ..< limit {
		if i > 0 do strings.write_byte(&b, ',')
		runtime_policy_write_json(&b, policies[i])
	}
	strings.write_string(&b, "]}\n")
	return memory_write_atomic(real_dir, fmt.tprintf("%s/%s", real_dir, filepath.base(path)), strings.to_string(b))
}

// ---- per-policy ledger snapshot & restore hooks (called by ledger.odin) ----

@(private = "package")
runtime_policy_current_snapshot_json :: proc(policy_id: string, allocator := context.temp_allocator) -> (snap: string, err: string) {
	sync.lock(&runtime_policies_mu)
	defer sync.unlock(&runtime_policies_mu)

	policies, lerr := runtime_policies_load_locked(context.temp_allocator)
	if lerr != "" do return "", lerr
	for p in policies {
		if p.id == policy_id {
			b := strings.builder_make(allocator)
			runtime_policy_write_json(&b, p)
			return strings.to_string(b), ""
		}
	}
	return strings.clone(`{"absent":true}`, allocator), ""
}

@(private = "file")
runtime_policy_parse_snapshot_json :: proc(snap_json: string, allocator := context.temp_allocator) -> (p: Runtime_Policy, absent: bool, err: string) {
	v, perr := jg.parse_string(snap_json, .JSON, false, context.temp_allocator)
	if perr != nil do return {}, false, "policy backup snapshot is corrupt JSON"
	o, ok := v.(json.Object)
	if !ok do return {}, false, "policy backup snapshot must be a JSON object"
	if ab, aok := o["absent"].(json.Boolean); aok && bool(ab) {
		return {}, true, ""
	}
	parsed, pok := runtime_policy_parse_obj(o, allocator)
	if !pok do return {}, false, "policy backup snapshot is invalid"
	return parsed, false, ""
}

// Restores ONLY `policy_id` in runtime-policies.json from its isolated per-policy ledger
// snapshot, leaving every other policy untouched.
@(private = "package")
runtime_policy_restore_snapshot :: proc(policy_id, snap_json: string) -> (ok: bool, err: string) {
	if !policy_id_valid(policy_id) do return false, "invalid policy id"
	restored, absent, perr := runtime_policy_parse_snapshot_json(snap_json, context.temp_allocator)
	if perr != "" do return false, perr
	if !absent && restored.id != policy_id {
		return false, "policy backup snapshot id mismatch"
	}

	sync.lock(&runtime_policies_mu)
	defer sync.unlock(&runtime_policies_mu)

	policies, lerr := runtime_policies_load_locked(context.temp_allocator, strict = true)
	if lerr != "" do return false, lerr

	idx := -1
	for p, i in policies {
		if p.id == policy_id {
			idx = i
			break
		}
	}

	if absent {
		if idx >= 0 {
			ordered_remove(&policies, idx)
		}
	} else {
		if idx >= 0 {
			policies[idx] = restored
		} else {
			if len(policies) >= RUNTIME_POLICIES_MAX do return false, "runtime policy limit reached"
			append(&policies, restored)
		}
	}

	return runtime_policies_save_locked(policies[:])
}

// ---- scope coverage helper (used by policy_check.odin cluster suggester) ----

@(private = "package")
runtime_policy_covers_scope :: proc(kind, project_root, model: string, policy_id := "") -> bool {
	sync.lock(&runtime_policies_mu)
	defer sync.unlock(&runtime_policies_mu)

	policies, lerr := runtime_policies_load_locked(context.temp_allocator)
	if lerr != "" do return true // fail closed on unreadable store
	for p in policies {
		// Any existing policy (enabled OR disabled) matching id or covering (kind, scope)
		// suppresses re-suggestion so disabling or tuning a policy never gets overwritten.
		if policy_id != "" && p.id == policy_id do return true
		if p.kind != kind do continue
		sc, serr := scope_parse_csv_fields(p.scope_projects, "pi", p.scope_models, context.temp_allocator)
		if serr != "" || sc.invalid do continue
		if scope_matches(sc, project_root, "pi", model) do return true
	}
	return false
}

// ---- core internal setter (used by Policy_Set and Proposal_Approve) ----

@(private = "package")
policy_set_internal :: proc(
	id: string,
	kind: string,
	enabled: bool,
	raw_threshold: int,
	raw_max_triggers: int,
	scope_projects: string,
	scope_harnesses: string,
	scope_models: string,
	why: string,
	who: string,
	allocator := context.temp_allocator,
) -> (saved: Runtime_Policy, err: string) {
	pid := strings.trim_space(id)
	if !policy_id_valid(pid) {
		return {}, "policy id must match [a-z0-9][a-z0-9_-]{0,63}"
	}
	k := strings.trim_space(kind)
	if !policy_kind_valid(k) {
		return {}, "unknown policy kind (expected error_streak_redirect or exact_retry_blocker)"
	}
	if herr := policy_validate_pi_harness(scope_harnesses); herr != "" {
		return {}, herr
	}
	thresh, terr := policy_validate_threshold(k, raw_threshold)
	if terr != "" do return {}, terr
	max_t, merr := policy_validate_max_triggers(raw_max_triggers)
	if merr != "" do return {}, merr

	// Validate combined scope (fail closed on any invalid axis token).
	sc, serr := scope_parse_csv_fields(scope_projects, "pi", scope_models, context.temp_allocator)
	if serr != "" || sc.invalid {
		return {}, serr != "" ? serr : "invalid policy scope"
	}
	norm_projects := strings.join(sc.projects, ", ", context.temp_allocator)
	norm_models := strings.join(sc.models, ", ", context.temp_allocator)
	clean_why := cut_utf8(redact_secrets(strings.trim_space(one_line(why, context.temp_allocator))), POLICY_WHY_MAX)
	actor := strings.trim_space(who)
	if actor == "" do actor = "user"
	now := time.time_to_unix(time.now())

	before_json := `{"absent":true}`
	after_json := ""
	store_path := runtime_policies_path(context.temp_allocator)
	existed := false

	{
		sync.lock(&runtime_policies_mu)
		defer sync.unlock(&runtime_policies_mu)

		policies, lerr := runtime_policies_load_locked(context.temp_allocator, strict = true)
		if lerr != "" do return {}, lerr

		idx := -1
		for p, i in policies {
			if p.id == pid {
				idx = i
				break
			}
		}

		np := Runtime_Policy{
			id                       = pid,
			kind                     = k,
			enabled                  = enabled,
			threshold                = thresh,
			max_triggers_per_session = max_t,
			scope_projects           = norm_projects,
			scope_harnesses          = "pi",
			scope_models             = norm_models,
			why                      = clean_why,
			created_by               = actor,
			created_ts               = now,
			updated_ts               = now,
		}

		if idx >= 0 {
			existed = true
			old_b := strings.builder_make(context.temp_allocator)
			runtime_policy_write_json(&old_b, policies[idx])
			before_json = strings.to_string(old_b)
			np.created_by = policies[idx].created_by != "" ? policies[idx].created_by : actor
			np.created_ts = policies[idx].created_ts > 0 ? policies[idx].created_ts : now
			policies[idx] = np
		} else {
			if len(policies) >= RUNTIME_POLICIES_MAX {
				return {}, fmt.tprintf("runtime policy limit reached (max %d)", RUNTIME_POLICIES_MAX)
			}
			append(&policies, np)
		}

		new_b := strings.builder_make(context.temp_allocator)
		runtime_policy_write_json(&new_b, np)
		after_json = strings.to_string(new_b)

		wok, werr := runtime_policies_save_locked(policies[:])
		if !wok do return {}, werr

		saved = Runtime_Policy{
			id                       = strings.clone(np.id, allocator),
			kind                     = strings.clone(np.kind, allocator),
			enabled                  = np.enabled,
			threshold                = np.threshold,
			max_triggers_per_session = np.max_triggers_per_session,
			scope_projects           = strings.clone(np.scope_projects, allocator),
			scope_harnesses          = strings.clone("pi", allocator),
			scope_models             = strings.clone(np.scope_models, allocator),
			why                      = strings.clone(np.why, allocator),
			created_by               = strings.clone(np.created_by, allocator),
			created_ts               = np.created_ts,
			updated_ts               = np.updated_ts,
		}
	}

	diff_summary := fmt.tprintf("%s policy %s (%s, threshold=%d, enabled=%v)", existed ? "updated" : "created", pid, k, thresh, enabled)
	_, lok, lerr := ledger_record_policy_snapshot(pid, store_path, before_json, after_json, actor, clean_why, diff_summary)
	if !lok {
		// Roll back policy on ledger failure so ledger provenance never drifts.
		_, _ = runtime_policy_restore_snapshot(pid, before_json)
		return {}, fmt.tprintf("failed to record policy in ledger: %s", lerr)
	}

	return saved, ""
}

// ---- privacy-safe trigger log (0600, O_NOFOLLOW, bounded rotation) ----

@(private = "file")
policy_triggers_append_jsonl :: proc(policy_id, kind: string, triggers_in_session: int, auto_paused: bool) -> (ok: bool, err: string) {
	path := policy_triggers_log_path(context.temp_allocator)
	if path == "" do return false, "metrics directory unavailable"
	dir := filepath.dir(path)
	real_dir, derr := memory_ensure_dir_nofollow(dir)
	if derr != "" do return false, derr

	real_path := fmt.tprintf("%s/%s", real_dir, filepath.base(path))
	cpath := strings.clone_to_cstring(real_path, context.temp_allocator)

	// Bounded rotation: if log exceeds POLICY_TRIGGERS_LOG_MAX_BYTES, rotate to .1 (overwriting old .1).
	st: posix.stat_t
	if posix.lstat(cpath, &st) == .OK {
		if !posix.S_ISREG(st.st_mode) do return false, "policy-triggers.jsonl is not a regular file"
		if i64(st.st_size) >= POLICY_TRIGGERS_LOG_MAX_BYTES {
			rot := strings.clone_to_cstring(fmt.tprintf("%s.1", real_path), context.temp_allocator)
			_ = posix.rename(cpath, rot)
		}
	}

	fd := posix.open(cpath, {.WRONLY, .CREAT, .APPEND, .NOFOLLOW, .CLOEXEC}, {.IRUSR, .IWUSR})
	if fd < 0 {
		return false, fmt.tprintf("cannot open policy-triggers.jsonl: %s", posix.strerror(posix.errno()))
	}
	defer posix.close(fd)

	fst: posix.stat_t
	if posix.fstat(fd, &fst) != .OK || !posix.S_ISREG(fst.st_mode) {
		return false, "policy-triggers.jsonl is not a regular file"
	}

	now := time.time_to_unix(time.now())
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"ts":%d,"policy_id":`, now)
	json_quote(&b, policy_id)
	strings.write_string(&b, `,"kind":`)
	json_quote(&b, kind)
	fmt.sbprintf(&b, `,"triggers_in_session":%d,"auto_paused":%v}}`, triggers_in_session, auto_paused)
	strings.write_byte(&b, '\n')

	data := transmute([]u8)strings.to_string(b)
	written := 0
	for written < len(data) {
		n := posix.write(fd, &data[written], uint(len(data)) - uint(written))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return false, "failed to append policy trigger log"
		}
		written += int(n)
	}
	return true, ""
}

// ---- per-tab cleanup & transient notice helpers ----

@(private = "package")
runtime_policy_clear_tab :: proc(tab_id: u64) {
	if tab_id == 0 do return
	prefix := fmt.tprintf("%d:", tab_id)
	sync.lock(&runtime_policies_mu)
	defer sync.unlock(&runtime_policies_mu)
	to_del := make([dynamic]string, context.temp_allocator)
	for k in policy_tab_trigger_counts {
		if strings.has_prefix(k, prefix) do append(&to_del, k)
	}
	for k in to_del {
		delete_key(&policy_tab_trigger_counts, k)
		delete(k)
	}
}

@(private = "package")
tab_clear_nudge_notice :: proc(tab: ^Tab) -> bool {
	if tab == nil || tab.nudge_notice == "" do return false
	delete(tab.nudge_notice)
	tab.nudge_notice = ""
	return true
}

@(private = "package")
tab_set_nudge_notice :: proc(tab: ^Tab, notice: string) {
	if tab == nil do return
	delete(tab.nudge_notice)
	tab.nudge_notice = notice != "" ? strings.clone(notice) : ""
}

// Resets in-memory per-tab trigger counters (for unit tests).
@(private = "package")
runtime_policies_reset_tab_counts :: proc() {
	sync.lock(&runtime_policies_mu)
	defer sync.unlock(&runtime_policies_mu)
	for k in policy_tab_trigger_counts do delete(k)
	delete(policy_tab_trigger_counts)
	policy_tab_trigger_counts = {}
}

// ---- command handlers ----

policy_list_apply :: proc(c: Policy_List, caller: Caller) -> (Result, bool) {
	sync.lock(&runtime_policies_mu)
	policies, lerr := runtime_policies_load_locked(context.temp_allocator)
	sync.unlock(&runtime_policies_mu)
	if lerr != "" do return fail(lerr), false

	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"count":%d,"policies":[`, len(policies))
	for p, i in policies {
		if i > 0 do strings.write_byte(&b, ',')
		runtime_policy_write_json(&b, p, include_nudge = true)
	}
	strings.write_string(&b, `]}`)
	return {ok = true, data = strings.to_string(b)}, false
}

policy_active_apply :: proc(c: Policy_Active, caller: Caller) -> (Result, bool) {
	// Non-pi panel callers (e.g. Claude Code / Codex tabs) always receive an empty list.
	if caller.kind == .Panel && caller.claude {
		return {ok = true, data = `{"policies":[]}`}, false
	}

	caller_scope := scope_resolve_caller(caller, 0, "", c.model)
	// Prefer explicit model parameter when supplied by pi (e.g. mid-session model switch).
	eff_model := strings.trim_space(c.model)
	if eff_model == "" do eff_model = caller_scope.model

	// Strictly pi only: non-pi callers receive an empty list.
	if caller_scope.harness != "pi" {
		return {ok = true, data = `{"policies":[]}`}, false
	}

	sync.lock(&runtime_policies_mu)
	policies, lerr := runtime_policies_load_locked(context.temp_allocator)
	sync.unlock(&runtime_policies_mu)
	if lerr != "" do return fail(lerr), false

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"policies":[`)
	written := 0
	for p in policies {
		if !p.enabled do continue
		sc, serr := scope_parse_csv_fields(p.scope_projects, "pi", p.scope_models, context.temp_allocator)
		if serr != "" || sc.invalid do continue
		if !scope_matches(sc, caller_scope.project_root, "pi", eff_model) do continue
		if written > 0 do strings.write_byte(&b, ',')
		written += 1
		strings.write_string(&b, `{"id":`); json_quote(&b, p.id)
		strings.write_string(&b, `,"kind":`); json_quote(&b, p.kind)
		fmt.sbprintf(&b, `,"threshold":%d,"max_triggers_per_session":%d`, p.threshold, p.max_triggers_per_session)
		strings.write_string(&b, `,"nudge_text":`); json_quote(&b, policy_vetted_nudge_text(p.kind))
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, `]}`)
	return {ok = true, data = strings.to_string(b)}, false
}

policy_set_apply :: proc(c: Policy_Set, caller: Caller) -> (Result, bool) {
	if !memory_is_local_user(caller) {
		return fail("policy_set requires the local user"), false
	}
	actor := caller_from_web(caller) ? "user (web)" : "user"
	saved, err := policy_set_internal(
		id = c.id,
		kind = c.kind,
		enabled = c.enabled,
		raw_threshold = c.threshold,
		raw_max_triggers = c.max_triggers_per_session,
		scope_projects = c.scope_projects,
		scope_harnesses = c.scope_harnesses,
		scope_models = c.scope_models,
		why = c.why,
		who = actor,
		allocator = context.temp_allocator,
	)
	if err != "" do return fail(err), false

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"policy":`)
	runtime_policy_write_json(&b, saved, include_nudge = true)
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, false
}

policy_trigger_record_apply :: proc(c: Policy_Trigger_Record, caller: Caller) -> (Result, bool) {
	if caller.kind != .Panel || caller.claude || caller.tab_id == 0 {
		return fail("policy_trigger_record is only allowed from a pi tab"), false
	}
	s, tab, _ := find_tab(caller.tab_id)
	if tab == nil {
		return fail("calling tab not found"), false
	}
	if _, is_pi := tab.kind.(Pi_Tab); !is_pi {
		return fail(POLICY_PI_ONLY_ERR), false
	}

	pid := strings.trim_space(c.policy_id)
	if !policy_id_valid(pid) {
		return fail("invalid policy_id"), false
	}

	// Verify policy exists and is currently enabled.
	pol: Runtime_Policy
	found := false
	{
		sync.lock(&runtime_policies_mu)
		policies, lerr := runtime_policies_load_locked(context.temp_allocator)
		sync.unlock(&runtime_policies_mu)
		if lerr != "" do return fail(lerr), false
		for p in policies {
			if p.id == pid {
				pol = p
				found = true
				break
			}
		}
	}
	if !found || !pol.enabled {
		return fail("active runtime policy not found"), false
	}

	// Enforce per-tab, per-pi-session trigger bound on the core side so `/new` or a
	// session switch in the same tab cleanly resets trigger counting.
	sess_id := s != nil ? s.pi_session_id : ""
	count_key := fmt.tprintf("%d:%s:%s", caller.tab_id, sess_id, pid)
	triggers_now := 0
	auto_paused := false
	capped := false
	{
		sync.lock(&runtime_policies_mu)
		cur := policy_tab_trigger_counts[count_key]
		if cur >= pol.max_triggers_per_session {
			triggers_now = cur
			auto_paused = true
			capped = true
		} else {
			cur += 1
			if cur < c.triggers_in_session && c.triggers_in_session <= pol.max_triggers_per_session {
				cur = c.triggers_in_session
			}
			if _, exists := policy_tab_trigger_counts[count_key]; exists {
				policy_tab_trigger_counts[count_key] = cur
			} else {
				policy_tab_trigger_counts[strings.clone(count_key)] = cur
			}
			triggers_now = cur
			auto_paused = c.auto_paused || cur >= pol.max_triggers_per_session
		}
		sync.unlock(&runtime_policies_mu)
	}

	if !capped {
		if lok, lerr := policy_triggers_append_jsonl(pol.id, pol.kind, triggers_now, auto_paused); !lok {
			return fail(lerr), false
		}
	}

	notice := policy_transient_notice_text(pol.kind)
	tab_set_nudge_notice(tab, notice)

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"recorded":true,"policy_id":`); json_quote(&b, pol.id)
	strings.write_string(&b, `,"kind":`); json_quote(&b, pol.kind)
	fmt.sbprintf(&b, `,"triggers_in_session":%d,"auto_paused":%v,"notice":`, triggers_now, auto_paused)
	json_quote(&b, notice)
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, true
}
