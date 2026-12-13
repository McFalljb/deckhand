package core

// Atlas Phase 3.1b: Skill verification (`skill_verify`).
//
// Security & architectural invariants:
//   - Strict `.User_Here` (local user only) authority; refused to `.Panel`, `.Mod`, `.Control`,
//     `.Script`, and remote `.UI` (hub/web).
//   - Preview-confirmed execution:
//     * Static mode (`run_checks = false`, default) executes ZERO shell or subprocess commands:
//       runs deterministic `skill_lint_markdown`, checks referenced step commands/scripts,
//       validates every `## Verify` / `verify:` command against the plain-operand allowlist, and
//       returns `checks: [[argv...]...]` + `checks_digest = sha256(skill_raw || 0 || real_project_root)`
//       plus live/in-memory status (`idle` | `running` | `passed` | `failed`) and `last_check`
//       ONLY when an in-memory result matches `checks_digest`.
//     * Active mode (`run_checks = true`) requires `project_root` (verified git repo) and
//       `confirm_digest` matching the freshly computed `checks_digest` from the bytes just read,
//       refusing missing or stale digests fail-closed.
//   - Plain operands only, NEVER flags:
//     * Every allowed `verify:` command is either a project-relative `./<script>` (checked with
//       `O_NOFOLLOW` + checkout containment) or a fixed prefix from `SKILL_VERIFY_RUNNERS`
//       (`odin check|test`, `go test|vet`, `pytest`, `cargo test|check|clippy`,
//       `npm test|run test|run check`, `make test|check` — no `git`, interpreters, wrappers,
//       shells, or absolute paths).
//     * Extra operands (where permitted) must never start with `-` or `/`, must never contain
//       `=`, `@`, `~`, NUL/control bytes, shell metacharacters, or `..` path segments; `odin`
//       and `go` further require path-only operands (`.` or `./...`) to block remote imports.
//   - Shared-clone execution (NOT a sandbox — runs as the same OS user with the same network and
//     `$HOME`):
//     * Claims a single-active-run slot and spawns a background worker thread returning
//       `status: "running"` immediately (never blocking the core thread).
//     * Resolves HEAD sha, registers `defer os.remove_all(tmp_dir)` before cloning, creates a
//       `git clone --shared --no-checkout` into `TMPDIR` strictly outside `project_root`, checks
//       out `--detach <head_sha>` without touching the source repo's worktrees/refs/config/stash,
//       runs checks directly via `posix_spawnp` (NO `/bin/sh -c`) in their own process group,
//       drains past 64 KiB (`output_truncated`) without killing passing checks, and stores results
//       in a bounded 32-entry in-memory map keyed by `checks_digest` for the core's lifetime.
//   - Clean shutdown: `skill_verify_shutdown()` sets cancel, signals `-active_pgid` (SIGTERM then
//     SIGKILL), and waits for the worker's `defer os.remove_all(tmp_dir)` to finish.

import "base:runtime"
import "core:crypto"
import "core:crypto/sha2"
import "core:encoding/hex"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:thread"
import "core:time"

// ---- command ----

Skill_Verify :: struct {
	name:           string,
	project_root:   string `cmd:"omit,red=bytes"`,
	run_checks:     bool   `cmd:"omit"`,
	confirm_digest: string `cmd:"omit"`,
}

// ---- constants & runtime state ----

SKILL_VERIFY_DEFAULT_TIMEOUT :: 30 * time.Second
SKILL_VERIFY_OUTPUT_CAP :: 64 * 1024
SKILL_VERIFY_DIAG_OUTPUT_CAP :: 4 * 1024
SKILL_VERIFY_MAX_CMDS :: 32
SKILL_VERIFY_CACHE_MAX :: 32
SKILL_VERIFY_SHUTDOWN_GRACE :: 1500 * time.Millisecond

// Overridable in tests.
@(private = "package")
skill_verify_timeout := SKILL_VERIFY_DEFAULT_TIMEOUT

Skill_Verify_Outcome_Status :: enum {
	Passed,
	Failed,
}

Skill_Verify_Check_Status :: enum {
	Passed,
	Failed,
	Timed_Out,
	Start_Failed,
}

Skill_Verify_Check_Result :: struct {
	command:          string,
	status:           Skill_Verify_Check_Status,
	output_truncated: bool,
	output:           string, // bounded (<= 4 KiB) redacted UTF-8-safe diagnostic tail
}

Skill_Verify_Record :: struct {
	status:           Skill_Verify_Outcome_Status,
	head:             string,
	results:          []Skill_Verify_Check_Result,
	output_truncated: bool,
	checked_at:       i64,
	seq:              u64,
	summary:          string,
}

// Single-active-run worker coordination + bounded 32-entry in-memory results map.
@(private = "file")
skill_verify_mu: sync.Mutex
@(private = "file")
skill_verify_cond: sync.Cond
@(private = "file")
skill_verify_active: bool
@(private = "file")
skill_verify_active_skill: string // heap-owned while active
@(private = "file")
skill_verify_active_digest: string // heap-owned while active
@(private = "file")
skill_verify_cancel_requested: bool
@(private = "file")
skill_verify_active_pgid: posix.pid_t
@(private = "file")
skill_verify_last_tmp_dir: string // heap-owned; last temp clone dir created (for tests)
@(private = "file")
skill_verify_results: map[string]Skill_Verify_Record // heap-owned keys & values, max SKILL_VERIFY_CACHE_MAX
@(private = "file")
skill_verify_seq: u64

@(private = "file")
Skill_Verify_Job :: struct {
	name:              string,
	real_project_root: string,
	checks_digest:     string,
	verify_lines:      []string,
	validated_argvs:   [][]string,
	timeout:           time.Duration,
}

// ---- enum formatting ----

@(private = "file")
skill_verify_outcome_str :: proc(st: Skill_Verify_Outcome_Status) -> string {
	switch st {
	case .Passed: return "passed"
	case .Failed: return "failed"
	}
	return "failed"
}

@(private = "file")
skill_verify_check_status_str :: proc(st: Skill_Verify_Check_Status) -> string {
	switch st {
	case .Passed:       return "passed"
	case .Failed:       return "failed"
	case .Timed_Out:    return "timed_out"
	case .Start_Failed: return "start_failed"
	}
	return "failed"
}

// ---- in-memory result cache (bounded to 32 entries, keyed by checks_digest) ----

@(private = "file")
skill_verify_record_free :: proc(rec: ^Skill_Verify_Record, alloc: runtime.Allocator) {
	delete(rec.head, alloc)
	delete(rec.summary, alloc)
	for r in rec.results {
		delete(r.command, alloc)
		delete(r.output, alloc)
	}
	delete(rec.results, alloc)
	rec^ = {}
}

@(private = "file")
skill_verify_record_clone :: proc(rec: Skill_Verify_Record, alloc: runtime.Allocator) -> Skill_Verify_Record {
	out := Skill_Verify_Record{
		status           = rec.status,
		head             = strings.clone(rec.head, alloc),
		output_truncated = rec.output_truncated,
		checked_at       = rec.checked_at,
		seq              = rec.seq,
		summary          = strings.clone(rec.summary, alloc),
	}
	if len(rec.results) > 0 {
		out.results = make([]Skill_Verify_Check_Result, len(rec.results), alloc)
		for r, i in rec.results {
			out.results[i] = Skill_Verify_Check_Result{
				command          = strings.clone(r.command, alloc),
				status           = r.status,
				output_truncated = r.output_truncated,
				output           = strings.clone(r.output, alloc),
			}
		}
	}
	return out
}

@(private = "package")
skill_verify_cache_put :: proc(digest: string, rec: Skill_Verify_Record) {
	if digest == "" do return
	heap := runtime.heap_allocator()
	sync.lock(&skill_verify_mu)
	defer sync.unlock(&skill_verify_mu)

	if skill_verify_results == nil {
		skill_verify_results = make(map[string]Skill_Verify_Record, SKILL_VERIFY_CACHE_MAX, heap)
	}

	skill_verify_seq += 1
	stored := skill_verify_record_clone(rec, heap)
	stored.seq = skill_verify_seq

	if old, exists := &skill_verify_results[digest]; exists {
		skill_verify_record_free(old, heap)
		old^ = stored
		return
	}

	for len(skill_verify_results) >= SKILL_VERIFY_CACHE_MAX {
		oldest_key := ""
		oldest_seq := max(u64)
		for k, v in skill_verify_results {
			if v.seq < oldest_seq {
				oldest_seq = v.seq
				oldest_key = k
			}
		}
		if oldest_key == "" do break
		if old_rec, ok := &skill_verify_results[oldest_key]; ok {
			skill_verify_record_free(old_rec, heap)
		}
		delete_key(&skill_verify_results, oldest_key)
		delete(oldest_key, heap)
	}

	skill_verify_results[strings.clone(digest, heap)] = stored
}

