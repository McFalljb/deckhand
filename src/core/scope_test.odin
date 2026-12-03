package core

import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"

@(private = "file")
sc_mkdir :: proc(t: ^testing.T, p: string) {
	err := os.make_directory_all(p)
	testing.expectf(t, err == nil, "mkdir %s: %v", p, err)
}

@(private = "file")
sc_write :: proc(t: ^testing.T, p, body: string) {
	err := os.write_entire_file(p, transmute([]u8)body)
	testing.expectf(t, err == nil, "write %s: %v", p, err)
}

@(test)
scope_canonical_project_worktrees_and_same_basename_repos :: proc(t: ^testing.T) {
	root, err := os.make_directory_temp("", "deckhand-scope-git-*", context.temp_allocator)
	testing.expectf(t, err == nil, "make_directory_temp: %v", err)
	defer os.remove_all(root)

	real_root := fs_real(root)
	if real_root == "" do real_root = root

	// Repo A: <root>/org-a/app (main checkout + linked worktree + nested subdir + symlink)
	repo_a := fmt.tprintf("%s/org-a/app", real_root)
	wt_a := fmt.tprintf("%s/org-a/app-worktrees/fix-x", real_root)
	wt_a_sub := fmt.tprintf("%s/src/core", wt_a)
	wt_a_gitdir := fmt.tprintf("%s/.git/worktrees/fix-x", repo_a)

	sc_mkdir(t, fmt.tprintf("%s/.git/worktrees/fix-x", repo_a))
	sc_mkdir(t, wt_a_sub)
	sc_write(t, fmt.tprintf("%s/.git", wt_a), fmt.tprintf("gitdir: %s\n", wt_a_gitdir))
	sc_write(t, fmt.tprintf("%s/commondir", wt_a_gitdir), "../..\n")
	sc_write(t, fmt.tprintf("%s/gitdir", wt_a_gitdir), fmt.tprintf("%s/.git\n", wt_a))

	// Symlink pointing to worktree
	sym_wt_a := fmt.tprintf("%s/sym-fix-x", real_root)
	testing.expect(t, posix.symlink(
		strings.clone_to_cstring(wt_a, context.temp_allocator),
		strings.clone_to_cstring(sym_wt_a, context.temp_allocator),
	) == .OK, "create symlink to worktree")

	// Repo B: <root>/org-b/app (different repo with IDENTICAL basename "app")
	repo_b := fmt.tprintf("%s/org-b/app", real_root)
	sc_mkdir(t, fmt.tprintf("%s/.git", repo_b))

	// Monorepo: <root>/mono with sibling subprojects svc-a and svc-b + linked worktree mono-wt
	mono := fmt.tprintf("%s/mono", real_root)
	mono_svc_a := fmt.tprintf("%s/svc-a", mono)
	mono_svc_b := fmt.tprintf("%s/svc-b", mono)
	mono_wt := fmt.tprintf("%s/mono-wt", real_root)
	mono_wt_svc_a := fmt.tprintf("%s/svc-a", mono_wt)
	mono_wt_gitdir := fmt.tprintf("%s/.git/worktrees/mono-wt", mono)
	sc_mkdir(t, mono_wt_gitdir)
	sc_mkdir(t, mono_svc_a)
	sc_mkdir(t, mono_svc_b)
	sc_mkdir(t, mono_wt_svc_a)
	sc_write(t, fmt.tprintf("%s/.git", mono_wt), fmt.tprintf("gitdir: %s\n", mono_wt_gitdir))
	sc_write(t, fmt.tprintf("%s/commondir", mono_wt_gitdir), "../..\n")
	sc_write(t, fmt.tprintf("%s/gitdir", mono_wt_gitdir), fmt.tprintf("%s/.git\n", mono_wt))

	// Dotfiles home repo: <root>/fake-home/.git (normal dir) with non-git child folder <root>/fake-home/notes
	fake_home := fmt.tprintf("%s/fake-home", real_root)
	fake_notes := fmt.tprintf("%s/notes", fake_home)
	sc_mkdir(t, fmt.tprintf("%s/.git", fake_home))
	sc_mkdir(t, fake_notes)

	canon_a := scope_canonical_project(repo_a)
	canon_wt_a := scope_canonical_project(wt_a)
	canon_wt_a_sub := scope_canonical_project(wt_a_sub)
	canon_sym_a := scope_canonical_project(sym_wt_a)
	canon_b := scope_canonical_project(repo_b)

	testing.expectf(t, canon_a == repo_a, "main repo A: got %q want %q", canon_a, repo_a)
	testing.expectf(t, canon_wt_a == repo_a, "worktree resolves to main repo A: got %q want %q", canon_wt_a, repo_a)
	testing.expectf(t, canon_wt_a_sub == fmt.tprintf("%s/src/core", repo_a), "subdir inside worktree preserves relative subpath: got %q", canon_wt_a_sub)
	testing.expectf(t, canon_sym_a == repo_a, "symlinked worktree resolves to main repo A: got %q want %q", canon_sym_a, repo_a)
	testing.expectf(t, canon_b == repo_b, "main repo B: got %q want %q", canon_b, repo_b)
	testing.expect(t, canon_a != canon_b, "two repos with same basename 'app' must never collide")

	// Monorepo subprojects & dotfiles home repo must NEVER collapse
	testing.expect_value(t, scope_canonical_project(mono_svc_a), mono_svc_a)
	testing.expect_value(t, scope_canonical_project(mono_svc_b), mono_svc_b)
	testing.expect_value(t, scope_canonical_project(mono_wt_svc_a), mono_svc_a)
	testing.expect_value(t, scope_canonical_project(fake_notes), fake_notes)

	// Scope pinned to repo_a matches repo_a, worktree, subdir in worktree, and symlink, never repo_b.
	sc := Artifact_Scope{projects = []string{repo_a}}
	testing.expect(t, scope_matches(sc, repo_a, "pi", "claude-haiku-4-5"), "matches repo_a")
	testing.expect(t, scope_matches(sc, wt_a, "pi", "claude-haiku-4-5"), "matches linked worktree")
	testing.expect(t, scope_matches(sc, wt_a_sub, "pi", "claude-haiku-4-5"), "matches subdir in worktree")
	testing.expect(t, scope_matches(sc, sym_wt_a, "pi", "claude-haiku-4-5"), "matches symlinked worktree")
	testing.expect(t, !scope_matches(sc, repo_b, "pi", "claude-haiku-4-5"), "must NOT match different repo with same basename")
	testing.expect(t, !scope_matches(sc, "", "pi", "claude-haiku-4-5"), "must NOT match empty project_root")

	// Scope pinned to monorepo subproject svc-a matches svc-a and worktree svc-a, never svc-b or mono root.
	sc_svc := Artifact_Scope{projects = []string{mono_svc_a}}
	testing.expect(t, scope_matches(sc_svc, mono_svc_a, "pi", "haiku"), "matches mono svc-a")
	testing.expect(t, scope_matches(sc_svc, mono_wt_svc_a, "pi", "haiku"), "matches mono worktree svc-a")
	testing.expect(t, !scope_matches(sc_svc, mono_svc_b, "pi", "haiku"), "must NOT match sibling svc-b")
	testing.expect(t, !scope_matches(sc_svc, mono, "pi", "haiku"), "must NOT match parent mono root")
}

