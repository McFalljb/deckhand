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
//   3. Builds Hygiene Cases (source_kind "hygiene", tier 4, stable case_id) and stages at most
//      CURATOR_SWEEP_MAX_CARDS Inbox cards, priority (d) migration (first v3 scan only) > (a) duplicate
//      consolidation > (c) repo AGENTS.md promotion > (b) dead-weight archive. Every other Hygiene Case
//      stays `observed`; Case mutes and remembered proposal rejections are respected.
//
// Approval (`curator_hygiene_cleanup_approve`, called from proposal_approve_apply) supersedes retired
// lines into ARCHIVE.md through one linked Memory_File_Batch with grouped Ledger undo
// (source + ARCHIVE.md), never touches FORGOTTEN.md or locked/pinned entries, and never mints a
// user-approved survivor: duplicates are retired into the lowest-trust member of their group.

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
CURATOR_SWEEP_MAX_CARDS :: 2
CURATOR_VERIFY_MIN_SECS :: i64(7 * 86400)
CURATOR_VERIFY_FINAL_SECS :: i64(14 * 86400)
CURATOR_DEAD_WEIGHT_DAYS :: 60
CURATOR_AGENTS_MD_MIN_LESSONS :: 2
CURATOR_AGENTS_MD_ACTIVE_DAYS :: 30
CURATOR_DEDUP_MAX_ENTRIES :: 600
CURATOR_CARD_MAX_ITEMS :: 40
// A staged card must survive pending-proposals.json reload caps unchanged (pending_proposals.odin):
// larger sets roll over to later passes and the card says "N of M".
CURATOR_CARD_MAX_TARGETS :: 64
CURATOR_CARD_MAX_CLEANUP_ITEMS :: 128
CURATOR_BASELINE_SECS :: i64(14 * 86400) // op-scoped baseline window, anchored at apply
CURATOR_PREVIEW_TEXT_MAX :: 160
CURATOR_INDEX_KEYS_MAX :: 5000

CURATOR_HYGIENE_PRIO_MIGRATION :: 0
CURATOR_HYGIENE_PRIO_DEDUP :: 1
CURATOR_HYGIENE_PRIO_AGENTS_MD :: 2
CURATOR_HYGIENE_PRIO_DEAD_WEIGHT :: 3
CURATOR_HYGIENE_PRIO_KEYED_LESSON :: 4

@(private = "file")
CURATOR_RECALL_KINDS :: [4]string{"fact", "lesson", "preference", "project"}

// ---- core-thread request (zero disk I/O) ----

@(private = "file")
curator_sweep_mu: sync.Mutex
@(private = "file")
curator_sweep_pending: bool
@(private = "file")
curator_sweep_req_roots: [dynamic]string // heap-owned, guarded by curator_sweep_mu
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
	for r in curator_sweep_req_roots do delete(r, curator_sweep_req_roots.allocator)
	clear(&curator_sweep_req_roots)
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

// Active registered repositories on this Mac (in-memory state.projects; core thread only).
@(private = "file")
curator_sweep_active_project_roots :: proc(now_s: i64, allocator := context.temp_allocator) -> [dynamic]string {
	out := make([dynamic]string, 0, 8, allocator)
	for p in state.projects {
		if p.machine != 0 || p.missing || p.temp || !p.repo || p.cwd == "" do continue
		newest := p.newest != {} ? time.time_to_unix(p.newest) : 0
		active := p.by_hand || (newest > 0 && now_s - newest <= i64(CURATOR_AGENTS_MD_ACTIVE_DAYS) * 86400)
		if !active do continue
		dup := false
		for ex in out {
			if ex == p.cwd {
				dup = true
				break
			}
		}
		if !dup do append(&out, strings.clone(p.cwd, allocator))
	}
	slice.sort(out[:])
	return out
}

// Called on the core thread from atlas_problems_refresh_snap_capture whenever a sync pass is queued.
@(private = "package")
curator_sweep_capture_request :: proc(now_s: i64, learning_active: bool) {
	if !curator_sweep_due_fast(now_s, learning_active) do return
	roots := curator_sweep_active_project_roots(now_s, context.temp_allocator)
	sync.lock(&curator_sweep_mu)
	defer sync.unlock(&curator_sweep_mu)
	if curator_sweep_req_roots.allocator.procedure == nil {
		curator_sweep_req_roots = make([dynamic]string, 0, len(roots), context.allocator)
	}
	for r in curator_sweep_req_roots do delete(r, curator_sweep_req_roots.allocator)
	clear(&curator_sweep_req_roots)
	for r in roots do append(&curator_sweep_req_roots, strings.clone(r, curator_sweep_req_roots.allocator))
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
	roots := make([dynamic]string, 0, len(curator_sweep_req_roots), context.temp_allocator)
	for r in curator_sweep_req_roots do append(&roots, strings.clone(r, context.temp_allocator))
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
		project_roots   = roots[:],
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
	project_roots:   []string,
	cancel:          ^bool,
}

Curator_Sweep_Result :: struct {
	ran:              bool,
	skipped_reason:   string, // "learning_off" | "not_due" | "cancelled"
	first_scan:       bool,
	next_due_s:       i64,
	inventory:        Atlas_Curator_Inventory,
	verified:         int,
	no_effect:        int,
	regressed:        int,
	inconclusive:     int,
	unverifiable:     int,
	awaiting:         int, // applied Cases still inside their 7–14 day window
	hygiene_cases:    int,
	cards_staged:     int,
	staged_case_ids:  [dynamic]string,
}

@(private = "package")
Curator_Hygiene_Candidate :: struct {
	priority:    int,
	case_id:     string,
	title:       string,
	summary:     string,
	target_name: string,
	items:       int,
	proposal:    Pending_Proposal,
}

@(private = "file")
curator_cancelled :: proc(c: ^bool) -> bool {
	return c != nil && sync.atomic_load(c)
}

curator_sweep_run :: proc(opts: Curator_Sweep_Opts) -> (res: Curator_Sweep_Result, err: string) {
	res.staged_case_ids = make([dynamic]string, 0, 2, context.temp_allocator)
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
	res.first_scan = last <= 0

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

	// 3. Hygiene Cases.
	cands := make([dynamic]Curator_Hygiene_Candidate, 0, 8, context.temp_allocator)
	err_sigs, op_classes := curator_index_trigger_keys(db)
	if res.first_scan {
		curator_scan_migration(opts.project_roots, err_sigs, op_classes, now, &cands)
	}
	curator_scan_keyed_lessons(err_sigs, op_classes, &cands)
	curator_scan_duplicates(&cands)
	for root in opts.project_roots {
		if curator_cancelled(opts.cancel) do break
		curator_scan_agents_md(root, &cands)
	}
	curator_scan_dead_weight(now, &cands)
	if curator_cancelled(opts.cancel) {
		res.skipped_reason = "cancelled"
		return res, ""
	}
	when ODIN_TEST {
		if cerr := curator_hygiene_candidates_check(cands[:], res.first_scan); cerr != "" do return res, cerr
	}
	if serr := curator_sync_hygiene_cases(cands[:], now, &res); serr != "" do return res, serr

	if _, terr := atlas_cases_set_last_curator_scan_ts(now); terr != "" do return res, terr
	res.ran = true
	res.next_due_s = now + CURATOR_SWEEP_INTERVAL_SECS
	when ODIN_TEST {
		if rerr := curator_sweep_result_check(res, now); rerr != "" do return res, rerr
	}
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
			wrote, err := atlas_cases_record_verification(c, "unverifiable", summary, 0, 0, now_override = now)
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
				if _, serr := atlas_cases_set_baseline(c, bh, bu); serr != "" do return serr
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
		wrote, err := atlas_cases_record_verification(c, status, summary, post_hits, post_uses, bh_arg, bu_arg, now, stamp_watermark = stamp)
		if err != "" do return err
		if !wrote do continue // the evaluated application is no longer current
		switch status {
		case "verified":     res.verified += 1
		case "no_effect":    res.no_effect += 1
		case "regressed":    res.regressed += 1
		case "inconclusive": res.inconclusive += 1
		}
	}
	return ""
}

// ---- memory entry model shared by the hygiene scanners ----

