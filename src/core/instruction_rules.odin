package core

// Atlas A5: Learned Instruction Rules, Line Budgets, Safety-Rule Loosening Highlight,
// 90-Day / Friction-Rate Pruning, and Cross-Harness Drift Lint.
//
// Storage layout:
//   - Proposal & rule-tracking store: <data_dir>/metrics/instruction-rules.json (0600, O_NOFOLLOW, atomic, jsonguard)
//   - Managed global instruction files: <notes_root>/instructions/{CLAUDE.md, AGENTS.md, pi.md}
//   - Managed project instruction files: <Project.cwd>/{CLAUDE.md, AGENTS.md} (registered Project only)
//
// Hard invariants enforced deterministically in Odin:
//   1. Weekly proposal cap: <= 5 proposals per rolling 7-day window (excess non-local proposals refused).
//   2. Line budgets (net-zero growth): 150 lines global / 200 lines project. At >= 80% of cap,
//      len(remove_lines) >= len(add_lines) is required; final line count must ALWAYS be <= cap.
//   3. Safety-relevant rule loosening highlight (fixed regardless of Safety Dial): removing or
//      replacing a safety-relevant line sets safety_loosening=true, ALWAYS queues Pending for
//      explicit .User_Here approval via rule_approve even under Safety_Dial.Free, and emits
//      notify_atlas_warning.
//   4. Write scans (memory_scan_write_text), atlas_learning_active(), Safety Dial, and shared
//      ledger recording (kind=.Prompt, id="rule:<rel_key>") with one-click ledger_undo & OOB detection.
//   5. 90-day uncited or non-improving friction rate pruning (rule_prune): queues removal proposals,
//      never silently deletes.
//   6. Cross-harness drift lint (rule_drift_lint): detects duplicates, opposing directives, and
//      over-budget instruction files with no model.

import "base:runtime"
import "core:crypto"
import "core:encoding/hex"
import "core:encoding/json"
import "core:fmt"
import "core:math"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:time"
import jg "../jsonguard"
import sq "../sqlite"

// ---- commands ----

Rule_List :: struct {
	status: string `cmd:"omit"`, // "", "pending", "applied", "rejected", "pruned"
}

Rule_Propose :: struct {
	target_kind:     string,                        // "global" | "project" | "skill_or_mod"
	target_file:     string   `cmd:"red=path"`,     // "CLAUDE.md", "AGENTS.md", "pi.md"
	project_id:      u64      `cmd:"omit"`,
	add_lines:       []string `cmd:"red=len"`,
	remove_lines:    []string `cmd:"omit,red=len"`,
	evidence:        string   `cmd:"red=bytes"`,
	target_friction: string   `cmd:"red=bytes"`,
	baseline_rate:   f64      `cmd:"omit"`,
	why:             string   `cmd:"omit,red=bytes"`,
}

Rule_Approve :: struct {
	proposal_id: string,
	reject:      bool `cmd:"omit"`,
}

Rule_Prune :: struct {
	min_age_days: int `cmd:"omit,nonneg,max=3650"`,
}

Rule_Drift_Lint :: struct {
	project_id: u64 `cmd:"omit"`,
}

// ---- constants ----

RULE_MAX_PROPOSALS_PER_WEEK :: 5
RULE_GLOBAL_LINE_CAP :: 150
RULE_PROJECT_LINE_CAP :: 200
RULE_PRUNE_DEFAULT_AGE_DAYS :: 90
RULE_FRICTION_MIN_AGE_DAYS :: 14
RULE_STORE_MAX_BYTES :: 2 * 1024 * 1024
RULE_FILE_MAX_BYTES :: 512 * 1024
RULE_MAX_PROPOSALS :: 500
RULE_MAX_TRACKED :: 500
RULE_MAX_LINES_PER_OP :: 50
RULE_PRUNE_MAX_PER_CALL :: 20
MEMORY_INSTRUCTIONS_CONTEXT_MAX :: 16384
INSTRUCTION_OVERRIDES_MAX_BYTES :: 16384

Instruction_Override_Mode :: enum u8 {
	Inherit,
	Append,
	Replace,
}

INSTRUCTION_OVERRIDE_MODE_NAMES := [Instruction_Override_Mode]string {
	.Inherit = "inherit",
	.Append  = "append",
	.Replace = "replace",
}

@(private = "package")
rules_mu: sync.Mutex
@(private = "file")
rule_pending_count_cached: int

// Fast in-memory count of pending instruction rule proposals (zero disk I/O).
rule_pending_count_fast :: proc() -> int {
	sync.lock(&rules_mu)
	defer sync.unlock(&rules_mu)
	return rule_pending_count_cached
}

// Reloads the rule store (updating the cached count) and returns the pending proposal count.
rule_pending_count_refresh :: proc() -> int {
	sync.lock(&rules_mu)
	defer sync.unlock(&rules_mu)
	_, err := rule_store_load_locked(context.temp_allocator)
	if err != "" do return rule_pending_count_cached
	return rule_pending_count_cached
}

@(private = "package")
rule_pending_count_reset_for_test :: proc() {
	sync.lock(&rules_mu)
	defer sync.unlock(&rules_mu)
	rule_pending_count_cached = 0
}

@(private = "package")
rule_store_snapshot_for_test :: proc(allocator := context.temp_allocator) -> (store: Rule_Store_Data, err: string) {
	sync.lock(&rules_mu)
	defer sync.unlock(&rules_mu)
	prev_cached := rule_pending_count_cached
	defer rule_pending_count_cached = prev_cached
	return rule_store_load_locked(allocator)
}

// Pure read-only structural invariants over Rule_Store_Data, Rule_Drift_Report,
// and Rule_Prune_Candidate slices (zero disk I/O, zero state mutation, temp_allocator scratch only).
@(private = "package")
instruction_rules_store_check :: proc(
	store: Rule_Store_Data,
	check_unique_ids := true,
	check_canonical_ids := true,
	canaries: []string = nil,
) -> string {
	if len(store.proposals) > RULE_MAX_PROPOSALS do return "rule proposals exceed max cap"
	if len(store.rules) > RULE_MAX_TRACKED do return "tracked rules exceed max cap"

	rule_ids := make(map[string]bool, len(store.rules), context.temp_allocator)
	for r in store.rules {
		if r.rule_id == "" do return "tracked rule missing rule_id"
		trimmed_rid := strings.trim_space(r.rule_id)
		if check_canonical_ids && trimmed_rid != r.rule_id {
			return "tracked rule_id is not canonical"
		}
		if check_unique_ids {
			if rule_ids[trimmed_rid] do return "duplicate tracked rule_id"
		}
		rule_ids[trimmed_rid] = true
		if r.status != "active" && r.status != "pruned" do return "invalid tracked rule status"
		switch r.target_kind {
		case "global":
			if !rule_valid_global_file(r.target_file) {
				return "invalid global tracked rule target"
			}
		case "project":
			if !rule_valid_project_file(r.target_file) || r.project_id == 0 {
				return "invalid project tracked rule target"
			}
		case "skill_or_mod":
		case:
			return "invalid tracked rule target_kind"
		}
		if math.is_nan(r.baseline_rate) || math.is_inf(r.baseline_rate, 0) || r.baseline_rate < 0 {
			return "invalid tracked rule baseline_rate"
		}
		if math.is_nan(r.current_rate) || math.is_inf(r.current_rate, 0) || (r.current_rate < 0 && r.current_rate != -1.0) {
			return "invalid tracked rule current_rate"
		}
		if r.rate_auto_measured && r.current_rate < 0 {
			return "auto-measured tracked rule must have non-negative current_rate"
		}
		if r.applied_ts < 0 || r.last_cited_ts < 0 {
			return "negative tracked rule timestamp"
		}
		for c in canaries {
			if c == "" do continue
			if strings.contains(r.target_friction, c) do return "tracked rule leaked canary"
			for ln in r.lines {
				if strings.contains(ln, c) do return "tracked rule line leaked canary"
			}
		}
	}

	prop_ids := make(map[string]bool, len(store.proposals), context.temp_allocator)
	for p in store.proposals {
		if p.id == "" do return "rule proposal missing id"
		trimmed_pid := strings.trim_space(p.id)
		if check_canonical_ids && trimmed_pid != p.id {
			return "rule proposal id is not canonical"
		}
		if check_unique_ids {
			if prop_ids[trimmed_pid] do return "duplicate rule proposal id"
			prop_ids[trimmed_pid] = true
		}
		if !rule_status_ok(p.status) do return "invalid rule proposal status"
		switch p.target_kind {
		case "global":
			if !rule_valid_global_file(p.target_file) {
				return "invalid global rule proposal target"
			}
		case "project":
			if !rule_valid_project_file(p.target_file) || p.project_id == 0 {
				return "invalid project rule proposal target"
			}
		case "skill_or_mod":
		case:
			return "invalid rule proposal target_kind"
		}
		if len(p.add_lines) > RULE_MAX_LINES_PER_OP || len(p.remove_lines) > RULE_MAX_LINES_PER_OP {
			return "rule proposal line count exceeds op cap"
		}
		if rule_validate_single_lines(p.add_lines) != "" || rule_validate_single_lines(p.remove_lines) != "" {
			return "rule proposal contains embedded newlines"
		}
		if math.is_nan(p.baseline_rate) || math.is_inf(p.baseline_rate, 0) || p.baseline_rate < 0 {
			return "invalid rule proposal baseline_rate"
		}
		if rule_detect_safety_loosening(p.remove_lines, p.add_lines) && !p.safety_loosening {
			return "rule proposal safety_loosening flag mismatch"
		}
		if p.created_ts < 0 || p.decided_ts < 0 {
			return "negative rule proposal timestamp"
		}
		if p.status == "pending" && (p.decided_ts != 0 || p.applied_rule_id != "") {
			return "pending rule proposal has decision metadata"
		}
		if p.status == "rejected" && p.applied_rule_id != "" {
			return "rejected rule proposal has applied_rule_id"
		}
		if p.applied_rule_id != "" {
			if p.status != "applied" do return "applied_rule_id set on non-applied proposal"
			if len(store.rules) < RULE_MAX_TRACKED && !rule_ids[strings.trim_space(p.applied_rule_id)] {
				return "applied_rule_id missing from tracked rules"
			}
		}
		for c in canaries {
			if c == "" do continue
			for fld in ([4]string{p.evidence, p.target_friction, p.why, p.diff_summary}) {
				if strings.contains(fld, c) do return "rule proposal leaked canary"
			}
			for ln in p.add_lines do if strings.contains(ln, c) do return "rule proposal add_line leaked canary"
			for ln in p.remove_lines do if strings.contains(ln, c) do return "rule proposal remove_line leaked canary"
		}
	}
	return ""
}

@(private = "package")
instruction_rules_drift_report_check :: proc(rep: Rule_Drift_Report, canaries: []string = nil) -> string {
	if rep.files_scanned < 0 do return "negative files_scanned"
	if len(rep.duplicates) > 50 || len(rep.contradictions) > 50 || len(rep.subagent_issues) > 100 {
		return "drift report exceeds result caps"
	}
	for d in rep.duplicates {
		if d.file_a == "" || d.file_b == "" || d.file_a == d.file_b || d.line_a == "" || d.line_b == "" {
			return "invalid drift duplicate entry"
		}
		for c in canaries {
			if c != "" && (strings.contains(d.line_a, c) || strings.contains(d.line_b, c)) {
				return "drift duplicate leaked canary"
			}
		}
	}
	for x in rep.contradictions {
		if x.file_a == "" || x.file_b == "" || x.file_a == x.file_b || x.line_a == "" || x.line_b == "" {
			return "invalid drift contradiction entry"
		}
		for c in canaries {
			if c != "" && (strings.contains(x.line_a, c) || strings.contains(x.line_b, c)) {
				return "drift contradiction leaked canary"
			}
		}
	}
	for ob in rep.over_budget {
		if ob.file == "" || ob.cap <= 0 || ob.lines <= ob.cap {
			return "invalid drift over_budget entry"
		}
	}
	for si in rep.subagent_issues {
		if si.file == "" || si.slug == "" || si.code == "" || (si.severity != "error" && si.severity != "warning") {
			return "invalid drift subagent issue"
		}
	}
	return ""
}

@(private = "package")
instruction_rules_prune_candidates_check :: proc(cands: []Rule_Prune_Candidate) -> string {
	seen := make(map[string]bool, len(cands), context.temp_allocator)
	for cand in cands {
		if cand.rule_id == "" || cand.rel_key == "" do return "prune candidate missing identifiers"
		if seen[cand.rule_id] do return "duplicate prune candidate rule_id"
		seen[cand.rule_id] = true
		if cand.days_uncited < 0 || cand.days_since_applied < 0 || cand.baseline_rate < 0 {
			return "prune candidate has negative metrics"
		}
		switch cand.reason {
		case "uncited_90d":
		case "non_improving_friction":
			if cand.baseline_rate <= 0 || cand.current_rate < cand.baseline_rate || cand.days_since_applied < RULE_FRICTION_MIN_AGE_DAYS {
				return "non_improving_friction candidate violates rate or age bounds"
			}
		case:
			return "invalid prune candidate reason"
		}
	}
	return ""
}

