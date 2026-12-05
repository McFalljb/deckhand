package core

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:slice"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:time"
import sq "../sqlite"

@(private = "file")
Ppe_Test_Env :: struct {
	root, notes_dir, claude_dir, agent_dir, proj_dir, db_path, tr_path, prob_id: string,
	prev_home_root, prev_home_dir, prev_pi_path, prev_review_model, prev_inv_model: string,
	prev_pi_integ, prev_review_home_ov, prev_pi_env, prev_claude_env: string,
	prev_has_pi_env, prev_has_claude_env: bool,
	prev_learns, prev_paused, prev_rev_dis: bool,
	prev_launch_hook: proc(spec: Review_Job_Spec) -> (int, bool, string),
	prev_synth_hook:  proc(prompt: string, digests: []Synth_Session_Digest) -> (string, int, bool, string),
	prev_events:      proc(Event),
	prev_test_now:    i64,
	prev_probe_to:    time.Duration,
	prev_ref_cap:     time.Duration,
	prev_neg_ttl:     i64,
}

@(private = "file")
ppe_fin_mu: sync.Mutex
@(private = "file")
ppe_fin_events: [dynamic]Finished_Event

@(private = "file")
ppe_capture_event :: proc(ev: Event) {
	if f, ok := ev.(Finished_Event); ok {
		sync.lock(&ppe_fin_mu)
		defer sync.unlock(&ppe_fin_mu)
		append(&ppe_fin_events, Finished_Event{
			request_id = f.request_id,
			result     = result_clone(f.result, runtime.heap_allocator()),
			private    = f.private,
		})
	}
}

@(private = "file")
ppe_clear_events :: proc() {
	sync.lock(&ppe_fin_mu)
	defer sync.unlock(&ppe_fin_mu)
	for f in ppe_fin_events do result_free(f.result)
	clear(&ppe_fin_events)
}

@(private = "file")
ppe_wait_investigate :: proc(req_id: u64, timeout := 5 * time.Second) -> (Finished_Event, bool) {
	start := time.tick_now()
	for time.tick_since(start) < timeout {
		_ = review_harvest_finished()
		sync.lock(&ppe_fin_mu)
		for f in ppe_fin_events {
			if f.request_id == req_id {
				sync.unlock(&ppe_fin_mu)
				return f, true
			}
		}
		sync.unlock(&ppe_fin_mu)
		time.sleep(10 * time.Millisecond)
	}
	return {}, false
}

@(private = "file")
ppe_chmod_x :: proc(path: string) {
	_ = posix.chmod(strings.clone_to_cstring(path, context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR})
}

@(private = "file")
ppe_insert_tc :: proc(db: ^sq.DB, src_id, ts_ms: i64, err_sig, op: string, turn_idx: int) {
	intern :: proc(db: ^sq.DB, val: string) -> i64 {
		if ins, e := sq.prepare_any(db, "INSERT OR IGNORE INTO tool_strings(val) VALUES (?1)"); e == "" && ins != nil {
			sq.bind_text(ins, 1, val); _ = sq.step(ins); sq.finalize(ins)
		}
		if sel, e := sq.prepare(db, "SELECT id FROM tool_strings WHERE val = ?1"); e == "" && sel != nil {
			sq.bind_text(sel, 1, val); id: i64
			if sq.step(sel) == sq.ROW do id = sq.column_int64(sel, 0)
			sq.finalize(sel); return id
		}
		return 0
	}
	tid, oid, eid := intern(db, "bash"), intern(db, op), intern(db, err_sig)
	st, err := sq.prepare_any(db, `INSERT INTO tool_calls(source_id, ts_ms, call_id_hash, is_bridge_id, model_id, tool_id, op_id, arg_hash, is_error, is_benign_err, err_sig_id, duration_ms, dur_reliable, retry_pos, turn_idx, is_polling) VALUES (?1, ?2, 0, 0, 0, ?3, ?4, 1, 1, 0, ?5, 500, 1, 0, ?6, 0)`)
	if err == "" && st != nil {
		sq.bind_int64(st, 1, src_id); sq.bind_int64(st, 2, ts_ms)
		sq.bind_int64(st, 3, tid); sq.bind_int64(st, 4, oid); sq.bind_int64(st, 5, eid); sq.bind_int64(st, 6, i64(turn_idx))
		_ = sq.step(st); sq.finalize(st)
	}
}

@(private = "file")
ppe_insert_src :: proc(db: ^sq.DB, path, proj, claude_acct: string, mtime_s: i64) -> i64 {
	sid_num := memory_source_id_for_path(path)
	sess_id := memory_session_id(path, context.temp_allocator)
	st, err := sq.prepare_any(db, `INSERT OR REPLACE INTO sources(path, source_id, kind, harness, account_id, account_label, project_path, canonical_project, project_root, session_id, parent_session_id, subagent_run, is_subagent, tool_calls_ver, title, turn_count, chunks_complete, skipped_oversized_lines, episode_summary, mtime_ns, size, inode, updated_at) VALUES (?1, ?2, 'transcript', 'claude', ?7, '', ?3, ?3, ?3, ?4, '', '', 0, ?5, 'test', 4, 1, 0, '', ?6, 200, 1, ?6)`)
	if err == "" && st != nil {
		sq.bind_text(st, 1, path); sq.bind_int64(st, 2, sid_num); sq.bind_text(st, 3, proj)
		sq.bind_text(st, 4, sess_id); sq.bind_int64(st, 5, i64(TOOL_CALLS_SCHEMA_VER))
		sq.bind_int64(st, 6, mtime_s * 1_000_000_000); sq.bind_text(st, 7, claude_acct)
		_ = sq.step(st); sq.finalize(st)
	}
	return sid_num
}

