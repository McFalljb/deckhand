package core

// Atlas A4 shared Deckhand-owned skills folder, no-model skill linter, graduation,
// per-skill privacy-safe usage events, cross-harness serving, and prompt-time recall.
//
// Storage layout:
//   - Skills:       <notes_root>/skills/<slug>/SKILL.md  (0600, O_NOFOLLOW, atomic rename)
//   - Usage log:    <data_dir>/metrics/skill-usage.jsonl (0600, O_NOFOLLOW, append-only, NO prompt text)
//   - Usage stats:  <data_dir>/metrics/skill-stats.json  (0600, O_NOFOLLOW, atomic; keeps SKILL.md hash-clean in ledger)
//   - Harness sync: <data_dir>/harness-skills/{pi,claude,codex}/<slug>/SKILL.md (active skills only; never overwrites user skills)

import "base:runtime"
import "core:crypto/sha2"
import "core:encoding/hex"
import "core:encoding/json"
import "core:fmt"
import "core:math"
import "core:mem/virtual"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:time"
import "core:unicode"
import "core:unicode/utf8"
import jg "../jsonguard"
import sq "../sqlite"

// ---- commands ----

Skill_List :: struct {
	status: string `cmd:"omit"`, // "", "draft", "active", "stale", "archived"
}

Skill_Write :: struct {
	op:               string,                       // "add", "update", "archive"
	name:             string,                       // strict slug [a-z0-9][a-z0-9_-]{0,63}
	description:      string `cmd:"omit,red=bytes"`,
	body:             string `cmd:"omit,red=bytes"`,
	expected_version: int    `cmd:"omit,nonneg"`,   // CAS version for update/archive
	evidence:         string `cmd:"omit,red=bytes"`,
	locked:           bool   `cmd:"omit"`,
	unlock:           bool   `cmd:"omit"`,
	why:              string `cmd:"omit,red=bytes"`,
	scope_projects:   string `cmd:"omit,red=bytes"`,
	scope_harnesses:  string `cmd:"omit"`,
	scope_models:     string `cmd:"omit"`,
}

Skill_Lint :: struct {
	content: string `cmd:"red=bytes"`,
}

Skill_Graduate :: struct {
	name:             string,
	expected_version: int    `cmd:"omit,nonneg"`,
	pinned:           bool   `cmd:"omit"`,
	why:              string `cmd:"omit,red=bytes"`,
}

Skill_Record_Use :: struct {
	name:           string,
	version:        int    `cmd:"omit,nonneg"`,
	trigger:        string,                     // "agent" | "user"
	harness:        string,                     // "pi" | "claude" | "codex"
	cost_delta_usd: f64    `cmd:"omit"`,        // non-negative USD delta
}

Memory_Recall :: struct {
	prompt:     string `cmd:"red=len"`,
	project_id: u64    `cmd:"omit"`,
	limit:      int    `cmd:"omit,nonneg"`,
	model:      string `cmd:"omit"`,
	harness:    string `cmd:"omit"`,
	trigger:    string `cmd:"omit"`,
}

// ---- constants & runtime state ----

SKILL_NAME_MAX :: 64
SKILL_BODY_MAX :: 32 * 1024
SKILL_DESC_MAX :: 512
SKILL_EVIDENCE_MAX :: 512
SKILL_DAILY_AGENT_WRITE_CAP :: 20
SKILL_GRADUATE_MIN_USES :: 3
MEMORY_RECALL_DEFAULT_LIMIT :: 3
MEMORY_RECALL_MAX_LIMIT :: 5
MEMORY_RECALL_MAX_CHARS :: 600
MEMORY_RECALL_SNIPPET_MAX_CHARS :: 180

// Overridable in tests.
skill_daily_agent_cap := SKILL_DAILY_AGENT_WRITE_CAP

@(private = "package")
skills_mu: sync.Mutex

// ---- data structures ----

Skill_Meta :: struct {
	name:                    string,
	description:             string,
	version:                 int,
	created_by:              string, // "user" | "agent"
	status:                  string, // "draft" | "active" | "stale" | "archived"
	locked:                  bool,
	pinned:                  bool,
	usage_count:             int,
	last_used_ts:            i64,
	evidence:                string,
	allow_atlas_patches:     bool,
	allow_atlas_patches_set: bool,
	scope:                   Artifact_Scope,
	extra_frontmatter:       [dynamic]string,
}

Skill_Stat :: struct {
	usage_count:       int,
	last_used_ts:      i64,
	first_seen_ts:     i64,
	draft_hash:        string, // exact SKILL.md ledger digest for all per-version facts
	graduated_version: int,
	version_uses:      int,
	last_version:      int,
}

Skill_Record :: struct {
	meta:             Skill_Meta,
	effective_status: string, // drafts must have graduated on this exact file
	always_listed:    bool,
	first_seen_ts:    i64,
	rel_path:         string, // skills/<slug>/SKILL.md
	abs_path:         string,
	body:             string,
	body_hash:        string, // SHA-256 hex of trimmed body
	problem:          string, // skill_file_problem: why it is not exported ("" when none)
}

// A SKILL.md with a problem (skill_file_problem), for Settings: name is its folder's.
Skill_Problem :: struct {
	name:    string,
	path:    string,
	message: string,
}

// ---- validation & paths ----

skill_name_ok :: proc(s: string) -> bool {
	if len(s) == 0 || len(s) > SKILL_NAME_MAX do return false
	for i in 0 ..< len(s) {
		c := s[i]
		is_alnum := (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9')
		if i == 0 {
			if !is_alnum do return false
		} else {
			if !is_alnum && c != '_' && c != '-' do return false
		}
	}
	return true
}

@(private = "file")
skill_status_ok :: proc(s: string) -> bool {
	switch s {
	case "draft", "active", "stale", "archived":
		return true
	}
	return false
}

@(private = "package")
skills_store_dir :: proc(allocator := context.temp_allocator) -> string {
	main_root := state.settings.home_dir
	if main_root == "" do main_root = notes_root()
	if main_root == "" do return ""
	trimmed := strings.trim_right(main_root, "/")
	return fmt.aprintf("%s/skills", trimmed, allocator = allocator)
}

// A Deckhand skill's SKILL.md, absolute (skill_write's reply has it relative: skills/<name>/SKILL.md).
// "": no notes folder.
skill_file_path :: proc(name: string, allocator := context.temp_allocator) -> string {
	dir := skills_store_dir(context.temp_allocator)
	if dir == "" do return ""
	return fmt.aprintf("%s/%s/SKILL.md", dir, name, allocator = allocator)
}

@(private = "package")
skills_data_base_dir :: proc(allocator := context.temp_allocator) -> string {
	if home_root != "" do return strings.trim_right(home_root, "/")
	d := data_dir(allocator)
	if d == "" do return ""
	return strings.trim_right(d, "/")
}

skills_metrics_dir :: proc(allocator := context.temp_allocator) -> string {
	d := skills_data_base_dir(context.temp_allocator)
	if d == "" do return ""
	return fmt.aprintf("%s/metrics", d, allocator = allocator)
}

skills_usage_log_path :: proc(allocator := context.temp_allocator) -> string {
	d := skills_metrics_dir(context.temp_allocator)
	if d == "" do return ""
	return fmt.aprintf("%s/skill-usage.jsonl", d, allocator = allocator)
}

skills_stats_path :: proc(allocator := context.temp_allocator) -> string {
	d := skills_metrics_dir(context.temp_allocator)
	if d == "" do return ""
	return fmt.aprintf("%s/skill-stats.json", d, allocator = allocator)
}

skills_harness_export_root :: proc(allocator := context.temp_allocator) -> string {
	d := skills_data_base_dir(context.temp_allocator)
	if d == "" do return ""
	return fmt.aprintf("%s/harness-skills", d, allocator = allocator)
}

@(private = "file")
skills_resolve_file_path :: proc(skills_dir, name: string) -> (abs_path, rel_path, err: string) {
	if !skill_name_ok(name) do return "", "", "invalid skill name (must match [a-z0-9][a-z0-9_-]{0,63})"
	real_root, rerr := memory_ensure_dir_nofollow(skills_dir)
	if rerr != "" do return "", "", rerr
	sub := fmt.tprintf("%s/%s", real_root, name)
	if memory_is_symlink_path(sub) do return "", "", "refused symlink in skills directory"
	abs_path = fmt.tprintf("%s/SKILL.md", sub)
	if memory_is_symlink_path(abs_path) do return "", "", "refused symlink for SKILL.md"
	rel_path = fmt.tprintf("skills/%s/SKILL.md", name)
	return abs_path, rel_path, ""
}

// ---- YAML frontmatter parsing & formatting ----

@(private = "file")
skill_unquote_yaml :: proc(raw: string, allocator := context.temp_allocator) -> string {
	s := strings.trim_space(raw)
	if len(s) >= 2 && s[0] == '"' && s[len(s) - 1] == '"' {
		inner := s[1:len(s) - 1]
		b := strings.builder_make(allocator)
		i := 0
		for i < len(inner) {
			if inner[i] == '\\' && i + 1 < len(inner) {
				nx := inner[i + 1]
				switch nx {
				case '"':  strings.write_byte(&b, '"')
				case '\\': strings.write_byte(&b, '\\')
				case 'n':  strings.write_byte(&b, '\n')
				case 't':  strings.write_byte(&b, '\t')
				case:      strings.write_byte(&b, nx)
				}
				i += 2
			} else {
				strings.write_byte(&b, inner[i])
				i += 1
			}
		}
		return strings.to_string(b)
	}
	if len(s) >= 2 && s[0] == '\'' && s[len(s) - 1] == '\'' {
		inner := s[1:len(s) - 1]
		out, was_alloc := strings.replace_all(inner, "''", "'", allocator)
		if !was_alloc && allocator != context.temp_allocator {
			return strings.clone(out, allocator)
		}
		return out
	}
	return allocator == context.temp_allocator ? s : strings.clone(s, allocator)
}

@(private = "file")
skill_quote_yaml :: proc(s: string, allocator := context.temp_allocator) -> string {
	clean := one_line(s, context.temp_allocator)
	b := strings.builder_make(allocator)
	strings.write_byte(&b, '"')
	for i in 0 ..< len(clean) {
		c := clean[i]
		switch c {
		case '"':  strings.write_string(&b, `\"`)
		case '\\': strings.write_string(&b, `\\`)
		case:      strings.write_byte(&b, c)
		}
	}
	strings.write_byte(&b, '"')
	return strings.to_string(b)
}

@(private = "file")
skill_write_description_yaml :: proc(b: ^strings.Builder, desc: string) {
	if strings.index_byte(desc, '\n') >= 0 {
		// Always emit explicit indentation indicator (|-2) so leading spaces on line 1
		// round-trip losslessly and indented `---` lines cannot be misparsed.
		strings.write_string(b, "description: |-2\n")
		parts := strings.split(desc, "\n", context.temp_allocator)
		for p in parts {
			if p == "" {
				strings.write_byte(b, '\n')
			} else {
				fmt.sbprintf(b, "  %s\n", p)
			}
		}
		return
	}
	fmt.sbprintf(b, "description: %s\n", skill_quote_yaml(desc))
}

// Fallback check for `locked: true` inside YAML frontmatter when full frontmatter parsing fails
// (e.g., missing closing `---`, leading UTF-8 BOM, or corrupt YAML elsewhere in the block).
@(private = "package")
skill_raw_frontmatter_is_locked :: proc(raw: string) -> bool {
	s := raw
	if strings.has_prefix(s, "\xef\xbb\xbf") {
		s = s[3:]
	}
	norm, _ := strings.replace_all(s, "\r\n", "\n", context.temp_allocator)
	nl := strings.index_byte(norm, '\n')
	if nl < 0 || strings.trim_right(norm[:nl], " \t\r") != "---" do return false
	rest := norm[nl + 1:]
	lines := strings.split(rest, "\n", context.temp_allocator)
	end_idx := -1
	for l, idx in lines {
		if strings.trim_right(l, " \t\r") == "---" {
			end_idx = idx
			break
		}
	}
	scan_lines := end_idx >= 0 ? lines[:end_idx] : lines[:]
	for l in scan_lines {
		t := strings.trim_space(l)
		if t == "" || strings.has_prefix(t, "#") do continue
		colon := strings.index_byte(t, ':')
		if colon <= 0 do continue
		k := strings.to_lower(strings.trim_space(t[:colon]), context.temp_allocator)
		if k != "locked" do continue
		v := strings.trim_space(t[colon + 1:])
		if len(v) > 0 && v[0] != '"' && v[0] != '\'' {
			if hash := strings.index_byte(v, '#'); hash >= 0 {
				v = strings.trim_space(v[:hash])
			}
		}
		v = strings.trim(v, "\"'")
		v = strings.to_lower(strings.trim_space(v), context.temp_allocator)
		if v == "true" do return true
	}
	return false
}

skill_parse_frontmatter :: proc(raw: string, allocator := context.temp_allocator) -> (meta: Skill_Meta, body: string, ok: bool, err: string) {
	norm, _ := strings.replace_all(raw, "\r\n", "\n", context.temp_allocator)
	// One leading UTF-8 BOM (common from Windows editors) must not hide a skill from the inventory.
	norm = strings.trim_prefix(norm, "\xef\xbb\xbf")
	if !strings.has_prefix(norm, "---\n") {
		return {}, "", false, "missing YAML frontmatter opening delimiter (---)"
	}
	rest := norm[4:]
	end_idx := -1
	lines := strings.split(rest, "\n", context.temp_allocator)
	pos := 0
	for l, idx in lines {
		// Closing delimiter MUST start at column 0 (never trim leading spaces!)
		// so indented `  ---` inside multiline YAML block scalars cannot close frontmatter early.
		if strings.trim_right(l, " \t\r") == "---" {
			end_idx = idx
			break
		}
		pos += len(l) + 1
	}
	if end_idx < 0 {
		return {}, "", false, "missing YAML frontmatter closing delimiter (---)"
	}

	meta = Skill_Meta{
		version    = 1,
		created_by = "user",
		status     = "active",
	}

	fm_lines := lines[:end_idx]
	last_key := ""
	has_allow_atlas_patches := false
	i := 0
	for i < len(fm_lines) {
		l := fm_lines[i]
		lt := strings.trim_space(l)
		if lt == "" || strings.has_prefix(lt, "#") {
			i += 1
			continue
		}
		// Detect multi-line YAML list items under a scope_* key and fail closed (preserving raw line).
		if strings.has_prefix(lt, "- ") || lt == "-" {
			if strings.has_prefix(last_key, "scope_") {
				scope_append_invalid_line(&meta.scope, l, allocator)
			}
			i += 1
			continue
		}
		// Indented stray lines after a known key (e.g. scope_* invalid continuation).
		if l[0] == ' ' || l[0] == '\t' {
			if strings.has_prefix(last_key, "scope_") {
				scope_append_invalid_line(&meta.scope, l, allocator)
			}
			i += 1
			continue
		}
		colon := strings.index_byte(lt, ':')
		if colon <= 0 {
			if strings.has_prefix(last_key, "scope_") {
				scope_append_invalid_line(&meta.scope, l, allocator)
			}
			i += 1
			continue
		}
		k := strings.to_lower(strings.trim_space(lt[:colon]), context.temp_allocator)
		v := strings.trim_space(lt[colon + 1:])
		last_key = k
		if scope_parse_line(&meta.scope, k, v, allocator) {
			i += 1
			continue
		}
		switch k {
		case "name":
			meta.name = skill_unquote_yaml(v, allocator)
			i += 1
		case "description":
			if folded, exp_ind, is_blk := frontmatter_block_scalar_header(v); is_blk {
				meta.description, i = frontmatter_parse_block_scalar(fm_lines, i + 1, folded, exp_ind, allocator)
			} else {
				meta.description = skill_unquote_yaml(v, allocator)
				i += 1
			}
		case "version":
			sv := strings.trim_prefix(skill_unquote_yaml(v, context.temp_allocator), "v:")
			if n, pok := strconv.parse_int(sv); pok && n > 0 {
				meta.version = n
			}
			i += 1
		case "created_by":
			cb := strings.to_lower(skill_unquote_yaml(v, context.temp_allocator), context.temp_allocator)
			if cb == "user" || cb == "agent" do meta.created_by = strings.clone(cb, allocator)
			i += 1
		case "status":
			st := strings.to_lower(skill_unquote_yaml(v, context.temp_allocator), context.temp_allocator)
			if skill_status_ok(st) do meta.status = strings.clone(st, allocator)
			i += 1
		case "locked":
			meta.locked = strings.to_lower(skill_unquote_yaml(v, context.temp_allocator), context.temp_allocator) == "true"
			i += 1
		case "pinned":
			meta.pinned = strings.to_lower(skill_unquote_yaml(v, context.temp_allocator), context.temp_allocator) == "true"
			i += 1
		case "usage_count":
			if n, pok := strconv.parse_int(skill_unquote_yaml(v, context.temp_allocator)); pok && n >= 0 {
				meta.usage_count = n
			}
			i += 1
		case "last_used_ts":
			if n, pok := strconv.parse_i64(skill_unquote_yaml(v, context.temp_allocator)); pok && n >= 0 {
				meta.last_used_ts = n
			}
			i += 1
		case "evidence":
			meta.evidence = skill_unquote_yaml(v, allocator)
			i += 1
		case "allow_atlas_patches":
			meta.allow_atlas_patches = strings.to_lower(skill_unquote_yaml(v, context.temp_allocator), context.temp_allocator) == "true"
			has_allow_atlas_patches = true
			i += 1
		case:
			if meta.extra_frontmatter == nil {
				meta.extra_frontmatter = make([dynamic]string, 0, 4, allocator)
			}
			entry, next := frontmatter_extra_entry(fm_lines, i, v, allocator)
			append(&meta.extra_frontmatter, entry)
			i = next
		}
	}

	if !has_allow_atlas_patches {
		meta.allow_atlas_patches = meta.created_by == "agent"
	}
	meta.allow_atlas_patches_set = true

	body_start := pos + len(lines[end_idx])
	if body_start < len(rest) && rest[body_start] == '\n' do body_start += 1
	b_raw := body_start <= len(rest) ? strings.trim_space(rest[body_start:]) : ""
	body = allocator == context.temp_allocator ? b_raw : strings.clone(b_raw, allocator)
	return meta, body, true, ""
}

skill_format_markdown :: proc(meta: Skill_Meta, body: string, allocator := context.temp_allocator) -> string {
	b := strings.builder_make(allocator)
	strings.write_string(&b, "---\n")
	fmt.sbprintf(&b, "name: %s\n", meta.name)
	skill_write_description_yaml(&b, meta.description)
	fmt.sbprintf(&b, "version: %d\n", max(1, meta.version))
	cb := meta.created_by == "user" ? "user" : "agent"
	fmt.sbprintf(&b, "created_by: %s\n", cb)
	fmt.sbprintf(&b, "status: %s\n", skill_status_ok(meta.status) ? meta.status : "draft")
	fmt.sbprintf(&b, "locked: %v\n", meta.locked)
	fmt.sbprintf(&b, "pinned: %v\n", meta.pinned)
	fmt.sbprintf(&b, "usage_count: %d\n", max(0, meta.usage_count))
	fmt.sbprintf(&b, "last_used_ts: %d\n", max(i64(0), meta.last_used_ts))
	fmt.sbprintf(&b, "evidence: %s\n", skill_quote_yaml(meta.evidence))
	if (cb == "user" && meta.allow_atlas_patches) || (cb == "agent" && meta.allow_atlas_patches_set && !meta.allow_atlas_patches) {
		fmt.sbprintf(&b, "allow_atlas_patches: %v\n", meta.allow_atlas_patches)
	}
	scope_format_lines(&b, meta.scope)
	for ef in meta.extra_frontmatter {
		if strings.trim_space(ef) == "" do continue
		strings.write_string(&b, ef)
		strings.write_byte(&b, '\n')
	}
	strings.write_string(&b, "---\n\n")
	trimmed_body := strings.trim_space(body)
	if trimmed_body != "" {
		strings.write_string(&b, trimmed_body)
		strings.write_byte(&b, '\n')
	}
	return strings.to_string(b)
}

// Clean harness-facing export format: emits ONLY name, description, and (for user-owned
// skills) preserved harness-native extra_frontmatter + body, stripping all Deckhand-internal
// fields. Agent-authored skills NEVER export extra_frontmatter (e.g. allowed-tools, hooks).
skill_format_export_markdown :: proc(meta: Skill_Meta, body: string, allocator := context.temp_allocator) -> string {
	b := strings.builder_make(allocator)
	strings.write_string(&b, "---\n")
	fmt.sbprintf(&b, "name: %s\n", meta.name)
	skill_write_description_yaml(&b, meta.description)
	if meta.created_by == "user" {
		for ef in meta.extra_frontmatter {
			if strings.trim_space(ef) == "" do continue
			strings.write_string(&b, ef)
			strings.write_byte(&b, '\n')
		}
	}
	strings.write_string(&b, "---\n\n")
	trimmed_body := strings.trim_space(body)
	if trimmed_body != "" {
		strings.write_string(&b, trimmed_body)
		strings.write_byte(&b, '\n')
	}
	return strings.to_string(b)
}

// ---- deterministic no-model skill linter ----

@(private = "package")
skill_line_numbered_step :: proc(line: string) -> (step_num: int, rest: string, ok: bool) {
	t := strings.trim_left(line, " \t")
	if len(t) < 3 do return 0, "", false
	i := 0
	for i < len(t) && t[i] >= '0' && t[i] <= '9' do i += 1
	if i == 0 || i + 1 >= len(t) || t[i] != '.' do return 0, "", false
	if t[i + 1] != ' ' && t[i + 1] != '\t' do return 0, "", false
	n, pok := strconv.parse_int(t[:i])
	if !pok || n <= 0 do return 0, "", false
	r := strings.trim_space(t[i + 2:])
	if r == "" do return 0, "", false
	return n, r, true
}

@(private = "file")
skill_has_inline_backtick_cmd :: proc(s: string) -> bool {
	i := 0
	for i < len(s) {
		if s[i] == '`' {
			end := strings.index_byte(s[i + 1:], '`')
			if end > 0 {
				inner := strings.trim_space(s[i + 1:i + 1 + end])
				if len(inner) > 0 do return true
				i += end + 2
				continue
			}
			break
		}
		i += 1
	}
	return false
}

@(private = "package")
skill_step_has_concrete_check :: proc(step_text: string) -> bool {
	if strings.contains(step_text, "```") do return true
	if skill_has_inline_backtick_cmd(step_text) do return true
	low := strings.to_lower(step_text, context.temp_allocator)
	for kw in ([]string{
		"verify", "check", "expect", "exit 0", "assert",
		"returns 0", "status 0", "passes", "confirm",
	}) {
		if strings.contains(low, kw) do return true
	}
	return false
}

@(private = "file")
skill_is_table_sep :: proc(line: string) -> bool {
	t := strings.trim_space(line)
	if !strings.has_prefix(t, "|") do return false
	has_dash := false
	for i in 0 ..< len(t) {
		c := t[i]
		if c == '-' {
			has_dash = true
		} else if c != '|' && c != ':' && c != ' ' && c != '\t' {
			return false
		}
	}
	return has_dash
}

@(private = "package")
skill_recovery_is_placeholder :: proc(line: string) -> (bad_phrase: string, hit: bool) {
	low := strings.to_lower(strings.trim_space(line), context.temp_allocator)
	if low == "" || strings.has_prefix(low, "#") || skill_is_table_sep(low) do return "", false

	check_weak :: proc(s: string) -> (string, bool) {
		c := strings.trim_right(strings.trim_space(s), ".!")
		if c == "" do return "", false
		for ph in ([]string{"try again", "try it again", "just retry"}) {
			if strings.contains(c, ph) do return ph, true
		}
		for exact in ([]string{"retry", "retry it", "retry the command", "retry the step", "rerun", "rerun it", "re-run", "tbd", "todo", "n/a", "none", "see above"}) {
			if c == exact do return exact, true
		}
		return "", false
	}

	// Check table cells individually when line is a Markdown table row.
	if strings.has_prefix(low, "|") {
		cells := strings.split(low, "|", context.temp_allocator)
		for cell in cells {
			if ph, ok := check_weak(cell); ok do return ph, true
		}
		return "", false
	}

	// Non-table bullet/paragraph line under Error Recovery.
	clean := strings.trim_left(low, "-*+0123456789. \t")
	if ph, ok := check_weak(clean); ok do return ph, true
	if colon := strings.index_byte(clean, ':'); colon > 0 && colon + 1 < len(clean) {
		if ph, ok := check_weak(clean[colon + 1:]); ok do return ph, true
	}
	return "", false
}

// Deterministic no-model skill linter:
//   1. Write safety scan (secrets, PEM, bidi/invisible/control Unicode, prompt injection).
//   2. Valid YAML frontmatter with valid slug `name` and non-empty `description`.
//   3. Contains numbered steps (1., 2., ...).
//   4. Each numbered step includes a concrete command or verifiable check.
//   5. Contains an `## Error Recovery` / `## Troubleshooting` section or `| Error | Recovery |`
//      table with concrete recovery actions (explicitly rejecting placeholders like "try again" / "retry").
skill_lint_markdown :: proc(content: string, allocator := context.temp_allocator) -> (issues: []string, ok: bool) {
	out := make([dynamic]string, allocator)

	// 1. Write safety scan (reusing A2 scanner with multi-line Markdown body support)
	if scan_err := memory_scan_write_text_opts(content, SKILL_BODY_MAX, allow_tabs = true); scan_err != "" {
		append(&out, strings.clone(scan_err, allocator))
	}

	// 2. Frontmatter validation
	meta, body, fm_ok, fm_err := skill_parse_frontmatter(content)
	if !fm_ok {
		append(&out, strings.clone(fm_err, allocator))
		return out[:], false
	}
	if !skill_name_ok(meta.name) {
		append(&out, strings.clone("frontmatter `name` must be a valid slug ([a-z0-9][a-z0-9_-]{0,63})", allocator))
	}
	if strings.trim_space(meta.description) == "" {
		append(&out, strings.clone("frontmatter `description` must be non-empty", allocator))
	} else if len(meta.description) > SKILL_DESC_MAX {
		append(&out, fmt.aprintf("frontmatter `description` exceeds %d bytes", SKILL_DESC_MAX, allocator = allocator))
	}
	if meta.scope.invalid {
		append(&out, strings.clone("frontmatter `scope_*` fields are invalid (use single-line comma-separated values with valid harnesses)", allocator))
	}

	// 3 & 4. Numbered steps with concrete commands/checks
	Step_Block :: struct {
		num:  int,
		text: strings.Builder,
	}
	steps := make([dynamic]Step_Block, context.temp_allocator)
	in_fence := false
	in_recovery := false
	has_recovery_heading := false
	has_recovery_table := false
	recovery_action_lines := 0

	lines := strings.split_lines(body, context.temp_allocator)
	for raw_line in lines {
		t := strings.trim_space(raw_line)
		if strings.has_prefix(t, "```") {
			in_fence = !in_fence
			if len(steps) > 0 && !in_recovery {
				strings.write_byte(&steps[len(steps) - 1].text, '\n')
				strings.write_string(&steps[len(steps) - 1].text, raw_line)
			}
			continue
		}

		if !in_fence && strings.has_prefix(t, "#") {
			low_h := strings.to_lower(strings.trim_left(t, "# \t"), context.temp_allocator)
			if strings.has_prefix(low_h, "error recovery") || strings.has_prefix(low_h, "troubleshooting") || strings.has_prefix(low_h, "error-recovery") {
				in_recovery = true
				has_recovery_heading = true
			} else {
				in_recovery = false
			}
			continue
		}

		// Detect standalone | Error | Recovery | table even outside a dedicated heading
		if !in_fence && strings.has_prefix(t, "|") {
			low_t := strings.to_lower(t, context.temp_allocator)
			if (strings.contains(low_t, "| error") || strings.contains(low_t, "| symptom") || strings.contains(low_t, "| failure")) &&
			   (strings.contains(low_t, "| recovery") || strings.contains(low_t, "| fix") || strings.contains(low_t, "| action")) {
				has_recovery_table = true
				in_recovery = true
				continue
			}
		}

		if in_recovery {
			if t == "" || skill_is_table_sep(t) do continue
			// Skip table header row if we already entered via heading
			low_t := strings.to_lower(t, context.temp_allocator)
			if strings.has_prefix(low_t, "|") &&
			   (strings.contains(low_t, "| error") || strings.contains(low_t, "| symptom")) &&
			   (strings.contains(low_t, "| recovery") || strings.contains(low_t, "| fix") || strings.contains(low_t, "| action")) {
				has_recovery_table = true
				continue
			}
			if bad, is_bad := skill_recovery_is_placeholder(t); is_bad {
				append(&out, fmt.aprintf("error recovery contains useless placeholder %q; provide a concrete recovery action", bad, allocator = allocator))
			} else {
				recovery_action_lines += 1
			}
			continue
		}

		if !in_fence {
			if n, _, is_step := skill_line_numbered_step(raw_line); is_step {
				sb := strings.builder_make(context.temp_allocator)
				strings.write_string(&sb, raw_line)
				append(&steps, Step_Block{num = n, text = sb})
				continue
			}
		}

		if len(steps) > 0 {
			strings.write_byte(&steps[len(steps) - 1].text, '\n')
			strings.write_string(&steps[len(steps) - 1].text, raw_line)
		}
	}

	if len(steps) < 2 {
		append(&out, strings.clone("skill must contain at least 2 numbered steps (1., 2., ...)", allocator))
	} else {
		for &st in steps {
			if !skill_step_has_concrete_check(strings.to_string(st.text)) {
				append(&out, fmt.aprintf("step %d must include a concrete command (backticks/code block) or verifiable check (verify/check/expect/exit 0/assert)", st.num, allocator = allocator))
			}
		}
	}

	// 5. Error Recovery section / table check
	if !has_recovery_heading && !has_recovery_table {
		append(&out, strings.clone("skill must include an `## Error Recovery` (or `## Troubleshooting` / `| Error | Recovery |` table) section", allocator))
	} else if recovery_action_lines == 0 {
		append(&out, strings.clone("error recovery section must include at least one concrete recovery action", allocator))
	}

	return out[:], len(out) == 0
}

// ---- runtime usage stats (<data_dir>/metrics/skill-stats.json) ----
// Stored separately from SKILL.md so skill_record_use NEVER modifies SKILL.md out-of-band
// and ledger_check always stays clean!

@(private = "package")
skills_stats_load_locked :: proc(allocator := context.temp_allocator, path_override := "", read_error: ^bool = nil) -> map[string]Skill_Stat {
	stats := make(map[string]Skill_Stat, 16, allocator)
	p := path_override != "" ? path_override : skills_stats_path()
	if p == "" do return stats
	raw, exists, err := memory_read_text_nofollow(p)
	if err == "" && !exists do return stats
	if read_error != nil do read_error^ = true
	if err != "" || strings.trim_space(raw) == "" do return stats
	val, perr := jg.parse_string(raw, allocator = context.temp_allocator)
	if perr != nil do return stats
	root, ok := val.(json.Object)
	if !ok do return stats
	if read_error != nil do read_error^ = false
	for k, v in root {
		if !skill_name_ok(k) do continue
		o, is_obj := v.(json.Object)
		if !is_obj do continue
		st: Skill_Stat
		if uc, uok := o["usage_count"].(json.Integer); uok && uc >= 0 do st.usage_count = int(uc)
		else if ucf, ufok := o["usage_count"].(json.Float); ufok && ucf >= 0 do st.usage_count = int(ucf)
		if ts, tok := o["last_used_ts"].(json.Integer); tok && ts >= 0 do st.last_used_ts = i64(ts)
		else if tsf, tfok := o["last_used_ts"].(json.Float); tfok && tsf >= 0 do st.last_used_ts = i64(tsf)
		if fs, fok := o["first_seen_ts"].(json.Integer); fok && fs >= 0 do st.first_seen_ts = i64(fs)
		else if fsf, ffok := o["first_seen_ts"].(json.Float); ffok && fsf >= 0 do st.first_seen_ts = i64(fsf)
		if h, ok := o["draft_hash"].(json.String); ok && len(h) == 64 do st.draft_hash = strings.clone(string(h), allocator)
		if gv, gok := o["graduated_version"].(json.Integer); gok && gv >= 0 do st.graduated_version = int(gv)
		else if gvf, gfok := o["graduated_version"].(json.Float); gfok && gvf >= 0 do st.graduated_version = int(gvf)
		if vu, vok := o["version_uses"].(json.Integer); vok && vu >= 0 do st.version_uses = int(vu)
		else if vuf, vfok := o["version_uses"].(json.Float); vfok && vuf >= 0 do st.version_uses = int(vuf)
		if lv, lok := o["last_version"].(json.Integer); lok && lv >= 0 do st.last_version = int(lv)
		else if lvf, lfok := o["last_version"].(json.Float); lfok && lvf >= 0 do st.last_version = int(lvf)
		stats[strings.clone(k, allocator)] = st
	}
	return stats
}

@(private = "package")
skills_stats_format_json :: proc(stats: map[string]Skill_Stat, allocator := context.temp_allocator) -> string {
	keys := make([dynamic]string, 0, len(stats), context.temp_allocator)
	for k in stats do append(&keys, k)
	slice.sort(keys[:])

	b := strings.builder_make(allocator)
	strings.write_byte(&b, '{')
	for k, i in keys {
		if i > 0 do strings.write_byte(&b, ',')
		st := stats[k]
		json_quote(&b, k)
		strings.write_string(&b, `:{"draft_hash":`)
		json_quote(&b, st.draft_hash)
		fmt.sbprintf(&b, `,"usage_count":%d,"last_used_ts":%d,"first_seen_ts":%d,"graduated_version":%d,"version_uses":%d,"last_version":%d}}`,
			st.usage_count, st.last_used_ts, st.first_seen_ts, st.graduated_version, st.version_uses, st.last_version)
	}
	strings.write_string(&b, "}\n")
	return strings.to_string(b)
}

@(private = "package")
skills_stats_save_locked :: proc(stats: map[string]Skill_Stat) -> (ok: bool, err: string) {
	mdir := skills_metrics_dir()
	if mdir == "" do return false, "data directory is not available"
	p := skills_stats_path()
	wok, werr := memory_write_atomic(mdir, p, skills_stats_format_json(stats, context.temp_allocator))
	if wok {
		skills_snapshot_invalidate_locked()
	}
	return wok, werr
}

// ---- in-memory skills snapshot cache (0 file opens when warm) ----

SKILLS_SNAPSHOT_RECHECK_INTERVAL :: 2 * time.Second

@(private = "file")
Skill_File_Stat_Sig :: struct {
	abs_path:   string,
	exists:     bool,
	mtime_sec:  i64,
	mtime_nsec: i64,
	size:       i64,
}

@(private = "file")
Skills_Snapshot_Cache :: struct {
	ledger_epoch:     u64,
	valid:            bool,
	arena_init:       bool,
	arena:            virtual.Arena,
	skills_dir:       string,
	stats_path:       string,
	dir_exists:       bool,
	dir_mtime_sec:    i64,
	dir_mtime_nsec:   i64,
	stats_exists:     bool,
	stats_mtime_sec:  i64,
	stats_mtime_nsec: i64,
	stats_size:       i64,
	last_check:       time.Tick,
	file_sigs:        [dynamic]Skill_File_Stat_Sig,
	records:          [dynamic]Skill_Record,
	problems:         [dynamic]Skill_Problem, // the records' and the SKILL.md files' that can't be read
	stats:            map[string]Skill_Stat,
}

@(private = "file")
skills_snapshot: Skills_Snapshot_Cache
@(private = "file")
skills_snapshot_disk_scans: int // test-observable counter of full disk scans

@(private = "package")
skills_snapshot_disk_scans_for_test :: proc() -> int {
	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)
	return skills_snapshot_disk_scans
}

