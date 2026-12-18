package core

// Shared runtime scoping for Self-Improving Harness v2 (projects x harnesses x models).
//
// Plain AND filter:
//   - Every non-empty axis (projects, harnesses, models) must match.
//   - An empty axis matches all values for that axis.
//   - Fail-closed: if `scope.invalid` is true, `scope_matches` ALWAYS returns false.
//
// Project identity uses canonical repo root / git common dir (pure Odin, no git subprocess),
// so linked worktrees share their parent repository's scope and identically named repos at
// different paths never collide.
//
// Model matching strips provider prefixes (`anthropic/`, `claude-bridge-work/`, `us.openai.`)
// and thinking suffixes (`:medium`, `:high`), matching case-insensitively on exact id,
// wildcard glob (`*`), or token-boundary family (`haiku`, `claude-haiku`, `qwen`, `gpt-5`).

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:time"

SCOPE_GIT_FILE_MAX :: 4096
SCOPE_GIT_WALK_MAX :: 64
SCOPE_CANON_CACHE_CAP :: 4096
SCOPE_CANON_CACHE_TTL :: 30 * time.Second

@(private = "file")
Scope_Canon_Entry :: struct {
	value:      string, // heap
	expires_at: time.Tick,
}

@(private = "file")
Scope_Canon_Cache :: struct {
	mu:      sync.Mutex,
	entries: map[string]Scope_Canon_Entry, // heap key & value
}

@(private = "file")
scope_canon_cache: Scope_Canon_Cache

@(private = "package")
scope_canon_cache_len :: proc() -> int {
	sync.lock(&scope_canon_cache.mu)
	defer sync.unlock(&scope_canon_cache.mu)
	return len(scope_canon_cache.entries)
}

// Clears the bounded scope_canonical_project() cache (called on shutdown and test resets).
scope_canonical_project_cache_reset :: proc() {
	heap := runtime.heap_allocator()
	sync.lock(&scope_canon_cache.mu)
	for k, v in scope_canon_cache.entries {
		delete(k, heap)
		delete(v.value, heap)
	}
	delete(scope_canon_cache.entries)
	scope_canon_cache.entries = {}
	sync.unlock(&scope_canon_cache.mu)
}

Artifact_Scope :: struct {
	projects:          []string,
	harnesses:         []string,
	models:            []string,
	invalid:           bool,
	raw_invalid_lines: []string,
}

Caller_Runtime_Scope :: struct {
	project_root: string,
	workspace:    string, // exact project key for launch assignments, not the canonical repo root
	harness:      string,
	model:        string,
}

// ---- harness normalization ----

scope_normalize_harness :: proc(raw: string) -> string {
	s := strings.to_lower(strings.trim_space(raw), context.temp_allocator)
	switch s {
	case "pi", "claude", "codex", "agy", "copilot":
		return s
	}
	return ""
}

// ---- pure-Odin git common-dir / repo-root canonicalization ----

@(private = "file")
scope_read_small_file :: proc(path: string, allocator := context.temp_allocator) -> (text: string, ok: bool) {
	cpath := strings.clone_to_cstring(path, context.temp_allocator)
	fd := posix.open(fio_c(cpath), {.NOFOLLOW, .NONBLOCK, .CLOEXEC})
	if fd < 0 do return "", false
	defer posix.close(fd)

	st: posix.stat_t
	if posix.fstat(fd, &st) != .OK || !posix.S_ISREG(st.st_mode) do return "", false
	if st.st_size <= 0 || i64(st.st_size) > SCOPE_GIT_FILE_MAX do return "", false

	buf := make([]u8, int(st.st_size), allocator)
	got := 0
	for got < len(buf) {
		n := posix.read(fd, &buf[got], uint(len(buf)) - uint(got))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return "", false
		}
		if n == 0 do break
		got += int(n)
	}
	return string(buf[:got]), true
}

@(private = "file")
scope_first_line :: proc(s: string) -> string {
	t := s
	if nl := strings.index_any(t, "\r\n"); nl >= 0 {
		t = t[:nl]
	}
	return strings.trim_space(t)
}

@(private = "file")
scope_trim_path :: proc(p: string) -> string {
	if p == "/" do return "/"
	t := strings.trim_right(p, "/")
	return t == "" ? "/" : t
}

