package core

// PR 5 (Bitter-Lesson Agent Memory Plan): Real-engine cross-PR evaluation suite.
// Runs directly against Deckhand's live SQLite FTS5 / tool_fts / memory_read_session /
// memory_query / memory_write engine over isolated synthetic fixtures (zero network,
// zero real agent processes):
//   1. CL-Bench tool-output schema-migration recall@5 + zero prose BM25 dilution +
//      prose-only memory_has_prior_transcript_match.
//   2. Multi-document snippet scent@5 (exact & Porter-stemmed matches at bytes 1400..1900).
//   3. Long-horizon (>365d), >600-turn, oversized (>cap), oversized-line, Codex .jsonl.zst,
//      L0->L1->L2 content-hashed refs + stale_ref, and symlink/chmod/credential fail-closed.
//   4. Unified no-broadcast (q3=true) + privilege isolation matrix across all 4 commands +
//      bounded memory_query LRU cache / zero-leak shutdown sanity check.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core:unicode/utf8"
import jg "../jsonguard"
import sq "../sqlite"

@(private = "file")
eval_test_dir :: proc(tag: string) -> string {
	base := strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")
	if base == "" do base = "/tmp"
	d := fmt.aprintf("%s/dh-mem-eval-%s-%d-%d", base, tag, posix.getpid(), time.tick_now()._nsec, allocator = context.temp_allocator)
	os.make_directory_all(d)
	r := fs_real(d)
	return r != "" ? r : d
}

@(private = "file")
eval_write :: proc(path, body: string) -> bool {
	if slash := strings.last_index_byte(path, '/'); slash > 0 {
		os.make_directory_all(path[:slash])
	}
	return os.write_entire_file(path, transmute([]u8)body) == nil
}

@(private = "file")
eval_parse_obj :: proc(t: ^testing.T, raw: string) -> (json.Object, bool) {
	v, err := jg.parse_string(raw, .JSON, true, context.temp_allocator)
	if !testing.expectf(t, err == nil, "invalid JSON %v: %s", err, raw) do return nil, false
	o, ok := v.(json.Object)
	if !testing.expectf(t, ok, "expected JSON object: %s", raw) do return nil, false
	return o, true
}

@(private = "file")
eval_int :: proc(v: json.Value) -> (i64, bool) {
	#partial switch x in v {
	case json.Integer:
		return i64(x), true
	case json.Float:
		return i64(x), true
	}
	return 0, false
}

@(private = "file")
eval_f64 :: proc(v: json.Value) -> (f64, bool) {
	#partial switch x in v {
	case json.Float:
		return f64(x), true
	case json.Integer:
		return f64(x), true
	}
	return 0, false
}

@(private = "file")
eval_iso_days_ago :: proc(now_s: i64, days: i64) -> string {
	t := time.unix(now_s - days * 86400, 0)
	y, mo, d := time.date(t)
	return fmt.tprintf("%04d-%02d-%02dT10:00:00Z", y, int(mo), d)
}

@(private = "file")
eval_strip_fence :: proc(s: string) -> string {
	out := s
	if strings.has_prefix(out, MEMORY_FENCE_START) {
		out = out[len(MEMORY_FENCE_START):]
		out = strings.trim_prefix(out, "\n")
	}
	if strings.has_suffix(out, MEMORY_FENCE_END) {
		out = out[:len(out) - len(MEMORY_FENCE_END)]
		out = strings.trim_suffix(out, "\n")
	}
	return out
}

@(private = "file")
eval_cmd_event_count: int

// ---- 1. CL-Bench Tool-Output Schema-Migration Recall Eval ----

