package core

// Loop v4 Service-Enforced Phone Merge Engine.
//
// Enforces every service-side gate for merging a Fix or explicit reviewed Revert PR from a
// paired phone/web browser or local Mac UI, failing closed to Continue_On_Mac whenever any
// condition is missing, stale, ambiguous, or changed since preview:
//   1. Eligible registered local project resolution (`loop_repo_resolve`): local .Projects only,
//      verified git checkout (`wt_verified`), canonical GitHub `owner/repo` from remote `origin`,
//      never trusting an arbitrary PR URL's owner/repo.
//   2. Pure deterministic protected-path classifier (`loop_path_protected`, `loop_pr_paths_check`):
//      blocks `.git`, `.github/**`, `.pi/**`, `.claude/**`, `.codex/**`, `.copilot/**`, `.env*`,
//      `AGENTS.md`/`CLAUDE.md` at any depth, shell rc files, Deckhand jobs/atlas/credential paths,
//      `src/holder/`, `src/holderwire/`, `src/trust/`, traversal (`..`), absolute paths, and symlinks.
//   3. Pure decision gate (`loop_merge_evaluate`): checks open attempt, stored PR readiness, live
//      freshness TTL, open/non-draft/mergeable PR, exact 40-hex head/base SHAs, known diff <= 400
//      changed lines (overflow-safe), complete file manifest with zero protected paths, green CI at
//      exact head, independent reviewer approval at exact head, and (on confirmation) exact match
//      of every bound preview field including moved-base detection (`base_sha`).
//   4. Durable one-use merge intent store (`<home_root>/loop/merge-intents.json`, 0600 via
//      `json_store`): issues 64-bit CSPRNG hex tokens bound to a preview snapshot; persists
//      `state = "pending", token_spent = true` BEFORE executing `merge_fn` (`gh pr merge --squash
//      --match-head-commit`); never retries automatically on crash or ambiguous outcome; records
//      confirmed merges in `loop_findings.odin` via `loop_fix_merged`.

import "base:runtime"
import "core:crypto"
import "core:encoding/hex"
import "core:encoding/json"
import "core:fmt"
import "core:mem/virtual"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:time"
import jg "../jsonguard"

LOOP_MERGE_PROBE_TTL :: i64(15 * 60) // 15 minutes
LOOP_MERGE_PREVIEW_TTL :: i64(15 * 60) // 15 minutes
LOOP_MERGE_INTENTS_VERSION :: 1
LOOP_MERGE_INTENTS_MAX :: 256
LOOP_MERGE_INTENTS_FILE_MAX :: 1 << 20
LOOP_GH_TIMEOUT :: 20 * time.Second
LOOP_GH_FILES_PAGE_LIMIT :: 100
LOOP_GH_OUTPUT_MAX :: 2 << 20 // 2 MiB hard stdout/stderr cap for gh subprocesses

Loop_Merge_Outcome :: enum u8 {
	Continue_On_Mac,
	Preview_Ready,
	Confirm_Allowed,
}

Loop_Resolved_Repo :: struct {
	project_id:   u64,
	name:         string, // requested repo key
	cwd:          string, // canonical realpath of the registered local checkout
	common_dir:   string, // canonical realpath of the verified common .git dir
	owner_repo:   string, // canonical lowercase "owner/repo" from remote origin
	default_base: string, // default base branch if known (e.g. "main")
}

Loop_PR_Live_State :: struct {
	owner_repo:        string,
	pr_number:         int,
	url:               string,
	state:             string, // "open" | "closed" | "merged"
	is_draft:          bool,
	mergeable:         bool,
	base_ref:          string,
	base_sha:          string,
	head_sha:          string,
	additions:         int,
	deletions:         int,
	size_known:        bool,
	files:             []string,
	files_complete:    bool,
	ci_state:          string, // "" | "pending" | "success" | "failure"
	ci_sha:            string,
	review_decision:   string, // "" | "approve" | "changes"
	review_sha:        string,
	reviewer_distinct: bool,
	fetched_at:        i64,
	// Optional extra live facts (zero-value safe so callers omitting them still work):
	head_ref:          string,
	head_repo:         string,   // non-empty and != owner_repo => fork PR (refused)
	previous_files:    []string, // rename source paths (also checked for protected paths)
	has_symlink:       bool,     // true if any changed file is a symlink (mode 120000)
	has_submodule:     bool,     // true if any changed file is a git submodule (mode 160000)
	diff_incomplete:   bool,     // true if PR unified diff was unavailable or truncated
	checks_incomplete: bool,     // true if CI check suites / status / pagination were incomplete
	rename_incomplete: bool,     // true if rename metadata was missing/truncated
	expected_base_ref: string,   // non-empty => live.base_ref must match
	extra_protected:   []string, // optional repo-specific protected path prefixes
}

Loop_Merge_Preview :: struct {
	merge_token: string, // 16 lowercase hex chars (64-bit CSPRNG)
	finding_id:  string,
	finding_v:   u64,
	attempt_n:   int,
	is_revert:   bool,
	reverts_sha: string,
	owner_repo:  string,
	pr_number:   int,
	pr_url:      string,
	base_ref:    string,
	base_sha:    string,
	head_sha:    string,
	additions:   int,
	deletions:   int,
	review_sha:  string,
	ci_sha:      string,
	files_hash:  string,
	issued_at:   i64,
	expires_at:  i64,
	token_spent: bool,
}

Loop_Merge_Gate :: struct {
	outcome:         Loop_Merge_Outcome,
	reason:          string,
	protected_paths: []string,
}

Loop_Merge_Intent :: struct {
	token:        string,
	state:        string, // "preview" | "pending" | "merged" | "failed"
	token_spent:  bool,
	preview:      Loop_Merge_Preview,
	requested_by: string,
	confirmed_by: string,
	confirmed_at: i64,
	finished_at:  i64,
	merged_sha:   string,
	error:        string,
}

Loop_Merge_Exec_Status :: enum u8 {
	Merged,    // confirmed merged with exact 40-hex merged_sha
	Refused,   // explicit pre-merge refusal (PR did not merge)
	Ambiguous, // timeout / crash / unknown outcome (intent stays pending; NEVER auto-retry)
}

Loop_Merge_Exec_Result :: struct {
	status:     Loop_Merge_Exec_Status,
	merged_sha: string,
	error:      string,
}

Loop_Merge_Preview_Result :: struct {
	gate:    Loop_Merge_Gate,
	preview: Loop_Merge_Preview,
	live:    Loop_PR_Live_State,
}

Loop_Merge_Confirm_Result :: struct {
	ok:         bool,
	gate:       Loop_Merge_Gate,
	merged_sha: string,
	ambiguous:  bool,
	intent_id:  string,
	error:      string,
}

// Injectable adapters (nil => real git/gh implementation; tests inject deterministic fakes).
Loop_Remote_Fn :: #type proc(cwd: string, allocator := context.temp_allocator) -> (remote_url: string, ok: bool)
Loop_PR_Probe_Fn :: #type proc(repo: Loop_Resolved_Repo, pr_number: int, now: i64, allocator := context.temp_allocator) -> (live: Loop_PR_Live_State, err: string)
Loop_PR_Merge_Fn :: #type proc(repo: Loop_Resolved_Repo, pr_number: int, head_sha: string, allocator := context.temp_allocator) -> Loop_Merge_Exec_Result

// ---- caller authority & formatting helpers ----

// Paired phone/web browser or local Mac/hub owner UI ONLY.
// Refuses agents (.Panel, .App, .Tab_Host), mods (.Mod), jobs (.Control with job_run),
// control (.Control), scripts (.Script), internal (.Internal), and zero (.None).
loop_owner_caller_ok :: proc(caller: Caller) -> bool {
	return caller.kind == .UI && caller.tab_id == 0 && caller.job_run == 0 && caller.mod_id == "" && !caller.claude
}

loop_owner_actor :: proc(caller: Caller) -> string {
	if caller_from_web(caller) do return "user (phone)"
	if caller_from_hub(caller) do return "user (hub)"
	return "user (mac)"
}

@(private = "file")
loop_hex_lower_ok :: proc(s: string, want_len: int) -> bool {
	if len(s) != want_len do return false
	for c in transmute([]u8)s do if !(c >= '0' && c <= '9' || c >= 'a' && c <= 'f') do return false
	return true
}

loop_merge_sha_full :: proc(s: string) -> bool {
	return loop_hex_lower_ok(s, 40)
}

loop_merge_token_ok :: proc(tok: string) -> bool {
	return loop_hex_lower_ok(tok, 16)
}

