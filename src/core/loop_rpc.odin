package core

// Loop v4 Owner-Only Core RPCs, Async Execution Pool, and Bounded PR-Only Worker Process Management.
//
// Exposes three private owner-only RPCs (who = .User, q3 = true, never broadcast in shared events,
// explicitly enforcing `loop_owner_caller_ok(caller)` — local Mac UI and paired owner phone/web
// only; refusing agents, mods, jobs, control, scripts, internal, and remote hubs):
//   1. `loop_finding_fix` (`action = "fix" | "revert" | "stop"`)
//   2. `loop_finding_merge_preview`
//   3. `loop_finding_merge_confirm` (`merge_token` tagged `cmd:"red=token"`)
//
// Thread-safety invariants:
//   - Main thread snapshots cloned eligible local `.Projects`, `pi_path`, and resolved caller
//     flags (`caller_from_hub` / `caller_from_web`) BEFORE submitting any background work.
//     Worker threads NEVER touch `state.projects` or `window_link`.
//   - Production `worker_fn` invokes bounded non-interactive PR-only `pi` in its own process group
//     (`POSIX_SPAWN_SETPGROUP`), with stripped Deckhand control env (zero merge authority),
//     tracked by `(finding_id, attempt_n)` so `"stop"` kills `-pgid` without deleting partial
//     worktree files.
//   - PID-reuse safety: the reaper removes the process entry from `loop_fix_procs` BEFORE calling
//     `waitpid`, and `loop_fix_worker_kill` signals `-pid` WHILE holding `loop_fix_procs_mu`.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:mem/virtual"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:thread"
import "core:time"
import jg "../jsonguard"

LOOP_RPC_MAX_WORKERS :: 2
LOOP_FIX_WORKER_TIMEOUT :: 20 * time.Minute

// ---- Owner-only RPC command structs ----

Loop_Finding_Fix :: struct {
	id:     string,
	v:      u64,
	action: string, // "fix" | "revert" | "stop"
}

Loop_Finding_Merge_Preview :: struct {
	id: string,
	v:  u64,
}

Loop_Finding_Merge_Confirm :: struct {
	id:          string,
	v:           u64,
	merge_token: string `cmd:"red=token"`,
}

loop_owner_only_cmd_type :: proc(type: string) -> bool {
	return type == "loop_finding_fix" || type == "loop_finding_merge_preview" || type == "loop_finding_merge_confirm"
}

// ---- Test-injectable hooks (never spawn real pi/gh in tests) ----

Loop_Fix_PR_Discovery :: struct {
	found:     bool,
	pr_number: int,
	pr_url:    string,
	head_sha:  string,
	base_ref:  string,
	err:       string,
}

Loop_Fix_Sync_PR_Fn :: #type proc(
	owner_repo: string,
	head_branch: string,
	base_branch: string,
	gh_env: []string,
	allocator := context.temp_allocator,
) -> Loop_Fix_PR_Discovery

Loop_RPC_Hooks :: struct {
	remote_fn:  Loop_Remote_Fn,
	reserve_fn: Loop_Worktree_Reserve_Fn,
	worker_fn:  Loop_Fix_Worker_Fn,
	probe_fn:   Loop_PR_Probe_Fn,
	merge_fn:   Loop_PR_Merge_Fn,
	sync_pr_fn: Loop_Fix_Sync_PR_Fn,
	now_fn:     proc() -> i64,
	kill_fn:    proc(finding_id: string, attempt_n: int) -> bool,
}

@(private = "file")
loop_rpc_hooks_mu: sync.Mutex
@(private = "file")
loop_rpc_hooks: Loop_RPC_Hooks

@(private = "package")
loop_rpc_hooks_set :: proc(h: Loop_RPC_Hooks) {
	sync.guard(&loop_rpc_hooks_mu)
	loop_rpc_hooks = h
}

@(private = "package")
loop_rpc_hooks_reset :: proc() {
	sync.guard(&loop_rpc_hooks_mu)
	loop_rpc_hooks = {}
}

@(private = "package")
loop_rpc_hooks_snapshot :: proc() -> Loop_RPC_Hooks {
	sync.guard(&loop_rpc_hooks_mu)
	return loop_rpc_hooks
}

// ---- Main-thread local .Projects & env snapshots (zero unsynchronized state access from workers) ----

@(private = "file")
loop_projects_slice_clone :: proc(src: []Project, allocator: runtime.Allocator) -> []Project {
	if len(src) == 0 do return nil
	out := make([dynamic]Project, 0, len(src), allocator)
	for p in src {
		append(&out, Project{
			id      = p.id,
			name    = strings.clone(p.name, allocator),
			label   = strings.clone(p.label, allocator),
			cwd     = strings.clone(p.cwd, allocator),
			group   = p.group,
			machine = p.machine,
			missing = p.missing,
			temp    = p.temp,
		})
	}
	return out[:]
}

@(private = "file")
loop_projects_snapshot_clone :: proc(allocator: runtime.Allocator) -> []Project {
	return loop_projects_slice_clone(state.projects[:], allocator)
}

@(private = "file")
loop_projects_snapshot_free :: proc(projects: []Project, allocator: runtime.Allocator) {
	for p in projects {
		delete(p.name, allocator)
		delete(p.label, allocator)
		delete(p.cwd, allocator)
	}
	delete(projects, allocator)
}

@(private = "file")
loop_env_clone :: proc(src: []string, allocator: runtime.Allocator) -> []string {
	if src == nil do return nil
	out := make([]string, len(src), allocator)
	for e, i in src do out[i] = strings.clone(e, allocator)
	return out
}

