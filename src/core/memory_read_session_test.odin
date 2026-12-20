package core

// Comprehensive deterministic tests for PR 1 (Bitter-Lesson Agent Memory Plan):
//   1. Schema v6 -> v7 migration, unified memory_session_id (with Codex .zst stripping),
//      prose-anchored turn numbering, 16-64 MB turn counting, >64 MB turn_count = -1,
//      skipped_oversized_lines, chunks_truncated, and retention pruning clearing chunks_complete.
//   2. memory_excerpt_centered (deep-offset match centering, Porter-stem >=4-char prefix fallback,
//      multi-token density, UTF-8 safety) & memory_fts_parse (quoted phrases, safe quoted prefix
//      wildcards with >=3 alnum final-segment guard, stripped metacharacters, session_id on hits).
//   3. Canonical project alignment: linked git worktrees see & open parent repo transcripts while
//      monorepo siblings (svc-a vs svc-b) stay strictly isolated across search/sessions/open/read.
//   4. memory_sessions & async memory_read_session (fast path, disk fallback, turn checkpoint
//      paging, 32 KiB cap, expect_hash / stale_ref, include_tools privilege gate + redaction,
//      Codex .jsonl.zst streaming, async pending -> private Finished_Event, per-caller cap,
//      Request_Cancel, no Command_Event leakage, .Mod denial, symlink/chmod/collision fail-closed).
//   5. memory_loaded Recent Sessions enrichment (id preserved + session_id added, closed pi
//      sessions from v7 DB, create_if_missing = false never creates or migrates v6 DB, no
//      episode_summary injection).

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core:unicode/utf8"
import jg "../jsonguard"
import sq "../sqlite"

@(private = "file")
pr1_test_dir :: proc(tag: string) -> string {
	base := strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")
	if base == "" do base = "/tmp"
	d := fmt.aprintf("%s/dh-mem-pr1-%s-%d-%d", base, tag, posix.getpid(), time.tick_now()._nsec, allocator = context.temp_allocator)
	os.make_directory_all(d)
	return fs_real(d)
}

@(private = "file")
pr1_write :: proc(path, text: string) {
	slash := strings.last_index_byte(path, '/')
	if slash > 0 do os.make_directory_all(path[:slash])
	_ = os.write_entire_file(path, transmute([]u8)text)
}

@(private = "file")
pr1_parse_obj :: proc(t: ^testing.T, data: string) -> (json.Object, bool) {
	v, err := jg.parse_string(data, .JSON, true, context.temp_allocator)
	if err != nil {
		testing.expectf(t, false, "invalid JSON %v: %s", err, data)
		return nil, false
	}
	o, ok := v.(json.Object)
	if !ok {
		testing.expectf(t, false, "expected JSON object: %s", data)
		return nil, false
	}
	return o, true
}

@(test)
memory_pr1_schema_v7_session_id_and_prose_turns :: proc(t: ^testing.T) {
	// 1. memory_session_id format, determinism, and .zst normalization.
	plain := "/tmp/codex/sessions/2026/12/01/rollout-2026-12-01-abc.jsonl"
	zst := "/tmp/codex/sessions/2026/12/01/rollout-2026-12-01-abc.jsonl.zst"
	zst_up := "/tmp/codex/sessions/2026/12/01/rollout-2026-12-01-abc.jsonl.ZST"
	sid_plain := memory_session_id(plain)
	sid_zst := memory_session_id(zst)
	sid_zst_up := memory_session_id(zst_up)
	testing.expect(t, memory_session_id_valid(sid_plain), "memory_session_id must match sess_<16hex>")
	testing.expect_value(t, sid_plain, sid_zst)
	testing.expect_value(t, sid_plain, sid_zst_up)
	testing.expect(t, memory_session_id("/tmp/a.jsonl") != memory_session_id("/tmp/b.jsonl"), "distinct paths must produce distinct session_ids")

	root := pr1_test_dir("v7")
	defer os.remove_all(root)

	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	claude_a := fmt.tprintf("%s/claude-a", root)
	pi_agent := fmt.tprintf("%s/pi-agent", root)
	codex_home := fmt.tprintf("%s/codex-home", root)
	proj := fmt.tprintf("%s/repo", root)
	for d in ([]string{ddir, notes, claude_a, pi_agent, codex_home, proj}) do os.make_directory_all(d)

	old_state := state
	old_cooldown := memory_sync_cooldown
	old_max_tr := memory_max_transcript_bytes
	old_max_stream := memory_max_stats_stream_bytes
	memory_sync_cooldown = 0
	memory_sync_reset()
	old_data_env := os.get_env("DECKHAND_DATA_DIR", context.temp_allocator)
	old_claude_env := os.get_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	old_pi_env := os.get_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	old_codex_env := os.get_env("CODEX_HOME", context.temp_allocator)
	os.set_env("DECKHAND_DATA_DIR", ddir)
	os.set_env("CLAUDE_CONFIG_DIR", claude_a)
	os.set_env("PI_CODING_AGENT_DIR", pi_agent)
	os.set_env("CODEX_HOME", codex_home)
	defer {
		memory_max_transcript_bytes = old_max_tr
		memory_max_stats_stream_bytes = old_max_stream
		memory_sync_cooldown = old_cooldown
		memory_sync_reset()
		if old_data_env != "" do os.set_env("DECKHAND_DATA_DIR", old_data_env)
		else do os.unset_env("DECKHAND_DATA_DIR")
		if old_claude_env != "" do os.set_env("CLAUDE_CONFIG_DIR", old_claude_env)
		else do os.unset_env("CLAUDE_CONFIG_DIR")
		if old_pi_env != "" do os.set_env("PI_CODING_AGENT_DIR", old_pi_env)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		if old_codex_env != "" do os.set_env("CODEX_HOME", old_codex_env)
		else do os.unset_env("CODEX_HOME")
		state = old_state
	}
	state = {}
	state.settings.home_dir = notes

	// 2. Seed a v6 DB and verify v6 -> v7 upgrade writes meta('schema_version'='7') & ('turn_numbering_version'='2').
	db_path := memory_db_path()
	{
		raw_db, err := sq.open_readwrite(db_path)
		testing.expect_value(t, err, "")
		testing.expect_value(t, sq.exec(raw_db, `
			CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
			INSERT INTO meta(key, value) VALUES ('schema_version', '6');
			CREATE TABLE sources (path TEXT PRIMARY KEY);
		`), "")
		sq.close(raw_db)
	}

	// Write a normal Claude transcript with tool calls + tool results interspersed between 4 prose turns.
	cl_normal := fmt.tprintf("%s/projects/repo/normal.jsonl", claude_a)
	pr1_write(cl_normal, fmt.tprintf(
		`{{"type":"user","cwd":%q,"timestamp":"2026-12-01T10:00:00Z","message":{{"role":"user","content":"First user prose turn"}}}}` + "\n" +
		`{{"type":"assistant","cwd":%q,"timestamp":"2026-12-01T10:00:05Z","message":{{"role":"assistant","model":"claude-sonnet-4-6","content":[{{"type":"tool_use","id":"t1","name":"bash","input":{{"command":"ls"}}}}]}}}}` + "\n" +
		`{{"type":"user","cwd":%q,"timestamp":"2026-12-01T10:00:06Z","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"t1","content":"ok","is_error":false}}]}}}}` + "\n" +
		`{{"type":"assistant","cwd":%q,"timestamp":"2026-12-01T10:00:10Z","message":{{"role":"assistant","model":"claude-sonnet-4-6","content":[{{"type":"text","text":"Second prose turn assistant"}}]}}}` + "\n" +
		`{{"type":"user","cwd":%q,"timestamp":"2026-12-01T10:01:00Z","message":{{"role":"user","content":"Third prose turn user"}}}}` + "\n" +
		`{{"type":"assistant","cwd":%q,"timestamp":"2026-12-01T10:01:05Z","message":{{"role":"assistant","model":"claude-sonnet-4-6","content":[{{"type":"text","text":"Fourth prose turn assistant"}}]}}}` + "\n",
		proj, proj, proj, proj, proj, proj,
	))

	// Write a Claude transcript containing an oversized line (> CLAUDE_DISK_CHUNK).
	cl_over := fmt.tprintf("%s/projects/repo/oversized.jsonl", claude_a)
	big_pad := strings.repeat("x", CLAUDE_DISK_CHUNK + 512, context.temp_allocator)
	pr1_write(cl_over, fmt.tprintf(
		`{{"type":"user","cwd":%q,"timestamp":"2026-12-01T11:00:00Z","message":{{"role":"user","content":"Before oversized line"}}}}` + "\n" +
		`{{"type":"user","cwd":%q,"timestamp":"2026-12-01T11:00:01Z","message":{{"role":"user","content":"%s"}}}}` + "\n" +
		`{{"type":"assistant","cwd":%q,"timestamp":"2026-12-01T11:00:02Z","message":{{"role":"assistant","content":[{{"type":"text","text":"After oversized line"}}]}}}` + "\n",
		proj, proj, big_pad, proj,
	))

	// Write a pi transcript with > MEMORY_TRANSCRIPT_MAX_CHUNKS (205 prose turns) to test chunks_truncated.
	pi_many := fmt.tprintf("%s/sessions/repo/many.jsonl", pi_agent)
	{
		sb := strings.builder_make(context.temp_allocator)
		fmt.sbprintf(&sb, `{{"type":"session","cwd":%q,"timestamp":"2026-12-01T12:00:00Z"}}` + "\n", proj)
		for i in 1 ..= MEMORY_TRANSCRIPT_MAX_CHUNKS + 5 {
			role := i % 2 == 1 ? "user" : "assistant"
			fmt.sbprintf(&sb, `{{"type":"message","timestamp":"2026-12-01T12:01:00Z","message":{{"role":%q,"content":[{{"type":"text","text":"Many turn %d"}}]}}}}` + "\n", role, i)
		}
		pr1_write(pi_many, strings.to_string(sb))
	}

	ui := Caller{kind = .UI}
	r_reb := run_command(Memory_Rebuild{full = false}, ui)
	testing.expect(t, r_reb.ok, r_reb.error)

	// Inspect upgraded DB metadata and columns.
	db, oerr := memory_query_db_get(db_path, create_if_missing = false)
	testing.expect_value(t, oerr, "")
	if db != nil {
		if st, perr := sq.prepare(db, "SELECT value FROM meta WHERE key = 'turn_numbering_version'"); perr == "" && st != nil {
			testing.expect(t, sq.step(st) == sq.ROW && sq.column_text(st, 0) == "2", "meta must record turn_numbering_version = 2")
			sq.finalize(st)
		}

		// Normal session: turn_count == 4 (prose only, ignoring tool_use/tool_result), chunks_complete == 1, skipped == 0.
		if st, perr := sq.prepare(db, "SELECT session_id, turn_count, chunks_complete, skipped_oversized_lines FROM sources WHERE path = ?1"); perr == "" && st != nil {
			sq.bind_text(st, 1, cl_normal)
			testing.expect(t, sq.step(st) == sq.ROW, "normal claude source row missing")
			testing.expect_value(t, sq.column_text(st, 0), memory_session_id(cl_normal))
			testing.expect_value(t, int(sq.column_int64(st, 1)), 4)
			testing.expect_value(t, int(sq.column_int64(st, 2)), 1)
			testing.expect_value(t, int(sq.column_int64(st, 3)), 0)
			sq.finalize(st)
		}

		// Chunks must record role ('user' / 'assistant') and session_id.
		if st, perr := sq.prepare(db, "SELECT role, start_pos FROM chunks WHERE session_id = ?1 ORDER BY start_pos ASC"); perr == "" && st != nil {
			sq.bind_text(st, 1, memory_session_id(cl_normal))
			roles := make([dynamic]string, context.temp_allocator)
			for sq.step(st) == sq.ROW do append(&roles, sq.column_text(st, 0))
			sq.finalize(st)
			testing.expect_value(t, len(roles), 4)
			if len(roles) == 4 {
				testing.expect_value(t, roles[0], "user")
				testing.expect_value(t, roles[1], "assistant")
				testing.expect_value(t, roles[2], "user")
				testing.expect_value(t, roles[3], "assistant")
			}
		}

		// Oversized-line session: skipped_oversized_lines == 1, chunks_complete == 0.
		if st, perr := sq.prepare(db, "SELECT turn_count, chunks_complete, skipped_oversized_lines FROM sources WHERE path = ?1"); perr == "" && st != nil {
			sq.bind_text(st, 1, cl_over)
			testing.expect(t, sq.step(st) == sq.ROW)
			testing.expect_value(t, int(sq.column_int64(st, 0)), 2)
			testing.expect_value(t, int(sq.column_int64(st, 1)), 0)
			testing.expect_value(t, int(sq.column_int64(st, 2)), 1)
			sq.finalize(st)
		}

		// >MEMORY_TRANSCRIPT_MAX_CHUNKS session: turn_count == 205, chunks_complete == 0.
		if st, perr := sq.prepare(db, "SELECT turn_count, chunks_complete FROM sources WHERE path = ?1"); perr == "" && st != nil {
			sq.bind_text(st, 1, pi_many)
			testing.expect(t, sq.step(st) == sq.ROW)
			testing.expect_value(t, int(sq.column_int64(st, 0)), MEMORY_TRANSCRIPT_MAX_CHUNKS + 5)
			testing.expect_value(t, int(sq.column_int64(st, 1)), 0)
			sq.finalize(st)
		}
	}

	// 3. Test 16-64 MB streaming path (accurate turn_count, chunks_complete == false) AND
	//    >64 MB header+tail skip path (turn_count == -1, chunks_complete == false) using test overrides.
	memory_max_transcript_bytes = 256
	memory_max_stats_stream_bytes = 2048
	stream_src := Memory_Source{
		path      = cl_normal,
		root_real = fmt.tprintf("%s/projects", claude_a),
		kind      = "transcript",
		harness   = "claude",
	}
	cids := credential_ids()
	ch_stream, _, _, _, st_stream, ok_stream := memory_chunk_claude_transcript(stream_src, context.temp_allocator, has_cred_snapshot = true, cred_ids = cids)
	testing.expect(t, ok_stream, "16-64 MB streaming parse must succeed")
	testing.expect_value(t, len(ch_stream), 0)
	testing.expect_value(t, st_stream.turn_count, 4)
	testing.expect(t, !st_stream.chunks_complete, "16-64 MB streaming must set chunks_complete = false")

	// Shrink max_stats_stream_bytes below cl_normal size to force >64 MB header+tail skip path.
	memory_max_transcript_bytes = 128
	memory_max_stats_stream_bytes = 256
	_, _, _, _, st_partial, ok_partial := memory_chunk_claude_transcript(stream_src, context.temp_allocator, has_cred_snapshot = true, cred_ids = cids)
	testing.expect(t, ok_partial, ">64 MB partial scan must succeed")
	testing.expect_value(t, st_partial.turn_count, -1)
	testing.expect(t, !st_partial.chunks_complete, ">64 MB partial scan must set chunks_complete = false")

	// 4. Retention pruning must clear sources.chunks_complete = 0 when transcript chunks age out.
	memory_max_transcript_bytes = old_max_tr
	memory_max_stats_stream_bytes = old_max_stream
	rw_db, rw_err := memory_open_db(db_path)
	testing.expect_value(t, rw_err, "")
	if rw_db != nil {
		defer sq.close(rw_db)
		future_now := time.time_to_unix(time.now()) + MEMORY_TRANSCRIPT_RETENTION_SECS + 86400 * 30
		pruned, perr := memory_prune_expired_transcript_chunks(rw_db, future_now)
		testing.expect_value(t, perr, "")
		testing.expect(t, pruned > 0, "expected retention pruning to remove transcript chunks")
		if st, qerr := sq.prepare(rw_db, "SELECT chunks_complete FROM sources WHERE path = ?1"); qerr == "" && st != nil {
			sq.bind_text(st, 1, cl_normal)
			testing.expect(t, sq.step(st) == sq.ROW)
			testing.expect_value(t, int(sq.column_int64(st, 0)), 0)
			sq.finalize(st)
		}
	}
}

