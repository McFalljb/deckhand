package core

// Loop v4's finding store (loop_findings.odin), by what a caller sees: a fix's life across a
// restart; a retry or a revert that leaves the live change as it was; seeds replayed and dates not
// known; refused writes that change nothing, with uniqueness checked as stored; and the file
// (unreadable kept aside, one bad entry skipped, a newer Deckhand's file not lost, the 300 cap,
// pruning, the loader's memory).

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:math"
import "core:mem/virtual"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sys/posix"
import "core:testing"

@(private = "file")
LF_ALL :: ~bit_set[Fix_Status]{}

@(private = "file")
NOW :: i64(1765400000)
@(private = "file")
T :: NOW + 100

@(private = "file")
lf_setup :: proc(t: ^testing.T) -> string {
	dir := tk_dir(t, "loopf")
	tk_home(t, dir)
	loop_store_reset_for_test()
	testing.cleanup(t, proc(_: rawptr) {
		loop_store_reset_for_test()
		loop_now_for_test = 0
	}, nil)
	loop_now_for_test = NOW
	return loop_findings_path()
}

// A full commit id of one hex digit repeated.
@(private = "file")
lf_sha :: proc(c: string) -> string {return strings.repeat(c, 40, context.temp_allocator)}

// A Case id for key (stable).
@(private = "file")
lf_case :: proc(key: string) -> string {
	h: u64 = 14695981039346656037
	for c in transmute([]u8)key do h = (h ~ u64(c)) * 1099511628211
	return fmt.tprintf("case_test_%012x", h & 0xffffffffffff)
}

@(private = "file")
lf_new :: proc(key: string) -> Fix_New {
	return {case_id = lf_case(key), title = fmt.tprintf("problem %s", key), change = "stop retrying unchanged input", target = {key = key}}
}

@(private = "file")
lf_add :: proc(t: ^testing.T, key: string) -> string {
	id, err := loop_finding_add(lf_new(key))
	testing.expectf(t, err == "", "add %s: %s", key, err)
	return id
}

@(private = "file")
lf_get :: proc(id: string) -> Finding {
	f, _ := loop_finding_get(id)
	return f
}

@(private = "file")
lf_v :: proc(id: string) -> u64 {return lf_get(id).v}

@(private = "file")
lf_status :: proc(id: string) -> Fix_Status {return loop_fix_status(lf_get(id))}

// A PR at head that CI and the reviewer passed, of lines lines.
@(private = "file")
lf_pr :: proc(number: int, head: string, lines := 10) -> Fix_PR {
	return {number = number, url = fmt.tprintf("https://github.com/o/r/pull/%d", number), head_sha = head, size_known = true, additions = lines, ci = "success", ci_sha = head, review = "approve", review_sha = head}
}

// Records the merge of id's attempt under way, at its recorded head.
@(private = "file")
lf_merged :: proc(id, sha: string, at: i64) -> string {
	f := lf_get(id)
	return loop_fix_merged(id, f.v, f.attempts[len(f.attempts) - 1].pr.head_sha, sha, at, "core")
}

// A finding whose fix merged as sha at NOW, went live and didn't help; the clock is then T.
@(private = "file")
lf_didnt_help :: proc(t: ^testing.T, key, sha: string) -> string {
	id := lf_add(t, key)
	testing.expect_value(t, loop_fix_start(id, lf_v(id), false, "user (phone)"), "")
	testing.expect_value(t, loop_fix_pr(id, lf_v(id), lf_pr(12, lf_sha("a")), "core"), "")
	testing.expect_value(t, lf_merged(id, sha, NOW), "")
	loop_now_for_test = T
	testing.expect_value(t, loop_fix_observed(id, lf_v(id), sha, NOW + 10, "in this build", "core", {installed_at = NOW + 2, loaded_at = NOW + 5, exposed_at = NOW + 10, runtime_id = "host1"}), "")
	testing.expect_value(t, loop_fix_baseline(id, lf_v(id), {from = NOW - 1000, to = NOW, hits = 9, opportunities = 40}, "core", {from = NOW - 1000, to = NOW, hits = 9, opportunities = 40}, true), "")
	testing.expect_value(t, loop_fix_verdict(id, lf_v(id), "didnt_help", "", {from = NOW + 10, to = T, hits = 9, opportunities = 40}, "core", {
		control_post = {from = NOW + 10, to = T, hits = 9, opportunities = 40},
		has_control = true,
		evidence_commit = sha,
		evidence_target = key,
		runtime_id = "host1",
	}), "")
	testing.expect_value(t, lf_status(id), Fix_Status.Didnt_Help)
	return id
}

// Found → Fix it → PR → merge (recorded, not live) → seen live → measured → inconclusive → one
// recheck → final; the merge gate as its own question; the same record after a restart.
@(test)
loop_fix_lifecycle :: proc(t: ^testing.T) {
	lf_setup(t)
	id := lf_add(t, "err:read:enoent")
	f := lf_get(id)
	testing.expect(t, loop_id_ok(id) && f.v == 1 && f.case_id == lf_case("err:read:enoent") && loop_finding_open(f))
	testing.expect_value(t, loop_fix_status(f), Fix_Status.Found)
	testing.expect_value(t, loop_fix_start(id, 7, false, "core"), "changed since you looked")
	testing.expect_value(t, loop_fix_start("f_000000000000", 1, false, "core"), "no such fix")
	testing.expect_value(t, loop_fix_merged(id, 1, lf_sha("a"), lf_sha("c"), NOW, "core"), "no fix under way")
	testing.expect_value(t, loop_fix_start(id, 1, true, "core"), "nothing merged to revert")
	testing.expect_value(t, loop_fix_start(id, 1, false, "user (phone)"), "")
	testing.expect_value(t, lf_status(id), Fix_Status.Fixing)
	testing.expect_value(t, loop_fix_start(id, lf_v(id), false, "core"), "a fix is already under way")
	testing.expect_value(t, loop_fix_merge_ready(lf_get(id)), "no PR yet")

	// the merge gate: CI and review at the head, the size known and within 400, no overflow
	A, B := lf_sha("a"), lf_sha("b")
	ready :: proc(id: string, p: Fix_PR) -> string {
		if w := loop_fix_pr(id, lf_v(id), p, "core"); w != "" do return w
		return loop_fix_merge_ready(lf_get(id))
	}
	p := lf_pr(12, A, 400)
	testing.expect_value(t, ready(id, p), "")
	q := p; q.head_sha = B
	testing.expect_value(t, ready(id, q), "CI has not passed at the PR's head")
	q = p; q.review_sha = B
	testing.expect_value(t, ready(id, q), "the reviewer has not approved the PR's head")
	q = p; q.review = "changes"
	testing.expect_value(t, ready(id, q), "the reviewer has not approved the PR's head")
	q = p; q.size_known, q.additions = false, 0
	testing.expect_value(t, ready(id, q), "the PR's size is not known")
	q = p; q.deletions = 1
	testing.expect_value(t, ready(id, q), "over 400 changed lines")
	q = p; q.additions, q.deletions = max(int), 1
	testing.expect_value(t, ready(id, q), "over 400 changed lines")
	q = p; q.additions, q.deletions = 1 << 62, 1 << 62
	testing.expect_value(t, ready(id, q), "over 400 changed lines")
	q = p; q.additions, q.deletions = 0, 0 // renames only: known, and nothing changed
	testing.expect_value(t, ready(id, q), "")
	// facts that are no facts: refused, nothing written
	v := lf_v(id)
	q = p; q.head_sha = "aaaaaaa"
	testing.expect_value(t, loop_fix_pr(id, v, q, "core"), "the PR's head is not a full commit")
	q = p; q.additions = -1
	testing.expect_value(t, loop_fix_pr(id, v, q, "core"), "not a PR size")
	q = p; q.number = 13; q.url = "https://github.com/o/r/pull/13"
	testing.expect_value(t, loop_fix_pr(id, v, q, "core"), "a new PR is a new attempt")
	q = p; q.url = "https://github.com/o/r/pull/99"
	testing.expect_value(t, loop_fix_pr(id, v, q, "core"), "the url is not that PR's")
	testing.expect_value(t, lf_v(id), v)

	// a merge is recorded as it happened, the gates aside (a big PR merged on the Mac)
	q = p; q.additions, q.ci = 5000, "failure"
	testing.expect_value(t, loop_fix_pr(id, lf_v(id), q, "core"), "")
	M := lf_sha("c")
	testing.expect_value(t, lf_merged(id, M[:7], NOW), "the merge is not a full commit")
	testing.expect_value(t, lf_merged(id, M, NOW + 1), "not when it merged")
	testing.expect_value(t, lf_merged(id, M, NOW - 100), "not when it merged") // before it started
	testing.expect_value(t, loop_fix_merged(id, lf_v(id), B, M, NOW, "core"), "") // merged at a head nothing was seen at
	p0 := lf_get(id).attempts[0].pr
	testing.expect(t, p0.number == 12 && p0.head_sha == B && p0.ci == "" && p0.review == "" && !p0.size_known, "no CI, review or size claimed for that head")
	testing.expect_value(t, lf_status(id), Fix_Status.Merged) // not live
	testing.expect_value(t, loop_fix_merge_ready(lf_get(id)), "no fix under way")
	testing.expect_value(t, loop_fix_baseline(id, lf_v(id), {from = 0, to = NOW}, "core"), "no fix is live")

	// live only when that commit is seen running
	loop_now_for_test = NOW + 3600
	testing.expect_value(t, loop_fix_observed(id, lf_v(id), B, NOW + 60, "in this build", "core"), "that commit is not a merge of this fix")
	testing.expect_value(t, loop_fix_observed(id, lf_v(id), M, NOW - 1, "in this build", "core"), "not when it was seen live")
	testing.expect_value(t, loop_fix_observed(id, lf_v(id), M, NOW + 60, "in this build", "core"), "")
	testing.expect_value(t, loop_fix_observed(id, lf_v(id), M, NOW + 70, "in this build", "core"), "already seen live")
	f = lf_get(id)
	testing.expect(t, f.attempts[0].live == {at = NOW + 60, how = "in this build", commit_sha = M}, "live, certain")
	testing.expect_value(t, loop_fix_status(f), Fix_Status.Live)

	// measured: a before window that ends before it went live; after windows that follow it
	testing.expect_value(t, loop_fix_verdict(id, lf_v(id), "worked", "", {from = NOW + 60, to = NOW + 3600}, "core"), "the before window is not frozen")
	testing.expect_value(t, loop_fix_baseline(id, lf_v(id), {from = NOW - 86400, to = NOW + 1, hits = 20, opportunities = 100}, "core"), "the before window must end before it could have been live") // by the merge
	testing.expect_value(t, loop_fix_baseline(id, lf_v(id), {from = NOW - 86400, to = NOW, hits = 20, opportunities = 100}, "core"), "")
	testing.expect_value(t, lf_status(id), Fix_Status.Measuring)
	testing.expect_value(t, loop_fix_verdict(id, lf_v(id), "worked", "", {from = NOW + 59, to = NOW + 600}, "core"), "the after window must follow it going live (and the last window), and be over")
	testing.expect_value(t, loop_fix_verdict(id, lf_v(id), "worked", "", {from = NOW + 60, to = NOW + 3601}, "core"), "the after window must follow it going live (and the last window), and be over")
	testing.expect_value(t, loop_fix_verdict(id, lf_v(id), "great", "", {from = NOW + 60, to = NOW + 600}, "core"), "not a verdict")
	testing.expect_value(t, loop_fix_verdict(id, lf_v(id), "worked", "", {from = NOW + 60, to = NOW + 600}, "core"), "no uses to judge by: inconclusive at most")
	testing.expect_value(t, loop_fix_verdict(id, lf_v(id), "inconclusive", "too few uses", {from = NOW + 60, to = NOW + 600}, "core"), "")
	testing.expect_value(t, lf_status(id), Fix_Status.Inconclusive)
	testing.expect(t, loop_finding_open(lf_get(id)), "a recheck is still to come")
	testing.expect_value(t, loop_fix_verdict(id, lf_v(id), "inconclusive", "", {from = NOW + 599, to = NOW + 3600}, "core"), "the after window must follow it going live (and the last window), and be over")
	testing.expect_value(t, loop_fix_verdict(id, lf_v(id), "inconclusive", "", {from = NOW + 600, to = NOW + 3600}, "core"), "")
	testing.expect_value(t, lf_status(id), Fix_Status.Inconclusive_Final)
	testing.expect(t, loop_finding_done(lf_get(id)), "done")
	testing.expect_value(t, loop_fix_verdict(id, lf_v(id), "worked", "", {from = NOW + 3600, to = NOW + 3600}, "core"), "already judged")

	// the same record after a restart; its history the store's
	before := json_store_encode(lf_get(id))
	loop_store_reset_for_test()
	testing.expect_value(t, json_store_encode(lf_get(id)), before)
	h := lf_get(id).history
	testing.expect_value(t, h[0], Finding_Event{at = NOW, what = fmt.tprintf("added from %s", lf_case("err:read:enoent")), by = "core"})
	testing.expect_value(t, h[1], Finding_Event{at = NOW, what = "fix 1 started", by = "user (phone)"})
	testing.expect_value(t, h[len(h) - 1].what, "judged inconclusive")
}

