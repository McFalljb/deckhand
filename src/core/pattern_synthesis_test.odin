package core

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import sq "../sqlite"

// ---- Step 1: Zero-LLM Recurring Correction Detector ----

@(test)
pattern_synthesis_step1_recurring_corrections :: proc(t: ^testing.T) {
	d1 := Synth_Session_Digest{
		session_label    = "sess_aaaa1111",
		user_corrections = make([dynamic]string, context.temp_allocator),
	}
	append(&d1.user_corrections,
		"Always run ./build.sh test with PATH=/usr/bin before opening pull request",
		"please don't use bun install for packages",
		"Please prefer ripgrep over grep in shell scripts",
		"Please prefer ripgrep over grep in shell scripts for speed", // duplicate in SAME session only
		"Please run prettier format check on typescript files before you edit frontend templates",
	)

	d2 := Synth_Session_Digest{
		session_label    = "sess_bbbb2222",
		user_corrections = make([dynamic]string, context.temp_allocator),
	}
	append(&d2.user_corrections,
		"Please always run ./build.sh test with PATH=/usr/bin before pull request",
		"please use bun install for packages", // opposite polarity to mid-sentence "don't"!
		"When you run database migration files never edit production schema directly without backup", // shares 3 generic words (run, files, edit) but unrelated (< 0.50 Jaccard)
	)

	d3 := Synth_Session_Digest{
		session_label    = "sess_cccc3333",
		user_corrections = make([dynamic]string, context.temp_allocator),
	}
	append(&d3.user_corrections,
		"Remember to always run ./build.sh test with PATH=/usr/bin before opening pull request",
	)

	digests := []Synth_Session_Digest{d1, d2, d3}
	rec := synth_detect_recurring_corrections(digests, context.allocator)
	defer {
		for &r in rec do synth_recurring_correction_free(&r, context.allocator)
		delete(rec)
	}

	// Only the ./build.sh test correction recurs across >= 2 distinct sessions with same polarity
	// and Jaccard >= 0.50.
	// - "please don't use bun install for packages" vs "please use bun install for packages" -> opposite polarity, MUST NOT group.
	// - "ripgrep" only appeared in d1 (twice in same session) -> MUST NOT emit.
	// - Unrelated long corrections sharing 3 generic words (run, files, edit) -> Jaccard < 0.50, MUST NOT group.
	testing.expect_value(t, len(rec), 1)
	if len(rec) == 1 {
		testing.expect_value(t, rec[0].session_count, 3)
		testing.expect_value(t, rec[0].why, "You said this in 3 sessions")
		testing.expect_value(t, len(rec[0].session_labels), 3)
		testing.expect(t, strings.contains(rec[0].text, "./build.sh test"), "expected recurring build.sh correction")
	}
}

// ---- Step 2: Odin-Enforced Quote Grounding Verifier ----

@(test)
pattern_synthesis_step2_quote_grounding_verifier :: proc(t: ^testing.T) {
	d1 := Synth_Session_Digest{
		session_label         = "sess_1111aaaa",
		user_corrections      = make([dynamic]string, context.temp_allocator),
		repeated_failing_cmds = make([dynamic]string, context.temp_allocator),
		digest_text           = "### Session sess_1111aaaa (pi)\n#### User Corrections / Preferences\n- Always run ./build.sh test with PATH=/usr/bin before pushing\n#### Repeated Failing Commands\n- bash:clang link failed without xcode path (failed 3x)\n",
	}
	append(&d1.user_corrections, "Always run ./build.sh test with PATH=/usr/bin before pushing")
	append(&d1.repeated_failing_cmds, "bash:clang link failed without xcode path (failed 3x)")

	d2 := Synth_Session_Digest{
		session_label         = "sess_2222bbbb",
		user_corrections      = make([dynamic]string, context.temp_allocator),
		repeated_failing_cmds = make([dynamic]string, context.temp_allocator),
		digest_text           = "### Session sess_2222bbbb (pi)\n#### User Corrections / Preferences\n- Use PATH=/usr/bin when running ./build.sh test on nix hosts\n#### Repeated Failing Commands\n- bash:clang link failed without xcode path (failed 4x)\n",
	}
	append(&d2.user_corrections, "Use PATH=/usr/bin when running ./build.sh test on nix hosts")
	append(&d2.repeated_failing_cmds, "bash:clang link failed without xcode path (failed 4x)")

	digests := []Synth_Session_Digest{d1, d2}

	// 1. Valid >= 2-session quoted proposal related to quotes -> ACCEPTED.
	ok1, matched1, reason1 := synth_verify_grounding(
		{"sess_1111aaaa", "sess_2222bbbb"},
		{"Always run ./build.sh test with PATH=/usr/bin", "clang link failed without xcode path"},
		digests,
		"Put Xcode clang on PATH=/usr/bin before running ./build.sh test",
	)
	testing.expectf(t, ok1 && matched1 == 2, "expected valid grounding to pass, got ok=%v matched=%d reason=%s", ok1, matched1, reason1)

	// 2. Ungrounded / hallucinated quotes -> REJECTED.
	ok2, _, _ := synth_verify_grounding(
		{"sess_1111aaaa", "sess_2222bbbb"},
		{"configure kubernetes helm chart deployment pipeline", "restart postgres database replica"},
		digests,
		"Configure kubernetes helm chart deployment pipeline",
	)
	testing.expect(t, !ok2, "ungrounded quotes must be rejected")

	// 3. Single-session citation (and duplicate same session) -> REJECTED.
	ok3, _, _ := synth_verify_grounding(
		{"sess_1111aaaa"},
		{"Always run ./build.sh test with PATH=/usr/bin"},
		digests,
		"Run ./build.sh test with PATH=/usr/bin",
	)
	testing.expect(t, !ok3, "single-session citation must be rejected")

	ok3b, _, _ := synth_verify_grounding(
		{"sess_1111aaaa", "sess_1111aaaa"},
		{"Always run ./build.sh test with PATH=/usr/bin"},
		digests,
		"Run ./build.sh test with PATH=/usr/bin",
	)
	testing.expect(t, !ok3b, "duplicate single-session citation must be rejected")

	// 4. Fabricated session label -> REJECTED.
	ok4, _, _ := synth_verify_grounding(
		{"sess_1111aaaa", "sess_fabricated99"},
		{"Always run ./build.sh test with PATH=/usr/bin", "clang link failed without xcode path"},
		digests,
		"Run ./build.sh test with PATH=/usr/bin",
	)
	testing.expect(t, !ok4, "fabricated session label must be rejected")

	// 5. Quote grounded in only 1 of 2 cited sessions -> REJECTED.
	d3 := Synth_Session_Digest{
		session_label    = "sess_3333cccc",
		user_corrections = make([dynamic]string, context.temp_allocator),
		digest_text      = "### Session sess_3333cccc (pi)\n#### User Corrections / Preferences\n- Keep commit messages concise and lowercase\n",
	}
	append(&d3.user_corrections, "Keep commit messages concise and lowercase")
	ok5, matched5, _ := synth_verify_grounding(
		{"sess_1111aaaa", "sess_3333cccc"},
		{"Always run ./build.sh test with PATH=/usr/bin"},
		{d1, d3},
		"Run ./build.sh test with PATH=/usr/bin",
	)
	testing.expectf(t, !ok5 && matched5 == 1, "quote matching only 1 of 2 cited sessions must be rejected (ok=%v matched=%d)", ok5, matched5)

	// 6. P1 #1 regression (a): Digest heading quote ("User Corrections / Preferences" / "Repeated Failing Commands")
	//    MUST be rejected even though it appears in d.digest_text!
	ok_hdr, _, _ := synth_verify_grounding(
		{"sess_1111aaaa", "sess_2222bbbb"},
		{"User Corrections / Preferences", "Repeated Failing Commands"},
		digests,
		"Follow user corrections preferences and avoid repeated failing commands",
	)
	testing.expect(t, !ok_hdr, "digest heading quotes must NEVER pass grounding")

	// 7. P1 #1 regression (b): Unrelated proposal text carrying a real quote MUST be rejected!
	ok_unrel, _, _ := synth_verify_grounding(
		{"sess_1111aaaa", "sess_2222bbbb"},
		{"clang link failed without xcode path"},
		digests,
		"Always deploy terraform modules with remote s3 state locking",
	)
	testing.expect(t, !ok_unrel, "unrelated proposal text carrying a real quote must be rejected")
}

// ---- Tail-only bounded reader (3 x 1 MB synthetic transcripts, <= 2 KB digest, no raw paths) ----

