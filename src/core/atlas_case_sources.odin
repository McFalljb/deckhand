package core

// Zero-LLM Atlas Case sources.
//
// Runs on memory_sync_worker right after the problem-state -> Case sync (same read-only
// connection), only while Atlas learning is active, at most once per
// ATLAS_CASE_SOURCES_INTERVAL_S. Both sources upsert through atlas_cases_upsert and leave muted
// Cases untouched. Nothing here calls a model or writes SQLite.
//
// - recurring_correction: user corrections from the indexed `role = 'user'` transcript chunks
//   of the last 30 days, grouped by synth_detect_recurring_corrections (same polarity, shared
//   tokens + Jaccard), counted per shared root session (atlas_root_session_map_build: a pi
//   session, its Claude bridge mirror twin and compacted continuations are ONE root). A Case
//   needs >= 3 distinct root sessions. Tier 2.
// - skill_friction: a Deckhand-managed skill used (a tool call reading
//   `<managed root>/<slug>/SKILL.md`, the managed-path check shared with the Codex / Copilot
//   parsers, or a Skill-tool invocation of a known managed skill) followed within 4 turns by a
//   cost-bearing tool failure (`is_error = 1`, not benign, not polling) or a user correction,
//   across >= 2 distinct root sessions. Passive recall tags (`[skill:<name>]` text in prompts or
//   tool output) never count: only tool-call notes are scanned. target_kind "skill", tier 2.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:hash"
import "core:slice"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import jg "../jsonguard"
import sq "../sqlite"

ATLAS_CASE_SOURCES_INTERVAL_S :: 3600
ATLAS_CASE_SOURCES_WINDOW_DAYS :: 30
ATLAS_CORRECTION_MIN_ROOTS :: 3
ATLAS_CORRECTION_MAX_CHUNKS :: 5000
ATLAS_CORRECTION_MAX_ROOTS :: 80
ATLAS_SKILL_FRICTION_MIN_ROOTS :: 2
ATLAS_SKILL_FRICTION_LOOKBACK_TURNS :: 4
ATLAS_SKILL_FRICTION_MAX_SESSIONS :: 40
ATLAS_SKILL_FRICTION_MAX_EVENTS_PER_SESSION :: 6

// Core-thread snapshot read by the worker (credential inode ids for transcript opens). Refreshed
// with every problem refresh snapshot. The capture takes no lock but its own: it runs inside
// atlas_problems_refresh_snap_capture, which callers reach while holding other locks (e.g.
// skills_mu during a skill write), and Odin mutexes are not re-entrant.
@(private = "file")
atlas_case_sources_mu: sync.Mutex
@(private = "file")
atlas_case_sources_cred_ids: [dynamic]Cred_Id
@(private = "file")
atlas_case_sources_snap_valid: bool
@(private = "file")
atlas_case_sources_last_run_s: i64 // atomic

// Core thread only.
@(private = "package")
atlas_case_sources_capture :: proc() {
	heap := runtime.heap_allocator()
	cids := credential_ids()
	sync.lock(&atlas_case_sources_mu)
	defer sync.unlock(&atlas_case_sources_mu)
	if atlas_case_sources_cred_ids.allocator.procedure == nil do atlas_case_sources_cred_ids = make([dynamic]Cred_Id, heap)
	clear(&atlas_case_sources_cred_ids)
	for c in cids do append(&atlas_case_sources_cred_ids, c)
	atlas_case_sources_snap_valid = true
}

@(private = "file")
atlas_case_sources_snapshot :: proc(allocator := context.temp_allocator) -> (cred_ids: []Cred_Id, ok: bool) {
	sync.lock(&atlas_case_sources_mu)
	defer sync.unlock(&atlas_case_sources_mu)
	if !atlas_case_sources_snap_valid do return nil, false
	ids := make([]Cred_Id, len(atlas_case_sources_cred_ids), allocator)
	copy(ids, atlas_case_sources_cred_ids[:])
	return ids, true
}