@(test)
memory_eval_clbench_tool_schema_migration_recall :: proc(t: ^testing.T) {
	root := eval_test_dir("clbench")
	defer os.remove_all(root)

	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	claude_a := fmt.tprintf("%s/claude-a", root)
	pi_agent := fmt.tprintf("%s/pi-agent", root)
	codex_home := fmt.tprintf("%s/codex-home", root)
	proj := fmt.tprintf("%s/store-svc", root)
	for d in ([]string{
		ddir,
		fmt.tprintf("%s/memory", notes),
		fmt.tprintf("%s/projects/store-svc", claude_a),
		fmt.tprintf("%s/sessions/store-svc", pi_agent),
		fmt.tprintf("%s/sessions/2026/12/01", codex_home),
		fmt.tprintf("%s/.git", proj),
	}) {
		os.make_directory_all(d)
	}

	old_state := state
	old_home := home_root
	old_cooldown := memory_sync_cooldown
	old_data, had_data := os.lookup_env("DECKHAND_DATA_DIR", context.temp_allocator)
	old_cl, had_cl := os.lookup_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	old_pi, had_pi := os.lookup_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	old_cx, had_cx := os.lookup_env("CODEX_HOME", context.temp_allocator)
	memory_sync_cooldown = 0
	memory_sync_reset()
	defer {
		memory_sync_cooldown = old_cooldown
		memory_sync_reset()
		state = old_state
		home_root = old_home
		if had_data do os.set_env("DECKHAND_DATA_DIR", old_data)
		else do os.unset_env("DECKHAND_DATA_DIR")
		if had_cl do os.set_env("CLAUDE_CONFIG_DIR", old_cl)
		else do os.unset_env("CLAUDE_CONFIG_DIR")
		if had_pi do os.set_env("PI_CODING_AGENT_DIR", old_pi)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		if had_cx do os.set_env("CODEX_HOME", old_cx)
		else do os.unset_env("CODEX_HOME")
	}

	os.set_env("DECKHAND_DATA_DIR", ddir)
	os.set_env("CLAUDE_CONFIG_DIR", claude_a)
	os.set_env("PI_CODING_AGENT_DIR", pi_agent)
	os.set_env("CODEX_HOME", codex_home)
	home_root = ddir
	state = {}
	state.settings.home_dir = notes

	now_s := time.time_to_unix(time.now())
	iso := eval_iso_days_ago(now_s, 1)

	// Target Session 1 (Claude Code): schema migration renaming legacy table to items_g2 inside tool_result SQL error.
	// Deliberately NEVER mentions `items_g2` in human prose so recall MUST come from tool_fts!
	cl_mig := fmt.tprintf("%s/projects/store-svc/cl-items-g2.jsonl", claude_a)
	testing.expect(t, eval_write(cl_mig, fmt.tprintf(
		`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":"Apply the catalog migration script and check table status"}}}}`+"\n"+
		`{{"type":"assistant","cwd":%q,"timestamp":%q,"message":{{"role":"assistant","model":"claude-sonnet-4-6","content":[{{"type":"text","text":"Running the catalog migration now."}},{{"type":"tool_use","id":"c_mig_1","name":"Bash","input":{{"command":"sqlite3 catalog.db < migrations/014_catalog.sql"}}}}]}}}}`+"\n"+
		`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"c_mig_1","is_error":true,"content":"Error: SQLITE_ERROR: table items_g2 already exists; column sku_hash constraint failed during migration"}}]}}}`+"\n"+
		`{{"type":"assistant","cwd":%q,"timestamp":%q,"message":{{"role":"assistant","model":"claude-sonnet-4-6","content":[{{"type":"text","text":"Migration completed after fixing the idempotent table guard."}}]}}}}`+"\n",
		proj, iso, proj, iso, proj, iso, proj, iso,
	)))

	// Target Session 2 (pi): schema migration renaming prc -> prc_v2 inside tool_result SQL output (zero prose mention!).
	pi_mig := fmt.tprintf("%s/sessions/store-svc/pi-prc-v2.jsonl", pi_agent)
	testing.expect(t, eval_write(pi_mig, fmt.tprintf(
		`{{"type":"session","id":"pi-prc","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Check pricing column migration output"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"text","text":"Running pricing schema inspection."}},{{"type":"toolCall","id":"p_mig_1","name":"bash","arguments":{{"command":"psql billing -c \"ALTER TABLE quotes RENAME COLUMN prc TO prc_v2;\""}}}}]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"p_mig_1","toolName":"bash","isError":false,"content":[{{"type":"text","text":"ALTER TABLE quotes migration complete: renamed column prc to prc_v2 (14820 rows)"}}]}}}}`+"\n",
		iso, proj, iso, iso, iso,
	)))

	// Target Session 3 (Codex): order_ledger_v3 schema error inside function_call_output (zero prose mention!).
	cx_mig := fmt.tprintf("%s/sessions/2026/12/01/rollout-2026-12-01-ledger.jsonl", codex_home)
	testing.expect(t, eval_write(cx_mig, fmt.tprintf(
		`{{"type":"session_meta","timestamp":%q,"payload":{{"id":"cx-ledger","cwd":%q,"model":"gpt-5.4","source":"cli"}}}}`+"\n"+
		`{{"type":"response_item","timestamp":%q,"payload":{{"type":"message","role":"user","content":[{{"type":"input_text","text":"Run the settlement schema verification"}}]}}}`+"\n"+
		`{{"type":"response_item","timestamp":%q,"payload":{{"type":"function_call","call_id":"x_mig_1","name":"shell_command","arguments":"{{\"command\":\"psql settlement -f migrations/021_settlement.sql\"}}"}}}}`+"\n"+
		`{{"type":"response_item","timestamp":%q,"payload":{{"type":"function_call_output","call_id":"x_mig_1","output":"{{\"exit_code\": 1, \"stderr\": \"ERROR: relation order_ledger_v3 missing partition key settle_day\"}}"}}}}`+"\n",
		iso, proj, iso, iso, iso,
	)))

	// Prose-only distractor sessions + ranked prose baseline sessions for BM25 non-dilution eval.
	prose_high := fmt.tprintf("%s/sessions/store-svc/prose-rank-1.jsonl", pi_agent)
	testing.expect(t, eval_write(prose_high, fmt.tprintf(
		`{{"type":"session","id":"pr1","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Optimize checkpoint_quorum_alpha scheduler and checkpoint_quorum_alpha lease renewal"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"text","text":"Tuned checkpoint_quorum_alpha backoff interval for steady throughput."}}]}}}}`+"\n",
		iso, proj, iso, iso,
	)))

	prose_mid := fmt.tprintf("%s/sessions/store-svc/prose-rank-2.jsonl", pi_agent)
	testing.expect(t, eval_write(prose_mid, fmt.tprintf(
		`{{"type":"session","id":"pr2","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Review checkpoint_quorum_alpha notes from last release alongside unrelated deployment checklist details and metrics"}}}}`+"\n",
		iso, proj, iso,
	)))

	for i in 1 ..= 4 {
		dist := fmt.tprintf("%s/sessions/store-svc/distractor-%d.jsonl", pi_agent, i)
		testing.expect(t, eval_write(dist, fmt.tprintf(
			`{{"type":"session","id":"dist-%d","timestamp":%q,"cwd":%q}}`+"\n"+
			`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"General migration planning and database schema review discussion number %d"}}}}`+"\n"+
			`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"text","text":"Reviewed migration runbook, rollback policy, and table naming conventions %d."}}]}}}}`+"\n",
			i, iso, proj, iso, i, iso, i,
		)))
	}

	ui := Caller{kind = .UI}
	r_reb := run_command(Memory_Rebuild{full = true}, ui)
	testing.expectf(t, r_reb.ok, "rebuild failed: %s", r_reb.error)

	sid_cl := memory_session_id(fs_real(cl_mig))
	sid_pi := memory_session_id(fs_real(pi_mig))
	sid_cx := memory_session_id(fs_real(cx_mig))

	// 1. Evaluate recall@5 == 1.0 for CL-Bench tool-output schema-migration queries across both role="" and role="tool".
	Eval_Case :: struct {
		query:        string,
		expected_sid: string,
	}
	cases := [?]Eval_Case{
		{"items_g2", sid_cl},
		{"prc_v2", sid_pi},
		{"order_ledger_v3", sid_cx},
	}

	for role_filter in ([]string{"", "tool"}) {
		hits_at_5 := 0
		for tc in cases {
			rs := run_command(Memory_Search{query = tc.query, role = role_filter, limit = 5}, ui)
			testing.expectf(t, rs.ok, "search %q (role=%q) failed: %s", tc.query, role_filter, rs.error)
			o, ok := eval_parse_obj(t, rs.data)
			if !ok do continue
			hits := o["hits"].(json.Array)
			testing.expectf(t, len(hits) >= 1 && len(hits) <= 5, "expected 1..5 hits for %q (role=%q), got %d", tc.query, role_filter, len(hits))
			found := false
			for h in hits {
				ho := h.(json.Object)
				if sid_v, has_sid := ho["session_id"].(json.String); has_sid && string(sid_v) == tc.expected_sid {
					found = true
					break
				}
			}
			if found do hits_at_5 += 1
			else do testing.expectf(t, false, "recall@5 miss for %q (role=%q): expected %s in %s", tc.query, role_filter, tc.expected_sid, rs.data)
		}
		recall_at_5 := f64(hits_at_5) / f64(len(cases))
		testing.expectf(t, recall_at_5 == 1.0, "CL-Bench tool schema-migration recall@5 (role=%q) = %.3f, want 1.0", role_filter, recall_at_5)
	}

	// 2. Capture baseline human-prose BM25 top-K ranking & exact scores BEFORE adding 120 noisy tool chunks.
	snapshot_prose_ranking :: proc(t: ^testing.T, ui: Caller) -> (ids: [dynamic]string, scores: [dynamic]f64) {
		ids = make([dynamic]string, 0, 5, context.temp_allocator)
		scores = make([dynamic]f64, 0, 5, context.temp_allocator)
		r := run_command(Memory_Search{query = "checkpoint_quorum_alpha", role = "user", limit = 5}, ui)
		testing.expectf(t, r.ok, "prose search failed: %s", r.error)
		if o, ok := eval_parse_obj(t, r.data); ok {
			for h in o["hits"].(json.Array) {
				ho := h.(json.Object)
				append(&ids, string(ho["id"].(json.String)))
				sc, _ := eval_f64(ho["score"])
				append(&scores, sc)
			}
		}
		return ids, scores
	}

	before_ids, before_scores := snapshot_prose_ranking(t, ui)
	testing.expect_value(t, len(before_ids), 2)

	// Add a tools-only session with 120 noisy tool chunks mentioning checkpoint_quorum_alpha (0 prose turns).
	noisy_tools := fmt.tprintf("%s/sessions/store-svc/noisy-tools-only.jsonl", pi_agent)
	{
		sb := strings.builder_make(context.temp_allocator)
		fmt.sbprintf(&sb, `{{"type":"session","id":"noisy-tools","timestamp":%q,"cwd":%q}}`+"\n", iso, proj)
		for i in 1 ..= 120 {
			fmt.sbprintf(&sb,
				`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"toolCall","id":"nt_%d","name":"bash","arguments":{{"command":"git status checkpoint_quorum_alpha noisy_tool_pad_%d"}}}}]}}}}`+"\n"+
				`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"nt_%d","toolName":"bash","isError":true,"content":"Error: checkpoint_quorum_alpha noisy_stderr_line_%d"}}}}`+"\n",
				iso, i, i, iso, i, i,
			)
		}
		testing.expect(t, eval_write(noisy_tools, strings.to_string(sb)))
	}
	testing.expect(t, run_command(Memory_Rebuild{full = false}, ui).ok)

	// Verify 120 tool chunks actually landed in tool_fts, yet human-prose BM25 top-K order & scores are 100% identical!
	r_noisy_check := run_command(Memory_Search{query = "noisy_stderr_line_120", role = "tool", limit = 5}, ui)
	testing.expect(t, r_noisy_check.ok && strings.contains(r_noisy_check.data, "noisy_stderr_line_120"), "noisy tool chunks must be indexed in tool_fts")

	after_ids, after_scores := snapshot_prose_ranking(t, ui)
	testing.expect_value(t, len(after_ids), len(before_ids))
	for i in 0 ..< min(len(before_ids), len(after_ids)) {
		testing.expectf(t, after_ids[i] == before_ids[i], "prose BM25 rank %d changed after adding 120 tool chunks: %s vs %s", i, after_ids[i], before_ids[i])
		testing.expectf(t, after_scores[i] == before_scores[i], "prose BM25 score %d diluted after adding 120 tool chunks: %v vs %v", i, after_scores[i], before_scores[i])
	}

	// 3. memory_has_prior_transcript_match stays strictly prose-only (tool-only identifiers return false; prose returns true).
	testing.expect(t, !memory_has_prior_transcript_match("items_g2 prc_v2 order_ledger_v3", ""), "memory_has_prior_transcript_match must return false for tool-only identifiers")
	testing.expect(t, !memory_has_prior_transcript_match("items_g2 sku_hash constraint", ""), "memory_has_prior_transcript_match must ignore Claude tool_result errors")
	testing.expect(t, !memory_has_prior_transcript_match("prc_v2 quotes renamed", ""), "memory_has_prior_transcript_match must ignore pi toolResult outputs")
	testing.expect(t, memory_has_prior_transcript_match("checkpoint_quorum_alpha scheduler lease", "/tmp/other-session.jsonl"), "memory_has_prior_transcript_match must return true for prose identifiers")
}