@(test)
memory_pr1_excerpt_centered_and_fts_parse :: proc(t: ^testing.T) {
	// 1. memory_excerpt_centered: deep match at byte ~1,600 of a 2,000-byte chunk.
	prefix := strings.repeat("filler alpha beta gamma delta ", 54, context.temp_allocator) // ~1620 bytes
	deep_body := fmt.tprintf("%sFound schema column prc_v2 during database migration check. %s", prefix, strings.repeat("trailing epsilon zeta ", 20, context.temp_allocator))
	ex1 := memory_excerpt_centered(deep_body, []string{"prc_v2"}, MEMORY_EXCERPT_MAX_BYTES)
	testing.expect(t, len(ex1) <= MEMORY_EXCERPT_MAX_BYTES, "excerpt must respect MEMORY_EXCERPT_MAX_BYTES")
	testing.expect(t, utf8.valid_string(ex1), "excerpt must be valid UTF-8")
	testing.expect(t, strings.contains(ex1, "prc_v2"), fmt.tprintf("deep match must appear in centered excerpt: %s", ex1))
	testing.expect(t, strings.has_prefix(ex1, "…"), "clipped left edge must have ellipsis")
	testing.expect(t, strings.has_suffix(ex1, "…"), "clipped right edge must have ellipsis")

	// 2. Porter-stemmed hit fallback (>=4-char token prefix: "migrating" -> "migration").
	ex_stem := memory_excerpt_centered(deep_body, []string{"migrating"}, MEMORY_EXCERPT_MAX_BYTES)
	testing.expect(t, strings.contains(ex_stem, "migration"), fmt.tprintf("Porter-stemmed hit must center on migration: %s", ex_stem))
	testing.expect(t, len(ex_stem) <= MEMORY_EXCERPT_MAX_BYTES)

	// 3. Multi-token density prefers the window containing BOTH query tokens over an earlier 1-token hit.
	dense_body := fmt.tprintf(
		"Early mention of sqlite alone here. %sLater window mentions both sqlite and prc_v2 together in detail. %s",
		strings.repeat("padding words between sections ", 45, context.temp_allocator),
		strings.repeat("more tail text ", 20, context.temp_allocator),
	)
	ex_dense := memory_excerpt_centered(dense_body, []string{"sqlite", "prc_v2"}, MEMORY_EXCERPT_MAX_BYTES)
	testing.expect(t, strings.contains(ex_dense, "sqlite") && strings.contains(ex_dense, "prc_v2"), "densest window must include both tokens")

	// 4. Multi-byte UTF-8 boundary safety + no-match prefix fallback.
	utf8_body := fmt.tprintf("%sTargetMarker99 %s", strings.repeat("日本語テスト🚀 ", 120, context.temp_allocator), strings.repeat("終わり✓ ", 80, context.temp_allocator))
	ex_u8 := memory_excerpt_centered(utf8_body, []string{"TargetMarker99"}, MEMORY_EXCERPT_MAX_BYTES)
	testing.expect(t, utf8.valid_string(ex_u8) && len(ex_u8) <= MEMORY_EXCERPT_MAX_BYTES && strings.contains(ex_u8, "TargetMarker99"))
	ex_nomatch := memory_excerpt_centered(utf8_body, []string{"zzzz_absent"}, MEMORY_EXCERPT_MAX_BYTES)
	testing.expect(t, utf8.valid_string(ex_nomatch) && len(ex_nomatch) <= MEMORY_EXCERPT_MAX_BYTES && strings.has_suffix(ex_nomatch, "…"))

	// 5. memory_fts_parse: quoted phrases, quoted prefix wildcards with >=3 alnum final segment, stripped operators.
	e_phrase, _, tc_phrase := memory_fts_parse(`"prc_v2" "wal checkpoint"`, false)
	testing.expect_value(t, e_phrase, `"prc_v2" "wal checkpoint"`)
	testing.expect_value(t, tc_phrase, 2)

	e_pref, _, _ := memory_fts_parse(`sqlite* foo_bar*`, false)
	testing.expect_value(t, e_pref, `"sqlite"* "foo_bar"*`)

	// Short / short-final-segment wildcards must drop '*' so unicode61 never errors or runs 1-char scans.
	e_short, _, _ := memory_fts_parse(`a* db* prc_v2* foo_*`, false)
	testing.expect_value(t, e_short, `"a" "db" "prc_v2" "foo_"`)

	// Strip FTS5 operators & metacharacters (NOT, NEAR, ^, parens, unmatched quote).
	e_meta, _, _ := memory_fts_parse(`"unmatched ^sqlite NOT (NEAR(wal, lock))`, false)
	testing.expect_value(t, e_meta, `"unmatched" "sqlite" "wal" "lock"`)

	// Internal memory_fts_tokens / memory_fts_expr must remain untouched.
	internal_toks := memory_fts_tokens(`sqlite* "prc_v2"`)
	testing.expect_value(t, memory_fts_expr(internal_toks, false), `"sqlite" "prc_v2"`)

	// 6. End-to-end Memory_Search over SQLite FTS5 verifying phrase, prefix, metacharacter safety,
	//    match-centered excerpt scent, and grow-only session_id on transcript hits.
	root := pr1_test_dir("search")
	defer os.remove_all(root)
	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	pi_agent := fmt.tprintf("%s/pi-agent", root)
	proj := fmt.tprintf("%s/proj", root)
	for d in ([]string{ddir, notes, pi_agent, proj}) do os.make_directory_all(d)

	old_state := state
	old_cooldown := memory_sync_cooldown
	memory_sync_cooldown = 0
	memory_sync_reset()
	old_data_env := os.get_env("DECKHAND_DATA_DIR", context.temp_allocator)
	old_pi_env := os.get_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	os.set_env("DECKHAND_DATA_DIR", ddir)
	os.set_env("PI_CODING_AGENT_DIR", pi_agent)
	defer {
		memory_sync_cooldown = old_cooldown
		memory_sync_reset()
		if old_data_env != "" do os.set_env("DECKHAND_DATA_DIR", old_data_env)
		else do os.unset_env("DECKHAND_DATA_DIR")
		if old_pi_env != "" do os.set_env("PI_CODING_AGENT_DIR", old_pi_env)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		state = old_state
	}
	state = {}
	state.settings.home_dir = notes

	for retired in ([]string{"MEMORY.md", "daily/nested/old.md"}) {
		pr1_write(fmt.tprintf("%s/memory/%s", notes, retired), "retiredcanary\n")
	}
	pr1_write(fmt.tprintf("%s/memory/guide.md", notes), "# Notes\nRemember prc_v2 schema migration uses wal checkpoint.\n")
	pi_path := fmt.tprintf("%s/sessions/proj/2026-12-01_s1.jsonl", pi_agent)
	deep_turn := fmt.tprintf("%sDeep identifier prc_v2_target_8842 during schema migration check.", strings.repeat("context padding words ", 65, context.temp_allocator))
	pr1_write(pi_path, fmt.tprintf(
		`{{"type":"session","cwd":%q,"timestamp":"2026-12-01T10:00:00Z"}}` + "\n" +
		`{{"type":"message","timestamp":"2026-12-01T10:00:05Z","message":{{"role":"user","content":[{{"type":"text","text":%q}}]}}}}` + "\n",
		proj, deep_turn,
	))

	ui := Caller{kind = .UI}
	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)

	// Prefix + phrase + metacharacter search must execute cleanly and center on deep_turn match.
	r_pref := run_command(Memory_Search{query = `prc_v2_targ* NOT (NEAR("deep_absent"))`}, ui)
	testing.expect(t, r_pref.ok, r_pref.error)
	testing.expect(t, strings.contains(r_pref.data, "prc_v2_target_8842"), "match-centered excerpt must contain deep identifier")
	testing.expect(t, strings.contains(r_pref.data, memory_session_id(pi_path)), "transcript search hit must include session_id")

	arch := run_command(Memory_Search{query = "retiredcanary", kind = "memory"}, ui)
	testing.expect(t, arch.ok && strings.contains(arch.data, `"total":0`))
	for retired in ([]string{"MEMORY.md", "daily/nested/old.md"}) {
		raw, err := os.read_entire_file(fmt.tprintf("%s/memory/%s", notes, retired), context.temp_allocator)
		testing.expect(t, err == nil && string(raw) == "retiredcanary\n")
	}
	// Markdown hit must NOT carry a transcript session_id.
	r_md := run_command(Memory_Search{query = `"wal checkpoint"`, kind = "memory"}, ui)
	testing.expect(t, r_md.ok, r_md.error)
	testing.expect(t, strings.contains(r_md.data, "wal checkpoint"), "quoted phrase search must match markdown note")
	testing.expect(t, !strings.contains(r_md.data, `"session_id"`), "markdown hit must not have session_id")
}