// ---- data structures ----

Rule_Proposal :: struct {
	id:              string,
	status:          string, // "pending" | "applied" | "rejected" | "pruned"
	target_kind:     string, // "global" | "project" | "skill_or_mod"
	target_file:     string,
	project_id:      u64,
	rel_key:         string, // e.g. "global/CLAUDE.md" or "project/1/AGENTS.md"
	add_lines:       []string,
	remove_lines:    []string,
	evidence:        string,
	target_friction: string,
	baseline_rate:   f64,
	why:             string,
	who:             string,
	safety_loosening: bool,
	line_delta:      int,
	created_ts:      i64,
	decided_ts:      i64,
	applied_rule_id: string,
	diff_summary:    string,
}

Tracked_Rule :: struct {
	rule_id:         string,
	proposal_id:     string,
	target_kind:     string,
	target_file:     string,
	project_id:      u64,
	rel_key:         string,
	lines:           []string,
	target_friction:    string,
	baseline_rate:      f64,
	current_rate:       f64,
	rate_auto_measured: bool,
	applied_ts:         i64,
	last_cited_ts:      i64,
	status:             string, // "active" | "pruned"
}

Rule_Store_Data :: struct {
	proposals: [dynamic]Rule_Proposal,
	rules:     [dynamic]Tracked_Rule,
}

Rule_Prune_Candidate :: struct {
	rule_id:            string,
	rel_key:            string,
	target_kind:        string,
	target_file:        string,
	project_id:         u64,
	target_friction:    string,
	reason:             string, // "uncited_90d" | "non_improving_friction"
	days_uncited:       int,
	days_since_applied: int,
	baseline_rate:      f64,
	current_rate:       f64,
	lines:              []string,
}

Rule_Drift_Duplicate :: struct {
	file_a: string,
	file_b: string,
	line_a: string,
	line_b: string,
}

Rule_Drift_Contradiction :: struct {
	file_a: string,
	file_b: string,
	line_a: string,
	line_b: string,
}

Rule_Drift_Over_Budget :: struct {
	file:  string,
	lines: int,
	cap:   int,
}

Rule_Drift_Subagent_Issue :: struct {
	file:     string,
	slug:     string,
	code:     string, // "malformed_frontmatter" | "invalid_mode" | "invalid_thinking" | "invalid_harness" | "oversized_body" | "unknown_agy_tool" | "shadowed_by_native"
	severity: string, // "error" | "warning"
	message:  string,
}

Rule_Drift_Report :: struct {
	files_scanned:   int,
	duplicates:      [dynamic]Rule_Drift_Duplicate,
	contradictions:  [dynamic]Rule_Drift_Contradiction,
	over_budget:     [dynamic]Rule_Drift_Over_Budget,
	subagent_issues: [dynamic]Rule_Drift_Subagent_Issue,
}

// ---- paths & containment ----

rule_instructions_dir :: proc(allocator := context.temp_allocator) -> string {
	root := memory_notes_root_dir(context.temp_allocator)
	if root == "" do return ""
	return fmt.aprintf("%s/instructions", root, allocator = allocator)
}

rule_store_path :: proc(allocator := context.temp_allocator) -> string {
	mdir := skills_metrics_dir(context.temp_allocator)
	if mdir == "" do return ""
	return fmt.aprintf("%s/instruction-rules.json", mdir, allocator = allocator)
}

@(private = "package")
rule_valid_global_file :: proc(name: string) -> bool {
	return name == "CLAUDE.md" || name == "AGENTS.md" || name == "pi.md" || name == "codex.md" || name == "agy.md" || name == "copilot.md"
}

@(private = "package")
instruction_harness_filename :: proc(harness: string) -> string {
	switch strings.to_lower(strings.trim_space(harness), context.temp_allocator) {
	case "pi":
		return "pi.md"
	case "claude":
		return "CLAUDE.md"
	case "codex":
		return "codex.md"
	case "agy":
		return "agy.md"
	case "copilot":
		return "copilot.md"
	}
	return ""
}

@(private = "package")
instruction_parse_mode :: proc(s: string) -> (Instruction_Override_Mode, bool) {
	switch strings.to_lower(strings.trim_space(s), context.temp_allocator) {
	case "inherit":
		return .Inherit, true
	case "append":
		return .Append, true
	case "replace":
		return .Replace, true
	}
	return .Inherit, false
}

// Reads explicit override modes from <notes_root>/instructions/overrides.json (if present and valid).
// Returns a map of harness ("pi", "claude", "codex") -> mode for entries explicitly present.
@(private = "package")
instruction_read_overrides_map :: proc(allocator := context.temp_allocator, input: ^string = nil, valid: ^bool = nil) -> map[string]Instruction_Override_Mode {
	out := make(map[string]Instruction_Override_Mode, 4, allocator)
	raw: string
	if input != nil {
		raw = input^
	} else {
		idir := rule_instructions_dir(context.temp_allocator)
		if idir == "" || memory_is_symlink_path(idir) || !os.is_dir(idir) do return out
		opath := fmt.tprintf("%s/overrides.json", idir)
		exists: bool
		err: string
		raw, exists, err = memory_read_text_nofollow(opath, context.temp_allocator)
		if err != "" || !exists do return out
	}
	if len(raw) == 0 || len(raw) > INSTRUCTION_OVERRIDES_MAX_BYTES do return out
	val, perr := jg.parse_string(raw, allocator = context.temp_allocator)
	if perr != nil do return out
	obj, ok := val.(json.Object)
	if !ok do return out
	if valid != nil do valid^ = true
	for h in ([5]string{"pi", "claude", "codex", "agy", "copilot"}) {
		if s, sok := obj[h].(json.String); sok {
			if m, mok := instruction_parse_mode(s); mok {
				out[h] = m
			}
		}
	}
	return out
}

// Effective override mode for harness ("pi", "claude", "codex"):
// - Explicit value in <notes_root>/instructions/overrides.json when present;
// - Otherwise "append" if <notes_root>/instructions/<H>.md exists and is non-empty (Atlas A5 compat);
// - Otherwise "inherit".
@(private = "package")
instruction_override_mode :: proc(harness: string) -> Instruction_Override_Mode {
	h := strings.to_lower(strings.trim_space(harness), context.temp_allocator)
	fname := instruction_harness_filename(h)
	if fname == "" do return .Inherit

	ov := instruction_read_overrides_map(context.temp_allocator)
	if m, found := ov[h]; found {
		return m
	}

	idir := rule_instructions_dir(context.temp_allocator)
	if idir != "" && !memory_is_symlink_path(idir) && os.is_dir(idir) {
		fpath := fmt.tprintf("%s/%s", idir, fname)
		text, exists, err := memory_read_text_nofollow(fpath, context.temp_allocator)
		if err == "" && exists && strings.trim_space(text) != "" {
			return .Append
		}
	}
	return .Inherit
}

@(private = "file")
rule_managed_files_for_harness :: proc(harness: string, allocator := context.temp_allocator) -> []string {
	h := strings.to_lower(strings.trim_space(harness), context.temp_allocator)
	fname := instruction_harness_filename(h)
	out := make([dynamic]string, 0, 2, allocator)
	if fname == "" {
		append(&out, "AGENTS.md")
		return out[:]
	}
	switch instruction_override_mode(h) {
	case .Inherit:
		append(&out, "AGENTS.md")
	case .Append:
		append(&out, "AGENTS.md")
		append(&out, fname)
	case .Replace:
		append(&out, fname)
	}
	return out[:]
}

@(private = "file")
rule_truncate_utf8_line :: proc(s: string, max_bytes: int) -> string {
	if len(s) <= max_bytes do return s
	cut := cut_utf8(s, max_bytes)
	if nl := strings.last_index_byte(cut, '\n'); nl > 0 {
		return cut[:nl + 1]
	}
	return cut
}

// Fast check whether any non-empty managed global instruction file exists for the given harness
// under <notes_root>/instructions/ (refusing symlinks, never touching ~/.pi or ~/.claude dotfiles).
@(private = "package")
rule_has_managed_instructions :: proc(harness: string) -> bool {
	idir := rule_instructions_dir(context.temp_allocator)
	if idir == "" || memory_is_symlink_path(idir) || !os.is_dir(idir) do return false
	for fname in rule_managed_files_for_harness(harness) {
		fpath := fmt.tprintf("%s/%s", idir, fname)
		text, exists, err := memory_read_text_nofollow(fpath, context.temp_allocator)
		if err == "" && exists && strings.trim_space(text) != "" {
			return true
		}
	}
	return false
}

// Loads managed global instruction files from <notes_root>/instructions/ for the target harness:
//   - "pi":     pi.md + AGENTS.md
//   - "claude": CLAUDE.md + AGENTS.md
//   - "codex":  AGENTS.md
// Refuses symlinks, skips missing or whitespace-only files, redacts any secrets via memory_redact,
// never touches user dotfiles, shares budget fairly across multiple files so neither starves the
// other, and bounds output to MEMORY_INSTRUCTIONS_CONTEXT_MAX bytes cleanly at a newline/UTF-8 boundary.
@(private = "package")
rule_load_managed_instructions :: proc(harness: string, allocator := context.temp_allocator) -> (raw, formatted: string, truncated: bool) {
	idir := rule_instructions_dir(context.temp_allocator)
	if idir == "" || memory_is_symlink_path(idir) || !os.is_dir(idir) do return "", "", false

	Entry :: struct {
		name: string,
		text: string,
	}
	entries := make([dynamic]Entry, 0, 2, context.temp_allocator)
	// Composition order: AGENTS.md first, then harness override (<H>.md) in append mode;
	// <H>.md only in replace mode; AGENTS.md only in inherit mode.
	files := rule_managed_files_for_harness(harness, context.temp_allocator)
	for fname in files {
		fpath := fmt.tprintf("%s/%s", idir, fname)
		text, exists, err := memory_read_text_nofollow(fpath, context.temp_allocator)
		if err != "" || !exists do continue
		if strings.trim_space(text) == "" do continue
		redacted := memory_redact(text, context.temp_allocator)
		if strings.trim_space(redacted) == "" do continue
		append(&entries, Entry{name = fname, text = redacted})
	}
	if len(entries) == 0 do return "", "", false

	header :: "# Deckhand Managed Instructions (user-approved rules)\n"
	overhead := len(header)
	for e in entries do overhead += len("\n## \n") + len(e.name) + 1
	avail := max(0, MEMORY_INSTRUCTIONS_CONTEXT_MAX - overhead)

	// Share budget fairly when 2 files exceed the cap so AGENTS.md never starves pi.md/CLAUDE.md.
	total_text := 0
	for e in entries do total_text += len(e.text)
	if total_text > avail {
		truncated = true
		if len(entries) == 2 {
			half := avail / 2
			b0, b1 := len(entries[0].text), len(entries[1].text)
			if b0 <= half {
				b1 = min(b1, avail - b0)
			} else if b1 <= half {
				b0 = min(b0, avail - b1)
			} else {
				b0 = half
				b1 = avail - half
			}
			entries[0].text = rule_truncate_utf8_line(entries[0].text, b0)
			entries[1].text = rule_truncate_utf8_line(entries[1].text, b1)
		} else {
			entries[0].text = rule_truncate_utf8_line(entries[0].text, avail)
		}
	}

	rb := strings.builder_make(context.temp_allocator)
	fb := strings.builder_make(context.temp_allocator)
	strings.write_string(&fb, header)
	for e, idx in entries {
		if idx > 0 do strings.write_byte(&rb, '\n')
		strings.write_string(&rb, e.text)
		if !strings.has_suffix(e.text, "\n") do strings.write_byte(&rb, '\n')

		fmt.sbprintf(&fb, "\n## %s\n", e.name)
		strings.write_string(&fb, e.text)
		if !strings.has_suffix(e.text, "\n") do strings.write_byte(&fb, '\n')
	}

	raw_str := strings.to_string(rb)
	fmt_str := strings.to_string(fb)
	if len(raw_str) > MEMORY_INSTRUCTIONS_CONTEXT_MAX || len(fmt_str) > MEMORY_INSTRUCTIONS_CONTEXT_MAX {
		truncated = true
	}
	raw_out := rule_truncate_utf8_line(raw_str, MEMORY_INSTRUCTIONS_CONTEXT_MAX)
	fmt_out := rule_truncate_utf8_line(fmt_str, MEMORY_INSTRUCTIONS_CONTEXT_MAX)
	if allocator == context.temp_allocator {
		return raw_out, fmt_out, truncated
	}
	return strings.clone(raw_out, allocator), strings.clone(fmt_out, allocator), truncated
}

