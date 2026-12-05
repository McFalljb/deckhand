package core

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

@(private = "file")
sv_test_mu: sync.Mutex

@(private = "file")
SV_Env :: struct {
	root:          string,
	notes:         string,
	data_root:     string,
	old_state:     State,
	old_home_root: string,
	old_data_env:  string,
}

@(private = "file")
sv_env_begin :: proc(t: ^testing.T, label: string) -> SV_Env {
	_ = skill_verify_wait_for_idle()
	skill_verify_cache_clear()
	e: SV_Env
	dir, err := os.make_directory_temp("", fmt.tprintf("deckhand-sv-%s-*", label), context.temp_allocator)
	testing.expectf(t, err == nil, "make_directory_temp: %v", err)
	e.root = dir
	e.notes = fmt.tprintf("%s/notes", dir)
	e.data_root = fmt.tprintf("%s/data", dir)
	os.make_directory_all(fmt.tprintf("%s/skills", e.notes))
	os.make_directory_all(e.data_root)

	e.old_state = state
	e.old_home_root = home_root
	e.old_data_env = strings.clone(os.get_env("DECKHAND_DATA_DIR", context.temp_allocator), runtime.heap_allocator())

	os.set_env("DECKHAND_DATA_DIR", e.data_root)
	home_root = e.data_root
	ledger_reset(e.data_root)
	state = State{}
	state.settings.home_dir = e.notes
	state.settings.atlas_learns = true
	return e
}

@(private = "file")
sv_env_end :: proc(e: ^SV_Env) {
	skill_verify_shutdown()
	_ = skill_verify_wait_for_idle()
	skill_verify_cache_clear()
	ledger_reset()
	home_root = e.old_home_root
	state = e.old_state
	if e.old_data_env != "" do os.set_env("DECKHAND_DATA_DIR", e.old_data_env)
	else do os.unset_env("DECKHAND_DATA_DIR")
	delete(e.old_data_env, runtime.heap_allocator())
	os.remove_all(e.root)
}

@(private = "file")
sv_write_skill :: proc(t: ^testing.T, notes_dir, slug, content: string) -> string {
	sdir := fmt.tprintf("%s/skills/%s", notes_dir, slug)
	os.make_directory_all(sdir)
	p := fmt.tprintf("%s/SKILL.md", sdir)
	err := os.write_entire_file(p, transmute([]u8)content)
	testing.expectf(t, err == nil, "write skill %s: %v", slug, err)
	return p
}

@(private = "file")
sv_parse_data :: proc(t: ^testing.T, r: Result) -> json.Object {
	testing.expectf(t, r.ok, "expected ok, got error: %s", r.error)
	val, err := jg.parse_string(r.data, allocator = context.temp_allocator)
	testing.expectf(t, err == nil, "invalid JSON data: %v (%s)", err, r.data)
	obj, ok := val.(json.Object)
	testing.expect(t, ok, "data is JSON object")
	return obj
}

@(private = "file")
sv_bool :: proc(o: json.Object, k: string) -> bool {
	if v, ok := o[k].(json.Boolean); ok do return bool(v)
	return false
}

@(private = "file")
sv_str :: proc(o: json.Object, k: string) -> string {
	if v, ok := o[k].(json.String); ok do return string(v)
	return ""
}

@(private = "file")
sv_obj :: proc(o: json.Object, k: string) -> (json.Object, bool) {
	v, ok := o[k].(json.Object)
	return v, ok
}

@(private = "file")
sv_arr :: proc(o: json.Object, k: string) -> (json.Array, bool) {
	v, ok := o[k].(json.Array)
	return v, ok
}

@(private = "file")
sv_str_array_contains :: proc(o: json.Object, k, want: string) -> bool {
	arr, ok := o[k].(json.Array)
	if !ok do return false
	for el in arr {
		if s, sok := el.(json.String); sok && string(s) == want do return true
	}
	return false
}

@(private = "file")
sv_str_array_len :: proc(o: json.Object, k: string) -> int {
	if arr, ok := o[k].(json.Array); ok do return len(arr)
	return 0
}

@(private = "file")
sv_init_git_repo :: proc(t: ^testing.T, dir: string) {
	os.make_directory_all(dir)
	_, ok1 := git_run(dir, "init", "-q")
	testing.expect(t, ok1, "git init failed")
	_, ok2 := git_run(dir, "config", "user.email", "test@example.com")
	testing.expect(t, ok2, "git config user.email failed")
	_, ok3 := git_run(dir, "config", "user.name", "Deckhand Test")
	testing.expect(t, ok3, "git config user.name failed")
}

@(private = "file")
sv_preview_digest :: proc(t: ^testing.T, name, project_root: string) -> (digest: string, obj: json.Object) {
	r := run_command(Skill_Verify{name = name, project_root = project_root, run_checks = false}, {kind = .UI})
	obj = sv_parse_data(t, r)
	digest = sv_str(obj, "checks_digest")
	testing.expectf(t, len(digest) == 64, "expected 64-hex checks_digest, got %q", digest)
	return digest, obj
}

