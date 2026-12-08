package core

// Zero-LLM Weekly Subtraction Curator & Rate-Normalised Verification (Self-Improving Harness v3, PR 6).
//
// Trigger & threading (Spec §3.6.A):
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
//   2. Verifies `applied` Cases 7–14 days after apply against their own counter (Spec §3.6.B).
//   3. Builds Hygiene Cases (source_kind "hygiene", tier 4, stable case_id) and stages at most
//      CURATOR_SWEEP_MAX_CARDS Inbox cards, priority (d) migration (first v3 scan only) > (a) duplicate
//      consolidation > (c) repo AGENTS.md promotion > (b) dead-weight archive. Every other Hygiene Case
//      stays `observed`; Case mutes and remembered proposal rejections are respected.
//
// Approval (`curator_hygiene_cleanup_approve`, called from proposal_approve_apply) supersedes retired
// lines into ARCHIVE.md through one Memory_File_Batch per source file with paired Ledger undo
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
CURATOR_PREVIEW_TEXT_MAX :: 160
CURATOR_INDEX_KEYS_MAX :: 5000

CURATOR_HYGIENE_PRIO_MIGRATION :: 0
CURATOR_HYGIENE_PRIO_DEDUP :: 1
CURATOR_HYGIENE_PRIO_AGENTS_MD :: 2
CURATOR_HYGIENE_PRIO_DEAD_WEIGHT :: 3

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

@(private = "file")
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
	if res.first_scan {
		curator_scan_migration(db, opts.project_roots, now, &cands)
	}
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
	if serr := curator_sync_hygiene_cases(cands[:], now, &res); serr != "" do return res, serr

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

// ---- 2. verification (Spec §3.6.B) ----

@(private = "file")
curator_parse_counter_query :: proc(cq: string) -> (detector, key: string, ok: bool) {
	if !strings.has_prefix(cq, "detector=") do return "", "", false
	idx := strings.index(cq, ";key=")
	if idx < 0 do return "", "", false
	detector = cq[len("detector="):idx]
	key = cq[idx + len(";key="):]
	return detector, key, detector != "" && key != ""
}

