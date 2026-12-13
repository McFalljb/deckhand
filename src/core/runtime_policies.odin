package core

// Cross-Harness Typed Runtime Policies, Vetted Command Guardrails & 7-Day Shadow Mode.
//
// Three unambiguous, deterministic policies across pi, Claude Code, and Codex tabs:
//   1. error_streak_redirect (threshold 2..10): triggers after N consecutive failing tool calls.
//   2. exact_retry_blocker   (threshold 2..5):  triggers after N consecutive identical tool calls.
//   3. command_guard         (threshold 1..10, default 1): deterministic shell command matcher
//      for fixed Deckhand-vetted rules (prefer_rg_over_grep, prefer_fd_over_find,
//      require_tests_before_push, no_foreground_sleep).
//
// Security & architecture invariants:
// - Fixed, Deckhand-vetted rules and nudge text — NEVER arbitrary user- or LLM-supplied regex/nudge_text.
// - Scoped via Artifact_Scope (projects x harnesses[pi|claude|codex] x models), fail-closed on invalid scope.
// - Always requires local user approval (.User_Here) to create/update/enable/disable.
// - 7-day Shadow Mode: when shadow_mode && (shadow_until_ts == 0 || now < shadow_until_ts),
//   evaluators log {shadow: true} to policy-triggers.jsonl WITHOUT nudging/blocking the agent.
// - Per-policy ledger entries (`policy:<id>`, Ledger_Kind.Policy) with isolated single-policy
//   snapshots so `ledger_undo` reverts ONLY that policy without touching other policies.
// - Persistent store: <data_dir>/runtime-policies.json (0600, O_NOFOLLOW, atomic rename, jsonguard, max 64).
// - Privacy-safe trigger log: <data_dir>/metrics/policy-triggers.jsonl (0600, O_NOFOLLOW, bounded
//   rotation; records only {ts, policy_id, kind, triggers_in_session, auto_paused, shadow} — zero prompt/output text).

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:path/filepath"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:time"
import jg "../jsonguard"
import sg "../shellguard"

// ---- commands ----

Policy_List :: struct {}

Policy_Active :: struct {
	model:   string `cmd:"omit"`,
	harness: string `cmd:"omit"`,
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
	rule:                     string `cmd:"omit"`,
	shadow_mode:              bool   `cmd:"omit"`,
	shadow_days:              int    `cmd:"omit,nonneg,max=30"`,
}

Policy_Trigger_Record :: struct {
	policy_id:           string,
	triggers_in_session: int  `cmd:"omit,nonneg,max=100"`,
	auto_paused:         bool `cmd:"omit"`,
	shadow:              bool `cmd:"omit"`,
}

// ---- constants & types ----

POLICY_KIND_ERROR_STREAK  :: "error_streak_redirect"
POLICY_KIND_EXACT_RETRY   :: "exact_retry_blocker"
POLICY_KIND_COMMAND_GUARD :: "command_guard"

POLICY_RULE_PREFER_RG           :: sg.RULE_PREFER_RG
POLICY_RULE_PREFER_FD           :: sg.RULE_PREFER_FD
POLICY_RULE_TESTS_BEFORE_PUSH   :: sg.RULE_TESTS_BEFORE_PUSH
POLICY_RULE_NO_FOREGROUND_SLEEP :: sg.RULE_NO_FOREGROUND_SLEEP

POLICY_ERR_STREAK_MIN      :: 2
POLICY_ERR_STREAK_MAX      :: 10
POLICY_EXACT_RETRY_MIN     :: 2
POLICY_EXACT_RETRY_MAX     :: 5
POLICY_COMMAND_GUARD_MIN   :: 1
POLICY_COMMAND_GUARD_MAX   :: 10
POLICY_DEFAULT_THRESHOLD   :: 3
POLICY_GUARD_DEF_THRESHOLD :: 1

POLICY_MAX_TRIGGERS_MIN     :: 1
POLICY_MAX_TRIGGERS_MAX     :: 10
POLICY_DEFAULT_MAX_TRIGGERS :: 3
POLICY_SHADOW_MAX_PER_SESS  :: 100

POLICY_SHADOW_DEFAULT_DAYS :: 7
POLICY_SHADOW_MAX_DAYS     :: 30

RUNTIME_POLICIES_MAX          :: 64
RUNTIME_POLICIES_MAX_BYTES    :: 512 * 1024
POLICY_TRIGGERS_LOG_MAX_BYTES :: 512 * 1024
POLICY_ID_MAX                 :: 64
POLICY_WHY_MAX                :: 240

POLICY_PI_ONLY_ERR :: "unrecognized harness in scope_harnesses (must be pi, claude, or codex)"

// Fixed, Deckhand-vetted nudge texts — never user- or LLM-supplied.
POLICY_NUDGE_ERROR_STREAK      :: "Deckhand runtime policy (error_streak_redirect): The last several tool calls failed in a row. Pause, inspect the actual error output carefully, and try a different approach or ask the user before running another tool call."
POLICY_NUDGE_EXACT_RETRY       :: "Deckhand runtime policy (exact_retry_blocker): The exact same tool call and arguments have been repeated in a row. Stop repeating the identical call, diagnose why it is not working, and take a different step."
POLICY_NUDGE_PREFER_RG         :: "Deckhand guardrail (prefer_rg_over_grep): Use rg (ripgrep) instead of grep for repo searches."
POLICY_NUDGE_PREFER_FD         :: "Deckhand guardrail (prefer_fd_over_find): Use fd or rg --files instead of find for repo file searches."
POLICY_NUDGE_TESTS_BEFORE_PUSH :: "Deckhand guardrail (require_tests_before_push): Ensure the project's test suite passed on the latest commit before pushing."
// no_foreground_sleep names each harness's own background tools (Claude Code: Bash's
// run_in_background and Monitor {command, description, timeout_ms}, as its transcripts show).
POLICY_NUDGE_NO_FOREGROUND_SLEEP :: "Deckhand guardrail (no_foreground_sleep): Long waits cost a model step per check. Start the job with `bash_bg` (a notice arrives on exit) or use `monitor {id|command, pattern}` to be told when a line appears; if the thing you wait on has a blocking wait command, use that."
POLICY_NUDGE_NO_FOREGROUND_SLEEP_CLAUDE :: "Deckhand guardrail (no_foreground_sleep): Long waits cost a model step per check. Start the job with Bash `run_in_background: true` (you are notified when it ends) or use `Monitor` to be told when a line appears; if the thing you wait on has a blocking wait command, use that."
POLICY_NUDGE_NO_FOREGROUND_SLEEP_OTHER :: "Deckhand guardrail (no_foreground_sleep): Long waits cost a model step per check. Start the job in the background and check it when it ends; if the thing you wait on has a blocking wait command, use that."

