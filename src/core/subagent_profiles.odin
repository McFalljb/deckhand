package core

// 1-File Subagent Profiles Core, Read-Only Custom Subagent Discovery, and
// Content-Addressed Immutable Claude Code Plugin Staging.
//
// Canonical storage layout:
//   - <notes_root>/instructions/agents/{worker,reviewer,researcher,simplifier}.md
//     (lives under <notes_root>/instructions/, protected from agent/panel/web/hub direct writes
//     by review_is_protected_prompt_path in fs_model.odin)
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

Subagent_Profiles_Get :: struct {
	edit_path: string `cmd:"omit,red=bytes"`,
}

Subagent_Profile_Set :: struct {
	role:            string          `cmd:"red=bytes"`,               // built-in role or existing custom slug [a-z0-9][a-z0-9_-]{0,63}
	scope:           string          `cmd:"omit,red=bytes"`,          // "" | "global" | "project"
	project_cwd:     string          `cmd:"omit,red=bytes"`,          // registered local project path when scope == "project"
	text:            Maybe(string)   `cmd:"omit,red=bytes"`,          // full markdown (frontmatter + body) when editing/seeding
	reset:           bool            `cmd:"omit"`,                    // true = unlink <role>.md to revert to built-in default (or delete custom)
	expected_hash:   string          `cmd:"omit,red=bytes"`,          // optional CAS SHA-256 hex of current raw file
	expected_path:   string          `cmd:"omit,red=bytes"`,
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

Subagent_Profile_Create :: struct {
	slug:        string          `cmd:"red=bytes"`,               // new profile slug [a-z0-9][a-z0-9_-]{0,63}
	template:    string          `cmd:"omit,red=bytes"`,          // "" | "blank" | "worker" | "security-auditor" | "test-writer" | "blender-artist" | "docs-writer" | "migration-worker"
	scope:       string          `cmd:"omit,red=bytes"`,          // "" | "global" | "project"
	project_cwd: string          `cmd:"omit,red=bytes"`,          // registered local project path when scope == "project"
	description: Maybe(string)   `cmd:"omit,red=bytes"`,
	mode:        Maybe(string)   `cmd:"omit,red=bytes"`,
	model:       Maybe(string)   `cmd:"omit,red=bytes"`,
	thinking:    Maybe(string)   `cmd:"omit,red=bytes"`,
	tools:       Maybe([]string) `cmd:"omit,red=items:tools"`,
	skills:      Maybe([]string) `cmd:"omit,red=items:skills"`,
	mcp_servers: Maybe([]string) `cmd:"omit,red=items:servers"`,
	harnesses:   Maybe([]string) `cmd:"omit,red=items:harnesses"`,
	body:        Maybe(string)   `cmd:"omit,red=bytes"`,
}

Subagent_Profile_Clone :: struct {
	source_role:        string `cmd:"red=bytes"`,
	target_slug:        string `cmd:"red=bytes"`,
	scope:              string `cmd:"omit,red=bytes"`, // target scope: "" | "global" | "project"
	project_cwd:        string `cmd:"omit,red=bytes"`, // target project path when scope == "project"
	source_scope:       string `cmd:"omit,red=bytes"`, // optional source scope: "" | "global" | "project"
	source_project_cwd: string `cmd:"omit,red=bytes"`, // optional source project path
}

Subagent_Profile_Delete :: struct {
	role:          string `cmd:"red=bytes"`,
	scope:         string `cmd:"omit,red=bytes"`, // "" | "global" | "project"
	project_cwd:   string `cmd:"omit,red=bytes"`, // registered local project path when scope == "project"
	expected_hash: string `cmd:"omit,red=bytes"`,
}

// Moves a custom profile to <agents dir>/.archived/<slug>.md (archived=true) or back (false).
Subagent_Profile_Archive :: struct {
	role:          string `cmd:"red=bytes"`,
	scope:         string `cmd:"omit,red=bytes"`, // "" | "global" | "project"
	project_cwd:   string `cmd:"omit,red=bytes"`, // registered local project path when scope == "project"
	expected_hash: string `cmd:"omit,red=bytes"`, // optional CAS: SHA-256 hex of the file being moved
	archived:      bool,
}

// Permanently deletes an archived custom profile (<agents dir>/.archived/<slug>.md).
Subagent_Profile_Purge :: struct {
	role:        string `cmd:"red=bytes"`,
	scope:       string `cmd:"omit,red=bytes"`, // "" | "global" | "project"
	project_cwd: string `cmd:"omit,red=bytes"`, // registered local project path when scope == "project"
}

Subagent_Adopt :: struct {
	source_path:    string `cmd:"red=bytes"`,
	slug:           string `cmd:"omit,red=bytes"`,
	archive_native: bool   `cmd:"omit"`,
	scope:          string `cmd:"omit,red=bytes"`, // "" | "global" | "project"
	project_cwd:    string `cmd:"omit,red=bytes"`,
}

Subagents_Adopt_All :: struct {
	archive_native: bool   `cmd:"omit"`,
	scope:          string `cmd:"omit,red=bytes"`, // "" | "global" | "project"
	project_cwd:    string `cmd:"omit,red=bytes"`,
}

// ---- constants & single-source bundled defaults ----

SUBAGENT_PROFILE_MAX_BYTES :: 64 * 1024
SUBAGENT_PROFILE_RAW_READ_CAP :: 128 * 1024
SUBAGENT_CUSTOM_FILES_MAX_PER_ROOT :: 64
SUBAGENT_CUSTOM_FILES_MAX_TOTAL :: 128
SUBAGENT_CUSTOM_READ_CAP :: 64 * 1024
// Archived custom profiles (subagent_profile_archive): <agents dir>/.archived/<slug>.md. Every scan of
// an agents folder (profiles, exports, shadowing, pi's agents.ts) reads only its top-level *.md and
// skips dot names, so an archived profile is never loaded.
SUBAGENT_ARCHIVED_DIR :: ".archived"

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

Subagent_Template_Meta :: struct {
	id:             string,
	title:          string,
	description:    string,
	mode:           string,
	thinking:       string,
	cross_provider: bool,
	tools:          []string,
	skills:         []string,
	mcp_servers:    []string,
	body:           string,
}

@(private = "file")
SUBAGENT_TPL_RO_TOOLS := [3]string{"read", "search", "execute"}
@(private = "file")
SUBAGENT_TPL_WRITER_TOOLS := [4]string{"read", "search", "edit", "execute"}
@(private = "file")
SUBAGENT_TPL_DOCS_TOOLS := [3]string{"read", "search", "edit"}
@(private = "file")
SUBAGENT_TPL_BLENDER_MCP := [1]string{"blender"}

SUBAGENT_TEMPLATES := [7]Subagent_Template_Meta {
	{
		id          = "blank",
		title       = "Blank",
		description = "Minimal starter subagent profile with clean YAML frontmatter.",
		mode        = "writer",
		thinking    = "",
		body        = "Define this subagent's mission, scope boundaries, verification steps, and expected report format.",
	},
	{
		id          = "worker",
		title       = "Implementation Worker",
		description = "Scoped implementation worker in an isolated git worktree with tests and evidence.",
		mode        = "writer",
		thinking    = "medium",
		skills      = SUBAGENT_WORKER_DEFAULT_SKILLS[:],
		body        = SUBAGENT_DEFAULT_WORKER,
	},
	{
		id             = "security-auditor",
		title          = "Security Auditor",
		description    = "Read-only adversarial security auditor checking trust boundaries, injection, symlinks, and auth.",
		mode           = "read-only",
		thinking       = "high",
		cross_provider = true,
		tools          = SUBAGENT_TPL_RO_TOOLS[:],
		body           = "You are a read-only security auditor.\n\nAudit the target change for trust boundary violations, injection vectors (YAML, shell, SQL, prompt), path traversal, symlink races, privilege escalation, and secret leaks.\n\nReport only concrete, evidenced findings with `file:line`, attack scenario, severity (`P0 | P1 | P2`), and minimal remediation.",
	},
	{
		id          = "test-writer",
		title       = "Test Writer",
		description = "Focused test author covering edge cases, regressions, and failure modes.",
		mode        = "writer",
		thinking    = "medium",
		tools       = SUBAGENT_TPL_WRITER_TOOLS[:],
		body        = "You are a focused test writer.\n\nWrite deterministic, surgical tests that reproduce bugs before fixing, exercise boundary conditions, and verify error paths without flaky sleeps or external network calls.\n\nRun the test suite and report exact commands and pass/fail counts.",
	},
	{
		id          = "blender-artist",
		title       = "Blender Artist",
		description = "3D modeling, materials, lighting, and viewport-verified Blender scene specialist.",
		mode        = "writer",
		thinking    = "medium",
		mcp_servers = SUBAGENT_TPL_BLENDER_MCP[:],
		body        = "You are a Blender 3D artist working through the Blender MCP server.\n\nInspect the current scene hierarchy, camera, scale, and lighting before making edits. Build clean geometry and materials, render/capture verification views, and summarize exact scene objects modified.",
	},
	{
		id          = "docs-writer",
		title       = "Docs Writer",
		description = "Technical documentation specialist keeping guides, protocol docs, and examples accurate.",
		mode        = "writer",
		thinking    = "medium",
		tools       = SUBAGENT_TPL_DOCS_TOOLS[:],
		body        = "You are a technical documentation writer.\n\nVerify every command name, flag, file path, and example against the live source code. Keep explanations concise, structured, and free of speculation.",
	},
	{
		id          = "migration-worker",
		title       = "Migration Worker",
		description = "Incremental codemod and refactoring worker verifying compatibility at each step.",
		mode        = "writer",
		thinking    = "high",
		tools       = SUBAGENT_TPL_WRITER_TOOLS[:],
		skills      = SUBAGENT_WORKER_DEFAULT_SKILLS[:],
		body        = "You are an incremental migration worker.\n\nApply schema, API, or codebase migrations in small, verifiable, backward-compatible steps. Preserve public wire compatibility, run type/build/test checks after every step, and report residual migration risks.",
	},
}

Subagent_Shadow_Info :: struct {
	harness:        string,
	account:        string,
	source_path:    string,
	scope_kind:     string,
	pi_native_wins: bool,
	reason:         string, // "shadows_deckhand" | "cross_harness_collision"
}

Subagent_Profile_View :: struct {
	role:             string,
	slug:             string,
	is_builtin:       bool,
	scope_kind:       string, // "global" | "project"
	project_path:     string,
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
	shadowed_by:      []Subagent_Shadow_Info,
	archived_ts:      i64, // an archived profile (agents/.archived/): its file's mtime, unix seconds; 0 = active
}

Subagent_Custom_File :: struct {
	harness:             string,
	name:                string,
	path:                string,
	scope_kind:          string, // "global" | "project"
	project_path:        string,
	account:             string,
	format:              string, // "md" | "toml"
	can_archive:         bool,
	already_in_deckhand: bool,
	shadows:             []Subagent_Shadow_Info,
	bytes:               int,
	lines:               int,
	estimated_tokens:    int,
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

// A subagent profile saved from an editor tab (settings_after_save): its first error, as Settings
// lists them (subagent_lint_raw_frontmatter), in a toast; such a file is not exported to the staged
// harnesses until it is fixed (subagent_export_raw_ok; SUBAGENT_LINT_GATE_TEXT). Its exports follow
// by themselves (staged from the file at each harness start; a running Claude's restart note:
// claude_reload_note_save). False: not a profile.
subagents_after_editor_save :: proc(path: string) -> bool {
	if !strings.has_suffix(path, ".md") do return false
	rp := fs_real(path)
	if rp == "" do return false
	in_global := false
	if adir := subagent_profiles_dir(context.temp_allocator); adir != "" {
		if ra := fs_real(adir); ra != "" && filepath.dir(rp) == ra do in_global = true
	}
	if !in_global && !strings.has_suffix(filepath.dir(rp), "/.deckhand/agents") do return false
	raw, rerr := fsio_read_bytes(rp, {max_bytes = 4 << 20, use_fsnap = false})
	if rerr != .None do return true
	for iss in subagent_lint_raw_frontmatter(string(raw), context.temp_allocator) do if iss.severity == "error" {
		window_toast(fmt.tprintf("%s: %s. %s", filepath.base(rp), iss.message, SUBAGENT_LINT_GATE_TEXT), err = true)
		break
	}
	return true
}

@(private = "package")
subagent_role_meta :: proc(role: string) -> (meta: Subagent_Role_Meta, ok: bool) {
	r := strings.to_lower(strings.trim_space(role), context.temp_allocator)
	for m in SUBAGENT_ROLES {
		if m.role == r do return m, true
	}
	return {}, false
}

// Strips optional leading YAML frontmatter (`--- ... ---`), matching PR 2's stripYamlFrontmatter.
// Leaves ordinary markdown starting with a horizontal rule (`---\n\n...`) untouched by requiring
// either an empty frontmatter block (`---\n---`) or a non-blank first line with at least one `key:` line.
@(private = "package")
subagent_strip_yaml_frontmatter :: proc(text: string) -> string {
	sp := frontmatter_split(text, SUBAGENT_FM_SPLIT_OPTS)
	if sp.closed && (sp.is_empty_block || sp.has_key) {
		return sp.body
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
	r := fsio_read(path, {max_bytes = max_bytes, nofollow = true, allow_cut = true})
	switch r.err {
	case .None:
		if r.size <= 0 do return "", 0, true, ""
		slice_bytes := r.bytes
		if r.cut {
			slice_bytes = subagent_trim_incomplete_utf8(slice_bytes)
		}
		return strings.clone(string(slice_bytes), allocator), r.size, true, ""
	case .Missing:
		if r.errno == .ENOENT do return "", 0, false, ""
		return "", 0, false, fmt.tprintf("cannot open file: %s", posix.strerror(r.errno))
	case .Symlink:
		return "", 0, false, "refused symlink"
	case .Not_Regular:
		return "", 0, false, "path is not a regular file"
	case .Refused, .Uid_Mismatch, .Hard_Linked, .Too_Large, .Changed, .Io_Error:
		if !r.stat_ok && r.errno != .NONE do return "", 0, false, fmt.tprintf("cannot open file: %s", posix.strerror(r.errno))
		if !r.stat_ok do return "", 0, false, "path is not a regular file"
		return "", r.size, false, "cannot read file"
	}
	return "", r.size, false, "cannot read file"
}

// Verifies that `dir` is a non-symlink directory (returning its dev/ino) via lstat + O_NOFOLLOW open.
@(private = "package")
subagent_verify_dir_nofollow :: proc(dir: string) -> (ok: bool, dev: posix.dev_t, ino: posix.ino_t) {
	if dir == "" || strings.index_byte(dir, 0) >= 0 do return false, 0, 0
	if fsnap_reading { // the gather's: the snapshot's lstat (fsnap.odin)
		kind, _, st := path_lstat(dir)
		return kind == .Dir, posix.dev_t(st.dev), posix.ino_t(st.inode)
	}
	cdir := strings.clone_to_cstring(dir, context.temp_allocator)
	lst: posix.stat_t
	if posix.lstat(fio_c(cdir), &lst) != .OK || posix.S_ISLNK(lst.st_mode) || !posix.S_ISDIR(lst.st_mode) {
		return false, 0, 0
	}
	fd := posix.open(fio_c(cdir), {.NOFOLLOW, .DIRECTORY, .CLOEXEC})
	if fd < 0 do return false, 0, 0
	defer posix.close(fd)
	fst: posix.stat_t
	if posix.fstat(fd, &fst) != .OK || !posix.S_ISDIR(fst.st_mode) || fst.st_dev != lst.st_dev || fst.st_ino != lst.st_ino {
		return false, 0, 0
	}
	return true, fst.st_dev, fst.st_ino
}

// Loads one built-in Deckhand subagent role profile (warm reads from library_store).
@(private = "package")
subagent_load_role_profile :: proc(m: Subagent_Role_Meta, allocator := context.temp_allocator) -> Subagent_Profile_View {
	return library_subagent_role_profile(m, allocator)
}

// Disk loader for one built-in Deckhand subagent role profile from `<notes_root>/instructions/agents/<role>.md`.
// Preserves YAML frontmatter and overlays parsed frontmatter fields onto built-in defaults.
@(private = "package")
subagent_load_role_profile_disk :: proc(m: Subagent_Role_Meta, allocator := context.temp_allocator) -> Subagent_Profile_View {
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
	real_notes := library_notes_real_root(notes_root, context.temp_allocator)
	if real_notes == "" || path_kind(real_notes) != .Dir do return view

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

// Loads all custom Deckhand-managed subagent `.md` files (warm reads from library_store).
@(private = "package")
subagent_load_custom_managed_profiles :: proc(allocator := context.temp_allocator, archived := false) -> [dynamic]Subagent_Profile_View {
	return library_subagent_custom_profiles(allocator, archived)
}

// Disk loader for custom Deckhand-managed subagent `.md` files from `<notes_root>/instructions/agents/*.md`
// (excluding the 4 built-in roles, symlinks, hidden files, invalid slugs, and credential files);
// archived: the ones in `agents/.archived/` instead (subagent_profile_archive), with archived_ts.
@(private = "package")
subagent_load_custom_managed_profiles_disk :: proc(allocator := context.temp_allocator, archived := false) -> [dynamic]Subagent_Profile_View {
	out := make([dynamic]Subagent_Profile_View, 0, 4, allocator)
	adir_disp := subagent_profiles_dir(context.temp_allocator)
	notes_root := memory_notes_root_dir(context.temp_allocator)
	if notes_root == "" do return out
	real_notes := library_notes_real_root(notes_root, context.temp_allocator)
	if real_notes == "" || path_kind(real_notes) != .Dir do return out

	idir := fmt.tprintf("%s/instructions", real_notes)
	inst_ok, inst_dev, inst_ino := subagent_verify_dir_nofollow(idir)
	if !inst_ok do return out

	real_adir := fmt.tprintf("%s/agents", idir)
	if archived {
		if ok, _, _ := subagent_verify_dir_nofollow(real_adir); !ok do return out
		real_adir = fmt.tprintf("%s/%s", real_adir, SUBAGENT_ARCHIVED_DIR)
		adir_disp = adir_disp != "" ? fmt.tprintf("%s/%s", adir_disp, SUBAGENT_ARCHIVED_DIR) : ""
	}
	ag_ok, ag_dev, ag_ino := subagent_verify_dir_nofollow(real_adir)
	if !ag_ok do return out

	entries, ok := fsnap_list(real_adir)
	if !ok do return out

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
			archived_ts      = archived ? subagent_file_mtime(file_path) : 0,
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

@(private = "package")
subagent_template_meta :: proc(id: string) -> (meta: Subagent_Template_Meta, ok: bool) {
	t := strings.to_lower(strings.trim_space(id), context.temp_allocator)
	if t == "" do t = "blank"
	for m in SUBAGENT_TEMPLATES {
		if m.id == t do return m, true
	}
	return {}, false
}

// Resolves `project_cwd` strictly against registered local non-temp projects in `state.projects`.
@(private = "package")
subagent_resolve_registered_project :: proc(project_cwd: string, allocator := context.temp_allocator) -> (proj_id: u64, real_cwd: string, ok: bool) {
	raw := strings.trim_right(strings.trim_space(project_cwd), "/")
	if raw == "" do return 0, "", false
	cand_real := strings.trim_right(fs_real(raw), "/")
	for p in state.projects {
		if p.machine != 0 || p.temp || p.cwd == "" do continue
		p_clean := strings.trim_right(p.cwd, "/")
		p_real := strings.trim_right(fs_real(p_clean), "/")
		if p_real == "" || path_kind(p_real) != .Dir || memory_is_symlink_path(p_real) do continue
		if raw == p_clean || raw == p_real || (cand_real != "" && cand_real == p_real) {
			return p.id, strings.clone(p_real, allocator), true
		}
	}
	return 0, "", false
}

// Loads all Deckhand project-scoped subagent `.md` files (warm reads from library_store).
@(private = "package")
subagent_load_project_managed_profiles :: proc(allocator := context.temp_allocator, archived := false, only_workspace := "") -> [dynamic]Subagent_Profile_View {
	return library_subagent_project_profiles(allocator, archived, only_workspace)
}

// Disk loader for one registered local project's `<proj>/.deckhand/agents/*.md` (or `.archived/*.md`).
@(private = "package")
subagent_load_project_managed_profiles_one_disk :: proc(p_cwd: string, allocator := context.temp_allocator, archived := false) -> (real_cwd: string, out: [dynamic]Subagent_Profile_View) {
	out = make([dynamic]Subagent_Profile_View, 0, 4, allocator)
	if path_kind(p_cwd) != .Dir do return "", out
	real_cwd = strings.trim_right(fs_real(p_cwd), "/")
	if real_cwd == "" || memory_is_symlink_path(real_cwd) do return "", out
	real_cwd = strings.clone(real_cwd, allocator)

	dh_dir := fmt.tprintf("%s/.deckhand", real_cwd)
	dh_ok, dh_dev, dh_ino := subagent_verify_dir_nofollow(dh_dir)
	if !dh_ok do return real_cwd, out

	ag_dir := fmt.tprintf("%s/agents", dh_dir)
	if archived {
		if ok, _, _ := subagent_verify_dir_nofollow(ag_dir); !ok do return real_cwd, out
		ag_dir = fmt.tprintf("%s/%s", ag_dir, SUBAGENT_ARCHIVED_DIR)
	}
	ag_ok, ag_dev, ag_ino := subagent_verify_dir_nofollow(ag_dir)
	if !ag_ok do return real_cwd, out

	entries, ok := fsnap_list(ag_dir)
	if !ok do return real_cwd, out

	cand_names := make([dynamic]string, 0, len(entries), context.temp_allocator)
	for e in entries {
		if e.name == "" || strings.has_prefix(e.name, ".") || !strings.has_suffix(e.name, ".md") do continue
		stem := strings.trim_suffix(e.name, ".md")
		if !subagent_slug_valid(stem) do continue
		append(&cand_names, e.name)
	}
	slice.sort(cand_names[:])

	proj_count := 0
	for name in cand_names {
		if proj_count >= SUBAGENT_CUSTOM_FILES_MAX_PER_ROOT do break
		stem := strings.trim_suffix(name, ".md")
		file_path := fmt.tprintf("%s/%s", ag_dir, name)
		if settings_credential_name(file_path) || settings_credential(file_path) do continue
		if memory_is_symlink_path(file_path) || path_has_symlink_ancestor(file_path, stop_at_home = false) do continue

		raw, _, exists, rerr := subagent_read_file_bounded_nofollow(file_path, SUBAGENT_PROFILE_RAW_READ_CAP, context.temp_allocator)
		if rerr != "" || !exists do continue

		dh_ok2, dh_dev2, dh_ino2 := subagent_verify_dir_nofollow(dh_dir)
		ag_ok2, ag_dev2, ag_ino2 := subagent_verify_dir_nofollow(ag_dir)
		if !dh_ok2 || !ag_ok2 || dh_dev2 != dh_dev || dh_ino2 != dh_ino || ag_dev2 != ag_dev || ag_ino2 != ag_ino {
			break
		}

		norm_full := subagent_normalize_raw(raw, allocator)
		fm, _, _ := subagent_parse_md(raw, allocator)
		eff_mode := fm.mode != "" ? fm.mode : "writer"
		slug_copy := strings.clone(stem, allocator)

		append(&out, Subagent_Profile_View {
			archived_ts      = archived ? subagent_file_mtime(file_path) : 0,
			role             = slug_copy,
			slug             = slug_copy,
			is_builtin       = false,
			scope_kind       = "project",
			project_path     = strings.clone(real_cwd, allocator),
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
			path             = strings.clone(file_path, allocator),
			exists           = true,
			customized       = true,
			text             = norm_full,
			default_text     = "",
			hash             = customization_sha256_hex(raw, allocator),
			bytes            = len(norm_full),
			lines            = subagent_line_count(norm_full),
			estimated_tokens = (len(norm_full) + 3) / 4,
		})
		proj_count += 1
	}

	slice.sort_by(out[:], proc(a, b: Subagent_Profile_View) -> bool {
		return a.slug < b.slug
	})
	return real_cwd, out
}

// ---- 5-harness native discovery (global + registered projects) & shadowing detection ----

@(private = "package")
Subagent_Scan_Ext :: enum {
	Markdown,
	Copilot_Md,
	Codex_Toml,
}

SUBAGENT_SCAN_MAX_DEPTH :: 4

@(private = "file")
subagent_is_non_agent_doc :: proc(name: string) -> bool {
	low := strings.to_lower(name, context.temp_allocator)
	switch low {
	case "readme.md", "changelog.md", "license.md", "contributing.md", "agents.md", "claude.md", "gemini.md", "skill.md":
		return true
	}
	return false
}

@(private = "file")
subagent_scan_native_tree :: proc(
	out: ^[dynamic]Subagent_Custom_File,
	seen_dirs: ^map[string]bool,
	root_count: ^int,
	harness, dir, account, scope_kind, project_path: string,
	ext_mode: Subagent_Scan_Ext,
	can_archive_root: bool,
	skip_top_docs: bool,
	depth: int,
	allocator := context.temp_allocator,
) {
	if dir == "" || depth > SUBAGENT_SCAN_MAX_DEPTH do return
	if root_count^ >= SUBAGENT_CUSTOM_FILES_MAX_PER_ROOT || len(out) >= SUBAGENT_CUSTOM_FILES_MAX_TOTAL do return
	if customization_is_agy_profile_path(dir) || customization_is_deckhand_owned_path(dir) do return
	ok_dir, _, _ := subagent_verify_dir_nofollow(dir)
	if !ok_dir do return
	stop_home := scope_kind == "global"
	if path_has_symlink_ancestor(dir, stop_at_home = stop_home) do return

	real_dir := strings.trim_right(fs_real(dir), "/")
	if real_dir == "" do return
	dedup_key := fmt.tprintf("%s:%s:%s", harness, scope_kind, real_dir)
	if seen_dirs[dedup_key] do return
	seen_dirs[strings.clone(dedup_key, context.temp_allocator)] = true

	entries, ok := fsnap_list(dir)
	if !ok do return

	names := make([dynamic]string, 0, len(entries), context.temp_allocator)
	for e in entries {
		if e.name == "" || strings.has_prefix(e.name, ".") do continue
		append(&names, e.name)
	}
	slice.sort(names[:])

	clean_dir := strings.trim_right(dir, "/")
	for ename in names {
		if root_count^ >= SUBAGENT_CUSTOM_FILES_MAX_PER_ROOT || len(out) >= SUBAGENT_CUSTOM_FILES_MAX_TOTAL do break
		full := fmt.tprintf("%s/%s", clean_dir, ename)
		if settings_credential_name(full) || settings_credential(full) do continue
		if memory_is_symlink_path(full) || path_has_symlink_ancestor(full, stop_at_home = stop_home) do continue

		kind, link, _ := path_lstat(full)
		if kind == .Missing || link do continue

		if kind == .Dir {
			if strings.equal_fold(ename, "skills") do continue
			subagent_scan_native_tree(
				out, seen_dirs, root_count,
				harness, full, account, scope_kind, project_path,
				ext_mode, can_archive_root, false, depth + 1, allocator,
			)
			continue
		}
		if kind != .File do continue

		stem := ""
		fmt_tag := "md"
		switch ext_mode {
		case .Markdown:
			if !strings.has_suffix(ename, ".md") || strings.has_suffix(ename, ".chain.md") do continue
			if subagent_is_non_agent_doc(ename) do continue
			stem = strings.trim_suffix(ename, ".md")
		case .Copilot_Md:
			if strings.has_suffix(ename, ".chain.md") do continue
			if strings.has_suffix(ename, ".agent.md") {
				stem = strings.trim_suffix(ename, ".agent.md")
			} else if strings.has_suffix(ename, ".md") {
				if subagent_is_non_agent_doc(ename) do continue
				stem = strings.trim_suffix(ename, ".md")
			} else {
				continue
			}
		case .Codex_Toml:
			if !strings.has_suffix(ename, ".toml") do continue
			stem = strings.trim_suffix(ename, ".toml")
			fmt_tag = "toml"
		}
		if stem == "" do continue

		raw, fsize, exists, rerr := subagent_read_file_bounded_nofollow(full, SUBAGENT_CUSTOM_READ_CAP, context.temp_allocator)
		if rerr != "" || !exists do continue

		bcount := int(max(i64(0), fsize))
		append(out, Subagent_Custom_File {
			harness          = harness,
			name             = strings.clone(stem, allocator),
			path             = strings.clone(full, allocator),
			scope_kind       = scope_kind,
			project_path     = strings.clone(project_path, allocator),
			account          = strings.clone(account != "" ? account : "default", allocator),
			format           = fmt_tag,
			can_archive      = can_archive_root,
			bytes            = bcount,
			lines            = subagent_line_count(raw),
			estimated_tokens = (bcount + 3) / 4,
		})
		root_count^ += 1
	}
}

@(private = "file")
subagent_scan_root :: proc(
	out: ^[dynamic]Subagent_Custom_File,
	seen_dirs: ^map[string]bool,
	harness, dir, account, scope_kind, project_path: string,
	ext_mode: Subagent_Scan_Ext,
	can_archive_root: bool,
	skip_top_docs := false,
	allocator := context.temp_allocator,
) {
	rc := 0
	subagent_scan_native_tree(out, seen_dirs, &rc, harness, dir, account, scope_kind, project_path, ext_mode, can_archive_root, skip_top_docs, 0, allocator)
}

@(private = "package")
subagent_discover_custom_files :: proc(allocator := context.temp_allocator) -> [dynamic]Subagent_Custom_File {
	out := make([dynamic]Subagent_Custom_File, 0, 8, allocator)
	seen := make(map[string]bool, 16, context.temp_allocator)
	home := customization_home_dir(context.temp_allocator)

	// Order matters for deduplication and the global scan cap. Codex stays last.
	order := [len(Harness)]Harness{.Pi, .Claude, .Agy, .Copilot, .Codex}
	for h in order {
		n := harness_spec(h).native
		for root in harness_native_roots(h, home, agents = true) {
			dir := fmt.tprintf("%s/%s", root.dir, n.agents)
			subagent_scan_root(&out, &seen, harness_id(h), dir, root.label, "global", "", n.format, !n.read_only, false, allocator)
		}
		if home != "" && n.shared_root != "" {
			dir := fmt.tprintf("%s/%s", home, n.shared_root)
			subagent_scan_root(&out, &seen, harness_id(h), dir, "default", "global", "", n.format, !n.read_only, true, allocator)
		}
	}

	// ---- Project-scoped native agent roots across registered local projects ----
	seen_projs := make(map[string]bool, 8, context.temp_allocator)
	for p in state.projects {
		if len(out) >= SUBAGENT_CUSTOM_FILES_MAX_TOTAL do break
		if p.machine != 0 || p.temp || p.cwd == "" || show_slow_path(p.cwd) do continue
		if path_kind(p.cwd) != .Dir do continue
		real_cwd := strings.trim_right(fs_real(p.cwd), "/")
		if real_cwd == "" || memory_is_symlink_path(real_cwd) do continue
		if seen_projs[real_cwd] do continue
		seen_projs[strings.clone(real_cwd, context.temp_allocator)] = true

		plbl := p.name != "" ? p.name : filepath.base(real_cwd)
		for h in order {
			n := harness_spec(h).native
			for rel in n.project_agents {
				dir := fmt.tprintf("%s/%s", real_cwd, rel)
				subagent_scan_root(&out, &seen, harness_id(h), dir, plbl, "project", real_cwd, n.format, !n.read_only, false, allocator)
			}
		}
	}

	slice.sort_by(out[:], proc(a, b: Subagent_Custom_File) -> bool {
		if a.harness != b.harness do return a.harness < b.harness
		if a.scope_kind != b.scope_kind do return a.scope_kind < b.scope_kind
		if a.name != b.name do return a.name < b.name
		return a.path < b.path
	})
	return out
}

@(private = "file")
subagent_scope_overlaps :: proc(a_scope, a_proj, b_scope, b_proj: string) -> bool {
	if a_scope == "project" && b_scope == "project" {
		return a_proj == b_proj
	}
	return true
}

@(private = "package")
subagent_attach_shadowing :: proc(
	profiles: []Subagent_Profile_View,
	customs: []Subagent_Custom_File,
	allocator := context.temp_allocator,
) {
	prof_shadows := make([][dynamic]Subagent_Shadow_Info, len(profiles), context.temp_allocator)
	cust_shadows := make([][dynamic]Subagent_Shadow_Info, len(customs), context.temp_allocator)
	for &ps in prof_shadows do ps.allocator = context.temp_allocator
	for &cs in cust_shadows do cs.allocator = context.temp_allocator

	// 1. Managed Deckhand profile vs discovered native agents
	for &p, pi in profiles {
		p_key := strings.to_lower(p.slug, context.temp_allocator)
		for &cf, ci in customs {
			cf_key := strings.to_lower(cf.name, context.temp_allocator)
			if p_key != cf_key do continue
			if !subagent_scope_overlaps(p.scope_kind, p.project_path, cf.scope_kind, cf.project_path) do continue
			cf.already_in_deckhand = true
			if len(p.harnesses) > 0 && !slice.contains(p.harnesses, cf.harness) do continue

			append(&prof_shadows[pi], Subagent_Shadow_Info {
				harness        = cf.harness,
				account        = cf.account,
				source_path    = cf.path,
				scope_kind     = cf.scope_kind,
				pi_native_wins = cf.harness == "pi",
				reason         = "shadows_deckhand",
			})
			append(&cust_shadows[ci], Subagent_Shadow_Info {
				harness        = "deckhand",
				account        = p.scope_kind == "project" ? filepath.base(p.project_path) : "global",
				source_path    = p.path,
				scope_kind     = p.scope_kind,
				pi_native_wins = cf.harness == "pi",
				reason         = "shadows_deckhand",
			})
		}
	}

	// 2. Cross-harness / duplicate collisions among discovered native agents
	for i in 0 ..< len(customs) {
		a := customs[i]
		ak := strings.to_lower(a.name, context.temp_allocator)
		for j in i + 1 ..< len(customs) {
			b := customs[j]
			if ak != strings.to_lower(b.name, context.temp_allocator) do continue
			if !subagent_scope_overlaps(a.scope_kind, a.project_path, b.scope_kind, b.project_path) do continue
			append(&cust_shadows[i], Subagent_Shadow_Info {
				harness        = b.harness,
				account        = b.account,
				source_path    = b.path,
				scope_kind     = b.scope_kind,
				pi_native_wins = false,
				reason         = "cross_harness_collision",
			})
			append(&cust_shadows[j], Subagent_Shadow_Info {
				harness        = a.harness,
				account        = a.account,
				source_path    = a.path,
				scope_kind     = a.scope_kind,
				pi_native_wins = false,
				reason         = "cross_harness_collision",
			})
		}
	}

	for &p, pi in profiles {
		if len(prof_shadows[pi]) > 0 {
			s := make([]Subagent_Shadow_Info, len(prof_shadows[pi]), allocator)
			copy(s, prof_shadows[pi][:])
			p.shadowed_by = s
		}
	}
	for &cf, ci in customs {
		if len(cust_shadows[ci]) > 0 {
			s := make([]Subagent_Shadow_Info, len(cust_shadows[ci]), allocator)
			copy(s, cust_shadows[ci][:])
			cf.shadows = s
		}
	}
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
subagent_write_shadow_array_json :: proc(b: ^strings.Builder, items: []Atlas_Wire_Subagent_Shadow) {
	strings.write_byte(b, '[')
	for sh, idx in items {
		if idx > 0 do strings.write_byte(b, ',')
		strings.write_string(b, `{"harness":`); json_quote(b, sh.harness)
		strings.write_string(b, `,"account":`); json_quote(b, sh.account)
		strings.write_string(b, `,"source_path":`); json_quote(b, sh.source_path)
		strings.write_string(b, `,"scope_kind":`); json_quote(b, sh.scope_kind)
		fmt.sbprintf(b, `,"pi_native_wins":%s,"reason":`, sh.pi_native_wins ? "true" : "false")
		json_quote(b, sh.reason)
		strings.write_byte(b, '}')
	}
	strings.write_byte(b, ']')
}

@(private = "file")
subagent_write_profile_view_json :: proc(b: ^strings.Builder, v: Atlas_Wire_Subagent_Profile) {
	strings.write_string(b, `{"role":`); json_quote(b, v.role)
	strings.write_string(b, `,"slug":`); json_quote(b, v.slug)
	fmt.sbprintf(b, `,"is_builtin":%s,"scope_kind":`, v.is_builtin ? "true" : "false")
	json_quote(b, v.scope_kind)
	strings.write_string(b, `,"project_path":`); json_quote(b, v.project_path)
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
	fmt.sbprintf(b, `,"bytes":%d,"lines":%d,"estimated_tokens":%d,"shadowed_by":`, v.bytes, v.lines, v.estimated_tokens)
	subagent_write_shadow_array_json(b, v.shadowed_by)
	if v.archived_ts > 0 do fmt.sbprintf(b, `,"archived_ts":%d`, v.archived_ts)
	strings.write_byte(b, '}')
}

@(private = "file")
subagent_shadows_to_wire :: proc(items: []Subagent_Shadow_Info, allocator := context.temp_allocator) -> []Atlas_Wire_Subagent_Shadow {
	if len(items) == 0 do return nil
	out := make([]Atlas_Wire_Subagent_Shadow, len(items), allocator)
	for sh, i in items {
		out[i] = {
			harness        = sh.harness,
			account        = sh.account,
			source_path    = sh.source_path,
			scope_kind     = sh.scope_kind,
			pi_native_wins = sh.pi_native_wins,
			reason         = sh.reason,
		}
	}
	return out
}

@(private = "file")
subagent_profiles_to_wire :: proc(items: []Subagent_Profile_View, allocator := context.temp_allocator) -> []Atlas_Wire_Subagent_Profile {
	if len(items) == 0 do return nil
	out := make([]Atlas_Wire_Subagent_Profile, len(items), allocator)
	for v, i in items {
		out[i] = {
			role             = v.role,
			slug             = v.slug,
			is_builtin       = v.is_builtin,
			scope_kind       = v.scope_kind,
			project_path     = v.project_path,
			title            = v.title,
			description      = v.description,
			read_only        = v.read_only,
			mode             = v.mode,
			model            = v.model,
			thinking         = v.thinking,
			fallback_models  = v.fallback_models,
			cross_provider   = v.cross_provider,
			tools            = v.tools,
			exclude_tools    = v.exclude_tools,
			skills           = v.skills,
			mcp_servers      = v.mcp_servers,
			harnesses        = v.harnesses,
			projects         = v.projects,
			async            = v.async,
			timeout_ms       = v.timeout_ms,
			path             = v.path,
			exists           = v.exists,
			customized       = v.customized,
			text             = v.text,
			default_text     = v.default_text,
			hash             = v.hash,
			bytes            = v.bytes,
			lines            = v.lines,
			estimated_tokens = v.estimated_tokens,
			shadowed_by      = subagent_shadows_to_wire(v.shadowed_by, allocator),
			archived_ts      = v.archived_ts,
		}
	}
	return out
}

@(private = "package")
subagent_profiles_collect :: proc(caller: Caller, allocator := context.temp_allocator) -> (out: Atlas_Wire_Subagent_Profiles, err: string) {
	proj_sess, is_proj := memory_caller_project_session(caller)
	scoped := is_proj && proj_sess != nil
	// Unbound .Panel callers (no session) and unbound remote hub control callers
	// receive global-only profiles — never local project prompts or filesystem paths.
	global_only := (is_proj && proj_sess == nil) || (!is_proj && caller_from_hub(caller) && caller.kind != .UI)
	caller_canon := ""
	if scoped {
		sess_scope, sc_err := skills_resolve_caller_scope(
			caller,
			0,
			"project tabs can only inspect subagent profiles for their own project",
			context.temp_allocator,
		)
		if sc_err != "" do return {}, sc_err
		caller_canon = scope_canonical_repo_root(sess_scope.project_root, context.temp_allocator)
	}

	adir := subagent_profiles_dir(allocator)
	custom_managed := subagent_load_custom_managed_profiles(allocator)
	project_managed: [dynamic]Subagent_Profile_View
	if !global_only {
		project_managed = subagent_load_project_managed_profiles(allocator)
	}
	raw_customs := subagent_discover_custom_files(allocator)

	all_profiles := make([dynamic]Subagent_Profile_View, 0, len(SUBAGENT_ROLES) + len(custom_managed) + len(project_managed), context.temp_allocator)
	for m in SUBAGENT_ROLES {
		v := subagent_load_role_profile(m, allocator)
		if scoped || global_only {
			if len(v.projects) > 0 {
				kept_p := make([dynamic]string, 0, len(v.projects), allocator)
				if scoped && caller_canon != "" {
					for sp in v.projects {
						if scope_project_entry_matches(sp, caller_canon) do append(&kept_p, sp)
					}
				}
				v.projects = kept_p[:]
			}
		}
		append(&all_profiles, v)
	}
	// The archived custom profiles (agents/.archived/) go to `archived`, filtered for the caller as
	// the active ones are.
	archived := make([dynamic]Subagent_Profile_View, 0, 4, context.temp_allocator)
	archived_custom := subagent_load_custom_managed_profiles(allocator, archived = true)
	for list, li in ([2][]Subagent_Profile_View{custom_managed[:], archived_custom[:]}) {
		dest := li == 0 ? &all_profiles : &archived
		for cv_in in list {
			cv := cv_in
			if scoped {
				if len(cv.projects) > 0 {
					kept_p := make([dynamic]string, 0, len(cv.projects), allocator)
					if caller_canon != "" {
						for sp in cv.projects {
							if scope_project_entry_matches(sp, caller_canon) do append(&kept_p, sp)
						}
					}
					if len(kept_p) == 0 do continue
					cv.projects = kept_p[:]
				}
			} else if global_only {
				if len(cv.projects) > 0 do continue
			}
			append(dest, cv)
		}
	}
	if !global_only {
		archived_project := subagent_load_project_managed_profiles(allocator, archived = true)
		for list, li in ([2][]Subagent_Profile_View{project_managed[:], archived_project[:]}) {
			dest := li == 0 ? &all_profiles : &archived
			for pv in list {
				if scoped {
					if caller_canon == "" || !scope_project_entry_matches(pv.project_path, caller_canon) do continue
				}
				append(dest, pv)
			}
		}
	}

	customs := make([dynamic]Subagent_Custom_File, 0, len(raw_customs), context.temp_allocator)
	for cf in raw_customs {
		if cf.scope_kind == "project" {
			if global_only do continue
			if scoped {
				if caller_canon == "" || !scope_project_entry_matches(cf.project_path, caller_canon) do continue
			}
		}
		append(&customs, cf)
	}

	// Attach shadowing AFTER caller filtering so shadowed_by never leaks foreign project paths.
	subagent_attach_shadowing(all_profiles[:], customs[:], allocator)

	out.agents_dir = adir
	out.profiles = subagent_profiles_to_wire(all_profiles[:], allocator)
	out.archived = subagent_profiles_to_wire(archived[:], allocator)

	if len(customs) > 0 {
		cf_out := make([]Atlas_Wire_Subagent_Custom_File, len(customs), allocator)
		for cf, i in customs {
			cf_out[i] = {
				harness             = cf.harness,
				name                = cf.name,
				path                = cf.path,
				scope_kind          = cf.scope_kind,
				project_path        = cf.project_path,
				account             = cf.account,
				format              = cf.format,
				can_archive         = cf.can_archive,
				already_in_deckhand = cf.already_in_deckhand,
				shadows             = subagent_shadows_to_wire(cf.shadows, allocator),
				bytes               = cf.bytes,
				lines               = cf.lines,
				estimated_tokens    = cf.estimated_tokens,
			}
		}
		out.custom_files = cf_out
	}

	if len(SUBAGENT_TEMPLATES) > 0 {
		tpls := make([]Atlas_Wire_Subagent_Template, len(SUBAGENT_TEMPLATES), allocator)
		for tpl, i in SUBAGENT_TEMPLATES {
			tpls[i] = {
				id             = tpl.id,
				title          = tpl.title,
				description    = tpl.description,
				mode           = tpl.mode,
				thinking       = tpl.thinking,
				cross_provider = tpl.cross_provider,
				tools          = tpl.tools,
				skills         = tpl.skills,
				mcp_servers    = tpl.mcp_servers,
			}
		}
		out.templates = tpls
	}
	return out, ""
}

// A file's modification time, unix seconds (0: cannot stat it).
@(private = "file")
subagent_file_mtime :: proc(path: string) -> i64 {
	fi, err := os.lstat(fio(path), context.temp_allocator)
	if err != nil do return 0
	return time.time_to_unix(fi.modification_time)
}

subagent_profiles_get_apply :: proc(c: Subagent_Profiles_Get, caller: Caller) -> (Result, bool) {
	if c.edit_path != "" {
		if !memory_is_local_user(caller) do return fail("only the local user can open a profile for editing"), false
		// Resolve only a registered profile. A built-in gets a draft, not a file,
		// until Save; the absent hash protects concurrent first customizations.
		slug, builtin, valid := subagent_profile_normalize_slug(strings.trim_suffix(filepath.base(c.edit_path), ".md"), context.temp_allocator)
		if !valid do return fail("invalid profile"), false
		scope, cwd := "global", ""
		parent := filepath.dir(filepath.dir(c.edit_path))
		if filepath.base(parent) == ".deckhand" {
			scope, cwd = "project", filepath.dir(parent)
		}
		tp, err := subagent_resolve_target_paths(scope, cwd, slug)
		if err != "" do return fail(err), false
		if why := tool_edit_check(tp.abs_path, c.edit_path); why != "" do return fail(why), false
		raw, size, exists, why := subagent_read_file_bounded_nofollow(tp.abs_path, SUBAGENT_PROFILE_RAW_READ_CAP, context.temp_allocator)
		if why != "" do return fail(why), false
		if size > i64(len(raw)) do return fail("Profile exceeds the editing limit"), false
		hash := SUBAGENT_PROFILE_HASH_ABSENT
		if exists do hash = customization_sha256_hex(raw)
		else if builtin && scope == "global" {
			m, _ := subagent_role_meta(slug)
			raw = subagent_default_body_norm(m, context.temp_allocator)
		} else do return fail("Profile no longer available"), false
		b := strings.builder_make(context.temp_allocator)
		strings.write_string(&b, `{"agents_dir":"","profiles":[],"archived":[],"custom_files":[],"templates":[],"edit":{"path":`); json_quote(&b, tp.abs_path)
		strings.write_string(&b, `,"role":`); json_quote(&b, slug)
		strings.write_string(&b, `,"scope":`); json_quote(&b, scope)
		strings.write_string(&b, `,"project_cwd":`); json_quote(&b, tp.project_path)
		if scope == "global" do tool_edit_project_roots(&b)
		// Private, exact-file snapshot. Selecting all in Prompt must not delete
		// the profile's sharing rules or any other frontmatter.
		header: string
		fm, prompt, _ := subagent_parse_md(raw, header = &header)
		if header != "" && !strings.has_suffix(header, "\n") do header = fmt.tprintf("%s\n", header)
		if builtin && scope == "global" {
			m, _ := subagent_role_meta(slug)
			if prompt == "" do prompt = subagent_default_body_norm(m, context.temp_allocator)
			if fm.mode == "" do fm.mode = m.read_only ? "read-only" : "writer"
			if fm.thinking == "" do fm.thinking = m.default_thinking
			if fm.description == "" do fm.description = m.description
			if !fm.has_cross_provider do fm.cross_provider = m.default_cross_provider
			if !fm.has_skills do fm.skills = m.default_skills
		}
		strings.write_string(&b, `,"text":`); json_quote(&b, prompt)
		strings.write_string(&b, `,"frontmatter":`); json_quote(&b, header)
		strings.write_string(&b, `,"description":`); json_quote(&b, fm.description)
		strings.write_string(&b, `,"model":`); json_quote(&b, fm.model)
		strings.write_string(&b, `,"thinking":`); json_quote(&b, fm.thinking)
		strings.write_string(&b, `,"mode":`); json_quote(&b, fm.mode)
		fmt.sbprintf(&b, `,"cross_provider":%v`, fm.cross_provider)
		strings.write_string(&b, `,"harnesses":`); subagent_write_json_str_array(&b, fm.harnesses)
		strings.write_string(&b, `,"projects":`); subagent_write_json_str_array(&b, fm.projects)
		strings.write_string(&b, `,"skills":`); subagent_write_json_str_array(&b, fm.skills)
		strings.write_string(&b, `,"mcp_servers":`); subagent_write_json_str_array(&b, fm.mcp_servers)
		strings.write_string(&b, `,"tools":`); subagent_write_json_str_array(&b, fm.tools)
		strings.write_string(&b, `,"exclude_tools":`); subagent_write_json_str_array(&b, fm.exclude_tools)
		strings.write_string(&b, `,"fallback_models":`); subagent_write_json_str_array(&b, fm.fallback_models)
		strings.write_string(&b, `,"hash":`); json_quote(&b, hash)
		strings.write_string(&b, "}}")
		return {ok = true, data = strings.to_string(b)}, false
	}
	out, err := subagent_profiles_collect(caller, context.temp_allocator)
	if err != "" do return fail(err), false

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"agents_dir":`); json_quote(&b, out.agents_dir)
	strings.write_string(&b, `,"profiles":[`)
	for v, i in out.profiles {
		if i > 0 do strings.write_byte(&b, ',')
		subagent_write_profile_view_json(&b, v)
	}
	strings.write_string(&b, `],"archived":[`)
	for v, i in out.archived {
		if i > 0 do strings.write_byte(&b, ',')
		subagent_write_profile_view_json(&b, v)
	}
	strings.write_string(&b, `],"custom_files":[`)
	for cf, i in out.custom_files {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"harness":`); json_quote(&b, cf.harness)
		strings.write_string(&b, `,"name":`); json_quote(&b, cf.name)
		strings.write_string(&b, `,"path":`); json_quote(&b, cf.path)
		strings.write_string(&b, `,"scope_kind":`); json_quote(&b, cf.scope_kind)
		strings.write_string(&b, `,"project_path":`); json_quote(&b, cf.project_path)
		strings.write_string(&b, `,"account":`); json_quote(&b, cf.account)
		strings.write_string(&b, `,"format":`); json_quote(&b, cf.format)
		fmt.sbprintf(&b, `,"can_archive":%s,"already_in_deckhand":%s,"shadows":`,
			cf.can_archive ? "true" : "false",
			cf.already_in_deckhand ? "true" : "false")
		subagent_write_shadow_array_json(&b, cf.shadows)
		fmt.sbprintf(&b, `,"bytes":%d,"lines":%d,"estimated_tokens":%d}`, cf.bytes, cf.lines, cf.estimated_tokens)
	}
	strings.write_string(&b, `],"templates":[`)
	for tpl, i in out.templates {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"id":`); json_quote(&b, tpl.id)
		strings.write_string(&b, `,"title":`); json_quote(&b, tpl.title)
		strings.write_string(&b, `,"description":`); json_quote(&b, tpl.description)
		strings.write_string(&b, `,"mode":`); json_quote(&b, tpl.mode)
		strings.write_string(&b, `,"thinking":`); json_quote(&b, tpl.thinking)
		fmt.sbprintf(&b, `,"cross_provider":%s,"tools":`, tpl.cross_provider ? "true" : "false")
		subagent_write_json_str_array(&b, tpl.tools)
		strings.write_string(&b, `,"skills":`); subagent_write_json_str_array(&b, tpl.skills)
		strings.write_string(&b, `,"mcp_servers":`); subagent_write_json_str_array(&b, tpl.mcp_servers)
		strings.write_byte(&b, '}')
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
	s := fm_normalize_text(text, strip_nul = true, strip_all_boms = true, normalize_cr = true, allocator = context.temp_allocator)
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
	sp := frontmatter_split(raw, SUBAGENT_FM_SPLIT_OPTS)
	if sp.closed && (sp.is_empty_block || sp.has_key) {
		return sp.header, sp.body, true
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

@(private = "file")
Subagent_Target_Paths :: struct {
	scope_kind:   string, // "global" | "project"
	project_id:   u64,
	project_path: string,
	parent_dir:   string, // <real_notes>/instructions or <real_proj>/.deckhand
	agents_dir:   string, // <parent_dir>/agents
	abs_path:     string, // <agents_dir>/<slug>.md
	ledger_id:    string, // "rule:agents/<slug>.md" or "rule:project:<id>/agents/<slug>.md"
	rel_key:      string, // "agents/<slug>.md" or "project:<id>/agents/<slug>.md"
}

@(private = "file")
subagent_resolve_target_paths :: proc(
	scope_raw, project_cwd, slug: string,
	allocator := context.temp_allocator,
) -> (tp: Subagent_Target_Paths, err: string) {
	sc := strings.to_lower(strings.trim_space(scope_raw), context.temp_allocator)
	if sc == "" do sc = "global"
	if sc != "global" && sc != "project" {
		return {}, "scope must be global or project"
	}

	if sc == "global" {
		notes_root := memory_notes_root_dir(context.temp_allocator)
		if notes_root == "" do return {}, "notes root is not configured"
		real_notes := strings.trim_right(fs_real(notes_root), "/")
		if real_notes == "" || path_kind(real_notes) != .Dir do return {}, "cannot resolve notes root"
		idir := fmt.aprintf("%s/instructions", real_notes, allocator = allocator)
		adir := fmt.aprintf("%s/agents", idir, allocator = allocator)
		abs_path := fmt.aprintf("%s/%s.md", adir, slug, allocator = allocator)
		if memory_is_symlink_path(idir) do return {}, "instructions directory is a symlink"
		if memory_is_symlink_path(adir) do return {}, "agents directory is a symlink"
		if memory_is_symlink_path(abs_path) do return {}, "target subagent profile is a symlink"
		if path_has_symlink_ancestor(abs_path, stop_at_home = false) {
			return {}, "refused symlink in subagent profile path"
		}
		if settings_credential_name(abs_path) do return {}, "credential path refused"
		return Subagent_Target_Paths {
			scope_kind   = "global",
			parent_dir   = idir,
			agents_dir   = adir,
			abs_path     = abs_path,
			ledger_id    = fmt.aprintf("rule:agents/%s.md", slug, allocator = allocator),
			rel_key      = fmt.aprintf("agents/%s.md", slug, allocator = allocator),
		}, ""
	}

	proj_id, real_cwd, pok := subagent_resolve_registered_project(project_cwd, allocator)
	if !pok {
		return {}, "project_cwd must refer to a registered local project"
	}
	dh_dir := fmt.aprintf("%s/.deckhand", real_cwd, allocator = allocator)
	adir := fmt.aprintf("%s/agents", dh_dir, allocator = allocator)
	abs_path := fmt.aprintf("%s/%s.md", adir, slug, allocator = allocator)
	if memory_is_symlink_path(dh_dir) do return {}, ".deckhand directory is a symlink"
	if memory_is_symlink_path(adir) do return {}, "agents directory is a symlink"
	if memory_is_symlink_path(abs_path) do return {}, "target subagent profile is a symlink"
	if path_has_symlink_ancestor(abs_path, stop_at_home = false) {
		return {}, "refused symlink in subagent profile path"
	}
	if settings_credential_name(abs_path) do return {}, "credential path refused"
	return Subagent_Target_Paths {
		scope_kind   = "project",
		project_id   = proj_id,
		project_path = real_cwd,
		parent_dir   = dh_dir,
		agents_dir   = adir,
		abs_path     = abs_path,
		ledger_id    = fmt.aprintf("rule:project:%d/agents/%s.md", proj_id, slug, allocator = allocator),
		rel_key      = fmt.aprintf("project:%d/agents/%s.md", proj_id, slug, allocator = allocator),
	}, ""
}

// Writes a subagent profile atomically (0600, O_NOFOLLOW) and records it in the unified ledger.
// Rolls back on ledger commit failure (fail-closed). Caller must hold `rules_mu`.
@(private = "file")
subagent_commit_profile_locked :: proc(
	tp: Subagent_Target_Paths,
	slug, to_write, prev_raw: string,
	prev_exists: bool,
	why, summary: string,
	who := "user_direct",
) -> (final_path: string, change_id: u64, err: string) {
	real_parent, derr1 := memory_ensure_dir_nofollow(tp.parent_dir)
	if derr1 != "" do return "", 0, derr1
	real_adir, derr2 := memory_ensure_dir_nofollow(fmt.tprintf("%s/agents", real_parent))
	if derr2 != "" do return "", 0, derr2
	final_path = fmt.tprintf("%s/%s.md", real_adir, slug)
	if path_has_symlink_ancestor(final_path, stop_at_home = false) {
		return "", 0, "refused symlink in subagent profile path"
	}

	eff_who := who != "" ? who : "user_direct"
	cid, cerr := rule_commit_file_and_ledger(real_adir, final_path, tp.rel_key, to_write, prev_raw, prev_exists, eff_who, why, summary)
	if cerr != "" do return "", 0, cerr
	return final_path, cid, ""
}

subagent_profile_set_apply :: proc(c: Subagent_Profile_Set, caller: Caller) -> (Result, bool) {
	return subagent_profile_set_apply_ex(c, caller)
}

@(private = "package")
subagent_profile_set_apply_ex :: proc(c: Subagent_Profile_Set, caller: Caller, ledger_who := "user_direct", ledger_why := "") -> (Result, bool) {
	if !memory_is_local_user(caller) {
		return fail("only the local user can modify Deckhand subagent profiles"), false
	}
	slug, is_builtin_role, slug_ok := subagent_profile_normalize_slug(c.role, context.temp_allocator)
	sc := strings.to_lower(strings.trim_space(c.scope), context.temp_allocator)
	if sc == "" do sc = "global"
	is_builtin := (sc == "global") && is_builtin_role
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

	tp, tperr := subagent_resolve_target_paths(sc, c.project_cwd, slug, context.temp_allocator)
	if tperr != "" do return fail(tperr), false

	sync.lock(&rules_mu)
	defer sync.unlock(&rules_mu)

	prev_raw := ""
	prev_exists := false
	if os.is_dir(tp.agents_dir) {
		if ok_i, _, _ := subagent_verify_dir_nofollow(tp.parent_dir); !ok_i {
			return fail("parent directory is not a safe directory"), false
		}
		if ok_a, _, _ := subagent_verify_dir_nofollow(tp.agents_dir); !ok_a {
			return fail("agents directory is not a safe directory"), false
		}
		r, _, ex, rerr := subagent_read_file_bounded_nofollow(tp.abs_path, SUBAGENT_PROFILE_RAW_READ_CAP, context.temp_allocator)
		if rerr != "" do return fail(rerr), false
		prev_raw = r
		prev_exists = ex
	}

	if !is_builtin && !prev_exists {
		return fail("role must be worker, reviewer, researcher, simplifier, or an existing custom profile"), false
	}

	if c.expected_path != "" {
		if c.expected_hash == "" do return fail("a profile snapshot is required"), false
		if why := tool_edit_check(tp.abs_path, c.expected_path); why != "" do return fail(why), false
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
	final_path := tp.abs_path
	final_projects, final_harnesses: []string

	if c.reset {
		if prev_exists {
			diff_s := fmt.tprintf("reset %s to built-in default", tp.rel_key)
			cid, uok, uerr := ledger_record_undoable_removal_internal(tp.ledger_id, .Prompt, tp.abs_path, "user_direct", "user reset subagent profile to built-in default", diff_s, expected_hash = ledger_payload_hash(LEDGER_FILE_DOMAIN, prev_raw, context.temp_allocator))
			if cid != 0 do library_store_invalidate(LIBRARY_PROFILE_SLOTS)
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
			// a key the parser drops (an invalid mode…) would go with the rewrite: a read-only
			// reviewer turned writer; the file is fixed first (Open in editor)
			for iss in subagent_lint_raw_frontmatter(base_raw, context.temp_allocator) do if iss.severity == "error" {
				return fail(fmt.tprintf("Fix %s first: %s", filepath.base(tp.abs_path), iss.message)), false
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
		final_projects, final_harnesses = fm_out.projects, fm_out.harnesses
		body_out_norm := strings.trim_space(body_out)
		is_empty_file := body_out_norm == "" && !has_fm_out

		if is_empty_file {
			if prev_exists {
				diff_s := fmt.tprintf("cleared %s to built-in default", tp.rel_key)
				cid, uok, uerr := ledger_record_undoable_removal_internal(tp.ledger_id, .Prompt, tp.abs_path, "user_direct", "user cleared subagent profile", diff_s, expected_hash = ledger_payload_hash(LEDGER_FILE_DOMAIN, prev_raw, context.temp_allocator))
				if cid != 0 do library_store_invalidate(LIBRARY_PROFILE_SLOTS)
				if !uok {
					return fail(uerr != "" ? uerr : "failed to snapshot subagent profile before removal"), false
				}
				change_id = cid
				memory_sync_trigger()
			}
		} else {
			who := ledger_who != "" ? ledger_who : "user_direct"
			why_s := strings.trim_space(ledger_why)
			if why_s == "" do why_s = who == "user_direct" ? "user edited subagent profile" : "approved subagent profile proposal"
			summary := fmt.tprintf("%s updated %s (%d bytes)", who == "user_direct" ? "user" : who, tp.rel_key, len(to_write))
			fpath, cid, cerr := subagent_commit_profile_locked(tp, slug, to_write, prev_raw, prev_exists, why_s, summary, who)
			if cerr != "" do return fail(cerr), false
			final_path = fpath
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

	if tp.scope_kind == "global" && (prev_customized != final_customized || (final_customized && prev_eff != final_eff)) {
		claude_reload_note_save(final_path)
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"role":`); json_quote(&b, slug)
	strings.write_string(&b, `,"scope_kind":`); json_quote(&b, tp.scope_kind)
	strings.write_string(&b, `,"project_path":`); json_quote(&b, tp.project_path)
	strings.write_string(&b, `,"path":`); json_quote(&b, final_path)
	fmt.sbprintf(&b, `,"exists":%s,"customized":%s,"hash":`, final_exists ? "true" : "false", final_customized ? "true" : "false")
	json_quote(&b, final_hash)
	if c.expected_path != "" && has_text {
		if sc == "global" do tool_edit_project_roots(&b)
		strings.write_string(&b, `,"scope_projects":`); subagent_write_json_str_array(&b, final_projects)
		strings.write_string(&b, `,"scope_harnesses":`); subagent_write_json_str_array(&b, final_harnesses)
	}
	fmt.sbprintf(&b, `,"bytes":%d,"lines":%d,"estimated_tokens":%d,"change_id":%d}`,
		len(final_eff), subagent_line_count(final_eff), (len(final_eff) + 3) / 4, change_id)
	return {ok = true, data = strings.to_string(b)}, false
}

subagent_profile_create_apply :: proc(c: Subagent_Profile_Create, caller: Caller) -> (Result, bool) {
	if !memory_is_local_user(caller) {
		return fail("only the local user can create Deckhand subagent profiles"), false
	}
	slug := strings.to_lower(strings.trim_space(c.slug), context.temp_allocator)
	if !subagent_slug_valid(slug) {
		return fail("slug must match [a-z0-9][a-z0-9_-]{0,63}"), false
	}
	sc := strings.to_lower(strings.trim_space(c.scope), context.temp_allocator)
	if sc == "" do sc = "global"
	if sc == "global" {
		if _, is_bi := subagent_role_meta(slug); is_bi {
			return fail(fmt.tprintf("slug %q is a built-in role; edit it via subagent_profile_set or choose another slug", slug)), false
		}
	}

	tpl, tpl_ok := subagent_template_meta(c.template)
	if !tpl_ok {
		return fail(fmt.tprintf("unknown template %q", c.template)), false
	}

	tp, tperr := subagent_resolve_target_paths(sc, c.project_cwd, slug, context.temp_allocator)
	if tperr != "" do return fail(tperr), false

	fm := Subagent_Frontmatter {
		name               = slug,
		description        = tpl.description,
		mode               = tpl.mode,
		thinking           = tpl.thinking,
		cross_provider     = tpl.cross_provider,
		has_cross_provider = tpl.cross_provider,
		tools              = tpl.tools,
		skills             = tpl.skills,
		has_skills         = len(tpl.skills) > 0,
		mcp_servers        = tpl.mcp_servers,
		has_mcp_servers    = len(tpl.mcp_servers) > 0,
	}
	patch := Subagent_Profile_Set {
		description = c.description,
		mode        = c.mode,
		model       = c.model,
		thinking    = c.thinking,
		tools       = c.tools,
		skills      = c.skills,
		mcp_servers = c.mcp_servers,
		harnesses   = c.harnesses,
	}
	if perr := subagent_apply_fm_patch(&fm, patch, context.temp_allocator); perr != "" {
		return fail(perr), false
	}

	body := strings.trim_space(tpl.body)
	if custom_body, has_body := c.body.?; has_body {
		clean_b, _ := strings.remove_all(custom_body, "\x00", context.temp_allocator)
		body = strings.trim_space(clean_b)
	}
	to_write := subagent_serialize_md(fm, body, context.temp_allocator)
	if len(to_write) > SUBAGENT_PROFILE_MAX_BYTES {
		return fail(fmt.tprintf("subagent profile exceeds %d-byte limit", SUBAGENT_PROFILE_MAX_BYTES)), false
	}

	sync.lock(&rules_mu)
	defer sync.unlock(&rules_mu)

	if os.exists(tp.abs_path) || memory_is_symlink_path(tp.abs_path) {
		return fail(fmt.tprintf("subagent profile %q already exists at %s", slug, tp.abs_path)), false
	}

	summary := fmt.tprintf("user created %s from template %s (%d bytes)", tp.rel_key, tpl.id, len(to_write))
	final_path, change_id, cerr := subagent_commit_profile_locked(tp, slug, to_write, "", false, "user created subagent profile", summary)
	if cerr != "" do return fail(cerr), false

	if tp.scope_kind == "global" {
		claude_reload_note_save(final_path)
	}

	norm_full := subagent_normalize_raw(to_write, context.temp_allocator)
	hash := customization_sha256_hex(to_write, context.temp_allocator)
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"role":`); json_quote(&b, slug)
	strings.write_string(&b, `,"slug":`); json_quote(&b, slug)
	strings.write_string(&b, `,"scope_kind":`); json_quote(&b, tp.scope_kind)
	strings.write_string(&b, `,"project_path":`); json_quote(&b, tp.project_path)
	strings.write_string(&b, `,"path":`); json_quote(&b, final_path)
	strings.write_string(&b, `,"exists":true,"customized":true,"hash":`); json_quote(&b, hash)
	fmt.sbprintf(&b, `,"bytes":%d,"lines":%d,"estimated_tokens":%d,"change_id":%d}`,
		len(norm_full), subagent_line_count(norm_full), (len(norm_full) + 3) / 4, change_id)
	return {ok = true, data = strings.to_string(b)}, false
}

subagent_profile_clone_apply :: proc(c: Subagent_Profile_Clone, caller: Caller) -> (Result, bool) {
	if !memory_is_local_user(caller) {
		return fail("only the local user can clone Deckhand subagent profiles"), false
	}
	src_slug := strings.to_lower(strings.trim_space(c.source_role), context.temp_allocator)
	tgt_slug := strings.to_lower(strings.trim_space(c.target_slug), context.temp_allocator)
	if !subagent_slug_valid(src_slug) {
		return fail("source_role must be a valid role or profile slug"), false
	}
	if !subagent_slug_valid(tgt_slug) {
		return fail("target_slug must match [a-z0-9][a-z0-9_-]{0,63}"), false
	}

	tgt_scope := strings.to_lower(strings.trim_space(c.scope), context.temp_allocator)
	if tgt_scope == "" do tgt_scope = "global"
	if tgt_scope == "global" {
		if _, is_bi := subagent_role_meta(tgt_slug); is_bi {
			return fail(fmt.tprintf("target_slug %q is a built-in role; choose a different slug", tgt_slug)), false
		}
	}

	src_scope := strings.to_lower(strings.trim_space(c.source_scope), context.temp_allocator)
	if src_scope == "" do src_scope = "global"
	src_tp, stperr := subagent_resolve_target_paths(src_scope, c.source_project_cwd, src_slug, context.temp_allocator)
	if stperr != "" do return fail(stperr), false

	tgt_tp, ttperr := subagent_resolve_target_paths(tgt_scope, c.project_cwd, tgt_slug, context.temp_allocator)
	if ttperr != "" do return fail(ttperr), false

	sync.lock(&rules_mu)
	defer sync.unlock(&rules_mu)

	src_raw := ""
	src_exists := false
	if os.is_dir(src_tp.agents_dir) {
		if ok_p, _, _ := subagent_verify_dir_nofollow(src_tp.parent_dir); ok_p {
			if ok_a, _, _ := subagent_verify_dir_nofollow(src_tp.agents_dir); ok_a {
				r, _, ex, rerr := subagent_read_file_bounded_nofollow(src_tp.abs_path, SUBAGENT_PROFILE_RAW_READ_CAP, context.temp_allocator)
				if rerr != "" do return fail(rerr), false
				src_raw = r
				src_exists = ex
			}
		}
	}

	fm: Subagent_Frontmatter
	body := ""
	if src_exists {
		parsed_fm, parsed_body, _ := subagent_parse_md(src_raw, context.temp_allocator)
		fm = parsed_fm
		body = parsed_body
	} else if src_scope == "global" {
		meta, is_bi := subagent_role_meta(src_slug)
		if !is_bi {
			return fail(fmt.tprintf("source subagent profile %q not found", src_slug)), false
		}
		fm = Subagent_Frontmatter {
			description        = meta.description,
			mode               = meta.read_only ? "read-only" : "writer",
			thinking           = meta.default_thinking,
			cross_provider     = meta.default_cross_provider,
			has_cross_provider = meta.default_cross_provider,
			skills             = meta.default_skills,
			has_skills         = len(meta.default_skills) > 0,
			async              = meta.default_async,
			has_async          = meta.default_async,
		}
		body = subagent_default_body_norm(meta, context.temp_allocator)
	} else {
		return fail(fmt.tprintf("source subagent profile %q not found", src_slug)), false
	}

	fm.name = tgt_slug
	to_write := subagent_serialize_md(fm, body, context.temp_allocator)
	if len(to_write) > SUBAGENT_PROFILE_MAX_BYTES {
		return fail(fmt.tprintf("subagent profile exceeds %d-byte limit", SUBAGENT_PROFILE_MAX_BYTES)), false
	}

	if os.exists(tgt_tp.abs_path) || memory_is_symlink_path(tgt_tp.abs_path) {
		return fail(fmt.tprintf("subagent profile %q already exists at %s", tgt_slug, tgt_tp.abs_path)), false
	}

	summary := fmt.tprintf("user cloned %s to %s (%d bytes)", src_slug, tgt_tp.rel_key, len(to_write))
	final_path, change_id, cerr := subagent_commit_profile_locked(tgt_tp, tgt_slug, to_write, "", false, "user cloned subagent profile", summary)
	if cerr != "" do return fail(cerr), false

	if tgt_tp.scope_kind == "global" {
		claude_reload_note_save(final_path)
	}

	norm_full := subagent_normalize_raw(to_write, context.temp_allocator)
	hash := customization_sha256_hex(to_write, context.temp_allocator)
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"role":`); json_quote(&b, tgt_slug)
	strings.write_string(&b, `,"slug":`); json_quote(&b, tgt_slug)
	strings.write_string(&b, `,"source_role":`); json_quote(&b, src_slug)
	strings.write_string(&b, `,"scope_kind":`); json_quote(&b, tgt_tp.scope_kind)
	strings.write_string(&b, `,"project_path":`); json_quote(&b, tgt_tp.project_path)
	strings.write_string(&b, `,"path":`); json_quote(&b, final_path)
	strings.write_string(&b, `,"exists":true,"customized":true,"hash":`); json_quote(&b, hash)
	fmt.sbprintf(&b, `,"bytes":%d,"lines":%d,"estimated_tokens":%d,"change_id":%d}`,
		len(norm_full), subagent_line_count(norm_full), (len(norm_full) + 3) / 4, change_id)
	return {ok = true, data = strings.to_string(b)}, false
}

subagent_profile_delete_apply :: proc(c: Subagent_Profile_Delete, caller: Caller) -> (Result, bool) {
	if !memory_is_local_user(caller) {
		return fail("only the local user can delete Deckhand subagent profiles"), false
	}
	slug := strings.to_lower(strings.trim_space(c.role), context.temp_allocator)
	sc := strings.to_lower(strings.trim_space(c.scope), context.temp_allocator)
	if sc == "" do sc = "global"
	meta, is_bi_role := subagent_role_meta(slug)
	is_builtin := (sc == "global") && is_bi_role
	if !is_builtin && !subagent_slug_valid(slug) {
		return fail("role must be worker, reviewer, researcher, simplifier, or a valid custom profile slug"), false
	}
	if is_builtin do slug = meta.role

	tp, tperr := subagent_resolve_target_paths(sc, c.project_cwd, slug, context.temp_allocator)
	if tperr != "" do return fail(tperr), false

	sync.lock(&rules_mu)
	defer sync.unlock(&rules_mu)

	prev_raw := ""
	prev_exists := false
	if os.is_dir(tp.agents_dir) {
		if ok_p, _, _ := subagent_verify_dir_nofollow(tp.parent_dir); !ok_p {
			return fail("parent directory is not a safe directory"), false
		}
		if ok_a, _, _ := subagent_verify_dir_nofollow(tp.agents_dir); !ok_a {
			return fail("agents directory is not a safe directory"), false
		}
		r, _, ex, rerr := subagent_read_file_bounded_nofollow(tp.abs_path, SUBAGENT_PROFILE_RAW_READ_CAP, context.temp_allocator)
		if rerr != "" do return fail(rerr), false
		prev_raw = r
		prev_exists = ex
	}

	if !prev_exists {
		if !is_builtin {
			return fail(fmt.tprintf("custom subagent profile %q not found", slug)), false
		}
		b := strings.builder_make(context.temp_allocator)
		strings.write_string(&b, `{"role":`); json_quote(&b, slug)
		strings.write_string(&b, `,"scope_kind":`); json_quote(&b, tp.scope_kind)
		strings.write_string(&b, `,"project_path":`); json_quote(&b, tp.project_path)
		strings.write_string(&b, `,"path":`); json_quote(&b, tp.abs_path)
		strings.write_string(&b, `,"deleted":false,"reset_builtin":true,"change_id":0}`)
		return {ok = true, data = strings.to_string(b)}, false
	}

	if c.expected_hash != "" {
		cur_hash := customization_sha256_hex(prev_raw, context.temp_allocator)
		if cur_hash != c.expected_hash {
			return fail("subagent profile changed on disk (expected_hash mismatch)"), false
		}
	}

	why := is_builtin ? "user reset subagent profile to built-in default" : "user deleted custom subagent profile"
	diff_s := is_builtin ? fmt.tprintf("reset %s to built-in default", tp.rel_key) : fmt.tprintf("deleted %s", tp.rel_key)
	cid, uok, uerr := ledger_record_undoable_removal_internal(tp.ledger_id, .Prompt, tp.abs_path, "user_direct", why, diff_s, expected_hash = ledger_payload_hash(LEDGER_FILE_DOMAIN, prev_raw, context.temp_allocator))
	if cid != 0 do library_store_invalidate(LIBRARY_PROFILE_SLOTS)
	if !uok {
		return fail(uerr != "" ? uerr : "failed to snapshot subagent profile before removal"), false
	}
	memory_sync_trigger()
	if tp.scope_kind == "global" {
		claude_reload_note_save(tp.abs_path)
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"role":`); json_quote(&b, slug)
	strings.write_string(&b, `,"scope_kind":`); json_quote(&b, tp.scope_kind)
	strings.write_string(&b, `,"project_path":`); json_quote(&b, tp.project_path)
	strings.write_string(&b, `,"path":`); json_quote(&b, tp.abs_path)
	fmt.sbprintf(&b, `,"deleted":true,"reset_builtin":%s,"change_id":%d}`, is_builtin ? "true" : "false", cid)
	return {ok = true, data = strings.to_string(b)}, false
}

// The archived copy of tp's profile: <agents dir>/.archived and <agents dir>/.archived/<slug>.md.
// Refuses a symlinked or non-directory .archived folder and a symlinked archived file.
@(private = "file")
subagent_archived_paths :: proc(tp: Subagent_Target_Paths, slug: string) -> (dir, path, err: string) {
	dir = fmt.tprintf("%s/%s", tp.agents_dir, SUBAGENT_ARCHIVED_DIR)
	path = fmt.tprintf("%s/%s.md", dir, slug)
	if memory_is_symlink_path(dir) do return "", "", "archived profiles directory is a symlink"
	if os.exists(dir) {
		if ok, _, _ := subagent_verify_dir_nofollow(dir); !ok do return "", "", "archived profiles directory is not a safe directory"
	}
	if memory_is_symlink_path(path) do return "", "", "archived subagent profile is a symlink"
	return dir, path, ""
}

// Resolves a custom profile's paths for archive and purge: a valid slug, never a built-in role's
// global profile (those are reset, not archived), the agents folders checked as safe. Caller holds rules_mu.
@(private = "file")
subagent_custom_target_locked :: proc(role, scope, project_cwd: string) -> (slug: string, tp: Subagent_Target_Paths, arch_dir, arch_path, err: string) {
	slug = strings.to_lower(strings.trim_space(role), context.temp_allocator)
	sc := strings.to_lower(strings.trim_space(scope), context.temp_allocator)
	if sc == "" do sc = "global"
	if !subagent_slug_valid(slug) do return "", {}, "", "", "role must be a valid custom profile slug"
	if _, is_bi := subagent_role_meta(slug); is_bi && sc == "global" {
		return "", {}, "", "", fmt.tprintf("%q is a built-in profile: built-in profiles can't be archived or deleted; use Reset to default", slug)
	}
	tperr: string
	tp, tperr = subagent_resolve_target_paths(sc, project_cwd, slug, context.temp_allocator)
	if tperr != "" do return "", {}, "", "", tperr
	if os.is_dir(tp.parent_dir) {
		if ok, _, _ := subagent_verify_dir_nofollow(tp.parent_dir); !ok do return "", {}, "", "", "parent directory is not a safe directory"
	}
	if os.is_dir(tp.agents_dir) {
		if ok, _, _ := subagent_verify_dir_nofollow(tp.agents_dir); !ok do return "", {}, "", "", "agents directory is not a safe directory"
	}
	arch_dir, arch_path, err = subagent_archived_paths(tp, slug)
	return
}

// archived=true: copies the custom profile to .archived/<slug>.md, then removes the active file
// through the ledger as subagent_profile_delete does (undoable: Undo brings the active profile
// back, and the archived copy stays in Archived). archived=false: writes the archived text back
// as the active profile (a recorded ledger change, not undoable: archive it again) and removes
// the archived copy. Each refuses when the other copy exists.
subagent_profile_archive_apply :: proc(c: Subagent_Profile_Archive, caller: Caller) -> (Result, bool) {
	if !memory_is_local_user(caller) {
		return fail("only the local user can archive Deckhand subagent profiles"), false
	}
	sync.lock(&rules_mu)
	defer sync.unlock(&rules_mu)

	slug, tp, _, arch_path, perr := subagent_custom_target_locked(c.role, c.scope, c.project_cwd)
	if perr != "" do return fail(perr), false
	active_exists := os.exists(tp.abs_path) || memory_is_symlink_path(tp.abs_path)
	arch_exists := os.exists(arch_path)

	changed := false
	defer if changed {
		library_store_invalidate(LIBRARY_PROFILE_SLOTS)
		memory_sync_trigger()
		if tp.scope_kind == "global" do claude_reload_note_save(tp.abs_path)
	}
	if c.archived {
		if !active_exists do return fail(fmt.tprintf("custom subagent profile %q not found", slug)), false
		raw, _, ex, rerr := subagent_read_file_bounded_nofollow(tp.abs_path, SUBAGENT_PROFILE_RAW_READ_CAP, context.temp_allocator)
		if rerr != "" do return fail(rerr), false
		if !ex do return fail(fmt.tprintf("custom subagent profile %q not found", slug)), false
		if c.expected_hash != "" && customization_sha256_hex(raw, context.temp_allocator) != c.expected_hash {
			return fail("subagent profile changed on disk (expected_hash mismatch)"), false
		}
		if arch_exists {
			return fail(fmt.tprintf("an archived profile named %q already exists: restore it or delete it permanently first", slug)), false
		}
		cid, uok, uerr := ledger_record_undoable_removal_internal(tp.ledger_id, .Prompt, tp.abs_path, "user_direct", SUBAGENT_ARCHIVE_WHY, fmt.tprintf("archived %s", tp.rel_key), arch_path, raw)
		if cid != 0 do library_store_invalidate(LIBRARY_PROFILE_SLOTS)
		if !uok do return fail(uerr), false
		changed = true
	} else {
		if !arch_exists do return fail(fmt.tprintf("no archived subagent profile named %q", slug)), false
		raw, _, ex, rerr := subagent_read_file_bounded_nofollow(arch_path, SUBAGENT_PROFILE_RAW_READ_CAP, context.temp_allocator)
		if rerr != "" do return fail(rerr), false
		if !ex do return fail(fmt.tprintf("no archived subagent profile named %q", slug)), false
		if c.expected_hash != "" && customization_sha256_hex(raw, context.temp_allocator) != c.expected_hash {
			return fail("archived subagent profile changed on disk (expected_hash mismatch)"), false
		}
		if active_exists {
			return fail(fmt.tprintf("An active profile named %q exists: delete or rename it, or delete the archived copy permanently", slug)), false
		}
		if len(raw) > SUBAGENT_PROFILE_MAX_BYTES {
			return fail(fmt.tprintf("subagent profile exceeds %d-byte limit", SUBAGENT_PROFILE_MAX_BYTES)), false
		}
		d, err := ledger_begin_admission()
		defer ledger_end_admission()
		if err != "" do return fail(err), false
		if why := ledger_write_refusal(&d, "", fs_real_resolve(arch_path)); why != "" do return fail(why), false
		archive, why := ledger_capture_target(arch_path)
		if why != "" || archive.digest != ledger_payload_hash(LEDGER_FILE_DOMAIN, raw, context.temp_allocator) do return fail("archived profile changed"), false
		plan, perr := ledger_plan_files(&d, []Ledger_File_Edit{{
			root = tp.agents_dir, after = raw,
			item = {id = tp.ledger_id, kind = .Prompt, path = tp.abs_path, who = "user_direct",
			        why = "user restored archived subagent profile", diff_summary = fmt.tprintf("restored %s from archive", tp.rel_key)},
		}})
		if perr != "" do return fail(perr), false
		if err := ledger_execute_files(plan); err != "" do return fail(err), false
		changed = true
		if why := ledger_confirm_target(archive); why != "" || posix.unlink(strings.clone_to_cstring(arch_path, context.temp_allocator)) != .OK {
			return fail(fmt.tprintf("profile %q was restored, but its archived copy could not be removed", slug)), false
		}
	}
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"ok":true,"role":`); json_quote(&b, slug)
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, false
}

// The why of an archive's ledger change: a purge drops the entry only while that is its current change.
SUBAGENT_ARCHIVE_WHY :: "user archived custom subagent profile"

// Deletes an archived custom profile for good; the ledger records it (not undoable).
subagent_profile_purge_apply :: proc(c: Subagent_Profile_Purge, caller: Caller) -> (Result, bool) {
	if !memory_is_local_user(caller) {
		return fail("only the local user can delete Deckhand subagent profiles"), false
	}
	sync.lock(&rules_mu)
	defer sync.unlock(&rules_mu)

	slug, tp, _, arch_path, perr := subagent_custom_target_locked(c.role, c.scope, c.project_cwd)
	if perr != "" do return fail(perr), false
	lst: posix.stat_t
	cpath := strings.clone_to_cstring(arch_path, context.temp_allocator)
	if posix.lstat(cpath, &lst) != .OK do return fail(fmt.tprintf("no archived subagent profile named %q", slug)), false
	if !posix.S_ISREG(lst.st_mode) do return fail("archived subagent profile is not a regular file"), false
	archive, why := adoption_capture(arch_path)
	if why != "" || archive.object.st_ino != lst.st_ino || archive.object.st_dev != lst.st_dev do return fail("archive changed"), false
	{
		d, err := ledger_begin_admission()
		defer ledger_end_admission()
		if err != "" do return fail(err), false
		if why := ledger_write_refusal(&d, tp.ledger_id, fs_real_resolve(arch_path)); why != "" do return fail(why), false
		drop: Ledger_Drop
		if !os.exists(tp.abs_path) && !memory_is_symlink_path(tp.abs_path) {
			drop, err = ledger_plan_drop(&d, tp.ledger_id, .Prompt, tp.abs_path, "user permanently deleted archived subagent profile", fmt.tprintf("deleted archived %s permanently", tp.rel_key), purge = true, only_if_why = SUBAGENT_ARCHIVE_WHY)
			if err != "" do return fail(err), false
		}
		stage := fmt.tprintf("%s.pending-%s", arch_path, rule_gen_id("profile"))
		if err := adoption_move(&archive, stage); err != "" do return fail(err), false
		uncertain := false
		if err := ledger_publish_drop(drop, &uncertain); err != "" {
			if uncertain || adoption_move(&archive, arch_path) != "" do return fail(fmt.tprintf("%s; inspect %s", err, archive.path)), false
			return fail(err), false
		}
		if !adoption_matches(archive) || posix.unlink(strings.clone_to_cstring(stage, context.temp_allocator)) != .OK do return fail(fmt.tprintf("cannot remove archived profile at %s", stage)), false
	}
	library_store_invalidate(LIBRARY_PROFILE_SLOTS)
	memory_sync_trigger()
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"ok":true,"role":`); json_quote(&b, slug)
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, false
}

// ---- reversible native subagent adoption ----

@(private = "file")
subagent_slug_from_name :: proc(name: string, allocator := context.temp_allocator) -> string {
	b := strings.builder_make(allocator)
	prev_dash := false
	for i in 0 ..< len(name) {
		c := name[i]
		if c >= 'A' && c <= 'Z' do c = c - 'A' + 'a'
		is_alnum := (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9')
		if is_alnum {
			if strings.builder_len(b) >= SUBAGENT_SLUG_MAX do break
			strings.write_byte(&b, c)
			prev_dash = false
		} else if (c == '-' || c == '_' || c == ' ' || c == '.') && strings.builder_len(b) > 0 && !prev_dash {
			if strings.builder_len(b) >= SUBAGENT_SLUG_MAX do break
			strings.write_byte(&b, c == '_' ? '_' : '-')
			prev_dash = true
		}
	}
	res := strings.trim_right(strings.to_string(b), "-_")
	return strings.clone(res, allocator)
}

@(private = "package")
subagent_convert_native_to_canonical :: proc(cf: Subagent_Custom_File, raw, target_slug: string, allocator := context.temp_allocator) -> (out: string, err: string) {
	fm: Subagent_Frontmatter
	body := ""
	if cf.format == "toml" {
		tfm, tbody, tok := subagent_parse_codex_toml(raw, context.temp_allocator)
		if !tok {
			return "", "could not parse Codex TOML subagent file"
		}
		fm = tfm
		body = tbody
	} else {
		pfm, pbody, has_fm := subagent_parse_md(raw, context.temp_allocator)
		fm = pfm
		body = pbody
		if has_fm && len(fm.extra_lines) > 0 {
			// Normalize Claude-native `disallowedTools` and `effort` frontmatter keys on adopt.
			kept := make([dynamic]string, 0, len(fm.extra_lines), context.temp_allocator)
			for line in fm.extra_lines {
				lt := strings.trim_space(line)
				colon := strings.index_byte(lt, ':')
				if colon > 0 && strings.index_byte(line, '\n') < 0 {
					k := strings.to_lower(strings.trim_space(lt[:colon]), context.temp_allocator)
					v := strings.trim_space(lt[colon + 1:])
					if k == "disallowedtools" && len(fm.exclude_tools) == 0 {
						dis := fm_parse_inline_list(fm_unquote(v, strip_comments = false, allocator = context.temp_allocator), context.temp_allocator)
						if len(dis) > 0 {
							fm.exclude_tools = dis
							continue
						}
					} else if k == "effort" && fm.thinking == "" {
						ev := strings.to_lower(fm_strip_outer_quotes(v), context.temp_allocator)
						if norm, ok := subagent_thinking_valid(ev); ok && norm != "" {
							fm.thinking = norm
							continue
						}
					}
				}
				append(&kept, line)
			}
			fm.extra_lines = kept[:]
		}
	}

	fm.name = target_slug
	out = subagent_serialize_md(fm, body, allocator)
	if len(out) > SUBAGENT_PROFILE_MAX_BYTES {
		return "", fmt.tprintf("converted subagent profile exceeds %d-byte limit", SUBAGENT_PROFILE_MAX_BYTES)
	}
	return out, ""
}

@(private = "file")
Subagent_Adopt_One_Result :: struct {
	slug:        string,
	source_path: string,
	dest_path:   string,
	scope_kind:  string,
	harness:     string,
	archived:    bool,
	adoption_id: string,
	change_id:   u64,
}

@(private = "file")
Subagent_Adoption :: struct {
	result:  Subagent_Adopt_One_Result,
	source:  Adoption_Object,
	edit:    Ledger_File_Edit,
	plan:    Ledger_File_Plan,
	archive: Adoption_Archive,
	account: string,
}

@(private = "file")
subagent_adopt_prepare_locked :: proc(
	cf: Subagent_Custom_File,
	desired_slug, scope_raw, project_cwd: string,
	archive_native: bool,
) -> (res: Subagent_Adoption, err: string) {
	slug := strings.to_lower(strings.trim_space(desired_slug), context.temp_allocator)
	if slug == "" {
		slug = subagent_slug_from_name(cf.name, context.temp_allocator)
	}
	if !subagent_slug_valid(slug) {
		return {}, fmt.tprintf("cannot derive valid slug from %q; pass an explicit slug", cf.name)
	}

	sc := strings.to_lower(strings.trim_space(scope_raw), context.temp_allocator)
	if sc == "" do sc = "global"
	if sc == "global" {
		if _, is_bi := subagent_role_meta(slug); is_bi {
			return {}, fmt.tprintf("slug %q collides with built-in role; pass a different slug", slug)
		}
	}

	tp, tperr := subagent_resolve_target_paths(sc, project_cwd, slug, context.temp_allocator)
	if tperr != "" do return {}, tperr

	if os.exists(tp.abs_path) || memory_is_symlink_path(tp.abs_path) {
		return {}, fmt.tprintf("subagent profile %q already exists at %s; pass a different slug", slug, tp.abs_path)
	}

	stop_home := cf.scope_kind == "global"
	if customization_is_agy_profile_path(cf.path) || customization_is_deckhand_owned_path(cf.path) {
		return {}, "refused protected source path"
	}
	if settings_credential_name(cf.path) || settings_credential(cf.path) {
		return {}, "credential path refused"
	}
	if memory_is_symlink_path(cf.path) || path_has_symlink_ancestor(cf.path, stop_at_home = stop_home) {
		return {}, "refused symlink source path"
	}
	if archive_native && !cf.can_archive {
		return {}, fmt.tprintf("source %s (%s) is read-only and cannot be archived; adopt copy-only with archive_native=false", cf.path, cf.harness)
	}

	raw, _, exists, rerr := subagent_read_file_bounded_nofollow(cf.path, SUBAGENT_CUSTOM_READ_CAP, context.temp_allocator)
	if rerr != "" || !exists {
		return {}, rerr != "" ? rerr : "source subagent file not found"
	}

	converted, cerr := subagent_convert_native_to_canonical(cf, raw, slug, context.temp_allocator)
	if cerr != "" do return {}, cerr

	source, why := adoption_capture(cf.path)
	if why != "" || source.digest != ledger_payload_hash(LEDGER_FILE_DOMAIN, raw, context.temp_allocator) do return {}, "native subagent changed during preview"
	res.source = source
	res.result = {slug = slug, source_path = cf.path, dest_path = tp.abs_path, scope_kind = tp.scope_kind, harness = cf.harness, archived = archive_native}
	res.account = cf.account != "" ? cf.account : "default"
	res.edit = Ledger_File_Edit{
		root = tp.agents_dir, after = converted,
		item = {id = tp.ledger_id, kind = .Prompt, path = tp.abs_path, who = "user_direct",
		        why = fmt.tprintf("adopted native subagent from %s", cf.path),
		        diff_summary = fmt.tprintf("adopted %s subagent %s -> %s (%d bytes)", cf.harness, cf.name, tp.rel_key, len(converted))},
	}
	return res, ""
}

// A negative count means admission failed before any source was touched.
@(private = "file")
subagent_adopt_selected_locked :: proc(items: []Subagent_Adoption) -> (count: int, err: string) {
	if len(items) == 0 do return 0, ""
	defer if count > 0 {
		library_store_invalidate(LIBRARY_PROFILE_SLOTS + {.Watch_Dirs})
		memory_sync_trigger()
		for it in items[:count] do if it.result.scope_kind == "global" do claude_reload_note_save(it.result.dest_path)
	}
	d, why := ledger_begin_admission()
	defer ledger_end_admission()
	if why != "" do return -1, why
	for &it in items {
		if !adoption_matches(it.source) do return -1, "native subagent changed"
		if why := adoption_preflight(&d, it.result.dest_path); why != "" do return -1, why
		if it.result.archived {
			it.result.adoption_id = rule_gen_id("adopt")
			it.archive, why = adoption_prepare_archive(&d, it.source, Adoption_Manifest{
				id = it.result.adoption_id, kind = "subagent", harness = it.result.harness, account = it.account,
				source_path = it.result.source_path, dest_path = it.result.dest_path,
			})
			if why != "" do return -1, why
		}
		it.plan, why = ledger_plan_files(&d, []Ledger_File_Edit{it.edit})
		if why != "" do return -1, why
	}
	for &it in items {
		if !adoption_matches(it.source) do return count, "native subagent changed"
		if why := adoption_execute_archive(&it.archive); why != "" do return count, why
		if why := ledger_execute_files(it.plan); why != "" do return count, adoption_cancel_archive(&it.archive, why)
		it.result.change_id = it.plan.edit.entries[0].change_id
		count += 1
	}
	return
}

subagent_adopt_apply :: proc(c: Subagent_Adopt, caller: Caller) -> (Result, bool) {
	if !memory_is_local_user(caller) {
		return fail("only the local user can adopt native subagents"), false
	}
	src_in := strings.trim_space(c.source_path)
	if src_in == "" || !strings.has_prefix(src_in, "/") {
		return fail("source_path must be an absolute path to a discovered native subagent"), false
	}
	clean_in, _ := filepath.clean(src_in, context.temp_allocator)
	real_in := fs_real(clean_in)

	customs := subagent_discover_custom_files(context.temp_allocator)
	matched: Subagent_Custom_File
	found := false
	for cf in customs {
		cf_clean, _ := filepath.clean(cf.path, context.temp_allocator)
		cf_real := fs_real(cf_clean)
		if clean_in == cf_clean || (real_in != "" && cf_real != "" && real_in == cf_real) {
			matched = cf
			found = true
			break
		}
	}
	if !found {
		return fail("source_path is not a discovered native subagent file"), false
	}

	sync.lock(&rules_mu)
	defer sync.unlock(&rules_mu)

	item, err := subagent_adopt_prepare_locked(matched, c.slug, c.scope, c.project_cwd, c.archive_native)
	if err != "" do return fail(err), false
	items := []Subagent_Adoption{item}
	if _, why := subagent_adopt_selected_locked(items); why != "" do return fail(why), false
	res := items[0].result

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"slug":`); json_quote(&b, res.slug)
	strings.write_string(&b, `,"harness":`); json_quote(&b, res.harness)
	strings.write_string(&b, `,"scope_kind":`); json_quote(&b, res.scope_kind)
	strings.write_string(&b, `,"source_path":`); json_quote(&b, res.source_path)
	strings.write_string(&b, `,"dest_path":`); json_quote(&b, res.dest_path)
	fmt.sbprintf(&b, `,"archived":%s,"adoption_id":`, res.archived ? "true" : "false")
	json_quote(&b, res.adoption_id)
	fmt.sbprintf(&b, `,"change_id":%d}`, res.change_id)
	return {ok = true, data = strings.to_string(b)}, false
}

@(private = "package")
subagent_test_before_bulk_admission: proc(last: string)

subagents_adopt_all_apply :: proc(c: Subagents_Adopt_All, caller: Caller) -> (Result, bool) {
	if !memory_is_local_user(caller) {
		return fail("only the local user can adopt native subagents"), false
	}
	sc := strings.to_lower(strings.trim_space(c.scope), context.temp_allocator)
	if sc == "" do sc = "global"
	if sc != "global" && sc != "project" {
		return fail("scope must be global or project"), false
	}
	target_proj_real := ""
	if sc == "project" {
		_, rp, pok := subagent_resolve_registered_project(c.project_cwd, context.temp_allocator)
		if !pok {
			return fail("project_cwd must refer to a registered local project"), false
		}
		target_proj_real = rp
	}

	customs := subagent_discover_custom_files(context.temp_allocator)
	adopted := make([dynamic]Subagent_Adopt_One_Result, 0, len(customs), context.temp_allocator)
	Skipped_Item :: struct {
		source_path: string,
		harness:     string,
		name:        string,
		reason:      string,
	}
	skipped := make([dynamic]Skipped_Item, 0, len(customs), context.temp_allocator)
	archived_count := 0

	sync.lock(&rules_mu)
	defer sync.unlock(&rules_mu)

	selected := make([dynamic]Subagent_Adoption, context.temp_allocator)
	reserved := make(map[string]bool, context.temp_allocator)
	for cf in customs {
		if sc == "global" {
			// NEVER silently pull project-scoped native agents into global scope.
			if cf.scope_kind != "global" do continue
		} else {
			// Project-scoped adopt-all ONLY touches native agents belonging to this exact project.
			if cf.scope_kind != "project" || cf.project_path != target_proj_real do continue
		}
		slug := subagent_slug_from_name(cf.name, context.temp_allocator)
		if !subagent_slug_valid(slug) {
			append(&skipped, Skipped_Item{cf.path, cf.harness, cf.name, "invalid_slug"})
			continue
		}
		if sc == "global" {
			if _, is_bi := subagent_role_meta(slug); is_bi {
				append(&skipped, Skipped_Item{cf.path, cf.harness, cf.name, "builtin_collision"})
				continue
			}
		}
		tp, tperr := subagent_resolve_target_paths(sc, c.project_cwd, slug, context.temp_allocator)
		if tperr != "" {
			append(&skipped, Skipped_Item{cf.path, cf.harness, cf.name, tperr})
			continue
		}
		if reserved[tp.abs_path] || os.exists(tp.abs_path) || memory_is_symlink_path(tp.abs_path) {
			append(&skipped, Skipped_Item{cf.path, cf.harness, cf.name, "already_exists"})
			continue
		}
		do_archive := c.archive_native && cf.can_archive
		item, err := subagent_adopt_prepare_locked(cf, slug, sc, c.project_cwd, do_archive)
		if err != "" {
			append(&skipped, Skipped_Item{cf.path, cf.harness, cf.name, err})
			continue
		}
		reserved[tp.abs_path] = true
		append(&selected, item)
	}
	when ODIN_TEST {
		if len(selected) > 0 && subagent_test_before_bulk_admission != nil do subagent_test_before_bulk_admission(selected[len(selected)-1].result.dest_path)
	}
	count, err := subagent_adopt_selected_locked(selected[:])
	if count < 0 do return fail(err), false
	for item in selected[:count] {
		if item.result.archived do archived_count += 1
		append(&adopted, item.result)
	}
	for it, i in selected[count:] {
		r := it.result
		append(&skipped, Skipped_Item{r.source_path, r.harness, r.slug, i == 0 ? err : "not attempted after failure"})
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"adopted":[`)
	for r, i in adopted {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"slug":`); json_quote(&b, r.slug)
		strings.write_string(&b, `,"harness":`); json_quote(&b, r.harness)
		strings.write_string(&b, `,"scope_kind":`); json_quote(&b, r.scope_kind)
		strings.write_string(&b, `,"source_path":`); json_quote(&b, r.source_path)
		strings.write_string(&b, `,"dest_path":`); json_quote(&b, r.dest_path)
		fmt.sbprintf(&b, `,"archived":%s,"adoption_id":`, r.archived ? "true" : "false")
		json_quote(&b, r.adoption_id)
		fmt.sbprintf(&b, `,"change_id":%d}`, r.change_id)
	}
	strings.write_string(&b, `],"skipped":[`)
	for s, i in skipped {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"source_path":`); json_quote(&b, s.source_path)
		strings.write_string(&b, `,"harness":`); json_quote(&b, s.harness)
		strings.write_string(&b, `,"name":`); json_quote(&b, s.name)
		strings.write_string(&b, `,"reason":`); json_quote(&b, s.reason)
		strings.write_byte(&b, '}')
	}
	fmt.sbprintf(&b, `],"adopted_count":%d,"skipped_count":%d,"archived_count":%d}`, len(adopted), len(skipped), archived_count)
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

@(private = "file")
claude_stage_touch_mtime_at :: proc(dir_fd: posix.FD, name: string) {
	if dir_fd < 0 || name == "" do return
	now_sec := time.now()._nsec / 1_000_000_000
	times := [2]posix.timespec{
		{tv_sec = posix.time_t(now_sec), tv_nsec = 0},
		{tv_sec = posix.time_t(now_sec), tv_nsec = 0},
	}
	_ = posix.utimensat(dir_fd, strings.clone_to_cstring(name, context.temp_allocator), &times, {.SYMLINK_NOFOLLOW})
}

@(private = "file")
claude_stage_mkdirat_excl :: proc(pfd: posix.FD, name: string) -> bool {
	if pfd < 0 || name == "" || name == "." || name == ".." || strings.contains_any(name, "/\\") do return false
	return posix.mkdirat(pfd, fio_c(strings.clone_to_cstring(name, context.temp_allocator)), {.IRUSR, .IWUSR, .IXUSR}) == .OK
}

@(private = "file")
claude_stage_open_rel_dir :: proc(root_fd: posix.FD, rel_dir: string) -> posix.FD {
	if root_fd < 0 do return -1
	cur := posix.dup(root_fd)
	if cur < 0 do return -1
	if rel_dir == "" || rel_dir == "." do return cur
	for seg in strings.split(rel_dir, "/", context.temp_allocator) {
		if seg == "" || seg == "." || seg == ".." {
			posix.close(cur)
			return -1
		}
		next := posix.openat(cur, fio_c(strings.clone_to_cstring(seg, context.temp_allocator)), {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
		posix.close(cur)
		if next < 0 do return -1
		st: posix.stat_t
		if posix.fstat(next, &st) != .OK || !posix.S_ISDIR(st.st_mode) {
			posix.close(next)
			return -1
		}
		cur = next
	}
	return cur
}

@(private = "file")
claude_stage_write_file_at :: proc(root_fd: posix.FD, rel, data: string, exec: bool) -> bool {
	rel_dir := filepath.dir(rel)
	base := filepath.base(rel)
	if base == "" || base == "." || base == ".." || strings.contains_any(base, "/\\") do return false
	pfd := claude_stage_open_rel_dir(root_fd, rel_dir)
	if pfd < 0 do return false
	defer posix.close(pfd)
	mode: posix.mode_t = exec ? {.IRUSR, .IWUSR, .IXUSR, .IRGRP, .IXGRP, .IROTH, .IXOTH} : {.IRUSR, .IWUSR, .IRGRP, .IROTH}
	fd := posix.openat(pfd, fio_c(strings.clone_to_cstring(base, context.temp_allocator)), {.WRONLY, .CREAT, .EXCL, .NOFOLLOW, .CLOEXEC}, mode)
	if fd < 0 do return false
	ok := claude_stage_write_all_fd(fd, transmute([]u8)data)
	posix.close(fd)
	return ok
}

@(private = "package")
claude_staged_gc_fd_locked :: proc(stage_root_fd: posix.FD, keep: map[string]bool) {
	if stage_root_fd < 0 do return
	max_age := claude_staged_gc_max_age_override >= 0 ? claude_staged_gc_max_age_override : CLAUDE_STAGED_GC_MAX_AGE_SECS
	now_sec := time.now()._nsec / 1_000_000_000
	list_fd := posix.dup(stage_root_fd)
	if list_fd < 0 do return
	dp := posix.fdopendir(list_fd)
	if dp == nil {
		posix.close(list_fd)
		return
	}
	names := make([dynamic]string, 0, 16, context.temp_allocator)
	for {
		ent := posix.readdir(dp)
		if ent == nil do break
		nm := strings.clone_from_cstring(cstring(&ent.d_name[0]), context.temp_allocator)
		if nm == "." || nm == ".." || strings.has_prefix(nm, ".tmp-") do continue
		if !claude_stage_hash_is_hex16(nm) do continue
		if keep[nm] do continue
		append(&names, nm)
	}
	posix.closedir(dp)
	for nm in names {
		st: posix.stat_t
		if posix.fstatat(stage_root_fd, fio_c(strings.clone_to_cstring(nm, context.temp_allocator)), &st, {.SYMLINK_NOFOLLOW}) != .OK do continue
		if posix.S_ISLNK(st.st_mode) || !posix.S_ISDIR(st.st_mode) do continue
		age := now_sec - i64(st.st_mtim.tv_sec)
		if age < max_age do continue
		remove_entry_at(stage_root_fd, nm)
	}
}

@(private = "package")
claude_staged_gc_locked :: proc(real_stage_root: string, keep: map[string]bool) {
	root_fd, _, ok := open_verified_dir_fd(real_stage_root)
	if !ok do return
	defer posix.close(root_fd)
	claude_staged_gc_fd_locked(root_fd, keep)
}

@(private = "file")
claude_staged_track_and_gc :: proc(tab_id: u64, cur_hash: string, stage_root_fd: posix.FD) {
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
			if ct, is_cl := tab.kind.(Agent_Tab); is_cl && agent_tab_harness(ct.harness) == .Claude {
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

	claude_staged_gc_fd_locked(stage_root_fd, keep)
}

// Verifies strictly relative to `stage_root_fd` that child directory `name` is a non-symlink
// tree inside `real_stage_root`, with non-symlink required subdirectories (including `commands/`
// when `has_commands`, and absent when `!has_commands`), exact `commands/` entry count, and
// every expected file present as a non-symlink regular file with exact content.
@(private = "file")
claude_staged_dir_verified :: proc(stage_root_fd: posix.FD, real_stage_root, name: string, files: []Claude_Staged_File, has_commands: bool) -> bool {
	if stage_root_fd < 0 || name == "" || name == "." || name == ".." || strings.contains_any(name, "/\\") do return false
	tfd := posix.openat(stage_root_fd, fio_c(strings.clone_to_cstring(name, context.temp_allocator)), {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if tfd < 0 do return false
	defer posix.close(tfd)
	tst: posix.stat_t
	if posix.fstat(tfd, &tst) != .OK || !posix.S_ISDIR(tst.st_mode) do return false
	expected_target := fmt.tprintf("%s/%s", real_stage_root, name)
	real_target := strings.trim_right(fd_real_path(tfd), "/")
	if real_target == "" || real_target != expected_target || !within(real_target, real_stage_root) do return false

	req_dirs := [?]string{".claude-plugin", "hooks", "skills", "skills/deckhand", "bin", "agents"}
	for rel_d in req_dirs {
		dfd := claude_stage_open_rel_dir(tfd, rel_d)
		if dfd < 0 do return false
		posix.close(dfd)
	}

	expected_cmds := 0
	for f in files do if strings.has_prefix(f.rel, "commands/") do expected_cmds += 1
	if has_commands {
		cfd := posix.openat(tfd, fio_c("commands"), {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
		if cfd < 0 do return false
		cst: posix.stat_t
		if posix.fstat(cfd, &cst) != .OK || !posix.S_ISDIR(cst.st_mode) {
			posix.close(cfd)
			return false
		}
		dp := posix.fdopendir(cfd)
		if dp == nil {
			posix.close(cfd)
			return false
		}
		actual_cmds := 0
		for {
			ent := posix.readdir(dp)
			if ent == nil do break
			nm := strings.clone_from_cstring(cstring(&ent.d_name[0]), context.temp_allocator)
			if nm == "." || nm == ".." do continue
			actual_cmds += 1
		}
		posix.closedir(dp)
		if actual_cmds != expected_cmds do return false
	} else {
		cst: posix.stat_t
		if posix.fstatat(tfd, fio_c("commands"), &cst, {.SYMLINK_NOFOLLOW}) == .OK || posix.errno() != .ENOENT do return false
	}

	for f in files {
		rel_dir := filepath.dir(f.rel)
		base := filepath.base(f.rel)
		pfd := claude_stage_open_rel_dir(tfd, rel_dir)
		if pfd < 0 do return false
		r := fsio_read_at(pfd, base, {
			max_bytes       = max(len(f.data), 1),
			allow_cut       = false,
			nofollow        = true,
			resolve_real    = true,
			check_hardlinks = true,
			use_fsnap       = false,
		}, context.temp_allocator)
		posix.close(pfd)
		full := fmt.tprintf("%s/%s", real_target, f.rel)
		if r.err != .None || r.cut || r.real != full || string(r.bytes) != f.data do return false
	}
	return true
}

// Always stages an immutable content-addressed Claude Code plugin directory
// `<export_root>/claude-deckhand/<sha256-16>/` combining the bundled plugin assets and all
// enabled Deckhand subagent `agents/<slug>.md` files (built-ins + custom + trusted project-scoped)
// and active managed library/project prompt `commands/<name>.md` files.
// Publishes atomically via rename_exclusive_at without ever repairing or removing an occupied
// destination; if the content-hash name is occupied by an invalid directory/file/symlink, publishes
// under a fresh random 16-hex basename instead. Falls back to `bundled_plugin` on fatal errors.
claude_staged_plugin_dir :: proc(bundled_plugin: string, tab_id: u64 = 0, allocator := context.temp_allocator, project_cwd := "", tools: ^Catalog_Launch = nil) -> string {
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
		raw, rerr := fsio_read_bytes(src, {max_bytes = 4 << 20, use_fsnap = false})
		if rerr != .None {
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

	for af in subagent_export_claude_agents(project_cwd, context.temp_allocator, tools) {
		append(&files, Claude_Staged_File {
			rel  = af.rel,
			data = af.data,
			exec = af.exec,
		})
	}
	prompt_cmds := prompts_export_claude_commands(project_cwd, context.temp_allocator, tools)
	has_commands := len(prompt_cmds) > 0
	for pf in prompt_cmds {
		append(&files, Claude_Staged_File {
			rel  = pf.rel,
			data = pf.data,
			exec = pf.exec,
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
	stage_root_fd, verified_stage_root, stage_ok := open_verified_dir_fd(real_stage_root)
	if !stage_ok {
		return strings.clone(bundled_plugin, allocator)
	}
	defer posix.close(stage_root_fd)

	published_name := sha16
	target_ready := claude_staged_dir_verified(stage_root_fd, verified_stage_root, sha16, files[:], has_commands)

	if target_ready {
		claude_stage_touch_mtime_at(stage_root_fd, sha16)
	} else {
		rnd: [6]u8
		crypto.rand_bytes(rnd[:])
		tmp_name := fmt.tprintf(".tmp-%d-%s", int(posix.getpid()), string(hex.encode(rnd[:], context.temp_allocator)))
		ok := claude_stage_mkdirat_excl(stage_root_fd, tmp_name)
		if ok {
			tmp_fd := posix.openat(stage_root_fd, fio_c(strings.clone_to_cstring(tmp_name, context.temp_allocator)), {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
			if tmp_fd < 0 {
				ok = false
			} else {
				ok = claude_stage_mkdirat_excl(tmp_fd, ".claude-plugin") &&
					claude_stage_mkdirat_excl(tmp_fd, "hooks") &&
					claude_stage_mkdirat_excl(tmp_fd, "skills") &&
					claude_stage_mkdirat_excl(tmp_fd, "bin") &&
					claude_stage_mkdirat_excl(tmp_fd, "agents") &&
					(!has_commands || claude_stage_mkdirat_excl(tmp_fd, "commands"))
				if ok {
					skills_fd := posix.openat(tmp_fd, fio_c("skills"), {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
					if skills_fd < 0 {
						ok = false
					} else {
						ok = claude_stage_mkdirat_excl(skills_fd, "deckhand")
						posix.close(skills_fd)
					}
				}
				if ok {
					for f in files {
						if !claude_stage_write_file_at(tmp_fd, f.rel, f.data, f.exec) {
							ok = false
							break
						}
					}
				}
				posix.close(tmp_fd)
			}
		}
		if ok {
			ctmp := strings.clone_to_cstring(tmp_name, context.temp_allocator)
			csha := strings.clone_to_cstring(sha16, context.temp_allocator)
			if rename_exclusive_at(stage_root_fd, ctmp, csha) == .Ok {
				if claude_staged_dir_verified(stage_root_fd, verified_stage_root, sha16, files[:], has_commands) {
					published_name = sha16
					target_ready = true
				}
			} else if claude_staged_dir_verified(stage_root_fd, verified_stage_root, sha16, files[:], has_commands) {
				// Another process/tab atomically published a verified stage at sha16; discard our temp and reuse it.
				remove_entry_at(stage_root_fd, tmp_name)
				claude_stage_touch_mtime_at(stage_root_fd, sha16)
				published_name = sha16
				target_ready = true
			} else {
				// Occupied sha16 is invalid/compromised: never unlink or repair it during publication.
				// Publish our clean private temp stage under a fresh random 16-hex basename instead.
				for _ in 0 ..< 4 {
					alt_rnd: [8]u8
					crypto.rand_bytes(alt_rnd[:])
					alt_name := string(hex.encode(alt_rnd[:], context.temp_allocator))
					if alt_name == sha16 do continue
					calt := strings.clone_to_cstring(alt_name, context.temp_allocator)
					if rename_exclusive_at(stage_root_fd, ctmp, calt) == .Ok {
						if claude_staged_dir_verified(stage_root_fd, verified_stage_root, alt_name, files[:], has_commands) {
							published_name = alt_name
							target_ready = true
						}
						break
					}
				}
				if !target_ready {
					remove_entry_at(stage_root_fd, tmp_name)
				}
			}
		} else {
			remove_entry_at(stage_root_fd, tmp_name)
		}
	}

	if !target_ready {
		return strings.clone(bundled_plugin, allocator)
	}

	// Track live tab's published basename and GC expired unreferenced stage directories.
	claude_staged_track_and_gc(tab_id, published_name, stage_root_fd)

	return fmt.aprintf("%s/%s", verified_stage_root, published_name, allocator = allocator)
}

@(private = "package")
rule_commit_file_and_ledger :: proc(
	base_dir, abs_path, rel_key, next_raw, prev_raw: string,
	prev_exists: bool,
	who, why, summary: string,
) -> (cid: u64, err: string) {
	lid := fmt.tprintf("rule:%s", rel_key)

	cid, err = ledger_commit_files([]Ledger_File_Edit{{
		root = base_dir, before = prev_raw, after = next_raw, exists = prev_exists,
		baseline_why = "initial pre-write instruction snapshot",
		item = {id = lid, kind = .Prompt, path = abs_path, who = who, why = why, diff_summary = summary},
	}})
	if err != "" do return 0, err

	library_store_invalidate(LIBRARY_PROFILE_SLOTS + {.Watch_Dirs})
	memory_sync_trigger()
	return cid, ""
}
