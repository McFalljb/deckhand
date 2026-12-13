package core

// Loop v4's findings: one record per problem, linked to the Atlas Case it came from (or to the fix
// it was seeded from), holding the verified facts of fixing it: its PR attempts, the change seen
// live, and the measurement. Its status is derived from those facts (loop_fix_status); it is not
// stored, so it cannot disagree with them.
//
// Stored in <home_root>/loop/findings.json through json_store (0600, temp file + rename). A file
// read in full but malformed is moved aside before the next save; one with a bad entry or from a
// newer Deckhand is read as far as it goes and copied aside. I/O and size errors leave the file
// in place and block writes until the owner restores a readable file within the limit and restarts.
//
// Writes are typed operations (loop_finding_add, loop_fix_seed, loop_fix_start, loop_fix_pr, …),
// each compare-and-set on the finding's `v` under one mutex. An operation changes a detached copy;
// the whole file is then encoded and read back exactly as a restart reads it, and checked (no entry
// dropped, one open finding per target, one finding per Case or seed). Only then is it written,
// and that read-back copy becomes what readers see. A refused write changes nothing. What a finding
// is (its Case, target, seed, title, proposal) is set when it is added and never changes; the store
// owns ids, versions, times and history.
//
// A new attempt starts with nothing of the last one's: its own PR, head, CI, review and merge. A
// merge is recorded as it happened (by Deckhand or by hand) and is not "live": only an observation
// of that commit running (loop_fix_observed) says so, and the measurement belongs to that attempt.
// A revert is an attempt like a fix, for the newest merged fix not yet reverted; a failed or stopped
// one leaves things as they were, and can be tried again (up to LOOP_ATTEMPTS_MAX; past that, revert
// by hand on the Mac and end the tracking). The fix in effect is the newest merged fix that no
// revert seen live has undone, so rolling back a second fix shows the first one again. Nothing is
// inferred from what was merged later: no attempt starts while a merged revert is not yet seen live.
//
// Measurement is conservative: the before window ends by the merge, both windows stay clear of the
// other attempts' merges and wait until every merge is seen live, and a verdict other than
// inconclusive needs uses in both windows. Where that cannot be had, the owner ends the tracking
// (Untracked): neither a win nor a roll back.

import "base:runtime"
import "core:crypto"
import "core:encoding/json"
import "core:fmt"
import "core:math"
import "core:mem/virtual"
import "core:strings"
import "core:sync"
import "core:time"

LOOP_FINDINGS_MAX :: 300
LOOP_FINDINGS_FILE_MAX :: 2 << 20
LOOP_FINDINGS_VERSION :: 1 // the file's; a newer one is read as far as it goes (above)
LOOP_DONE_KEEP_SECS :: i64(180 * 86400) // Done findings older than this are pruned at the next write
LOOP_HISTORY_MAX :: 40
LOOP_ATTEMPTS_MAX :: 3 // fix attempts per finding, and revert attempts apart
LOOP_MERGE_LINES_MAX :: 400

// Derived from the facts (loop_fix_status). Done: Worked, Inconclusive_Final, Rolled_Back, Kept,
// Untracked.
Fix_Status :: enum u8 {
	Found,
	Fixing, // a fix attempt under way
	Reverting, // a revert attempt under way; the fix stays as it is
	Merged, // the fix in effect is not yet seen live
	Live, // seen live, no before window yet
	Measuring,
	Worked,
	Didnt_Help,
	Regressed,
	Inconclusive, // one more window to go
	Inconclusive_Final,
	Reverted, // the revert merged, not yet seen live
	Rolled_Back, // every merged fix reverted, and the reverts seen live
	Later,
	Not_This,
	Kept, // didn't help, and the owner keeps it
	Untracked, // the owner ended the tracking: no clean measure or live proof to be had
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

// One attempt's PR as last seen. CI and the review count only for the commit they name.
Fix_PR :: struct {
	number:               int,
	url:                  string,
	head_sha:             string, // full commit ids, here and below
	size_known:           bool,
	additions, deletions: int,
	ci, ci_sha:           string, // ci: "" | pending | success | failure
	review, review_sha:   string, // review: "" | approve | changes (the independent reviewer's)
}

Fix_Attempt :: struct {
	n:          int, // 1, 2, … on this finding
	revert:     bool,
	reverts:    string, // a revert: the merge commit it reverts
	started_at: i64,
	ended_at:   i64,
	end:        string, // "" (under way) | merged | stopped | failed | closed
	pr:         Fix_PR,
	merged_sha: string,
	merged_at:  i64, // 0: not known (a seed)
	live:       Fix_Live, // its merge seen running
	outcome:    Fix_Outcome, // a fix's measurement
}

Fix_Live :: struct {
	at:           i64, // when it was first seen live (verified: when it went live); 0: not seen
	verified:     bool, // a seed's trustworthy date, not a sighting
	how:          string,
	installed_at: i64, // 0: not recorded separately
	loaded_at:    i64, // 0: not recorded separately
	exposed_at:   i64, // 0: not recorded separately (active route / first eligible exposure)
	runtime_id:   string, // canonical non-empty runtime identity when observed
	commit_sha:   string, // full 40-hex commit seen running
}

// Optional exposure lineage passed to loop_fix_observed.
Fix_Exposure :: struct {
	installed_at: i64,
	loaded_at:    i64,
	exposed_at:   i64,
	runtime_id:   string,
}

Fix_Window :: struct {
	from, to:      i64,
	hits:          int,
	opportunities: int,
	log_ms_mean:   f64, // slow:* only: mean ln(duration_ms + 50); 0 for err/poll and centered control_pre
}

// Evidence and control measurement passed to loop_fix_verdict.
Fix_Verdict_Evidence :: struct {
	control_post:        Fix_Window,
	has_control:         bool,
	evidence_commit:     string,
	evidence_target:     string,
	runtime_id:          string,
	agent_wait_ms_delta: i64,
	owner_time_ms_delta: i64,
}

Fix_Verdict :: struct {
	verdict:               string, // worked | didnt_help | regressed | inconclusive
	why:                   string,
	post:                  Fix_Window,
	control_post:          Fix_Window,
	has_control:           bool,
	evidence_commit:       string,
	evidence_target:       string,
	runtime_id:            string,
	adjusted_delta_per_1k: f64,
	agent_wait_ms_delta:   i64,
	owner_time_ms_delta:   i64,
	at:                    i64,
}

// A second verdict only after an inconclusive first.
// repro_* tracks immediate deterministic reproduction checks, strictly separate from field outcomes.
Fix_Outcome :: struct {
	pre:           Fix_Window,
	control_pre:   Fix_Window,
	has_control:   bool,
	frozen_at:     i64,
	repro_checked: bool,
	repro_passed:  bool,
	repro_at:      i64,
	verdicts:      []Fix_Verdict,
}

Fix_Decision :: struct {
	kind:   string, // "" | later | not_this | keep | untracked
	reason: string, // not_this: LOOP_REASONS
	note:   string,
	until:  i64, // later: the date, 0 = until it grows
	at:     i64,
}

Finding_Event :: struct {
	at:   i64,
	what: string,
	by:   string,
}

Finding :: struct {
	id:         string, // f_<12 base32>
	v:          u64, // bumps on every write; operations send it back
	created_at: i64,
	updated_at: i64,
	// what it is: set when added, never changed
	case_id:    string, // the Atlas Case ("" for a seed)
	seed:       string, // the merge commit it was seeded from ("" if not a seed)
	title:      string,
	cause:      string,
	change:     string, // the proposed change
	repo:       string,
	target:     Finding_Target,
	// what happened
	attempts:   []Fix_Attempt,
	decision:   Fix_Decision,
	history:    []Finding_Event,
}

// What loop_finding_add takes from a Case.
Fix_New :: struct {
	case_id, title, cause, change, repo: string,
	target:                              Finding_Target,
}

// A fix made before the loop (one of the retro fixes).
Fix_Seed :: struct {
	title:        string,
	target:       Finding_Target,
	pr_url:       string,
	merged_sha:   string, // full
	merged_at:    i64, // 0: not known
	live_at:      i64, // a trustworthy date it went live; 0: not known (measured from when it is seen)
	how:          string, // what says it went live then
	installed_at: i64,
	loaded_at:    i64,
	exposed_at:   i64,
	runtime_id:   string,
}

@(private = "file")
LOOP_CI := []string{"", "pending", "success", "failure"}
@(private = "file")
LOOP_REVIEW := []string{"", "approve", "changes"}
@(private = "file")
LOOP_ENDS := []string{"", "merged", "stopped", "failed", "closed"}
@(private = "file")
LOOP_VERDICTS := []string{"worked", "didnt_help", "regressed", "inconclusive"}
@(private = "file")
LOOP_REASONS := []string{"not_a_problem", "already_handled", "not_worth_it", "wrong_fix", "wrong_repo"}

// ---- status ----

// The status from the facts, the owner's Later / Not this / Keep first.
loop_fix_status :: proc(f: Finding) -> Fix_Status {
	switch f.decision.kind {
	case "later":    return .Later
	case "not_this": return .Not_This
	case "keep":     return .Kept
	case "untracked": return .Untracked
	}
	return loop_fix_progress(f)
}

// The status from the attempts alone.
@(private = "file")
loop_fix_progress :: proc(f: Finding) -> Fix_Status {
	if k := loop_open_attempt(f); k >= 0 do return f.attempts[k].revert ? .Reverting : .Fixing
	last := loop_last_merged(f)
	if last < 0 do return .Found
	if f.attempts[last].revert && f.attempts[last].live.at == 0 do return .Reverted
	c := loop_fix_current(f)
	if c < 0 do return .Rolled_Back
	a := f.attempts[c]
	if a.live.at == 0 do return .Merged
	if a.outcome.frozen_at == 0 do return .Live
	vs := a.outcome.verdicts
	if len(vs) == 0 do return .Measuring
	switch vs[len(vs) - 1].verdict {
	case "worked":     return .Worked
	case "didnt_help": return .Didnt_Help
	case "regressed":  return .Regressed
	}
	return len(vs) == 1 ? .Inconclusive : .Inconclusive_Final
}

loop_finding_done :: proc(f: Finding) -> bool {
	s := loop_fix_status(f)
	return s == .Worked || s == .Inconclusive_Final || s == .Rolled_Back || s == .Kept || s == .Untracked
}

// Open: neither Done, put off nor dismissed. One open finding per target.
loop_finding_open :: proc(f: Finding) -> bool {
	s := loop_fix_status(f)
	return s != .Later && s != .Not_This && !loop_finding_done(f)
}

// "" = the attempt under way may be merged from a phone: CI passed and the reviewer approved at
// its PR's head, and its size is known and within LOOP_MERGE_LINES_MAX. Else why not. Recording a
// merge does not need this (a larger PR is merged on the Mac and tracked the same way); the merge
// command checks it again, live, at merge time.
loop_fix_merge_ready :: proc(f: Finding) -> string {
	k := loop_open_attempt(f)
	if k < 0 do return "no fix under way"
	p := f.attempts[k].pr
	if p.number == 0 || p.head_sha == "" do return "no PR yet"
	if p.ci != "success" || p.ci_sha != p.head_sha do return "CI has not passed at the PR's head"
	if p.review != "approve" || p.review_sha != p.head_sha do return "the reviewer has not approved the PR's head"
	if !p.size_known do return "the PR's size is not known"
	if p.additions > LOOP_MERGE_LINES_MAX || p.deletions > LOOP_MERGE_LINES_MAX || p.additions + p.deletions > LOOP_MERGE_LINES_MAX {
		return fmt.tprintf("over %d changed lines", LOOP_MERGE_LINES_MAX)
	}
	return ""
}

@(private = "file")
loop_open_attempt :: proc(f: Finding) -> int {
	n := len(f.attempts)
	return n > 0 && f.attempts[n - 1].end == "" ? n - 1 : -1
}

@(private = "file")
loop_last_merged :: proc(f: Finding) -> int {
	#reverse for a, i in f.attempts do if a.end == "merged" do return i
	return -1
}

// The fix in effect: the newest merged fix that no revert seen live (merged: any merged revert)
// has undone; -1: none.
@(private = "package")
loop_fix_current :: proc(f: Finding, merged := false) -> int {
	next: #reverse for a, i in f.attempts {
		if a.revert || a.end != "merged" do continue
		for r in f.attempts do if r.revert && r.end == "merged" && r.reverts == a.merged_sha && (merged || r.live.at != 0) do continue next
		return i
	}
	return -1
}