POLICY_NOTICE_ERROR_STREAK  :: "Deckhand nudged pi (repeated failing tool calls) · Why?"
POLICY_NOTICE_EXACT_RETRY   :: "Deckhand nudged pi (repeated identical tool calls) · Why?"

Runtime_Policy :: struct {
	id:                       string,
	kind:                     string, // POLICY_KIND_ERROR_STREAK | POLICY_KIND_EXACT_RETRY | POLICY_KIND_COMMAND_GUARD
	rule:                     string, // vetted rule for command_guard ("" otherwise)
	enabled:                  bool,
	threshold:                int,
	max_triggers_per_session: int,
	scope_projects:           string, // CSV ("" = all projects)
	scope_harnesses:          string, // CSV of pi/claude/codex ("" = all harnesses)
	scope_models:             string, // CSV ("" = all models)
	shadow_mode:              bool,
	shadow_until_ts:          i64,    // unix seconds (0 = indefinite while shadow_mode is true)
	why:                      string,
	created_by:               string,
	created_ts:               i64,
	updated_ts:               i64,
}

@(private = "package")
runtime_policies_mu: sync.Mutex

// In-memory per-tab trigger counts (keyed by "<tab_id>:<sess_id>:<policy_id>") so core enforces
// max_triggers_per_session independently of extensions/hooks.
@(private = "file")
policy_tab_trigger_counts: map[string]int

// ---- validation & fixed metadata helpers ----

policy_kind_valid :: proc(kind: string) -> bool {
	return kind == POLICY_KIND_ERROR_STREAK || kind == POLICY_KIND_EXACT_RETRY || kind == POLICY_KIND_COMMAND_GUARD
}

policy_rule_valid :: proc(rule: string) -> bool {
	switch rule {
	case POLICY_RULE_PREFER_RG, POLICY_RULE_PREFER_FD, POLICY_RULE_TESTS_BEFORE_PUSH, POLICY_RULE_NO_FOREGROUND_SLEEP:
		return true
	}
	return false
}

policy_validate_rule :: proc(kind, raw_rule: string) -> (rule: string, err: string) {
	r := strings.trim_space(raw_rule)
	if kind == POLICY_KIND_COMMAND_GUARD {
		if !policy_rule_valid(r) {
			return "", "command_guard requires a known rule (prefer_rg_over_grep, prefer_fd_over_find, require_tests_before_push, or no_foreground_sleep)"
		}
		return r, ""
	}
	if r != "" {
		return "", "rule is only valid for command_guard policies"
	}
	return "", ""
}

policy_kind_bounds :: proc(kind: string) -> (lo, hi: int, ok: bool) {
	switch kind {
	case POLICY_KIND_ERROR_STREAK:
		return POLICY_ERR_STREAK_MIN, POLICY_ERR_STREAK_MAX, true
	case POLICY_KIND_EXACT_RETRY:
		return POLICY_EXACT_RETRY_MIN, POLICY_EXACT_RETRY_MAX, true
	case POLICY_KIND_COMMAND_GUARD:
		return POLICY_COMMAND_GUARD_MIN, POLICY_COMMAND_GUARD_MAX, true
	}
	return 0, 0, false
}

// `harness`: the agent told (pi, claude, codex); only no_foreground_sleep's text differs.
policy_vetted_nudge_text :: proc(kind: string, rule := "", harness := "pi") -> string {
	switch kind {
	case POLICY_KIND_ERROR_STREAK:
		return POLICY_NUDGE_ERROR_STREAK
	case POLICY_KIND_EXACT_RETRY:
		return POLICY_NUDGE_EXACT_RETRY
	case POLICY_KIND_COMMAND_GUARD:
		switch rule {
		case POLICY_RULE_PREFER_RG:
			return POLICY_NUDGE_PREFER_RG
		case POLICY_RULE_PREFER_FD:
			return POLICY_NUDGE_PREFER_FD
		case POLICY_RULE_TESTS_BEFORE_PUSH:
			return POLICY_NUDGE_TESTS_BEFORE_PUSH
		case POLICY_RULE_NO_FOREGROUND_SLEEP:
			switch harness {
			case "pi", "":
				return POLICY_NUDGE_NO_FOREGROUND_SLEEP
			case "claude":
				return POLICY_NUDGE_NO_FOREGROUND_SLEEP_CLAUDE
			}
			return POLICY_NUDGE_NO_FOREGROUND_SLEEP_OTHER
		}
	}
	return ""
}

policy_transient_notice_text :: proc(kind: string, rule := "", harness := "pi") -> string {
	who := "pi"
	switch harness {
	case "claude":
		who = "Claude"
	case "codex":
		who = "Codex"
	case "pi", "":
		who = "pi"
	case:
		who = harness
	}
	switch kind {
	case POLICY_KIND_ERROR_STREAK:
		if who == "pi" do return POLICY_NOTICE_ERROR_STREAK
		return fmt.tprintf("Deckhand nudged %s (repeated failing tool calls) · Why?", who)
	case POLICY_KIND_EXACT_RETRY:
		if who == "pi" do return POLICY_NOTICE_EXACT_RETRY
		return fmt.tprintf("Deckhand nudged %s (repeated identical tool calls) · Why?", who)
	case POLICY_KIND_COMMAND_GUARD:
		switch rule {
		case POLICY_RULE_PREFER_RG:
			return fmt.tprintf("Deckhand nudged %s (prefer rg over grep) · Why?", who)
		case POLICY_RULE_PREFER_FD:
			return fmt.tprintf("Deckhand nudged %s (prefer fd over find) · Why?", who)
		case POLICY_RULE_TESTS_BEFORE_PUSH:
			return fmt.tprintf("Deckhand nudged %s (run tests before git push) · Why?", who)
		case POLICY_RULE_NO_FOREGROUND_SLEEP:
			return fmt.tprintf("Deckhand nudged %s (long foreground sleep) · Why?", who)
		}
		return fmt.tprintf("Deckhand nudged %s (command guardrail) · Why?", who)
	}
	return ""
}