@(private = "file")
loop_gh_ident_ok :: proc(part: string) -> bool {
	if part == "" || len(part) > 100 || part == "." || part == ".." do return false
	for c in transmute([]u8)part {
		if !((c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '-' || c == '_' || c == '.') {
			return false
		}
	}
	return true
}

// Validates and canonicalizes a GitHub "owner/repo" string (lowercase).
loop_github_owner_repo_canonical :: proc(raw: string, allocator := context.temp_allocator) -> (canon: string, ok: bool) {
	s := strings.trim_space(raw)
	if s == "" || len(s) > 201 do return "", false
	slash := strings.index_byte(s, '/')
	if slash <= 0 || slash >= len(s) - 1 do return "", false
	owner := s[:slash]
	repo := s[slash + 1:]
	if strings.index_byte(repo, '/') >= 0 do return "", false
	if !loop_gh_ident_ok(owner) || !loop_gh_ident_ok(repo) do return "", false
	return strings.to_lower(s, allocator), true
}

loop_github_owner_repo_ok :: proc(raw: string) -> bool {
	_, ok := loop_github_owner_repo_canonical(raw, context.temp_allocator)
	return ok
}

// Parses a canonical GitHub remote URL (https://github.com/o/r[.git], git@github.com:o/r[.git],
// or ssh://git@github.com/o/r[.git]) into lowercase "owner/repo". Refuses credentials in URL,
// queries, fragments, extra path segments, or non-github.com hosts.
loop_git_remote_owner_repo :: proc(remote_url: string, allocator := context.temp_allocator) -> (owner_repo: string, ok: bool) {
	u := strings.trim_space(remote_url)
	if u == "" || len(u) > 300 || strings.contains_any(u, "?#\r\n\t ") do return "", false
	rest := ""
	switch {
	case strings.has_prefix(u, "https://github.com/"):
		rest = u[len("https://github.com/"):]
		if strings.index_byte(rest, '@') >= 0 do return "", false
	case strings.has_prefix(u, "git@github.com:"):
		rest = u[len("git@github.com:"):]
	case strings.has_prefix(u, "ssh://git@github.com/"):
		rest = u[len("ssh://git@github.com/"):]
	case:
		return "", false
	}
	rest = strings.trim_suffix(rest, "/")
	rest = strings.trim_suffix(rest, ".git")
	return loop_github_owner_repo_canonical(rest, allocator)
}

// Parses a canonical GitHub PR URL: https://github.com/<owner>/<repo>/pull/<n>.
loop_pr_url_parse :: proc(url: string, allocator := context.temp_allocator) -> (owner_repo: string, number: int, ok: bool) {
	if !strings.has_prefix(url, "https://github.com/") || len(url) > 300 do return "", 0, false
	if strings.contains_any(url, "?#\r\n\t @") do return "", 0, false
	parts := strings.split(url[len("https://github.com/"):], "/", context.temp_allocator)
	if len(parts) != 4 || parts[2] != "pull" || parts[3] == "" || len(parts[3]) > 9 do return "", 0, false
	if !loop_gh_ident_ok(parts[0]) || !loop_gh_ident_ok(parts[1]) do return "", 0, false
	n := 0
	for c in transmute([]u8)parts[3] {
		if c < '0' || c > '9' do return "", 0, false
		n = n * 10 + int(c - '0')
	}
	if n <= 0 do return "", 0, false
	or := strings.to_lower(strings.concatenate({parts[0], "/", parts[1]}, context.temp_allocator), allocator)
	return or, n, true
}

@(private = "package")
loop_finding_open_attempt :: proc(f: Finding) -> int {
	n := len(f.attempts)
	return n > 0 && f.attempts[n - 1].end == "" ? n - 1 : -1
}

// ---- 1. Eligible Registered Repo Resolution ----

@(private = "file")
loop_git_remote_origin :: proc(cwd: string, allocator := context.temp_allocator) -> (string, bool) {
	out, ok := git_run(cwd, "remote", "get-url", "origin")
	if !ok do return "", false
	s := strings.trim_space(out)
	if s == "" do return "", false
	return strings.clone(s, allocator), true
}

@(private = "file")
loop_git_default_base :: proc(cwd: string, allocator := context.temp_allocator) -> string {
	out, ok := git_run(cwd, "symbolic-ref", "-q", "--short", "refs/remotes/origin/HEAD")
	if !ok do return ""
	s := strings.trim_prefix(strings.trim_space(out), "origin/")
	return s != "" ? strings.clone(s, allocator) : ""
}

@(private = "file")
loop_repo_short_matches :: proc(repo_key, proj_name, cwd, owner_repo: string) -> bool {
	if proj_name != "" && strings.equal_fold(repo_key, proj_name) do return true
	if cwd != "" && strings.equal_fold(repo_key, filepath.base(strings.trim_right(cwd, "/"))) do return true
	if slash := strings.index_byte(owner_repo, '/'); slash >= 0 && slash + 1 < len(owner_repo) {
		if strings.equal_fold(repo_key, owner_repo[slash + 1:]) do return true
	}
	return false
}

// Maps finding.repo strictly against Deckhand's registered local .Projects:
//   - group == .Projects
//   - local machine (machine == 0 && id_machine(id) == 0)
//   - !missing && !temp
//   - valid canonical fs_real checkout with verified common git dir (`wt_verified`)
//   - canonical GitHub owner/repo from remote `origin`
// Refuses unregistered, missing, temp, remote-machine, non-git, non-GitHub, or ambiguous repos.
loop_repo_resolve :: proc(
	repo_key: string,
	projects: []Project = nil,
	remote_fn: Loop_Remote_Fn = nil,
	allocator := context.temp_allocator,
) -> (resolved: Loop_Resolved_Repo, reason: string) {
	key := strings.trim_space(repo_key)
	if key == "" do return {}, "Continue on Mac: finding has no registered repository"
	for c in transmute([]u8)key do if c < 0x20 || c == 0x7f do return {}, "Continue on Mac: invalid repository name"

	want_full := strings.index_byte(key, '/') >= 0
	want_canon := ""
	if want_full {
		ok: bool
		want_canon, ok = loop_github_owner_repo_canonical(key, context.temp_allocator)
		if !ok do return {}, "Continue on Mac: invalid GitHub owner/repo"
	} else if key == "." || key == ".." {
		return {}, "Continue on Mac: invalid repository name"
	}

	list := projects != nil ? projects : state.projects[:]
	get_remote := remote_fn
	if get_remote == nil do get_remote = loop_git_remote_origin

	matched := false
	ineligible_reason := ""

	for p in list {
		// Check whether an ineligible project matches by name/folder so we report a specific reason.
		name_hit := !want_full && loop_repo_short_matches(key, p.name, p.cwd, "")
		if p.group != .Projects {
			if name_hit && ineligible_reason == "" do ineligible_reason = "Continue on Mac: target is not a registered Project"
			continue
		}
		if p.machine != 0 || id_machine(p.id) != 0 {
			if name_hit && ineligible_reason == "" do ineligible_reason = "Continue on Mac: repo is on a remote machine"
			continue
		}
		if p.missing {
			if name_hit && ineligible_reason == "" do ineligible_reason = "Continue on Mac: registered repo checkout is missing"
			continue
		}
		if p.temp {
			if name_hit && ineligible_reason == "" do ineligible_reason = "Continue on Mac: repo is a temporary checkout"
			continue
		}
		if p.cwd == "" do continue

		real_cwd := fs_real(p.cwd)
		if real_cwd == "" || !os.is_dir(real_cwd) {
			if name_hit && ineligible_reason == "" do ineligible_reason = "Continue on Mac: registered repo checkout is missing"
			continue
		}
		common := wt_verified(real_cwd)
		if common == "" {
			if name_hit && ineligible_reason == "" do ineligible_reason = "Continue on Mac: registered project is not a verified git checkout"
			continue
		}
		remote_url, rok := get_remote(real_cwd, context.temp_allocator)
		if !rok {
			if name_hit && ineligible_reason == "" do ineligible_reason = "Continue on Mac: repo has no origin remote"
			continue
		}
		owner_repo, gok := loop_git_remote_owner_repo(remote_url, context.temp_allocator)
		if !gok {
			if name_hit && ineligible_reason == "" do ineligible_reason = "Continue on Mac: repo origin is not a canonical GitHub repository"
			continue
		}

		hit := want_full ? (owner_repo == want_canon) : loop_repo_short_matches(key, p.name, real_cwd, owner_repo)
		if !hit do continue

		if matched {
			// Two checkouts of the exact same verified repository are fine; different repos are ambiguous.
			if resolved.common_dir != common || resolved.owner_repo != owner_repo {
				delete(resolved.name, allocator)
				delete(resolved.cwd, allocator)
				delete(resolved.common_dir, allocator)
				delete(resolved.owner_repo, allocator)
				delete(resolved.default_base, allocator)
				return {}, "Continue on Mac: ambiguous registered repository match"
			}
			continue
		}
		base := loop_git_default_base(real_cwd, context.temp_allocator)
		resolved = {
			project_id   = p.id,
			name         = strings.clone(key, allocator),
			cwd          = strings.clone(real_cwd, allocator),
			common_dir   = strings.clone(common, allocator),
			owner_repo   = strings.clone(owner_repo, allocator),
			default_base = base != "" ? strings.clone(base, allocator) : "",
		}
		matched = true
	}

	if !matched {
		if ineligible_reason != "" do return {}, ineligible_reason
		return {}, "Continue on Mac: repo is not an eligible registered local Deckhand project"
	}
	return resolved, ""
}

// ---- 2. Protected-Path Policy ----

@(private = "file")
LOOP_PROTECTED_DIRS := [?]string{
	".git", ".github", ".pi", ".claude", ".codex", ".copilot", ".deckhand",
	".ssh", ".aws", ".gnupg", ".kube", ".docker", ".azure", ".password-store",
	"credential", "credentials", "secret", "secrets", "token", "tokens",
	".secret", ".secrets",
}

@(private = "file")
LOOP_PROTECTED_ROOT_PREFIXES := [?]string{
	"jobs", "atlas", ".jobs", ".atlas",
	"src/holder", "src/holderwire", "src/trust",
	"scripts/entitlements",
}

@(private = "file")
LOOP_PROTECTED_EXACT_ROOT_FILES := [?]string{
	"scripts/release.sh", "scripts/release-linux.sh", "scripts/sign.sh",
}

@(private = "file")
LOOP_PROTECTED_BASENAMES := [?]string{
	// Agent instructions & repo governance
	"agents.md", "claude.md", "codex.md", "copilot-instructions.md",
	"soul.md", "user.md", "memory.md", "forgotten.md", "codeowners",
	".gitmodules", ".gitattributes",
	// Shell startup / rc files
	".bashrc", ".bash_profile", ".bash_login", ".bash_logout",
	".zshrc", ".zprofile", ".zshenv", ".zlogin", ".zlogout",
	".profile", ".shrc", ".kshrc", ".cshrc", ".tcshrc", "config.fish",
	// Credential & secret files (consistent with memory_parsers.odin & settings_files.odin)
	".env", ".envrc", ".netrc", ".npmrc", ".pypirc", ".htpasswd", ".git-credentials",
	".pgpass", ".dockercfg", ".s3cfg", ".boto",
	"auth.json", "oauth.json", "credentials.json", ".credentials.json",
	"tokens.json", "secrets.json", ".claude.json", "oauth_creds.json",
	"acp_token.json", "google_accounts.json", "mcp-auth.json", "models-store.json",
}

@(private = "file")
loop_path_prefix_match :: proc(norm, prefix: string) -> bool {
	p := strings.trim_right(strings.to_lower(strings.trim_space(prefix), context.temp_allocator), "/")
	if p == "" do return false
	return norm == p || (len(norm) > len(p) && strings.has_prefix(norm, p) && norm[len(p)] == '/')
}

// Pure deterministic classifier: returns true if raw_path touches any protected path,
// traversal, absolute/tilde path, control character, agent/governance/CI/shell/credential/holder
// path, or any caller-supplied extra_protected prefix.
loop_path_protected :: proc(raw_path: string, extra_protected: []string = nil) -> (protected: bool, reason: string) {
	if strings.trim_space(raw_path) == "" do return true, "empty path"
	for c in transmute([]u8)raw_path {
		if c < 0x20 || c == 0x7f do return true, "control character in path"
	}

	// Normalize backslashes to forward slashes before checking roots or traversal.
	slash_norm, _ := strings.replace_all(raw_path, "\\", "/", context.temp_allocator)
	if strings.has_prefix(slash_norm, "/") || strings.has_prefix(slash_norm, "~") {
		return true, "absolute or home-relative path"
	}
	// Reject Windows drive-letter paths (e.g. C:/...)
	if len(slash_norm) >= 2 && slash_norm[1] == ':' && ((slash_norm[0] >= 'A' && slash_norm[0] <= 'Z') || (slash_norm[0] >= 'a' && slash_norm[0] <= 'z')) {
		return true, "drive-qualified path"
	}

	// Walk raw segments: reject any ".." traversal even if it would normalize away,
	// strip harmless leading "./" and empty segments from "//".
	clean_segs := make([dynamic]string, 0, 8, context.temp_allocator)
	for seg in strings.split(slash_norm, "/", context.temp_allocator) {
		if seg == "" || seg == "." do continue
		if seg == ".." do return true, "path traversal (..)"
		append(&clean_segs, strings.to_lower(seg, context.temp_allocator))
	}
	if len(clean_segs) == 0 do return true, "empty normalized path"

	norm := strings.join(clean_segs[:], "/", context.temp_allocator)
	base := clean_segs[len(clean_segs) - 1]

	// 1. Always-blocked directory/component names at any depth.
	for seg in clean_segs {
		for d in LOOP_PROTECTED_DIRS do if seg == d do return true, fmt.tprintf("protected directory %s", d)
	}

	// 2. Always-blocked root prefixes (Deckhand holder/trust, jobs/atlas, signing/entitlements).
	for pre in LOOP_PROTECTED_ROOT_PREFIXES {
		if loop_path_prefix_match(norm, pre) do return true, fmt.tprintf("protected area %s", pre)
	}
	for exact in LOOP_PROTECTED_EXACT_ROOT_FILES {
		if norm == exact do return true, fmt.tprintf("protected release script %s", exact)
	}
	if strings.has_prefix(norm, "schema/released-") {
		return true, "protected grow-only API schema"
	}

	// 3. Always-blocked basenames at any depth (.env*, AGENTS.md, CLAUDE.md, shell rc, credentials).
	if strings.has_prefix(base, ".env") do return true, "protected environment file (.env*)"
	if strings.has_prefix(base, ".claude.json.") do return true, "protected Claude credential file"
	if strings.has_prefix(base, "cursor-sdk") && strings.has_suffix(base, ".json") do return true, "protected sign-in file"
	for bn in LOOP_PROTECTED_BASENAMES {
		if base == bn do return true, fmt.tprintf("protected file %s", bn)
	}
	if secret_looking_name(base) do return true, "credential or secret file"
	if memory_tool_path_is_secret(norm, "", "") do return true, "credential or secret path"

	// 4. Optional repo-specific protected prefixes.
	for ep in extra_protected {
		if loop_path_prefix_match(norm, ep) do return true, fmt.tprintf("protected prefix %s", ep)
	}
	return false, ""
}

// Checks every path in files against loop_path_protected (and, when checkout_root != "",
// verifies any existing on-disk path is not a symlink and stays within checkout_root).
// Returns deduplicated offending paths in allocator.
loop_pr_paths_check :: proc(
	files: []string,
	extra_protected: []string = nil,
	checkout_root := "",
	allocator := context.temp_allocator,
) -> (offending: []string) {
	seen := make(map[string]bool, context.temp_allocator)
	out := make([dynamic]string, 0, len(files), allocator)
	real_root := checkout_root != "" ? fs_real(checkout_root) : ""

	for raw in files {
		if raw in seen do continue
		hit, _ := loop_path_protected(raw, extra_protected)
		if !hit && real_root != "" {
			// Walk EVERY ancestor directory component up to the leaf under checkout_root via lstat
			// so a brand-new file added beneath an existing symlinked directory is caught even when
			// the leaf itself does not yet exist locally (ENOENT).
			norm_rel, _ := strings.replace_all(raw, "\\", "/", context.temp_allocator)
			root_trim := strings.trim_right(real_root, "/")
			cur := root_trim
			for seg in strings.split(norm_rel, "/", context.temp_allocator) {
				if seg == "" || seg == "." do continue
				cur = strings.concatenate({cur, "/", seg}, context.temp_allocator)
				st: posix.stat_t
				if posix.lstat(strings.clone_to_cstring(cur, context.temp_allocator), &st) == .OK {
					if posix.S_ISLNK(st.st_mode) {
						hit = true
						break
					}
					rp := fs_real(cur)
					if rp == "" || !wt_within(rp, real_root) {
						hit = true
						break
					}
					if len(rp) > len(real_root) + 1 {
						rel_real := rp[len(real_root) + 1:]
						if rhit, _ := loop_path_protected(rel_real, extra_protected); rhit {
							hit = true
							break
						}
					}
				} else {
					eno := posix.errno()
					if eno == .ENOENT || eno == .ENOTDIR {
						break
					}
					// Any non-ENOENT error (e.g. ELOOP, EACCES) fails closed.
					hit = true
					break
				}
			}
		}
		if hit {
			seen[raw] = true
			append(&out, strings.clone(raw, allocator))
		}
	}
	return out[:]
}

// Deterministic SHA-256 digest of the sorted changed file manifest (files + previous_files),
// binding confirmation to the exact file set shown at preview time.
loop_files_manifest_hash :: proc(files, previous_files: []string, allocator := context.temp_allocator) -> string {
	f_copy := make([]string, len(files), context.temp_allocator)
	copy(f_copy, files)
	slice.sort(f_copy)
	p_copy := make([]string, len(previous_files), context.temp_allocator)
	copy(p_copy, previous_files)
	slice.sort(p_copy)

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, "F:")
	for f in f_copy {
		strings.write_string(&b, f)
		strings.write_byte(&b, 0)
	}
	strings.write_string(&b, "P:")
	for p in p_copy {
		strings.write_string(&b, p)
		strings.write_byte(&b, 0)
	}
	return customization_sha256_hex(strings.to_string(b), allocator)
}

