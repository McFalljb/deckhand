package core

// Loop v4's findings: one record per problem the loop found, from "found" through a fix to its
// verdict (plans/v4-fixes-core-design.md §1). Stored in <home_root>/loop/findings.json through
// json_store (0600, temp file + rename; a file that cannot be read is moved aside, one with a bad
// entry copied aside, before the next save). A file from a newer Deckhand is read for the entries
// it can, and copied aside before the first save, so a downgrade loses nothing.
//
// Every write is compare-and-set on the finding's `v` (it bumps on each write) under one mutex.
// The state moves only through loop_transition and its table (LOOP_EDGES): anything not in it is
// refused. Commands, the investigator, the fix lane and the outcome worker all write through it.
// Readers get copies (a cached decoded list, rebuilt after each write); `loop_findings_version`
// says when it changed.

import "base:runtime"
import "core:crypto"
import "core:encoding/json"
import "core:fmt"
import "core:mem/virtual"
import "core:slice"
import "core:strings"
import "core:sync"
import "core:time"

Finding_State :: enum u8 {Found, Fixing, Ready, Merged, Live, Measuring, Worked, Didnt_Help, Inconclusive, Later, Not_This}

// The state as stored and on the wire.
LOOP_STATE_NAMES := [Finding_State]string {
	.Found        = "found",
	.Fixing       = "fixing",
	.Ready        = "ready",
	.Merged       = "merged",
	.Live         = "live",
	.Measuring    = "measuring",
	.Worked       = "worked",
	.Didnt_Help   = "didnt_help",
	.Inconclusive = "inconclusive",
	.Later        = "later",
	.Not_This     = "not_this",
}

// Each state's phases (what is happening inside it; "" = none), §1.3. didnt_help/kept: the user's
// Keep (row 24). not_this: the reason.
LOOP_PHASES := [Finding_State][]string {
	.Found        = {"", "held", "stale_closed"},
	.Fixing       = {"queued", "waiting_wip", "lane_open", "pr_open", "ci_running", "ci_failed", "reviewing", "changes_requested", "lane_failed", "rolling_back"},
	.Ready        = {"", "merging", "merge_failed"},
	.Merged       = {"waiting_update", "waiting_manual", "waiting_merge_probe"},
	.Live         = {""},
	.Measuring    = {""},
	.Worked       = {"", "came_back"},
	.Didnt_Help   = {"", "rolled_back", "worse", "kept"},
	.Inconclusive = {"recheck", "final"},
	.Later        = {"grows", "date"},
	.Not_This     = {"not_a_problem", "already_handled", "not_worth_it", "wrong_fix", "wrong_repo", "went_quiet"},
}

LOOP_PROBE_KINDS := []string{"deckhand_build", "merged", "argv", "guard_live", "ledger_change"}
LOOP_FIX_KINDS := []string{"pr", "data_write", "guard"}

// Bounds (§1.1, §1.2).
LOOP_FINDINGS_MAX :: 300
LOOP_FINDINGS_FILE_MAX :: 2 << 20
LOOP_FINDINGS_VERSION :: 1 // the file's; a newer one is read as far as it goes (above)
LOOP_DONE_KEEP_SECS :: i64(180 * 86400) // Done findings older than this are pruned at the next write
LOOP_HISTORY_MAX :: 40
LOOP_EVIDENCE_MAX :: 6
LOOP_ATTEMPTS_MAX :: 3
LOOP_MERGE_LINES_MAX :: 400

Finding_Source :: struct {
	kind:          string, // investigator | seed | migrated
	run:           string, // the job run
	model:         string,
	candidate_ids: []string,
}

Finding_Filters :: struct {
	harness, role: string,
}

Finding_Target :: struct {
	key:     string, // err:<sig> | poll:<op> | slow:<op>
	filters: Finding_Filters,
	tools:   []string, // the opportunity: calls of these tools
	version: int, // ranking rules + normaliser version
}

// Only the core writes this (§1.4).
Finding_Counted :: struct {
	computed_at:      i64,
	window_days:      int,
	hits:             int,
	root_sessions:    int,
	days:             int,
	last_ts:          i64,
	opportunities:    int,
	rate_per_1k:      f64,
	by_cell:          map[string]int, // "pi/main" → hits
	evidence_checked: int,
}

Finding_Estimated :: struct {
	waste_s:    i64,
	basis:      string,
	step_s:     i64,
	confidence: string,
}

Finding_Evidence :: struct {
	ref, quote, harness, project: string,
	at:                           i64,
}

Finding_Fix :: struct {
	kind:       string, // pr | data_write | guard
	repo:       string, // registry key (pr)
	summary:    string,
	draft:      string, // ≤2 KB, labelled DRAFT
	files_hint: []string,
	data_write: json.Value, // {writer, payload}
	guard:      json.Value, // a guard record draft
}

Finding_Reach_Cell :: struct {
	cell:    string,
	covered: bool,
}

Finding_Reach :: struct {
	basis:              string, // declared | adapter_table | guard_reach
	cells:              []Finding_Reach_Cell,
	share_of_past_hits: f64,
	warning:            string,
}

Finding_Probe :: struct {
	kind:        string, // LOOP_PROBE_KINDS
	commit:      string,
	argv:        []string,
	expect_exit: int,
	last_check:  i64,
	passed:      bool,
	detail:      string,
}

Finding_Lane :: struct {
	branch, worktree, base, base_sha, job_run, session: string,
	started_at:                                         i64,
	attempt:                                            int, // lane starts so far (≤ LOOP_ATTEMPTS_MAX)
	brief_from_browser:                                 bool, // any brief text came from a browser (§2.3)
	revert_of:                                          string, // a Roll back lane: the merge commit it reverts
}