@(private = "file")
loop_env_free :: proc(env: []string, allocator: runtime.Allocator) {
	for e in env do delete(e, allocator)
	delete(env, allocator)
}

// Main-thread snapshot of child_base_env() scrubbed of EVERY Deckhand-owned env var,
// DECKHAND_* prefix, and legacy PI_DESK_* prefix (zero control/merge authority, preserves
// refreshed login-shell PATH on macOS GUI launches).
@(private = "file")
loop_worker_env_snapshot :: proc(allocator: runtime.Allocator) -> []string {
	base := child_base_env()
	out := make([dynamic]string, 0, len(base), allocator)
	for e in base {
		k := env_key(e)
		if k == "" do continue
		if env_desk_owned(k) || strings.has_prefix(k, "DECKHAND_") || strings.has_prefix(k, "PI_DESK_") {
			continue
		}
		append(&out, strings.clone(e, allocator))
	}
	return out[:]
}

// Pure parser & validator for `gh pr list --json number,url,headRefOid,baseRefName,isCrossRepository` output.
@(private = "package")
loop_gh_parse_open_pr_list :: proc(
	raw_json: string,
	owner_repo: string,
	base_branch: string,
	allocator := context.temp_allocator,
) -> Loop_Fix_PR_Discovery {
	canon_or, ok := loop_github_owner_repo_canonical(owner_repo, context.temp_allocator)
	if !ok {
		return {found = false, err = strings.clone("invalid repository for PR sync", allocator)}
	}
	val, perr := jg.parse_string(raw_json, .JSON, false, context.temp_allocator)
	if perr != nil {
		return {found = false, err = strings.clone("could not parse GitHub PR list response", allocator)}
	}
	arr, aok := val.(json.Array)
	if !aok || len(arr) == 0 {
		return {found = false, err = strings.clone("fix worker exited without opening a PR", allocator)}
	}
	for item in arr {
		obj, ook := item.(json.Object)
		if !ook do continue
		// Fail closed unless isCrossRepository is explicitly false so fork PRs cannot shadow same-repo PRs.
		is_cross, cross_ok := obj["isCrossRepository"].(json.Boolean)
		if !cross_ok || bool(is_cross) do continue
		num := 0
		if nv, nok := obj["number"]; nok {
			switch x in nv {
			case json.Integer: num = int(x)
			case json.Float:   num = int(x)
			case json.Null, json.Boolean, json.String, json.Array, json.Object:
			}
		}
		pr_url, _ := obj["url"].(json.String)
		head_oid, _ := obj["headRefOid"].(json.String)
		base_ref, _ := obj["baseRefName"].(json.String)
		head_low := strings.to_lower(strings.trim_space(head_oid), context.temp_allocator)
		if num <= 0 do continue
		if base_branch != "" && base_ref != base_branch do continue
		url_or, url_num, url_ok := loop_pr_url_parse(pr_url, context.temp_allocator)
		if !url_ok || url_or != canon_or || url_num != num do continue
		if !loop_merge_sha_full(head_low) do continue
		return Loop_Fix_PR_Discovery{
			found     = true,
			pr_number = num,
			pr_url    = strings.clone(pr_url, allocator),
			head_sha  = strings.clone(head_low, allocator),
			base_ref  = strings.clone(base_ref, allocator),
		}
	}
	return {found = false, err = strings.clone("fix worker exited without opening a valid PR on the target base branch", allocator)}
}

// Queries GitHub for an open PR matching (owner_repo, head_branch, base_branch) using the
// snapshotted allowlisted gh env (never touching login_env.children on background threads).
@(private = "package")
loop_gh_find_open_pr :: proc(
	owner_repo: string,
	head_branch: string,
	base_branch: string,
	gh_env: []string,
	allocator := context.temp_allocator,
) -> Loop_Fix_PR_Discovery {
	canon_or, ok := loop_github_owner_repo_canonical(owner_repo, context.temp_allocator)
	if !ok || strings.trim_space(head_branch) == "" {
		return {found = false, err = strings.clone("invalid repository or branch for PR sync", allocator)}
	}
	env := gh_env != nil ? gh_env : loop_gh_env(context.temp_allocator)
	argv := [?]string{
		"gh", "pr", "list",
		"--repo", fmt.tprintf("github.com/%s", canon_or),
		"--head", head_branch,
		"--state", "open",
		"--json", "number,url,headRefOid,baseRefName,isCrossRepository",
	}
	out, st := run_group(argv[:], LOOP_GH_TIMEOUT, cap = LOOP_GH_OUTPUT_MAX, env_vars = env)
	if st != .Ok {
		return {found = false, err = strings.clone("could not query GitHub for opened PR", allocator)}
	}
	return loop_gh_parse_open_pr_list(out, canon_or, base_branch, allocator)
}

// ---- Bounded PR-only worker process-group tracking ----

@(private = "file")
Loop_Fix_Proc :: struct {
	finding_id:     string, // heap
	attempt_n:      int,
	owner_repo:     string, // heap
	head_branch:    string, // heap
	base_branch:    string, // heap
	gh_env:         []string, // heap
	projects:       []Project, // heap
	hooks:          Loop_RPC_Hooks,
	pid:            posix.pid_t,
	stop_requested: bool, // atomic
	timeout:        time.Duration,
	started_at:     time.Tick,
	th:             ^thread.Thread,
}

@(private = "file")
loop_fix_proc_free :: proc(p: ^Loop_Fix_Proc) {
	if p == nil do return
	heap := runtime.heap_allocator()
	delete(p.finding_id, heap)
	delete(p.owner_repo, heap)
	delete(p.head_branch, heap)
	delete(p.base_branch, heap)
	loop_env_free(p.gh_env, heap)
	loop_projects_snapshot_free(p.projects, heap)
	free(p, heap)
}

