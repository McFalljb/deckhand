package core

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:testing"
import "core:time"

@(private = "file")
rq_started: [dynamic]string
@(private = "file")
rq_started_mu: sync.Mutex
@(private = "file")
rq_start_threads: [dynamic]bool // true when the start hook ran on a non-core (worker) thread

@(private = "file")
rq_core_thread_id: int

@(private = "file")
rq_on_start :: proc(r: ^Review_Async_Run) {
	sync.lock(&rq_started_mu)
	defer sync.unlock(&rq_started_mu)
	append(&rq_started, strings.clone(r.queue_key, runtime.heap_allocator()))
	append(&rq_start_threads, sync.current_thread_id() != rq_core_thread_id)
}

@(private = "file")
rq_setup :: proc(tag: string) -> string {
	heap := runtime.heap_allocator()
	tmp_raw, _ := os.temp_dir(context.temp_allocator)
	root := fmt.aprintf("%s/dh-runner-test-%s-%d", strings.trim_right(tmp_raw, "/"), tag, time.now()._nsec, allocator = heap)
	os.make_directory_all(root)
	review_loop_reset(root)
	rq_core_thread_id = sync.current_thread_id()
	sync.lock(&rq_started_mu)
	if rq_started == nil do rq_started = make([dynamic]string, heap)
	if rq_start_threads == nil do rq_start_threads = make([dynamic]bool, heap)
	for k in rq_started do delete(k, heap)
	clear(&rq_started)
	clear(&rq_start_threads)
	sync.unlock(&rq_started_mu)
	atlas_runner_test_on_start = rq_on_start
	return root
}

@(private = "file")
rq_teardown :: proc(root: string) {
	atlas_runner_test_on_start = nil
	review_loop_reset("")
	_ = os.remove_all(root)
	delete(root, runtime.heap_allocator())
}

// An inert run (no investigate/synth/digest step, no pi): its worker finishes immediately.
@(private = "file")
rq_run :: proc(root, key: string) -> ^Review_Async_Run {
	heap := runtime.heap_allocator()
	dir := fmt.aprintf("%s/%s", root, strings.trim_left(strings.trim_prefix(key, "investigate:"), ":"), allocator = heap)
	for &ch in transmute([]u8)dir do if ch == ':' do ch = '_'
	os.make_directory_all(dir)
	r := new(Review_Async_Run, heap)
	r.out_fd, r.err_fd = -1, -1
	r.run_dir = dir
	r.summary_path = fmt.aprintf("%s/summary.md", dir, allocator = heap)
	r.stderr_path = fmt.aprintf("%s/stderr.log", dir, allocator = heap)
	r.meta_path = fmt.aprintf("%s/meta.json", dir, allocator = heap)
	return r
}

@(private = "file")
rq_started_snapshot :: proc() -> []string {
	sync.lock(&rq_started_mu)
	defer sync.unlock(&rq_started_mu)
	out := make([]string, len(rq_started), context.temp_allocator)
	for k, i in rq_started do out[i] = strings.clone(k, context.temp_allocator)
	return out
}

@(test)
atlas_runner_queue_priority_fifo_dedup_cancel_and_core_thread_harvest :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root := rq_setup("prio")
	defer rq_teardown(root)

	occ := atlas_runner_occupy_for_test("test:occupant", .Auto_Investigate)
	testing.expect(t, occ != nil, "placeholder occupies the slot")

	p1, d1, e1 := atlas_runner_submit(rq_run(root, "synthesis"), .Synthesis, "synthesis", 0)
	testing.expect(t, e1 == "" && !d1 && p1 == 1, "synthesis queued first in line")
	p2, _, _ := atlas_runner_submit(rq_run(root, "investigate:case_auto"), .Auto_Investigate, "investigate:case_auto", 0)
	testing.expect_value(t, p2, 1) // background investigate outranks legacy synthesis
	p3, _, _ := atlas_runner_submit(rq_run(root, "learn:sess_x"), .Learn, "learn:sess_x", 0)
	testing.expect_value(t, p3, 1) // a user /learn outranks every background item
	p4, _, _ := atlas_runner_submit(rq_run(root, "investigate:case_user"), .On_Demand_Investigate, "investigate:case_user", 7001)
	testing.expect_value(t, p4, 1)
	p5, _, _ := atlas_runner_submit(rq_run(root, "learn:sess_y"), .Learn, "learn:sess_y", 0)
	testing.expect_value(t, p5, 3) // FIFO within the /learn priority

	keys := atlas_runner_queue_keys_for_test()
	want := []string{"investigate:case_user", "learn:sess_x", "learn:sess_y", "investigate:case_auto", "synthesis"}
	testing.expect_value(t, len(keys), len(want))
	for k, i in want do if i < len(keys) do testing.expectf(t, keys[i] == k, "queue[%d] = %s, want %s", i, keys[i], k)

	// Dedup by (kind, target): the same Case joins its queued item; a user request promotes a
	// background item to the user priority (keeping its original enqueue order).
	p6, d6, _ := atlas_runner_submit(rq_run(root, "investigate:case_auto"), .On_Demand_Investigate, "investigate:case_auto", 7002)
	testing.expect(t, d6, "second request for the same Case is deduplicated")
	testing.expect_value(t, p6, 1)
	q, uq, running := atlas_runner_queue_stats()
	testing.expect(t, q == 5 && uq == 4 && running, "5 queued (4 user), placeholder running")
	pj, joined := atlas_runner_join_existing("learn:sess_x", .Learn, 0)
	testing.expect(t, joined && pj == 3, "join_existing reports the queued position")

	// Cancel a queued item.
	testing.expect(t, atlas_runner_cancel_key("learn:sess_y"), "queued item cancelled")
	testing.expect(t, !atlas_runner_cancel_key("learn:sess_y"), "already gone")
	_, found := atlas_runner_position("learn:sess_y")
	testing.expect(t, !found, "cancelled item left the queue")

	// Harvest + dequeue happen only on the core thread: releasing the running placeholder never
	// starts the next run until the core tick harvests it.
	atlas_runner_release_for_test(occ)
	time.sleep(30 * time.Millisecond)
	testing.expect_value(t, len(rq_started_snapshot()), 0)
	for _ in 0 ..< 400 {
		review_idle_tick()
		if !review_is_running() do break
		time.sleep(5 * time.Millisecond)
	}
	testing.expect(t, !review_is_running(), "queue drained by core-thread ticks")
	got := rq_started_snapshot()
	want_order := []string{"investigate:case_auto", "investigate:case_user", "learn:sess_x", "synthesis"}
	testing.expect_value(t, len(got), len(want_order))
	for k, i in want_order do if i < len(got) do testing.expectf(t, got[i] == k, "start[%d] = %s, want %s", i, got[i], k)
	sync.lock(&rq_started_mu)
	for off in rq_start_threads do testing.expect(t, !off, "every dequeue ran on the core thread")
	sync.unlock(&rq_started_mu)
}

