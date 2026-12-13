package core

// Tests for Loop v4 Service-Enforced Phone Merge Engine (loop_phone_merge.odin):
//   - Protected-path policy matrix (case/path/traversal/symlink/credential/holder/workflow/agent files)
//   - Eligible registered local repo resolution (real offline git repos, remote/missing/temp/ambiguous refusals)
//   - Full p4r2 67+ decision-gate matrix against real loop_findings.odin (including moved-base after preview,
//     refreshed preview -> single confirm -> repeat refused, rollback/revert preview, >400 lines, overflow,
//     cross-repo PR spoofing, fork PR, incomplete files/checks, non-distinct reviewer)
//   - Durable 0600 one-use merge intent lifecycle: write-before-merge proof, cold-restart replay refusal,
//     ambiguous merge crash leaving spent pending intent non-retryable, pre-merge refusal, live drift at confirm,
//     and unauthorized caller roles (Agent/Mod/Job/Control/Script/Internal/None) refused
//   - Pure GitHub JSON probe parser & allowlisted gh env verification (zero network calls)

import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

@(private = "file")
LPM_NOW :: i64(1765500000)

@(private = "file")
lpm_sha :: proc(ch: string) -> string {
	return strings.repeat(ch, 40, context.temp_allocator)
}

@(private = "file")
lpm_setup :: proc(t: ^testing.T) -> string {
	dir := tk_dir(t, "lpm")
	tk_home(t, dir)
	loop_store_reset_for_test()
	loop_merge_store_reset_for_test()
	loop_fix_lanes_reset_for_test()
	testing.cleanup(t, proc(_: rawptr) {
		loop_merge_store_reset_for_test()
		loop_fix_lanes_reset_for_test()
		loop_store_reset_for_test()
		loop_now_for_test = 0
	}, nil)
	loop_now_for_test = LPM_NOW
	return dir
}

// Creates a real offline git repository in a temp directory with an initial commit and origin remote.
@(private = "file")
lpm_make_git_repo :: proc(t: ^testing.T, parent, name, origin_url: string) -> (cwd: string, head_sha: string) {
	cwd = fmt.tprintf("%s/%s", parent, name)
	testing.expect(t, os.make_directory_all(cwd) == nil, "mkdir repo")
	_, ok1 := git_run(cwd, "init", "-b", "main")
	if !ok1 {
		_, ok1 = git_run(cwd, "init")
		testing.expect(t, ok1, "git init")
		_, _ = git_run(cwd, "checkout", "-b", "main")
	}
	_, ok2 := git_run(cwd, "config", "user.email", "test@example.com")
	_, ok3 := git_run(cwd, "config", "user.name", "Test User")
	testing.expect(t, ok2 && ok3, "git config")
	testing.expect(t, tk_write(fmt.tprintf("%s/src/app.odin", cwd), "package app\n"), "seed file")
	_, ok4 := git_run(cwd, "add", ".")
	_, ok5 := git_run(cwd, "commit", "-m", "initial")
	testing.expect(t, ok4 && ok5, "git commit")
	if origin_url != "" {
		_, ok6 := git_run(cwd, "remote", "add", "origin", origin_url)
		testing.expect(t, ok6, "git remote add origin")
		_, ok6b := git_run(cwd, "symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main")
		testing.expect(t, ok6b, "git symbolic-ref origin/HEAD")
	}
	out, ok7 := git_run(cwd, "rev-parse", "HEAD")
	testing.expect(t, ok7, "git rev-parse HEAD")
	return fs_real(cwd), strings.to_lower(strings.trim_space(out), context.temp_allocator)
}

@(private = "file")
lpm_finding_bytes :: proc() -> string {
	b, err := os.read_entire_file(loop_findings_path(), context.temp_allocator)
	assert(err == nil && len(b) > 0)
	return string(b)
}

// ---- 1. Protected-path policy matrix ----

@(test)
loop_phone_protected_paths_matrix :: proc(t: ^testing.T) {
	Case :: struct {
		path:      string,
		protected: bool,
		extra:     []string,
	}
	extra_p4 := []string{"protected/"}
	cases := []Case{
		// Safe ordinary code & docs
		{"src/core/loop_findings.odin", false, nil},
		{"src/core/tokenizer.odin", false, nil},
		{"web/src/components/Deck.tsx", false, nil},
		{"docs/GUIDE.md", false, nil},
		{"README.md", false, nil},
		{"./src/one", false, extra_p4},
		{"src//two", false, extra_p4},

		// .git / .github / agent harness dirs (case & prefix variants)
		{".git", true, nil},
		{".git/config", true, nil},
		{".git/hooks/pre-commit", true, nil},
		{".github/workflows/ci.yml", true, nil},
		{".GITHUB/WORKFLOWS/RELEASE.YML", true, nil},
		{"./.github/CODEOWNERS", true, nil},
		{".github\\workflows\\ci.yml", true, nil},
		{".pi/settings.json", true, nil},
		{"sub/.pi/extensions/x.ts", true, nil},
		{".claude/settings.json", true, nil},
		{".codex/config.toml", true, nil},
		{".copilot/config.json", true, nil},
		{".deckhand/config.json", true, nil},

		// Agent instruction files at root and nested
		{"AGENTS.md", true, nil},
		{"agents.md", true, nil},
		{"CLAUDE.md", true, nil},
		{"sub/pkg/AGENTS.md", true, nil},
		{"sub/pkg/CLAUDE.md", true, nil},
		{"docs/nested/CODEX.md", true, nil},
		{"USER.md", true, nil},
		{"MEMORY.md", true, nil},
		{".gitmodules", true, nil},
		{".gitattributes", true, nil},

		// Shell rc & startup files
		{".bashrc", true, nil},
		{".bash_profile", true, nil},
		{".zshrc", true, nil},
		{".zprofile", true, nil},
		{".profile", true, nil},
		{"dots/.zshrc", true, nil},
		{"fish/config.fish", true, nil},

		// Deckhand jobs / atlas / holder / trust / release / released API schema
		{"jobs/daily.md", true, nil},
		{"atlas/cases.json", true, nil},
		{"src/holder/keeper.odin", true, nil},
		{"src/holderwire/proto.odin", true, nil},
		{"src/trust/check.odin", true, nil},
		{"SRC/HOLDER/MAIN.ODIN", true, nil},
		{"schema/released-v1.json", true, nil},
		{"scripts/release.sh", true, nil},
		{"scripts/sign.sh", true, nil},
		{"scripts/entitlements/app.plist", true, nil},

		// Credentials, env files & secrets
		{".env", true, nil},
		{".env.local", true, nil},
		{".env.production", true, nil},
		{".envrc", true, nil},
		{"config/.ENV.staging", true, nil},
		{"auth.json", true, nil},
		{"credentials.json", true, nil},
		{".claude.json", true, nil},
		{".claude.json.backup", true, nil},
		{"keys/id_ed25519", true, nil},
		{"tls/server.pem", true, nil},
		{"tls/private.key", true, nil},
		{".ssh/config", true, nil},
		{".aws/credentials", true, nil},
		{"secrets/db.yaml", true, nil},

		// Traversal, absolute, tilde, drive, empty, control chars
		{"", true, nil},
		{"   ", true, nil},
		{"..", true, nil},
		{"../outside.odin", true, nil},
		{"src/../protected/one", true, extra_p4},
		{"src/../src/ok.odin", true, nil},
		{"/etc/passwd", true, nil},
		{"~/.zshrc", true, nil},
		{"C:/secret.txt", true, nil},
		{"src/a\nb.odin", true, nil},
		{"src/a\x00b.odin", true, nil},

		// Repo-specific extra protected prefix
		{"protected/one", true, extra_p4},
		{"PROTECTED/sub/two", true, extra_p4},
	}

	safe_hits, prot_hits := 0, 0
	for tc in cases {
		got, why := loop_path_protected(tc.path, tc.extra)
		testing.expectf(t, got == tc.protected, "path %q: got protected=%v (%s), want %v", tc.path, got, why, tc.protected)
		if got do prot_hits += 1
		else do safe_hits += 1
	}
	testing.expect(t, safe_hits > 0 && prot_hits > 0, "sometimes: both safe and protected paths witnessed")

	// Symlink check via loop_pr_paths_check against a real checkout dir.
	root := tk_dir(t, "lpm-sym")
	testing.expect(t, tk_write(fmt.tprintf("%s/src/good.odin", root), "package x\n"), "write good")
	outside := tk_dir(t, "lpm-out")
	testing.expect(t, tk_write(fmt.tprintf("%s/secret.txt", outside), "nope\n"), "write outside")
	sym_escape := fmt.tprintf("%s/src/link.odin", root)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(fmt.tprintf("%s/secret.txt", outside), context.temp_allocator), strings.clone_to_cstring(sym_escape, context.temp_allocator)) == .OK, "symlink")

	off := loop_pr_paths_check([]string{"src/good.odin", "src/link.odin", ".github/workflows/ci.yml"}, nil, root)
	testing.expect_value(t, len(off), 2)
	testing.expect_value(t, off[0], "src/link.odin")
	testing.expect_value(t, off[1], ".github/workflows/ci.yml")

	// Ancestor symlinked directory with non-existent leaf file MUST be caught by ancestor lstat walk!
	sym_dir := fmt.tprintf("%s/src/linked_dir", root)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(outside, context.temp_allocator), strings.clone_to_cstring(sym_dir, context.temp_allocator)) == .OK, "symlink dir")
	off_anc := loop_pr_paths_check([]string{"src/linked_dir/brand_new_file.odin"}, nil, root)
	testing.expect_value(t, len(off_anc), 1)

	// Unresolvable checkout_root MUST fail closed (mark all files offending)!
	off_badroot := loop_pr_paths_check([]string{"src/good.odin"}, nil, fmt.tprintf("%s/nonexistent-root-dir", root))
	testing.expect_value(t, len(off_badroot), 1)
}

// ---- 2. Eligible Registered Repo Resolution ----