@(private = "package")
atlas_case_sources_reset_for_test :: proc() {
	sync.atomic_store(&atlas_case_sources_last_run_s, 0)
}

// One correction occurrence: root session, an L2 ref to the turn, and the sanitized text.
@(private = "file")
Atlas_Correction_Item :: struct {
	root, ref, session_id, source_path, harness: string,
	turn:                                        int,
	text:                                        string,
	mtime_s:                                     i64,
}

// memory_sync_worker entry (after atlas_cases_sync_from_problems). Throttled unless force.
@(private = "package")
atlas_case_sources_sync :: proc(ro_db: ^sq.DB, now_s: i64, cancel_flag: ^bool, force := false) -> (corrections, frictions: int, err: string) {
	if ro_db == nil || !atlas_learning_active() do return 0, 0, ""
	last := sync.atomic_load(&atlas_case_sources_last_run_s)
	if !force && last > 0 && now_s - last < ATLAS_CASE_SOURCES_INTERVAL_S do return 0, 0, ""
	sync.atomic_store(&atlas_case_sources_last_run_s, now_s)
	cred_ids, snap_ok := atlas_case_sources_snapshot()
	if !snap_ok do return 0, 0, "" // no core-thread snapshot yet: never open transcripts unchecked

	root_map := atlas_root_session_map_build(ro_db, false, context.temp_allocator)
	items := atlas_corrections_collect(ro_db, &root_map, now_s, cancel_flag)
	if cancel_flag != nil && sync.atomic_load(cancel_flag) do return 0, 0, ""
	corrections, err = atlas_corrections_upsert(items[:], now_s)
	if err != "" do return
	if cancel_flag != nil && sync.atomic_load(cancel_flag) do return
	frictions, err = atlas_skill_friction_scan(ro_db, &root_map, items[:], now_s, cred_ids, cancel_flag)
	return
}

// Correction-cue user messages (the same filters the synthesis digests use) from indexed user
// chunks of the last 30 days, newest sources first, bounded.
@(private = "file")
atlas_corrections_collect :: proc(ro_db: ^sq.DB, root_map: ^Atlas_Root_Session_Map, now_s: i64, cancel_flag: ^bool) -> [dynamic]Atlas_Correction_Item {
	out := make([dynamic]Atlas_Correction_Item, 0, 32, context.temp_allocator)
	since_ns := (now_s - ATLAS_CASE_SOURCES_WINDOW_DAYS * 86400) * 1_000_000_000
	st, perr := sq.prepare(ro_db, `
		SELECT c.session_id, c.source_path, c.start_pos, c.body, s.parent_session_id, s.harness, s.mtime_ns
		FROM chunks c JOIN sources s ON s.path = c.source_path
		WHERE c.kind = 'transcript' AND c.role = 'user' AND s.kind = 'transcript' AND s.mtime_ns >= ?1
		  AND length(c.body) < 2048
		ORDER BY s.mtime_ns DESC, c.start_pos ASC
		LIMIT ?2`)
	if perr != "" || st == nil do return out
	defer sq.finalize(st)
	sq.bind_int64(st, 1, since_ns)
	sq.bind_int64(st, 2, ATLAS_CORRECTION_MAX_CHUNKS)
	roots := make(map[string]bool, 32, context.temp_allocator)
	for sq.step(st) == sq.ROW {
		if cancel_flag != nil && sync.atomic_load(cancel_flag) do break
		sid := sq.column_text(st, 0)
		if !memory_session_id_valid(sid) do continue
		body := strings.trim_space(sq.column_text(st, 3))
		body = strings.trim_prefix(body, "User: ")
		t := strings.trim_space(body)
		if t == "" || review_has_untrusted_paste(t) || review_is_interrupt_text(t) || transcript_is_automated_notice(t) do continue
		if !review_user_message_is_signal(t) do continue
		item := review_sanitize_item(t, context.temp_allocator)
		if item == "" do continue
		path := strings.clone(sq.column_text(st, 1), context.temp_allocator)
		parent := sq.column_text(st, 4)
		root := atlas_root_session_map_lookup(root_map, sid, path, parent)
		if root == "" do continue
		if !roots[root] {
			if len(roots) >= ATLAS_CORRECTION_MAX_ROOTS do continue
			roots[root] = true
		}
		turn := int(sq.column_int64(st, 2))
		ref := turn >= 1 ? fmt.tprintf("%s#%d", sid, turn) : strings.clone(sid, context.temp_allocator)
		append(&out, Atlas_Correction_Item{
			root = root, ref = ref, session_id = strings.clone(sid, context.temp_allocator), source_path = path,
			harness = strings.clone(sq.column_text(st, 5), context.temp_allocator), turn = turn, text = item,
			mtime_s = sq.column_int64(st, 6) / 1_000_000_000,
		})
	}
	return out
}