Finding_PR :: struct {
	number:                                         int,
	url, head_sha:                                  string,
	additions, deletions:                           int,
	ci, ci_sha, review, review_sha, review_run:     string, // ci: success | …; review: approve | changes
	merged_sha:                                     string,
	merged_at:                                      i64,
	merged_by:                                      string,
}

Finding_Data_Change :: struct {
	ledger_change_id: i64,
}

Finding_Window :: struct {
	from, to:      i64,
	hits:          int,
	opportunities: int,
	rate_per_1k:   f64,
}

Finding_Placebo :: struct {
	class:         string,
	samples:       int,
	p20, p50, p80: f64,
	computed_at:   i64,
}

Finding_Outcome :: struct {
	pre, post:   Finding_Window,
	placebo:     Finding_Placebo,
	verdict:     string, // worked | didnt_help | inconclusive
	verdict_why: string,
	verdict_at:  i64,
	recheck_at:  i64,
	came_back:   bool,
}

Finding_Later :: struct {
	until:       i64,
	mode:        string, // grows | date
	at_count:    int,
	at_sessions: int,
	reminded:    bool,
}

Finding_Not_This :: struct {
	reason, note:      string,
	note_from_browser: bool,
	at:                i64,
	by:                string,
}

Finding_Event :: struct {
	at:            i64,
	from, to:      string, // "state" or "state/phase"
	by, why:       string,
}

// One finding, §1.2 (field names as there).
Finding :: struct {
	id:           string, // f_<12 base32>
	v:            u64, // bumps on every write; commands send it back
	state:        string, // LOOP_STATE_NAMES (loop_state)
	phase:        string, // LOOP_PHASES
	created_at:   i64,
	updated_at:   i64,
	surfaced_at:  i64, // 0 = held back by the caps
	source:       Finding_Source,
	title:        string,
	class:        string, // the fix class (registry)
	cause:        string,
	target:       Finding_Target,
	counted:      Finding_Counted,
	estimated:    Finding_Estimated,
	evidence:     []Finding_Evidence,
	fix:          Finding_Fix,
	reach:        Finding_Reach,
	probe:        Finding_Probe,
	effective_at: i64, // first time the probe passed
	lane:         Finding_Lane,
	pr:           Finding_PR,
	data_change:  Finding_Data_Change,
	outcome:      Finding_Outcome,
	later:        Finding_Later,
	not_this:     Finding_Not_This,
	history:      []Finding_Event,
}

// The state of f; ok false: not one this Deckhand knows.
loop_state :: proc(f: Finding) -> (Finding_State, bool) {
	for name, s in LOOP_STATE_NAMES do if name == f.state do return s, true
	return .Found, false
}

loop_phase_ok :: proc(s: Finding_State, phase: string) -> bool {
	for p in LOOP_PHASES[s] do if p == phase do return true
	return false
}

// Done (§1.3's group): a verdict that needs nothing more. Pruned after LOOP_DONE_KEEP_SECS.
loop_finding_done :: proc(f: Finding) -> bool {
	s, _ := loop_state(f)
	#partial switch s {
	case .Worked:       return f.phase == ""
	case .Inconclusive: return f.phase == "final"
	case .Didnt_Help:   return f.phase == "kept" || f.phase == "rolled_back"
	}
	return false
}

// Open: neither Done, put off (Later) nor dismissed (Not this). One open finding per target.
loop_finding_open :: proc(f: Finding) -> bool {
	s, _ := loop_state(f)
	return s != .Later && s != .Not_This && !loop_finding_done(f)
}

// ---- the store ----

@(private = "file")
loop_store: struct {
	mu:       sync.Mutex,
	loaded:   bool,
	path:     string, // heap: the file the cache is of (tests change home_root)
	arena:    virtual.Arena, // the findings' strings and lists
	findings: [dynamic]Finding, // heap
	version:  u64, // bumps when the cache changes
}

// Tests: the clock (0 = the real one).
@(private = "package")
loop_now_for_test: i64

@(private = "package")
loop_now :: proc() -> i64 {return loop_now_for_test != 0 ? loop_now_for_test : time.to_unix_seconds(time.now())}

// <home_root>/loop ("" when there is no home).
loop_dir :: proc(allocator := context.temp_allocator) -> string {
	if home_root == "" do return ""
	return fmt.aprintf("%s/loop", strings.trim_right(home_root, "/"), allocator = allocator)
}

loop_findings_path :: proc(allocator := context.temp_allocator) -> string {
	d := loop_dir(context.temp_allocator)
	if d == "" do return ""
	return fmt.aprintf("%s/findings.json", d, allocator = allocator)
}

// Bumps whenever the findings change (the state section recomputes on it).
loop_findings_version :: proc() -> u64 {
	sync.guard(&loop_store.mu)
	loop_store_load_locked()
	return loop_store.version
}

// A copy of one finding (allocator).
loop_finding_get :: proc(id: string, allocator := context.temp_allocator) -> (Finding, bool) {
	sync.guard(&loop_store.mu)
	loop_store_load_locked()
	i := loop_store_find_locked(id)
	if i < 0 do return {}, false
	return loop_finding_clone(loop_store.findings[i], allocator)
}

// Copies of the findings in states (in the file's order, oldest first).
loop_findings_list :: proc(states: bit_set[Finding_State], allocator := context.temp_allocator) -> []Finding {
	sync.guard(&loop_store.mu)
	loop_store_load_locked()
	picked := make([dynamic]Finding, context.temp_allocator)
	for f in loop_store.findings {
		s, _ := loop_state(f)
		if s in states do append(&picked, f)
	}
	out := make([dynamic]Finding, 0, len(picked), allocator)
	for f in picked do if c, ok := loop_finding_clone(f, allocator); ok do append(&out, c)
	return out[:]
}