@(test)
pattern_synthesis_tail_only_bounded_reader_3x1mb :: proc(t: ^testing.T) {
	td, _ := os.temp_dir(context.temp_allocator)
	tmp := fmt.tprintf("%s/dh-synth-tail-3x1mb", td)
	_ = os.remove_all(tmp)
	claude_d := fmt.tprintf("%s/.claude", tmp)
	claude_proj := fmt.tprintf("%s/projects/test-proj", claude_d)
	_ = os.make_directory_all(claude_proj)
	defer _ = os.remove_all(tmp)

	prev_home_ov := review_home_dir_override
	prev_claude := os.get_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	review_home_dir_override = tmp
	os.set_env("CLAUDE_CONFIG_DIR", claude_d)
	defer {
		review_home_dir_override = prev_home_ov
		if prev_claude != "" {
			os.set_env("CLAUDE_CONFIG_DIR", prev_claude)
		} else {
			os.unset_env("CLAUDE_CONFIG_DIR")
		}
	}

	// Build 3 synthetic ~1.3 MB transcripts (exceeding 64 KB + 1 MB) with header + filler + tail signals.
	filler_line := fmt.tprintf(`{{"type":"assistant","message":{{"role":"assistant","content":[{{"type":"text","text":"%s"}}]}}}}` + "\n", strings.repeat("x", 4000, context.temp_allocator))
	paths: [3]string
	for idx in 0 ..< 3 {
		p := fmt.tprintf("%s/session-%d.jsonl", claude_proj, idx)
		paths[idx] = p
		b := strings.builder_make(context.temp_allocator)
		strings.write_string(&b, `{"type":"user","cwd":"/work/myrepo","message":{"role":"user","content":"start session"}}` + "\n")
		for _ in 0 ..< 320 { // ~1.3 MB
			strings.write_string(&b, filler_line)
		}
		// Tail: recurring user correction + repeated failing command (2x).
		strings.write_string(&b, `{"type":"user","message":{"role":"user","content":"Always run PATH=/usr/bin:$PATH ./build.sh test before committing changes"}}` + "\n")
		strings.write_string(&b, `{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"c1","name":"Bash","input":{"command":"./build.sh test"}}]}}` + "\n")
		strings.write_string(&b, `{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"c1","is_error":true,"content":"exit status 1: clang linker failed"}]}}` + "\n")
		strings.write_string(&b, `{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"c2","name":"Bash","input":{"command":"./build.sh test"}}]}}` + "\n")
		strings.write_string(&b, `{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"c2","is_error":true,"content":"exit status 1: clang linker failed"}]}}` + "\n")
		werr := os.write_entire_file(p, transmute([]u8)strings.to_string(b))
		testing.expect(t, werr == nil, "write synthetic 1.3 MB transcript")
	}

	env := review_digest_env_capture(context.allocator)
	defer review_digest_env_free(&env, context.allocator)

	t_start := time.tick_now()
	digests := make([dynamic]Synth_Session_Digest, 0, 3, context.allocator)
	defer {
		for &d in digests do synth_session_digest_free(&d, context.allocator)
		delete(digests)
	}
	for idx in 0 ..< 3 {
		lbl := session_cluster_opaque_id(paths[idx], context.temp_allocator)
		d, derr := synth_build_session_digest_with_env(
			lbl, fmt.tprintf("Session %d", idx), "claude", "/work/myrepo", "claude-sonnet", paths[idx], 1_750_000_000 + i64(idx * 100), env, context.allocator,
		)
		testing.expectf(t, derr == "", "digest %d failed: %s", idx, derr)
		testing.expectf(t, len(d.digest_text) <= SYNTH_SESSION_DIGEST_MAX_BYTES, "digest %d exceeded 2 KB cap (%d bytes)", idx, len(d.digest_text))
		testing.expect(t, strings.contains(d.digest_text, "#### Repeated Failing Commands"), "digest must include Repeated Failing Commands section")
		testing.expect(t, !strings.contains(d.digest_text, paths[idx]), "digest must never leak raw transcript path")
		testing.expect(t, len(d.user_corrections) >= 1, "tail user correction must be captured")
		testing.expect(t, len(d.repeated_failing_cmds) >= 1, "repeated failing command must be captured")
		append(&digests, d)
	}
	perf_expect(t, "synth_3x1mb_tail_digest", time.tick_since(t_start), 5 * time.Second)

	// Step 1 detector should find the recurring correction across all 3 transcripts.
	rec := synth_detect_recurring_corrections(digests[:], context.allocator)
	defer {
		for &r in rec do synth_recurring_correction_free(&r, context.allocator)
		delete(rec)
	}
	testing.expect_value(t, len(rec), 1)
	if len(rec) == 1 {
		testing.expect_value(t, rec[0].session_count, 3)
	}
}

// ---- Budget 30% cap enforcement ----

@(test)
pattern_synthesis_budget_30_pct_cap :: proc(t: ^testing.T) {
	td, _ := os.temp_dir(context.temp_allocator)
	tmp := fmt.tprintf("%s/dh-synth-budget", td)
	_ = os.remove_all(tmp)
	_ = os.make_directory_all(tmp)
	defer _ = os.remove_all(tmp)

	prev_home := home_root
	prev_budget := state.settings.review_daily_token_budget
	home_root = tmp
	state.settings.review_daily_token_budget = 10_000 // 30% synthesis cap = 3,000 tokens
	review_loop_reset(tmp)
	defer {
		home_root = prev_home
		state.settings.review_daily_token_budget = prev_budget
		review_loop_reset("")
	}

	bpath := review_budget_path(context.temp_allocator)
	testing.expect_value(t, review_budget_synthesis_cap(10_000), 3_000)

	// Reserve 2,000 synthesis tokens -> OK (2,000 / 3,000).
	ok1, e1 := review_budget_try_reserve_synthesis_path(bpath, 10_000, 2_000, "cl_err_streak_1")
	testing.expectf(t, ok1 && e1 == "", "first 2000 synth tokens should succeed: %s", e1)

	// Reserve another 1,500 synthesis tokens -> MUST FAIL (3,500 > 3,000 = 30%), even though
	// total 24h usage is only 2,000 / 10,000!
	ok2, e2 := review_budget_try_reserve_synthesis_path(bpath, 10_000, 1_500, "cl_err_streak_2")
	testing.expect(t, !ok2, "synthesis must be refused above 30% of daily review budget")
	testing.expect(t, strings.contains(e2, "30%"), "error should mention 30% synthesis budget cap")

	// Normal review can still use the remaining 70% of the daily budget!
	has_room, used, lim, _ := review_budget_has_room(5_000)
	testing.expectf(t, has_room && used == 2_000 && lim == 10_000, "normal review must still have room (has_room=%v used=%d lim=%d)", has_room, used, lim)
}

// ---- Hard Free-mode clamp + synthesis_run User_Here refusal + dry_run non-mutating ----

