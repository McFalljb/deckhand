package core

// Persistent State & Cadence for Atlas v2.2 Cluster-Backed Multi-Session Pattern Synthesis.
//
// Store: <data_dir>/metrics/synth-state.json (0600, O_NOFOLLOW, atomic rename, jsonguard,
// capped at <= 200 cluster entries, oldest-pruned).
//
// Keyed by core-issued session_cluster_signature (from session_clusters.odin).
// Enforces:
//   - At most 1 automatic synthesis sweep per 24h (global last_sweep_ts).
//   - Cluster eligibility: support >= 3 over 30d; no pending proposal for that cluster;
//     not in 90-day all-dismissed cooldown; never run before OR (now - last_run_ts >= 7d
//     AND current_session_count >= last_session_count + 2).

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

SYNTH_STATE_MAX_CLUSTERS :: 200
SYNTH_STATE_MAX_BYTES :: 512 * 1024
SYNTH_STATE_MAX_PROPOSAL_IDS :: 16

SYNTH_MIN_SUPPORT :: 3
SYNTH_TOP_CLUSTERS :: 3
SYNTH_SWEEP_INTERVAL_SECS :: i64(24 * 3600)
SYNTH_CLUSTER_COOLDOWN_SECS :: i64(7 * 86400)
SYNTH_CLUSTER_MIN_NEW_SESSIONS :: 2
SYNTH_ALL_DISMISSED_COOLDOWN_SECS :: i64(90 * 86400)

// ---- types ----

Synth_Cluster_State :: struct {
	cluster_sig:            string,
	last_run_ts:            i64,
	last_session_count:     int,
	last_status:            string, // "ok" | "zero_llm_only" | "empty" | "failed" | "skipped"
	all_dismissed_until_ts: i64,
	last_proposal_ids:      [dynamic]string,
	dismissed_proposal_ids: [dynamic]string,
}

Synth_State :: struct {
	last_sweep_ts: i64,
	clusters:      [dynamic]Synth_Cluster_State,
}

@(private = "file")
synth_state_mu: sync.Mutex
@(private = "file")
synth_last_sweep_cached: i64

// ---- paths & helpers ----

synth_state_path :: proc(allocator := context.temp_allocator) -> string {
	mdir := skills_metrics_dir(context.temp_allocator)
	if mdir == "" do return ""
	return fmt.aprintf("%s/synth-state.json", mdir, allocator = allocator)
}

synth_state_destroy :: proc(st: ^Synth_State, allocator := context.allocator) {
	if st == nil do return
	for &cl in st.clusters {
		delete(cl.cluster_sig, allocator)
		delete(cl.last_status, allocator)
		for id in cl.last_proposal_ids do delete(id, allocator)
		delete(cl.last_proposal_ids)
		for id in cl.dismissed_proposal_ids do delete(id, allocator)
		delete(cl.dismissed_proposal_ids)
	}
	delete(st.clusters)
	st.clusters = nil
	st.last_sweep_ts = 0
}

synth_last_sweep_ts_fast :: proc() -> i64 {
	sync.lock(&synth_state_mu)
	defer sync.unlock(&synth_state_mu)
	return synth_last_sweep_cached
}

@(private = "package")
synth_state_reset_cache_for_test :: proc() {
	sync.lock(&synth_state_mu)
	defer sync.unlock(&synth_state_mu)
	synth_last_sweep_cached = 0
}

@(private = "file")
synth_json_i64 :: proc(o: json.Object, k: string) -> i64 {
	#partial switch tv in o[k] {
	case json.Integer: return i64(tv)
	case json.Float:   return i64(tv)
	}
	return 0
}

@(private = "file")
synth_json_int :: proc(o: json.Object, k: string) -> int {
	return int(synth_json_i64(o, k))
}

@(private = "file")
synth_json_str :: proc(o: json.Object, k: string, allocator: runtime.Allocator) -> string {
	if s, ok := o[k].(json.String); ok {
		return strings.clone(string(s), allocator)
	}
	return ""
}

@(private = "file")
synth_json_str_array :: proc(o: json.Object, k: string, cap_items: int, allocator: runtime.Allocator) -> [dynamic]string {
	out := make([dynamic]string, 0, 0, allocator)
	arr, ok := o[k].(json.Array)
	if !ok do return out
	for item in arr {
		if len(out) >= cap_items do break
		s, sok := item.(json.String)
		if !sok do continue
		t := strings.trim_space(string(s))
		if t == "" do continue
		append(&out, strings.clone(t, allocator))
	}
	return out
}