@(private = "file")
Curator_Mem_Item :: struct {
	id:             string,
	rel:            string,
	kind:           string,
	source:         string,
	text:           string, // full entry text (with inline scope tag)
	compare_text:   string, // text without inline scope tags
	project:        string,
	scope_key:      string,
	scope_projects: []string,
	scope_narrowed: bool, // scope carries harness/model qualifiers
	trigger_kind:   string,
	trigger_key:    string,
	version:        int,
	loaded:         bool,
	locked:         bool,
	pinned:         bool,
	trust:          int,
	order:          int,
}

// Trust order (lowest first): untrusted/unknown (job, atlas_auto, web, tool_output, pasted) < agent
// < user_approved < user.
@(private = "file")
curator_trust_rank :: proc(src: string) -> int {
	switch src {
	case "user":          return 3
	case "user_approved": return 2
	case "agent":         return 1
	}
	return 0
}

@(private = "file")
curator_collect_memory_items :: proc(include_loaded: bool) -> [dynamic]Curator_Mem_Item {
	out := make([dynamic]Curator_Mem_Item, 0, 64, context.temp_allocator)
	mem_dir := memory_store_dir(context.temp_allocator)
	if mem_dir == "" || memory_is_symlink_path(mem_dir) || !os.is_dir(mem_dir) do return out
	md := strings.trim_right(mem_dir, "/")

	Src :: struct {
		rel:    string,
		loaded: bool,
	}
	srcs := make([dynamic]Src, 0, 6, context.temp_allocator)
	if include_loaded {
		append(&srcs, Src{"USER.md", true}, Src{"MEMORY.md", true})
	}
	for k in CURATOR_RECALL_KINDS do append(&srcs, Src{fmt.tprintf("recall/%s.md", k), false})

	order := 0
	for s in srcs {
		raw, exists, rerr := memory_read_text_nofollow(fmt.tprintf("%s/%s", md, s.rel), context.temp_allocator)
		if rerr != "" || !exists || raw == "" do continue
		for ln in strings.split_lines(raw, context.temp_allocator) {
			if memory_line_is_superseded(ln) do continue
			e, ok := memory_parse_entry_line(ln)
			if !ok || e.id == "" do continue
			it := Curator_Mem_Item{
				id           = e.id,
				rel          = s.rel,
				kind         = e.kind,
				source       = e.source,
				text         = memory_clean_single_line(e.text),
				compare_text = memory_clean_single_line(scope_strip_inline_tags(e.text, context.temp_allocator)),
				project      = e.project,
				trigger_kind = e.trigger_kind,
				trigger_key  = e.trigger_key,
				version      = e.version,
				loaded       = s.loaded,
				locked       = e.locked,
				pinned       = curator_memory_line_is_pinned(ln),
				trust        = curator_trust_rank(e.source),
				order        = order,
			}
			if sc, has := scope_parse_inline_tag(e.text, context.temp_allocator); has {
				it.scope_projects = sc.projects
				it.scope_narrowed = sc.invalid || len(sc.harnesses) > 0 || len(sc.models) > 0
				it.scope_key = proposal_scope_key(
					strings.join(sc.projects, ",", context.temp_allocator),
					strings.join(sc.harnesses, ",", context.temp_allocator),
					strings.join(sc.models, ",", context.temp_allocator),
				)
			}
			append(&out, it)
			order += 1
		}
	}
	return out
}

@(private = "file")
curator_clip :: proc(s: string) -> string {
	return cut_utf8(memory_clean_single_line(s), CURATOR_PREVIEW_TEXT_MAX)
}

// "<action>:<id>:<version>:<arg>" (ids and skill slugs never contain ':'; arg may).
@(private = "file")
curator_item :: proc(action, id: string, version: int, arg: string) -> string {
	return fmt.aprintf("%s:%s:%d:%s", action, id, version, arg, allocator = context.temp_allocator)
}

@(private = "file")
Curator_Item :: struct {
	action:  string,
	id:      string,
	version: int,
	arg:     string,
}

@(private = "file")
curator_parse_item :: proc(s: string) -> (it: Curator_Item, ok: bool) {
	parts := strings.split_n(s, ":", 4, context.temp_allocator)
	if len(parts) != 4 do return {}, false
	v, vok := strconv.parse_int(parts[2])
	if !vok do return {}, false
	return Curator_Item{action = parts[0], id = parts[1], version = v, arg = parts[3]}, parts[0] != ""
}

@(private = "package")
curator_recall_rel_ok :: proc(rel: string) -> bool {
	for k in CURATOR_RECALL_KINDS {
		if rel == fmt.tprintf("recall/%s.md", k) do return true
	}
	return false
}

// ---- 3a. Duplicate Consolidation ----

@(private = "file")
curator_dedup_compatible :: proc(a, b: Curator_Mem_Item) -> bool {
	return a.project == b.project && a.scope_key == b.scope_key &&
		a.trigger_kind == b.trigger_kind && a.trigger_key == b.trigger_key
}

@(private = "file")
curator_retirable :: proc(it: Curator_Mem_Item) -> bool {
	return !it.loaded && !it.locked && !it.pinned
}

// Lowest trust first, then earliest file order (deterministic).
@(private = "file")
curator_dedup_pick :: proc(items: []Curator_Mem_Item, members: []int, want_nonret: bool) -> int {
	best := -1
	for m in members {
		if want_nonret && curator_retirable(items[m]) do continue
		if best < 0 || items[m].trust < items[best].trust || (items[m].trust == items[best].trust && items[m].order < items[best].order) {
			best = m
		}
	}
	return best
}

@(private = "file")
Curator_Dedup_Group :: struct {
	survivor: int,
	retired:  [dynamic]int,
}

// Groups polarity-safe semantic near-duplicates (complete-link: every member is a duplicate of every
// other) and picks the survivor that never upgrades trust: when the group holds a non-retirable entry
// (Loaded, locked or pinned) the survivor is the lowest-trust such entry; otherwise the lowest-trust
// member. Only Recall, unlocked, unpinned entries whose trust is >= the survivor's are retired, so the
// merged group always keeps the lowest trust label of what it absorbed.
@(private = "file")
curator_dedup_groups :: proc(items: []Curator_Mem_Item) -> [dynamic]Curator_Dedup_Group {
	groups := make([dynamic]Curator_Dedup_Group, 0, 4, context.temp_allocator)
	n := min(len(items), CURATOR_DEDUP_MAX_ENTRIES)
	assigned := make([]bool, n, context.temp_allocator)
	for i in 0 ..< n {
		if assigned[i] do continue
		members := make([dynamic]int, 0, 4, context.temp_allocator)
		append(&members, i)
		for j in i + 1 ..< n {
			if assigned[j] || !curator_dedup_compatible(items[i], items[j]) do continue
			all_dup := true
			for m in members {
				if !semantic_dedup_is_duplicate(items[m].compare_text, items[j].compare_text) {
					all_dup = false
					break
				}
			}
			if all_dup do append(&members, j)
		}
		if len(members) < 2 do continue

		surv := curator_dedup_pick(items, members[:], true)
		if surv < 0 do surv = curator_dedup_pick(items, members[:], false)

		g := Curator_Dedup_Group{survivor = surv, retired = make([dynamic]int, 0, len(members), context.temp_allocator)}
		for m in members {
			if m == surv || !curator_retirable(items[m]) || items[m].trust < items[surv].trust do continue
			append(&g.retired, m)
		}
		if len(g.retired) == 0 do continue
		for m in members do assigned[m] = true
		append(&groups, g)
	}
	return groups
}

