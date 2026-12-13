package main

// Atlas › Insights & Problems › Cases: the primary list (atlas_cases_list
// include_muted, sorted by the core: severity tier, then friction minutes), split here into
//   - the open Cases, one card each: tier, status, target, "N min across M sessions", the counter
//     ("Watching: …" / "Verifying: …"), evidence refs, the last finding, and Investigate,
//     Mute 30d (never tier 1), Draft Issue (deckhand targets; copy only), Open Fix Session
//     (core-stamped Cases; ui_atlas_fix_session.odin) and, for a detector Case, Problem details
//     (its atlas_problems row and Occurrences: ui_atlas_insights.odin);
//   - Muted (N), folded: expiry, reason, and Unmute;
//   - Closed (N), folded: resolved, verified (with its receipt) and unverifiable Cases.
// Investigate is queued, never busy: its first reply is the queue position, the finding comes in
// the command's finished event (atlas_cases_on_event). Every result shows only once the core
// replied. Tab / Shift+Tab and Enter / Space reach every button here (atlas_cases_key).

import "base:runtime"
import "core:crypto/sha2"
import "core:fmt"
import "core:hash"
import "core:mem/virtual"
import "core:strings"
import "core:sync"
import "core:time"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

ATLAS_CURATOR_INV_W :: 240 // the curator inventory card beside Routing Telemetry
ATLAS_CURATOR_INV_SIDE_MIN_W :: 640 // narrower: stacked under it
ATLAS_CASE_MUTE_DAYS :: 30
ATLAS_CASES_OTHER_FORM :: "Close the open form first" // another view's form holds the drawer (split panes)
ATLAS_CASES_EARLY_MAX :: 16 // finished events kept while an Investigate's first reply is on its way
ATLAS_CASE_INV_UNTRACKED :: "Queued, but this window can't follow it. If it finishes, its finding shows on this Case."
ATLAS_CASE_INV_LINK_LOST :: "Lost track of this investigation: the connection to Deckhand's background core ended. If it finishes, its finding shows on this Case; if not, investigate again."

// Where a Case shows: every status the core writes (atlas_case_valid_status) has one; an unknown
// one stays in the open list, so nothing vanishes.
Atlas_Case_Section :: enum u8 {
	Main,
	Muted,
	Closed,
}

Atlas_Case_Inv_Phase :: enum u8 {
	Sending, // atlas_investigate sent; its first reply is on its way
	Queued, // queued or running (position 0); the finding comes in its finished event
	Done,
	Failed,
}

Atlas_Case_Inv :: struct {
	case_id:    string, // heap
	phase:      Atlas_Case_Inv_Phase,
	fix_capture, fix_watch: i64,
	fix_revision: u64,
	async:      Client_Async, // first reply; reused for explicit admission only in .Done
	admitted_finding_id: string, // in atlas_cases.inv_arena
	request_id: u64, // the core's id for the run (its finished event's)
	link:       rawptr, // client.sock it was queued over (nil in process): its finished event comes only there
	position:   int,
	err:        string, // heap: the whole line shown
	result:     core.Atlas_Wire_Investigation, // in atlas_cases.inv_arena
}

// Atlas_Drawer variants (ui_atlas_ops.odin): one Case's issue draft, and its Fix Session preview
// (the preview itself is atlas_cases.fix).
Atlas_Drawer_Case_Issue :: struct {
	case_id: string, // heap
	title:   string, // heap
	body:    string, // heap (Markdown)
	copied:  bool, // the clipboard took it
}

Atlas_Drawer_Fix_Session :: struct {
	case_id: string, // heap
}

Atlas_Cases_Kbd_Item :: struct {
	hit: Hit_Atlas,
	id:  clay.ElementId,
	key: u64, // what it acts on (a Case, an evidence chip's card and ref; 0: hit says it all)
}

// Tab order: the buttons the last layout drew (inside an open Case drawer: its own only). The
// focus follows what a button acts on, never its row: a reload or re-sort moves it with its Case,
// and a Case gone takes it away.
Atlas_Cases_Kbd :: struct {
	items:     [dynamic]Atlas_Cases_Kbd_Item, // the last layout's (keys come between layouts)
	focus:     Hit_Atlas,
	focus_key: u64,
	has:       bool,
}

Atlas_Findings_Merge_Preview :: struct {
	active:          bool,
	finding_id:      string, // heap
	finding_v:       u64,
	outcome:         string, // heap ("preview_ready" | "continue_on_mac")
	reason:          string, // heap
	continue_on_mac: bool,
	merge_token:     string, // heap; wiped and freed on cancel/disconnect/version change/completion
	repo:            string, // heap
	pr_number:       int,
	pr_url:          string, // heap
	diff_url:        string, // heap
	base_ref:        string, // heap
	base_sha:        string, // heap
	head_sha:        string, // heap
	additions:       int,
	deletions:       int,
	files:           [dynamic]string, // heap
	ci_state:        string, // heap
	review_decision: string, // heap
	revert:          bool,
	reverts_sha:     string, // heap
	expires_at:      i64,
}

Atlas_Findings_State :: struct {
	list:          core.Atlas_Wire_Findings_List, // in res[.Findings].arena
	revision:      u64, // every hit binds to one snapshot, including its actions and versions
	show:          [3]bool,
	details:       string, // borrowed from list
	dismiss:       string,
	note:          Text_Field,
	merge_preview: Atlas_Findings_Merge_Preview,
}

Atlas_Cases_State :: struct {
	findings: Atlas_Findings_State,
	observed_through: i64, // last presented capture or Undo; survives expiry
	watch: struct {
		id, newest, sent: i64,
		link: rawptr,
		learning: bool,
		sent_at: time.Tick,
		reply: string, // one private response, heap; never in client.results
	},
	want_evidence:   bool, // explicit opening coalesced behind an ordinary load
	asked_evidence:  bool, // the request currently in flight
	list:            core.Atlas_Wire_Cases_List, // in res[.Cases].arena
	revision:        u64,    // reject a Case link hit from an earlier list
	inbox_case:      string, // heap: both ends of the pending jump, never a row number
	inbox_proposal:  string,
	inbox_focus:     Client_Async, // this jump's Focus_Tab, independent of the proposal read
	invalidated:     bool, // awaiting the first good Cases read after Undo
	previous_cases:  []core.Atlas_Wire_Case, // borrowed from the same arena; timestamp comparisons only
	show_muted:      bool,
	show_closed:     bool,
	details_case_id: string, // heap: the detector Case whose Problem details are open
	invs:            [dynamic]Atlas_Case_Inv,
	inv_arena:       virtual.Arena,
	inv_arena_init:  bool,
	finished_mu:     sync.Mutex, // finished events may come off the main thread (in process)
	finished:        [dynamic]core.Finished_Event, // heap results, drained by atlas_cases_tick
	kbd:             Atlas_Cases_Kbd,
	fix:             Atlas_Fix_State, // ui_atlas_fix_session.odin
	issue_req:       string, // heap: the Case whose Draft Issue was asked for last (only its reply opens)
}

atlas_cases: Atlas_Cases_State

// ---- status, tier and section words ----

atlas_case_section :: proc(c: core.Atlas_Wire_Case) -> Atlas_Case_Section {
	switch c.status {
	case "resolved", "verified", "unverifiable": return .Closed
	}
	return c.muted ? .Muted : .Main
}

atlas_case_tier :: proc(tier: int) -> (string, core.Rgba) {
	th := theme()
	switch tier {
	case 1: return "Harness / MCP breakage", th.error
	case 2: return "Recurring friction", th.waiting
	case 3: return "Performance regression", th.waiting
	case 4: return "Hygiene", th.text_muted
	}
	return "Case", th.text_muted
}

atlas_case_source :: proc(kind: string) -> string {
	switch kind {
	case "tool_problem":         return "Detector"
	case "papercut":             return "Papercut"
	case "recurring_correction": return "Correction"
	case "skill_friction":       return "Skill friction"
	case "hygiene":              return "Hygiene"
	case "swarm_health":         return "Subagents"
	}
	return kind
}

atlas_case_status :: proc(c: core.Atlas_Wire_Case) -> (string, core.Rgba) {
	th := theme()
	if atlas_case_investigating(c) do return "Investigating…", th.running
	switch c.status {
	case "observed":      return "", th.text_secondary // open: no chip
	case "change_ready":  return "Fix waiting in Inbox", th.accent
	case "applied":
		for v in atlas_cases.list.verifying do if v.case_id == c.case_id {
			if v.awaiting_sweep do return "Verifying (awaiting sweep)", th.accent
			return fmt.tprintf("Verifying (%dd left)", max(v.days_left, 0)), th.accent
		}
		return "Verifying", th.accent
	case "no_effect":     return "Fix had no effect", th.waiting
	case "regressed":     return "Came back after fix", th.error
	case "inconclusive":  return "Inconclusive", th.text_muted
	case "verified":      return "Verified", th.done
	case "resolved":      return c.auto_retired_ts > 0 ? "Auto-retired" : "Resolved", th.text_muted
	case "unverifiable":  return "Unverifiable", th.text_muted
	}
	return c.status != "" ? c.status : "Open", th.text_secondary
}

@(private = "file")
atlas_case_verdict_label :: proc(v: string) -> string {
	switch v {
	case "real_problem":   return "Real problem"
	case "benign":         return "Harmless"
	case "detector_noise": return "Detector noise"
	case "cannot_tell":    return "Can't tell"
	}
	return v != "" ? v : "Finding"
}

@(private = "file")
atlas_case_minutes :: proc(m: f64) -> string {
	if m < 1 do return "under 1 min"
	if m < 120 do return fmt.tprintf("%d min", int(m + 0.5))
	return fmt.tprintf("%.1f h", m / 60)
}

@(private = "file")
atlas_case_muted_for :: proc(expires_ts: i64) -> string {
	left := expires_ts - time.now()._nsec / 1_000_000_000
	if expires_ts <= 0 do return "Muted"
	if left < 86400 do return "Muted for less than a day more"
	days := int((left + 86399) / 86400)
	return fmt.tprintf("Muted for %d more day%s", days, days == 1 ? "" : "s")
}

@(private = "file")
atlas_case_date :: proc(ts: i64) -> string {
	if ts <= 0 do return ""
	y, mon, d := time.date(time.unix(ts, 0))
	@(static, rodata) names := [12]string{"Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"}
	now_y, _, _ := time.date(time.now())
	if y != now_y do return fmt.tprintf("%s %d, %d", names[int(mon) - 1], d, y)
	return fmt.tprintf("%s %d", names[int(mon) - 1], d)
}

atlas_case_investigating :: proc(c: core.Atlas_Wire_Case) -> bool {
	if c.status == "investigating" do return true
	if i := atlas_case_inv_index(c.case_id); i >= 0 {
		ph := atlas_cases.invs[i].phase
		return ph == .Sending || ph == .Queued
	}
	return false
}

@(private = "file")
atlas_case_can_investigate :: proc(c: core.Atlas_Wire_Case) -> bool {
	return c.source_kind != "hygiene" && c.status != "applied" && atlas_case_section(c) == .Main
}

atlas_case_at :: proc(idx: int) -> ^core.Atlas_Wire_Case {
	if idx < 0 || idx >= len(atlas_cases.list.cases) do return nil
	return &atlas_cases.list.cases[idx]
}

// ---- the resource, cleanup ----

// A watch belongs to this mount, including an unfocused visible split pane.
// Check actual visibility too: page_tick can precede visibility bookkeeping.
atlas_cases_watch_visible :: proc() -> bool {
	return client.attached && client_separate() && !client.lost && !client.hidden &&
	       .Insights in atlas_page.visible_views && atlas_view_visible(.Insights)
}

// A pending save may already have committed. Revoke only unspent offers.
@(private = "file")
atlas_cases_disarm_admission :: proc() {
	for &e in atlas_cases.invs do if e.fix_capture != 0 && e.phase == .Done do e.result.admit_token = 0
}

atlas_cases_watch_cancel :: proc() {
	atlas_cases_disarm_admission()
	w := &atlas_cases.watch
	w.sent_at = {}
	atlas_load_str_set(&w.reply, "")
}

atlas_cases_watch_stop :: proc() {
	w := &atlas_cases.watch
	if w.id == 0 && !atlas_cases.want_evidence do return
	if w.id > 0 && client.attached && !client.lost && client_separate() && rawptr(client.sock) == w.link {
		_ = client_send_raw(core.window_msg_case(w.id, 0))
	}
	atlas_cases_watch_cancel()
	w^ = {}
	atlas_cases_revoke_evidence()
}

// Discard private work only. An explicit list may still be on the wire.
atlas_cases_watch_discard :: proc() {
	atlas_cases_watch_cancel()
	atlas_cases.watch.sent = atlas_cases.watch.newest
}

atlas_cases_revoke_evidence :: proc() {
	atlas_cases_disarm_admission()
	atlas_cases.want_evidence, atlas_cases.asked_evidence = false, false
	atlas_cases.list.observed_tick_ns = 0
}

// An overlapping explicit read can finish on either side of the action.
// Only a definite refusal leaves it eligible. Never restore a saved snapshot.
atlas_cases_action_result :: proc(status: Client_Async_Status, r: core.Result) {
	if status == .Pending || (status == .Done && !r.ok && !r.pending && r.error != "") do return
	atlas_cases_revoke_evidence()
}

atlas_cases_watch_check :: proc() {
	w := &atlas_cases.watch
	if w.id == 0 && !atlas_cases.want_evidence do return
	if !atlas_cases_watch_visible() || (w.id > 0 && rawptr(client.sock) != w.link) {
		// Two replica frames can leave and re-enter Insights before layout.
		// Record the unmount so the returning pane gets its normal opening read.
		if !client.lost && !client.hidden && !atlas_view_visible(.Insights) do atlas_page.visible_views -= {.Insights}
		atlas_cases_watch_stop()
		return
	}
	// The core's rejection uses the actual learning transition time. A new
	// capture (even its offer) can precede receipt of the resumed State.
	learning := core.atlas_learning_active()
	if (w.learning && !learning) || core.atlas_case_fallback_active() {
		atlas_cases_watch_discard()
		atlas_cases_revoke_evidence()
	}
	w.learning = learning
}