@(private = "file")
ppe_setup :: proc(t: ^testing.T, tag: string) -> Ppe_Test_Env {
	heap := runtime.heap_allocator()
	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	if r := fs_real(tmp); r != "" do tmp = strings.trim_right(r, "/")
	root := fmt.aprintf("%s/dh-ppe-%s-%d", strings.trim_right(tmp, "/"), tag, time.now()._nsec, allocator = heap)
	notes_dir := fmt.aprintf("%s/notes", root, allocator = heap)
	claude_dir := fmt.aprintf("%s/claude", root, allocator = heap)
	agent_dir := fmt.aprintf("%s/pi-agent", root, allocator = heap)
	proj_dir := fmt.aprintf("%s/repo", root, allocator = heap)
	os.make_directory_all(fmt.tprintf("%s/memory", notes_dir))
	os.make_directory_all(fmt.tprintf("%s/projects/repo", claude_dir))
	os.make_directory_all(fmt.tprintf("%s/extensions", agent_dir))
	os.make_directory_all(fmt.tprintf("%s/.git", proj_dir))

	if ppe_fin_events.allocator.procedure == nil do ppe_fin_events = make([dynamic]Finished_Event, heap)
	ppe_clear_events()

	env := Ppe_Test_Env{
		root                = root,
		notes_dir           = notes_dir,
		claude_dir          = claude_dir,
		agent_dir           = agent_dir,
		proj_dir            = proj_dir,
		prev_home_root      = home_root,
		prev_home_dir       = strings.clone(state.settings.home_dir, heap),
		prev_pi_path        = strings.clone(state.settings.pi_path, heap),
		prev_review_model   = strings.clone(state.settings.review_model, heap),
		prev_inv_model      = strings.clone(state.settings.investigator_model, heap),
		prev_pi_integ       = strings.clone(pi_integration_override, heap),
		prev_review_home_ov = review_home_dir_override,
		prev_learns         = state.settings.atlas_learns,
		prev_paused         = state.settings.learning_paused,
		prev_rev_dis        = state.settings.review_disabled,
		prev_launch_hook    = review_launch_hook,
		prev_synth_hook     = synth_llm_test_hook,
		prev_events         = window.test_event,
		prev_test_now       = sync.atomic_load(&atlas_problems_test_now_s),
		prev_probe_to       = pi_provider_probe_timeout,
		prev_ref_cap        = pi_provider_refresh_cap,
		prev_neg_ttl        = pi_provider_neg_ttl_s,
	}
	if v, ok := os.lookup_env("PI_CODING_AGENT_DIR", context.temp_allocator); ok {
		env.prev_pi_env = strings.clone(v, heap)
		env.prev_has_pi_env = true
	}
	if v, ok := os.lookup_env("CLAUDE_CONFIG_DIR", context.temp_allocator); ok {
		env.prev_claude_env = strings.clone(v, heap)
		env.prev_has_claude_env = true
	}

	home_root = root
	review_home_dir_override = root
	pi_integration_override = ""
	state.settings.home_dir = strings.clone(notes_dir, heap)
	state.settings.atlas_learns = true
	state.settings.learning_paused = false
	state.settings.review_disabled = false
	state.settings.pi_path = ""
	state.settings.review_model = ""
	state.settings.investigator_model = ""
	synth_llm_test_hook = nil
	window.test_event = ppe_capture_event
	os.set_env("PI_CODING_AGENT_DIR", agent_dir)
	os.set_env("CLAUDE_CONFIG_DIR", claude_dir)
	review_loop_reset(root)
	review_install_jobs_launcher()
	pending_proposals_reset_cache_for_test()
	synth_state_reset_cache_for_test()
	memory_query_db_close()

	// Seed readable Claude transcripts + memory DB with 1 recurring problem + 1 eligible synthesis cluster.
	now_s := time.time_to_unix(time.now())
	sync.atomic_store(&atlas_problems_test_now_s, now_s)
	sc_def, _ := memory_resolve_search_scope(Caller{kind = .UI}, Memory_Search{})
	canon_proj := scope_canonical_project(proj_dir, context.temp_allocator)
	tr_paths: [3]string
	for i in 0 ..< 3 {
		tr := fmt.tprintf("%s/projects/repo/s%d.jsonl", claude_dir, i)
		tr_paths[i] = tr
		tr_clean := fmt.tprintf(
			`{{"type":"user","cwd":%q,"message":{{"role":"user","content":"Always run ./build.sh test before merging."}}}}` + "\n" +
			`{{"type":"assistant","message":{{"role":"assistant","model":"claude-sonnet-4","content":[{{"type":"text","text":"Will do."}}]}}}}` + "\n",
			proj_dir,
		)
		_ = os.write_entire_file(tr, transmute([]u8)tr_clean)
	}
	env.tr_path = strings.clone(tr_paths[0], heap)

	db_path := memory_db_path(heap)
	env.db_path = db_path
	db, oerr := memory_open_db(db_path, from_worker = true)
	testing.expect_value(t, oerr, "")
	if db != nil {
		defer sq.close(db)
		src_ids: [3]i64
		for i in 0 ..< 3 {
			src_ids[i] = ppe_insert_src(db, tr_paths[i], canon_proj, sc_def.claude_account, now_s - i64(i * 3600))
			st_ins, perr := sq.prepare_any(db, "INSERT OR REPLACE INTO session_stats (source_path, harness, account_id, project_root, model, title, date_ts, max_err_streak) VALUES (?1, 'claude', ?2, ?3, 'claude-sonnet', ?4, ?5, 3)")
			if perr == "" && st_ins != nil {
				sq.bind_text(st_ins, 1, tr_paths[i])
				sq.bind_text(st_ins, 2, sc_def.claude_account)
				sq.bind_text(st_ins, 3, canon_proj)
				sq.bind_text(st_ins, 4, fmt.tprintf("Build %d", i))
				sq.bind_int64(st_ins, 5, now_s - i64((3 - i) * 3600))
				_ = sq.step(st_ins)
				sq.finalize(st_ins)
			}
		}
		for day_off in 0 ..< 3 {
			ppe_insert_tc(db, src_ids[day_off % 2], (now_s - i64(day_off) * 86400 - 600) * 1000, "build-link-err", "bash:build-fail", 1)
		}
		for k in 0 ..< 2 {
			ppe_insert_tc(db, src_ids[k], (now_s - i64(k) * 86400 - 1200) * 1000, "build-link-err", "bash:build-fail", 1)
		}
		probs, _, derr := atlas_problems_detect_ex(db, sc_def, 14, "", now_s, 0, 30, context.temp_allocator)
		testing.expect_value(t, derr, "")
		if len(probs) > 0 do env.prob_id = strings.clone(probs[0].id, heap)
	}
	return env
}

@(private = "file")
ppe_teardown :: proc(env: Ppe_Test_Env) {
	heap := runtime.heap_allocator()
	review_loop_reset("")
	pi_provider_probe_timeout = env.prev_probe_to
	pi_provider_refresh_cap = env.prev_ref_cap
	pi_provider_neg_ttl_s = env.prev_neg_ttl
	ppe_clear_events()
	window.test_event = env.prev_events
	sync.atomic_store(&atlas_problems_test_now_s, env.prev_test_now)
	review_launch_hook = env.prev_launch_hook
	synth_llm_test_hook = env.prev_synth_hook
	home_root = env.prev_home_root
	review_home_dir_override = env.prev_review_home_ov
	pi_integration_override = env.prev_pi_integ
	state.settings.home_dir = env.prev_home_dir
	state.settings.pi_path = env.prev_pi_path
	state.settings.review_model = env.prev_review_model
	state.settings.investigator_model = env.prev_inv_model
	state.settings.atlas_learns = env.prev_learns
	state.settings.learning_paused = env.prev_paused
	state.settings.review_disabled = env.prev_rev_dis
	delete(state.review_provider_error); state.review_provider_error = ""
	if env.prev_has_pi_env do os.set_env("PI_CODING_AGENT_DIR", env.prev_pi_env)
	else do os.unset_env("PI_CODING_AGENT_DIR")
	if env.prev_has_claude_env do os.set_env("CLAUDE_CONFIG_DIR", env.prev_claude_env)
	else do os.unset_env("CLAUDE_CONFIG_DIR")
	pending_proposals_reset_cache_for_test()
	synth_state_reset_cache_for_test()
	memory_query_db_close()
	_ = os.remove_all(env.root)
	for s in ([]string{env.root, env.notes_dir, env.claude_dir, env.agent_dir, env.proj_dir, env.db_path, env.tr_path, env.prob_id, env.prev_pi_env, env.prev_claude_env}) {
		delete(s, heap)
	}
}

@(private = "file")
ppe_write_fake_pi :: proc(dir, name, log_file, prob_id, list_out, baseline_rows, ext_rules: string) -> string {
	list_f := fmt.tprintf("%s/%s.list.txt", dir, name)
	json_f := fmt.tprintf("%s/%s.json.txt", dir, name)
	_ = os.write_entire_file(list_f, transmute([]u8)fmt.tprintf("%s\n", list_out))
	finding_txt := fmt.tprintf(
		"```json\n{{\"schema_version\":1,\"problem_id\":%q,\"verdict\":\"benign\",\"summary\":\"ok\",\"cause\":\"ok\",\"confidence\":\"low\",\"evidence_refs\":[],\"fix\":{{\"kind\":\"nothing_to_do\",\"target\":\"\",\"draft\":\"\"}},\"prediction\":\"none\",\"falsifier\":\"none\"}}\n```",
		prob_id,
	)
	jb := strings.builder_make(context.temp_allocator)
	strings.write_string(&jb, `{"type":"message_end","message":{"role":"assistant","content":[{"type":"text","text":`)
	json_quote(&jb, finding_txt)
	strings.write_string(&jb, `}],"usage":{"input":10,"output":5,"totalTokens":15}}}` + "\n")
	_ = os.write_entire_file(json_f, transmute([]u8)strings.to_string(jb))

	script := fmt.tprintf(`#!/bin/sh
printf 'CALL|PI_OFFLINE=%%s|NO_TOOLS=%%s|' "$PI_OFFLINE" "$DECKHAND_NO_TOOLS" >> %q
for a in "$@"; do printf '%%s ' "$a" >> %q; done
printf '\n' >> %q
if [ "$1" = "list" ]; then
  cat %q
  exit 0
fi
is_list=0
is_json=0
ext=""
prev=""
for a in "$@"; do
  if [ "$a" = "--list-models" ]; then is_list=1; fi
  if [ "$a" = "json" ] && [ "$prev" = "--mode" ]; then is_json=1; fi
  if [ "$prev" = "-e" ]; then ext="$a"; fi
  prev="$a"
done
if [ "$is_list" -eq 1 ]; then
  printf 'provider model context max-out thinking images\n'
  if [ -n %q ]; then printf '%%s\n' %q; fi
  %s
  exit 0
fi
cat > /dev/null
if [ "$is_json" -eq 1 ]; then
  cat %q
  exit 0
fi
printf '` + "```json\\n{{\"lessons\":[],\"skills\":[]}}\\n```\\n" + `'
exit 0
`, log_file, log_file, log_file, list_f, baseline_rows, baseline_rows, ext_rules, json_f)
	p := fmt.tprintf("%s/%s", dir, name)
	_ = os.write_entire_file(p, transmute([]u8)script)
	ppe_chmod_x(p)
	return p
}