@(private = "file")
curator_scan_duplicates :: proc(cands: ^[dynamic]Curator_Hygiene_Candidate) {
	items := curator_collect_memory_items(include_loaded = true)
	groups := curator_dedup_groups(items[:])
	if len(groups) == 0 do return

	// One card per source file: its retirees are superseded into ARCHIVE.md in ONE paired batch.
	rels := make([dynamic]string, 0, 4, context.temp_allocator)
	for g in groups {
		for r in g.retired {
			rel := items[r].rel
			if !slice.contains(rels[:], rel) do append(&rels, rel)
		}
	}
	slice.sort(rels[:])

	for rel in rels {
		targets := make([dynamic]string, 0, 8, context.temp_allocator)
		citems := make([dynamic]string, 0, 16, context.temp_allocator)
		append(&citems, curator_item("file", "", 0, rel))
		pb := strings.builder_make(context.temp_allocator)
		ngroups := 0
		total := 0
		for g in groups {
			n_here := 0
			for r in g.retired {
				if items[r].rel == rel do n_here += 1
			}
			if n_here == 0 do continue
			total += n_here
			// Whole groups only, within the reload caps; the rest rolls over to a later pass.
			if len(targets) + n_here > CURATOR_CARD_MAX_TARGETS || len(citems) + 1 + n_here > CURATOR_CARD_MAX_CLEANUP_ITEMS do continue
			ngroups += 1
			s := items[g.survivor]
			if ngroups > 1 do strings.write_byte(&pb, '\n')
			fmt.sbprintf(&pb, "Keep ^%s (%s, src:%s): %s", s.id, s.rel, s.source, curator_clip(s.compare_text))
			append(&citems, curator_item("keep", s.id, s.version, s.rel))
			for r in g.retired {
				it := items[r]
				if it.rel != rel do continue
				fmt.sbprintf(&pb, "\n  Archive ^%s (src:%s) -> ARCHIVE.md: %s", it.id, it.source, curator_clip(it.compare_text))
				append(&citems, curator_item("archive", it.id, it.version, s.id))
				append(&targets, it.id)
			}
		}
		if len(targets) == 0 do continue
		slice.sort(targets[:])
		title := fmt.tprintf("Consolidate %d duplicate note(s) in %s", len(targets), rel)
		preview := strings.to_string(pb)
		if total > len(targets) {
			title = fmt.tprintf("Consolidate %d of %d duplicate note(s) in %s", len(targets), total, rel)
			preview = fmt.tprintf("%d of %d duplicates on this card; the rest roll over to a later weekly pass.\n%s", len(targets), total, preview)
		}
		append(cands, Curator_Hygiene_Candidate{
			priority    = CURATOR_HYGIENE_PRIO_DEDUP,
			case_id     = atlas_case_make_id("hygiene", {"dedup_merge", rel}),
			title       = title,
			summary     = fmt.tprintf("%d duplicate group(s); retired lines are superseded into ARCHIVE.md (paired undo)", ngroups),
			target_name = fmt.tprintf("dedup_merge:%s", rel),
			items       = len(targets),
			proposal    = Pending_Proposal{
				kind            = "hygiene_cleanup",
				signature       = proposal_hygiene_signature("dedup_merge", targets[:]),
				summary         = title,
				why             = "Weekly curator: polarity-safe semantic duplicates; the survivor keeps the lowest trust label of its group",
				cleanup_op      = "dedup_merge",
				cleanup_targets = targets,
				cleanup_preview = preview,
				cleanup_items   = citems,
			},
		})
	}
}

// ---- 3c. Repo AGENTS.md Promotion ----

@(private = "file")
curator_scan_agents_md :: proc(root: string, cands: ^[dynamic]Curator_Hygiene_Candidate) {
	real_root, added, _, diff, digest, err, mem_ids := agents_md_preview(root)
	if err != "" || added < CURATOR_AGENTS_MD_MIN_LESSONS do return
	for c in cands {
		if c.proposal.kind == "agents_md_promo" && c.proposal.promo_project_root == real_root do return
	}
	title := fmt.tprintf("Promote %d approved lesson(s) to %s/AGENTS.md", added, real_root)
	append(cands, Curator_Hygiene_Candidate{
		priority    = CURATOR_HYGIENE_PRIO_AGENTS_MD,
		case_id     = atlas_case_make_id("hygiene", {"agents_md_promo", real_root}),
		title       = title,
		summary     = "User-approved project lessons not yet in the repo's AGENTS.md (digest re-checked at approval)",
		target_name = fmt.tprintf("agents_md_promo:%s", real_root),
		items       = added,
		proposal    = Pending_Proposal{
			kind                  = "agents_md_promo",
			signature             = proposal_agents_md_promo_signature(real_root, digest),
			summary               = title,
			why                   = "Weekly curator: >= 2 user-approved lessons scoped to this repository are missing from AGENTS.md",
			promo_project_root    = real_root,
			promo_expected_digest = digest,
			promo_diff_preview    = diff,
			promo_mem_ids         = mem_ids,
		},
	})
}

// ---- 3b. Dead-Weight Archive (Recall notes & agent-created skills only) ----

@(private = "file")
curator_scan_dead_weight :: proc(now: i64, cands: ^[dynamic]Curator_Hygiene_Candidate) {
	targets := make([dynamic]string, 0, 8, context.temp_allocator)
	citems := make([dynamic]string, 0, 8, context.temp_allocator)
	pb := strings.builder_make(context.temp_allocator)

	// Recall only: curator_scan_recall_decay_candidates never reads USER.md / MEMORY.md and skips
	// locked/pinned entries (60 days, 0 exposures, telemetry active for >= 60 days).
	total := 0
	recall, _ := curator_scan_recall_decay_candidates(now, context.temp_allocator)
	for rc in recall {
		total += 1
		if len(targets) >= CURATOR_CARD_MAX_ITEMS do continue
		append(&targets, rc.id)
		append(&citems, curator_item("archive", rc.id, rc.version, rc.rel_path))
		if strings.builder_len(pb) > 0 do strings.write_byte(&pb, '\n')
		fmt.sbprintf(&pb, "[ ] Recall ^%s (%s, %dd old, 0 exposures in 60d)", rc.id, rc.rel_path, rc.age_days)
	}

	if recs, serr := skills_scan_all(context.temp_allocator); serr == "" {
		usage := curator_read_skill_usage(context.temp_allocator)
		for rec in recs {
			// NEVER user-authored, pinned, locked, or already archived skills.
			if rec.meta.created_by != "agent" || rec.meta.pinned || rec.meta.locked || rec.effective_status == "archived" do continue
			ref_ts := rec.meta.last_used_ts
			if ua := usage[rec.meta.name]; ua.last_ts > ref_ts do ref_ts = ua.last_ts
			if ref_ts == 0 {
				ref_ts = rec.first_seen_ts > 0 ? rec.first_seen_ts : curator_file_mtime(rec.abs_path)
			}
			if ref_ts <= 0 do continue
			idle_days := int(max(now - ref_ts, 0) / 86400)
			if idle_days < CURATOR_DEAD_WEIGHT_DAYS do continue
			total += 1
			if len(targets) >= CURATOR_CARD_MAX_ITEMS do continue
			append(&targets, fmt.tprintf("skill:%s", rec.meta.name))
			append(&citems, curator_item("skill", rec.meta.name, rec.meta.version, ""))
			if strings.builder_len(pb) > 0 do strings.write_byte(&pb, '\n')
			fmt.sbprintf(&pb, "[ ] Skill %s (agent-created, unused %dd)", rec.meta.name, idle_days)
		}
	}
	if len(targets) == 0 do return
	title := fmt.tprintf("Archive %d unused item(s) (60 days, 0 uses)", len(targets))
	preview := strings.to_string(pb)
	if total > len(targets) {
		title = fmt.tprintf("Archive %d of %d unused item(s) (60 days, 0 uses)", len(targets), total)
		preview = fmt.tprintf("%d of %d unused items on this card; the rest roll over to a later weekly pass.\n%s", len(targets), total, preview)
	}
	append(cands, Curator_Hygiene_Candidate{
		priority    = CURATOR_HYGIENE_PRIO_DEAD_WEIGHT,
		case_id     = atlas_case_make_id("hygiene", {"archive_stale"}),
		title       = title,
		summary     = "Recall notes and agent-created skills with zero exposures/uses over 60 days (Loaded, user, pinned and locked items are never flagged)",
		target_name = "archive_stale",
		items       = len(targets),
		proposal    = Pending_Proposal{
			kind            = "hygiene_cleanup",
			signature       = proposal_hygiene_signature("archive_stale", targets[:]),
			summary         = title,
			why             = "Weekly curator dead-weight checklist (archived, never deleted; Ledger undo)",
			cleanup_op      = "archive_stale",
			cleanup_targets = targets,
			cleanup_preview = preview,
			cleanup_items   = citems,
		},
	})
}

// ---- 3d. One-time Recall Migration Sweep ----

