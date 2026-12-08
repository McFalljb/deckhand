package core

// Atlas Phase 1.1 / Harness v3:
// 1. Sliding-count Inbox triage outcomes (<data_dir>/metrics/review-quality.json) for the
//    dismissal-aware circuit breaker.
//    - Tracks eligible Atlas proposal kinds ("", "memory", "skill", "skill_patch", "rule_proposal",
//      "triggered_lesson", "hygiene_cleanup", "agents_md_promo", "fix_brief"), strictly excluding
//      model-free "policy" loop-breakers.
//    - Retains entries for up to 90 days (REVIEW_QUALITY_RETENTION_SECS) / 1,024 entries so
//      low-volume Inboxes stay protected without time-decaying out at 7 days.
//    - Evaluates the most recent 8 eligible decisions since max(store.reset_ts, learning_resumed_ts):
//      trips and auto-pauses learning when decided >= 8 AND dismissal rate >= 75% (>= 6/8 dismissed).
//    - Resets cleanly when the user approves a proposal after tripping, calls
//      `review_reset_breaker`, or toggles learning back on via `set_learning_paused(false)`.
//    - Bounded at 1,024 entries / 256 KiB file cap, atomic 0600 O_NOFOLLOW, mutex-guarded.
// 2. Weekly "Learned this week" digest (<data_dir>/metrics/weekly-learned.json):
//    - Stores compact records of Human_Lessons Recall auto-writes (`source="atlas_auto"`)
//      for the Atlas Inbox digest with 1-click Undo (`ledger_undo`).
//    - Bounded at 64 entries / 256 KiB file cap, rolling 7-day window, atomic 0600 O_NOFOLLOW,
//      mutex-guarded.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:sync"
import "core:time"
import jg "../jsonguard"

// ---- constants ----

WEEKLY_LEARNED_MAX_ENTRIES :: 64
WEEKLY_LEARNED_FILE_MAX :: 256 * 1024
WEEKLY_LEARNED_WINDOW_SECS :: i64(7 * 86400)

REVIEW_QUALITY_MAX_ENTRIES :: 1024
REVIEW_QUALITY_FILE_MAX :: 256 * 1024
REVIEW_QUALITY_RETENTION_SECS :: i64(90 * 86400)
REVIEW_CIRCUIT_BREAKER_MIN_DECISIONS :: 8
REVIEW_CIRCUIT_BREAKER_DISMISS_RATIO :: 0.75
REVIEW_CIRCUIT_BREAKER_DISMISS_REASON :: "Inbox dismissal rate reached 75% over last 8 decisions"

// ---- path resolution & test override hooks ----

@(private = "file")
atlas_metrics_paths_mu: sync.Mutex
@(private = "file")
atlas_metrics_dir_override: string
@(private = "file")
weekly_learned_path_override: string
@(private = "file")
review_quality_path_override: string

// Resets Atlas metrics path overrides (called by review_loop_reset in tests).
atlas_metrics_reset :: proc(dir_override := "") {
	sync.lock(&atlas_metrics_paths_mu)
	defer sync.unlock(&atlas_metrics_paths_mu)
	alloc := runtime.heap_allocator()
	delete(atlas_metrics_dir_override, alloc)
	delete(weekly_learned_path_override, alloc)
	delete(review_quality_path_override, alloc)
	atlas_metrics_dir_override = dir_override != "" ? strings.clone(dir_override, alloc) : ""
	weekly_learned_path_override = ""
	review_quality_path_override = ""
}

weekly_learned_set_path_override :: proc(path: string) {
	sync.lock(&atlas_metrics_paths_mu)
	defer sync.unlock(&atlas_metrics_paths_mu)
	alloc := runtime.heap_allocator()
	delete(weekly_learned_path_override, alloc)
	weekly_learned_path_override = path != "" ? strings.clone(path, alloc) : ""
}