// ---- 3. Pure Decision Gate ----

@(private = "file")
loop_gate_mac :: proc(reason: string, protected: []string = nil, allocator := context.temp_allocator) -> Loop_Merge_Gate {
	return {
		outcome         = .Continue_On_Mac,
		reason          = strings.clone(reason, allocator),
		protected_paths = protected,
	}
}

// Pure fail-closed Phone Merge decision gate.
// When preview_ref == nil: evaluates whether a new phone merge preview may be shown (.Preview_Ready).
// When preview_ref != nil: evaluates BOTH fresh eligibility AND exact binding to every field of
// preview_ref (finding_id, finding_v, attempt_n, is_revert, reverts_sha, owner_repo, pr_number,
// pr_url, base_ref, base_sha, head_sha, additions, deletions, review_sha, ci_sha, files_hash,
// expiry, and unspent token) before returning .Confirm_Allowed.
loop_merge_evaluate :: proc(
	finding: Finding,
	repo_ok: bool,
	live: Loop_PR_Live_State,
	now: i64,
	preview_ref: ^Loop_Merge_Preview = nil,
	expected_owner_repo := "",
	checkout_root := "",
	allocator := context.temp_allocator,
) -> Loop_Merge_Gate {
	if !loop_id_ok(finding.id) || finding.v == 0 || (finding.case_id == "" && finding.seed == "") {
		return loop_gate_mac("Continue on Mac: invalid finding", nil, allocator)
	}
	if finding.decision.kind != "" {
		return loop_gate_mac("Continue on Mac: finding is put off or decided", nil, allocator)
	}
	k := loop_finding_open_attempt(finding)
	if k < 0 {
		return loop_gate_mac("Continue on Mac: no open fix or revert attempt", nil, allocator)
	}
	a := finding.attempts[k]
	if a.revert && !loop_merge_sha_full(a.reverts) {
		return loop_gate_mac("Continue on Mac: revert target commit is missing", nil, allocator)
	}
	if a.pr.number <= 0 || a.pr.head_sha == "" {
		return loop_gate_mac("Continue on Mac: no PR recorded for current attempt", nil, allocator)
	}
	if ready_err := loop_fix_merge_ready(finding); ready_err != "" {
		return loop_gate_mac(fmt.tprintf("Continue on Mac: %s", ready_err), nil, allocator)
	}
	stored_or, stored_num, stored_ok := loop_pr_url_parse(a.pr.url, context.temp_allocator)
	if !stored_ok || stored_num != a.pr.number {
		return loop_gate_mac("Continue on Mac: recorded PR URL is not canonical", nil, allocator)
	}

	if !repo_ok || strings.trim_space(finding.repo) == "" {
		return loop_gate_mac("Continue on Mac: repo is not an eligible registered local project", nil, allocator)
	}
	canon_or, or_ok := loop_github_owner_repo_canonical(live.owner_repo, context.temp_allocator)
	if !or_ok {
		return loop_gate_mac("Continue on Mac: invalid live PR repository", nil, allocator)
	}
	if expected_owner_repo != "" {
		exp_or, exp_ok := loop_github_owner_repo_canonical(expected_owner_repo, context.temp_allocator)
		if !exp_ok || exp_or != canon_or {
			return loop_gate_mac("Continue on Mac: PR repository does not match registered repo", nil, allocator)
		}
	}
	if strings.index_byte(finding.repo, '/') >= 0 {
		fr_or, fr_ok := loop_github_owner_repo_canonical(finding.repo, context.temp_allocator)
		if !fr_ok || fr_or != canon_or {
			return loop_gate_mac("Continue on Mac: PR repository does not match finding repo", nil, allocator)
		}
	}
	if stored_or != canon_or {
		return loop_gate_mac("Continue on Mac: recorded PR owner/repo does not match registered repo", nil, allocator)
	}

	live_url_or, live_url_num, lu_ok := loop_pr_url_parse(live.url, context.temp_allocator)
	if !lu_ok || live_url_or != canon_or || live_url_num != live.pr_number {
		return loop_gate_mac("Continue on Mac: live PR URL does not match repository or PR number", nil, allocator)
	}
	if live.pr_number <= 0 || live.pr_number != a.pr.number {
		return loop_gate_mac("Continue on Mac: PR number does not match current attempt", nil, allocator)
	}
	// Fail closed on deleted-fork / missing head_repo or cross-repo fork PRs.
	hr_or, hr_ok := loop_github_owner_repo_canonical(live.head_repo, context.temp_allocator)
	if !hr_ok || hr_or != canon_or {
		return loop_gate_mac("Continue on Mac: fork or missing-source pull requests must be merged on Mac", nil, allocator)
	}

	// Freshness TTL
	if now <= 0 || live.fetched_at <= 0 || live.fetched_at > now || now - live.fetched_at > LOOP_MERGE_PROBE_TTL {
		return loop_gate_mac("Continue on Mac: live PR probe is missing or stale", nil, allocator)
	}

	// Live PR state
	if strings.to_lower(strings.trim_space(live.state), context.temp_allocator) != "open" {
		return loop_gate_mac("Continue on Mac: PR is not open", nil, allocator)
	}
	if live.is_draft {
		return loop_gate_mac("Continue on Mac: PR is a draft", nil, allocator)
	}
	if !live.mergeable {
		return loop_gate_mac("Continue on Mac: PR is not mergeable", nil, allocator)
	}
	if strings.trim_space(live.base_ref) == "" {
		return loop_gate_mac("Continue on Mac: PR base branch is unknown", nil, allocator)
	}
	if live.expected_base_ref != "" && live.base_ref != live.expected_base_ref {
		return loop_gate_mac("Continue on Mac: PR targets unexpected base branch", nil, allocator)
	}
	if !loop_merge_sha_full(live.base_sha) {
		return loop_gate_mac("Continue on Mac: PR base commit is not a full 40-hex SHA", nil, allocator)
	}
	if !loop_merge_sha_full(live.head_sha) {
		return loop_gate_mac("Continue on Mac: PR head commit is not a full 40-hex SHA", nil, allocator)
	}
	if live.head_sha != a.pr.head_sha {
		return loop_gate_mac("Continue on Mac: PR head commit changed since attempt synced", nil, allocator)
	}

	// Diff size (overflow-safe)
	if !live.size_known {
		return loop_gate_mac("Continue on Mac: PR diff size is unknown", nil, allocator)
	}
	if live.additions < 0 || live.deletions < 0 {
		return loop_gate_mac("Continue on Mac: invalid PR diff size", nil, allocator)
	}
	if live.additions > LOOP_MERGE_LINES_MAX || live.deletions > LOOP_MERGE_LINES_MAX || live.additions > LOOP_MERGE_LINES_MAX - live.deletions {
		return loop_gate_mac(fmt.tprintf("Continue on Mac: PR exceeds %d changed lines", LOOP_MERGE_LINES_MAX), nil, allocator)
	}

	// File manifest & protected paths
	if !live.files_complete || live.rename_incomplete || live.diff_incomplete {
		return loop_gate_mac("Continue on Mac: PR file list or diff is incomplete", nil, allocator)
	}
	if live.has_symlink {
		return loop_gate_mac("Continue on Mac: PR touches a symlink", nil, allocator)
	}
	if live.has_submodule {
		return loop_gate_mac("Continue on Mac: PR touches a git submodule", nil, allocator)
	}
	if len(live.files) == 0 {
		return loop_gate_mac("Continue on Mac: PR has no changed files", nil, allocator)
	}
	all_paths := make([]string, len(live.files) + len(live.previous_files), context.temp_allocator)
	copy(all_paths[:len(live.files)], live.files)
	copy(all_paths[len(live.files):], live.previous_files)
	offending := loop_pr_paths_check(all_paths, live.extra_protected, checkout_root, allocator)
	if len(offending) > 0 {
		return loop_gate_mac(
			fmt.tprintf("Continue on Mac: PR touches protected path(s): %s", strings.join(offending, ", ", context.temp_allocator)),
			offending,
			allocator,
		)
	}

	// CI & independent review at exact head
	if live.checks_incomplete || live.ci_state != "success" || live.ci_sha != live.head_sha {
		return loop_gate_mac("Continue on Mac: CI has not passed at the exact PR head", nil, allocator)
	}
	if live.review_decision != "approve" || live.review_sha != live.head_sha || !live.reviewer_distinct {
		return loop_gate_mac("Continue on Mac: independent reviewer approval is required at the exact PR head", nil, allocator)
	}

	// Preview mode ends here.
	if preview_ref == nil {
		return {outcome = .Preview_Ready}
	}

	// Confirmation mode: bind strictly against the retained preview snapshot.
	pv := preview_ref^
	if !loop_merge_token_ok(pv.merge_token) || pv.token_spent {
		return loop_gate_mac("Continue on Mac: merge confirmation token is spent or invalid", nil, allocator)
	}
	if pv.issued_at <= 0 || pv.expires_at <= pv.issued_at || now < pv.issued_at || now > pv.expires_at {
		return loop_gate_mac("Continue on Mac: merge preview expired; request a fresh preview", nil, allocator)
	}
	if pv.finding_id != finding.id || pv.finding_v != finding.v {
		return loop_gate_mac("Continue on Mac: finding changed since preview", nil, allocator)
	}
	if pv.attempt_n != a.n || pv.is_revert != a.revert || pv.reverts_sha != a.reverts {
		return loop_gate_mac("Continue on Mac: attempt changed since preview", nil, allocator)
	}
	if pv.owner_repo != canon_or || pv.pr_number != live.pr_number || pv.pr_url != live.url {
		return loop_gate_mac("Continue on Mac: PR identity changed since preview", nil, allocator)
	}
	if pv.base_ref != live.base_ref || pv.base_sha != live.base_sha {
		return loop_gate_mac("Continue on Mac: base branch moved since preview; refresh preview", nil, allocator)
	}
	if pv.head_sha != live.head_sha {
		return loop_gate_mac("Continue on Mac: PR head changed since preview; refresh preview", nil, allocator)
	}
	if pv.additions != live.additions || pv.deletions != live.deletions {
		return loop_gate_mac("Continue on Mac: PR diff size changed since preview", nil, allocator)
	}
	if pv.review_sha != live.review_sha || pv.ci_sha != live.ci_sha {
		return loop_gate_mac("Continue on Mac: review or CI commit changed since preview", nil, allocator)
	}
	cur_manifest := loop_files_manifest_hash(live.files, live.previous_files, context.temp_allocator)
	if !loop_hex_lower_ok(pv.files_hash, 64) || pv.files_hash != cur_manifest {
		return loop_gate_mac("Continue on Mac: PR file list changed since preview", nil, allocator)
	}
	return {outcome = .Confirm_Allowed}
}

// ---- 4. Live GitHub CLI Adapter (allowlisted env, bounded timeout + cap, pure JSON & diff parser) ----

