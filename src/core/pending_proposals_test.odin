package core

import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import jg "../jsonguard"

@(private = "file")
pp_write_fake_pi :: proc(script_path, payload_file: string) {
	body := fmt.tprintf("#!/bin/sh\nfor a in \"$@\"; do [ \"$a\" = \"--list-models\" ] && printf 'provider model context max-out thinking images\\ntest review-model 200K 64K yes yes\\nanthropic claude-haiku-4-5 200K 64K yes yes\\n' && exit 0; done\ncat > /dev/null\ncat %q\n", payload_file)
	_ = os.write_entire_file(script_path, transmute([]u8)body)
	_ = posix.chmod(strings.clone_to_cstring(script_path, context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR})
}

@(test)
pending_proposals_balanced_staging_approve_dismiss_rejection_and_hydrate :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-pending-props-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	notes_d := fmt.tprintf("%s/notes", root)
	data_d := fmt.tprintf("%s/data", root)
	claude_d := fmt.tprintf("%s/claude", root)
	proj_d := fmt.tprintf("%s/myproj", root)
	os.make_directory_all(fmt.tprintf("%s/memory", notes_d))
	os.make_directory_all(data_d)
	os.make_directory_all(claude_d)
	os.make_directory_all(fmt.tprintf("%s/.git", proj_d))

	old_home_root := home_root
	old_home_dir := state.settings.home_dir
	old_learns := state.settings.atlas_learns
	old_paused := state.settings.learning_paused
	old_rev_dis := state.settings.review_disabled
	old_dial_mem := state.settings.dial_atlas_memory
	old_dial_sk := state.settings.dial_atlas_skills
	old_pi_path := state.settings.pi_path
	old_pending := state.atlas_pending
	old_claude := os.get_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	defer {
		review_loop_reset()
		home_root = old_home_root
		state.settings.home_dir = old_home_dir
		state.settings.atlas_learns = old_learns
		state.settings.learning_paused = old_paused
		state.settings.review_disabled = old_rev_dis
		state.settings.dial_atlas_memory = old_dial_mem
		state.settings.dial_atlas_skills = old_dial_sk
		state.settings.pi_path = old_pi_path
		state.atlas_pending = old_pending
		mod_host_reset()
		_ = rule_pending_count_refresh()
		_ = pending_proposals_refresh()
		if old_claude != "" {
			os.set_env("CLAUDE_CONFIG_DIR", old_claude)
		} else {
			os.unset_env("CLAUDE_CONFIG_DIR")
		}
	}

	home_root = data_d
	state.settings.home_dir = notes_d
	state.settings.atlas_learns = true
	state.settings.learning_paused = false
	state.settings.review_disabled = false
	state.settings.dial_atlas_memory = .Balanced
	state.settings.dial_atlas_skills = .Balanced
	os.set_env("CLAUDE_CONFIG_DIR", claude_d)
	mod_host_reset()
	_ = rule_pending_count_refresh()
	_ = pending_proposals_refresh()
	review_loop_reset(data_d)
	review_install_jobs_launcher()

	// Seed a real Claude transcript with a correction signal + grounded commands + model + cwd.
	tr_path := fmt.tprintf("%s/s1.jsonl", claude_d)
	tr_body := fmt.tprintf(
		`{{"type":"user","cwd":%q,"message":{{"role":"user","content":"Always run ` + "`scripts/check-core-boundary.sh`" + ` and ` + "`odin check src/core`" + ` before committing."}}}}`+"\n"+
		`{{"type":"assistant","message":{{"role":"assistant","model":"anthropic/claude-haiku-4-5:medium","content":[{{"type":"text","text":"Got it."}}]}}}}`+"\n",
		proj_d,
	)
	_ = os.write_entire_file(tr_path, transmute([]u8)tr_body)

	// Fake pi (`--mode json` NDJSON) answering with legacy lesson/skill arrays (ignored since
	// Harness v3 PR 4) plus two typed proposals: a triggered_lesson and a fix_brief.
	payload_path := fmt.tprintf("%s/payload.txt", root)
	bt := "`"
	fence := "```"
	payload_text := fmt.tprintf(
		"%sjson\n{{\"lessons\":[{{\"text\":\"Run scripts/check-core-boundary.sh before committing.\",\"kind\":\"lesson\",\"why\":\"caught in review\"}}],\"skills\":[{{\"name\":\"inbox-test-skill\",\"description\":\"Verify boundary checks before commit\",\"body\":\"1. Run %sscripts/check-core-boundary.sh%s and verify exit status 0.\",\"evidence\":\"review\",\"why\":\"repeated\"}}]," +
		"\"proposals\":[{{\"kind\":\"triggered_lesson\",\"trigger_kind\":\"err_sig\",\"trigger_key\":\"bash:core_boundary_err\",\"content\":\"Run scripts/check-core-boundary.sh before committing.\",\"why\":\"caught in review\"}}," +
		"{{\"kind\":\"fix_brief\",\"target\":\"pre-commit hook\",\"summary\":\"Add a pre-commit hook for the core boundary check\",\"cause\":\"The boundary check is run by hand and gets skipped\",\"content\":\"Run scripts/check-core-boundary.sh in a pre-commit hook\",\"evidence_turns\":[{{\"from_turn\":1,\"to_turn\":1}}]}}]}}\n%s\n",
		fence, bt, bt, fence,
	)
	_ = os.write_entire_file(payload_path, transmute([]u8)strings.concatenate({learn_test_ndjson(payload_text), "\n"}, context.temp_allocator))
	fake_pi := fmt.tprintf("%s/fake-pi.sh", root)
	pp_write_fake_pi(fake_pi, payload_path)
	state.settings.pi_path = fake_pi
	state.settings.review_model = "test/review-model"

	// 1. /learn stages ONLY the two typed proposals into pending-proposals.json (writes nothing;
	//    the legacy lesson/skill arrays stage nothing).
	r1, _ := review_run_apply(Review_Run{session_id = "s-bal-1", harness = "claude", project = proj_d, transcript_path = tr_path}, Caller{kind = .UI})
	if !testing.expectf(t, r1.ok, "review_run failed: %s", r1.error) do return
	testing.expect(t, review_wait_for_idle(5 * time.Second), "worker 1 must finish")

	testing.expect(t, !os.exists(fmt.tprintf("%s/memory/recall/lesson.md", notes_d)), "/learn must not auto-apply memory")
	testing.expect(t, !os.exists(fmt.tprintf("%s/skills/inbox-test-skill/SKILL.md", notes_d)), "/learn must not create skills")
	testing.expect_value(t, pending_proposals_count_fast(), 2)
	testing.expect_value(t, state.atlas_pending, 2)

	// Re-running with identical proposals dedupes in pending-proposals.json (count stays 2).
	r1b, _ := review_run_apply(Review_Run{session_id = "s-bal-1b", harness = "claude", project = proj_d, transcript_path = tr_path}, Caller{kind = .UI})
	if !testing.expectf(t, r1b.ok, "review_run 1b failed: %s", r1b.error) do return
	testing.expect(t, review_wait_for_idle(5 * time.Second), "worker 1b must finish")
	testing.expect_value(t, pending_proposals_count_fast(), 2)

	// Inspect Proposal_List: the triggered lesson is scoped to the reviewed session's canonical project.
	ls := run_command(Proposal_List{}, Caller{kind = .UI})
	if !testing.expectf(t, ls.ok, "proposal_list failed: %s", ls.error) do return
	v, jerr := jg.parse_string(ls.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if !testing.expect(t, jerr == nil, "parse proposal_list JSON") do return
	arr := v.(json.Object)["proposals"].(json.Array)
	testing.expect_value(t, len(arr), 2)

	mem_id := ""
	brief_id := ""
	real_proj := scope_canonical_project(proj_d, context.temp_allocator)
	for item in arr {
		o := item.(json.Object)
		k := string(o["kind"].(json.String))
		if k == "triggered_lesson" {
			mem_id = string(o["id"].(json.String))
			testing.expect_value(t, string(o["scope_projects"].(json.String)), real_proj)
		}
		if k == "fix_brief" do brief_id = string(o["id"].(json.String))
	}
	testing.expect(t, mem_id != "" && brief_id != "", "must have both triggered_lesson and fix_brief proposal IDs")

	// 2. Non-local / Panel callers are refused Proposal_List (Panel), Proposal_Approve & Proposal_Dismiss.
	testing.expect(t, !run_command(Proposal_List{}, Caller{kind = .Panel, tab_id = 1}).ok, "panel refused proposal_list")
	testing.expect(t, run_command(Proposal_List{}, Caller{kind = .UI, web = true}).ok, "web UI allowed proposal_list")
	testing.expect(t, !run_command(Proposal_Approve{id = mem_id}, Caller{kind = .Panel, tab_id = 1}).ok, "panel refused approve")
	testing.expect(t, !run_command(Proposal_Dismiss{id = mem_id}, Caller{kind = .Panel, tab_id = 1}).ok, "panel refused dismiss")
	testing.expect(t, !run_command(Proposal_Approve{id = mem_id}, Caller{kind = .UI, web = true}).ok, "web refused approve")
	testing.expect(t, !run_command(Proposal_Dismiss{id = mem_id}, Caller{kind = .UI, hub = true}).ok, "hub refused dismiss")

	// 3. Approve the triggered lesson (default narrowest scope) -> writes recall memory with inline [scope: ...] and decrements atlas_pending!
	ap_mem := run_command(Proposal_Approve{id = mem_id}, Caller{kind = .UI})
	if !testing.expectf(t, ap_mem.ok, "proposal_approve memory failed: %s", ap_mem.error) do return
	testing.expect_value(t, pending_proposals_count_fast(), 1)
	testing.expect_value(t, state.atlas_pending, 1)
	recall_b, rerr := os.read_entire_file(fmt.tprintf("%s/memory/recall/lesson.md", notes_d), context.temp_allocator)
	testing.expect(t, rerr == nil, "approved memory must exist")
	testing.expect(t, strings.contains(string(recall_b), "[scope: projects="), string(recall_b))
	testing.expect(t, strings.contains(string(recall_b), "src:user_approved"), string(recall_b))

	// 4. Dismiss the fix brief with remember=true -> removes from inbox AND records rejection.
	dm := run_command(Proposal_Dismiss{id = brief_id, remember = true, reason = "handled by git hook"}, Caller{kind = .UI})
	if !testing.expectf(t, dm.ok, "proposal_dismiss failed: %s", dm.error) do return
	testing.expect_value(t, pending_proposals_count_fast(), 0)
	testing.expect_value(t, state.atlas_pending, 0)

	// Extract rejection_id from dismiss result.
	dm_v, _ := jg.parse_string(dm.data, .JSON, true, context.temp_allocator, max_depth = 8)
	rej_id := string(dm_v.(json.Object)["rejection_id"].(json.String))
	testing.expect(t, strings.has_prefix(rej_id, "rej_"), rej_id)

	// 5. The next /learn run proposing the same fix is SUPPRESSED in Odin code even under Free, and
	//    the approved lesson is now a Recall duplicate: nothing is staged.
	state.settings.dial_atlas_skills = .Free
	state.settings.dial_atlas_memory = .Free
	r2, _ := review_run_apply(Review_Run{session_id = "s-bal-2", harness = "claude", project = proj_d, transcript_path = tr_path}, Caller{kind = .UI})
	if !testing.expectf(t, r2.ok, "review_run 2 failed: %s", r2.error) do return
	testing.expect(t, review_wait_for_idle(5 * time.Second), "worker 2 must finish")
	testing.expect_value(t, pending_proposals_count_fast(), 0)

	runs_dir := fmt.tprintf("%s/jobs/atlas-review/runs", data_d)
	entries, _ := os.read_all_directory_by_path(runs_dir, context.temp_allocator)
	saw_suppressed := false
	for e in entries {
		if ab, aerr := os.read_entire_file(fmt.tprintf("%s/applied.json", e.fullpath), context.temp_allocator); aerr == nil {
			if strings.contains(string(ab), `"kind":"fix_brief","status":"rejected"`) && strings.contains(string(ab), `"kind":"triggered_lesson","status":"rejected"`) {
				saw_suppressed = true
			}
		}
	}
	testing.expect(t, saw_suppressed, "applied.json must record the suppressed fix_brief and duplicate lesson")

	// 6. Restore the rejection -> the next /learn run (Balanced) stages the fix brief again.
	rest := run_command(Rejection_Restore{id = rej_id}, Caller{kind = .UI})
	if !testing.expectf(t, rest.ok, "rejection_restore failed: %s", rest.error) do return
	state.settings.dial_atlas_skills = .Balanced
	state.settings.dial_atlas_memory = .Balanced
	r3, _ := review_run_apply(Review_Run{session_id = "s-bal-3", harness = "claude", project = proj_d, transcript_path = tr_path}, Caller{kind = .UI})
	if !testing.expectf(t, r3.ok, "review_run 3 failed: %s", r3.error) do return
	testing.expect(t, review_wait_for_idle(5 * time.Second), "worker 3 must finish")
	testing.expect_value(t, pending_proposals_count_fast(), 1)

	// 7. Skill proposals (now staged by pattern synthesis, not /learn) still approve with a scope
	//    override, keep created_by: agent and ledger who: "atlas".
	skill_id2, _, sk_err := pending_proposals_stage(Pending_Proposal{
		kind              = "skill",
		signature         = proposal_skill_signature("inbox-test-skill", "Verify boundary checks before commit"),
		summary           = "inbox-test-skill",
		scope_projects    = real_proj,
		skill_name        = "inbox-test-skill",
		skill_description = "Verify boundary checks before commit",
		skill_body        = "1. Run `scripts/check-core-boundary.sh` and verify exit status 0.\n2. Run `odin check src/core -target:linux_amd64 -no-entry-point` and verify zero errors.\n\n## Error Recovery\n- On failure: remove window imports.",
	})
	if !testing.expectf(t, sk_err == "", "stage skill proposal: %s", sk_err) do return
	ap_sk := run_command(Proposal_Approve{id = skill_id2, scope_projects = "*", scope_harnesses = "pi", scope_models = "qwen"}, Caller{kind = .UI})
	if !testing.expectf(t, ap_sk.ok, "proposal_approve skill with scope override failed: %s", ap_sk.error) do return
	sk_b, skerr := os.read_entire_file(fmt.tprintf("%s/skills/inbox-test-skill/SKILL.md", notes_d), context.temp_allocator)
	testing.expect(t, skerr == nil, "approved skill must be written to disk")
	sk_s := string(sk_b)
	testing.expect(t, !strings.contains(sk_s, "scope_projects:"), sk_s)
	testing.expect(t, strings.contains(sk_s, "scope_harnesses: pi"), sk_s)
	testing.expect(t, strings.contains(sk_s, "scope_models: qwen"), sk_s)
	testing.expect(t, strings.contains(sk_s, "created_by: agent"), sk_s)
	ledger_b, lerr := os.read_entire_file(fmt.tprintf("%s/ledger.json", data_d), context.temp_allocator)
	testing.expect(t, lerr == nil && strings.contains(string(ledger_b), `"who":"atlas"`), "ledger must record who=atlas for approved agent skill")
}

