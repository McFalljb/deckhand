package core

// Codex's compressed rollouts (rollout-<time>-<uuid>.jsonl.zst, codex_disk.odin): the lister takes
// them (the plain file when both are there) and the first-line reader decodes just their start.
// They are not Deckhand's files: a truncated, garbage, huge-window or over-long one is skipped,
// never decoded past its caps. Fixtures: tests/codex-zst/ (made by its make-fixtures.sh with the
// zstd CLI; the tests need no CLI). Temp dirs only, never ~/.codex.

import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:time"

@(private = "file")
ZST_GOOD :: #load("../../tests/codex-zst/good.jsonl.zst")
@(private = "file")
ZST_WINDOW_8M :: #load("../../tests/codex-zst/window-8m.jsonl.zst")
@(private = "file")
ZST_TRUNCATED :: #load("../../tests/codex-zst/truncated.jsonl.zst")
@(private = "file")
ZST_GARBAGE :: #load("../../tests/codex-zst/garbage.jsonl.zst")
@(private = "file")
ZST_GARBAGE_MAGIC :: #load("../../tests/codex-zst/garbage-magic.jsonl.zst")
@(private = "file")
ZST_HUGE_WINDOW :: #load("../../tests/codex-zst/huge-window.jsonl.zst")
@(private = "file")
ZST_LONG_LINE :: #load("../../tests/codex-zst/long-line.jsonl.zst")
@(private = "file")
ZST_LINE_OVER_64K :: #load("../../tests/codex-zst/line-over-64k.jsonl.zst")
@(private = "file")
ZST_SKIPPABLE_PREFIX :: #load("../../tests/codex-zst/skippable-prefix.jsonl.zst")

// the fixtures' session id (tests/codex-zst/make-fixtures.sh)
@(private = "file")
ZST_ID :: "01a1d0d6-5353-7ff3-9308-ff91070ad540"

