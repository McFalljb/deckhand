package core

// Zero-LLM Weekly Subtraction Curator & Rate-Normalised Verification.
//
// Trigger & threading:
//   - core thread: `curator_sweep_capture_request` runs inside atlas_problems_refresh_snap_capture and
//     does an in-memory 7-day check against atlas_cases_last_curator_scan_ts_fast() (ZERO disk I/O),
//     gated on atlas_learning_active(). When due it records a request plus a snapshot of active
//     registered project roots (state.projects is only read here, on the core thread).
//   - memory_sync_worker: `curator_sweep_from_worker` runs after the post-pass problem refresh / Case
//     sync, re-checks the persisted last_curator_scan_ts, and runs ONE deterministic pass. It is the
//     single writer of atlas-cases.json for that pass; last_curator_scan_ts is set only after success.
//   - No LLM, ever.
//
// Each pass:
//   1. Recomputes the live inventory (skills + papercuts) into atlas-cases.json `curator_inventory`.
//   2. Verifies `applied` Cases 7–14 days after apply against their own counter.
// (Its hygiene Cases and cards, and their approval, were removed in loop v4 X2.)

import "core:fmt"
import "core:os"
import "core:slice"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:time"
import sq "../sqlite"

CURATOR_SWEEP_INTERVAL_SECS :: i64(7 * 86400)
CURATOR_SWEEP_RETRY_SECS :: i64(3600) // in-memory backoff after a failed pass
CURATOR_VERIFY_MIN_SECS :: i64(7 * 86400)
CURATOR_VERIFY_FINAL_SECS :: i64(14 * 86400)
CURATOR_BASELINE_SECS :: i64(14 * 86400) // op-scoped baseline window, anchored at apply

// ---- core-thread request (zero disk I/O) ----

@(private = "file")
curator_sweep_mu: sync.Mutex
@(private = "file")
curator_sweep_pending: bool
@(private = "file")
curator_sweep_retry_after_s: i64

@(private = "package")
curator_sweep_test_worker_runs: int // atomic, tests only: passes started from memory_sync_worker
@(private = "package")
curator_sweep_test_worker_thread: int // atomic, tests only: thread id of the last worker pass

@(private = "package")
curator_sweep_reset_for_test :: proc() {
	sync.lock(&curator_sweep_mu)
	defer sync.unlock(&curator_sweep_mu)
	curator_sweep_pending = false
	curator_sweep_retry_after_s = 0
	when ODIN_TEST {
		sync.atomic_store(&curator_sweep_test_worker_runs, 0)
		sync.atomic_store(&curator_sweep_test_worker_thread, 0)
	}
}

@(private = "package")
curator_sweep_is_pending :: proc() -> bool {
	sync.lock(&curator_sweep_mu)
	defer sync.unlock(&curator_sweep_mu)
	return curator_sweep_pending
}

// In-memory 7-day check (ZERO disk I/O: safe on core_tick).
@(private = "package")
curator_sweep_due_fast :: proc(now_s: i64, learning_active: bool) -> bool {
	if !learning_active do return false
	last := atlas_cases_last_curator_scan_ts_fast()
	if last > 0 && now_s - last < CURATOR_SWEEP_INTERVAL_SECS do return false
	sync.lock(&curator_sweep_mu)
	defer sync.unlock(&curator_sweep_mu)
	return now_s >= curator_sweep_retry_after_s
}

// Called on the core thread from atlas_problems_refresh_snap_capture whenever a sync pass is queued.
@(private = "package")
curator_sweep_capture_request :: proc(now_s: i64, learning_active: bool) {
	if !curator_sweep_due_fast(now_s, learning_active) do return
	sync.lock(&curator_sweep_mu)
	defer sync.unlock(&curator_sweep_mu)
	curator_sweep_pending = true
}

// Runs on memory_sync_worker after the post-pass problem refresh. No-op unless a request is pending.
@(private = "package")
curator_sweep_from_worker :: proc(snap: Atlas_Problems_Refresh_Snap, cancel: ^bool) {
	sync.lock(&curator_sweep_mu)
	if !curator_sweep_pending {
		sync.unlock(&curator_sweep_mu)
		return
	}
	curator_sweep_pending = false
	sync.unlock(&curator_sweep_mu)

	when ODIN_TEST {
		sync.atomic_add(&curator_sweep_test_worker_runs, 1)
		sync.atomic_store(&curator_sweep_test_worker_thread, sync.current_thread_id())
	}

	now := snap.now_s > 0 ? snap.now_s : time.time_to_unix(time.now())
	res, err := curator_sweep_run(Curator_Sweep_Opts{
		now_s           = now,
		learning_active = snap.learning_active,
		db_path         = snap.db_path,
		scope           = snap.scope,
		tz_off_s        = snap.tz_off_s,
		retention_days  = snap.retention_days,
		cancel          = cancel,
	})

	sync.lock(&curator_sweep_mu)
	if err != "" {
		curator_sweep_retry_after_s = now + CURATOR_SWEEP_RETRY_SECS
	} else if res.next_due_s > 0 {
		curator_sweep_retry_after_s = res.next_due_s
	}
	sync.unlock(&curator_sweep_mu)
}

