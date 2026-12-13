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
	prev_home_root, prev_home_dir, prev_pi_path, prev_atlas_model, prev_review_model, prev_inv_model: string,
	prev_pi_integ, prev_pi_env, prev_claude_env: string,
	prev_has_pi_env, prev_has_claude_env: bool,
	prev_learns, prev_paused, prev_rev_dis: bool,
	prev_events:      proc(Event),
	prev_test_now:    i64,
	prev_probe_to:    time.Duration,
	prev_ref_cap:     time.Duration,
	prev_byte_cap:    i64,
	prev_file_cap:    int,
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
ppe_wait_investigate :: proc(req_id: u64, timeout := 20 * time.Second) -> (Finished_Event, bool) {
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
		sq.bind_text(st, 4, sess_id); sq.bind_int64(st, 5, i64(TOOL_CALLS_NORMALIZER_VER))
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
		prev_atlas_model    = strings.clone(state.settings.atlas_model, heap),
		prev_review_model   = strings.clone(state.settings.review_model, heap),
		prev_inv_model      = strings.clone(state.settings.investigator_model, heap),
		prev_pi_integ       = strings.clone(pi_integration_override, heap),
		prev_learns         = state.settings.atlas_learns,
		prev_paused         = state.settings.learning_paused,
		prev_rev_dis        = state.settings.review_disabled,
		prev_events         = window.test_event,
		prev_test_now       = sync.atomic_load(&atlas_problems_test_now_s),
		prev_probe_to       = pi_provider_probe_timeout,
		prev_ref_cap        = pi_provider_refresh_cap,
		prev_byte_cap       = pi_provider_prefilter_byte_cap,
		prev_file_cap       = pi_provider_prefilter_file_cap,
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
	pi_integration_override = ""
	state.settings.home_dir = strings.clone(notes_dir, heap)
	state.settings.atlas_learns = true
	state.settings.learning_paused = false
	state.settings.review_disabled = false
	state.settings.pi_path = ""
	state.settings.atlas_model = ""
	state.settings.review_model = ""
	state.settings.investigator_model = ""
	window.test_event = ppe_capture_event
	os.set_env("PI_CODING_AGENT_DIR", agent_dir)
	os.set_env("CLAUDE_CONFIG_DIR", claude_dir)
	atlas_runner_reset(root)
	atlas_runner_install_jobs_launcher()
	pending_proposals_reset_cache_for_test()
	memory_query_db_close()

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
	testing.cleanup(t, proc(p: rawptr) {
		env := (^Ppe_Test_Env)(p)
		ppe_teardown(env^)
		free(env, runtime.heap_allocator())
	}, new_clone(env, heap))
	return env
}