policy_is_in_shadow :: proc(p: Runtime_Policy, now_unix: i64 = 0) -> bool {
	if !p.shadow_mode do return false
	if p.shadow_until_ts <= 0 do return true
	now := now_unix > 0 ? now_unix : time.time_to_unix(time.now())
	return now < p.shadow_until_ts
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

// Validates CSV of allowed harnesses ("pi", "claude", "codex") or "" / "*" / "all" (= all harnesses).
policy_validate_harnesses :: proc(raw_harnesses: string, allocator := context.temp_allocator) -> (norm: string, err: string) {
	t := strings.trim_space(raw_harnesses)
	if t == "" || scope_is_clear_token(t) do return "", ""
	sc, serr := scope_parse_csv_fields("", t, "", context.temp_allocator)
	if serr != "" || sc.invalid {
		return "", serr != "" ? serr : POLICY_PI_ONLY_ERR
	}
	dedup := make([dynamic]string, 0, len(sc.harnesses), context.temp_allocator)
	seen := make(map[string]bool, 4, context.temp_allocator)
	for h in sc.harnesses {
		if seen[h] do continue
		seen[h] = true
		append(&dedup, h)
	}
	return strings.join(dedup[:], ", ", allocator), ""
}

policy_validate_threshold :: proc(kind: string, raw_threshold: int) -> (threshold: int, err: string) {
	lo, hi, ok := policy_kind_bounds(kind)
	if !ok do return 0, "unknown policy kind (expected error_streak_redirect, exact_retry_blocker, or command_guard)"
	if raw_threshold == 0 {
		return kind == POLICY_KIND_COMMAND_GUARD ? POLICY_GUARD_DEF_THRESHOLD : POLICY_DEFAULT_THRESHOLD, ""
	}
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

// The command_guard matcher, shared with the CLI's PreToolUse hook.
policy_match_command_guard :: sg.match_command_guard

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
runtime_policy_write_json :: proc(
	b: ^strings.Builder,
	p: Runtime_Policy,
	include_nudge := false,
	include_shadow_summary := false,
	shadow_hits_7d := 0,
	shadow_summary := "",
	now_unix: i64 = 0,
) {
	strings.write_string(b, `{"id":`); json_quote(b, p.id)
	strings.write_string(b, `,"kind":`); json_quote(b, p.kind)
	if p.rule != "" {
		strings.write_string(b, `,"rule":`); json_quote(b, p.rule)
	}
	fmt.sbprintf(b, `,"enabled":%v,"threshold":%d,"max_triggers_per_session":%d`, p.enabled, p.threshold, p.max_triggers_per_session)
	strings.write_string(b, `,"scope_projects":`); json_quote(b, p.scope_projects)
	strings.write_string(b, `,"scope_harnesses":`); json_quote(b, p.scope_harnesses)
	strings.write_string(b, `,"scope_models":`); json_quote(b, p.scope_models)
	fmt.sbprintf(b, `,"shadow_mode":%v,"shadow_until_ts":%d`, p.shadow_mode, p.shadow_until_ts)
	strings.write_string(b, `,"why":`); json_quote(b, p.why)
	strings.write_string(b, `,"created_by":`); json_quote(b, p.created_by)
	fmt.sbprintf(b, `,"created_ts":%d,"updated_ts":%d`, p.created_ts, p.updated_ts)
	if include_nudge {
		// what a single-harness policy tells its agent; otherwise pi's text
		hs := strings.trim_space(p.scope_harnesses)
		strings.write_string(b, `,"nudge_text":`); json_quote(b, policy_vetted_nudge_text(p.kind, p.rule, hs == "claude" || hs == "codex" ? hs : "pi"))
	}
	if include_shadow_summary {
		fmt.sbprintf(b, `,"shadow_active":%v,"shadow_hits_7d":%d,"shadow_summary":`, policy_is_in_shadow(p, now_unix), shadow_hits_7d)
		json_quote(b, shadow_summary)
	}
	strings.write_byte(b, '}')
}

@(private = "file")
runtime_policy_parse_obj :: proc(o: json.Object, allocator := context.temp_allocator) -> (p: Runtime_Policy, ok: bool) {
	// Store and backup representations must be losslessly writable. Legacy
	// v1 predates shadow settings and command_guard's optional rule.
	for k, v in o {
		switch k {
		case "id", "kind", "rule", "scope_projects", "scope_harnesses", "scope_models", "why", "created_by":
			if _, typed := v.(json.String); !typed do return {}, false
		case "enabled", "shadow_mode":
			if _, typed := v.(json.Boolean); !typed do return {}, false
		case "threshold", "max_triggers_per_session", "created_ts", "updated_ts", "shadow_until_ts":
			if n, typed := v.(json.Integer); !typed || n < 0 do return {}, false
		case: return {}, false
		}
	}
	for k in ([]string{"id", "kind", "enabled", "threshold", "max_triggers_per_session", "scope_projects", "scope_harnesses", "scope_models", "why", "created_by", "created_ts", "updated_ts"}) {
		if k not_in o do return {}, false
	}
	if ("shadow_mode" in o) != ("shadow_until_ts" in o) do return {}, false
	if o["threshold"].(json.Integer) == 0 || o["max_triggers_per_session"].(json.Integer) == 0 do return {}, false
	if len(o["why"].(json.String)) > POLICY_WHY_MAX do return {}, false
	str_of :: proc(o: json.Object, k: string, alloc: runtime.Allocator) -> string {
		if s, sok := o[k].(json.String); sok do return strings.clone(string(s), alloc)
		return ""
	}

	id := str_of(o, "id", context.temp_allocator)
	kind := str_of(o, "kind", context.temp_allocator)
	if !policy_id_valid(id) || !policy_kind_valid(kind) do return {}, false

	rule, rerr := policy_validate_rule(kind, str_of(o, "rule", context.temp_allocator))
	if rerr != "" do return {}, false

	thresh, terr := policy_validate_threshold(kind, int(o["threshold"].(json.Integer)))
	if terr != "" do return {}, false
	max_t, merr := policy_validate_max_triggers(int(o["max_triggers_per_session"].(json.Integer)))
	if merr != "" do return {}, false

	shadow, _ := o["shadow_mode"].(json.Boolean)
	until, _ := o["shadow_until_ts"].(json.Integer)

	// Fail closed: reject invalid harness or invalid scope stored on disk.
	sh_raw := str_of(o, "scope_harnesses", context.temp_allocator)
	sh_norm, herr := policy_validate_harnesses(sh_raw, context.temp_allocator)
	if herr != "" do return {}, false
	sp := str_of(o, "scope_projects", context.temp_allocator)
	sm := str_of(o, "scope_models", context.temp_allocator)
	if sc, serr := scope_parse_csv_fields(sp, sh_norm, sm, context.temp_allocator); serr != "" || sc.invalid {
		return {}, false
	}

	return Runtime_Policy{
		id                       = strings.clone(id, allocator),
		kind                     = strings.clone(kind, allocator),
		rule                     = strings.clone(rule, allocator),
		enabled                  = bool(o["enabled"].(json.Boolean)),
		threshold                = thresh,
		max_triggers_per_session = max_t,
		scope_projects           = strings.clone(sp, allocator),
		scope_harnesses          = strings.clone(sh_norm, allocator),
		scope_models             = strings.clone(sm, allocator),
		shadow_mode              = bool(shadow),
		shadow_until_ts          = i64(until),
		why                      = str_of(o, "why", allocator),
		created_by               = str_of(o, "created_by", allocator),
		created_ts               = i64(o["created_ts"].(json.Integer)),
		updated_ts               = i64(o["updated_ts"].(json.Integer)),
	}, true
}

// ---- store persistence (0600, O_NOFOLLOW, atomic rename, jsonguard) ----

@(private = "file")
runtime_policies_load_locked :: proc(allocator := context.temp_allocator, strict := false, expected := "", capacity: ^bool = nil) -> (policies: [dynamic]Runtime_Policy, err: string) {
	policies = make([dynamic]Runtime_Policy, allocator)
	path := runtime_policies_path(context.temp_allocator)
	if path == "" do return policies, "data directory unavailable"

	raw, exists, rerr := memory_read_text_nofollow(path, context.temp_allocator)
	if rerr != "" do return policies, rerr
	if expected != "" {
		digest := exists ? ledger_payload_hash(LEDGER_FILE_DOMAIN, raw, context.temp_allocator) : "missing"
		if digest != expected do return policies, "policy store changed during preview"
	}
	if !exists do return policies, ""
	if strings.trim_space(raw) == "" && !strict do return policies, ""
	if len(raw) > RUNTIME_POLICIES_MAX_BYTES {
		if capacity != nil do capacity^ = true
		return policies, "runtime policy byte capacity exceeded"
	}

	v, perr := jg.parse_string(raw, .JSON, true, context.temp_allocator)
	if perr != nil do return policies, "runtime-policies.json is corrupt JSON"
	root, rok := v.(json.Object)
	if !rok do return policies, "runtime-policies.json root must be a JSON object"
	if version, ok := root["version"].(json.Integer); !ok || version != 1 || len(root) != 2 do return policies, "unsupported runtime policy store"
	arr, aok := root["policies"].(json.Array)
	if !aok do return policies, "runtime-policies.json missing policies array"

	if len(arr) > RUNTIME_POLICIES_MAX {
		if capacity != nil do capacity^ = true
		return policies, "runtime policy count capacity exceeded; refusing to overwrite"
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
		for prev in policies do if prev.id == p.id do return policies, "duplicate policy; refusing to overwrite"
		append(&policies, p)
	}
	return policies, ""
}

@(private = "file")
runtime_policies_body :: proc(policies: []Runtime_Policy) -> string {
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"version":1,"policies":[`)
	limit := min(len(policies), RUNTIME_POLICIES_MAX)
	for i in 0 ..< limit {
		if i > 0 do strings.write_byte(&b, ',')
		runtime_policy_write_json(&b, policies[i])
	}
	strings.write_string(&b, "]}\n")
	return strings.to_string(b)
}

// ---- per-policy ledger snapshot & restore hooks (called by ledger.odin) ----

@(private = "package")
runtime_policy_current_snapshot_json_locked :: proc(policy_id: string, allocator := context.temp_allocator) -> (snap: string, err: string) {
	policies, lerr := runtime_policies_load_locked(context.temp_allocator, strict = true)
	if lerr != "" do return "", lerr
	return runtime_policy_snapshot(policies[:], policy_id, allocator), ""
}

@(private = "file")
runtime_policy_snapshot :: proc(policies: []Runtime_Policy, policy_id: string, allocator := context.temp_allocator) -> string {
	for p in policies {
		if p.id == policy_id {
			b := strings.builder_make(allocator)
			runtime_policy_write_json(&b, p)
			return strings.to_string(b)
		}
	}
	return strings.clone(`{"absent":true}`, allocator)
}

@(private = "file")
runtime_policy_parse_snapshot_json :: proc(snap_json: string, allocator := context.temp_allocator) -> (p: Runtime_Policy, absent: bool, err: string) {
	v, perr := jg.parse_string(snap_json, .JSON, true, context.temp_allocator)
	if perr != nil do return {}, false, "policy backup snapshot is corrupt JSON"
	o, ok := v.(json.Object)
	if !ok do return {}, false, "policy backup snapshot must be a JSON object"
	if ab, aok := o["absent"].(json.Boolean); aok && bool(ab) && len(o) == 1 {
		return {}, true, ""
	}
	parsed, pok := runtime_policy_parse_obj(o, allocator)
	if !pok do return {}, false, "policy backup snapshot is invalid"
	return parsed, false, ""
}

@(private = "file")
runtime_policy_replace :: proc(policies: ^[dynamic]Runtime_Policy, policy_id, snap_json: string, capacity: ^bool = nil) -> string {
	if !policy_id_valid(policy_id) do return "invalid policy id"
	restored, absent, perr := runtime_policy_parse_snapshot_json(snap_json, context.temp_allocator)
	if perr != "" do return perr
	if !absent && restored.id != policy_id {
		return "policy backup snapshot id mismatch"
	}

	idx := -1
	for p, i in policies {
		if p.id == policy_id {
			idx = i
			break
		}
	}

	if absent {
		if idx >= 0 {
			ordered_remove(policies, idx)
		}
	} else {
		if idx >= 0 {
			policies[idx] = restored
		} else {
			if len(policies) >= RUNTIME_POLICIES_MAX {
				if capacity != nil do capacity^ = true
				return "runtime policy count capacity exceeded"
			}
			append(policies, restored)
		}
	}

	return ""
}

// One strict ordered preview under runtime_policies_mu. The checked
// installer advances store only after confirming the entire written image.
@(private = "package")
Runtime_Policy_Preview :: struct {
	store:    Ledger_Target,
	policies: [dynamic]Runtime_Policy,
}

@(private = "package")
runtime_policy_preview_locked :: proc(plan: ^Runtime_Policy_Preview, pid, before, after, snap: string, phase: Ledger_Phase) -> (body: string, capacity: bool, err: string) {
	if plan.store.path == "" {
		path := runtime_policies_path()
		parent := filepath.dir(path)
		if memory_is_symlink_path(parent) do return "", false, "invalid policy directory"
		canonical := fmt.tprintf("%s/%s", fs_real(parent), filepath.base(path))
		st: posix.stat_t
		if posix.lstat(strings.clone_to_cstring(canonical, context.temp_allocator), &st) == .OK && st.st_size > RUNTIME_POLICIES_MAX_BYTES do return "", true, "runtime policy byte capacity exceeded"
		target, why := ledger_capture_target(canonical)
		if why != "" do return "", false, why
		loaded, load_err := runtime_policies_load_locked(strict = true, expected = target.digest, capacity = &capacity)
		if load_err != "" do return "", capacity, load_err
		plan.store, plan.policies = target, loaded
	}
	actual := ledger_policy_hash(runtime_policy_snapshot(plan.policies[:], pid))
	if actual == after && (phase != .Available || actual == before) do return "", false, ""
	if actual != before || phase == .Held do return "", false, "policy changed since recording"
	// An ineligible candidate must leave the working preview unchanged.
	next := make([dynamic]Runtime_Policy, context.temp_allocator)
	append(&next, ..plan.policies[:])
	if why := runtime_policy_replace(&next, pid, snap, &capacity); why != "" do return "", capacity, why
	if ledger_policy_hash(runtime_policy_snapshot(next[:], pid)) != after do return "", false, "invalid policy snapshot"
	body = runtime_policies_body(next[:])
	if len(body) > RUNTIME_POLICIES_MAX_BYTES do return "", true, "runtime policy byte capacity exceeded"
	plan.policies = next
	return body, false, ""
}

// ---- scope coverage helper (used by policy_check.odin cluster suggester) ----

@(private = "file")
policy_scope_covers :: proc(existing, target: Artifact_Scope) -> bool {
	if existing.invalid || target.invalid do return false

	if len(existing.projects) > 0 {
		if len(target.projects) == 0 do return false
		proj_only := Artifact_Scope{projects = existing.projects}
		for p in target.projects {
			if !scope_matches(proj_only, p, "", "") do return false
		}
	}

	if len(existing.harnesses) > 0 {
		if len(target.harnesses) == 0 do return false
		h_only := Artifact_Scope{harnesses = existing.harnesses}
		for h in target.harnesses {
			if !scope_matches(h_only, "", h, "") do return false
		}
	}

	if len(existing.models) > 0 {
		if len(target.models) == 0 do return false
		m_only := Artifact_Scope{models = existing.models}
		for m in target.models {
			if !scope_matches(m_only, "", "", m) do return false
		}
	}

	return true
}

@(private = "package")
runtime_policy_covers_scope :: proc(kind, project_root, model: string, policy_id := "", harness := "pi", rule := "") -> bool {
	sync.lock(&runtime_policies_mu)
	defer sync.unlock(&runtime_policies_mu)

	policies, lerr := runtime_policies_load_locked(context.temp_allocator)
	if lerr != "" do return true // fail closed on unreadable store

	req_h_norm, herr := policy_validate_harnesses(harness, context.temp_allocator)
	if herr != "" do return false
	req_sc, rerr := scope_parse_csv_fields(project_root, req_h_norm, model, context.temp_allocator)
	if rerr != "" || req_sc.invalid do return false

	for p in policies {
		// Any existing policy (enabled OR disabled) matching id or covering (kind, rule, scope)
		// suppresses re-suggestion so disabling or tuning a policy never gets overwritten.
		if policy_id != "" && p.id == policy_id do return true
		if p.kind != kind do continue
		if kind == POLICY_KIND_COMMAND_GUARD && p.rule != rule do continue
		sc, serr := scope_parse_csv_fields(p.scope_projects, p.scope_harnesses, p.scope_models, context.temp_allocator)
		if serr != "" || sc.invalid do continue
		if policy_scope_covers(sc, req_sc) do return true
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
	rule := "",
	shadow_mode := false,
	shadow_days := 0,
	now_unix: i64 = 0,
) -> (saved: Runtime_Policy, err: string) {
	pid := strings.trim_space(id)
	if !policy_id_valid(pid) {
		return {}, "policy id must match [a-z0-9][a-z0-9_-]{0,63}"
	}
	k := strings.trim_space(kind)
	if !policy_kind_valid(k) {
		return {}, "unknown policy kind (expected error_streak_redirect, exact_retry_blocker, or command_guard)"
	}

	actor := strings.trim_space(who)
	if actor == "" do actor = "user"

	norm_rule, rerr := policy_validate_rule(k, rule)
	if rerr != "" do return {}, rerr

	norm_harnesses, herr := policy_validate_harnesses(scope_harnesses, context.temp_allocator)
	if herr != "" do return {}, herr

	thresh, terr := policy_validate_threshold(k, raw_threshold)
	if terr != "" do return {}, terr
	max_t, merr := policy_validate_max_triggers(raw_max_triggers)
	if merr != "" do return {}, merr
	if shadow_days < 0 || shadow_days > POLICY_SHADOW_MAX_DAYS {
		return {}, fmt.tprintf("shadow_days must be between 0 and %d", POLICY_SHADOW_MAX_DAYS)
	}

	// Validate combined scope (fail closed on any invalid axis token).
	sc, serr := scope_parse_csv_fields(scope_projects, norm_harnesses, scope_models, context.temp_allocator)
	if serr != "" || sc.invalid {
		return {}, serr != "" ? serr : "invalid policy scope"
	}
	norm_projects := strings.join(sc.projects, ", ", context.temp_allocator)
	norm_models := strings.join(sc.models, ", ", context.temp_allocator)
	clean_why := cut_utf8(redact_secrets(strings.trim_space(one_line(why, context.temp_allocator))), POLICY_WHY_MAX)
	now := now_unix > 0 ? now_unix : time.time_to_unix(time.now())

	shadow_until: i64 = 0
	if shadow_mode {
		sd := shadow_days > 0 ? min(shadow_days, POLICY_SHADOW_MAX_DAYS) : POLICY_SHADOW_DEFAULT_DAYS
		shadow_until = now + i64(sd) * 86400
	}

	before_json := `{"absent":true}`
	after_json := ""
	store_path := runtime_policies_path(context.temp_allocator)
	existed := false
	sync.lock(&runtime_policies_mu)
	defer sync.unlock(&runtime_policies_mu)
	d, begin_err := ledger_begin_admission()
	defer ledger_end_admission()
	if begin_err != "" do return {}, begin_err
	if store_path == "" || memory_is_symlink_path(filepath.dir(store_path)) || memory_is_symlink_path(store_path) do return {}, "invalid policy path"
	parent, perr := memory_ensure_dir_nofollow(filepath.dir(store_path))
	if perr != "" do return {}, perr
	target, store_err := ledger_capture_target(fmt.tprintf("%s/%s", parent, filepath.base(store_path)))
	if store_err != "" do return {}, store_err
	original, exists, read_err := memory_read_text_nofollow(store_path)
	if read_err != "" do return {}, read_err
	if exists != (target.digest != "missing") || (exists && ledger_payload_hash(LEDGER_FILE_DOMAIN, original, context.temp_allocator) != target.digest) do return {}, "policy store changed before write"
	body: string
	{
		policies, lerr := runtime_policies_load_locked(strict = true, expected = target.digest)
		if lerr != "" do return {}, lerr

		idx := -1
		for p, i in policies {
			if p.id == pid {
				idx = i
				break
			}
		}

		eff_shadow_until := shadow_until
		// Updating an existing shadow policy without specifying shadow_days preserves its existing shadow deadline.
		if idx >= 0 && shadow_mode && shadow_days == 0 && policies[idx].shadow_mode {
			eff_shadow_until = policies[idx].shadow_until_ts
		}

		np := Runtime_Policy{
			id                       = pid,
			kind                     = k,
			rule                     = norm_rule,
			enabled                  = enabled,
			threshold                = thresh,
			max_triggers_per_session = max_t,
			scope_projects           = norm_projects,
			scope_harnesses          = norm_harnesses,
			scope_models             = norm_models,
			shadow_mode              = shadow_mode,
			shadow_until_ts          = eff_shadow_until,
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

		body = runtime_policies_body(policies[:])
		if len(body) > RUNTIME_POLICIES_MAX_BYTES do return {}, "runtime policy size limit reached"

		saved = Runtime_Policy{
			id                       = strings.clone(np.id, allocator),
			kind                     = strings.clone(np.kind, allocator),
			rule                     = strings.clone(np.rule, allocator),
			enabled                  = np.enabled,
			threshold                = np.threshold,
			max_triggers_per_session = np.max_triggers_per_session,
			scope_projects           = strings.clone(np.scope_projects, allocator),
			scope_harnesses          = strings.clone(np.scope_harnesses, allocator),
			scope_models             = strings.clone(np.scope_models, allocator),
			shadow_mode              = np.shadow_mode,
			shadow_until_ts          = np.shadow_until_ts,
			why                      = strings.clone(np.why, allocator),
			created_by               = strings.clone(np.created_by, allocator),
			created_ts               = np.created_ts,
			updated_ts               = np.updated_ts,
		}
	}

	diff_summary := fmt.tprintf("%s policy %s (%s, threshold=%d, enabled=%v, shadow=%v)", existed ? "updated" : "created", pid, k, thresh, enabled, shadow_mode)
	if err := ledger_commit_policy(&d, target, original, body, pid, before_json, after_json, actor, clean_why, diff_summary); err != "" do return {}, err
	return saved, ""
}

// ---- privacy-safe trigger log (0600, O_NOFOLLOW, bounded rotation) & shadow summary ----

@(private = "file")
policy_triggers_append_jsonl :: proc(policy_id, kind: string, triggers_in_session: int, auto_paused: bool, shadow := false, harness := "") -> (ok: bool, err: string) {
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
	if harness != "" {
		strings.write_string(&b, `,"harness":`)
		json_quote(&b, harness)
	}
	fmt.sbprintf(&b, `,"triggers_in_session":%d,"auto_paused":%v,"shadow":%v}}`, triggers_in_session, auto_paused, shadow)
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

@(private = "file")
policy_shadow_format_summary :: proc(hits, days: int, allocator := context.temp_allocator) -> string {
	d := days > 0 ? min(days, POLICY_SHADOW_MAX_DAYS) : POLICY_SHADOW_DEFAULT_DAYS
	noun := hits == 1 ? "call" : "calls"
	if d == 7 {
		return fmt.aprintf("would have caught %d %s this week", hits, noun, allocator = allocator)
	}
	return fmt.aprintf("would have caught %d %s in the last %d days", hits, noun, d, allocator = allocator)
}

@(private = "file")
policy_shadow_counts_all :: proc(days: int = POLICY_SHADOW_DEFAULT_DAYS, now_unix: i64 = 0, allocator := context.temp_allocator) -> map[string]int {
	counts := make(map[string]int, 16, allocator)
	path := policy_triggers_log_path(context.temp_allocator)
	if path == "" do return counts

	raw, exists, rerr := memory_read_text_nofollow(path, context.temp_allocator)
	if rerr != "" || !exists || raw == "" do return counts
	if len(raw) > POLICY_TRIGGERS_LOG_MAX_BYTES {
		raw = raw[len(raw) - POLICY_TRIGGERS_LOG_MAX_BYTES:]
		if nl := strings.index_byte(raw, '\n'); nl >= 0 && nl + 1 < len(raw) {
			raw = raw[nl + 1:]
		}
	}

	d := days > 0 ? min(days, POLICY_SHADOW_MAX_DAYS) : POLICY_SHADOW_DEFAULT_DAYS
	now := now_unix > 0 ? now_unix : time.time_to_unix(time.now())
	cutoff := now - i64(d) * 86400

	it := raw
	for line in strings.split_lines_iterator(&it) {
		t := strings.trim_space(line)
		if t == "" do continue
		o, ok := memory_parse_jsonl_object(t, context.temp_allocator)
		if !ok do continue
		sh, sh_ok := o["shadow"].(json.Boolean)
		if !sh_ok || !bool(sh) do continue
		ts: i64 = 0
		#partial switch tv in o["ts"] {
		case json.Integer: ts = i64(tv)
		case json.Float:   ts = i64(tv)
		}
		if ts < cutoff do continue
		pid, pok := o["policy_id"].(json.String)
		if !pok || pid == "" do continue
		key := string(pid)
		if prev, exists := counts[key]; exists {
			counts[key] = prev + 1
		} else {
			counts[strings.clone(key, allocator)] = 1
		}
	}
	return counts
}

// Bounded helper returning N-day shadow hit count + formatted summary (e.g. "would have caught N calls this week").
policy_shadow_summary :: proc(policy_id: string, days: int = POLICY_SHADOW_DEFAULT_DAYS, now_unix: i64 = 0, allocator := context.temp_allocator) -> (hits: int, summary: string) {
	pid := strings.trim_space(policy_id)
	d := days > 0 ? min(days, POLICY_SHADOW_MAX_DAYS) : POLICY_SHADOW_DEFAULT_DAYS
	if pid == "" {
		return 0, policy_shadow_format_summary(0, d, allocator)
	}
	counts := policy_shadow_counts_all(d, now_unix, context.temp_allocator)
	hits = counts[pid]
	return hits, policy_shadow_format_summary(hits, d, allocator)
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

	now := time.time_to_unix(time.now())
	shadow_counts := policy_shadow_counts_all(POLICY_SHADOW_DEFAULT_DAYS, now, context.temp_allocator)

	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"count":%d,"policies":[`, len(policies))
	for p, i in policies {
		if i > 0 do strings.write_byte(&b, ',')
		sh_active := policy_is_in_shadow(p, now)
		sh_hits := shadow_counts[p.id]
		sh_sum := ""
		if sh_active || (p.shadow_mode && sh_hits > 0) {
			sh_sum = policy_shadow_format_summary(sh_hits, POLICY_SHADOW_DEFAULT_DAYS, context.temp_allocator)
		}
		runtime_policy_write_json(
			&b,
			p,
			include_nudge          = true,
			include_shadow_summary = true,
			shadow_hits_7d         = sh_hits,
			shadow_summary         = sh_sum,
			now_unix               = now,
		)
	}
	strings.write_string(&b, `]}`)
	return {ok = true, data = strings.to_string(b)}, false
}