@(test)
memory_pr1_canonical_project_worktree_and_monorepo_isolation :: proc(t: ^testing.T) {
	root := pr1_test_dir("wt")
	defer os.remove_all(root)

	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	pi_agent := fmt.tprintf("%s/pi-agent", root)
	repo_a := fmt.tprintf("%s/repo-a", root)
	wt_a := fmt.tprintf("%s/repo-a-worktrees/feat-1", root)
	wt_a_gd := fmt.tprintf("%s/.git/worktrees/feat-1", repo_a)
	mono := fmt.tprintf("%s/mono", root)
	mono_svca := fmt.tprintf("%s/svc-a", mono)
	mono_svcb := fmt.tprintf("%s/svc-b", mono)
	mono_wt := fmt.tprintf("%s/mono-worktrees/wt-1", root)
	mono_wt_svca := fmt.tprintf("%s/svc-a", mono_wt)
	mono_wt_gd := fmt.tprintf("%s/.git/worktrees/wt-1", mono)
	for d in ([]string{ddir, notes, pi_agent, wt_a_gd, wt_a, fmt.tprintf("%s/.git", mono), mono_svca, mono_svcb, mono_wt_svca, mono_wt_gd}) {
		os.make_directory_all(d)
	}
	pr1_write(fmt.tprintf("%s/.git", wt_a), fmt.tprintf("gitdir: %s\n", wt_a_gd))
	pr1_write(fmt.tprintf("%s/commondir", wt_a_gd), "../..\n")
	pr1_write(fmt.tprintf("%s/gitdir", wt_a_gd), fmt.tprintf("%s/.git\n", wt_a))
	pr1_write(fmt.tprintf("%s/.git", mono_wt), fmt.tprintf("gitdir: %s\n", mono_wt_gd))
	pr1_write(fmt.tprintf("%s/commondir", mono_wt_gd), "../..\n")
	pr1_write(fmt.tprintf("%s/gitdir", mono_wt_gd), fmt.tprintf("%s/.git\n", mono_wt))

	old_state := state
	old_cooldown := memory_sync_cooldown
	memory_sync_cooldown = 0
	memory_sync_reset()
	old_data_env := os.get_env("DECKHAND_DATA_DIR", context.temp_allocator)
	old_pi_env := os.get_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	os.set_env("DECKHAND_DATA_DIR", ddir)
	os.set_env("PI_CODING_AGENT_DIR", pi_agent)
	defer {
		memory_sync_cooldown = old_cooldown
		memory_sync_reset()
		if old_data_env != "" do os.set_env("DECKHAND_DATA_DIR", old_data_env)
		else do os.unset_env("DECKHAND_DATA_DIR")
		if old_pi_env != "" do os.set_env("PI_CODING_AGENT_DIR", old_pi_env)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		state = old_state
	}

	state = {}
	state.settings.home_dir = notes
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	// Tab 101 in wt_a (linked worktree of repo_a)
	s_wta := Open_Session{id = 10, project_id = 10, cwd = wt_a}
	s_wta.tabs = make([dynamic]Tab, context.temp_allocator)
	append(&s_wta.tabs, Tab{id = 101})
	append(&state.open_sessions, s_wta)
	// Tab 201 in mono_wt_svca (linked worktree of mono/svc-a)
	s_svca := Open_Session{id = 20, project_id = 20, cwd = mono_wt_svca}
	s_svca.tabs = make([dynamic]Tab, context.temp_allocator)
	append(&s_svca.tabs, Tab{id = 201})
	append(&state.open_sessions, s_svca)

	// Index transcripts in parent repo_a, mono/svc-a, and mono/svc-b.
	pi_repo_a := fmt.tprintf("%s/sessions/a/2026-12-01_a.jsonl", pi_agent)
	pi_svca := fmt.tprintf("%s/sessions/svca/2026-12-01_svca.jsonl", pi_agent)
	pi_svcb := fmt.tprintf("%s/sessions/svcb/2026-12-01_svcb.jsonl", pi_agent)
	pr1_write(pi_repo_a, fmt.tprintf(
		`{{"type":"session","cwd":%q,"timestamp":"2026-12-01T10:00:00Z"}}` + "\n" +
		`{{"type":"message","timestamp":"2026-12-01T10:00:05Z","message":{{"role":"user","content":[{{"type":"text","text":"ParentRepoA worktree_canary_111"}}]}}}` + "\n",
		repo_a,
	))
	pr1_write(pi_svca, fmt.tprintf(
		`{{"type":"session","cwd":%q,"timestamp":"2026-12-01T10:00:00Z"}}` + "\n" +
		`{{"type":"message","timestamp":"2026-12-01T10:00:05Z","message":{{"role":"user","content":[{{"type":"text","text":"MonoSvcA sibling_canary_222"}}]}}}` + "\n",
		mono_svca,
	))
	pr1_write(pi_svcb, fmt.tprintf(
		`{{"type":"session","cwd":%q,"timestamp":"2026-12-01T10:00:00Z"}}` + "\n" +
		`{{"type":"message","timestamp":"2026-12-01T10:00:05Z","message":{{"role":"user","content":[{{"type":"text","text":"MonoSvcB forbidden_sibling_canary_333"}}]}}}` + "\n",
		mono_svcb,
	))

	testing.expect(t, run_command(Memory_Rebuild{full = true}, Caller{kind = .UI}).ok)

	panel_wta := Caller{kind = .Panel, tab_id = 101}
	panel_svca := Caller{kind = .Panel, tab_id = 201}

	// A registered worktree supplies the label for its canonical root until the main repo is registered.
	state.settings.atlas_learns = true
	state.projects = make([dynamic]Project, context.temp_allocator)
	append(&state.projects, Project{id = 10, cwd = wt_a, name = "Custom-Name"})
	pr1_write(fmt.tprintf("%s/MEMORY.md", memory_store_dir()), "- [project:custom-name] worktree-only\n- [project:main-name] main-only\n")
	loaded := run_command(Memory_Loaded{}, panel_wta)
	testing.expect(t, loaded.ok && strings.contains(loaded.data, "worktree-only") && !strings.contains(loaded.data, "main-only"))
	append(&state.projects, Project{id = 11, cwd = repo_a, name = "Main-Name"})
	loaded = run_command(Memory_Loaded{}, panel_wta)
	testing.expect(t, loaded.ok && strings.contains(loaded.data, "main-only") && !strings.contains(loaded.data, "worktree-only"))

	// Linked worktree tab sees, opens, lists, and reads parent repo_a's transcript!
	r_s1 := run_command(Memory_Search{query = "worktree_canary_111"}, panel_wta)
	testing.expect(t, r_s1.ok && strings.contains(r_s1.data, "worktree_canary_111"), "worktree tab must search parent repo transcripts")
	chunk_a := ""
	if o, ok := pr1_parse_obj(t, r_s1.data); ok {
		hits := o["hits"].(json.Array)
		if len(hits) > 0 do chunk_a = string(hits[0].(json.Object)["id"].(json.String))
	}
	r_o1 := run_command(Memory_Open{id = chunk_a}, panel_wta)
	testing.expect(t, r_o1.ok && strings.contains(r_o1.data, "worktree_canary_111"), "worktree tab must memory_open parent repo transcript")

	r_ls1 := run_command(Memory_Sessions{}, panel_wta)
	testing.expect(t, r_ls1.ok && strings.contains(r_ls1.data, memory_session_id(pi_repo_a)), "worktree tab must list parent repo session")
	testing.expect(t, !strings.contains(r_ls1.data, memory_session_id(pi_svca)), "worktree tab must NOT list unrelated repo session")

	r_rs1 := run_command(Memory_Read_Session{session_id = memory_session_id(pi_repo_a)}, panel_wta)
	testing.expect(t, r_rs1.ok && strings.contains(r_rs1.data, "worktree_canary_111"), "worktree tab must memory_read_session parent repo transcript")

	// Monorepo sibling isolation: mono-wt/svc-a sees mono/svc-a, NEVER mono/svc-b!
	r_svca_ok := run_command(Memory_Search{query = "sibling_canary_222"}, panel_svca)
	testing.expect(t, r_svca_ok.ok && strings.contains(r_svca_ok.data, "sibling_canary_222"), "mono-wt/svc-a must search mono/svc-a")
	r_svcb_deny := run_command(Memory_Search{query = "forbidden_sibling_canary_333"}, panel_svca)
	testing.expect(t, r_svcb_deny.ok && !strings.contains(r_svcb_deny.data, "forbidden_sibling_canary_333"), "mono-wt/svc-a must NOT search mono/svc-b")

	r_svca_ls := run_command(Memory_Sessions{}, panel_svca)
	testing.expect(t, r_svca_ls.ok && strings.contains(r_svca_ls.data, memory_session_id(pi_svca)))
	testing.expect(t, !strings.contains(r_svca_ls.data, memory_session_id(pi_svcb)), "mono-wt/svc-a must NOT list mono/svc-b")

	r_svcb_read := run_command(Memory_Read_Session{session_id = memory_session_id(pi_svcb)}, panel_svca)
	testing.expect(t, !r_svcb_read.ok && r_svcb_read.error == "not found or out of scope", "mono-wt/svc-a must NOT read mono/svc-b")
}

@(private = "file")
pr1_events_log: [dynamic]Event