// The receive loop only records the newest offer and a matching answer.
// A late or abandoned frame owns no result slot and needs no tombstone.
atlas_cases_watch_frame :: proc(m: core.Window_Msg) {
	w := &atlas_cases.watch
	if w.id == 0 || m.case_watch != w.id || m.case_nonce <= 0 || w.link != rawptr(client.sock) || !atlas_cases_watch_visible() do return
	if m.kind == .Case_Offer {
		if m.case_nonce > w.newest do atlas_cases_disarm_admission()
		w.newest = max(w.newest, m.case_nonce)
	} else if w.sent_at != {} && m.case_nonce == w.sent && w.reply == "" {
		text := m.text == "" || len(m.text) > core.ATLAS_CASE_SNAPSHOT_MAX_BYTES ? "null" : m.text
		atlas_load_str_set(&w.reply, text)
	}
	app.redraw = true
}

// Suppress presentation without blocking the status reload: Mute/Unmute
// stay in flight until it settles. A queued run no longer owns the list.
@(private = "file")
atlas_cases_mutating :: proc() -> bool {
	if atlas_inbox_undo_pending() || atlas_op_in_flight(.Case_Mute) || atlas_op_in_flight(.Case_Unmute) || atlas_op_in_flight(.Fix_Session_Open) || atlas_page.fix_prep.async.active do return true
	for e in atlas_cases.invs do if e.phase == .Sending || e.async.active do return true
	return false
}

// Outside layout, after ordinary reads and mutations. One outstanding read;
// a burst behind it costs at most one follow-up, never a replay or a poll.
atlas_cases_watch_tick :: proc() -> bool {
	w := &atlas_cases.watch
	if w.id == 0 || (w.sent_at == {} && w.newest <= w.sent) do return false
	if !atlas_cases_watch_visible() || !core.atlas_learning_active() || core.atlas_case_fallback_active() ||
	   atlas_cases.invalidated || atlas_page.res[.Cases].load.async.active || atlas_cases_mutating() {
		return false
	}
	if w.sent_at != {} {
		timed_out := time.tick_since(w.sent_at) >= ATLAS_LOAD_TIMEOUT
		if w.reply == "" && !timed_out do return false
		if w.sent == w.newest {
			if timed_out do atlas_cases.list.observed_tick_ns = 0
			else do atlas_cases_replace({ok = true, data = w.reply}, automatic = true)
		}
		atlas_cases_watch_cancel()
	}
	if w.newest > w.sent {
		w.sent = w.newest
		if client_send_raw(core.window_msg_case(w.id, w.sent)) do w.sent_at = time.tick_now()
		else do atlas_cases.list.observed_tick_ns = 0
	}
	return true
}

// Drop the old socket's list evidence and request. Investigation tracking has
// its own lost-link behavior.
atlas_cases_reattached :: proc() {
	atlas_op_cancel(.Finding_Decide)
	atlas_op_cancel(.Finding_Fix)
	atlas_op_cancel(.Finding_Stop)
	atlas_op_cancel(.Finding_Merge_Preview)
	atlas_op_cancel(.Finding_Merge_Confirm)
	atlas_op_cancel(.Finding_Revert)
	atlas_ops_finished_clear()
	load := &atlas_page.res[.Findings].load
	had_findings_state := len(atlas_cases.findings.list.findings) > 0 || load.err != "" || load.async.active
	atlas_load_clear(load)
	atlas_page.res[.Findings].loaded = false
	if had_findings_state do atlas_load_set_err(load, "connection changed")
	atlas_findings_clear()
	atlas_cases.watch.link = nil // never send the old watch to a replacement peer
	atlas_cases_watch_stop()
	atlas_inbox_invalidate()
	atlas_cases.revision += 1
	atlas_page.res[.Cases].loaded = false // old rows cannot navigate until refreshed
	atlas_load_clear(&atlas_page.res[.Cases].load)
	atlas_cases_revoke_evidence()
}

@(private = "file")
atlas_case_timestamp :: proc(cases: []core.Atlas_Wire_Case, id: string) -> (i64, bool) {
	if id == "" do return 0, false
	for c in cases do if c.case_id == id do return c.updated_ts, true
	return 0, false
}

atlas_cases_after_undo :: proc() {
	atlas_cases_watch_discard()
	atlas_cases.observed_through = time.tick_now()._nsec
	atlas_inbox_invalidate()
	// Undo supersedes both the current read and any coalesced opening.
	atlas_cases.want_evidence, atlas_cases.asked_evidence = false, false
	// Keep the drawer and the expanded Case, but no actionable rows or telemetry.
	if !atlas_cases.invalidated do atlas_cases.previous_cases = atlas_cases.list.cases
	atlas_cases.invalidated = true
	atlas_cases.list = {}
	atlas_page.res[.Cases].loaded = false
	if atlas_cases.details_case_id != "" {
		atlas_load_clear(&atlas_page.res[.Problems].load, abandon = true)
		atlas_page.problems = {}
		if atlas_page.prob_occ_id != "" {
			atlas_load_clear(&atlas_page.res[.Problem_Occurrences].load, abandon = true)
			atlas_page.prob_occ_items = nil
			atlas_page.prob_occ_total = 0
		}
	}
}

atlas_cases_apply :: proc(r: core.Result) {
	atlas_cases_replace(r, automatic = false)
}

@(private = "file")
atlas_cases_replace :: proc(r: core.Result, automatic: bool) {
	// A draft reply can arrive either side of this read. Compare both IDs against
	// the last good list, before a successful decode destroys its arena.
	previous := atlas_cases.invalidated ? atlas_cases.previous_cases : atlas_cases.list.cases
	open_id := atlas_cases_drawer_case()
	old_ts, had := atlas_case_timestamp(previous, open_id)
	issue_ts, had_issue := atlas_case_timestamp(previous, atlas_cases.issue_req)
	wire: core.Atlas_Wire_Cases_List
	if automatic {
		// Validate before destroying the live list, its drafts or selection.
		next: virtual.Arena
		_ = virtual.arena_init_growing(&next)
		ok, _ := core.atlas_wire_decode(r.data, &wire, virtual.arena_allocator(&next))
		if ok && wire.observed_tick_ns > 0 && wire.observed_tick_ns <= atlas_cases.observed_through {
			virtual.arena_destroy(&next)
			return
		}
		if !ok || wire.count != len(wire.cases) || wire.total != wire.count || wire.count > core.ATLAS_CASES_MAX_CASES ||
		   wire.step_s <= 0 || !core.atlas_case_observation_current(wire.observed_at, wire.observed_tick_ns) {
			virtual.arena_destroy(&next)
			atlas_cases.list.observed_tick_ns = 0
			return
		}
		atlas_res_install(&atlas_page.res[.Cases], next)
	} else {
		if ok, _ := atlas_res_decode(.Cases, r, &wire, "cases"); !ok do return
		if !atlas_cases.asked_evidence || client.lost || wire.observed_tick_ns < atlas_cases.observed_through ||
		   !core.atlas_case_observation_current(wire.observed_at, wire.observed_tick_ns) {
			wire.observed_tick_ns = 0
		}
	}
	atlas_cases.previous_cases = nil
	atlas_cases.observed_through = max(atlas_cases.observed_through, wire.observed_tick_ns)
	atlas_cases_disarm_admission()
	atlas_cases.list = wire
	atlas_cases.revision += 1
	if atlas_page.inbox_selected_case != "" && atlas_inbox_case_index(atlas_page.inbox_selected_case, atlas_page.inbox_selected_id) < 0 {
		atlas_inbox_disarm()
	}
	if atlas_cases.issue_req != "" {
		now_ts, has := atlas_case_timestamp(wire.cases, atlas_cases.issue_req)
		if !has || (had_issue && now_ts != issue_ts) do atlas_load_str_set(&atlas_cases.issue_req, "")
	}
	if atlas_cases.invalidated {
		atlas_cases.invalidated = false
		if atlas_cases_details_detector() != "" {
			atlas_res_refresh(.Problems, force = true)
			if atlas_page.prob_occ_id != "" do atlas_problem_occ_fetch(atlas_page.prob_occ_id)
		}
	}
	// A Case that left the list or changed closes its preview or draft (its text may be
	// stale); an unchanged one keeps it, with any note. Not while Open runs: its reply decides.
	if open_id == "" || atlas_fix_opening(open_id) do return
	now_ts, has := atlas_case_timestamp(wire.cases, open_id)
	if !has || (had && now_ts != old_ts) do atlas_drawer_clear()
}

atlas_cases_cleanup :: proc() {
	atlas_cases_watch_stop()
	heap := runtime.heap_allocator()
	for &e in atlas_cases.invs {
		client_async_drop(&e.async, abandon = false)
		delete(e.case_id, heap)
		delete(e.err, heap)
	}
	delete(atlas_cases.invs)
	if atlas_cases.inv_arena_init do virtual.arena_destroy(&atlas_cases.inv_arena)
	sync.lock(&atlas_cases.finished_mu)
	for f in atlas_cases.finished do core.result_free(f.result)
	delete(atlas_cases.finished)
	sync.unlock(&atlas_cases.finished_mu)
	atlas_case_inbox_clear()
	delete(atlas_cases.details_case_id, heap)
	delete(atlas_cases.issue_req, heap)
	delete(atlas_cases.kbd.items)
	atlas_fix_reset()
	atlas_findings_merge_preview_clear()
	atlas_fix_prep_cleanup()
	delete(atlas_cases.findings.note.buf)
	atlas_cases = {}
}

// ---- a detector Case's Problem details ----

// detector=<d>;key=<group key>: a tool_problem / swarm_health Case's counter (atlas_cases.odin).
atlas_case_detector_key :: proc(c: core.Atlas_Wire_Case) -> (det, key: string, ok: bool) {
	if c.source_kind != "tool_problem" && c.source_kind != "swarm_health" do return "", "", false
	q := c.counter_query
	if !strings.has_prefix(q, "detector=") do return "", "", false
	semi := strings.index(q, ";key=")
	if semi < 0 do return "", "", false
	det, key = q[len("detector="):semi], q[semi + len(";key="):]
	return det, key, det != "" && key != ""
}

// The hash part of the problem id atlas_problems gives (detector, group key): prob_<tag>_<the first
// 12 hex digits of SHA-256(detector, 0, group key)> (core atlas_problem_id). The rows carry no key.
atlas_case_problem_hex :: proc(det, key: string) -> string {
	ctx: sha2.Context_256
	sha2.init_256(&ctx)
	zero := [1]u8{0}
	sha2.update(&ctx, transmute([]u8)det)
	sha2.update(&ctx, zero[:])
	sha2.update(&ctx, transmute([]u8)key)
	d: [32]u8
	sha2.final(&ctx, d[:])
	return fmt.tprintf("%02x%02x%02x%02x%02x%02x", d[0], d[1], d[2], d[3], d[4], d[5])
}

@(private = "file")
atlas_cases_details_case :: proc() -> (^core.Atlas_Wire_Case, int) {
	if atlas_cases.details_case_id == "" do return nil, -1
	for &c, i in atlas_cases.list.cases do if c.case_id == atlas_cases.details_case_id do return &c, i
	return nil, -1
}

// The detector of the Case whose Problem details are open ("" = none): atlas_problems_make_cmd's.
atlas_cases_details_detector :: proc() -> string {
	c, _ := atlas_cases_details_case()
	if c == nil do return ""
	det, _, _ := atlas_case_detector_key(c^)
	return det
}

// The open Problem details' atlas_problems row for Case idx (nil: not open, or none matches).
atlas_cases_details_problem :: proc(idx: int) -> ^core.Atlas_Wire_Problem {
	c, ci := atlas_cases_details_case()
	if c == nil || ci != idx do return nil
	det, key, ok := atlas_case_detector_key(c^)
	if !ok do return nil
	suffix := fmt.tprintf("_%s", atlas_case_problem_hex(det, key))
	for &p in atlas_page.problems.problems do if p.detector == det && strings.has_suffix(p.id, suffix) do return &p
	return nil
}

@(private = "file")
atlas_cases_details_toggle :: proc(idx: int) {
	c := atlas_case_at(idx)
	if c == nil do return
	if _, _, ok := atlas_case_detector_key(c^); !ok do return
	atlas_prob_occ_close()
	if atlas_cases.details_case_id == c.case_id {
		atlas_load_str_set(&atlas_cases.details_case_id, "")
		return
	}
	atlas_load_str_set(&atlas_cases.details_case_id, c.case_id)
	atlas_res_refresh(.Problems, force = true)
}

// ---- Investigate ----

atlas_case_inv_index :: proc(case_id: string) -> int {
	for e, i in atlas_cases.invs do if e.case_id == case_id do return i
	return -1
}

// msg: the whole line the card shows.
@(private = "file")
atlas_case_inv_fail :: proc(i: int, msg: string) {
	e := &atlas_cases.invs[i]
	client_async_drop(&e.async, abandon = false)
	e.phase = .Failed
	atlas_load_str_set(&e.err, msg)
	app.redraw = true
}

@(private = "file")
atlas_case_fix_available :: proc(c: core.Atlas_Wire_Case) -> bool {
	list, watch := &atlas_cases.list, &atlas_cases.watch
	return c.observed_opportunities >= c.observed_hits && c.observed_hits > 0 && c.observed_days > 0 && list.step_s > 0 &&
	       c.status == "observed" && c.source_kind == "tool_problem" && c.target_kind == "recurring_failure" &&
	       c.linked_proposal_id == "" && atlas_case_section(c) == .Main && !atlas_cases.invalidated &&
	       watch.id > 0 && watch.link == rawptr(client.sock) && atlas_cases_watch_visible() && core.atlas_learning_active() &&
	       core.atlas_case_observation_current(list.observed_at, list.observed_tick_ns)
}

@(private = "file")
atlas_case_fix_current :: proc(e: ^Atlas_Case_Inv) -> bool {
	if e.fix_capture == 0 do return true
	if e.fix_watch != atlas_cases.watch.id || e.fix_revision != atlas_cases.revision || e.fix_capture != atlas_cases.list.observed_tick_ns do return false
	for c in atlas_cases.list.cases do if c.case_id == e.case_id do return atlas_case_fix_available(c)
	return false
}

