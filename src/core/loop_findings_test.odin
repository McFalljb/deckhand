package core

// Loop v4's finding store (loop_findings.odin): the transition table (every move §1.3 lists is
// allowed, every other refused), its guards, compare-and-set, the file (unreadable kept aside,
// one bad entry skipped, a newer Deckhand's file not lost, the 300 cap, pruning) and fix_seed; a
// new attempt starts with none of the last one's facts, and a roll back needs its own revert.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:sys/posix"
import "core:testing"

@(private = "file")
LF_ALL :: ~bit_set[Finding_State]{}

@(private = "file")
lf_setup :: proc(t: ^testing.T) -> string {
	dir := tk_dir(t, "loopf")
	tk_home(t, dir)
	loop_store_reset_for_test()
	testing.cleanup(t, proc(_: rawptr) {
		loop_store_reset_for_test()
		loop_now_for_test = 0
	}, nil)
	loop_now_for_test = 1765400000
	return loop_findings_path()
}

@(private = "file")
lf_held :: proc(key: string, kind := "pr") -> Finding {
	return {state = "found", phase = "held", source = {kind = "investigator"}, title = fmt.tprintf("problem %s", key), target = {key = key}, fix = {kind = kind}}
}

@(private = "file")
lf_add :: proc(t: ^testing.T, f: Finding) -> string {
	id, err := loop_finding_add(f)
	testing.expectf(t, err == "", "add %s: %s", f.target.key, err)
	return id
}

@(private = "file")
lf_get :: proc(id: string) -> Finding {
	f, _ := loop_finding_get(id)
	return f
}

