package core

// 1-File Subagent Profiles Core, Read-Only Custom Subagent Discovery, and
// Content-Addressed Immutable Claude Code Plugin Staging.
//
// Canonical storage layout:
//   - <notes_root>/instructions/agents/{worker,reviewer,researcher,simplifier}.md
//     (lives under <notes_root>/instructions/, protected from agent/panel/web/hub direct writes
//     by review_is_protected_prompt_path in review_loop.odin)
//   - <export_root>/claude-deckhand/<sha256-16>/
//     (immutable content-addressed Claude Code plugin directory staged at claude_start)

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
import "core:time"

// ---- commands ----

Subagent_Profiles_Get :: struct {}

Subagent_Profile_Set :: struct {
	role:            string          `cmd:"red=bytes"`,               // built-in role or existing custom slug [a-z0-9][a-z0-9_-]{0,63}
	text:            Maybe(string)   `cmd:"omit,red=bytes"`,          // full markdown (frontmatter + body) when editing/seeding
	reset:           bool            `cmd:"omit"`,                    // true = unlink <role>.md to revert to built-in default (or delete custom)
	expected_hash:   string          `cmd:"omit,red=bytes"`,          // optional CAS SHA-256 hex of current raw file
	description:     Maybe(string)   `cmd:"omit,red=bytes"`,          // optional frontmatter patch: description
	mode:            Maybe(string)   `cmd:"omit,red=bytes"`,          // optional frontmatter patch: "writer" | "read-only" | ""
	model:           Maybe(string)   `cmd:"omit,red=bytes"`,          // optional frontmatter patch: model id | "inherit" | ""
	thinking:        Maybe(string)   `cmd:"omit,red=bytes"`,          // optional frontmatter patch: thinking level | ""
	fallback_models: Maybe([]string) `cmd:"omit,red=items:models"`,   // optional frontmatter patch: ordered fallback models
	cross_provider:  Maybe(bool)     `cmd:"omit"`,                    // optional frontmatter patch: cross-provider preference
	tools:           Maybe([]string) `cmd:"omit,red=items:tools"`,    // optional frontmatter patch: allowed tools / portable tokens
	exclude_tools:   Maybe([]string) `cmd:"omit,red=items:tools"`,    // optional frontmatter patch: excluded tools
	skills:          Maybe([]string) `cmd:"omit,red=items:skills"`,   // optional frontmatter patch: skill slugs
	mcp_servers:     Maybe([]string) `cmd:"omit,red=items:servers"`,  // optional frontmatter patch: MCP server allowlist
	harnesses:       Maybe([]string) `cmd:"omit,red=items:harnesses"`,// optional frontmatter patch: harness allowlist
	projects:        Maybe([]string) `cmd:"omit,red=items:projects"`, // optional frontmatter patch: canonical project paths
	async:           Maybe(bool)     `cmd:"omit"`,                    // optional frontmatter patch: default async flag
	timeout_ms:      Maybe(u64)      `cmd:"omit"`,                    // optional frontmatter patch: timeout in ms (0 = default)
}

// ---- constants & single-source bundled defaults ----

SUBAGENT_PROFILE_MAX_BYTES :: 64 * 1024
SUBAGENT_PROFILE_RAW_READ_CAP :: 128 * 1024
SUBAGENT_CUSTOM_FILES_MAX_PER_ROOT :: 64
SUBAGENT_CUSTOM_FILES_MAX_TOTAL :: 128
SUBAGENT_CUSTOM_READ_CAP :: 64 * 1024

SUBAGENT_DEFAULT_WORKER     :: #load("../../integrations/pi/lib/agent-defaults/worker.md", string)
SUBAGENT_DEFAULT_REVIEWER   :: #load("../../integrations/pi/lib/agent-defaults/reviewer.md", string)
SUBAGENT_DEFAULT_RESEARCHER :: #load("../../integrations/pi/lib/agent-defaults/researcher.md", string)
SUBAGENT_DEFAULT_SIMPLIFIER :: #load("../../integrations/pi/lib/agent-defaults/simplifier.md", string)

Subagent_Role_Meta :: struct {
	role:                   string,
	title:                  string,
	description:            string,
	read_only:              bool,
	default_thinking:       string,
	default_cross_provider: bool,
	default_async:          bool,
	default_skills:         []string,
	claude_tools:           string, // empty = unrestricted writer tools in Claude Code
	default_raw:            string,
	claude_footer:          string,
}

@(private = "file")
SUBAGENT_WORKER_DEFAULT_SKILLS := [1]string{"worktree-discipline"}

SUBAGENT_ROLES := [4]Subagent_Role_Meta {
	{
		role                   = "worker",
		title                  = "Worker",
		description            = "Delegated implementation or multi-source investigation worker. Follows a complete brief in an isolated git worktree, commits locally, runs checks, and reports evidence.",
		read_only              = false,
		default_thinking       = "medium",
		default_cross_provider = false,
		default_async          = false,
		default_skills         = SUBAGENT_WORKER_DEFAULT_SKILLS[:],
		claude_tools           = "",
		default_raw            = SUBAGENT_DEFAULT_WORKER,
		claude_footer          = "Finish with:\n- **Result:** `done | partial | blocked` — one sentence.\n- **What changed:** files and why.\n- **Evidence:** branch, exact commit SHAs, pushed yes/no, and every check command with pass/fail and counts.\n- **Blockers / open risks:** anything unverified or uncertain (or `none`).",
	},
	{
		role                   = "reviewer",
		title                  = "Reviewer",
		description            = "Fresh-context, read-only adversarial code and design reviewer. Tries to break a change at an exact commit and reports only evidenced findings with a verdict.",
		read_only              = true,
		default_thinking       = "high",
		default_cross_provider = true,
		default_async          = false,
		default_skills         = nil,
		claude_tools           = "Read, Grep, Glob, Bash",
		default_raw            = SUBAGENT_DEFAULT_REVIEWER,
		claude_footer          = "Output:\n1. **Findings** (most severe first): `file:line`, one-sentence defect, concrete failure scenario, severity (`P0 | P1 | P2`), and confidence (`high | medium | low`).\n2. **Verdict:** `Reviewed SHA: <sha>` and `VERDICT: approve | approve-with-fixes | block`.",
	},
	{
		role                   = "researcher",
		title                  = "Researcher",
		description            = "Read-only external research specialist for web, official documentation, RFCs/specs, papers, conference talks, and benchmarks with cited primary sources and tradeoffs.",
		read_only              = true,
		default_thinking       = "high",
		default_cross_provider = false,
		default_async          = true,
		default_skills         = nil,
		claude_tools           = "Read, Grep, Glob, WebSearch, WebFetch, Bash",
		default_raw            = SUBAGENT_DEFAULT_RESEARCHER,
		claude_footer          = "Output:\n1. **Bottom line:** direct answer and recommended path in 2–4 sentences tied to our constraints.\n2. **Findings & tradeoffs:** options, mechanisms, limits, failure modes, and costs.\n3. **Sources:** title/author, date/version, exact URL, and what claim each supports.\n4. **Gaps / unverified:** anything needing a local spike or benchmark (or `none`).",
	},
	{
		role                   = "simplifier",
		title                  = "Simplifier",
		description            = "Fresh-context, read-only design and simplification critic. Invoked ad-hoc or automatically when multiple review rounds keep surfacing issues; proposes a simpler design or pivot that achieves the original goal.",
		read_only              = true,
		default_thinking       = "high",
		default_cross_provider = false,
		default_async          = false,
		default_skills         = nil,
		claude_tools           = "Read, Grep, Glob, Bash",
		default_raw            = SUBAGENT_DEFAULT_SIMPLIFIER,
		claude_footer          = "Output:\n1. **Root cause of complexity:** why the code is tangled or why review findings keep recurring (2–5 bullets tied to concrete files/symbols).\n2. **Proposed simplification / pivot:** concrete simpler design (or why `keep-current` wins), what gets deleted/collapsed, and which recurring failure modes it eliminates while preserving the original goal.\n3. **Tradeoffs & invariants preserved:** what stays guaranteed, what changes, and edge cases to watch.\n4. **Bounded implementation sketch:** concrete file-level steps a worker can run if approved (omit for `keep-current`).\n5. **Verdict:** `VERDICT: simplify | pivot | keep-current`.",
	},
}

Subagent_Profile_View :: struct {
	role:             string,
	slug:             string,
	is_builtin:       bool,
	scope_kind:       string, // "global" | "project"
	title:            string,
	description:      string,
	read_only:        bool,
	mode:             string, // "writer" | "read-only"
	model:            string,
	thinking:         string,
	fallback_models:  []string,
	cross_provider:   bool,
	tools:            []string,
	exclude_tools:    []string,
	skills:           []string,
	mcp_servers:      []string,
	harnesses:        []string,
	projects:         []string,
	async:            bool,
	timeout_ms:       int,
	path:             string,
	exists:           bool,
	customized:       bool,
	text:             string,
	default_text:     string,
	hash:             string,
	bytes:            int,
	lines:            int,
	estimated_tokens: int,
}

Subagent_Custom_File :: struct {
	harness:          string,
	name:             string,
	path:             string,
	bytes:            int,
	lines:            int,
	estimated_tokens: int,
}