@(private = "file")
atlas_case_can_admit :: proc(e: ^Atlas_Case_Inv) -> bool {
	f := &e.result.finding
	return e.fix_capture != 0 && e.phase == .Done && e.result.admit_token != 0 && e.admitted_finding_id == "" &&
	       f.verdict == "real_problem" && f.fix.kind == "fix_brief" && f.fix.content != "" && atlas_case_fix_current(e) &&
	       !atlas_cases_mutating() && !atlas_page.res[.Cases].load.async.active && !atlas_op_in_flight(.Finding_Decide)
}

@(private = "file")
atlas_case_investigate :: proc(idx: int, scoped := false) {
	c := atlas_case_at(idx)
	if c == nil || !atlas_case_can_investigate(c^) || atlas_case_investigating(c^) do return
	if scoped && (!atlas_case_fix_available(c^) || atlas_cases_mutating() || atlas_page.res[.Cases].load.async.active) do return
	heap := runtime.heap_allocator()
	cid := strings.clone(c.case_id, context.temp_allocator)
	i := atlas_case_inv_index(cid)
	if i < 0 {
		if atlas_cases.invs == nil do atlas_cases.invs = make([dynamic]Atlas_Case_Inv, 0, 4, heap)
		append(&atlas_cases.invs, Atlas_Case_Inv{case_id = strings.clone(cid, heap)})
		i = len(atlas_cases.invs) - 1
	}
	e := &atlas_cases.invs[i]
	if e.async.active do return
	e.admitted_finding_id = ""
	atlas_load_str_set(&e.err, "")
	e.phase, e.request_id, e.position, e.result = .Sending, 0, 0, {}
	cmd := core.Atlas_Investigate{case_id = cid}
	e.fix_capture, e.fix_watch, e.fix_revision = 0, 0, 0
	if scoped {
		e.fix_capture, e.fix_watch, e.fix_revision = atlas_cases.list.observed_tick_ns, atlas_cases.watch.id, atlas_cases.revision
	}
	if client_separate() {
		if !scoped do atlas_cases_watch_discard()
		_, _, err := client_async_start(&e.async, cmd, case_watch = e.fix_watch, fix_capture = e.fix_capture)
		if err != "" do atlas_case_inv_fail(i, fmt.tprintf("Investigation failed: %s", err))
		return
	}
	r, rid := ui_send_user_cmd(cmd, PANEL_ACTION_WAIT)
	atlas_case_inv_first(i, r, rid)
}

// atlas_investigate's first reply: queued (pending), refused, or (no request id) the finding itself.
@(private = "file")
atlas_case_inv_first :: proc(i: int, r: core.Result, rid: u64) {
	e := &atlas_cases.invs[i]
	if !r.ok {
		atlas_case_inv_fail(i, fmt.tprintf("Investigation failed: %s", r.error != "" ? r.error : "could not start it"))
		return
	}
	if !r.pending {
		if e.fix_capture != 0 {
			atlas_case_inv_fail(i, "No scoped run was confirmed. Refresh Cases and try again.")
			return
		}
		atlas_case_inv_done(i, r)
		return
	}
	if e.fix_capture != 0 && (rid == 0 || !atlas_case_fix_current(e)) {
		atlas_case_inv_fail(i, "Observation changed. Refresh Cases and try again.")
		return
	}
	if rid == 0 { // queued, but no request id: no finished event can ever match it
		atlas_case_inv_fail(i, ATLAS_CASE_INV_UNTRACKED)
		atlas_res_refresh(.Cases)
		return
	}
	q: core.Atlas_Wire_Investigate_Queued
	_ = atlas_decode_temp(r.data, &q)
	e.phase, e.request_id, e.position = .Queued, rid, q.position
	e.link = client_separate() ? rawptr(client.sock) : nil
	if e.fix_capture == 0 do atlas_res_refresh(.Cases) // only ordinary Investigate writes the Case
	app.redraw = true
}

@(private = "file")
atlas_case_inv_done :: proc(i: int, r: core.Result) {
	e := &atlas_cases.invs[i]
	if !r.ok || r.data == "" {
		atlas_case_inv_fail(i, fmt.tprintf("Investigation failed: %s", r.error != "" ? r.error : "it did not finish"))
		if e.fix_capture == 0 do atlas_res_refresh(.Cases)
		return
	}
	if !atlas_cases.inv_arena_init {
		_ = virtual.arena_init_growing(&atlas_cases.inv_arena)
		atlas_cases.inv_arena_init = true
	}
	w: core.Atlas_Wire_Investigation
	if ok, _ := core.atlas_wire_decode(r.data, &w, virtual.arena_allocator(&atlas_cases.inv_arena)); !ok {
		atlas_case_inv_fail(i, "Investigation failed: could not read the finding")
		return
	}
	if (w.routing.outcome == "unverified") != (e.fix_capture != 0) ||
	   (e.fix_capture != 0 && (!atlas_case_fix_current(e) || w.case_id != e.case_id || w.routing.proposal_id != "" || w.finding_md_path != "" || w.finding_json_path != "")) {
		atlas_case_inv_fail(i, "Observation changed. Refresh Cases and try again.")
		return
	}
	e.phase, e.result = .Done, w
	if e.fix_capture != 0 {
		toast_show("Fix investigation returned an unverified finding. Nothing was applied.")
		app.redraw = true
		return
	}
	toast_show(fmt.tprintf("Investigation finished: %s", atlas_case_verdict_label(w.finding.verdict)))
	atlas_res_refresh(.Cases)
	atlas_overview_refresh()
	app.redraw = true
}

// The window's finished events (main.odin's test_event): kept for atlas_cases_tick. Any thread.
atlas_cases_on_event :: proc(ev: core.Event) {
	f, ok := ev.(core.Finished_Event)
	if !ok || f.request_id == 0 do return
	sync.lock(&atlas_cases.finished_mu)
	defer sync.unlock(&atlas_cases.finished_mu)
	if len(atlas_cases.finished) >= ATLAS_CASES_EARLY_MAX {
		core.result_free(atlas_cases.finished[0].result)
		ordered_remove(&atlas_cases.finished, 0)
	}
	if atlas_cases.finished == nil do atlas_cases.finished = make([dynamic]core.Finished_Event, 0, 4, runtime.heap_allocator())
	append(&atlas_cases.finished, core.Finished_Event{request_id = f.request_id, result = core.result_clone(f.result, runtime.heap_allocator())})
	app.redraw = true
}

// Per frame (atlas_page_tick): first replies over a separate core, and finished investigations.
atlas_cases_tick :: proc() -> bool {
	changed := false
	// A failed Cases read (including timeout) invalidates this selection, not the rest of Inbox.
	if atlas_page.inbox_selected_case != "" && atlas_page.res[.Cases].load.err != "" {
		atlas_inbox_disarm()
		changed = true
	}
	if atlas_cases.inbox_focus.active {
		status, r := client_async_poll(&atlas_cases.inbox_focus, ATLAS_ACTION_TIMEOUT)
		if status != .Pending {
			if status != .Done || !r.ok || r.pending {
				atlas_case_inbox_clear()
				toast_show("Could not open Inbox. Try again.", err = true)
			}
			changed = true
		}
	}
	list := &atlas_cases.list
	if list.observed_tick_ns != 0 && (client.lost || !core.atlas_case_observation_current(list.observed_at, list.observed_tick_ns)) {
		list.observed_tick_ns = 0
		changed = true
	}
	sending := false
	for i := 0; i < len(atlas_cases.invs); i += 1 {
		e := &atlas_cases.invs[i]
		if e.phase != .Sending || !e.async.active do continue
		rid := client.pending[e.async.req_id] or_else 0 // client_async_poll takes it with the result
		status, r := client_async_poll(&e.async, ATLAS_ACTION_TIMEOUT)
		if e.fix_capture == 0 do atlas_cases_action_result(status, r)
		#partial switch status {
		case .Pending:
			sending = true
		case .Done:
			atlas_case_inv_first(i, r, rid)
			changed = true
		case .Lost:
			atlas_case_inv_fail(i, fmt.tprintf("Investigation failed: %s", LOST_NOTE))
			changed = true
		case .Timed_Out:
			atlas_case_inv_fail(i, "Investigation failed: timed out waiting for Deckhand's background core")
			changed = true
		}
	}
	// A queued run's finished event comes only over the link it was queued on: once that link
	// ended (a lost connection, a core restart), nothing will ever finish it here.
	for i := 0; i < len(atlas_cases.invs); i += 1 {
		e := &atlas_cases.invs[i]
		// The observation gates the offer, not the outcome of a submitted save.
		if e.fix_capture != 0 && e.phase == .Done && e.async.active {
			status, r := client_async_poll(&e.async, ATLAS_ACTION_TIMEOUT)
			if status == .Pending do continue
			saved: struct {case_id, finding_id: string}
			if status == .Done && r.ok && !r.pending && atlas_decode_temp(r.data, &saved) && saved.case_id == e.case_id && core.loop_id_ok(saved.finding_id) {
				e.admitted_finding_id = strings.clone(saved.finding_id, virtual.arena_allocator(&atlas_cases.inv_arena))
				atlas_res_refresh(.Findings)
			} else {
				atlas_load_str_set(&e.err, r.error != "" ? r.error : "Save not confirmed. Refresh Findings to check.")
			}
			changed = true
		}
		if e.fix_capture != 0 && (e.phase == .Queued || e.phase == .Done) && !atlas_case_fix_current(e) {
			e.result = {} // never attach stale evidence to the new observation
			if e.admitted_finding_id != "" || e.err != "" do continue
			atlas_case_inv_fail(i, "Observation changed. Refresh Cases and try again.")
			changed = true
			continue
		}
		if e.phase != .Queued || e.link == nil do continue
		if rawptr(client.sock) == e.link && !client.lost do continue
		atlas_case_inv_fail(i, ATLAS_CASE_INV_LINK_LOST)
		atlas_res_refresh(.Cases)
		changed = true
	}
	if atlas_fix_tick() do changed = true
	if atlas_page.fix_prep.async.active do sending = true
	// matched under the lock, applied after it (applying may run commands whose events come back here)
	ready := make([dynamic]core.Finished_Event, 0, 2, context.temp_allocator)
	sync.lock(&atlas_cases.finished_mu)
	for j := 0; j < len(atlas_cases.finished); {
		f := atlas_cases.finished[j]
		matched := false
		for e in atlas_cases.invs do if e.phase == .Queued && e.request_id == f.request_id do matched = true
		if atlas_page.fix_prep.active && atlas_page.fix_prep.req_id != 0 && atlas_page.fix_prep.req_id == f.request_id do matched = true
		if matched do append(&ready, core.Finished_Event{request_id = f.request_id, result = core.result_clone(f.result, context.temp_allocator)})
		if matched || !sending { // nobody waits for its request id any more
			core.result_free(f.result)
			ordered_remove(&atlas_cases.finished, j)
			continue
		}
		j += 1
	}
	sync.unlock(&atlas_cases.finished_mu)
	for f in ready {
		if atlas_page.fix_prep.active && atlas_page.fix_prep.req_id != 0 && atlas_page.fix_prep.req_id == f.request_id {
			atlas_fix_prep_finish(f.result)
			changed = true
			continue
		}
		for e, i in atlas_cases.invs do if e.phase == .Queued && e.request_id == f.request_id {
			atlas_case_inv_done(i, f.result)
			changed = true
			break
		}
	}
	return changed
}

// ---- Mute, Unmute, Draft Issue ----

atlas_cases_op_spec :: proc(kind: Atlas_Op_Kind) -> Atlas_Op_Spec {
	#partial switch kind {
	case .Finding_Fix:
		return {row = .Finding, fail_msg = "Could not start fix", invalidates = {.Findings}, refresh_on_err = true, hold_until_refresh = true, awaits_pending = true, on_done = atlas_finding_fix_done}
	case .Finding_Revert:
		return {row = .Finding, fail_msg = "Could not start revert", invalidates = {.Findings}, refresh_on_err = true, hold_until_refresh = true, awaits_pending = true, on_done = atlas_finding_fix_done}
	case .Finding_Stop:
		return {row = .Finding, fail_msg = "Could not stop fix", invalidates = {.Findings}, refresh_on_err = true, hold_until_refresh = true, awaits_pending = true, on_done = atlas_finding_fix_done}
	case .Finding_Merge_Preview:
		return {row = .Finding, fail_msg = "Could not preview merge", refresh_on_err = true, invalidates = {}, awaits_pending = true, on_done = atlas_finding_merge_preview_done, on_fail = atlas_finding_merge_preview_fail}
	case .Finding_Merge_Confirm:
		return {row = .Finding, fail_msg = "Could not confirm merge", invalidates = {.Findings}, refresh_on_err = true, hold_until_refresh = true, awaits_pending = true, on_done = atlas_finding_merge_confirm_done, on_fail = atlas_finding_merge_confirm_fail}
	case .Case_Mute:
		// held until the list shows it muted: a second click meanwhile sends nothing
		return {fail_msg = "Could not mute this Case", invalidates = {.Cases}, hold_until_refresh = true, on_done = atlas_case_mute_done}
	case .Case_Unmute:
		return {fail_msg = "Could not unmute this Case", ok_msg = "Unmuted: the Case is back in the list", invalidates = {.Cases}, hold_until_refresh = true}
	case .Case_Issue_Draft:
		return {fail_msg = "Could not draft the issue", on_done = atlas_case_issue_done}
	case .Fix_Session_Preview, .Fix_Session_Open:
		return atlas_fix_op_spec(kind)
	}
	return {}
}

@(private = "file")
atlas_case_mute_done :: proc(_: Atlas_Op_Kind, r: core.Result, _, _, _: string, _: u64, _: bool) -> bool {
	w: core.Atlas_Wire_Case_Mute
	_ = atlas_decode_temp(r.data, &w)
	until := atlas_case_date(w.expires_ts)
	toast_show(until != "" ? fmt.tprintf("Muted until %s. It's under Muted if you change your mind.", until) : "Muted for 30 days. It's under Muted if you change your mind.")
	return true
}

