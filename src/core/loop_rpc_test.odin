package core

// Core RPC-level end-to-end tests for Loop v4 Wave B (`loop_rpc.odin`):
//   1. Synthetic full lifecycle strictly through Core RPCs:
//      `Loop_Finding_Fix("fix")` -> PR sync -> `Loop_Finding_Merge_Preview` ->
//      `Loop_Finding_Merge_Confirm` -> `loop_fix_observed` (exposure stages) + `loop_fix_repro` ->
//      `loop_outcome_measure_from_db` + `loop_fix_baseline` + `loop_fix_verdict`
//      (verifying BOTH genuine benefit AND placebo/non-causal refusal) ->
//      `Loop_Finding_Fix("revert")` -> Revert preview/confirm -> `Rolled_Back`.
//   2. Authority refusals across all 3 new RPCs (agent, mod, job, control, script, internal,
//      unknown, AND remote hub by caller flag & by window link), zero Command_Event broadcast,
//      codec `merge_token` redaction, async `request_id != 0` pending -> private `Finished_Event`,
//      `Continue on Mac` preview, and `"stop"` killing an active process group while preserving
//      partial worktree files on disk.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:time"
import sq "../sqlite"
import cw "../corewire"
import trust "../trust"

when ODIN_TEST {

@(private = "file")
LRPC_NOW :: i64(1_760_100_000)

@(private = "file")
lrpc_sha :: proc(ch: u8) -> string {
	b: [40]u8
	for &x in b do x = ch
	return strings.clone(string(b[:]), context.temp_allocator)
}

@(private = "file")
lrpc_setup :: proc(t: ^testing.T) -> string {
	dir := tk_dir(t, "lrpc")
	tk_home(t, dir)
	loop_rpc_hooks_reset()
	loop_rpc_shutdown()
	loop_store_reset_for_test()
	loop_merge_store_reset_for_test()
	loop_fix_lanes_reset_for_test()
	loop_now_for_test = LRPC_NOW
	testing.cleanup(t, proc(_: rawptr) {
		loop_rpc_hooks_reset()
		loop_rpc_shutdown()
		loop_merge_store_reset_for_test()
		loop_fix_lanes_reset_for_test()
		loop_store_reset_for_test()
		loop_now_for_test = 0
	}, nil)
	return dir
}

@(private = "file")
lrpc_make_repo :: proc(t: ^testing.T, parent, name, origin_url: string) -> (cwd: string, head_sha: string) {
	cwd = fmt.tprintf("%s/%s", parent, name)
	testing.expect(t, os.make_directory_all(cwd) == nil, "mkdir repo")
	_, ok1 := git_run(cwd, "init", "-b", "main")
	if !ok1 {
		_, ok1 = git_run(cwd, "init")
		testing.expect(t, ok1, "git init")
		_, _ = git_run(cwd, "checkout", "-b", "main")
	}
	_, ok2 := git_run(cwd, "config", "user.email", "test@example.com")
	_, ok3 := git_run(cwd, "config", "user.name", "Test User")
	testing.expect(t, ok2 && ok3, "git config")
	testing.expect(t, tk_write(fmt.tprintf("%s/src/app.odin", cwd), "package app\n"), "seed file")
	_, ok4 := git_run(cwd, "add", ".")
	_, ok5 := git_run(cwd, "commit", "-m", "init")
	testing.expect(t, ok4 && ok5, "git commit")
	_, ok6 := git_run(cwd, "remote", "add", "origin", origin_url)
	testing.expect(t, ok6, "git remote add origin")
	_, ok6b := git_run(cwd, "symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main")
	testing.expect(t, ok6b, "git symbolic-ref origin/HEAD")
	out, ok7 := git_run(cwd, "rev-parse", "HEAD")
	testing.expect(t, ok7, "git rev-parse HEAD")
	return fs_real(cwd), strings.to_lower(strings.trim_space(out), context.temp_allocator)
}

@(private = "file")
lrpc_mock: struct {
	mu:           sync.Mutex,
	now:          i64,
	wt_dir:       string,
	base_sha:     string,
	dispatch_res: Loop_Fix_Dispatch_Result,
	probe_live:   Loop_PR_Live_State,
	merge_res:    Loop_Merge_Exec_Result,
	spawn_sleep:  bool,
	partial_file: string,
	worker_calls: int,
	merge_calls:  int,
}

@(private = "file")
lrpc_now_fn :: proc() -> i64 {
	sync.guard(&lrpc_mock.mu)
	return lrpc_mock.now
}

@(private = "file")
lrpc_reserve_fn :: proc(repo: Loop_Resolved_Repo, finding_id: string, attempt_n: int, revert: bool, allocator := context.temp_allocator) -> (Loop_Fix_Worktree, string) {
	sync.guard(&lrpc_mock.mu)
	wt := fmt.tprintf("%s/wt-%s-a%d", lrpc_mock.wt_dir, finding_id, attempt_n)
	_ = os.make_directory_all(wt)
	if lrpc_mock.partial_file != "" {
		_ = os.write_entire_file(fmt.tprintf("%s/%s", wt, lrpc_mock.partial_file), transmute([]u8)string("partial worktree edit\n"))
	}
	return Loop_Fix_Worktree{
		repo_cwd      = strings.clone(repo.cwd, allocator),
		owner_repo    = strings.clone(repo.owner_repo, allocator),
		branch        = fmt.aprintf("loop/%s-a%d%s", finding_id, attempt_n, revert ? "-revert" : "", allocator = allocator),
		worktree_path = strings.clone(wt, allocator),
		base_sha      = strings.clone(lrpc_mock.base_sha, allocator),
	}, ""
}

@(private = "file")
lrpc_worker_fn :: proc(job: Loop_Fix_Job, brief: string, allocator := context.temp_allocator) -> Loop_Fix_Dispatch_Result {
	sync.lock(&lrpc_mock.mu)
	lrpc_mock.worker_calls += 1
	spawn_sleep := lrpc_mock.spawn_sleep
	res := lrpc_mock.dispatch_res
	sync.unlock(&lrpc_mock.mu)
	if spawn_sleep {
		argv := [?]string{"/bin/sleep", "30"}
		_, err := loop_fix_worker_spawn_argv(job.finding_id, job.attempt_n, job.worktree_path, argv[:], "", "", timeout = 30 * time.Second)
		if err != "" do return {started = false, err = strings.clone(err, allocator)}
		return {started = true}
	}
	return Loop_Fix_Dispatch_Result{
		started   = res.started,
		pr_opened = res.pr_opened,
		pr_number = res.pr_number,
		pr_url    = strings.clone(res.pr_url, allocator),
		head_sha  = strings.clone(res.head_sha, allocator),
		blocker   = strings.clone(res.blocker, allocator),
		err       = strings.clone(res.err, allocator),
	}
}

@(private = "file")
lrpc_probe_fn :: proc(repo: Loop_Resolved_Repo, pr_number: int, now: i64, allocator := context.temp_allocator) -> (Loop_PR_Live_State, string) {
	sync.guard(&lrpc_mock.mu)
	l := lrpc_mock.probe_live
	files := make([]string, len(l.files), allocator)
	for f, i in l.files do files[i] = strings.clone(f, allocator)
	return Loop_PR_Live_State{
		owner_repo        = strings.clone(l.owner_repo, allocator),
		pr_number         = l.pr_number,
		url               = strings.clone(l.url, allocator),
		state             = strings.clone(l.state, allocator),
		is_draft          = l.is_draft,
		mergeable         = l.mergeable,
		base_ref          = strings.clone(l.base_ref, allocator),
		base_sha          = strings.clone(l.base_sha, allocator),
		head_sha          = strings.clone(l.head_sha, allocator),
		additions         = l.additions,
		deletions         = l.deletions,
		size_known        = l.size_known,
		files             = files,
		files_complete    = l.files_complete,
		ci_state          = strings.clone(l.ci_state, allocator),
		ci_sha            = strings.clone(l.ci_sha, allocator),
		review_decision   = strings.clone(l.review_decision, allocator),
		review_sha        = strings.clone(l.review_sha, allocator),
		reviewer_distinct = l.reviewer_distinct,
		fetched_at        = now,
		head_ref          = strings.clone(l.head_ref, allocator),
		head_repo         = strings.clone(l.head_repo, allocator),
	}, ""
}

@(private = "file")
lrpc_merge_fn :: proc(repo: Loop_Resolved_Repo, pr_number: int, head_sha: string, allocator := context.temp_allocator) -> Loop_Merge_Exec_Result {
	sync.guard(&lrpc_mock.mu)
	lrpc_mock.merge_calls += 1
	r := lrpc_mock.merge_res
	return Loop_Merge_Exec_Result{
		status     = r.status,
		merged_sha = strings.clone(r.merged_sha, allocator),
		error      = strings.clone(r.error, allocator),
	}
}

@(private = "file")
lrpc_db_add_day :: proc(
	db: ^sq.DB,
	strs: ^map[string]i64,
	sid: ^i64,
	ts_s: i64,
	treated_op: string,
	treated_hits, treated_opps: int,
	control_op: string,
	control_hits, control_opps: int,
	dur_ms: i64,
	user_wait_ms: i64,
) {
	intern :: proc(db: ^sq.DB, strs: ^map[string]i64, s: string) -> i64 {
		if s == "" do return 0
		if id, ok := strs[s]; ok do return id
		ins, _ := sq.prepare_any(db, "INSERT OR IGNORE INTO tool_strings(val) VALUES (?1)")
		sq.bind_text(ins, 1, s)
		sq.step(ins)
		sq.finalize(ins)
		sel, _ := sq.prepare(db, "SELECT id FROM tool_strings WHERE val = ?1")
		defer sq.finalize(sel)
		sq.bind_text(sel, 1, s)
		sq.step(sel)
		id := sq.column_int64(sel, 0)
		strs[strings.clone(s, context.temp_allocator)] = id
		return id
	}
	sid^ += 1
	id := sid^
	path := fmt.tprintf("/t/lrpc_%d.jsonl", id)
	st, _ := sq.prepare_any(db, `INSERT INTO sources(path, source_id, kind, harness, account_id, account_label, project_path,
		canonical_project, project_root, session_id, parent_session_id, is_subagent, tool_calls_ver, title, mtime_ns, size, updated_at)
		VALUES (?1, ?2, 'transcript', 'pi', '', '', '/p', '/p', '/p', ?3, '', 0, 3, 't', 1, 1, 1)`)
	sq.bind_text(st, 1, path)
	sq.bind_int64(st, 2, id)
	sq.bind_text(st, 3, fmt.tprintf("sess_%d", id))
	sq.step(st)
	sq.finalize(st)

	ss, _ := sq.prepare_any(db, `INSERT INTO session_stats(source_path, session_id, harness, account_id, project_root, date_ts, user_wait_ms, agent_role)
		VALUES (?1, ?2, 'pi', '', '/p', ?3, ?4, '')`)
	sq.bind_text(ss, 1, path)
	sq.bind_text(ss, 2, fmt.tprintf("sess_%d", id))
	sq.bind_int64(ss, 3, ts_s)
	sq.bind_int64(ss, 4, user_wait_ms)
	sq.step(ss)
	sq.finalize(ss)

	insert_op :: proc(db: ^sq.DB, strs: ^map[string]i64, sid_v, ts_s: i64, tool, op, err_sig: string, hits, opps: int, dur_ms: i64) {
		tid := intern(db, strs, tool)
		oid := intern(db, strs, op)
		eid := intern(db, strs, err_sig)
		for k in 0 ..< opps {
			is_err := k < hits
			c, _ := sq.prepare_any(db, `INSERT INTO tool_calls(source_id, ts_ms, call_id_hash, is_bridge_id, tool_id, op_id,
				is_error, is_benign_err, err_sig_id, duration_ms, dur_reliable, is_polling) VALUES (?1, ?2, 0, 0, ?3, ?4, ?5, 0, ?6, ?7, 1, 0)`)
			sq.bind_int64(c, 1, sid_v)
			sq.bind_int64(c, 2, (ts_s + i64(k)) * 1000)
			sq.bind_int64(c, 3, tid)
			sq.bind_int64(c, 4, oid)
			sq.bind_int64(c, 5, is_err ? 1 : 0)
			sq.bind_int64(c, 6, is_err ? eid : 0)
			sq.bind_int64(c, 7, dur_ms)
			sq.step(c)
			sq.finalize(c)
		}
	}
	insert_op(db, strs, id, ts_s, "bash", treated_op, treated_op, treated_hits, treated_opps, dur_ms)
	insert_op(db, strs, id, ts_s + 500, "edit", control_op, control_op, control_hits, control_opps, dur_ms)
}

@(test)
loop_rpc_e2e_synthetic_lifecycle_and_placebo_refusal :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	dir := lrpc_setup(t)
	wt_root := tk_dir(t, "lrpc-wt")
	repo_cwd, base_sha := lrpc_make_repo(t, dir, "tools", "https://github.com/acme/tools.git")
	append(&state.projects, Project{id = 1, name = strings.clone("tools"), label = strings.clone("tools"), cwd = strings.clone(repo_cwd), group = .Projects})

	t0 := LRPC_NOW
	lrpc_mock = {now = t0, wt_dir = wt_root, base_sha = base_sha}
	loop_rpc_hooks_set({
		reserve_fn = lrpc_reserve_fn,
		worker_fn  = lrpc_worker_fn,
		probe_fn   = lrpc_probe_fn,
		merge_fn   = lrpc_merge_fn,
		now_fn     = lrpc_now_fn,
	})

	phone := Caller{kind = .UI, web = true}
	mac := Caller{kind = .UI}

	// Add Finding A (will experience placebo drop -> refused for "worked", recorded "didnt_help", then reverted -> Rolled_Back).
	fid_a, err_a := loop_finding_add({
		case_id = "case_pc_111111111111",
		title   = "Build command times out",
		cause   = "build retries without backoff",
		change  = "add exponential backoff to build step",
		repo    = "tools",
		target  = {key = "err:build_a", tools = {"bash"}, version = 3},
	})
	if !testing.expectf(t, err_a == "", "add finding A: %s", err_a) do return

	// 1. Loop_Findings_List exposes "fix" action (and not stop/merge_preview/revert).
	list_r := run_command(Loop_Findings_List{}, phone)
	list_w: Atlas_Wire_Findings_List
	if !wire_check(t, "initial list", list_r.data, &list_w) || !testing.expect_value(t, len(list_w.findings), 1) do return
	f_init := list_w.findings[0]
	testing.expect(t, strings.contains(strings.join(f_init.actions, ",", context.temp_allocator), "fix"), "fix action offered")
	testing.expect(t, !strings.contains(strings.join(f_init.actions, ",", context.temp_allocator), "revert"), "revert not offered before merge")

	// 2. Loop_Finding_Fix("fix") starts isolated PR-only lane and opens PR #42.
	head1 := lrpc_sha('1')
	merged1 := lrpc_sha('2')
	lrpc_mock.dispatch_res = {
		started   = true,
		pr_opened = true,
		pr_number = 42,
		pr_url    = "https://github.com/acme/tools/pull/42",
		head_sha  = head1,
	}
	fix_r := run_command(Loop_Finding_Fix{id = fid_a, v = f_init.v, action = "fix"}, phone)
	fix_w: Atlas_Wire_Loop_Fix_Result
	if !testing.expectf(t, fix_r.ok, "fix start: %s", fix_r.error) || !wire_check(t, "fix result", fix_r.data, &fix_w) do return
	testing.expect(t, fix_w.phase == "pr_open" && fix_w.pr_number == 42 && fix_w.worktree_path != "", "lane pr_open")

	// Sync PR CI + review metadata so merge_ready_reason clears.
	f_after_pr: Atlas_Wire_Finding
	if !wire_run(t, Loop_Finding_Get{fid_a}, &f_after_pr) do return
	testing.expect_value(t, f_after_pr.lane_phase, "pr_open")
	testing.expect_value(t, strings.join(f_after_pr.actions, ",", context.temp_allocator), "merge_preview,stop")
	testing.expect_value(t, loop_fix_pr(fid_a, f_after_pr.v, {
		number = 42, url = "https://github.com/acme/tools/pull/42", head_sha = head1,
		size_known = true, additions = 18, deletions = 4,
		ci = "success", ci_sha = head1, review = "approve", review_sha = head1,
	}, "core"), "")
	if !wire_run(t, Loop_Finding_Get{fid_a}, &f_after_pr) do return

	// 3. Loop_Finding_Merge_Preview returns typed preview + single-use token.
	lrpc_mock.probe_live = {
		owner_repo = "acme/tools", pr_number = 42, url = "https://github.com/acme/tools/pull/42",
		state = "open", mergeable = true, base_ref = "main", base_sha = base_sha, head_sha = head1,
		additions = 18, deletions = 4, size_known = true, files = {"src/app.odin"}, files_complete = true,
		ci_state = "success", ci_sha = head1, review_decision = "approve", review_sha = head1,
		reviewer_distinct = true, head_ref = fix_w.branch, head_repo = "acme/tools",
	}
	pv_r := run_command(Loop_Finding_Merge_Preview{id = fid_a, v = f_after_pr.v}, phone)
	pv_w: Atlas_Wire_Loop_Merge_Preview
	if !testing.expectf(t, pv_r.ok, "merge preview: %s", pv_r.error) || !wire_check(t, "merge preview", pv_r.data, &pv_w) do return
	testing.expect(t, pv_w.outcome == "preview_ready" && !pv_w.continue_on_mac && len(pv_w.merge_token) == 16 && pv_w.diff_url == "https://github.com/acme/tools/pull/42/files", "preview ready")

	// 4. Loop_Finding_Merge_Confirm merges PR #42 and records M1 atomically.
	lrpc_mock.merge_res = {status = .Merged, merged_sha = merged1}
	cf_r := run_command(Loop_Finding_Merge_Confirm{id = fid_a, v = f_after_pr.v, merge_token = pv_w.merge_token}, phone)
	cf_w: Atlas_Wire_Loop_Merge_Confirm
	if !testing.expectf(t, cf_r.ok, "merge confirm: %s", cf_r.error) || !wire_check(t, "merge confirm", cf_r.data, &cf_w) do return
	testing.expect(t, cf_w.ok && cf_w.status == "merged" && cf_w.merged_sha == merged1 && !cf_w.continue_on_mac, "confirmed merge")

	// Token replay must fail closed!
	replay_r := run_command(Loop_Finding_Merge_Confirm{id = fid_a, v = f_after_pr.v, merge_token = pv_w.merge_token}, phone)
	replay_w: Atlas_Wire_Loop_Merge_Confirm
	if testing.expect(t, replay_r.ok) && wire_check(t, "replay confirm", replay_r.data, &replay_w) {
		testing.expect(t, !replay_w.ok && replay_w.status == "refused" && replay_w.continue_on_mac, "replayed token refused")
	}

	// 5. Record live exposure stages + reproduction check, verify wire projection!
	t_inst := t0 + 60
	t_load := t0 + 120
	t_exp := t0 + 180
	t_repro := t0 + 240
	loop_now_for_test = t_repro
	lrpc_mock.now = t_repro
	f_merged, _ := loop_finding_get(fid_a)
	testing.expect_value(t, loop_fix_observed(fid_a, f_merged.v, merged1, t_exp, "running", "core", {
		installed_at = t_inst, loaded_at = t_load, exposed_at = t_exp, runtime_id = "rt-v4-mac",
	}), "")
	f_live, _ := loop_finding_get(fid_a)
	testing.expect_value(t, loop_fix_repro(fid_a, f_live.v, true, t_repro, "core"), "")

	f_wire_live: Atlas_Wire_Finding
	if !wire_run(t, Loop_Finding_Get{fid_a}, &f_wire_live) do return
	a0 := f_wire_live.attempts[0]
	testing.expect(t, a0.live.installed_at == t_inst && a0.live.loaded_at == t_load && a0.live.exposed_at == t_exp && a0.live.runtime_id == "rt-v4-mac" && a0.live.commit_sha == merged1, "exposure stages projected")
	testing.expect(t, a0.outcome.repro_checked && a0.outcome.repro_passed && a0.outcome.repro_at == t_repro, "repro projected")

	// 6. Measure from synthetic DB: Finding A = placebo drop (both treated & control drop equally -> "worked" REFUSED, "didnt_help" recorded).
	//    Finding B = genuine benefit (treated drops sharply, control stays flat -> "worked" ACCEPTED).
	db_path := fmt.tprintf("%s/memory-index.db", dir)
	db, dberr := memory_open_db(db_path)
	if !testing.expectf(t, dberr == "" && db != nil, "open db: %s", dberr) do return
	defer sq.close(db)
	strs := make(map[string]i64, 32, context.temp_allocator)
	sid: i64 = 0
	day :: i64(86400)
	pre_from := t0 - 5 * day
	pre_to := t0 - 10
	post_from := t_exp + 10
	post_to := post_from + 4 * day
	loop_now_for_test = post_to + 60
	lrpc_mock.now = post_to + 60

	// 4 pre days & 4 post days for placebo Finding A: treated 40->10, control 40->10 (adj diff == 0!).
	for d in 0 ..< 4 {
		lrpc_db_add_day(db, &strs, &sid, pre_from + i64(d) * day + 100, "build_a", 10, 25, "ctrl_a", 10, 25, 200, 1200)
		lrpc_db_add_day(db, &strs, &sid, post_from + i64(d) * day + 100, "build_a", 2, 25, "ctrl_a", 2, 25, 190, 1180)
	}
	f_live, _ = loop_finding_get(fid_a)
	m_a, merr_a := loop_outcome_measure_from_db(db, f_live, pre_from, pre_to, post_from, post_to, post_to + 60, "rt-v4-mac")
	if !testing.expectf(t, merr_a == "", "measure A: %s", merr_a) do return
	testing.expect_value(t, loop_fix_baseline(fid_a, f_live.v, m_a.pre, "core", m_a.control_pre, m_a.has_control), "")
	f_base_a, _ := loop_finding_get(fid_a)
	// Placebo refusal: claiming "worked" when control dropped identically MUST be refused!
	placebo_refusal := loop_fix_verdict(fid_a, f_base_a.v, "worked", "placebo claim", m_a.post, "core", {
		control_post        = m_a.control_post,
		has_control         = m_a.has_control,
		evidence_commit     = merged1,
		evidence_target     = "err:build_a",
		runtime_id          = "rt-v4-mac",
		agent_wait_ms_delta = m_a.agent_wait_ms_delta,
		owner_time_ms_delta = m_a.owner_time_ms_delta,
	})
	testing.expect(t, placebo_refusal != "", "placebo worked verdict refused")
	// Record honest "didnt_help" verdict with control + separate wait deltas.
	testing.expect_value(t, loop_fix_verdict(fid_a, f_base_a.v, "didnt_help", "control dropped equally (placebo)", m_a.post, "core", {
		control_post        = m_a.control_post,
		has_control         = m_a.has_control,
		evidence_commit     = merged1,
		evidence_target     = "err:build_a",
		runtime_id          = "rt-v4-mac",
		agent_wait_ms_delta = -250,
		owner_time_ms_delta = -80,
	}), "")

	f_dh_wire: Atlas_Wire_Finding
	if !wire_run(t, Loop_Finding_Get{fid_a}, &f_dh_wire) do return
	testing.expect_value(t, f_dh_wire.status, "didnt_help")
	testing.expect(t, strings.contains(strings.join(f_dh_wire.actions, ",", context.temp_allocator), "revert"), "revert offered on didnt_help")
	va := f_dh_wire.attempts[0].outcome.verdicts[0]
	testing.expect(t, va.has_control && va.agent_wait_ms_delta == -250 && va.owner_time_ms_delta == -80, "control & separate wait deltas projected")

	// Genuine benefit on Finding B (isolated second DB so control is purely flat): treated 48->0, control flat 40->40 -> "worked" ACCEPTED!
	fid_b, err_b := loop_finding_add({
		case_id = "case_pc_222222222222",
		title   = "Lint command crashes",
		cause   = "nil map",
		change  = "init map",
		repo    = "tools",
		target  = {key = "err:lint_b", tools = {"bash"}, version = 3},
	})
	testing.expect_value(t, err_b, "")
	mb_sha := lrpc_sha('9')
	loop_now_for_test = t0
	testing.expect_value(t, loop_fix_start(fid_b, 1, false, "core"), "")
	testing.expect_value(t, loop_fix_pr(fid_b, 2, {number = 50, url = "https://github.com/acme/tools/pull/50", head_sha = lrpc_sha('8')}, "core"), "")
	testing.expect_value(t, loop_fix_merged(fid_b, 3, lrpc_sha('8'), mb_sha, t0, "core"), "")
	loop_now_for_test = post_to + 60
	testing.expect_value(t, loop_fix_observed(fid_b, 4, mb_sha, t_exp, "running", "core", {installed_at = t_inst, loaded_at = t_load, exposed_at = t_exp, runtime_id = "rt-v4-mac"}), "")

	db_b_path := fmt.tprintf("%s/memory-index-b.db", dir)
	db_b, dberr_b := memory_open_db(db_b_path)
	if !testing.expectf(t, dberr_b == "" && db_b != nil, "open db_b: %s", dberr_b) do return
	defer sq.close(db_b)
	strs_b := make(map[string]i64, 32, context.temp_allocator)
	sid_b: i64 = 0
	for d in 0 ..< 4 {
		lrpc_db_add_day(db_b, &strs_b, &sid_b, pre_from + i64(d) * day + 200, "lint_b", 12, 25, "ctrl_b", 10, 25, 200, 1000)
		lrpc_db_add_day(db_b, &strs_b, &sid_b, post_from + i64(d) * day + 200, "lint_b", 0, 25, "ctrl_b", 10, 25, 180, 900)
	}
	fb_cur, _ := loop_finding_get(fid_b)
	m_b, merr_b := loop_outcome_measure_from_db(db_b, fb_cur, pre_from, pre_to, post_from, post_to, post_to + 60, "rt-v4-mac")
	if !testing.expectf(t, merr_b == "", "measure B: %s", merr_b) do return
	testing.expect_value(t, loop_fix_baseline(fid_b, fb_cur.v, m_b.pre, "core", m_b.control_pre, m_b.has_control), "")
	fb_cur, _ = loop_finding_get(fid_b)
	testing.expect_value(t, loop_fix_verdict(fid_b, fb_cur.v, "worked", "genuine drop vs flat control", m_b.post, "core", {
		control_post        = m_b.control_post,
		has_control         = m_b.has_control,
		evidence_commit     = mb_sha,
		evidence_target     = "err:lint_b",
		runtime_id          = "rt-v4-mac",
		agent_wait_ms_delta = -600,
		owner_time_ms_delta = -120,
	}), "")
	fb_wire: Atlas_Wire_Finding
	if !wire_run(t, Loop_Finding_Get{fid_b}, &fb_wire) do return
	testing.expect(t, fb_wire.status == "worked" && fb_wire.attempts[0].outcome.verdicts[0].adjusted_delta_per_1k < -100, "genuine benefit worked verdict")

	// 7. Revert Finding A via Loop_Finding_Fix("revert") -> Revert Preview -> Confirm -> Observed -> Rolled_Back!
	head_rev := lrpc_sha('3')
	merged_rev := lrpc_sha('4')
	lrpc_mock.dispatch_res = {
		started = true, pr_opened = true, pr_number = 43,
		pr_url = "https://github.com/acme/tools/pull/43", head_sha = head_rev,
	}
	rev_r := run_command(Loop_Finding_Fix{id = fid_a, v = f_dh_wire.v, action = "revert"}, mac)
	rev_w: Atlas_Wire_Loop_Fix_Result
	if !testing.expectf(t, rev_r.ok, "revert start: %s", rev_r.error) || !wire_check(t, "revert start", rev_r.data, &rev_w) do return
	testing.expect(t, rev_w.action == "revert" && rev_w.pr_number == 43, "revert PR opened")

	f_rev_pr: Atlas_Wire_Finding
	if !wire_run(t, Loop_Finding_Get{fid_a}, &f_rev_pr) do return
	testing.expect_value(t, loop_fix_pr(fid_a, f_rev_pr.v, {
		number = 43, url = "https://github.com/acme/tools/pull/43", head_sha = head_rev,
		size_known = true, additions = 4, deletions = 18,
		ci = "success", ci_sha = head_rev, review = "approve", review_sha = head_rev,
	}, "core"), "")
	if !wire_run(t, Loop_Finding_Get{fid_a}, &f_rev_pr) do return

	lrpc_mock.probe_live = {
		owner_repo = "acme/tools", pr_number = 43, url = "https://github.com/acme/tools/pull/43",
		state = "open", mergeable = true, base_ref = "main", base_sha = base_sha, head_sha = head_rev,
		additions = 4, deletions = 18, size_known = true, files = {"src/app.odin"}, files_complete = true,
		ci_state = "success", ci_sha = head_rev, review_decision = "approve", review_sha = head_rev,
		reviewer_distinct = true, head_ref = rev_w.branch, head_repo = "acme/tools",
	}
	rpv_r := run_command(Loop_Finding_Merge_Preview{id = fid_a, v = f_rev_pr.v}, phone)
	rpv_w: Atlas_Wire_Loop_Merge_Preview
	if !testing.expect(t, rpv_r.ok) || !wire_check(t, "revert preview", rpv_r.data, &rpv_w) do return
	testing.expect(t, rpv_w.outcome == "preview_ready" && rpv_w.revert && rpv_w.reverts_sha == merged1, "revert preview bound to M1")

	lrpc_mock.merge_res = {status = .Merged, merged_sha = merged_rev}
	rcf_r := run_command(Loop_Finding_Merge_Confirm{id = fid_a, v = f_rev_pr.v, merge_token = rpv_w.merge_token}, phone)
	rcf_w: Atlas_Wire_Loop_Merge_Confirm
	if !testing.expect(t, rcf_r.ok) || !wire_check(t, "revert confirm", rcf_r.data, &rcf_w) do return
	testing.expect(t, rcf_w.ok && rcf_w.status == "merged" && rcf_w.merged_sha == merged_rev, "revert merged")

	f_reverted, _ := loop_finding_get(fid_a)
	testing.expect_value(t, loop_fix_observed(fid_a, f_reverted.v, merged_rev, post_to + 60, "running", "core"), "")
	f_rb_wire: Atlas_Wire_Finding
	if !wire_run(t, Loop_Finding_Get{fid_a}, &f_rb_wire) do return
	testing.expect(t, f_rb_wire.status == "rolled_back" && f_rb_wire.group == "done", "finding rolled_back done")

	testing.expect_value(t, loop_findings_check(), "")
	testing.expect_value(t, loop_fix_lanes_check(), "")
	testing.expect_value(t, loop_merge_intents_check(), "")
}