@(private = "file")
skill_verify_cache_get_locked :: proc(digest: string, alloc: runtime.Allocator) -> (rec: Skill_Verify_Record, found: bool) {
	if digest == "" || skill_verify_results == nil do return {}, false
	r, ok := skill_verify_results[digest]
	if !ok do return {}, false
	return skill_verify_record_clone(r, alloc), true
}

@(private = "package")
skill_verify_cache_clear :: proc() {
	heap := runtime.heap_allocator()
	sync.lock(&skill_verify_mu)
	defer sync.unlock(&skill_verify_mu)
	for k, &v in skill_verify_results {
		skill_verify_record_free(&v, heap)
		delete(k, heap)
	}
	clear(&skill_verify_results)
	if skill_verify_last_tmp_dir != "" {
		delete(skill_verify_last_tmp_dir, heap)
		skill_verify_last_tmp_dir = ""
	}
}

@(private = "package")
skill_verify_cache_len :: proc() -> int {
	sync.lock(&skill_verify_mu)
	defer sync.unlock(&skill_verify_mu)
	return len(skill_verify_results)
}

@(private = "package")
skill_verify_get_last_tmp_dir :: proc(alloc := context.temp_allocator) -> string {
	sync.lock(&skill_verify_mu)
	defer sync.unlock(&skill_verify_mu)
	if skill_verify_last_tmp_dir == "" do return ""
	return strings.clone(skill_verify_last_tmp_dir, alloc)
}

// ---- lifecycle & clean shutdown ----

@(private = "file")
skill_verify_is_cancelled :: proc() -> bool {
	sync.lock(&skill_verify_mu)
	defer sync.unlock(&skill_verify_mu)
	return skill_verify_cancel_requested
}

@(private = "package")
skill_verify_is_running :: proc() -> bool {
	sync.lock(&skill_verify_mu)
	defer sync.unlock(&skill_verify_mu)
	return skill_verify_active
}

@(private = "package")
skill_verify_active_child_pgid :: proc() -> posix.pid_t {
	sync.lock(&skill_verify_mu)
	defer sync.unlock(&skill_verify_mu)
	return skill_verify_active_pgid
}

// Deterministic condvar wait for unit tests (zero sleep polling).
@(private = "package")
skill_verify_wait_for_idle :: proc(timeout := 10 * time.Second) -> bool {
	deadline := time.tick_add(time.tick_now(), timeout)
	sync.lock(&skill_verify_mu)
	defer sync.unlock(&skill_verify_mu)
	for skill_verify_active {
		left := time.tick_diff(time.tick_now(), deadline)
		if left <= 0 do return false
		sync.cond_wait_with_timeout(&skill_verify_cond, &skill_verify_mu, left)
	}
	return true
}

// Terminates any active skill_verify worker cleanly: sets cancel_requested, sends SIGTERM to the
// active child process group, waits briefly on skill_verify_cond, escalates to SIGKILL if still
// running, and waits for idle so the worker's `defer os.remove_all(tmp_dir)` completes cleanly.
skill_verify_shutdown :: proc() {
	sync.lock(&skill_verify_mu)
	defer sync.unlock(&skill_verify_mu)
	if !skill_verify_active do return

	skill_verify_cancel_requested = true
	if skill_verify_active_pgid > 0 {
		posix.kill(-skill_verify_active_pgid, .SIGTERM)
	}

	grace_deadline := time.tick_add(time.tick_now(), SKILL_VERIFY_SHUTDOWN_GRACE)
	for skill_verify_active {
		left := time.tick_diff(time.tick_now(), grace_deadline)
		if left <= 0 do break
		sync.cond_wait_with_timeout(&skill_verify_cond, &skill_verify_mu, min(left, 100 * time.Millisecond))
		if skill_verify_active && skill_verify_active_pgid > 0 {
			posix.kill(-skill_verify_active_pgid, .SIGTERM)
		}
	}

	if skill_verify_active && skill_verify_active_pgid > 0 {
		posix.kill(-skill_verify_active_pgid, .SIGKILL)
	}

	hard_deadline := time.tick_add(time.tick_now(), 5 * time.Second)
	for skill_verify_active {
		left := time.tick_diff(time.tick_now(), hard_deadline)
		if left <= 0 do break
		sync.cond_wait_with_timeout(&skill_verify_cond, &skill_verify_mu, min(left, 100 * time.Millisecond))
		if skill_verify_active && skill_verify_active_pgid > 0 {
			posix.kill(-skill_verify_active_pgid, .SIGKILL)
		}
	}
}

// ---- preview digest ----

// Computes sha256(skill_raw || 0x00 || real_project_root) as lowercase hex.
@(private = "package")
skill_verify_checks_digest :: proc(skill_raw, real_project_root: string, allocator := context.temp_allocator) -> string {
	ctx: sha2.Context_256
	sha2.init_256(&ctx)
	if len(skill_raw) > 0 {
		sha2.update(&ctx, transmute([]u8)skill_raw)
	}
	sep := [1]u8{0}
	sha2.update(&ctx, sep[:])
	if len(real_project_root) > 0 {
		sha2.update(&ctx, transmute([]u8)real_project_root)
	}
	digest: [32]u8
	sha2.final(&ctx, digest[:])
	return string(hex.encode(digest[:], allocator))
}

// ---- argv splitting & plain-operand allowlist validation ----

// Splits a single command string into argv words (honoring single and double quotes, NO shell
// evaluation or variable expansion). Fails closed on unclosed quotes or empty result.
@(private = "package")
skill_verify_split_argv :: proc(raw: string, allocator := context.temp_allocator) -> (argv: []string, ok: bool, err: string) {
	s := strings.trim_space(raw)
	if s == "" do return nil, false, "empty verify command"

	out := make([dynamic]string, 0, 8, allocator)
	cur := strings.builder_make(context.temp_allocator)
	in_single := false
	in_double := false
	has_tok := false

	i := 0
	for i < len(s) {
		c := s[i]
		if in_single {
			if c == '\'' {
				in_single = false
			} else {
				strings.write_byte(&cur, c)
			}
			i += 1
			continue
		}
		if in_double {
			if c == '"' {
				in_double = false
				i += 1
				continue
			}
			if c == '\\' && i + 1 < len(s) {
				nx := s[i + 1]
				if nx == '"' || nx == '\\' {
					strings.write_byte(&cur, nx)
					i += 2
					continue
				}
			}
			strings.write_byte(&cur, c)
			i += 1
			continue
		}

		switch c {
		case ' ', '\t':
			if has_tok {
				append(&out, strings.clone(strings.to_string(cur), allocator))
				strings.builder_reset(&cur)
				has_tok = false
			}
			i += 1
		case '\'':
			in_single = true
			has_tok = true
			i += 1
		case '"':
			in_double = true
			has_tok = true
			i += 1
		case '\\':
			if i + 1 >= len(s) {
				return nil, false, "trailing backslash in verify command"
			}
			has_tok = true
			strings.write_byte(&cur, s[i + 1])
			i += 2
		case:
			has_tok = true
			strings.write_byte(&cur, c)
			i += 1
		}
	}

	if in_single || in_double {
		return nil, false, "unclosed quote in verify command"
	}
	if has_tok {
		append(&out, strings.clone(strings.to_string(cur), allocator))
	}
	if len(out) == 0 {
		return nil, false, "empty verify command"
	}
	return out[:], true, ""
}

@(private = "file")
skill_verify_has_shell_meta :: proc(s: string) -> (bad: string, hit: bool) {
	for i in 0 ..< len(s) {
		c := s[i]
		if c == 0 || c == '\n' || c == '\r' {
			return "control character", true
		}
		switch c {
		case ';', '|', '&', '`', '>', '<':
			return fmt.tprintf("%q", rune(c)), true
		}
		if c == '$' && i + 1 < len(s) && (s[i + 1] == '(' || s[i + 1] == '{') {
			return s[i:i + 2], true
		}
	}
	return "", false
}

@(private = "file")
skill_verify_rel_script_syntax_ok :: proc(cmd0: string) -> bool {
	if !strings.has_prefix(cmd0, "./") || len(cmd0) <= 2 do return false
	for i in 0 ..< len(cmd0) {
		c := cmd0[i]
		if c < 0x20 || c == 0x7f do return false
		switch c {
		case '=', '@', '~', ';', '|', '&', '`', '>', '<', '$', '(', ')', '{', '}', '\\', '*', '?', '!':
			return false
		}
	}
	rest := cmd0[2:]
	for seg in strings.split(rest, "/", context.temp_allocator) {
		if seg == "" || seg == "." || seg == ".." do return false
	}
	return true
}