// (a) Strict .User_Here authority: .Panel, .Mod, .Control, .Script, and remote .UI (hub/web) refused.
@(test)
skill_verify_refuses_non_local_callers :: proc(t: ^testing.T) {
	sync.lock(&sv_test_mu)
	defer sync.unlock(&sv_test_mu)
	context.allocator = runtime.heap_allocator()

	env := sv_env_begin(t, "auth")
	defer sv_env_end(&env)

	sv_write_skill(t, env.notes, "auth-demo",
		"---\nname: auth-demo\ndescription: Auth check skill\n---\n\n1. Run `git status` and verify exit 0.\n2. Run `make test` and confirm exit 0.\n\n## Verify\nverify: `make test`\n\n## Error Recovery\n- Failure: inspect test output.\n")

	spec := command_spec("skill_verify")
	testing.expect(t, spec != nil && spec.who == .User_Here, "skill_verify must be who = .User_Here")

	cmd := Skill_Verify{name = "auth-demo"}
	denied_callers := []Caller{
		{kind = .Panel, tab_id = 1},
		{kind = .Panel, tab_id = 2, claude = true},
		{kind = .Mod, mod_id = "super-mod", mod_caps = MOD_CAPS_ALL},
		{kind = .Control},
		{kind = .Script},
		{kind = .UI, hub = true},
		{kind = .UI, web = true},
	}
	for c in denied_callers {
		r := run_command(cmd, c)
		testing.expectf(t, !r.ok && r.error == "not allowed for this caller", "caller %v must be refused skill_verify, got %v", c, r)
		rd, _ := skill_verify_apply(cmd, c)
		testing.expectf(t, !rd.ok, "direct skill_verify_apply must refuse caller %v", c)
	}

	r_ok := run_command(cmd, {kind = .UI})
	d_ok := sv_parse_data(t, r_ok)
	testing.expect_value(t, sv_str(d_ok, "status"), "idle")
}

// (b) Table-driven validator tests: positive plain-operand allowlist AND every Round 2 bypass rejected.
@(test)
skill_verify_validator_allowlist_and_round2_bypasses :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()

	// Positive allowlist cases.
	good_cases := []struct {
		raw:  string,
		argv: []string,
	}{
		{"./scripts/ok.sh", {"./scripts/ok.sh"}},
		{"./scripts/ok.sh unit", {"./scripts/ok.sh", "unit"}},
		{"./build.sh test", {"./build.sh", "test"}},
		{"go test ./...", {"go", "test", "./..."}},
		{"go test .", {"go", "test", "."}},
		{"go vet ./...", {"go", "vet", "./..."}},
		{"odin check ./src", {"odin", "check", "./src"}},
		{"odin check .", {"odin", "check", "."}},
		{"odin test ./src/core", {"odin", "test", "./src/core"}},
		{"cargo test", {"cargo", "test"}},
		{"cargo check", {"cargo", "check"}},
		{"cargo clippy", {"cargo", "clippy"}},
		{"npm test", {"npm", "test"}},
		{"npm run test", {"npm", "run", "test"}},
		{"npm run check", {"npm", "run", "check"}},
		{"make test", {"make", "test"}},
		{"make check", {"make", "check"}},
		{"pytest", {"pytest"}},
		{"pytest tests/test_a.py", {"pytest", "tests/test_a.py"}},
		{"pytest tests/test_a.py::test_one", {"pytest", "tests/test_a.py::test_one"}},
	}
	for tc in good_cases {
		argv, err := skill_verify_validate_cmd(tc.raw, context.temp_allocator)
		testing.expectf(t, err == "", "allowed command %q must pass, got err=%q", tc.raw, err)
		testing.expectf(t, len(argv) == len(tc.argv), "allowed command %q argv len mismatch: got %v want %v", tc.raw, argv, tc.argv)
		for a, i in tc.argv {
			if i < len(argv) {
				testing.expectf(t, argv[i] == a, "allowed command %q argv[%d]: got %q want %q", tc.raw, i, argv[i], a)
			}
		}
	}

	// Table-driven rejections: EVERY Round 2 bypass + metacharacters + flags + interpreters + git.
	bad_cases := []string{
		// Round 2 make bypasses
		"make test --fil=/tmp/evil.mk",
		"make test -kf/tmp/evil.mk",
		"make check --dir=/other/repo",
		"make test deploy",
		"make -f /tmp/evil test",
		"make test SHELL=/bin/sh",
		// Round 2 go bypasses
		"go test -exec /tmp/payload ./...",
		"go vet -vettool=/tmp/payload ./...",
		"go test example.com/x",
		"go test ./pkg@v1.0.0",
		"go run .",
		// Round 2 npm/cargo/odin/pytest bypasses
		"npm test --script-shell=/tmp/payload",
		"npm run evil",
		"npm run check extra",
		"cargo test --config 'x=y'",
		"cargo test --release",
		"cargo run",
		"odin test . -out:/tmp/bin",
		"odin check src/core",
		"odin run .",
		"pytest -p evil",
		"pytest --rootdir=/tmp",
		"pytest ~root/evil.py",
		"pytest a=b",
		// Dropped git runner
		"git status",
		"git diff",
		"git log",
		"git rev-parse HEAD",
		"git diff --output=/tmp/evil.txt",
		"git -c core.fsmonitor=evil status",
		// Path traversal & absolute paths
		"../escape",
		"/abs/path",
		"/tmp/payload",
		"./../escape.sh",
		"./scripts/ok.sh ../escape",
		"./scripts/ok.sh /etc/passwd",
		"./scripts/ok.sh --flag",
		"./scripts/ok.sh KEY=VAL",
		"scripts/ok.sh",
		"go test ./a/../b",
		"odin check ./..",
		// Interpreters, shells, wrappers, agent CLIs
		"python3 -c 'print(1)'",
		`python -c "print(1)"`,
		`node -e "process.exit(0)"`,
		`perl -e "1"`,
		`ruby -e "1"`,
		`awk 'BEGIN{print 1}'`,
		"sh -c true",
		"bash -c true",
		"env make test",
		"timeout 5 make test",
		"find . -name '*.md'",
		"pi --version",
		"claude --version",
		"codex --version",
		// Metacharacters & chaining
		"make test; touch pwned",
		"`make test` ; rm -rf /",
		"make test | cat",
		"make test && make check",
		"pytest $(whoami)",
		"pytest `whoami`",
		"make test > pwned.txt",
		"make test < README.md",
	}
	for bad in bad_cases {
		_, err := skill_verify_validate_cmd(bad, context.temp_allocator)
		testing.expectf(t, err != "", "unsafe verify command %q MUST be rejected fail-closed", bad)
	}
}