// Distinct reporting root sessions (hits) per distinct active root sessions (uses) for one papercut
// target over [from_s, to_s). Returns measured = false when the memory index is unavailable.
@(private = "file")
curator_papercut_window :: proc(
	db: ^sq.DB,
	root_map: ^Atlas_Root_Session_Map,
	entries: []Papercut_Entry,
	stamps: map[string]Atlas_Stamped_Papercut,
	target_kind, target_name: string,
	from_s, to_s: i64,
) -> (hits, uses: int, measured: bool) {
	if db == nil do return 0, 0, false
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
	st, perr := sq.prepare(db, `
		SELECT s.session_id, s.path, s.parent_session_id FROM sources s
		WHERE s.kind = 'transcript' AND EXISTS (
			SELECT 1 FROM tool_calls tc WHERE tc.source_id = s.source_id AND tc.ts_ms >= ?1 AND tc.ts_ms < ?2)
	`)
	if perr != "" || st == nil do return 0, 0, false
	defer sq.finalize(st)
	sq.bind_int64(st, 1, from_s * 1000)
	sq.bind_int64(st, 2, to_s * 1000)
	active := make(map[string]struct{}, 32, context.temp_allocator)
	rc := sq.step(st)
	for rc == sq.ROW {
		rk := atlas_root_session_map_lookup(root_map, sq.column_text(st, 0), sq.column_text(st, 1), sq.column_text(st, 2), context.temp_allocator)
		if rk != "" do active[rk] = {}
		rc = sq.step(st)
	}
	if rc != sq.DONE do return 0, 0, false
	return len(reporters), max(len(active), len(reporters)), true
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
	pc_entries: [dynamic]Papercut_Entry
	pc_stamps: map[string]Atlas_Stamped_Papercut
	if has_papercut {
		root_map = atlas_root_session_map_build(db, preserve_subagent = false, allocator = context.temp_allocator)
		pc_entries = papercut_read_entries(memory_store_dir(), "", "", context.temp_allocator)
		pc_stamps, _ = atlas_cases_stamped_papercuts_snapshot(context.temp_allocator)
	}

	cur_ver := TOOL_CALLS_SCHEMA_VER
	for c in applied {
		if curator_cancelled(opts.cancel) do break
		if c.applied_ts <= 0 do continue
		age := now - c.applied_ts
		if age < CURATOR_VERIFY_MIN_SECS {
			res.awaiting += 1
			continue
		}
		final := age >= CURATOR_VERIFY_FINAL_SECS

		if c.source_kind == "hygiene" {
			_, summary := atlas_case_evaluate_verification(c, 0, 0, cur_ver)
			if _, err := atlas_cases_record_verification(c.case_id, "unverifiable", summary, 0, 0, now_override = now); err != "" do return err
			res.unverifiable += 1
			continue
		}

		eval := c
		post_hits, post_uses := 0, 0
		measured := false
		base_hits, base_uses := -1, -1
		if c.source_kind == "papercut" {
			// Same counter over an equal-length pre-apply window and the post-apply window.
			pre_h, pre_u, pre_ok := curator_papercut_window(db, &root_map, pc_entries[:], pc_stamps, c.target_kind, c.target_name, c.applied_ts - age, c.applied_ts)
			post_h, post_u, post_ok := curator_papercut_window(db, &root_map, pc_entries[:], pc_stamps, c.target_kind, c.target_name, c.applied_ts, now + 1)
			if pre_ok && post_ok {
				measured = true
				post_hits, post_uses = post_h, post_u
				base_hits, base_uses = pre_h, pre_u
				eval.baseline_hits = pre_h
				eval.baseline_uses = pre_u
				eval.baseline_rate = pre_u > 0 ? f64(pre_h) / f64(pre_u) : 0
			}
		} else if det, key, ok := curator_parse_counter_query(c.counter_query); ok && db != nil {
			h, u, m, cerr := atlas_problems_count_case_window(db, opts.scope, det, key, c.applied_ts, now, opts.tz_off_s, opts.retention_days)
			if cerr == "" && m {
				measured = true
				post_hits, post_uses = h, u
			}
		}

		status, summary: string
		if c.normalizer_ver <= 0 || c.normalizer_ver != cur_ver {
			status, summary = atlas_case_evaluate_verification(eval, post_hits, post_uses, cur_ver)
		} else if !measured {
			if !final {
				res.awaiting += 1
				continue
			}
			status = "inconclusive"
			summary = "inconclusive: counter unavailable or below the detector floor over the post-apply window"
		} else {
			status, summary = atlas_case_evaluate_verification(eval, post_hits, post_uses, cur_ver)
			// Wait for more exercise inside the window; force the final verdict by 14 days.
			if status == "inconclusive" && post_uses < 5 && !final {
				res.awaiting += 1
				continue
			}
		}

		if _, err := atlas_cases_record_verification(c.case_id, status, summary, post_hits, post_uses, base_hits, base_uses, now); err != "" do return err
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

@(private = "file")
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
		for g in groups {
			in_file := false
			for r in g.retired {
				if items[r].rel == rel do in_file = true
			}
			if !in_file do continue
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
				cleanup_preview = strings.to_string(pb),
				cleanup_items   = citems,
			},
		})
	}
}

// ---- 3c. Repo AGENTS.md Promotion ----

