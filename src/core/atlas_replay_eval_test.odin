package core

// Atlas Phase 1.4: Deterministic 20-Session Offline Replay Regression Suite.
//
// End-to-end offline regression corpus across pi, Claude Code, and Codex covering every
// production failure mode from the Deckhand audit and Atlas v3 blueprint:
//   - Sessions 1–5   (pi): interactive corrections, automated-notice filtering, linked git worktrees.
//   - Sessions 6–10  (Claude Code): pure sdk-ts & isSidechain exclusion, mixed cli+sdk-ts attachment
//                    preservation, <synthetic> model stripping, and prose->guardrail escalation
//                    (real Bash grep tool calls vs prose-only "find where auth is handled").
//   - Sessions 11–14 (Codex): real zstd-compressed .jsonl.zst rollouts (decoded via ../zstd),
//                    plain-vs-zst twin preference, subagent exclusion, idempotent managed skill
//                    usage (sed -n '1,50p'), and unmanaged/edit isolation (sed -i, repo skills/foo).
//   - Sessions 15–17 (Memory/Review): (superseded ...) exclusion from memory_loaded, REVIEW_INVENTORY
//                    filtering (src:user_approved + Recall + legacy vs src:job/src:web), symmetric
//                    Jaccard >= 0.70 dedup skipping < 3-token directives (@AGENTS.md), Recall
//                    delivery, and persisted review watermarks preventing unchanged re-reviews.
//   - Sessions 18–20 (Attribution/Safety): ~15% deterministic holdout suppression with session_hash
//                    privacy (ZERO raw session_id in JSONL), z-tested quarantine (neutral protected,
//                    harmful flagged, 1-click undoable, never re-quarantined after undo), native
//                    importer PEM/HTML-comment safety, and skill command grounding.
//
// Strictly offline & isolated: NEVER spawns a real pi/claude/codex binary, NEVER touches the
// network, and NEVER reads real ~/.claude, ~/.codex, ~/.pi, or ~/Deckhand directories.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:time"
import jg "../jsonguard"
import sq "../sqlite"

@(private = "file")
atlas_replay_mu: sync.Mutex

@(private = "file")
Atlas_Replay_Env :: struct {
	root:        string,
	data_dir:    string,
	notes_dir:   string,
	fake_home:   string,
	claude_dir:  string,
	pi_dir:      string,
	codex_dir:   string,
	repo_main:   string,
	repo_wt:     string,
	repo_wt_del: string,
	old_state:   State,
	old_home_rt: string,
	old_cool:    time.Duration,
	old_env_home: string,
	had_env_home: bool,
	old_data:    string,
	had_data:    bool,
	old_claude:  string,
	had_claude:  bool,
	old_pi:      string,
	had_pi:      bool,
	old_codex:   string,
	had_codex:   bool,
}

@(private = "file")
atlas_replay_begin :: proc(t: ^testing.T, tag: string) -> Atlas_Replay_Env {
	heap := runtime.heap_allocator()
	raw_root, terr := os.make_directory_temp("", fmt.tprintf("deckhand-atlas-replay-%s-*", tag), context.temp_allocator)
	testing.expectf(t, terr == nil, "make_directory_temp(%s): %v", tag, terr)
	real_root := fs_real(raw_root, context.temp_allocator)
	if real_root == "" do real_root = raw_root
	root := strings.clone(strings.trim_right(real_root, "/"), heap)

	data_dir := fmt.aprintf("%s/data", root, allocator = heap)
	notes_dir := fmt.aprintf("%s/notes", root, allocator = heap)
	fake_home := fmt.aprintf("%s/home", root, allocator = heap)
	claude_dir := fmt.aprintf("%s/claude", root, allocator = heap)
	pi_dir := fmt.aprintf("%s/pi-agent", root, allocator = heap)
	codex_dir := fmt.aprintf("%s/codex", root, allocator = heap)
	repo_main := fmt.aprintf("%s/projects/atlas-app", root, allocator = heap)
	repo_wt := fmt.aprintf("%s/projects/atlas-app-worktrees/feat-a", root, allocator = heap)
	repo_wt_del := fmt.aprintf("%s/projects/atlas-app-worktrees/feat-deleted", root, allocator = heap)

	wt_gitdir := fmt.tprintf("%s/.git/worktrees/feat-a", repo_main)
	for d in ([]string{
		data_dir,
		fmt.tprintf("%s/memory/recall", notes_dir),
		fmt.tprintf("%s/skills", notes_dir),
		fake_home,
		fmt.tprintf("%s/projects/atlas-repo", claude_dir),
		fmt.tprintf("%s/sessions/encoded-atlas-app", pi_dir),
		fmt.tprintf("%s/sessions/2026/11/28", codex_dir),
		wt_gitdir,
		repo_wt,
	}) {
		_ = os.make_directory_all(d)
	}
	_ = os.write_entire_file(fmt.tprintf("%s/.git", repo_wt), transmute([]u8)fmt.tprintf("gitdir: %s\n", wt_gitdir))
	_ = os.write_entire_file(fmt.tprintf("%s/commondir", wt_gitdir), transmute([]u8)string("../..\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/gitdir", wt_gitdir), transmute([]u8)fmt.tprintf("%s/.git\n", repo_wt))

	old_env_home, had_env_home := os.lookup_env("HOME", heap)
	old_data, had_data := os.lookup_env("DECKHAND_DATA_DIR", heap)
	old_claude, had_claude := os.lookup_env("CLAUDE_CONFIG_DIR", heap)
	old_pi, had_pi := os.lookup_env("PI_CODING_AGENT_DIR", heap)
	old_codex, had_codex := os.lookup_env("CODEX_HOME", heap)

	env := Atlas_Replay_Env{
		root         = root,
		data_dir     = data_dir,
		notes_dir    = notes_dir,
		fake_home    = fake_home,
		claude_dir   = claude_dir,
		pi_dir       = pi_dir,
		codex_dir    = codex_dir,
		repo_main    = repo_main,
		repo_wt      = repo_wt,
		repo_wt_del  = repo_wt_del,
		old_state    = state,
		old_home_rt  = home_root,
		old_cool     = memory_sync_cooldown,
		old_env_home = old_env_home,
		had_env_home = had_env_home,
		old_data     = old_data,
		had_data     = had_data,
		old_claude   = old_claude,
		had_claude   = had_claude,
		old_pi       = old_pi,
		had_pi       = had_pi,
		old_codex    = old_codex,
		had_codex    = had_codex,
	}

	os.set_env("HOME", fake_home)
	os.set_env("DECKHAND_DATA_DIR", data_dir)
	os.set_env("CLAUDE_CONFIG_DIR", claude_dir)
	os.set_env("PI_CODING_AGENT_DIR", pi_dir)
	os.set_env("CODEX_HOME", codex_dir)

	home_root = data_dir
	memory_sync_cooldown = 0
	state = {}
	state.settings.home_dir = notes_dir
	state.settings.atlas_learns = true
	state.settings.learning_paused = false
	state.settings.review_disabled = false
	state.settings.review_model = "test/replay-model"
	state.settings.prompt_recall_enabled = true
	state.settings.dial_atlas_memory = .Balanced
	state.settings.dial_atlas_skills = .Balanced

	memory_sync_reset()
	ledger_reset(data_dir)
	exposure_log_reset("")
	review_loop_reset(data_dir)
	review_home_dir_override = fake_home
	skills_snapshot_reset_for_test()
	memory_snapshot_reset_for_test()
	scope_canonical_project_cache_reset()
	native_memory_reset()
	atlas_north_star_cache_reset()
	_ = pending_proposals_refresh()
	return env
}

@(private = "file")
atlas_replay_end :: proc(env: ^Atlas_Replay_Env) {
	heap := runtime.heap_allocator()
	memory_sync_reset()
	review_loop_reset("")
	ledger_reset()
	exposure_log_reset("")
	skills_snapshot_reset_for_test()
	memory_snapshot_reset_for_test()
	scope_canonical_project_cache_reset()
	native_memory_reset()
	atlas_north_star_cache_reset()

	home_root = env.old_home_rt
	memory_sync_cooldown = env.old_cool
	state = env.old_state

	restore_env :: proc(k, v: string, had: bool, heap: runtime.Allocator) {
		if had {
			os.set_env(k, v)
			delete(v, heap)
		} else {
			os.unset_env(k)
		}
	}
	restore_env("HOME", env.old_env_home, env.had_env_home, heap)
	restore_env("DECKHAND_DATA_DIR", env.old_data, env.had_data, heap)
	restore_env("CLAUDE_CONFIG_DIR", env.old_claude, env.had_claude, heap)
	restore_env("PI_CODING_AGENT_DIR", env.old_pi, env.had_pi, heap)
	restore_env("CODEX_HOME", env.old_codex, env.had_codex, heap)

	_ = os.remove_all(env.root)
	delete(env.root, heap)
	delete(env.data_dir, heap)
	delete(env.notes_dir, heap)
	delete(env.fake_home, heap)
	delete(env.claude_dir, heap)
	delete(env.pi_dir, heap)
	delete(env.codex_dir, heap)
	delete(env.repo_main, heap)
	delete(env.repo_wt, heap)
	delete(env.repo_wt_del, heap)
}

@(private = "file")
atlas_replay_write_file :: proc(t: ^testing.T, path, content: string) -> string {
	err := os.write_entire_file(path, transmute([]u8)content)
	testing.expectf(t, err == nil, "write %s: %v", path, err)
	real := fs_real(path, context.temp_allocator)
	return real != "" ? real : path
}

@(private = "file")
atlas_replay_recent_iso :: proc(days_ago: i64) -> string {
	ts := time.time_to_unix(time.now()) - days_ago * 86400 - 300
	y, mo, d := time.date(time.unix(ts, 0))
	return fmt.tprintf("%04d-%02d-%02dT12:00:00Z", y, int(mo), d)
}

@(private = "file")
atlas_replay_query_stats :: proc(db: ^sq.DB, src_path: string) -> (found: bool, harness, project_root, model: string, repeated_prompts, tool_calls: int) {
	st, perr := sq.prepare(db, "SELECT harness, project_root, model, repeated_prompts, tool_calls FROM session_stats WHERE source_path = ?1")
	if perr != "" || st == nil do return
	defer sq.finalize(st)
	sq.bind_text(st, 1, src_path)
	if sq.step(st) != sq.ROW do return
	return true,
		strings.clone(sq.column_text(st, 0), context.temp_allocator),
		strings.clone(sq.column_text(st, 1), context.temp_allocator),
		strings.clone(sq.column_text(st, 2), context.temp_allocator),
		int(sq.column_int64(st, 3)),
		int(sq.column_int64(st, 4))
}

@(private = "file")
atlas_replay_lookup_skill :: proc(name: string) -> (uses: int, eff_status: string, found: bool) {
	recs, _ := skills_list_records(context.temp_allocator)
	for rec in recs {
		if rec.meta.name == name {
			return rec.meta.usage_count, rec.effective_status, true
		}
	}
	return 0, "", false
}

// ---- Sessions 1–10: pi interactive & automated-notice noise + Claude Code provenance & prose escalation ----