@(test)
scope_model_matching_providers_thinking_and_boundaries :: proc(t: ^testing.T) {
	// Normalization checks
	testing.expect_value(t, scope_normalize_model("anthropic/claude-haiku-4-5:medium"), "claude-haiku-4-5")
	testing.expect_value(t, scope_normalize_model("claude-bridge-work/claude-haiku-4-5:high"), "claude-haiku-4-5")
	testing.expect_value(t, scope_normalize_model("us.openai.gpt-5.4"), "gpt-5.4")
	testing.expect_value(t, scope_normalize_model("eu.anthropic.claude-sonnet-4-6-v1:0"), "claude-sonnet-4-6-v1")
	testing.expect_value(t, scope_normalize_model("openrouter/qwen/qwen3.5-35b-a3b:low"), "qwen3.5-35b-a3b")
	testing.expect_value(t, scope_normalize_model("qwen3.5-35b-a3b"), "qwen3.5-35b-a3b")

	// Positive matches: exact, prefix/glob, family token, case-insensitive
	testing.expect(t, scope_model_matches("claude-haiku", "claude-haiku-4-5"), "prefix matches bare")
	testing.expect(t, scope_model_matches("claude-haiku*", "claude-haiku-4-5"), "glob matches bare")
	testing.expect(t, scope_model_matches("haiku", "claude-haiku-4-5"), "family token matches bare")
	testing.expect(t, scope_model_matches("claude-haiku", "anthropic/claude-haiku-4-5:medium"), "prefix matches provider+thinking")
	testing.expect(t, scope_model_matches("claude-haiku*", "claude-bridge-work/claude-haiku-4-5:high"), "glob matches bridge+thinking")
	testing.expect(t, scope_model_matches("HAIKU", "anthropic/claude-haiku-4-5:medium"), "case-insensitive family match")
	testing.expect(t, scope_model_matches("gpt-5.4", "us.openai.gpt-5.4"), "exact matches Bedrock dot-provider")
	testing.expect(t, scope_model_matches("gpt-5", "us.openai.gpt-5.4"), "prefix matches Bedrock gpt-5.4")
	testing.expect(t, scope_model_matches("gpt", "us.openai.gpt-5.4"), "family matches Bedrock gpt-5.4")
	testing.expect(t, scope_model_matches("qwen", "qwen3.5-35b-a3b"), "family letter->digit transition matches qwen3.5")
	testing.expect(t, scope_model_matches("qwen3.5", "openrouter/qwen/qwen3.5-35b-a3b"), "prefix matches qwen3.5")
	testing.expect(t, scope_model_matches("*35b*", "qwen3.5-35b-a3b"), "wildcard glob matches middle token")

	// Negative matches: no accidental substring collisions
	testing.expect(t, !scope_model_matches("haiku", "anthropic/claude-sonnet-4-5:high"), "haiku != sonnet")
	testing.expect(t, !scope_model_matches("son", "claude-sonnet-4-5"), "partial word must not match")
	testing.expect(t, !scope_model_matches("gpt-5", "gpt-50"), "digit boundary must not match gpt-50")
	testing.expect(t, !scope_model_matches("o3", "foo3-mini"), "left boundary must not match mid-word")
	testing.expect(t, !scope_model_matches("", "claude-haiku-4-5"), "empty pattern never matches")
	testing.expect(t, !scope_model_matches("haiku", ""), "empty actual never matches")
}