// (c) Static preview (`run_checks=false`): zero subprocesses, returns checks + checks_digest,
// missing-script detection, lint failure, and symlink rejection.
@(test)
skill_verify_static_preview_zero_exec :: proc(t: ^testing.T) {
	sync.lock(&sv_test_mu)
	defer sync.unlock(&sv_test_mu)
	context.allocator = runtime.heap_allocator()

	env := sv_env_begin(t, "static")
	defer sv_env_end(&env)

	proj := fmt.tprintf("%s/proj", env.root)
	scripts_dir := fmt.tprintf("%s/scripts", proj)
	os.make_directory_all(scripts_dir)

	// Trap script: if static mode ever executed it, this marker file would be created.
	marker := fmt.tprintf("%s/executed.marker", env.root)
	trap_path := fmt.tprintf("%s/check.sh", scripts_dir)
	trap_body := fmt.tprintf("#!/bin/sh\ntouch %s\nexit 0\n", marker)
	testing.expect(t, os.write_entire_file(trap_path, transmute([]u8)trap_body) == nil)
	posix.chmod(strings.clone_to_cstring(trap_path, context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR})

	good_content := "---\nname: static-good\ndescription: Static good skill\n---\n\n1. Bump `HOLDER_REV` on `main` and run `./scripts/check.sh` to verify exit 0.\n2. Run `git status` and confirm clean tree.\n\n## Verify\nVerify: `./scripts/check.sh` passes\nverify: `make test`\n\n## Error Recovery\n- Failure: inspect script output and fix error.\n"
	sv_write_skill(t, env.notes, "static-good", good_content)

	r_good := run_command(Skill_Verify{name = "static-good", project_root = proj, run_checks = false}, {kind = .UI})
	d_good := sv_parse_data(t, r_good)
	testing.expect_value(t, sv_bool(d_good, "ok"), true)
	testing.expect_value(t, sv_str(d_good, "name"), "static-good")
	testing.expect_value(t, sv_str(d_good, "status"), "idle")
	testing.expect_value(t, sv_bool(d_good, "lint_ok"), true)
	testing.expect(t, sv_str_array_contains(d_good, "commands_found", "./scripts/check.sh"), "should find ./scripts/check.sh")
	testing.expect(t, sv_str_array_contains(d_good, "commands_found", "git"), "should find git on PATH")
	testing.expect(t, !sv_str_array_contains(d_good, "commands_missing", "HOLDER_REV"), "bare prose identifier HOLDER_REV must not be flagged missing")
	testing.expect(t, !sv_str_array_contains(d_good, "commands_missing", "main"), "bare prose identifier main must not be flagged missing")
	testing.expect_value(t, sv_str_array_len(d_good, "commands_missing"), 0)
	testing.expect_value(t, sv_bool(d_good, "verified"), true)
	testing.expect(t, !os.exists(marker), "default run_checks=false must NEVER execute scripts")

	// Verify `checks` returns parsed argv arrays and `checks_digest` matches sha256(raw || 0 || real_proj).
	checks_arr, has_checks := sv_arr(d_good, "checks")
	testing.expect(t, has_checks && len(checks_arr) == 2, fmt.tprintf("expected 2 checks, got %v", checks_arr))
	real_proj := strings.trim_right(fs_real(proj), "/")
	want_digest := skill_verify_checks_digest(good_content, real_proj, context.temp_allocator)
	testing.expect_value(t, sv_str(d_good, "checks_digest"), want_digest)
	_, has_last := sv_obj(d_good, "last_check")
	testing.expect(t, !has_last, "no last_check before any run")

	// Missing relative script skipped when project_root == "" and caught when project_root != "".
	sv_write_skill(t, env.notes, "static-missing",
		"---\nname: static-missing\ndescription: Missing script skill\n---\n\n1. Run `./scripts/does-not-exist.sh` and verify exit 0.\n2. Run `git status` and confirm exit 0.\n\n## Error Recovery\n- Missing script: restore script from git.\n")
	d_no_root := sv_parse_data(t, run_command(Skill_Verify{name = "static-missing", project_root = "", run_checks = false}, {kind = .UI}))
	testing.expect_value(t, sv_str_array_len(d_no_root, "commands_missing"), 0)
	testing.expect_value(t, sv_bool(d_no_root, "verified"), true)

	d_miss := sv_parse_data(t, run_command(Skill_Verify{name = "static-missing", project_root = proj, run_checks = false}, {kind = .UI}))
	testing.expect(t, sv_str_array_contains(d_miss, "commands_missing", "./scripts/does-not-exist.sh"), "missing relative script detected")
	testing.expect_value(t, sv_bool(d_miss, "verified"), false)

	// Symlinked SKILL.md refused fail-closed.
	sym_target := fmt.tprintf("%s/outside.md", env.root)
	_ = os.write_entire_file(sym_target, transmute([]u8)string("---\nname: sym-skill\ndescription: x\n---\n"))
	sym_dir := fmt.tprintf("%s/skills/sym-skill", env.notes)
	os.make_directory_all(sym_dir)
	sym_path := fmt.tprintf("%s/SKILL.md", sym_dir)
	posix.symlink(strings.clone_to_cstring(sym_target, context.temp_allocator), strings.clone_to_cstring(sym_path, context.temp_allocator))
	r_sym := run_command(Skill_Verify{name = "sym-skill"}, {kind = .UI})
	testing.expect(t, !r_sym.ok, "symlinked SKILL.md must be refused")
}