@(test)
memory_pr1_sessions_read_session_security_zst_and_async :: proc(t: ^testing.T) {
	root := pr1_test_dir("read")
	defer os.remove_all(root)

	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	claude_a := fmt.tprintf("%s/claude-a", root)
	pi_agent := fmt.tprintf("%s/pi-agent", root)
	codex_home := fmt.tprintf("%s/codex-home", root)
	proj1 := fmt.tprintf("%s/proj1", root)
	proj2 := fmt.tprintf("%s/proj2", root)
	for d in ([]string{ddir, notes, claude_a, pi_agent, codex_home, proj1, proj2}) do os.make_directory_all(d)

	old_state := state
	old_cooldown := memory_sync_cooldown
	memory_sync_cooldown = 0
	memory_sync_reset()
	old_data_env := os.get_env("DECKHAND_DATA_DIR", context.temp_allocator)
	old_claude_env := os.get_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	old_pi_env := os.get_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	old_codex_env := os.get_env("CODEX_HOME", context.temp_allocator)
	os.set_env("DECKHAND_DATA_DIR", ddir)
	os.set_env("CLAUDE_CONFIG_DIR", claude_a)
	os.set_env("PI_CODING_AGENT_DIR", pi_agent)
	os.set_env("CODEX_HOME", codex_home)
	defer {
		memory_sync_cooldown = old_cooldown
		memory_sync_reset()
		if old_data_env != "" do os.set_env("DECKHAND_DATA_DIR", old_data_env)
		else do os.unset_env("DECKHAND_DATA_DIR")
		if old_claude_env != "" do os.set_env("CLAUDE_CONFIG_DIR", old_claude_env)
		else do os.unset_env("CLAUDE_CONFIG_DIR")
		if old_pi_env != "" do os.set_env("PI_CODING_AGENT_DIR", old_pi_env)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		if old_codex_env != "" do os.set_env("CODEX_HOME", old_codex_env)
		else do os.unset_env("CODEX_HOME")
		state = old_state
	}

	state = {}
	state.settings.home_dir = notes
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	s1 := Open_Session{id = 1, project_id = 1, cwd = proj1}
	s1.tabs = make([dynamic]Tab, context.temp_allocator)
	append(&s1.tabs, Tab{id = 11})
	append(&state.open_sessions, s1)
	s2 := Open_Session{id = 2, project_id = 2, cwd = proj2}
	s2.tabs = make([dynamic]Tab, context.temp_allocator)
	append(&s2.tabs, Tab{id = 22})
	append(&state.open_sessions, s2)
	shome := Open_Session{id = 3, project_id = 3, cwd = notes, home = true}
	shome.tabs = make([dynamic]Tab, context.temp_allocator)
	append(&shome.tabs, Tab{id = 33})
	append(&state.open_sessions, shome)

	// 1. Claude transcript in proj1 with 60 prose turns + a tool call containing a secret token + error streak.
	cl_path := fmt.tprintf("%s/projects/proj1/long60.jsonl", claude_a)
	{
		sb := strings.builder_make(context.temp_allocator)
		for i in 1 ..= 60 {
			if i == 1 {
				fmt.sbprintf(&sb, `{{"type":"user","cwd":%q,"timestamp":"2026-12-01T10:00:00Z","message":{{"role":"user","content":"Turn 1 alpha_start"}}}}` + "\n", proj1)
				fmt.sbprintf(&sb, `{{"type":"assistant","cwd":%q,"timestamp":"2026-12-01T10:00:01Z","message":{{"role":"assistant","model":"claude-sonnet-4-6","content":[{{"type":"tool_use","id":"call1","name":"bash","input":{{"command":"curl -H ghp_0123456789abcdef0123456789abcdef0123 https://api.example"}}}}]}}}}` + "\n", proj1)
				fmt.sbprintf(&sb, `{{"type":"user","cwd":%q,"timestamp":"2026-12-01T10:00:02Z","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"call1","content":"Error: failed with alice@example.com","is_error":true}}]}}}}` + "\n", proj1)
				fmt.sbprintf(&sb, `{{"type":"user","cwd":%q,"timestamp":"2026-12-01T10:00:03Z","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"call2","content":"Error: failed twice","is_error":true}}]}}}}` + "\n", proj1)
			} else {
				role := i % 2 == 1 ? "user" : "assistant"
				if role == "user" {
					fmt.sbprintf(&sb, `{{"type":"user","cwd":%q,"timestamp":"2026-12-01T10:%02d:00Z","message":{{"role":"user","content":"Turn %d user payload marker_%d"}}}}` + "\n", proj1, i % 60, i, i)
				} else {
					fmt.sbprintf(&sb, `{{"type":"assistant","cwd":%q,"timestamp":"2026-12-01T10:%02d:00Z","message":{{"role":"assistant","model":"claude-sonnet-4-6","content":[{{"type":"text","text":"Turn %d assistant reply marker_%d"}}]}}}` + "\n", proj1, i % 60, i, i)
				}
			}
		}
		pr1_write(cl_path, strings.to_string(sb))
	}

	// 2. Large-turn pi session in proj1 to test 32 KiB output truncation at turn boundary.
	pi_big := fmt.tprintf("%s/sessions/proj1/bigturns.jsonl", pi_agent)
	{
		sb := strings.builder_make(context.temp_allocator)
		fmt.sbprintf(&sb, `{{"type":"session","cwd":%q,"timestamp":"2026-12-02T09:00:00Z"}}` + "\n", proj1)
		pad8k := strings.repeat("A", 8192, context.temp_allocator)
		for i in 1 ..= 8 {
			role := i % 2 == 1 ? "user" : "assistant"
			fmt.sbprintf(&sb, `{{"type":"message","timestamp":"2026-12-02T09:0%d:00Z","message":{{"role":%q,"content":[{{"type":"text","text":"BigTurn%d %s"}}]}}}}` + "\n", i, role, i, pad8k)
		}
		pr1_write(pi_big, strings.to_string(sb))
	}

	// 3. Codex compressed .jsonl.zst rollout in proj1.
	codex_day := fmt.tprintf("%s/sessions/2026/12/02", codex_home)
	os.make_directory_all(codex_day)
	codex_jsonl := fmt.tprintf(
		`{{"timestamp":"2026-12-02T08:00:00Z","type":"session_meta","payload":{{"id":"cx-zst-1","cwd":%q,"model":"gpt-5.4","source":"cli"}}}}` + "\n" +
		`{{"timestamp":"2026-12-02T08:00:05Z","type":"response_item","payload":{{"type":"message","role":"user","content":[{{"type":"input_text","text":"Codex zst turn 1 canary_zst_11"}}]}}}` + "\n" +
		`{{"timestamp":"2026-12-02T08:00:06Z","type":"event_msg","payload":{{"type":"user_message","message":"Codex zst turn 1 canary_zst_11"}}}}` + "\n" +
		`{{"timestamp":"2026-12-02T08:00:10Z","type":"response_item","payload":{{"type":"function_call","call_id":"fc1","name":"shell","arguments":"{{\"cmd\":\"echo hi\"}}"}}}}` + "\n" +
		`{{"timestamp":"2026-12-02T08:00:11Z","type":"response_item","payload":{{"type":"function_call_output","call_id":"fc1","output":"hi ok"}}}}` + "\n" +
		`{{"timestamp":"2026-12-02T08:00:15Z","type":"response_item","payload":{{"type":"message","role":"assistant","content":[{{"type":"output_text","text":"Codex zst turn 2 canary_zst_22"}}]}}}` + "\n",
		proj1,
	)
	codex_zst_path := fmt.tprintf("%s/rollout-2026-12-02T08-00-00-cx-zst-1.jsonl.zst", codex_day)
	_ = os.write_entire_file(codex_zst_path, test_zstd_wrap_raw(transmute([]u8)codex_jsonl, context.temp_allocator))

	ui := Caller{kind = .UI}
	ctl := Caller{kind = .Control}
	scr := Caller{kind = .Script}
	hub_ui := Caller{kind = .UI, hub = true}
	web_ui := Caller{kind = .UI, web = true}
	panel1 := Caller{kind = .Panel, tab_id = 11}
	panel2 := Caller{kind = .Panel, tab_id = 22}
	home_panel := Caller{kind = .Panel, tab_id = 33}
	mod_all := Caller{kind = .Mod, mod_id = "testmod", mod_caps = MOD_CAPS_ALL}

	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)

	sid_cl := memory_session_id(cl_path)
	sid_big := memory_session_id(pi_big)
	sid_zst := memory_session_id(codex_zst_path)

	// Hook event sink to verify NO Command_Event is emitted for memory_sessions / memory_read_session,
	// and to capture Finished_Event{private = true} on async runs.
	heap := runtime.heap_allocator()
	pr1_events_log = make([dynamic]Event, heap)
	old_sink := window.test_event
	window.test_event = proc(ev: Event) {
		switch e in ev {
		case Command_Event:
			append(&pr1_events_log, Command_Event{request_id = e.request_id})
		case Finished_Event:
			append(&pr1_events_log, Finished_Event{
				request_id = e.request_id,
				result     = result_clone(e.result, runtime.heap_allocator()),
				private    = e.private,
			})
		case Job_Event, Tab_Status_Event, Turn_Finished_Event, Tab_Exited_Event, Session_Opened_Event, Session_Closed_Event, Session_Focused_Event, Prompt_Submitted_Event, Mod_Action_Event, Core_Tick_Event, Mod_Exec_Done_Event, Service_Changed_Event:
		}
	}
	defer {
		window.test_event = old_sink
		for ev in pr1_events_log {
			if f, is := ev.(Finished_Event); is do result_free(f.result)
		}
		delete(pr1_events_log)
		pr1_events_log = {}
	}

	// A. .Mod denied both memory_sessions and memory_read_session even with MOD_CAPS_ALL.
	testing.expect(t, !caller_may(mod_all, Memory_Sessions{}), ".Mod must be denied memory_sessions")
	testing.expect(t, !caller_may(mod_all, Memory_Read_Session{session_id = sid_cl}), ".Mod must be denied memory_read_session")
	testing.expect(t, caller_may(ctl, Memory_Sessions{all_accounts = true}), "Atlas Control may use memory_sessions all_accounts")
	for bad in ([]Caller{scr, hub_ui, web_ui, Caller{kind = .Control, hub = true}, panel1}) {
		testing.expectf(t, !caller_may(bad, Memory_Sessions{all_accounts = true}), "%v must be denied memory_sessions all_accounts", bad.kind)
	}
	testing.expect(t, !caller_may(panel1, Memory_Sessions{project_id = 2}), "project tab must not list another project_id")

	// B. memory_sessions filtering, fencing, no raw path, no Command_Event.
	r_sess_all := run_command(Memory_Sessions{limit = 10}, ui)
	testing.expect(t, r_sess_all.ok, r_sess_all.error)
	testing.expect(t, strings.contains(r_sess_all.data, sid_cl) && strings.contains(r_sess_all.data, sid_big) && strings.contains(r_sess_all.data, sid_zst), "memory_sessions must return all 3 indexed sessions")
	testing.expect(t, strings.contains(r_sess_all.data, MEMORY_FENCE_START), "memory_sessions titles must be data-fenced")
	testing.expect(t, !strings.contains(r_sess_all.data, cl_path) && !strings.contains(r_sess_all.data, codex_zst_path), "memory_sessions must NEVER expose raw filesystem paths")

	r_sess_err := run_command(Memory_Sessions{min_errors = 2, model = "sonnet"}, ui)
	testing.expect(t, r_sess_err.ok && strings.contains(r_sess_err.data, sid_cl) && !strings.contains(r_sess_err.data, sid_big), "min_errors + model filter must isolate cl_path")

	r_sess_p2 := run_command(Memory_Sessions{}, panel2)
	testing.expect(t, r_sess_p2.ok && !strings.contains(r_sess_p2.data, sid_cl), "proj2 tab must not see proj1 sessions")

	// C. Fast-path read (chunks_complete == 1 && stamp_matches && !include_tools) + expect_hash / stale_ref.
	r_fast := run_command(Memory_Read_Session{session_id = sid_cl, from_turn = 1, to_turn = 4}, panel1)
	testing.expect(t, r_fast.ok, r_fast.error)
	testing.expect(t, strings.contains(r_fast.data, "Turn 1 alpha_start") && strings.contains(r_fast.data, "Turn 4 assistant reply marker_4"), "fast path must return turns 1..4")
	testing.expect(t, !strings.contains(r_fast.data, "[tool_call:"), "include_tools=false must omit tool calls")

	h_turn1 := memory_turn_hash6("User: Turn 1 alpha_start")
	r_hash_ok := run_command(Memory_Read_Session{session_id = sid_cl, from_turn = 1, to_turn = 2, expect_hash = h_turn1}, ui)
	testing.expect(t, r_hash_ok.ok && !strings.contains(r_hash_ok.data, `"stale_ref":true`), "matching expect_hash must not set stale_ref")
	r_hash_stale := run_command(Memory_Read_Session{session_id = sid_cl, from_turn = 1, to_turn = 2, expect_hash = "000000"}, ui)
	testing.expect(t, r_hash_stale.ok && strings.contains(r_hash_stale.data, `"stale_ref":true`), "mismatched expect_hash must set stale_ref: true")

	// D. Strict include_tools privilege gate + redaction.
	for denied in ([]Caller{scr, hub_ui, web_ui, panel2, Caller{kind = .Control, hub = true}}) {
		r_den := run_command(Memory_Read_Session{session_id = sid_cl, from_turn = 1, to_turn = 3, include_tools = true}, denied)
		testing.expectf(t, !r_den.ok, "caller %v must be refused include_tools", denied.kind)
	}
	// Allowed for local UI, Atlas (ctl & home_panel), AND owning local project tab (panel1), with secrets & emails redacted!
	for allowed in ([]Caller{ui, panel1, ctl, home_panel}) {
		r_tools := run_command(Memory_Read_Session{session_id = sid_cl, from_turn = 1, to_turn = 3, include_tools = true}, allowed)
		testing.expect(t, r_tools.ok, r_tools.error)
		testing.expect(t, strings.contains(r_tools.data, "[tool_call: bash]") && strings.contains(r_tools.data, "[tool_result: error]"), "include_tools must include tool call and result")
		testing.expect(t, !strings.contains(r_tools.data, "ghp_0123456789abcdef0123456789abcdef0123"), "tool args secret must be redacted")
		testing.expect(t, !strings.contains(r_tools.data, "alice@example.com"), "tool result email must be redacted")
	}

	// E. Turn checkpoint cache paging: force disk streaming with include_tools=true across turns 1..25, 26..50, 51..60.
	memory_turn_cache_reset()
	r_p1 := run_command(Memory_Read_Session{session_id = sid_cl, from_turn = 1, to_turn = 25, include_tools = true}, ui)
	r_p2 := run_command(Memory_Read_Session{session_id = sid_cl, from_turn = 26, to_turn = 50, include_tools = true}, ui)
	r_p3 := run_command(Memory_Read_Session{session_id = sid_cl, from_turn = 51, to_turn = 60, include_tools = true}, ui)
	testing.expect(t, r_p1.ok && strings.contains(r_p1.data, "marker_25") && !strings.contains(r_p1.data, "marker_26"))
	testing.expect(t, r_p2.ok && strings.contains(r_p2.data, "marker_26") && strings.contains(r_p2.data, "marker_50") && !strings.contains(r_p2.data, "marker_25"))
	testing.expect(t, r_p3.ok && strings.contains(r_p3.data, "marker_51") && strings.contains(r_p3.data, "marker_60"))

	// F. 32 KiB output truncation at turn boundary with truncated: true, next_turn: N.
	r_trunc := run_command(Memory_Read_Session{session_id = sid_big, from_turn = 1, to_turn = 8}, ui)
	testing.expect(t, r_trunc.ok, r_trunc.error)
	if o, ok := pr1_parse_obj(t, r_trunc.data); ok {
		testing.expect_value(t, o["truncated"].(json.Boolean), true)
		nt := int(o["next_turn"].(json.Integer))
		ret_to := int(o["returned_to"].(json.Integer))
		testing.expect(t, ret_to >= 1 && ret_to < 8 && nt == ret_to + 1, "32 KiB cap must truncate at a turn boundary with next_turn = returned_to + 1")
		// Reading from next_turn makes clean forward progress.
		r_next := run_command(Memory_Read_Session{session_id = sid_big, from_turn = nt, to_turn = 8}, ui)
		testing.expect(t, r_next.ok && strings.contains(r_next.data, fmt.tprintf("BigTurn%d", nt)))
	}

	// G. Codex .jsonl.zst streaming read (including dedup + tools).
	r_zst := run_command(Memory_Read_Session{session_id = sid_zst, from_turn = 1, to_turn = 5, include_tools = true}, ui)
	testing.expect(t, r_zst.ok, r_zst.error)
	testing.expect(t, strings.contains(r_zst.data, "canary_zst_11") && strings.contains(r_zst.data, "canary_zst_22"), "Codex .jsonl.zst read must return deduplicated prose turns")
	testing.expect(t, strings.contains(r_zst.data, "[tool_call: shell]") && strings.contains(r_zst.data, "[tool_result: ok]"), "Codex .jsonl.zst include_tools must include shell call and output")

	// H. Async request_id != 0 lifecycle: pending = true -> worker completes -> memory_sync_tick() -> private Finished_Event.
	r_async := run_command(Memory_Read_Session{session_id = sid_zst, from_turn = 1, to_turn = 5, include_tools = true}, ui, request_id = 901)
	testing.expect(t, r_async.ok && r_async.pending, "async disk fallback must return pending = true")
	memory_read_session_wait()
	memory_sync_tick()
	got_901 := false
	got_cmd_ev := false
	for ev in pr1_events_log {
		if _, is_cmd := ev.(Command_Event); is_cmd do got_cmd_ev = true
		if f, is_fin := ev.(Finished_Event); is_fin && f.request_id == 901 {
			got_901 = true
			testing.expect(t, f.private, "memory_read_session Finished_Event must have private = true")
			testing.expect(t, f.result.ok && strings.contains(f.result.data, "canary_zst_22"), "async Finished_Event must carry session turns")
		}
	}
	testing.expect(t, got_901, "missing private Finished_Event for async memory_read_session")
	testing.expect(t, !got_cmd_ev, "memory_sessions and memory_read_session must NEVER emit Command_Event")

	// H2. Deterministic per-caller concurrency cap (max 1 in-flight read) & Request_Cancel handling.
	{
		dummy := new(Memory_Read_Job, heap)
		dummy.request_id = 902
		dummy.caller_key = memory_read_caller_key(ui)
		dummy.fd = -1
		sync.lock(&memory_read_state.mu)
		append(&memory_read_state.active, dummy)
		sync.unlock(&memory_read_state.mu)

		r_cap := run_command(Memory_Read_Session{session_id = sid_zst, from_turn = 1, to_turn = 2, include_tools = true}, ui, request_id = 903)
		testing.expect(t, !r_cap.ok && strings.contains(r_cap.error, "already in flight"), "second concurrent read for same caller must be rejected")

		cancelled_ok := memory_read_session_cancel(902, "cancelled by test")
		testing.expect(t, cancelled_ok, "memory_read_session_cancel must find and cancel active request 902")
		testing.expect(t, sync.atomic_load(&dummy.cancelled), "cancel must set job.cancelled atomic flag")

		sync.lock(&memory_read_state.mu)
		for j, idx in memory_read_state.active {
			if j == dummy {
				ordered_remove(&memory_read_state.active, idx)
				break
			}
		}
		sync.unlock(&memory_read_state.mu)
		memory_read_job_free(dummy)

		got_902_cancel := false
		for ev in pr1_events_log {
			if f, is_fin := ev.(Finished_Event); is_fin && f.request_id == 902 {
				got_902_cancel = f.private && strings.contains(f.result.data, `"code":"cancelled"`)
			}
		}
		testing.expect(t, got_902_cancel, "cancelled memory_read_session must emit private cancelled Finished_Event")
	}

	// I. Hash collision (>1 matching row in sources) and chmod 0000 fail closed with uniform error.
	{
		rw_db, rw_err := memory_open_db(memory_db_path())
		testing.expect_value(t, rw_err, "")
		if rw_db != nil {
			defer sq.close(rw_db)
			ins, ierr := sq.prepare_any(rw_db, `
				INSERT INTO sources(path, kind, harness, account_id, account_label, project_path, canonical_project, session_id, title, turn_count, chunks_complete, skipped_oversized_lines, episode_summary, mtime_ns, size, inode, updated_at)
				VALUES ('/tmp/fake-collision.jsonl', 'transcript', 'pi', '', '', ?1, ?2, ?3, 'Dup', 1, 0, 0, '', 1, 1, 1, 1)
			`)
			testing.expect_value(t, ierr, "")
			if ins != nil {
				sq.bind_text(ins, 1, proj1)
				sq.bind_text(ins, 2, proj1)
				sq.bind_text(ins, 3, sid_big)
				testing.expect_value(t, sq.step(ins), sq.DONE)
				sq.finalize(ins)
			}
		}
	}
	r_col := run_command(Memory_Read_Session{session_id = sid_big}, ui)
	testing.expect(t, !r_col.ok && r_col.error == "not found or out of scope", "session_id collision must fail closed uniformly")

	// chmod 0000 on cl_path -> uniform fail closed.
	_ = posix.chmod(strings.clone_to_cstring(cl_path, context.temp_allocator), {})
	defer _ = posix.chmod(strings.clone_to_cstring(cl_path, context.temp_allocator), {.IRUSR, .IWUSR})
	r_chmod := run_command(Memory_Read_Session{session_id = sid_cl}, ui)
	testing.expect(t, !r_chmod.ok && r_chmod.error == "not found or out of scope", "chmod 0000 transcript must fail closed uniformly")
}