@(private = "file")
ppe_teardown :: proc(env: Ppe_Test_Env) {
	heap := runtime.heap_allocator()
	atlas_runner_reset("")
	pi_provider_probe_timeout = env.prev_probe_to
	pi_provider_refresh_cap = env.prev_ref_cap
	pi_provider_prefilter_byte_cap = env.prev_byte_cap
	pi_provider_prefilter_file_cap = env.prev_file_cap
	ppe_clear_events()
	window.test_event = env.prev_events
	sync.atomic_store(&atlas_problems_test_now_s, env.prev_test_now)
	home_root = env.prev_home_root
	pi_integration_override = env.prev_pi_integ
	state.settings.home_dir = env.prev_home_dir
	state.settings.pi_path = env.prev_pi_path
	delete(state.settings.atlas_model)
	state.settings.atlas_model = env.prev_atlas_model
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
		"```json\n{{\"schema_version\":1,\"problem_id\":%q,\"verdict\":\"benign\",\"summary\":\"ok\",\"cause\":\"ok\",\"confidence\":\"low\",\"evidence_refs\":[],\"fix\":{{\"kind\":\"nothing_to_do\",\"target\":\"\",\"op\":\"\",\"trigger_kind\":\"\",\"trigger_key\":\"\",\"content\":\"\"}},\"prediction\":\"none\",\"falsifier\":\"none\"}}\n```",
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

// Built-in fast path + both Atlas run kinds' argv & DECKHAND_NO_TOOLS=1 + explicit text-mode review argv.
@(test)
pi_provider_ext_builtin_fast_path_and_all_run_kinds_argv :: proc(t: ^testing.T) {
	env := ppe_setup(t, "builtin")
	testing.expect(t, env.prob_id != "", "problem seeded")

	log_file := fmt.tprintf("%s/calls.log", env.root)
	fake_pi := ppe_write_fake_pi(env.root, "fake-pi.sh", log_file, env.prob_id, "No packages installed.", "anthropic claude-haiku-4-5 200K 64K yes yes", "")
	state.settings.pi_path = strings.clone(fake_pi, runtime.heap_allocator())
	state.settings.review_model = strings.clone("anthropic/claude-haiku-4-5", runtime.heap_allocator())
	state.settings.investigator_model = strings.clone("anthropic/claude-haiku-4-5", runtime.heap_allocator())

	txt_argv := review_build_pi_argv("/usr/bin/pi", "anthropic/claude-haiku-4-5", json_mode = false)
	for flag in ([]string{"--no-session", "--print", "--no-tools", "--no-mcp", "--no-extensions", "--no-skills", "--no-context-files", "--no-prompt-templates", "--no-themes"}) {
		testing.expectf(t, slice.contains(txt_argv, flag), "text-mode argv missing %s: %v", flag, txt_argv)
	}
	testing.expect(t, !slice.contains(txt_argv, "-e"), "built-in argv must not pass -e")

	ui := Caller{kind = .UI}
	ir, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4001)
	testing.expectf(t, ir.ok && ir.pending, "investigate failed: %s", ir.error)
	fin, got := ppe_wait_investigate(4001)
	testing.expectf(t, got && fin.result.ok, "investigate finished ok: %s", fin.result.error)

	raw, _ := os.read_entire_file(log_file, context.temp_allocator)
	log_s := string(raw)
	lines := strings.split_lines(strings.trim_space(log_s), context.temp_allocator)

	// Built-in fast path never runs `pi list` or probes third-party packages.
	testing.expectf(t, !strings.contains(log_s, "|list "), "built-in fast path must never run pi list: %s", log_s)

	saw_investigate, probe_cnt := false, 0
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
		testing.expectf(t, strings.contains(l, "|NO_TOOLS=1|"), "every Atlas run must set DECKHAND_NO_TOOLS=1: %s", l)
		testing.expectf(t, !strings.contains(l, " -e "), "built-in model call must not pass -e: %s", l)
		if strings.contains(l, "--mode json") {
			saw_investigate = true
		}
	}
	testing.expect_value(t, probe_cnt, 1) // resolves fresh per run
	testing.expect(t, saw_investigate, fmt.tprintf("expected investigate call; log:\n%s", log_s))
}

// Static bundled manifest (antigravity, antigravity-*) resolves with ZERO probes.
@(test)
pi_provider_ext_static_manifest_antigravity :: proc(t: ^testing.T) {
	env := ppe_setup(t, "static")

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

// Provider found only as a loose extension in <agentDir>/extensions/ is NEVER probed or loaded;
// refuses with the package message (naming it via text-only hint), surfaces pause reason, spends 0 budget.
@(test)
pi_provider_ext_loose_only_refuses_with_package_message :: proc(t: ^testing.T) {
	env := ppe_setup(t, "loose")
	ui := Caller{kind = .UI}

	loose := fmt.tprintf("%s/extensions/my-loose-prov.ts", env.agent_dir)
	_ = os.write_entire_file(loose, transmute([]u8)string(`export default function(pi) { pi.registerProvider("looseprov", {}); }`))

	log_file := fmt.tprintf("%s/calls.log", env.root)
	fake_pi := ppe_write_fake_pi(env.root, "fake-pi.sh", log_file, env.prob_id, "No packages installed.", "anthropic claude-haiku-4-5 200K 64K yes yes", "")
	state.settings.pi_path = strings.clone(fake_pi, runtime.heap_allocator())
	state.settings.review_model = strings.clone("looseprov/m1", runtime.heap_allocator())
	state.settings.investigator_model = strings.clone("looseprov/m1", runtime.heap_allocator())

	ir, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4020)
	testing.expect(t, ir.ok && ir.pending, ir.error)
	fin, got := ppe_wait_investigate(4020)
	testing.expectf(t, got && !fin.result.ok && strings.contains(fin.result.error, "No pi package provides 'looseprov'") && strings.contains(fin.result.error, "pi install") && strings.contains(fin.result.error, "my-loose-prov.ts"), "investigate must refuse with package message: %s", fin.result.error)
	queued_left, _, _ := atlas_runner_queue_stats()
	testing.expect_value(t, queued_left, 0)
	used_after, _ := review_budget_used_24h()
	testing.expect_value(t, used_after, 0)

	raw_log, _ := os.read_entire_file(log_file, context.temp_allocator)
	testing.expectf(t, !strings.contains(string(raw_log), "my-loose-prov.ts"), "loose extension must never be probed or loaded: %s", string(raw_log))

	atlas_live_state_sync()
	testing.expectf(t, strings.contains(state.review_provider_error, "No pi package provides 'looseprov'") && strings.contains(state.review_provider_error, "pi install") && strings.contains(state.review_provider_error, "my-loose-prov.ts"), "state.review_provider_error: %s", state.review_provider_error)
	ov_res, _ := atlas_overview_apply(Atlas_Overview{}, ui)
	testing.expect(t, ov_res.ok && strings.contains(ov_res.data, "No pi package provides 'looseprov'"), ov_res.data)

	// Empty pi_path in test refuses without spawning anything.
	state.settings.pi_path = ""
	ir_np, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4021)
	testing.expect(t, !ir_np.ok, "empty pi_path in test must refuse")
}