@(test)
loop_rpc_authority_redaction_async_and_stop :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	dir := lrpc_setup(t)
	wt_root := tk_dir(t, "lrpc-stop-wt")
	repo_cwd, base_sha := lrpc_make_repo(t, dir, "tools", "https://github.com/acme/tools.git")
	append(&state.projects, Project{id = 1, name = strings.clone("tools"), label = strings.clone("tools"), cwd = strings.clone(repo_cwd), group = .Projects})

	fid, aerr := loop_finding_add({
		case_id = "case_pc_333333333333",
		title   = "Worker stall",
		cause   = "unbounded wait",
		change  = "add timeout",
		repo    = "tools",
		target  = {key = "poll:stall", tools = {"bash"}, version = 3},
	})
	if !testing.expectf(t, aerr == "", "add finding: %s", aerr) do return

	// 1. Authority refusal on ALL 3 new RPCs for non-owner callers AND remote hubs (flag + link).
	@(static) hub_link: Window_Link
	hub_link = {hub = true}
	denied_cmds := [3]Command{
		Loop_Finding_Fix{id = fid, v = 1, action = "fix"},
		Loop_Finding_Merge_Preview{id = fid, v = 1},
		Loop_Finding_Merge_Confirm{id = fid, v = 1, merge_token = "0123456789abcdef"},
	}
	denied_callers := [?]Caller{
		{kind = .Panel, tab_id = 101},
		{kind = .Mod, mod_id = "sample", mod_caps = MOD_CAPS_ALL},
		{kind = .Control, job_run = 7},
		{kind = .Control},
		{kind = .Script},
		{kind = .Internal},
		{kind = .None},
		{kind = .UI, hub = true},
	}
	ver_before := loop_findings_version()
	for cmd in denied_cmds {
		for c in denied_callers {
			r := run_command(cmd, c)
			testing.expectf(t, !r.ok, "%s should refuse %v", command_type(cmd), c)
		}
		old_link := window_link_swap_for_test(&hub_link)
		r_link := run_command(cmd, Caller{kind = .UI})
		window_link_swap_for_test(old_link)
		testing.expectf(t, !r_link.ok, "%s should refuse hub window link", command_type(cmd))
	}
	testing.expect_value(t, loop_findings_version(), ver_before)

	// 2. Redaction & zero Command_Event broadcast.
	SECRET_TOK :: "deadbeef01234567"
	red := command_json(Loop_Finding_Merge_Confirm{id = fid, v = 1, merge_token = SECRET_TOK}, redact = true)
	testing.expect(t, !strings.contains(red, SECRET_TOK) && strings.contains(red, `"merge_token":"<redacted>"`), "merge_token redacted")

	@(static) cmd_events: int
	@(static) fin_events: int
	@(static) last_fin_req: u64
	@(static) last_fin_priv: bool
	@(static) last_fin_ok: bool
	@(static) last_fin_data: string
	cmd_events, fin_events, last_fin_req, last_fin_priv, last_fin_ok, last_fin_data = 0, 0, 0, false, false, ""
	old_ev := window.test_event
	defer window.test_event = old_ev
	window.test_event = proc(ev: Event) {
		#partial switch e in ev {
		case Command_Event:
			cmd_events += 1
		case Finished_Event:
			fin_events += 1
			last_fin_req = e.request_id
			last_fin_priv = e.private
			last_fin_ok = e.result.ok
			last_fin_data = strings.clone(e.result.data, context.temp_allocator)
		}
	}

	// 3. Async dispatch (request_id != 0): returns pending=true immediately, finishes via private Finished_Event.
	//    Spawn a harmless /bin/sleep 30 worker in its own process group with a partial file in the worktree.
	lrpc_mock = {
		now          = LRPC_NOW,
		wt_dir       = wt_root,
		base_sha     = base_sha,
		spawn_sleep  = true,
		partial_file = "partial_wip.txt",
	}
	loop_rpc_hooks_set({
		reserve_fn = lrpc_reserve_fn,
		worker_fn  = lrpc_worker_fn,
		probe_fn   = lrpc_probe_fn,
		merge_fn   = lrpc_merge_fn,
		now_fn     = lrpc_now_fn,
	})

	phone := Caller{kind = .UI, web = true}
	async_r := run_command(Loop_Finding_Fix{id = fid, v = 1, action = "fix"}, phone, request_id = 77)
	testing.expect(t, async_r.ok && async_r.pending, "async fix returns pending=true")
	testing.expect(t, loop_rpc_wait(10 * time.Second), "async fix worker finished")
	loop_rpc_tick()
	testing.expect(t, fin_events == 1 && last_fin_req == 77 && last_fin_priv && last_fin_ok, "private Finished_Event delivered")
	testing.expect_value(t, cmd_events, 0)

	fix_w: Atlas_Wire_Loop_Fix_Result
	if !wire_check(t, "async fix finished", last_fin_data, &fix_w) do return
	testing.expect(t, fix_w.phase == "running" && fix_w.worktree_path != "", "lane running with worktree")
	partial_path := fmt.tprintf("%s/partial_wip.txt", fix_w.worktree_path)
	testing.expect(t, os.exists(partial_path), "partial worktree file exists before stop")

	// 4. Loop_Finding_Fix("stop") terminates the active worker process group AND preserves partial worktree files!
	f_running: Atlas_Wire_Finding
	if !wire_run(t, Loop_Finding_Get{fid}, &f_running) do return
	testing.expect_value(t, f_running.lane_phase, "running")
	testing.expect(t, strings.contains(strings.join(f_running.actions, ",", context.temp_allocator), "stop"), "stop action offered")

	stop_r := run_command(Loop_Finding_Fix{id = fid, v = f_running.v, action = "stop"}, phone)
	stop_w: Atlas_Wire_Loop_Fix_Result
	if !testing.expectf(t, stop_r.ok, "stop failed: %s", stop_r.error) || !wire_check(t, "stop result", stop_r.data, &stop_w) do return
	testing.expect_value(t, stop_w.phase, "stopped")
	testing.expect(t, loop_fix_workers_wait(5 * time.Second), "stopped worker process group exited and reaped")
	testing.expect(t, os.exists(partial_path), "partial worktree file PRESERVED on disk after stop")

	// 5. Continue_On_Mac merge preview (no PR open -> continue_on_mac=true, merge_token="") via async RPC!
	f_stopped: Atlas_Wire_Finding
	if !wire_run(t, Loop_Finding_Get{fid}, &f_stopped) do return
	prev_fin := fin_events
	pv_async := run_command(Loop_Finding_Merge_Preview{id = fid, v = f_stopped.v}, phone, request_id = 88)
	testing.expect(t, pv_async.ok && pv_async.pending, "async preview pending")
	testing.expect(t, loop_rpc_wait(10 * time.Second), "async preview finished")
	loop_rpc_tick()
	testing.expect(t, fin_events == prev_fin + 1 && last_fin_req == 88 && last_fin_priv && last_fin_ok, "preview Finished_Event")
	pv_mac: Atlas_Wire_Loop_Merge_Preview
	if wire_check(t, "continue on mac preview", last_fin_data, &pv_mac) {
		testing.expect(t, pv_mac.outcome == "continue_on_mac" && pv_mac.continue_on_mac && pv_mac.merge_token == "" && pv_mac.reason != "", "continue_on_mac with empty token and exact reason")
	}
	testing.expect_value(t, cmd_events, 0)
	testing.expect_value(t, loop_findings_check(), "")
	testing.expect_value(t, loop_fix_lanes_check(), "")
	testing.expect_value(t, loop_merge_intents_check(), "")
}