@(private = "file")
LOOP_GH_ENV_ALLOW := [?]string{
	"HOME", "PATH", "TMPDIR", "XDG_CONFIG_HOME",
	"GH_CONFIG_DIR", "LANG", "LC_ALL",
	"SSL_CERT_FILE", "SSL_CERT_DIR", "HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY",
}

// Builds an allowlisted environment for `gh` without leaking Deckhand tokens or agent keys,
// explicitly pinning GH_HOST=github.com so an ambient GHE corporate host can never be targeted.
@(private = "package")
loop_gh_env :: proc(allocator := context.temp_allocator) -> []string {
	out := make([dynamic]string, 0, 16, allocator)
	for entry in child_base_env() {
		k, sep, _ := strings.partition(entry, "=")
		if sep == "" do continue
		for allow in LOOP_GH_ENV_ALLOW {
			if k == allow {
				append(&out, strings.clone(entry, allocator))
				break
			}
		}
	}
	append(&out, "GH_HOST=github.com", "GH_PROMPT_DISABLED=1", "GIT_TERMINAL_PROMPT=0", "NO_COLOR=1")
	return out[:]
}

// Runs a `gh` subprocess with an allowlisted environment, process group isolation, timeout,
// and hard output byte cap (killing the process group and returning .Too_Big if exceeded).
@(private = "file")
loop_gh_run_capped :: proc(
	argv: []string,
	env_vars: []string,
	timeout: time.Duration,
	cap := LOOP_GH_OUTPUT_MAX,
	merge_stderr := false,
	loc := #caller_location,
) -> (out: string, code: int, status: Run_Status) {
	if len(argv) == 0 do return "", 0, .Start_Failed
	when ODIN_TEST do test_guard_argv("loop_gh_run_capped", argv, loc, allow_tools = true)

	cargv := make([]cstring, len(argv) + 1, context.temp_allocator)
	for a, i in argv do cargv[i] = strings.clone_to_cstring(a, context.temp_allocator)
	envp := posix.environ
	if env_vars != nil {
		cenv := make([]cstring, len(env_vars) + 1, context.temp_allocator)
		for e, i in env_vars do cenv[i] = strings.clone_to_cstring(e, context.temp_allocator)
		envp = raw_data(cenv)
	}

	pipe_out: [2]posix.FD
	if posix.pipe(&pipe_out) != .OK do return "", 0, .Start_Failed
	defer posix.close(pipe_out[0])
	null_fd := posix.open("/dev/null", {.RDWR, .CLOEXEC})
	if null_fd < 0 {
		posix.close(pipe_out[1])
		return "", 0, .Start_Failed
	}
	defer posix.close(null_fd)
	posix.fcntl(pipe_out[0], .SETFD, i32(posix.FD_CLOEXEC))
	posix.fcntl(pipe_out[1], .SETFD, i32(posix.FD_CLOEXEC))

	attr, fa: [512]u8
	posix_spawnattr_init(&attr)
	defer posix_spawnattr_destroy(&attr)
	posix_spawnattr_setflags(&attr, i16(POSIX_SPAWN_SETPGROUP | POSIX_SPAWN_CLOEXEC_DEFAULT))
	posix_spawnattr_setpgroup(&attr, 0)
	posix_spawn_file_actions_init(&fa)
	defer posix_spawn_file_actions_destroy(&fa)
	posix_spawn_file_actions_adddup2(&fa, i32(null_fd), 0)
	posix_spawn_file_actions_adddup2(&fa, i32(pipe_out[1]), 1)
	posix_spawn_file_actions_adddup2(&fa, i32(merge_stderr ? pipe_out[1] : null_fd), 2)

	pid: posix.pid_t
	sync.rw_mutex_shared_lock(&fork_lock)
	err := posix.posix_spawnp(&pid, cargv[0], &fa, &attr, raw_data(cargv), envp)
	sync.rw_mutex_shared_unlock(&fork_lock)
	posix.close(pipe_out[1])
	if err != .NONE do return "", 0, .Start_Failed

	b := strings.builder_make(context.temp_allocator)
	deadline := time.tick_add(time.tick_now(), timeout)
	buf: [16 << 10]u8
	open := true
	exited := false
	wstatus: i32
	status = .Ok

	for {
		if open {
			pfd := [1]posix.pollfd{{fd = pipe_out[0], events = {.IN}}}
			if posix.poll(&pfd[0], 1, 50) > 0 {
				n := posix.read(pipe_out[0], &buf[0], len(buf))
				if n <= 0 {
					open = false
				} else {
					room := cap - strings.builder_len(b)
					strings.write_bytes(&b, buf[:min(int(n), max(room, 0))])
					if int(n) > room {
						status = .Too_Big
						break
					}
				}
			}
		} else {
			time.sleep(10 * time.Millisecond)
		}
		if !exited && posix.waitpid(pid, &wstatus, {.NOHANG}) == pid do exited = true
		if exited && !open do break
		if time.tick_diff(time.tick_now(), deadline) <= 0 {
			status = .Timed_Out
			break
		}
	}

	if status == .Too_Big || status == .Timed_Out {
		posix.killpg(pid, .SIGTERM)
		grace_end := time.tick_add(time.tick_now(), changes_kill_grace)
		for !exited && time.tick_diff(time.tick_now(), grace_end) > 0 {
			if posix.waitpid(pid, &wstatus, {.NOHANG}) == pid do exited = true
			else do time.sleep(10 * time.Millisecond)
		}
		posix.killpg(pid, .SIGKILL)
		if !exited {
			for posix.waitpid(pid, &wstatus, {}) < 0 && posix.errno() == .EINTR {}
		}
		return strings.to_string(b), 0, status
	}

	switch {
	case posix.WIFEXITED(wstatus):   code = int(posix.WEXITSTATUS(wstatus))
	case posix.WIFSIGNALED(wstatus): code = 128 + int(posix.WTERMSIG(wstatus))
	}
	if code != 0 do status = .Failed
	return strings.to_string(b), code, status
}

// Pure parser over a unified git diff (from `Accept: application/vnd.github.diff`) detecting
// authoritative symlink (120000) and submodule (160000) file mode headers ONLY in diff header
// lines (between `diff --git ` and the first `@@ ` / `--- ` / `+++ ` / binary marker per file).
// Code hunk lines (e.g. `+timeout_ms = 120000`) are never inspected as mode headers.
loop_gh_diff_has_special_mode :: proc(diff_text: string) -> (has_symlink: bool, has_submodule: bool) {
	in_header := false
	rest := diff_text
	for len(rest) > 0 {
		line: string
		if nl := strings.index_byte(rest, '\n'); nl >= 0 {
			line = rest[:nl]
			rest = rest[nl + 1:]
		} else {
			line = rest
			rest = ""
		}
		line = strings.trim_suffix(line, "\r")
		if strings.has_prefix(line, "diff --git ") {
			in_header = true
			continue
		}
		if !in_header do continue
		if strings.has_prefix(line, "@@ ") ||
		   strings.has_prefix(line, "--- ") ||
		   strings.has_prefix(line, "+++ ") ||
		   strings.has_prefix(line, "Binary files ") ||
		   line == "GIT binary patch" {
			in_header = false
			continue
		}
		switch line {
		case "new file mode 120000", "old mode 120000", "new mode 120000", "deleted file mode 120000":
			has_symlink = true
		case "new file mode 160000", "old mode 160000", "new mode 160000", "deleted file mode 160000":
			has_submodule = true
		case:
			if strings.has_prefix(line, "index ") {
				if strings.has_suffix(line, " 120000") do has_symlink = true
				else if strings.has_suffix(line, " 160000") do has_submodule = true
			}
		}
	}
	return has_symlink, has_submodule
}

// Pure classifier for `gh pr merge` stderr: ONLY unambiguous GitHub pre-merge refusal phrases
// return true (.Refused). Generic errors or PR titles/branches mentioning "draft" return false
// so ambiguous network/server failures remain durably "pending" (non-retryable).
loop_gh_merge_stderr_is_refusal :: proc(stderr_text: string) -> bool {
	low := strings.to_lower(stderr_text, context.temp_allocator)
	return strings.contains(low, "head branch was modified") ||
	       strings.contains(low, "not mergeable") ||
	       strings.contains(low, "pull request is not open") ||
	       strings.contains(low, "required status check") ||
	       strings.contains(low, "review is required") ||
	       strings.contains(low, "pull request is a draft") ||
	       strings.contains(low, "pull request is still a draft") ||
	       strings.contains(low, "is a draft") ||
	       strings.contains(low, "draft pull request")
}

@(private = "file")
loop_gh_author_assoc_privileged :: proc(assoc: string) -> bool {
	switch strings.to_upper(strings.trim_space(assoc), context.temp_allocator) {
	case "OWNER", "MEMBER", "COLLABORATOR":
		return true
	}
	return false
}

@(private = "file")
loop_json_str :: proc(obj: json.Object, key: string) -> string {
	v, ok := obj[key]
	if !ok do return ""
	s, sok := v.(json.String)
	return sok ? string(s) : ""
}

@(private = "file")
loop_json_bool :: proc(obj: json.Object, key: string) -> (val: bool, present: bool) {
	v, ok := obj[key]
	if !ok do return false, false
	b, bok := v.(json.Boolean)
	if !bok do return false, false
	return bool(b), true
}

@(private = "file")
loop_json_int :: proc(obj: json.Object, key: string) -> (val: int, ok: bool) {
	v, has := obj[key]
	if !has do return 0, false
	#partial switch x in v {
	case json.Integer: return int(x), true
	case json.Float:
		iv := int(x)
		if f64(iv) == f64(x) do return iv, true
	}
	return 0, false
}