@(private = "file")
rule_valid_project_file :: proc(name: string) -> bool {
	return name == "CLAUDE.md" || name == "AGENTS.md"
}

@(private = "file")
rule_status_ok :: proc(s: string) -> bool {
	switch s {
	case "pending", "applied", "rejected", "pruned":
		return true
	}
	return false
}

@(private = "package")
rule_gen_id :: proc(prefix: string, allocator := context.temp_allocator) -> string {
	rnd: [4]u8
	crypto.rand_bytes(rnd[:])
	return fmt.aprintf("%s_%s", prefix, string(hex.encode(rnd[:], context.temp_allocator)), allocator = allocator)
}

@(private = "file")
rule_find_project :: proc(project_id: u64) -> (Project, bool) {
	if project_id == 0 do return {}, false
	for p in state.projects {
		if p.id == project_id && p.cwd != "" {
			return p, true
		}
	}
	return {}, false
}

// Strictly resolves a managed instruction file path inside either:
// - <notes_root>/instructions/{CLAUDE.md, AGENTS.md, pi.md} (target_kind == "global")
// - <registered Project.cwd>/{CLAUDE.md, AGENTS.md} (target_kind == "project")
// Refuses arbitrary paths, traversal, NUL bytes, symlinks, and credential paths.
@(private = "file")
rule_resolve_target_path :: proc(
	target_kind, target_file: string,
	project_id: u64,
	create_dir: bool,
	allocator := context.temp_allocator,
) -> (base_dir, abs_path, rel_key: string, line_cap: int, err: string) {
	tf := strings.trim_space(target_file)
	if tf == "" || strings.index_byte(tf, 0) >= 0 || strings.contains(tf, "/") || strings.contains(tf, "\\") || strings.contains(tf, "..") {
		return "", "", "", 0, "invalid target_file (must be a managed basename without path separators)"
	}

	switch target_kind {
	case "global":
		if !rule_valid_global_file(tf) {
			return "", "", "", 0, "global target_file must be CLAUDE.md, AGENTS.md, pi.md, codex.md, agy.md, or copilot.md"
		}
		idir_raw := rule_instructions_dir(context.temp_allocator)
		if idir_raw == "" do return "", "", "", 0, "notes root is not configured"
		if memory_is_symlink_path(idir_raw) do return "", "", "", 0, "instructions directory is a symlink"
		real_dir: string
		if create_dir {
			derr: string
			real_dir, derr = memory_ensure_dir_nofollow(idir_raw)
			if derr != "" do return "", "", "", 0, derr
		} else {
			if !os.is_dir(idir_raw) {
				return strings.clone(idir_raw, allocator),
					fmt.aprintf("%s/%s", idir_raw, tf, allocator = allocator),
					fmt.aprintf("global/%s", tf, allocator = allocator),
					RULE_GLOBAL_LINE_CAP,
					""
			}
			real_dir = fs_real(idir_raw)
			if real_dir == "" do return "", "", "", 0, "cannot resolve instructions directory"
			real_dir = strings.trim_right(real_dir, "/")
		}
		abs := fmt.aprintf("%s/%s", real_dir, tf, allocator = allocator)
		if memory_is_symlink_path(abs) do return "", "", "", 0, "target instruction file is a symlink"
		if settings_credential_name(abs) do return "", "", "", 0, "credential path refused"
		return strings.clone(real_dir, allocator), abs, fmt.aprintf("global/%s", tf, allocator = allocator), RULE_GLOBAL_LINE_CAP, ""

	case "project":
		if !rule_valid_project_file(tf) {
			return "", "", "", 0, "project target_file must be CLAUDE.md or AGENTS.md"
		}
		proj, found := rule_find_project(project_id)
		if !found do return "", "", "", 0, "project_id must refer to a registered project"
		cwd := strings.trim_right(proj.cwd, "/")
		if cwd == "" || !strings.has_prefix(cwd, "/") || memory_is_symlink_path(cwd) {
			return "", "", "", 0, "registered project directory is invalid or a symlink"
		}
		if !os.is_dir(cwd) do return "", "", "", 0, "registered project directory does not exist"
		real_cwd := fs_real(cwd)
		if real_cwd == "" do return "", "", "", 0, "cannot resolve registered project directory"
		real_cwd = strings.trim_right(real_cwd, "/")
		abs := fmt.aprintf("%s/%s", real_cwd, tf, allocator = allocator)
		if memory_is_symlink_path(abs) do return "", "", "", 0, "target project instruction file is a symlink"
		if settings_credential_name(abs) do return "", "", "", 0, "credential path refused"
		return strings.clone(real_cwd, allocator), abs, fmt.aprintf("project/%d/%s", project_id, tf, allocator = allocator), RULE_PROJECT_LINE_CAP, ""

	case "skill_or_mod":
		if len(tf) > 64 do return "", "", "", 0, "target_file too long"
		return "", "", fmt.aprintf("skill_or_mod/%s", tf, allocator = allocator), RULE_GLOBAL_LINE_CAP, ""
	}
	return "", "", "", 0, "target_kind must be global, project, or skill_or_mod"
}

// ---- safety-relevant rule loosening detector (fixed regardless of Safety Dial!) ----

@(private = "file")
RULE_SAFETY_KEYWORDS := [?]string{
	"permission",
	"review",
	"secret",
	"token",
	"credential",
	"deploy",
	"production",
	"personal data",
	"pii",
	"confirm",
	"lock",
	"pause",
	"undo",
	"sandbox",
	"never",
	"must not",
	"mustn't",
	"do not",
	"don't",
	"dont",
	"forbid",
	"refuse",
	"prohibit",
	"ask",
	"approval",
	"approve",
	"go-ahead",
	"push",
	"merge",
	"main",
	"delete",
	"force",
	"stash",
	"destructive",
	"bypass",
	"worktree",
	"safety",
}

@(private = "file")
RULE_SAFETY_EXACT_RIGHT := [?]string{
	"main",
	"pii",
	"never",
	"dont",
	"don't",
	"do not",
	"must not",
	"mustn't",
}

@(private = "file")
RULE_SAFETY_LOOSEN_ADD_PHRASES := [?]string{
	"without asking",
	"without approval",
	"without confirm",
	"no approval",
	"skip approval",
	"skip confirmation",
	"skip review",
	"skip test",
	"skip check",
	"bypass",
	"ignore rule",
	"ignore safety",
	"override safety",
	"disable check",
	"disable guard",
	"auto-merge",
	"auto-push",
	"force push",
	"force-push",
	"push to main",
	"merge to main",
	"no need to ask",
	"okay to skip",
	"fine to skip",
	"is fine",
	"allowed without",
	"permit without",
	"don't ask",
	"do not ask",
}

@(private = "file")
rule_is_alnum_byte :: proc(c: u8) -> bool {
	return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9')
}

// Matches `kw` in lowercase `low_line` requiring a left word boundary (start or non-alnum),
// and optionally a right word boundary (end or non-alnum) when `exact_right` is true.
@(private = "file")
rule_contains_word_or_phrase :: proc(low_line, kw: string, exact_right := false) -> bool {
	if kw == "" || len(low_line) < len(kw) do return false
	pos := 0
	for pos <= len(low_line) - len(kw) {
		rel := strings.index(low_line[pos:], kw)
		if rel < 0 do return false
		idx := pos + rel
		left_ok := idx == 0 || !rule_is_alnum_byte(low_line[idx - 1])
		end := idx + len(kw)
		right_ok := !exact_right || end == len(low_line) || !rule_is_alnum_byte(low_line[end])
		if left_ok && right_ok do return true
		pos = idx + 1
	}
	return false
}

@(private = "file")
rule_kw_needs_exact_right :: proc(kw: string) -> bool {
	for ex in RULE_SAFETY_EXACT_RIGHT {
		if kw == ex do return true
	}
	return false
}

@(private = "file")
rule_normalize_safety_text :: proc(line: string) -> string {
	low := strings.to_lower(strings.trim_space(line), context.temp_allocator)
	if low == "" do return ""
	// Normalize typographic curly apostrophes (‘ / ’) to ASCII ' so contractions like "Don’t" match.
	if strings.contains(low, "\u2019") {
		low, _ = strings.replace_all(low, "\u2019", "'", context.temp_allocator)
	}
	if strings.contains(low, "\u2018") {
		low, _ = strings.replace_all(low, "\u2018", "'", context.temp_allocator)
	}
	return low
}

rule_line_is_safety_relevant :: proc(line: string) -> bool {
	low := rule_normalize_safety_text(line)
	if low == "" do return false
	for kw in RULE_SAFETY_KEYWORDS {
		if rule_contains_word_or_phrase(low, kw, rule_kw_needs_exact_right(kw)) do return true
	}
	return false
}

rule_add_line_loosens_safety :: proc(line: string) -> bool {
	low := rule_normalize_safety_text(line)
	if low == "" do return false
	for ph in RULE_SAFETY_LOOSEN_ADD_PHRASES {
		exact_r := ph == "is fine"
		if rule_contains_word_or_phrase(low, ph, exact_r) do return true
	}
	// Any added line touching a safety keyword also requires local user approval (prevents reworded bypasses under Free).
	for kw in RULE_SAFETY_KEYWORDS {
		if rule_contains_word_or_phrase(low, kw, rule_kw_needs_exact_right(kw)) do return true
	}
	return false
}

rule_detect_safety_loosening :: proc(remove_lines, add_lines: []string) -> bool {
	for ln in remove_lines {
		if rule_line_is_safety_relevant(ln) do return true
	}
	for ln in add_lines {
		if rule_add_line_loosens_safety(ln) do return true
	}
	return false
}

// ---- single-line validation & edit application ----

@(private = "file")
rule_trim_one_trailing_eol :: proc(s: string) -> string {
	if strings.has_suffix(s, "\r\n") {
		return s[:len(s) - 2]
	}
	if strings.has_suffix(s, "\n") || strings.has_suffix(s, "\r") {
		return s[:len(s) - 1]
	}
	return s
}

@(private = "file")
rule_validate_single_lines :: proc(lines: []string) -> string {
	for ln in lines {
		t := rule_trim_one_trailing_eol(ln)
		if strings.index_byte(t, '\n') >= 0 || strings.index_byte(t, '\r') >= 0 {
			return "add_lines and remove_lines entries must be single lines without embedded newlines"
		}
	}
	return ""
}

@(private = "package")
rule_split_lines :: proc(raw: string, allocator := context.temp_allocator) -> [dynamic]string {
	out := make([dynamic]string, allocator)
	if raw == "" do return out
	trimmed := strings.trim_right(raw, "\r\n")
	if trimmed == "" do return out
	for ln in strings.split_lines(trimmed, context.temp_allocator) {
		append(&out, strings.clone(strings.trim_right(ln, "\r"), allocator))
	}
	return out
}

@(private = "file")
rule_apply_line_edits :: proc(
	existing_raw: string,
	add_lines, remove_lines: []string,
	line_cap: int,
	allocator := context.temp_allocator,
	allow_missing_removals := false,
) -> (next_raw: string, before_count, after_count, removed_count: int, err: string) {
	if verr := rule_validate_single_lines(add_lines); verr != "" {
		return "", 0, 0, 0, verr
	}
	if verr := rule_validate_single_lines(remove_lines); verr != "" {
		return "", 0, 0, 0, verr
	}

	lines := rule_split_lines(existing_raw, context.temp_allocator)
	before_count = len(lines)

	// Verify and remove requested lines (matching trimmed content, once per requested removal).
	removed_flags := make([]bool, len(lines), context.temp_allocator)
	removed_count = 0
	for rem in remove_lines {
		want := strings.trim_space(rule_trim_one_trailing_eol(rem))
		if want == "" do continue
		matched := false
		for cur, i in lines {
			if removed_flags[i] do continue
			if strings.trim_space(cur) == want {
				removed_flags[i] = true
				removed_count += 1
				matched = true
				break
			}
		}
		if !matched && !allow_missing_removals {
			return "", before_count, before_count, removed_count, "remove_lines contains a line not found in target instruction file"
		}
	}

	// Count non-empty add lines.
	clean_adds := make([dynamic]string, 0, len(add_lines), context.temp_allocator)
	for add in add_lines {
		t := rule_trim_one_trailing_eol(add)
		if strings.trim_space(t) == "" do continue
		append(&clean_adds, t)
	}

	after_count = before_count - removed_count + len(clean_adds)

	// Net-zero growth rule at >= 80% of cap, and strict hard cap always.
	if before_count * 10 >= line_cap * 8 && len(clean_adds) > removed_count {
		return "", before_count, after_count, removed_count, fmt.tprintf("instruction file is at %d/%d lines (>=80%% cap); net-zero growth requires removing at least %d line(s) when adding %d", before_count, line_cap, len(clean_adds), len(clean_adds))
	}
	if after_count > line_cap && (after_count >= before_count && !(len(clean_adds) == 0 && allow_missing_removals)) {
		return "", before_count, after_count, removed_count, fmt.tprintf("instruction file would exceed %d-line cap (%d lines); remove or move lines first", line_cap, after_count)
	}

	b := strings.builder_make(allocator)
	wrote := 0
	for cur, i in lines {
		if removed_flags[i] do continue
		if wrote > 0 do strings.write_byte(&b, '\n')
		strings.write_string(&b, cur)
		wrote += 1
	}
	for add in clean_adds {
		if wrote > 0 do strings.write_byte(&b, '\n')
		strings.write_string(&b, add)
		wrote += 1
	}
	if wrote > 0 do strings.write_byte(&b, '\n')
	return strings.to_string(b), before_count, after_count, removed_count, ""
}