@(private = "file")
curator_index_trigger_keys :: proc(db: ^sq.DB) -> (err_sigs, op_classes: map[string]struct{}) {
	err_sigs = make(map[string]struct{}, 64, context.temp_allocator)
	op_classes = make(map[string]struct{}, 64, context.temp_allocator)
	if db == nil do return
	load :: proc(db: ^sq.DB, sql: string, out: ^map[string]struct{}) {
		st, perr := sq.prepare(db, sql)
		if perr != "" || st == nil do return
		defer sq.finalize(st)
		sq.bind_int64(st, 1, CURATOR_INDEX_KEYS_MAX)
		for sq.step(st) == sq.ROW {
			if v := sq.column_text(st, 0); v != "" do out^[strings.clone(v, context.temp_allocator)] = {}
		}
	}
	load(db, "SELECT DISTINCT es.val FROM tool_calls tc JOIN tool_strings es ON es.id = tc.err_sig_id WHERE tc.err_sig_id != 0 LIMIT ?1", &err_sigs)
	load(db, "SELECT DISTINCT op.val FROM tool_calls tc JOIN tool_strings op ON op.id = tc.op_id WHERE tc.op_id != 0 LIMIT ?1", &op_classes)
	return
}

// A keyed post_tool_error lesson is suggested ONLY for an exact token naming a normalized err_sig or
// op_class actually present in the index that also passes memory_trigger_valid.
@(private = "package")
curator_exact_trigger_key :: proc(text: string, err_sigs, op_classes: map[string]struct{}) -> (kind, key: string, ok: bool) {
	toks := strings.fields(text, context.temp_allocator)
	for want in ([]string{"err_sig", "op_class"}) {
		set := want == "err_sig" ? err_sigs : op_classes
		for raw in toks {
			t := strings.trim(raw, "`'\"()[]{},;!?")
			t = strings.trim_right(t, ".")
			if t == "" do continue
			if _, present := set[t]; !present do continue
			if memory_trigger_valid(want, t) do return want, t, true
		}
	}
	return "", "", false
}

@(private = "file")
curator_scope_matches_root :: proc(it: Curator_Mem_Item, roots: []string) -> (root: string, ok: bool) {
	if it.scope_narrowed || len(it.scope_projects) == 0 do return "", false
	for r in roots {
		canon_r := scope_canonical_repo_root(r, context.temp_allocator)
		if canon_r == "" do continue
		for p in it.scope_projects {
			if scope_canonical_repo_root(p, context.temp_allocator) == canon_r do return r, true
		}
	}
	return "", false
}

// Keyed post_tool_error lesson for one trusted, untriggered Recall note naming an exact index key.
@(private = "file")
curator_note_trigger_key :: proc(it: Curator_Mem_Item, err_sigs, op_classes: map[string]struct{}) -> (kind, key: string, ok: bool) {
	if it.locked || it.pinned || it.trigger_kind != "" do return "", "", false
	if memory_source_is_untrusted(it.source) || curator_trust_rank(it.source) == 0 do return "", "", false
	return curator_exact_trigger_key(it.compare_text, err_sigs, op_classes)
}

// Triggers with a triggered_lesson card waiting in the Inbox.
@(private = "file")
curator_pending_trigger_owners :: proc() -> map[string]string {
	owners := make(map[string]string, 4, context.temp_allocator) // "kind=key" -> that card's case_id
	if snap, serr := pending_proposals_snapshot(context.temp_allocator); serr == "" {
		for p in snap do if p.kind == "triggered_lesson" do owners[fmt.tprintf("%s=%s", p.trigger_kind, p.trigger_key)] = p.case_id
	}
	return owners
}

// The trigger already has a triggered_lesson card waiting for a Case other than this note's own
// keyed-lesson Hygiene Case.
@(private = "file")
curator_trigger_taken :: proc(owners: map[string]string, tk, key, mem_id: string) -> bool {
	owner, waiting := owners[fmt.tprintf("%s=%s", tk, key)]
	return waiting && owner != atlas_case_make_id("hygiene", {"keyed_lesson", mem_id})
}

// 3d'. Keyed-lesson suggestions: their own observed Hygiene Cases (one per note), staged later through
// the normal weekly cap as standard `triggered_lesson` cards (never from migration approval).
@(private = "file")
curator_scan_keyed_lessons :: proc(err_sigs, op_classes: map[string]struct{}, cands: ^[dynamic]Curator_Hygiene_Candidate) {
	if len(err_sigs) == 0 && len(op_classes) == 0 do return
	items := curator_collect_memory_items(include_loaded = false)
	existing := make(map[string]bool, 16, context.temp_allocator)
	for it in items {
		if it.trigger_kind != "" do existing[fmt.tprintf("%s=%s", it.trigger_kind, it.trigger_key)] = true
	}
	// A trigger with a triggered_lesson card already waiting (another Case's: the Investigator's or
	// /learn's typed staging) gets no second card.
	pending_trig := curator_pending_trigger_owners()
	n := 0
	for it in items {
		if n >= CURATOR_CARD_MAX_ITEMS do break
		tk, key, ok := curator_note_trigger_key(it, err_sigs, op_classes)
		if !ok || existing[fmt.tprintf("%s=%s", tk, key)] do continue // already keyed: nothing to suggest
		if curator_trigger_taken(pending_trig, tk, key, it.id) do continue
		text := it.compare_text
		title := fmt.tprintf("Keyed lesson on %s=%s from Recall ^%s", tk, key, it.id)
		append(cands, Curator_Hygiene_Candidate{
			priority    = CURATOR_HYGIENE_PRIO_KEYED_LESSON,
			case_id     = atlas_case_make_id("hygiene", {"keyed_lesson", it.id}),
			title       = title,
			summary     = "An untriggered Recall note names an exact error signature / op class in the index",
			target_name = fmt.tprintf("keyed_lesson:%s", it.id),
			items       = 1,
			proposal    = Pending_Proposal{
				kind         = "triggered_lesson",
				signature    = proposal_triggered_lesson_signature(tk, key, text),
				summary      = title,
				why          = fmt.tprintf("Recall ^%s names %s %s present in the index", it.id, tk, key),
				trigger_kind = tk,
				trigger_key  = key,
				mem_text     = text,
				mem_kind     = "lesson",
			},
		})
		n += 1
	}
}

// 3d. One-time Recall migration card: archive dead prose and promote user notes to Loaded. Notes with
// an exact keyed lesson, or routable to a repo's AGENTS.md, are left for their own Hygiene Cases.
@(private = "file")
curator_scan_migration :: proc(roots: []string, err_sigs, op_classes: map[string]struct{}, now: i64, cands: ^[dynamic]Curator_Hygiene_Candidate) {
	items := curator_collect_memory_items(include_loaded = false)
	if len(items) == 0 do return
	_, last_seen := exposure_log_decay_snapshot(context.temp_allocator)
	cutoff := now - i64(CURATOR_RECALL_DECAY_DAYS) * 86400

	targets := make([dynamic]string, 0, 8, context.temp_allocator)
	citems := make([dynamic]string, 0, 16, context.temp_allocator)
	lines := strings.builder_make(context.temp_allocator)
	n_archive, n_promote, n_keyed, n_amd, total := 0, 0, 0, 0, 0
	pending_trig := curator_pending_trigger_owners()
	line :: proc(pb: ^strings.Builder, s: string) {
		strings.write_byte(pb, '\n')
		strings.write_string(pb, s)
	}
	for it in items {
		if it.locked || it.pinned do continue
		if tk, key, ok := curator_note_trigger_key(it, err_sigs, op_classes); ok {
			// Left for its keyed-lesson card; not "offered separately" when another Case's card holds the trigger.
			if !curator_trigger_taken(pending_trig, tk, key, it.id) do n_keyed += 1
			continue
		}
		if it.source == "user_approved" && (it.kind == "lesson" || it.kind == "fact") {
			if _, ok := curator_scope_matches_root(it, roots); ok {
				n_amd += 1
				continue
			}
		}
		if it.source == "user" || it.source == "user_approved" {
			total += 1
			if n_archive + n_promote >= CURATOR_CARD_MAX_ITEMS do continue
			to := it.kind == "preference" ? "user" : "memory"
			append(&citems, curator_item("promote", it.id, it.version, to))
			line(&lines, fmt.tprintf("Promote to Loaded (%s) ^%s: %s", to == "user" ? "USER.md" : "MEMORY.md", it.id, curator_clip(it.compare_text)))
			n_promote += 1
			continue
		}
		if seen, was := last_seen[it.id]; was && seen >= cutoff do continue // recently useful: keep (searchable)
		total += 1
		if n_archive + n_promote >= CURATOR_CARD_MAX_ITEMS do continue
		append(&citems, curator_item("archive", it.id, it.version, it.rel))
		append(&targets, it.id)
		line(&lines, fmt.tprintf("Archive dead prose ^%s (%s, src:%s): %s", it.id, it.rel, it.source, curator_clip(it.compare_text)))
		n_archive += 1
	}
	n_actions := n_archive + n_promote
	if n_actions == 0 do return
	// Header: every action on the card, by kind (and what is offered separately).
	pb := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&pb, "%d to archive, %d to promote to Loaded", n_archive, n_promote)
	if total > n_actions do fmt.sbprintf(&pb, " (%d of %d legacy notes; the rest roll over)", n_actions, total)
	if n_keyed > 0 do fmt.sbprintf(&pb, "; %d keyed lesson%s offered separately", n_keyed, n_keyed == 1 ? "" : "s")
	if n_amd > 0 do fmt.sbprintf(&pb, "; %d note%s offered for AGENTS.md promotion separately", n_amd, n_amd == 1 ? "" : "s")
	strings.write_string(&pb, strings.to_string(lines))
	sort_ids := make([dynamic]string, 0, len(citems), context.temp_allocator)
	for ci in citems do append(&sort_ids, ci)
	title := fmt.tprintf("Recall migration: archive %d, promote %d legacy note(s) to Loaded", n_archive, n_promote)
	append(cands, Curator_Hygiene_Candidate{
		priority    = CURATOR_HYGIENE_PRIO_MIGRATION,
		case_id     = atlas_case_make_id("hygiene", {"migrate_recall"}),
		title       = title,
		summary     = "One-time v3 sweep: untriggered Recall prose is no longer injected on prompts",
		target_name = "migrate_recall",
		items       = n_actions,
		proposal    = Pending_Proposal{
			kind            = "hygiene_cleanup",
			// Signature over every action so a remembered rejection blocks exactly this migration.
			signature       = proposal_hygiene_signature("migrate_recall", sort_ids[:]),
			summary         = title,
			why             = "One-time Recall migration (deterministic per-item suggestions: archive or promote to Loaded)",
			cleanup_op      = "migrate_recall",
			cleanup_targets = targets, // archive-only ids: an older core approving this card can only archive them
			cleanup_preview = strings.to_string(pb),
			cleanup_items   = citems,
		},
	})
}