// Resolves `path` to its canonical project path purely in Odin (no git subprocess).
// Expands leading `~/`, resolves symlinks via `fs_real`, and walks upward looking for `.git`:
//   - Linked git worktree (`.git` regular file with `gitdir:` + `<gitdir>/commondir`):
//     maps the worktree root to the main repo root while preserving any relative subpath
//     inside the worktree (so `/w/mono-wt/svc-a` -> `/w/mono/svc-a`, NOT `/w/mono`).
//   - Normal git repo (`.git` directory) or non-git folder (including folders under a `~/.git`
//     dotfiles repo): returns `fs_real(path)` unchanged so monorepo subprojects and non-git
//     folders under `~` stay strictly separate.
scope_canonical_project :: proc(path: string, allocator := context.temp_allocator) -> string {
	raw := strings.trim_space(path)
	if raw == "" do return ""
	if strings.has_prefix(raw, "~/") {
		if home := os.get_env("HOME", context.temp_allocator); home != "" {
			raw = fmt.tprintf("%s/%s", strings.trim_right(home, "/"), raw[2:])
		}
	}

	// Fast bounded 4096-entry TTL cache (thread-safe: called from both core thread and sync worker).
	now := time.tick_now()
	sync.lock(&scope_canon_cache.mu)
	if entry, ok := scope_canon_cache.entries[raw]; ok && now._nsec < entry.expires_at._nsec {
		res := strings.clone(entry.value, allocator)
		sync.unlock(&scope_canon_cache.mu)
		return res
	}
	sync.unlock(&scope_canon_cache.mu)

	computed := scope_canonical_project_uncached(raw, context.temp_allocator)

	heap := runtime.heap_allocator()
	exp := time.tick_add(time.tick_now(), SCOPE_CANON_CACHE_TTL)
	sync.lock(&scope_canon_cache.mu)
	if scope_canon_cache.entries.allocator.procedure == nil {
		scope_canon_cache.entries = make(map[string]Scope_Canon_Entry, 64, heap)
	}
	if prev, has := scope_canon_cache.entries[raw]; has {
		delete(prev.value, heap)
		scope_canon_cache.entries[raw] = Scope_Canon_Entry{
			value      = strings.clone(computed, heap),
			expires_at = exp,
		}
	} else {
		if len(scope_canon_cache.entries) >= SCOPE_CANON_CACHE_CAP {
			// Evict expired entries first; if still at capacity, clear to stay strictly bounded.
			now2 := time.tick_now()
			expired := make([dynamic]string, 0, 16, context.temp_allocator)
			for k, v in scope_canon_cache.entries {
				if now2._nsec >= v.expires_at._nsec do append(&expired, k)
			}
			for k in expired {
				if v, ok := scope_canon_cache.entries[k]; ok {
					delete(v.value, heap)
					delete_key(&scope_canon_cache.entries, k)
					delete(k, heap)
				}
			}
			if len(scope_canon_cache.entries) >= SCOPE_CANON_CACHE_CAP {
				for k, v in scope_canon_cache.entries {
					delete(k, heap)
					delete(v.value, heap)
				}
				clear(&scope_canon_cache.entries)
			}
		}
		scope_canon_cache.entries[strings.clone(raw, heap)] = Scope_Canon_Entry{
			value      = strings.clone(computed, heap),
			expires_at = exp,
		}
	}
	sync.unlock(&scope_canon_cache.mu)

	return strings.clone(computed, allocator)
}

// Local Settings snapshots only. A cold alias stays a distinct row rather
// than making an editor read or save walk every registered repository.
@(private = "package")
tool_edit_project_roots :: proc(b: ^strings.Builder) {
	strings.write_string(b, `,"project_roots":{`)
	first := true
	now := time.tick_now()
	sync.lock(&scope_canon_cache.mu)
	defer sync.unlock(&scope_canon_cache.mu)
	for &p in state.projects {
		if p.machine != 0 || p.group != .Projects || !p.repo || p.missing do continue
		entry, ok := scope_canon_cache.entries[p.cwd]
		if !ok || now._nsec >= entry.expires_at._nsec || entry.value == "" || entry.value == p.cwd do continue
		if !first do strings.write_byte(b, ',')
		first = false
		json_quote(b, p.cwd)
		strings.write_byte(b, ':')
		json_quote(b, entry.value)
	}
	strings.write_byte(b, '}')
}

// Bidirectional linked-worktree verification:
//   1) `cd_real` is an existing real directory (not a symlink).
//   2) `gd_real` is a direct child `<cd_real>/worktrees/<name>`.
//   3) `<gd_real>/gitdir` is a regular file whose first line resolves back to `dotgit_path` (`<cur>/.git`).
@(private = "file")
scope_verify_worktree_backlink :: proc(dotgit_path, gd_real, cd_real: string) -> bool {
	if dotgit_path == "" || gd_real == "" || cd_real == "" do return false
	cd_st: posix.stat_t
	if posix.lstat(fio_c(strings.clone_to_cstring(cd_real, context.temp_allocator)), &cd_st) != .OK ||
	   !posix.S_ISDIR(cd_st.st_mode) {
		return false
	}
	wt_prefix := fmt.tprintf("%s/worktrees/", cd_real)
	if !strings.has_prefix(gd_real, wt_prefix) do return false
	wt_name := gd_real[len(wt_prefix):]
	if wt_name == "" || strings.index_byte(wt_name, '/') >= 0 || wt_name == "." || wt_name == ".." {
		return false
	}
	back_path := fmt.tprintf("%s/gitdir", gd_real)
	back_st: posix.stat_t
	if posix.lstat(fio_c(strings.clone_to_cstring(back_path, context.temp_allocator)), &back_st) != .OK ||
	   !posix.S_ISREG(back_st.st_mode) {
		return false
	}
	bdata, bok := scope_read_small_file(back_path, context.temp_allocator)
	if !bok do return false
	back := scope_first_line(bdata)
	if back == "" do return false
	if !filepath.is_abs(back) {
		back, _ = filepath.join({gd_real, back}, context.temp_allocator)
	}
	back_real := fs_real(back)
	g_real := fs_real(dotgit_path)
	return back_real != "" && g_real != "" && scope_trim_path(back_real) == scope_trim_path(g_real)
}