// (d) Preview-confirmed digest enforcement, shared-clone isolation (source repo worktree list &
// dirty state untouched), stale-after-edit invalidation, >64 KiB output drain, concurrency lock,
// and bounded 32-entry cache eviction.
@(test)
skill_verify_shared_clone_confirm_digest_and_invariants :: proc(t: ^testing.T) {
	sync.lock(&sv_test_mu)
	defer sync.unlock(&sv_test_mu)
	context.allocator = runtime.heap_allocator()

	env := sv_env_begin(t, "clone")
	defer sv_env_end(&env)

	repo := fmt.tprintf("%s/repo", env.root)
	sv_init_git_repo(t, repo)

	os.make_directory_all(fmt.tprintf("%s/scripts", repo))
	readme_path := fmt.tprintf("%s/README.md", repo)
	testing.expect(t, os.write_entire_file(readme_path, transmute([]u8)string("committed-v1\n")) == nil)

	ok_script := fmt.tprintf("%s/scripts/ok.sh", repo)
	testing.expect(t, os.write_entire_file(ok_script, transmute([]u8)string("#!/bin/sh\ngrep -q '^committed-v1$' README.md\n")) == nil)
	posix.chmod(strings.clone_to_cstring(ok_script, context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR})

	fail_script := fmt.tprintf("%s/scripts/fail.sh", repo)
	testing.expect(t, os.write_entire_file(fail_script, transmute([]u8)string("#!/bin/sh\nexit 1\n")) == nil)
	posix.chmod(strings.clone_to_cstring(fail_script, context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR})

	// Outputs ~96 KiB (> 64 KiB cap) and exits 0: must drain and pass with output_truncated=true!
	loud_script := fmt.tprintf("%s/scripts/loud.sh", repo)
	testing.expect(t, os.write_entire_file(loud_script, transmute([]u8)string("#!/bin/sh\nhead -c 98304 /dev/zero | tr '\\0' 'A'\nexit 0\n")) == nil)
	posix.chmod(strings.clone_to_cstring(loud_script, context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR})

	slow_script := fmt.tprintf("%s/scripts/slow.sh", repo)
	testing.expect(t, os.write_entire_file(slow_script, transmute([]u8)string("#!/bin/sh\nsleep 0.4\nexit 0\n")) == nil)
	posix.chmod(strings.clone_to_cstring(slow_script, context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR})

	_, aok := git_run(repo, "add", ".")
	testing.expect(t, aok, "git add failed")
	_, cok := git_run(repo, "commit", "-q", "-m", "initial commit")
	testing.expect(t, cok, "git commit failed")

	head_before, hok := git_run(repo, "rev-parse", "HEAD")
	head_before = strings.trim_space(head_before)
	testing.expect(t, hok && head_before != "", "git rev-parse HEAD")

	wt_list_before, wlok0 := git_run(repo, "worktree", "list", "--porcelain")
	testing.expect(t, wlok0, "git worktree list before")

	// Dirty the main repo working tree AND add an untracked file.
	dirty_readme := "dirty-uncommitted-edit\n"
	testing.expect(t, os.write_entire_file(readme_path, transmute([]u8)dirty_readme) == nil)
	untracked_path := fmt.tprintf("%s/untracked.txt", repo)
	testing.expect(t, os.write_entire_file(untracked_path, transmute([]u8)string("keep-me\n")) == nil)

	// 1. Even an agent-authored draft skill works once preview-confirmed (frontmatter gate deleted!),
	//    while missing or stale confirm_digest is strictly refused.
	draft_v1 := "---\nname: draft-confirm\ndescription: Draft skill confirmed by preview\ncreated_by: agent\nstatus: draft\n---\n\n1. Run `./scripts/ok.sh` and verify exit 0.\n2. Run `git status` and confirm clean tree.\n\n## Verify\nverify: `./scripts/ok.sh`\n\n## Error Recovery\n- Script fails: inspect README.md against HEAD.\n"
	sv_write_skill(t, env.notes, "draft-confirm", draft_v1)

	// Missing confirm_digest -> refused.
	r_no_dig := run_command(Skill_Verify{name = "draft-confirm", project_root = repo, run_checks = true}, {kind = .UI})
	testing.expectf(t, !r_no_dig.ok && strings.contains(r_no_dig.error, "skill changed since preview"),
		"missing confirm_digest must be refused, got %v", r_no_dig)

	// Wrong/stale confirm_digest -> refused.
	r_bad_dig := run_command(Skill_Verify{name = "draft-confirm", project_root = repo, run_checks = true, confirm_digest = strings.repeat("0", 64, context.temp_allocator)}, {kind = .UI})
	testing.expectf(t, !r_bad_dig.ok && strings.contains(r_bad_dig.error, "skill changed since preview"),
		"stale confirm_digest must be refused, got %v", r_bad_dig)

	// Fetch preview digest and run with confirm_digest.
	dig_v1, _ := sv_preview_digest(t, "draft-confirm", repo)
	r_run := run_command(Skill_Verify{name = "draft-confirm", project_root = repo, run_checks = true, confirm_digest = dig_v1}, {kind = .UI})
	d_run := sv_parse_data(t, r_run)
	testing.expect_value(t, sv_str(d_run, "status"), "running")
	testing.expect_value(t, sv_str(d_run, "checks_digest"), dig_v1)

	testing.expect(t, skill_verify_wait_for_idle(), "worker thread should finish cleanly")

	// Follow-up static query reports in-memory passed check with matching checks_digest and HEAD sha.
	dig_poll, d_poll := sv_preview_digest(t, "draft-confirm", repo)
	testing.expect_value(t, dig_poll, dig_v1)
	testing.expect_value(t, sv_str(d_poll, "status"), "passed")
	last, has_last := sv_obj(d_poll, "last_check")
	testing.expect(t, has_last, "last_check must be present after worker finishes")
	testing.expect_value(t, sv_str(last, "status"), "passed")
	testing.expect_value(t, sv_str(last, "head"), head_before)
	testing.expect_value(t, sv_bool(last, "output_truncated"), false)
	res_arr, has_res := sv_arr(last, "results")
	testing.expect(t, has_res && len(res_arr) == 1, "last_check.results should have 1 check entry")

	// Temp clone directory MUST be removed after worker finishes.
	last_tmp := skill_verify_get_last_tmp_dir(context.temp_allocator)
	testing.expect(t, last_tmp != "" && !os.exists(last_tmp), "temp shared clone directory must be removed after run")

	// Source repo HEAD, dirty state, untracked file, AND git worktree list must be 100% unchanged!
	head_after, hok2 := git_run(repo, "rev-parse", "HEAD")
	testing.expect(t, hok2 && strings.trim_space(head_after) == head_before, "HEAD must not change")
	got_readme, rerr := os.read_entire_file(readme_path, context.temp_allocator)
	testing.expect(t, rerr == nil && string(got_readme) == dirty_readme, "main repo dirty README.md must stay untouched")
	testing.expect(t, os.exists(untracked_path), "main repo untracked file must stay untouched")
	wt_list_after, wlok1 := git_run(repo, "worktree", "list", "--porcelain")
	testing.expect(t, wlok1 && wt_list_after == wt_list_before, "source repo git worktree list must be unchanged")

	// 2. Edit skill AFTER passing run -> static preview computes a NEW checks_digest and returns
	//    status="idle" with NO stale last_check, and old confirm_digest is refused!
	draft_v2 := strings.concatenate({draft_v1, "\n<!-- edited -->\n"}, context.temp_allocator)
	sv_write_skill(t, env.notes, "draft-confirm", draft_v2)

	dig_v2, d_v2 := sv_preview_digest(t, "draft-confirm", repo)
	testing.expect(t, dig_v2 != dig_v1, "editing skill must change checks_digest")
	testing.expect_value(t, sv_str(d_v2, "status"), "idle")
	_, has_stale_last := sv_obj(d_v2, "last_check")
	testing.expect(t, !has_stale_last, "edited skill must NOT show stale last_check")

	r_stale_run := run_command(Skill_Verify{name = "draft-confirm", project_root = repo, run_checks = true, confirm_digest = dig_v1}, {kind = .UI})
	testing.expectf(t, !r_stale_run.ok && strings.contains(r_stale_run.error, "skill changed since preview"),
		"old confirm_digest after edit must be refused, got %v", r_stale_run)

	// 3. Output > 64 KiB drains cleanly without SIGTERM and records output_truncated=true.
	sv_write_skill(t, env.notes, "clone-loud",
		"---\nname: clone-loud\ndescription: Loud output check\n---\n\n1. Run `./scripts/loud.sh` and verify exit 0.\n2. Run `git status` and confirm exit 0.\n\n## Verify\nverify: `./scripts/loud.sh`\n\n## Error Recovery\n- Non-zero exit: inspect script.\n")
	dig_loud, _ := sv_preview_digest(t, "clone-loud", repo)
	r_loud := run_command(Skill_Verify{name = "clone-loud", project_root = repo, run_checks = true, confirm_digest = dig_loud}, {kind = .UI})
	testing.expect(t, r_loud.ok, r_loud.error)
	testing.expect(t, skill_verify_wait_for_idle(), "loud worker should finish")
	_, d_loud := sv_preview_digest(t, "clone-loud", repo)
	testing.expect_value(t, sv_str(d_loud, "status"), "passed")
	last_loud, has_loud := sv_obj(d_loud, "last_check")
	testing.expect(t, has_loud)
	testing.expect_value(t, sv_bool(last_loud, "output_truncated"), true)

	// 4. Concurrent second run_checks=true refused while a worker is active.
	sv_write_skill(t, env.notes, "clone-slow",
		"---\nname: clone-slow\ndescription: Slow check for concurrency test\n---\n\n1. Run `./scripts/slow.sh` and verify exit 0.\n2. Run `git status` and confirm exit 0.\n\n## Verify\nverify: `./scripts/slow.sh`\n\n## Error Recovery\n- Slow exit: inspect process.\n")
	dig_slow, _ := sv_preview_digest(t, "clone-slow", repo)
	r_slow1 := run_command(Skill_Verify{name = "clone-slow", project_root = repo, run_checks = true, confirm_digest = dig_slow}, {kind = .UI})
	testing.expect(t, r_slow1.ok, r_slow1.error)
	r_busy := run_command(Skill_Verify{name = "clone-loud", project_root = repo, run_checks = true, confirm_digest = dig_loud}, {kind = .UI})
	testing.expect(t, !r_busy.ok && strings.contains(r_busy.error, "already running"), fmt.tprintf("expected busy error, got %v", r_busy))
	testing.expect(t, skill_verify_wait_for_idle(), "slow worker should finish")

	// 5. Failing verify command stores status="failed" in memory and removes temp clone cleanly.
	sv_write_skill(t, env.notes, "clone-fail",
		"---\nname: clone-fail\ndescription: Failing verify check\n---\n\n1. Run `./scripts/fail.sh` and verify exit 0.\n2. Run `git status` and confirm clean tree.\n\n## Verify\nverify: `./scripts/fail.sh`\n\n## Error Recovery\n- Exit 1: inspect failing check logs.\n")
	dig_fail, _ := sv_preview_digest(t, "clone-fail", repo)
	r_fail := run_command(Skill_Verify{name = "clone-fail", project_root = repo, run_checks = true, confirm_digest = dig_fail}, {kind = .UI})
	testing.expect(t, r_fail.ok, r_fail.error)
	testing.expect(t, skill_verify_wait_for_idle(), "fail worker should finish")
	_, d_fail := sv_preview_digest(t, "clone-fail", repo)
	testing.expect_value(t, sv_str(d_fail, "status"), "failed")
	testing.expect_value(t, sv_bool(d_fail, "verified"), false)
	last_fail, has_fail := sv_obj(d_fail, "last_check")
	testing.expect(t, has_fail)
	testing.expect_value(t, sv_str(last_fail, "status"), "failed")

	fail_tmp := skill_verify_get_last_tmp_dir(context.temp_allocator)
	testing.expect(t, fail_tmp != "" && !os.exists(fail_tmp), "temp clone must be removed even on failing check")

	wt_list_after2, wlok2 := git_run(repo, "worktree", "list", "--porcelain")
	testing.expect(t, wlok2 && wt_list_after2 == wt_list_before, "source repo git worktree list unchanged after failing check")

	// 6. Verify detached HEAD source repo also works with shared clone.
	_, dok := git_run(repo, "checkout", "-q", "--detach", head_before)
	testing.expect(t, dok, "detach HEAD in test repo")
	sv_write_skill(t, env.notes, "clone-detached",
		"---\nname: clone-detached\ndescription: Detached HEAD check\n---\n\n1. Run `./scripts/ok.sh` and verify exit 0.\n2. Run `git status` and confirm exit 0.\n\n## Verify\nverify: `./scripts/ok.sh`\n\n## Error Recovery\n- Failure: inspect script.\n")
	dig_det, _ := sv_preview_digest(t, "clone-detached", repo)
	r_det := run_command(Skill_Verify{name = "clone-detached", project_root = repo, run_checks = true, confirm_digest = dig_det}, {kind = .UI})
	testing.expect(t, r_det.ok, r_det.error)
	testing.expect(t, skill_verify_wait_for_idle(), "detached HEAD worker should finish")
	_, d_det := sv_preview_digest(t, "clone-detached", repo)
	testing.expect_value(t, sv_str(d_det, "status"), "passed")

	// 7. Bounded 32-entry in-memory cache evicts oldest entries.
	skill_verify_cache_clear()
	for i in 0 ..< 40 {
		d := fmt.tprintf("digest-%02d", i)
		skill_verify_cache_put(d, Skill_Verify_Record{status = .Passed, head = head_before, checked_at = i64(i)})
	}
	testing.expect_value(t, skill_verify_cache_len(), SKILL_VERIFY_CACHE_MAX)
}