@(private = "file")
atlas_case_issue_done :: proc(_: Atlas_Op_Kind, r: core.Result, key, _, _: string, _: u64, _: bool) -> bool {
	w: core.Atlas_Wire_Case_Issue_Draft
	if !atlas_decode_temp(r.data, &w) {
		toast_show("Could not read the issue draft", err = true)
		return true
	}
	// Only the latest request's reply (A then B: A's late reply opens nothing), and only into an
	// empty drawer or this Case's own draft: anything opened meanwhile (another Case's preview or
	// draft, another view's form) stays.
	if key != atlas_cases.issue_req do return true
	atlas_load_str_set(&atlas_cases.issue_req, "")
	#partial switch d in atlas_page.drawer {
	case nil:
	case Atlas_Drawer_Case_Issue:
		if d.case_id != key do return true
	case:
		return true
	}
	heap := runtime.heap_allocator()
	atlas_drawer_set(Atlas_Drawer_Case_Issue{case_id = strings.clone(key, heap), title = strings.clone(w.title, heap), body = strings.clone(w.body, heap)})
	app.redraw = true
	return true
}

// No drawer, or one of the Cases' own (a late reply never replaces another tab's).
atlas_cases_drawer_mine :: proc() -> bool {
	#partial switch _ in atlas_page.drawer {
	case nil, Atlas_Drawer_Case_Issue, Atlas_Drawer_Fix_Session: return true
	}
	return false
}

@(private = "file")
atlas_cases_drawer_case :: proc() -> string {
	#partial switch d in atlas_page.drawer {
	case Atlas_Drawer_Case_Issue:  return d.case_id
	case Atlas_Drawer_Fix_Session: return d.case_id
	}
	return ""
}

atlas_case_inbox_blocked :: proc() -> bool {
	slot := &atlas_page.res[.Cases]
	return client.lost || !slot.loaded || slot.load.err != "" || slot.load.async.active || atlas_inbox_undo_pending()
}

atlas_case_inbox_clear :: proc(revealed := false) {
	if atlas_cases.inbox_case == "" do return
	client_async_drop(&atlas_cases.inbox_focus)
	if !revealed do atlas_inbox_disarm()
	atlas_load_str_set(&atlas_cases.inbox_case, "")
	atlas_load_str_set(&atlas_cases.inbox_proposal, "")
}

// Only select in the active Inbox. A reply never focuses a tab. Retain both IDs through layout.
atlas_case_inbox_poll :: proc() {
	if atlas_cases.inbox_case == "" do return
	av, ok := atlas_active_view()
	if !ok || client.lost || atlas_inbox_undo_pending() {
		atlas_case_inbox_clear()
		return
	}
	if av == .Insights && atlas_cases.inbox_focus.active do return // the initiating pane, before focus arrives
	if av != .Inbox {
		atlas_case_inbox_clear()
		return
	}
	cs, ps := &atlas_page.res[.Cases], &atlas_page.res[.Proposals]
	if atlas_cases.inbox_focus.active || cs.load.async.active || ps.load.async.active do return
	if !cs.loaded || !ps.loaded || cs.load.err != "" || ps.load.err != "" {
		atlas_case_inbox_clear()
		toast_show("Could not check the proposal. Refresh Cases and try again.", err = true)
		return
	}
	if idx := atlas_inbox_case_index(atlas_cases.inbox_case, atlas_cases.inbox_proposal); idx >= 0 {
		atlas_page.inbox_revision += 1 // reject clicks from the pending layout
		atlas_inbox_set_selected(idx)
		atlas_inbox_set_expanded(idx)
		atlas_load_str_set(&atlas_page.inbox_selected_case, atlas_cases.inbox_case)
		return
	}
	atlas_case_inbox_clear()
	toast_show("This proposal is no longer available for this Case. Refresh Cases to check again.", err = true)
}

// ---- keyboard ----

atlas_cases_kbd_begin :: proc() {
	clear(&atlas_cases.kbd.items)
}

@(private = "file")
atlas_cases_in_drawer :: proc(h: Hit_Atlas) -> bool {
	#partial switch h.what {
	case .Case_Issue_Copy, .Case_Drawer_Close, .Case_Fix_Project_Pick, .Case_Fix_Isolate_Toggle, .Case_Fix_Open: return true
	}
	return false
}

// What a button acts on, for the focus to follow (0: its hit is the whole of it).
@(private = "file")
atlas_cases_kbd_key :: proc(hit: Hit_Atlas) -> u64 {
	#partial switch hit.what {
	case .Case_Inbox:
		if c := atlas_case_at(hit.idx); c != nil {
			return hash.fnv64a(transmute([]u8)fmt.tprintf("%s\x00%s", c.case_id, c.linked_proposal_id)) | 1
		}
	case .Case_Admit:
		if c := atlas_case_at(hit.idx); c != nil {
			return hash.fnv64a(transmute([]u8)fmt.tprintf("%s\x00%d\x00%d", c.case_id, atlas_cases.revision, hit.sub)) | 1
		}
	case .Case_Investigate_Fix:
		if c := atlas_case_at(hit.idx); c != nil {
			return hash.fnv64a(transmute([]u8)fmt.tprintf("%s\x00%d", c.case_id, atlas_cases.revision)) | 1
		}
	case .Case_Investigate, .Case_Mute, .Case_Unmute, .Case_Issue_Draft, .Case_Fix_Preview, .Case_Details_Toggle, .Prob_Open_Finding, .Prob_Occ_Toggle:
		if c := atlas_case_at(hit.idx); c != nil do return hash.fnv64a(transmute([]u8)c.case_id) | 1
	case .Evidence_Open:
		if hit.idx >= 0 && hit.idx < len(atlas_ev.chips) {
			ch := atlas_ev.chips[hit.idx]
			return hash.fnv64a(transmute([]u8)fmt.tprintf("%s\x00%s", ch.owner, ch.ref)) | 1
		}
	}
	return 0
}

@(private = "file")
atlas_cases_kbd_focused :: proc(it: Atlas_Cases_Kbd_Item) -> bool {
	k := &atlas_cases.kbd
	if !k.has || it.hit.what != k.focus.what || it.key != k.focus_key do return false
	return it.key != 0 || it.hit == k.focus
}

// Registers a button in the Tab order (inside an open Case drawer, only that drawer's): focused?
@(private = "file")
atlas_cases_kbd_add :: proc(hit: Hit_Atlas, id: clay.ElementId) -> bool {
	k := &atlas_cases.kbd
	if !atlas_cases.invalidated && atlas_cases_drawer_case() != "" && !atlas_cases_in_drawer(hit) do return false
	if k.items == nil do k.items = make([dynamic]Atlas_Cases_Kbd_Item, 0, 32, runtime.heap_allocator())
	it := Atlas_Cases_Kbd_Item{hit, id, atlas_cases_kbd_key(hit)}
	append(&k.items, it)
	return atlas_cases_kbd_focused(it)
}

// The focus ring around a button drawn elsewhere (an evidence chip, the panel's buttons): floated
// over it at its last laid-out size.
@(private = "file")
atlas_cases_kbd_ring :: proc(id: clay.ElementId) {
	d := clay.GetElementData(id)
	if !d.found do return
	o := px(2)
	if clay.UI()({
		layout = {sizing = {clay.SizingFixed(d.boundingBox.width + 2 * o), clay.SizingFixed(d.boundingBox.height + 2 * o)}},
		floating = {attachTo = .ElementWithId, parentId = id.id, offset = {-o, -o}, pointerCaptureMode = .Passthrough, clipTo = .AttachedParent}, // scrolled: never over the tab bar or banner
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD) + o),
		border = {color = cc(theme().accent), width = clay.BorderOutside(pu(2))},
	}) {}
}

// A Cases button: Tab reaches it (inside an open Case drawer, only that drawer's); a focus ring
// when focused.
atlas_cases_btn :: proc(id: clay.ElementId, label: string, hit: Hit_Atlas, active := false, warn := false, disabled := false) {
	th := theme()
	focused := !disabled && atlas_cases_kbd_add(hit, id)
	if clay.UI()({
		layout = {sizing = {clay.SizingFit(), clay.SizingFit()}},
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = focused ? {color = cc(th.accent), width = clay.BorderOutside(pu(2))} : {},
	}) {
		atlas_pill_btn(id, label, hit, active = active, warn = warn, disabled = disabled)
	}
}

// Insights' keys (atlas_page_event, no field focused): Tab / Shift+Tab move the focus over the
// buttons the last layout drew; Enter / Space press the focused one, never one no longer shown.
atlas_cases_key :: proc(e: ^sapp.Event) -> bool {
	if (e.modifiers & (sapp.MODIFIER_SUPER | sapp.MODIFIER_CTRL | sapp.MODIFIER_ALT)) != 0 do return false
	k := &atlas_cases.kbd
	#partial switch e.key_code {
	case .TAB:
		n := len(k.items)
		if n == 0 {
			k.has = false
			return true
		}
		back := (e.modifiers & sapp.MODIFIER_SHIFT) != 0
		cur := -1
		for it, i in k.items do if atlas_cases_kbd_focused(it) {
			cur = i
			break
		}
		next := cur < 0 ? (back ? n - 1 : 0) : (back ? (cur - 1 + n) % n : (cur + 1) % n)
		k.focus, k.focus_key, k.has = k.items[next].hit, k.items[next].key, true
		scroll_keep_visible(atlas_scroll_id(.Insights), k.items[next].id, px(SP_4))
		app.redraw = true
		return true
	case .ENTER, .KP_ENTER, .SPACE:
		if !k.has do return false
		if e.key_repeat do return true
		for it in k.items do if atlas_cases_kbd_focused(it) {
			if atlas_cases_kbd_key(it.hit) != it.key do break // the list changed since the layout: press nothing
			k.focus = it.hit
			atlas_page_click(it.hit) // its own row now, wherever a reload moved it
			return true
		}
		k.has = false // what it was on is not shown any more: nothing is pressed
		app.redraw = true
		return true
	}
	return false
}

// ---- layout ----

// Text whose line breaks matter (the Fix Session text, an issue body): each line wrapped to w,
// none cut.
atlas_wrap_block :: proc(text: string, w: f32, col: core.Rgba, font: u16 = FONT_UI_SMALL) {
	b := strings.builder_make(context.temp_allocator)
	for line, i in strings.split_lines(text, context.temp_allocator) {
		if i > 0 do strings.write_byte(&b, '\n')
		wrapped, _ := wrap_clip(line, max(px(40), w), 10_000, font)
		strings.write_string(&b, wrapped)
	}
	clay.TextDynamic(strings.to_string(b), txt_wrap(col, font))
}

// Evidence refs (sess_<id>#turn) as chips; a click opens the cited turns in the panel under them
// (ui_atlas_evidence.odin, shared with the Inbox cards). owner keeps a Case's own refs and its
// finding's verified refs apart, so the panel opens under the chips that were clicked.
// Tab reaches the chips, then (when it is open under them) the panel's Close and Show more.
atlas_case_ref_chips :: proc(refs: []string, owner: string, w: f32, id_name: string, id_base: u32, label := "Evidence:") {
	if len(refs) == 0 do return
	first := len(atlas_ev.chips)
	atlas_evidence_chips(owner, refs, w, id_name, id_base, label)
	for j in first ..< len(atlas_ev.chips) { // drawn in order: chip i's id is id_base * MAX + i
		id := clay.ID(id_name, id_base * ATLAS_EVIDENCE_CHIPS_MAX + u32(j - first))
		if atlas_cases_kbd_add({what = .Evidence_Open, idx = j}, id) do atlas_cases_kbd_ring(id)
	}
	atlas_evidence_panel(owner, w)
	if atlas_ev.owner != owner do return
	if close_id := clay.ID("atlas_ev_close"); atlas_cases_kbd_add({what = .Evidence_Close}, close_id) do atlas_cases_kbd_ring(close_id)
	if atlas_ev.body != "" && atlas_ev.next_turn > 0 && !atlas_ev.loading { // Show more is drawn
		if more_id := clay.ID("atlas_ev_more"); atlas_cases_kbd_add({what = .Evidence_More}, more_id) do atlas_cases_kbd_ring(more_id)
	}
}

Atlas_Case_Action :: struct {
	id:       clay.ElementId,
	label:    string,
	hit:      Hit_Atlas,
	active:   bool,
	warn:     bool,
	disabled: bool,
	note:     string, // a plain note in place of a button ("Unverified source")
}