// ---- the store ----

@(private = "file")
Loop_File :: struct($E: typeid) {
	version:  int,
	findings: []E,
	seeded:   []string, // every merge commit ever seeded, kept when its finding is pruned
}

@(private = "file")
Loop_Snapshot :: struct {
	findings:   []Finding,
	seeded:     []string,
	load_error: string, // refuse writes until the history can be read
}

@(private = "file")
loop_store: struct {
	mu:      sync.Mutex,
	loaded:  bool,
	path:    string, // heap: the file the snapshot is of (tests change home_root)
	arena:   virtual.Arena, // the snapshot's
	snap:    Loop_Snapshot,
	version: u64, // bumps when the snapshot changes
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

// Bumps whenever the findings change.
loop_findings_version :: proc() -> u64 {
	sync.guard(&loop_store.mu)
	loop_store_load_locked()
	return loop_store.version
}

// Returns the findings store's load error ("" if healthy).
@(private = "package")
loop_findings_load_error :: proc(allocator := context.temp_allocator) -> string {
	sync.guard(&loop_store.mu)
	loop_store_load_locked()
	return loop_store.snap.load_error != "" ? strings.clone(loop_store.snap.load_error, allocator) : ""
}

// A copy of one finding (allocator).
loop_finding_get :: proc(id: string, allocator := context.temp_allocator) -> (Finding, bool) {
	sync.guard(&loop_store.mu)
	loop_store_load_locked()
	i := loop_find_locked(id)
	if i < 0 do return {}, false
	return loop_finding_clone(loop_store.snap.findings[i], allocator)
}

// Copies of the findings whose status is in statuses (oldest first).
loop_findings_list :: proc(statuses: bit_set[Fix_Status], allocator := context.temp_allocator) -> []Finding {
	sync.guard(&loop_store.mu)
	loop_store_load_locked()
	out := make([dynamic]Finding, 0, len(loop_store.snap.findings), allocator)
	for f in loop_store.snap.findings do if loop_fix_status(f) in statuses {
		if c, ok := loop_finding_clone(f, allocator); ok do append(&out, c)
	}
	return out[:]
}

// A native detector offer is for the whole signature, even if another
// open finding tracks only a subset. Never offer it again for a saved Case.
@(private = "package")
loop_finding_admission_error :: proc(f: Fix_New) -> string {
	if !loop_case_id_ok(f.case_id) || f.title == "" || f.change == "" || f.repo != "" ||
	   !loop_text_ok(f.title, 120) || !loop_text_ok(f.cause, 600, false) || !loop_text_ok(f.change, 2048, false) ||
	   !loop_text_ok(f.target.key, 200) || len(f.target.tools) != 1 || !loop_text_ok(f.target.tools[0], 64) {
		return "Invalid detector finding."
	}
	sync.guard(&loop_store.mu)
	loop_store_load_locked()
	if loop_store.snap.load_error != "" do return loop_store.snap.load_error
	for g in loop_store.snap.findings {
		if g.case_id == f.case_id || (g.target.key == f.target.key && loop_finding_open(g)) {
			return "A Finding already exists for this Case or detector. Refresh Findings."
		}
	}
	return ""
}

// Adds a finding for a Case. "" err = added.
loop_finding_add :: proc(f: Fix_New) -> (id: string, err: string) {
	if !loop_case_id_ok(f.case_id) do return "", "not a Case id"
	n := Finding{case_id = f.case_id, title = f.title, cause = f.cause, change = f.change, repo = f.repo, target = f.target}
	return loop_add(n, fmt.tprintf("added from %s", f.case_id))
}

// Adds a fix made before the loop: merged, and live from live_at when that is known; else it waits
// to be seen live. Each merge commit is seeded once, ever: seeding again adds nothing.
loop_fix_seed :: proc(s: Fix_Seed) -> (id: string, err: string) {
	if !loop_sha_full(s.merged_sha) do return "", "merged_sha must be a full commit"
	now := loop_now()
	if s.merged_at < 0 || s.merged_at > now do return "", "not when it merged"
	if s.live_at < 0 || s.live_at > now || s.live_at > 0 && s.live_at < s.merged_at do return "", "not when it went live"
	a := Fix_Attempt{n = 1, end = "merged", merged_sha = s.merged_sha, merged_at = s.merged_at}
	if s.pr_url != "" {
		num, ok := loop_pr_number(s.pr_url)
		if !ok do return "", "pr_url is not a GitHub pull request"
		a.pr = {number = num, url = s.pr_url}
	}
	if s.live_at > 0 {
		if s.runtime_id != "" && !loop_runtime_id_ok(s.runtime_id) do return "", "invalid runtime identity"
		live := Fix_Live{
			at = s.live_at, verified = true, how = s.how,
			installed_at = s.installed_at, loaded_at = s.loaded_at, exposed_at = s.exposed_at,
			runtime_id = s.runtime_id, commit_sha = s.merged_sha,
		}
		if !loop_live_stages_ok(s.merged_at, live, now) do return "", "exposure stages are not monotonic"
		a.live = live
	} else if s.installed_at != 0 || s.loaded_at != 0 || s.exposed_at != 0 || s.runtime_id != "" {
		return "", "exposure metadata requires live_at"
	}
	attempts := []Fix_Attempt{a}
	return loop_add(Finding{seed = s.merged_sha, title = s.title, target = s.target, attempts = attempts}, "seeded")
}

// Starts an attempt: a fix, or (revert) a revert of the newest merged fix not yet reverted. It
// starts with no PR, CI, review or merge; what is live and its measurement stay as they are.
loop_fix_start :: proc(id: string, v: u64, revert: bool, by: string) -> string {
	return loop_op(id, v, Loop_Start{revert}, by)
}

// Records the PR of the attempt under way as last seen. A different PR is a new attempt.
loop_fix_pr :: proc(id: string, v: u64, pr: Fix_PR, by: string) -> string {
	return loop_op(id, v, Loop_PR{pr}, by)
}

// Ends the attempt under way without a merge: stopped, failed or closed.
loop_fix_end :: proc(id: string, v: u64, end: string, by: string) -> string {
	return loop_op(id, v, Loop_End{end}, by)
}

// Records that the attempt under way's PR merged, at head, as sha at `at` (Deckhand's merge or one
// by hand). A head other than the one recorded clears the CI, review and size seen for that one.
loop_fix_merged :: proc(id: string, v: u64, head, sha: string, at: i64, by: string) -> string {
	return loop_op(id, v, Loop_Merged{head, sha, at}, by)
}

// Records that merge commit sha (of this finding) was seen running at `at`, and how.
loop_fix_observed :: proc(id: string, v: u64, sha: string, at: i64, how: string, by: string, exposure: Fix_Exposure = {}) -> string {
	return loop_op(id, v, Loop_Observed{sha, at, how, exposure}, by)
}

// Records an immediate deterministic reproduction check on the current merged fix. Kept strictly
// separate from the field outcome: passing repro never marks a fix Worked.
loop_fix_repro :: proc(id: string, v: u64, passed: bool, at: i64, by: string) -> string {
	return loop_op(id, v, Loop_Repro{passed, at}, by)
}

// Freezes the before window of the fix in effect, once it is live: it ends before the fix could have
// been live. Optionally freezes a matched untreated control before window alongside it.
loop_fix_baseline :: proc(id: string, v: u64, pre: Fix_Window, by: string, control_pre: Fix_Window = {}, has_control := false) -> string {
	return loop_op(id, v, Loop_Baseline{pre, control_pre, has_control}, by)
}

// Records a verdict on the fix in effect, over an after window; an inconclusive first one gets one
// more window. Non-inconclusive verdicts require matched control, exposure lineage, and a
// control-adjusted difference-in-differences result supporting the claimed verdict.
loop_fix_verdict :: proc(id: string, v: u64, verdict, why: string, post: Fix_Window, by: string, evidence: Fix_Verdict_Evidence = {}) -> string {
	return loop_op(id, v, Loop_Verdict{verdict, why, post, evidence}, by)
}

// The owner's decision: later (until a date, or 0: until it grows), not_this (a reason), keep (it
// didn't help, and stays), untracked (end the tracking of a merge with no clean measure or live
// proof), or "" (Restore).
loop_fix_decide :: proc(id: string, v: u64, kind, reason, note: string, until: i64, by: string) -> string {
	return loop_op(id, v, Loop_Decide{kind, reason, note, until}, by)
}

@(private = "file") Loop_Start :: struct {revert: bool}
@(private = "file") Loop_PR :: struct {pr: Fix_PR}
@(private = "file") Loop_End :: struct {end: string}
@(private = "file") Loop_Merged :: struct {head, sha: string, at: i64}
@(private = "file") Loop_Observed :: struct {sha: string, at: i64, how: string, exposure: Fix_Exposure}
@(private = "file") Loop_Repro :: struct {passed: bool, at: i64}
@(private = "file") Loop_Baseline :: struct {pre, control_pre: Fix_Window, has_control: bool}
@(private = "file") Loop_Verdict :: struct {verdict, why: string, post: Fix_Window, evidence: Fix_Verdict_Evidence}
@(private = "file") Loop_Decide :: struct {kind, reason, note: string, until: i64}
@(private = "file") Loop_Op :: union {Loop_Start, Loop_PR, Loop_End, Loop_Merged, Loop_Observed, Loop_Repro, Loop_Baseline, Loop_Verdict, Loop_Decide}

@(private = "file")
loop_add :: proc(n: Finding, what: string) -> (id: string, err: string) {
	sync.guard(&loop_store.mu)
	loop_store_load_locked()
	n := n
	snap := loop_store.snap
	if snap.load_error != "" do return "", snap.load_error
	seeded := snap.seeded
	if n.seed != "" {
		for s in snap.seeded do if s == n.seed {
			for g in snap.findings do if g.seed == n.seed do return "", fmt.tprintf("already seeded (%s)", g.id)
			return "", "already seeded"
		}
		// admission stops at the cap; a restart keeps every seeded commit it reads (loop_entries)
		if len(seeded) >= LOOP_FINDINGS_MAX do return "", fmt.tprintf("already %d seeded commits", LOOP_FINDINGS_MAX)
		list := make([]string, len(seeded) + 1, context.temp_allocator)
		copy(list, seeded)
		list[len(seeded)] = n.seed
		seeded = list
	}
	now := loop_now()
	n.id = loop_new_id()
	n.v = 1
	n.created_at, n.updated_at = now, now
	n.history = nil
	loop_log(&n, now, what, "core")
	list := make([]Finding, len(snap.findings) + 1, context.temp_allocator)
	copy(list, snap.findings)
	list[len(snap.findings)] = n
	if why := loop_commit_locked(list, seeded, n.id, true); why != "" do return "", why
	return strings.clone(n.id, context.temp_allocator), ""
}

@(private = "file")
loop_op :: proc(id: string, v: u64, op: Loop_Op, by: string) -> string {
	sync.guard(&loop_store.mu)
	loop_store_load_locked()
	if loop_store.snap.load_error != "" do return loop_store.snap.load_error
	i := loop_find_locked(id)
	if i < 0 do return "no such fix"
	old := loop_store.snap.findings[i]
	if old.v != v do return "changed since you looked"
	n, ok := loop_finding_clone(old, context.temp_allocator) // detached: nothing below reaches the snapshot
	if !ok do return "the finding cannot be read"
	now := loop_now()
	what, why := loop_apply(&n, op, now)
	if why != "" do return why
	n.v = old.v + 1
	n.updated_at = now
	loop_log(&n, now, what, by)
	list := make([]Finding, len(loop_store.snap.findings), context.temp_allocator)
	copy(list, loop_store.snap.findings)
	list[i] = n
	why = loop_commit_locked(list, loop_store.snap.seeded, n.id, false)
	when ODIN_TEST do if why == "" do assert(n.v > old.v)
	if strings.has_prefix(why, "already a finding for") {
		// one open finding per target: the other one goes first
		st, is_start := op.(Loop_Start)
		why = strings.concatenate({why, ": put that one off or resolve it first", is_start && st.revert ? ", or revert by hand on the Mac" : ""}, context.temp_allocator)
	}
	return why
}

// Applies op to n (a detached copy): (what happened, for history; "" or why not).
@(private = "file")
loop_apply :: proc(n: ^Finding, op: Loop_Op, now: i64) -> (what: string, why: string) {
	k := loop_open_attempt(n^)
	switch o in op {
	case Loop_Start:
		if k >= 0 do return "", "a fix is already under way"
		if n.decision.kind != "" do return "", "it is put off or decided: restore it first"
		for b in n.attempts do if b.revert && b.end == "merged" && b.live.at == 0 do return "", "a revert has merged but is not seen live yet"
		a := Fix_Attempt{n = len(n.attempts) + 1, revert = o.revert, started_at = now}
		if o.revert {
			c := loop_fix_current(n^, merged = true)
			if c < 0 do return "", "nothing merged to revert"
			a.reverts = n.attempts[c].merged_sha
		}
		tries := 0
		for b in n.attempts do if b.revert == o.revert do tries += 1
		if tries >= LOOP_ATTEMPTS_MAX do return "", fmt.tprintf("tried %d times already", tries)
		list := make([]Fix_Attempt, len(n.attempts) + 1, context.temp_allocator)
		copy(list, n.attempts)
		list[len(n.attempts)] = a
		n.attempts = list
		return o.revert ? fmt.tprintf("revert %d started (of %s)", a.n, a.reverts[:12]) : fmt.tprintf("fix %d started", a.n), ""
	case Loop_PR:
		if k < 0 do return "", "no fix under way"
		a := &n.attempts[k]
		p := o.pr
		if p.number <= 0 do return "", "no PR number"
		if a.pr.number != 0 && a.pr.number != p.number do return "", "a new PR is a new attempt"
		if p.url != "" {
			if num, ok := loop_pr_number(p.url); !ok || num != p.number do return "", "the url is not that PR's"
		}
		if !loop_sha_full(p.head_sha) do return "", "the PR's head is not a full commit"
		if p.ci_sha != "" && !loop_sha_full(p.ci_sha) || p.review_sha != "" && !loop_sha_full(p.review_sha) do return "", "CI or the review is not for a full commit"
		if !loop_in(LOOP_CI, p.ci) || !loop_in(LOOP_REVIEW, p.review) do return "", "not a CI or review result"
		if p.additions < 0 || p.deletions < 0 || !p.size_known && p.additions + p.deletions != 0 do return "", "not a PR size"
		a.pr = p
		return fmt.tprintf("PR #%d at %s: CI %s, review %s", p.number, p.head_sha[:12], loop_or(p.ci, "-"), loop_or(p.review, "-")), ""
	case Loop_End:
		if k < 0 do return "", "no fix under way"
		if o.end != "stopped" && o.end != "failed" && o.end != "closed" do return "", "an attempt ends stopped, failed or closed"
		n.attempts[k].end, n.attempts[k].ended_at = o.end, now
		return fmt.tprintf("%s %d %s", n.attempts[k].revert ? "revert" : "fix", n.attempts[k].n, o.end), ""
	case Loop_Merged:
		if k < 0 do return "", "no fix under way"
		a := &n.attempts[k]
		if a.pr.number == 0 do return "", "no PR recorded"
		if !loop_sha_full(o.sha) || !loop_sha_full(o.head) do return "", "the merge is not a full commit"
		if o.at <= 0 || o.at > now || o.at < a.started_at do return "", "not when it merged"
		for b in n.attempts do if b.merged_sha == o.sha || b.reverts == o.sha do return "", "that commit is already recorded"
		if o.head != a.pr.head_sha do a.pr = {number = a.pr.number, url = a.pr.url, head_sha = o.head} // nothing seen at that head
		a.merged_sha, a.merged_at, a.end, a.ended_at = o.sha, o.at, "merged", now
		return fmt.tprintf("%s %d merged as %s", a.revert ? "revert" : "fix", a.n, o.sha[:12]), ""
	case Loop_Observed:
		if !loop_sha_full(o.sha) do return "", "not a full commit"
		j := -1
		for b, i in n.attempts do if b.end == "merged" && b.merged_sha == o.sha do j = i
		if j < 0 do return "", "that commit is not a merge of this fix"
		b := &n.attempts[j]
		if b.live.at != 0 do return "", "already seen live"
		if o.at <= 0 || o.at > now || o.at < b.merged_at do return "", "not when it was seen live"
		if o.exposure.runtime_id != "" && !loop_runtime_id_ok(o.exposure.runtime_id) do return "", "invalid runtime identity"
		live := Fix_Live{
			at = o.at, how = o.how,
			installed_at = o.exposure.installed_at, loaded_at = o.exposure.loaded_at, exposed_at = o.exposure.exposed_at,
			runtime_id = o.exposure.runtime_id, commit_sha = o.sha,
		}
		if !loop_live_stages_ok(b.merged_at, live, now) do return "", "exposure stages are not monotonic"
		b.live = live
		return fmt.tprintf("%s live (%s)", o.sha[:12], o.how), ""
	case Loop_Repro:
		c := loop_fix_current(n^)
		if c < 0 do return "", "no merged fix to reproduce"
		if last := loop_last_merged(n^); last >= 0 && n.attempts[last].revert && n.attempts[last].live.at == 0 {
			return "", "a revert has merged but is not seen live yet"
		}
		a := &n.attempts[c]
		if o.at <= 0 || o.at > now || (a.merged_at > 0 && o.at < a.merged_at) do return "", "not when the reproduction check ran"
		if a.outcome.repro_checked && o.at < a.outcome.repro_at do return "", "reproduction check time went backwards"
		a.outcome.repro_checked = true
		a.outcome.repro_passed = o.passed
		a.outcome.repro_at = o.at
		return o.passed ? "reproduction check passed" : "reproduction check failed", ""
	case Loop_Baseline:
		c := loop_fix_current(n^)
		if c < 0 || n.attempts[c].live.at == 0 do return "", "no fix is live"
		a := &n.attempts[c]
		if a.outcome.frozen_at != 0 do return "", "the before window is already frozen"
		if w := loop_settled(n^); w != "" do return "", w
		// it could have gone live from its merge on; a seed's verified date only stands in for an unknown merge time
		end := loop_pre_upper_bound(a.merged_at, a.live)
		if end <= 0 do return "", "no clean before window: when it went live is not known"
		is_slow := loop_target_is_slow(n.target.key)
		lo, _ := loop_quiet(n^, c)
		w := o.pre
		if w.from < lo do return "", "the before window must not reach back to another attempt's merge"
		if w.from < 0 || w.to <= w.from || w.to > end || w.hits < 0 || w.opportunities < 0 || w.hits > w.opportunities {
			return "", "the before window must end before it could have been live"
		}
		if !loop_window_log_ok(w, is_slow, false) do return "", "invalid window log latency"
		if o.has_control {
			cw := o.control_pre
			if cw.from != w.from || cw.to != w.to do return "", "control before window must match treated before window"
			if cw.hits < 0 || cw.opportunities < 0 || cw.hits > cw.opportunities do return "", "invalid control window counts"
			if !loop_window_log_ok(cw, is_slow, true, true) do return "", "invalid control window log latency"
		} else if o.control_pre != {} {
			return "", "control_pre requires has_control"
		}
		// Preserve immediate reproduction check facts recorded before baseline freeze.
		a.outcome.pre = w
		a.outcome.control_pre = o.control_pre
		a.outcome.has_control = o.has_control
		a.outcome.frozen_at = now
		if is_slow && w.opportunities > 0 {
			return fmt.tprintf("before window frozen: %.0fms mean in %d", max(0.0, math.exp(w.log_ms_mean) - LOOP_SLOW_LOG_FLOOR_MS), w.opportunities), ""
		}
		return fmt.tprintf("before window frozen: %d in %d", w.hits, w.opportunities), ""
	case Loop_Verdict:
		c := loop_fix_current(n^)
		if c < 0 || n.attempts[c].outcome.frozen_at == 0 do return "", "the before window is not frozen"
		a := &n.attempts[c]
		vs := a.outcome.verdicts
		if len(vs) == 2 || len(vs) == 1 && vs[0].verdict != "inconclusive" do return "", "already judged"
		if !loop_in(LOOP_VERDICTS, o.verdict) do return "", "not a verdict"
		if w := loop_settled(n^); w != "" do return "", w
		if now <= 0 do return "", "independent observation clock required"
		is_slow := loop_target_is_slow(n.target.key)
		from := len(vs) == 1 ? vs[0].post.to : max(a.live.at, a.live.installed_at, a.live.loaded_at, a.live.exposed_at)
		_, hi := loop_quiet(n^, c)
		w := o.post
		if a.live.at <= 0 || w.from < from || w.to <= w.from || w.to > now || w.hits < 0 || w.opportunities < 0 || w.hits > w.opportunities {
			return "", "the after window must follow it going live (and the last window), and be over"
		}
		if w.to > hi do return "", "the after window must end before another attempt's merge"
		if !loop_window_log_ok(w, is_slow, false) do return "", "invalid window log latency"
		ev_in := o.evidence
		if ev_in.has_control {
			if !a.outcome.has_control do return "", "control before window is not frozen"
			cw := ev_in.control_post
			if cw.from != w.from || cw.to != w.to do return "", "control after window must match treated after window"
			if cw.hits < 0 || cw.opportunities < 0 || cw.hits > cw.opportunities do return "", "invalid control window counts"
			if !loop_window_log_ok(cw, is_slow, true, false) do return "", "invalid control window log latency"
		} else if ev_in.control_post != {} {
			return "", "control_post requires has_control"
		}
		if ev_in.evidence_commit != "" && (!loop_sha_full(ev_in.evidence_commit) || ev_in.evidence_commit != a.merged_sha) {
			return "", "evidence commit must match the merged commit"
		}
		if ev_in.evidence_target != "" && ev_in.evidence_target != n.target.key {
			return "", "evidence belongs to another issue"
		}
		if ev_in.runtime_id != "" {
			if !loop_runtime_id_ok(ev_in.runtime_id) do return "", "non-empty canonical runtime identity required"
			if a.live.runtime_id != "" && ev_in.runtime_id != a.live.runtime_id do return "", "runtime identity does not match live observation"
		}
		eval, refusal := loop_outcome_check_verdict(Loop_Outcome_Input{
			finding_target_key = n.target.key,
			merged_sha = a.merged_sha,
			merged_at = a.merged_at,
			live = a.live,
			pre = a.outcome.pre,
			post = w,
			control_pre = a.outcome.control_pre,
			control_post = ev_in.control_post,
			has_control = a.outcome.has_control && ev_in.has_control,
			evidence_commit = ev_in.evidence_commit,
			evidence_target = ev_in.evidence_target,
			runtime_id = ev_in.runtime_id,
			now = now,
			prior_post_to = len(vs) == 1 ? vs[0].post.to : 0,
			agent_wait_ms_delta = ev_in.agent_wait_ms_delta,
			owner_time_ms_delta = ev_in.owner_time_ms_delta,
		}, o.verdict)
		if refusal != "" do return "", refusal
		list := make([]Fix_Verdict, len(vs) + 1, context.temp_allocator)
		copy(list, vs)
		list[len(vs)] = {
			verdict = o.verdict,
			why = o.why,
			post = w,
			control_post = ev_in.control_post,
			has_control = ev_in.has_control,
			evidence_commit = ev_in.evidence_commit,
			evidence_target = ev_in.evidence_target,
			runtime_id = ev_in.runtime_id,
			adjusted_delta_per_1k = eval.has_diff ? eval.diff_per_1k : 0,
			agent_wait_ms_delta = ev_in.agent_wait_ms_delta,
			owner_time_ms_delta = ev_in.owner_time_ms_delta,
			at = now,
		}
		a.outcome.verdicts = list
		return fmt.tprintf("judged %s", o.verdict), ""
	case Loop_Decide:
		if k >= 0 do return "", "a fix is under way: stop it first"
		s, d := loop_fix_progress(n^), n.decision.kind
		switch o.kind {
		case "later":
			if d != "" || s != .Found && s != .Didnt_Help && s != .Regressed do return "", "cannot put this off"
			if o.until < 0 do return "", "not a date"
		case "not_this":
			if d != "" && d != "later" || s != .Found && s != .Didnt_Help && s != .Regressed do return "", "cannot dismiss this"
			if !loop_in(LOOP_REASONS, o.reason) do return "", "not a reason"
		case "keep":
			if d != "" || s != .Didnt_Help && s != .Regressed do return "", "nothing to keep"
		case "untracked":
			if d != "" || !loop_untrackable(s) do return "", "nothing to stop tracking"
		case "":
			if d != "later" && d != "not_this" && d != "untracked" do return "", "nothing to restore"
		case:
			return "", "not a decision"
		}
		n.decision = o.kind == "" ? Fix_Decision{} : Fix_Decision{kind = o.kind, reason = o.reason, note = o.note, until = o.until, at = now}
		return o.kind == "" ? "restored" : strings.concatenate({o.kind, o.reason == "" ? "" : ": ", o.reason}, context.temp_allocator), ""
	}
	return "", "not an operation"
}

@(private = "file")
loop_or :: proc(s, dflt: string) -> string {return s == "" ? dflt : s}

// Adds a history entry (the oldest dropped past LOOP_HISTORY_MAX).
@(private = "file")
loop_log :: proc(n: ^Finding, now: i64, what, by: string) {
	start := max(0, len(n.history) + 1 - LOOP_HISTORY_MAX)
	list := make([]Finding_Event, len(n.history) - start + 1, context.temp_allocator)
	copy(list, n.history[start:])
	list[len(list) - 1] = {at = now, what = what, by = by}
	n.history = list
}

@(private = "file")
loop_find_locked :: proc(id: string) -> int {
	for f, i in loop_store.snap.findings do if f.id == id do return i
	return -1
}

// Writes list (with the seeded commits) and makes it, as read back, the snapshot. The changed
// finding is checked first, so nothing unbounded is encoded. Done findings past
// LOOP_DONE_KEEP_SECS are dropped, and (adding) the oldest Done one while the list is over
// LOOP_FINDINGS_MAX; changed is never dropped. A file that would be over LOOP_FINDINGS_FILE_MAX is
// refused. "" = written; else nothing changed.
@(private = "file")
loop_commit_locked :: proc(list: []Finding, seeded: []string, changed: string, adding: bool) -> string {
	for f in list do if f.id == changed {
		if w := loop_check(f); w != "" do return w
		if !loop_decision_ok(f) do return "a decision beside work under way"
	}
	now := loop_now()
	kept := make([dynamic]Finding, 0, len(list), context.temp_allocator)
	for f in list do if f.id == changed || !(loop_finding_done(f) && now - f.updated_at > LOOP_DONE_KEEP_SECS) do append(&kept, f)
	for adding && len(kept) > LOOP_FINDINGS_MAX {
		oldest := -1
		for f, i in kept do if f.id != changed && loop_finding_done(f) && (oldest < 0 || f.updated_at < kept[oldest].updated_at) do oldest = i
		if oldest < 0 do return fmt.tprintf("already %d findings", LOOP_FINDINGS_MAX)
		ordered_remove(&kept, oldest)
	}
	text := json_store_encode(Loop_File(Finding){LOOP_FINDINGS_VERSION, kept[:], seeded})
	if text == "" do return "could not encode the findings"
	if len(text) > LOOP_FINDINGS_FILE_MAX do return "the findings file would be over 2 MiB"
	// read it back as a restart would: nothing may be dropped, and the checks run on what was read
	raw: Loop_File(json.Value)
	if !json_store_decode(text, &raw, context.temp_allocator) do return "the finding cannot be stored"
	arena: virtual.Arena
	if virtual.arena_init_growing(&arena) != nil do return "out of memory"
	snap, why, skipped := loop_entries(raw, virtual.arena_allocator(&arena), changed)
	if !skipped && (len(snap.findings) != len(kept) || len(snap.seeded) != len(seeded)) do why = "the finding cannot be stored"
	path := loop_findings_path()
	if why == "" && path == "" do why = "no data folder"
	if why == "" do why = json_store_write(path, text)
	if why != "" {
		virtual.arena_destroy(&arena)
		return why
	}
	loop_store_publish_locked(path, arena, snap)
	return ""
}

// "" = e may stand beside the findings in list: its own id, Case and seed, and (open) the only open
// one for its target. The message names the other finding, or e if that one is changed.
@(private = "file")
loop_conflict :: proc(list: []Finding, e: Finding, changed: string) -> string {
	open := loop_finding_open(e)
	for g in list {
		other := g.id == changed ? e.id : g.id
		switch {
		case g.id == e.id:
			return "two findings with one id"
		case e.case_id != "" && g.case_id == e.case_id:
			return fmt.tprintf("already a finding for this Case (%s)", other)
		case e.seed != "" && g.seed == e.seed:
			return fmt.tprintf("already seeded (%s)", other)
		case open && loop_finding_open(g) && g.target.key == e.target.key && g.target.filters == e.target.filters:
			return fmt.tprintf("already a finding for %s (%s)", e.target.key, other)
		}
	}
	return ""
}

// A decision only where the operations allow one: nothing under way; Keep once it didn't help;
// Later and Not this while found or after it didn't help.
@(private = "file")
loop_decision_ok :: proc(f: Finding) -> bool {
	if f.decision.kind == "" do return true
	if loop_open_attempt(f) >= 0 do return false
	p := loop_fix_progress(f)
	switch f.decision.kind {
	case "keep":      return p == .Didnt_Help || p == .Regressed
	case "untracked": return loop_untrackable(p)
	}
	return p == .Found || p == .Didnt_Help || p == .Regressed
}

// Waiting on a merge to be seen live or on a measure: what the owner may stop tracking.
@(private = "file")
loop_untrackable :: proc(p: Fix_Status) -> bool {
	return p == .Merged || p == .Live || p == .Measuring || p == .Inconclusive || p == .Reverted
}

// "" = every merge on the finding is seen live (so no window spans one that may or may not be).
@(private = "file")
loop_settled :: proc(f: Finding) -> string {
	for a in f.attempts do if a.end == "merged" && a.live.at == 0 do return "another merge is not seen live yet"
	return ""
}

// The span attempt c's windows must stay in: after the other attempts merged before it were seen
// live, and before those merged after it merged (in the same second: by attempt order).
@(private = "file")
loop_quiet :: proc(f: Finding, c: int) -> (lo, hi: i64) {
	hi = max(i64)
	m := f.attempts[c].merged_at
	for a, i in f.attempts do if i != c && a.end == "merged" {
		if a.merged_at < m || a.merged_at == m && i < c do lo = max(lo, a.merged_at, a.live.at)
		else do hi = min(hi, a.merged_at)
	}
	return
}

// A raw entry no finding could be: a list longer than any a finding has, or deeper. Checked before
// the typed decode, so such an entry costs nothing more than its parse.
@(private = "file")
loop_raw_ok :: proc(v: json.Value, depth := 0) -> bool {
	if depth > 8 do return false
	#partial switch x in v {
	case json.Array:
		if len(x) > LOOP_HISTORY_MAX do return false
		for y in x do if !loop_raw_ok(y, depth + 1) do return false
	case json.Object:
		for _, y in x do if !loop_raw_ok(y, depth + 1) do return false
	}
	return true
}