// Round 1 consequential review regressions (Angle 1: P0 #1, P0 #3, P1 #4, P1 #5, P1 #6, P2 #7, P2 #8).
@(test)
loop_rpc_round1_regressions :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	dir := lrpc_setup(t)
	wt_root := tk_dir(t, "lrpc-r1-wt")
	repo_cwd, base_sha := lrpc_make_repo(t, dir, "tools", "https://github.com/acme/tools.git")
	append(&state.projects, Project{id = 1, name = strings.clone("tools"), label = strings.clone("tools"), cwd = strings.clone(repo_cwd), group = .Projects})

	phone := Caller{kind = .UI, web = true}
	mac := Caller{kind = .UI}

	// 1. P2 #8: caller_may_list must agree with loop_owner_caller_ok (refuse .Internal and synthetic .UI with tab_id != 0).
	for name in ([3]string{"loop_finding_fix", "loop_finding_merge_preview", "loop_finding_merge_confirm"}) {
		spec := command_spec(name)
		if testing.expectf(t, spec != nil, "spec %s", name) {
			testing.expectf(t, !caller_may_list(Caller{kind = .Internal}, spec^), "%s must not be listed for .Internal", name)
			testing.expectf(t, !caller_may_list(Caller{kind = .UI, tab_id = 42}, spec^), "%s must not be listed for synthetic .UI(tab_id!=0)", name)
			testing.expectf(t, caller_may_list(mac, spec^), "%s listed for local Mac UI", name)
			testing.expectf(t, caller_may_list(phone, spec^), "%s listed for paired phone UI", name)
		}
	}

	// 2. P1 #4: Worker env scrubbing must strip ALL Desk-owned, DECKHAND_*, and PI_DESK_* env vars.
	{
		os.set_env("DECKHAND_CONTROL_TOKEN", "secret_ctrl_tok")
		os.set_env("DECKHAND_CLAUDE_TOKEN", "secret_claude_tok")
		os.set_env("DECKHAND_CLAUDE_TAB", "77")
		os.set_env("PI_DESK_LEGACY_TOKEN", "secret_legacy_tok")
		defer {
			os.unset_env("DECKHAND_CONTROL_TOKEN")
			os.unset_env("DECKHAND_CLAUDE_TOKEN")
			os.unset_env("DECKHAND_CLAUDE_TAB")
			os.unset_env("PI_DESK_LEGACY_TOKEN")
		}
		env_log := fmt.tprintf("%s/worker-env.log", dir)
		argv := [?]string{"/usr/bin/env"}
		pid, serr := loop_fix_worker_spawn_argv("f_envcheck0000", 1, repo_cwd, argv[:], "", env_log, timeout = 5 * time.Second)
		testing.expectf(t, serr == "" && pid > 0, "spawn env check: %s", serr)
		testing.expect(t, loop_fix_workers_wait(5 * time.Second), "env worker exited")
		raw_env, rok := os.read_entire_file(env_log, context.temp_allocator)
		testing.expect(t, rok == nil, "read env log")
		env_txt := string(raw_env)
		for forbidden in ([]string{"DECKHAND_CONTROL_TOKEN", "DECKHAND_CLAUDE_TOKEN", "DECKHAND_CLAUDE_TAB", "PI_DESK_LEGACY_TOKEN"}) {
			testing.expectf(t, !strings.contains(env_txt, forbidden), "worker env leaked %s", forbidden)
		}
	}

	// 3. P1 #6: Grandchild in worker process group must be killed when leader exits 0 (never orphaned!).
	{
		gpid_file := fmt.tprintf("%s/grandchild.pid", dir)
		script := fmt.tprintf("/bin/sleep 30 >/dev/null 2>&1 & echo $! > %s; exit 0", gpid_file)
		argv := [?]string{"/bin/sh", "-c", script}
		pid, serr := loop_fix_worker_spawn_argv("f_grandchild00", 1, repo_cwd, argv[:], "", "", timeout = 5 * time.Second)
		testing.expectf(t, serr == "" && pid > 0, "spawn grandchild leader: %s", serr)
		testing.expect(t, loop_fix_workers_wait(5 * time.Second), "leader reaped")
		raw_pid, rerr := os.read_entire_file(gpid_file, context.temp_allocator)
		if testing.expect(t, rerr == nil, "read grandchild pid") {
			gpid_val, gok := strconv.parse_int(strings.trim_space(string(raw_pid)))
			if testing.expectf(t, gok && gpid_val > 0, "parse grandchild pid %q", string(raw_pid)) {
				gpid := posix.pid_t(gpid_val)
				alive := true
				for _ in 0 ..< 50 {
					if posix.kill(gpid, posix.Signal(0)) != .OK {
						alive = false
						break
					}
					time.sleep(10 * time.Millisecond)
				}
				if alive do _ = posix.kill(gpid, .SIGKILL) // clean up test orphan on red run
				testing.expect(t, !alive, "grandchild process must be killed when leader exits")
			}
		}
	}

	// 4. P0 #1: Real subprocess exit 0 without opening a PR MUST transition lane to .Failed (never wedge in .Running!).
	fid1, err1 := loop_finding_add({
		case_id = "case_pc_444444444444",
		title   = "Exit 0 no PR",
		cause   = "test",
		change  = "test",
		repo    = "tools",
		target  = {key = "err:exit0_nopr", tools = {"bash"}, version = 3},
	})
	if !testing.expectf(t, err1 == "", "add fid1: %s", err1) do return

	lrpc_mock = {now = LRPC_NOW, wt_dir = wt_root, base_sha = base_sha}
	exit0_worker :: proc(job: Loop_Fix_Job, brief: string, allocator := context.temp_allocator) -> Loop_Fix_Dispatch_Result {
		argv := [?]string{"/usr/bin/true"}
		_, err := loop_fix_worker_spawn_argv(job.finding_id, job.attempt_n, job.worktree_path, argv[:], "", "", timeout = 5 * time.Second)
		if err != "" do return {started = false, err = strings.clone(err, allocator)}
		return {started = true}
	}
	loop_rpc_hooks_set({
		reserve_fn = lrpc_reserve_fn,
		worker_fn  = exit0_worker,
		probe_fn   = lrpc_probe_fn,
		merge_fn   = lrpc_merge_fn,
		now_fn     = lrpc_now_fn,
	})
	r_ex0 := run_command(Loop_Finding_Fix{id = fid1, v = 1, action = "fix"}, phone)
	testing.expectf(t, r_ex0.ok, "start exit0 worker: %s", r_ex0.error)
	testing.expect(t, loop_fix_workers_wait(5 * time.Second), "exit0 worker reaped")
	f1_after: Atlas_Wire_Finding
	if wire_run(t, Loop_Finding_Get{fid1}, &f1_after) {
		testing.expect_value(t, f1_after.lane_phase, "failed")
	}

	// 4b. P0 #1 (happy path): Real subprocess exit 0 WITH a valid open PR discovered via sync_pr_fn
	//     MUST attach the PR and transition the lane cleanly from .Running -> .PR_Open!
	head55 := lrpc_sha('7')
	lrpc_mock.probe_live = {
		owner_repo = "acme/tools", pr_number = 55, url = "https://github.com/acme/tools/pull/55",
		state = "open", mergeable = true, base_ref = "main", base_sha = base_sha, head_sha = head55,
		additions = 8, deletions = 2, size_known = true, files = {"src/app.odin"}, files_complete = true,
		ci_state = "success", ci_sha = head55, review_decision = "approve", review_sha = head55,
		reviewer_distinct = true, head_ref = fmt.tprintf("loop/%s-a2", fid1), head_repo = "acme/tools",
	}
	sync_pr_ok :: proc(owner_repo, head_branch, base_branch: string, gh_env: []string, allocator := context.temp_allocator) -> Loop_Fix_PR_Discovery {
		return Loop_Fix_PR_Discovery{
			found     = true,
			pr_number = 55,
			pr_url    = strings.clone("https://github.com/acme/tools/pull/55", allocator),
			head_sha  = strings.clone(lrpc_sha('7'), allocator),
			base_ref  = strings.clone("main", allocator),
		}
	}
	exit0_pr_worker :: proc(job: Loop_Fix_Job, brief: string, allocator := context.temp_allocator) -> Loop_Fix_Dispatch_Result {
		argv := [?]string{"/usr/bin/true"}
		_, err := loop_fix_worker_spawn_argv(
			job.finding_id, job.attempt_n, job.worktree_path, argv[:], "", "",
			timeout     = 5 * time.Second,
			owner_repo  = job.owner_repo,
			head_branch = job.branch,
			base_branch = "main",
			gh_env      = loop_gh_env(context.temp_allocator),
			projects    = state.projects[:],
			hooks       = loop_rpc_hooks_snapshot(),
		)
		if err != "" do return {started = false, err = strings.clone(err, allocator)}
		return {started = true}
	}
	loop_rpc_hooks_set({
		reserve_fn = lrpc_reserve_fn,
		worker_fn  = exit0_pr_worker,
		probe_fn   = lrpc_probe_fn,
		merge_fn   = lrpc_merge_fn,
		sync_pr_fn = sync_pr_ok,
		now_fn     = lrpc_now_fn,
	})
	f1_retry: Atlas_Wire_Finding
	if !wire_run(t, Loop_Finding_Get{fid1}, &f1_retry) do return
	r_ex0_pr := run_command(Loop_Finding_Fix{id = fid1, v = f1_retry.v, action = "fix"}, phone)
	testing.expectf(t, r_ex0_pr.ok, "start exit0+PR worker (slot must be free after fail!): %s", r_ex0_pr.error)
	testing.expect(t, loop_fix_workers_wait(5 * time.Second), "exit0+PR worker reaped & synced")
	f1_pr_open: Atlas_Wire_Finding
	if wire_run(t, Loop_Finding_Get{fid1}, &f1_pr_open) {
		testing.expect_value(t, f1_pr_open.lane_phase, "pr_open")
		testing.expect(t, len(f1_pr_open.attempts) >= 2 && f1_pr_open.attempts[1].pr.number == 55, "PR #55 attached on exit 0")
	}
	// Stop fid1 cleanly so fid2 starts with a clean slate (note: pr_open does not hold LOOP_FIX_MAX_ACTIVE, but stopping keeps state tidy).
	stop_f1 := run_command(Loop_Finding_Fix{id = fid1, v = f1_pr_open.v, action = "stop"}, phone)
	testing.expectf(t, stop_f1.ok, "stop fid1: %s", stop_f1.error)

	// 5. P0 #3: Stale-v action="stop" MUST fail without killing the live worker!
	fid2, err2 := loop_finding_add({
		case_id = "case_pc_555555555555",
		title   = "Stale stop protection",
		cause   = "test",
		change  = "test",
		repo    = "tools",
		target  = {key = "err:stale_stop", tools = {"bash"}, version = 3},
	})
	if !testing.expectf(t, err2 == "", "add fid2: %s", err2) do return
	lrpc_mock = {now = LRPC_NOW, wt_dir = wt_root, base_sha = base_sha, spawn_sleep = true}
	loop_rpc_hooks_set({
		reserve_fn = lrpc_reserve_fn,
		worker_fn  = lrpc_worker_fn,
		probe_fn   = lrpc_probe_fn,
		merge_fn   = lrpc_merge_fn,
		now_fn     = lrpc_now_fn,
	})
	r_s := run_command(Loop_Finding_Fix{id = fid2, v = 1, action = "fix"}, phone)
	if !testing.expectf(t, r_s.ok, "start sleep worker: %s", r_s.error) do return
	f2_run: Atlas_Wire_Finding
	if !wire_run(t, Loop_Finding_Get{fid2}, &f2_run) do return
	// Send stale v=999 stop: MUST refuse AND keep worker alive!
	stale_stop := run_command(Loop_Finding_Fix{id = fid2, v = 999, action = "stop"}, phone)
	testing.expect(t, !stale_stop.ok, "stale-v stop refused")
	// Worker must STILL be running (not reaped after 150ms)!
	testing.expect(t, !loop_fix_workers_wait(150 * time.Millisecond), "stale-v stop must NOT kill live worker")
	// Now valid stop with exact v kills the worker cleanly.
	ok_stop := run_command(Loop_Finding_Fix{id = fid2, v = f2_run.v, action = "stop"}, phone)
	testing.expectf(t, ok_stop.ok, "valid stop: %s", ok_stop.error)
	testing.expect(t, loop_fix_workers_wait(5 * time.Second), "valid stop kills live worker")

	// 6. P1 #5: TOCTOU race between "stop" and worker_fn spawning a worker must kill the newly spawned worker immediately!
	@(static) toctou_caller: Caller
	toctou_caller = phone
	toctou_worker :: proc(job: Loop_Fix_Job, brief: string, allocator := context.temp_allocator) -> Loop_Fix_Dispatch_Result {
		// Simulate concurrent stop arriving BEFORE worker_fn spawns the subprocess.
		f_cur, _ := loop_finding_get(job.finding_id, context.temp_allocator)
		_, _ = loop_fix_lane_stop(job.finding_id, f_cur.v, toctou_caller, LRPC_NOW + 5, caller_resolved = true)
		argv := [?]string{"/bin/sleep", "30"}
		_, err := loop_fix_worker_spawn_argv(job.finding_id, job.attempt_n, job.worktree_path, argv[:], "", "", timeout = 30 * time.Second)
		if err != "" do return {started = false, err = strings.clone(err, allocator)}
		return {started = true}
	}
	f2_after_stop: Atlas_Wire_Finding
	if !wire_run(t, Loop_Finding_Get{fid2}, &f2_after_stop) do return
	loop_rpc_hooks_set({
		reserve_fn = lrpc_reserve_fn,
		worker_fn  = toctou_worker,
		probe_fn   = lrpc_probe_fn,
		merge_fn   = lrpc_merge_fn,
		now_fn     = lrpc_now_fn,
	})
	r_toctou := run_command(Loop_Finding_Fix{id = fid2, v = f2_after_stop.v, action = "fix"}, phone)
	testing.expect(t, !r_toctou.ok, "TOCTOU start returns stopped error")
	testing.expect(t, loop_fix_workers_wait(3 * time.Second), "worker spawned during stop TOCTOU race must be killed immediately")

	// 7. P2 #7: Request_Cancel cancels an in-flight async loop_finding_merge_preview and persists ZERO merge_token intents!
	fid3, err3 := loop_finding_add({
		case_id = "case_pc_666666666666",
		title   = "Cancel merge preview",
		cause   = "test",
		change  = "test",
		repo    = "tools",
		target  = {key = "err:cancel_pv", tools = {"bash"}, version = 3},
	})
	if !testing.expectf(t, err3 == "", "add fid3: %s", err3) do return
	head3 := lrpc_sha('5')
	testing.expect_value(t, loop_fix_start(fid3, 1, false, "core"), "")
	testing.expect_value(t, loop_fix_pr(fid3, 2, {
		number = 61, url = "https://github.com/acme/tools/pull/61", head_sha = head3,
		size_known = true, additions = 5, deletions = 2,
		ci = "success", ci_sha = head3, review = "approve", review_sha = head3,
	}, "core"), "")

	@(static) cancel_probe_gate: sync.Mutex
	@(static) cancel_probe_entered: bool
	cancel_probe_entered = false
	lrpc_mock.probe_live = {
		owner_repo = "acme/tools", pr_number = 61, url = "https://github.com/acme/tools/pull/61",
		state = "open", mergeable = true, base_ref = "main", base_sha = base_sha, head_sha = head3,
		additions = 5, deletions = 2, size_known = true, files = {"src/app.odin"}, files_complete = true,
		ci_state = "success", ci_sha = head3, review_decision = "approve", review_sha = head3,
		reviewer_distinct = true, head_ref = "loop/f-a1", head_repo = "acme/tools",
	}
	blocking_probe :: proc(repo: Loop_Resolved_Repo, pr_number: int, now: i64, allocator := context.temp_allocator) -> (Loop_PR_Live_State, string) {
		sync.atomic_store(&cancel_probe_entered, true)
		sync.lock(&cancel_probe_gate)
		sync.unlock(&cancel_probe_gate)
		return lrpc_probe_fn(repo, pr_number, now, allocator)
	}
	loop_rpc_hooks_set({
		reserve_fn = lrpc_reserve_fn,
		worker_fn  = lrpc_worker_fn,
		probe_fn   = blocking_probe,
		merge_fn   = lrpc_merge_fn,
		now_fn     = lrpc_now_fn,
	})
	sync.lock(&cancel_probe_gate)
	f3_cur, _ := loop_finding_get(fid3)
	pv_req := run_command(Loop_Finding_Merge_Preview{id = fid3, v = f3_cur.v}, phone, request_id = 901)
	testing.expect(t, pv_req.ok && pv_req.pending, "async preview submitted")
	// Wait until worker enters blocking_probe.
	for _ in 0 ..< 200 {
		if sync.atomic_load(&cancel_probe_entered) do break
		time.sleep(5 * time.Millisecond)
	}
	testing.expect(t, sync.atomic_load(&cancel_probe_entered), "worker entered probe")
	cancel_r := run_command(Request_Cancel{request_id = 901}, Caller{kind = .Internal})
	testing.expectf(t, cancel_r.ok, "Request_Cancel must cancel loop_rpc_pool job: %s", cancel_r.error)
	sync.unlock(&cancel_probe_gate)
	testing.expect(t, loop_rpc_wait(5 * time.Second), "cancelled worker drained")
	loop_rpc_tick()
	testing.expect_value(t, len(loop_merge_intents_list()), 0)

	// 8. P2 #7 (disconnect path): window_link_detach cancels any followed in-flight loop_rpc_pool request!
	cancel_probe_entered = false
	sync.lock(&cancel_probe_gate)
	fds: [2]posix.FD
	if testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK, "socketpair") {
		win_sock: cw.Sock_Transport
		cw.sock_open(&win_sock, fds[1])
		defer cw.sock_destroy(&win_sock)
		if testing.expect(t, core_attach_window_sock(fds[0], nil, trust.peer_read(fds[0])), "attach window sock") {
			msg := window_msg_command(Loop_Finding_Merge_Preview{id = fid3, v = f3_cur.v}, "w902")
			testing.expect(t, cw.sock_send(&win_sock, cw.JSON_CHANNEL, .Data, transmute([]u8)msg) == .None, "send preview over window sock")
			_, _ = cw.sock_flush(&win_sock)
			for _ in 0 ..< 50 {
				_ = window_link_pump()
				inbox_drain()
				if sync.atomic_load(&cancel_probe_entered) do break
				time.sleep(5 * time.Millisecond)
			}
			testing.expect(t, sync.atomic_load(&cancel_probe_entered), "worker entered probe via window sock")
			core_detach_window()
		}
	}
	sync.unlock(&cancel_probe_gate)
	testing.expect(t, loop_rpc_wait(5 * time.Second), "detach-cancelled worker drained")
	loop_rpc_tick()
	testing.expect_value(t, len(loop_merge_intents_list()), 0)

	// 9. P0 #1 & R2 P2 #3: Pure PR discovery parser validates number, baseRefName, canonical owner/repo URL,
	//    40-hex headRefOid, and fails closed unless isCrossRepository is explicitly false (no fork shadowing!).
	{
		good_sha := lrpc_sha('a')
		raw := fmt.tprintf(`[{{"number":88,"url":"https://github.com/acme/tools/pull/88","headRefOid":"%s","baseRefName":"main","isCrossRepository":false}}]`, good_sha)
		d_ok := loop_gh_parse_open_pr_list(raw, "acme/tools", "main", context.temp_allocator)
		testing.expectf(t, d_ok.found && d_ok.pr_number == 88 && d_ok.head_sha == good_sha && d_ok.base_ref == "main", "valid PR discovered: %v", d_ok)
		// Fork PR (isCrossRepository: true) before same-repo PR MUST be skipped in favor of same-repo PR!
		fork_then_same := fmt.tprintf(
			`[{{"number":77,"url":"https://github.com/acme/tools/pull/77","headRefOid":"%s","baseRefName":"main","isCrossRepository":true}},{{"number":89,"url":"https://github.com/acme/tools/pull/89","headRefOid":"%s","baseRefName":"main","isCrossRepository":false}}]`,
			good_sha, good_sha,
		)
		d_same := loop_gh_parse_open_pr_list(fork_then_same, "acme/tools", "main", context.temp_allocator)
		testing.expectf(t, d_same.found && d_same.pr_number == 89, "fork PR skipped for same-repo PR #89: %v", d_same)
		// Missing isCrossRepository MUST fail closed!
		missing_cross := fmt.tprintf(`[{{"number":88,"url":"https://github.com/acme/tools/pull/88","headRefOid":"%s","baseRefName":"main"}}]`, good_sha)
		d_missing := loop_gh_parse_open_pr_list(missing_cross, "acme/tools", "main", context.temp_allocator)
		testing.expect(t, !d_missing.found, "missing isCrossRepository must fail closed")
		// Wrong base_branch must be rejected!
		d_bad_base := loop_gh_parse_open_pr_list(raw, "acme/tools", "release", context.temp_allocator)
		testing.expect(t, !d_bad_base.found, "mismatched baseRefName rejected")
		// Wrong owner_repo must be rejected!
		d_bad_repo := loop_gh_parse_open_pr_list(raw, "evil/tools", "main", context.temp_allocator)
		testing.expect(t, !d_bad_repo.found, "mismatched owner_repo URL rejected")
		// Short/invalid headRefOid must be rejected!
		bad_sha_raw := `[{"number":88,"url":"https://github.com/acme/tools/pull/88","headRefOid":"abc123","baseRefName":"main","isCrossRepository":false}]`
		d_bad_sha := loop_gh_parse_open_pr_list(bad_sha_raw, "acme/tools", "main", context.temp_allocator)
		testing.expect(t, !d_bad_sha.found, "non-40-hex headRefOid rejected")
	}

	// 10. R2 P1 #1: Blocking gh PR discovery in loop_fix_proc_reaper must NOT block loop_rpc_tick() on the core thread!
	{
		fid4, err4 := loop_finding_add({
			case_id = "case_pc_777777777777",
			title   = "Non-blocking reaper tick",
			cause   = "test",
			change  = "test",
			repo    = "tools",
			target  = {key = "err:reaper_tick", tools = {"bash"}, version = 3},
		})
		if testing.expectf(t, err4 == "", "add fid4: %s", err4) {
			@(static) r2_sync_gate: sync.Mutex
			@(static) r2_sync_entered: bool
			r2_sync_entered = false
			blocked_sync_pr :: proc(owner_repo, head_branch, base_branch: string, gh_env: []string, allocator := context.temp_allocator) -> Loop_Fix_PR_Discovery {
				sync.atomic_store(&r2_sync_entered, true)
				sync.lock(&r2_sync_gate)
				sync.unlock(&r2_sync_gate)
				return {found = false, err = strings.clone("gated no PR", allocator)}
			}
			sync.lock(&r2_sync_gate)
			loop_rpc_hooks_set({
				reserve_fn = lrpc_reserve_fn,
				worker_fn  = exit0_pr_worker,
				probe_fn   = lrpc_probe_fn,
				merge_fn   = lrpc_merge_fn,
				sync_pr_fn = blocked_sync_pr,
				now_fn     = lrpc_now_fn,
			})
			r_nb := run_command(Loop_Finding_Fix{id = fid4, v = 1, action = "fix"}, phone)
			testing.expectf(t, r_nb.ok, "start fid4: %s", r_nb.error)
			for _ in 0 ..< 100 {
				if sync.atomic_load(&r2_sync_entered) do break
				time.sleep(10 * time.Millisecond)
			}
			testing.expect(t, sync.atomic_load(&r2_sync_entered), "reaper entered blocking sync_pr_fn")
			tick_start := time.tick_now()
			loop_rpc_tick()
			tick_elapsed := time.tick_since(tick_start)
			testing.expectf(t, tick_elapsed < 100 * time.Millisecond, "loop_rpc_tick blocked %v while reaper was in gh sync", tick_elapsed)
			sync.unlock(&r2_sync_gate)
			testing.expect(t, loop_fix_workers_wait(5 * time.Second), "fid4 reaper drained cleanly after gate release")
		}
	}

	// 11. R2 P1 #2: Fast-exiting workers completing BEFORE loop_fix_lane_start's post-spawn check must return
	//     ok == true with truthful .PR_Open or .Failed phase (never "fix or revert lane was stopped")!
	{
		fid5, err5 := loop_finding_add({
			case_id = "case_pc_888888888888",
			title   = "Fast-exiting worker phases",
			cause   = "test",
			change  = "test",
			repo    = "tools",
			target  = {key = "err:fast_exit", tools = {"bash"}, version = 3},
		})
		if testing.expectf(t, err5 == "", "add fid5: %s", err5) {
			fast_fail_worker :: proc(job: Loop_Fix_Job, brief: string, allocator := context.temp_allocator) -> Loop_Fix_Dispatch_Result {
				argv := [?]string{"/usr/bin/false"}
				_, err := loop_fix_worker_spawn_argv(job.finding_id, job.attempt_n, job.worktree_path, argv[:], "", "", timeout = 5 * time.Second)
				if err != "" do return {started = false, err = strings.clone(err, allocator)}
				_ = loop_fix_workers_wait(5 * time.Second)
				return {started = true}
			}
			loop_rpc_hooks_set({
				reserve_fn = lrpc_reserve_fn,
				worker_fn  = fast_fail_worker,
				probe_fn   = lrpc_probe_fn,
				merge_fn   = lrpc_merge_fn,
				now_fn     = lrpc_now_fn,
			})
			r_ff := run_command(Loop_Finding_Fix{id = fid5, v = 1, action = "fix"}, phone)
			testing.expectf(t, r_ff.ok, "fast-failing worker must return ok=true (not stopped): %s", r_ff.error)
			ff_wire: Atlas_Wire_Loop_Fix_Result
			if r_ff.ok && wire_check(t, "loop_finding_fix", r_ff.data, &ff_wire) {
				testing.expect_value(t, ff_wire.phase, "failed")
			}

			// Fast-exiting PR-opening worker completing before worker_fn returns:
			head91 := lrpc_sha('9')
			lrpc_mock.probe_live = {
				owner_repo = "acme/tools", pr_number = 91, url = "https://github.com/acme/tools/pull/91",
				state = "open", mergeable = true, base_ref = "main", base_sha = base_sha, head_sha = head91,
				additions = 4, deletions = 1, size_known = true, files = {"src/app.odin"}, files_complete = true,
				ci_state = "success", ci_sha = head91, review_decision = "approve", review_sha = head91,
				reviewer_distinct = true, head_ref = fmt.tprintf("loop/%s-a2", fid5), head_repo = "acme/tools",
			}
			sync_pr_91 :: proc(owner_repo, head_branch, base_branch: string, gh_env: []string, allocator := context.temp_allocator) -> Loop_Fix_PR_Discovery {
				return Loop_Fix_PR_Discovery{
					found     = true,
					pr_number = 91,
					pr_url    = strings.clone("https://github.com/acme/tools/pull/91", allocator),
					head_sha  = strings.clone(lrpc_sha('9'), allocator),
					base_ref  = strings.clone("main", allocator),
				}
			}
			fast_pr_worker :: proc(job: Loop_Fix_Job, brief: string, allocator := context.temp_allocator) -> Loop_Fix_Dispatch_Result {
				argv := [?]string{"/usr/bin/true"}
				_, err := loop_fix_worker_spawn_argv(
					job.finding_id, job.attempt_n, job.worktree_path, argv[:], "", "",
					timeout     = 5 * time.Second,
					owner_repo  = job.owner_repo,
					head_branch = job.branch,
					base_branch = "main",
					gh_env      = loop_gh_env(context.temp_allocator),
					projects    = state.projects[:],
					hooks       = loop_rpc_hooks_snapshot(),
				)
				if err != "" do return {started = false, err = strings.clone(err, allocator)}
				_ = loop_fix_workers_wait(5 * time.Second)
				return {started = true}
			}
			loop_rpc_hooks_set({
				reserve_fn = lrpc_reserve_fn,
				worker_fn  = fast_pr_worker,
				probe_fn   = lrpc_probe_fn,
				merge_fn   = lrpc_merge_fn,
				sync_pr_fn = sync_pr_91,
				now_fn     = lrpc_now_fn,
			})
			f5_cur: Atlas_Wire_Finding
			if wire_run(t, Loop_Finding_Get{fid5}, &f5_cur) {
				r_fp := run_command(Loop_Finding_Fix{id = fid5, v = f5_cur.v, action = "fix"}, phone)
				testing.expectf(t, r_fp.ok, "fast PR-opening worker must return ok=true (not stopped): %s", r_fp.error)
				fp_wire: Atlas_Wire_Loop_Fix_Result
				if r_fp.ok && wire_check(t, "loop_finding_fix", r_fp.data, &fp_wire) {
					testing.expect_value(t, fp_wire.phase, "pr_open")
					testing.expect_value(t, fp_wire.pr_number, 91)
				}
			}
		}
	}
}

} // when ODIN_TEST