@(private = "package")
skills_snapshot_reset_for_test :: proc() {
	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)
	skills_snapshot.valid = false
	skills_snapshot.last_check = {}
	skills_snapshot_disk_scans = 0
}

@(private = "package")
skills_snapshot_expire_recheck_for_test :: proc() {
	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)
	skills_snapshot.last_check = {}
}

@(private = "package")
skills_snapshot_invalidate_locked :: proc() {
	skills_snapshot.valid = false
	skills_snapshot.last_check = {}
}

// The next read scans the skills folder again (the window's Settings, after a reload: skills_problems).
skills_snapshot_invalidate :: proc() {
	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)
	skills_snapshot_invalidate_locked()
}

// Pure read-only structural invariant check for a scanned skills slice.
// Verifies canonical unique sorted slugs, valid metadata/status bounds,
// effective_status & always_listed derivation, path shape, and body_hash match.
@(private = "package")
skills_records_check :: proc(records: []Skill_Record) -> string {
	prev_name := ""
	for rec in records {
		name := rec.meta.name
		if !skill_name_ok(name) do return "invalid skill slug"
		if prev_name != "" && name <= prev_name do return "skill records not strictly sorted/unique"
		prev_name = name
		if rec.meta.version < 1 do return "invalid skill version"
		if rec.meta.created_by != "user" && rec.meta.created_by != "agent" do return "invalid skill created_by"
		if !skill_status_ok(rec.meta.status) do return "invalid skill status"
		if !skill_status_ok(rec.effective_status) do return "invalid skill effective_status"
		if rec.meta.status != "draft" && rec.effective_status != rec.meta.status do return "non-draft effective_status diverged"
		if rec.meta.status == "draft" && rec.effective_status != "draft" && rec.effective_status != "active" do return "invalid draft effective_status"
		if rec.always_listed != (rec.effective_status == "active") do return "always_listed disagrees with effective_status"
		if rec.meta.usage_count < 0 || rec.meta.last_used_ts < 0 || rec.first_seen_ts < 0 do return "negative skill usage metadata"
		if !rec.meta.allow_atlas_patches_set do return "allow_atlas_patches_set unset"
		if rec.rel_path != fmt.tprintf("skills/%s/SKILL.md", name) do return "unexpected skill rel_path"
		if rec.abs_path == "" || !strings.has_suffix(rec.abs_path, "/SKILL.md") do return "invalid skill abs_path"
		if len(rec.body_hash) != 64 || rec.body_hash != skill_body_sha256(rec.body, context.temp_allocator) do return "skill body_hash mismatch"
	}
	return ""
}

// Pure read-only structural invariant check on the in-memory skills snapshot cache.
// Performs zero filesystem I/O and mutates no state; returns "" when valid (or invalid/cold).
@(private = "package")
skills_snapshot_check :: proc() -> string {
	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)
	if !skills_snapshot.valid do return ""
	if !skills_snapshot.arena_init do return "valid snapshot without arena"
	if err := skills_records_check(skills_snapshot.records[:]); err != "" do return err

	sig_paths := make(map[string]bool, len(skills_snapshot.file_sigs), context.temp_allocator)
	for sig in skills_snapshot.file_sigs {
		if sig.abs_path == "" || !strings.has_suffix(sig.abs_path, "/SKILL.md") do return "invalid snapshot file_sig path"
		if sig_paths[sig.abs_path] do return "duplicate snapshot file_sig path"
		sig_paths[sig.abs_path] = true
		if !sig.exists {
			if sig.size != 0 || sig.mtime_sec != 0 || sig.mtime_nsec != 0 do return "missing file_sig has non-zero stat fields"
		} else if sig.size < 0 {
			return "negative file_sig size"
		}
	}
	for k, st in skills_snapshot.stats {
		if !skill_name_ok(k) do return "invalid snapshot stat slug"
		if st.usage_count < 0 || st.last_used_ts < 0 || st.first_seen_ts < 0 ||
		   st.graduated_version < 0 || st.version_uses < 0 || st.last_version < 0 {
			return "negative snapshot stat counter"
		}
		if st.draft_hash != "" && len(st.draft_hash) != 64 do return "invalid snapshot stat draft_hash"
	}
	for rec in skills_snapshot.records {
		if !sig_paths[rec.abs_path] do return "snapshot record missing file_sig"
		st, has_stat := skills_snapshot.stats[rec.meta.name]
		if has_stat {
			if rec.meta.usage_count < st.usage_count || rec.meta.last_used_ts < st.last_used_ts || rec.first_seen_ts != st.first_seen_ts {
				return "snapshot record disagrees with stat counters"
			}
		}
		if rec.meta.status == "draft" && rec.effective_status == "active" {
			if !has_stat || st.graduated_version <= 0 || st.graduated_version != rec.meta.version {
				return "graduated draft missing matching stat graduated_version"
			}
		}
	}
	for prob in skills_snapshot.problems {
		if !skill_name_ok(prob.name) || prob.path == "" || prob.message == "" || !sig_paths[prob.path] {
			return "invalid snapshot problem entry"
		}
	}
	return ""
}

// Never infer a draft's identity from a version or from trimmed body text.
@(private = "file")
skill_stat_for_file :: proc(st: Skill_Stat, version: int, digest: string) -> Skill_Stat {
	if st.draft_hash == digest && st.last_version == version do return st
	return {usage_count = st.usage_count, last_used_ts = st.last_used_ts, first_seen_ts = st.first_seen_ts, last_version = version, draft_hash = digest}
}

@(private = "file")
skill_stat_record_use :: proc(st: Skill_Stat, meta: Skill_Meta, raw: string, version: int, now: i64) -> (next: Skill_Stat, graduated: bool) {
	next = skill_stat_for_file(st, meta.version, ledger_payload_hash(LEDGER_FILE_DOMAIN, raw, context.temp_allocator))
	next.usage_count = max(meta.usage_count, st.usage_count) + 1
	next.last_used_ts = now
	if version != meta.version do return
	next.version_uses += 1
	if meta.status == "draft" && safety_dial_of(.Atlas_Skills) != .Strict && next.version_uses >= SKILL_GRADUATE_MIN_USES {
		graduated = next.graduated_version != meta.version
		next.graduated_version = meta.version
	}
	return
}

// A generic file may share a display name or a kind. Only a managed
// destination can affect harness delivery, and only its owner changes stats.
@(private = "package")
skill_managed_slug :: proc(path: string) -> string {
	if filepath.base(path) != "SKILL.md" do return ""
	parent := filepath.dir(path)
	slug := filepath.base(parent)
	root := skills_store_dir()
	if !skill_name_ok(slug) || root == "" || filepath.dir(parent) != fs_real_resolve(root) do return ""
	return slug
}

@(private = "package")
skill_stats_reconcile_after_undo_locked :: proc(m: Ledger_Member, target: Ledger_Target) -> string {
	name := skill_managed_slug(m.entry.path)
	if name == "" || m.entry.kind != .Skill || m.entry.id != fmt.tprintf("skill:%s", name) {
		if m.op == .Skill_Patch_Carry do return "cannot verify graduated draft destination"
		return ""
	}
	if target.path != m.entry.path || memory_is_symlink_path(filepath.dir(target.path)) do return "invalid restored skill path"
	raw, exists, rerr := memory_read_text_nofollow(target.path, context.temp_allocator)
	if rerr != "" || !exists do return "cannot read restored skill"
	digest := m.op == .Repair ? m.entry.hash : m.entry.prev_hash
	if target.digest != digest || ledger_payload_hash(LEDGER_FILE_DOMAIN, raw, context.temp_allocator) != digest do return "restored skill changed"
	meta, _, ok, _ := skill_parse_frontmatter(raw, context.temp_allocator)
	if !ok do return "cannot parse restored skill"
	read_error := false
	stats := skills_stats_load_locked(context.temp_allocator, read_error = &read_error)
	if read_error do return "cannot read skill usage stats"
	prior, has := stats[name]
	if !has && m.op != .Skill_Patch_Carry do return ""
	st := skill_stat_for_file(prior, meta.version, digest)
	if m.op == .Skill_Patch_Carry && meta.status == "draft" do st.graduated_version = meta.version
	if st != prior {
		stats[name] = st
		if saved, err := skills_stats_save_locked(stats); !saved do return err
	}
	// Retry directory sync even if a previous write is already visible.
	if !ledger_sync_dir(skills_stats_path()) do return "cannot sync skill usage stats"
	return ""
}

@(private = "package")
skill_body_sha256 :: proc(body: string, allocator := context.temp_allocator) -> string {
	trimmed := strings.trim_space(body)
	ctx: sha2.Context_256
	sha2.init_256(&ctx)
	if len(trimmed) > 0 {
		sha2.update(&ctx, transmute([]u8)trimmed)
	}
	digest: [32]u8
	sha2.final(&ctx, digest[:])
	return string(hex.encode(digest[:], allocator))
}

@(private = "file")
skills_stat_sig :: proc(path: string) -> (exists: bool, mtime_sec, mtime_nsec, size: i64) {
	if path == "" do return false, 0, 0, 0
	st: posix.stat_t
	if posix.lstat(strings.clone_to_cstring(path, context.temp_allocator), &st) != .OK {
		return false, 0, 0, 0
	}
	return true, i64(st.st_mtim.tv_sec), i64(st.st_mtim.tv_nsec), i64(st.st_size)
}

@(private = "file")
skills_clone_scope :: proc(sc: Artifact_Scope, allocator: runtime.Allocator) -> Artifact_Scope {
	out := Artifact_Scope{invalid = sc.invalid}
	if len(sc.projects) > 0 {
		ps := make([]string, len(sc.projects), allocator)
		for s, i in sc.projects do ps[i] = strings.clone(s, allocator)
		out.projects = ps
	}
	if len(sc.harnesses) > 0 {
		hs := make([]string, len(sc.harnesses), allocator)
		for s, i in sc.harnesses do hs[i] = strings.clone(s, allocator)
		out.harnesses = hs
	}
	if len(sc.models) > 0 {
		ms := make([]string, len(sc.models), allocator)
		for s, i in sc.models do ms[i] = strings.clone(s, allocator)
		out.models = ms
	}
	if len(sc.raw_invalid_lines) > 0 {
		rs := make([]string, len(sc.raw_invalid_lines), allocator)
		for s, i in sc.raw_invalid_lines do rs[i] = strings.clone(s, allocator)
		out.raw_invalid_lines = rs
	}
	return out
}