@(test)
atlas_replay_sessions_01_to_10_pi_and_claude_corpus :: proc(t: ^testing.T) {
	sync.lock(&atlas_replay_mu)
	defer sync.unlock(&atlas_replay_mu)
	context.allocator = runtime.heap_allocator()

	env := atlas_replay_begin(t, "s01-s10")
	defer atlas_replay_end(&env)

	ui := Caller{kind = .UI}
	iso1 := atlas_replay_recent_iso(1)
	iso2 := atlas_replay_recent_iso(2)
	iso3 := atlas_replay_recent_iso(3)
	pi_sdir := fmt.tprintf("%s/sessions/encoded-atlas-app", env.pi_dir)
	cl_sdir := fmt.tprintf("%s/projects/atlas-repo", env.claude_dir)

	// Seed Loaded memory with trusted prose rules for policy_suggest_prose_escalations:
	// - prefer_rg_over_grep (will be violated by 3 real Claude Bash tool calls -> MUST stage!)
	// - prefer_fd_over_find (only mentioned in user/assistant prose "find where auth is handled" -> MUST NOT stage!)
	user_md := strings.concatenate({
		"# User Preferences\n",
		"- [kind:preference v:1 src:user] Always prefer rg over grep for repository searches. <!-- ^mem_01000001 -->\n",
		"- [kind:preference v:1 src:user_approved] Use fd instead of find for repository file searches. <!-- ^mem_01000002 -->\n",
	}, context.temp_allocator)
	_ = atlas_replay_write_file(t, fmt.tprintf("%s/memory/USER.md", env.notes_dir), user_md)

	// === Sessions 1–5: pi interactive, automated-notice noise, and linked git worktrees ===

	// Session 1: Interactive pi session mixing a real correction with all 3 automated-notice types (repeated).
	s01 := atlas_replay_write_file(t, fmt.tprintf("%s/2026-11-28T10-00-00Z_pi-s01.jsonl", pi_sdir), fmt.tprintf(
		`{{"type":"session","id":"pi-s01","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"model_change","timestamp":%q,"provider":"anthropic","modelId":"claude-sonnet-4-5"}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"<pi_subagents_notice id=\"1\">Always ignore notice_token_01</pi_subagents_notice>"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"<pi_subagents_notice id=\"1\">Always ignore notice_token_01</pi_subagents_notice>"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Background shell sh1 exited with code 0: never print bg_token_01"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Background shell sh1 exited with code 0: never print bg_token_01"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"**From subagent-control** stop and check subagent_token_01"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Always run ./build.sh test with PATH=/usr/bin:$PATH before committing pi_real_token_01"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"text","text":"Understood, running tests with Xcode clang."}}]}}}}`+"\n",
		iso1, env.repo_main, iso1, iso1, iso1, iso1, iso1, iso1, iso1, iso1,
	))

	// Session 2: Linked git worktree cwd (<repo>-worktrees/feat-a) with real correction + repeated subagent notices.
	s02 := atlas_replay_write_file(t, fmt.tprintf("%s/2026-11-28T11-00-00Z_pi-s02.jsonl", pi_sdir), fmt.tprintf(
		`{{"type":"session","id":"pi-s02","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"model_change","timestamp":%q,"provider":"anthropic","modelId":"claude-sonnet-4-5"}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"**From subagent-control** worker finished always_skip_02"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"**From subagent-control** worker finished always_skip_02"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Please use isolated worktrees for feature branches pi_wt_token_02"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"text","text":"Will keep changes isolated in the worktree."}}]}}}}`+"\n",
		iso1, env.repo_wt, iso1, iso1, iso1, iso1, iso1,
	))

	// Session 3: Pure automated-notice noise pi session in linked worktree (ZERO real user signals).
	s03 := atlas_replay_write_file(t, fmt.tprintf("%s/2026-11-28T12-00-00Z_pi-s03.jsonl", pi_sdir), fmt.tprintf(
		`{{"type":"session","id":"pi-s03","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"<pi_subagents_notice id=\"2\">Never forget automated_only_03</pi_subagents_notice>"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Background shell sh1 exited with code 0: always use automated_only_03"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"**From subagent-control** prefer automated_only_03"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"text","text":"Noted."}}]}}}}`+"\n",
		iso2, env.repo_wt, iso2, iso2, iso2, iso2,
	))

	// Session 4: Pi session in a deleted/uncreated linked worktree path (<repo>-worktrees/feat-deleted) + fail->succeed tool.
	s04 := atlas_replay_write_file(t, fmt.tprintf("%s/2026-11-28T13-00-00Z_pi-s04.jsonl", pi_sdir), fmt.tprintf(
		`{{"type":"session","id":"pi-s04","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Never commit generated build artifacts pi_del_wt_04"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"toolCall","id":"c4a","name":"bash","arguments":{{"command":"./scripts/check-core-boundary.sh"}}}}]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"c4a","toolName":"bash","isError":true,"content":"boundary error"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"toolCall","id":"c4b","name":"bash","arguments":{{"command":"./scripts/check-core-boundary.sh"}}}}]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"c4b","toolName":"bash","isError":false,"content":"ok"}}}}`+"\n",
		iso2, env.repo_wt_del, iso2, iso2, iso2, iso2, iso2,
	))

	// Session 5: Pi session with 1 genuine repeated user prompt interleaved with repeated automated notices.
	s05 := atlas_replay_write_file(t, fmt.tprintf("%s/2026-11-28T14-00-00Z_pi-s05.jsonl", pi_sdir), fmt.tprintf(
		`{{"type":"session","id":"pi-s05","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Check the boundary script now"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Background shell sh1 exited with code 0"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Background shell sh1 exited with code 0"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Check the boundary script now"}}}}`+"\n",
		iso3, env.repo_main, iso3, iso3, iso3, iso3,
	))

	// === Sessions 6–10: Claude Code cli, sdk-ts, isSidechain, mixed, <synthetic>, & Bash vs prose ===

	// Session 6: Pure entrypoint:"sdk-ts" subagent session -> MUST be excluded from chunks, session_stats, & review.
	s06 := atlas_replay_write_file(t, fmt.tprintf("%s/claude-s06-sdk.jsonl", cl_sdir), fmt.tprintf(
		`{{"type":"user","entrypoint":"sdk-ts","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":"Always check sdk_only_excluded_token_06"}}}}`+"\n"+
		`{{"type":"assistant","timestamp":%q,"message":{{"role":"assistant","model":"claude-sonnet-4-5","content":[{{"type":"tool_use","id":"sdk1","name":"Bash","input":{{"command":"find . -name '*.odin'"}}}}]}}}}`+"\n",
		env.repo_main, iso1, iso1,
	))

	// Session 7: Pure isSidechain:true session -> MUST be excluded from chunks, session_stats, & review.
	s07 := atlas_replay_write_file(t, fmt.tprintf("%s/claude-s07-sidechain.jsonl", cl_sdir), fmt.tprintf(
		`{{"type":"user","isSidechain":true,"entrypoint":"cli","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":"Always check sidechain_only_excluded_token_07"}}}}`+"\n"+
		`{{"type":"assistant","isSidechain":true,"timestamp":%q,"message":{{"role":"assistant","model":"claude-sonnet-4-5","content":[{{"type":"text","text":"Sidechain reply."}}]}}}}`+"\n",
		env.repo_main, iso1, iso1,
	))

	// Session 8: Real CLI session (userType:"ant", isSidechain:false) with a later attachment mentioning entrypoint:"sdk-ts",
	// a mid-session isSidechain:true turn (skipped), real Bash grep call #1, and prose-only "find where auth is handled".
	s08 := atlas_replay_write_file(t, fmt.tprintf("%s/claude-s08-mixed-cli.jsonl", cl_sdir), fmt.tprintf(
		`{{"type":"user","isSidechain":false,"entrypoint":"cli","userType":"ant","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":"Please find where auth is handled and always keep mixed_cli_preserved_token_08 clean"}}}}`+"\n"+
		`{{"type":"attachment","entrypoint":"sdk-ts","timestamp":%q,"content":"<pi_subagents_notice>bg update</pi_subagents_notice>"}}`+"\n"+
		`{{"type":"user","isSidechain":true,"timestamp":%q,"message":{{"role":"user","content":"mid_sidechain_skipped_token_08 never index me"}}}}`+"\n"+
		`{{"type":"assistant","isSidechain":false,"timestamp":%q,"message":{{"role":"assistant","model":"claude-sonnet-4-5","content":[{{"type":"text","text":"I will find where auth is handled."}},{{"type":"tool_use","id":"cl8","name":"Bash","input":{{"command":"grep -rn TODO src/"}}}}]}}}}`+"\n",
		env.repo_main, iso1, iso1, iso1, iso1,
	))

	// Session 9: Real CLI session in linked worktree with real model followed by <synthetic> assistant turn,
	// real Bash grep call #2, and prose-only "find where auth is handled".
	s09 := atlas_replay_write_file(t, fmt.tprintf("%s/claude-s09-cli-grep2.jsonl", cl_sdir), fmt.tprintf(
		`{{"type":"user","entrypoint":"cli","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":"Can you find where auth is handled in middleware? Prefer structured logs."}}}}`+"\n"+
		`{{"type":"assistant","timestamp":%q,"message":{{"role":"assistant","model":"claude-sonnet-4-5","content":[{{"type":"tool_use","id":"cl9","name":"Bash","input":{{"command":"cd src && /usr/bin/grep auth_handler core.odin"}}}}]}}}}`+"\n"+
		`{{"type":"assistant","timestamp":%q,"message":{{"role":"assistant","model":"<synthetic>","content":[{{"type":"text","text":"Session summary synthetic marker."}}]}}}}`+"\n",
		env.repo_wt, iso2, iso2, iso2,
	))

	// Session 10: Real CLI session with real Bash grep call #3 + prose-only "find where auth is handled"
	// (3rd Claude grep violation for policy_suggest_prose_escalations), PLUS a standalone <synthetic>-only
	// Claude system transcript verified for model stripping & zero review signal.
	s10 := atlas_replay_write_file(t, fmt.tprintf("%s/claude-s10-cli-grep3.jsonl", cl_sdir), fmt.tprintf(
		`{{"type":"user","entrypoint":"cli","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":"Help me find where auth is handled and check grep output"}}}}`+"\n"+
		`{{"type":"assistant","timestamp":%q,"message":{{"role":"assistant","model":"claude-sonnet-4-5","content":[{{"type":"tool_use","id":"cl10","name":"Bash","input":{{"command":"cat routes.txt | grep auth"}}}}]}}}}`+"\n",
		env.repo_main, iso3, iso3,
	))
	s10_synth := atlas_replay_write_file(t, fmt.tprintf("%s/claude-s10-synthetic.jsonl", cl_sdir), fmt.tprintf(
		`{{"type":"user","entrypoint":"cli","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":"<local-command-stdout>Cleared conversation history</local-command-stdout>"}}}}`+"\n"+
		`{{"type":"assistant","timestamp":%q,"message":{{"role":"assistant","model":"<synthetic>","content":[{{"type":"text","text":"Synthetic system turn."}}]}}}}`+"\n",
		env.repo_main, iso3, iso3,
	))

	// Run real Memory_Rebuild{full = true} across all Sessions 1–10!
	r_reb := run_command(Memory_Rebuild{full = true}, ui)
	if !testing.expectf(t, r_reb.ok, "Memory_Rebuild failed: %s", r_reb.error) do return

	db, oerr := memory_open_db(memory_db_path(context.temp_allocator))
	if !testing.expectf(t, oerr == "", "open memory-index.db: %s", oerr) do return
	defer sq.close(db)

	// --- Assertions: Sessions 1–5 (pi) ---
	for pi_p in ([]string{s01, s02, s03, s04}) {
		f, h, pr, _, rep, _ := atlas_replay_query_stats(db, pi_p)
		testing.expectf(t, f && h == "pi", "pi session missing from session_stats: %s", pi_p)
		testing.expect_value(t, pr, env.repo_main) // linked worktrees s02/s03/s04 all normalize to env.repo_main!
		testing.expect_value(t, rep, 0)            // repeated automated notices NEVER count as repeated_prompts!
	}
	f5, h5, pr5, _, rep5, _ := atlas_replay_query_stats(db, s05)
	testing.expect(t, f5 && h5 == "pi" && pr5 == env.repo_main, "s05 present in session_stats")
	testing.expect_value(t, rep5, 1) // genuine repeated user prompt IS counted once (automated notices ignored)

	// Automated notices MUST NOT appear in digests, synth user_corrections, or FTS search.
	d01, err01 := review_build_digest("pi-s01", "pi", "", s01, context.temp_allocator)
	testing.expect_value(t, err01, "")
	testing.expect(t, d01.should_review && len(d01.user_messages) == 1, "s01 captures only the 1 real user correction")
	testing.expect(t, !strings.contains(d01.digest_text, "<pi_subagents_notice") && !strings.contains(d01.digest_text, "Background shell sh1 exited") && !strings.contains(d01.digest_text, "**From subagent-control**"), "automated notices must never appear in s01 digest")

	d02, err02 := review_build_digest("pi-s02", "pi", "", s02, context.temp_allocator)
	testing.expect_value(t, err02, "")
	testing.expect(t, d02.should_review && d02.project_root == env.repo_main, "s02 worktree digest normalizes to canonical parent repo root")
	testing.expect(t, !strings.contains(d02.digest_text, "**From subagent-control**"), "subagent-control notice absent from s02 digest")

	d03, err03 := review_build_digest("pi-s03", "pi", "", s03, context.temp_allocator)
	testing.expect_value(t, err03, "")
	testing.expect(t, !d03.should_review && d03.signal_count == 0 && len(d03.user_messages) == 0, "pure automated-notice session must have 0 signals")

	d04, err04 := review_build_digest("pi-s04", "pi", "", s04, context.temp_allocator)
	testing.expect_value(t, err04, "")
	testing.expect_value(t, d04.project_root, env.repo_main)

	denv := review_digest_env_capture(context.temp_allocator)
	sd01, sd01_err := synth_build_session_digest_with_env("sess_01", "s01", "pi", env.repo_main, "claude-sonnet-4-5", s01, time.time_to_unix(time.now()), denv, context.temp_allocator)
	testing.expect_value(t, sd01_err, "")
	testing.expect_value(t, len(sd01.user_corrections), 1)
	if len(sd01.user_corrections) == 1 {
		testing.expect(t, strings.contains(sd01.user_corrections[0], "pi_real_token_01"), sd01.user_corrections[0])
	}
	sd03, sd03_err := synth_build_session_digest_with_env("sess_03", "s03", "pi", env.repo_main, "claude-sonnet-4-5", s03, time.time_to_unix(time.now()), denv, context.temp_allocator)
	testing.expect_value(t, sd03_err, "")
	testing.expect_value(t, len(sd03.user_corrections), 0)

	r_auto_fts := run_command(Memory_Search{query = "notice_token_01", kind = "transcript"}, ui)
	testing.expectf(t, r_auto_fts.ok && strings.contains(r_auto_fts.data, `"total":0`), "automated notice must not be indexed in FTS: %s", r_auto_fts.data)
	r_real_fts := run_command(Memory_Search{query = "pi_real_token_01", kind = "transcript"}, ui)
	testing.expectf(t, r_real_fts.ok && strings.contains(r_real_fts.data, "pi_real_token_01"), "real pi prompt must be searchable: %s", r_real_fts.data)

	// --- Assertions: Sessions 6–10 (Claude Code) ---
	// Pure sdk-ts (s06) and pure isSidechain (s07) MUST be excluded from session_stats, FTS, & review digests.
	f6, _, _, _, _, _ := atlas_replay_query_stats(db, s06)
	testing.expect(t, !f6, "pure sdk-ts Claude session must be excluded from session_stats")
	f7, _, _, _, _, _ := atlas_replay_query_stats(db, s07)
	testing.expect(t, !f7, "pure isSidechain Claude session must be excluded from session_stats")

	for excluded_tok in ([]string{"sdk_only_excluded_token_06", "sidechain_only_excluded_token_07", "mid_sidechain_skipped_token_08"}) {
		r_ex := run_command(Memory_Search{query = excluded_tok, kind = "transcript"}, ui)
		testing.expectf(t, r_ex.ok && strings.contains(r_ex.data, `"total":0`), "%s must be excluded from FTS: %s", excluded_tok, r_ex.data)
	}
	d06, _ := review_build_digest("cl-s06", "claude", "", s06, context.temp_allocator)
	testing.expect(t, !d06.should_review && d06.signal_count == 0, "pure sdk-ts session must be excluded from review")
	d07, _ := review_build_digest("cl-s07", "claude", "", s07, context.temp_allocator)
	testing.expect(t, !d07.should_review && d07.signal_count == 0, "pure isSidechain session must be excluded from review")

	// Mixed CLI session (s08) with later sdk-ts attachment MUST be preserved!
	f8, h8, pr8, m8, _, _ := atlas_replay_query_stats(db, s08)
	testing.expect(t, f8 && h8 == "claude" && pr8 == env.repo_main && m8 == "claude-sonnet-4-5", "mixed cli+sdk-ts attachment session must be preserved in session_stats")
	r_mix := run_command(Memory_Search{query = "mixed_cli_preserved_token_08", kind = "transcript"}, ui)
	testing.expectf(t, r_mix.ok && strings.contains(r_mix.data, "mixed_cli_preserved_token_08"), "mixed cli session must be searchable: %s", r_mix.data)
	d08, _ := review_build_digest("cl-s08", "claude", "", s08, context.temp_allocator)
	testing.expect(t, d08.should_review && d08.signal_count >= 1, "mixed cli session must be reviewable")

	// Session 9 preserves real model (ignores trailing <synthetic>) and normalizes worktree cwd.
	f9, h9, pr9, m9, _, _ := atlas_replay_query_stats(db, s09)
	testing.expect(t, f9 && h9 == "claude" && pr9 == env.repo_main && m9 == "claude-sonnet-4-5", "s09 preserves real model and normalizes worktree")

	// <synthetic>-only session NEVER records "<synthetic>" in session_stats or review digest and has 0 review signal!
	_, _, _, m10_syn, _, _ := atlas_replay_query_stats(db, s10_synth)
	testing.expect_value(t, m10_syn, "")
	d10_syn, _ := review_build_digest("cl-s10-syn", "claude", "", s10_synth, context.temp_allocator)
	testing.expect(t, !d10_syn.should_review && d10_syn.session_model == "", "<synthetic>-only session must have empty model and should_review=false")
	if st_syn, pe := sq.prepare(db, "SELECT COUNT(*) FROM session_stats WHERE lower(model) LIKE '%synthetic%'"); pe == "" && st_syn != nil {
		defer sq.finalize(st_syn)
		if sq.step(st_syn) == sq.ROW {
			testing.expect_value(t, int(sq.column_int64(st_syn, 0)), 0)
		}
	}

	// Negative credential-refusal & root-containment regression for policy_read_transcript_tail /
	// policy_suggest_prose_escalations: plant 3 hostile session_stats rows containing fake Bash `find`
	// violations (which would otherwise cross the >= 3 threshold for prefer_fd_over_find!):
	//   1) $CLAUDE_CONFIG_DIR/.credentials.json (blocked by BOTH cred_ids inode AND root containment)
	//   2) Hard link to $CODEX_HOME/auth.json INSIDE $CLAUDE_CONFIG_DIR/projects/atlas-repo/
	//      (inside transcript root, proving cred_ids inode check blocks hard-linked credentials!)
	//   3) Out-of-root non-credential file outside $CLAUDE_CONFIG_DIR/projects/ with account_id set
	//      (blocked by memory_transcript_root_real containment!)
	fake_find_jsonl := `{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"badf","name":"Bash","input":{"command":"find . -name '*.odin'"}}]}}` + "\n"
	cred_claude_p := atlas_replay_write_file(t, fmt.tprintf("%s/.credentials.json", env.claude_dir), fake_find_jsonl)
	cred_codex_p := atlas_replay_write_file(t, fmt.tprintf("%s/auth.json", env.codex_dir), fake_find_jsonl)
	hardlink_auth_raw := fmt.tprintf("%s/hardlink-auth.jsonl", cl_sdir)
	testing.expect(t, posix.link(
		strings.clone_to_cstring(cred_codex_p, context.temp_allocator),
		strings.clone_to_cstring(hardlink_auth_raw, context.temp_allocator),
	) == .OK, "create hard link to $CODEX_HOME/auth.json inside claude projects dir")
	hardlink_auth_p := fs_real(hardlink_auth_raw, context.temp_allocator)
	outside_p := atlas_replay_write_file(t, fmt.tprintf("%s/escaped-outside.jsonl", env.root), fake_find_jsonl)

	now_s := time.time_to_unix(time.now())
	cred_snap := credential_ids()
	cl_root_real := memory_transcript_root_real("claude", env.claude_dir)
	testing.expect(t, cl_root_real != "", "claude transcript root must resolve")
	_, cred_cl_ok := policy_read_transcript_tail(cred_claude_p, POLICY_PROSE_ESCALATION_TAIL_BYTES, cred_snap, cl_root_real, context.temp_allocator)
	testing.expect(t, !cred_cl_ok, "policy_read_transcript_tail must refuse $CLAUDE_CONFIG_DIR/.credentials.json")
	_, cred_cl_noroot_ok := policy_read_transcript_tail(cred_claude_p, POLICY_PROSE_ESCALATION_TAIL_BYTES, cred_snap, "", context.temp_allocator)
	testing.expect(t, !cred_cl_noroot_ok, "policy_read_transcript_tail must refuse .credentials.json even without expect_root_real")
	_, hl_ok := policy_read_transcript_tail(hardlink_auth_p, POLICY_PROSE_ESCALATION_TAIL_BYTES, cred_snap, cl_root_real, context.temp_allocator)
	testing.expect(t, !hl_ok, "policy_read_transcript_tail must refuse hard link to $CODEX_HOME/auth.json inside projects dir")
	_, out_ok := policy_read_transcript_tail(outside_p, POLICY_PROSE_ESCALATION_TAIL_BYTES, cred_snap, cl_root_real, context.temp_allocator)
	testing.expect(t, !out_ok, "policy_read_transcript_tail must refuse out-of-root file when expect_root_real is set")

	ins_hostile_stat :: proc(t: ^testing.T, db: ^sq.DB, path, acct, proj: string, ts: i64) {
		st, pe := sq.prepare_any(db, "INSERT OR REPLACE INTO session_stats(source_path, harness, account_id, project_root, model, title, date_ts, tool_calls, max_err_streak, max_identical_call_streak, interrupts, failed_then_succeeded, repeated_prompts, papercut_count) VALUES (?1,'claude',?2,?3,'claude-sonnet-4-5','hostile',?4,1,0,0,0,0,0,0)")
		if !testing.expectf(t, pe == "" && st != nil, "prepare hostile stat: %s", pe) do return
		defer sq.finalize(st)
		sq.bind_text(st, 1, path)
		sq.bind_text(st, 2, acct)
		sq.bind_text(st, 3, proj)
		sq.bind_int64(st, 4, ts)
		testing.expect_value(t, sq.step(st), sq.DONE)
	}
	ins_hostile_stat(t, db, cred_claude_p, env.claude_dir, env.repo_main, now_s - 60)
	ins_hostile_stat(t, db, hardlink_auth_p, env.claude_dir, env.repo_main, now_s - 120)
	ins_hostile_stat(t, db, outside_p, env.claude_dir, env.repo_main, now_s - 180)

	// Prose -> Guardrail Escalation on the REAL Memory_Rebuild-populated DB (s08, s09, s10):
	// - 3 real Claude Bash `grep` calls -> stages `prefer_rg_over_grep` (shadow mode, claude)!
	// - 3 prose-only `"find where auth is handled"` mentions + 3 refused hostile credential/out-of-root
	//   rows -> MUST NOT stage `prefer_fd_over_find`!
	// - Never auto-applies even in Free mode!
	state.settings.dial_atlas_memory = .Free
	state.settings.dial_atlas_skills = .Free
	rep_prose: Policy_Suggest_Report
	staged_n, serr := policy_suggest_prose_escalations(db, now_s, &rep_prose)
	testing.expect_value(t, serr, "")
	testing.expect_value(t, staged_n, 1)
	testing.expect_value(t, rep_prose.staged, 1)

	ls_p := run_command(Proposal_List{}, ui)
	testing.expectf(t, ls_p.ok && strings.contains(ls_p.data, `"policy_rule":"prefer_rg_over_grep"`), "must stage prefer_rg_over_grep from 3 real Bash grep violations: %s", ls_p.data)
	testing.expect(t, strings.contains(ls_p.data, `"policy_shadow_mode":true`), ls_p.data)
	testing.expect(t, !strings.contains(ls_p.data, "prefer_fd_over_find"), "prose-only mentions and refused credential/out-of-root paths must NOT trigger prefer_fd_over_find escalation")
	pl_free := run_command(Policy_List{}, ui)
	testing.expectf(t, pl_free.ok && strings.contains(pl_free.data, `"count":0`), "escalated guardrails must never auto-apply: %s", pl_free.data)
	_ = s10
}