@(test)
loop_phone_repo_resolution :: proc(t: ^testing.T) {
	base := lpm_setup(t)
	repo1, _ := lpm_make_git_repo(t, base, "alpha", "https://github.com/Acme/Alpha.git")
	repo2, _ := lpm_make_git_repo(t, base, "beta", "git@github.com:Acme/Beta.git")
	repo3, _ := lpm_make_git_repo(t, base, "gamma", "ssh://git@github.com/Acme/Gamma.git")
	repo_gitlab, _ := lpm_make_git_repo(t, base, "glab", "https://gitlab.com/acme/glab.git")
	repo_dup, _ := lpm_make_git_repo(t, base, "alpha-dup", "https://github.com/Other/Alpha.git")

	// Non-git folder & forged .git symlink folder
	nongit := fmt.tprintf("%s/nongit", base)
	testing.expect(t, os.make_directory_all(nongit) == nil, "mkdir nongit")
	forged := fmt.tprintf("%s/forged", base)
	testing.expect(t, os.make_directory_all(forged) == nil, "mkdir forged")
	testing.expect(t, posix.symlink(
		strings.clone_to_cstring(fmt.tprintf("%s/.git", repo1), context.temp_allocator),
		strings.clone_to_cstring(fmt.tprintf("%s/.git", forged), context.temp_allocator),
	) == .OK, "forged .git symlink")

	projects := []Project{
		{id = 1, group = .Projects, machine = 0, name = "alpha", cwd = repo1},
		{id = 2, group = .Projects, machine = 0, name = "beta", cwd = repo2},
		{id = 3, group = .Projects, machine = 0, name = "gamma", cwd = repo3},
		{id = 4, group = .Projects, machine = 1, name = "remote-repo", cwd = repo1},
		{id = (u64(1) << MACHINE_ID_SHIFT) | 5, group = .Projects, machine = 0, name = "remote-id-repo", cwd = repo1},
		{id = 6, group = .Projects, machine = 0, name = "missing-repo", cwd = repo1, missing = true},
		{id = 7, group = .Projects, machine = 0, name = "temp-repo", cwd = repo1, temp = true},
		{id = 8, group = .Chats, machine = 0, name = "chats-repo", cwd = repo1},
		{id = 9, group = .Projects, machine = 0, name = "nongit", cwd = nongit},
		{id = 10, group = .Projects, machine = 0, name = "forged", cwd = forged},
		{id = 11, group = .Projects, machine = 0, name = "glab", cwd = repo_gitlab},
	}

	// Valid resolutions (HTTPS, SSH SCP-style, ssh://, short name & exact owner/repo)
	r1, e1 := loop_repo_resolve("acme/alpha", projects)
	testing.expectf(t, e1 == "" && r1.owner_repo == "acme/alpha" && r1.project_id == 1 && r1.common_dir != "", "r1: %s", e1)

	r2, e2 := loop_repo_resolve("beta", projects)
	testing.expectf(t, e2 == "" && r2.owner_repo == "acme/beta" && r2.project_id == 2, "r2: %s", e2)

	r3, e3 := loop_repo_resolve("ACME/GAMMA", projects)
	testing.expectf(t, e3 == "" && r3.owner_repo == "acme/gamma" && r3.project_id == 3, "r3: %s", e3)

	// Refusals with Continue on Mac
	bad_keys := []string{"", "unregistered", "acme/nope", "remote-repo", "remote-id-repo", "missing-repo", "temp-repo", "chats-repo", "nongit", "forged", "glab", "../alpha"}
	for k in bad_keys {
		_, err := loop_repo_resolve(k, projects)
		testing.expectf(t, err != "" && strings.has_prefix(err, "Continue on Mac:"), "expected refusal for %q, got %q", k, err)
	}

	// Ambiguous short name matching two distinct repos must fail closed (and must not leak on heap allocator).
	ambig_projects := []Project{
		{id = 1, group = .Projects, machine = 0, name = "alpha", cwd = repo1},
		{id = 12, group = .Projects, machine = 0, name = "alpha", cwd = repo_dup},
	}
	_, aerr := loop_repo_resolve("alpha", ambig_projects, nil, context.allocator)
	testing.expectf(t, strings.contains(aerr, "ambiguous"), "expected ambiguous refusal, got %q", aerr)
	// Exact owner/repo disambiguates cleanly.
	r_dis, derr := loop_repo_resolve("other/alpha", ambig_projects)
	testing.expectf(t, derr == "" && r_dis.owner_repo == "other/alpha" && r_dis.project_id == 12, "disambiguate: %s", derr)

	// Remote URL parser rejects credentials-in-URL and non-github hosts.
	_, uok1 := loop_git_remote_owner_repo("https://token@github.com/acme/alpha.git")
	_, uok2 := loop_git_remote_owner_repo("https://github.com/acme/alpha?foo=bar")
	_, uok3 := loop_git_remote_owner_repo("https://evil.com/acme/alpha.git")
	testing.expect(t, !uok1 && !uok2 && !uok3, "bad remote URLs rejected")
}

// ---- 3. Full p4r2 67+ decision-gate matrix against real loop_findings.odin ----