// (e) skill_verify_shutdown() during a long-running `./script` kills the child process group and
// waits for the worker's `defer os.remove_all(tmp_dir)` to delete the temp clone directory.
@(test)
skill_verify_shutdown_kills_child_and_cleans_tmp_clone :: proc(t: ^testing.T) {
	sync.lock(&sv_test_mu)
	defer sync.unlock(&sv_test_mu)
	context.allocator = runtime.heap_allocator()

	env := sv_env_begin(t, "shutdown")
	defer sv_env_end(&env)

	repo := fmt.tprintf("%s/repo", env.root)
	sv_init_git_repo(t, repo)

	os.make_directory_all(fmt.tprintf("%s/scripts", repo))
	hang_script := fmt.tprintf("%s/scripts/hang.sh", repo)
	// Signal `.started` inside the temp clone once hang.sh is running (after rev-parse/clone/checkout),
	// then spawn a background child in the same process group and wait so we deterministically verify
	// process-group termination (-pgid) and temp clone removal.
	testing.expect(t, os.write_entire_file(hang_script, transmute([]u8)string("#!/bin/sh\ntouch .started\nsleep 30 &\nwait\n")) == nil)
	posix.chmod(strings.clone_to_cstring(hang_script, context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR})

	_, aok := git_run(repo, "add", ".")
	testing.expect(t, aok, "git add failed")
	_, cok := git_run(repo, "commit", "-q", "-m", "add hang script")
	testing.expect(t, cok, "git commit failed")

	sv_write_skill(t, env.notes, "hang-skill",
		"---\nname: hang-skill\ndescription: Long running script for shutdown test\n---\n\n1. Run `./scripts/hang.sh` and verify exit 0.\n2. Run `git status` and confirm exit 0.\n\n## Verify\nverify: `./scripts/hang.sh`\n\n## Error Recovery\n- Timeout: inspect process group.\n")

	dig, _ := sv_preview_digest(t, "hang-skill", repo)
	r := run_command(Skill_Verify{name = "hang-skill", project_root = repo, run_checks = true, confirm_digest = dig}, {kind = .UI})
	testing.expect(t, r.ok, r.error)

	// Wait until the worker has cloned, checked out, and started hang.sh in its own process group.
	deadline := time.tick_add(time.tick_now(), 5 * time.Second)
	pgid: posix.pid_t
	tmp_dir := ""
	for time.tick_now()._nsec < deadline._nsec {
		td := skill_verify_get_last_tmp_dir(context.temp_allocator)
		p := skill_verify_active_child_pgid()
		if td != "" && p > 0 && os.exists(fmt.tprintf("%s/.started", td)) {
			tmp_dir = td
			pgid = p
			break
		}
		time.sleep(20 * time.Millisecond)
	}
	testing.expect(t, pgid > 0, "expected active child pgid while hang script is running")
	testing.expect(t, tmp_dir != "" && os.exists(tmp_dir), "expected temp clone dir to exist while running")

	// Shutdown must kill the process group and wait until tmp_dir is removed.
	skill_verify_shutdown()

	testing.expect(t, !skill_verify_is_running(), "skill_verify must be idle after shutdown")
	testing.expect(t, !os.exists(tmp_dir), fmt.tprintf("temp clone dir %q must be removed by shutdown", tmp_dir))

	// Process group must be dead (signal 0 fails); allow brief reap time for killed grandchildren.
	if pgid > 0 {
		alive := true
		kill_deadline := time.tick_add(time.tick_now(), 2 * time.Second)
		for {
			alive = posix.kill(-pgid, posix.Signal(0)) == .OK
			if !alive || time.tick_now()._nsec >= kill_deadline._nsec do break
			time.sleep(10 * time.Millisecond)
		}
		testing.expect(t, !alive, fmt.tprintf("child process group -%d must be terminated after shutdown", pgid))
	}
}