@(private = "file")
zst_dir :: proc(tag: string) -> string {
	d := fmt.tprintf("%s/deckhand-zst-%s-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), tag, time.now()._nsec)
	os.make_directory_all(d)
	return d
}

// data written as a rollout of ZST_ID named with ext (".jsonl.zst" or ".jsonl") in dir
@(private = "file")
zst_rollout :: proc(dir: string, data: []u8, ext := ".jsonl.zst", id := ZST_ID) -> string {
	path := fmt.tprintf("%s/rollout-2026-11-12T10-00-00-%s%s", dir, id, ext)
	_ = os.write_entire_file(path, data)
	return path
}

// A good compressed rollout reads as its plain twin does: its first line (~40 KB, past the first
// compressed read) gives the cwd; a frame with the largest window allowed (2^23) decodes too.
@(test)
codex_zst_first_line_good :: proc(t: ^testing.T) {
	dir := zst_dir("good")
	for data, i in ([][]u8{ZST_GOOD, ZST_WINDOW_8M}) {
		cwd, _, skip, _ := codex_first_line(zst_rollout(dir, data))
		testing.expectf(t, !skip, "fixture %d skipped", i)
		testing.expect_value(t, cwd, "/tmp/deckhand-zst-project")
	}
	// its id is checked against the name as for a plain one
	_, _, skip, _ := codex_first_line(zst_rollout(dir, ZST_GOOD, id = "01a1d0d6-5353-7ff3-9308-ff91070ad541"))
	testing.expect(t, skip, "an id that is not its file's")
}

// Untrusted compressed rollouts are skipped, never decoded past the caps: cut inside the first
// line, garbage (with and without zstd's magic), a 2^27 window, a first line over the decode cap
// (300 KB) or over the line cap (100 KB), a skippable frame larger than the compressed-prefix cap
// before the good one (read no further than the cap), an empty file.
@(test)
codex_zst_first_line_untrusted :: proc(t: ^testing.T) {
	dir := zst_dir("bad")
	Case :: struct {
		name: string,
		data: []u8,
	}
	cases := []Case {
		{"truncated", ZST_TRUNCATED},
		{"garbage", ZST_GARBAGE},
		{"garbage-magic", ZST_GARBAGE_MAGIC},
		{"huge-window", ZST_HUGE_WINDOW},
		{"long-line", ZST_LONG_LINE},
		{"line-over-64k", ZST_LINE_OVER_64K},
		{"skippable-prefix", ZST_SKIPPABLE_PREFIX},
		{"empty", nil},
	}
	for c in cases {
		before := sync.atomic_load(&claude_disk_bytes_read)
		_, _, skip, _ := codex_first_line(zst_rollout(dir, c.data))
		read := sync.atomic_load(&claude_disk_bytes_read) - before
		testing.expectf(t, skip, "%s: not skipped", c.name)
		testing.expectf(t, read <= CODEX_ZST_IN_MAX, "%s: read %d bytes", c.name, read)
	}
	// the decoded output is capped too: a frame whose first line is 300 KB (139 bytes compressed)
	// decodes no more than the caps
	fd := posix.open(strings.clone_to_cstring(zst_rollout(dir, ZST_LONG_LINE), context.temp_allocator), {.CLOEXEC})
	defer posix.close(fd)
	line, decoded, ok, _ := codex_zst_first_line(fd)
	testing.expect(t, !ok && line == "", "no line")
	testing.expectf(t, decoded > 0 && decoded <= min(CODEX_ZST_OUT_MAX, CODEX_DISK_LINE_MAX), "decoded %d", decoded)
}

// The lister takes rollout-<time>-<uuid>.jsonl.zst as it takes .jsonl (the same id rule); with both
// for one id it keeps the plain one, whichever it meets first, and counts it once.
@(test)
codex_zst_listed :: proc(t: ^testing.T) {
	home := zst_dir("home")
	day := fmt.tprintf("%s/sessions/2026/11/12", home)
	os.make_directory_all(day)
	a :: "01a1d0d6-5353-7ff3-9308-ff91070ad550"
	b :: "01a1d0d6-5353-7ff3-9308-ff91070ad551"
	c :: "01a1d0d6-5353-7ff3-9308-ff91070ad552"
	zst_rollout(day, ZST_GOOD, ".jsonl", a)
	zst_rollout(day, ZST_GOOD, ".jsonl.zst", a) // compressed beside its plain twin
	zst_rollout(day, ZST_GOOD, ".jsonl.zst", b) // compressed only
	zst_rollout(day, ZST_GOOD, ".jsonl.gz", c) // not a rollout name
	zst_rollout(day, ZST_GOOD, ".zst", c)
	zst_rollout(day, ZST_GOOD, ".jsonl.zst.tmp", c)
	out := make([dynamic]Disk_File, context.temp_allocator)
	codex_disk_files_in(&out, home, fmt.tprintf("%s/sessions", home))
	got := map[string]string{}
	defer delete(got)
	for f in out {
		testing.expectf(t, f.id not_in got, "%s listed twice", f.id)
		got[f.id] = f.path
	}
	testing.expect_value(t, len(out), 2)
	testing.expectf(t, strings.has_suffix(got[a], a + ".jsonl"), "the plain one kept: %q", got[a])
	testing.expectf(t, strings.has_suffix(got[b], b + ".jsonl.zst"), "%q", got[b])
}

// Atlas Phase 2.1: Codex .jsonl.zst transcript parsing extracts Deckhand-managed SKILL.md reads
// (and exact $<slug> invocations), records deduplicated usage once per (session_id, slug) so
// re-indexing never double-counts or falsely auto-graduates a draft skill, and ignores unmanaged
// repo skills, path traversal, and failed reads.
@(test)
codex_zst_managed_skill_usage_dedup_and_unmanaged_isolation :: proc(t: ^testing.T) {
	raw_root := zst_dir("skill-use")
	root := fs_real(raw_root)
	if root == "" do root = raw_root
	defer _ = os.remove_all(root)

	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	codex_home := fmt.tprintf("%s/codex", root)
	codex_day := fmt.tprintf("%s/sessions/2026/11/12", codex_home)
	repo_dir := fmt.tprintf("%s/some-repo", root)
	unmanaged_skill_dir := fmt.tprintf("%s/skills/unmanaged-repo-skill", repo_dir)
	for d in ([]string{ddir, notes, codex_day, unmanaged_skill_dir}) {
		_ = os.make_directory_all(d)
	}
	_ = os.write_entire_file(
		fmt.tprintf("%s/SKILL.md", unmanaged_skill_dir),
		transmute([]u8)string("---\nname: unmanaged-repo-skill\ndescription: Unmanaged repo skill\n---\n\n1. Run `true`.\n"),
	)

	prev_state := state
	prev_home := home_root
	skills_snapshot_reset_for_test()
	defer {
		state = prev_state
		home_root = prev_home
		skills_snapshot_reset_for_test()
	}

	home_root = ddir
	state = {}
	state.settings.home_dir = notes
	state.settings.atlas_learns = true
	state.settings.learning_paused = false
	state.settings.dial_atlas_skills = .Balanced

	skill_body := "1. Run `./build.sh test` and verify exit 0.\n2. Run `git status` and check clean tree.\n\n## Error Recovery\n- Build failure: inspect compiler output and fix errors.\n"

	// Create managed skills:
	// - codex-deploy-check (agent draft -> starts at 0 uses, graduates at 3 distinct sessions)
	// - codex-export-check (user active -> exported to harness-skills/codex/)
	// - codex-dollar-skill (agent draft -> invoked via $codex-dollar-skill)
	// - never-used-skill (agent draft -> targeted only by traversal & failed read)
	testing.expect(t, run_command(Skill_Write{
		op = "add", name = "codex-deploy-check", description = "Verify deploy checks", body = skill_body,
	}, Caller{kind = .Control}).ok, "add draft codex-deploy-check")
	testing.expect(t, run_command(Skill_Write{
		op = "add", name = "codex-export-check", description = "Exported active codex skill", body = skill_body,
	}, Caller{kind = .UI}).ok, "add active codex-export-check")
	testing.expect(t, run_command(Skill_Write{
		op = "add", name = "codex-dollar-skill", description = "Invoked via dollar syntax", body = skill_body,
	}, Caller{kind = .Control}).ok, "add draft codex-dollar-skill")
	testing.expect(t, run_command(Skill_Write{
		op = "add", name = "never-used-skill", description = "Should remain unused", body = skill_body,
	}, Caller{kind = .Control}).ok, "add draft never-used-skill")

	_, sync_err := skills_sync_harnesses()
	testing.expect_value(t, sync_err, "")

	real_notes := fs_real(notes)
	if real_notes == "" do real_notes = notes
	real_ddir := fs_real(ddir)
	if real_ddir == "" do real_ddir = ddir
	real_codex := fs_real(codex_home)
	if real_codex == "" do real_codex = codex_home

	managed_deploy_md := fmt.tprintf("%s/skills/codex-deploy-check/SKILL.md", strings.trim_right(real_notes, "/"))
	exported_codex_md := fmt.tprintf("%s/harness-skills/codex/codex-export-check/SKILL.md", strings.trim_right(real_ddir, "/"))
	never_used_md := fmt.tprintf("%s/skills/never-used-skill/SKILL.md", strings.trim_right(real_notes, "/"))
	traversal_md := fmt.tprintf("%s/skills/../skills/never-used-skill/SKILL.md", strings.trim_right(real_notes, "/"))
	unmanaged_md := fmt.tprintf("%s/SKILL.md", unmanaged_skill_dir)

	testing.expect(t, os.exists(exported_codex_md), "active skill exported to harness-skills/codex/")

	sid1 :: "01a1d0d6-5353-7ff3-9308-ff91070ad591"
	jsonl1 := strings.concatenate({
		`{"timestamp":"2026-11-12T10:00:00Z","type":"session_meta","payload":{"id":"`, sid1, `","cwd":"`, repo_dir, `","source":"cli"}}`, "\n",
		`{"timestamp":"2026-11-12T10:00:01Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Please run $codex-dollar-skill and ignore $nonexistent-phantom-skill"}]}}`, "\n",
		// 1. Read managed skill twice in same session (read_file + shell cat) -> must count ONCE!
		`{"timestamp":"2026-11-12T10:00:02Z","type":"response_item","payload":{"type":"function_call","call_id":"c1","name":"read_file","arguments":"{\"path\":\"`, managed_deploy_md, `\"}"}}`, "\n",
		`{"timestamp":"2026-11-12T10:00:03Z","type":"response_item","payload":{"type":"function_call_output","call_id":"c1","output":"--- skill content ---"}}`, "\n",
		`{"timestamp":"2026-11-12T10:00:04Z","type":"response_item","payload":{"type":"function_call","call_id":"c2","name":"shell","arguments":"{\"command\":[\"bash\",\"-lc\",\"cat `, managed_deploy_md, `\"]}"}}`, "\n",
		`{"timestamp":"2026-11-12T10:00:05Z","type":"response_item","payload":{"type":"function_call_output","call_id":"c2","output":"{\"output\":\"ok\",\"metadata\":{\"exit_code\":0}}"}}`, "\n",
		// 2. Read exported harness-skills/codex/<slug>/SKILL.md -> counts ONCE!
		`{"timestamp":"2026-11-12T10:00:06Z","type":"response_item","payload":{"type":"function_call","call_id":"c3","name":"shell","arguments":"{\"command\":[\"bash\",\"-lc\",\"sed -n '1,80p' '`, exported_codex_md, `'\"]}"}}`, "\n",
		`{"timestamp":"2026-11-12T10:00:07Z","type":"response_item","payload":{"type":"function_call_output","call_id":"c3","output":"{\"output\":\"ok\",\"metadata\":{\"exit_code\":0}}"}}`, "\n",
		// 3. Unmanaged repo skills/foo/SKILL.md -> MUST NOT record usage!
		`{"timestamp":"2026-11-12T10:00:08Z","type":"response_item","payload":{"type":"function_call","call_id":"c4","name":"read_file","arguments":"{\"path\":\"`, unmanaged_md, `\"}"}}`, "\n",
		`{"timestamp":"2026-11-12T10:00:09Z","type":"response_item","payload":{"type":"function_call_output","call_id":"c4","output":"unmanaged content"}}`, "\n",
		// 4. Path traversal attempt -> MUST NOT record usage!
		`{"timestamp":"2026-11-12T10:00:10Z","type":"response_item","payload":{"type":"function_call","call_id":"c5","name":"read_file","arguments":"{\"path\":\"`, traversal_md, `\"}"}}`, "\n",
		`{"timestamp":"2026-11-12T10:00:11Z","type":"response_item","payload":{"type":"function_call_output","call_id":"c5","output":"blocked"}}`, "\n",
		// 5. Failed read (exit_code: 1) of managed skill -> MUST NOT record usage!
		`{"timestamp":"2026-11-12T10:00:12Z","type":"response_item","payload":{"type":"function_call","call_id":"c6","name":"shell","arguments":"{\"command\":[\"bash\",\"-lc\",\"cat `, never_used_md, `\"]}"}}`, "\n",
		`{"timestamp":"2026-11-12T10:00:13Z","type":"response_item","payload":{"type":"function_call_output","call_id":"c6","output":"{\"output\":\"no such file\",\"metadata\":{\"exit_code\":1}}"}}`, "\n",
	}, context.temp_allocator)

	zst_path1 := zst_rollout(codex_day, test_zstd_wrap_raw(transmute([]u8)jsonl1, context.temp_allocator), ".jsonl.zst", sid1)
	src1 := Memory_Source{path = zst_path1, kind = "transcript", harness = "codex", root_real = real_codex}

	_, _, _, _, _, ok1 := memory_chunk_codex_transcript(src1, context.temp_allocator)
	testing.expect(t, ok1, "first parse of codex .jsonl.zst failed")

	lookup_skill :: proc(name: string) -> (uses: int, eff_status: string, found: bool) {
		recs, _ := skills_list_records(context.temp_allocator)
		for rec in recs {
			if rec.meta.name == name {
				return rec.meta.usage_count, rec.effective_status, true
			}
		}
		return 0, "", false
	}

	u_dep, st_dep, f_dep := lookup_skill("codex-deploy-check")
	testing.expectf(t, f_dep && u_dep == 1 && st_dep == "draft", "expected codex-deploy-check uses=1 draft, got uses=%d status=%s", u_dep, st_dep)
	u_exp, _, f_exp := lookup_skill("codex-export-check")
	testing.expectf(t, f_exp && u_exp == 1, "expected codex-export-check uses=1, got %d", u_exp)
	u_dol, _, f_dol := lookup_skill("codex-dollar-skill")
	testing.expectf(t, f_dol && u_dol == 1, "expected codex-dollar-skill uses=1, got %d", u_dol)
	u_nev, _, f_nev := lookup_skill("never-used-skill")
	testing.expectf(t, f_nev && u_nev == 0, "failed read and traversal must NOT increment never-used-skill, got %d", u_nev)

	// Re-parsing the EXACT same .jsonl.zst 3 more times (plus a plain .jsonl twin with the SAME session_id)
	// MUST NEVER double-count or falsely auto-graduate codex-deploy-check!
	for _ in 0 ..< 3 {
		_, _, _, _, _, rep_ok := memory_chunk_codex_transcript(src1, context.temp_allocator)
		testing.expect(t, rep_ok, "re-parse .jsonl.zst")
	}
	plain_twin := zst_rollout(codex_day, transmute([]u8)jsonl1, ".jsonl", sid1)
	_, _, _, _, _, twin_ok := memory_chunk_codex_transcript(Memory_Source{path = plain_twin, kind = "transcript", harness = "codex", root_real = real_codex}, context.temp_allocator)
	testing.expect(t, twin_ok, "parse .jsonl twin")

	u_dep2, st_dep2, _ := lookup_skill("codex-deploy-check")
	testing.expectf(t, u_dep2 == 1 && st_dep2 == "draft", "re-indexing same session must NOT double-increment or auto-graduate (uses=%d status=%s)", u_dep2, st_dep2)
	u_exp2, _, _ := lookup_skill("codex-export-check")
	testing.expect_value(t, u_exp2, 1)
	u_dol2, _, _ := lookup_skill("codex-dollar-skill")
	testing.expect_value(t, u_dol2, 1)

	// Verify skill-usage.jsonl recorded harness="codex" and NEVER recorded unmanaged or phantom skills.
	raw_log, lerr := os.read_entire_file(skills_usage_log_path(context.temp_allocator), context.temp_allocator)
	testing.expectf(t, lerr == nil, "read skill-usage.jsonl: %v", lerr)
	log_s := string(raw_log)
	testing.expect(t, strings.contains(log_s, `"harness":"codex"`), log_s)
	testing.expect(t, !strings.contains(log_s, "unmanaged-repo-skill"), "unmanaged repo skill must NEVER be recorded")
	testing.expect(t, !strings.contains(log_s, "nonexistent-phantom-skill"), "phantom $slug must NEVER be recorded")
	testing.expect(t, !strings.contains(log_s, "never-used-skill"), "failed/traversal skill must NEVER be recorded")

	// Two MORE distinct Codex sessions reading codex-deploy-check -> reaches 3 uses and graduates to active!
	for sid_next in ([2]string{"01a1d0d6-5353-7ff3-9308-ff91070ad592", "01a1d0d6-5353-7ff3-9308-ff91070ad593"}) {
		body_n := strings.concatenate({
			`{"timestamp":"2026-11-12T11:00:00Z","type":"session_meta","payload":{"id":"`, sid_next, `","cwd":"`, repo_dir, `","source":"cli"}}`, "\n",
			`{"timestamp":"2026-11-12T11:00:01Z","type":"response_item","payload":{"type":"function_call","call_id":"c1","name":"read_file","arguments":"{\"path\":\"`, managed_deploy_md, `\"}"}}`, "\n",
			`{"timestamp":"2026-11-12T11:00:02Z","type":"response_item","payload":{"type":"function_call_output","call_id":"c1","output":"ok"}}`, "\n",
		}, context.temp_allocator)
		zp := zst_rollout(codex_day, test_zstd_wrap_raw(transmute([]u8)body_n, context.temp_allocator), ".jsonl.zst", sid_next)
		_, _, _, _, _, okn := memory_chunk_codex_transcript(Memory_Source{path = zp, kind = "transcript", harness = "codex", root_real = real_codex}, context.temp_allocator)
		testing.expect(t, okn, "distinct codex session parse")
	}
	u_dep3, st_dep3, _ := lookup_skill("codex-deploy-check")
	testing.expectf(t, u_dep3 == 3 && st_dep3 == "active", "3 distinct codex sessions must graduate draft skill (uses=%d status=%s)", u_dep3, st_dep3)

	// P2 #8 regressions:
	// - Non-viewer shell commands referencing managed SKILL.md (sed -i, sed -I, sed -i.bak, sed w,
	//   awk, cat >>, git add, ls) MUST NOT record usage!
	// - Strict read-only `sed -n '1,200p' .../SKILL.md` MUST count as 1 skill use!
	// - `$<slug>` inside a markdown code fence, inline backtick, or shell loop (`for x in $slug`) MUST NOT record usage!
	testing.expect(t, run_command(Skill_Write{
		op = "add", name = "shell-write-target", description = "Targeted by non-read shell cmds", body = skill_body,
	}, Caller{kind = .Control}).ok, "add shell-write-target")
	testing.expect(t, run_command(Skill_Write{
		op = "add", name = "sed-readonly-target", description = "Targeted by strict read-only sed -n", body = skill_body,
	}, Caller{kind = .Control}).ok, "add sed-readonly-target")
	testing.expect(t, run_command(Skill_Write{
		op = "add", name = "code-fence-dollar", description = "Mentioned inside code fence or loop", body = skill_body,
	}, Caller{kind = .Control}).ok, "add code-fence-dollar")

	sw_md := fmt.tprintf("%s/skills/shell-write-target/SKILL.md", strings.trim_right(real_notes, "/"))
	sr_md := fmt.tprintf("%s/skills/sed-readonly-target/SKILL.md", strings.trim_right(real_notes, "/"))
	sid_r1 :: "01a1d0d6-5353-7ff3-9308-ff91070ad599"
	body_r1 := strings.concatenate({
		`{"timestamp":"2026-11-12T12:00:00Z","type":"session_meta","payload":{"id":"`, sid_r1, `","cwd":"`, repo_dir, `","source":"cli"}}`, "\n",
		`{"timestamp":"2026-11-12T12:00:01Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Check this snippet:\n` + "```sh\\necho $code-fence-dollar\\n```" + `\nAnd inline ` + "`$code-fence-dollar`" + ` or for x in $code-fence-dollar; do echo $x; done"}]}}`, "\n",
		`{"timestamp":"2026-11-12T12:00:02Z","type":"response_item","payload":{"type":"function_call","call_id":"w1","name":"shell","arguments":"{\"command\":[\"bash\",\"-lc\",\"sed -i '' 's/a/b/' '`, sw_md, `'\"]}"}}`, "\n",
		`{"timestamp":"2026-11-12T12:00:03Z","type":"response_item","payload":{"type":"function_call_output","call_id":"w1","output":"{\"output\":\"\",\"metadata\":{\"exit_code\":0}}"}}`, "\n",
		`{"timestamp":"2026-11-12T12:00:04Z","type":"response_item","payload":{"type":"function_call","call_id":"w2","name":"shell","arguments":"{\"command\":[\"bash\",\"-lc\",\"cat >> '`, sw_md, `' <<< note\"]}"}}`, "\n",
		`{"timestamp":"2026-11-12T12:00:05Z","type":"response_item","payload":{"type":"function_call_output","call_id":"w2","output":"{\"output\":\"\",\"metadata\":{\"exit_code\":0}}"}}`, "\n",
		`{"timestamp":"2026-11-12T12:00:06Z","type":"response_item","payload":{"type":"function_call","call_id":"w3","name":"shell","arguments":"{\"command\":[\"bash\",\"-lc\",\"git add '`, sw_md, `' && ls '`, sw_md, `'\"]}"}}`, "\n",
		`{"timestamp":"2026-11-12T12:00:07Z","type":"response_item","payload":{"type":"function_call_output","call_id":"w3","output":"{\"output\":\"\",\"metadata\":{\"exit_code\":0}}"}}`, "\n",
		`{"timestamp":"2026-11-12T12:00:08Z","type":"response_item","payload":{"type":"function_call","call_id":"w4","name":"shell","arguments":"{\"command\":[\"bash\",\"-lc\",\"sed -I '' 's/a/b/' '`, sw_md, `'\"]}"}}`, "\n",
		`{"timestamp":"2026-11-12T12:00:09Z","type":"response_item","payload":{"type":"function_call_output","call_id":"w4","output":"{\"output\":\"\",\"metadata\":{\"exit_code\":0}}"}}`, "\n",
		`{"timestamp":"2026-11-12T12:00:10Z","type":"response_item","payload":{"type":"function_call","call_id":"w5","name":"shell","arguments":"{\"command\":[\"bash\",\"-lc\",\"sed -i.bak 's/a/b/' '`, sw_md, `'\"]}"}}`, "\n",
		`{"timestamp":"2026-11-12T12:00:11Z","type":"response_item","payload":{"type":"function_call_output","call_id":"w5","output":"{\"output\":\"\",\"metadata\":{\"exit_code\":0}}"}}`, "\n",
		`{"timestamp":"2026-11-12T12:00:12Z","type":"response_item","payload":{"type":"function_call","call_id":"w6","name":"shell","arguments":"{\"command\":[\"bash\",\"-lc\",\"awk '{print > \\\"x\\\"}' '`, sw_md, `'\"]}"}}`, "\n",
		`{"timestamp":"2026-11-12T12:00:13Z","type":"response_item","payload":{"type":"function_call_output","call_id":"w6","output":"{\"output\":\"\",\"metadata\":{\"exit_code\":0}}"}}`, "\n",
		`{"timestamp":"2026-11-12T12:00:14Z","type":"response_item","payload":{"type":"function_call","call_id":"w7","name":"shell","arguments":"{\"command\":[\"bash\",\"-lc\",\"sed 's/x/y/w /tmp/out' '`, sw_md, `'\"]}"}}`, "\n",
		`{"timestamp":"2026-11-12T12:00:15Z","type":"response_item","payload":{"type":"function_call_output","call_id":"w7","output":"{\"output\":\"\",\"metadata\":{\"exit_code\":0}}"}}`, "\n",
		`{"timestamp":"2026-11-12T12:00:16Z","type":"response_item","payload":{"type":"function_call","call_id":"r1","name":"shell","arguments":"{\"command\":[\"bash\",\"-lc\",\"sed -n '1,200p' '`, sr_md, `'\"]}"}}`, "\n",
		`{"timestamp":"2026-11-12T12:00:17Z","type":"response_item","payload":{"type":"function_call_output","call_id":"r1","output":"{\"output\":\"ok\",\"metadata\":{\"exit_code\":0}}"}}`, "\n",
	}, context.temp_allocator)
	zp_r1 := zst_rollout(codex_day, test_zstd_wrap_raw(transmute([]u8)body_r1, context.temp_allocator), ".jsonl.zst", sid_r1)
	_, _, _, _, _, ok_r1 := memory_chunk_codex_transcript(Memory_Source{path = zp_r1, kind = "transcript", harness = "codex", root_real = real_codex}, context.temp_allocator)
	testing.expect(t, ok_r1, "parse r1 codex session")

	u_sw, _, _ := lookup_skill("shell-write-target")
	testing.expectf(t, u_sw == 0, "non-read shell cmds (sed -i/-I/-i.bak/w, awk, cat >>, git add, ls) must NOT record usage, got %d", u_sw)
	u_sr, _, _ := lookup_skill("sed-readonly-target")
	testing.expectf(t, u_sr == 1, "strict read-only sed -n '1,200p' must record exactly 1 skill use, got %d", u_sr)
	u_cf, _, _ := lookup_skill("code-fence-dollar")
	testing.expectf(t, u_cf == 0, "$slug inside code fence / inline backtick / shell loop must NOT record usage, got %d", u_cf)
}

@(test)
codex_shell_readonly_viewer_strict_allowlist :: proc(t: ^testing.T) {
	// Strict sed allowlist accepts read-only line/range print forms.
	testing.expect(t, codex_shell_seg_is_readonly_viewer("sed -n '1,200p' /tmp/skills/foo/SKILL.md"))
	testing.expect(t, codex_shell_seg_is_readonly_viewer("sed -n '42p' /tmp/skills/foo/SKILL.md"))
	testing.expect(t, codex_shell_seg_is_readonly_viewer("sed -n '1,$p' /tmp/skills/foo/SKILL.md"))
	testing.expect(t, codex_shell_seg_is_readonly_viewer("sed -n '1,200p' -- /tmp/skills/foo/SKILL.md"))

	// Rejects BSD -I, GNU -i / -i.bak, write-flag expressions, execute expressions, extra flags, and awk.
	testing.expect(t, !codex_shell_seg_is_readonly_viewer("sed -I '' 's/a/b/' /tmp/skills/foo/SKILL.md"))
	testing.expect(t, !codex_shell_seg_is_readonly_viewer("sed -i.bak 's/a/b/' /tmp/skills/foo/SKILL.md"))
	testing.expect(t, !codex_shell_seg_is_readonly_viewer("sed -i '1,200p' /tmp/skills/foo/SKILL.md"))
	testing.expect(t, !codex_shell_seg_is_readonly_viewer("sed 's/x/y/w out' /tmp/skills/foo/SKILL.md"))
	testing.expect(t, !codex_shell_seg_is_readonly_viewer("sed -n '1,200p;w out' /tmp/skills/foo/SKILL.md"))
	testing.expect(t, !codex_shell_seg_is_readonly_viewer("sed -n '1,200e' /tmp/skills/foo/SKILL.md"))
	testing.expect(t, !codex_shell_seg_is_readonly_viewer("sed -n '1,200p' /tmp/skills/foo/SKILL.md -i"))
	testing.expect(t, !codex_shell_seg_is_readonly_viewer(`awk '{print > "x"}' /tmp/skills/foo/SKILL.md`))
	testing.expect(t, !codex_shell_seg_is_readonly_viewer(`awk '{system("id")}' /tmp/skills/foo/SKILL.md`))
}