// A filtered package (settings.json `extensions` or `autoload` key) containing registerProvider is
// never probed and refuses naming it; a filtered package without registerProvider does not refuse.
@(test)
pi_provider_ext_filtered_package_with_register_provider_refuses :: proc(t: ^testing.T) {
	env := ppe_setup(t, "filtered")
	ui := Caller{kind = .UI}

	fpkg := fmt.tprintf("%s/npm/node_modules/filt-pkg", env.agent_dir)
	os.make_directory_all(fpkg)
	_ = os.write_entire_file(fmt.tprintf("%s/index.js", fpkg), transmute([]u8)string(`export default function(pi) { pi.registerProvider("fprov", {}); }`))
	_ = os.write_entire_file(fmt.tprintf("%s/settings.json", env.agent_dir), transmute([]u8)string(`{"packages":[{"source":"npm:filt-pkg","extensions":["index.js"]}]}`))

	list_out := fmt.tprintf("User packages:\n  npm:filt-pkg (filtered)\n    %s", fpkg)
	log_file := fmt.tprintf("%s/calls.log", env.root)
	fake_pi := ppe_write_fake_pi(env.root, "filt-pi.sh", log_file, env.prob_id, list_out, "anthropic claude-haiku-4-5 200K 64K yes yes", "")
	state.settings.pi_path = strings.clone(fake_pi, runtime.heap_allocator())
	state.settings.investigator_model = strings.clone("fprov/m1", runtime.heap_allocator())

	ir1, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4030)
	testing.expect(t, ir1.ok && ir1.pending, ir1.error)
	fin1, got1 := ppe_wait_investigate(4030)
	testing.expectf(t, got1 && !fin1.result.ok && strings.contains(fin1.result.error, "filt-pkg") && strings.contains(fin1.result.error, "extension filter"), "extensions-filtered package must refuse naming it: %s", fin1.result.error)
	raw1, _ := os.read_entire_file(log_file, context.temp_allocator)
	testing.expectf(t, !strings.contains(string(raw1), fmt.tprintf("-e %s", fpkg)), "filtered package must NEVER be probed: %s", string(raw1))

	// `autoload` key also refuses without probing.
	_ = os.write_entire_file(fmt.tprintf("%s/settings.json", env.agent_dir), transmute([]u8)string(`{"packages":[{"source":"npm:filt-pkg","autoload":false}]}`))
	_ = os.write_entire_file(log_file, nil)
	ir2, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4031)
	testing.expect(t, ir2.ok && ir2.pending, ir2.error)
	fin2, got2 := ppe_wait_investigate(4031)
	testing.expectf(t, got2 && !fin2.result.ok && strings.contains(fin2.result.error, "filt-pkg") && strings.contains(fin2.result.error, "extension filter"), "autoload-filtered package must refuse naming it: %s", fin2.result.error)
	raw2, _ := os.read_entire_file(log_file, context.temp_allocator)
	testing.expectf(t, !strings.contains(string(raw2), fmt.tprintf("-e %s", fpkg)), "autoload-filtered package must NEVER be probed: %s", string(raw2))
}