// Fix again after it didn't help: a new attempt with nothing of the last one's PR, CI, review or
// merge, while the change live and its measurement stay; stopping it goes back to them.
@(test)
loop_fix_retry_keeps_live :: proc(t: ^testing.T) {
	lf_setup(t)
	M := lf_sha("c")
	id := lf_didnt_help(t, "err:a", M)
	first := json_store_encode(lf_get(id).attempts[0])
	testing.expect_value(t, loop_fix_start(id, lf_v(id), false, "user (phone)"), "")
	f := lf_get(id)
	testing.expect_value(t, loop_fix_status(f), Fix_Status.Fixing)
	testing.expect_value(t, json_store_encode(f.attempts[1]), json_store_encode(Fix_Attempt{n = 2, started_at = T})) // a new attempt starts empty
	testing.expect_value(t, loop_fix_merge_ready(f), "no PR yet")
	testing.expect(t, json_store_encode(f.attempts[0]) == first, "what is live, and its measurement, kept")
	// its own PR at its own head; the last attempt's merge is not its own
	testing.expect_value(t, loop_fix_pr(id, lf_v(id), lf_pr(14, lf_sha("d")), "core"), "")
	testing.expect_value(t, lf_merged(id, M, T), "that commit is already recorded")
	testing.expect_value(t, loop_fix_end(id, lf_v(id), "merged", "core"), "an attempt ends stopped, failed or closed")
	testing.expect_value(t, loop_fix_end(id, lf_v(id), "stopped", "user (mac)"), "")
	f = lf_get(id)
	testing.expect_value(t, loop_fix_status(f), Fix_Status.Didnt_Help)
	testing.expect(t, json_store_encode(f.attempts[0]) == first, "the merged fix as it was")
	// three fix attempts; a revert is counted apart
	testing.expect_value(t, loop_fix_start(id, lf_v(id), false, "core"), "")
	testing.expect_value(t, loop_fix_end(id, lf_v(id), "failed", "core"), "")
	testing.expect_value(t, loop_fix_start(id, lf_v(id), false, "core"), "tried 3 times already")
	testing.expect_value(t, loop_fix_start(id, lf_v(id), true, "core"), "")
	testing.expect_value(t, lf_get(id).attempts[3].reverts, M)
}

// Roll back: a revert attempt for the newest merge. One that fails or is stopped leaves the fix as
// it was and can be tried again; rolled back only once a different commit merged and is seen live.
@(test)
loop_fix_revert :: proc(t: ^testing.T) {
	lf_setup(t)
	M, R := lf_sha("c"), lf_sha("e")
	id := lf_didnt_help(t, "err:a", M)
	first := json_store_encode(lf_get(id).attempts[0])
	testing.expect_value(t, loop_fix_start(id, lf_v(id), true, "user (phone)"), "")
	f := lf_get(id)
	testing.expect(t, loop_fix_status(f) == .Reverting && f.attempts[1].revert && f.attempts[1].reverts == M && f.attempts[1].pr == {}, "a revert of M")
	testing.expect_value(t, loop_fix_decide(id, lf_v(id), "keep", "", "", 0, "user (mac)"), "a fix is under way: stop it first")
	// it fails: the fix is as it was; tried again; stopped; tried again
	testing.expect_value(t, loop_fix_end(id, lf_v(id), "failed", "core"), "")
	testing.expect(t, lf_status(id) == .Didnt_Help && json_store_encode(lf_get(id).attempts[0]) == first, "still live")
	testing.expect_value(t, loop_fix_start(id, lf_v(id), true, "user (phone)"), "")
	testing.expect_value(t, loop_fix_end(id, lf_v(id), "stopped", "user (phone)"), "")
	testing.expect_value(t, lf_status(id), Fix_Status.Didnt_Help)
	testing.expect_value(t, loop_fix_start(id, lf_v(id), true, "user (phone)"), "")
	testing.expect_value(t, loop_fix_pr(id, lf_v(id), lf_pr(15, lf_sha("f")), "core"), "")
	// its merge must be another commit, named in full
	testing.expect_value(t, lf_merged(id, M, T), "that commit is already recorded")
	testing.expect_value(t, lf_merged(id, M[:12], T), "the merge is not a full commit")
	testing.expect_value(t, lf_merged(id, R, T), "")
	f = lf_get(id)
	testing.expect(t, loop_fix_status(f) == .Reverted && json_store_encode(f.attempts[0]) == first && loop_finding_open(f), "reverted, not yet seen live")
	testing.expect_value(t, loop_fix_start(id, lf_v(id), true, "core"), "a revert has merged but is not seen live yet")
	testing.expect_value(t, loop_fix_start(id, lf_v(id), false, "core"), "a revert has merged but is not seen live yet")
	loop_now_for_test = T + 60
	testing.expect_value(t, loop_fix_observed(id, lf_v(id), M, T + 60, "in this build", "core"), "already seen live")
	testing.expect_value(t, loop_fix_observed(id, lf_v(id), R, T + 60, "in this build", "core"), "")
	f = lf_get(id)
	testing.expect(t, loop_fix_status(f) == .Rolled_Back && loop_finding_done(f), "rolled back")
	testing.expect_value(t, loop_fix_baseline(id, lf_v(id), {from = 0, to = 1}, "core"), "no fix is live")
	loop_store_reset_for_test()
	testing.expect_value(t, lf_status(id), Fix_Status.Rolled_Back)
	// Fix again after the roll back
	testing.expect_value(t, loop_fix_start(id, lf_v(id), false, "user (phone)"), "")
	testing.expect_value(t, lf_status(id), Fix_Status.Fixing)

	// a second fix on top of the first: rolling it back shows the first again, still live and
	// judged; then the first can be rolled back too
	M1, M2, R2, R1 := lf_sha("1"), lf_sha("2"), lf_sha("3"), lf_sha("4")
	loop_now_for_test = NOW
	s := lf_didnt_help(t, "err:s", M1)
	first = json_store_encode(lf_get(s).attempts[0])
	step :: proc(t: ^testing.T, s: string, revert: bool, sha: string) {
		testing.expect_value(t, loop_fix_start(s, lf_v(s), revert, "user (phone)"), "")
		testing.expect_value(t, loop_fix_pr(s, lf_v(s), lf_pr(20 + len(lf_get(s).attempts), lf_sha("a")), "core"), "")
		testing.expect_value(t, lf_merged(s, sha, loop_now_for_test), "")
		loop_now_for_test += 10
		testing.expect_value(t, loop_fix_observed(s, lf_v(s), sha, loop_now_for_test, "in this build", "core"), "")
	}
	step(t, s, false, M2)
	testing.expect_value(t, lf_status(s), Fix_Status.Live) // the second fix, not yet measured
	testing.expect_value(t, loop_fix_baseline(s, lf_v(s), {from = NOW + 9, to = T + 1, opportunities = 5}, "core"), "the before window must not reach back to another attempt's merge")
	step(t, s, true, R2)
	f = lf_get(s)
	testing.expect(t, f.attempts[2].reverts == M2 && loop_fix_status(f) == .Didnt_Help && json_store_encode(f.attempts[0]) == first, "the first fix again")
	step(t, s, true, R1)
	f = lf_get(s)
	testing.expect(t, f.attempts[3].reverts == M1 && loop_fix_status(f) == .Rolled_Back, "both rolled back")
	testing.expect_value(t, loop_fix_start(s, lf_v(s), true, "core"), "nothing merged to revert")

	// unsettled merges: a baseline and a verdict wait until every merge is seen live; the owner may
	// stop tracking (and restore) while Merged or Reverted; an after window may not cross a later merge
	go :: proc(t: ^testing.T, u: string, revert: bool, sha: string) {
		testing.expect_value(t, loop_fix_start(u, lf_v(u), revert, "core"), "")
		testing.expect_value(t, loop_fix_pr(u, lf_v(u), lf_pr(30 + len(lf_get(u).attempts), lf_sha("a")), "core"), "")
		testing.expect_value(t, lf_merged(u, sha, loop_now_for_test), "")
	}
	untrack :: proc(t: ^testing.T, u: string, s: Fix_Status) {
		testing.expect_value(t, loop_fix_decide(u, lf_v(u), "untracked", "", "", 0, "user (mac)"), "")
		testing.expect_value(t, lf_status(u), Fix_Status.Untracked)
		testing.expect_value(t, loop_fix_decide(u, lf_v(u), "", "", "", 0, "user (mac)"), "")
		testing.expect_value(t, lf_status(u), s)
	}
	A, B, RB := lf_sha("6"), lf_sha("7"), lf_sha("8")
	loop_now_for_test = NOW
	u := lf_add(t, "err:u")
	go(t, u, false, A)
	untrack(t, u, .Merged)
	loop_now_for_test = NOW + 100
	go(t, u, false, B)
	testing.expect_value(t, loop_fix_observed(u, lf_v(u), B, NOW + 100, "in this build", "core"), "")
	testing.expect_value(t, loop_fix_baseline(u, lf_v(u), {from = NOW + 10, to = NOW + 100, opportunities = 5}, "core"), "another merge is not seen live yet")
	testing.expect_value(t, loop_fix_observed(u, lf_v(u), A, NOW + 10, "in this build", "core"), "")
	testing.expect_value(t, loop_fix_baseline(u, lf_v(u), {from = NOW + 10, to = NOW + 100, opportunities = 5}, "core"), "")
	loop_now_for_test = NOW + 200
	go(t, u, true, RB)
	testing.expect_value(t, loop_fix_verdict(u, lf_v(u), "inconclusive", "", {from = NOW + 100, to = NOW + 200}, "core"), "another merge is not seen live yet")
	untrack(t, u, .Reverted)
	testing.expect_value(t, loop_fix_observed(u, lf_v(u), RB, NOW + 200, "in this build", "core"), "")
	loop_now_for_test = NOW + 300
	testing.expect_value(t, loop_fix_baseline(u, lf_v(u), {from = NOW - 1000, to = NOW, opportunities = 5}, "core"), "") // A, in effect again
	testing.expect_value(t, loop_fix_verdict(u, lf_v(u), "inconclusive", "", {from = NOW + 10, to = NOW + 300}, "core"), "the after window must end before another attempt's merge")
	testing.expect_value(t, loop_fix_verdict(u, lf_v(u), "inconclusive", "", {from = NOW + 10, to = NOW + 100}, "core"), "")
	// the same, merged in one second: the later attempts count as after it
	w := lf_add(t, "err:w")
	go(t, w, false, lf_sha("b"))
	testing.expect_value(t, loop_fix_observed(w, lf_v(w), lf_sha("b"), NOW + 300, "in this build", "core"), "")
	go(t, w, false, lf_sha("c"))
	testing.expect_value(t, loop_fix_observed(w, lf_v(w), lf_sha("c"), NOW + 300, "in this build", "core"), "")
	go(t, w, true, lf_sha("d"))
	testing.expect_value(t, loop_fix_observed(w, lf_v(w), lf_sha("d"), NOW + 300, "in this build", "core"), "")
	loop_now_for_test = NOW + 400
	testing.expect_value(t, loop_fix_baseline(w, lf_v(w), {from = NOW, to = NOW + 300, opportunities = 5}, "core"), "")
	testing.expect_value(t, loop_fix_verdict(w, lf_v(w), "inconclusive", "", {from = NOW + 300, to = NOW + 400}, "core"), "the after window must end before another attempt's merge")
}