// The file's entries that are findings, as a restart reads them and as a write is checked (copies
// in allocator): each bounded before its typed decode, checked, and free of conflicts with the ones
// before it (the first kept). A decision beside work under way is dropped, the work kept; a seeded
// finding missing from `seeded` is added to it. why is the first problem; skipped if anything was
// dropped or mended (so a load keeps the file aside, and a write is refused). The lists are sized by
// the caps, not by the file's count.
@(private = "file")
loop_entries :: proc(raw: Loop_File(json.Value), allocator: runtime.Allocator, changed := "") -> (snap: Loop_Snapshot, why: string, skipped: bool) {
	note :: proc(why: ^string, skipped: ^bool, w: string) {
		if why^ == "" do why^ = w
		skipped^ = true
	}
	// every valid seeded commit is kept, whatever their number (the file's 2 MiB bounds them), so
	// nothing old is lost and a repaired ledger past the admission cap does not refuse other writes
	seen := make(map[string]bool, allocator = context.temp_allocator)
	seeds := make([dynamic]string, context.temp_allocator)
	for s in raw.seeded {
		if !loop_sha_full(s) || seen[s] {
			note(&why, &skipped, "not a seeded commit")
			continue
		}
		seen[s] = true
		append(&seeds, s)
	}
	list := make([dynamic]Finding, 0, min(len(raw.findings), LOOP_FINDINGS_MAX), context.temp_allocator)
	for r in raw.findings {
		e: Finding
		w := ""
		switch {
		case len(list) >= LOOP_FINDINGS_MAX: w = fmt.tprintf("already %d findings", LOOP_FINDINGS_MAX)
		case !loop_raw_ok(r) || !json_store_entry(r, &e, context.temp_allocator): w = "the finding cannot be stored"
		case: w = loop_check(e)
		}
		if w == "" && !loop_decision_ok(e) {
			e.decision = {}
			note(&why, &skipped, "a decision beside work under way")
		}
		if w == "" do w = loop_conflict(list[:], e, changed)
		if w != "" {
			note(&why, &skipped, w)
			continue
		}
		if e.seed != "" && !seen[e.seed] {
			seen[e.seed] = true
			append(&seeds, e.seed)
			note(&why, &skipped, "a seeded finding missing from the seeded list")
		}
		append(&list, e)
	}
	// only what was kept reaches allocator (a dropped entry leaves nothing behind)
	snap.findings = make([]Finding, len(list), allocator)
	for f, i in list do snap.findings[i], _ = loop_finding_clone(f, allocator)
	snap.seeded = make([]string, len(seeds), allocator)
	for s, i in seeds do snap.seeded[i] = strings.clone(s, allocator)
	return snap, why, skipped
}