// A row of buttons, right-aligned when they fit on one line, else flowed left.
atlas_cases_actions :: proc(acts: []Atlas_Case_Action, w: f32) {
	if len(acts) == 0 do return
	th := theme()
	ws := make([dynamic]f32, 0, len(acts), context.temp_allocator)
	for a in acts do append(&ws, a.note != "" ? text_w(a.note, FONT_UI_SMALL) : atlas_pill_w(a.label))
	rows := ui_flow_rows(ws[:], w, px(SP_1))
	for r in rows {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			if len(rows) == 1 do spacer()
			for i in r[0] ..< r[1] {
				a := acts[i]
				if a.note != "" {
					clay.TextDynamic(clip(a.note, w, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
				} else {
					atlas_cases_btn(a.id, a.label, a.hit, active = a.active, warn = a.warn, disabled = a.disabled)
				}
			}
		}
	}
}

atlas_cases_section :: proc(w: f32) {
	th := theme()
	slot := &atlas_page.res[.Cases]
	n: [Atlas_Case_Section]int
	for c in atlas_cases.list.cases do n[atlas_case_section(c)] += 1

	if clay.UI(clay.ID("atlas_cases_head"))({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		clay.Text("Cases", txt_single(th.text, WEIGHT_BOLD))
		if n[.Main] > 0 do ui_badge(fmt.tprintf("%d", n[.Main]), th.waiting)
		if slot.loaded && atlas_load_show_header(slot.load) do clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
		spacer()
		atlas_cases_btn(clay.ID("atlas_prob_refresh"), "Refresh", {what = .Prob_Refresh})
	}
	atlas_wrap_text("Problems Deckhand keeps seeing, most serious first. Nothing changes until you approve it.", w, th.text_muted, 3)
	if client_separate() && !client.lost && core.atlas_case_fallback_active() {
		atlas_wrap_text("Counts hidden until the chosen account is confirmed. Run ⌘K → Refresh settings files, then refresh Cases after the next detector pass.", w, th.text_muted, 5)
	}
	atlas_findings_section(w)
	atlas_res_err(.Cases, "cases", w)
	if n[.Main] == 0 {
		if !slot.loaded && slot.load.async.active {
			clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
		} else if slot.loaded {
			atlas_wrap_text("Nothing open. Deckhand opens a Case when a problem keeps coming back.", w, th.text_muted, 2)
		}
	}
	for c, i in atlas_cases.list.cases do if atlas_case_section(c) == .Main do atlas_case_row(i, w)

	if n[.Muted] > 0 {
		lbl := fmt.tprintf("Muted (%d) %s", n[.Muted], atlas_cases.show_muted ? "▾" : "▸")
		atlas_cases_btn(clay.ID("atlas_cases_muted"), lbl, {what = .Case_Muted_Toggle}, active = atlas_cases.show_muted)
		if atlas_cases.show_muted {
			atlas_wrap_text("A muted Case comes back when its mute ends, or sooner if it starts happening twice as often.", w, th.text_muted, 2)
			for c, i in atlas_cases.list.cases do if atlas_case_section(c) == .Muted do atlas_case_row(i, w)
		}
	}
	if n[.Closed] > 0 {
		lbl := fmt.tprintf("Closed (%d) %s", n[.Closed], atlas_cases.show_closed ? "▾" : "▸")
		atlas_cases_btn(clay.ID("atlas_cases_closed"), lbl, {what = .Case_Closed_Toggle}, active = atlas_cases.show_closed)
		if atlas_cases.show_closed {
			for c, i in atlas_cases.list.cases do if atlas_case_section(c) == .Closed do atlas_case_closed_row(i, w)
		}
	}
}

@(private = "file")
atlas_case_row :: proc(i: int, w: f32) {
	th := theme()
	c := &atlas_cases.list.cases[i]
	inner := max(px(80), w - px(2 * SP_3))
	sec := atlas_case_section(c^)
	drawer_here := atlas_cases_drawer_case() == c.case_id
	border := drawer_here ? th.accent : (c.severity_tier == 1 ? with_alpha(th.error, 0.55) : th.border)
	if clay.UI(clay.ID("atlas_case_card", u32(i)))(atlas_card_cfg(SP_3, SP_2, border_col = border)) {
		// tier · status · target … seen
		tier_s, tier_col := atlas_case_tier(c.severity_tier)
		src_s := atlas_case_source(c.source_kind)
		status_s, status_col := atlas_case_status(c^)
		target_s := c.target_name != "" ? (c.target_kind != "" ? fmt.tprintf("%s · %s", c.target_kind, c.target_name) : c.target_name) : c.target_kind
		seen_s := c.last_seen_ts > 0 ? fmt.tprintf("seen %s", atlas_rel_ts(c.last_seen_ts)) : ""
		tgt_w := target_s != "" ? min(text_w(target_s, FONT_UI_SMALL), inner * 0.6) : 0
		ws := [5]f32{ui_badge_w(tier_s, max_w = inner, bold = true), src_s != "" ? ui_badge_w(src_s) : 0, status_s != "" ? ui_badge_w(status_s) : 0, tgt_w, seen_s != "" ? text_w(seen_s, FONT_UI_SMALL) : 0}
		rows := ui_flow_rows(ws[:], inner, px(SP_2))
		for r in rows {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				for k in r[0] ..< r[1] {
					switch k {
					case 0: ui_badge(tier_s, tier_col, max_w = inner, bold = true)
					case 1: ui_badge(src_s, th.text_secondary)
					case 2: ui_badge(status_s, status_col)
					case 3: if target_s != "" do clay.TextDynamic(clip(target_s, tgt_w + 0.5, FONT_UI_SMALL), txt_single(th.text_secondary, FONT_UI_SMALL))
					case 4:
						if seen_s == "" do break
						if len(rows) == 1 || r[0] > 0 do spacer()
						clay.TextDynamic(seen_s, txt_single(th.text_muted, FONT_UI_SMALL))
					}
				}
			}
		}
		title := atlas_strip_fence(c.title)
		if title == "" do title = c.summary != "" ? c.summary : c.case_id
		atlas_wrap_text(title, inner, th.text, 3, WEIGHT_BOLD)
		if c.source_kind == "skill_friction" && c.applied_change_id > 0 {
			// A later brief can retain the prior real change. Don't date it with the new applied_ts.
			atlas_wrap_text(fmt.tprintf("Last recorded change: #%d", c.applied_change_id), inner, th.text_secondary, 2)
		}

		reach := fmt.tprintf("%s across %d session%s", atlas_case_minutes(c.friction_minutes), c.distinct_root_sessions, c.distinct_root_sessions == 1 ? "" : "s")
		if c.distinct_projects > 1 do reach = fmt.tprintf("%s (%d repos)", reach, c.distinct_projects)
		atlas_wrap_text(reach, inner, th.text_secondary, 2)
		if c.cause != "" do atlas_wrap_text(fmt.tprintf("Cause: %s", c.cause), inner, th.text_secondary, 3)
		atlas_case_ref_chips(c.evidence_refs, c.case_id, inner, "atlas_ev_case", u32(i))
		if c.counter_query != "" {
			// the core's Inbox forms (pending_proposals.odin), as the web's caseWatching
			watching := c.counter_query
			if c.baseline_uses > 0 {
				watching = fmt.tprintf("%s (baseline: %d in %d runs)", c.counter_query, c.baseline_hits, c.baseline_uses)
			} else if c.distinct_root_sessions > 0 {
				watching = fmt.tprintf("%s (baseline: %d session%s)", c.counter_query, c.distinct_root_sessions, c.distinct_root_sessions == 1 ? "" : "s")
			}
			atlas_wrap_text(fmt.tprintf("Watching: %s", watching), inner, th.text_muted, 2)
		}
		if c.last_finding_summary != "" {
			conf := c.last_confidence != "" ? fmt.tprintf(" (%s confidence)", c.last_confidence) : ""
			when_ := c.last_investigated_ts > 0 ? fmt.tprintf(", %s", atlas_rel_ts(c.last_investigated_ts)) : ""
			atlas_wrap_text(fmt.tprintf("Last finding%s%s: %s", conf, when_, c.last_finding_summary), inner, th.text_secondary, 3)
		}
		if c.mute_auto_lifted {
			why := c.mute_lift_reason != "" ? c.mute_lift_reason : "its rate doubled"
			atlas_wrap_text(fmt.tprintf("Unmuted by itself: %s", why), inner, th.waiting, 2)
		}
		if sec == .Muted {
			atlas_wrap_text(atlas_case_muted_for(c.mute_expires_ts), inner, th.text_muted, 1)
			if c.mute_reason != "" do atlas_wrap_text(fmt.tprintf("Reason: %s", c.mute_reason), inner, th.text_muted, 2)
			atlas_wrap_text("Lifts by itself if its rate doubles", inner, th.text_muted, 1)
		}
		atlas_case_inv_panel(i, c^, inner)
		list := &atlas_cases.list
		if client_separate() && !client.lost &&
		   core.atlas_case_observation_current(list.observed_at, list.observed_tick_ns) &&
		   list.step_s > 0 && c.observed_hits > 0 && c.observed_days > 0 && c.status == "observed" && sec == .Main && !atlas_cases_mutating() {
			basis := list.step_fallback ? fmt.tprintf("%.0f s/hit fallback (no timed sessions)", list.step_s) :
				fmt.tprintf("%.2f s/hit from session time ÷ tool calls", list.step_s)
			atlas_wrap_text(fmt.tprintf("Case evidence · %d indexed hits on %d days · 14 days through %s · all projects, default accounts at cutoff + pi",
				c.observed_hits, c.observed_days, atlas_fmt_local_ts(list.observed_at)), inner, th.text_secondary, 4)
			if atlas_case_fix_available(c^) {
				atlas_wrap_text(fmt.tprintf("%d observed hits / %d eligible calls of the affected tool, including successes and probes. Investigate for Fix uses this scope only.", c.observed_hits, c.observed_opportunities), inner, th.text_secondary, 4)
			}
			atlas_wrap_text(fmt.tprintf("Estimated step cost: %.1f s total · %s", list.step_s * f64(c.observed_hits), basis), inner, th.text_secondary, 3)
		}

		acts := make([dynamic]Atlas_Case_Action, 0, 6, context.temp_allocator)
		if atlas_page.res[.Cases].loaded && c.status == "change_ready" && c.case_id != "" && c.linked_proposal_id != "" {
			busy := atlas_cases.inbox_case == c.case_id
			append(&acts, Atlas_Case_Action{
				id = clay.ID("atlas_case_inbox", u32(i)), label = busy ? "Checking Inbox…" : "View in Inbox",
				hit = {what = .Case_Inbox, idx = i, uval = atlas_cases.revision}, disabled = busy || atlas_case_inbox_blocked(),
			})
		}
		if sec == .Muted {
			append(&acts, Atlas_Case_Action{id = clay.ID("atlas_case_unmute", u32(i)), label = atlas_op_in_flight(.Case_Unmute, c.case_id) ? "Unmuting…" : "Unmute", hit = {what = .Case_Unmute, idx = i}, disabled = atlas_op_in_flight(.Case_Unmute, c.case_id)})
		} else {
			if _, _, is_det := atlas_case_detector_key(c^); is_det {
				open := atlas_cases.details_case_id == c.case_id
				append(&acts, Atlas_Case_Action{id = clay.ID("atlas_case_det_btn", u32(i)), label = open ? "Hide problem details" : "Problem details", hit = {what = .Case_Details_Toggle, idx = i}, active = open})
			}
			if atlas_case_can_investigate(c^) {
				busy := atlas_case_investigating(c^)
				ei := atlas_case_inv_index(c.case_id)
				saving := ei >= 0 && atlas_cases.invs[ei].phase == .Done && atlas_cases.invs[ei].async.active
				append(&acts, Atlas_Case_Action{id = clay.ID("atlas_case_inv", u32(i)), label = busy ? "Investigating…" : "Investigate", hit = {what = .Case_Investigate, idx = i}, disabled = busy || saving})
				if !busy && !atlas_cases_mutating() && !atlas_page.res[.Cases].load.async.active && atlas_case_fix_available(c^) {
					append(&acts, Atlas_Case_Action{id = clay.ID("atlas_case_inv_fix", u32(i)), label = "Investigate for Fix", hit = {what = .Case_Investigate_Fix, idx = i, uval = atlas_cases.revision}})
				}
			}
			if c.severity_tier != 1 { // Harness / MCP Breakage: never muted (the core refuses)
				busy := atlas_op_in_flight(.Case_Mute, c.case_id)
				append(&acts, Atlas_Case_Action{id = clay.ID("atlas_case_mute", u32(i)), label = busy ? "Muting…" : "Mute 30d", hit = {what = .Case_Mute, idx = i}, disabled = busy})
			}
			if c.target_kind == "deckhand" {
				busy := atlas_op_in_flight(.Case_Issue_Draft, c.case_id)
				append(&acts, Atlas_Case_Action{id = clay.ID("atlas_case_issue", u32(i)), label = busy ? "Drafting…" : "Draft Issue", hit = {what = .Case_Issue_Draft, idx = i}, disabled = busy})
			}
			// Only a core-stamped Case gets a Fix Session; an unstamped papercut (possibly hand-written)
			// says why it has none. Deckhand's own telemetry (detector, correction, skill friction,
			// hygiene) is neither: no button, no warning.
			if c.core_stamped && !c.unverified_source {
				open := atlas_cases_drawer_case() == c.case_id && atlas_fix_drawer_open()
				append(&acts, Atlas_Case_Action{id = clay.ID("atlas_case_fix", u32(i)), label = "Preview Fix Session", hit = {what = .Case_Fix_Preview, idx = i}, active = open})
			} else if c.unverified_source {
				append(&acts, Atlas_Case_Action{note = "Unverified source"})
			}
		}
		atlas_cases_actions(acts[:], inner)

		if drawer_here {
			#partial switch d in atlas_page.drawer {
			case Atlas_Drawer_Case_Issue:  atlas_case_issue_drawer(d, inner)
			case Atlas_Drawer_Fix_Session: atlas_fix_drawer(d, inner)
			}
		}
		if atlas_cases.details_case_id == c.case_id && sec == .Main {
			atlas_prob_details_box(i, atlas_cases_details_problem(i), inner)
		}
	}
}

@(private = "file")
atlas_case_closed_row :: proc(i: int, w: f32) {
	th := theme()
	c := &atlas_cases.list.cases[i]
	inner := max(px(80), w - px(2 * SP_2))
	if clay.UI(clay.ID("atlas_case_closed", u32(i)))(atlas_card_cfg(SP_2, SP_1, bg = th.bg_panel)) {
		status_s, status_col := atlas_case_status(c^)
		seen_s := atlas_rel_ts(c.verified_ts > 0 ? c.verified_ts : c.updated_ts)
		title := atlas_strip_fence(c.title)
		if title == "" do title = c.case_id
		sw := ui_badge_w(status_s)
		tw := seen_s != "" ? text_w(seen_s, FONT_UI_SMALL) : 0
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			ui_badge(status_s, status_col)
			clay.TextDynamic(clip(title, max(px(40), inner - sw - tw - px(2 * SP_2)), FONT_UI_SMALL), txt_single(th.text_secondary, FONT_UI_SMALL))
			spacer()
			if seen_s != "" do clay.TextDynamic(seen_s, txt_single(th.text_muted, FONT_UI_SMALL))
		}
		if c.status == "verified" && c.verified_summary != "" do atlas_wrap_text(c.verified_summary, inner, th.done, 2)
	}
}