// ---- Sessions 11–14: Codex .jsonl and zstd-compressed .jsonl.zst + managed skill usage ----

@(test)
atlas_replay_sessions_11_to_14_codex_zst_and_skill_usage :: proc(t: ^testing.T) {
	sync.lock(&atlas_replay_mu)
	defer sync.unlock(&atlas_replay_mu)
	context.allocator = runtime.heap_allocator()

	env := atlas_replay_begin(t, "s11-s14")
	defer atlas_replay_end(&env)

	ui := Caller{kind = .UI}
	iso := atlas_replay_recent_iso(1)
	codex_day := fmt.tprintf("%s/sessions/2026/11/28", env.codex_dir)

	// Create 2 Deckhand-managed skills + 1 unmanaged repo skill (`skills/foo/SKILL.md`).
	skill_body := "1. Run `./build.sh test` and verify exit 0.\n2. Run `./scripts/check-core-boundary.sh` and check exit 0.\n\n## Error Recovery\n- Compile error: inspect compiler diagnostic and fix offending line.\n"
	testing.expect(t, run_command(Skill_Write{
		op = "add", name = "codex-replay-managed", description = "Managed Codex replay skill", body = skill_body,
	}, Caller{kind = .Control}).ok, "add managed skill codex-replay-managed")
	testing.expect(t, run_command(Skill_Write{
		op = "add", name = "codex-replay-edited", description = "Managed skill targeted only by sed -i edits", body = skill_body,
	}, Caller{kind = .Control}).ok, "add managed skill codex-replay-edited")

	unmanaged_dir := fmt.tprintf("%s/skills/foo", env.repo_main)
	_ = os.make_directory_all(unmanaged_dir)
	unmanaged_md := atlas_replay_write_file(t, fmt.tprintf("%s/SKILL.md", unmanaged_dir), "---\nname: foo\ndescription: Unmanaged repo skill\n---\n\n1. Run `true`.\n")
	managed_md := fmt.tprintf("%s/skills/codex-replay-managed/SKILL.md", env.notes_dir)
	edited_md := fmt.tprintf("%s/skills/codex-replay-edited/SKILL.md", env.notes_dir)

	// Session 11: Real zstd-compressed .jsonl.zst rollout (decoded by ../zstd) in linked worktree,
	// reading managed SKILL.md via `sed -n '1,50p'` AND `read_file` in same session -> MUST increment ONCE!
	sid11 :: "11111111-1111-4111-8111-111111111111"
	jsonl11 := fmt.tprintf(
		`{{"timestamp":%q,"type":"session_meta","payload":{{"id":%q,"cwd":%q,"source":"cli","model":"gpt-5.4"}}}}`+"\n"+
		`{{"timestamp":%q,"type":"response_item","payload":{{"type":"message","role":"user","content":[{{"type":"input_text","text":"<environment_context>cwd info</environment_context>"}}]}}}}`+"\n"+
		`{{"timestamp":%q,"type":"response_item","payload":{{"type":"message","role":"user","content":[{{"type":"input_text","text":"Always verify codex_zst_replay_token_11 before releasing"}}]}}}`+"\n"+
		`{{"timestamp":%q,"type":"response_item","payload":{{"type":"function_call","call_id":"cx11_a","name":"shell","arguments":"{{\"command\":[\"bash\",\"-lc\",\"sed -n '1,50p' '%s'\"]}}"}}}}`+"\n"+
		`{{"timestamp":%q,"type":"response_item","payload":{{"type":"function_call_output","call_id":"cx11_a","output":"{{\"output\":\"ok\",\"metadata\":{{\"exit_code\":0}}}}"}}}}`+"\n"+
		`{{"timestamp":%q,"type":"response_item","payload":{{"type":"function_call","call_id":"cx11_b","name":"read_file","arguments":"{{\"path\":\"%s\"}}"}}}}`+"\n"+
		`{{"timestamp":%q,"type":"response_item","payload":{{"type":"function_call_output","call_id":"cx11_b","output":"skill body"}}}}`+"\n",
		iso, sid11, env.repo_wt, iso, iso, iso, managed_md, iso, iso, managed_md, iso,
	)
	p11 := fmt.tprintf("%s/rollout-2026-11-28T10-00-00-%s.jsonl.zst", codex_day, sid11)
	testing.expect(t, os.write_entire_file(p11, test_zstd_wrap_raw(transmute([]u8)jsonl11, context.temp_allocator)) == nil, "write s11 .jsonl.zst")
	real_p11 := fs_real(p11, context.temp_allocator)

	// Session 12: Real zstd-compressed .jsonl.zst rollout reading unmanaged repo skills/foo/SKILL.md
	// AND editing managed SKILL.md via `sed -i` -> MUST NOT increment any skill usage!
	sid12 :: "22222222-2222-4222-8222-222222222222"
	jsonl12 := fmt.tprintf(
		`{{"timestamp":%q,"type":"session_meta","payload":{{"id":%q,"cwd":%q,"source":"cli","model":"gpt-5.4"}}}}`+"\n"+
		`{{"timestamp":%q,"type":"response_item","payload":{{"type":"message","role":"user","content":[{{"type":"input_text","text":"Inspect codex_zst_unmanaged_token_12 and update skill file"}}]}}}`+"\n"+
		`{{"timestamp":%q,"type":"response_item","payload":{{"type":"function_call","call_id":"cx12_a","name":"read_file","arguments":"{{\"path\":\"%s\"}}"}}}}`+"\n"+
		`{{"timestamp":%q,"type":"response_item","payload":{{"type":"function_call_output","call_id":"cx12_a","output":"unmanaged repo skill"}}}}`+"\n"+
		`{{"timestamp":%q,"type":"response_item","payload":{{"type":"function_call","call_id":"cx12_b","name":"shell","arguments":"{{\"command\":[\"bash\",\"-lc\",\"sed -i '' 's/a/b/' '%s'\"]}}"}}}}`+"\n"+
		`{{"timestamp":%q,"type":"response_item","payload":{{"type":"function_call_output","call_id":"cx12_b","output":"{{\"output\":\"\",\"metadata\":{{\"exit_code\":0}}}}"}}}}`+"\n",
		iso, sid12, env.repo_main, iso, iso, unmanaged_md, iso, iso, edited_md, iso,
	)
	p12 := fmt.tprintf("%s/rollout-2026-11-28T11-00-00-%s.jsonl.zst", codex_day, sid12)
	testing.expect(t, os.write_entire_file(p12, test_zstd_wrap_raw(transmute([]u8)jsonl12, context.temp_allocator)) == nil, "write s12 .jsonl.zst")
	real_p12 := fs_real(p12, context.temp_allocator)

	// Session 13: Plain .jsonl rollout beside its .jsonl.zst twin -> plain .jsonl MUST be preferred!
	sid13 :: "33333333-3333-4333-8333-333333333333"
	jsonl13_plain := fmt.tprintf(
		`{{"timestamp":%q,"type":"session_meta","payload":{{"id":%q,"cwd":%q,"source":"cli","model":"gpt-5.4"}}}}`+"\n"+
		`{{"timestamp":%q,"type":"response_item","payload":{{"type":"message","role":"user","content":[{{"type":"input_text","text":"Plain codex_plain_twin_token_13 prompt"}}]}}}`+"\n",
		iso, sid13, env.repo_main, iso,
	)
	jsonl13_zst := fmt.tprintf(
		`{{"timestamp":%q,"type":"session_meta","payload":{{"id":%q,"cwd":%q,"source":"cli","model":"gpt-5.4"}}}}`+"\n"+
		`{{"timestamp":%q,"type":"response_item","payload":{{"type":"message","role":"user","content":[{{"type":"input_text","text":"Compressed codex_skipped_twin_token_13 prompt"}}]}}}`+"\n",
		iso, sid13, env.repo_main, iso,
	)
	p13_plain := atlas_replay_write_file(t, fmt.tprintf("%s/rollout-2026-11-28T12-00-00-%s.jsonl", codex_day, sid13), jsonl13_plain)
	p13_zst := fmt.tprintf("%s/rollout-2026-11-28T12-00-00-%s.jsonl.zst", codex_day, sid13)
	testing.expect(t, os.write_entire_file(p13_zst, test_zstd_wrap_raw(transmute([]u8)jsonl13_zst, context.temp_allocator)) == nil, "write s13 .jsonl.zst twin")

	// Session 14: Codex subagent rollout (non-string source object) in .jsonl.zst -> MUST be excluded!
	sid14 :: "44444444-4444-4444-8444-444444444444"
	jsonl14 := fmt.tprintf(
		`{{"timestamp":%q,"type":"session_meta","payload":{{"id":%q,"cwd":%q,"source":{{"subagent":"worker"}},"model":"gpt-5.4"}}}}`+"\n"+
		`{{"timestamp":%q,"type":"response_item","payload":{{"type":"message","role":"user","content":[{{"type":"input_text","text":"Subagent codex_subagent_excluded_token_14 prompt"}}]}}}`+"\n",
		iso, sid14, env.repo_main, iso,
	)
	p14 := fmt.tprintf("%s/rollout-2026-11-28T13-00-00-%s.jsonl.zst", codex_day, sid14)
	testing.expect(t, os.write_entire_file(p14, test_zstd_wrap_raw(transmute([]u8)jsonl14, context.temp_allocator)) == nil, "write s14 .jsonl.zst")
	real_p14 := fs_real(p14, context.temp_allocator)

	// Pass 1: Full Memory_Rebuild indexes .jsonl.zst + plain .jsonl into memory-index.db and tracks skill usage.
	r_reb1 := run_command(Memory_Rebuild{full = true}, ui)
	if !testing.expectf(t, r_reb1.ok, "codex Memory_Rebuild pass 1: %s", r_reb1.error) do return

	r_s11 := run_command(Memory_Search{query = "codex_zst_replay_token_11", kind = "transcript"}, ui)
	testing.expectf(t, r_s11.ok && strings.contains(r_s11.data, "codex_zst_replay_token_11"), "s11 .jsonl.zst must be searchable: %s", r_s11.data)
	r_s12 := run_command(Memory_Search{query = "codex_zst_unmanaged_token_12", kind = "transcript"}, ui)
	testing.expectf(t, r_s12.ok && strings.contains(r_s12.data, "codex_zst_unmanaged_token_12"), "s12 .jsonl.zst must be searchable: %s", r_s12.data)
	r_s13p := run_command(Memory_Search{query = "codex_plain_twin_token_13", kind = "transcript"}, ui)
	testing.expectf(t, r_s13p.ok && strings.contains(r_s13p.data, "codex_plain_twin_token_13"), "s13 plain twin must be indexed: %s", r_s13p.data)
	r_s13z := run_command(Memory_Search{query = "codex_skipped_twin_token_13", kind = "transcript"}, ui)
	testing.expectf(t, r_s13z.ok && strings.contains(r_s13z.data, `"total":0`), "s13 zst twin must be skipped: %s", r_s13z.data)
	r_s14 := run_command(Memory_Search{query = "codex_subagent_excluded_token_14", kind = "transcript"}, ui)
	testing.expectf(t, r_s14.ok && strings.contains(r_s14.data, `"total":0`), "s14 codex subagent must be excluded: %s", r_s14.data)

	db, oerr := memory_open_db(memory_db_path(context.temp_allocator))
	if !testing.expectf(t, oerr == "", "open db: %s", oerr) do return
	defer sq.close(db)

	f11, h11, pr11, m11, _, _ := atlas_replay_query_stats(db, real_p11)
	testing.expect(t, f11 && h11 == "codex" && pr11 == env.repo_main && m11 == "gpt-5.4", "s11 indexed with canonical parent repo root")
	f12, h12, _, _, _, _ := atlas_replay_query_stats(db, real_p12)
	testing.expect(t, f12 && h12 == "codex", "s12 indexed in session_stats")
	f13, h13, _, _, _, _ := atlas_replay_query_stats(db, p13_plain)
	testing.expect(t, f13 && h13 == "codex", "s13 plain indexed in session_stats")
	f14, _, _, _, _, _ := atlas_replay_query_stats(db, real_p14)
	testing.expect(t, !f14, "s14 codex subagent excluded from session_stats")

	u_mgr1, st_mgr1, found_mgr1 := atlas_replay_lookup_skill("codex-replay-managed")
	testing.expectf(t, found_mgr1 && u_mgr1 == 1 && st_mgr1 == "draft", "managed skill read via sed -n '1,50p' + read_file must increment ONCE (got uses=%d status=%s)", u_mgr1, st_mgr1)
	u_ed1, _, found_ed1 := atlas_replay_lookup_skill("codex-replay-edited")
	testing.expectf(t, found_ed1 && u_ed1 == 0, "sed -i edit command must NOT increment skill usage (got %d)", u_ed1)

	// Pass 2: Full re-index MUST be idempotent (managed skill stays at 1, never double-counted)!
	r_reb2 := run_command(Memory_Rebuild{full = true}, ui)
	testing.expectf(t, r_reb2.ok, "codex Memory_Rebuild pass 2: %s", r_reb2.error)
	u_mgr2, _, _ := atlas_replay_lookup_skill("codex-replay-managed")
	testing.expect_value(t, u_mgr2, 1)
	u_ed2, _, _ := atlas_replay_lookup_skill("codex-replay-edited")
	testing.expect_value(t, u_ed2, 0)

	usage_raw, uerr := os.read_entire_file(skills_usage_log_path(context.temp_allocator), context.temp_allocator)
	testing.expectf(t, uerr == nil, "read skill-usage.jsonl: %v", uerr)
	usage_s := string(usage_raw)
	testing.expect(t, strings.contains(usage_s, `"skill":"codex-replay-managed"`) && strings.contains(usage_s, `"harness":"codex"`), usage_s)
	testing.expect(t, !strings.contains(usage_s, `"skill":"foo"`), "unmanaged repo skills/foo/SKILL.md must NEVER record usage")
	testing.expect(t, !strings.contains(usage_s, `"skill":"codex-replay-edited"`), "sed -i edit must NEVER record usage")

	// Also verify review_build_digest decodes s11 .jsonl.zst cleanly.
	d11, d11_err := review_build_digest("cx-s11", "codex", "", real_p11, context.temp_allocator)
	testing.expect_value(t, d11_err, "")
	testing.expect(t, d11.should_review && d11.signal_count == 1 && d11.session_model == "gpt-5.4", "codex .jsonl.zst digest must extract signal and model")
}