// Pure GitHub API JSON & unified diff parser used by loop_gh_probe_pr (unit-tested with zero network).
loop_gh_parse_pr_json :: proc(
	pr_json, files_json, reviews_json, checks_json, status_json: string,
	expected_owner_repo: string,
	now: i64,
	diff_text := "",
	allocator := context.temp_allocator,
) -> (live: Loop_PR_Live_State, err: string) {
	pv, perr := jg.parse_string(pr_json, .JSON, false, context.temp_allocator)
	if perr != nil do return {}, "failed to parse PR JSON"
	pr_obj, pok := pv.(json.Object)
	if !pok do return {}, "PR JSON must be an object"

	pr_num, num_ok := loop_json_int(pr_obj, "number")
	if !num_ok || pr_num <= 0 do return {}, "PR JSON missing valid number"

	html_url := loop_json_str(pr_obj, "html_url")
	state_str := strings.to_lower(loop_json_str(pr_obj, "state"), context.temp_allocator)
	if merged_b, mhas := loop_json_bool(pr_obj, "merged"); mhas && merged_b {
		state_str = "merged"
	}
	draft_b, _ := loop_json_bool(pr_obj, "draft")
	mergeable_b, mergeable_known := loop_json_bool(pr_obj, "mergeable")
	mergeable_state := strings.to_lower(loop_json_str(pr_obj, "mergeable_state"), context.temp_allocator)
	// Strictly require mergeable == true AND mergeable_state == "clean" (fail closed on unstable/dirty/blocked/behind/unknown/empty).
	is_mergeable := mergeable_known && mergeable_b && mergeable_state == "clean"

	author_login := ""
	if uv, uok := pr_obj["user"]; uok {
		if uobj, uobj_ok := uv.(json.Object); uobj_ok {
			author_login = strings.to_lower(loop_json_str(uobj, "login"), context.temp_allocator)
		}
	}

	base_ref, base_sha, base_repo := "", "", ""
	if bv, bok := pr_obj["base"]; bok {
		if bobj, bobj_ok := bv.(json.Object); bobj_ok {
			base_ref = loop_json_str(bobj, "ref")
			base_sha = strings.to_lower(loop_json_str(bobj, "sha"), context.temp_allocator)
			if rv, rok := bobj["repo"]; rok {
				if robj, robj_ok := rv.(json.Object); robj_ok {
					base_repo = loop_json_str(robj, "full_name")
				}
			}
		}
	}
	head_ref, head_sha, head_repo := "", "", ""
	if hv, hok := pr_obj["head"]; hok {
		if hobj, hobj_ok := hv.(json.Object); hobj_ok {
			head_ref = loop_json_str(hobj, "ref")
			head_sha = strings.to_lower(loop_json_str(hobj, "sha"), context.temp_allocator)
			if rv, rok := hobj["repo"]; rok {
				if robj, robj_ok := rv.(json.Object); robj_ok {
					head_repo = loop_json_str(robj, "full_name")
				}
			}
		}
	}

	additions, add_ok := loop_json_int(pr_obj, "additions")
	deletions, del_ok := loop_json_int(pr_obj, "deletions")
	changed_files, cf_ok := loop_json_int(pr_obj, "changed_files")

	owner_repo_raw := base_repo != "" ? base_repo : expected_owner_repo
	canon_or, _ := loop_github_owner_repo_canonical(owner_repo_raw, allocator)
	head_or, _ := loop_github_owner_repo_canonical(head_repo, allocator)

	// Files array (file mode checks come exclusively from unified git diff headers, never patch substring search)
	files := make([dynamic]string, 0, 16, allocator)
	prev_files := make([dynamic]string, 0, 4, allocator)
	files_complete := false
	rename_incomplete := false
	has_symlink, has_submodule := false, false
	if diff_text != "" {
		has_symlink, has_submodule = loop_gh_diff_has_special_mode(diff_text)
	}

	fv, ferr := jg.parse_string(files_json, .JSON, false, context.temp_allocator)
	if ferr == nil {
		if farr, fok := fv.(json.Array); fok {
			for el in farr {
				fobj, ok := el.(json.Object)
				if !ok do continue
				fn := loop_json_str(fobj, "filename")
				if fn != "" do append(&files, strings.clone(fn, allocator))
				fstatus := strings.to_lower(loop_json_str(fobj, "status"), context.temp_allocator)
				prev := loop_json_str(fobj, "previous_filename")
				if prev != "" do append(&prev_files, strings.clone(prev, allocator))
				if fstatus == "renamed" && prev == "" do rename_incomplete = true
			}
			// Complete only if changed_files is known, <= page limit, and matches len(files).
			files_complete = cf_ok && changed_files > 0 && changed_files <= LOOP_GH_FILES_PAGE_LIMIT && len(files) == changed_files
		}
	}

	// Reviews: latest decisive active state per reviewer at exact head_sha.
	// - APPROVED requires privileged author_association (OWNER/MEMBER/COLLABORATOR) & distinct from PR author.
	// - DISMISSED/COMMENTED/PENDING are ignored so a separate DISMISSED review never overwrites an active CHANGES_REQUESTED.
	// - CHANGES_REQUESTED from a deleted user (user: null / login == "") still blocks merge.
	review_decision := ""
	review_sha := ""
	reviewer_distinct := false
	rv, rerr := jg.parse_string(reviews_json, .JSON, false, context.temp_allocator)
	if rerr == nil {
		if rarr, rok := rv.(json.Array); rok {
			// If page is full (>= 100), refuse assuming complete review state.
			if len(rarr) < LOOP_GH_FILES_PAGE_LIMIT {
				Reviewer_State :: struct {
					state:      string,
					at_head:    bool,
					privileged: bool,
				}
				latest_by_user := make(map[string]Reviewer_State, context.temp_allocator)
				anon_changes := false
				for el in rarr {
					robj, ok := el.(json.Object)
					if !ok do continue
					csha := strings.to_lower(loop_json_str(robj, "commit_id"), context.temp_allocator)
					st := strings.to_upper(loop_json_str(robj, "state"), context.temp_allocator)
					if st != "APPROVED" && st != "CHANGES_REQUESTED" do continue
					assoc := loop_json_str(robj, "author_association")
					priv := loop_gh_author_assoc_privileged(assoc)
					login := ""
					if uv, uok := robj["user"]; uok {
						if uobj, uobj_ok := uv.(json.Object); uobj_ok {
							login = strings.to_lower(loop_json_str(uobj, "login"), context.temp_allocator)
						}
					}
					if st == "CHANGES_REQUESTED" {
						if login == "" {
							anon_changes = true
						} else {
							latest_by_user[login] = {state = "CHANGES_REQUESTED", at_head = (csha == head_sha), privileged = priv}
						}
						continue
					}
					// APPROVED: ignore unprivileged or anonymous approvals (and never let them clear an earlier CHANGES_REQUESTED).
					if login == "" || !priv do continue
					latest_by_user[login] = {state = "APPROVED", at_head = (csha == head_sha), privileged = true}
				}
				has_changes := anon_changes
				has_distinct_approve := false
				for login, rs in latest_by_user {
					if rs.state == "CHANGES_REQUESTED" do has_changes = true
					if rs.state == "APPROVED" && rs.at_head && rs.privileged && author_login != "" && login != author_login {
						has_distinct_approve = true
					}
				}
				if has_changes {
					review_decision = "changes"
					review_sha = head_sha
				} else if has_distinct_approve {
					review_decision = "approve"
					review_sha = head_sha
					reviewer_distinct = true
				}
			}
		}
	}

	// CI checks (check-runs + combined commit status) at exact head_sha.
	checks_incomplete := false
	total_checks := 0
	real_pass_checks := 0
	any_pending := false
	any_fail := false
	cv, cerr := jg.parse_string(checks_json, .JSON, false, context.temp_allocator)
	if cerr != nil {
		checks_incomplete = true
	} else if cobj, cok := cv.(json.Object); cok {
		tc, tc_ok := loop_json_int(cobj, "total_count")
		runs_val, has_runs := cobj["check_runs"]
		runs, runs_ok := runs_val.(json.Array)
		if !tc_ok || tc < 0 || !has_runs || !runs_ok || tc > len(runs) || tc > LOOP_GH_FILES_PAGE_LIMIT {
			checks_incomplete = true
		} else {
			for el in runs {
				ro, ok := el.(json.Object)
				if !ok {
					checks_incomplete = true
					break
				}
				rsha := strings.to_lower(loop_json_str(ro, "head_sha"), context.temp_allocator)
				if rsha == "" || rsha != head_sha {
					checks_incomplete = true
					break
				}
				total_checks += 1
				status := strings.to_lower(loop_json_str(ro, "status"), context.temp_allocator)
				concl := strings.to_lower(loop_json_str(ro, "conclusion"), context.temp_allocator)
				if status != "completed" {
					any_pending = true
				} else if concl == "success" {
					real_pass_checks += 1
				} else if concl != "neutral" && concl != "skipped" {
					any_fail = true
				}
			}
		}
	} else {
		checks_incomplete = true
	}

	// Combined commit status MUST be present, parseable, and bound to exact head_sha (fail closed).
	if strings.trim_space(status_json) == "" {
		checks_incomplete = true
	} else {
		sv, serr := jg.parse_string(status_json, .JSON, false, context.temp_allocator)
		if serr != nil {
			checks_incomplete = true
		} else if sobj, sok := sv.(json.Object); sok {
			ssha := strings.to_lower(loop_json_str(sobj, "sha"), context.temp_allocator)
			st_arr, has_st := sobj["statuses"].(json.Array)
			stc, stc_ok := loop_json_int(sobj, "total_count")
			if ssha != head_sha || !has_st || (stc_ok && (stc < 0 || stc > len(st_arr))) {
				checks_incomplete = true
			} else if len(st_arr) > 0 {
				total_checks += len(st_arr)
				st_state := strings.to_lower(loop_json_str(sobj, "state"), context.temp_allocator)
				switch st_state {
				case "success": real_pass_checks += 1
				case "pending": any_pending = true
				case:           any_fail = true
				}
			}
		} else {
			checks_incomplete = true
		}
	}

	ci_state := ""
	ci_sha := ""
	if !checks_incomplete && total_checks > 0 {
		switch {
		case any_fail:
			ci_state = "failure"
			ci_sha = head_sha
		case any_pending:
			ci_state = "pending"
			ci_sha = head_sha
		case real_pass_checks > 0:
			ci_state = "success"
			ci_sha = head_sha
		}
	}

	live = {
		owner_repo        = canon_or,
		pr_number         = pr_num,
		url               = strings.clone(html_url, allocator),
		state             = strings.clone(state_str, allocator),
		is_draft          = draft_b,
		mergeable         = is_mergeable,
		base_ref          = strings.clone(base_ref, allocator),
		base_sha          = strings.clone(base_sha, allocator),
		head_sha          = strings.clone(head_sha, allocator),
		additions         = add_ok ? additions : 0,
		deletions         = del_ok ? deletions : 0,
		size_known        = add_ok && del_ok && additions >= 0 && deletions >= 0,
		files             = files[:],
		files_complete    = files_complete,
		ci_state          = strings.clone(ci_state, allocator),
		ci_sha            = strings.clone(ci_sha, allocator),
		review_decision   = strings.clone(review_decision, allocator),
		review_sha        = strings.clone(review_sha, allocator),
		reviewer_distinct = reviewer_distinct,
		fetched_at        = now,
		head_ref          = strings.clone(head_ref, allocator),
		head_repo         = head_or,
		previous_files    = prev_files[:],
		has_symlink       = has_symlink,
		has_submodule     = has_submodule,
		checks_incomplete = checks_incomplete,
		rename_incomplete = rename_incomplete,
	}
	return live, ""
}

// Live GitHub probe using `gh api --hostname github.com` with allowlisted env, bounded timeout, and hard output cap.
loop_gh_probe_pr :: proc(
	repo: Loop_Resolved_Repo,
	pr_number: int,
	now: i64,
	allocator := context.temp_allocator,
) -> (live: Loop_PR_Live_State, err: string) {
	if !loop_github_owner_repo_ok(repo.owner_repo) || pr_number <= 0 {
		return {}, "invalid repository or PR number"
	}
	env := loop_gh_env(context.temp_allocator)
	gh_get :: proc(env: []string, endpoint: string, accept_header := "") -> (string, Run_Status) {
		argv := make([dynamic]string, 0, 8, context.temp_allocator)
		append(&argv, "gh", "api", "--hostname", "github.com", "--method", "GET")
		if accept_header != "" do append(&argv, "-H", accept_header)
		append(&argv, endpoint)
		out, _, st := loop_gh_run_capped(argv[:], env, LOOP_GH_TIMEOUT, LOOP_GH_OUTPUT_MAX)
		return out, st
	}

	pr_out, pr_st := gh_get(env, fmt.tprintf("repos/%s/pulls/%d", repo.owner_repo, pr_number))
	if pr_st != .Ok do return {}, "could not fetch live PR state from GitHub"

	// Extract head_sha and size/file counts to fetch commit checks/status and bounded diff.
	pv, perr := jg.parse_string(pr_out, .JSON, false, context.temp_allocator)
	if perr != nil do return {}, "could not parse GitHub PR response"
	head_sha := ""
	within_phone_size := false
	if pr_obj, ok := pv.(json.Object); ok {
		if hv, hok := pr_obj["head"].(json.Object); hok {
			head_sha = strings.to_lower(loop_json_str(hv, "sha"), context.temp_allocator)
		}
		adds, aok := loop_json_int(pr_obj, "additions")
		dels, dok := loop_json_int(pr_obj, "deletions")
		cf, cfok := loop_json_int(pr_obj, "changed_files")
		if aok && dok && cfok && adds >= 0 && dels >= 0 &&
		   adds <= LOOP_MERGE_LINES_MAX && dels <= LOOP_MERGE_LINES_MAX &&
		   adds <= LOOP_MERGE_LINES_MAX - dels &&
		   cf > 0 && cf <= LOOP_GH_FILES_PAGE_LIMIT {
			within_phone_size = true
		}
	}
	if !loop_merge_sha_full(head_sha) do return {}, "GitHub PR response missing full head SHA"

	files_out, files_st := gh_get(env, fmt.tprintf("repos/%s/pulls/%d/files?per_page=%d", repo.owner_repo, pr_number, LOOP_GH_FILES_PAGE_LIMIT))
	if files_st != .Ok do return {}, "could not fetch PR changed files from GitHub"

	reviews_out, reviews_st := gh_get(env, fmt.tprintf("repos/%s/pulls/%d/reviews?per_page=%d", repo.owner_repo, pr_number, LOOP_GH_FILES_PAGE_LIMIT))
	if reviews_st != .Ok do return {}, "could not fetch PR reviews from GitHub"

	checks_out, checks_st := gh_get(env, fmt.tprintf("repos/%s/commits/%s/check-runs?per_page=%d", repo.owner_repo, head_sha, LOOP_GH_FILES_PAGE_LIMIT))
	if checks_st != .Ok do return {}, "could not fetch PR check runs from GitHub"

	status_out, status_st := gh_get(env, fmt.tprintf("repos/%s/commits/%s/status", repo.owner_repo, head_sha))
	if status_st != .Ok do status_out = "" // fail closed -> checks_incomplete = true

	diff_out := ""
	diff_incomplete := false
	if within_phone_size {
		d_out, d_st := gh_get(env, fmt.tprintf("repos/%s/pulls/%d", repo.owner_repo, pr_number), "Accept: application/vnd.github.diff")
		if d_st != .Ok || strings.trim_space(d_out) == "" {
			diff_incomplete = true
		} else {
			diff_out = d_out
		}
	}

	live, err = loop_gh_parse_pr_json(pr_out, files_out, reviews_out, checks_out, status_out, repo.owner_repo, now, diff_out, allocator)
	if err == "" {
		if status_st != .Ok {
			live.checks_incomplete = true
			live.ci_state = ""
			live.ci_sha = ""
		}
		if diff_incomplete {
			live.diff_incomplete = true
		}
	}
	return live, err
}