// A package pre-filter scan that hits the byte cap or file cap refuses naming the package.
@(test)
pi_provider_ext_incomplete_scan_refuses :: proc(t: ^testing.T) {
	env := ppe_setup(t, "scanlim")
	ui := Caller{kind = .UI}

	big_pkg := fmt.tprintf("%s/npm/node_modules/big-pkg", env.agent_dir)
	os.make_directory_all(big_pkg)
	_ = os.write_entire_file(fmt.tprintf("%s/index.js", big_pkg), transmute([]u8)string(strings.repeat("x", 512, context.temp_allocator)))

	list_out := fmt.tprintf("User packages:\n  npm:big-pkg\n    %s", big_pkg)
	log_file := fmt.tprintf("%s/calls.log", env.root)
	fake_pi := ppe_write_fake_pi(env.root, "lim-pi.sh", log_file, env.prob_id, list_out, "anthropic claude-haiku-4-5 200K 64K yes yes", "")
	state.settings.pi_path = strings.clone(fake_pi, runtime.heap_allocator())
	state.settings.investigator_model = strings.clone("anyprov/m1", runtime.heap_allocator())

	// 1. Byte cap exceeded without seeing registerProvider -> refuses naming big-pkg.
	pi_provider_prefilter_byte_cap = 128
	ir1, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4040)
	testing.expect(t, ir1.ok && ir1.pending, ir1.error)
	fin1, got1 := ppe_wait_investigate(4040)
	testing.expectf(t, got1 && !fin1.result.ok && strings.contains(fin1.result.error, "big-pkg") && strings.contains(fin1.result.error, "limit"), "byte-cap hit must refuse naming package: %s", fin1.result.error)

	// 2. File cap exceeded -> refuses naming big-pkg.
	pi_provider_prefilter_byte_cap = 4 * 1024 * 1024
	pi_provider_prefilter_file_cap = 2
	for i in 0 ..< 4 {
		_ = os.write_entire_file(fmt.tprintf("%s/f%d.js", big_pkg, i), transmute([]u8)string("export const n = 1;"))
	}
	ir2, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4041)
	testing.expect(t, ir2.ok && ir2.pending, ir2.error)
	fin2, got2 := ppe_wait_investigate(4041)
	testing.expectf(t, got2 && !fin2.result.ok && strings.contains(fin2.result.error, "big-pkg") && strings.contains(fin2.result.error, "limit"), "file-cap hit must refuse naming package: %s", fin2.result.error)
}