@(test)
atlas_runner_queue_bounded_evicts_background_then_refuses_users :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root := rq_setup("bound")
	defer rq_teardown(root)

	occ := atlas_runner_occupy_for_test("test:occupant", .Learn)
	defer { atlas_runner_release_for_test(occ); _ = review_wait_for_idle(5 * time.Second) }

	for i in 0 ..< ATLAS_RUNNER_QUEUE_CAP {
		key := fmt.tprintf("investigate:bg%d", i)
		_, _, err := atlas_runner_submit(rq_run(root, key), .Auto_Investigate, key, 0)
		testing.expectf(t, err == "", "background %d queued: %s", i, err)
	}
	// A full queue refuses more background work (no eviction for background requests).
	_, _, bg_err := atlas_runner_submit(rq_run(root, "investigate:bg_extra"), .Auto_Investigate, "investigate:bg_extra", 0)
	testing.expect(t, bg_err != "", "background refused on a full queue")

	// User runs evict queued background items (newest first) instead of failing.
	for i in 0 ..< ATLAS_RUNNER_QUEUE_CAP {
		key := fmt.tprintf("learn:user%d", i)
		pos, _, err := atlas_runner_submit(rq_run(root, key), .Learn, key, 0)
		testing.expectf(t, err == "" && pos == i + 1, "user %d queued at %d (err %q)", i, pos, err)
	}
	q, uq, _ := atlas_runner_queue_stats()
	testing.expect(t, q == ATLAS_RUNNER_QUEUE_CAP && uq == ATLAS_RUNNER_QUEUE_CAP, "queue now holds only user runs")
	_, found := atlas_runner_position("investigate:bg0")
	testing.expect(t, !found, "background items were evicted")

	// Only a queue holding nothing but user runs refuses a new one, with a clear message.
	_, _, full_err := atlas_runner_submit(rq_run(root, "learn:overflow"), .On_Demand_Investigate, "learn:overflow", 0)
	testing.expect_value(t, full_err, ATLAS_RUNNER_QUEUE_FULL_MSG)
	testing.expect(t, !strings.contains(full_err, "busy"), "never a busy failure")
}

@(test)
atlas_runner_background_never_preempts_and_user_runs_first :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root := rq_setup("starve")
	defer rq_teardown(root)

	// A background run is executing; a user run queued behind it is not killed or reordered by it,
	// and starts before any background item queued earlier.
	occ := atlas_runner_occupy_for_test("investigate:bg_running", .Auto_Investigate)
	_, _, _ = atlas_runner_submit(rq_run(root, "investigate:bg_waiting"), .Auto_Investigate, "investigate:bg_waiting", 0)
	pos_u, _, _ := atlas_runner_submit(rq_run(root, "investigate:user"), .On_Demand_Investigate, "investigate:user", 0)
	testing.expect_value(t, pos_u, 1)
	testing.expect(t, !sync.atomic_load(&occ.stop_requested), "the running background run is never pre-empted")
	atlas_runner_release_for_test(occ)
	for _ in 0 ..< 400 {
		review_idle_tick()
		if !review_is_running() do break
		time.sleep(5 * time.Millisecond)
	}
	got := rq_started_snapshot()
	testing.expect(t, len(got) == 2 && got[0] == "investigate:user" && got[1] == "investigate:bg_waiting", "user run starts before queued background work")
}