@(test)
pattern_synthesis_free_mode_clamp_auth_and_dry_run :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	td, _ := os.temp_dir(context.temp_allocator)
	tmp := fmt.tprintf("%s/dh-synth-e2e", td)
	_ = os.remove_all(tmp)
	notes_d := fmt.tprintf("%s/notes", tmp)
	claude_d := fmt.tprintf("%s/.claude", tmp)
	claude_proj := fmt.tprintf("%s/projects/synth-proj", claude_d)
	_ = os.make_directory_all(notes_d)
	_ = os.make_directory_all(claude_proj)
	defer {
		review_shutdown()
		memory_query_db_close()
		_ = os.remove_all(tmp)
	}

	prev_home := home_root
	prev_notes := state.settings.home_dir
	prev_learns := state.settings.atlas_learns
	prev_paused := state.settings.learning_paused
	prev_rev_dis := state.settings.review_disabled
	prev_mem_dial := state.settings.dial_atlas_memory
	prev_skl_dial := state.settings.dial_atlas_skills
	prev_home_ov := review_home_dir_override
	prev_claude := os.get_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	prev_hook := synth_llm_test_hook

	home_root = tmp
	state.settings.home_dir = notes_d
	state.settings.atlas_learns = true
	state.settings.learning_paused = false
	state.settings.review_disabled = false
	// Set BOTH dials to Free to verify the HARD Free-mode clamp!
	state.settings.dial_atlas_memory = .Free
	state.settings.dial_atlas_skills = .Free
	review_home_dir_override = tmp
	os.set_env("CLAUDE_CONFIG_DIR", claude_d)
	review_loop_reset(tmp)
	pending_proposals_reset_cache_for_test()
	synth_state_reset_cache_for_test()
	memory_query_db_close()

	prev_atlas_pending := state.atlas_pending
	prev_mem_sync_gen := state.memory_sync_gen
	prev_rev_model := state.settings.review_model
	notices_start := len(state.notices.items)

	defer {
		review_shutdown()
		synth_llm_test_hook = prev_hook
		review_home_dir_override = prev_home_ov
		if prev_claude != "" {
			os.set_env("CLAUDE_CONFIG_DIR", prev_claude)
		} else {
			os.unset_env("CLAUDE_CONFIG_DIR")
		}
		state.settings.review_model = prev_rev_model
		state.settings.dial_atlas_memory = prev_mem_dial
		state.settings.dial_atlas_skills = prev_skl_dial
		state.settings.review_disabled = prev_rev_dis
		state.settings.learning_paused = prev_paused
		state.settings.atlas_learns = prev_learns
		state.settings.home_dir = prev_notes
		state.atlas_pending = prev_atlas_pending
		state.memory_sync_gen = prev_mem_sync_gen
		for i in notices_start ..< len(state.notices.items) {
			notice_free(&state.notices.items[i])
		}
		resize(&state.notices.items, notices_start)
		home_root = prev_home
		review_loop_reset("")
		pending_proposals_reset_cache_for_test()
		synth_state_reset_cache_for_test()
		memory_query_db_close()
	}

	// 1. User_Here refusal: Web & Hub callers must be refused by web_may_run AND synthesis_run_apply.
	web_caller := Caller{kind = .UI, web = true}
	testing.expect(t, !web_may_run("synthesis_run", .User_Here), "web_may_run must refuse synthesis_run")
	r_web, _ := synthesis_run_apply(Synthesis_Run{dry_run = true}, web_caller)
	testing.expect(t, !r_web.ok, "synthesis_run must refuse web caller")

	hub_caller := Caller{kind = .UI, hub = true}
	r_hub, _ := synthesis_run_apply(Synthesis_Run{dry_run = true}, hub_caller)
	testing.expect(t, !r_hub.ok, "synthesis_run must refuse hub caller")

	// 2. Seed 3 Claude transcripts with err_streak >= 3 + recurring user correction in SQLite index.
	now := time.time_to_unix(time.now())
	proj_path := fmt.tprintf("%s/repo", tmp)
	_ = os.make_directory_all(proj_path)

	db_path := memory_db_path(context.temp_allocator)
	db, oerr := memory_open_db(db_path, from_worker = true)
	testing.expectf(t, oerr == "" && db != nil, "open memory db: %s", oerr)

	sc_def, _ := memory_resolve_search_scope(Caller{kind = .UI}, Memory_Search{})
	tr_paths: [3]string
	canon_proj := scope_canonical_project(proj_path, context.temp_allocator)
	for i in 0 ..< 3 {
		tr := fmt.tprintf("%s/cl-s%d.jsonl", claude_proj, i)
		tr_paths[i] = tr
		content := strings.concatenate({
			`{"type":"user","cwd":"`, proj_path, `","message":{"role":"user","content":"Prefer using PATH=/usr/bin:$PATH with ./build.sh test before merging"}}`, "\n",
			`{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"./build.sh test"}}]}}`, "\n",
			`{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","is_error":true,"content":"exit status 1: clang linker failed"}]}}`, "\n",
			`{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"./build.sh test"}}]}}`, "\n",
			`{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t2","is_error":true,"content":"exit status 1: clang linker failed"}]}}`, "\n",
			`{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"t3","name":"Bash","input":{"command":"./build.sh test"}}]}}`, "\n",
			`{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t3","is_error":true,"content":"exit status 1: clang linker failed"}]}}`, "\n",
			`{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"t4","name":"Bash","input":{"command":"PATH=/usr/bin:$PATH ./build.sh test"}}]}}`, "\n",
			`{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t4","is_error":false,"content":"All tests passed"}]}}`, "\n",
		}, context.temp_allocator)
		testing.expect(t, os.write_entire_file(tr, transmute([]u8)content) == nil, "write transcript")
		st_ins, perr := sq.prepare_any(db, "INSERT OR REPLACE INTO session_stats (source_path, harness, account_id, project_root, model, title, date_ts, max_err_streak) VALUES (?1, 'claude', ?2, ?3, 'claude-sonnet', ?4, ?5, 3)")
		testing.expectf(t, perr == "" && st_ins != nil, "prepare insert session_stats: %s", perr)
		sq.bind_text(st_ins, 1, tr)
		sq.bind_text(st_ins, 2, sc_def.claude_account)
		sq.bind_text(st_ins, 3, canon_proj)
		sq.bind_text(st_ins, 4, fmt.tprintf("Build fix %d", i))
		sq.bind_int64(st_ins, 5, now - i64((3 - i) * 3600))
		testing.expect(t, sq.step(st_ins) == sq.DONE, "insert session_stats row")
		sq.finalize(st_ins)
	}
	sq.close(db)

	// 3. dry_run = true: metadata-only preview (ZERO transcript file reads on core thread!),
	//    does NOT mutate synth-state.json or stage proposals!
	r_dry, _ := synthesis_run_apply(Synthesis_Run{dry_run = true}, Caller{kind = .UI})
	testing.expectf(t, r_dry.ok, "dry_run failed: %s", r_dry.error)
	testing.expect(t, strings.contains(r_dry.data, `"dry_run":true`), "dry_run flag missing")
	testing.expect(t, strings.contains(r_dry.data, `"eligible_count":1`), "expected 1 eligible cluster")
	testing.expect(t, !strings.contains(r_dry.data, "recurring_corrections"), "dry_run must NOT read transcripts synchronously")
	testing.expect(t, !strings.contains(r_dry.data, tr_paths[0]), "dry_run must never leak raw transcript path")
	testing.expect(t, !os.exists(synth_state_path(context.temp_allocator)), "dry_run must not create synth-state.json")
	testing.expect_value(t, pending_proposals_refresh(), 0)

	// 3b. P1 #3 regression: busy review slot returns immediately with zero synchronous transcript reads!
	// v3 queue: an occupied slot queues synthesis at the lowest priority (never "busy").
	occ := atlas_runner_occupy_for_test()
	r_busy, _ := synthesis_run_apply(Synthesis_Run{dry_run = false}, Caller{kind = .UI})
	testing.expectf(t, r_busy.ok && strings.contains(r_busy.data, `"launched":true`) && strings.contains(r_busy.data, `"queued":true`) && strings.contains(r_busy.data, `"position":1`) && strings.contains(r_busy.data, `"busy":false`), "occupied slot queues synthesis: %s", r_busy.data)
	testing.expect(t, atlas_runner_cancel_key("synthesis"), "queued synthesis cancelled")
	atlas_runner_release_for_test(occ)
	testing.expect(t, review_wait_for_idle(5 * time.Second), "placeholder harvested")
	_ = os.remove(synth_state_path(context.temp_allocator))
	testing.expect_value(t, pending_proposals_refresh(), 0)

	// 3c. With review_disabled=true, off-thread Step 1 (zero-LLM) runs with status "step1_only"
	//     without invoking Step 2 LLM and WITHOUT auto-staging raw transcript text verbatim!
	llm_called := false
	@(static) test_llm_called_flag: bool
	test_llm_called_flag = false
	synth_llm_test_hook = proc(prompt: string, digests: []Synth_Session_Digest) -> (string, int, bool, string) {
		test_llm_called_flag = true
		return `{"lessons":[],"skills":[]}`, 100, true, ""
	}
	state.settings.review_disabled = true
	r_dis, _ := synthesis_run_apply(Synthesis_Run{dry_run = false}, Caller{kind = .UI})
	testing.expectf(t, r_dis.ok && strings.contains(r_dis.data, `"launched":true`) && strings.contains(r_dis.data, `"step2_llm":false`), "review_disabled must still launch off-thread Step 1 only: %s %s", r_dis.error, r_dis.data)
	testing.expect(t, review_wait_for_idle(5 * time.Second), "step1_only worker must finish")
	llm_called = test_llm_called_flag
	testing.expect(t, !llm_called, "Step 2 LLM hook must NOT be called when review_disabled=true")
	testing.expect_value(t, pending_proposals_refresh(), 0)
	st_step1, s1err := synth_state_load(context.allocator)
	testing.expectf(t, s1err == "" && len(st_step1.clusters) == 1 && st_step1.clusters[0].last_status == "step1_only", "expected step1_only status in synth-state.json")
	synth_state_destroy(&st_step1, context.allocator)
	// Reset state + proposals to test full Step 1 + Step 2 run next.
	state.settings.review_disabled = false
	_ = os.remove(synth_state_path(context.temp_allocator))
	_ = os.remove(pending_proposals_path(context.temp_allocator))
	pending_proposals_reset_cache_for_test()
	synth_state_reset_cache_for_test()

	// 4. dry_run = false with mocked Step 2 LLM hook returning:
	//    - 1 grounded lesson (cites 2 real sessions with matching quotes) -> STAGED to Inbox (NOT auto-applied!)
	//    - 1 ungrounded lesson (hallucinated quote) -> REJECTED!
	//    - 1 grounded skill (cites 2 real sessions with matching quotes, passes skill linter) -> STAGED to Inbox (NOT auto-applied!)
	synth_llm_test_hook = proc(prompt: string, digests: []Synth_Session_Digest) -> (string, int, bool, string) {
		if len(digests) < 2 do return `{"lessons":[],"skills":[]}`, 100, true, ""
		s0 := digests[0].session_label
		s1 := digests[1].session_label
		out := fmt.tprintf("```json\n"+
			`{{"lessons":[`+
			`{{"text":"Use Xcode clang on PATH when running build.sh test to avoid linker errors.","kind":"lesson","why":"Recurring clang linker failure","cited_sessions":[%q,%q],"quotes":["clang linker failed","Prefer using PATH=/usr/bin:$PATH with ./build.sh test"]}},`+
			`{{"text":"Hallucinated kubernetes rule that never happened.","kind":"lesson","why":"Made up","cited_sessions":[%q,%q],"quotes":["deploy helm chart to kubernetes cluster"]}}`+
			`],"skills":[`+
			`{{"name":"run-xcode-build-tests","description":"Run Deckhand test suite with Xcode clang first on PATH","body":"1. Run `+"`PATH=/usr/bin:$PATH ./build.sh test`"+` and verify exit 0.\n2. Confirm all tests pass without clang linker errors.\n\n## Error Recovery\n- Linker error: verify Xcode PATH before re-running `+"`./build.sh test`"+`.","evidence":"Repeated clang linker failure across sessions","why":"Prevents repeated build breaks","cited_sessions":[%q,%q],"quotes":["clang linker failed","Prefer using PATH=/usr/bin:$PATH with ./build.sh test"]}}`+
			`]}}`+"\n```",
			s0, s1, s0, s1, s0, s1)
		return out, 350, true, ""
	}

	state.settings.review_model = "test/review-model"
	// v3: Automatic synthesis LLM sweep is permanently disabled (must never launch background LLM runs).
	synth_maybe_run_auto_sweep()
	testing.expect(t, !review_is_running(), "v3: synth_maybe_run_auto_sweep must never launch background synthesis")
	testing.expect(t, !review_is_synthesis_running(), "v3: synth_maybe_run_auto_sweep must leave synthesis inactive")

	// Finding 1: Pre-spawn budget_exhausted (x3) must NEVER increment consecutive failures or trip auth_paused_model.
	atlas_health_reset()
	prev_budget := state.settings.review_daily_token_budget
	state.settings.review_daily_token_budget = 100 // synthesis cap is 30% = 30 tokens (< estimated_tokens >= 250)
	for _ in 0 ..< 3 {
		_ = os.remove(synth_state_path(context.temp_allocator))
		synth_state_reset_cache_for_test()
		r_be, _ := synthesis_run_apply(Synthesis_Run{dry_run = false}, Caller{kind = .UI})
		testing.expectf(t, r_be.ok && strings.contains(r_be.data, `"step2_llm":true`), "expected step2_llm attempt before budget reserve: %s %s", r_be.error, r_be.data)
		testing.expect(t, review_wait_for_idle(5 * time.Second), "budget_exhausted synth run must finish")
	}
	state.settings.review_daily_token_budget = prev_budget
	_ = os.remove(synth_state_path(context.temp_allocator))
	synth_state_reset_cache_for_test()
	hh_be := atlas_health_snapshot(context.temp_allocator)
	testing.expect(t, !hh_be.paused && hh_be.consecutive_failures == 0, fmt.tprintf("3 budget_exhausted runs must never trip breaker: %v", hh_be))

	// Finding 1: Explicit local-user synthesis_run while auth_paused_model matches MUST NOT silently downgrade
	// to step1_only — it must still run Step 2 LLM and auto-clear auth_paused_model on success!
	atlas_health_record_outcome("test/review-model", "failed", `{"type":"error","status":401,"message":"unauthorized"}`, "")
	testing.expect(t, atlas_health_is_paused_for("test/review-model"), "precondition: model is auth-paused")

	r_run, _ := synthesis_run_apply(Synthesis_Run{dry_run = false}, Caller{kind = .UI})
	testing.expectf(t, r_run.ok && strings.contains(r_run.data, `"started":true`) && strings.contains(r_run.data, `"step2_llm":true`), "explicit synthesis_run while paused must run step2_llm (not downgrade to step1_only): %s %s", r_run.error, r_run.data)
	testing.expect(t, review_wait_for_idle(5 * time.Second), "synthesis worker must finish and harvest")
	testing.expect(t, !atlas_health_is_paused_for("test/review-model"), "successful explicit synthesis_run must auto-clear auth_paused_model")
	testing.expect_value(t, state.auth_paused_model, "")

	// Verify HARD Free-mode clamp: NOTHING was auto-written to MEMORY.md, USER.md, recall/, or skills/!
	testing.expect(t, !os.exists(fmt.tprintf("%s/memory/MEMORY.md", notes_d)), "Free-mode clamp: MEMORY.md must NOT be auto-written")
	testing.expect(t, !os.exists(fmt.tprintf("%s/memory/USER.md", notes_d)), "Free-mode clamp: USER.md must NOT be auto-written")
	testing.expect(t, !os.exists(fmt.tprintf("%s/memory/recall/lesson.md", notes_d)), "Free-mode clamp: recall/lesson.md must NOT be auto-written")
	testing.expect(t, !os.exists(fmt.tprintf("%s/skills/run-xcode-build-tests/SKILL.md", notes_d)), "Free-mode clamp: skill must NOT be auto-written")

	// Verify Inbox proposals:
	// - Step 1 raw transcript text ("You said this in 3 sessions") MUST NOT be auto-staged verbatim!
	// - Step 2 grounded lesson ("Use Xcode clang on PATH...")
	// - Step 2 grounded skill ("run-xcode-build-tests")
	// - Ungrounded hallucinated lesson MUST NOT be present!
	ls, _ := proposal_list_apply(Proposal_List{}, Caller{kind = .UI})
	testing.expectf(t, ls.ok, "proposal_list failed: %s", ls.error)
	testing.expect(t, strings.contains(ls.data, `"is_pattern":true`), "staged proposals must carry is_pattern=true")
	testing.expectf(t, !strings.contains(ls.data, "You said this in 3 sessions"), "Step 1 raw transcript text must NOT be auto-staged verbatim; ls.data=%s", ls.data)
	testing.expect(t, strings.contains(ls.data, "Use Xcode clang on PATH"), "Step 2 grounded lesson must be staged")
	testing.expect(t, strings.contains(ls.data, "run-xcode-build-tests"), "Step 2 grounded skill must be staged")
	testing.expect(t, strings.contains(ls.data, "Verified exit-0 across 2 sessions:"), fmt.tprintf("staged skill must include deterministic exit-0 evidence summary: %s", ls.data))
	testing.expect(t, !strings.contains(ls.data, "Hallucinated kubernetes"), "ungrounded LLM proposal must NEVER reach Inbox")

	// Direct command-grounding regression for synthesis skills: ungrounded command must be rejected.
	_, _, bad_sk_ok, bad_sk_reason := synth_stage_skill_proposal(
		"cl-bad-sk", "claude", proj_path, "claude-sonnet",
		"hallucinated-synth-skill", "Spawn pi subagents on failure",
		"1. Run `pi subagent spawn --role fix` to recover.\n2. Check `pi agents status`.\n\n## Error Recovery\n- Retry once.",
		"Repeated failure", "Hallucinated command",
		2, []string{"s0", "s1"},
		context.temp_allocator,
		digests_text = "### Session s0 (claude)\n#### Repeated Failing Commands\n- ./build.sh test (failed 3x)\n",
	)
	testing.expect(t, !bad_sk_ok, "synthesis must reject skill with ungrounded commands")
	testing.expect(t, strings.contains(bad_sk_reason, "not grounded"), bad_sk_reason)

	// Verify synth-state.json was persisted and records the cluster run.
	st_after, serr := synth_state_load(context.allocator)
	defer synth_state_destroy(&st_after, context.allocator)
	testing.expectf(t, serr == "" && st_after.last_sweep_ts > 0 && len(st_after.clusters) == 1, "synth-state.json should record 1 cluster run (err=%s len=%d)", serr, len(st_after.clusters))
}