// The retro fixes: seeded once per merge commit, ever (after their verdict, after pruning, after a
// restart); a date it went live is used only when known; else from when it is seen live, with the
// before window ending at the merge.
@(test)
loop_fix_seed_replay :: proc(t: ^testing.T) {
	lf_setup(t)
	seeds := []Fix_Seed {
		{title = "read waits for a running sibling", target = {key = "err:read:enoent", tools = {"read"}}, pr_url = "https://github.com/o/r/pull/461", merged_sha = lf_sha("1"), merged_at = NOW - 9000, live_at = NOW - 8000, how = "release 0.23.1"},
		{title = "poll sleep", target = {key = "poll:sleep", tools = {"bash"}}, merged_sha = lf_sha("2"), merged_at = NOW - 9000},
		{title = "slow find", target = {key = "slow:find"}, merged_sha = lf_sha("3")},
		{title = "git push", target = {key = "err:git:push"}, merged_sha = lf_sha("4")},
		{title = "python exit", target = {key = "err:python3:exit_1"}, merged_sha = lf_sha("5")},
		{title = "rg pattern", target = {key = "err:rg:regex"}, merged_sha = lf_sha("6")},
		{title = "edit stale", target = {key = "err:edit:stale"}, merged_sha = lf_sha("7"), live_at = NOW - 100},
	}
	ids: [7]string
	for s, i in seeds {
		id, err := loop_fix_seed(s)
		testing.expectf(t, err == "", "seed %d: %s", i, err)
		ids[i] = id
	}
	f := lf_get(ids[0])
	testing.expect(t, loop_fix_status(f) == .Live && f.seed == lf_sha("1") && f.case_id == "" && f.attempts[0].pr.number == 461 && f.attempts[0].live == {at = NOW - 8000, verified = true, how = "release 0.23.1", commit_sha = lf_sha("1")})
	testing.expect_value(t, lf_status(ids[1]), Fix_Status.Merged)
	testing.expect_value(t, len(loop_findings_list({.Merged, .Live})), 7)
	for s in seeds {
		_, err := loop_fix_seed(s)
		testing.expect(t, strings.has_prefix(err, "already seeded"), err)
	}
	for bad in ([]struct {
			s:   Fix_Seed,
			err: string,
		}{
			{{title = "t", target = {key = "k"}, merged_sha = "abcdef1"}, "merged_sha must be a full commit"},
			{{title = "t", target = {key = "k"}, merged_sha = lf_sha("8"), pr_url = "https://example.com/pull/1"}, "pr_url is not a GitHub pull request"},
			{{title = "t", target = {key = "k"}, merged_sha = lf_sha("8"), merged_at = NOW - 10, live_at = NOW - 20}, "not when it went live"},
			{{title = "t", target = {key = "k"}, merged_sha = lf_sha("8"), live_at = NOW + 1}, "not when it went live"},
			{{title = "", target = {key = "k"}, merged_sha = lf_sha("8")}, "the title must be one line of at most 120 bytes"},
			{{title = "t", merged_sha = lf_sha("8")}, "the target key must be one line of at most 200 bytes"},
			{{title = "t", target = {key = "err:read:enoent"}, merged_sha = lf_sha("8")}, fmt.tprintf("already a finding for err:read:enoent (%s)", ids[0])},
		}) {
		_, err := loop_fix_seed(bad.s)
		testing.expect_value(t, err, bad.err)
	}
	testing.expect_value(t, len(loop_findings_list(LF_ALL)), 7)

	// not known when it went live: first seen is uncertain, and the before window ends at the merge
	loop_now_for_test = NOW + 60
	testing.expect_value(t, loop_fix_observed(ids[1], lf_v(ids[1]), lf_sha("2"), NOW + 60, "in this build", "core"), "")
	testing.expect(t, !lf_get(ids[1]).attempts[0].live.verified, "a sighting, not a date it went live")
	testing.expect_value(t, loop_fix_baseline(ids[1], lf_v(ids[1]), {from = NOW - 20000, to = NOW - 8999}, "core"), "the before window must end before it could have been live")
	testing.expect_value(t, loop_fix_baseline(ids[1], lf_v(ids[1]), {from = NOW - 20000, to = NOW - 9000}, "core"), "")
	// and no merge date either: no clean before window at all
	testing.expect_value(t, loop_fix_observed(ids[2], lf_v(ids[2]), lf_sha("3"), NOW + 60, "in this build", "core"), "")
	testing.expect_value(t, loop_fix_baseline(ids[2], lf_v(ids[2]), {from = 0, to = 1}, "core"), "no clean before window: when it went live is not known")
	// the owner's way out: tracking ended, which is neither a win nor a roll back; it frees the target
	testing.expect_value(t, loop_fix_decide(ids[2], lf_v(ids[2]), "untracked", "", "no merge date", 0, "user (mac)"), "")
	testing.expect(t, lf_status(ids[2]) == .Untracked && loop_finding_done(lf_get(ids[2])), "untracked")
	sf := lf_add(t, "slow:find")
	testing.expect_value(t, loop_fix_decide(ids[2], lf_v(ids[2]), "", "", "", 0, "user (mac)"), fmt.tprintf("already a finding for slow:find (%s): put that one off or resolve it first", sf))

	// a seed with its verdict, pruned 181 days on, is still not seeded again, after a restart too
	testing.expect_value(t, loop_fix_baseline(ids[0], lf_v(ids[0]), {from = NOW - 20000, to = NOW - 9000, hits = 5, opportunities = 30}, "core", {from = NOW - 20000, to = NOW - 9000, hits = 5, opportunities = 30}, true), "")
	testing.expect_value(t, loop_fix_verdict(ids[0], lf_v(ids[0]), "worked", "", {from = NOW - 8000, to = NOW, hits = 0, opportunities = 30}, "core", {
		control_post = {from = NOW - 8000, to = NOW, hits = 5, opportunities = 30},
		has_control = true,
		evidence_commit = lf_sha("1"),
		evidence_target = "err:read:enoent",
		runtime_id = "host1",
	}), "")
	loop_now_for_test += 181 * 86400
	testing.expect_value(t, loop_fix_decide(ids[3], lf_v(ids[3]), "not_this", "not_a_problem", "", 0, "user (mac)"), "cannot dismiss this")
	testing.expect_value(t, loop_fix_observed(ids[3], lf_v(ids[3]), lf_sha("4"), loop_now_for_test, "in this build", "core"), "")
	_, ok := loop_finding_get(ids[0])
	testing.expect(t, !ok, "pruned")
	loop_store_reset_for_test()
	_, err := loop_fix_seed(seeds[0])
	testing.expect_value(t, err, "already seeded")
	testing.expect_value(t, len(loop_findings_list(LF_ALL)), 6) // five seeds (the untracked one was Done too) and slow:find's
}

// A refused write changes nothing; uniqueness is checked on what the file reads back; Later, Not
// this, Keep and Restore are decisions with their own rules.
@(test)
loop_fix_writes_whole :: proc(t: ^testing.T) {
	path := lf_setup(t)
	// an invalid byte is stored as U+FFFD (3 bytes): checked as stored, so refused, nothing written
	n := lf_new("err:a")
	n.title = strings.concatenate({strings.repeat("x", 119, context.temp_allocator), "\xff"}, context.temp_allocator)
	_, err := loop_finding_add(n)
	testing.expect_value(t, err, "the title must be one line of at most 120 bytes")
	testing.expect(t, !os.exists(path), "nothing written")
	n.title = "bad \xff byte"
	a, _ := loop_finding_add(n)
	testing.expect_value(t, lf_get(a).title, "bad \uFFFD byte")
	// two keys that are one once stored: the second refused
	u := lf_add(t, "err:\uFFFD")
	n = lf_new("err:b")
	n.target.key = "err:\xff"
	_, err = loop_finding_add(n)
	testing.expect_value(t, err, fmt.tprintf("already a finding for err:\uFFFD (%s)", u))
	// a field over its bound is refused before anything is encoded: no copy of it is made
	big := lf_new("err:big")
	big.change = strings.repeat("x", 3 << 20, context.temp_allocator)
	rec := Lf_Biggest{inner = context.temp_allocator, limit = 1 << 20}
	{
		context.temp_allocator = runtime.Allocator{lf_biggest_proc, &rec}
		_, err = loop_finding_add(big)
	}
	testing.expect_value(t, err, "the cause or the change is too long")
	testing.expectf(t, rec.biggest <= 1 << 20, "allocated %d bytes at once", rec.biggest)
	// one finding per Case
	n = lf_new("err:c")
	n.case_id = lf_case("err:a")
	_, err = loop_finding_add(n)
	testing.expect_value(t, err, fmt.tprintf("already a finding for this Case (%s)", a))
	n.case_id = "case_x"
	_, err = loop_finding_add(n)
	testing.expect_value(t, err, "not a Case id")
	// a refused operation: no version, no history, the record as it was
	version, before := loop_findings_version(), json_store_encode(lf_get(a))
	testing.expect_value(t, loop_fix_observed(a, lf_v(a), lf_sha("c"), NOW, "in this build", "core"), "that commit is not a merge of this fix")
	testing.expect_value(t, loop_fix_start(a, lf_v(a), false, "two\nlines"), "a history entry is too long")
	testing.expect(t, loop_findings_version() == version && json_store_encode(lf_get(a)) == before, "unchanged")

	// Later and Not this take it out of the open ones; Restore brings it back if its target is free
	testing.expect_value(t, loop_fix_decide(a, lf_v(a), "", "", "", 0, "user (mac)"), "nothing to restore")
	testing.expect_value(t, loop_fix_decide(a, lf_v(a), "later", "", "", 0, "user (phone)"), "")
	testing.expect_value(t, lf_status(a), Fix_Status.Later)
	testing.expect_value(t, loop_fix_start(a, lf_v(a), false, "user (phone)"), "it is put off or decided: restore it first")
	n = lf_new("err:a")
	n.case_id = lf_case("err:a2")
	a2, _ := loop_finding_add(n) // the target is free while it is put off
	testing.expect_value(t, loop_fix_decide(a, lf_v(a), "not_this", "vibes", "", 0, "user (mac)"), "not a reason")
	testing.expect_value(t, loop_fix_decide(a, lf_v(a), "not_this", "wrong_fix", "a note", 0, "user (mac)"), "")
	testing.expect_value(t, loop_fix_decide(a, lf_v(a), "", "", "", 0, "user (mac)"), fmt.tprintf("already a finding for err:a (%s): put that one off or resolve it first", a2))
	testing.expect_value(t, loop_fix_decide(a2, lf_v(a2), "not_this", "already_handled", "", 0, "user (mac)"), "")
	testing.expect_value(t, loop_fix_decide(a, lf_v(a), "", "", "", 0, "user (mac)"), "")
	testing.expect(t, lf_status(a) == .Found && lf_get(a).decision == {}, "restored")
	// a Done fix with a successor open for its target: its roll back waits for that one
	x := lf_done(t, "err:x", lf_sha("9"))
	y := lf_add(t, "err:x")
	testing.expect_value(t, loop_fix_start(x, lf_v(x), true, "user (phone)"), fmt.tprintf("already a finding for err:x (%s): put that one off or resolve it first, or revert by hand on the Mac", y))
	testing.expect_value(t, loop_fix_decide(y, lf_v(y), "later", "", "", 0, "user (phone)"), "")
	testing.expect_value(t, loop_fix_start(x, lf_v(x), true, "user (phone)"), "")
	// Keep: only once it didn't help, and then it is done
	k := lf_didnt_help(t, "err:k", lf_sha("c"))
	testing.expect_value(t, loop_fix_decide(k, lf_v(k), "keep", "", "", 0, "user (mac)"), "")
	testing.expect(t, lf_status(k) == .Kept && loop_finding_done(lf_get(k)), "kept")
	loop_store_reset_for_test()
	testing.expect(t, lf_status(a) == .Found && lf_status(a2) == .Not_This && lf_status(k) == .Kept, "after a restart")
}