@(test)
memory_pr1_loaded_recent_sessions_and_no_migration :: proc(t: ^testing.T) {
	root := pr1_test_dir("loaded")
	defer os.remove_all(root)

	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	claude_a := fmt.tprintf("%s/claude-a", root)
	pi_agent := fmt.tprintf("%s/pi-agent", root)
	proj := fmt.tprintf("%s/repo", root)
	other_proj := fmt.tprintf("%s/other", root)
	for d in ([]string{ddir, notes, claude_a, pi_agent, proj, other_proj}) do os.make_directory_all(d)

	old_state := state
	old_cooldown := memory_sync_cooldown
	memory_sync_cooldown = 0
	memory_sync_reset()
	old_data_env := os.get_env("DECKHAND_DATA_DIR", context.temp_allocator)
	old_claude_env := os.get_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	old_pi_env := os.get_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	os.set_env("DECKHAND_DATA_DIR", ddir)
	os.set_env("CLAUDE_CONFIG_DIR", claude_a)
	os.set_env("PI_CODING_AGENT_DIR", pi_agent)
	defer {
		memory_sync_cooldown = old_cooldown
		memory_sync_reset()
		if old_data_env != "" do os.set_env("DECKHAND_DATA_DIR", old_data_env)
		else do os.unset_env("DECKHAND_DATA_DIR")
		if old_claude_env != "" do os.set_env("CLAUDE_CONFIG_DIR", old_claude_env)
		else do os.unset_env("CLAUDE_CONFIG_DIR")
		if old_pi_env != "" do os.set_env("PI_CODING_AGENT_DIR", old_pi_env)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		state = old_state
	}

	state = {}
	state.settings.home_dir = notes
	state.settings.atlas_learns = true
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	s1 := Open_Session{id = 1, project_id = 1, cwd = proj}
	s1.tabs = make([dynamic]Tab, context.temp_allocator)
	append(&s1.tabs, Tab{id = 11})
	append(&state.open_sessions, s1)
	state.claude_history = make([dynamic]Agent_Record, context.temp_allocator)
	append(&state.claude_history, Agent_Record{
		id      = "cl-hist-uuid-1",
		harness = .Claude,
		project = proj,
		cwd     = proj,
		title   = "Claude History Session",
		used    = 1796000000,
	})

	panel1 := Caller{kind = .Panel, tab_id = 11}
	ui := Caller{kind = .UI}
	db_path := memory_db_path()

	// 1. When memory-index.db does NOT exist, memory_loaded & memory_loaded_has_context MUST NOT create it!
	testing.expect(t, memory_loaded_has_context(panel1), "claude_history alone satisfies memory_loaded_has_context")
	r_missing := run_command(Memory_Loaded{}, panel1)
	testing.expect(t, r_missing.ok && strings.contains(r_missing.data, "cl-hist-uuid-1"))
	testing.expect(t, !os.exists(db_path), "memory_loaded must NEVER create memory-index.db when missing")

	// 2. When memory-index.db exists at schema v6, memory_loaded MUST NOT migrate it to v7!
	{
		raw_db, err := sq.open_readwrite(db_path)
		testing.expect_value(t, err, "")
		testing.expect_value(t, sq.exec(raw_db, `
			CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
			INSERT INTO meta(key, value) VALUES ('schema_version', '6');
			CREATE TABLE sources (path TEXT PRIMARY KEY);
		`), "")
		sq.close(raw_db)
	}
	r_v6 := run_command(Memory_Loaded{}, panel1)
	testing.expect(t, r_v6.ok && strings.contains(r_v6.data, "cl-hist-uuid-1"))
	{
		ro, ro_err := sq.open_readonly_wal(db_path)
		testing.expect_value(t, ro_err, "")
		if ro != nil {
			defer sq.close(ro)
			if st, perr := sq.prepare(ro, "SELECT value FROM meta WHERE key = 'schema_version'"); perr == "" && st != nil {
				testing.expect(t, sq.step(st) == sq.ROW && sq.column_text(st, 0) == "6", "memory_loaded must NEVER migrate a v6 DB")
				sq.finalize(st)
			}
		}
	}

	// 3. Index a Claude transcript matching cl-hist-uuid-1, a closed pi session in proj, and a closed pi session in other_proj.
	cl_path := fmt.tprintf("%s/projects/repo/cl-hist-uuid-1.jsonl", claude_a)
	pi_closed := fmt.tprintf("%s/sessions/repo/2026-12-02_closedpi.jsonl", pi_agent)
	pi_other := fmt.tprintf("%s/sessions/other/2026-12-02_otherpi.jsonl", pi_agent)
	pr1_write(cl_path, fmt.tprintf(
		`{{"type":"user","cwd":%q,"timestamp":"2026-12-02T10:00:00Z","message":{{"role":"user","content":"Claude History Session"}}}}` + "\n",
		proj,
	))
	pr1_write(pi_closed, fmt.tprintf(
		`{{"type":"session","cwd":%q,"timestamp":"2026-12-02T11:00:00Z"}}` + "\n" +
		`{{"type":"message","timestamp":"2026-12-02T11:00:05Z","message":{{"role":"user","content":[{{"type":"text","text":"Closed Pi Session Title"}}]}}}` + "\n",
		proj,
	))
	pr1_write(pi_other, fmt.tprintf(
		`{{"type":"session","cwd":%q,"timestamp":"2026-12-02T11:05:00Z"}}` + "\n" +
		`{{"type":"message","timestamp":"2026-12-02T11:05:05Z","message":{{"role":"user","content":[{{"type":"text","text":"Other Project Pi Secret"}}]}}}` + "\n",
		other_proj,
	))

	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)

	// Manually plant an episode_summary in sources to verify memory_loaded NEVER injects it!
	{
		rw_db, _ := memory_open_db(db_path)
		if rw_db != nil {
			defer sq.close(rw_db)
			_ = sq.exec(rw_db, "UPDATE sources SET episode_summary = 'DO_NOT_INJECT_EPISODE_SUMMARY_999'")
		}
	}

	r_v7 := run_command(Memory_Loaded{}, panel1)
	testing.expect(t, r_v7.ok, r_v7.error)
	sid_cl := memory_session_id(cl_path)
	sid_pi := memory_session_id(pi_closed)
	sid_other := memory_session_id(pi_other)

	// Verify recent_sessions[].id preserved + grow-only session_id added + closed pi included + other_proj excluded.
	testing.expect(t, strings.contains(r_v7.data, `"id":"cl-hist-uuid-1"`), "recent_sessions[].id must remain unchanged")
	testing.expect(t, strings.contains(r_v7.data, fmt.tprintf(`"session_id":%q`, sid_cl)), "claude_history entry must be enriched with session_id")
	testing.expect(t, strings.contains(r_v7.data, "Closed Pi Session Title") && strings.contains(r_v7.data, sid_pi), "closed pi session in scope must appear in Recent Sessions")
	testing.expect(t, !strings.contains(r_v7.data, "Other Project Pi Secret") && !strings.contains(r_v7.data, sid_other), "closed pi session from other project must stay isolated")
	testing.expect(t, !strings.contains(r_v7.data, "DO_NOT_INJECT_EPISODE_SUMMARY_999"), "memory_loaded must NEVER inject episode_summary")

	// A closed pi session exists only in SQLite. A direct link exposes it and unlinking
	// removes it again without requiring a reindex or migrating the DB.
	state.projects = make([dynamic]Project, context.temp_allocator)
	append(&state.projects, Project{id = 1, cwd = proj}, Project{id = 2, cwd = other_proj})
	defer delete(state.settings.memory_project_links)
	for linked in ([]bool{true, false}) {
		testing.expect(t, run_command(Set_Project_Memory_Link{1, 2, linked}, ui).ok)
		r := run_command(Memory_Loaded{}, panel1)
		testing.expect(t, r.ok && strings.contains(r.data, sid_pi) && strings.contains(r.data, sid_other) == linked)
	}

	// Verify rendered ## Recent Sessions context contains sess_... handles.
	if o, ok := pr1_parse_obj(t, r_v7.data); ok {
		ctx_s := string(o["context"].(json.String))
		testing.expect(t, strings.contains(ctx_s, "## Recent Sessions"), "context must render ## Recent Sessions")
		testing.expect(t, strings.contains(ctx_s, sid_cl) && strings.contains(ctx_s, sid_pi), fmt.tprintf("## Recent Sessions must include sess_... handles: %s", ctx_s))
	}
}