@(private = "file")
atlas_case_hex12 :: proc(parts: ..string) -> string {
	h: u64 = 14695981039346656037
	for p in parts {
		h = hash.fnv64a(transmute([]u8)p, h)
		h = hash.fnv64a([]u8{0}, h)
	}
	return fmt.tprintf("%012x", h & 0xffff_ffff_ffff)
}

// Groups correction items into one digest per root session and stages recurring_correction Cases.
@(private = "file")
atlas_corrections_upsert :: proc(items: []Atlas_Correction_Item, now_s: i64) -> (n: int, err: string) {
	// One digest per root, oldest root first so a group's representative text stays stable.
	order := make([dynamic]string, 0, 16, context.temp_allocator)
	by_root := make(map[string]int, 16, context.temp_allocator)
	digests := make([dynamic]Synth_Session_Digest, 0, 16, context.temp_allocator)
	first_ref := make(map[string]string, 16, context.temp_allocator) // root -> ref of its first item
	newest := make(map[string]i64, 16, context.temp_allocator)
	for i := len(items) - 1; i >= 0; i -= 1 {
		it := items[i]
		idx, ok := by_root[it.root]
		if !ok {
			idx = len(digests)
			by_root[it.root] = idx
			append(&order, it.root)
			append(&digests, Synth_Session_Digest{session_label = it.root, user_corrections = make([dynamic]string, 0, 4, context.temp_allocator)})
		}
		d := &digests[idx]
		dup := false
		for ex in d.user_corrections do if ex == it.text { dup = true; break }
		if !dup && len(d.user_corrections) < SYNTH_DIGEST_MAX_PER_CAT * 2 do append(&d.user_corrections, it.text)
		newest[it.root] = max(newest[it.root], it.mtime_s)
	}
	if len(digests) < ATLAS_CORRECTION_MIN_ROOTS do return 0, ""
	groups := synth_detect_recurring_corrections(digests[:], context.temp_allocator)

	existing, lerr := atlas_cases_list("", "recurring_correction", context.temp_allocator)
	if lerr != "" do return 0, lerr
	for g in groups {
		if g.session_count < ATLAS_CORRECTION_MIN_ROOTS do continue
		_, g_toks := review_extract_polarity_and_tokens(g.text, context.temp_allocator)
		g_neg := g.polarity < 0 || synth_has_negation_polarity(g.text)
		// Reuse an existing Case whose summary is the same correction (stable id across runs).
		cid := ""
		prev: Atlas_Case
		for c in existing {
			_, c_toks := review_extract_polarity_and_tokens(c.summary, context.temp_allocator)
			c_neg := synth_has_negation_polarity(c.summary)
			if c_neg != g_neg do continue
			shared, jacc := rule_token_overlap(g_toks, c_toks)
			if shared >= SYNTH_MIN_SHARED_TOKENS && jacc >= SYNTH_MIN_JACCARD { cid, prev = c.case_id, c; break }
		}
		if cid == "" do cid = fmt.tprintf("case_corr_%s", atlas_case_hex12(strings.to_lower(g.text, context.temp_allocator)))
		// Root keys / refs: the roots whose digest holds an item of this group.
		// Sorted so the same roots always give the same stored set (no reorder churn).
		rkeys := make([dynamic]string, 0, len(g.session_labels), context.temp_allocator)
		for root in g.session_labels do append(&rkeys, root)
		slice.sort(rkeys[:])
		erefs := make([dynamic]string, 0, len(g.session_labels), context.temp_allocator)
		last_seen: i64 = 0
		for root in rkeys {
			last_seen = max(last_seen, newest[root])
			for it in items {
				if it.root != root do continue
				_, it_toks := review_extract_polarity_and_tokens(it.text, context.temp_allocator)
				shared, jacc := rule_token_overlap(it_toks, g_toks)
				if shared >= SYNTH_MIN_SHARED_TOKENS && jacc >= SYNTH_MIN_JACCARD && memory_ref_ok(it.ref) {
					if _, have := first_ref[root]; !have { first_ref[root] = it.ref; append(&erefs, it.ref) }
				}
			}
		}
		saved, uerr := atlas_case_source_upsert(Atlas_Case{
			case_id = cid, source_kind = "recurring_correction", severity_tier = 2,
			title = cut_utf8(fmt.tprintf("Repeated correction: %s", g.text), 160), summary = cut_utf8(g.text, 600),
			target_kind = "user_preference", distinct_root_sessions = len(rkeys),
			root_session_keys = rkeys, evidence_refs = erefs, last_seen_ts = last_seen,
		}, prev, cid == prev.case_id, now_s, newest, min_new_roots = 2) // newest = transcript mtime (the index has no turn time): one root that kept running is not enough
		if uerr != "" do return n, uerr
		if saved do n += 1
	}
	return n, ""
}