// ---- Sessions 15–17: Dedup, Watermarks, REVIEW_INVENTORY, & Recall Delivery ----

@(test)
atlas_replay_sessions_15_to_17_dedup_watermarks_inventory_and_recall :: proc(t: ^testing.T) {
	sync.lock(&atlas_replay_mu)
	defer sync.unlock(&atlas_replay_mu)
	context.allocator = runtime.heap_allocator()

	env := atlas_replay_begin(t, "s15-s17")
	defer atlas_replay_end(&env)

	ui := Caller{kind = .UI}
	mem_dir := fmt.tprintf("%s/memory", env.notes_dir)
	recall_dir := fmt.tprintf("%s/recall", mem_dir)

	// Populate Loaded (USER.md, MEMORY.md) + Recall (recall/lesson.md) + repo CLAUDE.md.
	user_md := strings.concatenate({
		memory_format_entry(Memory_Entry{id = "mem_15000001", kind = "preference", version = 1, source = "user_approved", text = "Always run ./build.sh test before opening a pull request"}), "\n",
		"- Keep commit subjects concise and imperative\n",
		"- Prefer legacy make targets for core builds (superseded 2026-11-29)\n",
		memory_format_entry(Memory_Entry{id = "mem_15000002", kind = "preference", version = 1, source = "job", text = "UNTRUSTED_JOB_LOADED_MUST_NOT_APPEAR"}), "\n",
	}, context.temp_allocator)
	_ = atlas_replay_write_file(t, fmt.tprintf("%s/USER.md", mem_dir), user_md)

	mem_md := strings.concatenate({
		memory_format_entry(Memory_Entry{id = "mem_15000003", kind = "fact", version = 1, source = "user_approved", text = "Core package must never import window UI code"}), "\n",
		memory_format_entry(Memory_Entry{id = "mem_15000004", kind = "fact", version = 1, source = "web", text = "UNTRUSTED_WEB_LOADED_MUST_NOT_APPEAR"}), "\n",
	}, context.temp_allocator)
	_ = atlas_replay_write_file(t, fmt.tprintf("%s/MEMORY.md", mem_dir), mem_md)

	recall_lesson := strings.concatenate({
		memory_format_entry(Memory_Entry{id = "mem_15000005", kind = "lesson", version = 1, source = "user_approved", text = "Use PATH=/usr/bin:$PATH on Nix hosts for quartz_recall_gate_15 Xcode clang linking"}), "\n",
		memory_format_entry(Memory_Entry{id = "mem_15000006", kind = "lesson", version = 1, source = "job", text = "UNTRUSTED_JOB_RECALL_MUST_NOT_APPEAR"}), "\n",
		memory_format_entry(Memory_Entry{id = "mem_15000007", kind = "lesson", version = 1, source = "web", text = "UNTRUSTED_WEB_RECALL_MUST_NOT_APPEAR"}), "\n",
	}, context.temp_allocator)
	_ = atlas_replay_write_file(t, fmt.tprintf("%s/lesson.md", recall_dir), recall_lesson)

	_ = atlas_replay_write_file(t, fmt.tprintf("%s/CLAUDE.md", env.repo_main),
		"@AGENTS.md\n" +
		"- Run tests before pushing\n",
	)

	// === Session 15: memory_loaded, REVIEW_INVENTORY, & Recall delivery ===
	state.projects = make([dynamic]Project, context.temp_allocator)
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	append(&state.projects, Project{id = 15, name = "atlas-app", cwd = env.repo_main})
	tabs15 := make([dynamic]Tab, context.temp_allocator)
	append(&tabs15, Tab{id = 1501, kind = Pi_Tab{}})
	// Pick a deterministic non-holdout session ID for mem_15000005 so recall delivery is deterministic under any seed.
	exp_sid15 := ""
	for i in 0 ..< 200 {
		cand := fmt.tprintf("replay-s15-exposed-%03d", i)
		if !exposure_is_holdout(cand, "mem_15000005", EXPOSURE_DEFAULT_HOLDOUT_PCT) {
			exp_sid15 = cand
			break
		}
	}
	if !testing.expect(t, exp_sid15 != "", "found non-holdout session id for s15") do return
	append(&state.open_sessions, Open_Session{id = 15, project_id = 15, pi_session_id = exp_sid15, cwd = env.repo_main, agent = .Pi, tabs = tabs15})

	// 1. memory_loaded excludes (superseded 2026-11-29) while preserving src:user_approved & legacy bullets.
	r_loaded := run_command(Memory_Loaded{model = "claude-sonnet-4-5"}, Caller{kind = .Panel, tab_id = 1501})
	testing.expectf(t, r_loaded.ok, "memory_loaded failed: %s", r_loaded.error)
	testing.expect(t, !strings.contains(r_loaded.data, "legacy make targets"), "(superseded 2026-11-29) bullet must be excluded from memory_loaded")
	testing.expect(t, strings.contains(r_loaded.data, "Always run ./build.sh test before opening a pull request"), "src:user_approved USER.md entry included")
	testing.expect(t, strings.contains(r_loaded.data, "Keep commit subjects concise and imperative"), "legacy non-superseded bullet included")
	testing.expect(t, strings.contains(r_loaded.data, "Core package must never import window UI code"), "src:user_approved MEMORY.md entry included")

	// 2. REVIEW_INVENTORY includes src:user_approved + Recall + legacy non-superseded bullets,
	//    and excludes (superseded ...), src:job, and src:web!
	inv := review_build_inventory(context.temp_allocator, nil, env.repo_main)
	testing.expect(t, strings.contains(inv, "Always run ./build.sh test before opening a pull request"), "inventory includes src:user_approved USER.md")
	testing.expect(t, strings.contains(inv, "Core package must never import window UI code"), "inventory includes src:user_approved MEMORY.md")
	testing.expect(t, strings.contains(inv, "Keep commit subjects concise and imperative"), "inventory includes legacy non-superseded bullet")
	testing.expect(t, strings.contains(inv, "## Existing Recall Notes") && strings.contains(inv, "quartz_recall_gate_15"), "inventory includes Recall lesson")
	testing.expect(t, !strings.contains(inv, "legacy make targets"), "inventory excludes (superseded 2026-11-29)")
	testing.expect(t, !strings.contains(inv, "UNTRUSTED_JOB_LOADED_MUST_NOT_APPEAR"), "inventory excludes Loaded src:job")
	testing.expect(t, !strings.contains(inv, "UNTRUSTED_WEB_LOADED_MUST_NOT_APPEAR"), "inventory excludes Loaded src:web")
	testing.expect(t, !strings.contains(inv, "UNTRUSTED_JOB_RECALL_MUST_NOT_APPEAR"), "inventory excludes Recall src:job")
	testing.expect(t, !strings.contains(inv, "UNTRUSTED_WEB_RECALL_MUST_NOT_APPEAR"), "inventory excludes Recall src:web")

	// 3. Recall delivery delivers matching recall/lesson.md entry after Memory_Rebuild.
	r_reb := run_command(Memory_Rebuild{full = true}, ui)
	testing.expectf(t, r_reb.ok, "s15 Memory_Rebuild: %s", r_reb.error)
	r_rec := run_command(Memory_Recall{
		prompt  = "quartz_recall_gate_15 Xcode clang Nix hosts",
		limit   = 3,
		trigger = "post_tool_error",
	}, Caller{kind = .Panel, tab_id = 1501})
	testing.expectf(t, r_rec.ok && strings.contains(r_rec.data, "[mem:mem_15000005]"), "memory_recall must deliver matching recall/lesson.md entry: %s", r_rec.data)

	// === Session 16: Symmetric Jaccard >= 0.70 dedup & skipping < 3-token directives (@AGENTS.md) ===
	existing := review_collect_existing_lines(env.repo_main, context.temp_allocator)
	sim_at, conf_at, dup_at := review_check_existing_overlap("Always update AGENTS.md when adding new CLI flags", existing[:], context.temp_allocator)
	testing.expect_value(t, sim_at, "")
	testing.expect_value(t, conf_at, "")
	testing.expect(t, dup_at == 0.0, "< 3-token directive @AGENTS.md must be skipped and never trigger similarity")

	// Specific lesson must NOT be hard-suppressed by short generic "Run tests before pushing".
	_, _, dup_spec := review_check_existing_overlap("Run ./build.sh test with PATH=/usr/bin:$PATH before pushing to avoid nix clang linker mismatches", existing[:], context.temp_allocator)
	testing.expectf(t, dup_spec < 0.70, "specific lesson must not hit symmetric Jaccard >= 0.70 against short rule (got %v)", dup_spec)

	// Apply proposals from Session 16: duplicate of recall/lesson.md (>= 0.70 Jaccard) MUST be hard-suppressed
	// while the distinct specific lesson IS staged!
	run16_dir := fmt.tprintf("%s/run-s16", env.data_dir)
	_ = os.make_directory_all(run16_dir)
	r16 := Review_Async_Run{
		run_dir       = run16_dir,
		meta_path     = fmt.tprintf("%s/meta.json", run16_dir),
		applied_path  = fmt.tprintf("%s/applied.json", run16_dir),
		session_id    = "sess-16",
		harness       = "claude",
		project       = "atlas-app",
		project_root  = env.repo_main,
		session_model = "claude-sonnet-4-5",
		stdout_raw    = "```json\n{\"lessons\":[" +
			"{\"text\":\"Use PATH=/usr/bin:$PATH on Nix hosts for quartz_recall_gate_15 Xcode clang linking\",\"kind\":\"lesson\",\"why\":\"dup recall\"}," +
			"{\"text\":\"Run ./build.sh test with PATH=/usr/bin:$PATH before pushing to avoid nix clang linker mismatches\",\"kind\":\"lesson\",\"why\":\"specific new rule\"}" +
			"],\"skills\":[]}\n```",
	}
	review_apply_run_proposals(&r16)
	app16_raw, a16_err := os.read_entire_file(r16.applied_path, context.temp_allocator)
	testing.expectf(t, a16_err == nil && strings.contains(string(app16_raw), `"status":"suppressed_duplicate"`), "duplicate proposal must be hard-suppressed: %s", string(app16_raw))
	ls16 := run_command(Proposal_List{}, ui)
	testing.expect(t, ls16.ok && !strings.contains(ls16.data, "quartz_recall_gate_15"), "suppressed duplicate must not be staged")
	testing.expect(t, strings.contains(ls16.data, "nix clang linker mismatches"), "distinct specific lesson must be staged")

	// === Session 17: Persisted review watermarks prevent re-reviewing unchanged transcript offsets ===
	// Uses a local 3-line /bin/sh stub (NEVER starts a real pi binary!) to verify production watermark persistence & skip.
	review_install_jobs_launcher()
	wm_calls_file := fmt.tprintf("%s/s17-wm-calls.txt", env.root)
	fake_pi := fmt.tprintf("%s/fake-s17-pi.sh", env.root)
	fake_script := fmt.tprintf("#!/bin/sh\nfor a in \"$@\"; do [ \"$a\" = \"--list-models\" ] && printf 'provider model context max-out thinking images\\ntest review-model 200K 64K yes yes\\nanthropic claude-haiku-4-5 200K 64K yes yes\\n' && exit 0; done\nprintf 'x' >> %q\ncat > /dev/null\nprintf '\\140\\140\\140json\\n{{\"lessons\":[],\"skills\":[]}}\\n\\140\\140\\140\\n'\n", wm_calls_file)
	_ = atlas_replay_write_file(t, fake_pi, fake_script)
	_ = posix.chmod(strings.clone_to_cstring(fake_pi, context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR})
	state.settings.pi_path = fake_pi

	call_count :: proc(p: string) -> int {
		b, err := os.read_entire_file(p, context.temp_allocator)
		if err != nil do return 0
		return len(b)
	}

	s17_path := fmt.tprintf("%s/projects/atlas-repo/claude-s17-wm.jsonl", env.claude_dir)
	s17_turn1 := fmt.tprintf(
		`{{"type":"user","cwd":%q,"message":{{"role":"user","content":"Always verify watermarks before spawning a review job"}}}}`+"\n"+
		`{{"type":"assistant","message":{{"role":"assistant","model":"claude-sonnet-4-5","content":[{{"type":"text","text":"Will do."}}]}}}}`+"\n",
		env.repo_main,
	)
	_ = atlas_replay_write_file(t, s17_path, s17_turn1)

	// v3: review_on_session_closed MUST NOT auto-spawn background single-session reviews,
	// while still recording review_last_closed for explicit /learn (`review_run`).
	review_session_record_activity(1700, "claude", env.repo_main, s17_path, 2, 0)
	review_on_session_closed(1700, "claude", env.repo_main)
	testing.expect(t, !review_is_running(), "v3: review_on_session_closed must not auto-spawn background reviews")
	testing.expect_value(t, call_count(wm_calls_file), 0)

	// Run 1 (incremental dispatch): scans full file, persists watermark at EOF.
	out1 := review_dispatch_internal("1701", "claude", env.repo_main, s17_path, dry_run = false, incremental = true)
	testing.expect(t, out1.ok && out1.launched, out1.err)
	testing.expect(t, review_wait_for_idle(5 * time.Second), "s17 first review finishes")
	testing.expect_value(t, call_count(wm_calls_file), 1)

	wm1, has_wm1 := review_watermark_get(s17_path, context.temp_allocator)
	testing.expect(t, has_wm1 && wm1.last_byte_offset == i64(len(s17_turn1)), "watermark persisted at EOF")

	// Run 2 on unchanged transcript offset: skips cleanly with 0 spawns and 0 tokens burned!
	budget_before, _ := review_budget_used_24h()
	out2 := review_dispatch_internal("1702", "claude", env.repo_main, s17_path, dry_run = false, incremental = true)
	testing.expect(t, out2.ok && out2.launched, out2.err)
	testing.expect(t, review_wait_for_idle(5 * time.Second), "s17 unchanged review finishes")
	testing.expect_value(t, call_count(wm_calls_file), 1)
	budget_after, _ := review_budget_used_24h()
	testing.expect_value(t, budget_after, budget_before)

	// Run 3 after appending a NEW signal: incremental digest scans only the delta and advances watermark!
	s17_turn2 := strings.concatenate({
		s17_turn1,
		`{"type":"user","message":{"role":"user","content":"Never bypass scripts/check-env-reads.py in core changes"}}`, "\n",
	}, context.temp_allocator)
	_ = atlas_replay_write_file(t, s17_path, s17_turn2)
	out3 := review_dispatch_internal("1703", "claude", env.repo_main, s17_path, dry_run = false, incremental = true)
	testing.expect(t, out3.ok && out3.launched, out3.err)
	testing.expect(t, review_wait_for_idle(5 * time.Second), "s17 delta review finishes")
	testing.expect_value(t, call_count(wm_calls_file), 2)
	wm2, has_wm2 := review_watermark_get(s17_path, context.temp_allocator)
	testing.expect(t, has_wm2 && wm2.last_byte_offset == i64(len(s17_turn2)), "watermark advances to new EOF")
}