// Moves id from wherever it is (its current v).
@(private = "file")
lf_move :: proc(id: string, to: Finding_State, phase: string, edit: proc(f: ^Finding, data: rawptr) -> string = nil) -> string {
	return loop_transition(id, lf_get(id).v, to, phase, "core", "", edit)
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

// Every (state, phase) → (state, phase) pair: the moves allowed are exactly §1.3's rows (and the
// phase moves inside a state the workers make). A pair not listed here is refused.
@(test)
loop_transition_table :: proc(t: ^testing.T) {
	WANT :: []string {
		"found/held -> found",
		"found -> fixing/queued", "found/stale_closed -> fixing/queued", // 3
		"found -> live", "found/stale_closed -> live", // 3a, 3b
		"found -> merged/waiting_update", "found/stale_closed -> merged/waiting_update", // 3b
		"fixing/queued -> fixing/waiting_wip", "fixing/queued -> fixing/lane_open", "fixing/queued -> fixing/lane_failed", // 4, 5
		"fixing/waiting_wip -> fixing/queued", "fixing/waiting_wip -> fixing/lane_open",
		"fixing/lane_open -> fixing/pr_open", "fixing/lane_open -> fixing/ci_running", "fixing/lane_open -> fixing/lane_failed", // 6
		"fixing/rolling_back -> fixing/pr_open", "fixing/rolling_back -> fixing/ci_running", "fixing/rolling_back -> fixing/lane_failed",
		"fixing/pr_open -> fixing/ci_running", "fixing/pr_open -> fixing/lane_failed",
		"fixing/ci_running -> fixing/ci_failed", "fixing/ci_running -> fixing/reviewing", // 7
		"fixing/ci_failed -> fixing/ci_running", "fixing/reviewing -> fixing/ci_running", "fixing/changes_requested -> fixing/ci_running", // a new push
		"fixing/reviewing -> fixing/changes_requested", "fixing/reviewing -> ready", // 8
		"fixing/queued -> found", "fixing/waiting_wip -> found", "fixing/lane_open -> found", "fixing/pr_open -> found", "fixing/ci_running -> found", // 9: Stop
		"fixing/ci_failed -> found", "fixing/reviewing -> found", "fixing/changes_requested -> found", "fixing/lane_failed -> found", "fixing/rolling_back -> found",
		"fixing/lane_failed -> fixing/queued", "fixing/ci_failed -> fixing/queued", "fixing/changes_requested -> fixing/queued", // 10: Fix again
		"ready -> fixing/queued", "ready/merge_failed -> fixing/queued",
		"ready -> fixing/ci_running", "ready/merge_failed -> fixing/ci_running", // a new push
		"ready -> ready/merging", // 11
		"ready/merge_failed -> ready",
		"ready/merging -> ready/merge_failed", "ready/merging -> merged/waiting_update", "ready/merging -> merged/waiting_manual", "ready/merging -> merged/waiting_merge_probe", // 12
		"merged/waiting_update -> merged/waiting_manual", "merged/waiting_update -> merged/waiting_merge_probe",
		"merged/waiting_manual -> merged/waiting_update", "merged/waiting_manual -> merged/waiting_merge_probe",
		"merged/waiting_merge_probe -> merged/waiting_update", "merged/waiting_merge_probe -> merged/waiting_manual",
		"merged/waiting_update -> live", "merged/waiting_manual -> live", "merged/waiting_merge_probe -> live", // 13
		"merged/waiting_update -> didnt_help/rolled_back", "merged/waiting_manual -> didnt_help/rolled_back", "merged/waiting_merge_probe -> didnt_help/rolled_back", // 18: the revert merged
		"live -> measuring", // 14
		"measuring -> worked", "measuring -> didnt_help", "measuring -> didnt_help/worse", "measuring -> inconclusive/recheck", // 15 (inconclusive: one more window first)
		"inconclusive/recheck -> worked", "inconclusive/recheck -> didnt_help", "inconclusive/recheck -> didnt_help/worse", "inconclusive/recheck -> inconclusive/final", // 16
		"worked -> worked/came_back", // 17
		"worked/came_back -> fixing/queued", "didnt_help -> fixing/queued", "didnt_help/worse -> fixing/queued", "didnt_help/rolled_back -> fixing/queued", // Fix again
		"measuring -> fixing/rolling_back", "worked -> fixing/rolling_back", "worked/came_back -> fixing/rolling_back", "didnt_help -> fixing/rolling_back", "didnt_help/worse -> fixing/rolling_back", // 18
		"fixing/rolling_back -> didnt_help/rolled_back",
		"measuring -> didnt_help/rolled_back", "worked -> didnt_help/rolled_back", "worked/came_back -> didnt_help/rolled_back", "didnt_help -> didnt_help/rolled_back", "didnt_help/worse -> didnt_help/rolled_back", // 18a
		"found -> later/grows", "found -> later/date", "found/stale_closed -> later/grows", "found/stale_closed -> later/date", // 19
		"didnt_help -> later/grows", "didnt_help -> later/date", "didnt_help/worse -> later/grows", "didnt_help/worse -> later/date",
		"worked/came_back -> later/grows", "worked/came_back -> later/date",
		"later/grows -> found", "later/date -> found", "later/grows -> not_this/went_quiet", "later/date -> not_this/went_quiet", // 20
		"not_this/not_a_problem -> found", "not_this/already_handled -> found", "not_this/not_worth_it -> found", "not_this/wrong_fix -> found", "not_this/wrong_repo -> found", "not_this/went_quiet -> found", // 22
		"ready -> found/stale_closed", "ready/merge_failed -> found/stale_closed", // 23
		"didnt_help -> didnt_help/kept", "didnt_help/worse -> didnt_help/kept", // 24
	}
	REASONS :: []string{"not_a_problem", "already_handled", "not_worth_it", "wrong_fix", "wrong_repo"}
	want := make([dynamic]string, context.temp_allocator)
	append(&want, ..WANT)
	for from in ([]string{"found", "found/stale_closed", "later/grows", "later/date", "didnt_help", "didnt_help/worse", "didnt_help/rolled_back", "didnt_help/kept"}) {
		for r in REASONS do append(&want, fmt.tprintf("%s -> not_this/%s", from, r)) // 21
	}
	got := make([dynamic]string, context.temp_allocator)
	for from in Finding_State do for fp in LOOP_PHASES[from] do for to in Finding_State do for tp in LOOP_PHASES[to] {
		if loop_move_allowed(from, fp, to, tp) {
			l := proc(s: Finding_State, p: string) -> string {return p == "" ? LOOP_STATE_NAMES[s] : fmt.tprintf("%s/%s", LOOP_STATE_NAMES[s], p)}
			append(&got, fmt.tprintf("%s -> %s", l(from, fp), l(to, tp)))
		}
	}
	slice.sort(want[:])
	slice.sort(got[:])
	for w in want do if !slice.contains(got[:], w) do testing.expectf(t, false, "refused, but §1.3 allows it: %s", w)
	for g in got do if !slice.contains(want[:], g) do testing.expectf(t, false, "allowed, but not in §1.3: %s", g)
}

@(test)
loop_transition_moves_and_refuses :: proc(t: ^testing.T) {
	lf_setup(t)
	id := lf_add(t, lf_held("err:read:enoent"))
	f := lf_get(id)
	testing.expect(t, loop_id_ok(id) && f.v == 1 && f.state == "found" && f.phase == "held" && f.surfaced_at == 0)
	// not in the table, with its words; a stale v
	testing.expect_value(t, lf_move(id, .Ready, "merging"), "cannot merge a found fix")
	testing.expect_value(t, lf_move(id, .Measuring, ""), "cannot measure a found fix")
	testing.expect_value(t, loop_transition(id, 7, .Found, "", "core", ""), "changed since you looked")
	testing.expect_value(t, loop_transition("f_000000000000", 1, .Found, "", "core", ""), "no such fix")
	testing.expect_value(t, lf_move(id, .Found, "nonsense"), "cannot reopen a found fix")
	// row 2 surfaces it; row 3 starts a lane (attempt 1)
	testing.expect_value(t, lf_move(id, .Found, ""), "")
	f = lf_get(id)
	testing.expect(t, f.v == 2 && f.surfaced_at == 1765400000, "surfaced")
	testing.expect_value(t, loop_transition(id, 2, .Fixing, "queued", "user (phone)", ""), "")
	f = lf_get(id)
	testing.expect(t, f.v == 3 && f.lane.attempt == 1 && f.state == "fixing" && f.phase == "queued")
	last := f.history[len(f.history) - 1]
	testing.expect_value(t, last, Finding_Event{at = 1765400000, from = "found", to = "fixing/queued", by = "user (phone)"})
	// the same v a second time: refused (one writer wins)
	testing.expect_value(t, loop_transition(id, 2, .Found, "", "user (mac)", ""), "changed since you looked")
	// Stop, then Fix it twice more: a fourth start is refused
	for i in 2 ..= 3 {
		testing.expect_value(t, lf_move(id, .Found, ""), "")
		testing.expect_value(t, lf_move(id, .Fixing, "queued"), "")
		testing.expect_value(t, lf_get(id).lane.attempt, i)
	}
	testing.expect_value(t, lf_move(id, .Fixing, "lane_open"), "")
	testing.expect_value(t, lf_move(id, .Fixing, "lane_failed"), "")
	testing.expect_value(t, lf_move(id, .Fixing, "queued"), "tried 3 times already")
	testing.expect_value(t, lf_get(id).phase, "lane_failed")
	reset :: proc(f: ^Finding, _: rawptr) -> string {f.lane.attempt = 0; return ""}
	testing.expect_value(t, loop_finding_update(id, lf_get(id).v, reset, nil), "an edit cannot change a finding's id, state, phase, history, attempts or revert")
	testing.expect_value(t, lf_move(id, .Fixing, "queued", reset), "an edit cannot change a finding's id, state, phase, history, attempts or revert")
	testing.expect_value(t, lf_get(id).lane.attempt, 3)

	// Fix it on a data change goes through Apply, not a lane
	dw := lf_add(t, lf_held("poll:sleep", "data_write"))
	testing.expect_value(t, lf_move(dw, .Found, ""), "")
	testing.expect_value(t, lf_move(dw, .Fixing, "queued"), "only a code fix opens a lane")
	testing.expect_value(t, lf_move(dw, .Live, ""), "the change is not recorded")
	applied :: proc(f: ^Finding, _: rawptr) -> string {
		f.data_change.ledger_change_id = 42
		f.probe = {kind = "ledger_change", passed = true}
		f.effective_at = 1765400000
		return ""
	}
	testing.expect_value(t, lf_move(dw, .Live, "", applied), "")
	testing.expect(t, lf_get(dw).data_change.ledger_change_id == 42)
	testing.expect_value(t, lf_move(dw, .Fixing, "rolling_back"), "cannot roll back a live fix")
	testing.expect_value(t, lf_move(dw, .Measuring, ""), "the before window is not recorded")
	// a guard turns on without a lane
	g := lf_add(t, lf_held("err:git:push", "guard"))
	testing.expect_value(t, lf_move(g, .Found, ""), "")
	testing.expect_value(t, lf_move(g, .Merged, "waiting_update"), "")
	// an edit's error is returned, nothing written
	no :: proc(f: ^Finding, _: rawptr) -> string {f.title = "x"; return "no"}
	v := lf_get(g).v
	testing.expect_value(t, lf_move(g, .Live, "", no), "no")
	testing.expect_value(t, lf_get(g).v, v)
	testing.expect_value(t, lf_get(g).title, "problem err:git:push")
	// an edit may not move the state itself
	sneaky :: proc(f: ^Finding, _: rawptr) -> string {f.state = "worked"; return ""}
	testing.expect_value(t, loop_finding_update(g, v, sneaky, nil), "an edit cannot change a finding's id, state, phase, history, attempts or revert")
	fine :: proc(f: ^Finding, _: rawptr) -> string {f.cause = "because"; return ""}
	testing.expect_value(t, loop_finding_update(g, v, fine, nil), "")
	testing.expect(t, lf_get(g).cause == "because" && lf_get(g).v == v + 1)
	// a field over its bound is refused
	long :: proc(f: ^Finding, _: rawptr) -> string {f.title = strings.repeat("x", 121, context.temp_allocator); return ""}
	testing.expect_value(t, loop_finding_update(g, v + 1, long, nil), "the title must be one line of at most 120 bytes")
}

// Ready and Merge need CI and the reviewer at the PR's head, and ≤400 lines; the merge needs its
// commit; the outcome moves need their facts.
@(test)
loop_transition_guards :: proc(t: ^testing.T) {
	lf_setup(t)
	id := lf_add(t, lf_held("err:read:enoent"))
	for step in ([]struct {
			s: Finding_State,
			p: string,
		}{{.Found, ""}, {.Fixing, "queued"}, {.Fixing, "lane_open"}, {.Fixing, "pr_open"}, {.Fixing, "ci_running"}, {.Fixing, "reviewing"}}) {
		testing.expect_value(t, lf_move(id, step.s, step.p), "")
	}
	Facts :: struct {
		ci, ci_sha, review, review_sha: string,
		lines:                          int,
	}
	set :: proc(f: ^Finding, data: rawptr) -> string {
		x := (^Facts)(data)
		f.pr = {number = 461, head_sha = "aaaaaaa", ci = x.ci, ci_sha = x.ci_sha, review = x.review, review_sha = x.review_sha, additions = x.lines}
		return ""
	}
	try :: proc(id: string, to: Finding_State, phase: string, x: Facts) -> string {
		x := x
		return loop_transition(id, lf_get(id).v, to, phase, "core", "", set, &x)
	}
	testing.expect_value(t, try(id, .Ready, "", {"failure", "aaaaaaa", "approve", "aaaaaaa", 10}), "CI has not passed at the PR's head")
	testing.expect_value(t, try(id, .Ready, "", {"success", "bbbbbbb", "approve", "aaaaaaa", 10}), "CI has not passed at the PR's head")
	testing.expect_value(t, try(id, .Ready, "", {"success", "aaaaaaa", "approve", "bbbbbbb", 10}), "the reviewer has not approved the PR's head")
	testing.expect_value(t, try(id, .Ready, "", {"success", "aaaaaaa", "changes", "aaaaaaa", 10}), "the reviewer has not approved the PR's head")
	testing.expect_value(t, try(id, .Ready, "", {"success", "aaaaaaa", "approve", "aaaaaaa", 401}), "over 400 changed lines")
	testing.expect_value(t, try(id, .Ready, "", {"success", "aaaaaaa", "approve", "aaaaaaa", 400}), "")
	// Merge re-checks the same facts
	testing.expect_value(t, try(id, .Ready, "merging", {"success", "aaaaaaa", "approve", "bbbbbbb", 400}), "the reviewer has not approved the PR's head")
	testing.expect_value(t, lf_move(id, .Ready, "merging"), "")
	testing.expect_value(t, lf_move(id, .Merged, "waiting_update"), "no merge commit recorded")
	merged :: proc(f: ^Finding, _: rawptr) -> string {f.pr.merged_sha = "ccccccc"; return ""}
	testing.expect_value(t, lf_move(id, .Merged, "waiting_update", merged), "")
	testing.expect_value(t, lf_move(id, .Live, ""), "the probe has not passed")
	testing.expect_value(t, lf_move(id, .Didnt_Help, "rolled_back"), "no revert merged")
	live :: proc(f: ^Finding, _: rawptr) -> string {f.probe = {kind = "deckhand_build", passed = true}; f.effective_at = 1765400000; return ""}
	testing.expect_value(t, lf_move(id, .Live, "", live), "")
	pre :: proc(f: ^Finding, _: rawptr) -> string {f.outcome.pre = {from = 1, to = 1765500000, hits = 9}; return ""}
	testing.expect_value(t, lf_move(id, .Measuring, "", pre), "")
	testing.expect_value(t, lf_move(id, .Worked, ""), "the verdict does not say so")
	worked :: proc(f: ^Finding, _: rawptr) -> string {f.outcome.verdict = "worked"; return ""}
	testing.expect_value(t, lf_move(id, .Worked, "", worked), "")
	testing.expect_value(t, lf_move(id, .Worked, "came_back"), "")
	testing.expect_value(t, lf_move(id, .Later, "date"), "Later needs grows or date")
	later :: proc(f: ^Finding, _: rawptr) -> string {f.later.mode = "grows"; return ""}
	testing.expect_value(t, lf_move(id, .Later, "grows", later), "")
	testing.expect_value(t, lf_move(id, .Not_This, "wrong_repo"), "")
	testing.expect_value(t, lf_move(id, .Found, ""), "")
	h := lf_get(id).history
	testing.expect_value(t, len(h), 17)
	testing.expect_value(t, h[0].to, "found/held")
	testing.expect_value(t, h[len(h) - 1], Finding_Event{at = 1765400000, from = "not_this/wrong_repo", to = "found", by = "core"})
	// history keeps the last 40
	for _ in 0 ..< 30 {
		testing.expect_value(t, lf_move(id, .Later, "grows", later), "")
		testing.expect_value(t, lf_move(id, .Found, ""), "")
	}
	h = lf_get(id).history
	testing.expect_value(t, len(h), LOOP_HISTORY_MAX)
	testing.expect_value(t, h[len(h) - 1].from, "later/grows")
}

// One open finding per target; a new finding starts held (or a seed merged or live).
@(test)
loop_finding_add_rules :: proc(t: ^testing.T) {
	lf_setup(t)
	a := lf_add(t, lf_held("err:a"))
	_, err := loop_finding_add(lf_held("err:a"))
	testing.expect_value(t, err, fmt.tprintf("already a finding for err:a (%s)", a))
	other := lf_held("err:a")
	other.target.filters.harness = "claude"
	lf_add(t, other) // another cell is another target
	f := lf_held("err:b")
	f.phase = ""
	_, err = loop_finding_add(f)
	testing.expect_value(t, err, "a new finding cannot start found")
	f = lf_held("err:b")
	f.state, f.phase = "live", ""
	_, err = loop_finding_add(f)
	testing.expect_value(t, err, "a new finding cannot start live")
	f = lf_held("err:b")
	f.evidence = {{ref = "not-a-ref", quote = "x"}}
	_, err = loop_finding_add(f)
	testing.expect_value(t, err, `not a session reference: "not-a-ref"`)
	f.evidence = {{ref = "sess_569a0c1d2e3f4a5b#41", quote = "read: ENOENT"}}
	lf_add(t, f)
	// a draft too deep for the file to be read back: refused, not written
	f = lf_held("err:deep")
	deep: json.Value = json.Integer(1)
	for _ in 0 ..< 62 { // one entry reads back at this depth; the whole file would not
		arr := make(json.Array, 1, context.temp_allocator)
		arr[0] = deep
		deep = arr
	}
	f.fix.data_write = deep
	_, err = loop_finding_add(f)
	testing.expect_value(t, err, "the finding cannot be stored")
	f = lf_held("err:c")
	f.title = "two\nlines"
	_, err = loop_finding_add(f)
	testing.expect_value(t, err, "the title must be one line of at most 120 bytes")
	// dismissed: a new finding for the same target may be added (the investigator's dedupe decides)
	testing.expect_value(t, lf_move(a, .Found, ""), "")
	testing.expect_value(t, lf_move(a, .Not_This, "not_a_problem"), "")
	a2 := lf_add(t, lf_held("err:a"))
	// and the dismissed one cannot be restored beside it
	testing.expect_value(t, lf_move(a, .Found, ""), fmt.tprintf("already a finding for err:a (%s)", a2))
	testing.expect_value(t, len(loop_findings_list(LF_ALL)), 4)
	testing.expect_value(t, len(loop_findings_list({.Not_This})), 1)
	testing.expect_value(t, len(loop_findings_list({.Found})), 3)
}

// The file: written 0600 and read back by a new process; an unreadable one moved aside, one bad
// entry skipped (the file copied aside once), a newer Deckhand's file read and kept.
@(test)
loop_findings_file :: proc(t: ^testing.T) {
	path := lf_setup(t)
	id := lf_add(t, lf_held("err:a"))
	st: posix.stat_t
	testing.expect(t, posix.stat(strings.clone_to_cstring(path, context.temp_allocator), &st) == .OK)
	testing.expect(t, u32(transmute(posix._mode_t)st.st_mode) & 0o777 == 0o600, "0600")
	v0 := loop_findings_version()
	loop_store_reset_for_test()
	f, ok := loop_finding_get(id)
	testing.expect(t, ok && f.target.key == "err:a" && f.v == 1, "read back")
	testing.expect(t, loop_findings_version() != 0 && v0 != 0)

	// unreadable: empty, and moved aside at the next save (never written over)
	tk_write(path, `{"version":1,"findings":{}}`)
	loop_store_reset_for_test()
	testing.expect_value(t, len(loop_findings_list(LF_ALL)), 0)
	lf_add(t, lf_held("err:b"))
	n, kept := lf_aside(path)
	testing.expect(t, n == 1 && kept == `{"version":1,"findings":{}}`, "kept aside")

	// one bad entry (a wrong type; a state this Deckhand does not know; a duplicate id): the rest load
	good := `{"id":"f_0123456789ab","v":3,"state":"measuring","phase":"","title":"t","target":{"key":"err:x"}}`
	bad := strings.concatenate({`{"version":1,"findings":[`, good, `,{"id":5},{"id":"f_zzzzzzzzzzzz","v":1,"state":"exploded","title":"t","target":{"key":"err:y"}},`, good, `,7]}`}, context.temp_allocator)
	tk_write(path, bad)
	loop_store_reset_for_test()
	list := loop_findings_list(LF_ALL)
	testing.expect(t, len(list) == 1 && list[0].id == "f_0123456789ab" && list[0].v == 3, "the good entry")
	testing.expect_value(t, loop_transition("f_0123456789ab", 3, .Didnt_Help, "", "core", "", proc(f: ^Finding, _: rawptr) -> string {f.outcome.verdict = "didnt_help"; return ""}), "")
	n, kept = lf_aside(path)
	testing.expect(t, n == 1 && kept == bad, "copied aside before the first save")
	loop_store_reset_for_test()
	testing.expect_value(t, lf_get("f_0123456789ab").state, "didnt_help")
	testing.expect_value(t, lf_move("f_0123456789ab", .Didnt_Help, "kept"), "")
	n, _ = lf_aside(path)
	testing.expect_value(t, n, 0) // once

	// a newer Deckhand's file: its entries are read (unknown keys skipped), the file copied aside
	// before the first save, so nothing it holds is lost
	newer := `{"version":2,"findings":[{"id":"f_0123456789ac","v":1,"state":"found","phase":"held","title":"t","target":{"key":"err:z"},"new_field":{"a":1}}],"new_list":[1]}`
	tk_write(path, newer)
	loop_store_reset_for_test()
	testing.expect_value(t, lf_get("f_0123456789ac").target.key, "err:z")
	testing.expect_value(t, lf_move("f_0123456789ac", .Found, ""), "")
	n, kept = lf_aside(path)
	testing.expect(t, n == 1 && kept == newer, "the newer file kept")

	// a link is not followed
	loop_store_reset_for_test()
	os.remove(path)
	other := fmt.tprintf("%s.real", path)
	tk_write(other, newer)
	testing.expect(t, os.symlink(other, path) == nil)
	testing.expect_value(t, len(loop_findings_list(LF_ALL)), 0)
}

@(private = "file")
lf_done :: proc(t: ^testing.T, key: string) -> string {
	id, err := loop_fix_seed({title = "seeded", target = {key = key}, probe = {kind = "merged"}, effective_at = 1765000000})
	testing.expect_value(t, err, "")
	testing.expect_value(t, lf_move(id, .Measuring, "", proc(f: ^Finding, _: rawptr) -> string {f.outcome.pre.to = 1765000000; return ""}), "")
	testing.expect_value(t, lf_move(id, .Inconclusive, "recheck", proc(f: ^Finding, _: rawptr) -> string {f.outcome.verdict = "inconclusive"; f.outcome.verdict_at = 1765100000; return ""}), "")
	testing.expect_value(t, lf_move(id, .Inconclusive, "final", proc(f: ^Finding, _: rawptr) -> string {f.outcome.verdict_at = 1765200000; return ""}), "")
	return id
}

// At most 300: when full, Done findings make room, oldest first; nothing else is dropped.
@(test)
loop_findings_cap :: proc(t: ^testing.T) {
	lf_setup(t)
	old := lf_done(t, "err:old")
	loop_now_for_test += 10
	young := lf_done(t, "err:young")
	later := lf_add(t, lf_held("err:later"))
	testing.expect_value(t, lf_move(later, .Found, ""), "")
	testing.expect_value(t, lf_move(later, .Later, "date", proc(f: ^Finding, _: rawptr) -> string {f.later.mode = "date"; return ""}), "")
	for i in 3 ..< LOOP_FINDINGS_MAX do lf_add(t, lf_held(fmt.tprintf("err:%d", i)))
	lf_add(t, lf_held("err:one-more"))
	_, ok := loop_finding_get(old)
	testing.expect(t, !ok, "the oldest Done one went")
	_, ok = loop_finding_get(young)
	testing.expect(t, ok, "the younger one stays")
	lf_add(t, lf_held("err:two-more"))
	_, ok = loop_finding_get(young)
	testing.expect(t, !ok, "then the next")
	_, err := loop_finding_add(lf_held("err:three-more"))
	testing.expect_value(t, err, "already 300 findings")
	testing.expect_value(t, len(loop_findings_list(LF_ALL)), LOOP_FINDINGS_MAX)
	_, ok = loop_finding_get(later)
	testing.expect(t, ok, "Later is not Done")
}

// A Done finding unchanged for 180 days goes at the next write, full or not.
@(test)
loop_findings_prune_old :: proc(t: ^testing.T) {
	lf_setup(t)
	d1 := lf_done(t, "err:d1")
	f := lf_add(t, lf_held("err:f"))
	loop_now_for_test += 2 * 86400
	d2 := lf_done(t, "err:d2")
	loop_now_for_test += 179 * 86400
	testing.expect_value(t, lf_move(f, .Found, ""), "")
	_, ok := loop_finding_get(d1)
	testing.expect(t, !ok, "181 days: pruned")
	_, ok = loop_finding_get(d2)
	testing.expect(t, ok, "179 days: kept")
	loop_store_reset_for_test()
	testing.expect_value(t, len(loop_findings_list(LF_ALL)), 2)
}

// The 7 retro fixes are seeded as merged (waiting for the probe) or live (effective_at known);
// seeding twice adds nothing.
@(test)
loop_fix_seed_retro :: proc(t: ^testing.T) {
	lf_setup(t)
	seeds := []Fix_Seed {
		{title = "read waits for a running sibling", target = {key = "err:read:enoent", tools = {"read"}}, pr_url = "https://github.com/o/deckhand/pull/461", merged_sha = "7c41d2e0", merged_at = 1765300000, probe = {kind = "deckhand_build"}},
		{title = "poll sleep", target = {key = "poll:sleep", tools = {"bash"}}, probe = {kind = "merged"}, effective_at = 1765000000},
		{title = "slow find", target = {key = "slow:find"}, probe = {kind = "argv", argv = {"/usr/bin/true"}}},
		{title = "git push", target = {key = "err:git:push"}, probe = {kind = "merged"}},
		{title = "python exit", target = {key = "err:python3:exit_1"}, probe = {kind = "merged"}},
		{title = "rg pattern", target = {key = "err:rg:regex"}, probe = {kind = "merged"}},
		{title = "edit stale", target = {key = "err:edit:stale"}, probe = {kind = "deckhand_build"}, effective_at = 1765100000},
	}
	ids: [7]string
	for s, i in seeds {
		id, err := loop_fix_seed(s)
		testing.expectf(t, err == "", "seed %d: %s", i, err)
		ids[i] = id
	}
	f := lf_get(ids[0])
	testing.expect(t, f.state == "merged" && f.phase == "waiting_update" && f.source.kind == "seed" && f.fix.kind == "pr" && f.pr.number == 461 && f.pr.merged_sha == "7c41d2e0" && f.effective_at == 0)
	f = lf_get(ids[1])
	testing.expect(t, f.state == "live" && f.phase == "" && f.effective_at == 1765000000 && f.probe.passed)
	testing.expect_value(t, lf_get(ids[2]).phase, "waiting_merge_probe")
	testing.expect_value(t, len(loop_findings_list({.Merged, .Live})), 7)
	_, err := loop_fix_seed(seeds[0])
	testing.expect_value(t, err, fmt.tprintf("already a finding for err:read:enoent (%s)", ids[0]))
	for bad in ([]struct {
			s:   Fix_Seed,
			err: string,
		}{
			{{title = "t", target = {key = "k"}, probe = {kind = "vibes"}}, "the probe must be deckhand_build, merged, argv, guard_live or ledger_change"},
			{{title = "t", target = {key = "k"}, probe = {kind = "merged"}, merged_sha = "HEAD"}, "merged_sha is not a commit"},
			{{title = "t", target = {key = "k"}, probe = {kind = "merged"}, pr_url = "https://example.com/pull/1"}, "pr_url is not a GitHub pull request"},
			{{title = "", target = {key = "k"}, probe = {kind = "merged"}}, "the title must be one line of at most 120 bytes"},
			{{title = "t", probe = {kind = "merged"}}, "the target key must be one line of at most 200 bytes"},
		}) {
		_, err = loop_fix_seed(bad.s)
		testing.expect_value(t, err, bad.err)
	}
	// the seeds survive a restart
	loop_store_reset_for_test()
	testing.expect_value(t, len(loop_findings_list(LF_ALL)), 7)
	// a seed that has its verdict is not seeded again
	testing.expect_value(t, lf_move(ids[1], .Measuring, "", proc(f: ^Finding, _: rawptr) -> string {f.outcome.pre.to = 1765000000; return ""}), "")
	testing.expect_value(t, lf_move(ids[1], .Worked, "", proc(f: ^Finding, _: rawptr) -> string {f.outcome.verdict = "worked"; return ""}), "")
	testing.expect(t, loop_finding_done(lf_get(ids[1])), "done")
	_, err = loop_fix_seed(seeds[1])
	testing.expect_value(t, err, fmt.tprintf("already a finding for poll:sleep (%s)", ids[1]))
	testing.expect_value(t, len(loop_findings_list(LF_ALL)), 7)
}

// What is checked is what the file reads back: an invalid byte is stored as U+FFFD (3 bytes), so
// a 119-byte title and 0xff is refused (the old record kept), not written and lost at the reload.
@(test)
loop_findings_checked_as_stored :: proc(t: ^testing.T) {
	path := lf_setup(t)
	f := lf_held("err:a")
	f.title = strings.concatenate({strings.repeat("x", 119, context.temp_allocator), "\xff"}, context.temp_allocator)
	_, err := loop_finding_add(f)
	testing.expect_value(t, err, "the title must be one line of at most 120 bytes")
	testing.expect(t, !os.exists(path), "nothing written")
	id := lf_add(t, lf_held("err:a"))
	v := lf_get(id).v
	bad :: proc(f: ^Finding, _: rawptr) -> string {
		f.title = strings.concatenate({strings.repeat("x", 119, context.temp_allocator), "\xff"}, context.temp_allocator)
		return ""
	}
	testing.expect_value(t, loop_finding_update(id, v, bad, nil), "the title must be one line of at most 120 bytes")
	testing.expect(t, lf_get(id).v == v && lf_get(id).title == "problem err:a", "the old record")
	// a short one is stored as it reads back: the cache and the file agree
	short :: proc(f: ^Finding, _: rawptr) -> string {f.title = "bad \xff byte"; return ""}
	testing.expect_value(t, loop_finding_update(id, v, short, nil), "")
	testing.expect_value(t, lf_get(id).title, "bad \uFFFD byte")
	loop_store_reset_for_test()
	testing.expect_value(t, lf_get(id).title, "bad \uFFFD byte")
	testing.expect_value(t, len(loop_findings_list(LF_ALL)), 1)
}

// An edit may not give an open finding the target another open one has, nor rewrite its history.
@(test)
loop_finding_edit_target_and_history :: proc(t: ^testing.T) {
	lf_setup(t)
	a := lf_add(t, lf_held("err:a"))
	b := lf_add(t, lf_held("err:b"))
	to_a :: proc(f: ^Finding, _: rawptr) -> string {f.target.key = "err:a"; return ""}
	testing.expect_value(t, loop_finding_update(b, lf_get(b).v, to_a, nil), fmt.tprintf("already a finding for err:a (%s)", a))
	testing.expect_value(t, lf_move(b, .Found, "", to_a), fmt.tprintf("already a finding for err:a (%s)", a))
	testing.expect(t, lf_get(b).target.key == "err:b" && lf_get(b).phase == "held", "b unchanged")
	to_c :: proc(f: ^Finding, _: rawptr) -> string {f.target.key = "err:c"; return ""}
	testing.expect_value(t, loop_finding_update(b, lf_get(b).v, to_c, nil), "")
	// a dismissed finding may take the open one's target (it is not open)
	testing.expect_value(t, lf_move(b, .Found, ""), "")
	testing.expect_value(t, lf_move(b, .Not_This, "not_a_problem"), "")
	testing.expect_value(t, loop_finding_update(b, lf_get(b).v, to_a, nil), "")
	// the history's length kept, its contents changed: refused
	forge :: proc(f: ^Finding, _: rawptr) -> string {
		h := make([]Finding_Event, len(f.history), context.temp_allocator)
		copy(h, f.history)
		h[0].by = "user (phone)"
		f.history = h
		return ""
	}
	v := lf_get(a).v
	testing.expect_value(t, loop_finding_update(a, v, forge, nil), "an edit cannot change a finding's id, state, phase, history, attempts or revert")
	testing.expect(t, lf_get(a).v == v && lf_get(a).history[0].by == "investigator", "history unchanged")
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
	limit := N * size_of(Finding) / 4
	testing.expect(t, 2 * N * size_of(json.Value) < limit, "the parse fits under the limit")
	rec := Lf_Biggest{inner = context.temp_allocator, limit = limit}
	{
		context.temp_allocator = runtime.Allocator{lf_biggest_proc, &rec}
		testing.expect_value(t, len(loop_findings_list(LF_ALL)), 0)
	}
	testing.expectf(t, rec.biggest <= limit, "allocated %d bytes at once (limit %d)", rec.biggest, limit)
}

// Walks a pr finding from wherever it is through a lane to ready (CI and review at head), using
// head as the PR's head.
@(private = "file")
lf_to_ready :: proc(t: ^testing.T, id: string, head: string) {
	for step in ([]struct {
			s: Finding_State,
			p: string,
		}{{.Fixing, "lane_open"}, {.Fixing, "pr_open"}, {.Fixing, "ci_running"}, {.Fixing, "reviewing"}}) {
		testing.expect_value(t, lf_move(id, step.s, step.p), "")
	}
	facts :: proc(f: ^Finding, data: rawptr) -> string {
		h := (^string)(data)^
		f.pr = {number = 7, head_sha = h, ci = "success", ci_sha = h, review = "approve", review_sha = h, additions = 10}
		return ""
	}
	h := head
	testing.expect_value(t, loop_transition(id, lf_get(id).v, .Ready, "", "core", "", facts, &h), "")
}

// A new attempt starts with no PR, CI, review, merge, probe pass, effective date or outcome from
// the last one; its history is kept.
@(test)
loop_attempt_starts_fresh :: proc(t: ^testing.T) {
	lf_setup(t)
	id := lf_add(t, lf_held("err:a"))
	testing.expect_value(t, lf_move(id, .Found, ""), "")
	testing.expect_value(t, lf_move(id, .Fixing, "queued"), "")
	lf_to_ready(t, id, "aaaaaaa")
	testing.expect_value(t, lf_move(id, .Ready, "merging"), "")
	testing.expect_value(t, lf_move(id, .Merged, "waiting_update", proc(f: ^Finding, _: rawptr) -> string {f.pr.merged_sha = "ccccccc"; return ""}), "")
	testing.expect_value(t, lf_move(id, .Live, "", proc(f: ^Finding, _: rawptr) -> string {f.probe.passed = true; f.probe.kind = "merged"; f.effective_at = 1765300000; return ""}), "")
	testing.expect_value(t, lf_move(id, .Measuring, "", proc(f: ^Finding, _: rawptr) -> string {f.outcome.pre.to = 1765300000; return ""}), "")
	testing.expect_value(t, lf_move(id, .Didnt_Help, "", proc(f: ^Finding, _: rawptr) -> string {f.outcome.verdict = "didnt_help"; f.outcome.verdict_at = 1765390000; return ""}), "")
	hist := len(lf_get(id).history)
	// Fix again: nothing of the last attempt carries over
	testing.expect_value(t, lf_move(id, .Fixing, "queued"), "")
	f := lf_get(id)
	testing.expect_value(t, f.lane.attempt, 2)
	testing.expect(t, f.pr == {} && !f.probe.passed && f.probe.kind == "merged" && f.effective_at == 0, "no PR or probe pass")
	testing.expect(t, f.outcome.verdict == "" && f.outcome.pre.to == 0 && f.outcome.verdict_at == 0, "no outcome")
	testing.expect_value(t, len(f.history), hist + 1)
	testing.expect_value(t, f.history[0].to, "found/held")
	// every guard needs the new attempt's own facts
	for step in ([]struct {
			s: Finding_State,
			p: string,
		}{{.Fixing, "lane_open"}, {.Fixing, "pr_open"}, {.Fixing, "ci_running"}, {.Fixing, "reviewing"}}) {
		testing.expect_value(t, lf_move(id, step.s, step.p), "")
	}
	testing.expect_value(t, lf_move(id, .Ready, ""), "CI has not passed at the PR's head")
	testing.expect_value(t, lf_move(id, .Fixing, "ci_running"), "")
	testing.expect_value(t, lf_move(id, .Fixing, "reviewing"), "")
	h := "bbbbbbb"
	facts :: proc(f: ^Finding, data: rawptr) -> string {
		h := (^string)(data)^
		f.pr = {number = 8, head_sha = h, ci = "success", ci_sha = h, review = "approve", review_sha = h, additions = 10}
		return ""
	}
	testing.expect_value(t, loop_transition(id, lf_get(id).v, .Ready, "", "core", "", facts, &h), "")
	testing.expect_value(t, lf_move(id, .Ready, "merging"), "")
	testing.expect_value(t, lf_move(id, .Merged, "waiting_update"), "no merge commit recorded")
	testing.expect_value(t, lf_move(id, .Merged, "waiting_update", proc(f: ^Finding, _: rawptr) -> string {f.pr.merged_sha = "ddddddd"; return ""}), "")
	testing.expect_value(t, lf_move(id, .Live, ""), "the probe has not passed")
	// a date still to come is not when it went live
	testing.expect_value(t, lf_move(id, .Live, "", proc(f: ^Finding, _: rawptr) -> string {f.probe.passed = true; f.effective_at = 1765400001; return ""}), "the probe has not passed")
	testing.expect_value(t, lf_move(id, .Live, "", proc(f: ^Finding, _: rawptr) -> string {f.probe.passed = true; f.effective_at = 1765400000; return ""}), "")
	testing.expect_value(t, lf_move(id, .Measuring, ""), "the before window is not recorded")
	testing.expect_value(t, lf_move(id, .Measuring, "", proc(f: ^Finding, _: rawptr) -> string {f.outcome.pre.to = 1765400000; return ""}), "")
	testing.expect_value(t, lf_move(id, .Didnt_Help, ""), "the verdict does not say so")

	// a data change applied again needs a new change, probe pass and date
	dw := lf_add(t, lf_held("poll:sleep", "data_write"))
	testing.expect_value(t, lf_move(dw, .Found, ""), "")
	applied :: proc(f: ^Finding, _: rawptr) -> string {
		f.data_change.ledger_change_id = 42
		f.probe = {kind = "ledger_change", passed = true}
		f.effective_at = 1765300000
		return ""
	}
	testing.expect_value(t, lf_move(dw, .Live, "", applied), "")
	testing.expect_value(t, lf_move(dw, .Measuring, "", proc(f: ^Finding, _: rawptr) -> string {f.outcome.pre.to = 1765300000; return ""}), "")
	testing.expect_value(t, lf_move(dw, .Didnt_Help, "rolled_back"), "")
	testing.expect_value(t, lf_move(dw, .Not_This, "wrong_fix"), "")
	testing.expect_value(t, lf_move(dw, .Found, ""), "")
	testing.expect_value(t, lf_move(dw, .Live, ""), "the change is not recorded")
	testing.expect_value(t, lf_move(dw, .Live, "", applied), "the change is not recorded") // the same change and date
	testing.expect_value(t, lf_move(dw, .Live, "", proc(f: ^Finding, _: rawptr) -> string {
		f.data_change.ledger_change_id = 43
		f.probe = {kind = "ledger_change", passed = true}
		f.effective_at = 1765400000
		return ""
	}), "")
}

// A guard is live only once its guard_live probe passed, at a real time.
@(test)
loop_guard_needs_its_probe :: proc(t: ^testing.T) {
	lf_setup(t)
	g := lf_add(t, lf_held("err:git:push", "guard"))
	testing.expect_value(t, lf_move(g, .Found, ""), "")
	testing.expect_value(t, lf_move(g, .Live, ""), "the guard is not live")
	testing.expect_value(t, lf_move(g, .Live, "", proc(f: ^Finding, _: rawptr) -> string {f.probe = {kind = "merged", passed = true}; f.effective_at = 1765400000; return ""}), "the guard is not live")
	testing.expect_value(t, lf_move(g, .Live, "", proc(f: ^Finding, _: rawptr) -> string {f.probe = {kind = "guard_live", passed = true}; f.effective_at = 1765400001; return ""}), "the guard is not live")
	testing.expect_value(t, lf_move(g, .Live, "", proc(f: ^Finding, _: rawptr) -> string {f.probe = {kind = "guard_live", passed = false}; f.effective_at = 1765400000; return ""}), "the guard is not live")
	testing.expect_value(t, lf_move(g, .Live, "", proc(f: ^Finding, _: rawptr) -> string {f.probe = {kind = "guard_live", passed = true}; f.effective_at = 1765400000; return ""}), "")
	// turned on and waiting: the same proof to go live
	g2 := lf_add(t, lf_held("err:git:pull", "guard"))
	testing.expect_value(t, lf_move(g2, .Found, ""), "")
	testing.expect_value(t, lf_move(g2, .Merged, "waiting_update"), "")
	testing.expect_value(t, lf_move(g2, .Live, "", proc(f: ^Finding, _: rawptr) -> string {f.probe = {kind = "merged", passed = true}; f.effective_at = 1765400000; return ""}), "the probe has not passed")
	testing.expect_value(t, lf_move(g2, .Live, "", proc(f: ^Finding, _: rawptr) -> string {f.probe = {kind = "guard_live", passed = true}; f.effective_at = 1765400000; return ""}), "")
}

// Roll back of a code fix: a revert lane for the merged commit; rolled back only once a distinct
// revert merged; it cannot be stopped, made a fix, or made live while the fix is still merged.
@(test)
loop_rollback_needs_its_revert :: proc(t: ^testing.T) {
	lf_setup(t)
	id := lf_add(t, lf_held("err:a"))
	testing.expect_value(t, lf_move(id, .Found, ""), "")
	testing.expect_value(t, lf_move(id, .Fixing, "queued"), "")
	lf_to_ready(t, id, "aaaaaaa")
	testing.expect_value(t, lf_move(id, .Ready, "merging"), "")
	testing.expect_value(t, lf_move(id, .Merged, "waiting_update", proc(f: ^Finding, _: rawptr) -> string {f.pr.merged_sha = "ccccccc"; return ""}), "")
	testing.expect_value(t, lf_move(id, .Live, "", proc(f: ^Finding, _: rawptr) -> string {f.probe.passed = true; f.effective_at = 1765300000; return ""}), "")
	testing.expect_value(t, lf_move(id, .Measuring, "", proc(f: ^Finding, _: rawptr) -> string {f.outcome.pre.to = 1765300000; return ""}), "")
	testing.expect_value(t, lf_move(id, .Fixing, "rolling_back"), "")
	f := lf_get(id)
	testing.expect(t, f.lane.revert_of == "ccccccc" && f.pr == {} && f.lane.attempt == 1, "a revert lane for the merge")
	testing.expect(t, f.effective_at == 1765300000 && f.outcome.pre.to == 1765300000, "the live fix's facts kept")
	// no revert yet: not rolled back, not stopped (the fix is still live)
	testing.expect_value(t, lf_move(id, .Didnt_Help, "rolled_back"), "no revert merged")
	testing.expect_value(t, lf_move(id, .Didnt_Help, "rolled_back", proc(f: ^Finding, _: rawptr) -> string {f.pr.merged_sha = "ccccccc"; return ""}), "no revert merged")
	testing.expect_value(t, lf_move(id, .Found, ""), "a roll back cannot be stopped yet: the fix is still merged")
	// a failed revert lane is not retried as a fix
	testing.expect_value(t, lf_move(id, .Fixing, "lane_failed"), "")
	testing.expect_value(t, lf_move(id, .Fixing, "queued"), "a roll back cannot become a fix")
	testing.expect_value(t, lf_move(id, .Found, ""), "a roll back cannot be stopped yet: the fix is still merged")
	unrevert :: proc(f: ^Finding, _: rawptr) -> string {f.lane.revert_of = ""; return ""}
	testing.expect_value(t, lf_move(id, .Found, "", unrevert), "an edit cannot change a finding's id, state, phase, history, attempts or revert")
	testing.expect_value(t, loop_finding_update(id, lf_get(id).v, unrevert, nil), "an edit cannot change a finding's id, state, phase, history, attempts or revert")
	testing.expect_value(t, lf_get(id).phase, "lane_failed")

	// a revert PR through to its merge
	id2 := lf_add(t, lf_held("err:b"))
	testing.expect_value(t, lf_move(id2, .Found, ""), "")
	testing.expect_value(t, lf_move(id2, .Fixing, "queued"), "")
	lf_to_ready(t, id2, "aaaaaaa")
	testing.expect_value(t, lf_move(id2, .Ready, "merging"), "")
	testing.expect_value(t, lf_move(id2, .Merged, "waiting_update", proc(f: ^Finding, _: rawptr) -> string {f.pr.merged_sha = "ccccccc"; return ""}), "")
	testing.expect_value(t, lf_move(id2, .Live, "", proc(f: ^Finding, _: rawptr) -> string {f.probe.passed = true; f.effective_at = 1765300000; return ""}), "")
	testing.expect_value(t, lf_move(id2, .Measuring, "", proc(f: ^Finding, _: rawptr) -> string {f.outcome.pre.to = 1765300000; return ""}), "")
	testing.expect_value(t, lf_move(id2, .Fixing, "rolling_back"), "")
	testing.expect_value(t, lf_move(id2, .Fixing, "pr_open"), "")
	testing.expect_value(t, lf_move(id2, .Fixing, "ci_running"), "")
	testing.expect_value(t, lf_move(id2, .Fixing, "reviewing"), "")
	h := "eeeeeee"
	facts :: proc(f: ^Finding, data: rawptr) -> string {
		h := (^string)(data)^
		f.pr = {number = 9, head_sha = h, ci = "success", ci_sha = h, review = "approve", review_sha = h, deletions = 10}
		return ""
	}
	testing.expect_value(t, loop_transition(id2, lf_get(id2).v, .Ready, "", "core", "", facts, &h), "")
	testing.expect_value(t, lf_move(id2, .Found, "stale_closed"), "a roll back cannot be stopped yet: the fix is still merged")
	testing.expect_value(t, lf_move(id2, .Fixing, "queued"), "a roll back cannot become a fix")
	testing.expect_value(t, lf_move(id2, .Ready, "merging"), "")
	testing.expect_value(t, lf_move(id2, .Merged, "waiting_merge_probe", proc(f: ^Finding, _: rawptr) -> string {f.pr.merged_sha = "fffffff"; return ""}), "")
	testing.expect_value(t, lf_move(id2, .Live, "", proc(f: ^Finding, _: rawptr) -> string {f.probe.passed = true; f.effective_at = 1765400000; return ""}), "a revert does not make the fix live")
	testing.expect_value(t, lf_move(id2, .Didnt_Help, "rolled_back"), "")
	// Fix again after it: a new fix lane, no revert left on it
	testing.expect_value(t, lf_move(id2, .Fixing, "queued"), "")
	testing.expect_value(t, lf_get(id2).lane.revert_of, "")
	lf_to_ready(t, id2, "1111111")
	testing.expect_value(t, lf_move(id2, .Ready, "merging"), "")
	testing.expect_value(t, lf_move(id2, .Merged, "waiting_update", proc(f: ^Finding, _: rawptr) -> string {f.pr.merged_sha = "2222222"; return ""}), "")
	testing.expect_value(t, lf_move(id2, .Didnt_Help, "rolled_back"), "no revert merged")

	// a seed with no merge commit has nothing to revert
	s, err := loop_fix_seed({title = "seeded", target = {key = "err:s"}, probe = {kind = "merged"}, effective_at = 1765000000})
	testing.expect_value(t, err, "")
	testing.expect_value(t, lf_move(s, .Measuring, "", proc(f: ^Finding, _: rawptr) -> string {f.outcome.pre.to = 1765000000; return ""}), "")
	testing.expect_value(t, lf_move(s, .Fixing, "rolling_back"), "no merge commit to revert")
}

// The recheck: inconclusive from the first window is always recheck, and the recheck's verdict is
// a new one.
@(test)
loop_recheck_needs_a_new_verdict :: proc(t: ^testing.T) {
	lf_setup(t)
	s, err := loop_fix_seed({title = "seeded", target = {key = "err:r"}, probe = {kind = "merged"}, effective_at = 1765000000})
	testing.expect_value(t, err, "")
	testing.expect_value(t, lf_move(s, .Measuring, "", proc(f: ^Finding, _: rawptr) -> string {f.outcome.pre.to = 1765000000; return ""}), "")
	first :: proc(f: ^Finding, _: rawptr) -> string {f.outcome.verdict = "inconclusive"; f.outcome.verdict_at = 1765100000; return ""}
	testing.expect_value(t, lf_move(s, .Inconclusive, "final", first), "cannot judge a measuring fix")
	testing.expect_value(t, lf_move(s, .Inconclusive, "recheck", first), "")
	testing.expect_value(t, lf_move(s, .Inconclusive, "final"), "the recheck has no new verdict")
	testing.expect_value(t, lf_move(s, .Worked, "", proc(f: ^Finding, _: rawptr) -> string {f.outcome.verdict = "worked"; return ""}), "the recheck has no new verdict")
	testing.expect_value(t, lf_move(s, .Inconclusive, "final", proc(f: ^Finding, _: rawptr) -> string {f.outcome.verdict_at = 1765200000; return ""}), "")
}

// The PR's size must be known to pass the 400-line gate.
@(test)
loop_pr_size_must_be_known :: proc(t: ^testing.T) {
	lf_setup(t)
	id := lf_add(t, lf_held("err:a"))
	for step in ([]struct {
			s: Finding_State,
			p: string,
		}{{.Found, ""}, {.Fixing, "queued"}, {.Fixing, "lane_open"}, {.Fixing, "pr_open"}, {.Fixing, "ci_running"}, {.Fixing, "reviewing"}}) {
		testing.expect_value(t, lf_move(id, step.s, step.p), "")
	}
	Size :: struct {
		add, del: int,
	}
	set :: proc(f: ^Finding, data: rawptr) -> string {
		x := (^Size)(data)
		f.pr = {number = 1, head_sha = "aaaaaaa", ci = "success", ci_sha = "aaaaaaa", review = "approve", review_sha = "aaaaaaa", additions = x.add, deletions = x.del}
		return ""
	}
	for bad in ([]Size{{0, 0}, {-1, 5}, {5, -1}, {-500, 600}}) {
		x := bad
		testing.expect_value(t, loop_transition(id, lf_get(id).v, .Ready, "", "core", "", set, &x), "the PR's size is not known")
	}
	x := Size{0, 3}
	testing.expect_value(t, loop_transition(id, lf_get(id).v, .Ready, "", "core", "", set, &x), "")
}