@(private = "file")
loop_fix_procs_mu: sync.Mutex
@(private = "file")
loop_fix_procs_cond: sync.Cond
@(private = "file")
loop_fix_procs: [dynamic]^Loop_Fix_Proc
@(private = "file")
loop_fix_procs_done_threads: [dynamic]^thread.Thread
@(private = "file")
loop_fix_procs_shutdown_flag: bool

@(private = "file")
loop_fix_procs_join_done :: proc() {
	to_join: [dynamic]^thread.Thread
	sync.lock(&loop_fix_procs_mu)
	if len(loop_fix_procs_done_threads) > 0 {
		to_join = loop_fix_procs_done_threads
		loop_fix_procs_done_threads = {}
	}
	sync.unlock(&loop_fix_procs_mu)
	for th in to_join {
		thread.join(th)
		thread.destroy(th)
	}
	delete(to_join)
}

@(private = "file")
loop_fix_proc_exited_unreaped :: proc(pid: posix.pid_t) -> (exited: bool, echild: bool) {
	info: posix.siginfo_t
	r := posix.waitid(.P_PID, posix.id_t(pid), &info, {.EXITED, .NOHANG, .NOWAIT})
	if r < 0 {
		if posix.errno() == .ECHILD do return true, true
		return false, false
	}
	return info.si_pid == pid, false
}

@(private = "file")
loop_fix_proc_reaper :: proc(t: ^thread.Thread) {
	p := (^Loop_Fix_Proc)(t.data)
	th := p.th
	context.allocator = runtime.heap_allocator()
	// Outer defer runs AFTER free_all(temp_allocator) and AFTER all blocking gh discovery/sync completes,
	// so loop_rpc_tick() never blocks in thread.join(th) and loop_rpc_shutdown()/loop_fix_workers_wait()
	// wait cleanly until all reaper work finishes.
	defer {
		sync.lock(&loop_fix_procs_mu)
		for cur, i in loop_fix_procs {
			if cur == p {
				ordered_remove(&loop_fix_procs, i)
				break
			}
		}
		loop_fix_proc_free(p)
		if loop_fix_procs_done_threads.allocator.procedure == nil {
			loop_fix_procs_done_threads = make([dynamic]^thread.Thread, 0, 4, runtime.heap_allocator())
		}
		append(&loop_fix_procs_done_threads, th)
		sync.cond_broadcast(&loop_fix_procs_cond)
		sync.unlock(&loop_fix_procs_mu)
	}
	defer free_all(context.temp_allocator)

	deadline := time.tick_add(p.started_at, p.timeout)
	timed_out := false
	stopped := false
	killed := false
	echild := false
	kill_at: time.Tick

	for {
		exited, is_echild := loop_fix_proc_exited_unreaped(p.pid)
		if exited {
			echild = is_echild
			break
		}
		if !stopped && sync.atomic_load(&p.stop_requested) {
			stopped = true
			kill_at = time.tick_add(time.tick_now(), 2 * time.Second)
		}
		if !stopped && !timed_out && time.tick_diff(time.tick_now(), deadline) <= 0 {
			timed_out = true
			sync.lock(&loop_fix_procs_mu)
			if p.pid > 0 do _ = posix.kill(-p.pid, .SIGTERM)
			sync.unlock(&loop_fix_procs_mu)
			kill_at = time.tick_add(time.tick_now(), 2 * time.Second)
		}
		if (stopped || timed_out) && !killed && time.tick_diff(time.tick_now(), kill_at) <= 0 {
			killed = true
			sync.lock(&loop_fix_procs_mu)
			if p.pid > 0 do _ = posix.kill(-p.pid, .SIGKILL)
			sync.unlock(&loop_fix_procs_mu)
		}
		time.sleep(50 * time.Millisecond)
	}

	// Disarm p.pid under lock BEFORE SIGKILL/waitpid so loop_fix_worker_kill / loop_rpc_shutdown
	// can never signal a reused PID, while keeping p registered until this reaper finishes gh sync.
	sync.lock(&loop_fix_procs_mu)
	pid := p.pid
	p.pid = 0
	sync.unlock(&loop_fix_procs_mu)

	// Kill any surviving grandchildren in the worker's process group BEFORE reaping the leader
	// so pid / -pid cannot be reused by another process (matches changes_run.odin:325).
	if !echild && pid > 0 {
		_ = posix.kill(-pid, .SIGKILL)
	}

	wstatus: i32
	reaped := false
	if !echild && pid > 0 {
		for {
			r := posix.waitpid(pid, &wstatus, {})
			if r == pid {
				reaped = true
				break
			}
			if r < 0 && posix.errno() != .EINTR do break
		}
	}

	// On any worker exit without owner stop, either attach the opened PR (exit 0 + valid PR)
	// or mark the lane .Failed cleanly so LOOP_FIX_MAX_ACTIVE = 1 is NEVER wedged.
	if !stopped && !sync.atomic_load(&p.stop_requested) {
		now := loop_rpc_now(p.hooks)
		if timed_out {
			loop_fix_lane_mark_failed(p.finding_id, p.attempt_n, "fix worker timed out before opening a PR", now_override = now)
		} else if !reaped {
			loop_fix_lane_mark_failed(p.finding_id, p.attempt_n, "fix worker exited unexpectedly", now_override = now)
		} else if posix.WIFEXITED(wstatus) {
			// Check WIFEXITED before signal status: Odin dev-2026-09's Linux posix.WIFSIGNALED(0)
			// returns true for exit 0 (missing unsigned cast in musl's macro; see login_env.odin).
			if code := posix.WEXITSTATUS(wstatus); code != 0 {
				loop_fix_lane_mark_failed(p.finding_id, p.attempt_n, fmt.tprintf("fix worker exited with status %d", code), now_override = now)
			} else {
				attached := false
				fail_reason := "fix worker exited without opening a PR"
				if p.owner_repo != "" && p.head_branch != "" {
					disc: Loop_Fix_PR_Discovery
					if p.hooks.sync_pr_fn != nil {
						disc = p.hooks.sync_pr_fn(p.owner_repo, p.head_branch, p.base_branch, p.gh_env, context.temp_allocator)
					} else {
						disc = loop_gh_find_open_pr(p.owner_repo, p.head_branch, p.base_branch, p.gh_env, context.temp_allocator)
					}
					// Re-check stop_requested after blocking gh discovery so concurrent stop/shutdown wins cleanly.
					if sync.atomic_load(&p.stop_requested) do return
					head_low := strings.to_lower(strings.trim_space(disc.head_sha), context.temp_allocator)
					url_or, url_num, url_ok := loop_pr_url_parse(disc.pr_url, context.temp_allocator)
					base_ok := p.base_branch == "" || disc.base_ref == p.base_branch
					if disc.found && disc.pr_number > 0 && base_ok && url_ok && url_or == p.owner_repo && url_num == disc.pr_number && loop_merge_sha_full(head_low) {
						_, _, sync_err := loop_fix_lane_sync_pr(
							p.finding_id,
							pr_number_override = disc.pr_number,
							probe_fn           = p.hooks.probe_fn,
							now_override       = now,
							projects           = p.projects,
							remote_fn          = p.hooks.remote_fn,
							allocator          = context.temp_allocator,
							projects_snapshot  = true,
							gh_env             = p.gh_env,
						)
						if sync_err == "" {
							attached = true
						} else {
							fail_reason = sync_err
						}
					} else if disc.err != "" {
						fail_reason = disc.err
					} else {
						fail_reason = "fix worker exited without opening a valid PR"
					}
				}
				if !attached && !sync.atomic_load(&p.stop_requested) {
					loop_fix_lane_mark_failed(p.finding_id, p.attempt_n, fail_reason, now_override = now)
				}
			}
		} else if sig := wstatus & 0x7f; sig != 0 && sig != 0x7f {
			loop_fix_lane_mark_failed(p.finding_id, p.attempt_n, fmt.tprintf("fix worker terminated by signal %d", sig), now_override = now)
		} else {
			loop_fix_lane_mark_failed(p.finding_id, p.attempt_n, "fix worker exited unexpectedly", now_override = now)
		}
	}
}