// Grace age before GC deletes an untracked staged plugin dir (protects live held Claude
// tabs re-attached across a core restart/upgrade or running in another Deckhand process).
CLAUDE_STAGED_GC_MAX_AGE_SECS :: 7 * 24 * 60 * 60

// Package-private test hook: when >= 0, overrides CLAUDE_STAGED_GC_MAX_AGE_SECS in GC.
@(private = "package")
claude_staged_gc_max_age_override: i64 = -1

// Live Claude tab -> staged plugin content hash (16 hex chars) for safe GC.
@(private = "file")
claude_staged_mu: sync.Mutex
@(private = "file")
claude_staged_tabs: map[u64]string

// ---- role, path, and text helpers ----

subagent_profiles_dir :: proc(allocator := context.temp_allocator) -> string {
	idir := rule_instructions_dir(context.temp_allocator)
	if idir == "" do return ""
	return fmt.aprintf("%s/agents", idir, allocator = allocator)
}

@(private = "package")
subagent_role_meta :: proc(role: string) -> (meta: Subagent_Role_Meta, ok: bool) {
	r := strings.to_lower(strings.trim_space(role), context.temp_allocator)
	for m in SUBAGENT_ROLES {
		if m.role == r do return m, true
	}
	return {}, false
}

@(private = "file")
subagent_is_horiz_ws_only :: proc(s: string) -> bool {
	for i in 0 ..< len(s) {
		if s[i] != ' ' && s[i] != '\t' do return false
	}
	return true
}

@(private = "file")
subagent_is_fence_line :: proc(line: string) -> bool {
	if len(line) < 3 || line[:3] != "---" do return false
	return subagent_is_horiz_ws_only(line[3:])
}

@(private = "file")
subagent_is_yaml_key_line :: proc(line: string) -> bool {
	if len(line) == 0 do return false
	c0 := line[0]
	if !((c0 >= 'A' && c0 <= 'Z') || (c0 >= 'a' && c0 <= 'z') || c0 == '_') do return false
	i := 1
	for i < len(line) {
		c := line[i]
		if (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '_' || c == '-' {
			i += 1
		} else {
			break
		}
	}
	for i < len(line) && (line[i] == ' ' || line[i] == '\t') {
		i += 1
	}
	return i < len(line) && line[i] == ':'
}

// Strips optional leading YAML frontmatter (`--- ... ---`), matching PR 2's stripYamlFrontmatter.
// Leaves ordinary markdown starting with a horizontal rule (`---\n\n...`) untouched by requiring
// either an empty frontmatter block (`---\n---`) or a non-blank first line with at least one `key:` line.
@(private = "package")
subagent_strip_yaml_frontmatter :: proc(text: string) -> string {
	s := text
	if strings.has_prefix(s, "\xef\xbb\xbf") {
		s = s[3:]
	}
	// First line must be `---[ \t]*\r?\n`
	nl0 := strings.index_byte(s, '\n')
	if nl0 < 0 do return text
	first := s[:nl0]
	if len(first) > 0 && first[len(first) - 1] == '\r' do first = first[:len(first) - 1]
	if !subagent_is_fence_line(first) do return text

	rest := s[nl0 + 1:]
	// Inspect the second line
	nl1 := strings.index_byte(rest, '\n')
	line1 := nl1 >= 0 ? rest[:nl1] : rest
	line1_clean := len(line1) > 0 && line1[len(line1) - 1] == '\r' ? line1[:len(line1) - 1] : line1

	// Empty frontmatter: `---\n---`
	if subagent_is_fence_line(line1_clean) {
		return nl1 >= 0 ? rest[nl1 + 1:] : ""
	}
	// Blank second line: horizontal rule `---\n\n...`, NOT frontmatter.
	if subagent_is_horiz_ws_only(line1_clean) {
		return text
	}

	// Scan for closing `---` line while checking for at least one `key:` line.
	has_key := false
	pos := 0
	for pos <= len(rest) {
		rem := rest[pos:]
		nl := strings.index_byte(rem, '\n')
		raw_line := nl >= 0 ? rem[:nl] : rem
		line := len(raw_line) > 0 && raw_line[len(raw_line) - 1] == '\r' ? raw_line[:len(raw_line) - 1] : raw_line
		if subagent_is_fence_line(line) {
			if !has_key do return text
			return nl >= 0 ? rest[pos + nl + 1:] : ""
		}
		if subagent_is_yaml_key_line(line) {
			has_key = true
		}
		if nl < 0 do break
		pos += nl + 1
	}
	return text
}

@(private = "file")
subagent_trim_incomplete_utf8 :: proc(b: []u8) -> []u8 {
	if len(b) == 0 do return b
	i := len(b) - 1
	cont := 0
	for i > 0 && cont < 3 && (b[i] & 0xc0) == 0x80 {
		i -= 1
		cont += 1
	}
	lead := b[i]
	expected := 1
	if lead < 0x80 do expected = 1
	else if (lead & 0xe0) == 0xc0 do expected = 2
	else if (lead & 0xf0) == 0xe0 do expected = 3
	else if (lead & 0xf8) == 0xf0 do expected = 4
	else do return b[:i]
	return i + expected > len(b) ? b[:i] : b
}

@(private = "package")
subagent_truncate_utf8_at_line_boundary :: proc(text: string, max_bytes: int, allocator := context.temp_allocator) -> (out: string, truncated: bool) {
	if max_bytes <= 0 do return "", len(text) > 0
	if len(text) <= max_bytes do return strings.clone(text, allocator), false
	end := max_bytes
	for end > 0 && (text[end] & 0xc0) == 0x80 {
		end -= 1
	}
	prefix := text[:end]
	nl := strings.last_index_byte(prefix, '\n')
	if nl > 0 && nl >= len(prefix) / 2 {
		prefix = prefix[:nl]
	}
	return strings.clone(strings.trim_right_space(prefix), allocator), true
}

@(private = "file")
subagent_normalize_raw :: proc(raw: string, allocator := context.temp_allocator) -> string {
	s, _ := strings.remove_all(raw, "\x00", context.temp_allocator)
	if strings.has_prefix(s, "\xef\xbb\xbf") {
		s = s[3:]
	}
	s, _ = strings.replace_all(s, "\r\n", "\n", context.temp_allocator)
	s, _ = strings.replace_all(s, "\r", "\n", context.temp_allocator)
	s = strings.trim_space(s)
	capped, _ := subagent_truncate_utf8_at_line_boundary(s, SUBAGENT_PROFILE_MAX_BYTES, context.temp_allocator)
	return strings.clone(strings.trim_space(capped), allocator)
}

@(private = "file")
subagent_str_slices_equal :: proc(a, b: []string) -> bool {
	if len(a) != len(b) do return false
	for i in 0 ..< len(a) {
		if a[i] != b[i] do return false
	}
	return true
}

@(private = "file")
subagent_title_from_slug :: proc(slug: string, allocator := context.temp_allocator) -> string {
	b := strings.builder_make(allocator)
	cap_next := true
	for i in 0 ..< len(slug) {
		c := slug[i]
		if c == '-' || c == '_' {
			if strings.builder_len(b) > 0 do strings.write_byte(&b, ' ')
			cap_next = true
			continue
		}
		if cap_next && c >= 'a' && c <= 'z' {
			strings.write_byte(&b, c - 'a' + 'A')
		} else {
			strings.write_byte(&b, c)
		}
		cap_next = false
	}
	return strings.to_string(b)
}

@(private = "file")
subagent_fm_overrides_builtin :: proc(fm: Subagent_Frontmatter, m: Subagent_Role_Meta) -> bool {
	def_mode := m.read_only ? "read-only" : "writer"
	if fm.description != "" && fm.description != m.description do return true
	if fm.mode != "" && fm.mode != def_mode do return true
	if fm.model != "" do return true
	if fm.thinking != "" && fm.thinking != m.default_thinking do return true
	if len(fm.fallback_models) > 0 do return true
	if fm.has_cross_provider && fm.cross_provider != m.default_cross_provider do return true
	if len(fm.tools) > 0 do return true
	if len(fm.exclude_tools) > 0 do return true
	if fm.has_skills && !subagent_str_slices_equal(fm.skills, m.default_skills) do return true
	if len(fm.mcp_servers) > 0 || fm.has_mcp_servers do return true
	if len(fm.harnesses) > 0 do return true
	if len(fm.projects) > 0 do return true
	if fm.has_async && fm.async != m.default_async do return true
	if fm.timeout_ms > 0 do return true
	return false
}

@(private = "file")
subagent_default_body_norm :: proc(m: Subagent_Role_Meta, allocator := context.temp_allocator) -> string {
	s, _ := strings.replace_all(m.default_raw, "\r\n", "\n", context.temp_allocator)
	s, _ = strings.replace_all(s, "\r", "\n", context.temp_allocator)
	return strings.clone(strings.trim_space(s), allocator)
}

@(private = "file")
subagent_line_count :: proc(s: string) -> int {
	if s == "" do return 0
	return len(rule_split_lines(s, context.temp_allocator))
}

// Opens a regular file with O_NOFOLLOW|O_NONBLOCK|O_CLOEXEC and reads up to max_bytes.
@(private = "package")
subagent_read_file_bounded_nofollow :: proc(
	path: string,
	max_bytes: int,
	allocator := context.temp_allocator,
) -> (raw: string, file_size: i64, exists: bool, err: string) {
	if path == "" || strings.index_byte(path, 0) >= 0 {
		return "", 0, false, "invalid path"
	}
	if memory_is_symlink_path(path) {
		return "", 0, false, "refused symlink"
	}
	cpath := strings.clone_to_cstring(path, context.temp_allocator)
	fd := posix.open(cpath, {.NOFOLLOW, .NONBLOCK, .CLOEXEC})
	if fd < 0 {
		e := posix.errno()
		if e == .ENOENT do return "", 0, false, ""
		if e == .ELOOP do return "", 0, false, "refused symlink"
		return "", 0, false, fmt.tprintf("cannot open file: %s", posix.strerror(e))
	}
	defer posix.close(fd)

	st: posix.stat_t
	if posix.fstat(fd, &st) != .OK || !posix.S_ISREG(st.st_mode) {
		return "", 0, false, "path is not a regular file"
	}
	file_size = i64(st.st_size)
	if file_size <= 0 {
		return "", 0, true, ""
	}
	want := int(min(file_size, i64(max_bytes)))
	buf := make([]u8, want, context.temp_allocator)
	got := 0
	for got < want {
		n := posix.read(fd, &buf[got], uint(want - got))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return "", file_size, false, fmt.tprintf("cannot read file: %s", posix.strerror(posix.errno()))
		}
		if n == 0 do break
		got += int(n)
	}
	slice_bytes := buf[:got]
	if file_size > i64(max_bytes) {
		slice_bytes = subagent_trim_incomplete_utf8(slice_bytes)
	}
	return strings.clone(string(slice_bytes), allocator), file_size, true, ""
}