review_quality_set_path_override :: proc(path: string) {
	sync.lock(&atlas_metrics_paths_mu)
	defer sync.unlock(&atlas_metrics_paths_mu)
	alloc := runtime.heap_allocator()
	delete(review_quality_path_override, alloc)
	review_quality_path_override = path != "" ? strings.clone(path, alloc) : ""
}

@(private = "file")
atlas_metrics_base_dir :: proc(allocator := context.temp_allocator) -> string {
	sync.lock(&atlas_metrics_paths_mu)
	ov := atlas_metrics_dir_override
	sync.unlock(&atlas_metrics_paths_mu)
	if ov != "" {
		return fmt.aprintf("%s/metrics", strings.trim_right(ov, "/"), allocator = allocator)
	}
	if home_root != "" {
		return fmt.aprintf("%s/metrics", strings.trim_right(home_root, "/"), allocator = allocator)
	}
	if d := hook_env(.Data_Dir, context.temp_allocator); d != "" {
		return fmt.aprintf("%s/metrics", strings.trim_right(d, "/"), allocator = allocator)
	}
	// Never touch real user data from unit tests that did not configure an isolated data dir.
	if ODIN_TEST do return ""
	return skills_metrics_dir(allocator)
}

weekly_learned_path :: proc(allocator := context.temp_allocator) -> string {
	sync.lock(&atlas_metrics_paths_mu)
	ov := weekly_learned_path_override
	sync.unlock(&atlas_metrics_paths_mu)
	if ov != "" do return strings.clone(ov, allocator)
	mdir := atlas_metrics_base_dir(context.temp_allocator)
	if mdir == "" do return ""
	return fmt.aprintf("%s/weekly-learned.json", mdir, allocator = allocator)
}

review_quality_path :: proc(allocator := context.temp_allocator) -> string {
	sync.lock(&atlas_metrics_paths_mu)
	ov := review_quality_path_override
	sync.unlock(&atlas_metrics_paths_mu)
	if ov != "" do return strings.clone(ov, allocator)
	mdir := atlas_metrics_base_dir(context.temp_allocator)
	if mdir == "" do return ""
	return fmt.aprintf("%s/review-quality.json", mdir, allocator = allocator)
}

// ---- rolling 7-day Inbox triage outcomes (review-quality.json) ----

Review_Quality_Outcome :: struct {
	ts:       i64,
	approved: bool,
	kind:     string,
}

@(private = "file")
Review_Quality_Store :: struct {
	reset_ts:    i64,
	auto_paused: bool,
	outcomes:    [dynamic]Review_Quality_Outcome,
}

@(private = "file")
review_quality_mu: sync.Mutex

// Tracks eligible Atlas proposal kinds (including v3 typed kinds; empty kind allowed for
// backward-compatible direct calls; "policy" is strictly excluded).
@(private = "file")
review_quality_kind_allowed :: proc(kind: string) -> bool {
	k := strings.to_lower(strings.trim_space(kind), context.temp_allocator)
	switch k {
	case "", "memory", "skill", "skill_patch", "rule_proposal", "triggered_lesson", "hygiene_cleanup", "agents_md_promo", "fix_brief":
		return true
	}
	return false
}

// Exact rational threshold check: decided >= 8 AND dismissed / decided >= 3 / 4 (75%).
@(private = "package")
review_quality_tripped_counts :: proc(decided, dismissed: int) -> bool {
	return decided >= REVIEW_CIRCUIT_BREAKER_MIN_DECISIONS && dismissed * 4 >= decided * 3
}