// Terminates any active fix worker process group for finding_id (or exact attempt_n when > 0)
// without deleting partial worktree files on disk.
@(private = "package")
loop_fix_worker_kill :: proc(finding_id: string, attempt_n := 0) -> bool {
	hooks := loop_rpc_hooks_snapshot()
	if hooks.kill_fn != nil {
		return hooks.kill_fn(finding_id, attempt_n)
	}
	signalled := false
	sync.lock(&loop_fix_procs_mu)
	for p in loop_fix_procs {
		if p.finding_id != finding_id do continue
		if attempt_n > 0 && p.attempt_n != attempt_n do continue
		sync.atomic_store(&p.stop_requested, true)
		if p.pid > 0 do _ = posix.kill(-p.pid, .SIGTERM)
		signalled = true
	}
	sync.unlock(&loop_fix_procs_mu)
	return signalled
}

// Spawns a bounded process in its own process group (pgid == pid) inside `work_dir` and registers
// it in `loop_fix_procs` so `loop_fix_worker_kill` can terminate the entire process group on stop.
@(private = "package")
loop_fix_worker_spawn_argv :: proc(
	finding_id: string,
	attempt_n: int,
	work_dir: string,
	argv: []string,
	stdin_path: string,
	log_path: string,
	timeout := LOOP_FIX_WORKER_TIMEOUT,
	worker_env: []string = nil,
	owner_repo := "",
	head_branch := "",
	base_branch := "",
	gh_env: []string = nil,
	projects: []Project = nil,
	hooks: Loop_RPC_Hooks = {},
) -> (pid: posix.pid_t, err: string) {
	if len(argv) == 0 || work_dir == "" do return 0, "invalid worker invocation"
	when ODIN_TEST do test_guard_argv("loop_fix_worker_spawn_argv", argv, allow_tools = true)

	cargv := make([]cstring, len(argv) + 1, context.temp_allocator)
	for a, i in argv do cargv[i] = strings.clone_to_cstring(a, context.temp_allocator)

	// Build scrubbed environment from the main-thread snapshot (never iterating posix.environ on a worker thread).
	src_env := worker_env != nil ? worker_env : loop_worker_env_snapshot(context.temp_allocator)
	env_list := make([dynamic]cstring, 0, len(src_env) + 1, context.temp_allocator)
	for e in src_env {
		append(&env_list, strings.clone_to_cstring(e, context.temp_allocator))
	}
	append(&env_list, nil)

	in_fd: posix.FD = -1
	if stdin_path != "" {
		in_fd = posix.open(strings.clone_to_cstring(stdin_path, context.temp_allocator), {.NOFOLLOW, .CLOEXEC})
	} else {
		in_fd = posix.open("/dev/null", {.CLOEXEC})
	}
	if in_fd < 0 do return 0, "could not open worker input"
	defer posix.close(in_fd)

	out_fd: posix.FD = -1
	if log_path != "" {
		out_fd = posix.open(strings.clone_to_cstring(log_path, context.temp_allocator), {.WRONLY, .CREAT, .TRUNC, .NOFOLLOW, .CLOEXEC}, {.IRUSR, .IWUSR})
	} else {
		out_fd = posix.open("/dev/null", {.WRONLY, .CLOEXEC})
	}
	if out_fd < 0 do return 0, "could not open worker log"
	defer posix.close(out_fd)

	attr, fa: [512]u8
	posix_spawnattr_init(&attr)
	defer posix_spawnattr_destroy(&attr)
	posix_spawnattr_setflags(&attr, i16(POSIX_SPAWN_SETPGROUP | POSIX_SPAWN_CLOEXEC_DEFAULT))
	posix_spawnattr_setpgroup(&attr, 0)

	posix_spawn_file_actions_init(&fa)
	defer posix_spawn_file_actions_destroy(&fa)
	posix_spawn_file_actions_adddup2(&fa, i32(in_fd), 0)
	posix_spawn_file_actions_adddup2(&fa, i32(out_fd), 1)
	posix_spawn_file_actions_adddup2(&fa, i32(out_fd), 2)
	posix_spawn_file_actions_addchdir_np(&fa, strings.clone_to_cstring(work_dir, context.temp_allocator))

	heap := runtime.heap_allocator()
	p := new(Loop_Fix_Proc, heap)
	p.finding_id = strings.clone(finding_id, heap)
	p.attempt_n = attempt_n
	p.owner_repo = owner_repo != "" ? strings.clone(owner_repo, heap) : ""
	p.head_branch = head_branch != "" ? strings.clone(head_branch, heap) : ""
	p.base_branch = base_branch != "" ? strings.clone(base_branch, heap) : ""
	p.gh_env = loop_env_clone(gh_env, heap)
	p.projects = loop_projects_slice_clone(projects, heap)
	p.hooks = hooks
	p.timeout = timeout > 0 ? timeout : LOOP_FIX_WORKER_TIMEOUT
	p.started_at = time.tick_now()

	prev_alloc := context.allocator
	context.allocator = heap
	th := thread.create(loop_fix_proc_reaper)
	context.allocator = prev_alloc
	if th == nil {
		loop_fix_proc_free(p)
		return 0, "could not create worker monitor thread"
	}
	p.th = th
	th.data = rawptr(p)

	sync.lock(&loop_fix_procs_mu)
	if loop_fix_procs_shutdown_flag {
		sync.unlock(&loop_fix_procs_mu)
		thread.destroy(th)
		loop_fix_proc_free(p)
		return 0, "core is shutting down"
	}
	sync.rw_mutex_shared_lock(&fork_lock)
	serr := posix.posix_spawnp(&pid, cargv[0], &fa, &attr, raw_data(cargv), raw_data(env_list))
	sync.rw_mutex_shared_unlock(&fork_lock)
	if serr != .NONE {
		sync.unlock(&loop_fix_procs_mu)
		thread.destroy(th)
		loop_fix_proc_free(p)
		return 0, "could not start fix worker process"
	}
	p.pid = pid
	if loop_fix_procs.allocator.procedure == nil {
		loop_fix_procs = make([dynamic]^Loop_Fix_Proc, 0, 4, heap)
	}
	append(&loop_fix_procs, p)
	sync.unlock(&loop_fix_procs_mu)

	thread.start(th)
	return pid, ""
}