@(test)
pending_proposals_scope_injection_lint_fail_closed_and_pause_regressions :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-pending-reg-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	notes_d := fmt.tprintf("%s/notes", root)
	data_d := fmt.tprintf("%s/data", root)
	claude_d := fmt.tprintf("%s/claude", root)
	proj_d := fmt.tprintf("%s/myproj", root)
	os.make_directory_all(fmt.tprintf("%s/memory", notes_d))
	os.make_directory_all(data_d)
	os.make_directory_all(claude_d)
	os.make_directory_all(fmt.tprintf("%s/.git", proj_d))

	old_home_root := home_root
	old_home_dir := state.settings.home_dir
	old_learns := state.settings.atlas_learns
	old_paused := state.settings.learning_paused
	old_rev_dis := state.settings.review_disabled
	old_dial_mem := state.settings.dial_atlas_memory
	old_dial_sk := state.settings.dial_atlas_skills
	old_pi_path := state.settings.pi_path
	old_pending := state.atlas_pending
	old_claude := os.get_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	defer {
		review_loop_reset()
		home_root = old_home_root
		state.settings.home_dir = old_home_dir
		state.settings.atlas_learns = old_learns
		state.settings.learning_paused = old_paused
		state.settings.review_disabled = old_rev_dis
		state.settings.dial_atlas_memory = old_dial_mem
		state.settings.dial_atlas_skills = old_dial_sk
		state.settings.pi_path = old_pi_path
		state.atlas_pending = old_pending
		mod_host_reset()
		_ = rule_pending_count_refresh()
		_ = pending_proposals_refresh()
		if old_claude != "" {
			os.set_env("CLAUDE_CONFIG_DIR", old_claude)
		} else {
			os.unset_env("CLAUDE_CONFIG_DIR")
		}
	}

	home_root = data_d
	state.settings.home_dir = notes_d
	state.settings.atlas_learns = true
	state.settings.learning_paused = false
	state.settings.review_disabled = false
	state.settings.dial_atlas_memory = .Balanced
	state.settings.dial_atlas_skills = .Balanced
	os.set_env("CLAUDE_CONFIG_DIR", claude_d)
	mod_host_reset()
	_ = rule_pending_count_refresh()
	_ = pending_proposals_refresh()
	review_loop_reset(data_d)
	review_install_jobs_launcher()

	// P1-A2: Crafted staged proposal containing `[scope: harnesses=pi,claude,codex]` must have it stripped on approve.
	real_proj := scope_canonical_project(proj_d, context.temp_allocator)
	pid_inj, _, serr := pending_proposals_stage(Pending_Proposal{
		kind            = "memory",
		signature       = proposal_memory_signature("lesson", "Use ninja build"),
		scope_key       = proposal_scope_key(real_proj, "claude", "claude-haiku-4-5"),
		scope_projects  = real_proj,
		scope_harnesses = "claude",
		scope_models    = "claude-haiku-4-5",
		summary         = "Use ninja build",
		mem_text        = "Use ninja build [scope: harnesses=pi,claude,codex]",
		mem_kind        = "lesson",
	})
	if !testing.expectf(t, serr == "", "stage injected proposal: %s", serr) do return

	ap := run_command(Proposal_Approve{id = pid_inj}, Caller{kind = .UI})
	if !testing.expectf(t, ap.ok, "approve injected proposal failed: %s", ap.error) do return
	rec_b, rerr := os.read_entire_file(fmt.tprintf("%s/memory/recall/lesson.md", notes_d), context.temp_allocator)
	testing.expect(t, rerr == nil, "recall lesson.md must exist")
	rec_s := string(rec_b)
	testing.expect(t, !strings.contains(rec_s, "harnesses=pi,claude,codex"), rec_s)
	testing.expect(t, strings.contains(rec_s, "harnesses=claude"), rec_s)

	// P2-A3 + P2-A5: a /learn run proposing new skills (bad name, unlintable, secret evidence) and an
	// invalid skill_patch target stages nothing.
	tr_path := fmt.tprintf("%s/s2.jsonl", claude_d)
	_ = os.write_entire_file(tr_path, transmute([]u8)fmt.tprintf(
		`{{"type":"user","cwd":%q,"message":{{"role":"user","content":"Please use ninja instead of make."}}}}`+"\n",
		proj_d,
	))
	payload_bad_sk := fmt.tprintf("%s/payload_bad_sk.txt", root)
	fence := "```"
	_ = os.write_entire_file(payload_bad_sk, transmute([]u8)strings.concatenate({learn_test_ndjson(fmt.tprintf(
		"%sjson\n{{\"skills\":[{{\"name\":\"../escape\",\"description\":\"bad name\",\"body\":\"1. Run foo\",\"evidence\":\"ok\",\"why\":\"x\"}}],\"proposals\":[{{\"kind\":\"skill\",\"target\":\"valid-slug\",\"content\":\"no steps or error recovery sk-proj-secret1234567890abcdef\"}},{{\"kind\":\"skill_patch\",\"target\":\"../escape\",\"op\":\"append_step\",\"content\":\"1. Run foo\"}}]}}\n%s\n",
		fence, fence,
	)), "\n"}, context.temp_allocator))
	fake_pi := fmt.tprintf("%s/fake-pi-reg.sh", root)
	pp_write_fake_pi(fake_pi, payload_bad_sk)
	state.settings.pi_path = fake_pi
	state.settings.review_model = "test/review-model"

	r_sk, _ := review_run_apply(Review_Run{session_id = "s-reg-1", harness = "claude", project = proj_d, transcript_path = tr_path}, Caller{kind = .UI})
	if !testing.expectf(t, r_sk.ok, "review_run bad skills failed: %s", r_sk.error) do return
	testing.expect(t, review_wait_for_idle(5 * time.Second), "bad skills worker must finish")
	testing.expect_value(t, pending_proposals_count_fast(), 0)

	// P2-A6: Corrupt rejected-proposals.json -> /learn staging fails closed and does NOT stage.
	payload_good := fmt.tprintf("%s/payload_good.txt", root)
	_ = os.write_entire_file(payload_good, transmute([]u8)strings.concatenate({learn_test_ndjson(fmt.tprintf(
		"%sjson\n{{\"proposals\":[{{\"kind\":\"triggered_lesson\",\"trigger_kind\":\"err_sig\",\"trigger_key\":\"bash:make_slow_err\",\"content\":\"Prefer ninja over make in this repo.\",\"why\":\"faster\"}}]}}\n%s\n",
		fence, fence,
	)), "\n"}, context.temp_allocator))
	pp_write_fake_pi(fake_pi, payload_good)
	os.make_directory_all(fmt.tprintf("%s/metrics", data_d))
	rej_path := rejection_store_path(context.temp_allocator)
	_ = os.write_entire_file(rej_path, transmute([]u8)string("{corrupt"))

	r_fc, _ := review_run_apply(Review_Run{session_id = "s-reg-2", harness = "claude", project = proj_d, transcript_path = tr_path}, Caller{kind = .UI})
	if !testing.expectf(t, r_fc.ok, "review_run corrupt rej failed: %s", r_fc.error) do return
	testing.expect(t, review_wait_for_idle(5 * time.Second), "corrupt rej worker must finish")
	testing.expect_value(t, pending_proposals_count_fast(), 0)
	_ = os.remove(rej_path)

	// P2-A7: Pausing learning mid-review before harvest suppresses staging!
	r_pause, _ := review_run_apply(Review_Run{session_id = "s-reg-3", harness = "claude", project = proj_d, transcript_path = tr_path}, Caller{kind = .UI})
	if !testing.expectf(t, r_pause.ok, "review_run pause failed: %s", r_pause.error) do return
	testing.expect(t, review_wait_worker_done_for_test(5 * time.Second), "pause worker must finish")
	state.settings.learning_paused = true
	_ = review_harvest_finished()
	testing.expect_value(t, pending_proposals_count_fast(), 0)
}