// Case 1 + Adjustment 3 (fast path) + explicit text-mode review argv check.
@(test)
pi_provider_ext_builtin_fast_path_and_all_run_kinds_argv :: proc(t: ^testing.T) {
	env := ppe_setup(t, "builtin")
	defer ppe_teardown(env)
	testing.expect(t, env.prob_id != "", "problem seeded")

	cand := fmt.tprintf("%s/extensions/other-prov.js", env.agent_dir)
	_ = os.write_entire_file(cand, transmute([]u8)string(`export default function(pi) { pi.registerProvider("other", {}); }`))

	log_file := fmt.tprintf("%s/calls.log", env.root)
	fake_pi := ppe_write_fake_pi(env.root, "fake-pi.sh", log_file, env.prob_id, "No packages installed.", "anthropic claude-haiku-4-5 200K 64K yes yes", "")
	state.settings.pi_path = strings.clone(fake_pi, runtime.heap_allocator())
	state.settings.review_model = strings.clone("anthropic/claude-haiku-4-5", runtime.heap_allocator())
	state.settings.investigator_model = strings.clone("anthropic/claude-haiku-4-5", runtime.heap_allocator())

	// Explicit text-mode review argv assertion.
	txt_argv := review_build_pi_argv("/usr/bin/pi", Review_Job_Spec{model = "anthropic/claude-haiku-4-5"}, json_mode = false)
	for flag in ([]string{"--no-session", "--print", "--no-tools", "--no-mcp", "--no-extensions", "--no-skills", "--no-context-files", "--no-prompt-templates", "--no-themes"}) {
		testing.expectf(t, slice.contains(txt_argv, flag), "text-mode review argv missing %s: %v", flag, txt_argv)
	}
	testing.expect(t, !slice.contains(txt_argv, "-e"), "built-in review argv must not pass -e")

	ui := Caller{kind = .UI}
	rr, _ := review_run_apply(Review_Run{session_id = "s1", harness = "claude", project = "repo", transcript_path = env.tr_path}, ui)
	testing.expectf(t, rr.ok, "review_run failed: %s", rr.error)
	testing.expect(t, review_wait_for_idle(5 * time.Second), "review finishes")

	ir, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4001)
	testing.expectf(t, ir.ok && ir.pending, "investigate failed: %s", ir.error)
	fin, got := ppe_wait_investigate(4001)
	testing.expectf(t, got && fin.result.ok, "investigate finished ok: %s", fin.result.error)

	sr, _ := synthesis_run_apply(Synthesis_Run{}, ui)
	testing.expectf(t, sr.ok, "synthesis_run failed: %s", sr.error)
	testing.expect(t, review_wait_for_idle(5 * time.Second), "synthesis finishes")

	raw, _ := os.read_entire_file(log_file, context.temp_allocator)
	log_s := string(raw)
	lines := strings.split_lines(strings.trim_space(log_s), context.temp_allocator)

	// Fast path: neither `pi list` nor candidate probes ever run for a built-in provider.
	testing.expectf(t, !strings.contains(log_s, "|list "), "built-in fast path must never run pi list: %s", log_s)
	testing.expectf(t, !strings.contains(log_s, cand), "built-in fast path must never probe candidates: %s", log_s)

	saw_review, saw_investigate, saw_synth, probe_cnt := false, false, false, 0
	for l in lines {
		if strings.contains(l, "--list-models") {
			probe_cnt += 1
			testing.expectf(t, strings.contains(l, "PI_OFFLINE=1"), "probe must set PI_OFFLINE=1: %s", l)
			testing.expectf(t, strings.contains(l, "--no-extensions") && !strings.contains(l, " -e "), "baseline probe must not pass -e: %s", l)
			continue
		}
		for flag in ([]string{"--no-extensions", "--no-skills", "--no-context-files", "--no-prompt-templates", "--no-themes"}) {
			testing.expectf(t, strings.contains(l, flag), "model call missing %s: %s", flag, l)
		}
		testing.expectf(t, strings.contains(l, "|NO_TOOLS=1|"), "all three Atlas runs must set DECKHAND_NO_TOOLS=1: %s", l)
		testing.expectf(t, !strings.contains(l, " -e "), "built-in model call must not pass -e: %s", l)
		if strings.contains(l, "--mode json") do saw_investigate = true
		else if strings.contains(l, "--print") {
			if !saw_review do saw_review = true
			else do saw_synth = true
		}
	}
	testing.expect_value(t, probe_cnt, 1)
	testing.expect(t, saw_review && saw_investigate && saw_synth, fmt.tprintf("expected review, investigate, and synthesis calls; log:\n%s", log_s))
}

// Case 2: Static bundled manifest (antigravity, antigravity-*) resolves with ZERO probes.
@(test)
pi_provider_ext_static_manifest_antigravity :: proc(t: ^testing.T) {
	env := ppe_setup(t, "static")
	defer ppe_teardown(env)

	integ := fmt.tprintf("%s/integ", env.root)
	os.make_directory_all(fmt.tprintf("%s/extensions/antigravity", integ))
	os.make_directory_all(fmt.tprintf("%s/extensions/bridge", integ))
	_ = os.write_entire_file(fmt.tprintf("%s/extensions.json", integ), transmute([]u8)string(
		`{"extensions":[{"name":"bridge","required":true,"does":"b"},{"name":"antigravity","required":true,"providers":["antigravity","antigravity-*"],"does":"a"}]}`
	))
	pi_integration_override = strings.clone(integ, runtime.heap_allocator())

	log_file := fmt.tprintf("%s/calls.log", env.root)
	fake_pi := ppe_write_fake_pi(env.root, "fake-pi.sh", log_file, env.prob_id, "No packages installed.", "", "")
	state.settings.pi_path = strings.clone(fake_pi, runtime.heap_allocator())
	state.settings.review_model = strings.clone("antigravity-work/gemini-3-pro", runtime.heap_allocator())
	state.settings.investigator_model = strings.clone("antigravity/gemini-3-pro", runtime.heap_allocator())

	ui := Caller{kind = .UI}
	rr, _ := review_run_apply(Review_Run{session_id = "s1", harness = "claude", project = "repo", transcript_path = env.tr_path}, ui)
	testing.expectf(t, rr.ok, "review failed: %s", rr.error)
	testing.expect(t, review_wait_for_idle(5 * time.Second), "review finishes")

	ir, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4002)
	testing.expectf(t, ir.ok && ir.pending, "investigate failed: %s", ir.error)
	fin, got := ppe_wait_investigate(4002)
	testing.expectf(t, got && fin.result.ok, "investigate ok: %s", fin.result.error)

	raw, _ := os.read_entire_file(log_file, context.temp_allocator)
	log_s := string(raw)
	want_ext := fmt.tprintf("-e %s/extensions/antigravity ", integ)
	testing.expectf(t, !strings.contains(log_s, "--list-models") && !strings.contains(log_s, "|list "), "static manifest must run ZERO probes: %s", log_s)
	testing.expectf(t, strings.contains(log_s, want_ext), "expected %q in log: %s", want_ext, log_s)
	testing.expectf(t, !strings.contains(log_s, "extensions/bridge"), "must never load bridge: %s", log_s)
}