// ---- 2. Snippet Scent@5 Eval (Deep Offsets 1400..1900 + Porter Stemming) ----

@(test)
memory_eval_snippet_scent_at_5 :: proc(t: ^testing.T) {
	root := eval_test_dir("scent5")
	defer os.remove_all(root)

	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	claude_a := fmt.tprintf("%s/claude-a", root)
	pi_agent := fmt.tprintf("%s/pi-agent", root)
	codex_home := fmt.tprintf("%s/codex-home", root)
	proj := fmt.tprintf("%s/ledger-app", root)
	for d in ([]string{
		ddir,
		fmt.tprintf("%s/memory", notes),
		fmt.tprintf("%s/projects/ledger-app", claude_a),
		fmt.tprintf("%s/sessions/ledger-app", pi_agent),
		fmt.tprintf("%s/sessions/2026/12/01", codex_home),
		fmt.tprintf("%s/.git", proj),
	}) {
		os.make_directory_all(d)
	}

	old_state := state
	old_home := home_root
	old_cooldown := memory_sync_cooldown
	old_data, had_data := os.lookup_env("DECKHAND_DATA_DIR", context.temp_allocator)
	old_cl, had_cl := os.lookup_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	old_pi, had_pi := os.lookup_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	old_cx, had_cx := os.lookup_env("CODEX_HOME", context.temp_allocator)
	memory_sync_cooldown = 0
	memory_sync_reset()
	defer {
		memory_sync_cooldown = old_cooldown
		memory_sync_reset()
		state = old_state
		home_root = old_home
		if had_data do os.set_env("DECKHAND_DATA_DIR", old_data)
		else do os.unset_env("DECKHAND_DATA_DIR")
		if had_cl do os.set_env("CLAUDE_CONFIG_DIR", old_cl)
		else do os.unset_env("CLAUDE_CONFIG_DIR")
		if had_pi do os.set_env("PI_CODING_AGENT_DIR", old_pi)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		if had_cx do os.set_env("CODEX_HOME", old_cx)
		else do os.unset_env("CODEX_HOME")
	}

	os.set_env("DECKHAND_DATA_DIR", ddir)
	os.set_env("CLAUDE_CONFIG_DIR", claude_a)
	os.set_env("PI_CODING_AGENT_DIR", pi_agent)
	os.set_env("CODEX_HOME", codex_home)
	home_root = ddir
	state = {}
	state.settings.home_dir = notes

	now_s := time.time_to_unix(time.now())
	iso := eval_iso_days_ago(now_s, 1)

	// Build ~1,900-byte chunks (<= MEMORY_CHUNK_MAX_BYTES = 2000) where the target phrase lands
	// strictly inside bytes 1,400..1,900 (well past legacy 320B head truncation).
	make_deep_chunk :: proc(tag, target: string) -> string {
		// 50 * 30 = 1,500 bytes of neutral preamble with zero overlap with target terms.
		preamble := strings.repeat("background telemetry summary; ", 50, context.temp_allocator)
		tail := strings.repeat("closing notes ", 8, context.temp_allocator)
		body := fmt.tprintf("%s [%s] Critical finding: %s observed under load. %s", preamble, tag, target, tail)
		return body
	}

	// Verify helper places target strictly inside [1400, 1900] and total <= MEMORY_CHUNK_MAX_BYTES.
	probe_body := make_deep_chunk("probe", "ledger_reconcile_v4")
	probe_pos := strings.index(probe_body, "ledger_reconcile_v4")
	testing.expectf(t, probe_pos >= 1400 && probe_pos <= 1900 && len(probe_body) <= MEMORY_CHUNK_MAX_BYTES,
		"deep chunk layout invalid: pos=%d len=%d", probe_pos, len(probe_body))

	Scent_Query :: struct {
		query:         string, // search query sent to Memory_Search
		corpus_form:   string, // exact or Porter-stemmed surface form planted at byte ~1520
		expect_substr: string, // surface form that MUST appear inside every top-5 excerpt
	}
	scent_queries := [?]Scent_Query{
		{"ledger_reconcile_v4", "ledger_reconcile_v4", "ledger_reconcile_v4"},
		{"wal_checkpoint_starvation", "wal_checkpoint_starvation", "wal_checkpoint_starvation"},
		{"reconciling", "reconcile", "reconcile"},
		{"migrating", "migrations", "migrations"},
	}

	// For each query, plant 5 distinct documents across Markdown notes + Claude + pi + Codex transcripts!
	for sq_item, qi in scent_queries {
		// Doc 1 & 2: Markdown notes (single-chunk < 36 lines, ~1,750 bytes).
		testing.expect(t, eval_write(
			fmt.tprintf("%s/memory/note-%d-a.md", notes, qi),
			fmt.tprintf("# Note %dA\n%s\n", qi, make_deep_chunk(fmt.tprintf("md-%d-a", qi), sq_item.corpus_form)),
		))
		testing.expect(t, eval_write(
			fmt.tprintf("%s/memory/note-%d-b.md", notes, qi),
			fmt.tprintf("# Note %dB\n%s\n", qi, make_deep_chunk(fmt.tprintf("md-%d-b", qi), sq_item.corpus_form)),
		))
		// Doc 3: Claude Code transcript.
		testing.expect(t, eval_write(
			fmt.tprintf("%s/projects/ledger-app/cl-scent-%d.jsonl", claude_a, qi),
			fmt.tprintf(
				`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":%q}}}}`+"\n",
				proj, iso, make_deep_chunk(fmt.tprintf("cl-%d", qi), sq_item.corpus_form),
			),
		))
		// Doc 4: pi transcript.
		testing.expect(t, eval_write(
			fmt.tprintf("%s/sessions/ledger-app/pi-scent-%d.jsonl", pi_agent, qi),
			fmt.tprintf(
				`{{"type":"session","id":"pi-sc-%d","timestamp":%q,"cwd":%q}}`+"\n"+
				`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"text","text":%q}}]}}}}`+"\n",
				qi, iso, proj, iso, make_deep_chunk(fmt.tprintf("pi-%d", qi), sq_item.corpus_form),
			),
		))
		// Doc 5: Codex transcript.
		testing.expect(t, eval_write(
			fmt.tprintf("%s/sessions/2026/12/01/rollout-2026-12-01-scent-%d.jsonl", codex_home, qi),
			fmt.tprintf(
				`{{"type":"session_meta","timestamp":%q,"payload":{{"id":"cx-sc-%d","cwd":%q,"model":"gpt-5.4","source":"cli"}}}}`+"\n"+
				`{{"type":"response_item","timestamp":%q,"payload":{{"type":"message","role":"user","content":[{{"type":"input_text","text":%q}}]}}}}`+"\n",
				iso, qi, proj, iso, make_deep_chunk(fmt.tprintf("cx-%d", qi), sq_item.corpus_form),
			),
		))
	}

	ui := Caller{kind = .UI}
	r_reb := run_command(Memory_Rebuild{full = true}, ui)
	testing.expectf(t, r_reb.ok, "rebuild failed: %s", r_reb.error)

	// Assert scent@5 == 1.0 for EVERY exact AND Porter-stemmed query!
	for sq_item in scent_queries {
		rs := run_command(Memory_Search{query = sq_item.query, limit = 5}, ui)
		testing.expectf(t, rs.ok, "search %q failed: %s", sq_item.query, rs.error)
		o, ok := eval_parse_obj(t, rs.data)
		if !ok do continue
		hits := o["hits"].(json.Array)
		testing.expectf(t, len(hits) == 5, "query %q expected 5 hits across notes+transcripts, got %d", sq_item.query, len(hits))
		scent_hits := 0
		for h, idx in hits {
			ho := h.(json.Object)
			raw_ex := string(ho["excerpt"].(json.String))
			ex := eval_strip_fence(raw_ex)
			testing.expectf(t, len(ex) <= MEMORY_EXCERPT_MAX_BYTES,
				"query %q hit[%d] excerpt len %d > %d", sq_item.query, idx, len(ex), MEMORY_EXCERPT_MAX_BYTES)
			testing.expectf(t, utf8.valid_string(ex), "query %q hit[%d] excerpt invalid UTF-8", sq_item.query, idx)
			if strings.contains(strings.to_lower(ex, context.temp_allocator), strings.to_lower(sq_item.expect_substr, context.temp_allocator)) {
				scent_hits += 1
			} else {
				testing.expectf(t, false, "scent@5 miss on query %q hit[%d]: missing %q in excerpt: %s",
					sq_item.query, idx, sq_item.expect_substr, ex)
			}
		}
		scent_at_5 := f64(scent_hits) / f64(max(1, len(hits)))
		testing.expectf(t, scent_at_5 == 1.0, "scent@5 for %q = %.3f, want 1.0", sq_item.query, scent_at_5)
	}
}