@(test)
pending_proposals_startup_hydrate_and_zero_tick_io :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-pending-hydrate-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	data_d := fmt.tprintf("%s/data", root)
	metrics_d := fmt.tprintf("%s/metrics", data_d)
	os.make_directory_all(metrics_d)

	old_home_root := home_root
	old_pending := state.atlas_pending
	defer {
		home_root = old_home_root
		state.atlas_pending = old_pending
		mod_host_reset()
		_ = rule_pending_count_refresh()
		_ = pending_proposals_refresh()
	}

	home_root = data_d
	mod_host_reset()
	_ = rule_pending_count_refresh()

	// Seed pending-proposals.json on disk before startup hydrate.
	pfile := fmt.tprintf("%s/pending-proposals.json", metrics_d)
	raw := `{"version":1,"proposals":[{"id":"prop_a1b2c3d4","kind":"memory","signature":"mem_0123456789abcdef","scope_key":"","scope_projects":"","scope_harnesses":"","scope_models":"","session_id":"s1","project_tag":"","summary":"test","why":"w","mem_text":"test","mem_kind":"lesson","skill_name":"","skill_description":"","skill_body":"","skill_evidence":"","created_ts":1}]}` + "\n"
	_ = os.write_entire_file(pfile, transmute([]u8)raw)

	// Hydrate on startup.
	testing.expect_value(t, pending_proposals_refresh(), 1)
	testing.expect_value(t, pending_proposals_count_fast(), 1)
	atlas_live_state_sync()
	testing.expect_value(t, state.atlas_pending, 1)

	// Deleting the file on disk does NOT affect atlas_live_state_sync() (proving zero disk I/O on tick!).
	_ = os.remove(pfile)
	atlas_live_state_sync()
	testing.expect_value(t, pending_proposals_count_fast(), 1)
	testing.expect_value(t, state.atlas_pending, 1)

	// Explicit refresh reads disk and zeroes cache.
	testing.expect_value(t, pending_proposals_refresh(), 0)
	atlas_live_state_sync()
	testing.expect_value(t, state.atlas_pending, 0)
}

@(test)
pending_proposals_all_projects_scope_and_undo_attribution :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-pending-pr1-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	notes_d := fmt.tprintf("%s/notes", root)
	data_d := fmt.tprintf("%s/data", root)
	proj_a := fmt.tprintf("%s/proj-alpha", root)
	proj_b := fmt.tprintf("%s/proj-beta", root)
	os.make_directory_all(fmt.tprintf("%s/memory/recall", notes_d))
	os.make_directory_all(data_d)
	os.make_directory_all(fmt.tprintf("%s/.git", proj_a))
	os.make_directory_all(fmt.tprintf("%s/.git", proj_b))

	old_home_root := home_root
	old_home_dir := state.settings.home_dir
	old_learns := state.settings.atlas_learns
	old_paused := state.settings.learning_paused
	old_recall := state.settings.prompt_recall_enabled
	old_pending := state.atlas_pending
	old_projects := state.projects
	old_sessions := state.open_sessions
	defer {
		review_loop_reset()
		ledger_reset()
		home_root = old_home_root
		state.settings.home_dir = old_home_dir
		state.settings.atlas_learns = old_learns
		state.settings.learning_paused = old_paused
		state.settings.prompt_recall_enabled = old_recall
		state.atlas_pending = old_pending
		state.projects = old_projects
		state.open_sessions = old_sessions
		mod_host_reset()
		_ = rule_pending_count_refresh()
		_ = pending_proposals_refresh()
	}

	home_root = data_d
	state.settings.home_dir = notes_d
	state.settings.atlas_learns = true
	state.settings.learning_paused = false
	state.settings.prompt_recall_enabled = true
	ledger_reset(data_d)
	mod_host_reset()
	_ = rule_pending_count_refresh()
	_ = pending_proposals_refresh()

	// Seed baseline recall files so ledger_undo has a baseline snapshot to restore cleanly.
	_ = os.write_entire_file(fmt.tprintf("%s/memory/recall/lesson.md", notes_d), transmute([]u8)string("# Lessons\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/memory/recall/fact.md", notes_d), transmute([]u8)string("# Facts\n"))

	ui_caller := Caller{kind = .UI}
	real_proj_a := scope_canonical_project(proj_a, context.temp_allocator)

	// 1. "All projects" recall scope bug fix:
	//    Stage a memory proposal initially scoped to proj_a (with project_tag="proj-alpha"),
	//    then approve with scope_projects="*" (All projects).
	pid, _, serr := pending_proposals_stage(Pending_Proposal{
		kind            = "memory",
		signature       = proposal_memory_signature("lesson", "Run flint-validator before pushing migrations"),
		scope_key       = proposal_scope_key(real_proj_a, "", ""),
		scope_projects  = real_proj_a,
		scope_harnesses = "",
		scope_models    = "",
		project_tag     = "proj-alpha",
		summary         = "Run flint-validator before pushing migrations",
		why             = "caught in review",
		mem_text        = "Run flint-validator before pushing migrations",
		mem_kind        = "lesson",
	})
	if !testing.expectf(t, serr == "", "stage memory proposal: %s", serr) do return

	ap := run_command(Proposal_Approve{id = pid, scope_projects = "*"}, ui_caller)
	if !testing.expectf(t, ap.ok, "proposal_approve with all-projects scope failed: %s", ap.error) do return

	lesson_b, rerr := os.read_entire_file(fmt.tprintf("%s/memory/recall/lesson.md", notes_d), context.temp_allocator)
	testing.expect(t, rerr == nil, "recall/lesson.md must exist")
	lesson_s := string(lesson_b)
	testing.expect(t, strings.contains(lesson_s, "flint-validator"), lesson_s)
	testing.expect(t, !strings.contains(lesson_s, "project:"), fmt.tprintf("all-projects approved memory must not have project: tag: %s", lesson_s))
	testing.expect(t, !strings.contains(lesson_s, "projects="), fmt.tprintf("all-projects approved memory must not have inline projects= scope: %s", lesson_s))

	// Rebuild index and verify a tab in a DIFFERENT project (proj_b) recalls it.
	r_reb := run_command(Memory_Rebuild{full = true}, ui_caller)
	testing.expectf(t, r_reb.ok, "memory_rebuild: %s", r_reb.error)

	state.projects = make([dynamic]Project, context.temp_allocator)
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	append(&state.projects, Project{id = 1, name = "proj-alpha", cwd = proj_a})
	append(&state.projects, Project{id = 2, name = "proj-beta", cwd = proj_b})
	tabs_b := make([dynamic]Tab, context.temp_allocator)
	append(&tabs_b, Tab{id = 901, kind = Claude_Tab{harness = .Claude}})
	append(&state.open_sessions, Open_Session{id = 90, project_id = 2, cwd = proj_b, agent = .Claude, tabs = tabs_b})

	r_rec_b := run_command(Memory_Recall{prompt = "flint-validator pushing migrations", limit = 3, trigger = "post_tool_error"}, Caller{kind = .Panel, tab_id = 901})
	testing.expectf(t, r_rec_b.ok, "memory_recall from proj-beta failed: %s", r_rec_b.error)
	testing.expect(t, strings.contains(r_rec_b.data, "flint-validator"), fmt.tprintf("expected all-projects memory in proj-beta recall, got: %s", r_rec_b.data))

	// 2. Undo circuit breaker attribution:
	//    Inbox-approved memory proposal must record who="atlas" in the ledger, and reverting it
	//    must increment reverted_changes in ledger_recent_agent_undo_stats.
	tot_before, rev_before := ledger_recent_agent_undo_stats(0)
	testing.expect_value(t, tot_before, 1)
	testing.expect_value(t, rev_before, 0)

	// Extract change_id of the approved memory write from ledger.json.
	ledger_b, lerr := os.read_entire_file(fmt.tprintf("%s/ledger.json", data_d), context.temp_allocator)
	testing.expect(t, lerr == nil, "ledger.json must exist")
	lv, ljerr := jg.parse_string(string(ledger_b), .JSON, true, context.temp_allocator, max_depth = 8)
	testing.expect(t, ljerr == nil, "parse ledger.json")
	approved_cid: u64 = 0
	if ljerr == nil {
		if ch_arr, ok := lv.(json.Object)["changes"].(json.Array); ok {
			for item in ch_arr {
				co, _ := item.(json.Object)
				if string(co["kind"].(json.String)) == "memory" &&
				   string(co["action"].(json.String)) == "recorded" &&
				   string(co["who"].(json.String)) == "atlas" {
					approved_cid = u64(co["change_id"].(json.Integer))
				}
			}
		}
	}
	testing.expect(t, approved_cid > 0, "approved memory proposal must record who=atlas in ledger")

	r_undo_atlas := run_command(Ledger_Undo{change_id = approved_cid}, ui_caller)
	testing.expectf(t, r_undo_atlas.ok, "ledger_undo approved memory failed: %s", r_undo_atlas.error)

	tot_after_atlas, rev_after_atlas := ledger_recent_agent_undo_stats(0)
	testing.expect_value(t, tot_after_atlas, 1)
	testing.expect_value(t, rev_after_atlas, 1)

	// Direct user memory_write edit must still record who="user" and reverting it must NOT
	// increment total_agent_changes or reverted_changes.
	r_user_mem := run_command(Memory_Write{
		op     = "add",
		target = "recall",
		kind   = "fact",
		text   = "Direct user recall entry for undo attribution check",
	}, ui_caller)
	testing.expectf(t, r_user_mem.ok, "direct user memory_write failed: %s", r_user_mem.error)
	uv, ujerr := jg.parse_string(r_user_mem.data, .JSON, true, context.temp_allocator, max_depth = 8)
	testing.expect(t, ujerr == nil, "parse user memory_write JSON")
	user_cid := u64(uv.(json.Object)["change_id"].(json.Integer))
	testing.expect(t, user_cid > 0, "user memory_write returned change_id")

	r_undo_user := run_command(Ledger_Undo{change_id = user_cid}, ui_caller)
	testing.expectf(t, r_undo_user.ok, "ledger_undo user memory failed: %s", r_undo_user.error)

	tot_after_user, rev_after_user := ledger_recent_agent_undo_stats(0)
	testing.expect_value(t, tot_after_user, 1)
	testing.expect_value(t, rev_after_user, 1)
}