// Case 3: Third-party package via `pi list` + pre-filter + cache hit + settings.json invalidation.
@(test)
pi_provider_ext_third_party_prefilter_cache_and_invalidation :: proc(t: ^testing.T) {
	env := ppe_setup(t, "thirdparty")
	defer ppe_teardown(env)

	pkg_dir := fmt.tprintf("%s/npm/node_modules/acme-prov", env.agent_dir)
	os.make_directory_all(fmt.tprintf("%s/dist", pkg_dir))
	_ = os.write_entire_file(fmt.tprintf("%s/dist/prov.js", pkg_dir), transmute([]u8)string(`export default function(pi) { pi.registerProvider("acme", {}); }`))

	unrel_pkg := fmt.tprintf("%s/npm/node_modules/unrelated-pkg", env.agent_dir)
	os.make_directory_all(unrel_pkg)
	_ = os.write_entire_file(fmt.tprintf("%s/index.js", unrel_pkg), transmute([]u8)string(`export default function(pi) { pi.on("turn_start", () => {}); }`))

	// Project package in pi list output MUST be ignored.
	proj_pkg := fmt.tprintf("%s/proj-only-pkg", env.root)
	os.make_directory_all(proj_pkg)
	_ = os.write_entire_file(fmt.tprintf("%s/index.js", proj_pkg), transmute([]u8)string(`export default function(pi) { pi.registerProvider("projprov", {}); }`))

	noise_js := fmt.tprintf("%s/extensions/noise.js", env.agent_dir)
	_ = os.write_entire_file(noise_js, transmute([]u8)string(`export default function() {}`))

	settings_path := fmt.tprintf("%s/settings.json", env.agent_dir)
	_ = os.write_entire_file(settings_path, transmute([]u8)string(`{"packages":["npm:acme-prov@1.2.3","npm:unrelated-pkg"]}`))

	list_out := fmt.tprintf("User packages:\n  npm:acme-prov@1.2.3\n    %s\n  npm:unrelated-pkg\n    %s\n\nProject packages:\n  ./proj-only\n    %s", pkg_dir, unrel_pkg, proj_pkg)
	ext_rules := fmt.tprintf(`if [ "$ext" = %q ]; then printf 'acme m1 128K 16K yes no\n'; fi`, pkg_dir)
	log_file := fmt.tprintf("%s/calls.log", env.root)
	fake_pi := ppe_write_fake_pi(env.root, "fake-pi.sh", log_file, env.prob_id, list_out, "anthropic claude-haiku-4-5 200K 64K yes yes", ext_rules)
	state.settings.pi_path = strings.clone(fake_pi, runtime.heap_allocator())
	state.settings.investigator_model = strings.clone("acme/m1", runtime.heap_allocator())

	ui := Caller{kind = .UI}
	ir1, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4010)
	testing.expectf(t, ir1.ok && ir1.pending, "run1 launch: %s", ir1.error)
	fin1, got1 := ppe_wait_investigate(4010)
	testing.expectf(t, got1 && fin1.result.ok, "run1 ok: %s", fin1.result.error)

	raw1, _ := os.read_entire_file(log_file, context.temp_allocator)
	log1 := string(raw1)
	testing.expectf(t, !strings.contains(log1, "npm:"), "must never pass npm: spec to -e: %s", log1)
	testing.expectf(t, !strings.contains(log1, "unrelated-pkg") && !strings.contains(log1, "noise.js") && !strings.contains(log1, "proj-only-pkg"), "pre-filter & user-only scope must skip unrelated & project packages: %s", log1)
	testing.expectf(t, strings.contains(log1, fmt.tprintf("-e %s --model acme/m1", pkg_dir)), "must pass resolved local package path: %s", log1)

	cache_path := fmt.tprintf("%s/metrics/pi-provider-map.json", env.root)
	st: posix.stat_t
	s_ok := posix.stat(strings.clone_to_cstring(cache_path, context.temp_allocator), &st) == .OK
	testing.expect(t, s_ok, "cache file written")
	if s_ok {
		perms := st.st_mode & {.IRUSR, .IWUSR, .IXUSR, .IRGRP, .IWGRP, .IXGRP, .IROTH, .IWOTH, .IXOTH}
		testing.expect_value(t, perms, posix.mode_t{.IRUSR, .IWUSR})
	}

	// Second run hits cache -> ZERO probes and ZERO `pi list` calls.
	_ = os.write_entire_file(log_file, nil)
	ir2, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4011)
	testing.expectf(t, ir2.ok && ir2.pending, "run2 launch: %s", ir2.error)
	fin2, got2 := ppe_wait_investigate(4011)
	testing.expectf(t, got2 && fin2.result.ok, "run2 ok: %s", fin2.result.error)
	raw2, _ := os.read_entire_file(log_file, context.temp_allocator)
	testing.expectf(t, !strings.contains(string(raw2), "--list-models") && !strings.contains(string(raw2), "|list "), "second run must hit cache without probing: %s", string(raw2))

	// Editing settings.json invalidates cache and re-probes.
	_ = os.write_entire_file(settings_path, transmute([]u8)string(`{"packages":["npm:acme-prov@1.2.3","npm:unrelated-pkg"],"defaultProvider":"acme"}`))
	_ = os.write_entire_file(log_file, nil)
	ir3, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4012)
	testing.expectf(t, ir3.ok && ir3.pending, "run3 launch: %s", ir3.error)
	fin3, got3 := ppe_wait_investigate(4012)
	testing.expectf(t, got3 && fin3.result.ok, "run3 ok: %s", fin3.result.error)
	raw3, _ := os.read_entire_file(log_file, context.temp_allocator)
	testing.expectf(t, strings.contains(string(raw3), "--list-models"), "editing settings.json must invalidate cache: %s", string(raw3))
}

// Case 4 + Adjustments 2, 4, filtered package rule: fail-closed, surfaced reasons, no forever queue.
@(test)
pi_provider_ext_fail_closed_surfaces_and_no_forever_queue :: proc(t: ^testing.T) {
	env := ppe_setup(t, "fail")
	defer ppe_teardown(env)
	ui := Caller{kind = .UI}

	unrel := fmt.tprintf("%s/extensions/no-prov.js", env.agent_dir)
	_ = os.write_entire_file(unrel, transmute([]u8)string(`export default function() {}`))

	log_file := fmt.tprintf("%s/calls.log", env.root)
	fake_pi := ppe_write_fake_pi(env.root, "fake-pi.sh", log_file, env.prob_id, "No packages installed.", "anthropic claude-haiku-4-5 200K 64K yes yes", "")
	state.settings.pi_path = strings.clone(fake_pi, runtime.heap_allocator())
	state.settings.review_model = strings.clone("missing-prov/m1", runtime.heap_allocator())
	state.settings.investigator_model = strings.clone("missing-prov/m1", runtime.heap_allocator())

	// 1. Unknown provider: review skips (not queued forever, 0 budget), synthesis skips Step 2,
	//    atlas_overview & state.review_provider_error surface reason, investigate refuses with same reason.
	review_session_record_activity(901, "claude", env.proj_dir, env.tr_path, 2, 1)
	review_on_session_closed(901, "claude", env.proj_dir)
	testing.expect(t, review_wait_for_idle(5 * time.Second), "review finishes skipped")
	testing.expect_value(t, len(review_pending_queue), 0)
	used_after, _ := review_budget_used_24h()
	testing.expect_value(t, used_after, 0)

	raw_u, _ := os.read_entire_file(log_file, context.temp_allocator)
	testing.expectf(t, !strings.contains(string(raw_u), "no-prov.js"), "must NOT probe non-registerProvider extension on miss: %s", string(raw_u))

	atlas_live_state_sync()
	testing.expectf(t, strings.contains(state.review_provider_error, "Reviews paused: no pi extension provides 'missing-prov'"), "state.review_provider_error: %s", state.review_provider_error)
	ov_res, _ := atlas_overview_apply(Atlas_Overview{}, ui)
	testing.expect(t, ov_res.ok, ov_res.error)
	testing.expectf(t, strings.contains(ov_res.data, "Reviews paused: no pi extension provides 'missing-prov'"), "atlas_overview must surface pause reason: %s", ov_res.data)

	// Synthesis skips Step 2 cleanly when review provider cannot be resolved (0 budget burned).
	sr_u, _ := synthesis_run_apply(Synthesis_Run{}, ui)
	testing.expect(t, sr_u.ok, sr_u.error)
	testing.expect(t, review_wait_for_idle(5 * time.Second), "synthesis finishes step1_only")
	used_after_synth, _ := review_budget_used_24h()
	testing.expect_value(t, used_after_synth, 0)

	ir_u, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4020)
	testing.expectf(t, ir_u.ok && ir_u.pending, "investigate launch: %s", ir_u.error)
	fin_u, got_u := ppe_wait_investigate(4020)
	testing.expectf(t, got_u && !fin_u.result.ok && strings.contains(fin_u.result.error, "no pi extension provides 'missing-prov'"), "investigate must refuse with same reason: %s", fin_u.result.error)

	// 2. Ambiguous: two extensions register same provider -> refuses naming both.
	dup_a := fmt.tprintf("%s/extensions/dup-a.js", env.agent_dir)
	dup_b := fmt.tprintf("%s/extensions/dup-b.js", env.agent_dir)
	_ = os.write_entire_file(dup_a, transmute([]u8)string(`export default function(pi) { pi.registerProvider("dup", {}); }`))
	_ = os.write_entire_file(dup_b, transmute([]u8)string(`export default function(pi) { pi.registerProvider("dup", {}); }`))
	dup_rules := fmt.tprintf(`if [ "$ext" = %q ] || [ "$ext" = %q ]; then printf 'dup m1 128K 16K yes no\n'; fi`, dup_a, dup_b)
	fake_dup := ppe_write_fake_pi(env.root, "fake-dup.sh", log_file, env.prob_id, "No packages installed.", "anthropic claude-haiku-4-5 200K 64K yes yes", dup_rules)
	state.settings.pi_path = strings.clone(fake_dup, runtime.heap_allocator())
	state.settings.investigator_model = strings.clone("dup/m1", runtime.heap_allocator())

	ir_d, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4021)
	testing.expect(t, ir_d.ok && ir_d.pending, ir_d.error)
	fin_d, got_d := ppe_wait_investigate(4021)
	testing.expectf(t, got_d && !fin_d.result.ok && strings.contains(fin_d.result.error, "dup-a.js") && strings.contains(fin_d.result.error, "dup-b.js"), "ambiguous refusal must name both entries: %s", fin_d.result.error)

	// 3. Filtered package in `pi list` -> fails closed explaining Atlas can't load part of a package.
	_ = os.remove(dup_a); _ = os.remove(dup_b)
	fpkg := fmt.tprintf("%s/npm/node_modules/filt-pkg", env.agent_dir)
	os.make_directory_all(fpkg)
	_ = os.write_entire_file(fmt.tprintf("%s/index.js", fpkg), transmute([]u8)string(`export default function(pi) { pi.registerProvider("fprov", {}); }`))
	filt_list := fmt.tprintf("User packages:\n  npm:filt-pkg (filtered)\n    %s", fpkg)
	filt_rules := fmt.tprintf(`if [ "$ext" = %q ]; then printf 'fprov m1 128K 16K yes no\n'; fi`, fpkg)
	fake_filt := ppe_write_fake_pi(env.root, "fake-filt.sh", log_file, env.prob_id, filt_list, "anthropic claude-haiku-4-5 200K 64K yes yes", filt_rules)
	state.settings.pi_path = strings.clone(fake_filt, runtime.heap_allocator())
	state.settings.investigator_model = strings.clone("fprov/m1", runtime.heap_allocator())

	ir_f, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4022)
	testing.expect(t, ir_f.ok && ir_f.pending, ir_f.error)
	fin_f, got_f := ppe_wait_investigate(4022)
	testing.expectf(t, got_f && !fin_f.result.ok && strings.contains(fin_f.result.error, "extension filter"), "filtered package must fail closed: %s", fin_f.result.error)

	// 4. ODIN_TEST && pi_path == "" refuses without spawning anything.
	state.settings.pi_path = ""
	ir_np, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4023)
	testing.expect(t, !ir_np.ok, "empty pi_path in test must refuse")
}