// Two packages providing the same provider refuse naming both; a candidate probe failure (exit 1
// or stderr "Failed to load extension") refuses naming the package even when another matches.
@(test)
pi_provider_ext_two_packages_and_probe_failure_refuse :: proc(t: ^testing.T) {
	env := ppe_setup(t, "ambig")
	ui := Caller{kind = .UI}

	pkg_a := fmt.tprintf("%s/npm/node_modules/pkg-a", env.agent_dir)
	pkg_b := fmt.tprintf("%s/npm/node_modules/pkg-b", env.agent_dir)
	os.make_directory_all(pkg_a)
	os.make_directory_all(pkg_b)
	_ = os.write_entire_file(fmt.tprintf("%s/index.js", pkg_a), transmute([]u8)string(`export default function(pi) { pi.registerProvider("dup", {}); }`))
	_ = os.write_entire_file(fmt.tprintf("%s/index.js", pkg_b), transmute([]u8)string(`export default function(pi) { pi.registerProvider("dup", {}); }`))

	list_out := fmt.tprintf("User packages:\n  npm:pkg-a\n    %s\n  npm:pkg-b\n    %s", pkg_a, pkg_b)
	mode_f := fmt.tprintf("%s/b.mode", env.root)
	log_file := fmt.tprintf("%s/calls.log", env.root)
	_ = os.write_entire_file(mode_f, transmute([]u8)string("dup"))
	rules := fmt.tprintf(
		`if [ "$ext" = %q ]; then printf 'dup m1 128K 16K yes no\n'; fi
if [ "$ext" = %q ]; then
  m=$(cat %q)
  if [ "$m" = "dup" ]; then printf 'dup m1 128K 16K yes no\n'; fi
  if [ "$m" = "exit1" ]; then exit 1; fi
  if [ "$m" = "stderr" ]; then echo "Failed to load extension: boom" >&2; fi
fi`, pkg_a, pkg_b, mode_f)
	fake_pi := ppe_write_fake_pi(env.root, "dup-pi.sh", log_file, env.prob_id, list_out, "anthropic claude-haiku-4-5 200K 64K yes yes", rules)
	state.settings.pi_path = strings.clone(fake_pi, runtime.heap_allocator())
	state.settings.investigator_model = strings.clone("dup/m1", runtime.heap_allocator())

	// 1. Two packages both provide `dup` -> refuses naming both.
	ir1, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4050)
	testing.expect(t, ir1.ok && ir1.pending, ir1.error)
	fin1, got1 := ppe_wait_investigate(4050)
	testing.expectf(t, got1 && !fin1.result.ok && strings.contains(fin1.result.error, "pkg-a") && strings.contains(fin1.result.error, "pkg-b"), "two packages must refuse naming both: %s", fin1.result.error)

	// 2. pkg-b exits 1 while pkg-a matches `dup` -> refuses naming pkg-b.
	_ = os.write_entire_file(mode_f, transmute([]u8)string("exit1"))
	ir2, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4051)
	testing.expect(t, ir2.ok && ir2.pending, ir2.error)
	fin2, got2 := ppe_wait_investigate(4051)
	testing.expectf(t, got2 && !fin2.result.ok && strings.contains(fin2.result.error, "pkg-b"), "probe exit 1 must refuse naming pkg-b: %s", fin2.result.error)

	// 3. pkg-b exits 0 with stderr "Failed to load extension" -> refuses naming pkg-b.
	_ = os.write_entire_file(mode_f, transmute([]u8)string("stderr"))
	ir3, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4052)
	testing.expect(t, ir3.ok && ir3.pending, ir3.error)
	fin3, got3 := ppe_wait_investigate(4052)
	testing.expectf(t, got3 && !fin3.result.ok && strings.contains(fin3.result.error, "pkg-b"), "stderr load error must refuse naming pkg-b: %s", fin3.result.error)
}

// Real-Mac setup: bridge package (claude-bridge, claude-bridge-work) + pi-subagents (prompts-only
// object entry containing registerProvider, exiting 0 with no provider) + extensions: ["-builtin:mcp"]
// + unrelated/project/loose entries resolves cleanly to the bridge package.
@(test)
pi_provider_ext_real_mac_setup_resolves_to_bridge :: proc(t: ^testing.T) {
	env := ppe_setup(t, "realmac")
	ui := Caller{kind = .UI}

	bridge_pkg := fmt.tprintf("%s/npm/node_modules/claude-bridge-pkg", env.agent_dir)
	sub_pkg := fmt.tprintf("%s/npm/node_modules/pi-subagents", env.agent_dir)
	unrel_pkg := fmt.tprintf("%s/npm/node_modules/unrelated-pkg", env.agent_dir)
	proj_pkg := fmt.tprintf("%s/proj-only-pkg", env.root)
	os.make_directory_all(bridge_pkg)
	os.make_directory_all(sub_pkg)
	os.make_directory_all(unrel_pkg)
	os.make_directory_all(proj_pkg)
	_ = os.write_entire_file(fmt.tprintf("%s/index.js", bridge_pkg), transmute([]u8)string(`export default function(pi) { pi.registerProvider("claude-bridge", {}); }`))
	_ = os.write_entire_file(fmt.tprintf("%s/index.js", sub_pkg), transmute([]u8)string(`// mentions registerProvider; adds no provider`))
	_ = os.write_entire_file(fmt.tprintf("%s/index.js", unrel_pkg), transmute([]u8)string(`export default function() {}`))
	_ = os.write_entire_file(fmt.tprintf("%s/index.js", proj_pkg), transmute([]u8)string(`export default function(pi) { pi.registerProvider("claude-bridge-work", {}); }`))
	// Loose extension override is ignored under the lenient packages-only rule.
	_ = os.write_entire_file(fmt.tprintf("%s/extensions/loose-override.js", env.agent_dir), transmute([]u8)string(`export default function(pi) { pi.registerProvider("claude-bridge-work", {}); }`))

	tk_write(fmt.tprintf("%s/settings.json", env.agent_dir), `{"packages":["npm:claude-bridge-pkg",{"source":"npm:pi-subagents","prompts":["-prompts/x.md"]},"npm:unrelated-pkg"],"extensions":["-builtin:mcp"]}`)

	list_out := fmt.tprintf(
		"User packages:\n  npm:claude-bridge-pkg\n    %s\n  npm:pi-subagents (filtered)\n    %s\n  npm:unrelated-pkg\n    %s\n\nProject packages:\n  ./proj-only\n    %s",
		bridge_pkg, sub_pkg, unrel_pkg, proj_pkg,
	)
	rules := fmt.tprintf(`if [ "$ext" = %q ]; then printf 'claude-bridge m1 128K 16K yes no\nclaude-bridge-work m2 128K 16K yes no\n'; fi`, bridge_pkg)
	log_file := fmt.tprintf("%s/calls.log", env.root)
	fake_pi := ppe_write_fake_pi(env.root, "real-pi.sh", log_file, env.prob_id, list_out, "anthropic claude-haiku-4-5 200K 64K yes yes", rules)
	state.settings.pi_path = strings.clone(fake_pi, runtime.heap_allocator())
	state.settings.investigator_model = strings.clone("claude-bridge-work/m2", runtime.heap_allocator())

	ir, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4060)
	testing.expect(t, ir.ok && ir.pending, ir.error)
	fin, got := ppe_wait_investigate(4060)
	testing.expectf(t, got && fin.result.ok, "real Mac setup must resolve to bridge_pkg: %s", fin.result.error)
	raw_log, _ := os.read_entire_file(log_file, context.temp_allocator)
	log_s := string(raw_log)
	testing.expectf(t, strings.contains(log_s, fmt.tprintf("-e %s --model claude-bridge-work/m2", bridge_pkg)), "must load bridge_pkg: %s", log_s)
	testing.expectf(t, !strings.contains(log_s, "npm:") && !strings.contains(log_s, "unrelated-pkg") && !strings.contains(log_s, "proj-only-pkg") && !strings.contains(log_s, "loose-override.js"), "must not probe unrelated, project, or loose extensions: %s", log_s)
}