@(test)
loop_phone_p4r2_decision_matrix :: proc(t: ^testing.T) {
	lpm_setup(t)

	id, aerr := loop_finding_add({
		case_id = "case_probe_0123456789ab",
		title   = "Fix retry loop",
		change  = "Guard empty reply before retry",
		repo    = "dummy/project",
		target  = {key = "err:test", version = 1},
	})
	testing.expect_value(t, aerr, "")
	testing.expect_value(t, loop_fix_start(id, 1, false, "user (phone)"), "")

	H := lpm_sha("a")
	B := lpm_sha("b")
	M := lpm_sha("c")
	D := lpm_sha("d")

	pr7 := Fix_PR{
		number     = 7,
		url        = "https://github.com/dummy/project/pull/7",
		head_sha   = H,
		size_known = true,
		additions  = 220,
		deletions  = 180,
		ci         = "success",
		ci_sha     = H,
		review     = "approve",
		review_sha = H,
	}

	def_files := []string{"src/two"}
	def_prev := []string{"src/one"}
	def_extra := []string{"protected/"}
	make_live :: proc(num: int, head, base: string, files, prev, extra: []string) -> Loop_PR_Live_State {
		return {
			owner_repo        = "dummy/project",
			pr_number         = num,
			url               = fmt.tprintf("https://github.com/dummy/project/pull/%d", num),
			state             = "open",
			is_draft          = false,
			mergeable         = true,
			base_ref          = "main",
			base_sha          = base,
			head_sha          = head,
			additions         = 220,
			deletions         = 180,
			size_known        = true,
			files             = files,
			previous_files    = prev,
			files_complete    = true,
			ci_state          = "success",
			ci_sha            = head,
			review_decision   = "approve",
			review_sha        = head,
			reviewer_distinct = true,
			fetched_at        = LPM_NOW,
			head_repo         = "dummy/project",
			expected_base_ref = "main",
			extra_protected   = extra,
		}
	}

	make_preview :: proc(f: Finding, live: Loop_PR_Live_State, tok: string) -> Loop_Merge_Preview {
		a := f.attempts[len(f.attempts) - 1]
		return {
			merge_token = tok,
			finding_id  = f.id,
			finding_v   = f.v,
			attempt_n   = a.n,
			is_revert   = a.revert,
			reverts_sha = a.reverts,
			owner_repo  = "dummy/project",
			pr_number   = live.pr_number,
			pr_url      = live.url,
			base_ref    = live.base_ref,
			base_sha    = live.base_sha,
			head_sha    = live.head_sha,
			additions   = live.additions,
			deletions   = live.deletions,
			review_sha  = live.review_sha,
			ci_sha      = live.ci_sha,
			files_hash  = loop_files_manifest_hash(live.files, live.previous_files),
			issued_at   = LPM_NOW,
			expires_at  = LPM_NOW + LOOP_MERGE_PREVIEW_TTL,
			token_spent = false,
		}
	}

	counts: [Loop_Merge_Outcome]int
	trials := 0

	// Verifies both pure decision outcome AND unchanged loop_findings store bytes/version.
	trial :: proc(
		t: ^testing.T,
		counts: ^[Loop_Merge_Outcome]int,
		trials: ^int,
		name, id: string,
		repo_ok: bool,
		live: Loop_PR_Live_State,
		now: i64,
		pv: ^Loop_Merge_Preview,
		want: Loop_Merge_Outcome,
		want_fresh_ok := false,
		exp_or := "dummy/project",
	) {
		trials^ += 1
		ver0 := loop_findings_version()
		raw0 := lpm_finding_bytes()
		f0, ok := loop_finding_get(id)
		testing.expectf(t, ok, "%s: finding missing", name)

		// Exercise fresh gate independently so prompt binding can never mask a stale/broken live gate.
		fresh := loop_merge_evaluate(f0, repo_ok, live, now, nil, exp_or)
		testing.expectf(t, (fresh.outcome == .Preview_Ready) == want_fresh_ok, "%s: fresh gate got %v (%s), want preview_ready=%v", name, fresh.outcome, fresh.reason, want_fresh_ok)

		g := loop_merge_evaluate(f0, repo_ok, live, now, pv, exp_or)
		testing.expectf(t, g.outcome == want, "%s: got %v (%s), want %v", name, g.outcome, g.reason, want)
		if g.outcome == .Continue_On_Mac {
			testing.expectf(t, g.reason != "", "%s: Continue_On_Mac must provide reason", name)
		}
		counts[g.outcome] += 1

		f1, _ := loop_finding_get(id)
		testing.expectf(t, loop_findings_version() == ver0 && lpm_finding_bytes() == raw0 && json_store_encode(f0) == json_store_encode(f1), "%s mutated findings store", name)
		testing.expect_value(t, loop_findings_check(), "")
	}

	live := make_live(7, H, B, def_files, def_prev, def_extra)

	// 1. Fix-it-only (no PR recorded yet)
	trial(t, &counts, &trials, "Fix-it-only-no-PR", id, true, live, LPM_NOW, nil, .Continue_On_Mac, false)

	// Record PR #7 (400 lines) -> preview ready
	testing.expect_value(t, loop_fix_pr(id, 2, pr7, "synthetic"), "")
	f, _ := loop_finding_get(id)
	testing.expect(t, loop_fix_status(f) == .Fixing && loop_fix_merge_ready(f) == "", "ready at 400 lines")

	trial(t, &counts, &trials, "preview-400", id, true, live, LPM_NOW, nil, .Preview_Ready, true)
	shown := make_preview(f, live, "0123456789abcdef")

	// Preview & freshness edge cases
	bad_pv := Loop_Merge_Preview{}
	trial(t, &counts, &trials, "empty-preview-ref", id, true, live, LPM_NOW, &bad_pv, .Continue_On_Mac, true)
	spent_pv := shown; spent_pv.token_spent = true
	trial(t, &counts, &trials, "spent-token", id, true, live, LPM_NOW, &spent_pv, .Continue_On_Mac, true)
	exp_pv := shown; exp_pv.expires_at = LPM_NOW - 1
	trial(t, &counts, &trials, "expired-preview", id, true, live, LPM_NOW, &exp_pv, .Continue_On_Mac, true)
	wrong_id_pv := shown; wrong_id_pv.finding_id = "f_123456789abc"
	trial(t, &counts, &trials, "wrong-finding-id", id, true, live, LPM_NOW, &wrong_id_pv, .Continue_On_Mac, true)
	wrong_v_pv := shown; wrong_v_pv.finding_v = 99
	trial(t, &counts, &trials, "wrong-finding-v", id, true, live, LPM_NOW, &wrong_v_pv, .Continue_On_Mac, true)
	wrong_att_pv := shown; wrong_att_pv.attempt_n = 2
	trial(t, &counts, &trials, "wrong-attempt-n", id, true, live, LPM_NOW, &wrong_att_pv, .Continue_On_Mac, true)
	wrong_rev_pv := shown; wrong_rev_pv.is_revert = true; wrong_rev_pv.reverts_sha = M
	trial(t, &counts, &trials, "wrong-revert-flag", id, true, live, LPM_NOW, &wrong_rev_pv, .Continue_On_Mac, true)

	// Stale / missing / future live probe
	y := live; y.fetched_at = 0
	trial(t, &counts, &trials, "missing-probe", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.fetched_at = LPM_NOW - LOOP_MERGE_PROBE_TTL - 1
	trial(t, &counts, &trials, "stale-probe", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.fetched_at = LPM_NOW + 1
	trial(t, &counts, &trials, "future-probe", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)

	// Repo, PR identity, fork, state, base & head mutations
	trial(t, &counts, &trials, "repo-ineligible", id, false, live, LPM_NOW, &shown, .Continue_On_Mac, false)
	trial(t, &counts, &trials, "expected-repo-mismatch", id, true, live, LPM_NOW, &shown, .Continue_On_Mac, false, "other/project")
	y = live; y.pr_number = 8; y.url = "https://github.com/dummy/project/pull/8"
	trial(t, &counts, &trials, "pr-number-mismatch", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.state = "closed"
	trial(t, &counts, &trials, "pr-closed", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.state = "merged"
	trial(t, &counts, &trials, "pr-merged", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.is_draft = true
	trial(t, &counts, &trials, "pr-draft", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.mergeable = false
	trial(t, &counts, &trials, "pr-unmergeable", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.owner_repo = "other/project"
	trial(t, &counts, &trials, "wrong-owner-repo", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.head_repo = "forker/project"
	trial(t, &counts, &trials, "fork-pr", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.head_repo = ""
	trial(t, &counts, &trials, "deleted-fork-empty-head-repo", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	empty_hash_pv := shown; empty_hash_pv.files_hash = ""
	trial(t, &counts, &trials, "empty-preview-files-hash", id, true, live, LPM_NOW, &empty_hash_pv, .Continue_On_Mac, true)
	y = live; y.head_sha = M; y.ci_sha = M; y.review_sha = M
	trial(t, &counts, &trials, "new-head-all-green", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.base_ref = "other"
	trial(t, &counts, &trials, "retarget-base", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.base_sha = ""
	trial(t, &counts, &trials, "base-unknown", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.base_sha = "deadbeef"
	trial(t, &counts, &trials, "base-short-sha", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	// Base advanced after preview: fresh gate STILL passes, old preview confirm MUST fail!
	y = live; y.base_sha = M
	trial(t, &counts, &trials, "base-advanced", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, true)

	// CI & review mutations
	y = live; y.ci_state = "pending"
	trial(t, &counts, &trials, "ci-pending", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.ci_state = "failure"
	trial(t, &counts, &trials, "ci-failure", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.ci_sha = B
	trial(t, &counts, &trials, "ci-old-sha", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.checks_incomplete = true
	trial(t, &counts, &trials, "checks-incomplete", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.review_sha = B
	trial(t, &counts, &trials, "review-old-sha", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.review_decision = "changes"
	trial(t, &counts, &trials, "changes-requested", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.review_decision = ""
	trial(t, &counts, &trials, "missing-review", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.reviewer_distinct = false
	trial(t, &counts, &trials, "not-independent", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)

	// Diff size mutations (unknown, 401, negative, integer overflow)
	y = live; y.size_known = false
	trial(t, &counts, &trials, "size-unknown", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.deletions = 181
	trial(t, &counts, &trials, "401-lines", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.deletions = -1
	trial(t, &counts, &trials, "negative-deletions", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.additions = max(int); y.deletions = 1
	trial(t, &counts, &trials, "overflow-lines", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)

	// File manifest & protected-path mutations (including rename-out, rename-in, traversal, other-manifest)
	y = live; y.files_complete = false
	trial(t, &counts, &trials, "files-incomplete", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.rename_incomplete = true
	trial(t, &counts, &trials, "rename-incomplete", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.has_symlink = true
	trial(t, &counts, &trials, "has-symlink", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.files = nil
	trial(t, &counts, &trials, "empty-files", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.previous_files = []string{"protected/one"}
	trial(t, &counts, &trials, "rename-out-protected", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.files = []string{"protected/two"}
	trial(t, &counts, &trials, "rename-in-protected", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.files = []string{"src/../protected/one"}
	trial(t, &counts, &trials, "ambiguous-traversal", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.files = []string{".github/workflows/deploy.yml"}
	trial(t, &counts, &trials, "github-workflow-protected", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	y = live; y.files = []string{"src/holder/keeper.odin"}
	trial(t, &counts, &trials, "holder-protected", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, false)
	// Other manifest: fresh gate valid, old preview confirm refused!
	y = live; y.files = []string{"src/three"}
	trial(t, &counts, &trials, "other-manifest", id, true, y, LPM_NOW, &shown, .Continue_On_Mac, true)

	// Cross-repo PR number spoofing: same PR #7 under another owner passes loop_findings' cached gate,
	// MUST be refused by loop_merge_evaluate!
	spoof_pr := pr7
	spoof_pr.url = "https://github.com/other/project/pull/7"
	testing.expect_value(t, loop_fix_pr(id, 3, spoof_pr, "synthetic"), "")
	f, _ = loop_finding_get(id)
	testing.expect_value(t, loop_fix_merge_ready(f), "") // cached gate alone didn't catch owner mismatch
	trial(t, &counts, &trials, "same-number-other-owner", id, true, live, LPM_NOW, &shown, .Continue_On_Mac, false)

	// Restore canonical PR #7 (v becomes 5): old preview bound to v=3 must fail, fresh preview succeeds!
	testing.expect_value(t, loop_fix_pr(id, 4, pr7, "synthetic"), "")
	f, _ = loop_finding_get(id)
	testing.expect_value(t, f.v, u64(5))
	trial(t, &counts, &trials, "old-preview-after-v-bump", id, true, live, LPM_NOW, &shown, .Continue_On_Mac, true)
	trial(t, &counts, &trials, "renewed-preview", id, true, live, LPM_NOW, nil, .Preview_Ready, true)
	shown = make_preview(f, live, "1111222233334444")
	trial(t, &counts, &trials, "initial-explicit-confirm", id, true, live, LPM_NOW, &shown, .Confirm_Allowed, true)
	shown.token_spent = true
	trial(t, &counts, &trials, "first-double-tap-spent", id, true, live, LPM_NOW, &shown, .Continue_On_Mac, true)

	// Attempt 1 failed -> retry Attempt 2 -> ZERO implicit carry even with identical PR bytes!
	testing.expect_value(t, loop_fix_end(id, 5, "failed", "synthetic"), "")
	testing.expect_value(t, loop_fix_start(id, 6, false, "retry"), "")
	trial(t, &counts, &trials, "retry-no-PR", id, true, live, LPM_NOW, nil, .Continue_On_Mac, false)
	testing.expect_value(t, loop_fix_pr(id, 7, pr7, "synthetic"), "")
	f, _ = loop_finding_get(id)
	shown.token_spent = false // even if unspent, old preview is bound to attempt 1 / v=5!
	trial(t, &counts, &trials, "retry-old-preview", id, true, live, LPM_NOW, &shown, .Continue_On_Mac, true)
	trial(t, &counts, &trials, "retry-new-preview", id, true, live, LPM_NOW, nil, .Preview_Ready, true)
	shown2 := make_preview(f, live, "5555666677778888")
	trial(t, &counts, &trials, "retry-new-explicit-400", id, true, live, LPM_NOW, &shown2, .Confirm_Allowed, true)

	// External merge settles attempt 2 -> start explicit Rollback (attempt 3, revert = true, reverts = M).
	testing.expect_value(t, loop_fix_merged(id, 8, H, M, LPM_NOW, "external"), "")
	trial(t, &counts, &trials, "merged-no-replay", id, true, live, LPM_NOW, &shown2, .Continue_On_Mac, false)

	testing.expect_value(t, loop_fix_start(id, 9, true, "explicit rollback"), "")
	trial(t, &counts, &trials, "rollback-no-PR", id, true, live, LPM_NOW, nil, .Continue_On_Mac, false)

	pr8 := Fix_PR{
		number     = 8,
		url        = "https://github.com/dummy/project/pull/8",
		head_sha   = B,
		size_known = true,
		additions  = 180,
		deletions  = 220,
		ci         = "success",
		ci_sha     = B,
		review     = "approve",
		review_sha = B,
	}
	testing.expect_value(t, loop_fix_pr(id, 10, pr8, "synthetic"), "")
	f, _ = loop_finding_get(id)
	testing.expect_value(t, loop_fix_status(f), Fix_Status.Reverting)

	rb_live := make_live(8, B, M, def_files, def_prev, def_extra)
	rb_live.additions, rb_live.deletions = 180, 220

	// Old attempt's preview cannot confirm rollback.
	trial(t, &counts, &trials, "rollback-old-tap", id, true, rb_live, LPM_NOW, &shown2, .Continue_On_Mac, true)
	// Rollback preview succeeds.
	trial(t, &counts, &trials, "rollback-preview", id, true, rb_live, LPM_NOW, nil, .Preview_Ready, true)
	rb_shown := make_preview(f, rb_live, "9999aaaabbbbcccc")
	wrong_target_pv := rb_shown; wrong_target_pv.reverts_sha = H
	trial(t, &counts, &trials, "rollback-wrong-target", id, true, rb_live, LPM_NOW, &wrong_target_pv, .Continue_On_Mac, true)

	// CRITICAL p4r2 R2 check: move ONLY base_sha M -> D after preview!
	// Fresh gate MUST still pass (Preview_Ready), while confirmation against retained rb_shown MUST fail!
	rb_live.base_sha = D
	trial(t, &counts, &trials, "rollback-base-moved", id, true, rb_live, LPM_NOW, &rb_shown, .Continue_On_Mac, true)
	// Refresh preview explicitly on base_sha = D -> confirm ONCE -> repeat refused!
	trial(t, &counts, &trials, "rollback-refreshed-preview", id, true, rb_live, LPM_NOW, nil, .Preview_Ready, true)
	rb_shown2 := make_preview(f, rb_live, "ddddeeeeffff0000")
	trial(t, &counts, &trials, "rollback-new-explicit", id, true, rb_live, LPM_NOW, &rb_shown2, .Confirm_Allowed, true)
	rb_shown2.token_spent = true
	trial(t, &counts, &trials, "rollback-repeat", id, true, rb_live, LPM_NOW, &rb_shown2, .Continue_On_Mac, true)

	// Paired sometimes witnesses across all three gate outcomes.
	testing.expectf(t, trials >= 55, "expected broad matrix coverage, ran %d trials", trials)
	testing.expect(t, counts[.Continue_On_Mac] >= 45, "sometimes: Continue_On_Mac witnessed")
	testing.expect(t, counts[.Preview_Ready] >= 5, "sometimes: Preview_Ready witnessed")
	testing.expect(t, counts[.Confirm_Allowed] >= 3, "sometimes: Confirm_Allowed witnessed")
}

// ---- 4. Durable 0600 One-Use Intent Store, Crash Safety & Caller Authority ----

@(private = "file")
lpm_mock: struct {
	live:                  Loop_PR_Live_State,
	probe_err:             string,
	probe_calls:           int,
	merge_result:          Loop_Merge_Exec_Result,
	merge_calls:           int,
	saw_pending_on_disk:   bool,
	saw_0600_before_merge: bool,
	expected_token:        string,
}

@(private = "file")
lpm_mock_probe :: proc(repo: Loop_Resolved_Repo, pr_number: int, now: i64, allocator := context.temp_allocator) -> (Loop_PR_Live_State, string) {
	lpm_mock.probe_calls += 1
	if lpm_mock.probe_err != "" do return {}, lpm_mock.probe_err
	out := lpm_mock.live
	out.fetched_at = now
	return out, ""
}

@(private = "file")
lpm_mock_merge :: proc(repo: Loop_Resolved_Repo, pr_number: int, head_sha: string, allocator := context.temp_allocator) -> Loop_Merge_Exec_Result {
	lpm_mock.merge_calls += 1
	// Verify durable 0600 write-before-merge!
	p := loop_merge_intents_path()
	st: posix.stat_t
	if posix.lstat(strings.clone_to_cstring(p, context.temp_allocator), &st) == .OK {
		if posix.S_ISREG(st.st_mode) && (u32(transmute(posix._mode_t)st.st_mode) & 0o777) == 0o600 {
			lpm_mock.saw_0600_before_merge = true
		}
	}
	if data, err := os.read_entire_file(p, context.temp_allocator); err == nil {
		txt := string(data)
		if strings.contains(txt, `"state":"pending"`) && strings.contains(txt, `"token_spent":true`) && strings.contains(txt, lpm_mock.expected_token) {
			lpm_mock.saw_pending_on_disk = true
		}
	}
	return lpm_mock.merge_result
}

@(test)
loop_phone_durable_intent_and_authority :: proc(t: ^testing.T) {
	base := lpm_setup(t)
	repo_cwd, _ := lpm_make_git_repo(t, base, "deckhand", "https://github.com/acme/deckhand.git")
	projects := []Project{{id = 1, group = .Projects, machine = 0, name = "deckhand", cwd = repo_cwd}}

	H := lpm_sha("a")
	B := lpm_sha("b")
	M := lpm_sha("c")
	D := lpm_sha("d")

	id, aerr := loop_finding_add({
		case_id = "case_durable_0123456789ab",
		title   = "Fix durable phone merge test",
		change  = "Guard nil pointer",
		repo    = "acme/deckhand",
		target  = {key = "err:nil", version = 1},
	})
	testing.expect_value(t, aerr, "")
	testing.expect_value(t, loop_fix_start(id, 1, false, "user (phone)"), "")
	testing.expect_value(t, loop_fix_pr(id, 2, Fix_PR{
		number     = 42,
		url        = "https://github.com/acme/deckhand/pull/42",
		head_sha   = H,
		size_known = true,
		additions  = 25,
		deletions  = 10,
		ci         = "success",
		ci_sha     = H,
		review     = "approve",
		review_sha = H,
	}, "core"), "")

	lpm_mock = {}
	lpm_mock.live = {
		owner_repo        = "acme/deckhand",
		pr_number         = 42,
		url               = "https://github.com/acme/deckhand/pull/42",
		state             = "open",
		mergeable         = true,
		base_ref          = "main",
		base_sha          = B,
		head_sha          = H,
		additions         = 25,
		deletions         = 10,
		size_known        = true,
		files             = []string{"src/core/foo.odin"},
		files_complete    = true,
		ci_state          = "success",
		ci_sha            = H,
		review_decision   = "approve",
		review_sha        = H,
		reviewer_distinct = true,
		head_repo         = "acme/deckhand",
	}

	phone_owner := Caller{kind = .UI, web = true, web_device = 7}
	mac_owner := Caller{kind = .UI}

	// 1. ALL unauthorized caller roles refused on BOTH preview and confirm (0 merge calls).
	unauthorized := []Caller{
		{kind = .None},
		{kind = .Internal},
		{kind = .Script},
		{kind = .Control},
		{kind = .Control, job_run = 99}, // Job
		{kind = .Panel, tab_id = 3},     // Pi agent
		{kind = .Panel, tab_id = 4, claude = true}, // Claude agent
		{kind = .App},
		{kind = .Tab_Host},
		{kind = .Mod, mod_id = "evil-mod"},
		{kind = .UI, tab_id = 1},        // forged UI with tab_id
		{kind = .UI, job_run = 2},       // forged UI with job_run
	}
	for bad_caller in unauthorized {
		pr := loop_merge_preview_issue(id, 3, bad_caller, lpm_mock_probe, LPM_NOW, projects)
		testing.expect_value(t, pr.gate.outcome, Loop_Merge_Outcome.Continue_On_Mac)
		cr := loop_merge_confirm_execute(id, 3, "0123456789abcdef", bad_caller, lpm_mock_probe, lpm_mock_merge, LPM_NOW, projects)
		testing.expect(t, !cr.ok && cr.gate.outcome == .Continue_On_Mac, "unauthorized confirm refused")
	}
	testing.expect_value(t, lpm_mock.probe_calls, 0)
	testing.expect_value(t, lpm_mock.merge_calls, 0)

	// 2. Preview issued -> live base_sha drifts before confirm -> confirm refused, 0 merge calls, token spent!
	pv1 := loop_merge_preview_issue(id, 3, phone_owner, lpm_mock_probe, LPM_NOW, projects)
	testing.expect_value(t, pv1.gate.outcome, Loop_Merge_Outcome.Preview_Ready)
	testing.expect(t, loop_merge_token_ok(pv1.preview.merge_token), "64-bit hex token")
	when ODIN_TEST do testing.expect_value(t, loop_merge_intents_check(), "")

	lpm_mock.live.base_sha = D
	cf1 := loop_merge_confirm_execute(id, 3, pv1.preview.merge_token, phone_owner, lpm_mock_probe, lpm_mock_merge, LPM_NOW + 5, projects)
	testing.expect(t, !cf1.ok && cf1.gate.outcome == .Continue_On_Mac, "moved-base refused at confirm")
	testing.expect_value(t, lpm_mock.merge_calls, 0)
	it1, has1 := loop_merge_intent_get(pv1.preview.merge_token)
	testing.expect(t, has1 && it1.state == "failed" && it1.token_spent, "failed intent keeps token_spent = true")
	when ODIN_TEST do testing.expect_value(t, loop_merge_intents_check(), "")

	// 3. Fresh preview -> explicit pre-merge Refused -> marked failed + spent; fresh preview still allowed!
	pv2 := loop_merge_preview_issue(id, 3, phone_owner, lpm_mock_probe, LPM_NOW + 10, projects)
	testing.expect_value(t, pv2.gate.outcome, Loop_Merge_Outcome.Preview_Ready)
	lpm_mock.expected_token = pv2.preview.merge_token
	lpm_mock.merge_result = {status = .Refused, error = "Head branch was modified"}
	cf2 := loop_merge_confirm_execute(id, 3, pv2.preview.merge_token, phone_owner, lpm_mock_probe, lpm_mock_merge, LPM_NOW + 11, projects)
	testing.expect(t, !cf2.ok && !cf2.ambiguous, "explicit refusal not ambiguous")
	testing.expect(t, lpm_mock.saw_pending_on_disk && lpm_mock.saw_0600_before_merge, "durable 0600 pending written BEFORE merge_fn")
	it2, _ := loop_merge_intent_get(pv2.preview.merge_token)
	testing.expect(t, it2.state == "failed" && it2.token_spent, "refused merge stays spent")
	// Replay of pv2 token refused without calling merge_fn again!
	mc_before := lpm_mock.merge_calls
	cf2_dup := loop_merge_confirm_execute(id, 3, pv2.preview.merge_token, phone_owner, lpm_mock_probe, lpm_mock_merge, LPM_NOW + 12, projects)
	testing.expect(t, !cf2_dup.ok && lpm_mock.merge_calls == mc_before, "spent token cannot replay")
	when ODIN_TEST do testing.expect_value(t, loop_merge_intents_check(), "")

	// 4. Fresh preview -> Ambiguous merge crash -> stays durably "pending" across cold restart, blocks replay AND new preview!
	pv3 := loop_merge_preview_issue(id, 3, phone_owner, lpm_mock_probe, LPM_NOW + 20, projects)
	testing.expect_value(t, pv3.gate.outcome, Loop_Merge_Outcome.Preview_Ready)
	lpm_mock.expected_token = pv3.preview.merge_token
	lpm_mock.saw_pending_on_disk = false
	lpm_mock.merge_result = {status = .Ambiguous, error = "network timeout during merge"}
	cf3 := loop_merge_confirm_execute(id, 3, pv3.preview.merge_token, phone_owner, lpm_mock_probe, lpm_mock_merge, LPM_NOW + 21, projects)
	testing.expect(t, !cf3.ok && cf3.ambiguous && lpm_mock.saw_pending_on_disk, "ambiguous leaves pending on disk")
	when ODIN_TEST do testing.expect_value(t, loop_merge_intents_check(), "")

	// Cold restart: reload merge-intents.json from disk!
	loop_merge_store_reset_for_test()
	loop_store_reset_for_test()
	it3, has3 := loop_merge_intent_get(pv3.preview.merge_token)
	testing.expect(t, has3 && it3.state == "pending" && it3.token_spent, "pending survived cold restart")

	mc_before = lpm_mock.merge_calls
	cf3_replay := loop_merge_confirm_execute(id, 3, pv3.preview.merge_token, phone_owner, lpm_mock_probe, lpm_mock_merge, LPM_NOW + 25, projects)
	testing.expect(t, !cf3_replay.ok && lpm_mock.merge_calls == mc_before, "replay after cold restart refused")
	pv_blocked := loop_merge_preview_issue(id, 3, phone_owner, lpm_mock_probe, LPM_NOW + 26, projects)
	testing.expect_value(t, pv_blocked.gate.outcome, Loop_Merge_Outcome.Continue_On_Mac)

	// 5. External resolution ends attempt 1 failed -> attempt 2 opens -> clean confirmed merge!
	loop_now_for_test = LPM_NOW + 40
	testing.expect_value(t, loop_fix_end(id, 3, "failed", "user (mac)"), "")
	testing.expect_value(t, loop_fix_start(id, 4, false, "user (mac)"), "")
	testing.expect_value(t, loop_fix_pr(id, 5, Fix_PR{
		number     = 43,
		url        = "https://github.com/acme/deckhand/pull/43",
		head_sha   = H,
		size_known = true,
		additions  = 25,
		deletions  = 10,
		ci         = "success",
		ci_sha     = H,
		review     = "approve",
		review_sha = H,
	}, "core"), "")
	lpm_mock.live.pr_number = 43
	lpm_mock.live.url = "https://github.com/acme/deckhand/pull/43"

	pv4 := loop_merge_preview_issue(id, 6, mac_owner, lpm_mock_probe, LPM_NOW + 40, projects)
	testing.expect_value(t, pv4.gate.outcome, Loop_Merge_Outcome.Preview_Ready)
	lpm_mock.expected_token = pv4.preview.merge_token
	lpm_mock.saw_pending_on_disk = false
	lpm_mock.merge_result = {status = .Merged, merged_sha = M}

	loop_now_for_test = LPM_NOW + 41
	cf4 := loop_merge_confirm_execute(id, 6, pv4.preview.merge_token, mac_owner, lpm_mock_probe, lpm_mock_merge, LPM_NOW + 41, projects)
	testing.expectf(t, cf4.ok && cf4.merged_sha == M && lpm_mock.saw_pending_on_disk, "confirmed merge: %s", cf4.error)

	// Verify loop_findings recorded the merge atomically!
	f_done, _ := loop_finding_get(id)
	testing.expect_value(t, loop_fix_status(f_done), Fix_Status.Merged)
	testing.expect_value(t, f_done.attempts[1].merged_sha, M)

	// Double-tap after success + cold restart replay both refused with 0 extra merge calls!
	mc_before = lpm_mock.merge_calls
	cf4_dup := loop_merge_confirm_execute(id, 6, pv4.preview.merge_token, mac_owner, lpm_mock_probe, lpm_mock_merge, LPM_NOW + 42, projects)
	testing.expect(t, !cf4_dup.ok && lpm_mock.merge_calls == mc_before, "post-merge double-tap refused")
	loop_merge_store_reset_for_test()
	cf4_cold := loop_merge_confirm_execute(id, 6, pv4.preview.merge_token, mac_owner, lpm_mock_probe, lpm_mock_merge, LPM_NOW + 43, projects)
	testing.expect(t, !cf4_cold.ok && lpm_mock.merge_calls == mc_before, "post-merge cold replay refused")

	when ODIN_TEST do testing.expect_value(t, loop_merge_intents_check(), "")
	testing.expect_value(t, loop_findings_check(), "")

	// 6. Retargeted base branch, missing default_base, superseding older previews, ancestor symlink
	//    via checkout_root, post-probe expiry, and post-merge wall-clock sampling!
	id2, aerr2 := loop_finding_add({
		case_id = "case_dur2_0123456789ab",
		title   = "Test base branch, superseding, and post-IO clocks",
		change  = "Guard boundary",
		repo    = "acme/deckhand",
		target  = {key = "err:dur2", version = 1},
	})
	testing.expect_value(t, aerr2, "")
	testing.expect_value(t, loop_fix_start(id2, 1, false, "user (phone)"), "")
	testing.expect_value(t, loop_fix_pr(id2, 2, Fix_PR{
		number = 55, url = "https://github.com/acme/deckhand/pull/55", head_sha = H,
		size_known = true, additions = 10, deletions = 2, ci = "success", ci_sha = H, review = "approve", review_sha = H,
	}, "core"), "")
	lpm_mock.live.pr_number = 55
	lpm_mock.live.url = "https://github.com/acme/deckhand/pull/55"
	lpm_mock.live.base_sha = B
	lpm_mock.live.files = []string{"src/core/foo.odin"}

	// 6a. Retargeted base branch (release != origin/HEAD main) refused by preview!
	lpm_mock.live.base_ref = "release"
	pv_retarget := loop_merge_preview_issue(id2, 3, phone_owner, lpm_mock_probe, LPM_NOW + 50, projects)
	testing.expect_value(t, pv_retarget.gate.outcome, Loop_Merge_Outcome.Continue_On_Mac)
	testing.expect(t, strings.contains(pv_retarget.gate.reason, "unexpected base branch"), "retargeted base refused")
	lpm_mock.live.base_ref = "main"

	// 6b. Repo without origin/HEAD (unknown default_base) fails closed!
	repo_nobase, _ := lpm_make_git_repo(t, base, "nobase", "https://github.com/acme/deckhand.git")
	_, _ = git_run(repo_nobase, "symbolic-ref", "-d", "refs/remotes/origin/HEAD")
	nobase_projects := []Project{{id = 2, group = .Projects, machine = 0, name = "deckhand", cwd = repo_nobase}}
	pv_nobase := loop_merge_preview_issue(id2, 3, phone_owner, lpm_mock_probe, LPM_NOW + 50, nobase_projects)
	testing.expect_value(t, pv_nobase.gate.outcome, Loop_Merge_Outcome.Continue_On_Mac)
	testing.expect(t, strings.contains(pv_nobase.gate.reason, "default base branch"), "missing default_base fails closed")

	// 6c. Ancestor symlinked directory inside checkout_root caught end-to-end by preview!
	outside_dir := tk_dir(t, "lpm-esc")
	sym_anc := fmt.tprintf("%s/src/esc_dir", repo_cwd)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(outside_dir, context.temp_allocator), strings.clone_to_cstring(sym_anc, context.temp_allocator)) == .OK, "create ancestor symlink in checkout")
	lpm_mock.live.files = []string{"src/esc_dir/new_leaf.odin"}
	pv_anc := loop_merge_preview_issue(id2, 3, phone_owner, lpm_mock_probe, LPM_NOW + 50, projects)
	testing.expect_value(t, pv_anc.gate.outcome, Loop_Merge_Outcome.Continue_On_Mac)
	testing.expect(t, len(pv_anc.gate.protected_paths) == 1, "ancestor symlink blocked end-to-end via checkout_root")
	lpm_mock.live.files = []string{"src/core/foo.odin"}

	// 6d. Issuing a second preview supersedes the first unspent preview token!
	loop_now_for_test = LPM_NOW + 50
	pv_old := loop_merge_preview_issue(id2, 3, phone_owner, lpm_mock_probe, 0, projects)
	testing.expect_value(t, pv_old.gate.outcome, Loop_Merge_Outcome.Preview_Ready)
	pv_new := loop_merge_preview_issue(id2, 3, phone_owner, lpm_mock_probe, 0, projects)
	testing.expect_value(t, pv_new.gate.outcome, Loop_Merge_Outcome.Preview_Ready)
	it_old, has_old := loop_merge_intent_get(pv_old.preview.merge_token)
	testing.expect(t, has_old && it_old.state == "failed" && it_old.token_spent, "older preview superseded")
	mc_before = lpm_mock.merge_calls
	cf_old := loop_merge_confirm_execute(id2, 3, pv_old.preview.merge_token, phone_owner, lpm_mock_probe, lpm_mock_merge, 0, projects)
	testing.expect(t, !cf_old.ok && lpm_mock.merge_calls == mc_before, "superseded preview token refused")

	// 6e. Post-probe expiry: confirm starts 2s before preview expiry, but probe takes 5s so
	//     now_phase3 > pv.expires_at (while probe itself is fresh at 5s <= PROBE_TTL)!
	loop_now_for_test = pv_new.preview.expires_at - 2
	slow_probe :: proc(repo: Loop_Resolved_Repo, pr_number: int, now: i64, allocator := context.temp_allocator) -> (Loop_PR_Live_State, string) {
		out := lpm_mock.live
		out.fetched_at = now
		// Simulate 5-second network probe pushing wall-clock past preview expires_at
		loop_now_for_test = now + 5
		return out, ""
	}
	mc_before = lpm_mock.merge_calls
	cf_exp := loop_merge_confirm_execute(id2, 3, pv_new.preview.merge_token, phone_owner, slow_probe, lpm_mock_merge, 0, projects)
	testing.expect(t, !cf_exp.ok && lpm_mock.merge_calls == mc_before, "post-probe expiry refuses merge")
	testing.expectf(t, strings.contains(cf_exp.gate.reason, "expired"), "post-probe expiry reason: %s", cf_exp.gate.reason)

	// 6f. Post-merge clock sampling: merge_fn advances loop_now_for_test; finished_at & merged_at capture fresh clock!
	loop_now_for_test = LPM_NOW + 2000
	pv_clk := loop_merge_preview_issue(id2, 3, phone_owner, lpm_mock_probe, 0, projects)
	testing.expect_value(t, pv_clk.gate.outcome, Loop_Merge_Outcome.Preview_Ready)
	lpm_mock.expected_token = pv_clk.preview.merge_token
	lpm_mock.merge_result = {status = .Merged, merged_sha = M}
	slow_merge :: proc(repo: Loop_Resolved_Repo, pr_number: int, head_sha: string, allocator := context.temp_allocator) -> Loop_Merge_Exec_Result {
		loop_now_for_test += 12
		return lpm_mock_merge(repo, pr_number, head_sha, allocator)
	}
	cf_clk := loop_merge_confirm_execute(id2, 3, pv_clk.preview.merge_token, phone_owner, lpm_mock_probe, slow_merge, 0, projects)
	testing.expectf(t, cf_clk.ok && cf_clk.merged_sha == M, "post-merge clock confirm: %s", cf_clk.error)
	it_clk, _ := loop_merge_intent_get(pv_clk.preview.merge_token)
	testing.expect_value(t, it_clk.confirmed_at, LPM_NOW + 2000)
	testing.expect_value(t, it_clk.finished_at, LPM_NOW + 2012)
	f2_merged, _ := loop_finding_get(id2)
	testing.expect_value(t, f2_merged.attempts[0].merged_at, LPM_NOW + 2012)

	when ODIN_TEST do testing.expect_value(t, loop_merge_intents_check(), "")
	testing.expect_value(t, loop_findings_check(), "")

	// 7. Corrupt merge-intents.json fails closed!
	testing.expect(t, os.write_entire_file(loop_merge_intents_path(), transmute([]u8)string("{broken json")) == nil, "write corrupt")
	loop_merge_store_reset_for_test()
	when ODIN_TEST do testing.expect(t, loop_merge_intents_check() != "", "corrupt file detected by invariant")
	pv_corrupt := loop_merge_preview_issue(id, f_done.v, phone_owner, lpm_mock_probe, LPM_NOW + 2100, projects)
	testing.expect_value(t, pv_corrupt.gate.outcome, Loop_Merge_Outcome.Continue_On_Mac)
}

// ---- 5. Pure GitHub JSON Parser & Allowlisted Env ----

@(test)
loop_phone_gh_json_parser :: proc(t: ^testing.T) {
	H := lpm_sha("a")
	B := lpm_sha("b")
	sub :: proc(tmpl, b, h: string) -> string {
		s, _ := strings.replace_all(tmpl, "$B", b, context.temp_allocator)
		s, _ = strings.replace_all(s, "$H", h, context.temp_allocator)
		return s
	}

	pr_ok := sub(`{
		"number": 19,
		"html_url": "https://github.com/Acme/Desk/pull/19",
		"state": "open",
		"draft": false,
		"merged": false,
		"mergeable": true,
		"mergeable_state": "clean",
		"additions": 12,
		"deletions": 4,
		"changed_files": 1,
		"user": {"login": "author1"},
		"base": {"ref": "main", "sha": "$B", "repo": {"full_name": "Acme/Desk"}},
		"head": {"ref": "loop/f_1", "sha": "$H", "repo": {"full_name": "Acme/Desk"}}
	}`, B, H)
	files_ok := `[{"filename":"src/core/ok.odin","status":"modified","patch":"@@ -1 +1 @@"}]`
	reviews_ok := sub(`[{"user":{"login":"reviewer2"},"author_association":"MEMBER","state":"APPROVED","commit_id":"$H"}]`, B, H)
	checks_ok := sub(`{"total_count":1,"check_runs":[{"head_sha":"$H","status":"completed","conclusion":"success"}]}`, B, H)
	status_ok := sub(`{"sha":"$H","state":"pending","total_count":0,"statuses":[]}`, B, H)

	live, err := loop_gh_parse_pr_json(pr_ok, files_ok, reviews_ok, checks_ok, status_ok, "acme/desk", LPM_NOW)
	testing.expect_value(t, err, "")
	testing.expect(t, live.owner_repo == "acme/desk" && live.pr_number == 19 && live.mergeable && live.size_known && live.files_complete && live.ci_state == "success" && live.review_decision == "approve" && live.reviewer_distinct, "clean parse")

	// Self-approval rejected!
	reviews_self := sub(`[{"user":{"login":"author1"},"author_association":"OWNER","state":"APPROVED","commit_id":"$H"}]`, B, H)
	live_self, _ := loop_gh_parse_pr_json(pr_ok, files_ok, reviews_self, checks_ok, status_ok, "acme/desk", LPM_NOW)
	testing.expect(t, !live_self.reviewer_distinct && live_self.review_decision == "", "self-approval ignored")

	// Unresolved CHANGES_REQUESTED on earlier commit still blocks even if another reviewer approves head!
	reviews_chg := sub(`[
		{"user":{"login":"reviewer1"},"author_association":"COLLABORATOR","state":"CHANGES_REQUESTED","commit_id":"$B"},
		{"user":{"login":"reviewer2"},"author_association":"MEMBER","state":"APPROVED","commit_id":"$H"}
	]`, B, H)
	live_chg, _ := loop_gh_parse_pr_json(pr_ok, files_ok, reviews_chg, checks_ok, status_ok, "acme/desk", LPM_NOW)
	testing.expect(t, live_chg.review_decision == "changes" && !live_chg.reviewer_distinct, "unresolved changes_requested blocks")

	// Deleted fork ("head": {"repo": null}) produces empty head_repo (refused by loop_merge_evaluate)!
	pr_del_fork, _ := strings.replace(
		pr_ok,
		sub(`"head": {"ref": "loop/f_1", "sha": "$H", "repo": {"full_name": "Acme/Desk"}}`, B, H),
		sub(`"head": {"ref": "loop/f_1", "sha": "$H", "repo": null}`, B, H),
		1,
		context.temp_allocator,
	)
	live_df, _ := loop_gh_parse_pr_json(pr_del_fork, files_ok, reviews_ok, checks_ok, status_ok, "acme/desk", LPM_NOW)
	testing.expect_value(t, live_df.head_repo, "")

	// Truncated files & truncated checks fail closed!
	pr_big_files, _ := strings.replace(pr_ok, `"changed_files": 1`, `"changed_files": 120`, 1, context.temp_allocator)
	live_trunc, _ := loop_gh_parse_pr_json(pr_big_files, files_ok, reviews_ok, checks_ok, status_ok, "acme/desk", LPM_NOW)
	testing.expect(t, !live_trunc.files_complete, "truncated files flagged")

	checks_trunc := sub(`{"total_count":5,"check_runs":[{"head_sha":"$H","status":"completed","conclusion":"success"}]}`, B, H)
	live_ctrunc, _ := loop_gh_parse_pr_json(pr_ok, files_ok, reviews_ok, checks_trunc, status_ok, "acme/desk", LPM_NOW)
	testing.expect(t, live_ctrunc.checks_incomplete && live_ctrunc.ci_state == "", "truncated checks flagged")

	// Rename captures previous_filename; missing previous_filename on renamed marks rename_incomplete!
	files_ren := `[{"filename":"src/new.odin","previous_filename":"protected/old.odin","status":"renamed","patch":""}]`
	live_ren, _ := loop_gh_parse_pr_json(pr_ok, files_ren, reviews_ok, checks_ok, status_ok, "acme/desk", LPM_NOW)
	testing.expect(t, len(live_ren.previous_files) == 1 && live_ren.previous_files[0] == "protected/old.odin" && !live_ren.rename_incomplete, "rename previous_filename captured")

	files_ren_bad := `[{"filename":"src/new.odin","status":"renamed","patch":""}]`
	live_ren_bad, _ := loop_gh_parse_pr_json(pr_ok, files_ren_bad, reviews_ok, checks_ok, status_ok, "acme/desk", LPM_NOW)
	testing.expect(t, live_ren_bad.rename_incomplete, "missing previous_filename flagged")

	// Unified git diff special mode verifier: real 120000 (symlink) & 160000 (submodule) headers caught,
	// normal 100644/100755 (including new file mode + 2-token index) passes with mode_unverified=false,
	// while code hunks containing "timeout_ms = 120000" or "+new file mode 120000" do NOT false-positive!
	diff_code_only := "diff --git a/src/ok.odin b/src/ok.odin\nindex 1111111..2222222 100644\n--- a/src/ok.odin\n+++ b/src/ok.odin\n@@ -1,2 +1,4 @@\n+timeout_ms := 120000\n+new file mode 120000\n+new file mode 160000\n"
	sym0, sub0, unv0 := loop_gh_diff_has_special_mode(diff_code_only)
	testing.expect(t, !sym0 && !sub0 && !unv0, "code hunk 120000/160000 must not false-positive")

	// Normal new file mode 100644/100755 with 2-token index passes cleanly!
	diff_new_regular := "diff --git a/src/new.odin b/src/new.odin\nnew file mode 100644\nindex 0000000..1111111\n--- /dev/null\n+++ b/src/new.odin\n@@ -0,0 +1 @@\n+package core\n" +
		"diff --git a/scripts/ok.sh b/scripts/ok.sh\nnew file mode 100755\nindex 0000000..2222222\n--- /dev/null\n+++ b/scripts/ok.sh\n@@ -0,0 +1 @@\n+#!/bin/sh\n"
	sym_reg, sub_reg, unv_reg := loop_gh_diff_has_special_mode(diff_new_regular)
	testing.expect(t, !sym_reg && !sub_reg && !unv_reg, "new file mode 100644/100755 + 2-token index passes cleanly")

	sym_diffs := []string{
		"diff --git a/src/lnk b/src/lnk\nnew file mode 120000\nindex 0000000..1111111\n--- /dev/null\n+++ b/src/lnk\n@@ -0,0 +1 @@\n+../.env\n",
		"diff --git a/src/lnk b/src/lnk\nold mode 100644\nnew mode 120000\n",
		"diff --git a/src/lnk b/src/lnk\nold mode 120000\nnew mode 100644\n",
		"diff --git a/src/lnk b/src/lnk\ndeleted file mode 120000\n",
		"diff --git a/src/lnk b/src/lnk\nindex 1111111..2222222 120000\n--- a/src/lnk\n+++ b/src/lnk\n",
	}
	for d in sym_diffs {
		hsym, hsub, _ := loop_gh_diff_has_special_mode(d)
		testing.expectf(t, hsym && !hsub, "expected symlink detection for %q", d)
	}
	sub_diffs := []string{
		"diff --git a/vendor/sub b/vendor/sub\nnew file mode 160000\nindex 0000000..3333333\n",
		"diff --git a/vendor/sub b/vendor/sub\nindex 1111111..2222222 160000\n--- a/vendor/sub\n+++ b/vendor/sub\n@@ -1 +1 @@\n-Subproject commit 1\n+Subproject commit 2\n",
	}
	for d in sub_diffs {
		hsym, hsub, _ := loop_gh_diff_has_special_mode(d)
		testing.expectf(t, !hsym && hsub, "expected submodule detection for %q", d)
	}
	// Unrecognized mode and empty diff text flag mode_unverified!
	_, _, unv_weird := loop_gh_diff_has_special_mode("diff --git a/x b/x\nnew file mode 100664\nindex 0000000..1111111\n")
	testing.expect(t, unv_weird, "unrecognized mode 100664 flags mode_unverified")
	_, _, unv_empty := loop_gh_diff_has_special_mode("not a git diff\n")
	testing.expect(t, unv_empty, "diff with zero sections flags mode_unverified")

	live_sym_diff, _ := loop_gh_parse_pr_json(pr_ok, files_ok, reviews_ok, checks_ok, status_ok, "acme/desk", LPM_NOW, sym_diffs[0])
	testing.expect(t, live_sym_diff.has_symlink && !live_sym_diff.has_submodule, "diff symlink propagated")
	live_sub_diff, _ := loop_gh_parse_pr_json(pr_ok, files_ok, reviews_ok, checks_ok, status_ok, "acme/desk", LPM_NOW, sub_diffs[1])
	testing.expect(t, !live_sub_diff.has_symlink && live_sub_diff.has_submodule, "diff submodule propagated")

	// gh pr merge stderr classifier: bare "draft", "note is a draft", and "draft pull request helper"
	// stay Ambiguous (false), while explicit GitHub draft refusal phrases return Refused (true)!
	testing.expect(t, !loop_gh_merge_stderr_is_refusal("failed to merge PR 'fix draft autosave': unexpected EOF"), "bare draft in title stays ambiguous")
	testing.expect(t, !loop_gh_merge_stderr_is_refusal("note is a draft: connection reset"), "non-PR 'is a draft' stays ambiguous")
	testing.expect(t, !loop_gh_merge_stderr_is_refusal("draft pull request helper timed out"), "generic 'draft pull request' stays ambiguous")
	testing.expect(t, loop_gh_merge_stderr_is_refusal("GraphQL: Pull Request is still a draft (mergePullRequest)"), "explicit draft refusal recognized")
	testing.expect(t, loop_gh_merge_stderr_is_refusal("Pull request is a draft and cannot be merged"), "pull request is a draft recognized")
	testing.expect(t, loop_gh_merge_stderr_is_refusal("Head branch was modified. Review and try the merge again."), "head modified recognized")

	// 100%-similarity pure rename (no mode header in unified diff) MUST mark mode_unverified & diff_incomplete = true!
	diff_pure_rename := "diff --git a/src/a.odin b/src/b.odin\nsimilarity index 100%\nrename from src/a.odin\nrename to src/b.odin\n"
	sym_pr, sub_pr, unv_pr := loop_gh_diff_has_special_mode(diff_pure_rename)
	testing.expect(t, !sym_pr && !sub_pr && unv_pr, "100%-similarity pure rename flags mode_unverified")
	live_pure_ren, _ := loop_gh_parse_pr_json(pr_ok, files_ok, reviews_ok, checks_ok, status_ok, "acme/desk", LPM_NOW, diff_pure_rename)
	testing.expect(t, live_pure_ren.diff_incomplete, "100%-similarity pure rename without mode header marks diff_incomplete")

	// Verify pure rename diff_incomplete routes to Continue_On_Mac in loop_merge_evaluate!
	f_dummy := Finding{
		id      = "f_123456789abc",
		v       = 3,
		case_id = "case_ren_0123456789ab",
		repo    = "acme/desk",
		attempts = []Fix_Attempt{{
			n = 1,
			pr = {
				number = 19, url = "https://github.com/Acme/Desk/pull/19", head_sha = H,
				size_known = true, additions = 12, deletions = 4, ci = "success", ci_sha = H, review = "approve", review_sha = H,
			},
		}},
	}
	g_ren := loop_merge_evaluate(f_dummy, true, live_pure_ren, LPM_NOW, nil, "acme/desk")
	testing.expect_value(t, g_ren.outcome, Loop_Merge_Outcome.Continue_On_Mac)

	// Unresolvable checkout_root MUST fail closed in loop_merge_evaluate too!
	live_clean_diff, _ := loop_gh_parse_pr_json(pr_ok, files_ok, reviews_ok, checks_ok, status_ok, "acme/desk", LPM_NOW, diff_new_regular)
	g_ok_no_root := loop_merge_evaluate(f_dummy, true, live_clean_diff, LPM_NOW, nil, "acme/desk")
	testing.expect_value(t, g_ok_no_root.outcome, Loop_Merge_Outcome.Preview_Ready)
	g_bad_root := loop_merge_evaluate(f_dummy, true, live_clean_diff, LPM_NOW, nil, "acme/desk", "/nonexistent/deckhand/checkout/root")
	testing.expect_value(t, g_bad_root.outcome, Loop_Merge_Outcome.Continue_On_Mac)
	testing.expect(t, strings.contains(g_bad_root.reason, "checkout root"), "unresolvable checkout_root refused")

	// Code hunk containing "120000" MUST NOT false-positive as symlink!
	files_code_120000 := `[{"filename":"src/core/ok.odin","status":"modified","patch":"@@ -1 +1 @@\n+timeout_ms := 120000"}]`
	live_code_120000, _ := loop_gh_parse_pr_json(pr_ok, files_code_120000, reviews_ok, checks_ok, status_ok, "acme/desk", LPM_NOW, diff_code_only)
	testing.expect(t, !live_code_120000.has_symlink, "code hunk 120000 must not false-positive")

	// Unprivileged reviewer (NONE / CONTRIBUTOR / missing author_association) rejected!
	reviews_unpriv := sub(`[{"user":{"login":"stranger"},"author_association":"NONE","state":"APPROVED","commit_id":"$H"}]`, B, H)
	live_unpriv, _ := loop_gh_parse_pr_json(pr_ok, files_ok, reviews_unpriv, checks_ok, sub(`{"sha":"$H","state":"pending","statuses":[]}`, B, H), "acme/desk", LPM_NOW)
	testing.expect(t, live_unpriv.review_decision == "" && !live_unpriv.reviewer_distinct, "unprivileged approval rejected")

	// DISMISSED must NOT overwrite an earlier active CHANGES_REQUESTED from the same reviewer!
	reviews_dism := sub(`[
		{"user":{"login":"reviewer1"},"author_association":"MEMBER","state":"CHANGES_REQUESTED","commit_id":"$B"},
		{"user":{"login":"reviewer1"},"author_association":"MEMBER","state":"DISMISSED","commit_id":"$B"},
		{"user":{"login":"reviewer2"},"author_association":"OWNER","state":"APPROVED","commit_id":"$H"}
	]`, B, H)
	live_dism, _ := loop_gh_parse_pr_json(pr_ok, files_ok, reviews_dism, checks_ok, sub(`{"sha":"$H","state":"pending","statuses":[]}`, B, H), "acme/desk", LPM_NOW)
	testing.expect(t, live_dism.review_decision == "changes" && !live_dism.reviewer_distinct, "DISMISSED must not clear active CHANGES_REQUESTED")

	// Deleted user (user: null) CHANGES_REQUESTED must still block merge!
	reviews_ghost := sub(`[
		{"user":null,"author_association":"NONE","state":"CHANGES_REQUESTED","commit_id":"$B"},
		{"user":{"login":"reviewer2"},"author_association":"OWNER","state":"APPROVED","commit_id":"$H"}
	]`, B, H)
	live_ghost, _ := loop_gh_parse_pr_json(pr_ok, files_ok, reviews_ghost, checks_ok, sub(`{"sha":"$H","state":"pending","statuses":[]}`, B, H), "acme/desk", LPM_NOW)
	testing.expect(t, live_ghost.review_decision == "changes" && !live_ghost.reviewer_distinct, "deleted-user CHANGES_REQUESTED blocks")

	// All-skipped/neutral checks with 0 real success MUST NOT pass as ci_state == "success"!
	checks_skip := sub(`{"total_count":2,"check_runs":[{"head_sha":"$H","status":"completed","conclusion":"skipped"},{"head_sha":"$H","status":"completed","conclusion":"neutral"}]}`, B, H)
	live_skip, _ := loop_gh_parse_pr_json(pr_ok, files_ok, reviews_ok, checks_skip, sub(`{"sha":"$H","state":"pending","statuses":[]}`, B, H), "acme/desk", LPM_NOW)
	testing.expect(t, live_skip.ci_state != "success", "all-skipped/neutral must not pass CI")

	// Empty status_json or wrong status sha MUST mark checks_incomplete = true!
	live_empty_st, _ := loop_gh_parse_pr_json(pr_ok, files_ok, reviews_ok, checks_ok, "", "acme/desk", LPM_NOW)
	testing.expect(t, live_empty_st.checks_incomplete && live_empty_st.ci_state == "", "empty status_json fails closed")
	live_bad_st, _ := loop_gh_parse_pr_json(pr_ok, files_ok, reviews_ok, checks_ok, sub(`{"sha":"$B","state":"success","statuses":[{"state":"success"}]}`, B, H), "acme/desk", LPM_NOW)
	testing.expect(t, live_bad_st.checks_incomplete && live_bad_st.ci_state == "", "wrong status sha fails closed")

	// Missing head_sha on check run or negative total_count MUST fail closed!
	checks_nosha := sub(`{"total_count":1,"check_runs":[{"head_sha":"","status":"completed","conclusion":"success"}]}`, B, H)
	live_nosha, _ := loop_gh_parse_pr_json(pr_ok, files_ok, reviews_ok, checks_nosha, sub(`{"sha":"$H","state":"pending","statuses":[]}`, B, H), "acme/desk", LPM_NOW)
	testing.expect(t, live_nosha.checks_incomplete && live_nosha.ci_state == "", "missing check head_sha fails closed")
	checks_neg := `{"total_count":-1,"check_runs":[]}`
	live_neg, _ := loop_gh_parse_pr_json(pr_ok, files_ok, reviews_ok, checks_neg, sub(`{"sha":"$H","state":"pending","statuses":[]}`, B, H), "acme/desk", LPM_NOW)
	testing.expect(t, live_neg.checks_incomplete, "negative total_count fails closed")

	// mergeable_state == "unstable" MUST fail closed (mergeable == false)!
	pr_unstable, _ := strings.replace(pr_ok, `"mergeable_state": "clean"`, `"mergeable_state": "unstable"`, 1, context.temp_allocator)
	live_unst, _ := loop_gh_parse_pr_json(pr_unstable, files_ok, reviews_ok, checks_ok, sub(`{"sha":"$H","state":"pending","statuses":[]}`, B, H), "acme/desk", LPM_NOW)
	testing.expect(t, !live_unst.mergeable, "mergeable_state=unstable refused")

	// Allowlisted gh env strips secrets/Deckhand tokens, pins GH_HOST=github.com, and disables prompts.
	tk_env(t, "DECKHAND_TOKEN", "secret-deckhand-token")
	tk_env(t, "ANTHROPIC_API_KEY", "sk-ant-api03-test")
	tk_env(t, "GH_HOST", "evil.ghe.internal")
	env := loop_gh_env()
	saw_no_prompt, saw_gh_host, saw_leaked := false, false, false
	for e in env {
		if e == "GH_PROMPT_DISABLED=1" do saw_no_prompt = true
		if e == "GH_HOST=github.com" do saw_gh_host = true
		if e == "GH_HOST=evil.ghe.internal" || strings.has_prefix(e, "DECKHAND_TOKEN=") || strings.has_prefix(e, "ANTHROPIC_API_KEY=") do saw_leaked = true
	}
	testing.expect(t, saw_no_prompt && saw_gh_host && !saw_leaked, "gh env allowlisted and GH_HOST pinned to github.com")
}

// ---- 6. Hardened run_group (env_vars, cap/.Too_Big, timeout/.Timed_Out, merge_stderr/.Failed) & Re-entrant in_flight ----

@(private = "file")
lpm_reent: struct {
	finding_id: string,
	finding_v:  u64,
	token:      string,
	caller:     Caller,
	projects:   []Project,
	pv_reent:   Loop_Merge_Outcome,
	pv_reason:  string,
	cf_reent:   bool,
	cf_reason:  string,
}

@(test)
loop_phone_run_group_and_inflight :: proc(t: ^testing.T) {
	base := lpm_setup(t)

	// 1. run_group empty argv fails cleanly (.Start_Failed).
	_, st_empty := run_group(nil, 2 * time.Second)
	testing.expect_value(t, st_empty, Run_Status.Start_Failed)

	// 2. run_group env_vars isolation: custom env passes through, ambient secret is NOT inherited!
	tk_env(t, "LPM_AMBIENT_SECRET", "super-secret-value")
	out_env, st_env := run_group(
		{"/bin/sh", "-c", `printf "A=%s;S=%s" "$LPM_ALLOWED" "$LPM_AMBIENT_SECRET"`},
		5 * time.Second,
		env_vars = []string{"PATH=/usr/bin:/bin", "LPM_ALLOWED=yes"},
	)
	testing.expect_value(t, st_env, Run_Status.Ok)
	testing.expect_value(t, out_env, "A=yes;S=")

	// 3. run_group cap -> .Too_Big kills child process group promptly.
	old_grace := changes_kill_grace
	changes_kill_grace = 50 * time.Millisecond
	defer { changes_kill_grace = old_grace }
	out_big, st_big := run_group(
		{"/bin/sh", "-c", "while true; do printf 0123456789abcdef; done"},
		5 * time.Second,
		cap = 64,
		env_vars = []string{"PATH=/usr/bin:/bin"},
	)
	testing.expect_value(t, st_big, Run_Status.Too_Big)
	testing.expect_value(t, len(out_big), 64)

	// 4. run_group timeout -> .Timed_Out kills child process group cleanly.
	_, st_to := run_group(
		{"/bin/sleep", "30"},
		120 * time.Millisecond,
		env_vars = []string{"PATH=/usr/bin:/bin"},
	)
	testing.expect_value(t, st_to, Run_Status.Timed_Out)

	// 5. run_group non-zero exit with merge_stderr captures stderr and returns .Failed.
	out_fail, st_fail := run_group(
		{"/bin/sh", "-c", "echo 'GraphQL: Pull Request is still a draft' >&2; exit 1"},
		5 * time.Second,
		merge_stderr = true,
		env_vars = []string{"PATH=/usr/bin:/bin"},
	)
	testing.expect_value(t, st_fail, Run_Status.Failed)
	testing.expect(t, loop_gh_merge_stderr_is_refusal(out_fail), "merged stderr carries exact GitHub refusal")

	// 6. Deterministic re-entrant (finding_id, attempt_n) in_flight exclusion + cleanup!
	repo_cwd, _ := lpm_make_git_repo(t, base, "desk", "https://github.com/acme/desk.git")
	projects := []Project{{id = 1, group = .Projects, machine = 0, name = "desk", cwd = repo_cwd}}
	H := lpm_sha("a")
	B := lpm_sha("b")
	M := lpm_sha("c")
	id, aerr := loop_finding_add({
		case_id = "case_infl_0123456789ab",
		title   = "Test re-entrant in_flight exclusion",
		change  = "Guard concurrent merge confirms",
		repo    = "acme/desk",
		target  = {key = "err:infl", version = 1},
	})
	testing.expect_value(t, aerr, "")
	testing.expect_value(t, loop_fix_start(id, 1, false, "user (phone)"), "")
	testing.expect_value(t, loop_fix_pr(id, 2, Fix_PR{
		number = 71, url = "https://github.com/acme/desk/pull/71", head_sha = H,
		size_known = true, additions = 10, deletions = 2, ci = "success", ci_sha = H, review = "approve", review_sha = H,
	}, "core"), "")

	phone := Caller{kind = .UI, web = true, web_device = 4}
	lpm_mock = {}
	lpm_mock.live = {
		owner_repo = "acme/desk", pr_number = 71, url = "https://github.com/acme/desk/pull/71",
		state = "open", mergeable = true, base_ref = "main", base_sha = B, head_sha = H,
		additions = 10, deletions = 2, size_known = true, files = []string{"src/app.odin"}, files_complete = true,
		ci_state = "success", ci_sha = H, review_decision = "approve", review_sha = H, reviewer_distinct = true, head_repo = "acme/desk",
	}
	pv := loop_merge_preview_issue(id, 3, phone, lpm_mock_probe, LPM_NOW, projects)
	testing.expect_value(t, pv.gate.outcome, Loop_Merge_Outcome.Preview_Ready)

	lpm_reent = {
		finding_id = id,
		finding_v  = 3,
		token      = pv.preview.merge_token,
		caller     = phone,
		projects   = projects,
	}
	reentrant_probe :: proc(repo: Loop_Resolved_Repo, pr_number: int, now: i64, allocator := context.temp_allocator) -> (Loop_PR_Live_State, string) {
		// While outer confirm holds in_flight["<id>#1"], re-entering preview AND confirm MUST both be refused!
		pv_in := loop_merge_preview_issue(lpm_reent.finding_id, lpm_reent.finding_v, lpm_reent.caller, lpm_mock_probe, now, lpm_reent.projects)
		lpm_reent.pv_reent = pv_in.gate.outcome
		lpm_reent.pv_reason = strings.clone(pv_in.gate.reason, context.temp_allocator)
		cf_in := loop_merge_confirm_execute(lpm_reent.finding_id, lpm_reent.finding_v, lpm_reent.token, lpm_reent.caller, lpm_mock_probe, lpm_mock_merge, now, lpm_reent.projects)
		lpm_reent.cf_reent = cf_in.ok
		lpm_reent.cf_reason = strings.clone(cf_in.gate.reason, context.temp_allocator)
		return lpm_mock_probe(repo, pr_number, now, allocator)
	}

	lpm_mock.expected_token = pv.preview.merge_token
	lpm_mock.merge_result = {status = .Refused, error = "Head branch was modified"}
	cf_outer := loop_merge_confirm_execute(id, 3, pv.preview.merge_token, phone, reentrant_probe, lpm_mock_merge, LPM_NOW + 1, projects)
	testing.expect(t, !cf_outer.ok, "outer confirm returned Refused")
	testing.expect_value(t, lpm_reent.pv_reent, Loop_Merge_Outcome.Continue_On_Mac)
	testing.expect(t, strings.contains(lpm_reent.pv_reason, "already in progress"), "re-entrant preview blocked by in_flight")
	testing.expect(t, !lpm_reent.cf_reent && strings.contains(lpm_reent.cf_reason, "already in progress"), "re-entrant confirm blocked by in_flight")

	// After outer confirm exits, defer MUST have cleaned up in_flight["<id>#1"] so a fresh preview & confirm succeed!
	pv_after := loop_merge_preview_issue(id, 3, phone, lpm_mock_probe, LPM_NOW + 2, projects)
	testing.expect_value(t, pv_after.gate.outcome, Loop_Merge_Outcome.Preview_Ready)
	lpm_mock.expected_token = pv_after.preview.merge_token
	lpm_mock.merge_result = {status = .Merged, merged_sha = M}
	loop_now_for_test = LPM_NOW + 3
	cf_after := loop_merge_confirm_execute(id, 3, pv_after.preview.merge_token, phone, lpm_mock_probe, lpm_mock_merge, LPM_NOW + 3, projects)
	testing.expectf(t, cf_after.ok && cf_after.merged_sha == M, "post-cleanup confirm succeeded: %s", cf_after.error)

	when ODIN_TEST do testing.expect_value(t, loop_merge_intents_check(), "")
	testing.expect_value(t, loop_findings_check(), "")
}