@(private = "file")
lf_aside :: proc(path: string) -> (n: int, text: string) {
	dir, base := filepath.split(path)
	for fi in os.read_all_directory_by_path(dir, context.temp_allocator) or_else nil do if strings.has_prefix(fi.name, strings.concatenate({base, ".unreadable-"}, context.temp_allocator)) {
		n += 1
		b, _ := os.read_entire_file(fi.fullpath, context.temp_allocator)
		text = string(b)
		os.remove(fi.fullpath)
	}
	return
}

// The file: written 0600 and read back by a new process; an unreadable one moved aside, one bad
// entry skipped (the file copied aside once), a newer Deckhand's file read and kept, a link not
// followed.
@(test)
loop_findings_file :: proc(t: ^testing.T) {
	path := lf_setup(t)
	id := lf_add(t, "err:a")
	st: posix.stat_t
	testing.expect(t, posix.stat(strings.clone_to_cstring(path, context.temp_allocator), &st) == .OK)
	testing.expect(t, u32(transmute(posix._mode_t)st.st_mode) & 0o777 == 0o600, "0600")
	loop_store_reset_for_test()
	f, ok := loop_finding_get(id)
	testing.expect(t, ok && f.target.key == "err:a" && f.v == 1, "read back")

	// unreadable: empty, and moved aside at the next save (never written over)
	tk_write(path, `{"version":1,"findings":{}}`)
	loop_store_reset_for_test()
	testing.expect_value(t, len(loop_findings_list(LF_ALL)), 0)
	lf_add(t, "err:b")
	n, kept := lf_aside(path)
	testing.expect(t, n == 1 && kept == `{"version":1,"findings":{}}`, "kept aside")

	// bad entries (a wrong type; facts that disagree; a duplicate id; a seed that is no commit): the rest load
	good := `{"id":"f_0123456789ab","v":3,"title":"t","target":{"key":"err:x"}}`
	bad := strings.concatenate({`{"version":1,"findings":[`, good, `,{"id":5},{"id":"f_zzzzzzzzzzzz","v":1,"title":"t","target":{"key":"err:y"},"attempts":[{"n":2}]},`, good, `,7],"seeded":["abc"]}`}, context.temp_allocator)
	tk_write(path, bad)
	loop_store_reset_for_test()
	list := loop_findings_list(LF_ALL)
	testing.expect(t, len(list) == 1 && list[0].id == "f_0123456789ab" && list[0].v == 3, "the good entry")
	testing.expect_value(t, loop_fix_decide("f_0123456789ab", 3, "later", "", "", 0, "user (mac)"), "")
	n, kept = lf_aside(path)
	testing.expect(t, n == 1 && kept == bad, "copied aside before the first save")
	loop_store_reset_for_test()
	testing.expect_value(t, lf_status("f_0123456789ab"), Fix_Status.Later)
	testing.expect_value(t, loop_fix_decide("f_0123456789ab", 4, "", "", "", 0, "user (mac)"), "")
	n, _ = lf_aside(path)
	testing.expect_value(t, n, 0) // once

	// a newer Deckhand's file: its entries are read (unknown keys skipped), the file copied aside
	// before the first save, so nothing it holds is lost
	newer := `{"version":2,"findings":[{"id":"f_0123456789ac","v":1,"title":"t","target":{"key":"err:z"},"new_field":{"a":1}}],"new_list":[1]}`
	tk_write(path, newer)
	loop_store_reset_for_test()
	testing.expect_value(t, lf_get("f_0123456789ac").target.key, "err:z")
	testing.expect_value(t, loop_fix_decide("f_0123456789ac", 1, "later", "", "", 0, "user (mac)"), "")
	n, kept = lf_aside(path)
	testing.expect(t, n == 1 && kept == newer, "the newer file kept")

	// damage a restart mends or drops, the file kept aside: a second finding for a Case or for an
	// open target is dropped (the first kept); a seeded finding missing from `seeded` is added to
	// it, so its commit is not seeded again once that finding is pruned; a decision beside work
	// under way is dropped, the work kept; an entry with a longer list than any finding has is
	// dropped before it is decoded
	S := lf_sha("5")
	long := strings.repeat(",{}", 1000, context.temp_allocator)[1:]
	ledger := strings.builder_make(context.temp_allocator) // a full ledger (300 seeded commits), without S
	for i in 1 ..= LOOP_FINDINGS_MAX do fmt.sbprintf(&ledger, i == 1 ? `"%040x"` : `,"%040x"`, i)
	damaged := strings.concatenate({`{"version":1,"findings":[`,
		`{"id":"f_00000000000a","v":1,"case_id":"case_t_00000000000a","title":"t","target":{"key":"err:p"}},`,
		`{"id":"f_00000000000b","v":1,"case_id":"case_t_00000000000a","title":"t","target":{"key":"err:q"}},`,
		`{"id":"f_00000000000c","v":1,"title":"t","target":{"key":"err:p"}},`,
		`{"id":"f_00000000000d","v":1,"updated_at":1748120000,"seed":"`, S, `","title":"t","target":{"key":"err:s"},"attempts":[{"n":1,"end":"merged","merged_sha":"`, S,
		`","live":{"at":1},"outcome":{"pre":{"from":0,"to":1},"frozen_at":1,"verdicts":[{"verdict":"worked","post":{"from":1,"to":2},"at":2}]}}]},`, // Done 200 days ago
		`{"id":"f_00000000000e","v":1,"case_id":"case_t_00000000000e","title":"t","target":{"key":"err:k"},"attempts":[{"n":1,"pr":{"number":12,"url":"https://github.com/../r/pull/12"}}],"decision":{"kind":"keep"}},`,
		`{"id":"f_00000000000f","v":1,"title":"t","target":{"key":"err:z"},"history":[`, long, `]}`,
		`],"seeded":[`, strings.to_string(ledger), `]}`}, context.temp_allocator)
	tk_write(path, damaged)
	loop_store_reset_for_test()
	list = loop_findings_list(LF_ALL)
	testing.expect(t, len(list) == 3 && list[0].id == "f_00000000000a" && list[1].id == "f_00000000000d" && list[2].id == "f_00000000000e", "the first of each kept")
	testing.expect(t, lf_status("f_00000000000e") == .Fixing && lf_get("f_00000000000e").decision == {}, "the work kept, the decision dropped")
	// Recovery preserves the work but must not publish its path-traversing PR link.
	testing.expect_value(t, loop_findings_check(), "")
	recovered: Atlas_Wire_Finding
	if wire_run(t, Loop_Finding_Get{"f_00000000000e"}, &recovered) && testing.expect_value(t, len(recovered.attempts), 1) {
		testing.expect(t, recovered.attempts[0].pr.number == 12 && recovered.attempts[0].pr.url == "")
	}
	testing.expect_value(t, lf_status("f_00000000000d"), Fix_Status.Worked)
	testing.expect_value(t, loop_fix_end("f_00000000000e", 1, "stopped", "user (mac)"), "") // prunes the old seed
	n, kept = lf_aside(path)
	testing.expect(t, n == 1 && kept == damaged, "kept aside before the first save")
	_, ok = loop_finding_get("f_00000000000d")
	testing.expect(t, !ok, "pruned")
	// recovered: nothing old lost and nothing wedged; admission is what stops at 300
	for _ in 0 ..< 2 {
		_, err := loop_fix_seed({title = "again", target = {key = "err:s2"}, merged_sha = S})
		testing.expect_value(t, err, "already seeded")
		_, err = loop_fix_seed({title = "again", target = {key = "err:s2"}, merged_sha = fmt.tprintf("%040x", 1)})
		testing.expect_value(t, err, "already seeded")
		_, err = loop_fix_seed({title = "fresh", target = {key = "err:s2"}, merged_sha = lf_sha("6")})
		testing.expect_value(t, err, "already 300 seeded commits")
		testing.expect_value(t, loop_fix_decide("f_00000000000a", lf_v("f_00000000000a"), lf_status("f_00000000000a") == .Later ? "" : "later", "", "", 0, "user (mac)"), "")
		loop_store_reset_for_test() // and again after a restart
	}
	testing.expect_value(t, len(loop_findings_list(LF_ALL)), 2)
	n, _ = lf_aside(path)
	testing.expect_value(t, n, 0) // mended: nothing more to keep aside

	// a link is not followed
	loop_store_reset_for_test()
	os.remove(path)
	other := fmt.tprintf("%s.real", path)
	tk_write(other, newer)
	testing.expect(t, os.symlink(other, path) == nil)
	testing.expect_value(t, len(loop_findings_list(LF_ALL)), 0)
	_, link_err := loop_finding_add(lf_new("err:link"))
	testing.expect(t, strings.contains(link_err, "restart"), "do not replace the link")
}

@(test)
loop_findings_unversioned_entries :: proc(t: ^testing.T) {
	path := lf_setup(t)
	file := `{"version":1,"findings":[
		{"id":"f_000000000001","v":0,"title":"Zero","target":{"key":"err:a"}},
		{"id":"f_000000000002","title":"Missing","target":{"key":"err:b"}}]}`
	testing.expect(t, tk_write(path, file))
	list: Atlas_Wire_Findings_List
	if !wire_run(t, Loop_Findings_List{include_closed = true}, &list) do return
	testing.expect_value(t, len(list.findings), 0)
	lf_add(t, "err:c")
	n, kept := lf_aside(path)
	testing.expect(t, n == 1 && kept == file, "the original is copied aside before the next save")
}