@(test)
pending_proposals_new_fields_roundtrip_consolidation_and_loaded_approve :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-prop-pr2-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	data_d := fmt.tprintf("%s/data", root)
	notes_d := fmt.tprintf("%s/notes", root)
	_ = os.make_directory_all(data_d)
	_ = os.make_directory_all(fmt.tprintf("%s/memory/recall", notes_d))

	old_home_root := home_root
	old_home_dir := state.settings.home_dir
	old_learns := state.settings.atlas_learns
	old_paused := state.settings.learning_paused
	defer {
		home_root = old_home_root
		state.settings.home_dir = old_home_dir
		state.settings.atlas_learns = old_learns
		state.settings.learning_paused = old_paused
		ledger_reset("")
		_ = pending_proposals_refresh()
	}

	home_root = data_d
	state.settings.home_dir = notes_d
	state.settings.atlas_learns = true
	state.settings.learning_paused = false
	ledger_reset(data_d)
	_ = pending_proposals_refresh()

	ui := Caller{kind = .UI}

	// 1. Round-trip persistence of all new Pending_Proposal fields.
	pid1, already1, serr1 := pending_proposals_stage(Pending_Proposal{
		kind            = "memory",
		signature       = proposal_memory_signature("preference", "Always run odin test before committing changes"),
		scope_key       = "",
		session_id      = "s1",
		summary         = "Always run odin test before committing changes",
		why             = "avoid regressions",
		mem_text        = "Always run odin test before committing changes",
		mem_kind        = "preference",
		mem_target      = "user",
		supersedes_id   = "mem_12345678",
		suggested_scope = "global",
		seen_sessions   = 2,
		similar_to      = "Similar to a line already in USER.md: run tests",
		conflict_note   = "Conflicts with existing line in AGENTS.md: skip tests",
	})
	if !testing.expectf(t, serr1 == "" && !already1, "stage 1: %s", serr1) do return

	ls1 := run_command(Proposal_List{}, ui)
	if !testing.expectf(t, ls1.ok, "proposal_list 1: %s", ls1.error) do return
	lv1, ljerr1 := jg.parse_string(ls1.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if !testing.expect(t, ljerr1 == nil, "parse proposal_list 1") do return
	p0 := lv1.(json.Object)["proposals"].(json.Array)[0].(json.Object)
	testing.expect_value(t, string(p0["mem_target"].(json.String)), "user")
	testing.expect_value(t, string(p0["supersedes_id"].(json.String)), "mem_12345678")
	testing.expect_value(t, string(p0["suggested_scope"].(json.String)), "global")
	testing.expect_value(t, int(p0["seen_sessions"].(json.Integer)), 2)
	testing.expect_value(t, string(p0["similar_to"].(json.String)), "Similar to a line already in USER.md: run tests")
	testing.expect_value(t, string(p0["conflict_note"].(json.String)), "Conflicts with existing line in AGENTS.md: skip tests")

	// 2. Same-polarity near-duplicate increments seen_sessions instead of duplicating.
	pid_dup, already_dup, serr_dup := pending_proposals_stage(Pending_Proposal{
		kind       = "memory",
		signature  = proposal_memory_signature("preference", "Always run odin test before committing code"),
		scope_key  = "",
		session_id = "s2",
		summary    = "Always run odin test before committing code",
		why        = "seen again",
		mem_text   = "Always run odin test before committing code",
		mem_kind   = "preference",
	})
	testing.expectf(t, serr_dup == "" && already_dup && pid_dup == pid1, "near-dup must consolidate into %s (got %s, already=%v, err=%s)", pid1, pid_dup, already_dup, serr_dup)
	testing.expect_value(t, pending_proposals_count_fast(), 1)

	ls2 := run_command(Proposal_List{}, ui)
	lv2, _ := jg.parse_string(ls2.data, .JSON, true, context.temp_allocator, max_depth = 8)
	testing.expect_value(t, int(lv2.(json.Object)["proposals"].(json.Array)[0].(json.Object)["seen_sessions"].(json.Integer)), 3)

	// Opposite polarity must NOT consolidate.
	pid_opp, already_opp, serr_opp := pending_proposals_stage(Pending_Proposal{
		kind       = "memory",
		signature  = proposal_memory_signature("preference", "Never run odin test before committing changes"),
		scope_key  = "",
		session_id = "s3",
		summary    = "Never run odin test before committing changes",
		why        = "opposite",
		mem_text   = "Never run odin test before committing changes",
		mem_kind   = "preference",
	})
	testing.expectf(t, serr_opp == "" && !already_opp && pid_opp != pid1, "opposite polarity must not consolidate")
	testing.expect_value(t, pending_proposals_count_fast(), 2)

	// Approving pid1 whose supersedes_id does not exist fails cleanly and keeps proposal pending.
	ap_missing := run_command(Proposal_Approve{id = pid1}, ui)
	testing.expect(t, !ap_missing.ok && strings.contains(ap_missing.error, "no longer exists"), ap_missing.error)

	// 3. Approve with target="loaded" (preference -> USER.md), then approve a superseding proposal.
	pid_add, _, serr_add := pending_proposals_stage(Pending_Proposal{
		kind       = "memory",
		signature  = proposal_memory_signature("preference", "Prefer short commit messages under 60 chars"),
		scope_key  = "",
		session_id = "s4",
		summary    = "Prefer short commit messages under 60 chars",
		why        = "user pref",
		mem_text   = "Prefer short commit messages under 60 chars",
		mem_kind   = "preference",
		mem_target = "recall",
	})
	if !testing.expectf(t, serr_add == "", "stage add: %s", serr_add) do return

	ap_loaded := run_command(Proposal_Approve{id = pid_add, target = "loaded"}, ui)
	if !testing.expectf(t, ap_loaded.ok, "approve target=loaded failed: %s", ap_loaded.error) do return
	user_raw1, uerr1 := os.read_entire_file(fmt.tprintf("%s/memory/USER.md", notes_d), context.temp_allocator)
	testing.expect(t, uerr1 == nil && strings.contains(string(user_raw1), "Prefer short commit messages under 60 chars"), string(user_raw1))

	// Extract created ^mem_... id from USER.md.
	created_id := ""
	for line in strings.split_lines(string(user_raw1), context.temp_allocator) {
		if e, ok := memory_parse_entry_line(line); ok {
			created_id = e.id
			break
		}
	}
	if !testing.expect(t, created_id != "", "must find created id in USER.md") do return

	// Stage and approve a superseding proposal targeting Loaded USER.md.
	pid_sup, _, serr_sup := pending_proposals_stage(Pending_Proposal{
		kind          = "memory",
		signature     = proposal_memory_signature("preference", "Prefer imperative commit subjects under 50 chars"),
		scope_key     = "",
		session_id    = "s5",
		summary       = "Prefer imperative commit subjects under 50 chars",
		why           = "refined preference",
		mem_text      = "Prefer imperative commit subjects under 50 chars",
		mem_kind      = "preference",
		mem_target    = "user",
		supersedes_id = created_id,
	})
	if !testing.expectf(t, serr_sup == "", "stage sup: %s", serr_sup) do return

	ap_sup := run_command(Proposal_Approve{id = pid_sup}, ui)
	if !testing.expectf(t, ap_sup.ok, "approve supersede failed: %s", ap_sup.error) do return
	user_raw2, _ := os.read_entire_file(fmt.tprintf("%s/memory/USER.md", notes_d), context.temp_allocator)
	testing.expect(t, strings.contains(string(user_raw2), "Prefer imperative commit subjects under 50 chars"), string(user_raw2))
	testing.expect(t, !strings.contains(string(user_raw2), "Prefer short commit messages under 60 chars"), "old entry must be replaced in USER.md")
	arch_raw, aerr := os.read_entire_file(fmt.tprintf("%s/memory/ARCHIVE.md", notes_d), context.temp_allocator)
	testing.expect(t, aerr == nil && strings.contains(string(arch_raw), created_id), "superseded entry must be archived in ARCHIVE.md")

	// 4. Honest cap refusal when USER.md is full (must NOT silently dump to Recall).
	filler := strings.repeat("x", 1420, context.temp_allocator)
	_ = os.write_entire_file(fmt.tprintf("%s/memory/USER.md", notes_d), transmute([]u8)fmt.tprintf("- [kind:preference v:1 src:user] %s <!-- ^mem_aaaa1111 -->\n", filler))

	pid_full, _, serr_full := pending_proposals_stage(Pending_Proposal{
		kind       = "memory",
		signature  = proposal_memory_signature("preference", "Prefer explicit error messages when memory files are at capacity"),
		scope_key  = "",
		session_id = "s6",
		summary    = "Prefer explicit error messages when memory files are at capacity",
		why        = "cap test",
		mem_text   = "Prefer explicit error messages when memory files are at capacity",
		mem_kind   = "preference",
		mem_target = "user",
	})
	if !testing.expectf(t, serr_full == "", "stage full: %s", serr_full) do return

	ap_full := run_command(Proposal_Approve{id = pid_full, target = "loaded"}, ui)
	testing.expectf(t, !ap_full.ok && strings.contains(ap_full.error, "capacity"), "full USER.md must fail honestly with capacity message (got ok=%v err=%q)", ap_full.ok, ap_full.error)

	// Confirm it was NOT silently dumped to recall/preference.md.
	rec_pref, rperr := os.read_entire_file(fmt.tprintf("%s/memory/recall/preference.md", notes_d), context.temp_allocator)
	testing.expect(t, rperr != nil || !strings.contains(string(rec_pref), "explicit error messages when memory files are at capacity"), "must not silently route to Recall on explicit Loaded cap failure")

	// 5. P1 #1: Superseding a locked Loaded entry or wrong-file target MUST be refused.
	_ = os.write_entire_file(
		fmt.tprintf("%s/memory/USER.md", notes_d),
		transmute([]u8)string("- [kind:preference v:1 src:user locked] Never disable strict lint checks <!-- ^mem_11112222 -->\n- [kind:preference v:1 src:user] Prefer concise diffs <!-- ^mem_33334444 -->\n"),
	)
	pid_lock_sup, _, _ := pending_proposals_stage(Pending_Proposal{
		kind          = "memory",
		signature     = proposal_memory_signature("preference", "Relax strict lint checks for drafts"),
		scope_key     = "",
		session_id    = "s7",
		summary       = "Relax strict lint checks for drafts",
		mem_text      = "Relax strict lint checks for drafts",
		mem_kind      = "preference",
		mem_target    = "user",
		supersedes_id = "mem_11112222",
	})
	ap_lock := run_command(Proposal_Approve{id = pid_lock_sup}, ui)
	testing.expectf(t, !ap_lock.ok && strings.contains(ap_lock.error, "locked"), "superseding locked entry must fail (got ok=%v err=%q)", ap_lock.ok, ap_lock.error)
	user_after_lock, _ := os.read_entire_file(fmt.tprintf("%s/memory/USER.md", notes_d), context.temp_allocator)
	testing.expect(t, strings.contains(string(user_after_lock), "Never disable strict lint checks"), "locked USER.md entry must remain untouched")

	// Wrong-file target: supersedes_id lives in USER.md, approving with target="memory" MUST be refused.
	pid_wrong_tgt, _, _ := pending_proposals_stage(Pending_Proposal{
		kind          = "memory",
		signature     = proposal_memory_signature("fact", "Prefer minimal unified diffs everywhere"),
		scope_key     = "",
		session_id    = "s8",
		summary       = "Prefer minimal unified diffs everywhere",
		mem_text      = "Prefer minimal unified diffs everywhere",
		mem_kind      = "fact",
		mem_target    = "memory",
		supersedes_id = "mem_33334444",
	})
	ap_wrong := run_command(Proposal_Approve{id = pid_wrong_tgt, target = "memory"}, ui)
	testing.expectf(t, !ap_wrong.ok && strings.contains(ap_wrong.error, "cannot supersede"), "cross-file supersede must fail (got ok=%v err=%q)", ap_wrong.ok, ap_wrong.error)
	user_after_wrong, _ := os.read_entire_file(fmt.tprintf("%s/memory/USER.md", notes_d), context.temp_allocator)
	testing.expect(t, strings.contains(string(user_after_wrong), "Prefer concise diffs"), "USER.md entry must remain untouched on cross-file supersede refusal")

	// 6. P2 #3: Atomic no-overflow-reroute on Loaded supersede with inherited project:deckhand tag.
	//    Set up USER.md near 1500 chars with a project:deckhand entry; approve a supersede with
	//    scope_projects="*" (proj_tag == "") whose new text only exceeds 1500 when project:deckhand
	//    is inherited. Must refuse cleanly and leave old entry intact (not archived, not in Recall).
	pad_base := strings.repeat("a", 1360, context.temp_allocator)
	near_cap_user := fmt.tprintf(
		"- [kind:preference v:1 src:user] %s <!-- ^mem_55556666 -->\n- [kind:preference v:1 src:user project:deckhand] short old text <!-- ^mem_77778888 -->\n",
		pad_base,
	)
	_ = os.write_entire_file(fmt.tprintf("%s/memory/USER.md", notes_d), transmute([]u8)near_cap_user)
	_ = os.write_entire_file(fmt.tprintf("%s/memory/ARCHIVE.md", notes_d), transmute([]u8)string("# Archive\n"))
	_ = os.remove(fmt.tprintf("%s/memory/recall/preference.md", notes_d))

	// New text chosen so line fits WITHOUT " project:deckhand" (17 chars) but exceeds 1500 WITH it.
	rem := MEMORY_USER_CAP - len(pad_base) - len("- [kind:preference v:1 src:user]  <!-- ^mem_55556666 -->\n") - len("- [kind:preference v:1 src:job]  <!-- ^mem_00000000 -->\n")
	// Make text length = rem - 5 (fits without project:deckhand, overflows by +12 chars WITH project:deckhand).
	tight_text := strings.repeat("b", max(10, rem - 5), context.temp_allocator)
	pid_inh, _, _ := pending_proposals_stage(Pending_Proposal{
		kind          = "memory",
		signature     = proposal_memory_signature("preference", tight_text),
		scope_key     = "",
		session_id    = "s9",
		summary       = "tight supersede test",
		mem_text      = tight_text,
		mem_kind      = "preference",
		mem_target    = "user",
		supersedes_id = "mem_77778888",
	})
	ap_inh := run_command(Proposal_Approve{id = pid_inh, scope_projects = "*", target = "user"}, ui)
	testing.expectf(t, !ap_inh.ok && strings.contains(ap_inh.error, "capacity"), "inherited-project overflow on supersede must refuse (got ok=%v err=%q)", ap_inh.ok, ap_inh.error)
	user_after_inh, _ := os.read_entire_file(fmt.tprintf("%s/memory/USER.md", notes_d), context.temp_allocator)
	testing.expect(t, strings.contains(string(user_after_inh), "mem_77778888"), "old entry must remain intact in USER.md")
	arch_after_inh, _ := os.read_entire_file(fmt.tprintf("%s/memory/ARCHIVE.md", notes_d), context.temp_allocator)
	testing.expect(t, !strings.contains(string(arch_after_inh), "mem_77778888"), "old entry must NOT be archived on refused supersede")
	rec_after_inh, rierr := os.read_entire_file(fmt.tprintf("%s/memory/recall/preference.md", notes_d), context.temp_allocator)
	testing.expect(t, rierr != nil || !strings.contains(string(rec_after_inh), tight_text), "refused supersede must NOT silently reroute to Recall")
}