@(private = "file")
skills_clone_record :: proc(rec: Skill_Record, allocator: runtime.Allocator) -> Skill_Record {
	meta := rec.meta
	meta.name = strings.clone(rec.meta.name, allocator)
	meta.description = strings.clone(rec.meta.description, allocator)
	meta.created_by = strings.clone(rec.meta.created_by, allocator)
	meta.status = strings.clone(rec.meta.status, allocator)
	meta.evidence = strings.clone(rec.meta.evidence, allocator)
	meta.scope = skills_clone_scope(rec.meta.scope, allocator)
	if len(rec.meta.extra_frontmatter) > 0 {
		ef := make([dynamic]string, 0, len(rec.meta.extra_frontmatter), allocator)
		for entry in rec.meta.extra_frontmatter {
			append(&ef, strings.clone(entry, allocator))
		}
		meta.extra_frontmatter = ef
	} else {
		meta.extra_frontmatter = nil
	}
	return Skill_Record{
		meta             = meta,
		effective_status = strings.clone(rec.effective_status, allocator),
		always_listed    = rec.always_listed,
		first_seen_ts    = rec.first_seen_ts,
		rel_path         = strings.clone(rec.rel_path, allocator),
		abs_path         = strings.clone(rec.abs_path, allocator),
		body             = strings.clone(rec.body, allocator),
		body_hash        = strings.clone(rec.body_hash, allocator),
		problem          = strings.clone(rec.problem, allocator),
	}
}

@(private = "file")
skills_clone_records :: proc(src: []Skill_Record, allocator: runtime.Allocator) -> [dynamic]Skill_Record {
	out := make([dynamic]Skill_Record, 0, len(src), allocator)
	for rec in src {
		append(&out, skills_clone_record(rec, allocator))
	}
	return out
}

@(private = "file")
skills_snapshot_is_fresh_locked :: proc(cur_dir, cur_stats: string) -> bool {
	if !skills_snapshot.valid do return false
	if cur_dir != skills_snapshot.skills_dir || cur_stats != skills_snapshot.stats_path {
		return false
	}
	// Single cheap lstat on the skills root dir catches added/removed skill folders immediately (0 file opens).
	de, dms, dmn, _ := skills_stat_sig(cur_dir)
	if de != skills_snapshot.dir_exists || dms != skills_snapshot.dir_mtime_sec || dmn != skills_snapshot.dir_mtime_nsec {
		return false
	}
	// Throttle checks of existing files. A launch scan can see a slug
	// before its SKILL.md arrives; creating it won't touch the root mtime.
	if skills_snapshot.last_check != {} && time.tick_since(skills_snapshot.last_check) < SKILLS_SNAPSHOT_RECHECK_INTERVAL {
		for sig in skills_snapshot.file_sigs {
			if sig.exists do continue
			if exists, _, _, _ := skills_stat_sig(sig.abs_path); exists do return false
		}
		return true
	}
	se, sms, smn, ssz := skills_stat_sig(cur_stats)
	if se != skills_snapshot.stats_exists || sms != skills_snapshot.stats_mtime_sec || smn != skills_snapshot.stats_mtime_nsec || ssz != skills_snapshot.stats_size {
		return false
	}
	for sig in skills_snapshot.file_sigs {
		fe, fms, fmn, fsz := skills_stat_sig(sig.abs_path)
		if fe != sig.exists do return false
		if fe && (fms != sig.mtime_sec || fmn != sig.mtime_nsec || fsz != sig.size) {
			return false
		}
	}
	skills_snapshot.last_check = time.tick_now()
	return true
}

// ---- scanning skills & cross-harness serving ----

@(private = "file")
skill_effective_status :: proc(meta: Skill_Meta, st: Skill_Stat) -> string {
	if meta.status == "draft" && st.graduated_version > 0 && st.graduated_version == meta.version {
		return "active"
	}
	return meta.status
}

@(private = "file")
skills_scan_all_locked :: proc(allocator := context.temp_allocator) -> (records: [dynamic]Skill_Record, err: string) {
	sdir := skills_store_dir(context.temp_allocator)
	spath := skills_stats_path(context.temp_allocator)
	generation, ready := ledger_authority()
	if !ready {
		skills_snapshot_invalidate_locked()
		return nil, LEDGER_RECOVERY_ERROR
	}
	if skills_snapshot.ledger_epoch == generation && skills_snapshot_is_fresh_locked(sdir, spath) {
		return skills_clone_records(skills_snapshot.records[:], allocator), ""
	}

	records = make([dynamic]Skill_Record, allocator)
	if sdir == "" {
		return records, ""
	}
	if memory_is_symlink_path(sdir) do return records, "skills directory is a symlink"

	skills_snapshot.ledger_epoch = generation
	skills_snapshot_disk_scans += 1

	if !skills_snapshot.arena_init {
		_ = virtual.arena_init_growing(&skills_snapshot.arena)
		skills_snapshot.arena_init = true
	} else {
		virtual.arena_free_all(&skills_snapshot.arena)
	}
	ca := virtual.arena_allocator(&skills_snapshot.arena)
	skills_snapshot.valid = false
	skills_snapshot.skills_dir = strings.clone(sdir, ca)
	skills_snapshot.stats_path = strings.clone(spath, ca)
	skills_snapshot.file_sigs = make([dynamic]Skill_File_Stat_Sig, 0, 16, ca)
	skills_snapshot.records = make([dynamic]Skill_Record, 0, 16, ca)
	skills_snapshot.problems = make([dynamic]Skill_Problem, 0, 4, ca)
	skills_snapshot.stats = make(map[string]Skill_Stat, 16, ca)
	skills_snapshot.dir_exists, skills_snapshot.dir_mtime_sec, skills_snapshot.dir_mtime_nsec, _ = skills_stat_sig(sdir)
	skills_snapshot.stats_exists, skills_snapshot.stats_mtime_sec, skills_snapshot.stats_mtime_nsec, skills_snapshot.stats_size = skills_stat_sig(spath)

	if !os.is_dir(sdir) {
		skills_snapshot.valid = true
		skills_snapshot.last_check = time.tick_now()
		return records, ""
	}
	real_root := fs_real(sdir)
	if real_root == "" {
		skills_snapshot.valid = true
		skills_snapshot.last_check = time.tick_now()
		return records, ""
	}
	real_root = strings.trim_right(real_root, "/")

	stats := skills_stats_load_locked(ca)
	skills_snapshot.stats = stats

	d := posix.opendir(strings.clone_to_cstring(real_root, context.temp_allocator))
	if d == nil {
		skills_snapshot.valid = true
		skills_snapshot.last_check = time.tick_now()
		return records, ""
	}
	defer posix.closedir(d)

	names := make([dynamic]string, context.temp_allocator)
	for {
		ent := posix.readdir(d)
		if ent == nil do break
		nm := strings.clone_from_cstring(cstring(&ent.d_name[0]), context.temp_allocator)
		if nm == "." || nm == ".." || !skill_name_ok(nm) do continue
		append(&names, nm)
	}
	slice.sort(names[:])

	for nm in names {
		sub := fmt.tprintf("%s/%s", real_root, nm)
		if memory_is_symlink_path(sub) || !os.is_dir(sub) do continue
		real_sub := fs_real(sub)
		if real_sub == "" || !strings.has_prefix(real_sub, fmt.tprintf("%s/", real_root)) do continue
		f := fmt.tprintf("%s/SKILL.md", real_sub)
		if ledger_reserved(fmt.tprintf("skill:%s", nm), f) do continue
		f_owned := strings.clone(f, ca)
		// Stat BEFORE reading (and record even when missing/unreadable/malformed) so out-of-band
		// fixes to a broken/missing SKILL.md invalidate the cache and concurrent edits can never
		// cache stale bytes under a newer (mtime, size) signature.
		fe, fms, fmn, fsz := skills_stat_sig(f)
		append(&skills_snapshot.file_sigs, Skill_File_Stat_Sig{
			abs_path   = f_owned,
			exists     = fe,
			mtime_sec  = fms,
			mtime_nsec = fmn,
			size       = fsz,
		})
		raw, exists, rerr := memory_read_text_nofollow(f, context.temp_allocator)
		if rerr != "" || !exists do continue
		problem := skill_file_problem(raw)
		if problem != "" do append(&skills_snapshot.problems, Skill_Problem{name = strings.clone(nm, ca), path = f_owned, message = strings.clone(problem, ca)})
		meta, body, fm_ok, _ := skill_parse_frontmatter(raw, ca)
		if !fm_ok do continue
		// Always key skill identity on the validated directory slug `nm` (ignoring mismatched frontmatter `name:`).
		meta.name = strings.clone(nm, ca)
		st := skill_stat_for_file(stats[nm], meta.version, ledger_payload_hash(LEDGER_FILE_DOMAIN, raw, context.temp_allocator))
		if st.usage_count > meta.usage_count do meta.usage_count = st.usage_count
		if st.last_used_ts > meta.last_used_ts do meta.last_used_ts = st.last_used_ts
		eff := skill_effective_status(meta, st)
		rec := Skill_Record{
			meta             = meta,
			effective_status = strings.clone(eff, ca),
			always_listed    = eff == "active",
			first_seen_ts    = st.first_seen_ts,
			rel_path         = fmt.aprintf("skills/%s/SKILL.md", nm, allocator = ca),
			abs_path         = f_owned,
			body             = body,
			body_hash        = skill_body_sha256(body, ca),
			problem          = strings.clone(problem, ca),
		}
		append(&skills_snapshot.records, rec)
	}

	skills_snapshot.valid = true
	skills_snapshot.last_check = time.tick_now()
	return skills_clone_records(skills_snapshot.records[:], allocator), ""
}

// Exports ONLY effective `status: active` skills to Deckhand's managed harness-skills directory
// (<data_dir>/harness-skills/{pi,claude,codex}/<slug>/SKILL.md), keeping `draft` skills reachable
// via search/recall without always-listing them, and NEVER overwriting user-owned skills outside
// Deckhand's managed root.
@(private = "package")
skills_scan_all :: proc(allocator := context.temp_allocator) -> (records: [dynamic]Skill_Record, err: string) {
	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)
	return skills_scan_all_locked(allocator)
}

// Persists `first_seen_ts` for a never-used skill in skill-stats.json so rewriting SKILL.md
// during an active -> stale transition does not reset the idle clock.
@(private = "package")
skills_record_first_seen :: proc(name: string, ts: i64) {
	if !skill_name_ok(name) || ts <= 0 do return
	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)
	stats := skills_stats_load_locked(context.temp_allocator)
	cur := stats[name]
	if cur.first_seen_ts > 0 do return
	cur.first_seen_ts = ts
	stats[name] = cur
	_, _ = skills_stats_save_locked(stats)
}

// Transitions an agent-written, non-pinned, non-locked skill's status ("stale" or "archived")
// atomically, recording in the shared ledger and syncing active harness exports (never deletes).
@(private = "package")
skill_curator_transition :: proc(name, new_status, why: string) -> (cid: u64, changed: bool, err: string) {
	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)
	edit, eligible, reason := skill_curator_edit_locked(name, new_status, why)
	if !eligible do return 0, false, reason
	cid, err = skill_commit_edit_and_sync(edit, true)
	return cid, err == "", err
}

@(private = "package")
skill_curator_edit_locked :: proc(name, new_status, why: string) -> (Ledger_File_Edit, bool, string) {
	if !skill_name_ok(name) do return {}, false, "invalid skill name"
	if new_status != "stale" && new_status != "archived" do return {}, false, "invalid curator status"

	sdir_raw := skills_store_dir()
	if sdir_raw == "" do return {}, false, "skills directory is not configured"
	if !os.is_dir(sdir_raw) do return {}, false, "skill does not exist"
	sdir, derr := memory_ensure_dir_nofollow(sdir_raw)
	if derr != "" do return {}, false, derr

	abs_path := fmt.tprintf("%s/%s/SKILL.md", sdir, name)
	prev_raw, exists, rerr := memory_read_text_nofollow(abs_path)
	if rerr != "" do return {}, false, rerr
	if !exists do return {}, false, "skill does not exist"

	meta, body, fm_ok, fm_err := skill_parse_frontmatter(prev_raw, context.temp_allocator)
	if !fm_ok do return {}, false, fm_err
	meta.name = name

	// Hard safety invariant: NEVER touch user-written, pinned, locked, or invalid-scope skills.
	if meta.created_by != "agent" || meta.pinned || meta.locked || meta.scope.invalid {
		return {}, false, ""
	}
	if meta.status == new_status || meta.status == "archived" {
		return {}, false, ""
	}

	next_meta := meta
	next_meta.status = new_status
	next_meta.version += 1
	next_raw := skill_format_markdown(next_meta, body)
	summary := fmt.tprintf("curator %s skill %s (v%d)", new_status, name, next_meta.version)
	return skill_file_edit(sdir, abs_path, name, next_raw, prev_raw, true, "curator", why, summary), true, ""
}

skills_sync_harnesses :: proc(export_root := "") -> (active_count: int, err: string) {
	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)
	return skills_sync_harnesses_locked(export_root)
}

// A file of a Deckhand skill's folder saved from an editor tab (settings_after_save): what a
// Settings write did after it, the inventory read again, the memory index and the harnesses'
// exports (harness-skills/) brought up to date; a SKILL.md Deckhand can't load or would refuse to
// write says why. Not ledgered and no version bump: the user's own hand edit. False: not a skill's.
skills_after_editor_save :: proc(path: string) -> bool {
	sdir := skills_store_dir(context.temp_allocator)
	if sdir == "" do return false
	rs, rp := fs_real(sdir), fs_real(path)
	if rs == "" || rp == "" || !strings.has_prefix(rp, strings.concatenate({rs, "/"}, context.temp_allocator)) do return false
	skills_snapshot_invalidate()
	memory_sync_trigger()
	_, _ = skills_sync_harnesses()
	if filepath.base(rp) != "SKILL.md" do return true
	raw, rerr := os.read_entire_file(rp, context.temp_allocator)
	if rerr != nil do return true
	if msg := skill_file_problem(string(raw)); msg != "" {
		window_toast(fmt.tprintf("%s/SKILL.md: %s (not exported until it's fixed)", filepath.base(filepath.dir(rp)), msg), err = true)
	}
	return true
}

// What Settings' Save of a SKILL.md refused (Skill_Write, Skill_Patch): front matter that can't be
// read, a description too long, or text the write scan refuses. "" when none. Such a skill is not
// exported (skills_sync_harnesses_locked) until it is fixed.
skill_file_problem :: proc(raw: string) -> string {
	meta, _, ok, ferr := skill_parse_frontmatter(raw)
	if !ok do return ferr != "" ? ferr : "its front matter can't be read"
	if len(meta.description) > SKILL_DESC_MAX do return fmt.tprintf("description exceeds %d bytes", SKILL_DESC_MAX)
	return memory_scan_write_text_opts(raw, SKILL_BODY_MAX, allow_tabs = true)
}

// The skills whose SKILL.md has a problem (skill_file_problem), as of the last scan, in folder order.
skills_problems :: proc(allocator := context.temp_allocator) -> []Skill_Problem {
	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)
	_, _ = skills_scan_all_locked(context.temp_allocator)
	out := make([]Skill_Problem, len(skills_snapshot.problems), allocator)
	for p, i in skills_snapshot.problems {
		out[i] = {strings.clone(p.name, allocator), strings.clone(p.path, allocator), strings.clone(p.message, allocator)}
	}
	return out
}

CLAUDE_GLOBAL_PLUGIN_JSON :: "{\"name\":\"deckhand-skills\",\"description\":\"Deckhand-managed shared skills\",\"version\":\"1.0.0\"}\n"
CLAUDE_PROJECT_PLUGIN_JSON :: "{\"name\":\"deckhand-project-skills\",\"description\":\"Deckhand project-scoped skills\",\"version\":\"1.0.0\"}\n"
COPILOT_GLOBAL_PLUGIN_JSON :: "{\"name\":\"deckhand-skills\",\"description\":\"Deckhand-managed shared skills\",\"version\":\"1.0.0\",\"skills\":\"skills/\"}\n"
COPILOT_PROJECT_PLUGIN_JSON :: "{\"name\":\"deckhand-project-skills\",\"description\":\"Deckhand project-scoped skills\",\"version\":\"1.0.0\",\"skills\":\"skills/\"}\n"
AGY_GLOBAL_PLUGIN_JSON :: "{\"name\":\"deckhand-skills\"}\n"
AGY_GLOBAL_HOOKS_JSON :: `{"deckhand-memory":{"SessionStart":[{"type":"command","command":"if [ \"${DECKHAND_AGY_ACP:-}\" = \"1\" ] || [ -z \"${DECKHAND_CLI:-}\" ] || [ ! -x \"$DECKHAND_CLI\" ]; then cat >/dev/null 2>&1; printf '{}'; else exec \"$DECKHAND_CLI\" hook agy-session-start; fi","timeout":10}],"PostToolUse":[{"matcher":"read_file|view_file","hooks":[{"type":"command","command":"if [ \"${DECKHAND_AGY_ACP:-}\" = \"1\" ] || [ -z \"${DECKHAND_CLI:-}\" ] || [ ! -x \"$DECKHAND_CLI\" ]; then cat >/dev/null 2>&1; printf '{}'; else exec \"$DECKHAND_CLI\" hook agy-post-tool-use; fi","timeout":5}]}]},"deckhand-subagents":{"PreToolUse":[{"matcher":"invoke_subagent|run_workflow","hooks":[{"type":"command","command":"if [ \"${DECKHAND_AGY_ACP:-}\" = \"1\" ] || [ -z \"${DECKHAND_CLI:-}\" ] || [ ! -x \"$DECKHAND_CLI\" ]; then cat >/dev/null 2>&1; printf '{\"decision\":\"allow\"}'; else exec \"$DECKHAND_CLI\" hook agy-subagent-pre; fi","timeout":5}]}],"PostToolUse":[{"matcher":"invoke_subagent|manage_subagents|run_workflow","hooks":[{"type":"command","command":"if [ \"${DECKHAND_AGY_ACP:-}\" = \"1\" ] || [ -z \"${DECKHAND_CLI:-}\" ] || [ ! -x \"$DECKHAND_CLI\" ]; then cat >/dev/null 2>&1; printf '{}'; else exec \"$DECKHAND_CLI\" hook agy-subagent-post; fi","timeout":5}]}],"Stop":[{"type":"command","command":"if [ \"${DECKHAND_AGY_ACP:-}\" = \"1\" ] || [ -z \"${DECKHAND_CLI:-}\" ] || [ ! -x \"$DECKHAND_CLI\" ]; then cat >/dev/null 2>&1; printf '{}'; else exec \"$DECKHAND_CLI\" hook agy-stop; fi","timeout":5}]}}` + "\n"

@(private = "file")
skills_sync_skill_map_locked :: proc(
	real_export: string,
	target_skills_dir: string,
	skill_map: map[string]Skill_Record,
	manifests: map[string]Skill_Asset_Manifest,
) -> string {
	real_dir, derr := memory_ensure_dir_nofollow(target_skills_dir)
	if derr != "" do return derr

	skill_cleanup_stale_exports(real_export, real_dir, skill_map)

	first_err := ""
	for name, rec in skill_map {
		content := skill_format_export_markdown(rec.meta, rec.body, context.temp_allocator)
		src_dir := filepath.dir(rec.abs_path)
		if eok, eerr := skill_export_dir_atomic(real_export, real_dir, name, content, src_dir, rec.meta.created_by, manifests); !eok {
			if first_err == "" do first_err = eerr
		}
	}
	return first_err
}