// Live GitHub squash-merge adapter bound strictly to `--match-head-commit <head_sha>` on github.com.
loop_gh_merge_pr :: proc(
	repo: Loop_Resolved_Repo,
	pr_number: int,
	head_sha: string,
	allocator := context.temp_allocator,
) -> Loop_Merge_Exec_Result {
	if !loop_github_owner_repo_ok(repo.owner_repo) || pr_number <= 0 || !loop_merge_sha_full(head_sha) {
		return {status = .Refused, error = "invalid merge parameters"}
	}
	env := loop_gh_env(context.temp_allocator)
	argv := []string{
		"gh", "pr", "merge",
		fmt.tprintf("%d", pr_number),
		"--repo", fmt.tprintf("github.com/%s", repo.owner_repo),
		"--squash",
		"--match-head-commit", head_sha,
	}
	out, code, st := loop_gh_run_capped(argv, env, LOOP_GH_TIMEOUT, LOOP_GH_OUTPUT_MAX, merge_stderr = true)
	if st == .Start_Failed || st == .Timed_Out || st == .Too_Big {
		return {status = .Ambiguous, error = "gh pr merge timed out, truncated, or failed to start; verify PR state on Mac"}
	}
	if code != 0 {
		// Only classify unambiguous GitHub pre-merge rejections as Refused; anything else stays Ambiguous.
		if loop_gh_merge_stderr_is_refusal(out) {
			return {status = .Refused, error = strings.clone(cut_utf8(one_line(strings.trim_space(out), context.temp_allocator), 200), allocator)}
		}
		return {status = .Ambiguous, error = "gh pr merge failed with ambiguous status; verify PR state on Mac"}
	}

	// Read back the authoritative merge_commit_sha from GitHub.
	verify_argv := []string{"gh", "api", "--hostname", "github.com", "--method", "GET", fmt.tprintf("repos/%s/pulls/%d", repo.owner_repo, pr_number)}
	vout, _, vst := loop_gh_run_capped(verify_argv, env, LOOP_GH_TIMEOUT, LOOP_GH_OUTPUT_MAX)
	if vst != .Ok {
		return {status = .Ambiguous, error = "merge command succeeded but could not confirm merge commit SHA; verify on Mac"}
	}
	pv, perr := jg.parse_string(vout, .JSON, false, context.temp_allocator)
	if perr != nil {
		return {status = .Ambiguous, error = "could not parse post-merge PR state; verify on Mac"}
	}
	if obj, ok := pv.(json.Object); ok {
		merged_b, _ := loop_json_bool(obj, "merged")
		msha := strings.to_lower(loop_json_str(obj, "merge_commit_sha"), context.temp_allocator)
		if merged_b && loop_merge_sha_full(msha) {
			return {status = .Merged, merged_sha = strings.clone(msha, allocator)}
		}
	}
	return {status = .Ambiguous, error = "post-merge PR response did not confirm merge commit SHA; verify on Mac"}
}

// ---- 5. Durable One-Use Merge Intent Store (<home_root>/loop/merge-intents.json, 0600) ----

@(private = "file")
Loop_Merge_Intents_File :: struct {
	version: int,
	intents: []Loop_Merge_Intent,
}

@(private = "file")
Loop_Merge_Intents_Snap :: struct {
	intents:    []Loop_Merge_Intent,
	load_error: string,
}

@(private = "file")
loop_merge_store: struct {
	mu:        sync.Mutex,
	loaded:    bool,
	path:      string, // heap
	arena:     virtual.Arena,
	snap:      Loop_Merge_Intents_Snap,
	in_flight: map[string]bool, // heap keys: "<finding_id>#<attempt_n>" currently executing probe/merge
}

loop_merge_intents_path :: proc(allocator := context.temp_allocator) -> string {
	d := loop_dir(context.temp_allocator)
	if d == "" do return ""
	return fmt.aprintf("%s/merge-intents.json", d, allocator = allocator)
}

@(private = "package")
loop_merge_store_reset_for_test :: proc() {
	sync.guard(&loop_merge_store.mu)
	heap := runtime.heap_allocator()
	if loop_merge_store.loaded do virtual.arena_destroy(&loop_merge_store.arena)
	delete(loop_merge_store.path, heap)
	for k in loop_merge_store.in_flight do delete(k, heap)
	delete(loop_merge_store.in_flight)
	loop_merge_store.loaded = false
	loop_merge_store.path = ""
	loop_merge_store.arena = {}
	loop_merge_store.snap = {}
	loop_merge_store.in_flight = nil
}

@(private = "file")
loop_merge_intent_valid :: proc(it: Loop_Merge_Intent) -> string {
	if !loop_merge_token_ok(it.token) do return "invalid merge token"
	if it.preview.merge_token != it.token do return "preview token mismatch"
	if it.preview.token_spent != it.token_spent do return "preview spent flag mismatch"
	switch it.state {
	case "preview":
		if it.token_spent || it.merged_sha != "" do return "preview intent must be unspent"
	case "pending":
		if !it.token_spent do return "pending intent must mark token_spent"
	case "merged":
		if !it.token_spent || !loop_merge_sha_full(it.merged_sha) do return "merged intent missing spent flag or commit SHA"
		if it.confirmed_at <= 0 || it.finished_at < it.confirmed_at do return "merged intent timestamps invalid"
	case "failed":
		if !it.token_spent || it.merged_sha != "" || it.error == "" do return "failed intent inconsistent"
	case:
		return "unknown intent state"
	}
	pv := it.preview
	if !loop_id_ok(pv.finding_id) || pv.finding_v == 0 || pv.attempt_n <= 0 do return "invalid finding/attempt binding"
	if pv.is_revert != (pv.reverts_sha != "") do return "revert binding mismatch"
	if pv.is_revert && !loop_merge_sha_full(pv.reverts_sha) do return "invalid revert target SHA"
	if !loop_github_owner_repo_ok(pv.owner_repo) || pv.pr_number <= 0 do return "invalid PR repository binding"
	if _, pnum, pok := loop_pr_url_parse(pv.pr_url, context.temp_allocator); !pok || pnum != pv.pr_number do return "invalid PR URL binding"
	if pv.base_ref == "" || !loop_merge_sha_full(pv.base_sha) || !loop_merge_sha_full(pv.head_sha) do return "invalid base/head SHA binding"
	if !loop_merge_sha_full(pv.ci_sha) || !loop_merge_sha_full(pv.review_sha) do return "invalid CI/review SHA binding"
	if !loop_hex_lower_ok(pv.files_hash, 64) do return "invalid files_hash binding"
	if pv.additions < 0 || pv.deletions < 0 || pv.additions > LOOP_MERGE_LINES_MAX || pv.deletions > LOOP_MERGE_LINES_MAX || pv.additions > LOOP_MERGE_LINES_MAX - pv.deletions {
		return "invalid diff size binding"
	}
	if pv.issued_at <= 0 || pv.expires_at <= pv.issued_at do return "invalid preview expiry binding"
	return ""
}

@(private = "file")
loop_merge_intent_clone :: proc(it: Loop_Merge_Intent, allocator: runtime.Allocator) -> (Loop_Merge_Intent, bool) {
	out: Loop_Merge_Intent
	text := json_store_encode(it)
	if text == "" || !json_store_decode(text, &out, allocator) do return {}, false
	return out, true
}

@(private = "file")
loop_merge_store_publish_locked :: proc(path: string, arena: virtual.Arena, snap: Loop_Merge_Intents_Snap) {
	heap := runtime.heap_allocator()
	if loop_merge_store.loaded do virtual.arena_destroy(&loop_merge_store.arena)
	loop_merge_store.arena = arena
	loop_merge_store.snap = snap
	if loop_merge_store.path != path {
		delete(loop_merge_store.path, heap)
		loop_merge_store.path = strings.clone(path, heap)
	}
	loop_merge_store.loaded = true
}

// Fail-closed loader: any I/O error, symlink, oversize, malformed JSON, or corrupt entry
// blocks new merge previews and confirms so an unresolved pending intent can never be dropped.
@(private = "file")
loop_merge_store_load_locked :: proc() {
	path := loop_merge_intents_path()
	if loop_merge_store.loaded && loop_merge_store.path == path do return

	raw: Loop_Merge_Intents_File
	read_error: Json_Read_Error
	got := json_store_load(path, &raw, LOOP_MERGE_INTENTS_FILE_MAX, nofollow = true, allocator = context.temp_allocator, read_error = &read_error)

	arena: virtual.Arena
	_ = virtual.arena_init_growing(&arena)
	a := virtual.arena_allocator(&arena)

	if read_error != .None {
		why := read_error == .Too_Large ? "merge-intents.json exceeds 1 MiB" : "cannot read merge-intents.json"
		loop_merge_store_publish_locked(path, arena, {load_error = why})
		return
	}
	if got == .Unreadable {
		loop_merge_store_publish_locked(path, arena, {load_error = "merge-intents.json is unreadable; continue on Mac"})
		return
	}
	if got == .Missing {
		loop_merge_store_publish_locked(path, arena, {})
		return
	}
	if raw.version != LOOP_MERGE_INTENTS_VERSION {
		loop_merge_store_publish_locked(path, arena, {load_error = "merge-intents.json has unsupported version; continue on Mac"})
		return
	}
	if len(raw.intents) > LOOP_MERGE_INTENTS_MAX {
		loop_merge_store_publish_locked(path, arena, {load_error = "merge-intents.json exceeds entry cap; continue on Mac"})
		return
	}

	seen_tok := make(map[string]bool, context.temp_allocator)
	seen_pending := make(map[string]bool, context.temp_allocator)
	out := make([]Loop_Merge_Intent, len(raw.intents), a)
	for it, i in raw.intents {
		if why := loop_merge_intent_valid(it); why != "" {
			loop_merge_store_publish_locked(path, arena, {load_error = fmt.aprintf("merge-intents.json corrupt entry: %s", why, allocator = a)})
			return
		}
		if seen_tok[it.token] {
			loop_merge_store_publish_locked(path, arena, {load_error = "merge-intents.json duplicate token"})
			return
		}
		seen_tok[it.token] = true
		if it.state == "pending" {
			pkey := fmt.tprintf("%s#%d", it.preview.finding_id, it.preview.attempt_n)
			if seen_pending[pkey] {
				loop_merge_store_publish_locked(path, arena, {load_error = "merge-intents.json duplicate pending attempt"})
				return
			}
			seen_pending[pkey] = true
		}
		cloned, cok := loop_merge_intent_clone(it, a)
		if !cok {
			loop_merge_store_publish_locked(path, arena, {load_error = "merge-intents.json clone failed"})
			return
		}
		out[i] = cloned
	}
	loop_merge_store_publish_locked(path, arena, {intents = out})
}

@(private = "file")
loop_merge_store_commit_locked :: proc(list: []Loop_Merge_Intent) -> string {
	path := loop_merge_intents_path()
	if path == "" do return "no data folder"

	// Prune oldest non-pending entries if over cap; NEVER drop a pending intent!
	kept := make([dynamic]Loop_Merge_Intent, 0, len(list), context.temp_allocator)
	for it in list do append(&kept, it)
	for len(kept) > LOOP_MERGE_INTENTS_MAX {
		drop := -1
		for it, i in kept {
			if it.state != "pending" {
				drop = i
				break
			}
		}
		if drop < 0 do return "merge intent store is full of unresolved pending merges"
		ordered_remove(&kept, drop)
	}

	text := json_store_encode(Loop_Merge_Intents_File{
		version = LOOP_MERGE_INTENTS_VERSION,
		intents = kept[:],
	})
	if text == "" do return "could not encode merge intents"
	if len(text) > LOOP_MERGE_INTENTS_FILE_MAX do return "merge-intents.json would exceed 1 MiB"

	// Decode back as a restart would before writing.
	check_raw: Loop_Merge_Intents_File
	if !json_store_decode(text, &check_raw, context.temp_allocator) || len(check_raw.intents) != len(kept) {
		return "merge intent round-trip check failed"
	}
	for it in check_raw.intents {
		if why := loop_merge_intent_valid(it); why != "" do return why
	}

	if werr := json_store_write(path, text); werr != "" do return werr

	arena: virtual.Arena
	if virtual.arena_init_growing(&arena) != nil do return "out of memory"
	a := virtual.arena_allocator(&arena)
	out := make([]Loop_Merge_Intent, len(kept), a)
	for it, i in kept {
		c, ok := loop_merge_intent_clone(it, a)
		if !ok {
			virtual.arena_destroy(&arena)
			return "out of memory"
		}
		out[i] = c
	}
	loop_merge_store_publish_locked(path, arena, {intents = out})
	return ""
}