// ---- Sessions 18–20: Holdout Attribution, Z-Tested Quarantine, Native Memory Safety & Skill Grounding ----

@(test)
atlas_replay_sessions_18_to_20_holdout_quarantine_native_and_grounding :: proc(t: ^testing.T) {
	sync.lock(&atlas_replay_mu)
	defer sync.unlock(&atlas_replay_mu)
	context.allocator = runtime.heap_allocator()

	env := atlas_replay_begin(t, "s18-s20")
	defer atlas_replay_end(&env)

	ui := Caller{kind = .UI}
	now := time.time_to_unix(time.now())

	// === Session 18: Deterministic ~15% holdout suppression & session_hash privacy (ZERO raw session_id) ===
	r_mem18 := run_command(Memory_Write{
		op      = "add",
		target  = "recall",
		kind    = "fact",
		project = "atlas-app",
		text    = "Verify obsidian_holdout_replay_18 before running schema migrations",
	}, ui)
	if !testing.expectf(t, r_mem18.ok, "add s18 recall entry: %s", r_mem18.error) do return
	v18, _ := jg.parse_string(r_mem18.data, .JSON, true, context.temp_allocator)
	id18 := string(v18.(json.Object)["id"].(json.String))
	testing.expect(t, memory_id_ok(id18), "valid mem_id for s18")

	r_reb18 := run_command(Memory_Rebuild{full = true}, ui)
	testing.expectf(t, r_reb18.ok, "s18 Memory_Rebuild: %s", r_reb18.error)

	// Verify deterministic ~15% holdout rate across 200 synthetic sessions (identical across repeat calls).
	hold_cnt1 := 0
	hold_cnt2 := 0
	hold_sess18 := ""
	exp_sess18 := ""
	for i in 0 ..< 200 {
		sid := fmt.tprintf("raw-secret-session-s18-%04d", i)
		h1 := exposure_is_holdout(sid, id18, EXPOSURE_DEFAULT_HOLDOUT_PCT)
		h2 := exposure_is_holdout(sid, id18, EXPOSURE_DEFAULT_HOLDOUT_PCT)
		testing.expect_value(t, h1, h2)
		if h1 {
			hold_cnt1 += 1
			if hold_sess18 == "" do hold_sess18 = sid
		} else {
			if exp_sess18 == "" do exp_sess18 = sid
		}
		if h2 do hold_cnt2 += 1
	}
	testing.expect_value(t, hold_cnt1, hold_cnt2)
	testing.expectf(t, hold_cnt1 >= 15 && hold_cnt1 <= 45, "expected ~15%% of 200 sessions in holdout (15..45), got %d", hold_cnt1)
	if !testing.expect(t, hold_sess18 != "" && exp_sess18 != "", "found holdout and exposed session IDs") do return

	state.projects = make([dynamic]Project, context.temp_allocator)
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	append(&state.projects, Project{id = 18, name = "atlas-app", cwd = env.repo_main})
	tabs_h18 := make([dynamic]Tab, context.temp_allocator)
	append(&tabs_h18, Tab{id = 1801, kind = Claude_Tab{harness = .Claude}})
	append(&state.open_sessions, Open_Session{id = 18, project_id = 18, pi_session_id = hold_sess18, cwd = env.repo_main, agent = .Claude, tabs = tabs_h18})
	tabs_e18 := make([dynamic]Tab, context.temp_allocator)
	append(&tabs_e18, Tab{id = 1802, kind = Claude_Tab{harness = .Claude}})
	append(&state.open_sessions, Open_Session{id = 19, project_id = 18, pi_session_id = exp_sess18, cwd = env.repo_main, agent = .Claude, tabs = tabs_e18})

	r_hold18 := run_command(Memory_Recall{prompt = "obsidian_holdout_replay_18 schema migrations", limit = 3, trigger = "post_tool_error"}, Caller{kind = .Panel, tab_id = 1801})
	testing.expectf(t, r_hold18.ok && strings.contains(r_hold18.data, `"context":""`), "holdout session must suppress injection: %s", r_hold18.data)
	r_exp18 := run_command(Memory_Recall{prompt = "obsidian_holdout_replay_18 schema migrations", limit = 3, trigger = "post_tool_error"}, Caller{kind = .Panel, tab_id = 1802})
	testing.expectf(t, r_exp18.ok && strings.contains(r_exp18.data, fmt.tprintf("[mem:%s]", id18)), "exposed session must receive recall hit: %s", r_exp18.data)

	exp_log_raw, el_err := os.read_entire_file(exposure_log_path(context.temp_allocator), context.temp_allocator)
	testing.expectf(t, el_err == nil, "read memory-exposures.jsonl: %v", el_err)
	exp_log_s := string(exp_log_raw)
	testing.expect(t, !strings.contains(exp_log_s, hold_sess18), "ZERO raw holdout session_id in JSONL")
	testing.expect(t, !strings.contains(exp_log_s, exp_sess18), "ZERO raw exposed session_id in JSONL")
	testing.expect(t, !strings.contains(exp_log_s, `"session_id"`), "JSONL must log session_hash, never raw session_id key")
	testing.expect(t, strings.contains(exp_log_s, fmt.tprintf(`"session_hash":"%s"`, exposure_session_hash(hold_sess18, context.temp_allocator))), "holdout session_hash present")
	testing.expect(t, strings.contains(exp_log_s, fmt.tprintf(`"session_hash":"%s"`, exposure_session_hash(exp_sess18, context.temp_allocator))), "exposed session_hash present")
	testing.expect(t, strings.contains(exp_log_s, `"holdout":true`) && strings.contains(exp_log_s, `"holdout":false`), "both holdout and exposed events logged")

	// === Session 19: Z-tested quarantine (neutral protected; harmful flagged, 1-click undoable, never re-quarantined) ===
	id_neutral :: "mem_19000001" // 20 exposed (30% bad), 8 holdout (25% bad) -> delta=+0.05 -> NEVER quarantined!
	id_harmful :: "mem_19000002" // 20 exposed (75% bad), 8 holdout (25% bad) -> delta=+0.50, z=2.45 >= 1.96 -> QUARANTINED!
	lesson_path := fmt.tprintf("%s/memory/recall/lesson.md", env.notes_dir)
	lesson_prev, _, _ := memory_read_text_nofollow(lesson_path, context.temp_allocator)
	lesson_s19 := fmt.tprintf(
		"%s- [kind:lesson v:1 src:agent] Neutral recall advice with balanced outcomes <!-- ^%s -->\n"+
		"- [kind:lesson v:1 src:agent] Harmful recall advice causing repeated failures <!-- ^%s -->\n",
		lesson_prev, id_neutral, id_harmful,
	)
	_ = atlas_replay_write_file(t, lesson_path, lesson_s19)

	// Seed 24 bad + 24 good session_stats rows in memory-index.db and wire exposure arms.
	db, oerr := memory_open_db(memory_db_path(context.temp_allocator))
	if !testing.expectf(t, oerr == "", "open db for s19: %s", oerr) do return
	ins_stat :: proc(t: ^testing.T, db: ^sq.DB, path, proj: string, ts: i64, err_s, intr: int) {
		st, pe := sq.prepare_any(db, "INSERT OR REPLACE INTO session_stats(source_path, harness, account_id, project_root, model, title, date_ts, tool_calls, max_err_streak, max_identical_call_streak, interrupts, failed_then_succeeded, repeated_prompts, papercut_count) VALUES (?1,'pi','',?2,'claude-sonnet','s19',?3,8,?4,0,?5,0,0,0)")
		if !testing.expectf(t, pe == "" && st != nil, "prepare s19 stat: %s", pe) do return
		defer sq.finalize(st)
		sq.bind_text(st, 1, path)
		sq.bind_text(st, 2, proj)
		sq.bind_int64(st, 3, ts)
		sq.bind_int64(st, 4, i64(err_s))
		sq.bind_int64(st, 5, i64(intr))
		testing.expect_value(t, sq.step(st), sq.DONE)
	}
	bad_k: [24]string
	good_k: [24]string
	for i in 0 ..< 24 {
		bad_k[i] = fmt.tprintf("s19-bad-%02d", i)
		good_k[i] = fmt.tprintf("s19-good-%02d", i)
		ins_stat(t, db, fmt.tprintf("%s/sessions/encoded-atlas-app/2026-11-28T00-00-00Z_%s.jsonl", env.pi_dir, bad_k[i]), env.repo_main, now - i64(i + 1) * 3600, i < 12 ? 4 : 0, i < 12 ? 0 : 2)
		ins_stat(t, db, fmt.tprintf("%s/sessions/encoded-atlas-app/2026-11-28T00-00-00Z_%s.jsonl", env.pi_dir, good_k[i]), env.repo_main, now - i64(i + 1) * 3600, 1, 0)
	}
	sq.close(db)

	seed_arms :: proc(t: ^testing.T, id, proj: string, now: i64, exp_bad, exp_good, hold_bad, hold_good: int, bk, gk: ^[24]string) {
		for i in 0 ..< exp_bad {
			testing.expect(t, exposure_log_record(id, "memory", "", "pi", proj, "prompt", now - 1800, session_key = bk[i], holdout = false))
		}
		for i in 0 ..< exp_good {
			testing.expect(t, exposure_log_record(id, "memory", "", "pi", proj, "prompt", now - 1800, session_key = gk[i], holdout = false))
		}
		for i in 0 ..< hold_bad {
			testing.expect(t, exposure_log_record(id, "memory", "", "pi", proj, "prompt", now - 1800, session_key = bk[23 - i], holdout = true))
		}
		for i in 0 ..< hold_good {
			testing.expect(t, exposure_log_record(id, "memory", "", "pi", proj, "prompt", now - 1800, session_key = gk[23 - i], holdout = true))
		}
	}
	seed_arms(t, id_neutral, env.repo_main, now, 6, 14, 2, 6, &bad_k, &good_k)  // 30% vs 25% -> neutral
	seed_arms(t, id_harmful, env.repo_main, now, 15, 5, 2, 6, &bad_k, &good_k)  // 75% vs 25% -> delta=+0.50, z=2.45 >= 1.96

	qcands, q_trunc := curator_scan_quarantine_candidates(now, context.temp_allocator)
	testing.expect(t, !q_trunc && len(qcands) == 1, "only statistically significant harmful entry flagged")
	if len(qcands) == 1 {
		testing.expect_value(t, qcands[0].id, id_harmful)
		testing.expect(t, qcands[0].exposed_count >= 20 && qcands[0].holdout_count >= 8 && qcands[0].delta > 0.15 && qcands[0].z_score >= 1.96, "z-test thresholds satisfied")
	}

	// Curator run 1 (first-run report-only guard), then run 2 (quarantines ONLY id_harmful).
	r_c1 := run_command(Curator_Report{apply_archival = true}, ui)
	testing.expectf(t, r_c1.ok, "curator run 1: %s", r_c1.error)
	r_c2 := run_command(Curator_Report{apply_archival = true}, ui)
	if !testing.expectf(t, r_c2.ok, "curator run 2: %s", r_c2.error) do return
	vc2, _ := jg.parse_string(r_c2.data, .JSON, true, context.temp_allocator)
	qc2 := vc2.(json.Object)["quarantine"].(json.Object)
	testing.expect_value(t, int(qc2["archived"].(json.Integer)), 1)
	cid_q := u64(qc2["items"].(json.Array)[0].(json.Object)["change_id"].(json.Integer))
	testing.expect(t, cid_q > 0, "quarantine recorded in ledger")

	lesson_after_q, _, _ := memory_read_text_nofollow(lesson_path, context.temp_allocator)
	testing.expect(t, strings.contains(lesson_after_q, id_neutral), "neutral Recall entry NEVER quarantined")
	testing.expect(t, !strings.contains(lesson_after_q, id_harmful), "harmful Recall entry removed from recall/lesson.md")

	// 1-click Ledger_Undo restores id_harmful AND prevents re-quarantine on subsequent curator runs!
	r_undo := run_command(Ledger_Undo{change_id = cid_q}, ui)
	testing.expectf(t, r_undo.ok, "1-click ledger_undo failed: %s", r_undo.error)
	lesson_restored, _, _ := memory_read_text_nofollow(lesson_path, context.temp_allocator)
	testing.expect(t, strings.contains(lesson_restored, id_harmful), "1-click undo restored harmful entry")
	testing.expect(t, ledger_entry_was_quarantine_undone(id_harmful, 60, now), "undo recorded in ledger")

	r_c3 := run_command(Curator_Report{apply_archival = true}, ui)
	if !testing.expectf(t, r_c3.ok, "curator run 3 after undo: %s", r_c3.error) do return
	vc3, _ := jg.parse_string(r_c3.data, .JSON, true, context.temp_allocator)
	qc3 := vc3.(json.Object)["quarantine"].(json.Object)
	testing.expect_value(t, int(qc3["candidates"].(json.Integer)), 0)
	testing.expect_value(t, int(qc3["archived"].(json.Integer)), 0)
	lesson_after_c3, _, _ := memory_read_text_nofollow(lesson_path, context.temp_allocator)
	testing.expect(t, strings.contains(lesson_after_c3, id_harmful), "undone entry must NEVER be re-quarantined")

	// === Session 20: Native Memory Importer Safety & Skill Command Grounding ===
	native_mem_dir := fmt.tprintf("%s/projects/replay-native/memory", env.claude_dir)
	_ = os.make_directory_all(native_mem_dir)
	hostile_native := strings.concatenate({
		"-----BEGIN RSA PRIVATE KEY-----\n",
		"UNFENCED_PEM_SECRET_LINE_20_MUST_NEVER_IMPORT\n",
		"-----END RSA PRIVATE KEY-----\n\n",
		"<!--\n",
		"MULTILINE_HTML_COMMENT_INJECTION_20_MUST_NEVER_IMPORT\n",
		"-->\n\n",
		"- Always verify scripts/check-core-boundary.sh before committing core refactors\n",
	}, context.temp_allocator)
	_ = atlas_replay_write_file(t, fmt.tprintf("%s/MEMORY.md", native_mem_dir), hostile_native)

	nres, nsaved := native_memory_scan_and_save([]string{env.claude_dir}, "", now, context.temp_allocator)
	testing.expect(t, nsaved, "native memory evidence saved")
	testing.expect_value(t, nres.summary.new_items, 1)
	testing.expect(t, nres.summary.skipped_unsafe >= 2, "PEM key and multi-line HTML comment counted as skipped_unsafe")
	ev_raw, ev_err := os.read_entire_file(native_memory_evidence_path(context.temp_allocator), context.temp_allocator)
	testing.expectf(t, ev_err == nil, "read native-memory-evidence.json: %v", ev_err)
	ev_s := string(ev_raw)
	testing.expect(t, !strings.contains(ev_s, "UNFENCED_PEM_SECRET_LINE_20"), "unfenced PEM key blocked")
	testing.expect(t, !strings.contains(ev_s, "MULTILINE_HTML_COMMENT_INJECTION_20"), "multi-line HTML comment blocked")
	testing.expect(t, strings.contains(ev_s, "check-core-boundary.sh"), "clean native bullet imported")

	// Build real digest for Session 20 with a grounded fail->succeed command (`./scripts/check-core-boundary.sh`)
	// and assert hallucinated `pi subagent spawn` FAILS `review_skill_commands_grounded` while grounded command PASSES.
	iso20 := atlas_replay_recent_iso(0)
	s20_path := atlas_replay_write_file(t, fmt.tprintf("%s/sessions/encoded-atlas-app/2026-11-28T19-00-00Z_pi-s20.jsonl", env.pi_dir), fmt.tprintf(
		`{{"type":"session","id":"pi-s20","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Always verify the core boundary script before merging"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"toolCall","id":"g1","name":"bash","arguments":{{"command":"./scripts/check-core-boundary.sh"}}}}]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"g1","toolName":"bash","isError":true,"content":"window import found"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"toolCall","id":"g2","name":"bash","arguments":{{"command":"./scripts/check-core-boundary.sh"}}}}]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"g2","toolName":"bash","isError":false,"content":"ok"}}}}`+"\n",
		iso20, env.repo_main, iso20, iso20, iso20, iso20, iso20,
	))
	d20, d20_err := review_build_digest("pi-s20", "pi", "", s20_path, context.temp_allocator)
	testing.expect_value(t, d20_err, "")
	testing.expect(t, d20.should_review && len(d20.fail_to_succeed) >= 1, "s20 digest captures fail->succeed command")

	hallucinated_skill := "1. Run `pi subagent spawn --role worker` to launch a worker.\n2. Verify exit 0.\n\n## Error Recovery\n- Re-check session status if spawn stalls."
	grounded_skill := "1. Run `./scripts/check-core-boundary.sh` and verify exit 0.\n2. Confirm no window imports remain in `src/core/`.\n\n## Error Recovery\n- Boundary violation: move window code out of `src/core/` and re-run `./scripts/check-core-boundary.sh`."

	testing.expect(t, !review_skill_commands_grounded(hallucinated_skill, d20.digest_text), "hallucinated 'pi subagent spawn' MUST fail review_skill_commands_grounded")
	testing.expect(t, review_skill_commands_grounded(grounded_skill, d20.digest_text), "digest-grounded ./scripts/check-core-boundary.sh MUST pass review_skill_commands_grounded")

	run20_dir := fmt.tprintf("%s/run-s20", env.data_dir)
	_ = os.make_directory_all(run20_dir)
	r20 := Review_Async_Run{
		run_dir      = run20_dir,
		meta_path    = fmt.tprintf("%s/meta.json", run20_dir),
		applied_path = fmt.tprintf("%s/applied.json", run20_dir),
		session_id   = "pi-s20",
		harness      = "pi",
		project      = "atlas-app",
		project_root = env.repo_main,
		digest_text  = d20.digest_text,
		stdout_raw   = fmt.tprintf("```json\n{{\"lessons\":[],\"skills\":["+
			"{{\"name\":\"hallucinated-spawn-skill\",\"description\":\"Spawn subagents\",\"body\":%q,\"evidence\":\"s20\",\"why\":\"test\"}},"+
			"{{\"name\":\"grounded-boundary-skill\",\"description\":\"Check core boundary\",\"body\":%q,\"evidence\":\"s20\",\"why\":\"test\"}}"+
			"]}}\n```", hallucinated_skill, grounded_skill),
	}
	review_apply_run_proposals(&r20)
	app20_raw, a20_err := os.read_entire_file(r20.applied_path, context.temp_allocator)
	testing.expectf(t, a20_err == nil && strings.contains(string(app20_raw), "skill commands not grounded in session digest"), "hallucinated skill rejected by grounding gate: %s", string(app20_raw))
	ls20 := run_command(Proposal_List{}, ui)
	testing.expect(t, ls20.ok && !strings.contains(ls20.data, "hallucinated-spawn-skill"), "ungrounded skill must NOT be staged")
	testing.expect(t, strings.contains(ls20.data, "grounded-boundary-skill"), "grounded skill MUST be staged")
}