@(test)
memory_pr1_review_p0_async_worker_error_free_and_p1_forged_gitdir_scope :: proc(t: ^testing.T) {
	root := pr1_test_dir("rev1")
	defer os.remove_all(root)

	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	claude_a := fmt.tprintf("%s/claude-a", root)
	pi_agent := fmt.tprintf("%s/pi-agent", root)
	proj_a := fmt.tprintf("%s/proj-a", root)
	proj_b := fmt.tprintf("%s/proj-b", root)
	proj_b_git := fmt.tprintf("%s/.git", proj_b)
	fake_gd := fmt.tprintf("%s/.fake", proj_a)
	for d in ([]string{ddir, notes, claude_a, pi_agent, proj_a, proj_b_git, fake_gd}) do os.make_directory_all(d)

	// P1 spoof attempt: /w/proj-a/.git -> gitdir: /w/proj-a/.fake, and .fake/commondir -> /w/proj-b/.git
	// (even with a forged .fake/gitdir pointing back to /w/proj-a/.git).
	pr1_write(fmt.tprintf("%s/.git", proj_a), fmt.tprintf("gitdir: %s\n", fake_gd))
	pr1_write(fmt.tprintf("%s/commondir", fake_gd), fmt.tprintf("%s\n", proj_b_git))
	pr1_write(fmt.tprintf("%s/gitdir", fake_gd), fmt.tprintf("%s/.git\n", proj_a))

	// Also test forged link pointing to a real worktree entry belonging to ANOTHER checkout of proj_b.
	real_wt_b := fmt.tprintf("%s/proj-b-real-wt", root)
	real_wt_b_gd := fmt.tprintf("%s/worktrees/real-wt", proj_b_git)
	proj_c := fmt.tprintf("%s/proj-c", root)
	for d in ([]string{real_wt_b, real_wt_b_gd, proj_c}) do os.make_directory_all(d)
	pr1_write(fmt.tprintf("%s/.git", real_wt_b), fmt.tprintf("gitdir: %s\n", real_wt_b_gd))
	pr1_write(fmt.tprintf("%s/commondir", real_wt_b_gd), "../..\n")
	pr1_write(fmt.tprintf("%s/gitdir", real_wt_b_gd), fmt.tprintf("%s/.git\n", real_wt_b))
	// proj_c tries to hijack real_wt_b_gd even though real_wt_b_gd/gitdir points to real_wt_b/.git!
	pr1_write(fmt.tprintf("%s/.git", proj_c), fmt.tprintf("gitdir: %s\n", real_wt_b_gd))

	scope_canonical_project_cache_reset()
	defer scope_canonical_project_cache_reset()

	canon_a := scope_canonical_project(proj_a)
	canon_b := scope_canonical_project(proj_b)
	canon_real_wt_b := scope_canonical_project(real_wt_b)
	canon_c := scope_canonical_project(proj_c)
	testing.expectf(t, canon_a == proj_a, "P1: forged .git + .fake/commondir must NOT redirect proj_a (%q) to proj_b (%q)", canon_a, canon_b)
	testing.expectf(t, canon_real_wt_b == canon_b, "valid bidirectional worktree must resolve to proj_b (%q vs %q)", canon_real_wt_b, canon_b)
	testing.expectf(t, canon_c == proj_c, "P1: hijacked worktree gitdir with mismatched backlink must NOT redirect proj_c (%q) to proj_b (%q)", canon_c, canon_b)

	old_state := state
	old_cooldown := memory_sync_cooldown
	memory_sync_cooldown = 0
	memory_sync_reset()
	old_data_env := os.get_env("DECKHAND_DATA_DIR", context.temp_allocator)
	old_claude_env := os.get_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	old_pi_env := os.get_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	os.set_env("DECKHAND_DATA_DIR", ddir)
	os.set_env("CLAUDE_CONFIG_DIR", claude_a)
	os.set_env("PI_CODING_AGENT_DIR", pi_agent)
	defer {
		memory_sync_cooldown = old_cooldown
		memory_sync_reset()
		if old_data_env != "" do os.set_env("DECKHAND_DATA_DIR", old_data_env)
		else do os.unset_env("DECKHAND_DATA_DIR")
		if old_claude_env != "" do os.set_env("CLAUDE_CONFIG_DIR", old_claude_env)
		else do os.unset_env("CLAUDE_CONFIG_DIR")
		if old_pi_env != "" do os.set_env("PI_CODING_AGENT_DIR", old_pi_env)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		state = old_state
	}

	state = {}
	state.settings.home_dir = notes
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	s_a := Open_Session{id = 1, project_id = 1, cwd = proj_a}
	s_a.tabs = make([dynamic]Tab, context.temp_allocator)
	append(&s_a.tabs, Tab{id = 101})
	append(&state.open_sessions, s_a)

	// Index a secret transcript belonging to proj_b.
	pi_b := fmt.tprintf("%s/sessions/b/2026-12-02_secret_b.jsonl", pi_agent)
	pr1_write(pi_b, fmt.tprintf(
		`{{"type":"session","cwd":%q,"timestamp":"2026-12-02T10:00:00Z"}}` + "\n" +
		`{{"type":"message","timestamp":"2026-12-02T10:00:05Z","message":{{"role":"user","content":[{{"type":"text","text":"Project B confidential_spoof_canary_987"}}]}}}` + "\n",
		proj_b,
	))
	sid_b := memory_session_id(pi_b)

	// Index a Claude transcript in proj_a that we will unlink before async worker runs (P0).
	cl_unlinked := fmt.tprintf("%s/projects/a/unlinked.jsonl", claude_a)
	pr1_write(cl_unlinked, fmt.tprintf(
		`{{"type":"user","cwd":%q,"timestamp":"2026-12-02T10:00:00Z","message":{{"role":"user","content":"Will be unlinked before async read"}}}}` + "\n",
		proj_a,
	))
	sid_unlinked := memory_session_id(cl_unlinked)

	ui := Caller{kind = .UI}
	panel_a := Caller{kind = .Panel, tab_id = 101}
	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)

	// P1 end-to-end: tab in forged proj_a cannot search, list, or read proj_b's transcript (with or without include_tools).
	r_sb := run_command(Memory_Search{query = "confidential_spoof_canary_987"}, panel_a)
	testing.expect(t, r_sb.ok && !strings.contains(r_sb.data, "confidential_spoof_canary_987"), "P1: forged .git must not search proj_b")
	r_lb := run_command(Memory_Sessions{}, panel_a)
	testing.expect(t, r_lb.ok && !strings.contains(r_lb.data, sid_b), "P1: forged .git must not list proj_b")
	r_rb := run_command(Memory_Read_Session{session_id = sid_b, include_tools = true}, panel_a)
	testing.expect(t, !r_rb.ok && r_rb.error == "not found or out of scope", "P1: forged .git must not read proj_b")

	// P0: Wait for any background sync kicked by Memory_Search/Memory_Sessions above before mutating
	// disk, then unlink the indexed transcript and run async memory_read_session with include_tools=true
	// (so worker opens FD, hits !open_ok, and returns heap-allocated error freed by tick() & cancel()).
	memory_sync_wait()
	_ = os.remove(cl_unlinked)

	heap := runtime.heap_allocator()
	pr1_events_log = make([dynamic]Event, heap)
	old_sink := window.test_event
	window.test_event = proc(ev: Event) {
		if f, is_fin := ev.(Finished_Event); is_fin {
			append(&pr1_events_log, Finished_Event{
				request_id = f.request_id,
				result     = result_clone(f.result, runtime.heap_allocator()),
				private    = f.private,
			})
		}
	}
	defer {
		window.test_event = old_sink
		for ev in pr1_events_log {
			if f, is := ev.(Finished_Event); is do result_free(f.result)
		}
		delete(pr1_events_log)
		pr1_events_log = {}
	}

	// Path 1: worker finishes -> memory_read_session_tick() frees d.err cleanly.
	r_p0_1, _ := memory_read_session_apply(Memory_Read_Session{session_id = sid_unlinked, include_tools = true}, ui, request_id = 9101)
	testing.expect(t, r_p0_1.ok && r_p0_1.pending, "P0: unlinked include_tools read must dispatch async worker")
	memory_read_session_wait()
	memory_read_session_tick()

	got_9101 := false
	for ev in pr1_events_log {
		if f, is_fin := ev.(Finished_Event); is_fin && f.request_id == 9101 {
			got_9101 = f.private && !f.result.ok && f.result.error == "not found or out of scope"
		}
	}
	testing.expect(t, got_9101, "P0: async worker open failure must emit private uniform error without malloc crash")

	// Path 2: worker finishes -> memory_read_session_cancel() frees d.err cleanly before tick().
	r_p0_2, _ := memory_read_session_apply(Memory_Read_Session{session_id = sid_unlinked, include_tools = true}, ui, request_id = 9102)
	testing.expect(t, r_p0_2.ok && r_p0_2.pending, "P0: second async dispatch must succeed")
	memory_read_session_wait()
	testing.expect(t, memory_read_session_cancel(9102, "cancelled after complete"), "P0: cancel must drain completed error cleanly without malloc crash")
}