// ---- pass ----

Curator_Sweep_Opts :: struct {
	now_s:           i64,
	learning_active: bool,
	force:           bool, // ignore the 7-day check (tests)
	db_path:         string,
	scope:           Memory_Scope,
	tz_off_s:        i64,
	retention_days:  int,
	cancel:          ^bool,
}

Curator_Sweep_Result :: struct {
	ran:              bool,
	skipped_reason:   string, // "learning_off" | "not_due" | "cancelled"
	next_due_s:       i64,
	inventory:        Atlas_Curator_Inventory,
	verified:         int,
	no_effect:        int,
	regressed:        int,
	inconclusive:     int,
	unverifiable:     int,
	awaiting:         int, // applied Cases still inside their 7–14 day window
}

@(private = "file")
curator_cancelled :: proc(c: ^bool) -> bool {
	return c != nil && sync.atomic_load(c)
}

curator_sweep_run :: proc(opts: Curator_Sweep_Opts) -> (res: Curator_Sweep_Result, err: string) {
	now := opts.now_s > 0 ? opts.now_s : time.time_to_unix(time.now())
	if !opts.learning_active {
		res.skipped_reason = "learning_off"
		return res, ""
	}

	last, lerr := atlas_cases_last_curator_scan_ts_load()
	if lerr != "" do return res, lerr
	if !opts.force && last > 0 && now - last < CURATOR_SWEEP_INTERVAL_SECS {
		res.skipped_reason = "not_due"
		res.next_due_s = last + CURATOR_SWEEP_INTERVAL_SECS
		return res, ""
	}

	// 1. Live inventory (fixes the stale "0 skills / 0 papercuts" report: recomputed every pass).
	res.inventory = curator_collect_inventory(now)
	if _, ierr := atlas_cases_set_curator_inventory(res.inventory); ierr != "" do return res, ierr
	if curator_cancelled(opts.cancel) {
		res.skipped_reason = "cancelled"
		return res, ""
	}

	db: ^sq.DB = nil
	if opts.db_path != "" && os.exists(opts.db_path) {
		if ro, rerr := sq.open_readonly_wal(opts.db_path, busy_ms = 100); rerr == "" && ro != nil {
			db = ro
		}
	}
	defer if db != nil do sq.close(db)

	// 2. Closed-loop rate-normalised verification of applied Cases.
	if verr := curator_verify_applied_cases(db, opts, now, &res); verr != "" do return res, verr
	if curator_cancelled(opts.cancel) {
		res.skipped_reason = "cancelled"
		return res, ""
	}

	if _, terr := atlas_cases_set_last_curator_scan_ts(now); terr != "" do return res, terr
	res.ran = true
	res.next_due_s = now + CURATOR_SWEEP_INTERVAL_SECS
	return res, ""
}

// ---- 1. inventory ----

@(private = "package")
curator_collect_inventory :: proc(now: i64) -> Atlas_Curator_Inventory {
	inv := Atlas_Curator_Inventory{ts = now}
	if recs, serr := skills_scan_all(context.temp_allocator); serr == "" {
		inv.skills = len(recs)
		for r in recs {
			if r.meta.created_by == "agent" do inv.agent_skills += 1
		}
	}
	inv.papercuts = len(papercut_read_entries(memory_store_dir(), "", "", context.temp_allocator))
	return inv
}

// ---- 2. verification ----

@(private = "file")
curator_parse_counter_query :: proc(cq: string) -> (detector, key: string, ok: bool) {
	if !strings.has_prefix(cq, "detector=") do return "", "", false
	idx := strings.index(cq, ";key=")
	if idx < 0 do return "", "", false
	detector = cq[len("detector="):idx]
	key = cq[idx + len(";key="):]
	return detector, key, detector != "" && key != ""
}