// A valid history just over the read limit must not become a fresh, writable ledger.
@(test)
loop_findings_oversized :: proc(t: ^testing.T) {
	path := lf_setup(t)
	id := lf_add(t, "err:active")
	seed := Fix_Seed{title = "existing", target = {key = "err:seed"}, merged_sha = lf_sha("a")}
	_, seed_err := loop_fix_seed(seed)
	testing.expect_value(t, seed_err, "")
	text, _ := os.read_entire_file(path, context.temp_allocator)
	padded := strings.concatenate({string(text), strings.repeat(" ", LOOP_FINDINGS_FILE_MAX + 1 - len(text), context.temp_allocator)}, context.temp_allocator)
	testing.expect(t, tk_write(path, padded))
	loop_store_reset_for_test()

	for cmd in ([]Command{Loop_Findings_List{}, Loop_Finding_Get{id}}) {
		r := run_command(cmd, Caller{kind = .UI})
		testing.expect(t, !r.ok && strings.contains(r.error, "2 MiB"), "an unreadable store is not an empty list")
	}
	again, err := loop_fix_seed(seed)
	testing.expectf(t, again == "" && strings.contains(err, "2 MiB") && strings.contains(err, "restart"), "reseed: id %q, error %q", again, err)
	_, add_err := loop_finding_add(lf_new("err:new"))
	testing.expect(t, add_err != "" && add_err == err, "add refused")
	testing.expect_value(t, loop_fix_start(id, 1, false, "core"), err)
	after, _ := os.read_entire_file(path, context.temp_allocator)
	testing.expect(t, string(after) == padded, "history unchanged")
	n, _ := lf_aside(path)
	testing.expect_value(t, n, 0)

	// A writable folder still permits replacement when open fails before the size check.
	// Probe the file: an inherited ACL or elevated privileges may still allow reads.
	{
		testing.expect(t, os.chmod(path, {}) == nil)
		defer testing.expect(t, os.chmod(path, {.Read_User, .Write_User}) == nil)
		fd := posix.open(strings.clone_to_cstring(path, context.temp_allocator), {.CLOEXEC, .NONBLOCK, .NOFOLLOW})
		if fd >= 0 {
			posix.close(fd)
		} else if why := posix.errno(); why == .EACCES || why == .EPERM {
			loop_store_reset_for_test()
			again, err = loop_fix_seed(seed)
			testing.expectf(t, again == "" && strings.contains(err, "read") && strings.contains(err, "restart"), "unreadable reseed: id %q, error %q", again, err)
			testing.expect_value(t, loop_fix_start(id, 1, false, "core"), err)
		} else {
			testing.expectf(t, false, "unexpected open error: %v", why)
		}
	}
	after, _ = os.read_entire_file(path, context.temp_allocator)
	testing.expect(t, string(after) == padded, "history unchanged after permission probe")
	n, _ = lf_aside(path)
	testing.expect_value(t, n, 0)

	// Back at the exact limit after a restart: no move was queued for the next save.
	testing.expect(t, tk_write(path, padded[:LOOP_FINDINGS_FILE_MAX]))
	loop_store_reset_for_test()
	_, err = loop_fix_seed(seed)
	testing.expect(t, strings.has_prefix(err, "already seeded"), err)
	testing.expect_value(t, loop_fix_start(id, 1, false, "core"), "")
	n, _ = lf_aside(path)
	testing.expect_value(t, n, 0)
}

// A seeded fix taken to its verdict (Done).
@(private = "file")
lf_done :: proc(t: ^testing.T, key, sha: string) -> string {
	id, err := loop_fix_seed({title = "seeded", target = {key = key}, merged_sha = sha, merged_at = NOW - 9000, live_at = NOW - 8000, runtime_id = "host1"})
	testing.expect_value(t, err, "")
	testing.expect_value(t, loop_fix_baseline(id, lf_v(id), {from = 0, to = NOW - 9000, hits = 5, opportunities = 10}, "core", {from = 0, to = NOW - 9000, hits = 5, opportunities = 10}, true), "")
	testing.expect_value(t, loop_fix_verdict(id, lf_v(id), "worked", "", {from = NOW - 8000, to = loop_now_for_test, hits = 0, opportunities = 10}, "core", {
		control_post = {from = NOW - 8000, to = loop_now_for_test, hits = 5, opportunities = 10},
		has_control = true,
		evidence_commit = sha,
		evidence_target = key,
		runtime_id = "host1",
	}), "")
	return id
}

// At most 300: when full, Done findings make room, oldest first; nothing else is dropped.
@(test)
loop_findings_cap :: proc(t: ^testing.T) {
	path := lf_setup(t)
	old := lf_done(t, "err:old", lf_sha("1"))
	loop_now_for_test += 10
	young := lf_done(t, "err:young", lf_sha("2"))
	later := lf_add(t, "err:later")
	testing.expect_value(t, loop_fix_decide(later, lf_v(later), "later", "", "", NOW + 86400, "user (mac)"), "")
	// the rest written to the file directly (as many writes through the store would be slow)
	text, _ := os.read_entire_file(path, context.temp_allocator)
	cut := strings.index(string(text), `],"seeded"`)
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, string(text[:cut]))
	for i in 3 ..< LOOP_FINDINGS_MAX {
		fmt.sbprintf(&b, `,{{"id":"f_%012d","v":1,"created_at":%d,"updated_at":%d,"case_id":"%s","title":"t","target":{{"key":"err:%d"}}}}`, i, NOW, NOW, lf_case(fmt.tprintf("err:%d", i)), i)
	}
	strings.write_string(&b, string(text[cut:]))
	tk_write(path, strings.to_string(b))
	loop_store_reset_for_test()
	testing.expect_value(t, len(loop_findings_list(LF_ALL)), LOOP_FINDINGS_MAX)
	lf_add(t, "err:one-more")
	_, ok := loop_finding_get(old)
	testing.expect(t, !ok, "the oldest Done one went")
	_, ok = loop_finding_get(young)
	testing.expect(t, ok, "the younger one stays")
	lf_add(t, "err:two-more")
	_, ok = loop_finding_get(young)
	testing.expect(t, !ok, "then the next")
	_, err := loop_finding_add(lf_new("err:three-more"))
	testing.expect_value(t, err, "already 300 findings")
	testing.expect_value(t, len(loop_findings_list(LF_ALL)), LOOP_FINDINGS_MAX)
	_, ok = loop_finding_get(later)
	testing.expect(t, ok, "Later is not Done")
}

// A Done finding unchanged for 180 days goes at the next write, full or not.
@(test)
loop_findings_prune_old :: proc(t: ^testing.T) {
	lf_setup(t)
	d1 := lf_done(t, "err:d1", lf_sha("1"))
	f := lf_add(t, "err:f")
	loop_now_for_test += 2 * 86400
	d2 := lf_done(t, "err:d2", lf_sha("2"))
	loop_now_for_test += 179 * 86400
	testing.expect_value(t, loop_fix_start(f, lf_v(f), false, "core"), "")
	_, ok := loop_finding_get(d1)
	testing.expect(t, !ok, "181 days: pruned")
	_, ok = loop_finding_get(d2)
	testing.expect(t, ok, "179 days: kept")
	loop_store_reset_for_test()
	testing.expect_value(t, len(loop_findings_list(LF_ALL)), 2)
}

@(private = "file")
Lf_Biggest :: struct {
	inner:   runtime.Allocator,
	biggest: int,
	limit:   int,
}

// Records the biggest request; refuses one over limit (so a test does not allocate it).
@(private = "file")
lf_biggest_proc :: proc(data: rawptr, mode: runtime.Allocator_Mode, size, alignment: int, old_memory: rawptr, old_size: int, loc := #caller_location) -> ([]byte, runtime.Allocator_Error) {
	b := (^Lf_Biggest)(data)
	if mode == .Alloc || mode == .Alloc_Non_Zeroed || mode == .Resize || mode == .Resize_Non_Zeroed {
		b.biggest = max(b.biggest, size)
		if size > b.limit do return nil, .Out_Of_Memory
	}
	return b.inner.procedure(b.inner.data, mode, size, alignment, old_memory, old_size, loc)
}

// A file of many tiny entries: the loader's list is sized by the 300 cap, not by the raw count.
@(test)
loop_findings_load_capacity :: proc(t: ^testing.T) {
	path := lf_setup(t)
	N :: 100_000
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"version":1,"findings":[`)
	for i in 0 ..< N do strings.write_string(&b, i == 0 ? "0" : ",0")
	strings.write_string(&b, "]}")
	tk_write(path, strings.to_string(b))
	// the raw count's worth of Findings would be N * size_of(Finding); the parse's own list of N
	// json.Values is far smaller
	limit := N * size_of(Finding) / 2
	testing.expect(t, 2 * N * size_of(json.Value) < limit, "the parse fits under the limit")
	rec := Lf_Biggest{inner = context.temp_allocator, limit = limit}
	{
		context.temp_allocator = runtime.Allocator{lf_biggest_proc, &rec}
		testing.expect_value(t, len(loop_findings_list(LF_ALL)), 0)
	}
	testing.expectf(t, rec.biggest <= limit, "allocated %d bytes at once (limit %d)", rec.biggest, limit)

	// one entry with a list of N: dropped before its typed decode (N * size_of(Fix_Attempt))
	b = strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"version":1,"findings":[{"id":"f_0000000000aa","v":1,"title":"t","target":{"key":"k"},"attempts":[`)
	for i in 0 ..< N do strings.write_string(&b, i == 0 ? "{}" : ",{}")
	strings.write_string(&b, "]}]}")
	tk_write(path, strings.to_string(b))
	loop_store_reset_for_test()
	limit = N * size_of(Fix_Attempt) / 2
	rec = Lf_Biggest{inner = context.temp_allocator, limit = limit}
	{
		context.temp_allocator = runtime.Allocator{lf_biggest_proc, &rec}
		testing.expect_value(t, len(loop_findings_list(LF_ALL)), 0)
	}
	testing.expectf(t, rec.biggest <= limit, "allocated %d bytes at once (limit %d)", rec.biggest, limit)
}

@(test)
loop_owner_decisions :: proc(t: ^testing.T) {
	lf_setup(t)
	id := lf_add(t, "err:read")
	mac, web := Caller{kind = .UI}, Caller{kind = .UI, web = true}
	list: Atlas_Wire_Findings_List
	r := run_command(Loop_Findings_List{}, web)
	if !wire_check(t, "open", r.data, &list) || !testing.expect_value(t, len(list.findings), 1) do return
	f := list.findings[0]
	testing.expect_value(t, f.id, id)
	testing.expect_value(t, f.status, "found")
	testing.expect_value(t, strings.join(f.actions, ",", context.temp_allocator), "later,not_this")
	testing.expect_value(t, strings.join(list.reasons, ",", context.temp_allocator), "not_a_problem,already_handled,not_worth_it,wrong_fix,wrong_repo")
	testing.expect(t, !run_command(Loop_Finding_Decide{id = id, v = f.v, kind = "not_this", reason = "other"}, web).ok)
	testing.expect(t, run_command(Loop_Finding_Decide{id = id, v = f.v, kind = "later", until = T}, web).ok)
	testing.expect_value(t, run_command(Loop_Finding_Decide{id = id, v = f.v, kind = "restore"}, mac).error, "changed since you looked")
	if !wire_run(t, Loop_Finding_Get{id}, &f) do return
	testing.expect(t, f.group == "put_off" && f.decision.until == T && f.history[len(f.history) - 1].by == "user (web)")
	testing.expect(t, !run_command(Loop_Finding_Decide{id = id, v = f.v}, mac).ok, "omitting the kind cannot restore")
	testing.expect(t, run_command(Loop_Finding_Decide{id = id, v = f.v, kind = "not_this", reason = "wrong_fix", note = "try caching"}, mac).ok)
	if !wire_run(t, Loop_Findings_List{}, &list) do return
	testing.expect_value(t, len(list.findings), 0)
	second := lf_add(t, "poll:read")
	if !wire_run(t, Loop_Findings_List{include_closed = true, limit = 1}, &list) || !testing.expect_value(t, len(list.findings), 1) do return
	testing.expect_value(t, list.findings[0].id, id)
	if !wire_run(t, Loop_Findings_List{case_id = lf_case("poll:read"), include_closed = true}, &list) || !testing.expect_value(t, len(list.findings), 1) do return
	testing.expect_value(t, list.findings[0].id, second)
	if !wire_run(t, Loop_Findings_List{case_id = f.case_id, include_closed = true}, &list) || !testing.expect_value(t, len(list.findings), 1) do return
	f = list.findings[0]
	testing.expect(t, f.group == "dismissed" && f.decision.note == "try caching" && f.history[len(f.history) - 1].by == "user (mac)")
	testing.expect_value(t, strings.join(f.actions, ",", context.temp_allocator), "restore")
	testing.expect(t, run_command(Loop_Finding_Decide{id = id, v = f.v, kind = "restore"}, web).ok)
	testing.expect_value(t, lf_status(id), Fix_Status.Found)
}