// ---- persistence (0600, O_NOFOLLOW, atomic write, jsonguard, <= 200 cap) ----

@(private = "file")
synth_state_load_locked :: proc(allocator := context.temp_allocator) -> (st: Synth_State, err: string) {
	st.clusters = make([dynamic]Synth_Cluster_State, 0, 0, allocator)
	path := synth_state_path(context.temp_allocator)
	if path == "" do return st, "metrics directory unavailable"

	raw, exists, rerr := memory_read_text_nofollow(path, context.temp_allocator)
	if rerr != "" do return st, rerr
	if !exists || strings.trim_space(raw) == "" {
		synth_last_sweep_cached = 0
		return st, ""
	}
	if len(raw) > SYNTH_STATE_MAX_BYTES do return st, "synth-state.json exceeds max size"

	v, perr := jg.parse_string(raw, .JSON, false, context.temp_allocator)
	if perr != nil do return st, "synth-state.json is corrupt JSON"
	root, rok := v.(json.Object)
	if !rok do return st, "synth-state.json root must be a JSON object"

	st.last_sweep_ts = synth_json_i64(root, "last_sweep_ts")
	synth_last_sweep_cached = st.last_sweep_ts

	if arr, aok := root["clusters"].(json.Array); aok {
		for item in arr {
			if len(st.clusters) >= SYNTH_STATE_MAX_CLUSTERS do break
			o, ok := item.(json.Object)
			if !ok do continue
			sig := synth_json_str(o, "cluster_sig", allocator)
			if sig == "" do continue
			append(&st.clusters, Synth_Cluster_State{
				cluster_sig            = sig,
				last_run_ts            = synth_json_i64(o, "last_run_ts"),
				last_session_count     = synth_json_int(o, "last_session_count"),
				last_status            = synth_json_str(o, "last_status", allocator),
				all_dismissed_until_ts = synth_json_i64(o, "all_dismissed_until_ts"),
				last_proposal_ids      = synth_json_str_array(o, "last_proposal_ids", SYNTH_STATE_MAX_PROPOSAL_IDS, allocator),
				dismissed_proposal_ids = synth_json_str_array(o, "dismissed_proposal_ids", SYNTH_STATE_MAX_PROPOSAL_IDS, allocator),
			})
		}
	}
	return st, ""
}

// Prunes cluster entries down to <= SYNTH_STATE_MAX_CLUSTERS keeping the most recently run
// (or longest-cooldown) entries.
@(private = "file")
synth_state_prune_cap :: proc(clusters: []Synth_Cluster_State, allocator := context.temp_allocator) -> []Synth_Cluster_State {
	if len(clusters) <= SYNTH_STATE_MAX_CLUSTERS do return clusters
	idx := make([]int, len(clusters), context.temp_allocator)
	for i in 0 ..< len(clusters) do idx[i] = i
	// Sort indices by recency descending so we keep the newest SYNTH_STATE_MAX_CLUSTERS entries.
	// Deterministic tie-break on cluster_sig.
	Sort_Item :: struct {
		i:   int,
		ts:  i64,
		sig: string,
	}
	items := make([]Sort_Item, len(clusters), context.temp_allocator)
	for cl, i in clusters {
		ts := max(cl.last_run_ts, cl.all_dismissed_until_ts)
		items[i] = Sort_Item{i = i, ts = ts, sig = cl.cluster_sig}
	}
	slice.sort_by(items, proc(a, b: Sort_Item) -> bool {
		if a.ts != b.ts do return a.ts > b.ts
		return a.sig < b.sig
	})
	kept := make([]Synth_Cluster_State, SYNTH_STATE_MAX_CLUSTERS, allocator)
	for k in 0 ..< SYNTH_STATE_MAX_CLUSTERS {
		kept[k] = clusters[items[k].i]
	}
	return kept
}