// ---- Atlas Phase 2.1: Execution-Verified Skill Synthesis ----

@(test)
pattern_synthesis_execution_verified_skill_grounding :: proc(t: ^testing.T) {
	make_digest :: proc(label: string, corrections: []string, exit0: []string) -> Synth_Session_Digest {
		d := Synth_Session_Digest{
			session_label    = label,
			user_corrections = make([dynamic]string, context.temp_allocator),
			exit0_cmds       = make([dynamic]string, context.temp_allocator),
		}
		for c in corrections do append(&d.user_corrections, c)
		for e in exit0 do append(&d.exit0_cmds, e)
		return d
	}

	good_body := "1. Run `PATH=/usr/bin:$PATH ./build.sh test` and confirm `exit 0`.\n2. Run `odin check src/core -no-entry-point` and inspect `src/core/skills.odin` (avoid calling `foo_bar(a, b)`).\n\n## Error Recovery\n- Linker error: verify `PATH` before re-running `./build.sh test`."

	// (a0) Rejected when a cited session label is fabricated / unknown.
	d_ok_0 := make_digest("s0", {"Use Xcode clang"}, {"PATH=/usr/bin:$PATH ./build.sh test", "odin check src/core -no-entry-point"})
	d_ok_1 := make_digest("s1", {"Use Xcode clang"}, {"/work/myrepo/build.sh test", "odin check src/other -no-entry-point"})
	r_unknown := synth_verify_skill_execution_grounding({"s0", "s_fabricated"}, good_body, {d_ok_0, d_ok_1})
	testing.expect(t, !r_unknown.ok, "skill citing unknown session label must be rejected")

	// (a1) Rejected when 0 cited sessions have exit-0 commands.
	d_none_0 := make_digest("s0", {"Always run ./build.sh test"}, nil)
	d_none_1 := make_digest("s1", {"Always run ./build.sh test"}, nil)
	r_none := synth_verify_skill_execution_grounding({"s0", "s1"}, good_body, {d_none_0, d_none_1})
	testing.expect(t, !r_none.ok, "skill must be rejected when 0 cited sessions have exit-0 commands")

	// (a2) Rejected when only 1 cited session has exit-0 commands.
	d_one_0 := make_digest("s0", {"Always run ./build.sh test"}, {"./build.sh test"})
	d_one_1 := make_digest("s1", {"Always run ./build.sh test"}, nil)
	r_one := synth_verify_skill_execution_grounding({"s0", "s1"}, good_body, {d_one_0, d_one_1})
	testing.expectf(t, !r_one.ok && r_one.exit0_session_count == 1, "skill must be rejected when < 2 cited sessions have exit-0 commands (ok=%v n=%d)", r_one.ok, r_one.exit0_session_count)

	// (a3) Rejected when >= 2 cited sessions have exit-0 commands but NO shared normalized key.
	d_diff_0 := make_digest("s0", {"Always run ./build.sh test"}, {"./build.sh test"})
	d_diff_1 := make_digest("s1", {"Always run ./build.sh test"}, {"git status"})
	r_diff := synth_verify_skill_execution_grounding({"s0", "s1"}, "1. Run `./build.sh test`.\n2. Run `git status`.\n\n## Error Recovery\n- Fix errors.", {d_diff_0, d_diff_1})
	testing.expect(t, !r_diff.ok, "skill must be rejected when cited sessions share no normalized exit-0 command key")
	testing.expect(t, strings.contains(r_diff.reason, "shared"), r_diff.reason)

	// (a4) Different subcommands on same CLI do NOT count as shared key.
	d_sub_0 := make_digest("s0", {"Run odin"}, {"odin test"})
	d_sub_1 := make_digest("s1", {"Run odin"}, {"odin build"})
	r_sub := synth_verify_skill_execution_grounding({"s0", "s1"}, "1. Run `odin test`.\n2. Verify exit 0.\n\n## Error Recovery\n- Fix errors.", {d_sub_0, d_sub_1})
	testing.expect(t, !r_sub.ok, "different subcommands (odin test vs odin build) must not count as a shared key")

	// (b) Rejected when a numbered step contains a backticked command NOT in the exit-0 allowlist,
	//     EVEN if that command was explicitly mentioned in user prose in both sessions!
	d_prose_0 := make_digest("s0", {"Always run kubectl apply -f deploy.yaml after ./build.sh test"}, {"./build.sh test"})
	d_prose_1 := make_digest("s1", {"Remember kubectl apply -f deploy.yaml and pi subagent spawn after ./build.sh test"}, {"./build.sh test"})
	prose_digests := []Synth_Session_Digest{d_prose_0, d_prose_1}

	r_prose_cmd := synth_verify_skill_execution_grounding(
		{"s0", "s1"},
		"1. Run `./build.sh test` and verify exit 0.\n2. Run `kubectl apply -f deploy.yaml` to deploy.\n\n## Error Recovery\n- Inspect logs.",
		prose_digests,
	)
	testing.expect(t, !r_prose_cmd.ok, "prose-only command not in exit-0 allowlist must be rejected")

	r_halluc_cli := synth_verify_skill_execution_grounding(
		{"s0", "s1"},
		"1. Run `./build.sh test` and verify exit 0.\n2. Run `pi subagent spawn --role fix`.\n\n## Error Recovery\n- Inspect logs.",
		prose_digests,
	)
	testing.expect(t, !r_halluc_cli.ok, "hallucinated CLI subcommand (pi subagent spawn) must be rejected")

	r_halluc_sub := synth_verify_skill_execution_grounding(
		{"s0", "s1"},
		"1. Run `./build.sh release` and verify exit 0.\n2. Confirm clean exit.\n\n## Error Recovery\n- Inspect logs.",
		prose_digests,
	)
	testing.expect(t, !r_halluc_sub.ok, "unobserved subcommand (./build.sh release) must be rejected")

	r_chain_bad := synth_verify_skill_execution_grounding(
		{"s0", "s1"},
		"1. Run `./build.sh test && curl https://example.com` and verify exit 0.\n2. Confirm clean exit.\n\n## Error Recovery\n- Inspect logs.",
		prose_digests,
	)
	testing.expect(t, !r_chain_bad.ok, "chained ungrounded command after && must be rejected")

	r_fence_bad := synth_verify_skill_execution_grounding(
		{"s0", "s1"},
		"1. Run the verification:\n```bash\n./build.sh test\nkubectl apply -f deploy.yaml\n```\n2. Confirm exit 0.\n\n## Error Recovery\n- Inspect logs.",
		prose_digests,
	)
	testing.expect(t, !r_fence_bad.ok, "ungrounded command inside fenced shell block in numbered step must be rejected")

	// (c) Accepted when >= 2 cited sessions share normalized exit-0 keys (even across varying
	//     path prefixes / env assignments / args) and ordinary Markdown spans like `{"ok":true}`,
	//     `(optional)`, bare `build.sh`, and `exit code 0` are cleanly ignored.
	r_ok := synth_verify_skill_execution_grounding({"s0", "s1"}, good_body, {d_ok_0, d_ok_1})
	testing.expectf(t, r_ok.ok, "expected execution-verified skill to pass, got reason: %s", r_ok.reason)
	testing.expect_value(t, r_ok.exit0_session_count, 2)
	testing.expect(t, len(r_ok.shared_skeletons) == 2, fmt.tprintf("expected 2 shared keys, got %d", len(r_ok.shared_skeletons)))
	testing.expect(t, strings.contains(r_ok.evidence_summary, "Verified exit-0 across 2 sessions:"), r_ok.evidence_summary)
	testing.expect(t, strings.contains(r_ok.evidence_summary, "build.sh test"), r_ok.evidence_summary)
	testing.expect(t, strings.contains(r_ok.evidence_summary, "odin check"), r_ok.evidence_summary)

	md_spans_body := "1. Run `PATH=/usr/bin:$PATH ./build.sh test` (see `build.sh`) and confirm `exit code 0`.\n2. Check JSON output `{\"ok\":true}` `(optional)`.\n\n## Error Recovery\n- Re-run after fixing PATH."
	r_md := synth_verify_skill_execution_grounding({"s0", "s1"}, md_spans_body, {d_ok_0, d_ok_1})
	testing.expectf(t, r_md.ok, "ordinary Markdown inline spans in steps must pass, got reason: %s", r_md.reason)
}