@(test)
loop_owner_attempts :: proc(t: ^testing.T) {
	lf_setup(t)
	id := lf_add(t, "err:build")
	testing.expect_value(t, loop_fix_start(id, 1, false, "core"), "")
	testing.expect_value(t, loop_fix_pr(id, 2, lf_pr(4, lf_sha("a"), 401), "core"), "")
	f: Atlas_Wire_Finding
	if !wire_run(t, Loop_Finding_Get{id}, &f) do return
	testing.expect(t, f.status == "fixing" && strings.join(f.actions, ",", context.temp_allocator) == "merge_preview" && f.merge_ready_reason == "over 400 changed lines")
	testing.expect_value(t, lf_merged(id, lf_sha("b"), NOW), "")
	if !wire_run(t, Loop_Finding_Get{id}, &f) do return
	testing.expect(t, f.status == "merged" && f.merge_ready_reason == "" && len(f.actions) == 1 && f.actions[0] == "untracked")
	testing.expect(t, run_command(Loop_Finding_Decide{id = id, v = f.v, kind = "untracked"}, Caller{kind = .UI}).ok)
	if !wire_run(t, Loop_Finding_Get{id}, &f) do return
	testing.expect(t, f.group == "done" && len(f.actions) == 1 && f.actions[0] == "restore")
	other := lf_new("other")
	other.target.key = "err:build"
	_, err := loop_finding_add(other)
	testing.expect_value(t, err, "")
	if !wire_run(t, Loop_Finding_Get{id}, &f) do return
	testing.expect(t, len(f.actions) == 0, "Restore conflicts with another open finding")
	id = lf_didnt_help(t, "poll:status", lf_sha("c"))
	if !wire_run(t, Loop_Finding_Get{id}, &f) do return
	testing.expect_value(t, strings.join(f.actions, ",", context.temp_allocator), "later,not_this,keep")
	testing.expect(t, run_command(Loop_Finding_Decide{id = id, v = f.v, kind = "keep"}, Caller{kind = .UI, web = true}).ok)
	if !wire_run(t, Loop_Finding_Get{id}, &f) do return
	testing.expect(t, f.status == "kept" && len(f.actions) == 0)
}

// The first Case has a measured fix. A second Case competes for its target, or a
// seed on a different target waits for live proof. Explore every three-step path
// (including refusals); the twin needs only the original status and owner choice.
@(test)
loop_findings_dfs :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	path := lf_setup(t)
	Twin :: struct {
		id, key, base, choice: string,
		v:                     u64,
	}
	Hits :: map[string]int
	walk :: proc(t: ^testing.T, path: string, model: [2]Twin, depth: int, trace: string, hits: ^Hits) -> bool {
		file, err := os.read_entire_file(path, context.temp_allocator)
		if !testing.expectf(t, err == nil, "%s: reading findings: %v", trace, err) do return false
		before := run_command(Loop_Findings_List{include_closed = true}, Caller{kind = .UI})
		arena: virtual.Arena
		if !testing.expectf(t, virtual.arena_init_growing(&arena) == nil, "%s: arena allocation failed", trace) do return false
		defer virtual.arena_destroy(&arena)
		context.temp_allocator = virtual.arena_allocator(&arena)
		for f, i in model {
			if f.id == "" do continue
			for op in ([]string{"add", "seed", "reload", "later", "not_this", "restore", "keep", "untracked", "stale", "script"}) {
				if i != 0 && (op == "add" || op == "seed" || op == "reload") do continue
				defer free_all(context.temp_allocator)
				step := fmt.tprintf("%s %s[%d]", trace, op, i)
				next := model
				other := model[1-i]
				busy := other.key == f.key && other.choice == ""
				version := loop_findings_version()
				want, got, hit := "", "", op
				switch op {
				case "add", "seed":
					// Retry an existing Case or seed, but never introduce a third finding.
					if other.id != "" && (op == "add") != (other.base == "found") do continue
					if op == "add" {
						n := lf_new("err:second")
						n.target.key = f.key
						if other.id != "" do want, hit = fmt.tprintf("already a finding for this Case (%s)", other.id), "repeat case"
						else if f.choice == "" do want, hit = fmt.tprintf("already a finding for %s (%s)", f.key, f.id), "add conflict"
						next[1] = {key = f.key, base = "found", v = 1}
						next[1].id, got = loop_finding_add(n)
					} else {
						if other.id != "" do want, hit = fmt.tprintf("already seeded (%s)", other.id), "repeat seed"
						next[1] = {key = "poll:second", base = "merged", v = 1}
						next[1].id, got = loop_fix_seed({title = "seed", target = {key = next[1].key}, merged_sha = lf_sha("e")})
					}
				case "reload":
					loop_store_reset_for_test()
				case:
					cmd := Loop_Finding_Decide{id = f.id, v = f.v, kind = op}
					caller := Caller{kind = .UI}
					switch op {
					case "later":
						if f.choice != "" || f.base == "merged" do want = "cannot put this off"
					case "not_this":
						cmd.reason, cmd.note = "wrong_fix", "try caching"
						if f.choice == "later" do hit = "dismiss later"
						if f.choice != "" && f.choice != "later" || f.base == "merged" do want = "cannot dismiss this"
					case "restore":
						if f.choice == "" || f.choice == "keep" do want = "nothing to restore"
						else if busy {
							want = fmt.tprintf("already a finding for %s (%s): put that one off or resolve it first", f.key, other.id)
							hit = "restore conflict"
						} else if f.choice == "not_this" do hit = "restore dismissed"
						else if f.choice == "untracked" do hit = "restore untracked"
					case "keep":
						if f.choice != "" || f.base != "didnt_help" do want = "nothing to keep"
					case "untracked":
						if f.choice != "" || f.base != "merged" do want = "nothing to stop tracking"
					case "stale", "script":
						cmd.kind = f.choice != "" ? "restore" : f.base == "merged" ? "untracked" : "later"
						if op == "stale" {
							cmd.v = f.v > 1 ? f.v - 1 : 2
							if f.v == 1 do hit = "future version"
							want = "changed since you looked"
						} else {
							caller.kind = .Script
							want = "not allowed for this caller"
						}
					}
					r := run_command(cmd, caller)
					if !testing.expectf(t, r.ok == (want == ""), "%s: expected %q, got %v", step, want, r) do return false
					got = r.error
					next[i].choice = op == "restore" ? "" : op
					next[i].v += 1
					if want != "" && hit == op && op != "stale" && op != "script" do hit = "invalid"
				}
				if !testing.expectf(t, got == want, "%s: expected %q, got %q", step, want, got) do return false
				why := loop_findings_check()
				if !testing.expectf(t, why == "", "%s: %s", step, why) do return false
				after := run_command(Loop_Findings_List{include_closed = true}, Caller{kind = .UI})
				changed := want == "" && op != "reload"
				if !changed {
					next = model
					data, read_err := os.read_entire_file(path, context.temp_allocator)
					same := read_err == nil && string(file) == string(data) && before.data == after.data
					if !testing.expectf(t, same, "%s: changed on refusal or reload", step) do return false
				}
				if op != "reload" && !testing.expectf(t, loop_findings_version() == version + u64(changed), "%s: wrong store version", step) do return false
				rows: Atlas_Wire_Findings_List
				ok, _ := atlas_wire_decode(after.data, &rows)
				if !testing.expectf(t, after.ok && ok && len(rows.findings) == (next[1].id == "" ? 1 : 2), "%s: bad findings list", step) do return false
				for row, j in rows.findings {
					m := next[j]
					status := m.choice == "" ? m.base : m.choice == "keep" ? "kept" : m.choice
					same := row.id == m.id && row.target.key == m.key && row.v == m.v && row.status == status && row.decision.kind == m.choice
					if !testing.expectf(t, same, "%s: expected %v, got %v", step, m, row) do return false
				}
				hits[hit] += 1
				if op == "reload" && next[1].id != "" do hits["reload pair"] += 1
				if depth > 1 && !walk(t, path, next, depth - 1, step, hits) do return false
				// Restore the exact parent prefix before visiting its next child.
				if changed {
					if !testing.expectf(t, tk_write(path, string(file)), "%s: restoring findings", step) do return false
					loop_store_reset_for_test()
				}
			}
		}
		return true
	}
	hits := make(Hits, context.temp_allocator)
	id := lf_didnt_help(t, "err:first", lf_sha("c"))
	if !walk(t, path, {{id, "err:first", "didnt_help", "", lf_v(id)}, {}}, 3, "", &hits) do return
	for key in ([]string{
		"add", "seed", "repeat case", "repeat seed", "reload", "reload pair", "later", "not_this", "dismiss later",
		"restore", "restore dismissed", "restore untracked", "keep", "untracked", "stale", "future version", "script", "invalid", "add conflict", "restore conflict",
	}) {
		testing.expectf(t, hits[key] > 0, "%s never reached", key)
	}
	fmt.printfln("loop findings: %v", hits)
}