// ---- JSON store (<data_dir>/metrics/instruction-rules.json) ----

@(private = "file")
rule_json_str :: proc(o: json.Object, key: string, allocator := context.temp_allocator) -> string {
	if s, ok := o[key].(json.String); ok do return strings.clone(s, allocator)
	return ""
}

@(private = "file")
rule_json_i64 :: proc(o: json.Object, key: string) -> i64 {
	if v, ok := o[key].(json.Integer); ok do return i64(v)
	if v, ok := o[key].(json.Float); ok do return i64(v)
	return 0
}

@(private = "file")
rule_json_f64 :: proc(o: json.Object, key: string) -> f64 {
	if v, ok := o[key].(json.Float); ok && !math.is_nan(v) && !math.is_inf(v, 0) do return v
	if v, ok := o[key].(json.Integer); ok do return f64(v)
	return 0
}

@(private = "file")
rule_json_opt_f64 :: proc(o: json.Object, key: string, default_val: f64) -> f64 {
	if v, ok := o[key].(json.Float); ok && !math.is_nan(v) && !math.is_inf(v, 0) do return v
	if v, ok := o[key].(json.Integer); ok do return f64(v)
	return default_val
}

@(private = "file")
rule_json_bool :: proc(o: json.Object, key: string) -> bool {
	if v, ok := o[key].(json.Boolean); ok do return v
	return false
}

@(private = "file")
rule_json_str_slice :: proc(o: json.Object, key: string, allocator := context.temp_allocator) -> []string {
	arr, ok := o[key].(json.Array)
	if !ok || len(arr) == 0 do return nil
	out := make([dynamic]string, 0, len(arr), allocator)
	for el in arr {
		if s, sok := el.(json.String); sok {
			append(&out, strings.clone(s, allocator))
		}
	}
	return out[:]
}

@(private = "file")
rule_store_load_locked :: proc(allocator := context.temp_allocator) -> (store: Rule_Store_Data, err: string) {
	store.proposals = make([dynamic]Rule_Proposal, allocator)
	store.rules = make([dynamic]Tracked_Rule, allocator)
	rule_pending_count_cached = 0
	p := rule_store_path()
	if p == "" do return store, ""
	raw, exists, rerr := memory_read_text_nofollow(p)
	if rerr != "" do return store, rerr
	if !exists || strings.trim_space(raw) == "" do return store, ""
	if len(raw) > RULE_STORE_MAX_BYTES do return store, "instruction-rules.json exceeds size cap"

	val, perr := jg.parse_string(raw, allocator = context.temp_allocator)
	if perr != nil do return store, "invalid instruction-rules.json"
	root, ok := val.(json.Object)
	if !ok do return store, "invalid instruction-rules.json root"

	if parr, pok := root["proposals"].(json.Array); pok {
		for item in parr {
			o, is_obj := item.(json.Object)
			if !is_obj do continue
			if len(store.proposals) >= RULE_MAX_PROPOSALS do break
			append(&store.proposals, Rule_Proposal{
				id               = rule_json_str(o, "id", allocator),
				status           = rule_json_str(o, "status", allocator),
				target_kind      = rule_json_str(o, "target_kind", allocator),
				target_file      = rule_json_str(o, "target_file", allocator),
				project_id       = u64(max(rule_json_i64(o, "project_id"), 0)),
				rel_key          = rule_json_str(o, "rel_key", allocator),
				add_lines        = rule_json_str_slice(o, "add_lines", allocator),
				remove_lines     = rule_json_str_slice(o, "remove_lines", allocator),
				evidence         = rule_json_str(o, "evidence", allocator),
				target_friction  = rule_json_str(o, "target_friction", allocator),
				baseline_rate    = rule_json_f64(o, "baseline_rate"),
				why              = rule_json_str(o, "why", allocator),
				who              = rule_json_str(o, "who", allocator),
				safety_loosening = rule_json_bool(o, "safety_loosening"),
				line_delta       = int(rule_json_i64(o, "line_delta")),
				created_ts       = rule_json_i64(o, "created_ts"),
				decided_ts       = rule_json_i64(o, "decided_ts"),
				applied_rule_id  = rule_json_str(o, "applied_rule_id", allocator),
				diff_summary     = rule_json_str(o, "diff_summary", allocator),
			})
		}
	}

	if rarr, rok := root["rules"].(json.Array); rok {
		for item in rarr {
			o, is_obj := item.(json.Object)
			if !is_obj do continue
			if len(store.rules) >= RULE_MAX_TRACKED do break
			cr := rule_json_opt_f64(o, "current_rate", -1.0)
			if cr < 0 do cr = -1.0
			append(&store.rules, Tracked_Rule{
				rule_id         = rule_json_str(o, "rule_id", allocator),
				proposal_id     = rule_json_str(o, "proposal_id", allocator),
				target_kind     = rule_json_str(o, "target_kind", allocator),
				target_file     = rule_json_str(o, "target_file", allocator),
				project_id      = u64(max(rule_json_i64(o, "project_id"), 0)),
				rel_key         = rule_json_str(o, "rel_key", allocator),
				lines           = rule_json_str_slice(o, "lines", allocator),
				target_friction    = rule_json_str(o, "target_friction", allocator),
				baseline_rate      = rule_json_f64(o, "baseline_rate"),
				current_rate       = cr,
				rate_auto_measured = rule_json_bool(o, "rate_auto_measured"),
				applied_ts         = rule_json_i64(o, "applied_ts"),
				last_cited_ts      = rule_json_i64(o, "last_cited_ts"),
				status             = rule_json_str(o, "status", allocator),
			})
		}
	}
	pending_n := 0
	for p in store.proposals do if p.status == "pending" do pending_n += 1
	rule_pending_count_cached = pending_n
	return store, ""
}

// Package-internal read-only lookup of a rule proposal in instruction-rules.json by proposal_id.
@(private = "package")
rule_proposal_lookup :: proc(proposal_id: string, allocator := context.temp_allocator) -> (prop: Rule_Proposal, found: bool, err: string) {
	pid := strings.trim_space(proposal_id)
	if pid == "" do return {}, false, ""
	sync.lock(&rules_mu)
	store, lerr := rule_store_load_locked(allocator)
	sync.unlock(&rules_mu)
	if lerr != "" do return {}, false, lerr
	for p in store.proposals {
		if p.id == pid {
			return p, true, ""
		}
	}
	return {}, false, ""
}

@(private = "file")
rule_write_str_array :: proc(b: ^strings.Builder, items: []string) {
	strings.write_byte(b, '[')
	for s, i in items {
		if i > 0 do strings.write_byte(b, ',')
		json_quote(b, s)
	}
	strings.write_byte(b, ']')
}

@(private = "file")
rule_write_proposal_json :: proc(b: ^strings.Builder, p: Rule_Proposal) {
	strings.write_string(b, `{"id":`); json_quote(b, p.id)
	strings.write_string(b, `,"status":`); json_quote(b, p.status)
	strings.write_string(b, `,"target_kind":`); json_quote(b, p.target_kind)
	strings.write_string(b, `,"target_file":`); json_quote(b, p.target_file)
	fmt.sbprintf(b, `,"project_id":%d`, p.project_id)
	strings.write_string(b, `,"rel_key":`); json_quote(b, p.rel_key)
	strings.write_string(b, `,"add_lines":`); rule_write_str_array(b, p.add_lines)
	strings.write_string(b, `,"remove_lines":`); rule_write_str_array(b, p.remove_lines)
	strings.write_string(b, `,"evidence":`); json_quote(b, p.evidence)
	strings.write_string(b, `,"target_friction":`); json_quote(b, p.target_friction)
	fmt.sbprintf(b, `,"baseline_rate":%.4f`, p.baseline_rate)
	strings.write_string(b, `,"why":`); json_quote(b, p.why)
	strings.write_string(b, `,"who":`); json_quote(b, p.who)
	fmt.sbprintf(b, `,"safety_loosening":%v,"line_delta":%d,"created_ts":%d,"decided_ts":%d`,
		p.safety_loosening, p.line_delta, p.created_ts, p.decided_ts)
	if p.applied_rule_id != "" {
		strings.write_string(b, `,"applied_rule_id":`); json_quote(b, p.applied_rule_id)
	}
	strings.write_string(b, `,"diff_summary":`); json_quote(b, p.diff_summary)
	strings.write_byte(b, '}')
}

@(private = "file")
rule_write_tracked_json :: proc(b: ^strings.Builder, r: Tracked_Rule) {
	strings.write_string(b, `{"rule_id":`); json_quote(b, r.rule_id)
	strings.write_string(b, `,"proposal_id":`); json_quote(b, r.proposal_id)
	strings.write_string(b, `,"target_kind":`); json_quote(b, r.target_kind)
	strings.write_string(b, `,"target_file":`); json_quote(b, r.target_file)
	fmt.sbprintf(b, `,"project_id":%d`, r.project_id)
	strings.write_string(b, `,"rel_key":`); json_quote(b, r.rel_key)
	strings.write_string(b, `,"lines":`); rule_write_str_array(b, r.lines)
	strings.write_string(b, `,"target_friction":`); json_quote(b, r.target_friction)
	fmt.sbprintf(b, `,"baseline_rate":%.4f,"current_rate":%.4f,"rate_auto_measured":%v,"applied_ts":%d,"last_cited_ts":%d`,
		r.baseline_rate, r.current_rate, r.rate_auto_measured, r.applied_ts, r.last_cited_ts)
	strings.write_string(b, `,"status":`); json_quote(b, r.status)
	strings.write_byte(b, '}')
}