@(private = "file")
synth_state_save_locked :: proc(st: Synth_State) -> (ok: bool, err: string) {
	path := synth_state_path(context.temp_allocator)
	if path == "" do return false, "metrics directory unavailable"
	dir := filepath.dir(path)
	real_dir, derr := memory_ensure_dir_nofollow(dir)
	if derr != "" do return false, derr

	kept := synth_state_prune_cap(st.clusters[:], context.temp_allocator)

	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"version":1,"last_sweep_ts":%d,"clusters":[`, st.last_sweep_ts)
	for cl, i in kept {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"cluster_sig":`); json_quote(&b, cl.cluster_sig)
		fmt.sbprintf(&b, `,"last_run_ts":%d,"last_session_count":%d,"last_status":`, cl.last_run_ts, cl.last_session_count)
		json_quote(&b, cl.last_status)
		fmt.sbprintf(&b, `,"all_dismissed_until_ts":%d,"last_proposal_ids":[`, cl.all_dismissed_until_ts)
		for pid, j in cl.last_proposal_ids {
			if j > 0 do strings.write_byte(&b, ',')
			json_quote(&b, pid)
		}
		strings.write_string(&b, `],"dismissed_proposal_ids":[`)
		for pid, j in cl.dismissed_proposal_ids {
			if j > 0 do strings.write_byte(&b, ',')
			json_quote(&b, pid)
		}
		strings.write_string(&b, `]}`)
	}
	strings.write_string(&b, "]}\n")

	dest := fmt.tprintf("%s/%s", real_dir, filepath.base(path))
	wok, werr := memory_write_atomic(real_dir, dest, strings.to_string(b))
	if wok {
		synth_last_sweep_cached = st.last_sweep_ts
	}
	return wok, werr
}

synth_state_load :: proc(allocator := context.temp_allocator) -> (st: Synth_State, err: string) {
	sync.lock(&synth_state_mu)
	defer sync.unlock(&synth_state_mu)
	return synth_state_load_locked(allocator)
}

synth_state_save :: proc(st: Synth_State) -> (ok: bool, err: string) {
	sync.lock(&synth_state_mu)
	defer sync.unlock(&synth_state_mu)
	return synth_state_save_locked(st)
}

synth_state_find_cluster :: proc(st: ^Synth_State, cluster_sig: string) -> ^Synth_Cluster_State {
	if st == nil || cluster_sig == "" do return nil
	for &cl in st.clusters {
		if cl.cluster_sig == cluster_sig do return &cl
	}
	return nil
}

// ---- eligibility & cadence checks (pure) ----

// Returns true if an automatic synthesis sweep is allowed (>= 24h since last_sweep_ts).
synth_sweep_is_due :: proc(st: Synth_State, now_unix: i64) -> bool {
	if st.last_sweep_ts <= 0 do return true
	return now_unix - st.last_sweep_ts >= SYNTH_SWEEP_INTERVAL_SECS
}

// Checks whether a cluster is eligible for synthesis right now.
// Returns (eligible, reason) where reason is "" when eligible or a concise human-readable
// explanation when skipped.
synth_cluster_check_eligibility :: proc(
	st: ^Synth_State,
	cluster_sig: string,
	support_count: int,
	has_pending_proposal: bool,
	now_unix: i64,
) -> (eligible: bool, reason: string) {
	if cluster_sig == "" do return false, "missing cluster signature"
	if support_count < SYNTH_MIN_SUPPORT {
		return false, "below minimum support (need >= 3 sessions)"
	}
	if has_pending_proposal {
		return false, "pending proposal already in inbox"
	}
	entry := synth_state_find_cluster(st, cluster_sig)
	if entry == nil do return true, ""

	if entry.all_dismissed_until_ts > 0 && now_unix < entry.all_dismissed_until_ts {
		return false, "90-day cooldown after all proposals dismissed"
	}
	if entry.last_run_ts > 0 {
		elapsed := now_unix - entry.last_run_ts
		if elapsed < SYNTH_CLUSTER_COOLDOWN_SECS {
			return false, "7-day cluster cooldown active"
		}
		// Within a 30-day rolling window, require support_count to have grown by >= 2.
		// Once a full 30-day window has elapsed, every session in the current cluster (support >= 3)
		// is strictly newer than last_run_ts so steady-rate recurring patterns are never starved.
		if elapsed < 30 * 86400 && support_count < entry.last_session_count + SYNTH_CLUSTER_MIN_NEW_SESSIONS {
			return false, "need at least 2 new sessions since last synthesis"
		}
	}
	return true, ""
}

// Returns true only for completed outcomes that should start the 7-day + >=2-new-sessions
// cluster cooldown. Transient failures/timeouts/budget-exhaustion do NOT burn cluster cooldown.
@(private = "file")
synth_status_consumes_cooldown :: proc(status: string) -> bool {
	switch status {
	case "ok", "no_proposals", "step1_only", "skipped_empty":
		return true
	}
	return false
}