// Status decision for a source Case seen by a scan (kept in one place; atlas_case_source_upsert
// writes a status change as a compare-and-set transition). `roots` is the full sorted root set; `newest_ts` the newest
// evidence time of those roots.
//   - write=false when no new root session appeared (the same set, a reorder or a shrink): the
//     Case, its status and updated_ts stay untouched (the caller only advances last_seen_ts).
//   - Growth is judged against the full set: a key missing from the stored keys counts when the
//     stored set was not truncated or the key sorts inside the stored range; beyond the 32 stored
//     keys, a root count above distinct_root_sessions counts too.
//   - A new root reopens a resolved / verified Case unless its newest evidence is already past
//     the retire threshold; a pattern whose newest evidence is past it is never created.
@(private = "package")
atlas_case_source_next_status :: proc(cur: Atlas_Case, found: bool, roots: []string, newest_ts: i64 = 0, now_s: i64 = 0) -> (status: string, write: bool) {
	stale := newest_ts > 0 && now_s > 0 && now_s - newest_ts >= i64(ATLAS_PROB_RESOLVE_DAYS) * 86400
	if !found {
		if stale do return "", false
		return "observed", true
	}
	stored := cur.root_session_keys[:]
	truncated := len(stored) >= ATLAS_CASES_MAX_ROOT_SESSIONS || cur.distinct_root_sessions > len(stored)
	max_key := ""
	for k in stored do if k > max_key do max_key = k
	grew := truncated && len(roots) > cur.distinct_root_sessions
	if !grew {
		outer: for k in roots {
			for o in stored do if o == k do continue outer
			if truncated && k > max_key do continue // beyond the stored range: may be an old root
			grew = true
			break
		}
	}
	if !grew do return cur.status, false
	if !atlas_case_is_open_status(cur.status) && !stale do return "observed", true
	return cur.status, true
}