// Investigate's progress and finding on the Case's card.
@(private = "file")
atlas_case_inv_panel :: proc(i: int, c: core.Atlas_Wire_Case, w: f32) {
	th := theme()
	ei := atlas_case_inv_index(c.case_id)
	if ei < 0 {
		if c.status == "investigating" do atlas_wrap_text("Investigating. The finding shows here when it's done.", w, th.text_muted, 2)
		return
	}
	e := &atlas_cases.invs[ei]
	switch e.phase {
	case .Sending:
		atlas_wrap_text("Asking Deckhand to investigate…", w, th.text_muted, 2)
	case .Queued:
		msg := e.position <= 0 ? "Investigating now. This can take a few minutes." : fmt.tprintf("Queued for investigation (position %d). It starts when the ones ahead finish.", e.position)
		atlas_wrap_text(msg, w, th.text_muted, 2)
	case .Failed:
		ui_err_line(e.err, w, max_lines = 3)
	case .Done:
		if e.fix_capture != 0 {
			current := atlas_case_fix_current(e)
			if e.async.active {
				atlas_wrap_text("Saving Finding…", w, th.text_muted, 1)
			} else if e.admitted_finding_id != "" {
				atlas_wrap_text(fmt.tprintf("Saved as Finding %s", e.admitted_finding_id), w, th.done, 2)
			} else if e.err != "" {
				ui_err_line(e.err, w, max_lines = 3)
			} else if current {
				atlas_wrap_text("Temporary Fix investigation · unverified · not tracked", w, th.text_secondary, 2)
			}
			if !current do return
			atlas_wrap_text(fmt.tprintf("%d observed hits / %d eligible calls · 14 days through %s · all projects, default accounts at cutoff + Pi", c.observed_hits, c.observed_opportunities, atlas_fmt_local_ts(atlas_cases.list.observed_at)), w, th.text_secondary, 4)
		}
		f := &e.result.finding
		fw := max(px(60), w - px(2 * SP_2))
		if clay.UI(clay.ID("atlas_case_find", u32(i)))(atlas_card_cfg(SP_2, SP_1, bg = th.bg_panel, border_col = with_alpha(th.accent, 0.45))) {
			vl := atlas_case_verdict_label(f.verdict)
			conf := f.confidence != "" ? fmt.tprintf("%s confidence", f.confidence) : ""
			has_md := e.result.finding_md_path != ""
			ws := [3]f32{ui_badge_w(vl), conf != "" ? ui_badge_w(conf) : 0, has_md ? atlas_pill_w("Open finding") : 0}
			rows := ui_flow_rows(ws[:], fw, px(SP_1))
			for r in rows {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					for k in r[0] ..< r[1] {
						switch k {
						case 0: ui_badge(vl, f.verdict == "real_problem" ? th.waiting : th.text_secondary, bold = true)
						case 1: if conf != "" do ui_badge(conf, th.text_muted)
						case 2:
							if !has_md do break
							if len(rows) == 1 do spacer()
							atlas_cases_btn(clay.ID("atlas_case_find_open", u32(i)), "Open finding", {what = .Prob_Open_Finding, idx = i})
						}
					}
				}
			}
			if f.summary != "" do atlas_wrap_text(f.summary, fw, th.text, 4)
			if f.cause != "" do atlas_wrap_text(fmt.tprintf("Cause: %s", f.cause), fw, th.text_secondary, 3)
			refs := make([dynamic]string, 0, len(f.evidence_refs), context.temp_allocator)
			for ref in f.evidence_refs {
				if !ref.verified do continue
				if e.fix_capture != 0 && ref.why != "" {
					atlas_wrap_text(fmt.tprintf("Hit at turn %d: %s", ref.from_turn, ref.why), fw, th.text_secondary, 3)
				}
				append(&refs, ref.from_turn == ref.to_turn ? fmt.tprintf("%s#%d", ref.session_id, ref.from_turn) : fmt.tprintf("%s#%d-%d", ref.session_id, ref.from_turn, ref.to_turn))
			}
			atlas_case_ref_chips(refs[:], fmt.tprintf("%s·finding", c.case_id), fw, "atlas_ev_casef", u32(i), label = e.fix_capture != 0 ? "Cited hits (open context):" : "Verified evidence:")
			if e.result.total_citations > 0 {
				atlas_wrap_text(fmt.tprintf("%d of %d citations checked against the sessions", e.result.verified_citations, e.result.total_citations), fw, th.text_muted, 1)
			}
			if f.fix.kind != "" && f.fix.kind != "nothing_to_do" {
				fix_s := f.fix.target != "" ? fmt.tprintf("Suggested fix (%s, %s): %s", f.fix.kind, f.fix.target, f.fix.content) : fmt.tprintf("Suggested fix (%s): %s", f.fix.kind, f.fix.content)
				atlas_wrap_text(fix_s, fw, th.accent, 4)
			}
			rt := &e.result.routing
			route := ""
			switch rt.outcome {
			case "staged":                 route = rt.kind != "" ? fmt.tprintf("Sent to Inbox for your approval (%s).", rt.kind) : "Sent to Inbox for your approval."
			case "recorded":               route = "Recorded on the Case. Nothing to approve."
			case "detector_noise_flagged": route = "Marked as likely detector noise. Nothing is hidden."
			case "not_staged":             route = "Nothing sent to Inbox."
			}
			if rt.note != "" do route = route != "" ? fmt.tprintf("%s %s", route, rt.note) : rt.note
			if route != "" do atlas_wrap_text(route, fw, th.text_muted, 3)
			if atlas_case_can_admit(e) {
				atlas_cases_btn(clay.ID("atlas_case_admit", u32(i)), "Save as Finding", {what = .Case_Admit, idx = i, sub = int(e.request_id), uval = e.fix_revision})
			}
		}
	}
}

@(private = "file")
atlas_case_issue_drawer :: proc(d: Atlas_Drawer_Case_Issue, w: f32) {
	th := theme()
	iw := max(px(60), w - px(2 * SP_2))
	if clay.UI(clay.ID("atlas_case_issue_drawer"))(atlas_card_cfg(SP_2, SP_1, bg = th.bg_panel, border_col = with_alpha(th.accent, 0.55))) {
		clay.Text("Draft issue", txt_single(th.text, WEIGHT_BOLD))
		atlas_wrap_text("Text to paste into an issue. Deckhand posts nothing; copy it and file it yourself.", iw, th.text_muted, 2)
		atlas_wrap_text(d.title, iw, th.text, 3, WEIGHT_BOLD)
		if clay.UI(clay.ID("atlas_case_issue_body"))({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2))}, backgroundColor = cc(th.bg_app), cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM))}) {
			atlas_wrap_block(d.body, iw - px(2 * SP_2), th.text_secondary)
		}
		acts := [2]Atlas_Case_Action{
			{id = clay.ID("atlas_case_issue_copy"), label = d.copied ? "Copied" : "Copy", hit = {what = .Case_Issue_Copy}, active = true},
			{id = clay.ID("atlas_case_issue_close"), label = "Close", hit = {what = .Case_Drawer_Close}},
		}
		atlas_cases_actions(acts[:], iw)
	}
}

// The curator inventory: live skill and papercut counts from the weekly sweep (atlas_cases_list's,
// else the overview's).
atlas_curator_inventory_card :: proc(w: f32) {
	th := theme()
	inv := atlas_page.res[.Cases].loaded ? atlas_cases.list.curator_inventory : atlas_page.overview.curator_inventory
	inner := max(px(60), w - px(2 * SP_3))
	if clay.UI(clay.ID("atlas_curator_inv"))(ui_card_cfg(pad = SP_3, gap_v = SP_2, bg = th.bg_elevated, width = w)) {
		clay.Text("Curator Inventory", txt_single(th.text, WEIGHT_BOLD))
		if inv.ts == 0 {
			atlas_wrap_text("Not counted yet. The weekly curator sweep counts skills and papercuts.", inner, th.text_muted, 3)
			return
		}
		lines := [3]struct {
			label: string,
			n:     int,
		}{{"Skills", inv.skills}, {"Made by agents", inv.agent_skills}, {"Papercuts", inv.papercuts}}
		for l in lines {
			n_s := fmt.tprintf("%d", l.n)
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				clay.TextDynamic(clip(l.label, max(px(24), inner - text_w(n_s, WEIGHT_BOLD) - px(SP_2)), FONT_UI_SMALL), txt_single(th.text_secondary, FONT_UI_SMALL))
				spacer()
				clay.TextDynamic(n_s, txt_single(th.text, WEIGHT_BOLD))
			}
		}
		atlas_wrap_text(fmt.tprintf("Counted %s by the weekly sweep", atlas_rel_ts(inv.ts)), inner, th.text_muted, 2)
	}
}

// ---- clicks ----

atlas_cases_click :: proc(h: Hit_Atlas) -> bool {
	if atlas_cases.invalidated && atlas_cases_in_drawer(h) && h.what != .Case_Drawer_Close do return true
	#partial switch h.what {
	case .Finding_Group, .Finding_Details, .Finding_Diff, .Finding_Action, .Finding_Note, .Finding_Reason, .Finding_Merge_Confirm, .Finding_Merge_Cancel, .Finding_Merge_Diff:
		atlas_finding_click(h)
	case .Case_Muted_Toggle:
		atlas_cases.show_muted = !atlas_cases.show_muted
	case .Case_Closed_Toggle:
		atlas_cases.show_closed = !atlas_cases.show_closed
	case .Case_Inbox:
		if !atlas_view_visible(.Insights) || atlas_case_inbox_blocked() || h.uval != atlas_cases.revision do break
		c := atlas_case_at(h.idx)
		if c == nil || c.status != "change_ready" || c.case_id == "" || c.linked_proposal_id == "" || atlas_cases.inbox_case == c.case_id do break
		tab := core.home_view_tab(.Inbox)
		if tab == nil do break // never create or start a session for a Case link
		// No default decision target until this jump is verified. Per-card edits stay keyed by ID.
		atlas_inbox_disarm()
		atlas_load_str_set(&atlas_cases.inbox_case, c.case_id)
		atlas_load_str_set(&atlas_cases.inbox_proposal, c.linked_proposal_id)
		r, ready, err := client_async_start(&atlas_cases.inbox_focus, core.Focus_Tab{tab.id})
		if err != "" || (ready && (!r.ok || r.pending)) {
			atlas_case_inbox_clear()
			toast_show("Could not open Inbox. Try again.", err = true)
			break
		}
		atlas_proposals_refresh(force = true) // supersede a stale read, including in a split pane
	case .Case_Details_Toggle:
		atlas_cases_details_toggle(h.idx)
	case .Case_Investigate:
		atlas_case_investigate(h.idx)
	case .Case_Investigate_Fix:
		if h.uval == atlas_cases.revision do atlas_case_investigate(h.idx, scoped = true)
	case .Case_Admit:
		c := atlas_case_at(h.idx)
		if c == nil || h.uval != atlas_cases.revision do break
		i := atlas_case_inv_index(c.case_id)
		if i < 0 do break
		e := &atlas_cases.invs[i]
		if h.sub != int(e.request_id) || !atlas_case_can_admit(e) do break
		token := e.result.admit_token
		e.result.admit_token = 0
		_, _, err := client_async_start(&e.async, core.Atlas_Investigate{case_id = e.case_id}, case_watch = e.fix_watch, fix_capture = e.fix_capture, admit_token = token)
		if err != "" do atlas_load_str_set(&e.err, err)
	case .Prob_Open_Finding:
		if c := atlas_case_at(h.idx); c != nil {
			if i := atlas_case_inv_index(c.case_id); i >= 0 && atlas_case_fix_current(&atlas_cases.invs[i]) && atlas_cases.invs[i].result.finding_md_path != "" {
				atlas_open_file_path(atlas_cases.invs[i].result.finding_md_path, "finding.md")
			}
		}
	case .Case_Mute:
		c := atlas_case_at(h.idx)
		if c == nil || c.severity_tier == 1 || c.muted || atlas_op_in_flight(.Case_Mute, c.case_id) do break
		cid := strings.clone(c.case_id, context.temp_allocator)
		_ = atlas_op_start(.Case_Mute, core.Atlas_Case_Mute{case_id = cid, days = ATLAS_CASE_MUTE_DAYS}, key = cid)
	case .Case_Unmute:
		c := atlas_case_at(h.idx)
		if c == nil || !c.muted || atlas_op_in_flight(.Case_Unmute, c.case_id) do break
		cid := strings.clone(c.case_id, context.temp_allocator)
		_ = atlas_op_start(.Case_Unmute, core.Atlas_Case_Unmute{case_id = cid}, key = cid)
	case .Case_Issue_Draft:
		c := atlas_case_at(h.idx)
		if c == nil || c.target_kind != "deckhand" || atlas_op_in_flight(.Case_Issue_Draft, c.case_id) do break
		if d, is := atlas_page.drawer.(Atlas_Drawer_Case_Issue); is && d.case_id == c.case_id {
			atlas_drawer_clear() // its button again: closed
			break
		}
		if atlas_fix_opening(atlas_fix_drawer_case()) do break // an Open's reply decides first
		if !atlas_cases_drawer_mine() {
			toast_show(ATLAS_CASES_OTHER_FORM, err = true) // another view's form stays
			break
		}
		atlas_drawer_clear() // another Case's preview or draft: the reply opens this one
		cid := strings.clone(c.case_id, context.temp_allocator)
		atlas_load_str_set(&atlas_cases.issue_req, cid) // before the start: in process its reply applies inside it
		if !atlas_op_start(.Case_Issue_Draft, core.Atlas_Case_Issue_Draft{case_id = cid}, key = cid) && atlas_cases.issue_req == cid {
			atlas_load_str_set(&atlas_cases.issue_req, "")
		}
	case .Case_Issue_Copy:
		if d, is := &atlas_page.drawer.(Atlas_Drawer_Case_Issue); is {
			if win_os.set_clipboard == nil {
				toast_show("Could not reach the clipboard", err = true)
				break
			}
			clipboard_set(fmt.tprintf("%s\n\n%s", d.title, d.body))
			d.copied = true
			toast_show("Copied the issue text. Nothing was posted.")
		}
	case .Case_Drawer_Close:
		if atlas_cases_drawer_case() != "" && !atlas_fix_opening(atlas_fix_drawer_case()) do atlas_drawer_clear()
	case .Case_Fix_Preview, .Case_Fix_Project_Pick, .Case_Fix_Isolate_Toggle, .Case_Fix_Open:
		return atlas_fix_click(h)
	case:
		return false
	}
	app.redraw = true
	return true
}