@(private = "file")
curator_scan_agents_md :: proc(root: string, cands: ^[dynamic]Curator_Hygiene_Candidate) {
	real_root, added, _, diff, digest, err := agents_md_preview(root)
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
	recall, _ := curator_scan_recall_decay_candidates(now, context.temp_allocator)
	for rc in recall {
		if len(targets) >= CURATOR_CARD_MAX_ITEMS do break
		append(&targets, rc.id)
		append(&citems, curator_item("archive", rc.id, rc.version, rc.rel_path))
		if strings.builder_len(pb) > 0 do strings.write_byte(&pb, '\n')
		fmt.sbprintf(&pb, "[ ] Recall ^%s (%s, %dd old, 0 exposures in 60d)", rc.id, rc.rel_path, rc.age_days)
	}

	if recs, serr := skills_scan_all(context.temp_allocator); serr == "" {
		usage := curator_read_skill_usage(context.temp_allocator)
		for rec in recs {
			if len(targets) >= CURATOR_CARD_MAX_ITEMS do break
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
			append(&targets, fmt.tprintf("skill:%s", rec.meta.name))
			append(&citems, curator_item("skill", rec.meta.name, rec.meta.version, ""))
			if strings.builder_len(pb) > 0 do strings.write_byte(&pb, '\n')
			fmt.sbprintf(&pb, "[ ] Skill %s (agent-created, unused %dd)", rec.meta.name, idle_days)
		}
	}
	if len(targets) == 0 do return
	title := fmt.tprintf("Archive %d unused item(s) (60 days, 0 uses)", len(targets))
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
			cleanup_preview = strings.to_string(pb),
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

@(private = "file")
curator_scan_migration :: proc(db: ^sq.DB, roots: []string, now: i64, cands: ^[dynamic]Curator_Hygiene_Candidate) {
	items := curator_collect_memory_items(include_loaded = false)
	if len(items) == 0 do return
	err_sigs, op_classes := curator_index_trigger_keys(db)
	_, last_seen := exposure_log_decay_snapshot(context.temp_allocator)
	cutoff := now - i64(CURATOR_RECALL_DECAY_DAYS) * 86400

	targets := make([dynamic]string, 0, 8, context.temp_allocator)
	citems := make([dynamic]string, 0, 16, context.temp_allocator)
	pb := strings.builder_make(context.temp_allocator)
	n_actions := 0
	line :: proc(pb: ^strings.Builder, s: string) {
		if strings.builder_len(pb^) > 0 do strings.write_byte(pb, '\n')
		strings.write_string(pb, s)
	}
	for it in items {
		if n_actions >= CURATOR_CARD_MAX_ITEMS do break
		if it.locked || it.pinned do continue
		untrusted := memory_source_is_untrusted(it.source) || curator_trust_rank(it.source) == 0
		if !untrusted && it.trigger_kind == "" {
			if tk, key, ok := curator_exact_trigger_key(it.compare_text, err_sigs, op_classes); ok {
				append(&citems, curator_item("lesson", it.id, it.version, fmt.tprintf("%s=%s", tk, key)))
				line(&pb, fmt.tprintf("Keyed lesson (%s=%s) ^%s: %s", tk, key, it.id, curator_clip(it.compare_text)))
				n_actions += 1
				continue
			}
		}
		if it.source == "user_approved" && (it.kind == "lesson" || it.kind == "fact") {
			if root, ok := curator_scope_matches_root(it, roots); ok {
				append(&citems, curator_item("agents_md", it.id, it.version, root))
				line(&pb, fmt.tprintf("Route to %s/AGENTS.md ^%s: %s", root, it.id, curator_clip(it.compare_text)))
				n_actions += 1
				continue
			}
		}
		if it.source == "user" || it.source == "user_approved" {
			to := it.kind == "preference" ? "user" : "memory"
			append(&citems, curator_item("promote", it.id, it.version, to))
			line(&pb, fmt.tprintf("Promote to Loaded (%s) ^%s: %s", to == "user" ? "USER.md" : "MEMORY.md", it.id, curator_clip(it.compare_text)))
			n_actions += 1
			continue
		}
		if seen, was := last_seen[it.id]; was && seen >= cutoff do continue // recently useful: keep (searchable)
		append(&citems, curator_item("archive", it.id, it.version, it.rel))
		append(&targets, it.id)
		line(&pb, fmt.tprintf("Archive dead prose ^%s (%s, src:%s): %s", it.id, it.rel, it.source, curator_clip(it.compare_text)))
		n_actions += 1
	}
	if n_actions == 0 do return
	sort_ids := make([dynamic]string, 0, len(citems), context.temp_allocator)
	for ci in citems do append(&sort_ids, ci)
	title := fmt.tprintf("Recall migration: %d legacy note(s) to Loaded, AGENTS.md, keyed lessons or ARCHIVE.md", n_actions)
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
			why             = "One-time Recall migration (deterministic per-item suggestions; keyed lessons only for exact index keys)",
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
	existing, lerr := atlas_cases_list("", "hygiene", context.temp_allocator)
	if lerr != "" do return lerr
	by_id := make(map[string]Atlas_Case, len(existing), context.temp_allocator)
	for c in existing do by_id[c.case_id] = c

	pending_ids := make(map[string]bool, 16, context.temp_allocator)
	if snap, perr := pending_proposals_snapshot(context.temp_allocator); perr == "" {
		for p in snap do pending_ids[p.id] = true
	} else {
		return perr
	}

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
		stale_link := had && ex.status == "change_ready"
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
		saved, _, uerr := atlas_cases_upsert(next, now, context.temp_allocator, replace_sets = true, clear_linked_proposal = stale_link)
		if uerr != "" do return uerr

		if slots <= 0 do continue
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
			c.status = "change_ready"
			c.linked_proposal_id = r.id
			if _, _, uerr := atlas_cases_upsert(c, now, context.temp_allocator, replace_sets = true, clear_dismissed = true); uerr != "" do return uerr
			if !r.already_pending {
				res.cards_staged += 1
				append(&res.staged_case_ids, strings.clone(stage_cids[i], context.temp_allocator))
			}
		}
	}

	// Hygiene Cases with nothing left to clean retire cleanly (they reopen when the issue returns).
	for c in existing {
		if seen[c.case_id] || c.status != "observed" do continue
		r := c
		r.status = "resolved"
		r.auto_retired_ts = now
		if _, _, uerr := atlas_cases_upsert(r, now, context.temp_allocator, replace_sets = true); uerr != "" do return uerr
	}
	return ""
}