// Reads the file once per path (the first use, or home_root changed).
@(private = "file")
loop_store_load_locked :: proc() {
	path := loop_findings_path()
	if loop_store.loaded && loop_store.path == path do return
	raw: Loop_File(json.Value)
	read_error: Json_Read_Error
	got := json_store_load(path, &raw, LOOP_FINDINGS_FILE_MAX, nofollow = true, allocator = context.temp_allocator, read_error = &read_error)
	if got == .Ok && raw.version > LOOP_FINDINGS_VERSION {
		log_ln("Deckhand:", path, "is from a newer Deckhand: read as far as it goes, kept as it is")
		json_store_skipped(path)
	}
	arena: virtual.Arena
	_ = virtual.arena_init_growing(&arena)
	if read_error != .None {
		// The history may be valid: never replace it with a fresh seed ledger.
		why := "cannot read findings.json; restore access to a regular file and restart Deckhand"
		if read_error == .Too_Large do why = "findings.json exceeds 2 MiB; restore a copy within the limit and restart Deckhand"
		log_ln("Deckhand:", why)
		loop_store_publish_locked(path, arena, {load_error = why})
		return
	}
	snap, _, skipped := loop_entries(raw, virtual.arena_allocator(&arena))
	if skipped do json_store_skipped(path) // kept aside before the next save
	loop_store_publish_locked(path, arena, snap)
}