// Probe timeout AND normal exit kill the entire probe process group (grandchild included).
@(test)
pi_provider_ext_probe_timeout_kills_process_group :: proc(t: ^testing.T) {
	env := ppe_setup(t, "pgroup")
	ui := Caller{kind = .UI}

	// 1. Timeout kills grandchild.
	pi_provider_probe_timeout = 200 * time.Millisecond
	gc_file := fmt.tprintf("%s/gc.pid", env.root)
	hang_pi := fmt.tprintf("%s/hang-pi.sh", env.root)
	_ = os.write_entire_file(hang_pi, transmute([]u8)fmt.tprintf("#!/bin/sh\nsleep 60 </dev/null >/dev/null 2>&1 &\necho $! > %q\nexec sleep 60\n", gc_file))
	ppe_chmod_x(hang_pi)

	state.settings.pi_path = strings.clone(hang_pi, runtime.heap_allocator())
	state.settings.investigator_model = strings.clone("anthropic/claude-haiku-4-5", runtime.heap_allocator())

	ir, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4070)
	testing.expectf(t, ir.ok && ir.pending, "timeout launch: %s", ir.error)
	fin, got := ppe_wait_investigate(4070, timeout = 3 * time.Second)
	testing.expectf(t, got && !fin.result.ok && strings.contains(fin.result.error, "timed out"), "probe timeout must fail closed: %s", fin.result.error)

	check_dead :: proc(t: ^testing.T, pid_file, label: string) {
		raw, gerr := os.read_entire_file(pid_file, context.temp_allocator)
		testing.expect(t, gerr == nil, label)
		if gerr != nil do return
		gc_pid, pok := strconv.parse_int(strings.trim_space(string(raw)))
		testing.expect(t, pok && gc_pid > 1, label)
		if !pok || gc_pid <= 1 do return
		dead := false
		for _ in 0 ..< 20 {
			if posix.kill(posix.pid_t(gc_pid), posix.Signal(0)) != .OK && posix.errno() == .ESRCH { dead = true; break }
			time.sleep(25 * time.Millisecond)
		}
		testing.expectf(t, dead, "%s: grandchild pid %d must be dead", label, gc_pid)
	}
	check_dead(t, gc_file, "timeout")

	// 2. Normal exit (code 0) also kills surviving grandchild before reaping leader.
	pi_provider_probe_timeout = 5 * time.Second
	gc_norm := fmt.tprintf("%s/norm-gc.pid", env.root)
	log_file := fmt.tprintf("%s/calls.log", env.root)
	pkg := fmt.tprintf("%s/npm/node_modules/norm-pkg", env.agent_dir)
	os.make_directory_all(pkg)
	_ = os.write_entire_file(fmt.tprintf("%s/index.js", pkg), transmute([]u8)string(`export default function(pi) { pi.registerProvider("normprov", {}); }`))
	list_out := fmt.tprintf("User packages:\n  npm:norm-pkg\n    %s", pkg)
	rules := fmt.tprintf("if [ \"$ext\" = %q ]; then sleep 60 </dev/null >/dev/null 2>&1 & echo $! > %q; printf 'normprov m1 128K 16K yes no\\n'; fi", pkg, gc_norm)
	norm_pi := ppe_write_fake_pi(env.root, "norm-pi.sh", log_file, env.prob_id, list_out, "anthropic claude-haiku-4-5 200K 64K yes yes", rules)
	state.settings.pi_path = strings.clone(norm_pi, runtime.heap_allocator())
	state.settings.investigator_model = strings.clone("normprov/m1", runtime.heap_allocator())

	ir2, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4071)
	testing.expect(t, ir2.ok && ir2.pending, ir2.error)
	fin2, got2 := ppe_wait_investigate(4071)
	testing.expectf(t, got2 && fin2.result.ok, "normal exit ok: %s", fin2.result.error)
	check_dead(t, gc_norm, "normal exit")
}