@(private = "file")
scope_canonical_project_uncached :: proc(raw: string, allocator := context.temp_allocator) -> string {
	base := fs_real(raw)
	if base == "" {
		cleaned, _ := filepath.clean(raw, context.temp_allocator)
		base = cleaned
	}
	base = scope_trim_path(base)

	cur := base
	for _ in 0 ..< SCOPE_GIT_WALK_MAX {
		g := cur == "/" ? "/.git" : fmt.tprintf("%s/.git", cur)
		st: posix.stat_t
		if posix.lstat(fio_c(strings.clone_to_cstring(g, context.temp_allocator)), &st) == .OK {
			if posix.S_ISDIR(st.st_mode) {
				// Normal repo (.git directory): keep `base` unchanged so monorepo subprojects
				// and folders under a `~/.git` dotfiles repo never collapse together.
				return strings.clone(base, allocator)
			}
			if posix.S_ISREG(st.st_mode) {
				if data, rok := scope_read_small_file(g, context.temp_allocator); rok {
					line := scope_first_line(data)
					if strings.has_prefix(line, "gitdir:") {
						gd := strings.trim_space(line[len("gitdir:"):])
						if gd != "" {
							if !filepath.is_abs(gd) {
								gd, _ = filepath.join({cur, gd}, context.temp_allocator)
							}
							gd_real := fs_real(gd)
							if gd_real != "" {
								gd_real = scope_trim_path(gd_real)
								cpath := fmt.tprintf("%s/commondir", gd_real)
								if cdata, cok := scope_read_small_file(cpath, context.temp_allocator); cok {
									cd := scope_first_line(cdata)
									if cd != "" {
										if !filepath.is_abs(cd) {
											cd, _ = filepath.join({gd_real, cd}, context.temp_allocator)
										}
										cd_real := fs_real(cd)
										if cd_real != "" {
											cd_real = scope_trim_path(cd_real)
											if scope_verify_worktree_backlink(g, gd_real, cd_real) {
												main_root := filepath.base(cd_real) == ".git" ? scope_trim_path(filepath.dir(cd_real)) : cd_real
												if base == cur {
													return strings.clone(main_root, allocator)
												}
												if cur != "/" && strings.has_prefix(base, fmt.tprintf("%s/", cur)) {
													rel := base[len(cur) + 1:]
													if rel != "" {
														return fmt.aprintf("%s/%s", main_root, rel, allocator = allocator)
													}
												}
												return strings.clone(main_root, allocator)
											}
										}
									}
								}
							}
							// Non-worktree or unverified .git file (e.g. submodule or forged commondir): preserve `base`.
							return strings.clone(base, allocator)
						}
					}
				}
			}
			break
		}

		if cur == "/" do break
		parent := scope_trim_path(filepath.dir(cur))
		if parent == cur do break
		cur = parent
	}

	return strings.clone(base, allocator)
}