// Adds a new finding: id, v, history and the times are the store's. Its state: found/held, or (a
// seed) merged or live. "" err = added.
loop_finding_add :: proc(f: Finding) -> (id: string, err: string) {
	sync.guard(&loop_store.mu)
	loop_store_load_locked()
	n, ok := loop_finding_clone(f, context.temp_allocator)
	if !ok do return "", "the finding cannot be stored"
	s, known := loop_state(n)
	switch {
	case !known || !loop_phase_ok(s, n.phase):
		return "", fmt.tprintf("not a state: %s/%s", n.state, n.phase)
	case s == .Found && n.phase == "held":
	case (s == .Merged || s == .Live) && n.source.kind == "seed":
	case:
		return "", fmt.tprintf("a new finding cannot start %s", loop_state_label(n.state, n.phase))
	}
	for g in loop_store.findings do if (loop_finding_open(g) || n.source.kind == "seed" && g.source.kind == "seed") && loop_same_target(g.target, n.target) {
		return "", fmt.tprintf("already a finding for %s (%s)", n.target.key, g.id) // a seed: once, even after its verdict
	}
	now := loop_now()
	n.id = loop_new_id()
	n.v = 1
	n.created_at, n.updated_at = now, now
	n.surfaced_at = 0
	n.history = make([]Finding_Event, 1, context.temp_allocator)
	n.history[0] = {at = now, to = loop_state_label(n.state, n.phase), by = n.source.kind == "" ? "core" : n.source.kind}
	if why := loop_finding_check(n); why != "" do return "", why
	if why := loop_finding_storable(n); why != "" do return "", why
	list := make([dynamic]Finding, 0, len(loop_store.findings) + 1, context.temp_allocator)
	append(&list, ..loop_store.findings[:])
	append(&list, n)
	if why := loop_store_save_locked(list[:], n.id, true); why != "" do return "", why
	return strings.clone(n.id, context.temp_allocator), ""
}

// Edits a finding's fields (compare-and-set on v); edit returns "" to keep its change, else why
// not. Its id, state, phase, history, lane.attempt and lane.revert_of are the store's: an edit
// that changes them is refused (state moves through loop_transition). edit runs under the store's
// lock: it must not call the store.
loop_finding_update :: proc(id: string, v: u64, edit: proc(f: ^Finding, data: rawptr) -> string, data: rawptr) -> string {
	return loop_write(id, v, nil, "", "", "", edit, data)
}

// Moves a finding to `to`/`phase` (compare-and-set on v) if LOOP_EDGES has that move and its
// guard holds, and records it in its history (by: "user (mac)", "user (phone)", "core", …).
// edit (optional) changes fields in the same write, before the guard is checked (a merge's
// merged_sha, a verdict's outcome). The only way a finding's state changes.
loop_transition :: proc(id: string, v: u64, to: Finding_State, phase: string, by, why: string, edit: proc(f: ^Finding, data: rawptr) -> string = nil, data: rawptr = nil) -> string {
	to := to
	return loop_write(id, v, &to, phase, by, why, edit, data)
}

@(private = "file")
loop_write :: proc(id: string, v: u64, to: ^Finding_State, phase, by, why: string, edit: proc(f: ^Finding, data: rawptr) -> string, data: rawptr) -> string {
	sync.guard(&loop_store.mu)
	loop_store_load_locked()
	i := loop_store_find_locked(id)
	if i < 0 do return "no such fix"
	old := loop_store.findings[i]
	if old.v != v do return "changed since you looked"
	n, ok := loop_finding_clone(old, context.temp_allocator)
	if !ok do return "the finding cannot be read"
	from, _ := loop_state(old)
	e: ^Loop_Edge
	if to != nil {
		e = loop_edge(from, old.phase, to^, phase)
		if e == nil do return fmt.tprintf("cannot %s a %s fix", loop_verb(to^, phase), LOOP_STATE_NAMES[from])
		if e.fresh {
			if loop_reverting(old) do return "a roll back cannot become a fix"
			// a new attempt: nothing of the last one's PR, lane, probe pass, change or outcome
			// (its moves stay in history)
			n.pr, n.data_change, n.outcome, n.effective_at = {}, {}, {}, 0
			n.lane = {attempt = old.lane.attempt}
			n.probe = {kind = old.probe.kind, argv = old.probe.argv, expect_exit = old.probe.expect_exit}
		}
		if e.revert {
			// a revert lane for the merged fix, which stays merged and live (its probe, dates and
			// outcome kept) until the revert merges
			if old.pr.merged_sha == "" do return "no merge commit to revert"
			n.pr = {}
			n.lane = {attempt = old.lane.attempt, revert_of = old.pr.merged_sha}
		}
	}
	if edit != nil {
		lane := n.lane // the attempt count and the commit a roll back reverts are the store's
		if w := edit(&n, data); w != "" do return w
		if n.id != old.id || n.state != old.state || n.phase != old.phase || !slice.equal(n.history, old.history) || n.created_at != old.created_at || n.lane.attempt != lane.attempt || n.lane.revert_of != lane.revert_of {
			return "an edit cannot change a finding's id, state, phase, history, attempts or revert"
		}
	}
	now := loop_now()
	if e != nil {
		if e.attempt {
			if n.lane.attempt >= LOOP_ATTEMPTS_MAX do return fmt.tprintf("tried %d times already", n.lane.attempt)
			n.lane.attempt += 1
		}
		if w := loop_edge_guard(e.guard, old, n, to^, phase, now); w != "" do return w
		if from == .Found && old.phase == "held" && to^ == .Found do n.surfaced_at = now
		n.state, n.phase = LOOP_STATE_NAMES[to^], phase
		hist := make([dynamic]Finding_Event, 0, len(n.history) + 1, context.temp_allocator)
		start := max(0, len(n.history) + 1 - LOOP_HISTORY_MAX) // the oldest dropped
		append(&hist, ..n.history[start:])
		append(&hist, Finding_Event{at = now, from = loop_state_label(old.state, old.phase), to = loop_state_label(n.state, n.phase), by = by, why = why})
		n.history = hist[:]
	}
	// one open finding per target: reopened, or its target edited
	if loop_finding_open(n) && (!loop_finding_open(old) || !loop_same_target(old.target, n.target)) {
		for g, j in loop_store.findings do if j != i && loop_finding_open(g) && loop_same_target(g.target, n.target) {
			return fmt.tprintf("already a finding for %s (%s)", n.target.key, g.id)
		}
	}
	n.v = old.v + 1
	n.updated_at = now
	if w := loop_finding_check(n); w != "" do return w
	if w := loop_finding_storable(n); w != "" do return w
	list := make([]Finding, len(loop_store.findings), context.temp_allocator)
	copy(list, loop_store.findings[:])
	list[i] = n
	return loop_store_save_locked(list, n.id, false)
}