// Probe timeout kills its entire process group (grandchild included) and leaves nothing behind.
@(test)
pi_provider_ext_probe_timeout_kills_process_group :: proc(t: ^testing.T) {
	env := ppe_setup(t, "timeout")
	defer ppe_teardown(env)
	pi_provider_probe_timeout = 200 * time.Millisecond

	gc_file := fmt.tprintf("%s/gc.pid", env.root)
	hang_pi := fmt.tprintf("%s/hang-pi.sh", env.root)
	script := fmt.tprintf("#!/bin/sh\nsleep 60 </dev/null >/dev/null 2>&1 &\necho $! > %q\nexec sleep 60\n", gc_file)
	_ = os.write_entire_file(hang_pi, transmute([]u8)script)
	ppe_chmod_x(hang_pi)

	state.settings.pi_path = strings.clone(hang_pi, runtime.heap_allocator())
	state.settings.investigator_model = strings.clone("anthropic/claude-haiku-4-5", runtime.heap_allocator())

	ui := Caller{kind = .UI}
	ir, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4030)
	testing.expectf(t, ir.ok && ir.pending, "timeout test launch: %s", ir.error)
	fin, got := ppe_wait_investigate(4030, timeout = 3 * time.Second)
	testing.expectf(t, got && !fin.result.ok && strings.contains(fin.result.error, "timed out"), "probe timeout must fail closed: %s", fin.result.error)

	// Verify grandchild in the probe's process group was killed (zero leaked processes).
	gc_raw, gerr := os.read_entire_file(gc_file, context.temp_allocator)
	testing.expect(t, gerr == nil, "grandchild pid recorded")
	if gerr == nil {
		gc_pid, pok := strconv.parse_int(strings.trim_space(string(gc_raw)))
		testing.expect(t, pok && gc_pid > 1, "valid grandchild pid")
		if pok && gc_pid > 1 {
			// Give OS a brief moment to clean up killed process table entry.
			dead := false
			for _ in 0 ..< 20 {
				if posix.kill(posix.pid_t(gc_pid), posix.Signal(0)) != .OK && posix.errno() == .ESRCH {
					dead = true
					break
				}
				time.sleep(25 * time.Millisecond)
			}
			testing.expectf(t, dead, "grandchild pid %d must be dead after probe timeout", gc_pid)
		}
	}
}

// Item 1 (C1): No latched pause — fail, install provider, close next session -> review launches & clears error;
// plus re-choosing the same review_model triggers a fresh resolve.
@(test)
pi_provider_ext_no_latched_pause_and_recovery :: proc(t: ^testing.T) {
	env := ppe_setup(t, "recover")
	defer ppe_teardown(env)

	list_f := fmt.tprintf("%s/dyn.list.txt", env.root)
	rules_f := fmt.tprintf("%s/dyn.rules.sh", env.root)
	log_file := fmt.tprintf("%s/calls.log", env.root)
	_ = os.write_entire_file(list_f, transmute([]u8)string("No packages installed.\n"))
	_ = os.write_entire_file(rules_f, transmute([]u8)string(""))
	fake_pi := ppe_write_fake_pi(env.root, "dyn-pi.sh", log_file, env.prob_id, "No packages installed.", "anthropic claude-haiku-4-5 200K 64K yes yes", fmt.tprintf(". %q", rules_f))
	list_f = fmt.tprintf("%s/dyn-pi.sh.list.txt", env.root)

	state.settings.pi_path = strings.clone(fake_pi, runtime.heap_allocator())
	state.settings.review_model = strings.clone("recov/m1", runtime.heap_allocator())

	// 1. First session close fails closed (provider missing) and surfaces error.
	review_session_record_activity(101, "claude", env.proj_dir, env.tr_path, 2, 1)
	review_on_session_closed(101, "claude", env.proj_dir)
	testing.expect(t, review_wait_for_idle(5 * time.Second), "first review finishes skipped")
	atlas_live_state_sync()
	testing.expectf(t, strings.contains(state.review_provider_error, "no pi extension provides 'recov'"), "expected missing error: %s", state.review_provider_error)

	// 2. "Install" the provider (pkg + settings.json + pi list output) without restarting or changing model.
	pkg := fmt.tprintf("%s/npm/node_modules/recov-pkg", env.agent_dir)
	os.make_directory_all(pkg)
	_ = os.write_entire_file(fmt.tprintf("%s/package.json", pkg), transmute([]u8)string(`{"name":"recov-pkg","version":"1.0.0"}`))
	_ = os.write_entire_file(fmt.tprintf("%s/index.js", pkg), transmute([]u8)string(`export default function(pi) { pi.registerProvider("recov", {}); }`))
	_ = os.write_entire_file(fmt.tprintf("%s/settings.json", env.agent_dir), transmute([]u8)string(`{"packages":["npm:recov-pkg"]}`))
	_ = os.write_entire_file(list_f, transmute([]u8)fmt.tprintf("User packages:\n  npm:recov-pkg\n    %s\n", pkg))
	_ = os.write_entire_file(rules_f, transmute([]u8)fmt.tprintf(`if [ "$ext" = %q ]; then printf 'recov m1 128K 16K yes no\n'; fi` + "\n", pkg))

	// 3. Close next session -> automatic review MUST launch (no latched pause!) and clear error.
	_ = os.write_entire_file(log_file, nil)
	tr2 := fmt.tprintf("%s/projects/repo/s1.jsonl", env.claude_dir)
	review_session_record_activity(102, "claude", env.proj_dir, tr2, 2, 1)
	review_on_session_closed(102, "claude", env.proj_dir)
	testing.expect(t, review_wait_for_idle(5 * time.Second), "second review finishes")
	atlas_live_state_sync()
	testing.expect_value(t, state.review_provider_error, "")
	raw_log, _ := os.read_entire_file(log_file, context.temp_allocator)
	testing.expectf(t, strings.contains(string(raw_log), fmt.tprintf("-e %s --model recov/m1", pkg)), "review must launch after install: %s", string(raw_log))

	// 4. Re-choosing the same review_model triggers a fresh resolve (re-probes even when cache is warm).
	_ = os.write_entire_file(log_file, nil)
	res_same := run_command(Set_Review_Model{model = "recov/m1"}, Caller{kind = .UI})
	testing.expect(t, res_same.ok, "re-choosing same model ok")
	saw_refresh := false
	for _ in 0 ..< 150 {
		if raw_same, rerr := os.read_entire_file(log_file, context.temp_allocator); rerr == nil && strings.contains(string(raw_same), "--list-models") {
			saw_refresh = true
			break
		}
		time.sleep(20 * time.Millisecond)
	}
	pi_provider_shutdown()
	testing.expect(t, saw_refresh, "re-choosing same review_model must trigger fresh resolve")

	// 5. Negative "nobody provides X" cache expires after pi_provider_neg_ttl_s and re-probes even without settings.json change.
	pi_provider_neg_ttl_s = 0
	state.settings.investigator_model = strings.clone("ttlprov/m1", runtime.heap_allocator())
	ir_m1, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, Caller{kind = .UI}, request_id = 4035)
	testing.expect(t, ir_m1.ok && ir_m1.pending, ir_m1.error)
	fin_m1, got_m1 := ppe_wait_investigate(4035)
	testing.expectf(t, got_m1 && !fin_m1.result.ok && strings.contains(fin_m1.result.error, "no pi extension provides 'ttlprov'"), "initial miss: %s", fin_m1.result.error)
	_ = os.write_entire_file(rules_f, transmute([]u8)fmt.tprintf(`if [ "$ext" = %q ]; then printf 'ttlprov m1 128K 16K yes no\n'; fi` + "\n", pkg))
	ir_m2, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, Caller{kind = .UI}, request_id = 4036)
	testing.expect(t, ir_m2.ok && ir_m2.pending, ir_m2.error)
	fin_m2, got_m2 := ppe_wait_investigate(4036)
	testing.expectf(t, got_m2 && fin_m2.result.ok, "expired negative TTL must re-probe and succeed: %s", fin_m2.result.error)
}