// Resolves `path` to its canonical git repository root for session consolidation:
//   1. Calls `scope_canonical_project(path)` (which resolves symlinks and linked worktrees with commondir).
//   2. Walks upward for `.git`:
//      - If `.git` is a directory, returns `canon` immediately (never rewrites standalone repos).
//      - If `.git` is a regular file containing `gitdir: <dir>` with verified `<main>/.git/worktrees/<name>`
//        and bidirectional `<gitdir>/gitdir` back-link, returns `<main_root>` (preserving any relative subpath).
//   3. Fallback for deleted worktrees in history: if the path has a `<parent>/<repo>-worktrees/<slug>`
//      segment (and either `<parent>/<repo>` exists on disk or `canon` no longer exists), normalizes
//      it to `<parent>/<repo>` while preserving any trailing subpath after `<slug>/`.
scope_canonical_repo_root :: proc(path: string, allocator := context.temp_allocator) -> string {
	canon := scope_canonical_project(path, context.temp_allocator)
	if canon == "" do return ""

	// 1. Walk upward for `.git`.
	canon_exists := os.exists(fio(canon))
	cur := canon
	for _ in 0 ..< SCOPE_GIT_WALK_MAX {
		g := cur == "/" ? "/.git" : fmt.tprintf("%s/.git", cur)
		st: posix.stat_t
		if posix.lstat(fio_c(strings.clone_to_cstring(g, context.temp_allocator)), &st) == .OK {
			if posix.S_ISDIR(st.st_mode) {
				// Real standalone git repo (.git directory) for an existing path: NEVER fall through
				// to `-worktrees/` heuristic. If `canon` no longer exists on disk, an ancestor `.git/`
				// (e.g. ~/.git dotfiles) must not block the deleted-worktree `-worktrees/` fallback.
				if canon_exists {
					return strings.clone(canon, allocator)
				}
				break
			}
			if posix.S_ISREG(st.st_mode) {
				if data, rok := scope_read_small_file(g, context.temp_allocator); rok {
					line := scope_first_line(data)
					if strings.has_prefix(line, "gitdir:") {
						gd := strings.trim_space(line[len("gitdir:"):])
						if gd != "" {
							if !filepath.is_abs(gd) {
								gd, _ = filepath.join({cur, gd}, context.temp_allocator)
							}
							gd_real := fs_real(gd)
							if gd_real != "" {
								gd_real = scope_trim_path(gd_real)
								if wt_idx := strings.index(gd_real, "/.git/worktrees/"); wt_idx > 0 {
									cd_real := scope_trim_path(fmt.tprintf("%s/.git", gd_real[:wt_idx]))
									if scope_verify_worktree_backlink(g, gd_real, cd_real) {
										main_root := scope_trim_path(gd_real[:wt_idx])
										if real := fs_real(main_root); real != "" {
											main_root = scope_trim_path(real)
										}
										if canon != cur && cur != "/" && strings.has_prefix(canon, fmt.tprintf("%s/", cur)) {
											rel := canon[len(cur) + 1:]
											if rel != "" {
												return fmt.aprintf("%s/%s", main_root, rel, allocator = allocator)
											}
										}
										return strings.clone(main_root, allocator)
									}
								}
							}
							// Unverified `.git` file (e.g. forged gitdir or submodule): never rewrite or fall through.
							if canon_exists {
								return strings.clone(canon, allocator)
							}
						}
					}
				}
			}
			break
		}
		if cur == "/" do break
		parent := scope_trim_path(filepath.dir(cur))
		if parent == cur do break
		cur = parent
	}

	// 2. Fallback for deleted worktrees already in history: `<parent>/<repo>-worktrees/<slug>[/<subpath>]`.
	if idx := strings.index(canon, "-worktrees/"); idx > 0 && canon[idx - 1] != '/' {
		after := canon[idx + len("-worktrees/"):]
		if len(after) > 0 && after[0] != '/' {
			cand := scope_trim_path(canon[:idx])
			if cand != "" && cand != "/" {
				cand_exists := os.is_dir(fio(cand))
				if cand_exists || !os.exists(fio(canon)) {
					if real := fs_real(cand); real != "" {
						cand = scope_trim_path(real)
					}
					// Preserve trailing subpath after `<slug>/` consistently with live worktrees.
					if slash := strings.index_byte(after, '/'); slash > 0 && slash + 1 < len(after) {
						sub := scope_trim_path(after[slash + 1:])
						if sub != "" && sub != "/" {
							return fmt.aprintf("%s/%s", cand, sub, allocator = allocator)
						}
					}
					return strings.clone(cand, allocator)
				}
			}
		}
	}

	return strings.clone(canon, allocator)
}

// ---- provider-stripped & thinking-stripped model matching ----

@(private = "file")
scope_is_provider_dot_segment :: proc(seg: string) -> bool {
	if len(seg) == 0 do return false
	for i in 0 ..< len(seg) {
		c := seg[i]
		if !((c >= 'a' && c <= 'z') || c == '-' || c == '_') {
			return false
		}
	}
	return true
}

@(private = "file")
scope_is_thinking_suffix :: proc(suf: string) -> bool {
	switch suf {
	case "off", "none", "minimal", "low", "medium", "high", "xhigh", "max", "0":
		return true
	}
	return false
}

// Normalizes a model id for matching:
//   - lowercase & trimmed
//   - strips slash provider prefixes (`anthropic/`, `claude-bridge-work/`, `openrouter/qwen/`)
//   - strips alpha-only dot provider/region prefixes (`us.openai.`, `eu.anthropic.`) without
//     stripping version dots (`gpt-5.4`, `qwen3.5-35b-a3b`)
//   - strips thinking/Bedrock suffixes (`:low`, `:medium`, `:high`, `:max`, `:0`, etc.)
scope_normalize_model :: proc(raw: string, allocator := context.temp_allocator) -> string {
	s := strings.to_lower(strings.trim_space(raw), context.temp_allocator)
	if s == "" || s == "<synthetic>" do return ""

	// 1. Strip slash provider prefix(es)
	if slash := strings.last_index_byte(s, '/'); slash >= 0 {
		s = s[slash + 1:]
	}
	if s == "" do return ""

	// 2. Strip alpha-only dot provider/region prefix(es) (e.g. "us.openai.gpt-5.4" -> "gpt-5.4")
	for {
		dot := strings.index_byte(s, '.')
		if dot <= 0 || dot + 1 >= len(s) do break
		if !scope_is_provider_dot_segment(s[:dot]) do break
		s = s[dot + 1:]
	}

	// 3. Strip thinking/version suffix after ':' when recognized
	if colon := strings.last_index_byte(s, ':'); colon > 0 && colon + 1 < len(s) {
		if scope_is_thinking_suffix(s[colon + 1:]) {
			s = s[:colon]
		}
	}

	s = strings.trim_space(s)
	return allocator == context.temp_allocator ? s : strings.clone(s, allocator)
}