// A run whose probe hangs stops promptly when review_shutdown() is called.
@(test)
pi_provider_ext_hanging_probe_stops_promptly_on_shutdown :: proc(t: ^testing.T) {
	env := ppe_setup(t, "shut")
	pi_provider_probe_timeout = 15 * time.Second

	started_f := fmt.tprintf("%s/probe-started", env.root)
	hang_pi := fmt.tprintf("%s/hang-shut.sh", env.root)
	_ = os.write_entire_file(hang_pi, transmute([]u8)fmt.tprintf("#!/bin/sh\necho 1 > %q\nexec sleep 60\n", started_f))
	ppe_chmod_x(hang_pi)

	state.settings.pi_path = strings.clone(hang_pi, runtime.heap_allocator())
	state.settings.investigator_model = strings.clone("anthropic/claude-haiku-4-5", runtime.heap_allocator())

	ir, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, Caller{kind = .UI}, request_id = 4080)
	testing.expectf(t, ir.ok && ir.pending, "investigate started: %s", ir.error)
	got_start := false
	for _ in 0 ..< 1000 {
		if path_kind(started_f) == .File { got_start = true; break }
		time.sleep(20 * time.Millisecond)
	}
	testing.expect(t, got_start, "probe started")

	t0 := time.tick_now()
	atlas_runner_shutdown()
	elapsed := time.tick_since(t0)
	testing.expectf(t, elapsed < 5 * time.Second, "atlas_runner_shutdown must stop hanging probe promptly (took %v)", elapsed)
}