@(test)
memory_pr1_review_p2_scan_cap_checkpoint_provenance_and_unicode_fts :: proc(t: ^testing.T) {
	// 1. Non-ASCII punctuation in memory_fts_parse must split tokens and reject 1-char final wildcard segment.
	e_emdash, _, _ := memory_fts_parse("foo\u2014a*", false)
	testing.expect_value(t, e_emdash, `"foo" "a"`)
	e_cafe, _, _ := memory_fts_parse("caf\u00e9*", false)
	testing.expect_value(t, e_cafe, `"caf` + "\u00e9" + `"*`)

	root := pr1_test_dir("rev2")
	defer os.remove_all(root)

	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	claude_a := fmt.tprintf("%s/claude-a", root)
	codex_home := fmt.tprintf("%s/codex-home", root)
	proj := fmt.tprintf("%s/proj", root)
	for d in ([]string{ddir, notes, claude_a, codex_home, proj}) do os.make_directory_all(d)

	old_state := state
	old_cooldown := memory_sync_cooldown
	old_scan_cap := memory_read_scan_max_bytes
	old_zst_cap := memory_read_zst_max_out_bytes
	memory_sync_cooldown = 0
	memory_sync_reset()
	memory_turn_cache_reset()
	old_data_env := os.get_env("DECKHAND_DATA_DIR", context.temp_allocator)
	old_claude_env := os.get_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	old_codex_env := os.get_env("CODEX_HOME", context.temp_allocator)
	os.set_env("DECKHAND_DATA_DIR", ddir)
	os.set_env("CLAUDE_CONFIG_DIR", claude_a)
	os.set_env("CODEX_HOME", codex_home)
	defer {
		memory_sync_cooldown = old_cooldown
		memory_read_scan_max_bytes = old_scan_cap
		memory_read_zst_max_out_bytes = old_zst_cap
		memory_sync_reset()
		memory_turn_cache_reset()
		if old_data_env != "" do os.set_env("DECKHAND_DATA_DIR", old_data_env)
		else do os.unset_env("DECKHAND_DATA_DIR")
		if old_claude_env != "" do os.set_env("CLAUDE_CONFIG_DIR", old_claude_env)
		else do os.unset_env("CLAUDE_CONFIG_DIR")
		if old_codex_env != "" do os.set_env("CODEX_HOME", old_codex_env)
		else do os.unset_env("CODEX_HOME")
		state = old_state
	}

	state = {}
	state.settings.home_dir = notes

	// 2. Mixed cli (turns 1..25) + sdk-ts (turns 26..35) Claude session: checkpoint resume at from_turn=26
	//    must preserve Claude_Session_Provenance from turn 1 and NOT reject the session as non-human.
	cl_mixed := fmt.tprintf("%s/projects/proj/mixed-prov.jsonl", claude_a)
	{
		sb := strings.builder_make(context.temp_allocator)
		for i in 1 ..= 35 {
			ep := i <= 25 ? "cli" : "sdk-ts"
			role := i % 2 == 1 ? "user" : "assistant"
			if role == "user" {
				fmt.sbprintf(&sb, `{{"type":"user","cwd":%q,"entrypoint":%q,"timestamp":"2026-12-02T10:%02d:00Z","message":{{"role":"user","content":"MixedTurn %d marker_%d"}}}}` + "\n", proj, ep, i % 60, i, i)
			} else {
				fmt.sbprintf(&sb, `{{"type":"assistant","cwd":%q,"entrypoint":%q,"timestamp":"2026-12-02T10:%02d:00Z","message":{{"role":"assistant","content":[{{"type":"text","text":"MixedTurn %d reply_%d"}}]}}}` + "\n", proj, ep, i % 60, i, i)
			}
		}
		pr1_write(cl_mixed, strings.to_string(sb))
	}

	// 3. Codex .jsonl.zst rollout for testing zst scan_capped without bogus next_turn.
	codex_day := fmt.tprintf("%s/sessions/2026/12/02", codex_home)
	os.make_directory_all(codex_day)
	zst_sb := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&zst_sb, `{{"timestamp":"2026-12-02T08:00:00Z","type":"session_meta","payload":{{"id":"cx-cap-1","cwd":%q,"model":"gpt-5.4","source":"cli"}}}}` + "\n", proj)
	for i in 1 ..= 10 {
		fmt.sbprintf(&zst_sb, `{{"timestamp":"2026-12-02T08:00:%02dZ","type":"response_item","payload":{{"type":"message","role":"user","content":[{{"type":"input_text","text":"ZstCapTurn %d %s"}}]}}}` + "\n", i, i, strings.repeat("z", 120, context.temp_allocator))
	}
	codex_zst := fmt.tprintf("%s/rollout-2026-12-02T08-00-00-cx-cap-1.jsonl.zst", codex_day)
	_ = os.write_entire_file(codex_zst, test_zstd_wrap_raw(transmute([]u8)strings.to_string(zst_sb), context.temp_allocator))

	ui := Caller{kind = .UI}
	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)

	sid_mixed := memory_session_id(cl_mixed)
	sid_zst := memory_session_id(codex_zst)

	// Populate checkpoint at turn 25 via include_tools=true (forces disk streaming), then resume at turn 26!
	r1 := run_command(Memory_Read_Session{session_id = sid_mixed, from_turn = 1, to_turn = 25, include_tools = true}, ui)
	testing.expect(t, r1.ok && strings.contains(r1.data, "MixedTurn 25"), "turns 1..25 must succeed and populate checkpoint 25")
	r2 := run_command(Memory_Read_Session{session_id = sid_mixed, from_turn = 26, to_turn = 35, include_tools = true}, ui)
	testing.expectf(t, r2.ok, "P2: checkpoint resume at turn 26 on mixed cli+sdk-ts session must NOT fail: %s", r2.error)
	testing.expect(t, strings.contains(r2.data, "MixedTurn 26") && strings.contains(r2.data, "MixedTurn 35"), "resumed window must include turns 26..35")

	// 4. Plain .jsonl scan cap: lowering memory_read_scan_max_bytes stops reading early, sets scan_capped=true, and omits bogus next_turn.
	memory_turn_cache_reset()
	memory_read_scan_max_bytes = 600
	r_plain_cap := run_command(Memory_Read_Session{session_id = sid_mixed, from_turn = 1, to_turn = 35, include_tools = true}, ui)
	testing.expectf(t, r_plain_cap.ok, "plain .jsonl scan cap must succeed: %s", r_plain_cap.error)
	testing.expect(t, strings.contains(r_plain_cap.data, `"scan_capped":true`), "plain .jsonl hitting scan cap must emit scan_capped:true")
	testing.expect(t, !strings.contains(r_plain_cap.data, `"next_turn"`), "plain .jsonl hitting scan cap must NOT emit unreachable next_turn")

	// 5. Codex .jsonl.zst scan cap: lowering memory_read_zst_max_out_bytes sets scan_capped=true and omits bogus next_turn.
	memory_read_zst_max_out_bytes = 600
	r_zst_cap := run_command(Memory_Read_Session{session_id = sid_zst, from_turn = 1, to_turn = 10, include_tools = true}, ui)
	testing.expectf(t, r_zst_cap.ok, "zst scan cap must succeed: %s", r_zst_cap.error)
	testing.expect(t, strings.contains(r_zst_cap.data, `"scan_capped":true`), "zst hitting scan cap must emit scan_capped:true")
	testing.expect(t, !strings.contains(r_zst_cap.data, `"next_turn"`), "zst hitting scan cap must NOT emit unreachable next_turn")
}

