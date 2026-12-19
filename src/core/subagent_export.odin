package core

// Non-mutating 5-harness subagent profile collector, compiler, and content-addressed staging.
//
// Reads canonical Deckhand subagent profiles from:
//   - Built-in roles (worker, reviewer, researcher, simplifier) + <notes_root>/instructions/agents/<role>.md
//   - Custom managed profiles in <notes_root>/instructions/agents/<slug>.md
//   - Project-scoped profiles in <project>/.deckhand/agents/<slug>.md (ONLY for registered projects;
//     overrides global custom slugs, never overrides built-in roles)
//
// Stages harness-native exports strictly under Deckhand's own export root (`skills_harness_export_root()`),
// with ZERO writes to ~/.pi, ~/.claude, ~/.gemini, ~/.copilot, or ~/.codex:
//   - Claude Code: <export_root>/claude-deckhand/<sha16>/agents/<slug>.md (+ optional --agents JSON)
//   - Antigravity: <export_root>/agy-subagents/<sha16>/{plugin.json,agents/<slug>.md} (linked in managed profile, global-only)
//   - Copilot CLI: <export_root>/copilot-deckhand/<sha16>/{plugin.json,agents/<slug>.agent.md}
//   - Codex CLI:   <export_root>/codex-deckhand/<sha16>/deckhand-<slug>.toml (+ -c overrides)

import "base:runtime"
import "core:crypto"
import "core:crypto/sha2"
import "core:encoding/endian"
import "core:encoding/hex"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:unicode/utf8"

COPILOT_AGENT_BODY_MAX_CHARS :: 30_000
CLAUDE_AGENTS_JSON_MAX_BYTES :: 128 * 1024

AGY_SUBAGENTS_PLUGIN_JSON :: "{\"name\":\"deckhand-subagents\",\"version\":\"1.0.0\",\"description\":\"Deckhand managed subagents\"}\n"
COPILOT_SUBAGENTS_PLUGIN_JSON :: "{\"name\":\"deckhand-subagents\",\"description\":\"Deckhand managed subagents\",\"version\":\"1.0.0\",\"agents\":\"agents/\"}\n"
CODEX_READONLY_HEADER :: "READ-ONLY ROLE: Do not modify, create, or delete files, and do not run mutating shell commands.\n\n"

Subagent_Export_Entry :: struct {
	slug:            string,
	is_builtin:      bool,
	scope_kind:      string, // "global" | "project"
	role_meta:       Subagent_Role_Meta,
	fm:              Subagent_Frontmatter,
	body:            string,
	description:     string,
	mode:            string, // "writer" | "read-only"
	read_only:       bool,
	model:           string,
	thinking:        string,
	fallback_models: []string,
	tools:           []string,
	exclude_tools:   []string,
	skills:          []string,
	mcp_servers:     []string,
	has_mcp_servers: bool,
	isolation:       string,
	permission_mode: string,
}

Subagent_Staged_File :: struct {
	rel:  string,
	data: string,
	exec: bool,
}

@(private = "file")
agy_staged_mu: sync.Mutex
@(private = "file")
agy_staged_tabs: map[u64]string

@(private = "file")
copilot_staged_mu: sync.Mutex
@(private = "file")
copilot_staged_tabs: map[u64]string

@(private = "file")
codex_staged_mu: sync.Mutex
@(private = "file")
codex_staged_tabs: map[u64]string

// ---- UTF-8, scalar, YAML, and MCP sanitization helpers ----

@(private = "package")
subagent_export_sanitize_utf8 :: proc(s: string, allocator := context.temp_allocator) -> string {
	if utf8.valid_string(s) {
		return strings.clone(s, allocator)
	}
	b := strings.builder_make(allocator)
	i := 0
	for i < len(s) {
		r, w := utf8.decode_rune_in_string(s[i:])
		if r == utf8.RUNE_ERROR && w == 1 {
			strings.write_rune(&b, utf8.RUNE_ERROR)
			i += 1
		} else {
			step := max(1, w)
			strings.write_string(&b, s[i:min(len(s), i + step)])
			i += step
		}
	}
	return strings.to_string(b)
}

@(private = "file")
subagent_export_sanitize_scalar :: proc(raw: string, allocator := context.temp_allocator) -> string {
	if raw == "" do return ""
	single := one_line(raw, context.temp_allocator)
	no_ctrl := subagent_strip_control_chars(single, context.temp_allocator)
	clean_utf8 := subagent_export_sanitize_utf8(no_ctrl, context.temp_allocator)
	return strings.clone(strings.trim_space(clean_utf8), allocator)
}

@(private = "file")
subagent_export_sanitize_description :: proc(raw, fallback: string, allocator := context.temp_allocator) -> string {
	if raw != "" {
		red := memory_redact(raw, context.temp_allocator)
		clean := subagent_export_sanitize_scalar(red, allocator)
		if clean != "" do return clean
	}
	return subagent_export_sanitize_scalar(fallback, allocator)
}

@(private = "file")
subagent_export_sanitize_body :: proc(raw: string, allocator := context.temp_allocator) -> string {
	if raw == "" do return ""
	s, _ := strings.remove_all(raw, "\x00", context.temp_allocator)
	if strings.has_prefix(s, "\xef\xbb\xbf") do s = s[3:]
	s, _ = strings.replace_all(s, "\r\n", "\n", context.temp_allocator)
	s, _ = strings.replace_all(s, "\r", "\n", context.temp_allocator)
	s = subagent_export_sanitize_utf8(s, context.temp_allocator)
	red := strings.trim_space(memory_redact(s, context.temp_allocator))
	if red == "" do return ""
	capped, _ := subagent_truncate_utf8_at_line_boundary(red, SUBAGENT_PROFILE_MAX_BYTES, context.temp_allocator)
	return strings.clone(strings.trim_space(capped), allocator)
}

// Truncates UTF-8 text to at most `max_chars` Unicode code points, preferring a newline boundary
// in the second half of the budget. Always returns valid UTF-8.
@(private = "package")
subagent_export_truncate_chars_line_boundary :: proc(
	text: string,
	max_chars: int,
	allocator := context.temp_allocator,
) -> (out: string, truncated: bool) {
	if max_chars <= 0 do return "", len(text) > 0
	clean := subagent_export_sanitize_utf8(text, context.temp_allocator)
	count := 0
	cut_byte := len(clean)
	for _, idx in clean {
		if count == max_chars {
			cut_byte = idx
			truncated = true
			break
		}
		count += 1
	}
	if !truncated {
		return strings.clone(clean, allocator), false
	}
	prefix := clean[:cut_byte]
	nl := strings.last_index_byte(prefix, '\n')
	if nl > 0 && nl >= len(prefix) / 2 {
		prefix = prefix[:nl]
	}
	return strings.clone(strings.trim_right_space(prefix), allocator), true
}

@(private = "file")
subagent_export_yaml_double_quote :: proc(s: string, allocator := context.temp_allocator) -> string {
	clean := subagent_export_sanitize_utf8(s, context.temp_allocator)
	b := strings.builder_make(allocator)
	strings.write_byte(&b, '"')
	for i in 0 ..< len(clean) {
		c := clean[i]
		switch c {
		case '"':  strings.write_string(&b, `\"`)
		case '\\': strings.write_string(&b, `\\`)
		case '\n': strings.write_string(&b, `\n`)
		case '\r': strings.write_string(&b, `\r`)
		case '\t': strings.write_string(&b, `\t`)
		case:
			if c < 0x20 || c == 0x7f {
				fmt.sbprintf(&b, `\u%04X`, c)
			} else {
				strings.write_byte(&b, c)
			}
		}
	}
	strings.write_byte(&b, '"')
	return strings.to_string(b)
}

@(private = "file")
subagent_export_write_yaml_list :: proc(b: ^strings.Builder, key: string, items: []string, quote_all := false) {
	strings.write_string(b, key)
	strings.write_string(b, ": [")
	for item, idx in items {
		if idx > 0 do strings.write_string(b, ", ")
		if quote_all {
			strings.write_string(b, subagent_export_yaml_double_quote(item, context.temp_allocator))
		} else {
			subagent_fm_write_scalar(b, item)
		}
	}
	strings.write_byte(b, ']')
}