@(private = "package")
skills_sync_harnesses_locked :: proc(export_root := "") -> (active_count: int, err: string) {
	root := export_root != "" ? strings.trim_right(export_root, "/") : skills_harness_export_root()
	if root == "" do return 0, ""

	records, serr := skills_scan_all_locked(context.temp_allocator)
	if serr != "" do return 0, serr

	// Split active, valid-scope, non-model-scoped skills into global vs project-scoped,
	// and track live non-archived user/agent skills vs explicitly archived skills for
	// orphan manifest pruning (never prune a manifest merely because SKILL.md failed to parse mid-edit).
	pi_explicit := make(map[string]Skill_Record, context.temp_allocator)
	pi_explicit_projects := make(map[string]map[string]Skill_Record, context.temp_allocator)
	global_exportable := make([dynamic]Skill_Record, 0, len(records), context.temp_allocator)
	project_exportable := make([dynamic]Skill_Record, 0, len(records), context.temp_allocator)
	live_trustable_slugs := make(map[string]bool, len(records), context.temp_allocator)
	prune_parsed_slugs := make(map[string]bool, len(records), context.temp_allocator)
	for rec in records {
		if (rec.meta.created_by == "user" || rec.meta.created_by == "agent") && rec.effective_status != "archived" && rec.meta.status != "archived" {
			live_trustable_slugs[rec.meta.name] = true
		} else {
			prune_parsed_slugs[rec.meta.name] = true
		}
		if rec.effective_status == "archived" || rec.meta.scope.invalid || rec.problem != "" || len(rec.meta.scope.models) > 0 do continue
		if rec.effective_status != "active" {
			// Pi can request a draft by name. Never add it to a discovery mount.
			if len(rec.meta.scope.projects) == 0 && scope_matches(rec.meta.scope, "", "pi", "") do pi_explicit[rec.meta.name] = rec
			for project in rec.meta.scope.projects {
				canon := skills_canonical_cwd(project)
				if canon == "" || !scope_matches(rec.meta.scope, canon, "pi", "") do continue
				h := skill_project_hash(canon)
				if h not_in pi_explicit_projects do pi_explicit_projects[h] = make(map[string]Skill_Record, context.temp_allocator)
				selected := pi_explicit_projects[h]
				selected[rec.meta.name] = rec
				pi_explicit_projects[h] = selected
			}
			continue
		}
		if len(rec.meta.scope.projects) > 0 {
			append(&project_exportable, rec)
		} else {
			append(&global_exportable, rec)
		}
	}
	active_count = len(global_exportable) + len(project_exportable)

	real_export, rerr := memory_ensure_dir_nofollow(root)
	if rerr != "" do return active_count, rerr

	manifests := skills_asset_manifests_load_locked(context.temp_allocator)
	if len(manifests) > 0 {
		sdir := skills_store_dir(context.temp_allocator)
		stale_keys := make([dynamic]string, 0, 4, context.temp_allocator)
		for slug in manifests {
			if live_trustable_slugs[slug] do continue
			if prune_parsed_slugs[slug] {
				append(&stale_keys, slug)
				continue
			}
			// Not in parsed records: only prune if <notes_root>/skills/<slug>/SKILL.md is actually absent on disk.
			if sdir != "" {
				md_path := fmt.tprintf("%s/%s/SKILL.md", sdir, slug)
				st: posix.stat_t
				if posix.lstat(strings.clone_to_cstring(md_path, context.temp_allocator), &st) != .OK && posix.errno() == .ENOENT && !ledger_reserved(fmt.tprintf("skill:%s", slug), md_path) {
					append(&stale_keys, slug)
				}
			}
		}
		if len(stale_keys) > 0 {
			for slug in stale_keys {
				delete_key(&manifests, slug)
			}
			_, _ = skills_asset_manifests_save_locked(manifests)
		}
	}

	// 0. Remove legacy pre-2a <export_root>/claude/ directory if present (symlink-safe).
	legacy_claude := fmt.tprintf("%s/claude", real_export)
	if os.is_dir(legacy_claude) && !memory_is_symlink_path(legacy_claude) {
		skill_remove_tree_nofollow(real_export, legacy_claude)
	}

	first_err := skills_sync_skill_map_locked(real_export, fmt.tprintf("%s/pi-explicit", real_export), pi_explicit, manifests)
	explicit_projects := fmt.tprintf("%s/pi-explicit-projects", real_export)
	explicit_keep := make(map[string]bool, context.temp_allocator)
	for h, skill_map in pi_explicit_projects {
		explicit_keep[h] = true
		if err := skills_sync_skill_map_locked(real_export, fmt.tprintf("%s/%s", explicit_projects, h), skill_map, manifests); err != "" && first_err == "" do first_err = err
	}
	if os.is_dir(explicit_projects) && !memory_is_symlink_path(explicit_projects) do skill_cleanup_stale_project_dirs(real_export, explicit_projects, explicit_keep)

	// 1. Global pi & codex exports: <export_root>/{pi,codex}/<slug>/SKILL.md (+ trusted assets).
	for harness in ([2]string{"pi", "codex"}) {
		hdir := fmt.tprintf("%s/%s", real_export, harness)
		harness_set := make(map[string]Skill_Record, len(global_exportable), context.temp_allocator)
		for rec in global_exportable {
			if scope_matches(rec.meta.scope, "", harness, "") {
				harness_set[rec.meta.name] = rec
			}
		}
		if herr := skills_sync_skill_map_locked(real_export, hdir, harness_set, manifests); herr != "" && first_err == "" {
			first_err = herr
		}
	}

	// 2. Global Claude plugin export:
	//    <export_root>/claude-plugin/.claude-plugin/plugin.json (name: "deckhand-skills")
	//    <export_root>/claude-plugin/skills/<slug>/SKILL.md (+ trusted assets)
	claude_global_set := make(map[string]Skill_Record, len(global_exportable), context.temp_allocator)
	for rec in global_exportable {
		if scope_matches(rec.meta.scope, "", "claude", "") {
			claude_global_set[rec.meta.name] = rec
		}
	}
	claude_plugin_dir := fmt.tprintf("%s/claude-plugin", real_export)
	if len(claude_global_set) > 0 {
		real_cp, cperr := memory_ensure_dir_nofollow(claude_plugin_dir)
		if cperr != "" {
			if first_err == "" do first_err = cperr
		} else {
			manifest_path := fmt.tprintf("%s/.claude-plugin/plugin.json", real_cp)
			cur_m, cur_m_ok, _ := memory_read_text_nofollow(manifest_path, context.temp_allocator)
			m_ok := true
			m_err := ""
			if !cur_m_ok || cur_m != CLAUDE_GLOBAL_PLUGIN_JSON {
				m_ok, m_err = memory_write_atomic(real_export, manifest_path, CLAUDE_GLOBAL_PLUGIN_JSON)
			}
			if !m_ok {
				if first_err == "" do first_err = m_err
			} else if cerr := skills_sync_skill_map_locked(real_export, fmt.tprintf("%s/skills", real_cp), claude_global_set, manifests); cerr != "" && first_err == "" {
				first_err = cerr
			}
		}
	} else if os.is_dir(claude_plugin_dir) && !memory_is_symlink_path(claude_plugin_dir) {
		skill_remove_tree_nofollow(real_export, claude_plugin_dir)
	}

	// 2b. Global Antigravity plugin export:
	//     <export_root>/agy-plugin/plugin.json (name: "deckhand-skills")
	//     <export_root>/agy-plugin/hooks.json  (SessionStart + PostToolUse hooks)
	//     <export_root>/agy-plugin/skills/<slug>/SKILL.md (+ trusted assets)
	//     ALWAYS write plugin.json & hooks.json (even when 0 agy skills exist) so standalone
	//     agy tabs always receive Deckhand instructions and Loaded Memory via SessionStart.
	agy_global_set := make(map[string]Skill_Record, len(global_exportable), context.temp_allocator)
	for rec in global_exportable {
		if scope_matches(rec.meta.scope, "", "agy", "") {
			agy_global_set[rec.meta.name] = rec
		}
	}
	agy_plugin_dir := fmt.tprintf("%s/agy-plugin", real_export)
	real_ap, aperr := memory_ensure_dir_nofollow(agy_plugin_dir)
	if aperr != "" {
		if first_err == "" do first_err = aperr
	} else {
		ap_manifest := fmt.tprintf("%s/plugin.json", real_ap)
		cur_am, cur_am_ok, _ := memory_read_text_nofollow(ap_manifest, context.temp_allocator)
		am_ok := true
		am_err := ""
		if !cur_am_ok || cur_am != AGY_GLOBAL_PLUGIN_JSON {
			am_ok, am_err = memory_write_atomic(real_export, ap_manifest, AGY_GLOBAL_PLUGIN_JSON)
		}
		if !am_ok && first_err == "" do first_err = am_err

		ap_hooks := fmt.tprintf("%s/hooks.json", real_ap)
		cur_ah, cur_ah_ok, _ := memory_read_text_nofollow(ap_hooks, context.temp_allocator)
		ah_ok := true
		ah_err := ""
		if !cur_ah_ok || cur_ah != AGY_GLOBAL_HOOKS_JSON {
			ah_ok, ah_err = memory_write_atomic(real_export, ap_hooks, AGY_GLOBAL_HOOKS_JSON)
		}
		if !ah_ok && first_err == "" do first_err = ah_err

		if aerr := skills_sync_skill_map_locked(real_export, fmt.tprintf("%s/skills", real_ap), agy_global_set, manifests); aerr != "" && first_err == "" {
			first_err = aerr
		}
	}

	// 2c. Global Copilot plugin export:
	//     <export_root>/copilot-plugin/plugin.json (name: "deckhand-skills", skills: "skills/")
	//     <export_root>/copilot-plugin/skills/<slug>/SKILL.md (+ trusted assets)
	copilot_global_set := make(map[string]Skill_Record, len(global_exportable), context.temp_allocator)
	for rec in global_exportable {
		if scope_matches(rec.meta.scope, "", "copilot", "") {
			copilot_global_set[rec.meta.name] = rec
		}
	}
	copilot_plugin_dir := fmt.tprintf("%s/copilot-plugin", real_export)
	if len(copilot_global_set) > 0 {
		real_cop, coperr := memory_ensure_dir_nofollow(copilot_plugin_dir)
		if coperr != "" {
			if first_err == "" do first_err = coperr
		} else {
			cop_manifest := fmt.tprintf("%s/plugin.json", real_cop)
			cur_cm, cur_cm_ok, _ := memory_read_text_nofollow(cop_manifest, context.temp_allocator)
			cm_ok := true
			cm_err := ""
			if !cur_cm_ok || cur_cm != COPILOT_GLOBAL_PLUGIN_JSON {
				cm_ok, cm_err = memory_write_atomic(real_export, cop_manifest, COPILOT_GLOBAL_PLUGIN_JSON)
			}
			if !cm_ok {
				if first_err == "" do first_err = cm_err
			} else if cerr := skills_sync_skill_map_locked(real_export, fmt.tprintf("%s/skills", real_cop), copilot_global_set, manifests); cerr != "" && first_err == "" {
				first_err = cerr
			}
		}
	} else if os.is_dir(copilot_plugin_dir) && !memory_is_symlink_path(copilot_plugin_dir) {
		skill_remove_tree_nofollow(real_export, copilot_plugin_dir)
	}

	// 3. Project-scoped exports derived directly from active skills' scope.projects
	//    (never reads unsynchronized state.projects, safe on background memory_sync_worker!).
	pi_proj_keep := make(map[string]bool, 8, context.temp_allocator)
	claude_proj_keep := make(map[string]bool, 8, context.temp_allocator)
	agy_proj_keep := make(map[string]bool, 8, context.temp_allocator)
	copilot_proj_keep := make(map[string]bool, 8, context.temp_allocator)

	if len(project_exportable) > 0 {
		seen_proj_roots := make(map[string]bool, len(project_exportable), context.temp_allocator)
		for rec in project_exportable {
			for raw_p in rec.meta.scope.projects {
				canon := skills_canonical_cwd(raw_p, context.temp_allocator)
				if canon == "" || seen_proj_roots[canon] do continue
				seen_proj_roots[canon] = true
				phash := skill_project_hash(canon, context.temp_allocator)
				if phash == "" do continue

				// pi-projects/<hash>/<slug>/SKILL.md
				pi_pset := make(map[string]Skill_Record, len(project_exportable), context.temp_allocator)
				for cand in project_exportable {
					if scope_matches(cand.meta.scope, canon, "pi", "") {
						pi_pset[cand.meta.name] = cand
					}
				}
				if len(pi_pset) > 0 {
					pi_proj_keep[phash] = true
					pdir := fmt.tprintf("%s/pi-projects/%s", real_export, phash)
					if perr := skills_sync_skill_map_locked(real_export, pdir, pi_pset, manifests); perr != "" && first_err == "" {
						first_err = perr
					}
				}

				// claude-projects/<hash>/.claude-plugin/plugin.json + skills/<slug>/SKILL.md
				cl_pset := make(map[string]Skill_Record, len(project_exportable), context.temp_allocator)
				for cand in project_exportable {
					if scope_matches(cand.meta.scope, canon, "claude", "") {
						cl_pset[cand.meta.name] = cand
					}
				}
				if len(cl_pset) > 0 {
					claude_proj_keep[phash] = true
					cdir := fmt.tprintf("%s/claude-projects/%s", real_export, phash)
					real_cdir, cderr := memory_ensure_dir_nofollow(cdir)
					if cderr != "" {
						if first_err == "" do first_err = cderr
					} else {
						cmanifest := fmt.tprintf("%s/.claude-plugin/plugin.json", real_cdir)
						cur_cm, cur_cm_ok, _ := memory_read_text_nofollow(cmanifest, context.temp_allocator)
						cm_ok := true
						cm_err := ""
						if !cur_cm_ok || cur_cm != CLAUDE_PROJECT_PLUGIN_JSON {
							cm_ok, cm_err = memory_write_atomic(real_export, cmanifest, CLAUDE_PROJECT_PLUGIN_JSON)
						}
						if !cm_ok {
							if first_err == "" do first_err = cm_err
						} else if cerr := skills_sync_skill_map_locked(real_export, fmt.tprintf("%s/skills", real_cdir), cl_pset, manifests); cerr != "" && first_err == "" {
							first_err = cerr
						}
					}
				}

				// agy-projects/<hash>/skills/<slug>/SKILL.md
				agy_pset := make(map[string]Skill_Record, len(project_exportable), context.temp_allocator)
				for cand in project_exportable {
					if scope_matches(cand.meta.scope, canon, "agy", "") {
						agy_pset[cand.meta.name] = cand
					}
				}
				if len(agy_pset) > 0 {
					agy_proj_keep[phash] = true
					adir := fmt.tprintf("%s/agy-projects/%s/skills", real_export, phash)
					if aerr := skills_sync_skill_map_locked(real_export, adir, agy_pset, manifests); aerr != "" && first_err == "" {
						first_err = aerr
					}
				}

				// copilot-projects/<hash>/plugin.json + skills/<slug>/SKILL.md
				cop_pset := make(map[string]Skill_Record, len(project_exportable), context.temp_allocator)
				for cand in project_exportable {
					if scope_matches(cand.meta.scope, canon, "copilot", "") {
						cop_pset[cand.meta.name] = cand
					}
				}
				if len(cop_pset) > 0 {
					copilot_proj_keep[phash] = true
					cpdir := fmt.tprintf("%s/copilot-projects/%s", real_export, phash)
					real_cpdir, cpderr := memory_ensure_dir_nofollow(cpdir)
					if cpderr != "" {
						if first_err == "" do first_err = cpderr
					} else {
						cpmanifest := fmt.tprintf("%s/plugin.json", real_cpdir)
						cur_cpm, cur_cpm_ok, _ := memory_read_text_nofollow(cpmanifest, context.temp_allocator)
						cpm_ok := true
						cpm_err := ""
						if !cur_cpm_ok || cur_cpm != COPILOT_PROJECT_PLUGIN_JSON {
							cpm_ok, cpm_err = memory_write_atomic(real_export, cpmanifest, COPILOT_PROJECT_PLUGIN_JSON)
						}
						if !cpm_ok {
							if first_err == "" do first_err = cpm_err
						} else if cperr2 := skills_sync_skill_map_locked(real_export, fmt.tprintf("%s/skills", real_cpdir), cop_pset, manifests); cperr2 != "" && first_err == "" {
							first_err = cperr2
						}
					}
				}
			}
		}
	}

	pi_projects_root := fmt.tprintf("%s/pi-projects", real_export)
	if os.is_dir(pi_projects_root) && !memory_is_symlink_path(pi_projects_root) {
		skill_cleanup_stale_project_dirs(real_export, pi_projects_root, pi_proj_keep)
	}
	claude_projects_root := fmt.tprintf("%s/claude-projects", real_export)
	if os.is_dir(claude_projects_root) && !memory_is_symlink_path(claude_projects_root) {
		skill_cleanup_stale_project_dirs(real_export, claude_projects_root, claude_proj_keep)
	}
	agy_projects_root := fmt.tprintf("%s/agy-projects", real_export)
	if os.is_dir(agy_projects_root) && !memory_is_symlink_path(agy_projects_root) {
		skill_cleanup_stale_project_dirs(real_export, agy_projects_root, agy_proj_keep)
	}
	copilot_projects_root := fmt.tprintf("%s/copilot-projects", real_export)
	if os.is_dir(copilot_projects_root) && !memory_is_symlink_path(copilot_projects_root) {
		skill_cleanup_stale_project_dirs(real_export, copilot_projects_root, copilot_proj_keep)
	}

	claude_reload_mark_skills_dirty()
	return active_count, first_err
}

// ---- command handlers ----

// Returns a snapshot of all non-archived/all skill records under <notes_root>/skills/ (thread-safe).
@(private = "package")
skills_list_records :: proc(allocator := context.temp_allocator) -> (records: [dynamic]Skill_Record, err: string) {
	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)
	return skills_scan_all_locked(allocator)
}

// Counts draft skills under <notes_root>/skills/ (used by atlas_overview).
skill_draft_count :: proc() -> int {
	sync.lock(&skills_mu)
	records, serr := skills_scan_all_locked(context.temp_allocator)
	sync.unlock(&skills_mu)
	if serr != "" do return 0
	n := 0
	for rec in records {
		if rec.effective_status == "draft" do n += 1
	}
	return n
}

// Secondary execution harness for pi tabs running an Antigravity provider model
// (`antigravity/*` or `antigravity-<name>/*`), which execute through agy's profile and
// load Deckhand's agy plugin export. Empty when model is unknown or for other providers
// (including claude-bridge*).
@(private = "package")
skill_model_via_harness :: proc(harness, model: string) -> string {
	if harness != "pi" do return ""
	m := strings.trim_space(model)
	slash := strings.index_byte(m, '/')
	if slash <= 0 do return ""
	prov := strings.to_lower(m[:slash], context.temp_allocator)
	if prov == "antigravity" || strings.has_prefix(prov, "antigravity-") {
		return "agy"
	}
	return ""
}

// Whether a skill's scope matches a session with (project_root, harness, via_harness, model).
// When via_harness is non-empty (e.g. a pi tab running an antigravity/* model -> "agy"),
// a skill matches if its scope matches either harness OR via_harness.
@(private = "package")
skill_scope_matches_session :: proc(scope: Artifact_Scope, project_root, harness, via_harness, model: string) -> bool {
	if scope_matches(scope, project_root, harness, model) do return true
	if via_harness != "" && via_harness != harness && scope_matches(scope, project_root, via_harness, model) do return true
	return false
}

// Shared predicate for whether a Deckhand skill is in scope for a session and receivable
// by it (via static harness export, error-time recovery, or prompt-time recall): any non-archived
// skill (active, draft, stale) whose scope matches (project_root, harness[/via_harness], model).
// Used by scoped skills_inventory_apply and memory_recall_apply (which further narrows
// trigger=="prompt" to project-scoped active, model-scoped active, and draft skills — excluding
// globally exported active skills already in <available_skills> and stale skills).
@(private = "package")
skill_receivable_by_session :: proc(rec: Skill_Record, project_root, harness, model: string, via_harness := "") -> bool {
	if rec.effective_status == "archived" || rec.meta.status == "archived" do return false
	return skill_scope_matches_session(rec.meta.scope, project_root, harness, via_harness, model)
}

@(private = "package")
Skill_Session_Scope :: struct {
	scoped:       bool,
	session:      ^Open_Session,
	project_root: string, // canonical repo root (linked worktrees map to main repo)
	harness:      string, // normalized harness word ("pi", "claude", "codex", "agy", "copilot")
	via_harness:  string, // secondary harness when pi runs an antigravity/* model ("agy"), else ""
	model:        string, // tab model when known in core, else ""
}

// Resolves project-tab caller scoping for skills_inventory and skill_list, reusing
// memory_caller_project_session, scope_resolve_caller, and skills_canonical_cwd.
// Non-project callers (.UI, .Control, .Internal, .Script, Home .Panel) return scoped = false.
@(private = "package")
skills_resolve_caller_scope :: proc(
	caller: Caller,
	req_project_id: u64,
	other_project_err: string,
	allocator := context.temp_allocator,
) -> (sc: Skill_Session_Scope, err: string) {
	s, is_proj := memory_caller_project_session(caller)
	if !is_proj {
		return {}, ""
	}
	if s == nil {
		return {}, "calling tab has no session"
	}
	if req_project_id != 0 && req_project_id != s.project_id {
		return {}, other_project_err
	}
	cs := scope_resolve_caller(caller, s.project_id, "", "")
	raw_cwd := cs.project_root != "" ? cs.project_root : s.cwd
	if raw_cwd == "" && s.project_id != 0 {
		if p := find_project(s.project_id); p != nil {
			raw_cwd = p.cwd
		}
	}
	proj_root := raw_cwd != "" ? skills_canonical_cwd(raw_cwd, allocator) : ""
	harness := scope_normalize_harness(cs.harness)
	return Skill_Session_Scope{
		scoped       = true,
		session      = s,
		project_root = proj_root,
		harness      = harness,
		via_harness  = skill_model_via_harness(harness, cs.model),
		model        = cs.model,
	}, ""
}

// Writes `,"scope_projects":[...]` (and `,"scope_projects_other":N` when scoped and entries
// targeting other projects were withheld). Unscoped callers emit all entries unchanged.
@(private = "package")
skill_write_scope_projects_json :: proc(b: ^strings.Builder, projects: []string, sess_scope: Skill_Session_Scope) {
	strings.write_string(b, `,"scope_projects":[`)
	if !sess_scope.scoped {
		for sp, si in projects {
			if si > 0 do strings.write_byte(b, ',')
			json_quote(b, sp)
		}
		strings.write_byte(b, ']')
		return
	}
	actual_canon := scope_canonical_repo_root(sess_scope.project_root, context.temp_allocator)
	emitted := 0
	withheld := 0
	for sp in projects {
		if scope_project_entry_matches(sp, actual_canon) {
			if emitted > 0 do strings.write_byte(b, ',')
			json_quote(b, sp)
			emitted += 1
		} else {
			withheld += 1
		}
	}
	strings.write_byte(b, ']')
	if withheld > 0 {
		fmt.sbprintf(b, `,"scope_projects_other":%d`, withheld)
	}
}

skill_list_apply :: proc(c: Skill_List, caller: Caller) -> (Result, bool) {
	status_filter := strings.to_lower(strings.trim_space(c.status), context.temp_allocator)
	if status_filter != "" && !skill_status_ok(status_filter) {
		return fail("status must be draft, active, stale, or archived"), false
	}

	sess_scope, sc_err := skills_resolve_caller_scope(caller, 0, "project tabs can only list skills for their own project", context.temp_allocator)
	if sc_err != "" do return fail(sc_err), false

	sync.lock(&skills_mu)
	records, serr := skills_scan_all_locked(context.temp_allocator)
	sync.unlock(&skills_mu)
	if serr != "" do return fail(serr), false

	active_count := 0
	draft_count := 0
	b := strings.builder_make(context.temp_allocator)
	strings.write_byte(&b, '{')
	if sess_scope.scoped {
		strings.write_string(&b, `"scope":"session","project":`); json_quote(&b, sess_scope.project_root)
		strings.write_string(&b, `,"harness":`); json_quote(&b, sess_scope.harness)
		if sess_scope.via_harness != "" {
			strings.write_string(&b, `,"via":`); json_quote(&b, sess_scope.via_harness)
		}
		strings.write_byte(&b, ',')
	}
	strings.write_string(&b, `"skills":[`)
	n := 0
	for rec in records {
		if sess_scope.scoped && !skill_scope_matches_session(rec.meta.scope, sess_scope.project_root, sess_scope.harness, sess_scope.via_harness, sess_scope.model) {
			continue
		}
		if rec.effective_status == "active" do active_count += 1
		if rec.effective_status == "draft" do draft_count += 1
		if status_filter != "" && rec.effective_status != status_filter do continue
		if n > 0 do strings.write_byte(&b, ',')
		strings.write_byte(&b, '{')
		strings.write_string(&b, `"name":`); json_quote(&b, rec.meta.name)
		strings.write_string(&b, `,"description":`); json_quote(&b, memory_redact(rec.meta.description))
		fmt.sbprintf(&b, `,"version":%d`, rec.meta.version)
		strings.write_string(&b, `,"created_by":`); json_quote(&b, rec.meta.created_by)
		strings.write_string(&b, `,"status":`); json_quote(&b, rec.effective_status)
		fmt.sbprintf(&b, `,"always_listed":%v,"locked":%v,"pinned":%v,"usage_count":%d,"last_used_ts":%d`,
			rec.always_listed, rec.meta.locked, rec.meta.pinned, rec.meta.usage_count, rec.meta.last_used_ts)
		strings.write_string(&b, `,"evidence":`); json_quote(&b, memory_redact(rec.meta.evidence))
		strings.write_string(&b, `,"path":`); json_quote(&b, rec.rel_path)
		skill_write_scope_projects_json(&b, rec.meta.scope.projects, sess_scope)
		strings.write_string(&b, `,"scope_harnesses":[`)
		for sh, si in rec.meta.scope.harnesses {
			if si > 0 do strings.write_byte(&b, ',')
			json_quote(&b, sh)
		}
		strings.write_string(&b, `],"scope_models":[`)
		for sm, si in rec.meta.scope.models {
			if si > 0 do strings.write_byte(&b, ',')
			json_quote(&b, sm)
		}
		fmt.sbprintf(&b, `],"scope_invalid":%v`, rec.meta.scope.invalid)
		strings.write_byte(&b, '}')
		n += 1
	}
	fmt.sbprintf(&b, `],"active_count":%d,"draft_count":%d,"total":%d}}`, active_count, draft_count, n)
	return {ok = true, data = strings.to_string(b)}, false
}