@(test)
memory_pr4_deterministic_episode_summary_across_harnesses :: proc(t: ^testing.T) {
	// 1. Unit tests for memory_build_episode_summary formatting, UTF-8 cap, secret redaction, singular/plural errors.
	s_both := memory_build_episode_summary(
		"Fix SQLite WAL lock contention",
		"",
		[]string{"memory_index.odin", "sqlite.odin"},
		2,
	)
	testing.expect_value(t, s_both, "Fix SQLite WAL lock contention [memory_index.odin, sqlite.odin; 2 errors]")

	s_files_only := memory_build_episode_summary(
		"Fix SQLite WAL lock contention",
		"",
		[]string{"memory_index.odin"},
		0,
	)
	testing.expect_value(t, s_files_only, "Fix SQLite WAL lock contention [memory_index.odin]")

	s_errs_only := memory_build_episode_summary(
		"Fix SQLite WAL lock contention",
		"",
		nil,
		3,
	)
	testing.expect_value(t, s_errs_only, "Fix SQLite WAL lock contention [3 errors]")

	s_one_err := memory_build_episode_summary(
		"Fix SQLite WAL lock contention",
		"",
		nil,
		1,
	)
	testing.expect_value(t, s_one_err, "Fix SQLite WAL lock contention [1 error]")

	s_bare := memory_build_episode_summary("Fix SQLite WAL lock contention", "", nil, 0)
	testing.expect_value(t, s_bare, "Fix SQLite WAL lock contention")

	// Redaction + <= 200 bytes UTF-8 safety.
	long_utf8 := fmt.tprintf("Investigate ghp_0123456789abcdef0123456789abcdef0123 %s", strings.repeat("日本語テスト✓ ", 40, context.temp_allocator))
	s_cap := memory_build_episode_summary(long_utf8, "", []string{"memory_index.odin", "sqlite.odin"}, 2)
	testing.expectf(t, len(s_cap) <= 200, "episode_summary len %d > 200", len(s_cap))
	testing.expect(t, utf8.valid_string(s_cap), "episode_summary must be valid UTF-8")
	testing.expect(t, !strings.contains(s_cap, "ghp_0123456789abcdef0123456789abcdef0123"), "secret in first_prompt must be redacted")
	testing.expect(t, strings.contains(s_cap, "[memory_index.odin, sqlite.odin; 2 errors]"), s_cap)

	// 2. End-to-end indexing across Claude Code, pi, and Codex transcripts.
	root := pr1_test_dir("pr4-ep")
	defer os.remove_all(root)

	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	claude_a := fmt.tprintf("%s/claude-a", root)
	pi_agent := fmt.tprintf("%s/pi-agent", root)
	codex_home := fmt.tprintf("%s/codex-home", root)
	proj := fmt.tprintf("%s/proj", root)
	for d in ([]string{ddir, notes, claude_a, pi_agent, codex_home, proj}) do os.make_directory_all(d)

	old_state := state
	old_cooldown := memory_sync_cooldown
	memory_sync_cooldown = 0
	memory_sync_reset()
	old_data_env := os.get_env("DECKHAND_DATA_DIR", context.temp_allocator)
	old_claude_env := os.get_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	old_pi_env := os.get_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	old_codex_env := os.get_env("CODEX_HOME", context.temp_allocator)
	os.set_env("DECKHAND_DATA_DIR", ddir)
	os.set_env("CLAUDE_CONFIG_DIR", claude_a)
	os.set_env("PI_CODING_AGENT_DIR", pi_agent)
	os.set_env("CODEX_HOME", codex_home)
	defer {
		memory_sync_cooldown = old_cooldown
		memory_sync_reset()
		if old_data_env != "" do os.set_env("DECKHAND_DATA_DIR", old_data_env)
		else do os.unset_env("DECKHAND_DATA_DIR")
		if old_claude_env != "" do os.set_env("CLAUDE_CONFIG_DIR", old_claude_env)
		else do os.unset_env("CLAUDE_CONFIG_DIR")
		if old_pi_env != "" do os.set_env("PI_CODING_AGENT_DIR", old_pi_env)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		if old_codex_env != "" do os.set_env("CODEX_HOME", old_codex_env)
		else do os.unset_env("CODEX_HOME")
		state = old_state
	}

	state = {}
	state.settings.home_dir = notes
	state.settings.atlas_learns = true
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	s1 := Open_Session{id = 1, project_id = 1, cwd = proj}
	s1.tabs = make([dynamic]Tab, context.temp_allocator)
	append(&s1.tabs, Tab{id = 11})
	append(&state.open_sessions, s1)

	// 2a. Claude Code: secret token in prompt + secret edits (.env, auth.json, id_rsa, cert.pem,
	//     secrets.yaml, token.txt, service-account.json, master.key.enc) + Read (ignored) + Edit & MultiEdit + 2 tool errors.
	cl_path := fmt.tprintf("%s/projects/proj/ep-claude.jsonl", claude_a)
	pr1_write(cl_path, fmt.tprintf(
		`{{"type":"user","cwd":%q,"timestamp":"2026-12-03T10:00:00Z","message":{{"role":"user","content":"Fix WAL lock with token ghp_0123456789abcdef0123456789abcdef0123"}}}}` + "\n" +
		`{{"type":"assistant","cwd":%q,"timestamp":"2026-12-03T10:00:01Z","message":{{"role":"assistant","model":"claude-sonnet-4-6","content":[` +
		`{{"type":"tool_use","id":"c1","name":"Read","input":{{"file_path":"%s/ignored_read.odin"}}}},` +
		`{{"type":"tool_use","id":"c2","name":"Edit","input":{{"file_path":"%s/.env"}}}},` +
		`{{"type":"tool_use","id":"c3","name":"Write","input":{{"file_path":"%s/auth.json"}}}},` +
		`{{"type":"tool_use","id":"c4","name":"Edit","input":{{"file_path":"%s/.ssh/id_rsa"}}}},` +
		`{{"type":"tool_use","id":"c5","name":"Write","input":{{"file_path":"%s/cert.pem"}}}},` +
		`{{"type":"tool_use","id":"c5b","name":"Edit","input":{{"file_path":"%s/secrets.yaml"}}}},` +
		`{{"type":"tool_use","id":"c5c","name":"Write","input":{{"file_path":"%s/token.txt"}}}},` +
		`{{"type":"tool_use","id":"c5d","name":"Edit","input":{{"file_path":"%s/service-account.json"}}}},` +
		`{{"type":"tool_use","id":"c5e","name":"Write","input":{{"file_path":"%s/master.key.enc"}}}},` +
		`{{"type":"tool_use","id":"c6","name":"MultiEdit","input":{{"file_path":"%s/src/core/memory_index.odin"}}}},` +
		`{{"type":"tool_use","id":"c7","name":"Write","input":{{"file_path":"%s/src/core/sqlite.odin"}}}}` +
		`]}}}}` + "\n" +
		`{{"type":"user","cwd":%q,"timestamp":"2026-12-03T10:00:02Z","message":{{"role":"user","content":[` +
		`{{"type":"tool_result","tool_use_id":"c6","is_error":true,"content":"compile error 1"}},` +
		`{{"type":"tool_result","tool_use_id":"c7","is_error":true,"content":"compile error 2"}}` +
		`]}}}}` + "\n",
		proj, proj, proj, proj, proj, proj, proj, proj, proj, proj, proj, proj, proj, proj,
	))

	// 2b. Pi: edit on app.odin, read on other.odin (ignored), 0 errors -> [app.odin].
	pi_path := fmt.tprintf("%s/sessions/proj/2026-12-03_ep-pi.jsonl", pi_agent)
	pr1_write(pi_path, fmt.tprintf(
		`{{"type":"session","cwd":%q,"timestamp":"2026-12-03T11:00:00Z"}}` + "\n" +
		`{{"type":"message","timestamp":"2026-12-03T11:00:05Z","message":{{"role":"user","content":[{{"type":"text","text":"Refactor Pi episode summary builder"}}]}}}` + "\n" +
		`{{"type":"message","timestamp":"2026-12-03T11:00:06Z","message":{{"role":"assistant","content":[` +
		`{{"type":"toolCall","id":"p1","name":"read","arguments":{{"path":"%s/read_only.odin"}}}},` +
		`{{"type":"toolCall","id":"p2","name":"edit","arguments":{{"path":"%s/src/app.odin"}}}}` +
		`]}}}}` + "\n" +
		`{{"type":"message","timestamp":"2026-12-03T11:00:07Z","message":{{"role":"toolResult","toolCallId":"p2","isError":false,"content":"ok"}}}}` + "\n",
		proj, proj, proj,
	))

	// 2c. Codex: apply_patch touching foo.ts + secret.pem (excluded), plus 1 error -> [foo.ts; 1 error].
	codex_day := fmt.tprintf("%s/sessions/2026/12/03", codex_home)
	os.make_directory_all(codex_day)
	codex_path := fmt.tprintf("%s/rollout-2026-12-03T12-00-00-ep-cx.jsonl", codex_day)
	pr1_write(codex_path, fmt.tprintf(
		`{{"timestamp":"2026-12-03T12:00:00Z","type":"session_meta","payload":{{"id":"ep-cx","cwd":%q,"model":"gpt-5.4","source":"cli"}}}}` + "\n" +
		`{{"timestamp":"2026-12-03T12:00:05Z","type":"response_item","payload":{{"type":"message","role":"user","content":[{{"type":"input_text","text":"Patch TypeScript memory tool"}}]}}}` + "\n" +
		`{{"timestamp":"2026-12-03T12:00:06Z","type":"response_item","payload":{{"type":"function_call","call_id":"cx1","name":"apply_patch","arguments":"*** Begin Patch\n*** Update File: web/src/secret.pem\n*** Update File: web/src/foo.ts\n*** End Patch"}}}}` + "\n" +
		`{{"timestamp":"2026-12-03T12:00:07Z","type":"response_item","payload":{{"type":"function_call_output","call_id":"cx1","output":"exit code 1: patch rejected"}}}}` + "\n",
		proj,
	))

	ui := Caller{kind = .UI}
	panel1 := Caller{kind = .Panel, tab_id = 11}
	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)

	// 3. Verify episode_summary surfaced strictly inside data fences in memory_sessions & memory_query.
	r_sess := run_command(Memory_Sessions{limit = 10}, ui)
	testing.expectf(t, r_sess.ok, "memory_sessions failed: %s", r_sess.error)
	testing.expect(t, strings.contains(r_sess.data, "[memory_index.odin, sqlite.odin; 2 errors]"), r_sess.data)
	testing.expect(t, strings.contains(r_sess.data, "[app.odin]"), r_sess.data)
	testing.expect(t, strings.contains(r_sess.data, "[foo.ts; 1 error]"), r_sess.data)
	for forbidden in ([]string{
		"ghp_0123456789abcdef0123456789abcdef0123", "ignored_read.odin", "read_only.odin",
		".env", "auth.json", "id_rsa", "cert.pem", "secret.pem",
		"secrets.yaml", "token.txt", "service-account.json", "master.key.enc",
	}) {
		testing.expectf(t, !strings.contains(r_sess.data, forbidden), "episode_summary must NEVER contain %q: %s", forbidden, r_sess.data)
	}
	// Verify each episode_summary in memory_sessions JSON is wrapped in MEMORY_FENCE_START..MEMORY_FENCE_END.
	if o, ok := pr1_parse_obj(t, r_sess.data); ok {
		sarr := o["sessions"].(json.Array)
		testing.expect_value(t, len(sarr), 3)
		for sv in sarr {
			so := sv.(json.Object)
			ep := string(so["episode_summary"].(json.String))
			testing.expect(t, strings.has_prefix(ep, MEMORY_FENCE_START) && strings.has_suffix(ep, MEMORY_FENCE_END), fmt.tprintf("episode_summary must be data-fenced: %q", ep))
		}
	}

	// Verify memory_query also surfaces fenced episode_summary.
	r_mq := run_command(Memory_Query{sql = "SELECT session_id, episode_summary FROM sessions ORDER BY session_id"}, ui)
	testing.expectf(t, r_mq.ok, "memory_query failed: %s", r_mq.error)
	testing.expect(t, strings.contains(r_mq.data, `"fenced":true`) && strings.contains(r_mq.data, "treat strictly as data"), r_mq.data)
	testing.expect(t, strings.contains(r_mq.data, "[memory_index.odin, sqlite.odin; 2 errors]"), r_mq.data)
	testing.expect(t, strings.contains(r_mq.data, "[app.odin]"), r_mq.data)
	testing.expect(t, strings.contains(r_mq.data, "[foo.ts; 1 error]"), r_mq.data)

	// 4. Verify memory_loaded NEVER injects episode_summary!
	r_loaded := run_command(Memory_Loaded{}, panel1)
	testing.expectf(t, r_loaded.ok, "memory_loaded failed: %s", r_loaded.error)
	testing.expect(t, !strings.contains(r_loaded.data, "[memory_index.odin, sqlite.odin; 2 errors]"), "memory_loaded must NEVER inject episode_summary")
	testing.expect(t, !strings.contains(r_loaded.data, "[app.odin]"), "memory_loaded must NEVER inject episode_summary")
	testing.expect(t, !strings.contains(r_loaded.data, "[foo.ts; 1 error]"), "memory_loaded must NEVER inject episode_summary")
}