@(private = "file")
subagent_export_mcp_server_valid :: proc(s: string) -> bool {
	if len(s) == 0 || len(s) > 128 do return false
	for i in 0 ..< len(s) {
		c := s[i]
		ok := (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') ||
			c == '_' || c == '-' || c == '.' || c == '/' || c == ':'
		if !ok do return false
	}
	return true
}

@(private = "file")
subagent_export_clean_mcp_servers :: proc(
	raw: []string,
	allow_wildcard: bool,
	allocator := context.temp_allocator,
) -> (servers: []string, has_wildcard: bool) {
	out := make([dynamic]string, 0, len(raw), allocator)
	for entry in raw {
		s := subagent_export_sanitize_scalar(entry, context.temp_allocator)
		if s == "" do continue
		if s == "*" {
			has_wildcard = true
			if allow_wildcard && !slice.contains(out[:], "*") {
				append(&out, strings.clone("*", allocator))
			}
			continue
		}
		if strings.has_prefix(s, "mcp:") {
			s = strings.trim_space(s[4:])
		}
		if !subagent_export_mcp_server_valid(s) do continue
		if !slice.contains(out[:], s) {
			append(&out, strings.clone(s, allocator))
		}
	}
	return out[:], has_wildcard
}

@(private = "file")
subagent_export_claude_permission_mode_ok :: proc(val: string) -> bool {
	switch val {
	case "default", "acceptEdits", "dontAsk", "bypassPermissions", "plan", "auto":
		return true
	}
	return false
}

@(private = "file")
subagent_export_unquote_extra :: proc(raw: string, allocator := context.temp_allocator) -> string {
	s := strings.trim_space(raw)
	if len(s) >= 2 && ((s[0] == '"' && s[len(s) - 1] == '"') || (s[0] == '\'' && s[len(s) - 1] == '\'')) {
		s = s[1:len(s) - 1]
	} else {
		// Strip inline `#` comment when preceded by whitespace.
		for i in 0 ..< len(s) {
			if s[i] == '#' && (i == 0 || s[i - 1] == ' ' || s[i - 1] == '\t') {
				s = strings.trim_space(s[:i])
				break
			}
		}
	}
	return subagent_export_sanitize_scalar(s, allocator)
}

@(private = "file")
subagent_export_extract_extra_fields :: proc(
	extra_lines: []string,
	allocator := context.temp_allocator,
) -> (isolation: string, permission_mode: string) {
	for line in extra_lines {
		if line == "" || line[0] == ' ' || line[0] == '\t' do continue
		first_line := line
		if nl := strings.index_byte(line, '\n'); nl >= 0 {
			first_line = line[:nl]
		}
		lt := strings.trim_space(first_line)
		if lt == "" || strings.has_prefix(lt, "#") do continue
		colon := strings.index_byte(lt, ':')
		if colon <= 0 do continue
		key := strings.to_lower(strings.trim_space(lt[:colon]), context.temp_allocator)
		val := subagent_export_unquote_extra(lt[colon + 1:], context.temp_allocator)
		if val == "" do continue
		switch key {
		case "isolation":
			low := strings.to_lower(val, context.temp_allocator)
			if subagent_slug_valid(low) {
				isolation = strings.clone(low, allocator)
			}
		case "permissionmode", "permission_mode":
			if subagent_export_claude_permission_mode_ok(val) {
				permission_mode = strings.clone(val, allocator)
			}
		}
	}
	return isolation, permission_mode
}

// ---- shared export collector ----

@(private = "file")
subagent_trim_path :: proc(p: string) -> string {
	if p == "/" do return "/"
	t := strings.trim_right(p, "/")
	return t == "" ? "/" : t
}

@(private = "file")
subagent_first_line :: proc(s: string) -> string {
	t := s
	if nl := strings.index_any(t, "\r\n"); nl >= 0 {
		t = t[:nl]
	}
	return strings.trim_space(t)
}

@(private = "file")
subagent_read_small_gitfile :: proc(path: string, allocator := context.temp_allocator) -> (string, bool) {
	data, _, exists, rerr := subagent_read_file_bounded_nofollow(path, 8192, allocator)
	if rerr != "" || !exists || len(data) == 0 do return "", false
	return data, true
}

@(private = "file")
subagent_verify_worktree_backlink :: proc(dotgit_path, gd_real, cd_real: string) -> bool {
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
	bdata, bok := subagent_read_small_gitfile(back_path, context.temp_allocator)
	if !bok do return false
	back := subagent_first_line(bdata)
	if back == "" do return false
	if !filepath.is_abs(back) {
		back, _ = filepath.join({gd_real, back}, context.temp_allocator)
	}
	back_real := fs_real(back)
	g_real := fs_real(dotgit_path)
	return back_real != "" && g_real != "" && subagent_trim_path(back_real) == subagent_trim_path(g_real)
}

@(private = "file")
subagent_git_repo_info :: proc(
	real_path: string,
	allocator := context.temp_allocator,
) -> (has_git: bool, repo_root: string, common_git_dir: string, is_worktree: bool) {
	if real_path == "" do return false, "", "", false
	cur := subagent_trim_path(real_path)
	for _ in 0 ..< SCOPE_GIT_WALK_MAX {
		g := cur == "/" ? "/.git" : fmt.tprintf("%s/.git", cur)
		st: posix.stat_t
		if posix.lstat(fio_c(strings.clone_to_cstring(g, context.temp_allocator)), &st) == .OK {
			if posix.S_ISDIR(st.st_mode) {
				cd := subagent_trim_path(fs_real(g))
				if cd == "" do cd = g
				return true, strings.clone(cur, allocator), strings.clone(cd, allocator), false
			}
			if posix.S_ISREG(st.st_mode) {
				if data, rok := subagent_read_small_gitfile(g, context.temp_allocator); rok {
					line := subagent_first_line(data)
					if strings.has_prefix(line, "gitdir:") {
						gd := strings.trim_space(line[len("gitdir:"):])
						if gd != "" {
							if !filepath.is_abs(gd) {
								gd, _ = filepath.join({cur, gd}, context.temp_allocator)
							}
							gd_real := subagent_trim_path(fs_real(gd))
							if gd_real != "" {
								if wt_idx := strings.index(gd_real, "/.git/worktrees/"); wt_idx > 0 {
									cd_real := subagent_trim_path(fmt.tprintf("%s/.git", gd_real[:wt_idx]))
									if subagent_verify_worktree_backlink(g, gd_real, cd_real) {
										return true, strings.clone(cur, allocator), strings.clone(cd_real, allocator), true
									}
								}
								return true, strings.clone(cur, allocator), strings.clone(gd_real, allocator), false
							}
						}
					}
				}
			}
			return true, strings.clone(cur, allocator), strings.clone(g, allocator), false
		}
		if cur == "/" do break
		parent := subagent_trim_path(filepath.dir(cur))
		if parent == cur do break
		cur = parent
	}
	return false, "", "", false
}

// Resolves `project_cwd` to the trusted root directory whose `.deckhand/agents/*.md` may be read.
// ONLY trusts:
//   - The exact canonical root of a registered project in `state.projects`
//   - A subdirectory of a registered project (reads ONLY the registered project's root, NEVER a
//     nested `<proj>/vendor/somedep/.deckhand/agents/` or an intervening nested git repo)
//   - A verified linked git worktree sharing a registered project's verified git common dir (reads
//     the worktree root's `.deckhand/agents/` if present, else the registered project root)
@(private = "package")
subagent_export_trusted_project_root :: proc(
	project_cwd: string,
	allocator := context.temp_allocator,
) -> (trusted: bool, proj_root: string) {
	if project_cwd == "" || !filepath.is_abs(project_cwd) || strings.index_byte(project_cwd, 0) >= 0 {
		return false, ""
	}
	clean_cwd, _ := filepath.clean(project_cwd, context.temp_allocator)
	clean_cwd = strings.trim_right(clean_cwd, "/")
	if clean_cwd == "" do return false, ""

	real_cwd := strings.trim_right(fs_real(clean_cwd), "/")
	if real_cwd == "" do real_cwd = clean_cwd

	cwd_has_git, cwd_git_root, cwd_common, cwd_is_wt := subagent_git_repo_info(real_cwd, context.temp_allocator)

	for p in state.projects {
		if p.group != .Projects || p.machine != 0 || p.cwd == "" do continue
		p_clean, _ := filepath.clean(p.cwd, context.temp_allocator)
		p_clean = strings.trim_right(p_clean, "/")
		if p_clean == "" do continue
		p_real := strings.trim_right(fs_real(p_clean), "/")
		if p_real == "" do p_real = p_clean

		// 1. Exact canonical registered project root match.
		if real_cwd == p_real {
			return true, strings.clone(p_real, allocator)
		}

		p_has_git, p_git_root, p_common, p_is_wt := subagent_git_repo_info(p_real, context.temp_allocator)

		// 2. Verified linked git worktree sharing this registered project's verified common git dir.
		if cwd_has_git && p_has_git && cwd_common != "" && cwd_common == p_common && (cwd_is_wt || p_is_wt) {
			if cwd_git_root != "" && path_kind(fmt.tprintf("%s/.deckhand/agents", cwd_git_root)) == .Dir {
				return true, strings.clone(cwd_git_root, allocator)
			}
			return true, strings.clone(p_real, allocator)
		}

		// 3. Subdirectory strictly inside registered project `p`:
		//    - Reject if `real_cwd` is inside a nested/different git repository (e.g. ~/workspace/untrusted-repo
		//      or <proj>/vendor/nested-git).
		//    - Always return `p_real` (NEVER `real_cwd`) so nested vendor/.deckhand/agents/ is never loaded.
		if p_real != "/" && strings.has_prefix(real_cwd, fmt.tprintf("%s/", p_real)) {
			if cwd_has_git {
				if !p_has_git || cwd_common != p_common || cwd_git_root != p_git_root {
					continue
				}
			}
			return true, strings.clone(p_real, allocator)
		}
	}
	return false, ""
}

@(private = "file")
subagent_export_matches_harness :: proc(harnesses: []string, harness: string) -> bool {
	if len(harnesses) == 0 do return true
	for h in harnesses {
		if nh, ok := subagent_harness_valid(h); ok && nh == harness {
			return true
		}
	}
	return false
}

@(private = "file")
subagent_export_matches_projects :: proc(projects: []string, project_cwd: string) -> bool {
	if len(projects) == 0 do return true
	if project_cwd == "" do return false
	actual_canon := scope_canonical_repo_root(project_cwd, context.temp_allocator)
	if actual_canon == "" {
		actual_canon = skills_canonical_cwd(project_cwd, context.temp_allocator)
	}
	if actual_canon == "" do return false

	for p in projects {
		trimmed := strings.trim_space(p)
		if trimmed == "" do continue
		if scope_project_entry_matches(trimmed, actual_canon) {
			return true
		}
		p_canon := skills_canonical_cwd(trimmed, context.temp_allocator)
		if p_canon != "" && (actual_canon == p_canon || (p_canon != "/" && strings.has_prefix(actual_canon, fmt.tprintf("%s/", p_canon)))) {
			return true
		}
	}
	return false
}

@(private = "file")
subagent_export_build_entry :: proc(
	slug: string,
	is_builtin: bool,
	scope_kind: string,
	role_meta: Subagent_Role_Meta,
	fm: Subagent_Frontmatter,
	body: string,
	fallback_desc: string,
	allocator := context.temp_allocator,
) -> Subagent_Export_Entry {
	eff_mode := fm.mode != "" ? fm.mode : (is_builtin && role_meta.read_only ? "read-only" : "writer")

	valid_skills := make([dynamic]string, 0, len(fm.skills), allocator)
	for sk in fm.skills {
		s := strings.trim_space(sk)
		if subagent_slug_valid(s) && !slice.contains(valid_skills[:], s) {
			append(&valid_skills, strings.clone(s, allocator))
		}
	}

	clean_fallbacks := make([dynamic]string, 0, len(fm.fallback_models), allocator)
	for m in fm.fallback_models {
		cm := subagent_export_sanitize_scalar(m, allocator)
		if cm != "" && !slice.contains(clean_fallbacks[:], cm) {
			append(&clean_fallbacks, cm)
		}
	}

	isolation, perm_mode := subagent_export_extract_extra_fields(fm.extra_lines, allocator)

	return Subagent_Export_Entry {
		slug            = strings.clone(slug, allocator),
		is_builtin      = is_builtin,
		scope_kind      = scope_kind,
		role_meta       = role_meta,
		fm              = fm,
		body            = body,
		description     = subagent_export_sanitize_description(fm.description, fallback_desc, allocator),
		mode            = eff_mode,
		read_only       = eff_mode == "read-only",
		model           = subagent_export_sanitize_scalar(fm.model, allocator),
		thinking        = strings.clone(fm.thinking, allocator),
		fallback_models = clean_fallbacks[:],
		tools           = fm.tools,
		exclude_tools   = fm.exclude_tools,
		skills          = valid_skills[:],
		mcp_servers     = fm.mcp_servers,
		has_mcp_servers = fm.has_mcp_servers || len(fm.mcp_servers) > 0,
		isolation       = isolation,
		permission_mode = perm_mode,
	}
}

@(private = "file")
subagent_export_load_custom_dir :: proc(
	parent_dir, agents_dir, scope_kind: string,
	dest: ^map[string]Subagent_Export_Entry,
	allocator := context.temp_allocator,
) {
	if parent_dir == "" || agents_dir == "" do return
	if memory_is_symlink_path(parent_dir) || memory_is_symlink_path(agents_dir) do return
	p_ok, p_dev, p_ino := subagent_verify_dir_nofollow(parent_dir)
	if !p_ok do return
	a_ok, a_dev, a_ino := subagent_verify_dir_nofollow(agents_dir)
	if !a_ok do return

	entries, derr := os.read_all_directory_by_path(fio(agents_dir), context.temp_allocator)
	if derr != nil do return

	names := make([dynamic]string, 0, len(entries), context.temp_allocator)
	for e in entries {
		if e.name == "" || strings.has_prefix(e.name, ".") || !strings.has_suffix(e.name, ".md") do continue
		stem := strings.trim_suffix(e.name, ".md")
		if !subagent_slug_valid(stem) do continue
		if _, is_bi := subagent_role_meta(stem); is_bi do continue // never override built-in roles from custom scan
		append(&names, e.name)
	}
	slice.sort(names[:])

	loaded := 0
	for name in names {
		if loaded >= SUBAGENT_CUSTOM_FILES_MAX_PER_ROOT do break
		stem := strings.trim_suffix(name, ".md")
		full := fmt.tprintf("%s/%s", agents_dir, name)
		if settings_credential_name(full) || settings_credential(full) do continue
		if memory_is_symlink_path(full) do continue

		raw, _, exists, rerr := subagent_read_file_bounded_nofollow(full, SUBAGENT_PROFILE_RAW_READ_CAP, context.temp_allocator)
		if rerr != "" || !exists do continue

		// Re-verify parent directories did not swap mid-read.
		p_ok2, p_dev2, p_ino2 := subagent_verify_dir_nofollow(parent_dir)
		a_ok2, a_dev2, a_ino2 := subagent_verify_dir_nofollow(agents_dir)
		if !p_ok2 || !a_ok2 || p_dev2 != p_dev || p_ino2 != p_ino || a_dev2 != a_dev || a_ino2 != a_ino {
			break
		}

		if !subagent_export_raw_ok(raw) do continue // an error Settings shows: not exported until fixed
		fm, parsed_body, _ := subagent_parse_md(raw, allocator)
		body := subagent_export_sanitize_body(parsed_body, allocator)
		if body == "" do continue

		fallback_desc := fmt.tprintf("Custom subagent: %s", stem)
		entry := subagent_export_build_entry(stem, false, scope_kind, {}, fm, body, fallback_desc, allocator)
		dest[entry.slug] = entry
		loaded += 1
	}
}

// A profile file with an error Settings shows (subagent_lint_raw_frontmatter: bad YAML, an invalid
// mode, thinking or harness) is not exported to the staged harnesses (Claude, Codex, Copilot, agy)
// until it is fixed, so a hand edit never half-applies there; a built-in role keeps its default
// meanwhile. pi reads the file itself (integrations/pi/lib/agents.ts) and ignores what it can't
// read (SUBAGENT_LINT_GATE_TEXT).
subagent_export_raw_ok :: proc(raw: string) -> bool {
	for iss in subagent_lint_raw_frontmatter(raw, context.temp_allocator) do if iss.severity == "error" do return false
	return true
}

// Collects all enabled Deckhand subagents for `(harness, project_cwd)` in deterministic order:
// 1. Built-in roles (worker, reviewer, researcher, simplifier)
// 2. Global custom profiles (<notes_root>/instructions/agents/*.md)
// 3. Trusted project-scoped custom profiles (<project>/.deckhand/agents/*.md; overrides global custom slugs,
//    never overrides built-in roles)
// Filters by `fm.harnesses` (empty = all 5) and `fm.projects` (empty = global).
subagent_collect_for_harness :: proc(
	harness: string,
	project_cwd: string = "",
	allocator := context.temp_allocator,
	tools: ^Catalog_Launch = nil,
) -> [dynamic]Subagent_Export_Entry {
	out := make([dynamic]Subagent_Export_Entry, 0, 8, allocator)
	h, hok := subagent_harness_valid(harness)
	if !hok do return out

	// 1. Built-in roles in canonical order.
	for m in SUBAGENT_ROLES {
		if catalog_omits(tools, fmt.tprintf("subagent:%s", m.role)) do continue
		prof := subagent_load_role_profile(m, context.temp_allocator)
		fm := Subagent_Frontmatter{}
		body := strings.clone(prof.default_text, allocator)

		if prof.exists && subagent_export_raw_ok(prof.text) { // with a problem: the built-in default until it is fixed
			parsed_fm, parsed_body, has_fm := subagent_parse_md(prof.text, allocator)
			if has_fm {
				fm = parsed_fm
			}
			if parsed_body != "" && parsed_body != prof.default_text {
				clean_body := subagent_export_sanitize_body(parsed_body, allocator)
				if clean_body != "" {
					body = clean_body
				}
			}
		}

		if !subagent_export_matches_harness(fm.harnesses, h) do continue
		if !subagent_export_matches_projects(fm.projects, project_cwd) do continue

		append(&out, subagent_export_build_entry(m.role, true, "global", m, fm, body, m.description, allocator))
	}

	// 2. Custom global profiles (<notes_root>/instructions/agents/*.md).
	custom_by_slug := make(map[string]Subagent_Export_Entry, 8, context.temp_allocator)
	notes_root := memory_notes_root_dir(context.temp_allocator)
	if notes_root != "" {
		real_notes := strings.trim_right(fs_real(notes_root), "/")
		if real_notes != "" && path_kind(real_notes) == .Dir {
			idir := fmt.tprintf("%s/instructions", real_notes)
			adir := fmt.tprintf("%s/agents", idir)
			if !path_has_symlink_ancestor(adir, stop_at_home = false) {
				subagent_export_load_custom_dir(idir, adir, "global", &custom_by_slug, allocator)
			}
		}
	}

	// 3. Trusted project-scoped custom profiles (<project>/.deckhand/agents/*.md).
	if project_cwd != "" {
		if trusted, proj_root := subagent_export_trusted_project_root(project_cwd, context.temp_allocator); trusted && proj_root != "" {
			dh_dir := fmt.tprintf("%s/.deckhand", proj_root)
			pag_dir := fmt.tprintf("%s/agents", dh_dir)
			subagent_export_load_custom_dir(dh_dir, pag_dir, "project", &custom_by_slug, allocator)
		}
	}

	// 4. Filter custom entries by harnesses & projects and append in sorted slug order.
	slugs := make([dynamic]string, 0, len(custom_by_slug), context.temp_allocator)
	for slug in custom_by_slug {
		append(&slugs, slug)
	}
	slice.sort(slugs[:])

	for slug in slugs {
		entry := custom_by_slug[slug]
		id := fmt.tprintf("%s:%s", entry.scope_kind == "project" ? "profile:project" : "subagent", slug)
		if catalog_omits(tools, id) do continue
		if !subagent_export_matches_harness(entry.fm.harnesses, h) do continue
		if !subagent_export_matches_projects(entry.fm.projects, project_cwd) do continue
		append(&out, entry)
	}

	if tools != nil do for &entry in out {
		keep := make([dynamic]string, allocator)
		for name in entry.skills do if !catalog_omits(tools, fmt.tprintf("skill:%s", name)) do append(&keep, name)
		entry.skills = keep[:]
	}
	return out
}

// ---- shared content-addressed staging helper ----

@(private = "file")
subagent_export_hash_files :: proc(files: []Subagent_Staged_File, allocator := context.temp_allocator) -> string {
	hctx: sha2.Context_256
	sha2.init_256(&hctx)
	for f in files {
		hdr := fmt.tprintf("file\x00%s\x00%d\x00%d\x00", f.rel, f.exec ? 1 : 0, len(f.data))
		sha2.update(&hctx, transmute([]u8)hdr)
		sha2.update(&hctx, transmute([]u8)f.data)
		sha2.update(&hctx, []u8{0})
	}
	digest: [sha2.DIGEST_SIZE_256]u8
	sha2.final(&hctx, digest[:])
	full_hex := string(hex.encode(digest[:], context.temp_allocator))
	return strings.clone(full_hex[:16], allocator)
}

@(private = "file")
subagent_export_target_files_present :: proc(target_dir: string, files: []Subagent_Staged_File) -> bool {
	if ok_t, _, _ := subagent_verify_dir_nofollow(target_dir); !ok_t do return false
	for f in files {
		full := fmt.tprintf("%s/%s", target_dir, f.rel)
		if !os.is_file(full) || memory_is_symlink_path(full) do return false
	}
	return true
}

@(private = "file")
subagent_export_stage_tree :: proc(
	stage_subdir: string,
	subdirs: []string,
	files: []Subagent_Staged_File,
	allocator := context.temp_allocator,
) -> (target_dir: string, real_stage_root: string, sha16: string, ok: bool) {
	exp_root := skills_harness_export_root(context.temp_allocator)
	if exp_root == "" || len(files) == 0 do return "", "", "", false

	sha16 = subagent_export_hash_files(files, allocator)

	real_exp, eerr := memory_ensure_dir_nofollow(exp_root)
	if eerr != "" do return "", "", "", false
	stage_root := fmt.tprintf("%s/%s", real_exp, stage_subdir)
	sroot, serr := memory_ensure_dir_nofollow(stage_root)
	if serr != "" do return "", "", "", false
	real_stage_root = strings.clone(sroot, allocator)

	target_dir = fmt.aprintf("%s/%s", real_stage_root, sha16, allocator = allocator)
	if subagent_export_target_files_present(target_dir, files) {
		claude_stage_touch_mtime(target_dir)
		return target_dir, real_stage_root, sha16, true
	}

	rnd: [6]u8
	crypto.rand_bytes(rnd[:])
	tmp_dir := fmt.tprintf("%s/.tmp-%d-%s", real_stage_root, int(posix.getpid()), string(hex.encode(rnd[:], context.temp_allocator)))

	dir_ok := claude_stage_mkdir(tmp_dir)
	if dir_ok {
		for sub in subdirs {
			if !claude_stage_mkdir(fmt.tprintf("%s/%s", tmp_dir, sub)) {
				dir_ok = false
				break
			}
		}
	}
	if dir_ok {
		for f in files {
			if !claude_stage_write_file(fmt.tprintf("%s/%s", tmp_dir, f.rel), f.data, f.exec) {
				dir_ok = false
				break
			}
		}
	}
	if !dir_ok {
		skill_remove_tree_nofollow(real_stage_root, tmp_dir)
		return "", "", "", false
	}

	ctmp := strings.clone_to_cstring(tmp_dir, context.temp_allocator)
	ctgt := strings.clone_to_cstring(target_dir, context.temp_allocator)
	if posix.rename(ctmp, ctgt) == 0 {
		return target_dir, real_stage_root, sha16, true
	}
	skill_remove_tree_nofollow(real_stage_root, tmp_dir)
	if subagent_export_target_files_present(target_dir, files) {
		claude_stage_touch_mtime(target_dir)
		return target_dir, real_stage_root, sha16, true
	}
	return "", "", "", false
}

@(private = "file")
subagent_staged_track_and_gc_harness :: proc(
	mu: ^sync.Mutex,
	tabs: ^map[u64]string,
	expected_harness: Harness,
	tab_id: u64,
	cur_hash, real_stage_root: string,
) {
	keep := make(map[string]bool, 8, context.temp_allocator)
	keep[strings.clone(cur_hash, context.temp_allocator)] = true

	sync.lock(mu)
	defer sync.unlock(mu)

	if tab_id != 0 {
		if old, ok := tabs^[tab_id]; ok {
			delete(old)
		}
		if tabs^ == nil {
			tabs^ = make(map[u64]string)
		}
		tabs^[tab_id] = strings.clone(cur_hash)
	}

	stale_ids := make([dynamic]u64, 0, 4, context.temp_allocator)
	for tid, h in tabs^ {
		if tid == tab_id {
			keep[strings.clone(h, context.temp_allocator)] = true
			continue
		}
		_, tab, _ := find_tab(tid)
		alive := false
		if tab != nil && tab.status == .Running {
			if ct, is_cl := tab.kind.(Claude_Tab); is_cl && claude_kind_harness(ct.harness) == expected_harness {
				alive = true
			}
		}
		if alive {
			keep[strings.clone(h, context.temp_allocator)] = true
		} else {
			append(&stale_ids, tid)
		}
	}
	for tid in stale_ids {
		if old, ok := tabs^[tid]; ok {
			delete(old)
			delete_key(tabs, tid)
		}
	}

	claude_staged_gc_locked(real_stage_root, keep)
}

@(private = "file")
subagent_staged_forget_map :: proc(mu: ^sync.Mutex, tabs: ^map[u64]string, tab_id: u64) {
	if tab_id == 0 do return
	sync.lock(mu)
	defer sync.unlock(mu)
	if h, ok := tabs^[tab_id]; ok {
		delete(h)
		delete_key(tabs, tab_id)
	}
	if len(tabs^) == 0 && tabs^ != nil {
		delete(tabs^)
		tabs^ = nil
	}
}

@(private = "package")
agy_staged_forget :: proc(tab_id: u64) {
	subagent_staged_forget_map(&agy_staged_mu, &agy_staged_tabs, tab_id)
}

@(private = "package")
copilot_staged_forget :: proc(tab_id: u64) {
	subagent_staged_forget_map(&copilot_staged_mu, &copilot_staged_tabs, tab_id)
}

@(private = "package")
codex_staged_forget :: proc(tab_id: u64) {
	subagent_staged_forget_map(&codex_staged_mu, &codex_staged_tabs, tab_id)
}

// ---- Claude Code exporter (--plugin-dir + optional --agents JSON) ----

@(private = "file")
subagent_claude_tools_for_entry :: proc(
	entry: Subagent_Export_Entry,
	allocator := context.temp_allocator,
) -> (cl_tools: []string, cl_disallowed: []string) {
	map_fm := entry.fm
	map_fm.mode = entry.mode
	if len(map_fm.tools) == 0 && entry.mode == "read-only" && entry.is_builtin && entry.slug == "researcher" {
		res_tools := [4]string{"read", "search", "web", "execute"}
		map_fm.tools = res_tools[:]
	}
	raw_cl_tools, raw_cl_disallowed := subagent_map_tools_for_harness(map_fm, "claude", context.temp_allocator)

	tools_out := make([dynamic]string, 0, len(raw_cl_tools), allocator)
	for t in raw_cl_tools {
		if subagent_claude_valid_tool_item(t) && !slice.contains(tools_out[:], t) {
			append(&tools_out, strings.clone(t, allocator))
		}
	}
	dis_out := make([dynamic]string, 0, len(raw_cl_disallowed) + 3, allocator)
	for t in raw_cl_disallowed {
		if subagent_claude_valid_tool_item(t) && !slice.contains(dis_out[:], t) {
			append(&dis_out, strings.clone(t, allocator))
		}
	}
	if entry.mode == "read-only" && len(tools_out) == 0 {
		for wt in ([3]string{"Edit", "Write", "NotebookEdit"}) {
			if !slice.contains(dis_out[:], wt) {
				append(&dis_out, strings.clone(wt, allocator))
			}
		}
	}
	return tools_out[:], dis_out[:]
}

@(private = "package")
subagent_render_claude_entry_md :: proc(entry: Subagent_Export_Entry, allocator := context.temp_allocator) -> string {
	eff_model := subagent_claude_model_name(entry.model, context.temp_allocator)
	eff_effort := subagent_claude_effort_from_thinking(entry.thinking)
	cl_tools, cl_disallowed := subagent_claude_tools_for_entry(entry, context.temp_allocator)

	b := strings.builder_make(allocator)
	strings.write_string(&b, "---\n")
	strings.write_string(&b, "name: ")
	subagent_fm_write_scalar(&b, entry.slug)
	strings.write_string(&b, "\ndescription: ")
	subagent_fm_write_scalar(&b, entry.description)
	if eff_model != "" {
		strings.write_string(&b, "\nmodel: ")
		subagent_fm_write_scalar(&b, eff_model)
	}
	if eff_effort != "" {
		strings.write_string(&b, "\neffort: ")
		strings.write_string(&b, eff_effort)
	}
	if len(cl_tools) > 0 {
		strings.write_string(&b, "\ntools: ")
		strings.write_string(&b, strings.join(cl_tools, ", ", context.temp_allocator))
	}
	if len(cl_disallowed) > 0 {
		strings.write_string(&b, "\ndisallowedTools: ")
		strings.write_string(&b, strings.join(cl_disallowed, ", ", context.temp_allocator))
	}
	if len(entry.skills) > 0 {
		strings.write_string(&b, "\nskills: ")
		strings.write_string(&b, strings.join(entry.skills, ", ", context.temp_allocator))
	}
	if entry.isolation != "" {
		strings.write_string(&b, "\nisolation: ")
		subagent_fm_write_scalar(&b, entry.isolation)
	}
	strings.write_string(&b, "\n---\n")
	strings.write_string(&b, entry.body)
	if entry.is_builtin && entry.role_meta.claude_footer != "" {
		strings.write_string(&b, "\n\n")
		strings.write_string(&b, entry.role_meta.claude_footer)
	}
	strings.write_byte(&b, '\n')
	return strings.to_string(b)
}

@(private = "package")
subagent_export_claude_agents :: proc(project_cwd: string = "", allocator := context.temp_allocator, tools: ^Catalog_Launch = nil) -> [dynamic]Subagent_Staged_File {
	entries := subagent_collect_for_harness("claude", project_cwd, context.temp_allocator, tools)
	out := make([dynamic]Subagent_Staged_File, 0, len(entries), allocator)
	for entry in entries {
		rendered := subagent_render_claude_entry_md(entry, allocator)
		append(&out, Subagent_Staged_File {
			rel  = fmt.aprintf("agents/%s.md", entry.slug, allocator = allocator),
			data = rendered,
			exec = false,
		})
	}
	return out
}

@(private = "package")
subagent_export_claude_effective_digest :: proc() -> u64 {
	entries := subagent_collect_for_harness("claude", "", context.temp_allocator)
	hctx: sha2.Context_256
	sha2.init_256(&hctx)
	for entry in entries {
		rendered := subagent_render_claude_entry_md(entry, context.temp_allocator)
		hdr := fmt.tprintf("claude-subprof\x00%s\x00%d\x00", entry.slug, len(rendered))
		sha2.update(&hctx, transmute([]u8)hdr)
		sha2.update(&hctx, transmute([]u8)rendered)
		sha2.update(&hctx, []u8{0})
	}
	digest: [sha2.DIGEST_SIZE_256]u8
	sha2.final(&hctx, digest[:])
	v, _ := endian.get_u64(digest[:8], .Little)
	return v
}

@(private = "file")
subagent_is_claude_builtin_name :: proc(slug: string) -> bool {
	low := strings.to_lower(strings.trim_space(slug), context.temp_allocator)
	switch low {
	case "general-purpose", "explore", "plan", "statusline-setup", "claude-code-guide":
		return true
	}
	return false
}

// Builds the optional Claude Code `--agents` JSON argument ONLY for global user-owned enabled
// agents (`<notes_root>/instructions/agents/*.md`, NEVER project `.deckhand/agents/*.md`) that
// explicitly set fields Claude Code strips from `--plugin-dir` (`mcpServers` with non-empty
// non-wildcard server names, or `permissionMode`), excluding Claude Code built-in agent names
// and enforcing `CLAUDE_AGENTS_JSON_MAX_BYTES`. Returns "" when no agents require `--agents`.
claude_agents_json_arg :: proc(project_cwd: string = "", allocator := context.temp_allocator, tools: ^Catalog_Launch = nil) -> string {
	entries := subagent_collect_for_harness("claude", project_cwd, context.temp_allocator, tools)
	b := strings.builder_make(context.temp_allocator)
	count := 0

	write_json_str_list :: proc(b: ^strings.Builder, items: []string) {
		strings.write_byte(b, '[')
		for it, idx in items {
			if idx > 0 do strings.write_byte(b, ',')
			json_quote(b, it)
		}
		strings.write_byte(b, ']')
	}

	for entry in entries {
		// Security: project `.deckhand/agents/*.md` MUST NEVER be promoted into high-precedence
		// `--agents` JSON (they stay strictly inside `--plugin-dir`).
		if entry.scope_kind != "global" do continue
		// Never shadow/hijack Claude Code's own built-in subagent names via `--agents`.
		if subagent_is_claude_builtin_name(entry.slug) do continue

		explicit_mcps, has_wild := subagent_export_clean_mcp_servers(entry.mcp_servers, allow_wildcard = false, allocator = context.temp_allocator)
		use_mcps := !has_wild && len(explicit_mcps) > 0
		use_perm := entry.permission_mode != ""
		if !use_mcps && !use_perm do continue

		eb := strings.builder_make(context.temp_allocator)
		json_quote(&eb, entry.slug)
		strings.write_string(&eb, `:{"description":`)
		json_quote(&eb, entry.description)

		prompt_body := entry.body
		if entry.is_builtin && entry.role_meta.claude_footer != "" {
			prompt_body = fmt.tprintf("%s\n\n%s", entry.body, entry.role_meta.claude_footer)
		}
		strings.write_string(&eb, `,"prompt":`)
		json_quote(&eb, prompt_body)

		cl_tools, cl_disallowed := subagent_claude_tools_for_entry(entry, context.temp_allocator)
		if len(cl_tools) > 0 {
			strings.write_string(&eb, `,"tools":`)
			write_json_str_list(&eb, cl_tools)
		}
		if len(cl_disallowed) > 0 {
			strings.write_string(&eb, `,"disallowedTools":`)
			write_json_str_list(&eb, cl_disallowed)
		}
		if eff_model := subagent_claude_model_name(entry.model, context.temp_allocator); eff_model != "" {
			strings.write_string(&eb, `,"model":`)
			json_quote(&eb, eff_model)
		}
		if eff_effort := subagent_claude_effort_from_thinking(entry.thinking); eff_effort != "" {
			strings.write_string(&eb, `,"effort":`)
			json_quote(&eb, eff_effort)
		}
		if len(entry.skills) > 0 {
			strings.write_string(&eb, `,"skills":`)
			write_json_str_list(&eb, entry.skills)
		}
		if entry.isolation != "" {
			strings.write_string(&eb, `,"isolation":`)
			json_quote(&eb, entry.isolation)
		}
		if use_mcps {
			strings.write_string(&eb, `,"mcpServers":`)
			write_json_str_list(&eb, explicit_mcps)
		}
		if use_perm {
			strings.write_string(&eb, `,"permissionMode":`)
			json_quote(&eb, entry.permission_mode)
		}
		strings.write_byte(&eb, '}')

		entry_json := strings.to_string(eb)
		// Enforce hard size cap (prefix '{' or ',' + entry_json + closing '}') so argv stays bounded.
		if strings.builder_len(b) + 1 + len(entry_json) + 1 > CLAUDE_AGENTS_JSON_MAX_BYTES {
			continue
		}

		if count == 0 {
			strings.write_byte(&b, '{')
		} else {
			strings.write_byte(&b, ',')
		}
		count += 1
		strings.write_string(&b, entry_json)
	}

	if count == 0 do return ""
	strings.write_byte(&b, '}')
	return strings.clone(strings.to_string(b), allocator)
}

// ---- Standalone Antigravity (agy) exporter ----

@(private = "file")
subagent_agy_has_token :: proc(s, tok: string) -> bool {
	if len(tok) == 0 || len(s) < len(tok) do return false
	is_delim :: proc(c: u8) -> bool {
		return c == '-' || c == '_' || c == '/' || c == '.' || c == ' ' || c == ':'
	}
	pos := 0
	for pos <= len(s) - len(tok) {
		idx := strings.index(s[pos:], tok)
		if idx < 0 do return false
		start := pos + idx
		end := start + len(tok)
		left_ok := start == 0 || is_delim(s[start - 1])
		right_ok := end == len(s) || is_delim(s[end])
		if left_ok && right_ok do return true
		pos = start + 1
	}
	return false
}

// Maps any model identifier to one of agy 1.5.25's valid subagent tiers:
// "inherit" | "flash_lite" | "flash" | "pro".
subagent_agy_model_tier :: proc(raw_model: string) -> string {
	s := strings.to_lower(strings.trim_space(raw_model), context.temp_allocator)
	if s == "" || s == "inherit" || s == "default" do return "inherit"
	if s == "flash_lite" || s == "flash-lite" do return "flash_lite"
	if s == "flash" do return "flash"
	if s == "pro" do return "pro"

	// Check lighter tiers before "flash" so "gemini-2.5-flash-lite" maps to "flash_lite",
	// and use token boundaries so "gemini" never matches "mini" and "profile" never matches "pro".
	if subagent_agy_has_token(s, "flash-lite") || subagent_agy_has_token(s, "flash_lite") ||
	   subagent_agy_has_token(s, "haiku") || subagent_agy_has_token(s, "mini") || subagent_agy_has_token(s, "nano") {
		return "flash_lite"
	}
	if subagent_agy_has_token(s, "sonnet") || subagent_agy_has_token(s, "flash") {
		return "flash"
	}
	if subagent_agy_has_token(s, "opus") || subagent_agy_has_token(s, "pro") || subagent_agy_has_token(s, "neon") ||
	   subagent_agy_has_token(s, "codex") || subagent_agy_has_token(s, "gpt-5") ||
	   subagent_agy_has_token(s, "o3") || subagent_agy_has_token(s, "o4") {
		return "pro"
	}
	return "inherit"
}

@(private = "file")
subagent_agy_tools_for_entry :: proc(
	entry: Subagent_Export_Entry,
	allocator := context.temp_allocator,
) -> (tools: []string, emit_tools: bool) {
	map_fm := entry.fm
	map_fm.mode = entry.mode
	if len(map_fm.tools) == 0 && entry.mode == "read-only" && entry.is_builtin && entry.slug == "researcher" {
		res_tools := [4]string{"read", "search", "web", "execute"}
		map_fm.tools = res_tools[:]
	}

	raw_tools, raw_disallowed := subagent_map_tools_for_harness(map_fm, "agy", context.temp_allocator)

	// Strict allowlist pass: ONLY verified agy 1.5.25 built-in tool names may ever be emitted.
	clean_tools := make([dynamic]string, 0, len(raw_tools), allocator)
	for t in raw_tools {
		if subagent_agy_tool_allowed(t) && !slice.contains(clean_tools[:], t) {
			append(&clean_tools, strings.clone(t, allocator))
		}
	}

	clean_dis := make([dynamic]string, 0, len(raw_disallowed), context.temp_allocator)
	for t in raw_disallowed {
		if subagent_agy_tool_allowed(t) && !slice.contains(clean_dis[:], t) {
			append(&clean_dis, t)
		}
	}

	if len(entry.fm.tools) > 0 {
		return clean_tools[:], true
	}
	if entry.mode == "read-only" {
		// Always emit explicit tools list for read-only (even if empty []) so agy never grants unrestricted write tools.
		return clean_tools[:], true
	}
	if len(clean_dis) > 0 {
		// Writer with excludeTools: materialize default writer allowlist minus excluded tools.
		writer_defaults := [5]string{"read_file", "edit_file", "write_file", "run_command", "search_web"}
		for dt in writer_defaults {
			if !slice.contains(clean_dis[:], dt) && !slice.contains(clean_tools[:], dt) {
				append(&clean_tools, strings.clone(dt, allocator))
			}
		}
		return clean_tools[:], true
	}
	return nil, false
}

@(private = "package")
subagent_render_agy_agent_md :: proc(entry: Subagent_Export_Entry, allocator := context.temp_allocator) -> string {
	tier := subagent_agy_model_tier(entry.model)
	agy_tools, emit_tools := subagent_agy_tools_for_entry(entry, context.temp_allocator)

	b := strings.builder_make(allocator)
	strings.write_string(&b, "---\n")
	strings.write_string(&b, "name: ")
	subagent_fm_write_scalar(&b, entry.slug)
	strings.write_string(&b, "\ndescription: ")
	subagent_fm_write_scalar(&b, entry.description)
	strings.write_string(&b, "\nsubagent: true")
	strings.write_string(&b, "\nmainAgent: false")
	strings.write_string(&b, "\nmodel: ")
	strings.write_string(&b, tier)
	if emit_tools {
		strings.write_byte(&b, '\n')
		subagent_export_write_yaml_list(&b, "tools", agy_tools)
	}
	if len(entry.skills) > 0 {
		strings.write_byte(&b, '\n')
		subagent_export_write_yaml_list(&b, "skills", entry.skills)
	}
	if entry.has_mcp_servers {
		clean_mcps, _ := subagent_export_clean_mcp_servers(entry.mcp_servers, allow_wildcard = true, allocator = context.temp_allocator)
		strings.write_byte(&b, '\n')
		subagent_export_write_yaml_list(&b, "mcpServers", clean_mcps)
	}
	strings.write_string(&b, "\n---\n")
	strings.write_string(&b, entry.body)
	strings.write_byte(&b, '\n')
	return strings.to_string(b)
}

// Stages an immutable content-addressed Antigravity plugin directory
// `<export_root>/agy-subagents/<sha16>/` containing `plugin.json` and `agents/<slug>.md`
// for global unscoped Antigravity subagents only (never `.deckhand/agents/` or `projects:`-restricted
// agents, preventing cross-project leakage across profiles shared by multiple tabs).
// Zero writes to ~/.gemini/. Returns `<export_root>/agy-subagents/<sha16>` ("" on failure).
subagent_stage_agy_plugin :: proc(tab_id: u64 = 0, allocator := context.temp_allocator, tools: ^Catalog_Launch = nil) -> string {
	entries := subagent_collect_for_harness("agy", "", context.temp_allocator, tools)
	if len(entries) == 0 do return ""

	files := make([dynamic]Subagent_Staged_File, 0, len(entries) + 1, context.temp_allocator)
	append(&files, Subagent_Staged_File{rel = "plugin.json", data = AGY_SUBAGENTS_PLUGIN_JSON})
	for entry in entries {
		append(&files, Subagent_Staged_File {
			rel  = fmt.tprintf("agents/%s.md", entry.slug),
			data = subagent_render_agy_agent_md(entry, context.temp_allocator),
		})
	}

	target_dir, real_stage_root, sha16, ok := subagent_export_stage_tree("agy-subagents", {"agents"}, files[:], allocator)
	if !ok do return ""
	subagent_staged_track_and_gc_harness(&agy_staged_mu, &agy_staged_tabs, .Agy, tab_id, sha16, real_stage_root)
	return target_dir
}

// ---- GitHub Copilot CLI exporter ----

@(private = "file")
subagent_copilot_model_name :: proc(raw_model: string, allocator := context.temp_allocator) -> string {
	s := subagent_export_sanitize_scalar(raw_model, context.temp_allocator)
	if s == "" || strings.equal_fold(s, "inherit") do return ""
	if slash := strings.index_byte(s, '/'); slash >= 0 {
		s = strings.trim_space(s[slash + 1:])
	}
	if s == "" || strings.equal_fold(s, "inherit") do return ""
	return strings.clone(s, allocator)
}

@(private = "file")
subagent_copilot_reasoning_effort :: proc(thinking: string) -> string {
	switch strings.to_lower(strings.trim_space(thinking), context.temp_allocator) {
	case "minimal", "low":
		return "low"
	case "medium":
		return "medium"
	case "high":
		return "high"
	case "xhigh", "max":
		return "xhigh"
	}
	return ""
}

@(private = "file")
subagent_copilot_tool_alias :: proc(raw: string, allocator := context.temp_allocator) -> string {
	s := subagent_export_sanitize_scalar(raw, context.temp_allocator)
	if s == "" do return ""
	if s == "*" do return "*"
	low := strings.to_lower(s, context.temp_allocator)
	switch low {
	case "read", "ls", "view", "read_file":
		return "read"
	case "search", "grep", "glob", "find":
		return "search"
	case "edit", "write", "edit_file", "write_file", "notebookedit":
		return "edit"
	case "execute", "bash", "shell", "run_command":
		return "execute"
	case "web", "web_search", "web_fetch", "websearch", "webfetch", "search_web", "fetch_content", "source_check", "get_search_content":
		return "web"
	}
	if !subagent_claude_valid_tool_item(s) do return ""
	return strings.clone(s, allocator)
}

@(private = "file")
subagent_copilot_mcp_server_name_ok :: proc(s: string) -> bool {
	if len(s) == 0 || len(s) > 128 do return false
	for i in 0 ..< len(s) {
		c := s[i]
		ok := (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') ||
			c == '_' || c == '-' || c == '.'
		if !ok do return false
	}
	return true
}

@(private = "file")
subagent_copilot_append_mcp_tools :: proc(out: ^[dynamic]string, entry: Subagent_Export_Entry, allocator := context.temp_allocator) {
	if !entry.has_mcp_servers do return
	clean_mcps, has_wild := subagent_export_clean_mcp_servers(entry.mcp_servers, allow_wildcard = false, allocator = context.temp_allocator)
	if has_wild do return
	for srv in clean_mcps {
		if !subagent_copilot_mcp_server_name_ok(srv) do continue
		pat := fmt.aprintf("%s/*", srv, allocator = allocator)
		if !slice.contains(out[:], pat) {
			append(out, pat)
		}
	}
}

@(private = "file")
subagent_copilot_tools_for_entry :: proc(entry: Subagent_Export_Entry, allocator := context.temp_allocator) -> []string {
	excluded := make([dynamic]string, 0, len(entry.exclude_tools), context.temp_allocator)
	for ex in entry.exclude_tools {
		alias := subagent_copilot_tool_alias(ex, context.temp_allocator)
		if alias != "" && !slice.contains(excluded[:], alias) {
			append(&excluded, alias)
		}
	}

	_, has_mcp_wild := subagent_export_clean_mcp_servers(entry.mcp_servers, allow_wildcard = false, allocator = context.temp_allocator)
	restricts_mcps := entry.has_mcp_servers && !has_mcp_wild
	COPILOT_WRITER_DEFAULTS :: [7]string{"read", "search", "edit", "execute", "web", "agent", "todo"}

	out := make([dynamic]string, 0, 10, allocator)
	if len(entry.fm.tools) > 0 {
		for tok in entry.fm.tools {
			alias := subagent_copilot_tool_alias(tok, allocator)
			if alias == "" || slice.contains(excluded[:], alias) do continue
			if entry.mode == "read-only" && (alias == "*" || alias == "edit") do continue
			if alias == "*" && (restricts_mcps || len(excluded) > 0) {
				for d in COPILOT_WRITER_DEFAULTS {
					if !slice.contains(excluded[:], d) && !slice.contains(out[:], d) {
						append(&out, d)
					}
				}
				continue
			}
			if !slice.contains(out[:], alias) {
				append(&out, alias)
			}
		}
		subagent_copilot_append_mcp_tools(&out, entry, allocator)
		return out[:]
	}

	if entry.mode == "read-only" {
		defaults := entry.is_builtin && entry.slug == "researcher" ? []string{"read", "search", "web", "execute"} : []string{"read", "search", "execute"}
		for d in defaults {
			if !slice.contains(excluded[:], d) {
				append(&out, d)
			}
		}
		subagent_copilot_append_mcp_tools(&out, entry, allocator)
		return out[:]
	}

	// For unrestricted writers, keep `["*"]` unless either `excludeTools` or an explicit non-wildcard
	// `mcpServers` allowlist restricts which built-in / MCP tools should be exposed.
	if len(excluded) == 0 && !restricts_mcps {
		append(&out, "*")
		return out[:]
	}
	for d in COPILOT_WRITER_DEFAULTS {
		if !slice.contains(excluded[:], d) {
			append(&out, d)
		}
	}
	subagent_copilot_append_mcp_tools(&out, entry, allocator)
	return out[:]
}

@(private = "package")
subagent_render_copilot_agent_md :: proc(entry: Subagent_Export_Entry, allocator := context.temp_allocator) -> string {
	cop_tools := subagent_copilot_tools_for_entry(entry, context.temp_allocator)
	primary_model := subagent_copilot_model_name(entry.model, context.temp_allocator)
	fallbacks := make([dynamic]string, 0, len(entry.fallback_models) + 1, context.temp_allocator)
	if primary_model != "" {
		append(&fallbacks, primary_model)
	}
	has_fallback := false
	for fb in entry.fallback_models {
		m := subagent_copilot_model_name(fb, context.temp_allocator)
		if m == "" do continue
		has_fallback = true
		if !slice.contains(fallbacks[:], m) {
			append(&fallbacks, m)
		}
	}
	effort := subagent_copilot_reasoning_effort(entry.thinking)
	capped_body, _ := subagent_export_truncate_chars_line_boundary(entry.body, COPILOT_AGENT_BODY_MAX_CHARS, context.temp_allocator)

	b := strings.builder_make(allocator)
	strings.write_string(&b, "---\n")
	strings.write_string(&b, "name: ")
	subagent_fm_write_scalar(&b, entry.slug)
	strings.write_string(&b, "\ndescription: ")
	strings.write_string(&b, subagent_export_yaml_double_quote(entry.description, context.temp_allocator))
	strings.write_byte(&b, '\n')
	subagent_export_write_yaml_list(&b, "tools", cop_tools, quote_all = true)
	if has_fallback && len(fallbacks) > 0 {
		strings.write_byte(&b, '\n')
		subagent_export_write_yaml_list(&b, "models", fallbacks[:])
	} else if primary_model != "" {
		strings.write_string(&b, "\nmodel: ")
		subagent_fm_write_scalar(&b, primary_model)
	}
	if effort != "" {
		strings.write_string(&b, "\nreasoningEffort: ")
		strings.write_string(&b, effort)
	}
	strings.write_string(&b, "\n---\n")
	strings.write_string(&b, capped_body)
	strings.write_byte(&b, '\n')
	return strings.to_string(b)
}

// Stages an immutable content-addressed Copilot CLI plugin directory
// `<export_root>/copilot-deckhand/<sha16>/` containing `plugin.json` and `agents/<slug>.agent.md`
// for all enabled Copilot subagents. Returns "" when no agents apply or export root is unavailable.
copilot_staged_agents_plugin_dir :: proc(
	tab_id: u64 = 0,
	project_cwd: string = "",
	allocator := context.temp_allocator,
	tools: ^Catalog_Launch = nil,
) -> string {
	entries := subagent_collect_for_harness("copilot", project_cwd, context.temp_allocator, tools)
	if len(entries) == 0 do return ""

	files := make([dynamic]Subagent_Staged_File, 0, len(entries) + 1, context.temp_allocator)
	append(&files, Subagent_Staged_File{rel = "plugin.json", data = COPILOT_SUBAGENTS_PLUGIN_JSON})
	for entry in entries {
		append(&files, Subagent_Staged_File {
			rel  = fmt.tprintf("agents/%s.agent.md", entry.slug),
			data = subagent_render_copilot_agent_md(entry, context.temp_allocator),
		})
	}

	target_dir, real_stage_root, sha16, ok := subagent_export_stage_tree("copilot-deckhand", {"agents"}, files[:], allocator)
	if !ok do return ""
	subagent_staged_track_and_gc_harness(&copilot_staged_mu, &copilot_staged_tabs, .Copilot, tab_id, sha16, real_stage_root)
	return target_dir
}

// ---- OpenAI Codex CLI exporter ----

// Returns an OpenAI/Codex model id suitable for Codex TOML `model = "..."`, or "" for non-OpenAI models.
subagent_codex_model_name :: proc(raw_model: string, allocator := context.temp_allocator) -> string {
	s := subagent_export_sanitize_scalar(raw_model, context.temp_allocator)
	if s == "" || strings.equal_fold(s, "inherit") do return ""

	if slash := strings.index_byte(s, '/'); slash >= 0 {
		prov := strings.to_lower(strings.trim_space(s[:slash]), context.temp_allocator)
		rest := strings.trim_space(s[slash + 1:])
		if rest == "" do return ""
		if prov == "openai" || prov == "openai-codex" || prov == "codex" {
			return strings.clone(rest, allocator)
		}
		return ""
	}

	low := strings.to_lower(s, context.temp_allocator)
	if strings.has_prefix(low, "gpt-") || strings.has_prefix(low, "codex") ||
	   strings.contains(low, "codex") ||
	   strings.has_prefix(low, "o1") || strings.has_prefix(low, "o3") || strings.has_prefix(low, "o4") {
		return strings.clone(s, allocator)
	}
	return ""
}

subagent_codex_reasoning_effort :: proc(thinking: string) -> string {
	switch strings.to_lower(strings.trim_space(thinking), context.temp_allocator) {
	case "minimal", "low":
		return "low"
	case "medium":
		return "medium"
	case "high":
		return "high"
	case "xhigh":
		return "xhigh"
	case "max":
		return "max"
	case "ultra":
		return "ultra"
	}
	return ""
}

@(private = "file")
subagent_codex_is_shell_token :: proc(raw: string) -> bool {
	t := strings.to_lower(strings.trim_space(raw), context.temp_allocator)
	return t == "execute" || t == "bash" || t == "shell" || t == "run_command"
}

@(private = "file")
subagent_codex_should_disable_shell :: proc(entry: Subagent_Export_Entry) -> bool {
	for ex in entry.exclude_tools {
		if subagent_codex_is_shell_token(ex) do return true
	}
	if len(entry.fm.tools) > 0 {
		grants_shell := false
		for tok in entry.fm.tools {
			t := strings.trim_space(tok)
			if t == "*" || subagent_codex_is_shell_token(t) {
				grants_shell = true
				break
			}
		}
		if !grants_shell do return true
	}
	return false
}

// Renders strict `#[serde(deny_unknown_fields)]` Codex agent TOML.
// Emits ONLY: name, description, optional model, optional model_reasoning_effort,
// developer_instructions, and optional [features]\nshell_tool = false (at the end).
// NEVER emits sandbox_mode, approval_policy, or mcp_servers.
@(private = "package")
subagent_render_codex_agent_toml :: proc(entry: Subagent_Export_Entry, allocator := context.temp_allocator) -> string {
	b := strings.builder_make(allocator)

	name_q, _ := codex_toml_string(fmt.tprintf("deckhand_%s", entry.slug))
	desc_q, ok_desc := codex_toml_string(subagent_export_sanitize_utf8(entry.description, context.temp_allocator))
	if !ok_desc do desc_q = `""`

	strings.write_string(&b, "name = ")
	strings.write_string(&b, name_q)
	strings.write_string(&b, "\ndescription = ")
	strings.write_string(&b, desc_q)

	if cdx_model := subagent_codex_model_name(entry.model, context.temp_allocator); cdx_model != "" {
		if mq, ok_m := codex_toml_string(cdx_model); ok_m {
			strings.write_string(&b, "\nmodel = ")
			strings.write_string(&b, mq)
		}
	}
	if effort := subagent_codex_reasoning_effort(entry.thinking); effort != "" {
		strings.write_string(&b, "\nmodel_reasoning_effort = \"")
		strings.write_string(&b, effort)
		strings.write_byte(&b, '"')
	}

	instr := entry.read_only ? fmt.tprintf("%s%s", CODEX_READONLY_HEADER, entry.body) : entry.body
	instr_q, ok_instr := codex_toml_string(subagent_export_sanitize_utf8(instr, context.temp_allocator))
	if !ok_instr do instr_q = `""`
	strings.write_string(&b, "\ndeveloper_instructions = ")
	strings.write_string(&b, instr_q)
	strings.write_byte(&b, '\n')

	if subagent_codex_should_disable_shell(entry) {
		strings.write_string(&b, "\n[features]\nshell_tool = false\n")
	}

	return strings.to_string(b)
}

// Whether user Codex flags explicitly disable agents (`-c agents.enabled=false` or `--config ...`).
codex_user_disabled_agents :: proc(user_args: []string) -> bool {
	check_kv :: proc(kv: string) -> bool {
		key, eq, val := strings.partition(kv, "=")
		if eq == "" do return false
		parts := strings.split(strings.trim_space(key), ".", context.temp_allocator)
		for &part in parts do part = strings.trim(strings.trim_space(part), `"'`)
		v := strings.to_lower(strings.trim_space(val), context.temp_allocator)
		if len(parts) == 2 && parts[0] == "agents" && parts[1] == "enabled" {
			return v == "false" || v == `"false"` || v == `'false'`
		}
		if len(parts) == 1 && parts[0] == "agents" && strings.has_prefix(v, "{") && strings.has_suffix(v, "}") {
			inner := strings.trim_space(v[1:len(v) - 1])
			for item in strings.split(inner, ",", context.temp_allocator) {
				ik, ieq, iv := strings.partition(item, "=")
				if ieq == "" do continue
				ik = strings.trim(strings.trim_space(ik), `"'`)
				iv = strings.trim_space(iv)
				if ik == "enabled" && (iv == "false" || iv == `"false"` || iv == `'false'`) {
					return true
				}
			}
		}
		return false
	}

	for i := 0; i < len(user_args); i += 1 {
		a := user_args[i]
		if a == "-c" || a == "--config" {
			if i + 1 < len(user_args) {
				i += 1
				if check_kv(user_args[i]) do return true
			}
			continue
		}
		if strings.has_prefix(a, "--config=") {
			if check_kv(a[len("--config="):]) do return true
			continue
		}
		if strings.has_prefix(a, "-c") && len(a) > 2 {
			kv := strings.trim_prefix(a[2:], "=")
			if check_kv(kv) do return true
		}
	}
	return false
}

// Whether Codex agent `-c` overrides may be passed for this Codex version and user flags.
codex_agents_allowed :: proc(version: string, user_args: []string) -> bool {
	if version != "" && claude_version_below(version, CODEX_MIN_VERSION) do return false
	if codex_user_disabled_agents(user_args) do return false
	return true
}

// Stages immutable content-addressed `<export_root>/codex-deckhand/<sha16>/deckhand-<slug>.toml`
// files for all enabled Codex subagents and returns `-c` argv override pairs plus the staged dir.
codex_staged_agent_overrides :: proc(
	tab_id: u64 = 0,
	project_cwd: string = "",
	allocator := context.temp_allocator,
	tools: ^Catalog_Launch = nil,
) -> (overrides: []string, staged_dir: string) {
	entries := subagent_collect_for_harness("codex", project_cwd, context.temp_allocator, tools)
	if len(entries) == 0 do return nil, ""

	files := make([dynamic]Subagent_Staged_File, 0, len(entries), context.temp_allocator)
	for entry in entries {
		append(&files, Subagent_Staged_File {
			rel  = fmt.tprintf("deckhand-%s.toml", entry.slug),
			data = subagent_render_codex_agent_toml(entry, context.temp_allocator),
		})
	}

	target_dir, real_stage_root, sha16, ok := subagent_export_stage_tree("codex-deckhand", nil, files[:], allocator)
	if !ok do return nil, ""
	subagent_staged_track_and_gc_harness(&codex_staged_mu, &codex_staged_tabs, .Codex, tab_id, sha16, real_stage_root)

	out := make([dynamic]string, 0, len(entries) * 2, allocator)
	for entry in entries {
		abs_toml := fmt.tprintf("%s/deckhand-%s.toml", target_dir, entry.slug)
		qpath, qok := codex_toml_string(abs_toml)
		if !qok do continue
		append(&out, "-c", fmt.aprintf("agents.deckhand_%s.config_file=%s", entry.slug, qpath, allocator = allocator))
	}
	return out[:], target_dir
}

// Renders a single subagent profile as it would be exported for `harness` ("pi", "claude",
// "codex", "agy", "copilot") for live preview in Settings -> Subagents, mirroring
// `subagent_collect_for_harness` / `subagent_export_load_custom_dir` filtering & fallback semantics.
subagent_preview_harness_export :: proc(
	harness, slug, raw_md: string,
	is_builtin: bool,
	scope_kind := "global",
	allocator := context.temp_allocator,
) -> string {
	h := strings.to_lower(strings.trim_space(harness), context.temp_allocator)
	if h == "" do h = "pi"
	if h != "pi" { // the export gate (subagent_export_raw_ok); pi reads the file itself
		for iss in subagent_lint_raw_frontmatter(raw_md, context.temp_allocator) do if iss.severity == "error" {
			return fmt.aprintf("# Not exported: %s%s", iss.message, is_builtin ? "\n# (the built-in role's default is exported until it's fixed)" : "", allocator = allocator)
		}
	}
	fm, parsed_body, has_fm := subagent_parse_md(raw_md, context.temp_allocator)
	if has_fm && !subagent_export_matches_harness(fm.harnesses, h) {
		return fmt.aprintf("# Not exported for %s (excluded by harnesses filter)", h, allocator = allocator)
	}
	if h == "pi" {
		return strings.clone(raw_md, allocator)
	}
	role_meta: Subagent_Role_Meta
	fallback_desc := fmt.tprintf("Custom subagent: %s", slug)
	body := subagent_export_sanitize_body(parsed_body, context.temp_allocator)
	if is_builtin {
		if m, ok := subagent_role_meta(slug); ok {
			role_meta = m
			fallback_desc = m.description
			if body == "" {
				prof := subagent_load_role_profile(m, context.temp_allocator)
				body = prof.default_text
			}
		}
	} else if body == "" {
		return fmt.aprintf("# Not exported for %s (empty prompt body — skipped by export)", h, allocator = allocator)
	}
	entry := subagent_export_build_entry(slug, is_builtin, scope_kind, role_meta, fm, body, fallback_desc, context.temp_allocator)
	switch h {
	case "claude":  return subagent_render_claude_entry_md(entry, allocator)
	case "codex":   return subagent_render_codex_agent_toml(entry, allocator)
	case "agy":     return subagent_render_agy_agent_md(entry, allocator)
	case "copilot": return subagent_render_copilot_agent_md(entry, allocator)
	}
	return strings.clone(raw_md, allocator)
}