// Generic plain-operand validator: NEVER accepts flags, absolute paths, assignments, remote
// specifiers, shell metacharacters, or `..` path traversal segments.
// When `path_only == true`, requires `.` or `./...` (blocking remote Go import paths).
@(private = "package")
skill_verify_operand_ok :: proc(arg: string, path_only: bool) -> bool {
	if arg == "" do return false
	if arg[0] == '-' || arg[0] == '/' do return false
	for i in 0 ..< len(arg) {
		c := arg[i]
		if c < 0x20 || c == 0x7f do return false
		switch c {
		case '=', '@', '~', ';', '|', '&', '`', '>', '<', '$', '(', ')', '{', '}', '\\', '*', '?', '!':
			return false
		}
	}
	for seg in strings.split(arg, "/", context.temp_allocator) {
		if seg == ".." do return false
	}
	if path_only {
		if arg != "." && !strings.has_prefix(arg, "./") {
			return false
		}
	}
	return true
}

@(private = "file")
Skill_Verify_Operand_Mode :: enum {
	None,      // NO extra operands allowed after prefix
	Plain,     // plain operands allowed (path_only = false)
	Path_Only, // path operands only (path_only = true: "." or "./...")
}

@(private = "file")
Skill_Verify_Runner :: struct {
	prefix:   []string,
	operands: Skill_Verify_Operand_Mode,
}

@(private = "file")
SKILL_VERIFY_RUNNERS := [?]Skill_Verify_Runner {
	{prefix = {"odin", "check"},       operands = .Path_Only},
	{prefix = {"odin", "test"},        operands = .Path_Only},
	{prefix = {"go", "test"},          operands = .Path_Only},
	{prefix = {"go", "vet"},           operands = .Path_Only},
	{prefix = {"pytest"},              operands = .Plain},
	{prefix = {"cargo", "test"},       operands = .None},
	{prefix = {"cargo", "check"},      operands = .None},
	{prefix = {"cargo", "clippy"},     operands = .None},
	{prefix = {"npm", "test"},         operands = .None},
	{prefix = {"npm", "run", "test"},  operands = .None},
	{prefix = {"npm", "run", "check"}, operands = .None},
	{prefix = {"make", "test"},        operands = .None},
	{prefix = {"make", "check"},       operands = .None},
}

// Strict plain-operand allowlist validator for `verify:` commands (fail-closed).
// Allows ONLY:
//   - Project-relative `./<script>` (no `..` traversal; O_NOFOLLOW checked in clone) + plain operands
//   - Fixed runner prefixes in `SKILL_VERIFY_RUNNERS` with their permitted operand mode (NEVER flags)
// Refuses all flags, `git`, interpreters, wrappers, shells, absolute paths, and unknown commands.
@(private = "package")
skill_verify_validate_cmd :: proc(raw: string, allocator := context.temp_allocator) -> (argv: []string, err: string) {
	s := strings.trim_space(raw)
	if s == "" do return nil, "empty verify command"

	// 1. Strict raw metacharacter & control-char rejection.
	if bad, hit := skill_verify_has_shell_meta(s); hit {
		return nil, fmt.tprintf("verify command contains forbidden shell metacharacter %s", bad)
	}

	// 2. Quote-aware argv splitting (zero shell evaluation).
	parts, ok, serr := skill_verify_split_argv(s, allocator)
	if !ok do return nil, serr

	cmd0 := parts[0]
	if cmd0 == "" || strings.index_byte(cmd0, 0) >= 0 {
		return nil, "invalid executable in verify command"
	}

	// 3. Project-relative `./...` script path + plain operands only (no flags).
	if strings.has_prefix(cmd0, "./") {
		if !skill_verify_rel_script_syntax_ok(cmd0) {
			return nil, fmt.tprintf("verify command relative script %q is invalid or traverses directories", cmd0)
		}
		for arg in parts[1:] {
			if !skill_verify_operand_ok(arg, path_only = false) {
				return nil, fmt.tprintf("verify command refuses argument %q (plain operands only, no flags)", arg)
			}
		}
		return parts, ""
	}

	// Refuse any other path with `/` (e.g. absolute `/tmp/payload`, `../escape`, `dir/script`).
	if strings.contains(cmd0, "/") {
		return nil, fmt.tprintf("verify command refuses non-relative executable path %q (only ./ scripts or vetted runners allowed)", cmd0)
	}

	// 4. Fixed runner table lookup (case-insensitive executable, exact subcommand prefix).
	exe := strings.to_lower(cmd0, context.temp_allocator)
	for r in SKILL_VERIFY_RUNNERS {
		if len(parts) < len(r.prefix) do continue
		if exe != r.prefix[0] do continue
		matched := true
		for i in 1 ..< len(r.prefix) {
			if parts[i] != r.prefix[i] {
				matched = false
				break
			}
		}
		if !matched do continue

		rest := parts[len(r.prefix):]
		switch r.operands {
		case .None:
			if len(rest) > 0 {
				return nil, fmt.tprintf("verify command %q does not allow extra arguments (got %q)",
					strings.join(r.prefix, " ", context.temp_allocator), rest[0])
			}
		case .Plain:
			for arg in rest {
				if !skill_verify_operand_ok(arg, path_only = false) {
					return nil, fmt.tprintf("verify command refuses argument %q (plain operands only, no flags)", arg)
				}
			}
		case .Path_Only:
			for arg in rest {
				if !skill_verify_operand_ok(arg, path_only = true) {
					return nil, fmt.tprintf("verify command refuses argument %q (only local path operands '.' or './...' allowed, no flags)", arg)
				}
			}
		}
		return parts, ""
	}

	return nil, fmt.tprintf("verify command %q is not in the vetted allowlist (use a committed ./ script for custom flags)", s)
}

// ---- command extraction from skill markdown ----

// Known shell/build/test CLI executables for static numbered-step command checks.
// Prevents bare prose identifiers like `HOLDER_REV` or `main` from being falsely flagged as missing commands.
@(private = "file")
skill_verify_is_known_shell_cmd :: proc(cmd: string) -> bool {
	if cmd == "" do return false
	switch cmd {
	case "git", "odin", "go", "cargo", "rustc", "npm", "npx", "pnpm", "yarn",
	     "node", "bun", "deno", "python", "python3", "pip", "uv", "pytest", "ruff",
	     "make", "cmake", "rg", "grep", "fd", "find", "sed", "awk", "curl", "wget",
	     "sh", "bash", "zsh", "cat", "ls", "cp", "mv", "rm", "mkdir", "chmod",
	     "sqlite3", "jq", "ssh", "scp", "rsync", "tar", "unzip", "xcodebuild",
	     "swift", "clang", "gcc", "docker", "kubectl", "gh", "deckhand", "deckhand-core-serve":
		return true
	}
	return false
}

// Extracts inline backticked spans (`...`) from a line, ignoring fenced code delimiters (```).
@(private = "file")
skill_verify_extract_inline_backticks :: proc(line: string, out: ^[dynamic]string) {
	i := 0
	for i < len(line) {
		if line[i] == '`' {
			run := 0
			for i + run < len(line) && line[i + run] == '`' do run += 1
			if run > 1 {
				i += run
				continue
			}
			end := strings.index_byte(line[i + 1:], '`')
			if end < 0 do break
			inner := strings.trim_space(line[i + 1:i + 1 + end])
			if inner != "" {
				append(out, inner)
			}
			i += end + 2
			continue
		}
		i += 1
	}
}

// Extracts a command token from a numbered-step inline backtick span ONLY if it is a
// project-relative `./...` script or a known shell/build/test CLI executable.
@(private = "file")
skill_verify_step_cmd_token :: proc(span: string) -> (cmd0: string, ok: bool) {
	s := strings.trim_space(span)
	if s == "" do return "", false
	if strings.has_prefix(s, "$ ") {
		s = strings.trim_space(s[2:])
	}
	if s == "" do return "", false

	// Skip leading KEY=VALUE env assignments (e.g. `PATH=/usr/bin:$PATH ./build.sh test`).
	fields := strings.fields(s, context.temp_allocator)
	fi := 0
	for fi < len(fields) {
		tok := fields[fi]
		eq := strings.index_byte(tok, '=')
		if eq > 0 && !strings.has_prefix(tok, "-") && !strings.has_prefix(tok, "./") && !strings.has_prefix(tok, "/") {
			fi += 1
			continue
		}
		break
	}
	if fi >= len(fields) do return "", false

	tok := strings.trim(fields[fi], `"'`)
	if tok == "" || strings.index_byte(tok, '(') >= 0 do return "", false

	if strings.has_prefix(tok, "./") {
		if !skill_verify_rel_script_syntax_ok(tok) do return "", false
		return tok, true
	}
	if strings.contains(tok, "/") do return "", false
	if skill_verify_is_known_shell_cmd(tok) {
		return tok, true
	}
	return "", false
}