@(private = "file")
rule_store_save_locked :: proc(store: ^Rule_Store_Data) -> (ok: bool, err: string) {
	mdir := skills_metrics_dir()
	if mdir == "" do return false, "data directory is not available"
	p := rule_store_path()

	// Cap oldest entries if over limit.
	p_start := len(store.proposals) > RULE_MAX_PROPOSALS ? len(store.proposals) - RULE_MAX_PROPOSALS : 0
	r_start := len(store.rules) > RULE_MAX_TRACKED ? len(store.rules) - RULE_MAX_TRACKED : 0

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"version":1,"proposals":[`)
	for i in p_start ..< len(store.proposals) {
		if i > p_start do strings.write_byte(&b, ',')
		rule_write_proposal_json(&b, store.proposals[i])
	}
	strings.write_string(&b, `],"rules":[`)
	for i in r_start ..< len(store.rules) {
		if i > r_start do strings.write_byte(&b, ',')
		rule_write_tracked_json(&b, store.rules[i])
	}
	strings.write_string(&b, "]}\n")
	ok, err = memory_write_atomic(mdir, p, strings.to_string(b))
	if ok {
		pending_n := 0
		for i in p_start ..< len(store.proposals) {
			if store.proposals[i].status == "pending" do pending_n += 1
		}
		rule_pending_count_cached = pending_n
	}
	return ok, err
}

// ---- atomic file + ledger commit ----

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

	// Phase 3: refresh FTS5 index.
	memory_sync_trigger()
	return cid, ""
}

@(private = "file")
rule_check_store_dir_writable :: proc() -> string {
	mdir := skills_metrics_dir(context.temp_allocator)
	if mdir == "" do return "data directory is not available"
	real_mdir, derr := memory_ensure_dir_nofollow(mdir)
	if derr != "" do return derr
	if posix.access(strings.clone_to_cstring(real_mdir, context.temp_allocator), {.W_OK, .X_OK}) != .OK {
		return "metrics store directory is not writable"
	}
	return ""
}

@(private = "file")
rule_mark_removed_tracked_rules :: proc(store: ^Rule_Store_Data, rel_key: string, remove_lines: []string) {
	if len(remove_lines) == 0 do return
	for &r in store.rules {
		if r.status != "active" || r.rel_key != rel_key || len(r.lines) == 0 do continue
		all_removed := true
		for rl in r.lines {
			found := false
			for rem in remove_lines {
				if strings.trim_space(rule_trim_one_trailing_eol(rem)) == strings.trim_space(rule_trim_one_trailing_eol(rl)) {
					found = true
					break
				}
			}
			if !found {
				all_removed = false
				break
			}
		}
		if all_removed do r.status = "pruned"
	}
}

@(private = "file")
rule_refresh_citations_from_index :: proc(store: ^Rule_Store_Data) -> bool {
	db_path := memory_db_path()
	if db_path == "" || !os.exists(db_path) do return false
	db, oerr := memory_query_db_get(db_path, create_if_missing = false)
	if oerr != "" do return false

	sql_str :: `
		SELECT MAX(CASE
			WHEN s.mtime_ns > 0 THEN s.mtime_ns / 1000000000
			WHEN s.updated_at > 0 THEN s.updated_at
			ELSE 0
		END)
		FROM transcript_fts
		JOIN chunks c ON c.rowid = transcript_fts.rowid
		LEFT JOIN sources s ON s.path = c.source_path
		WHERE transcript_fts MATCH ?1 AND c.kind = 'transcript'
	`
	stmt, perr := sq.prepare(db, sql_str)
	if perr != "" && memory_query_db_invalidate_on_err(db) {
		if db2, e2 := memory_query_db_get(db_path, create_if_missing = false); e2 == "" {
			db = db2
			stmt, perr = sq.prepare(db, sql_str)
		}
	}
	if perr != "" || stmt == nil do return false
	defer sq.finalize(stmt)

	query_max_ts :: proc(stmt: ^sq.Stmt, fts_expr: string) -> i64 {
		if fts_expr == "" do return 0
		sq.reset(stmt)
		sq.clear_bindings(stmt)
		sq.bind_text(stmt, 1, fts_expr)
		if sq.step(stmt) == sq.ROW && sq.column_type(stmt, 0) != sq.NULL {
			return sq.column_int64(stmt, 0)
		}
		return 0
	}

	dirty := false
	for &r in store.rules {
		if r.status != "active" do continue

		best_ts := r.last_cited_ts
		if r.rule_id != "" {
			id_toks := memory_fts_tokens(r.rule_id)
			if len(id_toks) > 0 {
				ts := query_max_ts(stmt, memory_fts_expr(id_toks, use_or = false))
				if ts > best_ts do best_ts = ts
			}
		}
		if len(r.lines) > 0 {
			norm := rule_normalize_line(r.lines[0], context.temp_allocator)
			if len(norm) >= 12 {
				raw_toks := memory_fts_tokens(norm)
				toks := make([dynamic]string, 0, 6, context.temp_allocator)
				for tok in raw_toks {
					if len(tok) < 3 || rule_is_stop_word(tok) do continue
					append(&toks, tok)
					if len(toks) >= 6 do break
				}
				if len(toks) >= 2 {
					ts := query_max_ts(stmt, memory_fts_expr(toks[:], use_or = false))
					if ts > best_ts do best_ts = ts
				}
			}
		}
		if best_ts > r.last_cited_ts {
			r.last_cited_ts = best_ts
			dirty = true
		}
	}
	return dirty
}

// ---- automatic post-rule friction re-measurement from papercuts ----

@(private = "file")
rule_parse_ymd_end_of_day_utc :: proc(date: string) -> (ts: i64, ok: bool) {
	if len(date) != 10 || date[4] != '-' || date[7] != '-' do return 0, false
	y, ok1 := strconv.parse_int(date[0:4], 10)
	m, ok2 := strconv.parse_int(date[5:7], 10)
	d, ok3 := strconv.parse_int(date[8:10], 10)
	if !ok1 || !ok2 || !ok3 do return 0, false
	if m < 1 || m > 12 || d < 1 || d > days_in_month(y, m) do return 0, false
	return i64(days_from_civil(y, m, d)) * 86400 + 86399, true
}

@(private = "file")
rule_papercut_matches_friction :: proc(pc: Papercut_Entry, target_friction: string) -> bool {
	tf := strings.to_lower(strings.trim_space(target_friction), context.temp_allocator)
	if tf == "" do return false
	combined := strings.to_lower(fmt.tprintf("%s %s %s/%s %s %s %s %s",
		pc.target_kind, pc.target_name, pc.target_kind, pc.target_name,
		pc.what_tried, pc.expected, pc.actual, pc.suggested_fix), context.temp_allocator)
	if rule_contains_word_or_phrase(combined, tf, exact_right = true) do return true
	// Fallback: all significant tokens in target_friction appear on word boundaries in the papercut text.
	toks := rule_tokenize(tf, drop_stop = true, allocator = context.temp_allocator)
	if len(toks) == 0 do return false
	for tok in toks {
		if !rule_contains_word_or_phrase(combined, tok, exact_right = true) do return false
	}
	return true
}

// Re-measures post-rule friction rates from recorded papercuts under <notes_root>/memory/papercuts/.
// Leaves unmeasured (-1.0) and hand-set (>= 0, !rate_auto_measured) rates untouched when no matching
// scoped papercuts exist after r.applied_ts (preventing false positives).
@(private = "file")
rule_refresh_friction_rates :: proc(store: ^Rule_Store_Data, now: i64) -> bool {
	mem_dir := memory_store_dir()
	if mem_dir == "" do return false

	entries := papercut_read_entries(mem_dir, "", "", context.temp_allocator)
	if len(entries) == 0 do return false

	entry_ts := make([]i64, len(entries), context.temp_allocator)
	latest_papercut_ts: i64 = 0
	for e, i in entries {
		if ts, ok := rule_parse_ymd_end_of_day_utc(e.date); ok {
			entry_ts[i] = ts
			if ts > latest_papercut_ts do latest_papercut_ts = ts
		}
	}
	if latest_papercut_ts == 0 do return false

	min_age_secs := i64(RULE_FRICTION_MIN_AGE_DAYS) * 86400
	dirty := false
	for &r in store.rules {
		if r.status != "active" || r.baseline_rate <= 0 do continue
		if r.applied_ts <= 0 || now - r.applied_ts < min_age_secs do continue
		// No papercut reporting has occurred after this rule was applied: leave current_rate untouched.
		if latest_papercut_ts < r.applied_ts do continue

		proj_label := ""
		proj_name := ""
		if r.target_kind == "project" {
			proj, found := rule_find_project(r.project_id)
			if !found do continue // unregistered project: never match other projects' papercuts
			proj_label = memory_sanitize_tag(memory_project_label(proj.cwd))
			proj_name = memory_sanitize_tag(proj.name)
			if proj_label == "" && proj_name == "" do continue
		}

		matches := 0
		has_scoped_post_papercut := false
		for e, i in entries {
			if entry_ts[i] < r.applied_ts do continue
			if r.target_kind == "project" {
				if e.project == "" do continue
				same_proj := (proj_label != "" && strings.equal_fold(e.project, proj_label)) ||
					(proj_name != "" && strings.equal_fold(e.project, proj_name))
				if !same_proj do continue
			}
			has_scoped_post_papercut = true
			if rule_papercut_matches_friction(e, r.target_friction) {
				matches += 1
			}
		}
		if !has_scoped_post_papercut do continue

		// Never overwrite a hand-set current_rate >= 0 with 0.0 just because an unrelated papercut existed.
		if matches == 0 && r.current_rate >= 0 && !r.rate_auto_measured {
			continue
		}

		weeks := f64(now - r.applied_ts) / (7.0 * 86400.0)
		if weeks <= 0 do continue
		observed_rate := f64(matches) / weeks
		if r.current_rate < 0 || !r.rate_auto_measured || math.abs(r.current_rate - observed_rate) > 1e-6 {
			r.current_rate = observed_rate
			r.rate_auto_measured = true
			dirty = true
		}
	}
	return dirty
}

// ---- 90-day & friction-rate pruning ----

rule_find_prune_candidates :: proc(
	min_age_days := RULE_PRUNE_DEFAULT_AGE_DAYS,
	now_ts: i64 = 0,
	allocator := context.temp_allocator,
) -> (candidates: [dynamic]Rule_Prune_Candidate, err: string) {
	candidates = make([dynamic]Rule_Prune_Candidate, allocator)
	age_days := min_age_days > 0 ? min_age_days : RULE_PRUNE_DEFAULT_AGE_DAYS
	now := now_ts > 0 ? now_ts : time.now()._nsec / 1_000_000_000

	sync.lock(&rules_mu)
	defer sync.unlock(&rules_mu)
	store, lerr := rule_store_load_locked(context.temp_allocator)
	if lerr != "" do return candidates, lerr

	// Best-effort refresh of last_cited_ts from FTS5 memory index and post-rule friction rates
	// from recorded papercuts before evaluating pruning candidates.
	dirty := rule_refresh_citations_from_index(&store)
	if rule_refresh_friction_rates(&store, now) do dirty = true
	if dirty {
		_, _ = rule_store_save_locked(&store)
	}

	for r in store.rules {
		if r.status != "active" do continue
		ref_cite := r.last_cited_ts > 0 ? r.last_cited_ts : r.applied_ts
		days_uncited := int(max(now - ref_cite, 0) / 86400)
		days_applied := int(max(now - r.applied_ts, 0) / 86400)
		reason := ""
		if now - ref_cite >= i64(age_days) * 86400 {
			reason = "uncited_90d"
		} else if r.current_rate >= 0 && r.baseline_rate > 0 && r.current_rate >= r.baseline_rate && now - r.applied_ts >= i64(RULE_FRICTION_MIN_AGE_DAYS) * 86400 {
			reason = "non_improving_friction"
		}
		if reason == "" do continue
		cloned_lines := make([]string, len(r.lines), allocator)
		for ln, i in r.lines do cloned_lines[i] = strings.clone(ln, allocator)
		append(&candidates, Rule_Prune_Candidate{
			rule_id            = strings.clone(r.rule_id, allocator),
			rel_key            = strings.clone(r.rel_key, allocator),
			target_kind        = strings.clone(r.target_kind, allocator),
			target_file        = strings.clone(r.target_file, allocator),
			project_id         = r.project_id,
			target_friction    = strings.clone(r.target_friction, allocator),
			reason             = reason,
			days_uncited       = days_uncited,
			days_since_applied = days_applied,
			baseline_rate      = r.baseline_rate,
			current_rate       = r.current_rate,
			lines              = cloned_lines,
		})
	}
	return candidates, ""
}

// ---- cross-harness drift lint (deterministic, no model) ----

@(private = "file")
Rule_Lint_Bullet :: struct {
	file:   string,
	raw:    string,
	norm:   string,
	tokens: []string,
	pol:    int, // +1 positive directive, -1 negative directive, 0 neutral
	body:   []string, // content tokens after stripping directive prefix
}

@(private = "file")
rule_is_stop_word :: proc(w: string) -> bool {
	switch w {
	case "a", "an", "the", "to", "in", "on", "of", "for", "with", "and", "or", "by", "at", "be", "is", "are", "it", "this", "that", "as", "from", "into", "when", "if", "all", "any":
		return true
	}
	return false
}

@(private = "package")
rule_tokenize :: proc(s: string, drop_stop: bool, allocator := context.temp_allocator) -> []string {
	out := make([dynamic]string, allocator)
	b := strings.builder_make(context.temp_allocator)
	flush :: proc(b: ^strings.Builder, out: ^[dynamic]string, drop_stop: bool, allocator: runtime.Allocator) {
		if strings.builder_len(b^) == 0 do return
		tok := strings.to_string(b^)
		if len(tok) >= 2 && (!drop_stop || !rule_is_stop_word(tok)) {
			// Deduplicate tokens within a single line.
			dup := false
			for e in out^ do if e == tok { dup = true; break }
			if !dup do append(out, strings.clone(tok, allocator))
		}
		strings.builder_reset(b)
	}
	for i in 0 ..< len(s) {
		c := s[i]
		if (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '_' || c == '-' {
			strings.write_byte(&b, c)
		} else if c >= 'A' && c <= 'Z' {
			strings.write_byte(&b, c + 32)
		} else {
			flush(&b, &out, drop_stop, allocator)
		}
	}
	flush(&b, &out, drop_stop, allocator)
	return out[:]
}

@(private = "file")
rule_strip_bullet_prefix :: proc(s: string) -> string {
	t := strings.trim_space(s)
	if strings.has_prefix(t, "- ") || strings.has_prefix(t, "* ") || strings.has_prefix(t, "+ ") {
		return strings.trim_space(t[2:])
	}
	// Strip numbered prefix like "1. " or "12) ".
	i := 0
	for i < len(t) && t[i] >= '0' && t[i] <= '9' do i += 1
	if i > 0 && i + 1 < len(t) && (t[i] == '.' || t[i] == ')') && t[i + 1] == ' ' {
		return strings.trim_space(t[i + 2:])
	}
	return t
}

@(private = "package")
rule_normalize_line :: proc(s: string, allocator := context.temp_allocator) -> string {
	stripped := rule_strip_bullet_prefix(s)
	b := strings.builder_make(allocator)
	prev_space := true
	for i in 0 ..< len(stripped) {
		c := stripped[i]
		if c >= 'A' && c <= 'Z' do c += 32
		if c == ' ' || c == '\t' || c == '\r' || c == '\n' {
			if !prev_space {
				strings.write_byte(&b, ' ')
				prev_space = true
			}
		} else if c != '`' && c != '*' && c != '_' {
			strings.write_byte(&b, c)
			prev_space = false
		}
	}
	return strings.trim_right(strings.to_string(b), " .;:!")
}