// Papercut counter for one target over [from_s, to_s): hits = distinct reporting root sessions; uses =
// distinct sessions that actually USED the target (the same rule for baseline and post):
//   - tool: root sessions with a tool call of that tool (tool name, op class, or `bash:<name>` op);
//   - skill: sessions the skill was delivered in (exposure log, non-holdout);
//   - anything else (e.g. `deckhand`) has no per-session usage measure: measured = false.
// Reporters always count as users. measured = false when the index / exposure log is unavailable.
@(private = "file")
curator_papercut_window :: proc(
	db: ^sq.DB,
	root_map: ^Atlas_Root_Session_Map,
	entries: []Papercut_Entry,
	stamps: map[string]Atlas_Stamped_Papercut,
	target_kind, target_name: string,
	from_s, to_s: i64,
) -> (hits, uses: int, measured: bool) {
	reporters := make(map[string]struct{}, 8, context.temp_allocator)
	for e in entries {
		if e.target_kind != target_kind || e.target_name != target_name do continue
		if e.ts < from_s || e.ts >= to_s do continue
		raw := ""
		if sp, has := stamps[e.id]; has && e.core_stamped && sp.root_session_key != "" {
			raw = sp.root_session_key
		} else {
			raw = e.session_id
		}
		rk := raw != "" ? atlas_root_session_map_lookup(root_map, raw, "", "", context.temp_allocator) : ""
		if rk == "" do rk = fmt.tprintf("entry:%s", e.id)
		reporters[rk] = {}
	}
	n_users := 0
	switch target_kind {
	case "tool":
		if db == nil do return 0, 0, false
		st, perr := sq.prepare(db, `
			SELECT DISTINCT s.session_id, s.path, s.parent_session_id FROM tool_calls tc
			JOIN sources s ON s.source_id = tc.source_id
			LEFT JOIN tool_strings tn ON tn.id = tc.tool_id
			LEFT JOIN tool_strings op ON op.id = tc.op_id
			WHERE s.kind = 'transcript' AND tc.ts_ms >= ?1 AND tc.ts_ms < ?2
			  AND (tn.val = ?3 OR op.val = ?3 OR op.val = ?4 OR substr(op.val, 1, length(?5)) = ?5)
		`)
		if perr != "" || st == nil do return 0, 0, false
		defer sq.finalize(st)
		sq.bind_int64(st, 1, from_s * 1000)
		sq.bind_int64(st, 2, to_s * 1000)
		sq.bind_text(st, 3, target_name)
		sq.bind_text(st, 4, fmt.tprintf("bash:%s", target_name))
		sq.bind_text(st, 5, fmt.tprintf("bash:%s ", target_name))
		users := make(map[string]struct{}, 16, context.temp_allocator)
		rc := sq.step(st)
		for rc == sq.ROW {
			rk := atlas_root_session_map_lookup(root_map, sq.column_text(st, 0), sq.column_text(st, 1), sq.column_text(st, 2), context.temp_allocator)
			if rk != "" do users[rk] = {}
			rc = sq.step(st)
		}
		if rc != sq.DONE do return 0, 0, false
		for rk in reporters do users[rk] = {}
		n_users = len(users)
	case "skill":
		sess, ok := exposure_log_sessions_in_window(target_name, "skill", from_s, to_s)
		if !ok do return 0, 0, false
		n_users = max(len(sess), len(reporters)) // session hashes and root keys are different units
	case:
		return 0, 0, false
	}
	return len(reporters), n_users, true
}

// Baseline (saved once) or the counter over [from_s, to_s) for one non-hygiene Case.
@(private = "file")
Curator_Verify_Ctx :: struct {
	db:         ^sq.DB,
	scope:      Memory_Scope,
	root_map:   ^Atlas_Root_Session_Map,
	pc_entries: []Papercut_Entry,
	pc_stamps:  map[string]Atlas_Stamped_Papercut,
}

@(private = "file")
curator_case_counter :: proc(vc: ^Curator_Verify_Ctx, c: Atlas_Case, from_s, to_s: i64) -> (hits, uses: int, measured: bool) {
	if c.source_kind == "papercut" {
		return curator_papercut_window(vc.db, vc.root_map, vc.pc_entries, vc.pc_stamps, c.target_kind, c.target_name, from_s, to_s)
	}
	det, key, ok := curator_parse_counter_query(c.counter_query)
	if !ok || vc.db == nil do return 0, 0, false
	// Op-scoped: the op set comes from the pre-apply window for both baseline and post.
	op_from, op_to := c.applied_ts - CURATOR_BASELINE_SECS, c.applied_ts
	h, u, m, err := atlas_problems_count_case_window(vc.db, vc.scope, det, key, op_from, op_to, from_s, to_s)
	return h, u, err == "" && m
}