// ---- approval (called from proposal_approve_apply on the core thread) ----

@(private = "file")
Curator_Archive_Want :: struct {
	version:       int,
	superseded_by: string,
}

// Supersedes the wanted entries of ONE recall file into ARCHIVE.md in a single Memory_File_Batch with
// paired Ledger undo (source + ARCHIVE.md). Skips entries whose version changed, and locked/pinned
// lines. Never loads or writes FORGOTTEN.md.
@(private = "file")
curator_archive_lines :: proc(rel: string, want: map[string]Curator_Archive_Want, caller: Caller, why: string) -> (cid: u64, archived: int, err: string) {
	if !curator_recall_rel_ok(rel) do return 0, 0, fmt.tprintf("refused cleanup target file %q", rel)
	raw_dir := memory_store_dir(context.temp_allocator)
	if raw_dir == "" do return 0, 0, "notes root is not configured"
	mem_dir, derr := memory_ensure_dir_nofollow(raw_dir)
	if derr != "" do return 0, 0, derr

	sync.lock(&memory_write_mu)
	defer sync.unlock(&memory_write_mu)

	batch := Memory_File_Batch{mem_dir = mem_dir, caller = caller, link_pair = true}
	src_ix, serr := memory_batch_load(&batch, rel, fmt.tprintf("%s/%s", mem_dir, rel))
	if serr != "" do return 0, 0, serr
	if !batch.files[src_ix].prev_exists do return 0, 0, fmt.tprintf("%s no longer exists", rel)
	arch_ix, aerr := memory_batch_load(&batch, "ARCHIVE.md", fmt.tprintf("%s/ARCHIVE.md", mem_dir))
	if aerr != "" do return 0, 0, aerr

	today := memory_today_utc()
	kept := make([dynamic]string, 0, len(batch.files[src_ix].lines), context.temp_allocator)
	arch := make([dynamic]string, 0, len(batch.files[arch_ix].lines) + len(want), context.temp_allocator)
	for l in batch.files[arch_ix].lines do append(&arch, l)
	for ln in batch.files[src_ix].lines {
		if e, ok := memory_parse_entry_line(ln); ok {
			if w, wanted := want[e.id]; wanted && e.version == w.version && !e.locked && !curator_memory_line_is_pinned(ln) {
				if w.superseded_by != "" {
					append(&arch, fmt.tprintf("%s (superseded by ^%s on %s)", memory_format_entry(e), w.superseded_by, today))
				} else {
					append(&arch, fmt.tprintf("%s (archived %s)", memory_format_entry(e), today))
				}
				archived += 1
				continue
			}
		}
		append(&kept, ln)
	}
	if archived == 0 do return 0, 0, fmt.tprintf("memory changed since this card was created: nothing left to archive in %s", rel)

	summary := fmt.tprintf("curator: supersede %d entr%s (%s) into ARCHIVE.md", archived, archived == 1 ? "y" : "ies", rel)
	// Crash-safe order: ARCHIVE.md first, then the source file; the pair is linked for 1-click undo.
	memory_batch_mark_dirty(&batch, arch_ix, memory_join_lines(arch[:]), summary, primary = false)
	memory_batch_mark_dirty(&batch, src_ix, memory_join_lines(kept[:]), summary, primary = true)
	c, cerr := memory_batch_commit(&batch, "atlas", why)
	if cerr != "" do return 0, 0, cerr
	return c, archived, ""
}