// Verifies that `dir` is a non-symlink directory (returning its dev/ino) via lstat + O_NOFOLLOW open.
@(private = "package")
subagent_verify_dir_nofollow :: proc(dir: string) -> (ok: bool, dev: posix.dev_t, ino: posix.ino_t) {
	if dir == "" || strings.index_byte(dir, 0) >= 0 do return false, 0, 0
	cdir := strings.clone_to_cstring(dir, context.temp_allocator)
	lst: posix.stat_t
	if posix.lstat(cdir, &lst) != .OK || posix.S_ISLNK(lst.st_mode) || !posix.S_ISDIR(lst.st_mode) {
		return false, 0, 0
	}
	fd := posix.open(cdir, {.NOFOLLOW, .DIRECTORY, .CLOEXEC})
	if fd < 0 do return false, 0, 0
	defer posix.close(fd)
	fst: posix.stat_t
	if posix.fstat(fd, &fst) != .OK || !posix.S_ISDIR(fst.st_mode) || fst.st_dev != lst.st_dev || fst.st_ino != lst.st_ino {
		return false, 0, 0
	}
	return true, fst.st_dev, fst.st_ino
}

// Loads one built-in Deckhand subagent role profile safely from `<notes_root>/instructions/agents/<role>.md`.
// Preserves YAML frontmatter and overlays parsed frontmatter fields onto built-in defaults.
@(private = "package")
subagent_load_role_profile :: proc(m: Subagent_Role_Meta, allocator := context.temp_allocator) -> Subagent_Profile_View {
	def_norm := subagent_default_body_norm(m, allocator)
	adir := subagent_profiles_dir(context.temp_allocator)
	p := adir != "" ? fmt.aprintf("%s/%s.md", adir, m.role, allocator = allocator) : ""
	def_mode := m.read_only ? "read-only" : "writer"

	view := Subagent_Profile_View {
		role             = m.role,
		slug             = m.role,
		is_builtin       = true,
		scope_kind       = "global",
		title            = m.title,
		description      = m.description,
		read_only        = m.read_only,
		mode             = def_mode,
		model            = "",
		thinking         = m.default_thinking,
		fallback_models  = nil,
		cross_provider   = m.default_cross_provider,
		tools            = nil,
		exclude_tools    = nil,
		skills           = m.default_skills,
		mcp_servers      = nil,
		harnesses        = nil,
		projects         = nil,
		async            = m.default_async,
		timeout_ms       = 0,
		path             = p,
		exists           = false,
		customized       = false,
		text             = def_norm,
		default_text     = def_norm,
		hash             = "",
		bytes            = len(def_norm),
		lines            = subagent_line_count(def_norm),
		estimated_tokens = (len(def_norm) + 3) / 4,
	}

	notes_root := memory_notes_root_dir(context.temp_allocator)
	if notes_root == "" do return view
	real_notes := strings.trim_right(fs_real(notes_root), "/")
	if real_notes == "" || !os.is_dir(real_notes) do return view

	idir := fmt.tprintf("%s/instructions", real_notes)
	inst_ok, inst_dev, inst_ino := subagent_verify_dir_nofollow(idir)
	if !inst_ok do return view

	real_adir := fmt.tprintf("%s/agents", idir)
	ag_ok, ag_dev, ag_ino := subagent_verify_dir_nofollow(real_adir)
	if !ag_ok do return view

	file_path := fmt.tprintf("%s/%s.md", real_adir, m.role)
	if path_has_symlink_ancestor(file_path, stop_at_home = false) do return view

	raw, _, exists, rerr := subagent_read_file_bounded_nofollow(file_path, SUBAGENT_PROFILE_RAW_READ_CAP, context.temp_allocator)
	if rerr != "" || !exists do return view

	// Re-verify parent directories did not swap during read.
	inst_ok2, inst_dev2, inst_ino2 := subagent_verify_dir_nofollow(idir)
	ag_ok2, ag_dev2, ag_ino2 := subagent_verify_dir_nofollow(real_adir)
	if !inst_ok2 || !ag_ok2 || inst_dev2 != inst_dev || inst_ino2 != inst_ino || ag_dev2 != ag_dev || ag_ino2 != ag_ino {
		return view
	}

	view.exists = true
	view.hash = customization_sha256_hex(raw, allocator)
	norm_full := subagent_normalize_raw(raw, allocator)
	fm, body, has_fm := subagent_parse_md(raw, allocator)
	body_capped, _ := subagent_truncate_utf8_at_line_boundary(body, SUBAGENT_PROFILE_MAX_BYTES, allocator)
	body_norm := strings.trim_space(body_capped)

	if has_fm {
		if fm.description != "" do view.description = fm.description
		if fm.mode != "" {
			view.mode = fm.mode
			view.read_only = (fm.mode == "read-only")
		}
		if fm.model != "" do view.model = fm.model
		if fm.thinking != "" do view.thinking = fm.thinking
		if len(fm.fallback_models) > 0 do view.fallback_models = fm.fallback_models
		if fm.has_cross_provider do view.cross_provider = fm.cross_provider
		if len(fm.tools) > 0 do view.tools = fm.tools
		if len(fm.exclude_tools) > 0 do view.exclude_tools = fm.exclude_tools
		if fm.has_skills do view.skills = fm.skills
		if len(fm.mcp_servers) > 0 do view.mcp_servers = fm.mcp_servers
		if len(fm.harnesses) > 0 do view.harnesses = fm.harnesses
		if len(fm.projects) > 0 do view.projects = fm.projects
		if fm.has_async do view.async = fm.async
		if fm.timeout_ms > 0 do view.timeout_ms = fm.timeout_ms
	}

	fm_custom := has_fm && subagent_fm_overrides_builtin(fm, m)
	body_custom := body_norm != "" && body_norm != def_norm
	if fm_custom || body_custom {
		view.customized = true
		view.text = norm_full
		view.bytes = len(norm_full)
		view.lines = subagent_line_count(norm_full)
		view.estimated_tokens = (len(norm_full) + 3) / 4
	}
	return view
}