// (f) HEAD movement invalidation (zero-subprocess HEAD peek across loose ref, packed-refs,
// detached HEAD, and linked worktree) + bounded redacted diagnostic output + lingering grandchild.
@(test)
skill_verify_head_staleness_diag_output_and_grandchild :: proc(t: ^testing.T) {
	sync.lock(&sv_test_mu)
	defer sync.unlock(&sv_test_mu)
	context.allocator = runtime.heap_allocator()

	env := sv_env_begin(t, "p2-polish")
	defer sv_env_end(&env)

	repo := fmt.tprintf("%s/repo", env.root)
	sv_init_git_repo(t, repo)

	os.make_directory_all(fmt.tprintf("%s/scripts", repo))
	testing.expect(t, os.write_entire_file(fmt.tprintf("%s/README.md", repo), transmute([]u8)string("v1\n")) == nil)

	ok_script := fmt.tprintf("%s/scripts/ok.sh", repo)
	testing.expect(t, os.write_entire_file(ok_script, transmute([]u8)string("#!/bin/sh\nexit 0\n")) == nil)
	posix.chmod(strings.clone_to_cstring(ok_script, context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR})

	// Failing script that prints a diagnostic error AND a secret token (must be redacted!).
	diag_fail := fmt.tprintf("%s/scripts/diag_fail.sh", repo)
	testing.expect(t, os.write_entire_file(diag_fail, transmute([]u8)string(
		"#!/bin/sh\necho 'assertion failed: expected 42 got 0'\necho 'leaked token: ghp_1234567890abcdefghijklmnopqrstuvwxyz1234'\nexit 1\n",
	)) == nil)
	posix.chmod(strings.clone_to_cstring(diag_fail, context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR})

	// Script that spawns a lingering grandchild holding stdout open and exits 0 immediately.
	grandchild := fmt.tprintf("%s/scripts/grandchild.sh", repo)
	testing.expect(t, os.write_entire_file(grandchild, transmute([]u8)string("#!/bin/sh\nsleep 30 &\necho 'parent-done'\nexit 0\n")) == nil)
	posix.chmod(strings.clone_to_cstring(grandchild, context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR})

	_, aok := git_run(repo, "add", ".")
	testing.expect(t, aok, "git add failed")
	_, cok := git_run(repo, "commit", "-q", "-m", "commit A")
	testing.expect(t, cok, "git commit A failed")

	head_a_raw, hok_a := git_run(repo, "rev-parse", "HEAD")
	head_a := strings.trim_space(head_a_raw)
	testing.expect(t, hok_a && head_a != "", "rev-parse commit A")
	real_repo := strings.trim_right(fs_real(repo), "/")

	// Verify pure-file zero-subprocess HEAD peek on loose ref.
	testing.expect_value(t, skill_verify_peek_head_sha(real_repo, context.temp_allocator), head_a)

	// 1. Verify passes at commit A -> static preview returns status="passed", verified=true.
	sv_write_skill(t, env.notes, "head-stale",
		"---\nname: head-stale\ndescription: Verify HEAD staleness\n---\n\n1. Run `./scripts/ok.sh` and verify exit 0.\n2. Run `git status` and confirm exit 0.\n\n## Verify\nverify: `./scripts/ok.sh`\n\n## Error Recovery\n- Failure: inspect script.\n")
	dig_a, _ := sv_preview_digest(t, "head-stale", repo)
	r_run_a := run_command(Skill_Verify{name = "head-stale", project_root = repo, run_checks = true, confirm_digest = dig_a}, {kind = .UI})
	testing.expect(t, r_run_a.ok, r_run_a.error)
	testing.expect(t, skill_verify_wait_for_idle(), "commit A verification should finish")

	_, d_at_a := sv_preview_digest(t, "head-stale", repo)
	testing.expect_value(t, sv_str(d_at_a, "status"), "passed")
	testing.expect_value(t, sv_bool(d_at_a, "verified"), true)
	last_a, has_last_a := sv_obj(d_at_a, "last_check")
	testing.expect(t, has_last_a && sv_str(last_a, "head") == head_a, "last_check.head must match commit A")

	// 2. Make commit B -> static preview MUST invalidate passed status (status="idle", verified=false, no last_check).
	testing.expect(t, os.write_entire_file(fmt.tprintf("%s/README.md", repo), transmute([]u8)string("v2\n")) == nil)
	_, aok2 := git_run(repo, "add", "README.md")
	testing.expect(t, aok2, "git add commit B")
	_, cok2 := git_run(repo, "commit", "-q", "-m", "commit B")
	testing.expect(t, cok2, "git commit B")
	head_b_raw, hok_b := git_run(repo, "rev-parse", "HEAD")
	head_b := strings.trim_space(head_b_raw)
	testing.expect(t, hok_b && head_b != "" && head_b != head_a, "rev-parse commit B")
	testing.expect_value(t, skill_verify_peek_head_sha(real_repo, context.temp_allocator), head_b)

	dig_b, d_at_b := sv_preview_digest(t, "head-stale", repo)
	testing.expect_value(t, dig_b, dig_a)
	testing.expect_value(t, sv_str(d_at_b, "status"), "idle")
	testing.expect_value(t, sv_bool(d_at_b, "verified"), false)
	_, has_stale_b := sv_obj(d_at_b, "last_check")
	testing.expect(t, !has_stale_b, "HEAD movement must omit stale last_check")

	// 3. Test packed-refs and linked worktree HEAD peek (zero subprocesses).
	_, pok := git_run(repo, "pack-refs", "--all", "--prune")
	testing.expect(t, pok, "git pack-refs")
	testing.expect_value(t, skill_verify_peek_head_sha(real_repo, context.temp_allocator), head_b)

	linked_wt := fmt.tprintf("%s/linked-wt", env.root)
	_, wtok := git_run(repo, "worktree", "add", "-q", "--detach", linked_wt, head_a)
	testing.expect(t, wtok, "git worktree add linked")
	defer {
		_, _ = git_run(repo, "worktree", "remove", "--force", linked_wt)
	}
	real_linked := strings.trim_right(fs_real(linked_wt), "/")
	testing.expect_value(t, skill_verify_peek_head_sha(real_linked, context.temp_allocator), head_a)

	// 4. Failing check returns bounded, secret-redacted diagnostic `output` in last_check.results[0].
	sv_write_skill(t, env.notes, "diag-fail",
		"---\nname: diag-fail\ndescription: Diagnostic failure check\n---\n\n1. Run `./scripts/diag_fail.sh` and verify exit 0.\n2. Run `git status` and confirm exit 0.\n\n## Verify\nverify: `./scripts/diag_fail.sh`\n\n## Error Recovery\n- Failure: inspect assertion.\n")
	dig_df, _ := sv_preview_digest(t, "diag-fail", repo)
	r_df := run_command(Skill_Verify{name = "diag-fail", project_root = repo, run_checks = true, confirm_digest = dig_df}, {kind = .UI})
	testing.expect(t, r_df.ok, r_df.error)
	testing.expect(t, skill_verify_wait_for_idle(), "diag-fail worker should finish")

	_, d_df := sv_preview_digest(t, "diag-fail", repo)
	testing.expect_value(t, sv_str(d_df, "status"), "failed")
	last_df, has_df := sv_obj(d_df, "last_check")
	testing.expect(t, has_df, "last_check present for failed run")
	res_df, has_res_df := sv_arr(last_df, "results")
	testing.expect(t, has_res_df && len(res_df) == 1, "results has 1 entry")
	if len(res_df) == 1 {
		r0, ok0 := res_df[0].(json.Object)
		testing.expect(t, ok0, "result entry is object")
		out0 := sv_str(r0, "output")
		testing.expect(t, strings.contains(out0, "assertion failed: expected 42 got 0"), fmt.tprintf("expected diagnostic text in output, got %q", out0))
		testing.expect(t, !strings.contains(out0, "ghp_1234567890"), fmt.tprintf("secret must be redacted from diagnostic output, got %q", out0))
		testing.expect(t, len(out0) <= SKILL_VERIFY_DIAG_OUTPUT_CAP, "diagnostic output must be bounded to 4 KiB")
	}

	// 5. UTF-8 boundary-safe tail truncation at 4 KiB.
	big_utf8 := strings.concatenate({strings.repeat("✓", 2000, context.temp_allocator), "TAIL_OK"}, context.temp_allocator)
	diag_tail, diag_trunc := skill_verify_format_diag_output(big_utf8, context.temp_allocator)
	testing.expect(t, diag_trunc, "6007-byte output must be truncated")
	testing.expect(t, len(diag_tail) <= SKILL_VERIFY_DIAG_OUTPUT_CAP, "tail must fit 4 KiB cap")
	testing.expect(t, strings.has_suffix(diag_tail, "TAIL_OK"), "tail must preserve end of diagnostic output")
	testing.expect(t, (diag_tail[0] & 0xC0) != 0x80, "tail must start on a UTF-8 rune boundary")

	// 6. Lingering grandchild holding stdout open: direct child exits immediately, process group
	//    is killed BEFORE waitpid reaps direct child, and check completes promptly.
	sv_write_skill(t, env.notes, "grandchild-ok",
		"---\nname: grandchild-ok\ndescription: Grandchild cleanup check\n---\n\n1. Run `./scripts/grandchild.sh` and verify exit 0.\n2. Run `git status` and confirm exit 0.\n\n## Verify\nverify: `./scripts/grandchild.sh`\n\n## Error Recovery\n- Failure: inspect process group.\n")
	dig_gc, _ := sv_preview_digest(t, "grandchild-ok", repo)
	t0 := time.tick_now()
	r_gc := run_command(Skill_Verify{name = "grandchild-ok", project_root = repo, run_checks = true, confirm_digest = dig_gc}, {kind = .UI})
	testing.expect(t, r_gc.ok, r_gc.error)
	testing.expect(t, skill_verify_wait_for_idle(5 * time.Second), "grandchild check must finish promptly without hanging for 30s")
	elapsed := time.tick_since(t0)
	testing.expectf(t, elapsed < 5 * time.Second, "grandchild check took too long (%v)", elapsed)
	_, d_gc := sv_preview_digest(t, "grandchild-ok", repo)
	testing.expect_value(t, sv_str(d_gc, "status"), "passed")
}