// Writes text atomically to a 0600 file inside `<home_root>/loop/<subdir>/<name>` (no symlinks).
@(private = "file")
loop_fix_write_private_file :: proc(subdir, name, text: string) -> (path: string, err: string) {
	base := loop_findings_path()
	if base == "" do return "", "data directory is not available"
	loop_dir := strings.trim_suffix(base, "/findings.json")
	dir := fmt.tprintf("%s/%s", loop_dir, subdir)
	os.make_directory_all(dir)
	_ = posix.chmod(strings.clone_to_cstring(dir, context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR})
	path = fmt.tprintf("%s/%s", dir, name)
	fd := posix.open(strings.clone_to_cstring(path, context.temp_allocator), {.WRONLY, .CREAT, .TRUNC, .NOFOLLOW, .CLOEXEC}, {.IRUSR, .IWUSR})
	if fd < 0 do return "", "could not create worker prompt file"
	defer posix.close(fd)
	raw := transmute([]u8)text
	written := 0
	for written < len(raw) {
		rem := len(raw) - written
		n := posix.write(fd, &raw[written], uint(rem))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return "", "could not write worker prompt file"
		}
		written += int(n)
	}
	return path, ""
}

@(private = "file")
Loop_Fix_Prod_Ctx :: struct {
	pi_path:    string,
	worker_env: []string,
	gh_env:     []string,
	projects:   []Project,
	hooks:      Loop_RPC_Hooks,
}