// Groups `archive` items by their source file (item arg, or `fixed_rel` for dedup cards whose arg is
// the survivor id) and supersedes each file in its own paired batch (undo is LIFO across files).
// Returns the first committed change id for the Case link.
@(private = "file")
curator_archive_items :: proc(items: []Curator_Item, caller: Caller, why: string, fixed_rel := "", superseded := false) -> (first_cid: u64, archived: int, err: string) {
	by_rel := make(map[string]map[string]Curator_Archive_Want, 4, context.temp_allocator)
	rels := make([dynamic]string, 0, 4, context.temp_allocator)
	for it in items {
		if it.action != "archive" || !memory_id_ok(it.id) do continue
		rel := fixed_rel != "" ? fixed_rel : it.arg
		if rel == "" do continue
		if rel not_in by_rel {
			by_rel[rel] = make(map[string]Curator_Archive_Want, 8, context.temp_allocator)
			append(&rels, rel)
		}
		m := by_rel[rel]
		m[it.id] = Curator_Archive_Want{version = it.version, superseded_by = superseded ? it.arg : ""}
		by_rel[rel] = m
	}
	slice.sort(rels[:])
	for rel in rels {
		cid, n, aerr := curator_archive_lines(rel, by_rel[rel], caller, why)
		if aerr != "" do return first_cid, archived, aerr
		if first_cid == 0 do first_cid = cid
		archived += n
	}
	return first_cid, archived, ""
}