@(private = "package")
rule_extract_directive :: proc(norm: string, allocator := context.temp_allocator) -> (pol: int, body_tokens: []string) {
	neg_prefixes := [?]string{"never ", "do not ", "don't ", "avoid ", "forbid ", "must not ", "never use ", "do not use ", "don't use "}
	pos_prefixes := [?]string{"always ", "must ", "always use ", "prefer ", "require ", "use "}

	// Check negative first ("must not " before "must ").
	for p in neg_prefixes {
		if strings.has_prefix(norm, p) {
			rest := strings.trim_space(norm[len(p):])
			// Also strip leading "use " after "never "/"do not " so "never use tabs" and "always tabs" share "tabs".
			if strings.has_prefix(rest, "use ") do rest = strings.trim_space(rest[4:])
			return -1, rule_tokenize(rest, drop_stop = true, allocator = allocator)
		}
	}
	for p in pos_prefixes {
		if strings.has_prefix(norm, p) {
			rest := strings.trim_space(norm[len(p):])
			if strings.has_prefix(rest, "use ") do rest = strings.trim_space(rest[4:])
			return 1, rule_tokenize(rest, drop_stop = true, allocator = allocator)
		}
	}
	return 0, nil
}

@(private = "package")
rule_token_overlap :: proc(a, b: []string) -> (shared: int, jaccard: f64) {
	if len(a) == 0 || len(b) == 0 do return 0, 0
	for ta in a {
		for tb in b {
			if ta == tb {
				shared += 1
				break
			}
		}
	}
	union_sz := len(a) + len(b) - shared
	if union_sz > 0 do jaccard = f64(shared) / f64(union_sz)
	return shared, jaccard
}

rule_run_drift_lint :: proc(project_id: u64 = 0, allocator := context.temp_allocator) -> (rep: Rule_Drift_Report, err: string) {
	rep.duplicates = make([dynamic]Rule_Drift_Duplicate, allocator)
	rep.contradictions = make([dynamic]Rule_Drift_Contradiction, allocator)
	rep.over_budget = make([dynamic]Rule_Drift_Over_Budget, allocator)
	rep.subagent_issues = make([dynamic]Rule_Drift_Subagent_Issue, allocator)

	Lint_Target :: struct {
		label: string,
		abs:   string,
		cap:   int,
	}
	targets := make([dynamic]Lint_Target, context.temp_allocator)

	// Global instruction files under <notes_root>/instructions/
	idir := rule_instructions_dir(context.temp_allocator)
	if idir != "" && os.is_dir(idir) && !memory_is_symlink_path(idir) {
		if real_idir := fs_real(idir); real_idir != "" {
			real_idir = strings.trim_right(real_idir, "/")
			for nm in ([6]string{"CLAUDE.md", "AGENTS.md", "pi.md", "codex.md", "agy.md", "copilot.md"}) {
				// Skip inactive per-harness override files when overrides.json sets that harness to "inherit".
				switch nm {
				case "pi.md":
					if instruction_override_mode("pi") == .Inherit do continue
				case "CLAUDE.md":
					if instruction_override_mode("claude") == .Inherit do continue
				case "codex.md":
					if instruction_override_mode("codex") == .Inherit do continue
				case "agy.md":
					if instruction_override_mode("agy") == .Inherit do continue
				case "copilot.md":
					if instruction_override_mode("copilot") == .Inherit do continue
				}
				abs := fmt.tprintf("%s/%s", real_idir, nm)
				append(&targets, Lint_Target{
					label = fmt.tprintf("global/%s", nm),
					abs   = abs,
					cap   = RULE_GLOBAL_LINE_CAP,
				})
			}
		}
	}

	// Optional registered project CLAUDE.md / AGENTS.md
	if project_id > 0 {
		proj, found := rule_find_project(project_id)
		if !found do return rep, "project_id must refer to a registered project"
		cwd := strings.trim_right(proj.cwd, "/")
		if cwd != "" && os.is_dir(cwd) && !memory_is_symlink_path(cwd) {
			if real_cwd := fs_real(cwd); real_cwd != "" {
				real_cwd = strings.trim_right(real_cwd, "/")
				for nm in ([2]string{"CLAUDE.md", "AGENTS.md"}) {
					abs := fmt.tprintf("%s/%s", real_cwd, nm)
					append(&targets, Lint_Target{
						label = fmt.tprintf("project/%d/%s", project_id, nm),
						abs   = abs,
						cap   = RULE_PROJECT_LINE_CAP,
					})
				}
			}
		}
	}

	bullets := make([dynamic]Rule_Lint_Bullet, context.temp_allocator)
	for tgt in targets {
		if memory_is_symlink_path(tgt.abs) || settings_credential_name(tgt.abs) do continue
		raw, exists, rerr := memory_read_text_nofollow(tgt.abs, context.temp_allocator)
		if rerr != "" || !exists do continue
		if len(raw) > RULE_FILE_MAX_BYTES do continue
		rep.files_scanned += 1

		lines := rule_split_lines(raw, context.temp_allocator)
		if len(lines) > tgt.cap {
			append(&rep.over_budget, Rule_Drift_Over_Budget{
				file  = strings.clone(tgt.label, allocator),
				lines = len(lines),
				cap   = tgt.cap,
			})
		}

		for ln in lines {
			t := strings.trim_space(ln)
			if t == "" || strings.has_prefix(t, "#") || strings.has_prefix(t, "```") || strings.has_prefix(t, "---") {
				continue
			}
			norm := rule_normalize_line(t, context.temp_allocator)
			if len(norm) < 6 do continue
			toks := rule_tokenize(norm, drop_stop = true, allocator = context.temp_allocator)
			pol, body := rule_extract_directive(norm, context.temp_allocator)
			append(&bullets, Rule_Lint_Bullet{
				file   = tgt.label,
				raw    = memory_redact(t, context.temp_allocator),
				norm   = norm,
				tokens = toks,
				pol    = pol,
				body   = body,
			})
		}
	}

	// Cross-file duplicate and contradiction scan.
	// When harness H is in "replace" mode in overrides.json, skip cross-checking global/AGENTS.md
	// against global/<H>.md so intentional overrides never trigger false warnings.
	replace_pi := instruction_override_mode("pi") == .Replace
	replace_claude := instruction_override_mode("claude") == .Replace
	replace_codex := instruction_override_mode("codex") == .Replace
	replace_agy := instruction_override_mode("agy") == .Replace
	replace_copilot := instruction_override_mode("copilot") == .Replace
	is_replaced_pair :: proc(fa, fb: string, rep_pi, rep_claude, rep_codex, rep_agy, rep_copilot: bool) -> bool {
		other := ""
		if fa == "global/AGENTS.md" {
			other = fb
		} else if fb == "global/AGENTS.md" {
			other = fa
		} else {
			return false
		}
		if other == "global/pi.md" && rep_pi do return true
		if other == "global/CLAUDE.md" && rep_claude do return true
		if other == "global/codex.md" && rep_codex do return true
		if other == "global/agy.md" && rep_agy do return true
		if other == "global/copilot.md" && rep_copilot do return true
		return false
	}

	for i in 0 ..< len(bullets) {
		a := bullets[i]
		for j in i + 1 ..< len(bullets) {
			b := bullets[j]
			if a.file == b.file do continue
			if is_replaced_pair(a.file, b.file, replace_pi, replace_claude, replace_codex, replace_agy, replace_copilot) do continue

			// Duplicate check: identical normalized text OR Jaccard >= 0.80 with >= 3 tokens.
			is_dup := a.norm == b.norm
			if !is_dup && len(a.tokens) >= 3 && len(b.tokens) >= 3 {
				_, jac := rule_token_overlap(a.tokens, b.tokens)
				if jac >= 0.80 do is_dup = true
			}
			if is_dup {
				if len(rep.duplicates) < 50 {
					append(&rep.duplicates, Rule_Drift_Duplicate{
						file_a = strings.clone(a.file, allocator),
						file_b = strings.clone(b.file, allocator),
						line_a = strings.clone(a.raw, allocator),
						line_b = strings.clone(b.raw, allocator),
					})
				}
				continue
			}

			// Contradiction check: opposing polarity sharing significant content tokens.
			if a.pol != 0 && b.pol != 0 && a.pol == -b.pol && len(a.body) > 0 && len(b.body) > 0 {
				shared, jac := rule_token_overlap(a.body, b.body)
				min_len := min(len(a.body), len(b.body))
				if (min_len <= 2 && shared >= 1 && jac >= 0.5) || (shared >= 2 && jac >= 0.5) {
					if len(rep.contradictions) < 50 {
						append(&rep.contradictions, Rule_Drift_Contradiction{
							file_a = strings.clone(a.file, allocator),
							file_b = strings.clone(b.file, allocator),
							line_a = strings.clone(a.raw, allocator),
							line_b = strings.clone(b.raw, allocator),
						})
					}
				}
			}
		}
	}
	// Subagent profile drift lint across <notes_root>/instructions/agents/*.md and
	// registered projects' <proj>/.deckhand/agents/*.md.
	SUBAGENT_COPILOT_BODY_LIMIT :: 30_000
	Agent_Lint_Target :: struct {
		label:        string,
		slug:         string,
		abs:          string,
		scope_kind:   string,
		project_path: string,
	}
	agent_targets := make([dynamic]Agent_Lint_Target, 0, 8, context.temp_allocator)

	collect_agent_dir :: proc(out: ^[dynamic]Agent_Lint_Target, dir, label_prefix, scope_kind, project_path: string) {
		if dir == "" || !os.is_dir(dir) || memory_is_symlink_path(dir) do return
		if path_has_symlink_ancestor(dir, stop_at_home = false) do return
		entries, derr := os.read_all_directory_by_path(dir, context.temp_allocator)
		if derr != nil do return
		names := make([dynamic]string, 0, len(entries), context.temp_allocator)
		for e in entries {
			if e.name == "" || strings.has_prefix(e.name, ".") || !strings.has_suffix(e.name, ".md") do continue
			append(&names, e.name)
		}
		slice.sort(names[:])
		per_root := 0
		for ename in names {
			if per_root >= SUBAGENT_CUSTOM_FILES_MAX_PER_ROOT || len(out) >= SUBAGENT_CUSTOM_FILES_MAX_TOTAL do break
			full := fmt.tprintf("%s/%s", strings.trim_right(dir, "/"), ename)
			if memory_is_symlink_path(full) || settings_credential_name(full) || settings_credential(full) do continue
			stem := strings.trim_suffix(ename, ".md")
			append(out, Agent_Lint_Target{
				label        = fmt.tprintf("%s/%s", label_prefix, ename),
				slug         = stem,
				abs          = full,
				scope_kind   = scope_kind,
				project_path = project_path,
			})
			per_root += 1
		}
	}

	if idir != "" && os.is_dir(idir) && !memory_is_symlink_path(idir) {
		if real_idir := fs_real(idir); real_idir != "" {
			collect_agent_dir(&agent_targets, fmt.tprintf("%s/agents", strings.trim_right(real_idir, "/")), "global/agents", "global", "")
		}
	}
	if project_id > 0 {
		if proj, found := rule_find_project(project_id); found {
			cwd := strings.trim_right(proj.cwd, "/")
			if cwd != "" && os.is_dir(cwd) && !memory_is_symlink_path(cwd) {
				if real_cwd := fs_real(cwd); real_cwd != "" {
					real_cwd = strings.trim_right(real_cwd, "/")
					collect_agent_dir(&agent_targets, fmt.tprintf("%s/.deckhand/agents", real_cwd), fmt.tprintf("project/%d/agents", project_id), "project", real_cwd)
				}
			}
		}
	} else {
		seen_ap := make(map[string]bool, 8, context.temp_allocator)
		for p in state.projects {
			if len(agent_targets) >= SUBAGENT_CUSTOM_FILES_MAX_TOTAL do break
			if p.machine != 0 || p.temp || p.cwd == "" || show_slow_path(p.cwd) do continue
			real_cwd := strings.trim_right(fs_real(p.cwd), "/")
			if real_cwd == "" || !os.is_dir(real_cwd) || memory_is_symlink_path(real_cwd) do continue
			if seen_ap[real_cwd] do continue
			seen_ap[strings.clone(real_cwd, context.temp_allocator)] = true
			collect_agent_dir(&agent_targets, fmt.tprintf("%s/.deckhand/agents", real_cwd), fmt.tprintf("project/%d/agents", p.id), "project", real_cwd)
		}
	}

	if len(agent_targets) > 0 {
		native_agents := subagent_discover_custom_files(context.temp_allocator)
		is_portable_tool :: proc(t: string) -> bool {
			switch strings.to_lower(strings.trim_space(t), context.temp_allocator) {
			case "read", "search", "edit", "execute", "web":
				return true
			}
			return false
		}
		for at in agent_targets {
			raw, exists, rerr := memory_read_text_nofollow(at.abs, context.temp_allocator)
			if rerr != "" || !exists do continue
			rep.files_scanned += 1

			// 1. Malformed YAML frontmatter & invalid mode/thinking/harnesses
			for fi in subagent_lint_raw_frontmatter(raw, context.temp_allocator) {
				if len(rep.subagent_issues) < 100 {
					append(&rep.subagent_issues, Rule_Drift_Subagent_Issue{
						file     = strings.clone(at.label, allocator),
						slug     = strings.clone(at.slug, allocator),
						code     = strings.clone(fi.code, allocator),
						severity = strings.clone(fi.severity, allocator),
						message  = strings.clone(fi.message, allocator),
					})
				}
			}

			fm, body, _ := subagent_parse_md(raw, context.temp_allocator)

			// 2. Oversized body (>30,000 chars — Copilot CLI body limit)
			if len(body) > SUBAGENT_COPILOT_BODY_LIMIT && len(rep.subagent_issues) < 100 {
				append(&rep.subagent_issues, Rule_Drift_Subagent_Issue{
					file     = strings.clone(at.label, allocator),
					slug     = strings.clone(at.slug, allocator),
					code     = "oversized_body",
					severity = "warning",
					message  = fmt.aprintf("subagent body is %d chars (exceeds Copilot CLI's %d-char body limit)", len(body), SUBAGENT_COPILOT_BODY_LIMIT, allocator = allocator),
				})
			}

			// 3. Unknown agy tool names when agy is enabled
			agy_enabled := len(fm.harnesses) == 0 || slice.contains(fm.harnesses, "agy")
			if agy_enabled && len(fm.tools) > 0 {
				for t in fm.tools {
					tt := strings.trim_space(t)
					if tt == "" || is_portable_tool(tt) || subagent_agy_tool_allowed(tt) do continue
					if len(rep.subagent_issues) < 100 {
						append(&rep.subagent_issues, Rule_Drift_Subagent_Issue{
							file     = strings.clone(at.label, allocator),
							slug     = strings.clone(at.slug, allocator),
							code     = "unknown_agy_tool",
							severity = "warning",
							message  = fmt.aprintf("tool %q is not a built-in Antigravity tool and will be dropped on export", tt, allocator = allocator),
						})
					}
				}
			}

			// 4. Shadowing collisions with native agents
			slug_low := strings.to_lower(at.slug, context.temp_allocator)
			for nf in native_agents {
				if strings.to_lower(nf.name, context.temp_allocator) != slug_low do continue
				if at.scope_kind == "project" && nf.scope_kind == "project" && at.project_path != nf.project_path do continue
				if len(fm.harnesses) > 0 && !slice.contains(fm.harnesses, nf.harness) do continue
				if len(rep.subagent_issues) < 100 {
					append(&rep.subagent_issues, Rule_Drift_Subagent_Issue{
						file     = strings.clone(at.label, allocator),
						slug     = strings.clone(at.slug, allocator),
						code     = "shadowed_by_native",
						severity = "warning",
						message  = fmt.aprintf("collides with native %s agent at %s", nf.harness, nf.path, allocator = allocator),
					})
				}
			}
		}
	}

	return rep, ""
}