// Production PR-only worker: spawns bounded non-interactive `pi --no-session --print` in the
// reserved isolated worktree with the data-fenced PR-only brief on stdin and zero merge authority.
@(private = "file")
loop_fix_prod_worker_run :: proc(ctx: Loop_Fix_Prod_Ctx, job: Loop_Fix_Job, brief: string, allocator := context.temp_allocator) -> Loop_Fix_Dispatch_Result {
	if strings.trim_space(ctx.pi_path) == "" {
		return {started = false, err = strings.clone(JOBS_NEED_PI, allocator)}
	}
	if job.worktree_path == "" {
		return {started = false, err = strings.clone("missing reserved worktree path", allocator)}
	}
	// Re-check lane phase before spawning so a concurrent "stop" aborts before exec.
	if !loop_fix_lane_is_running(job.finding_id, job.attempt_n) {
		return {started = false, err = strings.clone("fix or revert lane was stopped", allocator)}
	}
	prompt_name := fmt.tprintf("%s-a%d.prompt.md", job.finding_id, job.attempt_n)
	prompt_path, perr := loop_fix_write_private_file("prompts", prompt_name, brief)
	if perr != "" {
		return {started = false, err = strings.clone(perr, allocator)}
	}
	log_name := fmt.tprintf("%s-a%d.log", job.finding_id, job.attempt_n)
	log_path, lerr := loop_fix_write_private_file("logs", log_name, "")
	if lerr != "" {
		return {started = false, err = strings.clone(lerr, allocator)}
	}
	base_branch := job.repo_cwd != "" ? loop_git_default_base(job.repo_cwd, context.temp_allocator) : ""
	argv := [?]string{ctx.pi_path, "--no-session", "--print"}
	_, serr := loop_fix_worker_spawn_argv(
		job.finding_id,
		job.attempt_n,
		job.worktree_path,
		argv[:],
		prompt_path,
		log_path,
		worker_env  = ctx.worker_env,
		owner_repo  = job.owner_repo,
		head_branch = job.branch,
		base_branch = base_branch,
		gh_env      = ctx.gh_env,
		projects    = ctx.projects,
		hooks       = ctx.hooks,
	)
	if serr != "" {
		return {started = false, err = strings.clone(serr, allocator)}
	}
	return {started = true}
}

@(thread_local, private = "file")
loop_fix_prod_ctx_tls: Loop_Fix_Prod_Ctx

@(private = "file")
loop_fix_prod_worker_adapter :: proc(job: Loop_Fix_Job, brief: string, allocator := context.temp_allocator) -> Loop_Fix_Dispatch_Result {
	return loop_fix_prod_worker_run(loop_fix_prod_ctx_tls, job, brief, allocator)
}

// ---- Async job pool for Loop v4 RPCs ----

@(private = "file")
Loop_RPC_Kind :: enum u8 {
	Fix,
	Merge_Preview,
	Merge_Confirm,
}

@(private = "file")
Loop_RPC_Job :: struct {
	kind:        Loop_RPC_Kind,
	id:          string, // heap
	v:           u64,
	action:      string, // heap ("fix" | "revert")
	merge_token: string, // heap
	caller:      Caller, // resolved hub/web flags
	projects:    []Project, // heap-cloned eligible local .Projects
	pi_path:     string, // heap snapshot of job_pi_path()
	worker_env:  []string, // heap snapshot of scrubbed child_base_env()
	gh_env:      []string, // heap snapshot of allowlisted loop_gh_env()
	hooks:       Loop_RPC_Hooks,
}

@(private = "file")
loop_rpc_pool := Async_Job_Pool{
	label       = "loop_finding",
	max_workers = LOOP_RPC_MAX_WORKERS,
}

@(private = "file")
loop_rpc_job_free :: proc(job: ^Loop_RPC_Job) {
	if job == nil do return
	heap := runtime.heap_allocator()
	delete(job.id, heap)
	delete(job.action, heap)
	trust_wipe(transmute([]u8)job.merge_token)
	delete(job.merge_token, heap)
	delete(job.pi_path, heap)
	loop_env_free(job.worker_env, heap)
	loop_env_free(job.gh_env, heap)
	loop_projects_snapshot_free(job.projects, heap)
	free(job, heap)
}

@(private = "file")
loop_rpc_job_free_raw :: proc(ctx: rawptr) {
	loop_rpc_job_free((^Loop_RPC_Job)(ctx))
}

@(private = "file")
loop_rpc_now :: proc(hooks: Loop_RPC_Hooks) -> i64 {
	if hooks.now_fn != nil do return hooks.now_fn()
	return 0
}

@(private = "file")
loop_rpc_encode_fix_result :: proc(action: string, job: Loop_Fix_Job, allocator: runtime.Allocator) -> string {
	pr_url := job.pr_url
	if loop_pr_diff_url(pr_url, job.pr_number) == "" do pr_url = ""
	wire := Atlas_Wire_Loop_Fix_Result{
		finding_id    = job.finding_id,
		attempt_n     = job.attempt_n,
		action        = action,
		phase         = loop_fix_phase_name(job.phase),
		branch        = job.branch,
		worktree_path = job.worktree_path,
		pr_number     = job.pr_number,
		pr_url        = pr_url,
		blocker       = job.blocker,
	}
	return strings.clone(strings.trim_space(json_store_encode(wire)), allocator)
}

@(private = "file")
loop_rpc_encode_merge_preview :: proc(res: Loop_Merge_Preview_Result, allocator: runtime.Allocator) -> string {
	ready := res.gate.outcome == .Preview_Ready
	pr_num := ready ? res.preview.pr_number : res.live.pr_number
	pr_url := ready ? res.preview.pr_url : res.live.url
	diff_url := loop_pr_diff_url(pr_url, pr_num)
	if diff_url == "" do pr_url = ""
	wire := Atlas_Wire_Loop_Merge_Preview{
		outcome         = ready ? "preview_ready" : "continue_on_mac",
		reason          = ready ? "" : res.gate.reason,
		continue_on_mac = !ready,
		merge_token     = ready ? res.preview.merge_token : "",
		repo            = ready ? res.preview.owner_repo : res.live.owner_repo,
		pr_number       = pr_num,
		pr_url          = pr_url,
		diff_url        = diff_url,
		base_ref        = ready ? res.preview.base_ref : res.live.base_ref,
		base_sha        = ready ? res.preview.base_sha : res.live.base_sha,
		head_sha        = ready ? res.preview.head_sha : res.live.head_sha,
		additions       = ready ? res.preview.additions : res.live.additions,
		deletions       = ready ? res.preview.deletions : res.live.deletions,
		files           = res.live.files,
		ci_state        = res.live.ci_state,
		review_decision = res.live.review_decision,
		revert          = res.preview.is_revert,
		reverts_sha     = res.preview.reverts_sha,
		expires_at      = ready ? res.preview.expires_at : 0,
	}
	return strings.clone(strings.trim_space(json_store_encode(wire)), allocator)
}