// ---- the transition table (§1.3) ----

@(private = "file")
Loop_Guard :: enum u8 {
	None,
	Kind_Pr, // fix.kind = pr
	Not_Pr, // data_write or guard (their Roll back is direct)
	Direct, // 3a, 3b: a data_write applied (a new ledger change recorded, probe ledger_change passed), or a guard on (probe guard_live passed); effective_at set, new, not to come
	Guard_On, // 3b: fix.kind = guard
	Ready_Facts, // 8, 11: CI and the reviewer passed at the PR's head; its size known and ≤ LOOP_MERGE_LINES_MAX lines
	Merged_Sha, // 12: pr.merged_sha recorded
	Probe_Live, // 13: the probe passed (a guard's: guard_live), effective_at set and not to come; not a revert lane's merge
	Pre_Frozen, // 14: outcome.pre recorded
	Verdict, // 15: outcome.verdict = the state it moves to
	Recheck, // 16: as Verdict, and a new one (verdict_at after the first window's)
	Revert, // a Roll back lane's PR merged: a merge commit other than the one it reverts
	Later_Mode, // 19: later.mode = the phase
	Not_Revert, // 9, 23: not a revert lane (the fix it reverts is still merged)
}

@(private = "file")
Loop_Edge :: struct {
	from:        Finding_State,
	from_phases: []string, // nil: any of from's
	to:          Finding_State,
	to_phases:   []string, // nil: any of to's
	guard:       Loop_Guard,
	attempt:     bool, // a lane start: lane.attempt + 1, refused past LOOP_ATTEMPTS_MAX
	fresh:       bool, // a new attempt: the last one's PR, lane, probe pass, change and outcome are cleared
	revert:      bool, // a Roll back lane starts: lane.revert_of = the merge commit, the PR cleared
}