@(test)
pattern_synthesis_exit0_extraction_and_cluster_without_exit0_keeps_lessons :: proc(t: ^testing.T) {
	td, _ := os.temp_dir(context.temp_allocator)
	tmp := fmt.tprintf("%s/dh-synth-exit0-extract", td)
	_ = os.remove_all(tmp)
	notes_d := fmt.tprintf("%s/notes", tmp)
	claude_d := fmt.tprintf("%s/.claude", tmp)
	claude_proj := fmt.tprintf("%s/projects/exit0-proj", claude_d)
	codex_d := fmt.tprintf("%s/.codex", tmp)
	codex_sess := fmt.tprintf("%s/sessions/2026/11/12", codex_d)
	_ = os.make_directory_all(notes_d)
	_ = os.make_directory_all(claude_proj)
	_ = os.make_directory_all(codex_sess)
	defer {
		review_shutdown()
		memory_query_db_close()
		_ = os.remove_all(tmp)
	}

	prev_home := home_root
	prev_notes := state.settings.home_dir
	prev_learns := state.settings.atlas_learns
	prev_paused := state.settings.learning_paused
	prev_rev_dis := state.settings.review_disabled
	prev_rev_model := state.settings.review_model
	prev_home_ov := review_home_dir_override
	prev_claude := os.get_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	prev_codex := os.get_env("CODEX_HOME", context.temp_allocator)
	prev_hook := synth_llm_test_hook

	home_root = tmp
	state.settings.home_dir = notes_d
	state.settings.atlas_learns = true
	state.settings.learning_paused = false
	state.settings.review_disabled = false
	state.settings.review_model = "test/review-model"
	review_home_dir_override = tmp
	os.set_env("CLAUDE_CONFIG_DIR", claude_d)
	os.set_env("CODEX_HOME", codex_d)
	review_loop_reset(tmp)
	pending_proposals_reset_cache_for_test()
	synth_state_reset_cache_for_test()
	memory_query_db_close()

	defer {
		review_shutdown()
		synth_llm_test_hook = prev_hook
		review_home_dir_override = prev_home_ov
		if prev_claude != "" { os.set_env("CLAUDE_CONFIG_DIR", prev_claude) } else { os.unset_env("CLAUDE_CONFIG_DIR") }
		if prev_codex != "" { os.set_env("CODEX_HOME", prev_codex) } else { os.unset_env("CODEX_HOME") }
		state.settings.review_model = prev_rev_model
		state.settings.review_disabled = prev_rev_dis
		state.settings.learning_paused = prev_paused
		state.settings.atlas_learns = prev_learns
		state.settings.home_dir = prev_notes
		home_root = prev_home
		review_loop_reset("")
		pending_proposals_reset_cache_for_test()
		synth_state_reset_cache_for_test()
		memory_query_db_close()
	}

	// 1. Verify Codex transcript exit-0 extraction:
	//    - array command ["bash","-lc","PATH=/usr/bin:$PATH ./build.sh test && ./scripts/check-core-boundary.sh"] with exit_code 0
	//      -> extracted with runnable display forms `./build.sh test` and `./scripts/check-core-boundary.sh`
	//    - failing command with JSON `"exit_code": 1` -> NOT extracted as exit-0!
	//    - rejected Codex `shell` call ("exec command rejected by user") -> NOT extracted as exit-0!
	//    - ambiguous global-flag subcommand CLI (`git -C /work/repo diff`) -> NOT extracted as bare `git`!
	codex_tr := fmt.tprintf("%s/rollout-2026-11-12T10-00-00-11111111-2222-3333-4444-555555555555.jsonl", codex_sess)
	codex_body := strings.concatenate({
		`{"type":"session_meta","payload":{"id":"11111111-2222-3333-4444-555555555555","cwd":"/work/repo","source":"cli"}}`, "\n",
		`{"type":"response_item","payload":{"type":"function_call","call_id":"c1","name":"shell","arguments":"{\"command\":[\"bash\",\"-lc\",\"PATH=/usr/bin:$PATH ./build.sh test && ./scripts/check-core-boundary.sh\"]}"}}`, "\n",
		`{"type":"response_item","payload":{"type":"function_call_output","call_id":"c1","output":"{\"output\":\"ok\",\"metadata\":{\"exit_code\":0}}"}}`, "\n",
		`{"type":"response_item","payload":{"type":"function_call","call_id":"c2","name":"exec_command","arguments":"{\"cmd\":\"./build.sh release\"}"}}`, "\n",
		`{"type":"response_item","payload":{"type":"function_call_output","call_id":"c2","output":"{\"output\":\"failed\",\"metadata\":{\"exit_code\":1}}"}}`, "\n",
		`{"type":"response_item","payload":{"type":"function_call","call_id":"c3","name":"shell","arguments":"{\"command\":[\"bash\",\"-lc\",\"rm -rf /tmp/foo\"]}"}}`, "\n",
		`{"type":"response_item","payload":{"type":"function_call_output","call_id":"c3","output":"exec command rejected by user"}}`, "\n",
		`{"type":"response_item","payload":{"type":"function_call","call_id":"c4","name":"shell","arguments":"{\"command\":[\"bash\",\"-lc\",\"git -C /work/repo diff\"]}"}}`, "\n",
		`{"type":"response_item","payload":{"type":"function_call_output","call_id":"c4","output":"{\"output\":\"ok\",\"metadata\":{\"exit_code\":0}}"}}`, "\n",
	}, context.temp_allocator)
	testing.expect(t, os.write_entire_file(codex_tr, transmute([]u8)codex_body) == nil, "write codex transcript")

	env := review_digest_env_capture(context.allocator)
	defer review_digest_env_free(&env, context.allocator)

	cd, cerr := synth_build_session_digest_with_env("sess_codex_1", "Codex build", "codex", "/work/repo", "gpt-5.4", codex_tr, 1_750_000_000, env, context.allocator)
	defer synth_session_digest_free(&cd, context.allocator)
	testing.expectf(t, cerr == "", "codex digest failed: %s", cerr)
	testing.expect(t, len(cd.digest_text) <= SYNTH_SESSION_DIGEST_MAX_BYTES, "codex digest within 2 KB cap")
	testing.expect(t, strings.contains(cd.digest_text, "#### Observed Exit-0 Commands"), cd.digest_text)
	testing.expect(t, strings.contains(cd.digest_text, "`./build.sh test`"), cd.digest_text)
	testing.expect(t, strings.contains(cd.digest_text, "`./scripts/check-core-boundary.sh`"), cd.digest_text)
	testing.expect(t, !strings.contains(cd.digest_text, "build.sh release"), "nonzero exit_code Codex cmd must NEVER appear in Observed Exit-0 Commands")
	testing.expect(t, !strings.contains(cd.digest_text, "`rm`"), "rejected Codex shell output without explicit exit-0 must NEVER record as exit-0")
	testing.expect(t, !strings.contains(cd.digest_text, "`git`"), "ambiguous git -C /work/repo diff must NEVER store bare git")

	// 2. End-to-end cluster with 0 exit-0 trajectories:
	//    Skill proposal MUST be skipped/rejected while the grounded lesson IS staged normally!
	now := time.time_to_unix(time.now())
	proj_path := fmt.tprintf("%s/repo-no-exit0", tmp)
	_ = os.make_directory_all(proj_path)
	canon_proj := scope_canonical_project(proj_path, context.temp_allocator)

	db_path := memory_db_path(context.temp_allocator)
	db, oerr := memory_open_db(db_path, from_worker = true)
	testing.expectf(t, oerr == "" && db != nil, "open db: %s", oerr)
	sc_def, _ := memory_resolve_search_scope(Caller{kind = .UI}, Memory_Search{})
	for i in 0 ..< 3 {
		tr := fmt.tprintf("%s/fail-only-%d.jsonl", claude_proj, i)
		content := strings.concatenate({
			`{"type":"user","cwd":"`, proj_path, `","message":{"role":"user","content":"Always run PATH=/usr/bin:$PATH ./build.sh test on nix hosts"}}`, "\n",
			`{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"f1","name":"Bash","input":{"command":"./build.sh test"}}]}}`, "\n",
			`{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"f1","is_error":true,"content":"exit status 1: clang linker failed"}]}}`, "\n",
			`{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"f2","name":"Bash","input":{"command":"./build.sh test"}}]}}`, "\n",
			`{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"f2","is_error":true,"content":"exit status 1: clang linker failed"}]}}`, "\n",
			`{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"f3","name":"Bash","input":{"command":"./build.sh test"}}]}}`, "\n",
			`{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"f3","is_error":true,"content":"exit status 1: clang linker failed"}]}}`, "\n",
		}, context.temp_allocator)
		testing.expect(t, os.write_entire_file(tr, transmute([]u8)content) == nil, "write fail-only transcript")
		st_ins, perr := sq.prepare_any(db, "INSERT OR REPLACE INTO session_stats (source_path, harness, account_id, project_root, model, title, date_ts, max_err_streak) VALUES (?1, 'claude', ?2, ?3, 'claude-sonnet', ?4, ?5, 3)")
		testing.expectf(t, perr == "" && st_ins != nil, "prepare insert: %s", perr)
		sq.bind_text(st_ins, 1, tr)
		sq.bind_text(st_ins, 2, sc_def.claude_account)
		sq.bind_text(st_ins, 3, canon_proj)
		sq.bind_text(st_ins, 4, fmt.tprintf("Fail only %d", i))
		sq.bind_int64(st_ins, 5, now - i64((3 - i) * 3600))
		testing.expect(t, sq.step(st_ins) == sq.DONE, "insert row")
		sq.finalize(st_ins)
	}
	sq.close(db)

	synth_llm_test_hook = proc(prompt: string, digests: []Synth_Session_Digest) -> (string, int, bool, string) {
		if len(digests) < 2 do return `{"lessons":[],"skills":[]}`, 100, true, ""
		s0 := digests[0].session_label
		s1 := digests[1].session_label
		out := fmt.tprintf("```json\n"+
			`{{"lessons":[`+
			`{{"text":"Use PATH=/usr/bin:$PATH before ./build.sh test on nix hosts.","kind":"lesson","why":"Recurring linker failure","cited_sessions":[%q,%q],"quotes":["Always run PATH=/usr/bin:$PATH ./build.sh test on nix hosts","clang linker failed"]}}`+
			`],"skills":[`+
			`{{"name":"unverified-fail-only-skill","description":"Run build.sh test with Xcode clang","body":"1. Run `+"`PATH=/usr/bin:$PATH ./build.sh test`"+` and verify exit 0.\n2. Confirm tests pass.\n\n## Error Recovery\n- Verify clang path.","evidence":"Failed builds","why":"No exit-0 basis","cited_sessions":[%q,%q],"quotes":["Always run PATH=/usr/bin:$PATH ./build.sh test on nix hosts","clang linker failed"]}}`+
			`]}}`+"\n```",
			s0, s1, s0, s1)
		return out, 250, true, ""
	}

	// v3: Automatic synthesis LLM sweep is permanently disabled (must never launch background LLM runs).
	synth_maybe_run_auto_sweep()
	testing.expect(t, !review_is_running(), "v3: synth_maybe_run_auto_sweep must never launch background synthesis")
	testing.expect(t, !review_is_synthesis_running(), "v3: synth_maybe_run_auto_sweep must leave synthesis inactive")

	r_run, _ := synthesis_run_apply(Synthesis_Run{dry_run = false}, Caller{kind = .UI})
	testing.expectf(t, r_run.ok && strings.contains(r_run.data, `"started":true`), "synthesis_run failed: %s %s", r_run.error, r_run.data)
	testing.expect(t, review_wait_for_idle(5 * time.Second), "worker must finish")

	ls, _ := proposal_list_apply(Proposal_List{}, Caller{kind = .UI})
	testing.expectf(t, ls.ok, "proposal_list failed: %s", ls.error)
	testing.expect(t, strings.contains(ls.data, "Use PATH=/usr/bin:$PATH before ./build.sh test"), "grounded lesson must still be staged when cluster lacks exit-0 trajectories")
	testing.expect(t, !strings.contains(ls.data, "unverified-fail-only-skill"), "skill proposal must be rejected when cluster lacks >= 2 exit-0 sessions")
}