// Immediate deterministic reproduction check is recorded separately from 28-day field outcomes:
// it never turns Merged, Live, or Measuring into Worked, and survives baseline freezing & restarts.
@(test)
loop_fix_repro_separate_from_verdict :: proc(t: ^testing.T) {
	lf_setup(t)
	id := lf_add(t, "err:repro:order")
	testing.expect_value(t, loop_fix_repro(id, lf_v(id), true, NOW, "core"), "no merged fix to reproduce")
	testing.expect_value(t, loop_fix_start(id, lf_v(id), false, "user (mac)"), "")
	testing.expect_value(t, loop_fix_pr(id, lf_v(id), lf_pr(41, lf_sha("a")), "core"), "")
	M := lf_sha("b")
	testing.expect_value(t, lf_merged(id, M, NOW), "")
	testing.expect_value(t, lf_status(id), Fix_Status.Merged)

	// Repro while Merged: invalid timestamps refused; passing repro leaves status Merged.
	testing.expect_value(t, loop_fix_repro(id, lf_v(id), true, 0, "core"), "not when the reproduction check ran")
	testing.expect_value(t, loop_fix_repro(id, lf_v(id), true, NOW - 1, "core"), "not when the reproduction check ran")
	testing.expect_value(t, loop_fix_repro(id, lf_v(id), true, NOW + 1, "core"), "not when the reproduction check ran")
	testing.expect_value(t, loop_fix_repro(id, lf_v(id), true, NOW, "core"), "")
	testing.expect_value(t, lf_status(id), Fix_Status.Merged)
	f := lf_get(id)
	testing.expect(t, f.attempts[0].outcome.repro_checked && f.attempts[0].outcome.repro_passed && f.attempts[0].outcome.repro_at == NOW)
	testing.expect_value(t, loop_findings_check(), "")

	// Observed live -> still Live (not Worked); repro check updated while Live.
	loop_now_for_test = NOW + 100
	testing.expect_value(t, loop_fix_observed(id, lf_v(id), M, NOW + 50, "deployed", "core", {installed_at = NOW + 10, loaded_at = NOW + 20, exposed_at = NOW + 50, runtime_id = "host1"}), "")
	testing.expect_value(t, lf_status(id), Fix_Status.Live)
	testing.expect_value(t, loop_fix_repro(id, lf_v(id), false, NOW - 1, "core"), "not when the reproduction check ran")
	testing.expect_value(t, loop_fix_repro(id, lf_v(id), true, NOW + 60, "core"), "")
	testing.expect_value(t, lf_status(id), Fix_Status.Live)
	testing.expect_value(t, loop_fix_repro(id, lf_v(id), true, NOW + 59, "core"), "reproduction check time went backwards")

	// Baseline freeze MUST preserve existing repro_* fields and keep status Measuring.
	pre := Fix_Window{from = NOW - 1000, to = NOW, hits = 28, opportunities = 56}
	cpre := Fix_Window{from = NOW - 1000, to = NOW, hits = 14, opportunities = 56}
	testing.expect_value(t, loop_fix_baseline(id, lf_v(id), pre, "core", cpre, true), "")
	testing.expect_value(t, lf_status(id), Fix_Status.Measuring)
	f = lf_get(id)
	testing.expect(t, f.attempts[0].outcome.repro_checked && f.attempts[0].outcome.repro_passed && f.attempts[0].outcome.repro_at == NOW + 60, "repro preserved across baseline freeze")
	testing.expect_value(t, loop_fix_repro(id, lf_v(id), true, NOW + 80, "core"), "")
	testing.expect_value(t, lf_status(id), Fix_Status.Measuring)
	testing.expect_value(t, loop_findings_check(), "")

	// Restart preserves repro_* cleanly and still does not grant Worked.
	loop_store_reset_for_test()
	f = lf_get(id)
	testing.expect(t, loop_fix_status(f) == .Measuring && f.attempts[0].outcome.repro_checked && f.attempts[0].outcome.repro_passed && f.attempts[0].outcome.repro_at == NOW + 80)
	testing.expect_value(t, loop_findings_check(), "")
}