@(private = "file")
scope_glob_match :: proc(pattern, text: string) -> bool {
	pi, ti := 0, 0
	star_pi, star_ti := -1, -1
	for ti < len(text) {
		if pi < len(pattern) && pattern[pi] == text[ti] {
			pi += 1
			ti += 1
		} else if pi < len(pattern) && pattern[pi] == '*' {
			star_pi = pi
			star_ti = ti
			pi += 1
		} else if star_pi >= 0 {
			pi = star_pi + 1
			star_ti += 1
			ti = star_ti
		} else {
			return false
		}
	}
	for pi < len(pattern) && pattern[pi] == '*' {
		pi += 1
	}
	return pi == len(pattern)
}

@(private = "file")
scope_is_model_delim :: proc(c: u8) -> bool {
	return c == '-' || c == '_' || c == '.' || c == ':'
}

@(private = "file")
scope_is_alpha :: proc(c: u8) -> bool {
	return c >= 'a' && c <= 'z'
}

@(private = "file")
scope_is_digit :: proc(c: u8) -> bool {
	return c >= '0' && c <= '9'
}

// Matches a normalized model pattern against a normalized actual model id.
// Supports exact match, wildcard glob (`*`), or token-boundary family/prefix match
// (e.g. `claude-haiku`, `claude-haiku*`, `haiku` match `anthropic/claude-haiku-4-5:medium`;
// `qwen` matches `qwen3.5-35b-a3b`; `gpt` and `gpt-5` match `us.openai.gpt-5.4`).
scope_model_matches :: proc(pattern, actual: string) -> bool {
	p := scope_normalize_model(pattern, context.temp_allocator)
	a := scope_normalize_model(actual, context.temp_allocator)
	if p == "" || a == "" do return false
	if p == "*" do return true
	if strings.index_byte(p, '*') >= 0 {
		return scope_glob_match(p, a)
	}
	if a == p do return true
	if len(p) > len(a) do return false

	// Token-boundary scan: pattern must start at 0 or after a delimiter, and end at len(a),
	// before a delimiter, or at a letter->digit transition (e.g. "qwen" -> "qwen3.5-35b-a3b").
	pos := 0
	for pos <= len(a) - len(p) {
		idx := strings.index(a[pos:], p)
		if idx < 0 do return false
		start := pos + idx
		end := start + len(p)
		left_ok := start == 0 || scope_is_model_delim(a[start - 1])
		right_ok := end == len(a) ||
			scope_is_model_delim(a[end]) ||
			(scope_is_alpha(p[len(p) - 1]) && scope_is_digit(a[end]))
		if left_ok && right_ok do return true
		pos = start + 1
	}
	return false
}

// ---- scope matching (fail-closed plain AND filter) ----

// A read-only projection can reuse the filesystem walk for identical paths
// within that projection. Callers making policy decisions get a fresh walk.
@(private = "file")
scope_root_for_match :: proc(path: string, roots: ^map[string]string) -> string {
	if roots == nil do return scope_canonical_repo_root(path)
	if root, ok := roots[path]; ok do return root
	root := scope_canonical_repo_root(path)
	roots[path] = root
	return root
}

// Whether a single `scope_projects` entry matches `actual_proj_canon` (already canonicalized
// via `scope_canonical_repo_root`). Shared by `scope_matches` and scoped inventory/list
// projection so project matching and path redaction can never drift.
@(private = "package")
scope_project_entry_matches :: proc(scope_entry, actual_proj_canon: string, roots: ^map[string]string = nil) -> bool {
	if actual_proj_canon == "" do return false
	canon_p := scope_root_for_match(scope_entry, roots)
	return canon_p != "" && (actual_proj_canon == canon_p || (canon_p != "/" && strings.has_prefix(actual_proj_canon, fmt.tprintf("%s/", canon_p))))
}