@(private = "file")
loop_store_publish_locked :: proc(path: string, arena: virtual.Arena, snap: Loop_Snapshot) {
	heap := runtime.heap_allocator()
	if loop_store.loaded do virtual.arena_destroy(&loop_store.arena)
	loop_store.arena = arena
	loop_store.snap = snap
	if loop_store.path != path {
		delete(loop_store.path, heap)
		loop_store.path = strings.clone(path, heap)
	}
	loop_store.loaded = true
	loop_store.version += 1
}

// Check the published snapshot, not the input file (which may have needed repairs).
// A recovered PR URL is untrusted: only the link exposed to the owner must be canonical.
@(private = "package")
loop_findings_check :: proc() -> string {
	sync.guard(&loop_store.mu)
	loop_store_load_locked()
	snap := loop_store.snap
	if snap.load_error != "" do return snap.load_error
	if len(snap.findings) > LOOP_FINDINGS_MAX do return "too many findings"
	seeds := make(map[string]bool, context.temp_allocator)
	for s in snap.seeded {
		if !loop_sha_full(s) || seeds[s] do return "invalid or duplicate seed"
		seeds[s] = true
	}
	for f, i in snap.findings {
		if why := loop_check(f); why != "" do return why
		if !loop_decision_ok(f) do return "decision conflicts with progress"
		if f.seed != "" && !seeds[f.seed] do return "missing seed"
		if why := loop_conflict(snap.findings[:i], f, ""); why != "" do return why
		for a in loop_finding_wire(snap.findings, i).attempts {
			if a.pr.url != "" && loop_pr_diff_url(a.pr.url, a.pr.number) == "" do return "unsafe PR link"
		}
	}
	return ""
}