// Loads all custom Deckhand-managed subagent `.md` files from `<notes_root>/instructions/agents/*.md`
// (excluding the 4 built-in roles, symlinks, hidden files, invalid slugs, and credential files).
@(private = "package")
subagent_load_custom_managed_profiles :: proc(allocator := context.temp_allocator) -> [dynamic]Subagent_Profile_View {
	out := make([dynamic]Subagent_Profile_View, 0, 4, allocator)
	adir_disp := subagent_profiles_dir(context.temp_allocator)
	notes_root := memory_notes_root_dir(context.temp_allocator)
	if notes_root == "" do return out
	real_notes := strings.trim_right(fs_real(notes_root), "/")
	if real_notes == "" || !os.is_dir(real_notes) do return out

	idir := fmt.tprintf("%s/instructions", real_notes)
	inst_ok, inst_dev, inst_ino := subagent_verify_dir_nofollow(idir)
	if !inst_ok do return out

	real_adir := fmt.tprintf("%s/agents", idir)
	ag_ok, ag_dev, ag_ino := subagent_verify_dir_nofollow(real_adir)
	if !ag_ok do return out

	entries, derr := os.read_all_directory_by_path(real_adir, context.temp_allocator)
	if derr != nil do return out

	cand_names := make([dynamic]string, 0, len(entries), context.temp_allocator)
	for e in entries {
		if e.name == "" || strings.has_prefix(e.name, ".") || !strings.has_suffix(e.name, ".md") do continue
		stem := strings.trim_suffix(e.name, ".md")
		if !subagent_slug_valid(stem) do continue
		if _, is_builtin := subagent_role_meta(stem); is_builtin do continue
		append(&cand_names, e.name)
	}
	slice.sort(cand_names[:])

	for name in cand_names {
		if len(out) >= SUBAGENT_CUSTOM_FILES_MAX_PER_ROOT do break
		stem := strings.trim_suffix(name, ".md")

		file_path := fmt.tprintf("%s/%s", real_adir, name)
		if settings_credential_name(file_path) || settings_credential(file_path) do continue
		if memory_is_symlink_path(file_path) || path_has_symlink_ancestor(file_path, stop_at_home = false) do continue

		raw, _, exists, rerr := subagent_read_file_bounded_nofollow(file_path, SUBAGENT_PROFILE_RAW_READ_CAP, context.temp_allocator)
		if rerr != "" || !exists do continue

		inst_ok2, inst_dev2, inst_ino2 := subagent_verify_dir_nofollow(idir)
		ag_ok2, ag_dev2, ag_ino2 := subagent_verify_dir_nofollow(real_adir)
		if !inst_ok2 || !ag_ok2 || inst_dev2 != inst_dev || inst_ino2 != inst_ino || ag_dev2 != ag_dev || ag_ino2 != ag_ino {
			break
		}

		norm_full := subagent_normalize_raw(raw, allocator)
		fm, _, _ := subagent_parse_md(raw, allocator)
		eff_mode := fm.mode != "" ? fm.mode : "writer"
		slug_copy := strings.clone(stem, allocator)
		disp_path := adir_disp != "" ? fmt.aprintf("%s/%s.md", adir_disp, stem, allocator = allocator) : strings.clone(file_path, allocator)

		append(&out, Subagent_Profile_View {
			role             = slug_copy,
			slug             = slug_copy,
			is_builtin       = false,
			scope_kind       = "global",
			title            = subagent_title_from_slug(stem, allocator),
			description      = fm.description,
			read_only        = eff_mode == "read-only",
			mode             = eff_mode,
			model            = fm.model,
			thinking         = fm.thinking,
			fallback_models  = fm.fallback_models,
			cross_provider   = fm.has_cross_provider ? fm.cross_provider : false,
			tools            = fm.tools,
			exclude_tools    = fm.exclude_tools,
			skills           = fm.skills,
			mcp_servers      = fm.mcp_servers,
			harnesses        = fm.harnesses,
			projects         = fm.projects,
			async            = fm.has_async ? fm.async : false,
			timeout_ms       = fm.timeout_ms,
			path             = disp_path,
			exists           = true,
			customized       = true,
			text             = norm_full,
			default_text     = "",
			hash             = customization_sha256_hex(raw, allocator),
			bytes            = len(norm_full),
			lines            = subagent_line_count(norm_full),
			estimated_tokens = (len(norm_full) + 3) / 4,
		})
	}

	slice.sort_by(out[:], proc(a, b: Subagent_Profile_View) -> bool {
		return a.slug < b.slug
	})
	return out
}

// ---- read-only discovery of custom ~/.pi/agent/agents/*.md and ~/.claude/agents/*.md ----

@(private = "file")
subagent_scan_custom_dir :: proc(
	out: ^[dynamic]Subagent_Custom_File,
	seen_dirs: ^map[string]bool,
	harness, dir: string,
	allocator := context.temp_allocator,
) {
	if dir == "" || len(out) >= SUBAGENT_CUSTOM_FILES_MAX_TOTAL do return
	if customization_is_agy_path(dir) do return
	if path_has_symlink_ancestor(dir, stop_at_home = true) do return
	ok_dir, _, _ := subagent_verify_dir_nofollow(dir)
	if !ok_dir do return

	real_dir := strings.trim_right(fs_real(dir), "/")
	if real_dir == "" do return
	dedup_key := fmt.tprintf("%s:%s", harness, real_dir)
	if seen_dirs[dedup_key] do return
	seen_dirs[strings.clone(dedup_key, context.temp_allocator)] = true

	entries, derr := os.read_all_directory_by_path(dir, context.temp_allocator)
	if derr != nil do return

	count := 0
	for e in entries {
		if count >= SUBAGENT_CUSTOM_FILES_MAX_PER_ROOT || len(out) >= SUBAGENT_CUSTOM_FILES_MAX_TOTAL do break
		if e.name == "" || strings.has_prefix(e.name, ".") || !strings.has_suffix(e.name, ".md") do continue
		full := fmt.tprintf("%s/%s", strings.trim_right(dir, "/"), e.name)
		if settings_credential_name(full) || settings_credential(full) do continue
		if memory_is_symlink_path(full) || path_has_symlink_ancestor(full, stop_at_home = true) do continue

		raw, fsize, exists, rerr := subagent_read_file_bounded_nofollow(full, SUBAGENT_CUSTOM_READ_CAP, context.temp_allocator)
		if rerr != "" || !exists do continue

		stem := strings.trim_suffix(e.name, ".md")
		if stem == "" do continue
		bcount := int(max(i64(0), fsize))
		append(out, Subagent_Custom_File {
			harness          = harness,
			name             = strings.clone(stem, allocator),
			path             = strings.clone(full, allocator),
			bytes            = bcount,
			lines            = subagent_line_count(raw),
			estimated_tokens = (bcount + 3) / 4,
		})
		count += 1
	}
}

@(private = "package")
subagent_discover_custom_files :: proc(allocator := context.temp_allocator) -> [dynamic]Subagent_Custom_File {
	out := make([dynamic]Subagent_Custom_File, 0, 8, allocator)
	seen := make(map[string]bool, 8, context.temp_allocator)
	home := customization_home_dir(context.temp_allocator)

	// 1. pi: ~/.pi/agent/agents/*.md
	pdir := customization_home_override != "" ? fmt.tprintf("%s/.pi/agent", home) : strings.trim_right(pi_agent_dir(), "/")
	if pdir != "" {
		subagent_scan_custom_dir(&out, &seen, "pi", fmt.tprintf("%s/agents", pdir), allocator)
	}

	// 2. claude: ~/.claude/agents/*.md (or per configured Claude account dir)
	if customization_home_override != "" {
		if home != "" {
			subagent_scan_custom_dir(&out, &seen, "claude", fmt.tprintf("%s/.claude/agents", home), allocator)
		}
	} else {
		for acc in claude_accounts(.Claude) {
			if acc.dir == "" do continue
			subagent_scan_custom_dir(&out, &seen, "claude", fmt.tprintf("%s/agents", strings.trim_right(acc.dir, "/")), allocator)
		}
	}

	slice.sort_by(out[:], proc(a, b: Subagent_Custom_File) -> bool {
		if a.harness != b.harness do return a.harness < b.harness
		if a.name != b.name do return a.name < b.name
		return a.path < b.path
	})
	return out
}

// ---- wire command handlers ----

@(private = "file")
subagent_write_json_str_array :: proc(b: ^strings.Builder, items: []string) {
	strings.write_byte(b, '[')
	for item, idx in items {
		if idx > 0 do strings.write_byte(b, ',')
		json_quote(b, item)
	}
	strings.write_byte(b, ']')
}

@(private = "file")
subagent_write_profile_view_json :: proc(b: ^strings.Builder, v: Subagent_Profile_View) {
	strings.write_string(b, `{"role":`); json_quote(b, v.role)
	strings.write_string(b, `,"slug":`); json_quote(b, v.slug)
	fmt.sbprintf(b, `,"is_builtin":%s,"scope_kind":`, v.is_builtin ? "true" : "false")
	json_quote(b, v.scope_kind)
	strings.write_string(b, `,"title":`); json_quote(b, v.title)
	strings.write_string(b, `,"description":`); json_quote(b, v.description)
	fmt.sbprintf(b, `,"read_only":%s,"mode":`, v.read_only ? "true" : "false")
	json_quote(b, v.mode)
	strings.write_string(b, `,"model":`); json_quote(b, v.model)
	strings.write_string(b, `,"thinking":`); json_quote(b, v.thinking)
	strings.write_string(b, `,"fallback_models":`); subagent_write_json_str_array(b, v.fallback_models)
	fmt.sbprintf(b, `,"cross_provider":%s,"tools":`, v.cross_provider ? "true" : "false")
	subagent_write_json_str_array(b, v.tools)
	strings.write_string(b, `,"exclude_tools":`); subagent_write_json_str_array(b, v.exclude_tools)
	strings.write_string(b, `,"skills":`); subagent_write_json_str_array(b, v.skills)
	strings.write_string(b, `,"mcp_servers":`); subagent_write_json_str_array(b, v.mcp_servers)
	strings.write_string(b, `,"harnesses":`); subagent_write_json_str_array(b, v.harnesses)
	strings.write_string(b, `,"projects":`); subagent_write_json_str_array(b, v.projects)
	fmt.sbprintf(b, `,"async":%s,"timeout_ms":%d,"path":`, v.async ? "true" : "false", v.timeout_ms)
	json_quote(b, v.path)
	fmt.sbprintf(b, `,"exists":%s,"customized":%s,"text":`, v.exists ? "true" : "false", v.customized ? "true" : "false")
	json_quote(b, v.text)
	strings.write_string(b, `,"default_text":`); json_quote(b, v.default_text)
	strings.write_string(b, `,"hash":`); json_quote(b, v.hash)
	fmt.sbprintf(b, `,"bytes":%d,"lines":%d,"estimated_tokens":%d}`, v.bytes, v.lines, v.estimated_tokens)
}