scope_matches :: proc(scope: Artifact_Scope, project_root, harness, model: string, roots: ^map[string]string = nil) -> bool {
	// Fail closed: an invalid/unparseable scope NEVER falls back to global.
	if scope.invalid do return false

	if len(scope.projects) > 0 {
		actual_proj := scope_root_for_match(project_root, roots)
		if actual_proj == "" do return false
		matched := false
		for p in scope.projects {
			if scope_project_entry_matches(p, actual_proj, roots) {
				matched = true
				break
			}
		}
		if !matched do return false
	}

	if len(scope.harnesses) > 0 {
		actual_h := scope_normalize_harness(harness)
		if actual_h == "" do return false
		matched := false
		for h in scope.harnesses {
			if scope_normalize_harness(h) == actual_h {
				matched = true
				break
			}
		}
		if !matched do return false
	}

	if len(scope.models) > 0 {
		if strings.trim_space(model) == "" do return false
		matched := false
		for m in scope.models {
			if scope_model_matches(m, model) {
				matched = true
				break
			}
		}
		if !matched do return false
	}

	return true
}

// ---- single-line frontmatter & CSV parsing / formatting ----

@(private = "file")
scope_unquote :: proc(raw: string) -> string {
	s := strings.trim_space(raw)
	if len(s) >= 2 && ((s[0] == '"' && s[len(s) - 1] == '"') || (s[0] == '\'' && s[len(s) - 1] == '\'')) {
		return strings.trim_space(s[1:len(s) - 1])
	}
	return s
}

@(private = "file")
scope_token_has_bad_chars :: proc(tok: string) -> bool {
	if tok == "" do return true
	for i in 0 ..< len(tok) {
		c := tok[i]
		if c < 0x20 || c == 0x7f || c == '[' || c == ']' || c == '{' || c == '}' {
			return true
		}
	}
	return false
}

scope_append_invalid_line :: proc(scope: ^Artifact_Scope, raw_line: string, allocator := context.temp_allocator) {
	scope.invalid = true
	clean := one_line(raw_line, allocator)
	if clean == "" do return
	if raw_data(clean) == raw_data(raw_line) && allocator != context.temp_allocator {
		clean = strings.clone(clean, allocator)
	}
	next := make([]string, len(scope.raw_invalid_lines) + 1, allocator)
	copy(next, scope.raw_invalid_lines)
	next[len(scope.raw_invalid_lines)] = clean
	scope.raw_invalid_lines = next
}

scope_is_clear_token :: proc(raw: string) -> bool {
	s := strings.to_lower(scope_unquote(raw), context.temp_allocator)
	return s == "*" || s == "all"
}

@(private = "package")
scope_parse_axis_csv :: proc(axis, raw_val: string, allocator := context.temp_allocator) -> (items: []string, ok: bool, err: string) {
	val := scope_unquote(raw_val)
	if val == "" {
		return nil, false, fmt.tprintf("%s must not be empty", axis)
	}
	if strings.has_prefix(val, "[") || strings.has_prefix(val, "{") || strings.has_prefix(val, "-") {
		return nil, false, fmt.tprintf("%s must be a single-line comma-separated list", axis)
	}

	parts := strings.split(val, ",", context.temp_allocator)
	out := make([dynamic]string, 0, len(parts), allocator)
	for part in parts {
		tok := strings.trim_space(part)
		if scope_token_has_bad_chars(tok) {
			return nil, false, fmt.tprintf("%s contains an empty or invalid token", axis)
		}
		switch axis {
		case "scope_projects":
			if !strings.has_prefix(tok, "/") && !strings.has_prefix(tok, "~/") {
				return nil, false, fmt.tprintf("scope_projects path %q must be absolute (starting with / or ~/)", tok)
			}
			append(&out, strings.clone(tok, allocator))
		case "scope_harnesses":
			h := scope_normalize_harness(tok)
			if h == "" {
				return nil, false, fmt.tprintf("unrecognized harness %q in scope_harnesses (must be pi, claude, or codex)", tok)
			}
			append(&out, strings.clone(h, allocator))
		case "scope_models":
			if scope_normalize_model(tok, context.temp_allocator) == "" {
				return nil, false, fmt.tprintf("invalid model pattern %q in scope_models", tok)
			}
			append(&out, strings.clone(tok, allocator))
		case:
			return nil, false, fmt.tprintf("unknown scope axis %q", axis)
		}
	}
	if len(out) == 0 {
		return nil, false, fmt.tprintf("%s must contain at least one value", axis)
	}
	return out[:], true, ""
}