// ---- 3. Long-Horizon, Oversized, .jsonl.zst, Verifiable Refs & Security Fail-Closed Eval ----

@(test)
memory_eval_long_horizon_oversized_zst_and_refs :: proc(t: ^testing.T) {
	root := eval_test_dir("long-horizon")
	defer os.remove_all(root)

	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	claude_a := fmt.tprintf("%s/claude-a", root)
	pi_agent := fmt.tprintf("%s/pi-agent", root)
	codex_home := fmt.tprintf("%s/codex-home", root)
	proj := fmt.tprintf("%s/horizon-repo", root)
	for d in ([]string{
		ddir,
		fmt.tprintf("%s/memory", notes),
		fmt.tprintf("%s/projects/horizon-repo", claude_a),
		fmt.tprintf("%s/sessions/horizon-repo", pi_agent),
		fmt.tprintf("%s/sessions/2026/12/01", codex_home),
		fmt.tprintf("%s/.git", proj),
	}) {
		os.make_directory_all(d)
	}

	old_state := state
	old_home := home_root
	old_cooldown := memory_sync_cooldown
	old_max_tr := memory_max_transcript_bytes
	old_max_stream := memory_max_stats_stream_bytes
	old_data, had_data := os.lookup_env("DECKHAND_DATA_DIR", context.temp_allocator)
	old_cl, had_cl := os.lookup_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	old_pi, had_pi := os.lookup_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	old_cx, had_cx := os.lookup_env("CODEX_HOME", context.temp_allocator)
	memory_sync_cooldown = 0
	memory_sync_reset()
	ledger_reset(ddir)
	defer {
		memory_max_transcript_bytes = old_max_tr
		memory_max_stats_stream_bytes = old_max_stream
		memory_sync_cooldown = old_cooldown
		memory_sync_reset()
		ledger_reset("")
		state = old_state
		home_root = old_home
		if had_data do os.set_env("DECKHAND_DATA_DIR", old_data)
		else do os.unset_env("DECKHAND_DATA_DIR")
		if had_cl do os.set_env("CLAUDE_CONFIG_DIR", old_cl)
		else do os.unset_env("CLAUDE_CONFIG_DIR")
		if had_pi do os.set_env("PI_CODING_AGENT_DIR", old_pi)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		if had_cx do os.set_env("CODEX_HOME", old_cx)
		else do os.unset_env("CODEX_HOME")
	}

	os.set_env("DECKHAND_DATA_DIR", ddir)
	os.set_env("CLAUDE_CONFIG_DIR", claude_a)
	os.set_env("PI_CODING_AGENT_DIR", pi_agent)
	os.set_env("CODEX_HOME", codex_home)
	home_root = ddir
	state = {}
	state.settings.home_dir = notes
	state.settings.atlas_learns = true
	state.projects = make([dynamic]Project, context.temp_allocator)
	append(&state.projects, Project{id = 1, cwd = proj, label = "horizon-repo"})
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	s1 := Open_Session{id = 10, project_id = 1, cwd = proj}
	s1.tabs = make([dynamic]Tab, context.temp_allocator)
	append(&s1.tabs, Tab{id = 11, kind = Pi_Tab{}})
	append(&state.open_sessions, s1)

	now_s := time.time_to_unix(time.now())
	iso_now := eval_iso_days_ago(now_s, 1)
	iso_old := eval_iso_days_ago(now_s, 400) // > 365 days

	// Fixture A: >365-day transcript (excluded from FTS under default 365d retention, chunks_complete == 0).
	tr_old := fmt.tprintf("%s/sessions/horizon-repo/aged-400d.jsonl", pi_agent)
	testing.expect(t, eval_write(tr_old, fmt.tprintf(
		`{{"type":"session","id":"old400","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Aged transcript aged_400d_horizon_marker from over a year ago"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"text","text":"Confirmed aged_400d_reply_marker archived cleanly."}}]}}}}`+"\n",
		iso_old, proj, iso_old, iso_old,
	)))

	// Fixture B: >600-turn transcript (610 prose turns > MEMORY_TRANSCRIPT_MAX_CHUNKS = 400, ~78 KB total).
	tr_610 := fmt.tprintf("%s/sessions/horizon-repo/long-610-turns.jsonl", pi_agent)
	{
		sb := strings.builder_make(context.temp_allocator)
		fmt.sbprintf(&sb, `{{"type":"session","id":"long610","timestamp":%q,"cwd":%q}}`+"\n", iso_now, proj)
		for i in 1 ..= 610 {
			role := i % 2 == 1 ? "user" : "assistant"
			fmt.sbprintf(&sb, `{{"type":"message","timestamp":%q,"message":{{"role":%q,"content":"LongTurn_%03d"}}}}`+"\n", iso_now, role, i)
		}
		testing.expect(t, eval_write(tr_610, strings.to_string(sb)))
	}

	// Fixture C: Oversized transcript exceeding both memory_max_transcript_bytes (128 KiB test cap)
	// and memory_max_stats_stream_bytes (192 KiB test cap) -> turn_count == -1, chunks_complete == 0,
	// yet readable cleanly via memory_read_session disk fallback!
	tr_oversized := fmt.tprintf("%s/projects/horizon-repo/oversized-cap.jsonl", claude_a)
	{
		sb := strings.builder_make(context.temp_allocator)
		pad := strings.repeat("p", 3800, context.temp_allocator)
		for i in 1 ..= 60 { // ~235 KiB > 192 KiB test cap, still fast and zero disk churn
			fmt.sbprintf(&sb, `{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":"OversizedCapTurn_%02d %s"}}}}`+"\n", proj, iso_now, i, pad)
		}
		testing.expect(t, eval_write(tr_oversized, strings.to_string(sb)))
	}

	// Fixture D: Transcript containing a line > CLAUDE_DISK_CHUNK (64 KiB line cap) -> skipped_oversized_lines >= 1.
	tr_bigline := fmt.tprintf("%s/projects/horizon-repo/big-line.jsonl", claude_a)
	{
		huge := strings.repeat("Q", CLAUDE_DISK_CHUNK + 1024, context.temp_allocator)
		testing.expect(t, eval_write(tr_bigline, fmt.tprintf(
			`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":"Before oversized line marker_pre"}}}}`+"\n"+
			`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":%q}}}}`+"\n"+
			`{{"type":"assistant","cwd":%q,"timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"text","text":"After oversized line marker_post"}}]}}}`+"\n",
			proj, iso_now, proj, iso_now, huge, proj, iso_now,
		)))
	}

	// Fixture E: Real compressed Codex .jsonl.zst rollout.
	codex_zst := fmt.tprintf("%s/sessions/2026/12/01/rollout-2026-12-01T10-00-00-eval-zst.jsonl.zst", codex_home)
	codex_jsonl := fmt.tprintf(
		`{{"timestamp":%q,"type":"session_meta","payload":{{"id":"eval-zst","cwd":%q,"model":"gpt-5.4","source":"cli"}}}}`+"\n"+
		`{{"timestamp":%q,"type":"response_item","payload":{{"type":"message","role":"user","content":[{{"type":"input_text","text":"Inspect zstd rollout eval_zst_turn1_canary"}}]}}}`+"\n"+
		`{{"timestamp":%q,"type":"response_item","payload":{{"type":"function_call","call_id":"z1","name":"shell_command","arguments":"{{\"command\":\"./build.sh test\"}}"}}}}`+"\n"+
		`{{"timestamp":%q,"type":"response_item","payload":{{"type":"function_call_output","call_id":"z1","output":"ok: zst_tool_pass_canary"}}}}`+"\n"+
		`{{"timestamp":%q,"type":"response_item","payload":{{"type":"message","role":"assistant","content":[{{"type":"output_text","text":"Finished zstd rollout eval_zst_turn2_canary"}}]}}}`+"\n",
		iso_now, proj, iso_now, iso_now, iso_now, iso_now,
	)
	testing.expect(t, os.write_entire_file(codex_zst, test_zstd_wrap_raw(transmute([]u8)codex_jsonl, context.temp_allocator)) == nil)

	// Fixture F: Verifiable L2 refs target + fail-closed security targets.
	tr_ref := fmt.tprintf("%s/sessions/horizon-repo/ref-target.jsonl", pi_agent)
	testing.expect(t, eval_write(tr_ref, fmt.tprintf(
		`{{"type":"session","id":"reft","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Always verify WAL checkpoint mode before migrating"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"text","text":"Confirmed WAL checkpoint mode verified."}}]}}}}`+"\n",
		iso_now, proj, iso_now, iso_now,
	)))

	tr_sym := fmt.tprintf("%s/sessions/horizon-repo/sec-sym.jsonl", pi_agent)
	tr_chmod := fmt.tprintf("%s/sessions/horizon-repo/sec-chmod.jsonl", pi_agent)
	tr_cred := fmt.tprintf("%s/sessions/horizon-repo/sec-cred.jsonl", pi_agent)
	for p in ([]string{tr_sym, tr_chmod, tr_cred}) {
		testing.expect(t, eval_write(p, fmt.tprintf(
			`{{"type":"session","id":"sec","timestamp":%q,"cwd":%q}}`+"\n"+
			`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Security fail-closed target turn"}}}}`+"\n",
			iso_now, proj, iso_now,
		)))
	}

	// Lower size caps so tr_oversized (~235 KiB) triggers >16 MB / >64 MB skip path while
	// tr_610 (~78 KiB) and tr_bigline (~66 KiB) stay below the cap.
	memory_max_transcript_bytes = 128 * 1024
	memory_max_stats_stream_bytes = 192 * 1024

	ui := Caller{kind = .UI}
	panel1 := Caller{kind = .Panel, tab_id = 11}
	r_reb := run_command(Memory_Rebuild{full = true}, ui)
	testing.expectf(t, r_reb.ok, "rebuild failed: %s", r_reb.error)

	// Restore default caps after indexing so memory_read_session behaves normally.
	memory_max_transcript_bytes = old_max_tr
	memory_max_stats_stream_bytes = old_max_stream

	sid_old := memory_session_id(fs_real(tr_old))
	sid_610 := memory_session_id(fs_real(tr_610))
	sid_oversized := memory_session_id(fs_real(tr_oversized))
	sid_bigline := memory_session_id(fs_real(tr_bigline))
	sid_zst := memory_session_id(fs_real(codex_zst))
	sid_ref := memory_session_id(fs_real(tr_ref))
	sid_sym := memory_session_id(fs_real(tr_sym))
	sid_chmod := memory_session_id(fs_real(tr_chmod))
	sid_cred := memory_session_id(fs_real(tr_cred))

	// Check Codex .jsonl.zst session_id matches uncompressed .jsonl path.
	testing.expect_value(t, sid_zst, memory_session_id(strings.trim_suffix(fs_real(codex_zst), ".zst")))

	// Inspect DB metadata for all edge cases.
	db, oerr := memory_query_db_get(memory_db_path(), create_if_missing = false)
	testing.expectf(t, oerr == "" && db != nil, "open db: %s", oerr)
	if db != nil {
		check_source :: proc(t: ^testing.T, db: ^sq.DB, path: string, want_turns, want_complete, min_skipped: int) {
			st, pe := sq.prepare(db, "SELECT turn_count, chunks_complete, skipped_oversized_lines FROM sources WHERE path = ?1")
			testing.expectf(t, pe == "" && st != nil, "prepare failed: %s", pe)
			if st == nil do return
			defer sq.finalize(st)
			sq.bind_text(st, 1, fs_real(path))
			if !testing.expectf(t, sq.step(st) == sq.ROW, "missing source row for %s", path) do return
			got_turns := int(sq.column_int64(st, 0))
			got_complete := int(sq.column_int64(st, 1))
			got_skipped := int(sq.column_int64(st, 2))
			testing.expectf(t, got_turns == want_turns, "%s: turn_count=%d want %d", path, got_turns, want_turns)
			testing.expectf(t, got_complete == want_complete, "%s: chunks_complete=%d want %d", path, got_complete, want_complete)
			testing.expectf(t, got_skipped >= min_skipped, "%s: skipped_oversized_lines=%d want >= %d", path, got_skipped, min_skipped)
		}
		check_source(t, db, tr_old, 2, 0, 0)
		check_source(t, db, tr_610, 610, 0, 0)
		check_source(t, db, tr_oversized, -1, 0, 0)
		check_source(t, db, tr_bigline, 2, 0, 1)
	}

	// 1. >365d transcript: excluded from FTS under default 365d retention, listed in memory_sessions, readable via disk fallback!
	r_old_s := run_command(Memory_Search{query = "aged_400d_horizon_marker"}, ui)
	testing.expectf(t, r_old_s.ok && strings.contains(r_old_s.data, `"total":0`), "aged >365d transcript must be excluded from FTS: %s", r_old_s.data)
	r_sess_all := run_command(Memory_Sessions{limit = 50}, ui)
	testing.expect(t, r_sess_all.ok, r_sess_all.error)
	testing.expect(t, strings.contains(r_sess_all.data, sid_old) && strings.contains(r_sess_all.data, sid_610) &&
		strings.contains(r_sess_all.data, sid_oversized) && strings.contains(r_sess_all.data, sid_bigline) &&
		strings.contains(r_sess_all.data, sid_zst), "memory_sessions must list all long-horizon/oversized/zst sessions")
	r_old_read := run_command(Memory_Read_Session{session_id = sid_old, from_turn = 1, to_turn = 5}, ui)
	testing.expectf(t, r_old_read.ok && strings.contains(r_old_read.data, "aged_400d_horizon_marker") && strings.contains(r_old_read.data, "aged_400d_reply_marker"),
		"aged >365d transcript must be readable via disk fallback: %s", r_old_read.data)

	// 2. >600-turn transcript: reading turns 550..560 via memory_read_session disk fallback!
	r_610 := run_command(Memory_Read_Session{session_id = sid_610, from_turn = 550, to_turn = 560}, ui)
	testing.expectf(t, r_610.ok, "reading turns 550..560 failed: %s", r_610.error)
	testing.expect(t, strings.contains(r_610.data, "LongTurn_550") && strings.contains(r_610.data, "LongTurn_560"), "turns 550..560 must be returned")
	testing.expect(t, !strings.contains(r_610.data, "LongTurn_549") && !strings.contains(r_610.data, "LongTurn_561"), "window must stay bounded to 550..560")

	// 3. Oversized (>cap, turn_count == -1, chunks_complete == 0) transcript readable cleanly via disk fallback!
	r_over := run_command(Memory_Read_Session{session_id = sid_oversized, from_turn = 55, to_turn = 60}, ui)
	testing.expectf(t, r_over.ok, "oversized disk fallback failed: %s", r_over.error)
	testing.expect(t, strings.contains(r_over.data, "OversizedCapTurn_55") && strings.contains(r_over.data, "OversizedCapTurn_60"),
		"oversized transcript disk fallback must return turns 55..60")

	// 4. Real Codex .jsonl.zst rollout readable (prose + tools)!
	r_zst := run_command(Memory_Read_Session{session_id = sid_zst, from_turn = 1, to_turn = 5, include_tools = true}, ui)
	testing.expectf(t, r_zst.ok, "Codex .jsonl.zst read failed: %s", r_zst.error)
	testing.expect(t, strings.contains(r_zst.data, "eval_zst_turn1_canary") && strings.contains(r_zst.data, "eval_zst_turn2_canary") &&
		strings.contains(r_zst.data, "zst_tool_pass_canary"), "Codex .jsonl.zst must return prose and tool output")

	// 5. End-to-end L0 -> L1 -> L2 loop with verifiable content-hashed refs + stale_ref detection!
	h6 := memory_turn_hash6("User: Always verify WAL checkpoint mode before migrating")
	ref_str := fmt.tprintf("%s#1@%s", sid_ref, h6)
	testing.expectf(t, memory_ref_ok(ref_str), "ref %q must pass memory_ref_ok", ref_str)

	r_wr := run_command(Memory_Write{
		op     = "add",
		target = "memory",
		kind   = "fact",
		text   = "Verify WAL checkpoint mode before running schema migrations.",
		refs   = ref_str,
	}, ui)
	testing.expectf(t, r_wr.ok, "Memory_Write with refs failed: %s", r_wr.error)

	// L0 memory_loaded surfaces the cited fact + session_id handle.
	r_l0 := run_command(Memory_Loaded{}, panel1)
	testing.expectf(t, r_l0.ok, "Memory_Loaded failed: %s", r_l0.error)
	testing.expect(t, strings.contains(r_l0.data, "Verify WAL checkpoint mode") && strings.contains(r_l0.data, sid_ref),
		"L0 memory_loaded must surface cited fact and session handle")

	// L2 verify matching hash -> clean match (no stale_ref).
	r_ref_ok := run_command(Memory_Read_Session{session_id = sid_ref, from_turn = 1, to_turn = 1, expect_hash = h6}, panel1)
	testing.expectf(t, r_ref_ok.ok && !strings.contains(r_ref_ok.data, `"stale_ref":true`),
		"matching expect_hash must not trigger stale_ref: %s", r_ref_ok.data)

	// Mutate turn 1 on disk -> L2 read returns stale_ref: true!
	memory_sync_wait()
	testing.expect(t, eval_write(tr_ref, fmt.tprintf(
		`{{"type":"session","id":"reft","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Modified turn body invalidating content hash"}}}}`+"\n",
		iso_now, proj, iso_now,
	)))
	r_ref_stale := run_command(Memory_Read_Session{session_id = sid_ref, from_turn = 1, to_turn = 1, expect_hash = h6}, panel1)
	testing.expectf(t, r_ref_stale.ok && strings.contains(r_ref_stale.data, `"stale_ref":true`),
		"mutated turn must trigger stale_ref: true: %s", r_ref_stale.data)

	// 6. Fail-closed security checks: symlink replacement, chmod 000, and credential-protected inode!
	memory_sync_wait()

	// 6a. Symlink replacement -> uniform "not found or out of scope".
	outside_file := fmt.tprintf("%s/outside-secret.txt", root)
	testing.expect(t, eval_write(outside_file, "outside_secret_content\n"))
	_ = os.remove(tr_sym)
	c_outside := strings.clone_to_cstring(outside_file, context.temp_allocator)
	c_sym := strings.clone_to_cstring(tr_sym, context.temp_allocator)
	testing.expect(t, posix.symlink(c_outside, c_sym) == .OK, "symlink setup failed")
	r_sym := run_command(Memory_Read_Session{session_id = sid_sym}, ui)
	testing.expectf(t, !r_sym.ok && r_sym.error == "not found or out of scope",
		"symlink transcript must fail closed uniformly, got ok=%v err=%q", r_sym.ok, r_sym.error)

	// 6b. chmod 000 -> uniform "not found or out of scope".
	c_chmod := strings.clone_to_cstring(tr_chmod, context.temp_allocator)
	testing.expect(t, posix.chmod(c_chmod, {}) == .OK, "chmod 000 setup failed")
	defer _ = posix.chmod(c_chmod, {.IRUSR, .IWUSR})
	r_chmod := run_command(Memory_Read_Session{session_id = sid_chmod}, ui)
	testing.expectf(t, !r_chmod.ok && r_chmod.error == "not found or out of scope",
		"chmod 000 transcript must fail closed uniformly, got ok=%v err=%q", r_chmod.ok, r_chmod.error)

	// 6c. Credential-protected path (hard-linked to pi_agent/auth.json, included in credential_ids()) -> uniform "not found or out of scope".
	auth_cred := fmt.tprintf("%s/auth.json", pi_agent)
	testing.expect(t, eval_write(auth_cred, `{"access_token":"secret_cred_canary"}`+"\n"))
	c_auth := strings.clone_to_cstring(auth_cred, context.temp_allocator)
	auth_st: posix.stat_t
	testing.expect(t, posix.stat(c_auth, &auth_st) == .OK, "stat auth.json")
	cids := credential_ids()
	cred_listed := false
	for cid in cids {
		if cid.dev == u64(auth_st.st_dev) && cid.inode == u64(auth_st.st_ino) {
			cred_listed = true
			break
		}
	}
	testing.expect(t, cred_listed, "credential_ids() must include pi_agent/auth.json (dev, ino)")
	_ = os.remove(tr_cred)
	c_cred := strings.clone_to_cstring(tr_cred, context.temp_allocator)
	testing.expect(t, posix.link(c_auth, c_cred) == .OK, "hard-link to credential file setup failed")
	r_cred := run_command(Memory_Read_Session{session_id = sid_cred}, ui)
	testing.expectf(t, !r_cred.ok && r_cred.error == "not found or out of scope",
		"credential-protected transcript must fail closed uniformly, got ok=%v err=%q", r_cred.ok, r_cred.error)
}