// Parses a `verify:` line (case-insensitive, optional bullet prefix).
// When the text after `verify:` starts with a backticked command span (e.g.,
// ``Verify: `./scripts/check.sh` passes``) and the trailing prose contains no shell
// metacharacters, unwraps the backticked command span cleanly. Any unquoted command with
// embedded backticks (e.g. ``verify: echo `whoami` ``) or trailing metacharacters is preserved
// raw so the strict validator rejects it fail-closed.
@(private = "file")
skill_verify_strip_verify_prefix :: proc(line: string) -> (cmd: string, is_verify: bool) {
	t := strings.trim_space(line)
	if strings.has_prefix(t, "- ") || strings.has_prefix(t, "* ") || strings.has_prefix(t, "+ ") {
		t = strings.trim_space(t[2:])
	}
	if len(t) >= 7 && strings.equal_fold(t[:7], "verify:") {
		rest := strings.trim_space(t[7:])
		if len(rest) >= 2 && rest[0] == '`' {
			close := strings.index_byte(rest[1:], '`')
			if close > 0 {
				inner := strings.trim_space(rest[1:1 + close])
				trailing := rest[2 + close:]
				if _, trail_bad := skill_verify_has_shell_meta(trailing); !trail_bad {
					return inner, true
				}
			}
		}
		return rest, true
	}
	return "", false
}

@(private = "file")
Skill_Parsed_Commands :: struct {
	step_cmd_tokens: [dynamic]string, // deduplicated command/script tokens to check for static existence
	verify_lines:    [dynamic]string, // explicit verify commands from `verify:` lines / `## Verify` section
}

@(private = "file")
skill_verify_append_unique :: proc(arr: ^[dynamic]string, val: string) {
	if val == "" || len(arr^) >= SKILL_VERIFY_MAX_CMDS do return
	for existing in arr^ {
		if existing == val do return
	}
	append(arr, val)
}

@(private = "file")
skill_verify_token_from_verify_line :: proc(vcmd: string) -> (tok: string, ok: bool) {
	parts, pok, _ := skill_verify_split_argv(vcmd, context.temp_allocator)
	if !pok || len(parts) == 0 do return "", false
	cmd0 := parts[0]
	if strings.has_prefix(cmd0, "./") {
		if !skill_verify_rel_script_syntax_ok(cmd0) do return "", false
		return cmd0, true
	}
	if strings.contains(cmd0, "/") do return "", false
	return cmd0, true
}

// Parses a skill body for:
//   1. Backticked shell commands in numbered steps (outside ## Error Recovery / ## Troubleshooting).
//   2. Explicit `verify: <cmd>` lines and commands under a `## Verify` heading.
@(private = "file")
skill_verify_parse_body :: proc(body: string, allocator := context.temp_allocator) -> Skill_Parsed_Commands {
	out: Skill_Parsed_Commands
	out.step_cmd_tokens = make([dynamic]string, 0, 8, allocator)
	out.verify_lines = make([dynamic]string, 0, 8, allocator)

	in_fence := false
	in_recovery := false
	in_verify := false
	in_step := false

	lines := strings.split_lines(body, context.temp_allocator)
	for raw_line in lines {
		t := strings.trim_space(raw_line)
		if strings.has_prefix(t, "```") {
			in_fence = !in_fence
			continue
		}

		if !in_fence && strings.has_prefix(t, "#") {
			low_h := strings.to_lower(strings.trim_left(t, "# \t"), context.temp_allocator)
			in_step = false
			if strings.has_prefix(low_h, "error recovery") || strings.has_prefix(low_h, "troubleshooting") || strings.has_prefix(low_h, "error-recovery") {
				in_recovery = true
				in_verify = false
			} else if low_h == "verify" || strings.has_prefix(low_h, "verify ") || strings.has_prefix(low_h, "verification") {
				in_verify = true
				in_recovery = false
			} else {
				in_recovery = false
				in_verify = false
			}
			continue
		}

		if in_recovery do continue

		// Explicit `verify:` lines outside fences (anywhere outside Error Recovery).
		if !in_fence {
			if vcmd, is_v := skill_verify_strip_verify_prefix(t); is_v {
				if len(out.verify_lines) < SKILL_VERIFY_MAX_CMDS {
					append(&out.verify_lines, strings.clone(vcmd, allocator))
				}
				if tok, tok_ok := skill_verify_token_from_verify_line(vcmd); tok_ok {
					skill_verify_append_unique(&out.step_cmd_tokens, strings.clone(tok, allocator))
				}
				continue
			}
		}

		// Lines inside `## Verify` section.
		if in_verify {
			if t == "" do continue
			if in_fence {
				if strings.has_prefix(t, "#") do continue
				if len(out.verify_lines) < SKILL_VERIFY_MAX_CMDS {
					append(&out.verify_lines, strings.clone(t, allocator))
				}
				if tok, tok_ok := skill_verify_token_from_verify_line(t); tok_ok {
					skill_verify_append_unique(&out.step_cmd_tokens, strings.clone(tok, allocator))
				}
				continue
			}
			cand := t
			if strings.has_prefix(cand, "- ") || strings.has_prefix(cand, "* ") || strings.has_prefix(cand, "+ ") {
				cand = strings.trim_space(cand[2:])
			}
			spans := make([dynamic]string, 0, 4, context.temp_allocator)
			skill_verify_extract_inline_backticks(cand, &spans)
			if len(spans) > 0 {
				for sp in spans {
					if len(out.verify_lines) < SKILL_VERIFY_MAX_CMDS {
						append(&out.verify_lines, strings.clone(sp, allocator))
					}
					if tok, tok_ok := skill_verify_token_from_verify_line(sp); tok_ok {
						skill_verify_append_unique(&out.step_cmd_tokens, strings.clone(tok, allocator))
					}
				}
			} else if strings.has_prefix(t, "- ") || strings.has_prefix(t, "* ") || strings.has_prefix(t, "+ ") {
				if len(out.verify_lines) < SKILL_VERIFY_MAX_CMDS {
					append(&out.verify_lines, strings.clone(cand, allocator))
				}
				if tok, tok_ok := skill_verify_token_from_verify_line(cand); tok_ok {
					skill_verify_append_unique(&out.step_cmd_tokens, strings.clone(tok, allocator))
				}
			}
			continue
		}

		// Numbered steps outside fences: extract only `./...` scripts and known shell commands.
		if !in_fence {
			if _, _, is_step := skill_line_numbered_step(raw_line); is_step {
				in_step = true
			}
			if in_step {
				spans := make([dynamic]string, 0, 4, context.temp_allocator)
				skill_verify_extract_inline_backticks(raw_line, &spans)
				for sp in spans {
					if tok, tok_ok := skill_verify_step_cmd_token(sp); tok_ok {
						skill_verify_append_unique(&out.step_cmd_tokens, strings.clone(tok, allocator))
					}
				}
			}
		}
	}

	return out
}

// ---- static existence checks (O_NOFOLLOW relative file in project_root OR executable on PATH) ----

// Checks if relative path `rel` exists as a non-symlink regular file strictly inside `real_root`.
// Uses O_NOFOLLOW + fd_real_path containment check to close parent-symlink TOCTOU.
@(private = "file")
skill_verify_rel_file_exists :: proc(real_root, rel: string) -> (abs_path: string, ok: bool) {
	if real_root == "" || rel == "" do return "", false
	clean_rel := strings.trim_prefix(rel, "./")
	if clean_rel == "" || strings.has_prefix(clean_rel, "/") || strings.index_byte(clean_rel, 0) >= 0 {
		return "", false
	}
	for seg in strings.split(clean_rel, "/", context.temp_allocator) {
		if seg == "" || seg == "." || seg == ".." do return "", false
	}

	cand := fmt.tprintf("%s/%s", real_root, clean_rel)
	if memory_is_symlink_path(cand) do return "", false
	cpath := strings.clone_to_cstring(cand, context.temp_allocator)
	fd := posix.open(cpath, {.NOFOLLOW, .NONBLOCK, .CLOEXEC})
	if fd < 0 do return "", false
	defer posix.close(fd)

	st: posix.stat_t
	if posix.fstat(fd, &st) != .OK || !posix.S_ISREG(st.st_mode) do return "", false
	real_file := fd_real_path(fd)
	if real_file == "" do return "", false
	prefix := real_root == "/" ? "/" : fmt.tprintf("%s/", real_root)
	if !strings.has_prefix(real_file, prefix) do return "", false
	return real_file, true
}