// Tests: forget the snapshot (the next use reads the file again).
@(private = "package")
loop_store_reset_for_test :: proc() {
	sync.guard(&loop_store.mu)
	if loop_store.loaded do virtual.arena_destroy(&loop_store.arena)
	delete(loop_store.path, runtime.heap_allocator())
	loop_store = {}
}

// ---- checks, ids, copies ----

@(private = "file")
loop_in :: proc(list: []string, s: string) -> bool {
	for x in list do if x == s do return true
	return false
}

@(private = "file")
loop_text_ok :: proc(s: string, max_len: int, one_line := true) -> bool {
	if len(s) > max_len do return false
	for c in transmute([]u8)s do if (c < 0x20 && (one_line || c != '\n')) || c == 0x7f do return false
	return true
}

// "" = f may be stored (and is read from the file), else why not: its bounds, and facts that agree
// with each other.
@(private = "package")
loop_check :: proc(f: Finding) -> string {
	if !loop_id_ok(f.id) do return "not a finding id"
	if f.v == 0 do return "missing finding version"
	if f.title == "" || !loop_text_ok(f.title, 120) do return "the title must be one line of at most 120 bytes"
	if !loop_text_ok(f.cause, 600, false) || !loop_text_ok(f.change, 2048, false) do return "the cause or the change is too long"
	if !loop_text_ok(f.repo, 100) do return "the repo must be one short line"
	if f.case_id != "" && !loop_case_id_ok(f.case_id) do return "not a Case id"
	if f.seed != "" && !loop_sha_full(f.seed) do return "the seed is not a full commit"
	t := f.target
	if t.key == "" || !loop_text_ok(t.key, 200) do return "the target key must be one line of at most 200 bytes"
	if !loop_text_ok(t.filters.harness, 64) || !loop_text_ok(t.filters.role, 64) || len(t.tools) > 16 do return "the target's filters or tools are too long"
	for x in t.tools do if !loop_text_ok(x, 64) do return "the target's filters or tools are too long"
	is_slow := loop_target_is_slow(f.target.key)
	fixes, reverts := 0, 0
	for a, i in f.attempts {
		if a.n != i + 1 || a.end == "" && i != len(f.attempts) - 1 || !loop_in(LOOP_ENDS, a.end) do return "the attempts are out of order"
		if a.revert do reverts += 1
		else do fixes += 1
		if (a.end == "merged") != (a.merged_sha != "") || a.revert != (a.reverts != "") || a.live.at != 0 && a.end != "merged" do return "an attempt's facts disagree"
		if a.live.at < 0 || !loop_text_ok(a.live.how, 120) do return "how it was seen live must be one line of at most 120 bytes"
		if a.live.at == 0 && (a.live.verified || a.live.how != "" || a.live.installed_at != 0 || a.live.loaded_at != 0 || a.live.exposed_at != 0 || a.live.runtime_id != "" || a.live.commit_sha != "") {
			return "live exposure metadata without live sighting"
		}
		if !loop_live_stages_ok(a.merged_at, a.live) do return "exposure stages out of order"
		if a.live.runtime_id != "" && !loop_runtime_id_ok(a.live.runtime_id) do return "invalid live runtime_id"
		if a.live.commit_sha != "" && (!loop_sha_full(a.live.commit_sha) || a.live.commit_sha != a.merged_sha) do return "live commit does not match merged commit"
		vs := a.outcome.verdicts
		if len(vs) > 2 || len(vs) > 0 && a.outcome.frozen_at == 0 || a.outcome.frozen_at < 0 {
			return "not an outcome"
		}
		if a.outcome.frozen_at != 0 && (a.end != "merged" || a.live.at == 0) {
			return "not an outcome"
		}
		if a.revert && (a.outcome.frozen_at != 0 || a.outcome.repro_checked || a.outcome.repro_passed || a.outcome.repro_at != 0 || a.outcome.has_control || len(vs) > 0) {
			return "not an outcome"
		}
		if !a.outcome.repro_checked && (a.outcome.repro_passed || a.outcome.repro_at != 0) do return "invalid reproduction state"
		if a.outcome.repro_checked && (a.outcome.repro_at <= 0 || a.end != "merged") do return "invalid reproduction state"
		attempt_modern := a.outcome.has_control || a.outcome.repro_checked ||
			a.outcome.pre.log_ms_mean != 0 || a.outcome.control_pre.log_ms_mean != 0 ||
			a.live.runtime_id != "" || a.live.commit_sha != "" ||
			a.live.installed_at != 0 || a.live.loaded_at != 0 || a.live.exposed_at != 0
		if a.outcome.frozen_at != 0 && attempt_modern {
			pre_end := loop_pre_upper_bound(a.merged_at, a.live)
			if pre_end <= 0 || a.outcome.pre.from < 0 || a.outcome.pre.to <= a.outcome.pre.from || a.outcome.pre.to > pre_end {
				return "the before window must end before it could have been live"
			}
		}
		if a.outcome.pre.hits < 0 || a.outcome.pre.opportunities < 0 || a.outcome.pre.hits > a.outcome.pre.opportunities do return "invalid window counts"
		if !loop_window_log_ok(a.outcome.pre, is_slow, false, false, !attempt_modern) do return "invalid window log latency"
		if !a.outcome.has_control && a.outcome.control_pre != {} do return "control_pre without has_control"
		if a.outcome.has_control {
			if a.outcome.frozen_at == 0 do return "not an outcome"
			cp := a.outcome.control_pre
			if cp.from != a.outcome.pre.from || cp.to != a.outcome.pre.to || cp.hits < 0 || cp.opportunities < 0 || cp.hits > cp.opportunities {
				return "invalid control before window"
			}
			if !loop_window_log_ok(cp, is_slow, true, true) do return "invalid control before window"
		}
		if len(vs) == 2 && vs[0].verdict != "inconclusive" do return "second verdict after final verdict"
		for x, vi in vs {
			if !loop_in(LOOP_VERDICTS, x.verdict) || !loop_text_ok(x.why, 300, false) do return "not a verdict"
			if x.post.hits < 0 || x.post.opportunities < 0 || x.post.hits > x.post.opportunities do return "invalid window counts"
			if math.is_nan(x.adjusted_delta_per_1k) || math.is_inf(x.adjusted_delta_per_1k, 0) do return "invalid verdict delta"
			has_modern := attempt_modern || x.verdict == "regressed" ||
				x.has_control || x.post.log_ms_mean != 0 || x.control_post.log_ms_mean != 0 ||
				x.evidence_commit != "" || x.evidence_target != "" || x.runtime_id != "" ||
				x.agent_wait_ms_delta != 0 || x.owner_time_ms_delta != 0
			if !loop_window_log_ok(x.post, is_slow, false, false, !has_modern) do return "invalid window log latency"
			if !x.has_control && (x.control_post != {} || x.adjusted_delta_per_1k != 0) do return "control_post without has_control"
			if x.has_control {
				if !a.outcome.has_control do return "verdict control without baseline control"
				cp := x.control_post
				if cp.from != x.post.from || cp.to != x.post.to || cp.hits < 0 || cp.opportunities < 0 || cp.hits > cp.opportunities {
					return "invalid control after window"
				}
				if !loop_window_log_ok(cp, is_slow, true, false) do return "invalid control after window"
			}
			if x.evidence_commit != "" && (!loop_sha_full(x.evidence_commit) || x.evidence_commit != a.merged_sha) do return "evidence commit does not match merged commit"
			if x.evidence_target != "" && x.evidence_target != f.target.key do return "evidence belongs to another issue"
			if x.runtime_id != "" && (!loop_runtime_id_ok(x.runtime_id) || (a.live.runtime_id != "" && x.runtime_id != a.live.runtime_id)) do return "invalid verdict runtime_id"
			// Verify stored control-adjusted diff matches exact 4-cell math whenever all 4 cells are populated.
			if x.has_control && a.outcome.has_control {
				expected_diff: f64
				ok: bool
				if is_slow {
					expected_diff, ok = loop_outcome_slow_diff_per_1k(a.outcome.pre, x.post, a.outcome.control_pre, x.control_post)
				} else {
					expected_diff, ok = loop_outcome_diff_per_1k(a.outcome.pre, x.post, a.outcome.control_pre, x.control_post)
				}
				if ok {
					if math.abs(x.adjusted_delta_per_1k - expected_diff) > 1e-6 do return "verdict delta disagrees with windows"
				} else if x.adjusted_delta_per_1k != 0 {
					return "invalid verdict delta"
				}
			}
			// Modern non-inconclusive verdicts (those carrying any verification metadata) must satisfy the full gate.
			// Legacy findings.json entries with all new fields zero-valued remain readable without migration.
			if x.verdict != "inconclusive" && has_modern {
				prior_to := vi == 1 ? vs[0].post.to : 0
				_, refusal := loop_outcome_check_verdict(Loop_Outcome_Input{
					finding_target_key = f.target.key,
					merged_sha = a.merged_sha,
					merged_at = a.merged_at,
					live = a.live,
					pre = a.outcome.pre,
					post = x.post,
					control_pre = a.outcome.control_pre,
					control_post = x.control_post,
					has_control = a.outcome.has_control && x.has_control,
					evidence_commit = x.evidence_commit,
					evidence_target = x.evidence_target,
					runtime_id = x.runtime_id,
					now = x.at,
					prior_post_to = prior_to,
				}, x.verdict)
				if refusal != "" do return refusal
			}
		}
		for s in ([]string{a.merged_sha, a.reverts, a.pr.head_sha, a.pr.ci_sha, a.pr.review_sha}) do if s != "" && !loop_sha_full(s) do return "not a full commit"
		p := a.pr
		if p.number < 0 || p.additions < 0 || p.deletions < 0 || !loop_text_ok(p.url, 300) || !loop_in(LOOP_CI, p.ci) || !loop_in(LOOP_REVIEW, p.review) do return "not a PR"
	}
	if fixes > LOOP_ATTEMPTS_MAX || reverts > LOOP_ATTEMPTS_MAX do return "too many attempts"
	dc := f.decision
	switch dc.kind {
	case "", "later", "keep", "untracked":
	case "not_this":
		if !loop_in(LOOP_REASONS, dc.reason) do return "not a reason"
	case:
		return "not a decision"
	}
	if !loop_text_ok(dc.note, 500, false) do return "the note is over 500 bytes"
	if len(f.history) > LOOP_HISTORY_MAX do return "too much history"
	for e in f.history do if !loop_text_ok(e.what, 200) || !loop_text_ok(e.by, 60) do return "a history entry is too long"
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

// case_<tag>_<12 hex>, as atlas_case_make_id makes them.
@(private = "file")
loop_case_id_ok :: proc(id: string) -> bool {
	if len(id) < 19 || len(id) > 30 || !strings.has_prefix(id, "case_") || id[len(id) - 13] != '_' do return false
	for c in transmute([]u8)id[5:len(id) - 13] do if !(c >= 'a' && c <= 'z' || c >= '0' && c <= '9' || c == '_') do return false
	for c in transmute([]u8)id[len(id) - 12:] do if !(c >= '0' && c <= '9' || c >= 'a' && c <= 'f') do return false
	return true
}

// A full commit id: 40 lower-case hex (an abbreviation names no one commit).
@(private = "package")
loop_sha_full :: proc(s: string) -> bool {
	if len(s) != 40 do return false
	for c in transmute([]u8)s do if !(c >= '0' && c <= '9' || c >= 'a' && c <= 'f') do return false
	return true
}

// https://github.com/<owner>/<repo>/pull/<n>
@(private = "file")
loop_pr_number :: proc(url: string) -> (int, bool) {
	if !strings.has_prefix(url, "https://github.com/") || len(url) > 300 do return 0, false
	parts := strings.split(url[len("https://github.com/"):], "/", context.temp_allocator)
	if len(parts) != 4 || parts[0] == "" || parts[1] == "" || parts[2] != "pull" || parts[3] == "" || len(parts[3]) > 9 do return 0, false
	n := 0
	for c in transmute([]u8)parts[3] {
		if c < '0' || c > '9' do return 0, false
		n = n * 10 + int(c - '0')
	}
	return n, n > 0
}

// A deep copy (allocator), through its JSON.
@(private = "file")
loop_finding_clone :: proc(f: Finding, allocator: runtime.Allocator) -> (Finding, bool) {
	out: Finding
	text := json_store_encode(f)
	if text == "" || !json_store_decode(text, &out, allocator) do return {}, false
	return out, true
}

// ---- Owner-only commands. Reads project one locked snapshot, including Restore conflicts
// against findings outside a filtered list. No command here starts work or approves a merge.

Loop_Findings_List :: struct {
	include_closed: bool   `cmd:"omit"`,
	case_id:        string `cmd:"omit"`,
	limit:          int    `cmd:"omit,nonneg,max=300"`,
}

Loop_Finding_Get :: struct {
	id: string,
}

Loop_Finding_Decide :: struct {
	id:     string,
	v:      u64,
	kind:   string,
	reason: string `cmd:"omit"`,
	note:   string `cmd:"omit,red=bytes"`,
	until:  i64    `cmd:"omit,nonneg"`,
}

loop_finding_decide_apply :: proc(c: Loop_Finding_Decide, caller: Caller) -> Result {
	if c.kind == "" || c.v == 0 do return fail("a decision and finding version are required")
	if c.kind != "not_this" && (c.reason != "" || c.note != "") do return fail("only Not this takes a reason and note")
	if c.kind != "later" && c.until != 0 do return fail("only Later takes a date")
	by := caller.kind == .Internal ? "core" : caller_from_web(caller) ? "user (web)" : caller_from_hub(caller) ? "user (hub)" : "user (mac)"
	why := loop_fix_decide(c.id, c.v, c.kind == "restore" ? "" : c.kind, c.reason, c.note, c.until, by)
	if why != "" do return fail(why)
	return {ok = true}
}

// A stored URL is untrusted (including after recovery from a hand-edited file). Only a
// canonical GitHub PR path can be turned into a diff link, never a query, fragment or redirect.
loop_pr_diff_url :: proc(url: string, number: int) -> string {
	n, ok := loop_pr_number(url)
	if !ok || n != number do return ""
	for part in strings.split(url[len("https://github.com/"):], "/", context.temp_allocator)[:2] {
		if part == "." || part == ".." do return ""
		for c in part do if !(c >= 'A' && c <= 'Z' || c >= 'a' && c <= 'z' || c >= '0' && c <= '9' || c == '-' || c == '_' || c == '.') do return ""
	}
	return strings.concatenate({url, "/files"}, context.temp_allocator)
}

@(private = "file")
loop_finding_wire :: proc(all: []Finding, i: int, lanes: []Loop_Fix_Job = nil) -> Atlas_Wire_Finding {
	f := all[i]
	s := loop_fix_status(f)
	w := Atlas_Wire_Finding{
		id = f.id, v = f.v, created_at = f.created_at, updated_at = f.updated_at,
		case_id = f.case_id, seed = f.seed, title = f.title, cause = f.cause, change = f.change, repo = f.repo,
		target = {f.target.key, {f.target.filters.harness, f.target.filters.role}, f.target.tools, f.target.version},
		status = enum_wire_name(s),
		group = s == .Later ? "put_off" : s == .Not_This ? "dismissed" : loop_finding_done(f) ? "done" : "active",
		decision = {f.decision.kind, f.decision.reason, f.decision.note, f.decision.until, f.decision.at},
		attempts = make([]Atlas_Wire_Fix_Attempt, len(f.attempts), context.temp_allocator),
		history = make([]Atlas_Wire_Finding_Event, len(f.history), context.temp_allocator),
	}
	for e, j in f.history do w.history[j] = {e.at, e.what, e.by}
	window :: proc(x: Fix_Window) -> Atlas_Wire_Fix_Window {return {x.from, x.to, x.hits, x.opportunities, x.log_ms_mean}}
	for a, j in f.attempts {
		p := a.pr
		if loop_pr_diff_url(p.url, p.number) == "" do p.url = ""
		vs := make([]Atlas_Wire_Fix_Verdict, len(a.outcome.verdicts), context.temp_allocator)
		for v, k in a.outcome.verdicts {
			vs[k] = {
				verdict               = v.verdict,
				why                   = v.why,
				post                  = window(v.post),
				at                    = v.at,
				has_control           = v.has_control,
				control_post          = window(v.control_post),
				adjusted_delta_per_1k = v.adjusted_delta_per_1k,
				agent_wait_ms_delta   = v.agent_wait_ms_delta,
				owner_time_ms_delta   = v.owner_time_ms_delta,
			}
		}
		w.attempts[j] = {
			n = a.n, revert = a.revert, reverts = a.reverts, started_at = a.started_at, ended_at = a.ended_at, end = a.end,
			pr = {p.number, p.url, p.head_sha, p.size_known, p.additions, p.deletions, p.ci, p.ci_sha, p.review, p.review_sha},
			merged_sha = a.merged_sha, merged_at = a.merged_at,
			live = {
				at           = a.live.at,
				verified     = a.live.verified,
				how          = a.live.how,
				installed_at = a.live.installed_at,
				loaded_at    = a.live.loaded_at,
				exposed_at   = a.live.exposed_at,
				runtime_id   = a.live.runtime_id,
				commit_sha   = a.live.commit_sha,
			},
			outcome = {
				pre           = window(a.outcome.pre),
				frozen_at     = a.outcome.frozen_at,
				verdicts      = vs,
				repro_checked = a.outcome.repro_checked,
				repro_passed  = a.outcome.repro_passed,
				repro_at      = a.outcome.repro_at,
				has_control   = a.outcome.has_control,
				control_pre   = window(a.outcome.control_pre),
			},
		}
	}

	// Project latest lane state (reconciling PR_Open if the matching attempt already ended).
	open_idx := loop_open_attempt(f)
	has_active_lane := false
	active_lane_matches_open := false
	have_latest_lane := false
	#reverse for j in lanes {
		if j.finding_id != f.id do continue
		eff_phase := j.phase
		eff_blocker := j.blocker
		if eff_phase == .PR_Open {
			for a in f.attempts {
				if a.n != j.attempt_n do continue
				switch a.end {
				case "merged":
					eff_phase = .Done
				case "stopped":
					eff_phase = .Stopped
				case "failed", "closed":
					eff_phase = .Failed
					if eff_blocker == "" do eff_blocker = fmt.tprintf("attempt %s", a.end)
				}
				break
			}
		}
		is_active := eff_phase == .Preparing || eff_phase == .Running || eff_phase == .PR_Open
		if is_active {
			has_active_lane = true
			if open_idx >= 0 && f.attempts[open_idx].n == j.attempt_n {
				active_lane_matches_open = true
			}
		}
		if !have_latest_lane {
			have_latest_lane = true
			w.lane_phase = loop_fix_phase_name(eff_phase)
			w.lane_blocker = eff_blocker
			w.lane_worktree = j.worktree_path
			w.lane_branch = j.branch
		}
	}

	actions := make([dynamic]string, context.temp_allocator)
	if open_idx >= 0 {
		w.merge_ready_reason = loop_fix_merge_ready(f)
		a := f.attempts[open_idx]
		if a.pr.number > 0 && loop_pr_diff_url(a.pr.url, a.pr.number) != "" {
			append(&actions, "merge_preview")
		}
		if active_lane_matches_open {
			append(&actions, "stop")
		}
		w.actions = actions[:]
		return w
	}

	// Execution actions ("fix", "revert") gated strictly by the write-side Loop_Start gate + repo + lane state.
	now := loop_now()
	if f.repo != "" && !has_active_lane {
		if s == .Found || s == .Didnt_Help || s == .Regressed {
			n := f
			_, why := loop_apply(&n, Loop_Start{revert = false}, now)
			if why == "" && loop_conflict(all[:i], n, n.id) == "" && loop_conflict(all[i + 1:], n, n.id) == "" {
				append(&actions, "fix")
			}
		}
		{
			n := f
			_, why := loop_apply(&n, Loop_Start{revert = true}, now)
			if why == "" && loop_conflict(all[:i], n, n.id) == "" && loop_conflict(all[i + 1:], n, n.id) == "" {
				append(&actions, "revert")
			}
		}
	}

	// Use the write-side gate itself. Loop_Decide replaces only the decision on the copy.
	for kind in ([]string{"later", "not_this", "", "keep", "untracked"}) {
		n := f
		_, why := loop_apply(&n, Loop_Decide{kind = kind, reason = kind == "not_this" ? LOOP_REASONS[0] : ""}, now)
		if why != "" do continue
		if kind == "" && (loop_conflict(all[:i], n, n.id) != "" || loop_conflict(all[i + 1:], n, n.id) != "") do continue
		append(&actions, kind == "" ? "restore" : kind)
	}
	w.actions = actions[:]
	return w
}

loop_findings_read :: proc(c: Loop_Findings_List, id := "") -> Result {
	// Snapshot lanes BEFORE acquiring loop_store.mu to preserve canonical lock order (loop_fix_store -> loop_store).
	lanes := loop_fix_lanes_list(context.temp_allocator)
	sync.guard(&loop_store.mu)
	loop_store_load_locked()
	snap := loop_store.snap
	if snap.load_error != "" do return fail(snap.load_error)
	if id != "" {
		i := loop_find_locked(id)
		if i < 0 do return fail("no such finding")
		return {ok = true, data = strings.trim_space(json_store_encode(loop_finding_wire(snap.findings, i, lanes)))}
	}
	rows := make([dynamic]Atlas_Wire_Finding, 0, len(snap.findings), context.temp_allocator)
	for f, i in snap.findings {
		if c.case_id != "" && c.case_id != f.case_id || !c.include_closed && !loop_finding_open(f) do continue
		append(&rows, loop_finding_wire(snap.findings, i, lanes))
		if c.limit > 0 && len(rows) >= c.limit do break
	}
	return {ok = true, data = strings.trim_space(json_store_encode(Atlas_Wire_Findings_List{rows[:], LOOP_REASONS}))}
}