// Upserts one source Case unless it is muted or no new root session appeared; preserves the
// stored status (investigating / change_ready / applied / ...) and every investigation field.
// Without a new root, a newer evidence time only advances last_seen_ts (no status, no updated_ts),
// so a pattern still active in the same sessions is never retired as stale.
@(private = "file")
// root_ts: newest evidence time per root (for the early end of a fix's verification); min_new_roots:
// new roots past the grace window needed to end it.
atlas_case_source_upsert :: proc(c: Atlas_Case, prev: Atlas_Case, has_prev: bool, now_s: i64, root_ts: map[string]i64 = nil, min_new_roots := 1) -> (saved: bool, err: string) {
	cur := prev
	found := has_prev
	if !found {
		got, ok, gerr := atlas_cases_get(c.case_id, context.temp_allocator)
		if gerr != "" do return false, gerr
		cur, found = got, ok
	}
	if muted, _, _, _, merr := rejection_case_is_muted(c.case_id, c.current_rate, severity_tier = c.severity_tier, read_only = true); merr != "" || muted {
		return false, merr
	}
	status, write := atlas_case_source_next_status(cur, found, c.root_session_keys[:], c.last_seen_ts, now_s)
	if !write {
		if found && c.last_seen_ts > cur.last_seen_ts do _, _ = atlas_cases_advance_last_seen(c.case_id, c.last_seen_ts)
		return false, ""
	}
	nc := c
	nc.status = status
	nc.first_seen_ts = found ? cur.first_seen_ts : now_s
	if nc.last_seen_ts <= 0 do nc.last_seen_ts = now_s
	// An existing Case's status belongs to the stored Case (atlas_cases_upsert): a reopen is a
	// compare-and-set against the status (and link) read here; the link and watermark are kept.
	tr: Atlas_Case_Transition
	if found && status != cur.status {
		tr = {to = status, from = {cur.status}, expect_linked = true, linked_from = cur.linked_proposal_id, linked_to = cur.linked_proposal_id}
	}
	_, _, uerr := atlas_cases_upsert(nc, now_override = now_s, replace_sets = true, transition = tr)
	if uerr != "" do return false, uerr
	// A fix is being verified and this Case has no counter: a new root whose evidence is dated after
	// the grace window is a new occurrence after the fix (CAS on applied: reopens as regressed).
	// New post-grace roots accumulate across scans (post_hits, CAS on this apply) until min_new_roots.
	if found {
		if n := atlas_case_source_new_fix_roots(cur, c.root_session_keys[:], root_ts); n > 0 {
			if total, tok := atlas_cases_add_fix_occurrences(cur, n); tok && total >= max(min_new_roots, 1) {
				_, _ = atlas_cases_record_verification(cur, "regressed", "regressed: new occurrence after fix", total, 0, now_override = now_s)
			}
		}
	}
	return true, ""
}

// New roots in a scan that count as occurrences after a no-counter Case's fix: the Case is applied,
// the root is not in the stored set, and its evidence time (root_ts) is after applied_ts + grace.
// "New" uses the same rule as atlas_case_source_next_status: beyond a truncated stored set's range a
// key may be an old root and never counts.
@(private = "package")
atlas_case_source_new_fix_roots :: proc(cur: Atlas_Case, roots: []string, root_ts: map[string]i64) -> int {
	if cur.status != "applied" || cur.applied_ts <= 0 || atlas_case_has_counter(cur) || root_ts == nil do return 0
	stored := cur.root_session_keys[:]
	truncated := len(stored) >= ATLAS_CASES_MAX_ROOT_SESSIONS || cur.distinct_root_sessions > len(stored)
	max_key := ""
	for k in stored do if k > max_key do max_key = k
	n := 0
	outer: for k in roots {
		for o in stored do if o == k do continue outer
		if truncated && k > max_key do continue
		if root_ts[k] > cur.applied_ts + ATLAS_CASE_FIX_GRACE_SECS do n += 1
	}
	return n
}

// ---- skill_friction ----

@(private = "file")
Atlas_Friction_Session :: struct {
	session_id, source_path, parent, harness: string,
	events:                                   [dynamic]int,
	event_ts:                                 map[int]i64, // turn -> newest tool-call time (s); correction events have none
	mtime_s:                                  i64,
}