@(private = "file")
skill_verify_path_executable_exists :: proc(name: string) -> bool {
	if name == "" || strings.contains(name, "/") || strings.index_byte(name, 0) >= 0 do return false
	path_env := os.get_env("PATH", context.temp_allocator)
	if path_env == "" do return false
	for dir in strings.split(path_env, ":", context.temp_allocator) {
		d := strings.trim_right(strings.trim_space(dir), "/")
		if d == "" do continue
		cand := fmt.tprintf("%s/%s", d, name)
		ccand := strings.clone_to_cstring(cand, context.temp_allocator)
		st: posix.stat_t
		if posix.stat(ccand, &st) != .OK || !posix.S_ISREG(st.st_mode) do continue
		if posix.access(ccand, {.X_OK}) == .OK do return true
	}
	return false
}

// ---- direct argv subprocess execution (NO /bin/sh -c, own process group, drain past 64 KiB cap) ----

@(private = "file")
skill_verify_cloexec :: proc(fd: posix.FD) {
	if fd >= 0 do posix.fcntl(fd, .SETFD, i32(posix.FD_CLOEXEC))
}

// Executes `argv` directly via `posix_spawnp` (NO `/bin/sh -c`, safe under CEF atfork) inside
// `work_dir` in its own process group (`POSIX_SPAWN_SETPGROUP`).
// - Publishes `pid` to `skill_verify_active_pgid` under `skill_verify_mu` so `skill_verify_shutdown()`
//   can kill the process group immediately.
// - Captures up to `cap` bytes of merged stdout+stderr; past `cap`, continues draining and
//   discarding remaining bytes (`output_truncated = true`) so passing test suites are NEVER killed.
// - On timeout or shutdown cancellation, sends SIGTERM then SIGKILL to `-pid` (entire process group)
//   so grandchildren cannot hold pipes open.
@(private = "file")
skill_verify_run_argv :: proc(
	work_dir: string,
	argv: []string,
	timeout: time.Duration,
	cap: int,
) -> (out: string, status: Run_Status, output_truncated: bool, cancelled: bool) {
	if len(argv) == 0 || work_dir == "" do return "", .Start_Failed, false, false
	if skill_verify_is_cancelled() do return "", .Failed, false, true

	// Resolve `./...` script inside work_dir with O_NOFOLLOW + containment before posix_spawnp.
	exec_argv := make([]string, len(argv), context.temp_allocator)
	copy(exec_argv, argv)
	if strings.has_prefix(exec_argv[0], "./") {
		resolved, ok := skill_verify_rel_file_exists(work_dir, exec_argv[0])
		if !ok do return "", .Start_Failed, false, false
		exec_argv[0] = resolved
	}
	when ODIN_TEST do test_guard_argv("skill_verify_run_argv", exec_argv, allow_tools = true)

	cargv := make([]cstring, len(exec_argv) + 1, context.temp_allocator)
	for a, i in exec_argv do cargv[i] = strings.clone_to_cstring(a, context.temp_allocator)

	pipe_out: [2]posix.FD
	if posix.pipe(&pipe_out) != .OK do return "", .Start_Failed, false, false
	defer posix.close(pipe_out[0])

	null_fd := posix.open("/dev/null", {.RDWR, .CLOEXEC})
	if null_fd < 0 {
		posix.close(pipe_out[1])
		return "", .Start_Failed, false, false
	}
	defer posix.close(null_fd)

	skill_verify_cloexec(pipe_out[0])
	skill_verify_cloexec(pipe_out[1])

	attr, fa: [512]u8
	posix_spawnattr_init(&attr)
	defer posix_spawnattr_destroy(&attr)
	posix_spawnattr_setflags(&attr, i16(POSIX_SPAWN_SETPGROUP | POSIX_SPAWN_CLOEXEC_DEFAULT))
	posix_spawnattr_setpgroup(&attr, 0) // child leads its own process group (pgid == pid)

	posix_spawn_file_actions_init(&fa)
	defer posix_spawn_file_actions_destroy(&fa)
	posix_spawn_file_actions_adddup2(&fa, i32(null_fd), 0)
	posix_spawn_file_actions_adddup2(&fa, i32(pipe_out[1]), 1)
	posix_spawn_file_actions_adddup2(&fa, i32(pipe_out[1]), 2)
	posix_spawn_file_actions_addchdir_np(&fa, strings.clone_to_cstring(work_dir, context.temp_allocator))

	pid: posix.pid_t
	sync.rw_mutex_shared_lock(&fork_lock)
	err := posix.posix_spawnp(&pid, cargv[0], &fa, &attr, raw_data(cargv), posix.environ)
	sync.rw_mutex_shared_unlock(&fork_lock)
	posix.close(pipe_out[1])
	if err != .NONE do return "", .Start_Failed, false, false

	// Publish pgid immediately so skill_verify_shutdown() can signal -pid while pid is unreaped.
	// Invariant: `skill_verify_active_pgid` is cleared under `skill_verify_mu` and every
	// `posix.kill(-pid, ...)` completes BEFORE `waitpid(pid, ...)` reaps the child, so neither
	// `skill_verify_run_argv` nor `skill_verify_shutdown()` can ever signal a reused PID.
	sync.lock(&skill_verify_mu)
	skill_verify_active_pgid = pid
	already_cancelled := skill_verify_cancel_requested
	sync.unlock(&skill_verify_mu)

	clear_pgid :: proc(pid: posix.pid_t) {
		sync.lock(&skill_verify_mu)
		if skill_verify_active_pgid == pid {
			skill_verify_active_pgid = 0
		}
		sync.unlock(&skill_verify_mu)
	}
	defer clear_pgid(pid)

	exited_unreaped :: proc(pid: posix.pid_t) -> bool {
		info: posix.siginfo_t
		return posix.waitid(.P_PID, posix.id_t(pid), &info, {.EXITED, .NOHANG, .NOWAIT}) == 0 && info.si_pid == pid
	}

	b := strings.builder_make(context.temp_allocator)
	deadline := time.tick_now()._nsec + i64(timeout)
	buf: [8 * 1024]u8
	pipe_open := true
	exited := false
	wstatus: i32
	status = .Ok
	cancelled = already_cancelled

	for !cancelled {
		if pipe_open {
			pfd := [1]posix.pollfd{{fd = pipe_out[0], events = {.IN}}}
			pr := posix.poll(&pfd[0], 1, 50)
			if pr > 0 {
				n := posix.read(pipe_out[0], &buf[0], len(buf))
				if n <= 0 {
					pipe_open = false
				} else {
					room := cap - strings.builder_len(b)
					if room > 0 {
						strings.write_bytes(&b, buf[:min(int(n), room)])
					}
					if int(n) > room {
						// Keep draining & discarding so passing test suites are never killed.
						output_truncated = true
					}
				}
			} else if pr == 0 && exited {
				// Direct child already exited (still unreaped) and no buffered output remains:
				// kill any lingering grandchild holding pipe_out[1] open so we don't stall.
				posix.kill(-pid, .SIGKILL)
				pipe_open = false
			}
		} else {
			time.sleep(10 * time.Millisecond)
		}
		if !exited && exited_unreaped(pid) do exited = true
		if exited && !pipe_open do break
		if skill_verify_is_cancelled() {
			cancelled = true
			break
		}
		if time.tick_now()._nsec > deadline {
			status = .Timed_Out
			break
		}
	}

	if cancelled || status == .Timed_Out {
		// Kill entire process group (-pid) while pid is still unreaped.
		posix.kill(-pid, .SIGTERM)
		grace := cancelled ? min(changes_kill_grace, 300 * time.Millisecond) : changes_kill_grace
		grace_end := time.tick_now()._nsec + i64(grace)
		for !exited && time.tick_now()._nsec < grace_end {
			if exited_unreaped(pid) do exited = true
			else do time.sleep(20 * time.Millisecond)
		}
		posix.kill(-pid, .SIGKILL)
		clear_pgid(pid)
		for posix.waitpid(pid, &wstatus, {}) < 0 && posix.errno() == .EINTR {}
		if cancelled do status = .Failed
		return strings.to_string(b), status, output_truncated, cancelled
	}

	// Clean up any stray background descendants while pid is still unreaped, then clear pgid and reap.
	posix.kill(-pid, .SIGKILL)
	clear_pgid(pid)
	for posix.waitpid(pid, &wstatus, {}) < 0 && posix.errno() == .EINTR {}
	if !(posix.WIFEXITED(wstatus) && posix.WEXITSTATUS(wstatus) == 0) do status = .Failed
	return strings.to_string(b), status, output_truncated, false
}