subagent_profiles_get_apply :: proc(c: Subagent_Profiles_Get, caller: Caller) -> (Result, bool) {
	adir := subagent_profiles_dir(context.temp_allocator)
	custom_managed := subagent_load_custom_managed_profiles(context.temp_allocator)
	customs := subagent_discover_custom_files(context.temp_allocator)

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"agents_dir":`); json_quote(&b, adir)
	strings.write_string(&b, `,"profiles":[`)
	emitted := 0
	for m in SUBAGENT_ROLES {
		if emitted > 0 do strings.write_byte(&b, ',')
		v := subagent_load_role_profile(m, context.temp_allocator)
		subagent_write_profile_view_json(&b, v)
		emitted += 1
	}
	for cv in custom_managed {
		if emitted > 0 do strings.write_byte(&b, ',')
		subagent_write_profile_view_json(&b, cv)
		emitted += 1
	}
	strings.write_string(&b, `],"custom_files":[`)
	for cf, i in customs {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"harness":`); json_quote(&b, cf.harness)
		strings.write_string(&b, `,"name":`); json_quote(&b, cf.name)
		strings.write_string(&b, `,"path":`); json_quote(&b, cf.path)
		fmt.sbprintf(&b, `,"bytes":%d,"lines":%d,"estimated_tokens":%d}`, cf.bytes, cf.lines, cf.estimated_tokens)
	}
	strings.write_string(&b, `]}`)
	return {ok = true, data = strings.to_string(b)}, false
}

@(private = "file")
subagent_set_has_patch :: proc(c: Subagent_Profile_Set) -> bool {
	return c.description != nil ||
		c.mode != nil ||
		c.model != nil ||
		c.thinking != nil ||
		c.fallback_models != nil ||
		c.cross_provider != nil ||
		c.tools != nil ||
		c.exclude_tools != nil ||
		c.skills != nil ||
		c.mcp_servers != nil ||
		c.harnesses != nil ||
		c.projects != nil ||
		c.async != nil ||
		c.timeout_ms != nil
}

@(private = "file")
subagent_has_control_chars :: proc(s: string) -> bool {
	for i in 0 ..< len(s) {
		c := s[i]
		if c < 0x20 || c == 0x7f do return true
	}
	return false
}

@(private = "package")
subagent_strip_control_chars :: proc(s: string, allocator := context.temp_allocator) -> string {
	b := strings.builder_make(allocator)
	for i in 0 ..< len(s) {
		c := s[i]
		if c < 0x20 || c == 0x7f do continue
		strings.write_byte(&b, c)
	}
	return strings.trim_space(strings.to_string(b))
}

@(private = "package")
subagent_claude_valid_tool_item :: proc(s: string) -> bool {
	if len(s) == 0 do return false
	switch s[0] {
	case '-', '?', ':', ',', '[', ']', '{', '}', '#', '&', '*', '!', '|', '>', '\'', '"', '%', '@', '`', '~':
		return false
	}
	for i in 0 ..< len(s) {
		c := s[i]
		if c < 0x20 || c == 0x7f do return false
		switch c {
		case ':', ',', '#', '"', '\'', '\\', '[', ']', '{', '}':
			return false
		}
	}
	return true
}

@(private = "file")
subagent_apply_fm_patch :: proc(fm: ^Subagent_Frontmatter, c: Subagent_Profile_Set, allocator := context.temp_allocator) -> string {
	if desc, ok := c.description.?; ok {
		fm.description = strings.clone(strings.trim_space(desc), allocator)
	}
	if mode_raw, ok := c.mode.?; ok {
		norm, mok := subagent_mode_normalize(mode_raw)
		if !mok do return "mode must be writer, read-only, or empty"
		fm.mode = strings.clone(norm, allocator)
	}
	if model_raw, ok := c.model.?; ok {
		if subagent_has_control_chars(model_raw) do return "model cannot contain control characters"
		fm.model = strings.clone(strings.trim_space(model_raw), allocator)
	}
	if th_raw, ok := c.thinking.?; ok {
		norm, tok := subagent_thinking_valid(th_raw)
		if !tok do return "thinking must be off, minimal, low, medium, high, xhigh, max, or empty"
		fm.thinking = strings.clone(norm, allocator)
	}
	if fb, ok := c.fallback_models.?; ok {
		list := make([dynamic]string, 0, len(fb), allocator)
		for s in fb {
			if subagent_has_control_chars(s) do return "fallback_models cannot contain control characters"
			t := strings.trim_space(s)
			if t != "" do append(&list, strings.clone(t, allocator))
		}
		fm.fallback_models = list[:]
	}
	if cp, ok := c.cross_provider.?; ok {
		fm.cross_provider = cp
		fm.has_cross_provider = true
	}
	if tools, ok := c.tools.?; ok {
		list := make([dynamic]string, 0, len(tools), allocator)
		for s in tools {
			if subagent_has_control_chars(s) do return "tools cannot contain control characters"
			t := strings.trim_space(s)
			if t != "" do append(&list, strings.clone(t, allocator))
		}
		fm.tools = list[:]
	}
	if ex, ok := c.exclude_tools.?; ok {
		list := make([dynamic]string, 0, len(ex), allocator)
		for s in ex {
			if subagent_has_control_chars(s) do return "exclude_tools cannot contain control characters"
			t := strings.trim_space(s)
			if t != "" do append(&list, strings.clone(t, allocator))
		}
		fm.exclude_tools = list[:]
	}
	if sk, ok := c.skills.?; ok {
		list := make([dynamic]string, 0, len(sk), allocator)
		for s in sk {
			t := strings.trim_space(s)
			if t == "" do continue
			if !subagent_slug_valid(t) do return fmt.tprintf("invalid skill slug %q", t)
			append(&list, strings.clone(t, allocator))
		}
		fm.skills = list[:]
		fm.has_skills = true
	}
	if mcps, ok := c.mcp_servers.?; ok {
		list := make([dynamic]string, 0, len(mcps), allocator)
		for s in mcps {
			t := strings.trim_space(s)
			if t != "" do append(&list, strings.clone(t, allocator))
		}
		fm.mcp_servers = list[:]
		fm.has_mcp_servers = true
	}
	if hs, ok := c.harnesses.?; ok {
		list := make([dynamic]string, 0, len(hs), allocator)
		for s in hs {
			t := strings.trim_space(s)
			if t == "" do continue
			nh, hok := subagent_harness_valid(t)
			if !hok do return fmt.tprintf("invalid harness %q (must be pi, claude, agy, copilot, or codex)", t)
			if !slice.contains(list[:], nh) {
				append(&list, strings.clone(nh, allocator))
			}
		}
		fm.harnesses = list[:]
	}
	if projs, ok := c.projects.?; ok {
		list := make([dynamic]string, 0, len(projs), allocator)
		for s in projs {
			t := strings.trim_space(s)
			if t != "" do append(&list, strings.clone(t, allocator))
		}
		fm.projects = list[:]
	}
	if as, ok := c.async.?; ok {
		fm.async = as
		fm.has_async = true
	}
	if tm, ok := c.timeout_ms.?; ok {
		fm.timeout_ms = int(min(tm, u64(max(int))))
	}
	return ""
}

subagent_profile_normalize_slug :: proc(raw_role: string, allocator := context.temp_allocator) -> (slug: string, is_builtin: bool, ok: bool) {
	s := strings.to_lower(strings.trim_space(raw_role), context.temp_allocator)
	if strings.has_prefix(s, "deckhand.") {
		s = s[len("deckhand."):]
	}
	if meta, b_ok := subagent_role_meta(s); b_ok {
		return strings.clone(meta.role, allocator), true, true
	}
	if subagent_slug_valid(s) {
		return strings.clone(s, allocator), false, true
	}
	return "", false, false
}

SUBAGENT_PROFILE_HASH_ABSENT :: "absent"

// Returns true if proposal body text attempts to supply YAML frontmatter (leading `---` after
// trimming BOM/whitespace, or parsed as frontmatter by `subagent_parse_md`). Used to block
// frontmatter injection in `subagent_profile` proposals at both staging and approval.
@(private = "package")
subagent_proposal_text_has_frontmatter :: proc(text: string) -> bool {
	if text == "" do return false
	s, _ := strings.remove_all(text, "\x00", context.temp_allocator)
	for strings.has_prefix(s, "\xef\xbb\xbf") {
		s = s[3:]
	}
	s, _ = strings.replace_all(s, "\r\n", "\n", context.temp_allocator)
	s, _ = strings.replace_all(s, "\r", "\n", context.temp_allocator)
	trimmed := strings.trim_left_space(s)
	if strings.has_prefix(trimmed, "---") {
		return true
	}
	_, _, has_fm := subagent_parse_md(s, context.temp_allocator)
	if has_fm do return true
	_, _, has_fm_trim := subagent_parse_md(trimmed, context.temp_allocator)
	return has_fm_trim
}

// Splits a raw subagent profile markdown document into its verbatim YAML frontmatter prefix
// (if present) and remaining body text without re-serializing or dropping unknown keys/comments.
@(private = "package")
subagent_split_raw_frontmatter :: proc(raw: string) -> (fm_prefix, body: string, has_fm: bool) {
	stripped := subagent_strip_yaml_frontmatter(raw)
	if len(stripped) < len(raw) {
		return raw[:len(raw) - len(stripped)], stripped, true
	}
	return "", raw, false
}