@(private = "file")
loop_rpc_encode_merge_confirm :: proc(res: Loop_Merge_Confirm_Result, allocator: runtime.Allocator) -> string {
	status := "refused"
	reason := ""
	continue_on_mac := true
	merged_sha := ""
	if res.ok {
		status = "merged"
		merged_sha = res.merged_sha
		continue_on_mac = false
	} else if res.ambiguous {
		status = "ambiguous"
		reason = res.error != "" ? res.error : res.gate.reason
	} else {
		status = "refused"
		reason = res.error != "" ? res.error : res.gate.reason
	}
	wire := Atlas_Wire_Loop_Merge_Confirm{
		ok              = res.ok,
		status          = status,
		merged_sha      = merged_sha,
		reason          = reason,
		continue_on_mac = continue_on_mac,
	}
	return strings.clone(strings.trim_space(json_store_encode(wire)), allocator)
}

@(private = "file")
loop_rpc_run_job_raw :: proc(ctx: rawptr, cancelled: ^bool, allocator: runtime.Allocator) -> (data: string, err: string) {
	job := (^Loop_RPC_Job)(ctx)
	scratch: virtual.Arena
	_ = virtual.arena_init_growing(&scratch)
	defer virtual.arena_destroy(&scratch)
	prev_temp := context.temp_allocator
	context.temp_allocator = virtual.arena_allocator(&scratch)
	defer context.temp_allocator = prev_temp

	if cancelled != nil && sync.atomic_load(cancelled) {
		return "", strings.clone("cancelled", allocator)
	}
	now := loop_rpc_now(job.hooks)
	switch job.kind {
	case .Fix:
		is_revert := job.action == "revert"
		wfn := job.hooks.worker_fn
		if wfn == nil {
			loop_fix_prod_ctx_tls = {
				pi_path    = job.pi_path,
				worker_env = job.worker_env,
				gh_env     = job.gh_env,
				projects   = job.projects,
				hooks      = job.hooks,
			}
			defer loop_fix_prod_ctx_tls = {}
			wfn = loop_fix_prod_worker_adapter
		}
		lane, lerr := loop_fix_lane_start(
			job.id,
			job.v,
			is_revert,
			job.caller,
			projects        = job.projects,
			remote_fn       = job.hooks.remote_fn,
			reserve_fn      = job.hooks.reserve_fn,
			worker_fn       = wfn,
			now_override    = now,
			allocator       = context.temp_allocator,
			caller_resolved = true,
		)
		if cancelled != nil && sync.atomic_load(cancelled) {
			return "", strings.clone("cancelled", allocator)
		}
		if lerr != "" {
			return "", strings.clone(lerr, allocator)
		}
		return loop_rpc_encode_fix_result(job.action, lane, allocator), ""

	case .Merge_Preview:
		res := loop_merge_preview_issue(
			job.id,
			job.v,
			job.caller,
			probe_fn        = job.hooks.probe_fn,
			now_override    = now,
			projects        = job.projects,
			remote_fn       = job.hooks.remote_fn,
			allocator       = context.temp_allocator,
			caller_resolved = true,
			gh_env          = job.gh_env,
			cancelled       = cancelled,
		)
		if cancelled != nil && sync.atomic_load(cancelled) {
			return "", strings.clone("cancelled", allocator)
		}
		return loop_rpc_encode_merge_preview(res, allocator), ""

	case .Merge_Confirm:
		res := loop_merge_confirm_execute(
			job.id,
			job.v,
			job.merge_token,
			job.caller,
			probe_fn        = job.hooks.probe_fn,
			merge_fn        = job.hooks.merge_fn,
			now_override    = now,
			projects        = job.projects,
			remote_fn       = job.hooks.remote_fn,
			allocator       = context.temp_allocator,
			caller_resolved = true,
			gh_env          = job.gh_env,
			cancelled       = cancelled,
		)
		if cancelled != nil && sync.atomic_load(cancelled) {
			return "", strings.clone("cancelled", allocator)
		}
		return loop_rpc_encode_merge_confirm(res, allocator), ""
	}
	return "", strings.clone("unknown loop rpc", allocator)
}

// ---- Command handlers (main thread) ----

@(private = "file")
loop_rpc_resolve_caller :: proc(caller: Caller) -> Caller {
	eff := caller
	eff.hub = caller_from_hub(caller)
	eff.web = caller_from_web(caller)
	return eff
}