// ---- Findings: only Core's offered decisions & actions, bound to the exact list that drew them. ----

atlas_findings_merge_preview_clear :: proc() {
	p := &atlas_cases.findings.merge_preview
	heap := runtime.heap_allocator()
	if p.merge_token != "" {
		core.trust_wipe(transmute([]u8)p.merge_token)
	}
	delete(p.finding_id, heap)
	delete(p.outcome, heap)
	delete(p.reason, heap)
	delete(p.merge_token, heap)
	delete(p.repo, heap)
	delete(p.pr_url, heap)
	delete(p.diff_url, heap)
	delete(p.base_ref, heap)
	delete(p.base_sha, heap)
	delete(p.head_sha, heap)
	for f in p.files do delete(f, heap)
	delete(p.files)
	delete(p.ci_state, heap)
	delete(p.review_decision, heap)
	delete(p.reverts_sha, heap)
	p^ = {}
}

@(private = "file")
atlas_findings_merge_preview_set :: proc(finding_id: string, finding_v: u64, w: core.Atlas_Wire_Loop_Merge_Preview) {
	atlas_findings_merge_preview_clear()
	p := &atlas_cases.findings.merge_preview
	heap := runtime.heap_allocator()
	ready := !w.continue_on_mac && w.outcome == "preview_ready" && w.merge_token != ""
	diff_url := core.loop_pr_diff_url(w.pr_url, w.pr_number)
	p.active = true
	p.finding_id = strings.clone(finding_id, heap)
	p.finding_v = finding_v
	p.outcome = strings.clone(w.outcome, heap)
	p.reason = strings.clone(w.reason, heap)
	p.continue_on_mac = !ready
	if ready do p.merge_token = strings.clone(w.merge_token, heap)
	p.repo = strings.clone(w.repo, heap)
	p.pr_number = w.pr_number
	p.pr_url = diff_url != "" ? strings.clone(w.pr_url, heap) : ""
	p.diff_url = diff_url != "" ? strings.clone(diff_url, heap) : ""
	p.base_ref = strings.clone(w.base_ref, heap)
	p.base_sha = strings.clone(w.base_sha, heap)
	p.head_sha = strings.clone(w.head_sha, heap)
	p.additions = w.additions
	p.deletions = w.deletions
	if len(w.files) > 0 {
		p.files = make([dynamic]string, 0, len(w.files), heap)
		for f in w.files do append(&p.files, strings.clone(f, heap))
	}
	p.ci_state = strings.clone(w.ci_state, heap)
	p.review_decision = strings.clone(w.review_decision, heap)
	p.revert = w.revert
	p.reverts_sha = strings.clone(w.reverts_sha, heap)
	p.expires_at = w.expires_at
}

@(private = "file")
atlas_finding_fix_done :: proc(kind: Atlas_Op_Kind, r: core.Result, _, _, _: string, _: u64, _: bool) -> bool {
	atlas_findings_merge_preview_clear()
	w: core.Atlas_Wire_Loop_Fix_Result
	if atlas_decode_temp(r.data, &w) {
		switch kind {
		case .Finding_Fix:
			if w.phase == "failed" {
				toast_show(w.blocker != "" ? w.blocker : "Fix failed", err = true)
			} else {
				toast_show(w.pr_number > 0 ? fmt.tprintf("Fix opened PR #%d", w.pr_number) : "Fix started in isolated worktree")
			}
			return true
		case .Finding_Revert:
			if w.phase == "failed" {
				toast_show(w.blocker != "" ? w.blocker : "Revert failed", err = true)
			} else {
				toast_show(w.pr_number > 0 ? fmt.tprintf("Revert opened PR #%d", w.pr_number) : "Revert started in isolated worktree")
			}
			return true
		case .Finding_Stop:
			toast_show("Stopped fix lane (partial worktree kept on disk)")
			return true
		case .Policy_Check, .Policy_Suggest, .Memory_Curate, .Memory_Write_Add, .Memory_Write_Update, .Memory_Rebuild,
		     .Ledger_Check, .Ledger_Undo, .Ledger_Bulk_Undo, .Inst_Edit_Refresh, .Inst_Edit_Create, .Subprof_Edit_Refresh,
		     .Subprof_Edit_Create, .Subprof_Reset, .Subprof_Patch, .Subprof_Create, .Subprof_Clone, .Subprof_Delete,
		     .Subprof_Adopt, .Subprof_Adopt_All, .Drift_Lint, .Curator_Run, .Review_Run, .Proposal_Triage,
		     .Weekly_Learned_Undo, .Policy_Toggle, .Rejection_Restore, .Mod_Restart_Safe, .Mod_Approve, .Mod_Disable,
		     .Mod_Revert, .Skill_Graduate, .Skill_Archive, .Skill_Unarchive, .Skill_Remove, .Skill_Trust_Assets,
		     .Skills_Trust_All, .Skill_Scope, .Skill_Adopt_Preview, .Skill_Adopt_Confirm, .Skills_Adopt_All_Preview,
		     .Skills_Adopt_All_Confirm, .Inst_Adopt_Preview, .Inst_Adopt_Confirm, .Inst_Set_Mode, .Rule_Approve,
		     .Rule_Reject, .Rule_Prune, .Health_Retry, .Finding_Decide, .Finding_Merge_Preview, .Finding_Merge_Confirm,
		     .Case_Mute, .Case_Unmute, .Case_Issue_Draft, .Fix_Session_Preview, .Fix_Session_Open, .Skill_Purge,
		     .Skill_Removed_Restore, .Adoption_Purge, .Subprof_Archive, .Subprof_Unarchive, .Subprof_Purge,
		     .Projects_Forget_Missing, .Agy_Add, .Overlay_Load, .Overlay_Mutate, .Inst_Propose, .Skill_New,
		     .Skill_Write, .Skill_Verify, .Policy_Save, .Mod_Check:
		}
	}
	return false
}

@(private = "file")
atlas_finding_reason_is_stale :: proc(reason: string) -> bool {
	if reason == "" do return false
	low := strings.to_lower(reason, context.temp_allocator)
	return strings.contains(low, "changed since you looked") ||
	       strings.contains(low, "finding changed during preview") ||
	       strings.contains(low, "finding changed since preview")
}

@(private = "file")
atlas_finding_continue_on_mac_text :: proc(reason: string) -> string {
	trimmed := strings.trim_space(reason)
	if trimmed == "" do return "Continue on Mac: merge preview is not eligible"
	low := strings.to_lower(trimmed, context.temp_allocator)
	if strings.has_prefix(low, "continue on mac:") do return trimmed
	return fmt.tprintf("Continue on Mac: %s", trimmed)
}

@(private = "file")
atlas_finding_merge_preview_done :: proc(_: Atlas_Op_Kind, r: core.Result, key, _, _: string, uval: u64, _: bool) -> bool {
	if !atlas_page.res[.Findings].loaded || !atlas_view_visible(.Insights) {
		atlas_findings_merge_preview_clear()
		return true
	}
	// Verify the finding is still displayed at the exact version that requested the preview.
	matched := false
	for f in atlas_cases.findings.list.findings {
		if f.id == key && f.v == uval {
			matched = true
			break
		}
	}
	if !matched {
		atlas_findings_merge_preview_clear()
		return true
	}
	w: core.Atlas_Wire_Loop_Merge_Preview
	if !atlas_decode_temp(r.data, &w) {
		atlas_findings_merge_preview_clear()
		toast_show("Could not decode merge preview", err = true)
		return true
	}
	if w.outcome != "preview_ready" && atlas_finding_reason_is_stale(w.reason) {
		atlas_findings_merge_preview_clear()
		atlas_res_invalidate({.Findings}, refresh = true)
		toast_show("This finding changed since you looked. Refreshing…", err = true)
		app.redraw = true
		return true
	}
	atlas_findings_merge_preview_set(key, uval, w)
	app.redraw = true
	return true
}

@(private = "file")
atlas_finding_merge_preview_fail :: proc(_: Atlas_Op_Kind, r: core.Result, _, _, _: string, _: u64, _: bool) -> bool {
	atlas_findings_merge_preview_clear()
	if !r.ok && atlas_finding_reason_is_stale(r.error) {
		atlas_res_invalidate({.Findings}, refresh = true)
		toast_show("This finding changed since you looked. Refreshing…", err = true)
		return true
	}
	return false
}

@(private = "file")
atlas_finding_merge_confirm_done :: proc(_: Atlas_Op_Kind, r: core.Result, _, _, _: string, _: u64, _: bool) -> bool {
	// Always clear and wipe any held merge_token immediately on confirm completion.
	atlas_findings_merge_preview_clear()
	w: core.Atlas_Wire_Loop_Merge_Confirm
	if atlas_decode_temp(r.data, &w) {
		if w.ok {
			sha := len(w.merged_sha) >= 12 ? w.merged_sha[:12] : w.merged_sha
			toast_show(sha != "" ? fmt.tprintf("Merged (%s)", sha) : "Merged")
			return true
		}
		if w.status != "merged" && atlas_finding_reason_is_stale(w.reason) {
			toast_show("This finding changed since you looked. Refreshing…", err = true)
			return true
		}
		toast_show(atlas_finding_continue_on_mac_text(w.reason != "" ? w.reason : "merge could not be completed"), err = true)
		return true
	}
	return false
}

@(private = "file")
atlas_finding_merge_confirm_fail :: proc(_: Atlas_Op_Kind, r: core.Result, _, _, _: string, _: u64, _: bool) -> bool {
	atlas_findings_merge_preview_clear()
	if !r.ok && atlas_finding_reason_is_stale(r.error) {
		toast_show("This finding changed since you looked. Refreshing…", err = true)
		return true
	}
	return false
}

atlas_findings_clear :: proc() {
	s := &atlas_cases.findings
	s.revision += 1
	s.list = {}
	s.details, s.dismiss = "", ""
	atlas_findings_merge_preview_clear()
	tf_set(&s.note, "")
	if atlas_input_is(.Finding_Note) do atlas_focus_clear()
}

atlas_findings_apply :: proc(r: core.Result) {
	atlas_findings_clear()
	atlas_page.res[.Findings].loaded = false
	_, _ = atlas_res_decode(.Findings, r, &atlas_cases.findings.list, "findings")
}

@(private = "file")
atlas_finding_short_sha :: proc(sha: string) -> string {
	return len(sha) > 12 ? sha[:12] : sha
}

@(private = "file")
atlas_finding_ms_delta :: proc(ms: i64) -> string {
	sign := ms > 0 ? "+" : ""
	abs := ms < 0 ? -ms : ms
	if abs >= 1000 {
		return fmt.tprintf("%s%.1fs", sign, f64(ms) / 1000.0)
	}
	return fmt.tprintf("%s%dms", sign, ms)
}

@(private = "file")
atlas_finding_window_text :: proc(win: core.Atlas_Wire_Fix_Window) -> string {
	if win.log_ms_mean > 0 {
		return fmt.tprintf("%d/%d (log-ms %.2f)", win.hits, win.opportunities, win.log_ms_mean)
	}
	if win.opportunities > 0 {
		rate := f64(win.hits) * 1000.0 / f64(win.opportunities)
		return fmt.tprintf("%d/%d (%.1f/1k)", win.hits, win.opportunities, rate)
	}
	return fmt.tprintf("%d/%d", win.hits, win.opportunities)
}

@(private = "file")
atlas_findings_section :: proc(w: f32) {
	atlas_res_err(.Findings, "findings", w)
	s := &atlas_cases.findings
	if client.lost || atlas_page.res[.Findings].load.err != "" || len(s.list.findings) == 0 do return
	clay.Text("Findings", txt_single(theme().text, WEIGHT_BOLD))
	for f, i in s.list.findings do if f.group == "active" do atlas_finding_card(i, f, w)
	for key, j in ([3]string{"put_off", "dismissed", "done"}) {
		n := 0
		for f in s.list.findings do if f.group == key do n += 1
		if n == 0 do continue
		labels := [3]string{"Put off", "Dismissed", "Done"}
		label := fmt.tprintf("%s (%d) %s", labels[j], n, s.show[j] ? "▾" : "▸")
		atlas_cases_btn(clay.ID("finding_group", u32(j)), label, {what = .Finding_Group, idx = j, uval = s.revision}, active = s.show[j])
		if s.show[j] {
			for f, i in s.list.findings do if f.group == key do atlas_finding_card(i, f, w)
		}
	}
}