// Skill slugs a tool-call note uses: a managed SKILL.md path in the call's arguments, or a
// Skill-tool invocation of a skill whose SKILL.md exists under a managed root. Tool results and
// prose are never scanned.
@(private = "package")
atlas_skill_uses_in_note :: proc(note: string, roots: []string, dst: ^[dynamic]string) {
	if !strings.has_prefix(note, "[tool_call:") do return
	close := strings.index_byte(note, ']')
	if close < 0 do return
	tool := strings.trim_space(note[len("[tool_call:"):close])
	args := strings.trim_space(note[close + 1:])
	codex_extract_managed_skill_reads(args, roots, dst, context.temp_allocator)
	if strings.equal_fold(tool, "Skill") && strings.has_prefix(args, "{") {
		if v, perr := jg.parse_string(args, .JSON, false, context.temp_allocator); perr == nil {
			if obj, ok := v.(json.Object); ok {
				for key in ([]string{"skill", "command", "name"}) {
					if s, sok := obj[key].(json.String); sok {
						name := strings.trim_space(string(s))
						if col := strings.last_index_byte(name, ':'); col >= 0 do name = name[col + 1:]
						managed := false
						if skill_name_ok(name) {
							for r in roots {
								if k, _ := path_stat(fmt.tprintf("%s/%s/SKILL.md", r, name)); k == .File { managed = true; break }
							}
						}
						if managed {
							seen := false
							for d in dst^ do if d == name { seen = true; break }
							if !seen do append(dst, strings.clone(name, context.temp_allocator))
						}
						break
					}
				}
			}
		}
	}
}