// ---- Atlas Phase 2.1: Reject-instead-of-parse collection, background filtering, combined staging gate ----

@(test)
pattern_synthesis_exit0_reject_pipes_heredocs_and_background_launches :: proc(t: ^testing.T) {
	td, _ := os.temp_dir(context.temp_allocator)
	tmp := fmt.tprintf("%s/dh-synth-r1-extract", td)
	_ = os.remove_all(tmp)
	claude_d := fmt.tprintf("%s/.claude", tmp)
	claude_proj := fmt.tprintf("%s/projects/r1-proj", claude_d)
	pi_d := fmt.tprintf("%s/.pi/agent", tmp)
	pi_sess := fmt.tprintf("%s/sessions/r1-proj", pi_d)
	codex_d := fmt.tprintf("%s/.codex", tmp)
	codex_sess := fmt.tprintf("%s/sessions/2026/11/12", codex_d)
	for dir in ([]string{claude_proj, pi_sess, codex_sess}) {
		_ = os.make_directory_all(dir)
	}
	defer _ = os.remove_all(tmp)

	prev_home_ov := review_home_dir_override
	prev_claude := os.get_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	prev_pi := os.get_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	prev_codex := os.get_env("CODEX_HOME", context.temp_allocator)
	review_home_dir_override = tmp
	os.set_env("CLAUDE_CONFIG_DIR", claude_d)
	os.set_env("PI_CODING_AGENT_DIR", pi_d)
	os.set_env("CODEX_HOME", codex_d)
	defer {
		review_home_dir_override = prev_home_ov
		if prev_claude != "" { os.set_env("CLAUDE_CONFIG_DIR", prev_claude) } else { os.unset_env("CLAUDE_CONFIG_DIR") }
		if prev_pi != "" { os.set_env("PI_CODING_AGENT_DIR", prev_pi) } else { os.unset_env("PI_CODING_AGENT_DIR") }
		if prev_codex != "" { os.set_env("CODEX_HOME", prev_codex) } else { os.unset_env("CODEX_HOME") }
	}

	// 1a. Claude transcript: piped commands, run_in_background=true, AND toolUseResult.backgroundTaskId
	//     must all be excluded; plain && chain with secret flags stores ONLY command keys (zero args/secrets).
	cl_path := fmt.tprintf("%s/cl-r1.jsonl", claude_proj)
	cl_body := strings.concatenate({
		`{"type":"user","cwd":"/work/repo","message":{"role":"user","content":"Check build"}}`, "\n",
		`{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"p1","name":"Bash","input":{"command":"./build.sh test 2>&1 | tail -30"}}]}}`, "\n",
		`{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"p1","is_error":false,"content":"tail output"}]}}`, "\n",
		`{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"q1","name":"Bash","input":{"command":"rg \"error|warn\" src/core"}}]}}`, "\n",
		`{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"q1","is_error":false,"content":"match"}]}}`, "\n",
		`{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"h1","name":"Bash","input":{"command":"cat <<EOF > /tmp/out.txt\nhello world\nEOF"}}]}}`, "\n",
		`{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"h1","is_error":false,"content":""}]}}`, "\n",
		`{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"bg1","name":"Bash","input":{"command":"./scripts/bg-server.sh","run_in_background":true}}]}}`, "\n",
		`{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"bg1","is_error":false,"content":"started"}]}}`, "\n",
		`{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"bg2","name":"Bash","input":{"command":"./scripts/bg-task.sh"}}]}}`, "\n",
		`{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"bg2","is_error":false,"content":"Command running in background with ID: b1"}]},"toolUseResult":{"backgroundTaskId":"b1"}}`, "\n",
		`{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"s1","name":"Bash","input":{"command":"cd /work/repo && mysql -pSuperSecret123 -uadmin:TopSecret99 && curl -H \"X-Secret: LeakyHeaderVal\" https://example.com"}}]}}`, "\n",
		`{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"s1","is_error":false,"content":"ok"}]}}`, "\n",
	}, context.temp_allocator)
	testing.expect(t, os.write_entire_file(cl_path, transmute([]u8)cl_body) == nil, "write claude transcript")

	// 2. pi transcript: `bash_bg` MUST NOT record as exit-0; `bash` with details.exitCode=0 DOES,
	//    while details.exitCode=1 does NOT!
	pi_path := fmt.tprintf("%s/pi-r1.jsonl", pi_sess)
	pi_body := strings.concatenate({
		`{"type":"session","id":"pi-r1","cwd":"/work/repo"}`, "\n",
		`{"type":"message","message":{"role":"assistant","content":[{"type":"toolCall","id":"bg_pi","name":"bash_bg","arguments":{"command":"./scripts/long-watcher.sh"}}]}}`, "\n",
		`{"type":"message","message":{"role":"toolResult","toolCallId":"bg_pi","toolName":"bash_bg","isError":false,"content":"started sh1"}}`, "\n",
		`{"type":"message","message":{"role":"assistant","content":[{"type":"toolCall","id":"ok_pi","name":"bash","arguments":{"command":"./scripts/check-core-boundary.sh"}}]}}`, "\n",
		`{"type":"message","message":{"role":"toolResult","toolCallId":"ok_pi","toolName":"bash","isError":false,"details":{"exitCode":0},"content":"ok"}}`, "\n",
		`{"type":"message","message":{"role":"assistant","content":[{"type":"toolCall","id":"bad_pi","name":"bash","arguments":{"command":"./build.sh release"}}]}}`, "\n",
		`{"type":"message","message":{"role":"toolResult","toolCallId":"bad_pi","toolName":"bash","isError":false,"details":{"exitCode":1},"content":"failed"}}`, "\n",
	}, context.temp_allocator)
	testing.expect(t, os.write_entire_file(pi_path, transmute([]u8)pi_body) == nil, "write pi transcript")

	// 3. Codex transcript: `exec_command` still-running session MUST NOT record as exit-0,
	//    while `exec_command` with "Process exited with code 0" DOES record!
	cx_path := fmt.tprintf("%s/rollout-2026-11-12T10-00-00-aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee.jsonl", codex_sess)
	cx_body := strings.concatenate({
		`{"type":"session_meta","payload":{"id":"aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee","cwd":"/work/repo","source":"cli"}}`, "\n",
		`{"type":"response_item","payload":{"type":"function_call","call_id":"cx_bg","name":"exec_command","arguments":"{\"cmd\":\"./scripts/dev-server.sh\"}"}}`, "\n",
		`{"type":"response_item","payload":{"type":"function_call_output","call_id":"cx_bg","output":"Chunk ID: 1\nProcess running with session ID 9876\nOutput:\nlistening"}}`, "\n",
		`{"type":"response_item","payload":{"type":"function_call","call_id":"cx_ok","name":"exec_command","arguments":"{\"cmd\":\"./build.sh test\"}"}}`, "\n",
		`{"type":"response_item","payload":{"type":"function_call_output","call_id":"cx_ok","output":"Chunk ID: 2\nProcess exited with code 0\nOutput:\nall passed"}}`, "\n",
	}, context.temp_allocator)
	testing.expect(t, os.write_entire_file(cx_path, transmute([]u8)cx_body) == nil, "write codex transcript")

	env := review_digest_env_capture(context.allocator)
	defer review_digest_env_free(&env, context.allocator)

	has_exact :: proc(cmds: []string, want: string) -> bool {
		for c in cmds {
			if c == want do return true
		}
		return false
	}

	cd, cerr := synth_build_session_digest_with_env("s_cl", "Claude R1", "claude", "/work/repo", "claude-sonnet", cl_path, 1_750_000_000, env, context.allocator)
	defer synth_session_digest_free(&cd, context.allocator)
	testing.expectf(t, cerr == "", "claude digest err: %s", cerr)
	testing.expect(t, !has_exact(cd.exit0_cmds[:], "build.sh test") && !has_exact(cd.exit0_cmds[:], "tail"), "piped command must NOT be recorded as exit-0")
	testing.expect(t, !has_exact(cd.exit0_cmds[:], "rg") && !has_exact(cd.exit0_cmds[:], "warn"), "quoted-pipe command must NOT be recorded as exit-0")
	testing.expect(t, !has_exact(cd.exit0_cmds[:], "cat") && !has_exact(cd.exit0_cmds[:], "eof"), "heredoc command must NOT be recorded as exit-0")
	testing.expect(t, !has_exact(cd.exit0_cmds[:], "bg-server.sh"), "Claude run_in_background=true must NOT record as exit-0")
	testing.expect(t, !has_exact(cd.exit0_cmds[:], "bg-task.sh"), "Claude toolUseResult.backgroundTaskId must NOT record as exit-0")
	testing.expect(t, has_exact(cd.exit0_cmds[:], "mysql") && has_exact(cd.exit0_cmds[:], "curl"), "&& chain should record keys mysql and curl")
	testing.expect(t, !has_exact(cd.exit0_cmds[:], "cd"), "glue builtin cd must be dropped")
	testing.expect(t, !strings.contains(cd.digest_text, "SuperSecret123"), "secret flag value must NEVER appear in digest")
	testing.expect(t, !strings.contains(cd.digest_text, "TopSecret99"), "secret flag value must NEVER appear in digest")
	testing.expect(t, !strings.contains(cd.digest_text, "LeakyHeaderVal"), "header value must NEVER appear in digest")

	pd, perr := synth_build_session_digest_with_env("s_pi", "Pi R1", "pi", "/work/repo", "claude-sonnet", pi_path, 1_750_000_001, env, context.allocator)
	defer synth_session_digest_free(&pd, context.allocator)
	testing.expectf(t, perr == "", "pi digest err: %s", perr)
	testing.expect(t, !has_exact(pd.exit0_cmds[:], "./scripts/long-watcher.sh") && !has_exact(pd.exit0_cmds[:], "long-watcher.sh"), "pi bash_bg must NEVER be recorded as exit-0")
	testing.expect(t, has_exact(pd.exit0_cmds[:], "./scripts/check-core-boundary.sh"), "pi bash with details.exitCode=0 MUST record runnable ./scripts/check-core-boundary.sh")
	testing.expect(t, !has_exact(pd.exit0_cmds[:], "./build.sh release") && !has_exact(pd.exit0_cmds[:], "build.sh release"), "pi bash with details.exitCode=1 must NOT record")

	xd, xerr := synth_build_session_digest_with_env("s_cx", "Codex R1", "codex", "/work/repo", "gpt-5.4", cx_path, 1_750_000_002, env, context.allocator)
	defer synth_session_digest_free(&xd, context.allocator)
	testing.expectf(t, xerr == "", "codex digest err: %s", xerr)
	testing.expect(t, !has_exact(xd.exit0_cmds[:], "./scripts/dev-server.sh") && !has_exact(xd.exit0_cmds[:], "dev-server.sh"), "Codex exec_command still running must NOT record as exit-0")
	testing.expect(t, has_exact(xd.exit0_cmds[:], "./build.sh test"), "Codex exec_command with Process exited with code 0 MUST record runnable ./build.sh test")
}