@(test)
scope_and_filter_and_fail_closed_parsing :: proc(t: ^testing.T) {
	// Global (empty scope) matches everything
	global: Artifact_Scope
	testing.expect(t, scope_matches(global, "/repo/a", "pi", "claude-haiku-4-5"), "global matches")
	testing.expect(t, scope_matches(global, "", "", ""), "global matches even empty caller fields")

	// Plain AND filter across all 3 axes
	scoped := Artifact_Scope{
		projects  = []string{"/repo/a", "/repo/b"},
		harnesses = []string{"pi", "claude"},
		models    = []string{"haiku", "qwen"},
	}
	testing.expect(t, scope_matches(scoped, "/repo/a", "pi", "anthropic/claude-haiku-4-5:medium"), "all 3 axes match")
	testing.expect(t, scope_matches(scoped, "/repo/b", "CLAUDE", "qwen3.5-35b-a3b"), "second value in each axis matches")
	testing.expect(t, !scope_matches(scoped, "/repo/c", "pi", "claude-haiku-4-5"), "wrong project fails")
	testing.expect(t, !scope_matches(scoped, "/repo/a", "codex", "claude-haiku-4-5"), "wrong harness fails")
	testing.expect(t, !scope_matches(scoped, "/repo/a", "pi", "us.openai.gpt-5.4"), "wrong model fails")
	testing.expect(t, !scope_matches(scoped, "/repo/a", "pi", ""), "missing model fails when models axis is set")

	// Fail closed: invalid scope ALWAYS returns false, even with all axes empty
	bad := Artifact_Scope{invalid = true}
	testing.expect(t, !scope_matches(bad, "/repo/a", "pi", "claude-haiku-4-5"), "invalid scope must match nothing")
	testing.expect(t, !scope_matches(bad, "", "", ""), "invalid scope never falls back to global")

	// scope_parse_line valid cases
	parsed: Artifact_Scope
	testing.expect(t, scope_parse_line(&parsed, "scope_projects", "/repo/a, /repo/b"), "handled scope_projects")
	testing.expect(t, scope_parse_line(&parsed, "scope_harnesses", "Pi, Claude"), "handled scope_harnesses")
	testing.expect(t, scope_parse_line(&parsed, "scope_models", "haiku, qwen3.5"), "handled scope_models")
	testing.expect(t, !parsed.invalid, "valid scope lines must not be invalid")
	testing.expect_value(t, len(parsed.projects), 2)
	testing.expect_value(t, len(parsed.harnesses), 2)
	testing.expect_value(t, parsed.harnesses[0], "pi")
	testing.expect_value(t, parsed.harnesses[1], "claude")
	testing.expect_value(t, len(parsed.models), 2)

	// scope_format_lines emits single-line CSV
	b := strings.builder_make(context.temp_allocator)
	scope_format_lines(&b, parsed)
	out := strings.to_string(b)
	testing.expect(t, strings.contains(out, "scope_projects: /repo/a, /repo/b\n"), "formatted projects")
	testing.expect(t, strings.contains(out, "scope_harnesses: pi, claude\n"), "formatted harnesses")
	testing.expect(t, strings.contains(out, "scope_models: haiku, qwen3.5\n"), "formatted models")

	// scope_parse_line fail-closed cases
	for tc in ([]struct{ k, v, why: string }{
		{"scope_models", "", "empty value (or start of multi-line YAML list)"},
		{"scope_models", "haiku,", "trailing comma / empty token"},
		{"scope_models", ",haiku", "leading comma / empty token"},
		{"scope_models", "haiku, , qwen", "middle empty token"},
		{"scope_models", "[haiku, qwen]", "YAML flow list rejected"},
		{"scope_projects", "deckhand", "relative project path rejected"},
		{"scope_projects", "foo/bar", "relative nested project path rejected"},
		{"scope_harnesses", "cursor", "unrecognized harness"},
		{"scope_harnesses", "pi, windsurf", "one unrecognized harness"},
		{"scope_models", "anthropic/", "provider-only model token"},
		{"scope_unknown", "foo", "unknown scope_* key"},
	}) {
		s: Artifact_Scope
		testing.expectf(t, scope_parse_line(&s, tc.k, tc.v), "handled %s (%s)", tc.k, tc.why)
		testing.expectf(t, s.invalid, "expected invalid=true for %s=%q (%s)", tc.k, tc.v, tc.why)
		testing.expectf(t, !scope_matches(s, "/repo/a", "pi", "claude-haiku-4-5"), "must match nothing (%s)", tc.why)

		// Formatting an invalid scope MUST preserve the invalid marker/line so re-parsing stays invalid.
		fb := strings.builder_make(context.temp_allocator)
		scope_format_lines(&fb, s)
		formatted := strings.to_string(fb)
		testing.expectf(t, strings.trim_space(formatted) != "", "formatted invalid scope must not be empty (%s)", tc.why)
	}

	// ~/... is accepted in scope_projects
	tilde_sc, tilde_err := scope_parse_csv_fields("~/workspace/deckhand", "", "")
	testing.expect_value(t, tilde_err, "")
	testing.expect(t, !tilde_sc.invalid && len(tilde_sc.projects) == 1, "~/... path accepted")
	_, rel_err := scope_parse_csv_fields("deckhand", "", "")
	testing.expect(t, rel_err != "", "relative project path rejected by scope_parse_csv_fields")
}