// Runs git via `skill_verify_run_argv` (with GIT_FLAGS: hooks & fsmonitor disabled) so slow
// rev-parse/clone/checkout operations are immediately cancellable by `skill_verify_shutdown()`.
@(private = "file")
skill_verify_run_git :: proc(work_dir: string, timeout: time.Duration, args: ..string) -> (out: string, ok: bool, cancelled: bool) {
	cmd := make([dynamic]string, 0, len(GIT_FLAGS) + len(args), context.temp_allocator)
	flags := GIT_FLAGS
	append(&cmd, ..flags[:])
	append(&cmd, ..args)
	out_s, st, _, canc := skill_verify_run_argv(work_dir, cmd[:], timeout, SKILL_VERIFY_OUTPUT_CAP)
	return out_s, st == .Ok, canc
}

// Redacts secrets first, then returns a UTF-8-safe tail capped at `SKILL_VERIFY_DIAG_OUTPUT_CAP`
// (4 KiB) so failed/timed-out checks carry actionable diagnostics without leaking secrets.
@(private = "package")
skill_verify_format_diag_output :: proc(raw: string, allocator := context.temp_allocator) -> (diag: string, truncated: bool) {
	if raw == "" do return "", false
	red := memory_redact(raw, context.temp_allocator)
	red = strings.trim_right(red, "\x00")
	if len(red) <= SKILL_VERIFY_DIAG_OUTPUT_CAP {
		return strings.clone(red, allocator), false
	}
	start := len(red) - SKILL_VERIFY_DIAG_OUTPUT_CAP
	for start < len(red) && (red[start] & 0xC0) == 0x80 {
		start += 1
	}
	return strings.clone(red[start:], allocator), true
}

// ---- zero-subprocess HEAD SHA peek (for static preview staleness detection) ----

@(private = "file")
skill_verify_is_git_sha :: proc(s: string) -> bool {
	if len(s) != 40 && len(s) != 64 do return false
	for i in 0 ..< len(s) {
		c := s[i]
		is_hex := (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f') || (c >= 'A' && c <= 'F')
		if !is_hex do return false
	}
	return true
}

@(private = "file")
skill_verify_read_ref_sha :: proc(path: string, allocator := context.temp_allocator) -> string {
	if path == "" || memory_is_symlink_path(path) do return ""
	raw, exists, rerr := memory_read_text_nofollow(path, context.temp_allocator)
	if rerr != "" || !exists do return ""
	s := strings.trim_space(raw)
	if !skill_verify_is_git_sha(s) do return ""
	return strings.to_lower(s, allocator)
}

// Pure file-read, zero-subprocess lookup of `HEAD` SHA for `project_root` (supports normal `.git`
// directories, linked worktree `.git` gitfiles verified via `wt_verified`, detached HEAD, loose
// refs, and `packed-refs`). Returns "" cleanly on any non-git directory or unusual format.
@(private = "package")
skill_verify_peek_head_sha :: proc(project_root: string, allocator := context.temp_allocator) -> string {
	if project_root == "" do return ""
	common_dir := wt_verified(project_root)
	if common_dir == "" do return ""

	git_entry := fmt.tprintf("%s/.git", project_root)
	fi, err := os.lstat(git_entry, context.temp_allocator)
	if err != nil do return ""

	git_dir := common_dir
	if fi.type == .Regular {
		raw_gf, exists, rerr := memory_read_text_nofollow(git_entry, context.temp_allocator)
		if rerr != "" || !exists do return ""
		trimmed := strings.trim_space(raw_gf)
		if !strings.has_prefix(trimmed, "gitdir:") do return ""
		gd := strings.trim_space(trimmed[len("gitdir:"):])
		if gd == "" do return ""
		if !filepath.is_abs(gd) {
			joined, jerr := filepath.join({project_root, gd}, context.temp_allocator)
			if jerr != nil do return ""
			gd = joined
		}
		gd = strings.trim_right(fs_real(gd), "/")
		if gd == "" do return ""
		git_dir = gd
	} else if fi.type != .Directory {
		return ""
	}

	head_path := fmt.tprintf("%s/HEAD", git_dir)
	if memory_is_symlink_path(head_path) do return ""
	head_raw, hexists, herr := memory_read_text_nofollow(head_path, context.temp_allocator)
	if herr != "" || !hexists do return ""
	head_line := strings.trim_space(head_raw)
	if head_line == "" do return ""

	// Detached HEAD: direct SHA.
	if skill_verify_is_git_sha(head_line) {
		return strings.to_lower(head_line, allocator)
	}

	// Symbolic ref: `ref: refs/heads/...`
	if !strings.has_prefix(head_line, "ref:") do return ""
	ref_name := strings.trim_space(head_line[len("ref:"):])
	if ref_name == "" || strings.has_prefix(ref_name, "/") || strings.contains(ref_name, "\\") ||
	   strings.index_byte(ref_name, 0) >= 0 || strings.index_byte(ref_name, '\n') >= 0 || strings.index_byte(ref_name, '\r') >= 0 {
		return ""
	}
	for seg in strings.split(ref_name, "/", context.temp_allocator) {
		if seg == "" || seg == "." || seg == ".." do return ""
	}

	// 1. Loose ref under per-worktree git_dir, then common_dir.
	if sha := skill_verify_read_ref_sha(fmt.tprintf("%s/%s", git_dir, ref_name), allocator); sha != "" {
		return sha
	}
	if git_dir != common_dir {
		if sha := skill_verify_read_ref_sha(fmt.tprintf("%s/%s", common_dir, ref_name), allocator); sha != "" {
			return sha
		}
	}

	// 2. Fallback to `<common_dir>/packed-refs`.
	packed_path := fmt.tprintf("%s/packed-refs", common_dir)
	if memory_is_symlink_path(packed_path) do return ""
	packed_raw, pexists, perr := memory_read_text_nofollow(packed_path, context.temp_allocator)
	if perr != "" || !pexists do return ""
	for line in strings.split_lines(packed_raw, context.temp_allocator) {
		t := strings.trim_space(line)
		if t == "" || t[0] == '#' || t[0] == '^' do continue
		sp := strings.index_byte(t, ' ')
		if sp <= 0 || sp + 1 >= len(t) do continue
		sha := t[:sp]
		name := strings.trim_space(t[sp + 1:])
		if name == ref_name && skill_verify_is_git_sha(sha) {
			return strings.to_lower(sha, allocator)
		}
	}
	return ""
}

// ---- background worker thread ----

@(private = "file")
skill_verify_job_free :: proc(job: ^Skill_Verify_Job) {
	if job == nil do return
	heap := runtime.heap_allocator()
	delete(job.name, heap)
	delete(job.real_project_root, heap)
	delete(job.checks_digest, heap)
	for s in job.verify_lines do delete(s, heap)
	delete(job.verify_lines, heap)
	for argv in job.validated_argvs {
		for a in argv do delete(a, heap)
		delete(argv, heap)
	}
	delete(job.validated_argvs, heap)
	free(job, heap)
}

@(private = "file")
skill_verify_worker :: proc(job: ^Skill_Verify_Job) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	defer {
		skill_verify_job_free(job)
		heap := runtime.heap_allocator()
		sync.lock(&skill_verify_mu)
		skill_verify_active = false
		skill_verify_cancel_requested = false
		skill_verify_active_pgid = 0
		if skill_verify_active_skill != "" {
			delete(skill_verify_active_skill, heap)
			skill_verify_active_skill = ""
		}
		if skill_verify_active_digest != "" {
			delete(skill_verify_active_digest, heap)
			skill_verify_active_digest = ""
		}
		sync.cond_broadcast(&skill_verify_cond)
		sync.unlock(&skill_verify_mu)
	}

	if skill_verify_is_cancelled() do return

	store_outcome :: proc(
		digest, head: string,
		passed, any_truncated: bool,
		summary: string,
		results: []Skill_Verify_Check_Result,
	) {
		skill_verify_cache_put(digest, Skill_Verify_Record{
			status           = passed ? .Passed : .Failed,
			head             = head,
			results          = results,
			output_truncated = any_truncated,
			checked_at       = time.now()._nsec / 1_000_000_000,
			summary          = summary,
		})
	}

	// 1. Resolve HEAD sha from project_root (handles detached HEAD too; cancellable via shutdown).
	head_raw, has_head, head_canc := skill_verify_run_git(job.real_project_root, GIT_TIMEOUT, "rev-parse", "--verify", "-q", "HEAD")
	if head_canc do return
	head_sha := strings.trim_space(head_raw)
	if !has_head || head_sha == "" {
		store_outcome(job.checks_digest, "", false, false, "project_root has no HEAD commit to verify against", nil)
		return
	}
	if skill_verify_is_cancelled() do return

	// 2. Choose temporary clone directory strictly outside project_root and register cleanup
	//    BEFORE cloning so even a failed or cancelled clone removes tmp_dir unconditionally.
	tmp_base := strings.trim_right(strings.trim_space(os.get_env("TMPDIR", context.temp_allocator)), "/")
	if tmp_base == "" do tmp_base = "/tmp"
	if real_tmp := fs_real(tmp_base); real_tmp != "" {
		tmp_base = strings.trim_right(real_tmp, "/")
	}
	rnd: [8]u8
	crypto.rand_bytes(rnd[:])
	tmp_dir := fmt.tprintf("%s/dh-skill-verify-%d-%s", tmp_base, os.get_pid(), string(hex.encode(rnd[:], context.temp_allocator)))

	if tmp_dir == job.real_project_root || strings.has_prefix(tmp_dir, fmt.tprintf("%s/", job.real_project_root)) {
		store_outcome(job.checks_digest, head_sha, false, false, "refused temporary clone inside project_root", nil)
		return
	}

	sync.lock(&skill_verify_mu)
	if skill_verify_last_tmp_dir != "" {
		delete(skill_verify_last_tmp_dir, runtime.heap_allocator())
	}
	skill_verify_last_tmp_dir = strings.clone(tmp_dir, runtime.heap_allocator())
	sync.unlock(&skill_verify_mu)

	defer {
		if os.exists(tmp_dir) {
			_ = os.remove_all(tmp_dir)
		}
	}

	// 3. Shared clone + detached HEAD checkout via skill_verify_run_argv so skill_verify_shutdown()
	//    can cancel slow clones/checkouts immediately and let `defer os.remove_all(tmp_dir)` clean up.
	_, clone_ok, clone_canc := skill_verify_run_git(tmp_base, SKILL_VERIFY_DEFAULT_TIMEOUT, "clone", "--shared", "--no-checkout", "-q", "--", job.real_project_root, tmp_dir)
	if clone_canc || skill_verify_is_cancelled() do return
	if !clone_ok {
		store_outcome(job.checks_digest, head_sha, false, false, "failed to create temporary shared git clone", nil)
		return
	}

	_, co_ok, co_canc := skill_verify_run_git(tmp_dir, SKILL_VERIFY_DEFAULT_TIMEOUT, "checkout", "-q", "--detach", head_sha)
	if co_canc || skill_verify_is_cancelled() do return
	if !co_ok {
		store_outcome(job.checks_digest, head_sha, false, false, "failed to checkout HEAD in temporary shared clone", nil)
		return
	}

	real_clone := strings.trim_right(fs_real(tmp_dir), "/")
	if real_clone == "" do real_clone = tmp_dir

	// 4. Execute each validated check in order, checking cancel_requested between commands.
	results := make([dynamic]Skill_Verify_Check_Result, 0, len(job.validated_argvs), context.temp_allocator)
	checks_passed := true
	any_truncated := false
	summary := ""

	for argv, idx in job.validated_argvs {
		if skill_verify_is_cancelled() do return

		cmd_label := job.verify_lines[idx]
		raw_out, st, drain_trunc, cancelled := skill_verify_run_argv(real_clone, argv, job.timeout, SKILL_VERIFY_OUTPUT_CAP)
		if cancelled do return
		diag_out, diag_trunc := skill_verify_format_diag_output(raw_out, context.temp_allocator)
		res_trunc := drain_trunc || diag_trunc
		if res_trunc do any_truncated = true

		check_st: Skill_Verify_Check_Status
		switch st {
		case .Ok:
			check_st = .Passed
		case .Timed_Out:
			check_st = .Timed_Out
		case .Start_Failed:
			check_st = .Start_Failed
		case .Failed, .Too_Big:
			check_st = .Failed
		}
		append(&results, Skill_Verify_Check_Result{
			command          = cmd_label,
			status           = check_st,
			output_truncated = res_trunc,
			output           = diag_out,
		})

		if st != .Ok {
			checks_passed = false
			switch st {
			case .Timed_Out:
				summary = fmt.tprintf("verify command timed out: %s", cmd_label)
			case .Start_Failed:
				summary = fmt.tprintf("verify command failed to start: %s", cmd_label)
			case .Failed, .Too_Big, .Ok:
				summary = fmt.tprintf("verify command failed (non-zero exit): %s", cmd_label)
			}
			break
		}
	}

	if checks_passed {
		if any_truncated {
			summary = fmt.tprintf("verified in shared clone (%d check(s) passed; output truncated)", len(results))
		} else {
			summary = fmt.tprintf("verified in shared clone (%d check(s) passed)", len(results))
		}
	}

	store_outcome(job.checks_digest, head_sha, checks_passed, any_truncated, summary, results[:])
}