// Rows as numbered in §1.3. Within a row, "core" moves are the workers'; "user" ones the commands'.
@(private = "file")
LOOP_EDGES := [?]Loop_Edge {
	{from = .Found, from_phases = {"held"}, to = .Found, to_phases = {""}}, // 2: the daily cap surfaces it
	{from = .Found, from_phases = {"", "stale_closed"}, to = .Fixing, to_phases = {"queued"}, guard = .Kind_Pr, attempt = true, fresh = true}, // 3: Fix it
	{from = .Found, from_phases = {"", "stale_closed"}, to = .Live, guard = .Direct, fresh = true}, // 3a: Apply; 3b: Turn on
	{from = .Found, from_phases = {"", "stale_closed"}, to = .Merged, to_phases = {"waiting_update"}, guard = .Guard_On, fresh = true}, // 3b
	{from = .Fixing, from_phases = {"queued"}, to = .Fixing, to_phases = {"waiting_wip", "lane_open", "lane_failed"}}, // 4, 5
	{from = .Fixing, from_phases = {"waiting_wip"}, to = .Fixing, to_phases = {"queued", "lane_open"}}, // a slot freed
	{from = .Fixing, from_phases = {"lane_open", "rolling_back"}, to = .Fixing, to_phases = {"pr_open", "ci_running", "lane_failed"}}, // 6; the watchdog
	{from = .Fixing, from_phases = {"pr_open"}, to = .Fixing, to_phases = {"ci_running", "lane_failed"}}, // 6
	{from = .Fixing, from_phases = {"ci_running"}, to = .Fixing, to_phases = {"ci_failed", "reviewing"}}, // 7
	{from = .Fixing, from_phases = {"ci_failed", "reviewing", "changes_requested"}, to = .Fixing, to_phases = {"ci_running"}}, // a new push restarts CI and review
	{from = .Fixing, from_phases = {"reviewing"}, to = .Fixing, to_phases = {"changes_requested"}}, // 8
	{from = .Fixing, from_phases = {"reviewing"}, to = .Ready, to_phases = {""}, guard = .Ready_Facts}, // 8
	{from = .Fixing, to = .Found, to_phases = {""}, guard = .Not_Revert}, // 9: Stop
	{from = .Fixing, from_phases = {"lane_failed", "ci_failed", "changes_requested"}, to = .Fixing, to_phases = {"queued"}, guard = .Kind_Pr, attempt = true, fresh = true}, // 10: Fix again
	{from = .Ready, from_phases = {"", "merge_failed"}, to = .Fixing, to_phases = {"queued"}, guard = .Kind_Pr, attempt = true, fresh = true}, // 10
	{from = .Ready, from_phases = {"", "merge_failed"}, to = .Fixing, to_phases = {"ci_running"}}, // a new push
	{from = .Ready, from_phases = {""}, to = .Ready, to_phases = {"merging"}, guard = .Ready_Facts}, // 11: Merge
	{from = .Ready, from_phases = {"merge_failed"}, to = .Ready, to_phases = {""}}, // the poll found it mergeable again
	{from = .Ready, from_phases = {"merging"}, to = .Ready, to_phases = {"merge_failed"}}, // 12
	{from = .Ready, from_phases = {"merging"}, to = .Merged, guard = .Merged_Sha}, // 12
	{from = .Merged, to = .Merged}, // which wait (a build, a manual step, the merge probe)
	{from = .Merged, to = .Live, guard = .Probe_Live}, // 13
	{from = .Merged, to = .Didnt_Help, to_phases = {"rolled_back"}, guard = .Revert}, // 18: the revert merged
	{from = .Live, to = .Measuring, guard = .Pre_Frozen}, // 14
	{from = .Measuring, to = .Worked, to_phases = {""}, guard = .Verdict}, // 15
	{from = .Measuring, to = .Didnt_Help, to_phases = {"", "worse"}, guard = .Verdict}, // 15
	{from = .Measuring, to = .Inconclusive, to_phases = {"recheck"}, guard = .Verdict}, // 15: one more window before final
	{from = .Inconclusive, from_phases = {"recheck"}, to = .Worked, to_phases = {""}, guard = .Recheck}, // 16
	{from = .Inconclusive, from_phases = {"recheck"}, to = .Didnt_Help, to_phases = {"", "worse"}, guard = .Recheck}, // 16
	{from = .Inconclusive, from_phases = {"recheck"}, to = .Inconclusive, to_phases = {"final"}, guard = .Recheck}, // 16
	{from = .Worked, from_phases = {""}, to = .Worked, to_phases = {"came_back"}}, // 17
	{from = .Worked, from_phases = {"came_back"}, to = .Fixing, to_phases = {"queued"}, guard = .Kind_Pr, attempt = true, fresh = true}, // came back: Fix again
	{from = .Didnt_Help, from_phases = {"", "worse", "rolled_back"}, to = .Fixing, to_phases = {"queued"}, guard = .Kind_Pr, attempt = true, fresh = true}, // Fix again
	{from = .Measuring, to = .Fixing, to_phases = {"rolling_back"}, guard = .Kind_Pr, revert = true}, // 18: Roll back
	{from = .Worked, to = .Fixing, to_phases = {"rolling_back"}, guard = .Kind_Pr, revert = true}, // 18
	{from = .Didnt_Help, from_phases = {"", "worse"}, to = .Fixing, to_phases = {"rolling_back"}, guard = .Kind_Pr, revert = true}, // 18
	{from = .Fixing, from_phases = {"rolling_back"}, to = .Didnt_Help, to_phases = {"rolled_back"}, guard = .Revert}, // 18: the revert landed (merged by hand)
	{from = .Measuring, to = .Didnt_Help, to_phases = {"rolled_back"}, guard = .Not_Pr}, // 18a
	{from = .Worked, to = .Didnt_Help, to_phases = {"rolled_back"}, guard = .Not_Pr}, // 18a
	{from = .Didnt_Help, from_phases = {"", "worse"}, to = .Didnt_Help, to_phases = {"rolled_back"}, guard = .Not_Pr}, // 18a
	{from = .Found, from_phases = {"", "stale_closed"}, to = .Later, guard = .Later_Mode}, // 19: Later
	{from = .Didnt_Help, from_phases = {"", "worse"}, to = .Later, guard = .Later_Mode}, // 19
	{from = .Worked, from_phases = {"came_back"}, to = .Later, guard = .Later_Mode}, // 19
	{from = .Later, to = .Found, to_phases = {""}}, // 20: it grew, or the date passed
	{from = .Later, to = .Not_This, to_phases = {"went_quiet"}}, // 20: 60 quiet days
	{from = .Found, from_phases = {"", "stale_closed"}, to = .Not_This, to_phases = {"not_a_problem", "already_handled", "not_worth_it", "wrong_fix", "wrong_repo"}}, // 21: Not this
	{from = .Later, to = .Not_This, to_phases = {"not_a_problem", "already_handled", "not_worth_it", "wrong_fix", "wrong_repo"}}, // 21
	{from = .Didnt_Help, to = .Not_This, to_phases = {"not_a_problem", "already_handled", "not_worth_it", "wrong_fix", "wrong_repo"}}, // 21
	{from = .Not_This, to = .Found, to_phases = {""}}, // 22: Restore
	{from = .Ready, from_phases = {"", "merge_failed"}, to = .Found, to_phases = {"stale_closed"}, guard = .Not_Revert}, // 23: 14 days unmerged
	{from = .Didnt_Help, from_phases = {"", "worse"}, to = .Didnt_Help, to_phases = {"kept"}}, // 24: Keep
}

@(private = "file")
loop_in :: proc(list: []string, s: string) -> bool {
	for x in list do if x == s do return true
	return false
}

@(private = "file")
loop_edge :: proc(from: Finding_State, from_phase: string, to: Finding_State, phase: string) -> ^Loop_Edge {
	if !loop_phase_ok(to, phase) do return nil
	for &e in LOOP_EDGES {
		if e.from != from || e.to != to do continue
		if e.from_phases != nil && !loop_in(e.from_phases, from_phase) do continue
		if e.to_phases != nil && !loop_in(e.to_phases, phase) do continue
		if e.from == e.to && from_phase == phase do continue // not a move
		return &e
	}
	return nil
}