// Item 2 (C2): Quit/shutdown while a fake probe hangs (warm-up holding probe_mu + worker waiting) returns in ~1s.
@(test)
pi_provider_ext_shutdown_does_not_wait_on_hanging_probe :: proc(t: ^testing.T) {
	env := ppe_setup(t, "shut")
	defer ppe_teardown(env)
	pi_provider_probe_timeout = 15 * time.Second

	started_f := fmt.tprintf("%s/probe-started", env.root)
	hang_pi := fmt.tprintf("%s/hang-shut.sh", env.root)
	_ = os.write_entire_file(hang_pi, transmute([]u8)fmt.tprintf("#!/bin/sh\necho 1 > %q\nexec sleep 60\n", started_f))
	ppe_chmod_x(hang_pi)

	state.settings.pi_path = strings.clone(hang_pi, runtime.heap_allocator())
	state.settings.review_model = strings.clone("anthropic/claude-haiku-4-5", runtime.heap_allocator())
	state.settings.investigator_model = strings.clone("anthropic/claude-haiku-4-5", runtime.heap_allocator())

	pi_provider_warmup_startup()
	// Wait until warm-up has actually spawned the hanging probe and holds probe_mu.
	got_start := false
	for _ in 0 ..< 100 {
		if path_kind(started_f) == .File { got_start = true; break }
		time.sleep(20 * time.Millisecond)
	}
	testing.expect(t, got_start, "warm-up probe started")

	// Start an investigation worker that will wait on probe_mu.
	ir, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, Caller{kind = .UI}, request_id = 4040)
	testing.expectf(t, ir.ok && ir.pending, "investigate started: %s", ir.error)
	time.sleep(50 * time.Millisecond)

	t0 := time.tick_now()
	review_shutdown()
	elapsed := time.tick_since(t0)
	testing.expectf(t, elapsed < 1500 * time.Millisecond, "review_shutdown must not wait on hanging probe (took %v)", elapsed)
}

// Item 4 (I2 + C5): Unambiguous or refuse (failing candidate / stderr load error / cap hit refuses even when
// another matches, naming the failing candidate; successful candidates are cached per-candidate on retry).
@(test)
pi_provider_ext_unambiguous_refusal_and_per_candidate_cache :: proc(t: ^testing.T) {
	env := ppe_setup(t, "unamb")
	defer ppe_teardown(env)
	ui := Caller{kind = .UI}

	good := fmt.tprintf("%s/extensions/a-good.js", env.agent_dir)
	bad := fmt.tprintf("%s/extensions/b-bad.js", env.agent_dir)
	_ = os.write_entire_file(good, transmute([]u8)string(`export default function(pi) { pi.registerProvider("acme", {}); }`))
	_ = os.write_entire_file(bad, transmute([]u8)string(`export default function(pi) { pi.registerProvider("other", {}); }`))

	mode_f := fmt.tprintf("%s/bad.mode", env.root)
	log_file := fmt.tprintf("%s/calls.log", env.root)
	_ = os.write_entire_file(mode_f, transmute([]u8)string("exit1"))

	rules := fmt.tprintf(
		`if [ "$ext" = %q ]; then printf 'acme m1 128K 16K yes no\n'; fi
if [ "$ext" = %q ]; then
  m=$(cat %q)
  if [ "$m" = "exit1" ]; then exit 1; fi
  if [ "$m" = "stderr" ]; then echo "Failed to load extension: boom" >&2; fi
  if [ "$m" = "slow" ]; then sleep 0.25; fi
fi`, good, bad, mode_f)
	fake_pi := ppe_write_fake_pi(env.root, "unamb-pi.sh", log_file, env.prob_id, "No packages installed.", "anthropic claude-haiku-4-5 200K 64K yes yes", rules)
	state.settings.pi_path = strings.clone(fake_pi, runtime.heap_allocator())
	state.settings.investigator_model = strings.clone("acme/m1", runtime.heap_allocator())

	// 1. bad.js exits 1 while good.js matches acme -> MUST refuse naming bad.js.
	ir1, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4050)
	testing.expect(t, ir1.ok && ir1.pending, ir1.error)
	fin1, got1 := ppe_wait_investigate(4050)
	testing.expectf(t, got1 && !fin1.result.ok && strings.contains(fin1.result.error, "b-bad.js"), "must refuse naming failing candidate: %s", fin1.result.error)

	// 2. bad.js exits 0 with "Failed to load extension" on stderr -> MUST still refuse naming bad.js,
	//    AND good.js must be reused from per-candidate cache (not re-probed)!
	_ = os.write_entire_file(mode_f, transmute([]u8)string("stderr"))
	_ = os.write_entire_file(log_file, nil)
	ir2, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4051)
	testing.expect(t, ir2.ok && ir2.pending, ir2.error)
	fin2, got2 := ppe_wait_investigate(4051)
	testing.expectf(t, got2 && !fin2.result.ok && strings.contains(fin2.result.error, "b-bad.js"), "stderr load error must refuse naming bad.js: %s", fin2.result.error)
	raw2, _ := os.read_entire_file(log_file, context.temp_allocator)
	testing.expectf(t, !strings.contains(string(raw2), "a-good.js") && strings.contains(string(raw2), "b-bad.js"), "per-candidate cache must reuse good.js and retry only bad.js: %s", string(raw2))

	// 3. bad.js now succeeds cleanly -> good.js still not re-probed, only bad.js retried, and run succeeds!
	_ = os.write_entire_file(mode_f, transmute([]u8)string("ok"))
	_ = os.write_entire_file(log_file, nil)
	ir3, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4052)
	testing.expect(t, ir3.ok && ir3.pending, ir3.error)
	fin3, got3 := ppe_wait_investigate(4052)
	testing.expectf(t, got3 && fin3.result.ok, "succeeds once bad.js recovers: %s", fin3.result.error)
	raw3, _ := os.read_entire_file(log_file, context.temp_allocator)
	testing.expectf(t, !strings.contains(string(raw3), fmt.tprintf("-e %s --list-models", good)), "good.js must not be re-probed: %s", string(raw3))

	// 4. Refresh cap hit before probing a new candidate -> MUST refuse naming the unprobed candidate even though good.js matches acme!
	_ = os.write_entire_file(mode_f, transmute([]u8)string("slow"))
	_ = os.write_entire_file(bad, transmute([]u8)string(`export default function(pi) { pi.registerProvider("other-slow", {}); }`))
	unprobed := fmt.tprintf("%s/extensions/c-unprobed.js", env.agent_dir)
	_ = os.write_entire_file(unprobed, transmute([]u8)string(`export default function(pi) { pi.registerProvider("other2", {}); }`))
	pi_provider_refresh_cap = 200 * time.Millisecond
	ir4, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4053)
	testing.expect(t, ir4.ok && ir4.pending, ir4.error)
	fin4, got4 := ppe_wait_investigate(4053)
	cap_ok := (strings.contains(fin4.result.error, "b-bad.js") && strings.contains(fin4.result.error, "timed out")) ||
		(strings.contains(fin4.result.error, "c-unprobed.js") && strings.contains(fin4.result.error, "refresh limit"))
	testing.expectf(t, got4 && !fin4.result.ok && cap_ok, "timeout/refresh cap hit must refuse naming offending candidate: %s", fin4.result.error)
}