// Reads current on-disk state and CAS hash for `<notes_root>/instructions/agents/<slug>.md`
// with full symlink/nofollow/credential guards (shared by proposal staging, preview, and approval).
@(private = "package")
subagent_profile_read_current :: proc(raw_role: string, allocator := context.temp_allocator) -> (
	slug: string,
	is_builtin, exists: bool,
	raw_text, eff_base_text, cur_hash, err: string,
) {
	norm_slug, builtin, ok := subagent_profile_normalize_slug(raw_role, context.temp_allocator)
	if !ok {
		return "", false, false, "", "", "", "role must be worker, reviewer, researcher, simplifier, or a valid custom profile slug"
	}
	slug = strings.clone(norm_slug, allocator)
	is_builtin = builtin

	notes_root := memory_notes_root_dir(context.temp_allocator)
	if notes_root == "" do return slug, is_builtin, false, "", "", "", "notes root is not configured"
	real_notes := strings.trim_right(fs_real(notes_root), "/")
	if real_notes == "" || !os.is_dir(real_notes) do return slug, is_builtin, false, "", "", "", "cannot resolve notes root"

	idir := fmt.tprintf("%s/instructions", real_notes)
	adir := fmt.tprintf("%s/agents", idir)
	abs_path := fmt.tprintf("%s/%s.md", adir, norm_slug)
	if memory_is_symlink_path(idir) || memory_is_symlink_path(adir) || memory_is_symlink_path(abs_path) || path_has_symlink_ancestor(abs_path, stop_at_home = false) {
		return slug, is_builtin, false, "", "", "", "refused symlink in subagent profile path"
	}
	if settings_credential_name(abs_path) do return slug, is_builtin, false, "", "", "", "credential path refused"

	if os.is_dir(adir) {
		if ok_i, _, _ := subagent_verify_dir_nofollow(idir); !ok_i do return slug, is_builtin, false, "", "", "", "instructions directory is not a safe directory"
		if ok_a, _, _ := subagent_verify_dir_nofollow(adir); !ok_a do return slug, is_builtin, false, "", "", "", "agents directory is not a safe directory"
		r, _, ex, rerr := subagent_read_file_bounded_nofollow(abs_path, SUBAGENT_PROFILE_RAW_READ_CAP, context.temp_allocator)
		if rerr != "" do return slug, is_builtin, false, "", "", "", rerr
		exists = ex
		if ex {
			raw_text = strings.clone(r, allocator)
			cur_hash = customization_sha256_hex(r, allocator)
			eff_base_text = raw_text
		}
	}
	if !exists && is_builtin {
		if meta, mok := subagent_role_meta(norm_slug); mok {
			eff_base_text = subagent_default_body_norm(meta, allocator)
		}
	}
	return slug, is_builtin, exists, raw_text, eff_base_text, cur_hash, ""
}

subagent_profile_set_apply :: proc(c: Subagent_Profile_Set, caller: Caller) -> (Result, bool) {
	return subagent_profile_set_apply_ex(c, caller)
}