@(private = "file")
atlas_skill_friction_scan :: proc(
	ro_db: ^sq.DB, root_map: ^Atlas_Root_Session_Map, corrections: []Atlas_Correction_Item, now_s: i64,
	cred_ids: []Cred_Id, cancel_flag: ^bool,
) -> (n: int, err: string) {
	sessions := make(map[string]^Atlas_Friction_Session, 32, context.temp_allocator)
	order := make([dynamic]string, 0, 32, context.temp_allocator)
	add_event :: proc(sessions: ^map[string]^Atlas_Friction_Session, order: ^[dynamic]string, sid, path, parent, harness: string, turn: int, mtime_s: i64, event_s: i64 = 0) {
		if turn < 1 || path == "" do return
		s, ok := sessions[path]
		if !ok {
			if len(order) >= ATLAS_SKILL_FRICTION_MAX_SESSIONS do return
			s = new(Atlas_Friction_Session, context.temp_allocator)
			s^ = {session_id = sid, source_path = path, parent = parent, harness = harness, events = make([dynamic]int, 0, 4, context.temp_allocator), event_ts = make(map[int]i64, 4, context.temp_allocator), mtime_s = mtime_s}
			sessions[path] = s
			append(order, path)
		}
		if event_s > 0 do s.event_ts[turn] = max(s.event_ts[turn], event_s)
		for e in s.events do if e == turn do return
		if len(s.events) < ATLAS_SKILL_FRICTION_MAX_EVENTS_PER_SESSION do append(&s.events, turn)
	}
	since_ms := (now_s - ATLAS_CASE_SOURCES_WINDOW_DAYS * 86400) * 1000
	st, perr := sq.prepare(ro_db, `
		SELECT s.session_id, s.path, s.parent_session_id, s.harness, tc.turn_idx, s.mtime_ns, tc.ts_ms
		FROM tool_calls tc JOIN sources s ON s.source_id = tc.source_id
		WHERE tc.is_error = 1 AND tc.is_benign_err = 0 AND tc.is_polling = 0 AND tc.turn_idx >= 1 AND tc.ts_ms >= ?1
		  AND s.kind = 'transcript' AND ` + TOOL_CALLS_DEDUP_PREDICATE_SQL + `
		ORDER BY tc.ts_ms DESC
		LIMIT 2000`)
	if perr == "" && st != nil {
		sq.bind_int64(st, 1, since_ms)
		for sq.step(st) == sq.ROW {
			sid := sq.column_text(st, 0)
			if !memory_session_id_valid(sid) do continue
			add_event(&sessions, &order, strings.clone(sid, context.temp_allocator), strings.clone(sq.column_text(st, 1), context.temp_allocator),
				strings.clone(sq.column_text(st, 2), context.temp_allocator), strings.clone(sq.column_text(st, 3), context.temp_allocator),
				int(sq.column_int64(st, 4)), sq.column_int64(st, 5) / 1_000_000_000, sq.column_int64(st, 6) / 1000)
		}
		sq.finalize(st)
	}
	for c in corrections do add_event(&sessions, &order, c.session_id, c.source_path, "", c.harness, c.turn, c.mtime_s)
	if len(order) == 0 do return 0, ""

	roots_list := make([dynamic]string, 0, 8, context.temp_allocator)
	for r in skills_codex_managed_roots(context.temp_allocator) do append(&roots_list, r)
	notes_r, export_r := skills_copilot_managed_roots(context.temp_allocator)
	for r in notes_r do append(&roots_list, r)
	for r in export_r do append(&roots_list, r)

	Skill_Hits :: struct { roots: [dynamic]string, refs: [dynamic]string, last_seen: i64, root_ts: map[string]i64 }
	hits := make(map[string]^Skill_Hits, 8, context.temp_allocator)
	for path in order {
		if cancel_flag != nil && sync.atomic_load(cancel_flag) do return 0, ""
		s := sessions[path]
		slice.sort(s.events[:])
		root := atlas_root_session_map_lookup(root_map, s.session_id, s.source_path, s.parent)
		if root == "" do continue
		// One window per merged [event - 4, event] span.
		i := 0
		for i < len(s.events) {
			from_t := max(1, s.events[i] - ATLAS_SKILL_FRICTION_LOOKBACK_TURNS)
			to_t := s.events[i]
			j := i + 1
			for j < len(s.events) && s.events[j] - ATLAS_SKILL_FRICTION_LOOKBACK_TURNS <= to_t + 1 && s.events[j] - from_t <= 24 { to_t = s.events[j]; j += 1 }
			evs := s.events[i:j]
			i = j
			fd, stamp, ok := memory_open_regular_fd(s.source_path, check_cred = true, has_cred_snapshot = true, cred_ids = cred_ids)
			if !ok do continue
			w := memory_read_transcript_turn_window(fd, stamp, s.harness, s.source_path, from_t, to_t, include_tools = true, cancel_flag = cancel_flag, alloc = context.temp_allocator)
			posix.close(fd)
			if !w.ok do continue
			for tn in w.turns {
				used := make([dynamic]string, 0, 2, context.temp_allocator)
				for note in tn.tool_notes do atlas_skill_uses_in_note(note, roots_list[:], &used)
				if len(used) == 0 do continue
				for ev in evs {
					if ev < tn.turn_idx || ev - tn.turn_idx > ATLAS_SKILL_FRICTION_LOOKBACK_TURNS do continue
					for slug in used {
						h, have := hits[slug]
						if !have {
							h = new(Skill_Hits, context.temp_allocator)
							h.roots = make([dynamic]string, 0, 4, context.temp_allocator)
							h.refs = make([dynamic]string, 0, 4, context.temp_allocator)
							h.root_ts = make(map[string]i64, 4, context.temp_allocator)
							hits[slug] = h
						}
						// The friction event's own time (a still-running session's mtime is not evidence);
						// a correction event has none, so its transcript mtime counts for recency only.
						ets := s.event_ts[ev]
						h.last_seen = max(h.last_seen, ets > 0 ? ets : s.mtime_s) // every session counts for recency
						h.root_ts[root] = max(h.root_ts[root], ets)
						seen := false
						for r in h.roots do if r == root { seen = true; break }
						if seen do continue
						append(&h.roots, root)
						ref := tn.turn_idx == ev ? fmt.tprintf("%s#%d", s.session_id, ev) : fmt.tprintf("%s#%d-%d", s.session_id, tn.turn_idx, ev)
						if memory_ref_ok(ref) do append(&h.refs, ref)
					}
				}
			}
		}
	}
	slugs := make([dynamic]string, 0, len(hits), context.temp_allocator)
	for k in hits do append(&slugs, k)
	slice.sort(slugs[:])
	for slug in slugs {
		h := hits[slug]
		if len(h.roots) < ATLAS_SKILL_FRICTION_MIN_ROOTS do continue
		slice.sort(h.roots[:])
		cid := fmt.tprintf("case_skfr_%s", atlas_case_hex12(slug))
		saved, uerr := atlas_case_source_upsert(Atlas_Case{
			case_id = cid, source_kind = "skill_friction", severity_tier = 2,
			title = fmt.tprintf("Friction after using skill %s", slug),
			summary = fmt.tprintf("In %d sessions a tool failure or a correction followed within %d turns of using the %s skill.", len(h.roots), ATLAS_SKILL_FRICTION_LOOKBACK_TURNS, slug),
			target_kind = "skill", target_name = slug, distinct_root_sessions = len(h.roots),
			root_session_keys = h.roots, evidence_refs = h.refs, last_seen_ts = h.last_seen,
		}, {}, false, now_s, h.root_ts)
		if uerr != "" do return n, uerr
		if saved do n += 1
	}
	return n, ""
}