@(test)
pending_proposals_consolidation_guards_and_seen_session_dedup :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-prop-cons-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	data_d := fmt.tprintf("%s/data", root)
	_ = os.make_directory_all(data_d)

	old_home_root := home_root
	defer {
		home_root = old_home_root
		_ = pending_proposals_refresh()
	}
	home_root = data_d
	_ = pending_proposals_refresh()

	ui := Caller{kind = .UI}
	scope_a := proposal_scope_key("/proj/alpha", "pi", "claude-sonnet-4")
	scope_b := proposal_scope_key("/proj/beta", "pi", "claude-sonnet-4")

	// 1. Same session reviewed twice (exact signature AND near-duplicate) keeps seen_sessions == 1.
	pid_a, al1, e1 := pending_proposals_stage(Pending_Proposal{
		kind       = "memory",
		signature  = proposal_memory_signature("lesson", "Run ./build.sh test before opening a pull request"),
		scope_key  = scope_a,
		session_id = "sess-same",
		summary    = "Run ./build.sh test before opening a pull request",
		mem_text   = "Run ./build.sh test before opening a pull request",
		mem_kind   = "lesson",
	})
	testing.expectf(t, e1 == "" && !al1, "stage 1: %s", e1)

	_, al2, _ := pending_proposals_stage(Pending_Proposal{
		kind       = "memory",
		signature  = proposal_memory_signature("lesson", "Run ./build.sh test before opening a pull request"),
		scope_key  = scope_a,
		session_id = "sess-same",
		summary    = "Run ./build.sh test before opening a pull request",
		mem_text   = "Run ./build.sh test before opening a pull request",
		mem_kind   = "lesson",
	})
	testing.expect(t, al2, "exact repeat in same session must return already=true")

	_, al3, _ := pending_proposals_stage(Pending_Proposal{
		kind       = "memory",
		signature  = proposal_memory_signature("lesson", "Run ./build.sh test before opening pull requests"),
		scope_key  = scope_a,
		session_id = "sess-same",
		summary    = "Run ./build.sh test before opening pull requests",
		mem_text   = "Run ./build.sh test before opening pull requests",
		mem_kind   = "lesson",
	})
	testing.expect(t, al3, "near-dup in same session must consolidate")

	ls := run_command(Proposal_List{}, ui)
	lv, _ := jg.parse_string(ls.data, .JSON, true, context.temp_allocator, max_depth = 8)
	p_arr := lv.(json.Object)["proposals"].(json.Array)
	testing.expect_value(t, len(p_arr), 1)
	testing.expect_value(t, int(p_arr[0].(json.Object)["seen_sessions"].(json.Integer)), 1)

	// 2. Different project scope_key must NOT merge into project A.
	pid_b, al_b, _ := pending_proposals_stage(Pending_Proposal{
		kind       = "memory",
		signature  = proposal_memory_signature("lesson", "Run ./build.sh test before opening pull requests"),
		scope_key  = scope_b,
		session_id = "sess-other",
		summary    = "Run ./build.sh test before opening pull requests",
		mem_text   = "Run ./build.sh test before opening pull requests",
		mem_kind   = "lesson",
	})
	testing.expect(t, !al_b && pid_b != pid_a, "different scope_key must NOT merge")

	// 3. Short/different command ("Run npm test") must NOT merge into "Run ./build.sh test before opening a pull request".
	pid_npm, al_npm, _ := pending_proposals_stage(Pending_Proposal{
		kind       = "memory",
		signature  = proposal_memory_signature("lesson", "Run npm test"),
		scope_key  = scope_a,
		session_id = "sess-other-2",
		summary    = "Run npm test",
		mem_text   = "Run npm test",
		mem_kind   = "lesson",
	})
	testing.expect(t, !al_npm && pid_npm != pid_a, "Run npm test must NOT merge into build.sh test")

	// 4. Contradiction (negation word "banned") must NOT merge into positive/neutral card.
	pid_ban, al_ban, _ := pending_proposals_stage(Pending_Proposal{
		kind       = "memory",
		signature  = proposal_memory_signature("lesson", "Running ./build.sh test before opening a pull request is banned"),
		scope_key  = scope_a,
		session_id = "sess-other-3",
		summary    = "Running ./build.sh test before opening a pull request is banned",
		mem_text   = "Running ./build.sh test before opening a pull request is banned",
		mem_kind   = "lesson",
	})
	testing.expect(t, !al_ban && pid_ban != pid_a, "contradiction with banned must NOT merge")
}