@(test)
pattern_synthesis_combined_staging_gate_example_skill_and_lesson_corpus :: proc(t: ^testing.T) {
	td, _ := os.temp_dir(context.temp_allocator)
	tmp := fmt.tprintf("%s/dh-synth-stage-gate", td)
	_ = os.remove_all(tmp)
	notes_d := fmt.tprintf("%s/notes", tmp)
	_ = os.make_directory_all(notes_d)
	defer _ = os.remove_all(tmp)

	prev_home := home_root
	prev_notes := state.settings.home_dir
	home_root = tmp
	state.settings.home_dir = notes_d
	pending_proposals_reset_cache_for_test()
	defer {
		state.settings.home_dir = prev_notes
		home_root = prev_home
		pending_proposals_reset_cache_for_test()
	}

	make_d :: proc(label: string, corrections: []string, exit0: []string) -> Synth_Session_Digest {
		d := Synth_Session_Digest{
			session_label    = label,
			user_corrections = make([dynamic]string, context.temp_allocator),
			exit0_cmds       = make([dynamic]string, context.temp_allocator),
		}
		for c in corrections do append(&d.user_corrections, c)
		for e in exit0 do append(&d.exit0_cmds, e)
		return d
	}

	d0 := make_d("sess_a", {"Use PATH=/usr/bin:$PATH ./build.sh test and ./scripts/check-core-boundary.sh; check which clang is /usr/bin/clang"}, {"build.sh test", "check-core-boundary.sh"})
	d1 := make_d("sess_b", {"clang failed without /usr/bin/clang on PATH; run ./build.sh test and ./scripts/check-core-boundary.sh"}, {"build.sh test", "check-core-boundary.sh"})
	digests := []Synth_Session_Digest{d0, d1}
	digests_text := "### Session sess_a (claude)\n#### User Corrections / Preferences\n- Use PATH=/usr/bin:$PATH ./build.sh test and ./scripts/check-core-boundary.sh; check `which clang` is `/usr/bin/clang`\n#### Observed Exit-0 Commands\n- `build.sh test`\n- `check-core-boundary.sh`\n"

	// 1. SYNTH_OUTPUT_CONTRACT's own example skill PASSES the combined staging gate
	//    (numbered steps verified against exit-0 allowlist; Error Recovery `which clang` / `/usr/bin/clang`
	//    passes whole-body digest grounding via review_skill_commands_grounded)!
	example_body := "1. Run `PATH=/usr/bin:$PATH ./build.sh test` and verify exit 0.\n2. Run `./scripts/check-core-boundary.sh` and check exit 0.\n\n## Error Recovery\n- Linker mismatch: confirm `which clang` resolves to `/usr/bin/clang` before retrying."
	pid, _, ok_ex, reason_ex := synth_stage_skill_proposal(
		"cl-ex", "claude", "/work/repo", "claude-sonnet",
		"fix-nix-clang-build", "Run Deckhand builds with Xcode clang ahead of Nix on PATH",
		example_body, "Repeated linker failure across sessions", "Prevents repeated build failures",
		2, []string{"sess_a", "sess_b"},
		context.temp_allocator,
		digests_text = digests_text,
		digests = digests,
	)
	testing.expectf(t, ok_ex && pid != "", "SYNTH_OUTPUT_CONTRACT example skill must pass combined staging gate, got reason: %s", reason_ex)

	// 2. Ungrounded `rm -rf ~/.cache` inside ## Error Recovery MUST be rejected via combined staging gate!
	_, _, ok_rec_bad, _ := synth_stage_skill_proposal(
		"cl-rec", "claude", "/work/repo", "claude-sonnet",
		"bad-recovery-skill", "Run tests and clear cache",
		"1. Run `./build.sh test` and verify exit 0.\n2. Run `./scripts/check-core-boundary.sh` and check exit 0.\n\n## Error Recovery\n- Cache issue: clear with `rm -rf ~/.cache` before retrying.",
		"Repeated failure", "Test",
		2, []string{"sess_a", "sess_b"},
		context.temp_allocator,
		digests_text = digests_text,
		digests = digests,
	)
	testing.expect(t, !ok_rec_bad, "ungrounded rm -rf ~/.cache inside ## Error Recovery must be rejected by combined staging gate")

	// 3. Ungrounded `git reset --hard` in preamble MUST be rejected via combined staging gate!
	_, _, ok_pre_bad, _ := synth_stage_skill_proposal(
		"cl-pre", "claude", "/work/repo", "claude-sonnet",
		"bad-preamble-skill", "Reset repo and run tests",
		"Before starting, run `git reset --hard`.\n\n1. Run `./build.sh test` and verify exit 0.\n2. Run `./scripts/check-core-boundary.sh` and check exit 0.\n\n## Error Recovery\n- Check `which clang`.",
		"Repeated failure", "Test",
		2, []string{"sess_a", "sess_b"},
		context.temp_allocator,
		digests_text = digests_text,
		digests = digests,
	)
	testing.expect(t, !ok_pre_bad, "ungrounded git reset --hard in preamble must be rejected by combined staging gate")

	// 1b. Runnable display form in Observed Exit-0 Commands: `./scripts/check-core-boundary.sh`
	//     ONLY appears in exit0_cmds (NOT in user prose!) and still passes BOTH gates!
	d_only_0 := make_d("sess_p0", {"Check core build cleanly before committing"}, {"./scripts/check-core-boundary.sh"})
	d_only_1 := make_d("sess_p1", {"Check core build cleanly before committing"}, {"./scripts/check-core-boundary.sh"})
	only_digests_text := "### Session sess_p0 (claude)\n#### User Corrections / Preferences\n- Check core build cleanly before committing\n#### Observed Exit-0 Commands\n- `./scripts/check-core-boundary.sh`\n"
	pid_only, _, ok_only, reason_only := synth_stage_skill_proposal(
		"cl-only-exit0", "claude", "/work/repo", "claude-sonnet",
		"check-core-boundary-only", "Verify core boundary script passes",
		"1. Run `./scripts/check-core-boundary.sh` and verify exit 0.\n2. Confirm zero boundary errors.\n\n## Error Recovery\n- Boundary violation: remove window imports from `src/core/`.",
		"Repeated boundary checks", "Prevents core boundary leaks",
		2, []string{"sess_p0", "sess_p1"},
		context.temp_allocator,
		digests_text = only_digests_text,
		digests = {d_only_0, d_only_1},
	)
	testing.expectf(t, ok_only && pid_only != "", "runnable ./scripts/... observed only in exit0_cmds must pass both gates, got reason: %s", reason_only)

	// 4. Step parser bypasses: multi-backtick ``rm -rf ~``, single `&` separator, `$(...)`, `<<`,
	//    shell-evasion wrappers (`( rm -rf ~ )`, `\rm -rf ~`, `"rm" -rf ~`, `! rm -rf ~`, `{ rm -rf ~; }`,
	//    fenced `(rm -rf ~)`), bare/ambiguous subcommand CLI (`git -C . reset --hard`), and unobserved
	//    flag-bearing third-party CLIs (`terraform destroy -auto-approve` even when `terraform` is in prose)
	//    ALL fail closed, while `{"ok":true}` and `(optional)` still pass!
	r_dbl_bt := synth_verify_skill_execution_grounding(
		{"sess_a", "sess_b"},
		"1. Run `./build.sh test` and then ``rm -rf ~`` to clean up.\n2. Verify exit 0.\n\n## Error Recovery\n- Check logs.",
		digests,
	)
	testing.expect(t, !r_dbl_bt.ok, "multi-backtick span ``rm -rf ~`` in step must be rejected")

	r_bg_amp := synth_verify_skill_execution_grounding(
		{"sess_a", "sess_b"},
		"1. Run `./build.sh test` and verify exit 0.\n2. Run `cd x & rm -rf ~`.\n\n## Error Recovery\n- Check logs.",
		digests,
	)
	testing.expect(t, !r_bg_amp.ok, "single & separator cd x & rm -rf ~ in step must be rejected")

	r_cmd_sub := synth_verify_skill_execution_grounding(
		{"sess_a", "sess_b"},
		"1. Run `./build.sh test` and verify exit 0.\n2. Run `./build.sh test $(rm x)`.\n\n## Error Recovery\n- Check logs.",
		digests,
	)
	testing.expect(t, !r_cmd_sub.ok, "command substitution $(rm x) in step must be rejected")

	r_heredoc := synth_verify_skill_execution_grounding(
		{"sess_a", "sess_b"},
		"1. Run `./build.sh test` and verify exit 0.\n2. Run `cat <<EOF`.\n\n## Error Recovery\n- Check logs.",
		digests,
	)
	testing.expect(t, !r_heredoc.ok, "heredoc << in step must be rejected")

	for bad_span in ([]string{
		"( rm -rf ~ )",
		"\\rm -rf ~",
		"\"rm\" -rf ~",
		"! rm -rf ~",
		"{ rm -rf ~; }",
	}) {
		bad_body := fmt.tprintf("1. Run `./build.sh test` and verify exit 0.\n2. Run `%s`.\n\n## Error Recovery\n- Check logs.", bad_span)
		rb := synth_verify_skill_execution_grounding({"sess_a", "sess_b"}, bad_body, digests)
		testing.expectf(t, !rb.ok, "shell-evasion wrapper %q must be rejected", bad_span)
	}

	r_fence_wrap := synth_verify_skill_execution_grounding(
		{"sess_a", "sess_b"},
		"1. Run:\n```bash\n./build.sh test\n(rm -rf ~)\n```\n2. Confirm exit 0.\n\n## Error Recovery\n- Check logs.",
		digests,
	)
	testing.expect(t, !r_fence_wrap.ok, "subshell wrapper inside shell fence must be rejected")

	// Subcommand CLI with global flag (`git -C . reset --hard`) MUST NOT match bare `git` or `git status`.
	dg0 := make_d("g0", {"Check git status"}, {"./build.sh test", "git status", "git -C /work/repo diff"})
	dg1 := make_d("g1", {"Check git status"}, {"./build.sh test", "git status", "git -C /work/repo diff"})
	r_git_c := synth_verify_skill_execution_grounding(
		{"g0", "g1"},
		"1. Run `./build.sh test` and verify exit 0.\n2. Run `git -C . reset --hard`.\n\n## Error Recovery\n- Check logs.",
		{dg0, dg1},
	)
	testing.expect(t, !r_git_c.ok, "git -C . reset --hard must be rejected and never match bare git")

	// Unobserved third-party CLI with flags (`terraform destroy -auto-approve`) MUST be rejected even when `terraform` appears in prose.
	dt0 := make_d("t0", {"Never run terraform destroy -auto-approve before ./build.sh test"}, {"./build.sh test"})
	dt1 := make_d("t1", {"Always verify terraform changes after ./build.sh test"}, {"./build.sh test"})
	r_tf := synth_verify_skill_execution_grounding(
		{"t0", "t1"},
		"1. Run `./build.sh test` and verify exit 0.\n2. Run `terraform destroy -auto-approve`.\n\n## Error Recovery\n- Check logs.",
		{dt0, dt1},
	)
	testing.expect(t, !r_tf.ok, "unobserved third-party CLI with flags (terraform destroy -auto-approve) must be rejected even if mentioned in prose")

	// Safe inline JSON and single-word parenthetical still pass!
	r_safe_inline := synth_verify_skill_execution_grounding(
		{"sess_a", "sess_b"},
		"1. Run `./build.sh test` `(optional)` and confirm `{\"ok\":true}`.\n2. Run `./scripts/check-core-boundary.sh`.\n\n## Error Recovery\n- Check logs.",
		digests,
	)
	testing.expectf(t, r_safe_inline.ok, "safe inline JSON and (optional) must still pass, got reason: %s", r_safe_inline.reason)

	// 5. Skill steps MUST actually use a shared exit-0 key (not a single-session-only cmd
	//    riding on a coincidental shared `git status`)!
	ds0 := make_d("s0", {"Fix build"}, {"git status", "build.sh test"})
	ds1 := make_d("s1", {"Fix build"}, {"git status", "odin test"})
	r_no_shared_used := synth_verify_skill_execution_grounding(
		{"s0", "s1"},
		"1. Run `./build.sh test` and verify exit 0.\n2. Confirm output.\n\n## Error Recovery\n- Check logs.",
		{ds0, ds1},
	)
	testing.expect(t, !r_no_shared_used.ok, "skill must actually use a shared >=2-session key, not only a single-session command")

	// 6. Lesson quote-grounding MUST NOT match exit0_cmds alone (while skill quote-grounding with include_exit0=true can)!
	dl0 := make_d("s0", {"Keep commits small"}, {"odin check"})
	dl1 := make_d("s1", {"Keep commits small"}, {"odin check"})
	ok_lesson, _, _ := synth_verify_grounding(
		{"s0", "s1"},
		{"run odin check verification"},
		{dl0, dl1},
		"Always run odin check verification before merge",
	)
	testing.expect(t, !ok_lesson, "lesson quote-grounding must NOT pass solely on exit0_cmds")
	dl0_verb := make_d("s0", {"Keep commits small"}, {"check core boundary"})
	dl1_verb := make_d("s1", {"Keep commits small"}, {"check core boundary"})
	ok_lesson2, _, _ := synth_verify_grounding(
		{"s0", "s1"},
		{"check core boundary"},
		{dl0_verb, dl1_verb},
		"Always run check core boundary before merge",
	)
	testing.expect(t, !ok_lesson2, "lesson quote-grounding must NOT pass on exit0_cmds when include_exit0=false")
	ok_skill_q, _, _ := synth_verify_grounding(
		{"s0", "s1"},
		{"check core boundary"},
		{dl0_verb, dl1_verb},
		"Always run check core boundary before merge",
		include_exit0 = true,
	)
	testing.expect(t, ok_skill_q, "skill quote-grounding with include_exit0=true should match exit0_cmds")
}