// Harness Health & provider-error sync with investigator_model and Set_Investigator_Model:
// (a) atlas_model fails provider resolution -> Set_Investigator_Model("good/m") clears paused error;
// (b) atlas_model = "good/m", investigator_model = "badprov/m2" fails -> snapshot blames "badprov/m2".
@(test)
pi_provider_ext_investigator_model_health_sync :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := ppe_setup(t, "inv-health-sync")
	defer {
		for &n in state.notices.items do notice_free(&n)
		delete(state.notices.items)
		state.notices.items = nil
	}
	ui := Caller{kind = .UI}

	log_file := fmt.tprintf("%s/calls.log", env.root)
	fake_pi := ppe_write_fake_pi(env.root, "fake-pi.sh", log_file, env.prob_id, "No packages installed.", "good m 200K 64K yes yes", "")
	state.settings.pi_path = strings.clone(fake_pi, runtime.heap_allocator())

	// (a) atlas_model = "badprov/m1" (investigator_model unset) fails provider resolution ->
	// Set_Investigator_Model("good/m") must clear the paused provider error immediately.
	testing.expect(t, run_command(Set_Atlas_Model{model = "badprov/m1"}, ui).ok, "set atlas_model")
	testing.expect(t, run_command(Set_Investigator_Model{model = ""}, ui).ok, "unset investigator_model")

	ir1, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4090)
	testing.expectf(t, ir1.ok && ir1.pending, "launch a: %s", ir1.error)
	fin1, got1 := ppe_wait_investigate(4090)
	testing.expectf(t, got1 && !fin1.result.ok && strings.contains(fin1.result.error, "No pi package provides 'badprov'"), "a must fail on badprov: %s", fin1.result.error)

	atlas_live_state_sync()
	hh_a := atlas_health_snapshot(context.temp_allocator)
	testing.expectf(t, hh_a.paused && hh_a.kind == "provider" && hh_a.model == "badprov/m1", "a snapshot paused on badprov/m1: %v", hh_a)
	testing.expectf(t, strings.contains(state.review_provider_error, "badprov"), "a review_provider_error populated: %q", state.review_provider_error)

	testing.expect(t, run_command(Set_Investigator_Model{model = "good/m"}, ui).ok, "switch investigator_model to good/m")
	hh_cleared := atlas_health_snapshot(context.temp_allocator)
	testing.expectf(t, !hh_cleared.paused && hh_cleared.kind == "ok" && hh_cleared.model == "good/m", "Set_Investigator_Model must clear paused provider error: %v", hh_cleared)
	testing.expect_value(t, state.review_provider_error, "")
	testing.expect_value(t, state.auth_paused_model, "")

	// Also verify auth-pause on fallback atlas_model clears when switching investigator_model.
	testing.expect(t, run_command(Set_Investigator_Model{model = ""}, ui).ok, "clear investigator_model")
	atlas_health_record_outcome("badprov/m1", "failed", `{"type":"error","status":401,"errorCode":"token_expired","message":"OAuth token expired"}`, "401 token expired")
	atlas_live_state_sync()
	testing.expect_value(t, state.auth_paused_model, "badprov/m1")
	testing.expect(t, run_command(Set_Investigator_Model{model = "good/m"}, ui).ok, "switch investigator_model after auth pause")
	testing.expect_value(t, state.auth_paused_model, "")
	testing.expect_value(t, state.review_provider_error, "")

	// (b) atlas_model = "good/m", investigator_model = "badprov/m2" fails ->
	// atlas_health_snapshot().model must report "badprov/m2", NOT "good/m".
	testing.expect(t, run_command(Set_Atlas_Model{model = "good/m"}, ui).ok, "set atlas_model good/m")
	testing.expect(t, run_command(Set_Investigator_Model{model = "badprov/m2"}, ui).ok, "set investigator_model badprov/m2")

	ir2, _ := atlas_investigate_apply(Atlas_Investigate{problem_id = env.prob_id}, ui, request_id = 4091)
	testing.expectf(t, ir2.ok && ir2.pending, "launch b: %s", ir2.error)
	fin2, got2 := ppe_wait_investigate(4091)
	testing.expectf(t, got2 && !fin2.result.ok && strings.contains(fin2.result.error, "No pi package provides 'badprov'"), "b must fail on badprov: %s", fin2.result.error)

	atlas_live_state_sync()
	hh_b := atlas_health_snapshot(context.temp_allocator)
	testing.expectf(t, hh_b.paused && hh_b.kind == "provider", "b snapshot paused provider: %v", hh_b)
	testing.expect_value(t, hh_b.model, "badprov/m2")
	testing.expectf(t, strings.contains(state.review_provider_error, "badprov"), "b review_provider_error populated: %q", state.review_provider_error)

	// Changing only fallback atlas_model while explicit investigator_model is set must NOT clear
	// the active investigator_model's provider pause error.
	testing.expect(t, run_command(Set_Atlas_Model{model = "other/m3"}, ui).ok, "change unused fallback atlas_model")
	hh_still := atlas_health_snapshot(context.temp_allocator)
	testing.expectf(t, hh_still.paused && hh_still.kind == "provider" && hh_still.model == "badprov/m2", "changing fallback atlas_model must keep active investigator_model pause: %v", hh_still)
	testing.expectf(t, strings.contains(state.review_provider_error, "badprov"), "fallback change keeps review_provider_error: %q", state.review_provider_error)
}