@(private = "file")
curator_verify_applied_cases :: proc(db: ^sq.DB, opts: Curator_Sweep_Opts, now: i64, res: ^Curator_Sweep_Result) -> string {
	applied, lerr := atlas_cases_list("applied", "", context.temp_allocator)
	if lerr != "" do return lerr

	has_papercut := false
	for c in applied {
		if c.source_kind == "papercut" do has_papercut = true
	}
	root_map: Atlas_Root_Session_Map
	vc := Curator_Verify_Ctx{db = db, scope = opts.scope, root_map = &root_map}
	if has_papercut {
		root_map = atlas_root_session_map_build(db, preserve_subagent = false, allocator = context.temp_allocator)
		vc.pc_entries = papercut_read_entries(memory_store_dir(), "", "", context.temp_allocator)[:]
		vc.pc_stamps, _ = atlas_cases_stamped_papercuts_snapshot(context.temp_allocator)
	}

	cur_ver := TOOL_CALLS_NORMALIZER_VER
	for c in applied {
		if curator_cancelled(opts.cancel) do break
		if c.applied_ts <= 0 do continue
		age := now - c.applied_ts

		if c.source_kind == "hygiene" {
			if age < CURATOR_VERIFY_MIN_SECS {
				res.awaiting += 1
				continue
			}
			_, summary := atlas_case_evaluate_verification(c, 0, 0, cur_ver)
			wrote, err := atlas_cases_record_verification(c.case_id, "unverifiable", summary, 0, 0, now_override = now)
			if err != "" do return err
			if wrote do res.unverifiable += 1
			continue
		}

		// Baseline over the window anchored at apply, saved on the first pass (even before day 7)
		// and never recomputed afterwards.
		base_h, base_u := c.baseline_hits, c.baseline_uses
		base_ok := base_u > 0
		if !base_ok {
			bh, bu, bm := curator_case_counter(&vc, c, c.applied_ts - CURATOR_BASELINE_SECS, c.applied_ts)
			if bm && bu > 0 {
				base_h, base_u, base_ok = bh, bu, true
				if _, serr := atlas_cases_set_baseline(c.case_id, c.applied_ts, bh, bu); serr != "" do return serr
			}
		}
		if age < CURATOR_VERIFY_MIN_SECS {
			res.awaiting += 1
			continue
		}
		final := age >= CURATOR_VERIFY_FINAL_SECS

		eval := c
		post_hits, post_uses := 0, 0
		measured := false
		if base_ok {
			eval.baseline_hits = base_h
			eval.baseline_uses = base_u
			eval.baseline_rate = f64(base_h) / f64(base_u)
			ph, pu, pm := curator_case_counter(&vc, c, c.applied_ts, now + 1)
			if pm {
				measured = true
				post_hits, post_uses = ph, pu
			}
		}

		status, summary: string
		stamp := false
		if c.normalizer_ver <= 0 || c.normalizer_ver != cur_ver {
			status, summary = atlas_case_evaluate_verification(eval, post_hits, post_uses, cur_ver)
		} else if !measured {
			if !final {
				res.awaiting += 1
				continue
			}
			status = "inconclusive"
			summary = "inconclusive: no per-use counter for this Case (the fixed op or target was never used before apply, the index is unavailable, or the detector has no per-op uses)"
			if !atlas_case_has_counter(c) {
				// Decided by new evidence, and none came: re-offer only on a new report or session.
				summary = "inconclusive: no new occurrence within 14 days of the fix (this Case has no per-use counter)"
				stamp = true
			}
		} else {
			status, summary = atlas_case_evaluate_verification(eval, post_hits, post_uses, cur_ver)
			// Wait for more exercise inside the window; force the final verdict by 14 days.
			if status == "inconclusive" && post_uses < 5 && !final {
				res.awaiting += 1
				continue
			}
		}

		bh_arg, bu_arg := -1, -1
		if base_ok do bh_arg, bu_arg = base_h, base_u
		wrote, err := atlas_cases_record_verification(c.case_id, status, summary, post_hits, post_uses, bh_arg, bu_arg, now, stamp_watermark = stamp)
		if err != "" do return err
		if !wrote do continue // the Case left `applied` meanwhile: never overwrite it
		switch status {
		case "verified":     res.verified += 1
		case "no_effect":    res.no_effect += 1
		case "regressed":    res.regressed += 1
		case "inconclusive": res.inconclusive += 1
		}
	}
	return ""
}