// ---- 3. Hygiene Case sync, priority and the 2-card cap ----

@(private = "file")
curator_sync_hygiene_cases :: proc(cands: []Curator_Hygiene_Candidate, now: i64, res: ^Curator_Sweep_Result) -> string {
	// Pending snapshot BEFORE reading Cases (lock order: pending_proposals_mu is never held while
	// atlas_cases_mu is; every status write below is a compare-and-set re-checked at write time).
	pending_ids := make(map[string]bool, 16, context.temp_allocator)
	if snap, perr := pending_proposals_snapshot(context.temp_allocator); perr == "" {
		for p in snap do pending_ids[p.id] = true
	} else {
		return perr
	}
	existing, lerr := atlas_cases_list("", "hygiene", context.temp_allocator)
	if lerr != "" do return lerr
	by_id := make(map[string]Atlas_Case, len(existing), context.temp_allocator)
	for c in existing do by_id[c.case_id] = c

	// Cards already waiting in the Inbox count against this pass's cap.
	slots := CURATOR_SWEEP_MAX_CARDS
	for c in existing {
		if c.status == "change_ready" && c.linked_proposal_id != "" && pending_ids[c.linked_proposal_id] do slots -= 1
	}
	slots = max(slots, 0)

	ordered := make([dynamic]Curator_Hygiene_Candidate, 0, len(cands), context.temp_allocator)
	for c in cands do append(&ordered, c)
	slice.sort_by(ordered[:], proc(a, b: Curator_Hygiene_Candidate) -> bool {
		if a.priority != b.priority do return a.priority < b.priority
		return a.case_id < b.case_id
	})

	seen := make(map[string]bool, len(cands), context.temp_allocator)
	to_stage := make([dynamic]Pending_Proposal, 0, 2, context.temp_allocator)
	stage_cids := make([dynamic]string, 0, 2, context.temp_allocator)
	for cand in ordered {
		if seen[cand.case_id] do continue
		seen[cand.case_id] = true
		ex, had := by_id[cand.case_id]
		res.hygiene_cases += 1
		// Never disturb a Case awaiting verification, investigation, or its Inbox decision.
		if had && (ex.status == "applied" || ex.status == "investigating" ||
		   (ex.status == "change_ready" && ex.linked_proposal_id != "" && pending_ids[ex.linked_proposal_id])) {
			continue
		}
		next := Atlas_Case{
			case_id       = cand.case_id,
			source_kind   = "hygiene",
			severity_tier = ATLAS_CASE_TIER_HYGIENE,
			status        = "observed",
			title         = cut_utf8(cand.title, 180),
			summary       = cut_utf8(cand.summary, 240),
			target_kind   = "hygiene",
			target_name   = cut_utf8(cand.target_name, 120),
			current_hits  = cand.items,
			current_uses  = cand.items,
			last_seen_ts  = now,
		}
		tr: Atlas_Case_Transition
		if had {
			switch {
			case ex.status == "change_ready":
				// Stale link (its card is gone): back to observed only if nothing moved it meanwhile.
				tr = {to = "observed", from = {"change_ready"}, expect_linked = true, linked_from = ex.linked_proposal_id}
			case (ex.status == "resolved" && ex.auto_retired_ts > 0) || ex.status == "unverifiable" || ex.status == "verified":
				tr = {to = "observed", from = {ex.status}} // the issue is back: reopen
			}
		}
		saved, _, uerr := atlas_cases_upsert(next, now, context.temp_allocator, replace_sets = true, transition = tr)
		if uerr != "" do return uerr

		if slots <= 0 || saved.status != "observed" do continue
		// "Not now" watermark: re-offer only once the Case has grown.
		if saved.dismissed_at_hits > 0 && cand.items <= saved.dismissed_at_hits do continue
		muted, _, _, _, merr := rejection_case_is_muted(cand.case_id, 0, now, context.temp_allocator, severity_tier = ATLAS_CASE_TIER_HYGIENE)
		if merr != "" || muted do continue
		if blk, rerr := rejection_is_blocked(cand.proposal.signature, cand.proposal.kind, ""); rerr != "" || blk do continue

		prop := cand.proposal
		prop.case_id = cand.case_id
		prop.created_ts = now
		append(&to_stage, prop)
		append(&stage_cids, cand.case_id)
		slots -= 1
	}

	if len(to_stage) > 0 {
		results, serr := pending_proposals_stage_batch(to_stage[:], context.temp_allocator, live_sync = false)
		if serr != "" do return serr
		for r, i in results {
			if r.err != "" || r.id == "" do continue
			c, found, gerr := atlas_cases_get(stage_cids[i], context.temp_allocator)
			if gerr != "" || !found do continue
			saved, _, uerr := atlas_cases_upsert(c, now, context.temp_allocator, replace_sets = true, transition = Atlas_Case_Transition{
				to = "change_ready", from = {"observed"}, linked_to = r.id, clear_dismissed = true,
			})
			if uerr != "" do return uerr
			if !r.already_pending && saved.status == "change_ready" && saved.linked_proposal_id == r.id {
				res.cards_staged += 1
				append(&res.staged_case_ids, strings.clone(stage_cids[i], context.temp_allocator))
			}
		}
	}

	// Hygiene Cases with nothing left to clean retire cleanly (they reopen when the issue returns).
	for c in existing {
		if seen[c.case_id] || c.status != "observed" do continue
		if _, _, uerr := atlas_cases_upsert(c, now, context.temp_allocator, replace_sets = true, transition = Atlas_Case_Transition{
			to = "resolved", from = {"observed"}, auto_retired_ts = now,
		}); uerr != "" do return uerr
	}
	return ""
}

// ---- approval (called from proposal_approve_apply on the core thread) ----

@(private = "file")
Curator_Archive_Want :: struct {
	id:            string,
	version:       int,
	superseded_by: string,
}

@(private = "file")
Curator_Archive_Outcome :: struct {
	change_id: u64,
	archived:  int,
	already:   int, // already in ARCHIVE.md (a retried card): counted as done
	skipped:   [dynamic]string,
}