@(private = "file")
atlas_finding_card :: proc(i: int, f: core.Atlas_Wire_Finding, width: f32) {
	words :: proc(value: string) -> string {
		text, _ := strings.replace_all(value, "_", " ", context.temp_allocator)
		return text
	}
	th := theme()
	s := &atlas_cases.findings
	w := max(px(80), width - px(2 * SP_3))
	busy := atlas_finding_mutating(f.id) || atlas_page.res[.Findings].load.async.active
	expanded := s.details == f.id
	choosing := s.dismiss == f.id
	pv := &s.merge_preview
	showing_preview := pv.active && pv.finding_id == f.id && pv.finding_v == f.v
	if clay.UI(clay.ID("finding_card", u32(i)))(atlas_card_cfg(SP_3, SP_2)) {
		atlas_wrap_block(f.title, w, th.text, WEIGHT_BOLD)
		atlas_wrap_block(fmt.tprintf("%s · %s", words(f.status), f.case_id != "" ? f.case_id : f.seed), w, th.text_secondary)
		if f.lane_phase != "" {
			lane_line := f.lane_branch != "" ? fmt.tprintf("Lane: %s · %s", words(f.lane_phase), f.lane_branch) : fmt.tprintf("Lane: %s", words(f.lane_phase))
			atlas_wrap_block(lane_line, w, th.text_secondary)
			if f.lane_blocker != "" do atlas_wrap_block(fmt.tprintf("Lane blocker: %s", f.lane_blocker), w, th.waiting)
			if f.lane_worktree != "" do atlas_wrap_block(fmt.tprintf("Worktree: %s", f.lane_worktree), w, th.text_muted)
		}
		if f.decision.reason != "" do atlas_wrap_block(fmt.tprintf("%s: %s", words(f.decision.reason), f.decision.note), w, th.text_muted)
		if expanded {
			if f.cause != "" do atlas_wrap_block(fmt.tprintf("Evidence: %s", f.cause), w, th.text_secondary)
			for c in atlas_cases.list.cases do if atlas_page.res[.Cases].loaded && f.case_id != "" && c.case_id == f.case_id {
				atlas_wrap_block(fmt.tprintf("Case: %s", c.title), w, th.text_secondary)
				atlas_case_ref_chips(c.evidence_refs, f.id, w, "finding_evidence", u32(i))
			}
			t := f.target
			atlas_wrap_block(fmt.tprintf("Target: %s · Harness: %s · Role: %s · Tools: %s", t.key, t.filters.harness != "" ? t.filters.harness : "all", t.filters.role != "" ? t.filters.role : "all", len(t.tools) > 0 ? strings.join(t.tools, ", ", context.temp_allocator) : "all"), w, th.text_secondary)
			if f.repo != "" do atlas_wrap_block(fmt.tprintf("Repo: %s", f.repo), w, th.text_secondary)
			if f.change != "" do atlas_wrap_block(fmt.tprintf("Proposed change: %s", f.change), w, th.text)
			for a, j in f.attempts {
				p := a.pr
				atlas_wrap_block(fmt.tprintf("%s %d · %s", a.revert ? "Revert" : "Attempt", a.n, a.end == "" ? "in progress" : a.end), w, th.text_secondary)
				if p.number > 0 {
					size := p.size_known ? fmt.tprintf("+%d −%d", p.additions, p.deletions) : "size unknown"
					atlas_wrap_block(fmt.tprintf("PR #%d · %s · CI: %s · Review: %s", p.number, size, p.ci != "" ? p.ci : "unknown", p.review != "" ? p.review : "unknown"), w, th.text_secondary)
					if core.loop_pr_diff_url(p.url, p.number) != "" {
						atlas_cases_btn(clay.ID("finding_diff", u32(j)), "View diff", {what = .Finding_Diff, idx = i, sub = j, uval = s.revision})
					}
				}
				if a.merged_at > 0 || a.live.at > 0 {
					stages := make([dynamic]string, context.temp_allocator)
					if a.merged_at > 0 do append(&stages, "merged")
					if a.live.installed_at > 0 do append(&stages, "installed")
					if a.live.loaded_at > 0 do append(&stages, "loaded")
					if a.live.exposed_at > 0 do append(&stages, "exposed")
					stage_s := len(stages) > 0 ? strings.join(stages[:], " → ", context.temp_allocator) : ""
					live_parts := make([dynamic]string, context.temp_allocator)
					if stage_s != "" do append(&live_parts, fmt.tprintf("Stages: %s", stage_s))
					if a.live.at > 0 do append(&live_parts, fmt.tprintf("Live %s (%s)", atlas_case_date(a.live.at), a.live.how != "" ? a.live.how : "observed"))
					if a.live.commit_sha != "" do append(&live_parts, fmt.tprintf("commit %s", atlas_finding_short_sha(a.live.commit_sha)))
					if a.live.runtime_id != "" do append(&live_parts, fmt.tprintf("runtime %s", a.live.runtime_id))
					atlas_wrap_block(strings.join(live_parts[:], " · ", context.temp_allocator), w, th.text_secondary)
				}
				if a.outcome.repro_checked {
					repro_lbl := a.outcome.repro_passed ? "Repro check: passed" : "Repro check: failed"
					if a.outcome.repro_at > 0 do repro_lbl = fmt.tprintf("%s (%s)", repro_lbl, atlas_case_date(a.outcome.repro_at))
					atlas_wrap_block(repro_lbl, w, a.outcome.repro_passed ? th.text_secondary : th.waiting)
				}
				if a.outcome.has_control && a.outcome.frozen_at > 0 {
					atlas_wrap_block(fmt.tprintf("Baseline: treated %s · control %s", atlas_finding_window_text(a.outcome.pre), atlas_finding_window_text(a.outcome.control_pre)), w, th.text_secondary)
				}
				for v in a.outcome.verdicts {
					vline := fmt.tprintf("%s · treated %s → %s", words(v.verdict), atlas_finding_window_text(a.outcome.pre), atlas_finding_window_text(v.post))
					if v.has_control && a.outcome.has_control {
						vline = fmt.tprintf("%s · control %s → %s · adj Δ %+.1f/1k", vline, atlas_finding_window_text(a.outcome.control_pre), atlas_finding_window_text(v.control_post), v.adjusted_delta_per_1k)
					}
					if v.why != "" do vline = fmt.tprintf("%s · %s", vline, v.why)
					atlas_wrap_block(vline, w, th.text_secondary)
					if v.agent_wait_ms_delta != 0 || v.owner_time_ms_delta != 0 {
						atlas_wrap_block(fmt.tprintf("Agent wait: %s · Owner wait: %s", atlas_finding_ms_delta(v.agent_wait_ms_delta), atlas_finding_ms_delta(v.owner_time_ms_delta)), w, th.text_muted)
					}
				}
			}
			if f.merge_ready_reason != "" do atlas_wrap_block(fmt.tprintf("Merge blocked: %s", f.merge_ready_reason), w, th.waiting)
		}
		acts := make([dynamic]Atlas_Case_Action, context.temp_allocator)
		append(&acts, Atlas_Case_Action{id = clay.ID("finding_details", u32(i)), label = expanded ? "Hide details" : "Details", hit = {what = .Finding_Details, idx = i, uval = s.revision}})
		for kind, j in f.actions {
			label := ""
			switch kind {
			case "fix":           label = "Fix it"
			case "stop":          label = "Stop"
			case "merge_preview": label = "Review & Merge"
			case "revert":        label = "Revert"
			case "later":         label = "Later"
			case "not_this":      label = choosing ? "Cancel" : "Not this"
			case "restore":       label = "Restore"
			case "keep":          label = "Keep"
			case "untracked":     label = "End tracking"
			case: continue
			}
			append(&acts, Atlas_Case_Action{id = clay.ID("finding_action", u32(i * 16 + j)), label = label, hit = {what = .Finding_Action, idx = i, sub = j, uval = s.revision}, disabled = busy})
		}
		atlas_cases_actions(acts[:], w)
		if showing_preview {
			if clay.UI(clay.ID("finding_merge_panel", u32(i)))(atlas_card_cfg(SP_2, SP_1)) {
				pw := max(px(60), w - px(2 * SP_2))
				if pv.pr_number > 0 {
					hdr := pv.revert ? fmt.tprintf("Review Revert PR #%d (%s)", pv.pr_number, pv.repo != "" ? pv.repo : f.repo) : fmt.tprintf("Review PR #%d (%s)", pv.pr_number, pv.repo != "" ? pv.repo : f.repo)
					atlas_wrap_block(hdr, pw, th.text, WEIGHT_BOLD)
				}
				if pv.base_sha != "" || pv.head_sha != "" {
					atlas_wrap_block(fmt.tprintf("Base: %s (%s) · Head: %s", pv.base_ref != "" ? pv.base_ref : "base", atlas_finding_short_sha(pv.base_sha), atlas_finding_short_sha(pv.head_sha)), pw, th.text_secondary)
				}
				if pv.pr_number > 0 {
					atlas_wrap_block(fmt.tprintf("+%d −%d · %d file(s) · CI: %s · Review: %s", pv.additions, pv.deletions, len(pv.files), pv.ci_state != "" ? pv.ci_state : "unknown", pv.review_decision != "" ? pv.review_decision : "unknown"), pw, th.text_secondary)
				}
				if pv.revert && pv.reverts_sha != "" {
					atlas_wrap_block(fmt.tprintf("Reverts commit %s", atlas_finding_short_sha(pv.reverts_sha)), pw, th.text_secondary)
				}
				clear(&acts)
				if pv.diff_url != "" {
					append(&acts, Atlas_Case_Action{id = clay.ID("finding_merge_diff", u32(i)), label = "View diff", hit = {what = .Finding_Merge_Diff, idx = i, uval = s.revision}})
				}
				if !pv.continue_on_mac && pv.outcome == "preview_ready" && pv.merge_token != "" {
					append(&acts, Atlas_Case_Action{id = clay.ID("finding_merge_confirm", u32(i)), label = "Confirm Merge", hit = {what = .Finding_Merge_Confirm, idx = i, uval = s.revision}, disabled = busy})
					append(&acts, Atlas_Case_Action{id = clay.ID("finding_merge_cancel", u32(i)), label = "Cancel", hit = {what = .Finding_Merge_Cancel, idx = i, uval = s.revision}})
				} else {
					atlas_wrap_block(atlas_finding_continue_on_mac_text(pv.reason), pw, th.waiting)
					append(&acts, Atlas_Case_Action{id = clay.ID("finding_merge_cancel", u32(i)), label = "Cancel", hit = {what = .Finding_Merge_Cancel, idx = i, uval = s.revision}})
				}
				atlas_cases_actions(acts[:], pw)
			}
		}
		if choosing && !busy {
			atlas_wrap_block("Add an optional note, then choose a reason to dismiss.", w, th.text_secondary)
			box := clay.ID("finding_note_b")
			ui_hit_reg(box, Hit_Atlas{what = .Finding_Note, idx = i, uval = s.revision})
			ui_text_input({box_id = box, text_id = clay.ID("finding_note_t"), field = &s.note, placeholder = "Optional note", focused = atlas_input_is(.Finding_Note), width = w, height = ROW_H, radius = RADIUS_MD, weight = FONT_UI_SMALL})
			clear(&acts)
			for why, j in s.list.reasons {
				append(&acts, Atlas_Case_Action{id = clay.ID("finding_reason", u32(j)), label = words(why), hit = {what = .Finding_Reason, idx = i, sub = j, uval = s.revision}})
			}
			atlas_cases_actions(acts[:], w)
		}
	}
}

@(private = "file")
atlas_finding_click :: proc(h: Hit_Atlas) {
	s := &atlas_cases.findings
	slot := &atlas_page.res[.Findings]
	if client.lost || !slot.loaded || slot.load.err != "" || h.uval != s.revision || h.idx < 0 || h.sub < 0 do return
	if h.what == .Finding_Group {
		if h.idx < len(s.show) {
			s.show[h.idx] = !s.show[h.idx]
			if !s.show[h.idx] {
				s.revision += 1 // stale row presses from the collapsed group
				atlas_findings_merge_preview_clear()
				if atlas_input_is(.Finding_Note) do atlas_focus_clear()
			}
		}
		return
	}
	if h.idx >= len(s.list.findings) do return
	f := s.list.findings[h.idx]
	if h.what == .Finding_Details {
		s.details = s.details == f.id ? "" : f.id
		return
	}
	if h.what == .Finding_Diff {
		if s.details != f.id || h.sub >= len(f.attempts) do return
		p := f.attempts[h.sub].pr
		url := core.loop_pr_diff_url(p.url, p.number)
		if url != "" && (win_os.open_url == nil || !win_os.open_url(url)) do toast_show("Could not open the diff", err = true)
		return
	}
	if h.what == .Finding_Merge_Cancel {
		atlas_findings_merge_preview_clear()
		app.redraw = true
		return
	}
	if h.what == .Finding_Merge_Diff {
		pv := &s.merge_preview
		if !pv.active || pv.finding_id != f.id || pv.finding_v != f.v || pv.diff_url == "" do return
		if win_os.open_url == nil || !win_os.open_url(pv.diff_url) do toast_show("Could not open the diff", err = true)
		return
	}
	if slot.load.async.active || atlas_finding_mutating(f.id) do return
	if h.what == .Finding_Merge_Confirm {
		pv := &s.merge_preview
		if !pv.active || pv.finding_id != f.id || pv.finding_v != f.v || pv.continue_on_mac || pv.outcome != "preview_ready" || pv.merge_token == "" {
			atlas_findings_merge_preview_clear()
			return
		}
		tok := strings.clone(pv.merge_token, context.temp_allocator)
		atlas_findings_merge_preview_clear()
		atlas_op_start(.Finding_Merge_Confirm, core.Loop_Finding_Merge_Confirm{id = f.id, v = f.v, merge_token = tok}, key = f.id, uval = f.v)
		return
	}
	cmd := core.Loop_Finding_Decide{id = f.id, v = f.v}
	if h.what == .Finding_Action {
		if h.sub >= len(f.actions) do return
		kind := f.actions[h.sub]
		switch kind {
		case "fix":
			atlas_findings_merge_preview_clear()
			atlas_op_start(.Finding_Fix, core.Loop_Finding_Fix{id = f.id, v = f.v, action = "fix"}, key = f.id, uval = f.v)
			return
		case "stop":
			atlas_findings_merge_preview_clear()
			atlas_op_start(.Finding_Stop, core.Loop_Finding_Fix{id = f.id, v = f.v, action = "stop"}, key = f.id, uval = f.v)
			return
		case "revert":
			atlas_findings_merge_preview_clear()
			atlas_op_start(.Finding_Revert, core.Loop_Finding_Fix{id = f.id, v = f.v, action = "revert"}, key = f.id, uval = f.v)
			return
		case "merge_preview":
			atlas_findings_merge_preview_clear()
			atlas_op_start(.Finding_Merge_Preview, core.Loop_Finding_Merge_Preview{id = f.id, v = f.v}, key = f.id, uval = f.v)
			return
		case "not_this":
			atlas_findings_merge_preview_clear()
			s.dismiss = s.dismiss == f.id ? "" : f.id
			tf_set(&s.note, "")
			if atlas_input_is(.Finding_Note) do atlas_focus_clear()
			return
		}
		cmd.kind = kind
	} else {
		if s.dismiss != f.id do return
		if h.what == .Finding_Note {
			atlas_focus_set(.Finding_Note)
			return
		}
		if h.sub >= len(s.list.reasons) do return
		cmd.kind, cmd.reason, cmd.note = "not_this", s.list.reasons[h.sub], tf_text(&s.note)
	}
	atlas_findings_merge_preview_clear()
	atlas_op_start(.Finding_Decide, cmd, key = f.id, uval = f.v)
}