// Items 5 (I3) & 7 (I6): Real Mac setup (bridge + pi-subagents with prompts-only object + -builtin:mcp),
// -/! excludes, local include, top-level symlink realpath, real extension filter refusal, unsupported syntax refusal.
@(test)
pi_provider_ext_settings_filters_includes_symlinks_and_real_setup :: proc(t: ^testing.T) {
	env := ppe_setup(t, "settings")
	defer ppe_teardown(env)
	ui := Caller{kind = .UI}

	bridge_pkg := fmt.tprintf("%s/npm/node_modules/claude-bridge-pkg", env.agent_dir)
	sub_pkg := fmt.tprintf("%s/npm/node_modules/pi-subagents", env.agent_dir)
	os.make_directory_all(bridge_pkg)
	os.make_directory_all(sub_pkg)
	_ = os.write_entire_file(fmt.tprintf("%s/package.json", bridge_pkg), transmute([]u8)string(`{"name":"claude-bridge-pkg","version":"1.0.0"}`))
	_ = os.write_entire_file(fmt.tprintf("%s/index.js", bridge_pkg), transmute([]u8)string(`export default function(pi) { pi.registerProvider("claude-bridge", {}); }`))
	_ = os.write_entire_file(fmt.tprintf("%s/package.json", sub_pkg), transmute([]u8)string(`{"name":"pi-subagents","version":"1.0.0"}`))
	_ = os.write_entire_file(fmt.tprintf("%s/index.js", sub_pkg), transmute([]u8)string(`// registerProvider mention in helper`))

	// Excluded candidates that would otherwise conflict with claude-bridge.
	dis_ext := fmt.tprintf("%s/extensions/disabled.js", env.agent_dir)
	skip_ext := fmt.tprintf("%s/extensions/skip-dup.js", env.agent_dir)
	_ = os.write_entire_file(dis_ext, transmute([]u8)string(`export default function(pi) { pi.registerProvider("claude-bridge", {}); }`))
	_ = os.write_entire_file(skip_ext, transmute([]u8)string(`export default function(pi) { pi.registerProvider("claude-bridge", {}); }`))

	// Top-level symlink in <agent_dir>/extensions/ -> external file.
	sym_target := fmt.tprintf("%s/ext-outside/sym-prov.js", env.root)
	os.make_directory_all(fmt.tprintf("%s/ext-outside", env.root))
	_ = os.write_entire_file(sym_target, transmute([]u8)string(`export default function(pi) { pi.registerProvider("symprov", {}); }`))
	_ = posix.symlink(strings.clone_to_cstring(sym_target, context.temp_allocator), strings.clone_to_cstring(fmt.tprintf("%s/extensions/sym-link.js", env.agent_dir), context.temp_allocator))

	// Local include outside <agent_dir>/extensions/.
	inc_ext := fmt.tprintf("%s/ext-outside/local-inc.js", env.root)
	_ = os.write_entire_file(inc_ext, transmute([]u8)string(`export default function(pi) { pi.registerProvider("incprov", {}); }`))

	settings_path := fmt.tprintf("%s/settings.json", env.agent_dir)
	settings_json := fmt.tprintf(
		`{{"packages":["npm:claude-bridge-pkg",{{"source":"npm:pi-subagents","prompts":["-prompts/x.md"]}}],"extensions":["-builtin:mcp","-extensions/disabled.js","!skip-*.js",%q]}}`,
		inc_ext,
	)
	_ = os.write_entire_file(settings_path, transmute([]u8)settings_json)

	list_out := fmt.tprintf("User packages:\n  npm:claude-bridge-pkg\n    %s\n  npm:pi-subagents (filtered)\n    %s", bridge_pkg, sub_pkg)
	rules := fmt.tprintf(
		`if [ "$ext" = %q ]; then printf 'claude-bridge m1 128K 16K yes no\nclaude-bridge-work m2 128K 16K yes no\n'; fi
if [ "$ext" = %q ] || [ "$ext" = %q ]; then printf 'claude-bridge m1 128K 16K yes no\n'; fi
if [ "$ext" = %q ]; then printf 'symprov m1 128K 16K yes no\n'; fi
if [ "$ext" = %q ]; then printf 'incprov m1 128K 16K yes no\n'; fi`,
		bridge_pkg, dis_ext, skip_ext, sym_target, inc_ext,
	)
	log_file := fmt.tprintf("%s/calls.log", env.root)
	fake_pi := ppe_write_fake_pi(env.root, "real-pi.sh", log_file, env.prob_id, list_out, "anthropic claude-haiku-4-5 200K 64K yes yes", rules)
	state.settings.pi_path = strings.clone(fake_pi, runtime.heap_allocator())

	// 1. Real Mac setup resolves claude-bridge-work to bridge_pkg (pi-subagents prompts-only ok, -builtin:mcp ok, excludes skipped).
	state.settings.investigator_model = strings.clone("claude-bridge-work/m2", runtime.heap_allocator())
	ir1, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4060)
	testing.expect(t, ir1.ok && ir1.pending, ir1.error)
	fin1, got1 := ppe_wait_investigate(4060)
	testing.expectf(t, got1 && fin1.result.ok, "real setup must resolve cleanly: %s", fin1.result.error)
	raw1, _ := os.read_entire_file(log_file, context.temp_allocator)
	testing.expectf(t, strings.contains(string(raw1), fmt.tprintf("-e %s --model claude-bridge-work/m2", bridge_pkg)), "must use bridge_pkg: %s", string(raw1))
	testing.expectf(t, !strings.contains(string(raw1), "disabled.js") && !strings.contains(string(raw1), "skip-dup.js"), "excluded extensions must never be probed: %s", string(raw1))

	// 2. Top-level symlink resolves via realpath.
	state.settings.investigator_model = strings.clone("symprov/m1", runtime.heap_allocator())
	ir2, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4061)
	testing.expect(t, ir2.ok && ir2.pending, ir2.error)
	fin2, got2 := ppe_wait_investigate(4061)
	testing.expectf(t, got2 && fin2.result.ok, "symlink extension must resolve: %s", fin2.result.error)

	// 3. Local include entry resolves.
	state.settings.investigator_model = strings.clone("incprov/m1", runtime.heap_allocator())
	ir3, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4062)
	testing.expect(t, ir3.ok && ir3.pending, ir3.error)
	fin3, got3 := ppe_wait_investigate(4062)
	testing.expectf(t, got3 && fin3.result.ok, "local include extension must resolve: %s", fin3.result.error)

	// 4. Package with actual `extensions` filter key in settings.json refuses with extension filter message.
	_ = os.write_entire_file(settings_path, transmute([]u8)string(`{"packages":[{"source":"npm:pi-subagents","extensions":["index.js"]}]}`))
	_ = os.write_entire_file(fmt.tprintf("%s/index.js", sub_pkg), transmute([]u8)string(`export default function(pi) { pi.registerProvider("subfilt", {}); }`))
	rules_sub := fmt.tprintf(`if [ "$ext" = %q ]; then printf 'subfilt m1 128K 16K yes no\n'; fi`, sub_pkg)
	fake_sub := ppe_write_fake_pi(env.root, "subfilt-pi.sh", log_file, env.prob_id, list_out, "anthropic claude-haiku-4-5 200K 64K yes yes", rules_sub)
	state.settings.pi_path = strings.clone(fake_sub, runtime.heap_allocator())
	state.settings.investigator_model = strings.clone("subfilt/m1", runtime.heap_allocator())
	ir_sf, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4064)
	testing.expect(t, ir_sf.ok && ir_sf.pending, ir_sf.error)
	fin_sf, got_sf := ppe_wait_investigate(4064)
	testing.expectf(t, got_sf && !fin_sf.result.ok && strings.contains(fin_sf.result.error, "extension filter"), "real extensions key must refuse: %s", fin_sf.result.error)

	// 5. Unsupported syntax in settings.json extensions refuses naming the entry.
	state.settings.pi_path = strings.clone(fake_pi, runtime.heap_allocator())
	_ = os.write_entire_file(settings_path, transmute([]u8)string(`{"extensions":["!**/nested.js"]}`))
	state.settings.investigator_model = strings.clone("claude-bridge/m1", runtime.heap_allocator())
	ir4, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4063)
	testing.expect(t, ir4.ok && ir4.pending, ir4.error)
	fin4, got4 := ppe_wait_investigate(4063)
	testing.expectf(t, got4 && !fin4.result.ok && strings.contains(fin4.result.error, "!**/nested.js"), "unsupported syntax must refuse naming entry: %s", fin4.result.error)
}