// Legacy findings.json records without additive 2D fields load cleanly and pass loop_findings_check().
// Tampered modern records (mismatched target/commit, wrong diff, placebo claiming worked, unmonotonic
// exposure) are rejected on load and copied aside without corrupting valid entries.
@(test)
loop_findings_legacy_and_tamper_compat :: proc(t: ^testing.T) {
	path := lf_setup(t)
	S1, S2 := lf_sha("1"), lf_sha("2")
	legacy := strings.concatenate({`{"version":1,"findings":[`,
		`{"id":"f_0000000000a1","v":4,"created_at":1765300000,"updated_at":1765390000,"seed":"`, S1,
		`","title":"legacy worked","target":{"key":"err:legacy:one"},"attempts":[{"n":1,"end":"merged","merged_sha":"`, S1,
		`","merged_at":1765310000,"live":{"at":1765320000,"verified":true,"how":"release 0.23.1"},"outcome":{"pre":{"from":1765300000,"to":1765310000,"hits":10,"opportunities":40},"frozen_at":1765320001,"verdicts":[{"verdict":"worked","why":"legacy win","post":{"from":1765320000,"to":1765390000,"hits":1,"opportunities":40},"at":1765390000}]}}]}`,
		`],"seeded":["`, S1, `"]}`}, context.temp_allocator)
	testing.expect(t, tk_write(path, legacy))
	loop_store_reset_for_test()
	f, ok := loop_finding_get("f_0000000000a1")
	testing.expect(t, ok && loop_fix_status(f) == .Worked && !f.attempts[0].outcome.has_control)
	testing.expect_value(t, loop_findings_check(), "")

	// An unrelated write preserves the legacy entry intact and produces zero unreadable-aside copies.
	_ = lf_add(t, "err:unrelated:new")
	n, _ := lf_aside(path)
	testing.expect_value(t, n, 0)
	loop_store_reset_for_test()
	f, ok = loop_finding_get("f_0000000000a1")
	testing.expect(t, ok && loop_fix_status(f) == .Worked)
	testing.expect_value(t, loop_findings_check(), "")

	// Tampered modern records are dropped on load while the valid legacy entry survives.
	tampered := strings.concatenate({`{"version":1,"findings":[`,
		`{"id":"f_0000000000a1","v":4,"created_at":1765300000,"updated_at":1765390000,"seed":"`, S1,
		`","title":"legacy worked","target":{"key":"err:legacy:one"},"attempts":[{"n":1,"end":"merged","merged_sha":"`, S1,
		`","merged_at":1765310000,"live":{"at":1765320000,"verified":true,"how":"release 0.23.1"},"outcome":{"pre":{"from":1765300000,"to":1765310000,"hits":10,"opportunities":40},"frozen_at":1765320001,"verdicts":[{"verdict":"worked","why":"legacy win","post":{"from":1765320000,"to":1765390000,"hits":1,"opportunities":40},"at":1765390000}]}}]},`,
		// Tamper 1: modern placebo with has_control=true claiming worked
		`{"id":"f_0000000000b1","v":2,"title":"placebo tamper","target":{"key":"err:tamper:1"},"attempts":[{"n":1,"end":"merged","merged_sha":"`, S2,
		`","merged_at":100,"live":{"at":200,"runtime_id":"host1","commit_sha":"`, S2, `"},"outcome":{"pre":{"from":0,"to":100,"hits":28,"opportunities":56},"control_pre":{"from":0,"to":100,"hits":14,"opportunities":56},"has_control":true,"frozen_at":201,"verdicts":[{"verdict":"worked","post":{"from":200,"to":300,"hits":14,"opportunities":56},"control_post":{"from":200,"to":300,"hits":0,"opportunities":56},"has_control":true,"evidence_commit":"`, S2, `","evidence_target":"err:tamper:1","runtime_id":"host1","adjusted_delta_per_1k":0,"at":301}]}}]},`,
		// Tamper 2: cross-issue target mismatch
		`{"id":"f_0000000000b2","v":2,"title":"target tamper","target":{"key":"err:tamper:2"},"attempts":[{"n":1,"end":"merged","merged_sha":"`, S2,
		`","merged_at":100,"live":{"at":200,"runtime_id":"host1","commit_sha":"`, S2, `"},"outcome":{"pre":{"from":0,"to":100,"hits":28,"opportunities":56},"control_pre":{"from":0,"to":100,"hits":14,"opportunities":56},"has_control":true,"frozen_at":201,"verdicts":[{"verdict":"worked","post":{"from":200,"to":300,"hits":14,"opportunities":56},"control_post":{"from":200,"to":300,"hits":14,"opportunities":56},"has_control":true,"evidence_commit":"`, S2, `","evidence_target":"err:other","runtime_id":"host1","adjusted_delta_per_1k":-250,"at":301}]}}]},`,
		// Tamper 3: unmonotonic exposure stages (installed_at < merged_at)
		`{"id":"f_0000000000b3","v":2,"title":"exposure tamper","target":{"key":"err:tamper:3"},"attempts":[{"n":1,"end":"merged","merged_sha":"`, S2,
		`","merged_at":100,"live":{"at":200,"installed_at":50,"loaded_at":150,"exposed_at":200,"runtime_id":"host1","commit_sha":"`, S2, `"}}]}`,
		`],"seeded":["`, S1, `"]}`}, context.temp_allocator)
	testing.expect(t, tk_write(path, tampered))
	loop_store_reset_for_test()
	list := loop_findings_list(LF_ALL)
	testing.expect_value(t, len(list), 1)
	testing.expect_value(t, list[0].id, "f_0000000000a1")
	testing.expect_value(t, loop_findings_check(), "")

	// Additional R1 tamper & verified-seed pre_upper_bound checks:
	// - forged x.at == 0 or x.post.to > x.at must be rejected on reload;
	// - forged "regressed" or repro_checked:true + unsupported "worked" must not bypass the modern gate;
	// - frozen_at != 0 on unmerged or un-live attempts must be rejected;
	// - verified seed with merged_at == 0 bounds pre.to by earliest positive exposure stage.
	r1_tampered := strings.concatenate({`{"version":1,"findings":[`,
		// Valid anchor
		`{"id":"f_0000000000a1","v":4,"created_at":1765300000,"updated_at":1765390000,"seed":"`, S1,
		`","title":"legacy worked","target":{"key":"err:legacy:one"},"attempts":[{"n":1,"end":"merged","merged_sha":"`, S1,
		`","merged_at":1765310000,"live":{"at":1765320000,"verified":true,"how":"release 0.23.1"},"outcome":{"pre":{"from":1765300000,"to":1765310000,"hits":10,"opportunities":40},"frozen_at":1765320001,"verdicts":[{"verdict":"worked","why":"legacy win","post":{"from":1765320000,"to":1765390000,"hits":1,"opportunities":40},"at":1765390000}]}}]},`,
		// Tamper 4: modern worked with x.at == 0 (missing observation clock)
		`{"id":"f_0000000000c1","v":2,"title":"zero at","target":{"key":"err:tamper:4"},"attempts":[{"n":1,"end":"merged","merged_sha":"`, S2,
		`","merged_at":100,"live":{"at":200,"runtime_id":"host1","commit_sha":"`, S2, `"},"outcome":{"pre":{"from":0,"to":100,"hits":28,"opportunities":56},"control_pre":{"from":0,"to":100,"hits":14,"opportunities":56},"has_control":true,"frozen_at":201,"verdicts":[{"verdict":"worked","post":{"from":200,"to":300,"hits":14,"opportunities":56},"control_post":{"from":200,"to":300,"hits":14,"opportunities":56},"has_control":true,"evidence_commit":"`, S2, `","evidence_target":"err:tamper:4","runtime_id":"host1","adjusted_delta_per_1k":-250,"at":0}]}}]},`,
		// Tamper 5: modern worked with future post.to > x.at
		`{"id":"f_0000000000c2","v":2,"title":"future post","target":{"key":"err:tamper:5"},"attempts":[{"n":1,"end":"merged","merged_sha":"`, S2,
		`","merged_at":100,"live":{"at":200,"runtime_id":"host1","commit_sha":"`, S2, `"},"outcome":{"pre":{"from":0,"to":100,"hits":28,"opportunities":56},"control_pre":{"from":0,"to":100,"hits":14,"opportunities":56},"has_control":true,"frozen_at":201,"verdicts":[{"verdict":"worked","post":{"from":200,"to":300,"hits":14,"opportunities":56},"control_post":{"from":200,"to":300,"hits":14,"opportunities":56},"has_control":true,"evidence_commit":"`, S2, `","evidence_target":"err:tamper:5","runtime_id":"host1","adjusted_delta_per_1k":-250,"at":250}]}}]},`,
		// Tamper 6: forged "regressed" without control/lineage
		`{"id":"f_0000000000c3","v":2,"title":"forged regressed","target":{"key":"err:tamper:6"},"attempts":[{"n":1,"end":"merged","merged_sha":"`, S2,
		`","merged_at":100,"live":{"at":200},"outcome":{"pre":{"from":0,"to":100,"hits":10,"opportunities":40},"frozen_at":201,"verdicts":[{"verdict":"regressed","post":{"from":200,"to":300,"hits":20,"opportunities":40},"at":301}]}}]},`,
		// Tamper 7: repro_checked:true + unsupported "worked" without control
		`{"id":"f_0000000000c4","v":2,"title":"repro worked","target":{"key":"err:tamper:7"},"attempts":[{"n":1,"end":"merged","merged_sha":"`, S2,
		`","merged_at":100,"live":{"at":200},"outcome":{"pre":{"from":0,"to":100,"hits":10,"opportunities":40},"frozen_at":201,"repro_checked":true,"repro_passed":true,"repro_at":150,"verdicts":[{"verdict":"worked","post":{"from":200,"to":300,"hits":1,"opportunities":40},"at":301}]}}]},`,
		// Tamper 8: frozen_at != 0 on unmerged attempt
		`{"id":"f_0000000000c5","v":2,"title":"unmerged frozen","target":{"key":"err:tamper:8"},"attempts":[{"n":1,"end":"stopped","outcome":{"pre":{"from":0,"to":100,"hits":1,"opportunities":10},"frozen_at":101}}]},`,
		// Tamper 9: frozen_at != 0 on merged but un-live attempt
		`{"id":"f_0000000000c6","v":2,"title":"unlive frozen","target":{"key":"err:tamper:9"},"attempts":[{"n":1,"end":"merged","merged_sha":"`, S2,
		`","merged_at":100,"outcome":{"pre":{"from":0,"to":100,"hits":1,"opportunities":10},"frozen_at":101}}]},`,
		// Tamper 10: verified seed with merged_at == 0 where pre.to exceeds earliest exposure stage (installed_at=120)
		`{"id":"f_0000000000c7","v":2,"title":"seed pre leak","target":{"key":"err:tamper:10"},"attempts":[{"n":1,"end":"merged","merged_sha":"`, S2,
		`","merged_at":0,"live":{"at":200,"verified":true,"installed_at":120,"loaded_at":150,"exposed_at":200,"runtime_id":"host1","commit_sha":"`, S2, `"},"outcome":{"pre":{"from":0,"to":150,"hits":28,"opportunities":56},"control_pre":{"from":0,"to":150,"hits":14,"opportunities":56},"has_control":true,"frozen_at":201,"verdicts":[{"verdict":"worked","post":{"from":200,"to":300,"hits":14,"opportunities":56},"control_post":{"from":200,"to":300,"hits":14,"opportunities":56},"has_control":true,"evidence_commit":"`, S2, `","evidence_target":"err:tamper:10","runtime_id":"host1","adjusted_delta_per_1k":-250,"at":301}]}}]}`,
		`],"seeded":["`, S1, `"]}`}, context.temp_allocator)
	testing.expect(t, tk_write(path, r1_tampered))
	loop_store_reset_for_test()
	list = loop_findings_list(LF_ALL)
	testing.expect_value(t, len(list), 1)
	testing.expect_value(t, list[0].id, "f_0000000000a1")
	testing.expect_value(t, loop_findings_check(), "")

	// Verified seed with merged_at == 0: Loop_Baseline must bound pre.to by min positive exposure stage (installed_at).
	S3 := lf_sha("3")
	sid, serr := loop_fix_seed({
		title = "verified seed no merge date",
		target = {key = "err:seed:bound"},
		merged_sha = S3,
		merged_at = 0,
		live_at = NOW - 100,
		how = "release",
		installed_at = NOW - 300,
		loaded_at = NOW - 200,
		exposed_at = NOW - 100,
		runtime_id = "host1",
	})
	testing.expect_value(t, serr, "")
	testing.expect_value(t, loop_fix_baseline(sid, lf_v(sid), {from = NOW - 1000, to = NOW - 299, hits = 10, opportunities = 20}, "core"), "the before window must end before it could have been live")
	testing.expect_value(t, loop_fix_baseline(sid, lf_v(sid), {from = NOW - 1000, to = NOW - 300, hits = 10, opportunities = 20}, "core"), "")
	testing.expect_value(t, loop_findings_check(), "")

	// R2 tamper: modern frozen baseline exceeding loop_pre_upper_bound with 0 verdicts or 1 inconclusive verdict,
	// forged log_ms_mean on err:, and out-of-range/invalid log_ms_mean on slow: MUST be rejected on reload,
	// while legacy pre-v4 err: AND slow: entries still load cleanly.
	S4 := lf_sha("4")
	r2_tampered := strings.concatenate({`{"version":1,"findings":[`,
		// Valid legacy pre-v4 err: anchor (0 modern fields)
		`{"id":"f_0000000000a1","v":4,"created_at":1765300000,"updated_at":1765390000,"seed":"`, S1,
		`","title":"legacy worked","target":{"key":"err:legacy:one"},"attempts":[{"n":1,"end":"merged","merged_sha":"`, S1,
		`","merged_at":1765310000,"live":{"at":1765320000,"verified":true,"how":"release 0.23.1"},"outcome":{"pre":{"from":1765300000,"to":1765310000,"hits":10,"opportunities":40},"frozen_at":1765320001,"verdicts":[{"verdict":"worked","why":"legacy win","post":{"from":1765320000,"to":1765390000,"hits":1,"opportunities":40},"at":1765390000}]}}]},`,
		// Valid legacy pre-v4 slow: anchor (0 modern fields, hits > 0, log_ms_mean == 0)
		`{"id":"f_0000000000a2","v":3,"created_at":1765300000,"updated_at":1765390000,"seed":"`, S4,
		`","title":"legacy slow worked","target":{"key":"slow:bash:legacy"},"attempts":[{"n":1,"end":"merged","merged_sha":"`, S4,
		`","merged_at":1765310000,"live":{"at":1765320000,"verified":true,"how":"release 0.23.1"},"outcome":{"pre":{"from":1765300000,"to":1765310000,"hits":10,"opportunities":40},"frozen_at":1765320001,"verdicts":[{"verdict":"worked","why":"legacy slow win","post":{"from":1765320000,"to":1765390000,"hits":1,"opportunities":40},"at":1765390000}]}}]},`,
		// Tamper 11: modern frozen baseline (has_control=true) with 0 verdicts where pre.to > merged_at
		`{"id":"f_0000000000d1","v":2,"title":"0-verdict pre leak","target":{"key":"err:tamper:11"},"attempts":[{"n":1,"end":"merged","merged_sha":"`, S2,
		`","merged_at":100,"live":{"at":200,"runtime_id":"host1","commit_sha":"`, S2, `"},"outcome":{"pre":{"from":0,"to":150,"hits":10,"opportunities":20},"control_pre":{"from":0,"to":150,"hits":5,"opportunities":20},"has_control":true,"frozen_at":201}}]},`,
		// Tamper 12: modern frozen baseline with 1 inconclusive verdict (0/0 post so delta check passes) where pre.to > earliest exposure stage (merged_at==0, installed_at=120)
		`{"id":"f_0000000000d2","v":2,"title":"inconclusive pre leak","target":{"key":"err:tamper:12"},"attempts":[{"n":1,"end":"merged","merged_sha":"`, S2,
		`","merged_at":0,"live":{"at":200,"verified":true,"installed_at":120,"loaded_at":150,"exposed_at":200,"runtime_id":"host1","commit_sha":"`, S2, `"},"outcome":{"pre":{"from":0,"to":150,"hits":10,"opportunities":20},"control_pre":{"from":0,"to":150,"hits":5,"opportunities":20},"has_control":true,"frozen_at":201,"verdicts":[{"verdict":"inconclusive","post":{"from":200,"to":300,"hits":0,"opportunities":0},"control_post":{"from":200,"to":300,"hits":0,"opportunities":0},"has_control":true,"at":301}]}}]},`,
		// Tamper 13: forged non-zero log_ms_mean on err: finding
		`{"id":"f_0000000000d3","v":2,"title":"forged err log","target":{"key":"err:tamper:13"},"attempts":[{"n":1,"end":"merged","merged_sha":"`, S2,
		`","merged_at":100,"live":{"at":200,"runtime_id":"host1","commit_sha":"`, S2, `"},"outcome":{"pre":{"from":0,"to":100,"hits":10,"opportunities":20,"log_ms_mean":8.5},"frozen_at":201}}]},`,
		// Tamper 14: out-of-range log_ms_mean on slow: finding (below ln(50) ~ 3.912)
		`{"id":"f_0000000000d4","v":2,"title":"bad slow log range","target":{"key":"slow:bash:t14"},"attempts":[{"n":1,"end":"merged","merged_sha":"`, S2,
		`","merged_at":100,"live":{"at":200,"runtime_id":"host1","commit_sha":"`, S2, `"},"outcome":{"pre":{"from":0,"to":100,"hits":0,"opportunities":20,"log_ms_mean":1.0},"frozen_at":201}}]},`,
		// Tamper 15: non-zero control_pre.log_ms_mean on slow: finding
		`{"id":"f_0000000000d5","v":2,"title":"non-centered slow ctrl","target":{"key":"slow:bash:t15"},"attempts":[{"n":1,"end":"merged","merged_sha":"`, S2,
		`","merged_at":100,"live":{"at":200,"runtime_id":"host1","commit_sha":"`, S2, `"},"outcome":{"pre":{"from":0,"to":100,"hits":0,"opportunities":20,"log_ms_mean":8.0},"control_pre":{"from":0,"to":100,"hits":0,"opportunities":20,"log_ms_mean":0.2},"has_control":true,"frozen_at":201}}]}`,
		`],"seeded":["`, S1, `","`, S4, `"]}`}, context.temp_allocator)
	testing.expect(t, tk_write(path, r2_tampered))
	loop_store_reset_for_test()
	list = loop_findings_list(LF_ALL)
	testing.expect_value(t, len(list), 2)
	testing.expect(t, list[0].id == "f_0000000000a1" && list[1].id == "f_0000000000a2")
	testing.expect_value(t, loop_findings_check(), "")

	// Direct store guards: loop_fix_baseline rejects forged log_ms_mean on err: and out-of-range on slow:,
	// and formats slow: baseline history with geometric mean ms.
	S5 := lf_sha("5")
	id_err, e5 := loop_fix_seed({
		title = "err log guard",
		target = {key = "err:log:guard"},
		merged_sha = S5,
		merged_at = NOW - 500,
		live_at = NOW - 400,
		how = "deployed",
		runtime_id = "host1",
	})
	testing.expect_value(t, e5, "")
	testing.expect_value(t, loop_fix_baseline(id_err, lf_v(id_err), {from = NOW - 1000, to = NOW - 500, hits = 5, opportunities = 10, log_ms_mean = 8.0}, "core"), "invalid window log latency")

	S6 := lf_sha("6")
	id_slow, e6 := loop_fix_seed({
		title = "slow log guard",
		target = {key = "slow:bash:guard"},
		merged_sha = S6,
		merged_at = NOW - 500,
		live_at = NOW - 400,
		how = "deployed",
		runtime_id = "host1",
	})
	testing.expect_value(t, e6, "")
	testing.expect_value(t, loop_fix_baseline(id_slow, lf_v(id_slow), {from = NOW - 1000, to = NOW - 500, hits = 0, opportunities = 10, log_ms_mean = 1.0}, "core"), "invalid window log latency")
	testing.expect_value(t, loop_fix_baseline(id_slow, lf_v(id_slow),
		{from = NOW - 1000, to = NOW - 500, hits = 0, opportunities = 10, log_ms_mean = math.ln(30_050.0)},
		"core",
		{from = NOW - 1000, to = NOW - 500, hits = 0, opportunities = 10, log_ms_mean = 0.2}, true),
		"invalid control window log latency")
	testing.expect_value(t, loop_fix_baseline(id_slow, lf_v(id_slow),
		{from = NOW - 1000, to = NOW - 500, hits = 0, opportunities = 10, log_ms_mean = math.ln(30_050.0)},
		"core",
		{from = NOW - 1000, to = NOW - 500, hits = 0, opportunities = 10, log_ms_mean = 0.0}, true),
		"")
	fs := lf_get(id_slow)
	testing.expect(t, len(fs.history) > 0 && strings.contains(fs.history[len(fs.history) - 1].what, "30000ms mean in 10"))
	testing.expect_value(t, loop_findings_check(), "")
}