curator_hygiene_cleanup_approve :: proc(p: Pending_Proposal, caller: Caller) -> Result {
	items := make([dynamic]Curator_Item, 0, len(p.cleanup_items), context.temp_allocator)
	for raw in p.cleanup_items {
		if it, ok := curator_parse_item(raw); ok do append(&items, it)
	}
	if len(items) == 0 {
		return fail("this cleanup card has no curator items (staged by an older Deckhand); dismiss it and let the weekly curator re-propose")
	}
	why := p.why != "" ? p.why : "Atlas weekly curator cleanup"
	defer memory_sync_trigger()

	switch p.cleanup_op {
	case "dedup_merge":
		rel := ""
		survivors := make(map[string]bool, 4, context.temp_allocator)
		for it in items {
			if it.action == "file" do rel = it.arg
			if it.action == "archive" && it.arg != "" do survivors[it.arg] = true
		}
		if rel == "" do return fail("dedup card is missing its source file")
		// Fail closed when a survivor disappeared: never archive the last copy of a note.
		mem_dir := memory_store_dir(context.temp_allocator)
		for sid in survivors {
			loc, lerr := memory_locate_entry(mem_dir, sid)
			if lerr != "" do return fail(lerr)
			if !loc.found do return fail(fmt.tprintf("survivor ^%s no longer exists; refusing to archive its duplicates", sid))
		}
		cid, n, err := curator_archive_items(items[:], caller, why, fixed_rel = rel, superseded = true)
		if err != "" do return fail(err)
		return {ok = true, data = fmt.tprintf(`{{"op":"dedup_merge","archived":%d,"change_id":%d}}`, n, cid)}

	case "archive_stale":
		cid, n, err := curator_archive_items(items[:], caller, why)
		if err != "" do return fail(err)
		skills_archived := 0
		for it in items {
			if it.action != "skill" do continue
			// skill_curator_transition itself refuses user-authored, pinned and locked skills.
			scid, changed, serr := skill_curator_transition(it.id, "archived", "Atlas dead-weight archive: unused for >= 60 days")
			if serr == "" && changed {
				skills_archived += 1
				if cid == 0 do cid = scid
			}
		}
		return {ok = true, data = fmt.tprintf(`{{"op":"archive_stale","archived":%d,"skills_archived":%d,"change_id":%d}}`, n, skills_archived, cid)}

	case "migrate_recall":
		cid, n, err := curator_archive_items(items[:], caller, why)
		if err != "" do return fail(err)
		promoted, amd_cards, lesson_cards := 0, 0, 0
		warnings := make([dynamic]string, 0, 2, context.temp_allocator)
		mem_dir := memory_store_dir(context.temp_allocator)
		roots := make([dynamic]string, 0, 2, context.temp_allocator)
		for it in items {
			switch it.action {
			case "promote":
				r, _ := memory_curate_apply(Memory_Curate{op = "move", id = it.id, version = it.version, to = it.arg}, caller)
				if r.ok {
					promoted += 1
					if cid == 0 do cid = proposal_extract_json_u64(r.data, "change_id")
				} else {
					append(&warnings, fmt.tprintf("^%s: %s", it.id, r.error))
				}
			case "agents_md":
				if !slice.contains(roots[:], it.arg) do append(&roots, it.arg)
			case "lesson":
				eq := strings.index_byte(it.arg, '=')
				if eq <= 0 do continue
				tk, key := it.arg[:eq], it.arg[eq + 1:]
				loc, lerr := memory_locate_entry(mem_dir, it.id)
				if lerr != "" || !loc.found do continue
				text := scope_strip_inline_tags(loc.entry.text, context.temp_allocator)
				_, already, serr := pending_proposals_stage(Pending_Proposal{
					kind         = "triggered_lesson",
					signature    = proposal_triggered_lesson_signature(tk, key, text),
					summary      = fmt.tprintf("Keyed lesson (%s=%s) from Recall migration", tk, key),
					why          = fmt.tprintf("Recall migration: ^%s names %s %s present in the index", it.id, tk, key),
					trigger_kind = tk,
					trigger_key  = key,
					mem_text     = text,
					mem_kind     = "lesson",
				})
				if serr != "" {
					append(&warnings, fmt.tprintf("^%s: %s", it.id, serr))
				} else if !already {
					lesson_cards += 1
				}
			}
		}
		for root in roots {
			real_root, added, _, diff, digest, perr := agents_md_preview(root)
			if perr != "" || added == 0 do continue
			_, already, serr := pending_proposals_stage(Pending_Proposal{
				kind                  = "agents_md_promo",
				signature             = proposal_agents_md_promo_signature(real_root, digest),
				summary               = fmt.tprintf("Promote %d approved lesson(s) to %s/AGENTS.md", added, real_root),
				why                   = "Recall migration routed project lessons to the repository's AGENTS.md",
				promo_project_root    = real_root,
				promo_expected_digest = digest,
				promo_diff_preview    = diff,
			})
			if serr == "" && !already do amd_cards += 1
		}
		b := strings.builder_make(context.temp_allocator)
		fmt.sbprintf(&b, `{{"op":"migrate_recall","archived":%d,"promoted":%d,"agents_md_cards":%d,"lesson_cards":%d,"change_id":%d,"warnings":[`,
			n, promoted, amd_cards, lesson_cards, cid)
		for w, i in warnings {
			if i > 0 do strings.write_byte(&b, ',')
			json_quote(&b, w)
		}
		strings.write_string(&b, "]}")
		return {ok = true, data = strings.to_string(b)}
	}
	return fail(fmt.tprintf("unsupported cleanup_op %q", p.cleanup_op))
}