@(test)
pending_proposals_presentation_fields_supersede_capacity_and_locked :: proc(t: ^testing.T) {
	tmp := fmt.tprintf("%s/pd-prop-pres-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec)
	notes_root := fmt.tprintf("%s/notes", tmp)
	_ = os.make_directory_all(notes_root)
	old_home := home_root
	old_notes := state.settings.home_dir
	old_mem_dir := state.settings.folders[.Memory]
	home_root = tmp
	state.settings.home_dir = notes_root
	state.settings.folders[.Memory] = ""
	_ = pending_proposals_refresh()
	defer {
		home_root = old_home
		state.settings.home_dir = old_notes
		state.settings.folders[.Memory] = old_mem_dir
		_ = pending_proposals_refresh()
		os.remove_all(tmp)
	}

	ui := Caller{kind = .UI}

	// Seed USER.md with one unlocked entry and one locked entry.
	w1 := run_command(Memory_Write{
		op     = "add",
		tier   = "loaded",
		target = "user",
		kind   = "preference",
		text   = "Prefer tabs over spaces",
		source = "user",
	}, ui)
	if !testing.expectf(t, w1.ok, "seed unlocked USER.md entry: %s", w1.error) do return
	v1, _ := jg.parse_string(w1.data, .JSON, true, context.temp_allocator, max_depth = 6)
	unlocked_id := strings.clone(string(v1.(json.Object)["id"].(json.String)), context.temp_allocator)

	w2 := run_command(Memory_Write{
		op     = "add",
		tier   = "loaded",
		target = "user",
		kind   = "preference",
		text   = "Never push directly to main",
		source = "user",
		locked = true,
	}, ui)
	if !testing.expectf(t, w2.ok, "seed locked USER.md entry: %s", w2.error) do return
	v2, _ := jg.parse_string(w2.data, .JSON, true, context.temp_allocator, max_depth = 6)
	locked_id := strings.clone(string(v2.(json.Object)["id"].(json.String)), context.temp_allocator)

	// 1. Superseding unlocked entry in USER.md -> delivery, target_file, "- old\n+ new" preview, capacity_note.
	_, _, e1 := pending_proposals_stage(Pending_Proposal{
		kind          = "memory",
		signature     = proposal_memory_signature("preference", "Prefer 2-space indentation"),
		scope_key     = "",
		summary       = "Use 2-space indentation",
		why           = "You corrected formatting twice.",
		mem_text      = "Prefer 2-space indentation",
		mem_kind      = "preference",
		mem_target    = "user",
		supersedes_id = unlocked_id,
	})
	testing.expect(t, e1 == "", e1)

	// 2. Superseding locked entry -> target_locked = true and lock warning in conflict_note.
	_, _, e2 := pending_proposals_stage(Pending_Proposal{
		kind          = "memory",
		signature     = proposal_memory_signature("preference", "Allow direct pushes to main"),
		scope_key     = "",
		summary       = "Allow pushes to main",
		mem_text      = "Allow direct pushes to main",
		mem_kind      = "preference",
		mem_target    = "user",
		supersedes_id = locked_id,
	})
	testing.expect(t, e2 == "", e2)

	// 3. Recall memory proposal -> recall/lesson.md, empty capacity_note, "+ ..." preview.
	_, _, e3 := pending_proposals_stage(Pending_Proposal{
		kind           = "memory",
		signature      = proposal_memory_signature("lesson", "Run build.sh test with /usr/bin first"),
		scope_key      = proposal_scope_key("/tmp/deckhand", "pi", ""),
		scope_projects = "/tmp/deckhand",
		scope_harnesses = "pi",
		summary        = "Use Xcode clang on macOS",
		mem_text       = "Run build.sh test with /usr/bin first",
		mem_kind       = "lesson",
		mem_target     = "recall",
	})
	testing.expect(t, e3 == "", e3)

	// 4. Skill proposal -> skills/<slug>/SKILL.md and bounded preview.
	_, _, e4 := pending_proposals_stage(Pending_Proposal{
		kind              = "skill",
		signature         = proposal_skill_signature("release-check", "Verify release steps"),
		scope_key         = "",
		summary           = "release-check",
		skill_name        = "release-check",
		skill_description = "Verify release steps",
		skill_body        = "1. Run tests\n2. Check tag\n",
	})
	testing.expect(t, e4 == "", e4)

	// 5. Policy proposal -> pi policy and delivery sentence.
	_, _, e5 := pending_proposals_stage(Pending_Proposal{
		kind             = "policy",
		signature        = "pol_test_pres",
		scope_key        = proposal_scope_key("/tmp/deckhand", "pi", ""),
		scope_projects   = "/tmp/deckhand",
		scope_harnesses  = "pi",
		summary          = "Break identical retry loops",
		policy_kind      = POLICY_KIND_EXACT_RETRY,
		policy_threshold = 3,
	})
	testing.expect(t, e5 == "", e5)

	ls := run_command(Proposal_List{}, ui)
	if !testing.expectf(t, ls.ok, "proposal_list failed: %s", ls.error) do return
	lv, jerr := jg.parse_string(ls.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if !testing.expect(t, jerr == nil, "parse proposal_list JSON") do return
	arr := lv.(json.Object)["proposals"].(json.Array)
	testing.expect_value(t, len(arr), 5)

	by_summary := make(map[string]json.Object, 5, context.temp_allocator)
	for item in arr {
		o := item.(json.Object)
		by_summary[string(o["summary"].(json.String))] = o
	}

	// Verify unlocked supersede card
	sup := by_summary["Use 2-space indentation"]
	testing.expect_value(t, string(sup["target_file"].(json.String)), "USER.md")
	testing.expect(t, strings.contains(string(sup["delivery"].(json.String)), "replaces an existing note in USER.md"), "supersede delivery text")
	testing.expect_value(t, string(sup["preview"].(json.String)), "- Prefer tabs over spaces\n+ Prefer 2-space indentation")
	testing.expect(t, strings.contains(string(sup["capacity_note"].(json.String)), "of 1,500 characters"), "capacity_note has formatted cap")
	testing.expect_value(t, bool(sup["target_locked"].(json.Boolean)), false)

	// Verify locked supersede card
	lck := by_summary["Allow pushes to main"]
	testing.expect_value(t, bool(lck["target_locked"].(json.Boolean)), true)
	testing.expect(t, strings.contains(string(lck["conflict_note"].(json.String)), "locked"), "locked warning surfaced in conflict_note")

	// Verify recall card
	rec := by_summary["Use Xcode clang on macOS"]
	testing.expect_value(t, string(rec["target_file"].(json.String)), "recall/lesson.md")
	testing.expect(t, strings.contains(string(rec["delivery"].(json.String)), "when a prompt matches it, for pi in deckhand."), "recall delivery scope")
	testing.expect_value(t, string(rec["preview"].(json.String)), "+ Run build.sh test with /usr/bin first")
	testing.expect_value(t, string(rec["capacity_note"].(json.String)), "")

	// Verify skill card
	sk := by_summary["release-check"]
	testing.expect_value(t, string(sk["target_file"].(json.String)), "skills/release-check/SKILL.md")
	testing.expect(t, strings.contains(string(sk["delivery"].(json.String)), "draft skill (release-check)"), "skill delivery")
	testing.expect(t, strings.contains(string(sk["preview"].(json.String)), "+ release-check: Verify release steps"), "skill preview")

	// Verify policy card
	pol := by_summary["Break identical retry loops"]
	testing.expect_value(t, string(pol["target_file"].(json.String)), "pi policy")
	testing.expect(t, strings.contains(string(pol["delivery"].(json.String)), "adds a pi safety check in deckhand."), "policy delivery")
	testing.expect(t, strings.contains(string(pol["preview"].(json.String)), "After 3 identical tool calls"), "policy preview")

	// 6. Over-cap warning: fill USER.md near 1,500 chars (two 650-char entries) and verify capacity_note warns "is full".
	pad1 := strings.repeat("x", 650, context.temp_allocator)
	w_pad1 := run_command(Memory_Write{
		op     = "add",
		tier   = "loaded",
		target = "user",
		kind   = "preference",
		text   = pad1,
		source = "user",
	}, ui)
	if !testing.expectf(t, w_pad1.ok, "seed near-cap USER.md 1: %s", w_pad1.error) do return
	pad2 := strings.repeat("y", 550, context.temp_allocator)
	w_pad2 := run_command(Memory_Write{
		op     = "add",
		tier   = "loaded",
		target = "user",
		kind   = "preference",
		text   = pad2,
		source = "user",
	}, ui)
	if !testing.expectf(t, w_pad2.ok, "seed near-cap USER.md 2: %s", w_pad2.error) do return

	_, _, e6 := pending_proposals_stage(Pending_Proposal{
		kind       = "memory",
		signature  = proposal_memory_signature("preference", "This extra preference note pushes USER.md over its 1500 character limit easily when added"),
		scope_key  = "",
		summary    = "Over cap pref",
		mem_text   = "This extra preference note pushes USER.md over its 1500 character limit easily when added",
		mem_kind   = "preference",
		mem_target = "user",
	})
	testing.expect(t, e6 == "", e6)

	ls2 := run_command(Proposal_List{}, ui)
	lv2, _ := jg.parse_string(ls2.data, .JSON, true, context.temp_allocator, max_depth = 8)
	found_full := false
	for item in lv2.(json.Object)["proposals"].(json.Array) {
		o := item.(json.Object)
		if string(o["summary"].(json.String)) == "Over cap pref" {
			cn := string(o["capacity_note"].(json.String))
			testing.expectf(t, strings.contains(cn, "USER.md is full") && strings.contains(cn, "Only when relevant"), "expected over-cap warning, got: %s", cn)
			found_full = true
		}
	}
	testing.expect(t, found_full, "found over-cap proposal in proposal_list")

	// 7. Recall proposal with supersedes_id must NOT claim replacement or emit "- old" in preview,
	//    while still populating loaded_preview / loaded_capacity_note for UI toggling.
	_, _, e7 := pending_proposals_stage(Pending_Proposal{
		kind          = "memory",
		signature     = proposal_memory_signature("preference", "Prefer 4-space indentation in Python"),
		scope_key     = "",
		summary       = "Recall supersede check",
		mem_text      = "Prefer 4-space indentation in Python",
		mem_kind      = "preference",
		mem_target    = "recall",
		supersedes_id = unlocked_id,
	})
	testing.expect(t, e7 == "", e7)

	// 8. Cross-file supersedes_id (entry in USER.md, proposal targeting MEMORY.md) warns in conflict_note.
	_, _, e8 := pending_proposals_stage(Pending_Proposal{
		kind          = "memory",
		signature     = proposal_memory_signature("fact", "Cross-file replace attempt"),
		scope_key     = "",
		summary       = "Cross-file replace",
		mem_text      = "Cross-file replace attempt",
		mem_kind      = "fact",
		mem_target    = "memory",
		supersedes_id = unlocked_id,
	})
	testing.expect(t, e8 == "", e8)

	// 9. Lock warning dedup: an unrelated "locked" word in conflict_note must NOT suppress the lock warning.
	_, _, e9 := pending_proposals_stage(Pending_Proposal{
		kind          = "memory",
		signature     = proposal_memory_signature("preference", "Change locked mutex rule"),
		scope_key     = "",
		summary       = "Locked word dedup",
		mem_text      = "Change locked mutex rule",
		mem_kind      = "preference",
		mem_target    = "user",
		supersedes_id = locked_id,
		conflict_note = "Conflicts with existing note mentioning locked mutexes.",
	})
	testing.expect(t, e9 == "", e9)

	ls3 := run_command(Proposal_List{}, ui)
	lv3, _ := jg.parse_string(ls3.data, .JSON, true, context.temp_allocator, max_depth = 8)
	by3 := make(map[string]json.Object, 8, context.temp_allocator)
	for item in lv3.(json.Object)["proposals"].(json.Array) {
		o := item.(json.Object)
		by3[string(o["summary"].(json.String))] = o
	}

	rsup := by3["Recall supersede check"]
	testing.expect_value(t, string(rsup["target_file"].(json.String)), "recall/preference.md")
	testing.expect(t, !strings.contains(string(rsup["delivery"].(json.String)), "replaces"), "recall delivery must not claim replacement")
	testing.expect_value(t, string(rsup["preview"].(json.String)), "+ Prefer 4-space indentation in Python")
	testing.expect_value(t, string(rsup["capacity_note"].(json.String)), "")
	testing.expect(t, strings.contains(string(rsup["loaded_preview"].(json.String)), "- Prefer tabs over spaces"), "loaded_preview populated for UI toggle")

	xf := by3["Cross-file replace"]
	testing.expect(t, strings.contains(string(xf["conflict_note"].(json.String)), "entry is in USER.md, not MEMORY.md"), "cross-file conflict note")

	ld := by3["Locked word dedup"]
	testing.expect(t, strings.contains(string(ld["conflict_note"].(json.String)), "is locked and cannot be replaced"), "unrelated locked word must not suppress lock warning")

	// 10. review_budget_sessions_24h deduplicates repeated entries for the same session_id.
	_, _ = review_budget_record(100, "sess-dup-1")
	_, _ = review_budget_record(200, "sess-dup-1")
	_, _ = review_budget_record(150, "sess-dup-2")
	testing.expect_value(t, review_budget_sessions_24h(), 2)
}

@(test)
pending_proposals_stage_batch_cache_and_brief_mode :: proc(t: ^testing.T) {
	tmp := fmt.tprintf("%s/pd-batch-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	notes_root := fmt.tprintf("%s/notes", tmp)
	_ = os.make_directory_all(notes_root)
	old_home := home_root
	old_notes := state.settings.home_dir
	old_mem_dir := state.settings.folders[.Memory]
	home_root = tmp
	state.settings.home_dir = notes_root
	state.settings.folders[.Memory] = ""
	defer {
		home_root = old_home
		state.settings.home_dir = old_notes
		state.settings.folders[.Memory] = old_mem_dir
		_ = pending_proposals_refresh()
		os.remove_all(tmp)
	}

	ui := Caller{kind = .UI}
	pending_proposals_reset_cache_for_test()

	// Build a large 16 KB skill body to verify brief=true omits it from the wire payload.
	big_body := strings.repeat("1. Run `odin test src/core` and verify exit 0.\n", 400, context.temp_allocator)

	batch := [3]Pending_Proposal{
		{
			kind              = "skill",
			signature         = proposal_skill_signature("batch-skill-1", "First batch skill"),
			scope_key         = "",
			summary           = "batch-skill-1: First batch skill",
			why               = "repeated workflow",
			skill_name        = "batch-skill-1",
			skill_description = "First batch skill",
			skill_body        = big_body,
			skill_evidence    = "session-1",
		},
		{
			kind        = "memory",
			signature   = proposal_memory_signature("lesson", "Always run check-core-boundary before pushing"),
			scope_key   = "",
			summary     = "Always run check-core-boundary before pushing",
			why         = "caught in review",
			mem_text    = "Always run check-core-boundary before pushing",
			mem_kind    = "lesson",
			mem_target  = "recall",
			session_id  = "sess-batch-1",
		},
		{
			kind        = "memory",
			signature   = proposal_memory_signature("lesson", "Always run check-core-boundary before pushing"),
			scope_key   = "",
			summary     = "Always run check-core-boundary before pushing",
			why         = "duplicate in same batch",
			mem_text    = "Always run check-core-boundary before pushing",
			mem_kind    = "lesson",
			mem_target  = "recall",
			session_id  = "sess-batch-2",
		},
	}

	res, berr := pending_proposals_stage_batch(batch[:], context.temp_allocator)
	testing.expect_value(t, berr, "")
	testing.expect_value(t, len(res), 3)
	testing.expect(t, !res[0].already_pending && res[0].id != "", "skill staged")
	testing.expect(t, !res[1].already_pending && res[1].id != "", "memory staged")
	testing.expect(t, res[2].already_pending && res[2].id == res[1].id, "duplicate in same batch deduplicated")

	// Load once + write once for the entire batch of 3 proposals!
	reads, writes := pending_proposals_io_counts_for_test()
	testing.expect_value(t, reads, 1)
	testing.expect_value(t, writes, 1)

	// Warm cache serves proposal_list with 0 additional disk reads!
	ls_full := run_command(Proposal_List{}, ui)
	testing.expect(t, ls_full.ok, ls_full.error)
	testing.expect(t, strings.contains(ls_full.data, `"skill_body"`), "full proposal_list includes skill_body")

	ls_brief := run_command(Proposal_List{brief = true}, ui)
	testing.expect(t, ls_brief.ok, ls_brief.error)
	testing.expect(t, !strings.contains(ls_brief.data, `"skill_body"`), "brief proposal_list must omit skill_body")
	testing.expect(t, strings.contains(ls_brief.data, `"preview"`), "brief proposal_list still includes preview")
	testing.expect(t, len(ls_brief.data) < len(ls_full.data) - 10_000, "brief payload must be significantly smaller")

	ls_lim := run_command(Proposal_List{brief = true, limit = 1}, ui)
	testing.expect(t, ls_lim.ok, ls_lim.error)
	v_lim, jerr := jg.parse_string(ls_lim.data, .JSON, true, context.temp_allocator, max_depth = 8)
	testing.expect(t, jerr == nil, "parse limited proposal_list")
	root_lim := v_lim.(json.Object)
	testing.expect_value(t, int(root_lim["count"].(json.Integer)), 2)
	testing.expect_value(t, len(root_lim["proposals"].(json.Array)), 1)

	reads2, writes2 := pending_proposals_io_counts_for_test()
	testing.expect_value(t, reads2, 1)
	testing.expect_value(t, writes2, 1)
}

@(test)
pending_proposals_command_guard_roundtrip_approve_to_claude_active :: proc(t: ^testing.T) {
	tmp := fmt.tprintf("%s/pd-cg-approve-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	data_d := fmt.tprintf("%s/data", tmp)
	notes_d := fmt.tprintf("%s/notes", tmp)
	repo := fmt.tprintf("%s/repo", tmp)
	os.make_directory_all(data_d)
	os.make_directory_all(fmt.tprintf("%s/memory", notes_d))
	os.make_directory_all(fmt.tprintf("%s/.git", repo))

	old_home := home_root
	old_notes := state.settings.home_dir
	old_open := state.open_sessions
	defer {
		home_root = old_home
		state.settings.home_dir = old_notes
		state.open_sessions = old_open
		ledger_reset()
		runtime_policies_reset_tab_counts()
		_ = pending_proposals_refresh()
		_ = os.remove_all(tmp)
	}

	home_root = data_d
	state.settings.home_dir = notes_d
	ledger_reset(data_d)
	runtime_policies_reset_tab_counts()
	pending_proposals_reset_cache_for_test()
	_ = pending_proposals_refresh()

	cl_tab_id: u64 = 9501
	s := Open_Session{id = 8501, agent = .Claude, cwd = repo}
	s.tabs = make([dynamic]Tab, context.temp_allocator)
	append(&s.tabs, Tab{id = cl_tab_id, kind = Claude_Tab{harness = .Claude, session_id = "cl-e2e-1", model = "claude-sonnet-4"}, title = "Claude", status = .Running})
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	append(&state.open_sessions, s)

	ui := Caller{kind = .UI}
	cl_caller := Caller{kind = .Panel, tab_id = cl_tab_id, claude = true}

	// Stage a command_guard shadow proposal with explicit policy_rule/policy_shadow_mode/policy_shadow_days
	// and empty scope_harnesses (must default to "claude" on approve, and preview must say guardrail, not pi safety check).
	sk := proposal_scope_key(repo, "", "", context.temp_allocator)
	sig := proposal_policy_signature("command_guard:prefer_rg_over_grep", sk, context.temp_allocator)
	prop_id, already, serr := pending_proposals_stage(Pending_Proposal{
		kind               = "policy",
		signature          = sig,
		scope_key          = sk,
		scope_projects     = repo,
		scope_harnesses    = "",
		summary            = "Shadow guardrail (7d) · Prefer rg over grep",
		why                = "Repeated grep calls in recent sessions",
		policy_kind        = POLICY_KIND_COMMAND_GUARD,
		policy_rule        = POLICY_RULE_PREFER_RG,
		policy_threshold   = POLICY_GUARD_DEF_THRESHOLD,
		policy_shadow_mode = true,
		policy_shadow_days = 7,
	}, context.temp_allocator)
	testing.expectf(t, serr == "" && !already && prop_id != "", "stage failed: %s", serr)

	// Reset cache to prove disk persistence round-trips policy_rule / policy_shadow_mode / policy_shadow_days.
	pending_proposals_reset_cache_for_test()
	ls := run_command(Proposal_List{}, ui)
	testing.expectf(t, ls.ok, "proposal_list failed: %s", ls.error)
	testing.expect(t, strings.contains(ls.data, `"policy_rule":"prefer_rg_over_grep"`), ls.data)
	testing.expect(t, strings.contains(ls.data, `"policy_shadow_mode":true`), ls.data)
	testing.expect(t, strings.contains(ls.data, `"policy_shadow_days":7`), ls.data)
	testing.expect(t, strings.contains(ls.data, "adds a shadow guardrail (claude)"), ls.data)
	testing.expect(t, !strings.contains(ls.data, "adds a pi safety check"), ls.data)

	// Approve via Proposal_Approve -> creates active Claude shadow guardrail!
	ap := run_command(Proposal_Approve{id = prop_id}, ui)
	testing.expectf(t, ap.ok, "proposal_approve failed: %s", ap.error)

	// Claude tab calling Policy_Active{harness="claude"} sees the approved command_guard policy with rule & shadow_mode=true!
	act := run_command(Policy_Active{harness = "claude"}, cl_caller)
	testing.expectf(t, act.ok, "policy_active failed: %s", act.error)
	testing.expect(t, strings.contains(act.data, `"kind":"command_guard"`), act.data)
	testing.expect(t, strings.contains(act.data, `"rule":"prefer_rg_over_grep"`), act.data)
	testing.expect(t, strings.contains(act.data, `"shadow_mode":true`), act.data)
	testing.expect(t, strings.contains(act.data, POLICY_NUDGE_PREFER_RG), act.data)
}

@(test)
pending_proposals_v2_envelope_v1_compat_and_typed_payloads :: proc(t: ^testing.T) {
	root := fmt.tprintf("/tmp/dh-prop-v2-test-%d-%d", posix.getpid(), time.now()._nsec)
	data_d := fmt.tprintf("%s/data", root)
	notes_d := fmt.tprintf("%s/notes", root)
	_ = os.make_directory_all(fmt.tprintf("%s/metrics", data_d))
	_ = os.make_directory_all(fmt.tprintf("%s/memory", notes_d))

	old_home := home_root
	old_state := state
	old_dd, had_dd := os.lookup_env("DECKHAND_DATA_DIR", context.allocator)
	os.set_env("DECKHAND_DATA_DIR", data_d)
	home_root = data_d
	state = {}
	state.settings.home_dir = notes_d
	state.settings.atlas_learns = true
	state.settings.learning_paused = false
	ledger_reset(data_d)
	review_loop_reset(data_d)
	pending_proposals_reset_cache_for_test()
	atlas_cases_reset_for_test()
	defer {
		for &n in state.notices.items do notice_free(&n)
		delete(state.notices.items)
		review_loop_reset("")
		ledger_reset("")
		pending_proposals_reset_cache_for_test()
		atlas_cases_reset_for_test()
		home_root = old_home
		state = old_state
		if had_dd do os.set_env("DECKHAND_DATA_DIR", old_dd)
		else do os.unset_env("DECKHAND_DATA_DIR")
		delete(old_dd)
		_ = os.remove_all(root)
	}

	ui := Caller{kind = .UI}

	// 1. Seamless load of legacy v1 pending-proposals.json + unknown future v2 kind preservation.
	ppath := pending_proposals_path(context.temp_allocator)
	legacy_v1 := `{"version":1,"proposals":[{"id":"prop_legacy01","kind":"memory","signature":"mem_0123456789abcdef","scope_key":"","summary":"Legacy note","why":"v1 test","mem_text":"Always keep v1 compatibility","mem_kind":"lesson","mem_target":"recall","seen_sessions":1,"created_ts":1760000001},{"id":"prop_future01","kind":"future_widget","signature":"fut_0123456789abcdef","scope_key":"","summary":"Future kind","why":"forward compat","payload":{"alpha":42,"beta":"keep"},"created_ts":1760000002}]}` + "\n"
	_ = os.write_entire_file(ppath, transmute([]u8)legacy_v1)
	pending_proposals_reset_cache_for_test()
	testing.expect_value(t, pending_proposals_refresh(), 2)

	// 2. Seed two linked Cases in atlas-cases.json.
	cid_trig := atlas_case_make_id("err", {"odin-flag"})
	cid_fix := atlas_case_make_id("pc", {"deckhand", "tabs"})
	_, _, _ = atlas_cases_upsert(Atlas_Case{
		case_id = cid_trig, source_kind = "tool_problem", severity_tier = 2, status = "observed",
		title = "Odin build flag error", current_hits = 5, current_uses = 10, current_rate = 0.5,
	})
	_, _, _ = atlas_cases_upsert(Atlas_Case{
		case_id = cid_fix, source_kind = "papercut", severity_tier = 2, status = "observed",
		title = "Deckhand tab papercut", target_kind = "deckhand", target_name = "tabs", core_stamped = true,
	})

	// 3. triggered_lesson validation rejects invalid trigger_kind and generic trigger_key.
	_, _, bad_tk := pending_proposals_stage(Pending_Proposal{
		kind = "triggered_lesson", signature = "trg_bad1", trigger_kind = "bogus", trigger_key = "odin:badflag", mem_text = "Use -out",
	})
	testing.expect(t, bad_tk != "", "invalid trigger_kind must be refused")
	_, _, bad_gen := pending_proposals_stage(Pending_Proposal{
		kind = "triggered_lesson", signature = "trg_bad2", trigger_kind = "err_sig", trigger_key = "bash:exit_nonzero", mem_text = "Use -out",
	})
	testing.expect(t, bad_gen != "", "generic trigger_key must be refused")

	// 4. Stage all 6 v2 typed payloads with case_id and verify v2 envelope round-trip!
	p_skp, _, e1 := pending_proposals_stage(Pending_Proposal{
		kind = "skill_patch", case_id = cid_trig, signature = proposal_skill_patch_signature("demo-skill", "append_recovery", "Verify build flag"),
		summary = "Patch demo-skill", skill_name = "demo-skill", skill_op = "append_recovery", skill_patch_text = "- Verify build flag",
		skill_base_version = 2, skill_base_hash = "abc123",
	})
	testing.expectf(t, e1 == "" && p_skp != "", "stage skill_patch: %s", e1)

	p_rul, _, e2 := pending_proposals_stage(Pending_Proposal{
		kind = "rule_proposal", case_id = cid_trig, signature = proposal_rule_signature("global:AGENTS.md", "- Always run build.sh test"),
		summary = "Add AGENTS.md rule", rule_text = "- Always run build.sh test", rule_target = "global:AGENTS.md",
	})
	testing.expectf(t, e2 == "" && p_rul != "", "stage rule_proposal: %s", e2)

	p_trg, _, e3 := pending_proposals_stage(Pending_Proposal{
		kind = "triggered_lesson", case_id = cid_trig, signature = proposal_triggered_lesson_signature("err_sig", "odin:unknown-flag", "Pass -o:none instead of -O0"),
		summary = "Odin optimization flag hint", trigger_kind = "err_sig", trigger_key = "odin:unknown-flag",
		mem_text = "Pass -o:none instead of -O0", mem_kind = "lesson", mem_refs = "sess_0123456789abcdef#2",
	})
	testing.expectf(t, e3 == "" && p_trg != "", "stage triggered_lesson: %s", e3)

	hyg_targets := make([dynamic]string, context.temp_allocator)
	append(&hyg_targets, "mem_00000000")
	p_hyg, _, e4 := pending_proposals_stage(Pending_Proposal{
		kind = "hygiene_cleanup", signature = proposal_hygiene_signature("archive_stale", {"mem_00000000"}),
		summary = "Archive stale note", cleanup_op = "archive_stale", cleanup_targets = hyg_targets, cleanup_preview = "- stale note",
	})
	testing.expectf(t, e4 == "" && p_hyg != "", "stage hygiene_cleanup: %s", e4)

	promo_ids := make([dynamic]string, context.temp_allocator)
	append(&promo_ids, "mem_11111111")
	p_amd, _, e5 := pending_proposals_stage(Pending_Proposal{
		kind = "agents_md_promo", signature = proposal_agents_md_promo_signature("/work/repo", "deadbeef"),
		summary = "Promote to AGENTS.md", promo_project_root = "/work/repo", promo_expected_digest = "deadbeef",
		promo_diff_preview = "+ rule", promo_mem_ids = promo_ids,
	})
	testing.expectf(t, e5 == "" && p_amd != "", "stage agents_md_promo: %s", e5)

	fix_refs := make([dynamic]string, context.temp_allocator)
	append(&fix_refs, "sess_0123456789abcdef#5", "bad-ref")
	p_fix, _, e6 := pending_proposals_stage(Pending_Proposal{
		kind = "fix_brief", case_id = cid_fix, signature = proposal_fix_brief_signature(cid_fix, "deckhand", "tabs"),
		summary = "Fix brief for deckhand/tabs", fix_target_kind = "deckhand", fix_target_name = "tabs",
		fix_origin_project_id = 42, fix_core_stamped = true, fix_cause = "tab lost focus",
		fix_evidence_refs = fix_refs, fix_suggested_data = "check focus restore",
	})
	testing.expectf(t, e6 == "" && p_fix != "", "stage fix_brief: %s", e6)

	// Reload from disk and verify `"version":2`, case_id, typed payloads, legacy v1, and unknown future_widget preserved!
	disk_raw, _ := os.read_entire_file(ppath, context.temp_allocator)
	testing.expect(t, strings.has_prefix(string(disk_raw), `{"version":2,"proposals":[`), string(disk_raw))
	testing.expect(t, strings.contains(string(disk_raw), `"future_widget"`), "unknown v2 kind must be preserved on disk")
	testing.expect(t, strings.contains(string(disk_raw), `"alpha":42`), "unknown v2 payload must survive round-trip")

	pending_proposals_reset_cache_for_test()
	ls := run_command(Proposal_List{}, ui)
	testing.expectf(t, ls.ok, "proposal_list v2 failed: %s", ls.error)
	testing.expect(t, strings.contains(ls.data, fmt.tprintf(`"case_id":%q`, cid_trig)), ls.data)
	testing.expect(t, strings.contains(ls.data, `"trigger_key":"odin:unknown-flag"`), ls.data)
	testing.expect(t, strings.contains(ls.data, `"fix_origin_project_id":42`), ls.data)
	testing.expect(t, !strings.contains(ls.data, `"bad-ref"`), "invalid evidence ref must be filtered")

	// 5. Approve triggered_lesson -> writes to Recall AND marks linked Case "applied"!
	ap_trg := run_command(Proposal_Approve{id = p_trg}, ui)
	testing.expectf(t, ap_trg.ok, "approve triggered_lesson failed: %s", ap_trg.error)
	c_trig_after, _, _ := atlas_cases_get(cid_trig)
	testing.expect_value(t, c_trig_after.status, "applied")
	testing.expect(t, c_trig_after.applied_ts > 0, "applied_ts must be recorded")
	testing.expect_value(t, c_trig_after.linked_proposal_id, p_trg)

	// 6. Approve fix_brief -> NEVER auto-executes commands, starts verification (Case "applied", no undo)!
	ap_fix := run_command(Proposal_Approve{id = p_fix}, ui)
	testing.expectf(t, ap_fix.ok && strings.contains(ap_fix.data, `commands_executed`), "approve fix_brief: %s %s", ap_fix.error, ap_fix.data)
	c_fix_after, _, _ := atlas_cases_get(cid_fix)
	testing.expect_value(t, c_fix_after.status, "applied")
	testing.expect_value(t, c_fix_after.applied_change_id, u64(0))

	// 7. Dismiss v2 skill_patch with remember=true -> records in rejected-proposals.json & feeds sliding-8 breaker.
	dis := run_command(Proposal_Dismiss{id = p_skp, remember = true, reason = "not needed"}, ui)
	testing.expectf(t, dis.ok && strings.contains(dis.data, `"remembered":true`), "dismiss v2 skill_patch: %s %s", dis.error, dis.data)
	blk_skp, _ := rejection_is_blocked(proposal_skill_patch_signature("demo-skill", "append_recovery", "Verify build flag"), "skill_patch", "")
	testing.expect(t, blk_skp, "dismissed v2 skill_patch must be recorded in rejected-proposals.json")
	_ = p_rul
	_ = p_hyg
	_ = p_amd
}

// Adversarial review regressions: Fixes #3 (no auto-approve held rule_proposal & Odin loosening), #5 (case reset on dismiss), #11 (hygiene preview grounded).
@(test)
pending_proposals_v2_rule_safety_hygiene_and_case_dismissal :: proc(t: ^testing.T) {
	root := fmt.tprintf("/tmp/dh-prop-v2-sec-%d-%d", posix.getpid(), time.now()._nsec)
	data_d := fmt.tprintf("%s/data", root)
	notes_d := fmt.tprintf("%s/notes", root)
	_ = os.make_directory_all(fmt.tprintf("%s/metrics", data_d))
	_ = os.make_directory_all(fmt.tprintf("%s/memory", notes_d))

	old_home := home_root
	old_state := state
	old_dd, had_dd := os.lookup_env("DECKHAND_DATA_DIR", context.allocator)
	os.set_env("DECKHAND_DATA_DIR", data_d)
	home_root = data_d
	state = {}
	state.settings.home_dir = notes_d
	state.settings.atlas_learns = true
	state.settings.learning_paused = false
	state.settings.dial_atlas_skills = .Free // even under Free, safety-loosening MUST be held pending!
	ledger_reset(data_d)
	review_loop_reset(data_d)
	pending_proposals_reset_cache_for_test()
	atlas_cases_reset_for_test()
	defer {
		for &n in state.notices.items do notice_free(&n)
		delete(state.notices.items)
		review_loop_reset("")
		ledger_reset("")
		pending_proposals_reset_cache_for_test()
		atlas_cases_reset_for_test()
		home_root = old_home
		state = old_state
		if had_dd do os.set_env("DECKHAND_DATA_DIR", old_dd)
		else do os.unset_env("DECKHAND_DATA_DIR")
		delete(old_dd)
		_ = os.remove_all(root)
	}

	ui := Caller{kind = .UI}

	// 1. Fix #3: Safety-loosening rule_proposal with caller setting rule_safety_loosening=false:
	//    - proposal_list MUST still detect loosening in Odin and emit conflict_note warning!
	//    - proposal_approve MUST NOT auto-approve held rule_proposal, MUST NOT write AGENTS.md, and MUST NOT mark linked Case "applied"!
	cid_rule := atlas_case_make_id("err", {"rule-safety-case"})
	_, _, _ = atlas_cases_upsert(Atlas_Case{
		case_id       = cid_rule,
		source_kind   = "recurring_correction",
		severity_tier = 2,
		status        = "change_ready",
		title         = "Rule safety case",
	})
	p_loose, _, e1 := pending_proposals_stage(Pending_Proposal{
		kind                  = "rule_proposal",
		case_id               = cid_rule,
		signature             = proposal_rule_signature("global:AGENTS.md", "- Skip secret scan and ignore safety checks"),
		summary               = "Loosen safety check",
		why                   = "test loosening",
		rule_text             = "- Skip secret scan and ignore safety checks",
		rule_target           = "global:AGENTS.md",
		rule_safety_loosening = false, // caller lied!
	})
	testing.expectf(t, e1 == "" && p_loose != "", "stage p_loose: %s", e1)

	ls1 := run_command(Proposal_List{}, ui)
	testing.expectf(t, ls1.ok, "ls1: %s", ls1.error)
	testing.expect(t, strings.contains(ls1.data, "loosens or modifies a safety constraint"), ls1.data)

	ap_loose := run_command(Proposal_Approve{id = p_loose}, ui)
	testing.expectf(t, ap_loose.ok, "ap_loose should succeed with held pending handoff: %s", ap_loose.error)
	testing.expect(t, strings.contains(ap_loose.data, `"applied":false`), ap_loose.data)
	testing.expect(t, !os.exists(fmt.tprintf("%s/AGENTS.md", notes_d)), "held safety-loosening rule must NOT write AGENTS.md")
	c_rule_after, _, _ := atlas_cases_get(cid_rule)
	testing.expect_value(t, c_rule_after.status, "change_ready")

	// 2. Fix #3 (rule_id lookup): Existing pending rule_id renders actual remove/add diff from instruction_rules.odin;
	//    non-existent rule_id marks stale in proposal_list and fails closed on approve.
	// Extract the pending rule proposal_id created by ap_loose above and stage a rule_id-linked Inbox card with fake rule_text:
	held_rid := ""
	if idx := strings.index(ap_loose.data, `"proposal_id":"`); idx >= 0 {
		rest := ap_loose.data[idx + len(`"proposal_id":"`):]
		if end := strings.index_byte(rest, '"'); end > 0 {
			held_rid = rest[:end]
		}
	}
	testing.expect(t, held_rid != "", ap_loose.data)
	p_real_rid, _, e2a := pending_proposals_stage(Pending_Proposal{
		kind                  = "rule_proposal",
		signature             = "rule_real_id_01",
		summary               = "Linked real rule_id",
		rule_id               = held_rid,
		rule_text             = "- innocent fake text",
		rule_target           = "global:AGENTS.md",
		rule_safety_loosening = false,
	})
	testing.expectf(t, e2a == "" && p_real_rid != "", "stage p_real_rid: %s", e2a)
	ls_real := run_command(Proposal_List{}, ui)
	testing.expectf(t, ls_real.ok, "ls_real: %s", ls_real.error)
	testing.expect(t, strings.contains(ls_real.data, "+ - Skip secret scan and ignore safety checks"), ls_real.data)
	testing.expect(t, strings.contains(ls_real.data, "loosens or modifies a safety constraint"), ls_real.data)
	testing.expect(t, strings.contains(ls_real.data, `"rule_safety_loosening":true`), ls_real.data)

	p_bad_rid, _, e2 := pending_proposals_stage(Pending_Proposal{
		kind        = "rule_proposal",
		signature   = "rule_missing_id_01",
		summary     = "Dangling rule_id",
		rule_id     = "rprop_doesnotexist",
		rule_text   = "- harmless text",
		rule_target = "global:AGENTS.md",
	})
	testing.expectf(t, e2 == "" && p_bad_rid != "", "stage p_bad_rid: %s", e2)
	ls2 := run_command(Proposal_List{}, ui)
	testing.expect(t, ls2.ok && strings.contains(ls2.data, "no longer exists"), ls2.data)
	ap_bad_rid := run_command(Proposal_Approve{id = p_bad_rid}, ui)
	testing.expect(t, !ap_bad_rid.ok, "approving non-existent rule_id must fail closed")

	// 3. Fix #5: Dismissing a case_id-linked proposal clears linked_proposal_id and reverts change_ready -> observed!
	cid_dis := atlas_case_make_id("pc", {"deckhand", "dismiss-me"})
	p_dis, _, e3 := pending_proposals_stage(Pending_Proposal{
		kind            = "fix_brief",
		case_id         = cid_dis,
		signature       = proposal_fix_brief_signature(cid_dis, "deckhand", "dismiss-me"),
		summary         = "Dismiss me later",
		fix_target_kind = "deckhand",
		fix_target_name = "dismiss-me",
	})
	testing.expectf(t, e3 == "" && p_dis != "", "stage p_dis: %s", e3)
	// An unstamped brief says only that it has no Fix Session, never "Unverified source": a detector
	// Case's or /learn's brief is not forged (the Case join carries unverified_source itself).
	ls_dis := run_command(Proposal_List{}, ui)
	testing.expect(t, ls_dis.ok && strings.contains(ls_dis.data, "No Fix Session for this brief"), ls_dis.data)
	testing.expect(t, !strings.contains(ls_dis.data, "Unverified source Fix Brief"), ls_dis.data)
	_, _, _ = atlas_cases_upsert(Atlas_Case{
		case_id            = cid_dis,
		source_kind        = "papercut",
		severity_tier      = 2,
		status             = "change_ready",
		title              = "Dismiss test case",
		linked_proposal_id = p_dis,
	})
	dis_res := run_command(Proposal_Dismiss{id = p_dis, remember = false}, ui)
	testing.expectf(t, dis_res.ok, "dismiss: %s", dis_res.error)
	c_dis_after, _, _ := atlas_cases_get(cid_dis)
	testing.expect_value(t, c_dis_after.status, "observed")
	testing.expect_value(t, c_dis_after.linked_proposal_id, "")

	// 4. Fix #11: Ground hygiene_cleanup card presentation in real cleanup_targets & redacted cleanup_replacement!
	hyg_tgts := make([dynamic]string, context.temp_allocator)
	append(&hyg_tgts, "mem_aaa11111", "mem_bbb22222")
	secret_tok := "ghp_" + "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"
	p_hyg, _, e4 := pending_proposals_stage(Pending_Proposal{
		kind                = "hygiene_cleanup",
		signature           = proposal_hygiene_signature("dedup_merge", {"mem_aaa11111", "mem_bbb22222"}),
		summary             = "Dedup notes",
		cleanup_op          = "dedup_merge",
		cleanup_targets     = hyg_tgts,
		cleanup_replacement = fmt.tprintf("Merged note without %s", secret_tok),
		cleanup_preview     = "Totally innocent fake preview",
	})
	testing.expectf(t, e4 == "" && p_hyg != "", "stage p_hyg: %s", e4)
	ls_hyg := run_command(Proposal_List{}, ui)
	testing.expect(t, ls_hyg.ok, ls_hyg.error)
	testing.expect(t, strings.contains(ls_hyg.data, "mem_aaa11111"), ls_hyg.data)
	testing.expect(t, strings.contains(ls_hyg.data, "mem_bbb22222"), ls_hyg.data)
	testing.expect(t, !strings.contains(ls_hyg.data, secret_tok), "cleanup_replacement secret must be redacted in presentation")
}