// Whether LOOP_EDGES has the move, its guard aside (the table's test).
@(private = "package")
loop_move_allowed :: proc(from: Finding_State, from_phase: string, to: Finding_State, phase: string) -> bool {
	return loop_edge(from, from_phase, to, phase) != nil
}

// A revert lane under way (a Roll back's lane, its PR or its merge): the fix it reverts is still
// merged. Done (rolled_back) or a new attempt (which clears revert_of) ends it.
@(private = "file")
loop_reverting :: proc(f: Finding) -> bool {
	s, _ := loop_state(f)
	return f.lane.revert_of != "" && (s == .Fixing || s == .Ready || s == .Merged)
}

// "" = the guard holds for n (its fields after the edit; old: before this write), else why not.
@(private = "file")
loop_edge_guard :: proc(g: Loop_Guard, old, n: Finding, to: Finding_State, phase: string, now: i64) -> string {
	live_at_ok := n.effective_at > 0 && n.effective_at <= now // when the probe passed: a real time, not one to come
	switch g {
	case .None:
	case .Kind_Pr:
		if n.fix.kind != "pr" do return "only a code fix opens a lane"
	case .Not_Pr:
		if n.fix.kind != "data_write" && n.fix.kind != "guard" do return "a code fix is rolled back with a revert"
	case .Direct:
		// this attempt's own proof: a date after any earlier attempt's (the fresh edge cleared it)
		fresh := live_at_ok && n.effective_at > old.effective_at
		switch n.fix.kind {
		case "guard":
			if n.probe.kind != "guard_live" || !n.probe.passed || !fresh do return "the guard is not live"
		case "data_write":
			id := n.data_change.ledger_change_id
			if id == 0 || id == old.data_change.ledger_change_id || n.probe.kind != "ledger_change" || !n.probe.passed || !fresh do return "the change is not recorded"
		case:
			return "a code fix goes through a lane"
		}
	case .Guard_On:
		if n.fix.kind != "guard" do return "not a guard"
	case .Ready_Facts:
		p := n.pr
		if p.head_sha == "" || p.ci != "success" || p.ci_sha != p.head_sha do return "CI has not passed at the PR's head"
		if p.review != "approve" || p.review_sha != p.head_sha do return "the reviewer has not approved the PR's head"
		if p.additions < 0 || p.deletions < 0 || p.additions + p.deletions == 0 do return "the PR's size is not known"
		if p.additions + p.deletions > LOOP_MERGE_LINES_MAX do return fmt.tprintf("over %d changed lines", LOOP_MERGE_LINES_MAX)
	case .Merged_Sha:
		if n.pr.merged_sha == "" do return "no merge commit recorded"
	case .Probe_Live:
		if loop_reverting(n) do return "a revert does not make the fix live"
		if !n.probe.passed || !live_at_ok || n.fix.kind == "guard" && n.probe.kind != "guard_live" do return "the probe has not passed"
	case .Pre_Frozen:
		if n.outcome.pre.to == 0 do return "the before window is not recorded"
	case .Verdict:
		if n.outcome.verdict != LOOP_STATE_NAMES[to] do return "the verdict does not say so"
	case .Recheck:
		if n.outcome.verdict != LOOP_STATE_NAMES[to] do return "the verdict does not say so"
		if n.outcome.verdict_at <= old.outcome.verdict_at do return "the recheck has no new verdict"
	case .Revert:
		if n.lane.revert_of == "" || n.pr.merged_sha == "" || n.pr.merged_sha == n.lane.revert_of do return "no revert merged"
	case .Later_Mode:
		if n.later.mode != phase do return "Later needs grows or date"
	case .Not_Revert:
		if loop_reverting(n) do return "a roll back cannot be stopped yet: the fix is still merged"
	}
	return ""
}

// The verb of "cannot <verb> a <state> fix".
@(private = "file")
loop_verb :: proc(to: Finding_State, phase: string) -> string {
	switch to {
	case .Found:        return "reopen"
	case .Fixing:       return phase == "rolling_back" ? "roll back" : "fix"
	case .Ready:        return phase == "merging" ? "merge" : "ready"
	case .Merged:       return "merge"
	case .Live:         return "apply"
	case .Measuring:    return "measure"
	case .Worked, .Inconclusive: return "judge"
	case .Didnt_Help:
		switch phase {
		case "rolled_back": return "roll back"
		case "kept":        return "keep"
		}
		return "judge"
	case .Later:        return "put off"
	case .Not_This:     return "dismiss"
	}
	return "change"
}

@(private = "file")
loop_state_label :: proc(state, phase: string) -> string {
	return phase == "" ? state : fmt.tprintf("%s/%s", state, phase)
}

// ---- checks, ids, copies ----

@(private = "file")
loop_same_target :: proc(a, b: Finding_Target) -> bool {
	return a.key == b.key && a.filters == b.filters
}

@(private = "file")
loop_text_ok :: proc(s: string, max_len: int, one_line := true) -> bool {
	if len(s) > max_len do return false
	for c in transmute([]u8)s do if (c < 0x20 && (one_line || c != '\n')) || c == 0x7f do return false
	return true
}