@(test)
scope_inline_bullet_tag_parsing :: proc(t: ^testing.T) {
	// Untagged bullet -> global (has_scope = false)
	_, has0 := scope_parse_inline_tag("- [kind:fact v:1 src:user] Always run build.sh test <!-- ^mem_12345678 -->")
	testing.expect(t, !has0, "untagged bullet has no inline scope")

	// Valid multi-clause inline tag
	sc1, has1 := scope_parse_inline_tag("- Keep diffs small [scope: models=haiku, qwen; harnesses=pi; projects=/repo/a]")
	testing.expect(t, has1, "detected inline scope")
	testing.expect(t, !sc1.invalid, "valid inline scope")
	testing.expect(t, scope_matches(sc1, "/repo/a", "pi", "anthropic/claude-haiku-4-5:medium"), "matches matching caller")
	testing.expect(t, !scope_matches(sc1, "/repo/a", "claude", "anthropic/claude-haiku-4-5:medium"), "rejects wrong harness")
	testing.expect(t, !scope_matches(sc1, "/repo/a", "pi", "us.openai.gpt-5.4"), "rejects wrong model")

	// Multi-byte Unicode char whose lowercase expands UTF-8 bytes (Turkish capital I with dot: İ = U+0130)
	// before [SCOPE: ...] must not shift byte offsets.
	sc_uni, has_uni := scope_parse_inline_tag("- İstanbul deploy note [SCOPE: models=haiku]")
	testing.expect(t, has_uni && !sc_uni.invalid, "Turkish İ before [SCOPE:] must parse cleanly")
	testing.expect(t, scope_matches(sc_uni, "/repo/a", "pi", "claude-haiku-4-5"), "unicode line matches haiku")
	testing.expect(t, !scope_matches(sc_uni, "/repo/a", "pi", "gpt-5.4"), "unicode line excludes gpt")

	// Malformed inline tags fail closed
	for bad_line in ([]string{
		"- Note [scope: models=haiku",
		"- Note [scope: ]",
		"- Note [scope: harnesses=cursor]",
		"- Note [scope: foo=bar]",
		"- Note [scope: models=]",
	}) {
		sc, has := scope_parse_inline_tag(bad_line)
		testing.expectf(t, has, "expected has_scope for %q", bad_line)
		testing.expectf(t, sc.invalid, "expected invalid=true for %q", bad_line)
		testing.expectf(t, !scope_matches(sc, "/repo/a", "pi", "claude-haiku-4-5"), "must match nothing for %q", bad_line)
	}
}