@(private = "file")
loop_merge_has_pending_locked :: proc(finding_id: string, attempt_n: int) -> bool {
	for it in loop_merge_store.snap.intents {
		if it.state == "pending" && it.preview.finding_id == finding_id && it.preview.attempt_n == attempt_n {
			return true
		}
	}
	return false
}

@(private = "file")
loop_merge_new_token_locked :: proc() -> string {
	for _ in 0 ..< 16 {
		rnd: [8]u8
		crypto.rand_bytes(rnd[:])
		tok := string(hex.encode(rnd[:], context.temp_allocator))
		dup := false
		for it in loop_merge_store.snap.intents do if it.token == tok do dup = true
		if !dup do return tok
	}
	return ""
}

// Constant-time full-slice token lookup (no short-circuit break on match).
@(private = "file")
loop_merge_find_token_locked :: proc(token: string) -> int {
	if !loop_merge_token_ok(token) do return -1
	found := -1
	tok_bytes := transmute([]u8)token
	for it, i in loop_merge_store.snap.intents {
		it_bytes := transmute([]u8)it.token
		if len(it_bytes) == len(tok_bytes) && crypto.compare_constant_time(it_bytes, tok_bytes) == 1 {
			found = i
		}
	}
	return found
}

@(private = "file")
loop_merge_flight_key :: proc(finding_id: string, attempt_n: int) -> string {
	return fmt.tprintf("%s#%d", finding_id, attempt_n)
}

loop_merge_intent_get :: proc(token: string, allocator := context.temp_allocator) -> (Loop_Merge_Intent, bool) {
	sync.guard(&loop_merge_store.mu)
	loop_merge_store_load_locked()
	idx := loop_merge_find_token_locked(token)
	if idx < 0 do return {}, false
	return loop_merge_intent_clone(loop_merge_store.snap.intents[idx], allocator)
}

loop_merge_intents_list :: proc(allocator := context.temp_allocator) -> []Loop_Merge_Intent {
	sync.guard(&loop_merge_store.mu)
	loop_merge_store_load_locked()
	out := make([dynamic]Loop_Merge_Intent, 0, len(loop_merge_store.snap.intents), allocator)
	for it in loop_merge_store.snap.intents {
		if c, ok := loop_merge_intent_clone(it, allocator); ok do append(&out, c)
	}
	return out[:]
}

// Issues a durable, single-use 64-bit CSPRNG merge preview token bound to the live PR snapshot.
loop_merge_preview_issue :: proc(
	finding_id: string,
	finding_v: u64,
	caller: Caller,
	probe_fn: Loop_PR_Probe_Fn = nil,
	now_override: i64 = 0,
	projects: []Project = nil,
	remote_fn: Loop_Remote_Fn = nil,
	allocator := context.temp_allocator,
) -> Loop_Merge_Preview_Result {
	if !loop_owner_caller_ok(caller) {
		return {gate = loop_gate_mac("Continue on Mac: only the owner on Mac or paired phone may preview a merge", nil, allocator)}
	}
	now_probe := now_override > 0 ? now_override : loop_now()
	f, fok := loop_finding_get(finding_id, context.temp_allocator)
	if !fok {
		return {gate = loop_gate_mac("Continue on Mac: no such finding", nil, allocator)}
	}
	if finding_v != 0 && f.v != finding_v {
		return {gate = loop_gate_mac("Continue on Mac: changed since you looked", nil, allocator)}
	}
	k := loop_finding_open_attempt(f)
	if k < 0 {
		return {gate = loop_gate_mac("Continue on Mac: no open fix or revert attempt", nil, allocator)}
	}
	a := f.attempts[k]
	if a.pr.number <= 0 {
		return {gate = loop_gate_mac("Continue on Mac: no PR recorded for current attempt", nil, allocator)}
	}
	fkey := loop_merge_flight_key(f.id, a.n)

	// Refuse if intent store is unhealthy, a confirm is already in-flight, or this attempt has an unresolved pending merge.
	{
		sync.guard(&loop_merge_store.mu)
		loop_merge_store_load_locked()
		if loop_merge_store.snap.load_error != "" {
			return {gate = loop_gate_mac(fmt.tprintf("Continue on Mac: %s", loop_merge_store.snap.load_error), nil, allocator)}
		}
		if loop_merge_store.in_flight[fkey] {
			return {gate = loop_gate_mac("Continue on Mac: merge confirmation is already in progress", nil, allocator)}
		}
		if loop_merge_has_pending_locked(f.id, a.n) {
			return {gate = loop_gate_mac("Continue on Mac: previous merge outcome is unresolved", nil, allocator)}
		}
	}

	resolved, rerr := loop_repo_resolve(f.repo, projects, remote_fn, context.temp_allocator)
	if rerr != "" {
		return {gate = loop_gate_mac(rerr, nil, allocator)}
	}
	if strings.trim_space(resolved.default_base) == "" {
		return {gate = loop_gate_mac("Continue on Mac: repository default base branch is unknown", nil, allocator)}
	}

	probe := probe_fn
	if probe == nil do probe = loop_gh_probe_pr
	live, perr := probe(resolved, a.pr.number, now_probe, allocator)
	if perr != "" {
		return {gate = loop_gate_mac(fmt.tprintf("Continue on Mac: %s", perr), nil, allocator)}
	}
	// Bind expected_base_ref strictly to the registered repository's default base branch.
	live.expected_base_ref = strings.clone(resolved.default_base, allocator)

	// Re-sample clock after network I/O before evaluating freshness and issuing preview expiry.
	now_after := now_override > 0 ? now_override : loop_now()
	gate := loop_merge_evaluate(f, true, live, now_after, nil, resolved.owner_repo, resolved.cwd, allocator)
	if gate.outcome != .Preview_Ready {
		return {gate = gate, live = live}
	}

	// Re-check finding and store under lock, supersede older unspent previews for (finding_id, attempt_n),
	// mint CSPRNG token, and persist durably.
	sync.guard(&loop_merge_store.mu)
	loop_merge_store_load_locked()
	if loop_merge_store.snap.load_error != "" {
		return {gate = loop_gate_mac(fmt.tprintf("Continue on Mac: %s", loop_merge_store.snap.load_error), nil, allocator), live = live}
	}
	if loop_merge_store.in_flight[fkey] {
		return {gate = loop_gate_mac("Continue on Mac: merge confirmation is already in progress", nil, allocator), live = live}
	}
	if loop_merge_has_pending_locked(f.id, a.n) {
		return {gate = loop_gate_mac("Continue on Mac: previous merge outcome is unresolved", nil, allocator), live = live}
	}
	f_now, fnok := loop_finding_get(finding_id, context.temp_allocator)
	if !fnok || f_now.v != f.v {
		return {gate = loop_gate_mac("Continue on Mac: finding changed during preview", nil, allocator), live = live}
	}

	tok := loop_merge_new_token_locked()
	if tok == "" {
		return {gate = loop_gate_mac("Continue on Mac: could not generate merge token", nil, allocator), live = live}
	}
	canon_or, _ := loop_github_owner_repo_canonical(live.owner_repo, context.temp_allocator)
	pv := Loop_Merge_Preview{
		merge_token = tok,
		finding_id  = f.id,
		finding_v   = f.v,
		attempt_n   = a.n,
		is_revert   = a.revert,
		reverts_sha = a.reverts,
		owner_repo  = canon_or,
		pr_number   = live.pr_number,
		pr_url      = live.url,
		base_ref    = live.base_ref,
		base_sha    = live.base_sha,
		head_sha    = live.head_sha,
		additions   = live.additions,
		deletions   = live.deletions,
		review_sha  = live.review_sha,
		ci_sha      = live.ci_sha,
		files_hash  = loop_files_manifest_hash(live.files, live.previous_files, context.temp_allocator),
		issued_at   = now_after,
		expires_at  = now_after + LOOP_MERGE_PREVIEW_TTL,
		token_spent = false,
	}
	intent := Loop_Merge_Intent{
		token        = tok,
		state        = "preview",
		token_spent  = false,
		preview      = pv,
		requested_by = loop_owner_actor(caller),
	}

	list := make([]Loop_Merge_Intent, len(loop_merge_store.snap.intents) + 1, context.temp_allocator)
	copy(list, loop_merge_store.snap.intents)
	// Supersede any earlier unspent preview for the same (finding_id, attempt_n).
	for &old in list[:len(loop_merge_store.snap.intents)] {
		if old.state == "preview" && !old.token_spent &&
		   old.preview.finding_id == f.id && old.preview.attempt_n == a.n {
			old.state = "failed"
			old.token_spent = true
			old.preview.token_spent = true
			old.confirmed_at = now_after
			old.finished_at = now_after
			old.error = "superseded by newer preview"
		}
	}
	list[len(loop_merge_store.snap.intents)] = intent
	if cerr := loop_merge_store_commit_locked(list); cerr != "" {
		return {gate = loop_gate_mac(fmt.tprintf("Continue on Mac: %s", cerr), nil, allocator), live = live}
	}

	out_pv, _ := loop_merge_intent_clone(intent, allocator)
	return {gate = {outcome = .Preview_Ready}, preview = out_pv.preview, live = live}
}