// ---- user-correction signal helpers (shared with recurring_corrections Case source) ----

@(private = "file")
CASE_SOURCE_ITEM_MAX :: 240

@(private = "file")
CASE_SOURCE_SIGNAL_CUES := [?]string{
	"prefer ",
	"i prefer",
	"always ",
	"never ",
	"instead",
	"don't ",
	"do not ",
	"stop ",
	"remember ",
	"actually,",
	"actually ",
	"wrong",
	"no, ",
	"please use ",
	"use ",
	"make sure ",
	"avoid ",
	"rule:",
	"convention",
	"conventions",
	"from now on",
}

@(private = "package")
review_has_untrusted_paste :: proc(txt: string) -> bool {
	if strings.contains(txt, "\x1b[200~") || strings.contains(txt, "\x1b[201~") do return true
	if strings.contains(txt, "<<<MEMORY_DATA_") || strings.contains(txt, "<<<UNTRUSTED") || strings.contains(txt, "<<<REVIEW_DIGEST_") || strings.contains(txt, "<<<SYNTH_DIGEST_") do return true
	return false
}

@(private = "package")
review_is_interrupt_text :: proc(txt: string) -> bool {
	if strings.has_prefix(txt, "[Request interrupted") || strings.has_prefix(txt, "<turn_aborted>") do return true
	low := strings.to_lower(txt, context.temp_allocator)
	return strings.contains(low, "permission denied") ||
		strings.contains(low, "user denied") ||
		strings.contains(low, "tool use was rejected") ||
		strings.contains(low, "interrupted by user")
}

@(private = "file")
case_source_is_word_byte :: proc(b: u8) -> bool {
	return (b >= 'a' && b <= 'z') || (b >= '0' && b <= '9') || b == '_'
}

@(private = "file")
case_source_contains_cue_bounded :: proc(low, cue: string) -> bool {
	if len(cue) == 0 || len(low) < len(cue) do return false
	need_right := case_source_is_word_byte(cue[len(cue) - 1])
	pos := 0
	for pos <= len(low) - len(cue) {
		idx := strings.index(low[pos:], cue)
		if idx < 0 do return false
		start := pos + idx
		end := start + len(cue)
		left_ok := start == 0 || !case_source_is_word_byte(low[start - 1])
		right_ok := !need_right || end == len(low) || !case_source_is_word_byte(low[end])
		if left_ok && right_ok do return true
		pos = start + 1
	}
	return false
}

@(private = "package")
review_user_message_is_signal :: proc(txt: string) -> bool {
	if len(txt) < 12 do return false
	low := strings.to_lower(txt, context.temp_allocator)
	for cue in CASE_SOURCE_SIGNAL_CUES {
		if case_source_contains_cue_bounded(low, cue) do return true
	}
	return false
}

@(private = "package")
review_sanitize_item :: proc(s: string, alloc: runtime.Allocator) -> string {
	clean := memory_clean_single_line(s)
	red := redact_secrets(clean)
	red = review_neutralize_fences(red, context.temp_allocator)
	cut := cut_utf8(red, CASE_SOURCE_ITEM_MAX)
	return strings.clone(cut, alloc)
}