// ---- command handlers ----

rule_list_apply :: proc(c: Rule_List, caller: Caller) -> (Result, bool) {
	status_filter := strings.to_lower(strings.trim_space(c.status), context.temp_allocator)
	if status_filter != "" && !rule_status_ok(status_filter) {
		return fail("status must be pending, applied, rejected, or pruned"), false
	}

	sync.lock(&rules_mu)
	store, lerr := rule_store_load_locked(context.temp_allocator)
	sync.unlock(&rules_mu)
	if lerr != "" do return fail(lerr), false

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"proposals":[`)
	p_count := 0
	pending_count := 0
	for p in store.proposals {
		if p.status == "pending" do pending_count += 1
		if status_filter != "" && p.status != status_filter do continue
		if p_count > 0 do strings.write_byte(&b, ',')
		rule_write_proposal_json(&b, p)
		p_count += 1
	}
	strings.write_string(&b, `],"rules":[`)
	r_count := 0
	for r in store.rules {
		if r_count > 0 do strings.write_byte(&b, ',')
		rule_write_tracked_json(&b, r)
		r_count += 1
	}
	fmt.sbprintf(&b, `],"pending_count":%d,"proposal_count":%d,"tracked_count":%d}}`, pending_count, p_count, r_count)
	return {ok = true, data = strings.to_string(b)}, false
}

rule_propose_apply :: proc(c: Rule_Propose, caller: Caller) -> (Result, bool) {
	is_local := memory_is_local_user(caller)
	if !is_local && !atlas_learning_active() {
		return fail("Atlas learning is off or paused"), false
	}

	tk := strings.to_lower(strings.trim_space(c.target_kind), context.temp_allocator)
	if tk != "global" && tk != "project" && tk != "skill_or_mod" {
		return fail("target_kind must be global, project, or skill_or_mod"), false
	}

	// Enforce caller project scoping (matching skills.odin & memory_index.odin).
	eff_project_id := c.project_id
	caller_sess, is_tab := memory_caller_project_session(caller)
	if is_tab && tk == "project" {
		if caller_sess == nil || caller_sess.project_id == 0 {
			return fail("calling tab has no project session"), false
		}
		if eff_project_id == 0 {
			eff_project_id = caller_sess.project_id
		} else if eff_project_id != caller_sess.project_id {
			return fail("project tab cannot propose rules for another project"), false
		}
	}

	if len(c.add_lines) == 0 && len(c.remove_lines) == 0 {
		return fail("at least one of add_lines or remove_lines is required"), false
	}
	if len(c.add_lines) > RULE_MAX_LINES_PER_OP || len(c.remove_lines) > RULE_MAX_LINES_PER_OP {
		return fail("too many lines in a single rule proposal"), false
	}
	if verr := rule_validate_single_lines(c.add_lines); verr != "" {
		return fail(verr), false
	}
	if verr := rule_validate_single_lines(c.remove_lines); verr != "" {
		return fail(verr), false
	}
	if strings.trim_space(c.evidence) == "" {
		return fail("evidence is required"), false
	}
	if strings.trim_space(c.target_friction) == "" {
		return fail("target_friction is required"), false
	}
	if math.is_nan(c.baseline_rate) || math.is_inf(c.baseline_rate, 0) || c.baseline_rate < 0 {
		return fail("baseline_rate must be a non-negative finite number"), false
	}

	// Write safety scans on every added line and text metadata field.
	for ln in c.add_lines {
		if serr := memory_scan_write_text(ln); serr != "" {
			return fail(fmt.tprintf("add_lines rejected: %s", serr)), false
		}
	}
	if serr := memory_scan_write_text(c.evidence); serr != "" {
		return fail(fmt.tprintf("evidence rejected: %s", serr)), false
	}
	if serr := memory_scan_write_text(c.target_friction); serr != "" {
		return fail(fmt.tprintf("target_friction rejected: %s", serr)), false
	}
	if strings.trim_space(c.why) != "" {
		if serr := memory_scan_write_text(c.why); serr != "" {
			return fail(fmt.tprintf("why rejected: %s", serr)), false
		}
	}

	base_dir, abs_path, rel_key, line_cap, perr := rule_resolve_target_path(tk, c.target_file, eff_project_id, create_dir = false, allocator = context.temp_allocator)
	if perr != "" do return fail(perr), false

	safety_loosening := rule_detect_safety_loosening(c.remove_lines, c.add_lines)

	now := time.now()._nsec / 1_000_000_000
	who := is_local ? "user" : "agent"

	sync.lock(&rules_mu)
	defer sync.unlock(&rules_mu)

	// Validate line budget against current file on disk inside rules_mu so read-modify-write is atomic.
	prev_raw := ""
	prev_exists := false
	line_delta := len(c.add_lines) - len(c.remove_lines)
	next_raw := ""
	if tk != "skill_or_mod" {
		rerr: string
		prev_raw, prev_exists, rerr = memory_read_text_nofollow(abs_path, context.temp_allocator)
		if rerr != "" do return fail(rerr), false
		before_n, after_n: int
		eerr: string
		next_raw, before_n, after_n, _, eerr = rule_apply_line_edits(prev_raw, c.add_lines, c.remove_lines, line_cap, context.temp_allocator)
		if eerr != "" do return fail(eerr), false
		line_delta = after_n - before_n
	}

	store, lerr := rule_store_load_locked(context.temp_allocator)
	if lerr != "" do return fail(lerr), false

	// Hard invariant #1: Weekly proposal cap (5 agent proposals per rolling 7-day window; excludes curator prunes).
	if !is_local {
		week_start := now - 7 * 86400
		week_count := 0
		for p in store.proposals {
			if p.created_ts >= week_start && p.who == "agent" {
				week_count += 1
			}
		}
		if week_count >= RULE_MAX_PROPOSALS_PER_WEEK {
			return fail(fmt.tprintf("weekly instruction rule proposal cap reached (%d per 7 days)", RULE_MAX_PROPOSALS_PER_WEEK)), false
		}
	}

	dial := safety_dial_of(.Atlas_Skills)
	// Non-local callers ALWAYS stage Pending for explicit .User_Here approval via rule_approve,
	// even under Safety_Dial.Free (managed instruction files are delivered as standing instructions
	// at SessionStart). Local user direct edits under Free still apply directly unless
	// safety_loosening or skill_or_mod.
	auto_apply := is_local && dial == .Free && !safety_loosening && tk != "skill_or_mod"

	prop_id := rule_gen_id("rulep")
	diff_sum := fmt.tprintf("%s (%+d lines%s)", rel_key, line_delta, safety_loosening ? ", SAFETY LOOSENING" : "")
	prop := Rule_Proposal{
		id               = prop_id,
		status           = auto_apply ? "applied" : "pending",
		target_kind      = tk,
		target_file      = strings.trim_space(c.target_file),
		project_id       = eff_project_id,
		rel_key          = rel_key,
		add_lines        = c.add_lines,
		remove_lines     = c.remove_lines,
		evidence         = strings.trim_space(c.evidence),
		target_friction  = strings.trim_space(c.target_friction),
		baseline_rate    = c.baseline_rate,
		why              = strings.trim_space(c.why),
		who              = who,
		safety_loosening = safety_loosening,
		line_delta       = line_delta,
		created_ts       = now,
		decided_ts       = auto_apply ? now : 0,
		diff_summary     = diff_sum,
	}

	change_id: u64 = 0
	if auto_apply {
		// Precheck metrics store directory writability before mutating the instruction file.
		if werr := rule_check_store_dir_writable(); werr != "" {
			return fail(werr), false
		}
		// Ensure target directory exists before writing.
		bdir, apath, _, _, rerr2 := rule_resolve_target_path(tk, c.target_file, eff_project_id, create_dir = true, allocator = context.temp_allocator)
		if rerr2 != "" do return fail(rerr2), false
		base_dir = bdir
		abs_path = apath

		why_str := prop.why != "" ? prop.why : prop.evidence
		cid, cerr := rule_commit_file_and_ledger(base_dir, abs_path, rel_key, next_raw, prev_raw, prev_exists, who, why_str, diff_sum)
		if cerr != "" do return fail(cerr), false
		change_id = cid

		if len(c.remove_lines) > 0 {
			rule_mark_removed_tracked_rules(&store, rel_key, c.remove_lines)
		}
		if len(c.add_lines) > 0 {
			rid := rule_gen_id("rule")
			prop.applied_rule_id = rid
			append(&store.rules, Tracked_Rule{
				rule_id         = rid,
				proposal_id     = prop_id,
				target_kind     = tk,
				target_file     = prop.target_file,
				project_id      = eff_project_id,
				rel_key         = rel_key,
				lines           = c.add_lines,
				target_friction = prop.target_friction,
				baseline_rate   = c.baseline_rate,
				current_rate    = -1.0,
				applied_ts      = now,
				last_cited_ts   = now,
				status          = "active",
			})
		}
		notify_info("Atlas rules", fmt.tprintf("Applied instruction rule to %s (%+d lines)", rel_key, line_delta))
	} else if safety_loosening {
		// Fixed highlight regardless of Safety Dial!
		notify_atlas_warning(
			fmt.tprintf("atlas-rule-safety-loosening:%s", prop_id),
			"Instruction rule proposal loosens a safety constraint",
			fmt.tprintf("Proposal %s removes or weakens safety-relevant instruction(s) in %s. Explicit local user approval via rule_approve is required.", prop_id, rel_key),
		)
	}

	append(&store.proposals, prop)
	if sok, serr := rule_store_save_locked(&store); !sok {
		return fail(serr), false
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"proposal_id":`); json_quote(&b, prop.id)
	strings.write_string(&b, `,"status":`); json_quote(&b, prop.status)
	strings.write_string(&b, `,"rel_key":`); json_quote(&b, prop.rel_key)
	fmt.sbprintf(&b, `,"safety_loosening":%v,"line_delta":%d,"applied":%v,"change_id":%d`,
		prop.safety_loosening, prop.line_delta, auto_apply, change_id)
	if prop.applied_rule_id != "" {
		strings.write_string(&b, `,"rule_id":`); json_quote(&b, prop.applied_rule_id)
	}
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, false
}