// Prepare the archive group under the caller's memory_write_mu:
//   1. pre-validate every file and item before writing anything: an entry whose version changed,
//      a locked/pinned entry, or (dedup) a group whose survivor changed version, vanished or was
//      superseded is skipped and reported, never archived; an item already in ARCHIVE.md is done;
//   2. stage ARCHIVE.md and every touched recall file as ONE linked ledger group (one undo restores
//      them all). Never loads or writes FORGOTTEN.md.
// The source file of an item is its arg, or `fixed_rel` for dedup cards (whose arg is the survivor).
@(private = "file")
curator_archive_prepare :: proc(items: []Curator_Item, batch: ^Memory_File_Batch, projected: map[string]string, fixed_rel: string) -> (out: Curator_Archive_Outcome, err: string) {
	dedup := fixed_rel != ""
	out.skipped = make([dynamic]string, 0, 4, context.temp_allocator)
	by_rel := make(map[string][dynamic]Curator_Archive_Want, 4, context.temp_allocator)
	rels := make([dynamic]string, 0, 4, context.temp_allocator)
	keep := make(map[string]int, 4, context.temp_allocator) // dedup survivor id -> recorded version
	for it in items {
		if dedup && it.action == "keep" && memory_id_ok(it.id) do keep[it.id] = it.version
		if it.action != "archive" || !memory_id_ok(it.id) do continue
		rel := fixed_rel != "" ? fixed_rel : it.arg
		if !curator_recall_rel_ok(rel) {
			append(&out.skipped, fmt.tprintf("^%s: refused target file %q", it.id, rel))
			continue
		}
		if rel not_in by_rel {
			by_rel[rel] = make([dynamic]Curator_Archive_Want, 0, 8, context.temp_allocator)
			append(&rels, rel)
		}
		lst := by_rel[rel]
		append(&lst, Curator_Archive_Want{id = it.id, version = it.version, superseded_by = dedup ? it.arg : ""})
		by_rel[rel] = lst
	}
	if len(rels) == 0 do return out, ""
	slice.sort(rels[:])

	raw_dir := memory_store_dir(context.temp_allocator)
	if raw_dir == "" do return out, "notes root is not configured"
	mem_dir, derr := memory_ensure_dir_nofollow(raw_dir)
	if derr != "" do return out, derr

	// Dedup survivors: the recorded version, still live (not superseded). Otherwise fail closed.
	bad_survivor := make(map[string]string, 2, context.temp_allocator)
	if dedup {
		for it in items {
			if it.action != "archive" || it.arg == "" || it.arg in bad_survivor do continue
			sid := it.arg
			want_v, recorded := keep[sid]
			loc, lerr := memory_locate_entry(mem_dir, sid)
			switch {
			case lerr != "":
				bad_survivor[sid] = lerr
			case !recorded:
				bad_survivor[sid] = "not recorded on the card"
			case !loc.found:
				bad_survivor[sid] = "no longer exists"
			case loc.entry.version != want_v:
				bad_survivor[sid] = fmt.tprintf("edited since the card (v%d -> v%d)", want_v, loc.entry.version)
			case loc.line_ix < 0 || loc.line_ix >= len(loc.lines) || memory_line_is_superseded(loc.lines[loc.line_ix]):
				bad_survivor[sid] = "superseded since the card"
			}
		}
	}

	batch.mem_dir, batch.link_group = mem_dir, true
	arch_ix, aerr := memory_batch_load(batch, "ARCHIVE.md", fmt.tprintf("%s/ARCHIVE.md", mem_dir))
	if aerr != "" do return out, aerr
	arch := make([dynamic]string, 0, len(batch.files[arch_ix].lines) + 8, context.temp_allocator)
	for l in batch.files[arch_ix].lines do append(&arch, l)
	in_archive :: proc(arch: []string, id: string) -> bool {
		marker := fmt.tprintf("^%s -->", id)
		for l in arch do if strings.contains(l, marker) do return true
		return false
	}

	Src_Next :: struct {
		ix:       int,
		rel:      string,
		next_raw: string,
		n:        int,
	}
	nexts := make([dynamic]Src_Next, 0, len(rels), context.temp_allocator)
	today := memory_today_utc()
	for rel in rels {
		src_ix, serr := memory_batch_load(batch, rel, fmt.tprintf("%s/%s", mem_dir, rel), projected)
		if serr != "" do return out, serr
		f := &batch.files[src_ix]
		want := make(map[string]Curator_Archive_Want, len(by_rel[rel]), context.temp_allocator)
		for w in by_rel[rel] do want[w.id] = w
		found := make(map[string]bool, len(want), context.temp_allocator)
		kept := make([dynamic]string, 0, len(f.lines), context.temp_allocator)
		n := 0
		for ln in f.lines {
			e, ok := memory_parse_entry_line(ln)
			w, wanted := want[e.id]
			if !ok || !wanted || memory_line_is_superseded(ln) {
				append(&kept, ln)
				continue
			}
			found[e.id] = true
			skip := ""
			switch {
			case w.superseded_by != "" && w.superseded_by in bad_survivor:
				skip = fmt.tprintf("^%s: survivor ^%s %s; group skipped", e.id, w.superseded_by, bad_survivor[w.superseded_by])
			case e.version != w.version:
				skip = fmt.tprintf("^%s: edited since the card (v%d -> v%d)", e.id, w.version, e.version)
			case e.locked || curator_memory_line_is_pinned(ln):
				skip = fmt.tprintf("^%s: locked or pinned", e.id)
			}
			if skip != "" {
				append(&out.skipped, skip)
				append(&kept, ln)
				continue
			}
			if w.superseded_by != "" {
				append(&arch, fmt.tprintf("%s (superseded by ^%s on %s)", memory_format_entry(e), w.superseded_by, today))
			} else {
				append(&arch, fmt.tprintf("%s (archived %s)", memory_format_entry(e), today))
			}
			n += 1
		}
		for w in by_rel[rel] {
			if found[w.id] do continue
			if in_archive(batch.files[arch_ix].lines[:], w.id) {
				out.already += 1
			} else {
				append(&out.skipped, fmt.tprintf("^%s: no longer in %s", w.id, rel))
			}
		}
		if n > 0 {
			append(&nexts, Src_Next{ix = src_ix, rel = rel, next_raw = memory_join_lines(kept[:]), n = n})
			out.archived += n
		}
	}
	if out.archived == 0 do return out, ""

	summary := fmt.tprintf("curator: supersede %d entr%s into ARCHIVE.md (%d file%s)", out.archived, out.archived == 1 ? "y" : "ies", len(nexts), len(nexts) == 1 ? "" : "s")
	// Crash-safe order: ARCHIVE.md first, then the source files; all linked for 1-click undo.
	memory_batch_mark_dirty(batch, arch_ix, memory_join_lines(arch[:]), summary, primary = false)
	for nx, i in nexts {
		memory_batch_mark_dirty(batch, nx.ix, nx.next_raw, fmt.tprintf("curator: supersede %d entr%s (%s) into ARCHIVE.md", nx.n, nx.n == 1 ? "y" : "ies", nx.rel), primary = i == 0)
	}
	return out, ""
}

// `applied` (first key) is false when nothing was archived, promoted or skill-archived: the approve
// path then reopens the Case instead of marking it applied, and no change_id (undo) is offered.
@(private = "file")
curator_write_outcome :: proc(b: ^strings.Builder, op: string, out: Curator_Archive_Outcome, applied: bool) {
	fmt.sbprintf(b, `{{"applied":%v,"op":"%s","archived":%d,"already_archived":%d`, applied, op, out.archived, out.already)
	if applied && out.change_id > 0 do fmt.sbprintf(b, `,"change_id":%d`, out.change_id)
	strings.write_string(b, `,"skipped":[`)
	for sk, i in out.skipped {
		if i > 0 do strings.write_byte(b, ',')
		json_quote(b, sk)
	}
	strings.write_byte(b, ']')
}

@(private = "package")
Curator_Group :: struct {
	action:  enum {Promote, Archive, Skill},
	edits:   []Ledger_File_Edit,
	primary: int,
	plan:    Ledger_File_Plan,
}