skill_lint_apply :: proc(c: Skill_Lint, caller: Caller) -> (Result, bool) {
	issues, ok := skill_lint_markdown(c.content)
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"ok":%v,"issues":[`, ok)
	for iss, i in issues {
		if i > 0 do strings.write_byte(&b, ',')
		json_quote(&b, iss)
	}
	strings.write_string(&b, "]}")
	return {ok = true, data = strings.to_string(b)}, false
}

@(private = "package")
skill_commit_ledger_and_sync :: proc(skills_dir, abs_path, name, next_raw, prev_raw: string, prev_exists: bool, who, why, summary: string, sync_harnesses := true, patch: Ledger_Operation = .Replace) -> (cid: u64, err: string) {
	edit := skill_file_edit(skills_dir, abs_path, name, next_raw, prev_raw, prev_exists, who, why, summary, patch)
	return skill_commit_edit_and_sync(edit, sync_harnesses)
}

@(private = "file")
skill_file_edit :: proc(skills_dir, abs_path, name, next_raw, prev_raw: string, prev_exists: bool, who, why, summary: string, patch: Ledger_Operation = .Replace) -> Ledger_File_Edit {
	return {
		root = skills_dir, before = prev_raw, after = next_raw, exists = prev_exists,
		baseline_why = "initial pre-write snapshot",
		item = {id = fmt.tprintf("skill:%s", name), kind = .Skill, path = abs_path, who = who, why = why, diff_summary = summary, skill_patch = patch},
	}
}

@(private = "file")
skill_commit_edit_and_sync :: proc(edit: Ledger_File_Edit, sync_harnesses: bool, review: ^Proposal_Patch_Review = nil) -> (cid: u64, err: string) {
	if review != nil do cid, err = proposal_commit_patch(review, edit)
	else do cid, err = ledger_commit_files([]Ledger_File_Edit{edit})
	if err != "" do return 0, err

	// Release writer exclusion before cache, index and harness work.
	skills_snapshot_invalidate_locked()
	memory_sync_trigger()
	if sync_harnesses {
		_, _ = skills_sync_harnesses_locked()
	}
	return cid, ""
}

skill_write_apply :: proc(c: Skill_Write, caller: Caller, agent_proposed := false) -> (Result, bool) {
	is_local := memory_is_local_user(caller)
	op := strings.to_lower(strings.trim_space(c.op), context.temp_allocator)
	switch op {
	case "add", "update", "archive", "unarchive":
	case:
		return fail("op must be add, update, archive, or unarchive"), false
	}

	name := strings.trim_space(c.name)
	if !skill_name_ok(name) {
		return fail("invalid skill name (must match [a-z0-9][a-z0-9_-]{0,63})"), false
	}

	if !is_local && !atlas_learning_active() {
		return fail("Atlas learning is off or paused"), false
	}

	if (c.locked || c.unlock) && !is_local {
		return fail("only the local user can lock or unlock skills"), false
	}
	if c.locked && c.unlock {
		return fail("cannot set both locked and unlock"), false
	}

	dial := safety_dial_of(.Atlas_Skills)
	if !is_local && dial == .Strict {
		return fail("strict mode requires user approval for skill writes"), false
	}

	raw_dir := skills_store_dir()
	if raw_dir == "" do return fail("notes root is not configured"), false
	skills_dir, derr := memory_ensure_dir_nofollow(raw_dir)
	if derr != "" do return fail(derr), false

	abs_path, rel_path, perr := skills_resolve_file_path(skills_dir, name)
	if perr != "" do return fail(perr), false

	if op == "update" || op == "archive" || op == "unarchive" {
		if c.expected_version <= 0 {
			return fail("expected_version (> 0) is required for compare-and-swap on update, archive, and unarchive"), false
		}
	}

	who := memory_who_label(caller)
	why := strings.trim_space(c.why)
	if why == "" do why = fmt.tprintf("skill_write %s %s", op, name)

	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)

	// Daily agent write cap
	if !is_local {
		recent := ledger_count_recent_changes(.Skill, 86400, exclude_user = true)
		if recent >= skill_daily_agent_cap {
			return fail(fmt.tprintf("daily skill write limit reached (%d/%d changes in 24h)", recent, skill_daily_agent_cap)), false
		}
	}

	prev_raw, prev_exists, rerr := memory_read_text_nofollow(abs_path)
	if rerr != "" do return fail(rerr), false

	existing_meta: Skill_Meta
	existing_body := ""
	if prev_exists {
		fm_ok: bool
		fm_err: string
		existing_meta, existing_body, fm_ok, fm_err = skill_parse_frontmatter(prev_raw)
		if !fm_ok do return fail(fmt.tprintf("existing SKILL.md has invalid frontmatter: %s", fm_err)), false
	}

	next_meta: Skill_Meta
	next_body := ""
	summary := ""

	switch op {
	case "add":
		if prev_exists {
			return fail(fmt.tprintf("skill %q already exists; use op=update with expected_version=%d", name, existing_meta.version)), false
		}
		desc := strings.trim_space(c.description)
		if desc == "" do return fail("description is required for op=add"), false
		if len(desc) > SKILL_DESC_MAX do return fail(fmt.tprintf("description exceeds %d bytes", SKILL_DESC_MAX)), false
		if serr := memory_scan_write_text_opts(desc, SKILL_DESC_MAX, allow_tabs = false); serr != "" {
			return fail(serr), false
		}
		ev := strings.trim_space(c.evidence)
		if ev != "" {
			if serr := memory_scan_write_text_opts(ev, SKILL_EVIDENCE_MAX, allow_tabs = false); serr != "" {
				return fail(serr), false
			}
		}
		next_body = strings.trim_space(c.body)
		if next_body == "" do return fail("body is required for op=add"), false
		parsed_scope, scope_err := scope_parse_csv_fields(c.scope_projects, c.scope_harnesses, c.scope_models)
		if scope_err != "" do return fail(scope_err), false

		created_by := (is_local && !agent_proposed) ? "user" : "agent"
		next_meta = Skill_Meta{
			name                    = name,
			description             = desc,
			version                 = 1,
			created_by              = created_by,
			status                  = is_local ? "active" : "draft",
			locked                  = is_local && c.locked,
			pinned                  = false,
			evidence                = ev,
			allow_atlas_patches     = created_by == "agent",
			allow_atlas_patches_set = true,
			scope                   = parsed_scope,
		}
		summary = fmt.tprintf("add skill:%s v1 (%s)", name, next_meta.status)

	case "update":
		if !prev_exists {
			return fail(fmt.tprintf("skill %q not found", name)), false
		}
		if existing_meta.version != c.expected_version {
			return fail(fmt.tprintf("version conflict: expected v%d, current is v%d", c.expected_version, existing_meta.version)), false
		}
		if existing_meta.locked && !is_local {
			return fail("skill is locked; only the local user can edit or unlock it"), false
		}
		if !is_local && dial == .Balanced && existing_meta.created_by == "user" {
			return fail("balanced mode refuses agent edits to user-owned skills"), false
		}

		next_meta = existing_meta
		next_meta.name = name
		next_meta.version += 1
		if desc := strings.trim_space(c.description); desc != "" {
			if len(desc) > SKILL_DESC_MAX do return fail(fmt.tprintf("description exceeds %d bytes", SKILL_DESC_MAX)), false
			if serr := memory_scan_write_text_opts(desc, SKILL_DESC_MAX, allow_tabs = false); serr != "" {
				return fail(serr), false
			}
			next_meta.description = desc
		}
		if ev := strings.trim_space(c.evidence); ev != "" {
			if serr := memory_scan_write_text_opts(ev, SKILL_EVIDENCE_MAX, allow_tabs = false); serr != "" {
				return fail(serr), false
			}
			next_meta.evidence = ev
		}
		has_sp := strings.trim_space(c.scope_projects) != ""
		has_sh := strings.trim_space(c.scope_harnesses) != ""
		has_sm := strings.trim_space(c.scope_models) != ""
		if existing_meta.scope.invalid {
			// Fail closed: never clear an invalid scope via partial update.
			if !has_sp || !has_sh || !has_sm {
				return fail(`existing skill has invalid scope_* frontmatter; update must explicitly provide scope_projects, scope_harnesses, and scope_models (use "*" to clear an axis)`), false
			}
			sp, _, e1 := scope_parse_update_axis("scope_projects", c.scope_projects)
			if e1 != "" do return fail(e1), false
			sh, _, e2 := scope_parse_update_axis("scope_harnesses", c.scope_harnesses)
			if e2 != "" do return fail(e2), false
			sm, _, e3 := scope_parse_update_axis("scope_models", c.scope_models)
			if e3 != "" do return fail(e3), false
			next_meta.scope = Artifact_Scope{
				projects  = sp,
				harnesses = sh,
				models    = sm,
			}
		} else if has_sp || has_sh || has_sm {
			if has_sp {
				sp, _, e1 := scope_parse_update_axis("scope_projects", c.scope_projects)
				if e1 != "" do return fail(e1), false
				next_meta.scope.projects = sp
			}
			if has_sh {
				sh, _, e2 := scope_parse_update_axis("scope_harnesses", c.scope_harnesses)
				if e2 != "" do return fail(e2), false
				next_meta.scope.harnesses = sh
			}
			if has_sm {
				sm, _, e3 := scope_parse_update_axis("scope_models", c.scope_models)
				if e3 != "" do return fail(e3), false
				next_meta.scope.models = sm
			}
		}
		if is_local {
			if c.locked do next_meta.locked = true
			else if c.unlock do next_meta.locked = false
		} else {
			// Agent updates ALWAYS reset status back to draft until re-graduated or approved by user.
			next_meta.status = "draft"
		}
		next_body = strings.trim_space(c.body) != "" ? strings.trim_space(c.body) : existing_body
		summary = fmt.tprintf("update skill:%s v%d", name, next_meta.version)

	case "archive":
		if !prev_exists {
			return fail(fmt.tprintf("skill %q not found", name)), false
		}
		if existing_meta.version != c.expected_version {
			return fail(fmt.tprintf("version conflict: expected v%d, current is v%d", c.expected_version, existing_meta.version)), false
		}
		if existing_meta.locked && !is_local {
			return fail("skill is locked; only the local user can archive it"), false
		}
		if !is_local && dial == .Balanced && existing_meta.created_by == "user" {
			return fail("balanced mode refuses agent archiving of user-owned skills"), false
		}
		next_meta = existing_meta
		next_meta.name = name
		next_meta.version += 1
		next_meta.status = "archived"
		next_meta.pinned = false
		next_body = existing_body
		summary = fmt.tprintf("archive skill:%s v%d", name, next_meta.version)

	case "unarchive":
		if !prev_exists {
			return fail(fmt.tprintf("skill %q not found", name)), false
		}
		if existing_meta.version != c.expected_version {
			return fail(fmt.tprintf("version conflict: expected v%d, current is v%d", c.expected_version, existing_meta.version)), false
		}
		if existing_meta.status != "archived" {
			return fail(fmt.tprintf("skill %q is not archived", name)), false
		}
		if existing_meta.locked && !is_local {
			return fail("skill is locked; only the local user can unarchive it"), false
		}
		if !is_local && dial == .Balanced && existing_meta.created_by == "user" {
			return fail("balanced mode refuses agent unarchiving of user-owned skills"), false
		}
		next_meta = existing_meta
		next_meta.name = name
		next_meta.version += 1
		next_meta.status = is_local ? "active" : "draft"
		next_body = existing_body
		summary = fmt.tprintf("unarchive skill:%s v%d (%s)", name, next_meta.version, next_meta.status)
	}

	next_raw := skill_format_markdown(next_meta, next_body)

	// Write safety scan on full rendered SKILL.md for all add/update writes.
	if op == "add" || op == "update" {
		if serr := memory_scan_write_text_opts(next_raw, SKILL_BODY_MAX, allow_tabs = true); serr != "" {
			return fail(serr), false
		}
		// Deterministic no-model skill linter for agent-written or agent-proposed skills.
		if !is_local || agent_proposed {
			issues, lint_ok := skill_lint_markdown(next_raw)
			if !lint_ok {
				return fail(fmt.tprintf("skill lint failed: %s", strings.join(issues, "; ", context.temp_allocator))), false
			}
		}
	}

	ledger_who := agent_proposed ? "atlas" : who
	cid, cerr := skill_commit_ledger_and_sync(skills_dir, abs_path, name, next_raw, prev_raw, prev_exists, ledger_who, why, summary, sync_harnesses = op != "add")
	if cerr != "" do return fail(cerr), false

	// On fresh op=add, unconditionally purge any stale skill-stats.json entry (e.g. from prior removal
	// or manual disk deletion) BEFORE syncing harnesses so a new draft can never inherit stale graduation.
	if op == "add" {
		stats := skills_stats_load_locked(context.temp_allocator)
		if _, has := stats[name]; has {
			delete_key(&stats, name)
			_, _ = skills_stats_save_locked(stats)
		}
		_, _ = skills_sync_harnesses_locked()
	} else if op == "update" || op == "unarchive" {
		// Reset curator first_seen_ts when a skill is revised or unarchived outside the curator.
		stats := skills_stats_load_locked(context.temp_allocator)
		if st, has := stats[name]; has && st.first_seen_ts > 0 {
			st.first_seen_ts = 0
			stats[name] = st
			_, _ = skills_stats_save_locked(stats)
		}
	}

	// Balanced mode announces agent skill writes via notification (+ Change Log via ledger above).
	if !is_local && dial == .Balanced {
		notify_info("Atlas Skills", fmt.tprintf("%s (%s)", summary, who))
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_byte(&b, '{')
	strings.write_string(&b, `"name":`); json_quote(&b, next_meta.name)
	fmt.sbprintf(&b, `,"version":%d`, next_meta.version)
	strings.write_string(&b, `,"status":`); json_quote(&b, next_meta.status)
	strings.write_string(&b, `,"created_by":`); json_quote(&b, next_meta.created_by)
	fmt.sbprintf(&b, `,"locked":%v,"pinned":%v`, next_meta.locked, next_meta.pinned)
	strings.write_string(&b, `,"path":`); json_quote(&b, rel_path)
	fmt.sbprintf(&b, `,"change_id":%d}}`, cid)
	return {ok = true, data = strings.to_string(b)}, false
}

// Dedicated hash-pinned approval path for additive skill patches.
// Runs under skills_mu and NEVER routes through local-caller skill_write_apply (so locked
// skills are strictly refused even when approved by the local user).
@(private = "package")
skill_patch_approve :: proc(
	name, op, patch_text, expected_base_hash, why: string,
	allocator := context.temp_allocator,
	review: ^Proposal_Patch_Review = nil,
) -> Result {
	clean_name := strings.trim_space(name)
	if !skill_name_ok(clean_name) {
		return fail("invalid skill name (must match [a-z0-9][a-z0-9_-]{0,63})")
	}
	clean_op := strings.trim_space(op)
	if clean_op != "append_step" && clean_op != "append_recovery" {
		return fail("unsupported skill patch op (must be append_step or append_recovery)")
	}
	pin_hash := strings.to_lower(strings.trim_space(expected_base_hash), context.temp_allocator)
	if pin_hash == "" {
		return fail("skill patch approval requires a base_hash (stale)")
	}

	raw_dir := skills_store_dir()
	if raw_dir == "" do return fail("notes root is not configured")
	skills_dir, derr := memory_ensure_dir_nofollow(raw_dir)
	if derr != "" do return fail(derr)

	abs_path, rel_path, perr := skills_resolve_file_path(skills_dir, clean_name)
	if perr != "" do return fail(perr)

	clean_why := strings.trim_space(why)
	if clean_why == "" do clean_why = fmt.tprintf("skill patch %s (%s)", clean_name, clean_op)

	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)

	// Even a refused linked decision must let Refresh see metadata edits that
	// preserved mtime and size. Only the live file authorizes this write.
	if review != nil do skills_snapshot_invalidate_locked()
	prev_raw, prev_exists, rerr := memory_read_text_nofollow(abs_path)
	if rerr != "" do return fail(rerr)
	if !prev_exists do return fail(fmt.tprintf("skill %q not found", clean_name))

	existing_meta, existing_body, fm_ok, fm_err := skill_parse_frontmatter(prev_raw, context.temp_allocator)
	if !fm_ok do return fail(fmt.tprintf("existing SKILL.md has invalid frontmatter: %s", fm_err))
	if existing_meta.status == "archived" {
		return fail(fmt.tprintf("cannot patch archived skill %q", clean_name))
	}
	if existing_meta.locked {
		return fail(fmt.tprintf("skill %q is locked; unlock it before applying this edit", clean_name))
	}
	if !existing_meta.allow_atlas_patches {
		return fail(fmt.tprintf("skill %q does not allow automatic Atlas patches", clean_name))
	}
	if existing_meta.scope.invalid {
		return fail(fmt.tprintf("cannot patch skill %q with invalid scope_* frontmatter", clean_name))
	}

	cur_hash := skill_body_sha256(existing_body, context.temp_allocator)
	if review != nil {
		if existing_meta.name != clean_name do return fail("Skill name changed since review")
		review.scope = existing_meta.scope
		if review.card.patch_attempt != "" {
			if cur_hash != pin_hash do return fail("Skill changed since receipt review. Refresh Inbox.")
			cid, err := proposal_commit_patch(review)
			if err != "" do return fail(err)
			if !review.receipted do return fail("Case receipt not confirmed. Refresh Inbox and check Activity & Audit.")
			review.change_id = cid
			return {ok = true, data = fmt.tprintf(`{{"change_id":%d,"receipt_only":true}}`, cid)}
		}
	}
	if review != nil && (cur_hash != review.card.skill_base_hash || existing_meta.version != review.card.skill_base_version) {
		return fail(PATCH_BASE_CHANGED)
	}
	if cur_hash != pin_hash {
		return fail("skill changed since preview (stale): refresh Inbox and review the updated diff")
	}

	next_body, _, proj_err := skill_patch_project(existing_body, clean_op, patch_text)
	if proj_err != "" do return fail(proj_err)

	next_meta := existing_meta
	next_meta.name = clean_name
	next_meta.version += 1

	next_raw := skill_format_markdown(next_meta, next_body, context.temp_allocator)
	if serr := memory_scan_write_text_opts(next_raw, SKILL_BODY_MAX, allow_tabs = true); serr != "" {
		return fail(serr)
	}

	// Seal the *prior* draft's graduation in the operation before planning.
	read_error := false
	stats := skills_stats_load_locked(context.temp_allocator, read_error = &read_error)
	if read_error do return fail("cannot read skill usage stats")
	prior := skill_stat_for_file(stats[clean_name], existing_meta.version, ledger_payload_hash(LEDGER_FILE_DOMAIN, prev_raw, context.temp_allocator))
	carry := existing_meta.status == "draft" && skill_effective_status(existing_meta, prior) == "active"
	summary := fmt.tprintf("patch skill:%s %s v%d", clean_name, clean_op, next_meta.version)
	edit := skill_file_edit(skills_dir, abs_path, clean_name, next_raw, prev_raw, true, "atlas", clean_why, summary, carry ? .Skill_Patch_Carry : .Skill_Patch)
	cid, cerr := skill_commit_edit_and_sync(edit, true, review)
	if cerr != "" do return fail(cerr)
	if review != nil do review.change_id = cid

	if _, has := stats[clean_name]; has {
		st := skill_stat_for_file(prior, next_meta.version, ledger_payload_hash(LEDGER_FILE_DOMAIN, next_raw, context.temp_allocator))
		st.first_seen_ts = 0
		if carry do st.graduated_version = next_meta.version
		stats[clean_name] = st
		if saved, err := skills_stats_save_locked(stats); !saved {
			if review == nil do return fail(fmt.tprintf("patch applied; cannot save usage stats: %s", err))
			review.warning = "Patch applied, but usage stats could not be saved."
		}
		if carry do _, _ = skills_sync_harnesses_locked()
	}

	next_hash := skill_body_sha256(next_body, context.temp_allocator)
	b := strings.builder_make(allocator)
	strings.write_byte(&b, '{')
	strings.write_string(&b, `"name":`); json_quote(&b, next_meta.name)
	fmt.sbprintf(&b, `,"version":%d`, next_meta.version)
	strings.write_string(&b, `,"status":`); json_quote(&b, next_meta.status)
	strings.write_string(&b, `,"created_by":`); json_quote(&b, next_meta.created_by)
	strings.write_string(&b, `,"body_hash":`); json_quote(&b, next_hash)
	strings.write_string(&b, `,"path":`); json_quote(&b, rel_path)
	fmt.sbprintf(&b, `,"change_id":%d}}`, cid)
	return {ok = true, data = strings.to_string(b)}
}

skill_graduate_apply :: proc(c: Skill_Graduate, caller: Caller) -> (Result, bool) {
	name := strings.trim_space(c.name)
	if !skill_name_ok(name) {
		return fail("invalid skill name (must match [a-z0-9][a-z0-9_-]{0,63})"), false
	}

	raw_dir := skills_store_dir()
	if raw_dir == "" do return fail("notes root is not configured"), false
	skills_dir, derr := memory_ensure_dir_nofollow(raw_dir)
	if derr != "" do return fail(derr), false

	abs_path, rel_path, perr := skills_resolve_file_path(skills_dir, name)
	if perr != "" do return fail(perr), false

	who := memory_who_label(caller)
	why := strings.trim_space(c.why)
	if why == "" do why = fmt.tprintf("graduate skill:%s", name)

	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)

	prev_raw, prev_exists, rerr := memory_read_text_nofollow(abs_path)
	if rerr != "" do return fail(rerr), false
	if !prev_exists do return fail(fmt.tprintf("skill %q not found", name)), false

	meta, body, fm_ok, fm_err := skill_parse_frontmatter(prev_raw)
	if !fm_ok do return fail(fm_err), false
	if c.expected_version > 0 && meta.version != c.expected_version {
		return fail(fmt.tprintf("version conflict: expected v%d, current is v%d", c.expected_version, meta.version)), false
	}
	if meta.status == "archived" {
		return fail("cannot graduate an archived skill"), false
	}
	if meta.scope.invalid {
		return fail("cannot graduate a skill with invalid scope_* frontmatter; fix or replace scope first"), false
	}

	stats := skills_stats_load_locked(context.temp_allocator)
	if st, has := stats[name]; has {
		if st.usage_count > meta.usage_count do meta.usage_count = st.usage_count
		if st.last_used_ts > meta.last_used_ts do meta.last_used_ts = st.last_used_ts
	}

	meta.name = name
	meta.version += 1
	meta.status = "active"
	if c.pinned do meta.pinned = true

	next_raw := skill_format_markdown(meta, body)
	summary := fmt.tprintf("graduate skill:%s v%d (active%s)", name, meta.version, meta.pinned ? ", pinned" : "")
	cid, cerr := skill_commit_ledger_and_sync(skills_dir, abs_path, name, next_raw, prev_raw, prev_exists, who, why, summary)
	if cerr != "" do return fail(cerr), false

	// Reset curator first_seen_ts when a skill is graduated so its idle clock starts fresh.
	if st, has := stats[name]; has && st.first_seen_ts > 0 {
		st.first_seen_ts = 0
		stats[name] = st
		_, _ = skills_stats_save_locked(stats)
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_byte(&b, '{')
	strings.write_string(&b, `"name":`); json_quote(&b, meta.name)
	fmt.sbprintf(&b, `,"version":%d,"status":"active","pinned":%v,"usage_count":%d`, meta.version, meta.pinned, meta.usage_count)
	strings.write_string(&b, `,"path":`); json_quote(&b, rel_path)
	fmt.sbprintf(&b, `,"change_id":%d}}`, cid)
	return {ok = true, data = strings.to_string(b)}, false
}

skill_record_use_apply :: proc(c: Skill_Record_Use, caller: Caller) -> (Result, bool) {
	is_local := memory_is_local_user(caller)
	if !is_local && !atlas_learning_active() {
		return fail("Atlas learning is off or paused"), false
	}

	name := strings.trim_space(c.name)
	if !skill_name_ok(name) {
		return fail("invalid skill name (must match [a-z0-9][a-z0-9_-]{0,63})"), false
	}
	trigger := strings.to_lower(strings.trim_space(c.trigger), context.temp_allocator)
	if trigger != "agent" && trigger != "user" {
		return fail("trigger must be agent or user"), false
	}
	if !is_local && trigger == "user" {
		return fail("non-local callers cannot set trigger=user"), false
	}
	harness := strings.to_lower(strings.trim_space(c.harness), context.temp_allocator)
	if harness != "pi" && harness != "claude" && harness != "codex" && harness != "agy" && harness != "copilot" {
		return fail("harness must be pi, claude, codex, agy, or copilot"), false
	}
	if math.is_nan(c.cost_delta_usd) || math.is_inf(c.cost_delta_usd, 0) || c.cost_delta_usd < 0 {
		return fail("cost_delta_usd must be a non-negative finite number"), false
	}

	raw_dir := skills_store_dir()
	if raw_dir == "" do return fail("notes root is not configured"), false
	skills_dir, derr := memory_ensure_dir_nofollow(raw_dir)
	if derr != "" do return fail(derr), false

	abs_path, _, perr := skills_resolve_file_path(skills_dir, name)
	if perr != "" do return fail(perr), false

	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)

	if ledger_reserved(fmt.tprintf("skill:%s", name), abs_path) do return fail("skill Undo is pending"), false
	raw_skill, exists, rerr := memory_read_text_nofollow(abs_path)
	if rerr != "" do return fail(rerr), false
	if !exists do return fail(fmt.tprintf("skill %q not found", name)), false

	meta, _, fm_ok, fm_err := skill_parse_frontmatter(raw_skill)
	if !fm_ok do return fail(fm_err), false
	if meta.status == "archived" do return fail("cannot record use of an archived skill"), false

	ver := c.version > 0 ? c.version : meta.version
	now_t := time.now()
	now_unix := time.time_to_unix(now_t)

	// 1. Append strictly privacy-safe usage event to <data_dir>/metrics/skill-usage.jsonl.
	//    NEVER stores prompt text, arguments, or file contents!
	mdir := skills_metrics_dir()
	if mdir == "" do return fail("data directory is not available"), false
	if _, merr := memory_ensure_dir_nofollow(mdir); merr != "" {
		return fail(merr), false
	}
	log_path := skills_usage_log_path()
	eb := strings.builder_make(context.temp_allocator)
	strings.write_string(&eb, `{"ts":`); json_quote(&eb, log_stamp(now_t))
	strings.write_string(&eb, `,"skill":`); json_quote(&eb, name)
	fmt.sbprintf(&eb, `,"version":%d`, ver)
	strings.write_string(&eb, `,"trigger":`); json_quote(&eb, trigger)
	strings.write_string(&eb, `,"harness":`); json_quote(&eb, harness)
	fmt.sbprintf(&eb, `,"cost_delta_usd":%.6f}}`, c.cost_delta_usd)
	memory_metrics_append_to(log_path, strings.to_string(eb))

	// 2. Update dynamic usage counters in <data_dir>/metrics/skill-stats.json (NOT SKILL.md!)
	//    so ledger_check never flags usage bumps as out_of_band.
	stats := skills_stats_load_locked(context.temp_allocator)
	next_stat, graduated := skill_stat_record_use(stats[name], meta, raw_skill, ver, now_unix)
	stats[name] = next_stat
	if sok, serr := skills_stats_save_locked(stats); !sok {
		return fail(serr), false
	}

	eff_status := skill_effective_status(meta, next_stat)
	if graduated {
		_, _ = skills_sync_harnesses_locked()
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_byte(&b, '{')
	strings.write_string(&b, `"skill":`); json_quote(&b, name)
	fmt.sbprintf(&b, `,"version":%d,"usage_count":%d,"last_used_ts":%d`, ver, next_stat.usage_count, now_unix)
	strings.write_string(&b, `,"status":`); json_quote(&b, eff_status)
	fmt.sbprintf(&b, `,"graduated":%v}}`, graduated)
	return {ok = true, data = strings.to_string(b)}, false
}

// ---- Codex transcript skill usage tracking (bounded, deduplicated per (session_id, slug)) ----

SKILLS_CODEX_SEEN_MAX :: 4096

@(private = "file")
skills_codex_seen_path :: proc(allocator := context.temp_allocator) -> string {
	d := skills_metrics_dir(context.temp_allocator)
	if d == "" do return ""
	return fmt.aprintf("%s/codex-skill-seen.txt", d, allocator = allocator)
}

@(private = "file")
skills_sanitize_codex_session_id :: proc(raw: string, allocator := context.temp_allocator) -> string {
	s := strings.trim_space(raw)
	if s == "" do return ""
	ok_chars := len(s) <= 128
	if ok_chars {
		for i in 0 ..< len(s) {
			c := s[i]
			if !((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '-' || c == '_' || c == '.' || c == ':') {
				ok_chars = false
				break
			}
		}
	}
	if ok_chars do return strings.clone(s, allocator)
	return skill_body_sha256(s, allocator)
}

// Adds raw_dir's raw, fs_real and ~/... shortened forms to out (deduplicated, no trailing "/").
@(private = "file")
skills_add_root_variants :: proc(out: ^[dynamic]string, raw_dir, home, real_home: string, alloc: runtime.Allocator) {
	add_root :: proc(out: ^[dynamic]string, p: string, alloc: runtime.Allocator) {
		t := strings.trim_right(strings.trim_space(p), "/")
		if t == "" do return
		for ex in out^ {
			if ex == t do return
		}
		append(out, strings.clone(t, alloc))
	}
	if raw_dir == "" do return
	raw_clean := strings.trim_right(raw_dir, "/")
	real_clean := strings.trim_right(fs_real(raw_clean), "/")
	for cand in ([2]string{raw_clean, real_clean}) {
		if cand == "" do continue
		add_root(out, cand, alloc)
		if home != "" && strings.has_prefix(cand, fmt.tprintf("%s/", home)) {
			add_root(out, fmt.tprintf("~/%s", cand[len(home) + 1:]), alloc)
		}
		if real_home != "" && strings.has_prefix(cand, fmt.tprintf("%s/", real_home)) {
			add_root(out, fmt.tprintf("~/%s", cand[len(real_home) + 1:]), alloc)
		}
	}
}

// Returns the deduplicated canonical Deckhand-managed skill roots that Codex sessions may read:
//   - <notes_root>/skills (raw, fs_real, and ~/... shortened forms)
//   - <data_dir>/harness-skills/codex (raw, fs_real, and ~/... shortened forms)
// Thread-safe: called from background Codex transcript indexing.
@(private = "package")
skills_codex_managed_roots :: proc(allocator := context.temp_allocator) -> []string {
	out := make([dynamic]string, 0, 8, allocator)
	home := strings.trim_right(os.get_env("HOME", context.temp_allocator), "/")
	real_home := home != "" ? strings.trim_right(fs_real(home), "/") : ""

	sync.lock(&skills_mu)
	sdir := skills_store_dir(context.temp_allocator)
	exp_root := skills_harness_export_root(context.temp_allocator)
	sync.unlock(&skills_mu)

	skills_add_root_variants(&out, sdir, home, real_home, allocator)
	if exp_root != "" {
		skills_add_root_variants(&out, fmt.tprintf("%s/codex", strings.trim_right(exp_root, "/")), home, real_home, allocator)
	}
	return out[:]
}

// The Deckhand-managed skill roots a Copilot skill.invoked path may name, kept apart by layout:
//   - notes_roots:  <notes_root>/skills            (<root>/<slug>/SKILL.md)
//   - export_roots: <data_dir>/harness-skills      (<root>/<harness>/<slug>/SKILL.md or
//                                                    <root>/<plugin>/skills/<slug>/SKILL.md)
// Each in raw, fs_real and ~/... shortened forms. Thread-safe: called from background indexing.
@(private = "package")
skills_copilot_managed_roots :: proc(allocator := context.temp_allocator) -> (notes_roots, export_roots: []string) {
	notes := make([dynamic]string, 0, 4, allocator)
	exports := make([dynamic]string, 0, 4, allocator)
	home := strings.trim_right(os.get_env("HOME", context.temp_allocator), "/")
	real_home := home != "" ? strings.trim_right(fs_real(home), "/") : ""

	sync.lock(&skills_mu)
	sdir := skills_store_dir(context.temp_allocator)
	exp_root := skills_harness_export_root(context.temp_allocator)
	sync.unlock(&skills_mu)

	skills_add_root_variants(&notes, sdir, home, real_home, allocator)
	skills_add_root_variants(&exports, exp_root, home, real_home, allocator)
	return notes[:], exports[:]
}

// Records deduplicated Codex skill usage (at most once per (codex_session_id, slug)).
// Persists a bounded plain-text seen table (<data_dir>/metrics/codex-skill-seen.txt, 0600 O_NOFOLLOW
// atomic rename) so re-indexing the same .jsonl / .jsonl.zst session NEVER double-counts usage or
// falsely auto-graduates a draft skill. Only slugs with an existing, non-archived managed SKILL.md
// under <notes_root>/skills/ are recorded.
@(private = "package")
skills_record_codex_session_uses :: proc(session_id: string, slugs: []string, harness := "codex") -> (recorded: int) {
	if len(slugs) == 0 || !atlas_learning_active() do return 0
	clean_sid := skills_sanitize_codex_session_id(session_id, context.temp_allocator)
	if clean_sid == "" do return 0

	// Deduplicate & validate candidate slugs before taking skills_mu.
	uniq_slugs := make([dynamic]string, 0, len(slugs), context.temp_allocator)
	seen_in := make(map[string]bool, len(slugs), context.temp_allocator)
	for raw_slug in slugs {
		slug := strings.trim_space(raw_slug)
		if !skill_name_ok(slug) || seen_in[slug] do continue
		seen_in[slug] = true
		append(&uniq_slugs, slug)
	}
	if len(uniq_slugs) == 0 do return 0

	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)

	raw_dir := skills_store_dir(context.temp_allocator)
	mdir := skills_metrics_dir(context.temp_allocator)
	seen_path := skills_codex_seen_path(context.temp_allocator)
	if raw_dir == "" || mdir == "" || seen_path == "" do return 0

	skills_dir, derr := memory_ensure_dir_nofollow(raw_dir)
	if derr != "" do return 0
	if _, merr := memory_ensure_dir_nofollow(mdir); merr != "" do return 0

	// Load bounded plain-text seen pairs ("<session_id>\t<slug>") without any JSON parser.
	seen_lines := make([dynamic]string, 0, 64, context.temp_allocator)
	seen_set := make(map[string]bool, 64, context.temp_allocator)
	if raw_seen, exists, rerr := memory_read_text_nofollow(seen_path, context.temp_allocator); rerr == "" && exists {
		for ln in strings.split_lines(raw_seen, context.temp_allocator) {
			t := strings.trim_space(ln)
			if t == "" || seen_set[t] do continue
			tab := strings.index_byte(t, '\t')
			if tab <= 0 || tab + 1 >= len(t) do continue
			seen_set[t] = true
			append(&seen_lines, t)
		}
	}

	// Fast path: if every candidate (session_id, slug) is already recorded, do zero writes.
	pending_slugs := make([dynamic]string, 0, len(uniq_slugs), context.temp_allocator)
	for slug in uniq_slugs {
		key := fmt.tprintf("%s\t%s", clean_sid, slug)
		if !seen_set[key] {
			append(&pending_slugs, slug)
		}
	}
	if len(pending_slugs) == 0 do return 0
	if _, ready := ledger_authority(); !ready do return 0

	stats := skills_stats_load_locked(context.temp_allocator)
	log_path := skills_usage_log_path(context.temp_allocator)
	now_t := time.now()
	now_unix := time.time_to_unix(now_t)
	now_stamp := log_stamp(now_t)
	any_graduated := false

	for slug in pending_slugs {
		abs_path, _, perr := skills_resolve_file_path(skills_dir, slug)
		if perr != "" do continue
		if ledger_reserved(fmt.tprintf("skill:%s", slug), abs_path) do continue
		raw_skill, exists, rerr := memory_read_text_nofollow(abs_path, context.temp_allocator)
		if rerr != "" || !exists do continue
		meta, _, fm_ok, _ := skill_parse_frontmatter(raw_skill, context.temp_allocator)
		if !fm_ok || meta.status == "archived" do continue

		// Record seen key first in memory so we persist idempotency atomically.
		key := fmt.tprintf("%s\t%s", clean_sid, slug)
		seen_set[key] = true
		append(&seen_lines, key)

		// Append privacy-safe usage event to skill-usage.jsonl (harness = "codex" or "copilot").
		eb := strings.builder_make(context.temp_allocator)
		strings.write_string(&eb, `{"ts":`); json_quote(&eb, now_stamp)
		strings.write_string(&eb, `,"skill":`); json_quote(&eb, slug)
		fmt.sbprintf(&eb, `,"version":%d`, max(1, meta.version))
		strings.write_string(&eb, `,"trigger":"agent","harness":`); json_quote(&eb, harness)
		strings.write_string(&eb, `,"cost_delta_usd":0.000000}`)
		memory_metrics_append_to(log_path, strings.to_string(eb))

		// Update dynamic usage stats in skill-stats.json (never modifies SKILL.md).
		next_stat, graduated := skill_stat_record_use(stats[slug], meta, raw_skill, meta.version, now_unix)
		stats[slug] = next_stat
		if graduated do any_graduated = true
		recorded += 1
	}

	if recorded == 0 do return 0

	// Persist bounded seen table first (keep newest SKILLS_CODEX_SEEN_MAX entries) so re-indexing
	// is strictly idempotent, then persist skill-stats.json and sync harnesses on graduation.
	start_idx := len(seen_lines) > SKILLS_CODEX_SEEN_MAX ? len(seen_lines) - SKILLS_CODEX_SEEN_MAX : 0
	sb := strings.builder_make(context.temp_allocator)
	for ln in seen_lines[start_idx:] {
		strings.write_string(&sb, ln)
		strings.write_byte(&sb, '\n')
	}
	_, _ = memory_write_atomic(mdir, seen_path, strings.to_string(sb))
	_, _ = skills_stats_save_locked(stats)
	if any_graduated {
		_, _ = skills_sync_harnesses_locked()
	}
	return recorded
}

// ---- prompt-time no-model recall (memory_recall, <= 600 chars) ----

@(private = "file")
memory_recall_empty_result :: proc() -> Result {
	return {ok = true, data = `{"ok":true,"context":"","hits":[],"chars":0}`}
}

@(private = "file")
memory_recall_extract_project_tag :: proc(text: string) -> string {
	idx := strings.index(text, "project:")
	if idx < 0 do return ""
	rest := text[idx + 8:]
	end := 0
	for end < len(rest) {
		c := rest[end]
		if c == ' ' || c == ']' || c == '\t' || c == '\n' || c == '\r' do break
		end += 1
	}
	return strings.to_lower(rest[:end], context.temp_allocator)
}

@(private = "file")
memory_recall_filter_project_lines :: proc(body, scope_proj_tag, raw_proj_tag: string, caller_scope: Caller_Runtime_Scope) -> (filtered: string, any_kept: bool) {
	lines := strings.split_lines(body, context.temp_allocator)
	b := strings.builder_make(context.temp_allocator)
	kept := 0
	for l in lines {
		lt := strings.trim_space(l)
		if lt == "" do continue
		if scope_proj_tag != "" {
			ptag := memory_recall_extract_project_tag(lt)
			if ptag != "" && ptag != scope_proj_tag && (raw_proj_tag == "" || ptag != raw_proj_tag) do continue
		}
		if inline_sc, has_inline := scope_parse_inline_tag(lt); has_inline {
			if !scope_matches(inline_sc, caller_scope.project_root, caller_scope.harness, caller_scope.model) {
				continue
			}
		}
		if kept > 0 do strings.write_byte(&b, '\n')
		strings.write_string(&b, lt)
		kept += 1
	}
	return strings.to_string(b), kept > 0
}

@(private = "file")
memory_recall_skill_slug_from_title :: proc(title: string) -> string {
	t := strings.trim_prefix(title, "skills/")
	if slash := strings.index_byte(t, '/'); slash > 0 {
		slug := t[:slash]
		if skill_name_ok(slug) do return slug
	}
	return ""
}

@(private = "file")
memory_recall_like_prefix_escape :: proc(dir: string) -> string {
	trimmed := strings.trim_right(dir, "/")
	if trimmed == "" do return ""
	b := strings.builder_make(context.temp_allocator)
	for i in 0 ..< len(trimmed) {
		ch := trimmed[i]
		if ch == '\\' || ch == '%' || ch == '_' {
			strings.write_byte(&b, '\\')
		}
		strings.write_byte(&b, ch)
	}
	strings.write_string(&b, "/%")
	return strings.to_string(b)
}

@(private = "file")
memory_recall_dir_like_pattern :: proc() -> string {
	mem_dir := memory_store_dir(context.temp_allocator)
	if mem_dir == "" do return ""
	raw_recall := fmt.tprintf("%s/recall", strings.trim_right(mem_dir, "/"))
	real_recall := fs_real(raw_recall)
	if real_recall == "" {
		if real_mem := fs_real(mem_dir); real_mem != "" {
			real_recall = fmt.tprintf("%s/recall", strings.trim_right(real_mem, "/"))
		} else if notes := memory_notes_root_dir(context.temp_allocator); notes != "" {
			if real_notes := fs_real(notes); real_notes != "" {
				real_recall = fmt.tprintf("%s/memory/recall", strings.trim_right(real_notes, "/"))
			}
		}
	}
	if real_recall == "" do real_recall = raw_recall
	return memory_recall_like_prefix_escape(real_recall)
}

@(private = "file")
memory_recall_is_stopword :: proc(low: string) -> bool {
	switch low {
	case "the", "and", "for", "are", "but", "not", "you", "all", "can", "had", "her", "was", "one", "our", "out",
	     "has", "his", "how", "its", "may", "new", "now", "old", "see", "two", "way", "who", "did", "get", "let",
	     "put", "say", "she", "too", "use", "any", "ask", "big", "day", "got", "hey", "yes", "yet", "why",
	     "that", "this", "with", "from", "have", "were", "what", "when", "will", "your", "they", "them", "then",
	     "than", "into", "just", "some", "more", "very", "been", "also", "here", "does", "make", "need", "want",
	     "tell", "show", "help", "like", "know", "take", "come", "good", "look", "only", "over", "such", "well",
	     "work", "back", "give", "most", "much", "same", "used", "using", "okay", "sure", "fine", "done",
	     "about", "after", "again", "being", "could", "every", "first", "going", "great", "might", "never",
	     "other", "right", "shall", "since", "still", "thank", "thanks", "their", "there", "these", "thing",
	     "think", "those", "under", "where", "which", "while", "would", "please", "should", "really", "before":
		return true
	}
	return false
}

@(private = "file")
memory_recall_words :: proc(text: string) -> []string {
	out := make([dynamic]string, 0, 16, context.temp_allocator)
	cur := strings.builder_make(context.temp_allocator)
	flush := proc(b: ^strings.Builder, out: ^[dynamic]string) {
		if strings.builder_len(b^) == 0 do return
		append(out, strings.clone(strings.to_string(b^), context.temp_allocator))
		strings.builder_reset(b)
	}
	for r in text {
		if (r >= 'a' && r <= 'z') || (r >= '0' && r <= '9') {
			strings.write_rune(&cur, r)
		} else if r >= 'A' && r <= 'Z' {
			strings.write_rune(&cur, r + ('a' - 'A'))
		} else if r >= 0x80 && (unicode.is_letter(r) || unicode.is_digit(r)) {
			strings.write_rune(&cur, unicode.to_lower(r))
		} else {
			flush(&cur, &out)
		}
	}
	flush(&cur, &out)
	return out[:]
}

@(private = "file")
memory_recall_meaningful_tokens :: proc(tokens: []string) -> []string {
	out := make([dynamic]string, 0, len(tokens), context.temp_allocator)
	seen := make(map[string]bool, len(tokens), context.temp_allocator)
	for tok in tokens {
		for low in memory_recall_words(tok) {
			if len(low) < 3 || memory_recall_is_stopword(low) do continue
			if seen[low] do continue
			seen[low] = true
			append(&out, low)
		}
	}
	return out[:]
}

MEMORY_RECALL_BM25_FLOOR :: -2.5
MEMORY_RECALL_IDF_MIN_DOCS :: 10
MEMORY_RECALL_PROMPT_MAX_BYTES :: 4096
MEMORY_RECALL_MAX_PATH_TOKENS :: 64
MEMORY_RECALL_MAX_PATH_SUFFIXES :: 8

@(private = "file")
Recall_Curated_Count_Cache :: struct {
	mu:         sync.Mutex,
	path_buf:   [512]u8,
	path_len:   int,
	sync_gen:   u64,
	total_docs: int,
}

@(private = "file")
recall_curated_count_cache: Recall_Curated_Count_Cache

@(private = "file")
memory_recall_token_matches_word :: proc(tok, word: string) -> bool {
	if tok == word do return true
	if len(tok) >= 6 && len(word) >= 6 && (strings.has_prefix(word, tok) || strings.has_prefix(tok, word)) {
		return true
	}
	return false
}

// Counts curated_fts rows ('memory' and 'skill' chunks) using the leading `kind` column of
// idx_chunks_scope (avoiding full transcript table scans) and caches the result per (db_path, sync_gen).
@(private = "file")
memory_recall_curated_doc_count :: proc(db: ^sq.DB, db_path: string) -> int {
	if db == nil do return 0
	sync_gen := memory_sync_completed_gen()
	if sync_gen > 0 && db_path != "" && len(db_path) <= len(recall_curated_count_cache.path_buf) {
		sync.lock(&recall_curated_count_cache.mu)
		hit := recall_curated_count_cache.sync_gen == sync_gen &&
			recall_curated_count_cache.path_len == len(db_path) &&
			string(recall_curated_count_cache.path_buf[:recall_curated_count_cache.path_len]) == db_path
		cached := recall_curated_count_cache.total_docs
		sync.unlock(&recall_curated_count_cache.mu)
		if hit do return cached
	}

	total_docs := 0
	cnt_stmt, cerr := sq.prepare(db, "SELECT COUNT(*) FROM chunks WHERE kind IN ('memory', 'skill')")
	if cerr != "" || cnt_stmt == nil do return 0
	if sq.step(cnt_stmt) == sq.ROW {
		total_docs = int(sq.column_int64(cnt_stmt, 0))
	}
	sq.finalize(cnt_stmt)

	if sync_gen > 0 && db_path != "" && len(db_path) <= len(recall_curated_count_cache.path_buf) {
		sync.lock(&recall_curated_count_cache.mu)
		copy(recall_curated_count_cache.path_buf[:len(db_path)], db_path)
		recall_curated_count_cache.path_len = len(db_path)
		recall_curated_count_cache.sync_gen = sync_gen
		recall_curated_count_cache.total_docs = total_docs
		sync.unlock(&recall_curated_count_cache.mu)
	}
	return total_docs
}

@(private = "file")
memory_recall_filter_corpus_idf :: proc(db: ^sq.DB, db_path: string, meaningful: []string) -> (filtered: []string, total_docs: int) {
	if db == nil || len(meaningful) == 0 do return meaningful, 0
	total_docs = memory_recall_curated_doc_count(db, db_path)
	if total_docs < MEMORY_RECALL_IDF_MIN_DOCS do return meaningful, total_docs

	df_stmt, derr := sq.prepare(db, "SELECT COUNT(*) FROM curated_fts WHERE curated_fts MATCH ?1")
	if derr != "" || df_stmt == nil do return meaningful, total_docs
	defer sq.finalize(df_stmt)

	out := make([dynamic]string, 0, len(meaningful), context.temp_allocator)
	for tok in meaningful {
		expr := memory_fts_expr({tok}, use_or = false)
		sq.reset(df_stmt)
		sq.clear_bindings(df_stmt)
		sq.bind_text(df_stmt, 1, expr)
		df := 0
		if sq.step(df_stmt) == sq.ROW {
			df = int(sq.column_int64(df_stmt, 0))
		}
		if df >= 2 && df * 10 >= total_docs do continue
		append(&out, tok)
	}
	return out[:], total_docs
}

@(private = "file")
memory_recall_ascii_lower :: proc(c: u8) -> u8 {
	return (c >= 'A' && c <= 'Z') ? (c + ('a' - 'A')) : c
}

@(private = "file")
memory_recall_is_word_byte :: proc(c: u8) -> bool {
	return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_'
}

@(private = "file")
memory_recall_boundary_contains_ci :: proc(haystack_low, needle_low: string) -> bool {
	if needle_low == "" || len(needle_low) > len(haystack_low) do return false
	start := 0
	for start <= len(haystack_low) - len(needle_low) {
		rel := strings.index(haystack_low[start:], needle_low)
		if rel < 0 do return false
		pos := start + rel
		end := pos + len(needle_low)
		left_ok := pos == 0 || !memory_recall_is_word_byte(haystack_low[pos - 1])
		right_ok := end == len(haystack_low) || !memory_recall_is_word_byte(haystack_low[end])
		if left_ok && right_ok do return true
		start = pos + 1
	}
	return false
}

@(private = "file")
memory_recall_is_env_assign :: proc(tok: string) -> bool {
	eq := strings.index_byte(tok, '=')
	if eq <= 0 do return false
	for i in 0 ..< eq {
		c := tok[i]
		is_alpha := (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || c == '_'
		is_digit := c >= '0' && c <= '9'
		if i == 0 {
			if !is_alpha do return false
		} else if !is_alpha && !is_digit {
			return false
		}
	}
	return true
}

@(private = "file")
memory_recall_cmd_basename :: proc(tok: string) -> string {
	s := strings.trim(tok, `"'` + "`" + `()[]{},;:`)
	if s == "" do return ""
	if sl := strings.last_index_byte(s, '/'); sl >= 0 {
		s = s[sl + 1:]
	}
	return strings.to_lower(s, context.temp_allocator)
}

@(private = "file")
memory_recall_is_simple_subcmd :: proc(tok: string) -> bool {
	if len(tok) < 2 || len(tok) > 24 || tok[0] == '-' do return false
	for i in 0 ..< len(tok) {
		c := tok[i]
		if !((c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '_' || c == '-') do return false
	}
	return true
}

@(private = "file")
Recall_Prompt_View :: struct {
	low:         string,
	op_classes:  []string,
	path_tokens: []string,
}

@(private = "file")
memory_recall_build_prompt_view :: proc(prompt: string) -> Recall_Prompt_View {
	pv: Recall_Prompt_View
	pv.low = strings.to_lower(prompt, context.temp_allocator)
	fields := strings.fields(prompt, context.temp_allocator)
	if len(fields) == 0 do return pv

	pv.op_classes = memory_recall_extract_op_classes_fields(fields)

	paths := make([dynamic]string, 0, min(len(fields), MEMORY_RECALL_MAX_PATH_TOKENS), context.temp_allocator)
	seen := make(map[string]bool, min(len(fields), MEMORY_RECALL_MAX_PATH_TOKENS), context.temp_allocator)
	for raw in fields {
		if len(paths) >= MEMORY_RECALL_MAX_PATH_TOKENS do break
		tok := strings.trim(raw, `"'` + "`" + `()[]{},;`)
		tok = strings.trim_right(tok, ":")
		tok = memory_recall_strip_line_col(tok)
		cand := strings.trim_prefix(tok, "./")
		if len(cand) < 2 || len(cand) > 256 do continue
		has_slash := strings.index_byte(cand, '/') >= 0
		dot := strings.index_byte(cand, '.')
		has_ext := dot > 0 && dot < len(cand) - 1
		if !has_slash && !has_ext do continue
		if seen[cand] do continue
		seen[cand] = true
		append(&paths, cand)
	}
	pv.path_tokens = paths[:]
	return pv
}

@(private = "file")
memory_recall_extract_op_classes_fields :: proc(fields: []string) -> []string {
	if len(fields) == 0 do return nil
	out := make([dynamic]string, 0, 4, context.temp_allocator)
	add_op :: proc(out: ^[dynamic]string, val: string) {
		if val == "" do return
		for ex in out^ {
			if ex == val do return
		}
		append(out, val)
	}
	extract_bash_cmd :: proc(out: ^[dynamic]string, args: []string) {
		idx := 0
		for idx < len(args) {
			raw := strings.trim(args[idx], `"'` + "`" + `()[]{},;`)
			low := strings.to_lower(raw, context.temp_allocator)
			if memory_recall_is_env_assign(raw) || low == "env" || low == "sudo" || low == "time" || low == "nohup" || low == "exec" {
				idx += 1
				continue
			}
			break
		}
		if idx >= len(args) do return
		base := memory_recall_cmd_basename(args[idx])
		if base == "" do return
		add_op(out, fmt.tprintf("bash:%s", base))
		if idx + 1 < len(args) {
			sub := strings.to_lower(strings.trim(args[idx + 1], `"'` + "`" + `()[]{},;:`), context.temp_allocator)
			if memory_recall_is_simple_subcmd(sub) {
				add_op(out, fmt.tprintf("bash:%s:%s", base, sub))
			}
		}
	}

	f0 := strings.to_lower(strings.trim(fields[0], `"'` + "`" + `()[]{},;:`), context.temp_allocator)
	if f0 == "bash" || f0 == "sh" || f0 == "zsh" {
		if len(fields) > 1 do extract_bash_cmd(&out, fields[1:])
	} else if strings.has_prefix(f0, "mcp_") || strings.has_prefix(f0, "mcp:") {
		rest := f0[4:]
		if rest != "" {
			add_op(&out, fmt.tprintf("mcp:%s", rest))
			if us := strings.index_byte(rest, '_'); us > 0 {
				add_op(&out, fmt.tprintf("mcp:%s", rest[:us]))
			}
			if col := strings.index_byte(rest, ':'); col > 0 {
				add_op(&out, fmt.tprintf("mcp:%s", rest[:col]))
			}
		}
	} else {
		switch f0 {
		case "read", "edit", "write", "grep", "find", "ls", "fetch", "webfetch", "websearch", "glob", "notebookedit", "skill", "agent", "apply_patch":
			add_op(&out, f0)
		case:
			// Claude Code PostToolUseFailure Bash hook omits leading "bash" and starts with the command.
			extract_bash_cmd(&out, fields)
		}
	}
	return out[:]
}

@(private = "file")
memory_recall_exit_code_matches :: proc(prompt_low, exit_seg: string) -> bool {
	if !strings.has_prefix(exit_seg, "exit_") || len(exit_seg) <= 5 do return false
	code := exit_seg[5:]
	if memory_recall_boundary_contains_ci(prompt_low, exit_seg) do return true
	if code == "nonzero" {
		for prefix in ([3]string{"exit code ", "exit status ", "exit_"}) {
			pos := 0
			for pos < len(prompt_low) {
				rel := strings.index(prompt_low[pos:], prefix)
				if rel < 0 do break
				ix := pos + rel + len(prefix)
				if ix < len(prompt_low) && prompt_low[ix] >= '1' && prompt_low[ix] <= '9' {
					return true
				}
				pos = pos + rel + 1
			}
		}
		return false
	}
	if memory_recall_boundary_contains_ci(prompt_low, fmt.tprintf("exit code %s", code)) do return true
	if memory_recall_boundary_contains_ci(prompt_low, fmt.tprintf("exit status %s", code)) do return true
	if memory_recall_boundary_contains_ci(prompt_low, fmt.tprintf("exited with %s", code)) do return true
	if memory_recall_boundary_contains_ci(prompt_low, fmt.tprintf("exited with status %s", code)) do return true
	if memory_recall_boundary_contains_ci(prompt_low, fmt.tprintf("status %s", code)) do return true
	return false
}

@(private = "file")
memory_recall_match_op_class :: proc(key: string, pv: Recall_Prompt_View) -> bool {
	key_low := strings.to_lower(key, context.temp_allocator)
	if strings.index_byte(key_low, ':') >= 0 && memory_recall_boundary_contains_ci(pv.low, key_low) {
		return true
	}
	for op in pv.op_classes {
		if op == key_low do return true
	}
	return false
}

@(private = "file")
memory_recall_match_err_sig :: proc(key: string, pv: Recall_Prompt_View) -> bool {
	key_low := strings.to_lower(key, context.temp_allocator)
	if memory_recall_boundary_contains_ci(pv.low, key_low) do return true

	seg_matches :: proc(prompt_low, seg: string) -> bool {
		if seg == "" do return false
		if strings.has_prefix(seg, "exit_") && memory_recall_exit_code_matches(prompt_low, seg) do return true
		if memory_recall_boundary_contains_ci(prompt_low, seg) do return true
		if strings.index_byte(seg, '_') >= 0 {
			spaced, _ := strings.replace_all(seg, "_", " ", context.temp_allocator)
			if spaced != seg && memory_recall_boundary_contains_ci(prompt_low, spaced) do return true
		}
		return false
	}

	if strings.index_byte(key_low, ':') >= 0 {
		parts := strings.split(key_low, ":", context.temp_allocator)
		if len(parts) == 3 && parts[0] != "" && parts[1] != "" && strings.has_prefix(parts[2], "exit_") {
			op_key := fmt.tprintf("%s:%s", parts[0], parts[1])
			if memory_recall_match_op_class(op_key, pv) && memory_recall_exit_code_matches(pv.low, parts[2]) {
				return true
			}
		}
		if len(parts) >= 3 && parts[0] == "bash" && parts[1] != "" {
			op_key := fmt.tprintf("bash:%s", parts[1])
			if memory_recall_match_op_class(op_key, pv) {
				all_rest := true
				for p in parts[2:] {
					if !seg_matches(pv.low, p) {
						all_rest = false
						break
					}
				}
				if all_rest do return true
			}
		}
		if len(parts) >= 2 && parts[0] != "bash" {
			all_ok := true
			non_empty := 0
			for p in parts {
				if p == "" {
					all_ok = false
					break
				}
				if !seg_matches(pv.low, p) {
					all_ok = false
					break
				}
				non_empty += 1
			}
			if all_ok && non_empty >= 2 do return true
		}
	} else if strings.index_byte(key_low, '_') >= 0 {
		spaced, _ := strings.replace_all(key_low, "_", " ", context.temp_allocator)
		if spaced != key_low && memory_recall_boundary_contains_ci(pv.low, spaced) do return true
	}
	return false
}

// Iterative O(|P|*|S|) glob matcher supporting '*', '?', '**', and '**/' (case-insensitive ASCII).
@(private = "file")
memory_recall_glob_match_ci :: proc(pattern, text: string) -> bool {
	if pattern == "" || text == "" || len(pattern) > MEMORY_TRIGGER_KEY_MAX || len(text) > 256 {
		return false
	}
	dp := make([]bool, len(text) + 1, context.temp_allocator)
	next := make([]bool, len(text) + 1, context.temp_allocator)
	dp[0] = true
	pi := 0
	for pi < len(pattern) {
		for i in 0 ..= len(text) do next[i] = false
		if pattern[pi] == '*' && pi + 1 < len(pattern) && pattern[pi + 1] == '*' {
			if pi + 2 < len(pattern) && pattern[pi + 2] == '/' {
				for j in 0 ..= len(text) {
					if !dp[j] do continue
					next[j] = true
					for k in j + 1 ..= len(text) {
						if text[k - 1] == '/' do next[k] = true
					}
				}
				pi += 3
			} else {
				seen := false
				for j in 0 ..= len(text) {
					if dp[j] do seen = true
					if seen do next[j] = true
				}
				pi += 2
			}
		} else if pattern[pi] == '*' {
			for j in 0 ..= len(text) {
				if !dp[j] do continue
				next[j] = true
				for k := j; k < len(text) && text[k] != '/'; k += 1 {
					next[k + 1] = true
				}
			}
			pi += 1
		} else if pattern[pi] == '?' {
			for j in 0 ..< len(text) {
				if dp[j] && text[j] != '/' do next[j + 1] = true
			}
			pi += 1
		} else {
			pc := memory_recall_ascii_lower(pattern[pi])
			for j in 0 ..< len(text) {
				if dp[j] && memory_recall_ascii_lower(text[j]) == pc do next[j + 1] = true
			}
			pi += 1
		}
		dp, next = next, dp
	}
	return dp[len(text)]
}

@(private = "file")
memory_recall_strip_line_col :: proc(tok: string) -> string {
	s := tok
	for _ in 0 ..< 2 {
		col := strings.last_index_byte(s, ':')
		if col <= 0 || col + 1 >= len(s) do break
		all_digits := true
		for i in col + 1 ..< len(s) {
			if s[i] < '0' || s[i] > '9' {
				all_digits = false
				break
			}
		}
		if !all_digits do break
		s = s[:col]
	}
	return s
}

@(private = "file")
memory_recall_match_path_glob :: proc(pattern: string, pv: Recall_Prompt_View) -> bool {
	pat := strings.trim_prefix(pattern, "./")
	if pat == "" || len(pv.path_tokens) == 0 do return false
	pat_has_slash := strings.index_byte(pat, '/') >= 0
	for cand in pv.path_tokens {
		if !pat_has_slash {
			if memory_recall_glob_match_ci(pat, cand) do return true
			if sl := strings.last_index_byte(cand, '/'); sl >= 0 && sl + 1 < len(cand) {
				if memory_recall_glob_match_ci(pat, cand[sl + 1:]) do return true
			}
		} else {
			if memory_recall_glob_match_ci(pat, cand) do return true
			if strings.has_prefix(cand, "/") && !strings.has_prefix(pat, "/") {
				// Check up to the last MEMORY_RECALL_MAX_PATH_SUFFIXES trailing slash boundaries.
				checked := 0
				for i := len(cand) - 1; i >= 0 && checked < MEMORY_RECALL_MAX_PATH_SUFFIXES; i -= 1 {
					if cand[i] == '/' && i + 1 < len(cand) {
						checked += 1
						if memory_recall_glob_match_ci(pat, cand[i + 1:]) do return true
					}
				}
			}
		}
	}
	return false
}

@(private = "file")
memory_recall_trigger_matches :: proc(kind, key: string, pv: Recall_Prompt_View) -> bool {
	switch kind {
	case "err_sig":   return memory_recall_match_err_sig(key, pv)
	case "op_class":  return memory_recall_match_op_class(key, pv)
	case "path_glob": return memory_recall_match_path_glob(key, pv)
	}
	return false
}

@(private = "file")
memory_recall_error_recovery_bullets :: proc(body: string) -> []string {
	if body == "" do return nil
	lines := strings.split_lines(body, context.temp_allocator)
	out := make([dynamic]string, 0, 4, context.temp_allocator)
	in_section := false
	for raw in lines {
		lt := strings.trim_space(raw)
		if strings.has_prefix(lt, "#") {
			heading := strings.to_lower(strings.trim_space(strings.trim_left(lt, "#")), context.temp_allocator)
			if heading == "error recovery" {
				in_section = true
				continue
			}
			if in_section do break
			continue
		}
		if !in_section || lt == "" do continue
		item := lt
		if strings.has_prefix(item, "- ") || strings.has_prefix(item, "* ") {
			item = strings.trim_space(item[2:])
		}
		if item != "" do append(&out, item)
	}
	return out[:]
}

@(private = "file")
memory_recall_count_token_matches :: proc(text: string, meaningful: []string) -> int {
	if len(meaningful) == 0 || text == "" do return 0
	words := memory_recall_words(text)
	if len(words) == 0 do return 0
	hits := 0
	for tok in meaningful {
		for w in words {
			if memory_recall_token_matches_word(tok, w) {
				hits += 1
				break
			}
		}
	}
	return hits
}

@(private = "file")
memory_recall_passes_precision_gate :: proc(text: string, meaningful: []string) -> bool {
	if len(meaningful) == 0 do return false
	if len(meaningful) >= 2 {
		return memory_recall_count_token_matches(text, meaningful) >= 2
	}
	if len(meaningful[0]) < 4 do return false
	return memory_recall_count_token_matches(text, meaningful) >= 1
}

@(private = "file")
memory_extract_stable_id :: proc(line: string) -> string {
	if e, ok := memory_parse_entry_line(line); ok && e.id != "" {
		return e.id
	}
	marker := "<!-- ^"
	mi := strings.last_index(line, marker)
	if mi < 0 do return ""
	after := line[mi + len(marker):]
	end_mi := strings.index(after, "-->")
	if end_mi <= 0 do return ""
	id := strings.trim_space(after[:end_mi])
	return memory_id_ok(id) ? id : ""
}

@(private = "file")
memory_recall_best_line :: proc(body: string, meaningful: []string) -> (best_text: string, mem_id: string) {
	lines := strings.split_lines(body, context.temp_allocator)
	best := ""
	best_id := ""
	best_hits := -1
	for raw_l in lines {
		lt := strings.trim_space(raw_l)
		if lt == "" || strings.has_prefix(lt, "#") do continue
		candidate := lt
		cand_id := ""
		if e, ok := memory_parse_entry_line(lt); ok && e.text != "" {
			if memory_trigger_valid(e.trigger_kind, e.trigger_key) do continue
			candidate = e.text
			cand_id = e.id
		} else if id := memory_extract_stable_id(lt); id != "" {
			cand_id = id
			if mi := strings.last_index(lt, "<!-- ^"); mi > 0 {
				candidate = strings.trim_space(lt[:mi])
			}
		}
		candidate = scope_strip_inline_tags(candidate, context.temp_allocator)
		if candidate == "" do continue
		hits := memory_recall_count_token_matches(candidate, meaningful)
		if hits > best_hits {
			best_hits = hits
			best = candidate
			best_id = cand_id
		}
	}
	return best, best_id
}

@(private = "package")
skills_path_has_dotdot :: proc(path: string) -> bool {
	for seg in strings.split(path, "/", context.temp_allocator) {
		if seg == ".." do return true
	}
	return false
}

@(private = "file")
memory_recall_verified_skill_path :: proc(abs_path: string) -> string {
	if abs_path == "" || !strings.has_prefix(abs_path, "/") do return ""
	if skills_path_has_dotdot(abs_path) || memory_is_symlink_path(abs_path) do return ""
	if !os.is_file(abs_path) do return ""
	// Never truncate a path mid-filename; omit pointer if impossibly long.
	if len(abs_path) > 240 do return ""
	if strings.contains(abs_path, MEMORY_FENCE_START) || strings.contains(abs_path, MEMORY_FENCE_END) do return ""
	for r in abs_path {
		if r < 0x20 || (r >= 0x7f && r <= 0x9f) ||
		   (r >= 0x200b && r <= 0x200f) || (r >= 0x2028 && r <= 0x202e) ||
		   (r >= 0x2060 && r <= 0x206f) || r == 0x061c || r == 0xfeff {
			return ""
		}
	}
	return abs_path
}

@(private = "file")
memory_recall_format_skill_snippet :: proc(abs_path, raw_desc: string) -> string {
	verified := memory_recall_verified_skill_path(abs_path)
	if verified != "" {
		path_prefix := fmt.tprintf("(path: %s) ", verified)
		desc_budget := max(48, MEMORY_RECALL_SNIPPET_MAX_CHARS - len(path_prefix))
		if len(path_prefix) + desc_budget > 320 {
			desc_budget = max(32, 320 - len(path_prefix))
		}
		desc_snip := memory_recall_clean_snippet(raw_desc, desc_budget)
		return desc_snip != "" ? fmt.tprintf("%s%s", path_prefix, desc_snip) : strings.trim_space(path_prefix)
	}
	return memory_recall_clean_snippet(raw_desc, MEMORY_RECALL_SNIPPET_MAX_CHARS)
}

@(private = "file")
memory_recall_normalize_trigger :: proc(raw: string) -> string {
	s := strings.to_lower(strings.trim_space(raw), context.temp_allocator)
	if s == "" do return "prompt"
	b := strings.builder_make(context.temp_allocator)
	for i in 0 ..< len(s) {
		c := s[i]
		if (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '_' || c == '-' {
			strings.write_byte(&b, c)
			if strings.builder_len(b) >= 32 do break
		}
	}
	out := strings.to_string(b)
	return out != "" ? out : "prompt"
}

@(private = "file")
memory_recall_clean_snippet :: proc(s: string, max_chars: int) -> string {
	red := memory_redact(s, context.temp_allocator)
	one := one_line(red, context.temp_allocator)
	clean, _ := strings.replace_all(one, MEMORY_FENCE_START, "[fence]", context.temp_allocator)
	clean, _ = strings.replace_all(clean, MEMORY_FENCE_END, "[fence]", context.temp_allocator)
	b := strings.builder_make(context.temp_allocator)
	for r in clean {
		if r < 0x20 || (r >= 0x7f && r <= 0x9f) ||
		   (r >= 0x200b && r <= 0x200f) || (r >= 0x2028 && r <= 0x202e) ||
		   (r >= 0x2060 && r <= 0x206f) || r == 0x061c || r == 0xfeff {
			strings.write_byte(&b, ' ')
		} else {
			strings.write_rune(&b, r)
		}
	}
	t := strings.trim_space(strings.to_string(b))
	if len(t) <= max_chars do return t
	return cut_utf8(t, max_chars)
}

memory_recall_apply :: proc(c: Memory_Recall, caller: Caller) -> (Result, bool) {
	trigger := memory_recall_normalize_trigger(c.trigger)
	if !atlas_learning_active() {
		return memory_recall_empty_result(), false
	}
	if trigger != "post_tool_error" && !state.settings.prompt_recall_enabled {
		return memory_recall_empty_result(), false
	}

	prompt := strings.trim_space(c.prompt)
	if len(prompt) > MEMORY_RECALL_PROMPT_MAX_BYTES {
		prompt = strings.trim_space(cut_utf8(prompt, MEMORY_RECALL_PROMPT_MAX_BYTES))
	}
	if prompt == "" do return memory_recall_empty_result(), false

	// Enforce caller project scoping (matching memory_search): project tabs cannot request another project_id.
	// Canonicalize project path for linked git worktrees so worktrees share their repo's project-scoped recall,
	// while also keeping the raw cwd tag so legacy pre-Slice-1 worktree memories stay visible.
	scope_proj_tag := ""
	raw_proj_tag := ""
	s, is_proj := memory_caller_project_session(caller)
	if is_proj {
		if s == nil do return fail("calling tab has no session"), false
		if c.project_id != 0 && c.project_id != s.project_id {
			return fail("project tabs can only recall for their own project"), false
		}
		canon := scope_canonical_project(s.cwd)
		scope_proj_tag = strings.to_lower(memory_sanitize_tag(memory_project_label(canon != "" ? canon : s.cwd)), context.temp_allocator)
		raw_real := fs_real(s.cwd)
		raw_proj_tag = strings.to_lower(memory_sanitize_tag(memory_project_label(raw_real != "" ? raw_real : s.cwd)), context.temp_allocator)
		if raw_proj_tag == scope_proj_tag do raw_proj_tag = ""
	} else if c.project_id != 0 {
		p := find_project(c.project_id)
		if p == nil do return fail("no such project"), false
		canon := scope_canonical_project(p.cwd)
		scope_proj_tag = strings.to_lower(memory_sanitize_tag(memory_project_label(canon != "" ? canon : p.cwd)), context.temp_allocator)
		raw_real := fs_real(p.cwd)
		raw_proj_tag = strings.to_lower(memory_sanitize_tag(memory_project_label(raw_real != "" ? raw_real : p.cwd)), context.temp_allocator)
		if raw_proj_tag == scope_proj_tag do raw_proj_tag = ""
	}
	caller_scope := scope_resolve_caller(caller, c.project_id, c.harness, c.model)

	limit := c.limit > 0 ? min(c.limit, MEMORY_RECALL_MAX_LIMIT) : MEMORY_RECALL_DEFAULT_LIMIT
	is_error_trigger := trigger == "post_tool_error"
	tokens := memory_fts_tokens(prompt)
	raw_meaningful := memory_recall_meaningful_tokens(tokens)

	recall_like_pat := memory_recall_dir_like_pattern()

	// Build strict allow-list of candidate skills (scanned, non-archived, passing scope_matches)
	// BEFORE scoring/budgeting. Any skill missing from disk, malformed, archived, or out of scope
	// is excluded fail-closed even if a stale FTS row exists.
	// On non-error triggers (including "prompt"), exclude skills already globally exported to the
	// caller harness's (or via-harness's, e.g. agy-plugin) <available_skills> and stale skills —
	// reserving prompt-time skill recall strictly for project-scoped active, model-scoped active,
	// and draft skills.
	Skill_Recall_Info :: struct {
		desc:             string,
		body:             string,
		abs_path:         string,
		rel_path:         string,
		is_scoped_active: bool,
	}
	skill_infos := make(map[string]Skill_Recall_Info, 16, context.temp_allocator)
	skill_order := make([dynamic]string, 0, 16, context.temp_allocator)
	sync.lock(&skills_mu)
	all_skills, _ := skills_scan_all_locked(context.temp_allocator)
	sync.unlock(&skills_mu)
	recall_via := skill_model_via_harness(caller_scope.harness, caller_scope.model)
	for rec in all_skills {
		if !skill_receivable_by_session(rec, caller_scope.project_root, caller_scope.harness, caller_scope.model, recall_via) do continue
		is_scoped_active := rec.effective_status == "active" && (len(rec.meta.scope.projects) > 0 || len(rec.meta.scope.models) > 0)
		prompt_eligible := is_scoped_active || rec.effective_status == "draft"
		if !is_error_trigger && !prompt_eligible do continue
		skill_infos[rec.meta.name] = Skill_Recall_Info{
			desc             = rec.meta.description,
			body             = rec.body,
			abs_path         = rec.abs_path,
			rel_path         = rec.rel_path,
			is_scoped_active = is_scoped_active,
		}
		append(&skill_order, rec.meta.name)
	}

	db_path := memory_db_path()
	db, _ := memory_query_db_get(db_path)

	meaningful, total_docs := memory_recall_filter_corpus_idf(db, db_path, raw_meaningful)
	has_query_tokens := len(meaningful) > 0 && !(len(meaningful) == 1 && len(meaningful[0]) < 4)
	use_bm25_floor := total_docs >= MEMORY_RECALL_IDF_MIN_DOCS

	if !is_error_trigger && !has_query_tokens {
		return memory_recall_empty_result(), false
	}

	Recall_Hit :: struct {
		id:          string,
		exposure_id: string,
		kind:        string,
		title:       string,
		snippet:     string,
		score:       f64,
		tag:         string,
	}

	hits := make([dynamic]Recall_Hit, context.temp_allocator)
	seen_keys := make(map[string]bool, 16, context.temp_allocator)
	bm25_rejected_skills := make(map[string]bool, 8, context.temp_allocator)

	// Stage 1 (post_tool_error): direct exact-keyed triggered_lesson scan of memory/recall/*.md
	// (zero FTS indexing lag, symlink/size safe, project & inline-scope filtered, redacted & fenced).
	if is_error_trigger {
		mem_dir := memory_store_dir(context.temp_allocator)
		if mem_dir != "" && !memory_is_symlink_path(mem_dir) {
			recall_dir := fmt.tprintf("%s/recall", strings.trim_right(mem_dir, "/"))
			if !memory_is_symlink_path(recall_dir) && os.is_dir(recall_dir) {
				if dh, oerr := os.open(recall_dir); oerr == nil {
					entries, rerr := os.read_dir(dh, -1, context.temp_allocator)
					os.close(dh)
					if rerr == nil && len(entries) > 0 {
						fnames := make([dynamic]string, 0, len(entries), context.temp_allocator)
						for fi in entries {
							if fi.type != .Regular do continue
							low_nm := strings.to_lower(fi.name, context.temp_allocator)
							if !strings.has_suffix(low_nm, ".md") do continue
							if low_nm == "archive.md" || low_nm == "forgotten.md" do continue
							append(&fnames, fi.name)
						}
						slice.sort(fnames[:])

						Trig_Cand :: struct {
							identity: [4]string,
							priority: int,
							key_len:  int,
							id:       string,
							title:    string,
							snippet:  string,
						}
						prompt_view := memory_recall_build_prompt_view(prompt)
						tcands := make([dynamic]Trig_Cand, 0, 8, context.temp_allocator)
						for fname in fnames {
							fpath := fmt.tprintf("%s/%s", recall_dir, fname)
							raw, exists, ferr := memory_read_text_nofollow(fpath, context.temp_allocator)
							if ferr != "" || !exists || raw == "" do continue
							for line in strings.split_lines(raw, context.temp_allocator) {
								lt := strings.trim_space(line)
								if lt == "" do continue
								e, eok := memory_parse_entry_line(lt)
								if !eok || e.text == "" || !memory_trigger_valid(e.trigger_kind, e.trigger_key) do continue
								if scope_proj_tag != "" && e.project != "" {
									ptag := strings.to_lower(e.project, context.temp_allocator)
									if ptag != scope_proj_tag && (raw_proj_tag == "" || ptag != raw_proj_tag) do continue
								}
								if inline_sc, has_inline := scope_parse_inline_tag(lt); has_inline {
									if !scope_matches(inline_sc, caller_scope.project_root, caller_scope.harness, caller_scope.model) do continue
								}
								if !memory_recall_trigger_matches(e.trigger_kind, e.trigger_key, prompt_view) do continue
								clean_text := scope_strip_inline_tags(e.text, context.temp_allocator)
								snip := memory_recall_clean_snippet(clean_text, MEMORY_RECALL_SNIPPET_MAX_CHARS)
								if snip == "" do continue
								prio := 2
								if e.trigger_kind == "err_sig" do prio = 0
								else if e.trigger_kind == "op_class" do prio = 1
								append(&tcands, Trig_Cand{
									identity = {e.trigger_kind, strings.to_lower(e.trigger_key, context.temp_allocator), e.project, e.text},
									priority = prio,
									key_len  = len(e.trigger_key),
									id       = e.id,
									title    = fmt.tprintf("recall/%s", fname),
									snippet  = snip,
								})
							}
						}
						slice.sort_by(tcands[:], proc(a, b: Trig_Cand) -> bool {
							if a.priority != b.priority do return a.priority < b.priority
							if a.key_len != b.key_len do return a.key_len > b.key_len
							return a.id < b.id
						})
						// Separate approvals keep their IDs and citations, but identical hints take one slot.
						// Compare full text (including inline scope), not truncated snippets. Mark all IDs for FTS.
						seen_hints := make(map[[4]string]bool, limit, context.temp_allocator)
						for tc in tcands {
							if len(hits) >= limit do break
							dk := fmt.tprintf("mem:%s", tc.id)
							if seen_keys[dk] do continue
							seen_keys[dk] = true
							if seen_hints[tc.identity] do continue
							seen_hints[tc.identity] = true
							append(&hits, Recall_Hit{
								id          = tc.id,
								exposure_id = tc.id,
								kind        = "memory",
								title       = tc.title,
								snippet     = tc.snippet,
								score       = -100.0 + f64(tc.priority),
								tag         = fmt.tprintf("[mem:%s]", tc.id),
							})
						}
					}
				}
			}
		}
	}

	// Stage 2 (post_tool_error): match in-scope non-archived skills' `## Error Recovery` section bullets.
	if is_error_trigger && len(hits) < limit && has_query_tokens && len(skill_order) > 0 {
		Recov_Cand :: struct {
			slug:        string,
			bullet_hits: int,
			total_hits:  int,
			snip:        string,
		}
		rcands := make([dynamic]Recov_Cand, 0, len(skill_order), context.temp_allocator)
		for slug in skill_order {
			dk := fmt.tprintf("skill:%s", slug)
			if seen_keys[dk] do continue
			info := skill_infos[slug]
			bullets := memory_recall_error_recovery_bullets(info.body)
			if len(bullets) == 0 do continue
			best_bullet := ""
			best_bhits := 0
			best_thits := 0
			for bul in bullets {
				bh := memory_recall_count_token_matches(bul, meaningful)
				if bh < 1 do continue
				gate_text := fmt.tprintf("%s %s", slug, bul)
				if !memory_recall_passes_precision_gate(gate_text, meaningful) do continue
				th := memory_recall_count_token_matches(gate_text, meaningful)
				if bh > best_bhits || (bh == best_bhits && th > best_thits) {
					best_bhits = bh
					best_thits = th
					best_bullet = bul
				}
			}
			if best_bullet == "" do continue
			snip := memory_recall_format_skill_snippet(info.abs_path, best_bullet)
			if snip == "" do continue
			append(&rcands, Recov_Cand{
				slug        = slug,
				bullet_hits = best_bhits,
				total_hits  = best_thits,
				snip        = snip,
			})
		}
		slice.sort_by(rcands[:], proc(a, b: Recov_Cand) -> bool {
			if a.bullet_hits != b.bullet_hits do return a.bullet_hits > b.bullet_hits
			if a.total_hits != b.total_hits do return a.total_hits > b.total_hits
			return a.slug < b.slug
		})
		for rc in rcands {
			if len(hits) >= limit do break
			dk := fmt.tprintf("skill:%s", rc.slug)
			if seen_keys[dk] do continue
			seen_keys[dk] = true
			append(&hits, Recall_Hit{
				id          = fmt.tprintf("skill:%s", rc.slug),
				exposure_id = rc.slug,
				kind        = "skill",
				title       = rc.slug,
				snippet     = rc.snip,
				score       = -50.0 - f64(rc.bullet_hits),
				tag         = fmt.tprintf("[skill:%s]", rc.slug),
			})
		}
	}

	run_recall_query :: proc(
		db: ^sq.DB,
		fts_expr: string,
		recall_like_pat: string,
		meaningful: []string,
		caller: Caller,
		scope_proj_tag: string,
		raw_proj_tag: string,
		caller_scope: Caller_Runtime_Scope,
		skill_infos: map[string]Skill_Recall_Info,
		allow_memory: bool,
		use_bm25_floor: bool,
		seen_keys: ^map[string]bool,
		bm25_rejected_skills: ^map[string]bool,
		hits: ^[dynamic]Recall_Hit,
		limit: int,
	) {
		if db == nil || len(hits^) >= limit do return
		sql_text := allow_memory ? `
			SELECT c.chunk_id, c.kind, c.harness, c.account_id, c.project_path,
			       c.title, c.body, bm25(curated_fts, 2.0, 1.0) AS score
			FROM curated_fts
			JOIN chunks c ON c.rowid = curated_fts.rowid
			WHERE curated_fts MATCH ?1
			  AND c.kind IN ('memory', 'skill')
			  AND (c.kind = 'skill' OR (?2 != '' AND c.source_path LIKE ?2 ESCAPE '\'))
			ORDER BY score ASC, c.date DESC
			LIMIT 24
		` : `
			SELECT c.chunk_id, c.kind, c.harness, c.account_id, c.project_path,
			       c.title, c.body, bm25(curated_fts, 2.0, 1.0) AS score
			FROM curated_fts
			JOIN chunks c ON c.rowid = curated_fts.rowid
			WHERE curated_fts MATCH ?1
			  AND c.kind = 'skill'
			ORDER BY score ASC, c.date DESC
			LIMIT 24
		`
		stmt, perr := sq.prepare(db, sql_text)
		if perr != "" || stmt == nil do return
		defer sq.finalize(stmt)
		sq.bind_text(stmt, 1, fts_expr)
		if allow_memory do sq.bind_text(stmt, 2, recall_like_pat)

		for sq.step(stmt) == sq.ROW {
			if len(hits^) >= limit do break
			cid := sq.column_text(stmt, 0)
			kind := sq.column_text(stmt, 1)
			harness := sq.column_text(stmt, 2)
			acct_id := sq.column_text(stmt, 3)
			proj_path := sq.column_text(stmt, 4)
			title := sq.column_text(stmt, 5)
			body := sq.column_text(stmt, 6)
			score := sq.column_double(stmt, 7)

			if !memory_scope_allows_row(caller, kind, harness, acct_id, proj_path) do continue

			// Exclude ARCHIVE.md and FORGOTTEN.md from recall.
			low_title := strings.to_lower(title, context.temp_allocator)
			if strings.has_suffix(low_title, "archive.md") || strings.has_suffix(low_title, "forgotten.md") {
				continue
			}

			if use_bm25_floor && score > MEMORY_RECALL_BM25_FLOOR {
				if kind == "skill" {
					if slug := memory_recall_skill_slug_from_title(title); slug != "" {
						bm25_rejected_skills^[slug] = true
					}
				}
				continue
			}

			// Project tag & inline [scope: ...] isolation for memory entries (line-level so multi-project/multi-model files never leak).
			if kind == "memory" {
				if !allow_memory do continue
				kept_body, ok_proj := memory_recall_filter_project_lines(body, scope_proj_tag, raw_proj_tag, caller_scope)
				if !ok_proj do continue
				body = kept_body
			}

			dedup_key := cid
			hit_id := cid
			exp_id := cid
			tag := ""
			disp_title := memory_sanitize_title(title)
			snip := ""
			if kind == "skill" {
				slug := memory_recall_skill_slug_from_title(title)
				if slug == "" do continue
				info, allowed := skill_infos[slug]
				if !allowed do continue
				dedup_key = fmt.tprintf("skill:%s", slug)
				if seen_keys^[dedup_key] do continue
				gate_text := info.desc != "" ? fmt.tprintf("%s %s", slug, info.desc) : fmt.tprintf("%s %s", slug, body)
				if !memory_recall_passes_precision_gate(gate_text, meaningful) do continue
				tag = fmt.tprintf("[skill:%s]", slug)
				disp_title = slug
				exp_id = slug
				raw_desc := info.desc != "" ? info.desc : body
				snip = memory_recall_format_skill_snippet(info.abs_path, raw_desc)
			} else {
				src_text, stable_id := memory_recall_best_line(body, meaningful)
				if src_text == "" || !memory_recall_passes_precision_gate(src_text, meaningful) do continue
				hit_id = stable_id != "" ? stable_id : cid
				exp_id = hit_id
				dedup_key = fmt.tprintf("mem:%s", hit_id)
				if seen_keys^[dedup_key] do continue
				tag = fmt.tprintf("[mem:%s]", hit_id)
				snip = memory_recall_clean_snippet(src_text, MEMORY_RECALL_SNIPPET_MAX_CHARS)
			}
			if snip == "" do continue
			seen_keys^[dedup_key] = true

			append(hits, Recall_Hit{
				id          = hit_id,
				exposure_id = exp_id,
				kind        = kind,
				title       = disp_title,
				snippet     = snip,
				score       = score,
				tag         = tag,
			})
		}
	}

	if db != nil && len(hits) < limit && has_query_tokens {
		before_fts := len(hits)
		expr_and := memory_fts_expr(meaningful, use_or = false)
		run_recall_query(db, expr_and, recall_like_pat, meaningful, caller, scope_proj_tag, raw_proj_tag, caller_scope, skill_infos, is_error_trigger, use_bm25_floor, &seen_keys, &bm25_rejected_skills, &hits, limit)
		if len(hits) == before_fts && len(meaningful) > 1 {
			expr_or := memory_fts_expr(meaningful, use_or = true)
			run_recall_query(db, expr_or, recall_like_pat, meaningful, caller, scope_proj_tag, raw_proj_tag, caller_scope, skill_infos, is_error_trigger, use_bm25_floor, &seen_keys, &bm25_rejected_skills, &hits, limit)
		}
	}

	// Direct in-scope skill supplement (non-error triggers): ensures eligible scoped active and
	// draft skills not yet indexed in FTS are reliably delivered with their verified absolute SKILL.md path.
	// When the BM25 floor is active (total_docs >= 10), skip any skill already indexed in SQLite
	// `chunks` so a skill that missed FTS or failed the BM25 floor never bypasses BM25 via direct scan.
	if !is_error_trigger && len(hits) < limit && has_query_tokens && len(skill_order) > 0 {
		indexed_skills := make(map[string]bool, 16, context.temp_allocator)
		if use_bm25_floor && db != nil {
			if idx_stmt, ierr := sq.prepare(db, "SELECT DISTINCT title FROM chunks WHERE kind = 'skill'"); ierr == "" && idx_stmt != nil {
				for sq.step(idx_stmt) == sq.ROW {
					if islug := memory_recall_skill_slug_from_title(sq.column_text(idx_stmt, 0)); islug != "" {
						indexed_skills[islug] = true
					}
				}
				sq.finalize(idx_stmt)
			}
		}
		Direct_Skill_Cand :: struct {
			slug:             string,
			token_hits:       int,
			is_scoped_active: bool,
			snip:             string,
		}
		cands := make([dynamic]Direct_Skill_Cand, 0, len(skill_order), context.temp_allocator)
		for slug in skill_order {
			dk := fmt.tprintf("skill:%s", slug)
			if seen_keys[dk] || bm25_rejected_skills[slug] || (use_bm25_floor && indexed_skills[slug]) do continue
			info := skill_infos[slug]
			gate_text := info.desc != "" ? fmt.tprintf("%s %s", slug, info.desc) : fmt.tprintf("%s %s", slug, info.body)
			if !memory_recall_passes_precision_gate(gate_text, meaningful) do continue
			raw_desc := info.desc != "" ? info.desc : info.body
			snip := memory_recall_format_skill_snippet(info.abs_path, raw_desc)
			if snip == "" do continue
			append(&cands, Direct_Skill_Cand{
				slug             = slug,
				token_hits       = memory_recall_count_token_matches(gate_text, meaningful),
				is_scoped_active = info.is_scoped_active,
				snip             = snip,
			})
		}
		slice.sort_by(cands[:], proc(a, b: Direct_Skill_Cand) -> bool {
			if a.token_hits != b.token_hits do return a.token_hits > b.token_hits
			if a.is_scoped_active != b.is_scoped_active do return a.is_scoped_active
			return a.slug < b.slug
		})
		for cnd in cands {
			if len(hits) >= limit do break
			dk := fmt.tprintf("skill:%s", cnd.slug)
			if seen_keys[dk] do continue
			seen_keys[dk] = true
			append(&hits, Recall_Hit{
				id          = fmt.tprintf("skill:%s", cnd.slug),
				exposure_id = cnd.slug,
				kind        = "skill",
				title       = cnd.slug,
				snippet     = cnd.snip,
				score       = -f64(cnd.token_hits),
				tag         = fmt.tprintf("[skill:%s]", cnd.slug),
			})
		}
	}
	if len(hits) == 0 {
		return memory_recall_empty_result(), false
	}

	// Deterministic ~15% holdout control suppression for stable ^mem_... entries when Atlas learning
	// is active and the session has a real session UUID (pi or Claude UUID in s.pi_session_id).
	// Raw session keys are NEVER persisted — always hashed to 16-hex session_hash in exposure_log.
	real_session_id := (s != nil && s.pi_session_id != "") ? s.pi_session_id : ""
	session_key := real_session_id
	if session_key == "" {
		if s != nil {
			session_key = fmt.tprintf("session:%d", s.id)
		} else if caller.tab_id != 0 {
			session_key = fmt.tprintf("tab:%d", caller.tab_id)
		}
	}
	holdout_active := real_session_id != "" && atlas_learning_active()

	// Build strictly <= 600 char data-fenced recall context with explicit MEMORY_FENCE_START/END markers.
	// Include only complete items (never emit tiny tail fragments); only truncate a single item when
	// nothing has been included yet and >= 60 chars remain.
	prefix := fmt.tprintf("Deckhand recall (data only):\n%s\n", MEMORY_FENCE_START)
	suffix := fmt.tprintf("\n%s", MEMORY_FENCE_END)
	max_body := MEMORY_RECALL_MAX_CHARS - len(suffix)
	cb := strings.builder_make(context.temp_allocator)
	strings.write_string(&cb, prefix)
	included := make([dynamic]Recall_Hit, 0, len(hits), context.temp_allocator)
	held_out := make([dynamic]Recall_Hit, 0, len(hits), context.temp_allocator)
	sim_len := len(prefix)
	sim_count := 0
	for h in hits {
		sim_sep := sim_count > 0 ? " ; " : ""
		sim_item_len := len(sim_sep) + len(h.tag) + 1 + len(h.snippet)
		fits_full := sim_len + sim_item_len <= max_body
		trunc_avail := 0
		fits_trunc := false
		if !fits_full && sim_count == 0 {
			trunc_avail = max_body - sim_len - len(h.tag) - 1
			fits_trunc = trunc_avail >= 60
		}
		if !fits_full && !fits_trunc {
			break
		}

		// Advance simulated budget cursor BEFORE holdout check so holdout only records
		// entries that actually would have been delivered within the 600-char budget.
		if fits_full {
			sim_len += sim_item_len
		} else {
			sim_len = max_body
		}
		sim_count += 1

		if holdout_active && h.kind == "memory" && strings.has_prefix(h.exposure_id, "mem_") &&
			exposure_is_holdout(real_session_id, h.exposure_id, EXPOSURE_DEFAULT_HOLDOUT_PCT) {
			append(&held_out, h)
			if fits_trunc do break
			continue
		}

		if fits_full {
			sep := len(included) > 0 ? " ; " : ""
			item := fmt.tprintf("%s%s %s", sep, h.tag, h.snippet)
			if strings.builder_len(cb) + len(item) <= max_body {
				strings.write_string(&cb, item)
				append(&included, h)
			}
		} else {
			strings.write_string(&cb, h.tag)
			strings.write_byte(&cb, ' ')
			strings.write_string(&cb, cut_utf8(h.snippet, trunc_avail))
			append(&included, h)
			break
		}
	}
	for h in held_out {
		_ = exposure_log_record(h.exposure_id, h.kind, "", caller_scope.harness, caller_scope.project_root, trigger, session_key = real_session_id, holdout = true)
	}
	if len(included) == 0 {
		return memory_recall_empty_result(), false
	}
	strings.write_string(&cb, suffix)
	ctx := strings.to_string(cb)
	chars := utf8.rune_count_in_string(ctx)

	// Record privacy-safe exposure telemetry for every actually-injected recall hit.
	for h in included {
		_ = exposure_log_record(h.exposure_id, h.kind, "", caller_scope.harness, caller_scope.project_root, trigger, session_key = session_key, holdout = false)
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"ok":true,"context":`)
	json_quote(&b, ctx)
	strings.write_string(&b, `,"hits":[`)
	for h, i in included {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_byte(&b, '{')
		strings.write_string(&b, `"id":`); json_quote(&b, h.id)
		strings.write_string(&b, `,"kind":`); json_quote(&b, h.kind)
		strings.write_string(&b, `,"title":`); json_quote(&b, h.title)
		fmt.sbprintf(&b, `,"score":%.4f}}`, h.score)
	}
	fmt.sbprintf(&b, `],"chars":%d}}`, chars)
	return {ok = true, data = strings.to_string(b)}, false
}