policy_active_apply :: proc(c: Policy_Active, caller: Caller) -> (Result, bool) {
	raw_req_h := strings.trim_space(c.harness)
	req_h := raw_req_h == "" ? "pi" : scope_normalize_harness(raw_req_h)
	if req_h == "" {
		return fail("unrecognized harness (must be pi, claude, or codex)"), false
	}

	caller_scope := scope_resolve_caller(caller, 0, req_h, c.model)
	// When bound to a real tab, enforce that the requested harness matches the tab's actual harness
	// (prevents spoofing another harness, and keeps backward compat where a Claude tab calling
	// Policy_Active{} without harness defaults req_h="pi" != "claude" and receives an empty list).
	if caller.tab_id != 0 && caller_scope.harness != "" && caller_scope.harness != req_h {
		return {ok = true, data = `{"policies":[]}`}, false
	}
	eff_harness := caller_scope.harness != "" ? caller_scope.harness : req_h
	// Prefer explicit model parameter when supplied (e.g. mid-session model switch or hook input).
	eff_model := strings.trim_space(c.model)
	if eff_model == "" do eff_model = caller_scope.model

	sync.lock(&runtime_policies_mu)
	policies, lerr := runtime_policies_load_locked(context.temp_allocator)
	defer sync.unlock(&runtime_policies_mu)
	if lerr != "" do return fail(lerr), false

	now := time.time_to_unix(time.now())
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"policies":[`)
	written := 0
	store := fs_real_resolve(runtime_policies_path())
	if _, ready := ledger_authority(); !ready do return fail(LEDGER_RECOVERY_ERROR), false
	for p in policies {
		if !p.enabled || ledger_reserved(fmt.tprintf("policy:%s", p.id), store, true) do continue
		sc, serr := scope_parse_csv_fields(p.scope_projects, p.scope_harnesses, p.scope_models, context.temp_allocator)
		if serr != "" || sc.invalid do continue
		if !scope_matches(sc, caller_scope.project_root, eff_harness, eff_model) do continue
		if written > 0 do strings.write_byte(&b, ',')
		written += 1
		eff_shadow := policy_is_in_shadow(p, now)
		strings.write_string(&b, `{"id":`); json_quote(&b, p.id)
		strings.write_string(&b, `,"kind":`); json_quote(&b, p.kind)
		if p.rule != "" {
			strings.write_string(&b, `,"rule":`); json_quote(&b, p.rule)
		}
		fmt.sbprintf(&b, `,"threshold":%d,"max_triggers_per_session":%d,"shadow_mode":%v,"shadow_until_ts":%d`, p.threshold, p.max_triggers_per_session, eff_shadow, p.shadow_until_ts)
		strings.write_string(&b, `,"nudge_text":`); json_quote(&b, policy_vetted_nudge_text(p.kind, p.rule, eff_harness))
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, `]}`)
	return {ok = true, data = strings.to_string(b)}, false
}

policy_set_apply :: proc(c: Policy_Set, caller: Caller) -> (Result, bool) {
	if !memory_is_local_user(caller) {
		return fail("policy_set requires the local user"), false
	}
	// Wire Policy_Set always validates rule strictly (never infers from why).
	if _, rerr := policy_validate_rule(strings.trim_space(c.kind), c.rule); rerr != "" {
		return fail(rerr), false
	}
	actor := caller_from_web(caller) ? "user (web)" : "user"
	saved, err := policy_set_internal(
		id               = c.id,
		kind             = c.kind,
		enabled          = c.enabled,
		raw_threshold    = c.threshold,
		raw_max_triggers = c.max_triggers_per_session,
		scope_projects   = c.scope_projects,
		scope_harnesses  = c.scope_harnesses,
		scope_models     = c.scope_models,
		why              = c.why,
		who              = actor,
		allocator        = context.temp_allocator,
		rule             = c.rule,
		shadow_mode      = c.shadow_mode,
		shadow_days      = c.shadow_days,
	)
	if err != "" do return fail(err), false

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"policy":`)
	runtime_policy_write_json(&b, saved, include_nudge = true)
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, false
}