@(private = "file")
review_quality_load_locked :: proc(path: string, now_unix: i64, allocator := context.temp_allocator) -> (store: Review_Quality_Store, err: string) {
	store.outcomes = make([dynamic]Review_Quality_Outcome, 0, 32, allocator)
	if path == "" do return store, ""
	raw, exists, rerr := memory_read_text_nofollow(path, context.temp_allocator)
	if rerr != "" do return store, rerr
	if !exists do return store, ""
	if len(raw) > REVIEW_QUALITY_FILE_MAX do return store, "review-quality.json exceeds max size"
	if strings.trim_space(raw) == "" do return store, ""

	v, perr := jg.parse_string(raw, .JSON, false, context.temp_allocator)
	if perr != nil do return store, "review-quality.json is corrupt JSON"
	root, rok := v.(json.Object)
	if !rok do return store, "review-quality.json root must be a JSON object"

	#partial switch rv in root["reset_ts"] {
	case json.Integer: store.reset_ts = i64(rv)
	case json.Float:   store.reset_ts = i64(rv)
	}
	if ap, aok := root["auto_paused"].(json.Boolean); aok {
		store.auto_paused = bool(ap)
	}

	arr, aok := root["outcomes"].(json.Array)
	if !aok do return store, ""

	cutoff := now_unix - REVIEW_QUALITY_RETENTION_SECS
	for item in arr {
		if len(store.outcomes) >= REVIEW_QUALITY_MAX_ENTRIES * 2 do break
		o, ok := item.(json.Object)
		if !ok do continue
		ts: i64 = 0
		#partial switch tv in o["ts"] {
		case json.Integer: ts = i64(tv)
		case json.Float:   ts = i64(tv)
		}
		if ts < cutoff do continue
		out_s, ook := o["outcome"].(json.String)
		if !ook || (out_s != "approved" && out_s != "dismissed") do continue
		k_s, _ := o["kind"].(json.String)
		append(&store.outcomes, Review_Quality_Outcome{
			ts       = ts,
			approved = out_s == "approved",
			kind     = strings.clone(string(k_s), allocator),
		})
	}
	return store, ""
}