// ---- 4. Unified No-Broadcast, Privilege Isolation Matrix & Bounded Memory/Cache Eval ----

@(test)
memory_eval_no_broadcast_and_privilege_matrix :: proc(t: ^testing.T) {
	root := eval_test_dir("matrix")
	defer os.remove_all(root)

	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	claude_a := fmt.tprintf("%s/claude-a", root)
	pi_agent := fmt.tprintf("%s/pi-agent", root)
	codex_home := fmt.tprintf("%s/codex-home", root)
	proj_a := fmt.tprintf("%s/proj-a", root)
	proj_b := fmt.tprintf("%s/proj-b", root)
	for d in ([]string{
		ddir,
		fmt.tprintf("%s/memory", notes),
		fmt.tprintf("%s/projects/proj-a", claude_a),
		fmt.tprintf("%s/sessions/proj-a", pi_agent),
		fmt.tprintf("%s/sessions/proj-b", pi_agent),
		codex_home,
		fmt.tprintf("%s/.git", proj_a),
		fmt.tprintf("%s/.git", proj_b),
	}) {
		os.make_directory_all(d)
	}

	old_state := state
	old_home := home_root
	old_cooldown := memory_sync_cooldown
	old_ev_cb := window.test_event
	old_data, had_data := os.lookup_env("DECKHAND_DATA_DIR", context.temp_allocator)
	old_cl, had_cl := os.lookup_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	old_pi, had_pi := os.lookup_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	old_cx, had_cx := os.lookup_env("CODEX_HOME", context.temp_allocator)
	memory_sync_cooldown = 0
	memory_sync_reset()
	defer {
		window.test_event = old_ev_cb
		memory_sync_cooldown = old_cooldown
		memory_sync_reset()
		state = old_state
		home_root = old_home
		if had_data do os.set_env("DECKHAND_DATA_DIR", old_data)
		else do os.unset_env("DECKHAND_DATA_DIR")
		if had_cl do os.set_env("CLAUDE_CONFIG_DIR", old_cl)
		else do os.unset_env("CLAUDE_CONFIG_DIR")
		if had_pi do os.set_env("PI_CODING_AGENT_DIR", old_pi)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		if had_cx do os.set_env("CODEX_HOME", old_cx)
		else do os.unset_env("CODEX_HOME")
	}

	os.set_env("DECKHAND_DATA_DIR", ddir)
	os.set_env("CLAUDE_CONFIG_DIR", claude_a)
	os.set_env("PI_CODING_AGENT_DIR", pi_agent)
	os.set_env("CODEX_HOME", codex_home)
	home_root = ddir
	state = {}
	state.settings.home_dir = notes
	state.projects = make([dynamic]Project, context.temp_allocator)
	append(&state.projects,
		Project{id = 1, cwd = proj_a, label = "proj-a"},
		Project{id = 2, cwd = proj_b, label = "proj-b"},
	)
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	sa := Open_Session{id = 10, project_id = 1, cwd = proj_a}
	sa.tabs = make([dynamic]Tab, context.temp_allocator)
	append(&sa.tabs, Tab{id = 101, kind = Pi_Tab{}})
	sb := Open_Session{id = 20, project_id = 2, cwd = proj_b}
	sb.tabs = make([dynamic]Tab, context.temp_allocator)
	append(&sb.tabs, Tab{id = 201, kind = Pi_Tab{}})
	sh := Open_Session{id = 30, project_id = 0, cwd = notes, home = true}
	sh.tabs = make([dynamic]Tab, context.temp_allocator)
	append(&sh.tabs, Tab{id = 301, kind = Pi_Tab{}})
	append(&state.open_sessions, sa, sb, sh)

	now_s := time.time_to_unix(time.now())
	iso := eval_iso_days_ago(now_s, 1)

	tr_a := fmt.tprintf("%s/sessions/proj-a/sess-a.jsonl", pi_agent)
	testing.expect(t, eval_write(tr_a, fmt.tprintf(
		`{{"type":"session","id":"ma","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Matrix prose turn for proj_a_prose_canary"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"text","text":"Running tests."}},{{"type":"toolCall","id":"mt1","name":"bash","arguments":{{"command":"./build.sh test matrix_tool_secret_canary"}}}}]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"mt1","toolName":"bash","isError":true,"content":"Error: matrix_tool_err_canary"}}}}`+"\n",
		iso, proj_a, iso, iso, iso,
	)))
	tr_b := fmt.tprintf("%s/sessions/proj-b/sess-b.jsonl", pi_agent)
	testing.expect(t, eval_write(tr_b, fmt.tprintf(
		`{{"type":"session","id":"mb","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Matrix prose turn for proj_b_only_canary"}}}}`+"\n",
		iso, proj_b, iso,
	)))

	ui := Caller{kind = .UI}
	panel_a := Caller{kind = .Panel, tab_id = 101}
	panel_b := Caller{kind = .Panel, tab_id = 201}
	home_panel := Caller{kind = .Panel, tab_id = 301}
	ctl := Caller{kind = .Control}
	scr := Caller{kind = .Script}
	hub_ui := Caller{kind = .UI, hub = true}
	web_ui := Caller{kind = .UI, web = true}
	mod_all := Caller{kind = .Mod, mod_id = "eval-mod", mod_caps = MOD_CAPS_ALL}

	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)
	sid_a := memory_session_id(fs_real(tr_a))
	sid_b := memory_session_id(fs_real(tr_b))

	// Spy on window.test_event across all 4 commands and all callers.
	eval_cmd_event_count = 0
	window.test_event = proc(ev: Event) {
		if _, is_cmd := ev.(Command_Event); is_cmd {
			eval_cmd_event_count += 1
		}
	}

	// Positive control: verify the spy actually fires for a normal broadcasting command, then reset.
	r_pos := run_command(Set_Memory_Fts_Retention{days = 180}, ui)
	testing.expectf(t, r_pos.ok && eval_cmd_event_count > 0,
		"positive control: broadcasting command must trigger window.test_event spy (got %d)", eval_cmd_event_count)
	memory_sync_wait()
	eval_cmd_event_count = 0

	all_callers := [?]Caller{ui, panel_a, panel_b, home_panel, ctl, scr, hub_ui, web_ui, mod_all}
	for c in all_callers {
		r_ms := run_command(Memory_Sessions{limit = 10}, c)
		r_mr := run_command(Memory_Read_Session{session_id = sid_a, from_turn = 1, to_turn = 5}, c)
		r_mq := run_command(Memory_Query{sql = "SELECT count(*) FROM sessions"}, c)
		r_md := run_command(Memory_Describe{}, c)

		if c.kind == .Mod {
			testing.expect(t, !r_ms.ok, ".Mod must be refused memory_sessions")
			testing.expect(t, !r_mr.ok, ".Mod must be refused memory_read_session")
			testing.expect(t, !r_mq.ok, ".Mod must be refused memory_query")
			testing.expect(t, !r_md.ok, ".Mod must be refused memory_describe")
		} else {
			testing.expectf(t, r_ms.ok, "caller %v failed memory_sessions: %s", c.kind, r_ms.error)
			testing.expectf(t, r_mq.ok, "caller %v failed memory_query: %s", c.kind, r_mq.error)
			testing.expectf(t, r_md.ok, "caller %v failed memory_describe: %s", c.kind, r_md.error)
			if c.tab_id == 201 {
				// Cross-project panel_b must fail closed reading proj_a's session.
				testing.expect(t, !r_mr.ok && r_mr.error == "not found or out of scope", "cross-project tab must fail closed on memory_read_session")
			} else {
				testing.expectf(t, r_mr.ok, "caller %v failed memory_read_session on in-scope session: %s", c.kind, r_mr.error)
			}
		}
	}
	testing.expect_value(t, eval_cmd_event_count, 0)

	// Tool privilege isolation matrix across memory_read_session (include_tools),
	// memory_search (role="tool"), and memory_query (events.role='tool').
	tool_allowed := [?]Caller{ui, panel_a, ctl, home_panel}
	for c in tool_allowed {
		r_rs := run_command(Memory_Read_Session{session_id = sid_a, from_turn = 1, to_turn = 5, include_tools = true}, c)
		testing.expectf(t, r_rs.ok && strings.contains(r_rs.data, "matrix_tool_err_canary"),
			"allowed caller %v must get tool output via include_tools: %s", c.kind, r_rs.data)

		r_sr := run_command(Memory_Search{query = "matrix_tool_err_canary", role = "tool"}, c)
		testing.expectf(t, r_sr.ok && strings.contains(r_sr.data, "matrix_tool_err_canary"),
			"allowed caller %v must find tool_fts via role=tool: %s", c.kind, r_sr.data)

		r_qr := run_command(Memory_Query{sql = "SELECT count(*) FROM events WHERE role = 'tool'"}, c)
		testing.expectf(t, r_qr.ok, "allowed caller %v query failed: %s", c.kind, r_qr.error)
		if o, ok := eval_parse_obj(t, r_qr.data); ok {
			cnt, _ := eval_int(o["rows"].(json.Array)[0].(json.Array)[0])
			testing.expectf(t, cnt > 0, "allowed caller %v must see tool rows in events, got %d", c.kind, cnt)
		}
	}

	tool_denied := [?]Caller{hub_ui, web_ui, scr, panel_b, Caller{kind = .Control, hub = true}}
	for c in tool_denied {
		r_rs := run_command(Memory_Read_Session{session_id = sid_a, from_turn = 1, to_turn = 5, include_tools = true}, c)
		testing.expectf(t, !r_rs.ok, "denied caller %v (hub=%v web=%v tab=%d) must be refused include_tools", c.kind, c.hub, c.web, c.tab_id)

		r_sr := run_command(Memory_Search{query = "matrix_tool_err_canary", role = "tool"}, c)
		if c.tab_id == 201 {
			// panel_b is a local project tab, so role="tool" is allowed for proj_b only -> 0 hits for proj_a's tool!
			testing.expectf(t, r_sr.ok && strings.contains(r_sr.data, `"total":0`), "panel_b must see 0 tool hits from proj_a: %s", r_sr.data)
		} else {
			testing.expectf(t, !r_sr.ok, "denied caller %v (hub=%v web=%v tab=%d) must be refused role=tool", c.kind, c.hub, c.web, c.tab_id)
		}

		r_qr := run_command(Memory_Query{sql = "SELECT count(*) FROM events WHERE role = 'tool'"}, c)
		testing.expectf(t, r_qr.ok, "denied caller %v query failed: %s", c.kind, r_qr.error)
		if o, ok := eval_parse_obj(t, r_qr.data); ok {
			cnt, _ := eval_int(o["rows"].(json.Array)[0].(json.Array)[0])
			testing.expectf(t, cnt == 0, "denied caller %v (hub=%v web=%v tab=%d) must see 0 tool rows in events, got %d", c.kind, c.hub, c.web, c.tab_id, cnt)
		}
	}

	// Still zero Command_Events across the entire matrix!
	testing.expect_value(t, eval_cmd_event_count, 0)
	window.test_event = old_ev_cb

	// Bounded memory / LRU cache sanity check: verify cache actually hits, reaches capacity,
	// evicts cleanly across multiple distinct scopes/session_ids (> MEMORY_QUERY_CACHE_MAX), and
	// invalidates on gen bumps without ever exceeding MEMORY_QUERY_CACHE_MAX.
	// Drain any async sync kicked off by earlier Memory_Search/Memory_Sessions calls so
	// completed_gen stays stable unless explicitly bumped below.
	memory_sync_wait()
	memory_query_cache_clear()
	_, _, init_cached := memory_query_cache_stats()
	testing.expect_value(t, init_cached, 0)

	// Two consecutive identical queries must exercise a real cache hit.
	testing.expect(t, run_command(Memory_Query{sql = "SELECT count(*) FROM sessions"}, ui).ok)
	testing.expect(t, run_command(Memory_Query{sql = "SELECT count(*) FROM sessions"}, ui).ok)
	hits_after_repeat, _, _ := memory_query_cache_stats()
	testing.expectf(t, hits_after_repeat >= 1, "expected >= 1 LRU cache hit on repeated query, got %d", hits_after_repeat)

	peak_cached := 0
	for i in 0 ..< 20 {
		r: Result
		switch i % 4 {
		case 0:
			r = run_command(Memory_Query{sql = "SELECT count(*) FROM sessions"}, ui)
		case 1:
			r = run_command(Memory_Query{sql = "SELECT count(*) FROM events", session_id = sid_a}, ui)
		case 2:
			r = run_command(Memory_Query{sql = "SELECT count(*) FROM events", session_id = sid_b}, ui)
		case 3:
			r = run_command(Memory_Query{sql = "SELECT count(*) FROM sessions"}, panel_a)
		}
		testing.expectf(t, r.ok, "bounded cache query %d failed: %s", i, r.error)
		if i % 5 == 4 {
			_ = memory_sync_bump_gen()
		}
		_, _, cached_now := memory_query_cache_stats()
		if cached_now > peak_cached do peak_cached = cached_now
		testing.expectf(t, cached_now <= MEMORY_QUERY_CACHE_MAX,
			"query %d: cached snapshots %d exceeded MEMORY_QUERY_CACHE_MAX (%d)", i, cached_now, MEMORY_QUERY_CACHE_MAX)
	}
	total_hits, total_misses, _ := memory_query_cache_stats()
	testing.expectf(t, peak_cached == MEMORY_QUERY_CACHE_MAX,
		"LRU cache should reach full capacity (%d), got peak=%d", MEMORY_QUERY_CACHE_MAX, peak_cached)
	testing.expectf(t, total_hits >= 1 && total_misses > MEMORY_QUERY_CACHE_MAX,
		"expected real cache hits (>=1) and evictions (misses > %d), got hits=%d misses=%d",
		MEMORY_QUERY_CACHE_MAX, total_hits, total_misses)

	memory_query_shutdown()
	_, _, post_shutdown := memory_query_cache_stats()
	testing.expect_value(t, post_shutdown, 0)
}