// Pure read-only structural invariants for sweep results, hygiene candidates, and
// prepared mixed-cleanup execution groups (never mutates state or disk).
@(private = "package")
curator_sweep_result_check :: proc(res: Curator_Sweep_Result, now_s: i64 = 0) -> string {
	if !res.ran {
		switch res.skipped_reason {
		case "learning_off":
			if res.next_due_s != 0 || res.hygiene_cases != 0 || res.cards_staged != 0 || len(res.staged_case_ids) != 0 {
				return "learning_off sweep returned work"
			}
		case "not_due":
			if (now_s > 0 && res.next_due_s <= now_s) || res.hygiene_cases != 0 || res.cards_staged != 0 || len(res.staged_case_ids) != 0 {
				return "not_due sweep returned invalid next_due_s or work"
			}
		case "cancelled":
			if res.cards_staged != 0 || len(res.staged_case_ids) != 0 {
				return "cancelled sweep staged cards"
			}
		case:
			return "non-running sweep missing valid skipped_reason"
		}
		if res.verified < 0 || res.no_effect < 0 || res.regressed < 0 || res.inconclusive < 0 || res.unverifiable < 0 || res.awaiting < 0 {
			return "negative verification counter on skipped sweep"
		}
		return ""
	}
	if res.skipped_reason != "" do return "ran sweep carried skipped_reason"
	if res.next_due_s <= 0 || (now_s > 0 && res.next_due_s != now_s + CURATOR_SWEEP_INTERVAL_SECS) {
		return "ran sweep next_due_s mismatch"
	}
	if res.inventory.ts <= 0 || res.inventory.skills < 0 || res.inventory.agent_skills < 0 ||
	   res.inventory.agent_skills > res.inventory.skills || res.inventory.papercuts < 0 {
		return "invalid sweep inventory"
	}
	if res.verified < 0 || res.no_effect < 0 || res.regressed < 0 || res.inconclusive < 0 ||
	   res.unverifiable < 0 || res.awaiting < 0 || res.hygiene_cases < 0 || res.cards_staged < 0 {
		return "negative sweep counter"
	}
	if res.cards_staged > CURATOR_SWEEP_MAX_CARDS || res.cards_staged > res.hygiene_cases {
		return "staged cards exceed cap or hygiene cases"
	}
	if len(res.staged_case_ids) != res.cards_staged do return "staged_case_ids count mismatch"
	seen := make(map[string]bool, len(res.staged_case_ids), context.temp_allocator)
	for cid in res.staged_case_ids {
		if cid == "" || seen[cid] do return "empty or duplicate staged_case_id"
		seen[cid] = true
	}
	return ""
}

@(private = "package")
curator_hygiene_candidates_check :: proc(cands: []Curator_Hygiene_Candidate, first_scan: bool) -> string {
	seen_cases := make(map[string]bool, len(cands), context.temp_allocator)
	for c in cands {
		if c.case_id == "" || seen_cases[c.case_id] do return "empty or duplicate hygiene case_id"
		seen_cases[c.case_id] = true
		if c.priority < CURATOR_HYGIENE_PRIO_MIGRATION || c.priority > CURATOR_HYGIENE_PRIO_KEYED_LESSON {
			return "invalid hygiene priority"
		}
		if c.items <= 0 || c.proposal.signature == "" do return "invalid hygiene candidate counts or signature"
		p := c.proposal
		switch p.kind {
		case "hygiene_cleanup":
			if len(p.cleanup_targets) > CURATOR_CARD_MAX_TARGETS || len(p.cleanup_items) > CURATOR_CARD_MAX_CLEANUP_ITEMS {
				return "hygiene cleanup exceeds reload caps"
			}
			switch p.cleanup_op {
			case "dedup_merge":
				if c.priority != CURATOR_HYGIENE_PRIO_DEDUP || len(p.cleanup_items) < 3 {
					return "invalid dedup candidate"
				}
				f_it, f_ok := curator_parse_item(p.cleanup_items[0])
				if !f_ok || f_it.action != "file" || !curator_recall_rel_ok(f_it.arg) {
					return "dedup card missing valid recall file header"
				}
				keeps := make(map[string]bool, 8, context.temp_allocator)
				arch_ids := make(map[string]bool, len(p.cleanup_targets), context.temp_allocator)
				for raw in p.cleanup_items[1:] {
					it, ok := curator_parse_item(raw)
					if !ok || !memory_id_ok(it.id) do return "malformed dedup item"
					switch it.action {
					case "keep":
						keeps[it.id] = true
					case "archive":
						if !keeps[it.arg] || it.id == it.arg || arch_ids[it.id] {
							return "invalid dedup archive survivor or duplicate target"
						}
						arch_ids[it.id] = true
					case:
						return "unexpected dedup item action"
					}
				}
				if len(arch_ids) != len(p.cleanup_targets) || len(p.cleanup_targets) != c.items {
					return "dedup target count mismatch"
				}
				for tg, i in p.cleanup_targets {
					if !arch_ids[tg] || (i > 0 && p.cleanup_targets[i - 1] >= tg) {
						return "dedup targets unsorted or mismatched"
					}
				}
			case "archive_stale":
				if c.priority != CURATOR_HYGIENE_PRIO_DEAD_WEIGHT || len(p.cleanup_items) != c.items ||
				   len(p.cleanup_targets) != c.items || c.items > CURATOR_CARD_MAX_ITEMS {
					return "invalid archive_stale candidate counts"
				}
				seen_tg := make(map[string]bool, c.items, context.temp_allocator)
				for raw, i in p.cleanup_items {
					it, ok := curator_parse_item(raw)
					if !ok do return "malformed archive_stale item"
					tg := p.cleanup_targets[i]
					if tg == "" || seen_tg[tg] do return "duplicate archive_stale target"
					seen_tg[tg] = true
					switch it.action {
					case "archive":
						if !memory_id_ok(it.id) || !curator_recall_rel_ok(it.arg) || tg != it.id {
							return "invalid archive_stale recall item"
						}
					case "skill":
						if !skill_name_ok(it.id) || tg != fmt.tprintf("skill:%s", it.id) {
							return "invalid archive_stale skill item"
						}
					case:
						return "unexpected archive_stale action"
					}
				}
			case "migrate_recall":
				if !first_scan || c.priority != CURATOR_HYGIENE_PRIO_MIGRATION ||
				   len(p.cleanup_items) != c.items || c.items > CURATOR_CARD_MAX_ITEMS {
					return "invalid migrate_recall candidate"
				}
				seen_ids := make(map[string]bool, c.items, context.temp_allocator)
				n_arch := 0
				for raw in p.cleanup_items {
					it, ok := curator_parse_item(raw)
					if !ok || !memory_id_ok(it.id) || seen_ids[it.id] {
						return "malformed or duplicate migrate_recall item"
					}
					seen_ids[it.id] = true
					switch it.action {
					case "archive":
						if !curator_recall_rel_ok(it.arg) do return "migrate_recall archive outside recall"
						if n_arch >= len(p.cleanup_targets) || p.cleanup_targets[n_arch] != it.id {
							return "migrate_recall cleanup_targets mismatch"
						}
						n_arch += 1
					case "promote":
						if it.arg != "user" && it.arg != "memory" do return "invalid migrate_recall promote target"
					case:
						return "unexpected migrate_recall action"
					}
				}
				if n_arch != len(p.cleanup_targets) do return "migrate_recall archive target count mismatch"
			case:
				return "unknown hygiene cleanup_op"
			}
		case "agents_md_promo":
			if c.priority != CURATOR_HYGIENE_PRIO_AGENTS_MD || c.items < CURATOR_AGENTS_MD_MIN_LESSONS ||
			   p.promo_project_root == "" || p.promo_expected_digest == "" || len(p.promo_mem_ids) != c.items {
				return "invalid agents_md_promo candidate"
			}
		case "triggered_lesson":
			if c.priority != CURATOR_HYGIENE_PRIO_KEYED_LESSON || c.items != 1 ||
			   !memory_trigger_valid(p.trigger_kind, p.trigger_key) || p.mem_kind != "lesson" {
				return "invalid triggered_lesson candidate"
			}
		case:
			return "unknown hygiene proposal kind"
		}
	}
	return ""
}