@(private = "file")
review_quality_save_locked :: proc(path: string, store: Review_Quality_Store) -> (ok: bool, err: string) {
	if path == "" do return false, "review-quality path unavailable"
	dir := filepath.dir(path)
	real_dir, derr := memory_ensure_dir_nofollow(dir)
	if derr != "" do return false, derr

	entries := store.outcomes[:]
	start := len(entries) > REVIEW_QUALITY_MAX_ENTRIES ? len(entries) - REVIEW_QUALITY_MAX_ENTRIES : 0
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"version":1,"reset_ts":%d,"auto_paused":%v,"outcomes":[`, store.reset_ts, store.auto_paused)
	for i in start ..< len(entries) {
		if i > start do strings.write_byte(&b, ',')
		e := entries[i]
		fmt.sbprintf(&b, `{{"ts":%d,"outcome":`, e.ts)
		json_quote(&b, e.approved ? "approved" : "dismissed")
		if e.kind != "" {
			strings.write_string(&b, `,"kind":`)
			json_quote(&b, e.kind)
		}
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, "]}\n")
	return memory_write_atomic(real_dir, fmt.tprintf("%s/%s", real_dir, filepath.base(path)), strings.to_string(b))
}

@(private = "file")
review_quality_count_window :: proc(store: Review_Quality_Store, since_ts, now_unix: i64) -> (decided, approved, dismissed: int, dismiss_rate: f64) {
	cutoff := max(since_ts, max(store.reset_ts, now_unix - REVIEW_QUALITY_RETENTION_SECS))
	Item :: struct {
		ts:       i64,
		seq:      int,
		approved: bool,
	}
	elig := make([dynamic]Item, 0, len(store.outcomes), context.temp_allocator)
	for e, idx in store.outcomes {
		if e.ts < cutoff do continue
		if !review_quality_kind_allowed(e.kind) do continue
		append(&elig, Item{ts = e.ts, seq = idx, approved = e.approved})
	}
	if len(elig) == 0 do return 0, 0, 0, 0.0
	slice.sort_by(elig[:], proc(a, b: Item) -> bool {
		if a.ts != b.ts do return a.ts < b.ts
		return a.seq < b.seq
	})
	start := len(elig) > REVIEW_CIRCUIT_BREAKER_MIN_DECISIONS ? len(elig) - REVIEW_CIRCUIT_BREAKER_MIN_DECISIONS : 0
	for it in elig[start:] {
		decided += 1
		if it.approved do approved += 1
		else do dismissed += 1
	}
	if decided > 0 {
		dismiss_rate = f64(dismissed) / f64(decided)
	}
	return decided, approved, dismissed, dismiss_rate
}

// Records a user approve/dismiss decision for a "memory" or "skill" proposal.
// Strictly ignores "policy" (and any non-memory/skill kind).
// If the user approves while the dismissal circuit breaker is tripped, resets the
// dismissal window cleanly (starting fresh with this approval) and clears a
// dismissal-breaker auto-pause (never overriding a manual user pause or undo-rate trip).
review_quality_record_decision :: proc(approved: bool, kind := "", now_override: i64 = 0) -> (ok: bool, err: string) {
	clean_kind := strings.to_lower(memory_sanitize_tag(kind), context.temp_allocator)
	if !review_quality_kind_allowed(clean_kind) do return true, ""

	path := review_quality_path(context.temp_allocator)
	if path == "" do return false, ""
	now := now_override > 0 ? now_override : (time.now()._nsec / 1_000_000_000)
	ts := now_override > 0 ? now_override : max(now, state.settings.learning_resumed_ts)

	unpause_auto := false
	{
		sync.lock(&review_quality_mu)
		defer sync.unlock(&review_quality_mu)

		store, lerr := review_quality_load_locked(path, now, context.temp_allocator)
		if lerr != "" {
			store = Review_Quality_Store{
				outcomes = make([dynamic]Review_Quality_Outcome, 0, 8, context.temp_allocator),
			}
		}

		if approved {
			dec, _, dis, _ := review_quality_count_window(store, state.settings.learning_resumed_ts, now)
			if store.auto_paused || review_quality_tripped_counts(dec, dis) {
				clear(&store.outcomes)
				store.reset_ts = ts
				if store.auto_paused {
					unpause_auto = true
					store.auto_paused = false
				}
			}
		}

		append(&store.outcomes, Review_Quality_Outcome{
			ts       = ts,
			approved = approved,
			kind     = clean_kind,
		})
		ok, err = review_quality_save_locked(path, store)
	}

	if ok && unpause_auto && state.settings.learning_paused {
		undo_window := max(now - 7 * 86400, state.settings.learning_resumed_ts)
		total, reverted := ledger_recent_agent_undo_stats(undo_window)
		undo_tripped := total >= REVIEW_CIRCUIT_BREAKER_MIN_CHANGES && f64(reverted) / f64(total) > REVIEW_CIRCUIT_BREAKER_UNDO_RATIO
		if !undo_tripped {
			state.settings.learning_paused = false
			persist.gen += 1
			window_state_changed()
		}
	}
	return ok, err
}

// Marks whether learning_paused was set by the dismissal-aware circuit breaker.
@(private = "package")
review_quality_set_auto_paused :: proc(paused: bool, now_override: i64 = 0) {
	path := review_quality_path(context.temp_allocator)
	if path == "" do return
	now := now_override > 0 ? now_override : (time.now()._nsec / 1_000_000_000)

	sync.lock(&review_quality_mu)
	defer sync.unlock(&review_quality_mu)

	store, lerr := review_quality_load_locked(path, now, context.temp_allocator)
	if lerr != "" {
		store = Review_Quality_Store{
			outcomes = make([dynamic]Review_Quality_Outcome, 0, 8, context.temp_allocator),
		}
	}
	if store.auto_paused == paused do return
	store.auto_paused = paused
	_, _ = review_quality_save_locked(path, store)
}

review_quality_stats :: proc(since_ts: i64, now_override: i64 = 0) -> (decided, approved, dismissed: int, dismiss_rate: f64) {
	path := review_quality_path(context.temp_allocator)
	if path == "" do return 0, 0, 0, 0.0
	now := now_override > 0 ? now_override : (time.now()._nsec / 1_000_000_000)

	sync.lock(&review_quality_mu)
	defer sync.unlock(&review_quality_mu)

	store, lerr := review_quality_load_locked(path, now, context.temp_allocator)
	if lerr != "" do return 0, 0, 0, 0.0
	return review_quality_count_window(store, since_ts, now)
}

// Returns true when the most recent 8 eligible decisions since max(store.reset_ts, learning_resumed_ts)
// (retained up to 90 days) have count >= 8 AND dismissal rate >= 75%.
review_quality_is_paused :: proc(now_override: i64 = 0) -> bool {
	now := now_override > 0 ? now_override : (time.now()._nsec / 1_000_000_000)
	decided, _, dismissed, _ := review_quality_stats(state.settings.learning_resumed_ts, now)
	return review_quality_tripped_counts(decided, dismissed)
}

review_quality_latest_ts :: proc(now_override: i64 = 0) -> i64 {
	path := review_quality_path(context.temp_allocator)
	if path == "" do return 0
	now := now_override > 0 ? now_override : (time.now()._nsec / 1_000_000_000)

	sync.lock(&review_quality_mu)
	defer sync.unlock(&review_quality_mu)

	store, lerr := review_quality_load_locked(path, now, context.temp_allocator)
	if lerr != "" do return 0
	latest := store.reset_ts
	for e in store.outcomes {
		if e.ts > latest do latest = e.ts
	}
	return latest
}

// Clears outcomes and auto_paused in review-quality.json and advances reset_ts.
// Returns the latest timestamp seen in the store so callers can advance learning_resumed_ts past it.
@(private = "package")
review_quality_reset_store :: proc(now_override: i64 = 0) -> (latest: i64, ok: bool, err: string) {
	now := now_override > 0 ? now_override : (time.now()._nsec / 1_000_000_000)
	path := review_quality_path(context.temp_allocator)
	ok = true
	if path == "" do return 0, true, ""

	sync.lock(&review_quality_mu)
	defer sync.unlock(&review_quality_mu)

	store, lerr := review_quality_load_locked(path, now, context.temp_allocator)
	if lerr != "" {
		store = Review_Quality_Store{
			outcomes = make([dynamic]Review_Quality_Outcome, 0, 8, context.temp_allocator),
		}
	}
	latest = store.reset_ts
	for e in store.outcomes {
		if e.ts > latest do latest = e.ts
	}
	clear(&store.outcomes)
	store.reset_ts = max(now, latest)
	store.auto_paused = false
	ok, err = review_quality_save_locked(path, store)
	return latest, ok, err
}

// Explicitly resets the dismissal-aware circuit breaker and unpauses learning.
review_reset_breaker :: proc(now_override: i64 = 0) -> (ok: bool, err: string) {
	now := now_override > 0 ? now_override : (time.now()._nsec / 1_000_000_000)
	latest, rok, rerr := review_quality_reset_store(now)
	ok = rok
	err = rerr

	latest_all := max(ledger_latest_change_ts(), latest)
	next_resume := max(now, latest_all + 1)
	changed := false
	if state.settings.learning_resumed_ts < next_resume {
		state.settings.learning_resumed_ts = next_resume
		changed = true
	}
	if state.settings.learning_paused {
		state.settings.learning_paused = false
		changed = true
	}
	// Explicitly resets dismissal/undo circuit breakers, Harness Health pause, and unpauses learning.
	atlas_health_clear()
	pi_provider_clear_review_error()
	atlas_live_state_sync()
	if changed {
		persist.gen += 1
		window_state_changed()
	}
	return ok, err
}

// ---- weekly "Learned this week" digest (<data_dir>/metrics/weekly-learned.json) ----

Weekly_Learned_Entry :: struct {
	id:        string,
	text:      string,
	why:       string,
	kind:      string,
	project:   string,
	ts:        i64,
	change_id: u64,
}

@(private = "file")
weekly_learned_mu: sync.Mutex

@(private = "file")
weekly_learned_load_locked :: proc(path: string, now_unix: i64, allocator := context.temp_allocator) -> (entries: [dynamic]Weekly_Learned_Entry, err: string) {
	entries = make([dynamic]Weekly_Learned_Entry, 0, 16, allocator)
	if path == "" do return entries, ""
	raw, exists, rerr := memory_read_text_nofollow(path, context.temp_allocator)
	if rerr != "" do return entries, rerr
	if !exists do return entries, ""
	if len(raw) > WEEKLY_LEARNED_FILE_MAX do return entries, "weekly-learned.json exceeds max size"
	if strings.trim_space(raw) == "" do return entries, ""

	v, perr := jg.parse_string(raw, .JSON, false, context.temp_allocator)
	if perr != nil do return entries, "weekly-learned.json is corrupt JSON"
	root, rok := v.(json.Object)
	if !rok do return entries, "weekly-learned.json root must be a JSON object"
	arr, aok := root["entries"].(json.Array)
	if !aok do return entries, ""

	cutoff := now_unix - WEEKLY_LEARNED_WINDOW_SECS
	str_of :: proc(o: json.Object, k: string, alloc: runtime.Allocator) -> string {
		if s, ok := o[k].(json.String); ok do return strings.clone(string(s), alloc)
		return ""
	}
	for item in arr {
		if len(entries) >= WEEKLY_LEARNED_MAX_ENTRIES * 2 do break
		o, ok := item.(json.Object)
		if !ok do continue
		ts: i64 = 0
		#partial switch tv in o["ts"] {
		case json.Integer: ts = i64(tv)
		case json.Float:   ts = i64(tv)
		}
		if ts < cutoff do continue
		cid: u64 = 0
		#partial switch cv in o["change_id"] {
		case json.Integer:
			if cv > 0 do cid = u64(cv)
		case json.Float:
			if cv > 0 do cid = u64(cv)
		}
		id := str_of(o, "id", allocator)
		txt := str_of(o, "text", allocator)
		if id == "" || txt == "" do continue
		append(&entries, Weekly_Learned_Entry{
			id        = id,
			text      = txt,
			why       = str_of(o, "why", allocator),
			kind      = str_of(o, "kind", allocator),
			project   = str_of(o, "project", allocator),
			ts        = ts,
			change_id = cid,
		})
	}
	return entries, ""
}

@(private = "file")
weekly_learned_save_locked :: proc(path: string, entries: []Weekly_Learned_Entry) -> (ok: bool, err: string) {
	if path == "" do return false, "weekly-learned path unavailable"
	dir := filepath.dir(path)
	real_dir, derr := memory_ensure_dir_nofollow(dir)
	if derr != "" do return false, derr

	start := len(entries) > WEEKLY_LEARNED_MAX_ENTRIES ? len(entries) - WEEKLY_LEARNED_MAX_ENTRIES : 0
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"version":1,"entries":[`)
	for i in start ..< len(entries) {
		if i > start do strings.write_byte(&b, ',')
		e := entries[i]
		strings.write_string(&b, `{"id":`); json_quote(&b, e.id)
		strings.write_string(&b, `,"text":`); json_quote(&b, e.text)
		strings.write_string(&b, `,"why":`); json_quote(&b, e.why)
		strings.write_string(&b, `,"kind":`); json_quote(&b, e.kind)
		strings.write_string(&b, `,"project":`); json_quote(&b, e.project)
		fmt.sbprintf(&b, `,"ts":%d,"change_id":%d}}`, e.ts, e.change_id)
	}
	strings.write_string(&b, "]}\n")
	return memory_write_atomic(real_dir, fmt.tprintf("%s/%s", real_dir, filepath.base(path)), strings.to_string(b))
}

weekly_learned_record :: proc(entry: Weekly_Learned_Entry, now_override: i64 = 0) -> (ok: bool, err: string) {
	path := weekly_learned_path(context.temp_allocator)
	if path == "" do return false, ""
	now := now_override > 0 ? now_override : (time.now()._nsec / 1_000_000_000)

	sync.lock(&weekly_learned_mu)
	defer sync.unlock(&weekly_learned_mu)

	entries, lerr := weekly_learned_load_locked(path, now, context.temp_allocator)
	if lerr != "" {
		entries = make([dynamic]Weekly_Learned_Entry, 0, 8, context.temp_allocator)
	}
	e := entry
	if e.ts <= 0 do e.ts = now
	e.text = cut_utf8(redact_secrets(memory_clean_single_line(e.text)), 240)
	e.why = cut_utf8(redact_secrets(memory_clean_single_line(e.why)), 240)
	e.project = memory_sanitize_tag(e.project)
	e.kind = memory_sanitize_tag(strings.to_lower(e.kind, context.temp_allocator))
	append(&entries, e)
	return weekly_learned_save_locked(path, entries[:])
}

weekly_learned_list :: proc(allocator := context.temp_allocator, now_override: i64 = 0) -> (entries: [dynamic]Weekly_Learned_Entry, err: string) {
	path := weekly_learned_path(context.temp_allocator)
	if path == "" do return make([dynamic]Weekly_Learned_Entry, allocator), ""
	now := now_override > 0 ? now_override : (time.now()._nsec / 1_000_000_000)

	sync.lock(&weekly_learned_mu)
	defer sync.unlock(&weekly_learned_mu)
	return weekly_learned_load_locked(path, now, allocator)
}

// Removes any entry matching `change_id` from weekly-learned.json after a ledger_undo.
weekly_learned_remove_change_id :: proc(change_id: u64, now_override: i64 = 0) {
	if change_id == 0 do return
	path := weekly_learned_path(context.temp_allocator)
	if path == "" do return
	now := now_override > 0 ? now_override : (time.now()._nsec / 1_000_000_000)

	sync.lock(&weekly_learned_mu)
	defer sync.unlock(&weekly_learned_mu)

	entries, lerr := weekly_learned_load_locked(path, now, context.temp_allocator)
	if lerr != "" || len(entries) == 0 do return
	removed := false
	for i := len(entries) - 1; i >= 0; i -= 1 {
		if entries[i].change_id == change_id {
			ordered_remove(&entries, i)
			removed = true
		}
	}
	if removed {
		_, _ = weekly_learned_save_locked(path, entries[:])
	}
}

// Removes any entry matching `mem_id` from weekly-learned.json after archiving or superseding that Recall entry.
weekly_learned_remove_mem_id :: proc(mem_id: string, now_override: i64 = 0) {
	id := strings.trim_space(mem_id)
	if strings.has_prefix(id, "^") do id = strings.trim_space(id[1:])
	if id == "" do return
	path := weekly_learned_path(context.temp_allocator)
	if path == "" do return
	now := now_override > 0 ? now_override : (time.now()._nsec / 1_000_000_000)

	sync.lock(&weekly_learned_mu)
	defer sync.unlock(&weekly_learned_mu)

	entries, lerr := weekly_learned_load_locked(path, now, context.temp_allocator)
	if lerr != "" || len(entries) == 0 do return
	removed := false
	for i := len(entries) - 1; i >= 0; i -= 1 {
		if entries[i].id == id {
			ordered_remove(&entries, i)
			removed = true
		}
	}
	if removed {
		_, _ = weekly_learned_save_locked(path, entries[:])
	}
}