// Parses a single-line `scope_*` frontmatter key/value into `scope`.
// Returns true if `key` is a `scope_*` key (handled or rejected as invalid).
// Fail-closed: any empty value, empty CSV token, YAML flow list, relative project path,
// unknown harness, duplicate key, or unknown `scope_*` key sets `scope.invalid = true`
// and preserves the raw invalid line so re-formatting never silently turns it global.
scope_parse_line :: proc(scope: ^Artifact_Scope, key, raw_val: string, allocator := context.temp_allocator) -> bool {
	if !strings.has_prefix(key, "scope_") do return false
	raw_line := raw_val != "" ? fmt.tprintf("%s: %s", key, raw_val) : fmt.tprintf("%s:", key)
	switch key {
	case "scope_projects":
		if len(scope.projects) > 0 {
			scope_append_invalid_line(scope, raw_line, allocator)
			return true
		}
		items, ok, _ := scope_parse_axis_csv("scope_projects", raw_val, allocator)
		if !ok {
			scope_append_invalid_line(scope, raw_line, allocator)
		} else {
			scope.projects = items
		}
	case "scope_harnesses":
		if len(scope.harnesses) > 0 {
			scope_append_invalid_line(scope, raw_line, allocator)
			return true
		}
		items, ok, _ := scope_parse_axis_csv("scope_harnesses", raw_val, allocator)
		if !ok {
			scope_append_invalid_line(scope, raw_line, allocator)
		} else {
			scope.harnesses = items
		}
	case "scope_models":
		if len(scope.models) > 0 {
			scope_append_invalid_line(scope, raw_line, allocator)
			return true
		}
		items, ok, _ := scope_parse_axis_csv("scope_models", raw_val, allocator)
		if !ok {
			scope_append_invalid_line(scope, raw_line, allocator)
		} else {
			scope.models = items
		}
	case:
		// Unknown scope_* axis: fail closed and preserve raw line.
		scope_append_invalid_line(scope, raw_line, allocator)
	}
	return true
}

// Parses a single axis string for `Skill_Write{op="update"}`.
// `"*"` or `"all"` explicitly clears the axis (`cleared = true, items = nil`).
scope_parse_update_axis :: proc(axis, raw_val: string, allocator := context.temp_allocator) -> (items: []string, cleared: bool, err: string) {
	if scope_is_clear_token(raw_val) {
		return nil, true, ""
	}
	parsed, ok, perr := scope_parse_axis_csv(axis, raw_val, allocator)
	if !ok do return nil, false, perr
	return parsed, false, ""
}

// Parses optional CSV fields (as passed by Skill_Write) into an Artifact_Scope.
// Empty strings leave that axis unconstrained; `"*"` / `"all"` explicitly leaves it global;
// non-empty invalid strings return an error.
scope_parse_csv_fields :: proc(projects_csv, harnesses_csv, models_csv: string, allocator := context.temp_allocator) -> (scope: Artifact_Scope, err: string) {
	if strings.trim_space(projects_csv) != "" && !scope_is_clear_token(projects_csv) {
		items, ok, e := scope_parse_axis_csv("scope_projects", projects_csv, allocator)
		if !ok do return {invalid = true}, e
		scope.projects = items
	}
	if strings.trim_space(harnesses_csv) != "" && !scope_is_clear_token(harnesses_csv) {
		items, ok, e := scope_parse_axis_csv("scope_harnesses", harnesses_csv, allocator)
		if !ok do return {invalid = true}, e
		scope.harnesses = items
	}
	if strings.trim_space(models_csv) != "" && !scope_is_clear_token(models_csv) {
		items, ok, e := scope_parse_axis_csv("scope_models", models_csv, allocator)
		if !ok do return {invalid = true}, e
		scope.models = items
	}
	return scope, ""
}

// Formats non-empty scope axes as single-line YAML frontmatter entries.
// If `scope.invalid` is true, re-emits preserved raw invalid lines (or a fail-closed marker)
// so formatting an invalid scope can NEVER silently drop the invalid axis and become global.
scope_format_lines :: proc(b: ^strings.Builder, scope: Artifact_Scope) {
	if len(scope.projects) > 0 {
		strings.write_string(b, "scope_projects: ")
		for p, i in scope.projects {
			if i > 0 do strings.write_string(b, ", ")
			strings.write_string(b, one_line(p, context.temp_allocator))
		}
		strings.write_byte(b, '\n')
	}
	if len(scope.harnesses) > 0 {
		strings.write_string(b, "scope_harnesses: ")
		for h, i in scope.harnesses {
			if i > 0 do strings.write_string(b, ", ")
			strings.write_string(b, one_line(h, context.temp_allocator))
		}
		strings.write_byte(b, '\n')
	}
	if len(scope.models) > 0 {
		strings.write_string(b, "scope_models: ")
		for m, i in scope.models {
			if i > 0 do strings.write_string(b, ", ")
			strings.write_string(b, one_line(m, context.temp_allocator))
		}
		strings.write_byte(b, '\n')
	}
	if scope.invalid {
		if len(scope.raw_invalid_lines) > 0 {
			for raw in scope.raw_invalid_lines {
				strings.write_string(b, raw)
				strings.write_byte(b, '\n')
			}
		} else {
			strings.write_string(b, "scope_invalid: true\n")
		}
	}
}

// ASCII-only case-insensitive byte search so multi-byte Unicode characters (e.g. `İ`)
// never shift byte offsets when slicing the original string.
@(private = "file")
scope_index_ascii_ci :: proc(haystack, needle: string) -> int {
	n := len(needle)
	if n == 0 || n > len(haystack) do return -1
	ascii_low :: proc(c: u8) -> u8 {
		return (c >= 'A' && c <= 'Z') ? c + ('a' - 'A') : c
	}
	for i in 0 ..= len(haystack) - n {
		match := true
		for j in 0 ..< n {
			if ascii_low(haystack[i + j]) != ascii_low(needle[j]) {
				match = false
				break
			}
		}
		if match do return i
	}
	return -1
}