// ---- project_root validation ----

@(private = "file")
skill_verify_resolve_project_root :: proc(raw_root: string, require_git: bool) -> (real_root: string, err: string) {
	trimmed := strings.trim_right(strings.trim_space(raw_root), "/")
	if trimmed == "" do return "", "project_root is required"
	if !strings.has_prefix(trimmed, "/") || strings.index_byte(trimmed, 0) >= 0 {
		return "", "project_root must be an absolute path"
	}
	for seg in strings.split(trimmed, "/", context.temp_allocator) {
		if seg == ".." do return "", "project_root cannot contain parent traversal (..)"
	}
	if memory_is_symlink_path(trimmed) {
		return "", "refused symlink for project_root"
	}
	if !os.is_dir(trimmed) {
		return "", "project_root directory does not exist"
	}
	real_root = strings.trim_right(fs_real(trimmed), "/")
	if real_root == "" {
		return "", "cannot resolve project_root"
	}
	if settings_credential_name(real_root) {
		return "", "credential path refused for project_root"
	}
	if require_git && wt_verified(real_root) == "" {
		return "", "project_root must be a valid git repository"
	}
	return real_root, ""
}

// ---- command handler ----

skill_verify_apply :: proc(c: Skill_Verify, caller: Caller) -> (Result, bool) {
	// Defense-in-depth: strict local user only (.User_Here).
	if !memory_is_local_user(caller) {
		return fail("only the local user can verify skills"), false
	}

	name := strings.trim_space(c.name)
	if !skill_name_ok(name) {
		return fail("invalid skill name (must match [a-z0-9][a-z0-9_-]{0,63})"), false
	}

	// Safely load <notes_root>/skills/<name>/SKILL.md without creating directories or following symlinks.
	skills_dir := skills_store_dir(context.temp_allocator)
	if skills_dir == "" do return fail("notes root is not configured"), false
	if memory_is_symlink_path(skills_dir) do return fail("refused symlink for skills directory"), false
	if !os.is_dir(skills_dir) do return fail("skill not found"), false
	real_skills := strings.trim_right(fs_real(skills_dir), "/")
	if real_skills == "" do return fail("cannot resolve skills directory"), false

	sub_dir := fmt.tprintf("%s/%s", real_skills, name)
	if memory_is_symlink_path(sub_dir) do return fail("refused symlink in skills directory"), false
	skill_path := fmt.tprintf("%s/SKILL.md", sub_dir)
	if memory_is_symlink_path(skill_path) do return fail("refused symlink for SKILL.md"), false

	// Keep the reservation check and capture of the verification job on
	// the same side of Undo's install, for preview and execution alike.
	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)
	if _, ready := ledger_authority(); !ready do return fail(LEDGER_RECOVERY_ERROR), false
	if ledger_reserved(fmt.tprintf("skill:%s", name), skill_path) do return fail("skill Undo is pending"), false
	raw, exists, rerr := memory_read_text_nofollow(skill_path, context.temp_allocator)
	if rerr != "" do return fail(rerr), false
	if !exists do return fail("skill not found"), false

	// Optional project_root validation (required when run_checks == true; pure Odin check, zero subprocesses).
	real_project_root := ""
	if strings.trim_space(c.project_root) != "" {
		perr: string
		real_project_root, perr = skill_verify_resolve_project_root(c.project_root, require_git = c.run_checks)
		if perr != "" do return fail(perr), false
	} else if c.run_checks {
		return fail("project_root is required when run_checks is true"), false
	}

	// Preview digest binds the exact SKILL.md bytes just read + canonical project_root.
	checks_digest := skill_verify_checks_digest(raw, real_project_root, context.temp_allocator)

	// 1. Static lint + command extraction (ZERO shell execution).
	lint_issues, lint_ok := skill_lint_markdown(raw, context.temp_allocator)
	_, body, fm_ok, _ := skill_parse_frontmatter(raw, context.temp_allocator)
	parsed := fm_ok ? skill_verify_parse_body(body, context.temp_allocator) : Skill_Parsed_Commands{}

	commands_found := make([dynamic]string, 0, len(parsed.step_cmd_tokens), context.temp_allocator)
	commands_missing := make([dynamic]string, 0, len(parsed.step_cmd_tokens), context.temp_allocator)
	for tok in parsed.step_cmd_tokens {
		if strings.has_prefix(tok, "./") {
			// Skip relative `./...` existence checks when project_root is not provided.
			if real_project_root == "" do continue
			if _, ok := skill_verify_rel_file_exists(real_project_root, tok); ok {
				append(&commands_found, tok)
			} else {
				append(&commands_missing, tok)
			}
		} else {
			if skill_verify_path_executable_exists(tok) {
				append(&commands_found, tok)
			} else {
				append(&commands_missing, tok)
			}
		}
	}

	// Validate every explicit `verify:` line upfront against the strict plain-operand allowlist.
	validated_argvs := make([dynamic][]string, 0, len(parsed.verify_lines), context.temp_allocator)
	verify_errors := make([dynamic]string, 0, len(parsed.verify_lines), context.temp_allocator)
	for vline in parsed.verify_lines {
		argv, verr := skill_verify_validate_cmd(vline, context.temp_allocator)
		if verr != "" {
			append(&verify_errors, verr)
		} else {
			append(&validated_argvs, argv)
		}
	}

	// 2. Active verification (`run_checks = true`): require matching confirm_digest and spawn worker.
	status := "idle"
	verified := false
	summary := ""
	has_last_check := false
	last_check: Skill_Verify_Record

	if c.run_checks {
		if !fm_ok {
			return fail("cannot run checks on skill with invalid frontmatter"), false
		}
		// Fail closed on ANY disallowed or malformed verify command before spawning worker.
		if len(verify_errors) > 0 {
			return fail(fmt.tprintf("unsafe verify command refused: %s", verify_errors[0])), false
		}
		// Preview-confirmed execution: confirm_digest must be present and match freshly read bytes.
		confirm := strings.to_lower(strings.trim_space(c.confirm_digest), context.temp_allocator)
		if confirm == "" || confirm != checks_digest {
			return fail("skill changed since preview; preview again before running checks"), false
		}
		if len(validated_argvs) == 0 {
			status = "idle"
			summary = "no explicit verify: commands found in skill"
		} else {
			heap := runtime.heap_allocator()
			// Claim single-active-run slot before spawning worker.
			sync.lock(&skill_verify_mu)
			if skill_verify_active {
				running_name := strings.clone(skill_verify_active_skill, context.temp_allocator)
				sync.unlock(&skill_verify_mu)
				return fail(fmt.tprintf("skill verification is already running (%s)", running_name)), false
			}
			skill_verify_active = true
			skill_verify_cancel_requested = false
			skill_verify_active_pgid = 0
			skill_verify_active_skill = strings.clone(name, heap)
			skill_verify_active_digest = strings.clone(checks_digest, heap)
			sync.unlock(&skill_verify_mu)

			// Copy job inputs onto heap so worker thread owns everything independently.
			job := new(Skill_Verify_Job, heap)
			job.name = strings.clone(name, heap)
			job.real_project_root = strings.clone(real_project_root, heap)
			job.checks_digest = strings.clone(checks_digest, heap)
			job.timeout = skill_verify_timeout

			job.verify_lines = make([]string, len(parsed.verify_lines), heap)
			for vl, i in parsed.verify_lines {
				job.verify_lines[i] = strings.clone(vl, heap)
			}
			job.validated_argvs = make([][]string, len(validated_argvs), heap)
			for av, i in validated_argvs {
				copied := make([]string, len(av), heap)
				for a, j in av {
					copied[j] = strings.clone(a, heap)
				}
				job.validated_argvs[i] = copied
			}

			th := thread.create_and_start_with_poly_data(job, skill_verify_worker, self_cleanup = true)
			if th == nil {
				skill_verify_job_free(job)
				sync.lock(&skill_verify_mu)
				skill_verify_active = false
				skill_verify_cancel_requested = false
				skill_verify_active_pgid = 0
				delete(skill_verify_active_skill, heap)
				skill_verify_active_skill = ""
				delete(skill_verify_active_digest, heap)
				skill_verify_active_digest = ""
				sync.cond_broadcast(&skill_verify_cond)
				sync.unlock(&skill_verify_mu)
				return fail("failed to start skill verification worker thread"), false
			}

			status = "running"
			summary = fmt.tprintf("verification started in shared clone (%d check(s))", len(validated_argvs))
		}
	} else {
		// Static preview (`run_checks = false`): zero subprocesses; report live/cached status ONLY
		// when the active digest or in-memory cache matches `checks_digest` AND repo HEAD has not
		// moved since the cached run.
		head_stale := false
		cur_head := real_project_root != "" ? skill_verify_peek_head_sha(real_project_root, context.temp_allocator) : ""

		sync.lock(&skill_verify_mu)
		is_this_running := skill_verify_active && skill_verify_active_digest == checks_digest
		if !is_this_running {
			if rec, found := skill_verify_cache_get_locked(checks_digest, context.temp_allocator); found {
				if cur_head != "" && rec.head != "" && cur_head != rec.head {
					head_stale = true
				} else {
					has_last_check = true
					last_check = rec
				}
			}
		}
		sync.unlock(&skill_verify_mu)

		if is_this_running {
			status = "running"
		} else if has_last_check {
			status = skill_verify_outcome_str(last_check.status)
		} else {
			status = "idle"
		}

		verified = lint_ok && len(commands_missing) == 0 && len(verify_errors) == 0 && !head_stale && (!has_last_check || last_check.status == .Passed)

		switch {
		case !lint_ok:
			summary = fmt.tprintf("skill lint failed (%d issue(s))", len(lint_issues))
		case len(verify_errors) > 0:
			summary = fmt.tprintf("invalid verify command: %s", verify_errors[0])
		case len(commands_missing) > 0:
			summary = fmt.tprintf("missing referenced command(s): %s", strings.join(commands_missing[:], ", ", context.temp_allocator))
		case head_stale:
			summary = "repository HEAD changed since last verification; run checks again"
		case has_last_check && last_check.summary != "":
			summary = last_check.summary
		case:
			summary = fmt.tprintf("static verification passed (%d command(s) found)", len(commands_found))
		}
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"ok":true,"name":`)
	json_quote(&b, name)
	strings.write_string(&b, `,"status":`)
	json_quote(&b, status)
	fmt.sbprintf(&b, `,"lint_ok":%v,"commands_found":[`, lint_ok)
	for cmd, i in commands_found {
		if i > 0 do strings.write_byte(&b, ',')
		json_quote(&b, cmd)
	}
	strings.write_string(&b, `],"commands_missing":[`)
	for cmd, i in commands_missing {
		if i > 0 do strings.write_byte(&b, ',')
		json_quote(&b, cmd)
	}
	strings.write_string(&b, `],"checks":[`)
	for av, i in validated_argvs {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_byte(&b, '[')
		for a, j in av {
			if j > 0 do strings.write_byte(&b, ',')
			json_quote(&b, a)
		}
		strings.write_byte(&b, ']')
	}
	strings.write_string(&b, `],"checks_digest":`)
	json_quote(&b, checks_digest)
	fmt.sbprintf(&b, `,"verified":%v,"summary":`, verified)
	json_quote(&b, memory_redact(summary, context.temp_allocator))
	strings.write_string(&b, `,"lint_issues":[`)
	for iss, i in lint_issues {
		if i > 0 do strings.write_byte(&b, ',')
		json_quote(&b, iss)
	}
	strings.write_byte(&b, ']')
	if has_last_check {
		strings.write_string(&b, `,"last_check":{"status":`)
		json_quote(&b, skill_verify_outcome_str(last_check.status))
		strings.write_string(&b, `,"head":`)
		json_quote(&b, last_check.head)
		strings.write_string(&b, `,"results":[`)
		for r, i in last_check.results {
			if i > 0 do strings.write_byte(&b, ',')
			strings.write_string(&b, `{"command":`)
			json_quote(&b, memory_redact(r.command, context.temp_allocator))
			strings.write_string(&b, `,"status":`)
			json_quote(&b, skill_verify_check_status_str(r.status))
			fmt.sbprintf(&b, `,"output_truncated":%v`, r.output_truncated)
			if r.output != "" {
				strings.write_string(&b, `,"output":`)
				json_quote(&b, r.output)
			}
			strings.write_byte(&b, '}')
		}
		fmt.sbprintf(&b, `],"output_truncated":%v,"checked_at":%d,"summary":`, last_check.output_truncated, last_check.checked_at)
		json_quote(&b, memory_redact(last_check.summary, context.temp_allocator))
		strings.write_byte(&b, '}')
	}
	strings.write_byte(&b, '}')

	return {ok = true, data = strings.to_string(b)}, false
}