// "" = n may be stored, else why not: its id, state and bounds (§1.2).
@(private = "package")
loop_finding_check :: proc(n: Finding) -> string {
	if !loop_id_ok(n.id) do return "not a finding id"
	s, known := loop_state(n)
	if !known || !loop_phase_ok(s, n.phase) do return fmt.tprintf("not a state: %s/%s", n.state, n.phase)
	if n.title == "" || !loop_text_ok(n.title, 120) do return "the title must be one line of at most 120 bytes"
	if !loop_text_ok(n.cause, 600, false) do return "the cause is over 600 bytes"
	if n.target.key == "" || !loop_text_ok(n.target.key, 200) do return "the target key must be one line of at most 200 bytes"
	if len(n.target.tools) > 16 do return "more than 16 tools"
	if len(n.evidence) > LOOP_EVIDENCE_MAX do return fmt.tprintf("more than %d quotes", LOOP_EVIDENCE_MAX)
	for e in n.evidence {
		if !memory_ref_ok(e.ref) do return fmt.tprintf("not a session reference: %q", e.ref)
		if !loop_text_ok(e.quote, 300, false) do return "a quote is over 300 bytes"
	}
	if n.fix.kind != "" && !loop_in(LOOP_FIX_KINDS, n.fix.kind) do return fmt.tprintf("not a fix kind: %s", n.fix.kind)
	if !loop_text_ok(n.fix.summary, 600, false) || !loop_text_ok(n.fix.draft, 2048, false) do return "the fix's summary or draft is too long"
	if len(n.fix.files_hint) > 20 do return "more than 20 files"
	if n.probe.kind != "" && !loop_in(LOOP_PROBE_KINDS, n.probe.kind) do return fmt.tprintf("not a probe: %s", n.probe.kind)
	argv_len := 0
	for a in n.probe.argv do argv_len += len(a)
	if len(n.probe.argv) > 16 || argv_len > 1024 do return "the probe's command is too long"
	if !loop_text_ok(n.not_this.note, 500, false) do return "the note is over 500 bytes"
	if len(n.history) > LOOP_HISTORY_MAX do return "too much history"
	return ""
}

// f_ + 12 of Crockford's base32, lower case.
@(private = "file")
LOOP_ID_DIGITS :: "0123456789abcdefghjkmnpqrstvwxyz"

@(private = "file")
loop_new_id :: proc() -> string {
	rnd: [12]u8
	crypto.rand_bytes(rnd[:])
	b: [14]u8
	b[0], b[1] = 'f', '_'
	digits := LOOP_ID_DIGITS
	for r, i in rnd do b[2 + i] = digits[r & 31]
	return strings.clone(string(b[:]), context.temp_allocator)
}

loop_id_ok :: proc(id: string) -> bool {
	if len(id) != 14 || !strings.has_prefix(id, "f_") do return false
	for c in transmute([]u8)id[2:] do if strings.index_byte(LOOP_ID_DIGITS, c) < 0 do return false
	return true
}

// A deep copy (allocator), through its JSON; false: not one that encodes and decodes.
@(private = "file")
loop_finding_clone :: proc(f: Finding, allocator: runtime.Allocator) -> (Finding, bool) {
	out: Finding
	text := json_store_encode(f)
	if text == "" || !json_store_decode(text, &out, allocator) do return {}, false
	return out, true
}

// "" = n reads back from the file (an entry of the file's list, at the depth the file is read)
// and passes loop_finding_check as read back (invalid UTF-8 is stored as U+FFFD), else why not.
@(private = "file")
loop_finding_storable :: proc(n: Finding) -> string {
	text := json_store_encode(n)
	if text == "" do return "the finding cannot be stored"
	out: Loop_Findings_File(Finding)
	if !json_store_decode(strings.concatenate({`{"version":1,"findings":[`, strings.trim_right(text, "\n"), "]}"}, context.temp_allocator), &out, context.temp_allocator) || len(out.findings) != 1 {
		return "the finding cannot be stored"
	}
	return loop_finding_check(out.findings[0])
}

@(private = "file")
loop_store_find_locked :: proc(id: string) -> int {
	for f, i in loop_store.findings do if f.id == id do return i
	return -1
}

// ---- the file ----

@(private = "file")
Loop_Findings_File :: struct($E: typeid) {
	version:  int,
	findings: []E,
}

// Reads the file into the cache once per path (the first use, or home_root changed).
@(private = "file")
loop_store_load_locked :: proc() {
	path := loop_findings_path()
	if loop_store.loaded && loop_store.path == path do return
	f: Loop_Findings_File(json.Value)
	got := json_store_load(path, &f, LOOP_FINDINGS_FILE_MAX, nofollow = true, allocator = context.temp_allocator)
	if got == .Ok && f.version > LOOP_FINDINGS_VERSION {
		log_ln("Deckhand:", path, "is from a newer Deckhand: read as far as it goes, kept as it is")
		json_store_skipped(path)
	}
	list := make([dynamic]Finding, 0, min(len(f.findings), LOOP_FINDINGS_MAX), context.temp_allocator)
	next: for raw in f.findings {
		e: Finding
		if !json_store_entry(raw, &e, context.temp_allocator) || loop_finding_check(e) != "" || len(list) >= LOOP_FINDINGS_MAX {
			json_store_skipped(path)
			continue
		}
		for g in list do if g.id == e.id {
			json_store_skipped(path)
			continue next
		}
		append(&list, e)
	}
	loop_store_set_locked(path, list[:], "")
}

// The cache becomes list: fresh (an id) is the one finding not in the cache's arena, copied into
// it; "" = none of them are (a new arena). The arena starts again once LOOP_ARENA_MAX is in use
// (a write leaves the old copy of what it changed there).
@(private = "file")
loop_store_set_locked :: proc(path: string, list: []Finding, fresh: string) {
	heap := runtime.heap_allocator()
	if !loop_store.loaded || fresh == "" || loop_store.arena.total_used > LOOP_ARENA_MAX {
		arena: virtual.Arena
		_ = virtual.arena_init_growing(&arena)
		a := virtual.arena_allocator(&arena)
		out := make([dynamic]Finding, 0, len(list), heap)
		for f in list {
			c, ok := loop_finding_clone(f, a)
			if ok do append(&out, c)
			else do json_store_skipped(path) // too deep to copy: the file's copy keeps it
		}
		if loop_store.loaded do virtual.arena_destroy(&loop_store.arena)
		delete(loop_store.findings)
		loop_store.arena = arena
		loop_store.findings = out
	} else {
		clear(&loop_store.findings)
		for f in list {
			if f.id != fresh {
				append(&loop_store.findings, f)
			} else if c, ok := loop_finding_clone(f, virtual.arena_allocator(&loop_store.arena)); ok {
				append(&loop_store.findings, c)
			}
		}
	}
	if loop_store.path != path {
		delete(loop_store.path, heap)
		loop_store.path = strings.clone(path, heap)
	}
	loop_store.loaded = true
	loop_store.version += 1
}

