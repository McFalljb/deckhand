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
	body := fmt.tprintf("#!/bin/sh\ncat > /dev/null\ncat %q\n", payload_file)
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

	// Seed a real Claude transcript with a correction signal + model + cwd.
	tr_path := fmt.tprintf("%s/s1.jsonl", claude_d)
	tr_body := fmt.tprintf(
		`{{"type":"user","cwd":%q,"message":{{"role":"user","content":"Always run scripts/check-core-boundary.sh before committing."}}}}`+"\n"+
		`{{"type":"assistant","message":{{"role":"assistant","model":"anthropic/claude-haiku-4-5:medium","content":[{{"type":"text","text":"Got it."}}]}}}}`+"\n",
		proj_d,
	)
	_ = os.write_entire_file(tr_path, transmute([]u8)tr_body)

	// Fake pi outputting 1 lesson + 1 skill.
	payload_path := fmt.tprintf("%s/payload.txt", root)
	bt := "`"
	fence := "```"
	payload_text := fmt.tprintf(
		"%sjson\n{{\"lessons\":[{{\"text\":\"Run scripts/check-core-boundary.sh before committing.\",\"kind\":\"lesson\",\"why\":\"caught in review\"}}],\"skills\":[{{\"name\":\"inbox-test-skill\",\"description\":\"Verify boundary checks before commit\",\"body\":\"1. Run %sscripts/check-core-boundary.sh%s and verify exit status 0.\\n2. Run %sodin check src/core -target:linux_amd64 -no-entry-point%s and verify zero errors.\\n\\n## Error Recovery\\n- On failure: remove window imports.\",\"evidence\":\"review\",\"why\":\"repeated\"}}]}}\n%s\n",
		fence, bt, bt, bt, bt, fence,
	)
	_ = os.write_entire_file(payload_path, transmute([]u8)payload_text)
	fake_pi := fmt.tprintf("%s/fake-pi.sh", root)
	pp_write_fake_pi(fake_pi, payload_path)
	state.settings.pi_path = fake_pi

	// 1. Balanced mode stages BOTH lesson & skill into pending-proposals.json (does NOT write to memory/skills).
	r1, _ := review_run_apply(Review_Run{session_id = "s-bal-1", harness = "claude", project = proj_d, transcript_path = tr_path}, Caller{kind = .UI})
	if !testing.expectf(t, r1.ok, "review_run failed: %s", r1.error) do return
	testing.expect(t, review_wait_for_idle(5 * time.Second), "worker 1 must finish")

	testing.expect(t, !os.exists(fmt.tprintf("%s/memory/recall/lesson.md", notes_d)), "Balanced must not auto-apply memory")
	testing.expect(t, !os.exists(fmt.tprintf("%s/skills/inbox-test-skill/SKILL.md", notes_d)), "Balanced must not auto-apply skill")
	testing.expect_value(t, pending_proposals_count_fast(), 2)
	testing.expect_value(t, state.atlas_pending, 2)

	// Re-running with identical proposals dedupes in pending-proposals.json (count stays 2).
	r1b, _ := review_run_apply(Review_Run{session_id = "s-bal-1b", harness = "claude", project = proj_d, transcript_path = tr_path}, Caller{kind = .UI})
	if !testing.expectf(t, r1b.ok, "review_run 1b failed: %s", r1b.error) do return
	testing.expect(t, review_wait_for_idle(5 * time.Second), "worker 1b must finish")
	testing.expect_value(t, pending_proposals_count_fast(), 2)

	// Inspect Proposal_List: verify narrowest default scope (canonical project_root, claude, claude-haiku-4-5).
	ls := run_command(Proposal_List{}, Caller{kind = .UI})
	if !testing.expectf(t, ls.ok, "proposal_list failed: %s", ls.error) do return
	v, jerr := jg.parse_string(ls.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if !testing.expect(t, jerr == nil, "parse proposal_list JSON") do return
	arr := v.(json.Object)["proposals"].(json.Array)
	testing.expect_value(t, len(arr), 2)

	mem_id := ""
	skill_id := ""
	real_proj := scope_canonical_project(proj_d, context.temp_allocator)
	for item in arr {
		o := item.(json.Object)
		k := string(o["kind"].(json.String))
		testing.expect_value(t, string(o["scope_projects"].(json.String)), real_proj)
		testing.expect_value(t, string(o["scope_harnesses"].(json.String)), "claude")
		testing.expect_value(t, string(o["scope_models"].(json.String)), "claude-haiku-4-5")
		if k == "memory" do mem_id = string(o["id"].(json.String))
		if k == "skill" do skill_id = string(o["id"].(json.String))
	}
	testing.expect(t, mem_id != "" && skill_id != "", "must have both memory and skill proposal IDs")

	// 2. Non-local / Panel callers are refused Proposal_List (Panel), Proposal_Approve & Proposal_Dismiss.
	testing.expect(t, !run_command(Proposal_List{}, Caller{kind = .Panel, tab_id = 1}).ok, "panel refused proposal_list")
	testing.expect(t, run_command(Proposal_List{}, Caller{kind = .UI, web = true}).ok, "web UI allowed proposal_list")
	testing.expect(t, !run_command(Proposal_Approve{id = mem_id}, Caller{kind = .Panel, tab_id = 1}).ok, "panel refused approve")
	testing.expect(t, !run_command(Proposal_Dismiss{id = mem_id}, Caller{kind = .Panel, tab_id = 1}).ok, "panel refused dismiss")
	testing.expect(t, !run_command(Proposal_Approve{id = mem_id}, Caller{kind = .UI, web = true}).ok, "web refused approve")
	testing.expect(t, !run_command(Proposal_Dismiss{id = mem_id}, Caller{kind = .UI, hub = true}).ok, "hub refused dismiss")

	// 3. Approve memory proposal (using default narrowest scope) -> writes recall memory with inline [scope: ...] and decrements atlas_pending!
	ap_mem := run_command(Proposal_Approve{id = mem_id}, Caller{kind = .UI})
	if !testing.expectf(t, ap_mem.ok, "proposal_approve memory failed: %s", ap_mem.error) do return
	testing.expect_value(t, pending_proposals_count_fast(), 1)
	testing.expect_value(t, state.atlas_pending, 1)
	recall_b, rerr := os.read_entire_file(fmt.tprintf("%s/memory/recall/lesson.md", notes_d), context.temp_allocator)
	testing.expect(t, rerr == nil, "approved memory must exist")
	testing.expect(t, strings.contains(string(recall_b), "[scope: projects="), string(recall_b))

	// 4. Dismiss skill proposal with remember=true -> removes from inbox AND records rejection.
	dm := run_command(Proposal_Dismiss{id = skill_id, remember = true, reason = "handled by git hook"}, Caller{kind = .UI})
	if !testing.expectf(t, dm.ok, "proposal_dismiss failed: %s", dm.error) do return
	testing.expect_value(t, pending_proposals_count_fast(), 0)
	testing.expect_value(t, state.atlas_pending, 0)

	// Extract rejection_id from dismiss result.
	dm_v, _ := jg.parse_string(dm.data, .JSON, true, context.temp_allocator, max_depth = 8)
	rej_id := string(dm_v.(json.Object)["rejection_id"].(json.String))
	testing.expect(t, strings.has_prefix(rej_id, "rej_"), rej_id)

	// 5. Next review run proposing the same skill is SUPPRESSED in Odin code even under Free mode!
	state.settings.dial_atlas_skills = .Free
	r2, _ := review_run_apply(Review_Run{session_id = "s-bal-2", harness = "claude", project = proj_d, transcript_path = tr_path}, Caller{kind = .UI})
	if !testing.expectf(t, r2.ok, "review_run 2 failed: %s", r2.error) do return
	testing.expect(t, review_wait_for_idle(5 * time.Second), "worker 2 must finish")
	testing.expect(t, !os.exists(fmt.tprintf("%s/skills/inbox-test-skill/SKILL.md", notes_d)), "rejected skill must be suppressed even in Free mode")

	// Verify applied.json recorded "suppressed_rejected" for the skill.
	runs_dir := fmt.tprintf("%s/jobs/atlas-review/runs", data_d)
	entries, _ := os.read_all_directory_by_path(runs_dir, context.temp_allocator)
	saw_suppressed := false
	for e in entries {
		if ab, aerr := os.read_entire_file(fmt.tprintf("%s/applied.json", e.fullpath), context.temp_allocator); aerr == nil {
			if strings.contains(string(ab), `"status":"suppressed_rejected"`) {
				saw_suppressed = true
			}
		}
	}
	testing.expect(t, saw_suppressed, "applied.json must record suppressed_rejected")

	// 6. Restore the rejection -> next review run (Balanced) stages the skill again!
	rest := run_command(Rejection_Restore{id = rej_id}, Caller{kind = .UI})
	if !testing.expectf(t, rest.ok, "rejection_restore failed: %s", rest.error) do return
	state.settings.dial_atlas_skills = .Balanced
	r3, _ := review_run_apply(Review_Run{session_id = "s-bal-3", harness = "claude", project = proj_d, transcript_path = tr_path}, Caller{kind = .UI})
	if !testing.expectf(t, r3.ok, "review_run 3 failed: %s", r3.error) do return
	testing.expect(t, review_wait_for_idle(5 * time.Second), "worker 3 must finish")

	// Find restored skill proposal and approve it with scope override (clear projects with "*").
	ls2 := run_command(Proposal_List{}, Caller{kind = .UI})
	v2, _ := jg.parse_string(ls2.data, .JSON, true, context.temp_allocator, max_depth = 8)
	arr2 := v2.(json.Object)["proposals"].(json.Array)
	skill_id2 := ""
	for item in arr2 {
		o := item.(json.Object)
		if string(o["kind"].(json.String)) == "skill" {
			skill_id2 = string(o["id"].(json.String))
		}
	}
	testing.expect(t, skill_id2 != "", "restored skill must be staged again")

	ap_sk := run_command(Proposal_Approve{id = skill_id2, scope_projects = "*", scope_harnesses = "pi", scope_models = "qwen"}, Caller{kind = .UI})
	if !testing.expectf(t, ap_sk.ok, "proposal_approve skill with scope override failed: %s", ap_sk.error) do return
	sk_b, skerr := os.read_entire_file(fmt.tprintf("%s/skills/inbox-test-skill/SKILL.md", notes_d), context.temp_allocator)
	testing.expect(t, skerr == nil, "approved skill must be written to disk")
	sk_s := string(sk_b)
	testing.expect(t, !strings.contains(sk_s, "scope_projects:"), sk_s)
	testing.expect(t, strings.contains(sk_s, "scope_harnesses: pi"), sk_s)
	testing.expect(t, strings.contains(sk_s, "scope_models: qwen"), sk_s)
	// P2-A3: Approved agent-proposed skills retain created_by: agent and ledger who: "atlas".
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

	// P2-A3 + P2-A5: Review run proposing an unlintable skill, bad skill name, and secret in evidence must reject all of them (0 staged).
	tr_path := fmt.tprintf("%s/s2.jsonl", claude_d)
	_ = os.write_entire_file(tr_path, transmute([]u8)fmt.tprintf(
		`{{"type":"user","cwd":%q,"message":{{"role":"user","content":"Please use ninja instead of make."}}}}`+"\n",
		proj_d,
	))
	payload_bad_sk := fmt.tprintf("%s/payload_bad_sk.txt", root)
	fence := "```"
	_ = os.write_entire_file(payload_bad_sk, transmute([]u8)fmt.tprintf(
		"%sjson\n{{\"lessons\":[],\"skills\":[{{\"name\":\"../escape\",\"description\":\"bad name\",\"body\":\"1. Run foo\",\"evidence\":\"ok\",\"why\":\"x\"}},{{\"name\":\"valid-slug\",\"description\":\"short\",\"body\":\"no steps or error recovery\",\"evidence\":\"ghp_123456789012345678901234567890123456\",\"why\":\"x\"}}]}}\n%s\n",
		fence, fence,
	))
	fake_pi := fmt.tprintf("%s/fake-pi-reg.sh", root)
	pp_write_fake_pi(fake_pi, payload_bad_sk)
	state.settings.pi_path = fake_pi

	r_sk, _ := review_run_apply(Review_Run{session_id = "s-reg-1", harness = "claude", project = proj_d, transcript_path = tr_path}, Caller{kind = .UI})
	if !testing.expectf(t, r_sk.ok, "review_run bad skills failed: %s", r_sk.error) do return
	testing.expect(t, review_wait_for_idle(5 * time.Second), "bad skills worker must finish")
	testing.expect_value(t, pending_proposals_count_fast(), 0)

	// P2-A6: Corrupt rejected-proposals.json -> review_apply_run_proposals fails closed and does NOT stage.
	payload_good := fmt.tprintf("%s/payload_good.txt", root)
	_ = os.write_entire_file(payload_good, transmute([]u8)fmt.tprintf(
		"%sjson\n{{\"lessons\":[{{\"text\":\"Prefer ninja over make in this repo.\",\"kind\":\"lesson\",\"why\":\"faster\"}}],\"skills\":[]}}\n%s\n",
		fence, fence,
	))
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