loop_finding_fix_apply :: proc(c: Loop_Finding_Fix, caller: Caller, request_id: u64 = 0) -> (Result, bool) {
	if !loop_owner_caller_ok(caller) {
		return fail("only the owner on Mac or paired phone may start or stop a fix or revert"), false
	}
	if c.id == "" || c.v == 0 {
		return fail("finding id and version are required"), false
	}
	if c.action != "fix" && c.action != "revert" && c.action != "stop" {
		return fail("action must be fix, revert, or stop"), false
	}
	eff := loop_rpc_resolve_caller(caller)
	hooks := loop_rpc_hooks_snapshot()

	if c.action == "stop" {
		lane, lerr := loop_fix_lane_stop(
			c.id,
			c.v,
			eff,
			now_override    = loop_rpc_now(hooks),
			allocator       = context.temp_allocator,
			caller_resolved = true,
		)
		if lerr != "" do return fail(lerr), false
		_ = loop_fix_worker_kill(c.id, lane.attempt_n)
		return {ok = true, data = loop_rpc_encode_fix_result("stop", lane, context.temp_allocator)}, false
	}

	heap := runtime.heap_allocator()
	job := new(Loop_RPC_Job, heap)
	job.kind = .Fix
	job.id = strings.clone(c.id, heap)
	job.v = c.v
	job.action = strings.clone(c.action, heap)
	job.caller = eff
	job.projects = loop_projects_snapshot_clone(heap)
	job.pi_path = strings.clone(job_pi_path(), heap)
	job.worker_env = loop_worker_env_snapshot(heap)
	job.gh_env = loop_gh_env(heap)
	job.hooks = hooks
	return async_job_pool_submit(&loop_rpc_pool, request_id, eff, time.tick_now(), rawptr(job), loop_rpc_run_job_raw, loop_rpc_job_free_raw), false
}

loop_finding_merge_preview_apply :: proc(c: Loop_Finding_Merge_Preview, caller: Caller, request_id: u64 = 0) -> (Result, bool) {
	if !loop_owner_caller_ok(caller) {
		return fail("only the owner on Mac or paired phone may preview a merge"), false
	}
	if c.id == "" || c.v == 0 {
		return fail("finding id and version are required"), false
	}
	eff := loop_rpc_resolve_caller(caller)
	heap := runtime.heap_allocator()
	job := new(Loop_RPC_Job, heap)
	job.kind = .Merge_Preview
	job.id = strings.clone(c.id, heap)
	job.v = c.v
	job.caller = eff
	job.projects = loop_projects_snapshot_clone(heap)
	job.gh_env = loop_gh_env(heap)
	job.hooks = loop_rpc_hooks_snapshot()
	return async_job_pool_submit(&loop_rpc_pool, request_id, eff, time.tick_now(), rawptr(job), loop_rpc_run_job_raw, loop_rpc_job_free_raw), false
}

loop_finding_merge_confirm_apply :: proc(c: Loop_Finding_Merge_Confirm, caller: Caller, request_id: u64 = 0) -> (Result, bool) {
	if !loop_owner_caller_ok(caller) {
		return fail("only the owner on Mac or paired phone may confirm a merge"), false
	}
	if c.id == "" || c.v == 0 || c.merge_token == "" {
		return fail("finding id, version, and merge_token are required"), false
	}
	eff := loop_rpc_resolve_caller(caller)
	heap := runtime.heap_allocator()
	job := new(Loop_RPC_Job, heap)
	job.kind = .Merge_Confirm
	job.id = strings.clone(c.id, heap)
	job.v = c.v
	job.merge_token = strings.clone(c.merge_token, heap)
	job.caller = eff
	job.projects = loop_projects_snapshot_clone(heap)
	job.gh_env = loop_gh_env(heap)
	job.hooks = loop_rpc_hooks_snapshot()
	return async_job_pool_submit(&loop_rpc_pool, request_id, eff, time.tick_now(), rawptr(job), loop_rpc_run_job_raw, loop_rpc_job_free_raw), false
}

// ---- Core tick, cancellation & shutdown wiring ----

// Cancels an in-flight async Loop RPC request when the requester cancels or disconnects.
@(private = "package")
loop_rpc_cancel :: proc(request_id: u64, why: string) -> bool {
	return async_job_pool_cancel(&loop_rpc_pool, request_id, why)
}

// Drains completed async Loop RPC jobs and joins finished worker reaper threads on the core thread.
@(private = "package")
loop_rpc_tick :: proc() {
	async_job_pool_tick(&loop_rpc_pool)
	loop_fix_procs_join_done()
}

// Shuts down async Loop RPC workers and terminates any active fix worker process groups cleanly
// without deleting partial worktrees.
@(private = "package")
loop_rpc_shutdown :: proc() {
	async_job_pool_shutdown(&loop_rpc_pool)
	sync.lock(&loop_fix_procs_mu)
	loop_fix_procs_shutdown_flag = true
	for p in loop_fix_procs {
		sync.atomic_store(&p.stop_requested, true)
		if p.pid > 0 do _ = posix.kill(-p.pid, .SIGTERM)
	}
	for len(loop_fix_procs) > 0 {
		sync.cond_wait(&loop_fix_procs_cond, &loop_fix_procs_mu)
	}
	delete(loop_fix_procs)
	loop_fix_procs = {}
	loop_fix_procs_shutdown_flag = false
	sync.unlock(&loop_fix_procs_mu)
	loop_fix_procs_join_done()
}

// Waits for all active Loop RPC workers to finish (used in tests).
@(private = "package", require_results)
loop_rpc_wait :: proc(timeout := 30 * time.Second) -> bool {
	return async_job_pool_wait(&loop_rpc_pool, timeout)
}

// Waits for all active spawned worker processes to exit and be reaped (used in tests).
@(private = "package", require_results)
loop_fix_workers_wait :: proc(timeout := 10 * time.Second) -> bool {
	deadline := time.tick_add(time.tick_now(), timeout)
	done := true
	sync.lock(&loop_fix_procs_mu)
	for len(loop_fix_procs) > 0 {
		left := time.tick_diff(time.tick_now(), deadline)
		if left <= 0 {
			done = false
			break
		}
		sync.cond_wait_with_timeout(&loop_fix_procs_cond, &loop_fix_procs_mu, left)
	}
	sync.unlock(&loop_fix_procs_mu)
	loop_fix_procs_join_done()
	return done
}
