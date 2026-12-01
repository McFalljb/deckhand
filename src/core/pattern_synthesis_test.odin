package core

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
	elapsed_ms := time.duration_milliseconds(time.tick_since(t_start))
	testing.expectf(t, elapsed_ms < 5000, "3x1MB tail-only digest took too long: %.1f ms", elapsed_ms)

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

	defer {
		review_shutdown()
		synth_llm_test_hook = prev_hook
		review_home_dir_override = prev_home_ov
		if prev_claude != "" {
			os.set_env("CLAUDE_CONFIG_DIR", prev_claude)
		} else {
			os.unset_env("CLAUDE_CONFIG_DIR")
		}
		state.settings.dial_atlas_memory = prev_mem_dial
		state.settings.dial_atlas_skills = prev_skl_dial
		state.settings.review_disabled = prev_rev_dis
		state.settings.learning_paused = prev_paused
		state.settings.atlas_learns = prev_learns
		state.settings.home_dir = prev_notes
		state.atlas_pending = prev_atlas_pending
		state.memory_sync_gen = prev_mem_sync_gen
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
	review_set_active_for_test(true)
	r_busy, _ := synthesis_run_apply(Synthesis_Run{dry_run = false}, Caller{kind = .UI})
	review_set_active_for_test(false)
	testing.expectf(t, r_busy.ok && strings.contains(r_busy.data, `"launched":false`) && strings.contains(r_busy.data, `"reason":"busy"`), "busy slot must return launched=false reason=busy: %s", r_busy.data)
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
	r_run, _ := synthesis_run_apply(Synthesis_Run{dry_run = false}, Caller{kind = .UI})
	testing.expectf(t, r_run.ok && strings.contains(r_run.data, `"started":true`), "synthesis_run failed: %s %s", r_run.error, r_run.data)
	testing.expect(t, review_wait_for_idle(5 * time.Second), "synthesis worker must finish and harvest")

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