// Records a cluster synthesis run (and optionally updates last_sweep_ts).
// Only completed outcomes ("ok", "no_proposals", "step1_only") update last_run_ts and
// last_session_count; failures/timeouts/budget_exhausted record last_status and last_sweep_ts
// without burning the 7-day cluster cooldown.
synth_state_record_run :: proc(
	cluster_sig: string,
	session_count: int,
	status: string,
	proposal_ids: []string,
	update_sweep_ts := true,
	now_unix: i64 = 0,
) -> (ok: bool, err: string) {
	now := now_unix > 0 ? now_unix : time.time_to_unix(time.now())
	burn_cooldown := synth_status_consumes_cooldown(status)

	sync.lock(&synth_state_mu)
	defer sync.unlock(&synth_state_mu)

	st, lerr := synth_state_load_locked(context.temp_allocator)
	if lerr != "" do return false, lerr

	if update_sweep_ts {
		st.last_sweep_ts = now
	}

	if cluster_sig != "" {
		existing := synth_state_find_cluster(&st, cluster_sig)
		if existing == nil {
			ids := make([dynamic]string, 0, min(len(proposal_ids), SYNTH_STATE_MAX_PROPOSAL_IDS), context.temp_allocator)
			for pid in proposal_ids {
				if len(ids) >= SYNTH_STATE_MAX_PROPOSAL_IDS do break
				if strings.trim_space(pid) != "" do append(&ids, pid)
			}
			append(&st.clusters, Synth_Cluster_State{
				cluster_sig        = cluster_sig,
				last_run_ts        = burn_cooldown ? now : 0,
				last_session_count = burn_cooldown ? session_count : 0,
				last_status        = status,
				last_proposal_ids  = ids,
			})
		} else {
			existing.last_status = status
			if burn_cooldown {
				existing.last_run_ts = now
				existing.last_session_count = session_count
				clear(&existing.last_proposal_ids)
				clear(&existing.dismissed_proposal_ids)
				for pid in proposal_ids {
					if len(existing.last_proposal_ids) >= SYNTH_STATE_MAX_PROPOSAL_IDS do break
					if strings.trim_space(pid) != "" do append(&existing.last_proposal_ids, pid)
				}
			} else if len(proposal_ids) > 0 {
				for pid in proposal_ids {
					if len(existing.last_proposal_ids) >= SYNTH_STATE_MAX_PROPOSAL_IDS do break
					t := strings.trim_space(pid)
					if t == "" do continue
					dup := false
					for ex in existing.last_proposal_ids {
						if ex == t {
							dup = true
							break
						}
					}
					if !dup do append(&existing.last_proposal_ids, t)
				}
			}
		}
	}

	return synth_state_save_locked(st)
}

// Records only global last_sweep_ts (e.g. when a sweep ran and found no eligible clusters).
synth_state_record_sweep :: proc(now_unix: i64 = 0) -> (ok: bool, err: string) {
	return synth_state_record_run("", 0, "", nil, update_sweep_ts = true, now_unix = now_unix)
}

// Called when a pending proposal with a non-empty cluster_sig is dismissed with remember=true
// ("Don't ask again"). Once every proposal in that cluster's last_proposal_ids has been
// dismissed with remember=true, sets the 90-day all_dismissed_until_ts cooldown.
synth_state_on_proposal_dismissed :: proc(cluster_sig, proposal_id: string, remembered: bool, now_unix: i64 = 0) {
	if !remembered || cluster_sig == "" || proposal_id == "" do return
	now := now_unix > 0 ? now_unix : time.time_to_unix(time.now())

	sync.lock(&synth_state_mu)
	defer sync.unlock(&synth_state_mu)

	st, lerr := synth_state_load_locked(context.temp_allocator)
	if lerr != "" do return

	cl := synth_state_find_cluster(&st, cluster_sig)
	if cl == nil do return

	already := false
	for d in cl.dismissed_proposal_ids {
		if d == proposal_id {
			already = true
			break
		}
	}
	if !already && len(cl.dismissed_proposal_ids) < SYNTH_STATE_MAX_PROPOSAL_IDS {
		append(&cl.dismissed_proposal_ids, proposal_id)
	}

	if len(cl.last_proposal_ids) > 0 {
		all_dismissed := true
		for pid in cl.last_proposal_ids {
			found := false
			for d in cl.dismissed_proposal_ids {
				if d == pid {
					found = true
					break
				}
			}
			if !found {
				all_dismissed = false
				break
			}
		}
		if all_dismissed {
			cl.all_dismissed_until_ts = now + SYNTH_ALL_DISMISSED_COOLDOWN_SECS
		}
	}

	_, _ = synth_state_save_locked(st)
}