@(private = "file")
LOOP_ARENA_MAX :: 16 << 20

// Writes list and caches it (fresh: as loop_store_set_locked). Done findings past
// LOOP_DONE_KEEP_SECS are dropped, and more of them, oldest first, while the list is over
// LOOP_FINDINGS_MAX (adding) or the file over LOOP_FINDINGS_FILE_MAX. "" = written.
@(private = "file")
loop_store_save_locked :: proc(list: []Finding, fresh: string, adding: bool) -> string {
	now := loop_now()
	kept := make([dynamic]Finding, 0, len(list), context.temp_allocator)
	for f in list do if !(loop_finding_done(f) && now - f.updated_at > LOOP_DONE_KEEP_SECS) do append(&kept, f)
	text: string
	for {
		text = json_store_encode(Loop_Findings_File(Finding){LOOP_FINDINGS_VERSION, kept[:]})
		if text == "" do return "could not encode the findings"
		over_count := adding && len(kept) > LOOP_FINDINGS_MAX
		if !over_count && len(text) <= LOOP_FINDINGS_FILE_MAX do break
		oldest := -1
		for f, i in kept do if loop_finding_done(f) && f.id != fresh && (oldest < 0 || f.updated_at < kept[oldest].updated_at) do oldest = i
		if oldest < 0 do return over_count ? fmt.tprintf("already %d findings", LOOP_FINDINGS_MAX) : "the findings file would be over 2 MiB"
		ordered_remove(&kept, oldest)
	}
	path := loop_findings_path()
	if path == "" do return "no data folder"
	if why := json_store_write(path, text); why != "" do return why
	loop_store_set_locked(path, kept[:], fresh)
	return ""
}

// Tests: forget the cache (the next use reads the file again).
@(private = "package")
loop_store_reset_for_test :: proc() {
	sync.guard(&loop_store.mu)
	if loop_store.loaded do virtual.arena_destroy(&loop_store.arena)
	delete(loop_store.findings)
	delete(loop_store.path, runtime.heap_allocator())
	loop_store = {}
}

// ---- seeding (the 7 retro fixes; the fix_seed command) ----

Fix_Seed :: struct {
	title:        string,
	target:       Finding_Target,
	pr_url:       string, // https://github.com/<owner>/<repo>/pull/<n>
	merged_sha:   string,
	merged_at:    i64,
	probe:        Finding_Probe,
	effective_at: i64, // known: live (measured from here); 0: merged, waiting for the probe
}

// Adds a fix made before the loop (source.kind = seed): live when its effective_at is known, else
// merged waiting for its probe. A target already open, or seeded before (even with its verdict),
// is refused: seeding twice adds nothing.
loop_fix_seed :: proc(s: Fix_Seed) -> (id: string, err: string) {
	if !loop_in(LOOP_PROBE_KINDS, s.probe.kind) do return "", "the probe must be deckhand_build, merged, argv, guard_live or ledger_change"
	if s.merged_sha != "" && !loop_sha_ok(s.merged_sha) do return "", "merged_sha is not a commit"
	if s.effective_at < 0 || s.merged_at < 0 do return "", "times are Unix seconds"
	f := Finding {
		state = "merged",
		phase = s.probe.kind == "deckhand_build" ? "waiting_update" : "waiting_merge_probe",
		source = {kind = "seed"},
		title = s.title,
		target = s.target,
		fix = {kind = "pr"},
		probe = {kind = s.probe.kind, commit = s.probe.commit, argv = s.probe.argv, expect_exit = s.probe.expect_exit},
		pr = {url = s.pr_url, merged_sha = s.merged_sha, merged_at = s.merged_at},
	}
	if s.pr_url != "" {
		n, ok := loop_pr_number(s.pr_url)
		if !ok do return "", "pr_url is not a GitHub pull request"
		f.pr.number = n
	}
	if s.effective_at > 0 {
		f.state, f.phase = "live", ""
		f.effective_at = s.effective_at
		f.probe.passed = true
	}
	return loop_finding_add(f)
}

@(private = "file")
loop_sha_ok :: proc(s: string) -> bool {
	if len(s) < 7 || len(s) > 40 do return false
	for c in transmute([]u8)s do if !(c >= '0' && c <= '9' || c >= 'a' && c <= 'f') do return false
	return true
}

// https://github.com/<owner>/<repo>/pull/<n>
@(private = "file")
loop_pr_number :: proc(url: string) -> (int, bool) {
	if !strings.has_prefix(url, "https://github.com/") || len(url) > 300 do return 0, false
	rest := url[len("https://github.com/"):]
	parts := strings.split(rest, "/", context.temp_allocator)
	if len(parts) != 4 || parts[0] == "" || parts[1] == "" || parts[2] != "pull" || parts[3] == "" || len(parts[3]) > 9 do return 0, false
	n := 0
	for c in transmute([]u8)parts[3] {
		if c < '0' || c > '9' do return 0, false
		n = n * 10 + int(c - '0')
	}
	return n, n > 0
}