@(test)
scope_canonical_repo_root_worktrees_and_synthetic_model :: proc(t: ^testing.T) {
	scope_canonical_project_cache_reset()
	defer scope_canonical_project_cache_reset()

	tmp, err := os.make_directory_temp("", "deckhand-scope-root-*", context.temp_allocator)
	testing.expectf(t, err == nil, "make_directory_temp: %v", err)
	defer os.remove_all(tmp)

	main_repo := fmt.tprintf("%s/deckhand", tmp)
	main_git := fmt.tprintf("%s/.git", main_repo)
	wt_git_dir := fmt.tprintf("%s/worktrees/feat-a", main_git)
	live_wt := fmt.tprintf("%s/live-wt", tmp)
	os.make_directory_all(wt_git_dir)
	os.make_directory_all(live_wt)

	// 1. Live `.git`-file worktree WITHOUT commondir (verified by `<gitdir>/gitdir` back-link).
	_ = os.write_entire_file(
		fmt.tprintf("%s/.git", live_wt),
		transmute([]u8)fmt.tprintf("gitdir: %s\n", wt_git_dir),
	)
	_ = os.write_entire_file(
		fmt.tprintf("%s/gitdir", wt_git_dir),
		transmute([]u8)fmt.tprintf("%s/.git\n", live_wt),
	)
	main_real := fs_real(main_repo)
	testing.expect_value(t, scope_canonical_repo_root(live_wt, context.temp_allocator), main_real)

	// 1b. Security regression: forged `.git` file pointing at `<other>/.git/worktrees/x` (even non-existent
	//     or existing without a matching `<gitdir>/gitdir` back-link) must NOT spoof `scope_canonical_repo_root`
	//     or `scope_matches`.
	forged_wt := fmt.tprintf("%s/forged-wt", tmp)
	os.make_directory_all(forged_wt)
	_ = os.write_entire_file(
		fmt.tprintf("%s/.git", forged_wt),
		transmute([]u8)fmt.tprintf("gitdir: %s/worktrees/nonexistent\n", main_git),
	)
	forged_real := fs_real(forged_wt)
	testing.expect_value(t, scope_canonical_repo_root(forged_wt, context.temp_allocator), forged_real)
	// Even pointing at a real worktree gitdir belonging to `live_wt` must NOT spoof `main_real`.
	_ = os.write_entire_file(
		fmt.tprintf("%s/.git", forged_wt),
		transmute([]u8)fmt.tprintf("gitdir: %s\n", wt_git_dir),
	)
	scope_canonical_project_cache_reset()
	testing.expect_value(t, scope_canonical_repo_root(forged_wt, context.temp_allocator), forged_real)

	// 2. Deleted `<parent>/<repo>-worktrees/<slug>` path when `<parent>/<repo>` exists on disk.
	deleted_wt := fmt.tprintf("%s/deckhand-worktrees/old-deleted-branch", tmp)
	testing.expect_value(t, scope_canonical_repo_root(deleted_wt, context.temp_allocator), main_real)

	// 3. Deleted `<parent>/<repo>-worktrees/<slug>` synthetic path even when parent repo is absent on disk.
	testing.expect_value(t, scope_canonical_repo_root("/nonexistent/projects/alpha-worktrees/pr-42", context.temp_allocator), "/nonexistent/projects/alpha")

	// 4. Normal repo path stays unchanged.
	testing.expect_value(t, scope_canonical_repo_root(main_repo, context.temp_allocator), main_real)

	// 5. Standalone repo with its own `.git/` directory inside a `*-worktrees/` parent must NEVER be rewritten!
	standalone := fmt.tprintf("%s/git-worktrees/api", tmp)
	os.make_directory_all(fmt.tprintf("%s/.git", standalone))
	standalone_real := fs_real(standalone)
	testing.expect_value(t, scope_canonical_repo_root(standalone, context.temp_allocator), standalone_real)

	// 6. Live worktree subpath and deleted `-worktrees/<slug>/<subpath>` preserve subpaths identically.
	live_wt_sub := fmt.tprintf("%s/sub/pkg", live_wt)
	os.make_directory_all(live_wt_sub)
	want_sub := fmt.tprintf("%s/sub/pkg", main_real)
	testing.expect_value(t, scope_canonical_repo_root(live_wt_sub, context.temp_allocator), want_sub)
	deleted_wt_sub := fmt.tprintf("%s/deckhand-worktrees/old-deleted-branch/sub/pkg", tmp)
	testing.expect_value(t, scope_canonical_repo_root(deleted_wt_sub, context.temp_allocator), want_sub)

	// 7. Reader/writer consistency: scope scoped to main repo matches live worktree (no commondir) and deleted worktree.
	sc_main, sc_err := scope_parse_csv_fields(main_real, "", "")
	testing.expect_value(t, sc_err, "")
	testing.expect(t, scope_matches(sc_main, live_wt, "claude", "claude-sonnet-4-5"), "scope_matches must match live .git-file worktree")
	testing.expect(t, scope_matches(sc_main, deleted_wt, "claude", "claude-sonnet-4-5"), "scope_matches must match deleted -worktrees/ path")
	testing.expect(t, !scope_matches(sc_main, standalone, "claude", "claude-sonnet-4-5"), "scope_matches must NOT match unrelated standalone repo")
	testing.expect(t, !scope_matches(sc_main, forged_wt, "claude", "claude-sonnet-4-5"), "scope_matches must NOT match forged .git-file worktree")

	// 8. Regression (P2): an ancestor `.git/` directory (e.g. ~/.git dotfiles repo) must NOT
	// block the deleted-worktree `-worktrees/` fallback when the worktree path no longer exists!
	os.make_directory_all(fmt.tprintf("%s/.git", tmp))
	scope_canonical_project_cache_reset()
	testing.expect_value(t, scope_canonical_repo_root(deleted_wt, context.temp_allocator), main_real)
	testing.expect_value(t, scope_canonical_repo_root(deleted_wt_sub, context.temp_allocator), want_sub)
	testing.expect_value(t, scope_canonical_repo_root(standalone, context.temp_allocator), standalone_real)

	// 9. Claude's `<synthetic>` model placeholder normalizes to "".
	testing.expect_value(t, scope_normalize_model("<synthetic>", context.temp_allocator), "")
	testing.expect_value(t, scope_normalize_model("  <SYNTHETIC> ", context.temp_allocator), "")
}