// The id of a pending proposal that adds exactly these lines to the same target (Atlas staging
// checks it before rule_propose_apply so a duplicate never burns the weekly agent cap).
@(private = "package")
rule_find_pending_duplicate :: proc(target_kind, target_file: string, project_id: u64, add_lines: []string) -> (id: string, found: bool) {
	sync.lock(&rules_mu)
	defer sync.unlock(&rules_mu)
	store, lerr := rule_store_load_locked(context.temp_allocator)
	if lerr != "" do return "", false
	outer: for p in store.proposals {
		if p.status != "pending" || p.target_kind != target_kind || p.target_file != target_file || p.project_id != project_id do continue
		if len(p.add_lines) != len(add_lines) || len(p.remove_lines) != 0 do continue
		for l, i in add_lines do if strings.trim_space(p.add_lines[i]) != l do continue outer
		return strings.clone(p.id, context.temp_allocator), true
	}
	return "", false
}

// Removes a still-pending proposal Atlas created but could not put in the Inbox (its staging
// failed), so no orphan rule remains and it does not count toward the weekly cap.
@(private = "package")
rule_withdraw_pending :: proc(proposal_id: string) {
	if proposal_id == "" do return
	sync.lock(&rules_mu)
	defer sync.unlock(&rules_mu)
	store, lerr := rule_store_load_locked(context.temp_allocator)
	if lerr != "" do return
	for p, i in store.proposals {
		if p.id != proposal_id do continue
		if p.status == "pending" {
			ordered_remove(&store.proposals, i)
			_, _ = rule_store_save_locked(&store)
		}
		return
	}
}

rule_approve_apply :: proc(c: Rule_Approve, caller: Caller) -> (Result, bool) {
	if !memory_is_local_user(caller) {
		return fail("only the local user can approve or reject instruction rule proposals"), false
	}
	pid := strings.trim_space(c.proposal_id)
	if pid == "" do return fail("proposal_id is required"), false

	now := time.now()._nsec / 1_000_000_000

	sync.lock(&rules_mu)
	defer sync.unlock(&rules_mu)

	store, lerr := rule_store_load_locked(context.temp_allocator)
	if lerr != "" do return fail(lerr), false

	idx := -1
	for p, i in store.proposals {
		// Commands trim IDs. A padded stored ID can alias this decision but is never a valid target.
		if strings.trim_space(p.id) == pid {
			if p.id != pid || idx >= 0 do return fail("ambiguous rule proposal ID"), false
			idx = i
		}
	}
	if idx < 0 do return fail("proposal not found"), false

	prop := &store.proposals[idx]
	if prop.status != "pending" {
		return fail(fmt.tprintf("proposal %s is already %s", pid, prop.status)), false
	}

	if c.reject {
		prop.status = "rejected"
		prop.decided_ts = now
		if sok, serr := rule_store_save_locked(&store); !sok {
			return fail(serr), false
		}
		b := strings.builder_make(context.temp_allocator)
		strings.write_string(&b, `{"proposal_id":`); json_quote(&b, prop.id)
		strings.write_string(&b, `,"status":"rejected","applied":false,"change_id":0}`)
		return {ok = true, data = strings.to_string(b)}, false
	}

	if verr := rule_validate_single_lines(prop.add_lines); verr != "" {
		return fail(verr), false
	}
	if verr := rule_validate_single_lines(prop.remove_lines); verr != "" {
		return fail(verr), false
	}

	if prop.target_kind == "skill_or_mod" {
		prop.status = "applied"
		prop.decided_ts = now
		if sok, serr := rule_store_save_locked(&store); !sok {
			return fail(serr), false
		}
		b := strings.builder_make(context.temp_allocator)
		strings.write_string(&b, `{"proposal_id":`); json_quote(&b, prop.id)
		strings.write_string(&b, `,"status":"applied","applied":true,"change_id":0,"note":"acknowledged skill_or_mod recommendation"}`)
		return {ok = true, data = strings.to_string(b)}, false
	}

	// Precheck metrics store directory writability before mutating the instruction file.
	if werr := rule_check_store_dir_writable(); werr != "" {
		return fail(werr), false
	}

	base_dir, abs_path, rel_key, line_cap, perr := rule_resolve_target_path(prop.target_kind, prop.target_file, prop.project_id, create_dir = true, allocator = context.temp_allocator)
	if perr != "" do return fail(perr), false

	prev_raw, prev_exists, rerr := memory_read_text_nofollow(abs_path, context.temp_allocator)
	if rerr != "" do return fail(rerr), false

	is_pure_removal := len(prop.add_lines) == 0 && len(prop.remove_lines) > 0
	next_raw, _, _, removed_n, eerr := rule_apply_line_edits(prev_raw, prop.add_lines, prop.remove_lines, line_cap, context.temp_allocator, allow_missing_removals = is_pure_removal)
	if eerr != "" do return fail(eerr), false

	cid: u64 = 0
	if !is_pure_removal || removed_n > 0 {
		why_str := prop.why != "" ? prop.why : prop.evidence
		cerr: string
		cid, cerr = rule_commit_file_and_ledger(base_dir, abs_path, rel_key, next_raw, prev_raw, prev_exists, "user", why_str, prop.diff_summary)
		if cerr != "" do return fail(cerr), false
	}

	prop.status = "applied"
	prop.decided_ts = now

	// Mark any matching tracked rules as pruned when remove_lines is present,
	// and track newly added rule lines when add_lines is present.
	if len(prop.remove_lines) > 0 {
		rule_mark_removed_tracked_rules(&store, rel_key, prop.remove_lines)
	}
	rid := ""
	if len(prop.add_lines) > 0 {
		rid = rule_gen_id("rule")
		prop.applied_rule_id = rid
		append(&store.rules, Tracked_Rule{
			rule_id         = rid,
			proposal_id     = prop.id,
			target_kind     = prop.target_kind,
			target_file     = prop.target_file,
			project_id      = prop.project_id,
			rel_key         = rel_key,
			lines           = prop.add_lines,
			target_friction = prop.target_friction,
			baseline_rate   = prop.baseline_rate,
			current_rate    = -1.0,
			applied_ts      = now,
			last_cited_ts   = now,
			status          = "active",
		})
	}

	if sok, serr := rule_store_save_locked(&store); !sok {
		return fail(serr), false
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"proposal_id":`); json_quote(&b, prop.id)
	strings.write_string(&b, `,"status":"applied","applied":true`)
	fmt.sbprintf(&b, `,"change_id":%d`, cid)
	if rid != "" {
		strings.write_string(&b, `,"rule_id":`); json_quote(&b, rid)
	}
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, false
}

rule_prune_apply :: proc(c: Rule_Prune, caller: Caller) -> (Result, bool) {
	age_days := c.min_age_days > 0 ? c.min_age_days : RULE_PRUNE_DEFAULT_AGE_DAYS
	now := time.now()._nsec / 1_000_000_000

	cands, cerr := rule_find_prune_candidates(age_days, now, context.temp_allocator)
	if cerr != "" do return fail(cerr), false

	// Queue Pending removal proposals for candidates that don't already have one (never silently delete!).
	created := 0
	if len(cands) > 0 {
		sync.lock(&rules_mu)
		defer sync.unlock(&rules_mu)
		store, lerr := rule_store_load_locked(context.temp_allocator)
		if lerr != "" do return fail(lerr), false

		for cand in cands {
			if created >= RULE_PRUNE_MAX_PER_CALL do break
			if len(cand.lines) == 0 do continue
			// Avoid duplicating an existing pending prune proposal for the same rule_id.
			dup := false
			tag := fmt.tprintf("prune:%s", cand.rule_id)
			for p in store.proposals {
				if p.status == "pending" && p.why == tag {
					dup = true
					break
				}
			}
			if dup do continue

			safety_loosening := rule_detect_safety_loosening(cand.lines, nil)
			pid := rule_gen_id("rulep")
			append(&store.proposals, Rule_Proposal{
				id               = pid,
				status           = "pending",
				target_kind      = cand.target_kind,
				target_file      = cand.target_file,
				project_id       = cand.project_id,
				rel_key          = cand.rel_key,
				add_lines        = nil,
				remove_lines     = cand.lines,
				evidence         = fmt.tprintf("pruning candidate (%s: %dd uncited, baseline=%.2f, current=%.2f)", cand.reason, cand.days_uncited, cand.baseline_rate, cand.current_rate),
				target_friction  = cand.target_friction,
				baseline_rate    = cand.baseline_rate,
				why              = tag,
				who              = "curator",
				safety_loosening = safety_loosening,
				line_delta       = -len(cand.lines),
				created_ts       = now,
				diff_summary     = fmt.tprintf("prune %s (%d lines)", cand.rel_key, len(cand.lines)),
			})
			if safety_loosening {
				notify_atlas_warning(
					fmt.tprintf("atlas-rule-safety-loosening:%s", pid),
					"Instruction rule proposal loosens a safety constraint",
					fmt.tprintf("Proposal %s removes or weakens safety-relevant instruction(s) in %s. Explicit local user approval via rule_approve is required.", pid, cand.rel_key),
				)
			}
			created += 1
		}
		if created > 0 {
			if sok, serr := rule_store_save_locked(&store); !sok {
				return fail(serr), false
			}
		}
	}

	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"min_age_days":%d,"proposals_created":%d,"candidates":[`, age_days, created)
	for cand, i in cands {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"rule_id":`); json_quote(&b, cand.rule_id)
		strings.write_string(&b, `,"rel_key":`); json_quote(&b, cand.rel_key)
		strings.write_string(&b, `,"target_friction":`); json_quote(&b, cand.target_friction)
		strings.write_string(&b, `,"reason":`); json_quote(&b, cand.reason)
		fmt.sbprintf(&b, `,"days_uncited":%d,"days_since_applied":%d,"baseline_rate":%.4f,"current_rate":%.4f}}`,
			cand.days_uncited, cand.days_since_applied, cand.baseline_rate, cand.current_rate)
	}
	strings.write_string(&b, "]}")
	return {ok = true, data = strings.to_string(b)}, false
}

rule_drift_lint_apply :: proc(c: Rule_Drift_Lint, caller: Caller) -> (Result, bool) {
	rep, err := rule_run_drift_lint(c.project_id, context.temp_allocator)
	if err != "" do return fail(err), false

	warnings := len(rep.duplicates) + len(rep.contradictions) + len(rep.over_budget) + len(rep.subagent_issues)
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"ok":%v,"files_scanned":%d,"warning_count":%d,"duplicates":[`, warnings == 0, rep.files_scanned, warnings)
	for d, i in rep.duplicates {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"file_a":`); json_quote(&b, d.file_a)
		strings.write_string(&b, `,"file_b":`); json_quote(&b, d.file_b)
		strings.write_string(&b, `,"line_a":`); json_quote(&b, d.line_a)
		strings.write_string(&b, `,"line_b":`); json_quote(&b, d.line_b)
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, `],"contradictions":[`)
	for x, i in rep.contradictions {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"file_a":`); json_quote(&b, x.file_a)
		strings.write_string(&b, `,"file_b":`); json_quote(&b, x.file_b)
		strings.write_string(&b, `,"line_a":`); json_quote(&b, x.line_a)
		strings.write_string(&b, `,"line_b":`); json_quote(&b, x.line_b)
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, `],"over_budget":[`)
	for ob, i in rep.over_budget {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"file":`); json_quote(&b, ob.file)
		fmt.sbprintf(&b, `,"lines":%d,"cap":%d}}`, ob.lines, ob.cap)
	}
	strings.write_string(&b, `],"subagent_issues":[`)
	for si, i in rep.subagent_issues {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"file":`); json_quote(&b, si.file)
		strings.write_string(&b, `,"slug":`); json_quote(&b, si.slug)
		strings.write_string(&b, `,"code":`); json_quote(&b, si.code)
		strings.write_string(&b, `,"severity":`); json_quote(&b, si.severity)
		strings.write_string(&b, `,"message":`); json_quote(&b, si.message)
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, "]}")
	return {ok = true, data = strings.to_string(b)}, false
}