@(private = "package")
subagent_profile_set_apply_ex :: proc(c: Subagent_Profile_Set, caller: Caller, ledger_who := "user_direct", ledger_why := "") -> (Result, bool) {
	if !memory_is_local_user(caller) {
		return fail("only the local user can modify Deckhand subagent profiles"), false
	}
	slug, is_builtin, slug_ok := subagent_profile_normalize_slug(c.role, context.temp_allocator)
	if !slug_ok {
		return fail("role must be worker, reviewer, researcher, simplifier, or a valid custom profile slug"), false
	}
	meta, _ := subagent_role_meta(slug)

	new_text, has_text := c.text.?
	has_patch := subagent_set_has_patch(c)
	if c.reset && (has_text || has_patch) {
		return fail("cannot specify reset with text or metadata fields"), false
	}
	if !c.reset && !has_text && !has_patch {
		return fail("either text, metadata fields, or reset=true is required"), false
	}

	notes_root := memory_notes_root_dir(context.temp_allocator)
	if notes_root == "" do return fail("notes root is not configured"), false

	real_notes := strings.trim_right(fs_real(notes_root), "/")
	if real_notes == "" || !os.is_dir(real_notes) do return fail("cannot resolve notes root"), false

	idir := fmt.tprintf("%s/instructions", real_notes)
	adir := fmt.tprintf("%s/agents", idir)
	abs_path := fmt.tprintf("%s/%s.md", adir, slug)

	if memory_is_symlink_path(idir) do return fail("instructions directory is a symlink"), false
	if memory_is_symlink_path(adir) do return fail("agents directory is a symlink"), false
	if memory_is_symlink_path(abs_path) do return fail("target subagent profile is a symlink"), false
	if path_has_symlink_ancestor(abs_path, stop_at_home = false) {
		return fail("refused symlink in subagent profile path"), false
	}
	if settings_credential_name(abs_path) do return fail("credential path refused"), false

	sync.lock(&rules_mu)
	defer sync.unlock(&rules_mu)

	prev_raw := ""
	prev_exists := false
	if os.is_dir(adir) {
		if ok_i, _, _ := subagent_verify_dir_nofollow(idir); !ok_i {
			return fail("instructions directory is not a safe directory"), false
		}
		if ok_a, _, _ := subagent_verify_dir_nofollow(adir); !ok_a {
			return fail("agents directory is not a safe directory"), false
		}
		r, _, ex, rerr := subagent_read_file_bounded_nofollow(abs_path, SUBAGENT_PROFILE_RAW_READ_CAP, context.temp_allocator)
		if rerr != "" do return fail(rerr), false
		prev_raw = r
		prev_exists = ex
	}

	if !is_builtin && !prev_exists {
		return fail("role must be worker, reviewer, researcher, simplifier, or an existing custom profile"), false
	}

	if c.expected_hash != "" {
		if c.expected_hash == SUBAGENT_PROFILE_HASH_ABSENT {
			if prev_exists {
				return fail("subagent profile was created on disk (expected_hash mismatch)"), false
			}
		} else {
			cur_hash := prev_exists ? customization_sha256_hex(prev_raw, context.temp_allocator) : ""
			if cur_hash != c.expected_hash {
				return fail("subagent profile changed on disk (expected_hash mismatch)"), false
			}
		}
	}

	def_norm := is_builtin ? subagent_default_body_norm(meta, context.temp_allocator) : ""
	prev_eff := def_norm
	prev_customized := false
	if prev_exists {
		if is_builtin {
			pfm, pbody, phas_fm := subagent_parse_md(prev_raw, context.temp_allocator)
			pbody_capped, _ := subagent_truncate_utf8_at_line_boundary(pbody, SUBAGENT_PROFILE_MAX_BYTES, context.temp_allocator)
			pbody_norm := strings.trim_space(pbody_capped)
			if (phas_fm && subagent_fm_overrides_builtin(pfm, meta)) || (pbody_norm != "" && pbody_norm != def_norm) {
				prev_customized = true
				prev_eff = subagent_normalize_raw(prev_raw, context.temp_allocator)
			}
		} else {
			prev_customized = true
			prev_eff = subagent_normalize_raw(prev_raw, context.temp_allocator)
		}
	}

	change_id: u64 = 0
	final_exists := false
	final_customized := false
	final_hash := ""
	final_eff := def_norm
	final_path := abs_path

	if c.reset {
		if prev_exists {
			lid := fmt.tprintf("rule:agents/%s.md", slug)
			diff_s := fmt.tprintf("reset agents/%s.md to built-in default", slug)
			cid, uok, uerr := ledger_record_undoable_removal_internal(lid, .Prompt, abs_path, "user_direct", "user reset subagent profile to built-in default", diff_s)
			if !uok {
				return fail(uerr != "" ? uerr : "failed to snapshot subagent profile before reset"), false
			}
			change_id = cid
			memory_sync_trigger()
		}
	} else {
		to_write := ""
		if has_patch {
			base_raw := ""
			if has_text {
				base_raw, _ = strings.remove_all(new_text, "\x00", context.temp_allocator)
			} else if prev_exists {
				base_raw = prev_raw
			} else if is_builtin {
				base_raw = def_norm
			}
			fm, body, _ := subagent_parse_md(base_raw, context.temp_allocator)
			if perr := subagent_apply_fm_patch(&fm, c, context.temp_allocator); perr != "" {
				return fail(perr), false
			}
			to_write = subagent_serialize_md(fm, body, context.temp_allocator)
		} else {
			to_write, _ = strings.remove_all(new_text, "\x00", context.temp_allocator)
		}

		if len(to_write) > SUBAGENT_PROFILE_MAX_BYTES {
			return fail(fmt.tprintf("subagent profile exceeds %d-byte limit", SUBAGENT_PROFILE_MAX_BYTES)), false
		}

		fm_out, body_out, has_fm_out := subagent_parse_md(to_write, context.temp_allocator)
		body_out_norm := strings.trim_space(body_out)
		is_empty_file := body_out_norm == "" && !has_fm_out

		if is_empty_file {
			if prev_exists {
				lid := fmt.tprintf("rule:agents/%s.md", slug)
				diff_s := fmt.tprintf("cleared agents/%s.md to built-in default", slug)
				cid, uok, uerr := ledger_record_undoable_removal_internal(lid, .Prompt, abs_path, "user_direct", "user cleared subagent profile", diff_s)
				if !uok {
					return fail(uerr != "" ? uerr : "failed to snapshot subagent profile before removal"), false
				}
				change_id = cid
				memory_sync_trigger()
			}
		} else {
			real_idir, derr1 := memory_ensure_dir_nofollow(idir)
			if derr1 != "" do return fail(derr1), false
			real_adir, derr2 := memory_ensure_dir_nofollow(fmt.tprintf("%s/agents", real_idir))
			if derr2 != "" do return fail(derr2), false
			final_path = fmt.tprintf("%s/%s.md", real_adir, slug)
			if path_has_symlink_ancestor(final_path, stop_at_home = false) {
				return fail("refused symlink in subagent profile path"), false
			}

			rel_key := fmt.tprintf("agents/%s.md", slug)
			who := ledger_who != "" ? ledger_who : "user_direct"
			why_s := strings.trim_space(ledger_why)
			if why_s == "" do why_s = who == "user_direct" ? "user edited subagent profile" : "approved subagent profile proposal"
			summary := fmt.tprintf("%s updated %s (%d bytes)", who == "user_direct" ? "user" : who, rel_key, len(to_write))
			cid, cerr := rule_commit_file_and_ledger(real_adir, final_path, rel_key, to_write, prev_raw, prev_exists, who, why_s, summary)
			if cerr != "" do return fail(cerr), false
			change_id = cid
			final_exists = true
			final_hash = customization_sha256_hex(to_write, context.temp_allocator)

			norm_full := subagent_normalize_raw(to_write, context.temp_allocator)
			if is_builtin {
				if (has_fm_out && subagent_fm_overrides_builtin(fm_out, meta)) || (body_out_norm != "" && body_out_norm != def_norm) {
					final_customized = true
					final_eff = norm_full
				}
			} else {
				final_customized = true
				final_eff = norm_full
			}
		}
	}

	if prev_customized != final_customized || (final_customized && prev_eff != final_eff) {
		claude_reload_note_save(final_path)
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"role":`); json_quote(&b, slug)
	strings.write_string(&b, `,"path":`); json_quote(&b, final_path)
	fmt.sbprintf(&b, `,"exists":%s,"customized":%s,"hash":`, final_exists ? "true" : "false", final_customized ? "true" : "false")
	json_quote(&b, final_hash)
	fmt.sbprintf(&b, `,"bytes":%d,"lines":%d,"estimated_tokens":%d,"change_id":%d}`,
		len(final_eff), subagent_line_count(final_eff), (len(final_eff) + 3) / 4, change_id)
	return {ok = true, data = strings.to_string(b)}, false
}

// ---- content-addressed immutable Claude Code plugin staging ----

@(private = "file")
Claude_Staged_File :: struct {
	rel:  string,
	data: string,
	exec: bool,
}

@(private = "package")
subagent_claude_model_name :: proc(raw_model: string, allocator := context.temp_allocator) -> string {
	s := strings.trim_space(raw_model)
	if s == "" || strings.equal_fold(s, "inherit") do return ""
	slash := strings.index_byte(s, '/')
	if slash < 0 {
		return strings.clone(s, allocator)
	}
	prov := strings.to_lower(s[:slash], context.temp_allocator)
	rest := strings.trim_space(s[slash + 1:])
	if rest == "" do return ""
	if prov == "anthropic" || prov == "claude-bridge" || strings.has_prefix(prov, "claude-bridge-") {
		return strings.clone(rest, allocator)
	}
	return ""
}

@(private = "package")
subagent_claude_effort_from_thinking :: proc(thinking: string) -> string {
	switch strings.to_lower(strings.trim_space(thinking), context.temp_allocator) {
	case "minimal", "low":
		return "low"
	case "medium":
		return "medium"
	case "high":
		return "high"
	case "xhigh", "max":
		return "max"
	}
	return ""
}

@(private = "package")
subagent_render_claude_agent_md :: proc(m: Subagent_Role_Meta, allocator := context.temp_allocator) -> string {
	prof := subagent_load_role_profile(m, context.temp_allocator)
	fm := Subagent_Frontmatter{}
	body := prof.default_text

	if prof.exists {
		parsed_fm, parsed_body, has_fm := subagent_parse_md(prof.text, context.temp_allocator)
		if has_fm {
			fm = parsed_fm
		}
		if parsed_body != "" && parsed_body != prof.default_text {
			redacted := strings.trim_space(memory_redact(parsed_body, context.temp_allocator))
			capped, _ := subagent_truncate_utf8_at_line_boundary(redacted, SUBAGENT_PROFILE_MAX_BYTES, context.temp_allocator)
			capped = strings.trim_space(capped)
			if capped != "" {
				body = capped
			}
		}
	}

	eff_desc := subagent_strip_control_chars(m.description, context.temp_allocator)
	if fm.description != "" {
		red_desc := subagent_strip_control_chars(one_line(memory_redact(fm.description, context.temp_allocator), context.temp_allocator), context.temp_allocator)
		if red_desc != "" do eff_desc = red_desc
	}
	eff_mode := fm.mode != "" ? fm.mode : (m.read_only ? "read-only" : "writer")
	eff_model := subagent_claude_model_name(subagent_strip_control_chars(fm.model, context.temp_allocator), context.temp_allocator)
	eff_effort := subagent_claude_effort_from_thinking(fm.thinking)

	map_fm := fm
	map_fm.mode = eff_mode
	if len(map_fm.tools) == 0 && eff_mode == "read-only" && m.role == "researcher" {
		res_tools := [4]string{"read", "search", "web", "execute"}
		map_fm.tools = res_tools[:]
	}
	raw_cl_tools, raw_cl_disallowed := subagent_map_tools_for_harness(map_fm, "claude", context.temp_allocator)

	cl_tools := make([dynamic]string, 0, len(raw_cl_tools), context.temp_allocator)
	for t in raw_cl_tools {
		if subagent_claude_valid_tool_item(t) {
			append(&cl_tools, t)
		}
	}
	cl_disallowed := make([dynamic]string, 0, len(raw_cl_disallowed) + 3, context.temp_allocator)
	for t in raw_cl_disallowed {
		if subagent_claude_valid_tool_item(t) && !slice.contains(cl_disallowed[:], t) {
			append(&cl_disallowed, t)
		}
	}
	if eff_mode == "read-only" && len(cl_tools) == 0 {
		for wt in ([3]string{"Edit", "Write", "NotebookEdit"}) {
			if !slice.contains(cl_disallowed[:], wt) {
				append(&cl_disallowed, wt)
			}
		}
	}

	valid_skills := make([dynamic]string, 0, len(fm.skills), context.temp_allocator)
	for sk in fm.skills {
		if subagent_slug_valid(sk) {
			append(&valid_skills, sk)
		}
	}

	b := strings.builder_make(allocator)
	strings.write_string(&b, "---\n")
	strings.write_string(&b, "name: ")
	strings.write_string(&b, m.role)
	strings.write_string(&b, "\ndescription: ")
	subagent_fm_write_scalar(&b, eff_desc)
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
		strings.write_string(&b, strings.join(cl_tools[:], ", ", context.temp_allocator))
	}
	if len(cl_disallowed) > 0 {
		strings.write_string(&b, "\ndisallowedTools: ")
		strings.write_string(&b, strings.join(cl_disallowed[:], ", ", context.temp_allocator))
	}
	if len(valid_skills) > 0 {
		strings.write_string(&b, "\nskills: ")
		strings.write_string(&b, strings.join(valid_skills[:], ", ", context.temp_allocator))
	}
	strings.write_string(&b, "\n---\n")
	strings.write_string(&b, body)
	strings.write_string(&b, "\n\n")
	strings.write_string(&b, m.claude_footer)
	strings.write_byte(&b, '\n')
	return strings.to_string(b)
}

// Deterministic SHA-256 digest (truncated to u64) over the 4 effective Claude subagent
// payloads. Seeding a byte-identical default file or resetting an unmodified file leaves
// this digest unchanged (preventing false Claude Restart bars); actual body customizations
// change it immediately.
@(private = "package")
subagent_profiles_claude_effective_digest :: proc() -> u64 {
	return subagent_export_claude_effective_digest()
}

@(private = "file")
claude_stage_write_all_fd :: proc(fd: posix.FD, bytes: []u8) -> bool {
	written := 0
	for written < len(bytes) {
		n := posix.write(fd, &bytes[written], uint(len(bytes)) - uint(written))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return false
		}
		if n == 0 do return false
		written += int(n)
	}
	return true
}

@(private = "package")
claude_stage_write_file :: proc(path, data: string, exec: bool) -> bool {
	cpath := strings.clone_to_cstring(path, context.temp_allocator)
	mode: posix.mode_t = exec ? {.IRUSR, .IWUSR, .IXUSR, .IRGRP, .IXGRP, .IROTH, .IXOTH} : {.IRUSR, .IWUSR, .IRGRP, .IROTH}
	fd := posix.open(cpath, {.WRONLY, .CREAT, .EXCL, .NOFOLLOW, .CLOEXEC}, mode)
	if fd < 0 do return false
	ok := claude_stage_write_all_fd(fd, transmute([]u8)data)
	posix.close(fd)
	return ok
}

@(private = "package")
claude_stage_mkdir :: proc(path: string) -> bool {
	cpath := strings.clone_to_cstring(path, context.temp_allocator)
	if posix.mkdir(cpath, {.IRUSR, .IWUSR, .IXUSR}) == .OK do return true
	return posix.errno() == .EEXIST
}

@(private = "file")
claude_stage_hash_is_hex16 :: proc(s: string) -> bool {
	if len(s) != 16 do return false
	for i in 0 ..< 16 {
		c := s[i]
		if !((c >= '0' && c <= '9') || (c >= 'a' && c <= 'f')) do return false
	}
	return true
}

@(private = "package")
claude_staged_forget :: proc(tab_id: u64) {
	if tab_id == 0 do return
	sync.lock(&claude_staged_mu)
	defer sync.unlock(&claude_staged_mu)
	if h, ok := claude_staged_tabs[tab_id]; ok {
		delete(h)
		delete_key(&claude_staged_tabs, tab_id)
	}
	if len(claude_staged_tabs) == 0 && claude_staged_tabs != nil {
		delete(claude_staged_tabs)
		claude_staged_tabs = nil
	}
}

@(private = "package")
claude_stage_touch_mtime :: proc(path: string) {
	now_sec := time.now()._nsec / 1_000_000_000
	times := [2]posix.timespec{
		{tv_sec = posix.time_t(now_sec), tv_nsec = 0},
		{tv_sec = posix.time_t(now_sec), tv_nsec = 0},
	}
	_ = posix.utimensat(posix.AT_FDCWD, strings.clone_to_cstring(path, context.temp_allocator), &times, {.SYMLINK_NOFOLLOW})
}

@(private = "package")
claude_staged_gc_locked :: proc(real_stage_root: string, keep: map[string]bool) {
	max_age := claude_staged_gc_max_age_override >= 0 ? claude_staged_gc_max_age_override : CLAUDE_STAGED_GC_MAX_AGE_SECS
	now_sec := time.now()._nsec / 1_000_000_000
	if entries, derr := os.read_all_directory_by_path(real_stage_root, context.temp_allocator); derr == nil {
		for e in entries {
			if e.name == "." || e.name == ".." || strings.has_prefix(e.name, ".tmp-") do continue
			if !claude_stage_hash_is_hex16(e.name) do continue
			if keep[e.name] do continue
			stale := fmt.tprintf("%s/%s", real_stage_root, e.name)
			st: posix.stat_t
			if posix.lstat(strings.clone_to_cstring(stale, context.temp_allocator), &st) != .OK do continue
			if posix.S_ISLNK(st.st_mode) || !posix.S_ISDIR(st.st_mode) do continue
			age := now_sec - i64(st.st_mtim.tv_sec)
			if age < max_age do continue
			skill_remove_tree_nofollow(real_stage_root, stale)
		}
	}
}

@(private = "file")
claude_staged_track_and_gc :: proc(tab_id: u64, cur_hash, real_stage_root: string) {
	keep := make(map[string]bool, 8, context.temp_allocator)
	keep[strings.clone(cur_hash, context.temp_allocator)] = true

	sync.lock(&claude_staged_mu)
	defer sync.unlock(&claude_staged_mu)

	if tab_id != 0 {
		if old, ok := claude_staged_tabs[tab_id]; ok {
			delete(old)
		}
		if claude_staged_tabs == nil {
			claude_staged_tabs = make(map[u64]string)
		}
		claude_staged_tabs[tab_id] = strings.clone(cur_hash)
	}

	stale_ids := make([dynamic]u64, 0, 4, context.temp_allocator)
	for tid, h in claude_staged_tabs {
		if tid == tab_id {
			keep[strings.clone(h, context.temp_allocator)] = true
			continue
		}
		_, tab, _ := find_tab(tid)
		alive := false
		if tab != nil && tab.status == .Running {
			if ct, is_cl := tab.kind.(Claude_Tab); is_cl && claude_kind_harness(ct.harness) == .Claude {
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
		if old, ok := claude_staged_tabs[tid]; ok {
			delete(old)
			delete_key(&claude_staged_tabs, tid)
		}
	}

	claude_staged_gc_locked(real_stage_root, keep)
}

// Always stages an immutable content-addressed Claude Code plugin directory
// `<export_root>/claude-deckhand/<sha256-16>/` combining the bundled plugin assets and all
// enabled Deckhand subagent `agents/<slug>.md` files (built-ins + custom + trusted project-scoped).
// Falls back to `bundled_plugin` only when `export_root == ""` or staging cannot proceed.
claude_staged_plugin_dir :: proc(bundled_plugin: string, tab_id: u64 = 0, allocator := context.temp_allocator, project_cwd := "") -> string {
	if bundled_plugin == "" do return ""
	exp_root := skills_harness_export_root(context.temp_allocator)
	if exp_root == "" {
		return strings.clone(bundled_plugin, allocator)
	}

	bundled_specs := [?]struct {
		rel:      string,
		exec:     bool,
		required: bool,
	} {
		{".claude-plugin/plugin.json", false, true},
		{".claude-plugin/marketplace.json", false, false},
		{"hooks/hooks.json", false, true},
		{"skills/deckhand/SKILL.md", false, true},
		{"bin/deckhand", true, true},
		{"bin/pi-desk", true, true},
	}

	files := make([dynamic]Claude_Staged_File, 0, len(bundled_specs) + len(SUBAGENT_ROLES), context.temp_allocator)
	bclean := strings.trim_right(bundled_plugin, "/")
	for spec in bundled_specs {
		src := fmt.tprintf("%s/%s", bclean, spec.rel)
		raw, rerr := os.read_entire_file(src, context.temp_allocator)
		if rerr != nil {
			if spec.required {
				return strings.clone(bundled_plugin, allocator)
			}
			continue
		}
		append(&files, Claude_Staged_File {
			rel  = spec.rel,
			data = string(raw),
			exec = spec.exec,
		})
	}

	for af in subagent_export_claude_agents(project_cwd, context.temp_allocator) {
		append(&files, Claude_Staged_File {
			rel  = af.rel,
			data = af.data,
			exec = af.exec,
		})
	}

	// Compute deterministic content hash over all staged files.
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
	sha16 := full_hex[:16]

	real_exp, eerr := memory_ensure_dir_nofollow(exp_root)
	if eerr != "" {
		return strings.clone(bundled_plugin, allocator)
	}
	stage_root := fmt.tprintf("%s/claude-deckhand", real_exp)
	real_stage_root, serr := memory_ensure_dir_nofollow(stage_root)
	if serr != "" {
		return strings.clone(bundled_plugin, allocator)
	}

	target_dir := fmt.tprintf("%s/%s", real_stage_root, sha16)
	target_ready := false
	if ok_t, _, _ := subagent_verify_dir_nofollow(target_dir); ok_t {
		if os.exists(fmt.tprintf("%s/.claude-plugin/plugin.json", target_dir)) &&
			os.exists(fmt.tprintf("%s/bin/deckhand", target_dir)) &&
			os.is_dir(fmt.tprintf("%s/agents", target_dir)) {
			all_present := true
			for f in files {
				if !os.is_file(fmt.tprintf("%s/%s", target_dir, f.rel)) {
					all_present = false
					break
				}
			}
			target_ready = all_present
		}
	}

	if target_ready {
		claude_stage_touch_mtime(target_dir)
	} else {
		rnd: [6]u8
		crypto.rand_bytes(rnd[:])
		tmp_dir := fmt.tprintf("%s/.tmp-%d-%s", real_stage_root, int(posix.getpid()), string(hex.encode(rnd[:], context.temp_allocator)))
		ok := claude_stage_mkdir(tmp_dir) &&
			claude_stage_mkdir(fmt.tprintf("%s/.claude-plugin", tmp_dir)) &&
			claude_stage_mkdir(fmt.tprintf("%s/hooks", tmp_dir)) &&
			claude_stage_mkdir(fmt.tprintf("%s/skills", tmp_dir)) &&
			claude_stage_mkdir(fmt.tprintf("%s/skills/deckhand", tmp_dir)) &&
			claude_stage_mkdir(fmt.tprintf("%s/bin", tmp_dir)) &&
			claude_stage_mkdir(fmt.tprintf("%s/agents", tmp_dir))
		if ok {
			for f in files {
				if !claude_stage_write_file(fmt.tprintf("%s/%s", tmp_dir, f.rel), f.data, f.exec) {
					ok = false
					break
				}
			}
		}
		if ok {
			ctmp := strings.clone_to_cstring(tmp_dir, context.temp_allocator)
			ctgt := strings.clone_to_cstring(target_dir, context.temp_allocator)
			if posix.rename(ctmp, ctgt) == 0 {
				target_ready = true
			} else {
				skill_remove_tree_nofollow(real_stage_root, tmp_dir)
				// Another process/tab may have atomically staged the exact same content hash.
				if ok_t, _, _ := subagent_verify_dir_nofollow(target_dir); ok_t &&
					os.exists(fmt.tprintf("%s/.claude-plugin/plugin.json", target_dir)) {
					target_ready = true
				}
			}
		} else {
			skill_remove_tree_nofollow(real_stage_root, tmp_dir)
		}
	}

	if !target_ready {
		return strings.clone(bundled_plugin, allocator)
	}

	// Track live tab's hash and GC expired unreferenced stage directories.
	claude_staged_track_and_gc(tab_id, sha16, real_stage_root)

	return strings.clone(target_dir, allocator)
}