// Strips all inline `[scope: ...]` tags (case-insensitive ASCII) from `line`.
// If an unclosed `[scope:` appears, strips from `[scope:` to the end of the line (fail closed).
scope_strip_inline_tags :: proc(line: string, allocator := context.temp_allocator) -> string {
	cur := line
	for {
		idx := scope_index_ascii_ci(cur, "[scope:")
		if idx < 0 do break
		before := strings.trim_right(cur[:idx], " \t")
		rest := cur[idx + len("[scope:"):]
		close := strings.index_byte(rest, ']')
		if close < 0 {
			cur = before
			break
		}
		after := strings.trim_left(rest[close + 1:], " \t")
		if before == "" {
			cur = after
		} else if after == "" {
			cur = before
		} else {
			cur = fmt.tprintf("%s %s", before, after)
		}
	}
	trimmed := strings.trim_space(cur)
	return allocator == context.temp_allocator ? trimmed : strings.clone(trimmed, allocator)
}

// Parses an optional inline `[scope: ...]` tag on a Loaded/Recall memory bullet line, e.g.:
//   `- Use --fast flag [scope: models=haiku; projects=/abs/repo; harnesses=pi]`
// Untagged lines return `({}, false)`. Malformed `[scope:...]` tags fail closed (`{invalid = true}, true`).
scope_parse_inline_tag :: proc(line: string, allocator := context.temp_allocator) -> (scope: Artifact_Scope, has_scope: bool) {
	idx := scope_index_ascii_ci(line, "[scope:")
	if idx < 0 do return {}, false

	rest := line[idx + len("[scope:"):]
	close := strings.index_byte(rest, ']')
	if close < 0 {
		return {invalid = true}, true
	}

	inner := strings.trim_space(rest[:close])
	if inner == "" {
		return {invalid = true}, true
	}

	clauses := strings.split(inner, ";", context.temp_allocator)
	for clause in clauses {
		ct := strings.trim_space(clause)
		if ct == "" {
			return {invalid = true}, true
		}
		eq := strings.index_byte(ct, '=')
		if eq <= 0 {
			return {invalid = true}, true
		}
		k := strings.to_lower(strings.trim_space(ct[:eq]), context.temp_allocator)
		v := strings.trim_space(ct[eq + 1:])
		axis := ""
		switch k {
		case "projects", "project":
			axis = "scope_projects"
		case "harnesses", "harness":
			axis = "scope_harnesses"
		case "models", "model":
			axis = "scope_models"
		case:
			return {invalid = true}, true
		}
		scope_parse_line(&scope, axis, v, allocator)
		if scope.invalid do return scope, true
	}
	return scope, true
}

// ---- caller runtime scope resolution ----

// Resolves (canonical project_root, harness, model) from caller.tab_id, falling back to
// optional project_id / harness / model fields provided by callers, hooks, or tests.
scope_resolve_caller :: proc(caller: Caller, project_id: u64, req_harness, req_model: string) -> Caller_Runtime_Scope {
	out: Caller_Runtime_Scope

	if caller.tab_id != 0 {
		if s, tab, _ := find_tab(caller.tab_id); tab != nil {
			switch tk in tab.kind {
			case Pi_Tab:
				out.harness = "pi"
				if tk.model != "" do out.model = tk.model
			case Claude_Tab:
				out.harness = harness_word(claude_kind_harness(tk.harness))
				if tk.model != "" do out.model = tk.model
			case Shell_Tab, Editor_Tab, Changes_Tab, Markdown_Tab, Browser_Tab, App_Tab, Atlas_View_Tab:
			}
			if s != nil {
				if !s.home && s.cwd != "" {
					out.project_root = scope_canonical_project(s.cwd, context.temp_allocator)
					out.workspace, _ = catalog_workspace_key(s.project_id)
				}
				if out.harness == "" {
					switch s.agent {
					case .Pi:
						out.harness = "pi"
					case .Claude:
						if len(s.tabs) > 0 {
							if ct, is_cl := s.tabs[0].kind.(Claude_Tab); is_cl {
								out.harness = harness_word(claude_kind_harness(ct.harness))
							}
						}
					case .Files:
					}
				}
			}
		}
	}

	if out.project_root == "" && project_id != 0 {
		if p := find_project(project_id); p != nil && p.cwd != "" {
			out.project_root = scope_canonical_project(p.cwd, context.temp_allocator)
			out.workspace, _ = catalog_workspace_key(project_id)
		}
	}

	if out.harness == "" && req_harness != "" {
		out.harness = scope_normalize_harness(req_harness)
	}
	if out.model == "" && strings.trim_space(req_model) != "" {
		out.model = strings.trim_space(req_model)
	}
	return out
}