// Items 6 (C3/I4) & 8 (C4): package.json rewrite invalidates cache, pre-spawn check catches removed registerProvider,
// and normal exit (code 0) still kills surviving background children in probe's process group.
@(test)
pi_provider_ext_pkg_json_invalidation_and_normal_exit_pgroup :: proc(t: ^testing.T) {
	env := ppe_setup(t, "inval")
	defer ppe_teardown(env)
	ui := Caller{kind = .UI}

	pkg := fmt.tprintf("%s/npm/node_modules/upd-pkg", env.agent_dir)
	os.make_directory_all(pkg)
	pkg_json := fmt.tprintf("%s/package.json", pkg)
	pkg_js := fmt.tprintf("%s/index.js", pkg)
	_ = os.write_entire_file(pkg_json, transmute([]u8)string(`{"name":"upd-pkg","version":"1.0.0"}`))
	_ = os.write_entire_file(pkg_js, transmute([]u8)string(`export default function(pi) { pi.registerProvider("updprov", {}); }`))
	_ = os.write_entire_file(fmt.tprintf("%s/settings.json", env.agent_dir), transmute([]u8)string(`{"packages":["npm:upd-pkg"]}`))

	gc_file := fmt.tprintf("%s/norm-gc.pid", env.root)
	log_file := fmt.tprintf("%s/calls.log", env.root)
	list_out := fmt.tprintf("User packages:\n  npm:upd-pkg\n    %s", pkg)
	rules := fmt.tprintf(
		`if [ "$ext" = %q ]; then
  sleep 60 </dev/null >/dev/null 2>&1 &
  echo $! > %q
  printf 'updprov m1 128K 16K yes no\n'
fi`, pkg, gc_file)
	fake_pi := ppe_write_fake_pi(env.root, "upd-pi.sh", log_file, env.prob_id, list_out, "anthropic claude-haiku-4-5 200K 64K yes yes", rules)
	state.settings.pi_path = strings.clone(fake_pi, runtime.heap_allocator())
	state.settings.investigator_model = strings.clone("updprov/m1", runtime.heap_allocator())

	// 1. Run 1 resolves and kills grandchild even on normal exit 0 (C4).
	ir1, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4070)
	testing.expect(t, ir1.ok && ir1.pending, ir1.error)
	fin1, got1 := ppe_wait_investigate(4070)
	testing.expectf(t, got1 && fin1.result.ok, "run1 ok: %s", fin1.result.error)
	if gc_raw, gerr := os.read_entire_file(gc_file, context.temp_allocator); gerr == nil {
		if gc_pid, pok := strconv.parse_int(strings.trim_space(string(gc_raw))); pok && gc_pid > 1 {
			dead := false
			for _ in 0 ..< 20 {
				if posix.kill(posix.pid_t(gc_pid), posix.Signal(0)) != .OK && posix.errno() == .ESRCH { dead = true; break }
				time.sleep(25 * time.Millisecond)
			}
			testing.expectf(t, dead, "grandchild pid %d must be dead after normal probe exit", gc_pid)
		}
	}

	// 2. Rewrite package.json (simulating `pi update`, changing size) without touching settings.json -> invalidates cache!
	_ = os.write_entire_file(pkg_json, transmute([]u8)string(`{"name":"upd-pkg","version":"1.0.1-updated"}`))
	_ = os.write_entire_file(log_file, nil)
	ir2, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4071)
	testing.expect(t, ir2.ok && ir2.pending, ir2.error)
	fin2, got2 := ppe_wait_investigate(4071)
	testing.expectf(t, got2 && fin2.result.ok, "run2 ok: %s", fin2.result.error)
	raw2, _ := os.read_entire_file(log_file, context.temp_allocator)
	testing.expectf(t, strings.contains(string(raw2), "--list-models"), "rewriting package.json must invalidate cache: %s", string(raw2))

	// 3. Remove registerProvider from index.js without touching package.json -> pre-spawn check fails and re-resolves!
	_ = os.write_entire_file(pkg_js, transmute([]u8)string(`export default function() {}`))
	ir3, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4072)
	testing.expect(t, ir3.ok && ir3.pending, ir3.error)
	fin3, got3 := ppe_wait_investigate(4072)
	testing.expectf(t, got3 && !fin3.result.ok && strings.contains(fin3.result.error, "no pi extension provides 'updprov'"), "pre-spawn check must catch removed registerProvider: %s", fin3.result.error)
}

// Round-2 #1: Synthesis provider refusal records skipped_provider (NOT step1_only) and must NOT
// consume the cluster's 7-day cooldown, so once the provider is installed synthesis runs immediately.
@(test)
pi_provider_ext_synthesis_refusal_does_not_burn_cooldown :: proc(t: ^testing.T) {
	env := ppe_setup(t, "synthcd")
	defer ppe_teardown(env)
	ui := Caller{kind = .UI}

	rules_f := fmt.tprintf("%s/synth.rules.sh", env.root)
	log_file := fmt.tprintf("%s/calls.log", env.root)
	_ = os.write_entire_file(rules_f, transmute([]u8)string(""))
	fake_pi := ppe_write_fake_pi(env.root, "synth-pi.sh", log_file, env.prob_id, "No packages installed.", "anthropic claude-haiku-4-5 200K 64K yes yes", fmt.tprintf(". %q", rules_f))
	list_f := fmt.tprintf("%s/synth-pi.sh.list.txt", env.root)
	state.settings.pi_path = strings.clone(fake_pi, runtime.heap_allocator())
	state.settings.review_model = strings.clone("synthprov/m1", runtime.heap_allocator())

	// 1. Provider missing -> synthesis finishes skipped_provider without burning the 7-day cooldown.
	sr1, _ := synthesis_run_apply(Synthesis_Run{}, ui)
	testing.expectf(t, sr1.ok, "synthesis1 launch: %s", sr1.error)
	testing.expect(t, review_wait_for_idle(5 * time.Second), "synthesis1 finishes")
	st1, serr1 := synth_state_load(context.temp_allocator)
	testing.expect_value(t, serr1, "")
	testing.expect_value(t, len(st1.clusters), 1)
	if len(st1.clusters) == 1 {
		testing.expect_value(t, st1.clusters[0].last_status, "skipped_provider")
		testing.expect_value(t, st1.clusters[0].last_run_ts, i64(0))
	}

	// 2. Install the provider -> next synthesis_run_apply runs the Step 2 model immediately (no 7-day wait!).
	pkg := fmt.tprintf("%s/npm/node_modules/synth-pkg", env.agent_dir)
	os.make_directory_all(pkg)
	_ = os.write_entire_file(fmt.tprintf("%s/package.json", pkg), transmute([]u8)string(`{"name":"synth-pkg","version":"1.0.0"}`))
	_ = os.write_entire_file(fmt.tprintf("%s/index.js", pkg), transmute([]u8)string(`export default function(pi) { pi.registerProvider("synthprov", {}); }`))
	_ = os.write_entire_file(fmt.tprintf("%s/settings.json", env.agent_dir), transmute([]u8)string(`{"packages":["npm:synth-pkg"]}`))
	_ = os.write_entire_file(list_f, transmute([]u8)fmt.tprintf("User packages:\n  npm:synth-pkg\n    %s\n", pkg))
	_ = os.write_entire_file(rules_f, transmute([]u8)fmt.tprintf(`if [ "$ext" = %q ]; then printf 'synthprov m1 128K 16K yes no\n'; fi` + "\n", pkg))

	_ = os.write_entire_file(log_file, nil)
	sr2, _ := synthesis_run_apply(Synthesis_Run{}, ui)
	testing.expectf(t, sr2.ok, "synthesis2 launch after provider installed: %s", sr2.error)
	testing.expect(t, review_wait_for_idle(5 * time.Second), "synthesis2 finishes")
	raw_log, _ := os.read_entire_file(log_file, context.temp_allocator)
	testing.expectf(t, strings.contains(string(raw_log), fmt.tprintf("|NO_TOOLS=1|--no-session --print")) && strings.contains(string(raw_log), fmt.tprintf("-e %s --model synthprov/m1", pkg)), "synthesis Step 2 must run immediately with no 7-day wait: %s", string(raw_log))
}