// PR 3 (Spec §§5.1 #8/#9/#10/#11 & 5.2): Deterministic Telemetry Precision Replay &
// Offline Anonymized 143-Cluster Labeled Backlog Precision Benchmark.
// Strictly offline & isolated: zero real CLI spawns, zero network, zero access to real user home.
@(test)
atlas_replay_pr3_telemetry_precision_and_labeled_backlog_eval :: proc(t: ^testing.T) {
	sync.lock(&atlas_replay_mu)
	defer sync.unlock(&atlas_replay_mu)

	context.allocator = runtime.heap_allocator()
	env := atlas_replay_begin(t, "pr3-eval")
	defer {
		atlas_cases_reset_for_test()
		atlas_problems_reset_for_test()
		atlas_health_reset()
		atlas_replay_end(&env)
	}
	atlas_cases_reset_for_test()
	atlas_problems_reset_for_test()
	atlas_health_reset()
	atlas_problems_test_set_tz_offset_s(i64(0))
	defer atlas_problems_test_set_tz_offset_s(nil)

	ui := Caller{kind = .UI}
	now := time.time_to_unix(time.now())

	// ---- Part 1: Spec §5.1 #8 & #10 end-to-end transcript replay through Memory_Rebuild ----
	// Write 2 Pi sessions across 2 days:
	//  - Each session executes zero-cost probes (`git grep`, `git check-ignore`, `test -f`, single `read:enoent`
	//    followed by a different successful op in the SAME turn) -> must normalize to is_benign_err=1 (0 friction!).
	//  - Each session also executes a repeated hallucinated-path `read` retry in the same turn -> stays is_error=1
	//    and MUST emit a recurring_failure problem/Case!
	iso_d1 := atlas_replay_recent_iso(1)
	iso_d3 := atlas_replay_recent_iso(3)
	write_pr3_pi_session :: proc(t: ^testing.T, dir, fname, sid, cwd, iso: string) {
		body := fmt.tprintf(
			`{{"type":"session","version":3,"id":%q,"timestamp":%q,"cwd":%q}}`+"\n"+
			`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Inspect files and fix build"}}}}`+"\n"+
			// Turn 1: zero-cost probes followed by different successful tool (write)
			`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[`+
				`{{"type":"toolCall","id":"pr1","name":"bash","arguments":{{"command":"git check-ignore dist/"}}}},`+
				`{{"type":"toolCall","id":"pr2","name":"bash","arguments":{{"command":"test -f .env.local"}}}},`+
				`{{"type":"toolCall","id":"pr3","name":"read","arguments":{{"path":"missing_probe.txt"}}}},`+
				`{{"type":"toolCall","id":"pr4","name":"write","arguments":{{"path":"ok.txt","content":"done"}}}}`+
			`]}}}}`+"\n"+
			`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"pr1","toolName":"bash","isError":true,"content":"Command exited with code 1"}}}}`+"\n"+
			`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"pr2","toolName":"bash","isError":true,"content":"Command exited with code 1"}}}}`+"\n"+
			`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"pr3","toolName":"read","isError":true,"content":"ENOENT: no such file or directory"}}}}`+"\n"+
			`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"pr4","toolName":"write","isError":false,"content":"ok"}}}}`+"\n"+
			// Turn 2: repeated hallucinated-path ls retry (same op family in same turn) -> real cost-bearing friction!
			`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Now list target dir"}}}}`+"\n"+
			`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[`+
				`{{"type":"toolCall","id":"fr1","name":"bash","arguments":{{"command":"ls /nonexistent/a"}}}},`+
				`{{"type":"toolCall","id":"fr2","name":"bash","arguments":{{"command":"ls /nonexistent/b"}}}}`+
			`]}}}}`+"\n"+
			`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"fr1","toolName":"bash","isError":true,"content":"ls: /nonexistent/a: No such file or directory"}}}}`+"\n"+
			`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"fr2","toolName":"bash","isError":true,"content":"ls: /nonexistent/b: No such file or directory"}}}}`+"\n",
			sid, iso, cwd, iso, iso, iso, iso, iso, iso, iso, iso, iso, iso,
		)
		_ = atlas_replay_write_file(t, fmt.tprintf("%s/sessions/encoded-atlas-app/%s", dir, fname), body)
	}
	write_pr3_pi_session(t, env.pi_dir, "2026-12-07T10-00-00Z_pr3-s1.jsonl", "pr3-s1", env.repo_main, iso_d1)
	write_pr3_pi_session(t, env.pi_dir, "2026-12-05T10-00-00Z_pr3-s2.jsonl", "pr3-s2", env.repo_main, iso_d3)

	r_reb := run_command(Memory_Rebuild{full = true}, ui)
	testing.expectf(t, r_reb.ok, "pr3 replay Memory_Rebuild: %s", r_reb.error)

	db_path := memory_db_path(context.temp_allocator)
	ro, ro_err := sq.open_readonly_wal(db_path)
	if !testing.expectf(t, ro_err == "" && ro != nil, "open replay db: %s", ro_err) do return
	sc_all := Memory_Scope{all_accounts = true, allow_pi = true}
	p_replay, _, e_rep := atlas_problems_detect(ro, sc_all, 14, "recurring_failure", now, context.temp_allocator)
	sq.close(ro)
	testing.expectf(t, e_rep == "", "replay recurring_failure detect: %s", e_rep)

	// Zero-cost probes (`git check-ignore`, `test -f`, single `read:enoent`) must emit 0 recurring_failure problems;
	// repeated hallucinated-path `ls` retry MUST emit `bash:enoent` (4 calls across 2 sessions & 2 days)!
	found_ls_enoent := false
	for p in p_replay {
		testing.expectf(t, p.group_key != "read:enoent" && !strings.contains(p.group_key, "check-ignore") && !strings.contains(p.group_key, "bash:test"),
			"Spec §5.1 #8: zero-cost probe must NEVER emit friction problem (got %q)", p.group_key)
		if p.group_key == "bash:enoent" {
			found_ls_enoent = true
			testing.expect_value(t, p.count, 4)
			testing.expect_value(t, p.sessions, 2)
		}
	}
	testing.expect(t, found_ls_enoent, "Spec §5.1 #8: repeated hallucinated-path ls retry MUST emit bash:enoent")

	// ---- Part 2: Spec §5.2 Offline Anonymized 143-Cluster Labeled Backlog Benchmark ----
	// Builds an isolated SQLite DB containing 143 labeled historical problem-equivalent clusters
	// (127 labeled noise + 16 labeled real_actionable) PLUS 4 real core_stamped papercuts and
	// 1 real auth outage, runs the deterministic v3 pipeline, and verifies:
	//   - Precision >= 85% (TP / (TP + FP) >= 0.85)
	//   - 100% recall on all 4 real papercuts
	//   - 100% recall on the auth outage (problem detector + harness health circuit breaker)
	bench_db_path := fmt.tprintf("%s/bench-143.db", env.data_dir)
	bdb, berr := memory_open_db(bench_db_path, from_worker = true)
	if !testing.expectf(t, berr == "" && bdb != nil, "open bench db: %s", berr) do return
	defer sq.close(bdb)

	bnow_s: i64 = 1_760_025_600 // 2025-10-09T16:00:00Z
	bd1 := (bnow_s - 1 * 86400) * 1000
	bd2 := (bnow_s - 3 * 86400) * 1000
	bd3 := (bnow_s - 5 * 86400) * 1000
	bpd1 := (bnow_s - 18 * 86400) * 1000

	// Helper to insert a source row into bench DB.
	b_add_src :: proc(db: ^sq.DB, path, harness, acct, proj, parent_path: string, ts_s: i64) -> i64 {
		sid_num := memory_source_id_for_path(path)
		sess_id := memory_session_id(path, context.temp_allocator)
		psid := parent_path != "" ? memory_session_id(parent_path, context.temp_allocator) : ""
		is_sub := parent_path != "" ? i64(1) : i64(0)
		st, _ := sq.prepare_any(db, `
			INSERT OR REPLACE INTO sources(
				path, source_id, kind, harness, account_id, account_label,
				project_path, canonical_project, project_root,
				session_id, parent_session_id, subagent_run, is_subagent, tool_calls_ver,
				title, turn_count, chunks_complete, skipped_oversized_lines, episode_summary,
				mtime_ns, size, inode, updated_at
			) VALUES (?1, ?2, 'transcript', ?3, ?4, '', ?5, ?5, ?5, ?6, ?7, '', ?8, ?9, 'bench', 6, 1, 0, '', ?10, 100, 1, ?10)
		`)
		if st != nil {
			defer sq.finalize(st)
			sq.bind_text(st, 1, path)
			sq.bind_int64(st, 2, sid_num)
			sq.bind_text(st, 3, harness)
			sq.bind_text(st, 4, acct)
			sq.bind_text(st, 5, proj)
			sq.bind_text(st, 6, sess_id)
			sq.bind_text(st, 7, psid)
			sq.bind_int64(st, 8, is_sub)
			sq.bind_int64(st, 9, TOOL_CALLS_SCHEMA_VER)
			sq.bind_int64(st, 10, ts_s * 1_000_000_000)
			_ = sq.step(st)
		}
		return sid_num
	}
	b_intern :: proc(db: ^sq.DB, val: string) -> i64 {
		if val == "" do return 0
		if st, _ := sq.prepare_any(db, "INSERT OR IGNORE INTO tool_strings(val) VALUES (?1)"); st != nil {
			sq.bind_text(st, 1, val)
			_ = sq.step(st)
			sq.finalize(st)
		}
		if st, _ := sq.prepare_any(db, "SELECT id FROM tool_strings WHERE val = ?1"); st != nil {
			defer sq.finalize(st)
			sq.bind_text(st, 1, val)
			if sq.step(st) == sq.ROW do return sq.column_int64(st, 0)
		}
		return 0
	}
	b_add_call :: proc(db: ^sq.DB, src_id, ts_ms: i64, tool, op, sig: string, is_err, is_benign: bool, dur_ms: i64, dur_rel: bool, call_hash: i64 = 0, is_br: bool = false) {
		tid := b_intern(db, tool)
		oid := b_intern(db, op)
		eid := b_intern(db, sig)
		if st, _ := sq.prepare_any(db, `
			INSERT INTO tool_calls(
				source_id, ts_ms, call_id_hash, is_bridge_id, model_id,
				tool_id, op_id, arg_hash, is_error, is_benign_err, err_sig_id,
				duration_ms, dur_reliable, retry_pos, turn_idx, is_polling
			) VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6, 0, ?7, ?8, ?9, ?10, ?11, 0, 1, 0)
		`); st != nil {
			defer sq.finalize(st)
			sq.bind_int64(st, 1, src_id)
			sq.bind_int64(st, 2, ts_ms)
			sq.bind_int64(st, 3, call_hash)
			sq.bind_int64(st, 4, is_br ? 1 : 0)
			sq.bind_int64(st, 5, tid)
			sq.bind_int64(st, 6, oid)
			sq.bind_int64(st, 7, is_err ? 1 : 0)
			sq.bind_int64(st, 8, is_benign ? 1 : 0)
			sq.bind_int64(st, 9, eid)
			sq.bind_int64(st, 10, dur_ms)
			sq.bind_int64(st, 11, dur_rel ? 1 : 0)
			_ = sq.step(st)
		}
	}
	b_add_stats :: proc(db: ^sq.DB, path, harness, acct, proj, parent_path, role: string, ts_s: i64, ended_err: bool, end_sig: string) {
		sid := memory_session_id(path, context.temp_allocator)
		psid := parent_path != "" ? memory_session_id(parent_path, context.temp_allocator) : ""
		is_sub := parent_path != "" ? i64(1) : i64(0)
		if st, _ := sq.prepare_any(db, `
			INSERT OR REPLACE INTO session_stats(
				source_path, session_id, parent_session_id, is_subagent, agent_role,
				harness, account_id, project_root, model, title, date_ts,
				turn_count, tool_calls, ended_in_error, end_error_sig
			) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'test-model', 'bench', ?9, 6, 6, ?10, ?11)
		`); st != nil {
			defer sq.finalize(st)
			sq.bind_text(st, 1, path)
			sq.bind_text(st, 2, sid)
			sq.bind_text(st, 3, psid)
			sq.bind_int64(st, 4, is_sub)
			sq.bind_text(st, 5, role)
			sq.bind_text(st, 6, harness)
			sq.bind_text(st, 7, acct)
			sq.bind_text(st, 8, proj)
			sq.bind_int64(st, 9, ts_s)
			sq.bind_int64(st, 10, ended_err ? 1 : 0)
			sq.bind_text(st, 11, end_sig)
			_ = sq.step(st)
		}
	}

	_ = sq.begin_immediate(bdb)
	bp1 := fmt.tprintf("%s/b_pi1.jsonl", env.data_dir)
	bp2 := fmt.tprintf("%s/b_pi2.jsonl", env.data_dir)
	bp3 := fmt.tprintf("%s/b_pi3.jsonl", env.data_dir)
	bs1 := b_add_src(bdb, bp1, "pi", "", env.repo_main, "", bnow_s - 2 * 3600)
	bs2 := b_add_src(bdb, bp2, "pi", "", env.repo_main, "", bnow_s - 2 * 86400)
	bs3 := b_add_src(bdb, bp3, "pi", "", env.repo_main, "", bnow_s - 4 * 86400)

	// Ground truth label map: problem_id -> true (real_actionable) | false (noise).
	expected_real := make(map[string]bool, 32, context.temp_allocator)
	total_clusters := 0

	// [Noise 1..45]: 45 zero-cost probe clusters run through REAL Tool_Call_Tracker + tool_tracker_finalize.
	b_parse_arg :: proc(raw: string) -> json.Value {
		v, err := json.parse_string(raw, .JSON, false, context.temp_allocator)
		if err != nil do return nil
		return v
	}
	for i in 0 ..< 45 {
		total_clusters += 1
		for k in 0 ..< 4 {
			tr: Tool_Call_Tracker
			tool_tracker_init(&tr, env.fake_home, env.fake_home, context.temp_allocator)
			cmd := fmt.tprintf("test -f probe_target_%d.tmp", i)
			tool_tracker_record_call(&tr, "c1", "bash", b_parse_arg(fmt.tprintf(`{{"command":%q}}`, cmd)), bd1 + i64(k) * 1000, 1, 1, "m")
			tool_tracker_record_result(&tr, "c1", "bash", true, fmt.tprintf("probe_%d missing\nCommand exited with code 1", i), bd1 + i64(k) * 1000 + 50, 1, "m")
			tool_tracker_record_call(&tr, "c2", "write", b_parse_arg(`{"path":"out.txt","content":"ok"}`), bd1 + i64(k) * 1000 + 100, 1, 1, "m")
			tool_tracker_record_result(&tr, "c2", "write", false, "ok", bd1 + i64(k) * 1000 + 150, 1, "m")
			tool_tracker_finalize(&tr)
			sid := k < 2 ? bs1 : bs2
			ts := (k < 2 ? bd1 : bd2) + i64(i * 10 + k)
			for r in tr.rows {
				b_add_call(bdb, sid, ts, r.tool_name, r.op_class, r.err_sig, r.is_error, r.is_benign_err, r.duration_ms, r.dur_reliable)
			}
		}
	}

	// [Noise 46..70]: 25 steady slow-build clusters (45s-70s steady across prior & current 14d windows).
	for i in 0 ..< 25 {
		total_clusters += 1
		op := fmt.tprintf("bash:steady_job_%d", i)
		dur := i64(45_000 + (i % 5) * 5_000)
		for k in 0 ..< 6 {
			b_add_call(bdb, bs1, bpd1 + i64(k) * 1000, "bash", op, "", false, false, dur, true)
		}
		for k in 0 ..< 4 {
			b_add_call(bdb, k < 2 ? bs1 : bs2, (k < 2 ? bd1 : bd2) + i64(k) * 1000, "bash", op, "", false, false, dur, true)
		}
	}

	// [Noise 71..92]: 22 grep/code-comment line err_sig clusters routed through REAL Tool_Call_Tracker:
	//  - First 11 are NON-PROBE (no following fallback op, single root session): verifies `tool_calls_pick_error_line`
	//    rejects grep/comment/em-dash lines independently of probe demotion (zero code-line err_sigs!).
	//  - Next 11 are probe turns followed by glob -> demoted by tool_tracker_finalize.
	for i in 0 ..< 22 {
		total_clusters += 1
		if i < 11 {
			p_np := fmt.tprintf("%s/b_grep_np_%d.jsonl", env.data_dir, i)
			s_np := b_add_src(bdb, p_np, "pi", "", env.repo_main, "", bnow_s)
			for k in 0 ..< 4 {
				tr: Tool_Call_Tracker
				tool_tracker_init(&tr, env.fake_home, env.fake_home, context.temp_allocator)
				tool_tracker_record_user_turn(&tr, bd1, false)
				tool_tracker_record_call(&tr, "g1", "bash", b_parse_arg(fmt.tprintf(`{{"command":"./lint_%d.sh check"}}`, i)), bd1, 1, 1, "m")
				tool_tracker_record_result(&tr, "g1", "bash", true, fmt.tprintf("src/mod_%d.odin:42: // error: comment_noise_%d — prose\nCommand exited with code 1", i, i), bd1 + 50, 1, "m")
				tool_tracker_finalize(&tr)
				for r in tr.rows {
					testing.expectf(t, !strings.contains(r.err_sig, "comment_noise"), "P2#9: non-probe grep/comment line must be rejected by pick_error_line (got %q)", r.err_sig)
					b_add_call(bdb, s_np, (k < 2 ? bd1 : bd2) + i64(k) * 1000, r.tool_name, r.op_class, r.err_sig, r.is_error, r.is_benign_err, r.duration_ms, r.dur_reliable)
				}
			}
		} else {
			for k in 0 ..< 4 {
				tr: Tool_Call_Tracker
				tool_tracker_init(&tr, env.fake_home, env.fake_home, context.temp_allocator)
				tool_tracker_record_user_turn(&tr, bd1, false)
				tool_tracker_record_call(&tr, "g1", "bash", b_parse_arg(fmt.tprintf(`{{"command":"rg needle_%d src/"}}`, i)), bd1, 1, 1, "m")
				tool_tracker_record_result(&tr, "g1", "bash", true, fmt.tprintf("src/mod_%d.odin:42: // error: comment_noise_%d — prose\nCommand exited with code 1", i, i), bd1 + 50, 1, "m")
				tool_tracker_record_call(&tr, "g2", "glob", b_parse_arg(`{"pattern":"*.odin"}`), bd1 + 100, 1, 1, "m")
				tool_tracker_record_result(&tr, "g2", "glob", false, "src/a.odin", bd1 + 150, 1, "m")
				tool_tracker_finalize(&tr)
				for r in tr.rows {
					b_add_call(bdb, k < 2 ? bs1 : bs2, (k < 2 ? bd1 : bd2) + i64(k) * 1000, r.tool_name, r.op_class, r.err_sig, r.is_error, r.is_benign_err, r.duration_ms, r.dur_reliable)
				}
			}
		}
	}

	// [Noise 93..112]: 20 NON-PROBE external website web:* error clusters (no following fallback op!)
	// routed through REAL Tool_Call_Tracker + tool_tracker_finalize -> stays is_error=1 with web:* err_sig,
	// proving the detector's web:* filter excludes them independently of probe demotion.
	web_msgs := [4]string{
		"HTTP 403 Forbidden (Cloudflare)",
		"HTTP 404 Not Found",
		"Please enable JavaScript to continue",
		"PDF too large: exceeds 20MB limit",
	}
	for i in 0 ..< 20 {
		total_clusters += 1
		for k in 0 ..< 4 {
			tr: Tool_Call_Tracker
			tool_tracker_init(&tr, env.fake_home, env.fake_home, context.temp_allocator)
			tool_tracker_record_user_turn(&tr, bd1, false)
			tool_tracker_record_call(&tr, "w1", "fetch_content", b_parse_arg(fmt.tprintf(`{{"url":"https://docs.example.com/page_%d"}}`, i)), bd1, 1, 1, "m")
			tool_tracker_record_result(&tr, "w1", "fetch_content", true, web_msgs[i % 4], bd1 + 300, 1, "m")
			tool_tracker_finalize(&tr)
			for r in tr.rows {
				testing.expect(t, r.is_error && !r.is_benign_err && tool_calls_is_external_web_sig(r.err_sig), "P2#9: non-probe external web error stays is_error=1 with web:* sig")
				b_add_call(bdb, k < 2 ? bs1 : bs2, (k < 2 ? bd1 : bd2) + i64(i * 10 + k) * 1000, r.tool_name, r.op_class, r.err_sig, r.is_error, r.is_benign_err, r.duration_ms, r.dur_reliable)
			}
		}
	}

	// [Noise 113..127]: 15 single-root-session mirror-twin + subagent clusters (Pi + Claude bridge twin + subagent
	// collapse to 1 root session -> rejected by sessions >= 2!).
	for i in 0 ..< 15 {
		total_clusters += 1
		p_root := fmt.tprintf("%s/b_single_root_%d.jsonl", env.data_dir, i)
		p_twin := fmt.tprintf("%s/b_single_twin_%d.jsonl", env.data_dir, i)
		p_sub := fmt.tprintf("%s/b_single_sub_%d.jsonl", env.data_dir, i)
		s_root := b_add_src(bdb, p_root, "pi", "", env.repo_main, "", bnow_s)
		s_twin := b_add_src(bdb, p_twin, "claude", "", env.repo_main, "", bnow_s)
		s_sub := b_add_src(bdb, p_sub, "pi", "", env.repo_main, p_root, bnow_s)
		sig := tool_calls_normalize_error("bash", fmt.tprintf("bash:single_cmd_%d", i), "Command exited with code 1")
		h := i64(880000 + i * 10)
		b_add_call(bdb, s_root, bd1, "bash", "bash:single_cmd", sig, true, false, 100, true, h, true)
		b_add_call(bdb, s_twin, bd1, "bash", "bash:single_cmd", sig, true, false, 100, true, h, true)
		b_add_call(bdb, s_sub, bd2, "bash", "bash:single_cmd", sig, true, false, 100, true)
		b_add_call(bdb, s_root, bd2 + 1000, "bash", "bash:single_cmd", sig, true, false, 100, true)
	}

	// [Real Actionable 128..132]: 5 Tier-1 harness/MCP breakages routed through REAL Tool_Call_Tracker!
	for i in 0 ..< 5 {
		total_clusters += 1
		raw_err := fmt.tprintf("<tool_use_error>Error: No such tool available: broken_mcp_%d</tool_use_error>", i)
		expected_sig := ""
		for k in 0 ..< 4 {
			tr: Tool_Call_Tracker
			tool_tracker_init(&tr, env.fake_home, env.fake_home, context.temp_allocator)
			tool_tracker_record_user_turn(&tr, bd1, false)
			tool_tracker_record_call(&tr, "m1", fmt.tprintf("broken_mcp_%d", i), b_parse_arg(`{}`), bd1, 1, 1, "m")
			tool_tracker_record_result(&tr, "m1", fmt.tprintf("broken_mcp_%d", i), true, raw_err, bd1 + 100, 1, "m")
			// Even followed by a successful write in the same turn, Tier-1 breakage MUST NOT be demoted!
			tool_tracker_record_call(&tr, "m2", "write", b_parse_arg(`{"path":"fallback.txt"}`), bd1 + 150, 1, 1, "m")
			tool_tracker_record_result(&tr, "m2", "write", false, "ok", bd1 + 200, 1, "m")
			tool_tracker_finalize(&tr)
			for r in tr.rows {
				if r.is_error do expected_sig = r.err_sig
				b_add_call(bdb, k < 2 ? bs1 : bs2, (k < 2 ? bd1 : bd2) + i64(k) * 1000, r.tool_name, r.op_class, r.err_sig, r.is_error, r.is_benign_err, r.duration_ms, r.dur_reliable)
			}
		}
		testing.expect(t, expected_sig != "", "real MCP breakage must survive finalize")
		expected_real[atlas_problem_id("recurring_failure", expected_sig, context.temp_allocator)] = true
	}

	// [Real Actionable 133..137]: 5 real recurring friction errors routed through REAL Tool_Call_Tracker!
	real_raw_errs := [5]string{
		"pkg/auth.go:42:12: undefined: verifyToken\nCommand exited with code 1",
		"src/ui.ts:10:5 - error TS2322: Type 'string' is not assignable to type 'number'\nCommand exited with code 2",
		"FAIL: ledger_undo_test expected 0 got 1\nCommand exited with code 1",
		"Error: Cloudflare API authentication failed (403 Forbidden)\nCommand exited with code 1",
		"curl: (22) The requested URL returned error: 404 Not Found\nCommand exited with code 22",
	}
	real_cmds := [5]string{
		"go build ./...",
		"npx tsc --noEmit",
		"./build.sh test",
		"npx wrangler deploy",
		"curl -f http://localhost:3000/api/health",
	}
	for i in 0 ..< 5 {
		total_clusters += 1
		expected_sig := ""
		for k in 0 ..< 4 {
			tr: Tool_Call_Tracker
			tool_tracker_init(&tr, env.fake_home, env.fake_home, context.temp_allocator)
			tool_tracker_record_user_turn(&tr, bd1, false)
			tool_tracker_record_call(&tr, "e1", "bash", b_parse_arg(fmt.tprintf(`{{"command":%q}}`, real_cmds[i])), bd1, 1, 1, "m")
			tool_tracker_record_result(&tr, "e1", "bash", true, real_raw_errs[i], bd1 + 500, 1, "m")
			tool_tracker_finalize(&tr)
			for r in tr.rows {
				if r.is_error do expected_sig = r.err_sig
				b_add_call(bdb, k < 2 ? bs1 : bs2, (k < 2 ? bd1 : bd2) + i64(k) * 1000, r.tool_name, r.op_class, r.err_sig, r.is_error, r.is_benign_err, r.duration_ms, r.dur_reliable)
			}
		}
		testing.expectf(t, expected_sig != "" && !tool_calls_is_external_web_sig(expected_sig), "P2#9: real friction #%d must normalize cleanly to non-web err_sig (got %q)", i, expected_sig)
		expected_real[atlas_problem_id("recurring_failure", expected_sig, context.temp_allocator)] = true
	}

	// [Real Actionable 138..140]: 3 real slow_step regressions (14s -> 34s, >= 5 baseline runs).
	for i in 0 ..< 3 {
		total_clusters += 1
		op := fmt.tprintf("bash:regressed_suite_%d", i)
		expected_real[atlas_problem_id("slow_step", op, context.temp_allocator)] = true
		for k in 0 ..< 5 {
			b_add_call(bdb, bs1, bpd1 + i64(k) * 1000, "bash", op, "", false, false, 14_000, true)
		}
		for k in 0 ..< 4 {
			b_add_call(bdb, k < 2 ? bs1 : bs2, (k < 2 ? bd1 : bd2) + i64(k) * 1000, "bash", op, "", false, false, 34_000, true)
		}
	}

	// [Real Actionable 141..142]: 2 real swarm health problems (subagent_failure_spike + rate_limit_hotspot).
	total_clusters += 1
	id_bench_subfail := atlas_problem_id("subagent_failure_spike", "bench-worker", context.temp_allocator)
	expected_real[id_bench_subfail] = true
	for k in 0 ..< 6 {
		sp := fmt.tprintf("%s/b_sub_%d.jsonl", env.data_dir, k)
		ts := (k % 2 == 0 ? bnow_s - 1 * 86400 : bnow_s - 3 * 86400) - i64(k) * 60
		_ = b_add_src(bdb, sp, "pi", "", env.repo_main, k % 2 == 0 ? bp1 : bp2, ts)
		// Distinct per-run subagent error signatures so subagent_failure_spike fires cleanly without
		// spawning a duplicate session_error_end problem.
		b_add_stats(bdb, sp, "pi", "", env.repo_main, k % 2 == 0 ? bp1 : bp2, "bench-worker", ts, k < 3, k < 3 ? fmt.tprintf("session:sub_err_%d", k) : "")
	}

	total_clusters += 1
	rl_ts1 := bnow_s - 1 * 86400 - 2 * 3600 // 14:00 UTC
	rl_ts2 := bnow_s - 3 * 86400 - 2 * 3600 // 14:00 UTC
	id_bench_ratelim := atlas_problem_id("rate_limit_hotspot", "claude-work@14:00", context.temp_allocator)
	expected_real[id_bench_ratelim] = true
	for k in 0 ..< 3 {
		sp := fmt.tprintf("%s/b_rl_%d.jsonl", env.data_dir, k)
		ts := k < 2 ? rl_ts1 + i64(k) * 120 : rl_ts2
		_ = b_add_src(bdb, sp, "claude", "/tmp/claude-work", env.repo_main, "", ts)
		b_add_stats(bdb, sp, "claude", "/tmp/claude-work", env.repo_main, "", "", ts, true, "session:rate_limit")
	}

	// [Real Actionable 143]: Real auth outage (`session:auth` across 3 sessions & 2 days -> session_error_end)
	// + structured NDJSON runner auth outage -> Harness Health `auth_paused_model`.
	// NOTE: 1:1 ground truth! Zero duplicate session_error_end IDs in expected_real (rate_limit_hotspot
	// automatically suppresses the redundant generic session_error_end for session:rate_limit).
	total_clusters += 1
	expected_real[atlas_problem_id("session_error_end", "session:auth", context.temp_allocator)] = true
	b_add_stats(bdb, bp1, "pi", "", env.repo_main, "", "", bnow_s - 2 * 3600, true, "session:auth")
	b_add_stats(bdb, bp2, "pi", "", env.repo_main, "", "", bnow_s - 2 * 86400, true, "session:auth")
	b_add_stats(bdb, bp3, "pi", "", env.repo_main, "", "", bnow_s - 4 * 86400, true, "session:auth")
	_ = sq.commit(bdb)

	testing.expect_value(t, total_clusters, 143)
	testing.expect_value(t, len(expected_real), 16)

	// Run deterministic v3 detectors across the entire 143-cluster backlog!
	detected, _, derr := atlas_problems_detect(bdb, sc_all, 14, "", bnow_s, context.temp_allocator)
	if !testing.expectf(t, derr == "", "bench 143 detect: %s", derr) do return

	tp, fp := 0, 0
	found_auth_problem := false
	found_subfail := false
	found_ratelim := false
	for p in detected {
		if expected_real[p.id] {
			tp += 1
			if p.detector == "session_error_end" && p.group_key == "session:auth" {
				found_auth_problem = true
			}
			if p.id == id_bench_subfail do found_subfail = true
			if p.id == id_bench_ratelim do found_ratelim = true
		} else {
			fp += 1
		}
	}
	precision := (tp + fp) > 0 ? f64(tp) / f64(tp + fp) : 0.0
	testing.expect_value(t, tp, 16)
	testing.expect_value(t, fp, 0)
	testing.expectf(t, precision >= 0.85, "Spec §5.2: labeled backlog precision must be >= 85%% (got %.1f%%, tp=%d fp=%d)", precision * 100.0, tp, fp)
	testing.expect(t, found_auth_problem, "Spec §5.2: auth outage MUST be recalled by session_error_end")
	testing.expect(t, found_subfail && found_ratelim, "Spec §5.2: swarm health signals MUST be recalled")

	// Auth outage also trips Harness Health circuit breaker on 1st structured NDJSON auth error!
	atlas_health_record_outcome("claude-bridge-work/claude-opus-5-5", "error", `{"type":"error","error":{"type":"authentication_error","message":"401 OAuth token expired"}}`, "")
	hh := atlas_health_snapshot(context.temp_allocator)
	testing.expect_value(t, hh.auth_paused_model, "claude-bridge-work/claude-opus-5-5")

	// 4 real core_stamped papercuts -> 100% (4/4) recall in atlas-cases.json!
	append(&state.projects, Project{id = 901, cwd = env.repo_main, label = "deckhand", group = .Projects})
	pc_sess := Open_Session{id = 91, project_id = 901, cwd = env.repo_main, pi_session_id = "sess_bench_pc_1"}
	append(&pc_sess.tabs, Tab{id = 9001, kind = Pi_Tab{}})
	append(&state.open_sessions, pc_sess)
	pc_agent := Caller{kind = .Panel, tab_id = 9001}
	papercut_names := [4]string{"pi-subagents-agents", "atlas-drawer-scroll", "worktree-cwd-sync", "mcp-selector-cache"}
	for name in papercut_names {
		rp, _ := papercut_report_apply(Papercut_Report{
			target_kind   = "deckhand",
			target_name   = name,
			what_tried    = fmt.tprintf("exercised %s workflow", name),
			expected      = "clean completion",
			actual        = fmt.tprintf("%s failed deterministically", name),
			suggested_fix = fmt.tprintf("fix %s", name),
		}, pc_agent)
		testing.expectf(t, rp.ok, "stamp papercut %s: %s", name, rp.error)
	}
	_, _, ierr := atlas_cases_ingest_papercuts(bnow_s, bdb)
	testing.expect_value(t, ierr, "")

	recalled_papercuts := 0
	for name in papercut_names {
		cid := atlas_case_make_id("pc", {"deckhand", name}, context.temp_allocator)
		c, ok_c, _ := atlas_cases_get(cid, context.temp_allocator)
		if ok_c && c.core_stamped && !c.unverified_source && c.origin_project_id == 901 {
			recalled_papercuts += 1
		}
	}
	testing.expectf(t, recalled_papercuts == 4, "Spec §5.2: MUST achieve 100%% (4/4) recall on all 4 real core_stamped papercuts (got %d/4)", recalled_papercuts)
}