@(private = "package")
curator_cleanup_groups_check :: proc(op: string, groups: []Curator_Group) -> string {
	phase := 0 // 0=Promote, 1=Archive, 2=Skill
	archive_groups := 0
	seen_skills := make(map[string]bool, len(groups), context.temp_allocator)
	seen_skill_paths := make(map[string]bool, len(groups), context.temp_allocator)
	for g in groups {
		if len(g.edits) == 0 || g.primary < 0 || g.primary >= len(g.edits) {
			return "cleanup group has empty edits or out-of-range primary"
		}
		switch g.action {
		case .Promote:
			if op != "migrate_recall" || phase > 0 do return "promote group out of order or unsupported op"
		case .Archive:
			if (op != "dedup_merge" && op != "migrate_recall" && op != "archive_stale") || phase > 1 || archive_groups > 0 {
				return "archive group out of order, duplicate, or unsupported op"
			}
			phase = 1
			archive_groups += 1
		case .Skill:
			if op != "archive_stale" do return "skill group on non-archive_stale op"
			phase = 2
		}
		seen_paths := make(map[string]bool, len(g.edits), context.temp_allocator)
		for e in g.edits {
			if e.item.path == "" do return "cleanup edit missing path"
			if strings.has_suffix(e.item.path, "/FORGOTTEN.md") do return "cleanup edit targets FORGOTTEN.md"
			if seen_paths[e.item.path] do return "duplicate file path inside cleanup group"
			seen_paths[e.item.path] = true
			if g.action == .Skill {
				if e.item.id == "" || seen_skills[e.item.id] || seen_skill_paths[e.item.path] {
					return "duplicate or empty skill edit across cleanup groups"
				}
				seen_skills[e.item.id] = true
				seen_skill_paths[e.item.path] = true
			}
		}
	}
	return ""
}

// Read-only cross-store consistency check for persisted Hygiene Cases and pending Inbox cards.
@(private = "package")
curator_sweep_store_check :: proc() -> string {
	snap, perr := pending_proposals_snapshot(context.temp_allocator)
	if perr != "" do return perr
	pending_by_id := make(map[string]Pending_Proposal, len(snap), context.temp_allocator)
	for p in snap do pending_by_id[p.id] = p

	cases, lerr := atlas_cases_list("", "hygiene", context.temp_allocator)
	if lerr != "" do return lerr
	seen := make(map[string]bool, len(cases), context.temp_allocator)
	live_ready := 0
	for c in cases {
		if c.case_id == "" || seen[c.case_id] do return "empty or duplicate hygiene case_id in store"
		seen[c.case_id] = true
		if c.source_kind != "hygiene" || c.severity_tier != ATLAS_CASE_TIER_HYGIENE {
			return "hygiene case has invalid source_kind or severity_tier"
		}
		switch c.status {
		case "observed":
			if c.linked_proposal_id != "" do return "observed hygiene case retains linked_proposal_id"
		case "change_ready":
			if c.linked_proposal_id == "" do return "change_ready hygiene case missing linked_proposal_id"
			if p, has := pending_by_id[c.linked_proposal_id]; has {
				if p.case_id != c.case_id do return "pending card case_id mismatch with hygiene case"
				live_ready += 1
			}
		case "applied":
			if c.applied_ts <= 0 do return "applied hygiene case missing applied_ts"
		}
	}
	if live_ready > CURATOR_SWEEP_MAX_CARDS do return "live change_ready hygiene cards exceed CURATOR_SWEEP_MAX_CARDS"
	return ""
}

// Approve only the eligible items. Keep both producer locks outside the
// ledger writer; neither planning nor execution calls a lock-taking writer.
curator_hygiene_cleanup_approve :: proc(p: Pending_Proposal, caller: Caller) -> Result {
	items := make([dynamic]Curator_Item, 0, len(p.cleanup_items), context.temp_allocator)
	for raw in p.cleanup_items {
		if it, ok := curator_parse_item(raw); ok do append(&items, it)
	}
	if len(items) == 0 {
		return fail("this cleanup card has no curator items (staged by an older Deckhand); dismiss it and let the weekly curator re-propose")
	}
	fixed_rel := ""
	switch p.cleanup_op {
	case "dedup_merge":
		for it in items do if it.action == "file" do fixed_rel = it.arg
		if fixed_rel == "" do return fail("dedup card is missing its source file")
	case "migrate_recall", "archive_stale":
	case:
		return fail(fmt.tprintf("unsupported cleanup_op %q", p.cleanup_op))
	}

	stale := p.cleanup_op == "archive_stale"
	promoted, archived, skills_archived := 0, 0, 0
	if stale do sync.lock(&skills_mu)
	defer if stale do sync.unlock(&skills_mu)
	defer if skills_archived > 0 {
		skills_snapshot_invalidate_locked()
		memory_sync_trigger()
		_, _ = skills_sync_harnesses_locked()
	}
	sync.lock(&memory_write_mu)
	defer sync.unlock(&memory_write_mu)

	// Promote first so the archive owns the final Recall handles (promoted
	// notes move back to undo). Read each move's exact output in later groups.
	groups := make([dynamic]Curator_Group, 0, len(items), context.temp_allocator)
	projected := make(map[string]string, context.temp_allocator)
	promote_skips := make([dynamic]string, context.temp_allocator)
	if p.cleanup_op == "migrate_recall" {
		for it in items {
			if it.action != "promote" do continue
			move := Memory_Prepared_Move{projected = projected}
			r, _ := memory_curate_apply({op = "move", id = it.id, version = it.version, to = it.arg}, caller, &move)
			if !r.ok {
				append(&promote_skips, fmt.tprintf("^%s: %s", it.id, r.error))
				continue
			}
			append(&groups, Curator_Group{action = .Promote, edits = move.edits, primary = move.primary})
			for e in move.edits do projected[e.item.path] = e.after
		}
	}
	batch := Memory_File_Batch{caller = caller}
	out, err := curator_archive_prepare(items[:], &batch, projected, fixed_rel)
	if err != "" do return fail(err)
	for s in promote_skips do append(&out.skipped, s)
	if out.archived > 0 {
		why := p.why != "" ? p.why : "Atlas weekly curator cleanup"
		edits, primary, why_not := memory_batch_edits(&batch, "atlas", why)
		if why_not != "" do return fail(why_not)
		append(&groups, Curator_Group{action = .Archive, edits = edits, primary = primary})
	}
	if stale {
		seen := make(map[string]bool, context.temp_allocator)
		for it in items {
			if it.action != "skill" || seen[it.id] do continue
			seen[it.id] = true
			edit, eligible, serr := skill_curator_edit_locked(it.id, "archived", "Atlas dead-weight archive: unused for >= 60 days")
			if serr != "" do append(&out.skipped, fmt.tprintf("skill %s: %s", it.id, serr))
			if eligible {
				edits := slice.clone([]Ledger_File_Edit{edit}, context.temp_allocator)
				append(&groups, Curator_Group{action = .Skill, edits = edits})
			}
		}
	}

	when ODIN_TEST {
		if gerr := curator_cleanup_groups_check(p.cleanup_op, groups[:]); gerr != "" do return fail(gerr)
	}

	if len(groups) > 0 {
		// A single detached draft sees every preceding baseline, edit and
		// history seal. Publish these exact plans under the same admission.
		ids := make([dynamic]u64, 0, len(groups), context.temp_allocator)
		// Do not cache intermediate versions of a shared source file. Reload
		// from disk after a committed prefix, including on later I/O failure.
		defer if promoted + archived > 0 {
			memory_snapshot_invalidate()
			memory_writes_committed()
		}
		draft, begin_err := ledger_begin_admission()
		defer ledger_end_admission()
		if begin_err != "" do return fail(begin_err)
		for &g in groups {
			g.plan, err = ledger_plan_files(&draft, g.edits)
			if err != "" do return fail(err)
		}
		for g in groups {
			cid := g.plan.edit.entries[g.primary].change_id
			if reason := ledger_execute_files(g.plan); reason != "" {
				return fail(fmt.tprintf("cleanup stopped at %s: %s; committed promoted=%d archived=%d skills_archived=%d change_ids=%v",
					g.edits[g.primary].item.id, reason, promoted, archived, skills_archived, ids[:]))
			}
			append(&ids, cid)
			switch g.action {
			case .Promote: promoted += 1
			case .Archive: archived = out.archived
			case .Skill:   skills_archived += 1
			}
			// Approval binds the existing archive (or first skill) handle;
			// it does not publish another ledger record.
			if g.action != .Promote && out.change_id == 0 do out.change_id = cid
		}
	}

	b := strings.builder_make(context.temp_allocator)
	curator_write_outcome(&b, p.cleanup_op, out, archived + promoted + skills_archived > 0)
	if stale do fmt.sbprintf(&b, `,"skills_archived":%d`, skills_archived)
	if p.cleanup_op == "migrate_recall" {
		fmt.sbprintf(&b, `,"promoted":%d`, promoted)
		if promoted > 0 do strings.write_string(&b, `,"promote_undo":"move back to undo"`)
	}
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}
}