// Executes a service-enforced phone merge confirmation:
//   - Owner-only caller check (paired phone/web/mac UI only)
//   - Constant-time single-use token check + (finding_id, attempt_n) in-flight exclusion
//   - Repo resolution + live re-probe OUTSIDE loop_merge_store.mu + fresh clock sampling after I/O
//   - Full loop_merge_evaluate against retained preview snapshot, default_base, and checkout_root
//   - Durable 0600 write of `state = "pending", token_spent = true` BEFORE calling merge_fn
//   - NEVER retries automatically on crash or ambiguous outcome
//   - On confirmed merge with exact 40-hex merged_sha: records `loop_fix_merged` and marks `"merged"`
//   - On explicit refusal/error before merge: marks `"failed"` while keeping `token_spent = true`
loop_merge_confirm_execute :: proc(
	finding_id: string,
	finding_v: u64,
	merge_token: string,
	caller: Caller,
	probe_fn: Loop_PR_Probe_Fn = nil,
	merge_fn: Loop_PR_Merge_Fn = nil,
	now_override: i64 = 0,
	projects: []Project = nil,
	remote_fn: Loop_Remote_Fn = nil,
	allocator := context.temp_allocator,
) -> Loop_Merge_Confirm_Result {
	fail_res :: proc(reason: string, tok: string, protected: []string = nil, allocator := context.temp_allocator) -> Loop_Merge_Confirm_Result {
		g := loop_gate_mac(reason, protected, allocator)
		return {ok = false, gate = g, intent_id = strings.clone(tok, allocator), error = g.reason}
	}

	if !loop_owner_caller_ok(caller) {
		return fail_res("Continue on Mac: only the owner on Mac or paired phone may confirm a merge", merge_token, nil, allocator)
	}
	if !loop_merge_token_ok(merge_token) {
		return fail_res("Continue on Mac: invalid merge confirmation token", merge_token, nil, allocator)
	}
	now_start := now_override > 0 ? now_override : loop_now()
	actor := loop_owner_actor(caller)

	// Helper to persist a terminal state update for merge_token under mutex (constant-time lookup).
	mark_failed_locked :: proc(tok, actor, err_msg: string, now: i64) {
		idx := loop_merge_find_token_locked(tok)
		if idx < 0 do return
		list := make([]Loop_Merge_Intent, len(loop_merge_store.snap.intents), context.temp_allocator)
		copy(list, loop_merge_store.snap.intents)
		list[idx].state = "failed"
		list[idx].token_spent = true
		list[idx].preview.token_spent = true
		list[idx].confirmed_by = actor
		list[idx].confirmed_at = now
		list[idx].finished_at = now
		list[idx].error = err_msg
		_ = loop_merge_store_commit_locked(list)
	}

	// Phase 1: Under mutex, check store health, token state, pending conflicts, CAS v, and acquire
	// in-flight lock keyed by (finding_id, attempt_n). Never run subprocesses (loop_repo_resolve) under mutex!
	pv_snap: Loop_Merge_Preview
	repo_name := ""
	flight_key := ""
	{
		sync.guard(&loop_merge_store.mu)
		loop_merge_store_load_locked()
		if loop_merge_store.snap.load_error != "" {
			return fail_res(fmt.tprintf("Continue on Mac: %s", loop_merge_store.snap.load_error), merge_token, nil, allocator)
		}
		idx := loop_merge_find_token_locked(merge_token)
		if idx < 0 {
			return fail_res("Continue on Mac: unknown merge confirmation token", merge_token, nil, allocator)
		}
		it := loop_merge_store.snap.intents[idx]
		if it.token_spent || it.state != "preview" {
			return fail_res("Continue on Mac: merge confirmation token has already been used", merge_token, nil, allocator)
		}
		fkey := loop_merge_flight_key(it.preview.finding_id, it.preview.attempt_n)
		if loop_merge_store.in_flight[fkey] {
			return fail_res("Continue on Mac: merge confirmation is already in progress", merge_token, nil, allocator)
		}
		if loop_merge_has_pending_locked(it.preview.finding_id, it.preview.attempt_n) {
			return fail_res("Continue on Mac: previous merge outcome is unresolved", merge_token, nil, allocator)
		}
		if it.preview.finding_id != finding_id {
			return fail_res("Continue on Mac: merge token does not belong to this finding", merge_token, nil, allocator)
		}

		// Verify finding exists & CAS version matches before probing.
		f0, fok := loop_finding_get(finding_id, context.temp_allocator)
		if !fok {
			return fail_res("Continue on Mac: no such finding", merge_token, nil, allocator)
		}
		if f0.v != finding_v || it.preview.finding_v != finding_v {
			// Spend token on stale CAS version so it cannot be replayed later.
			mark_failed_locked(merge_token, actor, "changed since you looked", now_start)
			return fail_res("Continue on Mac: finding changed since preview", merge_token, nil, allocator)
		}

		cloned_it, cok := loop_merge_intent_clone(it, context.temp_allocator)
		if !cok {
			return fail_res("Continue on Mac: could not read merge preview", merge_token, nil, allocator)
		}
		pv_snap = cloned_it.preview
		repo_name = strings.clone(f0.repo, context.temp_allocator)
		flight_key = fkey
		if loop_merge_store.in_flight == nil {
			loop_merge_store.in_flight = make(map[string]bool, runtime.heap_allocator())
		}
		loop_merge_store.in_flight[strings.clone(flight_key, runtime.heap_allocator())] = true
	}
	defer {
		sync.guard(&loop_merge_store.mu)
		if key, ok := delete_key(&loop_merge_store.in_flight, flight_key); ok {
			delete(key, runtime.heap_allocator())
		}
	}

	// Phase 2: Resolve repo & perform fresh live probe AT ACTION TIME (outside mutex).
	resolved, rerr := loop_repo_resolve(repo_name, projects, remote_fn, context.temp_allocator)
	if rerr != "" {
		now_fail := now_override > 0 ? now_override : loop_now()
		sync.guard(&loop_merge_store.mu)
		loop_merge_store_load_locked()
		mark_failed_locked(merge_token, actor, rerr, now_fail)
		return fail_res(rerr, merge_token, nil, allocator)
	}
	if strings.trim_space(resolved.default_base) == "" {
		now_fail := now_override > 0 ? now_override : loop_now()
		sync.guard(&loop_merge_store.mu)
		loop_merge_store_load_locked()
		mark_failed_locked(merge_token, actor, "repository default base branch is unknown", now_fail)
		return fail_res("Continue on Mac: repository default base branch is unknown", merge_token, nil, allocator)
	}

	probe := probe_fn
	if probe == nil do probe = loop_gh_probe_pr
	live, perr := probe(resolved, pv_snap.pr_number, now_start, context.temp_allocator)
	if perr != "" {
		now_fail := now_override > 0 ? now_override : loop_now()
		sync.guard(&loop_merge_store.mu)
		loop_merge_store_load_locked()
		mark_failed_locked(merge_token, actor, perr, now_fail)
		return fail_res(fmt.tprintf("Continue on Mac: %s", perr), merge_token, nil, allocator)
	}
	// Wire registered repo's default base branch into live evaluation.
	live.expected_base_ref = resolved.default_base

	// Phase 3: Re-sample clock after network I/O, re-validate finding + retained preview + live probe
	// under mutex, then DURABLY WRITE `state = "pending", token_spent = true` BEFORE invoking merge_fn!
	now_phase3 := now_override > 0 ? now_override : loop_now()
	{
		sync.guard(&loop_merge_store.mu)
		loop_merge_store_load_locked()
		if loop_merge_store.snap.load_error != "" {
			return fail_res(fmt.tprintf("Continue on Mac: %s", loop_merge_store.snap.load_error), merge_token, nil, allocator)
		}
		idx := loop_merge_find_token_locked(merge_token)
		if idx < 0 || loop_merge_store.snap.intents[idx].token_spent || loop_merge_store.snap.intents[idx].state != "preview" {
			return fail_res("Continue on Mac: merge confirmation token has already been used", merge_token, nil, allocator)
		}
		if loop_merge_has_pending_locked(pv_snap.finding_id, pv_snap.attempt_n) {
			return fail_res("Continue on Mac: previous merge outcome is unresolved", merge_token, nil, allocator)
		}

		f_now, fok := loop_finding_get(finding_id, context.temp_allocator)
		if !fok || f_now.v != finding_v {
			mark_failed_locked(merge_token, actor, "finding changed before merge", now_phase3)
			return fail_res("Continue on Mac: finding changed since preview", merge_token, nil, allocator)
		}
		gate := loop_merge_evaluate(f_now, true, live, now_phase3, &pv_snap, resolved.owner_repo, resolved.cwd, allocator)
		if gate.outcome != .Confirm_Allowed {
			mark_failed_locked(merge_token, actor, gate.reason, now_phase3)
			return {
				ok        = false,
				gate      = gate,
				intent_id = strings.clone(merge_token, allocator),
				error     = gate.reason,
			}
		}

		// DURABLE WRITE-BEFORE-MERGE (0600 temp file + fsync + atomic rename).
		list := make([]Loop_Merge_Intent, len(loop_merge_store.snap.intents), context.temp_allocator)
		copy(list, loop_merge_store.snap.intents)
		list[idx].state = "pending"
		list[idx].token_spent = true
		list[idx].preview.token_spent = true
		list[idx].confirmed_by = actor
		list[idx].confirmed_at = now_phase3
		if cerr := loop_merge_store_commit_locked(list); cerr != "" {
			return fail_res(fmt.tprintf("Continue on Mac: could not persist merge intent: %s", cerr), merge_token, nil, allocator)
		}
	}

	// Phase 4: Execute merge (outside mutex). Intent is ALREADY durably "pending" & spent on disk.
	do_merge := merge_fn
	if do_merge == nil do do_merge = loop_gh_merge_pr
	exec_res := do_merge(resolved, pv_snap.pr_number, pv_snap.head_sha, context.temp_allocator)
	now_phase4 := now_override > 0 ? now_override : loop_now()

	// Treat a .Merged claim without a valid full 40-hex merged_sha as Ambiguous!
	if exec_res.status == .Merged && !loop_merge_sha_full(exec_res.merged_sha) {
		exec_res.status = .Ambiguous
		exec_res.error = "merge returned without a valid full 40-hex commit SHA; verify on Mac"
	}

	switch exec_res.status {
	case .Merged:
		// Record the confirmed merge in loop_findings.odin using fresh post-merge timestamp!
		merr := loop_fix_merged(finding_id, finding_v, pv_snap.head_sha, exec_res.merged_sha, now_phase4, actor)
		sync.guard(&loop_merge_store.mu)
		loop_merge_store_load_locked()
		if idx := loop_merge_find_token_locked(merge_token); idx >= 0 {
			list := make([]Loop_Merge_Intent, len(loop_merge_store.snap.intents), context.temp_allocator)
			copy(list, loop_merge_store.snap.intents)
			list[idx].merged_sha = exec_res.merged_sha
			if merr == "" {
				list[idx].state = "merged"
				list[idx].finished_at = max(now_phase4, now_phase3)
				list[idx].error = ""
			} else {
				// PR merged on GitHub, but loop_findings refused recording: keep pending & spent!
				list[idx].state = "pending"
				list[idx].error = fmt.tprintf("PR merged as %s but findings update failed: %s", exec_res.merged_sha[:12], merr)
			}
			_ = loop_merge_store_commit_locked(list)
		}
		if merr != "" {
			msg := fmt.tprintf("Continue on Mac: PR merged as %s but findings store rejected update: %s", exec_res.merged_sha[:12], merr)
			return {
				ok         = false,
				gate       = loop_gate_mac(msg, nil, allocator),
				merged_sha = strings.clone(exec_res.merged_sha, allocator),
				ambiguous  = true,
				intent_id  = strings.clone(merge_token, allocator),
				error      = strings.clone(msg, allocator),
			}
		}
		return {
			ok         = true,
			gate       = {outcome = .Confirm_Allowed},
			merged_sha = strings.clone(exec_res.merged_sha, allocator),
			intent_id  = strings.clone(merge_token, allocator),
		}

	case .Refused:
		reason := exec_res.error != "" ? exec_res.error : "GitHub refused merge"
		sync.guard(&loop_merge_store.mu)
		loop_merge_store_load_locked()
		mark_failed_locked(merge_token, actor, reason, max(now_phase4, now_phase3))
		return fail_res(fmt.tprintf("Continue on Mac: %s", reason), merge_token, nil, allocator)

	case .Ambiguous:
		// NEVER retry; leave state = "pending" and token_spent = true durably on disk!
		reason := exec_res.error != "" ? exec_res.error : "merge outcome is ambiguous; verify on Mac"
		sync.guard(&loop_merge_store.mu)
		loop_merge_store_load_locked()
		if idx := loop_merge_find_token_locked(merge_token); idx >= 0 {
			list := make([]Loop_Merge_Intent, len(loop_merge_store.snap.intents), context.temp_allocator)
			copy(list, loop_merge_store.snap.intents)
			list[idx].state = "pending"
			list[idx].token_spent = true
			list[idx].preview.token_spent = true
			list[idx].error = reason
			_ = loop_merge_store_commit_locked(list)
		}
		msg := fmt.tprintf("Continue on Mac: %s", reason)
		return {
			ok        = false,
			gate      = loop_gate_mac(msg, nil, allocator),
			ambiguous = true,
			intent_id = strings.clone(merge_token, allocator),
			error     = strings.clone(msg, allocator),
		}
	}
	return fail_res("Continue on Mac: unexpected merge execution result", merge_token, nil, allocator)
}

// ---- Test-only read-only store invariant ----

when ODIN_TEST {
	// Pure read-only invariant check over the published merge intents snapshot and its 0600 file.
	@(private = "package")
	loop_merge_intents_check :: proc() -> string {
		sync.guard(&loop_merge_store.mu)
		loop_merge_store_load_locked()
		snap := loop_merge_store.snap
		if snap.load_error != "" do return snap.load_error
		if len(snap.intents) > LOOP_MERGE_INTENTS_MAX do return "too many merge intents"

		seen_tok := make(map[string]bool, context.temp_allocator)
		seen_pending := make(map[string]bool, context.temp_allocator)
		for it in snap.intents {
			if why := loop_merge_intent_valid(it); why != "" do return why
			if seen_tok[it.token] do return "duplicate merge token"
			seen_tok[it.token] = true
			if it.state == "pending" {
				pkey := fmt.tprintf("%s#%d", it.preview.finding_id, it.preview.attempt_n)
				if seen_pending[pkey] do return "multiple pending intents for same finding attempt"
				seen_pending[pkey] = true
			}
		}

		// Verify persisted file is a regular 0600 non-symlink file when present.
		path := loop_merge_intents_path()
		if path != "" {
			st: posix.stat_t
			if posix.lstat(strings.clone_to_cstring(path, context.temp_allocator), &st) == .OK {
				if !posix.S_ISREG(st.st_mode) do return "merge-intents.json is not a regular file"
				if (u32(transmute(posix._mode_t)st.st_mode) & 0o777) != 0o600 do return "merge-intents.json does not have 0600 permissions"
			}
		}
		return ""
	}
}