policy_trigger_record_apply :: proc(c: Policy_Trigger_Record, caller: Caller) -> (Result, bool) {
	if caller.kind != .Panel || caller.tab_id == 0 {
		return fail("policy_trigger_record is only allowed from a live agent tab"), false
	}
	s, tab, _ := find_tab(caller.tab_id)
	if tab == nil {
		return fail("calling tab not found"), false
	}

	tab_harness := ""
	sess_id := ""
	#partial switch tk in tab.kind {
	case Pi_Tab:
		if caller.claude {
			return fail("caller token does not match tab kind"), false
		}
		tab_harness = "pi"
		sess_id = s != nil ? s.pi_session_id : ""
	case Claude_Tab:
		if !caller.claude {
			return fail("caller token does not match tab kind"), false
		}
		tab_harness = scope_normalize_harness(harness_word(claude_kind_harness(tk.harness)))
		sess_id = tk.session_id
	case:
		return fail("policy_trigger_record is only allowed from a pi, claude, or codex tab"), false
	}
	if tab_harness == "" {
		return fail("unsupported agent tab harness for runtime policies"), false
	}

	pid := strings.trim_space(c.policy_id)
	if !policy_id_valid(pid) {
		return fail("invalid policy_id"), false
	}

	// Verify policy exists and is currently enabled.
	sync.lock(&runtime_policies_mu)
	defer sync.unlock(&runtime_policies_mu)
	if ledger_reserved(fmt.tprintf("policy:%s", pid), fs_real_resolve(runtime_policies_path()), true) do return fail("policy Undo is pending"), false
	pol: Runtime_Policy
	found := false
	{
		policies, lerr := runtime_policies_load_locked(context.temp_allocator)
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

	// Verify the caller's actual tab harness & project match the policy's scope so a tab
	// cannot forge trigger records for another harness or project.
	caller_scope := scope_resolve_caller(caller, 0, tab_harness, "")
	sc, serr := scope_parse_csv_fields(pol.scope_projects, pol.scope_harnesses, pol.scope_models, context.temp_allocator)
	if serr != "" || sc.invalid {
		return fail("policy scope is invalid"), false
	}
	tab_sc := Artifact_Scope{projects = sc.projects, harnesses = sc.harnesses}
	if !scope_matches(tab_sc, caller_scope.project_root, tab_harness, "") {
		return fail("policy does not apply to calling tab scope"), false
	}

	now := time.time_to_unix(time.now())
	// Strictly derive shadow status from the policy's own active shadow state (never trust caller's c.shadow).
	eff_shadow := policy_is_in_shadow(pol, now)

	// Enforce per-tab, per-session trigger bound on the core side so `/new` or a
	// session switch in the same tab cleanly resets trigger counting.
	cap_limit := eff_shadow ? POLICY_SHADOW_MAX_PER_SESS : pol.max_triggers_per_session
	count_key := fmt.tprintf("%d:%s:%s:%s", caller.tab_id, sess_id, pid, eff_shadow ? "sh" : "en")
	triggers_now := 0
	auto_paused := false
	capped := false
	{
		cur := policy_tab_trigger_counts[count_key]
		if cur >= cap_limit {
			triggers_now = cur
			auto_paused = !eff_shadow
			capped = true
		} else {
			cur += 1
			if !eff_shadow && cur < c.triggers_in_session && c.triggers_in_session <= cap_limit {
				cur = c.triggers_in_session
			}
			if _, exists := policy_tab_trigger_counts[count_key]; exists {
				policy_tab_trigger_counts[count_key] = cur
			} else {
				policy_tab_trigger_counts[strings.clone(count_key)] = cur
			}
			triggers_now = cur
			auto_paused = !eff_shadow && (c.auto_paused || cur >= cap_limit)
		}
	}

	if !capped {
		if lok, lerr := policy_triggers_append_jsonl(pol.id, pol.kind, triggers_now, auto_paused, eff_shadow, tab_harness); !lok {
			return fail(lerr), false
		}
	}

	notice := ""
	if !eff_shadow && !capped {
		notice = policy_transient_notice_text(pol.kind, pol.rule, tab_harness)
		tab_set_nudge_notice(tab, notice)
	}

	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"recorded":%v,"policy_id":`, !capped)
	json_quote(&b, pol.id)
	strings.write_string(&b, `,"kind":`); json_quote(&b, pol.kind)
	fmt.sbprintf(&b, `,"triggers_in_session":%d,"auto_paused":%v,"capped":%v,"shadow":%v,"notice":`, triggers_now, auto_paused, capped, eff_shadow)
	json_quote(&b, notice)
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, !eff_shadow && !capped
}
